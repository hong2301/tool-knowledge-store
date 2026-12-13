# knowledge-store —— 起步笔记

> 这是从另一个会话带过来的上下文。先读这里，再决定做什么。

## 一句话定位

**企业级架构、参数驱动、一个文件夹本地跑（CLI + API）的知识库。**
不做"个人玩具 RAG"，也不做"必须 Docker 起五个容器"的平台。

## 要覆盖的三类场景（同一套引擎，靠配置区分）

| 场景 | collection kind | 特点 |
|---|---|---|
| 个人一生记录 | `personal` | 长期、不删、混杂格式 |
| 企业全量（员工守则 / 业务数据 / 开发文档） | `org` | 多源、要权限、要审计、要增量 |
| 单会话知识库 | `session` | 临时、带 TTL、用完即弃或归档 |

## 已定的方向（讨论结论，可推翻但要写理由）

- **架构分四层**：接口层 → 策略层（可插拔）→ 索引层 → 存储层（driver 抽象）
- **"灵活"只开放三处**：切块策略、检索管道（stage 数组）、生命周期。其他写死
- **检索**：FTS/BM25 ∪ 向量 → RRF 融合 → 可选 rerank → 父子块展开，带 citation
- **企业级 = 契约 + 隔离 + 审计 + 可演进**，不是部署复杂
- **部署三档同一份代码**：本地单目录 → 部门 `serve` + Postgres → 集群
- **参数化**：profile 继承 + per-collection 覆盖（`kb coll create X --override chunking.child_chars=400`）
- **不变量**（schema / id 生成 / 审计格式 / 删除语义）坚决不做成配置项

## 当前的任务：不要从头写

用户明确要求：**先找现成的开源方案**，评估能不能直接用 / 二次封装，而不是自研。

需要调研的方向（按优先级）：

1. **嵌入式可单目录运行的知识库**
   - `txtai`（Python，SQLite 后端，向量 + BM25 + 图，功能最全）
   - `LanceDB`（Rust 原生，嵌入式，全文 + 向量混合）
   - `sqlite-vec`（SQLite 扩展，最轻）
   - `Chroma`（嵌入式模式）
2. **带完整文档解析 + 切块的**
   - `markitdown`（微软，任意格式 → markdown）
   - `unstructured`（解析能力最全）
   - `docling`（IBM，PDF/表格结构还原好）
   - `RAGFlow` 的解析器（重，但是业界标杆，可借鉴切块策略）
3. **检索管道 / RRF / rerank 的现成实现**
   - `LlamaIndex`、`Haystack`、`txtai` 的 pipeline
   - `RRF` 实现参考
4. **企业级要素**：多租户、RBAC、审计、幂等摄取，看谁做得好
   - `Danswer / Onyx`（企业搜索，权限模型值得看）
   - `Khoj`、`AnythingLLM`（轻量参考，不是标杆）

## 评估标准（重要，别只看 star）

| 维度 | 要求 |
|---|---|
| 部署形态 | 能一个目录 + 一个进程跑起来，不接受必须 Docker 编排 |
| 数据形态 | 数据和索引在本地文件里，能 `cp -r` 搬走 |
| 解析能力 | PDF/Word/Excel/图片 OCR 至少覆盖两种 |
| 检索质量 | 支持混合检索（词 + 向量），最好有 rerank 接口 |
| 可嵌入 | 能当库调用，不是只能开 Web UI |
| 可演进 | 能换存储后端（SQLite → Postgres）或至少不锁死 |
| 授权 | Apache/MIT/BSD，商用友好（企业场景） |
| 活跃度 | 近半年有提交，issue 有人回 |

## 输出要求

调研完给出：
1. 2~3 个候选，各自的**架构**（不是功能列表）——它怎么分层的、哪里可插拔
2. 明确结论：直接用什么 / 用什么做底座 + 自己补什么 / 全部自研
3. 如果是底座，写出"我们要写的代码大约是哪些模块、多少行"
4. 部署形态验证：真的能一个文件夹跑起来吗？给出实际命令

## 本地环境

- Windows + Git Bash，路径一律正斜杠
- 已有同族项目 `../memory-store`（Rust + SQLite 单二进制，记忆库），风格可参考，但**知识库不要照抄它的存储模型**
- 火山方舟的 embedding（2048 维，`embedding/multimodal` 端点）已在用，可直接复用配置

## 进展：v1 已落地（2026-12）

方案已定并开工：Rust 单二进制 kernel + SQLite(FTS5 + vec0) + 可选解析 sidecar；
CLI / HTTP API / MCP 三端共用 `Kernel`（CommandBus）。详见 `README.md`。

## 后续规划：扩展模块 / 插件（暂不开发，先记录口径）

- **不是架构分层**，是一个个互相独立的扩展模块。知识库本体（kernel）保持纯净，不含任何扩展代码。
- **位置与维护**：扩展统一放 `knowledge-store/extensions/<扩展名>/`，**一个扩展一个文件夹**，与知识库本体在同一仓库一起维护；运行时的 `kb-home/` 数据目录不放扩展，仍可 `cp -r` 整体搬走。
- 调用纪律：扩展模块只能通过**合法的公开入口**——CLI / HTTP API / MCP——调用知识库；
  **禁止**直接读 `data/kb.sqlite`、blobs 或内部 Rust 模块。
- 模块之间互相独立：各自独立目录、独立配置、独立启用/卸载，互不依赖，不共享状态。
- 模块种类不固定：
  - `kb-skill`：**通用 HTTP API 型 skill**，不绑定 pi，任何 agent / 客户端都能用；
    但与本知识库**高度绑定**：只放 `knowledge-store/extensions/kb-skill/`，不进 sun_space 的 skill 目录、不做全局注册；
    前提是知识库已部署并提供 API 地址（如 `http://host:7878`，可选 token），
    只调 `/health` / `/v1/collections` / `/v1/query`；
    若没有已部署的知识库 / 没有 API 地址：只提示「需要提供已部署知识库的 API 地址（及 token，如启用），或联系管理员」；
    **不教对方部署/启动服务，也不执行任何部署动作**；
  - `pi-lifecycle`：pi agent 生命周期插件，每次对话自动检索并注入上下文；
  - 其他客户端、小工具、UI 等。
- 参考 `../memory-store` 给 pi agent 做的插件，但**等知识库 v1 完整验证后再开发**。
