//! 备份服务 —— 存档写入前自动备份（领域铁律：备份先行）。
//! 备份目录：<appData>/backups/<profileKey>；文件名为 ISO 时间戳（`:`/`.` 换 `-`）。
//! 每个存档最多保留 MAX_BACKUPS 份；清理只触碰合法备份文件，且绝不碰正在用于回档的那份。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use chrono::Utc;
use serde::Serialize;
use sha1::{Digest, Sha1};
use tauri::Manager;

const MAX_BACKUPS: usize = 10;
const BACKUP_FORMAT: &str = "%Y-%m-%dT%H-%M-%S-%3fZ";

/// 备份/回档/删除的进程内串行锁。回档期间的「写前备份 → 覆盖 → 消耗选中份」必须是一个临界区，
/// 否则并发的写前备份可能在同一毫秒撞名，或在回档前把选中的旧份清理掉。
static BACKUP_LOCK: Mutex<()> = Mutex::new(());

/// 备份清单行（id = 文件名主名，供回档 / 删除定位；timeMs 供前端格式化日期列）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupRow {
    pub id: String,
    pub time_ms: i64,
}

/// 备份键：文件主名 + 小写完整路径的 sha1 前 12 位（与旧版语义一致）
pub(crate) fn profile_key(profile_path: &Path) -> Result<String, String> {
    let stem = profile_path
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or_else(|| "无法解析存档文件名".to_string())?;
    let lower = profile_path.to_string_lossy().to_lowercase();
    let mut hasher = Sha1::new();
    hasher.update(lower.as_bytes());
    let hex = format!("{:x}", hasher.finalize());
    Ok(format!("{}_{}", stem, &hex[..12]))
}

/// 写入前备份：源文件存在则完整字节复制到备份目录并清理旧份。
/// 返回备份文件路径；源不存在返回 None。失败抛错，由调用方阻断写入。
pub fn backup_before_write(
    app: &tauri::AppHandle,
    profile_path: &Path,
) -> Result<Option<PathBuf>, String> {
    let root = backups_root(app)?;
    let _guard = lock_backups();
    backup_before_write_at(&root, profile_path, None)
}

fn backups_root(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    Ok(app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("backups"))
}

fn lock_backups() -> std::sync::MutexGuard<'static, ()> {
    BACKUP_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn backup_dir_at(root: &Path, profile_path: &Path) -> Result<PathBuf, String> {
    let key = profile_key(profile_path)?;
    Ok(root.join(key))
}

/// 调用方必须持有 BACKUP_LOCK。`protect` 是正在被回档、尚未成功写入目标前不可清理的备份文件名。
fn backup_before_write_at(
    root: &Path,
    profile_path: &Path,
    protect: Option<&str>,
) -> Result<Option<PathBuf>, String> {
    // 不拿 exists() 判断：权限/IO 错误也会被 exists() 报成 false，从而静默跳过写前备份。
    // 直接读一次既明确区分「源缺失」与「源不可读」，也让备份内容是一份一致快照。
    let bytes = match fs::read(profile_path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("写前备份读取存档失败：{e}")),
    };
    let dir = backup_dir_at(root, profile_path)?;
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;

    // 同一毫秒内再次备份时分配下一个未占用的毫秒，绝不覆盖已有备份。
    // 也保证新份的 id 严格大于现有最新份，避免系统时钟回拨把新备份排成旧份后立刻清理。
    let ms = next_backup_ms(&dir, Utc::now().timestamp_millis())?;
    let dt = chrono::DateTime::<Utc>::from_timestamp_millis(ms)
        .ok_or_else(|| "备份时间戳超出可表示范围".to_string())?;
    let stamp = dt.format(BACKUP_FORMAT);
    let dest = dir.join(format!("{}.json", stamp));
    crate::atomic::write_atomic(&dest, &bytes).map_err(|e| format!("写前备份落盘失败：{e}"))?;
    trim_old_backups(&dir, protect);
    Ok(Some(dest))
}

fn backup_ms(id: &str) -> Option<i64> {
    if !is_safe_backup_id(id) {
        return None;
    }
    chrono::NaiveDateTime::parse_from_str(id, BACKUP_FORMAT)
        .ok()
        .map(|dt| dt.and_utc().timestamp_millis())
}

fn next_backup_ms(dir: &Path, now_ms: i64) -> Result<i64, String> {
    let mut next = now_ms;
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let is_file = entry.file_type().map(|t| t.is_file()).unwrap_or(false);
            if !is_file {
                continue;
            }
            let name = entry.file_name();
            let Some(stem) = name.to_str().and_then(|n| n.strip_suffix(".json")) else {
                continue;
            };
            if let Some(ms) = backup_ms(stem) {
                next = next.max(ms.saturating_add(1));
            }
        }
    }
    // 防御极端目录数量或异常未来时间导致的冲突；时间上仍保持单调。
    for _ in 0..100_000 {
        let dt = chrono::DateTime::<Utc>::from_timestamp_millis(next)
            .ok_or_else(|| "备份时间戳超出可表示范围".to_string())?;
        let name = format!("{}.json", dt.format(BACKUP_FORMAT));
        if !dir.join(name).exists() {
            return Ok(next);
        }
        next = next
            .checked_add(1)
            .ok_or_else(|| "备份时间戳超出可表示范围".to_string())?;
    }
    Err("无法分配唯一的备份时间戳".to_string())
}

/// 只清理符合备份命名规则的文件，保留最新 MAX_BACKUPS 份。
/// `protect` 指定的备份计入上限但不会被删除。清理失败不阻断本次写前备份（已落盘），下次再试。
fn trim_old_backups(dir: &Path, protect: Option<&str>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut names: Vec<String> = entries
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
        .filter_map(|e| e.file_name().to_str().map(|s| s.to_string()))
        .filter_map(|n| {
            let stem = n.strip_suffix(".json")?;
            backup_ms(stem).map(|_| stem.to_string())
        })
        .collect();
    names.sort_by_key(|id| backup_ms(id).unwrap_or(i64::MIN));
    let remove_count = names.len().saturating_sub(MAX_BACKUPS);
    for id in names
        .into_iter()
        .filter(|id| protect != Some(format!("{id}.json").as_str()))
        .take(remove_count)
    {
        let _ = fs::remove_file(dir.join(format!("{id}.json")));
    }
}

// ———————— 备份页（14-backup）：清单 / 回档 / 删除 ————————

/// 备份 id 安全校验：只放行 ISO 时间戳文件名（防路径穿越），与 backup_before_write 命名一致
fn is_safe_backup_id(id: &str) -> bool {
    id.len() == "2026-10-17T09-30-00-123Z".len()
        && id.bytes().all(|b| {
            b.is_ascii_alphanumeric() || b == b'-' || b == b'T' || b == b'Z'
        })
}

/// 备份清单：按时间倒序（文件名字典序倒序，ISO 时间戳天然有序）；目录缺失为空清单
pub fn backup_list(app: &tauri::AppHandle, profile_path: &Path) -> Result<Vec<BackupRow>, String> {
    let root = backups_root(app)?;
    let _guard = lock_backups();
    backup_list_at(&root, profile_path)
}

fn backup_list_at(root: &Path, profile_path: &Path) -> Result<Vec<BackupRow>, String> {
    let dir = backup_dir_at(root, profile_path)?;
    let mut names: Vec<String> = match fs::read_dir(&dir) {
        Ok(rd) => rd
            .filter_map(|e| e.ok())
            .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
            .filter_map(|e| e.file_name().to_str().map(|s| s.to_string()))
            .filter(|n| n.ends_with(".json"))
            .collect(),
        // 目录不存在 = 尚无备份
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.to_string()),
    };
    names.sort();
    names.reverse();
    Ok(names
        .iter()
        .filter_map(|n| {
            let stem = n.strip_suffix(".json")?;
            let t = backup_ms(stem)?;
            Some(BackupRow {
                id: stem.to_string(),
                time_ms: t,
            })
        })
        .collect())
}

/// 回档：当前档案先备份（写前铁律）→ 用选中备份覆盖 → 成功后才消耗该备份。
/// 选中份在写前备份的清理阶段被保护；任一步失败都保留选中份，写目标失败时当前档也保持原样。
pub fn backup_restore(
    app: &tauri::AppHandle,
    profile_path: &Path,
    backup_id: &str,
) -> Result<(), String> {
    let root = backups_root(app)?;
    let _guard = lock_backups();
    backup_restore_at(&root, profile_path, backup_id)
}

fn backup_restore_at(root: &Path, profile_path: &Path, backup_id: &str) -> Result<(), String> {
    restore_with(root, profile_path, backup_id, |path, bytes| {
        crate::atomic::write_atomic(path, bytes).map_err(|e| e.to_string())
    })
}

fn restore_with<F>(
    root: &Path,
    profile_path: &Path,
    backup_id: &str,
    write_target: F,
) -> Result<(), String>
where
    F: FnOnce(&Path, &[u8]) -> Result<(), String>,
{
    if backup_ms(backup_id).is_none() {
        return Err("备份标识不合法".to_string());
    }
    let dir = backup_dir_at(root, profile_path)?;
    let src = dir.join(format!("{}.json", backup_id));
    let content = fs::read(&src).map_err(|e| format!("读取选中的备份失败：{e}"))?;
    // 覆盖前把当前态也留一份；清理旧份时必须保护 src，等目标写成功后再消耗它。
    backup_before_write_at(root, profile_path, Some(&format!("{backup_id}.json")))?;
    write_target(profile_path, &content)?;
    fs::remove_file(&src).map_err(|e| e.to_string())?;
    Ok(())
}

/// 删除单份备份：仅移除该文件，不影响当前档案
pub fn backup_delete(
    app: &tauri::AppHandle,
    profile_path: &Path,
    backup_id: &str,
) -> Result<(), String> {
    let root = backups_root(app)?;
    let _guard = lock_backups();
    backup_delete_at(&root, profile_path, backup_id)
}

fn backup_delete_at(root: &Path, profile_path: &Path, backup_id: &str) -> Result<(), String> {
    if backup_ms(backup_id).is_none() {
        return Err("备份标识不合法".to_string());
    }
    let dir = backup_dir_at(root, profile_path)?;
    fs::remove_file(dir.join(format!("{}.json", backup_id))).map_err(|e| e.to_string())
}

/// 只接受「这个存档自己的备份目录下、命名合法且确实存在的备份文件」，
/// 用于校验持久化的撤回记录，防止改坏记录后把任意文件当备份写回存档。
pub(crate) fn backup_id_at(
    root: &Path,
    profile_path: &Path,
    backup_path: &Path,
) -> Result<String, String> {
    let dir = backup_dir_at(root, profile_path)?;
    if backup_path.parent() != Some(dir.as_path()) || !backup_path.is_file() {
        return Err("撤回记录指向的不是当前存档的备份".to_string());
    }
    let name = backup_path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "撤回记录的备份文件名无效".to_string())?;
    let id = name
        .strip_suffix(".json")
        .ok_or_else(|| "撤回记录的备份文件名无效".to_string())?;
    if backup_ms(id).is_none() || backup_path != dir.join(name) {
        return Err("撤回记录的备份标识不合法".to_string());
    }
    Ok(id.to_string())
}

pub(crate) fn backup_id_for_target(
    app: &tauri::AppHandle,
    profile_path: &Path,
    backup_path: &Path,
) -> Result<String, String> {
    let root = backups_root(app)?;
    backup_id_at(&root, profile_path, backup_path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::sync::atomic::{AtomicU64, Ordering};

    struct TempRoot(PathBuf);

    impl TempRoot {
        fn new(tag: &str) -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            // 仓库 target 下的隔离夹具，避免测试进程拿不到系统 TEMP 时假失败。
            let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("target")
                .join("test-fixtures")
                .join(format!("phx-backup-{}-{}-{}", tag, std::process::id(), n));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn profile(&self) -> PathBuf {
            let dir = self.0.join("profiles");
            fs::create_dir_all(&dir).unwrap();
            dir.join("tester.json")
        }

        fn backups(&self, profile: &Path) -> PathBuf {
            backup_dir_at(&self.0, profile).unwrap()
        }
    }

    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn restore_at_retention_cap_keeps_selected_until_written_and_consumes_it() {
        let tmp = TempRoot::new("cap-restore");
        let profile = tmp.profile();
        fs::write(&profile, b"current-10").unwrap();
        let dir = tmp.backups(&profile);
        fs::create_dir_all(&dir).unwrap();
        let ids: Vec<String> = (0..10)
            .map(|i| format!("2026-01-01T00-00-{:02}-000Z", i))
            .collect();
        for (i, id) in ids.iter().enumerate() {
            fs::write(dir.join(format!("{id}.json")), format!("b{i}")).unwrap();
        }

        let selected = &ids[0];
        backup_restore_at(&tmp.0, &profile, selected).unwrap();

        assert_eq!(fs::read_to_string(&profile).unwrap(), "b0");
        assert!(!dir.join(format!("{selected}.json")).exists(), "选中的备份应在成功后消耗");
        let rows = backup_list_at(&tmp.0, &profile).unwrap();
        assert_eq!(rows.len(), 9, "保留上限内消耗一份，不丢新写前备份也不留超限");
        assert!(rows.iter().all(|r| r.id != *selected));
        let newest = fs::read_to_string(dir.join(format!("{}.json", rows[0].id))).unwrap();
        assert_eq!(newest, "current-10", "回档前当前内容必须另存下来");
    }

    #[test]
    fn failed_restore_write_keeps_selected_backup_and_current_profile() {
        let tmp = TempRoot::new("failed-restore");
        let profile = tmp.profile();
        fs::write(&profile, b"keep-current").unwrap();
        let dir = tmp.backups(&profile);
        fs::create_dir_all(&dir).unwrap();
        let selected = "2026-01-01T00-00-00-000Z";
        fs::write(dir.join(format!("{selected}.json")), b"wanted").unwrap();

        let err = restore_with(&tmp.0, &profile, selected, |_, bytes| {
            assert_eq!(bytes, b"wanted");
            Err("injected write failure".to_string())
        })
        .unwrap_err();
        assert!(err.contains("injected"));
        assert_eq!(fs::read_to_string(&profile).unwrap(), "keep-current");
        assert_eq!(
            fs::read_to_string(dir.join(format!("{selected}.json"))).unwrap(),
            "wanted",
            "覆盖当前档失败时绝不能先消耗选中的备份"
        );
        let rows = backup_list_at(&tmp.0, &profile).unwrap();
        assert_eq!(rows.len(), 2);
        let pre = rows.iter().find(|r| r.id != selected).unwrap();
        assert_eq!(
            fs::read_to_string(dir.join(format!("{}.json", pre.id))).unwrap(),
            "keep-current"
        );
    }

    #[test]
    fn rapid_writes_get_unique_orderly_backups_and_survive_trim() {
        let tmp = TempRoot::new("rapid");
        let profile = tmp.profile();
        let dir = tmp.backups(&profile);
        let mut paths = HashSet::new();
        for i in 0..15 {
            fs::write(&profile, format!("v{i}")).unwrap();
            let path = backup_before_write_at(&tmp.0, &profile, None)
                .unwrap()
                .unwrap();
            assert!(paths.insert(path.clone()), "备份路径不得重名：{}", path.display());
        }
        let rows = backup_list_at(&tmp.0, &profile).unwrap();
        assert_eq!(rows.len(), MAX_BACKUPS);
        assert!(rows.windows(2).all(|w| w[0].time_ms > w[1].time_ms));
        for (k, row) in rows.iter().enumerate() {
            let stored = fs::read_to_string(dir.join(format!("{}.json", row.id))).unwrap();
            assert_eq!(stored, format!("v{}", 14 - k));
        }
    }

    #[test]
    fn trim_ignores_foreign_and_malformed_files() {
        let tmp = TempRoot::new("foreign");
        let profile = tmp.profile();
        fs::write(&profile, b"data").unwrap();
        backup_before_write_at(&tmp.0, &profile, None).unwrap().unwrap();
        let dir = tmp.backups(&profile);
        let foreign = ["notes.txt", "profile.json", "2026-99-99T99-99-99-999Z.json", "keep"];
        for name in foreign {
            fs::write(dir.join(name), b"do-not-delete").unwrap();
        }
        for _ in 0..12 {
            backup_before_write_at(&tmp.0, &profile, None).unwrap().unwrap();
        }
        assert_eq!(backup_list_at(&tmp.0, &profile).unwrap().len(), MAX_BACKUPS);
        for name in foreign {
            assert_eq!(fs::read(dir.join(name)).unwrap(), b"do-not-delete");
        }
    }

    #[test]
    fn invalid_ids_and_unreadable_source_never_silently_succeed() {
        let tmp = TempRoot::new("validation");
        let profile = tmp.profile();
        fs::write(&profile, b"data").unwrap();
        let saved = backup_before_write_at(&tmp.0, &profile, None)
            .unwrap()
            .unwrap();
        for bad in ["", "../profile", "..", "2026-99-99T99-99-99-999Z", "zzzzzzzzzzzzzzzzzzzzzzzz"]
        {
            assert!(backup_restore_at(&tmp.0, &profile, bad).is_err(), "restore 接受非法 id: {bad}");
            assert!(backup_delete_at(&tmp.0, &profile, bad).is_err(), "delete 接受非法 id: {bad}");
        }
        assert!(saved.exists(), "非法请求不能删除任何备份");
        assert_eq!(fs::read(&profile).unwrap(), b"data");

        // 读取错误不是 NotFound，写前备份必须报错阻断，绝不能当成「没有旧档」跳过。
        let unreadable = tmp.0.join("source-is-directory");
        fs::create_dir_all(&unreadable).unwrap();
        assert!(backup_before_write_at(&tmp.0, &unreadable, None).is_err());

        let missing = tmp.0.join("missing.json");
        assert!(backup_before_write_at(&tmp.0, &missing, None).unwrap().is_none());
        assert_eq!(backup_list_at(&tmp.0, &tmp.0.join("other.json")).unwrap().len(), 0);
    }

    #[test]
    fn restore_rebuilds_missing_target_from_valid_backup() {
        let tmp = TempRoot::new("rebuild");
        let profile = tmp.profile();
        fs::write(&profile, b"saved-state").unwrap();
        let saved = backup_before_write_at(&tmp.0, &profile, None)
            .unwrap()
            .unwrap();
        let id = saved.file_stem().unwrap().to_str().unwrap().to_string();
        fs::remove_file(&profile).unwrap();
        backup_restore_at(&tmp.0, &profile, &id).unwrap();
        assert_eq!(fs::read(&profile).unwrap(), b"saved-state");
        assert!(!saved.exists());
    }
}
