//! 技能页所需的版本形状适配：只读 globals 的武器熟练表。
//!
//! 档案内 `Characters.{side}.Skills.{Common|Mastering}` 的代际键名未变；
//! 现有版本差异在武器熟练表：4.1.6 为 `config.Mastering`，旧形状为
//! `config.mastering`。这里只判断形状并取出原始条目，不计算上限、不夹限、
//! 不读设置，也不接触档案写盘。

use serde_json::Value;

/// 当前技能域实际声明能读的武器熟练表形状（按优先顺序）。
/// 这是数据形状能力，不是 UI 开关或版本号闸门。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MasteringCatalogShape {
    PascalCase,
    LegacyCamelCase,
}

impl MasteringCatalogShape {
    const fn key(self) -> &'static str {
        match self {
            Self::PascalCase => "Mastering",
            Self::LegacyCamelCase => "mastering",
        }
    }
}

pub(crate) const READABLE_MASTERING_SHAPES: [MasteringCatalogShape; 2] = [
    MasteringCatalogShape::PascalCase,
    MasteringCatalogShape::LegacyCamelCase,
];

/// 判断 globals 中武器熟练表键的形状；只按“键是否存在”选，保持原来的
/// `or_else` 语义：大写键存在但类型不对时仍由它遮蔽小写键，不偷偷回退。
pub(crate) fn mastering_catalog_shape(globals: &Value) -> Option<MasteringCatalogShape> {
    READABLE_MASTERING_SHAPES.into_iter().find(|shape| {
        globals
            .pointer(&format!("/config/{}", shape.key()))
            .is_some()
    })
}

/// 单条原始熟练配置。Level2 / Level3 保留库里的数值，点数口径由领域层决定。
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MasteringWireRow {
    pub name: String,
    pub level2: f64,
    pub level3: f64,
    pub templates: Vec<String>,
}

/// 取出所选形状的条目；缺 Name 的异常行跳过，重复 Name 留给领域层按覆盖规则处理。
pub(crate) fn mastering_rows(globals: &Value) -> Vec<MasteringWireRow> {
    let Some(shape) = mastering_catalog_shape(globals) else {
        return Vec::new();
    };
    let Some(rows) = globals
        .pointer(&format!("/config/{}", shape.key()))
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };
    rows.iter()
        .filter_map(|row| {
            let name = row.get("Name")?.as_str()?.to_string();
            let level2 = row.get("Level2").and_then(Value::as_f64).unwrap_or(0.0);
            let level3 = row.get("Level3").and_then(Value::as_f64).unwrap_or(0.0);
            let templates = row
                .get("Templates")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            Some(MasteringWireRow {
                name,
                level2,
                level3,
                templates,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn detects_both_catalog_shapes_and_prefers_pascal_case() {
        let upper = json!({"config": {"Mastering": []}});
        let lower = json!({"config": {"mastering": []}});
        let both = json!({"config": {"mastering": [{"Name": "旧"}], "Mastering": [{"Name": "新"}]}});
        assert_eq!(mastering_catalog_shape(&upper), Some(MasteringCatalogShape::PascalCase));
        assert_eq!(mastering_catalog_shape(&lower), Some(MasteringCatalogShape::LegacyCamelCase));
        assert_eq!(mastering_catalog_shape(&both), Some(MasteringCatalogShape::PascalCase));
        assert_eq!(mastering_rows(&both).iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["新"]);
        assert_eq!(mastering_catalog_shape(&json!({"config": {}})), None);
        let shadowed = json!({"config": {"Mastering": "not-an-array", "mastering": [{"Name": "旧"}]}});
        assert_eq!(mastering_catalog_shape(&shadowed), Some(MasteringCatalogShape::PascalCase));
        assert!(mastering_rows(&shadowed).is_empty());
    }

    #[test]
    fn extracts_raw_rows_without_computing_caps_or_losing_template_order() {
        let globals = json!({"config": {"Mastering": [
            {"Name": "M4", "Level2": 1600.9, "Level3": 2000.2, "Templates": ["m4", 7, "m4a1"]},
            {"Name": "NoLevels"},
            {"Level2": 10},
            {"Name": "BrokenTemplates", "Level2": 1, "Level3": 2, "Templates": "x"}
        ]}});
        let rows = mastering_rows(&globals);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0], MasteringWireRow {
            name: "M4".into(), level2: 1600.9, level3: 2000.2,
            templates: vec!["m4".into(), "m4a1".into()],
        });
        assert_eq!(rows[1], MasteringWireRow {
            name: "NoLevels".into(), level2: 0.0, level3: 0.0, templates: vec![],
        });
        assert!(rows[2].templates.is_empty());
    }
}
