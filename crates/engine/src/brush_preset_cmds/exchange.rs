//! Standalone InkPop brush sets embed tip, texture and dual-tip samples.
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::io::Write;

const FORMAT: &str = "inkpop-brush-library";
const MAX_BYTES: usize = 128 << 20;
const MAX_ITEMS: usize = 10_000;

#[derive(Serialize, Deserialize)]
struct Library<T> {
    format: String,
    version: u32,
    /// Present when the export target was a folder, even if it had no members.
    group: Option<String>,
    presets: Vec<T>,
}

struct BoundedBytes(Vec<u8>);
impl Write for BoundedBytes {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self.0.len().saturating_add(bytes.len()) > MAX_BYTES {
            return Err(std::io::Error::other("brush file exceeds 128 MiB"));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn export(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "brush.presets.export";
    let group = group_param(p, "group", CMD)?;
    let presets: Vec<_> = match (&group, p.get("name")) {
        (Some(group), None) => {
            group_block(s, group, CMD)?;
            s.tools.presets.iter().filter(|b| b.group == *group).collect()
        }
        (None, Some(_)) => vec![&s.tools.presets[find(s, p, "name", CMD)?]],
        _ => return Err(bad(CMD, "select one brush or one group")),
    };
    let count = presets.len();
    if count > MAX_ITEMS {
        return Err(bad(CMD, "too many brushes"));
    }
    let mut bytes = BoundedBytes(Vec::new());
    serde_json::to_writer(&mut bytes, &Library { format: FORMAT.into(), version: 1, group, presets }).map_err(|e| bad(CMD, e.to_string()))?;
    let text = String::from_utf8(bytes.0).map_err(|e| bad(CMD, e.to_string()))?;
    Ok(json!({"text":text,"count":count}))
}

fn import(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "brush.presets.import";
    let text = p.get("text").and_then(Value::as_str).ok_or_else(|| bad(CMD, "missing brush library text"))?;
    if text.len() > MAX_BYTES {
        return Err(bad(CMD, "brush file exceeds 128 MiB"));
    }
    let mut set: Library<BrushPreset> = serde_json::from_str(text).map_err(|e| bad(CMD, e.to_string()))?;
    if set.format != FORMAT || set.version != 1 || set.presets.len() > MAX_ITEMS {
        return Err(bad(CMD, "invalid brush library format, version or count"));
    }
    if set.group.as_ref().is_some_and(|g| g.chars().count() > MAX_NAME || g.trim() != g)
        || (set.group.as_deref().unwrap_or("").is_empty() && set.presets.is_empty())
    {
        return Err(bad(CMD, "invalid or missing brush group"));
    }
    let mut names: HashSet<_> = s.tools.presets.iter().map(|b| b.name.to_lowercase()).collect();
    for brush in &mut set.presets {
        if brush.name.trim().is_empty()
            || brush.name.chars().count() > MAX_NAME
            || brush.group.chars().count() > MAX_NAME
            || set.group.as_ref().is_some_and(|g| *g != brush.group)
        {
            return Err(bad(CMD, "invalid brush name or group"));
        }
        crate::brush_cmds::validate_brush_size(&brush.brush, CMD)?;
        let name = brush.name.trim().to_string();
        brush.name = name.clone();
        let mut suffix = 2;
        while !names.insert(brush.name.to_lowercase()) {
            let ending = format!(" {suffix}");
            brush.name = name.chars().take(MAX_NAME - ending.len()).collect::<String>() + &ending;
            suffix += 1;
        }
        brush.builtin = false;
    }
    if let Some(group) = set.group.filter(|g| !g.is_empty())
        && !s.tools.named_brush_groups.contains(&group)
    {
        if s.tools.named_brush_groups.len() >= crate::preset_store::MAX_GROUPS {
            return Err(bad(CMD, "too many brush groups"));
        }
        s.tools.named_brush_groups.push(group);
    }
    let count = set.presets.len();
    s.tools.presets.extend(set.presets);
    s.brush_presets_changed();
    Ok(json!({"count":count}))
}

pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: "brush.presets.export",
            label: "Export Selected Brushes",
            menu: &[],
            shortcut: None,
            params: r#"{"name":string | "group":string} → {text,count}"#,
            enabled: always,
            run: export,
            journal: false,
        },
        // Avoid retaining the entire binary-tip payload in the in-memory command journal.
        CommandSpec {
            id: "brush.presets.import",
            label: "Import Brushes",
            menu: &[],
            shortcut: None,
            params: r#"{"text":.inkbrushes JSON} → {count}"#,
            enabled: always,
            run: import,
            journal: false,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_paint::{GrayTile, TipShape};

    #[test]
    fn selected_brush_exchange_is_lossless_and_collision_safe() {
        let mut source = Session::new();
        let mut brush = BrushPreset { name: "Ink wash".into(), group: "Studio".into(), builtin: false, brush: Default::default() };
        brush.brush.tip = TipShape::Sampled(GrayTile::from_fn(3, 2, |x, y| (x + y) as f32 / 5.0));
        brush.brush.dual_brush.tip = brush.brush.tip.clone();
        source.tools.presets.push(brush.clone());
        source.execute("brush.presets.save", json!({"name":"Companion","group":"Studio"})).unwrap();
        source.execute("brush.presets.save", json!({"name":"Private"})).unwrap();
        let selected = source.execute("brush.presets.export", json!({"name":"Ink wash"})).unwrap();
        assert_eq!(selected["count"], 1);
        assert!(!selected["text"].as_str().unwrap().contains("Private"));
        let mut dest = Session::new();
        dest.execute("brush.presets.import", json!({"text":selected["text"]})).unwrap();
        assert!(dest.tools.presets.contains(&brush));
        let group = source.execute("brush.presets.export", json!({"group":"Studio"})).unwrap();
        assert_eq!(group["count"], 2);
        dest.execute("brush.presets.import", json!({"text":group["text"]})).unwrap();
        assert!(dest.tools.presets.contains(&brush));
        let mut second = brush.clone();
        second.name = "Ink wash 2".into();
        assert!(dest.tools.presets.contains(&second));
        assert!(dest.tools.presets.iter().any(|p| p.name == "Companion" && p.group == "Studio"));
        assert!(!dest.tools.presets.iter().any(|p| p.name == "Private"));
        let mut invalid: Value = serde_json::from_str(group["text"].as_str().unwrap()).unwrap();
        invalid["presets"][1]["name"] = json!("");
        let before = dest.tools.presets.clone();
        assert!(dest.execute("brush.presets.import", json!({"text":invalid.to_string()})).is_err());
        assert_eq!(before, dest.tools.presets);
    }

    #[test]
    fn empty_folder_exports_without_inventing_a_brush() {
        let mut source = Session::new();
        source.execute("brush.presets.newGroup", json!({"name":"Reserved"})).unwrap();
        let out = source.execute("brush.presets.export", json!({"group":"Reserved"})).unwrap();
        assert_eq!(out["count"], 0);
        let mut dest = Session::new();
        let count = dest.tools.presets.len();
        dest.execute("brush.presets.import", json!({"text":out["text"]})).unwrap();
        assert_eq!(dest.tools.presets.len(), count);
        assert_eq!(dest.tools.named_brush_groups, ["Reserved"]);
    }
}
