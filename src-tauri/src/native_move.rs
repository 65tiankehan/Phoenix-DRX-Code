//! SPT 5.0 原生写入 · S4 后续小步（0.5.0，实验）。
//!
//! 只把一件“固定占地的单个普通物品”在本人仓库根内搬到可证空白处：
//! - 源沿用 native_stash 的保守白名单与仓库根/无子件/正面校验，再收紧为模板
//!   `StackMaxSize == 1`、实际数量 1、不可折叠、非任务/无限物品；
//! - 仓库根的每一个直接网格子项都必须是可达且可证明固定占地的叶物品：类型有效、
//!   正整数宽高、无自带格/槽、无额外尺寸、不可折叠、r == 0、位置/叠数合法；
//!   任一坏 id、重复 id 或不可证明的阻挡物都拒绝整次操作，不跳过、不猜测；
//! - 目标必须在网格内，且与源旧矩形和所有其他阻挡矩形都不相交；
//! - 只替换源记录 `location.x/y` 两个十进制整数 token，其他字节不变；
//! - 预览纯内存；应用依次核对预览哈希、备份核验、原子写、重读复验、独立 journal；
//! - 撤回仅在当前档仍等于刚写入的哈希时恢复备份。
//!
//! “记录可证空白”不等于目标游戏运行期已验收；本模块未修改模板，也不推断未观察字段。

use crate::native_stash;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use tauri::AppHandle;

pub const FIELD: &str = "location.x/y";
/// 规则带版本号：v2 在原单件移动上开放整叠原样移动，便于夹具和审计区分历史单件契约。
pub const RULE: &str = "fixed_footprint_upright_top_level_whole_stack_to_proven_empty_v2";
const JOURNAL_PREFIX: &str = "native-move-journal-";

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MoveSource {
    pub role: String,
    pub item_id: String,
    pub template_id: String,
    pub item_name: String,
    pub width: i64,
    pub height: i64,
    pub x: i64,
    pub y: i64,
    /// 整叠原样迁移的件数；只读展示，补丁不改这个数。
    pub stack_count: i64,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MoveInventory {
    pub profile_sha256: String,
    pub field: String,
    pub rule: String,
    pub candidates: Vec<MoveSource>,
    /// 当前档案是否仍有匹配本模块 journal、写后哈希与备份的真实撤回点。
    pub undo_available: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MovePreview {
    pub role: String,
    pub item_id: String,
    pub template_id: String,
    pub item_name: String,
    pub width: i64,
    pub height: i64,
    pub from_x: i64,
    pub from_y: i64,
    pub to_x: i64,
    pub to_y: i64,
    pub stack_count: i64,
    pub field: String,
    pub before_sha256: String,
    pub after_sha256: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MoveApplyResult {
    pub preview: MovePreview,
    pub backup_path: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MoveUndoResult {
    pub role: String,
    pub item_id: String,
    pub field: String,
    pub restored_x: i64,
    pub restored_y: i64,
    pub profile_sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Journal {
    version: u32,
    target: String,
    backup: String,
    sha_before: String,
    sha_after: String,
    role: String,
    item_id: String,
    from_x: i64,
    from_y: i64,
    to_x: i64,
    to_y: i64,
    at_ms: i64,
}

#[derive(Debug)]
struct Prepared {
    preview: MovePreview,
    original: Vec<u8>,
    patched: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Rect {
    x: i64,
    y: i64,
    width: i64,
    height: i64,
}

impl Rect {
    fn overlaps(self, other: Rect) -> bool {
        self.x < other.x + other.width
            && other.x < self.x + self.width
            && self.y < other.y + other.height
            && other.y < self.y + self.height
    }
}

fn stash_error(error: String) -> String {
    match error.strip_prefix("native_stash:") {
        Some(rest) => format!("native_move:{rest}"),
        None => "native_move:inventory_shape_unknown".to_string(),
    }
}

fn gate(raw_value: &Value, db: &Path) -> Result<(), String> {
    crate::native_write::gate(raw_value, db).map_err(|_| "native_move:gate_blocked".to_string())
}

fn templates(db: &Path) -> Result<Map<String, Value>, String> {
    crate::native_write::load_templates(db).map_err(|_| "native_move:template_unusable".to_string())
}

fn board<'a>(
    raw_value: &'a Value,
    items: &Map<String, Value>,
    role: &str,
) -> Result<native_stash::Board<'a>, String> {
    native_stash::board(raw_value, items, role).map_err(stash_error)
}

fn flag_absent_or_false(props: &Map<String, Value>, key: &str) -> bool {
    matches!(props.get(key), None | Some(Value::Bool(false)))
}

fn absent_or_empty_array(props: &Map<String, Value>, key: &str) -> bool {
    match props.get(key) {
        None => true,
        Some(Value::Array(values)) => values.is_empty(),
        Some(_) => false,
    }
}

fn zero_or_absent(props: &Map<String, Value>, key: &str) -> bool {
    match props.get(key) {
        None => true,
        Some(value) => value.as_i64() == Some(0),
    }
}

fn positive_dimension(props: &Map<String, Value>, key: &str) -> Option<i64> {
    props.get(key).and_then(Value::as_i64).filter(|n| *n > 0)
}

fn fit_in_grid(rect: Rect, cells_h: i64, cells_v: i64) -> bool {
    rect.x >= 0
        && rect.y >= 0
        && rect
            .x
            .checked_add(rect.width)
            .is_some_and(|right| right <= cells_h)
        && rect
            .y
            .checked_add(rect.height)
            .is_some_and(|bottom| bottom <= cells_v)
}

/// 只读固定占地判定：容器/槽、额外尺寸、折叠倾向任一存在或形态异常都不放行。
fn fixed_footprint(props: &Map<String, Value>) -> Option<(i64, i64)> {
    if !absent_or_empty_array(props, "Grids")
        || !absent_or_empty_array(props, "Slots")
        || !flag_absent_or_false(props, "ExtraSizeForceAdd")
        || !flag_absent_or_false(props, "Foldable")
        || ![
            "ExtraSizeLeft",
            "ExtraSizeRight",
            "ExtraSizeUp",
            "ExtraSizeDown",
        ]
        .iter()
        .all(|key| zero_or_absent(props, key))
    {
        return None;
    }
    Some((
        positive_dimension(props, "Width")?,
        positive_dimension(props, "Height")?,
    ))
}

fn checked_location(item: &Value) -> Option<(i64, i64, i64)> {
    let location = item.get("location")?.as_object()?;
    if location
        .keys()
        .any(|key| !matches!(key.as_str(), "x" | "y" | "r" | "isSearched"))
    {
        return None;
    }
    if location.get("isSearched").is_some_and(|v| !v.is_boolean()) {
        return None;
    }
    Some((
        location.get("x")?.as_i64()?,
        location.get("y")?.as_i64()?,
        location.get("r")?.as_i64()?,
    ))
}

fn valid_blocker_upd(item: &Value, props: &Map<String, Value>) -> Option<()> {
    let Some(value) = item.get("upd") else {
        return Some(());
    };
    let upd = value.as_object()?;
    if upd
        .get("Folded")
        .is_some_and(|v| v.as_bool() != Some(false))
    {
        return None;
    }
    let max = match props.get("StackMaxSize") {
        None => 1,
        Some(value) => value.as_i64().filter(|n| *n >= 1)?,
    };
    if let Some(count) = upd.get("StackObjectsCount") {
        let count = count.as_i64()?;
        if !(1..=max).contains(&count) {
            return None;
        }
    }
    Some(())
}

fn extra_size(props: &Map<String, Value>, key: &str) -> Option<i64> {
    match props.get(key) {
        None => Some(0),
        Some(value) => value.as_i64().filter(|n| *n >= 0),
    }
}

/// 不确定外形只扩大阻挡矩形：模板基准边长的较大者，加上根及整个子件树声明的全部
/// ExtraSize。折向、基准边长与缺省 ForceAdd 规则可能带来的缩小/换轴均不抵消。
/// 缺失或非法的模板/尺寸字段仍返回 None，由调用方整档拒绝，不能悄悄当成空白。
fn blocker_envelope(
    board: &native_stash::Board<'_>,
    items: &Map<String, Value>,
    props: &Map<String, Value>,
    root_id: &str,
) -> Option<(i64, i64)> {
    let mut extra = 0i64;
    for key in [
        "ExtraSizeLeft",
        "ExtraSizeRight",
        "ExtraSizeUp",
        "ExtraSizeDown",
    ] {
        extra = extra.checked_add(extra_size(props, key)?)?;
    }
    let mut pending = vec![root_id];
    // 调用前已全局核对 id 唯一，因此每个后代至多入队一次、只累加一次。
    while let Some(parent_id) = pending.pop() {
        for child in board.list {
            if child.get("parentId").and_then(Value::as_str) != Some(parent_id) {
                continue;
            }
            let id = child.get("_id")?.as_str()?;
            let template_id = child.get("_tpl")?.as_str()?;
            let template = items.get(template_id)?;
            if template.get("_type").and_then(Value::as_str) != Some("Item") {
                return None;
            }
            let child_props = template.get("_props")?.as_object()?;
            positive_dimension(child_props, "Width")?;
            positive_dimension(child_props, "Height")?;
            for key in [
                "ExtraSizeLeft",
                "ExtraSizeRight",
                "ExtraSizeUp",
                "ExtraSizeDown",
            ] {
                extra = extra.checked_add(extra_size(child_props, key)?)?;
            }
            pending.push(id);
        }
    }
    let side = positive_dimension(props, "Width")?
        .max(positive_dimension(props, "Height")?)
        .checked_add(extra)?;
    Some((side, side))
}

/// 候选须是 native_stash 所收的普通仓库根叠，并再收紧为模板固定、直立、无额外占地的整叠。
/// v2 把原来的单件来源扩为整叠：数量只参与合法性核验，后续补丁不写数量或 `upd`。
fn whole_fixed_stack(found: &native_stash::Found, items: &Map<String, Value>) -> bool {
    let Some(props) = items
        .get(&found.template_id)
        .and_then(|tpl| tpl.get("_props"))
        .and_then(Value::as_object)
    else {
        return false;
    };
    // 与 native_stash 的缺省一致：没有 StackMaxSize 视为 1；显式值必须为正整数。
    let Some(max_count) = props
        .get("StackMaxSize")
        .map(|value| value.as_i64().filter(|n| *n > 0))
        .unwrap_or(Some(1))
    else {
        return false;
    };
    found.stack_count > 0
        && found.stack_count <= max_count
        && fixed_footprint(props).is_some()
        && flag_absent_or_false(props, "QuestItem")
        && flag_absent_or_false(props, "UnlimitedCount")
}

fn resolve_candidate(
    board: &native_stash::Board<'_>,
    items: &Map<String, Value>,
    locale: &Value,
    role: &str,
    item_id: &str,
) -> Result<native_stash::Found, String> {
    let found = native_stash::resolve(board, items, locale, item_id).map_err(stash_error)?;
    if !whole_fixed_stack(&found, items) {
        return Err("native_move:unsupported_item".to_string());
    }
    Ok(found)
}

/// 核对整个库存的 id；明确固定且无子件的叶用精准矩形，其余合法子项用保守超集。
/// 超集可以裁到仓库边界外，但声明为原点的基准矩形必须先在仓库内。
fn occupancy(
    board: &native_stash::Board<'_>,
    items: &Map<String, Value>,
) -> Result<Vec<(String, Rect)>, String> {
    let mut ids = HashSet::new();
    for item in board.list {
        let id = item
            .get("_id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty() && s.len() <= 128)
            .ok_or_else(|| "native_move:item_id_invalid".to_string())?;
        if !ids.insert(id) {
            return Err("native_move:item_id_ambiguous".to_string());
        }
    }
    let mut occupied = Vec::new();
    for item in board.list {
        if item.get("parentId").and_then(Value::as_str) != Some(board.stash_id) {
            continue;
        }
        let unproven = || "native_move:occupancy_unproven".to_string();
        if item.get("slotId").and_then(Value::as_str) != Some("hideout") {
            return Err(unproven());
        }
        let id = item
            .get("_id")
            .and_then(Value::as_str)
            .ok_or_else(unproven)?;
        let template_id = item
            .get("_tpl")
            .and_then(Value::as_str)
            .ok_or_else(unproven)?;
        let template = items.get(template_id).ok_or_else(unproven)?;
        if template.get("_type").and_then(Value::as_str) != Some("Item") {
            return Err(unproven());
        }
        let props = template
            .get("_props")
            .and_then(Value::as_object)
            .ok_or_else(unproven)?;
        let (base_width, base_height) = (
            positive_dimension(props, "Width").ok_or_else(unproven)?,
            positive_dimension(props, "Height").ok_or_else(unproven)?,
        );
        let has_children = board
            .list
            .iter()
            .any(|other| other.get("parentId").and_then(Value::as_str) == Some(id));
        let (x, y, r) = checked_location(item).ok_or_else(unproven)?;
        if r != 0 {
            return Err(unproven());
        }
        valid_blocker_upd(item, props).ok_or_else(unproven)?;
        let (width, height) = if !has_children && fixed_footprint(props).is_some() {
            (base_width, base_height)
        } else {
            blocker_envelope(board, items, props, id).ok_or_else(unproven)?
        };
        let base = Rect {
            x,
            y,
            width: base_width,
            height: base_height,
        };
        if !fit_in_grid(base, board.cells_h, board.cells_v) {
            return Err(unproven());
        }
        // 超集只需覆盖仓库内仍可能成为目标的格子。
        let width = width.min(board.cells_h - x);
        let height = height.min(board.cells_v - y);
        let rect = Rect {
            x,
            y,
            width,
            height,
        };
        occupied.push((id.to_string(), rect));
    }
    Ok(occupied)
}

fn inventory_loaded(
    raw: &[u8],
    raw_value: &Value,
    db: &Path,
    lang: &str,
) -> Result<MoveInventory, String> {
    gate(raw_value, db)?;
    let items = templates(db)?;
    let locale = crate::native_write::read_locale(db, lang);
    let mut candidates = Vec::new();
    for role in ["pmc", "scav"] {
        let stash = raw_value.pointer(&format!("/characters/{role}/Inventory/stash"));
        match stash {
            None | Some(Value::Null) => continue,
            Some(Value::String(id)) if !id.is_empty() && id.len() <= 128 => {}
            Some(_) => return Err("native_move:inventory_shape_unknown".to_string()),
        }
        let b = board(raw_value, &items, role)?;
        let _ = occupancy(&b, &items)?;
        for item in b.list {
            if item.get("parentId").and_then(Value::as_str) != Some(b.stash_id) {
                continue;
            }
            let Some(id) = item.get("_id").and_then(Value::as_str) else {
                continue;
            };
            let Ok(found) = native_stash::resolve(&b, &items, &locale, id) else {
                continue;
            };
            if !whole_fixed_stack(&found, &items) {
                continue;
            }
            candidates.push(MoveSource {
                role: role.to_string(),
                item_id: found.item_id,
                template_id: found.template_id,
                item_name: found.name,
                width: found.width,
                height: found.height,
                x: found.x,
                y: found.y,
                stack_count: found.stack_count,
            });
        }
    }
    Ok(MoveInventory {
        profile_sha256: crate::native_write::sha256_hex(raw),
        field: FIELD.to_string(),
        rule: RULE.to_string(),
        candidates,
        // 纯内存清单不知道应用数据目录；Tauri list 命令在锁内按目标槽实算覆盖。
        undo_available: false,
    })
}

/// 只读库存阻挡快照：复用已验收的保守占用证明，供后续按空位规划的新链读取。
/// 返回 (列数, 行数, [(x, y, 宽, 高)])；不写盘，也不改变本模块移动资格。
pub(crate) fn proven_layout(
    raw_value: &Value,
    db: &Path,
    role: &str,
) -> Result<(i64, i64, Vec<(i64, i64, i64, i64)>), String> {
    let items = templates(db)?;
    let board = board(raw_value, &items, role)?;
    let occupied = occupancy(&board, &items)?;
    Ok((
        board.cells_h,
        board.cells_v,
        occupied
            .into_iter()
            .map(|(_, rect)| (rect.x, rect.y, rect.width, rect.height))
            .collect(),
    ))
}

/// 纯内存列源：只读库/档，返回可搬源及其当前占地；目标由预览按坐标验证。
pub fn inspect_inventory(db: &Path, raw: &[u8], lang: &str) -> Result<MoveInventory, String> {
    let value = crate::native_write::decode_profile(raw)
        .map_err(|_| "native_move:profile_json_invalid".to_string())?;
    inventory_loaded(raw, &value, db, lang)
}

fn token_span(raw: &[u8], role: &str, index: usize, field: &str) -> Result<(usize, usize), String> {
    let bom = raw.starts_with(&[0xEF, 0xBB, 0xBF]) as usize * 3;
    let mut at = bom;
    let path = [
        crate::native_write::Seg::Key("characters"),
        crate::native_write::Seg::Key(role),
        crate::native_write::Seg::Key("Inventory"),
        crate::native_write::Seg::Key("items"),
        crate::native_write::Seg::Index(index),
        crate::native_write::Seg::Key("location"),
        crate::native_write::Seg::Key(field),
    ];
    crate::native_write::locate(raw, &mut at, &path)
        .map_err(|_| "native_move:profile_span_lost".to_string())
}

fn prepare(
    raw: &[u8],
    raw_value: &Value,
    db: &Path,
    role: &str,
    item_id: &str,
    to_x: i64,
    to_y: i64,
) -> Result<Prepared, String> {
    gate(raw_value, db)?;
    let items = templates(db)?;
    let locale = crate::native_write::read_locale(db, "en");
    let b = board(raw_value, &items, role)?;
    let found = resolve_candidate(&b, &items, &locale, role, item_id)?;
    let occupied = occupancy(&b, &items)?;
    if to_x == found.x && to_y == found.y {
        return Err("native_move:no_change".to_string());
    }
    let target = Rect {
        x: to_x,
        y: to_y,
        width: found.width,
        height: found.height,
    };
    if !fit_in_grid(target, b.cells_h, b.cells_v) {
        return Err("native_move:target_out_of_bounds".to_string());
    }
    for (blocker_id, rect) in &occupied {
        if target.overlaps(*rect) {
            return if blocker_id == &found.item_id {
                Err("native_move:target_overlaps_source".to_string())
            } else {
                Err("native_move:target_occupied".to_string())
            };
        }
    }
    let edits = [
        (found.index, "x", found.x, to_x),
        (found.index, "y", found.y, to_y),
    ];
    let mut spans = Vec::with_capacity(2);
    for (index, field, old, new) in edits {
        let (start, end) = token_span(raw, role, index, field)?;
        if raw.get(start..end) != Some(old.to_string().as_bytes()) {
            return Err("native_move:unsupported_scalar_encoding".to_string());
        }
        spans.push((start, end, new.to_string().into_bytes()));
    }
    spans.sort_by_key(|edit| edit.0);
    let mut patched = Vec::with_capacity(raw.len() + 4);
    let mut cursor = 0usize;
    for (start, end, token) in &spans {
        if *start < cursor || *end > raw.len() {
            return Err("native_move:profile_span_lost".to_string());
        }
        patched.extend_from_slice(&raw[cursor..*start]);
        patched.extend_from_slice(token);
        cursor = *end;
    }
    patched.extend_from_slice(&raw[cursor..]);
    // 字节层只改两个整数 token；再用整棵 JSON 精确语义核对，防定位器与解析器分歧。
    let after = crate::native_write::decode_profile(&patched)
        .map_err(|_| "native_move:profile_span_lost".to_string())?;
    let mut expected = raw_value.clone();
    *expected
        .pointer_mut(&format!(
            "/characters/{role}/Inventory/items/{}/location/x",
            found.index
        ))
        .ok_or_else(|| "native_move:profile_span_lost".to_string())? = Value::from(to_x);
    *expected
        .pointer_mut(&format!(
            "/characters/{role}/Inventory/items/{}/location/y",
            found.index
        ))
        .ok_or_else(|| "native_move:profile_span_lost".to_string())? = Value::from(to_y);
    if after != expected
        || crate::native_write::decode_profile(raw)
            .map_err(|_| "native_move:profile_json_invalid".to_string())?
            != *raw_value
    {
        return Err("native_move:profile_span_lost".to_string());
    }
    Ok(Prepared {
        preview: MovePreview {
            role: role.to_string(),
            item_id: found.item_id,
            template_id: found.template_id,
            item_name: found.name,
            width: found.width,
            height: found.height,
            from_x: found.x,
            from_y: found.y,
            to_x,
            to_y,
            stack_count: found.stack_count,
            field: FIELD.to_string(),
            before_sha256: crate::native_write::sha256_hex(raw),
            after_sha256: crate::native_write::sha256_hex(&patched),
        },
        original: raw.to_vec(),
        patched,
    })
}

/// 纯只读预览：只读库/档并在内存构造搬位字节计划，不写任何文件。
pub fn preview_in_bytes(
    db: &Path,
    raw: &[u8],
    role: &str,
    item_id: &str,
    to_x: i64,
    to_y: i64,
) -> Result<MovePreview, String> {
    let value = crate::native_write::decode_profile(raw)
        .map_err(|_| "native_move:profile_json_invalid".to_string())?;
    Ok(prepare(raw, &value, db, role, item_id, to_x, to_y)?.preview)
}

fn verify_disk(path: &Path, expected_sha: &str, preview: &MovePreview) -> bool {
    let Ok(bytes) = fs::read(path) else {
        return false;
    };
    if crate::native_write::sha256_hex(&bytes) != expected_sha {
        return false;
    }
    let Ok(value) = crate::native_write::decode_profile(&bytes) else {
        return false;
    };
    let mut hits = value
        .pointer(&format!("/characters/{}/Inventory/items", preview.role))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|item| item.get("_id").and_then(Value::as_str) == Some(preview.item_id.as_str()));
    let Some(item) = hits.next() else {
        return false;
    };
    hits.next().is_none()
        && item.get("_tpl").and_then(Value::as_str) == Some(preview.template_id.as_str())
        && item.pointer("/location/x").and_then(Value::as_i64) == Some(preview.to_x)
        && item.pointer("/location/y").and_then(Value::as_i64) == Some(preview.to_y)
}

fn journal_path(data_dir: &Path, target: &Path) -> PathBuf {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    target.to_string_lossy().hash(&mut h);
    data_dir.join(format!("{JOURNAL_PREFIX}{:016x}.json", h.finish()))
}

/// 只有 journal 目标/版本匹配、当前档仍等于本次写后版本且备份字节哈希仍吻合时才报告可撤回。
fn undo_available_for(target: &Path, data_dir: &Path) -> bool {
    let jpath = journal_path(data_dir, target);
    let Ok(jbytes) = fs::read(jpath) else {
        return false;
    };
    let Ok(journal): Result<Journal, _> = serde_json::from_slice(&jbytes) else {
        return false;
    };
    if journal.version != 1 || Path::new(&journal.target) != target {
        return false;
    }
    let Ok(current) = fs::read(target) else {
        return false;
    };
    if crate::native_write::sha256_hex(&current) != journal.sha_after {
        return false;
    }
    fs::read(&journal.backup)
        .is_ok_and(|backup| crate::native_write::sha256_hex(&backup) == journal.sha_before)
}

enum RollbackOutcome {
    Restored,
    Skipped,
    Failed,
}

/// 补偿只对自己写入且当前仍完整等于本次“写后版本”的文件执行。
/// 盘上字节被换成任何其他版本（包括写入撕裂或游戏新保存）时保留现场；失败返回 Failed，
/// 调用方必须上抛严重恢复码，不能声称原档未动。应用锁不是跨进程文件 CAS，极小检查窗口仍在。
fn rollback_if_owned<R>(
    target: &Path,
    after_sha: &str,
    original: &[u8],
    mut restore_fn: R,
) -> RollbackOutcome
where
    R: FnMut(&Path, &[u8]) -> std::io::Result<()>,
{
    let Ok(current) = fs::read(target) else {
        return RollbackOutcome::Failed;
    };
    if crate::native_write::sha256_hex(&current) != after_sha {
        return RollbackOutcome::Skipped;
    }
    if restore_fn(target, original).is_err() {
        return RollbackOutcome::Failed;
    }
    if fs::read(target).is_ok_and(|bytes| bytes == original) {
        RollbackOutcome::Restored
    } else {
        RollbackOutcome::Failed
    }
}

fn rollback_error(outcome: RollbackOutcome, ok: &str, skipped: &str, failed: &str) -> String {
    match outcome {
        RollbackOutcome::Restored => ok.to_string(),
        RollbackOutcome::Skipped => skipped.to_string(),
        RollbackOutcome::Failed => failed.to_string(),
    }
}

fn apply_at_impl<F, V, R>(
    target: &Path,
    db: &Path,
    data_dir: &Path,
    role: &str,
    item_id: &str,
    to_x: i64,
    to_y: i64,
    expected_before_sha: &str,
    mut write_fn: F,
    mut verify_fn: V,
    mut restore_fn: R,
) -> Result<MoveApplyResult, String>
where
    F: FnMut(&Path, &[u8]) -> std::io::Result<()>,
    V: FnMut(&Path, &str, &MovePreview) -> bool,
    R: FnMut(&Path, &[u8]) -> std::io::Result<()>,
{
    let raw = fs::read(target).map_err(|_| "native_move:profile_unreadable".to_string())?;
    let before = crate::native_write::sha256_hex(&raw);
    if expected_before_sha.is_empty() || before != expected_before_sha {
        return Err("native_move:profile_changed".to_string());
    }
    let raw_value = crate::native_write::decode_profile(&raw)
        .map_err(|_| "native_move:profile_json_invalid".to_string())?;
    let prepared = prepare(&raw, &raw_value, db, role, item_id, to_x, to_y)?;
    let backup = crate::native_write::backup_original(data_dir, target, &raw)
        .map_err(|_| "native_move:backup_failed".to_string())?;
    let backup_bytes =
        fs::read(&backup).map_err(|_| "native_move:backup_verify_failed".to_string())?;
    if crate::native_write::sha256_hex(&backup_bytes) != before || backup_bytes != raw {
        return Err("native_move:backup_verify_failed".to_string());
    }
    // 写入前最后复核：预览之后不允许任何 expected/current 漂移。检查与替换之间仍有
    // 跨进程 TOCTOU 窗口，应用锁不充当文件系统 CAS；失败补偿只拥有 after 时执行。
    let current = fs::read(target).map_err(|_| "native_move:profile_changed".to_string())?;
    if crate::native_write::sha256_hex(&current) != before || current != raw {
        return Err("native_move:profile_changed".to_string());
    }
    if write_fn(target, &prepared.patched).is_err() {
        if fs::read(target).is_ok_and(|bytes| bytes == prepared.original) {
            return Err("native_move:write_failed".to_string());
        }
        // Err 可能来自撕裂写、替换成功后的回报失败或外部改动；只在字节完整等于本次
        // after 时回收。撕裂/未知字节同样不是“拥有”，保留现场并上抛严重恢复告警。
        let outcome = rollback_if_owned(
            target,
            &prepared.preview.after_sha256,
            &prepared.original,
            &mut restore_fn,
        );
        return Err(rollback_error(
            outcome,
            "native_move:write_failed_rolled_back",
            "native_move:write_failed_rollback_skipped",
            "native_move:write_failed_rollback_failed",
        ));
    }
    if !verify_fn(target, &prepared.preview.after_sha256, &prepared.preview) {
        let outcome = rollback_if_owned(
            target,
            &prepared.preview.after_sha256,
            &prepared.original,
            &mut restore_fn,
        );
        return Err(rollback_error(
            outcome,
            "native_move:verify_failed_rolled_back",
            "native_move:verify_failed_rollback_skipped",
            "native_move:verify_failed_rollback_failed",
        ));
    }
    let journal = Journal {
        version: 1,
        target: target.to_string_lossy().to_string(),
        backup: backup.to_string_lossy().to_string(),
        sha_before: before,
        sha_after: prepared.preview.after_sha256.clone(),
        role: prepared.preview.role.clone(),
        item_id: prepared.preview.item_id.clone(),
        from_x: prepared.preview.from_x,
        from_y: prepared.preview.from_y,
        to_x,
        to_y,
        at_ms: chrono::Utc::now().timestamp_millis(),
    };
    let journal_bytes = match serde_json::to_vec(&journal) {
        Ok(bytes) => bytes,
        Err(_) => {
            let outcome = rollback_if_owned(
                target,
                &prepared.preview.after_sha256,
                &prepared.original,
                &mut restore_fn,
            );
            return Err(rollback_error(
                outcome,
                "native_move:journal_failed_rolled_back",
                "native_move:journal_failed_rollback_skipped",
                "native_move:journal_failed_rollback_failed",
            ));
        }
    };
    // 已知崩溃窗口：目标替换成功、journal 尚未落盘时进程退出，会保留新字节但没有撤回点；
    // list 据盘面如实返回 undo_available=false，而不是凭上次成功缓存一个假撤回按钮。
    if crate::atomic::write_atomic(&journal_path(data_dir, target), &journal_bytes).is_err() {
        let outcome = rollback_if_owned(
            target,
            &prepared.preview.after_sha256,
            &prepared.original,
            &mut restore_fn,
        );
        return Err(rollback_error(
            outcome,
            "native_move:journal_failed_rolled_back",
            "native_move:journal_failed_rollback_skipped",
            "native_move:journal_failed_rollback_failed",
        ));
    }
    Ok(MoveApplyResult {
        preview: prepared.preview,
        backup_path: backup.to_string_lossy().to_string(),
    })
}

/// 事务核心：核对预览哈希 → 备份核验 → 最后一次复核 → 原子写 → 重读复验 → 记独立撤回点。
/// 写后失败只回收仍等于本次 after 的字节；被外部改过则保留并报告严重恢复状态。
pub fn apply_at(
    target: &Path,
    db: &Path,
    data_dir: &Path,
    role: &str,
    item_id: &str,
    to_x: i64,
    to_y: i64,
    expected_before_sha: &str,
) -> Result<MoveApplyResult, String> {
    apply_at_impl(
        target,
        db,
        data_dir,
        role,
        item_id,
        to_x,
        to_y,
        expected_before_sha,
        |path, bytes| crate::atomic::write_atomic(path, bytes),
        verify_disk,
        |path, bytes| crate::atomic::write_atomic(path, bytes),
    )
}

/// 仅当当前档仍等于刚写入的哈希时恢复备份，不覆盖游戏之后保存的新进度。
pub fn undo_at(target: &Path, data_dir: &Path) -> Result<MoveUndoResult, String> {
    let jpath = journal_path(data_dir, target);
    if !jpath.is_file() {
        return Err("native_move:nothing_to_undo".to_string());
    }
    let journal_bytes = fs::read(&jpath).map_err(|_| "native_move:journal_invalid".to_string())?;
    let journal: Journal = serde_json::from_slice(&journal_bytes)
        .map_err(|_| "native_move:journal_invalid".to_string())?;
    if journal.version != 1 || Path::new(&journal.target) != target {
        return Err("native_move:journal_invalid".to_string());
    }
    let current = fs::read(target).map_err(|_| "native_move:undo_conflict".to_string())?;
    if crate::native_write::sha256_hex(&current) != journal.sha_after {
        return Err("native_move:undo_conflict".to_string());
    }
    let backup =
        fs::read(&journal.backup).map_err(|_| "native_move:backup_unavailable".to_string())?;
    if crate::native_write::sha256_hex(&backup) != journal.sha_before {
        return Err("native_move:backup_corrupt".to_string());
    }
    match rollback_if_owned(target, &journal.sha_after, &backup, |p, b| {
        crate::atomic::write_atomic(p, b)
    }) {
        RollbackOutcome::Restored => {}
        RollbackOutcome::Skipped => return Err("native_move:undo_conflict".to_string()),
        RollbackOutcome::Failed => return Err("native_move:restore_failed".to_string()),
    }
    let restored =
        fs::read(target).map_err(|_| "native_move:verify_after_restore_failed".to_string())?;
    if crate::native_write::sha256_hex(&restored) != journal.sha_before {
        return Err("native_move:verify_after_restore_failed".to_string());
    }
    let _ = fs::remove_file(&jpath);
    Ok(MoveUndoResult {
        role: journal.role,
        item_id: journal.item_id,
        field: FIELD.to_string(),
        restored_x: journal.from_x,
        restored_y: journal.from_y,
        profile_sha256: journal.sha_before,
    })
}

fn lock_op() -> Result<std::sync::MutexGuard<'static, ()>, String> {
    crate::native_write::lock_op().map_err(|_| "native_move:busy".to_string())
}

fn selected_path(app: &AppHandle, id: &str) -> Result<PathBuf, String> {
    crate::native_write::selected_path(app, id)
        .map_err(|_| "native_move:not_current_profile".to_string())
}

fn app_data(app: &AppHandle) -> Result<PathBuf, String> {
    crate::native_write::app_data(app).map_err(|_| "native_move:app_data_unavailable".to_string())
}

#[tauri::command]
pub async fn native_move_list(app: AppHandle, id: String) -> Result<MoveInventory, String> {
    let _guard = lock_op()?;
    let path = selected_path(&app, &id)?;
    let raw = fs::read(&path).map_err(|_| "native_move:profile_unreadable".to_string())?;
    let value = crate::native_write::decode_profile(&raw)
        .map_err(|_| "native_move:profile_json_invalid".to_string())?;
    let db =
        crate::native::db_root(&app).map_err(|_| "native_move:database_unavailable".to_string())?;
    let lang = crate::server::data_language(&app, Some(&value));
    let mut inventory = inventory_loaded(&raw, &value, &db, &lang)?;
    inventory.undo_available = app_data(&app)
        .ok()
        .is_some_and(|dir| undo_available_for(&path, &dir));
    Ok(inventory)
}

#[tauri::command]
pub async fn native_move_preview(
    app: AppHandle,
    id: String,
    role: String,
    item_id: String,
    to_x: i64,
    to_y: i64,
) -> Result<MovePreview, String> {
    let _guard = lock_op()?;
    let path = selected_path(&app, &id)?;
    let raw = fs::read(&path).map_err(|_| "native_move:profile_unreadable".to_string())?;
    let value = crate::native_write::decode_profile(&raw)
        .map_err(|_| "native_move:profile_json_invalid".to_string())?;
    let db =
        crate::native::db_root(&app).map_err(|_| "native_move:database_unavailable".to_string())?;
    Ok(prepare(&raw, &value, &db, &role, &item_id, to_x, to_y)?.preview)
}

#[tauri::command]
pub async fn native_move_apply(
    app: AppHandle,
    id: String,
    role: String,
    item_id: String,
    to_x: i64,
    to_y: i64,
    expected_before_sha256: String,
) -> Result<MoveApplyResult, String> {
    let _guard = lock_op()?;
    let target = selected_path(&app, &id)?;
    let db =
        crate::native::db_root(&app).map_err(|_| "native_move:database_unavailable".to_string())?;
    apply_at(
        &target,
        &db,
        &app_data(&app)?,
        &role,
        &item_id,
        to_x,
        to_y,
        &expected_before_sha256,
    )
}

#[tauri::command]
pub async fn native_move_undo(app: AppHandle, id: String) -> Result<MoveUndoResult, String> {
    let _guard = lock_op()?;
    if crate::profile::get_current_profile_id(&app).is_none() {
        return Err("native_move:nothing_to_undo".to_string());
    }
    let target = selected_path(&app, &id)?;
    undo_at(&target, &app_data(&app)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let base = std::env::var_os("TEMP")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("target/s4/tmp"));
        let dir = base.join(format!("phx-native-move-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(path: &Path, bytes: &[u8]) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, bytes).unwrap();
    }

    fn make_db(root: &Path) -> PathBuf {
        let db = root.join("db");
        let items = serde_json::json!({
            "STASH": {"_id":"STASH","_name":"The Unheard Edition stash","_parent":"root","_type":"Item","_props":{
                "Width":1,"Height":1,"Grids":[{"_name":"hideout","_props":{"cellsH":12,"cellsV":12,"isSortingTable":false}}]
            }},
            "A_TPL": {"_id":"A_TPL","_name":"item_meds_bandage_test","_parent":"root","_type":"Item","_props":{
                "Width":1,"Height":2,"StackMaxSize":3,"ExtraSizeLeft":0,"ExtraSizeRight":0,"ExtraSizeUp":0,"ExtraSizeDown":0,"ExtraSizeForceAdd":false
            }},
            "B_TPL": {"_id":"B_TPL","_name":"item_food_ration_test","_parent":"root","_type":"Item","_props":{
                "Width":1,"Height":2,"StackMaxSize":1,"ExtraSizeLeft":0,"ExtraSizeRight":0,"ExtraSizeUp":0,"ExtraSizeDown":0,"ExtraSizeForceAdd":false
            }},
            "WIDE_TPL": {"_id":"WIDE_TPL","_name":"item_food_canned_wide","_parent":"root","_type":"Item","_props":{
                "Width":2,"Height":2,"StackMaxSize":1,"ExtraSizeLeft":0,"ExtraSizeRight":0,"ExtraSizeUp":0,"ExtraSizeDown":0,"ExtraSizeForceAdd":false
            }},
            "PLAIN_TPL": {"_id":"PLAIN_TPL","_name":"item_equipment_pad_test","_parent":"root","_type":"Item","_props":{
                "Width":1,"Height":2,"StackMaxSize":1,"ExtraSizeLeft":0,"ExtraSizeRight":0,"ExtraSizeUp":0,"ExtraSizeDown":0,"ExtraSizeForceAdd":false
            }},
            "CONTAINER_TPL": {"_id":"CONTAINER_TPL","_name":"item_equipment_test_pack","_parent":"root","_type":"Item","_props":{
                "Width":2,"Height":2,"StackMaxSize":1,"Grids":[{"_name":"main","_props":{"cellsH":2,"cellsV":2}}]
            }},
            "GUN_TPL": {"_id":"GUN_TPL","_name":"weapon_test_gun","_parent":"root","_type":"Item","_props":{
                "Width":1,"Height":1,"StackMaxSize":1,"ExtraSizeLeft":1,"ExtraSizeRight":0,"ExtraSizeUp":0,"ExtraSizeDown":0,"ExtraSizeForceAdd":false
            }},
            "FOLD_TPL": {"_id":"FOLD_TPL","_name":"item_food_fold_test","_parent":"root","_type":"Item","_props":{
                "Width":1,"Height":2,"StackMaxSize":1,"Foldable":true,"ExtraSizeLeft":0,"ExtraSizeRight":0,"ExtraSizeUp":0,"ExtraSizeDown":0,"ExtraSizeForceAdd":false
            }},
            "BAD_EXTRA_TPL": {"_id":"BAD_EXTRA_TPL","_name":"item_mod_bad_extra_test","_parent":"root","_type":"Item","_props":{
                "Width":1,"Height":1,"StackMaxSize":1,"ExtraSizeLeft":0,"ExtraSizeRight":0,"ExtraSizeUp":-1,"ExtraSizeDown":0
            }}
        });
        write(
            &db.join("templates/items.json"),
            serde_json::to_string(&items).unwrap().as_bytes(),
        );
        for name in ["quests.json", "handbook.json"] {
            write(&db.join("templates").join(name), b"{}");
        }
        write(&db.join("globals.json"), b"{}");
        write(&db.join("settings.json"), b"{}");
        write(
            &db.join("locales/global/en.json"),
            br#"{"A_TPL Name":"Test bandage","B_TPL Name":"Test ration","WIDE_TPL Name":"Big ration","PLAIN_TPL Name":"Padding"}"#,
        );
        db
    }

    /// BOM、CRLF、未知字段、非 ASCII、超大整数、小数、转义键均故意混入。
    /// Scav stash 为真实保存中会出现的 null；它的悬挂子件也必须在跳过路径中不被信任。
    fn raw_profile(extra: &str) -> Vec<u8> {
        let source = r#"{
  "info": { "未知": "保留\n转义" },
  "spt": {"version": "5.0.0 - private-nick-不能外传"},
  "big": 18446744073709551615,
  "ratio": 1.25,
  "characters": {
    "pmc": {"Inventory": {"stash": "st1", "items": [
      {"_id":"st1","_tpl":"STASH"},
      {"_id":"move1","_tpl":"B_TPL","parentId":"st1","slotId":"hideout","location":{"x": 1,"y": 2,"r":0},"upd":{"Stack\u004fbjectsCount": 1,"SpawnedInSession":true}},
      {"_id":"wide1","_tpl":"WIDE_TPL","parentId":"st1","slotId":"hideout","location":{"x":0,"y":0,"r":0}},
      {"_id":"plain2","_tpl":"PLAIN_TPL","parentId":"st1","slotId":"hideout","location":{"x":4,"y":4,"r":0}},
      {"_id":"stack1","_tpl":"A_TPL","parentId":"st1","slotId":"hideout","location":{"x":6,"y":0,"r":0},"upd":{"StackObjectsCount":3}}__EXTRA__
    ]}},
    "scav": {"Inventory": {"stash": null, "items": [
      {"_id":"sc2","_tpl":"STASH"},
      {"_id":"s1","_tpl":"B_TPL","parentId":"sc2","slotId":"hideout","location":{"x":0,"y":0,"r":0}}
    ]}}
  }
}
"#;
        let text = source.replace("__EXTRA__", extra).replace('\n', "\r\n");
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice(text.as_bytes());
        bytes
    }

    fn rc(raw: &[u8]) -> String {
        crate::native_write::sha256_hex(raw)
    }

    fn preview(raw: &[u8], db: &Path, id: &str, x: i64, y: i64) -> Result<MovePreview, String> {
        preview_in_bytes(db, raw, "pmc", id, x, y)
    }

    #[test]
    fn list_returns_only_fixed_top_level_whole_stacks_and_skips_scav_null() {
        let root = scratch("list");
        let db = make_db(&root);
        let raw = raw_profile("");
        let inv = inspect_inventory(&db, &raw, "en").unwrap();
        assert_eq!(inv.field, FIELD);
        assert_eq!(inv.profile_sha256, rc(&raw));
        assert_eq!(inv.rule, RULE);
        let ids: Vec<_> = inv.candidates.iter().map(|c| c.item_id.as_str()).collect();
        assert_eq!(ids, vec!["move1", "wide1", "stack1"]);
        assert_eq!(
            (
                &inv.candidates[0].role,
                inv.candidates[0].template_id.as_str(),
                inv.candidates[0].item_name.as_str(),
                inv.candidates[0].width,
                inv.candidates[0].height,
                inv.candidates[0].x,
                inv.candidates[0].y
            ),
            (&"pmc".to_string(), "B_TPL", "Test ration", 1, 2, 1, 2)
        );
        assert_eq!((inv.candidates[1].width, inv.candidates[1].height), (2, 2));
        assert_eq!(
            (
                inv.candidates[2].template_id.as_str(),
                inv.candidates[2].width,
                inv.candidates[2].height,
                inv.candidates[2].x,
                inv.candidates[2].y
            ),
            ("A_TPL", 1, 2, 6, 0)
        );
        // 非白名单固定阻挡物可证明占地，但不是可搬源；合法多件叠已按整叠列入。
        assert!(inv.candidates.iter().all(|c| c.item_id != "plain2"));
        let json = serde_json::to_value(&inv).unwrap();
        for key in [
            "profileSha256",
            "field",
            "rule",
            "candidates",
            "undoAvailable",
        ] {
            assert!(json.get(key).is_some(), "missing {key}");
        }
        assert_eq!(json["undoAvailable"], false);
        for key in [
            "role",
            "itemId",
            "templateId",
            "itemName",
            "width",
            "height",
            "x",
            "y",
        ] {
            assert!(json["candidates"][0].get(key).is_some(), "missing {key}");
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn list_includes_scav_only_when_its_stash_is_non_null_and_rejects_bad_shapes() {
        let root = scratch("list-scav");
        let db = make_db(&root);
        let base = String::from_utf8(raw_profile("")).unwrap();
        let explicit = base.replace("\"stash\": null", "\"stash\": \"sc2\"");
        assert_ne!(explicit, base);
        let inv = inspect_inventory(&db, explicit.as_bytes(), "en").unwrap();
        let found: Vec<_> = inv
            .candidates
            .iter()
            .map(|c| (c.role.as_str(), c.item_id.as_str()))
            .collect();
        assert_eq!(
            found,
            vec![
                ("pmc", "move1"),
                ("pmc", "wide1"),
                ("pmc", "stack1"),
                ("scav", "s1")
            ]
        );
        let malformed = base.replace("\"stash\": \"st1\"", "\"stash\": 123");
        assert_eq!(
            inspect_inventory(&db, malformed.as_bytes(), "en").unwrap_err(),
            "native_move:inventory_shape_unknown"
        );
        // 有 Grids 的合法固定尺寸容器是可界复形，不再使整张列表失败；仍占其矩形。
        let sized_blocker = raw_profile(",\n      {\"_id\":\"sized_block\",\"_tpl\":\"CONTAINER_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{\"x\":8,\"y\":8,\"r\":0}}");
        assert_eq!(
            inspect_inventory(&db, &sized_blocker, "en")
                .unwrap()
                .candidates
                .len(),
            3
        );
        assert_eq!(
            preview(&sized_blocker, &db, "move1", 8, 8).unwrap_err(),
            "native_move:target_occupied"
        );
        assert_eq!(
            inspect_inventory(&db, &raw_profile(""), "en")
                .unwrap()
                .candidates
                .len(),
            3
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn preview_is_zero_write_and_patches_only_two_decimal_tokens() {
        let root = scratch("preview");
        let db = make_db(&root);
        let raw = raw_profile("");
        let target = root.join("work/profile.json");
        let data = root.join("appdata");
        write(&target, &raw);
        let entries_before: Vec<_> = fs::read_dir(&root)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        let p = preview_in_bytes(&db, &raw, "pmc", "move1", 2, 0).unwrap();
        assert_eq!((p.from_x, p.from_y, p.to_x, p.to_y), (1, 2, 2, 0));
        assert_eq!((p.width, p.height), (1, 2));
        assert_eq!(
            (
                p.item_id.as_str(),
                p.template_id.as_str(),
                p.item_name.as_str()
            ),
            ("move1", "B_TPL", "Test ration")
        );
        assert_eq!(
            (p.field.as_str(), p.before_sha256.as_str()),
            (FIELD, rc(&raw).as_str())
        );
        assert_eq!(fs::read(&target).unwrap(), raw);
        assert!(!data.exists());
        let entries_after: Vec<_> = fs::read_dir(&root)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(entries_before, entries_after);

        let (xs, xe) = token_span(&raw, "pmc", 1, "x").unwrap();
        let (ys, ye) = token_span(&raw, "pmc", 1, "y").unwrap();
        assert!(xs < xe && xe <= ys && ys < ye && ye <= raw.len());
        assert_eq!(&raw[xs..xe], b"1");
        assert_eq!(&raw[ys..ye], b"2");
        let expected = [&raw[..xs], b"2", &raw[xe..ys], b"0", &raw[ye..]].concat();
        assert_eq!(expected.len(), raw.len());
        assert_eq!(p.after_sha256, rc(&expected));
        let after = crate::native_write::decode_profile(&expected).unwrap();
        let item = &after["characters"]["pmc"]["Inventory"]["items"][1];
        assert_eq!(
            (
                item["location"]["x"].as_i64(),
                item["location"]["y"].as_i64()
            ),
            (Some(2), Some(0))
        );
        assert_eq!(item["location"]["r"].as_i64(), Some(0));
        assert_eq!(item["upd"]["StackObjectsCount"].as_i64(), Some(1));
        assert_eq!(item["upd"]["SpawnedInSession"].as_bool(), Some(true));
        assert!(String::from_utf8_lossy(&expected).contains("Stack\\u004fbjectsCount"));
        assert_eq!(after["info"]["未知"], "保留\n转义");
        assert_eq!(after["big"], serde_json::json!(18446744073709551615u64));
        assert_eq!(after["ratio"], serde_json::json!(1.25));
        assert_eq!(&expected[..3], &[0xEF, 0xBB, 0xBF]);
        assert_eq!(p.after_sha256, rc(&expected));

        // 增长为两位数时允许字节偏移和档案长度变化，但仍是同样两个 token。
        let grown = preview(&raw, &db, "move1", 10, 10).unwrap();
        let expected_grown = [&raw[..xs], b"10", &raw[xe..ys], b"10", &raw[ye..]].concat();
        assert_eq!(expected_grown.len(), raw.len() + 2);
        assert_eq!(grown.after_sha256, rc(&expected_grown));
        let after_grown = crate::native_write::decode_profile(&expected_grown).unwrap();
        assert_eq!(
            after_grown
                .pointer("/characters/pmc/Inventory/items/1/location/x")
                .and_then(Value::as_i64),
            Some(10)
        );
        assert_eq!(
            after_grown
                .pointer("/characters/pmc/Inventory/items/1/location/y")
                .and_then(Value::as_i64),
            Some(10)
        );
        assert_eq!(after_grown["info"]["未知"], "保留\n转义");
        assert!(String::from_utf8_lossy(&expected_grown).contains("Stack\\u004fbjectsCount"));

        // 非正方形源按原宽高验证，只平移，不旋转：2×2 宽物从 (0,0) 到 (2,2)。
        let wide = preview_in_bytes(&db, &raw, "pmc", "wide1", 2, 2).unwrap();
        assert_eq!(
            (
                wide.width,
                wide.height,
                wide.from_x,
                wide.from_y,
                wide.to_x,
                wide.to_y
            ),
            (2, 2, 0, 0, 2, 2)
        );
        let json = serde_json::to_value(&p).unwrap();
        for key in [
            "role",
            "itemId",
            "templateId",
            "itemName",
            "width",
            "height",
            "fromX",
            "fromY",
            "toX",
            "toY",
            "field",
            "beforeSha256",
            "afterSha256",
        ] {
            assert!(json.get(key).is_some(), "missing {key}");
        }
        assert!(fs::read(&target).unwrap() == raw);
        assert!(!data.exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn preview_rejects_bad_role_bounds_source_overlap_and_other_occupants() {
        let root = scratch("geometry");
        let db = make_db(&root);
        let raw = raw_profile("");
        let err = |id: &str, x: i64, y: i64| preview(&raw, &db, id, x, y).unwrap_err();
        assert_eq!(
            preview_in_bytes(&db, &raw, "both", "move1", 2, 0).unwrap_err(),
            "native_move:bad_role"
        );
        assert_eq!(err("ghost", 2, 0), "native_move:item_not_found");
        for (x, y) in [
            (12, 0),
            (11, 11),
            (-1, 0),
            (0, -1),
            (i64::MAX, 0),
            (0, i64::MAX),
        ] {
            assert_eq!(
                err("move1", x, y),
                "native_move:target_out_of_bounds",
                "move1 -> ({x},{y})"
            );
        }
        assert_eq!(err("wide1", 11, 2), "native_move:target_out_of_bounds");
        assert_eq!(err("move1", 1, 2), "native_move:no_change");
        assert_eq!(err("move1", 1, 3), "native_move:target_overlaps_source");
        assert_eq!(err("move1", 0, 0), "native_move:target_occupied"); // wide1
        assert_eq!(err("move1", 4, 4), "native_move:target_occupied"); // 固定但非白名单的普通阻挡物
        assert_eq!(err("move1", 6, 0), "native_move:target_occupied"); // 合法叠放三件的阻挡物
                                                                       // 贴边但不相交可用，尤其目标紧邻源旧位置底边。
        assert!(preview(&raw, &db, "move1", 1, 4).is_ok());
        assert!(preview(&raw, &db, "move1", 7, 10).is_ok());
        let bad_ver = String::from_utf8_lossy(&raw).replace("5.0.0", "4.1.6");
        assert_eq!(
            preview(bad_ver.as_bytes(), &db, "move1", 2, 0).unwrap_err(),
            "native_move:gate_blocked"
        );
        assert_eq!(
            preview(b"not-json", &db, "move1", 2, 0).unwrap_err(),
            "native_move:profile_json_invalid"
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn whitelist_contract_rejects_uncertain_sources_and_admits_valid_stacks() {
        let root = scratch("candidate-rules");
        let db = make_db(&root);
        let extra = ",\n      {\"_id\":\"stack_single\",\"_tpl\":\"A_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{\"x\":8,\"y\":8,\"r\":0},\"upd\":{\"StackObjectsCount\":1}},\
                     \n      {\"_id\":\"overfull\",\"_tpl\":\"B_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{\"x\":9,\"y\":8,\"r\":0},\"upd\":{\"StackObjectsCount\":2}},\
                     \n      {\"_id\":\"fold\",\"_tpl\":\"FOLD_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{\"x\":9,\"y\":8,\"r\":0}},\
                     \n      {\"_id\":\"box\",\"_tpl\":\"CONTAINER_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{\"x\":8,\"y\":8,\"r\":0}},\
                     \n      {\"_id\":\"gun\",\"_tpl\":\"GUN_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{\"x\":9,\"y\":8,\"r\":0}},\
                     \n      {\"_id\":\"rot_src\",\"_tpl\":\"B_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{\"x\":9,\"y\":8,\"r\":1}},\
                     \n      {\"_id\":\"out_src\",\"_tpl\":\"B_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{\"x\":11,\"y\":11,\"r\":0}},\
                     \n      {\"_id\":\"mom\",\"_tpl\":\"B_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{\"x\":9,\"y\":8,\"r\":0}},\
                     \n      {\"_id\":\"kid\",\"_tpl\":\"A_TPL\",\"parentId\":\"mom\",\"slotId\":\"mod_muzzle\"},\
                     \n      {\"_id\":\"odd_upd\",\"_tpl\":\"B_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{\"x\":9,\"y\":8,\"r\":0},\"upd\":{\"Unknown\":1}},\
                     \n      {\"_id\":\"no_tpl\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{\"x\":9,\"y\":8,\"r\":0}}";
        let raw = raw_profile(extra);
        for (id, expected) in [
            // v2 接受合法叠源；本组合档里的另一件超上限叠使占用整体不可证，仍不写。
            ("stack_single", "native_move:occupancy_unproven"),
            ("overfull", "native_move:unsupported_item"),
            ("fold", "native_move:unsupported_item"),
            ("box", "native_move:unsupported_item"),
            ("gun", "native_move:unsupported_item"),
            ("rot_src", "native_move:unsupported_rotation"),
            ("out_src", "native_move:layout_invalid"),
            ("mom", "native_move:has_children"),
            ("kid", "native_move:not_top_level"),
            ("odd_upd", "native_move:unsupported_item"),
            ("no_tpl", "native_move:unsupported_item"),
            ("", "native_move:item_id_invalid"),
        ] {
            assert_eq!(
                preview(&raw, &db, id, 2, 0).unwrap_err(),
                expected,
                "source {id}"
            );
        }
        let too_long = "i".repeat(129);
        assert_eq!(
            preview(&raw, &db, &too_long, 2, 0).unwrap_err(),
            "native_move:item_id_invalid"
        );
        // 可叠模板里的合法单件也按整叠处理；不会因为它暂时只有一件而漏掉。
        let stack_one = raw_profile(",\n      {\"_id\":\"stack_single\",\"_tpl\":\"A_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{\"x\":8,\"y\":8,\"r\":0},\"upd\":{\"StackObjectsCount\":1}}");
        let inv = inspect_inventory(&db, &stack_one, "en").unwrap();
        assert_eq!(
            inv.candidates
                .iter()
                .map(|c| c.item_id.as_str())
                .collect::<Vec<_>>(),
            vec!["move1", "wide1", "stack1", "stack_single"]
        );
        let p = preview(&stack_one, &db, "stack_single", 2, 0).unwrap();
        assert_eq!((p.from_x, p.from_y, p.to_x, p.to_y), (8, 8, 2, 0));
        assert_eq!(p.stack_count, 1);
        // 合法但非白名单的固定叶仍可作为阻挡物；目标不得覆盖它。
        let plain_extra = raw_profile(",\n      {\"_id\":\"pad\",\"_tpl\":\"PLAIN_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{\"x\":8,\"y\":8,\"r\":0}}");
        assert_eq!(
            preview(&plain_extra, &db, "pad", 2, 0).unwrap_err(),
            "native_move:unsupported_item"
        );
        assert_eq!(
            preview(&plain_extra, &db, "move1", 8, 8).unwrap_err(),
            "native_move:target_occupied"
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn whole_stack_v2_moves_only_location_and_preserves_quantity_across_apply_and_undo() {
        let root = scratch("whole-stack-v2");
        let db = make_db(&root);
        let raw = raw_profile("");
        let raw_hash = rc(&raw);
        let target = root.join("work/profile.json");
        let data = root.join("appdata");
        write(&target, &raw);

        let inv = inspect_inventory(&db, &raw, "en").unwrap();
        let listed = inv
            .candidates
            .iter()
            .find(|c| c.item_id == "stack1")
            .expect("legal multi-unit stack must be listed");
        assert_eq!(
            (
                listed.template_id.as_str(),
                listed.width,
                listed.height,
                listed.x,
                listed.y,
                listed.stack_count
            ),
            ("A_TPL", 1, 2, 6, 0, 3)
        );

        // 预览只在内存计算，目标与既有备份都保持原样。
        let p = preview(&raw, &db, "stack1", 4, 0).unwrap();
        assert_eq!((p.from_x, p.from_y, p.to_x, p.to_y), (6, 0, 4, 0));
        assert_eq!((p.width, p.height), (1, 2));
        assert_eq!(p.stack_count, 3);
        assert_eq!(p.item_id, "stack1");
        assert_eq!(p.template_id, "A_TPL");
        assert_eq!(p.item_name, "Test bandage");
        assert_eq!(p.field, FIELD);
        assert_eq!(p.before_sha256, raw_hash);
        assert_eq!(fs::read(&target).unwrap(), raw);
        assert!(!root.join("appdata").exists());

        // 整树比对：除源记录的 location.x/y 外，id、模板、parent/slot、堆叠数量、
        // 转义、未知域与其他所有记录逐值不变；不写 upd，也不新增/删除记录。
        let value = crate::native_write::decode_profile(&raw).unwrap();
        let prepared = prepare(&raw, &value, &db, "pmc", "stack1", 4, 0).unwrap();
        assert_eq!(prepared.preview, p);
        let mut expected = value.clone();
        let items = expected
            .pointer_mut("/characters/pmc/Inventory/items")
            .unwrap()
            .as_array_mut()
            .unwrap();
        let source = items
            .iter_mut()
            .find(|it| it.get("_id").and_then(Value::as_str) == Some("stack1"))
            .unwrap();
        let upd_before = source.get("upd").cloned().unwrap();
        source["location"]["x"] = Value::from(4);
        source["location"]["y"] = Value::from(0);
        let after = crate::native_write::decode_profile(&prepared.patched).unwrap();
        assert_eq!(after, expected);
        let moved = after["characters"]["pmc"]["Inventory"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|it| it["_id"] == "stack1")
            .unwrap();
        assert_eq!(moved["upd"], upd_before);
        assert_eq!(moved["upd"]["StackObjectsCount"], 3);
        assert_eq!(
            after["characters"]["pmc"]["Inventory"]["items"]
                .as_array()
                .unwrap()
                .len(),
            value["characters"]["pmc"]["Inventory"]["items"]
                .as_array()
                .unwrap()
                .len()
        );
        assert_eq!(
            prepared
                .patched
                .iter()
                .zip(&raw)
                .filter(|(a, b)| a != b)
                .count(),
            1,
            "only the x token digit changes in this fixture"
        );

        let applied =
            apply_at(&target, &db, &data, "pmc", "stack1", 4, 0, &p.before_sha256).unwrap();
        assert_eq!(applied.preview, p);
        assert_eq!(applied.preview.after_sha256, rc(&prepared.patched));
        assert_eq!(fs::read(&target).unwrap(), prepared.patched);
        let backup = PathBuf::from(&applied.backup_path);
        assert_eq!(fs::read(&backup).unwrap(), raw);
        assert!(journal_path(&data, &target).is_file());
        let mounted = crate::native_write::decode_profile(&fs::read(&target).unwrap()).unwrap();
        let moved = mounted["characters"]["pmc"]["Inventory"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|it| it["_id"] == "stack1")
            .unwrap();
        assert_eq!(
            (mounted["characters"]["pmc"]["Inventory"]["items"]
                .as_array()
                .unwrap()
                .len()),
            5
        );
        assert_eq!(moved["location"], serde_json::json!({"x":4,"y":0,"r":0}));
        assert_eq!(moved["upd"], upd_before);

        let undone = undo_at(&target, &data).unwrap();
        assert_eq!(
            (
                undone.role.as_str(),
                undone.item_id.as_str(),
                undone.field.as_str(),
                undone.restored_x,
                undone.restored_y
            ),
            ("pmc", "stack1", FIELD, 6, 0)
        );
        assert_eq!(undone.profile_sha256, raw_hash);
        assert_eq!(fs::read(&target).unwrap(), raw);
        assert_eq!(fs::read(&backup).unwrap(), raw);
        assert!(!journal_path(&data, &target).exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn whole_stack_v2_contract_rejects_bad_counts_and_uncertain_templates() {
        let root = scratch("whole-stack-v2-reject");
        let db = make_db(&root);
        let entry = |id: &str, tpl: &str, upd: &str, loc: &str| {
            format!(
                ",\n      {{\"_id\":\"{id}\",\"_tpl\":\"{tpl}\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{loc}{upd}}}"
            )
        };
        // 合法源（数量 3/3）本身可搬；非法数量、非整数、超上限、非可叠模板仍拒绝。
        let raw = raw_profile(&format!(
            "{}\n{}",
            entry(
                "good_stack",
                "A_TPL",
                ",\"upd\":{\"StackObjectsCount\":3,\"SpawnedInSession\":true}",
                "{\"x\":8,\"y\":8,\"r\":0}"
            ),
            entry(
                "bad_zero",
                "A_TPL",
                ",\"upd\":{\"StackObjectsCount\":0}",
                "{\"x\":9,\"y\":8,\"r\":0}"
            )
        ));
        // 任一非法库存成员使整张库存的占用/资格不可证；先验证合法环境下正例。
        assert_eq!(
            preview(&raw, &db, "good_stack", 4, 0).unwrap_err(),
            "native_move:occupancy_unproven"
        );
        let good_only = raw_profile(&entry(
            "good_stack",
            "A_TPL",
            ",\"upd\":{\"StackObjectsCount\":3,\"SpawnedInSession\":true}",
            "{\"x\":8,\"y\":8,\"r\":0}",
        ));
        let prepared = prepare(
            &good_only,
            &crate::native_write::decode_profile(&good_only).unwrap(),
            &db,
            "pmc",
            "good_stack",
            4,
            0,
        )
        .unwrap();
        let after = crate::native_write::decode_profile(&prepared.patched).unwrap();
        let moved = after["characters"]["pmc"]["Inventory"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|it| it["_id"] == "good_stack")
            .unwrap();
        assert_eq!(moved["location"], serde_json::json!({"x":4,"y":0,"r":0}));
        assert_eq!(
            moved["upd"],
            serde_json::json!({"StackObjectsCount":3,"SpawnedInSession":true})
        );
        assert_eq!(
            preview(&good_only, &db, "good_stack", 0, 0).unwrap_err(),
            "native_move:target_occupied"
        );
        assert_eq!(
            preview(&good_only, &db, "good_stack", 8, 7).unwrap_err(),
            "native_move:target_overlaps_source"
        );
        for (id, upd) in [
            ("zero", ",\"upd\":{\"StackObjectsCount\":0}"),
            ("negative", ",\"upd\":{\"StackObjectsCount\":-1}"),
            ("overflow", ",\"upd\":{\"StackObjectsCount\":4}"),
            ("string_count", ",\"upd\":{\"StackObjectsCount\":\"3\"}"),
            ("fraction", ",\"upd\":{\"StackObjectsCount\":3.0}"),
            (
                "unknown_upd",
                ",\"upd\":{\"StackObjectsCount\":2,\"Extra\":1}",
            ),
            (
                "sis_string",
                ",\"upd\":{\"StackObjectsCount\":2,\"SpawnedInSession\":\"false\"}",
            ),
        ] {
            let one = raw_profile(&entry(id, "A_TPL", upd, "{\"x\":8,\"y\":8,\"r\":0}"));
            assert_eq!(
                preview(&one, &db, id, 4, 0).unwrap_err(),
                "native_move:unsupported_item",
                "{id}"
            );
        }
        for (id, tpl) in [
            ("fold", "FOLD_TPL"),
            ("container", "CONTAINER_TPL"),
            ("gun", "GUN_TPL"),
            ("plain", "PLAIN_TPL"),
            ("bad_extra", "BAD_EXTRA_TPL"),
        ] {
            let one = raw_profile(&entry(
                id,
                tpl,
                ",\"upd\":{\"StackObjectsCount\":2}",
                "{\"x\":8,\"y\":8,\"r\":0}",
            ));
            assert_eq!(
                preview(&one, &db, id, 4, 0).unwrap_err(),
                "native_move:unsupported_item",
                "{id}"
            );
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn conservative_envelopes_block_uncertain_items_but_malformed_truth_still_rejects() {
        let root = scratch("blockers");
        let db = make_db(&root);
        let at = |tpl: &str, tail: &str| {
            raw_profile(&format!(
                ",\n      {{\"_id\":\"block_extra\",\"_tpl\":\"{tpl}\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{{\"x\":8,\"y\":8,\"r\":0}}{tail}}}"
            ))
        };
        // 合法但外形不确定：折向1×2取2×2；枪1×1+额外1取2×2；容器2×2；带子件也可界。
        for raw in [
            at("FOLD_TPL", ""),
            at("GUN_TPL", ""),
            at("CONTAINER_TPL", ""),
        ] {
            assert_eq!(
                inspect_inventory(&db, &raw, "en").unwrap().candidates.len(),
                3
            );
        }
        let plain_single = at(
            "B_TPL",
            ",\"upd\":{\"StackObjectsCount\":1},\"ignored\":false",
        );
        assert_eq!(
            inspect_inventory(&db, &plain_single, "en")
                .unwrap()
                .candidates
                .len(),
            4
        );
        for raw in [
            at("FOLD_TPL", ""),
            at("GUN_TPL", ""),
            at("CONTAINER_TPL", ""),
        ] {
            assert_eq!(
                preview(&raw, &db, "move1", 9, 9).unwrap_err(),
                "native_move:target_occupied"
            );
            assert!(preview(&raw, &db, "move1", 11, 8).is_ok());
        }
        for (tpl, upd, child) in [
            ("B_TPL", ",\"upd\":{\"StackObjectsCount\":1}", "A_TPL"),
            ("B_TPL", ",\"upd\":{\"StackObjectsCount\":1}", "GUN_TPL"),
        ] {
            let raw = raw_profile(&format!(
                ",\n      {{\"_id\":\"block_extra\",\"_tpl\":\"{tpl}\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{{\"x\":8,\"y\":8,\"r\":0}}{upd}}},\
                 \n      {{\"_id\":\"block_child\",\"_tpl\":\"{child}\",\"parentId\":\"block_extra\",\"slotId\":\"mod_muzzle\"}}"
            ));
            assert_eq!(
                inspect_inventory(&db, &raw, "en").unwrap().candidates.len(),
                3
            );
            assert_eq!(
                preview(&raw, &db, "move1", 8, 8).unwrap_err(),
                "native_move:target_occupied"
            );
        }
        // 两代子件 ExtraLeft 各1：基准1×2的圆包为4×4，覆盖(11,11)但不吞掉全仓。
        let nested = raw_profile(
            ",\n      {\"_id\":\"block_extra\",\"_tpl\":\"PLAIN_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{\"x\":8,\"y\":8,\"r\":0}},\
             \n      {\"_id\":\"block_child\",\"_tpl\":\"GUN_TPL\",\"parentId\":\"block_extra\",\"slotId\":\"mod_stock\"},\
             \n      {\"_id\":\"block_grandchild\",\"_tpl\":\"GUN_TPL\",\"parentId\":\"block_child\",\"slotId\":\"mod_stock\"}",
        );
        assert_eq!(
            inspect_inventory(&db, &nested, "en")
                .unwrap()
                .candidates
                .len(),
            3
        );
        assert_eq!(
            preview(&nested, &db, "move1", 9, 10).unwrap_err(),
            "native_move:target_occupied"
        );
        assert!(preview(&nested, &db, "move1", 5, 8).is_ok());

        let base = ",\n      {\"_id\":\"block_extra\",\"_tpl\":\"B_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{\"x\":8,\"y\":8,\"r\":0}";
        for extra in [
            ",\n      {\"_id\":\"block_extra\",\"_tpl\":\"B_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{\"x\":8,\"y\":8,\"r\":1}}".to_string(),
            ",\n      {\"_id\":\"block_extra\",\"_tpl\":\"NO_SUCH_TEMPLATE\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{\"x\":8,\"y\":8,\"r\":0}}".to_string(),
            ",\n      {\"_id\":\"block_extra\",\"_tpl\":\"B_TPL\",\"parentId\":\"st1\",\"slotId\":\"main\",\"location\":{\"x\":8,\"y\":8,\"r\":0}}".to_string(),
            ",\n      {\"_id\":\"block_extra\",\"_tpl\":\"B_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\"}".to_string(),
            ",\n      {\"_id\":\"block_extra\",\"_tpl\":\"B_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{\"x\":\"8\",\"y\":8,\"r\":0}}".to_string(),
            ",\n      {\"_id\":\"block_extra\",\"_tpl\":\"B_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{\"x\":8,\"y\":8,\"r\":0.0}}".to_string(),
            ",\n      {\"_id\":\"block_extra\",\"_tpl\":\"B_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{\"x\":8,\"y\":8,\"r\":0,\"isSearched\":\"no\"}}".to_string(),
            ",\n      {\"_id\":\"block_extra\",\"_tpl\":\"B_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{\"x\":8,\"y\":8,\"r\":0,\"extra\":true}}".to_string(),
            ",\n      {\"_id\":\"block_extra\",\"_tpl\":\"B_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{\"x\":8,\"y\":8,\"r\":0},\"upd\":{\"Folded\":true}}".to_string(),
            ",\n      {\"_id\":\"block_extra\",\"_tpl\":\"B_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{\"x\":8,\"y\":8,\"r\":0},\"upd\":{\"StackObjectsCount\":2}}".to_string(),
            ",\n      {\"_id\":\"block_extra\",\"_tpl\":\"B_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{\"x\":8,\"y\":8,\"r\":0},\"upd\":\"bad\"}".to_string(),
            format!("{base},\"upd\":{{\"StackObjectsCount\":1}}}},\n      {{\"_id\":\"block_child\",\"_tpl\":\"NO_SUCH_TEMPLATE\",\"parentId\":\"block_extra\",\"slotId\":\"mod_muzzle\"}}"),
            format!("{base},\"upd\":{{\"StackObjectsCount\":1}}}},\n      {{\"_id\":\"block_child\",\"_tpl\":\"BAD_EXTRA_TPL\",\"parentId\":\"block_extra\",\"slotId\":\"mod_muzzle\"}}"),
            ",\n      {\"_id\":\"block_extra\",\"_tpl\":\"B_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{\"x\":12,\"y\":8,\"r\":0}}".to_string(),
        ] {
            let raw = raw_profile(&extra);
            assert_eq!(preview(&raw, &db, "move1", 2, 0).unwrap_err(), "native_move:occupancy_unproven", "extra {extra}");
            assert_eq!(inspect_inventory(&db, &raw, "en").unwrap_err(), "native_move:occupancy_unproven");
        }
        // isSearched 为布尔值的普通精确阻挡物仍占其真实矩形。
        let valid_flag = raw_profile(",\n      {\"_id\":\"block_extra\",\"_tpl\":\"B_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{\"x\":8,\"y\":8,\"r\":0,\"isSearched\":false}}");
        assert_eq!(
            preview(&valid_flag, &db, "move1", 8, 9).unwrap_err(),
            "native_move:target_occupied"
        );
        assert!(preview(&valid_flag, &db, "move1", 9, 8).is_ok());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn missing_empty_oversized_duplicate_ids_reject_instead_of_skipping() {
        let root = scratch("ids");
        let db = make_db(&root);
        for extra in [
            ",\n      {\"_id\":\"move1\",\"_tpl\":\"B_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{\"x\":8,\"y\":8,\"r\":0}}".to_string(),
            ",\n      {\"_tpl\":\"B_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{\"x\":8,\"y\":8,\"r\":0}}".to_string(),
            ",\n      {\"_id\":\"\",\"_tpl\":\"B_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{\"x\":8,\"y\":8,\"r\":0}}".to_string(),
            ",\n      {\"_id\":42,\"_tpl\":\"B_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{\"x\":8,\"y\":8,\"r\":0}}".to_string(),
            format!(",\n      {{\"_id\":\"{}\",\"_tpl\":\"B_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{{\"x\":8,\"y\":8,\"r\":0}}}}", "x".repeat(129)),
        ] {
            let raw = raw_profile(&extra);
            let expected = if extra.contains("\"move1\",\"_tpl\":\"B_TPL\"") {
                "native_move:item_id_ambiguous"
            } else {
                "native_move:item_id_invalid"
            };
            assert_eq!(preview(&raw, &db, "move1", 2, 0).unwrap_err(), expected);
            assert_eq!(inspect_inventory(&db, &raw, "en").unwrap_err(), expected);
        }
        // 重复可以来自非候选、非网格条目；不得因 id 集合局部看起来正常而放行。
        let dup_nested = raw_profile(",\n      {\"_id\":\"wide1\",\"_tpl\":\"A_TPL\",\"parentId\":\"stack1\",\"slotId\":\"mod_muzzle\"}");
        assert_eq!(
            preview(&dup_nested, &db, "move1", 2, 0).unwrap_err(),
            "native_move:item_id_ambiguous"
        );
        assert_eq!(
            inspect_inventory(&db, &dup_nested, "en").unwrap_err(),
            "native_move:item_id_ambiguous"
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn apply_then_undo_is_byte_exact_and_retains_the_original_backup() {
        let root = scratch("roundtrip");
        let db = make_db(&root);
        let raw = raw_profile("");
        let target = root.join("work/profile.json");
        let data = root.join("work/appdata");
        write(&target, &raw);
        let p = preview(&raw, &db, "move1", 10, 10).unwrap();
        let done = apply_at(
            &target,
            &db,
            &data,
            "pmc",
            "move1",
            10,
            10,
            &p.before_sha256,
        )
        .unwrap();
        assert_eq!(done.preview, p);
        let after = fs::read(&target).unwrap();
        assert_eq!(rc(&after), p.after_sha256);
        assert_eq!(after.len(), raw.len() + 2);
        assert_eq!(fs::read(&done.backup_path).unwrap(), raw);
        let journal = journal_path(&data, &target);
        assert!(journal.is_file());
        assert!(undo_available_for(&target, &data));
        let stored: Value = serde_json::from_slice(&fs::read(&journal).unwrap()).unwrap();
        assert_eq!(stored["version"], 1);
        assert_eq!(stored["shaBefore"], p.before_sha256);
        assert_eq!(stored["shaAfter"], p.after_sha256);
        assert_eq!(
            (stored["fromX"].as_i64(), stored["fromY"].as_i64()),
            (Some(1), Some(2))
        );
        assert_eq!(
            (stored["toX"].as_i64(), stored["toY"].as_i64()),
            (Some(10), Some(10))
        );
        let json = serde_json::to_value(&done).unwrap();
        assert!(json.get("preview").is_some() && json.get("backupPath").is_some());
        let undone = undo_at(&target, &data).unwrap();
        assert_eq!(
            (
                &undone.role,
                &undone.item_id,
                &undone.field,
                undone.restored_x,
                undone.restored_y,
                &undone.profile_sha256
            ),
            (
                &"pmc".to_string(),
                &"move1".to_string(),
                &FIELD.to_string(),
                1,
                2,
                &p.before_sha256
            )
        );
        assert_eq!(fs::read(&target).unwrap(), raw);
        assert!(!journal.exists());
        assert!(!undo_available_for(&target, &data));
        assert_eq!(fs::read(&done.backup_path).unwrap(), raw);
        assert_eq!(
            undo_at(&target, &data).unwrap_err(),
            "native_move:nothing_to_undo"
        );
        let undo_json = serde_json::to_value(&undone).unwrap();
        assert!(undo_json.get("restoredX").is_some() && undo_json.get("profileSha256").is_some());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn stale_hash_or_invalid_plan_is_rejected_before_backup_or_profile_write() {
        let root = scratch("stale");
        let db = make_db(&root);
        let raw = raw_profile("");
        let target = root.join("profile.json");
        let data = root.join("appdata");
        write(&target, &raw);
        assert_eq!(
            apply_at(&target, &db, &data, "pmc", "move1", 2, 0, &"0".repeat(64)).unwrap_err(),
            "native_move:profile_changed"
        );
        assert_eq!(
            apply_at(&target, &db, &data, "pmc", "move1", 2, 0, "").unwrap_err(),
            "native_move:profile_changed"
        );
        let before = rc(&raw);
        assert_eq!(
            apply_at(&target, &db, &data, "pmc", "move1", 0, 0, &before).unwrap_err(),
            "native_move:target_occupied"
        );
        assert_eq!(fs::read(&target).unwrap(), raw);
        assert!(!data.exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn backup_failure_and_writer_failures_only_restore_owned_bytes_without_journal() {
        let root = scratch("write-fails");
        let db = make_db(&root);
        let raw = raw_profile("");
        let before = rc(&raw);
        let target = root.join("profile.json");
        write(&target, &raw);
        let not_a_dir = root.join("appdata-is-file");
        write(&not_a_dir, b"x");
        assert_eq!(
            apply_at(&target, &db, &not_a_dir, "pmc", "move1", 2, 0, &before).unwrap_err(),
            "native_move:backup_failed"
        );
        assert_eq!(fs::read(&target).unwrap(), raw);
        let data = root.join("appdata");
        let err = apply_at_impl(
            &target,
            &db,
            &data,
            "pmc",
            "move1",
            2,
            0,
            &before,
            |_, _| Err(std::io::Error::other("injected")),
            |_, _, _| true,
            |p, b| crate::atomic::write_atomic(p, b),
        )
        .unwrap_err();
        assert_eq!(err, "native_move:write_failed");
        assert_eq!(fs::read(&target).unwrap(), raw);
        assert!(!journal_path(&data, &target).exists());
        // 撕裂写不等于本次 after：补偿不拥有它，保留现场并由调用方显示严重恢复告警。
        let err = apply_at_impl(
            &target,
            &db,
            &data,
            "pmc",
            "move1",
            2,
            0,
            &before,
            |path, _| {
                crate::atomic::write_atomic(path, b"torn-write")?;
                Err(std::io::Error::other("injected after torn write"))
            },
            |_, _, _| true,
            |p, b| crate::atomic::write_atomic(p, b),
        )
        .unwrap_err();
        assert_eq!(err, "native_move:write_failed_rollback_skipped");
        assert_eq!(fs::read(&target).unwrap(), b"torn-write");
        assert!(!journal_path(&data, &target).exists());
        // 写者已经完整落盘本次 after 后才报错时，文件仍归本次操作所有，可安全还原。
        write(&target, &raw);
        let err = apply_at_impl(
            &target,
            &db,
            &data,
            "pmc",
            "move1",
            2,
            0,
            &before,
            |path, bytes| {
                crate::atomic::write_atomic(path, bytes)?;
                Err(std::io::Error::other("injected after owned write"))
            },
            |_, _, _| true,
            |p, b| crate::atomic::write_atomic(p, b),
        )
        .unwrap_err();
        assert_eq!(err, "native_move:write_failed_rolled_back");
        assert_eq!(fs::read(&target).unwrap(), raw);
        assert!(!journal_path(&data, &target).exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn failed_readback_reverification_rolls_back_exact_original_without_journal() {
        let root = scratch("verifyfail");
        let db = make_db(&root);
        let raw = raw_profile("");
        let target = root.join("profile.json");
        let data = root.join("appdata");
        write(&target, &raw);
        let mut calls = 0;
        let err = apply_at_impl(
            &target,
            &db,
            &data,
            "pmc",
            "move1",
            2,
            0,
            &rc(&raw),
            |path, bytes| {
                calls += 1;
                crate::atomic::write_atomic(path, bytes)
            },
            |_, _, _| false,
            |p, b| crate::atomic::write_atomic(p, b),
        )
        .unwrap_err();
        assert_eq!(err, "native_move:verify_failed_rolled_back");
        assert_eq!(calls, 1);
        assert_eq!(fs::read(&target).unwrap(), raw);
        assert!(!journal_path(&data, &target).exists());
        assert!(data.join("backups").is_dir());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn verify_failure_preserves_bytes_when_owner_no_longer_matches() {
        let root = scratch("verifyskip");
        let db = make_db(&root);
        let raw = raw_profile("");
        let target = root.join("profile.json");
        let data = root.join("appdata");
        write(&target, &raw);
        let err = apply_at_impl(
            &target,
            &db,
            &data,
            "pmc",
            "move1",
            2,
            0,
            &rc(&raw),
            |path, bytes| {
                let mut bad = bytes.to_vec();
                bad.push(b' ');
                crate::atomic::write_atomic(path, &bad)
            },
            |_, _, _| false,
            |p, b| crate::atomic::write_atomic(p, b),
        )
        .unwrap_err();
        assert_eq!(err, "native_move:verify_failed_rollback_skipped");
        let kept = fs::read(&target).unwrap();
        assert_ne!(kept, raw);
        assert!(kept.ends_with(b" "));
        assert!(!journal_path(&data, &target).exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn rollback_failure_is_reported_without_claiming_original_is_back() {
        let root = scratch("rollbackfailed");
        let db = make_db(&root);
        let raw = raw_profile("");
        let target = root.join("profile.json");
        let data = root.join("appdata");
        write(&target, &raw);
        let p = preview(&raw, &db, "move1", 2, 0).unwrap();
        let err = apply_at_impl(
            &target,
            &db,
            &data,
            "pmc",
            "move1",
            2,
            0,
            &rc(&raw),
            |path, bytes| crate::atomic::write_atomic(path, bytes),
            |_, _, _| false,
            |_, _| Err(std::io::Error::other("injected rollback failure")),
        )
        .unwrap_err();
        assert_eq!(err, "native_move:verify_failed_rollback_failed");
        assert_eq!(rc(&fs::read(&target).unwrap()), p.after_sha256);
        assert!(!journal_path(&data, &target).exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn journal_failure_never_overwrites_external_progress() {
        let root = scratch("journalskip");
        let db = make_db(&root);
        let raw = raw_profile("");
        let target = root.join("profile.json");
        let data = root.join("appdata");
        write(&target, &raw);
        // 目标槽被目录占住使 journal 落盘失败；复验回调模拟随后盘面出现外部新进度。
        fs::create_dir_all(journal_path(&data, &target)).unwrap();
        let err = apply_at_impl(
            &target,
            &db,
            &data,
            "pmc",
            "move1",
            2,
            0,
            &rc(&raw),
            |path, bytes| crate::atomic::write_atomic(path, bytes),
            |path, _, _| {
                crate::atomic::write_atomic(path, b"external-save").unwrap();
                true
            },
            |p, b| crate::atomic::write_atomic(p, b),
        )
        .unwrap_err();
        assert_eq!(err, "native_move:journal_failed_rollback_skipped");
        assert_eq!(fs::read(&target).unwrap(), b"external-save");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn failed_journal_write_rolls_back_exact_original() {
        let root = scratch("journalfail");
        let db = make_db(&root);
        let raw = raw_profile("");
        let target = root.join("profile.json");
        let data = root.join("appdata");
        write(&target, &raw);
        fs::create_dir_all(journal_path(&data, &target)).unwrap();
        assert_eq!(
            apply_at(&target, &db, &data, "pmc", "move1", 2, 0, &rc(&raw)).unwrap_err(),
            "native_move:journal_failed_rolled_back"
        );
        assert_eq!(fs::read(&target).unwrap(), raw);
        assert!(journal_path(&data, &target).is_dir());
        assert!(!undo_available_for(&target, &data));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn undo_refuses_later_changes_corrupt_missing_backup_or_foreign_journal_without_overwrite() {
        let root = scratch("undoconflict");
        let db = make_db(&root);
        let raw = raw_profile("");
        let target = root.join("profile.json");
        let data = root.join("appdata");
        write(&target, &raw);
        let done = apply_at(&target, &db, &data, "pmc", "move1", 2, 0, &rc(&raw)).unwrap();
        let saved = fs::read(&target).unwrap();
        let journal = journal_path(&data, &target);
        let mut later = saved.clone();
        later.extend_from_slice(b"\r\n");
        write(&target, &later);
        assert_eq!(
            undo_at(&target, &data).unwrap_err(),
            "native_move:undo_conflict"
        );
        assert_eq!(fs::read(&target).unwrap(), later);
        assert!(journal.is_file());
        assert!(!undo_available_for(&target, &data));
        assert_eq!(fs::read(&done.backup_path).unwrap(), raw);
        // 即使后续变化只有一个字节，也保持游戏保存结果和撤回点原样。
        later.push(b' ');
        write(&target, &later);
        assert_eq!(
            undo_at(&target, &data).unwrap_err(),
            "native_move:undo_conflict"
        );
        assert_eq!(fs::read(&target).unwrap(), later);
        write(&target, &saved);
        assert!(undo_available_for(&target, &data));
        let backup = PathBuf::from(&done.backup_path);
        let good_backup = fs::read(&backup).unwrap();
        write(&backup, b"tampered");
        assert_eq!(
            undo_at(&target, &data).unwrap_err(),
            "native_move:backup_corrupt"
        );
        assert_eq!(fs::read(&target).unwrap(), saved);
        assert!(journal.is_file());
        assert!(!undo_available_for(&target, &data));
        fs::remove_file(&backup).unwrap();
        assert_eq!(
            undo_at(&target, &data).unwrap_err(),
            "native_move:backup_unavailable"
        );
        assert_eq!(fs::read(&target).unwrap(), saved);
        write(&backup, &good_backup);
        // 指向别的档案的 journal 不得操作当前档。
        let foreign_target = root.join("other.json");
        write(&foreign_target, &saved);
        let mut foreign: Value = serde_json::from_slice(&fs::read(&journal).unwrap()).unwrap();
        foreign["target"] = Value::String(foreign_target.to_string_lossy().to_string());
        write(&journal, &serde_json::to_vec(&foreign).unwrap());
        assert_eq!(
            undo_at(&target, &data).unwrap_err(),
            "native_move:journal_invalid"
        );
        assert_eq!(fs::read(&target).unwrap(), saved);
        assert_eq!(fs::read(&foreign_target).unwrap(), saved);
        write(&journal, b"not-json");
        assert_eq!(
            undo_at(&target, &data).unwrap_err(),
            "native_move:journal_invalid"
        );
        assert_eq!(fs::read(&target).unwrap(), saved);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn undo_points_are_isolated_per_profile_target() {
        let root = scratch("undo-isolation");
        let db = make_db(&root);
        let raw = raw_profile("");
        let target_a = root.join("work/profile-a.json");
        let target_b = root.join("work/profile-b.json");
        let data = root.join("work/appdata");
        write(&target_a, &raw);
        write(&target_b, &raw);
        assert!(!undo_available_for(&target_a, &data));
        let p = preview(&raw, &db, "move1", 10, 10).unwrap();
        apply_at(&target_a, &db, &data, "pmc", "move1", 10, 10, &rc(&raw)).unwrap();
        assert!(undo_available_for(&target_a, &data));
        apply_at(&target_b, &db, &data, "pmc", "move1", 10, 10, &rc(&raw)).unwrap();
        assert!(undo_available_for(&target_a, &data));
        assert!(undo_available_for(&target_b, &data));
        let ja = journal_path(&data, &target_a);
        let jb = journal_path(&data, &target_b);
        assert_ne!(ja, jb);
        assert!(ja.is_file() && jb.is_file());
        let after_a = fs::read(&target_a).unwrap();
        let after_b = fs::read(&target_b).unwrap();
        assert_eq!(rc(&after_a), p.after_sha256);
        assert_eq!(after_b, after_a);
        // B 后续产生新进度时，只让 B 的可撤回状态失效，不碰 A 的撤回点。
        write(&target_b, b"profile-b-later-save");
        assert!(undo_available_for(&target_a, &data));
        assert!(!undo_available_for(&target_b, &data));
        write(&target_b, &after_b);
        assert!(undo_available_for(&target_b, &data));
        undo_at(&target_a, &data).unwrap();
        assert_eq!(fs::read(&target_a).unwrap(), raw);
        assert_eq!(fs::read(&target_b).unwrap(), after_b);
        assert!(!ja.exists() && jb.is_file());
        assert!(!undo_available_for(&target_a, &data));
        assert!(undo_available_for(&target_b, &data));
        undo_at(&target_b, &data).unwrap();
        assert_eq!(fs::read(&target_b).unwrap(), raw);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    #[ignore = "本机脱敏保存副本回归：用环境变量提供副本与数据库路径，仅读内存"]
    fn local_spt5_saved_copy_lists_complex_blockers_conservatively() {
        let profile = PathBuf::from(
            std::env::var_os("PHX_NATIVE_MOVE_FIXTURE").expect("provide local fixture path"),
        );
        let db = PathBuf::from(
            std::env::var_os("PHX_NATIVE_MOVE_DB").expect("provide local template root"),
        );
        let raw = fs::read(profile).unwrap();
        let inv = inspect_inventory(&db, &raw, "en").unwrap();
        eprintln!("local fixture: {} move sources", inv.candidates.len());
        assert!(inv.candidates.len() > 0);
        let source = inv
            .candidates
            .iter()
            .find(|c| c.x == 9 && c.y == 29 && c.width == 1 && c.height == 2)
            .expect("known single source still listed beside complex blockers");
        // (0,51) 是保守包围盒模型下未覆盖的格；预览仍只读，不触碰样本。
        let p = preview_in_bytes(&db, &raw, &source.role, &source.item_id, 0, 51).unwrap();
        assert_eq!((p.from_x, p.from_y, p.to_x, p.to_y), (9, 29, 0, 51));
        assert_eq!(p.before_sha256, rc(&raw));
    }
}
