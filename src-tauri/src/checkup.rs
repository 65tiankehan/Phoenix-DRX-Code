//! 存档体检 · 只读（0.4.0 语义层的第一刀）
//!
//! 注意：本模块与 `health.rs`（健康页 07-health 的数据服务）完全不同，名字刻意错开，
//! 避免再次出现「按名字猜内容、把既有模块整文件覆盖」的事故（2026-12-04 已撞过一次，见门禁清单）。
//!
//! 口径（2026-12-04 与用户拍板）：
//! - **只读，一个字节都不写**。不备份、不改档、不触发任何写盘通道；玩家看完可以什么都不做。
//! - 检查的是「写盘之后游戏会不会认」这件事，不是「好看不好看」。每一项都对应一条不变量：
//!   ① id 唯一 ② 父级闭合 ③ 槽位有定义 ④ 几何合法 ⑤ 堆叠合法 ⑥ 武器不进容器 ⑦ 是否有东西被游戏拒收。
//! - 判定口径与写盘侧保持一致：几何按模板 `Width/Height`（这是我们的保守口径，运行时真值可能更大，
//!   详见 `AGENTS.md` §四「几何合法 + 过滤器通过不等于游戏也认」）。
//! - 模板缺失的物品（mod 物品）不静默跳过：归到 `unknownTpl` 一起报，让玩家知道
//!   「有 N 件东西这个数据库不认识」，而不是我们假装看不见。
//! - 报告文案用平实中文，不出现字段名与技术黑话。

use crate::boxes::{self, TplMeta};
use crate::character::database_dir;
use crate::profile::{is_safe_id, profiles_dir};
use crate::stash::{stash_grid_size, ItemsDb};
use serde::Serialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use tauri::AppHandle;

/// 一条体检发现
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct CheckupIssue {
    /// 发现类型（前端按它查文案）：dupeId / dupeQuest / orphanParent / unknownSlot /
    /// geometry / stack / weaponInBox / inSortingTable / unknownTpl
    pub code: String,
    /// error 会让游戏出问题（丢件、打不开、显示异常），warn 只是不规范
    pub severity: String,
    pub detail: String,
    pub item_id: Option<String>,
    pub name: String,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct CheckupCount {
    pub code: String,
    pub n: usize,
}

#[derive(Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct CheckupReport {
    pub total_items: usize,
    pub containers: usize,
    pub errors: usize,
    pub warns: usize,
    pub counts: Vec<CheckupCount>,
    pub issues: Vec<CheckupIssue>,
}

/// 单条发现的采集器
struct Sink {
    issues: Vec<CheckupIssue>,
    counts: HashMap<String, usize>,
}

impl Sink {
    fn new() -> Self {
        Self {
            issues: Vec::new(),
            counts: HashMap::new(),
        }
    }

    fn push(&mut self, code: &str, severity: &str, detail: String, id: Option<String>, name: String) {
        *self.counts.entry(code.to_string()).or_insert(0) += 1;
        self.issues.push(CheckupIssue {
            code: code.to_string(),
            severity: severity.to_string(),
            detail,
            item_id: id,
            name,
        });
    }
}

fn s<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(|x| x.as_str()).unwrap_or("")
}

/// 真实档里 `location.r` 既有 `"Horizontal"` / `"Vertical"`，也有数字（旧版遗留）
fn is_vertical(v: &Value) -> bool {
    match v.get("location").and_then(|l| l.get("r")) {
        Some(Value::String(t)) => t == "Vertical",
        Some(Value::Number(n)) => n.as_i64() == Some(1),
        _ => false,
    }
}

fn loc_of(v: &Value) -> (i64, i64) {
    let l = v.get("location");
    let g = |k: &str| -> i64 {
        l.and_then(|x| x.get(k))
            .and_then(|x| x.as_i64().or_else(|| x.as_f64().map(|f| f as i64)))
            .unwrap_or(0)
    };
    (g("x"), g("y"))
}

/// 按模板格径算实际占位，旋转则宽高互换
fn footprint(db: &ItemsDb, tpl: &str, vertical: bool) -> Option<(i64, i64)> {
    let p = db.entries.get(tpl)?;
    let (w, h) = p.size();
    Some(if vertical { (h, w) } else { (w, h) })
}

fn display(db: &ItemsDb, tpl: &str) -> String {
    let n = db.name(tpl);
    if n.is_empty() || n == tpl {
        "无法识别的物品".to_string()
    } else {
        n
    }
}

/// 体检主入口：读档 → 逐条不变量 → 返回报告（不写盘）
pub fn checkup(app: &AppHandle, id: &str) -> Result<CheckupReport, String> {
    if !is_safe_id(id) {
        return Err(format!("Invalid profile id: {}", id));
    }
    let dir = profiles_dir(app).ok_or_else(|| "未选择 SPT 服务器".to_string())?;
    let path = Path::new(&dir).join(format!("{}.json", id));
    let txt = fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let raw: Value = serde_json::from_str(&txt).map_err(|e| e.to_string())?;

    let db_dir = database_dir(app).ok_or("未选择 SPT 服务器")?;
    let lang = crate::server::data_language(app, Some(&raw));
    let names = crate::stash::locales_table(app, &lang);
    let db = ItemsDb::load(app, names.as_ref());
    let meta: TplMeta = boxes::load_meta(&db_dir);

    let inv = raw
        .pointer("/characters/pmc/Inventory")
        .ok_or("档案里没有仓库数据")?;
    let items: Vec<&Value> = inv
        .get("items")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().collect())
        .unwrap_or_default();
    let stash_id = s(inv, "stash").to_string();
    let sorting_id = s(inv, "sortingTable").to_string();

    // 索引：id → 物品（重复 id 只留第一条用于后续检查，重复本身单独报）
    let mut by_id: HashMap<&str, &Value> = HashMap::new();
    let mut dup: HashMap<&str, usize> = HashMap::new();
    for it in &items {
        let iid = s(it, "_id");
        if iid.is_empty() {
            continue;
        }
        if by_id.insert(iid, it).is_some() {
            *dup.entry(iid).or_insert(1) += 1;
        }
    }

    let mut sink = Sink::new();
    let mut containers = 0usize;

    // ① id 唯一
    for (iid, n) in &dup {
        let tpl = by_id.get(iid).map(|it| s(it, "_tpl")).unwrap_or("");
        sink.push(
            "dupeId",
            "error",
            format!(
                "同一个编号出现 {} 次，游戏只会读其中一件，另一件等于凭空消失。",
                n + 1
            ),
            Some((*iid).to_string()),
            display(&db, tpl),
        );
    }

    // 顶层（parentId 指向仓库）单独处理：它的「格子」是仓库网格
    let stash_tpl = items
        .iter()
        .find(|it| s(it, "_id") == stash_id)
        .map(|it| s(it, "_tpl"))
        .unwrap_or("")
        .to_string();
    let grid = if stash_tpl.is_empty() {
        None
    } else {
        stash_grid_size(&db_dir, &stash_tpl).ok()
    };

    // 先按父级分组，容器 = 有网格的模板
    let mut children: HashMap<String, Vec<&Value>> = HashMap::new();
    for it in &items {
        let pid = s(it, "parentId");
        if !pid.is_empty() {
            children.entry(pid.to_string()).or_default().push(it);
        }
    }

    let overrides = crate::indexer::load_overrides(app);
    for it in &items {
        let iid = s(it, "_id");
        let tpl = s(it, "_tpl");
        let name = display(&db, tpl);
        // 用户手工指定过、且目标真在库里的，不再算「库不认识」
        let mapped_ok = overrides
            .get(tpl)
            .map(|t| db.entries.contains_key(t))
            .unwrap_or(false);
        if tpl.is_empty() || (!db.entries.contains_key(tpl) && !mapped_ok) {
            sink.push(
                "unknownTpl",
                "warn",
                "这个数据库里没有它的模板，多半来自 mod；游戏如何显示取决于装了什么 mod。".into(),
                Some(iid.to_string()),
                name.clone(),
            );
        }
        let pid = s(it, "parentId");
        if !pid.is_empty() && !by_id.contains_key(pid) {
            sink.push(
                "orphanParent",
                "error",
                "它挂在一件已经不存在的容器上，游戏看不到它，等于丢了。".into(),
                Some(iid.to_string()),
                name.clone(),
            );
        }
        if !sorting_id.is_empty() && pid == sorting_id {
            sink.push(
                "inSortingTable",
                "error",
                "它在游戏的「整理档位」里，而不是在箱子里：游戏认为它放不回去，进游戏会弹出那个窗口。"
                    .into(),
                Some(iid.to_string()),
                name.clone(),
            );
        }
    }

    // 容器内：几何 / 槽位 / 武器
    // 注意两个真机撞出来的误报源（2026-12-04）：
    // ① 仓库自己也有网格，不能当成「箱子」去检查它的孩子，否则顶层每把枪都会被报成「枪在箱子里」；
    // ② 胸挂 / 防弹衣 / 头盔 / 口袋的槽位是模板 `Slots[]._name`（`Soft_armor_front`、`Groin`…）
    //    或多网格的数字槽，语义与箱子的 main/cartridges 完全不同，这一版先不碰它们。
    // `Inventory.equipment` 是**一个字符串 id**（装备根件的 id），不是数组 —— 真档实测。
    // 装备根件的直接子件（Pockets / Backpack / TacticalVest / SecuredContainer …）才是穿戴件。
    let equipment_ids: HashSet<String> = {
        let mut set: HashSet<String> = HashSet::new();
        if let Some(root_id) = inv.get("equipment").and_then(|v| v.as_str()) {
            set.insert(root_id.to_string());
            for it in &items {
                if it.get("parentId").and_then(|v| v.as_str()) == Some(root_id) {
                    if let Some(id) = it.get("_id").and_then(|v| v.as_str()) {
                        set.insert(id.to_string());
                    }
                }
            }
        }
        set
    };

    for it in &items {
        let ptpl = s(it, "_tpl");
        let pid = s(it, "_id");
        if pid == stash_id {
            continue;
        }
        if equipment_ids.contains(pid) {
            continue;
        }
        // 穿戴件（胸挂 / 防弹衣 / 头盔）自带槽位，既不是 main/cartridges 也不是连续网格，
        // 用箱子的口径去量只会造误报，整块跳过。
        if meta.is_wearable(ptpl) {
            continue;
        }
        let Some((gw, gh)) = meta.grid_of(ptpl) else {
            continue;
        };
        containers += 1;
        let pname = display(&db, ptpl);
        let kids = children.get(pid).cloned().unwrap_or_default();
        let mut occ: HashMap<(i64, i64), String> = HashMap::new();
        for k in kids {
            let kid = s(k, "_id");
            let ktpl = s(k, "_tpl");
            let kname = display(&db, ktpl);
            if !ktpl.is_empty() && meta.is_weapon(ktpl) {
                sink.push(
                    "weaponInBox",
                    "error",
                    format!(
                        "枪被放进了「{}」。枪的实际占地会随配件变，游戏会把它丢进整理档位。",
                        pname
                    ),
                    Some(kid.to_string()),
                    kname.clone(),
                );
            }
            let slot = s(k, "slotId");
            if !slot.is_empty() && slot != "main" && slot != "cartridges" {
                sink.push(
                    "unknownSlot",
                    "warn",
                    format!(
                        "它用的是「{}」这个槽位，但这个容器只认 main 和 cartridges。",
                        slot
                    ),
                    Some(kid.to_string()),
                    kname.clone(),
                );
            }
            let Some((w, h)) = footprint(&db, ktpl, is_vertical(k)) else {
                continue;
            };
            let (x, y) = loc_of(k);
            if x < 0 || y < 0 || x + w > gw || y + h > gh {
                sink.push(
                    "geometry",
                    "error",
                    format!(
                        "它在「{}」的格子外面（{}×{} 的格子里放到 {},{}）。",
                        pname, gw, gh, x, y
                    ),
                    Some(kid.to_string()),
                    kname.clone(),
                );
                continue;
            }
            let mut clash = false;
            for dy in 0..h {
                for dx in 0..w {
                    let key = (x + dx, y + dy);
                    if let Some(other) = occ.get(&key) {
                        if !clash {
                            sink.push(
                                "geometry",
                                "error",
                                format!(
                                    "它和「{}」压在同一个格子上，游戏只会保留一件。",
                                    other
                                ),
                                Some(kid.to_string()),
                                kname.clone(),
                            );
                            clash = true;
                        }
                    } else {
                        occ.insert(key, kname.clone());
                    }
                }
            }
        }
    }

    // 顶层几何（仓库网格）
    if let Some((rows, cols)) = grid {
        let mut occ: HashMap<(i64, i64), String> = HashMap::new();
        for it in &items {
            if s(it, "parentId") != stash_id {
                continue;
            }
            let iid = s(it, "_id");
            let tpl = s(it, "_tpl");
            let name = display(&db, tpl);
            let Some((w, h)) = footprint(&db, tpl, is_vertical(it)) else {
                continue;
            };
            let (x, y) = loc_of(it);
            if x < 0 || y < 0 || x + w > cols || y + h > rows {
                sink.push(
                    "geometry",
                    "error",
                    format!(
                        "它在仓库格子外面（{}×{} 的仓库里放到 {},{}），游戏会把它挤到别处。",
                        cols, rows, x, y
                    ),
                    Some(iid.to_string()),
                    name.clone(),
                );
                continue;
            }
            let mut clash = false;
            for dy in 0..h {
                for dx in 0..w {
                    let key = (x + dx, y + dy);
                    if let Some(other) = occ.get(&key) {
                        if !clash {
                            sink.push(
                                "geometry",
                                "error",
                                format!(
                                    "它和「{}」压在同一个格子上，游戏只会保留一件。",
                                    other
                                ),
                                Some(iid.to_string()),
                                name.clone(),
                            );
                            clash = true;
                        }
                    } else {
                        occ.insert(key, name.clone());
                    }
                }
            }
        }
    }

    // ⑤ 堆叠合法
    for it in &items {
        let tpl = s(it, "_tpl");
        let Some(cn) = it
            .get("upd")
            .and_then(|u| u.get("StackObjectsCount"))
            .and_then(|v| v.as_i64())
        else {
            continue;
        };
        let cap = meta.stack_max(tpl);
        if cn > cap && cap > 0 {
            sink.push(
                "stack",
                "error",
                format!(
                    "这一摞有 {} 个，但同类最多叠 {} 个，游戏会把多的部分吃掉。",
                    cn, cap
                ),
                Some(s(it, "_id").to_string()),
                display(&db, tpl),
            );
        } else if cn <= 0 {
            sink.push(
                "stack",
                "warn",
                "这一摞数量是 0，游戏里会显示成一件拿不出来的东西。".into(),
                Some(s(it, "_id").to_string()),
                display(&db, tpl),
            );
        }
    }

    // ① 任务 id 唯一（同一份档案里同一个任务出现两次会让任务页少显示）
    if let Some(qs) = raw
        .pointer("/characters/pmc/Quests")
        .and_then(|v| v.as_array())
    {
        let mut seen: HashSet<&str> = HashSet::new();
        for q in qs {
            let qid = s(q, "qid");
            if qid.is_empty() {
                continue;
            }
            if !seen.insert(qid) {
                sink.push(
                    "dupeQuest",
                    "warn",
                    "同一个任务在这份档案里出现两次，任务页可能少显示几条。".into(),
                    Some(qid.to_string()),
                    "任务".to_string(),
                );
            }
        }
    }

    let errors = sink
        .issues
        .iter()
        .filter(|i| i.severity == "error")
        .count();
    let warns = sink.issues.len() - errors;
    let mut counts: Vec<CheckupCount> = sink
        .counts
        .into_iter()
        .map(|(code, n)| CheckupCount { code, n })
        .collect();
    counts.sort_by(|a, b| b.n.cmp(&a.n));

    Ok(CheckupReport {
        total_items: items.len(),
        containers,
        errors,
        warns,
        counts,
        issues: sink.issues,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_vertical_reads_string_and_number() {
        let a: Value = serde_json::json!({"location": {"r": "Vertical"}});
        let b: Value = serde_json::json!({"location": {"r": 1}});
        let c: Value = serde_json::json!({"location": {"r": "Horizontal"}});
        assert!(is_vertical(&a));
        assert!(is_vertical(&b));
        assert!(!is_vertical(&c));
    }

    #[test]
    fn loc_of_tolerates_missing() {
        let a: Value = serde_json::json!({"location": {"x": 3, "y": 4}});
        let b: Value = serde_json::json!({});
        assert_eq!(loc_of(&a), (3, 4));
        assert_eq!(loc_of(&b), (0, 0));
    }
}
