//! HTTP API：axum。与 CLI/MCP 共用 Kernel，不写第二份业务逻辑。

use crate::Kernel;
use anyhow::Result;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

type ApiResult = Result<Json<Value>, (StatusCode, String)>;

fn auth(k: &Kernel, h: &HeaderMap) -> Result<(), (StatusCode, String)> {
    let token_name = &k.cfg.server.api_token_env;
    let Ok(expected) = std::env::var(token_name) else { return Ok(()) };
    let got = h
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .unwrap_or("");
    if got == expected {
        Ok(())
    } else {
        Err((StatusCode::UNAUTHORIZED, "invalid bearer token".into()))
    }
}

fn err(e: anyhow::Error) -> (StatusCode, String) {
    (StatusCode::BAD_REQUEST, e.to_string())
}

async fn run<F, T>(f: F) -> ApiResult
where
    F: FnOnce() -> Result<T> + Send + 'static,
    T: serde::Serialize + Send + 'static,
{
    match tokio::task::spawn_blocking(f).await {
        Ok(Ok(v)) => Ok(Json(serde_json::to_value(v).unwrap_or(json!({})))),
        Ok(Err(e)) => Err(err(e)),
        Err(e) => Err((StatusCode::INTERNAL_SERVER_ERROR, e.to_string())),
    }
}

#[derive(Deserialize)]
struct CollReq {
    name: String,
    kind: String,
    #[serde(default = "base_profile")]
    profile: String,
    #[serde(default)]
    overrides: Vec<String>,
}
fn base_profile() -> String { "base".into() }

#[derive(Deserialize)]
struct AddReq {
    collection: String,
    text: String,
    title: Option<String>,
    /// 知识键：同 key 再写自动 supersede 旧版
    key: Option<String>,
}

#[derive(Deserialize)]
struct IngestReq {
    collection: String,
    path: String,
    title: Option<String>,
    key: Option<String>,
}

#[derive(Deserialize)]
struct QueryReq {
    collection: String,
    query: String,
}

#[derive(Deserialize)]
struct HistoryReq {
    collection: String,
    key: String,
}

#[derive(Deserialize)]
struct ListReq {
    collection: String,
    #[serde(default = "default_limit")]
    limit: i64,
}
fn default_limit() -> i64 { 20 }

#[derive(Deserialize)]
struct AuditReq {
    #[serde(default)]
    since: i64,
    #[serde(default = "default_audit_limit")]
    limit: usize,
}
fn default_audit_limit() -> usize { 50 }

pub fn router(k: Arc<Kernel>) -> Router {
    Router::new()
        .route("/health", get(|| async { Json(json!({"ok": true})) }))
        .route("/v1/collections", get(collections).post(create_collection))
        .route("/v1/add", post(add_text))
        .route("/v1/ingest", post(ingest_file))
        .route("/v1/query", post(query))
        .route("/v1/docs/{id}", get(get_doc).delete(delete_doc))
        .route("/v1/docs", get(list_docs))
        .route("/v1/history", get(history))
        .route("/v1/reindex", post(reindex))
        .route("/v1/stats", get(stats))
        .route("/v1/audit", get(audit_list))
        .with_state(k)
}

async fn collections(State(k): State<Arc<Kernel>>, h: HeaderMap) -> ApiResult {
    auth(&k, &h)?;
    run(move || k.coll_list()).await
}

async fn create_collection(State(k): State<Arc<Kernel>>, h: HeaderMap, Json(req): Json<CollReq>) -> ApiResult {
    auth(&k, &h)?;
    run(move || k.coll_create(&req.name, &req.kind, &req.profile, &req.overrides)).await
}

async fn add_text(State(k): State<Arc<Kernel>>, h: HeaderMap, Json(req): Json<AddReq>) -> ApiResult {
    auth(&k, &h)?;
    run(move || k.add_text(&req.collection, &req.text, req.title, req.key)).await
}

async fn ingest_file(State(k): State<Arc<Kernel>>, h: HeaderMap, Json(req): Json<IngestReq>) -> ApiResult {
    auth(&k, &h)?;
    run(move || k.ingest_path(&req.collection, std::path::Path::new(&req.path), req.title, req.key)).await
}

async fn query(State(k): State<Arc<Kernel>>, h: HeaderMap, Json(req): Json<QueryReq>) -> ApiResult {
    auth(&k, &h)?;
    run(move || k.query(&req.collection, &req.query)).await
}

async fn history(State(k): State<Arc<Kernel>>, h: HeaderMap, Query(q): Query<HistoryReq>) -> ApiResult {
    auth(&k, &h)?;
    run(move || k.history(&q.collection, &q.key)).await
}

async fn get_doc(State(k): State<Arc<Kernel>>, h: HeaderMap, Path(id): Path<String>) -> ApiResult {
    auth(&k, &h)?;
    run(move || k.get(&id)).await
}

async fn delete_doc(State(k): State<Arc<Kernel>>, h: HeaderMap, Path(id): Path<String>) -> ApiResult {
    auth(&k, &h)?;
    run(move || k.delete(&id)).await
}

async fn list_docs(State(k): State<Arc<Kernel>>, h: HeaderMap, Query(q): Query<ListReq>) -> ApiResult {
    auth(&k, &h)?;
    run(move || k.list(&q.collection, q.limit)).await
}

async fn reindex(State(k): State<Arc<Kernel>>, h: HeaderMap) -> ApiResult {
    auth(&k, &h)?;
    run(move || k.reindex(None)).await
}

async fn stats(State(k): State<Arc<Kernel>>, h: HeaderMap) -> ApiResult {
    auth(&k, &h)?;
    run(move || k.stats()).await
}

async fn audit_list(State(k): State<Arc<Kernel>>, h: HeaderMap, Query(q): Query<AuditReq>) -> ApiResult {
    auth(&k, &h)?;
    run(move || k.audit_list(q.since, q.limit)).await
}

pub async fn serve(k: Arc<Kernel>, addr: &str) -> Result<()> {
    let listener = tokio::net::TcpListener::bind(addr).await?;
    eprintln!("[kb] API 监听 http://{addr}");
    axum::serve(listener, router(k)).await?;
    Ok(())
}
