//! 一次真实的 SPT 5 转生：备份原档 → 从官方模板重建 PMC → 继承技能 →
//! 写入晋升记录并结算奖励 → 原子写回 → 读回复核。全部在内存完成，失败不落盘。
use crate::character::database_dir;
use crate::profile::{get_current_profile_id, is_safe_id, profiles_dir};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::AppHandle;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrestigeRunResult {
    pub level: i64,
    pub backup_path: String,
    pub overview: crate::archives::PrestigeOverview,
    pub tarcoin_gained: i64,
    pub skill_points_gained: i64,
    pub item_stacks_granted: i64,
    pub unlocks_granted: i64,
    pub daily_quests_granted: i64,
    pub achievements_granted: i64,
}

const ACHIEVEMENTS: [&str; 6] = [
    "676091c0f457869a94017a23", "676094451fec2f7426093be6", "6842c25bd02bc07d70054019",
    "6842c27a38482d35ac0bd847", "68d3fe84757f8967ec09099b", "68d3ff840531ed76e808866c",
];

fn now_secs() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn fresh_seed(now: i64) -> String {
    let mut x = (now as u64) ^ (std::process::id() as u64).rotate_left(21) ^ 0x9e3779b97f4a7c15;
    x ^= x >> 12; x ^= x << 25; x ^= x >> 27;
    let a = x.wrapping_mul(0x2545f4914f6cdd1d);
    format!("{a:016x}{:016x}", a.rotate_left(32) ^ x)
}

fn read_template(db: &Path, name: &str) -> Result<Value, String> {
    let p = db.join("templates").join(name);
    let txt = fs::read_to_string(&p).map_err(|e| format!("读取服务器模板 {} 失败：{e}", p.display()))?;
    serde_json::from_str(&txt).map_err(|e| format!("解析服务器模板 {} 失败：{e}", name))
}

fn remap_inventory_ids(inv: &mut Value) {
    let Some(items) = inv.pointer("/items").and_then(Value::as_array) else { return };
    let mut map: HashMap<String, String> = HashMap::new();
    let mut n = 0u32;
    for it in items {
        if let Some(id) = it.get("_id").and_then(Value::as_str) {
            map.insert(id.to_string(), crate::stash::new_item_id(n));
            n += 1;
        }
    }
    fn walk(v: &mut Value, map: &HashMap<String, String>) {
        match v {
            Value::String(s) => { if let Some(next) = map.get(s) { *s = next.clone(); } }
            Value::Array(a) => a.iter_mut().for_each(|x| walk(x, map)),
            Value::Object(m) => m.values_mut().for_each(|x| walk(x, map)),
            _ => {}
        }
    }
    walk(inv, &map);
}

fn progress(old_skills: &Value, key: &str, factor: f64, new_pmc: &mut Value) {
    let Some(src) = old_skills.get(key).and_then(Value::as_array) else { return };
    let Some(dst) = new_pmc.pointer_mut(&format!("/Skills/{key}")).and_then(Value::as_array_mut) else { return };
    for s in src {
        let Some(id) = s.get("Id").and_then(Value::as_str) else { continue };
        let scaled = s.get("Progress").and_then(Value::as_f64).unwrap_or(0.0) * factor;
        if let Some(found) = dst.iter_mut().find(|x| x.get("Id").and_then(Value::as_str) == Some(id)) {
            // 官方只覆盖同名技能的进度，其余字段沿用新档模板。
            found["Progress"] = json!(scaled);
        } else {
            // 新档没有的专精按官方做法带入旧条目（例如模板 Mastering 为空）。
            let mut carried = s.clone();
            carried["Progress"] = json!(scaled);
            dst.push(carried);
        }
    }
}

fn grant_reward(raw: &mut Value, r: &Value, db_dir: &str, db: &crate::stash::ItemsDb, seq: &mut u32, res: &mut PrestigeRunResult, source: &str) -> Result<(), String> {
    match r.get("type").and_then(Value::as_str).unwrap_or("") {
        "CustomizationDirect" => {
            let Some(id) = r.get("target").and_then(Value::as_str) else { return Ok(()) };
            let arr = raw.pointer_mut("/customisationUnlocks").and_then(Value::as_array_mut).ok_or("新存档缺少外观解锁表")?;
            if !arr.iter().any(|x| x.get("id").and_then(Value::as_str) == Some(id)) {
                arr.push(json!({"id": id, "source": "prestige", "type": "customization"}));
            }
            res.unlocks_granted += 1;
        }
        "Skill" => {
            let Some(id) = r.get("target").and_then(Value::as_str) else { return Ok(()) };
            let pts = r.get("value").and_then(Value::as_f64).unwrap_or(0.0);
            let Some(list) = raw.pointer_mut("/characters/pmc/Skills/Common").and_then(Value::as_array_mut) else { return Ok(()) };
            if let Some(s) = list.iter_mut().find(|x| x.get("Id").and_then(Value::as_str) == Some(id)) {
                let cur = s.get("Progress").and_then(Value::as_f64).unwrap_or(0.0);
                s["Progress"] = json!(cur + pts);
                res.skill_points_gained += pts as i64;
            }
        }
        "Item" => {
            let Some(items) = r.get("items").and_then(Value::as_array) else { return Ok(()) };
            let Some(stash_id) = raw.pointer("/characters/pmc/Inventory/stash").and_then(Value::as_str).map(str::to_string) else { return Ok(()) };
            for it in items {
                let Some(tpl) = it.get("_tpl").and_then(Value::as_str) else { continue };
                let count = it.pointer("/upd/StackObjectsCount").and_then(Value::as_i64).unwrap_or(1).max(1);
                for _ in 0..count {
                    *seq = seq.wrapping_add(1);
                    crate::stash::add_item_to_stash(raw, &stash_id, tpl, db_dir, db, *seq, 1, false)
                        .map_err(|e| format!("发放转生物品奖励失败（模板 {tpl}）：{e}；未写入存档"))?;
                    res.item_stacks_granted += 1;
                }
            }
        }
        "Tarcoin" => {
            let v = r.get("value").and_then(Value::as_i64).unwrap_or(0);
            if let Some(b) = raw.pointer_mut("/characters/pmc/TarCoinBalance") {
                let cur = b.as_i64().unwrap_or(0);
                *b = json!(cur + v);
                res.tarcoin_gained += v;
            }
        }
        "ExtraDailyQuest" => {
            let Some(id) = r.get("target").and_then(Value::as_str) else { return Ok(()) };
            let add = r.get("value").and_then(Value::as_i64).unwrap_or(1);
            let spt = raw.get_mut("spt").and_then(Value::as_object_mut).ok_or("新存档缺少 SPT 扩展数据")?;
            let extras = spt.entry("extraRepeatableQuests".to_string()).or_insert_with(|| json!({}));
            if let Some(m) = extras.as_object_mut() {
                let cur = m.get(id).and_then(Value::as_i64).unwrap_or(0);
                m.insert(id.to_string(), json!(cur + add));
                res.daily_quests_granted += add;
            }
        }
        "ProductionScheme" => {
            // 第五阶晋升成就有此项奖励：按官方匹配规则解锁对应藏身处配方。
            let path = Path::new(db_dir).join("hideout").join("production.json");
            let doc: Value = serde_json::from_str(&fs::read_to_string(&path).map_err(|e| format!("读取服务器配方库失败：{e}"))?)
                .map_err(|e| format!("解析服务器配方库失败：{e}"))?;
            let recipes = doc.get("recipes").and_then(Value::as_array).ok_or("服务器配方库缺少 recipes")?;
            let reqs = |p: &Value| p.get("requirements").and_then(Value::as_array).cloned().unwrap_or_default();
            let by_source: Vec<&Value> = recipes.iter().filter(|p| reqs(p).iter().any(|q| q.get("questId").and_then(Value::as_str) == Some(source))).collect();
            let matched: Vec<&Value> = if by_source.len() == 1 { by_source } else {
                let area = r.get("traderId").and_then(Value::as_i64);
                let tpl = r.pointer("/items/0/_tpl").and_then(Value::as_str);
                let loyalty = r.get("loyaltyLevel").and_then(Value::as_i64);
                recipes.iter().filter(|p| {
                    p.get("areaType").and_then(Value::as_i64) == area
                        && p.get("endProduct").and_then(Value::as_str) == tpl
                        && p.get("locked").and_then(Value::as_bool) == Some(true)
                        && { let q = reqs(p); q.iter().any(|x| x.get("type").and_then(Value::as_str) == Some("QuestComplete"))
                            && q.iter().any(|x| x.get("requiredLevel").and_then(Value::as_i64) == loyalty) }
                }).collect()
            };
            if matched.len() != 1 { return Err(format!("配方奖励匹配数不为 1（{}），未写入存档", matched.len())); }
            let id = matched[0].get("_id").and_then(Value::as_str).ok_or("匹配的配方缺少 _id")?;
            let list = raw.pointer_mut("/characters/pmc/UnlockedInfo/unlockedProductionRecipe").and_then(Value::as_array_mut).ok_or("新存档缺少已解锁配方表")?;
            if !list.iter().any(|x| x.as_str() == Some(id)) { list.push(json!(id)); }
        }
        _ => {} // Stub：官方也没有可发放内容
    }
    Ok(())
}

/// 按 SPT `TraderHelper.ResetTrader` 的口径，为所有商人建立新档状态。
/// 官方角色模板的 `TradersInfo` 是空对象，商人列表由创建角色流程逐项补齐。
fn reset_traders(new_pmc: &mut Value, edition_tpl: &Value, side: &str, db_dir: &str) -> Result<(), String> {
    let cfg = edition_tpl.get(side).and_then(|x| x.get("trader")).ok_or("服务器模板缺少商人初始配置")?;
    let dir = Path::new(db_dir).join("traders");
    let mut ids = Vec::new();
    for entry in fs::read_dir(&dir).map_err(|e| format!("读取商人配置失败：{e}"))? {
        let entry = entry.map_err(|e| format!("读取商人配置失败：{e}"))?;
        if entry.path().join("base.json").is_file() { ids.push(entry.file_name().to_string_lossy().into_owned()); }
    }
    ids.sort();
    if ids.is_empty() { return Err("服务器没有可用的商人配置".into()); }
    let overrides = cfg.get("lockedByDefaultOverride").and_then(Value::as_array);
    let mut out = serde_json::Map::new();
    for id in ids {
        let text = fs::read_to_string(dir.join(&id).join("base.json")).map_err(|e| format!("读取商人 {id} 配置失败：{e}"))?;
        let base: Value = serde_json::from_str(&text).map_err(|e| format!("解析商人 {id} 配置失败：{e}"))?;
        let loyalty = cfg.pointer(&format!("/initialLoyaltyLevel/{id}")).and_then(Value::as_i64).unwrap_or(1);
        let standing = cfg.pointer(&format!("/initialStanding/{id}")).or_else(|| cfg.pointer("/initialStanding/default")).cloned().unwrap_or(json!(0));
        let sales = cfg.get("initialSalesSum").cloned().unwrap_or(json!(0));
        let mut unlocked = base.get("unlockedByDefault").and_then(Value::as_bool).unwrap_or(false)
            || overrides.map(|a| a.iter().any(|x| x.as_str() == Some(id.as_str()))).unwrap_or(false);
        // 耶格在官方初始化中单独按版本开关覆盖。
        if id == "5a7c2eca46aef81a7ca2145d" {
            if let Some(v) = cfg.get("jaegerUnlocked").and_then(Value::as_bool) { unlocked = v; }
        }
        let next = base.get("nextResupply").cloned().unwrap_or(json!(0));
        out.insert(id, json!({
            "loyaltyLevel": loyalty, "salesSum": sales, "standing": standing,
            "nextResupply": next, "unlocked": unlocked, "disabled": false
        }));
    }
    new_pmc["TradersInfo"] = Value::Object(out);
    Ok(())
}

pub fn build_prestige(old: &Value, templates: &Value, tier_doc: &Value, target: i64, db_dir: &str, db: &crate::stash::ItemsDb, now: i64) -> Result<(Value, PrestigeRunResult), String> {
    let old_pmc = old.pointer("/characters/pmc").ok_or("旧存档缺少 PMC 数据")?;
    let old_info = old_pmc.get("Info").ok_or("旧存档缺少角色身份")?;
    let edition = old.pointer("/info/edition").and_then(Value::as_str).ok_or("旧存档缺少版本信息")?;
    let side_raw = old_info.get("Side").and_then(Value::as_str).unwrap_or("Usec");
    let side = if side_raw.eq_ignore_ascii_case("bear") { "bear" } else { "usec" };
    let edition_tpl = templates.get(edition).ok_or_else(|| format!("服务器模板没有此版本：{edition}"))?;
    let mut new_pmc = edition_tpl.get(side).and_then(|x| x.get("character")).cloned().ok_or("服务器模板缺少对应阵营的角色")?;
    // 转生后的角色从 1 级、0 经验重新开始。SPT Developer / SPT Easy start
    // 等特殊版本模板自带较高等级，不能把这个预设当成转生后的起点。
    new_pmc["Info"]["Level"] = json!(1);
    new_pmc["Info"]["Experience"] = json!(0);
    // 身份沿用，其他进度全部来自官方新档模板。
    new_pmc["_id"] = old_pmc.get("_id").cloned().unwrap_or(Value::Null);
    new_pmc["aid"] = old_pmc.get("aid").cloned().unwrap_or(Value::Null);
    new_pmc["savage"] = old_pmc.get("savage").cloned().unwrap_or(Value::Null);
    new_pmc["sessionId"] = old_pmc.get("sessionId").cloned().unwrap_or(Value::Null);
    for k in ["Nickname", "LowerNickname"] {
        if let Some(v) = old_info.get(k) { new_pmc["Info"][k] = v.clone(); }
    }
    new_pmc["Info"]["RegistrationDate"] = json!(now);
    new_pmc["Info"]["NeedWipeOptions"] = json!([]);
    if let Some(h) = new_pmc.pointer_mut("/Health/UpdateTime") { *h = json!(now); }
    // 模板里的物品实例 id 是全服共用的，必须逐一换成新 id。
    if let Some(inv) = new_pmc.get_mut("Inventory") { remap_inventory_ids(inv); }

    let elements = tier_doc.get("elements").and_then(Value::as_array).ok_or("服务器转生模板缺少 elements")?;
    let idx = (target - 1).clamp(0, elements.len() as i64 - 1) as usize;
    let cfg = &elements[idx]["transferConfigs"];
    let skill_keep = 1.0 - cfg.pointer("/skillConfig/transferMultiplier").and_then(Value::as_f64).unwrap_or(0.9);
    let master_keep = 1.0 - cfg.pointer("/masteringConfig/transferMultiplier").and_then(Value::as_f64).unwrap_or(0.9);
    let old_skills = old_pmc.get("Skills").cloned().unwrap_or(Value::Null);
    progress(&old_skills, "Common", skill_keep, &mut new_pmc);
    progress(&old_skills, "Mastering", master_keep, &mut new_pmc);

    // 保留跨局统计与战斗通行证存量；当局携带物按官方口径清空。
    if let Some(stats) = old_pmc.get("Stats") { new_pmc["Stats"] = stats.clone(); }
    for p in ["/Stats/Eft/CarriedQuestItems", "/Stats/Eft/FoundInRaidItems", "/Stats/Eft/DroppedItems"] {
        if let Some(v) = new_pmc.pointer_mut(p) { *v = json!([]); }
    }
    if let Some(v) = new_pmc.pointer_mut("/Stats/Eft/LastSessionDate") { *v = json!(0); }
    for k in ["BattlePassProgress", "BattlePassUniversalDocumentBalance", "battlePassDocumentLimitData"] {
        if let Some(v) = old_pmc.get(k) { new_pmc[k] = v.clone(); }
    }
    new_pmc["Prestige"] = json!({});
    new_pmc["Achievements"] = old_pmc.get("Achievements").cloned().unwrap_or(json!({}));
    new_pmc["Info"]["PrestigeLevel"] = json!(target);
    let mut levels = old_info.get("PrestigeLevels").cloned().unwrap_or_else(|| json!({"regular": 0, "pve": 0}));
    if let Some(m) = levels.as_object_mut() {
        m.insert("pve".into(), json!(target));
    } else {
        levels = json!({"regular": 0, "pve": target});
    }
    new_pmc["Info"]["PrestigeLevels"] = levels;
    new_pmc["Info"]["PrestigeGameMode"] = json!("pve");
    new_pmc["Info"]["SelectedPrestigeGameMode"] = json!("pve");
    new_pmc["RepeatableQuests"] = json!([]);
    new_pmc["Hideout"]["Seed"] = json!(fresh_seed(now));
    reset_traders(&mut new_pmc, edition_tpl, side, db_dir)?;

    let mut raw = old.clone();
    raw["characters"]["pmc"] = new_pmc;
    raw["dialogues"] = edition_tpl.get(side).and_then(|x| x.get("dialogues")).cloned().unwrap_or_else(|| json!({}));
    if let Some(s) = edition_tpl.get(side).and_then(|x| x.get("suits")) { raw["suits"] = s.clone(); }
    raw["insurance"] = json!([]);
    raw["purchasedShopOffers"] = json!([]);
    raw["traderPurchases"] = json!({});
    if let Some(spt) = raw.get_mut("spt").and_then(Value::as_object_mut) {
        spt.remove("pendingPrestige");
        spt.insert("extraRepeatableQuests".into(), json!({}));
    }
    if !raw.get("customisationUnlocks").map(Value::is_array).unwrap_or(false) { raw["customisationUnlocks"] = json!([]); }
    if let Some(t) = raw.pointer_mut("/characters/pmc/TarCoinBalance") { if !t.is_i64() && !t.is_u64() { *t = json!(0); } }

    let mut res = PrestigeRunResult {
        level: target, backup_path: String::new(), overview: crate::archives::unsupported_prestige(String::new()), tarcoin_gained: 0,
        skill_points_gained: 0, item_stacks_granted: 0, unlocks_granted: 0, daily_quests_granted: 0, achievements_granted: 0,
    };
    let mut seq = (now as u32).wrapping_mul(1000);
    let ach_doc: Value = fs::read_to_string(Path::new(db_dir).join("templates").join("achievements.json"))
        .ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_else(|| json!([]));
    for i in 0..target as usize {
        let el = &elements[i];
        let Some(id) = el.get("id").and_then(Value::as_str) else { continue };
        raw["characters"]["pmc"]["Prestige"][id] = json!(now);
        if let Some(rs) = el.get("rewards").and_then(Value::as_array) {
            for r in rs {
                // 官方 ProcessPendingPrestige 只把当前阶的 Tarcoin 计入余额；其余奖励逐阶累加。
                if r.get("type").and_then(Value::as_str) != Some("Tarcoin") || i + 1 == target as usize {
                    grant_reward(&mut raw, r, db_dir, db, &mut seq, &mut res, id)?;
                }
            }
        }
        let aid = ACHIEVEMENTS[i.min(ACHIEVEMENTS.len() - 1)];
        let newly_granted = if let Some(a) = raw.pointer_mut("/characters/pmc/Achievements").and_then(Value::as_object_mut) {
            if !a.contains_key(aid) { a.insert(aid.into(), json!(now)); res.achievements_granted += 1; true } else { false }
        } else { false };
        if newly_granted {
            // 官方 AddAchievementToProfile 会立刻应用成就自身奖励；第五阶含一个配方解锁。
            if let Some(rewards) = ach_doc.as_array().and_then(|a| a.iter().find(|x| x.get("id").and_then(Value::as_str) == Some(aid))).and_then(|a| a.get("rewards")).and_then(Value::as_array) {
                for r in rewards { grant_reward(&mut raw, r, db_dir, db, &mut seq, &mut res, aid)?; }
            }
        }
    }
    Ok((raw, res))
}

pub fn execute_sync(app: &AppHandle, expected: i64, target: i64) -> Result<PrestigeRunResult, String> {
    if expected < 0 || target != expected + 1 { return Err("真实转生每次只能晋升到下一阶，未写入任何改动。".into()); }
    let id = get_current_profile_id(app).ok_or("未选择存档")?;
    let dir = profiles_dir(app).ok_or("未选择 SPT 服务器")?;
    if !is_safe_id(&id) { return Err("存档编号格式异常".into()); }
    let path = Path::new(&dir).join(format!("{id}.json"));
    let original = fs::read(&path).map_err(|e| format!("读取当前存档失败：{e}；未写入任何改动。"))?;
    let old: Value = serde_json::from_slice(&original).map_err(|e| format!("解析当前存档失败：{e}；未写入任何改动。"))?;
    let ver = old.pointer("/spt/version").and_then(Value::as_str).unwrap_or("").trim_start_matches(['v','V']);
    if ver.split(['.', ' ', '-']).next().and_then(|s| s.parse::<u32>().ok()) != Some(5) { return Err("只有 SPT 5 存档支持真实转生，未写入任何改动。".into()); }
    let current = old.pointer("/characters/pmc/Info/PrestigeLevel").and_then(Value::as_i64).unwrap_or(0);
    if current != expected { return Err(format!("存档里的转生等级已是 {current}，与当前读数不一致；请重新读取后再试，未写入任何改动。")); }
    let db_dir = database_dir(app).ok_or("未找到服务器数据库，未写入任何改动。")?;
    let dbp = Path::new(&db_dir);
    let templates = read_template(dbp, "profiles.json")?;
    let tiers = read_template(dbp, "prestige.json")?;
    let elements = tiers.get("elements").and_then(Value::as_array).ok_or("转生模板异常")?;
    if elements.is_empty() || target > elements.len() as i64 { return Err("服务器模板没有这一转生档位，未写入任何改动。".into()); }
    let db = crate::stash::ItemsDb::load_from(dbp, None);
    let (raw, mut res) = build_prestige(&old, &templates, &tiers, target, &db_dir, &db, now_secs())?;
    let output = serde_json::to_vec(&raw).map_err(|e| format!("生成新存档失败：{e}；未写入任何改动。"))?;
    let backup = crate::backup::backup_before_write(app, &path).map_err(|e| format!("{e}；未写入任何改动。"))?.ok_or("当前存档不存在，无法备份，未写入任何改动。")?;
    if fs::read(&backup).map_err(|e| format!("无法核对备份：{e}；未写入任何改动。"))? != original { return Err("备份时原档已变化，本次未写入。".into()); }
    if fs::read(&path).map_err(|e| format!("写入前复核失败：{e}；未写入任何改动。"))? != original { return Err("准备写入时原档已被其他程序改动，本次未写入。".into()); }
    crate::atomic::write_atomic(&path, &output).map_err(|e| format!("写入转生后的存档失败：{e}；备份位于 {}", backup.display()))?;
    let back = fs::read(&path).map_err(|e| format!("已写入，但读回失败：{e}"))?;
    let readback: Value = serde_json::from_slice(&back).map_err(|e| format!("已写入，但读回解析失败：{e}"))?;
    let overview = crate::archives::prestige_overview(&readback, Some(elements.len() as i64))
        .map_err(|e| format!("已写入，但读回档案失败：{e}"))?;
    if overview.prestige_level != Some(target) || overview.claims.len() < target as usize {
        return Err("已写入，但读回的身份记录不完整，请使用写前备份核对。".into());
    }
    res.backup_path = backup.to_string_lossy().into_owned();
    res.overview = overview;
    Ok(res)
}

#[tauri::command]
pub async fn prestige_execute(app: AppHandle, expected_level: i64, target_level: i64) -> Result<PrestigeRunResult, String> {
    tauri::async_runtime::spawn_blocking(move || execute_sync(&app, expected_level, target_level))
        .await
        .map_err(|e| format!("执行转生失败：{e}"))?
}
