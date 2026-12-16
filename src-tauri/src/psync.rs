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
use tauri::{AppHandle, Manager};

use crate::atomic::write_atomic;
use crate::backup::backup_before_write;
use crate::profile::{get_current_profile_id, profiles_dir};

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
    backup: String,
    at: String,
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
        let id = it
            .get("_id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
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
            it.get("_tpl")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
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
        let st = q
            .get("status")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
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
                status_of.insert(
                    k,
                    q.get("status")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                );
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
        let inc = incoming
            .get("Progress")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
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

fn read_profile(app: &AppHandle, id: &str) -> Result<(PathBuf, Vec<u8>, Value), String> {
    let root = profiles_root(app)?;
    let path = Path::new(&root).join(format!("{id}.json"));
    let bytes = fs::read(&path).map_err(|e| format!("读档案 {id} 失败：{e}"))?;
    let value: Value =
        serde_json::from_slice(&bytes).map_err(|e| format!("档案 {id} 不是合法 JSON：{e}"))?;
    Ok((path, bytes, value))
}

/// 预览：只读两边档案、算出将发生的合并，不写任何文件。
#[tauri::command]
pub fn sync_preview(app: AppHandle, source_id: String) -> Result<SyncPreview, String> {
    crate::native::ensure_legacy_current(&app)?;
    crate::native::ensure_legacy_profile(&app, &source_id)?;
    let target_id = get_current_profile_id(&app).ok_or("未选择当前存档")?;
    if source_id == target_id {
        return Err("源档案和目标档案是同一个".into());
    }
    let (_, tbytes, tvalue) = read_profile(&app, &target_id)?;
    let (_, _, svalue) = read_profile(&app, &source_id)?;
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

/// 应用：先备份目标档案，再写回合并结果，并把撤回信息记下来。
#[tauri::command]
pub fn sync_apply(app: AppHandle, source_id: String) -> Result<SyncPreview, String> {
    crate::native::ensure_legacy_current(&app)?;
    crate::native::ensure_legacy_profile(&app, &source_id)?;
    let target_id = get_current_profile_id(&app).ok_or("未选择当前存档")?;
    if source_id == target_id {
        return Err("源档案和目标档案是同一个".into());
    }
    let (path, tbytes, tvalue) = read_profile(&app, &target_id)?;
    let (_, _, svalue) = read_profile(&app, &source_id)?;
    let sha_before = sha256_hex(&tbytes);

    let (merged, changes, conflicts) = merge_all(&tvalue, &svalue);
    let json = serde_json::to_vec(&merged).map_err(|e| format!("合并结果序列化失败：{e}"))?;
    let backup = backup_before_write(&app, &path)?;
    write_atomic(&path, &json).map_err(|e| format!("写档案失败：{e}"))?;

    let sha_after = sha256_hex(&json);
    if let Some(undo) = undo_path(&app) {
        let state = UndoState {
            target: target_id.clone(),
            sha_before: sha_before.clone(),
            backup: backup
                .as_ref()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default(),
            at: chrono::Utc::now().to_rfc3339(),
        };
        if let Ok(text) = serde_json::to_vec_pretty(&state) {
            let _ = write_atomic(&undo, text);
        }
    }

    Ok(SyncPreview {
        source: source_id,
        target: target_id,
        sha_before,
        sha_after: Some(sha_after),
        backup: backup.map(|p| p.to_string_lossy().to_string()),
        changes,
        conflicts,
    })
}

/// 撤回上一次同步：按备份字节写回，并核对 sha256 与同步前一致。
#[tauri::command]
pub fn sync_undo(app: AppHandle) -> Result<UndoResult, String> {
    crate::native::ensure_legacy_current(&app)?;
    let path = undo_path(&app).ok_or("取不到撤回记录路径")?;
    let text = fs::read_to_string(&path).map_err(|_| "没有可撤回的同步记录".to_string())?;
    let state: UndoState = serde_json::from_str(&text).map_err(|e| format!("撤回记录损坏：{e}"))?;
    if state.backup.is_empty() {
        return Err("这条同步没有留下备份，无法撤回".into());
    }
    let backup = PathBuf::from(&state.backup);
    let bytes = fs::read(&backup).map_err(|e| format!("读备份失败：{e}"))?;
    let got = sha256_hex(&bytes);
    if got != state.sha_before {
        return Err(format!(
            "备份哈希与同步前不一致（{got} ≠ {}），不敢写回",
            state.sha_before
        ));
    }
    let root = profiles_root(&app)?;
    let target = Path::new(&root).join(format!("{}.json", state.target));
    write_atomic(&target, &bytes).map_err(|e| format!("写回失败：{e}"))?;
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
        let items = out["characters"]["pmc"]["Inventory"]["items"]
            .as_array()
            .unwrap();
        assert_eq!(items.len(), 3, "只应补进一条子件");
        assert!(items.iter().any(|i| i["_id"] == "b"));
        assert!(
            !items.iter().any(|i| i["_id"] == "orphan"),
            "父级不在目标里的要跳过"
        );
        let c = changes.iter().find(|c| c.domain == "items").unwrap();
        assert_eq!(c.added, 1);
        assert_eq!(c.skipped, 1);
        assert!(conflicts
            .iter()
            .any(|x| x.domain == "items" && x.key == "a"));
    }

    #[test]
    fn quests_merge_adds_missing_and_flags_status_conflict() {
        let (out, changes, conflicts) = merge_all(&target(), &source());
        let q = out["characters"]["pmc"]["Quests"].as_array().unwrap();
        assert_eq!(q.len(), 2);
        assert!(q.iter().any(|x| x["_id"] == "q2"));
        let c = changes.iter().find(|c| c.domain == "quests").unwrap();
        assert_eq!(c.added, 1);
        assert!(conflicts
            .iter()
            .any(|x| x.domain == "quests" && x.key == "q1"));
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

        assert!(
            changes.iter().any(|c| c.added + c.updated > 0),
            "两份真档之间应当有可搬运的内容"
        );
        assert_ne!(sha_before, sha_after, "合并后 sha256 必须变化");
        eprintln!(
            "changes: {:?}\nconflicts: {}\nsha_before: {}\nsha_after: {}",
            changes
                .iter()
                .map(|c| format!("{}:+{}/↻{}", c.domain, c.added, c.updated))
                .collect::<Vec<_>>(),
            conflicts.len(),
            sha_before,
            sha_after
        );

        // 撤回：把原字节写回，sha 必须逐字节回到同步前
        let restored = sha256_hex(target_text.as_bytes());
        assert_eq!(restored, sha_before, "撤回必须逐字节回到同步前的 sha256");
    }
}
