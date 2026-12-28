//! 任务存档/模板的线格式适配。
//!
//! 覆盖基线已有的兼容形状：状态整数与枚举名、单数组/三桶条件与奖励、
//! 模板数组/字典、以及 SPT 5 模板内嵌的本地化名称。纯函数不读盘、不写档。

use std::collections::HashMap;

use serde_json::{Value};

/// QuestStatus 数值（声明序，即 GetNewStatus 的比较基准）。
pub(crate) fn status_num(status: &str) -> i64 {
    match status {
        "Locked" => 0,
        "AvailableForStart" => 1,
        "Started" => 2,
        "AvailableForFinish" => 3,
        "Success" => 4,
        "Fail" => 5,
        "FailRestartable" => 6,
        "MarkedAsFailed" => 7,
        "Expired" => 8,
        "AvailableAfter" => 9,
        _ => -1,
    }
}

/// QuestStatus 数值 → 枚举名（服务器序列化方向：档案里 status 存整数）。
pub(crate) fn status_name(n: i64) -> &'static str {
    match n {
        0 => "Locked",
        1 => "AvailableForStart",
        2 => "Started",
        3 => "AvailableForFinish",
        4 => "Success",
        5 => "Fail",
        6 => "FailRestartable",
        7 => "MarkedAsFailed",
        8 => "Expired",
        9 => "AvailableAfter",
        _ => "Locked",
    }
}

/// 读档案里的 status：4.1 起为整数，旧档可能是枚举名字符串；统一归到枚举名。
/// 未知数值按 Locked 处理（服务器侧也只承认 0..9）。
pub(crate) fn status_of(entry: &Value) -> String {
    match entry.get("status") {
        Some(Value::Number(n)) => status_name(n.as_i64().unwrap_or(0)).to_string(),
        Some(Value::String(s)) => s.clone(),
        _ => "Locked".to_string(),
    }
}

/// 写档案时 status 一律落整数（对齐服务器序列化）：`4` 而不是 `"Success"`。
pub(crate) fn status_value(status: &str) -> Value {
    Value::from(status_num(status).max(0))
}

/// statusTimers 的键同样是状态整数（真实档 `{"1":…, "4":…}`）。
pub(crate) fn timer_key(status: &str) -> String {
    status_num(status).max(0).to_string()
}

/// 合法状态清单（清单序 = GetNewStatus 取 First 的优先序）：
/// 常规 6 值；重复任务（Weekly/Daily/Daily_Savage）无 Locked 态。
pub(crate) fn legal_statuses(quest_type: &str) -> &'static [&'static str] {
    if quest_type == "Standart" {
        &[
            "Locked",
            "AvailableForStart",
            "Started",
            "Fail",
            "AvailableForFinish",
            "Success",
        ]
    } else {
        &[
            "AvailableForStart",
            "Started",
            "Fail",
            "AvailableForFinish",
            "Success",
        ]
    }
}

/// 对齐 CharacterQuest.Status setter：合法直写；非法按 GetNewStatus 就近修正
/// （目标比当前小取比目标大的清单序 First，反之取比目标小的 First），无匹配保持原状态。
pub(crate) fn resolve_status(quest_type: &str, current: &str, requested: &str) -> String {
    let legal = legal_statuses(quest_type);
    if legal.contains(&requested) {
        return requested.to_string();
    }
    let req_num = status_num(requested);
    let cur_num = status_num(current);
    let picked = legal.iter().find(|s| {
        let n = status_num(s);
        if req_num < cur_num { n > req_num } else { n < req_num }
    });
    picked.map(|s| s.to_string()).unwrap_or_else(|| current.to_string())
}

/// 把一桶条件数组里的 id 收进 out（数组或对象形态都吃）。
fn push_cond_ids(arr: &Value, out: &mut Vec<String>) {
    if let Some(a) = arr.as_array() {
        for c in a {
            if let Some(id) = c.get("id").and_then(|x| x.as_str()) {
                out.push(id.to_string());
            }
        }
    }
}

/// 任务完成条件 id 集：4.1 是 `{AvailableForStart,AvailableForFinish,Fail}` 三桶，旧版是数组。
pub(crate) fn cond_ids_of(quest: &Value) -> Vec<String> {
    let mut out = Vec::new();
    match quest.pointer("/conditions") {
        Some(Value::Array(_)) => push_cond_ids(quest.pointer("/conditions").unwrap(), &mut out),
        Some(Value::Object(m)) => {
            for key in ["AvailableForStart", "AvailableForFinish", "Fail"] {
                if let Some(bucket) = m.get(key) {
                    push_cond_ids(bucket, &mut out);
                }
            }
        }
        _ => {}
    }
    out
}

/// 奖励摘要：只取经验 / 商人好感 / 卢布三种可确定数值的，别的类型不臆测。
pub(crate) fn reward_summary(quest: &Value) -> (i64, f64, i64) {
    let mut exp = 0i64;
    let mut standing = 0.0f64;
    let mut money = 0i64;
    // 4.1 的 rewards 是三桶对象 { Fail, Started, Success }，只取 Success；
    // 旧版是裸数组，两种都认。
    let success = match quest.get("rewards") {
        Some(Value::Array(_)) => quest.get("rewards"),
        Some(Value::Object(m)) => m.get("Success"),
        _ => None,
    };
    if let Some(arr) = success.and_then(|v| v.as_array()) {
        for r in arr {
            match r.get("type").and_then(|v| v.as_str()).unwrap_or("") {
                "Experience" => exp += r.get("value").and_then(|v| v.as_i64()).unwrap_or(0),
                "TraderStanding" => {
                    standing += r.get("value").and_then(|v| v.as_f64()).unwrap_or(0.0)
                }
                "Item" => {
                    if let Some(items) = r.get("items").and_then(|v| v.as_array()) {
                        for it in items {
                            // 只统计卢布现金；其他物品奖励没有统一「数量」口径，不累加。
                            if it.get("_tpl").and_then(|v| v.as_str()) == Some("5449016a4bdc2d6f028b456f") {
                                money += it
                                    .pointer("/upd/StackObjectsCount")
                                    .and_then(|v| v.as_i64())
                                    .unwrap_or(1);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    (exp, standing, money)
}

/// SPT 5 的模板自带 localization；优先玩家当前语言，缺空回退英文。
pub(crate) fn embedded_quest_name(quest: &Value, qid: &str, languages: &[&str]) -> String {
    let key = format!("{} name", qid);
    languages
        .iter()
        .filter_map(|lang| {
            quest
                .get("localization")?
                .get(*lang)?
                .get(&key)?
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .next()
        .unwrap_or_default()
        .to_string()
}

/// 商人显示名的读取口径；locale 只是已加载的键值表，因此仍是纯函数。
pub(crate) fn readable_trader_name(
    trader_id: &str,
    base: &Value,
    locale: &HashMap<String, String>,
) -> String {
    let key = format!("{} Nickname", trader_id);
    if let Some(name) = locale.get(&key).map(|s| s.trim()).filter(|s| !s.is_empty()) {
        return name.to_string();
    }
    ["nickname", "name", "surname", "location"]
        .iter()
        .filter_map(|field| base.get(*field)?.as_str().map(str::trim))
        .find(|s| !s.is_empty() && !s.starts_with("trader_") && !s.starts_with('<'))
        .unwrap_or("")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn conditions_and_rewards_accept_both_generations() {
        let legacy = json!({
            "conditions": [{"id": "a"}],
            "rewards": [
                {"type": "Experience", "value": 100},
                {"type": "TraderStanding", "value": 0.2}
            ]
        });
        let official = json!({
            "conditions": {
                "AvailableForStart": [{"id": "a"}],
                "AvailableForFinish": [{"id": "b"}],
                "Fail": [{"id": "c"}]
            },
            "rewards": {"Success": [
                {"type": "Experience", "value": 100},
                {"type": "TraderStanding", "value": 0.2},
                {"type": "Item", "items": [
                    {"_tpl": "5449016a4bdc2d6f028b456f", "upd": {"StackObjectsCount": 5000}}
                ]}
            ], "Fail": [{"type": "Experience", "value": 999}]}
        });
        assert_eq!(cond_ids_of(&legacy), ["a"]);
        assert_eq!(cond_ids_of(&official), ["a", "b", "c"]);
        assert_eq!(reward_summary(&legacy), (100, 0.2, 0));
        assert_eq!(reward_summary(&official), (100, 0.2, 5000));
    }

    #[test]
    fn status_round_trips_and_legacy_string_is_read() {
        assert_eq!(status_of(&json!({"status": 4})), "Success");
        assert_eq!(status_of(&json!({"status": "Fail"})), "Fail");
        assert_eq!(status_of(&json!({})), "Locked");
        assert_eq!(status_value("Success"), json!(4));
        assert_eq!(timer_key("AvailableForStart"), "1");
    }

    #[test]
    fn embedded_name_uses_first_non_blank_language() {
        let quest = json!({"localization": {"zh": {"q name": "  "}, "en": {"q name": "Clean"}}});
        assert_eq!(embedded_quest_name(&quest, "q", &["zh", "en"]), "Clean");
        assert_eq!(embedded_quest_name(&json!({}), "q", &["zh"]), "");
    }
}
