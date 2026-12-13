//! knowledge-store：参数驱动、单文件夹可移植的知识库内核。
//! CLI / HTTP API / MCP 都是这层 CommandBus 的薄适配器。

pub mod api;
pub mod audit;
pub mod blob;
pub mod chunk;
pub mod config;
pub mod db;
pub mod embed;
pub mod mcp;
pub mod parse;
pub mod search;

use anyhow::{anyhow, Result};
use config::Config;
use parse::Parsed;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

/// 只调用一次：把 sqlite-vec 注册为 SQLite 自动扩展。
pub fn init_sqlite_vec() {
    unsafe {
        rusqlite::ffi::sqlite3_auto_extension(Some(std::mem::transmute(
            sqlite_vec::sqlite3_vec_init as *const (),
        )));
    }
}

pub struct Kernel {
    pub root: PathBuf,
    pub cfg: Config,
    db: Mutex<Connection>,
}

impl Kernel {
    fn db(&self) -> Result<MutexGuard<'_, Connection>> {
        self.db
            .lock()
            .map_err(|e| anyhow!("数据库锁被污染: {e}"))
    }

    /// 初始化一个新目录（已存在也不会覆盖用户数据）
    pub fn init(root: &Path, profile: &str, overrides: &[String]) -> Result<Self> {
        std::fs::create_dir_all(root.join("data").join("blobs"))?;
        config::write_default_profiles(root)?;
        let cfg = config::resolve(root, profile, overrides)?;
        let cfg_file = root.join("data").join("config.json");
        if !cfg_file.exists() {
            std::fs::write(&cfg_file, serde_json::to_string_pretty(&cfg)?)?;
        }
        let k = Self::open_inner(root, cfg)?;
        audit::append(root, "init", &root.display().to_string(), json!({"profile": profile}))?;
        Ok(k)
    }

    pub fn open(root: &Path, profile: &str, overrides: &[String]) -> Result<Self> {
        if !root.join("data").is_dir() {
            return Err(anyhow!("{} 未初始化，请先 kb init --data {}", root.display(), root.display()));
        }
        let cfg = config::resolve(root, profile, overrides)?;
        Self::open_inner(root, cfg)
    }

    fn open_inner(root: &Path, cfg: Config) -> Result<Self> {
        init_sqlite_vec();
        let db = Connection::open(root.join("data").join("kb.sqlite"))?;
        db::ensure_schema(&db, &cfg)?;
        Ok(Self {
            root: root.to_path_buf(),
            cfg,
            db: Mutex::new(db),
        })
    }

    fn coll(&self, name: &str) -> Result<db::Collection> {
        db::require_collection(&*self.db()?, name)
    }

    pub fn coll_create(&self, name: &str, kind: &str, profile: &str, overrides: &[String]) -> Result<Value> {
        let cfg = config::resolve(&self.root, profile, overrides)?;
        let c = db::insert_collection(&*self.db()?, name, kind, profile, &cfg)?;
        audit::append(&self.root, "coll.create", name, json!({"kind": kind, "profile": profile, "config_hash": cfg.hash()?}))?;
        Ok(json!({"name": c.name, "kind": c.kind, "profile": c.profile, "config_hash": cfg.hash()?}))
    }

    pub fn coll_list(&self) -> Result<Value> {
        Ok(json!({"collections": db::list_collections(&*self.db()?)?}))
    }

    /// 集合级 TTL：过期软删除（tombstone，不物理删）
    fn enforce_lifecycle(&self, c: &db::Collection) -> Result<usize> {
        let Some(ttl) = c.cfg.lifecycle.ttl.as_deref() else { return Ok(0) };
        let mult = if let Some(n) = ttl.strip_suffix('d') { n.parse::<i64>().ok().map(|v| v * 86_400_000) }
            else if let Some(n) = ttl.strip_suffix('h') { n.parse::<i64>().ok().map(|v| v * 3_600_000) }
            else if let Some(n) = ttl.strip_suffix('m') { n.parse::<i64>().ok().map(|v| v * 60_000) }
            else { None };
        let Some(ms) = mult else { return Ok(0) };
        let db = self.db()?;
        let ids: Vec<String> = {
            let mut st = db.prepare("SELECT id FROM document WHERE coll_id=?1 AND status='active' AND created_at<?2")?;
            let rows = st.query_map(params![c.id, db::now_ms() - ms], |r| r.get::<_, String>(0))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let n = ids.len();
        for id in ids {
            db::soft_delete_document(&*db, &id)?;
        }
        if n > 0 {
            audit::append(&self.root, "lifecycle.expire", &c.name, json!({"count": n, "action": c.cfg.lifecycle.on_expire}))?;
        }
        Ok(n)
    }

    fn store(
        &self,
        c: &db::Collection,
        parsed: Parsed,
        source_type: &str,
        title: Option<String>,
        blob_id: Option<String>,
        path: Option<String>,
        mime: Option<String>,
        sha256: Option<String>,
        mtime: Option<i64>,
        size: Option<i64>,
        key: Option<String>,
    ) -> Result<Value> {
        let cfg_hash = c.cfg.hash()?;
        let doc = db::DocumentInsert {
            coll_id: c.id.clone(),
            source_type: source_type.into(),
            title,
            blob_id,
            path,
            mime,
            sha256,
            mtime,
            size,
            parser: Some(parsed.parser.clone()),
            config_hash: cfg_hash.clone(),
            meta: parsed.meta,
            doc_key: key.clone(),
        };
        let pieces = chunk::chunk(&parsed.text, &c.cfg.chunking);
        // 幂等：同样内容 + 同样配置 + 同样解析器 → 不再重复入库
        if let Some(sha) = doc.sha256.as_deref() {
            let exists: Option<String> = self.db()?.query_row(
                "SELECT id FROM document WHERE coll_id=?1 AND sha256=?2 AND config_hash=?3 AND status='active' LIMIT 1",
                params![c.id, sha, cfg_hash],
                |r| r.get(0),
            ).optional()?;
            if let Some(id) = exists {
                return Ok(json!({"skipped": true, "reason": "duplicate", "document_id": id}));
            }
        }
        let created = db::insert_document(&*self.db()?, &doc)?;
        let doc_id = created.id.clone();

        let parent_count = pieces.iter().filter(|p| p.level == "parent").count();
        let total_pieces = pieces.len();
        let parent_ids: Vec<String> = (0..parent_count).map(|_| db::new_id()).collect();
        let has_key = std::env::var(&c.cfg.embedding.api_key_env).is_ok();
        let mut embedded = 0usize;
        let db = self.db()?;
        for (i, p) in pieces.into_iter().enumerate() {
            let (id, parent_id) = if p.level == "parent" {
                (parent_ids[i].clone(), None)
            } else {
                (db::new_id(), p.parent_seq.and_then(|s| parent_ids.get(s)).cloned())
            };
            let vec = if p.level == "child" && has_key {
                match embed::embed_text(&c.cfg.embedding, &p.text) {
                    Ok(v) => { embedded += 1; Some(v) }
                    Err(e) => { eprintln!("[kb] embedding 失败（降级为 BM25）: {e}"); None }
                }
            } else { None };
            db::insert_chunk(&db, &db::ChunkInsert {
                id: &id,
                doc_id: &created.id,
                coll_id: &c.id,
                parent_id: parent_id.as_deref(),
                ord: i as i64,
                level: &p.level,
                text: &p.text,
                heading: p.heading.as_deref(),
                page: p.page,
                char_start: p.char_start,
                char_end: p.char_end,
                embedding: vec.as_deref(),
            })?;
        }
        drop(db);
        audit::append(&self.root,
            if created.supersedes.is_some() { "document.supersede" } else { "document.add" },
            &doc_id, json!({
                "collection": c.name, "source_type": source_type, "parser": parsed.parser,
                "embedded_chunks": embedded, "config_hash": cfg_hash,
                "doc_key": key, "version": created.version, "supersedes": created.supersedes,
            }))?;
        Ok(json!({
            "document_id": doc_id,
            "collection": c.name,
            "doc_key": doc.doc_key,
            "version": created.version,
            "supersedes": created.supersedes,
            "chunks": total_pieces,
            "embedded_chunks": embedded,
            "parser": parsed.parser,
        }))
    }

    pub fn add_text(&self, coll_name: &str, text: &str, title: Option<String>, key: Option<String>) -> Result<Value> {
        let c = self.coll(coll_name)?;
        self.enforce_lifecycle(&c)?;
        self.store(&c, parse::parse_text(text), "text", title, None, None, None, None, None, None, key)
    }

    pub fn ingest_path(&self, coll_name: &str, path: &Path, title: Option<String>, key: Option<String>) -> Result<Value> {
        let c = self.coll(coll_name)?;
        self.enforce_lifecycle(&c)?;
        let bytes = std::fs::read(path)?;
        let sha = blob::sha256(&bytes);
        let cfg_hash = c.cfg.hash()?;
        let dup: Option<String> = self.db()?.query_row(
            "SELECT id FROM document WHERE coll_id=?1 AND sha256=?2 AND config_hash=?3 AND status='active' LIMIT 1",
            params![c.id, sha, cfg_hash], |r| r.get(0),
        ).optional()?;
        if let Some(id) = dup {
            return Ok(json!({"skipped": true, "reason": "duplicate", "document_id": id}));
        }
        let blob_id = blob::put(&self.root, &bytes)?;
        let parsed = parse::parse(path, &c.cfg.parsing)?;
        let mime = mime_guess(path);
        let mtime = std::fs::metadata(path).ok().and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64);
        self.store(&c, parsed, "file", title, Some(blob_id),
            Some(path.to_string_lossy().into_owned()), Some(mime), Some(sha), mtime, Some(bytes.len() as i64), key)
    }

    pub fn query(&self, coll_name: &str, q: &str) -> Result<Value> {
        let c = self.coll(coll_name)?;
        self.enforce_lifecycle(&c)?;
        let mut r = search::query(&*self.db()?, &c.id, &c.cfg, q)?;
        r["collection"] = json!(coll_name);
        Ok(r)
    }

    pub fn get(&self, id: &str) -> Result<Value> {
        let d = db::get_document(&*self.db()?, id)?
            .ok_or_else(|| anyhow!("document 不存在: {id}"))?;
        let chunks: Vec<Value> = {
            let db = self.db()?;
            let mut st = db.prepare("SELECT id,level,text,heading,page FROM chunk WHERE doc_id=?1 ORDER BY ord")?;
            let rows = st.query_map(params![id], |r| Ok(json!({
                "id": r.get::<_,String>(0)?, "level": r.get::<_,String>(1)?,
                "text": r.get::<_,String>(2)?, "heading": r.get::<_,Option<String>>(3)?,
                "page": r.get::<_,Option<i64>>(4)?,
            })))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        Ok(json!({"document": d, "chunks": chunks}))
    }

    pub fn list(&self, coll_name: &str, limit: i64) -> Result<Value> {
        let c = self.coll(coll_name)?;
        Ok(json!({"documents": db::list_documents(&*self.db()?, &c.id, limit)?}))
    }

    /// 按知识键查看版本链：旧版标 superseded，新版 active
    pub fn history(&self, coll_name: &str, key: &str) -> Result<Value> {
        let c = self.coll(coll_name)?;
        Ok(json!({
            "collection": coll_name, "key": key,
            "versions": db::history(&*self.db()?, &c.id, key)?,
        }))
    }

    pub fn delete(&self, id: &str) -> Result<Value> {
        let d = db::get_document(&*self.db()?, id)?
            .ok_or_else(|| anyhow!("document 不存在: {id}"))?;
        db::soft_delete_document(&*self.db()?, id)?;
        audit::append(&self.root, "document.delete", id, json!({"semantics": "tombstone", "title": d["title"]}))?;
        Ok(json!({"document_id": id, "status": "deleted", "semantics": "tombstone"}))
    }

    pub fn reindex(&self, coll_name: Option<&str>) -> Result<Value> {
        let cfg = match coll_name {
            Some(n) => self.coll(n)?.cfg,
            None => self.cfg.clone(),
        };
        let r = search::reindex_all(&*self.db()?, &cfg, coll_name)?;
        audit::append(&self.root, "reindex", coll_name.unwrap_or("*"), r.clone())?;
        Ok(r)
    }

    pub fn stats(&self) -> Result<Value> {
        let mut s = db::stats(&*self.db()?)?;
        s["root"] = json!(self.root.display().to_string());
        s["profile_config_hash"] = json!(self.cfg.hash()?);
        Ok(s)
    }

    pub fn audit_list(&self, since: i64, limit: usize) -> Result<Value> {
        Ok(json!({"events": audit::read(&self.root, since, limit)?}))
    }
}

fn mime_guess(path: &Path) -> String {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase().as_str() {
        "pdf" => "application/pdf",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "md" | "markdown" => "text/markdown",
        "json" => "application/json",
        _ => "text/plain",
    }.into()
}
