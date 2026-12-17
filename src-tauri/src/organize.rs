//! 仓库一键整理 · P1「排」 + P2「归」 + P3「造」
//!
//! 口径（2026-12-02 与用户拍板）：
//! - **只动顶层物品的 `location`**（x / y / r）与「归箱/造箱」这两类显式勾选的动作；
//!   容器里已有的内容默认不动（`repack` 才重排箱内）。
//! - 排不改「占用格数」（那是物品面积之和，天生不变）。真正会变的是 **用到多少行**
//!   和 **最大连续空矩形** —— 这两个数才是「整理有没有用」的证据，报告里都给。
//! - 先算后写：`dry_run = true` 只返回报告，不写盘、不备份；`false` 才落盘（写前自动备份）。
//! - `keep_rows` 保护玩家自己摆的那几行：起始行号小于它的物品原样不动，并作为障碍参与排布。
//! - 排不下的物品留在原位并计入 `overflow`，绝不静默丢弃（章程 §二 诚实原则）。
//! - 顺序固定：合并堆叠 → 补建箱子 → 归箱 → 排剩余。每步都能单独关掉。
//! - 归箱与造箱只认真实 `items.json` 里的模板（见 `boxes.rs`），缺模板宁可不做也不臆造。

use crate::backup::backup_before_write;
use crate::boxes::{self, TplMeta};
use crate::character::database_dir;
use crate::profile::{is_safe_id, profiles_dir};
use crate::stash::{stash_grid_size, ItemsDb};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use tauri::AppHandle;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OrganizeOpts {
    /// category / size / keep / name
    pub strategy: String,
    /// tl / bl / tr / br
    pub corner: String,
    pub pad_top: i64,
    pub pad_bottom: i64,
    /// 前 N 行保持原样
    pub keep_rows: i64,
    /// 归箱：把散装物品按过滤器收进（已存在或刚补建的）选定箱型
    pub collect: bool,
    /// 参与归箱 / 补建的箱型 key（见 `boxes::BOX_TYPES`）
    pub boxes: Vec<String>,
    /// 缺箱时补建
    pub create_boxes: bool,
    /// 合并同类堆叠
    pub merge_stacks: bool,
    /// 已装箱的东西也重排（默认关：只填空位，不动玩家摆好的箱内布局）
    pub repack: bool,
    /// 整理范围：安全箱内部（`Inventory.equipment` 里 `slotId = SecuredContainer` 的那件）
    pub scope_secure: bool,
    /// 整理范围：口袋（只把 1×1 的东西塞进空口袋，不动已有的）
    pub scope_pockets: bool,
    /// 整理范围：胸挂（只填空位，玩家摆好的格子一格不动）
    pub scope_rig: bool,
    /// 收掉多余行：把附加行数（Bonuses 里 `StashRows`）压到实际用得上的行数。
    /// 只减不加、奇数按游戏口径进位偶数、模板本身的 68 行不动。
    pub shrink_rows: bool,
}

impl Default for OrganizeOpts {
    fn default() -> Self {
        Self {
            strategy: "category".to_string(),
            corner: "tl".to_string(),
            pad_top: 0,
            pad_bottom: 0,
            keep_rows: 0,
            collect: false,
            boxes: Vec::new(),
            create_boxes: false,
            merge_stacks: false,
            repack: false,
            scope_secure: false,
            scope_pockets: false,
            scope_rig: false,
            shrink_rows: false,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OrganizeMove {
    pub id: String,
    pub tpl: String,
    pub name: String,
    pub x: i64,
    pub y: i64,
    pub rot: bool,
    pub from_x: i64,
    pub from_y: i64,
    pub from_rot: bool,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OrganizeReport {
    /// 位置会变的件数
    pub moved: i64,
    /// 参与整理的件数（顶层、且不在保护行里）
    pub items: i64,
    /// 顶层物品占用格数（整理前后相同，列出来只为对账）
    pub occupied: i64,
    pub free_cells: i64,
    /// 用到多少行（最大 y+h），整理前 / 后
    pub rows_before: i64,
    pub rows_after: i64,
    /// 最大连续空矩形面积，整理前 / 后
    pub largest_free_before: i64,
    pub largest_free_after: i64,
    /// 排不下、留在原位的件数
    pub overflow: i64,
    /// 归箱件数（进箱后不再算顶层物品）
    pub collected: i64,
    /// 补建的箱子件数
    pub created: i64,
    /// 合并掉的堆叠件数
    pub merged: i64,
    /// 被收进箱子的物品 id（前端必须在格子上标出来，否则玩家看不到「哪些会被收走」）
    pub collected_ids: Vec<String>,
    /// 安全箱内重排的件数（范围勾了安全箱才有值；不影响仓库那套报告）
    pub secure_moved: i64,
    /// 塞进空口袋的件数（只 1×1，不动已有的）
    pub pocket_filled: i64,
    /// 塞进胸挂空位的件数（只填空位，不重排）
    pub rig_filled: i64,
    /// 从箱子里请回仓库的枪件数（枪的占地随配件变，留在箱子里会被游戏丢进整理档位）
    pub evicted: i64,
    /// 收掉的附加行数（0 表示没动；只在勾了「收掉多余行」且确实有空行时才非 0）
    pub rows_freed: i64,
    /// 写盘前自动备份的绝对路径；前端「撤回这次整理」直接拿它回档
    pub backup: Option<String>,
    pub warnings: Vec<String>,
    pub plan: Vec<OrganizeMove>,
}

struct Cell {
    id: String,
    tpl: String,
    name: String,
    w: i64,
    h: i64,
    rot: bool,
    x: i64,
    y: i64,
    cat: (usize, usize),
}

impl Cell {
    fn size(&self, rotated: bool) -> (i64, i64) {
        if rotated {
            (self.h, self.w)
        } else {
            (self.w, self.h)
        }
    }
}

/// 排序口径（仓库与安全箱共用，避免两处各写一套导致同一次整理出现两种顺序）
fn compare_cells(a: &Cell, b: &Cell, strategy: &str) -> std::cmp::Ordering {
    match strategy {
        "keep" => (a.y, a.x).cmp(&(b.y, b.x)),
        "size" => (a.w * a.h)
            .cmp(&(b.w * b.h))
            .reverse()
            .then(a.w.max(a.h).cmp(&b.w.max(b.h)).reverse())
            .then(a.name.cmp(&b.name)),
        "name" => a.name.cmp(&b.name),
        // 默认品类分组：先按图鉴品类序，再大件优先，再名称
        _ => a
            .cat
            .cmp(&b.cat)
            .then((a.w * a.h).cmp(&(b.w * b.h)).reverse())
            .then(a.name.cmp(&b.name)),
    }
}

/// 整理主入口：读档 → 排 → 可选落盘（写前备份）
pub fn organize(
    app: &AppHandle,
    id: &str,
    opts: &OrganizeOpts,
    dry_run: bool,
) -> Result<OrganizeReport, String> {
    if !is_safe_id(id) {
        return Err(format!("Invalid profile id: {}", id));
    }
    let dir = profiles_dir(app).ok_or_else(|| "未选择 SPT 服务器".to_string())?;
    let path = Path::new(&dir).join(format!("{}.json", id));
    let txt = fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let mut raw: Value = serde_json::from_str(&txt).map_err(|e| e.to_string())?;

    let stash_id = raw
        .pointer("/characters/pmc/Inventory/stash")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if stash_id.is_empty() {
        return Err("档案里没有仓库".into());
    }
    let stash_tpl = raw
        .pointer("/characters/pmc/Inventory/items")
        .and_then(|v| v.as_array())
        .and_then(|arr| {
            arr.iter()
                .find(|it| it.get("_id").and_then(|v| v.as_str()) == Some(stash_id.as_str()))
        })
        .and_then(|it| it.get("_tpl"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    let db_dir = database_dir(app).ok_or("未选择 SPT 服务器")?;
    let lang = crate::server::data_language(app, Some(&raw));
    let names = crate::stash::locales_table(app, &lang);
    let db = ItemsDb::load(app, names.as_ref());
    // stash_grid_size 返回 (rows, cols) = (cellsV, cellsH)：真实仓库是 10 宽 × 68 高，
    // 顺序写反会让「用到行数」算成 6 行、最大空区算成 272 格（2026-12-02 真机撞到，已修）
    let (base_rows, cols) = stash_grid_size(&db_dir, &stash_tpl)?;
    if cols <= 0 || base_rows <= 0 {
        return Err("仓库模板没有网格尺寸，无法整理".into());
    }
    // 附加行数（Bonuses 里 type="StashRows"）是叠在模板基础上的：真实仓库 68 行 + 附加。
    // 排布必须按「模板 + 附加」的总行数算，不然买过行的玩家会觉得下半截用不了。
    let bonus_before = raw
        .pointer("/characters/pmc")
        .map(|pmc| crate::stash::stash_rows_bonus(pmc))
        .unwrap_or(0);
    let rows = base_rows + bonus_before;

    let cats = category_orders(&db_dir);

    // 模板元数据（归箱判定 / 堆叠上限 / 容器内格尺寸）
    let meta = boxes::load_meta(&db_dir);

    // P3-a 合并同类堆叠（先合并，后面归箱才能一次塞满一堆）
    let mut merged = 0i64;
    if opts.merge_stacks {
        merged = boxes::merge_loose_stacks(&mut raw, &stash_id, &meta);
    }

    // P3-b 缺箱补建：只补「选中的箱型」里仓库一个都没有、而且**确实有东西装得进去**的那种。
    // 只按「选中」补会造出一只空箱子白占格子（2026-12-02 真机撞到：手榴弹箱里 0 件）
    let mut created = 0i64;
    if opts.create_boxes && !opts.boxes.is_empty() {
        let keys: Vec<String> = opts
            .boxes
            .iter()
            .filter(|k| {
                boxes::box_tpl(k)
                    .map(|t| has_candidate(&raw, &stash_id, &meta, t))
                    .unwrap_or(false)
            })
            .cloned()
            .collect();
        let seq_start = raw
            .pointer("/characters/pmc/Inventory/items")
            .and_then(|v| v.as_array())
            .map(|a| a.len() as u32 + 1000)
            .unwrap_or(1000);
        created = boxes::create_missing_boxes(&mut raw, &stash_id, &db, &keys, seq_start);
    }

    // 顶层物品（parentId == stash），位置取 location.x/y/r
    // （补建之后再读，新箱子才进得了排布；否则它会跟别的物品叠在 (0,0)）
    let (mut cells, names_missing) = read_cells(&raw, &stash_id, &db, &cats);

    // 当前占用图（全部顶层物品），用于 before 指标
    let mut before = vec![false; (cols * rows) as usize];
    for c in &cells {
        let (w, h) = c.size(c.rot);
        mark(&mut before, cols, rows, c.x, c.y, w, h, true);
    }
    let occupied: i64 = cells
        .iter()
        .map(|c| {
            let (w, h) = c.size(c.rot);
            w * h
        })
        .sum();
    let rows_before = cells
        .iter()
        .map(|c| {
            let (_, h) = c.size(c.rot);
            c.y + h
        })
        .max()
        .unwrap_or(0);
    // 「整理前」的三个指标要先拍下来：归箱之后这些顶层物品就不在仓库格子里了
    let largest_free_before = largest_free_rect(&before, cols, rows);

    // P2 归箱：把散装物品按过滤器塞进选中的箱型（已存在或上一步刚补建的）
    let mut collected = 0i64;
    let mut collected_ids: Vec<String> = Vec::new();
    if opts.collect && !opts.boxes.is_empty() {
        let (n, ids) =
            collect_into_boxes(&mut raw, &mut cells, &meta, &db, &opts.boxes, opts.repack)?;
        collected = n;
        collected_ids = ids;
        // 归箱改的是「谁是谁的子件」，仓库格子占用要按新的顶层重算
        before = vec![false; (cols * rows) as usize];
        for c in &cells {
            let (w, h) = c.size(c.rot);
            mark(&mut before, cols, rows, c.x, c.y, w, h, true);
        }
        // 顶层变少了，后面排布只针对剩下的
    }

    // 保护行：起始行 < keep_rows 的物品原样不动，并占位
    let keep_rows = opts.keep_rows.clamp(0, rows);
    let pad_top = opts.pad_top.clamp(0, rows);
    let pad_bottom = opts.pad_bottom.clamp(0, rows - pad_top);

    let mut grid = before.clone();
    let mut movable: Vec<usize> = Vec::new();
    for (i, c) in cells.iter().enumerate() {
        if c.y < keep_rows {
            continue; // 保护行里的：原位保留
        }
        // 会被重排的物品：先把自己从占用图里清掉
        let (w, h) = c.size(c.rot);
        mark(&mut grid, cols, rows, c.x, c.y, w, h, false);
        movable.push(i);
    }

    // 排序
    movable.sort_by(|&a, &b| compare_cells(&cells[a], &cells[b], &opts.strategy));

    // 落位：按角起步，逐行逐列试；不行再试旋转
    let top = pad_top;
    let bottom = rows - pad_bottom;
    let row_iter: Vec<i64> = if opts.corner.starts_with('b') {
        (top..bottom).rev().collect()
    } else {
        (top..bottom).collect()
    };
    let right = opts.corner.ends_with('r');

    let mut report = OrganizeReport {
        items: movable.len() as i64,
        occupied,
        free_cells: cols * rows - occupied,
        rows_before,
        largest_free_before,
        collected,
        created,
        merged,
        collected_ids,
        ..Default::default()
    };
    // 归箱之后顶层占用的格数变了，空余格按剩下的顶层重算
    if collected > 0 {
        let rest: i64 = cells
            .iter()
            .map(|c| {
                let (w, h) = c.size(c.rot);
                w * h
            })
            .sum();
        report.free_cells = cols * rows - rest;
    }
    if names_missing > 0 {
        report.warnings.push(format!(
            "{} 件物品不在物品库里（多为 mod 物品），尺寸未知，没参与整理",
            names_missing
        ));
    }

    let mut placed_any = false;
    for &i in &movable {
        let c = &cells[i];
        let mut done = false;
        for &y in &row_iter {
            if done {
                break;
            }
            for k in 0..cols {
                let x = if right { cols - 1 - k } else { k };
                for rot in [c.rot, !c.rot] {
                    let (w, h) = c.size(rot);
                    if fits(&grid, cols, rows, x, y, w, h) {
                        mark(&mut grid, cols, rows, x, y, w, h, true);
                        if x != c.x || y != c.y || rot != c.rot {
                            report.moved += 1;
                            report.plan.push(OrganizeMove {
                                id: c.id.clone(),
                                tpl: c.tpl.clone(),
                                name: c.name.clone(),
                                x,
                                y,
                                rot,
                                from_x: c.x,
                                from_y: c.y,
                                from_rot: c.rot,
                            });
                            remember(&mut raw, &c.id, x, y, rot)?;
                        }
                        placed_any = true;
                        done = true;
                        break;
                    }
                }
                if done {
                    break;
                }
            }
        }
        if !done {
            // 排不下：留原位并把原格重新占住（不能让它凭空消失）
            let (w, h) = c.size(c.rot);
            mark(&mut grid, cols, rows, c.x, c.y, w, h, true);
            report.overflow += 1;
        }
    }

    // 反向整理：箱子里还躺着的枪，请回仓库。
    // 枪的实际占地随配件变化（一根长消音器就能把 2×5 撑大），按模板 Width/Height
    // 算出来的格子进游戏会被判越界，整件被丢进「整理档位」——2026-12-03 的真实事故。
    // 这里只做「请出来」：仓库有空位就搬回顶层，没空位就留在原箱并计入告警，绝不删。
    let (evicted, evict_left) = evict_weapons(
        &mut raw, &stash_id, &meta, &db, &mut grid, cols, rows, &row_iter, right,
    )?;
    report.evicted = evicted;
    if evict_left > 0 {
        report.warnings.push(format!(
            "还有 {} 把枪在箱子里、仓库暂时没地方放，先留着；腾出空位再整理一次就会搬出来",
            evict_left
        ));
    }

    report.rows_after = cells
        .iter()
        .map(|c| {
            let (_, h) = c.size(c.rot);
            c.y + h
        })
        .max()
        .unwrap_or(0);
    // rows_after 用整理后的真实位置重算（plan 里的新坐标已写进 raw，这里读回来最准）
    if placed_any {
        report.rows_after = rows_used(&raw, &cells, &stash_id);
    }
    // 刚请出来的枪也占着仓库格子，行数要从 raw 重算一次才准
    if evicted > 0 {
        report.rows_after = stash_rows_used(&raw, &stash_id, &db);
    }
    // after 占用图：直接从 raw 读仓库顶层（含保护行、含排不下的、含刚请出来的枪）
    let mut after = vec![false; (cols * rows) as usize];
    if let Some(items) = raw
        .pointer("/characters/pmc/Inventory/items")
        .and_then(|v| v.as_array())
    {
        for it in items {
            if it.get("parentId").and_then(|v| v.as_str()) != Some(stash_id.as_str()) {
                continue;
            }
            let Some(id) = it.get("_id").and_then(|v| v.as_str()) else {
                continue;
            };
            let Some(tpl) = it.get("_tpl").and_then(|v| v.as_str()) else {
                continue;
            };
            let (pw, ph) = db.entries.get(tpl).map(|p| p.size()).unwrap_or((1, 1));
            let Some((x, y, rot)) = child_loc(&raw, id) else {
                continue;
            };
            let (w, h) = if rot { (ph, pw) } else { (pw, ph) };
            mark(&mut after, cols, rows, x, y, w, h, true);
        }
    }
    report.largest_free_after = largest_free_rect(&after, cols, rows);

    if report.overflow > 0 {
        report.warnings.push(format!(
            "有 {} 件排不下，留在原位；可以关掉「前几行保持原样」或减少留空再试",
            report.overflow
        ));
    }

    // 范围：安全箱内部。单网格容器，语义等同「换个 parent 跑同一套排布器」，
    // 所以直接复用 Cell / 排序 / fits / mark / remember，不另立一套规则。
    if opts.scope_secure {
        if let Some((cid, ctpl)) = secure_container(&raw) {
            let (sm, so) = tidy_one(&mut raw, &cid, &ctpl, &meta, &db, &cats, opts)?;
            report.secure_moved = sm;
            report.overflow += so;
            if so > 0 {
                report
                    .warnings
                    .push(format!("安全箱里有 {} 件排不下，留在原位", so));
            }
        }
    }

    // 范围：口袋 / 胸挂。两条都只「填空位」，玩家已经摆好的东西一格不动
    // （胸挂重排会打乱肌肉记忆，这条是最保守口径）。
    if opts.scope_pockets || opts.scope_rig {
        let (rf, pf) = fill_rig_and_pockets(
            &mut raw,
            &stash_id,
            &db,
            &meta,
            opts.scope_rig,
            opts.scope_pockets,
        );
        report.rig_filled = rf;
        report.pocket_filled = pf;
        // 口袋 / 胸挂是从仓库里「拿走」东西，仓库占用要按新状态重算，
        // 否则报告里的行数与最大空区还是填之前的（玩家会以为没用）。
        if rf > 0 || pf > 0 {
            let (rest, _) = read_cells(&raw, &stash_id, &db, &cats);
            let mut after = vec![false; (cols * rows) as usize];
            for c in &rest {
                mark(&mut after, cols, rows, c.x, c.y, c.w, c.h, c.rot);
            }
            report.rows_after = {
                let mut max_row = 0i64;
                for c in &rest {
                    let (_, y, rot) = read_back(&raw, &c.id).unwrap_or((c.x, c.y, c.rot));
                    let hh = if rot { c.w } else { c.h };
                    if y + hh > max_row {
                        max_row = y + hh;
                    }
                }
                max_row
            };
            report.largest_free_after = largest_free_rect(&after, cols, rows);
            report.free_cells = after.iter().filter(|v| !**v).count() as i64;
        }
    }

    // 「收掉多余行」：只减不加。把附加行数压到「实际用到行数 - 模板行数」，
    // 用不到的行它才会收；奇数按游戏口径进位成偶数，从不动模板本身的 68 行。
    if opts.shrink_rows && bonus_before > 0 {
        let need = report.rows_after;
        let mut bonus_after = if need > base_rows {
            need - base_rows
        } else {
            0
        };
        if bonus_after % 2 > 0 {
            bonus_after += 1;
        }
        if bonus_after < bonus_before {
            report.rows_freed = bonus_before - bonus_after;
            if !dry_run {
                crate::stash::set_stash_rows_bonus(&mut raw, bonus_after)?;
            }
        }
    }

    // 只要有任何一种改动（重排 / 归箱 / 补建 / 合并 / 安全箱 / 口袋 / 胸挂）就要落盘。
    // 只写 `moved > 0` 会让「只勾归箱、刚好没有别的要挪」变成假开关（2026-12-02 自查抓到）
    if !dry_run
        && (report.moved > 0
            || report.collected > 0
            || report.created > 0
            || report.merged > 0
            || report.secure_moved > 0
            || report.rig_filled > 0
            || report.pocket_filled > 0
            || report.rows_freed > 0)
    {
        let backup_path = backup_before_write(app, &path)?;
        let out = serde_json::to_string(&raw).map_err(|e| e.to_string())?;
        crate::atomic::write_atomic(&path, out).map_err(|e| e.to_string())?;
        // 交给前端做「撤回这次整理」：路径里最后一段（去 .json）就是 backup_restore 要的 id
        report.backup = backup_path.map(|p| p.to_string_lossy().to_string());
    }
    Ok(report)
}

/// P2 归箱：把散装顶层物品按容器过滤器塞进选中的箱型。
/// - 只填「选中的箱型」（已存在的 + 上一步补建的），其它容器一概不碰。
/// - 箱子自己不会被塞进箱子（避免套娃后算不清面积）。
/// - `repack = false` 时箱内已有内容保持原位、只填空位；`true` 时先把这些箱子清空重排。
/// 返回进箱件数。调用方负责重算顶层占用（本函数会把进箱的从 `cells` 里摘掉）。
fn collect_into_boxes(
    raw: &mut Value,
    cells: &mut Vec<Cell>,
    meta: &TplMeta,
    db: &ItemsDb,
    box_keys: &[String],
    repack: bool,
) -> Result<(i64, Vec<String>), String> {
    let wanted: Vec<String> = box_keys
        .iter()
        .filter_map(|k| boxes::box_tpl(k))
        .map(|s| s.to_string())
        .collect();
    if wanted.is_empty() {
        return Ok((0, Vec::new()));
    }
    // 选中的容器（顶层、且模板有网格）
    let containers: Vec<(String, String, i64, i64)> = cells
        .iter()
        .filter(|c| wanted.iter().any(|w| w == &c.tpl))
        .filter_map(|c| {
            meta.grid_of(&c.tpl)
                .map(|(w, h)| (c.id.clone(), c.tpl.clone(), w, h))
        })
        .collect();
    if containers.is_empty() {
        return Ok((0, Vec::new()));
    }
    let cids: Vec<&str> = containers.iter().map(|(id, ..)| id.as_str()).collect();

    // 现有子件（parentId == 容器 id）
    let mut children_of: HashMap<String, Vec<(String, String)>> = HashMap::new();
    {
        let arr = raw
            .pointer("/characters/pmc/Inventory/items")
            .and_then(|v| v.as_array())
            .ok_or("Inventory.items 缺失")?;
        for it in arr {
            let Some(pid) = it.get("parentId").and_then(|v| v.as_str()) else {
                continue;
            };
            if !cids.contains(&pid) {
                continue;
            }
            let (Some(idv), Some(tpl)) = (
                it.get("_id").and_then(|v| v.as_str()),
                it.get("_tpl").and_then(|v| v.as_str()),
            ) else {
                continue;
            };
            children_of
                .entry(pid.to_string())
                .or_default()
                .push((idv.to_string(), tpl.to_string()));
        }
    }

    // 每箱一张占用图；repack 时先清空
    let mut grids: Vec<Vec<bool>> = Vec::new();
    let mut dims: Vec<(i64, i64)> = Vec::new();
    for (cid, _, cw, ch) in &containers {
        let mut g = vec![false; (cw * ch) as usize];
        if !repack {
            if let Some(kids) = children_of.get(cid) {
                for (kid, ktpl) in kids {
                    let Some(props) = db.entries.get(ktpl) else {
                        continue;
                    };
                    let (w, h) = props.size();
                    let (x, y, rot) = child_loc(raw, kid).unwrap_or((0, 0, false));
                    let (w, h) = if rot { (h, w) } else { (w, h) };
                    mark(&mut g, *cw, *ch, x, y, w, h, true);
                }
            }
        }
        grids.push(g);
        dims.push((*cw, *ch));
    }

    // 候选：散装顶层物品；repack 时把选中箱子里的子件也算进来（它们会被重新摆）
    let mut cands: Vec<(String, String, i64, i64)> = Vec::new();
    for c in cells.iter() {
        if wanted.iter().any(|w| w == &c.tpl) {
            continue; // 箱子不进箱子
        }
        let (w, h) = c.size(c.rot);
        cands.push((c.id.clone(), c.tpl.clone(), w, h));
    }
    if repack {
        for (cid, _, _, _) in &containers {
            if let Some(kids) = children_of.get(cid) {
                for (kid, ktpl) in kids {
                    let Some(props) = db.entries.get(ktpl) else {
                        continue;
                    };
                    let (w, h) = props.size();
                    cands.push((kid.clone(), ktpl.clone(), w, h));
                }
            }
        }
    }
    // 大件优先：小件后来填缝
    cands.sort_by(|a, b| (b.2 * b.3).cmp(&(a.2 * a.3)).then(a.1.cmp(&b.1)));

    // 每箱一次最多塞这么多件（2026-12-03 事故：一箱被判死时整箱内容都被倒进整理台，
    // 分次塞能保住大部分）。40 是「7×7 / 8×8 装得下、又不至于一口气塞满整箱」的折中。
    const MAX_PER_BOX: usize = 40;
    let mut per_box: Vec<usize> = vec![0; containers.len()];

    let mut moved = 0i64;
    let mut taken: Vec<String> = Vec::new();
    for (iid, tpl, iw, ih) in cands {
        let mut placed = false;
        for (bi, (cid, ctpl, _, _)) in containers.iter().enumerate() {
            if !meta.allows(ctpl, &tpl) {
                continue;
            }
            if per_box[bi] >= MAX_PER_BOX {
                continue;
            }
            let (cw, ch) = dims[bi];
            let g = &mut grids[bi];
            'scan: for y in 0..ch {
                for x in 0..cw {
                    for (w, h, rot) in [(iw, ih, false), (ih, iw, true)] {
                        if fits(g, cw, ch, x, y, w, h) {
                            mark(g, cw, ch, x, y, w, h, true);
                            let _ = reparent(raw, &iid, cid, x, y, rot)?;
                            moved += 1;
                            taken.push(iid.clone());
                            per_box[bi] += 1;
                            placed = true;
                            break 'scan;
                        }
                    }
                }
            }
            if placed {
                break;
            }
        }
    }
    if !taken.is_empty() {
        cells.retain(|c| !taken.iter().any(|t| t == &c.id));
    }
    Ok((moved, taken))
}

/// 找安全箱（`(容器 id, 容器模板)`）。
///
/// 真档实测：`Inventory.equipment` 只是**装备根件的 id 字符串**，
/// 安全箱是它的直接子件、用 `slotId = SecuredContainer` 认。
/// 2026-12-04 曾按「数组」去读，结果永远返回 None，安全箱范围成了假开关。
fn secure_container(raw: &Value) -> Option<(String, String)> {
    let items = raw
        .pointer("/characters/pmc/Inventory/items")
        .and_then(|v| v.as_array())?;
    let root_id = raw
        .pointer("/characters/pmc/Inventory/equipment")
        .and_then(|v| v.as_str())?;
    let box_it = items.iter().find(|it| {
        it.get("parentId").and_then(|v| v.as_str()) == Some(root_id)
            && it.get("slotId").and_then(|s| s.as_str()) == Some("SecuredContainer")
    })?;
    Some((
        box_it.get("_id").and_then(|v| v.as_str())?.to_string(),
        box_it.get("_tpl").and_then(|v| v.as_str())?.to_string(),
    ))
}

/// 整理安全箱内部（`Inventory.equipment` 里 `slotId = SecuredContainer` 的那件）。
///
/// 安全箱是**单网格**容器，语义与箱子一致，所以不另立规则：读子件 → 排序 → 按角落位，
/// 只是坐标系换成它自己的 `cellsH × cellsV`。返回（移动件数，排不下件数）。
fn tidy_one(
    raw: &mut Value,
    cid: &str,
    ctpl: &str,
    meta: &TplMeta,
    db: &ItemsDb,
    cats: &HashMap<String, (usize, usize)>,
    opts: &OrganizeOpts,
) -> Result<(i64, i64), String> {
    // 没有网格（模板缺失或不是常规容器）就不碰
    let Some((cols, rows)) = meta.grid_of(ctpl) else {
        return Ok((0, 0));
    };

    let (cells, _missing) = read_cells(raw, cid, db, cats);
    if cells.is_empty() {
        return Ok((0, 0));
    }

    let mut grid = vec![false; (cols * rows) as usize];
    for c in &cells {
        let (w, h) = c.size(c.rot);
        mark(&mut grid, cols, rows, c.x, c.y, w, h, true);
    }

    let keep_rows = opts.keep_rows.clamp(0, rows);
    let pad_top = opts.pad_top.clamp(0, rows);
    let pad_bottom = opts.pad_bottom.clamp(0, rows - pad_top);

    let mut movable: Vec<usize> = Vec::new();
    for (i, c) in cells.iter().enumerate() {
        if c.y < keep_rows {
            continue;
        }
        let (w, h) = c.size(c.rot);
        mark(&mut grid, cols, rows, c.x, c.y, w, h, false);
        movable.push(i);
    }
    movable.sort_by(|&a, &b| compare_cells(&cells[a], &cells[b], &opts.strategy));

    let top = pad_top;
    let bottom = rows - pad_bottom;
    let row_iter: Vec<i64> = if opts.corner.starts_with('b') {
        (top..bottom).rev().collect()
    } else {
        (top..bottom).collect()
    };
    let right = opts.corner.ends_with('r');

    let mut moved = 0i64;
    let mut overflow = 0i64;
    for &i in &movable {
        let c = &cells[i];
        let mut done = false;
        for &y in &row_iter {
            if done {
                break;
            }
            for k in 0..cols {
                let x = if right { cols - 1 - k } else { k };
                for rot in [c.rot, !c.rot] {
                    let (w, h) = c.size(rot);
                    if fits(&grid, cols, rows, x, y, w, h) {
                        mark(&mut grid, cols, rows, x, y, w, h, true);
                        if x != c.x || y != c.y || rot != c.rot {
                            remember(raw, &c.id, x, y, rot)?;
                            moved += 1;
                        }
                        done = true;
                        break;
                    }
                }
                if done {
                    break;
                }
            }
        }
        if !done {
            // 排不下：留原位并把原格重新占住
            let (w, h) = c.size(c.rot);
            mark(&mut grid, cols, rows, c.x, c.y, w, h, true);
            overflow += 1;
        }
    }
    Ok((moved, overflow))
}

/// 读某个网格容器里的直接子件（`parentId == parent_id`），位置取 `location.x/y/r`。
/// 仓库顶层与安全箱都走这一条；模板缺失的（多半是 mod 物品）跳过并计数：
/// 尺寸未知就排，等于拿猜的尺寸去排真仓库。
/// 口袋 / 胸挂：只填空位，玩家已经摆好的一格不动。
/// 口袋是 4 个固定 1×1 槽（`slotId` 就叫 `pocket1..pocket4`，`location` 恒 0,0）；
/// 胸挂是多网格容器（`slotId` 是网格序号 `"1".."12"`，`location` 是组内坐标）。
/// 胸挂整块重排会打乱肌肉记忆，所以这里只往空位塞，不挪任何已有物品。
/// 把一个网格容器（胸挂 / 口袋）的空位塞满：只填空格，玩家已经摆好的一格不动。
/// 胸挂与口袋都是多网格容器（口袋 1×1、1×2、1×2、1×1，胸挂 12 块），
/// 每块网格有自己的过滤器，所以放置前要按该格的过滤器过一遍。
fn fill_one_grids(
    raw: &mut Value,
    container_id: &str,
    specs: &[(i64, i64, Vec<String>)],
    db: &ItemsDb,
    meta: &TplMeta,
    cands: &[(String, String, i64, i64)],
    used: &mut HashSet<String>,
    plan: &mut Vec<(String, String, String, i64, i64, bool)>,
    pocket_slot: bool,
) -> i64 {
    let mut occ: Vec<Vec<bool>> = specs
        .iter()
        .map(|(w, h, _)| vec![false; (*w * *h) as usize])
        .collect();

    if let Some(arr) = raw
        .pointer("/characters/pmc/Inventory/items")
        .and_then(|v| v.as_array())
    {
        for it in arr {
            if it.get("parentId").and_then(|v| v.as_str()) != Some(container_id) {
                continue;
            }
            let slot = it.get("slotId").and_then(|v| v.as_str()).unwrap_or("");
            let Ok(gi) = slot.parse::<usize>() else {
                continue;
            };
            if gi >= occ.len() {
                continue;
            }
            let tpl = it.get("_tpl").and_then(|v| v.as_str()).unwrap_or("");
            let Some(props) = db.entries.get(tpl) else {
                continue;
            };
            let (w, h) = props.size();
            let loc = it.get("location");
            let x = loc
                .and_then(|l| l.get("x"))
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0) as i64;
            let y = loc
                .and_then(|l| l.get("y"))
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0) as i64;
            let rot = loc
                .and_then(|l| l.get("r"))
                .and_then(|v| v.as_str())
                .map(|r| r.eq_ignore_ascii_case("Vertical"))
                .unwrap_or(false);
            let (gw, gh, _) = &specs[gi];
            let (ww, hh) = if rot { (h, w) } else { (w, h) };
            for dy in 0..hh {
                for dx in 0..ww {
                    let (cx, cy) = (x + dx, y + dy);
                    if cx >= 0 && cy >= 0 && cx < *gw && cy < *gh {
                        let idx = (cy * *gw + cx) as usize;
                        if idx < occ[gi].len() {
                            occ[gi][idx] = true;
                        }
                    }
                }
            }
        }
    }

    let mut filled = 0;
    for (id, tpl, w, h) in cands {
        if used.contains(id) {
            continue;
        }
        let mut placed = false;
        'grids: for (gi, (gw, gh, filters)) in specs.iter().enumerate() {
            if !meta.fits_filters(filters, tpl) {
                continue;
            }
            for rot in [false, true] {
                let (ww, hh) = if rot { (*h, *w) } else { (*w, *h) };
                if ww > *gw || hh > *gh {
                    continue;
                }
                for y in 0..=(*gh - hh) {
                    for x in 0..=(*gw - ww) {
                        let mut free = true;
                        'scan: for dy in 0..hh {
                            for dx in 0..ww {
                                let idx = ((y + dy) * *gw + (x + dx)) as usize;
                                if occ[gi][idx] {
                                    free = false;
                                    break 'scan;
                                }
                            }
                        }
                        if !free {
                            continue;
                        }
                        for dy in 0..hh {
                            for dx in 0..ww {
                                let idx = ((y + dy) * *gw + (x + dx)) as usize;
                                occ[gi][idx] = true;
                            }
                        }
                        // 口袋的槽位名是 `pocket1..pocket4`（真实档 `627a4e6b…` 实测），
                        // 不是网格序号；胸挂才是 `"1".."12"`。写错名字游戏会把东西丢进整理档位。
                        let slot_id = if pocket_slot {
                            format!("pocket{}", gi + 1)
                        } else {
                            gi.to_string()
                        };
                        plan.push((id.clone(), container_id.to_string(), slot_id, x, y, rot));
                        used.insert(id.clone());
                        filled += 1;
                        placed = true;
                        break 'grids;
                    }
                }
            }
        }
        let _ = placed;
    }
    filled
}

/// 口袋与胸挂：都走 `fill_one_grids`，先填口袋（1×1 的小东西），再填胸挂空位。
/// 不重排、不搬走已经在里面的东西：胸挂整块重排会打乱玩家的肌肉记忆。
fn fill_rig_and_pockets(
    raw: &mut Value,
    stash_id: &str,
    db: &ItemsDb,
    meta: &TplMeta,
    want_rig: bool,
    want_pocket: bool,
) -> (i64, i64) {
    let Some(root) = raw
        .pointer("/characters/pmc/Inventory/equipment")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
    else {
        return (0, 0);
    };

    let mut rig: Option<(String, String)> = None;
    let mut pockets: Option<(String, String)> = None;
    {
        let Some(arr) = raw
            .pointer("/characters/pmc/Inventory/items")
            .and_then(|v| v.as_array())
        else {
            return (0, 0);
        };
        for it in arr {
            if it.get("parentId").and_then(|v| v.as_str()) != Some(root.as_str()) {
                continue;
            }
            let (Some(id), Some(tpl)) = (
                it.get("_id").and_then(|v| v.as_str()),
                it.get("_tpl").and_then(|v| v.as_str()),
            ) else {
                continue;
            };
            match it.get("slotId").and_then(|v| v.as_str()).unwrap_or("") {
                "TacticalVest" => rig = Some((id.to_string(), tpl.to_string())),
                "Pockets" => pockets = Some((id.to_string(), tpl.to_string())),
                _ => {}
            }
        }
    }

    let mut cands: Vec<(String, String, i64, i64)> = Vec::new();
    {
        let Some(arr) = raw
            .pointer("/characters/pmc/Inventory/items")
            .and_then(|v| v.as_array())
        else {
            return (0, 0);
        };
        for it in arr {
            if it.get("parentId").and_then(|v| v.as_str()) != Some(stash_id) {
                continue;
            }
            let (Some(id), Some(tpl)) = (
                it.get("_id").and_then(|v| v.as_str()),
                it.get("_tpl").and_then(|v| v.as_str()),
            ) else {
                continue;
            };
            let Some(props) = db.entries.get(tpl) else {
                continue;
            };
            if meta.grid_of(tpl).is_some() || meta.is_weapon(tpl) {
                continue;
            }
            let (w, h) = props.size();
            cands.push((id.to_string(), tpl.to_string(), w, h));
        }
    }
    cands.sort_by(|a, b| (b.2 * b.3).cmp(&(a.2 * a.3)));

    let mut used: HashSet<String> = HashSet::new();
    let mut plan: Vec<(String, String, String, i64, i64, bool)> = Vec::new();
    let mut pocket_filled = 0;
    let mut rig_filled = 0;

    if want_pocket {
        if let Some((pid, ptpl)) = &pockets {
            if let Some(specs) = meta.grid_specs(ptpl) {
                pocket_filled = fill_one_grids(
                    raw, pid, specs, db, meta, &cands, &mut used, &mut plan, true,
                );
            }
        }
    }
    if want_rig {
        if let Some((rid, rtpl)) = &rig {
            if let Some(specs) = meta.grid_specs(rtpl) {
                rig_filled = fill_one_grids(
                    raw, rid, specs, db, meta, &cands, &mut used, &mut plan, false,
                );
            }
        }
    }

    if !plan.is_empty() {
        if let Some(list) = raw
            .pointer_mut("/characters/pmc/Inventory/items")
            .and_then(|v| v.as_array_mut())
        {
            for it in list.iter_mut() {
                let Some(id) = it
                    .get("_id")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
                else {
                    continue;
                };
                let Some((_, parent, slot, x, y, rot)) = plan.iter().find(|p| p.0 == id) else {
                    continue;
                };
                it["parentId"] = json!(parent);
                it["slotId"] = json!(slot);
                it["location"] = json!({
                    "x": x,
                    "y": y,
                    "r": if *rot { "Vertical" } else { "Horizontal" }
                });
            }
        }
    }

    (rig_filled, pocket_filled)
}

fn read_cells(
    raw: &Value,
    parent_id: &str,
    db: &ItemsDb,
    cats: &HashMap<String, (usize, usize)>,
) -> (Vec<Cell>, i64) {
    let mut cells: Vec<Cell> = Vec::new();
    let mut missing = 0;
    let Some(arr) = raw
        .pointer("/characters/pmc/Inventory/items")
        .and_then(|v| v.as_array())
    else {
        return (cells, missing);
    };
    for it in arr {
        if it.get("parentId").and_then(|v| v.as_str()) != Some(parent_id) {
            continue;
        }
        let Some(idv) = it.get("_id").and_then(|v| v.as_str()) else {
            continue;
        };
        let tpl = it
            .get("_tpl")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let Some(props) = db.entries.get(&tpl) else {
            missing += 1;
            continue;
        };
        let (w, h) = props.size();
        let loc = it.get("location");
        let x = loc
            .and_then(|l| l.get("x"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0) as i64;
        let y = loc
            .and_then(|l| l.get("y"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0) as i64;
        let rot = loc
            .and_then(|l| l.get("r"))
            .and_then(|v| v.as_str())
            .map(|r| r.eq_ignore_ascii_case("Vertical"))
            .unwrap_or(false);
        cells.push(Cell {
            id: idv.to_string(),
            name: db.name(&tpl),
            cat: cats.get(&tpl).copied().unwrap_or((usize::MAX, usize::MAX)),
            tpl,
            w,
            h,
            rot,
            x,
            y,
        });
    }
    (cells, missing)
}

/// 这只箱型还有没有东西可装：散装顶层里至少有一件被它的过滤器接收。
/// 判据用祖先链（`TplMeta::allows`），箱子自己不算候选，避免「为装箱子再装箱子」。
fn has_candidate(raw: &Value, stash_id: &str, meta: &TplMeta, box_tpl: &str) -> bool {
    let Some(arr) = raw
        .pointer("/characters/pmc/Inventory/items")
        .and_then(|v| v.as_array())
    else {
        return false;
    };
    arr.iter()
        .filter(|it| it.get("parentId").and_then(|v| v.as_str()) == Some(stash_id))
        .filter_map(|it| it.get("_tpl").and_then(|v| v.as_str()))
        .filter(|tpl| meta.grid_of(tpl).is_none())
        .any(|tpl| meta.allows(box_tpl, tpl))
}

fn child_loc(raw: &Value, id: &str) -> Option<(i64, i64, bool)> {
    let arr = raw.pointer("/characters/pmc/Inventory/items")?.as_array()?;
    let it = arr
        .iter()
        .find(|x| x.get("_id").and_then(|v| v.as_str()) == Some(id))?;
    let loc = it.get("location")?;
    Some((
        loc.get("x").and_then(|v| v.as_f64()).unwrap_or(0.0) as i64,
        loc.get("y").and_then(|v| v.as_f64()).unwrap_or(0.0) as i64,
        loc.get("r")
            .and_then(|v| v.as_str())
            .map(|r| r.eq_ignore_ascii_case("Vertical"))
            .unwrap_or(false),
    ))
}

/// 把一件物品改挂到容器里：`parentId` / `slotId = "main"` / `location{x,y,r}`
fn reparent(
    raw: &mut Value,
    id: &str,
    parent: &str,
    x: i64,
    y: i64,
    rot: bool,
) -> Result<(), String> {
    let items = raw
        .pointer_mut("/characters/pmc/Inventory/items")
        .and_then(|v| v.as_array_mut())
        .ok_or("Inventory.items 缺失")?;
    for it in items.iter_mut() {
        if it.get("_id").and_then(|v| v.as_str()) != Some(id) {
            continue;
        }
        it["parentId"] = json!(parent);
        it["slotId"] = json!("main");
        it["location"] = json!({
            "x": x,
            "y": y,
            "r": if rot { "Vertical" } else { "Horizontal" }
        });
        return Ok(());
    }
    Err(format!("找不到物品 {}", id))
}

/// 把一件物品请回仓库顶层：`parentId = 仓库` / `slotId = "hideout"` / `location{x,y,r}`
fn detach_to_stash(
    raw: &mut Value,
    id: &str,
    stash_id: &str,
    x: i64,
    y: i64,
    rot: bool,
) -> Result<(), String> {
    let items = raw
        .pointer_mut("/characters/pmc/Inventory/items")
        .and_then(|v| v.as_array_mut())
        .ok_or("Inventory.items 缺失")?;
    for it in items.iter_mut() {
        if it.get("_id").and_then(|v| v.as_str()) != Some(id) {
            continue;
        }
        it["parentId"] = json!(stash_id);
        it["slotId"] = json!("hideout");
        it["location"] = json!({
            "x": x,
            "y": y,
            "r": if rot { "Vertical" } else { "Horizontal" }
        });
        return Ok(());
    }
    Err(format!("找不到物品 {}", id))
}

/// 仓库顶层占用的行数（含刚请出来的枪）
fn stash_rows_used(raw: &Value, stash_id: &str, db: &ItemsDb) -> i64 {
    let mut used = 0i64;
    let Some(items) = raw
        .pointer("/characters/pmc/Inventory/items")
        .and_then(|v| v.as_array())
    else {
        return 0;
    };
    for it in items {
        if it.get("parentId").and_then(|v| v.as_str()) != Some(stash_id) {
            continue;
        }
        let Some(id) = it.get("_id").and_then(|v| v.as_str()) else {
            continue;
        };
        let Some(tpl) = it.get("_tpl").and_then(|v| v.as_str()) else {
            continue;
        };
        let (pw, ph) = db.entries.get(tpl).map(|p| p.size()).unwrap_or((1, 1));
        let Some((_, y, rot)) = child_loc(raw, id) else {
            continue;
        };
        let h = if rot { pw } else { ph };
        used = used.max(y + h);
    }
    used
}

/// 把箱子里的枪请回仓库顶层。
///
/// 枪的实际占地随配件变化，按模板 `Width/Height` 算出来的格子进游戏会被判越界，
/// 整件被客户端丢进「整理档位」——这是 2026-12-03 的真实事故。所以整理时顺手把它们
/// 请出来：仓库有空位就搬到顶层，没空位就留在原箱并计入告警，一件都不删。
#[allow(clippy::too_many_arguments)]
fn evict_weapons(
    raw: &mut Value,
    stash_id: &str,
    meta: &TplMeta,
    db: &ItemsDb,
    grid: &mut [bool],
    cols: i64,
    rows: i64,
    row_iter: &[i64],
    right: bool,
) -> Result<(i64, i64), String> {
    // 1) 仓库顶层的网格容器（箱子）id
    let mut containers: Vec<String> = Vec::new();
    if let Some(items) = raw
        .pointer("/characters/pmc/Inventory/items")
        .and_then(|v| v.as_array())
    {
        for it in items {
            if it.get("parentId").and_then(|v| v.as_str()) != Some(stash_id) {
                continue;
            }
            let Some(id) = it.get("_id").and_then(|v| v.as_str()) else {
                continue;
            };
            let Some(tpl) = it.get("_tpl").and_then(|v| v.as_str()) else {
                continue;
            };
            if meta.grid_of(tpl).is_some() {
                containers.push(id.to_string());
            }
        }
    }
    if containers.is_empty() {
        return Ok((0, 0));
    }

    // 2) 这些箱子里躺着的枪
    let mut guns: Vec<(String, String)> = Vec::new();
    if let Some(items) = raw
        .pointer("/characters/pmc/Inventory/items")
        .and_then(|v| v.as_array())
    {
        for it in items {
            let Some(pid) = it.get("parentId").and_then(|v| v.as_str()) else {
                continue;
            };
            if !containers.iter().any(|c| c == pid) {
                continue;
            }
            if it.get("slotId").and_then(|v| v.as_str()) != Some("main") {
                continue;
            }
            let Some(id) = it.get("_id").and_then(|v| v.as_str()) else {
                continue;
            };
            let Some(tpl) = it.get("_tpl").and_then(|v| v.as_str()) else {
                continue;
            };
            if meta.is_weapon(tpl) {
                guns.push((id.to_string(), tpl.to_string()));
            }
        }
    }
    if guns.is_empty() {
        return Ok((0, 0));
    }

    // 3) 逐个找空位搬出去
    let mut moved = 0i64;
    let mut left = 0i64;
    for (id, tpl) in guns {
        let (pw, ph) = db.entries.get(&tpl).map(|p| p.size()).unwrap_or((1, 1));
        let mut done = false;
        for &y in row_iter {
            if done {
                break;
            }
            for k in 0..cols {
                let x = if right { cols - 1 - k } else { k };
                for rot in [false, true] {
                    let (w, h) = if rot { (ph, pw) } else { (pw, ph) };
                    if fits(grid, cols, rows, x, y, w, h) {
                        mark(grid, cols, rows, x, y, w, h, true);
                        detach_to_stash(raw, &id, stash_id, x, y, rot)?;
                        moved += 1;
                        done = true;
                        break;
                    }
                }
                if done {
                    break;
                }
            }
        }
        if !done {
            left += 1;
        }
    }
    Ok((moved, left))
}

fn mark(g: &mut [bool], cols: i64, rows: i64, x: i64, y: i64, w: i64, h: i64, on: bool) {
    for yy in y..(y + h) {
        for xx in x..(x + w) {
            if xx >= 0 && yy >= 0 && xx < cols && yy < rows {
                let idx = (yy * cols + xx) as usize;
                g[idx] = on;
            }
        }
    }
}

fn fits(g: &[bool], cols: i64, rows: i64, x: i64, y: i64, w: i64, h: i64) -> bool {
    if x < 0 || y < 0 || x + w > cols || y + h > rows {
        return false;
    }
    for yy in y..(y + h) {
        for xx in x..(x + w) {
            if g[(yy * cols + xx) as usize] {
                return false;
            }
        }
    }
    true
}

fn remember(raw: &mut Value, id: &str, x: i64, y: i64, rot: bool) -> Result<(), String> {
    let items = raw
        .pointer_mut("/characters/pmc/Inventory/items")
        .and_then(|v| v.as_array_mut())
        .ok_or("Inventory.items 缺失")?;
    for it in items.iter_mut() {
        if it.get("_id").and_then(|v| v.as_str()) != Some(id) {
            continue;
        }
        it["location"] = json!({
            "x": x,
            "y": y,
            "r": if rot { "Vertical" } else { "Horizontal" }
        });
        return Ok(());
    }
    Err(format!("找不到物品 {}", id))
}

fn read_back(raw: &Value, id: &str) -> Option<(i64, i64, bool)> {
    let arr = raw.pointer("/characters/pmc/Inventory/items")?.as_array()?;
    let it = arr
        .iter()
        .find(|x| x.get("_id").and_then(|v| v.as_str()) == Some(id))?;
    let loc = it.get("location");
    Some((
        loc.and_then(|l| l.get("x"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0) as i64,
        loc.and_then(|l| l.get("y"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0) as i64,
        loc.and_then(|l| l.get("r"))
            .and_then(|v| v.as_str())
            .map(|r| r.eq_ignore_ascii_case("Vertical"))
            .unwrap_or(false),
    ))
}

fn rows_used(raw: &Value, cells: &[Cell], _stash_id: &str) -> i64 {
    cells
        .iter()
        .map(|c| {
            let (_, y, rot) = read_back(raw, &c.id).unwrap_or((c.x, c.y, c.rot));
            let (_, h) = c.size(rot);
            y + h
        })
        .max()
        .unwrap_or(0)
}

/// 最大全空矩形面积（直方图 + 单调栈，行数 <100 时足够快）
/// 单容器整理的结果（容器卡片里那一行提示用）
#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct TidyResult {
    pub moved: i64,
    pub overflow: i64,
}

/// 只整理**一个容器内部**（容器卡片里那个「整理」）。不碰仓库、不碰别的容器。
/// 与主流程共用 `tidy_one`，所以策略 / 起始角 / 留白 / 旋转试探完全一致。
pub fn tidy_box(
    app: &AppHandle,
    id: &str,
    container_id: &str,
    strategy: &str,
) -> Result<TidyResult, String> {
    if !is_safe_id(id) {
        return Err(format!("Invalid profile id: {}", id));
    }
    if !is_safe_id(container_id) {
        return Err(format!("Invalid container id: {}", container_id));
    }
    let dir = profiles_dir(app).ok_or_else(|| "未选择 SPT 服务器".to_string())?;
    let path = Path::new(&dir).join(format!("{}.json", id));
    let txt = fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let mut raw: Value = serde_json::from_str(&txt).map_err(|e| e.to_string())?;

    // 先只读地把容器模板取出来，避免后面写 raw 时撞借用
    let ctpl = raw
        .pointer("/characters/pmc/Inventory/items")
        .and_then(|v| v.as_array())
        .and_then(|arr| {
            arr.iter()
                .find(|it| it.get("_id").and_then(|v| v.as_str()) == Some(container_id))
        })
        .and_then(|it| it.get("_tpl"))
        .and_then(|v| v.as_str())
        .ok_or("找不到这个容器")?
        .to_string();

    let db_dir = database_dir(app).ok_or("未选择 SPT 服务器")?;
    let lang = crate::server::data_language(app, Some(&raw));
    let names = crate::stash::locales_table(app, &lang);
    let db = ItemsDb::load(app, names.as_ref());
    let cats = category_orders(&db_dir);
    let meta = boxes::load_meta(&db_dir);

    let opts = OrganizeOpts {
        strategy: if strategy.is_empty() {
            "size".into()
        } else {
            strategy.to_string()
        },
        corner: "tl".into(),
        pad_top: 0,
        pad_bottom: 0,
        keep_rows: 0,
        ..Default::default()
    };
    let (moved, overflow) = tidy_one(&mut raw, container_id, &ctpl, &meta, &db, &cats, &opts)?;
    if moved > 0 {
        crate::backup::backup_before_write(app, &path)?;
        let out = serde_json::to_string_pretty(&raw).map_err(|e| e.to_string())?;
        crate::atomic::write_atomic(&path, out).map_err(|e| e.to_string())?;
    }
    Ok(TidyResult { moved, overflow })
}

fn largest_free_rect(g: &[bool], cols: i64, rows: i64) -> i64 {
    let mut heights = vec![0i64; cols as usize];
    let mut best = 0i64;
    for y in 0..rows {
        for x in 0..cols {
            let free = !g[(y * cols + x) as usize];
            heights[x as usize] = if free { heights[x as usize] + 1 } else { 0 };
        }
        // 单调栈求每行直方图最大矩形
        let mut stack: Vec<(i64, i64)> = Vec::new(); // (起始列, 高度)
        for x in 0..=cols {
            let h = if x == cols { 0 } else { heights[x as usize] };
            let mut start = x;
            while let Some(&(sx, sh)) = stack.last() {
                if sh <= h {
                    break;
                }
                stack.pop();
                best = best.max(sh * (x - sx));
                start = sx;
            }
            stack.push((start, h));
        }
    }
    best
}

/// tpl → (品类根序号, 品类内序号)，供「品类分组」排序；读不到图鉴时返回空表
fn category_orders(db_dir: &str) -> HashMap<String, (usize, usize)> {
    let mut out = HashMap::new();
    let Ok(txt) = fs::read_to_string(Path::new(db_dir).join("templates").join("handbook.json"))
    else {
        return out;
    };
    let Ok(v) = serde_json::from_str::<Value>(&txt) else {
        return out;
    };
    let Some(cats) = v.get("Categories").and_then(|c| c.as_array()) else {
        return out;
    };
    // 子表：parentId → 有序子节点 id
    let mut children: HashMap<String, Vec<String>> = HashMap::new();
    let mut roots: Vec<String> = Vec::new();
    for c in cats {
        let Some(id) = c.get("Id").and_then(|x| x.as_str()) else {
            continue;
        };
        match c.get("ParentId").and_then(|x| x.as_str()) {
            Some(p) if !p.is_empty() => children
                .entry(p.to_string())
                .or_default()
                .push(id.to_string()),
            _ => roots.push(id.to_string()),
        }
    }
    let mut order: HashMap<String, (usize, usize)> = HashMap::new();
    for (ri, root) in roots.iter().enumerate() {
        let mut seq = 0usize;
        let mut stack: Vec<(String, usize)> = vec![(root.clone(), 0)];
        while let Some((cid, depth)) = stack.pop() {
            order.insert(cid.clone(), (ri, seq));
            seq += 1;
            if depth > 8 {
                continue; // 防御：图鉴被 mod 写坏成环
            }
            if let Some(kids) = children.get(&cid) {
                for k in kids.iter().rev() {
                    stack.push((k.clone(), depth + 1));
                }
            }
        }
    }
    let Some(items) = v.get("Items").and_then(|c| c.as_array()) else {
        return out;
    };
    for it in items {
        let Some(tpl) = it.get("Id").and_then(|x| x.as_str()) else {
            continue;
        };
        let Some(cat) = it.get("ParentId").and_then(|x| x.as_str()) else {
            continue;
        };
        if let Some(o) = order.get(cat) {
            out.insert(tpl.to_string(), *o);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 真档 + 真库：钥匙一键收纳（2026-12-05 加「钥匙包 / 钥匙卡夹」箱型）
    ///
    /// 判据：仓库顶层能被钥匙包或钥匙卡夹接住的物品，整理后必须各自落进对应容器，
    /// 容器本身留在顶层格子；这个用例只动内存里的 JSON，不写盘。
    #[test]
    #[ignore]
    fn real_profile_keys_land_in_key_bar() {
        let db_dir = "E:/EFT/SPT_Runtime/SPT_Data/database";
        let prof = "E:/EFT/SPT_Runtime/user/profiles/6af696c66f81eb33086665b1.json";
        if !std::path::Path::new(prof).exists() {
            eprintln!("跳过：本机没有真实存档");
            return;
        }
        let txt = std::fs::read_to_string(prof).expect("读真实存档");
        let mut raw: Value = serde_json::from_str(&txt).expect("解析真实存档");
        let db = ItemsDb::load_from(std::path::Path::new(db_dir), None);
        let meta = boxes::load_meta(db_dir);
        let cats = category_orders(db_dir);

        let stash_id = raw
            .pointer("/characters/pmc/Inventory/stash")
            .and_then(|v| v.as_str())
            .expect("存档里没有仓库 id")
            .to_string();

        let keybar = "59fafd4b86f7745ca07e1232";
        let cardholder = "619cbf9e0a7c3a1a2731940a";
        let mut cells = read_cells(&raw, &stash_id, &db, &cats).0;
        let wanted: Vec<String> = cells
            .iter()
            .filter(|c| meta.allows(keybar, &c.tpl) || meta.allows(cardholder, &c.tpl))
            .map(|c| c.id.clone())
            .collect();
        assert!(
            !wanted.is_empty(),
            "真实档仓库顶层应有钥匙或钥匙卡，实际 0 件"
        );

        let seq = cells.len() as u32 + 1000;
        let boxes_arg = vec!["keys".to_string(), "keycards".to_string()];
        boxes::create_missing_boxes(&mut raw, &stash_id, &db, &boxes_arg, seq);
        // 补建之后必须重读格子：新容器不在旧 cells 里，归箱找不到容器就只能空手而归
        cells = read_cells(&raw, &stash_id, &db, &cats).0;

        let (moved, ids) = collect_into_boxes(&mut raw, &mut cells, &meta, &db, &boxes_arg, false)
            .expect("归箱不该报错");
        assert_eq!(
            moved as usize,
            wanted.len(),
            "每把钥匙 / 钥匙卡都该进对应容器"
        );

        let holder_id = |tpl: &str| {
            cells
                .iter()
                .find(|c| c.tpl == tpl)
                .map(|c| c.id.clone())
                .expect("仓库顶层应有对应容器")
        };
        let bar_id = holder_id(keybar);
        let card_id = holder_id(cardholder);

        let arr = raw
            .pointer("/characters/pmc/Inventory/items")
            .and_then(|v| v.as_array())
            .unwrap();
        for id in &ids {
            let it = arr
                .iter()
                .find(|x| x.get("_id").and_then(|v| v.as_str()) == Some(id.as_str()))
                .expect("物品还在物品表里");
            let tpl = it.get("_tpl").and_then(|v| v.as_str()).unwrap_or("");
            let expect = if meta.allows(cardholder, tpl) {
                card_id.as_str()
            } else {
                bar_id.as_str()
            };
            assert_eq!(
                it.get("parentId").and_then(|v| v.as_str()),
                Some(expect),
                "物品 {id}（{tpl}）的 parentId 应指向对应容器"
            );
        }
    }

    #[test]
    fn secure_container_reads_equipment_as_id_string() {
        // 真档形状：equipment 是装备根件的 id 字符串，安全箱是它的直接子件
        let raw = serde_json::json!({
            "characters": { "pmc": { "Inventory": {
                "equipment": "root1",
                "items": [
                    { "_id": "root1", "_tpl": "55d7217a4bdc2d86028b456d" },
                    { "_id": "sc1", "_tpl": "544a11ac4bdc2d470e8b456a",
                      "parentId": "root1", "slotId": "SecuredContainer" },
                    { "_id": "a", "_tpl": "x", "parentId": "sc1", "slotId": "main" }
                ]
            } } }
        });
        let got = secure_container(&raw);
        assert_eq!(
            got,
            Some(("sc1".to_string(), "544a11ac4bdc2d470e8b456a".to_string()))
        );
    }

    #[test]
    fn secure_container_absent_when_equipment_is_array() {
        // 旧实现的错误假设（把 equipment 当数组）必须不再命中，防止假开关回归
        let raw = serde_json::json!({
            "characters": { "pmc": { "Inventory": {
                "equipment": [ { "_id": "sc1", "_tpl": "t", "slotId": "SecuredContainer" } ],
                "items": []
            } } }
        });
        assert!(secure_container(&raw).is_none());
    }

    #[test]
    fn largest_free_rect_finds_open_area() {
        let cols = 4;
        let rows = 3;
        let mut g = vec![false; (cols * rows) as usize];
        // 第 0 行全占，第 1-2 行只在第 3 列占 → 空矩形应为 3×2 = 6
        for x in 0..cols {
            g[x as usize] = true;
        }
        g[(1 * cols + 3) as usize] = true;
        g[(2 * cols + 3) as usize] = true;
        assert_eq!(largest_free_rect(&g, cols, rows), 6);
    }

    #[test]
    fn mark_and_fits_respect_bounds() {
        let (cols, rows) = (3, 3);
        let mut g = vec![false; 9];
        mark(&mut g, cols, rows, 1, 1, 2, 2, true);
        assert!(!fits(&g, cols, rows, 1, 1, 1, 1));
        assert!(fits(&g, cols, rows, 0, 0, 1, 1));
        assert!(!fits(&g, cols, rows, 2, 2, 2, 2)); // 越界
    }
}
