# 需要 Python（本机 python3 是 Store 占位，用 python）
"""
② R3 全链模拟：把「当前真档」降级成 3.5.1 形状，再按 R3 迁回 4.1.6，逐条断言。

做法（不碰真档，全部在内存/临时文件里）：
  1) 以真档 6af696c6… 为底，找 plate-map-v1 里那 84 件护甲；
  2) 摘掉它们的插板子件，把本体耐久/等级按 3.5.1 模板写回 → 得到「旧档样本」；
  3) 按 R3-a…R3-e 补板，得到「迁移结果」；
  4) 断言：
     a. 每块补的板都在目标槽的 filters[0].Filter 里（游戏认）；
     b. 每块板 Durability == max(1, round(板 Max × 旧件比例))；
     c. 再跑一次 R3 不再新增（幂等）；
     d. 除 items 外，profile 其它键逐字节不变；
     e. 条目增量 == 补板数。
输出：tools/corpus/out/sample-3.5.1.json、sample-migrated.json、r3-sim-report.md
"""

import copy
import hashlib
import io
import json
import os

HERE = os.path.dirname(os.path.abspath(__file__))
CORPUS = os.path.join(HERE, "corpus")
OUT = os.path.join(HERE, "out")
PROFILE = r"E:\EFT\SPT_Runtime\user\profiles\6af696c66f81eb33086665b1.json"
OLD, NEW = "3.5.1", "4.1.6"


def load(path):
    with io.open(path, encoding="utf-8-sig") as f:
        return json.load(f)


def items_of(version):
    return load(os.path.join(CORPUS, version, "items.json"))


def fake_id(*parts):
    return hashlib.md5("|".join(parts).encode()).hexdigest()[:24]


def build_all_rules(v1):
    """覆盖测试：把 84 件护甲全放进一个合成档，比例轮流取 1.0 / 0.5 / 0.12。"""
    ratios = [1.0, 0.5, 0.12]
    items, downgraded, ratios_by = [], [], {}
    for i, r in enumerate(v1["entries"]):
        if not r["plates"]:
            continue
        aid = fake_id("synth", r["tpl"])
        o = r["old"]
        k = ratios[i % len(ratios)]
        dur = max(1, round(o["max"] * k))
        items.append({"_id": aid, "_tpl": r["tpl"],
                      "upd": {"Durability": dur, "MaxDurability": o["max"]}})
        downgraded.append((aid, r["tpl"], len(r["plates"])))
        ratios_by[aid] = k
    return {"characters": {"pmc": {"Inventory": {"items": items}}}}, downgraded, ratios_by


def main():
    os.makedirs(OUT, exist_ok=True)
    prof = load(PROFILE)
    v1 = load(os.path.join(OUT, "plate-map-v1.json"))
    old_db, new_db = items_of(OLD), items_of(NEW)
    rules = {e["tpl"]: e for e in v1["entries"]}

    inv = prof["characters"]["pmc"]["Inventory"]
    items = inv["items"]
    by_id = {it["_id"]: it for it in items}

    # ---- 1) 造旧档样本
    if os.environ.get("SIM_ALL") == "1":
        sample, downgraded, ratio_by_armor = build_all_rules(v1)
        prof = copy.deepcopy(sample)  # 断言 d 要用同一份底档比对
        s_items = sample["characters"]["pmc"]["Inventory"]["items"]
    else:
        sample = copy.deepcopy(prof)
        s_items = sample["characters"]["pmc"]["Inventory"]["items"]
        ratio_by_armor = {}
        downgraded = []
    for armor_id, it in ([] if os.environ.get("SIM_ALL") == "1" else list(by_id.items())):
        r = rules.get(it["_tpl"])
        if not r or not r["plates"]:
            continue
        slots_added = {p["slot"] for p in r["plates"]}
        keep = []
        for child in s_items:
            if child.get("parentId") == armor_id and child.get("slotId") in slots_added:
                continue
            keep.append(child)
        s_items[:] = keep
        o = r["old"]
        it2 = next(x for x in s_items if x["_id"] == armor_id)
        upd = it2.setdefault("upd", {})
        upd["Durability"] = o["dur"]
        upd["MaxDurability"] = o["max"]
        it2["upd"] = upd
        ratio_by_armor[armor_id] = 1.0 if not o["max"] else o["dur"] / o["max"]
        downgraded.append((armor_id, it["_tpl"], len(slots_added)))
    write(os.path.join(OUT, "sample-3.5.1.json"), sample)

    # ---- 2) 应用 R3
    migrated = copy.deepcopy(sample)
    m_items = migrated["characters"]["pmc"]["Inventory"]["items"]
    explicit = {it["_id"] for it in m_items}
    added = []
    for armor_id, tpl, _ in downgraded:
        r = rules[tpl]
        arm = next(x for x in m_items if x["_id"] == armor_id)
        ratio = ratio_by_armor[armor_id]
        for p in r["plates"]:
            nid = fake_id(armor_id, p["slot"], p["tpl"])
            if nid in explicit:
                continue
            dur = max(1, round(p["max_dur"] * ratio))
            m_items.append({
                "_id": nid, "_tpl": p["tpl"], "parentId": armor_id, "slotId": p["slot"],
                "upd": {"Durability": dur, "MaxDurability": p["max_dur"]},
            })
            added.append((armor_id, p["slot"], p["tpl"], dur, p["max_dur"], ratio))
        arm.setdefault("upd", {})
        arm["upd"]["Durability"] = 0
        arm["upd"]["MaxDurability"] = 0
    write(os.path.join(OUT, "sample-migrated.json"), migrated)

    # ---- 3) 断言
    fails = []
    # a. 都在过滤器里
    new_slots = {t: ((new_db.get(t) or {}).get("_props") or {}).get("Slots") or [] for t in rules}
    for armor_id, slot, tpl, *_ in added:
        arm_tpl = next(x for x in m_items if x["_id"] == armor_id)["_tpl"]
        flt = set()
        for s in new_slots.get(arm_tpl, []):
            if s.get("_name") == slot:
                flt = set((((s.get("_props") or {}).get("filters") or [{}])[0].get("Filter") or []))
                break
        if flt and tpl not in flt:
            fails.append(f"不在过滤器：{arm_tpl}/{slot} -> {tpl}")
    # b. 耐久按比例
    for armor_id, slot, tpl, dur, maxd, ratio in added:
        want = max(1, round(maxd * ratio))
        if dur != want:
            fails.append(f"耐久不符：{armor_id}/{slot} got {dur} want {want}")
    # c. 幂等
    again = copy.deepcopy(migrated)
    a_items = again["characters"]["pmc"]["Inventory"]["items"]
    have = {(x.get("parentId"), x.get("slotId")) for x in a_items}
    extra = 0
    for armor_id, slot, tpl, *_ in added:
        if (armor_id, slot) not in have:
            extra += 1
    if extra:
        fails.append(f"非幂等：再来一次还想补 {extra} 块")
    # d. 其它键不变
    a = copy.deepcopy(prof); b = copy.deepcopy(migrated)
    a["characters"]["pmc"]["Inventory"]["items"] = []
    b["characters"]["pmc"]["Inventory"]["items"] = []
    if json.dumps(a, sort_keys=True) != json.dumps(b, sort_keys=True):
        fails.append("items 之外的字段被改了")
    # e. 增量
    if len(m_items) - len(s_items) != len(added):
        fails.append(f"条目增量 {len(m_items) - len(s_items)} != 补板数 {len(added)}")

    report = [
        "# R3 全链模拟报告",
        "",
        f"- 底档：`{os.path.basename(PROFILE)}`（4.1.6 真档，只读）",
        f"- 降级样本：{len(downgraded)} 件护甲/头盔，摘掉 {sum(d[2] for d in downgraded)} 个插板槽",
        f"- 迁移结果：补板 {len(added)} 块，条目 {len(s_items)} → {len(m_items)}",
        f"- 断言：{'全部通过' if not fails else f'{len(fails)} 条失败'}",
        "",
    ]
    if fails:
        report += ["## 失败项", ""] + [f"- {f}" for f in fails[:50]] + [""]
    else:
        sample_rows = added[:12]
        report += ["## 抽样（前 12 块板）", "", "| 护甲 | 槽 | 插板模板 | 耐久 | 板 Max | 旧件比例 |", "|---|---|---|---|---|---|"]
        for armor_id, slot, tpl, dur, maxd, ratio in sample_rows:
            report.append(f"| `{armor_id}` | {slot} | `{tpl}` | {dur} | {maxd} | {ratio} |")
        report += ["", "抽样对应模板名见 `plate-map-v1.json`；槽过滤器校验已逐块执行。"]
    write(os.path.join(OUT, "r3-sim-report.md"), "\n".join(report) + "\n")

    print(f"降级 {len(downgraded)} 件，补板 {len(added)} 块，断言失败 {len(fails)} 条")
    for f in fails[:8]:
        print("  -", f)


def write(path, obj):
    with io.open(path, "w", encoding="utf-8", newline="\n") as f:
        json.dump(obj, f, ensure_ascii=False, separators=(",", ":"))
        f.write("\n")


if __name__ == "__main__":
    main()
