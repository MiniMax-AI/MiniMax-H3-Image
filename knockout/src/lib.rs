pub mod fit;
pub mod frames;
pub mod ledger;
pub mod normalize;
pub mod plan;
pub mod rng;
pub mod types;

use std::path::Path;

/// Read a JSONL file into one value per line; a missing file is empty.
/// `what` names the file in parse errors.
pub fn read_jsonl<T: serde::de::DeserializeOwned>(path: &Path, what: &str) -> Result<Vec<T>, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("{what} {}: {e}", path.display())),
    };
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let v: T = serde_json::from_str(line)
            .map_err(|e| format!("{what} {} line {}: {e}", path.display(), i + 1))?;
        out.push(v);
    }
    Ok(out)
}

/// Append one JSON value as a line to `path` (created if missing).
pub fn append_jsonl(path: &Path, value: &serde_json::Value) -> Result<(), String> {
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let line = serde_json::to_string(value).map_err(|e| e.to_string())?;
    writeln!(f, "{line}").map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(())
}

/// Write a JSONL file (one compact JSON object per line).
pub fn write_jsonl<T: serde::Serialize>(path: &Path, items: &[T]) -> Result<(), String> {
    let mut s = String::new();
    for item in items {
        let line = serde_json::to_string(item).map_err(|e| e.to_string())?;
        s.push_str(&line);
        s.push('\n');
    }
    std::fs::write(path, s).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(())
}

/// Write pretty JSON (no trailing newline games: ends with a newline).
pub fn write_json(path: &Path, value: &serde_json::Value) -> Result<(), String> {
    let s = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    std::fs::write(path, format!("{s}\n")).map_err(|e| format!("{}: {e}", path.display()))
}