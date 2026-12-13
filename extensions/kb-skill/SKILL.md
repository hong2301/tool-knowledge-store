---
name: kb-skill
description: 通过已部署知识库的 HTTP API 检索文档与文本，返回带出处的证据片段。任何 agent / 客户端可用，不绑定 pi。需要知识库 API 地址；没有地址时只提示用户提供或联系管理员，不执行部署。
---

# kb-skill —— 知识库检索（通用 API 型）

让任何能读 skill、能发 HTTP 请求的 agent 都能查询同一个知识库。
**不绑定特定 agent**，不走 CLI/MCP，**只用 HTTP API**；知识库本体保持纯净，本 skill 放在知识库项目的 `extensions/kb-skill/`。

## 触发场景

- 用户问的内容可能在知识库里（制度、手册、历史文档、项目资料）
- 用户要求"查一下知识库 / 搜一下文档 / 找依据 / 给我出处"
- 对话需要引用企业资料、并且已提供知识库 API 地址
- 用户明确说「把这个项目登记到知识库 / 记一条到知识库 / 存到知识库」

## 前置条件

必须知道**已部署知识库的 API 地址**，例如 `http://kb.internal:7878`：

- `--api-base` 参数，或环境变量 `KB_API_BASE`
- 如该知识库启用了鉴权：还需 token（`--token` 或 `KB_API_TOKEN`）

**没有 API 地址时**：只回复"需要提供已部署知识库的 API 地址（如启用鉴权还需 token），或联系知识库管理员"，
然后停止；**不要教对方部署或启动服务，不要执行任何部署动作，不要读写本地知识库文件**。

## 使用流程

1. 先确认 API 地址存在（可选探活 `GET {api-base}/health`，返回 `{"ok":true}`）
2. 不知道 collection 名时，先列出：`GET {api-base}/v1/collections`
3. 检索：`POST {api-base}/v1/query`，body：
   ```json
   {"collection": "<collection名>", "query": "<用户问题>"}
   ```
4. 把返回的 `results[]` 作为**带出处的证据**使用：每条含 `text`、`score`、`citation`
   （`citation` 里有 `title`、`source`、`page`、`heading`、`doc_id`、`char_start/end`）。
   回答时保留引用信息；不要把证据当成自己的记忆。
5. 若返回的 `degraded` 非空（例如向量服务不可用、已降级为 BM25），如实说明检索质量可能下降。
6. `count=0` 时说"知识库里没找到相关内容"，不要编造。

本 skill **默认只读**：只调用 `/health`、`/v1/collections`、`/v1/query`。
写入只在**用户明确要求登记**时按下面的「使用偏好」执行，不自动写入、不删除。

## 使用偏好：有意写入（不是同步全部上下文）

**只写有长期价值的事实，不搬运聊天记录。** 上下文里大部分是噪声，全量写入会污染检索。
写操作唯一入口：`POST {api-base}/v1/add`，body `{ "collection": "...", "title": "...", "text": "...", "key": "..." }`。
`key` 是知识键：同一个 key 再写，内核自动把旧版标为过期，新版接替，而不是产生两条并列记录。

### 什么值得写

| collection | 内容 | 例子 |
|---|---|---|
| `projects` | 项目在哪、干什么、怎么跑 | 项目名、`comet:D:/work/foo`、用途、启动/测试命令、状态与日期 |
| `decisions` | 决定 + 理由 + 时间 | 为什么选 sqlite-vec 而不选 LanceDB |
| `facts` | 跨机地址、配置约定 | `sun=100.127.42.20`、`ARK_API_KEY` 这个**变量名**（不写值） |
| `scratch` | 临时笔记（TTL） | 会话里暂时有用、过期可弃的内容 |

这些 collection 只是**建议分区**，不是固定 schema；需要就自建，知识内容本身不套模板。

### 不要写

寒暄、大段原始上下文、工具原始输出、报错日志、大段代码、密钥/token 的值、任何敏感信息。

### 写法：清晰，不套固定模板

知识库记录的不只是项目，**不要给每条内容套同一个卡片模板**。
写成一小段人能读懂、AI 也能准确引用的文字即可：

- 开头一句话说清「是什么 / 结论是什么」
- 需要时补上下文：时间、机器、路径、原因、状态、相关人
- 用自然段或简单列表，**缺的信息不硬凑字段、不编造**
- 不写大段原始对话、工具输出、代码；只写整理后的事实

例（只是写法示例，不是必填模板）：

```
foo 项目在 comet 的 D:/work/foo，是一个给内部用的资料整理工具，目前在研（2026-12-13）。
启动用 `npm run dev`。2026-12-20 调整：开发目录迁到 D:/repo/foo，原因是统一放仓库。
```

### 知识键与更新（supersede）

- 每条有意写入都带稳定 `key`，例如 `project:foo`、`decision:xxx`、`facts:tailscale-sun`
- 写入前先 `POST /v1/query` 查一下同名内容，确认是否已有
- 同一个 key 再写：内核自动把旧文档改为 `superseded`（不再命中检索，历史仍可查），
  新文档 `version+1`；只需用自然语言写清「相比上一版变了什么」
- 回报 collection / `document_id` / `version`；**一次会话最多写 1~3 条**，不写整段对话

### 触发纪律

只有用户**明确说**「登记 / 记一条 / 存到知识库」才写；平时哪怕聊到新项目，也先问一句要不要登记。

## 脚本用法

**参数提醒**：`query` 的查询词直接写在命令末尾（位置参数），也兼容 `--query "..."`；
`add` 的正文用 `--text "..."`，也兼容写在末尾的位置参数。两种写法都不会再报参数错误。

```bash
# 列出 collection
python extensions/kb-skill/kb_query.py --api-base http://kb.internal:7878 collections

# 检索（位置参数；也可写 --query "住宿上限"）
python extensions/kb-skill/kb_query.py --api-base http://kb.internal:7878 \
  query --collection handbook "住宿上限"

# 用环境变量，避免每次传地址/token
export KB_API_BASE=http://kb.internal:7878
export KB_API_TOKEN=xxxx        # 知识库未启用鉴权时不需要
python extensions/kb-skill/kb_query.py query --collection handbook "年假怎么结转"

# 只有用户明确要求登记时才写；key 用于后续更新同一条知识
python extensions/kb-skill/kb_query.py add --collection projects --key project:foo \
  --title "foo" --text 'foo 项目在 comet 的 D:/work/foo，目前在研（2026-12-13）。'

# 查看某条知识的历史版本
python extensions/kb-skill/kb_query.py history --collection projects --key project:foo
```

输出是 JSON（与 HTTP API 原始响应一致），agent 自己决定怎么组织给用户。
脚本只用 Python 标准库，Windows / macOS / Linux 均可运行；没有 API 地址时退出码 2 并打印上述提示。
