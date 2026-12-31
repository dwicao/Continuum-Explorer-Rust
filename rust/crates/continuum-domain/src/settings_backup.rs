//! Settings-backup JSON codec — port of the `settings.json` document built by
//! `SettingsBackupManager.exportSettings`:
//! `{version:1, app:"ContinuumExplorer", exported_at:<ms>,
//!   preferences:{<pref-file>:{<key>:{type:<t>, value:<v>}}}}`
//! with `t` in boolean/int/long/float/string/string_set.
//! The Kotlin side still streams prefs in/out of SharedPreferences and zips
//! the file; this codec owns the document shape so both sides agree.

use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

/// Preference files the Kotlin exporter always includes (plus any extra
/// `shared_prefs/*.xml` files it discovers at export time).
pub const KNOWN_PREF_FILES: [&str; 17] = [
    "explorer_settings",
    "folder_colors",
    "folder_icons",
    "favorites",
    "column_visibility",
    "column_widths",
    "folder_view_modes",
    "folder_sort_params",
    "folder_grid_sizes",
    "folder_details_sizes",
    "folder_content_sizes",
    "pane_widths",
    "saf_storage",
    "game_saf_storage",
    "library",
    "network_storage",
    "network_storage_secure",
];

#[derive(Debug, Clone, PartialEq)]
pub enum PrefValue {
    Boolean(bool),
    Int(i32),
    Long(i64),
    Float(f64),
    Text(String),
    StringSet(Vec<String>),
}

impl PrefValue {
    pub fn type_name(&self) -> &'static str {
        match self {
            PrefValue::Boolean(_) => "boolean",
            PrefValue::Int(_) => "int",
            PrefValue::Long(_) => "long",
            PrefValue::Float(_) => "float",
            PrefValue::Text(_) => "string",
            PrefValue::StringSet(_) => "string_set",
        }
    }

    pub fn to_json_value(&self) -> Value {
        match self {
            PrefValue::Boolean(b) => json!(*b),
            PrefValue::Int(i) => json!(*i),
            PrefValue::Long(l) => json!(*l),
            PrefValue::Float(f) => json!(*f),
            PrefValue::Text(s) => json!(s),
            PrefValue::StringSet(set) => json!(set),
        }
    }

    pub fn from_typed(type_name: &str, value: &Value) -> Option<PrefValue> {
        match type_name {
            "boolean" => value.as_bool().map(PrefValue::Boolean),
            "int" => value.as_i64().map(|v| PrefValue::Int(v as i32)),
            "long" => value.as_i64().map(PrefValue::Long),
            "float" => value.as_f64().map(PrefValue::Float),
            "string" => value.as_str().map(|s| PrefValue::Text(s.to_string())),
            "string_set" => value.as_array().map(|arr| {
                PrefValue::StringSet(
                    arr.iter()
                        .filter_map(|v| v.as_str().map(|s| s.to_string()))
                        .collect(),
                )
            }),
            _ => None,
        }
    }
}

/// A whole backup document: pref-file -> key -> typed value.
pub type PrefDocument = BTreeMap<String, BTreeMap<String, PrefValue>>;

/// Serialize like the Kotlin exporter (version/app/exported_at/preferences).
pub fn export_json(prefs: &PrefDocument, exported_at_ms: i64) -> String {
    let mut preferences = Map::new();
    for (file, entries) in prefs {
        let mut file_obj = Map::new();
        for (key, value) in entries {
            file_obj.insert(
                key.clone(),
                json!({"type": value.type_name(), "value": value.to_json_value()}),
            );
        }
        preferences.insert(file.clone(), Value::Object(file_obj));
    }
    json!({
        "version": 1,
        "app": "ContinuumExplorer",
        "exported_at": exported_at_ms,
        "preferences": preferences,
    })
    .to_string()
}

/// Parse the Kotlin exporter's document. Unknown entry types are skipped,
/// mirroring the tolerant Kotlin import loop.
pub fn import_json(text: &str) -> Option<PrefDocument> {
    let root: Value = serde_json::from_str(text).ok()?;
    let preferences = root.get("preferences")?.as_object()?;
    let mut out: PrefDocument = BTreeMap::new();
    for (file, file_value) in preferences {
        let Some(entries) = file_value.as_object() else {
            continue;
        };
        let mut map = BTreeMap::new();
        for (key, item) in entries {
            let Some(type_name) = item.get("type").and_then(Value::as_str) else {
                continue;
            };
            let Some(value) = item.get("value") else {
                continue;
            };
            if let Some(parsed) = PrefValue::from_typed(type_name, value) {
                map.insert(key.clone(), parsed);
            }
        }
        out.insert(file.clone(), map);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_preserves_types() {
        let mut prefs: PrefDocument = BTreeMap::new();
        let mut explorer = BTreeMap::new();
        explorer.insert("dark".to_string(), PrefValue::Boolean(true));
        explorer.insert("font".to_string(), PrefValue::Int(3));
        explorer.insert("big".to_string(), PrefValue::Long(9_000_000_000));
        explorer.insert("scale".to_string(), PrefValue::Float(1.5));
        explorer.insert("name".to_string(), PrefValue::Text("hi".to_string()));
        explorer.insert(
            "folders".to_string(),
            PrefValue::StringSet(vec!["/a".to_string(), "/b".to_string()]),
        );
        prefs.insert("explorer_settings".to_string(), explorer);

        let json = export_json(&prefs, 123);
        assert!(json.contains("\"app\":\"ContinuumExplorer\""));
        let back = import_json(&json).expect("parse");
        assert_eq!(back, prefs);
    }

    #[test]
    fn known_files_match_kotlin_list() {
        assert_eq!(KNOWN_PREF_FILES.len(), 17);
        assert!(KNOWN_PREF_FILES.contains(&"network_storage_secure"));
    }
}
