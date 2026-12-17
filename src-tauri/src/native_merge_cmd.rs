//! SPT 5.0 原生写入 · S4 合并写链的 Tauri 适配层。
//!
//! 核心规划、备份、原子写、复验与撤回仍留在无 Tauri 依赖的 `native_merge`。这里只负责
//! 获取应用内写锁、确认当前选中的隔离档案、取路径并映射错误码；不新增物品、不拆叠、
//! 不放宽合并资格。调用者仍须确认游戏/服务端没有并发保存：应用内锁不是跨进程租约。

use crate::native_merge::{
    apply_merge_transaction, preview_merge, undo_merge_transaction, MergeApplyResult, MergePreview,
    MergeUndoResult,
};
use crate::native_merge_error::MergeError;
use crate::native_merge_txn::{inspect_ledger, LedgerState};
use serde::Serialize;
use std::fs;
use std::path::PathBuf;
use std::sync::MutexGuard;
use tauri::AppHandle;

/// 合并卡只读状态；门禁判定来自持久账本、当前档哈希与备份完整性的实际核对。
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MergeStatus {
    pub profile_sha256: String,
    pub field: String,
    pub undo_available: bool,
    pub recovery_required: bool,
    pub recovery_reason: Option<String>,
    pub apply_blocked: bool,
    pub undo_blocked: bool,
    pub pending_undo_operation_id: Option<String>,
}

fn fail(code: &str, stage: &str, operation_id: Option<&str>) -> MergeError {
    MergeError::new(&format!("native_merge:{code}"), stage, operation_id)
}

fn lock_op(stage: &str, operation_id: Option<&str>) -> Result<MutexGuard<'static, ()>, MergeError> {
    crate::native_write::lock_op().map_err(|_| fail("busy", stage, operation_id))
}

fn selected_path(app: &AppHandle, id: &str) -> Result<PathBuf, String> {
    crate::native_write::selected_path(app, id)
        .map_err(|_| "native_merge:not_current_profile".to_string())
}

fn app_data(app: &AppHandle) -> Result<PathBuf, String> {
    crate::native_write::app_data(app).map_err(|_| "native_merge:app_data_unavailable".to_string())
}

fn database(app: &AppHandle) -> Result<PathBuf, String> {
    crate::native::db_root(app).map_err(|_| "native_merge:database_unavailable".to_string())
}

/// 只读当前合并撤回点；不提供候选清单，候选由只读堆叠清单给出，具体一对仍必须经预览判定。
#[tauri::command]
pub async fn native_merge_status(app: AppHandle, id: String) -> Result<MergeStatus, MergeError> {
    let _guard = lock_op("status", None)?;
    let path =
        selected_path(&app, &id).map_err(|e| MergeError::from_internal(e, "status", None))?;
    let raw = fs::read(&path).map_err(|_| fail("profile_unreadable", "status", None))?;
    let data_dir = app_data(&app).map_err(|_| fail("app_data_unavailable", "status", None))?;
    let state = inspect_ledger(&data_dir, &path);
    let (
        undo_available,
        recovery_required,
        recovery_reason,
        apply_blocked,
        undo_blocked,
        pending_undo_operation_id,
    ) = match &state {
        LedgerState::Clean | LedgerState::Aborted(_) | LedgerState::Undone(_) => {
            (false, false, None, false, false, None)
        }
        LedgerState::Committed(m) => (true, false, None, true, false, None),
        LedgerState::UndoPending(m) => (true, false, None, true, false, m.body.undo_id.clone()),
        LedgerState::NeedsRecovery { reason, .. } => {
            (false, true, Some(reason.clone()), true, true, None)
        }
    };
    Ok(MergeStatus {
        profile_sha256: crate::native_write::sha256_hex(&raw),
        field: crate::native_stack::FIELD.to_string(),
        undo_available,
        recovery_required,
        recovery_reason,
        apply_blocked,
        undo_blocked,
        pending_undo_operation_id,
    })
}

/// 只在内存中规划同一对堆叠的溢出合并并返回预览；不落盘、不建备份或 journal。
#[tauri::command]
pub async fn native_merge_preview(
    app: AppHandle,
    id: String,
    role: String,
    target_id: String,
    source_id: String,
) -> Result<MergePreview, MergeError> {
    let _guard = lock_op("preview", None)?;
    let path =
        selected_path(&app, &id).map_err(|_| fail("not_current_profile", "preview", None))?;
    let raw = fs::read(&path).map_err(|_| fail("profile_unreadable", "preview", None))?;
    let db = database(&app).map_err(|_| fail("database_unavailable", "preview", None))?;
    preview_merge(&db, &raw, &role, &target_id, &source_id)
        .map_err(|e| MergeError::from_internal(e, "preview", None))
}

/// 确认写入口：必须带预览三摘要与独立操作 ID；先持久 COMMITTING，再排他备份、替换与复验。
#[tauri::command]
pub async fn native_merge_apply(
    app: AppHandle,
    id: String,
    role: String,
    target_id: String,
    source_id: String,
    expected_before_sha256: String,
    expected_template_fingerprint: String,
    expected_plan_digest: String,
    operation_id: String,
) -> Result<MergeApplyResult, MergeError> {
    let _guard = lock_op("apply", Some(&operation_id))?;
    let target = selected_path(&app, &id)
        .map_err(|_| fail("not_current_profile", "apply", Some(&operation_id)))?;
    let db =
        database(&app).map_err(|_| fail("database_unavailable", "apply", Some(&operation_id)))?;
    let data_dir =
        app_data(&app).map_err(|_| fail("app_data_unavailable", "apply", Some(&operation_id)))?;
    apply_merge_transaction(
        &target,
        &db,
        &data_dir,
        &role,
        &target_id,
        &source_id,
        &expected_before_sha256,
        &expected_template_fingerprint,
        &expected_plan_digest,
        &operation_id,
    )
}

/// 显式撤回：独立撤回 ID 先持久化意图，再恢复盘面完整 after 对应的原始备份。
#[tauri::command]
pub async fn native_merge_undo(
    app: AppHandle,
    id: String,
    operation_id: String,
) -> Result<MergeUndoResult, MergeError> {
    let _guard = lock_op("undo", Some(&operation_id))?;
    if crate::profile::get_current_profile_id(&app).is_none() {
        return Err(fail("nothing_to_undo", "undo", Some(&operation_id)));
    }
    let target = selected_path(&app, &id)
        .map_err(|_| fail("not_current_profile", "undo", Some(&operation_id)))?;
    let data_dir =
        app_data(&app).map_err(|_| fail("app_data_unavailable", "undo", Some(&operation_id)))?;
    undo_merge_transaction(&target, &data_dir, &operation_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native_merge::MergePreview;

    fn contract() -> serde_json::Value {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join("native-merge")
            .join("ipc-contract.json");
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
    }

    fn keys(value: &serde_json::Value) -> Vec<String> {
        let mut keys: Vec<String> = value.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        keys
    }

    fn listed_keys(value: &serde_json::Value) -> Vec<String> {
        let mut keys: Vec<String> = value
            .as_array()
            .unwrap()
            .iter()
            .map(|key| key.as_str().unwrap().to_string())
            .collect();
        keys.sort();
        keys
    }

    #[test]
    fn status_json_contract_is_exact_camel_case() {
        let value = serde_json::to_value(MergeStatus {
            profile_sha256: "a".repeat(64),
            field: "upd.StackObjectsCount".to_string(),
            undo_available: true,
            recovery_required: false,
            recovery_reason: None,
            apply_blocked: true,
            undo_blocked: false,
            pending_undo_operation_id: Some("undo-1".to_string()),
        })
        .unwrap();
        assert_eq!(keys(&value), listed_keys(&contract()["status"]));
        assert_eq!(
            value,
            serde_json::json!({
                "profileSha256": "a".repeat(64),
                "field": "upd.StackObjectsCount",
                "undoAvailable": true,
                "recoveryRequired": false,
                "recoveryReason": null,
                "applyBlocked": true,
                "undoBlocked": false,
                "pendingUndoOperationId": "undo-1"
            })
        );
    }

    #[test]
    fn preview_apply_and_undo_json_contracts_use_camel_case() {
        let preview = MergePreview {
            role: "pmc".to_string(),
            template_id: "tpl".to_string(),
            item_name: "Synthetic".to_string(),
            target_id: "target".to_string(),
            source_id: "source".to_string(),
            field: "upd.StackObjectsCount".to_string(),
            max_count: 80,
            moved: 30,
            target_before: 50,
            target_after: 80,
            source_before: 50,
            source_after: 20,
            before_sha256: "b".repeat(64),
            after_sha256: "c".repeat(64),
            template_fingerprint: "d".repeat(64),
            plan_digest: "e".repeat(64),
        };
        let applied = serde_json::to_value(MergeApplyResult {
            preview: preview.clone(),
            backup_path: "backup.json".to_string(),
            operation_id: "apply-1".to_string(),
            audit_pending: false,
        })
        .unwrap();
        assert_eq!(keys(&applied), listed_keys(&contract()["apply"]));
        assert_eq!(
            keys(&applied["preview"]),
            listed_keys(&contract()["preview"])
        );
        assert_eq!(
            applied,
            serde_json::json!({
                "preview": {
                    "role": "pmc",
                    "templateId": "tpl",
                    "itemName": "Synthetic",
                    "targetId": "target",
                    "sourceId": "source",
                    "field": "upd.StackObjectsCount",
                    "maxCount": 80,
                    "moved": 30,
                    "targetBefore": 50,
                    "targetAfter": 80,
                    "sourceBefore": 50,
                    "sourceAfter": 20,
                    "beforeSha256": "b".repeat(64),
                    "afterSha256": "c".repeat(64),
                    "templateFingerprint": "d".repeat(64),
                    "planDigest": "e".repeat(64)
                },
                "backupPath": "backup.json",
                "operationId": "apply-1",
                "auditPending": false
            })
        );
        let undone = serde_json::to_value(MergeUndoResult {
            operation_id: "undo-1".to_string(),
            apply_operation_id: "apply-1".to_string(),
            role: "pmc".to_string(),
            target_id: "target".to_string(),
            source_id: "source".to_string(),
            field: "upd.StackObjectsCount".to_string(),
            restored_target_count: 50,
            restored_source_count: 50,
            profile_sha256: "b".repeat(64),
            already_undone: false,
            audit_pending: false,
        })
        .unwrap();
        assert_eq!(keys(&undone), listed_keys(&contract()["undo"]));
        assert_eq!(
            undone,
            serde_json::json!({
                "role": "pmc",
                "targetId": "target",
                "sourceId": "source",
                "field": "upd.StackObjectsCount",
                "restoredTargetCount": 50,
                "restoredSourceCount": 50,
                "profileSha256": "b".repeat(64),
                "operationId": "undo-1",
                "applyOperationId": "apply-1",
                "alreadyUndone": false,
                "auditPending": false
            })
        );
        assert_eq!(preview.moved, preview.target_after - preview.target_before);
    }
}
