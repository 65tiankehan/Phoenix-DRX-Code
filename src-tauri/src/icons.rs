//! 物品图标（来源 `https://assets.tarkov.dev/<tpl>-icon.webp`）。
//!
//! 为什么不用游戏文件：EFT 的 `StreamingAssets/.../assets` 里每个物品只有 LOD 网格与
//! 漫反射/gloss 贴图，**没有 2D 库存图标**（2026-11-25 用 UnityPy 拆过
//! `content/items/barter/item_barter_building_silicontube.bundle` 证实）；
//! `SPT_Data/images` 只有成就/手册/任务等分类图。图标只存在于社区 CDN。
//!
//! 三条硬约束：
//!   1. **永不阻塞界面** —— 先渲染首字色块，图标到货再替换（前端负责）；
//!   2. **离线可用** —— 命中缓存直接返回，不在网上等；
//!   3. **不爆盘** —— 缓存按「最多 5000 张 / 20 MB」封顶，超了按最久未改时间淘汰。
//!
//! 真档实测（2026-12-05 复核）：`6af696c66f81eb33086665b1` 里出现 180 个 tpl，
//! 164 个有图（91%）。剩下 16 个是 CDN 真的没有的：仓库/口袋/整理台/武器架这类容器 9 个、
//! 4.1 新护板与头盔内衬 6 个、外观条目 1 个；这些一律回落到首字色块。
//! 另外记「确认没图」的负缓存（`<tpl>.miss`，30 天后失效重试），免得每次开界面都去问一遍。

use serde::Serialize;
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;
use tauri::{AppHandle, Manager};

use crate::traders::base64_encode;

/// 单张图标上限（防止 CDN 返回异常大文件）
const MAX_ICON_BYTES: usize = 512 * 1024;
/// 缓存封顶：张数 / 总字节
const MAX_FILES: usize = 5000;
const MAX_TOTAL_BYTES: u64 = 20 * 1024 * 1024;
const FETCH_TIMEOUT_SECS: u64 = 8;
/// 「确认没有图」的记号有效期：CDN 之后补了图也能自动重试，不用手动清缓存
const MISS_TTL_SECS: u64 = 30 * 24 * 3600;
/// 同一种图的两个命名（2026-12-05 实测：少数物品只有 grid 图、没有 icon 图）
const VARIANTS: [&str; 2] = ["-icon.webp", "-grid-image.webp"];

/// tpl 只允许 24 位十六进制，避免拼路径时被注入
fn is_valid_tpl(tpl: &str) -> bool {
    tpl.len() == 24 && tpl.bytes().all(|b| b.is_ascii_hexdigit())
}

/// 「这张确实没图」的记号文件：省掉每次开界面都去 CDN 问一遍
fn miss_path(dir: &std::path::Path, tpl: &str) -> PathBuf {
    dir.join(format!("{}.miss", tpl))
}

/// 记号还在有效期内吗（没有记号 / 过旧 / 读不到都算「该重试」）
fn miss_fresh(dir: &std::path::Path, tpl: &str) -> bool {
    let Ok(meta) = fs::metadata(miss_path(dir, tpl)) else {
        return false;
    };
    let Ok(modi) = meta.modified() else {
        return false;
    };
    modi.elapsed()
        .map(|age| age.as_secs() < MISS_TTL_SECS)
        .unwrap_or(false)
}

fn cache_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("icons");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

fn data_url(bytes: &[u8]) -> String {
    format!("data:image/webp;base64,{}", base64_encode(bytes))
}

/// 读缓存：只返回本地已有的，不联网
#[tauri::command]
pub async fn icons_cached(
    app: AppHandle,
    tpls: Vec<String>,
) -> Result<HashMap<String, String>, String> {
    let dir = cache_dir(&app)?;
    let mut out = HashMap::new();
    for tpl in tpls {
        if !is_valid_tpl(&tpl) {
            continue;
        }
        let path = dir.join(format!("{}.webp", tpl));
        if let Ok(bytes) = fs::read(&path) {
            if !bytes.is_empty() && bytes.len() <= MAX_ICON_BYTES {
                out.insert(tpl, data_url(&bytes));
            }
        }
    }
    Ok(out)
}

/// 补图：本地没有的就按需下载，返回这批 tpl 里能拿到的图标
#[tauri::command]
pub async fn icons_ensure(
    app: AppHandle,
    tpls: Vec<String>,
) -> Result<HashMap<String, String>, String> {
    let dir = cache_dir(&app)?;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(FETCH_TIMEOUT_SECS))
        .build()
        .map_err(|e| e.to_string())?;

    let mut out = HashMap::new();
    let mut fetched = 0usize;

    for tpl in tpls {
        if !is_valid_tpl(&tpl) {
            continue;
        }
        let path = dir.join(format!("{}.webp", tpl));

        // 1) 缓存命中
        if let Ok(bytes) = fs::read(&path) {
            if !bytes.is_empty() && bytes.len() <= MAX_ICON_BYTES {
                out.insert(tpl.clone(), data_url(&bytes));
                continue;
            }
        }

        // 2) 已知没图：记号还新鲜就不再去 CDN 问
        if miss_fresh(&dir, &tpl) {
            continue;
        }

        // 3) 下载：先 icon 图，再 grid 图；两个都 404 才记「确实没图」
        //    （404 属正常：容器类、4.1 新物品、只有网格图的条目）
        let mut got: Option<Vec<u8>> = None;
        let mut saw_404 = false;
        for suffix in VARIANTS {
            let url = format!("https://assets.tarkov.dev/{}{}", tpl, suffix);
            let Ok(resp) = client.get(&url).send().await else {
                continue;
            };
            if resp.status() == reqwest::StatusCode::NOT_FOUND {
                saw_404 = true;
                continue;
            }
            if !resp.status().is_success() {
                continue;
            }
            let Ok(bytes) = resp.bytes().await else {
                continue;
            };
            if bytes.is_empty() || bytes.len() > MAX_ICON_BYTES {
                continue;
            }
            got = Some(bytes.to_vec());
            break;
        }
        let Some(bytes) = got else {
            if saw_404 {
                let _ = fs::write(miss_path(&dir, &tpl), b"404");
            }
            continue;
        };
        if fs::write(&path, &bytes).is_ok() {
            out.insert(tpl.clone(), data_url(&bytes));
            fetched += 1;
        }
    }

    if fetched > 0 {
        let _ = prune(&dir);
    }
    Ok(out)
}

/// 缓存封顶：先按张数，再按总字节，超过就按修改时间从旧到新删
fn prune(dir: &PathBuf) -> std::io::Result<()> {
    let mut entries: Vec<(PathBuf, u64, std::time::SystemTime)> = Vec::new();
    let mut total: u64 = 0;
    for entry in fs::read_dir(dir)?.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("webp") {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        let size = meta.len();
        let time = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
        total += size;
        entries.push((path, size, time));
    }
    if entries.len() <= MAX_FILES && total <= MAX_TOTAL_BYTES {
        return Ok(());
    }
    entries.sort_by_key(|(_, _, t)| *t);
    let mut count = entries.len();
    for (path, size, _) in entries {
        if count <= MAX_FILES && total <= MAX_TOTAL_BYTES {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            count -= 1;
            total = total.saturating_sub(size);
        }
    }
    Ok(())
}

/// 缓存统计（设置页显示用）
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IconCacheStat {
    pub files: usize,
    pub bytes: u64,
}

#[tauri::command]
pub async fn icons_stat(app: AppHandle) -> Result<IconCacheStat, String> {
    let dir = cache_dir(&app)?;
    let mut files = 0usize;
    let mut bytes = 0u64;
    for entry in fs::read_dir(&dir).map_err(|e| e.to_string())?.flatten() {
        if entry.path().extension().and_then(|e| e.to_str()) != Some("webp") {
            continue;
        }
        if let Ok(meta) = entry.metadata() {
            files += 1;
            bytes += meta.len();
        }
    }
    Ok(IconCacheStat { files, bytes })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tpl_guard_rejects_traversal() {
        assert!(!is_valid_tpl("../etc/passwd"));
        assert!(!is_valid_tpl("5c0a840b86f7742ffa4f248"));
        assert!(is_valid_tpl("5c0a840b86f7742ffa4f2482"));
    }

    /// 记号文件按 tpl 落在缓存目录，且在有效期内被认作「别再问」
    #[test]
    fn miss_marker_is_fresh_right_after_write() {
        let dir = std::env::temp_dir().join(format!("phx-icons-miss-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let tpl = "557ffd194bdc2d28148b457f";
        assert!(!miss_fresh(&dir, tpl), "还没记号时应该去问 CDN");
        fs::write(miss_path(&dir, tpl), b"404").unwrap();
        assert!(miss_fresh(&dir, tpl), "刚写下的记号应该被判为新鲜");
        assert!(miss_path(&dir, tpl).ends_with(format!("{}.miss", tpl)));
        let _ = fs::remove_dir_all(&dir);
    }
}
