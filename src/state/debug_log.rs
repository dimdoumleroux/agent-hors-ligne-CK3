use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LiveTelemetry {
    pub source_file: String,
    pub fields: BTreeMap<String, String>,
    pub recent_events: Vec<String>,
}

/// Lit les dernières lignes `CK3_AI|` écrites dans `logs/debug.log` par le mod compagnon `ck3_ai_bridge`.
pub fn load_live_telemetry(debug_log_path: &Path) -> Result<Option<LiveTelemetry>> {
    if !debug_log_path.exists() {
        return Ok(None);
    }
    let text = fs::read_to_string(debug_log_path)
        .with_context(|| format!("Impossible de lire {}", debug_log_path.display()))?;
    Ok(parse_debug_log_text(&text, &debug_log_path.display().to_string()))
}

pub fn parse_debug_log_text(text: &str, source_label: &str) -> Option<LiveTelemetry> {
    let tag = "CK3_AI|";
    let mut in_snapshot = false;
    let mut current_snapshot: BTreeMap<String, String> = BTreeMap::new();
    let mut latest_snapshot: BTreeMap<String, String> = BTreeMap::new();
    let mut events: Vec<String> = Vec::new();
    let mut saw_any = false;

    for line in text.lines() {
        let Some(pos) = line.find(tag) else {
            continue;
        };
        saw_any = true;
        let payload = line[pos + tag.len()..].trim();
        if payload == "SNAPSHOT_START" {
            in_snapshot = true;
            current_snapshot.clear();
            continue;
        }
        if payload == "SNAPSHOT_END" {
            in_snapshot = false;
            if !current_snapshot.is_empty() {
                latest_snapshot = current_snapshot.clone();
            }
            continue;
        }
        if let Some(ev) = payload.strip_prefix("EVENT:") {
            events.push(ev.trim().to_string());
            if events.len() > 15 {
                events.remove(0);
            }
            continue;
        }
        if let Some((k, v)) = payload.split_once('=') {
            let k = k.trim().to_string();
            let v = v.trim().to_string();
            if in_snapshot {
                current_snapshot.insert(k, v);
            } else {
                latest_snapshot.insert(k, v);
            }
        }
    }

    if !saw_any {
        return None;
    }

    // Si un snapshot était en cours sans SNAPSHOT_END, on garde le dernier complet sinon le courant.
    let fields = if latest_snapshot.is_empty() {
        current_snapshot
    } else {
        latest_snapshot
    };

    Some(LiveTelemetry {
        source_file: source_label.to_string(),
        fields,
        recent_events: events,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_live_telemetry() {
        let log = r#"
[12:00:01][debug.cpp:100]: CK3_AI| SNAPSHOT_START
[12:00:01][debug.cpp:100]: CK3_AI| ruler=Roi Philippe I
[12:00:01][debug.cpp:100]: CK3_AI| gold=250.0
[12:00:01][debug.cpp:100]: CK3_AI| SNAPSHOT_END
[12:00:05][debug.cpp:100]: CK3_AI| EVENT: Guerre déclarée contre Flandre
"#;
        let t = parse_debug_log_text(log, "debug.log").unwrap();
        assert_eq!(t.fields.get("ruler").map(String::as_str), Some("Roi Philippe I"));
        assert_eq!(t.fields.get("gold").map(String::as_str), Some("250.0"));
        assert_eq!(t.recent_events.len(), 1);
    }
}
