//! MCP：rmcp 官方 Rust SDK，stdio 传输。默认只读，写工具需 --allow-write。

use crate::Kernel;
use anyhow::Result;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::{tool, tool_router, ServiceExt};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

#[derive(Debug, Deserialize, JsonSchema)]
struct SearchParams {
    collection: String,
    query: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct AddParams {
    collection: String,
    text: String,
    title: Option<String>,
    key: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct GetParams {
    id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct IngestParams {
    collection: String,
    path: String,
    key: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct HistoryParams {
    collection: String,
    key: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct CollectionParams {
    name: String,
    kind: String,
}

fn ok(v: serde_json::Value) -> String {
    v.to_string()
}
fn fail(e: anyhow::Error) -> String {
    json!({"error": e.to_string()}).to_string()
}

#[derive(Clone)]
struct KbMcp {
    kernel: Arc<Kernel>,
    allow_write: bool,
}

#[tool_router(server_handler)]
impl KbMcp {
    #[tool(description = "在知识库中混合检索（BM25 + 向量 + RRF），返回带出处的证据片段")]
    fn kb_search(&self, Parameters(p): Parameters<SearchParams>) -> String {
        match self.kernel.query(&p.collection, &p.query) {
            Ok(v) => ok(v),
            Err(e) => fail(e),
        }
    }

    #[tool(description = "列出所有 collection 及其文档数")]
    fn kb_list_collections(&self) -> String {
        match self.kernel.coll_list() {
            Ok(v) => ok(v),
            Err(e) => fail(e),
        }
    }

    #[tool(description = "按文档 id 取回原文和切块")]
    fn kb_get(&self, Parameters(p): Parameters<GetParams>) -> String {
        match self.kernel.get(&p.id) {
            Ok(v) => ok(v),
            Err(e) => fail(e),
        }
    }

    #[tool(description = "按知识键查看版本链：哪些旧版已过期、当前版本是哪个")]
    fn kb_history(&self, Parameters(p): Parameters<HistoryParams>) -> String {
        match self.kernel.history(&p.collection, &p.key) {
            Ok(v) => ok(v),
            Err(e) => fail(e),
        }
    }

    #[tool(description = "写文本到知识库（需要 --allow-write）")]
    fn kb_add(&self, Parameters(p): Parameters<AddParams>) -> String {
        if !self.allow_write {
            return ok(json!({"error": "MCP 写操作未开启：启动加 --allow-write"}));
        }
        match self.kernel.add_text(&p.collection, &p.text, p.title, p.key) {
            Ok(v) => ok(v),
            Err(e) => fail(e),
        }
    }

    #[tool(description = "摄取本地文件到知识库（需要 --allow-write）")]
    fn kb_ingest(&self, Parameters(p): Parameters<IngestParams>) -> String {
        if !self.allow_write {
            return ok(json!({"error": "MCP 写操作未开启：启动加 --allow-write"}));
        }
        match self.kernel.ingest_path(&p.collection, std::path::Path::new(&p.path), None, p.key) {
            Ok(v) => ok(v),
            Err(e) => fail(e),
        }
    }

    #[tool(description = "新建 collection（需要 --allow-write）")]
    fn kb_create_collection(&self, Parameters(p): Parameters<CollectionParams>) -> String {
        if !self.allow_write {
            return ok(json!({"error": "MCP 写操作未开启：启动加 --allow-write"}));
        }
        match self.kernel.coll_create(&p.name, &p.kind, "base", &[]) {
            Ok(v) => ok(v),
            Err(e) => fail(e),
        }
    }
}

pub async fn serve(kernel: Arc<Kernel>, allow_write: bool) -> Result<()> {
    use rmcp::transport::stdio;
    let service = KbMcp { kernel, allow_write }.serve(stdio()).await?;
    service.waiting().await?;
    Ok(())
}
