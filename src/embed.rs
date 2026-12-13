//! 火山方舟 embedding（/embeddings/multimodal，默认 2048 维）。
//! 失败必须降级：返回 Err 由调用方决定退回关键词检索，不让 query 整体失败。

use crate::config::Embedding;
use anyhow::{anyhow, Result};
use serde_json::json;
use std::time::Duration;

pub fn embed_text(cfg: &Embedding, text: &str) -> Result<Vec<f32>> {
    let key = std::env::var(&cfg.api_key_env)
        .map_err(|_| anyhow!("环境变量 {} 未设置（embedding 不可用，检索将降级为 BM25）", cfg.api_key_env))?;
    let url = format!("{}/embeddings/multimodal", cfg.base_url.trim_end_matches('/'));
    let body = json!({
        "model": cfg.model,
        "input": [{ "type": "text", "text": text }],
    });

    let mut last = String::new();
    for attempt in 0..3u32 {
        let resp = ureq::post(&url)
            .set("Authorization", &format!("Bearer {key}"))
            .set("Content-Type", "application/json")
            .timeout(Duration::from_secs(20))
            .send_json(body.clone());
        match resp {
            Ok(r) => {
                let v: serde_json::Value = r.into_json()?;
                let arr = v["data"]["embedding"]
                    .as_array()
                    .or_else(|| v["data"][0]["embedding"].as_array())
                    .ok_or_else(|| anyhow!("响应里没有 embedding: {}", v))?;
                let vec: Vec<f32> = arr
                    .iter()
                    .filter_map(|x| x.as_f64().map(|f| f as f32))
                    .collect();
                if vec.is_empty() {
                    return Err(anyhow!("embedding 为空"));
                }
                if vec.len() != cfg.dim {
                    return Err(anyhow!(
                        "embedding 维度不符：配置 {} 实际 {}（请检查 profile）",
                        cfg.dim,
                        vec.len()
                    ));
                }
                return Ok(vec);
            }
            Err(ureq::Error::Status(code, r)) => {
                let txt = r.into_string().unwrap_or_default();
                last = format!("HTTP {code}: {}", txt.chars().take(160).collect::<String>());
                if !(code == 429 || (500..600).contains(&code)) {
                    return Err(anyhow!(last));
                }
                std::thread::sleep(Duration::from_secs(1 + attempt as u64));
            }
            Err(e) => {
                last = e.to_string();
                std::thread::sleep(Duration::from_secs(1));
            }
        }
    }
    Err(anyhow!("embedding 重试 3 次仍失败: {last}"))
}

pub fn to_bytes(v: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(v.len() * 4);
    for f in v {
        out.extend_from_slice(&f.to_le_bytes());
    }
    out
}

pub fn from_bytes(b: &[u8]) -> Vec<f32> {
    b.chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect()
}

pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let mut dot = 0.0f64;
    let mut na = 0.0f64;
    let mut nb = 0.0f64;
    for (x, y) in a.iter().zip(b) {
        let x = *x as f64;
        let y = *y as f64;
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    if na == 0.0 || nb == 0.0 {
        0.0
    } else {
        (dot / (na.sqrt() * nb.sqrt())) as f32
    }
}
