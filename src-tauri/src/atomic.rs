//! 原子写盘。
//!
//! 存档与配置的写路径统一走这里：先写同目录临时文件，落盘后再一次性改名覆盖。
//! 这样断电、蓝屏、杀软拦一半，都不会留下写了一半的 profile。
//!
//! 为什么不用「先删旧文件再写」：删完就写失败，等于直接丢档。
//! 为什么不跨目录放临时文件：跨盘改名不是原子操作。

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

/// 把 `bytes` 原子地写到 `path`。
///
/// 步骤：同目录写 `<文件名>.tmp-<随机>` → `sync_all` → `rename` 覆盖目标。
/// 任何一步失败都会清掉临时文件，目标文件保持原样。
pub fn write_atomic<P, B>(path: P, bytes: B) -> std::io::Result<()>
where
    P: AsRef<Path>,
    B: AsRef<[u8]>,
{
    let path = path.as_ref();
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "phoenix".to_string());
    let tmp = unique_tmp(dir, &name);

    let result = (|| -> std::io::Result<()> {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(bytes.as_ref())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)?;
        Ok(())
    })();

    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// 仅当目标不存在时排他创建，写入并同步完整字节；不改动既有目标。
///
/// 目标已存在时由 `create_new` 返回 `AlreadyExists`。创建成功后的写入或同步失败
/// 只清理本次调用创建的路径，并返回原始错误。
pub fn write_new<P, B>(path: P, bytes: B) -> std::io::Result<()>
where
    P: AsRef<Path>,
    B: AsRef<[u8]>,
{
    let path = path.as_ref();
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    let result = file.write_all(bytes.as_ref()).and_then(|_| file.sync_all());
    drop(file);
    if result.is_err() {
        let _ = fs::remove_file(path);
    }
    result
}

/// 临时文件名：同目录、带 pid 与计数，避免两个窗口同时写时互相踩。
fn unique_tmp(dir: &Path, name: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    dir.join(format!(
        "{}.tmp-{}-{}",
        name,
        std::process::id(),
        n
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        // 与 native_write 测试一致：放到 crate 的 target 下，避开收紧的系统 TEMP 权限。
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("phx-atomic-{}-{}", tag, std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn replaces_existing_content() {
        let dir = temp_dir("replace");
        let path = dir.join("a.json");
        fs::write(&path, "old").unwrap();
        write_atomic(&path, b"new").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn leaves_no_temp_files_behind() {
        let dir = temp_dir("clean");
        let path = dir.join("b.json");
        write_atomic(&path, b"payload").unwrap();
        let leftovers: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.contains(".tmp-"))
            .collect();
        assert!(leftovers.is_empty(), "临时文件没清掉：{:?}", leftovers);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn keeps_old_file_when_target_is_a_directory() {
        // 目标位置被目录占住时改名必然失败：此时旧内容必须原样还在。
        let dir = temp_dir("blocked");
        let path = dir.join("c.json");
        fs::write(&path, "keep-me").unwrap();
        let blocked = dir.join("blocker");
        fs::create_dir_all(blocked.join("x")).unwrap();
        let err = write_atomic(&blocked, b"nope");
        assert!(err.is_err(), "写目录应当失败");
        assert_eq!(fs::read_to_string(&path).unwrap(), "keep-me");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_new_creates_complete_bytes() {
        let dir = temp_dir("write-new-ok");
        let path = dir.join("new.bin");
        let mut payload = vec![0x00, 0xff, 0x7f, 0x80];
        payload.extend((0..16_384).map(|i| (i % 251) as u8));

        write_new(&path, &payload).unwrap();

        assert_eq!(fs::read(&path).unwrap(), payload);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_new_rejects_existing_file_without_touching_it() {
        let dir = temp_dir("write-new-exists");
        let path = dir.join("existing.bin");
        let original = b"keep existing bytes";
        fs::write(&path, original).unwrap();
        let modified = fs::metadata(&path).unwrap().modified().unwrap();

        let err = write_new(&path, b"replacement").unwrap_err();

        assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&path).unwrap(), original);
        assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), modified);
        let _ = fs::remove_dir_all(&dir);
    }

    /// 守卫：存档与配置的写路径不许再出现裸 `fs::write`。
    ///
    /// 白名单只有三个：`atomic.rs` 自己（测试里要用裸写造前置状态）、
    /// `icons.rs`（图标缓存，丢了会重下，不需要原子性）、
    /// `download.rs`（`.part` 续传状态本来就是半成品，不能原子替换）。
    ///
    /// 扫描只算**生产代码**：`#[cfg(test)]` 之后的夹具裸写不算违规。
    #[test]
    fn save_modules_never_call_raw_fs_write() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut offenders: Vec<String> = Vec::new();
        for entry in fs::read_dir(&src).unwrap().flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("rs") {
                continue;
            }
            let name = path.file_name().unwrap().to_string_lossy().to_string();
            if name == "atomic.rs" || name == "icons.rs" || name == "download.rs" {
                continue;
            }
            let text = fs::read_to_string(&path).unwrap();
            // 只审生产代码：测试模块里的裸写是造夹具，不是存档写路径。
            let prod = text.split("\n#[cfg(test)]").next().unwrap_or("");
            let hits = prod.matches("fs::write(").count();
            if hits > 0 {
                offenders.push(format!("{} × {}", name, hits));
            }
        }
        assert!(
            offenders.is_empty(),
            "这些文件还在裸写盘，改成 crate::atomic::write_atomic：{:?}",
            offenders
        );
    }
}
