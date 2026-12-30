//! Scav 档案读取形状适配：只认 `characters.scav.Inventory.{equipment,items}`。
//! 不读取 PMC，不构造展示行，不执行任何写盘或模板规则；重复 id 收敛仍由领域层负责。

use serde_json::Value;

#[derive(Debug, Clone, Copy)]
pub(crate) struct ScavInventoryWire<'a> {
    pub equipment_id: Option<&'a str>,
    pub items: &'a [Value],
}

/// `Inventory.items` 必须是数组；`equipment` 缺失/错类型保留旧口径的空 id。
pub(crate) fn scav_inventory(raw: &Value) -> Option<ScavInventoryWire<'_>> {
    let inv = raw.pointer("/characters/scav/Inventory")?;
    Some(ScavInventoryWire {
        equipment_id: inv.get("equipment").and_then(Value::as_str),
        items: inv.get("items")?.as_array()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_only_scav_inventory_and_tolerates_missing_equipment() {
        let raw = json!({"characters": {
            "pmc": {"Inventory": {"equipment": "P", "items": [{"_id": "PMC"}]}},
            "scav": {"Inventory": {"items": [{"_id": "S"}]}}
        }});
        let inv = scav_inventory(&raw).unwrap();
        assert_eq!(inv.equipment_id, None);
        assert_eq!(inv.items.len(), 1);
        assert_eq!(inv.items[0]["_id"], "S");
        assert!(scav_inventory(&json!({"characters": {"scav": {"Inventory": {"items": {}}}}})).is_none());
        assert!(scav_inventory(&json!({"characters": {"pmc": {"Inventory": {"items": []}}}})).is_none());
    }
}
