#!/usr/bin/env python3
"""kb-skill 的通用 HTTP API 客户端（只用标准库，跨平台）。

探活 / 列 collection / 检索 / 显式登记。默认只读，add 只在用户明确要求时使用。
没有已部署知识库的 API 地址时，只提示用户提供或联系管理员，不做部署引导、不碰本地文件。
"""

import argparse
import json
import os
import sys
import urllib.error
import urllib.parse
import urllib.request

NO_API = (
    "未提供已部署知识库的 API 地址。"
    "请提供 --api-base（或环境变量 KB_API_BASE）；如知识库启用了鉴权，"
    "还需 --token（或 KB_API_TOKEN）。不知道地址请联系知识库管理员。"
)


def call(base: str, token: str, method: str, path: str, body=None, timeout: int = 20):
    url = base.rstrip("/") + path
    headers = {"Content-Type": "application/json"}
    if token:
        headers["Authorization"] = "Bearer " + token
    data = json.dumps(body, ensure_ascii=False).encode("utf-8") if body is not None else None
    req = urllib.request.Request(url, data=data, headers=headers, method=method)
    # 显式禁用代理：macOS/Windows 的系统代理会把「连不上」伪装成代理的 502，
    # Tailscale 内网地址必须直连。
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    try:
        with opener.open(req, timeout=timeout) as resp:
            return json.loads(resp.read().decode("utf-8"))
    except urllib.error.HTTPError as e:
        detail = e.read().decode("utf-8", "replace")[:300]
        raise SystemExit(f"知识库 API 返回 HTTP {e.code}: {detail}")
    except Exception as e:
        raise SystemExit(f"无法连接知识库 API {url}: {e}")


def main() -> int:
    p = argparse.ArgumentParser(description="通过 HTTP API 查询已部署的知识库（只读）")
    p.add_argument("--api-base", default=os.environ.get("KB_API_BASE"),
                   help="知识库 API 地址，如 http://kb.internal:7878（或 KB_API_BASE）")
    p.add_argument("--token", default=os.environ.get("KB_API_TOKEN"),
                   help="可选 Bearer token（或 KB_API_TOKEN）")
    sub = p.add_subparsers(dest="cmd", required=True)
    sub.add_parser("health", help="探活")
    sub.add_parser("collections", help="列出 collection")
    h = sub.add_parser("history", help="按知识键查看版本链")
    h.add_argument("--collection", required=True, help="collection 名")
    h.add_argument("--key", required=True, help="知识键，如 project:foo")
    q = sub.add_parser("query", help="混合检索（查询词可用位置参数或 --query）")
    q.add_argument("--collection", required=True, help="collection 名")
    q.add_argument("text", nargs="*", help="查询内容（位置参数，推荐）")
    q.add_argument("--query", dest="query_opt", help="查询内容（等价写法，兼容 agent 猜测）")
    a = sub.add_parser("add", help="有意写入一条记录（仅在用户明确要求登记时使用）")
    a.add_argument("--collection", required=True, help="collection 名")
    a.add_argument("--title", help="条目标题")
    a.add_argument("--text", help="记录内容（推荐；也支持位置参数）")
    a.add_argument("text_pos", nargs="*", help="记录内容（位置参数）")
    a.add_argument("--key", help="知识键：同 key 再写自动 supersede 旧版")
    args = p.parse_args()

    def require_text(value, positional, subcmd):
        text = value or " ".join(positional).strip()
        if not text:
            raise SystemExit(f"{subcmd} 需要内容：用 --text '...' 或直接把文字放在命令最后")
        return text

    if not args.api_base:
        print(NO_API, file=sys.stderr)
        return 2

    if args.cmd == "health":
        out = call(args.api_base, args.token, "GET", "/health")
    elif args.cmd == "collections":
        out = call(args.api_base, args.token, "GET", "/v1/collections")
    elif args.cmd == "history":
        out = call(args.api_base, args.token, "GET",
                   f"/v1/history?collection={urllib.parse.quote(args.collection)}&key={urllib.parse.quote(args.key)}")
    elif args.cmd == "query":
        out = call(args.api_base, args.token, "POST", "/v1/query",
                   {"collection": args.collection,
                    "query": require_text(args.query_opt, args.text, "query")})
    else:
        out = call(args.api_base, args.token, "POST", "/v1/add",
                   {"collection": args.collection, "title": args.title,
                    "text": require_text(args.text, args.text_pos, "add"),
                    "key": args.key})

    print(json.dumps(out, ensure_ascii=False, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
