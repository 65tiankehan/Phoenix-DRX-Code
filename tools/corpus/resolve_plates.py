# 需要 Python（本机 python3 是 Store 占位，用 python）
"""
R3 裁决落地：把「旧护甲/头盔 → 新插板」从模板事实推进到可执行的补板清单。

输入：tools/corpus/out/plate-map-v0.json（模板层事实）+ 3.5.1/4.1.6 的 items.json（旧件属性、插板目录）
输出：tools/corpus/out/plate-map-v1.json、docs/design/映射表-护甲插板-v1-R3.md

规则（写进文档的就是这里实现的）：
  R3-a 选板：按槽名归类 zone（front / back / side / soft / helmet / aux），在同类候选里挑「等级不超过旧件、
        且 MaxDurability 最大」的那块。
  R3-b 不白送防护：候选里没有 armorClass ≤ 旧件的板 → 不补，记 class_blocked，进失败清单。
  R3-c 保真磨损：旧件 r = Durability / MaxDurability（Max=0 当 1）；每块板 Durability = max(1, round(plate.MaxDurability * r))。
  R3-d 本体置零：4.x 语义下护甲本体 Durability/MaxDurability = 0、armorClass = "0"，保护在插板上。
  R3-e 记录：每件产出 plates[] 与 failures[]，失败原因可枚举。
R3-f 不越权（2026-12-07 用户拍板）：旧件 Durability==0 且 MaxDurability>0 视为「玩家自己拆走了板」，不补，记 dismantled_by_player 进失败清单。

口径提示：这是「候选 + 规则」，不是「已裁决」。v1 里 confidence=rule 的条目可直接执行；
class_blocked 与 no_candidate 必须人工过一遍再进 0.4.x。
"""

import io
import json
import os

HERE = os.path.dirname(os.path.abspath(__file__))
CORPUS = os.path.join(HERE, "corpus")
OUT = os.path.join(HERE, "out")
OLD, NEW = "3.5.1", "4.1.6"

# 4.1.6 里插板的父模板（实测）
PARENT_HARD = "644120aa86ffbe10ee032b6f"    # 硬插板
PARENT_SOFT = "65649eb40bf0ed77b8044453"    # 软衬
PARENT_HELMET = "57bef4c42459772e8d35a53b"  # 头盔板 / 装甲件

ZONE_OF_SLOT = {
    "front_plate": "front",
    "back_plate": "back",
    "left_side_plate": "side",
    "right_side_plate": "side",
    "collar": "aux",
    "groin": "aux",
    "groin_back": "aux",
    "shoulder_l": "aux",
    "shoulder_r": "aux",
}


def load(version, rel):
    p = os.path.join(CORPUS, version, rel)
    if not os.path.exists(p):
        return {}
    with io.open(p, encoding="utf-8-sig") as f:
        return json.load(f)


def zone_of(slot, parent):
    s = slot.lower()
    if s in ZONE_OF_SLOT:
        return ZONE_OF_SLOT[s]
    if s.startswith("soft_armor"):
        return "soft"
    if s.startswith("helmet_"):
        return "helmet"
    if parent == PARENT_SOFT:
        return "soft"
    return "aux"


def classify_plate(tpl, item, name):
    p = item.get("_props") or {}
    parent = item.get("_parent")
    n = (name or "").lower()
    if parent == PARENT_SOFT:
        return "soft"
    if parent == PARENT_HELMET or "helmet" in n:
        return "helmet"
    if "(side)" in n:
        return "side"
    if "(front)" in n:
        return "front"
    if "(back)" in n:
        return "back"
    return "generic"


def build_catalog():
    items = load(NEW, "items.json")
    names = {k[:-5]: v for k, v in load(NEW, "db/locales/global/en.json").items()
             if k.endswith(" Name")}
    cat = {}
    for tpl, it in items.items():
        parent = it.get("_parent")
        if parent not in (PARENT_HARD, PARENT_SOFT, PARENT_HELMET):
            continue
        p = it.get("_props") or {}
        cls = int(p.get("armorClass") or 0)
        maxd = int(p.get("MaxDurability") or 0)
        if maxd <= 0:
            continue
        kind = classify_plate(tpl, it, names.get(tpl))
        cat.setdefault(kind, []).append({
            "tpl": tpl, "name": names.get(tpl, ""), "class": cls, "max_dur": maxd,
        })
    for k in cat:
        cat[k].sort(key=lambda x: (-x["class"], -x["max_dur"]))
    # generic 硬板同时可作 front/back
    cat["front"] = cat.get("front", []) + cat.get("generic", [])
    cat["back"] = cat.get("back", []) + cat.get("generic", [])
    return cat


def old_armor(tpl):
    it = load(OLD, "items.json").get(tpl) or {}
    p = it.get("_props") or {}
    return {
        "class": int(p.get("armorClass") or 0),
        "dur": int(p.get("Durability") or 0),
        "max": int(p.get("MaxDurability") or 0),
    }


def slot_filters(tpl_new, slot):
    """目标模板里该槽的 filters[0].Filter —— 游戏真正认的清单。"""
    it = load(NEW, "items.json").get(tpl_new) or {}
    for s in ((it.get("_props") or {}).get("Slots") or []):
        if s.get("_name") == slot:
            f = ((s.get("_props") or {}).get("filters") or [{}])[0]
            return f.get("Filter") or []
    return []


def meta_of(tpls):
    items = load(NEW, "items.json")
    names = {k[:-5]: v for k, v in load(NEW, "db/locales/global/en.json").items()
             if k.endswith(" Name")}
    out = {}
    for t in tpls:
        p = (items.get(t) or {}).get("_props") or {}
        maxd = int(p.get("MaxDurability") or 0)
        if maxd <= 0:
            continue
        out[t] = {"tpl": t, "name": names.get(t, ""),
                  "class": int(p.get("armorClass") or 0), "max_dur": maxd}
    return out


def main():
    os.makedirs(OUT, exist_ok=True)
    v0 = json.load(io.open(os.path.join(OUT, "plate-map-v0.json"), encoding="utf-8"))
    cat = build_catalog()
    out = []
    fails = {}
    for e in v0["entries"]:
        if e["kind"] not in ("plates_added", "plates_grown"):
            continue
        old = old_armor(e["tpl"])
        # R3-f：耐久 0 但上限还在 = 玩家自己把板拆走了，不替他补（尊重他的配置）
        dismantled = old["dur"] == 0 and old["max"] > 0
        r = (old["dur"] / old["max"]) if old["max"] else 1.0
        plates, failures = [], []
        if dismantled:
            for slot in e["slots_added"]:
                failures.append({"slot": slot, "zone": zone_of(slot, None),
                                 "reason": "dismantled_by_player", "filter_size": 0})
            fails["dismantled_by_player"] = fails.get("dismantled_by_player", 0) + len(e["slots_added"])
            out.append({
                "tpl": e["tpl"], "name": e["name"], "category": e["category"],
                "old": old, "ratio": 0.0, "plates": [], "failures": failures,
                "confidence": "review",
            })
            continue
        for slot in e["slots_added"]:
            zone = zone_of(slot, None)
            filt = slot_filters(e["tpl"], slot)
            pool = list(meta_of(filt).values()) if filt else list(cat.get(zone, []))
            allowed = [c for c in pool if 0 < c["class"] <= old["class"]] if old["class"] else []
            if not allowed:
                if not old["class"]:
                    reason = "no_old_class"
                elif filt:
                    reason = "slot_filter_class_blocked"
                else:
                    reason = "no_candidate"
                failures.append({"slot": slot, "zone": zone, "reason": reason,
                                 "filter_size": len(filt)})
                fails[reason] = fails.get(reason, 0) + 1
                continue
            c = max(allowed, key=lambda x: (x["max_dur"], x["class"]))
            dur = max(1, round(c["max_dur"] * r))
            plates.append({
                "slot": slot, "zone": zone, "tpl": c["tpl"], "name": c["name"],
                "class": c["class"], "max_dur": c["max_dur"], "durability": dur,
            })
        out.append({
            "tpl": e["tpl"], "name": e["name"], "category": e["category"],
            "old": old, "ratio": round(r, 3),
            "plates": plates, "failures": failures,
            "confidence": "rule" if plates and not failures else "review",
        })

    json.dump({"from": OLD, "to": NEW, "rules": "R3-a..R3-f",
               "counts": {"items": len(out), "plates": sum(len(x["plates"]) for x in out),
                          "failures": fails},
               "entries": out},
              io.open(os.path.join(OUT, "plate-map-v1.json"), "w", encoding="utf-8", newline="\n"),
              ensure_ascii=False, indent=1)
    write_md(out, fails)
    print(f"R3 v1: {len(out)} 件护甲/头盔，补板 {sum(len(x['plates']) for x in out)} 块，失败 {fails}")


def write_md(out, fails):
    L = [
        "# 映射表 · 护甲插板 v1（R3 规则版）",
        "",
        "> 由 `tools/corpus/resolve_plates.py` 按 R3-a…R3-e 机械生成；v0 只记模板事实，v1 才有「补哪块板、给多少耐久」。",
        "> 结论仍需人工过一遍 `confidence=review` 的条目，才能进 0.4.x 的自动迁移。",
        "",
        "## 一、规则（可直接执行的部分）",
        "",
        "| 规则 | 内容 |",
        "|---|---|",
        "| R3-a 选板 | **以目标模板该槽的 `filters[0].Filter` 为准**（游戏真正接受的清单）；清单为空时才回落到按 zone 分类的同类目录。候选里挑「等级≤旧件、MaxDurability 最大」的那块 |",
        "| R3-b 不白送防护 | 过滤器里没有 ≤ 旧件等级的板 → 不补，记 `slot_filter_class_blocked`（这就是游戏本身的表现，4.x 侧板只有 5/6 级） |",
        "| R3-c 保真磨损 | `r = 旧 Durability / 旧 MaxDurability`（Max=0 当 1）；每块板 `Durability = max(1, round(板 MaxDurability × r))` |",
        "| R3-d 本体置零 | 4.x 语义下护甲本体 `Durability=0 / MaxDurability=0 / armorClass=\"0\"`，保护在插板上 |",
        "| R3-e 记录 | 每件输出 `plates[]` + `failures[]`，失败原因可枚举 |",
        "",
        "### 为什么是「按比例」，不是「给满」",
        "",
        "给满等于白发一组全新插板：玩家一件 12% 耐久的旧护甲，迁移后变成一整组 100% 的板，等于凭空修好。",
        "按比例拆则「相对磨损」不变：旧件磨损 88%，每块板也只剩 12%。总耐久变大是插板机制本身的结果，不是迁移送的。",
        "",
        f"## 二、机械结果：{len(out)} 件，补板 {sum(len(x['plates']) for x in out)} 块",
        "",
        "| 模板 | 名称 | 旧等级/耐久 | 比例 | 补板数 | 失败 |",
        "|---|---|---|---|---|---|",
    ]
    for e in out[:120]:
        o = e["old"]
        L.append(f"| `{e['tpl']}` | {e['name'][:40]} | {o['class']} / {o['dur']}·{o['max']} | {e['ratio']} | {len(e['plates'])} | {len(e['failures'])} |")
    if len(out) > 120:
        L.append(f"| … | 其余 {len(out) - 120} 件见 JSON | | | | |")

    L += ["", "## 三、失败清单（必须人工处理）", ""]
    if not fails:
        L.append("无。")
    else:
        L += ["| 原因 | 数量 | 含义 |", "|---|---|---|", ]
        meaning = {
            "slot_filter_class_blocked": "该槽的过滤器里没有等级 ≤ 旧件的板；补了等于升级防护",
            "no_old_class": "旧件本身没有 armorClass（不是护甲类），不该进这张表",
            "no_candidate": "槽没有过滤器、同类目录也无候选，缺模板",
        }
        for k, v in sorted(fails.items(), key=lambda x: -x[1]):
            L.append(f"| `{k}` | {v} | {meaning.get(k, '')} |")
        L += ["", "逐条明细见 `tools/corpus/out/plate-map-v1.json` 的 `entries[].failures[]`。", "",
              "> 这些不是脚本保守，是**游戏本身也不允许**：目标模板该槽的 `filters[0].Filter` 里只有等级 5/6 的侧板，",
              "> 等级 ≤4 的甲本来就不能挂侧板。所以「少一块侧板」与 4.x 的原生表现一致，不算迁移损失。"]

    L += [
        "",
        "## 四、还没定的三件事（别当成已裁决）",
        "",
        "1. **软衬给不给**：槽位是模板声明的，过滤器也认，所以「补」是安全动作；但软衬在游戏里能拆下来单卖，",
        "   迁移时补的是「最小可用集合」。要不要所有软衬槽都补满，是玩法取舍，等真档跑一遍再定。",
        "2. **旧本体 armorClass 要不要写回**：现在按 4.x 模板写 `\"0\"`。如果某些 mod 依赖旧字段读防护值，需要额外兼容层。",
        "3. **旧件耐久为 0 的情形**：`r` 取 1（当全新处理）。如果真档里存在「Durability=0 但 Max>0」的残留数据，",
        "   那就等于白发满板——是否需要单独识别，要拿真档统计后再决定。",
        "",
    ]
    p = os.path.abspath(os.path.join(HERE, "..", "..", "docs", "design", "映射表-护甲插板-v1-R3.md"))
    io.open(p, "w", encoding="utf-8", newline="\n").write("\n".join(L))


if __name__ == "__main__":
    main()
