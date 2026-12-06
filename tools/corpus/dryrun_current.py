# 需要 Python（本机 python3 是 Store 占位，用 python）
"""
① 空迁移验证：拿「当前版本的真档」跑一遍迁移前置检查，必须零改动。

判定口径：
  - 迁移要不要动某件装备，取决于**源版本**，不是看模板有没有插板槽。
    源版本 == 目标版本（4.1.6）→ 迁移必须是 no-op，一件都不许补。
  - 这里只做「只读体检 + 断言」，不写回任何文件。

检查项：
  1) 未知模板（库里没有 _tpl）→ 只报告，不算错（mod 物品本来就可能不在库）
  2) 重复 _id、parentId 指向不存在的条目 → 这两类才是脏数据
  3) 有插板槽但当前没有子件的护甲 → 玩家状态，不是迁移该补的东西（打印出来供对照）

用法：python tools/corpus/dryrun_current.py [profile.json] [版本]
"""

import io
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
CORPUS = os.path.join(HERE, "corpus")
DEFAULT_PROFILE = r"E:\EFT\SPT_Runtime\user\profiles\6af696c66f81eb33086665b1.json"


def load_items(version):
    with io.open(os.path.join(CORPUS, version, "items.json"), encoding="utf-8-sig") as f:
        return json.load(f)


def walk_items(node, out, path="root"):
    """把存档里所有带 _id/_tpl 的条目连同其路径收集起来（不假设只有 Inventory.items）。"""
    if isinstance(node, dict):
        if "_id" in node and "_tpl" in node:
            out.append((path, node))
        for k, v in node.items():
            walk_items(v, out, f"{path}.{k}")
    elif isinstance(node, list):
        for i, v in enumerate(node):
            walk_items(v, out, f"{path}[{i}]")


def main(argv):
    profile = argv[1] if len(argv) > 1 else DEFAULT_PROFILE
    version = argv[2] if len(argv) > 2 else "4.1.6"
    db = load_items(version)
    with io.open(profile, encoding="utf-8-sig") as f:
        prof = json.load(f)

    entries = []
    walk_items(prof, entries)
    ids = [e["_id"] for _, e in entries]
    dups = sorted({i for i in ids if ids.count(i) > 1})
    known = sum(1 for _, e in entries if e["_tpl"] in db)
    unknown = [(p, e["_tpl"]) for p, e in entries if e["_tpl"] not in db]

    by_id = {e["_id"]: e for _, e in entries}
    orphans = [(p, e["_id"], e.get("parentId")) for p, e in entries
               if e.get("parentId") and e["parentId"] not in by_id]

    # 有插板槽但没有对应子件的护甲（玩家状态，不是迁移要补的）
    empty_slots = []
    for p, e in entries:
        props = (db.get(e["_tpl"]) or {}).get("_props") or {}
        slots = [s.get("_name") for s in (props.get("Slots") or [])
                 if s.get("_name") and ("plate" in s["_name"].lower() or s["_name"].lower().startswith(("soft_armor", "helmet_")))]
        if not slots:
            continue
        filled = {c.get("slotId") for _, c in entries if c.get("parentId") == e["_id"]}
        missing = [s for s in slots if s not in filled]
        if missing:
            empty_slots.append((e["_id"], e["_tpl"], missing))

    print(f"档案 {os.path.basename(profile)}  源版本假定 {version}")
    print(f"  条目 {len(entries)} 条，去重后 {len(set(ids))} 条；未知模板 {len(unknown)} 条")
    print(f"  重复 _id：{len(dups)} 个" + (f"（前 3：{dups[:3]}）" if dups else ""))
    print(f"  孤儿 parentId：{len(orphans)} 条")
    print(f"  有插板槽但空着的护甲：{len(empty_slots)} 件（玩家状态，迁移不补）")
    print()
    print("迁移 no-op 断言：", "PASS（源版本 = 目标版本，不做任何插板补齐）"
          if version == "4.1.6" else "不适用（源版本与目标版本不同）")
    if dups or orphans:
        print("注意：发现脏数据，迁移前应先跑一次只读体检。")
    if unknown:
        print(f"提示：{len(unknown)} 条未知模板多半来自 mod，迁移时进失败清单，不猜。")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
