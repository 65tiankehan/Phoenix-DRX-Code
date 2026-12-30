//! Scav 装备 / 口袋页（11-scav）数据服务 —— 与 09 仓库同构，数据源换 characters.scav。
//! - 装备槽：characters.scav.Inventory.items 中 parentId == Inventory.equipment 按
//!   slotId 定位（固定 12 槽 + 口袋特殊槽），行构造复用 stash::item_row（本地化名 /
//!   modded / is_weapon / is_container 口径与 PMC 一致）；
//! - 口袋：容器 = parentId == equipment 且 slotId == "Pockets" 的条目，口袋物品
//!   parentId == 该容器 id；pocketsName 为容器本地化名（口袋子页只读展示）；
//! - 写回（先备份，领域铁律）：RemoveItems（行内删除 / 清空装备共用，含子孙物品
//!   递归清除，参考 FinalRemoveItems）、SetItemLimits（余量/耐久上限编辑，复用仓库
//!   模板资格与范围规则）、MoveInSpecialSlot（特殊槽间合法移动/互换，复用仓库模板
//!   过滤器与保护校验）。全部指针锁定 /characters/scav，不触碰 PMC 库存。

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::AppHandle;

use crate::adapter::scav_wire::scav_inventory;
use crate::backup::backup_before_write;
use crate::profile::{is_safe_id, profiles_dir, SaveResult};
use crate::stash::{
    collect_subtree, is_pocket_cell_item, item_row, locales_table, move_in_special_slot_at,
    read_special_slots, set_item_limits_at, EquipSlotRow, ItemLimitsInput, ItemsDb, StashItemRow,
    EQUIP_SLOTS,
};

/// Scav 页全量数据（装备槽 + 口袋）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScavData {
    pub equipment: Vec<EquipSlotRow>,
    pub pockets: Vec<StashItemRow>,
    /// SPT 5 口袋容器下的 SpecialSlot*（与 PMC 仓库同一投影口径；可单独删除）
    pub special_slots: Vec<EquipSlotRow>,
    /// 口袋容器本地化名（口袋子页 vcard 只读展示）
    pub pockets_name: String,
}

/// 写回操作：删除 / 编辑余量上限 / 特殊槽移动互换；全部只作用于 characters.scav 库存。
#[derive(Debug, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum ScavOp {
    RemoveItems {
        ids: Vec<String>,
    },
    SetItemLimits {
        id: String,
        #[serde(default)]
        current: Option<f64>,
        #[serde(default)]
        maximum: Option<f64>,
    },
    MoveInSpecialSlot {
        id: String,
        slot: String,
    },
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScavSaveData {
    pub ops: Vec<ScavOp>,
}

/// Scav 页全量数据（档案缺失或不可读时为 None）
pub fn load_scav(app: &AppHandle, id: &str) -> Option<ScavData> {
    if !is_safe_id(id) {
        return None;
    }
    let dir = profiles_dir(app)?;
    let raw: Value =
        serde_json::from_str(&fs::read_to_string(Path::new(&dir).join(format!("{}.json", id))).ok()?)
            .ok()?;
    let inv = scav_inventory(&raw)?;
    let items_raw = inv.items;
    // 口袋列表用物品 id 做 `{#each}` 的 key，重复会整页崩（同任务页事故），读侧先收敛
    let items_owned = crate::stash::dedupe_items(items_raw);
    let items = &items_owned;
    let equip_id = inv.equipment_id.unwrap_or("");

    let lang = crate::server::data_language(app, Some(&raw));
    let names = locales_table(app, &lang);
    let db = ItemsDb::load(app, names.as_ref());

    let row_of = |it: &Value| -> Option<StashItemRow> {
        Some(item_row(
            it.get("_id")?.as_str()?,
            it.get("_tpl")?.as_str()?,
            Some(it),
            &db,
        ))
    };

    // 装备槽：固定槽序逐槽找 parentId == equipment 的物品
    let equipment: Vec<EquipSlotRow> = EQUIP_SLOTS
        .iter()
        .map(|slot| EquipSlotRow {
            slot: slot.to_string(),
            item: items
                .iter()
                .find(|it| {
                    it.get("parentId").and_then(|v| v.as_str()) == Some(equip_id)
                        && it.get("slotId").and_then(|v| v.as_str()) == Some(*slot)
                })
                .and_then(row_of),
        })
        .collect();

    // 口袋容器：parentId == equipment 且 slotId == "Pockets"
    let (pockets_id, pockets_name) = items
        .iter()
        .find(|it| {
            it.get("parentId").and_then(|v| v.as_str()) == Some(equip_id)
                && it.get("slotId").and_then(|v| v.as_str()) == Some("Pockets")
        })
        .map(|it| {
            (
                it.get("_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                it.get("_tpl")
                    .and_then(|v| v.as_str())
                    .map(|tpl| db.name(tpl))
                    .unwrap_or_default(),
            )
        })
        .unwrap_or_else(|| (String::new(), String::new()));

    // 口袋：parentId == Pockets 物品 id 的条目
    let pockets: Vec<StashItemRow> = items
        .iter()
        .filter(|it| is_pocket_cell_item(it, &pockets_id))
        .filter_map(row_of)
        .collect();

    Some(ScavData {
        equipment,
        pockets,
        special_slots: read_special_slots(items, &pockets_id, &db),
        pockets_name,
    })
}

/// Scav 自己的口袋容器 id：只认 characters.scav.Inventory.equipment 下 slotId == "Pockets"
/// 的条目；不借用 PMC 的口袋，也不信任前端传入的容器 id。
pub(crate) fn scav_pockets_id(raw: &Value) -> Option<String> {
    let inv = scav_inventory(raw)?;
    let equip_id = inv.equipment_id?;
    inv.items
        .iter()
        .find(|it| {
            it.get("parentId").and_then(Value::as_str) == Some(equip_id)
                && it.get("slotId").and_then(Value::as_str) == Some("Pockets")
        })
        .and_then(|it| it.get("_id").and_then(Value::as_str))
        .map(str::to_string)
}

const SCAV_ITEMS: &str = "/characters/scav/Inventory/items";

/// 在内存里按顺序执行 Scav 操作；任何一条校验失败立即返回错误，调用方不会写盘。
pub(crate) fn apply_scav_ops(
    raw: &mut Value,
    ops: &[ScavOp],
    db: &ItemsDb,
) -> Result<(), String> {
    for op in ops {
        match op {
            ScavOp::RemoveItems { ids } => {
                let items = raw
                    .pointer_mut(SCAV_ITEMS)
                    .and_then(|v| v.as_array_mut())
                    .ok_or("Inventory.items 缺失")?;
                let kill = {
                    let snapshot: Vec<Value> = items.clone();
                    collect_subtree(ids, &snapshot)
                };
                items.retain(|it| {
                    it.get("_id")
                        .and_then(|v| v.as_str())
                        .map(|x| !kill.contains(x))
                        .unwrap_or(true)
                });
            }
            ScavOp::SetItemLimits {
                id,
                current,
                maximum,
            } => set_item_limits_at(
                raw,
                SCAV_ITEMS,
                id,
                &ItemLimitsInput {
                    current: *current,
                    maximum: *maximum,
                },
                db,
            )?,
            ScavOp::MoveInSpecialSlot { id, slot } => {
                let pockets_id = scav_pockets_id(raw).ok_or("当前档案没有口袋")?;
                move_in_special_slot_at(raw, SCAV_ITEMS, &pockets_id, id, slot, db)?;
            }
        }
    }
    Ok(())
}

/// Scav 页写回：先在内存完成全部校验/修改，再强制备份（领域铁律）并原子替换。
pub(crate) fn next_scav_value(
    raw: &Value,
    ops: &[ScavOp],
    db: &ItemsDb,
) -> Result<Option<Value>, String> {
    let mut updated = raw.clone();
    apply_scav_ops(&mut updated, ops, db)?;
    Ok((updated != *raw).then_some(updated))
}

pub fn save_scav(app: &AppHandle, id: &str, data: &ScavSaveData) -> Result<SaveResult, String> {
    if !is_safe_id(id) {
        return Err(format!("Invalid profile id: {}", id));
    }
    let dir = profiles_dir(app).ok_or_else(|| "未选择 SPT 服务器".to_string())?;
    let path = Path::new(&dir).join(format!("{}.json", id));
    let txt = fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let raw: Value = serde_json::from_str(&txt).map_err(|e| e.to_string())?;

    // 余量/上限与特殊槽移动都要对照当前服务器模板规则；与仓库保存同一套加载口径。
    let lang = crate::server::data_language(app, Some(&raw));
    let names = locales_table(app, &lang);
    let db = ItemsDb::load(app, names.as_ref());
    // 空操作、重复删除或不改变字节的编辑：校验照跑，但没有变化就不占备份也不重写徽标。
    let Some(updated) = next_scav_value(&raw, &data.ops, &db)? else {
        return Ok(SaveResult { backup_path: None });
    };

    let out = serde_json::to_string(&updated).map_err(|e| e.to_string())?;
    // 先在内存完成全部校验/删除，只有确实要原子替换前才做写前备份。
    let backup_path = backup_before_write(app, &path)?;
    crate::atomic::write_atomic(&path, out).map_err(|e| e.to_string())?;
    Ok(SaveResult {
        backup_path: backup_path.map(|p| p.to_string_lossy().to_string()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const DB_JSON: &str = r#"{
      "ARMOR": { "_props": { "Width": 1, "Height": 1, "MaxDurability": 100 } },
      "MED": { "_props": { "Width": 1, "Height": 1, "MaxHpResource": 400 } },
      "FUEL": { "_props": { "Width": 1, "Height": 1, "Resource": 100, "MaxResource": 100 } },
      "PROT": { "_props": { "Width": 1, "Height": 1, "IsUnremovable": true } },
      "POCKETS": { "_props": { "Width": 1, "Height": 1, "Grids": [
          { "_props": { "cellsH": 1, "cellsV": 1, "name": "pocket1" } }
        ], "Slots": [
          { "_name": "SpecialSlot1", "_props": { "filters": [ { "Filter": ["ARMOR", "MED", "PROT"], "ExcludedFilter": [] } ] } },
          { "_name": "SpecialSlot2", "_props": { "filters": [ { "Filter": ["ARMOR", "PROT"], "ExcludedFilter": [] } ] } },
          { "_name": "SpecialSlot3", "_props": { "filters": [ { "Filter": ["MED"], "ExcludedFilter": [] } ] } }
        ] } }
    }"#;

    fn test_db() -> (std::path::PathBuf, ItemsDb) {
        // 测试夹具落在工程 target 下，避开宿主对系统临时目录的写入限制。
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("phx-scav-special-db-{}-{}", std::process::id(), nanos));
        fs::create_dir_all(dir.join("templates")).expect("建模板目录");
        crate::atomic::write_atomic(dir.join("templates").join("items.json"), DB_JSON)
            .expect("写模板");
        let db = ItemsDb::load_from(&dir, None);
        (dir, db)
    }

    fn scav_item(id: &str, tpl: &str, slot: &str, upd: Value) -> Value {
        json!({
            "_id": id, "_tpl": tpl, "parentId": "S_POCKETS", "slotId": slot,
            "upd": upd,
            "keep": { "deep": [1, 2, 3] }
        })
    }

    fn armor_item(id: &str, slot: &str) -> Value {
        scav_item(
            id,
            "ARMOR",
            slot,
            json!({ "Repairable": { "Durability": 37.5, "MaxDurability": 80, "Keep": 7 }, "StackObjectsCount": 1 }),
        )
    }

    /// PMC 与 Scav 各自有一套库存；同名物品 id 用来证明 Scav 的写操作不会误伤 PMC。
    fn scav_raw(scav_special: Vec<Value>, extra_scav: Vec<Value>) -> Value {
        let mut scav_items = vec![
            json!({ "_id": "S_EQUIP", "_tpl": "POCKETS", "parentId": "S_ROOT", "slotId": "Equipment" }),
            json!({ "_id": "S_POCKETS", "_tpl": "POCKETS", "parentId": "S_EQUIP", "slotId": "Pockets" }),
            json!({ "_id": "S_P1", "_tpl": "ARMOR", "parentId": "S_POCKETS", "slotId": "pocket1" }),
        ];
        scav_items.extend(scav_special);
        scav_items.extend(extra_scav);
        json!({
            "meta": { "unknownTop": [1, 2, 3] },
            "characters": {
                "pmc": { "Inventory": {
                    "equipment": "P_EQUIP",
                    "items": [
                        { "_id": "P_EQUIP", "_tpl": "POCKETS", "parentId": "P_ROOT", "slotId": "Equipment" },
                        { "_id": "P_POCKETS", "_tpl": "POCKETS", "parentId": "P_EQUIP", "slotId": "Pockets" },
                        { "_id": "ARMOR", "_tpl": "ARMOR", "parentId": "P_POCKETS", "slotId": "SpecialSlot1",
                          "upd": { "Repairable": { "Durability": 11, "MaxDurability": 50, "PMCKeep": true } } },
                        { "_id": "MED", "_tpl": "MED", "parentId": "P_POCKETS", "slotId": "SpecialSlot2",
                          "upd": { "MedKit": { "HpResource": 12.5 } } }
                    ]
                } },
                "scav": { "Inventory": { "equipment": "S_EQUIP", "items": scav_items } }
            }
        })
    }

    fn scav_items(raw: &Value) -> &Vec<Value> {
        raw.pointer(SCAV_ITEMS).unwrap().as_array().unwrap()
    }

    fn find_item<'a>(raw: &'a Value, id: &str) -> &'a Value {
        scav_items(raw)
            .iter()
            .find(|x| x.get("_id").and_then(Value::as_str) == Some(id))
            .unwrap()
    }

    fn limits(id: &str, current: Option<f64>, maximum: Option<f64>) -> ScavOp {
        ScavOp::SetItemLimits {
            id: id.to_string(),
            current,
            maximum,
        }
    }

    fn move_op(id: &str, slot: &str) -> ScavOp {
        ScavOp::MoveInSpecialSlot {
            id: id.to_string(),
            slot: slot.to_string(),
        }
    }

    #[test]
    fn scav_ops_accept_camel_case_payload() {
        let d: ScavSaveData = serde_json::from_str(
            r#"{"ops":[
                {"op":"removeItems","ids":["x"]},
                {"op":"setItemLimits","id":"a","current":50.5,"maximum":80},
                {"op":"moveInSpecialSlot","id":"x","slot":"SpecialSlot2"}
            ]}"#,
        )
        .expect("Scav 新操作应接受前端 camelCase 输入");
        assert!(matches!(&d.ops[0], ScavOp::RemoveItems { ids } if ids == &vec!["x".to_string()]));
        assert!(matches!(
            &d.ops[1],
            ScavOp::SetItemLimits { id, current: Some(c), maximum: Some(m) }
                if id == "a" && (*c - 50.5).abs() < 1e-9 && (*m - 80.0).abs() < 1e-9
        ));
        assert!(matches!(
            &d.ops[2],
            ScavOp::MoveInSpecialSlot { id, slot } if id == "x" && slot == "SpecialSlot2"
        ));
        let only_max: ScavSaveData =
            serde_json::from_str(r#"{"ops":[{"op":"setItemLimits","id":"a","maximum":60}]}"#)
                .unwrap();
        assert!(matches!(
            &only_max.ops[0],
            ScavOp::SetItemLimits { current: None, maximum: Some(m), .. } if (*m - 60.0).abs() < 1e-9
        ));
    }

    #[test]
    fn scav_pockets_id_is_resolved_from_scav_inventory_only() {
        let raw = scav_raw(vec![armor_item("x", "SpecialSlot1")], vec![]);
        assert_eq!(scav_pockets_id(&raw).as_deref(), Some("S_POCKETS"));
        let mut no_pockets = raw.clone();
        no_pockets["characters"]["scav"]["Inventory"]["items"]
            .as_array_mut()
            .unwrap()
            .retain(|it| it["_id"] != "S_POCKETS");
        assert_eq!(scav_pockets_id(&no_pockets), None);
        let mut no_equip = raw.clone();
        no_equip["characters"]["scav"]["Inventory"]
            .as_object_mut()
            .unwrap()
            .remove("equipment");
        assert_eq!(scav_pockets_id(&no_equip), None);
        let mut no_scav = raw.clone();
        no_scav["characters"].as_object_mut().unwrap().remove("scav");
        assert_eq!(scav_pockets_id(&no_scav), None);
    }

    #[test]
    fn scav_limit_edit_only_touches_scav_target_and_keeps_unknown_fields() {
        let (dir, db) = test_db();
        let base = scav_raw(vec![armor_item("ARMOR", "SpecialSlot1")], vec![]);
        let mut raw = base.clone();
        apply_scav_ops(
            &mut raw,
            &[limits("ARMOR", Some(60.5), Some(64.25))],
            &db,
        )
        .expect("Scav 护甲耐久编辑应成功");
        assert_eq!(
            find_item(&raw, "ARMOR")["upd"],
            json!({ "Repairable": { "Durability": 60.5, "MaxDurability": 64.25, "Keep": 7 }, "StackObjectsCount": 1 })
        );
        assert_eq!(find_item(&raw, "ARMOR")["keep"], base["characters"]["scav"]["Inventory"]["items"][3]["keep"]);
        assert_eq!(raw["meta"], base["meta"], "顶层未知数据原样保留");
        assert_eq!(
            raw.pointer("/characters/pmc/Inventory/items").unwrap(),
            base.pointer("/characters/pmc/Inventory/items").unwrap(),
            "Scav 编辑不得改动 PMC 同 id 物品"
        );

        apply_scav_ops(&mut raw, &[limits("ARMOR", None, Some(70.0))], &db).unwrap();
        assert_eq!(find_item(&raw, "ARMOR")["upd"]["Repairable"]["Durability"], json!(60.5));
        assert_eq!(find_item(&raw, "ARMOR")["upd"]["Repairable"]["MaxDurability"], json!(70));
        apply_scav_ops(&mut raw, &[limits("ARMOR", Some(0.0), None)], &db).unwrap();
        assert_eq!(find_item(&raw, "ARMOR")["upd"]["Repairable"], json!({ "Durability": 0, "MaxDurability": 70, "Keep": 7 }));

        for (current, maximum) in [
            (Some(70.25), Some(70.0)),
            (Some(-0.01), None),
            (None, Some(100.5)),
            (None, Some(0.0)),
            (Some(f64::NAN), None),
            (Some(f64::INFINITY), None),
        ] {
            let before = raw.clone();
            assert!(
                apply_scav_ops(&mut raw.clone(), &[limits("ARMOR", current, maximum)], &db).is_err(),
                "应拒绝 current={current:?} maximum={maximum:?}"
            );
            let _ = before;
        }
        assert!(apply_scav_ops(&mut raw, &[limits("MISSING", Some(1.0), None)], &db).is_err());
        assert!(apply_scav_ops(&mut raw, &[limits("S_P1", Some(50.0), Some(60.0))], &db).is_err(), "普通无耐久物品没有可编辑上限");
        assert!(apply_scav_ops(&mut raw, &[limits("ARMOR", None, None)], &db).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn scav_limit_edit_handles_medical_and_resource_with_fixed_maximum() {
        let (dir, db) = test_db();
        let base = scav_raw(
            vec![
                scav_item("MED", "MED", "SpecialSlot3", json!({ "MedKit": { "HpResource": 50.5, "Keep": 8 }, "Extra": { "K": 9 } })),
                scav_item("FUEL", "FUEL", "SpecialSlot1", json!({ "Resource": { "Value": 25.5, "UnitsConsumed": 74.5, "Keep": 10 } })),
            ],
            vec![],
        );
        let mut raw = base.clone();
        apply_scav_ops(&mut raw, &[limits("MED", Some(33.25), Some(400.0))], &db).unwrap();
        assert_eq!(find_item(&raw, "MED")["upd"], json!({ "MedKit": { "HpResource": 33.25, "Keep": 8 }, "Extra": { "K": 9 } }));
        apply_scav_ops(&mut raw, &[limits("FUEL", Some(75.25), None)], &db).unwrap();
        assert_eq!(
            find_item(&raw, "FUEL")["upd"],
            json!({ "Resource": { "Value": 75.25, "UnitsConsumed": 74.5, "Keep": 10 } })
        );
        apply_scav_ops(&mut raw, &[limits("FUEL", Some(0.0), Some(100.0))], &db).unwrap();
        assert_eq!(find_item(&raw, "FUEL")["upd"]["Resource"]["Value"], json!(0));
        assert_eq!(
            raw.pointer("/characters/pmc/Inventory/items").unwrap(),
            base.pointer("/characters/pmc/Inventory/items").unwrap(),
            "医疗/资源编辑同样不得改动 PMC"
        );

        for op in [
            limits("MED", Some(0.0), None),
            limits("MED", Some(400.5), None),
            limits("MED", Some(100.0), Some(500.0)),
            limits("FUEL", Some(100.5), None),
            limits("FUEL", Some(-0.1), None),
            limits("FUEL", Some(50.0), Some(90.0)),
            limits("MED", None, Some(300.0)),
        ] {
            assert!(apply_scav_ops(&mut raw.clone(), &[op], &db).is_err());
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn scav_special_slot_moves_and_swaps_only_within_scav_and_respects_template_rules() {
        let (dir, db) = test_db();
        // 空槽：ARMOR 从槽 1 进槽 2，只改 slotId。
        let base = scav_raw(vec![armor_item("ARMOR", "SpecialSlot1")], vec![]);
        let mut raw = base.clone();
        apply_scav_ops(&mut raw, &[move_op("ARMOR", "SpecialSlot2")], &db).expect("同族过滤器允许进槽 2");
        let moved = find_item(&raw, "ARMOR");
        assert_eq!(moved["slotId"], "SpecialSlot2");
        let mut expected = armor_item("ARMOR", "SpecialSlot2");
        assert_eq!(moved, &mut expected, "只允许 slotId 变化，upd / 自定义字段 / parentId 原样保留");
        assert_eq!(find_item(&raw, "S_P1")["slotId"], "pocket1");
        assert_eq!(scav_items(&raw).len(), 4);
        assert_eq!(raw["meta"], base["meta"]);
        assert_eq!(
            raw.pointer("/characters/pmc/Inventory/items").unwrap(),
            base.pointer("/characters/pmc/Inventory/items").unwrap(),
            "Scav 特殊槽移动不得改动 PMC 库存"
        );

        // 占用槽：ARMOR(槽1) 与 MED(槽2) 双向合法才互换。
        let base = scav_raw(
            vec![
                armor_item("ARMOR", "SpecialSlot1"),
                scav_item("MED", "MED", "SpecialSlot2", json!({ "MedKit": { "HpResource": 50.5, "Keep": 8 } })),
            ],
            vec![],
        );
        let mut raw = base.clone();
        apply_scav_ops(&mut raw, &[move_op("ARMOR", "SpecialSlot2")], &db).expect("双向合法应互换");
        assert_eq!(find_item(&raw, "ARMOR")["slotId"], "SpecialSlot2");
        let med = find_item(&raw, "MED");
        assert_eq!(med["slotId"], "SpecialSlot1");
        assert_eq!(med["upd"], base["characters"]["scav"]["Inventory"]["items"][4]["upd"]);
        assert_eq!(med["keep"], base["characters"]["scav"]["Inventory"]["items"][4]["keep"]);
        assert_eq!(
            raw.pointer("/characters/pmc/Inventory/items").unwrap(),
            base.pointer("/characters/pmc/Inventory/items").unwrap()
        );

        // MED 在槽 1 去槽 3（空槽，槽 3 只收 MED）合法；ARMOR 去槽 3 不合法。
        let mut raw = base.clone();
        apply_scav_ops(&mut raw, &[move_op("MED", "SpecialSlot3")], &db).expect("MED 进槽 3");
        assert_eq!(find_item(&raw, "MED")["slotId"], "SpecialSlot3");
        assert_eq!(find_item(&raw, "ARMOR")["slotId"], "SpecialSlot1");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn scav_special_slot_move_rejects_invalid_protected_dirty_and_cross_role_data() {
        let (dir, db) = test_db();
        let base = scav_raw(
            vec![
                armor_item("ARMOR", "SpecialSlot1"),
                scav_item("PROT", "PROT", "SpecialSlot2", json!({ "StackObjectsCount": 1 })),
            ],
            vec![],
        );

        let bad_ops = vec![
            (move_op("ARMOR", "SpecialSlot3"), "不符合"),
            (move_op("PROT", "SpecialSlot1"), "绑定"),
            (move_op("S_P1", "SpecialSlot1"), "只有特殊槽"),
            (move_op("ARMOR", "pocket1"), "没有这个特殊槽"),
            (move_op("ARMOR", "SpecialSlot9"), "没有这个特殊槽"),
            (move_op("MISSING", "SpecialSlot2"), "不在特殊槽"),
        ];
        for (op, needle) in bad_ops {
            let mut raw = base.clone();
            let err = apply_scav_ops(&mut raw, &[op], &db).expect_err("应拒绝非法换位");
            assert!(err.contains(needle), "错误信息应含 {needle}，实际: {err}");
            assert_eq!(raw, base, "拒绝时内存档保持不变");
        }

        let mut dup = scav_raw(
            vec![
                armor_item("ARMOR", "SpecialSlot1"),
                armor_item("ARMOR", "SpecialSlot2"),
            ],
            vec![],
        );
        let before = dup.clone();
        let err = apply_scav_ops(&mut dup, &[move_op("ARMOR", "SpecialSlot2")], &db).unwrap_err();
        assert!(err.contains("重复"), "{err}");
        assert_eq!(dup, before);

        let mut dirty = scav_raw(
            vec![
                armor_item("ARMOR", "SpecialSlot1"),
                scav_item("Y1", "MED", "SpecialSlot2", json!({ "MedKit": { "HpResource": 10 } })),
                scav_item("Y2", "MED", "SpecialSlot2", json!({ "MedKit": { "HpResource": 20 } })),
            ],
            vec![],
        );
        let before = dirty.clone();
        let err = apply_scav_ops(&mut dirty, &[move_op("ARMOR", "SpecialSlot2")], &db).unwrap_err();
        assert!(err.contains("目标槽位数据异常"), "{err}");
        assert_eq!(dirty, before);

        let mut no_pockets = base.clone();
        no_pockets["characters"]["scav"]["Inventory"]["items"]
            .as_array_mut()
            .unwrap()
            .retain(|it| it["_id"] != "S_POCKETS");
        let before = no_pockets.clone();
        let err = apply_scav_ops(&mut no_pockets, &[move_op("ARMOR", "SpecialSlot2")], &db).unwrap_err();
        assert_eq!(err, "当前档案没有口袋");
        assert_eq!(no_pockets, before);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn scav_remove_items_still_removes_scav_subtree_and_preserves_pmc() {
        let (dir, db) = test_db();
        let base = scav_raw(
            vec![
                armor_item("ARMOR", "SpecialSlot1"),
                json!({ "_id": "CHILD", "_tpl": "MED", "parentId": "ARMOR", "slotId": "mod_scope" }),
            ],
            vec![],
        );
        let mut raw = base.clone();
        apply_scav_ops(
            &mut raw,
            &[ScavOp::RemoveItems { ids: vec!["ARMOR".into()] }],
            &db,
        )
        .unwrap();
        let ids: Vec<&str> = scav_items(&raw).iter().filter_map(|it| it["_id"].as_str()).collect();
        assert!(!ids.contains(&"ARMOR"));
        assert!(!ids.contains(&"CHILD"), "子孙物品一并删除");
        assert!(ids.contains(&"S_POCKETS") && ids.contains(&"S_P1"));
        assert_eq!(
            raw.pointer("/characters/pmc/Inventory/items").unwrap(),
            base.pointer("/characters/pmc/Inventory/items").unwrap()
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn scav_noop_or_missing_target_returns_no_candidate_and_real_edit_is_pure() {
        let (dir, db) = test_db();
        let raw = scav_raw(vec![armor_item("ARMOR", "SpecialSlot1")], vec![]);
        let before = raw.clone();
        assert!(next_scav_value(&raw, &[], &db).unwrap().is_none());
        assert!(next_scav_value(
            &raw,
            &[ScavOp::RemoveItems { ids: vec!["NO_SUCH_ITEM".into()] }],
            &db
        ).unwrap().is_none(), "未命中任何物品不应占备份");
        let changed = next_scav_value(
            &raw,
            &[ScavOp::RemoveItems { ids: vec!["ARMOR".into()] }],
            &db
        ).unwrap().expect("真实删除应产生新候选");
        assert!(!scav_items(&changed).iter().any(|it| it["_id"] == "ARMOR"));
        assert_eq!(raw, before, "纯计算不修改调用方输入");
        assert!(next_scav_value(&raw, &[move_op("NO_SUCH_ITEM", "SpecialSlot2")], &db).is_err());
        let _ = fs::remove_dir_all(&dir);
    }
}
