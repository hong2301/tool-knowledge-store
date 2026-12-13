//! 配置：base profile → 场景 profile → config.json → 环境变量 → CLI override。
//!
//! 企业级参数化的边界：只有 chunking / retrieval / lifecycle 三个策略旋钮可覆盖；
//! schema 版本、ID 生成、审计格式、删除语义是不可变不变量，任何来源都不能改。

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::Digest;
use std::path::Path;

pub const SCHEMA_VERSION: u32 = 2; // v2: 知识键 + supersede 版本链
pub const ID_SCHEME: &str = "ulid-like-ms-hex";
pub const AUDIT_FORMAT: &str = "jsonl-v1";
pub const DELETE_SEMANTICS: &str = "tombstone";

const IMMUTABLE: [&str; 4] = [
    "immutables.schema_version",
    "immutables.id_scheme",
    "immutables.audit_format",
    "immutables.delete_semantics",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub immutables: Immutables,
    #[serde(default)]
    pub chunking: Chunking,
    #[serde(default)]
    pub retrieval: Retrieval,
    #[serde(default)]
    pub lifecycle: Lifecycle,
    #[serde(default)]
    pub parsing: Parsing,
    #[serde(default)]
    pub embedding: Embedding,
    #[serde(default)]
    pub rerank: Rerank,
    #[serde(default)]
    pub server: Server,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Immutables {
    pub schema_version: u32,
    pub id_scheme: String,
    pub audit_format: String,
    pub delete_semantics: String,
}
impl Default for Immutables {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            id_scheme: ID_SCHEME.into(),
            audit_format: AUDIT_FORMAT.into(),
            delete_semantics: DELETE_SEMANTICS.into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Chunking {
    pub strategy: String,
    pub parent_chars: usize,
    pub child_chars: usize,
    pub overlap: usize,
}
impl Default for Chunking {
    fn default() -> Self {
        Self {
            strategy: "heading-recursive".into(),
            parent_chars: 1600,
            child_chars: 400,
            overlap: 80,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Retrieval {
    pub stages: Vec<String>,
    pub top_k: usize,
    pub rrf_k: usize,
    pub bm25_weight: f64,
    pub vector_weight: f64,
    pub parent_expand: bool,
}
impl Default for Retrieval {
    fn default() -> Self {
        Self {
            stages: vec![
                "bm25".into(),
                "vector".into(),
                "rrf".into(),
                "parent".into(),
            ],
            top_k: 8,
            rrf_k: 60,
            bm25_weight: 1.0,
            vector_weight: 1.0,
            parent_expand: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Lifecycle {
    /// null = 永久保留；否则形如 30d / 12h / 90m
    pub ttl: Option<String>,
    pub on_expire: String,
}
impl Default for Lifecycle {
    fn default() -> Self {
        Self {
            ttl: None,
            on_expire: "archive".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Parsing {
    /// auto | markitdown | docling | builtin
    pub strategy: String,
    pub ocr: bool,
}
impl Default for Parsing {
    fn default() -> Self {
        Self {
            strategy: "auto".into(),
            ocr: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Embedding {
    pub provider: String,
    pub base_url: String,
    pub model: String,
    pub dim: usize,
    pub api_key_env: String,
}
impl Default for Embedding {
    fn default() -> Self {
        Self {
            provider: "ark".into(),
            base_url: "https://ark.cn-beijing.volces.com/api/v3".into(),
            // 火山必须填推理接入点 ep-xxx（Doubao-embedding-vision，2048 维）；
            // 直接填模型名会报 InvalidEndpointOrModel.NotFound。
            model: "ep-20261128210118-57jl6".into(),
            dim: 2048,
            api_key_env: "ARK_API_KEY".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Rerank {
    pub enabled: bool,
    pub url: String,
    pub model: String,
    pub top_n: usize,
}
impl Default for Rerank {
    fn default() -> Self {
        Self {
            enabled: false,
            url: String::new(),
            model: String::new(),
            top_n: 8,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Server {
    /// 变量名，不把 token 写进配置文件
    pub api_token_env: String,
}
impl Default for Server {
    fn default() -> Self {
        Self {
            api_token_env: "KB_API_TOKEN".into(),
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            immutables: Immutables::default(),
            chunking: Chunking::default(),
            retrieval: Retrieval::default(),
            lifecycle: Lifecycle::default(),
            parsing: Parsing::default(),
            embedding: Embedding::default(),
            rerank: Rerank::default(),
            server: Server::default(),
        }
    }
}

impl Config {
    pub fn hash(&self) -> Result<String> {
        let s = serde_json::to_string(self)?;
        Ok(hex(&sha2::Sha256::digest(s.as_bytes())))
    }

    pub fn validate(&self) -> Result<()> {
        if self.immutables.schema_version != SCHEMA_VERSION
            || self.immutables.id_scheme != ID_SCHEME
            || self.immutables.audit_format != AUDIT_FORMAT
            || self.immutables.delete_semantics != DELETE_SEMANTICS
        {
            return Err(anyhow!("不可变不变量被修改：schema/id/审计格式/删除语义"));
        }
        if self.chunking.child_chars == 0 || self.chunking.parent_chars < self.chunking.child_chars {
            return Err(anyhow!("chunking: parent_chars 必须 >= child_chars > 0"));
        }
        if !["auto", "markitdown", "docling", "builtin"].contains(&self.parsing.strategy.as_str()) {
            return Err(anyhow!("parsing.strategy 只能是 auto/markitdown/docling/builtin"));
        }
        for s in &self.retrieval.stages {
            if !["bm25", "vector", "rrf", "rerank", "parent"].contains(&s.as_str()) {
                return Err(anyhow!("未知 retrieval stage: {s}"));
            }
        }
        if self.embedding.dim == 0 {
            return Err(anyhow!("embedding.dim 必须 > 0"));
        }
        Ok(())
    }
}

pub fn hex(bytes: impl AsRef<[u8]>) -> String {
    use std::fmt::Write;
    let mut s = String::with_capacity(bytes.as_ref().len() * 2);
    for b in bytes.as_ref() {
        let _ = write!(s, "{b:02x}");
    }
    s
}

/// 深合并：src 覆盖 dst（对象递归，其他类型整体替换）
fn deep_merge(dst: &mut Map<String, Value>, src: Map<String, Value>) {
    for (k, v) in src {
        match v {
            Value::Object(s) => match dst.get_mut(&k) {
                Some(Value::Object(d)) => deep_merge(d, s),
                _ => { dst.insert(k, Value::Object(s)); }
            },
            other => { dst.insert(k, other); }
        }
    }
}

fn set_path(root: &mut Map<String, Value>, path: &str, value: Value) -> Result<()> {
    if IMMUTABLE.contains(&path) {
        return Err(anyhow!("不可变字段不可覆盖: {path}"));
    }
    let parts: Vec<&str> = path.split('.').collect();
    if parts.is_empty() || parts.iter().any(|p| p.is_empty()) {
        return Err(anyhow!("非法 override 路径: {path}"));
    }
    let mut cur = root;
    for p in &parts[..parts.len() - 1] {
        let entry = cur
            .entry(*p)
            .or_insert_with(|| Value::Object(Map::new()));
        if !entry.is_object() {
            return Err(anyhow!("override 路径冲突: {path}"));
        }
        cur = entry.as_object_mut().unwrap();
    }
    cur.insert(parts[parts.len() - 1].into(), value);
    Ok(())
}

/// `key=value` 里的 value 自动识别 JSON（数组/对象/数字/布尔/null），否则当字符串
fn parse_override_value(s: &str) -> Value {
    let t = s.trim();
    if t.starts_with('[') || t.starts_with('{') || t == "true" || t == "false" || t == "null" || t.parse::<f64>().is_ok() {
        if let Ok(v) = serde_json::from_str(t) {
            return v;
        }
    }
    Value::String(t.to_string())
}

fn load_profile(root: &Path, name: &str, seen: &mut Vec<String>) -> Result<Map<String, Value>> {
    if seen.iter().any(|n| n == name) {
        return Err(anyhow!("profile 循环继承: {}", seen.join(" -> ")));
    }
    seen.push(name.into());
    let file = root.join("profiles").join(format!("{name}.yaml"));
    if !file.is_file() {
        return Err(anyhow!("找不到 profile: {}", file.display()));
    }
    let text = std::fs::read_to_string(&file)?;
    let v: Value = serde_yml::from_str(&text)?;
    let mut map = match v {
        Value::Object(m) => m,
        _ => return Err(anyhow!("profile 必须是对象: {}", file.display())),
    };
    let parent = map
        .remove("extends")
        .and_then(|v| v.as_str().map(|s| s.to_string()));
    let mut merged = match parent {
        Some(p) => load_profile(root, &p, seen)?,
        None => Map::new(),
    };
    deep_merge(&mut merged, map);
    Ok(merged)
}

/// 解析生效配置。overrides 形如 `chunking.child_chars=400`
pub fn resolve(root: &Path, profile: &str, overrides: &[String]) -> Result<Config> {
    let v = serde_json::to_value(Config::default())?;
    let mut root_map = match v {
        Value::Object(m) => m,
        _ => unreachable!(),
    };
    let profile_map = load_profile(root, profile, &mut Vec::new())?;
    deep_merge(&mut root_map, profile_map);

    let local = root.join("data").join("config.json");
    if local.is_file() {
        let txt = std::fs::read_to_string(&local)?;
        let lm: Map<String, Value> = serde_json::from_str(&txt)?;
        deep_merge(&mut root_map, lm);
    }

    // 环境变量：KB_CHUNKING__CHILD_CHARS 这类双下划线路径
    for (k, val) in std::env::vars() {
        if let Some(rest) = k.strip_prefix("KB_") {
            if rest.contains("__") {
                let path = rest.replace("__", ".").to_lowercase();
                set_path(&mut root_map, &path, parse_override_value(&val))?;
            }
        }
    }
    for ov in overrides {
        let (k, val) = ov
            .split_once('=')
            .ok_or_else(|| anyhow!("override 格式应为 k=v: {ov}"))?;
        set_path(&mut root_map, k, parse_override_value(val))?;
    }

    // 不变量只由程序定义：旧库 config.json 里可能存着 v1 的快照，
    // 这里强制回写当前常量（CLI --override / 环境变量仍会在 set_path 处被拒）。
    root_map.insert("immutables".into(), serde_json::to_value(Immutables::default())?);

    let cfg: Config = serde_json::from_value(Value::Object(root_map))?;
    cfg.validate()?;
    Ok(cfg)
}

pub fn write_default_profiles(root: &Path) -> Result<()> {
    let dir = root.join("profiles");
    std::fs::create_dir_all(&dir)?;
    let base = r#"
chunking:
  strategy: heading-recursive
  parent_chars: 1600
  child_chars: 400
  overlap: 80
retrieval:
  stages: [bm25, vector, rrf, parent]
  top_k: 8
  rrf_k: 60
  bm25_weight: 1.0
  vector_weight: 1.0
  parent_expand: true
lifecycle:
  ttl: null
  on_expire: archive
parsing:
  strategy: auto
  ocr: false
embedding:
  provider: ark
  base_url: https://ark.cn-beijing.volces.com/api/v3
  model: ep-20261128210118-57jl6
  dim: 2048
  api_key_env: ARK_API_KEY
rerank:
  enabled: false
  url: ""
  model: ""
  top_n: 8
server:
  api_token_env: KB_API_TOKEN
"#;
    let personal = "extends: base\nlifecycle:\n  ttl: null\n";
    let org = "extends: base\nretrieval:\n  stages: [bm25, vector, rrf, rerank, parent]\nlifecycle:\n  ttl: null\n";
    let session = "extends: base\nlifecycle:\n  ttl: 1d\n  on_expire: archive\nretrieval:\n  top_k: 5\n";
    for (name, body) in [
        ("base", base),
        ("personal", personal),
        ("org", org),
        ("session", session),
    ] {
        let p = dir.join(format!("{name}.yaml"));
        if !p.exists() {
            std::fs::write(p, body.trim_start())?;
        }
    }
    Ok(())
}
