# -*- coding: utf-8 -*-
"""把合成档里的护甲挪到「两版都活、且在 4.1.6 有插板槽」的 id 上。

为什么需要这一步：3.5.1 的 240 件护甲里，只有 93 件在 4.1.6 里 id 没变且带插板槽。
合成档原先那两件恰好落在没槽/换号的那一堆里，于是「补板」这条路整条没被跑到。
这里只改样本的 _tpl 与旧字段，让插板路径有真实数据可走；原始样本另存 .orig.json。

用法：python tools/corpus/refit_armor.py
"""
import json
import os
import shutil

BASE = os.path.join(os.path.dirname(os.path.abspath(__file__)), "corpus")
OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "out")
SAMPLE = os.path.join(OUT, "sample-3.5.1.json")
KEEP = os.path.join(OUT, "sample-3.5.1.orig.json")


def load(ver):
    for c in (
        os.path.join(BASE, ver, "db", "templates", "items.json"),
        os.path.join(BASE, ver, "items.json"),
    ):
        if os.path.exists(c) and os.path.getsize(c) > 1024:
            with open(c, encoding="utf-8") as f:
                return json.load(f)
    raise SystemExit("缺语料：" + ver)


def armor_class(tpl):
    props = (tpl.get("_props") or {}) if isinstance(tpl, dict) else {}
    return props.get("armorClass")


def slots_of(tpl):
    props = (tpl.get("_props") or {}) if isinstance(tpl, dict) else {}
    s = props.get("Slots")
    return s if isinstance(s, list) else []


def main():
    if not os.path.exists(KEEP):
        shutil.copy(SAMPLE, KEEP)
        print("原始样本已另存：", KEEP)

    d351 = load("3.5.1")
    d416 = load("4.1.6")

    # 两版都活、4.1.6 带插板槽、旧库里 armorClass ≥ 3 的护甲，按 id 排序取前几个
    alive = []
    for tpl_id, t in d351.items():
        if not isinstance(t, dict) or t.get("_type") != "Item":
            continue
        if not armor_class(t):
            continue
        t46 = d416.get(tpl_id)
        if not t46 or not slots_of(t46):
            continue
        alive.append((str(armor_class(t)), tpl_id))
    alive.sort(key=lambda x: (-int(x[0]), x[1]))
    picks = [p[1] for p in alive[:4]]
    if len(picks) < 2:
        raise SystemExit("找不到足够的幸存护甲")
    print("选用的护甲 id：", picks)

    with open(KEEP, encoding="utf-8") as f:
        prof = json.load(f)
    items = prof["characters"]["pmc"]["Inventory"]["items"]

    targets = [
        it for it in items
        if str(it.get("_tpl", "")) in d351
        and armor_class(d351[str(it["_tpl"])])
    ]
    print("样本里原来的护甲条目：", [(it["_id"][:8], it["_tpl"]) for it in targets])
    if not targets:
        raise SystemExit("样本里没有护甲条目可改")

    for i, it in enumerate(targets):
        new_tpl = picks[i % len(picks)]
        cls = armor_class(d351[new_tpl])
        it["_tpl"] = new_tpl
        upd = it.setdefault("upd", {})
        # 第一件满耐久；第二件 0/满（玩家自己拆了板）→ 走策略 C
        if i == 0:
            upd["Durability"] = 40
            upd["MaxDurability"] = 40
        else:
            upd["Durability"] = 0
            upd["MaxDurability"] = 40
        upd["armorClass"] = cls
        print(f"  改 {it['_id'][:8]} → {new_tpl}（旧库等级 {cls}，4.1.6 槽数 {len(slots_of(d416[new_tpl]))}）")

    with open(SAMPLE, "w", encoding="utf-8") as f:
        json.dump(prof, f, ensure_ascii=False, indent=2)
    print("已写回：", SAMPLE)


if __name__ == "__main__":
    main()
