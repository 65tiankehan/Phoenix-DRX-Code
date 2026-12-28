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
#[cfg(windows)]
use std::time::Duration;

/// Windows 上目标文件正被游戏或服务端读取时，改名替换会得到
/// `ERROR_ACCESS_DENIED` / `ERROR_SHARING_VIOLATION`。短暂占用（例如
/// 服务端正在读档或杀软正在扫描刚写完的临时文件）给几次退避重试；
/// 仍然失败则交回上层，由调用方保留原档并明确告知用户。
#[cfg(windows)]
const REPLACE_RETRY_DELAYS_MS: [u64; 5] = [25, 50, 100, 180, 300];

fn replace_retry_delays() -> &'static [u64] {
    #[cfg(windows)]
    {
        &REPLACE_RETRY_DELAYS_MS
    }
    #[cfg(not(windows))]
    {
        &[]
    }
}

/// 只重试「被占用 / 拒绝访问」这一类可能自行消失的改名失败。
/// 真正的磁盘错误、路径错误不重试，更不能降级成原地截断写入。
fn replace_may_be_transient(err: &std::io::Error) -> bool {
    #[cfg(windows)]
    {
        // ERROR_ACCESS_DENIED、ERROR_SHARING_VIOLATION、ERROR_LOCK_VIOLATION
        matches!(err.raw_os_error(), Some(5 | 32 | 33))
    }
    #[cfg(not(windows))]
    {
        let _ = err;
        false
    }
}

/// 把改名失败翻译成用户能采取行动的提示。原档丝毫未动、临时文件也已清理；
/// 不能把“没写进去”伪装成保存成功，更不能用截断覆盖去赌文件没被占用。
fn explain_replace_failure(path: &Path, err: std::io::Error) -> std::io::Error {
    if path.is_dir() || !replace_may_be_transient(&err) {
        return err;
    }
    let friendly =
        "文件正被其他程序占用，未能写入。请关闭游戏、SPT 服务端或其他正在使用该文件的程序，再重试。";
    std::io::Error::new(err.kind(), friendly)
}

/// 记录写盘失败发生在哪一步以及系统返回的原始错误码。
/// 只写本机标准错误流，不包含存档内容，也不改动原有错误返回。
fn trace_write_failure(stage: &str, path: &Path, tmp: &Path, err: &std::io::Error) {
    eprintln!(
        "[phx-atomic] stage={stage} target={} tmp={} kind={:?} raw={:?} message={err}",
        path.display(),
        tmp.display(),
        err.kind(),
        err.raw_os_error(),
    );
}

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
        let mut file = fs::File::create(&tmp).map_err(|err| {
            trace_write_failure("create", path, &tmp, &err);
            err
        })?;
        file.write_all(bytes.as_ref()).map_err(|err| {
            trace_write_failure("write", path, &tmp, &err);
            err
        })?;
        file.sync_all().map_err(|err| {
            trace_write_failure("sync", path, &tmp, &err);
            err
        })?;
        drop(file);
        let delays = replace_retry_delays();
        let mut attempt = 0;
        let replace_error = loop {
            match fs::rename(&tmp, path) {
                Ok(()) => break None,
                Err(err) if attempt < delays.len() && replace_may_be_transient(&err) => {
                    trace_write_failure(&format!("rename-retry-{attempt}"), path, &tmp, &err);
                    std::thread::sleep(Duration::from_millis(delays[attempt]));
                    attempt += 1;
                }
                Err(err) => break Some(err),
            }
        };
        if let Some(err) = replace_error {
            trace_write_failure("rename", path, &tmp, &err);
            return Err(explain_replace_failure(path, err));
        }
        Ok(())
    })();

    if result.is_err() {
        if let Err(err) = fs::remove_file(&tmp) {
            trace_write_failure("cleanup", path, &tmp, &err);
        }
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
        let dir = std::env::temp_dir().join(format!("phx-atomic-{}-{}", tag, std::process::id()));
        fs::create_dir_all(&dir)
            .unwrap_or_else(|e| panic!("无法创建测试临时目录 {}：{e}", dir.display()));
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

    #[cfg(windows)]
    #[test]
    fn waits_for_a_short_read_lock_before_replacing() {
        use std::os::windows::fs::OpenOptionsExt;
        use std::sync::mpsc;

        let dir = temp_dir("short-lock");
        let path = dir.join("a.json");
        fs::write(&path, "old").unwrap();
        let (ready_tx, ready_rx) = mpsc::channel();
        let held = path.clone();
        let holder = std::thread::spawn(move || {
            // share_mode(0) 模拟服务端正在读档、拒绝删除的占用；短暂持有后释放。
            let file = fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(&held)
                .unwrap();
            ready_tx.send(()).unwrap();
            std::thread::sleep(Duration::from_millis(160));
            drop(file);
        });
        ready_rx.recv().unwrap();
        write_atomic(&path, b"new").expect("释放占用后应重试成功");
        holder.join().unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
        let leftovers = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp-"))
            .count();
        assert_eq!(leftovers, 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn persistent_lock_keeps_old_file_and_gives_actionable_reason() {
        use std::os::windows::fs::OpenOptionsExt;

        let dir = temp_dir("kept-lock");
        let path = dir.join("a.json");
        fs::write(&path, "old").unwrap();
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        let err = write_atomic(&path, b"must-not-land").unwrap_err();
        let message = err.to_string();
        assert!(message.contains("占用"), "应说明文件被占用：{message}");
        assert!(message.contains("SPT 服务端"), "应告诉用户关闭谁：{message}");
        let leftovers = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp-"))
            .count();
        assert_eq!(leftovers, 0);
        drop(lock);
        assert_eq!(fs::read_to_string(&path).unwrap(), "old");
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
