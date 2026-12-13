//! 内容寻址的原文件仓库：按 sha256 分两层目录，天然去重、cp -r 可搬。

use crate::config::hex;
use anyhow::{anyhow, Result};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub fn sha256(bytes: &[u8]) -> String {
    hex(Sha256::digest(bytes))
}

pub fn path(root: &Path, sha: &str) -> Result<PathBuf> {
    if sha.len() < 4 {
        return Err(anyhow!("非法 sha256: {sha}"));
    }
    Ok(root
        .join("data")
        .join("blobs")
        .join(&sha[0..2])
        .join(&sha[2..4])
        .join(sha))
}

/// 写入并返回 sha256；已存在则跳过（幂等摄取）
pub fn put(root: &Path, bytes: &[u8]) -> Result<String> {
    let sha = sha256(bytes);
    let p = path(root, &sha)?;
    if !p.exists() {
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&p, bytes)?;
    }
    Ok(sha)
}

pub fn get(root: &Path, sha: &str) -> Result<Vec<u8>> {
    let p = path(root, sha)?;
    Ok(std::fs::read(p)?)
}

pub fn exists(root: &Path, sha: &str) -> bool {
    path(root, sha).map(|p| p.exists()).unwrap_or(false)
}
