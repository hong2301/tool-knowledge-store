//! SQLite 存储层：一个文件里放元数据 + FTS5 + vec0。
//! schema 版本 / ID 生成 / 删除语义在代码里写死，不是配置项。

use crate::config::{Config, SCHEMA_VERSION};
use anyhow::{anyhow, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static SEQ: AtomicU64 = AtomicU64::new(0);

/// ULID-like：13 位毫秒时间戳 + 4 位序列 + 4 位随机尾巴，字典序≈时间序
pub fn new_id() -> String {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    let seq = SEQ.fetch_add(1, Ordering::Relaxed) & 0xffff;
    let tail = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .subsec_nanos()
        .wrapping_mul(2654435761) as u64
        & 0xffff;
    format!("{ms:013x}{seq:04x}{tail:04x}")
}

/// FTS 专用文本：CJK 逐字加空格，ASCII 原样。
/// 用 unicode61 分词后中文是单字 token，查询按字 OR 扩展，跨字召回不会为 0。
pub fn fts_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    for ch in text.chars() {
        if ch.is_alphanumeric() && !ch.is_ascii() {
            out.push(' ');
            out.push(ch);
            out.push(' ');
        } else {
            out.push(ch.to_ascii_lowercase());
        }
    }
    out
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

pub fn ensure_schema(db: &Connection, cfg: &Config) -> Result<()> {
    let v: i64 = db
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap_or(0);
    if v > SCHEMA_VERSION as i64 {
        return Err(anyhow!("库版本 {v} 高于程序版本 {SCHEMA_VERSION}，拒绝打开"));
    }
    if v == 1 {
        // v1 → v2：知识键 + 版本链（supersede）。旧行 doc_key 为空，行为不变。
        db.execute_batch(
            "ALTER TABLE document ADD COLUMN doc_key TEXT;
             ALTER TABLE document ADD COLUMN version INTEGER NOT NULL DEFAULT 1;
             ALTER TABLE document ADD COLUMN supersedes TEXT;
             ALTER TABLE document ADD COLUMN superseded_by TEXT;",
        )?;
    }
    db.execute_batch(
        r#"
        PRAGMA journal_mode=WAL;
        PRAGMA foreign_keys=ON;
        CREATE TABLE IF NOT EXISTS meta (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS collection (
            id TEXT PRIMARY KEY,
            name TEXT UNIQUE NOT NULL,
            kind TEXT NOT NULL,
            profile TEXT NOT NULL,
            config_json TEXT NOT NULL,
            created_at INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS document (
            id TEXT PRIMARY KEY,
            coll_id TEXT NOT NULL REFERENCES collection(id),
            source_type TEXT NOT NULL,
            title TEXT,
            blob_id TEXT,
            path TEXT,
            mime TEXT,
            sha256 TEXT,
            mtime INTEGER,
            size INTEGER,
            parser TEXT,
            config_hash TEXT NOT NULL,
            meta_json TEXT NOT NULL DEFAULT '{}',
            doc_key TEXT,
            version INTEGER NOT NULL DEFAULT 1,
            supersedes TEXT,
            superseded_by TEXT,
            status TEXT NOT NULL DEFAULT 'active',
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_doc_coll ON document(coll_id, status);
        CREATE UNIQUE INDEX IF NOT EXISTS idx_doc_key_active
            ON document(coll_id, doc_key) WHERE doc_key IS NOT NULL AND status='active';
        CREATE TABLE IF NOT EXISTS chunk (
            row_id INTEGER PRIMARY KEY AUTOINCREMENT,
            id TEXT UNIQUE NOT NULL,
            doc_id TEXT NOT NULL REFERENCES document(id),
            coll_id TEXT NOT NULL,
            parent_id TEXT,
            ord INTEGER NOT NULL,
            level TEXT NOT NULL,
            text TEXT NOT NULL,
            fts_text TEXT NOT NULL DEFAULT '',
            heading TEXT,
            page INTEGER,
            char_start INTEGER,
            char_end INTEGER,
            embedding BLOB,
            embed_dim INTEGER,
            status TEXT NOT NULL DEFAULT 'active'
        );
        CREATE INDEX IF NOT EXISTS idx_chunk_doc ON chunk(doc_id);
        CREATE INDEX IF NOT EXISTS idx_chunk_coll ON chunk(coll_id, status);
        CREATE VIRTUAL TABLE IF NOT EXISTS chunk_fts USING fts5(
            fts_text,
            content='chunk',
            content_rowid='row_id',
            tokenize='unicode61 remove_diacritics 2'
        );
        "#,
    )?;

    // vec0 的维度写死在表定义里；配置换了就重建索引表（chunk 里保留 BLOB 可 reindex）
    let dim = cfg.embedding.dim;
    let old: Option<String> = db
        .query_row("SELECT value FROM meta WHERE key='embed_dim'", [], |r| r.get(0))
        .optional()?;
    if old.as_deref() != Some(&dim.to_string()) {
        let has: bool = db.query_row(
            "SELECT 1 FROM sqlite_master WHERE type='table' AND name='chunk_vec'",
            [],
            |_| Ok(true),
        ).optional()?.unwrap_or(false);
        if has {
            db.execute("DROP TABLE chunk_vec", [])?;
        }
        db.execute(
            &format!("CREATE VIRTUAL TABLE chunk_vec USING vec0(embedding float[{dim}])"),
            [],
        )?;
        db.execute(
            "INSERT INTO meta(key,value) VALUES('embed_dim',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![dim.to_string()],
        )?;
    }
    db.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    Ok(())
}

#[derive(Debug, Clone)]
pub struct Collection {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub profile: String,
    pub cfg: Config,
    pub created_at: i64,
}

pub fn insert_collection(db: &Connection, name: &str, kind: &str, profile: &str, cfg: &Config) -> Result<Collection> {
    if !["personal", "org", "session"].contains(&kind) {
        return Err(anyhow!("collection kind 只能是 personal/org/session"));
    }
    let c = Collection {
        id: new_id(),
        name: name.into(),
        kind: kind.into(),
        profile: profile.into(),
        cfg: cfg.clone(),
        created_at: now_ms(),
    };
    db.execute(
        "INSERT INTO collection(id,name,kind,profile,config_json,created_at) VALUES(?1,?2,?3,?4,?5,?6)",
        params![c.id, c.name, c.kind, c.profile, serde_json::to_string(cfg)?, c.created_at],
    )?;
    Ok(c)
}

pub fn get_collection(db: &Connection, name: &str) -> Result<Option<Collection>> {
    db.query_row(
        "SELECT id,name,kind,profile,config_json,created_at FROM collection WHERE name=?1",
        params![name],
        |r| {
            let cfg_s: String = r.get(4)?;
            let cfg = serde_json::from_str(&cfg_s).map_err(|e| {
                rusqlite::Error::FromSqlConversionFailure(4, rusqlite::types::Type::Text, Box::new(e))
            })?;
            Ok(Collection {
                id: r.get(0)?,
                name: r.get(1)?,
                kind: r.get(2)?,
                profile: r.get(3)?,
                cfg,
                created_at: r.get(5)?,
            })
        },
    )
    .optional()
    .map_err(Into::into)
}

pub fn require_collection(db: &Connection, name: &str) -> Result<Collection> {
    get_collection(db, name)?.ok_or_else(|| anyhow!("collection 不存在: {name}"))
}

pub fn list_collections(db: &Connection) -> Result<Vec<Value>> {
    let mut st = db.prepare(
        "SELECT c.name,c.kind,c.profile,c.created_at,COUNT(d.id) \
         FROM collection c LEFT JOIN document d ON d.coll_id=c.id AND d.status='active' \
         GROUP BY c.id ORDER BY c.created_at",
    )?;
    let rows = st.query_map([], |r| {
        Ok(json!({
            "name": r.get::<_,String>(0)?,
            "kind": r.get::<_,String>(1)?,
            "profile": r.get::<_,String>(2)?,
            "created_at": r.get::<_,i64>(3)?,
            "documents": r.get::<_,i64>(4)?,
        }))
    })?;
    rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
}

#[derive(Debug, Clone)]
pub struct DocumentInsert {
    pub coll_id: String,
    pub source_type: String,
    pub title: Option<String>,
    pub blob_id: Option<String>,
    pub path: Option<String>,
    pub mime: Option<String>,
    pub sha256: Option<String>,
    pub mtime: Option<i64>,
    pub size: Option<i64>,
    pub parser: Option<String>,
    pub config_hash: String,
    pub meta: Value,
    /// 知识键：同一 collection 内唯一绑定一条 active 记录
    pub doc_key: Option<String>,
}

pub struct DocCreated {
    pub id: String,
    pub version: i64,
    pub supersedes: Option<String>,
}

pub fn insert_document(db: &Connection, d: &DocumentInsert) -> Result<DocCreated> {
    let id = new_id();
    let now = now_ms();
    let tx = db.unchecked_transaction()?;
    let (version, old_id) = match d.doc_key.as_deref() {
        Some(key) => {
            let old: Option<(String, i64)> = tx.query_row(
                "SELECT id,version FROM document WHERE coll_id=?1 AND doc_key=?2 AND status='active' LIMIT 1",
                params![d.coll_id, key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            ).optional()?;
            match old {
                Some((oid, v)) => (v + 1, Some(oid)),
                None => (1, None),
            }
        }
        None => (1, None),
    };
    // 先让旧版退位，避免唯一索引冲突（同一事务内）
    if let Some(oid) = &old_id {
        retire_document(&tx, oid, "superseded", Some(&id))?;
    }
    tx.execute(
        r#"INSERT INTO document
           (id,coll_id,source_type,title,blob_id,path,mime,sha256,mtime,size,parser,config_hash,meta_json,doc_key,version,supersedes,status,created_at,updated_at)
           VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,'active',?17,?17)"#,
        params![
            id, d.coll_id, d.source_type, d.title, d.blob_id, d.path, d.mime, d.sha256,
            d.mtime, d.size, d.parser, d.config_hash, d.meta.to_string(), d.doc_key,
            version, old_id, now
        ],
    )?;
    tx.commit()?;
    Ok(DocCreated { id, version, supersedes: old_id })
}

pub fn get_document(db: &Connection, id: &str) -> Result<Option<Value>> {
    db.query_row(
        "SELECT id,coll_id,source_type,title,blob_id,path,mime,sha256,mtime,size,parser,config_hash,meta_json,doc_key,version,supersedes,superseded_by,status,created_at,updated_at FROM document WHERE id=?1",
        params![id],
        |r| Ok(json!({
            "id": r.get::<_,String>(0)?, "coll_id": r.get::<_,String>(1)?,
            "source_type": r.get::<_,String>(2)?, "title": r.get::<_,Option<String>>(3)?,
            "blob_id": r.get::<_,Option<String>>(4)?, "path": r.get::<_,Option<String>>(5)?,
            "mime": r.get::<_,Option<String>>(6)?, "sha256": r.get::<_,Option<String>>(7)?,
            "mtime": r.get::<_,Option<i64>>(8)?, "size": r.get::<_,Option<i64>>(9)?,
            "parser": r.get::<_,Option<String>>(10)?, "config_hash": r.get::<_,String>(11)?,
            "meta": serde_json::from_str::<Value>(&r.get::<_,String>(12)?).unwrap_or(json!({})),
            "doc_key": r.get::<_,Option<String>>(13)?, "version": r.get::<_,i64>(14)?,
            "supersedes": r.get::<_,Option<String>>(15)?, "superseded_by": r.get::<_,Option<String>>(16)?,
            "status": r.get::<_,String>(17)?,
            "created_at": r.get::<_,i64>(18)?, "updated_at": r.get::<_,i64>(19)?,
        })),
    )
    .optional()
    .map_err(Into::into)
}

pub fn list_documents(db: &Connection, coll: &str, limit: i64) -> Result<Vec<Value>> {
    let mut st = db.prepare(
        "SELECT id,source_type,title,path,sha256,status,doc_key,version,superseded_by,created_at FROM document WHERE coll_id=?1 ORDER BY created_at DESC LIMIT ?2",
    )?;
    let rows = st.query_map(params![coll, limit], |r| Ok(json!({
        "id": r.get::<_,String>(0)?, "source_type": r.get::<_,String>(1)?,
        "title": r.get::<_,Option<String>>(2)?, "path": r.get::<_,Option<String>>(3)?,
        "sha256": r.get::<_,Option<String>>(4)?, "status": r.get::<_,String>(5)?,
        "doc_key": r.get::<_,Option<String>>(6)?, "version": r.get::<_,i64>(7)?,
        "superseded_by": r.get::<_,Option<String>>(8)?,
        "created_at": r.get::<_,i64>(9)?,
    })))?;
    rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
}

/// 让文档退位：从检索索引摘除，但保留原文与版本链。
pub fn retire_document(db: &Connection, id: &str, new_status: &str, superseded_by: Option<&str>) -> Result<()> {
    let txts: Vec<(i64, String)> = {
        let mut st = db.prepare("SELECT row_id,fts_text FROM chunk WHERE doc_id=?1 AND status='active'")?;
        let rows = st.query_map(params![id], |r| Ok((r.get::<_,i64>(0)?, r.get::<_,String>(1)?)))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    for (rid, text) in txts {
        db.execute(
            "INSERT INTO chunk_fts(chunk_fts,rowid,fts_text) VALUES('delete',?1,?2)",
            params![rid, text],
        )?;
        db.execute("DELETE FROM chunk_vec WHERE rowid=?1", params![rid])?;
    }
    db.execute("UPDATE chunk SET status=?1 WHERE doc_id=?2 AND status='active'", params![new_status, id])?;
    match superseded_by {
        Some(newer) => db.execute(
            "UPDATE document SET status=?1,superseded_by=?2,updated_at=?3 WHERE id=?4",
            params![new_status, newer, now_ms(), id],
        )?,
        None => db.execute(
            "UPDATE document SET status=?1,updated_at=?2 WHERE id=?3",
            params![new_status, now_ms(), id],
        )?,
    };
    Ok(())
}

pub fn soft_delete_document(db: &Connection, id: &str) -> Result<()> {
    retire_document(db, id, "deleted", None)
}

/// 按知识键查看版本链（新→旧）
pub fn history(db: &Connection, coll_id: &str, key: &str) -> Result<Vec<Value>> {
    let mut st = db.prepare(
        "SELECT id,title,doc_key,version,supersedes,superseded_by,status,created_at \
         FROM document WHERE coll_id=?1 AND doc_key=?2 ORDER BY version DESC",
    )?;
    let rows = st.query_map(params![coll_id, key], |r| Ok(json!({
        "id": r.get::<_,String>(0)?, "title": r.get::<_,Option<String>>(1)?,
        "doc_key": r.get::<_,String>(2)?, "version": r.get::<_,i64>(3)?,
        "supersedes": r.get::<_,Option<String>>(4)?,
        "superseded_by": r.get::<_,Option<String>>(5)?,
        "status": r.get::<_,String>(6)?, "created_at": r.get::<_,i64>(7)?,
    })))?;
    rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
}

pub struct ChunkInsert<'a> {
    pub id: &'a str,
    pub doc_id: &'a str,
    pub coll_id: &'a str,
    pub parent_id: Option<&'a str>,
    pub ord: i64,
    pub level: &'a str,
    pub text: &'a str,
    pub heading: Option<&'a str>,
    pub page: Option<i64>,
    pub char_start: i64,
    pub char_end: i64,
    pub embedding: Option<&'a [f32]>,
}

pub fn insert_chunk(db: &Connection, c: &ChunkInsert) -> Result<i64> {
    let blob = c.embedding.map(crate::embed::to_bytes);
    let dim = c.embedding.map(|v| v.len() as i64);
    db.execute(
        r#"INSERT INTO chunk(id,doc_id,coll_id,parent_id,ord,level,text,fts_text,heading,page,char_start,char_end,embedding,embed_dim,status)
           VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,'active')"#,
        params![c.id, c.doc_id, c.coll_id, c.parent_id, c.ord, c.level, c.text,
                fts_text(c.text), c.heading, c.page, c.char_start, c.char_end, blob, dim],
    )?;
    let rid = db.last_insert_rowid();
    db.execute(
        "INSERT INTO chunk_fts(rowid,fts_text) VALUES(?1,?2)",
        params![rid, fts_text(c.text)],
    )?;
    if let Some(v) = c.embedding {
        let js = serde_json::to_string(v)?;
        db.execute(
            "INSERT INTO chunk_vec(rowid,embedding) VALUES(?1,?2)",
            params![rid, js],
        )?;
    }
    Ok(rid)
}

pub fn chunk_by_id(db: &Connection, id: &str) -> Result<Option<Value>> {
    db.query_row(
        "SELECT c.id,c.doc_id,c.level,c.text,c.heading,c.page,c.char_start,c.char_end,d.title,d.path \
         FROM chunk c JOIN document d ON d.id=c.doc_id WHERE c.id=?1",
        params![id],
        |r| Ok(json!({
            "chunk_id": r.get::<_,String>(0)?, "doc_id": r.get::<_,String>(1)?,
            "level": r.get::<_,String>(2)?, "text": r.get::<_,String>(3)?,
            "heading": r.get::<_,Option<String>>(4)?, "page": r.get::<_,Option<i64>>(5)?,
            "char_start": r.get::<_,i64>(6)?, "char_end": r.get::<_,i64>(7)?,
            "title": r.get::<_,Option<String>>(8)?, "source": r.get::<_,Option<String>>(9)?,
        })),
    )
    .optional()
    .map_err(Into::into)
}

pub fn chunks_for_doc(db: &Connection, doc_id: &str) -> Result<Vec<(String, Vec<u8>)>> {
    let mut st = db.prepare("SELECT id,embedding FROM chunk WHERE doc_id=?1 AND embedding IS NOT NULL")?;
    let rows = st.query_map(params![doc_id], |r| Ok((r.get::<_,String>(0)?, r.get::<_,Vec<u8>>(1)?)))?;
    let out: Vec<(String, Vec<u8>)> = rows.collect::<rusqlite::Result<_>>()?;
    Ok(out)
}

pub fn update_chunk_embedding(db: &Connection, id: &str, v: &[f32], dim: usize) -> Result<()> {
    let rid: i64 = db.query_row("SELECT row_id FROM chunk WHERE id=?1", params![id], |r| r.get(0))?;
    db.execute("DELETE FROM chunk_vec WHERE rowid=?1", params![rid])?;
    db.execute(
        "UPDATE chunk SET embedding=?1,embed_dim=?2 WHERE id=?3",
        params![crate::embed::to_bytes(v), dim as i64, id],
    )?;
    db.execute(
        "INSERT INTO chunk_vec(rowid,embedding) VALUES(?1,?2)",
        params![rid, serde_json::to_string(v)?],
    )?;
    Ok(())
}

pub fn stats(db: &Connection) -> Result<Value> {
    let one = |sql: &str| -> rusqlite::Result<i64> { db.query_row(sql, [], |r| r.get(0)) };
    Ok(json!({
        "collections": one("SELECT COUNT(*) FROM collection")?,
        "documents": one("SELECT COUNT(*) FROM document WHERE status='active'")?,
        "chunks": one("SELECT COUNT(*) FROM chunk WHERE status='active'")?,
        "vectors": one("SELECT COUNT(*) FROM chunk WHERE embedding IS NOT NULL AND status='active'")?,
        "embed_dim": db.query_row("SELECT value FROM meta WHERE key='embed_dim'", [], |r| r.get::<_,String>(0))
            .unwrap_or_default().parse::<i64>().unwrap_or(0),
    }))
}
