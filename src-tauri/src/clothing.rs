//! 形象与服装（稿图 31，0.2.0 第 2 段）——角色页「形象服装」tab 的数据层。
//! 数据通路（参考 SkiTles55 4.1.1 AppData.LoadTraderSuits / TraderSuit.Boughted / CharacterCustomization）：
//!   - 套装目录：<database>/traders/*/suits.json 的 { _id, suiteId }，按 suiteId 去重
//!   - 已拥有判定：profile.customisationUnlocks 含 { id=suiteId, source=unlockedInGame, type=suite }
//!   - 解锁/上锁 = 增删该数组条目（对齐参考 CustomisationUnlock 序列化三字段）
//!   - 头型/语音：character.customization.{head,voice}；候选来自 database/bots/types 的 appearance.head/voice
//!     的 appearance.heads / appearance.voices 键（名字查 locales/global/en.json）
//! 写入前一律走 backup_before_write（章程 §四 铁律）。

use serde::Serialize;
use serde_json::{json, Map, Value};
use std::fs;
use std::path::{Path, PathBuf};
use tauri::AppHandle;

use crate::backup::backup_before_write;
use crate::character::database_dir;
use crate::profile::{get_current_profile_id, is_safe_id, profiles_dir};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PhxSuit {
    pub suite_id: String,
    pub trader_id: String,
    pub name: String,
    pub owned: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PhxLookOption {
    pub id: String,
    pub name: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClothingData {
    pub suits: Vec<PhxSuit>,
    pub heads: Vec<PhxLookOption>,
    pub voices: Vec<PhxLookOption>,
    pub current_head: String,
    pub current_voice: String,
    pub owned_count: usize,
}

/// locales/global/en.json 的「{key} Name」，缺失兜底 key 原文（对齐 character.rs 名字表惯例）
fn localized_name(names: &Map<String, Value>, key: &str) -> String {
    // 头型/语音/套装在 locales 里是「id 直键」，物品名才是「{tpl} Name」——直键优先，Name 兜底
    names
        .get(key)
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| {
            names
                .get(&format!("{} Name", key))
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .map(|s| s.to_string())
                .unwrap_or_else(|| key.to_string())
        })
}

/// SPT 5 把角色外观候选放在 `templates/customization.json`，由
/// `templates/character.json` 的白名单限定可选条目；旧版 `bots/types/{usec|bear}.json`
/// 只剩 NPC 外观，继续从那里取会把新版 PMC 语音（如 Charlie）漏掉并暴露原始编号。
/// 这里只做读侧归一化，不改变存档字段；旧版没有这组模板时返回 None 走原回退。
fn collect_template_looks(
    customization: &Value,
    character: &Value,
    names: &Map<String, Value>,
    side: &str,
) -> Option<(Vec<PhxLookOption>, Vec<PhxLookOption>)> {
    const HEAD_PARENT: &str = "5cc085e214c02e000c6bea67";
    const VOICE_PARENT: &str = "5fc100cf95572123ae738483";
    if side.trim().is_empty() {
        return None;
    }
    let items = customization.as_object()?;
    let allowed: std::collections::HashSet<&str> = character
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let mut heads = Vec::new();
    let mut voices = Vec::new();
    for (id, item) in items {
        if !allowed.contains(id.as_str()) {
            continue;
        }
        let parent = item.get("_parent").and_then(Value::as_str).unwrap_or("");
        if parent != HEAD_PARENT && parent != VOICE_PARENT {
            continue;
        }
        let Some(props) = item.get("_props").and_then(Value::as_object) else {
            continue;
        };
        let for_side = props
            .get("Side")
            .and_then(Value::as_array)
            .is_some_and(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .any(|s| s.eq_ignore_ascii_case(side))
            });
        if !for_side {
            continue;
        }
        let Some(name) = names
            .get(&format!("{} Name", id))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let option = PhxLookOption {
            id: id.clone(),
            name: name.to_string(),
        };
        if parent == HEAD_PARENT {
            heads.push(option);
        } else {
            voices.push(option);
        }
    }
    if heads.is_empty() || voices.is_empty() {
        return None;
    }
    heads.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    voices.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Some((heads, voices))
}

pub(crate) fn template_look_options(
    server_root: &str,
    names: &Map<String, Value>,
    side: &str,
) -> Option<(Vec<PhxLookOption>, Vec<PhxLookOption>)> {
    let dir = std::path::Path::new(server_root).join("templates");
    let customization: Value =
        serde_json::from_str(&fs::read_to_string(dir.join("customization.json")).ok()?).ok()?;
    let character: Value =
        serde_json::from_str(&fs::read_to_string(dir.join("character.json")).ok()?).ok()?;
    collect_template_looks(&customization, &character, names, side)
}

/// 与 profile.rs 共用唯一 id 规范：非空，仅 ASCII 字母数字与 `.` `_` `-`，且不是 `.`/`..`。
fn validate_profile_id(id: &str) -> Result<(), String> {
    if is_safe_id(id) {
        Ok(())
    } else {
        Err(format!("Invalid profile id: {id}"))
    }
}

/// 显式指定 id 时绝不查询全局 current；未指定（None）才回退到当前存档。
fn select_profile_id(
    profile_id: Option<String>,
    current: impl FnOnce() -> Option<String>,
) -> Result<String, String> {
    let id = match profile_id {
        Some(id) => {
            validate_profile_id(&id)?;
            return Ok(id);
        }
        None => current().ok_or("未选择存档")?,
    };
    validate_profile_id(&id)?;
    Ok(id)
}

fn resolve_profile_id(app: &AppHandle, profile_id: Option<String>) -> Result<String, String> {
    select_profile_id(profile_id, || get_current_profile_id(app))
}

/// 只在已配置的 profiles 目录下定位 `<id>.json`；先校验 id，再做纯文件名拼接。
fn profile_path_in(profiles_root: &Path, id: &str) -> Result<PathBuf, String> {
    validate_profile_id(id)?;
    let path = profiles_root.join(format!("{id}.json"));
    // is_safe_id 已禁止路径分隔符、盘符与空名；再确认落点确为该目录的直接子文件。
    if path.parent() != Some(profiles_root) {
        return Err(format!("Invalid profile id: {id}"));
    }
    Ok(path)
}

fn read_profile_at(path: &Path) -> Result<Value, String> {
    serde_json::from_str(&fs::read_to_string(path).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())
}

fn load_profile_at(profiles_root: &Path, id: &str) -> Result<Value, String> {
    let path = profile_path_in(profiles_root, id)?;
    read_profile_at(&path)
}

/// 对内存中的存档套用服装修改；根节点与 Customization 校验规则与原实现一致。
fn apply_clothing_save(
    mut root: Value,
    owned_suite_ids: &[String],
    head: &str,
    voice: &str,
) -> Result<Value, String> {
    let mut unlocks = root
        .get("customisationUnlocks")
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default();
    // 保留全部非 suit 条目（其他类型的解锁不能误删）
    unlocks.retain(|e| {
        !(e.get("type").and_then(|v| v.as_str()) == Some("suite")
            && e.get("source").and_then(|v| v.as_str()) == Some("unlockedInGame"))
    });
    for id in owned_suite_ids {
        unlocks.push(json!({ "id": id, "source": "unlockedInGame", "type": "suite" }));
    }
    if let Some(obj) = root.as_object_mut() {
        obj.insert("customisationUnlocks".into(), Value::Array(unlocks));
    } else {
        return Err("存档根节点不是对象".into());
    }

    if !head.is_empty() || !voice.is_empty() {
        let Some(cust) = root
            .pointer_mut("/characters/pmc/Customization")
            .and_then(|v| v.as_object_mut())
        else {
            return Err("存档缺少 characters.pmc.Customization 节点".into());
        };
        if !head.is_empty() {
            cust.insert("Head".into(), json!(head));
        }
        if !voice.is_empty() {
            cust.insert("Voice".into(), json!(voice));
        }
    }
    Ok(root)
}

/// 写前备份、原子写与写后回读全部针对调用方已经绑定好的同一路径。
fn write_profile_with<F>(path: &Path, root: &Value, backup: F) -> Result<Option<String>, String>
where
    F: FnOnce(&Path) -> Result<Option<PathBuf>, String>,
{
    let backup = backup(path)?;
    let text = serde_json::to_string(root).map_err(|e| e.to_string())?;
    crate::atomic::write_atomic(path, text.as_bytes()).map_err(|e| e.to_string())?;
    let written = fs::read_to_string(path).map_err(|e| format!("写后回读存档失败：{e}"))?;
    if written != text {
        return Err("写后回读校验失败：磁盘内容与本次写入不一致".into());
    }
    Ok(backup.map(|p| p.to_string_lossy().to_string()))
}

fn save_clothing_in<F>(
    profiles_root: &Path,
    id: &str,
    owned_suite_ids: Vec<String>,
    head: String,
    voice: String,
    backup: F,
) -> Result<Option<String>, String>
where
    F: FnOnce(&Path) -> Result<Option<PathBuf>, String>,
{
    let path = profile_path_in(profiles_root, id)?;
    let root = read_profile_at(&path)?;
    let next = apply_clothing_save(root, &owned_suite_ids, &head, &voice)?;
    write_profile_with(&path, &next, backup)
}

/// 读取：套装目录 + 已拥有 + 头型/语音候选与当前值
#[tauri::command]
pub async fn clothing_load(
    app: AppHandle,
    profile_id: Option<String>,
) -> Result<ClothingData, String> {
    tauri::async_runtime::spawn_blocking(move || clothing_load_sync(&app, profile_id))
        .await
        .map_err(|e| e.to_string())?
}

fn clothing_load_sync(
    app: &AppHandle,
    profile_id: Option<String>,
) -> Result<ClothingData, String> {
    let id = resolve_profile_id(app, profile_id)?;
    let dir = profiles_dir(app).ok_or("未选择 SPT 服务器")?;
    let root = load_profile_at(Path::new(&dir), &id)?;
    let owned: Vec<String> = root
        .get("customisationUnlocks")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter(|e| {
                    e.get("type").and_then(|v| v.as_str()) == Some("suite")
                        && e.get("source").and_then(|v| v.as_str()) == Some("unlockedInGame")
                })
                .filter_map(|e| e.get("id").and_then(|v| v.as_str()).map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();

    let db = database_dir(app).ok_or("未找到服务器数据库目录")?;
    // 名字表：跟随游戏语言（Game.ini），en 兜底 —— 与 character / assistant 同一口径
    let names: Map<String, Value> =
        crate::server::locale_names(app, Some(&root)).as_object().cloned().unwrap_or_default();

    // 套装目录：traders/*/suits.json，按 suiteId 去重（后写跳过，对齐参考实现）
    let mut suits: Vec<PhxSuit> = Vec::new();
    if let Ok(entries) = fs::read_dir(std::path::Path::new(&db).join("traders")) {
        let mut dirs: Vec<_> = entries.flatten().collect();
        dirs.sort_by_key(|e| e.file_name());
        for trader_dir in dirs {
            let suits_path = trader_dir.path().join("suits.json");
            let Ok(text) = fs::read_to_string(&suits_path) else {
                continue;
            };
            let Ok(list) = serde_json::from_str::<Vec<Value>>(&text) else {
                continue;
            };
            let trader_id = trader_dir.file_name().to_string_lossy().to_string();
            for s in list {
                let Some(suite_id) = s.get("suiteId").and_then(|v| v.as_str()) else {
                    continue;
                };
                if suits.iter().any(|x| x.suite_id == suite_id) {
                    continue;
                }
                suits.push(PhxSuit {
                    suite_id: suite_id.to_string(),
                    trader_id: trader_id.clone(),
                    name: localized_name(&names, suite_id),
                    owned: owned.iter().any(|o| o == suite_id),
                });
            }
        }
    }
    suits.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));

    // 头型/语音候选：按阵营取 bots/types/{usec|bear}.json 的 appearance.head / voice
    let side = root
        .pointer("/characters/pmc/Info/Side")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let (heads, voices) = load_look_options(&db, &names, &side);

    let cust = root.pointer("/characters/pmc/Customization").cloned().unwrap_or(Value::Null);
    Ok(ClothingData {
        owned_count: owned.len(),
        current_head: cust.get("Head").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        current_voice: cust.get("Voice").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        suits,
        heads,
        voices,
    })
}

pub(crate) fn load_look_options(
    server_root: &str,
    names: &Map<String, Value>,
    side: &str,
) -> (Vec<PhxLookOption>, Vec<PhxLookOption>) {
    if let Some(found) = template_look_options(server_root, names, side) {
        return found;
    }
    // 名字口径同参考 StringExtension.Name()：locale 键是 "{id} Name"；无名字的项不进列表
    let name_of = |key: &str| -> Option<String> {
        names
            .get(&format!("{} Name", key))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
    };
    let collect = |json: &Value, slots: &[&str], target: &mut Vec<PhxLookOption>| {
        for slot in slots {
            let Some(map) = json
                .pointer(&format!("/appearance/{}", slot))
                .and_then(|v| v.as_object())
            else {
                continue;
            };
            for key in map.keys() {
                if target.iter().any(|o| o.id == *key) {
                    continue;
                }
                if let Some(name) = name_of(key) {
                    target.push(PhxLookOption {
                        id: key.clone(),
                        name,
                    });
                }
            }
        }
    };

    // 阵营真实可选项：bots/types/{usec|bear}.json 的 appearance.head / voice
    // （4.1.6 单数键，4.1.1 模型 heads/voices，两种都读）。阵营文件缺失或为空时回退全目录聚合。
    let types_dir = std::path::Path::new(server_root).join("bots").join("types");
    let side_file = match side.to_ascii_lowercase().as_str() {
        "usec" => Some(types_dir.join("usec.json")),
        "bear" => Some(types_dir.join("bear.json")),
        _ => None,
    };
    let mut heads: Vec<PhxLookOption> = Vec::new();
    let mut voices: Vec<PhxLookOption> = Vec::new();
    let mut side_hit = false;
    if let Some(path) = side_file {
        if let Ok(text) = fs::read_to_string(&path) {
            if let Ok(v) = serde_json::from_str::<Value>(&text) {
                collect(&v, &["head", "heads"], &mut heads);
                collect(&v, &["voice", "voices"], &mut voices);
                side_hit = !heads.is_empty() && !voices.is_empty();
            }
        }
    }
    if !side_hit {
        heads.clear();
        voices.clear();
        if let Ok(files) = fs::read_dir(&types_dir) {
            let mut paths: Vec<_> = files.flatten().map(|e| e.path()).collect();
            paths.sort();
            for p in paths {
                if let Ok(text) = fs::read_to_string(&p) {
                    if let Ok(v) = serde_json::from_str::<Value>(&text) {
                        collect(&v, &["head", "heads"], &mut heads);
                        collect(&v, &["voice", "voices"], &mut voices);
                    }
                }
            }
        }
    }
    heads.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    voices.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    (heads, voices)
}

/// 保存：owned 集合全量重建 customisationUnlocks 的 suit 条目（非 suit 条目原样保留）+ head/voice
#[tauri::command]
pub async fn clothing_save(
    app: AppHandle,
    owned_suite_ids: Vec<String>,
    head: String,
    voice: String,
    profile_id: Option<String>,
) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let id = resolve_profile_id(&app, profile_id)?;
        let dir = profiles_dir(&app).ok_or("未选择 SPT 服务器")?;
        save_clothing_in(
            Path::new(&dir),
            &id,
            owned_suite_ids,
            head,
            voice,
            |path| backup_before_write(&app, path),
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn en_names(db: &str) -> Map<String, Value> {
        let text = std::fs::read_to_string(
            std::path::Path::new(db)
                .join("locales")
                .join("global")
                .join("en.json"),
        )
        .expect("读 en.json 失败");
        serde_json::from_str(&text).expect("解析 en.json 失败")
    }

    /// 本机真实库自检（默认忽略）：USEC 档只列 USEC 语音/头型，不混入 BEAR
    #[test]
    #[ignore = "需要本机 SPT 安装 E:\\EFT"]
    fn real_usec_side_lists_only_usec_looks() {
        let db = r"E:\EFT\SPT_Runtime\SPT_Data\database";
        let names = en_names(db);
        let (heads, voices) = load_look_options(db, &names, "Usec");

        let vn: Vec<&str> = voices.iter().map(|o| o.name.as_str()).collect();
        assert_eq!(voices.len(), 7, "voices={vn:?}");
        assert!(vn.contains(&"Josh"), "voices={vn:?}");
        assert!(!vn.contains(&"Alex"), "混入 BEAR 语音：{vn:?}");
        assert!(!vn.contains(&"Boss sanitar"), "混入 SCAV 语音：{vn:?}");

        let hn: Vec<&str> = heads.iter().map(|o| o.name.as_str()).collect();
        assert!(hn.contains(&"Taylor"), "heads={hn:?}");
        assert_eq!(heads.len(), 8, "heads={hn:?}");
        assert!(heads.iter().all(|o| !o.name.trim().is_empty()), "heads 有空名项：{hn:?}");
    }

    #[test]
    fn template_looks_prefer_whitelisted_named_same_side_options() {
        let customization = json!({
            "voice-usec": {"_parent":"5fc100cf95572123ae738483","_props":{"Side":["Usec"]}},
            "voice-bear": {"_parent":"5fc100cf95572123ae738483","_props":{"Side":["Bear"]}},
            "voice-unlisted": {"_parent":"5fc100cf95572123ae738483","_props":{"Side":["Usec"]}},
            "voice-unnamed": {"_parent":"5fc100cf95572123ae738483","_props":{"Side":["Usec"]}},
            "head-usec": {"_parent":"5cc085e214c02e000c6bea67","_props":{"Side":["Usec"]}},
            "suit": {"_parent":"5cd944ca1388ce03a44dc2a4","_props":{"Side":["Usec"]}}
        });
        let character = json!([
            "voice-usec",
            "voice-bear",
            "voice-unnamed",
            "head-usec",
            "suit"
        ]);
        let mut names = Map::new();
        names.insert("voice-usec Name".into(), json!("Charlie"));
        names.insert("voice-bear Name".into(), json!("Sergei"));
        names.insert("voice-unlisted Name".into(), json!("Unlisted"));
        names.insert("voice-unnamed Name".into(), json!("  "));
        names.insert("head-usec Name".into(), json!("Blackburn"));
        let (heads, voices) =
            collect_template_looks(&customization, &character, &names, "Usec").unwrap();
        assert_eq!(
            heads
                .iter()
                .map(|o| (&o.id[..], o.name.as_str()))
                .collect::<Vec<_>>(),
            vec![("head-usec", "Blackburn")]
        );
        assert_eq!(
            voices
                .iter()
                .map(|o| (&o.id[..], o.name.as_str()))
                .collect::<Vec<_>>(),
            vec![("voice-usec", "Charlie")]
        );
        assert!(collect_template_looks(&customization, &character, &names, "").is_none());
    }

    static NEXT_TEMP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    struct TempRoot(PathBuf);

    impl TempRoot {
        fn new(tag: &str) -> Self {
            let n = NEXT_TEMP.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "phx-clothing-{}-{}-{}",
                tag,
                std::process::id(),
                n
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("创建临时目录失败");
            Self(dir)
        }
    }

    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn explicit_profile_id_never_consults_current_and_none_keeps_legacy_fallback() {
        let mut current_lookups = 0usize;
        let id = select_profile_id(Some("A".into()), || {
            current_lookups += 1;
            Some("B".into())
        })
        .unwrap();
        assert_eq!(id, "A");
        assert_eq!(current_lookups, 0, "显式 id 不得查询全局 current");

        let mut current_lookups = 0usize;
        let err = select_profile_id(Some("../B".into()), || {
            current_lookups += 1;
            Some("A".into())
        })
        .unwrap_err();
        assert!(err.contains("Invalid profile id"));
        assert_eq!(current_lookups, 0, "非法显式 id 也不得回退 current");

        assert_eq!(select_profile_id(None, || Some("B".into())).unwrap(), "B");
        assert_eq!(select_profile_id(None, || None).unwrap_err(), "未选择存档");
    }

    #[test]
    fn save_changes_only_requested_profile_with_targeted_backup_and_readback() {
        let tmp = TempRoot::new("save-scope");
        let profiles = tmp.0.join("profiles");
        let backups = tmp.0.join("backups");
        fs::create_dir_all(&profiles).unwrap();

        let a_path = profile_path_in(&profiles, "profile-a").unwrap();
        let b_path = profile_path_in(&profiles, "profile-b").unwrap();
        assert_eq!(a_path, profiles.join("profile-a.json"));
        assert_eq!(b_path, profiles.join("profile-b.json"));

        let a_initial = json!({
            "marker": "A",
            "customisationUnlocks": [
                { "id": "old-a-suite", "source": "unlockedInGame", "type": "suite" },
                { "id": "keep-achievement", "source": "achievement", "type": "achievement" },
                { "id": "keep-other", "source": "unlockedInGame", "type": "clothing" }
            ],
            "characters": { "pmc": { "Customization": { "Head": "old-a-head", "Voice": "old-a-voice" } } }
        });
        let b_initial = json!({
            "marker": "B",
            "customisationUnlocks": [
                { "id": "old-b-suite", "source": "unlockedInGame", "type": "suite" }
            ],
            "characters": { "pmc": { "Customization": { "Head": "old-b-head", "Voice": "old-b-voice" } } }
        });
        let a_before = serde_json::to_vec(&a_initial).unwrap();
        let b_before = serde_json::to_vec(&b_initial).unwrap();
        fs::write(&a_path, &a_before).unwrap();
        fs::write(&b_path, &b_before).unwrap();
        assert_eq!(load_profile_at(&profiles, "profile-a").unwrap(), a_initial);
        assert_eq!(load_profile_at(&profiles, "profile-b").unwrap(), b_initial);

        let mut backup_target = None;
        let mut backup_calls = 0usize;
        let result = save_clothing_in(
            &profiles,
            "profile-a",
            vec!["new-suite-1".into(), "new-suite-2".into()],
            "new-head".into(),
            "new-voice".into(),
            |path| {
                backup_calls += 1;
                backup_target = Some(path.to_path_buf());
                let bytes = fs::read(path).map_err(|e| e.to_string())?;
                fs::create_dir_all(&backups).map_err(|e| e.to_string())?;
                let dest = backups.join("profile-a-before.json");
                fs::write(&dest, &bytes).map_err(|e| e.to_string())?;
                Ok(Some(dest))
            },
        );
        let backup = result.expect("保存 A 应成功").expect("应返回 A 的备份路径");
        assert_eq!(backup_calls, 1);
        assert_eq!(backup_target.as_deref(), Some(a_path.as_path()), "备份目标必须是 A");
        assert_eq!(fs::read(&backup).unwrap(), a_before, "备份必须是 A 的写前旧字节");
        assert_eq!(fs::read(&b_path).unwrap(), b_before, "保存 A 不得改动 B 一个字节");

        let a_after: Value =
            serde_json::from_str(&fs::read_to_string(&a_path).unwrap()).unwrap();
        assert_eq!(a_after["marker"], json!("A"));
        assert_eq!(a_after["characters"]["pmc"]["Customization"]["Head"], json!("new-head"));
        assert_eq!(a_after["characters"]["pmc"]["Customization"]["Voice"], json!("new-voice"));
        assert_eq!(
            a_after["customisationUnlocks"],
            json!([
                { "id": "keep-achievement", "source": "achievement", "type": "achievement" },
                { "id": "keep-other", "source": "unlockedInGame", "type": "clothing" },
                { "id": "new-suite-1", "source": "unlockedInGame", "type": "suite" },
                { "id": "new-suite-2", "source": "unlockedInGame", "type": "suite" }
            ])
        );
        // 按同一 id 定向回读，确认落盘内容可解析且为本次结果；B 仍保持原样。
        assert_eq!(load_profile_at(&profiles, "profile-a").unwrap(), a_after);
        assert_eq!(load_profile_at(&profiles, "profile-b").unwrap(), b_initial);

        let mut names: Vec<String> = fs::read_dir(&profiles)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        names.sort();
        assert_eq!(
            names,
            vec!["profile-a.json".to_string(), "profile-b.json".to_string()],
            "profiles 目录不得留下临时文件"
        );
    }

    #[test]
    fn illegal_profile_ids_are_rejected_before_backup_or_disk_write() {
        let tmp = TempRoot::new("invalid-id");
        let profiles = tmp.0.join("profiles");
        let backups = tmp.0.join("backups");
        fs::create_dir_all(&profiles).unwrap();
        let a_path = profiles.join("A.json");
        let b_path = profiles.join("B.json");
        let a_before = br#"{"marker":"A"}"#.to_vec();
        let b_before = br#"{"marker":"B"}"#.to_vec();
        fs::write(&a_path, &a_before).unwrap();
        fs::write(&b_path, &b_before).unwrap();
        let listing = |root: &Path| -> Vec<String> {
            let mut names: Vec<String> = fs::read_dir(root)
                .unwrap()
                .flatten()
                .map(|e| e.file_name().to_string_lossy().to_string())
                .collect();
            names.sort();
            names
        };
        let before = listing(&profiles);

        let bad_ids = [
            "", ".", "..", "../B", "..\\B", "sub/B", "sub\\B", "A/B", "A\\B",
            "A:B", "C:\\A", "A B", " A", "A ", "档", "A\0",
        ];
        for bad in bad_ids {
            let mut backup_calls = 0usize;
            let saved = save_clothing_in(
                &profiles,
                bad,
                vec!["new-suite".into()],
                "new-head".into(),
                "new-voice".into(),
                |_| {
                    backup_calls += 1;
                    Ok(Some(backups.join("must-not-exist.json")))
                },
            );
            let err = saved.expect_err("非法 id 必须被 save 拒绝");
            assert!(err.contains("Invalid profile id"), "bad={bad:?}, err={err}");
            assert_eq!(backup_calls, 0, "非法 id 不得触发写前备份：{bad:?}");
            assert!(profile_path_in(&profiles, bad).is_err(), "非法 id 不得解析出路径：{bad:?}");
            let load_err = load_profile_at(&profiles, bad).expect_err("非法 id 必须被 load 拒绝");
            assert!(load_err.contains("Invalid profile id"), "bad={bad:?}, err={load_err}");
        }
        assert!(!backups.exists(), "非法 id 不得创建任何备份文件或目录");
        assert_eq!(fs::read(&a_path).unwrap(), a_before, "A 不得被非法请求改写");
        assert_eq!(fs::read(&b_path).unwrap(), b_before, "B 不得被非法请求改写");
        assert_eq!(listing(&profiles), before, "profiles 目录不得出现新文件或临时残留");
    }
}
