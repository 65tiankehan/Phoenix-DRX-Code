//! 存档服务 —— 当前服务器存档的枚举、首页数据、选择持久化与写回。
//! 存档目录：<服务器根>/SPT/user/profiles（与 ServerService 校验基准一致）。
//! 关键字段以真实服务器 profile 结构为准：characters.pmc.Info.{Nickname,Side,Level,GameVersion}、
//! characters.pmc.Inventory.items[]（货币按 _tpl 过滤求和，id 取自 SPT DefaultValues.cs）。
//! 选择状态持久化在 <appData>/state.json：{ current: Record<serverId, profileId> }。

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, Manager};

use crate::backup::backup_before_write;
use crate::server::current_server;

/// state.json 的读-改-写串行化，避免两个窗口同时切档时后写者覆盖前者的服务器映射。
static STATE_LOCK: Mutex<()> = Mutex::new(());

/// 货币物品模板 id（SPT DefaultValues.cs 权威值）
const MONEY_RUB: &str = "5449016a4bdc2d6f028b456f";
const MONEY_USD: &str = "5696686a4bdc2da3298b456a";
const MONEY_EUR: &str = "569668774bdc2da2298b4568";

/// 单个存档元信息：id = 文件名去 .json
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileMeta {
    pub id: String,
    pub nickname: String,
    pub side: String,
    pub level: i64,
}

/// 首页概览卡数据：meta + 游戏版本 + 三币种金额（千分位预格式化）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileHero {
    pub id: String,
    pub nickname: String,
    pub side: String,
    pub level: i64,
    pub game_version: String,
    pub rub: String,
    pub usd: String,
    pub eur: String,
}

/// 保存结果：本次写入落下的备份文件路径（源缺失时为 None）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveResult {
    pub backup_path: Option<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct ProfileState {
    #[serde(default)]
    current: HashMap<String, String>,
}

/// 存档 id 仅允许安全文件名字符，防路径穿越
pub(crate) fn is_safe_id(id: &str) -> bool {
    !id.is_empty()
        && id != "."
        && id != ".."
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || b == b'-')
}

pub(crate) fn profiles_dir(app: &AppHandle) -> Option<String> {
    let root = crate::server::spt_dir(&current_server(app)?.path);
    Some(
        root.join("user")
            .join("profiles")
            .to_string_lossy()
            .to_string(),
    )
}

fn state_path(app: &AppHandle) -> Result<std::path::PathBuf, String> {
    Ok(app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("state.json"))
}

fn load_state(app: &AppHandle) -> ProfileState {
    read_state(app).unwrap_or_default()
}

fn read_state(app: &AppHandle) -> Result<ProfileState, String> {
    let path = state_path(app)?;
    match fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text).map_err(|e| format!("当前存档记录损坏：{e}")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(ProfileState::default()),
        Err(e) => Err(format!("读取当前存档记录失败：{e}")),
    }
}

fn save_state(app: &AppHandle, state: &ProfileState) -> Result<(), String> {
    let path = state_path(app)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(state).map_err(|e| e.to_string())?;
    crate::atomic::write_atomic(path, json).map_err(|e| e.to_string())
}

fn state_guard() -> std::sync::MutexGuard<'static, ()> {
    STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// 服务器维度隔离状态：以 config.json 的 currentServerId 为键。无活动服务器时不得写入空键。
fn server_key(app: &AppHandle) -> Option<String> {
    current_server(app)
        .map(|s| s.id)
        .filter(|id| !id.trim().is_empty())
}

fn read_raw_profile(path: &Path) -> Option<Value> {
    serde_json::from_str(&fs::read_to_string(path).ok()?).ok()
}

/// 存档元信息；解析失败回退以 id 作名字
fn meta_of(id: &str, raw: Option<&Value>) -> ProfileMeta {
    let info = raw
        .and_then(|r| r.get("characters"))
        .and_then(|c| c.get("pmc"))
        .and_then(|p| p.get("Info"));
    ProfileMeta {
        id: id.to_string(),
        nickname: info
            .and_then(|i| i.get("Nickname"))
            .and_then(|v| v.as_str())
            .unwrap_or(id)
            .to_string(),
        side: info
            .and_then(|i| i.get("Side"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        level: info
            .and_then(|i| i.get("Level"))
            .and_then(|v| v.as_i64())
            .unwrap_or(0),
    }
}

/// 货币堆叠求和：items 中 _tpl 匹配项的 upd.StackObjectsCount 之和（缺失按 0）
fn sum_money(items: &[Value], tpl: &str) -> i64 {
    items
        .iter()
        .filter(|i| i.get("_tpl").and_then(|v| v.as_str()) == Some(tpl))
        .map(|i| {
            i.get("upd")
                .and_then(|u| u.get("StackObjectsCount"))
                .and_then(|v| v.as_i64())
                .unwrap_or(0)
        })
        .sum()
}

/// 千分位格式化（等价 JS toLocaleString('en-US')）
fn thousands(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    if n < 0 {
        format!("-{}", out)
    } else {
        out
    }
}

/// 列举当前服务器 profiles 目录下的存档（解析失败的文件回退 id 作名，仍可入选）
pub fn list_profiles(app: &AppHandle) -> Vec<ProfileMeta> {
    let Some(dir) = profiles_dir(app) else {
        return Vec::new();
    };
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut ids: Vec<String> = entries
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_file())
        .filter_map(|e| e.file_name().to_str().map(|s| s.to_string()))
        // ".json" 为 5 字节 ASCII，去尾安全
        .filter(|f| f.to_lowercase().ends_with(".json") && is_safe_id(&f[..f.len() - 5]))
        .map(|f| f[..f.len() - 5].to_string())
        .collect();
    ids.sort();
    ids.iter()
        .map(|id| {
            let raw = read_raw_profile(&Path::new(&dir).join(format!("{}.json", id)));
            meta_of(id, raw.as_ref())
        })
        .collect()
}

/// 首页概览卡数据。档案缺失或不可读时返回 None
pub fn load_hero(app: &AppHandle, id: &str) -> Option<ProfileHero> {
    if !is_safe_id(id) {
        return None;
    }
    let dir = profiles_dir(app)?;
    let raw = read_raw_profile(&Path::new(&dir).join(format!("{}.json", id)))?;
    let items: Vec<Value> = raw
        .get("characters")
        .and_then(|c| c.get("pmc"))
        .and_then(|p| p.get("Inventory"))
        .and_then(|i| i.get("items"))
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let meta = meta_of(id, Some(&raw));
    // 版本：`spt.version` 是 SPT 版本；`Info.GameVersion` 在 4.1 起是版本标识，仅回退
    let game_version = raw
        .pointer("/spt/version")
        .and_then(|v| v.as_str())
        .or_else(|| {
            raw.get("characters")
                .and_then(|c| c.get("pmc"))
                .and_then(|p| p.get("Info"))
                .and_then(|i| i.get("GameVersion"))
                .and_then(|v| v.as_str())
        })
        .unwrap_or("")
        .to_string();
    Some(ProfileHero {
        id: meta.id,
        nickname: meta.nickname,
        side: meta.side,
        level: meta.level,
        game_version,
        rub: thousands(sum_money(&items, MONEY_RUB)),
        usd: thousands(sum_money(&items, MONEY_USD)),
        eur: thousands(sum_money(&items, MONEY_EUR)),
    })
}

/// 当前服务器选中的存档 id；未选择时为 None
pub fn get_current_profile_id(app: &AppHandle) -> Option<String> {
    let _guard = state_guard();
    let key = server_key(app)?;
    let id = load_state(app).current.get(&key).cloned()?;
    is_safe_id(&id).then_some(id)
}

/// 按 id 去重、同 id 保留**最后一条**。
///
/// 为什么需要：前端列表拿实体 id 当 Svelte `{#each}` 的 key，重复 key 会让整页渲染
/// 直接失败（2026-12-03 真实档 `6b02910d…` 的任务列表撞过一次 `each_key_duplicate`，
/// 页面永远停在空态）。存档被 mod 追加或人工编辑过就可能留下重复条目，所以读侧统一收敛。
pub(crate) fn keep_last_by_id<T>(items: Vec<T>, key: impl Fn(&T) -> String) -> Vec<T> {
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut keep = vec![true; items.len()];
    for i in (0..items.len()).rev() {
        if !seen.insert(key(&items[i])) {
            keep[i] = false;
        }
    }
    items
        .into_iter()
        .zip(keep)
        .filter(|(_, k)| *k)
        .map(|(v, _)| v)
        .collect()
}

/// 设置当前服务器的选中存档。只接受当前服务器的真实、安全 id；损坏的状态文件不静默覆盖。
pub fn set_current_profile(app: &AppHandle, id: &str) -> Result<(), String> {
    if !is_safe_id(id) {
        return Err(format!("Invalid profile id: {id}"));
    }
    let _guard = state_guard();
    let key = server_key(app).ok_or_else(|| "未选择 SPT 服务器".to_string())?;
    let dir = profiles_dir(app).ok_or_else(|| "未选择 SPT 服务器".to_string())?;
    let profile = Path::new(&dir).join(format!("{id}.json"));
    if !profile.is_file() {
        return Err(format!("存档不存在：{id}"));
    }
    let mut state = read_state(app)?;
    state.current.insert(key, id.to_string());
    save_state(app, &state)?;
    Ok(())
}

/// 保存写回：先强制备份（领域铁律：备份先行），再原字节写回。返回备份文件路径
pub fn save_profile(app: &AppHandle, id: &str) -> Result<SaveResult, String> {
    if !is_safe_id(id) {
        return Err(format!("Invalid profile id: {}", id));
    }
    let dir = profiles_dir(app).ok_or_else(|| "未选择 SPT 服务器".to_string())?;
    let path = Path::new(&dir).join(format!("{}.json", id));
    let bytes = fs::read(&path).map_err(|e| e.to_string())?;
    let backup_path = backup_before_write(app, &path)?;
    crate::atomic::write_atomic(&path, bytes).map_err(|e| e.to_string())?;
    Ok(SaveResult {
        backup_path: backup_path.map(|p| p.to_string_lossy().to_string()),
    })
}

#[cfg(test)]
mod tests {
    use super::is_safe_id;

    #[test]
    fn profile_ids_reject_dot_segments_and_path_characters() {
        for ok in ["abc", "6af696c66f81eb33086665b1", "A.b_c-1"] {
            assert!(is_safe_id(ok), "合法 id 被误拒：{ok}");
        }
        for bad in ["", ".", "..", "../x", "a/b", r"a\b", "a:b", "a b", "档"] {
            assert!(!is_safe_id(bad), "危险 id 被放行：{bad:?}");
        }
    }
}
