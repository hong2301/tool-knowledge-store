# extensions —— 扩展模块区

这里放知识库的扩展模块。**一个扩展一个文件夹**，与知识库本体在同一个仓库维护。

```
extensions/
├─ README.md                 # 本约定
├─ kb-skill/                 # 规划：通用 API 型 skill（不绑定 pi）
└─ pi-lifecycle/             # 示例（规划）：pi agent 生命周期插件
```

## 硬规矩

1. **不碰内核**：不改 `src/`，不把扩展代码混进 kernel。
2. **只走合法入口**：只能通过 `kb` 的 CLI / HTTP API / MCP 调用知识库；
   **禁止**直接读 `data/kb.sqlite`、blobs 或任何内部 Rust 模块。
3. **互不依赖**：每个扩展自包含——自己的目录、README、配置、脚本、启停方式；
   不 import 另一个扩展，不共享可变状态。
4. **不进运行时目录**：扩展不写进 `kb-home/`；知识库目录保持纯净、可 `cp -r` 搬迁。
5. **默认只读**：面向会话的扩展默认只查询，写操作要显式开关。

## 约定模板（每个扩展目录）

```
extensions/<name>/
├─ README.md        # 它做什么、怎么用、依赖哪个入口（CLI/API/MCP）
├─ config.*         # 自己的配置，不放知识库根
└─ ...              # 脚本 / SKILL.md / 插件代码
```

## kb-skill 的定位（已确认）

- **通用性**：不绑定 pi；任何能读 skill / 能发 HTTP 请求的 agent 或客户端都能用。
- **前提**：知识库已部署，并给出 API 地址，例如 `http://host:7878`；如启用了 token，还需提供 token。
- **调用方式**：只用 HTTP API——`GET /health` 探活、`GET /v1/collections` 发现 collection、
  `POST /v1/query` 检索（带 citation 的结果）。默认只读。
- **无可用 API 地址时**：只提示「需要提供已部署知识库的 API 地址（及 token，如启用），或联系管理员」；
  **不教对方部署/启动服务，也不执行任何部署动作**。

## 当前状态

尚未开发任何扩展。先等知识库本体 v1 完整验证，再逐个独立开发。
