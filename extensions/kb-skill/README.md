# kb-skill

通用 **API 型**知识库检索 skill：不绑定 pi，任何 agent / 客户端都能用。
只通过知识库公开的 **HTTP API** 调用，不读本地 SQLite、blobs 或内部模块。

## 前提

需要一个**已部署**的知识库，并知道它的 API 地址：

- `--api-base` 或 `KB_API_BASE`，如 `http://kb.internal:7878`
- 如知识库启用了鉴权：`--token` 或 `KB_API_TOKEN`

**没有地址**时脚本打印提示并退出（退出码 2），skill 只回复"请提供已部署知识库的 API 地址（及 token，如启用），或联系知识库管理员"。
不教对方部署、不启动服务、不执行任何部署动作。

## 文件

- `SKILL.md`：给 agent 的触发条件、调用流程和引用规范
- `kb_query.py`：Python 标准库实现的只读 HTTP 客户端（跨平台）

## 示例

```bash
python extensions/kb-skill/kb_query.py --api-base http://127.0.0.1:7878 collections
python extensions/kb-skill/kb_query.py --api-base http://127.0.0.1:7878 \
  query --collection handbook "住宿上限"
```

参数提醒：`query` 的查询词写命令末尾即可，也支持 `--query "..."`；
`add` 正文用 `--text "..."`，也支持位置参数。第一次查错参数不会再发生。

输出即 API 原始 JSON，包含 `results[].citation`（标题、来源、页码、offset），agent 据此带出处回答。
`degraded` 非空表示检索降级（如向量不可用），应如实告知用户。

### 有意写入（只在用户明确要求时）

```bash
python extensions/kb-skill/kb_query.py add --collection projects --key project:foo \
  --title "foo" --text "foo 项目在 comet 的 D:/work/foo，目前在研（2026-12-13）。"

# 同一 key 再写会自动 supersede 旧版；查看版本链：
python extensions/kb-skill/kb_query.py history --collection projects --key project:foo
```

写什么、不写什么、项目登记卡片模板见 `SKILL.md` 的「使用偏好」章节。
平时只读；只有用户说「把这个项目登记到知识库」这类明确指令才调用 `add`。

## 与知识库的关系

- 位置：`knowledge-store/extensions/kb-skill/`，与本体同仓库维护；**不进 sun_space 的 skill 目录、不全局注册**
- 权限：平时只读（`/health`、`/v1/collections`、`/v1/query`）；显式登记时才用 `/v1/add`；不用任何删除接口
- 契约：知识库升级时只要保持这三个 API 不变，skill 不需要改
