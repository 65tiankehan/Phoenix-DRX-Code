//! 商人页（04-traders）数据服务 —— 读全量 / 写回。
//!
//! 数据口径（对照参考编辑器 ProfileSaver.cs / CharacterTraderStanding.cs /
//! CharacterTraderStandingExtended.cs / TraderBase.cs）：
//! - 档案 TradersInfo：逐商人四字段 loyaltyLevel(int) / salesSum(long) /
//!   standing(float) / unlocked(bool)；
//! - 商人信息 base.json（<database>/traders/<id>/base.json）：仅四字段
//!   _id / avatar / nickname / loyaltyLevels，其中 loyaltyLevels 为数组，
//!   段数即商人等级上限；
//! - 写回：只写四字段到原 token（档案里没有的商人条目不新建）；
//!   standing 四舍五入 2 位；RagfairInfo.rating 同 round 2；
//! - Fence 同步：PMC 写 Fence（579dc571d53a0658a154fbec）好感时，
//!   scav.TradersInfo 同 ID 仅同步 standing（不同步等级/销售额），
//!   对齐参考 CharacterTraderStandingExtended.Standing setter；
//! - 跳蚤市场仅编辑 rating 一项。
//! 写回铁律：先备份，后定点替换。

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::AppHandle;

use crate::adapter::traders_wire::{pmc_traders, ragfair_rating, trader_base};
use crate::backup::backup_before_write;
use crate::character::database_dir;
use crate::character::spt_data_dir;
use crate::profile::{is_safe_id, profiles_dir, SaveResult};

/// Fence 商人 ID（SPT 源码 Traders 枚举实证）
const FENCE_ID: &str = "579dc571d53a0658a154fbec";

// ———————— 类型 ————————

/// base.json 单等级段下限（前端联动口径：升级补下限 / 手改反推等级）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TraderLevel {
    pub min_sales_sum: f64,
    pub min_standing: f64,
}

/// 商人行：档案四字段 + base.json 派生信息
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TraderRow {
    pub id: String,
    /// 当前语言的显示名；SPT 5 新商人取全局语言包，缺失时回退公开名称
    pub nickname: String,
    /// 英文显示名，供原版商人格副标题使用；不暴露内部标识
    pub english_name: String,
    /// 头像：`images/trader/avatar/<avatarId>.png` 的 data URL；无图时为 None
    /// （真档实测 12 个商人 11 个有图，Storyteller 在 4.1.6 里没有头像文件）
    pub avatar: Option<String>,
    pub loyalty_level: i64,
    pub sales_sum: i64,
    pub standing: f64,
    pub unlocked: bool,
    /// 等级上限 = max(base.loyaltyLevels 段数, 当前等级, 1)
    pub max_level: i64,
    /// 各等级段下限（base.json 缺失为空，前端联动退化为保持当前值）
    pub levels: Vec<TraderLevel>,
}

/// 跳蚤市场行（仅评分）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RagfairRow {
    pub rating: f64,
}

/// 商人页全量数据
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TradersData {
    pub traders: Vec<TraderRow>,
    pub ragfair: RagfairRow,
}

/// 商人写回行（四字段）
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TraderSaveRow {
    pub id: String,
    pub loyalty_level: i64,
    pub sales_sum: i64,
    pub standing: f64,
    pub unlocked: bool,
}

/// 商人页写回载荷
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TradersSaveData {
    pub traders: Vec<TraderSaveRow>,
    pub ragfair: f64,
}

// ———————— helpers ————————

/// 四舍五入 2 位（对齐参考 Math.Round(x, 2)）
fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

/// 手写 base64（标准表 + 补位）—— 只为一个 128×128 PNG 引入 crate 不值当
pub(crate) fn base64_encode(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((bytes.len() + 2) / 3 * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(T[((n >> 18) & 63) as usize] as char);
        out.push(T[((n >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(T[((n >> 6) & 63) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(T[(n & 63) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// 头像文件的落点：节日版优先，缺图回落普通版。
///
/// `root` 是 SPT 数据目录，`stem` 是 base.json `avatar` 字段的文件主名
/// （形如 `59b91ca086f77469a81232e4`，不是商人 `_id`）。
fn pick_avatar_path(root: &str, stem: &str, festive: bool) -> PathBuf {
    let base = Path::new(root).join("images").join("trader");
    if festive {
        let halloween = base.join("halloween").join(format!("{}.png", stem));
        if halloween.is_file() {
            return halloween;
        }
    }
    base.join("avatar").join(format!("{}.png", stem))
}

/// 头像 data URL：`<SPT_Data>/images/trader/avatar/<avatarId>.png`，
/// 节日外观开启且存在 `images/trader/halloween/<avatarId>.png` 时用节日版。
/// 注意文件名来自 base.json 的 `avatar` 字段（形如 `/files/trader/avatar/59b91ca0….jpg`），
/// **不是商人 `_id`**；磁盘上同名文件是 PNG，所以取 stem 后拼 `.png`。
fn avatar_data_url(app: &AppHandle, avatar_field: Option<&str>, festive: bool) -> Option<String> {
    let field = avatar_field?.trim();
    if field.is_empty() {
        return None;
    }
    let stem = Path::new(field)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())?;
    if !stem.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    let root = spt_data_dir(app)?;
    let bytes = fs::read(pick_avatar_path(&root, &stem, festive)).ok()?;
    Some(format!("data:image/png;base64,{}", base64_encode(&bytes)))
}

/// 商人基础信息：<database>/traders/<id>/base.json 的 nickname、等级段数
/// 与各段下限（前端联动口径）；缺失回退空名 + 当前等级 + 空段表。
fn base_info(
    app: &AppHandle,
    trader_id: &str,
    current_level: i64,
    festive: bool,
    names: &HashMap<String, String>,
    english_names: &HashMap<String, String>,
) -> (String, String, i64, Vec<TraderLevel>, Option<String>) {
    let Some(dir) = database_dir(app) else {
        return (
            String::new(),
            String::new(),
            current_level.max(1),
            Vec::new(),
            None,
        );
    };
    let path = Path::new(&dir)
        .join("traders")
        .join(trader_id)
        .join("base.json");
    let Ok(txt) = fs::read_to_string(path) else {
        return (
            String::new(),
            String::new(),
            current_level.max(1),
            Vec::new(),
            None,
        );
    };
    let Ok(base) = serde_json::from_str::<Value>(&txt) else {
        return (
            String::new(),
            String::new(),
            current_level.max(1),
            Vec::new(),
            None,
        );
    };
    let parsed = trader_base(&base);
    let nickname = readable_trader_name(trader_id, &base, names, &parsed.nickname);
    let english_name = readable_trader_name(trader_id, &base, english_names, &parsed.nickname);
    let avatar = avatar_data_url(app, parsed.avatar.as_deref(), festive);
    let max_level = (parsed.levels.len() as i64).max(current_level).max(1);
    let levels = parsed
        .levels
        .into_iter()
        .map(|seg| TraderLevel {
            min_sales_sum: seg.min_sales_sum,
            min_standing: seg.min_standing,
        })
        .collect();
    (nickname, english_name, max_level, levels, avatar)
}

/// SPT 5 的新商人把本地化显示名放在全局语言包的 `"<id> Nickname"`；
/// 旧商人保留 base.json 的稳定昵称。少数新角色暂无语言词条，读取
/// base.json 的名称/所在地，避免把 `trader_player` 等内部标识展示给玩家。
fn readable_trader_name(
    trader_id: &str,
    base: &Value,
    names: &HashMap<String, String>,
    raw_nickname: &str,
) -> String {
    if let Some(name) = names.get(trader_id).map(|s| s.trim()).filter(|s| !s.is_empty()) {
        return name.to_string();
    }
    let public_nickname = raw_nickname.trim();
    if !public_nickname.is_empty() && !public_nickname.starts_with("trader_") {
        return public_nickname.to_string();
    }
    ["location", "name", "surname"]
        .iter()
        .filter_map(|field| base.get(*field)?.as_str().map(str::trim))
        .find(|s| !s.is_empty() && !s.starts_with("trader_") && !s.starts_with('<'))
        .unwrap_or("")
        .to_string()
}

/// 当前游戏语言的商人昵称表（只收 `"<id> Nickname"`）；语言包缺失英文项时回退英文。
fn trader_locale_names(app: &AppHandle, language: &str) -> HashMap<String, String> {
    let mut names = HashMap::new();
    let Some(dir) = database_dir(app) else {
        return names;
    };
    let base = Path::new(&dir).join("locales").join("global");
    for lang in [language, "en"] {
        let Ok(Value::Object(map)) = serde_json::from_str::<Value>(
            &fs::read_to_string(base.join(format!("{}.json", lang))).unwrap_or_default(),
        ) else {
            continue;
        };
        for (key, value) in map {
            let Some(trader_id) = key.strip_suffix(" Nickname") else {
                continue;
            };
            let Some(name) = value.as_str().map(str::trim).filter(|s| !s.is_empty()) else {
                continue;
            };
            names
                .entry(trader_id.to_string())
                .or_insert_with(|| name.to_string());
        }
    }
    names
}

// ———————— 读 / 写 ————————

/// 商人页全量数据（PMC 侧 + 跳蚤评分）；档案缺失或不可读时为 None
pub fn load_traders(app: &AppHandle, id: &str) -> Option<TradersData> {
    if !is_safe_id(id) {
        return None;
    }
    let dir = profiles_dir(app)?;
    let raw: Value =
        serde_json::from_str(&fs::read_to_string(Path::new(&dir).join(format!("{}.json", id))).ok()?)
            .ok()?;
    let festive = crate::settings::get(app).festive_avatars;
    let language = crate::server::data_language(app, Some(&raw));
    let names = trader_locale_names(app, &language);
    let english_names = trader_locale_names(app, "en");

    let mut traders = Vec::new();
    for info in pmc_traders(&raw) {
            let level = info.loyalty_level;
            let (nickname, english_name, max_level, levels, avatar) =
                base_info(app, &info.id, level, festive, &names, &english_names);
            traders.push(TraderRow {
                id: info.id,
                nickname,
                english_name,
                avatar,
                loyalty_level: level,
                sales_sum: info.sales_sum,
                standing: info.standing,
                unlocked: info.unlocked,
                max_level,
                levels,
            });
    }

    let ragfair_rating = ragfair_rating(&raw).unwrap_or(0.0);

    Some(TradersData {
        traders,
        ragfair: RagfairRow {
            rating: ragfair_rating,
        },
    })
}

fn put_int_if_changed(field: &mut Value, wanted: i64) -> bool {
    if field.as_f64().map(|v| v as i64) == Some(wanted) {
        return false;
    }
    *field = Value::from(wanted);
    true
}

fn put_f64_if_changed(field: &mut Value, wanted: f64) -> bool {
    if field.as_f64().map(round2) == Some(wanted) {
        return false;
    }
    *field = Value::from(wanted);
    true
}

/// 商人页写回：只写已有 token/字段；同值保存零备份零重写，Fence 同步 scav standing。
pub fn save_traders(app: &AppHandle, id: &str, data: &TradersSaveData) -> Result<SaveResult, String> {
    if !is_safe_id(id) {
        return Err(format!("Invalid profile id: {}", id));
    }
    let dir = profiles_dir(app).ok_or_else(|| "未选择 SPT 服务器".to_string())?;
    let path = Path::new(&dir).join(format!("{}.json", id));
    let txt = fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let raw: Value = serde_json::from_str(&txt).map_err(|e| e.to_string())?;
    let mut updated = raw.clone();

    for row in &data.traders {
        // PMC 侧：仅写已有 token 的四字段
        let Some(trader) = updated.pointer_mut(&format!("/characters/pmc/TradersInfo/{}", row.id))
        else {
            continue;
        };
        let Some(trader) = trader.as_object_mut() else { continue };
        if let Some(v) = trader.get_mut("loyaltyLevel") {
            put_int_if_changed(v, row.loyalty_level);
        }
        if let Some(v) = trader.get_mut("salesSum") {
            put_int_if_changed(v, row.sales_sum);
        }
        if let Some(v) = trader.get_mut("standing") {
            put_f64_if_changed(v, round2(row.standing));
        }
        if let Some(v) = trader.get_mut("unlocked") {
            if v.as_bool() != Some(row.unlocked) {
                *v = Value::from(row.unlocked);
            }
        }

        // Fence 同步：scav.TradersInfo 同 ID 仅同步 standing
        if row.id == FENCE_ID {
            if let Some(scav_trader) =
                updated.pointer_mut(&format!("/characters/scav/TradersInfo/{}", row.id))
            {
                if let Some(v) = scav_trader.get_mut("standing") {
                    put_f64_if_changed(v, round2(row.standing));
                }
            }
        }
    }

    // 跳蚤评分：仅写已有 RagfairInfo.rating
    if let Some(rating) = updated.pointer_mut("/characters/pmc/RagfairInfo/rating") {
        put_f64_if_changed(rating, round2(data.ragfair));
    }

    if updated == raw {
        return Ok(SaveResult { backup_path: None });
    }

    let backup_path = backup_before_write(app, &path)?;
    let out = serde_json::to_string(&updated).map_err(|e| e.to_string())?;
    crate::atomic::write_atomic(&path, out).map_err(|e| e.to_string())?;
    Ok(SaveResult {
        backup_path: backup_path.map(|p| p.to_string_lossy().to_string()),
    })
}

/// “全部拉满”的助手口径，与商人页 `onMaxAll` 一致：
/// 逐商人升到自身 base.json 声明的最高等级（绝不写死 4），按最高等级段补足销售额/好感下限，
/// 已有更高数值不降；单级/缺等级段的商人无法补门槛，保留原值，但仍放行解锁。
/// 写回仍由 `save_traders` 定点更新四字段并 round2 好感，因此不会覆盖未知字段。
pub(crate) fn maxed_trader_row(row: &TraderRow) -> TraderSaveRow {
    let target_level = row.max_level.max(1);
    let (sales_sum, standing) = row
        .levels
        .get((target_level - 1) as usize)
        .map(|seg| {
            (
                seg.min_sales_sum.max(row.sales_sum as f64).round() as i64,
                seg.min_standing.max(row.standing),
            )
        })
        .unwrap_or((row.sales_sum, row.standing));
    TraderSaveRow {
        id: row.id.clone(),
        loyalty_level: target_level,
        sales_sum,
        standing,
        unlocked: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::PathBuf;

    fn trader_for_max(level: i64, sales: i64, standing: f64, max_level: i64, levels: Vec<TraderLevel>, unlocked: bool) -> TraderRow {
        TraderRow {
            id: "test-trader".into(),
            nickname: String::new(),
            english_name: String::new(),
            avatar: None,
            loyalty_level: level,
            sales_sum: sales,
            standing,
            unlocked,
            max_level,
            levels,
        }
    }

    #[test]
    fn assistant_max_all_uses_each_traders_top_level_and_thresholds() {
        let levels = vec![
            TraderLevel { min_sales_sum: 0.0, min_standing: 0.0 },
            TraderLevel { min_sales_sum: 500_000.0, min_standing: 2.0 },
            TraderLevel { min_sales_sum: 1_200_000.0, min_standing: 4.0 },
            TraderLevel { min_sales_sum: 2_500_000.0, min_standing: 6.0 },
        ];
        // 三级商人的上限是 base 段数 4，不是固定 4 级也不是一律 1 级：门槛取第 4 段。
        let low = trader_for_max(2, 750_000, 0.25, 4, levels.clone(), false);
        let out = maxed_trader_row(&low);
        assert_eq!(out.loyalty_level, 4);
        assert_eq!(out.sales_sum, 2_500_000, "低于门槛要补到 minSalesSum");
        assert_eq!(round2(out.standing), 6.0, "好感补到该段 minStanding");
        assert!(out.unlocked, "助手全拉满必须解锁");

        // 已有更高数值不降；上限只有 1 的商人也应解锁（对应页面 onMaxAll 的显式放行）。
        let high = trader_for_max(3, 9_000_000, 8.75, 3, levels, true);
        let out = maxed_trader_row(&high);
        assert_eq!(out.loyalty_level, 3, "按商人自身 max_level，不越级");
        assert_eq!(out.sales_sum, 9_000_000);
        assert_eq!(out.standing, 8.75);
        let single = trader_for_max(1, 12_345, 0.5, 1, Vec::new(), false);
        let out = maxed_trader_row(&single);
        assert_eq!(out.loyalty_level, 1);
        assert_eq!(out.sales_sum, 12_345, "无等级段时保留现有销售额");
        assert_eq!(out.standing, 0.5, "无等级段时保留现有好感");
        assert!(out.unlocked);
    }

    fn temp_root(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("phx-avatar-{}-{}", tag, std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("images").join("trader").join("avatar")).unwrap();
        fs::create_dir_all(dir.join("images").join("trader").join("halloween")).unwrap();
        dir
    }

    #[test]
    fn festive_avatar_wins_when_file_exists() {
        let root = temp_root("on");
        let stem = "59b91ca086f77469a81232e4";
        crate::atomic::write_atomic(root.join("images/trader/avatar").join(format!("{}.png", stem)), b"a").unwrap();
        crate::atomic::write_atomic(
            root.join("images/trader/halloween")
                .join(format!("{}.png", stem)),
            b"h",
        )
        .unwrap();
        let picked = pick_avatar_path(root.to_str().unwrap(), stem, true);
        assert!(picked.to_string_lossy().contains("halloween"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn festive_flag_falls_back_when_no_halloween_file() {
        let root = temp_root("fallback");
        let stem = "5c06531a86f7746319710e1b";
        crate::atomic::write_atomic(root.join("images/trader/avatar").join(format!("{}.png", stem)), b"a").unwrap();
        let picked = pick_avatar_path(root.to_str().unwrap(), stem, true);
        assert!(picked.to_string_lossy().contains("avatar"));
        assert!(!picked.to_string_lossy().contains("halloween"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn festive_off_always_uses_avatar_dir() {
        let root = temp_root("off");
        let stem = "59b91ca086f77469a81232e4";
        crate::atomic::write_atomic(root.join("images/trader/avatar").join(format!("{}.png", stem)), b"a").unwrap();
        crate::atomic::write_atomic(
            root.join("images/trader/halloween")
                .join(format!("{}.png", stem)),
            b"h",
        )
        .unwrap();
        let picked = pick_avatar_path(root.to_str().unwrap(), stem, false);
        assert!(picked.to_string_lossy().contains("avatar"));
        assert!(!picked.to_string_lossy().contains("halloween"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn trader_names_prefer_localized_nickname_and_never_leak_internal_keys() {
        let mut names = HashMap::new();
        names.insert("688246518448b05efd61d461".to_string(), "Kerman".to_string());
        let base = json!({ "nickname": "trader_kerman", "location": "" });
        assert_eq!(
            readable_trader_name("688246518448b05efd61d461", &base, &names, "trader_kerman"),
            "Kerman"
        );
        let player = json!({ "nickname": "trader_player", "location": "Player Trader" });
        assert_eq!(
            readable_trader_name("67f7af56c117b6140af2a607", &player, &names, "trader_player"),
            "Player Trader"
        );
        assert_eq!(
            readable_trader_name("legacy", &json!({}), &names, "Prapor"),
            "Prapor"
        );
        let hidden = json!({ "nickname": "trader_story", "location": "" });
        assert!(readable_trader_name("story", &hidden, &names, "trader_story").is_empty());
    }

    #[test]
    fn same_projected_trader_values_do_not_rewrite_or_round_untouched_numbers() {
        let mut trader = json!({
            "loyaltyLevel": 2.9, "salesSum": 123.8, "standing": 1.2300000000000002,
            "unlocked": true, "nextResupply": 99, "extra": {"keep": [1, 2, 3]}
        });
        let before = trader.clone();
        assert!(!put_int_if_changed(&mut trader["loyaltyLevel"], 2));
        assert!(!put_int_if_changed(&mut trader["salesSum"], 123));
        assert!(!put_f64_if_changed(&mut trader["standing"], round2(1.2300000000000002)));
        assert_eq!(trader, before, "同值保存保留原始数字投影与未知字段");

        assert!(put_f64_if_changed(&mut trader["standing"], round2(1.236)));
        assert_eq!(trader["standing"], json!(1.24));
        assert_eq!(trader["loyaltyLevel"], json!(2.9));
        assert_eq!(trader["nextResupply"], json!(99));
        assert_eq!(trader["extra"], before["extra"]);
    }
}
