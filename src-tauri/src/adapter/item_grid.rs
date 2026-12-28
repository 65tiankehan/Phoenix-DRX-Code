//! 物品/容器模板的网格字段适配。
//!
//! 4.1 起网格用 `cellsH/cellsV`，4.0 及更早用 `CellsH/CellsV`。
//! 角色口袋计数只接受整数；仓库/容器落点基线按浮点数值取整，
//! 这里保留两种既有口径，不在抽取时顺手改变边界行为。

use serde_json::Value;

fn extent_with<'a>(props: &'a Value, number: impl Fn(&'a Value) -> i64) -> (i64, i64) {
    let dim = |lower: &str, upper: &str| -> i64 {
        props
            .get(lower)
            .or_else(|| props.get(upper))
            .map(&number)
            .unwrap_or(0)
    };
    (dim("cellsH", "CellsH"), dim("cellsV", "CellsV"))
}

/// 模板网格的 `(列, 行)`：先小写后大写，数值转 `f64` 后取整（基线仓库口径）。
pub(crate) fn grid_extent(props: &Value) -> (i64, i64) {
    extent_with(props, |v| v.as_f64().unwrap_or(0.0) as i64)
}

/// 同 [`grid_extent`]，但按仓库既有调用口径返回 `(行, 列)`。
pub(crate) fn grid_rows_cols(props: &Value) -> (i64, i64) {
    let (cols, rows) = grid_extent(props);
    (rows, cols)
}

/// 角色口袋口径（对齐参考 `TarkovItem.SlotsCount`）：仅当每个 Grid 的 `_props`
/// 非空才累计 `cellsH × cellsV`；任一缺失按 0；整数读取，不做浮点取整。
pub(crate) fn pocket_slot_capacity(item: &Value) -> i64 {
    let grids = item
        .pointer("/_props/Grids")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let mut sum = 0i64;
    for grid in grids {
        match grid.get("_props") {
            Some(props) if !props.is_null() => {
                let (cols, rows) = extent_with(props, |v| v.as_i64().unwrap_or(0));
                sum += cols * rows;
            }
            _ => return 0,
        }
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn grid_reads_both_key_generations_and_prefers_lowercase() {
        assert_eq!(grid_extent(&json!({"cellsH": 4, "cellsV": 3})), (4, 3));
        assert_eq!(grid_extent(&json!({"CellsH": 5, "CellsV": 2})), (5, 2));
        assert_eq!(
            grid_extent(&json!({"cellsH": 4, "cellsV": 3, "CellsH": 9, "CellsV": 9})),
            (4, 3)
        );
        assert_eq!(grid_rows_cols(&json!({"cellsH": 4.9, "cellsV": 3.8})), (3, 4));
    }

    #[test]
    fn pocket_capacity_keeps_all_or_nothing_rule() {
        let both = json!({"_props": {"Grids": [
            {"_props": {"CellsH": 2, "CellsV": 3}},
            {"_props": {"cellsH": 4, "cellsV": 2}}
        ]}});
        assert_eq!(pocket_slot_capacity(&both), 14);
        let broken = json!({"_props": {"Grids": [
            {"_props": {"cellsH": 4, "cellsV": 2}},
            {"_props": null}
        ]}});
        assert_eq!(pocket_slot_capacity(&broken), 0);
    }
}
