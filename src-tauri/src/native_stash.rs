//! SPT 5.0 原生写入 · S4 第一小步（0.5.0，实验）。
//!
//! 这里仍不是通用仓库编辑器。第一条物品写入只做“等占地换位”：
//! - 两件都必须是仓库根（`Inventory.stash`）的直接子项，`slotId == "hideout"`，且没有子件；
//! - 只收保守白名单里的固定占地面包/医疗/饮品/钱/弹药族，且 `upd` 只允许叠数和战局标记；
//! - 两件占地必须完全相同、都未旋转（SPT5 真档的 `location.r == 0`），互换坐标不会改变占用格集合；
//! - 不碰数量、模板、`parentId`、`slotId`、`upd` 或 `r`，只改两条记录的 `location.x/y` 整数 token；
//! - 预览纯算；应用先备份原字节并核对、原子写、重读语义复验；撤回只换回刚写的那一版。
//!
//! 这样故意绕开“模板 Width/Height 能否代表带配件武器/容器运行时占地”的未知：本次根本不改复杂件，
//! 也不向未知空格放置。向空格单件移动、旋转、拆分/合并、嵌套装备留给后续小步，各自再验收。

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use tauri::AppHandle;

pub const FIELD: &str = "location.x/y";
const JOURNAL_PREFIX: &str = "native-stash-journal-";

/// 只放模板名族确定、占地不随配件变化、实际档里已验证存在的普通民用品。
pub(crate) const ELIGIBLE_PREFIXES: &[&str] = &[
    "item_meds_",
    "item_food_",
    "item_drink_",
    "item_money_",
    "patron_",
];

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StashCandidate {
    pub role: String,
    pub item_id: String,
    pub template_id: String,
    pub item_name: String,
    pub width: i64,
    pub height: i64,
    pub x: i64,
    pub y: i64,
    pub stack_count: i64,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StashInventory {
    pub profile_sha256: String,
    pub field: String,
    pub rule: String,
    pub candidates: Vec<StashCandidate>,
    /// 当前档案是否仍有匹配本模块 journal、写后哈希与备份的真实撤回点。
    pub undo_available: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StashSwapPreview {
    pub role: String,
    pub item_a: String,
    pub item_b: String,
    pub template_id_a: String,
    pub template_id_b: String,
    pub item_name_a: String,
    pub item_name_b: String,
    pub width: i64,
    pub height: i64,
    pub a_from_x: i64,
    pub a_from_y: i64,
    pub a_to_x: i64,
    pub a_to_y: i64,
    pub b_from_x: i64,
    pub b_from_y: i64,
    pub b_to_x: i64,
    pub b_to_y: i64,
    pub field: String,
    pub before_sha256: String,
    pub after_sha256: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StashApplyResult {
    pub preview: StashSwapPreview,
    pub backup_path: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StashUndoResult {
    pub role: String,
    pub item_a: String,
    pub item_b: String,
    pub field: String,
    pub restored_a_x: i64,
    pub restored_a_y: i64,
    pub restored_b_x: i64,
    pub restored_b_y: i64,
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
    item_a: String,
    item_b: String,
    a_from_x: i64,
    a_from_y: i64,
    a_to_x: i64,
    a_to_y: i64,
    b_from_x: i64,
    b_from_y: i64,
    at_ms: i64,
}

#[derive(Debug)]
struct Prepared {
    preview: StashSwapPreview,
    original: Vec<u8>,
    patched: Vec<u8>,
}

#[derive(Debug)]
pub(crate) struct Board<'a> {
    pub(crate) list: &'a Vec<Value>,
    pub(crate) stash_id: &'a str,
    pub(crate) cells_h: i64,
    pub(crate) cells_v: i64,
}

#[derive(Debug)]
pub(crate) struct Found {
    pub(crate) index: usize,
    pub(crate) item_id: String,
    pub(crate) template_id: String,
    pub(crate) name: String,
    pub(crate) width: i64,
    pub(crate) height: i64,
    pub(crate) x: i64,
    pub(crate) y: i64,
    pub(crate) stack_count: i64,
}

fn gate(raw_value: &Value, db: &Path) -> Result<(), String> {
    crate::native_write::gate(raw_value, db).map_err(|_| "native_stash:gate_blocked".to_string())
}

fn templates(db: &Path) -> Result<serde_json::Map<String, Value>, String> {
    crate::native_write::load_templates(db)
        .map_err(|_| "native_stash:template_unusable".to_string())
}

pub(crate) fn board<'a>(
    raw_value: &'a Value,
    items: &serde_json::Map<String, Value>,
    role: &str,
) -> Result<Board<'a>, String> {
    if !matches!(role, "pmc" | "scav") {
        return Err("native_stash:bad_role".to_string());
    }
    let inv = raw_value
        .pointer(&format!("/characters/{}/Inventory", role))
        .and_then(Value::as_object)
        .ok_or_else(|| "native_stash:inventory_shape_unknown".to_string())?;
    let stash_id = inv
        .get("stash")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.len() <= 128)
        .ok_or_else(|| "native_stash:inventory_shape_unknown".to_string())?;
    let list = inv
        .get("items")
        .and_then(Value::as_array)
        .ok_or_else(|| "native_stash:inventory_shape_unknown".to_string())?;
    let mut roots = list
        .iter()
        .filter(|it| it.get("_id").and_then(Value::as_str) == Some(stash_id));
    let root = roots
        .next()
        .ok_or_else(|| "native_stash:stash_shape_unknown".to_string())?;
    if roots.next().is_some() || root.get("parentId").is_some() {
        return Err("native_stash:stash_shape_unknown".to_string());
    }
    let tpl = root
        .get("_tpl")
        .and_then(Value::as_str)
        .and_then(|id| items.get(id))
        .ok_or_else(|| "native_stash:stash_shape_unknown".to_string())?;
    if tpl.get("_type").and_then(Value::as_str) != Some("Item") {
        return Err("native_stash:stash_shape_unknown".to_string());
    }
    let grids = tpl
        .pointer("/_props/Grids")
        .and_then(Value::as_array)
        .ok_or_else(|| "native_stash:stash_shape_unknown".to_string())?;
    let mut found = grids
        .iter()
        .filter(|g| g.get("_name").and_then(Value::as_str) == Some("hideout"));
    let grid = found
        .next()
        .ok_or_else(|| "native_stash:stash_shape_unknown".to_string())?;
    if found.next().is_some() {
        return Err("native_stash:stash_shape_unknown".to_string());
    }
    let cells_h = grid.pointer("/_props/cellsH").and_then(Value::as_i64);
    let cells_v = grid.pointer("/_props/cellsV").and_then(Value::as_i64);
    let (Some(cells_h), Some(cells_v)) = (cells_h, cells_v) else {
        return Err("native_stash:stash_shape_unknown".to_string());
    };
    if !(1..=1000).contains(&cells_h)
        || !(1..=1000).contains(&cells_v)
        || cells_h * cells_v > 1_000_000
    {
        return Err("native_stash:stash_shape_unknown".to_string());
    }
    Ok(Board {
        list,
        stash_id,
        cells_h,
        cells_v,
    })
}

pub(crate) fn resolve(
    board: &Board<'_>,
    items: &serde_json::Map<String, Value>,
    locale: &Value,
    item_id: &str,
) -> Result<Found, String> {
    if item_id.is_empty() || item_id.len() > 128 {
        return Err("native_stash:item_id_invalid".to_string());
    }
    let mut hits = board
        .list
        .iter()
        .enumerate()
        .filter(|(_, it)| it.get("_id").and_then(Value::as_str) == Some(item_id));
    let (index, it) = hits
        .next()
        .ok_or_else(|| "native_stash:item_not_found".to_string())?;
    if hits.next().is_some() {
        return Err("native_stash:item_id_ambiguous".to_string());
    }
    let tpl_id = it
        .get("_tpl")
        .and_then(Value::as_str)
        .ok_or_else(|| "native_stash:unsupported_item".to_string())?;
    let tpl = items
        .get(tpl_id)
        .ok_or_else(|| "native_stash:unsupported_item".to_string())?;
    let props = tpl
        .get("_props")
        .and_then(Value::as_object)
        .ok_or_else(|| "native_stash:unsupported_item".to_string())?;
    let tpl_name = tpl
        .get("_name")
        .and_then(Value::as_str)
        .ok_or_else(|| "native_stash:unsupported_item".to_string())?;
    let eligible_family = ELIGIBLE_PREFIXES.iter().any(|p| tpl_name.starts_with(p));
    let no_own_grid = props
        .get("Grids")
        .and_then(Value::as_array)
        .is_none_or(|g| g.is_empty())
        && props
            .get("Slots")
            .and_then(Value::as_array)
            .is_none_or(|s| s.is_empty());
    if tpl.get("_type").and_then(Value::as_str) != Some("Item") || !eligible_family || !no_own_grid
    {
        return Err("native_stash:unsupported_item".to_string());
    }
    // 固定占地：模板里声明了额外尺寸或可折叠倾向的，宁可暂时排除。
    let fixed_extra = [
        "ExtraSizeLeft",
        "ExtraSizeRight",
        "ExtraSizeUp",
        "ExtraSizeDown",
    ]
    .iter()
    .all(|k| props.get(*k).is_none_or(|v| v.as_i64() == Some(0)));
    if !fixed_extra
        || props
            .get("ExtraSizeForceAdd")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    {
        return Err("native_stash:unsupported_item".to_string());
    }
    let width = props
        .get("Width")
        .and_then(Value::as_i64)
        .filter(|n| *n > 0);
    let height = props
        .get("Height")
        .and_then(Value::as_i64)
        .filter(|n| *n > 0);
    let (Some(width), Some(height)) = (width, height) else {
        return Err("native_stash:unsupported_item".to_string());
    };
    // 必须是仓库根实例的直接“网格子项”，不能是装备槽件或容器内物品。
    if it.get("parentId").and_then(Value::as_str) != Some(board.stash_id)
        || it.get("slotId").and_then(Value::as_str) != Some("hideout")
    {
        return Err("native_stash:not_top_level".to_string());
    }
    // 第一小步不收任何有子件的记录（枪、改装容器、带插件的物件）。
    if board
        .list
        .iter()
        .any(|o| o.get("parentId").and_then(Value::as_str) == Some(item_id))
    {
        return Err("native_stash:has_children".to_string());
    }
    let mut stack_count = 1_i64;
    if let Some(upd) = it.get("upd") {
        let obj = upd
            .as_object()
            .ok_or_else(|| "native_stash:unsupported_item".to_string())?;
        if obj
            .keys()
            .any(|k| !matches!(k.as_str(), "StackObjectsCount" | "SpawnedInSession"))
        {
            return Err("native_stash:unsupported_item".to_string());
        }
        if let Some(v) = obj.get("SpawnedInSession") {
            if !v.is_boolean() {
                return Err("native_stash:unsupported_item".to_string());
            }
        }
        if let Some(v) = obj.get("StackObjectsCount") {
            let n = v
                .as_i64()
                .filter(|n| *n > 0)
                .ok_or_else(|| "native_stash:unsupported_item".to_string())?;
            let max = props
                .get("StackMaxSize")
                .and_then(Value::as_i64)
                .unwrap_or(1);
            if n > max {
                return Err("native_stash:unsupported_item".to_string());
            }
            stack_count = n;
        }
    }
    let loc = it
        .get("location")
        .and_then(Value::as_object)
        .ok_or_else(|| "native_stash:unsupported_item".to_string())?;
    let (Some(x), Some(y), Some(r)) = (
        loc.get("x").and_then(Value::as_i64),
        loc.get("y").and_then(Value::as_i64),
        loc.get("r").and_then(Value::as_i64),
    ) else {
        return Err("native_stash:unsupported_item".to_string());
    };
    if r != 0 {
        return Err("native_stash:unsupported_rotation".to_string());
    }
    if x < 0 || y < 0 || x + width > board.cells_h || y + height > board.cells_v {
        return Err("native_stash:layout_invalid".to_string());
    }
    Ok(Found {
        index,
        item_id: item_id.to_string(),
        template_id: tpl_id.to_string(),
        name: crate::native_write::display_name(items, locale, tpl_id),
        width,
        height,
        x,
        y,
        stack_count,
    })
}

fn inventory_loaded(
    raw: &[u8],
    raw_value: &Value,
    db: &Path,
    lang: &str,
) -> Result<StashInventory, String> {
    gate(raw_value, db)?;
    let items = templates(db)?;
    let locale = crate::native_write::read_locale(db, lang);
    let mut candidates = Vec::new();
    for role in ["pmc", "scav"] {
        // 目标 5.0.0 的真实服务端存档里，未启用仓库的角色（常见为 Scav）的
        // Inventory.stash 就是 null。该角色没有可换位仓库，不是整份存档异常。
        let has_stash = raw_value
            .pointer(&format!("/characters/{role}/Inventory/stash"))
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty());
        if !has_stash {
            continue;
        }
        let b = board(raw_value, &items, role)?;
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for it in b.list {
            if let Some(id) = it.get("_id").and_then(Value::as_str) {
                *counts.entry(id).or_default() += 1;
            }
        }
        for it in b.list {
            let Some(id) = it.get("_id").and_then(Value::as_str) else {
                continue;
            };
            if counts.get(id).copied() != Some(1) {
                continue;
            }
            let Ok(f) = resolve(&b, &items, &locale, id) else {
                continue;
            };
            candidates.push(StashCandidate {
                role: role.to_string(),
                item_id: f.item_id,
                template_id: f.template_id,
                item_name: f.name,
                width: f.width,
                height: f.height,
                x: f.x,
                y: f.y,
                stack_count: f.stack_count,
            });
        }
    }
    Ok(StashInventory {
        profile_sha256: crate::native_write::sha256_hex(raw),
        field: FIELD.to_string(),
        rule: "same_footprint_swap_fixed_family_no_children_upright_v1".to_string(),
        candidates,
        // 纯内存清单不知道应用数据目录；Tauri list 命令在锁内按目标槽实算覆盖。
        undo_available: false,
    })
}

/// 纯内存列候选：不碰文件系统。
pub fn inspect_inventory(db: &Path, raw: &[u8], lang: &str) -> Result<StashInventory, String> {
    let v = crate::native_write::decode_profile(raw)
        .map_err(|_| "native_stash:profile_json_invalid".to_string())?;
    inventory_loaded(raw, &v, db, lang)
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
        .map_err(|_| "native_stash:profile_span_lost".to_string())
}

fn prepare(
    raw: &[u8],
    raw_value: &Value,
    db: &Path,
    role: &str,
    item_a: &str,
    item_b: &str,
) -> Result<Prepared, String> {
    gate(raw_value, db)?;
    let items = templates(db)?;
    let locale = crate::native_write::read_locale(db, "en");
    let b = board(raw_value, &items, role)?;
    let a = resolve(&b, &items, &locale, item_a)?;
    let c = resolve(&b, &items, &locale, item_b)?;
    if a.item_id == c.item_id {
        return Err("native_stash:no_change".to_string());
    }
    if a.width != c.width || a.height != c.height {
        return Err("native_stash:footprint_mismatch".to_string());
    }
    if a.x == c.x && a.y == c.y {
        return Err("native_stash:no_change".to_string());
    }
    let edits = [
        (a.index, "x", a.x, c.x),
        (a.index, "y", a.y, c.y),
        (c.index, "x", c.x, a.x),
        (c.index, "y", c.y, a.y),
    ];
    let mut spans = Vec::with_capacity(4);
    for (index, field, old, new) in edits {
        let (start, end) = token_span(raw, role, index, field)?;
        if raw.get(start..end) != Some(old.to_string().as_bytes()) {
            return Err("native_stash:unsupported_scalar_encoding".to_string());
        }
        spans.push((start, end, new.to_string().into_bytes()));
    }
    spans.sort_by_key(|e| e.0);
    let mut patched = Vec::with_capacity(raw.len() + 8);
    let mut cursor = 0usize;
    for (start, end, token) in &spans {
        if *start < cursor || *end > raw.len() {
            return Err("native_stash:profile_span_lost".to_string());
        }
        patched.extend_from_slice(&raw[cursor..*start]);
        patched.extend_from_slice(token);
        cursor = *end;
    }
    patched.extend_from_slice(&raw[cursor..]);
    // 字节层只换四个整数 token；再做整棵 JSON 语义等价核对，防定位器与解析器分歧。
    let after = crate::native_write::decode_profile(&patched)
        .map_err(|_| "native_stash:profile_span_lost".to_string())?;
    let mut expected = raw_value.clone();
    let a_ptr = format!("/characters/{}/Inventory/items/{}/location", role, a.index);
    let c_ptr = format!("/characters/{}/Inventory/items/{}/location", role, c.index);
    *expected
        .pointer_mut(&format!("{}/x", a_ptr))
        .ok_or_else(|| "native_stash:profile_span_lost".to_string())? = Value::from(c.x);
    *expected
        .pointer_mut(&format!("{}/y", a_ptr))
        .ok_or_else(|| "native_stash:profile_span_lost".to_string())? = Value::from(c.y);
    *expected
        .pointer_mut(&format!("{}/x", c_ptr))
        .ok_or_else(|| "native_stash:profile_span_lost".to_string())? = Value::from(a.x);
    *expected
        .pointer_mut(&format!("{}/y", c_ptr))
        .ok_or_else(|| "native_stash:profile_span_lost".to_string())? = Value::from(a.y);
    if after != expected
        || crate::native_write::decode_profile(raw)
            .map_err(|_| "native_stash:profile_json_invalid".to_string())?
            != *raw_value
    {
        return Err("native_stash:profile_span_lost".to_string());
    }
    Ok(Prepared {
        preview: StashSwapPreview {
            role: role.to_string(),
            item_a: a.item_id,
            item_b: c.item_id,
            template_id_a: a.template_id,
            template_id_b: c.template_id,
            item_name_a: a.name,
            item_name_b: c.name,
            width: a.width,
            height: a.height,
            a_from_x: a.x,
            a_from_y: a.y,
            a_to_x: c.x,
            a_to_y: c.y,
            b_from_x: c.x,
            b_from_y: c.y,
            b_to_x: a.x,
            b_to_y: a.y,
            field: FIELD.to_string(),
            before_sha256: crate::native_write::sha256_hex(raw),
            after_sha256: crate::native_write::sha256_hex(&patched),
        },
        original: raw.to_vec(),
        patched,
    })
}

/// 纯只读预览：只读库/档并在内存构造字节计划，不写任何文件。
pub fn preview_in_bytes(
    db: &Path,
    raw: &[u8],
    role: &str,
    item_a: &str,
    item_b: &str,
) -> Result<StashSwapPreview, String> {
    let v = crate::native_write::decode_profile(raw)
        .map_err(|_| "native_stash:profile_json_invalid".to_string())?;
    Ok(prepare(raw, &v, db, role, item_a, item_b)?.preview)
}

fn verify_disk(path: &Path, expected_sha: &str, p: &StashSwapPreview) -> bool {
    let Ok(bytes) = fs::read(path) else {
        return false;
    };
    if crate::native_write::sha256_hex(&bytes) != expected_sha {
        return false;
    }
    let Ok(v) = crate::native_write::decode_profile(&bytes) else {
        return false;
    };
    let loc = |id: &str| -> Option<(i64, i64)> {
        v.pointer(&format!("/characters/{}/Inventory/items", p.role))?
            .as_array()?
            .iter()
            .find(|it| it.get("_id").and_then(Value::as_str) == Some(id))
            .map(|it| {
                (
                    it.pointer("/location/x")
                        .and_then(Value::as_i64)
                        .unwrap_or(-1),
                    it.pointer("/location/y")
                        .and_then(Value::as_i64)
                        .unwrap_or(-1),
                )
            })
    };
    loc(&p.item_a) == Some((p.a_to_x, p.a_to_y)) && loc(&p.item_b) == Some((p.b_to_x, p.b_to_y))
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
    let Ok(j): Result<Journal, _> = serde_json::from_slice(&jbytes) else {
        return false;
    };
    if j.version != 1 || Path::new(&j.target) != target {
        return false;
    }
    let Ok(current) = fs::read(target) else {
        return false;
    };
    if crate::native_write::sha256_hex(&current) != j.sha_after {
        return false;
    }
    fs::read(&j.backup).is_ok_and(|b| crate::native_write::sha256_hex(&b) == j.sha_before)
}

enum RollbackOutcome {
    Restored,
    Skipped,
    Failed,
}

/// 补偿只对自己写入且当前仍完整等于本次“写后版本”的文件执行。
/// 盘上字节被换成任何其他版本（包括游戏新保存）时保留现场，不拿旧备份覆盖。
/// 调用方串行锁只约束本应用内命令，不是跨进程文件 CAS；替换前仍存在极小检查窗口。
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
    if fs::read(target).is_ok_and(|b| b == original) {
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
    item_a: &str,
    item_b: &str,
    expected_before_sha: &str,
    mut write_fn: F,
    mut verify_fn: V,
    mut restore_fn: R,
) -> Result<StashApplyResult, String>
where
    F: FnMut(&Path, &[u8]) -> std::io::Result<()>,
    V: FnMut(&Path, &str, &StashSwapPreview) -> bool,
    R: FnMut(&Path, &[u8]) -> std::io::Result<()>,
{
    let raw = fs::read(target).map_err(|_| "native_stash:profile_unreadable".to_string())?;
    let before = crate::native_write::sha256_hex(&raw);
    if expected_before_sha.is_empty() || before != expected_before_sha {
        return Err("native_stash:profile_changed".to_string());
    }
    let raw_value = crate::native_write::decode_profile(&raw)
        .map_err(|_| "native_stash:profile_json_invalid".to_string())?;
    let p = prepare(&raw, &raw_value, db, role, item_a, item_b)?;
    let backup = crate::native_write::backup_original(data_dir, target, &raw)
        .map_err(|_| "native_stash:backup_failed".to_string())?;
    let backup_bytes =
        fs::read(&backup).map_err(|_| "native_stash:backup_verify_failed".to_string())?;
    if crate::native_write::sha256_hex(&backup_bytes) != before || backup_bytes != raw {
        return Err("native_stash:backup_verify_failed".to_string());
    }
    // 写入前最后复核：预览之后不允许任何 expected/current 漂移。检查与替换之间仍有
    // 跨进程 TOCTOU 窗口，应用锁不充当文件系统 CAS；失败补偿只拥有 after 时执行。
    let current = fs::read(target).map_err(|_| "native_stash:profile_changed".to_string())?;
    if crate::native_write::sha256_hex(&current) != before || current != raw {
        return Err("native_stash:profile_changed".to_string());
    }
    if write_fn(target, &p.patched).is_err() {
        if fs::read(target).is_ok_and(|bytes| bytes == p.original) {
            return Err("native_stash:write_failed".to_string());
        }
        // Err 可能来自撕裂写、替换成功后的回报失败或外部改动；只在字节完整等于本次
        // after 时回收。撕裂/未知字节同样不是“拥有”，保留现场并上抛严重恢复告警。
        let outcome = rollback_if_owned(
            target,
            &p.preview.after_sha256,
            &p.original,
            &mut restore_fn,
        );
        return Err(rollback_error(
            outcome,
            "native_stash:write_failed_rolled_back",
            "native_stash:write_failed_rollback_skipped",
            "native_stash:write_failed_rollback_failed",
        ));
    }
    if !verify_fn(target, &p.preview.after_sha256, &p.preview) {
        let outcome = rollback_if_owned(
            target,
            &p.preview.after_sha256,
            &p.original,
            &mut restore_fn,
        );
        return Err(rollback_error(
            outcome,
            "native_stash:verify_failed_rolled_back",
            "native_stash:verify_failed_rollback_skipped",
            "native_stash:verify_failed_rollback_failed",
        ));
    }
    let journal = Journal {
        version: 1,
        target: target.to_string_lossy().to_string(),
        backup: backup.to_string_lossy().to_string(),
        sha_before: before.clone(),
        sha_after: p.preview.after_sha256.clone(),
        role: role.to_string(),
        item_a: p.preview.item_a.clone(),
        item_b: p.preview.item_b.clone(),
        a_from_x: p.preview.a_from_x,
        a_from_y: p.preview.a_from_y,
        a_to_x: p.preview.a_to_x,
        a_to_y: p.preview.a_to_y,
        b_from_x: p.preview.b_from_x,
        b_from_y: p.preview.b_from_y,
        at_ms: chrono::Utc::now().timestamp_millis(),
    };
    let jbytes = match serde_json::to_vec(&journal) {
        Ok(bytes) => bytes,
        Err(_) => {
            let outcome = rollback_if_owned(
                target,
                &p.preview.after_sha256,
                &p.original,
                &mut restore_fn,
            );
            return Err(rollback_error(
                outcome,
                "native_stash:journal_failed_rolled_back",
                "native_stash:journal_failed_rollback_skipped",
                "native_stash:journal_failed_rollback_failed",
            ));
        }
    };
    // 已知崩溃窗口：目标替换成功、journal 尚未落盘时进程退出，会保留新字节但没有撤回点；
    // list 据盘面如实返回 undo_available=false，而不是凭上次成功缓存一个假撤回按钮。
    if crate::atomic::write_atomic(&journal_path(data_dir, target), &jbytes).is_err() {
        let outcome = rollback_if_owned(
            target,
            &p.preview.after_sha256,
            &p.original,
            &mut restore_fn,
        );
        return Err(rollback_error(
            outcome,
            "native_stash:journal_failed_rolled_back",
            "native_stash:journal_failed_rollback_skipped",
            "native_stash:journal_failed_rollback_failed",
        ));
    }
    Ok(StashApplyResult {
        preview: p.preview,
        backup_path: backup.to_string_lossy().to_string(),
    })
}

/// 事务核心：核对预览哈希 → 备份核验 → 最后一次复核 → 原子写 → 重读复验 → 记撤回点。
/// 写后失败只回收仍等于本次 after 的字节；被外部改过则保留并报告严重恢复状态。
pub fn apply_at(
    target: &Path,
    db: &Path,
    data_dir: &Path,
    role: &str,
    item_a: &str,
    item_b: &str,
    expected_before_sha: &str,
) -> Result<StashApplyResult, String> {
    apply_at_impl(
        target,
        db,
        data_dir,
        role,
        item_a,
        item_b,
        expected_before_sha,
        |p, b| crate::atomic::write_atomic(p, b),
        verify_disk,
        |p, b| crate::atomic::write_atomic(p, b),
    )
}

/// 撤回只恢复刚写入且此后未被改过的那一版；游戏之后保存过就拒绝，不覆盖新进度。
pub fn undo_at(target: &Path, data_dir: &Path) -> Result<StashUndoResult, String> {
    let jpath = journal_path(data_dir, target);
    if !jpath.is_file() {
        return Err("native_stash:nothing_to_undo".to_string());
    }
    let jbytes = fs::read(&jpath).map_err(|_| "native_stash:journal_invalid".to_string())?;
    let j: Journal =
        serde_json::from_slice(&jbytes).map_err(|_| "native_stash:journal_invalid".to_string())?;
    if j.version != 1 || Path::new(&j.target) != target {
        return Err("native_stash:journal_invalid".to_string());
    }
    let current = fs::read(target).map_err(|_| "native_stash:undo_conflict".to_string())?;
    if crate::native_write::sha256_hex(&current) != j.sha_after {
        return Err("native_stash:undo_conflict".to_string());
    }
    let backup = fs::read(&j.backup).map_err(|_| "native_stash:backup_unavailable".to_string())?;
    if crate::native_write::sha256_hex(&backup) != j.sha_before {
        return Err("native_stash:backup_corrupt".to_string());
    }
    match rollback_if_owned(target, &j.sha_after, &backup, |p, b| {
        crate::atomic::write_atomic(p, b)
    }) {
        RollbackOutcome::Restored => {}
        RollbackOutcome::Skipped => return Err("native_stash:undo_conflict".to_string()),
        RollbackOutcome::Failed => return Err("native_stash:restore_failed".to_string()),
    }
    if crate::native_write::sha256_hex(
        &fs::read(target).map_err(|_| "native_stash:verify_after_restore_failed".to_string())?,
    ) != j.sha_before
    {
        return Err("native_stash:verify_after_restore_failed".to_string());
    }
    let _ = fs::remove_file(&jpath);
    Ok(StashUndoResult {
        role: j.role,
        item_a: j.item_a,
        item_b: j.item_b,
        field: FIELD.to_string(),
        restored_a_x: j.a_from_x,
        restored_a_y: j.a_from_y,
        restored_b_x: j.b_from_x,
        restored_b_y: j.b_from_y,
        profile_sha256: j.sha_before,
    })
}

fn lock_op() -> Result<std::sync::MutexGuard<'static, ()>, String> {
    crate::native_write::lock_op().map_err(|_| "native_stash:busy".to_string())
}

fn selected_path(app: &AppHandle, id: &str) -> Result<PathBuf, String> {
    crate::native_write::selected_path(app, id)
        .map_err(|_| "native_stash:not_current_profile".to_string())
}

fn app_data(app: &AppHandle) -> Result<PathBuf, String> {
    crate::native_write::app_data(app).map_err(|_| "native_stash:app_data_unavailable".to_string())
}

#[tauri::command]
pub async fn native_stash_list(app: AppHandle, id: String) -> Result<StashInventory, String> {
    let _guard = lock_op()?;
    let path = selected_path(&app, &id)?;
    let raw = fs::read(&path).map_err(|_| "native_stash:profile_unreadable".to_string())?;
    let v = crate::native_write::decode_profile(&raw)
        .map_err(|_| "native_stash:profile_json_invalid".to_string())?;
    let db = crate::native::db_root(&app)
        .map_err(|_| "native_stash:database_unavailable".to_string())?;
    let lang = crate::server::data_language(&app, Some(&v));
    let mut inventory = inventory_loaded(&raw, &v, &db, &lang)?;
    inventory.undo_available = app_data(&app)
        .ok()
        .is_some_and(|dir| undo_available_for(&path, &dir));
    Ok(inventory)
}

#[tauri::command]
pub async fn native_stash_preview(
    app: AppHandle,
    id: String,
    role: String,
    item_a: String,
    item_b: String,
) -> Result<StashSwapPreview, String> {
    let _guard = lock_op()?;
    let path = selected_path(&app, &id)?;
    let raw = fs::read(&path).map_err(|_| "native_stash:profile_unreadable".to_string())?;
    let v = crate::native_write::decode_profile(&raw)
        .map_err(|_| "native_stash:profile_json_invalid".to_string())?;
    let db = crate::native::db_root(&app)
        .map_err(|_| "native_stash:database_unavailable".to_string())?;
    Ok(prepare(&raw, &v, &db, &role, &item_a, &item_b)?.preview)
}

#[tauri::command]
pub async fn native_stash_apply(
    app: AppHandle,
    id: String,
    role: String,
    item_a: String,
    item_b: String,
    expected_before_sha256: String,
) -> Result<StashApplyResult, String> {
    let _guard = lock_op()?;
    let target = selected_path(&app, &id)?;
    let db = crate::native::db_root(&app)
        .map_err(|_| "native_stash:database_unavailable".to_string())?;
    let data_dir = app_data(&app)?;
    apply_at(
        &target,
        &db,
        &data_dir,
        &role,
        &item_a,
        &item_b,
        &expected_before_sha256,
    )
}

#[tauri::command]
pub async fn native_stash_undo(app: AppHandle, id: String) -> Result<StashUndoResult, String> {
    let _guard = lock_op()?;
    if crate::profile::get_current_profile_id(&app).is_none() {
        return Err("native_stash:nothing_to_undo".to_string());
    }
    let target = selected_path(&app, &id)?;
    undo_at(&target, &app_data(&app)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let d = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("phx-native-stash-{}-{}", std::process::id(), name));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn write(path: &Path, bytes: &[u8]) {
        if let Some(p) = path.parent() {
            fs::create_dir_all(p).unwrap();
        }
        fs::write(path, bytes).unwrap();
    }

    fn make_db(root: &Path) -> PathBuf {
        let db = root.join("db");
        let items = serde_json::json!({
            "STASH": {"_id":"STASH","_name":"The Unheard Edition stash","_parent":"root","_type":"Item","_props":{
                "Width":1,"Height":1,"Grids":[{"_name":"hideout","_props":{"cellsH":5,"cellsV":5,"isSortingTable":false}}]
            }},
            "A_TPL": {"_id":"A_TPL","_name":"item_meds_bandage_test","_parent":"root","_type":"Item","_props":{
                "Width":1,"Height":2,"StackMaxSize":3,"ExtraSizeLeft":0,"ExtraSizeRight":0,"ExtraSizeUp":0,"ExtraSizeDown":0,"ExtraSizeForceAdd":false
            }},
            "B_TPL": {"_id":"B_TPL","_name":"item_food_ration_test","_parent":"root","_type":"Item","_props":{
                "Width":1,"Height":2,"StackMaxSize":1,"ExtraSizeLeft":0,"ExtraSizeRight":0,"ExtraSizeUp":0,"ExtraSizeDown":0,"ExtraSizeForceAdd":false
            }},
            "WIDE_TPL": {"_id":"WIDE_TPL","_name":"item_food_canned_wide","_parent":"root","_type":"Item","_props":{
                "Width":2,"Height":2,"StackMaxSize":1
            }},
            "CONTAINER_TPL": {"_id":"CONTAINER_TPL","_name":"item_equipment_test_pack","_parent":"root","_type":"Item","_props":{
                "Width":2,"Height":2,"Grids":[{"_name":"main","_props":{"cellsH":2,"cellsV":2}}]
            }},
            "GUN_TPL": {"_id":"GUN_TPL","_name":"weapon_test_gun","_parent":"root","_type":"Item","_props":{
                "Width":1,"Height":1,"ExtraSizeLeft":0
            }},
            "FOLD_TPL": {"_id":"FOLD_TPL","_name":"item_food_fold_test","_parent":"root","_type":"Item","_props":{
                "Width":1,"Height":2,"ExtraSizeLeft":1
            }}
        });
        write(
            &db.join("templates/items.json"),
            serde_json::to_string(&items).unwrap().as_bytes(),
        );
        for n in ["quests.json", "handbook.json"] {
            write(&db.join("templates").join(n), b"{}");
        }
        write(&db.join("globals.json"), b"{}");
        write(&db.join("settings.json"), b"{}");
        write(
            &db.join("locales/global/en.json"),
            br#"{"A_TPL Name":"Test bandage","B_TPL Name":"Test ration","WIDE_TPL Name":"Big canned food"}"#,
        );
        db
    }

    fn raw_profile() -> Vec<u8> {
        // BOM、CRLF、行内空白、转义键、非 ASCII、超大未知整数、小数都故意混入；换位不得动它们。
        let s = "{\r\n  \"info\": {\"未知\": \"保留\\n转义\"},\r\n  \"spt\": {\"version\": \"5.0.0 - private-nick-不能外传\"},\r\n  \"big\": 18446744073709551615,\r\n  \"ratio\": 1.25,\r\n  \"characters\": {\r\n    \"pmc\": {\"Inventory\": {\"stash\": \"st1\", \"items\": [\r\n      {\"_id\":\"st1\",\"_tpl\":\"STASH\"},\r\n      {\"_id\":\"a1\",\"_tpl\":\"A_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{\"x\": 1,\"y\":2,\"r\":0},\"upd\":{\"Stack\\u004fbjectsCount\": 3}},\r\n      {\"_id\":\"b1\",\"_tpl\":\"B_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{\"x\":4,\"y\":3,\"r\":0}},\r\n      {\"_id\":\"wide\",\"_tpl\":\"WIDE_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{\"x\":0,\"y\":0,\"r\":0}},\r\n      {\"_id\":\"box\",\"_tpl\":\"CONTAINER_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{\"x\":0,\"y\":2,\"r\":0}},\r\n      {\"_id\":\"p1\",\"_tpl\":\"A_TPL\",\"parentId\":\"box\",\"slotId\":\"main\"},\r\n      {\"_id\":\"gun\",\"_tpl\":\"GUN_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{\"x\":3,\"y\":0,\"r\":0}},\r\n      {\"_id\":\"fold\",\"_tpl\":\"FOLD_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{\"x\":2,\"y\":0,\"r\":0}},\r\n      {\"_id\":\"rot1\",\"_tpl\":\"B_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{\"x\":0,\"y\":4,\"r\":1}},\r\n      {\"_id\":\"mom\",\"_tpl\":\"A_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{\"x\":3,\"y\":2,\"r\":0}},\r\n      {\"_id\":\"kidmom\",\"_tpl\":\"A_TPL\",\"parentId\":\"mom\",\"slotId\":\"mod_muzzle\"},\r\n      {\"_id\":\"out1\",\"_tpl\":\"WIDE_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{\"x\":4,\"y\":0,\"r\":0}}\r\n    ]}},\r\n    \"scav\": {\"Inventory\": {\"stash\": \"s2\", \"items\": [\r\n      {\"_id\":\"s2\",\"_tpl\":\"STASH\"}\r\n    ]}}\r\n  }\r\n}\r\n";
        let mut b = vec![0xEF, 0xBB, 0xBF];
        b.extend_from_slice(s.as_bytes());
        b
    }

    fn rc(raw: &[u8]) -> String {
        crate::native_write::sha256_hex(raw)
    }

    #[test]
    fn inventory_lists_only_safe_upright_leaf_items_from_whitelist() {
        let root = scratch("list");
        let db = make_db(&root);
        let raw = raw_profile();
        let inv = inspect_inventory(&db, &raw, "en").unwrap();
        assert_eq!(inv.field, FIELD);
        assert_eq!(inv.profile_sha256, rc(&raw));
        let ids: Vec<_> = inv.candidates.iter().map(|c| c.item_id.as_str()).collect();
        assert_eq!(ids, vec!["a1", "b1", "wide"]);
        assert_eq!(
            (
                inv.candidates[0].width,
                inv.candidates[0].height,
                inv.candidates[0].x,
                inv.candidates[0].y
            ),
            (1, 2, 1, 2)
        );
        assert_eq!(inv.candidates[0].stack_count, 3);
        assert_eq!(inv.candidates[0].item_name, "Test bandage");
        assert_eq!(
            (
                inv.candidates[1].x,
                inv.candidates[1].y,
                inv.candidates[1].stack_count
            ),
            (4, 3, 1)
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn listing_skips_role_without_stash_like_real_saved_scav() {
        let root = scratch("list-null-scav-stash");
        let db = make_db(&root);
        let raw = String::from_utf8(raw_profile())
            .unwrap()
            .replace("\"stash\": \"s2\"", "\"stash\": null");
        assert!(raw.contains("\"stash\": null"));
        let inv = inspect_inventory(&db, raw.as_bytes(), "en").unwrap();
        let ids: Vec<_> = inv.candidates.iter().map(|c| c.item_id.as_str()).collect();
        assert_eq!(ids, vec!["a1", "b1", "wide"]);
        assert!(inv.candidates.iter().all(|c| c.role == "pmc"));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn preview_swaps_only_four_integer_tokens_and_keeps_every_other_byte() {
        let root = scratch("preview");
        let db = make_db(&root);
        let raw = raw_profile();
        let p = preview_in_bytes(&db, &raw, "pmc", "a1", "b1").unwrap();
        assert_eq!((p.a_from_x, p.a_from_y, p.a_to_x, p.a_to_y), (1, 2, 4, 3));
        assert_eq!((p.b_from_x, p.b_from_y, p.b_to_x, p.b_to_y), (4, 3, 1, 2));
        assert_eq!((p.width, p.height, p.field.as_str()), (1, 2, FIELD));
        assert_eq!(
            (p.item_name_a.as_str(), p.item_name_b.as_str()),
            ("Test bandage", "Test ration")
        );
        assert_eq!(p.before_sha256, rc(&raw));
        let v = crate::native_write::decode_profile(&raw).unwrap();
        let pre = prepare(&raw, &v, &db, "pmc", "a1", "b1").unwrap();
        assert_eq!(p.after_sha256, rc(&pre.patched));
        let after = crate::native_write::decode_profile(&pre.patched).unwrap();
        assert_eq!(
            after
                .pointer("/characters/pmc/Inventory/items/1/location/x")
                .and_then(Value::as_i64),
            Some(4)
        );
        assert_eq!(
            after
                .pointer("/characters/pmc/Inventory/items/1/location/y")
                .and_then(Value::as_i64),
            Some(3)
        );
        assert_eq!(
            after
                .pointer("/characters/pmc/Inventory/items/2/location/x")
                .and_then(Value::as_i64),
            Some(1)
        );
        assert_eq!(
            after
                .pointer("/characters/pmc/Inventory/items/2/location/y")
                .and_then(Value::as_i64),
            Some(2)
        );
        assert_eq!(
            after
                .pointer("/characters/pmc/Inventory/items/1/upd/StackObjectsCount")
                .and_then(Value::as_i64),
            Some(3)
        );
        assert_eq!(after.pointer("/characters/pmc/Inventory/items/2/upd"), None);
        assert_eq!(
            after
                .pointer("/characters/pmc/Inventory/items/1/location/r")
                .and_then(Value::as_i64),
            Some(0)
        );
        assert_eq!(after["info"]["未知"], "保留\n转义");
        assert_eq!(after["big"], serde_json::json!(18446744073709551615u64));
        assert_eq!(after["ratio"], serde_json::json!(1.25));
        assert_eq!(&pre.patched[..3], &[0xEF, 0xBB, 0xBF]);
        let changed: Vec<usize> = raw
            .iter()
            .zip(pre.patched.iter())
            .enumerate()
            .filter(|(_, (a, b))| a != b)
            .map(|(i, _)| i)
            .collect();
        assert_eq!(changed.len(), 4);
        assert_eq!(pre.patched.len(), raw.len());
        for i in changed {
            assert!(matches!(raw[i], b'1'..=b'4') && matches!(pre.patched[i], b'1'..=b'4'));
        }
        assert!(String::from_utf8_lossy(&pre.patched).contains("Stack\\u004fbjectsCount"));
        assert!(String::from_utf8_lossy(&pre.patched).contains("\"x\": 4"));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn preview_rejects_unsafe_targets_wrong_footprint_and_gate_mismatch() {
        let root = scratch("reject");
        let db = make_db(&root);
        let raw = raw_profile();
        let e = |a: &str, b: &str| preview_in_bytes(&db, &raw, "pmc", a, b).unwrap_err();
        assert_eq!(e("a1", "a1"), "native_stash:no_change");
        assert_eq!(e("a1", "b1x"), "native_stash:item_not_found");
        assert_eq!(e("a1", "wide"), "native_stash:footprint_mismatch");
        assert_eq!(e("box", "a1"), "native_stash:unsupported_item");
        assert_eq!(e("gun", "a1"), "native_stash:unsupported_item");
        assert_eq!(e("fold", "a1"), "native_stash:unsupported_item");
        assert_eq!(e("rot1", "a1"), "native_stash:unsupported_rotation");
        assert_eq!(e("mom", "a1"), "native_stash:has_children");
        assert_eq!(e("out1", "a1"), "native_stash:layout_invalid");
        assert_eq!(
            preview_in_bytes(&db, &raw, "both", "a1", "b1").unwrap_err(),
            "native_stash:bad_role"
        );
        // 容器里的零件不是仓库直属，不可作为任何一端。
        assert_eq!(e("a1", "p1"), "native_stash:not_top_level");
        let bad_ver = String::from_utf8_lossy(&raw).replace("5.0.0", "4.1.6");
        assert_eq!(
            preview_in_bytes(&db, bad_ver.as_bytes(), "pmc", "a1", "b1").unwrap_err(),
            "native_stash:gate_blocked"
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn apply_then_undo_is_byte_exact_and_backup_is_retained() {
        let root = scratch("roundtrip");
        let db = make_db(&root);
        let raw = raw_profile();
        let target = root.join("work/profile.json");
        let data = root.join("work/appdata");
        write(&target, &raw);
        let v = crate::native_write::decode_profile(&raw).unwrap();
        let p = prepare(&raw, &v, &db, "pmc", "a1", "b1").unwrap();
        let done = apply_at(
            &target,
            &db,
            &data,
            "pmc",
            "a1",
            "b1",
            &p.preview.before_sha256,
        )
        .unwrap();
        assert_eq!(done.preview, p.preview);
        let after = fs::read(&target).unwrap();
        assert_eq!(rc(&after), p.preview.after_sha256);
        assert_eq!(after, p.patched);
        assert_ne!(after, raw);
        let jpath = journal_path(&data, &target);
        assert!(jpath.is_file());
        assert_eq!(fs::read(&done.backup_path).unwrap(), raw);
        assert!(undo_available_for(&target, &data));
        let undone = undo_at(&target, &data).unwrap();
        assert_eq!(
            (
                undone.restored_a_x,
                undone.restored_a_y,
                undone.restored_b_x,
                undone.restored_b_y
            ),
            (1, 2, 4, 3)
        );
        assert_eq!(undone.profile_sha256, p.preview.before_sha256);
        assert_eq!(fs::read(&target).unwrap(), raw);
        assert!(!jpath.exists());
        assert!(!undo_available_for(&target, &data));
        assert_eq!(fs::read(&done.backup_path).unwrap(), raw);
        assert_eq!(
            undo_at(&target, &data).unwrap_err(),
            "native_stash:nothing_to_undo"
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn stale_preview_is_rejected_before_backup_or_write() {
        let root = scratch("stale");
        let db = make_db(&root);
        let raw = raw_profile();
        let target = root.join("profile.json");
        let data = root.join("appdata");
        write(&target, &raw);
        assert_eq!(
            apply_at(&target, &db, &data, "pmc", "a1", "b1", &"0".repeat(64)).unwrap_err(),
            "native_stash:profile_changed"
        );
        assert_eq!(fs::read(&target).unwrap(), raw);
        assert!(!data.exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn failed_backup_or_writer_blocks_the_write() {
        let root = scratch("fails");
        let db = make_db(&root);
        let raw = raw_profile();
        let target = root.join("profile.json");
        let not_a_dir = root.join("appdata-is-file");
        write(&target, &raw);
        write(&not_a_dir, b"x");
        let before = rc(&raw);
        assert_eq!(
            apply_at(&target, &db, &not_a_dir, "pmc", "a1", "b1", &before).unwrap_err(),
            "native_stash:backup_failed"
        );
        assert_eq!(fs::read(&target).unwrap(), raw);
        let data = root.join("appdata");
        let err = apply_at_impl(
            &target,
            &db,
            &data,
            "pmc",
            "a1",
            "b1",
            &before,
            |_, _| Err(std::io::Error::other("injected")),
            |_, _, _| true,
            |p, b| crate::atomic::write_atomic(p, b),
        )
        .unwrap_err();
        assert_eq!(err, "native_stash:write_failed");
        assert_eq!(fs::read(&target).unwrap(), raw);
        assert!(!journal_path(&data, &target).exists());
        // 撕裂写不等于本次 after：不拥有它就保留现场并交由调用方显示严重恢复告警。
        let err = apply_at_impl(
            &target,
            &db,
            &data,
            "pmc",
            "a1",
            "b1",
            &before,
            |path, _| {
                crate::atomic::write_atomic(path, b"torn-write")?;
                Err(std::io::Error::other("injected after torn write"))
            },
            |_, _, _| true,
            |p, b| crate::atomic::write_atomic(p, b),
        )
        .unwrap_err();
        assert_eq!(err, "native_stash:write_failed_rollback_skipped");
        assert_eq!(fs::read(&target).unwrap(), b"torn-write");
        assert!(!journal_path(&data, &target).exists());
        // 写者已经完整落盘本次 after 后才报错时，文件仍归本次操作所有，可安全还原。
        write(&target, &raw);
        let err = apply_at_impl(
            &target,
            &db,
            &data,
            "pmc",
            "a1",
            "b1",
            &before,
            |path, bytes| {
                crate::atomic::write_atomic(path, bytes)?;
                Err(std::io::Error::other("injected after owned write"))
            },
            |_, _, _| true,
            |p, b| crate::atomic::write_atomic(p, b),
        )
        .unwrap_err();
        assert_eq!(err, "native_stash:write_failed_rolled_back");
        assert_eq!(fs::read(&target).unwrap(), raw);
        assert!(!journal_path(&data, &target).exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn failed_reverify_rolls_back_exact_original_without_journal() {
        let root = scratch("verifyfail");
        let db = make_db(&root);
        let raw = raw_profile();
        let target = root.join("profile.json");
        let data = root.join("appdata");
        write(&target, &raw);
        let mut calls = 0;
        let err = apply_at_impl(
            &target,
            &db,
            &data,
            "pmc",
            "a1",
            "b1",
            &rc(&raw),
            |path, bytes| {
                calls += 1;
                crate::atomic::write_atomic(path, bytes)
            },
            |_, _, _| false,
            |p, b| crate::atomic::write_atomic(p, b),
        )
        .unwrap_err();
        assert_eq!(err, "native_stash:verify_failed_rolled_back");
        assert_eq!(calls, 1);
        assert_eq!(fs::read(&target).unwrap(), raw);
        assert!(!journal_path(&data, &target).exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn verify_failure_never_overwrites_bytes_that_are_no_longer_ours() {
        let root = scratch("verifyskip");
        let db = make_db(&root);
        let raw = raw_profile();
        let target = root.join("profile.json");
        let data = root.join("appdata");
        write(&target, &raw);
        let err = apply_at_impl(
            &target,
            &db,
            &data,
            "pmc",
            "a1",
            "b1",
            &rc(&raw),
            |path, bytes| {
                let mut changed = bytes.to_vec();
                changed.extend_from_slice(b"\r\n");
                crate::atomic::write_atomic(path, &changed)
            },
            |_, _, _| false,
            |p, b| crate::atomic::write_atomic(p, b),
        )
        .unwrap_err();
        assert_eq!(err, "native_stash:verify_failed_rollback_skipped");
        let kept = fs::read(&target).unwrap();
        assert_ne!(kept, raw);
        assert!(kept.ends_with(b"\r\n"));
        assert!(!journal_path(&data, &target).exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn rollback_failure_is_reported_without_claiming_original_is_back() {
        let root = scratch("rollbackfailed");
        let db = make_db(&root);
        let raw = raw_profile();
        let target = root.join("profile.json");
        let data = root.join("appdata");
        write(&target, &raw);
        let v = crate::native_write::decode_profile(&raw).unwrap();
        let p = prepare(&raw, &v, &db, "pmc", "a1", "b1").unwrap();
        let err = apply_at_impl(
            &target,
            &db,
            &data,
            "pmc",
            "a1",
            "b1",
            &rc(&raw),
            |path, bytes| crate::atomic::write_atomic(path, bytes),
            |_, _, _| false,
            |_, _| Err(std::io::Error::other("injected rollback failure")),
        )
        .unwrap_err();
        assert_eq!(err, "native_stash:verify_failed_rollback_failed");
        assert_eq!(fs::read(&target).unwrap(), p.patched);
        assert!(!journal_path(&data, &target).exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn journal_failure_never_overwrites_external_progress() {
        let root = scratch("journalskip");
        let db = make_db(&root);
        let raw = raw_profile();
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
            "a1",
            "b1",
            &rc(&raw),
            |path, bytes| crate::atomic::write_atomic(path, bytes),
            |path, _, _| {
                crate::atomic::write_atomic(path, b"external-save").unwrap();
                true
            },
            |p, b| crate::atomic::write_atomic(p, b),
        )
        .unwrap_err();
        assert_eq!(err, "native_stash:journal_failed_rollback_skipped");
        assert_eq!(fs::read(&target).unwrap(), b"external-save");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn failed_journal_write_rolls_back_exact_original() {
        let root = scratch("journalfail");
        let db = make_db(&root);
        let raw = raw_profile();
        let target = root.join("profile.json");
        let data = root.join("appdata");
        write(&target, &raw);
        fs::create_dir_all(journal_path(&data, &target)).unwrap();
        assert_eq!(
            apply_at(&target, &db, &data, "pmc", "a1", "b1", &rc(&raw)).unwrap_err(),
            "native_stash:journal_failed_rolled_back"
        );
        assert_eq!(fs::read(&target).unwrap(), raw);
        assert!(!undo_available_for(&target, &data));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn undo_refuses_later_game_changes_or_corrupt_backup_without_overwriting() {
        let root = scratch("undoconflict");
        let db = make_db(&root);
        let raw = raw_profile();
        let target = root.join("profile.json");
        let data = root.join("appdata");
        write(&target, &raw);
        let done = apply_at(&target, &db, &data, "pmc", "a1", "b1", &rc(&raw)).unwrap();
        let saved = fs::read(&target).unwrap();
        let mut later = saved.clone();
        later.extend_from_slice(b"\r\n");
        write(&target, &later);
        assert_eq!(
            undo_at(&target, &data).unwrap_err(),
            "native_stash:undo_conflict"
        );
        assert_eq!(fs::read(&target).unwrap(), later);
        let jpath = journal_path(&data, &target);
        assert!(jpath.is_file());
        assert!(!undo_available_for(&target, &data));
        assert_eq!(fs::read(&done.backup_path).unwrap(), raw);
        write(&target, &saved);
        assert!(undo_available_for(&target, &data));
        write(Path::new(&done.backup_path), b"tampered");
        assert_eq!(
            undo_at(&target, &data).unwrap_err(),
            "native_stash:backup_corrupt"
        );
        assert_eq!(fs::read(&target).unwrap(), saved);
        assert!(jpath.is_file());
        assert!(!undo_available_for(&target, &data));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn undo_points_are_isolated_per_profile_target() {
        let root = scratch("undo-isolation");
        let db = make_db(&root);
        let raw = raw_profile();
        let target_a = root.join("work/profile-a.json");
        let target_b = root.join("work/profile-b.json");
        let data = root.join("work/appdata");
        write(&target_a, &raw);
        write(&target_b, &raw);
        assert!(!undo_available_for(&target_a, &data));
        let v = crate::native_write::decode_profile(&raw).unwrap();
        let p = prepare(&raw, &v, &db, "pmc", "a1", "b1").unwrap();
        apply_at(&target_a, &db, &data, "pmc", "a1", "b1", &rc(&raw)).unwrap();
        assert!(undo_available_for(&target_a, &data));
        apply_at(&target_b, &db, &data, "pmc", "a1", "b1", &rc(&raw)).unwrap();
        assert!(undo_available_for(&target_a, &data));
        assert!(undo_available_for(&target_b, &data));
        let ja = journal_path(&data, &target_a);
        let jb = journal_path(&data, &target_b);
        assert_ne!(ja, jb);
        assert!(ja.is_file() && jb.is_file());
        assert_eq!(fs::read(&target_a).unwrap(), p.patched);
        assert_eq!(fs::read(&target_b).unwrap(), p.patched);
        // B 后续产生新进度时，只让 B 的可撤回状态失效，不碰 A 的撤回点。
        write(&target_b, b"profile-b-later-save");
        assert!(undo_available_for(&target_a, &data));
        assert!(!undo_available_for(&target_b, &data));
        write(&target_b, &p.patched);
        assert!(undo_available_for(&target_b, &data));
        undo_at(&target_a, &data).unwrap();
        assert_eq!(fs::read(&target_a).unwrap(), raw);
        assert_eq!(fs::read(&target_b).unwrap(), p.patched);
        assert!(!ja.exists() && jb.is_file());
        assert!(!undo_available_for(&target_a, &data));
        assert!(undo_available_for(&target_b, &data));
        undo_at(&target_b, &data).unwrap();
        assert_eq!(fs::read(&target_b).unwrap(), raw);
        let _ = fs::remove_dir_all(root);
    }
}
