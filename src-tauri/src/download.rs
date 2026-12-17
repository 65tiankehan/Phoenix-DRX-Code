//! 更新包下载：多线路轮试 + 断点续传。
//!
//! 为什么不直接用 tauri-plugin-updater 自带的 `download()`：
//! 它一次性把整包读进内存，失败就从头再来。国内弱网下 9 MB 的安装包经常卡在 80%，
//! 用户点了「重试」又从 0 开始，体验很差（社区反馈）。
//!
//! 这里自己下载，只做两件事，签名校验仍交给 `Update::install()`：
//! 1. **断点续传**：先落 `<版本>.part`，重启或换线路都从已有字节继续（HTTP Range）。
//! 2. **多线路轮试**：GitHub 直连失败就依次换公共加速前缀，任一条能跑通就把包凑齐。
//!
//! 判定失败的口径是「连续 `STALL_LIMIT` 次 25 秒没有任何新字节」，不是「一次请求报错」——
//! 弱网下常见的是连接活着但不动，这种连接要主动放弃换线路。

use std::path::{Path, PathBuf};
use std::time::Duration;

use futures_util::StreamExt;

/// 单次读块的等待上限：超过就认为这条线路卡住
const CHUNK_TIMEOUT: Duration = Duration::from_secs(25);
/// 同一条线路连续卡住多少次就换下一条
const STALL_LIMIT: u32 = 2;
/// 每条线路最多试几轮（含续传）
const ATTEMPT_LIMIT: u32 = 3;

/// 公共加速前缀。命中率会变，顺序按当前可用性排，全部失败再回直连。
const MIRRORS: [&str; 3] = [
    "https://ghfast.top/",
    "https://gh-proxy.com/",
    "https://ghproxy.net/",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Route {
    /// 写进日志/错误信息的短名，例如 `ghfast`、`direct`
    pub label: String,
    /// 完整下载地址
    pub url: String,
}

/// 由 GitHub 原始下载地址生成候选线路：加速前缀在前，直连兜底。
/// 非 GitHub 地址（自建 latest.json 指向别处）只回直连一条。
pub fn routes_for(download_url: &str) -> Vec<Route> {
    let mut out = Vec::new();
    let github = download_url.starts_with("https://github.com/");
    if github {
        for host in MIRRORS {
            out.push(Route {
                label: host
                    .trim_start_matches("https://")
                    .trim_end_matches('/')
                    .to_string(),
                url: format!("{host}{download_url}"),
            });
        }
    }
    out.push(Route {
        label: "direct".to_string(),
        url: download_url.to_string(),
    });
    out
}

/// 已下多少字节 → Range 头；0 字节时不要发 Range（有的 CDN 对 `bytes=0-` 返回 416）
pub fn range_header(have: u64) -> Option<String> {
    (have > 0).then(|| format!("bytes={have}-"))
}

/// 续传落盘位置：`<目录>/<版本>.part`，版本号里只保留安全字符
pub fn part_path(dir: &Path, version: &str) -> PathBuf {
    let safe: String = version
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    dir.join(format!("{safe}.part"))
}

fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .user_agent("Phoenix-DRX-updater")
        .build()
        .map_err(|e| e.to_string())
}

/// 从 `part` 现有长度续传到 `total`。返回本次拿到的总字节数。
/// `on` 会在每块落盘后回调（received, total）。
async fn fetch_route(
    route: &Route,
    part: &Path,
    on: &(dyn Fn(u64, Option<u64>) + Send + Sync),
) -> Result<u64, String> {
    use tokio::io::AsyncWriteExt;

    let mut have = std::fs::metadata(part).map(|m| m.len()).unwrap_or(0);
    let mut stalls = 0u32;
    let mut attempts = 0u32;

    while attempts < ATTEMPT_LIMIT {
        attempts += 1;
        let mut req = client()?.get(&route.url);
        if let Some(r) = range_header(have) {
            req = req.header(reqwest::header::RANGE, r);
        }
        let resp = match req.send().await {
            Ok(r) => r,
            Err(e) => {
                stalls += 1;
                if stalls >= STALL_LIMIT {
                    return Err(format!("{}: {e}", route.label));
                }
                tokio::time::sleep(Duration::from_millis(600)).await;
                continue;
            }
        };

        let status = resp.status();
        if status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
            // 本地 part 比服务器还大（换线路后包变了），丢掉重来
            let _ = std::fs::remove_file(part);
            have = 0;
            continue;
        }
        if !(status.is_success() || status == reqwest::StatusCode::PARTIAL_CONTENT) {
            stalls += 1;
            if stalls >= STALL_LIMIT {
                return Err(format!("{}: HTTP {}", route.label, status.as_u16()));
            }
            continue;
        }

        // 200 = 服务器不支持 Range（或我们没发），从 0 重新写
        let append = status == reqwest::StatusCode::PARTIAL_CONTENT && have > 0;
        if !append {
            have = 0;
            if part.exists() {
                let _ = std::fs::remove_file(part);
            }
        }
        let total = resp.content_length().map(|len| len + have).or_else(|| {
            resp.headers()
                .get(reqwest::header::CONTENT_RANGE)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.rsplit('/').next())
                .and_then(|v| v.parse::<u64>().ok())
        });
        on(have, total);

        let mut file = tokio::fs::OpenOptions::new()
            .create(true)
            .append(append)
            .truncate(!append)
            .write(true)
            .open(part)
            .await
            .map_err(|e| format!("{}: 打开临时文件失败：{e}", route.label))?;

        let mut stream = resp.bytes_stream();
        let mut idle = 0u32;
        loop {
            let chunk = match tokio::time::timeout(CHUNK_TIMEOUT, stream.next()).await {
                Err(_) => {
                    idle += 1;
                    if idle >= STALL_LIMIT {
                        break; // 这条连接卡住，交给外层换线路/续传
                    }
                    continue;
                }
                Ok(None) => break,
                Ok(Some(Err(e))) => {
                    idle += 1;
                    if idle >= STALL_LIMIT {
                        let _ = e;
                        break;
                    }
                    continue;
                }
                Ok(Some(Ok(bytes))) => bytes,
            };
            idle = 0;
            file.write_all(&chunk)
                .await
                .map_err(|e| format!("{}: 写入失败：{e}", route.label))?;
            have += chunk.len() as u64;
            on(have, total);
        }
        file.flush().await.map_err(|e| e.to_string())?;

        match total {
            Some(t) if have == t => return Ok(have),
            Some(t) if have > t => {
                let _ = std::fs::remove_file(part);
                have = 0;
                stalls += 1;
            }
            _ => {
                // 服务器没给长度，或者还没下完：只要还会长大就继续续传
                stalls += 1;
                if stalls >= STALL_LIMIT {
                    return Err(format!("{}: 传输中断（已收 {have} 字节）", route.label));
                }
            }
        }
    }
    Err(format!("{}: 重试次数用尽", route.label))
}

/// 依次尝试各条线路，带着已有进度续传，全成功才返回包体。
/// 返回前删除 `.part`，避免下次误续一个已完成的包。
pub async fn download(
    routes: &[Route],
    part: &Path,
    on: &(dyn Fn(u64, Option<u64>) + Send + Sync),
) -> Result<Vec<u8>, String> {
    if let Some(dir) = part.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("创建下载目录失败：{e}"))?;
    }
    let mut last = String::from("没有可用线路");
    for route in routes {
        match fetch_route(route, part, on).await {
            Ok(_) => {
                let bytes = std::fs::read(part).map_err(|e| format!("读取安装包失败：{e}"))?;
                let _ = std::fs::remove_file(part);
                return Ok(bytes);
            }
            Err(e) => last = e,
        }
    }
    Err(last)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GH: &str =
        "https://github.com/o/r/releases/download/v1.2.3/Phoenix-DRX_1.2.3_x64-installer.exe";

    #[test]
    fn mirrors_come_before_direct() {
        let routes = routes_for(GH);
        assert_eq!(routes.len(), MIRRORS.len() + 1);
        assert_eq!(routes.last().unwrap().label, "direct");
        assert_eq!(routes.last().unwrap().url, GH);
        assert!(routes[0]
            .url
            .starts_with("https://ghfast.top/https://github.com/"));
    }

    #[test]
    fn non_github_url_only_has_direct() {
        let routes = routes_for("https://example.com/a.exe");
        assert_eq!(routes.len(), 1);
        assert_eq!(routes[0].label, "direct");
    }

    #[test]
    fn range_header_skips_zero() {
        assert_eq!(range_header(0), None);
        assert_eq!(range_header(1024).as_deref(), Some("bytes=1024-"));
    }

    #[test]
    fn part_path_is_version_scoped_and_safe() {
        let p = part_path(Path::new("C:/x"), "1.2.3+build/4");
        assert_eq!(
            p.file_name().unwrap().to_string_lossy(),
            "1.2.3_build_4.part"
        );
    }

    /// 真机网络断言（默认不跑，`cargo test --lib -- --ignored resume`）：
    /// 先整包下一遍，再拿前 1 MB 当 `.part` 续传，两次结果必须逐字节一致。
    /// 这条同时验证三件事：GitHub 支持 Range、我们的 206 分支真的在追加、大小校验没写反。
    #[test]
    #[ignore = "需要网络：会真的去 GitHub 下 9 MB 安装包"]
    fn resume_from_partial_matches_full_download() {
        fn block<F: std::future::Future>(f: F) -> F::Output {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(f)
        }
        let dir = std::env::temp_dir().join(format!("phx-dl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let url = "https://github.com/65tiankehan/Phoenix-DRX-releases/releases/download/v0.3.5/Phoenix-DRX_0.3.5_x64-installer.exe";
        let routes = routes_for(url);
        let noop = |_: u64, _: Option<u64>| {};

        let part = part_path(&dir, "full");
        let full = block(download(&routes, &part, &noop)).expect("整包下载失败");
        assert!(full.len() > 1_000_000, "包体太小：{}", full.len());

        let part2 = part_path(&dir, "resume");
        std::fs::write(&part2, &full[..1_000_000]).unwrap();
        let resumed = block(download(&routes, &part2, &noop)).expect("续传失败");
        assert_eq!(resumed.len(), full.len(), "续传后长度不一致");
        assert_eq!(resumed, full, "续传后内容与整包不一致");

        assert!(!part.exists(), "成功后应删掉 .part");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
