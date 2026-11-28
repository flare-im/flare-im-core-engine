//! Standalone Core Engine checks for workspace layout §4.3.
use super::{collect_crate_references, production_sources_under};
use std::collections::BTreeSet;
use std::path::Path;

const SUBDOMAINS: &[&str] = &[
    "config",
    "session",
    "link",
    "message",
    "content",
    "conversation",
    "timeline",
    "sync",
    "media",
    "people",
    "presence",
    "notification",
];

fn subdomain_file(name: &str) -> bool {
    matches!(
        name,
        "mod.rs" | "model.rs" | "policy.rs" | "port.rs" | "event.rs"
    )
}

fn valid_path(parts: &[&str]) -> bool {
    match parts {
        ["lib.rs" | "error.rs"] => true,
        ["api" | "extension", ..] => true,
        ["domain", "mod.rs" | "transaction.rs"] => true,
        ["domain", domain, file] => SUBDOMAINS.contains(domain) && subdomain_file(file),
        ["domain", domain, "model" | "policy" | "port", ..] => SUBDOMAINS.contains(domain),
        ["application", "mod.rs"] => true,
        ["application", "commands" | "queries", "mod.rs"] => true,
        ["application", "commands" | "queries", domain, _, ..] => {
            *domain == "extension" || SUBDOMAINS.contains(domain)
        }
        ["runtime", "mod.rs" | "engine.rs" | "executor.rs"] => true,
        ["runtime", domain, _, ..] => {
            SUBDOMAINS.contains(domain)
                || matches!(
                    *domain,
                    "extension" | "assembler" | "dispatcher" | "reliable_queue" | "event_bus"
                )
        }
        ["infrastructure", "mod.rs"] => true,
        ["infrastructure", "platform" | "persistence", _, ..] => true,
        // Protocol correlation and egress files are allowed directly under protocol.
        ["infrastructure", "protocol", _] => true,
        ["infrastructure", "protocol", "codec" | "wire", _, ..] => true,
        ["infrastructure", "transport", "mod.rs"] => true,
        ["infrastructure", "transport", "socket" | "http", _, ..] => true,
        ["events", "mod.rs" | "port.rs" | "selector.rs" | "types.rs"] => true,
        ["events", "port" | "selector" | "types", _, ..] => true,
        _ => false,
    }
}

const LAYERS: &[&str] = &[
    "api",
    "application",
    "domain",
    "events",
    "extension",
    "infrastructure",
    "runtime",
];

fn dependency_allowed(from: &str, to: &str) -> bool {
    if from == to || !LAYERS.contains(&to) {
        return true;
    }
    match from {
        "api" => matches!(
            to,
            "domain" | "events" | "extension" | "application" | "runtime"
        ),
        "application" => matches!(to, "domain" | "events" | "extension"),
        "runtime" => matches!(
            to,
            "domain" | "events" | "extension" | "application" | "infrastructure"
        ),
        "infrastructure" => matches!(to, "domain" | "extension"),
        "extension" => matches!(to, "domain" | "events"),
        "events" => to == "domain",
        "domain" => false,
        _ => true,
    }
}

fn forbidden_primitive(layer: &str, source: &str) -> Option<&'static str> {
    if layer == "domain" {
        for primitive in [
            "tokio::",
            "std::fs::",
            "std::net::",
            "std::thread::",
            "SystemTime::now",
            "Utc::now",
            "Instant::now",
            "wall_clock_ms(",
        ] {
            if source.contains(primitive) {
                return Some(primitive);
            }
        }
    }
    if layer != "runtime" {
        for primitive in [
            "tokio::spawn(",
            "tokio::task::spawn(",
            "spawn_local(",
            "spawn_blocking(",
            "std::thread::spawn(",
        ] {
            if source.contains(primitive) {
                return Some(primitive);
            }
        }
    }
    None
}

pub(super) fn assert_source_layout(root: &Path) {
    let sources = production_sources_under(root);
    let dirs: BTreeSet<_> = sources
        .iter()
        .flat_map(|(file, _)| file.ancestors().skip(1))
        .collect();
    let mut violations = Vec::new();
    for (file, source) in &sources {
        let relative = file.strip_prefix(root).expect("source is under src");
        let parts: Vec<_> = relative
            .iter()
            .map(|part| part.to_str().expect("UTF-8 source path"))
            .collect();
        if !valid_path(&parts) {
            violations.push(format!(
                "{} is outside the fixed layout",
                relative.display()
            ));
        }
        if file.file_name().is_some_and(|name| name != "mod.rs")
            && dirs.contains(file.with_extension("").as_path())
        {
            violations.push(format!("{} also exists as a directory", relative.display()));
        }

        let layer = parts[0];
        for reference in collect_crate_references(source) {
            if !dependency_allowed(layer, &reference.root) {
                violations.push(format!(
                    "{}:{} {layer} depends on {}",
                    relative.display(),
                    reference.line,
                    reference.root
                ));
            }
        }
        if let Some(primitive) = forbidden_primitive(layer, source) {
            violations.push(format!("{} uses {primitive}", relative.display()));
        }
    }
    assert!(violations.is_empty(), "{}", violations.join("\n"));
}

#[test]
fn engine_layout_rejects_old_paths_and_reverse_dependencies() {
    assert!(valid_path(&["runtime", "timeline", "view", "mod.rs"]));
    assert!(!valid_path(&["runtime", "view", "mod.rs"]));
    assert!(!valid_path(&["domain", "message", "service.rs"]));
    assert!(!valid_path(&["application", "queries", "messages.rs"]));
    for reference in
        collect_crate_references("use crate::{domain::Message, infrastructure::Adapter};")
    {
        assert_eq!(
            dependency_allowed("application", &reference.root),
            reference.root == "domain"
        );
    }
    assert!(!dependency_allowed("runtime", "api"));
    assert!(forbidden_primitive("domain", "SystemTime::now()").is_some());
    assert!(forbidden_primitive("events", "tokio::spawn(async {})").is_some());
    assert!(forbidden_primitive("runtime", "tokio::spawn(async {})").is_none());
}
