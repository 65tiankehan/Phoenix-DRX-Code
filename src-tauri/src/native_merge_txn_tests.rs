//! 事务合并的注入式端到端测试：仅用隔离临时目录与合成档案夹具。
#[cfg(test)]
use super::*;
use crate::native_merge_error::Disposition;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("native-merge")
        .join(name)
}

fn preview_for(raw: &[u8]) -> MergePreview {
    preview_merge(&fixture("db"), raw, "pmc", "ammo_target", "ammo_source").unwrap()
}

struct Scene {
    root: PathBuf,
    target: PathBuf,
    data: PathBuf,
    raw: Vec<u8>,
    p: MergePreview,
}

impl Scene {
    fn new(tag: &str) -> Self {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!(
                "phx-merge-integration-{tag}-{}-{n}",
                std::process::id()
            ));
        let _ = fs::remove_dir_all(&root);
        let data = root.join("appdata");
        fs::create_dir_all(&data).unwrap();
        let target = root.join("profile.json");
        let raw = fs::read(fixture("profile-pmc-overflow.json")).unwrap();
        fs::write(&target, &raw).unwrap();
        let p = preview_for(&raw);
        Self {
            root,
            target,
            data,
            raw,
            p,
        }
    }
}

impl Drop for Scene {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn persist_real(store: &Path, target: &Path, manifest: &txn::Manifest) -> Result<(), String> {
    txn::persist_sealed(store, target, manifest).map_err(str::to_string)
}

fn apply_injected<F, V, R, P>(
    s: &Scene,
    op: &str,
    write_fn: F,
    verify_fn: V,
    restore_fn: R,
    persist_fn: P,
) -> Result<MergeApplyResult, String>
where
    F: FnMut(&Path, &[u8]) -> std::io::Result<()>,
    V: FnMut(&Path, &MergePreview) -> bool,
    R: FnMut(&Path, &[u8]) -> std::io::Result<()>,
    P: FnMut(&Path, &Path, &txn::Manifest) -> Result<(), String>,
{
    let db = fixture("db");
    apply_merge_transaction_impl(
        &s.target,
        &db,
        &s.data,
        "pmc",
        "ammo_target",
        "ammo_source",
        &s.p.before_sha256,
        &s.p.template_fingerprint,
        &s.p.plan_digest,
        op,
        write_fn,
        verify_fn,
        restore_fn,
        persist_fn,
    )
}

fn undo_injected<R, P>(
    s: &Scene,
    undo: &str,
    restore: R,
    persist: P,
) -> Result<MergeUndoResult, String>
where
    R: FnMut(&Path, &[u8]) -> std::io::Result<()>,
    P: FnMut(&Path, &Path, &txn::Manifest) -> Result<(), String>,
{
    undo_merge_transaction_impl(&s.target, &s.data, undo, restore, persist)
}

fn code(err: &str) -> &str {
    err.strip_prefix("native_merge:").unwrap_or(err)
}

fn applied_scene(tag: &str) -> (Scene, MergeApplyResult) {
    let s = Scene::new(tag);
    let op = "apply-main";
    let r = apply_injected(
        &s,
        op,
        |p, b| crate::atomic::write_atomic(p, b),
        verify_merge_disk,
        |p, b| crate::atomic::write_atomic(p, b),
        persist_real,
    )
    .unwrap();
    (s, r)
}

#[test]
fn committed_transaction_is_idempotent_and_blocks_other_operations() {
    let (s, first) = applied_scene("idempotent");
    assert!(!first.audit_pending);
    assert_eq!(first.operation_id, "apply-main");
    assert_ne!(fs::read(&s.target).unwrap(), s.raw);
    assert_eq!(
        crate::native_write::sha256_hex(&fs::read(&s.target).unwrap()),
        first.preview.after_sha256
    );
    assert!(
        matches!(txn::inspect_ledger(&s.data, &s.target), txn::LedgerState::Committed(m) if m.body.phase == txn::Phase::Applied)
    );
    assert!(undo_available_for(&s.target, &s.data));

    let second = apply_injected(
        &s,
        "apply-main",
        |_p, _b| panic!("idempotent replay must not write"),
        |_p, _q| panic!("idempotent replay must not verify/rewrite"),
        |_p, _b| panic!("idempotent replay must not restore"),
        |_a, _b, _c| panic!("idempotent replay must not append a new audit"),
    )
    .unwrap();
    assert_eq!(second.preview, first.preview);
    assert_eq!(second.backup_path, first.backup_path);
    assert!(!second.audit_pending);

    let err = apply_injected(
        &s,
        "apply-other",
        |p, b| crate::atomic::write_atomic(p, b),
        verify_merge_disk,
        |p, b| crate::atomic::write_atomic(p, b),
        persist_real,
    )
    .unwrap_err();
    assert_eq!(code(&err), "transaction_pending");
    assert!(matches!(
        txn::inspect_ledger(&s.data, &s.target),
        txn::LedgerState::Committed(_)
    ));
}

#[test]
fn intent_failure_and_definite_write_failure_keep_original_and_allow_retry() {
    let s = Scene::new("intent-fail");
    let err = apply_injected(
        &s,
        "apply-1",
        |p, b| crate::atomic::write_atomic(p, b),
        verify_merge_disk,
        |p, b| crate::atomic::write_atomic(p, b),
        |_a, _b, _c| Err("injected intent store failure".to_string()),
    )
    .unwrap_err();
    assert_eq!(code(&err), "intent_failed");
    assert_eq!(
        MergeError::from_internal(err, "apply", Some("apply-1")).disposition,
        Disposition::W0
    );
    assert_eq!(fs::read(&s.target).unwrap(), s.raw);
    assert!(matches!(
        txn::inspect_ledger(&s.data, &s.target),
        txn::LedgerState::Clean
    ));

    let err = apply_injected(
        &s,
        "apply-2",
        |_p, _b| {
            Err(std::io::Error::other(
                "injected write failure before replace",
            ))
        },
        verify_merge_disk,
        |_p, _b| Err(std::io::Error::other("restore must not be attempted")),
        persist_real,
    )
    .unwrap_err();
    assert_eq!(code(&err), "write_failed");
    assert_eq!(
        MergeError::from_internal(err, "apply", Some("apply-2")).disposition,
        Disposition::W0
    );
    assert_eq!(fs::read(&s.target).unwrap(), s.raw);
    assert!(matches!(
        txn::inspect_ledger(&s.data, &s.target),
        txn::LedgerState::Aborted(_)
    ));

    let ok = apply_injected(
        &s,
        "apply-3",
        |p, b| crate::atomic::write_atomic(p, b),
        verify_merge_disk,
        |p, b| crate::atomic::write_atomic(p, b),
        persist_real,
    )
    .unwrap();
    assert_eq!(ok.preview.after_sha256, s.p.after_sha256);
    assert!(undo_available_for(&s.target, &s.data));
}

#[test]
fn ambiguous_write_failure_locks_without_claiming_bytes() {
    let s = Scene::new("ambiguous-write");
    let after = {
        let raw_value = strict_json::decode_profile(&s.raw).unwrap();
        prepare_merge(
            &s.raw,
            &raw_value,
            &fixture("db"),
            "pmc",
            "ammo_target",
            "ammo_source",
        )
        .unwrap()
        .patched
    };
    let corrupt = after[..after.len() / 2].to_vec();
    let err = apply_injected(
        &s,
        "apply-bad",
        |p, _b| {
            fs::write(p, &corrupt)?;
            Err(std::io::Error::other("injected partial replace"))
        },
        verify_merge_disk,
        |p, b| crate::atomic::write_atomic(p, b),
        persist_real,
    )
    .unwrap_err();
    assert_eq!(code(&err), "write_result_unknown");
    assert_eq!(
        MergeError::from_internal(err, "apply", Some("apply-bad")).disposition,
        Disposition::W3
    );
    assert_eq!(fs::read(&s.target).unwrap(), corrupt);
    assert!(matches!(
        txn::inspect_ledger(&s.data, &s.target),
        txn::LedgerState::NeedsRecovery { .. }
    ));
    assert!(!undo_available_for(&s.target, &s.data));
    for op in ["apply-bad", "apply-next"] {
        let again = apply_injected(
            &s,
            op,
            |p, b| crate::atomic::write_atomic(p, b),
            verify_merge_disk,
            |p, b| crate::atomic::write_atomic(p, b),
            persist_real,
        )
        .unwrap_err();
        assert_eq!(code(&again), "recovery_required");
    }
    let undo_err = undo_injected(
        &s,
        "undo-x",
        |p, b| crate::atomic::write_atomic(p, b),
        persist_real,
    )
    .unwrap_err();
    assert_eq!(code(&undo_err), "recovery_required");
    assert_eq!(fs::read(&s.target).unwrap(), corrupt);
}

#[test]
fn final_applied_persist_failure_returns_audit_pending_and_is_replay_safe() {
    let s = Scene::new("audit-apply");
    let mut calls = 0;
    let r = apply_injected(
        &s,
        "apply-audit",
        |p, b| crate::atomic::write_atomic(p, b),
        verify_merge_disk,
        |p, b| crate::atomic::write_atomic(p, b),
        |a, b, m| {
            calls += 1;
            if calls == 2 {
                Err("injected Applied persist failure".to_string())
            } else {
                persist_real(a, b, m)
            }
        },
    )
    .unwrap();
    assert!(r.audit_pending);
    assert_eq!(
        crate::native_write::sha256_hex(&fs::read(&s.target).unwrap()),
        s.p.after_sha256
    );
    assert!(
        matches!(txn::inspect_ledger(&s.data, &s.target), txn::LedgerState::Committed(m) if m.body.phase == txn::Phase::Committing)
    );
    let replay = apply_injected(
        &s,
        "apply-audit",
        |_p, _b| panic!("replay must not write"),
        verify_merge_disk,
        |p, b| crate::atomic::write_atomic(p, b),
        persist_real,
    )
    .unwrap();
    assert!(replay.audit_pending);
    assert_eq!(replay.preview, s.p);
    assert!(apply_injected(
        &s,
        "apply-new",
        |p, b| crate::atomic::write_atomic(p, b),
        verify_merge_disk,
        |p, b| crate::atomic::write_atomic(p, b),
        persist_real,
    )
    .is_err());
    let undone = undo_injected(
        &s,
        "undo-audit",
        |p, b| crate::atomic::write_atomic(p, b),
        persist_real,
    )
    .unwrap();
    assert!(!undone.audit_pending);
    assert_eq!(fs::read(&s.target).unwrap(), s.raw);
}

#[test]
fn verify_failure_rolls_back_with_tombstone_and_allows_new_transaction() {
    let s = Scene::new("verify-rollback");
    let err = apply_injected(
        &s,
        "apply-v",
        |p, b| crate::atomic::write_atomic(p, b),
        |_p, _q| false,
        |p, b| crate::atomic::write_atomic(p, b),
        persist_real,
    )
    .unwrap_err();
    assert_eq!(code(&err), "verify_failed_rolled_back");
    assert_eq!(
        MergeError::from_internal(err, "apply", Some("apply-v")).disposition,
        Disposition::W1
    );
    assert_eq!(fs::read(&s.target).unwrap(), s.raw);
    assert!(
        matches!(txn::inspect_ledger(&s.data, &s.target), txn::LedgerState::Undone(m) if m.body.undo_id.as_deref().is_some_and(|id| id.starts_with("rollback.")))
    );
    assert!(!undo_available_for(&s.target, &s.data));
    let ok = apply_injected(
        &s,
        "apply-again",
        |p, b| crate::atomic::write_atomic(p, b),
        verify_merge_disk,
        |p, b| crate::atomic::write_atomic(p, b),
        persist_real,
    )
    .unwrap();
    assert_eq!(ok.preview, s.p);
}

#[test]
fn verify_failure_with_failed_or_foreign_restore_locks_and_preserves_evidence() {
    let after = {
        let s = Scene::new("compute-after");
        let value = strict_json::decode_profile(&s.raw).unwrap();
        prepare_merge(
            &s.raw,
            &value,
            &fixture("db"),
            "pmc",
            "ammo_target",
            "ammo_source",
        )
        .unwrap()
        .patched
    };
    for (tag, foreign) in [("restore-fail", false), ("restore-foreign", true)] {
        let s = Scene::new(tag);
        let err = apply_injected(
            &s,
            "apply-x",
            |p, b| crate::atomic::write_atomic(p, b),
            |_p, _q| false,
            |p, b| {
                if foreign {
                    let mut changed = b.to_vec();
                    changed.extend_from_slice(b" ");
                    fs::write(p, changed)?;
                    Ok(())
                } else {
                    Err(std::io::Error::other("injected restore failure"))
                }
            },
            persist_real,
        )
        .unwrap_err();
        let want = if foreign {
            "verify_failed_rollback_skipped"
        } else {
            "verify_failed_rollback_failed"
        };
        assert_eq!(code(&err), want);
        assert_eq!(
            MergeError::from_internal(err, "apply", Some("apply-x")).disposition,
            Disposition::W3
        );
        assert!(matches!(
            txn::inspect_ledger(&s.data, &s.target),
            txn::LedgerState::NeedsRecovery { .. }
        ));
        assert!(apply_injected(
            &s,
            "apply-next",
            |p, b| crate::atomic::write_atomic(p, b),
            verify_merge_disk,
            |p, b| crate::atomic::write_atomic(p, b),
            persist_real,
        )
        .is_err());
        if foreign {
            let got = fs::read(&s.target).unwrap();
            // 注入的 restore 在原始备份字节后追加一字节，不是正常还原后的 B。
            let want = [s.raw.clone(), b" ".to_vec()].concat();
            assert_eq!(got.len(), want.len());
            if got != want {
                let first = got
                    .iter()
                    .zip(&want)
                    .position(|(a, b)| a != b)
                    .unwrap_or(got.len());
                panic!(
                    "foreign restore bytes differ at {first}: got_sha={} want_sha={} after_sha={} raw_len={} after_len={}",
                    crate::native_write::sha256_hex(&got),
                    crate::native_write::sha256_hex(&want),
                    crate::native_write::sha256_hex(&after),
                    s.raw.len(),
                    after.len(),
                );
            }
        } else {
            assert_eq!(fs::read(&s.target).unwrap(), after);
        }
    }
}

#[test]
fn undo_requires_durable_intent_and_replays_with_same_operation_id() {
    let (s, _) = applied_scene("undo-intent");
    let before_bytes = fs::read(&s.target).unwrap();
    let err = undo_injected(
        &s,
        "undo-1",
        |p, b| crate::atomic::write_atomic(p, b),
        |_a, _b, _c| Err("injected intent store failure".to_string()),
    )
    .unwrap_err();
    assert_eq!(code(&err), "undo_intent_failed");
    assert_eq!(
        MergeError::from_internal(err, "undo", Some("undo-1")).disposition,
        Disposition::W0
    );
    assert_eq!(fs::read(&s.target).unwrap(), before_bytes);
    assert!(
        matches!(txn::inspect_ledger(&s.data, &s.target), txn::LedgerState::Committed(m) if m.body.phase == txn::Phase::Applied && m.body.undo_id.is_none())
    );

    let done = undo_injected(
        &s,
        "undo-1",
        |p, b| crate::atomic::write_atomic(p, b),
        persist_real,
    )
    .unwrap();
    assert_eq!(done.operation_id, "undo-1");
    assert_eq!(done.apply_operation_id, "apply-main");
    assert_eq!(done.profile_sha256, s.p.before_sha256);
    assert_eq!(
        (done.restored_target_count, done.restored_source_count),
        (s.p.target_before, s.p.source_before)
    );
    assert!(!done.already_undone);
    assert!(!done.audit_pending);
    assert_eq!(fs::read(&s.target).unwrap(), s.raw);
    assert!(
        matches!(txn::inspect_ledger(&s.data, &s.target), txn::LedgerState::Undone(m) if m.body.phase == txn::Phase::Undone && m.body.undo_id.as_deref() == Some("undo-1"))
    );
    assert!(!undo_available_for(&s.target, &s.data));

    let replay = undo_injected(
        &s,
        "undo-1",
        |_p, _b| panic!("already-undone replay must not restore again"),
        persist_real,
    )
    .unwrap();
    assert!(replay.already_undone);
    assert!(!replay.audit_pending);
    assert_eq!(replay.profile_sha256, s.p.before_sha256);
    assert_eq!(fs::read(&s.target).unwrap(), s.raw);
    assert_eq!(
        code(
            &undo_injected(
                &s,
                "undo-2",
                |_p, _b| panic!("conflicting undo id must not restore"),
                persist_real,
            )
            .unwrap_err()
        ),
        "undo_conflict"
    );
}

#[test]
fn undo_tombstone_persist_failure_is_recoverable_by_same_id_replay() {
    let (s, _) = applied_scene("undo-tombstone");
    let mut calls = 0;
    let done = undo_injected(
        &s,
        "undo-a",
        |p, b| crate::atomic::write_atomic(p, b),
        |a, b, m| {
            calls += 1;
            if calls == 2 {
                Err("injected Undone persist failure".to_string())
            } else {
                persist_real(a, b, m)
            }
        },
    )
    .unwrap();
    assert!(done.audit_pending);
    assert!(!done.already_undone);
    assert_eq!(fs::read(&s.target).unwrap(), s.raw);
    assert!(
        matches!(txn::inspect_ledger(&s.data, &s.target), txn::LedgerState::Undone(m) if m.body.phase == txn::Phase::Undoing)
    );
    assert!(!undo_available_for(&s.target, &s.data));
    let replay = undo_injected(
        &s,
        "undo-a",
        |_p, _b| panic!("resume with before bytes must not restore again"),
        persist_real,
    )
    .unwrap();
    assert!(replay.already_undone);
    assert!(!replay.audit_pending);
    assert!(
        matches!(txn::inspect_ledger(&s.data, &s.target), txn::LedgerState::Undone(m) if m.body.phase == txn::Phase::Undone && m.body.undo_id.as_deref() == Some("undo-a"))
    );
    assert_eq!(fs::read(&s.target).unwrap(), s.raw);

    let new_apply = apply_injected(
        &s,
        "apply-after-undo",
        |p, b| crate::atomic::write_atomic(p, b),
        verify_merge_disk,
        |p, b| crate::atomic::write_atomic(p, b),
        persist_real,
    )
    .unwrap();
    assert_eq!(new_apply.preview, s.p);
    assert!(
        matches!(txn::inspect_ledger(&s.data, &s.target), txn::LedgerState::Committed(m) if m.body.apply_id == "apply-after-undo")
    );
}

#[test]
fn undo_restore_failure_or_foreign_bytes_locks_and_never_clobbers() {
    for (tag, foreign) in [("undo-fail", false), ("undo-foreign", true)] {
        let (s, _) = applied_scene(tag);
        let after_bytes = fs::read(&s.target).unwrap();
        let err = undo_injected(
            &s,
            "undo-x",
            |p, b| {
                if foreign {
                    let mut changed = b.to_vec();
                    changed.extend_from_slice(b" ");
                    fs::write(p, changed)?;
                    Ok(())
                } else {
                    Err(std::io::Error::other("injected restore failure"))
                }
            },
            persist_real,
        )
        .unwrap_err();
        assert_eq!(code(&err), "undo_failed");
        assert_eq!(
            MergeError::from_internal(err, "undo", Some("undo-x")).disposition,
            Disposition::W3
        );
        assert!(matches!(
            txn::inspect_ledger(&s.data, &s.target),
            txn::LedgerState::NeedsRecovery { .. }
        ));
        assert!(!undo_available_for(&s.target, &s.data));
        if foreign {
            assert_eq!(
                fs::read(&s.target).unwrap(),
                [s.raw.clone(), b" ".to_vec()].concat()
            );
        } else {
            assert_eq!(fs::read(&s.target).unwrap(), after_bytes);
        }
        for op in ["undo-x", "undo-y"] {
            assert_eq!(
                code(
                    &undo_injected(
                        &s,
                        op,
                        |p, b| crate::atomic::write_atomic(p, b),
                        persist_real,
                    )
                    .unwrap_err()
                ),
                "recovery_required"
            );
        }
        assert_eq!(
            code(
                &apply_injected(
                    &s,
                    "apply-new",
                    |p, b| crate::atomic::write_atomic(p, b),
                    verify_merge_disk,
                    |p, b| crate::atomic::write_atomic(p, b),
                    persist_real,
                )
                .unwrap_err()
            ),
            "recovery_required"
        );
    }
}
