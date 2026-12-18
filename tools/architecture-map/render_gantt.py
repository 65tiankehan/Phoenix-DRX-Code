"""Render a status-honest, phase-axis Gantt chart for Phoenix-DRX (not a date commitment)."""
from __future__ import annotations

from draw_common import (AMBER, BG_ALT, BLUE, DIM, GREEN, LINE, MUTED, OUT, PANEL, PANEL_2, TEXT, VIOLET,
                         arrow_diag, font, header, new_canvas, pill, rr, txt, wrap_lines)

W, H = 2200, 1820
M = 72
CHART_TOP = 314
CHART_BOTTOM = 1362
ROWS_Y = 412
ROW_H = 104
LABEL_W = 566
CHART_X = M + LABEL_W
COL_W = (W - M - CHART_X) / 9.0
COLS = [
    ("工程基座", "前期"), ("旧迁移 MVP", "12/14"), ("SPT5 采样", "12/16–17"), ("回接原版", "12/18"), ("原生适配", "12/18–19"),
    ("完整升级", "后续 · 规划"), ("合法降级", "后续 · 规划"), ("继续玩回升", "后续 · 规划"), ("跨版实机", "最终门槛"),
]
# title, subtitle, start column, end column (exclusive), status, bar label
ROWS = [
    ("安全写入底座", "写前备份 → 原子替换 → 重读对账 → 回档", 0, 5, "done", "已落地 · 持续复用"),
    ("旧迁移器 MVP", "旧库 → 4.1.6 · 仅物品 / 护甲插板的有限范围", 1, 2, "limited", "有限范围交付"),
    ("SPT5 原生读写", "真实夹具采样、结构契约、按域规则与补丁", 2, 5, "main", "主体可用 · 验收边界保留"),
    ("回接 4.1.6 原版整页", "原版路由 / 组件 / 交互 / 文案回到正常入口", 3, 4, "done", "已恢复原版页面"),
    ("自动化与隔离验收", "门禁 / 函数入口 / 专用数据根 / 真实交互证据", 2, 5, "main", "底座已有 · 真实客户端收口待续"),
    ("完整升级  4.1.6 → 5.0.0", "全领域映射 · 资格判定 · 转换报告 · 回滚", 5, 6, "plan", "规划 · 未实现"),
    ("合法降级  5.0.0 → 4.1.6", "低版合法视图 · 高版独有数据保管 · 不静默丢失", 6, 7, "plan", "规划 · 未实现"),
    ("旧版继续玩 → 回升合并", "两侧修改比对 · 冲突处理 · 再回到 5.0", 7, 8, "plan", "规划 · 未实现"),
    ("跨版本实机与往返验收", "5.0.0BE / 4.1.6 真客户端加载、保存、重启、再操作", 8, 9, "plan", "最终验收门槛"),
]
STYLES = {
    "done": ("#155c47", "#5be0a0", "#e7fff5"),
    "main": ("#194779", "#59aaff", "#edf6ff"),
    "limited": ("#66461b", "#ffc56b", "#fff2d5"),
    "plan": ("#231c44", "#9f91ff", "#e3dcff"),
}


def col_x(n: float) -> int:
    return int(round(CHART_X + n * COL_W))


def draw():
    img, d = new_canvas(W, H)
    header(img, d, "PHOENIX-DRX  /  ROADMAP GANTT  /  STATUS VIEW", "编辑器推进甘特图",
           "从「直接编辑 SPT 5 的原版整页编辑器」到「可验证的存档升降往返」", "阶段轴  ·  不按虚构日期排期")

    # Legend: color is status, never a manufactured percentage.
    txt(d, (M, 254), "状态图例", 22, MUTED, True)
    x = 180
    for label, key in [("已完成 / 已交付范围", "done"), ("主体可用 · 保留边界", "main"),
                       ("有限范围 MVP", "limited"), ("规划中 · 未实现", "plan")]:
        fill, outline, fg = STYLES[key]
        w = pill(d, x, 249, label, fg, 20, 16, 8, fill, outline, True)
        x += w + 16

    # Chart body and phase header.
    rr(d, (M, CHART_TOP, W - M, CHART_BOTTOM), 24, "#0c1626", LINE, 2)
    # Shade the future area so planned work cannot be mistaken for shipped work.
    start_future = col_x(5)
    rr(d, (start_future, CHART_TOP + 2, W - M - 2, CHART_BOTTOM - 2), 20, "#100f24")
    d.rectangle((start_future, CHART_TOP + 26, start_future + 2, CHART_BOTTOM - 26), fill="#15152d")
    d.line((M + 2, 408, W - M - 2, 408), fill=LINE, width=2)
    d.line((CHART_X, CHART_TOP + 20, CHART_X, CHART_BOTTOM - 20), fill=LINE, width=2)
    for i, (title, when) in enumerate(COLS):
        cx = col_x(i + 0.5)
        accent = VIOLET if i >= 5 else (BLUE if i == 4 else TEXT)
        txt(d, (cx, 347), title, 23, accent, True, "mm")
        txt(d, (cx, 384), when, 18, "#8b95d6" if i >= 5 else DIM, False, "mm")
        if i > 0:
            xx = col_x(i)
            for yy in range(ROWS_Y - 2, CHART_BOTTOM - 14, 18):
                d.line((xx, yy, xx, min(yy + 7, CHART_BOTTOM - 14)), fill="#1b2b40" if i < 5 else "#22213e", width=1)

    # Alternating row bands and left-hand task labels.
    for i, (title, sub, start, end, style, label) in enumerate(ROWS):
        ry = ROWS_Y + i * ROW_H
        if i % 2 == 0:
            rr(d, (M + 8, ry + 5, W - M - 8, ry + ROW_H - 5), 15, "#0f1c2f")
        txt(d, (M + 24, ry + 17), title, 26, TEXT, True)
        txt(d, (M + 24, ry + 58), sub, 19, MUTED)

    # Bars use equal-width logical phases; lengths are ordering, not estimated effort.
    centers = {}
    for i, (title, sub, start, end, style, label) in enumerate(ROWS):
        ry = ROWS_Y + i * ROW_H
        fill, outline, fg = STYLES[style]
        x1, x2 = col_x(start) + 10, col_x(end) - 10
        y1, y2 = ry + 29, ry + 75
        rr(d, (x1, y1, x2, y2), 15, fill, outline, 2)
        f = font(21, True)
        tw = d.textlength(label, font=f)
        if tw <= (x2 - x1) - 22:
            txt(d, ((x1 + x2) / 2, ry + 51), label, 21, fg, True, "mm")
        else:
            txt(d, ((x1 + x2) / 2, ry + 51), label, 19, fg, True, "mm")
        centers[i] = ((x1 + x2) / 2, y2)

    # Real dependency direction for the not-yet-built round trip: upgrade → downgrade → merge → acceptance.
    for a, b in [(5, 6), (6, 7), (7, 8)]:
        x1, y1 = centers[a]
        x2, _ = centers[b]
        top_b = ROWS_Y + b * ROW_H + 29
        arrow_diag(d, (int(x1), int(y1) + 2), (int(x2), top_b - 3), "#9789ff", 3, 11)

    # Current-position marker at the boundary between shipped native editing and future migration.
    marker = col_x(5)
    pill(d, marker, 290, "当前位置", "#221b3f", 18, 12, 5, VIOLET, "#d5cdff", True, True)

    # Reading panels beneath the chart: what exists, what it does not mean, what remains.
    cards = [
        (GREEN, "#0e2524", "#24534b", "已经形成的能力主体", [
            "• SPT 5 原生存档直接读写；4.1.6 原版整页回到正常入口。",
            "• 共用写盘底座：写前备份、原子替换、重读对账与回档。",
            "• 自动化门禁、函数级验收、隔离专用验收环境已形成体系。",
        ]),
        (AMBER, "#261f17", "#6a542d", "不能混为一谈的边界", [
            "• 旧迁移器 MVP 只交付过物品 / 护甲插板的有限范围，\n不等于完整升到 5.0.0。",
            "• 界面回到原版不等于存档降级：原生编辑保留 5 的结构，\n不会自动转换成 4.1.6。",
            "• 真客户端的最终验收、个别超时与边界项保留记录，\n不写成全部签收。",
        ]),
        (VIOLET, "#181630", "#4d4387", "若要做完整往返，后续建议顺序", [
            "• 完整升级：先收束版本识别与适配器契约，\n再做全领域映射、转换报告与回滚。",
            "• 合法降级：低版合法视图 + 高版独有数据保管，\n不静默丢失。",
            "• 继续游玩后回升：差异比对、冲突处理，\n最后做真实客户端往返验收。",
        ]),
    ]
    gap, top = 24, 1398
    cw = (W - 2 * M - 2 * gap) // 3
    for i, (accent, fill, outline, title, bullets) in enumerate(cards):
        x = M + i * (cw + gap)
        rr(d, (x, top, x + cw, top + 318), 22, fill, outline, 2)
        rr(d, (x + 24, top + 24, x + 31, top + 55), 3, accent)
        txt(d, (x + 44, top + 19), title, 28, accent, True)
        yy = top + 76
        for bullet in bullets:
            lines = wrap_lines(d, bullet, font(22), cw - 78)
            for j, line in enumerate(lines):
                txt(d, (x + 26 + (0 if j == 0 else 17), yy), line, 22, "#d4ddf0")
                yy += 31
            yy += 11

    d.line((M, 1756, W - M, 1756), fill=LINE, width=1)
    txt(d, (M, 1774), "依据：2026-12-19 仓库与文档（AGENTS.md、交接必读、迁移器-MVP、全版本存档迁移路线、原版整页适配方案）", 19, DIM)
    d.text((W - M, 1774), "说明：未来阶段为建议先后顺序，不是工期或交付日期承诺；状态不折算成百分比。", font=font(19), fill=DIM, anchor="ra")

    OUT.mkdir(parents=True, exist_ok=True)
    out = OUT / "editor-roadmap-gantt-2026-12-19.png"
    img.save(out, optimize=True)
    print(out)


if __name__ == "__main__":
    draw()
