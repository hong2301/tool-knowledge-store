//! 检索管道：BM25 ∪ 向量 → RRF → 可选 rerank → 父子展开 → citation。

use crate::config::Config;
use crate::{db, embed};
use anyhow::Result;
use rusqlite::{params, Connection};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::time::Instant;

/// 给某个文档补算向量（reindex 也走这里）
pub fn embed_doc(db: &Connection, cfg: &Config, doc_id: &str) -> Result<usize> {
    let items = db::chunks_for_doc(db, doc_id)?;
    let mut n = 0;
    for (id, blob) in items {
        if !blob.is_empty() {
            continue;
        }
        let text: String = db.query_row("SELECT text FROM chunk WHERE id=?1", params![id], |r| r.get(0))?;
        match embed::embed_text(&cfg.embedding, &text) {
            Ok(v) => {
                db::update_chunk_embedding(db, &id, &v, cfg.embedding.dim)?;
                n += 1;
            }
            Err(e) => eprintln!("[kb] embedding 失败，chunk {id} 保留纯文本: {e}"),
        }
    }
    Ok(n)
}

/// 全库 reindex（换 embedding 模型 / 维度后）
pub fn reindex_all(db: &Connection, cfg: &Config, coll: Option<&str>) -> Result<Value> {
    let sql = match coll {
        Some(_) => "SELECT id FROM document WHERE coll_id=?1 AND status='active'",
        None => "SELECT id FROM document WHERE status='active'",
    };
    let mut st = db.prepare(sql)?;
    let ids: Vec<String> = if let Some(c) = coll {
        let rows = st.query_map(params![c], |r| r.get::<_, String>(0))?;
        rows.collect::<rusqlite::Result<_>>()?
    } else {
        let rows = st.query_map([], |r| r.get::<_, String>(0))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    let mut done = 0;
    for id in ids {
        done += embed_doc(db, cfg, &id)?;
    }
    Ok(json!({ "reindexed_chunks": done, "collections": coll }))
}

pub fn query(
    db: &Connection,
    coll: &str,
    cfg: &Config,
    q: &str,
) -> Result<Value> {
    let started = Instant::now();
    let stages: Vec<String> = cfg.retrieval.stages.clone();
    let top_k = cfg.retrieval.top_k;
    let mut used = Vec::new();
    let mut degraded = Vec::new();
    let mut lists: Vec<(String, f64, Vec<String>)> = Vec::new(); // (stage, weight, ranked ids)

    if stages.iter().any(|s| s == "bm25") {
        let phrase = fts_query(q);
        if !phrase.is_empty() {
        let mut st = db.prepare(
            "SELECT c.id, bm25(chunk_fts) AS s \
             FROM chunk_fts JOIN chunk c ON c.row_id=chunk_fts.rowid \
             JOIN document d ON d.id=c.doc_id AND d.status='active' \
             WHERE chunk_fts MATCH ?1 AND c.coll_id=?2 AND c.status='active' AND c.level='child' \
             ORDER BY s LIMIT ?3",
        )?;
        let rows = st.query_map(params![phrase, coll, top_k as i64], |r| r.get::<_, String>(0))?;
        let ids: Vec<String> = rows.collect::<rusqlite::Result<_>>()?;
        used.push("bm25".to_string());
        lists.push(("bm25".into(), cfg.retrieval.bm25_weight, ids));
        } else { used.push("bm25:empty-query".into()); }
    }

    if stages.iter().any(|s| s == "vector") {
        match embed::embed_text(&cfg.embedding, q) {
            Ok(vec) => {
                let js = serde_json::to_string(&vec)?;
                let mut st = db.prepare(
                    "SELECT c.id, v.distance \
                     FROM chunk_vec v JOIN chunk c ON c.row_id=v.rowid \
                     JOIN document d ON d.id=c.doc_id AND d.status='active' \
                     WHERE v.embedding MATCH ?1 AND c.coll_id=?2 AND c.status='active' AND c.level='child' \
                     AND k = ?3 \
                     ORDER BY v.distance",
                )?;
                let rows = st.query_map(params![js, coll, top_k as i64], |r| r.get::<_, String>(0))?;
                let ids: Vec<String> = rows.collect::<rusqlite::Result<_>>()?;
                used.push("vector".to_string());
                lists.push(("vector".into(), cfg.retrieval.vector_weight, ids));
            }
            Err(e) => {
                degraded.push(format!("vector: {e}"));
                eprintln!("[kb] 向量检索降级: {e}");
            }
        }
    }

    // RRF 融合
    let mut scores: HashMap<String, f64> = HashMap::new();
    for (_, weight, ids) in &lists {
        for (rank, id) in ids.iter().enumerate() {
            *scores.entry(id.clone()).or_insert(0.0) +=
                weight / (cfg.retrieval.rrf_k.max(1) as f64 + rank as f64 + 1.0);
        }
    }
    if !lists.is_empty() {
        used.push("rrf".into());
    }
    let mut ranked: Vec<(String, f64)> = scores.into_iter().collect();
    ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    ranked.truncate(cfg.rerank.top_n.max(top_k));

    // rerank（可选）
    if cfg.rerank.enabled && stages.iter().any(|s| s == "rerank") && !ranked.is_empty() {
        let docs: Vec<String> = ranked
            .iter()
            .filter_map(|(id, _)| db::chunk_by_id(db, id).ok().flatten())
            .map(|v| v["text"].as_str().unwrap_or("").to_string())
            .collect();
        match rerank(&cfg, q, &docs) {
            Ok(scores) => {
                for (i, (_, s)) in ranked.iter_mut().enumerate() {
                    let r = scores.get(i).copied().unwrap_or(0.0);
                    *s = *s * 0.7 + r as f64 * 0.3;
                }
                ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
                used.push("rerank".into());
            }
            Err(e) => degraded.push(format!("rerank: {e}")),
        }
    }

    ranked.truncate(top_k);
    let mut results = Vec::new();
    for (id, score) in ranked {
        let Some(mut item) = db::chunk_by_id(db, &id)? else { continue };
        let mut citation = Map::new();
        for k in ["doc_id", "title", "source", "page", "heading", "char_start", "char_end"] {
            if let Some(v) = item.get(k) {
                citation.insert(k.into(), v.clone());
            }
        }
        // 父子块展开
        if cfg.retrieval.parent_expand && stages.iter().any(|s| s == "parent") {
            let parent_id: Option<String> = db.query_row(
                "SELECT parent_id FROM chunk WHERE id=?1",
                params![id],
                |r| r.get(0),
            )?;
            if let Some(pid) = parent_id {
                if let Some(parent) = db::chunk_by_id(db, &pid)? {
                    item["parent_context"] = parent["text"].clone();
                    citation.insert("parent_chunk_id".into(), json!(pid));
                }
            }
            if !used.iter().any(|s| s == "parent") {
                used.push("parent".into());
            }
        }
        item["score"] = json!(score);
        item["citation"] = Value::Object(citation);
        results.push(item);
    }

    Ok(json!({
        "query": q,
        "collection": coll,
        "stages_used": used,
        "degraded": degraded,
        "took_ms": started.elapsed().as_millis(),
        "count": results.len(),
        "results": results,
    }))
}

/// 查询扩展：ASCII 词原样；CJK 逐字 OR（配合 fts_text 的逐字索引）
fn fts_query(q: &str) -> String {
    let mut terms: Vec<String> = Vec::new();
    let mut ascii = String::new();
    for ch in q.chars() {
        if ch.is_ascii_alphanumeric() {
            ascii.push(ch.to_ascii_lowercase());
        } else {
            if !ascii.is_empty() { terms.push(std::mem::take(&mut ascii)); }
            if ch.is_alphanumeric() || ch == '_' { terms.push(ch.to_string()); }
        }
    }
    if !ascii.is_empty() { terms.push(ascii); }
    terms.into_iter()
        .map(|t| format!("\"{}\"", t.replace('"', "")))
        .collect::<Vec<_>>()
        .join(" OR ")
}

fn rerank(cfg: &Config, query: &str, docs: &[String]) -> Result<Vec<f32>> {
    if cfg.rerank.url.is_empty() {
        return Err(anyhow::anyhow!("rerank.url 未配置"));
    }
    let key = std::env::var(&cfg.embedding.api_key_env).unwrap_or_default();
    let body = json!({
        "model": cfg.rerank.model,
        "query": query,
        "documents": docs,
    });
    let resp = ureq::post(&cfg.rerank.url)
        .set("Authorization", &format!("Bearer {key}"))
        .set("Content-Type", "application/json")
        .timeout(std::time::Duration::from_secs(20))
        .send_json(body)?;
    let v: Value = resp.into_json()?;
    let mut out = vec![0.0f32; docs.len()];
    if let Some(arr) = v["results"].as_array() {
        for r in arr {
            if let (Some(i), Some(s)) = (r["index"].as_u64(), r["relevance_score"].as_f64()) {
                if (i as usize) < out.len() {
                    out[i as usize] = s as f32;
                }
            }
        }
    }
    Ok(out)
}
