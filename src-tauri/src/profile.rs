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

/// SPT 5 的 `PmcData` 运行期计数；服务端车辆撤离会直接索引它们，缺字段或 null 会中断结算。
/// 只属于 PMC，Scav 存档允许没有这两个字段。
pub(crate) const PMC_EXTRACT_COUNTS: [&str; 2] =
    ["CarExtractCounts", "CoopExtractCounts"];

fn ensure_pmc_counts_object(
    pmc: &mut serde_json::Map<String, Value>,
) -> Result<bool, String> {
    let mut changed = false;
    for field in PMC_EXTRACT_COUNTS {
        if let Some(slot) = pmc.get_mut(field) {
            match slot {
                Value::Object(_) => {}
                Value::Null => {
                    *slot = Value::Object(Default::default());
                    changed = true;
                }
                _ => {
                    return Err(format!(
                        "PMC 字段 {field} 不是对象，已停止保存以保护原值"
                    ));
                }
            }
        } else {
            pmc.insert(field.to_string(), Value::Object(Default::default()));
            changed = true;
        }
    }
    Ok(changed)
}

/// 普通保存前的 PMC 专用补全：缺字段或 null 初始化为空字典；已有对象原样保留。
/// 其他类型不猜测、不覆盖，直接拒绝保存。绝不向 Scav 补字段。
pub(crate) fn ensure_pmc_extract_counts(raw: &mut Value) -> Result<bool, String> {
    let pmc = raw
        .pointer_mut("/characters/pmc")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| "存档缺少 characters.pmc 对象，已停止保存".to_string())?;
    ensure_pmc_counts_object(pmc)
}

/// 转生从官方新档模板重建 PMC 时，保留模板未建模的旧档顶层运行期字段。
/// 两个撤离计数属于新角色的运行期状态，固定由补全规则建为空对象，不继承旧角色的计数。
/// 返回保留的未建模字段数；Scav 与档案其他部分由调用方保持原样。
pub(crate) fn carry_unmodeled_pmc_fields(
    old_pmc: &Value,
    new_pmc: &mut Value,
) -> Result<usize, String> {
    let old = old_pmc
        .as_object()
        .ok_or_else(|| "旧存档的 PMC 不是对象，已停止转生".to_string())?;
    let new = new_pmc
        .as_object_mut()
        .ok_or_else(|| "服务器提供的 PMC 模板不是对象，已停止转生".to_string())?;
    let mut preserved = 0usize;
    for (key, value) in old {
        if PMC_EXTRACT_COUNTS.contains(&key.as_str()) {
            continue;
        }
        if !new.contains_key(key) {
            new.insert(key.clone(), value.clone());
            preserved += 1;
        }
    }
    ensure_pmc_counts_object(new)?;
    Ok(preserved)
}

/// 普通保存的安全闸：写盘前确认原 PMC 的每个顶层字段仍在。
pub(crate) fn verify_pmc_save_preserves_keys(
    before: &Value,
    after: &Value,
) -> Result<(), String> {
    let before_pmc = before
        .pointer("/characters/pmc")
        .and_then(Value::as_object)
        .ok_or_else(|| "保存前缺少 PMC 对象".to_string())?;
    let after_pmc = after
        .pointer("/characters/pmc")
        .and_then(Value::as_object)
        .ok_or_else(|| "保存后缺少 PMC 对象，已停止写入".to_string())?;
    let lost: Vec<&str> = before_pmc
        .keys()
        .filter(|key| !after_pmc.contains_key(*key))
        .map(String::as_str)
        .collect();
    if lost.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "PMC 保存校验未通过：{} 字段将丢失，已停止写入",
            lost.join("、")
        ))
    }
}

fn collect_value_diffs(
    before: Option<&Value>,
    after: &Value,
    path: &str,
    out: &mut Vec<String>,
) {
    match (before, after) {
        (Some(Value::Object(old)), Value::Object(new)) => {
            for (key, old_value) in old {
                let child = format!("{path}/{key}");
                if let Some(new_value) = new.get(key) {
                    collect_value_diffs(Some(old_value), new_value, &child, out);
                } else {
                    out.push(child);
                }
            }
            for (key, new_value) in new {
                if !old.contains_key(key) {
                    collect_value_diffs(None, new_value, &format!("{path}/{key}"), out);
                }
            }
        }
        (None, Value::Object(new)) => {
            for (key, new_value) in new {
                collect_value_diffs(None, new_value, &format!("{path}/{key}"), out);
            }
        }
        (Some(Value::Array(old)), Value::Array(new)) => {
            if old.len() != new.len() {
                out.push(format!("{path}（数组长度 {} → {}）", old.len(), new.len()));
            } else {
                for (i, (old_value, new_value)) in old.iter().zip(new).enumerate() {
                    collect_value_diffs(
                        Some(old_value),
                        new_value,
                        &format!("{path}/{i}"),
                        out,
                    );
                }
            }
        }
        (None, Value::Array(new)) => {
            for (i, new_value) in new.iter().enumerate() {
                collect_value_diffs(None, new_value, &format!("{path}/{i}"), out);
            }
        }
        (Some(old), new) if old == new => {}
        _ => out.push(path.to_string()),
    }
}

fn is_allowed_pmc_save_change(before: &Value, path: &str) -> bool {
    if matches!(
        path,
        "/Info/Side"
            | "/Info/Nickname"
            | "/Info/LowerNickname"
            | "/Info/Level"
            | "/Info/Experience"
            | "/Info/PrestigeLevel"
            | "/Customization/Head"
            | "/Customization/Voice"
            | "/Health/Hydration/Current"
            | "/Health/Hydration/Maximum"
            | "/Health/Energy/Current"
            | "/Health/Energy/Maximum"
            | "/CarExtractCounts"
            | "/CoopExtractCounts"
    ) {
        return true;
    }
    if let Some(rest) = path.strip_prefix("/Health/BodyParts/") {
        let mut parts = rest.split('/');
        let part = parts.next().unwrap_or("");
        let kind = parts.next().unwrap_or("");
        let field = parts.next().unwrap_or("");
        return !part.is_empty()
            && parts.next().is_none()
            && kind == "Health"
            && (field == "Current" || field == "Maximum");
    }
    if let Some(rest) = path.strip_prefix("/Inventory/items/") {
        let Some((index, field)) = rest.split_once('/') else {
            return false;
        };
        if field != "_tpl" {
            return false;
        }
        return index
            .parse::<usize>()
            .ok()
            .and_then(|i| {
                before
                    .pointer("/characters/pmc/Inventory/items")
                    .and_then(Value::as_array)
                    .and_then(|items| items.get(i))
            })
            .and_then(|item| item.get("slotId"))
            .and_then(Value::as_str)
            == Some("Pockets");
    }
    false
}

/// 普通 PMC 保存前后的深层 schema 保真检查：只允许角色页实际能改的叶字段与两计数补全。
/// 未知字段、原有数值（含小数）与物品条目不得被改写或删除。
pub(crate) fn verify_pmc_save_fidelity(before: &Value, after: &Value) -> Result<(), String> {
    verify_pmc_save_preserves_keys(before, after)?;
    let before_pmc = before
        .pointer("/characters/pmc")
        .ok_or_else(|| "保存前缺少 PMC 对象".to_string())?;
    let after_pmc = after
        .pointer("/characters/pmc")
        .ok_or_else(|| "保存后缺少 PMC 对象，已停止写入".to_string())?;
    let mut diffs = Vec::new();
    collect_value_diffs(Some(before_pmc), after_pmc, "", &mut diffs);
    let unexpected: Vec<String> = diffs
        .into_iter()
        .filter(|path| !is_allowed_pmc_save_change(before, path))
        .collect();
    if unexpected.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "PMC 保存校验未通过：建模范围外的数据将变化（{}），已停止写入",
            unexpected.join("、")
        ))
    }
}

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
    // 版本标签的字段优先级（含旧档回退）由适配层统一读取。
    let game_version = crate::adapter::identity::profile_version_label(&raw);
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
    use super::{
        carry_unmodeled_pmc_fields, ensure_pmc_extract_counts, is_safe_id,
        verify_pmc_save_fidelity, verify_pmc_save_preserves_keys,
    };
    use serde_json::json;

    #[test]
    fn profile_ids_reject_dot_segments_and_path_characters() {
        for ok in ["abc", "6af696c66f81eb33086665b1", "A.b_c-1"] {
            assert!(is_safe_id(ok), "合法 id 被误拒：{ok}");
        }
        for bad in ["", ".", "..", "../x", "a/b", r"a\b", "a:b", "a b", "档"] {
            assert!(!is_safe_id(bad), "危险 id 被放行：{bad:?}");
        }
    }

    #[test]
    fn extract_counts_complete_only_pmc_and_never_overwrite_real_counts() {
        let mut raw = json!({
            "characters": {
                "pmc": {"Info": {}, "CarExtractCounts": {"Factory": 7}, "CoopExtractCounts": null},
                "scav": {"Info": {}, "Inventory": {"items": [{"_id": "keep"}]}}
            }
        });
        let scav_before = raw["characters"]["scav"].clone();
        assert!(ensure_pmc_extract_counts(&mut raw).unwrap());
        assert_eq!(raw.pointer("/characters/pmc/CarExtractCounts"), Some(&json!({"Factory": 7})));
        assert_eq!(raw.pointer("/characters/pmc/CoopExtractCounts"), Some(&json!({})));
        assert_eq!(raw["characters"]["scav"], scav_before);
        assert!(!ensure_pmc_extract_counts(&mut raw).unwrap(), "已有对象不应反复更改");

        let mut damaged = json!({"characters": {"pmc": {"Info": {}, "CarExtractCounts": []}}});
        let original = damaged.clone();
        assert!(ensure_pmc_extract_counts(&mut damaged).is_err());
        assert_eq!(damaged, original, "错误类型不能被静默替换");
    }

    #[test]
    fn rebuilt_pmc_keeps_unknown_fields_and_initializes_fresh_extract_counts() {
        let old_pmc = json!({
            "Info": {"Nickname": "旧角色"}, "_id": "same-id",
            "CarExtractCounts": {"Factory": 9}, "CoopExtractCounts": {"Reserve": 3},
            "PDT": {"a": 1.5}, "Variables": {"modValue": 1234567890123456789_i64},
            "MetaCustomization": {"Environment": "env"}, "modField": {"nested": [1, 2]}
        });
        let old_before = old_pmc.clone();
        let mut rebuilt = json!({
            "Info": {"Nickname": "模板角色", "Level": 1}, "_id": "template-id",
            "CarExtractCounts": null, "Stats": {"Eft": {"Kills": 0}}
        });
        assert_eq!(carry_unmodeled_pmc_fields(&old_pmc, &mut rebuilt).unwrap(), 4);
        assert_eq!(rebuilt.pointer("/Info/Nickname"), Some(&json!("模板角色")), "模板已建模字段不被覆盖");
        assert_eq!(rebuilt.pointer("/_id"), Some(&json!("template-id")), "身份沿用由转生流程显式处理");
        assert_eq!(rebuilt["CarExtractCounts"], json!({}), "新角色不继承旧车撤次数");
        assert_eq!(rebuilt["CoopExtractCounts"], json!({}), "旧合作撤离次数也不继承");
        assert_eq!(rebuilt["PDT"], old_pmc["PDT"]);
        assert_eq!(rebuilt["Variables"], old_pmc["Variables"]);
        assert_eq!(rebuilt["MetaCustomization"], old_pmc["MetaCustomization"]);
        assert_eq!(rebuilt["modField"], old_pmc["modField"]);
        assert_eq!(old_pmc, old_before, "重建不得反向改动旧存档");
        assert_eq!(rebuilt["CarExtractCounts"].as_object().map(|m| m.len()), Some(0));
        assert_eq!(rebuilt["CoopExtractCounts"].as_object().map(|m| m.len()), Some(0));
    }

    #[test]
    fn save_guard_rejects_missing_original_pmc_key() {
        let before = json!({"characters": {"pmc": {"Info": {}, "Variables": {}, "modField": 1}}});
        let mut after = before.clone();
        after["characters"]["pmc"]["CarExtractCounts"] = json!({});
        assert!(verify_pmc_save_preserves_keys(&before, &after).is_ok(), "只补全字段是允许的");
        after["characters"]["pmc"].as_object_mut().unwrap().remove("modField");
        assert!(verify_pmc_save_preserves_keys(&before, &after).is_err());
    }

    #[test]
    fn save_fidelity_allows_modeled_leaves_but_rejects_unknown_numeric_or_item_changes() {
        let before = json!({"characters": {"pmc": {
            "Info": {"Level": 20, "Experience": 500.5, "Nickname": "old"},
            "Customization": {"Head": "h1"},
            "Health": {"Energy": {"Current": 95, "Maximum": 100}, "BodyParts": {"Head": {"Health": {"Current": 35, "Maximum": 35}}}},
            "Inventory": {"items": [{"_id": "p", "slotId": "Pockets", "_tpl": "old-pocket"}, {"_id": "gun", "_tpl": "gun", "upd": {"x": 1.5}}]},
            "UnknownMod": {"precise": 123.45, "items": [1, 2, 3]}
        }}});
        let mut saved = before.clone();
        saved["characters"]["pmc"]["Info"]["Level"] = json!(21);
        saved["characters"]["pmc"]["Health"]["Energy"]["Current"] = json!(90);
        saved["characters"]["pmc"]["Health"]["BodyParts"]["Head"]["Health"]["Current"] = json!(30);
        saved["characters"]["pmc"]["Inventory"]["items"][0]["_tpl"] = json!("new-pocket");
        saved["characters"]["pmc"]["Customization"]["Voice"] = json!("v1");
        saved["characters"]["pmc"]["CarExtractCounts"] = json!({});
        saved["characters"]["pmc"]["CoopExtractCounts"] = json!({});
        assert!(verify_pmc_save_fidelity(&before, &saved).is_ok(), "角色页可编辑字段应允许保存");

        let mut changed_number = saved.clone();
        changed_number["characters"]["pmc"]["UnknownMod"]["precise"] = json!(123.46);
        assert!(verify_pmc_save_fidelity(&before, &changed_number).is_err(), "未知数字变化必须拦截");

        let mut changed_gun = saved.clone();
        changed_gun["characters"]["pmc"]["Inventory"]["items"][1]["upd"]["x"] = json!(2.5);
        assert!(verify_pmc_save_fidelity(&before, &changed_gun).is_err(), "非口袋物品必须逐值保留");

        let mut changed_other_tpl = saved.clone();
        changed_other_tpl["characters"]["pmc"]["Inventory"]["items"][1]["_tpl"] = json!("other");
        assert!(verify_pmc_save_fidelity(&before, &changed_other_tpl).is_err(), "只允许口袋物品改 _tpl");
    }
}
