//! kb CLI：所有命令直接调 Kernel（CommandBus），与 API / MCP 共用一份实现。

use anyhow::Result;
use clap::{Parser, Subcommand};
use kb::Kernel;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Parser)]
#[command(name = "kb", version, about = "参数驱动、单文件夹可移植的知识库")]
struct Cli {
    /// 知识库根目录（里面是 data/ 和 profiles/）
    #[arg(long, env = "KB_HOME", default_value = "./kb-home", global = true)]
    data: PathBuf,

    /// profile 名（base/personal/org/session 或自定义）
    #[arg(long, global = true)]
    profile: Option<String>,

    /// 配置覆盖，可重复：--override chunking.child_chars=400
    #[arg(long = "override", global = true)]
    overrides: Vec<String>,

    /// 人类可读输出（默认 JSON）
    #[arg(long, global = true)]
    plain: bool,

    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// 初始化一个知识库目录
    Init,
    /// 新建 collection
    CollCreate {
        name: String,
        #[arg(long, default_value = "personal")]
        kind: String,
    },
    /// 列出 collection
    CollList,
    /// 写入一段文本
    Add {
        text: String,
        #[arg(long)]
        coll: String,
        #[arg(long)]
        title: Option<String>,
        /// 知识键：同 key 再写自动 supersede 旧版
        #[arg(long)]
        key: Option<String>,
    },
    /// 摄取一个文件（PDF/Word/Excel/Markdown/文本…）
    Ingest {
        path: PathBuf,
        #[arg(long)]
        coll: String,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        key: Option<String>,
    },
    /// 混合检索
    Query {
        q: String,
        #[arg(long)]
        coll: String,
    },
    /// 取文档原文和切块
    Get { id: String },
    /// 列出文档
    List {
        #[arg(long)]
        coll: String,
        #[arg(long, default_value = "20")]
        limit: i64,
    },
    /// 按知识键查看版本链
    History {
        key: String,
        #[arg(long)]
        coll: String,
    },
    /// 软删除（tombstone）
    Delete { id: String },
    /// 重算向量
    Reindex {
        #[arg(long)]
        coll: Option<String>,
    },
    /// 统计
    Stats,
    /// 审计日志
    Audit {
        #[arg(long, default_value = "0")]
        since: i64,
        #[arg(long, default_value = "50")]
        limit: usize,
    },
    /// 启动 HTTP API
    Serve {
        #[arg(long, default_value = "127.0.0.1:7878")]
        addr: String,
    },
    /// 启动 stdio MCP server
    Mcp {
        #[arg(long)]
        allow_write: bool,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let profile = cli.profile.as_deref().unwrap_or("base");

    match &cli.cmd {
        Cmd::Init => {
            let k = Kernel::init(&cli.data, profile, &cli.overrides)?;
            print(&k.stats()?, cli.plain);
        }
        Cmd::Serve { addr } => {
            let k = Arc::new(Kernel::open(&cli.data, profile, &cli.overrides)?);
            let rt = tokio::runtime::Runtime::new()?;
            rt.block_on(kb::api::serve(k, addr))?;
        }
        Cmd::Mcp { allow_write } => {
            let k = Arc::new(Kernel::open(&cli.data, profile, &cli.overrides)?);
            let rt = tokio::runtime::Runtime::new()?;
            rt.block_on(kb::mcp::serve(k, *allow_write))?;
        }
        _ => {
            let k = Kernel::open(&cli.data, profile, &cli.overrides)?;
            let v = match &cli.cmd {
                Cmd::CollCreate { name, kind } => k.coll_create(name, kind, profile, &cli.overrides)?,
                Cmd::CollList => k.coll_list()?,
                Cmd::Add { text, coll, title, key } => k.add_text(coll, text, title.clone(), key.clone())?,
                Cmd::Ingest { path, coll, title, key } => k.ingest_path(coll, path, title.clone(), key.clone())?,
                Cmd::Query { q, coll } => k.query(coll, q)?,
                Cmd::Get { id } => k.get(id)?,
                Cmd::List { coll, limit } => k.list(coll, *limit)?,
                Cmd::History { key, coll } => k.history(coll, key)?,
                Cmd::Delete { id } => k.delete(id)?,
                Cmd::Reindex { coll } => k.reindex(coll.as_deref())?,
                Cmd::Stats => k.stats()?,
                Cmd::Audit { since, limit } => k.audit_list(*since, *limit)?,
                _ => unreachable!(),
            };
            print(&v, cli.plain);
        }
    }
    Ok(())
}

fn print(v: &Value, plain: bool) {
    if plain {
        match v.get("results") {
            Some(Value::Array(results)) => {
                for r in results {
                    let cite = &r["citation"];
                    println!("--- {} p{} score={:.4}", cite["title"].as_str().unwrap_or("?"),
                        cite["page"].as_i64().unwrap_or(0), r["score"].as_f64().unwrap_or(0.0));
                    println!("{}", r["text"].as_str().unwrap_or(""));
                }
            }
            _ => println!("{}", serde_json::to_string_pretty(v).unwrap_or_default()),
        }
    } else {
        println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
    }
}
