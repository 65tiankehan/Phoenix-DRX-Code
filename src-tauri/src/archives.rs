//! 档案：转生记录、跳蚤市场账本，以及本页唯一的窄写入口「档内转生等级」。
//!
//! `prestige_set_level` 只改 SPT 5 当前存档里 PMC 的 `Info.PrestigeLevel`：
//! 写前核对期望值并备份原档，原子替换后读回确认。不执行转生，也不碰晋升记录、奖励或 Scav。

use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use tauri::AppHandle;

use crate::character::{database_dir, prestige_max_checked};
use crate::profile::{get_current_profile_id, is_safe_id, profiles_dir};

/// 官方 5.0.0 转生记录 id，按第 1–6 阶排列（服务器模板与客户端核销共用）。
pub const PRESTIGE_IDS: [&str; 6] = [
    "6aad4b9ebe4ab598ffc34517",
    "6aad4b9ef51244f6fc01b426",
    "6aad4b9e585f726d1e35dd9f",
    "6aad4b9e8f51b29d5e0bb0b2",
    "6aad4b9e93a8eebfd000adc4",
    "6aad4b9efb9a702182dc9dcb",
];

fn current_profile_file(app: &AppHandle) -> Result<PathBuf, String> {
    let id = get_current_profile_id(app).ok_or("未选择存档")?;
    let dir = profiles_dir(app).ok_or("未选择 SPT 服务器")?;
    if !is_safe_id(&id) {
        return Err("存档编号格式异常".into());
    }
    Ok(Path::new(&dir).join(format!("{id}.json")))
}

fn read_current_raw(app: &AppHandle) -> Result<Value, String> {
    let path = current_profile_file(app)?;
    let text = fs::read_to_string(&path).map_err(|e| format!("读取当前存档失败：{e}"))?;
    serde_json::from_str(&text).map_err(|e| format!("解析当前存档失败：{e}"))
}

fn version_label(raw: &Value) -> String {
    raw.pointer("/spt/version")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string()
}

fn is_spt5(raw: &Value) -> bool {
    let v = version_label(raw);
    let v = v.trim_start_matches(['v', 'V']);
    v.split(['.', ' ', '-'])
        .next()
        .and_then(|s| s.parse::<u32>().ok())
        == Some(5)
}

fn game_locale(input: &str) -> &str {
    match input {
        "zh-CN" => "ch",
        "en-US" => "en",
        "de" => "ge",
        "pt-BR" => "po",
        "tr" => "tu",
        other => other,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrestigeClaim {
    pub stage: u8,
    pub id: String,
    pub recorded_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrestigeLevels {
    pub regular: Option<i64>,
    pub pve: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrestigeOverview {
    pub supported: bool,
    pub version: String,
    pub claims: Vec<PrestigeClaim>,
    pub levels: PrestigeLevels,
    pub selected_mode: Option<String>,
    /// 存档里还有无法归入当前六阶的键；原样报数，不丢掉这份不确定性。
    pub unknown_records: u32,
    /// `PMC.Info.PrestigeLevel` 的原始整数值；缺失、非整数或负数时为 `None`，不猜测。
    pub prestige_level: Option<i64>,
    /// 当前服务器 `templates/prestige.json` 的有效档位数；读不到时为 `None`。
    pub prestige_max: Option<i64>,
    /// 旧版转生写坏的奖励解锁类型条数；读取时由编辑器备份后修复，不计入未知记录。
    pub legacy_reward_entries: u32,
}

pub(crate) fn unsupported_prestige(version: String) -> PrestigeOverview {
    PrestigeOverview {
        supported: false,
        version,
        claims: vec![],
        levels: PrestigeLevels { regular: None, pve: None },
        selected_mode: None,
        unknown_records: 0,
        prestige_level: None,
        prestige_max: None,
        legacy_reward_entries: 0,
    }
}

/// 把 `characters.pmc.Prestige` 与 `Info.PrestigeLevels` 转成界面可消费的只读快照。
/// 空的 `Prestige` 对象是真实记录（尚未转生）；缺失的类型不会被猜成任意值。
pub fn prestige_overview(raw: &Value, prestige_max: Option<i64>) -> Result<PrestigeOverview, String> {
    let version = version_label(raw);
    if !is_spt5(raw) {
        return Ok(unsupported_prestige(version));
    }
    let pmc = raw
        .pointer("/characters/pmc")
        .and_then(Value::as_object)
        .ok_or("当前存档缺少 PMC 角色数据")?;
    let claims_obj = match pmc.get("Prestige") {
        Some(Value::Object(m)) => m,
        Some(Value::Null) | None => return Err("当前存档缺少转生记录字段".into()),
        Some(_) => return Err("当前存档的转生记录格式异常".into()),
    };
    let mut claims = Vec::new();
    for (index, id) in PRESTIGE_IDS.iter().enumerate() {
        if let Some(value) = claims_obj.get(*id) {
            claims.push(PrestigeClaim {
                stage: index as u8 + 1,
                id: (*id).to_string(),
                recorded_at: value.as_i64(),
            });
        }
    }
    // 只统计确实落在官方六项之外的键；重复键在 JSON 对象里本就不存在。
    let unknown_records = claims_obj
        .keys()
        .filter(|key| !PRESTIGE_IDS.contains(&key.as_str()))
        .count() as u32;

    let info = pmc.get("Info").and_then(Value::as_object);
    let mode_levels = info.and_then(|i| i.get("PrestigeLevels")).and_then(Value::as_object);
    let levels = PrestigeLevels {
        regular: mode_levels.and_then(|m| m.get("regular")).and_then(Value::as_i64),
        pve: mode_levels.and_then(|m| m.get("pve")).and_then(Value::as_i64),
    };
    let prestige_level = info
        .and_then(|i| i.get("PrestigeLevel"))
        .and_then(Value::as_i64)
        .filter(|n| *n >= 0);
    let selected_mode = info
        .and_then(|i| i.get("SelectedPrestigeGameMode").or_else(|| i.get("PrestigeGameMode")))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Ok(PrestigeOverview {
        supported: true,
        version,
        claims,
        levels,
        selected_mode,
        unknown_records,
        prestige_level,
        prestige_max: prestige_max.filter(|n| *n > 0),
        legacy_reward_entries: crate::prestige_run::repairable_prestige_unlocks(raw) as u32,
    })
}

/// 读取当前存档的转生档案。4.x 返回 `supported:false`，不读取或改动任何数据。
#[tauri::command]
pub async fn prestige_load(app: AppHandle) -> Result<PrestigeOverview, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let raw = read_current_raw(&app)?;
        let max = if is_spt5(&raw) { prestige_max_checked(&app).ok() } else { None };
        prestige_overview(&raw, max)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 保存成功后回给页面的真实结果；`overview` 来自重新读取并解析过的存档，而非前端乐观推算。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrestigeLevelSaved {
    pub level: i64,
    pub backup_path: String,
    pub overview: PrestigeOverview,
}

fn prestige_level_error(raw: &Value) -> Option<i64> {
    raw.pointer("/characters/pmc/Info/PrestigeLevel").and_then(Value::as_i64).filter(|n| *n >= 0)
}

/// 窄写核心：只替换 PMC 的 `Info.PrestigeLevel`。任何资格不符都在改内存前拒绝。
/// `expected_level` 是用户开始调整时读到的已保存值；不一致说明存档被别的程序改过。
pub fn apply_prestige_level(
    raw: &mut Value,
    expected_level: i64,
    target_level: i64,
    max_level: i64,
) -> Result<i64, String> {
    if !is_spt5(raw) {
        return Err("当前存档版本不支持修改档内转生等级，未写入任何改动。".into());
    }
    if max_level <= 0 {
        return Err("没有读到有效的转生等级上限，未写入任何改动。".into());
    }
    if target_level < 0 || target_level > max_level {
        return Err(format!("档内转生等级只能在 0 到 {max_level} 之间，未写入任何改动。"));
    }
    let actual = raw
        .pointer("/characters/pmc/Info/PrestigeLevel")
        .and_then(Value::as_i64)
        .ok_or("存档里的档内转生等级缺失或不是整数，未写入任何改动。")?;
    if actual < 0 || actual > max_level {
        return Err("存档里的档内转生等级超出了当前版本的有效范围，未写入任何改动。".into());
    }
    if actual != expected_level {
        return Err(format!(
            "存档里的档内转生等级已变为 {actual}，与刚读取的已保存值 {expected_level} 不一致；这次未写入，请重新读取后再调整。"
        ));
    }
    if actual == target_level {
        return Err("新的档内转生等级与已保存的值相同，无需保存，未写入任何改动。".into());
    }
    let info = raw
        .pointer_mut("/characters/pmc/Info")
        .and_then(Value::as_object_mut)
        .ok_or("当前存档缺少 PMC 角色数据，未写入任何改动。")?;
    let previous = info.insert("PrestigeLevel".into(), Value::from(target_level));
    if previous.is_none() {
        // 上面已经确认字段存在；这里只是防御指针结构与查找结果不一致。
        return Err("存档里的档内转生等级缺失，未写入任何改动。".into());
    }
    Ok(target_level)
}

fn set_prestige_level_sync(
    app: &AppHandle,
    expected_level: i64,
    target_level: i64,
) -> Result<PrestigeLevelSaved, String> {
    let path = current_profile_file(app).map_err(|e| format!("{e}，未写入任何改动。"))?;
    let original = fs::read(&path).map_err(|e| format!("读取当前存档失败：{e}，未写入任何改动。"))?;
    let mut raw: Value = serde_json::from_slice(&original)
        .map_err(|e| format!("解析当前存档失败：{e}，未写入任何改动。"))?;
    if !is_spt5(&raw) {
        return Err("当前存档版本不支持修改档内转生等级，未写入任何改动。".into());
    }
    let max = prestige_max_checked(app).map_err(|e| format!("{e}，未写入任何改动。"))?;
    let level = apply_prestige_level(&mut raw, expected_level, target_level, max)?;
    let output = serde_json::to_vec(&raw)
        .map_err(|e| format!("生成待写入的存档失败：{e}，未写入任何改动。"))?;

    // 备份必须来自与这次修改相同的原始字节；若期间被其他程序改动，就停在这里。
    let backup = crate::backup::backup_before_write(app, &path)
        .map_err(|e| format!("{e}，未写入任何改动。"))?
        .ok_or("当前存档不存在，无法在写入前备份，未写入任何改动。")?;
    let backed = fs::read(&backup).map_err(|e| format!("无法核对刚创建的备份：{e}，未写入任何改动。"))?;
    if backed != original {
        return Err("写前备份时存档已被其他程序改动，这次未写入；请重新读取后再调整。".into());
    }
    let latest = fs::read(&path).map_err(|e| format!("写入前重新读取存档失败：{e}，未写入任何改动。"))?;
    if latest != original {
        return Err("准备写入时存档已被其他程序改动，这次未写入；请重新读取后再调整。".into());
    }
    crate::atomic::write_atomic(&path, &output).map_err(|e| format!("写入存档失败：{e}"))?;

    let written = fs::read(&path).map_err(|e| format!("存档已写入，但读回核对失败：{e}"))?;
    let readback: Value = serde_json::from_slice(&written)
        .map_err(|e| format!("存档已写入，但读回的内容无法解析：{e}"))?;
    let saved = prestige_level_error(&readback);
    if saved != Some(level) {
        return Err(format!(
            "存档已写入，但读回核对不一致：预期 {level}，读回 {}。请重新读取存档确认。",
            saved.map(|n| n.to_string()).unwrap_or_else(|| "不可读".into())
        ));
    }
    let overview = prestige_overview(&readback, Some(max))
        .map_err(|e| format!("存档已写入，但重新读取转生档案失败：{e}"))?;
    Ok(PrestigeLevelSaved { level, backup_path: backup.to_string_lossy().into_owned(), overview })
}

/// 只保存「档内转生等级」这一个标记：不执行转生、不补奖励、不碰晋升记录。
#[tauri::command]
pub async fn prestige_set_level(
    app: AppHandle,
    expected_level: i64,
    target_level: i64,
) -> Result<PrestigeLevelSaved, String> {
    tauri::async_runtime::spawn_blocking(move || set_prestige_level_sync(&app, expected_level, target_level))
        .await
        .map_err(|e| format!("保存档内转生等级失败：{e}"))?
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FleaOffer {
    /// 存档内的报价 id；缺失时为 `#序号`，仅作界面 key，不冒充游戏 id。
    pub id: String,
    pub name: Option<String>,
    pub price: Option<f64>,
    pub quantity: Option<f64>,
    /// 仅用于读取展示名，不发送给前端，也不参与界面 id。
    #[serde(skip_serializing)]
    pub tpl: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FleaOverview {
    pub supported: bool,
    pub version: String,
    pub rating: Option<f64>,
    pub is_rating_growing: Option<bool>,
    pub sell_sum: Option<f64>,
    pub not_sell_sum: Option<f64>,
    pub offers: Vec<FleaOffer>,
}

fn unsupported_flea(version: String) -> FleaOverview {
    FleaOverview {
        supported: false,
        version,
        rating: None,
        is_rating_growing: None,
        sell_sum: None,
        not_sell_sum: None,
        offers: vec![],
    }
}

/// 报价展示只需要少量字段；`names` 是 `tpl -> 本地化名称`，没有名字不编造。
pub fn flea_overview(raw: &Value, names: &HashMap<String, String>) -> Result<FleaOverview, String> {
    let version = version_label(raw);
    if !is_spt5(raw) {
        return Ok(unsupported_flea(version));
    }
    let rf = raw
        .pointer("/characters/pmc/RagfairInfo")
        .and_then(Value::as_object)
        .ok_or("当前存档缺少跳蚤市场账本")?;
    let num = |key: &str| rf.get(key).and_then(Value::as_f64).filter(|n| n.is_finite());
    let source = match rf.get("offers") {
        None | Some(Value::Null) => &[][..],
        Some(Value::Array(items)) => items.as_slice(),
        Some(_) => return Err("当前存档的报价列表格式异常".into()),
    };
    let mut offers = Vec::with_capacity(source.len());
    for (index, item) in source.iter().enumerate() {
        let Some(offer) = item.as_object() else {
            // 列表里夹杂非对象：不猜它的价格或名称，保留一条可辨识的未知项。
            offers.push(FleaOffer {
                id: format!("#{}", index + 1),
                name: None,
                price: None,
                quantity: None,
                tpl: None,
            });
            continue;
        };
        let id = offer
            .get("_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("#{}", index + 1));
        let root = offer.get("root").and_then(Value::as_str);
        let items = offer.get("items").and_then(Value::as_array);
        let tpl = items.and_then(|list| {
            let picked = root.and_then(|rid| {
                list.iter().find(|it| it.get("_id").and_then(Value::as_str) == Some(rid))
            }).or_else(|| list.first());
            picked.and_then(|it| it.get("_tpl")).and_then(Value::as_str)
        });
        let name = tpl.and_then(|t| names.get(t)).cloned();
        let price = offer.get("summaryCost").and_then(Value::as_f64)
            .or_else(|| offer.get("requirementsCost").and_then(Value::as_f64))
            .filter(|n| n.is_finite());
        let quantity = offer.get("quantity").and_then(Value::as_f64).filter(|n| n.is_finite());
        offers.push(FleaOffer { id, name, price, quantity, tpl: tpl.map(str::to_string) });
    }
    Ok(FleaOverview {
        supported: true,
        version,
        rating: num("rating"),
        is_rating_growing: rf.get("isRatingGrowing").and_then(Value::as_bool),
        sell_sum: num("sellSum"),
        not_sell_sum: num("notSellSum"),
        offers,
    })
}

fn read_json(path: &Path, what: &str) -> Result<Value, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("读取{what}失败：{e}"))?;
    serde_json::from_str(&text).map_err(|e| format!("解析{what}失败：{e}"))
}

/// 从游戏全局语言表补齐缺失的报价商品名。文件缺失或查无词条时保持 None，
/// 界面会显示“未识别物品”；不会回退成原始内部键。
fn fill_offer_names(app: &AppHandle, locale: &str, overview: &mut FleaOverview) {
    if !overview.offers.iter().any(|o| o.name.is_none() && o.tpl.is_some()) {
        return;
    }
    let Some(db) = database_dir(app) else { return };
    let base = Path::new(&db).join("locales").join("global");
    let mut tables: Vec<serde_json::Map<String, Value>> = Vec::new();
    let mut langs = vec![game_locale(locale).to_string()];
    if langs[0] != "en" {
        langs.push("en".to_string());
    }
    for lang in langs {
        if let Ok(Value::Object(map)) = read_json(&base.join(format!("{lang}.json")), "游戏语言表") {
            tables.push(map);
        }
    }
    for offer in &mut overview.offers {
        if offer.name.is_some() {
            continue;
        }
        let Some(tpl) = offer.tpl.as_deref() else { continue };
        let key = format!("{tpl} Name");
        offer.name = tables.iter().find_map(|table| {
            table.get(&key).and_then(Value::as_str).map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        });
    }
}

/// 只读当前存档的跳蚤市场账本及其本人在售报价。没有写回游戏或服务器的路径。
#[tauri::command]
pub async fn flea_load(app: AppHandle, locale: String) -> Result<FleaOverview, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let raw = read_current_raw(&app)?;
        let mut result = flea_overview(&raw, &HashMap::new())?;
        fill_offer_names(&app, &locale, &mut result);
        Ok(result)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn profile(version: &str) -> Value {
        json!({
            "spt": { "version": version },
            "characters": { "pmc": {
                "Prestige": {},
                "Info": {
                    "PrestigeLevels": { "regular": 0, "pve": 0 },
                    "SelectedPrestigeGameMode": "regular"
                },
                "RagfairInfo": { "rating": 0.2, "isRatingGrowing": true, "offers": [] }
            }}
        })
    }

    #[test]
    fn real_empty_profile_is_an_honest_empty_archive_not_a_missing_field() {
        let p = prestige_overview(&profile("5.0.0"), Some(6)).unwrap();
        assert!(p.supported);
        assert_eq!(p.version, "5.0.0");
        assert!(p.claims.is_empty());
        assert_eq!(p.levels, PrestigeLevels { regular: Some(0), pve: Some(0) });
        assert_eq!(p.selected_mode.as_deref(), Some("regular"));
        assert_eq!(p.unknown_records, 0);
        assert_eq!(p.prestige_level, None, "缺失的档内等级不猜成 0");
        assert_eq!(p.prestige_max, Some(6));
    }

    #[test]
    fn claims_are_ordered_by_stage_and_unknown_keys_are_counted_not_displayed_as_claims() {
        let mut raw = profile("5.0.0");
        let claims = &mut raw["characters"]["pmc"]["Prestige"];
        claims[PRESTIGE_IDS[5]] = json!(1780257600_i64);
        claims[PRESTIGE_IDS[0]] = json!(1772241600_i64);
        claims["672df12f97f0469cea52f55e"] = json!(1); // 4.x 旧 id 不等价于已迁移记录
        claims["mod-custom"] = json!(2);
        raw["characters"]["pmc"]["Info"]["PrestigeLevels"] = json!({ "regular": 1, "pve": 1 });
        raw["characters"]["pmc"]["Info"]["SelectedPrestigeGameMode"] = json!("pve");
        let p = prestige_overview(&raw, Some(6)).unwrap();
        assert_eq!(p.claims.len(), 2);
        assert_eq!((p.claims[0].stage, p.claims[0].recorded_at), (1, Some(1772241600)));
        assert_eq!((p.claims[1].stage, p.claims[1].recorded_at), (6, Some(1780257600)));
        assert_eq!(p.unknown_records, 2);
        assert_eq!(p.selected_mode.as_deref(), Some("pve"));
        assert_eq!(p.levels.regular, Some(1));
    }

    #[test]
    fn missing_or_wrong_typed_prestige_data_is_not_silently_treated_as_empty() {
        let mut raw = profile("5.0.0");
        raw["characters"]["pmc"].as_object_mut().unwrap().remove("Prestige");
        assert!(prestige_overview(&raw, None).is_err());
        raw["characters"]["pmc"]["Prestige"] = json!([]);
        assert!(prestige_overview(&raw, None).is_err());
        raw["characters"]["pmc"]["Prestige"] = json!({});
        raw["characters"]["pmc"]["Info"] = json!({});
        let p = prestige_overview(&raw, None).unwrap();
        assert_eq!(p.levels, PrestigeLevels { regular: None, pve: None });
        assert_eq!(p.selected_mode, None);
        raw["characters"]["pmc"]["Prestige"][PRESTIGE_IDS[2]] = json!("bad-stamp");
        assert_eq!(prestige_overview(&raw, None).unwrap().claims[0].recorded_at, None);
    }

    #[test]
    fn old_versions_are_unsupported_even_without_new_fields() {
        let raw = json!({ "spt": { "version": "4.1.6" }, "characters": { "pmc": {} } });
        let p = prestige_overview(&raw, Some(6)).unwrap();
        assert!(!p.supported);
        assert_eq!((p.prestige_level, p.prestige_max), (None, None));
        assert!(!flea_overview(&raw, &HashMap::new()).unwrap().supported);
    }

    #[test]
    fn flea_zero_records_keep_missing_totals_null_instead_of_inventing_zero() {
        let f = flea_overview(&profile("5.0.0"), &HashMap::new()).unwrap();
        assert!(f.supported);
        assert_eq!(f.rating, Some(0.2));
        assert_eq!(f.is_rating_growing, Some(true));
        assert_eq!(f.offers.len(), 0);
        assert_eq!(f.sell_sum, None);
        assert_eq!(f.not_sell_sum, None);
    }

    #[test]
    fn flea_lists_real_offers_resolves_root_item_and_keeps_unknown_rows_visible() {
        let mut raw = profile("5.0.0");
        raw["characters"]["pmc"]["RagfairInfo"] = json!({
            "rating": 1.47, "isRatingGrowing": false, "sellSum": 1286500.0,
            "notSellSum": 0, "offers": [
                { "_id": "o1", "root": "r1", "summaryCost": 68000, "requirementsCost": 1, "quantity": 1,
                  "items": [ { "_id": "child", "_tpl": "not-the-root" }, { "_id": "r1", "_tpl": "tpl1" } ] },
                { "_id": "o2", "summaryCost": null, "requirementsCost": 42500, "quantity": 2,
                  "items": [ { "_id": "r2", "_tpl": "tpl2" } ] },
                "broken-row"
            ]
        });
        let mut names = HashMap::new();
        names.insert("tpl1".to_string(), "示名字".to_string());
        let f = flea_overview(&raw, &names).unwrap();
        assert_eq!(f.sell_sum, Some(1286500.0));
        assert_eq!(f.not_sell_sum, Some(0.0));
        assert_eq!(f.is_rating_growing, Some(false));
        assert_eq!(f.offers.len(), 3);
        assert_eq!(f.offers[0].id, "o1");
        assert_eq!(f.offers[0].name.as_deref(), Some("示名字"));
        assert_eq!(f.offers[0].price, Some(68000.0));
        assert_eq!(f.offers[1].id, "o2");
        assert_eq!(f.offers[1].name, None);
        assert_eq!(f.offers[1].price, Some(42500.0));
        assert_eq!(f.offers[1].quantity, Some(2.0));
        assert_eq!(f.offers[2].id, "#3");
        assert_eq!(f.offers[2].price, None);
        let wire = serde_json::to_value(&f.offers[0]).unwrap();
        assert!(wire.get("tpl").is_none());
        assert_eq!(wire["name"], "示名字");
    }

    #[test]
    fn flea_missing_ledger_is_an_error_but_missing_scalar_fields_are_unknown() {
        let mut raw = profile("5.0.0");
        raw["characters"]["pmc"]["RagfairInfo"] = json!({});
        let f = flea_overview(&raw, &HashMap::new()).unwrap();
        assert_eq!((f.rating, f.is_rating_growing, f.sell_sum), (None, None, None));
        assert!(f.offers.is_empty());
        raw["characters"]["pmc"]["RagfairInfo"] = json!({ "offers": {} });
        assert!(flea_overview(&raw, &HashMap::new()).is_err());
        raw["characters"]["pmc"].as_object_mut().unwrap().remove("RagfairInfo");
        assert!(flea_overview(&raw, &HashMap::new()).is_err());
    }

    fn editable_profile() -> Value {
        let mut raw = profile("5.0.0");
        raw["characters"]["pmc"]["Info"]["PrestigeLevel"] = json!(0);
        raw["characters"]["pmc"]["Info"]["Nickname"] = json!("keep-me");
        raw["characters"]["pmc"]["Prestige"][PRESTIGE_IDS[0]] = json!(1772241600_i64);
        raw["characters"]["scav"] = json!({ "Info": { "PrestigeLevel": 5, "Nickname": "scav-untouched" }, "Inventory": { "items": [1, 2, 3] } });
        raw["otherTopLevel"] = json!({ "nullable": null, "fraction": 1.25, "text": "原样" });
        raw
    }

    #[test]
    fn overview_reports_level_and_unknown_max_only_when_both_are_safe_to_read() {
        let raw = editable_profile();
        let p = prestige_overview(&raw, Some(6)).unwrap();
        assert_eq!(p.prestige_level, Some(0));
        assert_eq!(p.prestige_max, Some(6));
        assert_eq!(p.claims.len(), 1, "等级编辑不抹掉原有晋升记录");
        assert_eq!(prestige_overview(&raw, Some(0)).unwrap().prestige_max, None);
        assert_eq!(prestige_overview(&raw, Some(-1)).unwrap().prestige_max, None);
        for bad in [json!("0"), json!(0.0), json!(-1), json!(null), json!(true), json!([0])] {
            let mut raw = editable_profile();
            raw["characters"]["pmc"]["Info"]["PrestigeLevel"] = bad;
            let p = prestige_overview(&raw, Some(6)).unwrap();
            assert_eq!(p.prestige_level, None, "非法当前值不猜成 0，也不编辑");
        }
    }

    #[test]
    fn narrow_write_changes_only_pmc_level_and_preserves_every_other_value() {
        for (before, after) in [(0, 6), (0, 1), (6, 0), (3, 2)] {
            let mut original = editable_profile();
            original["characters"]["pmc"]["Info"]["PrestigeLevel"] = json!(before);
            let mut expected = original.clone();
            expected["characters"]["pmc"]["Info"]["PrestigeLevel"] = json!(after);
            let mut raw = original.clone();
            assert_eq!(apply_prestige_level(&mut raw, before, after, 6).unwrap(), after);
            assert_eq!(raw, expected, "只允许 PMC.Info.PrestigeLevel 一个叶子改变");
            assert_eq!(raw["characters"]["scav"], original["characters"]["scav"]);
            assert_eq!(raw["characters"]["pmc"]["Prestige"], original["characters"]["pmc"]["Prestige"]);
            assert_eq!(raw["otherTopLevel"], original["otherTopLevel"]);
        }
    }

    #[test]
    fn narrow_write_rejects_stale_invalid_or_noop_requests_before_mutation() {
        let cases = [
            (1, 2, 6, "已变为 0"),
            (0, 0, 6, "无需保存"),
            (0, -1, 6, "只能在 0 到 6"),
            (0, 7, 6, "只能在 0 到 6"),
            (0, 1, 0, "有效的转生等级上限"),
            (0, 1, -3, "有效的转生等级上限"),
        ];
        for (expected, target, max, hint) in cases {
            let mut raw = editable_profile();
            let before = raw.clone();
            let err = apply_prestige_level(&mut raw, expected, target, max).unwrap_err();
            assert!(err.contains(hint), "错误提示应说明实际原因：{err}");
            assert_eq!(raw, before, "拒绝时连内存副本也不得改动");
        }
    }

    #[test]
    fn narrow_write_refuses_old_versions_missing_or_out_of_range_stored_values() {
        let mut old = editable_profile();
        old["spt"]["version"] = json!("4.1.6");
        let before = old.clone();
        assert!(apply_prestige_level(&mut old, 0, 1, 6).unwrap_err().contains("版本不支持"));
        assert_eq!(old, before);

        let mut missing = editable_profile();
        missing["characters"]["pmc"]["Info"].as_object_mut().unwrap().remove("PrestigeLevel");
        let before = missing.clone();
        assert!(apply_prestige_level(&mut missing, 0, 1, 6).unwrap_err().contains("缺失或不是整数"));
        assert_eq!(missing, before, "缺字段不通过新建字段来迁移");

        for bad in [json!("0"), json!(0.0), json!(-1), json!(7), json!(null)] {
            let mut raw = editable_profile();
            raw["characters"]["pmc"]["Info"]["PrestigeLevel"] = bad;
            let before = raw.clone();
            assert!(apply_prestige_level(&mut raw, 0, 1, 6).is_err());
            assert_eq!(raw, before, "异常当前值不覆盖、不规范化");
        }
    }

    #[test]
    fn narrow_write_wire_shape_and_checked_max_are_explicit() {
        let saved = PrestigeLevelSaved {
            level: 2,
            backup_path: "backups/example.json".into(),
            overview: prestige_overview(&editable_profile(), Some(6)).unwrap(),
        };
        let wire = serde_json::to_value(saved).unwrap();
        assert_eq!(wire["level"], 2);
        assert_eq!(wire["backupPath"], "backups/example.json");
        assert_eq!(wire["overview"]["prestigeLevel"], 0);
        assert_eq!(wire["overview"]["prestigeMax"], 6);
        assert_eq!(wire["overview"]["claims"][0]["recordedAt"], 1772241600_i64);

        assert_eq!(crate::character::prestige_max_from_text(r#"{"elements":[{},{}]}"#), Some(2));
        for bad in ["", "{}", r#"{"elements":[]}"#, r#"{"elements":{}}"#, "not json"] {
            assert_eq!(crate::character::prestige_max_from_text(bad), None, "{bad}");
        }
    }
}
