//! S4 拆叠的独立持久事务账本与库内写链。
//!
//! 只服务 `native_split::prepare_split` 产出的候选字节，不改已验收的四链或合并账本。
//! 每个规范化目标路径独占一个密封槽位；`COMMITTING` 在换档前落盘，`UNDONE` 作为
//! 保留墓碑不删除。坏账本、坏备份、第三种盘面和写入后的歧义盘面一律锁闭为
//! `NEEDS_RECOVERY`，后续 apply/undo 在调用入口统一拒绝，不自动覆盖未知盘面。

use crate::native_split::{prepare_split, SplitPlan};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

pub const TXN_VERSION: u32 = 1;
const COUNT_CAP: i64 = 1_000_000;

fn bad(code: &str) -> String {
    format!("native_split_txn:{code}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Phase {
    Committing,
    Applied,
    Undoing,
    Undone,
    NeedsRecovery,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestBody {
    pub version: u32,
    pub apply_id: String,
    pub undo_id: Option<String>,
    pub phase: Phase,
    pub target: String,
    pub backup: String,
    pub role: String,
    pub source_id: String,
    pub new_id: String,
    pub template_id: String,
    pub item_name: String,
    pub source_before: i64,
    pub source_after: i64,
    pub new_count: i64,
    pub max_count: i64,
    pub destination_x: i64,
    pub destination_y: i64,
    pub template_fingerprint: String,
    pub plan_digest: String,
    pub before_sha256: String,
    pub after_sha256: String,
    pub before_len: u64,
    pub after_len: u64,
    pub reason: Option<String>,
    pub at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub body: ManifestBody,
    pub integrity: String,
}

impl Manifest {
    pub fn seal(body: ManifestBody) -> Result<Self, &'static str> {
        let bytes = serde_json::to_vec(&body).map_err(|_| "manifest_encode_failed")?;
        Ok(Self {
            integrity: crate::native_write::sha256_hex(&bytes),
            body,
        })
    }

    pub fn verify_integrity(&self) -> bool {
        serde_json::to_vec(&self.body)
            .map(|bytes| crate::native_write::sha256_hex(&bytes) == self.integrity)
            .unwrap_or(false)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LedgerRead {
    Missing,
    Valid(Manifest),
    Corrupt(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiskStatus {
    Before,
    After,
    External,
    Unreadable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LedgerState {
    Clean,
    Aborted(Manifest),
    Committed(Manifest),
    UndoPending(Manifest),
    Undone(Manifest),
    NeedsRecovery {
        manifest: Option<Manifest>,
        reason: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplyAction {
    Proceed,
    AlreadyApplied,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UndoAction {
    WriteIntent(Manifest),
    Resume(Manifest),
    AlreadyUndone(Manifest),
}

fn is_hex64(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub fn valid_operation_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

fn within(path: &Path, root: &Path) -> bool {
    #[cfg(windows)]
    {
        let norm = |p: &Path| p.to_string_lossy().replace('/', "\\").to_ascii_lowercase();
        let path = norm(path);
        let mut root = norm(root);
        if !root.ends_with('\\') {
            root.push('\\');
        }
        path.starts_with(&root)
    }
    #[cfg(not(windows))]
    {
        path.starts_with(root)
    }
}

/// 结构化校验账本自身摘要与拆叠算术，不触碰目标档或备份。
pub fn validate_manifest(
    manifest: &Manifest,
    data_dir: &Path,
    target: &Path,
) -> Result<(), &'static str> {
    if !manifest.verify_integrity() {
        return Err("ledger_integrity_mismatch");
    }
    let body = &manifest.body;
    if body.version != TXN_VERSION {
        return Err("ledger_version_unknown");
    }
    if !valid_operation_id(&body.apply_id) {
        return Err("ledger_apply_id_invalid");
    }
    match (body.phase, &body.undo_id) {
        (Phase::Undoing | Phase::Undone, Some(id)) if valid_operation_id(id) => {}
        (Phase::Committing | Phase::Applied, None) => {}
        (Phase::NeedsRecovery, None) => {}
        (Phase::NeedsRecovery, Some(id)) if valid_operation_id(id) => {}
        _ => return Err("ledger_undo_id_invalid"),
    }
    if Path::new(&body.target) != target || !target.is_absolute() {
        return Err("ledger_target_mismatch");
    }
    let backup = Path::new(&body.backup);
    if !backup.is_absolute() || !within(backup, &data_dir.join("backups")) {
        return Err("ledger_backup_outside_store");
    }
    if !matches!(body.role.as_str(), "pmc" | "scav")
        || body.source_id.is_empty()
        || body.new_id.is_empty()
        || body.source_id == body.new_id
        || body.source_id.len() > 128
        || body.new_id.len() > 128
        || body.template_id.is_empty()
        || body.template_id.len() > 128
        || body.item_name.is_empty()
        || body.item_name.len() > 256
    {
        return Err("ledger_identity_invalid");
    }
    if !(2..=COUNT_CAP).contains(&body.max_count)
        || body.source_before < 2
        || body.source_before > body.max_count
        || body.new_count < 1
        || body.new_count > body.max_count
        || body.source_after < 1
        || body.source_after != body.source_before - body.new_count
        || body.source_before + body.new_count > COUNT_CAP
        || body.destination_x < 0
        || body.destination_y < 0
    {
        return Err("ledger_amount_invalid");
    }
    if !is_hex64(&body.template_fingerprint)
        || !is_hex64(&body.plan_digest)
        || !is_hex64(&body.before_sha256)
        || !is_hex64(&body.after_sha256)
        || body.before_sha256 == body.after_sha256
        || body.before_len == 0
        || body.after_len <= body.before_len
        || body.at_ms <= 0
        || body
            .reason
            .as_ref()
            .is_some_and(|reason| reason.is_empty() || reason.len() > 128)
    {
        return Err("ledger_evidence_invalid");
    }
    Ok(())
}

fn slot_for(target: &Path) -> String {
    let identity = fs::canonicalize(target).unwrap_or_else(|_| target.to_path_buf());
    let mut bytes = b"phoenix.native-split.txn-slot.v1\0".to_vec();
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        for unit in identity.as_os_str().encode_wide() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::ffi::OsStrExt;
        bytes.extend_from_slice(identity.as_os_str().as_bytes());
    }
    crate::native_write::sha256_hex(&bytes)
}

pub fn ledger_path(data_dir: &Path, target: &Path) -> PathBuf {
    data_dir
        .join("native-split-txn")
        .join(format!("{}.json", slot_for(target)))
}

pub fn read_ledger(data_dir: &Path, target: &Path) -> LedgerRead {
    let path = ledger_path(data_dir, target);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return LedgerRead::Missing,
        Err(_) => return LedgerRead::Corrupt("ledger_unreadable"),
    };
    let manifest: Manifest = match serde_json::from_slice(&bytes) {
        Ok(manifest) => manifest,
        Err(_) => return LedgerRead::Corrupt("ledger_decode_failed"),
    };
    match validate_manifest(&manifest, data_dir, target) {
        Ok(()) => LedgerRead::Valid(manifest),
        Err(reason) => LedgerRead::Corrupt(reason),
    }
}

pub fn persist_sealed(
    data_dir: &Path,
    target: &Path,
    manifest: &Manifest,
) -> Result<(), &'static str> {
    validate_manifest(manifest, data_dir, target).map_err(|_| "manifest_invalid_before_write")?;
    let path = ledger_path(data_dir, target);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|_| "manifest_directory_failed")?;
    }
    let bytes = serde_json::to_vec(manifest).map_err(|_| "manifest_encode_failed")?;
    crate::atomic::write_atomic(&path, &bytes).map_err(|_| "manifest_write_failed")
}

pub fn persist_manifest(
    data_dir: &Path,
    target: &Path,
    body: ManifestBody,
) -> Result<Manifest, &'static str> {
    let manifest = Manifest::seal(body)?;
    persist_sealed(data_dir, target, &manifest)?;
    Ok(manifest)
}

pub fn disk_status(target: &Path, before_sha: &str, after_sha: &str) -> (DiskStatus, Vec<u8>) {
    match fs::read(target) {
        Ok(bytes) => {
            let sha = crate::native_write::sha256_hex(&bytes);
            let status = if sha == before_sha {
                DiskStatus::Before
            } else if sha == after_sha {
                DiskStatus::After
            } else {
                DiskStatus::External
            };
            (status, bytes)
        }
        Err(_) => (DiskStatus::Unreadable, Vec::new()),
    }
}

pub fn backup_matches(manifest: &Manifest) -> bool {
    let Ok(bytes) = fs::read(&manifest.body.backup) else {
        return false;
    };
    bytes.len() as u64 == manifest.body.before_len
        && crate::native_write::sha256_hex(&bytes) == manifest.body.before_sha256
}

pub fn classify(manifest: Manifest, disk: DiskStatus, backup_ok: bool) -> LedgerState {
    let phase = manifest.body.phase;
    if phase == Phase::NeedsRecovery {
        return LedgerState::NeedsRecovery {
            reason: manifest
                .body
                .reason
                .clone()
                .unwrap_or_else(|| "recovery_required".to_string()),
            manifest: Some(manifest),
        };
    }
    if phase == Phase::Undone {
        return LedgerState::Undone(manifest);
    }
    match (phase, disk, backup_ok) {
        (Phase::Committing, DiskStatus::Before, _) => LedgerState::Aborted(manifest),
        (Phase::Committing | Phase::Applied, DiskStatus::After, true) => {
            LedgerState::Committed(manifest)
        }
        (Phase::Undoing, DiskStatus::Before, _) => LedgerState::Undone(manifest),
        (Phase::Undoing, DiskStatus::After, true) => LedgerState::UndoPending(manifest),
        (_, DiskStatus::After, false) => LedgerState::NeedsRecovery {
            reason: "backup_invalid".to_string(),
            manifest: Some(manifest),
        },
        (_, DiskStatus::External, _) => LedgerState::NeedsRecovery {
            reason: "external_state".to_string(),
            manifest: Some(manifest),
        },
        (_, DiskStatus::Unreadable, _) => LedgerState::NeedsRecovery {
            reason: "profile_unreadable".to_string(),
            manifest: Some(manifest),
        },
        _ => LedgerState::NeedsRecovery {
            reason: "unexpected_before".to_string(),
            manifest: Some(manifest),
        },
    }
}

pub fn inspect_ledger(data_dir: &Path, target: &Path) -> LedgerState {
    match read_ledger(data_dir, target) {
        LedgerRead::Missing => LedgerState::Clean,
        LedgerRead::Corrupt(reason) => LedgerState::NeedsRecovery {
            manifest: None,
            reason: reason.to_string(),
        },
        LedgerRead::Valid(manifest) => {
            let (disk, _) = disk_status(
                target,
                &manifest.body.before_sha256,
                &manifest.body.after_sha256,
            );
            let backup_ok = matches!(
                manifest.body.phase,
                Phase::Committing | Phase::Applied | Phase::Undoing
            ) && disk == DiskStatus::After
                && backup_matches(&manifest);
            let state = classify(manifest, disk, backup_ok);
            match state {
                LedgerState::NeedsRecovery {
                    reason,
                    manifest: Some(manifest),
                } => {
                    let sealed = sealed_recovery(data_dir, target, manifest, &reason);
                    LedgerState::NeedsRecovery {
                        manifest: Some(sealed),
                        reason,
                    }
                }
                LedgerState::Undone(mut manifest) if manifest.body.phase != Phase::Undone => {
                    manifest.body.phase = Phase::Undone;
                    manifest.body.reason = None;
                    if let Ok(sealed) = Manifest::seal(manifest.body.clone()) {
                        if persist_sealed(data_dir, target, &sealed).is_ok() {
                            return LedgerState::Undone(sealed);
                        }
                    }
                    LedgerState::Undone(manifest)
                }
                other => other,
            }
        }
    }
}

pub fn apply_action(state: &LedgerState, apply_id: &str) -> Result<ApplyAction, &'static str> {
    if !valid_operation_id(apply_id) {
        return Err("operation_id_invalid");
    }
    match state {
        LedgerState::Clean | LedgerState::Aborted(_) => Ok(ApplyAction::Proceed),
        LedgerState::Undone(manifest) => {
            if manifest.body.apply_id == apply_id {
                Err("operation_reused")
            } else {
                Ok(ApplyAction::Proceed)
            }
        }
        LedgerState::Committed(manifest) if manifest.body.apply_id == apply_id => {
            Ok(ApplyAction::AlreadyApplied)
        }
        LedgerState::Committed(_) | LedgerState::UndoPending(_) => Err("transaction_pending"),
        LedgerState::NeedsRecovery { .. } => Err("recovery_required"),
    }
}

pub fn undo_action(state: &LedgerState, undo_id: &str) -> Result<UndoAction, &'static str> {
    if !valid_operation_id(undo_id) {
        return Err("operation_id_invalid");
    }
    match state {
        LedgerState::Committed(manifest) => {
            let mut next = manifest.clone();
            next.body.phase = Phase::Undoing;
            next.body.undo_id = Some(undo_id.to_string());
            next.body.reason = None;
            Manifest::seal(next.body)
                .map(UndoAction::WriteIntent)
                .map_err(|_| "manifest_encode_failed")
        }
        LedgerState::UndoPending(manifest) if manifest.body.undo_id.as_deref() == Some(undo_id) => {
            Ok(UndoAction::Resume(manifest.clone()))
        }
        LedgerState::Undone(manifest) if manifest.body.undo_id.as_deref() == Some(undo_id) => {
            Ok(UndoAction::AlreadyUndone(manifest.clone()))
        }
        LedgerState::UndoPending(_) | LedgerState::Undone(_) => Err("undo_conflict"),
        LedgerState::Clean | LedgerState::Aborted(_) => Err("nothing_to_undo"),
        LedgerState::NeedsRecovery { .. } => Err("recovery_required"),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SplitApplyOutcome {
    pub already_applied: bool,
    pub audit_pending: bool,
    pub operation_id: String,
    pub backup_path: String,
    pub before_sha256: String,
    pub after_sha256: String,
    pub plan_digest: String,
    pub source_before: i64,
    pub source_after: i64,
    pub new_count: i64,
    pub new_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SplitUndoOutcome {
    pub already_undone: bool,
    pub audit_pending: bool,
    pub operation_id: String,
    pub apply_operation_id: String,
    pub restored_sha256: String,
}

fn outcome(manifest: &Manifest, already_applied: bool, audit_pending: bool) -> SplitApplyOutcome {
    let body = &manifest.body;
    SplitApplyOutcome {
        already_applied,
        audit_pending,
        operation_id: body.apply_id.clone(),
        backup_path: body.backup.clone(),
        before_sha256: body.before_sha256.clone(),
        after_sha256: body.after_sha256.clone(),
        plan_digest: body.plan_digest.clone(),
        source_before: body.source_before,
        source_after: body.source_after,
        new_count: body.new_count,
        new_id: body.new_id.clone(),
    }
}

fn sealed_recovery(
    data_dir: &Path,
    target: &Path,
    mut manifest: Manifest,
    reason: &str,
) -> Manifest {
    manifest.body.phase = Phase::NeedsRecovery;
    manifest.body.reason = Some(reason.to_string());
    let sealed = match Manifest::seal(manifest.body.clone()) {
        Ok(sealed) => sealed,
        Err(_) => manifest,
    };
    let _ = persist_sealed(data_dir, target, &sealed);
    sealed
}

/// 命令层必须把用户已确认的预览三摘要原样交回；核心执行前绑定原档、模板和完整计划。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SplitApplyBinding<'a> {
    pub before_sha256: &'a str,
    pub template_fingerprint: &'a str,
    pub plan_digest: &'a str,
}

#[allow(clippy::too_many_arguments)]
fn binding_matches_manifest(
    binding: SplitApplyBinding<'_>,
    manifest: &ManifestBody,
    role: &str,
    source_id: &str,
    new_id: &str,
    new_count: i64,
) -> bool {
    binding.before_sha256 == manifest.before_sha256
        && binding.template_fingerprint == manifest.template_fingerprint
        && binding.plan_digest == manifest.plan_digest
        && manifest.role == role
        && manifest.source_id == source_id
        && manifest.new_id == new_id
        && manifest.new_count == new_count
}

/// 在调用方独占写门内执行一次拆叠：排他备份 → 持久 COMMITTING → 原子替换 →
/// 完整复验 → 持久 APPLIED。同一 `operation_id` 对已提交结果幂等重放。
///
/// 此入口保留给不经过预览的库内测试与维护调用；Tauri 命令必须使用
/// `apply_split_transaction_bound`，防止模板或请求变化后按旧预览执行另一笔拆叠。
pub fn apply_split_transaction(
    target: &Path,
    data_dir: &Path,
    db: &Path,
    role: &str,
    source_id: &str,
    new_id: &str,
    new_count: i64,
    operation_id: &str,
    now_ms: i64,
) -> Result<SplitApplyOutcome, String> {
    apply_split_transaction_inner(
        target,
        data_dir,
        db,
        role,
        source_id,
        new_id,
        new_count,
        operation_id,
        now_ms,
        None,
    )
}

/// 绑定预览执行拆叠：先核对写入前哈希、模板指纹、整份计划及请求字段，再进入备份与替换。
/// 同一 `operation_id` 仅能重放原请求；改数量、换新 ID 或换预览后复用旧 ID 均被拒绝。
#[allow(clippy::too_many_arguments)]
pub fn apply_split_transaction_bound(
    target: &Path,
    data_dir: &Path,
    db: &Path,
    role: &str,
    source_id: &str,
    new_id: &str,
    new_count: i64,
    operation_id: &str,
    now_ms: i64,
    binding: SplitApplyBinding<'_>,
) -> Result<SplitApplyOutcome, String> {
    apply_split_transaction_inner(
        target,
        data_dir,
        db,
        role,
        source_id,
        new_id,
        new_count,
        operation_id,
        now_ms,
        Some(binding),
    )
}

#[allow(clippy::too_many_arguments)]
fn apply_split_transaction_inner(
    target: &Path,
    data_dir: &Path,
    db: &Path,
    role: &str,
    source_id: &str,
    new_id: &str,
    new_count: i64,
    operation_id: &str,
    now_ms: i64,
    binding: Option<SplitApplyBinding<'_>>,
) -> Result<SplitApplyOutcome, String> {
    if !target.is_absolute() || !data_dir.is_absolute() || !db.is_absolute() {
        return Err(bad("absolute_paths_required"));
    }
    let state = inspect_ledger(data_dir, target);
    match apply_action(&state, operation_id) {
        Ok(ApplyAction::AlreadyApplied) => {
            let LedgerState::Committed(manifest) = state else {
                return Err(bad("ledger_state_inconsistent"));
            };
            if let Some(binding) = binding {
                if !binding_matches_manifest(
                    binding,
                    &manifest.body,
                    role,
                    source_id,
                    new_id,
                    new_count,
                ) {
                    return Err(bad("operation_reused"));
                }
            }
            return Ok(outcome(&manifest, true, false));
        }
        Ok(ApplyAction::Proceed) => {}
        Err(code) => return Err(bad(code)),
    }
    let raw = fs::read(target).map_err(|_| bad("profile_unreadable"))?;
    let before_sha256 = crate::native_write::sha256_hex(&raw);
    if let Some(binding) = binding {
        if binding.before_sha256 != before_sha256 {
            return Err(bad("stale_preview"));
        }
    }
    let prepared = prepare_split(db, &raw, role, source_id, new_id, new_count)?;
    let plan: SplitPlan = prepared.preview;
    if plan.before_sha256 != before_sha256 {
        return Err(bad("plan_before_hash_mismatch"));
    }
    if let Some(binding) = binding {
        if binding.template_fingerprint != plan.template_fingerprint {
            return Err(bad("template_changed"));
        }
        if binding.plan_digest != plan.plan_digest {
            return Err(bad("plan_mismatch"));
        }
    }
    let backup = crate::native_write::backup_original_exclusive(data_dir, target, &raw)
        .map_err(|_| bad("backup_failed"))?;
    let backup_ok = fs::read(&backup).map(|bytes| bytes == raw).unwrap_or(false);
    if !backup_ok {
        return Err(bad("backup_verify_failed"));
    }
    let body = ManifestBody {
        version: TXN_VERSION,
        apply_id: operation_id.to_string(),
        undo_id: None,
        phase: Phase::Committing,
        target: target.to_string_lossy().into_owned(),
        backup: backup.to_string_lossy().into_owned(),
        role: plan.role.clone(),
        source_id: plan.source_id.clone(),
        new_id: plan.new_id.clone(),
        template_id: plan.template_id.clone(),
        item_name: plan.item_name.clone(),
        source_before: plan.source_before,
        source_after: plan.source_after,
        new_count: plan.new_count,
        max_count: plan.max_count,
        destination_x: plan.destination_x,
        destination_y: plan.destination_y,
        template_fingerprint: plan.template_fingerprint.clone(),
        plan_digest: plan.plan_digest.clone(),
        before_sha256: before_sha256.clone(),
        after_sha256: prepared.after_sha256.clone(),
        before_len: raw.len() as u64,
        after_len: prepared.patched.len() as u64,
        reason: None,
        at_ms: now_ms,
    };
    let committing = persist_manifest(data_dir, target, body).map_err(|code| bad(code))?;

    let current = fs::read(target).map_err(|_| bad("profile_unreadable"))?;
    if current != raw {
        sealed_recovery(data_dir, target, committing, "changed_before_commit");
        return Err(bad("profile_changed"));
    }
    if let Err(_) = crate::atomic::write_atomic(target, &prepared.patched) {
        let (status, bytes) = disk_status(
            target,
            &committing.body.before_sha256,
            &committing.body.after_sha256,
        );
        match status {
            DiskStatus::Before => return Err(bad("write_failed")),
            DiskStatus::After if bytes == prepared.patched => {}
            _ => {
                sealed_recovery(data_dir, target, committing, "write_outcome_unknown");
                return Err(bad("write_failed_recovery_required"));
            }
        }
    }

    let verified = fs::read(target)
        .map(|bytes| {
            bytes == prepared.patched
                && crate::native_write::sha256_hex(&bytes) == prepared.after_sha256
        })
        .unwrap_or(false);
    if !verified {
        sealed_recovery(data_dir, target, committing, "verification_failed");
        return Err(bad("verify_failed_recovery_required"));
    }
    let mut applied = committing;
    applied.body.phase = Phase::Applied;
    applied.body.at_ms = now_ms;
    match Manifest::seal(applied.body.clone()) {
        Ok(sealed) => match persist_sealed(data_dir, target, &sealed) {
            Ok(()) => Ok(outcome(&sealed, false, false)),
            Err(_) => Ok(outcome(&applied, false, true)),
        },
        Err(_) => Ok(outcome(&applied, false, true)),
    }
}

/// 在调用方独占写门内撤回一次拆叠。独立持久 `UNDOING` 意图绑定原 apply ID 和
/// 当前写后哈希；恢复原备份后保留 `UNDONE` 墓碑，相同撤回 ID 可幂等重放。
pub fn undo_split_transaction(
    target: &Path,
    data_dir: &Path,
    undo_id: &str,
    now_ms: i64,
    expected_after_sha256: Option<&str>,
) -> Result<SplitUndoOutcome, String> {
    if !target.is_absolute() || !data_dir.is_absolute() {
        return Err(bad("absolute_paths_required"));
    }
    let state = inspect_ledger(data_dir, target);
    let (manifest, persist_intent) = match undo_action(&state, undo_id) {
        Ok(UndoAction::AlreadyUndone(manifest)) => {
            return Ok(SplitUndoOutcome {
                already_undone: true,
                audit_pending: false,
                operation_id: undo_id.to_string(),
                apply_operation_id: manifest.body.apply_id.clone(),
                restored_sha256: manifest.body.before_sha256.clone(),
            });
        }
        Ok(UndoAction::WriteIntent(next)) => (next, true),
        Ok(UndoAction::Resume(manifest)) => (manifest, false),
        Err(code) => return Err(bad(code)),
    };
    if let Some(expected) = expected_after_sha256 {
        if expected != manifest.body.after_sha256 {
            return Err(bad("undo_conflict"));
        }
    }
    if persist_intent {
        persist_sealed(data_dir, target, &manifest).map_err(|code| bad(code))?;
    }
    let backup = match fs::read(&manifest.body.backup) {
        Ok(bytes)
            if bytes.len() as u64 == manifest.body.before_len
                && crate::native_write::sha256_hex(&bytes) == manifest.body.before_sha256 =>
        {
            bytes
        }
        _ => {
            sealed_recovery(data_dir, target, manifest, "backup_invalid");
            return Err(bad("backup_invalid_recovery_required"));
        }
    };
    let (status, _) = disk_status(
        target,
        &manifest.body.before_sha256,
        &manifest.body.after_sha256,
    );
    match status {
        DiskStatus::Before => {}
        DiskStatus::After => {
            if crate::atomic::write_atomic(target, &backup).is_err() {
                let (after_error, _) = disk_status(
                    target,
                    &manifest.body.before_sha256,
                    &manifest.body.after_sha256,
                );
                if after_error != DiskStatus::Before {
                    sealed_recovery(data_dir, target, manifest, "undo_outcome_unknown");
                    return Err(bad("undo_failed_recovery_required"));
                }
            }
        }
        DiskStatus::External | DiskStatus::Unreadable => {
            sealed_recovery(data_dir, target, manifest, "undo_external_state");
            return Err(bad("undo_conflict_recovery_required"));
        }
    }
    let restored = fs::read(target)
        .map(|bytes| bytes == backup)
        .unwrap_or(false);
    if !restored {
        sealed_recovery(data_dir, target, manifest, "undo_verification_failed");
        return Err(bad("undo_verify_failed_recovery_required"));
    }
    let mut done = manifest;
    done.body.phase = Phase::Undone;
    done.body.at_ms = now_ms;
    let (already_undone, audit_pending) = match Manifest::seal(done.body.clone()) {
        Ok(sealed) => match persist_sealed(data_dir, target, &sealed) {
            Ok(()) => (false, false),
            Err(_) => (false, true),
        },
        Err(_) => (false, true),
    };
    Ok(SplitUndoOutcome {
        already_undone,
        audit_pending,
        operation_id: undo_id.to_string(),
        apply_operation_id: done.body.apply_id,
        restored_sha256: done.body.before_sha256,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);
    const OP: &str = "split-test-op";
    const UNDO: &str = "split-test-undo";
    const NEW_ID: &str = "cccccccccccccccccccccccc";
    const NOW: i64 = 1_800_000_000_000;

    struct Scratch {
        root: PathBuf,
        target: PathBuf,
        data: PathBuf,
        db: PathBuf,
        raw: Vec<u8>,
    }

    impl Scratch {
        fn new(name: &str) -> Self {
            let root = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("target")
                .join("native-split-txn-test-scratch")
                .join(format!(
                    "{name}-{}-{}",
                    std::process::id(),
                    SEQ.fetch_add(1, Ordering::SeqCst)
                ));
            let _ = fs::remove_dir_all(&root);
            let data = root.join("data");
            let target = root.join("profile.json");
            fs::create_dir_all(&data).unwrap();
            let fixtures = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests")
                .join("fixtures")
                .join("native-split");
            let db = fs::canonicalize(fixtures.join("db")).unwrap();
            let raw = fs::read(fixtures.join("profile.json")).unwrap();
            fs::write(&target, &raw).unwrap();
            Self {
                root,
                target,
                data,
                db,
                raw,
            }
        }

        fn apply(&self, op: &str) -> Result<SplitApplyOutcome, String> {
            apply_split_transaction(
                &self.target,
                &self.data,
                &self.db,
                "pmc",
                "ammo_source",
                NEW_ID,
                20,
                op,
                NOW,
            )
        }

        fn undo(&self, id: &str, expected: Option<&str>) -> Result<SplitUndoOutcome, String> {
            undo_split_transaction(&self.target, &self.data, id, NOW + 1, expected)
        }

        fn manifest(&self) -> Manifest {
            match read_ledger(&self.data, &self.target) {
                LedgerRead::Valid(manifest) => manifest,
                other => panic!("expected valid ledger, got {other:?}"),
            }
        }

        fn backups(&self) -> Vec<PathBuf> {
            let mut out = Vec::new();
            let root = self.data.join("backups");
            if let Ok(entries) = fs::read_dir(root) {
                let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
                paths.sort();
                for path in paths {
                    if path.is_dir() {
                        if let Ok(children) = fs::read_dir(path) {
                            out.extend(children.flatten().map(|e| e.path()));
                        }
                    } else {
                        out.push(path);
                    }
                }
            }
            out
        }

        fn set_phase(&self, phase: Phase, undo_id: Option<&str>) {
            let mut manifest = self.manifest();
            manifest.body.phase = phase;
            manifest.body.undo_id = undo_id.map(str::to_string);
            manifest.body.reason = None;
            let sealed = Manifest::seal(manifest.body).unwrap();
            persist_sealed(&self.data, &self.target, &sealed).unwrap();
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn apply_backup_replace_verify_undo_tombstone_and_idempotent_replay() {
        let s = Scratch::new("lifecycle");
        let prepared = prepare_split(&s.db, &s.raw, "pmc", "ammo_source", NEW_ID, 20).unwrap();
        let outcome = s.apply(OP).unwrap();
        assert!(!outcome.already_applied);
        assert!(!outcome.audit_pending);
        assert_eq!(outcome.operation_id, OP);
        assert_eq!(outcome.source_before, 60);
        assert_eq!(outcome.source_after, 40);
        assert_eq!(outcome.new_count, 20);
        assert_eq!(outcome.new_id, NEW_ID);
        assert_eq!(outcome.after_sha256, prepared.after_sha256);
        assert_eq!(fs::read(&s.target).unwrap(), prepared.patched);
        assert_eq!(fs::read(&outcome.backup_path).unwrap(), s.raw);
        assert_eq!(s.backups().len(), 1);

        let replay = s.apply(OP).unwrap();
        assert!(replay.already_applied);
        let mut expected_replay = outcome.clone();
        expected_replay.already_applied = true;
        assert_eq!(replay, expected_replay);
        assert_eq!(s.backups().len(), 1);
        assert_eq!(s.manifest().body.phase, Phase::Applied);

        let rejected = s.undo(UNDO, Some(&"0".repeat(64))).unwrap_err();
        assert_eq!(rejected, bad("undo_conflict"));
        assert_eq!(s.manifest().body.phase, Phase::Applied);
        assert_eq!(fs::read(&s.target).unwrap(), prepared.patched);

        let undone = s.undo(UNDO, Some(&outcome.after_sha256)).unwrap();
        assert!(!undone.already_undone);
        assert!(!undone.audit_pending);
        assert_eq!(undone.operation_id, UNDO);
        assert_eq!(undone.apply_operation_id, OP);
        assert_eq!(undone.restored_sha256, outcome.before_sha256);
        assert_eq!(fs::read(&s.target).unwrap(), s.raw);
        assert_eq!(s.manifest().body.phase, Phase::Undone);
        assert_eq!(s.manifest().body.apply_id, OP);
        assert_eq!(s.manifest().body.undo_id.as_deref(), Some(UNDO));
        assert_eq!(s.backups().len(), 1);
        assert!(Path::new(&outcome.backup_path).exists());

        let replay_undo = s.undo(UNDO, Some(&outcome.after_sha256)).unwrap();
        assert!(replay_undo.already_undone);
        assert_eq!(replay_undo.restored_sha256, outcome.before_sha256);
        assert_eq!(
            s.undo("other-undo", Some(&outcome.after_sha256))
                .unwrap_err(),
            bad("undo_conflict")
        );
    }

    #[test]
    fn new_operation_after_tombstone_uses_new_slot_and_keeps_history_backup() {
        let s = Scratch::new("next-op");
        let first = s.apply(OP).unwrap();
        s.undo(UNDO, None).unwrap();
        assert_eq!(s.apply(OP).unwrap_err(), bad("operation_reused"));
        let next_id = "dddddddddddddddddddddddd";
        let second = apply_split_transaction(
            &s.target,
            &s.data,
            &s.db,
            "pmc",
            "ammo_source",
            next_id,
            15,
            "split-next",
            NOW + 2,
        )
        .unwrap();
        assert_ne!(second.backup_path, first.backup_path);
        assert_eq!(s.backups().len(), 2);
        assert!(Path::new(&first.backup_path).exists());
        assert_eq!(second.source_before, 60);
        assert_eq!(second.source_after, 45);
        assert_eq!(s.manifest().body.phase, Phase::Applied);
        s.undo("undo-next", None).unwrap();
        assert_eq!(s.undo(UNDO, None).unwrap_err(), bad("undo_conflict"));
    }

    #[test]
    fn undo_intent_binds_expected_after_and_can_resume_after_crash() {
        let s = Scratch::new("undo-resume");
        let applied = s.apply(OP).unwrap();
        // 模拟意图已落盘、替换尚未开始：UNDOING + A 仍应继续恢复 B。
        s.set_phase(Phase::Undoing, Some(UNDO));
        assert!(matches!(
            inspect_ledger(&s.data, &s.target),
            LedgerState::UndoPending(_)
        ));
        let resumed = s.undo(UNDO, Some(&applied.after_sha256)).unwrap();
        assert!(!resumed.already_undone);
        assert_eq!(fs::read(&s.target).unwrap(), s.raw);
        assert_eq!(s.manifest().body.phase, Phase::Undone);

        // 模拟已恢复 B，但 UNDONE 墓碑尚未保存：扫描应判为已撤回并可补墓碑。
        let s = Scratch::new("undo-after-restore");
        s.apply(OP).unwrap();
        s.set_phase(Phase::Undoing, Some(UNDO));
        fs::write(&s.target, &s.raw).unwrap();
        assert!(matches!(
            inspect_ledger(&s.data, &s.target),
            LedgerState::Undone(_)
        ));
        let replay = s.undo(UNDO, None).unwrap();
        assert!(replay.already_undone);
        assert_eq!(fs::read(&s.target).unwrap(), s.raw);
        assert_eq!(s.manifest().body.phase, Phase::Undone);
    }

    #[test]
    fn committing_before_is_aborted_and_a_new_apply_may_proceed() {
        let s = Scratch::new("abort");
        s.apply(OP).unwrap();
        // 回到未写盘的原件，而账本只到 COMMITTING：这是可证明的未提交。
        fs::write(&s.target, &s.raw).unwrap();
        s.set_phase(Phase::Committing, None);
        assert!(matches!(
            inspect_ledger(&s.data, &s.target),
            LedgerState::Aborted(_)
        ));
        let again = s.apply("split-after-abort").unwrap();
        assert!(!again.already_applied);
        assert_eq!(s.backups().len(), 2);
        assert_ne!(fs::read(&s.target).unwrap(), s.raw);
        assert_eq!(s.manifest().body.phase, Phase::Applied);
    }

    #[test]
    fn committing_after_recovers_as_committed_and_preserves_audit_obligation() {
        let s = Scratch::new("resume-commit");
        let applied = s.apply(OP).unwrap();
        s.set_phase(Phase::Committing, None);
        assert!(matches!(
            inspect_ledger(&s.data, &s.target),
            LedgerState::Committed(_)
        ));
        let replay = s.apply(OP).unwrap();
        assert!(replay.already_applied);
        assert_eq!(replay.backup_path, applied.backup_path);
        assert_eq!(s.backups().len(), 1);
        assert_eq!(s.manifest().body.phase, Phase::Committing);
        // 未完成账本收尾前，不同 apply 保持锁闭。
        assert_eq!(s.apply("other-op").unwrap_err(), bad("transaction_pending"));
        s.undo(UNDO, Some(&applied.after_sha256)).unwrap();
        assert_eq!(s.manifest().body.phase, Phase::Undone);
    }

    #[test]
    fn corrupt_ledger_or_arithmetic_locks_all_operations_without_touching_disk() {
        let s = Scratch::new("ledger-tamper");
        s.apply(OP).unwrap();
        let after = fs::read(&s.target).unwrap();
        let mut manifest = s.manifest();
        manifest.body.source_after += 1;
        let path = ledger_path(&s.data, &s.target);
        fs::write(&path, serde_json::to_vec(&manifest).unwrap()).unwrap();
        assert!(matches!(
            inspect_ledger(&s.data, &s.target),
            LedgerState::NeedsRecovery { .. }
        ));
        assert_eq!(s.apply("new-op").unwrap_err(), bad("recovery_required"));
        assert_eq!(s.undo(UNDO, None).unwrap_err(), bad("recovery_required"));
        assert_eq!(fs::read(&s.target).unwrap(), after);
        assert_eq!(s.backups().len(), 1);

        fs::write(&path, b"{not-json").unwrap();
        assert_eq!(
            inspect_ledger(&s.data, &s.target),
            LedgerState::NeedsRecovery {
                manifest: None,
                reason: "ledger_decode_failed".to_string()
            }
        );
        assert_eq!(s.undo(UNDO, None).unwrap_err(), bad("recovery_required"));
    }

    #[test]
    fn external_state_and_invalid_backup_persist_recovery_lock_without_overwrite() {
        let s = Scratch::new("external");
        let _applied = s.apply(OP).unwrap();
        let external = b"{\"external\":true}".to_vec();
        fs::write(&s.target, &external).unwrap();
        assert!(matches!(
            inspect_ledger(&s.data, &s.target),
            LedgerState::NeedsRecovery { .. }
        ));
        assert_eq!(s.undo(UNDO, None).unwrap_err(), bad("recovery_required"));
        assert_eq!(fs::read(&s.target).unwrap(), external);
        assert_eq!(s.manifest().body.phase, Phase::NeedsRecovery);
        assert_eq!(s.manifest().body.reason.as_deref(), Some("external_state"));
        fs::write(&s.target, &s.raw).unwrap();
        assert_eq!(s.apply("after-lock").unwrap_err(), bad("recovery_required"));
        assert_eq!(fs::read(&s.target).unwrap(), s.raw);

        let s = Scratch::new("bad-backup");
        let applied = s.apply(OP).unwrap();
        let mut backup = fs::read(&applied.backup_path).unwrap();
        backup[0] ^= 1;
        fs::write(&applied.backup_path, backup).unwrap();
        let after = fs::read(&s.target).unwrap();
        assert_eq!(s.undo(UNDO, None).unwrap_err(), bad("recovery_required"));
        assert_eq!(fs::read(&s.target).unwrap(), after);
        assert_eq!(s.manifest().body.phase, Phase::NeedsRecovery);
        assert_eq!(s.manifest().body.reason.as_deref(), Some("backup_invalid"));
    }

    #[test]
    fn ineligible_preview_fails_before_backup_and_never_creates_ledger() {
        let s = Scratch::new("ineligible");
        let result = apply_split_transaction(
            &s.target,
            &s.data,
            &s.db,
            "pmc",
            "ammo_source",
            NEW_ID,
            60,
            "bad-count",
            NOW,
        );
        assert!(result.is_err());
        assert_eq!(fs::read(&s.target).unwrap(), s.raw);
        assert!(s.backups().is_empty());
        assert_eq!(read_ledger(&s.data, &s.target), LedgerRead::Missing);
        assert_eq!(s.apply("bad id").unwrap_err(), bad("operation_id_invalid"));
    }

    #[test]
    fn bound_apply_rejects_stale_preview_template_change_and_plan_mismatch_before_any_write() {
        let s = Scratch::new("binding");
        let prepared = prepare_split(&s.db, &s.raw, "pmc", "ammo_source", NEW_ID, 20).unwrap();
        let plan = prepared.preview;
        let good = SplitApplyBinding {
            before_sha256: &plan.before_sha256,
            template_fingerprint: &plan.template_fingerprint,
            plan_digest: &plan.plan_digest,
        };
        let bound = |count: i64, binding: SplitApplyBinding<'_>, db: &Path| {
            apply_split_transaction_bound(
                &s.target,
                &s.data,
                db,
                "pmc",
                "ammo_source",
                NEW_ID,
                count,
                OP,
                NOW,
                binding,
            )
        };
        let assert_untouched = || {
            assert_eq!(fs::read(&s.target).unwrap(), s.raw);
            assert!(s.backups().is_empty());
            assert_eq!(read_ledger(&s.data, &s.target), LedgerRead::Missing);
        };

        // 原档已变化：在执行规划、备份和 COMMITTING 之前拒绝旧预览。
        let zero = "0".repeat(64);
        let stale = SplitApplyBinding {
            before_sha256: &zero,
            ..good
        };
        assert_eq!(bound(20, stale, &s.db).unwrap_err(), bad("stale_preview"));
        assert_untouched();

        // 原档未变，但模板的合法 StackMaxSize 由 80 改为 100：不得沿用旧计划。
        let changed_db = s.root.join("changed-db");
        let templates = changed_db.join("templates");
        fs::create_dir_all(&templates).unwrap();
        let fixture_items = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join("native-split")
            .join("db")
            .join("templates")
            .join("items.json");
        let text = String::from_utf8(fs::read(fixture_items).unwrap()).unwrap();
        let changed = text.replace("\"StackMaxSize\": 80", "\"StackMaxSize\": 100");
        assert_ne!(text, changed);
        fs::write(templates.join("items.json"), changed).unwrap();
        let new_plan =
            prepare_split(&changed_db, &s.raw, "pmc", "ammo_source", NEW_ID, 20).unwrap();
        assert_ne!(
            new_plan.preview.template_fingerprint,
            plan.template_fingerprint
        );
        assert_eq!(new_plan.preview.max_count, 100);
        assert_eq!(
            bound(20, good, &changed_db).unwrap_err(),
            bad("template_changed")
        );
        assert_untouched();

        // 模板未变而请求数量不同：旧 planDigest 必须拒绝新计划。
        assert_eq!(bound(25, good, &s.db).unwrap_err(), bad("plan_mismatch"));
        assert_untouched();

        let wrong_digest = SplitApplyBinding {
            plan_digest: &zero,
            ..good
        };
        assert_eq!(
            bound(20, wrong_digest, &s.db).unwrap_err(),
            bad("plan_mismatch")
        );
        assert_untouched();

        let applied = bound(20, good, &s.db).unwrap();
        assert!(!applied.already_applied);
        assert_eq!(applied.after_sha256, prepared.after_sha256);
        assert_eq!(fs::read(&s.target).unwrap(), prepared.patched);
        let replay = bound(20, good, &s.db).unwrap();
        assert!(replay.already_applied);
        assert_eq!(replay.backup_path, applied.backup_path);
        assert_eq!(s.backups().len(), 1);

        // 已提交后同一操作 ID 仅重放原请求；换数量、换新叠 ID 或换摘要都拒绝。
        assert_eq!(bound(21, good, &s.db).unwrap_err(), bad("operation_reused"));
        assert_eq!(
            bound(20, wrong_digest, &s.db).unwrap_err(),
            bad("operation_reused")
        );
        let other_id = "dddddddddddddddddddddddd";
        assert_eq!(
            apply_split_transaction_bound(
                &s.target,
                &s.data,
                &s.db,
                "pmc",
                "ammo_source",
                other_id,
                20,
                OP,
                NOW,
                good,
            )
            .unwrap_err(),
            bad("operation_reused")
        );
        assert_eq!(fs::read(&s.target).unwrap(), prepared.patched);
        assert_eq!(s.backups().len(), 1);

        s.undo(UNDO, Some(&applied.after_sha256)).unwrap();
        assert_eq!(bound(20, good, &s.db).unwrap_err(), bad("operation_reused"));
        assert_eq!(fs::read(&s.target).unwrap(), s.raw);
    }
}
