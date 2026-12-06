# 需要 Python（本机 python3 是 Store 占位，用 python）
"""
生成「护甲插板化」映射表 v0 —— 机械可生成的部分，不做语义裁决。

口径（只看模板层，不猜存档层）：
  3.11.5 与 4.1.6 两边都存在、且槽位集合不同的模板，按差异分四类：
    plates_added  旧无插板槽 → 新版有插板/衬垫槽（护甲插板化）
    plates_grown  已有插板槽，新版又多出若干（补片）
    renamed       数量不变、名字变了（真改名，如 mod_pistol_grip → mod_pistolgrip）
    other         其余（含「减槽」，单独列，不猜原因）

输出：
  tools/corpus/out/plate-map-v0.json   机器可读（迁移用）
  docs/design/映射表-护甲插板-v0.md     人读（规则 + 明细）

注意：本脚本只回答「模板变了什么」，不回答「旧存档里的护甲要不要补插板、耐久怎么分」——
后者是 R3 语义裁决，表里只写 recommended_action，留给决策。
"""

import io
import json
import os

HERE = os.path.dirname(os.path.abspath(__file__))
CORPUS = os.path.join(HERE, "corpus")
OUT = os.path.join(HERE, "out")
SRC, DST = os.environ.get("MAP_SRC", "3.5.1"), os.environ.get("MAP_DST", "4.1.6")

PLATE_HINTS = ("plate", "soft_armor", "helmet_", "collar", "groin", "shoulder")


def load_items(version):
    with io.open(os.path.join(CORPUS, version, "items.json"), encoding="utf-8-sig") as f:
        return json.load(f)


def load_names(version):
    p = os.path.join(CORPUS, version, "db", "locales", "global", "en.json")
    if not os.path.exists(p):
        return {}
    with io.open(p, encoding="utf-8-sig") as f:
        d = json.load(f)
    return {k[:-5]: v for k, v in d.items() if k.endswith(" Name") and isinstance(v, str)}


def slots_of(item):
    return [s.get("_name") or "" for s in ((item.get("_props") or {}).get("Slots") or [])]


def is_plate(slot):
    s = slot.lower()
    return any(h.lower() in s for h in PLATE_HINTS)


def category_of(slots):
    if any(s.lower().startswith("helmet_") for s in slots):
        return "helmet"
    if any("plate" in s.lower() or "soft_armor" in s.lower() for s in slots):
        return "body_armor"
    return "other"


def classify(old, new):
    so, sn = set(old), set(new)
    # 只差大小写：3.5.1 的 Team Wendy 是 helmet_back/helmet_top，4.x 是 Helmet_back/Helmet_top。
    # 这种不算结构变化，但写盘必须用目标版本的原样拼写，所以单独成一类。
    if {s.lower() for s in so} == {s.lower() for s in sn}:
        return "case_only", sorted(sn - so), sorted(so - sn)
    added = sorted(sn - so)
    removed = sorted(so - sn)
    if added and not removed:
        kind = "plates_added" if all(is_plate(s) for s in added) else "slots_added"
    elif added and removed and len(added) == len(removed):
        kind = "renamed"
    elif added and removed:
        kind = "mixed"
    elif removed:
        kind = "slots_removed"
    else:
        kind = "noop"
    return kind, added, removed


def main():
    os.makedirs(OUT, exist_ok=True)
    a, b = load_items(SRC), load_items(DST)
    names = load_names(DST)
    names.update({k: v for k, v in load_names(SRC).items() if k not in names})

    entries = []
    for tpl in sorted(set(a) & set(b)):
        old, new = slots_of(a[tpl]), slots_of(b[tpl])
        if old == new:
            continue
        kind, added, removed = classify(old, new)
        cat = category_of(added or new or old)
        action = {
            "plates_added": "按 zone 补齐插板子件（模板清单见 slots_added）；旧耐久如何拆到插板需 R3 裁决",
            "plates_grown": "同上，只补新增的槽",
            "renamed": "按 slots_removed → slots_added 顺序人工确认后改写槽名",
            "mixed": "人工裁决：槽位同时增减，可能是结构重排",
            "slots_removed": "人工裁决：新版少了槽位，旧档里的子件可能无处安放",
        }.get(kind, "无动作")
        entries.append({
            "tpl": tpl,
            "name": names.get(tpl, ""),
            "kind": kind,
            "category": cat,
            "slots_added": added,
            "slots_removed": removed,
            "recommended_action": action,
            "confidence": "high" if kind in ("plates_added", "plates_grown") and cat != "other" else "review",
        })

    stats = {}
    for e in entries:
        stats[e["kind"]] = stats.get(e["kind"], 0) + 1
    with io.open(os.path.join(OUT, "plate-map-v0.json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump({
            "from": SRC,
            "to": DST,
            "generated_by": "tools/corpus/gen_plate_map.py",
            "counts": stats,
            "entries": entries,
        }, f, ensure_ascii=False, indent=1)
        f.write("\n")

    write_md(entries, stats)
    print(f"{SRC} -> {DST}: {len(entries)} 个模板槽位有变 {stats}")
    print(f"写出 {os.path.join(OUT, 'plate-map-v0.json')} 与 docs/design/映射表-护甲插板-v0.md")


def write_md(entries, stats):
    plates = [e for e in entries if e["kind"] in ("plates_added", "plates_grown") and e["category"] != "other"]
    helmets = [e for e in plates if e["category"] == "helmet"]
    body = [e for e in plates if e["category"] == "body_armor"]
    renamed = [e for e in entries if e["kind"] == "renamed"]
    other = [e for e in entries if e["kind"] in ("mixed", "slots_removed") or (e["kind"] in ("plates_added", "plates_grown") and e["category"] == "other")]

    L = [
        "# 映射表 · 护甲插板化 v0",
        "",
        f"> 来源：`{SRC}` → `{DST}` 的模板 `_props.Slots` 比对（`tools/corpus/gen_plate_map.py` 机械生成）。",
        "> 这一版**只记录模板层事实**，不裁决「旧存档的护甲要不要补插板、耐久怎么拆」——那是 R3，需要单独定。",
        "> 适用范围：只有 `3.5.1 – 3.9.9` 的旧档会遇到插板补齐；`3.11.5 → 4.1.6` 实测 **0 个模板槽位变化**，不需要这张表。",
        "",
        "## 一、规则（迁移时怎么用）",
        "",
        "1. 旧档里某件护甲/头盔在目标版本要求插板槽，而旧档只有一件成品：",
        "   **不要**简单复制一件同名物品。按 `slots_added` 里的槽逐个补子件，`slotId` 用槽名，`parentId` 指向这件护甲。",
        "   插板模板的选择属于 R3 裁决（默认满耐久？按旧耐久比例拆？）。",
        "2. 槽名大小写不统一（既见 `Front_plate` 也见 `front_plate`），写盘时**照抄目标版本模板里的原样字符串**，不要自己规范大小写。",
        "3. `renamed` 类不能自动改：数量相同但顺序未必对应，必须人工确认一对一的映射后再写表。",
        "4. `slots_removed` / `mixed` 一律进失败清单，不猜。",
        "",
        f"## 二、机械可生成的部分：{len(plates)} 件（头盔 {len(helmets)} / 躯干 {len(body)}）",
        "",
        "| 模板 | 名称 | 类别 | 新增槽 |",
        "|---|---|---|---|",
    ]
    for e in plates[:400]:
        L.append(f"| `{e['tpl']}` | {e['name']} | {e['category']} | {', '.join(e['slots_added'])} |")
    if len(plates) > 400:
        L.append(f"| … | 其余 {len(plates) - 400} 件见 JSON | | |")

    L += ["", "## 三、需要人工确认（不改就会静默丢子件）", ""]
    if renamed:
        L += ["### 3.1 纯改名", "", "| 模板 | 名称 | 旧槽 | 新槽 |", "|---|---|---|---|"]
        for e in renamed[:200]:
            L.append(f"| `{e['tpl']}` | {e['name']} | {', '.join(e['slots_removed'])} | {', '.join(e['slots_added'])} |")
    if other:
        L += ["", "### 3.2 结构重排 / 减槽 / 非护甲槽位变化", "", "| 模板 | 名称 | 类别 | 加 | 减 |", "|---|---|---|---|---|"]
        for e in other[:200]:
            L.append(f"| `{e['tpl']}` | {e['name']} | {e['kind']} | {', '.join(e['slots_added'])} | {', '.join(e['slots_removed'])} |")
    L += [
        "",
        "## 四、统计",
        "",
        "| 类别 | 数量 |",
        "|---|---|",
    ]
    for k, v in sorted(stats.items(), key=lambda x: -x[1]):
        L.append(f"| {k} | {v} |")
    L += ["", "机器可读版本：`tools/corpus/out/plate-map-v0.json`（字段 tpl / name / kind / category / slots_added / slots_removed / recommended_action / confidence）。", ""]

    p = os.path.join(os.path.dirname(HERE), "..", "docs", "design", "映射表-护甲插板-v0.md")
    p = os.path.abspath(p)
    os.makedirs(os.path.dirname(p), exist_ok=True)
    with io.open(p, "w", encoding="utf-8", newline="\n") as f:
        f.write("\n".join(L))


if __name__ == "__main__":
    main()



