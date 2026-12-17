//! SPT 5.0 原生写入 · S4 拆叠链的 Tauri 适配层。
//!
//! 规划、候选字节与持久事务仍留在无 Tauri 依赖的 `native_split` / `native_split_txn`。
//! 这里只负责应用内写锁、当前隔离档案与路径、OS 新叠 ID 的有限碰撞重试、预览执行绑定
//! 和结构化错误投影；不修改已验四链或合并链。应用内锁不是跨进程租约，调用者仍须确认
//! 游戏与服务端未在并发保存。

use crate::native_split::{preview_split, SplitPlan};
use crate::native_split_error::SplitError;
use crate::native_split_txn::{
    apply_split_transaction_bound, inspect_ledger, undo_split_transaction, LedgerState,
    SplitApplyBinding, SplitApplyOutcome, SplitUndoOutcome,
};
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::MutexGuard;
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::AppHandle;

/// 新叠 ID 是 24 位小写 hex（12 字节 OS 随机数），与 SPT 的 MongoDB ObjectId 外形一致。
const NEW_ID_BYTES: usize = 12;
const NEW_ID_ATTEMPTS: usize = 8;
const NEW_ID_GENERATION_FAILED: &str = "native_split:new_id_generation_failed";

/// 拆叠卡只读状态；门禁判定来自持久账本、当前档哈希与备份完整性的实际核对。
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SplitStatus {
    pub profile_sha256: String,
    pub field: String,
    pub undo_available: bool,
    pub recovery_required: bool,
    pub recovery_reason: Option<String>,
    pub apply_blocked: bool,
    pub undo_blocked: bool,
    pub pending_undo_operation_id: Option<String>,
}

fn fail(code: &str, stage: &str, operation_id: Option<&str>) -> SplitError {
    SplitError::new(code, stage, operation_id)
}

fn lock_op(stage: &str, operation_id: Option<&str>) -> Result<MutexGuard<'static, ()>, SplitError> {
    crate::native_write::lock_op().map_err(|_| fail("busy", stage, operation_id))
}

fn selected_path(
    app: &AppHandle,
    id: &str,
    stage: &str,
    operation_id: Option<&str>,
) -> Result<PathBuf, SplitError> {
    crate::native_write::selected_path(app, id)
        .map_err(|_| fail("not_current_profile", stage, operation_id))
}

fn app_data(
    app: &AppHandle,
    stage: &str,
    operation_id: Option<&str>,
) -> Result<PathBuf, SplitError> {
    crate::native_write::app_data(app)
        .map_err(|_| fail("app_data_unavailable", stage, operation_id))
}

fn database(
    app: &AppHandle,
    stage: &str,
    operation_id: Option<&str>,
) -> Result<PathBuf, SplitError> {
    crate::native::db_root(app).map_err(|_| fail("database_unavailable", stage, operation_id))
}

fn now_ms(stage: &str, operation_id: Option<&str>) -> Result<i64, SplitError> {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| fail("clock_unavailable", stage, operation_id))?;
    let value = i64::try_from(elapsed.as_millis())
        .map_err(|_| fail("clock_unavailable", stage, operation_id))?;
    if value <= 0 {
        return Err(fail("clock_unavailable", stage, operation_id));
    }
    Ok(value)
}

fn fresh_split_item_id() -> Result<String, ()> {
    let mut bytes = [0u8; NEW_ID_BYTES];
    getrandom::getrandom(&mut bytes).map_err(|_| ())?;
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut id = String::with_capacity(NEW_ID_BYTES * 2);
    for byte in bytes {
        id.push(HEX[(byte >> 4) as usize] as char);
        id.push(HEX[(byte & 0x0f) as usize] as char);
    }
    Ok(id)
}

/// 生成新叠 ID 并只读预览；仅对 `new_id_collision` 重试，其他拒绝立即返回。
fn plan_for_preview<F>(
    db: &Path,
    raw: &[u8],
    role: &str,
    source_id: &str,
    new_count: i64,
    mut next_id: F,
) -> Result<SplitPlan, String>
where
    F: FnMut() -> Result<String, ()>,
{
    for _ in 0..NEW_ID_ATTEMPTS {
        let candidate = next_id().map_err(|_| NEW_ID_GENERATION_FAILED.to_string())?;
        match preview_split(db, raw, role, source_id, &candidate, new_count) {
            Ok(plan) => return Ok(plan),
            Err(error) if error == "native_split:new_id_collision" => continue,
            Err(error) => return Err(error),
        }
    }
    Err(NEW_ID_GENERATION_FAILED.to_string())
}

fn project_status(profile_sha256: String, state: &LedgerState) -> SplitStatus {
    let (
        undo_available,
        recovery_required,
        recovery_reason,
        apply_blocked,
        undo_blocked,
        pending_undo_operation_id,
    ) = match state {
        LedgerState::Clean | LedgerState::Aborted(_) | LedgerState::Undone(_) => {
            (false, false, None, false, false, None)
        }
        LedgerState::Committed(_) => (true, false, None, true, false, None),
        LedgerState::UndoPending(manifest) => (
            true,
            false,
            None,
            true,
            false,
            manifest.body.undo_id.clone(),
        ),
        LedgerState::NeedsRecovery { reason, .. } => {
            (false, true, Some(reason.clone()), true, true, None)
        }
    };
    SplitStatus {
        profile_sha256,
        field: crate::native_split::FIELD.to_string(),
        undo_available,
        recovery_required,
        recovery_reason,
        apply_blocked,
        undo_blocked,
        pending_undo_operation_id,
    }
}

/// 只读当前拆叠撤回点、恢复锁闭与待续做撤回 ID；不产生新叠 ID，不落备份或账本。
#[tauri::command]
pub async fn native_split_status(app: AppHandle, id: String) -> Result<SplitStatus, SplitError> {
    let _guard = lock_op("status", None)?;
    let path = selected_path(&app, &id, "status", None)?;
    let raw = fs::read(&path).map_err(|_| fail("profile_unreadable", "status", None))?;
    let data_dir = app_data(&app, "status", None)?;
    let state = inspect_ledger(&data_dir, &path);
    Ok(project_status(
        crate::native_write::sha256_hex(&raw),
        &state,
    ))
}

/// 纯内存预览：每次生成新的 OS 随机新叠 ID；最大八次碰撞重试，不写原档、备份或账本。
#[tauri::command]
pub async fn native_split_preview(
    app: AppHandle,
    id: String,
    role: String,
    source_id: String,
    new_count: i64,
) -> Result<SplitPlan, SplitError> {
    let _guard = lock_op("preview", None)?;
    let path = selected_path(&app, &id, "preview", None)?;
    let raw = fs::read(&path).map_err(|_| fail("profile_unreadable", "preview", None))?;
    let db = database(&app, "preview", None)?;
    plan_for_preview(&db, &raw, &role, &source_id, new_count, fresh_split_item_id).map_err(
        |error| {
            SplitError::from_internal(error, "preview", None).with_request(&role, &source_id, None)
        },
    )
}

/// 确认写入口：必须交回预览三摘要与独立操作 ID；先绑定校验、再排他备份与持久事务提交。
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn native_split_apply(
    app: AppHandle,
    id: String,
    role: String,
    source_id: String,
    new_id: String,
    new_count: i64,
    expected_before_sha256: String,
    expected_template_fingerprint: String,
    expected_plan_digest: String,
    operation_id: String,
) -> Result<SplitApplyOutcome, SplitError> {
    let stage = "apply";
    let op = Some(operation_id.as_str());
    let _guard = lock_op(stage, op)?;
    let context_error = |error: String| {
        SplitError::from_internal(error, stage, op)
            .with_request(&role, &source_id, Some(&new_id))
            .with_hash(Some(&expected_before_sha256), None)
            .with_expected_plan(&expected_template_fingerprint, &expected_plan_digest)
    };
    let target =
        selected_path(&app, &id, stage, op).map_err(|error| context_error(error.message))?;
    let db = database(&app, stage, op).map_err(|error| context_error(error.message))?;
    let data_dir = app_data(&app, stage, op).map_err(|error| context_error(error.message))?;
    let at_ms = now_ms(stage, op).map_err(|error| context_error(error.message))?;
    apply_split_transaction_bound(
        &target,
        &data_dir,
        &db,
        &role,
        &source_id,
        &new_id,
        new_count,
        &operation_id,
        at_ms,
        SplitApplyBinding {
            before_sha256: &expected_before_sha256,
            template_fingerprint: &expected_template_fingerprint,
            plan_digest: &expected_plan_digest,
        },
    )
    .map_err(context_error)
}

/// 显式撤回：独立撤回 ID 先持久化意图，再恢复完整原件并保留墓碑；同 ID 可安全重放。
#[tauri::command]
pub async fn native_split_undo(
    app: AppHandle,
    id: String,
    operation_id: String,
    expected_after_sha256: Option<String>,
) -> Result<SplitUndoOutcome, SplitError> {
    let stage = "undo";
    let op = Some(operation_id.as_str());
    let _guard = lock_op(stage, op)?;
    if crate::profile::get_current_profile_id(&app).is_none() {
        return Err(fail("nothing_to_undo", stage, op));
    }
    let target = selected_path(&app, &id, stage, op)?;
    let data_dir = app_data(&app, stage, op)?;
    let at_ms = now_ms(stage, op)?;
    let context_error = |error: String| {
        SplitError::from_internal(error, stage, op)
            .with_hash(expected_after_sha256.as_deref(), None)
    };
    undo_split_transaction(
        &target,
        &data_dir,
        &operation_id,
        at_ms,
        expected_after_sha256.as_deref(),
    )
    .map_err(context_error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native_split_txn::{Manifest, Phase};
    use std::cell::Cell;
    use std::collections::HashSet;

    fn fixtures() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join("native-split")
    }

    fn raw_fixture() -> Vec<u8> {
        fs::read(fixtures().join("profile.json")).unwrap()
    }

    fn db_fixture() -> PathBuf {
        fs::canonicalize(fixtures().join("db")).unwrap()
    }

    fn contract() -> serde_json::Value {
        let path = fixtures().join("ipc-contract.json");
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
    fn generated_new_ids_are_lowercase_hex_and_distinct() {
        let mut seen = HashSet::new();
        for _ in 0..64 {
            let id = fresh_split_item_id().unwrap();
            assert_eq!(id.len(), 24);
            assert!(id
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)));
            assert!(seen.insert(id));
        }
    }

    #[test]
    fn preview_allocator_retries_only_collision_with_a_finite_budget() {
        let raw = raw_fixture();
        let db = db_fixture();
        let existing = "0123456789abcdef01234567";
        let replacement = "cccccccccccccccccccccccc";
        let ids = [existing, replacement];
        let index = Cell::new(0usize);
        let plan = plan_for_preview(&db, &raw, "pmc", "ammo_source", 20, || {
            let current = index.get();
            index.set(current + 1);
            Ok(ids[current].to_string())
        })
        .unwrap();
        assert_eq!(index.get(), 2);
        assert_eq!(plan.new_id, replacement);
        assert_eq!(plan.source_before, 60);
        assert_eq!(plan.source_after, 40);
        assert_eq!(plan.new_count, 20);

        let calls = Cell::new(0usize);
        let error = plan_for_preview(&db, &raw, "pmc", "ammo_source", 20, || {
            calls.set(calls.get() + 1);
            Ok(existing.to_string())
        })
        .unwrap_err();
        assert_eq!(error, NEW_ID_GENERATION_FAILED);
        assert_eq!(calls.get(), NEW_ID_ATTEMPTS);

        let calls = Cell::new(0usize);
        let error = plan_for_preview(&db, &raw, "pmc", "ammo_source", 20, || {
            calls.set(calls.get() + 1);
            Err(())
        })
        .unwrap_err();
        assert_eq!(error, NEW_ID_GENERATION_FAILED);
        assert_eq!(calls.get(), 1);

        // 非碰撞的规划拒绝不在分配器里重试。
        let calls = Cell::new(0usize);
        let error = plan_for_preview(&db, &raw, "pmc", "ammo_source", 60, || {
            calls.set(calls.get() + 1);
            Ok(replacement.to_string())
        })
        .unwrap_err();
        assert_eq!(error, "native_split:amount_invalid");
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn status_projection_matches_recovery_locks() {
        let clean = project_status("a".repeat(64), &LedgerState::Clean);
        assert!(!clean.undo_available && !clean.apply_blocked && !clean.undo_blocked);
        assert!(!clean.recovery_required && clean.recovery_reason.is_none());

        let locked = project_status(
            "a".repeat(64),
            &LedgerState::NeedsRecovery {
                manifest: None,
                reason: "ledger_decode_failed".to_string(),
            },
        );
        assert!(locked.recovery_required && locked.apply_blocked && locked.undo_blocked);
        assert!(!locked.undo_available);
        assert_eq!(
            locked.recovery_reason.as_deref(),
            Some("ledger_decode_failed")
        );
    }

    #[test]
    fn status_json_contract_is_exact_camel_case() {
        let value = serde_json::to_value(SplitStatus {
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
        assert_eq!(value["pendingUndoOperationId"], "undo-1");
        assert_eq!(value["undoBlocked"], false);
    }

    #[test]
    fn preview_apply_and_undo_json_contracts_use_camel_case() {
        let sha = "b".repeat(64);
        let preview = SplitPlan {
            rule: crate::native_split::RULE.to_string(),
            role: "pmc".to_string(),
            template_id: "AMMO_TPL".to_string(),
            item_name: "Synthetic".to_string(),
            source_id: "ammo_source".to_string(),
            new_id: "cccccccccccccccccccccccc".to_string(),
            field: crate::native_split::FIELD.to_string(),
            max_count: 80,
            source_before: 60,
            source_after: 40,
            new_count: 20,
            source_x: 0,
            source_y: 0,
            destination_x: 3,
            destination_y: 0,
            destination_r: 0,
            before_sha256: sha.clone(),
            template_fingerprint: "c".repeat(64),
            plan_digest: "d".repeat(64),
        };
        let preview_value = serde_json::to_value(&preview).unwrap();
        assert_eq!(keys(&preview_value), listed_keys(&contract()["preview"]));
        assert_eq!(preview_value["templateId"], "AMMO_TPL");
        assert_eq!(preview_value["planDigest"], "d".repeat(64));

        let applied = SplitApplyOutcome {
            already_applied: false,
            audit_pending: false,
            operation_id: "apply-1".to_string(),
            backup_path: "backup.json".to_string(),
            before_sha256: sha.clone(),
            after_sha256: "e".repeat(64),
            plan_digest: "d".repeat(64),
            source_before: 60,
            source_after: 40,
            new_count: 20,
            new_id: "cccccccccccccccccccccccc".to_string(),
        };
        let applied_value = serde_json::to_value(&applied).unwrap();
        assert_eq!(keys(&applied_value), listed_keys(&contract()["apply"]));
        assert_eq!(applied_value["alreadyApplied"], false);
        assert_eq!(applied_value["backupPath"], "backup.json");

        let undone = SplitUndoOutcome {
            already_undone: false,
            audit_pending: false,
            operation_id: "undo-1".to_string(),
            apply_operation_id: "apply-1".to_string(),
            restored_sha256: sha,
        };
        let undone_value = serde_json::to_value(&undone).unwrap();
        assert_eq!(keys(&undone_value), listed_keys(&contract()["undo"]));
        assert_eq!(undone_value["alreadyUndone"], false);
        assert_eq!(undone_value["applyOperationId"], "apply-1");
    }

    #[test]
    fn structured_error_json_contract_uses_contract_keys() {
        let error = SplitError::new("template_changed", "apply", Some("apply-1"))
            .with_request("pmc", "source", Some("cccccccccccccccccccccccc"))
            .with_hash(Some(&"a".repeat(64)), Some(&"f".repeat(64)))
            .with_expected_plan(&"b".repeat(64), &"d".repeat(64));
        let value = serde_json::to_value(error).unwrap();
        assert_eq!(keys(&value), listed_keys(&contract()["error"]));
        assert_eq!(
            keys(&value["context"]),
            listed_keys(&contract()["errorContext"])
        );
        assert_eq!(value["disposition"], "W0");
        assert_eq!(value["context"]["newId"], "cccccccccccccccccccccccc");
    }

    #[test]
    fn status_projection_for_committed_and_pending_undo_states() {
        let manifest = Manifest {
            integrity: "ignored".to_string(),
            body: crate::native_split_txn::ManifestBody {
                version: crate::native_split_txn::TXN_VERSION,
                apply_id: "apply-1".to_string(),
                undo_id: None,
                phase: Phase::Applied,
                target: "profile.json".to_string(),
                backup: "backup.json".to_string(),
                role: "pmc".to_string(),
                source_id: "source".to_string(),
                new_id: "cccccccccccccccccccccccc".to_string(),
                template_id: "AMMO_TPL".to_string(),
                item_name: "Synthetic".to_string(),
                source_before: 60,
                source_after: 40,
                new_count: 20,
                max_count: 80,
                destination_x: 3,
                destination_y: 0,
                template_fingerprint: "b".repeat(64),
                plan_digest: "d".repeat(64),
                before_sha256: "a".repeat(64),
                after_sha256: "e".repeat(64),
                before_len: 1,
                after_len: 2,
                reason: None,
                at_ms: 1,
            },
        };
        let committed = project_status("a".repeat(64), &LedgerState::Committed(manifest.clone()));
        assert!(committed.undo_available && committed.apply_blocked && !committed.undo_blocked);
        assert!(committed.pending_undo_operation_id.is_none());

        let mut pending = manifest;
        pending.body.phase = Phase::Undoing;
        pending.body.undo_id = Some("undo-1".to_string());
        let value = project_status("a".repeat(64), &LedgerState::UndoPending(pending));
        assert!(value.undo_available && value.apply_blocked && !value.undo_blocked);
        assert_eq!(value.pending_undo_operation_id.as_deref(), Some("undo-1"));
    }
}
