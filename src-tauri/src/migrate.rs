//! 0.4.x 迁移器 MVP：物品域 + 护甲插板 + R1/R2，备份 → 迁移 → 复验 → 回滚 → 失败清单。
//!
//! 三条策略按 2026-12-07 用户拍板执行（`docs/design/映射表-护甲插板-v1-R3.md` §〇）：
//! - **A 全补**：目标模板声明的插板槽一律补满，选板以「该槽自己的 `filters[].Filter`」为准；
//! - **B 清零**：4.x 语义下护甲本体不承担防护，本体耐久字段移除（等级在板上）；
//! - **C 不越权**：旧件 `Durability==0 && MaxDurability>0` = 玩家自己拆的板，不补，进失败清单。
//!
//! 匹配规则（`docs/design/存档语义层.md` §3）：
//! - R1 原样：tpl 在新库里存在 → 一件不动；
//! - R2 换号：tpl 在新库缺失 → 用「本地化同名 + 同占地」唯一命中才改 `_tpl`，多义一律进失败清单；
//! - R4 失联：找不到 → 原样保留，只记一条 warn（不替玩家做减法）。
//!
//! 铁律：任何写盘都先 `backup_before_write`，写后立刻复验 I1/I2/I3/I5/I6/I7，
//! 复验不过就按备份字节写回并报错；撤回另立 `migrate-last.json`，与 `psync` 的撤回记录互不抢占。

use crate::atomic::write_atomic;
use crate::backup::backup_before_write;
use crate::db::{Database, SlotFact};
use crate::profile::{get_current_profile_id, profiles_dir};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager};

/// 物品数组位置（与 psync / boxes 同口径）
pub const ITEMS_PTR: &str = "/characters/pmc/Inventory/items";

/// 4.x 里插板的三条父模板（`tools/corpus/resolve_plates.py` 实测值）
pub const PARENT_HARD: &str = "644120aa86ffbe10ee032b6f";
pub const PARENT_SOFT: &str = "65649eb40bf0ed77b8044453";
pub const PARENT_HELMET: &str = "57bef4c42459772e8d35a53b";

/// 非插板但语义特殊的辅助槽：名字凑不出 zone 时按这里归类。
const AUX_SLOTS: &[&str] = &["collar", "groin", "groin_back", "shoulder_l", "shoulder_r"];

/// 迁移开关。默认值 = 用户拍板的那三条策略（全补 / 清零 / 不越权）。
#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase", default)]
pub struct MigrateOptions {
    /// A：目标模板声明的插板槽全补（关掉就只补前/后，留给日后「只补前/后」策略）
    pub fill_plates: bool,
    /// B：护甲本体耐久字段移除（4.x 里本体不承担防护）
    pub zero_legacy_armor: bool,
    /// C：旧件耐久归零但上限还在时视为玩家自己拆的，不补
    pub skip_dismantled: bool,
    /// I2：父链闭合深度上限
    pub max_chain: usize,
}

impl Default for MigrateOptions {
    fn default() -> Self {
        Self {
            fill_plates: true,
            zero_legacy_armor: true,
            skip_dismantled: true,
            max_chain: 12,
        }
    }
}

/// 失败清单里的一条。`level=error` 会拦住写盘（`writesNothing`）。
#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct MigrateEntry {
    pub level: String,
    pub code: String,
    pub local_id: String,
    pub from: String,
    pub to: Option<String>,
    pub detail: String,
    pub candidates: Vec<String>,
}

/// 补上的一块板（报告与复验都用它）。
#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct PlateAdd {
    pub armor_id: String,
    pub slot: String,
    pub tpl: String,
    pub durability: i64,
    pub max_durability: i64,
}

#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct MigrateSummary {
    pub total: usize,
    pub exact: usize,
    pub renamed: usize,
    pub missing: usize,
    pub plates_added: usize,
    pub armor_zeroed: usize,
    pub errors: usize,
    pub warnings: usize,
}

/// I1–I7 体检结果。`true` 表示这条不变量没有违规。
#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct InvariantReport {
    pub i1_unique_ids: bool,
    pub i2_parent_chain: bool,
    pub i3_plate_slots: bool,
    pub i5_stacks: bool,
    pub i6_weapons: bool,
    pub i7_count: bool,
    pub detail: Vec<String>,
    /// I6 违规的具体条目 id —— 迁移前就有的那些不算我们造成的，要能区分开
    pub i6_ids: Vec<String>,
}

impl InvariantReport {
    /// 老档里本来就「枪在箱子里」的，不该拦我们写盘：把迁移前已有的 I6 违规从本次判定里摘掉。
    /// 只摘 id 完全对得上的，动作新造出来的违规照旧算数。
    pub fn forgive_pre_existing(&mut self, pre: &InvariantReport) {
        if pre.i6_ids.is_empty() {
            return;
        }
        let allow = pre.i6_ids.clone();
        self.i6_ids.retain(|id| !allow.contains(id));
        self.detail.retain(|line| {
            !(line.starts_with("I6 ") && allow.iter().any(|id| line.contains(id.as_str())))
        });
        self.i6_weapons = self.i6_ids.is_empty();
    }
}

impl InvariantReport {
    pub fn all_ok(&self) -> bool {
        self.i1_unique_ids
            && self.i2_parent_chain
            && self.i3_plate_slots
            && self.i5_stacks
            && self.i6_weapons
            && self.i7_count
    }
}

/// 一次迁移的完整报告（也是给前端看的预览）。
#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct MigratePlan {
    pub profile: String,
    pub from_db: String,
    pub to_db: String,
    pub sha_before: String,
    pub sha_after: Option<String>,
    pub backup: Option<String>,
    pub verified: bool,
    pub writes_nothing: bool,
    pub summary: MigrateSummary,
    pub entries: Vec<MigrateEntry>,
    pub plates: Vec<PlateAdd>,
    pub invariants: InvariantReport,
}

#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct MigrateUndo {
    pub restored: bool,
    pub sha: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MigrateUndoState {
    target: String,
    sha_before: String,
    backup: Option<String>,
    at: i64,
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    format!("{:x}", h.finalize())
}

/// 补出来的板用确定性 id：同样（护甲 id + 槽 + 板模板）永远得到同一个 id，
/// 这样重复执行不会叠板，撤回后重跑也能对上。
fn synthetic_id(parts: &[&str]) -> String {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p.as_bytes());
        h.update([0u8]);
    }
    let hex = format!("{:x}", h.finalize());
    hex[..24].to_string()
}

/// 槽名 → 分区（大小写混排是真实模板的常态：`Soft_armor_front` / `soft_armor_right` 并存）。
fn zone_of(slot: &str) -> &'static str {
    let s = slot.to_ascii_lowercase();
    match s.as_str() {
        "front_plate" => "front",
        "back_plate" => "back",
        "left_side_plate" | "right_side_plate" => "side",
        s if s.starts_with("soft_armor") => "soft",
        s if s.starts_with("helmet_") => "helmet",
        s if AUX_SLOTS.contains(&s) => "aux",
        _ => "aux",
    }
}

/// 这个槽是不是「插板槽」。
///
/// 3.5.1 的护甲一个槽都没有，4.x 才长出 `Front_plate` / `Soft_armor_*` / `Helmet_top` 这些槽；
/// 同时头盔还有 `mod_equipment_000` 这类配件槽，**不能**当成插板槽去补板。
fn is_plate_slot(slot: &str) -> bool {
    let s = slot.to_ascii_lowercase();
    if s.starts_with("mod_") {
        return false;
    }
    s.ends_with("_plate")
        || s.starts_with("soft_armor")
        || s.starts_with("helmet_")
        || AUX_SLOTS.contains(&s.as_str())
}

/// 无过滤器时的同类候选目录（按父模板归类）。
#[derive(Default, Clone, Debug)]
struct PlateCatalog {
    hard: Vec<String>,
    soft: Vec<String>,
    helmet: Vec<String>,
}

impl PlateCatalog {
    fn build(to: &Database) -> PlateCatalog {
        let mut cat = PlateCatalog::default();
        for tpl in to.facts.known.iter() {
            if !to.facts.is_plate_tpl(tpl) {
                continue;
            }
            match to.facts.parent_of(tpl) {
                Some(PARENT_HARD) => cat.hard.push(tpl.clone()),
                Some(PARENT_SOFT) => cat.soft.push(tpl.clone()),
                Some(PARENT_HELMET) => cat.helmet.push(tpl.clone()),
                _ => {}
            }
        }
        for v in [&mut cat.hard, &mut cat.soft, &mut cat.helmet] {
            v.sort();
        }
        cat
    }

    fn of_zone(&self, zone: &str) -> &[String] {
        match zone {
            "soft" => &self.soft,
            "helmet" => &self.helmet,
            // front / back / side 的硬板没有名字线索时退回全部硬板，再由等级筛
            _ => &self.hard,
        }
    }
}

/// 在一块槽的候选里挑板：等级不超过旧件，取 (MaxDurability, armorClass) 最大的那块。
fn pick_plate(to: &Database, candidates: &[String], old_class: i64) -> Option<(String, i64, i64)> {
    if old_class <= 0 {
        return None;
    }
    candidates
        .iter()
        .filter(|t| to.facts.is_plate_tpl(t))
        .map(|t| {
            (
                t.clone(),
                to.facts.armor_class_of(t),
                to.facts.max_durability_of(t),
            )
        })
        .filter(|(_, class, _)| *class > 0 && *class <= old_class)
        .max_by(|a, b| (a.2, a.1).cmp(&(b.2, b.1)))
}

/// 该槽的候选：优先用槽自己的过滤器（游戏真正认的清单），空了再退回同类目录。
fn candidates_for(to: &Database, slot: &SlotFact, cat: &PlateCatalog) -> Vec<String> {
    if !slot.filters.is_empty() {
        return slot
            .filters
            .iter()
            .filter(|t| !slot.excluded.iter().any(|x| x == *t))
            .cloned()
            .collect();
    }
    cat.of_zone(zone_of(&slot.name)).to_vec()
}

fn entry(level: &str, code: &str, local_id: &str, from: &str, detail: String) -> MigrateEntry {
    MigrateEntry {
        level: level.to_string(),
        code: code.to_string(),
        local_id: local_id.to_string(),
        from: from.to_string(),
        to: None,
        detail,
        candidates: Vec::new(),
    }
}

fn int_of(v: Option<&Value>) -> i64 {
    v.and_then(|x| x.as_f64()).map(|x| x as i64).unwrap_or(0)
}

fn str_of<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(|x| x.as_str()).unwrap_or("")
}

/// 一次迁移在内存里的结果（还没写盘）。
#[derive(Clone, Debug)]
pub struct MigrateOutcome {
    pub profile: Value,
    pub summary: MigrateSummary,
    pub entries: Vec<MigrateEntry>,
    pub plates: Vec<PlateAdd>,
    pub invariants: InvariantReport,
    pub writes_nothing: bool,
}

/// 物品清单快照：ids / 重复 id / 父链 / 模板 / 子件（父 id → [(slotId, tpl)]）。
type ItemScan = (
    HashSet<String>,
    Vec<String>,
    HashMap<String, String>,
    HashMap<String, String>,
    HashMap<String, Vec<(String, String)>>,
);

fn scan_items(profile: &Value) -> ItemScan {
    let mut ids: HashSet<String> = HashSet::new();
    let mut dups: Vec<String> = Vec::new();
    let mut parent_of: HashMap<String, String> = HashMap::new();
    let mut tpl_of: HashMap<String, String> = HashMap::new();
    let mut children: HashMap<String, Vec<(String, String)>> = HashMap::new();
    let Some(items) = profile.pointer(ITEMS_PTR).and_then(|v| v.as_array()) else {
        return (ids, dups, parent_of, tpl_of, children);
    };
    for it in items {
        let id = str_of(it, "_id");
        if id.is_empty() {
            continue;
        }
        if !ids.insert(id.to_string()) {
            dups.push(id.to_string());
        }
        if let Some(p) = it.get("parentId").and_then(|x| x.as_str()) {
            if !p.is_empty() {
                parent_of.insert(id.to_string(), p.to_string());
                children.entry(p.to_string()).or_default().push((
                    it.get("slotId")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_string(),
                    it.get("_tpl")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_string(),
                ));
            }
        }
        if let Some(t) = it.get("_tpl").and_then(|x| x.as_str()) {
            tpl_of.insert(id.to_string(), t.to_string());
        }
    }
    (ids, dups, parent_of, tpl_of, children)
}

/// R2 的绳：本地化名 + 占地。`_props.Name` 原键（`xxx Name`）不算，跨版本必然对不上。
fn name_size_key(facts: &crate::db::TplFacts, tpl: &str) -> Option<(String, (i64, i64))> {
    let name = facts.name(tpl)?;
    if name.ends_with(" Name") || name.trim().is_empty() {
        return None;
    }
    let size = facts.size(tpl)?;
    Some((name.to_string(), size))
}

fn r2_candidates(from: &Database, to: &Database, tpl: &str) -> Vec<String> {
    let Some((name, size)) = name_size_key(&from.facts, tpl) else {
        return Vec::new();
    };
    let mut out: Vec<String> = to
        .facts
        .known
        .iter()
        .filter(|t| name_size_key(&to.facts, t) == Some((name.clone(), size)))
        .cloned()
        .collect();
    out.sort();
    out
}

/// 唯一命中才算 R2；多义/零命中都返回 None（多义的候选写进失败清单，让人拍）。
pub fn r2_match(from: &Database, to: &Database, tpl: &str) -> Option<String> {
    let c = r2_candidates(from, to, tpl);
    if c.len() == 1 {
        Some(c[0].clone())
    } else {
        None
    }
}

/// 迁移本体：纯内存，不写盘、不备份（写盘在 `apply_file` / `migrate_apply`）。
pub fn migrate_profile(
    profile: &Value,
    from: &Database,
    to: &Database,
    opts: &MigrateOptions,
) -> MigrateOutcome {
    let mut out = profile.clone();
    // 迁移前的基线：老档本来就有的 I6 违规，等会儿不算到我们头上
    let pre_inv = audit_profile(profile, to, None, 0);
    let mut summary = MigrateSummary::default();
    let mut entries: Vec<MigrateEntry> = Vec::new();
    let mut plates: Vec<PlateAdd> = Vec::new();
    let cat = PlateCatalog::build(to);

    let (ids0, dups, _, _, children) = scan_items(&out);
    if !dups.is_empty() {
        for id in dups.iter() {
            entries.push(entry(
                "error",
                "duplicate_id",
                id,
                "",
                format!(
                    "档案里同一个 id 出现多次（{} 条），迁移不敢动这份档",
                    dups.len()
                ),
            ));
        }
    }
    if out.pointer(ITEMS_PTR).and_then(|v| v.as_array()).is_none() {
        entries.push(entry(
            "error",
            "items_missing",
            "",
            "",
            "档案里没有 characters/pmc/Inventory/items".to_string(),
        ));
        let invariants = audit_profile(&out, to, None, 0);
        return MigrateOutcome {
            profile: out,
            summary,
            entries,
            plates,
            invariants,
            writes_nothing: true,
        };
    }

    let original_len = out
        .pointer(ITEMS_PTR)
        .and_then(|v| v.as_array())
        .map(|a| a.len())
        .unwrap_or(0);
    {
        // 一次拿到 items 的可变引用：`out[ITEMS_PTR]` 是**指针串**不是键名，
        // 拿它去 `Index` 只会得到 Null（这个坑在离线自检里被抓出来过一次）。
        let items = out
            .pointer_mut(ITEMS_PTR)
            .and_then(|v| v.as_array_mut())
            .expect("上一段已经确认 items 是数组");
        for idx in 0..original_len {
            let (id, tpl) = {
                let it = &items[idx];
                (
                    str_of(it, "_id").to_string(),
                    str_of(it, "_tpl").to_string(),
                )
            };
            summary.total += 1;
            if id.is_empty() || tpl.is_empty() {
                entries.push(entry(
                    "warn",
                    "item_incomplete",
                    &id,
                    &tpl,
                    "条目缺 _id 或 _tpl，迁移跳过（原样留着）".to_string(),
                ));
                continue;
            }

            // ---- R1 / R2 / R4
            let mut effective = tpl.clone();
            if to.facts.knows(&tpl) {
                summary.exact += 1;
            } else {
                match r2_match(from, to, &tpl) {
                    Some(target) => {
                        items[idx]["_tpl"] = json!(target);
                        summary.renamed += 1;
                        effective = target.clone();
                        let name = to.facts.name(&target).unwrap_or("").to_string();
                        let mut e = entry(
                            "info",
                            "renamed",
                            &id,
                            &tpl,
                            format!("换号：新库里同名同占地的是 {target}（{name}）"),
                        );
                        e.to = Some(target);
                        entries.push(e);
                    }
                    None => {
                        summary.missing += 1;
                        let cands = r2_candidates(from, to, &tpl);
                        let mut e = entry(
                            "warn",
                            "tpl_missing",
                            &id,
                            &tpl,
                            if cands.is_empty() {
                                "新库里找不到这件东西，也没有同名同占地的候选；原样保留，等你自己处置".to_string()
                            } else {
                                format!(
                                    "新库里同名同占地的候选有 {} 个，分不清是哪个；原样保留",
                                    cands.len()
                                )
                            },
                        );
                        e.candidates = cands.into_iter().take(8).collect();
                        entries.push(e);
                    }
                }
            }

            // ---- 插板（只处理新库里「声明了插板槽」的可穿戴件）
            if !to.facts.is_wearable(&effective) {
                continue;
            }
            let plate_slots: Vec<SlotFact> = to
                .facts
                .slots_of(&effective)
                .iter()
                .filter(|s| is_plate_slot(&s.name))
                .cloned()
                .collect();
            if plate_slots.is_empty() {
                continue;
            }

            let occupied: HashSet<String> = children
                .get(&id)
                .map(|v| v.iter().map(|(s, _)| s.clone()).collect())
                .unwrap_or_default();
            let (dur, max) = {
                let upd = items[idx].get("upd");
                (
                    int_of(upd.and_then(|u| u.get("Durability"))),
                    int_of(upd.and_then(|u| u.get("MaxDurability"))),
                )
            };
            let dismantled = dur == 0 && max > 0;
            // 等级从**旧库**取：4.x 本体模板的 armorClass 已经是 0，拿它当基准会一块板都补不上。
            let old_class = from
                .facts
                .armor_class_of(&tpl)
                .max(from.facts.armor_class_of(&effective));
            let ratio = if max > 0 {
                (dur as f64) / (max as f64)
            } else {
                1.0
            };

            for slot in plate_slots {
                if occupied.contains(&slot.name) {
                    continue;
                }
                if !opts.fill_plates && zone_of(&slot.name) == "soft" {
                    continue;
                }
                if dismantled && opts.skip_dismantled {
                    entries.push(entry(
                        "warn",
                        "dismantled_by_player",
                        &id,
                        &slot.name,
                        format!("旧件耐久 0/{}：这块板是玩家自己拆掉的，不补（策略 C）", max),
                    ));
                    continue;
                }
                let cands = candidates_for(to, &slot, &cat);
                match pick_plate(to, &cands, old_class) {
                    None => {
                        let code = if old_class <= 0 {
                            "no_old_class"
                        } else if !slot.filters.is_empty() {
                            "slot_filter_class_blocked"
                        } else {
                            "no_candidate"
                        };
                        let mut e = entry(
                            "warn",
                            code,
                            &id,
                            &slot.name,
                            format!(
                                "槽 {} 里没有等级 ≤ 旧件({old_class}) 的板；补了等于白送防护，留空",
                                slot.name
                            ),
                        );
                        e.candidates = cands.into_iter().take(8).collect();
                        entries.push(e);
                    }
                    Some((ptpl, _class, pmax)) => {
                        let pid = synthetic_id(&[&id, &slot.name, &ptpl]);
                        if ids0.contains(&pid) {
                            continue;
                        }
                        let dur_new = ((pmax as f64) * ratio).round() as i64;
                        let dur_new = dur_new.max(1);
                        items.push(json!({
                        "_id": pid,
                        "_tpl": ptpl,
                        "parentId": id,
                        "slotId": slot.name,
                        "upd": { "Repairable": { "Durability": dur_new, "MaxDurability": pmax } }
                    }));
                        plates.push(PlateAdd {
                            armor_id: id.clone(),
                            slot: slot.name.clone(),
                            tpl: ptpl,
                            durability: dur_new,
                            max_durability: pmax,
                        });
                        summary.plates_added += 1;
                    }
                }
            }

            // ---- 策略 B：本体那条「等级/耐久」在 4.x 没有消费者，移掉。
            if opts.zero_legacy_armor {
                if let Some(upd) = items[idx].get_mut("upd").and_then(|u| u.as_object_mut()) {
                    let mut changed = false;
                    for k in ["Durability", "MaxDurability", "armorClass"] {
                        if upd.remove(k).is_some() {
                            changed = true;
                        }
                    }
                    if changed {
                        summary.armor_zeroed += 1;
                    }
                }
            }
        }

        // ---- 堆叠上限（I5）：超了就夹到上限，并留痕，不静默。
        let total_now = items.len();
        for idx in 0..total_now {
            let (id, tpl) = {
                let it = &items[idx];
                (
                    str_of(it, "_id").to_string(),
                    str_of(it, "_tpl").to_string(),
                )
            };
            let Some(count) = items[idx]
                .pointer("/upd/StackObjectsCount")
                .and_then(|v| v.as_f64())
            else {
                continue;
            };
            if !to.facts.knows(&tpl) {
                continue;
            }
            let cap = to.facts.stack_max_of(&tpl);
            if count > cap as f64 {
                items[idx]["upd"]["StackObjectsCount"] = json!(cap);
                entries.push(entry(
                    "warn",
                    "stack_clamped",
                    &id,
                    &tpl,
                    format!("一叠 {} 超过上限 {cap}，已夹到上限", count as i64),
                ));
            }
        }
    }

    let mut invariants = audit_profile(&out, to, Some(original_len + plates.len()), plates.len());
    invariants.forgive_pre_existing(&pre_inv);
    summary.errors = entries.iter().filter(|e| e.level == "error").count();
    summary.warnings = entries.iter().filter(|e| e.level == "warn").count();
    let writes_nothing = summary.errors > 0 || !invariants.all_ok();
    MigrateOutcome {
        profile: out,
        summary,
        entries,
        plates,
        invariants,
        writes_nothing,
    }
}

// ─────────────────────────────── 复验（I1–I7） ───────────────────────────────

/// 只读复验：光看档案 + 目标库就能判的七条不变量。
/// `expect_items` 给了就查条目数（I7），没给（迁移后复验）只查其余六条。
pub fn audit_profile(
    profile: &Value,
    to: &Database,
    expect_items: Option<usize>,
    plates_expected: usize,
) -> InvariantReport {
    let (ids, dups, parent_of, tpl_of, _) = scan_items(profile);
    let mut detail: Vec<String> = Vec::new();
    let mut push = |s: String| {
        if detail.len() < 40 {
            detail.push(s);
        }
    };

    // I1：id 唯一
    let i1 = dups.is_empty();
    for d in dups.iter().take(5) {
        push(format!("I1 重复 id：{d}"));
    }

    // I2：父链都在
    let pmc_id = profile
        .pointer("/characters/pmc/_id")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let mut i2 = true;
    for (id, parent) in parent_of.iter() {
        if parent == pmc_id || ids.contains(parent) {
            continue;
        }
        i2 = false;
        push(format!("I2 {id} 的父 {parent} 不见了"));
    }

    // I3：插板槽名必须是父模板真有的槽
    let mut i3 = true;
    let mut plate_count = 0usize;
    for it in profile
        .pointer(ITEMS_PTR)
        .and_then(|v| v.as_array())
        .map(|a| a.as_slice())
        .unwrap_or(&[])
    {
        let id = str_of(it, "_id");
        let Some(parent) = it.get("parentId").and_then(|v| v.as_str()) else {
            continue;
        };
        let Some(slot) = it.get("slotId").and_then(|v| v.as_str()) else {
            continue;
        };
        if !is_plate_slot(slot) {
            continue;
        }
        plate_count += 1;
        let Ok(ptpl) = tpl_of.get(parent).ok_or(()) else {
            i3 = false;
            push(format!("I3 {id} 挂在 {parent} 上，但那个父件没有模板"));
            continue;
        };
        if !to.facts.knows(ptpl) {
            i3 = false;
            push(format!("I3 {id} 的父模板 {ptpl} 不在目标库里"));
            continue;
        }
        let has = to
            .facts
            .slots_of(ptpl)
            .iter()
            .any(|s| s.name.eq_ignore_ascii_case(slot));
        if !has {
            i3 = false;
            push(format!("I3 {id} 的槽 {slot} 不是 {ptpl} 声明的槽"));
        }
    }

    // I5：堆叠不超上限
    let mut i5 = true;
    for it in profile
        .pointer(ITEMS_PTR)
        .and_then(|v| v.as_array())
        .map(|a| a.as_slice())
        .unwrap_or(&[])
    {
        let id = str_of(it, "_id");
        let tpl = str_of(it, "_tpl");
        let n = int_of(it.pointer("/upd/StackObjectsCount"));
        if n <= 1 || !to.facts.knows(tpl) {
            continue;
        }
        let cap = to.facts.stack_max_of(tpl);
        if n > cap {
            i5 = false;
            push(format!("I5 {id}（{tpl}）一叠 {n} 超过上限 {cap}"));
        }
    }

    // I6：枪不进箱
    let mut i6 = true;
    let mut i6_ids: Vec<String> = Vec::new();
    for it in profile
        .pointer(ITEMS_PTR)
        .and_then(|v| v.as_array())
        .map(|a| a.as_slice())
        .unwrap_or(&[])
    {
        let id = str_of(it, "_id");
        let tpl = str_of(it, "_tpl");
        let Some(parent) = it.get("parentId").and_then(|v| v.as_str()) else {
            continue;
        };
        let Some(ptpl) = tpl_of.get(parent) else {
            continue;
        };
        if to.facts.grid_of(ptpl).is_none() {
            continue;
        }
        if to.facts.is_weapon(tpl) {
            i6 = false;
            i6_ids.push(id.to_string());
            push(format!("I6 枪 {id}（{tpl}）被放进了容器 {ptpl}"));
        }
    }

    // I7：条目数
    let now = profile
        .pointer(ITEMS_PTR)
        .and_then(|v| v.as_array())
        .map(|a| a.len())
        .unwrap_or(0);
    let i7 = match expect_items {
        Some(n) => {
            if n != now {
                push(format!("I7 条目数 {now} ≠ 预期 {n}"));
            }
            n == now
        }
        None => true,
    };
    if plates_expected > 0 && plate_count < plates_expected {
        push(format!(
            "I3 计划补 {plates_expected} 块板，实际只数到 {plate_count} 块"
        ));
    }

    drop(push);
    InvariantReport {
        i1_unique_ids: i1,
        i2_parent_chain: i2,
        i3_plate_slots: i3,
        i5_stacks: i5,
        i6_weapons: i6,
        i7_count: i7,
        detail,
        i6_ids,
    }
}

// ──────────────────────────────── 写盘 / 撤回 ────────────────────────────────

fn undo_path(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("拿不到数据目录：{e}"))?;
    Ok(dir.join("migrate-last.json"))
}

/// 迁移一个档案文件：读 → 内存迁移 → **先备份** → 原子写 → 复验。
/// 出现 `error`（或复验不过）就**不写盘**，把失败清单原样交回。
pub fn apply_file(
    app: &AppHandle,
    profile_path: &Path,
    from: &Database,
    to: &Database,
    opts: &MigrateOptions,
) -> Result<MigratePlan, String> {
    let blob = fs::read(profile_path)
        .map_err(|e| format!("读不了档案 {}：{e}", profile_path.display()))?;
    let sha_before = sha256_hex(&blob);
    let profile: Value =
        serde_json::from_slice(&blob).map_err(|e| format!("档案不是合法 JSON：{e}"))?;

    let outcome = migrate_profile(&profile, from, to, opts);
    let mut plan = MigratePlan {
        profile: profile_path.display().to_string(),
        from_db: from.dir.clone(),
        to_db: to.dir.clone(),
        sha_before: sha_before.clone(),
        sha_after: None,
        backup: None,
        verified: false,
        writes_nothing: outcome.writes_nothing,
        summary: outcome.summary.clone(),
        entries: outcome.entries.clone(),
        plates: outcome.plates.clone(),
        invariants: outcome.invariants.clone(),
    };
    if outcome.writes_nothing {
        plan.entries.push(entry(
            "error",
            "not_written",
            "",
            "",
            "有 error 或复验不过，本次一个字节都没写".to_string(),
        ));
        plan.summary.errors += 1;
        return Ok(plan);
    }

    let backup = backup_before_write(app, profile_path)?;
    let text =
        serde_json::to_string(&outcome.profile).map_err(|e| format!("迁移结果序列化失败：{e}"))?;
    write_atomic(profile_path, text.as_bytes()).map_err(|e| format!("写档案失败：{e}"))?;

    // 复验：把刚写下去的字节重新读回来，不信任内存里的那份。
    let after = fs::read(profile_path).map_err(|e| format!("复验读不回：{e}"))?;
    plan.sha_after = Some(sha256_hex(&after));
    let reread: Value =
        serde_json::from_slice(&after).map_err(|e| format!("写下去的档案解析不了：{e}"))?;
    let expect = outcome
        .profile
        .pointer(ITEMS_PTR)
        .and_then(|v| v.as_array())
        .map(|a| a.len());
    let pre_inv = audit_profile(&profile, to, None, 0);
    let mut re = audit_profile(&reread, to, expect, outcome.plates.len());
    re.forgive_pre_existing(&pre_inv);
    plan.verified = re.all_ok();
    plan.invariants = re;
    plan.backup = backup.map(|p| p.display().to_string());

    if let Some(p) = plan.backup.clone() {
        if let Ok(bytes) = fs::read(&p) {
            let st = MigrateUndoState {
                target: profile_path.display().to_string(),
                sha_before: sha_before.clone(),
                backup: Some(p),
                at: Utc::now().timestamp_millis(),
            };
            if let Ok(up) = undo_path(app) {
                let _ = write_atomic(
                    &up,
                    serde_json::to_string(&st).unwrap_or_default().as_bytes(),
                );
            } else {
                let _ = bytes;
            }
        }
    }
    Ok(plan)
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CycleStep {
    pub name: String,
    pub ok: bool,
    pub note: String,
}

impl CycleStep {
    fn new(name: &str, ok: bool, note: impl Into<String>) -> Self {
        CycleStep {
            name: name.to_string(),
            ok,
            note: note.into(),
        }
    }
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CycleReport {
    pub steps: Vec<CycleStep>,
    pub summary: MigrateSummary,
    pub entries: Vec<MigrateEntry>,
    pub plates: Vec<PlateAdd>,
    pub wrote: bool,
    pub rolled_back: bool,
    pub restored_ok: bool,
    pub final_sha: String,
}

/// 迁移页的默认值来源：当前登记服务器的 database 目录 + 当前选中的档案。
#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct MigrateEnvironment {
    pub current_db: Option<String>,
    pub current_profile: Option<String>,
}

/// 导出的失败清单文件落在哪儿、多大。
#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct MigrateReportExport {
    pub path: String,
    pub bytes: usize,
}

/// 报告封套：带上格式号、类型、应用版本与生成时间，收到文件的反馈一眼能对上是哪一次。
pub fn report_bundle(kind: &str, report: &Value, app_version: &str, at_ms: i64) -> Value {
    json!({
        "schema": 1,
        "kind": kind,
        "appVersion": app_version,
        "generatedAtMs": at_ms,
        "report": report,
    })
}

/// 类型只留 ASCII 字母数字与 `_`/`-` 并截到 24 位，防止被拿来拼路径。
fn safe_kind(kind: &str) -> String {
    let k: String = kind
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .take(24)
        .collect();
    if k.is_empty() {
        "report".to_string()
    } else {
        k
    }
}

/// 把报告写进指定目录（`migrate-<类型>-<时间>.json`），返回路径与字节数。
/// 纯函数便于离线自检；路径拼接不接受调用方的原始类型串。
pub fn export_report_to(
    dir: &Path,
    kind: &str,
    report: &Value,
    app_version: &str,
    at_ms: i64,
) -> Result<(PathBuf, usize), String> {
    if report.is_null() {
        return Err("没有可导出的报告".to_string());
    }
    fs::create_dir_all(dir).map_err(|e| format!("建不了报告目录 {}：{e}", dir.display()))?;
    let bundle = report_bundle(kind, report, app_version, at_ms);
    let text = serde_json::to_string_pretty(&bundle).map_err(|e| format!("报告序列化失败：{e}"))?;
    if text.len() > 8 * 1024 * 1024 {
        return Err("报告太大，没有写出".to_string());
    }
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S-%3f").to_string();
    let path = dir.join(format!("migrate-{}-{}.json", safe_kind(kind), stamp));
    write_atomic(&path, text.as_bytes()).map_err(|e| format!("报告写盘失败：{e}"))?;
    Ok((path, text.len()))
}

fn db_at(root: &str, ver: &str) -> Result<Database, String> {
    // 语料是 `<版本>/items.json`，真实安装是 `<database>/templates/items.json`；
    // 两种摆法都由 db::Database::load 里的定位器认，这里只负责把版本目录交过去。
    let dir = Path::new(root).join(ver);
    Database::load(&dir.display().to_string())
        .map_err(|e| format!("{} 的库加载失败：{e}", dir.display()))
}

/// 全链自检：备份 → 逐版本迁移 → 复验 → 回滚 → 失败清单。
/// 中途出现 error 就地停、不往下灌；只要写过盘就回滚并核对字节。
#[allow(clippy::too_many_arguments)]
pub fn run_chain(
    app: &AppHandle,
    profile_path: &Path,
    from_root: &str,
    from_ver: &str,
    to_root: &str,
    versions: &[&str],
    opts: &MigrateOptions,
) -> Result<CycleReport, String> {
    let original = fs::read(profile_path).map_err(|e| format!("读不了档案：{e}"))?;
    let sha0 = sha256_hex(&original);
    let mut steps: Vec<CycleStep> = Vec::new();
    let mut entries: Vec<MigrateEntry> = Vec::new();
    let mut plates: Vec<PlateAdd> = Vec::new();
    let mut summary = MigrateSummary::default();
    let mut wrote = false;
    let mut last_backup: Option<String> = None;
    let mut last_ver: Option<String> = None;
    let mut blocked = false;

    let mut prev: Option<Database> =
        Some(db_at(from_root, from_ver).map_err(|e| format!("起点库加载失败：{e}"))?);

    for ver in versions {
        if blocked {
            break;
        }
        let to = db_at(to_root, ver)?;
        steps.push(CycleStep::new(
            &format!("load {ver}"),
            true,
            format!("{} 个模板 / {} 件物品", to.tpl_count, to.item_count),
        ));
        let from_db = prev.as_ref().ok_or("起点库丢了")?;
        let plan = apply_file(app, profile_path, from_db, &to, opts)?;
        let had_err = plan.writes_nothing;
        steps.push(CycleStep::new(
            &format!("migrate {ver}"),
            !had_err,
            format!(
                "{} 件：R1 {} / R2 {} / 失败 {} / 补板 {} / 清零 {}",
                plan.summary.total,
                plan.summary.exact,
                plan.summary.renamed,
                plan.summary.missing,
                plan.summary.plates_added,
                plan.summary.armor_zeroed
            ),
        ));
        steps.push(CycleStep::new(
            &format!("verify {ver}"),
            plan.verified,
            format!(
                "I1 {} I2 {} I3 {} I5 {} I6 {} I7 {}",
                plan.invariants.i1_unique_ids,
                plan.invariants.i2_parent_chain,
                plan.invariants.i3_plate_slots,
                plan.invariants.i5_stacks,
                plan.invariants.i6_weapons,
                plan.invariants.i7_count
            ),
        ));
        summary.total += plan.summary.total;
        summary.exact += plan.summary.exact;
        summary.renamed += plan.summary.renamed;
        summary.missing += plan.summary.missing;
        summary.plates_added += plan.summary.plates_added;
        summary.armor_zeroed += plan.summary.armor_zeroed;
        entries.extend(plan.entries.clone());
        plates.extend(plan.plates.clone());
        if plan.writes_nothing {
            blocked = true;
            steps.push(CycleStep::new(
                &format!("stop at {ver}"),
                false,
                "这一跳没写盘，链条就停在这里，后面的版本不再灌".to_string(),
            ));
        } else {
            wrote = true;
            last_backup = plan.backup.clone();
            last_ver = Some(ver.to_string());
            prev = Some(to);
        }
    }

    // 回滚：只要写过盘，就退回第一跳之前那份
    let mut rolled_back = false;
    let mut restored_ok = false;
    let mut final_sha = sha256_hex(&original);
    match last_backup {
        Some(p) => {
            let blob = fs::read(&p).map_err(|e| format!("备份读不了，回滚失败：{e}"))?;
            write_atomic(profile_path, &blob).map_err(|e| format!("回滚写盘失败：{e}"))?;
            let back = fs::read(profile_path).map_err(|e| format!("回滚后读不回：{e}"))?;
            restored_ok = sha256_hex(&back) == sha0;
            rolled_back = true;
            final_sha = sha256_hex(&back);
            steps.push(CycleStep::new(
                "rollback",
                restored_ok,
                if restored_ok {
                    format!("已退回迁移前那份（{p}），字节与原来一致")
                } else {
                    format!("回滚后字节与原来不一致（{p}），请人工核对")
                },
            ));
            if let Some(ver) = last_ver.as_deref() {
                let db = db_at(to_root, ver)?;
                let back_val: Value =
                    serde_json::from_slice(&back).map_err(|e| format!("回滚结果解析不了：{e}"))?;
                let mut re = audit_profile(&back_val, &db, None, 0);
                // 回滚回去的是迁移前那份，它本来就有的 I6 违规不算这次的问题
                let base = re.clone();
                re.forgive_pre_existing(&base);
                steps.push(CycleStep::new(
                    "rollback verify",
                    re.all_ok(),
                    if re.all_ok() {
                        "回滚后的档仍是干净结构".to_string()
                    } else {
                        re.detail.join("；")
                    },
                ));
            }
        }
        None => {
            steps.push(CycleStep::new(
                "rollback",
                true,
                "没写过盘（没有任何一跳成功），不需要回滚".to_string(),
            ));
        }
    }

    summary.errors = entries.iter().filter(|e| e.level == "error").count();
    summary.warnings = entries.iter().filter(|e| e.level == "warn").count();
    Ok(CycleReport {
        steps,
        summary,
        entries,
        plates,
        wrote,
        rolled_back,
        restored_ok,
        final_sha,
    })
}

// ──────────────────────────────── 命令层 ────────────────────────────────

fn resolve_profile(app: &AppHandle, given: Option<String>) -> Result<PathBuf, String> {
    if let Some(p) = given.filter(|s| !s.trim().is_empty()) {
        return Ok(PathBuf::from(p));
    }
    let id = get_current_profile_id(app).ok_or("未选择当前存档")?;
    let root = profiles_dir(app).ok_or("未找到存档目录")?;
    Ok(Path::new(&root).join(format!("{id}.json")))
}

/// 只算不写：把失败清单和「会不会写」先摆出来给人看。
#[tauri::command]
pub fn migrate_preview(
    app: AppHandle,
    profile_path: Option<String>,
    from_db: String,
    to_db: String,
    opts: Option<MigrateOptions>,
) -> Result<MigratePlan, String> {
    let path = resolve_profile(&app, profile_path)?;
    crate::native::ensure_legacy_path(&app, &path)?;
    let blob = fs::read(&path).map_err(|e| format!("读不了档案 {}：{e}", path.display()))?;
    let profile: Value =
        serde_json::from_slice(&blob).map_err(|e| format!("档案不是合法 JSON：{e}"))?;
    let from = Database::load(&from_db)?;
    let to = Database::load(&to_db)?;
    let o = opts.unwrap_or_default();
    let outcome = migrate_profile(&profile, &from, &to, &o);
    Ok(MigratePlan {
        profile: path.display().to_string(),
        from_db,
        to_db,
        sha_before: sha256_hex(&blob),
        sha_after: None,
        backup: None,
        verified: false,
        writes_nothing: outcome.writes_nothing,
        summary: outcome.summary,
        entries: outcome.entries,
        plates: outcome.plates,
        invariants: outcome.invariants,
    })
}

#[tauri::command]
pub fn migrate_apply(
    app: AppHandle,
    profile_path: Option<String>,
    from_db: String,
    to_db: String,
    opts: Option<MigrateOptions>,
) -> Result<MigratePlan, String> {
    let path = resolve_profile(&app, profile_path)?;
    crate::native::ensure_legacy_path(&app, &path)?;
    let from = Database::load(&from_db)?;
    let to = Database::load(&to_db)?;
    apply_file(&app, &path, &from, &to, &opts.unwrap_or_default())
}

#[tauri::command]
pub fn migrate_undo(app: AppHandle) -> Result<MigrateUndo, String> {
    crate::native::ensure_legacy_current(&app)?;
    let up = undo_path(&app)?;
    let text = fs::read_to_string(&up).map_err(|_| "没有可撤回的迁移记录".to_string())?;
    let st: MigrateUndoState =
        serde_json::from_str(&text).map_err(|e| format!("撤回记录坏了：{e}"))?;
    let backup = st.backup.ok_or("这次迁移没留备份，撤不了")?;
    let blob = fs::read(&backup).map_err(|e| format!("备份文件读不了：{e}"))?;
    let target = PathBuf::from(&st.target);
    crate::native::ensure_legacy_path(&app, &target)?;
    let now = fs::read(&target).map_err(|e| format!("当前档案读不了：{e}"))?;
    write_atomic(&target, &blob).map_err(|e| format!("撤回写盘失败：{e}"))?;
    let back = fs::read(&target).map_err(|e| format!("撤回后读不回：{e}"))?;
    let sha = sha256_hex(&back);
    let ok = sha == sha256_hex(&blob);
    if ok {
        let _ = fs::remove_file(&up);
    }
    let _ = now;
    Ok(MigrateUndo { restored: ok, sha })
}

#[tauri::command]
pub fn migrate_chain(
    app: AppHandle,
    profile_path: Option<String>,
    from_root: String,
    from_ver: String,
    to_root: String,
    versions: Vec<String>,
    opts: Option<MigrateOptions>,
) -> Result<CycleReport, String> {
    let path = resolve_profile(&app, profile_path)?;
    crate::native::ensure_legacy_path(&app, &path)?;
    let vers: Vec<&str> = versions.iter().map(|s| s.as_str()).collect();
    run_chain(
        &app,
        &path,
        &from_root,
        &from_ver,
        &to_root,
        &vers,
        &opts.unwrap_or_default(),
    )
}

/// 迁移页打开时取默认值：目标库默认指向当前登记服务器；没登记服务器就留空让用户自己选。
#[tauri::command]
pub fn migrate_env(app: AppHandle) -> Result<MigrateEnvironment, String> {
    crate::native::ensure_legacy_current(&app)?;
    Ok(MigrateEnvironment {
        current_db: crate::character::database_dir(&app),
        current_profile: get_current_profile_id(&app),
    })
}

/// 把预览/应用/全链的报告导出成 JSON 文件，放进数据目录的 `migrate-reports/`。
/// 只写应用自己的数据目录，不碰档案。
#[tauri::command]
pub fn migrate_export_report(
    app: AppHandle,
    kind: String,
    report: Value,
) -> Result<MigrateReportExport, String> {
    crate::native::ensure_legacy_current(&app)?;
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("拿不到数据目录：{e}"))?
        .join("migrate-reports");
    let version = app.package_info().version.to_string();
    let (path, bytes) = export_report_to(
        &dir,
        &kind,
        &report,
        &version,
        Utc::now().timestamp_millis(),
    )?;
    Ok(MigrateReportExport {
        path: path.display().to_string(),
        bytes,
    })
}

// ──────────────────────────────── 测试 ────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const GUN_PARENT: &str = "5422acb9af1c889c16000029";
    static N: AtomicUsize = AtomicUsize::new(0);

    fn tmpdir(tag: &str) -> PathBuf {
        let n = N.fetch_add(1, Ordering::SeqCst);
        let d = std::env::temp_dir().join(format!("phx-migrate-{tag}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn write_db(dir: &Path, items: Value, names: &[(&str, &str)]) {
        fs::create_dir_all(dir.join("templates")).unwrap();
        fs::create_dir_all(dir.join("locales").join("global")).unwrap();
        fs::write(
            dir.join("templates").join("items.json"),
            serde_json::to_string(&items).unwrap(),
        )
        .unwrap();
        let mut loc = serde_json::Map::new();
        for (t, n) in names {
            loc.insert(format!("{t} Name"), json!(n));
        }
        fs::write(
            dir.join("locales").join("global").join("en.json"),
            serde_json::to_string(&Value::Object(loc)).unwrap(),
        )
        .unwrap();
    }

    fn old_db(dir: &Path) {
        write_db(
            dir,
            json!({
                "OLDARMOR": {"_type":"Item","_id":"OLDARMOR","_name":"6b13","_parent":"","_props":{
                    "Name":"OLDARMOR Name","Width":3,"Height":3,"armorClass":4,"MaxDurability":50,"StackMaxSize":1}},
                "OLDGUN": {"_type":"Item","_id":"OLDGUN","_name":"ak","_parent":GUN_PARENT,"_props":{
                    "Name":"OLDGUN Name","Width":5,"Height":2,"StackMaxSize":1}}
            }),
            &[("OLDARMOR", "6B13"), ("OLDGUN", "AK")],
        );
    }

    fn new_db(dir: &Path) {
        write_db(
            dir,
            json!({
                "NEWARMOR": {"_type":"Item","_id":"NEWARMOR","_name":"6b13","_parent":"","_props":{
                    "Name":"NEWARMOR Name","Width":3,"Height":3,"armorClass":0,"MaxDurability":0,"StackMaxSize":1,
                    "Slots":[
                        {"_props":{"_name":"Front_plate","filters":[{"Filter":["PLATE_OK"]}]}},
                        {"_props":{"_name":"soft_armor_front","filters":[{"Filter":["PLATE_OK"]}]}}
                    ]}},
                "NEWGUN": {"_type":"Item","_id":"NEWGUN","_name":"ak","_parent":GUN_PARENT,"_props":{
                    "Name":"NEWGUN Name","Width":5,"Height":2,"StackMaxSize":1}},
                "PLATE_OK": {"_type":"Item","_id":"PLATE_OK","_name":"plate","_parent":PARENT_HARD,"_props":{
                    "MaxDurability":40,"armorClass":4,"StackMaxSize":1}}
            }),
            &[
                ("NEWARMOR", "6B13"),
                ("NEWGUN", "AK"),
                ("PLATE_OK", "Plate"),
            ],
        );
    }

    fn armor_profile(dur: i64, max: i64) -> Value {
        json!({
            "characters": {"pmc": {"_id": "pmc1", "Inventory": {"items": [
                {"_id":"a1","_tpl":"OLDARMOR","upd":{"Durability":dur,"MaxDurability":max}},
                {"_id":"g1","_tpl":"OLDGUN"}
            ]}}}
        })
    }

    fn setup(tag: &str) -> (Database, Database, PathBuf) {
        let root = tmpdir(tag);
        let od = root.join("old");
        let nd = root.join("new");
        old_db(&od);
        new_db(&nd);
        let from = Database::load(&od.display().to_string()).unwrap();
        let to = Database::load(&nd.display().to_string()).unwrap();
        (from, to, root)
    }

    #[test]
    fn full_plate_and_rename() {
        let (from, to, _root) = setup("full");
        let out = migrate_profile(
            &armor_profile(40, 50),
            &from,
            &to,
            &MigrateOptions::default(),
        );
        assert_eq!(out.summary.renamed, 2, "护甲和枪都该走 R2 换号");
        assert_eq!(out.summary.plates_added, 2, "两个槽各补一块");
        assert!(
            !out.writes_nothing,
            "干净档不该拦写盘：{:?}",
            out.invariants.detail
        );
        assert!(out.invariants.all_ok());
        let items = out.profile.pointer(ITEMS_PTR).unwrap().as_array().unwrap();
        assert_eq!(items.len(), 4);
        let plate = items
            .iter()
            .find(|i| i["slotId"] == json!("Front_plate"))
            .expect("没补出前板");
        assert_eq!(plate["_tpl"], json!("PLATE_OK"));
        assert_eq!(plate["parentId"], json!("a1"));
        // 40/50 = 0.8 → round(40 × 0.8) = 32
        assert_eq!(plate["upd"]["Repairable"]["Durability"], json!(32));
        assert_eq!(plate["upd"]["Repairable"]["MaxDurability"], json!(40));
        // 本体耐久按策略 B 清零
        let body = items.iter().find(|i| i["_id"] == json!("a1")).unwrap();
        assert!(body["upd"].get("Durability").is_none());
    }

    #[test]
    fn dismantled_armor_gets_no_plate() {
        let (from, to, _root) = setup("dismantled");
        let out = migrate_profile(
            &armor_profile(0, 50),
            &from,
            &to,
            &MigrateOptions::default(),
        );
        assert_eq!(out.summary.plates_added, 0, "玩家自己拆的板不许补");
        let codes: Vec<&str> = out.entries.iter().map(|e| e.code.as_str()).collect();
        assert!(codes.contains(&"dismantled_by_player"), "{codes:?}");
        assert!(!out.writes_nothing);
    }

    #[test]
    fn stack_clamped_not_silent() {
        let (from, to, _root) = setup("stack");
        let mut p = armor_profile(40, 50);
        p["characters"]["pmc"]["Inventory"]["items"][1]["upd"] = json!({"StackObjectsCount": 999});
        let out = migrate_profile(&p, &from, &to, &MigrateOptions::default());
        let g = out
            .profile
            .pointer(ITEMS_PTR)
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["_id"] == json!("g1"))
            .unwrap()
            .clone();
        assert_eq!(g.pointer("/upd/StackObjectsCount"), Some(&json!(1)));
        assert!(out.entries.iter().any(|e| e.code == "stack_clamped"));
    }

    #[test]
    fn audit_catches_bad_plate_slot() {
        let (_from, to, _root) = setup("audit");
        let bad = json!({
            "characters": {"pmc": {"_id":"pmc1","Inventory":{"items":[
                {"_id":"a1","_tpl":"NEWARMOR"},
                {"_id":"p1","_tpl":"PLATE_OK","parentId":"a1","slotId":"Helmet_top"}
            ]}}}
        });
        let re = audit_profile(&bad, &to, Some(2), 0);
        assert!(!re.i3_plate_slots, "瞎编的槽名必须被抓");
    }

    #[test]
    fn audit_catches_orphan_parent() {
        let (_from, to, _root) = setup("orphan");
        let bad = json!({
            "characters": {"pmc": {"_id":"pmc1","Inventory":{"items":[
                {"_id":"p1","_tpl":"PLATE_OK","parentId":"ghost","slotId":"Front_plate"}
            ]}}}
        });
        let re = audit_profile(&bad, &to, None, 0);
        assert!(!re.i2_parent_chain);
    }

    #[test]
    fn export_report_writes_versioned_bundle() {
        let dir = std::env::temp_dir().join(format!("phx-export-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let plan =
            json!({"summary": {"total": 3, "errors": 0}, "entries": [{"code": "tpl_missing"}]});
        let (path, bytes) =
            export_report_to(&dir, "preview", &plan, "0.4.0", 1_700_000_000_000).unwrap();
        assert!(path.exists());
        assert!(bytes > 0);
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        assert!(
            name.starts_with("migrate-preview-") && name.ends_with(".json"),
            "{name}"
        );
        let text = fs::read_to_string(&path).unwrap();
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["schema"], 1);
        assert_eq!(v["kind"], "preview");
        assert_eq!(v["appVersion"], "0.4.0");
        assert_eq!(v["generatedAtMs"], 1_700_000_000_000i64);
        assert_eq!(v["report"]["summary"]["total"], 3);
        // 路径注入式类型被过滤成安全文件名
        let (p2, _) = export_report_to(&dir, "../../evil", &plan, "0.4.0", 1).unwrap();
        assert_eq!(p2.parent(), Some(dir.as_path()));
        // 空报告拒绝写
        assert!(export_report_to(&dir, "preview", &Value::Null, "0.4.0", 1).is_err());
        let _ = fs::remove_dir_all(&dir);
    }
}
