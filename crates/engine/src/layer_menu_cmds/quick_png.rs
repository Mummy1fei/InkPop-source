//! Batch layer PNG export, including portable names and exclusive file creation.

use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use super::{Document, EngineError, Layer, LayerId, Result, Session, Value, bad, isolated_layer_document, json, other};
use crate::file_cmds::{SaveOpts, encode, str_param};

pub(super) fn export(s: &Session, p: &Value, cmd: &str) -> Result<Value> {
    if p.get("path").is_some() || p.get("layer").is_some() {
        return Err(bad(cmd, "use either `layer` and `path`, or `layers` and `directory`"));
    }
    let ids = p.get("layers").and_then(Value::as_array).filter(|v| !v.is_empty()).ok_or_else(|| bad(cmd, "`layers` must be a nonempty array"))?;
    let dir = str_param(p, "directory", cmd)?;
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let available: HashMap<LayerId, &Layer> = doc.walk().into_iter().map(|(_, _, layer)| (layer.id, layer)).collect();
    if ids.len() > available.len() {
        return Err(bad(cmd, "too many layer IDs for this document"));
    }
    let mut seen = HashSet::with_capacity(ids.len());
    let layers = ids
        .iter()
        .map(|v| {
            let id = LayerId(v.as_u64().ok_or_else(|| bad(cmd, "`layers` must contain numeric layer IDs"))?);
            if !seen.insert(id) {
                return Err(bad(cmd, format!("layer {} is listed more than once", id.0)));
            }
            available.get(&id).copied().ok_or(EngineError::NoLayer(id))
        })
        .collect::<Result<Vec<_>>>()?;
    let mut destination = Destination::open(Path::new(dir))?;
    let mut files = Vec::new();
    let mut failures = Vec::new();
    // Encode one layer at a time so the peak memory usage stays close to single-layer export.
    for layer in layers {
        match export_one(doc, layer, &mut destination) {
            Ok(info) => files.push(info),
            Err(error) => failures.push(json!({"layer":layer.id.0, "name":layer.name, "error":error.to_string()})),
        }
    }
    Ok(json!({"requested":ids.len(), "exported":files.len(), "files":files, "failures":failures}))
}

fn export_one(doc: &Document, layer: &Layer, destination: &mut Destination<'_>) -> Result<Value> {
    let image = isolated_layer_document(doc, layer)?;
    let stem = png_stem(&layer.name);
    let (bytes, warnings) = encode(&image, &format!("{stem}.png"), SaveOpts::default())?;
    let path = destination.write(&stem, &bytes)?;
    Ok(json!({
        "layer": layer.id.0,
        "path": path.to_string_lossy(),
        "bytes": bytes.len(),
        "width": image.size.width,
        "height": image.size.height,
        "warnings": warnings,
    }))
}

fn png_stem(layer_name: &str) -> String {
    // Reserve component space for the extension and a disambiguating number.
    const MAX_STEM_BYTES: usize = 200;
    let mut stem = String::new();
    for ch in layer_name.trim().chars() {
        let ch = if ch.is_control() || matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { ch };
        if stem.len() + ch.len_utf8() > MAX_STEM_BYTES {
            break;
        }
        stem.push(ch);
    }
    let stem = stem.trim_matches(|ch: char| ch == '.' || ch.is_whitespace());
    if stem.is_empty() {
        return "Layer".into();
    }
    let device = stem.split('.').next().unwrap_or(stem).trim_end().to_ascii_uppercase();
    if matches!(device.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CLOCK$" | "CONIN$" | "CONOUT$")
        || device
            .strip_prefix("COM")
            .or_else(|| device.strip_prefix("LPT"))
            .is_some_and(|number| matches!(number, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"))
    {
        return format!("_{stem}");
    }
    stem.into()
}

struct Destination<'a> {
    dir: &'a Path,
    occupied: HashSet<String>,
    next_suffix: HashMap<String, usize>,
}

impl<'a> Destination<'a> {
    fn open(dir: &'a Path) -> Result<Self> {
        let list_error = |error| other(format!("cannot list PNG export folder {}: {error}", dir.display()));
        let mut occupied = HashSet::new();
        for entry in fs::read_dir(dir).map_err(list_error)? {
            let name = entry.map_err(list_error)?.file_name();
            occupied.insert(name.to_string_lossy().trim_end_matches(['.', ' ']).to_lowercase());
        }
        Ok(Self { dir, occupied, next_suffix: HashMap::new() })
    }

    fn write(&mut self, stem: &str, bytes: &[u8]) -> Result<PathBuf> {
        let suffix = self.next_suffix.entry(stem.to_lowercase()).or_insert(1);
        loop {
            let name = if *suffix == 1 { format!("{stem}.png") } else { format!("{stem}-{suffix}.png") };
            *suffix = suffix.checked_add(1).ok_or_else(|| other("could not choose an unused PNG filename"))?;
            if !self.occupied.insert(name.to_lowercase()) {
                continue;
            }
            let path = self.dir.join(name);
            // An exclusive create also protects a file added after the directory was listed.
            let mut file = match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(file) => file,
                Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(other(format!("cannot create {}: {error}", path.display()))),
            };
            if let Err(error) = file.write_all(bytes).and_then(|()| file.sync_all()) {
                drop(file);
                let cleanup = fs::remove_file(&path);
                return Err(other(match cleanup {
                    Ok(()) => format!("cannot write {}: {error}", path.display()),
                    Err(cleanup_error) => format!("cannot write {}: {error}; unable to remove incomplete file: {cleanup_error}", path.display()),
                }));
            }
            return Ok(path);
        }
    }
}

#[cfg(test)]
mod tests;
