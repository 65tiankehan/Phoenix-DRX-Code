//! SPT 5.0 原生写入 · S4 拆叠/合并的最小可证核（0.5.0，E1）。
//!
//! 本批只做“同模板两叠溢出合并”的纯规划：把来源叠补到目标叠的模板上限，来源保留余数。
//! - 使用合并专用的严格模板/实例资格门；普通物品五前缀与 1,000,000 有效上限不变；
//! - 合并解码拒绝任意嵌套对象中的重复键，不能把重复字段“后写覆盖”后继续规划；
//! - 两件都必须是同一角色仓库根 `hideout` 的直属无子件堆叠，模板相同；
//! - `upd` 只允许计数和缺省/`false` 的 `SpawnedInSession`，两边该选项必须完全一致；
//! - target/source/stash 三个 ID 在整份档案全部角色物品中必须各恰一条；
//! - 只在两叠之和严格超过上限时成立：目标到上限、来源仍为正、总数守恒；
//! - 只替换原文里这两个已有整数字节 token，不新增/删除物品、不改 ID/位置/父级/其余字段。
//!
//! `preview_merge` 仍是纯内存预览，输出模板指纹和覆盖完整执行计划的域分离摘要；确认写内核
//! `apply_merge_at` 先绑定旧哈希、模板指纹与计划摘要，再依次自动备份核验、原子替换、重读复验、
//! 写独立 journal；写调用报错后复读盘面，只有逐字节仍是原文才报确定未写，其余未知结果保留现场。
//! `undo_merge_at` 只恢复当前盘面仍等于写后状态的备份。命令适配已注册，但尚无合并界面、
//! 跨重启恢复锁闭或编辑器/目标实机验收；这些边界不等于事务完备，也不扩大下面的写范围。
//! 需要创建新 `_id` 的拆分、会删除来源记录的全量合并不在本小步内。

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::native_merge_error::MergeError;
use crate::native_merge_txn as txn;

const JOURNAL_PREFIX: &str = "native-merge-journal-";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Transfer {
    pub moved: i64,
    pub target_after: i64,
    pub source_after: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MergePreview {
    pub role: String,
    pub template_id: String,
    pub item_name: String,
    pub target_id: String,
    pub source_id: String,
    pub field: String,
    pub max_count: i64,
    pub moved: i64,
    pub target_before: i64,
    pub target_after: i64,
    pub source_before: i64,
    pub source_after: i64,
    pub before_sha256: String,
    pub after_sha256: String,
    /// 当前数据库里该模板完整对象的域分离 SHA-256；模板语义变化会改变它。
    pub template_fingerprint: String,
    /// 本预览语义的域分离 SHA-256：请求、前后哈希、模板、上限和四档计数全部入摘要。
    pub plan_digest: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeApplyResult {
    pub preview: MergePreview,
    pub backup_path: String,
    pub operation_id: String,
    /// 终态账本写入未获确认；档案已复验为 after，后续写入口仍由账本锁闭。
    pub audit_pending: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MergeUndoResult {
    pub operation_id: String,
    pub apply_operation_id: String,
    pub role: String,
    pub target_id: String,
    pub source_id: String,
    pub field: String,
    pub restored_target_count: i64,
    pub restored_source_count: i64,
    pub profile_sha256: String,
    pub already_undone: bool,
    pub audit_pending: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Journal {
    version: u32,
    target: String,
    backup: String,
    sha_before: String,
    sha_after: String,
    role: String,
    target_id: String,
    source_id: String,
    template_id: String,
    max_count: i64,
    moved: i64,
    target_before: i64,
    target_after: i64,
    source_before: i64,
    source_after: i64,
    at_ms: i64,
}

#[derive(Debug)]
pub(crate) struct Prepared {
    pub(crate) preview: MergePreview,
    pub(crate) patched: Vec<u8>,
}

#[derive(Debug)]
struct Stack {
    index: usize,
    template_id: String,
    name: String,
    count: i64,
    max_count: i64,
    /// 只允许的附加 `upd` 键是 `SpawnedInSession`；缺省与 `false` 不混同。
    spawned_in_session: Option<bool>,
}

fn bad(code: &str) -> String {
    format!("native_merge:{code}")
}

/// 合并在读入档案字节时就拒绝任意深度的重复对象键。
///
/// 键先按 JSON 规则解码成 `String` 再检查，因此 `Stack\u004fbjectsCount` 与
/// `StackObjectsCount` 是同一个键，而单纯使用转义的正常字段不算重复。
mod strict_json {
    use serde::de::{self, MapAccess, SeqAccess, Visitor};
    use serde::Deserialize;
    use serde_json::{Map, Number, Value};
    use std::fmt;

    pub(super) struct StrictValue(pub(super) Value);

    struct StrictVisitor;

    impl<'de> Visitor<'de> for StrictVisitor {
        type Value = StrictValue;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("a JSON value without duplicate object keys")
        }

        fn visit_bool<E>(self, value: bool) -> Result<Self::Value, E> {
            Ok(StrictValue(Value::Bool(value)))
        }

        fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E> {
            Ok(StrictValue(Value::Number(Number::from(value))))
        }

        fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E> {
            Ok(StrictValue(Value::Number(Number::from(value))))
        }

        fn visit_f64<E: de::Error>(self, value: f64) -> Result<Self::Value, E> {
            Number::from_f64(value)
                .map(Value::Number)
                .map(StrictValue)
                .ok_or_else(|| E::custom("invalid JSON number"))
        }

        fn visit_str<E>(self, value: &str) -> Result<Self::Value, E> {
            Ok(StrictValue(Value::String(value.to_owned())))
        }

        fn visit_string<E>(self, value: String) -> Result<Self::Value, E> {
            Ok(StrictValue(Value::String(value)))
        }

        fn visit_unit<E>(self) -> Result<Self::Value, E> {
            Ok(StrictValue(Value::Null))
        }

        fn visit_none<E>(self) -> Result<Self::Value, E> {
            Ok(StrictValue(Value::Null))
        }

        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut values = Vec::new();
            while let Some(value) = seq.next_element::<StrictValue>()? {
                values.push(value.0);
            }
            Ok(StrictValue(Value::Array(values)))
        }

        fn visit_map<A: MapAccess<'de>>(self, mut access: A) -> Result<Self::Value, A::Error> {
            let mut object = Map::new();
            while let Some(key) = access.next_key::<String>()? {
                let value = access.next_value::<StrictValue>()?;
                if object.insert(key, value.0).is_some() {
                    return Err(de::Error::custom("duplicate JSON object key"));
                }
            }
            Ok(StrictValue(Value::Object(object)))
        }
    }

    impl<'de> Deserialize<'de> for StrictValue {
        fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            deserializer.deserialize_any(StrictVisitor)
        }
    }

    pub(super) fn decode_profile(raw: &[u8]) -> Result<Value, ()> {
        let body = raw.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(raw);
        let mut deserializer = serde_json::Deserializer::from_slice(body);
        let value = StrictValue::deserialize(&mut deserializer).map_err(|_| ())?;
        deserializer.end().map_err(|_| ())?;
        Ok(value.0)
    }
}

/// 只读严格解码服务：供同一 S4 家族的新规划器复用重复键拒绝，不改变合并写链。
pub(crate) fn strict_decode(raw: &[u8]) -> Result<Value, ()> {
    strict_json::decode_profile(raw)
}

const TEMPLATE_DOMAIN: &[u8] = b"phoenix-drx:native-merge:template:v1\0";
const PLAN_DOMAIN: &str = "phoenix-drx:native-merge:plan:v1";
const ELIGIBLE_PREFIXES: [&str; 5] = [
    "item_meds_",
    "item_food_",
    "item_drink_",
    "item_money_",
    "patron_",
];
const COUNT_CAP: i64 = 1_000_000;

fn absent_or_empty_array(props: &serde_json::Map<String, Value>, key: &str) -> bool {
    match props.get(key) {
        None => true,
        Some(Value::Array(items)) => items.is_empty(),
        Some(_) => false,
    }
}

fn absent_or_false(props: &serde_json::Map<String, Value>, key: &str) -> bool {
    matches!(props.get(key), None | Some(Value::Bool(false)))
}

fn absent_or_zero(props: &serde_json::Map<String, Value>, key: &str) -> bool {
    match props.get(key) {
        None => true,
        Some(Value::Number(value)) => value.as_i64() == Some(0),
        Some(_) => false,
    }
}

/// 合并专用模板门：比共用的标量写资格门更严格，但不改动其他写链的判定。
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
    let width = props.get("Width").and_then(Value::as_i64)?;
    let height = props.get("Height").and_then(Value::as_i64)?;
    if width <= 0 || height <= 0 {
        return None;
    }
    let max_count = props
        .get("StackMaxSize")
        .and_then(Value::as_i64)
        .filter(|value| *value >= 2)?;
    Some((name.to_string(), max_count.min(COUNT_CAP)))
}

fn template_fingerprint(template: &Value) -> Result<String, String> {
    let canonical = serde_json::to_vec(template).map_err(|_| bad("template_unusable"))?;
    let mut input = Vec::with_capacity(TEMPLATE_DOMAIN.len() + canonical.len());
    input.extend_from_slice(TEMPLATE_DOMAIN);
    input.extend_from_slice(&canonical);
    Ok(crate::native_write::sha256_hex(&input))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PlanDigestInput<'a> {
    domain: &'static str,
    role: &'a str,
    template_id: &'a str,
    template_fingerprint: &'a str,
    target_id: &'a str,
    source_id: &'a str,
    field: &'a str,
    max_count: i64,
    moved: i64,
    target_before: i64,
    target_after: i64,
    source_before: i64,
    source_after: i64,
    before_sha256: &'a str,
    after_sha256: &'a str,
}

/// 摘要覆盖执行会消费的全部计划事实；展示名不进入摘要，避免仅语言包变化阻断同一计划。
fn plan_digest(preview: &MergePreview) -> Result<String, String> {
    let input = PlanDigestInput {
        domain: PLAN_DOMAIN,
        role: &preview.role,
        template_id: &preview.template_id,
        template_fingerprint: &preview.template_fingerprint,
        target_id: &preview.target_id,
        source_id: &preview.source_id,
        field: &preview.field,
        max_count: preview.max_count,
        moved: preview.moved,
        target_before: preview.target_before,
        target_after: preview.target_after,
        source_before: preview.source_before,
        source_after: preview.source_after,
        before_sha256: &preview.before_sha256,
        after_sha256: &preview.after_sha256,
    };
    let encoded = serde_json::to_vec(&input).map_err(|_| bad("plan_digest_failed"))?;
    Ok(crate::native_write::sha256_hex(&encoded))
}

/// 纯计数契约：补满目标后来源必须仍有正整数余量，故两叠总数必须严格大于上限。
pub fn overflow_transfer(
    target_count: i64,
    source_count: i64,
    max_count: i64,
) -> Result<Transfer, String> {
    if max_count < 2
        || !(1..=max_count).contains(&target_count)
        || !(1..=max_count).contains(&source_count)
    {
        return Err(bad("invalid_count"));
    }
    let capacity = max_count - target_count;
    if capacity == 0 {
        return Err(bad("target_full"));
    }
    if source_count <= capacity {
        return Err(bad("source_would_empty"));
    }
    Ok(Transfer {
        moved: capacity,
        target_after: max_count,
        source_after: source_count - capacity,
    })
}

struct GlobalInventoryIndex {
    id_counts: HashMap<String, usize>,
    foreign_parent_refs: HashSet<String>,
}

/// 扫描整份档案里的每个角色。仓库根可以是 `null`（真实 Scav 形态），但物品表
/// 必须能逐项读取；不能证明唯一性的未知形态一律拒绝。
fn index_global_inventory(
    raw_value: &Value,
    selected_role: &str,
) -> Result<GlobalInventoryIndex, String> {
    let characters = raw_value
        .get("characters")
        .and_then(Value::as_object)
        .ok_or_else(|| bad("inventory_shape_unknown"))?;
    let mut index = GlobalInventoryIndex {
        id_counts: HashMap::new(),
        foreign_parent_refs: HashSet::new(),
    };
    for (role, character) in characters {
        let inventory = character
            .as_object()
            .and_then(|value| value.get("Inventory"))
            .and_then(Value::as_object)
            .ok_or_else(|| bad("inventory_shape_unknown"))?;
        if !matches!(
            inventory.get("stash"),
            Some(Value::Null) | Some(Value::String(_))
        ) {
            return Err(bad("inventory_shape_unknown"));
        }
        let items = inventory
            .get("items")
            .and_then(Value::as_array)
            .ok_or_else(|| bad("inventory_shape_unknown"))?;
        for item in items {
            let object = item
                .as_object()
                .ok_or_else(|| bad("inventory_shape_unknown"))?;
            if let Some(id) = object.get("_id").and_then(Value::as_str) {
                *index.id_counts.entry(id.to_owned()).or_insert(0) += 1;
            }
            if role != selected_role {
                if let Some(parent) = object.get("parentId").and_then(Value::as_str) {
                    index.foreign_parent_refs.insert(parent.to_owned());
                }
            }
        }
    }
    Ok(index)
}

fn verify_global_candidates(
    index: &GlobalInventoryIndex,
    target_id: &str,
    source_id: &str,
    stash_id: &str,
) -> Result<(), String> {
    let count = |id: &str| index.id_counts.get(id).copied().unwrap_or(0);
    if count(target_id) != 1 {
        return Err(bad("target_id_ambiguous"));
    }
    if count(source_id) != 1 {
        return Err(bad("source_id_ambiguous"));
    }
    if count(stash_id) != 1 {
        return Err(bad("stash_id_ambiguous"));
    }
    if index.foreign_parent_refs.contains(target_id)
        || index.foreign_parent_refs.contains(source_id)
    {
        return Err(bad("has_children"));
    }
    Ok(())
}

fn resolve_stack(
    items: &serde_json::Map<String, Value>,
    locale: &Value,
    stash_id: &str,
    list: &[Value],
    item_id: &str,
    side: &str,
) -> Result<Stack, String> {
    let mut hits = list
        .iter()
        .enumerate()
        .filter(|(_, it)| it.get("_id").and_then(Value::as_str) == Some(item_id));
    let (index, item) = hits
        .next()
        .ok_or_else(|| bad(&format!("{side}_not_found")))?;
    if hits.next().is_some() {
        return Err(bad(&format!("{side}_id_ambiguous")));
    }
    let template_id = item
        .get("_tpl")
        .and_then(Value::as_str)
        .ok_or_else(|| bad("unsupported_item"))?;
    let template = items
        .get(template_id)
        .ok_or_else(|| bad("unsupported_item"))?;
    let (_, max_count) = eligible_template(template).ok_or_else(|| bad("unsupported_item"))?;
    // 两叠都必须是同一角色当前仓库根的直接网格子项，不跨角色、不进容器/装备槽。
    if item.get("parentId").and_then(Value::as_str) != Some(stash_id)
        || item.get("slotId").and_then(Value::as_str) != Some("hideout")
    {
        return Err(bad("not_top_level"));
    }
    if list
        .iter()
        .any(|other| other.get("parentId").and_then(Value::as_str) == Some(item_id))
    {
        return Err(bad("has_children"));
    }
    // 上面先判父子语义，保持非顶层/有子件的既有拒绝原因；此后只接受形状完整的根堆叠。
    let object = item.as_object().ok_or_else(|| bad("unsupported_item"))?;
    const ITEM_KEYS: [&str; 6] = ["_id", "_tpl", "parentId", "slotId", "location", "upd"];
    if object.len() != ITEM_KEYS.len() || !ITEM_KEYS.iter().all(|key| object.contains_key(*key)) {
        return Err(bad("unsupported_item"));
    }
    let location = object
        .get("location")
        .and_then(Value::as_object)
        .ok_or_else(|| bad("unsupported_item"))?;
    if location
        .keys()
        .any(|key| !matches!(key.as_str(), "x" | "y" | "r" | "isSearched"))
    {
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
    let rotation = location
        .get("r")
        .and_then(Value::as_i64)
        .ok_or_else(|| bad("unsupported_item"))?;
    if x < 0 || y < 0 || rotation != 0 || !absent_or_false(location, "isSearched") {
        return Err(bad("unsupported_item"));
    }
    let upd = object
        .get("upd")
        .and_then(Value::as_object)
        .ok_or_else(|| bad("unsupported_item"))?;
    if upd
        .keys()
        .any(|key| !matches!(key.as_str(), "StackObjectsCount" | "SpawnedInSession"))
    {
        return Err(bad("unsupported_item"));
    }
    let spawned_in_session = match upd.get("SpawnedInSession") {
        Some(Value::Bool(false)) => Some(false),
        Some(Value::Bool(true)) => return Err(bad("unsupported_item")),
        None => None,
        Some(_) => return Err(bad("unsupported_item")),
    };
    let count = upd
        .get("StackObjectsCount")
        .and_then(Value::as_i64)
        .ok_or_else(|| bad("unsupported_item"))?;
    if !(1..=max_count).contains(&count) {
        return Err(bad("existing_count_out_of_range"));
    }
    Ok(Stack {
        index,
        template_id: template_id.to_string(),
        name: crate::native_write::display_name(items, locale, template_id),
        count,
        max_count,
        spawned_in_session,
    })
}

fn token_span(raw: &[u8], role: &str, index: usize) -> Result<(usize, usize), String> {
    use crate::native_write::Seg;
    let bom = if raw.starts_with(&[0xEF, 0xBB, 0xBF]) {
        3
    } else {
        0
    };
    let mut at = bom;
    let path = [
        Seg::Key("characters"),
        Seg::Key(role),
        Seg::Key("Inventory"),
        Seg::Key("items"),
        Seg::Index(index),
        Seg::Key("upd"),
        Seg::Key("StackObjectsCount"),
    ];
    crate::native_write::locate(raw, &mut at, &path).map_err(|_| bad("profile_span_lost"))
}

pub(crate) fn prepare_merge(
    raw: &[u8],
    raw_value: &Value,
    db: &Path,
    role: &str,
    target_id: &str,
    source_id: &str,
) -> Result<Prepared, String> {
    let strict_value = strict_json::decode_profile(raw).map_err(|_| bad("profile_json_invalid"))?;
    if strict_value != *raw_value {
        return Err(bad("profile_span_lost"));
    }
    crate::native_write::gate(raw_value, db).map_err(|_| bad("gate_blocked"))?;
    if !matches!(role, "pmc" | "scav") {
        return Err(bad("bad_role"));
    }
    if target_id.is_empty()
        || target_id.len() > 128
        || source_id.is_empty()
        || source_id.len() > 128
    {
        return Err(bad("item_id_invalid"));
    }
    if target_id == source_id {
        return Err(bad("same_item"));
    }
    let items = crate::native_write::load_templates(db).map_err(|_| bad("template_unusable"))?;
    let locale = crate::native_write::read_locale(db, "en");
    let inventory = raw_value
        .pointer(&format!("/characters/{role}/Inventory"))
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
    let global = index_global_inventory(raw_value, role)?;
    let target = resolve_stack(&items, &locale, stash_id, list, target_id, "target")?;
    let source = resolve_stack(&items, &locale, stash_id, list, source_id, "source")?;
    verify_global_candidates(&global, target_id, source_id, stash_id)?;
    if target.template_id != source.template_id {
        return Err(bad("template_mismatch"));
    }
    // 两边各自只允许缺省或 false；缺省与 false 仍不混同，不一致就整对拒绝。
    if target.spawned_in_session != source.spawned_in_session {
        return Err(bad("metadata_mismatch"));
    }
    let template_fingerprint = items
        .get(&target.template_id)
        .ok_or_else(|| bad("template_unusable"))
        .and_then(template_fingerprint)?;
    let transfer = overflow_transfer(target.count, source.count, target.max_count)?;
    let (target_start, target_end) = token_span(raw, role, target.index)?;
    let (source_start, source_end) = token_span(raw, role, source.index)?;
    let target_old = target.count.to_string();
    let source_old = source.count.to_string();
    if &raw[target_start..target_end] != target_old.as_bytes()
        || &raw[source_start..source_end] != source_old.as_bytes()
    {
        return Err(bad("unsupported_scalar_encoding"));
    }
    let mut edits = [
        (target_start, target_end, transfer.target_after.to_string()),
        (source_start, source_end, transfer.source_after.to_string()),
    ];
    edits.sort_by_key(|edit| edit.0);
    if edits[0].0 >= edits[0].1 || edits[0].1 > edits[1].0 || edits[1].0 >= edits[1].1 {
        return Err(bad("profile_span_lost"));
    }
    let mut patched = Vec::with_capacity(raw.len() + 8);
    let mut cursor = 0usize;
    for (start, end, text) in &edits {
        patched.extend_from_slice(&raw[cursor..*start]);
        patched.extend_from_slice(text.as_bytes());
        cursor = *end;
    }
    patched.extend_from_slice(&raw[cursor..]);

    // 字节层只换两个旧数字 token；再按结构与期望树逐项核对，防定位器/解析器分歧。
    let after = strict_json::decode_profile(&patched).map_err(|_| bad("profile_span_lost"))?;
    if strict_value != *raw_value {
        return Err(bad("profile_span_lost"));
    }
    let mut expected = raw_value.clone();
    for (index, value) in [
        (target.index, transfer.target_after),
        (source.index, transfer.source_after),
    ] {
        *expected
            .pointer_mut(&format!(
                "/characters/{role}/Inventory/items/{index}/upd/StackObjectsCount"
            ))
            .ok_or_else(|| bad("profile_span_lost"))? = Value::from(value);
    }
    if after != expected {
        return Err(bad("profile_span_lost"));
    }
    let mut preview = MergePreview {
        role: role.to_string(),
        template_id: target.template_id,
        item_name: target.name,
        target_id: target_id.to_string(),
        source_id: source_id.to_string(),
        field: crate::native_stack::FIELD.to_string(),
        max_count: target.max_count,
        moved: transfer.moved,
        target_before: target.count,
        target_after: transfer.target_after,
        source_before: source.count,
        source_after: transfer.source_after,
        before_sha256: crate::native_write::sha256_hex(raw),
        after_sha256: crate::native_write::sha256_hex(&patched),
        template_fingerprint,
        plan_digest: String::new(),
    };
    preview.plan_digest = plan_digest(&preview)?;
    Ok(Prepared { preview, patched })
}

/// 纯只读规划：只读模板/语言包与调用者给出的档案字节，在内存中算计划；不落盘、不生成备份。
pub fn preview_merge(
    db: &Path,
    raw: &[u8],
    role: &str,
    target_id: &str,
    source_id: &str,
) -> Result<MergePreview, String> {
    let value = strict_json::decode_profile(raw).map_err(|_| bad("profile_json_invalid"))?;
    Ok(prepare_merge(raw, &value, db, role, target_id, source_id)?.preview)
}

fn stack_on_disk(value: &Value, role: &str, item_id: &str) -> Option<(String, i64)> {
    let list = value
        .pointer(&format!("/characters/{role}/Inventory/items"))
        .and_then(Value::as_array)?;
    let mut hits = list
        .iter()
        .filter(|item| item.get("_id").and_then(Value::as_str) == Some(item_id));
    let item = hits.next()?;
    if hits.next().is_some() {
        return None;
    }
    let template = item.get("_tpl").and_then(Value::as_str)?.to_string();
    let count = item
        .pointer("/upd/StackObjectsCount")
        .and_then(Value::as_i64)?;
    Some((template, count))
}

fn verify_merge_disk(path: &Path, preview: &MergePreview) -> bool {
    let Ok(bytes) = fs::read(path) else {
        return false;
    };
    if crate::native_write::sha256_hex(&bytes) != preview.after_sha256 {
        return false;
    }
    let Ok(value) = strict_json::decode_profile(&bytes) else {
        return false;
    };
    let Some((target_template, target_count)) =
        stack_on_disk(&value, &preview.role, &preview.target_id)
    else {
        return false;
    };
    let Some((source_template, source_count)) =
        stack_on_disk(&value, &preview.role, &preview.source_id)
    else {
        return false;
    };
    target_template == preview.template_id
        && source_template == preview.template_id
        && target_count == preview.target_after
        && source_count == preview.source_after
}

/// 每个档案目标独占合并 journal 槽，并与原地堆叠链的 journal 前缀隔离。
fn journal_path(data_dir: &Path, target: &Path) -> PathBuf {
    let key = target.to_string_lossy();
    let digest = crate::native_write::sha256_hex(key.as_bytes());
    data_dir.join(format!("{JOURNAL_PREFIX}{digest}.json"))
}

/// 只读检查撤回点：属于该目标、当前盘面仍是本次写后哈希、原备份仍完整。
fn legacy_undo_available_for(target: &Path, data_dir: &Path) -> bool {
    let Ok(jbytes) = fs::read(journal_path(data_dir, target)) else {
        return false;
    };
    let Ok(journal) = serde_json::from_slice::<Journal>(&jbytes) else {
        return false;
    };
    if journal.version != 1 || Path::new(&journal.target) != target {
        return false;
    }
    let Ok(current) = fs::read(target) else {
        return false;
    };
    if crate::native_write::sha256_hex(&current) != journal.sha_after {
        return false;
    }
    fs::read(&journal.backup)
        .is_ok_and(|backup| crate::native_write::sha256_hex(&backup) == journal.sha_before)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RollbackOutcome {
    Restored,
    Skipped,
    Failed,
}

/// 只在盘面仍等于本次写入的 after 哈希时恢复原文；新出现的进度一律跳过。
/// 这里不是跨进程 CAS；应用外写入者仍由全局写锁之外的停服/排他租约约束。
fn rollback_if_owned<R>(
    target: &Path,
    after_sha256: &str,
    original: &[u8],
    mut restore_fn: R,
) -> RollbackOutcome
where
    R: FnMut(&Path, &[u8]) -> std::io::Result<()>,
{
    let Ok(current) = fs::read(target) else {
        return RollbackOutcome::Failed;
    };
    if crate::native_write::sha256_hex(&current) != after_sha256 {
        return RollbackOutcome::Skipped;
    }
    if restore_fn(target, original).is_err() {
        return RollbackOutcome::Failed;
    }
    match fs::read(target) {
        Ok(bytes) if bytes == original => RollbackOutcome::Restored,
        _ => RollbackOutcome::Failed,
    }
}

fn rollback_error(outcome: RollbackOutcome, ok: &str, skipped: &str, failed: &str) -> String {
    bad(match outcome {
        RollbackOutcome::Restored => ok,
        RollbackOutcome::Skipped => skipped,
        RollbackOutcome::Failed => failed,
    })
}

fn valid_sha256_stamp(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

fn apply_merge_at_impl<F, V, R>(
    target: &Path,
    db: &Path,
    data_dir: &Path,
    role: &str,
    target_id: &str,
    source_id: &str,
    expected_before_sha: &str,
    expected_template_fingerprint: &str,
    expected_plan_digest: &str,
    mut write_fn: F,
    mut verify_fn: V,
    mut restore_fn: R,
) -> Result<MergeApplyResult, String>
where
    F: FnMut(&Path, &[u8]) -> std::io::Result<()>,
    V: FnMut(&Path, &MergePreview) -> bool,
    R: FnMut(&Path, &[u8]) -> std::io::Result<()>,
{
    let raw = fs::read(target).map_err(|_| bad("profile_unreadable"))?;
    let before = crate::native_write::sha256_hex(&raw);
    if expected_before_sha.is_empty() || before != expected_before_sha {
        return Err(bad("profile_changed"));
    }
    let raw_value = strict_json::decode_profile(&raw).map_err(|_| bad("profile_json_invalid"))?;
    if !valid_sha256_stamp(expected_template_fingerprint)
        || !valid_sha256_stamp(expected_plan_digest)
    {
        return Err(bad("plan_mismatch"));
    }
    // 在任何备份/写入之前判断模板是否已变。若合并已因上限改变失去资格，也报模板变化，
    // 让调用者丢弃旧预览，而不是把旧摘要当成可执行授权。
    let current_templates =
        crate::native_write::load_templates(db).map_err(|_| bad("template_unusable"))?;
    for item_id in [target_id, source_id] {
        let Some((template_id, _)) = stack_on_disk(&raw_value, role, item_id) else {
            return Err(bad("plan_mismatch"));
        };
        let template = current_templates
            .get(&template_id)
            .ok_or_else(|| bad("template_unusable"))?;
        if template_fingerprint(template)? != expected_template_fingerprint {
            return Err(bad("template_changed"));
        }
    }
    let prepared = prepare_merge(&raw, &raw_value, db, role, target_id, source_id)?;
    if prepared.preview.template_fingerprint != expected_template_fingerprint {
        return Err(bad("template_changed"));
    }
    if prepared.preview.plan_digest != expected_plan_digest {
        return Err(bad("plan_mismatch"));
    }
    let backup = crate::native_write::backup_original(data_dir, target, &raw)
        .map_err(|_| bad("backup_failed"))?;
    let backup_bytes = fs::read(&backup).map_err(|_| bad("backup_verify_failed"))?;
    if crate::native_write::sha256_hex(&backup_bytes) != before || backup_bytes != raw {
        return Err(bad("backup_verify_failed"));
    }
    let current = fs::read(target).map_err(|_| bad("profile_changed"))?;
    if current != raw {
        return Err(bad("profile_changed"));
    }
    // 写前复核与替换之间的窗口由应用内统一写锁缩小；不是跨进程文件 CAS。
    // 写函数报错不代表未落盘：先复读。只有仍是完全相同的原文才报确定未写的 write_failed；
    // 已是本次完整新字节则继续正常复验；第三种盘面（或读不到）属于结果未知，保留现场不补偿。
    if write_fn(target, &prepared.patched).is_err() {
        let current = fs::read(target).map_err(|_| bad("write_result_unknown"))?;
        if current == raw && crate::native_write::sha256_hex(&current) == before {
            return Err(bad("write_failed"));
        }
        if current != prepared.patched
            || crate::native_write::sha256_hex(&current) != prepared.preview.after_sha256
        {
            return Err(bad("write_result_unknown"));
        }
    }
    if !verify_fn(target, &prepared.preview) {
        let outcome = rollback_if_owned(
            target,
            &prepared.preview.after_sha256,
            &raw,
            &mut restore_fn,
        );
        return Err(rollback_error(
            outcome,
            "verify_failed_rolled_back",
            "verify_failed_rollback_skipped",
            "verify_failed_rollback_failed",
        ));
    }
    let journal = Journal {
        version: 1,
        target: target.to_string_lossy().to_string(),
        backup: backup.to_string_lossy().to_string(),
        sha_before: before,
        sha_after: prepared.preview.after_sha256.clone(),
        role: prepared.preview.role.clone(),
        target_id: prepared.preview.target_id.clone(),
        source_id: prepared.preview.source_id.clone(),
        template_id: prepared.preview.template_id.clone(),
        max_count: prepared.preview.max_count,
        moved: prepared.preview.moved,
        target_before: prepared.preview.target_before,
        target_after: prepared.preview.target_after,
        source_before: prepared.preview.source_before,
        source_after: prepared.preview.source_after,
        at_ms: chrono::Utc::now().timestamp_millis(),
    };
    let jbytes = match serde_json::to_vec(&journal) {
        Ok(bytes) => bytes,
        Err(_) => {
            let outcome = rollback_if_owned(
                target,
                &prepared.preview.after_sha256,
                &raw,
                &mut restore_fn,
            );
            return Err(rollback_error(
                outcome,
                "journal_failed_rolled_back",
                "journal_failed_rollback_skipped",
                "journal_failed_rollback_failed",
            ));
        }
    };
    // 已知残余崩溃窗口：档案已替换而 journal 尚未落盘时进程终止，会留下无撤回点的新字节。
    // 本批以哈希抑制误撤回，不把它伪装成完整 pending-WAL。
    if crate::atomic::write_atomic(journal_path(data_dir, target), &jbytes).is_err() {
        let outcome = rollback_if_owned(
            target,
            &prepared.preview.after_sha256,
            &raw,
            &mut restore_fn,
        );
        return Err(rollback_error(
            outcome,
            "journal_failed_rolled_back",
            "journal_failed_rollback_skipped",
            "journal_failed_rollback_failed",
        ));
    }
    Ok(MergeApplyResult {
        preview: prepared.preview,
        backup_path: backup.to_string_lossy().to_string(),
        operation_id: "legacy-test".to_string(),
        audit_pending: false,
    })
}

/// 确认写内核：预期哈希 → 合并规划 → 自动备份并核验 → 写前复核 → 原子替换 → 重读复验 → journal。
///
/// 调用者必须已持有 `native_write::lock_op()` 并确认游戏/服务端不会并发保存。失败不产生新撤回点；
/// 写后重读或记 journal 失败时，仅在盘面仍等于本次 after 哈希时补偿回写原文。
fn preview_from_manifest(b: &txn::ManifestBody) -> MergePreview {
    MergePreview {
        role: b.role.clone(),
        template_id: b.template_id.clone(),
        item_name: b.item_name.clone(),
        target_id: b.target_id.clone(),
        source_id: b.source_id.clone(),
        field: crate::native_stack::FIELD.to_string(),
        max_count: b.max_count,
        moved: b.moved,
        target_before: b.target_before,
        target_after: b.target_after,
        source_before: b.source_before,
        source_after: b.source_after,
        before_sha256: b.before_sha256.clone(),
        after_sha256: b.after_sha256.clone(),
        template_fingerprint: b.template_fingerprint.clone(),
        plan_digest: b.plan_digest.clone(),
    }
}

fn resealed(body: &txn::ManifestBody) -> Result<txn::Manifest, String> {
    txn::Manifest::seal(body.clone()).map_err(|_| bad("manifest_encode_failed"))
}

fn mark_recovery<P>(
    target: &Path,
    data_dir: &Path,
    manifest: &txn::ManifestBody,
    undo_id: Option<&str>,
    reason: &str,
    persist_fn: &mut P,
) -> bool
where
    P: FnMut(&Path, &Path, &txn::Manifest) -> Result<(), String>,
{
    let mut next = manifest.clone();
    next.phase = txn::Phase::NeedsRecovery;
    next.undo_id = undo_id.map(str::to_string);
    next.reason = Some(reason.to_string());
    let Ok(sealed) = resealed(&next) else {
        return false;
    };
    persist_fn(data_dir, target, &sealed).is_ok()
}

fn mark_final<P>(
    target: &Path,
    data_dir: &Path,
    manifest: &txn::ManifestBody,
    phase: txn::Phase,
    undo_id: Option<&str>,
    persist_fn: &mut P,
) -> bool
where
    P: FnMut(&Path, &Path, &txn::Manifest) -> Result<(), String>,
{
    let mut next = manifest.clone();
    next.phase = phase;
    next.undo_id = undo_id.map(str::to_string);
    next.reason = None;
    let Ok(sealed) = resealed(&next) else {
        return false;
    };
    persist_fn(data_dir, target, &sealed).is_ok()
}

/// 写后语义复验未通过时，先持久化独立回滚意图；仅当盘面仍是本次完整 after 时恢复，
/// 再原子落 `UNDONE`。盘面出现第三种字节、备份不完整或还原未达 before 都保守锁闭。
fn rollback_after_verify_failure<R, P>(
    target: &Path,
    data_dir: &Path,
    original: &[u8],
    operation_id: &str,
    manifest: &mut txn::ManifestBody,
    restore_fn: &mut R,
    persist_fn: &mut P,
) -> String
where
    R: FnMut(&Path, &[u8]) -> std::io::Result<()>,
    P: FnMut(&Path, &Path, &txn::Manifest) -> Result<(), String>,
{
    let intact = txn::backup_matches(&txn::Manifest {
        body: manifest.clone(),
        integrity: String::new(),
    }) && fs::read(&manifest.backup).is_ok_and(|bytes| bytes == original);
    if !intact {
        mark_recovery(
            target,
            data_dir,
            manifest,
            None,
            "backup_invalid",
            persist_fn,
        );
        return bad("verify_failed_rollback_skipped");
    }
    let rollback_id = format!(
        "rollback.{}",
        &crate::native_write::sha256_hex(operation_id.as_bytes())[..16]
    );
    manifest.phase = txn::Phase::Undoing;
    manifest.undo_id = Some(rollback_id.clone());
    manifest.reason = None;
    let intent_ok =
        resealed(manifest).is_ok_and(|sealed| persist_fn(data_dir, target, &sealed).is_ok());
    if !intent_ok {
        mark_recovery(
            target,
            data_dir,
            manifest,
            Some(&rollback_id),
            "rollback_intent_failed",
            persist_fn,
        );
        return bad("verify_failed_rollback_failed");
    }
    let restore_result = restore_fn(target, original);
    let (disk, bytes) = txn::disk_status(target, &manifest.before_sha256, &manifest.after_sha256);
    if disk == txn::DiskStatus::Before && bytes == original {
        let _ = mark_final(
            target,
            data_dir,
            manifest,
            txn::Phase::Undone,
            Some(&rollback_id),
            persist_fn,
        );
        manifest.phase = txn::Phase::Undone;
        return bad("verify_failed_rolled_back");
    }
    if disk == txn::DiskStatus::After && restore_result.is_err() {
        mark_recovery(
            target,
            data_dir,
            manifest,
            Some(&rollback_id),
            "rollback_failed",
            persist_fn,
        );
        return bad("verify_failed_rollback_failed");
    }
    if disk == txn::DiskStatus::External {
        mark_recovery(
            target,
            data_dir,
            manifest,
            Some(&rollback_id),
            "external_state",
            persist_fn,
        );
        return bad("verify_failed_rollback_skipped");
    }
    mark_recovery(
        target,
        data_dir,
        manifest,
        Some(&rollback_id),
        "rollback_verify_failed",
        persist_fn,
    );
    bad("verify_failed_rollback_failed")
}

/// 事务化合并内核：替换前已持久化 `COMMITTING`；终态写入失败给 W2 回执但盘面仍可判定；
/// 任何第三种盘面、坏账本、坏备份或失败的补偿都进入 `NEEDS_RECOVERY`，保留现场。
pub(crate) fn apply_merge_transaction_impl<F, V, R, P>(
    target: &Path,
    db: &Path,
    data_dir: &Path,
    role: &str,
    target_id: &str,
    source_id: &str,
    expected_before_sha: &str,
    expected_template_fingerprint: &str,
    expected_plan_digest: &str,
    operation_id: &str,
    mut write_fn: F,
    mut verify_fn: V,
    mut restore_fn: R,
    mut persist_fn: P,
) -> Result<MergeApplyResult, String>
where
    F: FnMut(&Path, &[u8]) -> std::io::Result<()>,
    V: FnMut(&Path, &MergePreview) -> bool,
    R: FnMut(&Path, &[u8]) -> std::io::Result<()>,
    P: FnMut(&Path, &Path, &txn::Manifest) -> Result<(), String>,
{
    if !txn::valid_operation_id(operation_id) {
        return Err(bad("operation_id_invalid"));
    }
    let state = txn::inspect_ledger(data_dir, target);
    match txn::apply_action(&state, operation_id) {
        Err(code) => return Err(bad(code)),
        Ok(txn::ApplyAction::AlreadyApplied) => {
            let txn::LedgerState::Committed(manifest) = state else {
                return Err(bad("ledger_stale"));
            };
            let b = &manifest.body;
            if b.role != role
                || b.target_id != target_id
                || b.source_id != source_id
                || b.template_fingerprint != expected_template_fingerprint
                || b.plan_digest != expected_plan_digest
                || b.before_sha256 != expected_before_sha
            {
                return Err(bad("operation_reused"));
            }
            return Ok(MergeApplyResult {
                preview: preview_from_manifest(b),
                backup_path: b.backup.clone(),
                operation_id: operation_id.to_string(),
                audit_pending: b.phase == txn::Phase::Committing,
            });
        }
        Ok(txn::ApplyAction::Proceed) => {}
    }
    let raw = fs::read(target).map_err(|_| bad("profile_unreadable"))?;
    let before = crate::native_write::sha256_hex(&raw);
    if expected_before_sha.is_empty() || before != expected_before_sha {
        return Err(bad("profile_changed"));
    }
    let raw_value = strict_json::decode_profile(&raw).map_err(|_| bad("profile_json_invalid"))?;
    if !valid_sha256_stamp(expected_template_fingerprint)
        || !valid_sha256_stamp(expected_plan_digest)
    {
        return Err(bad("plan_mismatch"));
    }
    let current_templates =
        crate::native_write::load_templates(db).map_err(|_| bad("template_unusable"))?;
    for item_id in [target_id, source_id] {
        let Some((template_id, _)) = stack_on_disk(&raw_value, role, item_id) else {
            return Err(bad("plan_mismatch"));
        };
        let template = current_templates
            .get(&template_id)
            .ok_or_else(|| bad("template_unusable"))?;
        if template_fingerprint(template)? != expected_template_fingerprint {
            return Err(bad("template_changed"));
        }
    }
    let prepared = prepare_merge(&raw, &raw_value, db, role, target_id, source_id)?;
    if prepared.preview.template_fingerprint != expected_template_fingerprint {
        return Err(bad("template_changed"));
    }
    if prepared.preview.plan_digest != expected_plan_digest {
        return Err(bad("plan_mismatch"));
    }
    let backup = crate::native_write::backup_original_exclusive(data_dir, target, &raw)
        .map_err(|_| bad("backup_failed"))?;
    let backup_bytes = fs::read(&backup).map_err(|_| bad("backup_verify_failed"))?;
    if backup_bytes.len() as u64 != raw.len() as u64
        || crate::native_write::sha256_hex(&backup_bytes) != before
        || backup_bytes != raw
    {
        return Err(bad("backup_verify_failed"));
    }
    if fs::read(target).map_err(|_| bad("profile_changed"))? != raw {
        return Err(bad("profile_changed"));
    }
    let preview = prepared.preview;
    let body = txn::ManifestBody {
        version: txn::TXN_VERSION,
        apply_id: operation_id.to_string(),
        undo_id: None,
        phase: txn::Phase::Committing,
        target: target.to_string_lossy().into_owned(),
        backup: backup.to_string_lossy().into_owned(),
        target_before: preview.target_before,
        target_after: preview.target_after,
        source_before: preview.source_before,
        source_after: preview.source_after,
        max_count: preview.max_count,
        moved: preview.moved,
        role: preview.role.clone(),
        target_id: preview.target_id.clone(),
        source_id: preview.source_id.clone(),
        template_id: preview.template_id.clone(),
        item_name: preview.item_name.clone(),
        template_fingerprint: preview.template_fingerprint.clone(),
        plan_digest: preview.plan_digest.clone(),
        before_sha256: before.clone(),
        after_sha256: preview.after_sha256.clone(),
        before_len: raw.len() as u64,
        after_len: prepared.patched.len() as u64,
        reason: None,
        at_ms: chrono::Utc::now().timestamp_millis(),
    };
    let mut manifest = resealed(&body)?;
    if persist_fn(data_dir, target, &manifest).is_err() {
        return Err(bad("intent_failed"));
    }
    let (pre_disk, _) = txn::disk_status(target, &before, &preview.after_sha256);
    if pre_disk != txn::DiskStatus::Before {
        mark_recovery(
            target,
            data_dir,
            &manifest.body,
            None,
            "external_write_detected",
            &mut persist_fn,
        );
        return Err(bad("external_write_detected"));
    }
    if let Err(_write_error) = write_fn(target, &prepared.patched) {
        let (disk, bytes) = txn::disk_status(target, &before, &preview.after_sha256);
        if disk == txn::DiskStatus::Before && bytes == raw {
            return Err(bad("write_failed"));
        }
        if disk != txn::DiskStatus::After || bytes != prepared.patched {
            mark_recovery(
                target,
                data_dir,
                &manifest.body,
                None,
                "write_result_unknown",
                &mut persist_fn,
            );
            return Err(bad("write_result_unknown"));
        }
    }
    if !verify_fn(target, &preview) {
        return Err(rollback_after_verify_failure(
            target,
            data_dir,
            &raw,
            operation_id,
            &mut manifest.body,
            &mut restore_fn,
            &mut persist_fn,
        ));
    }
    let mut applied = manifest.body.clone();
    applied.phase = txn::Phase::Applied;
    applied.reason = None;
    let audit_ok =
        resealed(&applied).is_ok_and(|sealed| persist_fn(data_dir, target, &sealed).is_ok());
    if audit_ok {
        manifest.body = applied;
    }
    Ok(MergeApplyResult {
        preview,
        backup_path: backup.to_string_lossy().into_owned(),
        operation_id: operation_id.to_string(),
        audit_pending: !audit_ok,
    })
}

/// 生产写入口：目标档必须先经严格资格校验；原备份排他创建，账本独立槽位持久化。
pub fn apply_merge_transaction(
    target: &Path,
    db: &Path,
    data_dir: &Path,
    role: &str,
    target_id: &str,
    source_id: &str,
    expected_before_sha: &str,
    expected_template_fingerprint: &str,
    expected_plan_digest: &str,
    operation_id: &str,
) -> Result<MergeApplyResult, MergeError> {
    apply_merge_transaction_impl(
        target,
        db,
        data_dir,
        role,
        target_id,
        source_id,
        expected_before_sha,
        expected_template_fingerprint,
        expected_plan_digest,
        operation_id,
        |path, bytes| crate::atomic::write_atomic(path, bytes),
        verify_merge_disk,
        |path, bytes| crate::atomic::write_atomic(path, bytes),
        |store, path, manifest| txn::persist_sealed(store, path, manifest).map_err(str::to_string),
    )
    .map_err(|e| MergeError::from_internal(e, "apply", Some(operation_id)))
}

#[cfg(test)]
fn apply_merge_at(
    target: &Path,
    db: &Path,
    data_dir: &Path,
    role: &str,
    target_id: &str,
    source_id: &str,
    expected_before_sha: &str,
    expected_template_fingerprint: &str,
    expected_plan_digest: &str,
) -> Result<MergeApplyResult, String> {
    apply_merge_at_impl(
        target,
        db,
        data_dir,
        role,
        target_id,
        source_id,
        expected_before_sha,
        expected_template_fingerprint,
        expected_plan_digest,
        |path, bytes| crate::atomic::write_atomic(path, bytes),
        verify_merge_disk,
        |path, bytes| crate::atomic::write_atomic(path, bytes),
    )
}

fn undo_merge_at_impl<R>(
    target: &Path,
    data_dir: &Path,
    mut restore_fn: R,
) -> Result<MergeUndoResult, String>
where
    R: FnMut(&Path, &[u8]) -> std::io::Result<()>,
{
    let jpath = journal_path(data_dir, target);
    if !jpath.is_file() {
        return Err(bad("nothing_to_undo"));
    }
    let jbytes = fs::read(&jpath).map_err(|_| bad("journal_invalid"))?;
    let journal: Journal = serde_json::from_slice(&jbytes).map_err(|_| bad("journal_invalid"))?;
    if journal.version != 1 || Path::new(&journal.target) != target {
        return Err(bad("journal_invalid"));
    }
    let current = fs::read(target).map_err(|_| bad("undo_conflict"))?;
    if crate::native_write::sha256_hex(&current) != journal.sha_after {
        return Err(bad("undo_conflict"));
    }
    let backup = fs::read(&journal.backup).map_err(|_| bad("backup_unavailable"))?;
    if crate::native_write::sha256_hex(&backup) != journal.sha_before {
        return Err(bad("backup_corrupt"));
    }
    match rollback_if_owned(target, &journal.sha_after, &backup, &mut restore_fn) {
        RollbackOutcome::Restored => {}
        RollbackOutcome::Skipped => return Err(bad("undo_conflict")),
        RollbackOutcome::Failed => return Err(bad("restore_failed")),
    }
    let restored = fs::read(target).map_err(|_| bad("verify_after_restore_failed"))?;
    if restored != backup || crate::native_write::sha256_hex(&restored) != journal.sha_before {
        return Err(bad("verify_after_restore_failed"));
    }
    let _ = fs::remove_file(&jpath);
    Ok(MergeUndoResult {
        operation_id: "legacy-test".to_string(),
        apply_operation_id: "legacy-test".to_string(),
        role: journal.role,
        target_id: journal.target_id,
        source_id: journal.source_id,
        field: crate::native_stack::FIELD.to_string(),
        restored_target_count: journal.target_before,
        restored_source_count: journal.source_before,
        profile_sha256: journal.sha_before,
        already_undone: false,
        audit_pending: false,
    })
}

/// 只撤回盘面仍等于本次合并写后版本且备份完整的最近一次合并；游戏另行保存后拒绝覆盖。
fn undo_result_from_manifest(
    b: &txn::ManifestBody,
    undo_id: &str,
    already_undone: bool,
    audit_pending: bool,
) -> MergeUndoResult {
    MergeUndoResult {
        operation_id: undo_id.to_string(),
        apply_operation_id: b.apply_id.clone(),
        role: b.role.clone(),
        target_id: b.target_id.clone(),
        source_id: b.source_id.clone(),
        field: crate::native_stack::FIELD.to_string(),
        restored_target_count: b.target_before,
        restored_source_count: b.source_before,
        profile_sha256: b.before_sha256.clone(),
        already_undone,
        audit_pending,
    }
}

/// 事务化撤回：先持久化 `UNDOING` 与独立操作 ID，再核对备份与当前 after 字节并恢复。
/// 恢复成功后只写 `UNDONE` 墓碑、不删账本；终态回执失败保留可判定盘面并标记审计待确认。
pub(crate) fn undo_merge_transaction_impl<R, P>(
    target: &Path,
    data_dir: &Path,
    undo_id: &str,
    mut restore_fn: R,
    mut persist_fn: P,
) -> Result<MergeUndoResult, String>
where
    R: FnMut(&Path, &[u8]) -> std::io::Result<()>,
    P: FnMut(&Path, &Path, &txn::Manifest) -> Result<(), String>,
{
    let state = txn::inspect_ledger(data_dir, target);
    let mut manifest = match txn::undo_action(&state, undo_id) {
        Err(code) => return Err(bad(code)),
        Ok(txn::UndoAction::AlreadyUndone(mut m)) => {
            let mut audit_pending = m.body.phase != txn::Phase::Undone;
            if audit_pending
                && mark_final(
                    target,
                    data_dir,
                    &m.body,
                    txn::Phase::Undone,
                    Some(undo_id),
                    &mut persist_fn,
                )
            {
                m.body.phase = txn::Phase::Undone;
                audit_pending = false;
            }
            return Ok(undo_result_from_manifest(
                &m.body,
                undo_id,
                true,
                audit_pending,
            ));
        }
        Ok(txn::UndoAction::WriteIntent(m)) => {
            if persist_fn(data_dir, target, &m).is_err() {
                return Err(bad("undo_intent_failed"));
            }
            m
        }
        Ok(txn::UndoAction::Resume(m)) => m,
    };
    let backup_bytes = match fs::read(&manifest.body.backup) {
        Ok(bytes)
            if bytes.len() as u64 == manifest.body.before_len
                && crate::native_write::sha256_hex(&bytes) == manifest.body.before_sha256 =>
        {
            bytes
        }
        _ => {
            mark_recovery(
                target,
                data_dir,
                &manifest.body,
                manifest.body.undo_id.as_deref(),
                "backup_invalid",
                &mut persist_fn,
            );
            return Err(bad("backup_invalid"));
        }
    };
    let (disk, _) = txn::disk_status(
        target,
        &manifest.body.before_sha256,
        &manifest.body.after_sha256,
    );
    match disk {
        txn::DiskStatus::After => {}
        txn::DiskStatus::Before => {
            let audit_ok = mark_final(
                target,
                data_dir,
                &manifest.body,
                txn::Phase::Undone,
                Some(undo_id),
                &mut persist_fn,
            );
            if audit_ok {
                manifest.body.phase = txn::Phase::Undone;
            }
            return Ok(undo_result_from_manifest(
                &manifest.body,
                undo_id,
                true,
                !audit_ok,
            ));
        }
        txn::DiskStatus::External | txn::DiskStatus::Unreadable => {
            mark_recovery(
                target,
                data_dir,
                &manifest.body,
                Some(undo_id),
                "undo_target_conflict",
                &mut persist_fn,
            );
            return Err(bad("undo_failed"));
        }
    }
    let restore_result = restore_fn(target, &backup_bytes);
    let (after_disk, after_bytes) = txn::disk_status(
        target,
        &manifest.body.before_sha256,
        &manifest.body.after_sha256,
    );
    if after_disk == txn::DiskStatus::Before && after_bytes == backup_bytes {
        let audit_ok = mark_final(
            target,
            data_dir,
            &manifest.body,
            txn::Phase::Undone,
            Some(undo_id),
            &mut persist_fn,
        );
        if audit_ok {
            manifest.body.phase = txn::Phase::Undone;
        }
        return Ok(undo_result_from_manifest(
            &manifest.body,
            undo_id,
            false,
            !audit_ok,
        ));
    }
    let reason = if after_disk == txn::DiskStatus::After && restore_result.is_err() {
        "undo_write_failed"
    } else if after_disk == txn::DiskStatus::External {
        "undo_external_state"
    } else {
        "undo_verify_failed"
    };
    mark_recovery(
        target,
        data_dir,
        &manifest.body,
        Some(undo_id),
        reason,
        &mut persist_fn,
    );
    Err(bad("undo_failed"))
}

/// 生产撤回入口；调用者必须已持有应用写锁并完成当前档校验。
pub fn undo_merge_transaction(
    target: &Path,
    data_dir: &Path,
    operation_id: &str,
) -> Result<MergeUndoResult, MergeError> {
    undo_merge_transaction_impl(
        target,
        data_dir,
        operation_id,
        |path, bytes| crate::atomic::write_atomic(path, bytes),
        |store, path, manifest| txn::persist_sealed(store, path, manifest).map_err(str::to_string),
    )
    .map_err(|e| MergeError::from_internal(e, "undo", Some(operation_id)))
}

/// 只有账本判定为已提交或可续做撤回时才显示可撤回；恢复锁闭、墓碑与旧日志都不算。
pub fn undo_available_for(target: &Path, data_dir: &Path) -> bool {
    if matches!(
        txn::inspect_ledger(data_dir, target),
        txn::LedgerState::Committed(_) | txn::LedgerState::UndoPending(_)
    ) {
        return true;
    }
    #[cfg(test)]
    {
        return legacy_undo_available_for(target, data_dir);
    }
    #[cfg(not(test))]
    {
        false
    }
}

#[cfg(test)]
fn undo_merge_at(target: &Path, data_dir: &Path) -> Result<MergeUndoResult, String> {
    undo_merge_at_impl(target, data_dir, |path, bytes| {
        crate::atomic::write_atomic(path, bytes)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;
    use std::path::PathBuf;

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join("native-merge")
            .join(name)
    }

    fn db() -> PathBuf {
        fixture("db")
    }

    fn raw_fixture() -> Vec<u8> {
        fs::read(fixture("profile-pmc-overflow.json")).unwrap()
    }

    fn edited(mutate: impl FnOnce(&mut Value)) -> Vec<u8> {
        let mut value = crate::native_write::decode_profile(&raw_fixture()).unwrap();
        mutate(&mut value);
        serde_json::to_vec(&value).unwrap()
    }

    fn preview(raw: &[u8], role: &str, target: &str, source: &str) -> Result<MergePreview, String> {
        preview_merge(&db(), raw, role, target, source)
    }

    fn assert_error(raw: &[u8], role: &str, target: &str, source: &str, code: &str) {
        assert_eq!(
            preview(raw, role, target, source),
            Err(format!("native_merge:{code}")),
            "target={target} source={source}"
        );
    }

    fn preview_with_template(mutate: impl FnOnce(&mut Value)) -> Result<MergePreview, String> {
        let root = scratch("strict-template");
        let changed = root.join("db");
        copy_dir(&db(), &changed);
        let path = changed.join("templates/items.json");
        let mut templates: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        mutate(&mut templates["AMMO_TPL"]);
        fs::write(&path, serde_json::to_vec(&templates).unwrap()).unwrap();
        let result = preview_merge(
            &changed,
            &raw_fixture(),
            "pmc",
            "ammo_target",
            "ammo_source",
        );
        let _ = fs::remove_dir_all(root);
        result
    }

    fn with_stack(index: usize, mutate: impl FnOnce(&mut Value)) -> Vec<u8> {
        edited(|value| {
            mutate(&mut value["characters"]["pmc"]["Inventory"]["items"][index]);
        })
    }

    fn assert_stack_rejected(index: usize, mutate: impl FnOnce(&mut Value), code: &str) {
        let raw = with_stack(index, mutate);
        assert_error(&raw, "pmc", "ammo_target", "ammo_source", code);
    }

    #[test]
    fn overflow_transfer_enforces_boundaries_for_every_count() {
        assert_eq!(
            overflow_transfer(50, 50, 80),
            Ok(Transfer {
                moved: 30,
                target_after: 80,
                source_after: 20
            })
        );
        assert_eq!(overflow_transfer(80, 50, 80), Err(bad("target_full")));
        assert_eq!(
            overflow_transfer(50, 30, 80),
            Err(bad("source_would_empty"))
        );
        for (target, source, max) in [
            (0, 50, 80),
            (-1, 50, 80),
            (81, 50, 80),
            (50, 0, 80),
            (50, -5, 80),
            (50, 81, 80),
            (0, 1, 1),
            (1, 1, -2),
        ] {
            assert_eq!(
                overflow_transfer(target, source, max),
                Err(bad("invalid_count")),
                "{target}+{source}/{max}"
            );
        }
        // 穷举小上限下的所有合法单叠计数：只有严格溢出的整对成立，总数守恒且来源永不归零。
        for max in 2..=120 {
            for target in 1..=max {
                for source in 1..=max {
                    let actual = overflow_transfer(target, source, max);
                    if target == max {
                        assert_eq!(actual, Err(bad("target_full")));
                    } else if target + source > max {
                        let plan = actual.unwrap();
                        assert_eq!(plan.target_after, max);
                        assert!(plan.source_after >= 1 && plan.source_after <= max);
                        assert!(plan.moved >= 1 && plan.moved < source);
                        assert_eq!(plan.moved, source - plan.source_after);
                        assert_eq!(plan.target_after + plan.source_after, target + source);
                    } else {
                        assert_eq!(actual, Err(bad("source_would_empty")));
                    }
                }
            }
        }
    }

    #[test]
    fn preview_rewrites_only_two_count_tokens_and_preserves_bom_and_unknown_data() {
        let db = db();
        let raw = raw_fixture();
        assert!(String::from_utf8_lossy(&raw).contains("Stack\\u004fbjectsCount"));
        let value = crate::native_write::decode_profile(&raw).unwrap();
        let prepared =
            prepare_merge(&raw, &value, &db, "pmc", "ammo_target", "ammo_source").unwrap();
        let p = &prepared.preview;
        assert_eq!(
            p,
            &preview(&raw, "pmc", "ammo_target", "ammo_source").unwrap()
        );
        assert_eq!(
            (
                p.role.as_str(),
                p.template_id.as_str(),
                p.item_name.as_str(),
                p.target_id.as_str(),
                p.source_id.as_str(),
                p.field.as_str()
            ),
            (
                "pmc",
                "AMMO_TPL",
                "Synthetic cartridges",
                "ammo_target",
                "ammo_source",
                "upd.StackObjectsCount"
            )
        );
        assert_eq!(
            (
                p.max_count,
                p.moved,
                p.target_before,
                p.target_after,
                p.source_before,
                p.source_after
            ),
            (80, 30, 50, 80, 50, 20)
        );
        assert_eq!(p.before_sha256, crate::native_write::sha256_hex(&raw));
        assert_eq!(
            p.after_sha256,
            crate::native_write::sha256_hex(&prepared.patched)
        );
        let (target_start, target_end) = token_span(&raw, "pmc", 1).unwrap();
        let (source_start, source_end) = token_span(&raw, "pmc", 2).unwrap();
        assert_eq!(&raw[target_start..target_end], b"50");
        assert_eq!(&raw[source_start..source_end], b"50");
        assert!(target_end <= source_start);
        let mut expected = Vec::new();
        expected.extend_from_slice(&raw[..target_start]);
        expected.extend_from_slice(b"80");
        expected.extend_from_slice(&raw[target_end..source_start]);
        expected.extend_from_slice(b"20");
        expected.extend_from_slice(&raw[source_end..]);
        assert_eq!(prepared.patched, expected);
        assert!(String::from_utf8_lossy(&prepared.patched).contains("Stack\\u004fbjectsCount"));

        let after = crate::native_write::decode_profile(&prepared.patched).unwrap();
        assert_eq!(
            after.pointer("/characters/pmc/Inventory/items/1/upd/StackObjectsCount"),
            Some(&json!(80))
        );
        assert_eq!(
            after.pointer("/characters/pmc/Inventory/items/2/upd/StackObjectsCount"),
            Some(&json!(20))
        );
        assert_eq!(after["big"], json!(18446744073709551615u64));
        assert_eq!(after["ratio"], json!(1.25));
        assert_eq!(after["unknownTopLevel"], value["unknownTopLevel"]);
        assert_eq!(after["info"], value["info"]);
        assert_eq!(
            after["characters"]["pmc"]["Inventory"]["unknownExtra"],
            value["characters"]["pmc"]["Inventory"]["unknownExtra"]
        );
        assert_eq!(
            after["characters"]["pmc"]["Inventory"]["items"][1]["upd"]["SpawnedInSession"],
            json!(false)
        );
        assert_eq!(
            after["characters"]["pmc"]["Inventory"]["items"][2]["location"],
            json!({"x": 1, "y": 0, "r": 0})
        );
        assert_eq!(after["characters"]["scav"], value["characters"]["scav"]);

        let mut with_bom = vec![0xEF, 0xBB, 0xBF];
        with_bom.extend_from_slice(&raw);
        let bom_plan = prepare_merge(
            &with_bom,
            &crate::native_write::decode_profile(&with_bom).unwrap(),
            &db,
            "pmc",
            "ammo_target",
            "ammo_source",
        )
        .unwrap();
        assert_eq!(&bom_plan.patched[..3], &[0xEF, 0xBB, 0xBF]);
        assert_eq!(&bom_plan.patched[3..], prepared.patched.as_slice());
        assert_eq!(
            bom_plan.preview.before_sha256,
            crate::native_write::sha256_hex(&with_bom)
        );
        assert_ne!(bom_plan.preview.after_sha256, p.after_sha256);
        assert_eq!(fs::read(fixture("profile-pmc-overflow.json")).unwrap(), raw);
    }

    #[test]
    fn preview_handles_growing_and_shrinking_tokens_in_either_item_order() {
        let db = db();
        let raw = raw_fixture();
        let value = crate::native_write::decode_profile(&raw).unwrap();
        let forward =
            prepare_merge(&raw, &value, &db, "pmc", "cash_target", "cash_source").unwrap();
        let p = &forward.preview;
        assert_eq!(
            (
                p.max_count,
                p.moved,
                p.target_before,
                p.target_after,
                p.source_before,
                p.source_after
            ),
            (100, 93, 7, 100, 98, 5)
        );
        let (target_start, target_end) = token_span(&raw, "pmc", 12).unwrap();
        let (source_start, source_end) = token_span(&raw, "pmc", 13).unwrap();
        assert_eq!(&raw[target_start..target_end], b"7");
        assert_eq!(&raw[source_start..source_end], b"98");
        let mut expected = Vec::new();
        expected.extend_from_slice(&raw[..target_start]);
        expected.extend_from_slice(b"100");
        expected.extend_from_slice(&raw[target_end..source_start]);
        expected.extend_from_slice(b"5");
        expected.extend_from_slice(&raw[source_end..]);
        assert_eq!(forward.patched, expected);
        assert_eq!(forward.patched.len(), raw.len() + 1);
        assert_eq!(&forward.patched[..target_start], &raw[..target_start]);
        let after = crate::native_write::decode_profile(&forward.patched).unwrap();
        assert_eq!(
            after.pointer("/characters/pmc/Inventory/items/12/upd/StackObjectsCount"),
            Some(&json!(100))
        );
        assert_eq!(
            after.pointer("/characters/pmc/Inventory/items/13/upd/StackObjectsCount"),
            Some(&json!(5))
        );
        assert_eq!(after["big"], json!(18446744073709551615u64));
        assert_eq!(after["info"], value["info"]);

        // 目标下标大于来源下标：98 容 2 后到 100，7 留 5；验证两处 span 按原字节顺序安全拼接。
        let reverse =
            prepare_merge(&raw, &value, &db, "pmc", "cash_source", "cash_target").unwrap();
        assert_eq!(
            (
                reverse.preview.target_before,
                reverse.preview.target_after,
                reverse.preview.source_before,
                reverse.preview.source_after,
                reverse.preview.moved
            ),
            (98, 100, 7, 5, 2)
        );
        assert_eq!(reverse.patched.len(), raw.len() + 1);
        let (low_start, low_end) = token_span(&raw, "pmc", 12).unwrap();
        let (high_start, high_end) = token_span(&raw, "pmc", 13).unwrap();
        let mut expected_reverse = Vec::new();
        expected_reverse.extend_from_slice(&raw[..low_start]);
        expected_reverse.extend_from_slice(b"5");
        expected_reverse.extend_from_slice(&raw[low_end..high_start]);
        expected_reverse.extend_from_slice(b"100");
        expected_reverse.extend_from_slice(&raw[high_end..]);
        assert_eq!(reverse.patched, expected_reverse);
        let after_reverse = crate::native_write::decode_profile(&reverse.patched).unwrap();
        assert_eq!(
            after_reverse.pointer("/characters/pmc/Inventory/items/12/upd/StackObjectsCount"),
            Some(&json!(5))
        );
        assert_eq!(
            after_reverse.pointer("/characters/pmc/Inventory/items/13/upd/StackObjectsCount"),
            Some(&json!(100))
        );
        assert_eq!(
            reverse.preview.after_sha256,
            crate::native_write::sha256_hex(&reverse.patched)
        );
    }

    #[test]
    fn preview_scopes_role_and_applies_effective_template_cap() {
        let raw = raw_fixture();
        let db = db();
        let value = crate::native_write::decode_profile(&raw).unwrap();
        let scav = prepare_merge(&raw, &value, &db, "scav", "scav_target", "scav_source").unwrap();
        let p = &scav.preview;
        assert_eq!(
            (
                p.role.as_str(),
                p.max_count,
                p.moved,
                p.target_before,
                p.target_after,
                p.source_before,
                p.source_after
            ),
            ("scav", 80, 10, 70, 80, 20, 10)
        );
        assert_eq!(
            scav.preview.before_sha256,
            crate::native_write::sha256_hex(&raw)
        );
        assert_eq!(
            scav.preview.after_sha256,
            crate::native_write::sha256_hex(&scav.patched)
        );
        let after_scav = crate::native_write::decode_profile(&scav.patched).unwrap();
        assert_eq!(scav.patched.len(), raw.len());
        assert_eq!(
            after_scav.pointer("/characters/scav/Inventory/items/1/upd/StackObjectsCount"),
            Some(&json!(80))
        );
        assert_eq!(
            after_scav.pointer("/characters/scav/Inventory/items/2/upd/StackObjectsCount"),
            Some(&json!(10))
        );
        assert_eq!(
            after_scav.pointer("/characters/pmc"),
            value.pointer("/characters/pmc")
        );
        assert_error(
            &raw,
            "pmc",
            "scav_target",
            "scav_source",
            "target_not_found",
        );
        assert_error(
            &raw,
            "scav",
            "ammo_target",
            "ammo_source",
            "target_not_found",
        );

        let caps = crate::native_write::load_templates(&db).unwrap();
        assert_eq!(caps["CAP_TPL"]["_props"]["StackMaxSize"], json!(9000000));
        let huge = prepare_merge(&raw, &value, &db, "pmc", "huge_target", "huge_source").unwrap();
        let h = &huge.preview;
        assert_eq!(
            (
                h.max_count,
                h.moved,
                h.target_before,
                h.target_after,
                h.source_before,
                h.source_after,
                h.item_name.as_str()
            ),
            (
                1_000_000,
                100_000,
                900_000,
                1_000_000,
                200_000,
                100_000,
                "Synthetic bulk ration"
            )
        );
        assert_eq!(huge.patched.len(), raw.len() + 1);
        let after_huge = crate::native_write::decode_profile(&huge.patched).unwrap();
        assert_eq!(
            after_huge.pointer("/characters/pmc/Inventory/items/15/upd/StackObjectsCount"),
            Some(&json!(1_000_000))
        );
        assert_eq!(
            after_huge.pointer("/characters/pmc/Inventory/items/16/upd/StackObjectsCount"),
            Some(&json!(100_000))
        );
        assert_eq!(
            after_huge.pointer("/characters/scav"),
            value.pointer("/characters/scav")
        );
        assert_eq!(
            huge.preview.after_sha256,
            crate::native_write::sha256_hex(&huge.patched)
        );
    }

    #[test]
    fn full_source_donates_only_target_capacity_and_total_is_conserved() {
        let raw = raw_fixture();
        let value = crate::native_write::decode_profile(&raw).unwrap();
        let plan = prepare_merge(&raw, &value, &db(), "pmc", "ammo_target", "ammo_full").unwrap();
        assert_eq!(
            (
                plan.preview.moved,
                plan.preview.target_before,
                plan.preview.target_after,
                plan.preview.source_before,
                plan.preview.source_after
            ),
            (30, 50, 80, 80, 50)
        );
        assert_eq!(
            plan.preview.target_before + plan.preview.source_before,
            plan.preview.target_after + plan.preview.source_after
        );
        assert!(plan.preview.source_after >= 1);
        let after = crate::native_write::decode_profile(&plan.patched).unwrap();
        let items = &after["characters"]["pmc"]["Inventory"]["items"];
        assert_eq!(items.as_array().unwrap().len(), 25);
        assert_eq!(items[1]["upd"]["StackObjectsCount"], json!(80));
        assert_eq!(items[3]["upd"]["StackObjectsCount"], json!(50));
        assert_eq!(items[1]["_id"], json!("ammo_target"));
        assert_eq!(items[1]["location"], json!({"x": 0, "y": 0, "r": 0}));
        assert_eq!(items[3]["location"], json!({"x": 2, "y": 0, "r": 0}));
        assert_eq!(
            plan.preview.after_sha256,
            crate::native_write::sha256_hex(&plan.patched)
        );
    }

    #[test]
    fn preview_rejects_bad_gate_shape_ids_and_duplicate_targets() {
        let raw = raw_fixture();
        assert_error(&raw, "trader", "ammo_target", "ammo_source", "bad_role");
        let long = "x".repeat(129);
        assert_error(&raw, "pmc", "", "ammo_source", "item_id_invalid");
        assert_error(&raw, "pmc", &long, "ammo_source", "item_id_invalid");
        assert_error(&raw, "pmc", "ammo_target", "", "item_id_invalid");
        assert_error(&raw, "pmc", "ammo_target", &long, "item_id_invalid");
        assert_error(&raw, "pmc", "ammo_target", "ammo_target", "same_item");
        assert_error(
            &raw,
            "pmc",
            "missing_target",
            "ammo_source",
            "target_not_found",
        );
        assert_error(
            &raw,
            "pmc",
            "ammo_target",
            "missing_source",
            "source_not_found",
        );
        for version in ["5.1.0", "4.1.1", "4.2.0", "6.0.0"] {
            let changed = edited(|value| {
                *value.pointer_mut("/spt/version").unwrap() = json!(version);
            });
            assert_error(
                &changed,
                "pmc",
                "ammo_target",
                "ammo_source",
                "gate_blocked",
            );
        }
        let no_stash = edited(|value| {
            *value
                .pointer_mut("/characters/scav/Inventory/stash")
                .unwrap() = Value::Null;
        });
        assert_error(
            &no_stash,
            "scav",
            "scav_target",
            "scav_source",
            "inventory_shape_unknown",
        );

        let duplicate_target = edited(|value| {
            let list = value
                .pointer_mut("/characters/pmc/Inventory/items")
                .and_then(Value::as_array_mut)
                .unwrap();
            let clone = list[1].clone();
            list.push(clone);
        });
        assert_error(
            &duplicate_target,
            "pmc",
            "ammo_target",
            "ammo_source",
            "target_id_ambiguous",
        );
        let duplicate_source = edited(|value| {
            let list = value
                .pointer_mut("/characters/pmc/Inventory/items")
                .and_then(Value::as_array_mut)
                .unwrap();
            let clone = list[2].clone();
            list.push(clone);
        });
        assert_error(
            &duplicate_source,
            "pmc",
            "ammo_target",
            "ammo_source",
            "source_id_ambiguous",
        );
        assert_eq!(
            preview(b"{not json", "pmc", "ammo_target", "ammo_source"),
            Err("native_merge:profile_json_invalid".to_string())
        );
    }

    #[test]
    fn preview_rejects_nonordinary_items_and_noncount_metadata() {
        let raw = raw_fixture();
        assert_error(
            &raw,
            "pmc",
            "ammo_target",
            "cash_source",
            "template_mismatch",
        );
        assert_error(&raw, "pmc", "ammo_target", "ammo_raw", "metadata_mismatch");
        assert_error(
            &raw,
            "pmc",
            "ammo_target",
            "ammo_mismatch",
            "unsupported_item",
        );
        assert_error(&raw, "pmc", "ammo_raw", "ammo_source", "metadata_mismatch");
        for bad in ["gun_a", "single_a", "container_pmc"] {
            assert_error(&raw, "pmc", "ammo_target", bad, "unsupported_item");
            assert_error(&raw, "pmc", bad, "ammo_source", "unsupported_item");
        }
        for bad in ["ammo_badkey", "ammo_badbool", "ammo_strcount"] {
            assert_error(&raw, "pmc", "ammo_target", bad, "unsupported_item");
            assert_error(&raw, "pmc", bad, "ammo_source", "unsupported_item");
        }
        assert_error(&raw, "pmc", "ammo_target", "ammo_nested", "not_top_level");
        assert_error(&raw, "pmc", "ammo_nested", "ammo_source", "not_top_level");
        assert_error(&raw, "pmc", "ammo_child", "ammo_source", "has_children");
        assert_error(&raw, "pmc", "ammo_target", "ammo_child", "has_children");

        let wrong_slot = edited(|value| {
            *value
                .pointer_mut("/characters/pmc/Inventory/items/2/slotId")
                .unwrap() = json!("main");
        });
        assert_error(
            &wrong_slot,
            "pmc",
            "ammo_target",
            "ammo_source",
            "not_top_level",
        );
        let unknown_template = edited(|value| {
            *value
                .pointer_mut("/characters/pmc/Inventory/items/2/_tpl")
                .unwrap() = json!("NO_SUCH_TPL");
        });
        assert_error(
            &unknown_template,
            "pmc",
            "ammo_target",
            "ammo_source",
            "unsupported_item",
        );
        let no_upd = edited(|value| {
            value
                .pointer_mut("/characters/pmc/Inventory/items/2")
                .and_then(Value::as_object_mut)
                .unwrap()
                .remove("upd");
        });
        assert_error(
            &no_upd,
            "pmc",
            "ammo_target",
            "ammo_source",
            "unsupported_item",
        );
    }

    #[test]
    fn preview_rejects_out_of_range_and_would_empty_pairs() {
        let raw = raw_fixture();
        assert_error(&raw, "pmc", "ammo_full", "ammo_source", "target_full");
        // 50 + 30 == 80：补满目标的同一操作会把来源清零，需要删记录，本小步拒绝。
        assert_error(
            &raw,
            "pmc",
            "ammo_target",
            "ammo_small",
            "source_would_empty",
        );
        let below = edited(|value| {
            *value
                .pointer_mut("/characters/pmc/Inventory/items/4/upd/StackObjectsCount")
                .unwrap() = json!(20);
        });
        assert_error(
            &below,
            "pmc",
            "ammo_target",
            "ammo_small",
            "source_would_empty",
        );
        assert_error(
            &raw,
            "pmc",
            "ammo_target",
            "ammo_over",
            "existing_count_out_of_range",
        );
        assert_error(
            &raw,
            "pmc",
            "ammo_over",
            "ammo_source",
            "existing_count_out_of_range",
        );
        assert_error(
            &raw,
            "pmc",
            "ammo_target",
            "ammo_zero",
            "existing_count_out_of_range",
        );
        assert_error(
            &raw,
            "pmc",
            "ammo_zero",
            "ammo_source",
            "existing_count_out_of_range",
        );
        let negative = edited(|value| {
            *value
                .pointer_mut("/characters/pmc/Inventory/items/4/upd/StackObjectsCount")
                .unwrap() = json!(-1);
        });
        assert_error(
            &negative,
            "pmc",
            "ammo_target",
            "ammo_small",
            "existing_count_out_of_range",
        );
    }

    #[test]
    fn merge_template_gate_requires_fixed_nonempty_shapes_and_plain_capacity() {
        assert!(preview_with_template(|_| {}).is_ok());
        for prefix in [
            "item_meds_",
            "item_food_",
            "item_drink_",
            "item_money_",
            "patron_",
        ] {
            let name = format!("{prefix}synthetic_probe");
            assert!(
                preview_with_template(|template| template["_name"] = json!(name)).is_ok(),
                "{prefix}"
            );
        }
        for key in ["Grids", "Slots"] {
            assert!(
                preview_with_template(|template| template["_props"][key] = json!([])).is_ok(),
                "{key}=[]"
            );
        }
        for key in [
            "Foldable",
            "ExtraSizeForceAdd",
            "QuestItem",
            "UnlimitedCount",
        ] {
            assert!(
                preview_with_template(|template| template["_props"][key] = json!(false)).is_ok(),
                "{key}=false"
            );
        }
        for key in [
            "ExtraSizeLeft",
            "ExtraSizeRight",
            "ExtraSizeUp",
            "ExtraSizeDown",
        ] {
            assert!(
                preview_with_template(|template| template["_props"][key] = json!(0)).is_ok(),
                "{key}=0"
            );
        }
        assert!(preview_with_template(|template| {
            let props = template["_props"].as_object_mut().unwrap();
            for key in [
                "Foldable",
                "ExtraSizeForceAdd",
                "QuestItem",
                "UnlimitedCount",
            ] {
                props.insert(key.to_string(), Value::Bool(false));
            }
            for key in [
                "ExtraSizeLeft",
                "ExtraSizeRight",
                "ExtraSizeUp",
                "ExtraSizeDown",
            ] {
                props.insert(key.to_string(), json!(0));
            }
            props.insert("Grids".to_string(), json!([]));
            props.insert("Slots".to_string(), json!([]));
            props.insert("Width".to_string(), json!(2));
            props.insert("Height".to_string(), json!(3));
        })
        .is_ok());

        for value in [json!("Node"), json!("Item "), json!(null), json!(1)] {
            let result = preview_with_template(|template| template["_type"] = value.clone());
            assert_eq!(result, Err(bad("unsupported_item")), "_type={value}");
        }
        assert!(preview_with_template(|template| {
            let _ = template.as_object_mut().unwrap().remove("_type");
        })
        .unwrap_err()
        .contains("unsupported_item"));
        for value in [
            json!("item_ammo_synthetic"),
            json!("patron"),
            json!("item_meds"),
            json!(null),
            json!(1),
        ] {
            let result = preview_with_template(|template| template["_name"] = value.clone());
            assert_eq!(result, Err(bad("unsupported_item")), "_name={value}");
        }
        assert!(preview_with_template(|template| {
            let _ = template.as_object_mut().unwrap().remove("_name");
        })
        .unwrap_err()
        .contains("unsupported_item"));
        for key in ["Grids", "Slots"] {
            for value in [json!(null), json!(""), json!({}), json!([{}])] {
                let result =
                    preview_with_template(|template| template["_props"][key] = value.clone());
                assert_eq!(result, Err(bad("unsupported_item")), "{key}={value}");
            }
        }
        for key in [
            "Foldable",
            "ExtraSizeForceAdd",
            "QuestItem",
            "UnlimitedCount",
        ] {
            for value in [json!(true), json!("false"), json!(0), json!(null)] {
                let result =
                    preview_with_template(|template| template["_props"][key] = value.clone());
                assert_eq!(result, Err(bad("unsupported_item")), "{key}={value}");
            }
        }
        for key in [
            "ExtraSizeLeft",
            "ExtraSizeRight",
            "ExtraSizeUp",
            "ExtraSizeDown",
        ] {
            for value in [json!(1), json!(-1), json!(0.0), json!("0"), json!(null)] {
                let result =
                    preview_with_template(|template| template["_props"][key] = value.clone());
                assert_eq!(result, Err(bad("unsupported_item")), "{key}={value}");
            }
        }
        for key in ["Width", "Height"] {
            for value in [
                json!(0),
                json!(-1),
                json!(1.0),
                json!(1.5),
                json!("1"),
                json!(null),
                json!(true),
            ] {
                let result =
                    preview_with_template(|template| template["_props"][key] = value.clone());
                assert_eq!(result, Err(bad("unsupported_item")), "{key}={value}");
            }
            let removed = preview_with_template(|template| {
                let _ = template["_props"].as_object_mut().unwrap().remove(key);
            });
            assert_eq!(removed, Err(bad("unsupported_item")), "{key} absent");
        }
        for value in [
            json!(1),
            json!(0),
            json!(-1),
            json!(80.0),
            json!("80"),
            json!(null),
            json!(true),
        ] {
            let result = preview_with_template(|template| {
                template["_props"]["StackMaxSize"] = value.clone()
            });
            assert_eq!(result, Err(bad("unsupported_item")), "StackMaxSize={value}");
        }
        let removed = preview_with_template(|template| {
            let _ = template["_props"]
                .as_object_mut()
                .unwrap()
                .remove("StackMaxSize");
        });
        assert_eq!(removed, Err(bad("unsupported_item")));
    }

    #[test]
    fn merge_instance_gate_requires_exact_keys_nonrotated_location_and_false_raid_flag() {
        let raw = raw_fixture();
        assert!(preview(&raw, "pmc", "ammo_target", "ammo_source").is_ok());
        let absent_both = edited(|value| {
            for index in [1usize, 2] {
                value["characters"]["pmc"]["Inventory"]["items"][index]["upd"]
                    .as_object_mut()
                    .unwrap()
                    .remove("SpawnedInSession");
            }
        });
        let absent_value = crate::native_write::decode_profile(&absent_both).unwrap();
        let absent_plan = prepare_merge(
            &absent_both,
            &absent_value,
            &db(),
            "pmc",
            "ammo_target",
            "ammo_source",
        )
        .unwrap();
        let absent_preview = &absent_plan.preview;
        assert_eq!(
            (
                absent_preview.target_after,
                absent_preview.source_after,
                absent_preview.moved
            ),
            (80, 20, 30)
        );
        let absent_after = crate::native_write::decode_profile(&absent_plan.patched).unwrap();
        for index in [1usize, 2] {
            assert_eq!(
                absent_after.pointer(&format!(
                    "/characters/pmc/Inventory/items/{index}/upd/SpawnedInSession"
                )),
                None
            );
        }

        for index in [1usize, 2] {
            let side = if index == 1 { "target" } else { "source" };
            for (key, code) in [
                ("_id", format!("{side}_not_found")),
                ("_tpl", "unsupported_item".to_string()),
                ("parentId", "not_top_level".to_string()),
                ("slotId", "not_top_level".to_string()),
                ("location", "unsupported_item".to_string()),
                ("upd", "unsupported_item".to_string()),
            ] {
                assert_stack_rejected(
                    index,
                    |item| {
                        item.as_object_mut().unwrap().remove(key);
                    },
                    &code,
                );
            }
            assert_stack_rejected(
                index,
                |item| {
                    item.as_object_mut()
                        .unwrap()
                        .insert("_unknown".to_string(), json!(true));
                },
                "unsupported_item",
            );
            for value in [json!(null), json!([]), json!("location")] {
                assert_stack_rejected(
                    index,
                    |item| item["location"] = value.clone(),
                    "unsupported_item",
                );
            }
            for key in ["x", "y", "r"] {
                assert_stack_rejected(
                    index,
                    |item| {
                        item["location"].as_object_mut().unwrap().remove(key);
                    },
                    "unsupported_item",
                );
            }
            assert_stack_rejected(
                index,
                |item| item["location"]["z"] = json!(0),
                "unsupported_item",
            );
            for key in ["x", "y"] {
                for value in [
                    json!(-1),
                    json!(0.0),
                    json!(1.5),
                    json!("0"),
                    json!(null),
                    json!(true),
                ] {
                    assert_stack_rejected(
                        index,
                        |item| item["location"][key] = value.clone(),
                        "unsupported_item",
                    );
                }
            }
            for value in [
                json!(1),
                json!(-1),
                json!(0.0),
                json!("0"),
                json!(null),
                json!(true),
            ] {
                assert_stack_rejected(
                    index,
                    |item| item["location"]["r"] = value.clone(),
                    "unsupported_item",
                );
            }
            for value in [
                json!(true),
                json!("false"),
                json!(0),
                json!(null),
                json!([]),
                json!({}),
            ] {
                assert_stack_rejected(
                    index,
                    |item| item["location"]["isSearched"] = value.clone(),
                    "unsupported_item",
                );
            }
            let searched_false =
                with_stack(index, |item| item["location"]["isSearched"] = json!(false));
            assert!(preview(&searched_false, "pmc", "ammo_target", "ammo_source").is_ok());

            for value in [json!(null), json!([]), json!("upd"), json!({})] {
                assert_stack_rejected(
                    index,
                    |item| item["upd"] = value.clone(),
                    "unsupported_item",
                );
            }
            assert_stack_rejected(
                index,
                |item| {
                    item["upd"]
                        .as_object_mut()
                        .unwrap()
                        .remove("StackObjectsCount");
                },
                "unsupported_item",
            );
            for value in [json!(50.0), json!("50"), json!(null), json!(true)] {
                assert_stack_rejected(
                    index,
                    |item| item["upd"]["StackObjectsCount"] = value.clone(),
                    "unsupported_item",
                );
            }
            assert_stack_rejected(
                index,
                |item| item["upd"]["FireMode"] = json!("burst"),
                "unsupported_item",
            );
            for value in [
                json!(true),
                json!("false"),
                json!(0),
                json!(1),
                json!(null),
                json!([]),
                json!({}),
            ] {
                assert_stack_rejected(
                    index,
                    |item| item["upd"]["SpawnedInSession"] = value.clone(),
                    "unsupported_item",
                );
            }
            let only_false_same =
                with_stack(index, |item| item["upd"]["SpawnedInSession"] = json!(false));
            assert!(preview(&only_false_same, "pmc", "ammo_target", "ammo_source").is_ok());
            let one_absent = with_stack(index, |item| {
                item["upd"]
                    .as_object_mut()
                    .unwrap()
                    .remove("SpawnedInSession");
            });
            assert_error(
                &one_absent,
                "pmc",
                "ammo_target",
                "ammo_source",
                "metadata_mismatch",
            );
        }
    }

    #[test]
    fn merge_global_inventory_gate_checks_unique_candidates_and_foreign_parents() {
        let raw = raw_fixture();
        assert!(preview(&raw, "pmc", "ammo_target", "ammo_source").is_ok());
        for (index, code) in [
            (1usize, "target_id_ambiguous"),
            (2usize, "source_id_ambiguous"),
        ] {
            let copied = edited(|value| {
                let clone = value["characters"]["pmc"]["Inventory"]["items"][index].clone();
                value["characters"]["scav"]["Inventory"]["items"]
                    .as_array_mut()
                    .unwrap()
                    .push(clone);
            });
            assert_error(&copied, "pmc", "ammo_target", "ammo_source", code);
        }
        let copied_stash = edited(|value| {
            value["characters"]["scav"]["Inventory"]["items"]
                .as_array_mut()
                .unwrap()
                .push(json!({"_id": "stash_pmc", "_tpl": "STASH_TPL"}));
        });
        assert_error(
            &copied_stash,
            "pmc",
            "ammo_target",
            "ammo_source",
            "stash_id_ambiguous",
        );
        let missing_stash = edited(|value| {
            value["characters"]["pmc"]["Inventory"]["items"][0]["_id"] = json!("orphan_stash");
        });
        assert_error(
            &missing_stash,
            "pmc",
            "ammo_target",
            "ammo_source",
            "stash_id_ambiguous",
        );
        for parent in ["ammo_target", "ammo_source"] {
            let foreign_child = edited(|value| {
                value["characters"]["scav"]["Inventory"]["items"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"_id": "scav_foreign_child", "parentId": parent}));
            });
            assert_error(
                &foreign_child,
                "pmc",
                "ammo_target",
                "ammo_source",
                "has_children",
            );
        }

        let unrelated_duplicates = edited(|value| {
            let pmc_full = value["characters"]["pmc"]["Inventory"]["items"][3].clone();
            value["characters"]["pmc"]["Inventory"]["items"]
                .as_array_mut()
                .unwrap()
                .push(pmc_full);
            let scav_item = value["characters"]["scav"]["Inventory"]["items"][1].clone();
            value["characters"]["scav"]["Inventory"]["items"]
                .as_array_mut()
                .unwrap()
                .push(scav_item);
        });
        let unrelated =
            preview(&unrelated_duplicates, "pmc", "ammo_target", "ammo_source").unwrap();
        assert_eq!(
            (
                unrelated.target_after,
                unrelated.source_after,
                unrelated.moved
            ),
            (80, 20, 30)
        );
        let null_stash = edited(|value| {
            value["characters"]["scav"]["Inventory"]["stash"] = Value::Null;
        });
        assert!(preview(&null_stash, "pmc", "ammo_target", "ammo_source").is_ok());

        let malformed = [
            edited(|value| value["characters"]["scav"]["Inventory"] = json!(null)),
            edited(|value| {
                value["characters"]["scav"]["Inventory"]
                    .as_object_mut()
                    .unwrap()
                    .remove("items");
            }),
            edited(|value| value["characters"]["scav"]["Inventory"]["items"] = json!({})),
            edited(|value| {
                value["characters"]["scav"]["Inventory"]["items"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!("not-an-object"));
            }),
            edited(|value| value["characters"]["scav"]["Inventory"]["stash"] = json!(1)),
            edited(|value| {
                value["characters"]["scav"]["Inventory"]
                    .as_object_mut()
                    .unwrap()
                    .remove("stash");
            }),
            edited(|value| value["characters"] = json!([])),
        ];
        for (index, candidate) in malformed.into_iter().enumerate() {
            let decoded = crate::native_write::decode_profile(&candidate).unwrap();
            assert_eq!(
                index_global_inventory(&decoded, "pmc").err(),
                Some(bad("inventory_shape_unknown")),
                "global index candidate {index}"
            );
            let result = preview(&candidate, "pmc", "ammo_target", "ammo_source");
            assert!(
                matches!(
                    &result,
                    Err(error)
                        if matches!(
                            error.as_str(),
                            "native_merge:inventory_shape_unknown" | "native_merge:gate_blocked"
                        )
                ),
                "merge candidate {index}: {result:?}"
            );
        }
    }

    #[test]
    fn merge_rejects_duplicate_decoded_keys_at_any_depth_but_not_unicode_escapes() {
        let raw = raw_fixture();
        let text = String::from_utf8(raw).unwrap();
        let duplicates = [
            (
                "top-level",
                text.replacen(
                    "\"ratio\": 1.25,",
                    "\"ratio\": 1.25, \"ratio\": 2.0,",
                    1,
                ),
            ),
            (
                "nested-object",
                text.replacen(
                    "\"keep\": true",
                    "\"keep\": true, \"keep\": false",
                    1,
                ),
            ),
            (
                "array-item-location",
                text.replacen(
                    "\"location\": { \"x\": 0, \"y\": 0, \"r\": 0 }",
                    "\"location\": { \"x\": 0, \"x\": 1, \"y\": 0, \"r\": 0 }",
                    1,
                ),
            ),
            (
                "decoded-escape-collision",
                text.replacen(
                    "\"StackObjectsCount\": 50, \"SpawnedInSession\": false",
                    "\"StackObjectsCount\": 50, \"Stack\\u004fbjectsCount\": 50, \"SpawnedInSession\": false",
                    1,
                ),
            ),
        ];
        for (name, duplicate) in duplicates {
            assert_ne!(duplicate, text, "{name}");
            assert!(serde_json::from_str::<Value>(&duplicate).is_ok(), "{name}");
            assert_eq!(
                preview(duplicate.as_bytes(), "pmc", "ammo_target", "ammo_source"),
                Err(bad("profile_json_invalid")),
                "{name}"
            );
        }

        assert!(text.contains("\"Stack\\u004fbjectsCount\": 50"));
        let escaped_key = text.replacen("\"ratio\": 1.25", "\"r\\u0061tio\": 1.25", 1);
        let escaped_id = escaped_key.replacen(
            "\"_id\": \"ammo_target\"",
            "\"_\\u0069d\": \"ammo_target\"",
            1,
        );
        assert_ne!(escaped_id, text);
        let escaped_value = crate::native_write::decode_profile(escaped_id.as_bytes()).unwrap();
        let plan = prepare_merge(
            escaped_id.as_bytes(),
            &escaped_value,
            &db(),
            "pmc",
            "ammo_target",
            "ammo_source",
        )
        .unwrap();
        assert_eq!(
            (
                plan.preview.target_after,
                plan.preview.source_after,
                plan.preview.moved
            ),
            (80, 20, 30)
        );
        assert!(String::from_utf8_lossy(&plan.patched).contains("\"Stack\\u004fbjectsCount\""));
    }

    fn scratch(tag: &str) -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("native-merge-test-scratch")
            .join(format!("{tag}-{}-{seq}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn copy_dir(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for entry in fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let destination = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_dir(&entry.path(), &destination);
            } else {
                fs::copy(entry.path(), destination).unwrap();
            }
        }
    }

    fn write_file(path: &Path, bytes: &[u8]) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, bytes).unwrap();
    }

    fn merge_journal_files(data_dir: &Path) -> Vec<PathBuf> {
        let Ok(entries) = fs::read_dir(data_dir) else {
            return Vec::new();
        };
        entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                path.is_file()
                    && path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| name.starts_with(JOURNAL_PREFIX))
            })
            .collect()
    }

    #[test]
    fn confirmed_merge_backs_up_writes_verifies_and_undoes_exactly() {
        let root = scratch("write-roundtrip");
        let raw = raw_fixture();
        let target = root.join("profiles/profile.json");
        let data = root.join("appdata");
        write_file(&target, &raw);
        let p = preview(&raw, "pmc", "ammo_target", "ammo_source").unwrap();
        assert!(!undo_available_for(&target, &data));
        assert!(merge_journal_files(&data).is_empty());

        let applied = apply_merge_at(
            &target,
            &db(),
            &data,
            "pmc",
            "ammo_target",
            "ammo_source",
            &p.before_sha256,
            &p.template_fingerprint,
            &p.plan_digest,
        )
        .unwrap();
        assert_eq!(applied.preview, p);
        let prepared = prepare_merge(
            &raw,
            &crate::native_write::decode_profile(&raw).unwrap(),
            &db(),
            "pmc",
            "ammo_target",
            "ammo_source",
        )
        .unwrap();
        let after = fs::read(&target).unwrap();
        assert_eq!(after, prepared.patched);
        assert_eq!(
            crate::native_write::sha256_hex(&after),
            applied.preview.after_sha256
        );
        assert_eq!(fs::read(&applied.backup_path).unwrap(), raw);
        assert!(Path::new(&applied.backup_path).starts_with(data.join("backups")));

        let jpath = journal_path(&data, &target);
        assert!(jpath.is_file());
        assert_ne!(
            journal_path(&data, &target),
            journal_path(&data, &root.join("profiles/other.json"))
        );
        assert_eq!(merge_journal_files(&data), vec![jpath.clone()]);
        assert!(!data
            .join("native-stack-journal-never-created.json")
            .exists());
        assert!(undo_available_for(&target, &data));
        let journal: Journal = serde_json::from_slice(&fs::read(&jpath).unwrap()).unwrap();
        assert_eq!(journal.version, 1);
        assert_eq!(journal.target, target.to_string_lossy());
        assert_eq!(journal.backup, applied.backup_path);
        assert_eq!(journal.sha_before, applied.preview.before_sha256);
        assert_eq!(journal.sha_after, applied.preview.after_sha256);
        assert_eq!(journal.role, "pmc");
        assert_eq!(journal.target_id, "ammo_target");
        assert_eq!(journal.source_id, "ammo_source");
        assert_eq!(journal.template_id, "AMMO_TPL");
        assert_eq!(
            (
                journal.max_count,
                journal.moved,
                journal.target_before,
                journal.target_after,
                journal.source_before,
                journal.source_after
            ),
            (80, 30, 50, 80, 50, 20)
        );

        let undone = undo_merge_at(&target, &data).unwrap();
        assert_eq!(
            undone,
            MergeUndoResult {
                operation_id: "legacy-test".to_string(),
                apply_operation_id: "legacy-test".to_string(),
                role: "pmc".to_string(),
                target_id: "ammo_target".to_string(),
                source_id: "ammo_source".to_string(),
                field: crate::native_stack::FIELD.to_string(),
                restored_target_count: 50,
                restored_source_count: 50,
                profile_sha256: p.before_sha256,
                already_undone: false,
                audit_pending: false,
            }
        );
        assert_eq!(fs::read(&target).unwrap(), raw);
        assert!(!jpath.exists());
        assert!(!undo_available_for(&target, &data));
        assert_eq!(fs::read(&applied.backup_path).unwrap(), raw);
        assert_eq!(
            undo_merge_at(&target, &data).unwrap_err(),
            "native_merge:nothing_to_undo"
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn confirmed_merge_rejects_stale_invalid_or_unplannable_input_before_backup() {
        let root = scratch("write-precheck");
        let raw = raw_fixture();
        let target = root.join("profile.json");
        let data = root.join("appdata");
        write_file(&target, &raw);
        let p = preview(&raw, "pmc", "ammo_target", "ammo_source").unwrap();
        let zeros = "0".repeat(64);
        for stale in ["", zeros.as_str(), p.after_sha256.as_str()] {
            assert_eq!(
                apply_merge_at(
                    &target,
                    &db(),
                    &data,
                    "pmc",
                    "ammo_target",
                    "ammo_source",
                    stale,
                    &p.template_fingerprint,
                    &p.plan_digest,
                )
                .unwrap_err(),
                "native_merge:profile_changed"
            );
        }
        assert_eq!(
            apply_merge_at(
                &target,
                &db(),
                &data,
                "pmc",
                "ammo_target",
                "ammo_small",
                &p.before_sha256,
                &p.template_fingerprint,
                &p.plan_digest,
            )
            .unwrap_err(),
            "native_merge:source_would_empty"
        );
        let malformed = b"{not json";
        write_file(&target, malformed);
        assert_eq!(
            apply_merge_at(
                &target,
                &db(),
                &data,
                "pmc",
                "ammo_target",
                "ammo_source",
                &crate::native_write::sha256_hex(malformed),
                &p.template_fingerprint,
                &p.plan_digest,
            )
            .unwrap_err(),
            "native_merge:profile_json_invalid"
        );
        assert_eq!(fs::read(&target).unwrap(), malformed);
        assert!(!data.exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn confirmed_merge_backup_or_write_failure_leaves_original_and_no_journal() {
        let root = scratch("write-fail-before-commit");
        let raw = raw_fixture();
        let target = root.join("profile.json");
        write_file(&target, &raw);
        let p = preview(&raw, "pmc", "ammo_target", "ammo_source").unwrap();

        let data_file = root.join("appdata-is-a-file");
        fs::write(&data_file, b"not a directory").unwrap();
        assert_eq!(
            apply_merge_at(
                &target,
                &db(),
                &data_file,
                "pmc",
                "ammo_target",
                "ammo_source",
                &p.before_sha256,
                &p.template_fingerprint,
                &p.plan_digest,
            )
            .unwrap_err(),
            "native_merge:backup_failed"
        );
        assert_eq!(fs::read(&target).unwrap(), raw);
        assert_eq!(fs::read(&data_file).unwrap(), b"not a directory");

        let data = root.join("appdata");
        let err = apply_merge_at_impl(
            &target,
            &db(),
            &data,
            "pmc",
            "ammo_target",
            "ammo_source",
            &p.before_sha256,
            &p.template_fingerprint,
            &p.plan_digest,
            |_, _| {
                Err(std::io::Error::new(
                    std::io::ErrorKind::Other,
                    "simulated atomic write failure",
                ))
            },
            |_, _| true,
            |path, bytes| crate::atomic::write_atomic(path, bytes),
        )
        .unwrap_err();
        assert_eq!(err, "native_merge:write_failed");
        assert_eq!(fs::read(&target).unwrap(), raw);
        assert!(merge_journal_files(&data).is_empty());
        assert!(!undo_available_for(&target, &data));

        // Err 可能发生在落盘之后：若盘面已是本次完整新字节，继续复验并建立撤回点。
        let post_error_data = root.join("appdata-postwrite-error");
        let applied = apply_merge_at_impl(
            &target,
            &db(),
            &post_error_data,
            "pmc",
            "ammo_target",
            "ammo_source",
            &p.before_sha256,
            &p.template_fingerprint,
            &p.plan_digest,
            |path, bytes| {
                crate::atomic::write_atomic(path, bytes)?;
                Err(std::io::Error::new(
                    std::io::ErrorKind::Other,
                    "simulated error after atomic replace",
                ))
            },
            verify_merge_disk,
            |path, bytes| crate::atomic::write_atomic(path, bytes),
        )
        .unwrap();
        let expected = prepare_merge(
            &raw,
            &crate::native_write::decode_profile(&raw).unwrap(),
            &db(),
            "pmc",
            "ammo_target",
            "ammo_source",
        )
        .unwrap();
        assert_eq!(applied.preview, p);
        assert_eq!(fs::read(&target).unwrap(), expected.patched);
        assert!(undo_available_for(&target, &post_error_data));

        // Err 后盘面既不是原文也不是本次 after：保留证据，返回未知，不做越权补偿。
        fs::write(&target, &raw).unwrap();
        let unknown_data = root.join("appdata-unknown-error");
        let err = apply_merge_at_impl(
            &target,
            &db(),
            &unknown_data,
            "pmc",
            "ammo_target",
            "ammo_source",
            &p.before_sha256,
            &p.template_fingerprint,
            &p.plan_digest,
            |path, _| {
                fs::write(path, b"external-save")?;
                Err(std::io::Error::new(
                    std::io::ErrorKind::Other,
                    "simulated uncertain result",
                ))
            },
            verify_merge_disk,
            |path, bytes| crate::atomic::write_atomic(path, bytes),
        )
        .unwrap_err();
        assert_eq!(err, "native_merge:write_result_unknown");
        assert_eq!(fs::read(&target).unwrap(), b"external-save");
        assert!(merge_journal_files(&unknown_data).is_empty());
        assert!(!undo_available_for(&target, &unknown_data));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn confirmed_merge_binds_preview_to_template_and_exact_plan_before_backup() {
        let root = scratch("write-plan-binding");
        let raw = raw_fixture();
        let target = root.join("profile.json");
        let data = root.join("appdata");
        write_file(&target, &raw);
        let p = preview(&raw, "pmc", "ammo_target", "ammo_source").unwrap();

        let cases = [
            (
                "ammo_source",
                "ammo_target",
                p.template_fingerprint.clone(),
                p.plan_digest.clone(),
                "plan_mismatch",
            ),
            (
                "ammo_target",
                "ammo_source",
                p.template_fingerprint.clone(),
                "f".repeat(64),
                "plan_mismatch",
            ),
            (
                "ammo_target",
                "ammo_source",
                "0".repeat(64),
                p.plan_digest.clone(),
                "template_changed",
            ),
        ];
        for (target_id, source_id, template_fp, digest, code) in cases {
            assert_eq!(
                apply_merge_at(
                    &target,
                    &db(),
                    &data,
                    "pmc",
                    target_id,
                    source_id,
                    &p.before_sha256,
                    &template_fp,
                    &digest,
                )
                .unwrap_err(),
                format!("native_merge:{code}")
            );
            assert_eq!(fs::read(&target).unwrap(), raw);
            assert!(!data.exists());
        }

        // 档案字节与旧预览完全未变，只改真实模板副本的上限：旧摘要与旧指纹都失去执行资格。
        let changed_db = root.join("db");
        copy_dir(&db(), &changed_db);
        let templates_path = changed_db.join("templates/items.json");
        let mut templates: Value =
            serde_json::from_slice(&fs::read(&templates_path).unwrap()).unwrap();
        templates["AMMO_TPL"]["_props"]["StackMaxSize"] = json!(90);
        fs::write(&templates_path, serde_json::to_vec(&templates).unwrap()).unwrap();
        let new_preview =
            preview_merge(&changed_db, &raw, "pmc", "ammo_target", "ammo_source").unwrap();
        assert_eq!((new_preview.max_count, new_preview.moved), (90, 40));
        assert_eq!(new_preview.before_sha256, p.before_sha256);
        assert_ne!(new_preview.template_fingerprint, p.template_fingerprint);
        assert_ne!(new_preview.plan_digest, p.plan_digest);
        assert_eq!(
            apply_merge_at(
                &target,
                &changed_db,
                &data,
                "pmc",
                "ammo_target",
                "ammo_source",
                &p.before_sha256,
                &p.template_fingerprint,
                &p.plan_digest,
            )
            .unwrap_err(),
            "native_merge:template_changed"
        );
        assert_eq!(fs::read(&target).unwrap(), raw);
        assert!(!data.exists());

        let applied = apply_merge_at(
            &target,
            &changed_db,
            &data,
            "pmc",
            "ammo_target",
            "ammo_source",
            &new_preview.before_sha256,
            &new_preview.template_fingerprint,
            &new_preview.plan_digest,
        )
        .unwrap();
        assert_eq!(applied.preview, new_preview);
        let expected = prepare_merge(
            &raw,
            &crate::native_write::decode_profile(&raw).unwrap(),
            &changed_db,
            "pmc",
            "ammo_target",
            "ammo_source",
        )
        .unwrap();
        assert_eq!(expected.preview, new_preview);
        assert_eq!(fs::read(&target).unwrap(), expected.patched);
        let _ = fs::remove_dir_all(root);
    }

    fn failing_restore(_path: &Path, _bytes: &[u8]) -> std::io::Result<()> {
        Err(std::io::Error::new(
            std::io::ErrorKind::Other,
            "simulated restore failure",
        ))
    }

    #[test]
    fn confirmed_merge_verify_or_journal_failure_rolls_back_only_owned_bytes() {
        let root = scratch("write-fail-after-commit");
        let raw = raw_fixture();
        let target = root.join("profile.json");
        write_file(&target, &raw);
        let db = db();
        let p = preview(&raw, "pmc", "ammo_target", "ammo_source").unwrap();
        let prepared = prepare_merge(
            &raw,
            &crate::native_write::decode_profile(&raw).unwrap(),
            &db,
            "pmc",
            "ammo_target",
            "ammo_source",
        )
        .unwrap();
        let data = root.join("appdata");
        let atomic_write = |path: &Path, bytes: &[u8]| crate::atomic::write_atomic(path, bytes);
        let atomic_restore = |path: &Path, bytes: &[u8]| crate::atomic::write_atomic(path, bytes);

        let err = apply_merge_at_impl(
            &target,
            &db,
            &data,
            "pmc",
            "ammo_target",
            "ammo_source",
            &p.before_sha256,
            &p.template_fingerprint,
            &p.plan_digest,
            atomic_write,
            |_, _| false,
            atomic_restore,
        )
        .unwrap_err();
        assert_eq!(err, "native_merge:verify_failed_rolled_back");
        assert_eq!(fs::read(&target).unwrap(), raw);
        assert!(merge_journal_files(&data).is_empty());
        assert!(!undo_available_for(&target, &data));

        let err = apply_merge_at_impl(
            &target,
            &db,
            &data,
            "pmc",
            "ammo_target",
            "ammo_source",
            &p.before_sha256,
            &p.template_fingerprint,
            &p.plan_digest,
            atomic_write,
            |path, _| {
                fs::write(path, b"external-save").unwrap();
                false
            },
            atomic_restore,
        )
        .unwrap_err();
        assert_eq!(err, "native_merge:verify_failed_rollback_skipped");
        assert_eq!(fs::read(&target).unwrap(), b"external-save");
        assert!(merge_journal_files(&data).is_empty());

        fs::write(&target, &raw).unwrap();
        let err = apply_merge_at_impl(
            &target,
            &db,
            &data,
            "pmc",
            "ammo_target",
            "ammo_source",
            &p.before_sha256,
            &p.template_fingerprint,
            &p.plan_digest,
            atomic_write,
            |_, _| false,
            failing_restore,
        )
        .unwrap_err();
        assert_eq!(err, "native_merge:verify_failed_rollback_failed");
        assert_eq!(fs::read(&target).unwrap(), prepared.patched);
        assert!(merge_journal_files(&data).is_empty());
        assert!(!undo_available_for(&target, &data));

        let jdata = root.join("appdata-journal-failure");
        fs::create_dir_all(journal_path(&jdata, &target)).unwrap();
        fs::write(&target, &raw).unwrap();
        let err = apply_merge_at_impl(
            &target,
            &db,
            &jdata,
            "pmc",
            "ammo_target",
            "ammo_source",
            &p.before_sha256,
            &p.template_fingerprint,
            &p.plan_digest,
            atomic_write,
            |_, _| true,
            atomic_restore,
        )
        .unwrap_err();
        assert_eq!(err, "native_merge:journal_failed_rolled_back");
        assert_eq!(fs::read(&target).unwrap(), raw);
        assert!(journal_path(&jdata, &target).is_dir());
        assert!(merge_journal_files(&jdata).is_empty());

        let err = apply_merge_at_impl(
            &target,
            &db,
            &jdata,
            "pmc",
            "ammo_target",
            "ammo_source",
            &p.before_sha256,
            &p.template_fingerprint,
            &p.plan_digest,
            atomic_write,
            |path, _| {
                fs::write(path, b"external-save").unwrap();
                true
            },
            atomic_restore,
        )
        .unwrap_err();
        assert_eq!(err, "native_merge:journal_failed_rollback_skipped");
        assert_eq!(fs::read(&target).unwrap(), b"external-save");
        assert!(merge_journal_files(&jdata).is_empty());

        fs::write(&target, &raw).unwrap();
        let err = apply_merge_at_impl(
            &target,
            &db,
            &jdata,
            "pmc",
            "ammo_target",
            "ammo_source",
            &p.before_sha256,
            &p.template_fingerprint,
            &p.plan_digest,
            atomic_write,
            |_, _| true,
            failing_restore,
        )
        .unwrap_err();
        assert_eq!(err, "native_merge:journal_failed_rollback_failed");
        assert_eq!(fs::read(&target).unwrap(), prepared.patched);
        assert!(merge_journal_files(&jdata).is_empty());
        assert!(!undo_available_for(&target, &jdata));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn undo_refuses_external_or_corrupt_state_and_recovers_after_faults_clear() {
        let root = scratch("undo-refusals");
        let raw = raw_fixture();
        let target = root.join("profile.json");
        let data = root.join("appdata");
        write_file(&target, &raw);
        let p = preview(&raw, "pmc", "ammo_target", "ammo_source").unwrap();
        let applied = apply_merge_at(
            &target,
            &db(),
            &data,
            "pmc",
            "ammo_target",
            "ammo_source",
            &p.before_sha256,
            &p.template_fingerprint,
            &p.plan_digest,
        )
        .unwrap();
        let after = fs::read(&target).unwrap();
        assert_eq!(
            crate::native_write::sha256_hex(&after),
            applied.preview.after_sha256
        );
        let backup_path = PathBuf::from(&applied.backup_path);
        let original_backup = fs::read(&backup_path).unwrap();
        let jpath = journal_path(&data, &target);
        let original_journal = fs::read(&jpath).unwrap();

        fs::write(&target, b"external-save").unwrap();
        assert_eq!(
            undo_merge_at(&target, &data).unwrap_err(),
            "native_merge:undo_conflict"
        );
        assert_eq!(fs::read(&target).unwrap(), b"external-save");
        assert!(jpath.is_file());
        assert!(!undo_available_for(&target, &data));
        fs::write(&target, &after).unwrap();
        assert!(undo_available_for(&target, &data));

        let mut tampered: Journal = serde_json::from_slice(&original_journal).unwrap();
        tampered.version = 2;
        fs::write(&jpath, serde_json::to_vec(&tampered).unwrap()).unwrap();
        assert_eq!(
            undo_merge_at(&target, &data).unwrap_err(),
            "native_merge:journal_invalid"
        );
        let mut tampered: Journal = serde_json::from_slice(&original_journal).unwrap();
        tampered.target = root
            .join("other-profile.json")
            .to_string_lossy()
            .into_owned();
        fs::write(&jpath, serde_json::to_vec(&tampered).unwrap()).unwrap();
        assert_eq!(
            undo_merge_at(&target, &data).unwrap_err(),
            "native_merge:journal_invalid"
        );
        fs::write(&jpath, b"{broken journal").unwrap();
        assert_eq!(
            undo_merge_at(&target, &data).unwrap_err(),
            "native_merge:journal_invalid"
        );
        assert_eq!(fs::read(&target).unwrap(), after);
        fs::write(&jpath, &original_journal).unwrap();
        assert!(undo_available_for(&target, &data));

        write_file(&backup_path, b"corrupt backup");
        assert_eq!(
            undo_merge_at(&target, &data).unwrap_err(),
            "native_merge:backup_corrupt"
        );
        assert_eq!(fs::read(&target).unwrap(), after);
        assert!(jpath.is_file());
        fs::remove_file(&backup_path).unwrap();
        assert_eq!(
            undo_merge_at(&target, &data).unwrap_err(),
            "native_merge:backup_unavailable"
        );
        assert_eq!(fs::read(&target).unwrap(), after);
        assert!(jpath.is_file());
        write_file(&backup_path, &original_backup);

        assert_eq!(
            undo_merge_at_impl(&target, &data, failing_restore).unwrap_err(),
            "native_merge:restore_failed"
        );
        assert_eq!(fs::read(&target).unwrap(), after);
        assert!(jpath.is_file());
        assert!(undo_available_for(&target, &data));

        let undone = undo_merge_at(&target, &data).unwrap();
        assert_eq!(undone.restored_target_count, 50);
        assert_eq!(undone.restored_source_count, 50);
        assert_eq!(undone.profile_sha256, p.before_sha256);
        assert_eq!(fs::read(&target).unwrap(), raw);
        assert!(!jpath.exists());
        assert_eq!(fs::read(&backup_path).unwrap(), original_backup);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn ui_state_fixture_is_real_rust_serde_roundtrip() {
        let fixture: Value =
            serde_json::from_slice(&fs::read(fixture("ui-state.json")).unwrap()).unwrap();
        assert_eq!(fixture["fixture"], "profile-pmc-overflow.json");
        assert_eq!(fixture["profileId"], "merge-fixture");
        let raw = raw_fixture();
        let p = preview(&raw, "pmc", "ammo_target", "ammo_source").unwrap();
        assert_eq!(fixture["preview"], serde_json::to_value(&p).unwrap());
        assert_eq!(
            fixture["draft"],
            json!({"role": "pmc", "targetId": "ammo_target", "sourceId": "ammo_source"})
        );

        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!(
                "native-merge-ui-fixture-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
        fs::create_dir_all(&root).unwrap();
        let target = root.join("profile.json");
        fs::write(&target, &raw).unwrap();
        let status = |sha: &str| {
            json!({
                "profileSha256": sha,
                "field": crate::native_stack::FIELD,
                "undoAvailable": undo_available_for(&target, &root),
            })
        };
        assert_eq!(fixture["statusBefore"], status(&p.before_sha256));

        let applied = apply_merge_at(
            &target,
            &db(),
            &root,
            "pmc",
            "ammo_target",
            "ammo_source",
            &p.before_sha256,
            &p.template_fingerprint,
            &p.plan_digest,
        )
        .unwrap();
        assert_eq!(fixture["statusAfterApply"], status(&p.after_sha256));
        let mut applied_value = serde_json::to_value(&applied).unwrap();
        assert!(Path::new(applied_value["backupPath"].as_str().unwrap()).is_file());
        applied_value["backupPath"] = json!("<DATA_DIR>/backups/<redacted-by-host>/latest.json");
        assert_eq!(fixture["apply"], applied_value);

        let undone = undo_merge_at(&target, &root).unwrap();
        assert_eq!(fixture["undo"], serde_json::to_value(&undone).unwrap());
        assert_eq!(fixture["statusAfterUndo"], status(&undone.profile_sha256));
        assert_eq!(fs::read(&target).unwrap(), raw);
        let _ = fs::remove_dir_all(root);
    }
}

#[cfg(test)]
#[path = "native_merge_txn_tests.rs"]
mod txn_tests;
