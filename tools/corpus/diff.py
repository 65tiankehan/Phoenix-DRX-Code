# 需要 Python（本机 python3 是 Store 占位，用 python）
"""
版本差异矩阵：把 corpus/<version>/items.json 按相邻版本比对，产出 Markdown。

用法：
  python tools/corpus/diff.py                # 按 INDEX 顺序比相邻版本
  python tools/corpus/diff.py 3.11.5 4.1.6   # 只比一对

产物：tools/corpus/corpus/diff/<A>-vs-<B>.md
口径（每件模板）：
  dim    占地 Width/Height 变
  stack  StackMaxSize 变
  slots  Slots[]._name 序列变（含增删改名）
  props  除上述外 _props 顶层键增删的数量（粗粒度，看结构漂移）
"""

import io
import json
import os
import sys

ROOT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "corpus")
OUT = os.path.join(ROOT, "diff")
DEFAULT = ["3.5.1", "3.9.9", "3.11.5", "4.0.0", "4.1.6"]


def load(version):
    p = os.path.join(ROOT, version, "items.json")
    with io.open(p, "rb") as f:
        return json.loads(f.read().decode("utf-8-sig"))


def name_of(item):
    return (item.get("_name") or "").strip()


def slots_of(props):
    return [s.get("_name") for s in (props.get("Slots") or [])]


def compare(a_ver, b_ver):
    a, b = load(a_ver), load(b_ver)
    sa, sb = set(a), set(b)
    added, removed = sorted(sb - sa), sorted(sa - sb)
    dim, stack, slots, props = [], [], [], []
    for t in sa & sb:
        pa, pb = (a[t].get("_props") or {}), (b[t].get("_props") or {})
        if (pa.get("Width"), pa.get("Height")) != (pb.get("Width"), pb.get("Height")):
            dim.append((t, name_of(b[t]), (pa.get("Width"), pa.get("Height")), (pb.get("Width"), pb.get("Height"))))
        if pa.get("StackMaxSize") != pb.get("StackMaxSize"):
            stack.append((t, name_of(b[t]), pa.get("StackMaxSize"), pb.get("StackMaxSize")))
        if slots_of(pa) != slots_of(pb):
            slots.append((t, name_of(b[t]), slots_of(pa), slots_of(pb)))
        ka, kb = set(pa), set(pb)
        if ka != kb:
            props.append((t, name_of(b[t]), sorted(ka - kb), sorted(kb - ka)))
    return dict(a_ver=a_ver, b_ver=b_ver, na=len(sa), nb=len(sb),
                added=added, removed=removed, dim=dim, stack=stack, slots=slots, props=props,
                names_b={t: name_of(b[t]) for t in list(sb)[:0]})


def render(r):
    L = []
    L.append(f"# {r['a_ver']} → {r['b_ver']} 模板差异\n")
    L.append(f"- 模板数：{r['na']} → {r['nb']}")
    L.append(f"- 新增 **{len(r['added'])}** / 移除 **{len(r['removed'])}**")
    L.append(f"- 占地变化 **{len(r['dim'])}** / 堆叠变化 **{len(r['stack'])}** / "
             f"槽位变化 **{len(r['slots'])}** / `_props` 键变化 **{len(r['props'])}**\n")

    def table(rows, head, fmt):
        if not rows:
            L.append("_无_\n")
            return
        L.append("| " + " | ".join(head) + " |")
        L.append("|" + "---|" * len(head))
        for row in rows[:200]:
            L.append("| " + " | ".join(str(x) for x in fmt(row)) + " |")
        if len(rows) > 200:
            L.append(f"\n_（其余 {len(rows) - 200} 条略）_")
        L.append("")

    L.append("## 槽位变化（迁移器最需要的）\n")
    table(r["slots"], ["tpl", "名称", "旧槽位", "新槽位"],
          lambda x: (x[0], x[1], ",".join(x[2]), ",".join(x[3])))
    L.append("## 占地变化\n")
    table(r["dim"], ["tpl", "名称", "旧 W×H", "新 W×H"], lambda x: (x[0], x[1], x[2], x[3]))
    L.append("## 堆叠变化\n")
    table(r["stack"], ["tpl", "名称", "旧", "新"], lambda x: (x[0], x[1], x[2], x[3]))
    L.append("## 新增模板（前 60）\n")
    table(r["added"], ["tpl"], lambda x: (x,))
    L.append("## 移除模板\n")
    table(r["removed"], ["tpl"], lambda x: (x,))
    return "\n".join(L) + "\n"


def main(argv):
    os.makedirs(OUT, exist_ok=True)
    pairs = []
    if len(argv) == 3:
        pairs = [(argv[1], argv[2])]
    else:
        vs = DEFAULT
        pairs = list(zip(vs, vs[1:])) + [(vs[0], vs[-1])]
    for a, b in pairs:
        r = compare(a, b)
        text = render(r)
        path = os.path.join(OUT, f"{a}-vs-{b}.md")
        io.open(path, "w", encoding="utf-8", newline="\n").write(text)
        print(f"{a} -> {b}: +{len(r['added'])} -{len(r['removed'])} "
              f"dim={len(r['dim'])} stack={len(r['stack'])} slots={len(r['slots'])}  ({path})")


if __name__ == "__main__":
    main(sys.argv)
