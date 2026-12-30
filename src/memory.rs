use serde_json::Value;

use crate::{actuator::Actuator, duration, metrics};

const HEAP: [(&str, &str); 1] = [("tag", "area:heap")];

/// How full the memory of the JVM is, area by area, and what the garbage collector does about it.
pub async fn report(actuator: &Actuator) -> Result<String, String> {
    let used = metric(actuator, "jvm.memory.used", &HEAP).await?;
    let (max, live, outside, buffers, pause, overhead) = tokio::join!(
        metric(actuator, "jvm.memory.max", &HEAP),
        metric(actuator, "jvm.gc.live.data.size", &[]),
        metric(actuator, "jvm.memory.used", &[("tag", "area:nonheap")]),
        metric(actuator, "jvm.buffer.memory.used", &[]),
        metric(actuator, "jvm.gc.pause", &[]),
        metric(actuator, "jvm.gc.overhead", &[]),
    );
    let mut lines = vec![heap(
        first(&used),
        max.as_ref().map(first).unwrap_or_default(),
    )];
    for (name, bytes) in areas(actuator, &used).await? {
        lines.push(format!("  {name}: {}", size(bytes)));
    }
    if let Some(live) = live
        .ok()
        .map(|live| first(&live))
        .filter(|live| *live > 0.0)
    {
        lines.push(format!(
            "  {} were still in use after the last full collection. If this number grows over hours, something keeps objects, see heap_histogram.",
            size(live)
        ));
    }
    if let Ok(outside) = outside {
        lines.push(format!("Outside the heap: {}", size(first(&outside))));
        for (name, bytes) in areas(actuator, &outside).await? {
            lines.push(format!("  {name}: {}", size(bytes)));
        }
    }
    if let Ok(buffers) = buffers {
        lines.push(format!("Buffers: {}", size(first(&buffers))));
    }
    lines.extend(pause.ok().and_then(|pause| pauses(&pause)));
    if let Ok(overhead) = overhead {
        lines.push(format!(
            "The garbage collector recently used {:.1} % of the CPU time.",
            first(&overhead) * 100.0
        ));
    }
    Ok(lines.join("\n"))
}

/// The parts of a memory area that hold something, the largest first.
async fn areas(actuator: &Actuator, area: &Value) -> Result<Vec<(String, f64)>, String> {
    let mut areas = Vec::new();
    for id in metrics::tag_values(area, "id") {
        let tag = format!("id:{id}");
        let used = metric(actuator, "jvm.memory.used", &[("tag", &tag)]).await?;
        areas.push((id, first(&used)));
    }
    areas.retain(|(_, bytes)| *bytes > 0.0);
    areas.sort_by(|(_, left), (_, right)| right.total_cmp(left));
    Ok(areas)
}

/// The JVM reports -1 for a heap without a limit.
fn heap(used: f64, max: f64) -> String {
    if max > 0.0 {
        format!(
            "Heap: {} of {} used ({:.0} %)",
            size(used),
            size(max),
            used / max * 100.0
        )
    } else {
        format!("Heap: {} used", size(used))
    }
}

fn pauses(pause: &Value) -> Option<String> {
    let count = metrics::value(pause, "COUNT").filter(|count| *count > 0.0)?;
    let total = metrics::value(pause, "TOTAL_TIME")?;
    let max = metrics::value(pause, "MAX").unwrap_or_default();
    Some(format!(
        "Garbage collection paused the application {count} times since the start, {} on average, recently at most {}.",
        duration::of_seconds(total / count),
        duration::of_seconds(max)
    ))
}

fn first(metric: &Value) -> f64 {
    metric["measurements"][0]["value"]
        .as_f64()
        .unwrap_or_default()
}

fn size(bytes: f64) -> String {
    const MB: f64 = 1024.0 * 1024.0;
    if bytes >= 1024.0 * MB {
        format!("{:.1} GB", bytes / 1024.0 / MB)
    } else if bytes >= MB {
        format!("{:.0} MB", bytes / MB)
    } else {
        format!("{:.0} KB", bytes / 1024.0)
    }
}

async fn metric(actuator: &Actuator, name: &str, tags: &[(&str, &str)]) -> Result<Value, String> {
    actuator
        .get_with("metrics", &[name], tags)
        .await
        .map_err(|error| format!("{error:#}"))
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{path, query_param},
    };

    use super::*;
    use crate::actuator::Auth;

    const MB: f64 = 1024.0 * 1024.0;

    async fn answer(server: &MockServer, name: &str, tag: Option<&str>, body: Value) {
        let mut mock = Mock::given(path(format!("/actuator/metrics/{name}")));
        if let Some(tag) = tag {
            mock = mock.and(query_param("tag", tag));
        }
        mock.respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(server)
            .await;
    }

    #[tokio::test]
    async fn shows_areas_and_pauses() {
        let server = MockServer::start().await;
        let used = |megabytes: f64, ids: &[&str]| {
            json!({
                "measurements": [{ "statistic": "VALUE", "value": megabytes * MB }],
                "availableTags": [{ "tag": "id", "values": ids }]
            })
        };
        let heap = ["G1 Eden Space", "G1 Old Gen", "G1 Survivor Space"];
        answer(
            &server,
            "jvm.memory.used",
            Some("area:heap"),
            used(480.0, &heap),
        )
        .await;
        answer(
            &server,
            "jvm.memory.used",
            Some("area:nonheap"),
            used(90.0, &["Metaspace"]),
        )
        .await;
        for (id, megabytes) in [
            ("G1 Eden Space", 80.0),
            ("G1 Old Gen", 400.0),
            ("G1 Survivor Space", 0.0),
            ("Metaspace", 90.0),
        ] {
            answer(
                &server,
                "jvm.memory.used",
                Some(&format!("id:{id}")),
                used(megabytes, &[]),
            )
            .await;
        }
        answer(&server, "jvm.memory.max", None, used(2048.0, &[])).await;
        answer(&server, "jvm.gc.live.data.size", None, used(300.0, &[])).await;
        let pause = json!({ "measurements": [
            { "statistic": "COUNT", "value": 10.0 },
            { "statistic": "TOTAL_TIME", "value": 0.2 },
            { "statistic": "MAX", "value": 0.05 }
        ] });
        answer(&server, "jvm.gc.pause", None, pause).await;
        let url = format!("{}/actuator", server.uri());
        let actuator = Actuator::new(&url, Auth::None).unwrap();
        assert_eq!(
            report(&actuator).await.unwrap(),
            "Heap: 480 MB of 2.0 GB used (23 %)\n  \
             G1 Old Gen: 400 MB\n  \
             G1 Eden Space: 80 MB\n  \
             300 MB were still in use after the last full collection. If this number grows over hours, something keeps objects, see heap_histogram.\n\
             Outside the heap: 90 MB\n  \
             Metaspace: 90 MB\n\
             Garbage collection paused the application 10 times since the start, 20 ms on average, recently at most 50 ms."
        );
    }

    #[test]
    fn a_heap_without_limit_has_no_share() {
        assert_eq!(heap(512.0 * 1024.0, -1.0), "Heap: 512 KB used");
    }
}
