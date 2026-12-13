//! 审计：data/audit.jsonl 追加写，字段格式写死（不可配置）。

use crate::db::now_ms;
use anyhow::Result;
use serde_json::{json, Value};
use std::io::Write;
use std::path::Path;

fn path(root: &Path) -> std::path::PathBuf {
    root.join("data").join("audit.jsonl")
}

pub fn actor() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_else(|_| "local".into())
}

pub fn append(root: &Path, action: &str, target: &str, detail: Value) -> Result<()> {
    let p = path(root);
    if let Some(parent) = p.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let line = json!({
        "ts": now_ms(),
        "actor": actor(),
        "action": action,
        "target": target,
        "detail": detail,
        "format": "jsonl-v1",
    });
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(p)?;
    writeln!(f, "{}", line)?;
    Ok(())
}

pub fn read(root: &Path, since: i64, limit: usize) -> Result<Vec<Value>> {
    let p = path(root);
    if !p.is_file() {
        return Ok(Vec::new());
    }
    let text = std::fs::read_to_string(p)?;
    let mut out: Vec<Value> = text
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| v["ts"].as_i64().unwrap_or(0) >= since)
        .collect();
    out.reverse();
    out.truncate(limit);
    Ok(out)
}
