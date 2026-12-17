//! SPT 5.0 原生写入的第一段（0.5.0 · S3）：只改一个整数标量。
//!
//! 写入面故意做得比“通用编辑器”窄得多：
//! - 只认 5.0 原生模板库 + 5.0 原生骨架，旧命令仍由 `native.rs` 的前置门挡住；
//! - 只允许已有 `upd.MedKit.HpResource` 的药品实例，范围由目标库 `_props.MaxHpResource` 决定；
//! - 修改是在原始字节上替换这个整数 token，其余字节（BOM、空白、转义、未知字段、顺序）不动；
//! - 应用前必须持有预览时的 sha256，先落原字节备份并核对哈希，再原子写，再重读复验；
//! - 撤回只恢复“我们刚写的那一版”，游戏在之后又改过档就报冲突，不覆盖新进度。

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use tauri::{AppHandle, Manager};

pub const FIELD: &str = "upd.MedKit.HpResource";
const JOURNAL_PREFIX: &str = "native-scalar-journal-";
static OP_LOCK: Mutex<()> = Mutex::new(());
static BACKUP_SEQ: AtomicU64 = AtomicU64::new(0);
static EXCLUSIVE_BACKUP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ScalarCandidate {
    pub role: String,
    pub item_id: String,
    pub template_id: String,
    pub item_name: String,
    pub field: String,
    pub value: i64,
    pub max_value: i64,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ScalarInventory {
    pub profile_sha256: String,
    pub field: String,
    pub candidates: Vec<ScalarCandidate>,
    /// 当前档案是否仍有匹配本模块 journal、写后哈希与备份的真实撤回点。
    pub undo_available: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ScalarPreview {
    pub role: String,
    pub item_id: String,
    pub template_id: String,
    pub item_name: String,
    pub field: String,
    pub native_path: String,
    pub old_value: i64,
    pub new_value: i64,
    pub max_value: i64,
    pub before_sha256: String,
    pub after_sha256: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScalarApplyResult {
    pub preview: ScalarPreview,
    pub backup_path: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScalarUndoResult {
    pub role: String,
    pub item_id: String,
    pub field: String,
    pub restored_value: i64,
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
    old_value: i64,
    new_value: i64,
    at_ms: i64,
}

#[derive(Debug)]
struct Prepared {
    preview: ScalarPreview,
    original: Vec<u8>,
    patched: Vec<u8>,
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    format!("{:x}", h.finalize())
}

pub(crate) fn decode_profile(raw: &[u8]) -> Result<Value, String> {
    let body = raw.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(raw);
    serde_json::from_slice(body).map_err(|_| "native_write:profile_json_invalid".to_string())
}

pub(crate) fn load_templates(db: &Path) -> Result<serde_json::Map<String, Value>, String> {
    let txt = fs::read_to_string(db.join("templates").join("items.json"))
        .map_err(|_| "native_write:template_unreadable".to_string())?;
    let v: Value = serde_json::from_str(txt.trim_start_matches('\u{feff}'))
        .map_err(|_| "native_write:template_json_invalid".to_string())?;
    v.as_object()
        .filter(|m| !m.is_empty())
        .cloned()
        .ok_or_else(|| "native_write:template_shape_unknown".to_string())
}

pub(crate) fn read_locale(db: &Path, lang: &str) -> Value {
    let dir = db.join("locales").join("global");
    let safe = !lang.is_empty()
        && lang
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    let path = if safe && dir.join(format!("{}.json", lang)).is_file() {
        dir.join(format!("{}.json", lang))
    } else {
        dir.join("en.json")
    };
    fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(t.trim_start_matches('\u{feff}')).ok())
        .unwrap_or(Value::Null)
}

pub(crate) fn display_name(
    items: &serde_json::Map<String, Value>,
    locale: &Value,
    tpl: &str,
) -> String {
    let from_locale = locale
        .as_object()
        .and_then(|m| {
            m.get(&format!("{} Name", tpl))
                .or_else(|| m.get(&format!("{} ShortName", tpl)))
        })
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    from_locale
        .or_else(|| {
            items
                .get(tpl)
                .and_then(|t| t.get("_name"))
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_else(|| tpl.to_string())
}

/// 模板只给上限，不凭模板名猜“这是不是药”：必须有真实实例的 upd.MedKit.HpResource。
fn max_hp(items: &serde_json::Map<String, Value>, tpl: &str) -> Option<i64> {
    items
        .get(tpl)?
        .get("_props")?
        .get("MaxHpResource")?
        .as_i64()
        .filter(|n| *n > 0)
}

pub(crate) fn gate(raw_value: &Value, db: &Path) -> Result<(), String> {
    let layout = crate::native::classify_db(db);
    let c = crate::native::classify_profile(raw_value, layout);
    if c.access == crate::native::Access::Spt5ReadOnly {
        Ok(())
    } else {
        Err("native_write:gate_blocked".to_string())
    }
}

fn native_path(role: &str, index: usize) -> String {
    format!(
        "/characters/{}/Inventory/items/{}/upd/MedKit/HpResource",
        role, index
    )
}

fn collect_candidates(
    raw_value: &Value,
    items: &serde_json::Map<String, Value>,
    locale: &Value,
) -> Vec<ScalarCandidate> {
    let mut out = Vec::new();
    for role in ["pmc", "scav"] {
        let Some(list) = raw_value
            .pointer(&format!("/characters/{}/Inventory/items", role))
            .and_then(Value::as_array)
        else {
            continue;
        };
        for it in list {
            let Some(id) = it.get("_id").and_then(Value::as_str) else {
                continue;
            };
            let Some(tpl) = it.get("_tpl").and_then(Value::as_str) else {
                continue;
            };
            let Some(max) = max_hp(items, tpl) else {
                continue;
            };
            let Some(cur) = it.pointer("/upd/MedKit/HpResource").and_then(Value::as_i64) else {
                continue;
            };
            if !(0..=max).contains(&cur) {
                continue;
            }
            out.push(ScalarCandidate {
                role: role.to_string(),
                item_id: id.to_string(),
                template_id: tpl.to_string(),
                item_name: display_name(items, locale, tpl),
                field: FIELD.to_string(),
                value: cur,
                max_value: max,
            });
        }
    }
    out
}

fn inventory_loaded(
    raw: &[u8],
    raw_value: &Value,
    db: &Path,
    lang: &str,
) -> Result<ScalarInventory, String> {
    gate(raw_value, db)?;
    let items = load_templates(db)?;
    let locale = read_locale(db, lang);
    Ok(ScalarInventory {
        profile_sha256: sha256_hex(raw),
        field: FIELD.to_string(),
        candidates: collect_candidates(raw_value, &items, &locale),
        // 纯内存清单不知道应用数据目录；Tauri list 命令在锁内按目标槽实算覆盖。
        undo_available: false,
    })
}

/// 纯内存/只读库入口：测试用，不触碰 AppHandle、不写任何文件。
pub fn inspect_inventory(db: &Path, raw: &[u8], lang: &str) -> Result<ScalarInventory, String> {
    let v = decode_profile(raw)?;
    inventory_loaded(raw, &v, db, lang)
}

pub(crate) fn skip_ws(b: &[u8], mut i: usize) -> usize {
    while i < b.len() && matches!(b[i], b' ' | b'\t' | b'\r' | b'\n') {
        i += 1;
    }
    i
}

pub(crate) fn skip_string(b: &[u8], i: &mut usize) -> Result<(), String> {
    let bad = || "native_write:scalar_span_lost".to_string();
    if b.get(*i) != Some(&b'"') {
        return Err(bad());
    }
    *i += 1;
    while *i < b.len() {
        match b[*i] {
            b'\\' => *i += 2,
            b'"' => {
                *i += 1;
                return Ok(());
            }
            _ => *i += 1,
        }
    }
    Err(bad())
}

pub(crate) fn skip_value(b: &[u8], i: &mut usize) -> Result<(), String> {
    let bad = || "native_write:scalar_span_lost".to_string();
    *i = skip_ws(b, *i);
    match b.get(*i).copied() {
        Some(b'"') => skip_string(b, i),
        Some(b'{') => {
            *i += 1;
            *i = skip_ws(b, *i);
            if b.get(*i) == Some(&b'}') {
                *i += 1;
                return Ok(());
            }
            loop {
                *i = skip_ws(b, *i);
                skip_string(b, i)?;
                *i = skip_ws(b, *i);
                if b.get(*i) != Some(&b':') {
                    return Err(bad());
                }
                *i += 1;
                skip_value(b, i)?;
                *i = skip_ws(b, *i);
                match b.get(*i) {
                    Some(b',') => *i += 1,
                    Some(b'}') => {
                        *i += 1;
                        return Ok(());
                    }
                    _ => return Err(bad()),
                }
            }
        }
        Some(b'[') => {
            *i += 1;
            *i = skip_ws(b, *i);
            if b.get(*i) == Some(&b']') {
                *i += 1;
                return Ok(());
            }
            loop {
                skip_value(b, i)?;
                *i = skip_ws(b, *i);
                match b.get(*i) {
                    Some(b',') => *i += 1,
                    Some(b']') => {
                        *i += 1;
                        return Ok(());
                    }
                    _ => return Err(bad()),
                }
            }
        }
        Some(_) => {
            let start = *i;
            while *i < b.len()
                && !matches!(b[*i], b' ' | b'\t' | b'\r' | b'\n' | b',' | b']' | b'}')
            {
                *i += 1;
            }
            if *i == start {
                Err(bad())
            } else {
                Ok(())
            }
        }
        None => Err(bad()),
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Seg<'a> {
    Key(&'a str),
    Index(usize),
}

/// 在已经通过 serde_json 校验的原文里定位目标值 token 的字节区间。
/// 任何重复键/结构歧义都拒绝，不做“猜一个位置”的替换。
pub(crate) fn locate(b: &[u8], i: &mut usize, path: &[Seg<'_>]) -> Result<(usize, usize), String> {
    let bad = || "native_write:scalar_span_lost".to_string();
    *i = skip_ws(b, *i);
    if path.is_empty() {
        let start = *i;
        if b.get(start) == Some(&b'-') {
            *i += 1;
        }
        while *i < b.len() && b[*i].is_ascii_digit() {
            *i += 1;
        }
        if *i == start || (*i == start + 1 && b[start] == b'-') {
            return Err("native_write:scalar_not_integer".to_string());
        }
        return Ok((start, *i));
    }
    match path[0] {
        Seg::Key(want) => {
            if b.get(*i) != Some(&b'{') {
                return Err(bad());
            }
            *i += 1;
            let mut found: Option<usize> = None;
            *i = skip_ws(b, *i);
            if b.get(*i) == Some(&b'}') {
                return Err(bad());
            }
            loop {
                *i = skip_ws(b, *i);
                let ks = *i;
                skip_string(b, i)?;
                let key: String = serde_json::from_slice(&b[ks..*i]).map_err(|_| bad())?;
                *i = skip_ws(b, *i);
                if b.get(*i) != Some(&b':') {
                    return Err(bad());
                }
                *i += 1;
                *i = skip_ws(b, *i);
                if key == want {
                    if found.is_some() {
                        return Err("native_write:scalar_path_ambiguous".to_string());
                    }
                    found = Some(*i);
                }
                skip_value(b, i)?;
                *i = skip_ws(b, *i);
                match b.get(*i) {
                    Some(b',') => *i += 1,
                    Some(b'}') => {
                        *i += 1;
                        break;
                    }
                    _ => return Err(bad()),
                }
            }
            let mut at = found.ok_or_else(bad)?;
            locate(b, &mut at, &path[1..])
        }
        Seg::Index(want) => {
            if b.get(*i) != Some(&b'[') {
                return Err(bad());
            }
            *i += 1;
            let mut at_idx = 0usize;
            *i = skip_ws(b, *i);
            if b.get(*i) == Some(&b']') {
                return Err(bad());
            }
            loop {
                *i = skip_ws(b, *i);
                if at_idx == want {
                    return locate(b, i, &path[1..]);
                }
                skip_value(b, i)?;
                *i = skip_ws(b, *i);
                match b.get(*i) {
                    Some(b',') => {
                        *i += 1;
                        at_idx += 1;
                    }
                    Some(b']') => return Err(bad()),
                    _ => return Err(bad()),
                }
            }
        }
    }
}

fn prepare(
    raw: &[u8],
    raw_value: &Value,
    db: &Path,
    role: &str,
    item_id: &str,
    new_value: i64,
) -> Result<Prepared, String> {
    gate(raw_value, db)?;
    if !matches!(role, "pmc" | "scav") {
        return Err("native_write:bad_role".to_string());
    }
    if item_id.is_empty() || item_id.len() > 128 {
        return Err("native_write:item_id_invalid".to_string());
    }
    let items = load_templates(db)?;
    let list = raw_value
        .pointer(&format!("/characters/{}/Inventory/items", role))
        .and_then(Value::as_array)
        .ok_or_else(|| "native_write:inventory_shape_unknown".to_string())?;
    let mut hits = list
        .iter()
        .enumerate()
        .filter(|(_, it)| it.get("_id").and_then(Value::as_str) == Some(item_id));
    let (index, item) = hits
        .next()
        .ok_or_else(|| "native_write:item_not_found".to_string())?;
    if hits.next().is_some() {
        return Err("native_write:item_id_ambiguous".to_string());
    }
    let tpl = item
        .get("_tpl")
        .and_then(Value::as_str)
        .ok_or_else(|| "native_write:unsupported_item".to_string())?;
    let max = max_hp(&items, tpl).ok_or_else(|| "native_write:unsupported_item".to_string())?;
    let old = item
        .pointer("/upd/MedKit/HpResource")
        .and_then(Value::as_i64)
        .ok_or_else(|| "native_write:unsupported_item".to_string())?;
    if !(0..=max).contains(&old) {
        return Err("native_write:existing_value_out_of_range".to_string());
    }
    if !(0..=max).contains(&new_value) {
        return Err("native_write:value_out_of_range".to_string());
    }
    if new_value == old {
        return Err("native_write:no_change".to_string());
    }
    let bom = raw.starts_with(&[0xEF, 0xBB, 0xBF]) as usize * 3;
    let mut at = bom;
    let path = [
        Seg::Key("characters"),
        Seg::Key(role),
        Seg::Key("Inventory"),
        Seg::Key("items"),
        Seg::Index(index),
        Seg::Key("upd"),
        Seg::Key("MedKit"),
        Seg::Key("HpResource"),
    ];
    let (start, end) = locate(raw, &mut at, &path)?;
    let old_text = old.to_string();
    if &raw[start..end] != old_text.as_bytes() {
        return Err("native_write:unsupported_scalar_encoding".to_string());
    }
    let new_text = new_value.to_string();
    let mut patched = Vec::with_capacity(raw.len() + new_text.len());
    patched.extend_from_slice(&raw[..start]);
    patched.extend_from_slice(new_text.as_bytes());
    patched.extend_from_slice(&raw[end..]);
    // 字节层只动了旧数字 token；再做一次整棵 JSON 的语义核对，防定位器与解析器分歧。
    let after = decode_profile(&patched)?;
    let mut expected = raw_value.clone();
    *expected
        .pointer_mut(&format!(
            "/characters/{}/Inventory/items/{}/upd/MedKit/HpResource",
            role, index
        ))
        .ok_or_else(|| "native_write:scalar_span_lost".to_string())? = Value::from(new_value);
    if after != expected || decode_profile(raw)? != *raw_value {
        return Err("native_write:scalar_span_lost".to_string());
    }
    let locale = read_locale(db, "en");
    Ok(Prepared {
        preview: ScalarPreview {
            role: role.to_string(),
            item_id: item_id.to_string(),
            template_id: tpl.to_string(),
            item_name: display_name(&items, &locale, tpl),
            field: FIELD.to_string(),
            native_path: native_path(role, index),
            old_value: old,
            new_value,
            max_value: max,
            before_sha256: sha256_hex(raw),
            after_sha256: sha256_hex(&patched),
        },
        original: raw.to_vec(),
        patched,
    })
}

/// 纯只读预览：只读库/档并从内存算计划，不产生备份、日志或任何写盘。
pub fn preview_in_bytes(
    db: &Path,
    raw: &[u8],
    role: &str,
    item_id: &str,
    new_value: i64,
) -> Result<ScalarPreview, String> {
    let v = decode_profile(raw)?;
    Ok(prepare(raw, &v, db, role, item_id, new_value)?.preview)
}

pub(crate) fn backup_original(
    data_dir: &Path,
    target: &Path,
    bytes: &[u8],
) -> Result<PathBuf, String> {
    let key = crate::backup::profile_key(target)?;
    let dir = data_dir.join("backups").join(key);
    fs::create_dir_all(&dir).map_err(|_| "native_write:backup_failed".to_string())?;
    let stamp = chrono::Utc::now().format("%Y-%m-%dT%H-%M-%S-%3fZ");
    let seq = BACKUP_SEQ.fetch_add(1, Ordering::Relaxed);
    let name = if seq == 0 {
        format!("{}.json", stamp)
    } else {
        format!("{}-{}.json", stamp, seq)
    };
    let dest = dir.join(name);
    crate::atomic::write_atomic(&dest, bytes)
        .map_err(|_| "native_write:backup_failed".to_string())?;
    Ok(dest)
}

fn backup_original_exclusive_with(
    data_dir: &Path,
    target: &Path,
    bytes: &[u8],
    stamp: &str,
    counter: &AtomicU64,
) -> Result<PathBuf, String> {
    let failed = || "native_write:backup_failed".to_string();
    let key = crate::backup::profile_key(target).map_err(|_| failed())?;
    let dir = data_dir.join("backups").join(key);
    fs::create_dir_all(&dir).map_err(|_| failed())?;
    loop {
        let seq = counter.fetch_add(1, Ordering::Relaxed);
        let dest = dir.join(format!("{}-{}.json", stamp, seq));
        match crate::atomic::write_new(&dest, bytes) {
            Ok(()) => return Ok(dest),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return Err(failed()),
        }
    }
}

/// 排他创建一份原始备份：同一时间戳候选被占用时递增序号重试，绝不复用既有文件。
pub(crate) fn backup_original_exclusive(
    data_dir: &Path,
    target: &Path,
    bytes: &[u8],
) -> Result<PathBuf, String> {
    let stamp = chrono::Utc::now()
        .format("%Y-%m-%dT%H-%M-%S-%3fZ")
        .to_string();
    backup_original_exclusive_with(data_dir, target, bytes, &stamp, &EXCLUSIVE_BACKUP_SEQ)
}

fn verify_disk(
    path: &Path,
    expected_sha: &str,
    expected_value: i64,
    preview: &ScalarPreview,
) -> bool {
    let Ok(bytes) = fs::read(path) else {
        return false;
    };
    if sha256_hex(&bytes) != expected_sha {
        return false;
    }
    let Ok(v) = decode_profile(&bytes) else {
        return false;
    };
    v.pointer(&preview.native_path).and_then(Value::as_i64) == Some(expected_value)
}

fn journal_path(data_dir: &Path, target: &Path) -> PathBuf {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    target.to_string_lossy().hash(&mut h);
    data_dir.join(format!("{JOURNAL_PREFIX}{:016x}.json", h.finish()))
}

/// 只有 journal 目标/版本匹配、当前档仍等于本次写后版本且备份字节哈希吻合时才报告可撤回。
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
    if sha256_hex(&current) != j.sha_after {
        return false;
    }
    fs::read(&j.backup).is_ok_and(|backup| sha256_hex(&backup) == j.sha_before)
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
    if sha256_hex(&current) != after_sha {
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
    new_value: i64,
    expected_before_sha: &str,
    mut write_fn: F,
    mut verify_fn: V,
    mut restore_fn: R,
) -> Result<ScalarApplyResult, String>
where
    F: FnMut(&Path, &[u8]) -> std::io::Result<()>,
    V: FnMut(&Path, &str, i64, &ScalarPreview) -> bool,
    R: FnMut(&Path, &[u8]) -> std::io::Result<()>,
{
    let raw = fs::read(target).map_err(|_| "native_write:profile_unreadable".to_string())?;
    let before = sha256_hex(&raw);
    if expected_before_sha.is_empty() || before != expected_before_sha {
        return Err("native_write:profile_changed".to_string());
    }
    let raw_value = decode_profile(&raw)?;
    let p = prepare(&raw, &raw_value, db, role, item_id, new_value)?;
    let backup = backup_original(data_dir, target, &raw)?;
    let backup_bytes =
        fs::read(&backup).map_err(|_| "native_write:backup_verify_failed".to_string())?;
    if sha256_hex(&backup_bytes) != before || backup_bytes != raw {
        return Err("native_write:backup_verify_failed".to_string());
    }
    // 写入前最后复核：备份期间不允许 expected/current 漂移。检查与替换之间仍有
    // 跨进程 TOCTOU 窗口，应用锁不充当文件系统 CAS；失败补偿只拥有 after 时执行。
    let current = fs::read(target).map_err(|_| "native_write:profile_changed".to_string())?;
    if sha256_hex(&current) != before || current != raw {
        return Err("native_write:profile_changed".to_string());
    }
    let owned_restore = |restore: &mut R| {
        rollback_if_owned(target, &p.preview.after_sha256, &p.original, &mut *restore)
    };
    if write_fn(target, &p.patched).is_err() {
        if fs::read(target).is_ok_and(|bytes| bytes == p.original) {
            return Err("native_write:write_failed".to_string());
        }
        // Err 可能是撕裂写、替换成功后的回报失败或外部改动；只在字节完整等于本次
        // after 时回收。撕裂/未知字节不是“拥有”，保留现场并上抛严重恢复告警。
        let outcome = owned_restore(&mut restore_fn);
        return Err(rollback_error(
            outcome,
            "native_write:write_failed_rolled_back",
            "native_write:write_failed_rollback_skipped",
            "native_write:write_failed_rollback_failed",
        ));
    }
    if !verify_fn(target, &p.preview.after_sha256, new_value, &p.preview) {
        let outcome = owned_restore(&mut restore_fn);
        return Err(rollback_error(
            outcome,
            "native_write:verify_failed_rolled_back",
            "native_write:verify_failed_rollback_skipped",
            "native_write:verify_failed_rollback_failed",
        ));
    }
    let journal = Journal {
        version: 1,
        target: target.to_string_lossy().to_string(),
        backup: backup.to_string_lossy().to_string(),
        sha_before: before.clone(),
        sha_after: p.preview.after_sha256.clone(),
        role: role.to_string(),
        item_id: item_id.to_string(),
        old_value: p.preview.old_value,
        new_value,
        at_ms: chrono::Utc::now().timestamp_millis(),
    };
    let jbytes = match serde_json::to_vec(&journal) {
        Ok(bytes) => bytes,
        Err(_) => {
            let outcome = owned_restore(&mut restore_fn);
            return Err(rollback_error(
                outcome,
                "native_write:journal_failed_rolled_back",
                "native_write:journal_failed_rollback_skipped",
                "native_write:journal_failed_rollback_failed",
            ));
        }
    };
    // 已知崩溃窗口：目标替换成功、journal 尚未落盘时进程退出，会保留新字节但没有撤回点；
    // list 据盘面如实返回 undo_available=false，而不是凭上次成功缓存一个假撤回按钮。
    if crate::atomic::write_atomic(&journal_path(data_dir, target), &jbytes).is_err() {
        let outcome = owned_restore(&mut restore_fn);
        return Err(rollback_error(
            outcome,
            "native_write:journal_failed_rolled_back",
            "native_write:journal_failed_rollback_skipped",
            "native_write:journal_failed_rollback_failed",
        ));
    }
    Ok(ScalarApplyResult {
        preview: p.preview,
        backup_path: backup.to_string_lossy().to_string(),
    })
}

/// 事务核心（纯路径，测试可直接注入写入器）：备份 → 核对原档未变 → 原子写 → 重读复验 → 记撤回点。
pub fn apply_at(
    target: &Path,
    db: &Path,
    data_dir: &Path,
    role: &str,
    item_id: &str,
    new_value: i64,
    expected_before_sha: &str,
) -> Result<ScalarApplyResult, String> {
    apply_at_impl(
        target,
        db,
        data_dir,
        role,
        item_id,
        new_value,
        expected_before_sha,
        |p, b| crate::atomic::write_atomic(p, b),
        verify_disk,
        |p, b| crate::atomic::write_atomic(p, b),
    )
}

/// 撤回只恢复刚写入且此后未被别人改过的那一版；成功/失败都不丢弃原备份。
pub fn undo_at(target: &Path, data_dir: &Path) -> Result<ScalarUndoResult, String> {
    let jpath = journal_path(data_dir, target);
    if !jpath.is_file() {
        return Err("native_write:nothing_to_undo".to_string());
    }
    let jbytes = fs::read(&jpath).map_err(|_| "native_write:journal_invalid".to_string())?;
    let j: Journal =
        serde_json::from_slice(&jbytes).map_err(|_| "native_write:journal_invalid".to_string())?;
    if j.version != 1 || Path::new(&j.target) != target {
        return Err("native_write:journal_invalid".to_string());
    }
    let current = fs::read(target).map_err(|_| "native_write:undo_conflict".to_string())?;
    if sha256_hex(&current) != j.sha_after {
        return Err("native_write:undo_conflict".to_string());
    }
    let backup = fs::read(&j.backup).map_err(|_| "native_write:backup_unavailable".to_string())?;
    if sha256_hex(&backup) != j.sha_before {
        return Err("native_write:backup_corrupt".to_string());
    }
    match rollback_if_owned(target, &j.sha_after, &backup, |p, b| {
        crate::atomic::write_atomic(p, b)
    }) {
        RollbackOutcome::Restored => {}
        RollbackOutcome::Skipped => return Err("native_write:undo_conflict".to_string()),
        RollbackOutcome::Failed => return Err("native_write:restore_failed".to_string()),
    }
    let restored =
        fs::read(target).map_err(|_| "native_write:verify_after_restore_failed".to_string())?;
    if sha256_hex(&restored) != j.sha_before {
        return Err("native_write:verify_after_restore_failed".to_string());
    }
    let _ = fs::remove_file(&jpath);
    Ok(ScalarUndoResult {
        role: j.role,
        item_id: j.item_id,
        field: FIELD.to_string(),
        restored_value: j.old_value,
        profile_sha256: j.sha_before,
    })
}

pub(crate) fn lock_op() -> Result<std::sync::MutexGuard<'static, ()>, String> {
    OP_LOCK.lock().map_err(|_| "native_write:busy".to_string())
}

pub(crate) fn app_data(app: &AppHandle) -> Result<PathBuf, String> {
    app.path()
        .app_data_dir()
        .map_err(|_| "native_write:app_data_unavailable".to_string())
}

pub(crate) fn selected_path(app: &AppHandle, id: &str) -> Result<PathBuf, String> {
    if crate::profile::get_current_profile_id(app).as_deref() != Some(id) {
        return Err("native_write:not_current_profile".to_string());
    }
    crate::native::profile_path(app, id)
}

#[tauri::command]
pub async fn native_scalar_list(app: AppHandle, id: String) -> Result<ScalarInventory, String> {
    let _guard = lock_op()?;
    let path = selected_path(&app, &id)?;
    let raw = fs::read(&path).map_err(|_| "native_write:profile_unreadable".to_string())?;
    let v = decode_profile(&raw)?;
    let db = crate::native::db_root(&app)?;
    let lang = crate::server::data_language(&app, Some(&v));
    let mut inventory = inventory_loaded(&raw, &v, &db, &lang)?;
    inventory.undo_available = app_data(&app)
        .ok()
        .is_some_and(|dir| undo_available_for(&path, &dir));
    Ok(inventory)
}

#[tauri::command]
pub async fn native_scalar_preview(
    app: AppHandle,
    id: String,
    role: String,
    item_id: String,
    new_value: i64,
) -> Result<ScalarPreview, String> {
    let _guard = lock_op()?;
    let path = selected_path(&app, &id)?;
    let raw = fs::read(&path).map_err(|_| "native_write:profile_unreadable".to_string())?;
    let v = decode_profile(&raw)?;
    let db = crate::native::db_root(&app)?;
    Ok(prepare(&raw, &v, &db, &role, &item_id, new_value)?.preview)
}

#[tauri::command]
pub async fn native_scalar_apply(
    app: AppHandle,
    id: String,
    role: String,
    item_id: String,
    new_value: i64,
    expected_before_sha256: String,
) -> Result<ScalarApplyResult, String> {
    let _guard = lock_op()?;
    let target = selected_path(&app, &id)?;
    let db = crate::native::db_root(&app)?;
    let data_dir = app_data(&app)?;
    apply_at(
        &target,
        &db,
        &data_dir,
        &role,
        &item_id,
        new_value,
        &expected_before_sha256,
    )
}

#[tauri::command]
pub async fn native_scalar_undo(app: AppHandle, id: String) -> Result<ScalarUndoResult, String> {
    let _guard = lock_op()?;
    if crate::profile::get_current_profile_id(&app).is_none() {
        return Err("native_write:nothing_to_undo".to_string());
    }
    let target = selected_path(&app, &id)?;
    undo_at(&target, &app_data(&app)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MED_A: &str = "tplMedA";
    const MED_B: &str = "tplMedB";

    fn scratch(name: &str) -> PathBuf {
        // crate 的 target 目录在工作区内，比系统临时目录更稳定（本机沙箱会收紧 TEMP 的写权限）。
        let d = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("phx-native-write-{}-{}", std::process::id(), name));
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
            MED_A: {"_id":MED_A,"_name":"medkit_ai2","_parent":"root","_type":"Item","_props":{"MaxHpResource":100}},
            MED_B: {"_id":MED_B,"_name":"bandage","_parent":"root","_type":"Item","_props":{"MaxHpResource":2}},
            "junk": {"_id":"junk","_name":"junk","_parent":"root","_type":"Item","_props":{"MaxHpResource":"no"}}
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
            br#"{"tplMedA Name":"AI-2 medkit","tplMedB Name":"Army bandage"}"#,
        );
        db
    }

    fn raw_profile() -> Vec<u8> {
        // 刻意混入 BOM、CRLF、空行、转义键、非 ASCII、超大未知整数与小数；它们都必须按字节保留。
        let s = "{\r\n  \"info\": {\"未知\": \"保留\\n转义\"},\r\n  \"spt\": {\"version\": \"5.0.0 - private-nick-不能外传\"},\r\n  \"big\": 18446744073709551615,\r\n  \"ratio\": 1.25,\r\n  \"characters\": {\r\n    \"pmc\": {\"Inventory\": {\"items\": [\r\n      {\"_id\":\"root\",\"_tpl\":\"hideout\"},\r\n      {\"_id\":\"m1\",\"_tpl\":\"tplMedA\",\"upd\":{\"Med\\u004bit\":{\"HpResource\": 100}}},\r\n      {\"_id\":\"m2\",\"_tpl\":\"tplMedB\",\"upd\":{\"MedKit\":{\"HpResource\":2}}},\r\n      {\"_id\":\"m3\",\"_tpl\":\"junk\",\"upd\":{\"StackObjectsCount\":5}}\r\n    ]}},\r\n    \"scav\": {\"Inventory\": {\"items\": []}}\r\n  }\r\n}\r\n";
        let mut b = vec![0xEF, 0xBB, 0xBF];
        b.extend_from_slice(s.as_bytes());
        b
    }

    fn rc(raw: &[u8]) -> String {
        sha256_hex(raw)
    }

    #[test]
    fn inventory_lists_only_existing_medkit_resource_fields() {
        let root = scratch("list");
        let db = make_db(&root);
        let raw = raw_profile();
        let inv = inspect_inventory(&db, &raw, "en").unwrap();
        assert_eq!(inv.field, FIELD);
        assert_eq!(inv.profile_sha256, rc(&raw));
        assert_eq!(inv.candidates.len(), 2);
        assert_eq!(
            (
                inv.candidates[0].role.as_str(),
                inv.candidates[0].item_id.as_str()
            ),
            ("pmc", "m1")
        );
        assert_eq!(
            (inv.candidates[0].value, inv.candidates[0].max_value),
            (100, 100)
        );
        assert_eq!(inv.candidates[0].item_name, "AI-2 medkit");
        assert_eq!(
            (
                inv.candidates[1].item_id.as_str(),
                inv.candidates[1].value,
                inv.candidates[1].max_value
            ),
            ("m2", 2, 2)
        );
        let json = serde_json::to_value(&inv).unwrap();
        assert_eq!(json["undoAvailable"], false);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn preview_replaces_only_integer_token_and_keeps_every_other_byte() {
        let root = scratch("preview");
        let db = make_db(&root);
        let raw = raw_profile();
        let p = preview_in_bytes(&db, &raw, "pmc", "m1", 83).unwrap();
        assert_eq!((p.old_value, p.new_value, p.max_value), (100, 83, 100));
        assert_eq!(p.field, FIELD);
        assert_eq!(
            p.native_path,
            "/characters/pmc/Inventory/items/1/upd/MedKit/HpResource"
        );
        assert_eq!(p.before_sha256, rc(&raw));
        let mut expected = raw.clone();
        let needle = b"\"HpResource\": 100";
        let at = expected
            .windows(needle.len())
            .position(|w| w == needle)
            .unwrap();
        let start = at + "\"HpResource\": ".len();
        expected.splice(start..start + 3, b"83".iter().copied());
        assert_eq!(p.after_sha256, rc(&expected));
        assert_eq!(&raw[..start], &expected[..start]);
        assert_eq!(&raw[start + 3..], &expected[start + 2..]);
        assert_eq!(&expected[..3], &[0xEF, 0xBB, 0xBF]);
        assert!(String::from_utf8_lossy(&expected).contains("18446744073709551615"));
        assert!(String::from_utf8_lossy(&expected).contains("Med\\u004bit"));
        // 同长度数字也走同一路径。
        let p2 = preview_in_bytes(&db, &raw, "pmc", "m2", 1).unwrap();
        let mut expected2 = raw.clone();
        let at2 = expected2.windows(2).position(|w| w == b":2").unwrap();
        expected2[at2 + 1] = b'1';
        assert_eq!(p2.after_sha256, rc(&expected2));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn preview_rejects_range_noop_wrong_targets_and_gate_mismatch() {
        let root = scratch("reject");
        let db = make_db(&root);
        let raw = raw_profile();
        assert_eq!(
            preview_in_bytes(&db, &raw, "pmc", "m1", 101).unwrap_err(),
            "native_write:value_out_of_range"
        );
        assert_eq!(
            preview_in_bytes(&db, &raw, "pmc", "m1", -1).unwrap_err(),
            "native_write:value_out_of_range"
        );
        assert_eq!(
            preview_in_bytes(&db, &raw, "pmc", "m1", 100).unwrap_err(),
            "native_write:no_change"
        );
        assert_eq!(
            preview_in_bytes(&db, &raw, "pmc", "ghost", 50).unwrap_err(),
            "native_write:item_not_found"
        );
        assert_eq!(
            preview_in_bytes(&db, &raw, "pmc", "m3", 1).unwrap_err(),
            "native_write:unsupported_item"
        );
        assert_eq!(
            preview_in_bytes(&db, &raw, "scav", "m1", 50).unwrap_err(),
            "native_write:item_not_found"
        );
        assert_eq!(
            preview_in_bytes(&db, &raw, "both", "m1", 50).unwrap_err(),
            "native_write:bad_role"
        );
        let bad_ver = raw_profile();
        let bad_ver = String::from_utf8_lossy(&bad_ver).replace("5.0.0", "4.1.6");
        assert_eq!(
            preview_in_bytes(&db, bad_ver.as_bytes(), "pmc", "m1", 50).unwrap_err(),
            "native_write:gate_blocked"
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
        let p = preview_in_bytes(&db, &raw, "pmc", "m1", 42).unwrap();
        let done = apply_at(&target, &db, &data, "pmc", "m1", 42, &p.before_sha256).unwrap();
        assert_eq!(done.preview, p);
        let after = fs::read(&target).unwrap();
        assert_eq!(rc(&after), p.after_sha256);
        assert_ne!(after, raw);
        let obj: Value = decode_profile(&after).unwrap();
        assert_eq!(
            obj.pointer(&p.native_path).and_then(Value::as_i64),
            Some(42)
        );
        assert_eq!(
            obj.pointer("/characters/pmc/Inventory/items/2/upd/MedKit/HpResource")
                .and_then(Value::as_i64),
            Some(2)
        );
        assert_eq!(obj["info"]["未知"], "保留\n转义");
        assert_eq!(obj["big"], serde_json::json!(18446744073709551615u64));
        assert_eq!(obj["ratio"], serde_json::json!(1.25));
        let journal = journal_path(&data, &target);
        assert!(journal.is_file());
        assert!(undo_available_for(&target, &data));
        assert_eq!(fs::read(&done.backup_path).unwrap(), raw);
        let undone = undo_at(&target, &data).unwrap();
        assert_eq!(
            (undone.restored_value, undone.profile_sha256.as_str()),
            (100, p.before_sha256.as_str())
        );
        assert_eq!(fs::read(&target).unwrap(), raw);
        assert!(!journal.exists());
        assert!(!undo_available_for(&target, &data));
        assert_eq!(fs::read(&done.backup_path).unwrap(), raw);
        assert_eq!(
            undo_at(&target, &data).unwrap_err(),
            "native_write:nothing_to_undo"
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
        let err = apply_at(&target, &db, &data, "pmc", "m1", 7, &"0".repeat(64)).unwrap_err();
        assert_eq!(err, "native_write:profile_changed");
        assert_eq!(fs::read(&target).unwrap(), raw);
        assert!(!data.exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn failed_backup_blocks_the_write() {
        let root = scratch("backupfail");
        let db = make_db(&root);
        let raw = raw_profile();
        let target = root.join("profile.json");
        let not_a_dir = root.join("appdata-is-file");
        write(&target, &raw);
        write(&not_a_dir, b"x");
        let before = rc(&raw);
        assert_eq!(
            apply_at(&target, &db, &not_a_dir, "pmc", "m1", 7, &before).unwrap_err(),
            "native_write:backup_failed"
        );
        assert_eq!(fs::read(&target).unwrap(), raw);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn exclusive_backup_skips_existing_candidate_and_preserves_bytes() {
        let root = scratch("backup-exclusive");
        let target = root.join("work/profile.json");
        let data = root.join("appdata");
        let key = crate::backup::profile_key(&target).unwrap();
        let dir = data.join("backups").join(key);
        let stamp = "2026-12-17T03-30-00-123Z";
        let occupied = dir.join(format!("{}-0.json", stamp));
        write(&occupied, b"existing backup stays intact");
        let payload = raw_profile();
        let counter = AtomicU64::new(0);

        let actual =
            backup_original_exclusive_with(&data, &target, &payload, stamp, &counter).unwrap();

        assert_eq!(actual, dir.join(format!("{}-1.json", stamp)));
        assert_ne!(actual, occupied);
        assert_eq!(counter.load(Ordering::Relaxed), 2);
        assert_eq!(
            fs::read(&occupied).unwrap(),
            b"existing backup stays intact"
        );
        assert_eq!(fs::read(&actual).unwrap(), payload);

        let direct = backup_original_exclusive(&data, &target, &payload).unwrap();
        assert_ne!(direct, actual);
        assert_eq!(fs::read(&direct).unwrap(), payload);
        assert_eq!(
            fs::read(&occupied).unwrap(),
            b"existing backup stays intact"
        );
        assert_eq!(fs::read(&actual).unwrap(), payload);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn failed_reverify_rolls_back_exact_original() {
        let root = scratch("verifyfail");
        let db = make_db(&root);
        let raw = raw_profile();
        let target = root.join("profile.json");
        let data = root.join("appdata");
        write(&target, &raw);
        let p = preview_in_bytes(&db, &raw, "pmc", "m1", 31).unwrap();
        let mut calls = 0;
        let err = apply_at_impl(
            &target,
            &db,
            &data,
            "pmc",
            "m1",
            31,
            &p.before_sha256,
            |path, bytes| {
                calls += 1;
                crate::atomic::write_atomic(path, bytes)
            },
            |_, _, _, _| false,
            |p, b| crate::atomic::write_atomic(p, b),
        )
        .err()
        .unwrap();
        assert_eq!(err, "native_write:verify_failed_rolled_back");
        assert_eq!(calls, 1);
        assert_eq!(fs::read(&target).unwrap(), raw);
        assert!(!journal_path(&data, &target).exists());
        assert!(!undo_available_for(&target, &data));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn verify_failure_preserves_bytes_when_owner_no_longer_matches() {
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
            "m1",
            31,
            &rc(&raw),
            |path, bytes| {
                let mut bad = bytes.to_vec();
                bad.push(b' ');
                crate::atomic::write_atomic(path, &bad)
            },
            |_, _, _, _| false,
            |p, b| crate::atomic::write_atomic(p, b),
        )
        .unwrap_err();
        assert_eq!(err, "native_write:verify_failed_rollback_skipped");
        let kept = fs::read(&target).unwrap();
        assert_ne!(kept, raw);
        assert!(kept.ends_with(b" "));
        assert!(!journal_path(&data, &target).exists());
        assert!(!undo_available_for(&target, &data));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn failed_write_only_reclaims_owned_after_without_journal() {
        let root = scratch("write-fails");
        let db = make_db(&root);
        let raw = raw_profile();
        let before = rc(&raw);
        let target = root.join("profile.json");
        let data = root.join("appdata");
        write(&target, &raw);
        let err = apply_at_impl(
            &target,
            &db,
            &data,
            "pmc",
            "m1",
            7,
            &before,
            |_, _| Err(std::io::Error::other("injected")),
            |_, _, _, _| true,
            |p, b| crate::atomic::write_atomic(p, b),
        )
        .unwrap_err();
        assert_eq!(err, "native_write:write_failed");
        assert_eq!(fs::read(&target).unwrap(), raw);
        assert!(!journal_path(&data, &target).exists());
        // 撕裂写不等于本次 after：补偿不拥有它，保留现场并由调用方显示严重恢复告警。
        let err = apply_at_impl(
            &target,
            &db,
            &data,
            "pmc",
            "m1",
            7,
            &before,
            |path, _| {
                crate::atomic::write_atomic(path, b"torn-write")?;
                Err(std::io::Error::other("injected after torn write"))
            },
            |_, _, _, _| true,
            |p, b| crate::atomic::write_atomic(p, b),
        )
        .unwrap_err();
        assert_eq!(err, "native_write:write_failed_rollback_skipped");
        assert_eq!(fs::read(&target).unwrap(), b"torn-write");
        assert!(!journal_path(&data, &target).exists());
        // 写者已经完整落盘本次 after 后才报错时，文件仍归本次操作所有，可安全还原。
        write(&target, &raw);
        let err = apply_at_impl(
            &target,
            &db,
            &data,
            "pmc",
            "m1",
            7,
            &before,
            |path, bytes| {
                crate::atomic::write_atomic(path, bytes)?;
                Err(std::io::Error::other("injected after owned write"))
            },
            |_, _, _, _| true,
            |p, b| crate::atomic::write_atomic(p, b),
        )
        .unwrap_err();
        assert_eq!(err, "native_write:write_failed_rolled_back");
        assert_eq!(fs::read(&target).unwrap(), raw);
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
        let p = preview_in_bytes(&db, &raw, "pmc", "m1", 31).unwrap();
        let err = apply_at_impl(
            &target,
            &db,
            &data,
            "pmc",
            "m1",
            31,
            &rc(&raw),
            |path, bytes| crate::atomic::write_atomic(path, bytes),
            |_, _, _, _| false,
            |_, _| Err(std::io::Error::other("injected rollback failure")),
        )
        .unwrap_err();
        assert_eq!(err, "native_write:verify_failed_rollback_failed");
        assert_eq!(rc(&fs::read(&target).unwrap()), p.after_sha256);
        assert!(!journal_path(&data, &target).exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn journal_failure_never_overwrites_external_progress_and_separates_rollback_failure() {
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
            "m1",
            9,
            &rc(&raw),
            |path, bytes| crate::atomic::write_atomic(path, bytes),
            |path, _, _, _| {
                crate::atomic::write_atomic(path, b"external-save").unwrap();
                true
            },
            |p, b| crate::atomic::write_atomic(p, b),
        )
        .unwrap_err();
        assert_eq!(err, "native_write:journal_failed_rollback_skipped");
        assert_eq!(fs::read(&target).unwrap(), b"external-save");
        assert!(!undo_available_for(&target, &data));
        // 同样 journal 失败但盘面仍等于本次 after，还原动作本身失败必须单独上抛严重码。
        write(&target, &raw);
        let err = apply_at_impl(
            &target,
            &db,
            &data,
            "pmc",
            "m1",
            9,
            &rc(&raw),
            |path, bytes| crate::atomic::write_atomic(path, bytes),
            |_, _, _, _| true,
            |_, _| Err(std::io::Error::other("injected rollback failure")),
        )
        .unwrap_err();
        assert_eq!(err, "native_write:journal_failed_rollback_failed");
        assert_ne!(fs::read(&target).unwrap(), raw);
        assert!(!undo_available_for(&target, &data));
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
        let before = rc(&raw);
        let err = apply_at(&target, &db, &data, "pmc", "m1", 9, &before).unwrap_err();
        assert_eq!(err, "native_write:journal_failed_rolled_back");
        assert_eq!(fs::read(&target).unwrap(), raw);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn undo_refuses_to_overwrite_later_changes_and_keeps_journal() {
        let root = scratch("conflict");
        let db = make_db(&root);
        let raw = raw_profile();
        let target = root.join("profile.json");
        let data = root.join("appdata");
        write(&target, &raw);
        let done = apply_at(&target, &db, &data, "pmc", "m1", 8, &rc(&raw)).unwrap();
        let mut after_game_save = fs::read(&target).unwrap();
        after_game_save.extend_from_slice(b"\r\n");
        write(&target, &after_game_save);
        assert_eq!(
            undo_at(&target, &data).unwrap_err(),
            "native_write:undo_conflict"
        );
        assert_eq!(fs::read(&target).unwrap(), after_game_save);
        assert!(journal_path(&data, &target).is_file());
        assert!(!undo_available_for(&target, &data));
        assert_eq!(fs::read(&done.backup_path).unwrap(), raw);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn undo_refuses_corrupt_backup_without_touching_profile() {
        let root = scratch("corruptbackup");
        let db = make_db(&root);
        let raw = raw_profile();
        let target = root.join("profile.json");
        let data = root.join("appdata");
        write(&target, &raw);
        let done = apply_at(&target, &db, &data, "pmc", "m1", 8, &rc(&raw)).unwrap();
        write(Path::new(&done.backup_path), b"tampered");
        let written = fs::read(&target).unwrap();
        assert_eq!(
            undo_at(&target, &data).unwrap_err(),
            "native_write:backup_corrupt"
        );
        assert_eq!(fs::read(&target).unwrap(), written);
        assert!(journal_path(&data, &target).is_file());
        assert!(!undo_available_for(&target, &data));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn undo_available_reflects_disk_and_backup_and_undo_is_isolated_per_target() {
        let root = scratch("undo-isolation");
        let db = make_db(&root);
        let raw = raw_profile();
        let target_a = root.join("work/profile-a.json");
        let target_b = root.join("work/profile-b.json");
        let data = root.join("work/appdata");
        write(&target_a, &raw);
        write(&target_b, &raw);
        assert!(!undo_available_for(&target_a, &data));
        let p_a = preview_in_bytes(&db, &raw, "pmc", "m1", 42).unwrap();
        let done_a = apply_at(&target_a, &db, &data, "pmc", "m1", 42, &rc(&raw)).unwrap();
        assert!(undo_available_for(&target_a, &data));
        let p_b = preview_in_bytes(&db, &raw, "pmc", "m1", 7).unwrap();
        let done_b = apply_at(&target_b, &db, &data, "pmc", "m1", 7, &rc(&raw)).unwrap();
        assert!(undo_available_for(&target_a, &data));
        assert!(undo_available_for(&target_b, &data));
        let ja = journal_path(&data, &target_a);
        let jb = journal_path(&data, &target_b);
        assert_ne!(ja, jb);
        assert!(ja.is_file() && jb.is_file());
        let after_a = fs::read(&target_a).unwrap();
        let after_b = fs::read(&target_b).unwrap();
        assert_eq!(rc(&after_a), p_a.after_sha256);
        assert_eq!(rc(&after_b), p_b.after_sha256);
        // 任一方后续新进度或备份损坏只让其自身撤回失效，不覆盖另一方撤回点。
        write(&target_b, b"profile-b-later-save");
        assert!(undo_available_for(&target_a, &data));
        assert!(!undo_available_for(&target_b, &data));
        write(&target_b, &after_b);
        let backup_b = PathBuf::from(&done_b.backup_path);
        let good_backup_b = fs::read(&backup_b).unwrap();
        write(&backup_b, b"tampered");
        assert!(undo_available_for(&target_a, &data));
        assert!(!undo_available_for(&target_b, &data));
        assert_eq!(
            undo_at(&target_b, &data).unwrap_err(),
            "native_write:backup_corrupt"
        );
        assert_eq!(fs::read(&target_b).unwrap(), after_b);
        write(&backup_b, &good_backup_b);
        assert!(undo_available_for(&target_b, &data));
        undo_at(&target_a, &data).unwrap();
        assert_eq!(fs::read(&target_a).unwrap(), raw);
        assert_eq!(fs::read(&target_b).unwrap(), after_b);
        assert!(!ja.exists() && jb.is_file());
        assert!(!undo_available_for(&target_a, &data));
        assert!(undo_available_for(&target_b, &data));
        assert_eq!(fs::read(&done_a.backup_path).unwrap(), raw);
        undo_at(&target_b, &data).unwrap();
        assert_eq!(fs::read(&target_b).unwrap(), raw);
        assert!(!jb.exists());
        assert!(!undo_available_for(&target_b, &data));
        let _ = fs::remove_dir_all(root);
    }
}
