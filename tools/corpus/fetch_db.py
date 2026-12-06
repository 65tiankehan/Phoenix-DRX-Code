# 需要 Python（本机 python3 是 Store 占位，用 python）
"""
按版本抓「整套数据库」（不只 items.json），来源是各版本源码 tag 的 tar 包。

为什么要它：
  跨版本迁移不只动模板 —— 任务条件、商人报价、藏身处等级、本地化键都会变。
  这些在仓库里是普通文件（<5MB 的都不是 LFS），能整包取回。

产物：tools/corpus/corpus/<version>/db/<database 下相对路径>
      （LFS 指针文件保留原样，diff 时会被识别并跳过）

用法：
  python tools/corpus/fetch_db.py 3.5.1 3.9.9 3.11.5 4.0.0 4.1.6
"""

import io
import json
import os
import subprocess
import sys
import tarfile
import time
import urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.join(HERE, "corpus")
TMP = os.environ.get("TEMP", ".")
PROXY = "https://ghfast.top/"

REPOS = [
    ("SP-Tushonka", "server"),
    ("SP-Tushonka", "server-csharp"),
]


def sh(args, timeout=1200):
    return subprocess.run(args, capture_output=True, timeout=timeout)


def download(url, out, timeout=900):
    """下到 out；返回 True 只代表「文件已落地且非空」，完整性与解包由 extract_db 校验。"""
    for attempt in range(3):
        args = ["curl.exe", "-sSL", "--retry", "3", "--retry-delay", "2",
                "--max-time", str(timeout), "-o", out, url]
        if os.path.exists(out) and os.path.getsize(out) > 0:
            args[1:1] = ["-C", "-"]
        r = sh(args)
        size = os.path.getsize(out) if os.path.exists(out) else 0
        print(f"    curl {r.returncode} {size/1048576:.1f}MB <- {url[:48]}…", flush=True)
        if size > 1_000_000 and r.returncode == 0:
            return True
        time.sleep(2)
    return False


def api(url):
    for _ in range(3):
        try:
            r = urllib.request.urlopen(urllib.request.Request(
                url, headers={"User-Agent": "phx", "Accept": "application/vnd.github+json"}), timeout=30)
            return json.load(r)
        except Exception:
            time.sleep(1.5)
    return None


def pick_repo(version):
    """4.x 的数据库在 server-csharp，3.x 在 server。用目录探测确认，别靠版本号猜。"""
    for owner, repo in REPOS:
        tree = api(f"https://api.github.com/repos/{owner}/{repo}/git/trees/{version}?recursive=1")
        if not tree:
            continue
        paths = [x["path"] for x in tree.get("tree", []) if x["path"].endswith("/database/globals.json")]
        paths = [p for p in paths if "/Testing/" not in p]
        if paths:
            return owner, repo, paths[0].rsplit("/database/", 1)[0] + "/database"
    return None


def extract_db(tar_path, prefix, dest):
    """只解 <prefix>/ 下的文件。tar 里的路径带一层 <repo>-<tag>/，所以按中段匹配。"""
    os.makedirs(dest, exist_ok=True)
    needle = "/" + prefix.strip("/") + "/"
    kept = 0
    with tarfile.open(tar_path, "r:gz") as tf:
        for m in tf:
            if not m.isfile():
                continue
            name = "/" + m.name.lstrip("/")
            idx = name.find(needle)
            if idx < 0:
                continue
            rel = name[idx + len(needle):]
            if not rel or rel.endswith("/"):
                continue
            target = os.path.join(dest, rel.replace("/", os.sep))
            os.makedirs(os.path.dirname(target), exist_ok=True)
            with tf.extractfile(m) as src, open(target, "wb") as dst:
                dst.write(src.read())
            kept += 1
    return kept


def fetch(version):
    dest = os.path.join(ROOT, version, "db")
    if os.path.isdir(dest) and os.path.exists(os.path.join(dest, "templates", "items.json")):
        print(f"[skip] {version} 已有 db/")
        return version, "cached"
    picked = pick_repo(version)
    if not picked:
        raise SystemExit(f"{version}: 找不到 database 目录")
    owner, repo, prefix = picked
    tar_path = os.path.join(TMP, f"spt-{version}.tar.gz")
    base = f"https://codeload.github.com/{owner}/{repo}/tar.gz/refs/tags/{version}"
    # 镜像优先：gh-proxy 实测约 260 kB/s，直连约 110 kB/s，ghfast 对该 URL 返回 403
    urls = [
        "https://gh-proxy.com/" + base,
        base,
        PROXY + base,
    ]
    n = 0
    last = None
    for u in urls:
        print(f"  [{version}] 尝试 {u[:60]}…", flush=True)
        if download(u, tar_path) is False:
            continue
        try:
            n = extract_db(tar_path, prefix, dest)
            break
        except Exception as e:  # 半截 tar / gzip 截断，换下一条线路重下
            last = e
            print(f"    解包失败（{type(e).__name__}: {e}），换线路重下", flush=True)
            if os.path.exists(tar_path):
                os.remove(tar_path)
    if n == 0:
        raise SystemExit(f"{version}: tar 下载/解包都失败（{last}）")
    os.remove(tar_path)
    print(f"[ok  ] {version} {n} 个文件 <- {owner}/{repo}:{prefix}", flush=True)
    return version, f"{owner}/{repo}:{prefix} ({n} files)"


def main(argv):
    versions = argv[1:] or ["3.5.1", "3.9.9", "3.11.5", "4.0.0", "4.1.6"]
    rows = [fetch(v) for v in versions]
    io.open(os.path.join(ROOT, "INDEX-DB.md"), "w", encoding="utf-8", newline="\n").write(
        "# 语料索引（整套数据库）\n\n| 版本 | 来源 |\n|---|---|\n" +
        "\n".join(f"| {v} | {s} |" for v, s in rows) + "\n")


if __name__ == "__main__":
    main(sys.argv)
