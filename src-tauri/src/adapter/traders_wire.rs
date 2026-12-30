//! 商人域的档案/商人库形状读取。
//!
//! 当前仅声明并读取一套档案形状：`characters.pmc.TradersInfo` 为 id 字典，
//! 条目内四字段小写开头；跳蚤评分为 `RagfairInfo.rating`。SPT 5 的显示名
//! 与头像回退仍由领域层解释，这里只把 JSON 解成原始行，不读文件、不算上限、
//! 不做四舍五入，也不写盘。

use serde_json::Value;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TraderWireRow {
    pub id: String,
    pub loyalty_level: i64,
    pub sales_sum: i64,
    pub standing: f64,
    pub unlocked: bool,
}

/// PMC 的已有商人条目；缺字段按旧的宽容口径取 0 / false，非对象视为空。
pub(crate) fn pmc_traders(raw: &Value) -> Vec<TraderWireRow> {
    let Some(map) = raw
        .pointer("/characters/pmc/TradersInfo")
        .and_then(Value::as_object)
    else {
        return Vec::new();
    };
    map.iter()
        .map(|(id, info)| TraderWireRow {
            id: id.clone(),
            loyalty_level: info
                .get("loyaltyLevel")
                .and_then(Value::as_f64)
                .unwrap_or(0.0) as i64,
            sales_sum: info
                .get("salesSum")
                .and_then(Value::as_f64)
                .unwrap_or(0.0) as i64,
            standing: info
                .get("standing")
                .and_then(Value::as_f64)
                .unwrap_or(0.0),
            unlocked: info
                .get("unlocked")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        })
        .collect()
}

pub(crate) fn ragfair_rating(raw: &Value) -> Option<f64> {
    raw.pointer("/characters/pmc/RagfairInfo/rating")
        .and_then(Value::as_f64)
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TraderLevelWire {
    pub min_sales_sum: f64,
    pub min_standing: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TraderBaseWire {
    pub nickname: String,
    pub avatar: Option<String>,
    pub levels: Vec<TraderLevelWire>,
}

/// `base.json` 的纯字段读取；文件缺失与展示名回退由领域层处理。
pub(crate) fn trader_base(base: &Value) -> TraderBaseWire {
    TraderBaseWire {
        nickname: base
            .get("nickname")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        avatar: base
            .get("avatar")
            .and_then(Value::as_str)
            .map(str::to_string),
        levels: base
            .get("loyaltyLevels")
            .and_then(Value::as_array)
            .map(|segs| {
                segs.iter()
                    .map(|seg| TraderLevelWire {
                        min_sales_sum: seg
                            .get("minSalesSum")
                            .and_then(Value::as_f64)
                            .unwrap_or(0.0),
                        min_standing: seg
                            .get("minStanding")
                            .and_then(Value::as_f64)
                            .unwrap_or(0.0),
                    })
                    .collect()
            })
            .unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn decodes_tolerant_rows_and_leaves_unknown_fields_behind() {
        let raw = json!({"characters": {"pmc": {
            "TradersInfo": {
                "a": {"loyaltyLevel": 2.9, "salesSum": 123.8, "standing": 1.25,
                      "unlocked": true, "nextResupply": 99},
                "broken": {"loyaltyLevel": "3", "salesSum": null, "standing": "x"}
            },
            "RagfairInfo": {"rating": 0.35, "offers": [1]}
        }}});
        let rows = pmc_traders(&raw);
        assert_eq!(rows, vec![
            TraderWireRow { id: "a".into(), loyalty_level: 2, sales_sum: 123, standing: 1.25, unlocked: true },
            TraderWireRow { id: "broken".into(), loyalty_level: 0, sales_sum: 0, standing: 0.0, unlocked: false },
        ]);
        assert_eq!(ragfair_rating(&raw), Some(0.35));
        let missing = json!({"characters": {"pmc": {"TradersInfo": []}}});
        assert!(pmc_traders(&missing).is_empty());
        assert_eq!(ragfair_rating(&missing), None);
    }

    #[test]
    fn decodes_base_levels_without_clamping_or_rounding() {
        let base = json!({"nickname": "Prapor", "avatar": "/a.png", "loyaltyLevels": [
            {"minSalesSum": 100.4, "minStanding": 0.2, "extra": 1},
            {"minSalesSum": "bad"}
        ]});
        let parsed = trader_base(&base);
        assert_eq!(parsed.nickname, "Prapor");
        assert_eq!(parsed.avatar.as_deref(), Some("/a.png"));
        assert_eq!(parsed.levels, vec![
            TraderLevelWire { min_sales_sum: 100.4, min_standing: 0.2 },
            TraderLevelWire { min_sales_sum: 0.0, min_standing: 0.0 },
        ]);
        let empty = trader_base(&json!({"loyaltyLevels": "not-array"}));
        assert!(empty.levels.is_empty() && empty.avatar.is_none() && empty.nickname.is_empty());
    }
}
