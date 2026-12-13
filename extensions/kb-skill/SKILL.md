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

本 skill **默认只读**：只调用 `/health`、`/v1/collections`、`/v1/query`，不写入、不删除。

## 脚本用法

```bash
# 列出 collection
python extensions/kb-skill/kb_query.py --api-base http://kb.internal:7878 collections

# 检索
python extensions/kb-skill/kb_query.py --api-base http://kb.internal:7878 \
  query --collection handbook "住宿上限"

# 用环境变量，避免每次传地址/token
export KB_API_BASE=http://kb.internal:7878
export KB_API_TOKEN=xxxx        # 知识库未启用鉴权时不需要
python extensions/kb-skill/kb_query.py query --collection handbook "年假怎么结转"
```

输出是 JSON（与 HTTP API 原始响应一致），agent 自己决定怎么组织给用户。
脚本只用 Python 标准库，Windows / macOS / Linux 均可运行；没有 API 地址时退出码 2 并打印上述提示。
