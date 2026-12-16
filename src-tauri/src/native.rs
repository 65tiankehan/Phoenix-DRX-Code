//! SPT 5.0 原生适配的只读底座（0.5.0 · S2）。
//!
//! 这里不是 4.1 读取器的“兼容补丁”，而是按版本分开的入口：
//! - 版本族只取 `spt.version` 里的数字三元组，原始版本串可能夹带昵称，绝不外传；
//! - 库布局与档案骨架必须同时给出正向证据，其余一律 blocked；
//! - 只有 `Legacy41` 能进入旧命令；5.0 当前只开放本模块的只读概览，所有写能力均为 false。

use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use tauri::AppHandle;

/// 5.0 新布局的完整模板标志。只出现 items 一件（半套/残缺拷贝）不算正向证据。
const NATIVE_TEMPLATE_MARKERS: [&str; 3] = [
    "templates/items.json",
    "templates/quests.json",
    "templates/handbook.json",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DbLayout {
    LegacyRoot,
    Native5,
    Unknown,
}

impl DbLayout {
    fn as_str(self) -> &'static str {
        match self {
            DbLayout::LegacyRoot => "legacy_root",
            DbLayout::Native5 => "native5_templates",
            DbLayout::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Legacy41,
    Spt5ReadOnly,
    Blocked,
}

impl Access {
    fn as_str(self) -> &'static str {
        match self {
            Access::Legacy41 => "legacy41",
            Access::Spt5ReadOnly => "spt5_read_only",
            Access::Blocked => "blocked",
        }
    }

    fn mode(self) -> &'static str {
        match self {
            Access::Legacy41 => "legacy",
            Access::Spt5ReadOnly => "read_only",
            Access::Blocked => "blocked",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Classification {
    pub access: Access,
    pub layout: DbLayout,
    pub version_family: Option<String>,
    pub reason: &'static str,
}

/// 只按目录标志辨认布局，不读大文件。未知、半套、两套标志同时出现都失败关闭。
pub fn classify_db(root: &Path) -> DbLayout {
    let native = NATIVE_TEMPLATE_MARKERS
        .iter()
        .all(|p| root.join(p).is_file())
        && root.join("globals.json").is_file()
        && root.join("settings.json").is_file();
    let legacy = root.join("items.json").is_file() && root.join("db").is_dir();
    match (native, legacy) {
        (true, false) => DbLayout::Native5,
        (false, true) => DbLayout::LegacyRoot,
        _ => DbLayout::Unknown,
    }
}

/// 从任意含 `x.y.z` 的版本文案提取数字三元组；只返回数字，不返回原文。
fn semver(raw: &str) -> Option<(u32, u32, u32)> {
    let bytes = raw.as_bytes();
    let digit = |b: u8| b.is_ascii_digit();
    let mut i = 0usize;
    while i < bytes.len() {
        if !digit(bytes[i]) || (i > 0 && (digit(bytes[i - 1]) || bytes[i - 1] == b'.')) {
            i += 1;
            continue;
        }
        let mut parts = [0u32; 3];
        let mut at = i;
        let mut ok = true;
        for idx in 0..3 {
            let start = at;
            while at < bytes.len() && digit(bytes[at]) {
                at += 1;
            }
            if at == start || at - start > 9 {
                ok = false;
                break;
            }
            let Ok(n) = raw[start..at].parse::<u32>() else {
                ok = false;
                break;
            };
            parts[idx] = n;
            if idx < 2 {
                if at < bytes.len() && bytes[at] == b'.' {
                    at += 1;
                } else {
                    ok = false;
                    break;
                }
            }
        }
        if ok {
            return Some((parts[0], parts[1], parts[2]));
        }
        i += 1;
    }
    None
}

fn skeleton_ok(raw: &Value) -> bool {
    let Some(top) = raw.as_object() else {
        return false;
    };
    if !top.get("info").is_some_and(Value::is_object)
        || !top.get("spt").is_some_and(Value::is_object)
    {
        return false;
    }
    let Some(chars) = top.get("characters").and_then(Value::as_object) else {
        return false;
    };
    ["pmc", "scav"].iter().all(|key| {
        chars
            .get(*key)
            .and_then(Value::as_object)
            .and_then(|c| c.get("Inventory"))
            .and_then(Value::as_object)
            .and_then(|inv| inv.get("items"))
            .is_some_and(Value::is_array)
    })
}

/// 版本族 × 库布局 × 档骨架的联合判定。任何缺证、混搭或不认识的三元组都 blocked。
pub fn classify_profile(raw: &Value, layout: DbLayout) -> Classification {
    let triple = raw
        .pointer("/spt/version")
        .and_then(Value::as_str)
        .and_then(semver);
    let family = triple.map(|(a, b, c)| format!("{}.{}.{}", a, b, c));
    let base = |access, reason| Classification {
        access,
        layout,
        version_family: family.clone(),
        reason,
    };
    let Some((major, minor, _patch)) = triple else {
        return base(Access::Blocked, "version_missing_or_unrecognized");
    };
    if !skeleton_ok(raw) {
        return base(Access::Blocked, "profile_shape_unknown");
    }
    match (layout, major, minor) {
        (DbLayout::LegacyRoot, 4, _) => base(Access::Legacy41, "legacy_adapter"),
        (DbLayout::Native5, 5, 0) => base(Access::Spt5ReadOnly, "spt5_read_only_mvp"),
        (DbLayout::Unknown, _, _) => base(Access::Blocked, "database_layout_unknown"),
        (DbLayout::LegacyRoot, 5, _) | (DbLayout::Native5, _, _) => {
            base(Access::Blocked, "layout_version_mismatch")
        }
        _ => base(Access::Blocked, "version_family_unsupported"),
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeStatus {
    /// legacy / read_only / blocked / empty
    pub mode: String,
    pub access: String,
    pub version_family: Option<String>,
    pub layout: String,
    pub reason: String,
}

pub(crate) fn read_json_file(path: &Path) -> Result<Value, String> {
    let txt = fs::read_to_string(path).map_err(|_| "native:profile_unreadable".to_string())?;
    serde_json::from_str(txt.trim_start_matches('\u{feff}'))
        .map_err(|_| "native:profile_json_invalid".to_string())
}

pub(crate) fn spt_root(app: &AppHandle) -> Result<PathBuf, String> {
    let row = crate::server::current_server(app).ok_or_else(|| "native:no_server".to_string())?;
    Ok(crate::server::spt_dir(&row.path))
}

pub(crate) fn db_root(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(spt_root(app)?.join("SPT_Data").join("database"))
}

pub(crate) fn profile_path(app: &AppHandle, id: &str) -> Result<PathBuf, String> {
    if !crate::profile::is_safe_id(id) {
        return Err("native:bad_profile_id".to_string());
    }
    let dir = crate::profile::profiles_dir(app).ok_or_else(|| "native:no_server".to_string())?;
    Ok(Path::new(&dir).join(format!("{}.json", id)))
}

fn status_at(db: &Path, profile: &Path) -> NativeStatus {
    let layout = classify_db(db);
    let raw = match read_json_file(profile) {
        Ok(v) => v,
        Err(_) => {
            return NativeStatus {
                mode: "blocked".into(),
                access: Access::Blocked.as_str().into(),
                version_family: None,
                layout: layout.as_str().into(),
                reason: "profile_unreadable".into(),
            }
        }
    };
    let c = classify_profile(&raw, layout);
    NativeStatus {
        mode: c.access.mode().into(),
        access: c.access.as_str().into(),
        version_family: c.version_family,
        layout: layout.as_str().into(),
        reason: c.reason.into(),
    }
}

/// 当前选中服务器/档案的访问模式（便宜：不解析 30MB 模板）。
pub fn status(app: &AppHandle) -> NativeStatus {
    let Ok(db) = db_root(app) else {
        return NativeStatus {
            mode: "empty".into(),
            access: "none".into(),
            version_family: None,
            layout: "unknown".into(),
            reason: "no_server".into(),
        };
    };
    let layout = classify_db(&db);
    let Some(id) = crate::profile::get_current_profile_id(app) else {
        return NativeStatus {
            mode: "empty".into(),
            access: "none".into(),
            version_family: None,
            layout: layout.as_str().into(),
            reason: "no_profile".into(),
        };
    };
    match profile_path(app, &id) {
        Ok(p) => status_at(&db, &p),
        Err(_) => NativeStatus {
            mode: "blocked".into(),
            access: Access::Blocked.as_str().into(),
            version_family: None,
            layout: layout.as_str().into(),
            reason: "bad_profile_id".into(),
        },
    }
}

fn deny(access: Access) -> Result<(), String> {
    match access {
        Access::Legacy41 => Ok(()),
        Access::Spt5ReadOnly => Err("native:blocked_read_only".to_string()),
        Access::Blocked => Err("native:blocked_unknown_version".to_string()),
    }
}

/// 旧档案命令的唯一前置门：只有通过联合识别的 4.1 档案可进入旧读写器。
pub fn ensure_legacy_profile(app: &AppHandle, id: &str) -> Result<(), String> {
    let db = db_root(app)?;
    let path = profile_path(app, id)?;
    let raw = read_json_file(&path)?;
    deny(classify_profile(&raw, classify_db(&db)).access)
}

/// 显式路径入口（迁移/回滚/跨档同步）：按该路径真实内容判定，不能借旧命令读另一份 5.0 档。
pub fn ensure_legacy_path(app: &AppHandle, path: &Path) -> Result<(), String> {
    let db = db_root(app)?;
    let raw = read_json_file(path)?;
    deny(classify_profile(&raw, classify_db(&db)).access)
}

/// 无 id 的旧命令走这里：以当前选中档案为准。
pub fn ensure_legacy_current(app: &AppHandle) -> Result<(), String> {
    let id = crate::profile::get_current_profile_id(app)
        .ok_or_else(|| "native:no_profile".to_string())?;
    ensure_legacy_profile(app, &id)
}

/// 只读取数据库、不附着档案的旧命令：库布局不是旧根表就直接拒绝。
pub fn ensure_legacy_server(app: &AppHandle) -> Result<(), String> {
    let db = db_root(app)?;
    match classify_db(&db) {
        DbLayout::LegacyRoot => Ok(()),
        _ => Err("native:blocked_unknown_version".to_string()),
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeDatabase {
    pub layout: String,
    pub template_count: usize,
    pub item_templates: usize,
    pub node_templates: usize,
    pub other_templates: usize,
    pub language: String,
    pub named_templates: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeItemRow {
    pub template_id: String,
    pub name: String,
    pub count: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeRole {
    pub key: String,
    pub inventory_records: usize,
    pub unique_ids: usize,
    pub top_level_items: usize,
    pub stash_direct_items: usize,
    pub dangling_parents: usize,
    pub missing_templates: usize,
    pub quests: usize,
    pub quest_status: BTreeMap<String, usize>,
    pub hideout_areas: usize,
    pub skills_common: usize,
    pub skills_mastering: usize,
    /// 仓库直属物品预览：**同一模板的多叠合并成一行**并累加数量；template_id 行内唯一，
    /// 不带实例 id，不声称是完整仓库写模型。
    pub stash_preview: Vec<NativeItemRow>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeCapability {
    pub domain: String,
    pub read: bool,
    pub write: bool,
    /// read_only / unadapted
    pub state: String,
    pub note: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeOverview {
    pub mode: String,
    pub access: String,
    pub version_family: Option<String>,
    pub database: NativeDatabase,
    pub roles: Vec<NativeRole>,
    pub capabilities: Vec<NativeCapability>,
}

fn locale_file(db: &Path, lang: &str) -> PathBuf {
    let dir = db.join("locales").join("global");
    let safe = !lang.is_empty()
        && lang
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if safe && dir.join(format!("{}.json", lang)).is_file() {
        dir.join(format!("{}.json", lang))
    } else {
        dir.join("en.json")
    }
}

pub(crate) fn read_locale(db: &Path, lang: &str) -> Value {
    fs::read_to_string(locale_file(db, lang))
        .ok()
        .and_then(|t| serde_json::from_str(t.trim_start_matches('\u{feff}')).ok())
        .unwrap_or(Value::Null)
}

fn inspect_loaded(db: &Path, raw: &Value, lang: &str) -> Result<NativeOverview, String> {
    let layout = classify_db(db);
    let c = classify_profile(raw, layout);
    if c.access != Access::Spt5ReadOnly {
        return Err(format!("native:not_read_only:{}", c.access.as_str()));
    }

    let items_txt = fs::read_to_string(db.join("templates").join("items.json"))
        .map_err(|_| "native:template_unreadable".to_string())?;
    let items_val: Value = serde_json::from_str(items_txt.trim_start_matches('\u{feff}'))
        .map_err(|_| "native:template_json_invalid".to_string())?;
    let items = items_val
        .as_object()
        .filter(|m| !m.is_empty())
        .ok_or_else(|| "native:template_shape_unknown".to_string())?;
    let required = ["_id", "_name", "_parent", "_type", "_props"];
    let mut item_templates = 0usize;
    let mut node_templates = 0usize;
    let mut other_templates = 0usize;
    for tpl in items.values() {
        let Some(obj) = tpl.as_object() else {
            return Err("native:template_shape_unknown".into());
        };
        if obj.get("_props").is_some_and(Value::is_null)
            || !required.iter().all(|k| {
                if *k == "_props" {
                    obj.get(*k).is_some_and(Value::is_object)
                } else {
                    obj.get(*k).is_some()
                }
            })
        {
            return Err("native:template_shape_unknown".into());
        }
        match obj.get("_type").and_then(Value::as_str) {
            Some("Item") => item_templates += 1,
            Some("Node") => node_templates += 1,
            _ => other_templates += 1,
        }
    }
    let locale = read_locale(db, lang);
    let locale_map = locale.as_object();
    let lookup_name = |tpl: &str| -> Option<String> {
        let map = locale_map?;
        let full = format!("{} Name", tpl);
        let short = format!("{} ShortName", tpl);
        map.get(&full)
            .or_else(|| map.get(&short))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let named_templates = items
        .iter()
        .filter(|(id, tpl)| {
            lookup_name(id).is_some()
                || tpl
                    .get("_name")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.is_empty() && s != *id)
        })
        .count();
    let display_name = |tpl: &str| -> String {
        lookup_name(tpl)
            .or_else(|| {
                items
                    .get(tpl)
                    .and_then(|t| t.get("_name"))
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .unwrap_or_else(|| tpl.to_string())
    };
    let language = locale_file(db, lang)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("en")
        .to_string();

    let mut roles = Vec::with_capacity(2);
    for key in ["pmc", "scav"] {
        let role = raw
            .pointer(&format!("/characters/{}/Inventory", key))
            .and_then(Value::as_object);
        let items_list = role
            .and_then(|inv| inv.get("items"))
            .and_then(Value::as_array)
            .ok_or_else(|| "native:inventory_shape_unknown".to_string())?;
        let mut ids: HashSet<&str> = HashSet::new();
        let mut tpls: Vec<&str> = Vec::new();
        for it in items_list {
            let Some(id) = it.get("_id").and_then(Value::as_str) else {
                continue;
            };
            ids.insert(id);
            if let Some(tpl) = it.get("_tpl").and_then(Value::as_str) {
                tpls.push(tpl);
            }
        }
        let stash_id = role
            .and_then(|inv| inv.get("stash"))
            .and_then(Value::as_str);
        let mut top_level_items = 0usize;
        let mut dangling_parents = 0usize;
        let mut missing_templates = 0usize;
        let mut stash_preview: Vec<NativeItemRow> = Vec::new();
        let mut stash_direct_items = 0usize;
        // 预览按模板 id 汇总；首次出现的顺序即展示顺序。真实档同一模板常有多叠（弹药、手雷），
        // 所以聚合后 template_id 才保证唯一，前端可直接用它做列表 key。
        let mut preview_rows: HashMap<&str, usize> = HashMap::new();
        for it in items_list {
            let tpl = it.get("_tpl").and_then(Value::as_str).unwrap_or("");
            if !items.contains_key(tpl) {
                missing_templates += 1;
            }
            let parent = it
                .get("parentId")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty());
            if parent.is_none() {
                top_level_items += 1;
            } else if let Some(p) = parent {
                if !ids.contains(p) {
                    dangling_parents += 1;
                }
                if Some(p) == stash_id && items.contains_key(tpl) {
                    let count = it
                        .pointer("/upd/StackObjectsCount")
                        .and_then(Value::as_i64)
                        .unwrap_or(1);
                    stash_direct_items += 1;
                    if let Some(&row) = preview_rows.get(tpl) {
                        stash_preview[row].count = stash_preview[row].count.saturating_add(count);
                    } else {
                        preview_rows.insert(tpl, stash_preview.len());
                        stash_preview.push(NativeItemRow {
                            template_id: tpl.to_string(),
                            name: display_name(tpl),
                            count,
                        });
                    }
                }
            }
        }
        let quests_val = raw.pointer(&format!("/characters/{}/Quests", key));
        let quests_list = quests_val.and_then(Value::as_array);
        let mut quest_status = BTreeMap::new();
        if let Some(list) = quests_list {
            for q in list {
                let Some(status) = q.get("status") else {
                    continue;
                };
                let s = status
                    .as_i64()
                    .map(|n| n.to_string())
                    .or_else(|| status.as_str().map(str::to_string))
                    .unwrap_or_else(|| "unknown".to_string());
                *quest_status.entry(s).or_insert(0usize) += 1;
            }
        }
        let hideout_areas = raw
            .pointer(&format!("/characters/{}/Hideout/Areas", key))
            .and_then(Value::as_array)
            .map(Vec::len)
            .unwrap_or(0);
        let skills_common = raw
            .pointer(&format!("/characters/{}/Skills/Common", key))
            .and_then(Value::as_array)
            .map(Vec::len)
            .unwrap_or(0);
        let skills_mastering = raw
            .pointer(&format!("/characters/{}/Skills/Mastering", key))
            .and_then(Value::as_array)
            .map(Vec::len)
            .unwrap_or(0);
        roles.push(NativeRole {
            key: key.to_string(),
            inventory_records: items_list.len(),
            unique_ids: ids.len(),
            top_level_items,
            stash_direct_items,
            dangling_parents,
            missing_templates,
            quests: quests_list.map(Vec::len).unwrap_or(0),
            quest_status,
            hideout_areas,
            skills_common,
            skills_mastering,
            stash_preview,
        });
    }

    let cap = |domain: &str, read: bool, write: bool, state: &str, note: &str| NativeCapability {
        domain: domain.to_string(),
        read,
        write,
        state: state.to_string(),
        note: note.to_string(),
    };
    let capabilities = vec![
        cap("version", true, false, "read_only", "family_and_layout"),
        cap(
            "inventory",
            true,
            false,
            "read_only",
            "overview_counts_and_stash_names",
        ),
        // 0.5.0 S3：仅在隔离副本通过目标 5.0.0 客户端加载、正常保存与再读；不代表真实玩家存档可直接批量使用。
        cap(
            "medkit_resource",
            true,
            true,
            "isolated_copy_verified",
            "upd_MedKit_HpResource_scalar",
        ),
        // 0.5.0 S4：等占地普通物品换位（只换四个坐标整数）；先过编辑器隔离链，是否通过目标游戏回环由后续证据更新。
        cap(
            "stash_swap",
            true,
            true,
            "pending_game_validation",
            "equal_footprint_location_swap",
        ),
        cap("character", false, false, "unadapted", "S2_closed"),
        cap("quests", false, false, "unadapted", "S2_closed"),
        cap("traders", false, false, "unadapted", "S2_closed"),
        cap("hideout", false, false, "unadapted", "S2_closed"),
        cap("skills", false, false, "unadapted", "S2_closed"),
        cap("health", false, false, "unadapted", "S2_closed"),
        cap("presets", false, false, "unadapted", "S2_closed"),
        cap("backup_restore", false, false, "unadapted", "S2_closed"),
    ];

    Ok(NativeOverview {
        mode: "read_only".into(),
        access: Access::Spt5ReadOnly.as_str().into(),
        version_family: c.version_family,
        database: NativeDatabase {
            layout: layout.as_str().into(),
            template_count: items.len(),
            item_templates,
            node_templates,
            other_templates,
            language,
            named_templates,
        },
        roles,
        capabilities,
    })
}

/// 纯路径只读复验入口（测试/工具可直接调用；不写任何输入文件）。
pub fn inspect_read_only(db: &Path, profile: &Path, lang: &str) -> Result<NativeOverview, String> {
    let raw = read_json_file(profile)?;
    inspect_loaded(db, &raw, lang)
}

/// 5.0 只读概览命令。4.1 / 未知 / 混合一律不在这里返回数据。
pub fn overview(app: &AppHandle, id: &str) -> Result<NativeOverview, String> {
    let db = db_root(app)?;
    let path = profile_path(app, id)?;
    let raw = read_json_file(&path)?;
    let lang = crate::server::data_language(app, Some(&raw));
    inspect_loaded(&db, &raw, &lang)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("phx-native-{}-{}", std::process::id(), name));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn put(path: &Path, value: &Value) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, serde_json::to_vec(value).unwrap()).unwrap();
    }

    fn native_db(root: &Path) {
        let items = json!({
            "tplA": {"_id":"tplA","_name":"tplA_short","_parent":"root","_type":"Item","_props":{"StackMaxSize":3}},
            "tplB": {"_id":"tplB","_name":"tplB_short","_parent":"root","_type":"Item","_props":{}},
            "nodeA": {"_id":"nodeA","_name":"node","_parent":"root","_type":"Node","_props":{}}
        });
        put(&root.join("templates/items.json"), &items);
        for name in ["quests.json", "handbook.json", "globals.json"] {
            put(&root.join("templates").join(name), &json!({}));
        }
        put(&root.join("globals.json"), &json!({}));
        put(&root.join("settings.json"), &json!({}));
        put(
            &root.join("locales/global/en.json"),
            &json!({"tplA Name":"Front plate","tplA ShortName":"Front","tplB Name":"Back plate"}),
        );
    }

    fn legacy_db(root: &Path) {
        put(&root.join("items.json"), &json!({"old":{}}));
        fs::create_dir_all(root.join("db")).unwrap();
    }

    fn profile(version: &str) -> Value {
        json!({
            "info": {},
            "spt": {"version": version},
            "characters": {
                "pmc": {
                    "Inventory": {"stash":"st1","items":[
                        {"_id":"root","_tpl":"hideout"},
                        {"_id":"st1","_tpl":"stash","parentId":"root","slotId":"Stash"},
                        {"_id":"i1","_tpl":"tplA","parentId":"st1","slotId":"hideout","upd":{"StackObjectsCount":2}},
                        {"_id":"i2","_tpl":"tplB","parentId":"i1","slotId":"mod_x"},
                        {"_id":"i3","_tpl":"missingTpl","parentId":"ghost","slotId":"x"},
                        // 真实档常见：同一模板在仓库直属位置有多叠，预览必须合并成唯一一行并累加数量。
                        {"_id":"i4","_tpl":"tplA","parentId":"st1","slotId":"hideout","upd":{"StackObjectsCount":3}}
                    ]},
                    "Quests": [{"qid":"q1","status":2},{"qid":"q2","status":4},{"qid":"q3","status":"9"}],
                    "Hideout": {"Areas":[{"type":1}]},
                    "Skills": {"Common":[{"Id":"a"},{"Id":"b"}],"Mastering":[{"Id":"x"}]}
                },
                "scav": {"Inventory":{"stash":"s2","items":[]}}
            }
        })
    }

    #[test]
    fn semver_extracts_only_numeric_family() {
        assert_eq!(semver("5.0.0 - nick 9.9.9 (48982)"), Some((5, 0, 0)));
        assert_eq!(semver("4.1.6 (40743)"), Some((4, 1, 6)));
        assert_eq!(semver("no version"), None);
        assert_eq!(semver("5.0"), None);
    }

    #[test]
    fn native_positive_is_read_only_and_counts_match_fixture() {
        let root = fixture("positive");
        let db = root.join("db");
        let pf = root.join("profile.json");
        native_db(&db);
        put(&pf, &profile("5.0.0 - synthetic-secret-nick"));
        let before_db = fs::read(db.join("templates/items.json")).unwrap();
        let before_pf = fs::read(&pf).unwrap();
        let view = inspect_read_only(&db, &pf, "en").unwrap();
        assert_eq!(view.access, "spt5_read_only");
        assert_eq!(view.version_family.as_deref(), Some("5.0.0"));
        assert_eq!(view.database.layout, "native5_templates");
        assert_eq!(view.database.template_count, 3);
        assert_eq!(view.database.item_templates, 2);
        assert_eq!(view.database.node_templates, 1);
        assert_eq!(view.database.named_templates, 3);
        assert_eq!(view.database.language, "en");
        let pmc = &view.roles[0];
        assert_eq!(pmc.key, "pmc");
        assert_eq!(pmc.inventory_records, 6);
        assert_eq!(pmc.unique_ids, 6);
        assert_eq!(pmc.top_level_items, 1);
        // 仓库直属仍是 2 条原始记录；stash_preview 才是按模板合并后的 1 行（2 + 3 = 5）。
        assert_eq!(pmc.stash_direct_items, 2);
        assert_eq!(pmc.dangling_parents, 1);
        // 夹具里根/钱包模板也故意不在模板表中：hideout、stash、missingTpl 共三件缺表。
        assert_eq!(pmc.missing_templates, 3);
        assert_eq!(pmc.quests, 3);
        assert_eq!(pmc.quest_status.get("2"), Some(&1));
        assert_eq!(pmc.quest_status.get("9"), Some(&1));
        assert_eq!(pmc.hideout_areas, 1);
        assert_eq!(pmc.skills_common, 2);
        assert_eq!(pmc.skills_mastering, 1);
        assert_eq!(
            pmc.stash_preview,
            vec![NativeItemRow {
                template_id: "tplA".into(),
                name: "Front plate".into(),
                count: 5
            }]
        );
        assert_eq!(view.roles[1].key, "scav");
        assert_eq!(view.roles[1].inventory_records, 0);
        let writes: Vec<&str> = view
            .capabilities
            .iter()
            .filter(|c| c.write)
            .map(|c| c.domain.as_str())
            .collect();
        assert_eq!(writes, vec!["medkit_resource", "stash_swap"]);
        let med = view
            .capabilities
            .iter()
            .find(|c| c.domain == "medkit_resource")
            .unwrap();
        assert_eq!(
            (med.read, med.state.as_str()),
            (true, "isolated_copy_verified")
        );
        let swap = view
            .capabilities
            .iter()
            .find(|c| c.domain == "stash_swap")
            .unwrap();
        assert_eq!(
            (swap.read, swap.write, swap.state.as_str()),
            (true, true, "pending_game_validation")
        );
        let inv = view
            .capabilities
            .iter()
            .find(|c| c.domain == "inventory")
            .unwrap();
        assert!(inv.read && inv.state == "read_only");
        let char_cap = view
            .capabilities
            .iter()
            .find(|c| c.domain == "character")
            .unwrap();
        assert!(!char_cap.read && char_cap.state == "unadapted");
        let serialized = serde_json::to_string(&view).unwrap();
        assert!(!serialized.contains("synthetic-secret-nick"));
        assert!(!serialized.contains("\"i1\""));
        assert_eq!(
            before_db,
            fs::read(db.join("templates/items.json")).unwrap()
        );
        assert_eq!(before_pf, fs::read(&pf).unwrap());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn legacy_fixture_still_routes_to_first_adapter() {
        let root = fixture("legacy");
        let db = root.join("db");
        legacy_db(&db);
        let v = profile("4.1.6 (40743) - private");
        assert_eq!(classify_db(&db), DbLayout::LegacyRoot);
        let c = classify_profile(&v, DbLayout::LegacyRoot);
        assert_eq!(c.access, Access::Legacy41);
        assert_eq!(c.version_family.as_deref(), Some("4.1.6"));
        assert!(deny(c.access).is_ok());
        assert_eq!(
            inspect_read_only(&db, &root.join("missing.json"), "en").unwrap_err(),
            "native:profile_unreadable"
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn unknown_mixed_and_partial_layouts_fail_closed() {
        let root = fixture("closed");
        let db = root.join("db");
        native_db(&db);
        // 5.0 布局 + 4.1 版本族：混合必须拒。
        let mixed = classify_profile(&profile("4.1.6 (1)"), classify_db(&db));
        assert_eq!(
            (mixed.access, mixed.reason),
            (Access::Blocked, "layout_version_mismatch")
        );
        assert!(deny(mixed.access).is_err());
        // 其它版本族不被当成 4.1。
        let other = classify_profile(&profile("3.11.5"), DbLayout::LegacyRoot);
        assert_eq!(other.access, Access::Blocked);
        // 版本缺失 / 无法解析。
        assert_eq!(
            classify_profile(&profile("dev-build"), DbLayout::Native5).reason,
            "version_missing_or_unrecognized"
        );
        // 老库布局 + 5.0 版本族同样拒。
        let ldb = root.join("legacy_db");
        legacy_db(&ldb);
        assert_eq!(
            classify_profile(&profile("5.0.0"), classify_db(&ldb)).access,
            Access::Blocked
        );
        // 半套 templates：只有 items.json，不算 5.0 库。
        let half = root.join("half");
        put(&half.join("templates/items.json"), &json!({}));
        put(&half.join("globals.json"), &json!({}));
        assert_eq!(classify_db(&half), DbLayout::Unknown);
        assert_eq!(
            classify_profile(&profile("5.0.0"), classify_db(&half)).reason,
            "database_layout_unknown"
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn bad_profile_skeleton_or_templates_are_rejected() {
        let root = fixture("shape");
        let db = root.join("db");
        native_db(&db);
        let mut no_scav = profile("5.0.0");
        no_scav["characters"]
            .as_object_mut()
            .unwrap()
            .remove("scav");
        assert_eq!(
            classify_profile(&no_scav, DbLayout::Native5).reason,
            "profile_shape_unknown"
        );
        let mut bad_items = profile("5.0.0");
        bad_items["characters"]["pmc"]["Inventory"]["items"] = json!({"not":"array"});
        assert_eq!(
            classify_profile(&bad_items, DbLayout::Native5).access,
            Access::Blocked
        );
        put(&root.join("bad.json"), &bad_items);
        assert_eq!(
            inspect_read_only(&db, &root.join("bad.json"), "en").unwrap_err(),
            "native:not_read_only:blocked"
        );
        put(&root.join("good.json"), &profile("5.0.0"));
        // 把一个模板记录破坏成非对象：不是合法的 5.0 模板表。
        put(&db.join("templates/items.json"), &json!({"tplA":[1,2]}));
        assert_eq!(
            inspect_read_only(&db, &root.join("good.json"), "en").unwrap_err(),
            "native:template_shape_unknown"
        );
        // 语言包缺失时仍能读，只回落模板短名，不崩。
        native_db(&db);
        fs::remove_file(db.join("locales/global/en.json")).unwrap();
        let view = inspect_read_only(&db, &root.join("good.json"), "en").unwrap();
        assert_eq!(view.roles[0].stash_preview[0].name, "tplA_short");
        assert_eq!(view.database.language, "en");
        let _ = fs::remove_dir_all(root);
    }

    /// 仅本机真实 5.0 样本只读复验（cargo test 默认忽略，不写原件）。
    #[test]
    #[ignore = "本机 E:\\EFT-5.0BE 真实样本只读核对；不写原件"]
    fn real_spt5_profiles_are_read_only_and_fingerprints_stay_equal() {
        let base = std::env::var("PHX_SPT5_RUNTIME")
            .unwrap_or_else(|_| r"E:\EFT-5.0BE\SPT_Runtime".into());
        let db = Path::new(&base).join("SPT_Data/database");
        let profiles = Path::new(&base).join("user/profiles");
        for (id, expected_records, expected_stash) in [
            ("6b2248b04dd54816a8b7c7a2", 208usize, 87usize),
            ("6b2251434dd54816a8b923e1", 473usize, 226usize),
        ] {
            let pf = profiles.join(format!("{}.json", id));
            let before_pf = fs::read(&pf).unwrap();
            let before_items = fs::read(db.join("templates/items.json")).unwrap();
            let view = inspect_read_only(&db, &pf, "en").unwrap();
            assert_eq!(view.database.template_count, 6060);
            assert_eq!(view.database.item_templates, 5902);
            assert_eq!(view.database.node_templates, 158);
            assert_eq!(view.roles[0].inventory_records, expected_records);
            assert_eq!(view.roles[0].stash_direct_items, expected_stash);
            assert_eq!(view.roles.len(), 2);
            assert!(view.capabilities.iter().all(|c| !c.write));
            assert_eq!(before_pf, fs::read(&pf).unwrap());
            assert_eq!(
                before_items,
                fs::read(db.join("templates/items.json")).unwrap()
            );
        }
    }
}
