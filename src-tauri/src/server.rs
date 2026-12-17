//! 服务器注册表服务 —— SPT 服务器根目录的登记、校验与当前选择。
//! 校验基准（参考 4.1.1 DefaultValues.cs `DefaultServerDirectory`）：服务器目录名 4.1 起为
//! `SPT_Runtime`、4.0 及更早为 `SPT`，故按 candidates 依次探测，要求
//! `<服务器目录>/SPT.Server.exe` 与 `<服务器目录>/user/profiles` 同时存在。
//! 注册表持久化在 <appData>/config.json：{ servers: [{id, path}], currentServerId }。

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use tauri::{AppHandle, Manager};

/// 已登记的服务器条目
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerEntry {
    pub id: String,
    pub path: String,
}

/// 单台服务器的实时状态；check：ok 通过，exe / profiles 为缺失项代号（文案由渲染层按 i18n 映射）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerStatus {
    pub check: String,
    /// profiles 下 *.json 存档数；profiles 缺失或不可读时为 -1
    pub profile_count: i32,
    /// 显示名：根目录末段
    pub name: String,
}

/// 列表行 = 条目 + 实时状态（平铺，对齐旧 IPC 返回形状）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerRow {
    pub id: String,
    pub path: String,
    pub check: String,
    pub profile_count: i32,
    pub name: String,
}

/// 登记结果
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddResult {
    pub id: String,
    pub duplicate: bool,
    pub status: ServerStatus,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Config {
    #[serde(default)]
    servers: Vec<ServerEntry>,
    #[serde(default)]
    current_server_id: Option<String>,
    /// 应用级标志：启动页已看过（首启完整版 → 回访短版）
    #[serde(default)]
    splash_seen: bool,
    /// 应用级标志：引导页已完成（不再自动弹出）
    #[serde(default)]
    onboarded: bool,
}

fn load_config(app: &AppHandle) -> Config {
    let Ok(path) = app.path().app_data_dir() else {
        return Config::default();
    };
    serde_json::from_str(&fs::read_to_string(path.join("config.json")).unwrap_or_default())
        .unwrap_or_default()
}

fn save_config(app: &AppHandle, config: &Config) -> Result<(), String> {
    let path = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("config.json");
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(config).map_err(|e| e.to_string())?;
    crate::atomic::write_atomic(path, json).map_err(|e| e.to_string())
}

/// Windows 路径大小写与分隔符不敏感，统一规范化后作去重与 id 基准
fn normalize_path(p: &str) -> String {
    p.trim().replace('/', "\\").to_lowercase()
}

/// id = 规范化路径的 sha1 前 12 位
fn id_for(p: &str) -> String {
    let mut hasher = Sha1::new();
    hasher.update(normalize_path(p).as_bytes());
    let hex = format!("{:x}", hasher.finalize());
    hex[..12].to_string()
}

/// profiles 下 *.json 存档数（仅统计普通文件，扩展名不区分大小写）；目录不可读为 -1
fn count_profiles(dir: &Path) -> i32 {
    let Ok(entries) = fs::read_dir(dir) else {
        return -1;
    };
    entries
        .filter_map(|e| e.ok())
        .filter(|e| {
            let path = e.path();
            path.is_file()
                && path
                    .extension()
                    .and_then(|x| x.to_str())
                    .map(|x| x.eq_ignore_ascii_case("json"))
                    .unwrap_or(false)
        })
        .count() as i32
}

/// SPT 服务器目录候选名（按代际优先）：4.1 起 = `SPT_Runtime`，4.0 及更早 = `SPT`。
/// 参考 4.1.1 `DefaultValues.cs` 的 `DefaultServerDirectory = "SPT_Runtime"` 与
/// `AppSettings.cs` 的 `foreach (var known in new[] { "SPT_Runtime", "SPT" })`。
const SPT_DIR_CANDIDATES: [&str; 2] = ["SPT_Runtime", "SPT"];

/// 单个候选目录的命中特征：可执行、存档目录、数据库目录
fn layout_hits(dir: &Path) -> (bool, bool, bool) {
    (
        dir.join("SPT.Server.exe").exists(),
        dir.join("user").join("profiles").exists(),
        dir.join("SPT_Data").join("database").exists(),
    )
}

/// 解析真实 SPT 服务器目录（全仓单一来源：profile / character / clothing 等一律走这里）。
/// 候选含 root 自身（用户可能直接选进服务器目录）与 `SPT_Runtime` / `SPT` 两个子目录；
/// 取命中特征最多者，同分保留先命中者（候选顺序即优先级）。全不命中时回落到
/// `root/SPT_Runtime`（用于把缺失项如实报给界面）。
pub(crate) fn spt_dir(root: &str) -> PathBuf {
    let root_path = Path::new(root.trim_end_matches(['\\', '/']));
    let mut candidates: Vec<PathBuf> = Vec::with_capacity(3);
    candidates.push(root_path.to_path_buf());
    for name in SPT_DIR_CANDIDATES {
        candidates.push(root_path.join(name));
    }

    let mut best: Option<(PathBuf, u8)> = None;
    for dir in candidates {
        let (exe, profiles, db) = layout_hits(&dir);
        let score = u8::from(exe) + u8::from(profiles) + u8::from(db);
        if score > 0 && best.as_ref().map_or(true, |(_, s)| score > *s) {
            best = Some((dir, score));
        }
    }

    match best {
        Some((dir, _)) => dir,
        None => root_path.join(SPT_DIR_CANDIDATES[0]),
    }
}

/// 游戏数据语言：决定读 `SPT_Data/database/locales/global/<lang>.json` 的哪一份。
///
/// 优先级：档案 `/info/language` → `user/sptSettings/Game.ini` 的 `Language` → `en`。
/// 4.1.6 的真实档案没有 `/info/language`（`info` 只有 id/scavId/aid/username/wipe/edition），
/// 游戏内语言只落在客户端设置 `Game.ini` 里（本机实测 `"Language": "ch"`）；
/// 取到的文件名不存在时回退 `en`，避免整页名称变空白。
pub(crate) fn data_language(app: &AppHandle, profile: Option<&serde_json::Value>) -> String {
    let ini_txt = current_server(app).and_then(|row| {
        fs::read_to_string(
            spt_dir(&row.path)
                .join("user")
                .join("sptSettings")
                .join("Game.ini"),
        )
        .ok()
    });

    let picked = pick_language(profile, ini_txt.as_deref()).unwrap_or_else(|| "en".to_string());
    if locale_exists(app, &picked) {
        return picked;
    }
    if picked != "en" && locale_exists(app, "en") {
        return "en".to_string();
    }
    picked
}

/// 语言优先级内核（纯函数，便于单测）：档案 `/info/language` → Game.ini 的 `Language`。
pub(crate) fn pick_language(
    profile: Option<&serde_json::Value>,
    ini_txt: Option<&str>,
) -> Option<String> {
    if let Some(lang) = profile
        .and_then(|p| p.pointer("/info/language"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        return Some(lang);
    }
    let ini = ini_txt?;
    let v: serde_json::Value = serde_json::from_str(ini).ok()?;
    v.get("Language")
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// `SPT_Data/database/locales/global/<lang>.json` 是否存在
fn locale_exists(app: &AppHandle, lang: &str) -> bool {
    let Some(db) = crate::character::database_dir(app) else {
        return false;
    };
    Path::new(&db)
        .join("locales")
        .join("global")
        .join(format!("{}.json", lang))
        .exists()
}

/// 数据名查找表（`locales/global/<lang>.json`），语言跟随游戏（`Game.ini`），
/// 取不到时回落 `en.json`。character / clothing / assistant 三处数据名共用这一条口径，
/// 避免各自写死 `en.json` 导致「界面九语但数据名全英文」。
pub(crate) fn locale_names(
    app: &AppHandle,
    profile: Option<&serde_json::Value>,
) -> serde_json::Value {
    let Some(db) = crate::character::database_dir(app) else {
        return serde_json::Value::Null;
    };
    let dir = Path::new(&db).join("locales").join("global");
    let lang = data_language(app, profile);
    let read = |name: &str| fs::read_to_string(dir.join(name)).ok();
    read(&format!("{}.json", lang))
        .or_else(|| read("en.json"))
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(serde_json::Value::Null)
}

/// 校验服务器根目录并采集实时状态
pub fn check_server(root_path: &str) -> ServerStatus {
    let dir = spt_dir(root_path);
    let exe_ok = dir.join("SPT.Server.exe").exists();
    let profiles_dir = dir.join("user").join("profiles");
    let profiles_ok = profiles_dir.exists();

    let profile_count = if profiles_ok {
        count_profiles(&profiles_dir)
    } else {
        -1
    };

    let name = Path::new(root_path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_string();

    ServerStatus {
        check: if exe_ok && profiles_ok {
            "ok"
        } else if exe_ok {
            "profiles"
        } else {
            "exe"
        }
        .to_string(),
        profile_count,
        name,
    }
}

fn row_of(entry: &ServerEntry) -> ServerRow {
    let status = check_server(&entry.path);
    ServerRow {
        id: entry.id.clone(),
        path: entry.path.clone(),
        check: status.check,
        profile_count: status.profile_count,
        name: status.name,
    }
}

pub fn list_servers(app: &AppHandle) -> Vec<ServerRow> {
    load_config(app).servers.iter().map(row_of).collect()
}

/// 登记服务器目录。无效路径不拒绝，只登记状态；重复路径不重复入库
pub fn add_server(app: &AppHandle, root_path: &str) -> Result<AddResult, String> {
    let id = id_for(root_path);
    let status = check_server(root_path);
    let mut config = load_config(app);
    if config.servers.iter().any(|s| s.id == id) {
        return Ok(AddResult {
            id,
            duplicate: true,
            status,
        });
    }

    config.servers.push(ServerEntry {
        id: id.clone(),
        path: root_path.to_string(),
    });
    save_config(app, &config)?;
    Ok(AddResult {
        id,
        duplicate: false,
        status,
    })
}

/// 移除登记（幂等）。移除的是当前选中项时，同时清空当前选择
pub fn remove_server(app: &AppHandle, id: &str) -> Result<(), String> {
    let mut config = load_config(app);
    config.servers.retain(|s| s.id != id);
    if config.current_server_id.as_deref() == Some(id) {
        config.current_server_id = None;
    }
    save_config(app, &config)?;
    Ok(())
}

/// 设为当前服务器。返回是否确有此登记
pub fn use_server(app: &AppHandle, id: &str) -> Result<bool, String> {
    let mut config = load_config(app);
    if !config.servers.iter().any(|s| s.id == id) {
        return Ok(false);
    }
    config.current_server_id = Some(id.to_string());
    save_config(app, &config)?;
    Ok(true)
}

/// 当前选中的服务器（含实时状态）；未选择或登记已失效时为 None
pub fn current_server(app: &AppHandle) -> Option<ServerRow> {
    let config = load_config(app);
    let current_id = config.current_server_id.as_ref()?;
    config
        .servers
        .iter()
        .find(|s| &s.id == current_id)
        .map(row_of)
}

/// 应用级标志快照（启动页/引导页首启编排用；与服务器登记同库 config.json）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppFlags {
    pub splash_seen: bool,
    pub onboarded: bool,
}

pub fn app_flags(app: &AppHandle) -> AppFlags {
    let c = load_config(app);
    AppFlags {
        splash_seen: c.splash_seen,
        onboarded: c.onboarded,
    }
}

/// 标记启动页已看过：下次启动走短版
pub fn mark_splash_seen(app: &AppHandle) -> Result<(), String> {
    let mut c = load_config(app);
    c.splash_seen = true;
    save_config(app, &c)
}

/// 标记引导页已完成：不再自动弹出
pub fn mark_onboarded(app: &AppHandle) -> Result<(), String> {
    let mut c = load_config(app);
    c.onboarded = true;
    save_config(app, &c)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 造一棵临时目录树（内容只需存在）；返回根，由调用方清理
    fn tree(tag: &str, files: &[&str]) -> PathBuf {
        let root = std::env::temp_dir().join(format!("phx-spt-{}-{}", tag, std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for rel in files {
            let p = root.join(rel);
            if let Some(parent) = p.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            crate::atomic::write_atomic(&p, b"{}").unwrap();
        }
        root
    }

    const FULL: [&str; 3] = [
        "SPT.Server.exe",
        "user/profiles/one.json",
        "SPT_Data/database/globals.json",
    ];

    fn with_prefix(prefix: &str) -> Vec<String> {
        FULL.iter().map(|f| format!("{}/{}", prefix, f)).collect()
    }

    fn as_refs(v: &[String]) -> Vec<&str> {
        v.iter().map(|s| s.as_str()).collect()
    }

    #[test]
    fn resolves_runtime_layout() {
        let files = with_prefix("SPT_Runtime");
        let root = tree("runtime", &as_refs(&files));
        let dir = spt_dir(root.to_str().unwrap());
        assert!(dir.ends_with("SPT_Runtime"), "got {:?}", dir);
        let st = check_server(root.to_str().unwrap());
        assert_eq!(st.check, "ok");
        assert_eq!(st.profile_count, 1);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn resolves_legacy_layout() {
        let files = with_prefix("SPT");
        let root = tree("legacy", &as_refs(&files));
        let dir = spt_dir(root.to_str().unwrap());
        assert!(dir.ends_with("SPT"), "got {:?}", dir);
        assert_eq!(check_server(root.to_str().unwrap()).check, "ok");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn accepts_server_dir_itself() {
        let root = tree("direct", &FULL);
        assert_eq!(spt_dir(root.to_str().unwrap()), root);
        assert_eq!(check_server(root.to_str().unwrap()).check, "ok");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn prefers_runtime_when_both_hit() {
        let mut files = with_prefix("SPT_Runtime");
        files.extend(with_prefix("SPT"));
        let refs = as_refs(&files);
        let root = tree("both", &refs);
        let dir = spt_dir(root.to_str().unwrap());
        assert!(dir.ends_with("SPT_Runtime"), "got {:?}", dir);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn reports_missing_exe() {
        let root = tree("noexe", &["SPT_Runtime/user/profiles/one.json"]);
        let st = check_server(root.to_str().unwrap());
        assert_eq!(st.check, "exe");
        assert_eq!(st.profile_count, 1);
        let _ = fs::remove_dir_all(&root);
    }

    /// 本机真实安装自检（默认忽略：CI 无该目录）。临时验证用
    /// `cargo test --lib -- --ignored real_installation`
    #[test]
    #[ignore = "需要本机 SPT 安装 E:\\EFT"]
    fn real_installation_is_recognized() {
        let st = check_server("E:\\EFT");
        assert_eq!(st.check, "ok", "根目录校验失败：{:?}", st);
        assert!(st.profile_count >= 1, "存档数未读到：{}", st.profile_count);
    }

    #[test]
    fn profile_language_wins_over_ini() {
        let raw = serde_json::json!({"info":{"language":"ru"}});
        let ini = r#"{"Language":"ch"}"#;
        assert_eq!(pick_language(Some(&raw), Some(ini)).as_deref(), Some("ru"));
    }

    #[test]
    fn ini_language_used_when_profile_has_none() {
        let raw = serde_json::json!({"info":{"id":"x","edition":"SPT Developer"}});
        let ini = r#"{"Version":1,"Language":"ch"}"#;
        assert_eq!(pick_language(Some(&raw), Some(ini)).as_deref(), Some("ch"));
    }

    #[test]
    fn missing_language_everywhere_returns_none() {
        let raw = serde_json::json!({"info":{}});
        assert_eq!(pick_language(Some(&raw), None), None);
        assert_eq!(pick_language(None, Some("{}")), None);
    }

    #[test]
    fn blank_language_is_ignored() {
        let raw = serde_json::json!({"info":{"language":"  "}});
        assert_eq!(pick_language(Some(&raw), Some(r#"{"Language":""}"#)), None);
    }

    /// 本机真实环境自检（默认忽略）：4.1.6 档案没有 /info/language，
    /// 游戏内语言在 user/sptSettings/Game.ini（本机为 ch），中文包名叫「柯尔特 M4A1 ...」。
    #[test]
    #[ignore = "需要本机 SPT 安装 E:\\EFT"]
    fn real_game_language_resolves_to_chinese() {
        let ini = std::fs::read_to_string(r"E:\EFT\SPT_Runtime\user\sptSettings\Game.ini")
            .expect("读 Game.ini 失败");
        // 存档 id 会随玩家开新档变化，取任意一份真实档即可（本用例只验语言探测口径）
        let dir = std::path::Path::new(r"E:\EFT\SPT_Runtime\user\profiles");
        let path = std::fs::read_dir(dir)
            .expect("读 profiles 目录失败")
            .flatten()
            .map(|e| e.path())
            .find(|p| p.extension().and_then(|x| x.to_str()) == Some("json"))
            .expect("profiles 目录里没有存档");
        let profile = std::fs::read_to_string(&path).expect("读存档失败");
        let raw: serde_json::Value = serde_json::from_str(&profile).unwrap();
        let lang = pick_language(Some(&raw), Some(&ini)).expect("语言没探到");
        assert_eq!(lang, "ch", "Game.ini 语言");

        let ch: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(
                r"E:\EFT\SPT_Runtime\SPT_Data\database\locales\global\ch.json",
            )
            .unwrap(),
        )
        .unwrap();
        let m4 = ch
            .get("5447a9cd4bdc2dbd208b4567 Name")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        assert!(m4.contains("M4A1"), "中文名异常：{}", m4);
        assert!(m4.contains("柯尔特"), "中文名不是中文：{}", m4);
    }
}
