# kb —— 参数驱动、单文件夹可移植的知识库

Rust 单二进制 + SQLite（元数据 + FTS5 全文 + sqlite-vec 向量），
同一个 kernel 交付 **CLI / HTTP API / MCP** 三种形态。无 Docker、无外部服务，`cp -r` 即可搬迁。

```
kb-home/                     ← 整个目录可搬到 Win/Mac/Linux（二进制按 OS 各一个）
├─ kb(.exe)                  ← 单文件程序
├─ data/
│  ├─ kb.sqlite              ← 业务表 + FTS5 + vec0，全部数据在一个文件
│  ├─ blobs/ab/cd/<sha256>   ← 原文件按内容寻址，自动去重
│  ├─ config.json            ← 生效配置，随库走
│  └─ audit.jsonl            ← 追加式审计（格式写死 jsonl-v1）
└─ profiles/{base,personal,org,session}.yaml
```

## 快速开始

```bash
# 初始化（默认 ./kb-home，可用 --data 或 KB_HOME 指定）
kb init

# 建库：三种场景用同一个引擎，靠 kind/profile 区分
kb coll-create handbook --kind org --profile org

# 写文本；--key 是知识键，同一 key 再写会自动把旧版标为 superseded
kb add --coll handbook --key facts:travel --title '差旅制度' '住宿每晚上限 500 元。'
kb history facts:travel --coll handbook                 # 看版本链

# 摄取文件（Markdown / PDF / Word / Excel / 纯文本；OCR 需 sidecar）
kb ingest ./handbook.pdf --coll handbook --title '员工手册' --key doc:handbook

# 混合检索：BM25 ∪ 向量 → RRF → 可选 rerank → 父子展开 → citation
kb query '住宿上限' --coll handbook
kb query '住宿上限' --coll handbook --plain      # 人类可读

# 维护
kb list --coll handbook
kb get <document_id>
kb delete <document_id>                          # 软删除 tombstone
kb reindex --coll handbook                       # 换 embedding 模型后重算
kb stats
kb audit --limit 20
```

默认 JSON 输出；`--plain` 输出可读文本。所有写操作写 `data/audit.jsonl`。

## HTTP API

```bash
kb serve --addr 127.0.0.1:7878

curl http://127.0.0.1:7878/health
curl -X POST http://127.0.0.1:7878/v1/collections \
  -H 'Content-Type: application/json' \
  -d '{"name":"handbook","kind":"org","profile":"org"}'
curl -X POST http://127.0.0.1:7878/v1/query \
  -H 'Content-Type: application/json' \
  -d '{"collection":"handbook","query":"住宿上限"}'
```

| 路由 | 说明 |
|---|---|
| `GET /v1/collections` / `POST /v1/collections` | 列出 / 新建 collection |
| `POST /v1/add`、`POST /v1/ingest` | 写文本 / 摄取文件；body 可选 `key` 绑定知识键 |
| `GET /v1/history?collection=...&key=...` | 看某条知识的所有版本 |
| `POST /v1/query` | 混合检索 |
| `GET /v1/docs/{id}`、`DELETE /v1/docs/{id}` | 原文 / 软删除 |
| `GET /v1/docs?collection=...&limit=20` | 文档列表 |
| `POST /v1/reindex`、`GET /v1/stats`、`GET /v1/audit` | 维护 |

若设置环境变量 `KB_API_TOKEN`，API 需要 `Authorization: Bearer <token>`（token 不写进配置文件）。

## MCP

```bash
kb mcp                    # stdio，只读工具
kb mcp --allow-write      # 额外开放写工具
```

工具：`kb_search`、`kb_list_collections`、`kb_get`、`kb_history`、`kb_add`、`kb_ingest`、`kb_create_collection`。
写工具默认关闭，防止 agent 误写。

## 配置：三个旋钮 + 不可变不变量

```
base.yaml → 场景 profile → data/config.json → KB_* 环境变量 → CLI --override
```

```bash
kb coll-create hr --kind org --profile org \
  --override chunking.child_chars=400 \
  --override retrieval.stages='[bm25,vector,rrf,rerank,parent]' \
  --override lifecycle.ttl=90d
```

- 可插拔只有三处：**chunking / retrieval.stages[] / lifecycle**，其他按 profile 基础配置
- 不可变（任何来源不能改）：`immutables.*` = schema 版本、ID 方案、审计格式、删除=tombstone
- 知识键：`key`（如 `project:foo`）绑定一条长期知识；同 key 再写产生新版本，旧版 `superseded` 不再命中检索但可查历史（schema v2，v1 库自动迁移）
- 每次摄取写配置快照 + sha256 + parser 版本：可复现、可增量、可审计

`parsing.strategy`：`auto`（默认，有 markitdown 用 markitdown，否则内置）、`markitdown`、`docling`、`builtin`。
没装 Python 时内置解析器仍覆盖 txt/md/pdf/docx/xlsx；OCR 走 sidecar（markitdown 视觉插件或 docling）。

`embedding` 默认火山方舟 embedding 接入点 `ep-20261128210118-57jl6`（Doubao-embedding-vision，2048 维，端点仍是 `/embeddings/multimodal`）；API key 从 `ARK_API_KEY` 读取；
未设置时**自动降级为 BM25**，不让检索整体失败。`rerank` 默认关闭，开启需填 `rerank.url/model`。

## 架构

```
CLI(clap) ─┐
API(axum) ─┼→ Kernel(CommandBus) → 策略(chunking / stages / lifecycle)
MCP(rmcp) ─┘                     → 索引(FTS5 ∪ vec0 → RRF → rerank → parent)
                                 → 存储(SQLite driver / 内容寻址 blob)
```

存储驱动与 blob 仓库是 trait 边界，未来可接 Postgres/pgvector、S3，不改接口层。

## 构建与测试

```bash
# 本机是 windows-gnu，需要 w64devkit 的 dlltool/gcc 在 PATH
PATH=/d/tools/w64devkit/bin:$PATH cargo build --release
cp target/release/kb.exe dist/kb.exe

PATH=/d/tools/w64devkit/bin:$PATH cargo test
```

`vendor/sqlite-vec/` 是必要的：crates.io 上 0.1.10-alpha.4 的打包漏了 4 个 `#include` 的 C 文件，
这里补了同 tag 的源码，保证三平台都能 `cargo build`。二进制仍然只有一个。

测试覆盖：vec0 KNN 真调用、中文跨字召回、不可变字段拒绝覆盖、知识键 supersede、目录改名后仍可用。

## 部署：推荐无需管理员的方案

放在**用户目录**即可（7878 > 1024，不需要提权）：

```powershell
# 在部署机上（PowerShell，普通权限）
New-Item -ItemType Directory -Force "$env:USERPROFILE\kb"
Copy-Item <共享盘>\knowledge-store\dist\kb.exe "$env:USERPROFILE\kb\kb.exe"
& "$env:USERPROFILE\kb\kb.exe" --data "$env:USERPROFILE\kb" init
& "$env:USERPROFILE\kb\kb.exe" --data "$env:USERPROFILE\kb" coll-create projects --kind org --profile org

[Environment]::SetEnvironmentVariable('KB_API_TOKEN','<token>','User')

# 登录自启：启动文件夹放快捷方式（目标为 kb.exe，参数如下）
#   --data "C:\Users\<你>\kb" serve --addr 0.0.0.0:7878
```

Tailscale 网络内直接访问 `http://<tailscale-ip>:7878`。
若 Windows 防火墙弹窗，用户手动点「允许访问」即可；不需要管理员建服务、不需要写 `Program Files`。
（`Program Files` + SYSTEM 计划任务方案留给以后有管理员权限时再用。）

## 边界（v1 范围外）

- 生成式问答 `kb ask` 不在库内；检索结果带 citation，交给上层 agent/应用生成
- Postgres / S3 驱动只有抽象边界，未实现
- 企业鉴权目前是单 token；OIDC/RBAC 留给中心化部署阶段
- 解析 sidecar 未随二进制打包；跨系统搬迁后需按新 OS 重装 markitdown/docling（内置解析仍可用）

## 扩展模块 / 插件（规划中，尚未开发）

不是架构分层，而是**一个个互相独立的模块**，统一放在本仓库的 `extensions/` 下，
一个扩展一个文件夹，与知识库本体一起维护：

```
knowledge-store/
├─ src/                       # 纯净 kernel：CLI / API / MCP
├─ extensions/
│  ├─ README.md               # 扩展约定
│  ├─ kb-skill/               # 通用 API 型 skill（不绑定 pi）
│  └─ pi-lifecycle/           # pi agent 生命周期插件（规划）
└─ kb-home/                   # 运行时数据目录，保持纯净、可 cp -r
```

模块种类不固定：`kb-skill`（通用 HTTP API 型 skill，任何 agent 可用，需提供已部署知识库的 API 地址）、
`pi-lifecycle`（pi 专属，每次对话自动检索注入）、其他客户端 / 工具 / UI 均可。

`kb-skill` 与本知识库高度绑定：只在本仓库 `extensions/kb-skill/` 维护，
**不放进 sun_space 的 skill 目录，也不做全局注册**。

纪律：

1. 知识库本体保持纯净，不含任何扩展代码；
2. 扩展模块只能通过合法公开入口调用知识库：**CLI / HTTP API / MCP**，
   禁止直接读 `data/kb.sqlite`、blobs 或内部模块；
3. 各模块独立目录、独立配置、独立启停，互不依赖；扩展目录不进入 `kb-home/`。

约定见 `extensions/README.md`。

参考 `../memory-store` 的 pi 插件，但**等本库 v1 完整验证后再做**。
