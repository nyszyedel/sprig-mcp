use std::{
    collections::HashMap,
    io::{self, BufReader, Read},
    time::{Duration, Instant},
};

use anyhow::Result;
use axum::body::Bytes;
use tokio::sync::mpsc::{self, Receiver};

use crate::{
    actuator::Actuator,
    hprof::{self, Usage},
};

const LIMIT: usize = 30;
const GROWN: usize = 10;
const TIMEOUT: Duration = Duration::from_secs(600);
const CHUNKS: usize = 16;

pub type Histogram = HashMap<String, Usage>;

/// An earlier histogram of the same application, to show what grew since then.
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub taken: Instant,
    pub histogram: Histogram,
}

/// Reads the heap dump while it is downloaded. It contains every secret in memory, so it never touches the disk.
pub async fn load(actuator: &Actuator) -> Result<Histogram> {
    let mut response = actuator
        .stream("heapdump", &[("live", "true")], TIMEOUT)
        .await?;
    let (sender, receiver) = mpsc::channel(CHUNKS);
    let parser = tokio::task::spawn_blocking(move || {
        hprof::histogram(BufReader::new(Chunks {
            receiver,
            current: Bytes::new(),
        }))
    });
    while let Some(chunk) = response.chunk().await? {
        if sender.send(chunk).await.is_err() {
            break;
        }
    }
    drop(sender);
    parser.await?
}

struct Chunks {
    receiver: Receiver<Bytes>,
    current: Bytes,
}

impl Read for Chunks {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        while self.current.is_empty() {
            match self.receiver.blocking_recv() {
                Some(chunk) => self.current = chunk,
                None => return Ok(0),
            }
        }
        let length = buffer.len().min(self.current.len());
        buffer[..length].copy_from_slice(&self.current.split_to(length));
        Ok(length)
    }
}

pub fn summarize(histogram: &Histogram, query: Option<&str>, earlier: Option<&Snapshot>) -> String {
    let total = |histogram: &Histogram| Usage {
        objects: histogram.values().map(|usage| usage.objects).sum(),
        bytes: histogram.values().map(|usage| usage.bytes).sum(),
    };
    let all = total(histogram);
    let mut lines = vec![format!(
        "{} in {} reachable objects of {} classes, sizes are approximate",
        size(all.bytes),
        all.objects,
        histogram.len()
    )];
    if let Some(earlier) = earlier {
        lines.push(format!(
            "{} since the last call {} s ago",
            difference(all, total(&earlier.histogram)),
            earlier.taken.elapsed().as_secs()
        ));
    }
    let needle = query.unwrap_or_default().to_lowercase();
    let mut classes: Vec<(&String, &Usage)> = histogram
        .iter()
        .filter(|(name, _)| name.to_lowercase().contains(&needle))
        .collect();
    if classes.is_empty() {
        lines.push(format!(
            "No class name contains '{}'.",
            query.unwrap_or_default()
        ));
        return lines.join("\n");
    }
    classes.sort_by(|(left_name, left), (right_name, right)| {
        right
            .bytes
            .cmp(&left.bytes)
            .then_with(|| left_name.cmp(right_name))
    });
    let before = |name: &str| {
        earlier.map(|earlier| earlier.histogram.get(name).copied().unwrap_or_default())
    };
    let mut grown: Vec<(u64, String)> = classes
        .iter()
        .filter_map(|(name, usage)| {
            let before = before(name)?;
            let growth = usage.bytes.checked_sub(before.bytes)?;
            (growth > 0).then(|| (growth, format!("  {name}: {}", difference(**usage, before))))
        })
        .collect();
    if !grown.is_empty() {
        grown.sort_by(|left, right| right.cmp(left));
        lines.push("Grew most:".to_owned());
        lines.extend(grown.into_iter().take(GROWN).map(|(_, line)| line));
    }
    lines.push("Largest classes, without the objects they refer to:".to_owned());
    lines.extend(classes.iter().take(LIMIT).map(|(name, usage)| {
        format!(
            "  {name}: {} in {} objects",
            size(usage.bytes),
            usage.objects
        )
    }));
    if classes.len() > LIMIT {
        lines.push(format!(
            "  ... and {} smaller ones. Use a query to find a class.",
            classes.len() - LIMIT
        ));
    }
    lines.join("\n")
}

fn difference(now: Usage, before: Usage) -> String {
    let sign = |grew| if grew { '+' } else { '-' };
    format!(
        "{}{}, {}{} objects",
        sign(now.bytes >= before.bytes),
        size(now.bytes.abs_diff(before.bytes)),
        sign(now.objects >= before.objects),
        now.objects.abs_diff(before.objects)
    )
}

fn size(bytes: u64) -> String {
    #[allow(clippy::cast_precision_loss)]
    let bytes = bytes as f64;
    if bytes >= 1024.0 * 1024.0 {
        format!("{:.1} MB", bytes / 1024.0 / 1024.0)
    } else {
        format!("{:.1} KB", bytes / 1024.0)
    }
}

#[cfg(test)]
mod tests {
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{path, query_param},
    };

    use super::*;
    use crate::actuator::Auth;

    fn histogram(classes: &[(&str, u64, u64)]) -> Histogram {
        classes
            .iter()
            .map(|&(name, objects, bytes)| (name.to_owned(), Usage { objects, bytes }))
            .collect()
    }

    #[tokio::test]
    async fn reads_a_heap_dump_of_the_reachable_objects() {
        let server = MockServer::start().await;
        Mock::given(path("/actuator/heapdump"))
            .and(query_param("live", "true"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(hprof::tests::dump()))
            .mount(&server)
            .await;
        let url = format!("{}/actuator", server.uri());
        let histogram = load(&Actuator::new(&url, Auth::None).unwrap())
            .await
            .unwrap();
        assert_eq!(histogram["demo.Order"].objects, 2);
    }

    #[test]
    fn lists_the_largest_classes_first() {
        let histogram = histogram(&[("demo.Order", 2, 2048), ("byte[]", 1, 3 * 1024 * 1024)]);
        assert_eq!(
            summarize(&histogram, None, None),
            "3.0 MB in 3 reachable objects of 2 classes, sizes are approximate\n\
             Largest classes, without the objects they refer to:\n  \
             byte[]: 3.0 MB in 1 objects\n  \
             demo.Order: 2.0 KB in 2 objects"
        );
        assert!(
            summarize(&histogram, Some("order"), None)
                .ends_with(":\n  demo.Order: 2.0 KB in 2 objects")
        );
        assert!(
            summarize(&histogram, Some("kafka"), None).ends_with("No class name contains 'kafka'.")
        );
    }

    #[test]
    fn shows_what_grew_since_the_last_call() {
        let earlier = Snapshot {
            taken: Instant::now(),
            histogram: histogram(&[("demo.Order", 2, 2048), ("byte[]", 5, 1024)]),
        };
        let now = histogram(&[("demo.Order", 4, 4096), ("byte[]", 5, 1024)]);
        assert_eq!(
            summarize(&now, None, Some(&earlier)),
            "5.0 KB in 9 reachable objects of 2 classes, sizes are approximate\n\
             +2.0 KB, +2 objects since the last call 0 s ago\n\
             Grew most:\n  \
             demo.Order: +2.0 KB, +2 objects\n\
             Largest classes, without the objects they refer to:\n  \
             demo.Order: 4.0 KB in 4 objects\n  \
             byte[]: 1.0 KB in 5 objects"
        );
    }
}
