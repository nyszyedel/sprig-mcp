use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque},
    fmt,
};

use serde_json::Value;

const LIMIT: usize = 30;

pub struct Library {
    /// Group and artifact, e.g. org.apache.tomcat.embed:tomcat-embed-core.
    pub name: String,
    pub version: String,
    pub purl: String,
    /// The dependencies that bring it in, empty for a direct dependency.
    pub via: Vec<String>,
}

impl fmt::Display for Library {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{} {}", self.name, self.version)?;
        if self.via.is_empty() {
            Ok(())
        } else {
            write!(formatter, " (via {})", self.via.join(" > "))
        }
    }
}

/// Published libraries of a CycloneDX SBOM. Leaves out the group of the application itself, because its modules are private.
pub fn published(sbom: &Value) -> Vec<Library> {
    let users = users(sbom);
    let own_group = sbom["metadata"]["component"]["group"].as_str();
    sbom["components"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|component| own_group.is_none() || component["group"].as_str() != own_group)
        .filter_map(|component| {
            let purl = component["purl"].as_str()?;
            Some(Library {
                purl: purl.split('?').next()?.to_owned(),
                ..library(sbom, component, &users)
            })
        })
        .collect()
}

fn library(sbom: &Value, component: &Value, users: &HashMap<&str, Vec<&str>>) -> Library {
    let name = component["name"].as_str().unwrap_or("?");
    Library {
        name: match component["group"].as_str() {
            Some(group) if !group.is_empty() => format!("{group}:{name}"),
            _ => name.to_owned(),
        },
        version: component["version"].as_str().unwrap_or("?").to_owned(),
        purl: String::new(),
        via: path(sbom, component, users),
    }
}

/// Libraries of a CycloneDX SBOM.
pub fn summarize(sbom: &Value, query: &str) -> String {
    let Some(components) = sbom["components"].as_array() else {
        return "The application's SBOM is not in CycloneDX JSON format.".to_owned();
    };
    let needle = query.to_lowercase();
    let users = users(sbom);
    let mut found: Vec<String> = components
        .iter()
        .map(|component| library(sbom, component, &users))
        .filter(|library| {
            format!("{} {}", library.name, library.version)
                .to_lowercase()
                .contains(&needle)
        })
        .map(|library| library.to_string())
        .collect();
    if found.is_empty() {
        return format!(
            "None of the {} libraries contains '{query}'.",
            components.len()
        );
    }
    found.sort();
    let more = found.len().saturating_sub(LIMIT);
    found.truncate(LIMIT);
    if more > 0 {
        found.push(format!("... and {more} more. Use a more specific query."));
    }
    found.join("\n")
}

/// Libraries that differ between two applications.
pub fn compare(left: (&str, &Value), right: (&str, &Value), query: &str) -> String {
    let needle = query.to_lowercase();
    let (left_versions, right_versions) = (versions(left.1), versions(right.1));
    let names: BTreeSet<&String> = left_versions
        .keys()
        .chain(right_versions.keys())
        .filter(|name| name.to_lowercase().contains(&needle))
        .collect();
    let mut changed = Vec::new();
    let mut only_left = Vec::new();
    let mut only_right = Vec::new();
    for name in &names {
        match (left_versions.get(*name), right_versions.get(*name)) {
            (Some(one), Some(other)) if one != other => {
                changed.push(format!("  {name}: {one} | {other}"));
            }
            (Some(version), None) => only_left.push(format!("  {name} {version}")),
            (None, Some(version)) => only_right.push(format!("  {name} {version}")),
            _ => {}
        }
    }
    let sections: Vec<String> = [
        (
            format!("Different versions, {} | {}:", left.0, right.0),
            changed,
        ),
        (format!("Only in {}:", left.0), only_left),
        (format!("Only in {}:", right.0), only_right),
    ]
    .into_iter()
    .filter(|(_, lines)| !lines.is_empty())
    .map(|(title, mut lines)| {
        let more = lines.len().saturating_sub(LIMIT);
        lines.truncate(LIMIT);
        if more > 0 {
            lines.push(format!("  ... and {more} more. Use a query."));
        }
        format!("{title}\n{}", lines.join("\n"))
    })
    .collect();
    if sections.is_empty() {
        return format!(
            "{} and {} have the same versions of the {} libraries compared.",
            left.0,
            right.0,
            names.len()
        );
    }
    sections.join("\n\n")
}

/// Versions by library, several of them joined if a library is there more than once.
fn versions(sbom: &Value) -> BTreeMap<String, String> {
    let nobody = HashMap::new();
    let mut versions: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for component in sbom["components"].as_array().into_iter().flatten() {
        let library = library(sbom, component, &nobody);
        versions
            .entry(library.name)
            .or_default()
            .insert(library.version);
    }
    versions
        .into_iter()
        .map(|(name, versions)| (name, Vec::from_iter(versions).join(", ")))
        .collect()
}

fn users(sbom: &Value) -> HashMap<&str, Vec<&str>> {
    let mut users: HashMap<&str, Vec<&str>> = HashMap::new();
    for dependency in sbom["dependencies"].as_array().into_iter().flatten() {
        let Some(user) = dependency["ref"].as_str() else {
            continue;
        };
        for used in dependency["dependsOn"].as_array().into_iter().flatten() {
            users
                .entry(used.as_str().unwrap_or_default())
                .or_default()
                .push(user);
        }
    }
    users
}

/// Shortest way from a direct dependency of the application to the component, empty for direct dependencies.
fn path(sbom: &Value, component: &Value, users: &HashMap<&str, Vec<&str>>) -> Vec<String> {
    let application = sbom["metadata"]["component"]["bom-ref"].as_str();
    let start = component["bom-ref"].as_str().unwrap_or_default();
    let mut queue = VecDeque::from([vec![start]]);
    let mut seen = HashSet::from([start]);
    while let Some(way) = queue.pop_front() {
        for &user in users.get(way[way.len() - 1]).into_iter().flatten() {
            if Some(user) == application {
                return way[1..]
                    .iter()
                    .rev()
                    .map(|reference| name(sbom, reference))
                    .collect();
            }
            if seen.insert(user) {
                queue.push_back([way.as_slice(), &[user]].concat());
            }
        }
    }
    Vec::new()
}

fn name(sbom: &Value, reference: &str) -> String {
    sbom["components"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|component| component["bom-ref"] == reference)
        .and_then(|component| component["name"].as_str())
        .unwrap_or(reference)
        .to_owned()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn sbom() -> Value {
        json!({
            "metadata": { "component": { "bom-ref": "app" } },
            "components": [
                { "bom-ref": "web", "group": "org.springframework.boot", "name": "spring-boot-starter-web", "version": "4.2.0" },
                { "bom-ref": "json", "group": "org.springframework.boot", "name": "spring-boot-starter-jackson", "version": "4.2.0" },
                { "bom-ref": "jackson", "group": "tools.jackson.core", "name": "jackson-databind", "version": "3.1.0" },
                { "bom-ref": "local", "name": "legacy", "version": "1.0" }
            ],
            "dependencies": [
                { "ref": "app", "dependsOn": ["web"] },
                { "ref": "web", "dependsOn": ["json"] },
                { "ref": "json", "dependsOn": ["jackson"] },
                { "ref": "jackson", "dependsOn": ["json"] }
            ]
        })
    }

    #[test]
    fn shows_the_version_and_what_brings_a_library_in() {
        assert_eq!(
            summarize(&sbom(), "Databind"),
            "tools.jackson.core:jackson-databind 3.1.0 (via spring-boot-starter-web > spring-boot-starter-jackson)"
        );
    }

    #[test]
    fn shows_direct_and_unconnected_libraries_without_a_path() {
        assert_eq!(
            summarize(&sbom(), "starter-web"),
            "org.springframework.boot:spring-boot-starter-web 4.2.0"
        );
        assert_eq!(summarize(&sbom(), "legacy"), "legacy 1.0");
    }

    #[test]
    fn reports_when_nothing_matches() {
        assert_eq!(
            summarize(&sbom(), "log4j"),
            "None of the 4 libraries contains 'log4j'."
        );
    }

    #[test]
    fn reports_other_formats() {
        assert_eq!(
            summarize(&json!({ "spdxVersion": "SPDX-2.3" }), "log4j"),
            "The application's SBOM is not in CycloneDX JSON format."
        );
    }

    #[test]
    fn leaves_out_modules_of_the_application() {
        let sbom = json!({
            "metadata": { "component": { "bom-ref": "app", "group": "com.example" } },
            "components": [
                { "group": "com.example", "name": "billing", "version": "1", "purl": "pkg:maven/com.example/billing@1" },
                { "group": "org.slf4j", "name": "slf4j-api", "version": "2.0.17", "purl": "pkg:maven/org.slf4j/slf4j-api@2.0.17?type=jar" },
                { "name": "no-purl", "version": "1" }
            ]
        });
        let published: Vec<String> = published(&sbom)
            .into_iter()
            .map(|library| library.purl)
            .collect();
        assert_eq!(published, ["pkg:maven/org.slf4j/slf4j-api@2.0.17"]);
    }

    #[test]
    fn compares_two_applications() {
        let other = json!({ "components": [
            { "group": "org.springframework.boot", "name": "spring-boot-starter-web", "version": "4.2.0" },
            { "group": "org.springframework.boot", "name": "spring-boot-starter-jackson", "version": "4.2.0" },
            { "group": "tools.jackson.core", "name": "jackson-databind", "version": "3.0.2" },
            { "group": "org.postgresql", "name": "postgresql", "version": "42.7.8" }
        ] });
        assert_eq!(
            compare(("staging", &sbom()), ("production", &other), ""),
            "Different versions, staging | production:\n  \
             tools.jackson.core:jackson-databind: 3.1.0 | 3.0.2\n\n\
             Only in staging:\n  \
             legacy 1.0\n\n\
             Only in production:\n  \
             org.postgresql:postgresql 42.7.8"
        );
        assert_eq!(
            compare(("staging", &sbom()), ("production", &other), "starter"),
            "staging and production have the same versions of the 2 libraries compared."
        );
    }
}
