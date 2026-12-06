# 需要 Python（本机 python3 是 Store 占位，用 python）
"""
按 SPT 版本抓 items.json 进语料库。

为什么要它：
  跨版本迁移（0.4.x）的映射表必须由真实版本差异喂出来，不能凭记忆写。
  服务端各版本源码仓里带 database，但 GitHub 的 LFS 对象已被清（batch 返
  Object does not exist）。SP-Tushonka 是自建 LFS 的移植仓，对象还在：
    https://lfs.sp-tushonka.com/<owner>/<repo>/objects/<oid>

布局差异（实测）：
  3.x  SP-Tushonka/server        project/assets/database/templates/items.json
  4.0  SP-Tushonka/server-csharp Libraries/SPTarkov.Server.Assets/SPT_Data/database/templates/items.json
  4.1  SP-Tushonka/server-csharp Libraries/SPTushonka.Server.Assets/SPT_Data/database/templates/items.json

用法：
  python tools/corpus/fetch.py 3.5.1 3.9.9 3.11.5 4.0.0 4.1.6
"""

import hashlib
import io
import json
import os
import re
import subprocess
import sys
import time
import urllib.request

CORPUS = os.path.join(os.path.dirname(os.path.abspath(__file__)), "corpus")
TMP = os.environ.get("TEMP", os.path.join(os.environ.get("USERPROFILE", "."), "AppData", "Local", "Temp"))
PROXY = "https://ghfast.top/"
LFS = "https://lfs.sp-tushonka.com/{owner}/{repo}/objects/{oid}"

REPOS = [
    ("SP-Tushonka", "server", ("project/assets/database/templates/items.json",)),
    ("SP-Tushonka", "server-csharp", (
        "Libraries/SPTushonka.Server.Assets/SPT_Data/database/templates/items.json",
        "Libraries/SPTarkov.Server.Assets/SPT_Data/database/templates/items.json",
    )),
]


def sh(args, timeout=180):
    return subprocess.run(args, capture_output=True, timeout=timeout)


def curl(url, out, resume=False, timeout=180):
    args = ["curl.exe", "-sSL", "--max-time", str(timeout)]
    if resume:
        args.append("-C")
        args.append("-")
    args += ["-o", out, url]
    return sh(args)


def get_text(url):
    for u in (url, PROXY + url):
        for _ in range(2):
            try:
                r = urllib.request.urlopen(urllib.request.Request(u, headers={"User-Agent": "phx"}), timeout=30)
                return r.read().decode("utf-8", "replace")
            except Exception:
                time.sleep(1)
    return None


def api(url):
    for _ in range(3):
        try:
            r = urllib.request.urlopen(urllib.request.Request(
                url, headers={"User-Agent": "phx", "Accept": "application/vnd.github+json"}), timeout=30)
            return json.load(r)
        except Exception:
            time.sleep(1.5)
    return None


def locate_items_path(owner, repo, tag):
    tree = api(f"https://api.github.com/repos/{owner}/{repo}/git/trees/{tag}?recursive=1")
    if not tree:
        return None
    hits = [x["path"] for x in tree.get("tree", [])
            if x["path"].endswith("SPT_Data/database/templates/items.json") or
            x["path"].endswith("database/templates/items.json")]
    hits = [h for h in hits if "/Testing/" not in h]
    return hits[0] if hits else None


def parse_pointer(text):
    if not text or not text.startswith("version https://git-lfs"):
        return None
    oid = re.search(r"^oid sha256:([0-9a-f]{64})$", text, re.M)
    size = re.search(r"^size (\d+)$", text, re.M)
    if not oid or not size:
        return None
    return oid.group(1), int(size.group(1))


def fetch_plain(url, out):
    """普通文件（非 LFS）也要能续：raw 走代理时经常半截断，边下边试解析。"""
    for _ in range(25):
        curl(url, out, resume=os.path.exists(out) and os.path.getsize(out) > 0, timeout=120)
        if not os.path.exists(out):
            continue
        try:
            json.load(io.open(out, encoding="utf-8-sig"))
            return
        except Exception:
            time.sleep(0.3)
    raise SystemExit(f"普通文件下不全：{url}")


def fetch_lfs(owner, repo, oid, size, out):
    url = LFS.format(owner=owner.lower(), repo=repo, oid=oid)
    for _ in range(20):
        have = os.path.getsize(out) if os.path.exists(out) else 0
        if have >= size:
            break
        curl(url, out, resume=True, timeout=180)
        time.sleep(0.4)
    if not os.path.exists(out) or os.path.getsize(out) != size:
        raise SystemExit(f"LFS 取不全：{oid} 期望 {size}，实得 {os.path.getsize(out) if os.path.exists(out) else 0}")
    digest = hashlib.sha256(open(out, "rb").read()).hexdigest()
    if digest != oid:
        raise SystemExit(f"LFS 校验失败：{digest} != {oid}")
    return digest


def fetch_one(version):
    dest = os.path.join(CORPUS, version)
    os.makedirs(dest, exist_ok=True)
    out = os.path.join(dest, "items.json")
    if os.path.exists(out) and os.path.getsize(out) > 1000:
        try:
            n = len(json.load(io.open(out, encoding="utf-8-sig")))
            print(f"[skip] {version} 已有 {n} 模板")
            return version, n, os.path.getsize(out), "cached"
        except Exception:
            pass
    for owner, repo, _paths in REPOS:
        if not locate_items_path(owner, repo, version):
            continue
        path = locate_items_path(owner, repo, version)
        raw_url = f"https://raw.githubusercontent.com/{owner}/{repo}/{version}/{path}"
        print(f"[get ] {version} <- {owner}/{repo}:{path}")
        curl(raw_url, out, timeout=120)
        head = ""
        if os.path.exists(out):
            with io.open(out, "rb") as f:
                head = f.read(64).decode("utf-8", "replace")
        ptr = None
        if head.startswith("version https://git-lfs"):
            ptr = parse_pointer(io.open(out, encoding="utf-8-sig", errors="replace").read(200))
        if ptr:
            oid, size = ptr
            print(f"[lfs ] {version} oid={oid[:12]}… size={size}")
            fetch_lfs(owner, repo, oid, size, out)
            digest = oid
        else:
            if os.path.exists(out):
                os.remove(out)
            fetch_plain(raw_url, out)
            digest = hashlib.sha256(open(out, "rb").read()).hexdigest()
        data = json.load(io.open(out, encoding="utf-8-sig"))
        manifest = {"version": version, "source": f"{owner}/{repo}@{version}", "path": path,
                    "bytes": os.path.getsize(out), "templates": len(data), "sha256": digest}
        io.open(os.path.join(dest, "manifest.json"), "w", encoding="utf-8", newline="\n").write(
            json.dumps(manifest, ensure_ascii=False, indent=2) + "\n")
        print(f"[ok  ] {version} {len(data)} 模板 / {os.path.getsize(out)} B")
        return version, len(data), os.path.getsize(out), digest
    raise SystemExit(f"找不到 {version} 的 items.json")


def main(argv):
    versions = argv[1:] or ["3.5.1", "3.9.9", "3.11.5", "4.0.0", "4.1.6"]
    os.makedirs(CORPUS, exist_ok=True)
    rows = [fetch_one(v) for v in versions]
    io.open(os.path.join(CORPUS, "INDEX.md"), "w", encoding="utf-8", newline="\n").write(
        "# 语料索引（items.json）\n\n| 版本 | 模板数 | 字节 | 来源 |\n|---|---|---|---|\n" +
        "\n".join(f"| {v} | {n} | {b} | {s[:16]}… |" for v, n, b, s in rows) + "\n")
    print("已写 corpus/INDEX.md")


if __name__ == "__main__":
    main(sys.argv)
