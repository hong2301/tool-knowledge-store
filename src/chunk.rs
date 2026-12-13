//! 切块策略：按标题/空行切单元 → 子块（含 overlap）→ 父块。
//! 父子块的 id / 映射由 kernel 生成，这里只产出文本片段和定位信息。

use crate::config::Chunking;

#[derive(Debug, Clone)]
pub struct Piece {
    pub level: String,
    pub text: String,
    pub heading: Option<String>,
    pub page: Option<i64>,
    pub char_start: i64,
    pub char_end: i64,
    /// 子块指向父块在 parents 数组里的下标
    pub parent_seq: Option<usize>,
}

#[derive(Debug, Clone)]
struct Unit {
    text: String,
    heading: Option<String>,
    page: Option<i64>,
    start: usize,
}

pub fn chunk(text: &str, cfg: &Chunking) -> Vec<Piece> {
    let units = units(text);
    if units.is_empty() {
        return Vec::new();
    }
    let child_chars = cfg.child_chars.max(80);
    let parent_chars = cfg.parent_chars.max(child_chars);
    let overlap = cfg.overlap.min(child_chars / 2);

    let mut children: Vec<Unit> = Vec::new();
    for u in &units {
        if u.text.chars().count() <= child_chars {
            children.push(u.clone());
            continue;
        }
        // 超长单元按字符滑窗切
        let chars: Vec<char> = u.text.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            let end = (i + child_chars).min(chars.len());
            children.push(Unit {
                text: chars[i..end].iter().collect(),
                heading: u.heading.clone(),
                page: u.page,
                start: u.start + i,
            });
            if end == chars.len() {
                break;
            }
            i = end.saturating_sub(overlap).max(i + 1);
        }
    }

    // 相邻短单元合并到 child_chars
    let mut merged: Vec<Unit> = Vec::new();
    for u in children {
        if let Some(last) = merged.last_mut() {
            if last.text.chars().count() + u.text.chars().count() + 1 <= child_chars
                && last.heading == u.heading
                && last.page == u.page
            {
                last.text.push('\n');
                last.text.push_str(&u.text);
                continue;
            }
        }
        merged.push(u);
    }

    // 父块：相邻子块合并到 parent_chars
    let mut parents: Vec<Unit> = Vec::new();
    let mut parent_seq_for = Vec::with_capacity(merged.len());
    for u in &merged {
        let can_join = parents.last().map_or(false, |p| {
            p.text.chars().count() + u.text.chars().count() + 1 <= parent_chars
        });
        if can_join {
            let p = parents.last_mut().unwrap();
            p.text.push('\n');
            p.text.push_str(&u.text);
            parent_seq_for.push(parents.len() - 1);
        } else {
            parents.push(u.clone());
            parent_seq_for.push(parents.len() - 1);
        }
    }

    let mut out = Vec::with_capacity(parents.len() + merged.len());
    for p in parents {
        let char_end = (p.start + p.text.chars().count()) as i64;
        out.push(Piece {
            level: "parent".into(),
            text: p.text,
            heading: p.heading,
            page: p.page,
            char_start: p.start as i64,
            char_end,
            parent_seq: None,
        });
    }
    for (i, c) in merged.into_iter().enumerate() {
        let char_end = (c.start + c.text.chars().count()) as i64;
        out.push(Piece {
            level: "child".into(),
            text: c.text,
            heading: c.heading,
            page: c.page,
            char_start: c.start as i64,
            char_end,
            parent_seq: Some(parent_seq_for[i]),
        });
    }
    out
}

fn units(text: &str) -> Vec<Unit> {
    let mut out: Vec<Unit> = Vec::new();
    let mut buf = String::new();
    let mut heading: Option<String> = None;
    let mut page: Option<i64> = None;
    let mut start = 0usize;
    let mut offset = 0usize;

    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("<!-- page ") {
            if let Some(num) = rest.strip_suffix(" -->") {
                if let Ok(n) = num.trim().parse::<i64>() {
                    if !buf.trim().is_empty() {
                        out.push(Unit { text: buf.trim().to_string(), heading: heading.clone(), page, start });
                        buf.clear();
                    }
                    page = Some(n);
                }
            }
        } else if trimmed.starts_with('#') && trimmed.len() > 1 {
            if !buf.trim().is_empty() {
                out.push(Unit { text: buf.trim().to_string(), heading: heading.clone(), page, start });
                buf.clear();
            }
            heading = Some(trimmed.trim_start_matches('#').trim().to_string());
            buf.push_str(trimmed);
            start = offset;
        } else if trimmed.is_empty() {
            if !buf.trim().is_empty() {
                out.push(Unit { text: buf.trim().to_string(), heading: heading.clone(), page, start });
                buf.clear();
            }
        } else {
            if buf.is_empty() {
                start = offset;
            }
            buf.push_str(line);
            buf.push('\n');
        }
        offset += line.len() + 1;
    }
    if !buf.trim().is_empty() {
        out.push(Unit { text: buf.trim().to_string(), heading, page, start });
    }
    out
}
