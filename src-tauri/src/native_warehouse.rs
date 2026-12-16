//! 5.0 原生仓库只读视图。
//!
//! 这里只把**已识别 5.0 存档里的原始树**如实投影成可画的格子：不写盘、不创建备份或
//! journal，也不把实验写白名单的资格当作授权。带配件、容器、旋转或字段损坏的记录仍
//! 保留在明细里，但不拿模板尺寸猜测运行时几何，`renderable` 保持 false。

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use serde::Serialize;
use serde_json::{Map, Value};
use tauri::AppHandle;

use crate::native::{self, Access};

pub const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WarehouseIssue {
    pub code: String,
    pub item_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WarehouseItem {
    pub item_id: String,
    pub template_id: String,
    pub name: String,
    pub name_resolved: bool,
    pub slot_id: String,
    pub x: Option<i64>,
    pub y: Option<i64>,
    pub rotation: Option<i64>,
    /// 模板静态尺寸，仅用于只读展示；不声称带配件时的运行时真实占地。
    pub template_width: Option<i64>,
    pub template_height: Option<i64>,
    pub stack_count: Option<i64>,
    pub max_count: Option<i64>,
    pub count_missing: bool,
    /// 仅表示“可安全画在只读网格中”，绝不表示可移动、可拆叠或可写。
    pub renderable: bool,
    pub issue_codes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WarehouseRole {
    pub role: String,
    /// ready / no_stash / malformed
    pub state: String,
    pub container_id: Option<String>,
    pub container_template_id: Option<String>,
    pub container_name: Option<String>,
    pub cols: Option<i64>,
    pub rows: Option<i64>,
    pub items: Vec<WarehouseItem>,
    pub issues: Vec<WarehouseIssue>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WarehouseView {
    pub schema_version: u32,
    pub profile_sha256: String,
    pub roles: Vec<WarehouseRole>,
}

fn issue(code: &str, item_id: Option<&str>) -> WarehouseIssue {
    WarehouseIssue {
        code: code.to_string(),
        item_id: item_id.map(str::to_string),
    }
}

fn failed_role(role: &str, code: &str) -> WarehouseRole {
    WarehouseRole {
        role: role.to_string(),
        state: "malformed".to_string(),
        container_id: None,
        container_template_id: None,
        container_name: None,
        cols: None,
        rows: None,
        items: Vec::new(),
        issues: vec![issue(code, None)],
    }
}

fn name_for(
    tpl: &str,
    templates: &Map<String, Value>,
    locale: Option<&Map<String, Value>>,
) -> (String, bool) {
    if let Some(name) = locale
        .and_then(|m| {
            m.get(&format!("{tpl} Name"))
                .or_else(|| m.get(&format!("{tpl} ShortName")))
        })
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return (name.to_string(), true);
    }
    if let Some(name) = templates
        .get(tpl)
        .and_then(|t| t.get("_name"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return (name.to_string(), true);
    }
    (tpl.to_string(), false)
}

fn positive_i64(value: Option<&Value>) -> Option<i64> {
    value.and_then(Value::as_i64).filter(|n| *n > 0)
}

fn integer(value: Option<&Value>) -> Option<i64> {
    value.and_then(Value::as_i64)
}

fn overlaps(a: &WarehouseItem, b: &WarehouseItem) -> bool {
    match (
        a.x,
        a.y,
        a.template_width,
        a.template_height,
        b.x,
        b.y,
        b.template_width,
        b.template_height,
    ) {
        (Some(ax), Some(ay), Some(aw), Some(ah), Some(bx), Some(by), Some(bw), Some(bh)) => {
            ax < bx.saturating_add(bw)
                && bx < ax.saturating_add(aw)
                && ay < by.saturating_add(bh)
                && by < ay.saturating_add(ah)
        }
        _ => false,
    }
}

fn inspect_role(
    raw: &Value,
    role: &str,
    templates: &Map<String, Value>,
    locale: Option<&Map<String, Value>>,
) -> WarehouseRole {
    let Some(inventory) = raw
        .pointer(&format!("/characters/{role}/Inventory"))
        .and_then(Value::as_object)
    else {
        return failed_role(role, "inventory_missing");
    };
    let stash_id = match inventory.get("stash") {
        None | Some(Value::Null) => {
            return WarehouseRole {
                role: role.to_string(),
                state: "no_stash".to_string(),
                container_id: None,
                container_template_id: None,
                container_name: None,
                cols: None,
                rows: None,
                items: Vec::new(),
                issues: Vec::new(),
            };
        }
        Some(Value::String(id)) if !id.is_empty() => id.clone(),
        Some(_) => return failed_role(role, "stash_reference_invalid"),
    };
    let Some(records) = inventory.get("items").and_then(Value::as_array) else {
        return failed_role(role, "inventory_items_invalid");
    };
    let root_matches: Vec<&Value> = records
        .iter()
        .filter(|it| it.get("_id").and_then(Value::as_str) == Some(stash_id.as_str()))
        .collect();
    if root_matches.len() != 1 {
        return failed_role(
            role,
            if root_matches.is_empty() {
                "stash_root_missing"
            } else {
                "duplicate_item_id"
            },
        );
    }
    let root_template = root_matches[0]
        .get("_tpl")
        .and_then(Value::as_str)
        .unwrap_or("");
    let Some(props) = templates
        .get(root_template)
        .and_then(|t| t.get("_props"))
        .and_then(Value::as_object)
    else {
        return failed_role(role, "container_template_missing");
    };
    let Some(grids) = props.get("Grids").and_then(Value::as_array) else {
        return failed_role(role, "container_grid_missing");
    };
    let hideout: Vec<&Value> = grids
        .iter()
        .filter(|g| g.get("_name").and_then(Value::as_str) == Some("hideout"))
        .collect();
    if hideout.len() != 1 {
        return failed_role(
            role,
            if hideout.is_empty() {
                "container_grid_missing"
            } else {
                "container_grid_ambiguous"
            },
        );
    }
    let grid = hideout[0].get("_props").and_then(Value::as_object);
    let cols = grid.and_then(|g| positive_i64(g.get("cellsH")).filter(|n| *n <= 1000));
    let rows = grid.and_then(|g| positive_i64(g.get("cellsV")).filter(|n| *n <= 1000));
    let (Some(cols), Some(rows)) = (cols, rows) else {
        return failed_role(role, "container_grid_invalid");
    };

    // 只用同角色仓库根的直接子项。容量来自根模板，不从最大坐标反推。
    let direct: Vec<&Value> = records
        .iter()
        .filter(|it| {
            it.get("parentId").and_then(Value::as_str) == Some(stash_id.as_str())
                && it.get("slotId").and_then(Value::as_str) == Some("hideout")
        })
        .collect();
    let mut seen: HashSet<&str> = HashSet::new();
    for it in &direct {
        let Some(id) = it
            .get("_id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            return failed_role(role, "item_id_invalid");
        };
        if !seen.insert(id) {
            return failed_role(role, "duplicate_item_id");
        }
    }

    let (container_name, _) = name_for(root_template, templates, locale);
    let mut items: Vec<WarehouseItem> = Vec::with_capacity(direct.len());
    let mut issues: Vec<WarehouseIssue> = Vec::new();
    for it in direct {
        let item_id = it
            .get("_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let template_id = it
            .get("_tpl")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let tpl = templates.get(&template_id);
        let props = tpl.and_then(|t| t.get("_props")).and_then(Value::as_object);
        let (name, name_resolved) = name_for(&template_id, templates, locale);
        let slot_id = it
            .get("slotId")
            .and_then(Value::as_str)
            .unwrap_or("hideout")
            .to_string();
        let location = it.get("location").and_then(Value::as_object);
        let x = match integer(location.and_then(|l| l.get("x"))) {
            Some(n) if n >= 0 && n < cols => Some(n),
            _ => None,
        };
        let y = match integer(location.and_then(|l| l.get("y"))) {
            Some(n) if n >= 0 && n < rows => Some(n),
            _ => None,
        };
        let rotation = integer(location.and_then(|l| l.get("r"))).filter(|n| *n >= 0 && *n <= 3);
        let width = props.and_then(|p| positive_i64(p.get("Width")).filter(|n| *n <= 1000));
        let height = props.and_then(|p| positive_i64(p.get("Height")).filter(|n| *n <= 1000));
        let max_count = props.and_then(|p| positive_i64(p.get("StackMaxSize")));
        let mut codes: Vec<String> = Vec::new();
        if tpl.is_none() {
            codes.push("missing_template".to_string());
        }
        if location.is_none() || x.is_none() || y.is_none() || rotation.is_none() {
            codes.push("location_invalid".to_string());
        }
        if !name_resolved {
            codes.push("name_unresolved".to_string());
        }
        let mut count_missing = false;
        let stack_count = match it.get("upd") {
            None | Some(Value::Null) => {
                count_missing = true;
                Some(1)
            }
            Some(Value::Object(upd)) => match upd.get("StackObjectsCount") {
                None => {
                    count_missing = true;
                    Some(1)
                }
                Some(Value::Number(n)) => match n.as_i64() {
                    Some(v) if v >= 1 => Some(v),
                    _ => {
                        codes.push("stack_count_invalid".to_string());
                        None
                    }
                },
                Some(_) => {
                    codes.push("stack_count_invalid".to_string());
                    None
                }
            },
            Some(_) => {
                codes.push("stack_count_invalid".to_string());
                None
            }
        };
        if max_count.is_none() {
            codes.push("max_count_missing".to_string());
        }
        let bounds_ok = match (x, y, width, height) {
            (Some(x), Some(y), Some(w), Some(h)) => {
                x.saturating_add(w) <= cols && y.saturating_add(h) <= rows
            }
            _ => false,
        };
        if width.is_some() && height.is_some() && x.is_some() && y.is_some() && !bounds_ok {
            codes.push("geometry_out_of_bounds".to_string());
        }
        if rotation.is_some_and(|r| r != 0) {
            codes.push("rotation_not_rendered".to_string());
        }
        // 只读首片保守地只画 r==0、模板尺寸和坐标都明确且在库内的记录。复杂物品仍留在明细里。
        let renderable = bounds_ok
            && rotation == Some(0)
            && width.is_some()
            && height.is_some()
            && max_count.is_some()
            && stack_count.is_some()
            && !codes
                .iter()
                .any(|c| c == "location_invalid" || c == "stack_count_invalid");
        for code in &codes {
            issues.push(issue(code, Some(&item_id)));
        }
        items.push(WarehouseItem {
            item_id,
            template_id,
            name,
            name_resolved,
            slot_id,
            x,
            y,
            rotation,
            template_width: width,
            template_height: height,
            stack_count,
            max_count,
            count_missing,
            renderable,
            issue_codes: codes,
        });
    }

    // 重叠双方都不画：不靠数组顺序决定哪一条“胜出”。
    let mut conflicts: HashMap<usize, Vec<String>> = HashMap::new();
    for i in 0..items.len() {
        if !items[i].renderable {
            continue;
        }
        for j in (i + 1)..items.len() {
            if items[j].renderable && overlaps(&items[i], &items[j]) {
                conflicts
                    .entry(i)
                    .or_default()
                    .push(items[j].item_id.clone());
                conflicts
                    .entry(j)
                    .or_default()
                    .push(items[i].item_id.clone());
            }
        }
    }
    for (i, _) in conflicts {
        items[i].renderable = false;
        items[i].issue_codes.push("geometry_overlap".to_string());
        let id = items[i].item_id.clone();
        issues.push(issue("geometry_overlap", Some(&id)));
    }
    WarehouseRole {
        role: role.to_string(),
        state: "ready".to_string(),
        container_id: Some(stash_id),
        container_template_id: Some(root_template.to_string()),
        container_name: Some(container_name),
        cols: Some(cols),
        rows: Some(rows),
        items,
        issues,
    }
}

/// 纯只读入口：相同字节、模板和语言只产出同一个视图；不创建任何文件。
pub fn inspect_bytes(db: &Path, raw: &[u8], lang: &str) -> Result<WarehouseView, String> {
    let layout = native::classify_db(db);
    let text =
        std::str::from_utf8(raw).map_err(|_| "native_warehouse:profile_not_utf8".to_string())?;
    let raw_value: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|_| "native_warehouse:profile_json_invalid".to_string())?;
    if native::classify_profile(&raw_value, layout).access != Access::Spt5ReadOnly {
        return Err("native_warehouse:not_read_only".to_string());
    }
    let templates = crate::native_write::load_templates(db)
        .map_err(|_| "native_warehouse:template_unusable".to_string())?;
    let locale_value = native::read_locale(db, lang);
    let locale = locale_value.as_object();
    Ok(WarehouseView {
        schema_version: SCHEMA_VERSION,
        profile_sha256: crate::native_write::sha256_hex(raw),
        roles: ["pmc", "scav"]
            .iter()
            .map(|role| inspect_role(&raw_value, role, &templates, locale))
            .collect(),
    })
}

#[tauri::command]
pub async fn native_warehouse_view(app: AppHandle, id: String) -> Result<WarehouseView, String> {
    let db = native::db_root(&app)?;
    let path = native::profile_path(&app, &id)?;
    let raw = fs::read(&path).map_err(|_| "native_warehouse:profile_unreadable".to_string())?;
    let text =
        std::str::from_utf8(&raw).map_err(|_| "native_warehouse:profile_not_utf8".to_string())?;
    let value: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|_| "native_warehouse:profile_json_invalid".to_string())?;
    let lang = crate::server::data_language(&app, Some(&value));
    inspect_bytes(&db, &raw, &lang)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn template(name: &str, width: i64, height: i64, max: i64) -> Value {
        json!({ "_name": name, "_props": { "Width": width, "Height": height, "StackMaxSize": max } })
    }

    fn root_template(name: &str) -> Value {
        json!({
            "_name": name,
            "_props": { "Grids": [{ "_name": "hideout", "_props": { "cellsH": 10, "cellsV": 12 } }] }
        })
    }

    fn templates() -> Map<String, Value> {
        let mut map = Map::new();
        map.insert("box".into(), root_template("Stash"));
        map.insert("mre".into(), template("mre_internal", 1, 2, 1));
        map.insert("ammo".into(), template("ammo_internal", 1, 1, 100));
        map.insert("rig".into(), template("rig_internal", 2, 2, 1));
        map
    }

    fn root_children(items: Value) -> Value {
        json!({
            "characters": {
                "pmc": { "Inventory": { "stash": "root_pmc", "items": items } },
                "scav": { "Inventory": { "stash": null, "items": [] } }
            }
        })
    }

    fn pmc(raw: &Value) -> WarehouseRole {
        inspect_role(raw, "pmc", &templates(), None)
    }

    #[test]
    fn saved_scav_null_stash_is_legitimate_empty_role() {
        let raw = root_children(json!([{ "_id": "root_pmc", "_tpl": "box" }]));
        let scav = inspect_role(&raw, "scav", &templates(), None);
        assert_eq!(scav.state, "no_stash");
        assert!(scav.items.is_empty());
        assert!(scav.issues.is_empty());
        assert_eq!(scav.container_id, None);
        // 新视图自身没有授权字段，也不借用 native_scalar / move 的写资格。
        let wire = serde_json::to_value(inspect_role(&raw, "pmc", &templates(), None)).unwrap();
        assert_eq!(wire["state"], "ready");
        for forbidden in [
            "writable",
            "canWrite",
            "canEdit",
            "nativeScalar",
            "nativeMove",
        ] {
            assert!(
                wire.get(forbidden).is_none(),
                "unexpected write capability {forbidden}"
            );
        }
    }

    #[test]
    fn only_direct_root_children_are_projected_with_readable_values() {
        let raw = root_children(json!([
            { "_id": "root_pmc", "_tpl": "box" },
            { "_id": "stack", "_tpl": "ammo", "parentId": "root_pmc", "slotId": "hideout", "location": { "x": 0, "y": 0, "r": 0 }, "upd": { "StackObjectsCount": 37 } },
            { "_id": "nested", "_tpl": "mre", "parentId": "stack", "slotId": "hideout", "location": { "x": 0, "y": 0, "r": 0 } },
            { "_id": "carried", "_tpl": "mre", "parentId": "root_pmc", "slotId": "Pockets", "location": { "x": 0, "y": 0, "r": 0 } }
        ]));
        let mut locale = Map::new();
        locale.insert("ammo Name".into(), json!("5.56x45mm M855"));
        let role = inspect_role(&raw, "pmc", &templates(), Some(&locale));
        assert_eq!(role.state, "ready");
        assert_eq!(role.cols, Some(10));
        assert_eq!(role.rows, Some(12));
        assert_eq!(role.items.len(), 1);
        let item = &role.items[0];
        assert_eq!(item.item_id, "stack");
        assert_eq!(item.name, "5.56x45mm M855");
        assert!(item.name_resolved);
        assert_eq!(item.stack_count, Some(37));
        assert_eq!(item.max_count, Some(100));
        assert!(!item.count_missing);
        assert!(item.renderable);
        assert!(item.issue_codes.is_empty());
        // 未写 upd.StackObjectsCount 的原生堆叠按 1 只读展示，同时明确标注是推断值。
        let inferred = root_children(json!([
            { "_id": "root_pmc", "_tpl": "box" },
            { "_id": "one", "_tpl": "mre", "parentId": "root_pmc", "slotId": "hideout", "location": { "x": 0, "y": 0, "r": 0 } }
        ]));
        let role = pmc(&inferred);
        assert_eq!(role.items[0].stack_count, Some(1));
        assert!(role.items[0].count_missing);
        assert!(role.items[0].renderable);
    }

    #[test]
    fn complex_or_ambiguous_items_stay_in_details_but_are_not_drawn() {
        let raw = root_children(json!([
            { "_id": "root_pmc", "_tpl": "box" },
            { "_id": "rotated", "_tpl": "mre", "parentId": "root_pmc", "slotId": "hideout", "location": { "x": 0, "y": 0, "r": 1 } },
            { "_id": "zero", "_tpl": "ammo", "parentId": "root_pmc", "slotId": "hideout", "location": { "x": 1, "y": 0, "r": 0 }, "upd": { "StackObjectsCount": 0 } },
            { "_id": "outside", "_tpl": "rig", "parentId": "root_pmc", "slotId": "hideout", "location": { "x": 9, "y": 0, "r": 0 } },
            { "_id": "ghost", "_tpl": "missing_tpl", "parentId": "root_pmc", "slotId": "hideout", "location": { "x": 2, "y": 0, "r": 0 } }
        ]));
        let role = pmc(&raw);
        assert_eq!(role.items.len(), 4);
        assert!(role.items.iter().all(|i| !i.renderable));
        assert!(role.items[0]
            .issue_codes
            .contains(&"rotation_not_rendered".to_string()));
        assert!(role.items[1]
            .issue_codes
            .contains(&"stack_count_invalid".to_string()));
        assert_eq!(role.items[1].stack_count, None);
        assert!(role.items[2]
            .issue_codes
            .contains(&"geometry_out_of_bounds".to_string()));
        assert!(role.items[3]
            .issue_codes
            .contains(&"missing_template".to_string()));
        assert!(role.items[3]
            .issue_codes
            .contains(&"name_unresolved".to_string()));
        assert!(!role.items[3].name_resolved);
    }

    #[test]
    fn overlapping_items_are_both_withheld_independent_of_order() {
        let raw = root_children(json!([
            { "_id": "root_pmc", "_tpl": "box" },
            { "_id": "mre", "_tpl": "mre", "parentId": "root_pmc", "slotId": "hideout", "location": { "x": 3, "y": 3, "r": 0 } },
            { "_id": "rig", "_tpl": "rig", "parentId": "root_pmc", "slotId": "hideout", "location": { "x": 3, "y": 4, "r": 0 } },
            { "_id": "apart", "_tpl": "ammo", "parentId": "root_pmc", "slotId": "hideout", "location": { "x": 6, "y": 3, "r": 0 } }
        ]));
        let role = pmc(&raw);
        assert!(!role.items[0].renderable);
        assert!(!role.items[1].renderable);
        assert!(role.items[0]
            .issue_codes
            .contains(&"geometry_overlap".to_string()));
        assert!(role.items[1]
            .issue_codes
            .contains(&"geometry_overlap".to_string()));
        assert!(role.items[2].renderable);
        assert_eq!(
            role.issues
                .iter()
                .filter(|i| i.code == "geometry_overlap")
                .count(),
            2
        );
    }

    #[test]
    fn bad_container_and_duplicate_ids_fail_closed_for_only_that_role() {
        let missing = root_children(json!([{ "_id": "other", "_tpl": "box" }]));
        assert_eq!(pmc(&missing).issues[0].code, "stash_root_missing");
        let duplicate = root_children(json!([
            { "_id": "root_pmc", "_tpl": "box" },
            { "_id": "same", "_tpl": "ammo", "parentId": "root_pmc", "slotId": "hideout", "location": { "x": 0, "y": 0, "r": 0 } },
            { "_id": "same", "_tpl": "ammo", "parentId": "root_pmc", "slotId": "hideout", "location": { "x": 1, "y": 0, "r": 0 } }
        ]));
        let role = pmc(&duplicate);
        assert_eq!(role.state, "malformed");
        assert_eq!(role.issues[0].code, "duplicate_item_id");
        let bad_templates = {
            let mut map = templates();
            map.insert(
                "box".into(),
                json!({ "_name": "ambiguous", "_props": { "Grids": [
                { "_name": "hideout", "_props": { "cellsH": 10, "cellsV": 12 } },
                { "_name": "hideout", "_props": { "cellsH": 10, "cellsV": 12 } }
            ] } }),
            );
            map
        };
        let valid_root = root_children(json!([{ "_id": "root_pmc", "_tpl": "box" }]));
        let role = inspect_role(&valid_root, "pmc", &bad_templates, None);
        assert_eq!(role.issues[0].code, "container_grid_ambiguous");
    }
}
