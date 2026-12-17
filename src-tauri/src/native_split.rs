//! SPT 5.0 原生写入 · S4 拆叠的第一片：只读、可重算的落点与数量契约。
//!
//! 本模块只返回纯内存 `SplitPlan`，不写档案、不生成备份、不创建事务账本。
//! 它把第一小步收紧为可证明边界：只拆仓库根的一叠固定 1×1 合法普通堆叠，
//! 来源保留正数、新叠数量为正且不超过有效上限；调用方给出 24 位小写 hex 新 id；
//! 复用移动链已验收的保守阻挡证明，按先行后列选择第一个确定空格作为新叠位置。
//! 需要新 id、新增记录与落点的真实写事务留给后续独立切片，不能把本计划当作写能力。

use serde::Serialize;
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::path::Path;

pub const FIELD: &str = "upd.StackObjectsCount";
pub const RULE: &str = "split_unit_root_stack_to_first_proven_empty_cell_v1";

const ELIGIBLE_PREFIXES: [&str; 5] = [
    "item_meds_",
    "item_food_",
    "item_drink_",
    "item_money_",
    "patron_",
];
const COUNT_CAP: i64 = 1_000_000;
const TEMPLATE_DOMAIN: &[u8] = b"phoenix-drx:native-split:template:v1\0";
const PLAN_DOMAIN: &str = "phoenix-drx:native-split:plan:v1";

fn bad(code: &str) -> String {
    format!("native_split:{code}")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SplitPlan {
    pub rule: String,
    pub role: String,
    pub template_id: String,
    pub item_name: String,
    pub source_id: String,
    pub new_id: String,
    pub field: String,
    pub max_count: i64,
    pub source_before: i64,
    pub source_after: i64,
    pub new_count: i64,
    pub source_x: i64,
    pub source_y: i64,
    pub destination_x: i64,
    pub destination_y: i64,
    pub destination_r: i64,
    pub before_sha256: String,
    pub template_fingerprint: String,
    pub plan_digest: String,
}

fn absent_or_empty_array(props: &Map<String, Value>, key: &str) -> bool {
    match props.get(key) {
        None => true,
        Some(Value::Array(items)) => items.is_empty(),
        Some(_) => false,
    }
}

fn absent_or_false(props: &Map<String, Value>, key: &str) -> bool {
    matches!(props.get(key), None | Some(Value::Bool(false)))
}

fn absent_or_zero(props: &Map<String, Value>, key: &str) -> bool {
    match props.get(key) {
        None => true,
        Some(Value::Number(value)) => value.as_i64() == Some(0),
        Some(_) => false,
    }
}

/// 只收固定 1×1、无额外尺寸与折叠倾向的五前缀普通堆叠模板。
fn eligible_template(template: &Value) -> Option<(String, i64)> {
    if template.get("_type").and_then(Value::as_str) != Some("Item") {
        return None;
    }
    let props = template.get("_props")?.as_object()?;
    let name = template.get("_name")?.as_str()?;
    if !ELIGIBLE_PREFIXES
        .iter()
        .any(|prefix| name.starts_with(prefix))
    {
        return None;
    }
    if !absent_or_empty_array(props, "Grids") || !absent_or_empty_array(props, "Slots") {
        return None;
    }
    for key in [
        "Foldable",
        "ExtraSizeForceAdd",
        "QuestItem",
        "UnlimitedCount",
    ] {
        if !absent_or_false(props, key) {
            return None;
        }
    }
    for key in [
        "ExtraSizeLeft",
        "ExtraSizeRight",
        "ExtraSizeUp",
        "ExtraSizeDown",
    ] {
        if !absent_or_zero(props, key) {
            return None;
        }
    }
    if props.get("Width").and_then(Value::as_i64) != Some(1)
        || props.get("Height").and_then(Value::as_i64) != Some(1)
    {
        return None;
    }
    let max_count = props
        .get("StackMaxSize")
        .and_then(Value::as_i64)
        .filter(|value| *value >= 2)?;
    Some((name.to_string(), max_count.min(COUNT_CAP)))
}

fn valid_new_id(id: &str) -> bool {
    id.len() == 24
        && id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// 只检查目标角色直属根件的精确字段：多一个未知字段或非零旋转都不进入规划。
struct Source {
    index: usize,
    template_id: String,
    name: String,
    count: i64,
    max_count: i64,
    x: i64,
    y: i64,
    spawned_in_session: bool,
}

fn resolve_source(
    items: &Map<String, Value>,
    list: &[Value],
    stash_id: &str,
    source_id: &str,
) -> Result<Source, String> {
    if source_id.is_empty() || source_id.len() > 128 {
        return Err(bad("source_id_invalid"));
    }
    let hits: Vec<(usize, &Value)> = list
        .iter()
        .enumerate()
        .filter(|(_, item)| item.get("_id").and_then(Value::as_str) == Some(source_id))
        .collect();
    match hits.len() {
        0 => return Err(bad("item_not_found")),
        1 => {}
        _ => return Err(bad("item_id_ambiguous")),
    }
    let (index, item) = (hits[0].0, hits[0].1);
    let item = item.as_object().ok_or_else(|| bad("unsupported_item"))?;
    if item.keys().any(|key| {
        !matches!(
            key.as_str(),
            "_id" | "_tpl" | "parentId" | "slotId" | "location" | "upd"
        )
    }) {
        return Err(bad("unsupported_item"));
    }
    if item.get("parentId").and_then(Value::as_str) != Some(stash_id)
        || item.get("slotId").and_then(Value::as_str) != Some("hideout")
    {
        return Err(bad("not_top_level"));
    }
    if list
        .iter()
        .any(|other| other.get("parentId").and_then(Value::as_str) == Some(source_id))
    {
        return Err(bad("has_children"));
    }
    let template_id = item
        .get("_tpl")
        .and_then(Value::as_str)
        .ok_or_else(|| bad("unsupported_item"))?;
    let template = items
        .get(template_id)
        .ok_or_else(|| bad("unsupported_item"))?;
    let (name, max_count) = eligible_template(template).ok_or_else(|| bad("unsupported_item"))?;
    let location = item
        .get("location")
        .and_then(Value::as_object)
        .ok_or_else(|| bad("unsupported_item"))?;
    if location.len() != 3 {
        return Err(bad("unsupported_item"));
    }
    let x = location
        .get("x")
        .and_then(Value::as_i64)
        .ok_or_else(|| bad("unsupported_item"))?;
    let y = location
        .get("y")
        .and_then(Value::as_i64)
        .ok_or_else(|| bad("unsupported_item"))?;
    let r = location
        .get("r")
        .and_then(Value::as_i64)
        .ok_or_else(|| bad("unsupported_item"))?;
    if x < 0 || y < 0 || r != 0 {
        return Err(bad("unsupported_item"));
    }
    let upd = item
        .get("upd")
        .and_then(Value::as_object)
        .ok_or_else(|| bad("unsupported_item"))?;
    if upd
        .keys()
        .any(|key| !matches!(key.as_str(), "StackObjectsCount" | "SpawnedInSession"))
    {
        return Err(bad("unsupported_item"));
    }
    if let Some(flag) = upd.get("SpawnedInSession") {
        if flag.as_bool() != Some(false) {
            return Err(bad("unsupported_item"));
        }
    }
    let spawned_in_session = upd.contains_key("SpawnedInSession");
    let count = upd
        .get("StackObjectsCount")
        .and_then(Value::as_i64)
        .filter(|value| (1..=max_count).contains(value))
        .ok_or_else(|| bad("unsupported_item"))?;
    Ok(Source {
        index,
        template_id: template_id.to_string(),
        name,
        count,
        max_count,
        x,
        y,
        spawned_in_session,
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PlanDigestInput<'a> {
    domain: &'static str,
    rule: &'a str,
    role: &'a str,
    template_id: &'a str,
    template_fingerprint: &'a str,
    source_id: &'a str,
    new_id: &'a str,
    field: &'a str,
    max_count: i64,
    source_before: i64,
    source_after: i64,
    new_count: i64,
    source_x: i64,
    source_y: i64,
    destination_x: i64,
    destination_y: i64,
    destination_r: i64,
    before_sha256: &'a str,
}

fn plan_digest(plan: &SplitPlan) -> Result<String, String> {
    let input = PlanDigestInput {
        domain: PLAN_DOMAIN,
        rule: &plan.rule,
        role: &plan.role,
        template_id: &plan.template_id,
        template_fingerprint: &plan.template_fingerprint,
        source_id: &plan.source_id,
        new_id: &plan.new_id,
        field: &plan.field,
        max_count: plan.max_count,
        source_before: plan.source_before,
        source_after: plan.source_after,
        new_count: plan.new_count,
        source_x: plan.source_x,
        source_y: plan.source_y,
        destination_x: plan.destination_x,
        destination_y: plan.destination_y,
        destination_r: plan.destination_r,
        before_sha256: &plan.before_sha256,
    };
    let encoded = serde_json::to_vec(&input).map_err(|_| bad("plan_digest_failed"))?;
    Ok(crate::native_write::sha256_hex(&encoded))
}

/// 纯函数规划：读取严格去重后的档案和模板库，返回确定的新叠数量、落点与计划摘要。
/// `new_id` 由写层候选生成器注入；本函数只校验 24 位小写 hex 与全档无碰撞。
pub fn preview_split(
    db: &Path,
    raw: &[u8],
    role: &str,
    source_id: &str,
    new_id: &str,
    new_count: i64,
) -> Result<SplitPlan, String> {
    if !matches!(role, "pmc" | "scav") {
        return Err(bad("bad_role"));
    }
    if !valid_new_id(new_id) {
        return Err(bad("new_id_invalid"));
    }
    let value = crate::native_merge::strict_decode(raw).map_err(|_| bad("profile_json_invalid"))?;
    let characters = value
        .get("characters")
        .and_then(Value::as_object)
        .ok_or_else(|| bad("inventory_shape_unknown"))?;
    let mut all_ids = HashSet::new();
    for character in characters.values() {
        let list = character
            .get("Inventory")
            .and_then(|inventory| inventory.get("items"))
            .and_then(Value::as_array)
            .ok_or_else(|| bad("inventory_shape_unknown"))?;
        for item in list {
            let id = item
                .get("_id")
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty() && id.len() <= 128)
                .ok_or_else(|| bad("item_id_invalid"))?;
            if !all_ids.insert(id.to_string()) {
                return Err(bad("item_id_ambiguous"));
            }
        }
    }
    if all_ids.contains(new_id) {
        return Err(bad("new_id_collision"));
    }
    let inventory = characters
        .get(role)
        .and_then(|character| character.get("Inventory"))
        .and_then(Value::as_object)
        .ok_or_else(|| bad("inventory_shape_unknown"))?;
    let stash_id = inventory
        .get("stash")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty() && id.len() <= 128)
        .ok_or_else(|| bad("inventory_shape_unknown"))?;
    let list = inventory
        .get("items")
        .and_then(Value::as_array)
        .ok_or_else(|| bad("inventory_shape_unknown"))?;
    let templates =
        crate::native_write::load_templates(db).map_err(|_| bad("template_unusable"))?;
    let source = resolve_source(&templates, list, stash_id, source_id)?;
    if new_count <= 0 || new_count >= source.count {
        return Err(bad("amount_invalid"));
    }
    let (cells_h, cells_v, rects) = crate::native_move::proven_layout(&value, db, role)
        .map_err(|_| bad("occupancy_unproven"))?;
    let mut occupied = HashSet::new();
    for (x, y, width, height) in rects {
        if x < 0 || y < 0 || width <= 0 || height <= 0 {
            return Err(bad("occupancy_unproven"));
        }
        for row in y..y.saturating_add(height) {
            for column in x..x.saturating_add(width) {
                if row < cells_v && column < cells_h {
                    occupied.insert((column, row));
                }
            }
        }
    }
    let mut destination = None;
    'rows: for y in 0..cells_v {
        for x in 0..cells_h {
            if !occupied.contains(&(x, y)) {
                destination = Some((x, y));
                break 'rows;
            }
        }
    }
    let (destination_x, destination_y) = destination.ok_or_else(|| bad("no_empty_cell"))?;
    let template = templates
        .get(&source.template_id)
        .ok_or_else(|| bad("template_unusable"))?;
    let canonical = serde_json::to_vec(template).map_err(|_| bad("template_unusable"))?;
    let mut input = Vec::with_capacity(TEMPLATE_DOMAIN.len() + canonical.len());
    input.extend_from_slice(TEMPLATE_DOMAIN);
    input.extend_from_slice(&canonical);
    let template_fingerprint = crate::native_write::sha256_hex(&input);
    let mut plan = SplitPlan {
        rule: RULE.to_string(),
        role: role.to_string(),
        template_id: source.template_id,
        item_name: source.name,
        source_id: source_id.to_string(),
        new_id: new_id.to_string(),
        field: FIELD.to_string(),
        max_count: source.max_count,
        source_before: source.count,
        source_after: source.count - new_count,
        new_count,
        source_x: source.x,
        source_y: source.y,
        destination_x,
        destination_y,
        destination_r: 0,
        before_sha256: crate::native_write::sha256_hex(raw),
        template_fingerprint,
        plan_digest: String::new(),
    };
    plan.plan_digest = plan_digest(&plan)?;
    Ok(plan)
}

/// 只供内存中的拆叠构造使用：定位一个对象的指定成员并返回其值起始字节。
fn object_member(raw: &[u8], at: &mut usize, wanted: &str) -> Result<usize, String> {
    let lost = || bad("profile_span_lost");
    *at = crate::native_write::skip_ws(raw, *at);
    if raw.get(*at) != Some(&b'{') {
        return Err(lost());
    }
    *at += 1;
    *at = crate::native_write::skip_ws(raw, *at);
    if raw.get(*at) == Some(&b'}') {
        return Err(lost());
    }
    loop {
        *at = crate::native_write::skip_ws(raw, *at);
        let key_start = *at;
        crate::native_write::skip_string(raw, at).map_err(|_| lost())?;
        let key: String = serde_json::from_slice(&raw[key_start..*at]).map_err(|_| lost())?;
        *at = crate::native_write::skip_ws(raw, *at);
        if raw.get(*at) != Some(&b':') {
            return Err(lost());
        }
        *at += 1;
        *at = crate::native_write::skip_ws(raw, *at);
        if key == wanted {
            return Ok(*at);
        }
        crate::native_write::skip_value(raw, at).map_err(|_| lost())?;
        *at = crate::native_write::skip_ws(raw, *at);
        match raw.get(*at) {
            Some(b',') => *at += 1,
            Some(b'}') => {
                *at += 1;
                return Err(lost());
            }
            _ => return Err(lost()),
        }
    }
}

/// 原文已由严格解析器验证；这里只取目标角色 `Inventory.items` 数组的右括号字节位置。
fn items_array_close(raw: &[u8], role: &str) -> Result<usize, String> {
    let lost = || bad("profile_span_lost");
    let mut at = if raw.starts_with(&[0xEF, 0xBB, 0xBF]) {
        3
    } else {
        0
    };
    at = object_member(raw, &mut at, "characters")?;
    at = object_member(raw, &mut at, role)?;
    at = object_member(raw, &mut at, "Inventory")?;
    at = object_member(raw, &mut at, "items")?;
    if raw.get(at) != Some(&b'[') {
        return Err(lost());
    }
    let start = at;
    crate::native_write::skip_value(raw, &mut at).map_err(|_| lost())?;
    if at <= start || raw.get(at - 1) != Some(&b']') {
        return Err(lost());
    }
    Ok(at - 1)
}

fn new_record(plan: &SplitPlan, stash_id: &str, spawned_in_session: bool) -> Value {
    let mut upd = Map::new();
    upd.insert("StackObjectsCount".to_string(), Value::from(plan.new_count));
    if spawned_in_session {
        upd.insert("SpawnedInSession".to_string(), Value::Bool(false));
    }
    let mut location = Map::new();
    location.insert("x".to_string(), Value::from(plan.destination_x));
    location.insert("y".to_string(), Value::from(plan.destination_y));
    location.insert("r".to_string(), Value::from(plan.destination_r));
    let mut record = Map::new();
    record.insert("_id".to_string(), Value::String(plan.new_id.clone()));
    record.insert("_tpl".to_string(), Value::String(plan.template_id.clone()));
    record.insert("parentId".to_string(), Value::String(stash_id.to_string()));
    record.insert("slotId".to_string(), Value::String("hideout".to_string()));
    record.insert("location".to_string(), Value::Object(location));
    record.insert("upd".to_string(), Value::Object(upd));
    Value::Object(record)
}

/// 纯内存构造：只改来源计数的规范十进制 token，并在该角色 `items` 数组末尾插入一条新记录。
/// 不写磁盘；若调用方给出的计划与当前原文/模板重算结果不同，直接拒绝。
pub(crate) fn patched_from_plan(
    db: &Path,
    raw: &[u8],
    plan: &SplitPlan,
) -> Result<Vec<u8>, String> {
    let current = preview_split(
        db,
        raw,
        &plan.role,
        &plan.source_id,
        &plan.new_id,
        plan.new_count,
    )
    .map_err(|_| bad("plan_mismatch"))?;
    if &current != plan {
        return Err(bad("plan_mismatch"));
    }
    let value = crate::native_merge::strict_decode(raw).map_err(|_| bad("profile_json_invalid"))?;
    let characters = value
        .get("characters")
        .and_then(Value::as_object)
        .ok_or_else(|| bad("inventory_shape_unknown"))?;
    let inventory = characters
        .get(&plan.role)
        .and_then(|character| character.get("Inventory"))
        .and_then(Value::as_object)
        .ok_or_else(|| bad("inventory_shape_unknown"))?;
    let stash_id = inventory
        .get("stash")
        .and_then(Value::as_str)
        .ok_or_else(|| bad("inventory_shape_unknown"))?;
    let list = inventory
        .get("items")
        .and_then(Value::as_array)
        .ok_or_else(|| bad("inventory_shape_unknown"))?;
    let templates =
        crate::native_write::load_templates(db).map_err(|_| bad("template_unusable"))?;
    let source = resolve_source(&templates, list, stash_id, &plan.source_id)?;
    let record = new_record(plan, stash_id, source.spawned_in_session);

    use crate::native_write::Seg;
    let mut at = if raw.starts_with(&[0xEF, 0xBB, 0xBF]) {
        3
    } else {
        0
    };
    let path = [
        Seg::Key("characters"),
        Seg::Key(&plan.role),
        Seg::Key("Inventory"),
        Seg::Key("items"),
        Seg::Index(source.index),
        Seg::Key("upd"),
        Seg::Key("StackObjectsCount"),
    ];
    let (start, end) =
        crate::native_write::locate(raw, &mut at, &path).map_err(|_| bad("profile_span_lost"))?;
    if &raw[start..end] != source.count.to_string().as_bytes() {
        return Err(bad("unsupported_scalar_encoding"));
    }
    let close = items_array_close(raw, &plan.role)?;
    if close < end {
        return Err(bad("profile_span_lost"));
    }
    let record_bytes = serde_json::to_vec(&record).map_err(|_| bad("plan_patch_failed"))?;
    let replacement = plan.source_after.to_string();
    let mut patched = Vec::with_capacity(raw.len() + record_bytes.len() + 1);
    patched.extend_from_slice(&raw[..start]);
    patched.extend_from_slice(replacement.as_bytes());
    patched.extend_from_slice(&raw[end..close]);
    patched.push(b',');
    patched.extend_from_slice(&record_bytes);
    patched.extend_from_slice(&raw[close..]);

    // 严格重解码后整树比较：除来源计数和末尾新增记录外，任何原有字段/值改变都拒绝。
    let after =
        crate::native_merge::strict_decode(&patched).map_err(|_| bad("profile_span_lost"))?;
    let mut expected = value;
    let count_pointer = format!(
        "/characters/{}/Inventory/items/{}/upd/StackObjectsCount",
        plan.role, source.index
    );
    *expected
        .pointer_mut(&count_pointer)
        .ok_or_else(|| bad("profile_span_lost"))? = Value::from(plan.source_after);
    expected
        .pointer_mut(&format!("/characters/{}/Inventory/items", plan.role))
        .and_then(Value::as_array_mut)
        .ok_or_else(|| bad("profile_span_lost"))?
        .push(record);
    if after != expected {
        return Err(bad("profile_span_lost"));
    }
    Ok(patched)
}

#[derive(Debug, Clone)]
pub struct PreparedSplit {
    pub preview: SplitPlan,
    pub patched: Vec<u8>,
    pub after_sha256: String,
}

/// 纯内存准备一条可写的新叠：调用方仍负责备份、写事务与撤回，不能把本函数当作已接受。
pub fn prepare_split(
    db: &Path,
    raw: &[u8],
    role: &str,
    source_id: &str,
    new_id: &str,
    new_count: i64,
) -> Result<PreparedSplit, String> {
    let preview = preview_split(db, raw, role, source_id, new_id, new_count)?;
    let patched = patched_from_plan(db, raw, &preview)?;
    let after_sha256 = crate::native_write::sha256_hex(&patched);
    Ok(PreparedSplit {
        preview,
        patched,
        after_sha256,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;
    use std::path::PathBuf;

    const NEW_ID: &str = "aaaaaaaaaaaaaaaaaaaaaaaa";

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join("native-split")
            .join(name)
    }

    fn raw_fixture() -> Vec<u8> {
        fs::read(fixture("profile.json")).unwrap()
    }

    fn edited(mutate: impl FnOnce(&mut Value)) -> Vec<u8> {
        let mut value = crate::native_write::decode_profile(&raw_fixture()).unwrap();
        mutate(&mut value);
        serde_json::to_vec(&value).unwrap()
    }

    fn plan(raw: &[u8]) -> Result<SplitPlan, String> {
        preview_split(&fixture("db"), raw, "pmc", "ammo_source", NEW_ID, 20)
    }

    fn assert_error(raw: &[u8], code: &str) {
        assert_eq!(plan(raw), Err(bad(code)));
    }

    #[test]
    fn plan_is_deterministic_camel_case_and_purely_in_memory() {
        let raw = raw_fixture();
        let before = raw.clone();
        let first = plan(&raw).unwrap();
        let second = plan(&raw).unwrap();
        assert_eq!(first, second);
        assert_eq!(raw, before);
        assert_eq!(first.rule, RULE);
        assert_eq!(first.role, "pmc");
        assert_eq!(first.template_id, "AMMO_TPL");
        assert_eq!(first.item_name, "patron_test_cartridge");
        assert_eq!(first.source_id, "ammo_source");
        assert_eq!(first.new_id, NEW_ID);
        assert_eq!(first.field, FIELD);
        assert_eq!(first.max_count, 80);
        assert_eq!(first.source_before, 60);
        assert_eq!(first.source_after, 40);
        assert_eq!(first.new_count, 20);
        assert_eq!((first.source_x, first.source_y), (0, 0));
        assert_eq!((first.destination_x, first.destination_y), (0, 1));
        assert_eq!(first.destination_r, 0);
        assert_eq!(first.before_sha256, crate::native_write::sha256_hex(&raw));
        assert_eq!(first.template_fingerprint.len(), 64);
        assert_eq!(first.plan_digest.len(), 64);
        let json = serde_json::to_value(&first).unwrap();
        for key in [
            "rule",
            "role",
            "templateId",
            "itemName",
            "sourceId",
            "newId",
            "field",
            "maxCount",
            "sourceBefore",
            "sourceAfter",
            "newCount",
            "sourceX",
            "sourceY",
            "destinationX",
            "destinationY",
            "destinationR",
            "beforeSha256",
            "templateFingerprint",
            "planDigest",
        ] {
            assert!(json.get(key).is_some(), "missing {key}");
        }
        assert!(json.get("source_after").is_none());
    }

    #[test]
    fn amount_must_leave_both_stacks_positive_and_within_template_bounds() {
        let raw = raw_fixture();
        for amount in [0, -1, -80, 60, 61, i64::MAX] {
            assert_eq!(
                preview_split(&fixture("db"), &raw, "pmc", "ammo_source", NEW_ID, amount),
                Err(bad("amount_invalid")),
                "amount={amount}"
            );
        }
        let one = preview_split(&fixture("db"), &raw, "pmc", "ammo_source", NEW_ID, 1).unwrap();
        assert_eq!((one.source_after, one.new_count), (59, 1));
        let all_but_one =
            preview_split(&fixture("db"), &raw, "pmc", "ammo_source", NEW_ID, 59).unwrap();
        assert_eq!((all_but_one.source_after, all_but_one.new_count), (1, 59));
        assert_ne!(one.plan_digest, all_but_one.plan_digest);
    }

    #[test]
    fn new_id_requires_24_lowercase_hex_and_no_global_collision() {
        let raw = raw_fixture();
        for id in [
            "",
            "aaaaaaaaaaaaaaaaaaaaaaa",
            "aaaaaaaaaaaaaaaaaaaaaaaaa",
            "AAAAAAAAAAAAAAAAAAAAAAAA",
            "gaaaaaaaaaaaaaaaaaaaaaaa",
            "aaaaaaaa-aaaaaaaa-aaaaaa",
        ] {
            assert_eq!(
                preview_split(&fixture("db"), &raw, "pmc", "ammo_source", id, 20),
                Err(bad("new_id_invalid")),
                "id={id}"
            );
        }
        assert_eq!(
            preview_split(
                &fixture("db"),
                &raw,
                "pmc",
                "ammo_source",
                "0123456789abcdef01234567",
                20
            ),
            Err(bad("new_id_collision"))
        );
    }

    #[test]
    fn role_source_and_global_ids_are_checked() {
        let raw = raw_fixture();
        assert_eq!(
            preview_split(&fixture("db"), &raw, "trader", "ammo_source", NEW_ID, 20),
            Err(bad("bad_role"))
        );
        assert_eq!(
            preview_split(&fixture("db"), &raw, "pmc", "", NEW_ID, 20),
            Err(bad("source_id_invalid"))
        );
        assert_eq!(
            preview_split(&fixture("db"), &raw, "pmc", "missing", NEW_ID, 20),
            Err(bad("item_not_found"))
        );
        assert_eq!(
            preview_split(&fixture("db"), &raw, "pmc", "stash_pmc", NEW_ID, 20),
            Err(bad("not_top_level"))
        );
        assert_eq!(
            preview_split(&fixture("db"), &raw, "scav", "ammo_source", NEW_ID, 20),
            Err(bad("item_not_found"))
        );
        let duplicate = edited(|value| {
            value["characters"]["scav"]["Inventory"]["items"][0]["_id"] = json!("ammo_source");
        });
        assert_error(&duplicate, "item_id_ambiguous");
        let missing_id = edited(|value| {
            value["characters"]["scav"]["Inventory"]["items"][0]
                .as_object_mut()
                .unwrap()
                .remove("_id");
        });
        assert_error(&missing_id, "item_id_invalid");
        let duplicate_in_role = edited(|value| {
            let items = value["characters"]["pmc"]["Inventory"]["items"]
                .as_array_mut()
                .unwrap();
            let mut clone = items[3].clone();
            clone["_id"] = json!("ammo_source");
            clone["location"]["x"] = json!(3);
            items.push(clone);
        });
        assert_error(&duplicate_in_role, "item_id_ambiguous");
    }

    #[test]
    fn malformed_profile_and_duplicate_decoded_keys_are_rejected() {
        for raw in [b"".as_slice(), b"{", b"not-json"] {
            assert_error(raw, "profile_json_invalid");
        }
        assert_error(b"[]", "inventory_shape_unknown");
        let text = String::from_utf8(raw_fixture()).unwrap();
        let duplicated = text.replacen(
            "\"StackObjectsCount\": 60",
            "\"StackObjectsCount\": 60, \"StackObjectsCount\": 60",
            1,
        );
        assert_ne!(duplicated, text);
        assert_error(duplicated.as_bytes(), "profile_json_invalid");
        let escaped = text.replacen(
            "\"StackObjectsCount\": 60",
            "\"Stack\\u004fbjectsCount\": 60",
            1,
        );
        assert_ne!(escaped, text);
        assert!(serde_json::from_str::<Value>(&escaped).is_ok());
        assert_eq!(plan(escaped.as_bytes()).unwrap().source_before, 60);
        let missing = edited(|value| {
            value.as_object_mut().unwrap().remove("characters");
        });
        assert_error(&missing, "inventory_shape_unknown");
        let bad_list = edited(|value| {
            value["characters"]["scav"]["Inventory"]["items"] = json!({});
        });
        assert_error(&bad_list, "inventory_shape_unknown");
    }

    #[test]
    fn source_requires_exact_root_stack_shape_and_false_or_absent_raid_flag() {
        let mutations: Vec<(&str, Box<dyn Fn(&mut Value)>)> = vec![
            (
                "unsupported_item",
                Box::new(|value| {
                    value["characters"]["pmc"]["Inventory"]["items"][1]["unknown"] = json!(1);
                }),
            ),
            (
                "unsupported_item",
                Box::new(|value| {
                    value["characters"]["pmc"]["Inventory"]["items"][1]["upd"]
                        ["SpawnedInSession"] = json!(true);
                }),
            ),
            (
                "unsupported_item",
                Box::new(|value| {
                    value["characters"]["pmc"]["Inventory"]["items"][1]["upd"]
                        ["SpawnedInSession"] = json!("false");
                }),
            ),
            (
                "unsupported_item",
                Box::new(|value| {
                    value["characters"]["pmc"]["Inventory"]["items"][1]["upd"]["Extra"] = json!(1);
                }),
            ),
            (
                "unsupported_item",
                Box::new(|value| {
                    value["characters"]["pmc"]["Inventory"]["items"][1]["upd"]
                        .as_object_mut()
                        .unwrap()
                        .remove("StackObjectsCount");
                }),
            ),
            (
                "unsupported_item",
                Box::new(|value| {
                    value["characters"]["pmc"]["Inventory"]["items"][1]["upd"]
                        ["StackObjectsCount"] = json!(0);
                }),
            ),
            (
                "unsupported_item",
                Box::new(|value| {
                    value["characters"]["pmc"]["Inventory"]["items"][1]["upd"]
                        ["StackObjectsCount"] = json!(81);
                }),
            ),
            (
                "unsupported_item",
                Box::new(|value| {
                    value["characters"]["pmc"]["Inventory"]["items"][1]["upd"]
                        ["StackObjectsCount"] = json!("60");
                }),
            ),
            (
                "unsupported_item",
                Box::new(|value| {
                    value["characters"]["pmc"]["Inventory"]["items"][1]["location"]["r"] = json!(1);
                }),
            ),
            (
                "unsupported_item",
                Box::new(|value| {
                    value["characters"]["pmc"]["Inventory"]["items"][1]["location"]["x"] =
                        json!(-1);
                }),
            ),
            (
                "unsupported_item",
                Box::new(|value| {
                    value["characters"]["pmc"]["Inventory"]["items"][1]["location"]["isSearched"] =
                        json!(false);
                }),
            ),
            (
                "not_top_level",
                Box::new(|value| {
                    value["characters"]["pmc"]["Inventory"]["items"][1]["slotId"] = json!("main");
                }),
            ),
            (
                "not_top_level",
                Box::new(|value| {
                    value["characters"]["pmc"]["Inventory"]["items"][1]["parentId"] =
                        json!("box_wide");
                }),
            ),
            (
                "has_children",
                Box::new(|value| {
                    value["characters"]["pmc"]["Inventory"]["items"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!({"_id":"child","_tpl":"UNIT_TPL","parentId":"ammo_source","slotId":"main"}));
                }),
            ),
        ];
        for (code, mutate) in mutations {
            let raw = edited(mutate);
            assert_error(&raw, code);
        }
        let absent_flag = edited(|value| {
            value["characters"]["pmc"]["Inventory"]["items"][1]["upd"]
                .as_object_mut()
                .unwrap()
                .remove("SpawnedInSession");
        });
        assert_eq!(plan(&absent_flag).unwrap().source_after, 40);
    }

    #[test]
    fn split_template_must_be_unit_fixed_stackable_whitelist() {
        let templates = crate::native_write::load_templates(&fixture("db")).unwrap();
        let good = &templates["AMMO_TPL"];
        assert_eq!(
            eligible_template(good),
            Some(("patron_test_cartridge".to_string(), 80))
        );
        for field in ["Grids", "Slots"] {
            let mut changed = good.clone();
            changed["_props"][field] = json!([{}]);
            assert_eq!(eligible_template(&changed), None, "{field}");
        }
        for field in [
            "Foldable",
            "ExtraSizeForceAdd",
            "QuestItem",
            "UnlimitedCount",
        ] {
            let mut changed = good.clone();
            changed["_props"][field] = json!(true);
            assert_eq!(eligible_template(&changed), None, "{field}");
        }
        for field in [
            "ExtraSizeLeft",
            "ExtraSizeRight",
            "ExtraSizeUp",
            "ExtraSizeDown",
        ] {
            let mut changed = good.clone();
            changed["_props"][field] = json!(1);
            assert_eq!(eligible_template(&changed), None, "{field}");
        }
        for (field, value) in [
            ("Width", json!(2)),
            ("Height", json!(2)),
            ("Width", json!(0)),
            ("Height", json!(-1)),
            ("Width", json!("1")),
            ("StackMaxSize", json!(1)),
            ("StackMaxSize", json!(0)),
            ("StackMaxSize", json!("80")),
        ] {
            let mut changed = good.clone();
            changed["_props"][field] = value;
            assert_eq!(eligible_template(&changed), None, "{field}");
        }
        let mut wrong_type = good.clone();
        wrong_type["_type"] = json!("Node");
        assert_eq!(eligible_template(&wrong_type), None);
        for name in ["item_ammo_", "item_weapon_", "other_"] {
            let mut wrong_name = good.clone();
            wrong_name["_name"] = json!(name);
            assert_eq!(eligible_template(&wrong_name), None);
        }
        let mut capped = good.clone();
        capped["_props"]["StackMaxSize"] = json!(2_000_000);
        assert_eq!(
            eligible_template(&capped),
            Some(("patron_test_cartridge".to_string(), COUNT_CAP))
        );
        for id in ["BOX_TPL", "TALL_TPL", "STASH_TPL"] {
            assert_eq!(eligible_template(&templates[id]), None, "{id}");
        }
    }

    #[test]
    fn unproven_or_full_layout_never_invents_a_free_cell() {
        let rotated = edited(|value| {
            value["characters"]["pmc"]["Inventory"]["items"][2]["location"]["r"] = json!(1);
        });
        assert_error(&rotated, "occupancy_unproven");
        let unknown = edited(|value| {
            value["characters"]["pmc"]["Inventory"]["items"][2]["_tpl"] = json!("MISSING_TPL");
        });
        assert_error(&unknown, "occupancy_unproven");
        let outside = edited(|value| {
            value["characters"]["pmc"]["Inventory"]["items"][2]["location"]["x"] = json!(4);
        });
        assert_error(&outside, "occupancy_unproven");
        let bad_count = edited(|value| {
            value["characters"]["pmc"]["Inventory"]["items"][2]["upd"] =
                json!({"StackObjectsCount": 2});
        });
        assert_error(&bad_count, "occupancy_unproven");
        let full = edited(|value| {
            let items = value["characters"]["pmc"]["Inventory"]["items"]
                .as_array_mut()
                .unwrap();
            items.truncate(2);
            for y in 0..3 {
                for x in 0..4 {
                    if (x, y) != (0, 0) {
                        items.push(json!({
                            "_id": format!("fill_{x}_{y}"),
                            "_tpl": "UNIT_TPL",
                            "parentId": "stash_pmc",
                            "slotId": "hideout",
                            "location": {"x": x, "y": y, "r": 0}
                        }));
                    }
                }
            }
        });
        assert_error(&full, "no_empty_cell");
    }

    #[test]
    fn digest_binds_raw_bytes_template_name_not_needed_and_plan_facts() {
        let raw = raw_fixture();
        let first = plan(&raw).unwrap();
        let mut whitespace = raw.clone();
        whitespace.extend_from_slice(b"\n");
        let changed_raw = plan(&whitespace).unwrap();
        assert_ne!(first.before_sha256, changed_raw.before_sha256);
        assert_ne!(first.plan_digest, changed_raw.plan_digest);
        let changed_count =
            preview_split(&fixture("db"), &raw, "pmc", "ammo_source", NEW_ID, 21).unwrap();
        assert_ne!(first.plan_digest, changed_count.plan_digest);
        let changed_id = preview_split(
            &fixture("db"),
            &raw,
            "pmc",
            "ammo_source",
            "bbbbbbbbbbbbbbbbbbbbbbbb",
            20,
        )
        .unwrap();
        assert_eq!(first.template_fingerprint, changed_id.template_fingerprint);
        assert_ne!(first.plan_digest, changed_id.plan_digest);
    }

    #[test]
    fn builder_appends_one_exact_stack_and_only_lowers_source_count() {
        let raw = raw_fixture();
        let original_sha = crate::native_write::sha256_hex(&raw);
        let prepared =
            prepare_split(&fixture("db"), &raw, "pmc", "ammo_source", NEW_ID, 20).unwrap();
        assert_eq!(raw_fixture(), raw, "pure builder must not mutate fixture");
        assert_eq!(
            prepared.after_sha256,
            crate::native_write::sha256_hex(&prepared.patched)
        );
        assert_ne!(prepared.after_sha256, original_sha);
        assert_eq!(prepared.preview.plan_digest.len(), 64);

        let before = crate::native_merge::strict_decode(&raw).unwrap();
        let after = crate::native_merge::strict_decode(&prepared.patched).unwrap();
        let old_items = before["characters"]["pmc"]["Inventory"]["items"]
            .as_array()
            .unwrap();
        let new_items = after["characters"]["pmc"]["Inventory"]["items"]
            .as_array()
            .unwrap();
        assert_eq!(old_items.len(), 4);
        assert_eq!(new_items.len(), old_items.len() + 1);
        for (index, old) in old_items.iter().enumerate() {
            if index == 1 {
                let mut changed = old.clone();
                changed["upd"]["StackObjectsCount"] = json!(40);
                assert_eq!(new_items[index], changed);
            } else {
                assert_eq!(new_items[index], *old, "item {index} changed unexpectedly");
            }
        }
        assert_eq!(
            new_items[4],
            json!({
                "_id": NEW_ID,
                "_tpl": "AMMO_TPL",
                "parentId": "stash_pmc",
                "slotId": "hideout",
                "location": {"x": 0, "y": 1, "r": 0},
                "upd": {"StackObjectsCount": 20, "SpawnedInSession": false}
            })
        );
        let after_record = new_items[4].as_object().unwrap();
        assert_eq!(after_record.len(), 6);
        assert_eq!(
            new_items
                .iter()
                .filter(|item| item["_id"] == NEW_ID)
                .count(),
            1
        );
        assert_eq!(
            new_items[1]["upd"]["SpawnedInSession"],
            json!(false),
            "source session metadata stays untouched"
        );
        // 其他角色与未知域保持整树相同。
        assert_eq!(after["characters"]["scav"], before["characters"]["scav"]);
    }

    #[test]
    fn builder_omits_absent_session_flag_and_keeps_bom_crlf_outside_patch() {
        let compact = edited(|value| {
            value["characters"]["pmc"]["Inventory"]["items"][1]["upd"] =
                json!({"StackObjectsCount": 60});
        });
        let mut bom_raw = vec![0xEF, 0xBB, 0xBF];
        let text = String::from_utf8(compact).unwrap().replace('\n', "\r\n");
        bom_raw.extend_from_slice(text.as_bytes());
        bom_raw.extend_from_slice(b"\r\n");
        let prepared =
            prepare_split(&fixture("db"), &bom_raw, "pmc", "ammo_source", NEW_ID, 20).unwrap();
        assert!(prepared.patched.starts_with(&[0xEF, 0xBB, 0xBF]));
        assert!(prepared.patched.ends_with(b"\r\n"));
        let after = crate::native_merge::strict_decode(&prepared.patched).unwrap();
        let new_item = &after["characters"]["pmc"]["Inventory"]["items"][4];
        assert_eq!(new_item["upd"], json!({"StackObjectsCount": 20}));
        assert!(new_item["upd"].get("SpawnedInSession").is_none());
        assert_eq!(new_item["_id"], json!(NEW_ID));
        assert_eq!(new_item["_tpl"], json!("AMMO_TPL"));
        assert_eq!(
            after["characters"]["pmc"]["Inventory"]["items"][1]["upd"]["StackObjectsCount"],
            json!(40)
        );
    }

    #[test]
    fn builder_rejects_stale_mutated_or_cross_raw_plan_without_writing() {
        let raw = raw_fixture();
        let preview = plan(&raw).unwrap();
        let db = fixture("db");
        let mut stale = raw.clone();
        stale.extend_from_slice(b"\n");
        assert_eq!(
            patched_from_plan(&db, &stale, &preview),
            Err(bad("plan_mismatch"))
        );
        let mut changed = preview.clone();
        changed.new_count += 1;
        assert_eq!(
            patched_from_plan(&db, &raw, &changed),
            Err(bad("plan_mismatch"))
        );
        let mut changed_destination = preview.clone();
        changed_destination.destination_x = 3;
        assert_eq!(
            patched_from_plan(&db, &raw, &changed_destination),
            Err(bad("plan_mismatch"))
        );
        let mut changed_digest = preview.clone();
        changed_digest.plan_digest = "0".repeat(64);
        assert_eq!(
            patched_from_plan(&db, &raw, &changed_digest),
            Err(bad("plan_mismatch"))
        );
        assert_eq!(fs::read(fixture("profile.json")).unwrap(), raw);
        assert!(fixture("profile.json").is_file());
        assert!(!fixture("profile.json.journal").exists());
    }
}
