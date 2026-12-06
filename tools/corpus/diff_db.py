# 需要 Python（本机 python3 是 Store 占位，用 python）
"""
非模板域的版本差异：任务 / 商人 / 藏身处 / 本地化 / globals。

只回答"这一域在版本间动了多少、动在哪"，不做映射决策。
口径尽量保守：只统计能确定的（数量、id 增删、键增删），不猜语义。

用法：
  python tools/corpus/diff_db.py                # 相邻版本 + 全跨度
  python tools/corpus/diff_db.py 3.11.5 4.1.6
"""

import io
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.join(HERE, "corpus")
OUT = os.path.join(ROOT, "diff-db")
DEFAULT = ["3.5.1", "3.9.9", "3.11.5", "4.0.0", "4.1.6"]


def load(version, *rel):
    p = os.path.join(ROOT, version, "db", *rel)
    if not os.path.exists(p):
        return None
    with io.open(p, "rb") as f:
        raw = f.read()
    if raw[:6] == b"versio":  # LFS 指针
        return None
    try:
        return json.loads(raw.decode("utf-8-sig"))
    except Exception:
        return None


def as_ids(obj):
    """quests/items 这类既可能是 {id: {...}} 也可能是 [...]，统一成 id 集合。"""
    if obj is None:
        return set()
    if isinstance(obj, dict):
        return set(obj.keys())
    if isinstance(obj, list):
        return {x.get("_id") or x.get("id") for x in obj if isinstance(x, dict)}
    return set()


def quest_conditions(quests):
    """每任务条件数量的分布，用来判断"结构变没变"。"""
    if not isinstance(quests, dict):
        return {}
    out = {}
    for qid, q in quests.items():
        if not isinstance(q, dict):
            continue
        conds = q.get("conditions") or q.get("_props", {}).get("conditions") or {}
        n = 0
        if isinstance(conds, dict):
            n = sum(len(v or []) for v in conds.values() if isinstance(v, list))
        elif isinstance(conds, list):
            n = len(conds)
        out[qid] = n
    return out


def trader_stats(version):
    base = os.path.join(ROOT, version, "db", "traders")
    stats = {}
    if not os.path.isdir(base):
        return stats
    for tid in sorted(os.listdir(base)):
        d = os.path.join(base, tid)
        if not os.path.isdir(d):
            continue
        assort = load(version, "traders", tid, "assort.json")
        items = len((assort or {}).get("items") or []) if isinstance(assort, dict) else 0
        levels = None
        b = load(version, "traders", tid, "base.json")
        if isinstance(b, dict):
            lv = b.get("loyaltyLevels")
            levels = len(lv) if isinstance(lv, list) else None
        stats[tid] = (items, levels)
    return stats


def recipe_count(obj):
    """production.json：3.9.9 是 list；3.11.5 起是 {recipes:[], cultistRecipes:[], …}。
    形态本身的变化要单独报，所以这里同时返回形态名与归一化后的配方数。"""
    if isinstance(obj, list):
        return "list", len(obj)
    if isinstance(obj, dict):
        n = 0
        for v in obj.values():
            if isinstance(v, list):
                n += len(v)
        return "dict(" + ",".join(sorted(obj.keys())) + ")", n
    return "none", None


def compare(a_ver, b_ver):
    res = {"a": a_ver, "b": b_ver, "domains": {}}

    # 任务
    qa, qb = load(a_ver, "templates", "quests.json"), load(b_ver, "templates", "quests.json")
    ia, ib = as_ids(qa), as_ids(qb)
    ca, cb = quest_conditions(qa), quest_conditions(qb)
    changed = sum(1 for k in ia & ib if ca.get(k) != cb.get(k))
    res["domains"]["任务"] = {
        "数量": (len(ia), len(ib)),
        "新增": len(ib - ia), "移除": len(ia - ib),
        "条件数变化的任务": changed,
    }

    # 商人
    ta, tb = trader_stats(a_ver), trader_stats(b_ver)
    shared = set(ta) & set(tb)
    assort_delta = sum(1 for k in shared if ta[k][0] != tb[k][0])
    level_delta = sum(1 for k in shared if ta[k][1] != tb[k][1])
    res["domains"]["商人"] = {
        "数量": (len(ta), len(tb)),
        "报价数变化": assort_delta,
        "等级档变化": level_delta,
    }

    # 藏身处
    ha = load(a_ver, "hideout", "areas.json")
    hb = load(b_ver, "hideout", "areas.json")
    pa = load(a_ver, "hideout", "production.json")
    pb = load(b_ver, "hideout", "production.json")
    def area_levels(h):
        """areas.json 在 3.x 是 list（每项 _id + stages{}），4.x 可能仍是 list；两种都收。"""
        if isinstance(h, list):
            return {x.get("_id") or x.get("id"): len(x.get("stages") or {}) for x in h if isinstance(x, dict)}
        if isinstance(h, dict):
            return {k: len(v.get("stages") or {}) for k, v in h.items() if isinstance(v, dict)}
        return {}
    la, lb = area_levels(ha), area_levels(hb)
    fa, na = recipe_count(pa)
    fb, nb = recipe_count(pb)
    res["domains"]["藏身处"] = {
        "区域数": (len(la), len(lb)),
        "区域等级变化": sum(1 for k in set(la) & set(lb) if la[k] != lb[k]),
        "配方形态": (fa, fb),
        "配方数": (na, nb),
    }

    # 本地化
    ea = load(a_ver, "locales", "global", "en.json")
    eb = load(b_ver, "locales", "global", "en.json")
    ka, kb = as_ids(ea), as_ids(eb)
    res["domains"]["本地化"] = {
        "键数": (len(ka), len(kb)),
        "新增": len(kb - ka), "移除": len(ka - kb),
    }

    # globals
    ga, gb = load(a_ver, "globals.json"), load(b_ver, "globals.json")
    sa = set(ga.keys()) if isinstance(ga, dict) else set()
    sb = set(gb.keys()) if isinstance(gb, dict) else set()
    res["domains"]["globals"] = {
        "顶层键": (len(sa), len(sb)),
        "新增": len(sb - sa), "移除": len(sa - sb),
    }
    return res


def render(res):
    L = [f"# {res['a']} → {res['b']} 非模板域差异\n"]
    for name, d in res["domains"].items():
        L.append(f"## {name}\n")
        for k, v in d.items():
            if isinstance(v, tuple):
                L.append(f"- {k}：{v[0]} → {v[1]}")
            else:
                L.append(f"- {k}：{v}")
        L.append("")
    return "\n".join(L) + "\n"


def main(argv):
    os.makedirs(OUT, exist_ok=True)
    if len(argv) == 3:
        pairs = [(argv[1], argv[2])]
    else:
        pairs = list(zip(DEFAULT, DEFAULT[1:])) + [(DEFAULT[0], DEFAULT[-1])]
    for a, b in pairs:
        if not os.path.isdir(os.path.join(ROOT, b, "db")):
            print(f"跳过 {a}->{b}：{b} 还没有 db/")
            continue
        res = compare(a, b)
        path = os.path.join(OUT, f"{a}-vs-{b}.md")
        io.open(path, "w", encoding="utf-8", newline="\n").write(render(res))
        q = res["domains"]["任务"]
        print(f"{a} -> {b}: 任务 {q['数量'][0]}->{q['数量'][1]} (+{q['新增']}/-{q['移除']}, 条件变 {q['条件数变化的任务']})  {os.path.basename(path)}")


if __name__ == "__main__":
    main(sys.argv)
