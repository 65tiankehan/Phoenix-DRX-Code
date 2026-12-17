//! SPT 5.0 原生写入 · S4 第二小步（0.5.0，实验）。
//!
//! 只改已有仓库堆叠的 `upd.StackObjectsCount` 一个整数：
//! - 仍只收仓库根 `slotId == "hideout"`、无子件的保守白名单普通物品；
//! - 模板必须明确可叠且 `StackMaxSize >= 2`，实际值写入时只允许 1..=有效上限；
//! - 不创建/删除物品记录，不拆叠、不合并、不改位置、模板、其它 `upd` 字段或父级；
//! - 有效上限取模板上限与 1,000,000 的较小者，超过或不规范的已有记录只读跳过。
//!
//! 这是数量编辑的“原地改已有叠数”小步，不等同于拆分/合并。后者会新增、删除记录并改变
//! 容器占用，留给后续单独验收；本模块不改仓库布局。

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use tauri::AppHandle;

pub const FIELD: &str = "upd.StackObjectsCount";
const JOURNAL_PREFIX: &str = "native-stack-journal-";
pub(crate) const COUNT_CAP: i64 = 1_000_000;

const ELIGIBLE_PREFIXES: &[&str] = &[
    "item_meds_",
    "item_food_",
    "item_drink_",
    "item_money_",
    "patron_",
];

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StackCandidate {
    pub role: String,
    pub item_id: String,
    pub template_id: String,
    pub item_name: String,
    pub count: i64,
    pub max_count: i64,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StackInventory {
    pub profile_sha256: String,
    pub field: String,
    pub rule: String,
    pub count_cap: i64,
    /// 由 list 命令按当前目标读取 journal、当前档哈希与备份核验后填写；纯字节检查恒为 false。
    pub undo_available: bool,
    pub candidates: Vec<StackCandidate>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StackPreview {
    pub role: String,
    pub item_id: String,
    pub template_id: String,
    pub item_name: String,
    pub count_before: i64,
    pub count_after: i64,
    pub max_count: i64,
    pub field: String,
    pub before_sha256: String,
    pub after_sha256: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StackApplyResult {
    pub preview: StackPreview,
    pub backup_path: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StackUndoResult {
    pub role: String,
    pub item_id: String,
    pub field: String,
    pub restored_count: i64,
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
    count_before: i64,
    count_after: i64,
    at_ms: i64,
}

#[derive(Debug)]
struct Prepared {
    preview: StackPreview,
    original: Vec<u8>,
    patched: Vec<u8>,
}

#[derive(Debug)]
struct Found {
    index: usize,
    item_id: String,
    template_id: String,
    name: String,
    count: i64,
    max_count: i64,
}

fn gate(raw_value: &Value, db: &Path) -> Result<(), String> {
    crate::native_write::gate(raw_value, db).map_err(|_| "native_stack:gate_blocked".to_string())
}

fn templates(db: &Path) -> Result<serde_json::Map<String, Value>, String> {
    crate::native_write::load_templates(db)
        .map_err(|_| "native_stack:template_unusable".to_string())
}

pub(crate) fn eligible_template(tpl: &Value) -> Option<(String, i64)> {
    if tpl.get("_type").and_then(Value::as_str) != Some("Item") {
        return None;
    }
    let props = tpl.get("_props")?.as_object()?;
    let name = tpl.get("_name")?.as_str()?;
    if !ELIGIBLE_PREFIXES.iter().any(|p| name.starts_with(p)) {
        return None;
    }
    // 有自身容器格/装备槽的模板不参与这一小步。
    let no_own_grid = props
        .get("Grids")
        .and_then(Value::as_array)
        .is_none_or(|g| g.is_empty())
        && props
            .get("Slots")
            .and_then(Value::as_array)
            .is_none_or(|s| s.is_empty());
    let fixed_extra = [
        "ExtraSizeLeft",
        "ExtraSizeRight",
        "ExtraSizeUp",
        "ExtraSizeDown",
    ]
    .iter()
    .all(|k| props.get(*k).is_none_or(|v| v.as_i64() == Some(0)));
    let marked_quest = props
        .get("QuestItem")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let unlimited = props
        .get("UnlimitedCount")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let max = props
        .get("StackMaxSize")
        .and_then(Value::as_i64)
        .filter(|n| *n >= 2)?;
    if !no_own_grid || !fixed_extra || marked_quest || unlimited {
        return None;
    }
    Some((name.to_string(), max.min(COUNT_CAP)))
}

fn resolve(
    raw_value: &Value,
    items: &serde_json::Map<String, Value>,
    locale: &Value,
    role: &str,
    item_id: &str,
) -> Result<Found, String> {
    if !matches!(role, "pmc" | "scav") {
        return Err("native_stack:bad_role".to_string());
    }
    if item_id.is_empty() || item_id.len() > 128 {
        return Err("native_stack:item_id_invalid".to_string());
    }
    let inv = raw_value
        .pointer(&format!("/characters/{role}/Inventory"))
        .and_then(Value::as_object)
        .ok_or_else(|| "native_stack:inventory_shape_unknown".to_string())?;
    let stash_id = inv
        .get("stash")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.len() <= 128)
        .ok_or_else(|| "native_stack:inventory_shape_unknown".to_string())?;
    let list = inv
        .get("items")
        .and_then(Value::as_array)
        .ok_or_else(|| "native_stack:inventory_shape_unknown".to_string())?;
    let mut hits = list
        .iter()
        .enumerate()
        .filter(|(_, it)| it.get("_id").and_then(Value::as_str) == Some(item_id));
    let (index, it) = hits
        .next()
        .ok_or_else(|| "native_stack:item_not_found".to_string())?;
    if hits.next().is_some() {
        return Err("native_stack:item_id_ambiguous".to_string());
    }
    let tpl_id = it
        .get("_tpl")
        .and_then(Value::as_str)
        .ok_or_else(|| "native_stack:unsupported_item".to_string())?;
    let tpl = items
        .get(tpl_id)
        .ok_or_else(|| "native_stack:unsupported_item".to_string())?;
    let (_, max_count) =
        eligible_template(tpl).ok_or_else(|| "native_stack:unsupported_item".to_string())?;
    // 只接受仓库根的直接网格子项。Scav 未启用仓库时 stash 为 null，不能猜另一个容器。
    if it.get("parentId").and_then(Value::as_str) != Some(stash_id)
        || it.get("slotId").and_then(Value::as_str) != Some("hideout")
    {
        return Err("native_stack:not_top_level".to_string());
    }
    if list
        .iter()
        .any(|o| o.get("parentId").and_then(Value::as_str) == Some(item_id))
    {
        return Err("native_stack:has_children".to_string());
    }
    let upd = it
        .get("upd")
        .and_then(Value::as_object)
        .ok_or_else(|| "native_stack:unsupported_item".to_string())?;
    if upd
        .keys()
        .any(|k| !matches!(k.as_str(), "StackObjectsCount" | "SpawnedInSession"))
    {
        return Err("native_stack:unsupported_item".to_string());
    }
    if let Some(v) = upd.get("SpawnedInSession") {
        if !v.is_boolean() {
            return Err("native_stack:unsupported_item".to_string());
        }
    }
    let count = upd
        .get("StackObjectsCount")
        .and_then(Value::as_i64)
        .filter(|n| *n >= 1 && *n <= max_count)
        .ok_or_else(|| "native_stack:unsupported_item".to_string())?;
    Ok(Found {
        index,
        item_id: item_id.to_string(),
        template_id: tpl_id.to_string(),
        name: crate::native_write::display_name(items, locale, tpl_id),
        count,
        max_count,
    })
}

fn inventory_loaded(
    raw: &[u8],
    raw_value: &Value,
    db: &Path,
    lang: &str,
) -> Result<StackInventory, String> {
    gate(raw_value, db)?;
    let items = templates(db)?;
    let locale = crate::native_write::read_locale(db, lang);
    let mut candidates = Vec::new();
    for role in ["pmc", "scav"] {
        // 真实 5.0.0 服务端保存后未启用仓库的角色（常见为 Scav）的 stash 为 null。
        let has_stash = raw_value
            .pointer(&format!("/characters/{role}/Inventory/stash"))
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty());
        if !has_stash {
            continue;
        }
        let list = raw_value
            .pointer(&format!("/characters/{role}/Inventory/items"))
            .and_then(Value::as_array)
            .ok_or_else(|| "native_stack:inventory_shape_unknown".to_string())?;
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for it in list {
            if let Some(id) = it.get("_id").and_then(Value::as_str) {
                *counts.entry(id).or_default() += 1;
            }
        }
        for it in list {
            let Some(id) = it.get("_id").and_then(Value::as_str) else {
                continue;
            };
            if counts.get(id).copied() != Some(1) {
                continue;
            }
            let Ok(f) = resolve(raw_value, &items, &locale, role, id) else {
                continue;
            };
            candidates.push(StackCandidate {
                role: role.to_string(),
                item_id: f.item_id,
                template_id: f.template_id,
                item_name: f.name,
                count: f.count,
                max_count: f.max_count,
            });
        }
    }
    Ok(StackInventory {
        profile_sha256: crate::native_write::sha256_hex(raw),
        field: FIELD.to_string(),
        rule: "existing_stack_count_only_whitelist_no_children_v1".to_string(),
        count_cap: COUNT_CAP,
        undo_available: false,
        candidates,
    })
}

/// 纯内存列候选：不碰文件系统。
pub fn inspect_inventory(db: &Path, raw: &[u8], lang: &str) -> Result<StackInventory, String> {
    let v = crate::native_write::decode_profile(raw)
        .map_err(|_| "native_stack:profile_json_invalid".to_string())?;
    inventory_loaded(raw, &v, db, lang)
}

fn token_span(raw: &[u8], role: &str, index: usize) -> Result<(usize, usize), String> {
    let bom = raw.starts_with(&[0xEF, 0xBB, 0xBF]) as usize * 3;
    let mut at = bom;
    let path = [
        crate::native_write::Seg::Key("characters"),
        crate::native_write::Seg::Key(role),
        crate::native_write::Seg::Key("Inventory"),
        crate::native_write::Seg::Key("items"),
        crate::native_write::Seg::Index(index),
        crate::native_write::Seg::Key("upd"),
        crate::native_write::Seg::Key("StackObjectsCount"),
    ];
    crate::native_write::locate(raw, &mut at, &path)
        .map_err(|_| "native_stack:profile_span_lost".to_string())
}

fn prepare(
    raw: &[u8],
    raw_value: &Value,
    db: &Path,
    role: &str,
    item_id: &str,
    new_count: i64,
) -> Result<Prepared, String> {
    gate(raw_value, db)?;
    let items = templates(db)?;
    let locale = crate::native_write::read_locale(db, "en");
    let f = resolve(raw_value, &items, &locale, role, item_id)?;
    if !(1..=f.max_count).contains(&new_count) {
        return Err("native_stack:value_out_of_range".to_string());
    }
    if new_count == f.count {
        return Err("native_stack:no_change".to_string());
    }
    let (start, end) = token_span(raw, role, f.index)?;
    if raw.get(start..end) != Some(f.count.to_string().as_bytes()) {
        return Err("native_stack:unsupported_scalar_encoding".to_string());
    }
    let token = new_count.to_string().into_bytes();
    let mut patched = Vec::with_capacity(raw.len() + token.len());
    patched.extend_from_slice(&raw[..start]);
    patched.extend_from_slice(&token);
    patched.extend_from_slice(&raw[end..]);
    // 字节层只替换一个十进制整数 token，再对照整棵 JSON 做精确语义核对。
    let after = crate::native_write::decode_profile(&patched)
        .map_err(|_| "native_stack:profile_span_lost".to_string())?;
    let mut expected = raw_value.clone();
    *expected
        .pointer_mut(&format!(
            "/characters/{role}/Inventory/items/{}/upd/StackObjectsCount",
            f.index
        ))
        .ok_or_else(|| "native_stack:profile_span_lost".to_string())? = Value::from(new_count);
    if after != expected
        || crate::native_write::decode_profile(raw)
            .map_err(|_| "native_stack:profile_json_invalid".to_string())?
            != *raw_value
    {
        return Err("native_stack:profile_span_lost".to_string());
    }
    Ok(Prepared {
        preview: StackPreview {
            role: role.to_string(),
            item_id: f.item_id,
            template_id: f.template_id,
            item_name: f.name,
            count_before: f.count,
            count_after: new_count,
            max_count: f.max_count,
            field: FIELD.to_string(),
            before_sha256: crate::native_write::sha256_hex(raw),
            after_sha256: crate::native_write::sha256_hex(&patched),
        },
        original: raw.to_vec(),
        patched,
    })
}

/// 纯只读预览：只在内存构造改一个整数的字节计划，不写任何文件。
pub fn preview_in_bytes(
    db: &Path,
    raw: &[u8],
    role: &str,
    item_id: &str,
    new_count: i64,
) -> Result<StackPreview, String> {
    let v = crate::native_write::decode_profile(raw)
        .map_err(|_| "native_stack:profile_json_invalid".to_string())?;
    Ok(prepare(raw, &v, db, role, item_id, new_count)?.preview)
}

fn verify_disk(path: &Path, p: &StackPreview) -> bool {
    let Ok(bytes) = fs::read(path) else {
        return false;
    };
    if crate::native_write::sha256_hex(&bytes) != p.after_sha256 {
        return false;
    }
    let Ok(v) = crate::native_write::decode_profile(&bytes) else {
        return false;
    };
    let mut hits = v
        .pointer(&format!("/characters/{}/Inventory/items", p.role))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|it| it.get("_id").and_then(Value::as_str) == Some(p.item_id.as_str()));
    let Some(it) = hits.next() else { return false };
    hits.next().is_none()
        && it.get("_tpl").and_then(Value::as_str) == Some(p.template_id.as_str())
        && it.pointer("/upd/StackObjectsCount").and_then(Value::as_i64) == Some(p.count_after)
}

/// 每个档案目标独占一个 journal 槽；A→B→A 时 B 的写入不会覆盖 A 的撤回点。
fn journal_path(data_dir: &Path, target: &Path) -> PathBuf {
    let key = target.to_string_lossy();
    let digest = crate::native_write::sha256_hex(key.as_bytes());
    data_dir.join(format!("{JOURNAL_PREFIX}{digest}.json"))
}

/// 只读预判撤回是否可用：journal 属于该目标、当前档仍是本次写入后的版本、备份仍完整。
fn undo_available_for(target: &Path, data_dir: &Path) -> bool {
    let Ok(jbytes) = fs::read(journal_path(data_dir, target)) else {
        return false;
    };
    let Ok(j) = serde_json::from_slice::<Journal>(&jbytes) else {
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
    fs::read(&j.backup).is_ok_and(|backup| crate::native_write::sha256_hex(&backup) == j.sha_before)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RollbackOutcome {
    Restored,
    Skipped,
    Failed,
}

/// 条件回滚：先确认盘上仍是本次写入的 after 哈希，才尝试恢复。
///
/// 注意：这仍是“读哈希 → 整档替换”，两者之间没有跨进程 CAS；`OP_LOCK` 也只约束本应用。
/// 这里把窗口缩到最小并拒绝已观察到的新内容，不宣称绝对并发安全。外部写入者仍需停服/排他租约。
fn rollback_if_owned<R>(
    target: &Path,
    after_sha256: &str,
    original: &[u8],
    mut restore_fn: R,
) -> RollbackOutcome
where
    R: FnMut(&Path, &[u8]) -> std::io::Result<()>,
{
    let Ok(current) = fs::read(target) else {
        return RollbackOutcome::Failed;
    };
    if crate::native_write::sha256_hex(&current) != after_sha256 {
        return RollbackOutcome::Skipped;
    }
    if restore_fn(target, original).is_err() {
        return RollbackOutcome::Failed;
    }
    match fs::read(target) {
        Ok(bytes) if bytes == original => RollbackOutcome::Restored,
        _ => RollbackOutcome::Failed,
    }
}

fn rollback_error(outcome: RollbackOutcome, ok: &str, skipped: &str, failed: &str) -> String {
    match outcome {
        RollbackOutcome::Restored => ok,
        RollbackOutcome::Skipped => skipped,
        RollbackOutcome::Failed => failed,
    }
    .to_string()
}

fn apply_at_impl<F, V, R>(
    target: &Path,
    db: &Path,
    data_dir: &Path,
    role: &str,
    item_id: &str,
    new_count: i64,
    expected_before_sha: &str,
    mut write_fn: F,
    mut verify_fn: V,
    mut restore_fn: R,
) -> Result<StackApplyResult, String>
where
    F: FnMut(&Path, &[u8]) -> std::io::Result<()>,
    V: FnMut(&Path, &StackPreview) -> bool,
    R: FnMut(&Path, &[u8]) -> std::io::Result<()>,
{
    let raw = fs::read(target).map_err(|_| "native_stack:profile_unreadable".to_string())?;
    let before = crate::native_write::sha256_hex(&raw);
    if expected_before_sha.is_empty() || before != expected_before_sha {
        return Err("native_stack:profile_changed".to_string());
    }
    let raw_value = crate::native_write::decode_profile(&raw)
        .map_err(|_| "native_stack:profile_json_invalid".to_string())?;
    let p = prepare(&raw, &raw_value, db, role, item_id, new_count)?;
    let backup = crate::native_write::backup_original(data_dir, target, &raw)
        .map_err(|_| "native_stack:backup_failed".to_string())?;
    let backup_bytes =
        fs::read(&backup).map_err(|_| "native_stack:backup_verify_failed".to_string())?;
    if crate::native_write::sha256_hex(&backup_bytes) != before || backup_bytes != raw {
        return Err("native_stack:backup_verify_failed".to_string());
    }
    let current = fs::read(target).map_err(|_| "native_stack:profile_changed".to_string())?;
    if crate::native_write::sha256_hex(&current) != before || current != raw {
        return Err("native_stack:profile_changed".to_string());
    }
    // 这是应用内锁下的最后一次复核，尽量缩小检查与替换之间的窗口；不是跨进程文件 CAS。
    // 已知残余：游戏/服务端仍可能在下一行前保存。写入目标须已停服，或由外部排他租约保证没有其他写入者。
    if write_fn(target, &p.patched).is_err() {
        return Err("native_stack:write_failed".to_string());
    }
    if !verify_fn(target, &p.preview) {
        let outcome = rollback_if_owned(
            target,
            &p.preview.after_sha256,
            &p.original,
            &mut restore_fn,
        );
        return Err(rollback_error(
            outcome,
            "native_stack:verify_failed_rolled_back",
            "native_stack:verify_failed_rollback_skipped",
            "native_stack:verify_failed_rollback_failed",
        ));
    }
    let journal = Journal {
        version: 1,
        target: target.to_string_lossy().to_string(),
        backup: backup.to_string_lossy().to_string(),
        sha_before: before.clone(),
        sha_after: p.preview.after_sha256.clone(),
        role: role.to_string(),
        item_id: p.preview.item_id.clone(),
        count_before: p.preview.count_before,
        count_after: p.preview.count_after,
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
                "native_stack:journal_failed_rolled_back",
                "native_stack:journal_failed_rollback_skipped",
                "native_stack:journal_failed_rollback_failed",
            ));
        }
    };
    // 已知残余崩溃窗口：档案提交成功、此 journal 落盘前进程被杀/断电，会出现“已改档但没有新撤点”。
    // 现有 list 会按哈希把无匹配 journal 标为不可撤回；不把这一步伪装成已原子完成，完整 pending-WAL 留待后续。
    if crate::atomic::write_atomic(journal_path(data_dir, target), &jbytes).is_err() {
        let outcome = rollback_if_owned(
            target,
            &p.preview.after_sha256,
            &p.original,
            &mut restore_fn,
        );
        return Err(rollback_error(
            outcome,
            "native_stack:journal_failed_rolled_back",
            "native_stack:journal_failed_rollback_skipped",
            "native_stack:journal_failed_rollback_failed",
        ));
    }
    Ok(StackApplyResult {
        preview: p.preview,
        backup_path: backup.to_string_lossy().to_string(),
    })
}

/// 事务核心：核对预览哈希 → 备份核验 → 原子写 → 重读复验 → 记撤回点。任一步失败不产生新撤回点。
pub fn apply_at(
    target: &Path,
    db: &Path,
    data_dir: &Path,
    role: &str,
    item_id: &str,
    new_count: i64,
    expected_before_sha: &str,
) -> Result<StackApplyResult, String> {
    apply_at_impl(
        target,
        db,
        data_dir,
        role,
        item_id,
        new_count,
        expected_before_sha,
        |p, b| crate::atomic::write_atomic(p, b),
        verify_disk,
        |p, b| crate::atomic::write_atomic(p, b),
    )
}

/// 撤回只恢复刚写入且此后未被改过的那一版；游戏之后保存过就拒绝，不覆盖新进度。
pub fn undo_at(target: &Path, data_dir: &Path) -> Result<StackUndoResult, String> {
    let jpath = journal_path(data_dir, target);
    if !jpath.is_file() {
        return Err("native_stack:nothing_to_undo".to_string());
    }
    let jbytes = fs::read(&jpath).map_err(|_| "native_stack:journal_invalid".to_string())?;
    let j: Journal =
        serde_json::from_slice(&jbytes).map_err(|_| "native_stack:journal_invalid".to_string())?;
    if j.version != 1 || Path::new(&j.target) != target {
        return Err("native_stack:journal_invalid".to_string());
    }
    let current = fs::read(target).map_err(|_| "native_stack:undo_conflict".to_string())?;
    if crate::native_write::sha256_hex(&current) != j.sha_after {
        return Err("native_stack:undo_conflict".to_string());
    }
    let backup = fs::read(&j.backup).map_err(|_| "native_stack:backup_unavailable".to_string())?;
    if crate::native_write::sha256_hex(&backup) != j.sha_before {
        return Err("native_stack:backup_corrupt".to_string());
    }
    match rollback_if_owned(target, &j.sha_after, &backup, |p, b| {
        crate::atomic::write_atomic(p, b)
    }) {
        RollbackOutcome::Restored => {}
        RollbackOutcome::Skipped => return Err("native_stack:undo_conflict".to_string()),
        RollbackOutcome::Failed => return Err("native_stack:restore_failed".to_string()),
    }
    if crate::native_write::sha256_hex(
        &fs::read(target).map_err(|_| "native_stack:verify_after_restore_failed".to_string())?,
    ) != j.sha_before
    {
        return Err("native_stack:verify_after_restore_failed".to_string());
    }
    let _ = fs::remove_file(&jpath);
    Ok(StackUndoResult {
        role: j.role,
        item_id: j.item_id,
        field: FIELD.to_string(),
        restored_count: j.count_before,
        profile_sha256: j.sha_before,
    })
}

fn lock_op() -> Result<std::sync::MutexGuard<'static, ()>, String> {
    crate::native_write::lock_op().map_err(|_| "native_stack:busy".to_string())
}

fn selected_path(app: &AppHandle, id: &str) -> Result<PathBuf, String> {
    crate::native_write::selected_path(app, id)
        .map_err(|_| "native_stack:not_current_profile".to_string())
}

fn app_data(app: &AppHandle) -> Result<PathBuf, String> {
    crate::native_write::app_data(app).map_err(|_| "native_stack:app_data_unavailable".to_string())
}

#[tauri::command]
pub async fn native_stack_list(app: AppHandle, id: String) -> Result<StackInventory, String> {
    let _guard = lock_op()?;
    let path = selected_path(&app, &id)?;
    let raw = fs::read(&path).map_err(|_| "native_stack:profile_unreadable".to_string())?;
    let db = crate::native::db_root(&app)
        .map_err(|_| "native_stack:database_unavailable".to_string())?;
    let v = crate::native_write::decode_profile(&raw)
        .map_err(|_| "native_stack:profile_json_invalid".to_string())?;
    let lang = crate::server::data_language(&app, Some(&v));
    let mut inventory = inspect_inventory(&db, &raw, &lang)?;
    inventory.undo_available = app_data(&app)
        .map(|data_dir| undo_available_for(&path, &data_dir))
        .unwrap_or(false);
    Ok(inventory)
}

#[tauri::command]
pub async fn native_stack_preview(
    app: AppHandle,
    id: String,
    role: String,
    item_id: String,
    new_count: i64,
) -> Result<StackPreview, String> {
    let _guard = lock_op()?;
    let path = selected_path(&app, &id)?;
    let raw = fs::read(&path).map_err(|_| "native_stack:profile_unreadable".to_string())?;
    let db = crate::native::db_root(&app)
        .map_err(|_| "native_stack:database_unavailable".to_string())?;
    preview_in_bytes(&db, &raw, &role, &item_id, new_count)
}

#[tauri::command]
pub async fn native_stack_apply(
    app: AppHandle,
    id: String,
    role: String,
    item_id: String,
    new_count: i64,
    expected_before_sha256: String,
) -> Result<StackApplyResult, String> {
    let _guard = lock_op()?;
    let target = selected_path(&app, &id)?;
    let db = crate::native::db_root(&app)
        .map_err(|_| "native_stack:database_unavailable".to_string())?;
    let data_dir = app_data(&app)?;
    apply_at(
        &target,
        &db,
        &data_dir,
        &role,
        &item_id,
        new_count,
        &expected_before_sha256,
    )
}

#[tauri::command]
pub async fn native_stack_undo(app: AppHandle, id: String) -> Result<StackUndoResult, String> {
    let _guard = lock_op()?;
    if crate::profile::get_current_profile_id(&app).is_none() {
        return Err("native_stack:nothing_to_undo".to_string());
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
            .join(format!("phx-native-stack-{}-{}", std::process::id(), name));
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
            "STASH": {"_id":"STASH","_name":"Test stash","_parent":"root","_type":"Item","_props":{
                "Width":1,"Height":1,"Grids":[{"_name":"hideout","_props":{"cellsH":5,"cellsV":5}}]
            }},
            "AMMO_TPL": {"_id":"AMMO_TPL","_name":"patron_test_ammo","_parent":"root","_type":"Item","_props":{
                "Width":1,"Height":1,"StackMaxSize":80
            }},
            "CASH_TPL": {"_id":"CASH_TPL","_name":"item_money_test","_parent":"root","_type":"Item","_props":{
                "Width":1,"Height":1,"StackMaxSize":100
            }},
            "CAP_TPL": {"_id":"CAP_TPL","_name":"item_food_huge","_parent":"root","_type":"Item","_props":{
                "Width":1,"Height":1,"StackMaxSize":9000000
            }},
            "SINGLE_TPL": {"_id":"SINGLE_TPL","_name":"item_food_single","_parent":"root","_type":"Item","_props":{
                "Width":1,"Height":1,"StackMaxSize":1
            }},
            "GRID_TPL": {"_id":"GRID_TPL","_name":"item_meds_grid","_parent":"root","_type":"Item","_props":{
                "Width":2,"Height":2,"StackMaxSize":20,"Grids":[{"_name":"main","_props":{"cellsH":2,"cellsV":2}}]
            }},
            "QUEST_TPL": {"_id":"QUEST_TPL","_name":"item_meds_quest","_parent":"root","_type":"Item","_props":{
                "Width":1,"Height":1,"StackMaxSize":20,"QuestItem":true
            }},
            "UNLIM_TPL": {"_id":"UNLIM_TPL","_name":"item_money_unlimited","_parent":"root","_type":"Item","_props":{
                "Width":1,"Height":1,"StackMaxSize":20,"UnlimitedCount":true
            }},
            "GUN_TPL": {"_id":"GUN_TPL","_name":"patron_weapon_like","_parent":"root","_type":"Item","_props":{
                "Width":1,"Height":1,"StackMaxSize":20,"ExtraSizeLeft":1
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
            br#"{"AMMO_TPL Name":"Test cartridges","CASH_TPL Name":"Test cash","CAP_TPL Name":"Huge canned"}"#,
        );
        db
    }

    fn raw_profile() -> Vec<u8> {
        // BOM、空白、转义键、非 ASCII、超大未知整数、小数都故意混入；只允许改一个数量 token。
        let s = "{\r\n  \"info\": {\"未知\": \"保留\\n转义\"},\r\n  \"spt\": {\"version\": \"5.0.0 - private-nick-不可外传\"},\r\n  \"big\": 18446744073709551615,\r\n  \"ratio\": 1.25,\r\n  \"characters\": {\r\n    \"pmc\": {\"Inventory\": {\"stash\": \"st1\", \"items\": [\r\n      {\"_id\":\"st1\",\"_tpl\":\"STASH\"},\r\n      {\"_id\":\"p1\",\"_tpl\":\"AMMO_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{\"x\":3,\"y\":0,\"r\":0},\"upd\":{\"Stack\\u004fbjectsCount\": 50,\"SpawnedInSession\":true}},\r\n      {\"_id\":\"cash\",\"_tpl\":\"CASH_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{\"x\":0,\"y\":28,\"r\":0},\"upd\":{\"StackObjectsCount\": 10}},\r\n      {\"_id\":\"cap\",\"_tpl\":\"CAP_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"location\":{\"x\":0,\"y\":29,\"r\":0},\"upd\":{\"StackObjectsCount\": 5}},\r\n      {\"_id\":\"single\",\"_tpl\":\"SINGLE_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"upd\":{\"StackObjectsCount\": 1}},\r\n      {\"_id\":\"nocount\",\"_tpl\":\"AMMO_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\"},\r\n      {\"_id\":\"grid\",\"_tpl\":\"GRID_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"upd\":{\"StackObjectsCount\": 20}},\r\n      {\"_id\":\"quest\",\"_tpl\":\"QUEST_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"upd\":{\"StackObjectsCount\": 20}},\r\n      {\"_id\":\"unlim\",\"_tpl\":\"UNLIM_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"upd\":{\"StackObjectsCount\": 20}},\r\n      {\"_id\":\"childmom\",\"_tpl\":\"AMMO_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"upd\":{\"StackObjectsCount\": 20}},\r\n      {\"_id\":\"kid\",\"_tpl\":\"AMMO_TPL\",\"parentId\":\"childmom\",\"slotId\":\"mod_muzzle\"},\r\n      {\"_id\":\"badupd\",\"_tpl\":\"AMMO_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"upd\":{\"StackObjectsCount\": 20,\"FireMode\":\"burst\"}},\r\n      {\"_id\":\"badbool\",\"_tpl\":\"AMMO_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"upd\":{\"StackObjectsCount\": 20,\"SpawnedInSession\":\"yes\"}},\r\n      {\"_id\":\"toohigh\",\"_tpl\":\"AMMO_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"upd\":{\"StackObjectsCount\": 81}},\r\n      {\"_id\":\"zero\",\"_tpl\":\"AMMO_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"upd\":{\"StackObjectsCount\": 0}},\r\n      {\"_id\":\"gun\",\"_tpl\":\"GUN_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"upd\":{\"StackObjectsCount\": 20}},\r\n      {\"_id\":\"dup\",\"_tpl\":\"AMMO_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"upd\":{\"StackObjectsCount\": 20}},\r\n      {\"_id\":\"dup\",\"_tpl\":\"AMMO_TPL\",\"parentId\":\"st1\",\"slotId\":\"hideout\",\"upd\":{\"StackObjectsCount\": 20}}\r\n    ]}}\r\n    ,\"scav\": {\"Inventory\": {\"stash\": null, \"items\": []}}\r\n  }\r\n}\r\n";
        let mut b = vec![0xEF, 0xBB, 0xBF];
        b.extend_from_slice(s.as_bytes());
        b
    }

    fn rc(raw: &[u8]) -> String {
        crate::native_write::sha256_hex(raw)
    }

    #[test]
    fn inventory_lists_only_existing_valid_stacks_from_safe_families() {
        let root = scratch("list");
        let db = make_db(&root);
        let raw = raw_profile();
        let inv = inspect_inventory(&db, &raw, "en").unwrap();
        assert_eq!(inv.field, FIELD);
        assert_eq!(inv.profile_sha256, rc(&raw));
        assert_eq!(inv.count_cap, 1_000_000);
        assert!(!inv.undo_available);
        let ids: Vec<_> = inv.candidates.iter().map(|c| c.item_id.as_str()).collect();
        assert_eq!(ids, vec!["p1", "cash", "cap"]);
        assert_eq!(
            (inv.candidates[0].count, inv.candidates[0].max_count),
            (50, 80)
        );
        assert_eq!(
            (inv.candidates[1].count, inv.candidates[1].max_count),
            (10, 100)
        );
        assert_eq!(
            (inv.candidates[2].count, inv.candidates[2].max_count),
            (5, 1_000_000)
        );
        assert_eq!(inv.candidates[0].item_name, "Test cartridges");
        assert_eq!(inv.candidates[1].item_name, "Test cash");
        assert!(inv.candidates.iter().all(|c| c.role == "pmc"));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn preview_changes_only_the_existing_count_token_by_any_byte_length() {
        let root = scratch("preview");
        let db = make_db(&root);
        let raw = raw_profile();
        let p = preview_in_bytes(&db, &raw, "pmc", "p1", 7).unwrap();
        assert_eq!((p.count_before, p.count_after, p.max_count), (50, 7, 80));
        assert_eq!(
            (
                p.item_id.as_str(),
                p.template_id.as_str(),
                p.item_name.as_str()
            ),
            ("p1", "AMMO_TPL", "Test cartridges")
        );
        assert_eq!(p.field, FIELD);
        assert_eq!(p.before_sha256, rc(&raw));
        let pre = prepare(
            &raw,
            &crate::native_write::decode_profile(&raw).unwrap(),
            &db,
            "pmc",
            "p1",
            7,
        )
        .unwrap();
        assert_eq!(p.after_sha256, rc(&pre.patched));
        let (start, end) = token_span(&raw, "pmc", 1).unwrap();
        assert_eq!(&raw[start..end], b"50");
        assert_eq!(&pre.patched[..start], &raw[..start]);
        assert_eq!(&pre.patched[start..start + 1], b"7");
        assert_eq!(&pre.patched[start + 1..], &raw[end..]);
        assert_eq!(pre.patched.len() + 1, raw.len());
        assert_eq!(&pre.patched[..3], &[0xEF, 0xBB, 0xBF]);
        let after = crate::native_write::decode_profile(&pre.patched).unwrap();
        assert_eq!(
            after
                .pointer("/characters/pmc/Inventory/items/1/upd/StackObjectsCount")
                .and_then(Value::as_i64),
            Some(7)
        );
        assert_eq!(
            after
                .pointer("/characters/pmc/Inventory/items/1/upd/SpawnedInSession")
                .and_then(Value::as_bool),
            Some(true)
        );
        assert_eq!(
            after
                .pointer("/characters/pmc/Inventory/items/1/location/x")
                .and_then(Value::as_i64),
            Some(3)
        );
        assert_eq!(after["info"]["未知"], "保留\n转义");
        assert_eq!(after["big"], serde_json::json!(18446744073709551615u64));
        assert_eq!(after["ratio"], serde_json::json!(1.25));
        assert!(String::from_utf8_lossy(&pre.patched).contains("Stack\\u004fbjectsCount"));
        // 放大到同宽与跨宽度都只替换数值 token；CASH 上限 100，换成三位数。
        let grow = prepare(
            &raw,
            &crate::native_write::decode_profile(&raw).unwrap(),
            &db,
            "pmc",
            "cash",
            100,
        )
        .unwrap();
        let (cs, ce) = token_span(&raw, "pmc", 2).unwrap();
        assert_eq!(&raw[cs..ce], b"10");
        assert_eq!(&grow.patched[..cs], &raw[..cs]);
        assert_eq!(&grow.patched[cs..cs + 3], b"100");
        assert_eq!(&grow.patched[cs + 3..], &raw[ce..]);
        let capped = preview_in_bytes(&db, &raw, "pmc", "cap", 1_000_000).unwrap();
        assert_eq!(capped.max_count, 1_000_000);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn preview_rejects_bad_counts_unsafe_items_and_wrong_gate() {
        let root = scratch("reject");
        let db = make_db(&root);
        let raw = raw_profile();
        let e = |id: &str, n: i64| preview_in_bytes(&db, &raw, "pmc", id, n).unwrap_err();
        assert_eq!(e("p1", 50), "native_stack:no_change");
        assert_eq!(e("p1", 0), "native_stack:value_out_of_range");
        assert_eq!(e("p1", -1), "native_stack:value_out_of_range");
        assert_eq!(e("p1", 81), "native_stack:value_out_of_range");
        assert_eq!(e("cap", 1_000_001), "native_stack:value_out_of_range");
        assert_eq!(e("cash", 101), "native_stack:value_out_of_range");
        assert_eq!(e("missing", 2), "native_stack:item_not_found");
        assert_eq!(e("dup", 2), "native_stack:item_id_ambiguous");
        for id in [
            "single", "nocount", "grid", "quest", "unlim", "badupd", "badbool", "toohigh", "zero",
            "gun",
        ] {
            assert_eq!(e(id, 2), "native_stack:unsupported_item", "id={id}");
        }
        assert_eq!(e("kid", 2), "native_stack:not_top_level");
        assert_eq!(e("childmom", 2), "native_stack:has_children");
        let bad_role = preview_in_bytes(&db, &raw, "both", "p1", 7).unwrap_err();
        assert_eq!(bad_role, "native_stack:bad_role");
        let bad_ver = String::from_utf8(raw.clone())
            .unwrap()
            .replace("5.0.0", "4.1.6");
        assert_eq!(
            preview_in_bytes(&db, bad_ver.as_bytes(), "pmc", "p1", 7).unwrap_err(),
            "native_stack:gate_blocked"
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
        let p = preview_in_bytes(&db, &raw, "pmc", "p1", 7).unwrap();
        let done = apply_at(&target, &db, &data, "pmc", "p1", 7, &p.before_sha256).unwrap();
        assert_eq!(done.preview, p);
        let after = fs::read(&target).unwrap();
        let pre = prepare(
            &raw,
            &crate::native_write::decode_profile(&raw).unwrap(),
            &db,
            "pmc",
            "p1",
            7,
        )
        .unwrap();
        assert_eq!(after, pre.patched);
        assert_eq!(rc(&after), done.preview.after_sha256);
        let jpath = journal_path(&data, &target);
        assert!(jpath.is_file());
        assert!(undo_available_for(&target, &data));
        assert_eq!(fs::read(&done.backup_path).unwrap(), raw);
        let undone = undo_at(&target, &data).unwrap();
        assert_eq!(undone.restored_count, 50);
        assert_eq!(
            (
                undone.role.as_str(),
                undone.item_id.as_str(),
                undone.field.as_str()
            ),
            ("pmc", "p1", FIELD)
        );
        assert_eq!(undone.profile_sha256, p.before_sha256);
        assert_eq!(fs::read(&target).unwrap(), raw);
        assert!(!jpath.exists());
        assert!(!undo_available_for(&target, &data));
        assert_eq!(fs::read(&done.backup_path).unwrap(), raw);
        assert_eq!(
            undo_at(&target, &data).unwrap_err(),
            "native_stack:nothing_to_undo"
        );
        // 另一个合法方向：增加到恰好上限，同样只改 token 并可还原。
        let p2 = preview_in_bytes(&db, &raw, "pmc", "cash", 100).unwrap();
        apply_at(&target, &db, &data, "pmc", "cash", 100, &p2.before_sha256).unwrap();
        let v = crate::native_write::decode_profile(&fs::read(&target).unwrap()).unwrap();
        assert_eq!(
            v.pointer("/characters/pmc/Inventory/items/2/upd/StackObjectsCount")
                .and_then(Value::as_i64),
            Some(100)
        );
        assert_eq!(undo_at(&target, &data).unwrap().restored_count, 10);
        assert_eq!(fs::read(&target).unwrap(), raw);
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
            apply_at(&target, &db, &data, "pmc", "p1", 7, &"0".repeat(64)).unwrap_err(),
            "native_stack:profile_changed"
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
            apply_at(&target, &db, &not_a_dir, "pmc", "p1", 7, &before).unwrap_err(),
            "native_stack:backup_failed"
        );
        assert_eq!(fs::read(&target).unwrap(), raw);
        let data = root.join("appdata");
        let err = apply_at_impl(
            &target,
            &db,
            &data,
            "pmc",
            "p1",
            7,
            &before,
            |_, _| Err(std::io::Error::other("injected")),
            verify_disk,
            |p, b| crate::atomic::write_atomic(p, b),
        )
        .unwrap_err();
        assert_eq!(err, "native_stack:write_failed");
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
        // 写者确实写入了本次 after 字节，但注入的写后复核失败：盘上仍由本次写入拥有，允许条件回滚。
        let err = apply_at_impl(
            &target,
            &db,
            &data,
            "pmc",
            "p1",
            7,
            &rc(&raw),
            |path, bytes| {
                calls += 1;
                crate::atomic::write_atomic(path, bytes)
            },
            |_, _| false,
            |p, b| crate::atomic::write_atomic(p, b),
        )
        .unwrap_err();
        assert_eq!(err, "native_stack:verify_failed_rolled_back");
        assert_eq!(calls, 1);
        assert_eq!(fs::read(&target).unwrap(), raw);
        assert!(!journal_path(&data, &target).exists());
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
            apply_at(&target, &db, &data, "pmc", "p1", 7, &rc(&raw)).unwrap_err(),
            "native_stack:journal_failed_rolled_back"
        );
        assert_eq!(fs::read(&target).unwrap(), raw);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn verify_failure_never_rolls_back_over_bytes_written_after_ours() {
        let root = scratch("verifyskip");
        let db = make_db(&root);
        let raw = raw_profile();
        let target = root.join("profile.json");
        let data = root.join("appdata");
        let external = b"{\"externalSave\":true}\r\n";
        write(&target, &raw);
        let err = apply_at_impl(
            &target,
            &db,
            &data,
            "pmc",
            "p1",
            7,
            &rc(&raw),
            |path, bytes| crate::atomic::write_atomic(path, bytes),
            |path, _| {
                // 模拟写后核验期间另一个写入者落了更新的内容；核验当然也不再成立。
                write(path, external);
                false
            },
            |p, b| crate::atomic::write_atomic(p, b),
        )
        .unwrap_err();
        assert_eq!(err, "native_stack:verify_failed_rollback_skipped");
        assert_eq!(fs::read(&target).unwrap(), external);
        assert!(!journal_path(&data, &target).exists());
        assert!(!undo_available_for(&target, &data));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn journal_failure_rolls_back_only_when_target_is_still_ours() {
        let root = scratch("journalskip");
        let db = make_db(&root);
        let raw = raw_profile();
        let target = root.join("profile.json");
        let data = root.join("appdata");
        let external = b"{\"externalSave\":true}\r\n";
        write(&target, &raw);
        fs::create_dir_all(journal_path(&data, &target)).unwrap();
        let err = apply_at_impl(
            &target,
            &db,
            &data,
            "pmc",
            "p1",
            7,
            &rc(&raw),
            |path, bytes| crate::atomic::write_atomic(path, bytes),
            |path, p| {
                let ok = verify_disk(path, p);
                // 写后复核已读到自己写入的版本，随后外部写入新内容；journal 写失败时不得回滚覆盖它。
                write(path, external);
                ok
            },
            |p, b| crate::atomic::write_atomic(p, b),
        )
        .unwrap_err();
        assert_eq!(err, "native_stack:journal_failed_rollback_skipped");
        assert_eq!(fs::read(&target).unwrap(), external);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn rollback_failure_is_reported_separately_and_never_claims_original_is_intact() {
        let root = scratch("rollbackfail");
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
            "p1",
            7,
            &rc(&raw),
            |path, bytes| crate::atomic::write_atomic(path, bytes),
            |_, _| false,
            |_, _| Err(std::io::Error::other("injected rollback failure")),
        )
        .unwrap_err();
        assert_eq!(err, "native_stack:verify_failed_rollback_failed");
        let expected_after = prepare(
            &raw,
            &crate::native_write::decode_profile(&raw).unwrap(),
            &db,
            "pmc",
            "p1",
            7,
        )
        .unwrap();
        assert_eq!(fs::read(&target).unwrap(), expected_after.patched);
        assert!(!journal_path(&data, &target).exists());

        write(&target, &raw);
        fs::create_dir_all(journal_path(&data, &target)).unwrap();
        let err = apply_at_impl(
            &target,
            &db,
            &data,
            "pmc",
            "p1",
            7,
            &rc(&raw),
            |path, bytes| crate::atomic::write_atomic(path, bytes),
            verify_disk,
            |_, _| Err(std::io::Error::other("injected rollback failure")),
        )
        .unwrap_err();
        assert_eq!(err, "native_stack:journal_failed_rollback_failed");
        assert_eq!(fs::read(&target).unwrap(), expected_after.patched);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn undo_points_are_isolated_per_profile_target() {
        let root = scratch("slots");
        let db = make_db(&root);
        let raw = raw_profile();
        let target_a = root.join("profiles/a.json");
        let target_b = root.join("profiles/b.json");
        let data = root.join("appdata");
        write(&target_a, &raw);
        write(&target_b, &raw);

        apply_at(&target_a, &db, &data, "pmc", "p1", 7, &rc(&raw)).unwrap();
        apply_at(&target_b, &db, &data, "pmc", "p1", 9, &rc(&raw)).unwrap();
        let journal_a = journal_path(&data, &target_a);
        let journal_b = journal_path(&data, &target_b);
        assert_ne!(journal_a, journal_b);
        assert!(journal_a.is_file() && journal_b.is_file());
        assert!(undo_available_for(&target_a, &data));
        assert!(undo_available_for(&target_b, &data));
        let after_b = prepare(
            &raw,
            &crate::native_write::decode_profile(&raw).unwrap(),
            &db,
            "pmc",
            "p1",
            9,
        )
        .unwrap()
        .patched;
        assert_eq!(fs::read(&target_b).unwrap(), after_b);

        // B 的后续应用没有覆盖 A 的撤点；撤回 A 只动 A，B 的撤点与内容都保留。
        undo_at(&target_a, &data).unwrap();
        assert_eq!(fs::read(&target_a).unwrap(), raw);
        assert!(!journal_a.exists() && journal_b.is_file());
        assert!(!undo_available_for(&target_a, &data));
        assert!(undo_available_for(&target_b, &data));
        assert_eq!(fs::read(&target_b).unwrap(), after_b);

        undo_at(&target_b, &data).unwrap();
        assert_eq!(fs::read(&target_b).unwrap(), raw);
        assert!(!journal_b.exists());
        assert!(!undo_available_for(&target_b, &data));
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
        let done = apply_at(&target, &db, &data, "pmc", "p1", 7, &rc(&raw)).unwrap();
        let saved = fs::read(&target).unwrap();
        let mut later = saved.clone();
        later.extend_from_slice(b"\r\n");
        write(&target, &later);
        assert_eq!(
            undo_at(&target, &data).unwrap_err(),
            "native_stack:undo_conflict"
        );
        assert_eq!(fs::read(&target).unwrap(), later);
        let jpath = journal_path(&data, &target);
        assert!(jpath.is_file());
        assert!(!undo_available_for(&target, &data));
        assert_eq!(fs::read(&done.backup_path).unwrap(), raw);
        write(&target, &saved);
        write(Path::new(&done.backup_path), b"tampered");
        assert_eq!(
            undo_at(&target, &data).unwrap_err(),
            "native_stack:backup_corrupt"
        );
        assert_eq!(fs::read(&target).unwrap(), saved);
        assert!(jpath.is_file());
        let _ = fs::remove_dir_all(root);
    }
}
