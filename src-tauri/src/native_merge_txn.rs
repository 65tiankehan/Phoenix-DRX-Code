//! S4 合并写链的持久意图账本与纯判定。
//!
//! 本模块只服务“同模板两叠溢出合并”，不改已验收的四条写链。账本按规范化目标路径
//! 分槽保存：`COMMITTING` 必须在替换原档前落盘；目标写后仍为 `COMMITTING` 也能凭
//! 完整写后字节与备份判为已提交。`UNDONE` 是保留的终态墓碑，不删除账本，因此撤回后
//! 删除记录失败不会制造“盘面已还原但账本仍说可撤回”的假状态。

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

pub const TXN_VERSION: u32 = 2;
pub const FIELD: &str = "upd.StackObjectsCount";
const MAX_COUNT: i64 = 1_000_000;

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
    pub target_before: i64,
    pub target_after: i64,
    pub source_before: i64,
    pub source_after: i64,
    pub max_count: i64,
    pub moved: i64,
    pub role: String,
    pub target_id: String,
    pub source_id: String,
    pub template_id: String,
    pub item_name: String,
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

    pub fn is_undone(&self) -> bool {
        self.body.phase == Phase::Undone
            || (self.body.phase == Phase::Undoing && self.body.undo_id.is_some())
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

fn is_hex64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn valid_operation_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn within(path: &Path, root: &Path) -> bool {
    #[cfg(windows)]
    {
        let norm = |p: &Path| p.to_string_lossy().replace('/', "\\").to_ascii_lowercase();
        let p = norm(path);
        let mut r = norm(root);
        if !r.ends_with('\\') {
            r.push('\\');
        }
        p.starts_with(&r)
    }
    #[cfg(not(windows))]
    {
        path.starts_with(root)
    }
}

/// 校验账本自身的完整性与算术不变量。哈希只作偶发损坏/半写证据，不宣称抗恶意重算。
pub fn validate_manifest(
    manifest: &Manifest,
    data_dir: &Path,
    target: &Path,
) -> Result<(), &'static str> {
    if !manifest.verify_integrity() {
        return Err("ledger_integrity_mismatch");
    }
    let b = &manifest.body;
    if b.version != TXN_VERSION {
        return Err("ledger_version_unknown");
    }
    if !valid_operation_id(&b.apply_id) {
        return Err("ledger_apply_id_invalid");
    }
    match (b.phase, &b.undo_id) {
        (Phase::Undoing | Phase::Undone, Some(id)) if valid_operation_id(id) => {}
        (Phase::Committing | Phase::Applied, None) => {}
        (Phase::NeedsRecovery, None) => {}
        (Phase::NeedsRecovery, Some(id)) if valid_operation_id(id) => {}
        _ => return Err("ledger_undo_id_invalid"),
    }
    if Path::new(&b.target) != target || !target.is_absolute() {
        return Err("ledger_target_mismatch");
    }
    let backup = Path::new(&b.backup);
    if !backup.is_absolute() || !within(backup, &data_dir.join("backups")) {
        return Err("ledger_backup_outside_store");
    }
    if !matches!(b.role.as_str(), "pmc" | "scav")
        || b.target_id.is_empty()
        || b.source_id.is_empty()
        || b.target_id == b.source_id
        || b.target_id.len() > 128
        || b.source_id.len() > 128
        || b.template_id.is_empty()
        || b.template_id.len() > 128
        || b.item_name.is_empty()
        || b.item_name.len() > 256
    {
        return Err("ledger_identity_invalid");
    }
    if !(2..=MAX_COUNT).contains(&b.max_count)
        || b.target_before < 1
        || b.target_before >= b.target_after
        || b.target_after != b.max_count
        || b.moved != b.target_after - b.target_before
        || b.source_before < 1
        || b.source_after < 1
        || b.source_after != b.source_before - b.moved
        || b.target_before + b.source_before != b.target_after + b.source_after
    {
        return Err("ledger_amount_invalid");
    }
    if !is_hex64(&b.template_fingerprint)
        || !is_hex64(&b.plan_digest)
        || !is_hex64(&b.before_sha256)
        || !is_hex64(&b.after_sha256)
        || b.before_sha256 == b.after_sha256
        || b.after_len == 0
        || b.at_ms <= 0
        || b.reason
            .as_ref()
            .is_some_and(|r| r.is_empty() || r.len() > 128)
    {
        return Err("ledger_evidence_invalid");
    }
    Ok(())
}

fn slot_for(target: &Path) -> Result<String, &'static str> {
    // 使用可存在的规范路径与 UTF-16 码元，避免 Windows 尾斜杠/短长路径别名与 lossy 字符。
    let identity = fs::canonicalize(target).unwrap_or_else(|_| target.to_path_buf());
    let mut bytes = b"phoenix.native-merge.txn-slot.v2\0".to_vec();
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
    Ok(crate::native_write::sha256_hex(&bytes))
}

pub fn ledger_path(data_dir: &Path, target: &Path) -> Result<PathBuf, &'static str> {
    Ok(data_dir
        .join("native-merge-txn")
        .join(format!("{}.json", slot_for(target)?)))
}

/// 读取并校验指定档案的槽位。缺失才是干净；读失败、半写或坏摘要都属于待恢复。
pub fn read_ledger(data_dir: &Path, target: &Path) -> LedgerRead {
    let Ok(path) = ledger_path(data_dir, target) else {
        return LedgerRead::Corrupt("ledger_slot_failed");
    };
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return LedgerRead::Missing,
        Err(_) => return LedgerRead::Corrupt("ledger_unreadable"),
    };
    let manifest: Manifest = match serde_json::from_slice(&bytes) {
        Ok(m) => m,
        Err(_) => return LedgerRead::Corrupt("ledger_decode_failed"),
    };
    match validate_manifest(&manifest, data_dir, target) {
        Ok(()) => LedgerRead::Valid(manifest),
        Err(reason) => LedgerRead::Corrupt(reason),
    }
}

pub fn manifest_bytes(manifest: &Manifest) -> Result<Vec<u8>, &'static str> {
    serde_json::to_vec(manifest).map_err(|_| "manifest_encode_failed")
}

/// 将密封后的账本覆盖写入该槽位。仅用于本槽位状态迁移，调用者必须持有应用写锁。
pub fn persist_manifest(
    data_dir: &Path,
    target: &Path,
    body: ManifestBody,
) -> Result<Manifest, &'static str> {
    let manifest = Manifest::seal(body)?;
    persist_sealed(data_dir, target, &manifest)?;
    Ok(manifest)
}

pub fn persist_sealed(
    data_dir: &Path,
    target: &Path,
    manifest: &Manifest,
) -> Result<(), &'static str> {
    validate_manifest(manifest, data_dir, target).map_err(|_| "manifest_invalid_before_write")?;
    let path = ledger_path(data_dir, target)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|_| "manifest_directory_failed")?;
    }
    let bytes = manifest_bytes(manifest)?;
    crate::atomic::write_atomic(&path, &bytes).map_err(|_| "manifest_write_failed")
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

/// 纯状态表：相同输入永远得到同一判定，测试无需真实写盘即可枚举崩溃断点。
pub fn classify(manifest: Manifest, disk: DiskStatus, backup_ok: bool) -> LedgerState {
    let phase = manifest.body.phase;
    if phase == Phase::NeedsRecovery {
        let reason = manifest
            .body
            .reason
            .clone()
            .unwrap_or_else(|| "recovery_required".to_string());
        return LedgerState::NeedsRecovery {
            manifest: Some(manifest),
            reason,
        };
    }
    if phase == Phase::Undone {
        return LedgerState::Undone(manifest);
    }
    match (phase, disk, backup_ok) {
        (Phase::Committing, DiskStatus::Before, _) => LedgerState::Aborted(manifest),
        (Phase::Committing | Phase::Applied, DiskStatus::After, true)
            if phase == Phase::Committing =>
        {
            LedgerState::Committed(manifest)
        }
        (Phase::Applied, DiskStatus::After, true) => LedgerState::Committed(manifest),
        (Phase::Undoing, DiskStatus::Before, _) => LedgerState::Undone(manifest),
        (Phase::Undoing, DiskStatus::After, true) => LedgerState::UndoPending(manifest),
        (_, DiskStatus::After, false) => LedgerState::NeedsRecovery {
            manifest: Some(manifest),
            reason: "backup_invalid".to_string(),
        },
        (_, DiskStatus::External, _) => LedgerState::NeedsRecovery {
            manifest: Some(manifest),
            reason: "external_state".to_string(),
        },
        (_, DiskStatus::Unreadable, _) => LedgerState::NeedsRecovery {
            manifest: Some(manifest),
            reason: "profile_unreadable".to_string(),
        },
        (_, DiskStatus::Before, _) => LedgerState::NeedsRecovery {
            manifest: Some(manifest),
            reason: "unexpected_before".to_string(),
        },
        // After + 坏备份与末尾兜底，保留现场，绝不据坏备份写盘。
        _ => LedgerState::NeedsRecovery {
            manifest: Some(manifest),
            reason: "backup_invalid".to_string(),
        },
    }
}

/// 写入/撤回入口共用的磁盘判定：仅当需要备份时才读取它。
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
            classify(manifest, disk, backup_ok)
        }
    }
}

/// 应用入口的纯门禁：Clean/Aborted/Undone 可开新事务；同 ID 已提交只回执，不二次扣数。
pub fn apply_action(state: &LedgerState, apply_id: &str) -> Result<ApplyAction, &'static str> {
    if !valid_operation_id(apply_id) {
        return Err("operation_id_invalid");
    }
    match state {
        LedgerState::Clean | LedgerState::Aborted(_) => Ok(ApplyAction::Proceed),
        LedgerState::Undone(m) => {
            if m.body.apply_id == apply_id {
                Err("operation_reused")
            } else {
                Ok(ApplyAction::Proceed)
            }
        }
        LedgerState::Committed(m) | LedgerState::UndoPending(m) => {
            if state_is_committed(state) && m.body.apply_id == apply_id && m.body.undo_id.is_none()
            {
                Ok(ApplyAction::AlreadyApplied)
            } else {
                Err("transaction_pending")
            }
        }
        LedgerState::NeedsRecovery { .. } => Err("recovery_required"),
    }
}

fn state_is_committed(state: &LedgerState) -> bool {
    matches!(
        state,
        LedgerState::Committed(m)
            if m.body.phase == Phase::Committing || m.body.phase == Phase::Applied
    )
}

/// 撤回入口的纯门禁：撤回有独立操作 ID，只有同一 ID 能续做/回放。
pub fn undo_action(state: &LedgerState, undo_id: &str) -> Result<UndoAction, &'static str> {
    if !valid_operation_id(undo_id) {
        return Err("operation_id_invalid");
    }
    match state {
        LedgerState::Committed(m) => {
            let mut next = m.clone();
            next.body.phase = Phase::Undoing;
            next.body.undo_id = Some(undo_id.to_string());
            next.body.reason = None;
            Manifest::seal(next.body)
                .map(UndoAction::WriteIntent)
                .map_err(|_| "manifest_encode_failed")
        }
        LedgerState::UndoPending(m) => {
            if m.body.undo_id.as_deref() == Some(undo_id) {
                Ok(UndoAction::Resume(m.clone()))
            } else {
                Err("undo_conflict")
            }
        }
        LedgerState::Undone(m) => {
            if m.body.undo_id.as_deref() == Some(undo_id) {
                Ok(UndoAction::AlreadyUndone(m.clone()))
            } else {
                Err("undo_conflict")
            }
        }
        LedgerState::Clean | LedgerState::Aborted(_) => Err("nothing_to_undo"),
        LedgerState::NeedsRecovery { .. } => Err("recovery_required"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    fn scratch(tag: &str) -> PathBuf {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        // 收紧的系统 TEMP 对测试子进程不可写；合成账本夹具统一放到 crate target 下。
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("phx-merge-txn-{tag}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("backups").join("k")).unwrap();
        dir
    }

    fn sample(dir: &Path) -> ManifestBody {
        ManifestBody {
            version: TXN_VERSION,
            apply_id: "apply-1".to_string(),
            undo_id: None,
            phase: Phase::Committing,
            target: dir.join("profile.json").to_string_lossy().into_owned(),
            backup: dir
                .join("backups")
                .join("k")
                .join("before.json")
                .to_string_lossy()
                .into_owned(),
            target_before: 30,
            target_after: 50,
            source_before: 40,
            source_after: 20,
            max_count: 50,
            moved: 20,
            role: "pmc".to_string(),
            target_id: "ammo_target".to_string(),
            source_id: "ammo_source".to_string(),
            template_id: "ammo_tpl".to_string(),
            item_name: "Synthetic ammo".to_string(),
            template_fingerprint: "a".repeat(64),
            plan_digest: "b".repeat(64),
            before_sha256: "c".repeat(64),
            after_sha256: "d".repeat(64),
            before_len: 120,
            after_len: 120,
            reason: None,
            at_ms: 1_700_000_000_000,
        }
    }

    fn sealed(dir: &Path, phase: Phase, undo: Option<&str>) -> Manifest {
        let mut b = sample(dir);
        b.phase = phase;
        b.undo_id = undo.map(str::to_string);
        Manifest::seal(b).unwrap()
    }

    #[test]
    fn classify_commit_intent_before_and_after_without_guessing() {
        let dir = scratch("classify-commit");
        let m = sealed(&dir, Phase::Committing, None);
        assert!(matches!(
            classify(m.clone(), DiskStatus::Before, false),
            LedgerState::Aborted(_)
        ));
        assert!(matches!(
            classify(m.clone(), DiskStatus::After, true),
            LedgerState::Committed(_)
        ));
        for disk in [DiskStatus::External, DiskStatus::Unreadable] {
            assert!(matches!(
                classify(m.clone(), disk, true),
                LedgerState::NeedsRecovery { .. }
            ));
        }
        assert!(matches!(
            classify(m, DiskStatus::After, false),
            LedgerState::NeedsRecovery { .. }
        ));
    }

    #[test]
    fn classify_undo_and_terminal_matrix() {
        let dir = scratch("classify-undo");
        let applied = sealed(&dir, Phase::Applied, None);
        assert!(matches!(
            classify(applied.clone(), DiskStatus::After, true),
            LedgerState::Committed(_)
        ));
        assert!(matches!(
            classify(applied, DiskStatus::Before, true),
            LedgerState::NeedsRecovery { .. }
        ));
        let undoing = sealed(&dir, Phase::Undoing, Some("undo-1"));
        assert!(matches!(
            classify(undoing.clone(), DiskStatus::After, true),
            LedgerState::UndoPending(_)
        ));
        assert!(matches!(
            classify(undoing.clone(), DiskStatus::Before, false),
            LedgerState::Undone(_)
        ));
        assert!(matches!(
            classify(undoing, DiskStatus::After, false),
            LedgerState::NeedsRecovery { .. }
        ));
        let undone = sealed(&dir, Phase::Undone, Some("undo-1"));
        for disk in [
            DiskStatus::Before,
            DiskStatus::After,
            DiskStatus::External,
            DiskStatus::Unreadable,
        ] {
            assert!(matches!(
                classify(undone.clone(), disk, false),
                LedgerState::Undone(_)
            ));
        }
        let mut nr = sealed(&dir, Phase::NeedsRecovery, None);
        nr.body.reason = Some("rollback_failed".to_string());
        nr.integrity = Manifest::seal(nr.body.clone()).unwrap().integrity;
        match classify(nr, DiskStatus::After, true) {
            LedgerState::NeedsRecovery { reason, .. } => assert_eq!(reason, "rollback_failed"),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn ledger_roundtrip_validation_and_corruption_are_fail_closed() {
        let dir = scratch("roundtrip");
        let target = dir.join("profile.json");
        fs::write(&target, b"before").unwrap();
        let body = sample(&dir);
        let saved = persist_manifest(&dir, &target, body.clone()).unwrap();
        assert_eq!(read_ledger(&dir, &target), LedgerRead::Valid(saved.clone()));
        assert_eq!(validate_manifest(&saved, &dir, &target), Ok(()));
        assert!(Manifest::seal(body.clone()).unwrap().verify_integrity());
        let mut bad = body.clone();
        bad.target_after = 49;
        bad.moved = 19;
        bad.source_after = 21;
        let mut sealed_bad = Manifest::seal(bad).unwrap();
        assert_eq!(
            validate_manifest(&sealed_bad, &dir, &target).unwrap_err(),
            "ledger_amount_invalid"
        );
        sealed_bad.body.target_after = 50;
        assert_eq!(
            validate_manifest(&sealed_bad, &dir, &target).unwrap_err(),
            "ledger_integrity_mismatch"
        );
        let path = ledger_path(&dir, &target).unwrap();
        fs::write(&path, b"{half").unwrap();
        assert_eq!(
            read_ledger(&dir, &target),
            LedgerRead::Corrupt("ledger_decode_failed")
        );
        let mut outside = body;
        outside.backup = dir.join("elsewhere.json").to_string_lossy().into_owned();
        let m = Manifest::seal(outside).unwrap();
        assert_eq!(
            validate_manifest(&m, &dir, &target).unwrap_err(),
            "ledger_backup_outside_store"
        );
    }

    #[test]
    fn apply_and_undo_gates_are_idempotent_only_for_same_operation() {
        let dir = scratch("gates");
        assert_eq!(
            apply_action(&LedgerState::Clean, "apply-1"),
            Ok(ApplyAction::Proceed)
        );
        assert_eq!(
            apply_action(&LedgerState::Clean, "../bad"),
            Err("operation_id_invalid")
        );
        let committed = LedgerState::Committed(sealed(&dir, Phase::Applied, None));
        assert_eq!(
            apply_action(&committed, "apply-1"),
            Ok(ApplyAction::AlreadyApplied)
        );
        assert_eq!(
            apply_action(&committed, "apply-2"),
            Err("transaction_pending")
        );
        match undo_action(&committed, "undo-1").unwrap() {
            UndoAction::WriteIntent(m) => {
                assert_eq!(m.body.phase, Phase::Undoing);
                assert_eq!(m.body.undo_id.as_deref(), Some("undo-1"));
            }
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(
            undo_action(&LedgerState::Clean, "undo-1"),
            Err("nothing_to_undo")
        );
        let pending = LedgerState::UndoPending(sealed(&dir, Phase::Undoing, Some("undo-1")));
        assert!(matches!(
            undo_action(&pending, "undo-1"),
            Ok(UndoAction::Resume(_))
        ));
        assert_eq!(undo_action(&pending, "undo-2"), Err("undo_conflict"));
        let undone_state = LedgerState::Undone(sealed(&dir, Phase::Undone, Some("undo-1")));
        assert!(matches!(
            undo_action(&undone_state, "undo-1"),
            Ok(UndoAction::AlreadyUndone(_))
        ));
        assert_eq!(undo_action(&undone_state, "undo-2"), Err("undo_conflict"));
        assert_eq!(
            apply_action(&undone_state, "apply-1"),
            Err("operation_reused")
        );
        assert_eq!(
            apply_action(&undone_state, "apply-2"),
            Ok(ApplyAction::Proceed)
        );
        let locked = LedgerState::NeedsRecovery {
            manifest: None,
            reason: "ledger_decode_failed".to_string(),
        };
        assert_eq!(apply_action(&locked, "apply-2"), Err("recovery_required"));
        assert_eq!(undo_action(&locked, "undo-2"), Err("recovery_required"));
    }
}
