//! 解析策略：auto → markitdown → docling → builtin。
//! sidecar 是可选增强；没装 Python 也能靠 builtin 处理 txt/md/pdf/docx/xlsx。

use crate::config::Parsing;
use anyhow::{anyhow, Result};
use calamine::Reader;
use serde_json::{json, Value};
use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone)]
pub struct Parsed {
    pub text: String,
    pub parser: String,
    pub meta: Value,
}

pub fn has_cmd(name: &str) -> bool {
    Command::new(name)
        .arg("--help")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

pub fn parse(path: &Path, cfg: &Parsing) -> Result<Parsed> {
    let strategy = if cfg.strategy == "auto" {
        if has_cmd("markitdown") {
            "markitdown"
        } else if has_cmd("docling") {
            "docling"
        } else {
            "builtin"
        }
    } else {
        cfg.strategy.as_str()
    };

    match strategy {
        "markitdown" => {
            let out = Command::new("markitdown").arg(path).output()?;
            if !out.status.success() {
                return Err(anyhow!(
                    "markitdown 失败: {}",
                    String::from_utf8_lossy(&out.stderr).chars().take(300).collect::<String>()
                ));
            }
            Ok(Parsed {
                text: String::from_utf8_lossy(&out.stdout).into_owned(),
                parser: "markitdown".into(),
                meta: json!({ "ocr": cfg.ocr }),
            })
        }
        "docling" => {
            let tmp = std::env::temp_dir().join(format!("kb-docling-{}", crate::db::new_id()));
            std::fs::create_dir_all(&tmp)?;
            let out = Command::new("docling")
                .arg(path)
                .arg("--output")
                .arg(&tmp)
                .output()?;
            if !out.status.success() {
                return Err(anyhow!(
                    "docling 失败: {}",
                    String::from_utf8_lossy(&out.stderr).chars().take(300).collect::<String>()
                ));
            }
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("doc");
            let md = tmp.join(format!("{stem}.md"));
            let text = if md.exists() {
                std::fs::read_to_string(&md)?
            } else {
                String::from_utf8_lossy(&out.stdout).into_owned()
            };
            let _ = std::fs::remove_dir_all(&tmp);
            Ok(Parsed {
                text,
                parser: "docling".into(),
                meta: json!({ "ocr": cfg.ocr }),
            })
        }
        _ => builtin(path),
    }
}

pub fn builtin(path: &Path) -> Result<Parsed> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let text = match ext.as_str() {
        "txt" | "md" | "markdown" | "json" | "yaml" | "yml" | "csv" | "log"
        | "rs" | "py" | "js" | "ts" | "go" | "java" | "c" | "h" | "cpp" | "toml" | "xml" | "html" => {
            std::fs::read_to_string(path)?
        }
        "pdf" => {
            let pages = pdf_extract::extract_text_by_pages(path)
                .map_err(|e| anyhow!("PDF 解析失败: {e}"))?;
            pages
                .iter()
                .enumerate()
                .map(|(i, p)| format!("\n<!-- page {} -->\n{}", i + 1, p))
                .collect::<Vec<_>>()
                .join("\n")
        }
        "docx" => {
            let bytes = std::fs::read(path)?;
            let docx = docx_rs::read_docx(&bytes).map_err(|e| anyhow!("DOCX 解析失败: {e}"))?;
            let mut lines = Vec::new();
            use docx_rs::{DocumentChild, ParagraphChild, RunChild};
            for child in &docx.document.children {
                if let DocumentChild::Paragraph(p) = child {
                    let mut line = String::new();
                    for pc in &p.children {
                        if let ParagraphChild::Run(r) = pc {
                            for rc in &r.children {
                                if let RunChild::Text(t) = rc {
                                    line.push_str(&t.text);
                                }
                            }
                        }
                    }
                    if !line.trim().is_empty() {
                        lines.push(line);
                    }
                }
            }
            lines.join("\n")
        }
        "xlsx" | "xlsm" | "xls" | "ods" => {
            let mut book = calamine::open_workbook_auto(path)
                .map_err(|e| anyhow!("表格解析失败: {e}"))?;
            let mut lines = Vec::new();
            for name in book.sheet_names().to_owned() {
                if let Ok(range) = book.worksheet_range(&name) {
                    lines.push(format!("## Sheet: {name}"));
                    for row in range.rows() {
                        let cells: Vec<String> = row
                            .iter()
                            .map(|c| match c {
                                calamine::Data::String(s) => s.clone(),
                                calamine::Data::Float(f) => f.to_string(),
                                calamine::Data::Int(i) => i.to_string(),
                                calamine::Data::Bool(b) => b.to_string(),
                                calamine::Data::DateTime(d) => format!("{d:?}"),
                                calamine::Data::Empty => String::new(),
                                _ => format!("{c:?}"),
                            })
                            .collect();
                        if cells.iter().any(|c| !c.trim().is_empty()) {
                            lines.push(cells.join("\t"));
                        }
                    }
                }
            }
            lines.join("\n")
        }
        _ => {
            let bytes = std::fs::read(path)?;
            if let Ok(s) = String::from_utf8(bytes) {
                s
            } else {
                return Err(anyhow!(
                    "内置解析器不支持 .{ext}，请安装 markitdown 或 docling（OCR 场景必需）"
                ));
            }
        }
    };
    Ok(Parsed {
        text,
        parser: format!("builtin:{ext}"),
        meta: json!({}),
    })
}

pub fn parse_text(text: &str) -> Parsed {
    Parsed {
        text: text.to_string(),
        parser: "text".into(),
        meta: json!({}),
    }
}
