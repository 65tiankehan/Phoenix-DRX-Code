//! 应用设置服务 —— 存档编辑行为偏好，持久化在 <appData>/settings.json。
//! 语义对齐稿图 15-settings：「改动即时生效并自动保存」，字段与默认值
//! 以参考编辑器 AppSettings.cs 为准：
//!   autoAddMissingMasterings / autoAddMissingScavSkills 默认 false，
//!   IssuesAction 默认 AlwaysShow（ask）。
//! 音效 / 减少动态效果是渲染层感官偏好（localStorage，感官层基线裁决），不入本文件。

use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tauri::{AppHandle, Manager};

/// 问题处理三态（对齐参考枚举 IssuesAction；文案由渲染层 i18n 映射）。
/// fix / ignore 两态仅由渲染层校验后透传，Rust 侧无消费点，不设常量。
pub const ISSUE_ASK: &str = "ask";

/// 设置与重置共用同一把锁：读-合并-写与删除不能交错，避免重置后被在途旧保存写回。
static SETTINGS_WRITE_LOCK: Mutex<()> = Mutex::new(());

fn lock_writes() -> MutexGuard<'static, ()> {
    SETTINGS_WRITE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// AI 助手配置（稿图 30）。密钥绝不入此文件——走系统凭据库（ai.rs CRED_KEY）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AiSettings {
    /// 总开关：关闭后命令面板与页面 AI 入口全部隐藏
    pub enabled: bool,
    /// 服务商标识：deepseek / glm / siliconflow / ollama / custom
    pub provider: String,
    /// OpenAI 兼容 base_url（不含 /chat/completions）
    pub base_url: String,
    /// 模型名
    pub model: String,
    /// 各功能页「AI 推荐」入口开关
    pub page_entries: bool,
}

impl Default for AiSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            provider: "deepseek".into(),
            base_url: "https://api.deepseek.com/v1".into(),
            model: "deepseek-chat".into(),
            page_entries: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// 自动补全缺失的武器精通/专精等级
    pub auto_add_masterings: bool,
    /// 自动补全缺失的 Scav 技能等级
    pub auto_add_scav_skills: bool,
    /// 问题处理三态：ask / fix / ignore
    pub issue_handling: String,
    /// 启动时静默检查更新（手动检查不受此开关限制）
    pub check_updates: bool,
    /// 首页动态条是否展示赞助推荐（关闭后槽位回退公告/小贴士）
    pub show_sponsor: bool,
    /// 是否显示真实物品图标（关闭后一律用首字色块，也不联网下载）
    pub item_icons: bool,
    /// 商人头像是否用节日版（`images/trader/halloween/<avatarId>.png`，缺图回落普通头像）
    pub festive_avatars: bool,
    /// AI 助手配置（密钥存系统凭据库，不入本文件）
    pub ai: AiSettings,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            auto_add_masterings: false,
            auto_add_scav_skills: false,
            issue_handling: ISSUE_ASK.to_string(),
            check_updates: true,
            show_sponsor: true,
            item_icons: true,
            festive_avatars: false,
            ai: AiSettings::default(),
        }
    }
}

fn normalize_issue_handling(raw: &str) -> &'static str {
    match raw {
        "fix" | "ignore" | "ask" => match raw {
            "fix" => "fix",
            "ignore" => "ignore",
            _ => ISSUE_ASK,
        },
        _ => ISSUE_ASK,
    }
}

fn validate_settings(settings: &Settings) -> Result<(), String> {
    if !matches!(settings.issue_handling.as_str(), "fix" | "ignore" | "ask") {
        return Err(format!("无效的问题处理方式：{}", settings.issue_handling));
    }
    Ok(())
}

fn load_from_path(path: &Path) -> Settings {
    let mut settings = fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<Settings>(&raw).ok())
        .unwrap_or_default();
    settings.issue_handling = normalize_issue_handling(&settings.issue_handling).to_string();
    settings
}

/// 只覆盖本版本认识的字段；顶层与 ai 内尚未认识的字段原样保留，兼容降级回旧版。
fn merge_known(existing: &Map<String, Value>, known: &Value) -> Result<Value, String> {
    let known_obj = known
        .as_object()
        .ok_or_else(|| "设置序列化结果无效".to_string())?;
    let mut merged = existing.clone();

    if let Some(new_ai) = known_obj.get("ai") {
        let new_ai_obj = new_ai
            .as_object()
            .ok_or_else(|| "AI 设置序列化结果无效".to_string())?;
        match merged.get_mut("ai") {
            Some(Value::Object(old_ai)) => {
                for (key, value) in new_ai_obj {
                    old_ai.insert(key.clone(), value.clone());
                }
            }
            _ => {
                merged.insert("ai".to_string(), new_ai.clone());
            }
        }
    }

    for (key, value) in known_obj {
        if key != "ai" {
            merged.insert(key.clone(), value.clone());
        }
    }
    Ok(Value::Object(merged))
}

/// 返回是否真的写入。文件无法解析时拒绝覆盖，交由用户显式重置，避免静默丢配置。
fn update_file(path: &Path, incoming: &Settings) -> Result<bool, String> {
    validate_settings(incoming)?;
    let existing_raw = match fs::read_to_string(path) {
        Ok(raw) => Some(raw),
        Err(error) if error.kind() == ErrorKind::NotFound => None,
        Err(error) => return Err(format!("读取设置失败：{error}")),
    };
    let incoming_value =
        serde_json::to_value(incoming).map_err(|error| format!("序列化设置失败：{error}"))?;

    let next = if let Some(raw) = existing_raw {
        let existing_settings: Settings = serde_json::from_str(&raw)
            .map_err(|error| format!("设置文件无法解析，已保留原文件：{error}"))?;
        let existing_value: Value = serde_json::from_str(&raw)
            .map_err(|error| format!("设置文件无法解析，已保留原文件：{error}"))?;
        let existing_obj = existing_value
            .as_object()
            .ok_or_else(|| "设置文件结构无效，已保留原文件".to_string())?;
        let existing_known = serde_json::to_value(&existing_settings)
            .map_err(|error| format!("序列化设置失败：{error}"))?;
        let effective_existing = merge_known(existing_obj, &existing_known)?;
        let candidate = merge_known(existing_obj, &incoming_value)?;
        if effective_existing == candidate {
            return Ok(false);
        }
        candidate
    } else {
        incoming_value
    };

    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
    }
    let json = serde_json::to_string_pretty(&next).map_err(|e| e.to_string())?;
    crate::atomic::write_atomic(path.to_path_buf(), json).map_err(|e| e.to_string())?;
    Ok(true)
}

fn save_path(path: &Path, settings: &Settings) -> Result<(), String> {
    validate_settings(settings)?;
    let _guard = lock_writes();
    update_file(path, settings).map(|_changed| ())
}

fn load(app: &AppHandle) -> Settings {
    let Ok(path) = app.path().app_data_dir() else {
        return Settings::default();
    };
    load_from_path(&path.join("settings.json"))
}

/// 读取全部设置
pub fn get(app: &AppHandle) -> Settings {
    load(app)
}

/// 整体保存（改动即时生效并自动保存）
pub fn set(app: &AppHandle, settings: Settings) -> Result<(), String> {
    let path = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("settings.json");
    save_path(&path, &settings)
}

/// 打开数据文件夹（Windows 资源管理器，照托盘 open_profiles_dir 模式）
pub fn open_data_dir(app: &AppHandle) -> Result<(), String> {
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::process::Command::new("explorer")
        .arg(dir)
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// 重置设置：删除 settings.json，下次读取回落默认值
pub fn reset(app: &AppHandle) -> Result<(), String> {
    let path = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("settings.json");
    let _guard = lock_writes();
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.to_string()),
    }
}

/// 重启应用（重置确认后的收尾；never returns）
pub fn restart(app: &AppHandle) {
    app.restart();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new() -> Self {
            let id = format!(
                "phoenix-settings-test-{}-{}",
                std::process::id(),
                TEST_COUNTER.fetch_add(1, Ordering::Relaxed)
            );
            let path = std::env::temp_dir().join(id);
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }

        fn file(&self) -> PathBuf {
            self.path.join("settings.json")
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn identical_settings_are_not_rewritten() {
        let dir = TempDir::new();
        let path = dir.file();
        let mut initial = Settings::default();
        initial.auto_add_masterings = true;

        assert!(update_file(&path, &initial).unwrap());
        let before = fs::read_to_string(&path).unwrap();
        assert!(!update_file(&path, &initial).unwrap());
        assert_eq!(fs::read_to_string(&path).unwrap(), before);

        let mut changed = initial.clone();
        changed.auto_add_scav_skills = true;
        assert!(update_file(&path, &changed).unwrap());
        let saved: Settings =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert!(saved.auto_add_masterings);
        assert!(saved.auto_add_scav_skills);
    }

    #[test]
    fn partial_file_with_default_semantics_is_not_rewritten() {
        let dir = TempDir::new();
        let path = dir.file();
        let raw = r#"{"futureTopLevel":{"keep":true}}"#;
        fs::write(&path, raw).unwrap();

        assert!(!update_file(&path, &Settings::default()).unwrap());
        assert_eq!(fs::read_to_string(&path).unwrap(), raw);
    }

    #[test]
    fn preserves_unknown_fields_while_updating_known() {
        let dir = TempDir::new();
        let path = dir.file();
        let raw = r#"{
          "autoAddMasterings": false,
          "issueHandling": "ask",
          "futureTopLevel": {"keep": true},
          "ai": {
            "enabled": false,
            "futureAiField": [1, 2],
            "provider": "deepseek"
          }
        }"#;
        fs::write(&path, raw).unwrap();

        let mut incoming = Settings::default();
        incoming.check_updates = false;
        incoming.ai.enabled = true;
        incoming.ai.provider = "glm".into();
        incoming.ai.model = "glm-4".into();
        assert!(update_file(&path, &incoming).unwrap());

        let saved: Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved["futureTopLevel"], serde_json::json!({"keep": true}));
        assert_eq!(saved["ai"]["futureAiField"], serde_json::json!([1, 2]));
        assert_eq!(saved["checkUpdates"], serde_json::json!(false));
        assert_eq!(saved["ai"]["enabled"], serde_json::json!(true));
        assert_eq!(saved["ai"]["provider"], serde_json::json!("glm"));
        assert_eq!(saved["ai"]["model"], serde_json::json!("glm-4"));
        assert_eq!(saved["ai"]["baseUrl"], serde_json::json!("https://api.deepseek.com/v1"));
    }

    #[test]
    fn invalid_file_is_never_overwritten() {
        let dir = TempDir::new();
        let path = dir.file();
        for raw in ["{broken", "[]"] {
            fs::write(&path, raw).unwrap();
            assert!(update_file(&path, &Settings::default()).is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), raw);
        }
    }

    #[test]
    fn invalid_issue_handling_is_rejected_before_write() {
        let dir = TempDir::new();
        let path = dir.file();
        let mut incoming = Settings::default();
        incoming.issue_handling = "overwrite-everything".into();

        assert!(save_path(&path, &incoming).is_err());
        assert!(!path.exists());
    }

    #[test]
    fn unknown_issue_mode_falls_back_when_reading() {
        let dir = TempDir::new();
        let path = dir.file();
        fs::write(&path, r#"{"issueHandling":"future-mode"}"#).unwrap();

        let loaded = load_from_path(&path);
        assert_eq!(loaded.issue_handling, ISSUE_ASK);
    }
}
