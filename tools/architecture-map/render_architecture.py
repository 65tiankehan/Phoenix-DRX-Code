"""Render the source-audited Phoenix-DRX architecture map (2026-12-19).

This is a responsibility map of the current implementation, not a target-state
architecture: version handling and write orchestration are intentionally shown as
cross-cutting facts rather than as abstraction layers that do not exist in code.
"""
from __future__ import annotations

from PIL import Image, ImageDraw

from draw_common import (AMBER, BLUE, CYAN, DIM, GREEN, LINE, MUTED, OUT, PANEL_2, PINK, RED, TEXT,
                         VIOLET, arrow_down, font, header, new_canvas, rr, txt, wrap_lines)

W, H = 2200, 2232
M, INNER_X = 72, 100
USABLE = W - 2 * INNER_X


def section(d: ImageDraw.ImageDraw, y: int, h: int, title: str, subtitle: str, accent: str):
    rr(d, (M, y, W - M, y + h), 24, PANEL_2, LINE, 2)
    rr(d, (M, y + 24, M + 7, y + h - 24), 3, accent)
    txt(d, (INNER_X, y + 23), title, 33, TEXT, True)
    d.text((W - INNER_X, y + 35), subtitle, font=font(21), fill=MUTED, anchor="ra")


def bullets(d: ImageDraw.ImageDraw, x: int, y: int, items: list[str], width: int,
            size: int = 20, line_h: int = 26, color: str = "#c7d3ef"):
    f = font(size)
    cy = y
    for item in items:
        lines = wrap_lines(d, "• " + item, f, width)
        for j, line in enumerate(lines):
            txt(d, (x + (0 if j == 0 else 18), cy), line, size, color)
            cy += line_h
        cy += 2
    return cy


def draw():
    img, d = new_canvas(W, H)
    header(img, d, "PHOENIX-DRX  /  SOURCE-AUDITED ARCHITECTURE  /  0.4.0", "编辑器全架构 · 代码核实版",
           "从原版 4.1.6 整页界面到 SPT 5.0.0BE 原生档案；区分已实现能力、共用原语与尚未交付的目标",
           "2026-12-19  ·  只读审阅")

    # 01 · UI routes
    y1 = 244
    section(d, y1, 240, "01  原版 SvelteKit 页面", "24 个路由  ·  产品载体是完整原版页；页面持有状态，也执行保存、撤回、同步等动作", BLUE)
    pages = [
        ("服务器与总览", ["server-select · home", "account · sync"], "4 路由"),
        ("角色与身体", ["character · health", "skills · scav"], "4 路由"),
        ("进度与经济", ["quests · traders · hideout", "stash · presets"], "5 路由"),
        ("资料与工具", ["encyclopedia · inspect", "index-report · issues", "assistant"], "5 路由"),
        ("系统与维护", ["backup · migrate · settings", "about · tray · update-window"], "6 路由"),
    ]
    gap = 16
    bw = (USABLE - gap * 4) // 5
    top = y1 + 82
    for i, (name, lines, count) in enumerate(pages):
        x = INNER_X + i * (bw + gap)
        rr(d, (x, top, x + bw, top + 126), 17, "#132139", "#294568", 2)
        txt(d, (x + 18, top + 14), name, 25, "#dbeafe", True)
        d.text((x + bw - 16, top + 19), count, font=font(17), fill="#78a7d9", anchor="ra")
        for j, line in enumerate(lines):
            txt(d, (x + 18, top + 54 + j * 24), line, 19, "#a9c3e4")
    for x in (410, 1100, 1790):
        arrow_down(d, x, y1 + 240, y1 + 266, "#3a5578", 3, 11)

    # 02 · Front-end state / models / IPC
    y2 = 512
    section(d, y2, 230, "02  前端状态、模型与 IPC 契约", "抽取了可测模型，但仍存在页面内业务规则；invoke 按命令名进入 Rust，返回结构以 serde 输出为准", VIOLET)
    top = y2 + 82
    cards = [
        (INNER_X, 480, "#162044", "#4b72d6", BLUE, "IPC 契约桥", ["src/lib/ipc.ts", "112 个字面 invoke", "覆盖 112 / 113 条注册命令"]),
        (INNER_X + 496, 760, "#1a1835", "#53478e", VIOLET, "可独立验证的模型", ["serialSave · healthModel · skillsPatch", "settingsModel · assistantPlan · issueText", "stashGrid · stashSlots · stashTransfer"]),
        (INNER_X + 1272, 728, "#122538", "#2d6079", CYAN, "外壳状态与体验", ["theme · motion · sound · toast · cmdk", "recent · icons · nav · announcements", "sync.svelte.ts；页面另管草稿、脏标与过期回包"]),
    ]
    for x, w, fill, outline, accent, title, lines in cards:
        rr(d, (x, top, x + w, top + 118), 17, fill, outline, 2)
        txt(d, (x + 20, top + 12), title, 21, accent, True)
        if lines[0] == "src/lib/ipc.ts":
            txt(d, (x + 20, top + 38), lines[0], 25, TEXT, True)
            for j, line in enumerate(lines[1:]):
                txt(d, (x + 20, top + 72 + j * 21), line, 19, "#c7d3ef")
        else:
            for j, line in enumerate(lines):
                txt(d, (x + 20, top + 44 + j * 22), line, 19 if len(lines) == 3 else 20, "#c7d3ef")
    for x in (420, 1100, 1790):
        arrow_down(d, x, y2 + 230, y2 + 256, "#4a4a7c", 3, 11)

    # 03 · Rust modules
    y3 = 770
    h3 = 476
    section(d, y3, h3, "03  Tauri 2 / Rust 领域模块", "39 个 .rs 模块（含 lib.rs / main.rs）· 注册 113 条命令 · 按职责归组，不是隔离 crate 或可插拔适配层", GREEN)
    top = y3 + 78
    groups = [
        ("核心与存储", "08 模块", BLUE, "#112039", "#25466b", ["lib · main · atomic · backup", "profile · server · db · settings"], "命令入口、写盘原语、档案 IO"),
        ("角色与生命", "05 模块", PINK, "#251a30", "#624269", ["character · clothing · health", "skills · scav"], "角色、服装、体征、技能与特殊槽"),
        ("仓库与物品", "07 模块", AMBER, "#262015", "#68532b", ["stash · boxes · organize", "examine · encyclopedia", "inspect · indexer"], "格位与容器、摆放、图鉴与索引"),
        ("进度与经济", "05 模块", GREEN, "#112921", "#2c6450", ["quests · traders · hideout", "presets · arsenal"], "任务、商人、升级、预设与整备"),
        ("平台与运维", "11 模块", VIOLET, "#1d1b38", "#534785", ["ai · assistant · auth · psync · sync", "announcement · download · icons", "modclean · tray · updater"], "账号、同步、助手、公告与更新"),
        ("诊断与迁移", "03 模块", CYAN, "#122838", "#2d6079", ["checkup · issues · migrate"], "体检、修复器、有限旧迁移器"),
    ]
    gap = 14
    gw = (USABLE - gap * 5) // 6
    for i, (name, count, accent, fill, outline, lines, role) in enumerate(groups):
        x = INNER_X + i * (gw + gap)
        rr(d, (x, top, x + gw, top + 222), 17, fill, outline, 2)
        txt(d, (x + 16, top + 12), name, 24, accent, True)
        d.text((x + gw - 14, top + 17), count, font=font(17), fill=MUTED, anchor="ra")
        d.line((x + 16, top + 49, x + gw - 16, top + 49), fill=outline, width=1)
        for j, line in enumerate(lines):
            txt(d, (x + 16, top + 62 + j * 26), line, 19, "#d3def3")
        d.line((x + 16, top + 172, x + gw - 16, top + 172), fill=outline, width=1)
        txt(d, (x + 16, top + 185), role, 18, MUTED)

    # Cross-cutting fact inside Rust section: no standalone adapter layer exists today.
    cy = top + 236
    rr(d, (INNER_X, cy, W - INNER_X, cy + 136), 16, "#241d15", "#765b32", 2)
    txt(d, (INNER_X + 20, cy + 11), "版本兼容现状：规则内嵌，未形成独立适配层", 25, AMBER, True)
    d.text((W - INNER_X - 20, cy + 16), "通用版本适配器 / 完整双向转换器未交付", font=font(20, True), fill=RED, anchor="ra")
    facts = [
        "读侧回退散在各域：db 字段投影、profile/server 版本显示与特征探测，以及角色、进度、仓库的领域分支。",
        "写侧规则同样分散：migrate.rs 仅处理有限物品/护甲插板；网格字段 stash 有双读而 boxes 只读小写，未收口。",
        "没有统一 Schema Adapter 或版本资格契约；profile/skills 等于原生 5 结构直接编辑，不等于 4.1.6 ↔ 5.0.0 互转。",
    ]
    for j, line in enumerate(facts):
        txt(d, (INNER_X + 20, cy + 49 + j * 26), line, 20, "#f5dab0" if j < 2 else "#ffb5bf")

    arrow_down(d, W // 2, y3 + h3, y3 + h3 + 26, "#4a4a7c", 3, 11)

    # 04 · Shared primitives versus actual orchestration and gaps
    y4 = y3 + h3 + 28
    h4 = 324
    section(d, y4, h4, "04  共用写盘原语 ≠ 统一事务底座", "backup_before_write / write_atomic 是真实共用函数；但校验、重读、锁、回滚仍由各域各自编排", AMBER)
    top = y4 + 78
    gap = 16
    cw = (USABLE - gap * 2) // 3
    cols = [
        ("共用原语", GREEN, "#112921", "#2c6450", [
            "backup_before_write：独立单文件备份入池，默认保留 10 份",
            "atomic::write_atomic：同目录临时文件 → sync_all → rename",
            "失败清理临时文件；不等价于整档事务、父目录 fsync 或全局写锁",
        ]),
        ("实际编排", CYAN, "#122838", "#2d6079", [
            "stash、character、clothing、health、skills、quests、traders、hideout 等各自调用",
            "有的写前校验、写后回读，有的只返回备份路径；多处先改 raw 再保存",
            "前端 serialSave 只约束部分页面流程；Rust 没有跨命令互斥或统一补丁账本",
        ]),
        ("已发现的断裂点", RED, "#2b1920", "#72424e", [
            "migrate：多跳覆盖 last_backup；复验失败仍返回成功；撤回裸替换且缺校验",
            "migrate_undo 不先备份、信任传入路径；profile/server 等存在读改写竞态",
            "普通保存、索引缓存、用户导出、测试夹具各有不同写边界；恢复能力不均一",
        ]),
    ]
    for i, (name, accent, fill, outline, items) in enumerate(cols):
        x = INNER_X + i * (cw + gap)
        rr(d, (x, top, x + cw, top + 190), 17, fill, outline, 2)
        txt(d, (x + 18, top + 12), name, 24, accent, True)
        bullets(d, x + 18, top + 49, items, cw - 36, 19, 25, "#d7e0f3")
    footer = "能力边界：写前备份与原子替换已落地；统一事务、全局并发控制、失败自动回滚和完整撤回不是现状。"
    txt(d, (INNER_X, y4 + h4 - 43), footer, 22, "#ffd2a1", True)

    arrow_down(d, W // 2, y4 + h4, y4 + h4 + 24, "#4a4a7c", 3, 11)

    # 05 · Data, external boundaries, tests
    y5 = y4 + h4 + 26
    top = y5 + 82
    cols_h = 274
    h5 = 82 + cols_h + 22
    section(d, y5, h5, "05  数据面、外部边界与验收资产", "产品不是纯离线单档工具；外部 IO、凭据生命周期、缓存与验收工具都是真实边界", BLUE)
    gap = 16
    cw = (USABLE - gap * 2) // 3
    panels = [
        ("本地数据与 Windows 系统", BLUE, "#112039", "#25466b", [
            "原生档：profiles/*.json；服务器 database（items / locales / config / globals）",
            "应用数据：设置、凭据引用、同步索引、缓存、备份池与迁移记录",
            "系统能力：Windows 凭据库、原生托盘、资源管理器/网页打开、WebView 与桌面窗口",
        ]),
        ("外部网络、供应链与安装器", AMBER, "#262015", "#68532b", [
            "GitHub OAuth / Gist（四项界面设置，不是云存档）、Release 更新清单与加速镜像",
            "公告镜像、物品图标 CDN、可配置 AI 接口（含 Ollama）；部分链路随启动/后台任务触发",
            "更新下载缺 Content-Range/ETag/整包哈希一致性检查，真实性最终依赖安装阶段验签",
            "独立 installer/：安装载荷、快捷方式、注册表与卸载入口，是交付链的另一部分",
        ]),
        ("测试、夹具与验收工具", VIOLET, "#1d1b38", "#534785", [
            "Rust 内联测试约 185 处；Vitest 20 个文件约 2.2k 行；这是源码静态盘点，本次未重跑全套",
            "函数级入口 tools/function-accept/：在真实前端运行时调用导出函数至后端；不替代真实指针验证",
            "专用隔离验收 tools/accept/quiet-accept.mjs：固定 appdata、夹具与证据目录；未跟踪脚本/夹具仍有边界",
            "自动化结果与人工小样本交互证据必须分开记录；不等于 5.0.0BE / 4.1.6 客户端实机验收",
        ]),
    ]
    for i, (name, accent, fill, outline, items) in enumerate(panels):
        x = INNER_X + i * (cw + gap)
        rr(d, (x, top, x + cw, top + cols_h), 17, fill, outline, 2)
        txt(d, (x + 18, top + 12), name, 24, accent, True)
        end = bullets(d, x + 18, top + 49, items, cw - 36, 19, 25, "#d7e0f3")
        if end > top + cols_h - 8:
            print(f"WARN panel {i + 1} overflow: end={end}, limit={top + cols_h - 8}")

    # Final honesty line.
    by = y5 + h5 + 14
    rr(d, (M, by, W - M, by + 94), 22, "#251921", "#6b3d4a", 2)
    badge = "现状红线"
    bwid = int(d.textlength(badge, font=font(23, True))) + 30
    rr(d, (INNER_X, by + 24, INNER_X + bwid, by + 68), 22, "#3a2029", "#9a5261", 2)
    txt(d, (INNER_X + bwid // 2, by + 46), badge, 23, "#ffadbb", True, "mm")
    result = "SPT 5.0.0BE 原生读取、编辑与写回已有主要链路；完整的 4.1.6 → 5.0.0 升级、合规降级与往返尚未实现。"
    txt(d, (INNER_X + bwid + 24, by + 30), result, 27, "#ffc3cd", True)

    OUT.mkdir(parents=True, exist_ok=True)
    dest = OUT / "editor-architecture-2026-12-19.png"
    img.save(dest, optimize=True)
    print(dest)


if __name__ == "__main__":
    draw()
