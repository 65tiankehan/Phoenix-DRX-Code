//! SPT 5 扩展商店与外观内容中心。
//!
//! 数据只来自当前服务器的 `SPT_Data/database/shop/content.json`、`globals.json` 与
//! 当前存档；4.x 存档明确返回不支持，不写任何字段。本模块不联网、不发起真实购买。
//! 可写项只有塔币、永久外观/语音/藏身处风格的拥有记录；仓库扩容只读。
//! 每个写操作先备份，再用 `atomic::write_atomic` 替换并回读验证。

use serde::Serialize;
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::Mutex;
use tauri::{AppHandle, Manager};

use crate::backup::backup_before_write;
use crate::character::database_dir;
use crate::profile::{get_current_profile_id, profiles_dir};

const MAX_BALANCE: i64 = 2_147_483_647;
static EXPANSION_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ExpansionPiece {
    pub id: String,
    pub name: String,
    pub owned: bool,
    pub editable: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ExpansionOffer {
    pub id: String,
    pub category: String,
    pub name: String,
    pub description: String,
    pub price: i64,
    pub owned: bool,
    pub editable: bool,
    pub removable: bool,
    pub owned_units: u32,
    pub total_units: u32,
    pub rows_count: Option<u32>,
    pub art: Option<String>,
    pub pieces: Vec<ExpansionPiece>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExpansionOverview {
    pub supported: bool,
    pub version: String,
    pub locale: String,
    pub reason: Option<String>,
    pub balance: Option<i64>,
    pub balance_max: i64,
    pub stash_rows: Option<u32>,
    pub stash_max_rows: Option<u32>,
    pub offers: Vec<ExpansionOffer>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExpansionWriteResult {
    pub changed: bool,
    pub backup_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
enum Deliverable {
    Unlock { id: String, kind: String },
    Rows(u32),
}

impl Deliverable {
    fn unlock_id(&self) -> Option<&str> {
        match self {
            Self::Unlock { id, .. } => Some(id),
            Self::Rows(_) => None,
        }
    }
}

fn object<'a>(value: &'a Value, what: &str) -> Result<&'a Map<String, Value>, String> {
    value
        .as_object()
        .ok_or_else(|| format!("{what}不是对象，无法读取"))
}

fn array<'a>(value: &'a Value, what: &str) -> Result<&'a Vec<Value>, String> {
    value
        .as_array()
        .ok_or_else(|| format!("{what}不是数组，无法读取"))
}

/// 服务器是否声明为 SPT 5；只认显式的 5.x 标签，缺失或 4.x 一律不启用本页写入。
fn is_spt5(raw: &Value) -> bool {
    let Some(v) = raw.pointer("/spt/version").and_then(Value::as_str) else {
        return false;
    };
    let v = v.trim().trim_start_matches(['v', 'V']);
    v.split(['.', ' ', '-']).next().and_then(|s| s.parse::<u32>().ok()) == Some(5)
}

fn version_label(raw: &Value) -> String {
    raw.pointer("/spt/version")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string()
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

fn localized(locale: &Map<String, Value>, lang: &str, key: &str) -> Option<String> {
    locale
        .get(lang)?
        .as_object()?
        .get(key)?
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.contains("{") && *s != key)
        .map(str::to_string)
}

fn offer_text(
    locale: &Map<String, Value>,
    lang: &str,
    key: Option<&str>,
    fallback: bool,
) -> Option<String> {
    let key = key?.trim();
    if key.is_empty() {
        return None;
    }
    let mut order = vec![lang];
    if fallback {
        for l in ["en", "ch"] {
            if !order.contains(&l) {
                order.push(l);
            }
        }
    }
    order.into_iter().find_map(|l| localized(locale, l, key))
}

fn collect_deliverables(
    id: &str,
    by_id: &HashMap<&str, &Value>,
    visited_offers: &mut HashSet<String>,
    out: &mut Vec<Deliverable>,
) -> Result<(), String> {
    if !visited_offers.insert(id.to_string()) {
        return Ok(());
    }
    let offer = by_id
        .get(id)
        .ok_or_else(|| format!("扩展商店条目缺少定义：{id}"))?;
    let items = offer
        .get("items")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("扩展商店条目 {id} 缺少物品清单"))?;
    for item in items {
        let obj = item
            .as_object()
            .ok_or_else(|| format!("扩展商店条目 {id} 含有无效物品"))?;
        if let Some(child) = obj.get("id").and_then(Value::as_str) {
            if by_id.contains_key(child) {
                collect_deliverables(child, by_id, visited_offers, out)?;
                continue;
            }
        }
        match obj.get("type").and_then(Value::as_str) {
            Some("CUSTOMIZATION") => {
                let cid = obj
                    .get("customizationId")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| format!("扩展条目 {id} 的外观缺少编号"))?;
                let kind = obj
                    .get("customizationType")
                    .and_then(Value::as_str)
                    .unwrap_or("suite");
                let d = Deliverable::Unlock {
                    id: cid.to_string(),
                    kind: kind.to_string(),
                };
                if !out.contains(&d) {
                    out.push(d);
                }
            }
            Some("STASH_ROWS") => {
                let rows = obj
                    .get("rowsCount")
                    .and_then(Value::as_u64)
                    .filter(|n| *n > 0 && *n <= 80)
                    .ok_or_else(|| format!("扩展条目 {id} 的仓库行数无效"))? as u32;
                let d = Deliverable::Rows(rows);
                if !out.contains(&d) {
                    out.push(d);
                }
            }
            _ => return Err(format!("扩展条目 {id} 含有不受支持的奖励类型")),
        }
    }
    Ok(())
}

#[derive(Debug, Clone)]
struct PieceInfo {
    cid: String,
    offer_id: String,
    name_key: Option<String>,
    kind: String,
}

/// 外观权益按商品引用顺序展开；每项权益记录自己所属的直接子商品，
/// 这样单独开关时可以只写对应的子商品购买记录和外观解锁。
fn collect_piece_infos(
    id: &str,
    by_id: &HashMap<&str, &Value>,
    visited: &mut HashSet<String>,
    out: &mut Vec<PieceInfo>,
) -> Result<(), String> {
    if !visited.insert(id.to_string()) {
        return Ok(());
    }
    let offer = by_id
        .get(id)
        .ok_or_else(|| format!("扩展商店条目缺少定义：{id}"))?;
    let items = offer
        .get("items")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("扩展商店条目 {id} 缺少物品清单"))?;
    for item in items {
        let obj = item
            .as_object()
            .ok_or_else(|| format!("扩展商店条目 {id} 含有无效物品"))?;
        if let Some(child) = obj.get("id").and_then(Value::as_str) {
            if by_id.contains_key(child) {
                collect_piece_infos(child, by_id, visited, out)?;
                continue;
            }
        }
        if obj.get("type").and_then(Value::as_str) == Some("CUSTOMIZATION") {
            let cid = obj
                .get("customizationId")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| format!("扩展条目 {id} 的外观缺少编号"))?
                .to_string();
            if out.iter().any(|p: &PieceInfo| p.cid == cid) {
                continue;
            }
            out.push(PieceInfo {
                cid,
                offer_id: id.to_string(),
                name_key: offer.get("nameKey").and_then(Value::as_str).map(str::to_string),
                kind: obj
                    .get("customizationType")
                    .and_then(Value::as_str)
                    .unwrap_or("suite")
                    .to_string(),
            });
        }
    }
    Ok(())
}

fn piece_infos(content_obj: &Map<String, Value>, offer_id: &str) -> Result<Vec<PieceInfo>, String> {
    let all_offers = content_obj
        .get("offers")
        .and_then(Value::as_array)
        .ok_or("扩展商店数据缺少商品清单")?;
    let mut by_id: HashMap<&str, &Value> = HashMap::new();
    for offer in all_offers {
        if let Some(id) = offer.get("id").and_then(Value::as_str) {
            by_id.insert(id, offer);
        }
    }
    let mut visited = HashSet::new();
    let mut pieces = Vec::new();
    collect_piece_infos(offer_id, &by_id, &mut visited, &mut pieces)?;
    Ok(pieces)
}

fn classify(leaves: &[Deliverable]) -> Option<&'static str> {
    if leaves.is_empty() {
        return None;
    }
    if leaves.iter().all(|d| matches!(d, Deliverable::Rows(_))) {
        return Some("stash");
    }
    let kinds: Vec<&str> = leaves
        .iter()
        .map(|d| match d {
            Deliverable::Unlock { kind, .. } => Some(kind.as_str()),
            Deliverable::Rows(_) => None,
        })
        .collect::<Option<Vec<_>>>()?;
    // 一个藏身处风格是整套售卖的地面、墙面、天花板组合，奖励种类并不相同。
    if kinds.iter().all(|kind| *kind == "suite") {
        Some("outfit")
    } else if kinds.iter().all(|kind| *kind == "voice") {
        Some("voice")
    } else if kinds
        .iter()
        .all(|kind| matches!(*kind, "floor" | "wall" | "ceiling"))
    {
        Some("hideout")
    } else {
        // 混有其他奖励类型的页面不是单一可管理的扩展分类。
        None
    }
}

fn art_from_url(url: &str) -> Option<String> {
    let file = url.split('?').next()?.rsplit('/').next()?;
    let lower = file.to_ascii_lowercase();
    let ok_ext = [".webp", ".png", ".jpg", ".jpeg"].iter().any(|e| lower.ends_with(e));
    if !ok_ext || file.len() > 80 || file.starts_with('.') {
        return None;
    }
    if !file.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b'_') {
        return None;
    }
    Some(file.to_string())
}

fn offer_art(root: &Value) -> Option<String> {
    if let Some(items) = root.get("additionalDemonstrationItems").and_then(Value::as_array) {
        // 优先静态展示图；语音包的演示条目是 Sound，取它的 imageUrl。
        for key in ["url", "imageUrl"] {
            for item in items {
                if let Some(file) = item.get(key).and_then(Value::as_str).and_then(art_from_url) {
                    return Some(file);
                }
            }
        }
    }
    for item in root.get("items").and_then(Value::as_array).into_iter().flatten() {
        for img in item.get("images").and_then(Value::as_array).into_iter().flatten() {
            if let Some(file) = img.get("url").and_then(Value::as_str).and_then(art_from_url) {
                return Some(file);
            }
        }
    }
    None
}

fn purchased_ids(raw: &Value) -> Result<HashSet<String>, String> {
    match raw.get("purchasedShopOffers") {
        None => Ok(HashSet::new()),
        Some(v) => {
            let arr = array(v, "扩展商店购买记录")?;
            arr.iter()
                .map(|x| {
                    x.as_str()
                        .map(str::to_string)
                        .ok_or_else(|| "扩展商店购买记录含有无效条目".to_string())
                })
                .collect()
        }
    }
}

fn unlocked_ids(raw: &Value) -> Result<HashSet<String>, String> {
    match raw.get("customisationUnlocks") {
        None => Ok(HashSet::new()),
        Some(v) => {
            let arr = array(v, "外观解锁记录")?;
            let mut out = HashSet::new();
            for item in arr {
                let obj = item
                    .as_object()
                    .ok_or_else(|| "外观解锁记录含有无效条目".to_string())?;
                if let Some(id) = obj.get("id").and_then(Value::as_str) {
                    out.insert(id.to_string());
                }
            }
            Ok(out)
        }
    }
}

/// 默认、任务或游戏进度给出的外观不是编辑器写入的购买记录，不能当作可收回的权限。
fn natural_ids(raw: &Value) -> Result<HashSet<String>, String> {
    let mut out = HashSet::new();
    if let Some(v) = raw.get("customisationUnlocks") {
        for item in array(v, "外观解锁记录")? {
            let obj = item
                .as_object()
                .ok_or_else(|| "外观解锁记录含有无效条目".to_string())?;
            let natural = obj
                .get("source")
                .and_then(Value::as_str)
                .is_some_and(|source| source != "unlockedInGame");
            if natural {
                if let Some(id) = obj.get("id").and_then(Value::as_str) {
                    out.insert(id.to_string());
                }
            }
        }
    }
    Ok(out)
}

fn read_rows(raw: &Value) -> Result<Option<u32>, String> {
    match raw.get("purchasedShopStashRows") {
        None => Ok(None),
        Some(v) => v
            .as_u64()
            .filter(|n| *n <= 80)
            .map(|n| Some(n as u32))
            .ok_or_else(|| "仓库扩容记录格式异常".to_string()),
    }
}

fn build_overview(
    content: &Value,
    globals: &Value,
    raw: &Value,
    locale_input: &str,
) -> Result<ExpansionOverview, String> {
    let lang = game_locale(locale_input);
    let mut overview = ExpansionOverview {
        supported: false,
        version: version_label(raw),
        locale: locale_input.to_string(),
        reason: None,
        balance: None,
        balance_max: MAX_BALANCE,
        stash_rows: None,
        stash_max_rows: None,
        offers: Vec::new(),
    };
    if !is_spt5(raw) {
        overview.reason = Some("这份存档不是已校准的 SPT 5 版本，扩展中心不会改动它。".into());
        return Ok(overview);
    }
    overview.supported = true;

    let content = object(content, "扩展商店数据")?;
    let locale = content
        .get("locale")
        .and_then(Value::as_object)
        .ok_or("扩展商店数据缺少语言表")?;
    let all_offers = content
        .get("offers")
        .and_then(Value::as_array)
        .ok_or("扩展商店数据缺少商品清单")?;
    let pages = content
        .get("pages")
        .and_then(Value::as_array)
        .ok_or("扩展商店数据缺少页面清单")?;
    let all_prices = content
        .get("prices")
        .and_then(Value::as_array)
        .ok_or("扩展商店数据缺少价格表")?;

    let mut by_id: HashMap<&str, &Value> = HashMap::new();
    for offer in all_offers {
        if let Some(id) = offer.get("id").and_then(Value::as_str) {
            by_id.insert(id, offer);
        }
    }
    let mut prices: HashMap<&str, i64> = HashMap::new();
    for p in all_prices {
        if let (Some(id), Some(amount)) = (
            p.get("id").and_then(Value::as_str),
            p.get("amount").and_then(Value::as_i64),
        ) {
            prices.insert(id, amount);
        }
    }

    let bought = purchased_ids(raw)?;
    let unlocked = unlocked_ids(raw)?;
    let natural = natural_ids(raw)?;
    let rows = read_rows(raw)?;
    let balance = raw
        .pointer("/characters/pmc/TarCoinBalance")
        .and_then(Value::as_i64);
    let max_rows = globals
        .pointer("/config/ExtensionsSettings/MaxStashRows")
        .and_then(Value::as_u64)
        .or_else(|| {
            globals
                .pointer("/config/ExtensionsSettings/maxStashRows")
                .and_then(Value::as_u64)
        })
        .filter(|n| *n > 0 && *n <= 1000)
        .map(|n| n as u32);
    if max_rows.is_none() {
        overview.supported = false;
        overview.reason = Some("这份服务器数据没有仓库扩容上限，暂不显示扩展内容。".into());
        return Ok(overview);
    }
    overview.balance = balance;
    overview.stash_rows = rows;
    overview.stash_max_rows = max_rows;

    let mut seen = HashSet::new();
    // 页面顺序即游戏内商城页签顺序；页面整体只含一类可管理内容时才收录，
    // 因而货币包、通行证、消耗品和混合促销页不会混入。
    for page in pages {
        let Some(blocks) = page.get("blocks").and_then(Value::as_array) else {
            continue;
        };
        if blocks.is_empty() {
            continue;
        }
        let mut page_kind: Option<&'static str> = None;
        let mut classified: Vec<(&str, &'static str, Vec<Deliverable>, u32)> = Vec::new();
        let mut usable_page = true;
        for block in blocks {
            let Some(id) = block.get("offerId").and_then(Value::as_str) else {
                usable_page = false;
                break;
            };
            let Some(root) = by_id.get(id).copied() else {
                usable_page = false;
                break;
            };
            if root.get("purchaseMethod").and_then(Value::as_str) != Some("INTERNAL_CURRENCY") {
                usable_page = false;
                break;
            }
            let mut visited = HashSet::new();
            let mut leaves = Vec::new();
            if collect_deliverables(id, &by_id, &mut visited, &mut leaves).is_err() {
                usable_page = false;
                break;
            }
            let Some(kind) = classify(&leaves) else {
                usable_page = false;
                break;
            };
            if let Some(prev) = page_kind {
                if prev != kind {
                    usable_page = false;
                    break;
                }
            } else {
                page_kind = Some(kind);
            }
            let items_count = block
                .get("itemsCount")
                .and_then(Value::as_u64)
                .unwrap_or(1)
                .max(1) as u32;
            classified.push((id, kind, leaves, items_count));
        }
        let Some(kind) = page_kind else {
            continue;
        };
        if !usable_page {
            continue;
        }
        for (id, _, leaves, items_count) in classified {
            if !seen.insert(id.to_string()) {
                continue;
            }
            let Some(root) = by_id.get(id).copied() else {
                continue;
            };
            let Some(price) = prices.get(id).copied().filter(|p| *p >= 0) else {
                continue;
            };
            let Some(name) = offer_text(
                locale,
                lang,
                root.get("nameKey").and_then(Value::as_str),
                true,
            ) else {
                continue;
            };
            let description = offer_text(
                locale,
                lang,
                root.get("descriptionKey").and_then(Value::as_str),
                true,
            )
            .unwrap_or_default();
            let total_units = leaves.len() as u32;
            let mut pieces = Vec::new();
            let (owned_units, owned, editable, removable, rows_count) = if kind == "stash" {
                let per_copy: u32 = leaves
                    .iter()
                    .filter_map(|d| match d {
                        Deliverable::Rows(n) => Some(*n),
                        _ => None,
                    })
                    .sum();
                let root_items = root
                    .get("items")
                    .and_then(Value::as_array)
                    .map(|a| a.len() as u32)
                    .unwrap_or(1)
                    .max(1);
                let copies = (items_count / root_items).max(1);
                let needed = per_copy.saturating_mul(copies);
                let have = rows.unwrap_or(0);
                let max_rows = max_rows.unwrap_or(0);
                // 与服务器 HasPurchased 一致：可重复购买的扩容包不算拥有；
                // 一次性礼包只有在再加这么多行就会超过上限、已经买不动时才算拥有。
                let countable = root.get("countable").and_then(Value::as_bool).unwrap_or(false);
                let owned = !countable && needed > 0 && have.saturating_add(needed) > max_rows;
                let got = if owned { needed } else { 0 };
                (got, owned, false, false, Some(needed))
            } else {
                let has_root = bought.contains(id);
                let infos = piece_infos(content, id)?;
                for (index, info) in infos.iter().enumerate() {
                    let bought_piece = has_root || bought.contains(info.offer_id.as_str());
                    let unlocked_piece = unlocked.contains(info.cid.as_str());
                    let natural_piece = natural.contains(info.cid.as_str());
                    let is_owned = bought_piece || unlocked_piece;
                    let label = info
                        .name_key
                        .as_deref()
                        .and_then(|key| offer_text(locale, lang, Some(key), true))
                        .unwrap_or_else(|| format!("{name} · {}", index + 1));
                    pieces.push(ExpansionPiece {
                        id: info.cid.clone(),
                        name: label,
                        owned: is_owned,
                        // 游戏默认或进度自然解锁的外观不属于商店写入的拥有记录，不给开关。
                        editable: !is_owned || (bought_piece && !natural_piece),
                    });
                }
                let all = pieces.len() as u32;
                let got = pieces.iter().filter(|p| p.owned).count() as u32;
                let has = has_root || (all > 0 && got == all);
                let removable = has_root || pieces.iter().any(|p| p.owned && p.editable);
                if !pieces.is_empty() {
                    (got, has, true, removable, None)
                } else {
                    // 商店结构异常时仍可由整包拥有记录判定，但不虚构可切换的小项。
                    let all = leaves.len() as u32;
                    let got = if has_root { all } else { 0 };
                    (got, has_root, true, has_root, None)
                }
            };
            overview.offers.push(ExpansionOffer {
                id: id.to_string(),
                category: kind.to_string(),
                name,
                description,
                price,
                owned,
                editable,
                removable,
                owned_units,
                total_units,
                rows_count,
                art: offer_art(root),
                pieces,
            });
        }
    }
    Ok(overview)
}

fn unsupported(raw: &Value, locale_input: &str) -> ExpansionOverview {
    ExpansionOverview {
        supported: false,
        version: version_label(raw),
        locale: locale_input.to_string(),
        reason: Some("这份存档不是已校准的 SPT 5 版本，扩展中心不会改动它。".into()),
        balance: None,
        balance_max: MAX_BALANCE,
        stash_rows: None,
        stash_max_rows: None,
        offers: Vec::new(),
    }
}

fn storefront_kind(content: &Value, wanted: &str) -> Result<Option<&'static str>, String> {
    let content = object(content, "扩展商店数据")?;
    let Some(all_offers) = content.get("offers").and_then(Value::as_array) else {
        return Ok(None);
    };
    let Some(pages) = content.get("pages").and_then(Value::as_array) else {
        return Ok(None);
    };
    let mut by_id: HashMap<&str, &Value> = HashMap::new();
    for offer in all_offers {
        if let Some(id) = offer.get("id").and_then(Value::as_str) {
            by_id.insert(id, offer);
        }
    }
    if !by_id.contains_key(wanted) {
        return Ok(None);
    }
    for page in pages {
        let Some(blocks) = page.get("blocks").and_then(Value::as_array) else {
            continue;
        };
        if !blocks.iter().any(|b| b.get("offerId").and_then(Value::as_str) == Some(wanted)) {
            continue;
        }
        let mut kind: Option<&'static str> = None;
        let mut valid = !blocks.is_empty();
        for block in blocks {
            let Some(id) = block.get("offerId").and_then(Value::as_str) else {
                valid = false;
                break;
            };
            let Some(root) = by_id.get(id) else {
                valid = false;
                break;
            };
            if root.get("purchaseMethod").and_then(Value::as_str) != Some("INTERNAL_CURRENCY") {
                valid = false;
                break;
            }
            let mut visited = HashSet::new();
            let mut leaves = Vec::new();
            if collect_deliverables(id, &by_id, &mut visited, &mut leaves).is_err() {
                valid = false;
                break;
            }
            let Some(k) = classify(&leaves) else {
                valid = false;
                break;
            };
            if kind.is_some_and(|old| old != k) {
                valid = false;
                break;
            }
            kind = Some(k);
        }
        if valid {
            return Ok(kind);
        }
    }
    Ok(None)
}

fn set_balance_in(raw: &mut Value, amount: i64) -> Result<bool, String> {
    if !is_spt5(raw) {
        return Err("这份存档不是已校准的 SPT 5 版本，未改动".into());
    }
    if !(0..=MAX_BALANCE).contains(&amount) {
        return Err(format!("塔币余额必须在 0 到 {MAX_BALANCE} 之间"));
    }
    let root = raw.as_object_mut().ok_or("存档格式异常，未改动")?;
    let pmc = root
        .get_mut("characters")
        .and_then(Value::as_object_mut)
        .and_then(|c| c.get_mut("pmc"))
        .and_then(Value::as_object_mut)
        .ok_or("存档缺少 PMC 资料，未改动")?;
    match pmc.get("TarCoinBalance") {
        Some(old) if old.as_i64() == Some(amount) => return Ok(false),
        Some(old) if old.as_i64().is_some() => {}
        Some(_) => return Err("塔币余额字段格式异常，未改动".into()),
        None => {}
    }
    pmc.insert("TarCoinBalance".into(), Value::from(amount));
    Ok(true)
}

fn change_ownership_in(
    content: &Value,
    raw: &mut Value,
    offer_id: &str,
    own: bool,
) -> Result<bool, String> {
    if !is_spt5(raw) {
        return Err("这份存档不是已校准的 SPT 5 版本，未改动".into());
    }
    let kind = storefront_kind(content, offer_id)?
        .ok_or("这项内容不在可管理的扩展目录中，未改动")?;
    if kind == "stash" {
        return Err("仓库扩容只读，当前不会改动仓库商品或行数".into());
    }
    let content_obj = object(content, "扩展商店数据")?;
    let all_offers = content_obj
        .get("offers")
        .and_then(Value::as_array)
        .ok_or("扩展商店数据缺少商品清单")?;
    let mut by_id: HashMap<&str, &Value> = HashMap::new();
    for offer in all_offers {
        if let Some(id) = offer.get("id").and_then(Value::as_str) {
            by_id.insert(id, offer);
        }
    }
    let mut visited = HashSet::new();
    let mut leaves = Vec::new();
    collect_deliverables(offer_id, &by_id, &mut visited, &mut leaves)?;
    let unlocked_before = unlocked_ids(raw)?;
    let bought_before = purchased_ids(raw)?;
    raw.as_object()
        .ok_or("存档格式异常，未改动")?;
    if own {
        let mut added_ids = Vec::new();
        let mut new_unlocks = Vec::new();
        for d in &leaves {
            if let Deliverable::Unlock { id, kind } = d {
                if !unlocked_before.contains(id) {
                    new_unlocks.push((id.clone(), kind.clone()));
                }
            }
        }
        for id in &visited {
            if !bought_before.contains(id) {
                added_ids.push(id.clone());
            }
        }
        added_ids.sort();
        new_unlocks.sort();
        if added_ids.is_empty() && new_unlocks.is_empty() {
            return Ok(false);
        }
        // 所有校验已通过，以下才对内存副本写入；任一序列化失败都不会落盘。
        let root = raw.as_object_mut().ok_or("存档格式异常，未改动")?;
        if !added_ids.is_empty() {
            let bought = root
                .entry("purchasedShopOffers".to_string())
                .or_insert_with(|| Value::Array(Vec::new()));
            let arr = bought
                .as_array_mut()
                .ok_or("扩展商店购买记录格式异常，未改动")?;
            for id in added_ids {
                arr.push(Value::String(id));
            }
        }
        if !new_unlocks.is_empty() {
            let unlocks = root
                .entry("customisationUnlocks".to_string())
                .or_insert_with(|| Value::Array(Vec::new()));
            let arr = unlocks
                .as_array_mut()
                .ok_or("外观解锁记录格式异常，未改动")?;
            for (id, kind) in new_unlocks {
                let mut entry = Map::new();
                entry.insert("id".into(), Value::String(id));
                entry.insert("source".into(), Value::String("unlockedInGame".into()));
                entry.insert("type".into(), Value::String(kind));
                arr.push(Value::Object(entry));
            }
        }
        return Ok(true);
    }

    if !bought_before.contains(offer_id) {
        return Err("这项内容不是通过扩展商店写入的拥有记录，不能在这里收回".into());
    }
    // 收回前先算清：别的已购条目是否仍然需要同一份购买记录或外观解锁。
    let mut changed = false;
    let mut required: HashSet<String> = HashSet::new();
    let mut required_ids: HashSet<String> = HashSet::new();
    for other in bought_before.iter().filter(|id| !visited.contains(*id)) {
        let mut seen = HashSet::new();
        let mut keep = Vec::new();
        if collect_deliverables(other, &by_id, &mut seen, &mut keep).is_ok() {
            required_ids.extend(seen);
            for d in keep {
                if let Deliverable::Unlock { id, .. } = d {
                    required.insert(id);
                }
            }
        }
    }
    let owned_leaf_ids: HashSet<String> = leaves
        .iter()
        .filter_map(|d| d.unlock_id().map(str::to_string))
        .collect();
    let root = raw.as_object_mut().ok_or("存档格式异常，未改动")?;
    if let Some(bought) = root.get_mut("purchasedShopOffers") {
        let arr = bought
            .as_array_mut()
            .ok_or("扩展商店购买记录格式异常，未改动")?;
        let before = arr.len();
        arr.retain(|v| {
            v.as_str()
                .is_none_or(|id| !visited.contains(id) || required_ids.contains(id))
        });
        changed = before != arr.len();
    }
    if let Some(unlocks) = root.get_mut("customisationUnlocks") {
        let arr = unlocks
            .as_array_mut()
            .ok_or("外观解锁记录格式异常，未改动")?;
        let before = arr.len();
        arr.retain(|v| {
            let Some(o) = v.as_object() else {
                return true;
            };
            let removable = o.get("source").and_then(Value::as_str) == Some("unlockedInGame")
                && o.get("id")
                    .and_then(Value::as_str)
                    .is_some_and(|id| owned_leaf_ids.contains(id) && !required.contains(id));
            !removable
        });
        changed = before != arr.len() || changed;
    }
    Ok(changed)
}

/// 一次性写入同一商品下选中的外观权益。没有变化的条目不动；
/// 全部选中时沿用游戏的整包购买记录，部分选中只写对应子商品与解锁。
fn change_pieces_in(
    content: &Value,
    raw: &mut Value,
    offer_id: &str,
    desired: &HashSet<String>,
) -> Result<bool, String> {
    if !is_spt5(raw) {
        return Err("这份存档不是已校准的 SPT 5 版本，未改动".into());
    }
    let kind = storefront_kind(content, offer_id)?
        .ok_or("这项内容不在可管理的扩展目录中，未改动")?;
    if kind == "stash" {
        return Err("仓库扩容只读，当前不会改动仓库商品或行数".into());
    }
    if !matches!(kind, "outfit" | "voice" | "hideout") {
        return Err("这项内容没有可单独管理的外观权益，未改动".into());
    }
    let content_obj = object(content, "扩展商店数据")?;
    let all_offers = content_obj
        .get("offers")
        .and_then(Value::as_array)
        .ok_or("扩展商店数据缺少商品清单")?;
    let mut by_id: HashMap<&str, &Value> = HashMap::new();
    for offer in all_offers {
        if let Some(id) = offer.get("id").and_then(Value::as_str) {
            by_id.insert(id, offer);
        }
    }
    let infos = piece_infos(content_obj, offer_id)?;
    if infos.is_empty() {
        return Err("这项内容没有可单独管理的外观权益，未改动".into());
    }
    if let Some(unknown) = desired
        .iter()
        .find(|id| !infos.iter().any(|piece| piece.cid == **id))
    {
        return Err(format!("这项内容不包含所选权益（{unknown}），未改动"));
    }
    let mut visited = HashSet::new();
    let mut leaves = Vec::new();
    collect_deliverables(offer_id, &by_id, &mut visited, &mut leaves)?;
    let unlocked_before = unlocked_ids(raw)?;
    let bought_before = purchased_ids(raw)?;
    let natural = natural_ids(raw)?;
    let has_root = bought_before.contains(offer_id);

    // 其他已购商品仍可能依赖同一份购买记录或解锁，不能因编辑当前商品误删。
    let mut required: HashSet<String> = HashSet::new();
    let mut required_ids: HashSet<String> = HashSet::new();
    for other in bought_before.iter().filter(|id| !visited.contains(*id)) {
        let mut seen = HashSet::new();
        let mut keep = Vec::new();
        if collect_deliverables(other, &by_id, &mut seen, &mut keep).is_ok() {
            required_ids.extend(seen);
            for d in keep {
                if let Deliverable::Unlock { id, .. } = d {
                    required.insert(id);
                }
            }
        }
    }

    // (权益定义、是否可写入、当前是否已拥有)
    let mut plans: Vec<(&PieceInfo, bool, bool)> = Vec::new();
    for info in &infos {
        let bought_piece = has_root || bought_before.contains(info.offer_id.as_str());
        let unlocked_piece = unlocked_before.contains(info.cid.as_str());
        let natural_piece = natural.contains(info.cid.as_str());
        let was_owned = bought_piece || unlocked_piece;
        let editable = !was_owned || (bought_piece && !natural_piece);
        let want = desired.contains(info.cid.as_str());
        if was_owned && !want {
            if !editable {
                return Err("这项权益由游戏默认或进度解锁，不能在这里收回".into());
            }
            if required.contains(info.cid.as_str()) || required_ids.contains(info.offer_id.as_str()) {
                return Err("这项权益仍被其他已购礼包使用，不能单独收回".into());
            }
        }
        plans.push((info, editable, was_owned));
    }

    // 只有全部可管理权益都选中且没有自然解锁项时才写整包；否则写叶子记录。
    let root_mode = plans
        .iter()
        .all(|(info, editable, _)| *editable && desired.contains(info.cid.as_str()));
    let mut desired_receipts: HashSet<String> = HashSet::new();
    if root_mode {
        desired_receipts.extend(visited.iter().cloned());
    } else {
        for (info, editable, _) in &plans {
            if *editable && desired.contains(info.cid.as_str()) {
                desired_receipts.insert(info.offer_id.clone());
            }
        }
    }

    let mut new_unlocks: Vec<(String, String)> = plans
        .iter()
        .filter(|(info, _, _)| desired.contains(info.cid.as_str()) && !unlocked_before.contains(info.cid.as_str()))
        .map(|(info, _, _)| (info.cid.clone(), info.kind.clone()))
        .collect();
    new_unlocks.sort();
    let remove_ids: HashSet<&str> = plans
        .iter()
        .filter(|(info, editable, was_owned)| *editable && *was_owned && !desired.contains(info.cid.as_str()))
        .map(|(info, _, _)| info.cid.as_str())
        .collect();

    // 所有资格与目标结构都已核验，此后才改内存，失败不触碰源文件。
    let mut changed = false;
    let root = raw.as_object_mut().ok_or("存档格式异常，未改动")?;
    if let Some(bought) = root.get_mut("purchasedShopOffers") {
        let arr = bought
            .as_array_mut()
            .ok_or("扩展商店购买记录格式异常，未改动")?;
        let before = arr.clone();
        arr.retain(|v| {
            v.as_str().is_none_or(|id| {
                !visited.contains(id) || required_ids.contains(id) || desired_receipts.contains(id)
            })
        });
        let mut add: Vec<String> = desired_receipts.iter().cloned().collect();
        add.sort();
        for id in add {
            if !arr.iter().any(|v| v.as_str() == Some(id.as_str())) {
                arr.push(Value::String(id));
            }
        }
        changed = *arr != before;
    } else if !desired_receipts.is_empty() {
        let mut add: Vec<String> = desired_receipts.into_iter().collect();
        add.sort();
        root.insert(
            "purchasedShopOffers".into(),
            Value::Array(add.into_iter().map(Value::String).collect()),
        );
        changed = true;
    }

    if !new_unlocks.is_empty() || !remove_ids.is_empty() {
        if !new_unlocks.is_empty() && root.get("customisationUnlocks").is_none() {
            root.insert("customisationUnlocks".into(), Value::Array(Vec::new()));
        }
        if let Some(unlocks) = root.get_mut("customisationUnlocks") {
            let arr = unlocks
                .as_array_mut()
                .ok_or("外观解锁记录格式异常，未改动")?;
            let before = arr.clone();
            arr.retain(|v| {
                let Some(o) = v.as_object() else {
                    return true;
                };
                let removable = o.get("source").and_then(Value::as_str) == Some("unlockedInGame")
                    && o.get("id")
                        .and_then(Value::as_str)
                        .is_some_and(|id| remove_ids.contains(id) && !required.contains(id));
                !removable
            });
            for (id, kind) in new_unlocks {
                let mut entry = Map::new();
                entry.insert("id".into(), Value::String(id));
                entry.insert("source".into(), Value::String("unlockedInGame".into()));
                entry.insert("type".into(), Value::String(kind));
                arr.push(Value::Object(entry));
            }
            changed = *arr != before || changed;
        }
    }
    Ok(changed)
}

fn lock_expansions() -> std::sync::MutexGuard<'static, ()> {
    EXPANSION_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn read_json_file(path: &Path, what: &str) -> Result<Value, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("读取{what}失败：{e}"))?;
    serde_json::from_str(&text).map_err(|e| format!("解析{what}失败：{e}"))
}

fn profile_path_and_raw(app: &AppHandle) -> Result<(std::path::PathBuf, Value), String> {
    let id = get_current_profile_id(app).ok_or("未选择存档")?;
    let dir = profiles_dir(app).ok_or("未选择 SPT 服务器")?;
    if !crate::profile::is_safe_id(&id) {
        return Err("存档编号格式异常".into());
    }
    let path = Path::new(&dir).join(format!("{id}.json"));
    let raw = read_json_file(&path, "当前存档")?;
    Ok((path, raw))
}

fn read_database(app: &AppHandle) -> Result<(Value, Value), String> {
    let db = database_dir(app).ok_or("未找到服务器数据库目录")?;
    let root = Path::new(&db);
    let content = read_json_file(&root.join("shop").join("content.json"), "扩展商店数据")?;
    let globals = read_json_file(&root.join("globals.json"), "服务器全局数据")?;
    Ok((content, globals))
}

fn load_overview_locked(app: &AppHandle, locale: &str) -> Result<ExpansionOverview, String> {
    let (_path, raw) = profile_path_and_raw(app)?;
    if !is_spt5(&raw) {
        return Ok(unsupported(&raw, locale));
    }
    let (content, globals) = read_database(app)?;
    build_overview(&content, &globals, &raw, locale)
}

/// 读取当前存档的扩展中心总览。4.x 返回 `supported:false`，不读取也不改动商店数据。
#[tauri::command]
pub async fn expansions_load(app: AppHandle, locale: String) -> Result<ExpansionOverview, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = lock_expansions();
        load_overview_locked(&app, &locale)
    })
    .await
    .map_err(|e| e.to_string())?
}

fn commit_profile(
    app: &AppHandle,
    path: &Path,
    raw: &Value,
) -> Result<Option<String>, String> {
    let before = fs::read_to_string(path).map_err(|e| format!("读取当前存档失败：{e}"))?;
    let backup = backup_before_write(app, path)?;
    let text = serde_json::to_string(raw).map_err(|e| format!("生成存档失败：{e}"))?;
    crate::atomic::write_atomic(path, text).map_err(|e| format!("写入存档失败：{e}"))?;
    // 回读逐值比对，确认落盘内容就是完成校验后的结果；异常时备份仍在备份池。
    let after_text = fs::read_to_string(path).map_err(|e| format!("回读存档失败：{e}"))?;
    let after: Value = serde_json::from_str(&after_text).map_err(|e| format!("回读校验失败：{e}"))?;
    if &after != raw || before.len() == 0 {
        return Err("回读校验未通过，请从备份恢复或重试".into());
    }
    Ok(backup.map(|p| p.to_string_lossy().to_string()))
}

/// 调整当前 PMC 的塔币余额；只影响当前存档，不发起充值或真实付款。
#[tauri::command]
pub async fn expansions_set_balance(
    app: AppHandle,
    amount: i64,
) -> Result<ExpansionWriteResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = lock_expansions();
        let (path, mut raw) = profile_path_and_raw(&app)?;
        let changed = set_balance_in(&mut raw, amount)?;
        if !changed {
            return Ok(ExpansionWriteResult { changed: false, backup_path: None });
        }
        let backup_path = commit_profile(&app, &path, &raw)?;
        Ok(ExpansionWriteResult { changed: true, backup_path })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 在已校验的目录范围内补发或收回一项永久外观类内容。
#[tauri::command]
pub async fn expansions_set_owned(
    app: AppHandle,
    offer_id: String,
    own: bool,
) -> Result<ExpansionWriteResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        if offer_id.is_empty() || offer_id.len() > 120 || !offer_id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
            return Err("扩展条目编号格式异常".into());
        }
        let _guard = lock_expansions();
        let (path, mut raw) = profile_path_and_raw(&app)?;
        let (content, _globals) = read_database(&app)?;
        let changed = change_ownership_in(&content, &mut raw, &offer_id, own)?;
        if !changed {
            return Ok(ExpansionWriteResult { changed: false, backup_path: None });
        }
        let backup_path = commit_profile(&app, &path, &raw)?;
        Ok(ExpansionWriteResult { changed: true, backup_path })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 在同一次原子写入里保存当前商品所选的全部外观权益。
#[tauri::command]
pub async fn expansions_set_pieces(
    app: AppHandle,
    offer_id: String,
    owned_ids: Vec<String>,
) -> Result<ExpansionWriteResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        if offer_id.is_empty() || offer_id.len() > 120 || !offer_id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
            return Err("扩展条目编号格式异常".into());
        }
        if owned_ids.len() > 128
            || owned_ids.iter().any(|id| id.is_empty() || id.len() > 160 || id.chars().any(char::is_control))
        {
            return Err("外观权益编号格式异常".into());
        }
        let desired: HashSet<String> = owned_ids.into_iter().collect();
        let _guard = lock_expansions();
        let (path, mut raw) = profile_path_and_raw(&app)?;
        let (content, _globals) = read_database(&app)?;
        let changed = change_pieces_in(&content, &mut raw, &offer_id, &desired)?;
        if !changed {
            return Ok(ExpansionWriteResult { changed: false, backup_path: None });
        }
        let backup_path = commit_profile(&app, &path, &raw)?;
        Ok(ExpansionWriteResult { changed: true, backup_path })
    })
    .await
    .map_err(|e| e.to_string())?
}

fn encode_base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let a = chunk[0];
        let b = *chunk.get(1).unwrap_or(&0);
        let c = *chunk.get(2).unwrap_or(&0);
        out.push(TABLE[(a >> 2) as usize] as char);
        out.push(TABLE[(((a & 0x03) << 4) | (b >> 4)) as usize] as char);
        out.push(if chunk.len() > 1 { TABLE[(((b & 0x0f) << 2) | (c >> 6)) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[(c & 0x3f) as usize] as char } else { '=' });
    }
    out
}

fn safe_art_key(key: &str) -> bool {
    if key.is_empty() || key.len() > 80 || key.starts_with('.') || key.contains("..") {
        return false;
    }
    let lower = key.to_ascii_lowercase();
    let ext_ok = [".webp", ".png", ".jpg", ".jpeg"].iter().any(|e| lower.ends_with(e));
    ext_ok
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b'_')
}

fn art_data_url(app: &AppHandle, key: &str) -> Result<String, String> {
    if !safe_art_key(key) {
        return Err("图片编号格式异常".into());
    }
    let db = database_dir(app).ok_or("未找到服务器数据库目录")?;
    let spt_data = Path::new(&db).parent().ok_or("服务器数据目录格式异常")?;
    let path = spt_data.join("images").join("shop").join(key);
    let bytes = fs::read(&path).map_err(|_| "这张预览图不在本机服务器数据中".to_string())?;
    if bytes.is_empty() || bytes.len() > 32 * 1024 * 1024 {
        return Err("预览图大小异常".into());
    }
    let lower = key.to_ascii_lowercase();
    let mime = if lower.ends_with(".png") { "image/png" } else if lower.ends_with(".webp") { "image/webp" } else { "image/jpeg" };
    Ok(format!("data:{mime};base64,{}", encode_base64(&bytes)))
}

/// 只读返回扩展条目在游戏服务器自带的展示图；文件名只允许目录中列出的安全格式。
#[tauri::command]
pub async fn expansions_art(app: AppHandle, key: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || art_data_url(&app, &key))
        .await
        .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn v5_raw() -> Value {
        json!({
            "spt": {"version": "5.0.0 - test"},
            "characters": {"pmc": {"TarCoinBalance": 500}},
            "purchasedShopOffers": ["leaf-a"],
            "customisationUnlocks": [
                {"id":"default-dog","source":"default","type":"dogTag"},
                {"id":"suite-a","source":"unlockedInGame","type":"suite"},
                {"id":"voice-b","source":"unlockedInGame","type":"voice"}
            ]
        })
    }

    #[test]
    fn classifies_whole_hideout_styles_without_accepting_mixed_rewards() {
        let unlock = |kind: &str| Deliverable::Unlock {
            id: format!("{kind}-piece"),
            kind: kind.to_string(),
        };
        assert_eq!(
            classify(&[unlock("floor"), unlock("wall"), unlock("ceiling")]),
            Some("hideout")
        );
        assert_eq!(classify(&[unlock("floor")]), Some("hideout"));
        assert_eq!(classify(&[unlock("suite"), unlock("suite")]), Some("outfit"));
        assert_eq!(classify(&[unlock("voice")]), Some("voice"));
        assert_eq!(classify(&[unlock("floor"), unlock("suite")]), None);
        assert_eq!(classify(&[unlock("floor"), unlock("voice")]), None);
        assert_eq!(classify(&[unlock("floor"), Deliverable::Rows(4)]), None);
        assert_eq!(classify(&[unlock("unknown")]), None);
        assert_eq!(classify(&[]), None);
    }

    fn catalog() -> Value {
        json!({
            "locale": {"ch": {
                "outfit.bundle": "外观礼包", "outfit.desc": "两件外观",
                "outfit.a": "甲外观", "outfit.b": "乙外观",
                "voice.bundle": "语音礼包", "voice.b": "乙语音",
                "stash.bundle": "仓库礼包 20", "stash.x4": "仓库扩容 ×4",
                "hideout.bundle": "藏身处礼包"
            }},
            "offers": [
                {"id":"bundle-1","nameKey":"outfit.bundle","descriptionKey":"outfit.desc","purchaseMethod":"INTERNAL_CURRENCY","countable":false,"additionalDemonstrationItems":[{"type":"Image","url":"/files/shop/abcdef0123456789abcdef01.webp"}],"items":[{"id":"leaf-a"},{"id":"leaf-b"}]},
                {"id":"leaf-a","nameKey":"outfit.a","purchaseMethod":"INTERNAL_CURRENCY","items":[{"type":"CUSTOMIZATION","customizationId":"suite-a","customizationType":"suite","isApplyOnce":false}]},
                {"id":"leaf-b","nameKey":"outfit.b","purchaseMethod":"INTERNAL_CURRENCY","items":[{"type":"CUSTOMIZATION","customizationId":"suite-b","customizationType":"suite","isApplyOnce":false}]},
                {"id":"voice-bundle","nameKey":"voice.bundle","purchaseMethod":"INTERNAL_CURRENCY","items":[{"id":"leaf-v1"},{"id":"leaf-v2"}],"additionalDemonstrationItems":[{"type":"Sound","imageUrl":"/files/shop/voice.webp","url":"/files/shop/not-used.webp"}]},
                {"id":"leaf-v1","nameKey":"voice.b","purchaseMethod":"INTERNAL_CURRENCY","items":[{"type":"CUSTOMIZATION","customizationId":"voice-c","customizationType":"voice"}]},
                {"id":"leaf-v2","nameKey":"voice.b","purchaseMethod":"INTERNAL_CURRENCY","items":[{"type":"CUSTOMIZATION","customizationId":"voice-b","customizationType":"voice"}]},
                {"id":"stash-x4","nameKey":"stash.x4","purchaseMethod":"INTERNAL_CURRENCY","countable":true,"items":[{"type":"STASH_ROWS","rowsCount":4,"persistAfterWipe":true}]},
                {"id":"stash-bundle","nameKey":"stash.bundle","purchaseMethod":"INTERNAL_CURRENCY","countable":false,"items":[{"id":"stash-x4"}],"additionalDemonstrationItems":[{"type":"Image","url":"/files/shop/stash-bundle.webp"}]},
                {"id":"hideout-bundle","nameKey":"hideout.bundle","purchaseMethod":"INTERNAL_CURRENCY","items":[{"id":"leaf-a"}]},
                {"id":"currency-pack","nameKey":"outfit.bundle","purchaseMethod":"WIDGET","items":[{"type":"CURRENCY"}]}
            ],
            "prices": [
                {"id":"bundle-1","amount":2000},{"id":"leaf-a","amount":100},{"id":"leaf-b","amount":150},
                {"id":"voice-bundle","amount":1200},{"id":"leaf-v1","amount":0},{"id":"leaf-v2","amount":0},
                {"id":"stash-x4","amount":600},{"id":"stash-bundle","amount":2850},{"id":"hideout-bundle","amount":100},
                {"id":"currency-pack","amount":100}
            ],
            "pages": [
                {"id":"p1","blocks":[{"offerId":"leaf-a","type":"OFFER","itemsCount":1},{"offerId":"bundle-1","type":"BUNDLE","itemsCount":2}]},
                {"id":"p2","blocks":[{"offerId":"voice-bundle","type":"BUNDLE","itemsCount":2}]},
                {"id":"p3","blocks":[{"offerId":"stash-x4","type":"OFFER","itemsCount":1},{"offerId":"stash-bundle","type":"BUNDLE","itemsCount":5}]},
                {"id":"p4","blocks":[{"offerId":"currency-pack","type":"OFFER","itemsCount":1}]},
                {"id":"p5","blocks":[{"offerId":"hideout-bundle","type":"OFFER","itemsCount":1}]},
                {"id":"p6","blocks":[{"offerId":"hideout-bundle","type":"OFFER","itemsCount":1},{"offerId":"bundle-1","type":"BUNDLE","itemsCount":2}]}
            ]
        })
    }

    #[test]
    fn catalog_reads_real_shape_and_ownership_without_inventing_items() {
        let globals = json!({"config":{"ExtensionsSettings":{"MaxStashRows":80}}});
        let out = build_overview(&catalog(), &globals, &v5_raw(), "zh-CN").unwrap();
        assert!(out.supported);
        assert_eq!(out.offers.len(), 6, "混合货币页与隐藏项不应混入");
        let by = |id: &str| out.offers.iter().find(|o| o.id == id).unwrap();
        let bundle = by("bundle-1");
        assert_eq!((bundle.category.as_str(), bundle.price, bundle.total_units), ("outfit", 2000, 2));
        assert_eq!((bundle.owned_units, bundle.owned, bundle.removable), (1, false, true));
        assert_eq!(bundle.art.as_deref(), Some("abcdef0123456789abcdef01.webp"));
        assert_eq!(bundle.pieces.len(), 2);
        assert_eq!((bundle.pieces[0].id.as_str(), bundle.pieces[0].name.as_str(), bundle.pieces[0].owned, bundle.pieces[0].editable), ("suite-a", "甲外观", true, true));
        assert_eq!((bundle.pieces[1].id.as_str(), bundle.pieces[1].owned, bundle.pieces[1].editable), ("suite-b", false, true));
        let voice = by("voice-bundle");
        assert_eq!(voice.art.as_deref(), Some("not-used.webp"));
        assert_eq!((voice.owned_units, voice.owned), (1, false));
        assert_eq!(voice.pieces.iter().map(|p| p.editable).collect::<Vec<_>>(), vec![true, false], "自然解锁项只读");
        assert!(by("stash-bundle").pieces.is_empty());
        let stash = by("stash-bundle");
        assert_eq!((stash.rows_count, stash.owned, stash.editable), (Some(20), false, false));
        assert_eq!(by("stash-x4").rows_count, Some(4));
        assert_eq!(by("leaf-a").name, "甲外观");
        assert!(!out.offers.iter().any(|o| o.id == "currency-pack"));
    }

    #[test]
    fn stash_ownership_matches_the_repeat_limit_and_keeps_packs_sellable() {
        let content = catalog();
        let globals = json!({"config":{"ExtensionsSettings":{"MaxStashRows":80}}});
        let owned = |rows: Option<u32>, id: &str| {
            let mut raw = v5_raw();
            match rows {
                Some(n) => raw["purchasedShopStashRows"] = json!(n),
                None => {
                    raw.as_object_mut().unwrap().remove("purchasedShopStashRows");
                }
            }
            let out = build_overview(&content, &globals, &raw, "zh-CN").unwrap();
            let offer = out.offers.iter().find(|o| o.id == id).unwrap();
            (offer.owned, offer.owned_units, offer.total_units)
        };
        // 还买得动：行数 + 这一包没有超过上限，尚未拥有。
        assert_eq!(owned(None, "stash-bundle"), (false, 0, 1));
        assert_eq!(owned(Some(0), "stash-bundle"), (false, 0, 1));
        assert_eq!(owned(Some(60), "stash-bundle"), (false, 0, 1), "60 + 20 正好到上限，仍然可买");
        // 刚好越过上限，买不动：服务器判定整包已拥有，即使行数并不是 80。
        assert_eq!(owned(Some(61), "stash-bundle"), (true, 20, 1));
        assert_eq!(owned(Some(80), "stash-bundle"), (true, 20, 1));
        // 可重复购买的扩容包永远不算“已拥有”，哪怕已经扩到上限；编辑器也不写它。
        for rows in [None, Some(0), Some(60), Some(61), Some(80)] {
            assert_eq!(owned(rows, "stash-x4"), (false, 0, 1));
        }
    }

    #[test]
    fn version_gate_and_balance_bounds() {
        let mut old = json!({"spt":{"version":"4.1.1"},"characters":{"pmc":{"TarCoinBalance":10}}});
        let out = build_overview(&catalog(), &json!({"config":{"ExtensionsSettings":{"MaxStashRows":80}}}), &old, "zh-CN").unwrap();
        assert!(!out.supported);
        assert!(out.offers.is_empty());
        assert!(set_balance_in(&mut old, 20).is_err());
        assert_eq!(old["characters"]["pmc"]["TarCoinBalance"], 10);
        let mut raw = v5_raw();
        assert!(set_balance_in(&mut raw, -1).is_err());
        assert!(set_balance_in(&mut raw, MAX_BALANCE + 1).is_err());
        assert_eq!(set_balance_in(&mut raw, MAX_BALANCE).unwrap(), true);
        assert_eq!(raw["characters"]["pmc"]["TarCoinBalance"], MAX_BALANCE);
        assert_eq!(set_balance_in(&mut raw, MAX_BALANCE).unwrap(), false);
        raw["characters"]["pmc"]["TarCoinBalance"] = json!("12");
        assert!(set_balance_in(&mut raw, 20).is_err());
    }

    #[test]
    fn adding_bundle_unlocks_every_leaf_and_removing_only_its_contribution() {
        let content = catalog();
        let mut raw = v5_raw();
        raw["purchasedShopOffers"] = json!([]);
        raw["customisationUnlocks"] = json!([{"id":"default-dog","source":"default","type":"dogTag"}]);
        assert_eq!(change_ownership_in(&content, &mut raw, "bundle-1", true).unwrap(), true);
        let got: HashSet<&str> = raw["purchasedShopOffers"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        assert!(got.contains("bundle-1") && got.contains("leaf-a") && got.contains("leaf-b"));
        let unlocks = raw["customisationUnlocks"].as_array().unwrap();
        assert_eq!(unlocks.len(), 3);
        assert!(unlocks.iter().any(|u| u["id"] == "suite-b" && u["source"] == "unlockedInGame" && u["type"] == "suite"));
        let after = build_overview(&content, &json!({"config":{"ExtensionsSettings":{"MaxStashRows":80}}}), &raw, "zh-CN").unwrap();
        assert_eq!(after.offers.iter().find(|o| o.id == "bundle-1").unwrap().removable, true);
        assert_eq!(change_ownership_in(&content, &mut raw, "bundle-1", true).unwrap(), false, "重复发放必须幂等");
        // 另一个礼包也依赖 leaf-a；收回 bundle-1 后它的购买记录与默认解锁必须保留。
        assert_eq!(change_ownership_in(&content, &mut raw, "hideout-bundle", true).unwrap(), true);
        assert_eq!(change_ownership_in(&content, &mut raw, "bundle-1", false).unwrap(), true);
        let ids: HashSet<&str> = raw["purchasedShopOffers"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        assert_eq!(ids, HashSet::from(["hideout-bundle", "leaf-a"]));
        let unlocks = raw["customisationUnlocks"].as_array().unwrap();
        let keys: HashSet<&str> = unlocks.iter().filter_map(|u| u["id"].as_str()).collect();
        assert_eq!(keys, HashSet::from(["default-dog", "suite-a"]), "其他礼包仍需要的解锁不能误删");
    }

    #[test]
    fn refusing_natural_unlock_stash_mutation_and_bad_shapes() {
        let content = catalog();
        let mut raw = v5_raw();
        // leaf-b 没有购买记录；即使强行给解锁，也不允许当作自购内容删除。
        raw["customisationUnlocks"].as_array_mut().unwrap().push(json!({"id":"suite-b","source":"default","type":"suite"}));
        assert!(change_ownership_in(&content, &mut raw, "leaf-b", false).is_err());
        assert!(change_ownership_in(&content, &mut raw, "stash-bundle", true).is_err());
        assert!(change_ownership_in(&content, &mut raw, "currency-pack", true).is_err());
        let before = raw.clone();
        raw["purchasedShopOffers"] = json!([12]);
        assert!(change_ownership_in(&content, &mut raw, "bundle-1", true).is_err());
        assert_eq!(raw["purchasedShopOffers"], json!([12]));
        let mut wrong = v5_raw();
        wrong["purchasedShopOffers"] = json!("corrupt");
        assert!(build_overview(&content, &json!({"config":{"ExtensionsSettings":{"MaxStashRows":80}}}), &wrong, "zh-CN").is_err());
        assert_ne!(before["purchasedShopOffers"], wrong["purchasedShopOffers"]);
        assert!(safe_art_key("../secret.webp") == false);
        assert!(safe_art_key("abc.webp") == true);
        assert_eq!(encode_base64(b"Phoenix"), "UGhvZW5peA==");
    }

    fn ids(raw: &Value, key: &str) -> HashSet<String> {
        raw[key]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect()
    }

    fn unlock_keys(raw: &Value) -> HashSet<String> {
        raw["customisationUnlocks"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|u| u["id"].as_str())
            .map(str::to_string)
            .collect()
    }

    #[test]
    fn saving_single_piece_is_atomic_idempotent_and_never_writes_a_bundle_receipt() {
        let content = catalog();
        let globals = json!({"config":{"ExtensionsSettings":{"MaxStashRows":80}}});
        let mut raw = v5_raw();
        raw["purchasedShopOffers"] = json!([]);
        raw["customisationUnlocks"] = json!([{"id":"default-dog","source":"default","type":"dogTag"}]);
        // 只打开一件：不写 bundle-1，不触碰另一件，也不出现重复解锁。
        let pick_one: HashSet<String> = ["suite-b".to_string()].into_iter().collect();
        assert!(change_pieces_in(&content, &mut raw, "bundle-1", &pick_one).unwrap());
        assert_eq!(ids(&raw, "purchasedShopOffers"), HashSet::from(["leaf-b".to_string()]));
        let after = build_overview(&content, &globals, &raw, "zh-CN").unwrap();
        let bundle = after.offers.iter().find(|o| o.id == "bundle-1").unwrap();
        assert_eq!((bundle.owned_units, bundle.owned), (1, false));
        assert!(bundle.pieces.iter().any(|p| p.id == "suite-b" && p.owned && p.editable));
        assert_eq!(change_pieces_in(&content, &mut raw, "bundle-1", &pick_one).unwrap(), false, "相同草稿不重复写盘");
        // 全选后转为整包记录；再次保存不重复追加。
        let both: HashSet<String> = ["suite-a".to_string(), "suite-b".to_string()].into_iter().collect();
        assert!(change_pieces_in(&content, &mut raw, "bundle-1", &both).unwrap());
        assert_eq!(ids(&raw, "purchasedShopOffers"), HashSet::from(["bundle-1".to_string(), "leaf-a".to_string(), "leaf-b".to_string()]));
        assert_eq!(raw["customisationUnlocks"].as_array().unwrap().len(), 3);
        assert_eq!(change_pieces_in(&content, &mut raw, "bundle-1", &both).unwrap(), false);
        assert_eq!(build_overview(&content, &globals, &raw, "zh-CN").unwrap().offers.iter().find(|o| o.id == "bundle-1").unwrap().owned, true);
        // 从整包退回只留一件：撤整包记录与另一件的解锁，不动 default。
        let one_a: HashSet<String> = ["suite-a".to_string()].into_iter().collect();
        assert!(change_pieces_in(&content, &mut raw, "bundle-1", &one_a).unwrap());
        assert_eq!(ids(&raw, "purchasedShopOffers"), HashSet::from(["leaf-a".to_string()]));
        let keys = unlock_keys(&raw);
        assert_eq!(keys, HashSet::from(["default-dog".to_string(), "suite-a".to_string()]));
        let saved = raw.clone();
        let bad: HashSet<String> = ["suite-a".to_string(), "not-in-this-bundle".to_string()].into_iter().collect();
        assert!(change_pieces_in(&content, &mut raw, "bundle-1", &bad).is_err());
        assert_eq!(raw, saved);
        assert!(change_pieces_in(&content, &mut raw, "stash-bundle", &HashSet::new()).is_err());
        assert_eq!(raw, saved);
    }

    #[test]
    fn natural_piece_is_read_only_and_shared_dependency_is_not_stripped() {
        let content = catalog();
        let globals = json!({"config":{"ExtensionsSettings":{"MaxStashRows":80}}});
        let mut raw = v5_raw();
        raw["purchasedShopOffers"] = json!([]);
        raw["customisationUnlocks"] = json!([
            {"id":"default-dog","source":"default","type":"dogTag"},
            {"id":"suite-b","source":"achievement","type":"suite"}
        ]);
        let before = build_overview(&content, &globals, &raw, "zh-CN").unwrap();
        let voice_piece = before.offers.iter().find(|o| o.id == "bundle-1").unwrap().pieces.iter().find(|p| p.id == "suite-b").unwrap();
        assert!(voice_piece.owned && !voice_piece.editable);
        let only_a: HashSet<String> = ["suite-a".to_string()].into_iter().collect();
        let saved = raw.clone();
        assert!(change_pieces_in(&content, &mut raw, "bundle-1", &only_a).is_err(), "不能收回进度解锁的权益");
        assert_eq!(raw, saved);
        // 勾上自然解锁项 + 另一件，只补写可写的那一件，不为自然项伪写 leaf-b。
        let both: HashSet<String> = ["suite-a".to_string(), "suite-b".to_string()].into_iter().collect();
        assert!(change_pieces_in(&content, &mut raw, "bundle-1", &both).unwrap());
        assert_eq!(ids(&raw, "purchasedShopOffers"), HashSet::from(["leaf-a".to_string()]));
        assert!(raw["customisationUnlocks"].as_array().unwrap().iter().any(|u| u["id"] == "suite-b" && u["source"] == "achievement"));
        // 共享依赖：两个礼包都需要 suite-a/leaf-a；单独编辑当前商品不得误删另一礼包需要的记录。
        let mut shared = v5_raw();
        shared["purchasedShopOffers"] = json!([]);
        shared["customisationUnlocks"] = json!([]);
        assert!(change_ownership_in(&content, &mut shared, "bundle-1", true).unwrap());
        assert!(change_ownership_in(&content, &mut shared, "hideout-bundle", true).unwrap());
        let saved = shared.clone();
        let only_b: HashSet<String> = ["suite-b".to_string()].into_iter().collect();
        assert!(change_ownership_in(&content, &mut shared, "bundle-1", false).unwrap());
        let got = ids(&shared, "purchasedShopOffers");
        assert!(got.contains("hideout-bundle") && got.contains("leaf-a") && !got.contains("bundle-1"));
        assert!(unlock_keys(&shared).contains("suite-a"));
        // 重新补发后，再对 bundle-1 做去掉共享件的草稿应整单拒绝且原字节值不变。
        let mut restored = saved;
        assert!(change_ownership_in(&content, &mut restored, "bundle-1", false).is_ok());
        assert!(change_ownership_in(&content, &mut restored, "bundle-1", true).is_ok());
        let frozen = restored.clone();
        assert!(change_pieces_in(&content, &mut restored, "bundle-1", &only_b).is_err());
        assert_eq!(restored, frozen);
    }
}
