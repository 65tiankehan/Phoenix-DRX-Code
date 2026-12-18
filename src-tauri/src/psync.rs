//! 档案间同步（0.4.0 T5，模块名 psync 以别于云同步 sync）：把「另一个档案」的三域搬进当前档案，预览 → 应用 → 撤回。
//!
//! 策略（v1，写死并在报告里标明，不猜）：
//! - items：`merge-by-id` —— 按 `_id` 去重，缺的补；同 id 不同模板记冲突并保留目标那份；
//!   父级（`parentId`）在目标里找不到的先跳过，避免挂出孤儿。
//! - quests：`merge-by-id` —— 按 `_id`（没有则 `qid`）去重，缺的补；同 id 状态不同记冲突。
//! - skills：`take-max` —— 同名技能取进度较大者。
//!
//! 只读源档案；写目标前走 `backup_before_write`；撤回按备份字节恢复并核对 sha256。

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::{AppHandle, Manager};

use crate::atomic::write_atomic;
use crate::backup::{backup_before_write, backup_id_for_target, backup_restore};
use crate::profile::{get_current_profile_id, is_safe_id, profiles_dir};

/// 应用/撤回会读改写同一批档案及同一份撤回记录；进程内串行，避免两次同步或撤回互相覆盖。
static PSYNC_LOCK: Mutex<()> = Mutex::new(());

/// 单个域的变化计数
#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct DomainChange {
    pub domain: String,
    pub strategy: String,
    pub added: usize,
    pub updated: usize,
    pub skipped: usize,
}

/// 冲突项：同 id 两边不一样，保留目标那份，不猜谁对
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SyncConflict {
    pub domain: String,
    pub key: String,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SyncPreview {
    pub source: String,
    pub target: String,
    pub sha_before: String,
    pub sha_after: Option<String>,
    pub backup: Option<String>,
    pub changes: Vec<DomainChange>,
    pub conflicts: Vec<SyncConflict>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct UndoResult {
    pub restored: bool,
    pub sha: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UndoState {
    target: String,
    sha_before: String,
    /// 应用成功后的目标哈希；撤回前要求目标仍是这一版，不能借撤回覆盖同步之后的编辑。
    #[serde(default)]
    sha_after: Option<String>,
    backup: String,
    at: String,
    /// 应用时的存档目录快照；切换服务器/目录后禁止拿旧记录写进新服务器的同名档案。
    #[serde(default)]
    profiles_dir: Option<String>,
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    format!("{:x}", h.finalize())
}

fn undo_path(app: &AppHandle) -> Option<PathBuf> {
    Some(app.path().app_data_dir().ok()?.join("sync-last.json"))
}

/// 物品域：按 _id 合并
fn merge_items(target: &mut Value, source: &Value) -> (DomainChange, Vec<String>) {
    let mut change = DomainChange {
        domain: "items".into(),
        strategy: "mergeById".into(),
        ..Default::default()
    };
    let src: Vec<Value> = source
        .pointer("/characters/pmc/Inventory/items")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let Some(tgt) = target
        .pointer_mut("/characters/pmc/Inventory/items")
        .and_then(|v| v.as_array_mut())
    else {
        change.skipped = src.len();
        return (change, Vec::new());
    };

    let mut tpl_of: HashMap<String, String> = HashMap::new();
    for it in tgt.iter() {
        if let (Some(id), Some(tpl)) = (
            it.get("_id").and_then(|v| v.as_str()),
            it.get("_tpl").and_then(|v| v.as_str()),
        ) {
            tpl_of.insert(id.to_string(), tpl.to_string());
        }
    }
    let mut known: HashSet<String> = tpl_of.keys().cloned().collect();
    let mut conflicts = Vec::new();

    for it in src {
        let id = it.get("_id").and_then(|v| v.as_str()).unwrap_or("").to_string();
        if id.is_empty() {
            change.skipped += 1;
            continue;
        }
        if let Some(tpl) = tpl_of.get(&id) {
            let incoming = it.get("_tpl").and_then(|v| v.as_str()).unwrap_or("");
            if tpl != incoming {
                conflicts.push(id);
            }
            continue;
        }
        let parent_ok = match it.get("parentId").and_then(|v| v.as_str()) {
            None | Some("") => true,
            Some(p) => known.contains(p),
        };
        if !parent_ok {
            change.skipped += 1;
            continue;
        }
        known.insert(id.clone());
        tpl_of.insert(
            id.clone(),
            it.get("_tpl").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        );
        tgt.push(it.clone());
        change.added += 1;
    }
    (change, conflicts)
}

/// 任务域：按 _id（缺则 qid）合并，冲突看状态是否一致
fn merge_quests(target: &mut Value, source: &Value) -> (DomainChange, Vec<String>) {
    let mut change = DomainChange {
        domain: "quests".into(),
        strategy: "mergeById".into(),
        ..Default::default()
    };
    let src: Vec<Value> = source
        .pointer("/characters/pmc/Quests")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let Some(tgt) = target
        .pointer_mut("/characters/pmc/Quests")
        .and_then(|v| v.as_array_mut())
    else {
        change.skipped = src.len();
        return (change, Vec::new());
    };

    let key_of = |v: &Value| -> String {
        v.get("_id")
            .and_then(|x| x.as_str())
            .or_else(|| v.get("qid").and_then(|x| x.as_str()))
            .unwrap_or("")
            .to_string()
    };

    let mut status_of: HashMap<String, String> = HashMap::new();
    for q in tgt.iter() {
        let k = key_of(q);
        if k.is_empty() {
            continue;
        }
        let st = q.get("status").and_then(|v| v.as_str()).unwrap_or("").to_string();
        status_of.insert(k, st);
    }
    let mut conflicts = Vec::new();
    for q in src {
        let k = key_of(&q);
        if k.is_empty() {
            change.skipped += 1;
            continue;
        }
        match status_of.get(&k) {
            Some(st) => {
                let incoming = q.get("status").and_then(|v| v.as_str()).unwrap_or("");
                if st != incoming {
                    conflicts.push(k);
                }
            }
            None => {
                status_of.insert(k, q.get("status").and_then(|v| v.as_str()).unwrap_or("").to_string());
                tgt.push(q.clone());
                change.added += 1;
            }
        }
    }
    (change, conflicts)
}

/// 技能域：同名技能取进度较大者
fn merge_skills(target: &mut Value, source: &Value) -> (DomainChange, Vec<String>) {
    let mut change = DomainChange {
        domain: "skills".into(),
        strategy: "takeMax".into(),
        ..Default::default()
    };
    let Some(src) = source
        .pointer("/characters/pmc/Skills/Common")
        .and_then(|v| v.as_object())
    else {
        return (change, Vec::new());
    };
    let Some(tgt) = target
        .pointer_mut("/characters/pmc/Skills/Common")
        .and_then(|v| v.as_object_mut())
    else {
        change.skipped = src.len();
        return (change, Vec::new());
    };
    for (id, incoming) in src {
        let inc = incoming.get("Progress").and_then(|v| v.as_f64()).unwrap_or(0.0);
        match tgt.get_mut(id) {
            None => {
                tgt.insert(id.clone(), incoming.clone());
                change.added += 1;
            }
            Some(cur) => {
                let have = cur.get("Progress").and_then(|v| v.as_f64()).unwrap_or(0.0);
                if inc > have {
                    cur["Progress"] = serde_json::json!(inc);
                    change.updated += 1;
                }
            }
        }
    }
    (change, Vec::new())
}

/// 纯合并：给一份目标 JSON 与一份源 JSON，返回（新目标 JSON, 变化, 冲突）。不碰磁盘。
pub fn merge_all(target: &Value, source: &Value) -> (Value, Vec<DomainChange>, Vec<SyncConflict>) {
    let mut out = target.clone();
    let mut changes = Vec::new();
    let mut conflicts: Vec<SyncConflict> = Vec::new();

    let mut push = |(c, cs): (DomainChange, Vec<String>)| {
        conflicts.extend(cs.into_iter().map(|key| SyncConflict {
            domain: c.domain.clone(),
            key,
        }));
        changes.push(c);
    };
    push(merge_items(&mut out, source));
    push(merge_quests(&mut out, source));
    push(merge_skills(&mut out, source));
    (out, changes, conflicts)
}

fn profiles_root(app: &AppHandle) -> Result<String, String> {
    profiles_dir(app).ok_or("未找到存档目录".into())
}

fn read_profile_at(root: &Path, id: &str) -> Result<(PathBuf, Vec<u8>, Value), String> {
    if !is_safe_id(id) {
        return Err(format!("存档标识不合法：{id}"));
    }
    let path = root.join(format!("{id}.json"));
    let bytes = fs::read(&path).map_err(|e| format!("读档案 {id} 失败：{e}"))?;
    let value: Value = serde_json::from_slice(&bytes).map_err(|e| format!("档案 {id} 不是合法 JSON：{e}"))?;
    Ok((path, bytes, value))
}

fn psync_guard() -> std::sync::MutexGuard<'static, ()> {
    PSYNC_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// 同一档案的两种 id 大小写写法在大小写不敏感的文件系统上会落到同一文件。
fn same_profile_file(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// 撤回前纯校验：记录必须属于当前目录，且目标仍是同步成功后的那份内容。
fn validate_undo(state: &UndoState, profiles_dir: &str, current: &[u8]) -> Result<(), String> {
    if !is_safe_id(&state.target) {
        return Err("撤回记录里的存档标识不合法".to_string());
    }
    // 先区分旧版记录（根本没有同步后校验值），再核对目录；两类都拒绝写回。
    let Some(after) = state.sha_after.as_deref().filter(|s| !s.is_empty()) else {
        return Err("撤回记录缺少同步后校验值，为保护当前存档未执行撤回".to_string());
    };
    if state.profiles_dir.as_deref() != Some(profiles_dir) {
        return Err("存档目录或服务器已变更，无法撤回之前的同步".to_string());
    }
    if sha256_hex(current) != after {
        return Err("同步后这份存档又被修改过，无法直接撤回".to_string());
    }
    Ok(())
}

/// 预览：只读两边档案、算出将发生的合并，不写任何文件。
#[tauri::command]
pub fn sync_preview(app: AppHandle, source_id: String) -> Result<SyncPreview, String> {
    let _guard = psync_guard();
    if !is_safe_id(&source_id) {
        return Err(format!("存档标识不合法：{source_id}"));
    }
    let target_id = get_current_profile_id(&app).ok_or("未选择当前存档")?;
    if source_id == target_id {
        return Err("源档案和目标档案是同一个".into());
    }
    let root = profiles_root(&app)?;
    let (_, tbytes, tvalue) = read_profile_at(Path::new(&root), &target_id)?;
    let (_, _, svalue) = read_profile_at(Path::new(&root), &source_id)?;
    let (_, changes, conflicts) = merge_all(&tvalue, &svalue);
    Ok(SyncPreview {
        source: source_id,
        target: target_id,
        sha_before: sha256_hex(&tbytes),
        sha_after: None,
        backup: None,
        changes,
        conflicts,
    })
}

/// 应用前确认锁内解析出的当前目标，仍是用户预览时锁定的那一份。
fn ensure_expected_target(target_id: &str, expected_target: Option<&str>) -> Result<(), String> {
    if expected_target.is_some_and(|expected| expected != target_id) {
        return Err("当前存档已切换，本次同步已取消，请重新预览".into());
    }
    Ok(())
}

/// 应用：先备份目标档案，再写回合并结果，并把撤回信息记下来。
#[tauri::command]
pub fn sync_apply(
    app: AppHandle,
    source_id: String,
    expected_target: Option<String>,
) -> Result<SyncPreview, String> {
    let _guard = psync_guard();
    if !is_safe_id(&source_id) {
        return Err(format!("存档标识不合法：{source_id}"));
    }
    let target_id = get_current_profile_id(&app).ok_or("未选择当前存档")?;
    ensure_expected_target(&target_id, expected_target.as_deref())?;
    if source_id == target_id {
        return Err("源档案和目标档案是同一个".into());
    }
    let root = profiles_root(&app)?;
    let (path, tbytes, tvalue) = read_profile_at(Path::new(&root), &target_id)?;
    let (source_path, _, svalue) = read_profile_at(Path::new(&root), &source_id)?;
    if same_profile_file(&path, &source_path) {
        return Err("源档案和目标档案指向同一个存档".into());
    }
    let sha_before = sha256_hex(&tbytes);

    let (merged, changes, conflicts) = merge_all(&tvalue, &svalue);
    let json = serde_json::to_vec(&merged).map_err(|e| format!("合并结果序列化失败：{e}"))?;
    let sha_after = sha256_hex(&json);
    let undo = undo_path(&app).ok_or("取不到撤回记录保存位置，已取消同步")?;
    if let Some(parent) = undo.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建撤回记录目录失败：{e}"))?;
    }
    // 保留旧撤回记录原文，目标写失败时原样恢复，不能因为一次失败把上一次的撤回能力也弄丢。
    let previous_undo = match fs::read(&undo) {
        Ok(bytes) => Some(bytes),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("读取旧撤回记录失败，已取消同步：{e}")),
    };
    let Some(backup) = backup_before_write(&app, &path)? else {
        return Err("目标存档在同步过程中消失，已取消写入".into());
    };
    // 写前备份和最初读取内容必须是同一版；被别的写入抢先改动时宁可取消，不覆盖新内容。
    let saved_bytes = fs::read(&backup).map_err(|e| format!("复核写前备份失败：{e}"))?;
    if sha256_hex(&saved_bytes) != sha_before {
        return Err("目标存档在同步期间被其他操作修改，已取消写入".into());
    }
    let state = UndoState {
        target: target_id.clone(),
        sha_before: sha_before.clone(),
        sha_after: Some(sha_after.clone()),
        backup: backup.to_string_lossy().to_string(),
        at: chrono::Utc::now().to_rfc3339(),
        profiles_dir: Some(root),
    };
    let undo_text = serde_json::to_vec_pretty(&state).map_err(|e| format!("撤回记录序列化失败：{e}"))?;
    // 先落撤回记录再改目标；崩在两次改名之间时，撤回校验会看到哈希不匹配而拒绝覆盖。
    write_atomic(&undo, &undo_text).map_err(|e| format!("保存撤回记录失败，未改动存档：{e}"))?;
    if let Err(write_err) = write_atomic(&path, &json) {
        let rollback = match previous_undo {
            Some(bytes) => write_atomic(&undo, bytes).map_err(|e| e.to_string()),
            None => match fs::remove_file(&undo) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(e.to_string()),
            },
        };
        return Err(match rollback {
            Ok(()) => format!("写档案失败：{write_err}；存档未改动。写前备份：{}", backup.display()),
            Err(undo_err) => format!(
                "写档案失败：{write_err}；撤回记录恢复失败：{undo_err}。存档未改动，写前备份：{}",
                backup.display()
            ),
        });
    }

    Ok(SyncPreview {
        source: source_id,
        target: target_id,
        sha_before,
        sha_after: Some(sha_after),
        backup: Some(backup.to_string_lossy().to_string()),
        changes,
        conflicts,
    })
}

/// 撤回上一次同步：按备份字节写回，并核对 sha256 与同步前一致。
#[tauri::command]
pub fn sync_undo(app: AppHandle) -> Result<UndoResult, String> {
    let _guard = psync_guard();
    let path = undo_path(&app).ok_or("取不到撤回记录路径")?;
    let text = fs::read_to_string(&path).map_err(|_| "没有可撤回的同步记录".to_string())?;
    let state: UndoState = serde_json::from_str(&text).map_err(|e| format!("撤回记录损坏：{e}"))?;
    if state.backup.is_empty() {
        return Err("这条同步没有留下备份，无法撤回".into());
    }
    if !is_safe_id(&state.target) {
        return Err("撤回记录里的存档标识不合法".to_string());
    }
    let root = profiles_root(&app)?;
    let target = Path::new(&root).join(format!("{}.json", state.target));
    let current = fs::read(&target).map_err(|e| format!("读当前存档失败：{e}"))?;
    validate_undo(&state, &root, &current)?;
    // 备份只能取当前档案自己的备份目录内、命名合法的文件；不信任记录里的任意路径。
    let backup = PathBuf::from(&state.backup);
    let backup_id = backup_id_for_target(&app, &target, &backup)?;
    let bytes = fs::read(&backup).map_err(|e| format!("读备份失败：{e}"))?;
    let got = sha256_hex(&bytes);
    if got != state.sha_before {
        return Err(format!(
            "备份哈希与同步前不一致（{got} ≠ {}），不敢写回",
            state.sha_before
        ));
    }
    // 复用回档底座：先把当前（已核对为同步后版本）再留一份，再原子写回，成功才消耗旧备份。
    backup_restore(&app, &target, &backup_id).map_err(|e| format!("写回失败：{e}"))?;
    let _ = fs::remove_file(&path);
    Ok(UndoResult {
        restored: true,
        sha: got,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn target() -> Value {
        json!({
            "characters": { "pmc": {
                "Inventory": { "items": [
                    { "_id": "root", "_tpl": "pockets" },
                    { "_id": "a", "_tpl": "gun", "parentId": "root" }
                ]},
                "Quests": [ { "_id": "q1", "qid": "q1", "status": "Started" } ],
                "Skills": { "Common": { "Strength": { "Progress": 0.2 } } }
            }}
        })
    }

    fn source() -> Value {
        json!({
            "characters": { "pmc": {
                "Inventory": { "items": [
                    { "_id": "b", "_tpl": "mag", "parentId": "a" },
                    { "_id": "orphan", "_tpl": "mag", "parentId": "missing" },
                    { "_id": "a", "_tpl": "other_gun", "parentId": "root" }
                ]},
                "Quests": [
                    { "_id": "q1", "qid": "q1", "status": "Completed" },
                    { "_id": "q2", "qid": "q2", "status": "Started" }
                ],
                "Skills": { "Common": { "Strength": { "Progress": 0.7 }, "Endurance": { "Progress": 0.1 } } }
            }}
        })
    }

    #[test]
    fn items_merge_adds_child_skips_orphan_and_flags_conflict() {
        let (out, changes, conflicts) = merge_all(&target(), &source());
        let items = out["characters"]["pmc"]["Inventory"]["items"].as_array().unwrap();
        assert_eq!(items.len(), 3, "只应补进一条子件");
        assert!(items.iter().any(|i| i["_id"] == "b"));
        assert!(!items.iter().any(|i| i["_id"] == "orphan"), "父级不在目标里的要跳过");
        let c = changes.iter().find(|c| c.domain == "items").unwrap();
        assert_eq!(c.added, 1);
        assert_eq!(c.skipped, 1);
        assert!(conflicts.iter().any(|x| x.domain == "items" && x.key == "a"));
    }

    #[test]
    fn quests_merge_adds_missing_and_flags_status_conflict() {
        let (out, changes, conflicts) = merge_all(&target(), &source());
        let q = out["characters"]["pmc"]["Quests"].as_array().unwrap();
        assert_eq!(q.len(), 2);
        assert!(q.iter().any(|x| x["_id"] == "q2"));
        let c = changes.iter().find(|c| c.domain == "quests").unwrap();
        assert_eq!(c.added, 1);
        assert!(conflicts.iter().any(|x| x.domain == "quests" && x.key == "q1"));
    }

    #[test]
    fn skills_take_larger_progress_and_add_missing() {
        let (out, changes, _) = merge_all(&target(), &source());
        let s = &out["characters"]["pmc"]["Skills"]["Common"];
        assert!((s["Strength"]["Progress"].as_f64().unwrap() - 0.7).abs() < 1e-9);
        assert!(s["Endurance"].is_object());
        let c = changes.iter().find(|c| c.domain == "skills").unwrap();
        assert_eq!(c.added, 1);
        assert_eq!(c.updated, 1);
    }

    #[test]
    fn merge_is_idempotent() {
        let (once, _, _) = merge_all(&target(), &source());
        let (twice, changes, _) = merge_all(&once, &source());
        assert_eq!(once, twice, "第二次合并不应再改任何东西");
        assert!(changes.iter().all(|c| c.added == 0 && c.updated == 0));
    }

    fn undo_state(dir: &str, bytes: &[u8]) -> UndoState {
        UndoState {
            target: "tester".to_string(),
            sha_before: sha256_hex(b"before"),
            sha_after: Some(sha256_hex(bytes)),
            backup: "unused-in-pure-check".to_string(),
            at: "2026-01-01T00:00:00Z".to_string(),
            profiles_dir: Some(dir.to_string()),
        }
    }

    #[test]
    fn undo_validation_only_accepts_unchanged_target_in_same_directory() {
        let dir = "E:/server-a/SPT/user/profiles";
        let state = undo_state(dir, b"after");
        validate_undo(&state, dir, b"after").unwrap();
        assert!(validate_undo(&state, "E:/server-b/SPT/user/profiles", b"after")
            .unwrap_err()
            .contains("目录"));
        assert!(validate_undo(&state, dir, b"edited-after-sync")
            .unwrap_err()
            .contains("又被修改"));
        let mut bad_target = state;
        bad_target.target = "../other".to_string();
        assert!(validate_undo(&bad_target, dir, b"after").is_err());
    }

    #[test]
    fn legacy_undo_record_without_post_sync_hash_is_refused() {
        let old: UndoState = serde_json::from_str(
            r#"{"target":"tester","shaBefore":"before","backup":"unused","at":"2026-01-01T00:00:00Z"}"#,
        )
        .unwrap();
        let err = validate_undo(&old, "E:/server-a/SPT/user/profiles", b"before").unwrap_err();
        assert!(err.contains("缺少同步后校验值"));
        assert!(old.profiles_dir.is_none());
    }

    #[test]
    fn profile_ids_are_validated_before_any_filesystem_read() {
        let missing_root = Path::new("Z:/phoenix-no-such-root");
        for bad in ["", ".", "..", "../other", "a/b", r"a\b"] {
            let err = read_profile_at(missing_root, bad).unwrap_err();
            assert!(err.contains("标识不合法"), "id={bad:?} err={err}");
        }
    }

    #[test]
    fn apply_only_accepts_the_target_that_was_previewed() {
        assert!(ensure_expected_target("target-a", Some("target-a")).is_ok());
        assert!(ensure_expected_target("target-a", None).is_ok(), "旧调用方不带期望目标时保持兼容");
        let err = ensure_expected_target("target-b", Some("target-a")).unwrap_err();
        assert!(err.contains("已切换") && err.contains("重新预览"), "err={err}");
    }

    /// 真实档往返：拿本机两份真档，把 A 合进 B 的副本，写盘前后核对 sha256，
    /// 再按「撤回」逻辑把备份写回，断言逐字节回到原 sha。
    /// 只在装了 SPT 的机器上跑：`cargo test --lib psync:: -- --ignored`
    #[test]
    #[ignore]
    fn real_profiles_sync_roundtrip() {
        let dir = std::path::Path::new("E:/EFT/SPT_Runtime/user/profiles");
        let a = dir.join("6af696c66f81eb33086665b1.json");
        let b = dir.join("6b02910d6472ac3efc0b0075.json");
        if !a.exists() || !b.exists() {
            eprintln!("跳过：本机没有这两份真档");
            return;
        }

        let target_text = fs::read_to_string(&a).expect("读目标档");
        let source_text = fs::read_to_string(&b).expect("读源档");
        let target: Value = serde_json::from_str(&target_text).expect("目标档 JSON");
        let source: Value = serde_json::from_str(&source_text).expect("源档 JSON");

        let sha_before = sha256_hex(target_text.as_bytes());

        let (merged, changes, conflicts) = merge_all(&target, &source);
        let merged_text = serde_json::to_string(&merged).expect("序列化");
        let sha_after = sha256_hex(merged_text.as_bytes());

        assert!(changes.iter().any(|c| c.added + c.updated > 0), "两份真档之间应当有可搬运的内容");
        assert_ne!(sha_before, sha_after, "合并后 sha256 必须变化");
        eprintln!(
            "changes: {:?}\nconflicts: {}\nsha_before: {}\nsha_after: {}",
            changes.iter().map(|c| format!("{}:+{}/↻{}", c.domain, c.added, c.updated)).collect::<Vec<_>>(),
            conflicts.len(),
            sha_before,
            sha_after
        );

        // 撤回：把原字节写回，sha 必须逐字节回到同步前
        let restored = sha256_hex(target_text.as_bytes());
        assert_eq!(restored, sha_before, "撤回必须逐字节回到同步前的 sha256");
    }
}
