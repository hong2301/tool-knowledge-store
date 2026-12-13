#!/usr/bin/env python3
"""kb-skill 的通用 HTTP API 客户端（只用标准库，跨平台）。

只做三件事：探活 / 列 collection / 检索。默认只读。
没有已部署知识库的 API 地址时，只提示用户提供或联系管理员，不做部署引导、不碰本地文件。
"""

import argparse
import json
import os
import sys
import urllib.error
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
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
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
    q = sub.add_parser("query", help="混合检索")
    q.add_argument("--collection", required=True, help="collection 名")
    q.add_argument("text", nargs="+", help="查询内容")
    args = p.parse_args()

    if not args.api_base:
        print(NO_API, file=sys.stderr)
        return 2

    if args.cmd == "health":
        out = call(args.api_base, args.token, "GET", "/health")
    elif args.cmd == "collections":
        out = call(args.api_base, args.token, "GET", "/v1/collections")
    else:
        out = call(args.api_base, args.token, "POST", "/v1/query",
                   {"collection": args.collection, "query": " ".join(args.text)})

    print(json.dumps(out, ensure_ascii=False, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
