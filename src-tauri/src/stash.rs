//! 仓库页（09-stash）数据服务 —— 读全量 / 写回（仅 PMC；Scav 装备与口袋归 11 屏）。
//! 结构对照参考编辑器（CharacterInventory.cs / StashTabViewModel.cs / TarkovItem.cs）：
//! - 仓库表：Inventory.items 中 parentId == Inventory.stash 的直接子项，行含本地化名、
//!   数量（upd.StackObjectsCount，缺省 1）、modded 标记（tpl 不在服务器物品库，
//!   参考 IsInItemsDB）、is_weapon（_props.RecoilForceUp ≠ 0，参考 TarkovItem.IsWeapon）、
//!   is_container（_props.Grids 非空，参考 InventoryItem.IsContainer）；
//! - 货币：三货币 tpl 聚合 StackObjectsCount（参考 DefaultValues 的 Moneys*Tpl）；
//! - 附加行数：characters.pmc.StashRowsBonusCount（仓库尺寸行数加成）；
//! - 装备槽：parentId == Inventory.equipment 按 slotId 定位（固定 12 槽 + 口袋特殊槽，
//!   口袋内物品 parentId == Pockets 物品 id）；
//! - 添加物品：服务器 templates/handbook.json（分类树 + 物品归属）过滤出在物品库的
//!   条目，名称取 locale `{tpl} Name`、描述取 `{tpl} Description`（缺失空串）；
//! - 写回（先备份，op 列表逐条执行）：加钱（叠加现有货币堆，无则新建——表格口径
//!   简化，偏离参考的新建捆语义，注释留档）/ 附加行数 / 删除（含子孙物品递归清除，
//!   参考 FinalRemoveItems）/ 添加物品（简化放置引擎：仓库网格 CellsV 行 × CellsH 列
//!   + 附加行数，按现有物品 location 占位找空位，先横放后竖放 r=1，无空位则报错）。
//! - 弹匣 / 弹药包装弹：装好的子弹是挂在容器下的独立子项（slotId = "cartridges"，
//!   upd.StackObjectsCount = 发数），弹种取模板 `_props.Cartridges[0]._props.filters[0].Filter[0]`
//!   （SPT 口径的第一种可用弹），容量取 `_max_count`。不写这条子件，进游戏就是 0/30、
//!   0/120（2026-11-30 B 站反馈「加了子弹包里面没有子弹」）。

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha1::{Digest, Sha1};
use tauri::AppHandle;

use crate::backup::backup_before_write;
use crate::character::database_dir;
use crate::profile::{is_safe_id, profiles_dir, SaveResult};

/// 三货币模板 id（参考 DefaultValues.Moneys*Tpl）
const RUBLE_TPL: &str = "5449016a4bdc2d6f028b456f";
const DOLLAR_TPL: &str = "5696686a4bdc2da3298b456a";
const EURO_TPL: &str = "569668774bdc2da2298b4568";

/// 装备槽固定序（稿图 09 装备子页槽序；slotId 为存档字段名；11-scav 复用）。
/// 槽名对照 4.1.1 参考：Earpiece（DefaultValues.EarpieceSlotId，旧名 Earmuffs 系笔误）、
/// SecuredContainer（EquipmentAdapter 有此槽，漏了会导致安全容器不可见 / scav 清空装备漏删其内物品）
pub(crate) const EQUIP_SLOTS: &[&str] = &[
    "Headwear",
    "Earpiece",
    "FaceCover",
    "ArmBand",
    "ArmorVest",
    "Eyewear",
    "TacticalVest",
    "Backpack",
    "FirstPrimaryWeapon",
    "SecondPrimaryWeapon",
    "Holster",
    "Scabbard",
    "SecuredContainer",
];

// ———————— 类型 ————————

/// 按模板 id 汇总整份库存里的货币总额。
/// 参考 4.1.1 `CharacterInventory.GetMoneyCountString`：
/// `Items.Where(x => x.Tpl == moneys).Sum(x => x.Upd.StackObjectsCount ?? 0)` —— 不限父级，
/// 因此钱装在钱箱 / SICC 包 / 口袋里都能算到（旧实现只认 stash 直接子项，装了钱箱就显示 0）。
pub(crate) fn sum_money(items: &[Value], tpl: &str) -> i64 {
    items
        .iter()
        .filter(|it| it.get("_tpl").and_then(|v| v.as_str()) == Some(tpl))
        .filter_map(|it| {
            it.pointer("/upd/StackObjectsCount")
                .and_then(|v| v.as_f64())
        })
        .sum::<f64>() as i64
}

/// 仓库附加行数：真值在角色 `Bonuses[]`（type="StashRows"）的 value。
/// 参考 4.1.1 CharacterBonus.cs / Character.cs——`StashRowsBonusCount` 只是计算属性，
/// 存档 JSON 里没有这个键（此前读幻键恒 0，已修）
/// 写仓库附加行数（`characters.pmc.Bonuses[]` 里 `type="StashRows"` 的 value）。
/// 口径与 4.1.1 `Character.cs` setter 一致：0 删项、奇数进位偶数、没有就建项。
/// 整理「收掉多余行」也走这里，避免两处各写一套把值写歪。
pub(crate) fn set_stash_rows_bonus(raw: &mut Value, count: i64) -> Result<(), String> {
    let count = {
        let c = count.max(0);
        if c % 2 > 0 {
            c + 1
        } else {
            c
        }
    };
    let Some(pmc) = raw.pointer_mut("/characters/pmc") else {
        return Err("characters/pmc 缺失".into());
    };
    if !pmc.get("Bonuses").map(Value::is_array).unwrap_or(false) {
        if count == 0 {
            return Ok(());
        }
        pmc["Bonuses"] = json!([]);
    }
    let Some(bonuses) = pmc.get_mut("Bonuses").and_then(Value::as_array_mut) else {
        return Err("Bonuses 非数组".into());
    };
    // 旧版只改第一条同类型项，模组或旧数据留下重复项时会越调越多。
    // 收敛为唯一一条：0 清理全部旧项；正数保留第一条并改写，其余同类型项删除。
    let mut kept = false;
    bonuses.retain_mut(|b| {
        if b.get("type").and_then(Value::as_str) != Some("StashRows") {
            return true;
        }
        if count == 0 || kept {
            return false;
        }
        kept = true;
        b["value"] = json!(count);
        true
    });
    if count > 0 && !kept {
        bonuses.push(json!({
            "id": "fac7b58e9883cd4945a8d5b0",
            "value": count,
            "type": "StashRows",
            "passive": true,
            "visible": true,
            "production": false
        }));
    }
    Ok(())
}

pub(crate) fn stash_rows_bonus(pmc: &Value) -> i64 {
    pmc.get("Bonuses")
        .and_then(|v| v.as_array())
        .and_then(|arr| {
            arr.iter()
                .find(|b| b.get("type").and_then(|v| v.as_str()) == Some("StashRows"))
        })
        .and_then(|b| b.get("value"))
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0) as i64
}

/// 物品行（name 已本地化；count = StackObjectsCount 缺省 1）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StashItemRow {
    pub id: String,
    pub name: String,
    pub tpl: String,
    pub count: i64,
    /// tpl 不在服务器物品库（参考 IsInItemsDB = false，红色三角）
    pub modded: bool,
    pub is_weapon: bool,
    pub is_container: bool,
    /// 模板占格（items.json `_props.Width/Height`，缺失按 1×1）
    pub w: i64,
    pub h: i64,
    /// 格位坐标；容器内子件没有 location，统一 -1（前端据此不画格子）
    pub x: i64,
    pub y: i64,
    /// location.r == "Vertical"（旋转 90°）
    pub rot: bool,
    /// 口袋物品专用的格名（pocket1..pocket4）；其他行不序列化
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slot_id: Option<String>,
    /// 可由存档实例表示的余量（耐久、医疗、正资源载体）；上限是否可改由组件语义决定。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<ItemLimitRow>,
}

/// 一件物品的“余量 / 上限”视图。`durability` 的实例上限可改；
/// `medical` / `resource` 只改实例当前值，上限始终取模板原值。
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ItemLimitRow {
    pub kind: String,
    pub current: f64,
    pub maximum: f64,
    pub editable_maximum: bool,
}

/// 生成新物品与修改已有物品共用的一份输入；缺省字段由物品族规则补全。
#[derive(Debug, Clone, Copy, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ItemLimitsInput {
    #[serde(default)]
    pub current: Option<f64>,
    #[serde(default)]
    pub maximum: Option<f64>,
}

/// 装备槽行（item 为 None 即空槽）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EquipSlotRow {
    /// 存档 slotId 字段名（前端走 i18n 槽名映射）
    pub slot: String,
    pub item: Option<StashItemRow>,
}

/// 分类行（handbook Categories；name 已本地化）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddCategoryRow {
    pub id: String,
    pub name: String,
    pub parent_id: Option<String>,
}

/// 可添加物品行（desc 供「含描述」搜索；缺失空串；shortName 供按 M4A1 这类短名搜索）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddItemRow {
    pub tpl: String,
    pub name: String,
    pub short_name: String,
    pub desc: String,
    pub category_id: String,
    /// 模板占格（1×1 才放得进口袋）
    pub w: i64,
    pub h: i64,
    /// 该模板生成时可设置的余量规则；None 表示不适用。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<ItemLimitRow>,
}

/// 仓库页全量数据（仅 PMC）
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StashData {
    /// 仓库根物品 id（顶层物品的 parentId）；跨父级转移显式携带。
    pub stash_id: String,
    /// PMC 口袋容器物品 id（无口袋时为空串）；普通格与特殊槽均挂在它下面。
    pub pockets_id: String,
    pub rubles: i64,
    pub dollars: i64,
    pub euros: i64,
    pub bonus_rows: i64,
    /// 仓库网格：列数（cellsH）/ 行数（cellsV），取不到时为 0
    pub grid_cols: i64,
    pub grid_rows: i64,
    pub has_modded: bool,
    pub items: Vec<StashItemRow>,
    pub equipment: Vec<EquipSlotRow>,
    pub pockets: Vec<StashItemRow>,
    /// SPT 5 特殊槽（SpecialSlot*）：装备槽语义，不属于口袋网格。
    pub special_slots: Vec<EquipSlotRow>,
    pub categories: Vec<AddCategoryRow>,
    pub addable: Vec<AddItemRow>,
}

/// 写回操作（op 列表逐条执行，一次备份）
#[derive(Debug, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum StashOp {
    AddMoney {
        tpl: String,
        amount: i64,
    },
    SetBonusRows {
        count: i64,
    },
    RemoveItems {
        ids: Vec<String>,
    },
    AddItem {
        tpl: String,
        /// 要加的数量；旧前端只传 tpl 时按 1 处理
        #[serde(default)]
        count: Option<i64>,
        /// 弹匣 / 弹药包是否按模板默认弹种装满；省略按 true（玩家加弹匣就是为了用）。
        /// 想加空壳（摆展示、挂交易）时前端传 false。
        #[serde(default)]
        fill_ammo: Option<bool>,
        /// 新实例的余量 / 上限；旧调用方省略时按模板满值生成。
        #[serde(default)]
        limits: Option<ItemLimitsInput>,
    },
    /// 修改已有物品实例的余量；仅 Repairable 的实例上限可一起改。
    SetItemLimits {
        id: String,
        #[serde(default)]
        current: Option<f64>,
        #[serde(default)]
        maximum: Option<f64>,
    },
    /// 把全局武器预设整树复制进仓库（根走放置引擎定位，零件挂根下原 slotId，
    /// 全部物品 id 重映射避免与档案冲突；图鉴「加入仓库」）
    AddBuild {
        preset_id: String,
    },
    /// 仓库顶层物品拖动到指定格位。只改 location.x / y / r，
    /// 其他字段一字不动；容器内（钱箱、背包里）的物品不允许直接移动。
    MoveItem {
        id: String,
        x: i64,
        y: i64,
        #[serde(default)]
        rot: bool,
    },
    /// 往口袋（Pockets 容器）放一件物品：占用第一个空口袋格。
    /// 口袋格是 1×1，只有 1×1 的物品放得进去；四个口袋都满时报错，不静默丢弃。
    AddToPocket {
        tpl: String,
    },
    /// 口袋内换位：把 `id` 挪到 `slot`（pocket1..pocket4）；目标格有物品时两者互换。
    MoveInPocket {
        id: String,
        slot: String,
    },
    /// 口袋取出到仓库：根走仓库放置引擎，取出后留在仓库顶层。
    PocketTakeOut {
        id: String,
    },
    /// 特殊槽换位（仅 SPT 5 口袋模板声明的 `SpecialSlot*`）：
    /// 只改 `slotId`，目标槽有物品时按两边各自的模板过滤器校验后互换。
    MoveInSpecialSlot {
        id: String,
        slot: String,
    },
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StashSaveData {
    pub ops: Vec<StashOp>,
}

/// 跨父级转移的目标：网格落点（x/y/rot，容器还须 slotId）或单个槽位（只须 slotId）。
/// 缺字段由 [`transfer_stash_item`] 明确拒绝，不把缺省值猜成坐标零。
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StashTransferDestination {
    #[serde(default)]
    pub slot_id: Option<String>,
    #[serde(default)]
    pub x: Option<i64>,
    #[serde(default)]
    pub y: Option<i64>,
    #[serde(default)]
    pub rot: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StashTransferRequest {
    pub item_id: String,
    pub from_parent_id: String,
    pub to_parent_id: String,
    pub destination: StashTransferDestination,
}

// ———————— 读侧 helpers ————————

/// 物品库：tpl → 条目引用索引（_props 关键字段 + _parent）
#[derive(Default)]
pub(crate) struct ItemsDb {
    /// tpl → (props, parent)
    pub(crate) entries: HashMap<String, ItemProps>,
    names: Option<Value>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ItemProps {
    /// 模板父级（`_parent`）。特殊槽过滤器常写父级 Node（如 Recorder Node），
    /// 资格判断必须沿这条链向上找，不能只比较物品自身 tpl。
    parent: Option<String>,
    width: i64,
    height: i64,
    pub(crate) stack_max: i64,
    grids: usize,
    recoil_force_up: f64,
    /// `_props.ShortName`（如 M4A1），供搜索按短名命中
    short_name: String,
    /// `_props.Cartridges[0]` → (默认弹种 tpl, 容量)。只有弹匣 / 弹药包这类
    /// 「能装子弹的容器」有值；添加它们时必须补 `slotId: "cartridges"` 子件，
    /// 否则进游戏显示 0/30、0/120（2026-11-30 B 站反馈：加了子弹包里面没有子弹）
    cartridge: Option<(String, i64)>,
    /// `_props.Slots[]` → [(槽 `_name`, 板材 tpl)]，只收 `filters[0].Plate` 非空的槽。
    /// 防弹衣 / 头盔 / 带板胸挂在存档里，插板与内衬是挂在根件下的独立子件（`slotId` = 槽名，
    /// **照抄 `_name`——`Soft_armor_front` 大写、`soft_armor_right` 小写，不一**）。
    /// 不补这些子件，进游戏所有槽位全空，而 `locked` 的芳纶内衬玩家补不回去，装备该部位永久零防护
    /// （2026-12-03 反馈）。
    plate_slots: Vec<(String, String)>,
    /// `_props.MaxDurability`：写子件 `upd.Repairable` 用；0 表示这件不带耐久
    /// （全部 134 个带板模板的根件都是 0，耐久挂在插板 / 衬里自己身上）
    max_durability: f64,
    /// SPT 5 `GenerateUpdForItem` 的两个余量模板上限，只有正值才有余量语义。
    max_hp_resource: f64,
    /// `_props.Resource` 与 `MaxResource` 同时为正，才是可用的滤芯 / 燃料类资源。
    resource: f64,
    max_resource: f64,
    /// `_props.IsUnremovable` / `IsUndiscardable`：任务/剧情绑定件。
    /// 仍允许用户明确删除单个物品，但不会在槽位之间搬动它。
    unremovable: bool,
    undiscardable: bool,
    /// `_props.IsSpecialSlotOnly`：只能留在特殊槽的物品，不能被转移进普通格。
    special_only: bool,
    /// `_props.Slots[]` 中名字以 `SpecialSlot` 开头的槽与各自过滤器。
    /// 只来自模板数据，不从前端/存档的任意 slotId 推断规则。
    special_slots: Vec<SpecialSlotRule>,
}

/// 特殊槽的一条过滤器规则：Filter 白名单 + ExcludedFilter 黑名单（均可写父级 tpl）。
#[derive(Debug, Clone, Default)]
pub(crate) struct SlotFilterRule {
    include: Vec<String>,
    exclude: Vec<String>,
}

/// SPT 5 口袋模板声明的特殊槽（位于 Pockets 物品的根下，与 pocketN 网格格并存）。
#[derive(Debug, Clone, Default)]
pub(crate) struct SpecialSlotRule {
    name: String,
    filters: Vec<SlotFilterRule>,
}

impl ItemProps {
    /// 模板基础格径（宽 × 高，未旋转）；整理引擎按它算占位
    pub(crate) fn size(&self) -> (i64, i64) {
        (self.width.max(1), self.height.max(1))
    }

    fn limit_rule(&self) -> Option<(LimitKind, f64)> {
        if self.max_durability.is_finite() && self.max_durability > 0.0 {
            Some((LimitKind::Durability, self.max_durability))
        } else if self.max_hp_resource.is_finite() && self.max_hp_resource > 0.0 {
            Some((LimitKind::Medical, self.max_hp_resource))
        } else if self.resource.is_finite()
            && self.resource > 0.0
            && self.max_resource.is_finite()
            && self.max_resource > 0.0
        {
            Some((LimitKind::Resource, self.max_resource))
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LimitKind {
    Durability,
    Medical,
    Resource,
}

impl LimitKind {
    fn code(self) -> &'static str {
        match self {
            Self::Durability => "durability",
            Self::Medical => "medical",
            Self::Resource => "resource",
        }
    }
}

fn limit_number(v: &Value) -> Option<f64> {
    v.as_f64().filter(|n| n.is_finite())
}

fn checked_limit(n: f64) -> Result<f64, String> {
    if n.is_finite() {
        Ok(n)
    } else {
        Err("物品余量必须是有限数字".into())
    }
}

/// 整数值保留整数形态，真正的小数（包括游戏原生的小数医疗余量）原样保留。
fn limit_json(n: f64) -> Value {
    if n.fract() == 0.0 && n >= i64::MIN as f64 && n <= i64::MAX as f64 {
        json!(n as i64)
    } else {
        json!(n)
    }
}

/// 读侧与写入资格共用一份模板规则：先看模板能力，再看实例组件。
fn item_limit_row(props: &ItemProps, it: Option<&Value>) -> Option<ItemLimitRow> {
    let (kind, baseline) = props.limit_rule()?;
    // 新生成物品尚无实例：同一模板规则给出满值草稿；已有实例则读它自己的组件。
    let (current, maximum, editable_maximum) = match (it, kind) {
        (Some(it), LimitKind::Durability) => {
            let rep = it.pointer("/upd/Repairable")?;
            (
                limit_number(rep.get("Durability")?)?,
                limit_number(rep.get("MaxDurability")?)?,
                true,
            )
        }
        (Some(it), LimitKind::Medical) => (
            limit_number(it.pointer("/upd/MedKit/HpResource")?)?,
            baseline,
            false,
        ),
        (Some(it), LimitKind::Resource) => (
            limit_number(it.pointer("/upd/Resource/Value")?)?,
            baseline,
            false,
        ),
        (None, kind) => (baseline, baseline, kind == LimitKind::Durability),
    };
    Some(ItemLimitRow {
        kind: kind.code().into(),
        current,
        maximum,
        editable_maximum,
    })
}

/// 校验一份输入并生成新实例的组件。默认值就是满耐久 / 满余量；
/// 模板上限是只读基线，实例耐久上限只能在 (0, 模板上限] 内调整。
fn generated_limit_component(
    props: &ItemProps,
    input: Option<ItemLimitsInput>,
) -> Result<Option<(&'static str, Value)>, String> {
    let Some((kind, baseline)) = props.limit_rule() else {
        if input.is_some_and(|i| i.current.is_some() || i.maximum.is_some()) {
            return Err("该物品没有可设置的余量或上限".into());
        }
        return Ok(None);
    };
    let req = input.unwrap_or_default();
    if let Some(given) = req.maximum {
        let given = checked_limit(given)?;
        if kind != LimitKind::Durability && (given - baseline).abs() > 1e-9 {
            return Err("该物品的上限由模板固定，不能改高或改低".into());
        }
    }
    let maximum = match kind {
        LimitKind::Durability => match req.maximum {
            Some(given) => checked_limit(given)?,
            None => baseline,
        },
        LimitKind::Medical | LimitKind::Resource => baseline,
    };
    if kind == LimitKind::Durability && !(maximum > 0.0 && maximum <= baseline) {
        return Err(format!("耐久上限需大于 0 且不超过模板上限 {}", limit_text(baseline)));
    }
    let current = match req.current {
        Some(given) => checked_limit(given)?,
        None => maximum,
    };
    let valid = match kind {
        LimitKind::Durability => current >= 0.0 && current <= maximum,
        LimitKind::Medical => current > 0.0 && current <= baseline,
        LimitKind::Resource => current >= 0.0 && current <= baseline,
    };
    if !valid {
        let range = match kind {
            LimitKind::Durability => format!("0..={}", limit_text(maximum)),
            LimitKind::Medical => format!("大于 0 且不超过 {}", limit_text(baseline)),
            LimitKind::Resource => format!("0..={}", limit_text(baseline)),
        };
        return Err(format!("当前余量超出可用范围（{}）", range));
    }
    Ok(Some(match kind {
        LimitKind::Durability => (
            "Repairable",
            json!({ "Durability": limit_json(current), "MaxDurability": limit_json(maximum) }),
        ),
        LimitKind::Medical => (
            "MedKit",
            json!({ "HpResource": limit_json(current) }),
        ),
        LimitKind::Resource => (
            "Resource",
            json!({ "Value": limit_json(current) }),
        ),
    }))
}

fn limit_text(n: f64) -> String {
    if n.fract() == 0.0 {
        format!("{}", n as i64)
    } else {
        format!("{}", n)
    }
}

/// 已有实例编辑（PMC 入口）：只用同一份模板资格与范围规则，缺组件不偷偷造组件。
fn set_item_limits(
    raw: &mut Value,
    id: &str,
    input: &ItemLimitsInput,
    db: &ItemsDb,
) -> Result<(), String> {
    set_item_limits_at(raw, "/characters/pmc/Inventory/items", id, input, db)
}

/// 已有实例编辑：由调用方明确指定角色库存路径（PMC 或 Scav），不跨角色猜物品。
pub(crate) fn set_item_limits_at(
    raw: &mut Value,
    items_ptr: &str,
    id: &str,
    input: &ItemLimitsInput,
    db: &ItemsDb,
) -> Result<(), String> {
    if input.current.is_none() && input.maximum.is_none() {
        return Err("没有提供要修改的余量或上限".into());
    }
    let items = raw
        .pointer_mut(items_ptr)
        .and_then(Value::as_array_mut)
        .ok_or("Inventory.items 缺失")?;
    let mut found = None;
    for (i, it) in items.iter().enumerate() {
        if it.get("_id").and_then(Value::as_str) == Some(id) {
            if found.is_some() {
                return Err("该物品编号在存档中重复，已停止修改以免改错".into());
            }
            found = Some(i);
        }
    }
    let index = found.ok_or("要修改的物品不在当前角色库存中")?;
    let tpl = items[index]
        .get("_tpl")
        .and_then(Value::as_str)
        .ok_or("物品缺少模板编号")?
        .to_string();
    let props = db.entries.get(&tpl).ok_or("该物品不在当前服务器物品库中")?;
    let (kind, baseline) = props.limit_rule().ok_or("该物品没有可编辑的余量或上限")?;
    let it = items.get_mut(index).ok_or("物品不存在")?;
    match kind {
        LimitKind::Durability => {
            let rep = it
                .pointer_mut("/upd/Repairable")
                .and_then(Value::as_object_mut)
                .ok_or("该物品没有可编辑的耐久组件")?;
            let old_current = rep
                .get("Durability")
                .and_then(limit_number)
                .ok_or("耐久当前值缺失或不是数字")?;
            let old_maximum = rep
                .get("MaxDurability")
                .and_then(limit_number)
                .ok_or("耐久上限缺失或不是数字")?;
            let maximum = match input.maximum {
                Some(v) => checked_limit(v)?,
                None => old_maximum,
            };
            let current = match input.current {
                Some(v) => checked_limit(v)?,
                None => old_current,
            };
            if !(maximum > 0.0 && maximum <= baseline) {
                return Err(format!(
                    "耐久上限需大于 0 且不超过模板上限 {}",
                    limit_text(baseline)
                ));
            }
            if current < 0.0 || current > maximum {
                return Err(format!(
                    "当前耐久需在 0 到上限 {} 之间",
                    limit_text(maximum)
                ));
            }
            rep.insert("Durability".into(), limit_json(current));
            rep.insert("MaxDurability".into(), limit_json(maximum));
            Ok(())
        }
        LimitKind::Medical => {
            if let Some(given) = input.maximum {
                let given = checked_limit(given)?;
                if (given - baseline).abs() > 1e-9 {
                    return Err("医疗用品的上限由模板固定，不能在单件上修改".into());
                }
            }
            let Some(current) = input.current else {
                return Ok(());
            };
            let current = checked_limit(current)?;
            if !(current > 0.0 && current <= baseline) {
                return Err(format!(
                    "医疗余量需大于 0 且不超过模板上限 {}",
                    limit_text(baseline)
                ));
            }
            let med = it
                .pointer_mut("/upd/MedKit")
                .and_then(Value::as_object_mut)
                .ok_or("该医疗用品没有可编辑的余量组件")?;
            if med.get("HpResource").and_then(limit_number).is_none() {
                return Err("医疗余量缺失或不是数字".into());
            }
            med.insert("HpResource".into(), limit_json(current));
            Ok(())
        }
        LimitKind::Resource => {
            if let Some(given) = input.maximum {
                let given = checked_limit(given)?;
                if (given - baseline).abs() > 1e-9 {
                    return Err("该资源物品的上限由模板固定，不能在单件上修改".into());
                }
            }
            let Some(current) = input.current else {
                return Ok(());
            };
            let current = checked_limit(current)?;
            if !(0.0..=baseline).contains(&current) {
                return Err(format!(
                    "资源余量需在 0 到模板上限 {} 之间",
                    limit_text(baseline)
                ));
            }
            let res = it
                .pointer_mut("/upd/Resource")
                .and_then(Value::as_object_mut)
                .ok_or("该资源物品没有可编辑的余量组件")?;
            if res.get("Value").and_then(limit_number).is_none() {
                return Err("资源余量缺失或不是数字".into());
            }
            res.insert("Value".into(), limit_json(current));
            Ok(())
        }
    }
}

impl ItemsDb {
    pub(crate) fn load(app: &AppHandle, names: Option<&Value>) -> ItemsDb {
        match database_dir(app) {
            Some(db) => Self::load_from(Path::new(&db), names),
            None => ItemsDb {
                entries: HashMap::new(),
                names: names.cloned(),
            },
        }
    }

    /// 直接吃 database 目录，便于不依赖 AppHandle 的真机自检
    pub(crate) fn load_from(db: &Path, names: Option<&Value>) -> ItemsDb {
        let mut entries = HashMap::new();
        if let Ok(txt) = crate::db::raw_text(db) {
            // 真实 items.json 是 { tpl -> TarkovItem } 字典（AppData.cs LoadItemsDB 口径）
            if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&txt) {
                for (tpl, it) in &map {
                    let p = it.get("_props");
                    let grids = p
                        .and_then(|x| x.get("Grids"))
                        .and_then(|g| g.as_array())
                        .map(|g| g.len())
                        .unwrap_or(0);
                    entries.insert(
                        tpl.clone(),
                        ItemProps {
                            parent: it
                                .get("_parent")
                                .and_then(Value::as_str)
                                .filter(|s| !s.is_empty())
                                .map(str::to_string),
                            width: p.and_then(|x| x.get("Width")).and_then(|v| v.as_f64()).unwrap_or(1.0) as i64,
                            height: p.and_then(|x| x.get("Height")).and_then(|v| v.as_f64()).unwrap_or(1.0) as i64,
                            stack_max: p
                                .and_then(|x| x.get("StackMaxSize"))
                                .and_then(|v| v.as_f64())
                                .unwrap_or(1.0) as i64,
                            grids,
                            recoil_force_up: p
                                .and_then(|x| x.get("RecoilForceUp"))
                                .and_then(|v| v.as_f64())
                                .unwrap_or(0.0),
                            short_name: p
                                .and_then(|x| x.get("ShortName"))
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_string(),
                            // 真实 items.json 里 Cartridges[0] 是「弹匣槽配置」：`_id` 是槽自己的
                            // id（不是弹种），装什么弹要看 `_props.filters[0].Filter[]`——
                            // 我们按 SPT 口径取第一项当默认弹种，`_max_count` 当容量。
                            // **弹药包（213 个模板）不用 Cartridges，装弹槽在同构的 StackSlots[0]**，
                            // 两者互斥（全库 0 个模板同时带），所以先 Cartridges 后 StackSlots 是安全的。
                            cartridge: p
                                .and_then(|x| {
                                    x.get("Cartridges").or_else(|| x.get("StackSlots"))
                                })
                                .and_then(|c| c.as_array())
                                .and_then(|a| a.first())
                                .and_then(|c| {
                                    let ammo = c
                                        .pointer("/_props/filters/0/Filter/0")
                                        .and_then(|v| v.as_str())?;
                                    let max = c.get("_max_count").and_then(|v| v.as_f64())? as i64;
                                    Some((ammo.to_string(), max))
                                })
                                .filter(|(_, max)| *max > 0),
                            plate_slots: parse_plate_slots(
                                p.and_then(|x| x.get("Slots")).and_then(|v| v.as_array()),
                            ),
                            max_durability: p
                                .and_then(|x| x.get("MaxDurability"))
                                .and_then(|v| v.as_f64())
                                .unwrap_or(0.0),
                            max_hp_resource: p
                                .and_then(|x| x.get("MaxHpResource"))
                                .and_then(|v| v.as_f64())
                                .unwrap_or(0.0),
                            resource: p
                                .and_then(|x| x.get("Resource"))
                                .and_then(|v| v.as_f64())
                                .unwrap_or(0.0),
                            max_resource: p
                                .and_then(|x| x.get("MaxResource"))
                                .and_then(|v| v.as_f64())
                                .unwrap_or(0.0),
                            unremovable: p
                                .and_then(|x| x.get("IsUnremovable"))
                                .and_then(Value::as_bool)
                                .unwrap_or(false),
                            undiscardable: p
                                .and_then(|x| x.get("IsUndiscardable"))
                                .and_then(Value::as_bool)
                                .unwrap_or(false),
                            special_only: p
                                .and_then(|x| x.get("IsSpecialSlotOnly"))
                                .and_then(Value::as_bool)
                                .unwrap_or(false),
                            special_slots: parse_special_slots(
                                p.and_then(|x| x.get("Slots")).and_then(|v| v.as_array()),
                            ),
                        },
                    );
                }
            }
        }
        // 第二轮：板材 tpl 不在物品库里（脏库 / 缺前置包）就从槽表里摘掉，
        // 免得凭空造出「模组物品」——那样的子件进游戏只会变成红字
        let known: std::collections::HashSet<String> = entries.keys().cloned().collect();
        for props in entries.values_mut() {
            props.plate_slots.retain(|(_, plate)| known.contains(plate));
        }
        ItemsDb {
            entries,
            names: names.cloned(),
        }
    }

    pub(crate) fn name(&self, tpl: &str) -> String {
        self.names
            .as_ref()
            .and_then(|n| n.get(format!("{} Name", tpl)))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| tpl.to_string())
    }

    /// `_props.ShortName`（如 M4A1）；缺失空串
    pub(crate) fn short_name(&self, tpl: &str) -> String {
        self.entries
            .get(tpl)
            .map(|p| p.short_name.clone())
            .unwrap_or_default()
    }

    /// tpl 是否武器（RecoilForceUp ≠ 0，与 item_row 口径一致；不在库 → false）
    pub(crate) fn is_weapon(&self, tpl: &str) -> bool {
        self.entries
            .get(tpl)
            .map(|p| p.recoil_force_up != 0.0)
            .unwrap_or(false)
    }
}

/// 新物品 id：sha1(时间戳 + 计数) 前 24 位 hex（参考 ObjectId 24 hex 形态）
pub(crate) fn new_item_id(seq: u32) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut hasher = Sha1::new();
    hasher.update(format!("{}:{}", nanos, seq).as_bytes());
    format!("{:x}", hasher.finalize())[..24].to_string()
}

/// `_props.Slots[]` → [(槽 `_name`, 板材 tpl)]，只收 `filters[0].Plate` 非空的槽。
/// 真实库里 134 个防弹衣 / 头盔 / 带板胸挂命中；板材本身不再带槽（全库 0 个），
/// 所以补一层就够，递归只是防御。
fn parse_plate_slots(slots: Option<&Vec<Value>>) -> Vec<(String, String)> {
    let Some(list) = slots else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|s| {
            let name = s.get("_name").and_then(|v| v.as_str())?;
            let plate = s.pointer("/_props/filters/0/Plate").and_then(|v| v.as_str())?;
            if plate.is_empty() {
                return None;
            }
            Some((name.to_string(), plate.to_string()))
        })
        .collect()
}

/// `_props.Slots[]` 中只取 SPT 5 的 `SpecialSlot*`，原样保留其全部过滤器。
/// 不做「允许哪些物品」的硬编码：合法集合完全来自当前服务器模板数据。
fn parse_special_slots(slots: Option<&Vec<Value>>) -> Vec<SpecialSlotRule> {
    let Some(list) = slots else {
        return Vec::new();
    };
    let strings = |f: &Value, key: &str| -> Vec<String> {
        f.get(key)
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    };
    list.iter()
        .filter_map(|s| {
            let name = s.get("_name").and_then(Value::as_str)?;
            if !name.starts_with("SpecialSlot") {
                return None;
            }
            let filters = s
                .pointer("/_props/filters")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .map(|f| SlotFilterRule {
                            include: strings(f, "Filter"),
                            exclude: strings(f, "ExcludedFilter"),
                        })
                        .collect()
                })
                .unwrap_or_default();
            Some(SpecialSlotRule {
                name: name.to_string(),
                filters,
            })
        })
        .collect()
}

/// SPT `ItemFilter.IsValidItem` 的模板侧语义：白名单里可以写具体 tpl 或父级 Node，
/// 父级链从物品自身一路向 `_parent` 走；命中白名单且未命中黑名单才放行。
fn tpl_matches_filter(db: &ItemsDb, tpl: &str, wanted: &str) -> bool {
    let mut current = Some(tpl);
    let mut seen = std::collections::HashSet::new();
    while let Some(cur) = current {
        if cur == wanted {
            return true;
        }
        if !seen.insert(cur) {
            return false;
        }
        current = db.entries.get(cur).and_then(|p| p.parent.as_deref());
    }
    false
}

impl SlotFilterRule {
    fn allows(&self, db: &ItemsDb, tpl: &str) -> bool {
        self.include.iter().any(|f| tpl_matches_filter(db, tpl, f))
            && !self.exclude.iter().any(|f| tpl_matches_filter(db, tpl, f))
    }
}

impl ItemsDb {
    /// 某容器模板是否声明了该特殊槽。
    pub(crate) fn declares_special_slot(&self, container_tpl: &str, slot: &str) -> bool {
        self.entries
            .get(container_tpl)
            .map(|p| p.special_slots.iter().any(|s| s.name == slot))
            .unwrap_or(false)
    }

    /// 物品能否放进该容器的该特殊槽。未知模板 / 未声明槽一律拒绝（fail closed）。
    pub(crate) fn special_slot_allows(&self, container_tpl: &str, slot: &str, item_tpl: &str) -> bool {
        let Some(rule) = self
            .entries
            .get(container_tpl)
            .and_then(|p| p.special_slots.iter().find(|s| s.name == slot))
        else {
            return false;
        };
        // 原版空过滤器等价于不接受任何物品；多条过滤器是 OR。
        rule.filters.iter().any(|f| f.allows(self, item_tpl))
    }

    fn special_slot_protected(&self, item_tpl: &str) -> bool {
        self.entries
            .get(item_tpl)
            .map(|p| p.unremovable || p.undiscardable)
            .unwrap_or(false)
    }
}

/// 子件 `upd`：只有本身带耐久的东西才写 `Repairable`。
/// 旧实现给 0 耐久的根件也写 `{Durability:0}`，读档器要按 0/0 处理，等于自找麻烦。
fn plate_child_upd(db: &ItemsDb, tpl: &str) -> Option<Value> {
    let d = db.entries.get(tpl).map(|p| p.max_durability).unwrap_or(0.0);
    if d > 0.0 {
        Some(json!({ "Repairable": { "Durability": d, "MaxDurability": d } }))
    } else {
        None
    }
}

/// 挂槽子件递归上限：板材不再带槽，2 层足够，留余量防脏库成环
const SLOT_DEPTH: u8 = 3;

/// 给刚插入的物品补「插板 / 芳纶内衬」等挂槽子件（`slotId` 照抄槽 `_name`）。
/// 少写这些子件，进游戏所有槽位是空的；`locked` 的内衬玩家补不回去，那个部位永久零防护。
pub(crate) fn push_slot_children(
    items: &mut Vec<Value>,
    parent_id: &str,
    tpl: &str,
    db: &ItemsDb,
    seq: u32,
    depth: u8,
) {
    if depth == 0 {
        return;
    }
    let Some(props) = db.entries.get(tpl) else {
        return;
    };
    let slots = props.plate_slots.clone();
    for (slot_id, plate_tpl) in slots {
        let child_id = new_item_id(seq.wrapping_add(items.len() as u32));
        let mut child = json!({
            "_id": child_id,
            "_tpl": plate_tpl,
            "parentId": parent_id,
            "slotId": slot_id
        });
        if let Some(upd) = plate_child_upd(db, &plate_tpl) {
            child["upd"] = upd;
        }
        let cid = child
            .get("_id")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        items.push(child);
        push_slot_children(items, &cid, &plate_tpl, db, seq, depth - 1);
    }
}

/// 给弹匣 / 弹药包补弹：`slotId: "cartridges"` 子件。
/// **满弹数超过子弹单叠上限时必须拆成多叠**——一叠写 120 发会被读档器
/// 静默塞成 60（2026-12-03 复核：224 个弹匣模板里 25 个容量超上限，
/// 213 个弹药包里 55 个超上限）。
pub(crate) fn push_cartridges(
    items: &mut Vec<Value>,
    parent_id: &str,
    ammo_tpl: &str,
    full: i64,
    db: &ItemsDb,
    seq: u32,
) {
    let cap = db
        .entries
        .get(ammo_tpl)
        .map(|p| p.stack_max.max(1))
        .unwrap_or(1);
    let mut left = full.max(1);
    while left > 0 {
        let n = left.min(cap);
        items.push(json!({
            "_id": new_item_id(seq.wrapping_add(items.len() as u32)),
            "_tpl": ammo_tpl,
            "parentId": parent_id,
            "slotId": "cartridges",
            "upd": { "StackObjectsCount": n }
        }));
        left -= n;
    }
}

/// 档案里的 `Inventory.items` 理论上 `_id` 唯一；mod 追加或人工编辑会留下重复条目。
/// 前端拿 `_id` 当 `{#each}` 的 key，重复就会整页渲染失败（2026-12-03 任务页
/// `each_key_duplicate` 事故同源），所以读取侧统一收敛：同 `_id` 保留**最后一条**。
pub(crate) fn dedupe_items(items: &[Value]) -> Vec<Value> {
    let mut seen: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    let mut out: Vec<Value> = Vec::with_capacity(items.len());
    for it in items {
        match it.get("_id").and_then(|v| v.as_str()) {
            Some(id) => match seen.get(id).copied() {
                Some(idx) => out[idx] = it.clone(),
                None => {
                    seen.insert(id, out.len());
                    out.push(it.clone());
                }
            },
            None => out.push(it.clone()),
        }
    }
    out
}

/// 单物品行构造（name/modded/weapon/container 口径见模块头注释）
pub(crate) fn item_row(id: &str, tpl: &str, it: Option<&Value>, db: &ItemsDb) -> StashItemRow {
    let count = it
        .and_then(|x| x.pointer("/upd/StackObjectsCount"))
        .and_then(|v| v.as_f64())
        .unwrap_or(1.0) as i64;
    let props = db.entries.get(tpl);
    let modded = props.is_none();
    // 格位：只有仓库/容器的直接子项带 location；装备槽与内嵌零件没有
    let loc = it.and_then(|x| x.get("location"));
    let coord = |k: &str| -> i64 {
        loc.and_then(|l| l.get(k))
            .and_then(|v| v.as_f64())
            .map(|v| v as i64)
            .unwrap_or(-1)
    };
    let rot = loc
        .and_then(|l| l.get("r"))
        .and_then(|v| v.as_str())
        .map(|s| s.eq_ignore_ascii_case("Vertical"))
        .unwrap_or(false);
    StashItemRow {
        id: id.to_string(),
        name: db.name(tpl),
        tpl: tpl.to_string(),
        count,
        modded,
        is_weapon: props.map(|p| p.recoil_force_up != 0.0).unwrap_or(false),
        is_container: props.map(|p| p.grids > 0).unwrap_or(false),
        w: props.map(|p| p.width).unwrap_or(1).max(1),
        h: props.map(|p| p.height).unwrap_or(1).max(1),
        x: coord("x"),
        y: coord("y"),
        rot,
        slot_id: None,
        limit: props.and_then(|p| item_limit_row(p, it)),
    }
}

/// 档案语言（/info/language，缺失回退 en）对应的本地化表
pub(crate) fn locales_table(app: &AppHandle, lang: &str) -> Option<Value> {
    let db = database_dir(app)?;
    let txt = fs::read_to_string(
        Path::new(&db)
            .join("locales")
            .join("global")
            .join(format!("{}.json", lang)),
    )
    .or_else(|_| {
        fs::read_to_string(
            Path::new(&db)
                .join("locales")
                .join("global")
                .join("en.json"),
        )
    })
    .ok()?;
    serde_json::from_str::<Value>(&txt).ok()
}

/// SPT 5 的口袋容器还装了 `SpecialSlot*` 等特殊装备；它们没有固定口袋格，
/// 不参与口袋占用计数、删除或清空。只收 `pocket1..pocketN` 这类真实格位子项。
pub(crate) fn is_pocket_cell_item(it: &Value, pockets_id: &str) -> bool {
    it.get("parentId").and_then(Value::as_str) == Some(pockets_id)
        && it
            .get("slotId")
            .and_then(Value::as_str)
            .is_some_and(is_pocket_cell_slot)
}

/// 普通口袋格名（pocket1..pocketN）——不是任意以 pocket 开头的字符串。
pub(crate) fn is_pocket_cell_slot(slot: &str) -> bool {
    slot.strip_prefix("pocket")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// 口袋容器是否「容器本身」确实挂着某 `SpecialSlot*`（模板声明过，或存档里已有遗留件）。
/// 写入时用它挡住宿主模板未知的槽名，避免创造出游戏不认识的槽。
pub(crate) fn is_special_slot_item(it: &Value, pockets_id: &str) -> bool {
    it.get("parentId").and_then(Value::as_str) == Some(pockets_id)
        && it
            .get("slotId")
            .and_then(Value::as_str)
            .is_some_and(|slot| slot.starts_with("SpecialSlot"))
}

/// 统一读侧投影：按口袋模板声明的顺序列出所有特殊槽；存档里若有模板没声明但带
/// `SpecialSlot*` 的遗留子件也追加显示（不丢用户物品），空槽同样返回以便界面呈现。
pub(crate) fn read_special_slots(
    items: &[Value],
    pockets_id: &str,
    db: &ItemsDb,
) -> Vec<EquipSlotRow> {
    if pockets_id.is_empty() {
        return Vec::new();
    }
    let Some(container_tpl) = items
        .iter()
        .find(|it| it.get("_id").and_then(Value::as_str) == Some(pockets_id))
        .and_then(|it| it.get("_tpl"))
        .and_then(Value::as_str)
    else {
        return Vec::new();
    };
    let mut names: Vec<String> = db
        .entries
        .get(container_tpl)
        .map(|p| p.special_slots.iter().map(|s| s.name.clone()).collect())
        .unwrap_or_default();
    let mut seen: std::collections::HashSet<String> = names.iter().cloned().collect();
    for it in items {
        if !is_special_slot_item(it, pockets_id) {
            continue;
        }
        if let Some(slot) = it.get("slotId").and_then(Value::as_str) {
            if seen.insert(slot.to_string()) {
                names.push(slot.to_string());
            }
        }
    }
    names
        .into_iter()
        .map(|slot| EquipSlotRow {
            item: items
                .iter()
                .find(|it| {
                    it.get("parentId").and_then(Value::as_str) == Some(pockets_id)
                        && it.get("slotId").and_then(Value::as_str) == Some(slot.as_str())
                })
                .and_then(|it| {
                    Some(item_row(
                        it.get("_id")?.as_str()?,
                        it.get("_tpl")?.as_str()?,
                        Some(it),
                        db,
                    ))
                }),
            slot,
        })
        .collect()
}

/// 仓库页全量数据（仅 PMC）；档案缺失或不可读时为 None
pub fn load_stash(app: &AppHandle, id: &str) -> Option<StashData> {
    if !is_safe_id(id) {
        return None;
    }
    let dir = profiles_dir(app)?;
    let raw: Value =
        serde_json::from_str(&fs::read_to_string(Path::new(&dir).join(format!("{}.json", id))).ok()?)
            .ok()?;
    let pmc = raw.pointer("/characters/pmc")?;
    let inv = pmc.get("Inventory");
    let raw_items = inv.and_then(|i| i.get("items")).and_then(|i| i.as_array())?;
    // 前端格子 / 列表都用 `_id` 做 `{#each}` 的 key，档案里一旦出现重复 `_id`
    // 整页渲染会失败（2026-12-03 任务页 `each_key_duplicate` 事故同源）。读侧先收敛。
    let items_owned = dedupe_items(raw_items);
    let items = &items_owned;
    let stash_id = inv.and_then(|i| i.get("stash")).and_then(|v| v.as_str()).unwrap_or("");
    let equip_id = inv
        .and_then(|i| i.get("equipment"))
        .and_then(|v| v.as_str())
        .unwrap_or("");

    let lang = crate::server::data_language(app, Some(&raw));
    let names = locales_table(app, &lang);
    let db = ItemsDb::load(app, names.as_ref());

    // 口袋容器物品 id：parentId == equipment 且 slotId == "Pockets" 的条目
    let pockets_id = items
        .iter()
        .find(|it| {
            it.get("parentId").and_then(|v| v.as_str()) == Some(equip_id)
                && it.get("slotId").and_then(|v| v.as_str()) == Some("Pockets")
        })
        .and_then(|it| it.get("_id").and_then(|v| v.as_str()))
        .unwrap_or("")
        .to_string();

    let row_of = |it: &Value| -> Option<StashItemRow> {
        Some(item_row(
            it.get("_id")?.as_str()?,
            it.get("_tpl")?.as_str()?,
            Some(it),
            &db,
        ))
    };

    // 仓库表：parentId == stash 的直接子项
    let items_out: Vec<StashItemRow> = items
        .iter()
        .filter(|it| it.get("parentId").and_then(|v| v.as_str()) == Some(stash_id))
        .filter_map(row_of)
        .collect();

    // 货币聚合：按 tpl 全量求和，不限父级 ——
    // 参考 CharacterInventory.GetMoneyCountString 就是 `Items.Where(x => x.Tpl == moneys).Sum(...)`；
    // 玩家常常把钱塞在钱箱/SICC 包里（本机实测两个 59fb016586f7746d0d4b423a 钱箱内各躺 3700 万），
    // 只统计 stash 直接子项会显示 0。
    let money_sum = |tpl: &str| -> i64 { sum_money(items, tpl) };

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

    // 口袋：parentId == Pockets 物品 id 的条目
    let mut pockets: Vec<StashItemRow> = items
        .iter()
        .filter(|it| is_pocket_cell_item(it, &pockets_id))
        .filter_map(row_of)
        .collect();
    // 口袋物品带格名（pocket1..pocket4），前端按它画四个口袋格并支持换格
    for row in pockets.iter_mut() {
        row.slot_id = items
            .iter()
            .find(|it| it.get("_id").and_then(|v| v.as_str()) == Some(row.id.as_str()))
            .and_then(|it| it.get("slotId"))
            .and_then(|v| v.as_str())
            .map(str::to_string);
    }

    // 分类树 + 可添加物品：handbook.json（缺文件时空集，不阻塞页面）
    let (categories, addable) = load_addable(app, &db);

    // 仓库网格：stash 容器的模板格径（cellsV 行 / cellsH 列）；取不到时留 0，前端退回列表视图
    let stash_tpl = items
        .iter()
        .find(|it| it.get("_id").and_then(|v| v.as_str()) == Some(stash_id))
        .and_then(|it| it.get("_tpl"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let (grid_rows, grid_cols) = match database_dir(app) {
        Some(dir) => stash_grid_size(&dir, stash_tpl).unwrap_or((0, 0)),
        None => (0, 0),
    };

    Some(StashData {
        stash_id: stash_id.to_string(),
        pockets_id: pockets_id.clone(),
        rubles: money_sum(RUBLE_TPL),
        dollars: money_sum(DOLLAR_TPL),
        euros: money_sum(EURO_TPL),
        bonus_rows: stash_rows_bonus(pmc),
        grid_cols,
        grid_rows,
        has_modded: items_out.iter().any(|r| r.modded),
        items: items_out,
        equipment,
        pockets,
        special_slots: read_special_slots(items, &pockets_id, &db),
        categories,
        addable,
    })
}

/// 分类 + 可添加物品：handbook.json（Categories + Items），只收在物品库的条目
fn load_addable(app: &AppHandle, db: &ItemsDb) -> (Vec<AddCategoryRow>, Vec<AddItemRow>) {
    let Some(db_dir) = database_dir(app) else {
        return (Vec::new(), Vec::new());
    };
    let Ok(txt) = fs::read_to_string(
        Path::new(&db_dir).join("templates").join("handbook.json"),
    ) else {
        return (Vec::new(), Vec::new());
    };
    let Ok(v) = serde_json::from_str::<Value>(&txt) else {
        return (Vec::new(), Vec::new());
    };
    // 真实 handbook 分类只有 Id/ParentId/Icon，无 Name 字段；
    // 分类名 = locales 按「裸分类 Id」查（参考 HandbookCategory 本地化口径）
    // 少数分类 BSG 没给本地化名（实测 `6564b96a189fe36f356d177c`，护甲插板材料桶，
    // icon_barter_others，挂 343 件物品）→ 这里留空串，由前端换成「其他」兜底文案；
    // 拿 24 位 hex Id 当名字显示是旧实现的事故，别再回退成 key。
    let cat_name = |c: &Value| -> String {
        let key = c.get("Id").and_then(|n| n.as_str()).unwrap_or("");
        db.names
            .as_ref()
            .and_then(|n| n.get(key))
            .and_then(|x| x.as_str())
            .map(|s| s.to_string())
            .unwrap_or_default()
    };
    let categories: Vec<AddCategoryRow> = v
        .get("Categories")
        .and_then(|c| c.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|c| {
                    Some(AddCategoryRow {
                        id: c.get("Id")?.as_str()?.to_string(),
                        name: cat_name(c),
                        parent_id: c
                            .get("ParentId")
                            .and_then(|p| p.as_str())
                            .map(|s| s.to_string()),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let addable: Vec<AddItemRow> = v
        .get("Items")
        .and_then(|c| c.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|i| {
                    let tpl = i.get("Id")?.as_str()?;
                    // CanBeAddedToStash 口径：物品库存在且有本地化名（参考 TarkovItem）
                    if !db.entries.contains_key(tpl) {
                        return None;
                    }
                    Some(AddItemRow {
                        tpl: tpl.to_string(),
                        name: db.name(tpl),
                        short_name: db.short_name(tpl),
                        desc: db
                            .names
                            .as_ref()
                            .and_then(|n| n.get(format!("{} Description", tpl)))
                            .and_then(|x| x.as_str())
                            .unwrap_or("")
                            .to_string(),
                        category_id: i.get("ParentId")?.as_str()?.to_string(),
                        w: db.entries.get(tpl).map(|p| p.width.max(1)).unwrap_or(1),
                        h: db.entries.get(tpl).map(|p| p.height.max(1)).unwrap_or(1),
                        limit: db
                            .entries
                            .get(tpl)
                            .and_then(|p| item_limit_row(p, None)),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    (categories, addable)
}

// ———————— 写回 ————————

/// 收集物品及其全部子孙 id（参考 GetInnerItems 递归口径）
pub(crate) fn collect_subtree(ids: &[String], items: &[Value]) -> HashSet<String> {
    let mut out: HashSet<String> = ids.iter().cloned().collect();
    loop {
        let mut grew = false;
        for it in items {
            if let (Some(id), Some(pid)) = (
                it.get("_id").and_then(|v| v.as_str()),
                it.get("parentId").and_then(|v| v.as_str()),
            ) {
                if out.contains(pid) && !out.contains(id) {
                    out.insert(id.to_string());
                    grew = true;
                }
            }
        }
        if !grew {
            break;
        }
    }
    out
}

/// 仓库页写回：先强制备份（领域铁律），后逐条执行 op 列表
pub fn save_stash(app: &AppHandle, id: &str, data: &StashSaveData) -> Result<SaveResult, String> {
    if !is_safe_id(id) {
        return Err(format!("Invalid profile id: {}", id));
    }
    crate::runtime_guard::ensure_spt_stopped()?;
    let dir = profiles_dir(app).ok_or_else(|| "未选择 SPT 服务器".to_string())?;
    let path = Path::new(&dir).join(format!("{}.json", id));
    let txt = fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let mut raw: Value = serde_json::from_str(&txt).map_err(|e| e.to_string())?;
    let lang = crate::server::data_language(app, Some(&raw));
    let names = locales_table(app, &lang);
    let db = ItemsDb::load(app, names.as_ref());
    let stash_id = raw
        .pointer("/characters/pmc/Inventory/stash")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    // 口袋容器 id（equipment 下 slotId == Pockets 的那件）；没有口袋的档案按空处理
    let pockets_id = pockets_of(&raw).map(|(id, _)| id).unwrap_or_default();

    for (seq, op) in data.ops.iter().enumerate() {
        match op {
            StashOp::AddMoney { tpl, amount } => {
                let amount = *amount;
                let cap = db.entries.get(tpl).map(|p| p.stack_max).unwrap_or(i64::MAX);
                // 叠加口径与读取一致：不限父级（钱多在钱箱 / SICC 包里），
                // 先找一捆还有余量的同类货币叠加，全部满了才在仓库顶层开新捆。
                let mut left = amount.max(0);
                {
                    let slots = raw
                        .pointer_mut("/characters/pmc/Inventory/items")
                        .and_then(Value::as_array_mut)
                        .ok_or("Inventory.items 缺失")?;
                    for it in slots.iter_mut() {
                        if left <= 0 {
                            break;
                        }
                        if it.get("_tpl").and_then(Value::as_str) != Some(tpl.as_str()) {
                            continue;
                        }
                        let Some(cur) = it.pointer_mut("/upd/StackObjectsCount") else {
                            continue;
                        };
                        let now = cur.as_f64().unwrap_or(0.0) as i64;
                        let room = (cap - now).max(0);
                        if room == 0 {
                            continue;
                        }
                        let add = room.min(left);
                        *cur = json!(now + add);
                        left -= add;
                    }
                }
                // 一捆装不下就开多捆：欧元单捆上限 50,000、美元 50,000，
                // 远小于「+100 万 / +1000 万」按钮；旧实现只 `left.min(cap)` 建一捆，
                // 余下的钱静默丢掉（2026-12-03 真机复现：€ 10,100 点「+100 万」只到 100,000）
                while left > 0 {
                    let count = left.min(cap);
                    let db_dir = database_dir(app).ok_or("未选择 SPT 服务器")?;
                    let free = find_free_slot(&raw, &stash_id, tpl, &db_dir, &db);
                    // 仓库满了就别硬塞，能加多少算多少
                    let Ok((place_x, place_y, rotated)) = free else {
                        break;
                    };
                    let items = raw
                        .pointer_mut("/characters/pmc/Inventory/items")
                        .and_then(Value::as_array_mut)
                        .ok_or("Inventory.items 缺失")?;
                    items.push(json!({
                        "_id": new_item_id(seq as u32 + items.len() as u32),
                        "_tpl": tpl,
                        "parentId": stash_id,
                        "slotId": "hideout",
                        "location": { "x": place_x, "y": place_y, "r": if rotated { "Vertical" } else { "Horizontal" } },
                        "upd": { "StackObjectsCount": count }
                    }));
                    left -= count;
                }
            }
            StashOp::SetBonusRows { count } => {
                // 真值在 Bonuses[]（type="StashRows"）：0 → 删项、奇数 → 进位偶数、无项 → 建项
                //（对照 4.1.1 Character.cs setter + ProfileSaver.WriteStashBonus；
                //  此前写幻键 StashRowsBonusCount，游戏不认）
                set_stash_rows_bonus(&mut raw, *count)?
            }
            StashOp::RemoveItems { ids } => {
                let items = raw
                    .pointer_mut("/characters/pmc/Inventory/items")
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
            StashOp::AddItem {
                tpl,
                count,
                fill_ammo,
                limits,
            } => {
                let db_dir = database_dir(app).ok_or("未选择 SPT 服务器")?;
                add_item_to_stash_with_limits(
                    &mut raw,
                    &stash_id,
                    tpl,
                    &db_dir,
                    &db,
                    seq as u32,
                    count.unwrap_or(1),
                    fill_ammo.unwrap_or(true),
                    *limits,
                )?;
            }
            StashOp::SetItemLimits {
                id,
                current,
                maximum,
            } => set_item_limits(
                &mut raw,
                id,
                &ItemLimitsInput {
                    current: *current,
                    maximum: *maximum,
                },
                &db,
            )?,
            StashOp::AddBuild { preset_id } => {
                let db_dir = database_dir(app).ok_or("未选择 SPT 服务器")?;
                add_build_to_stash(&mut raw, &stash_id, preset_id, &db_dir, &db, seq as u32)?;
            }
            StashOp::MoveItem { id, x, y, rot } => {
                let db_dir = database_dir(app).ok_or("未选择 SPT 服务器")?;
                move_item_in_stash(&mut raw, &stash_id, id, *x, *y, *rot, &db_dir, &db)?;
            }
            StashOp::AddToPocket { tpl } => {
                if pockets_id.is_empty() {
                    return Err("当前档案没有口袋".into());
                }
                let db_dir = database_dir(app).ok_or("未选择 SPT 服务器")?;
                add_item_to_pockets(&mut raw, &pockets_id, tpl, &db_dir, &db, seq as u32)?;
            }
            StashOp::MoveInPocket { id, slot } => {
                if pockets_id.is_empty() {
                    return Err("当前档案没有口袋".into());
                }
                let db_dir = database_dir(app).ok_or("未选择 SPT 服务器")?;
                move_in_pocket(&mut raw, &pockets_id, id, slot, &db_dir)?;
            }
            StashOp::PocketTakeOut { id } => {
                if pockets_id.is_empty() {
                    return Err("当前档案没有口袋".into());
                }
                let db_dir = database_dir(app).ok_or("未选择 SPT 服务器")?;
                pocket_take_out(&mut raw, &stash_id, &pockets_id, id, &db_dir, &db)?;
            }
            StashOp::MoveInSpecialSlot { id, slot } => {
                if pockets_id.is_empty() {
                    return Err("当前档案没有口袋".into());
                }
                move_in_special_slot(&mut raw, &pockets_id, id, slot, &db)?;
            }
        }
    }

    let out = serde_json::to_string(&raw).map_err(|e| e.to_string())?;
    // 先在内存副本上完成整批操作；任何资格/模板/槽位校验失败都不应留下一份
    // 「从未写盘」的写前快照。只有整批可序列化、即将原子替换前才真正备份。
    let backup_path = backup_before_write(app, &path)?;
    crate::atomic::write_atomic(&path, out).map_err(|e| e.to_string())?;
    Ok(SaveResult {
        backup_path: backup_path.map(|p| p.to_string_lossy().to_string()),
    })
}

/// PMC 特殊槽/仓库跨父级单件转移：只操作 PMC，整批校验通过后一次备份、一次原子写、回读核对。
/// 这不是通用仓库保存：不消费 op 列表，也不接受 Scav 角色。
pub fn transfer_item(
    app: &AppHandle,
    id: &str,
    request: &StashTransferRequest,
) -> Result<SaveResult, String> {
    if !is_safe_id(id) {
        return Err(format!("Invalid profile id: {}", id));
    }
    crate::runtime_guard::ensure_spt_stopped()?;
    let dir = profiles_dir(app).ok_or_else(|| "未选择 SPT 服务器".to_string())?;
    let path = Path::new(&dir).join(format!("{}.json", id));
    let txt = fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let mut raw: Value = serde_json::from_str(&txt).map_err(|e| e.to_string())?;
    let stash_id = raw
        .pointer("/characters/pmc/Inventory/stash")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or("当前档案没有 PMC 仓库，不能跨槽转移")?
        .to_string();
    let db_dir = database_dir(app).ok_or("未选择 SPT 服务器")?;
    let lang = crate::server::data_language(app, Some(&raw));
    let names = locales_table(app, &lang);
    let db = ItemsDb::load(app, names.as_ref());
    transfer_stash_item(&mut raw, &stash_id, request, &db_dir, &db)?;
    let out = serde_json::to_string(&raw).map_err(|e| e.to_string())?;
    let backup_path = backup_before_write(app, &path)?;
    crate::atomic::write_atomic(&path, &out).map_err(|e| e.to_string())?;
    let readback = fs::read_to_string(&path).map_err(|e| format!("写入后回读失败：{e}"))?;
    if readback != out {
        return Err("写入后回读内容与预期不一致，请从备份恢复后重试".into());
    }
    Ok(SaveResult {
        backup_path: backup_path.map(|p| p.to_string_lossy().to_string()),
    })
}

/// 添加物品（简化放置引擎，模块头注释有口径说明）
///
/// `want` 为要加的数量：可堆叠物品先补满仓库里已有的同类堆，再开新叠；
/// 不可堆叠物品一件一个。上限 100，避免一次点击把仓库塞爆。
pub(crate) fn add_item_to_stash(
    raw: &mut Value,
    stash_id: &str,
    tpl: &str,
    db_dir: &str,
    db: &ItemsDb,
    seq: u32,
    want: i64,
    fill_ammo: bool,
) -> Result<(), String> {
    add_item_to_stash_with_limits(
        raw, stash_id, tpl, db_dir, db, seq, want, fill_ammo, None,
    )
}

#[allow(clippy::too_many_arguments)]
fn add_item_to_stash_with_limits(
    raw: &mut Value,
    stash_id: &str,
    tpl: &str,
    db_dir: &str,
    db: &ItemsDb,
    seq: u32,
    want: i64,
    fill_ammo: bool,
    limits: Option<ItemLimitsInput>,
) -> Result<(), String> {
    let props = db
        .entries
        .get(tpl)
        .ok_or_else(|| format!("未知物品模板: {}", tpl))?;
    // 先校验余量，再动任何一格仓库；不支持 / 越界的输入在新增前失败。
    let initial_limit = generated_limit_component(props, limits)?;
    let stack_max = props.stack_max.max(1);
    let mut left = want.clamp(1, 100);

    // 先把仓库里已有的同类堆补满（只有直接挂在仓库下的算，容器内的不动 —— 与加钱口径一致）
    if stack_max > 1 {
        let ids: Vec<String> = raw
            .pointer("/characters/pmc/Inventory/items")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter(|it| {
                        it.get("parentId").and_then(Value::as_str) == Some(stash_id)
                            && it.get("_tpl").and_then(Value::as_str) == Some(tpl)
                    })
                    .filter_map(|it| it.get("_id").and_then(Value::as_str).map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        for id in ids {
            if left <= 0 {
                break;
            }
            let Some(items) = raw
                .pointer_mut("/characters/pmc/Inventory/items")
                .and_then(Value::as_array_mut)
            else {
                break;
            };
            let Some(it) = items
                .iter_mut()
                .find(|i| i.get("_id").and_then(Value::as_str) == Some(id.as_str()))
            else {
                continue;
            };
            let Some(cur) = it.pointer_mut("/upd/StackObjectsCount") else {
                continue;
            };
            let now = cur.as_f64().unwrap_or(0.0) as i64;
            let room = (stack_max - now).max(0);
            if room == 0 {
                continue;
            }
            let add = room.min(left);
            *cur = json!(now + add);
            left -= add;
        }
    }

    // 剩余的开新叠/新件
    while left > 0 {
        let count = left.min(stack_max);
        let (place_x, place_y, rotated) = find_free_slot(raw, stash_id, tpl, db_dir, db)?;
        let items = raw
            .pointer_mut("/characters/pmc/Inventory/items")
            .and_then(|v| v.as_array_mut())
            .ok_or("Inventory.items 缺失")?;
        let mut new_it = json!({
            "_id": new_item_id(seq.wrapping_add(items.len() as u32)),
            "_tpl": tpl,
            "parentId": stash_id,
            "slotId": "hideout",
            "location": { "x": place_x, "y": place_y, "r": if rotated { "Vertical" } else { "Horizontal" } }
        });
        let mut upd = serde_json::Map::new();
        if stack_max > 1 {
            upd.insert("StackObjectsCount".into(), json!(count));
        }
        if let Some((name, component)) = &initial_limit {
            upd.insert((*name).to_string(), component.clone());
        }
        if !upd.is_empty() {
            new_it["upd"] = Value::Object(upd);
        }
        let new_id = new_it
            .get("_id")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        items.push(new_it);
        // 防弹衣 / 头盔 / 带板胸挂：插板与芳纶内衬是挂在根件下的独立子件（slotId = 槽名）。
        // 只加本体，进游戏所有槽位全空，locked 的内衬玩家补不回去（2026-12-03 反馈）
        push_slot_children(items, &new_id, tpl, db, seq, SLOT_DEPTH);
        // 弹匣 / 弹药包：装好的子弹同样是独立子件；满弹数超过子弹单叠上限要拆多叠
        if fill_ammo {
            if let Some((ammo_tpl, ammo_max)) = &props.cartridge {
                push_cartridges(items, &new_id, ammo_tpl, *ammo_max, db, seq);
            }
        }
        left -= count;
    }
    Ok(())
}

/// 放置引擎（模块头注释有口径说明）：仓库网格 = stash 模板 Grids[0] 的 CellsV 行 ×
/// CellsH 列 + 附加行数；已有物品按 location 占位（r=1 横竖互换）；行优先扫描找空位，
/// 先横放 (W×H)，放不下再竖放 (H×W, r=1)；无空位报错（不静默丢弃）
/// 把仓库顶层某件物品挪到 (x, y)，rot 为 true 时宽高互换。
/// 只改 `location.x/y/r`，其余字段（isSearched 等）原样保留；
/// 越界、撞其它物品、或物品不在仓库顶层（在容器里）都直接报错，不做半截写入。
pub(crate) fn move_item_in_stash(
    raw: &mut Value,
    stash_id: &str,
    id: &str,
    x: i64,
    y: i64,
    rot: bool,
    db_dir: &str,
    db: &ItemsDb,
) -> Result<(), String> {
    if x < 0 || y < 0 {
        return Err("落点超出仓库范围".into());
    }
    // 第一步只读：找到目标，判断它属于「仓库顶层」还是「某个容器里的子件」，
    // 并按同一个父级 + 同一个槽位收集其他物品的占位矩形。
    // 子件也走同一条落位逻辑（2026-12-04）：玩家在编辑器里打开箱子换格子，
    // 比「先在游戏里拿出来、摆好、再塞回去」安全得多。
    let (rows, cols, w, h, others) = {
        let items = raw
            .pointer("/characters/pmc/Inventory/items")
            .and_then(|v| v.as_array())
            .ok_or("Inventory.items 缺失")?;
        let id_of = |it: &Value| -> Option<String> { it.get("_id").and_then(|v| v.as_str()).map(str::to_string) };
        let stash_tpl = items
            .iter()
            .find(|it| id_of(it).as_deref() == Some(stash_id))
            .and_then(|it| it.get("_tpl"))
            .and_then(|v| v.as_str())
            .ok_or("仓库容器缺失")?
            .to_string();
        let target = items
            .iter()
            .find(|it| id_of(it).as_deref() == Some(id))
            .ok_or("找不到要移动的物品")?;
        let parent = target
            .get("parentId")
            .and_then(|v| v.as_str())
            .ok_or("这件物品没有父级")?
            .to_string();
        let slot = target
            .get("slotId")
            .and_then(|v| v.as_str())
            .map(str::to_string);
        let tpl = target
            .get("_tpl")
            .and_then(|v| v.as_str())
            .ok_or("物品缺模板")?;
        let props = db
            .entries
            .get(tpl)
            .ok_or_else(|| format!("未知物品模板: {}", tpl))?;
        let (bw, bh) = (props.width.max(1), props.height.max(1));
        // 网格：仓库顶层用「模板行数 + 附加行数」；容器子件用父级模板里对应那一块
        let (grid_rows, grid_cols) = if parent == stash_id {
            let (r, c) = stash_grid_size(db_dir, &stash_tpl)?;
            let bonus = raw
                .pointer("/characters/pmc")
                .map(stash_rows_bonus)
                .unwrap_or(0);
            (r + bonus, c)
        } else {
            let parent_tpl = items
                .iter()
                .find(|it| id_of(it).as_deref() == Some(parent.as_str()))
                .and_then(|it| it.get("_tpl"))
                .and_then(|v| v.as_str())
                .ok_or("容器的模板缺失")?;
            let idx = slot_grid_index(db_dir, parent_tpl, slot.as_deref())?;
            grid_at(db_dir, parent_tpl, idx)?
        };
        let mut occ: Vec<(i64, i64, i64, i64)> = Vec::new();
        for it in items.iter() {
            if id_of(it).as_deref() == Some(id) {
                continue;
            }
            if it.get("parentId").and_then(|v| v.as_str()) != Some(parent.as_str()) {
                continue;
            }
            if it.get("slotId").and_then(|v| v.as_str()) != slot.as_deref() {
                continue;
            }
            let (Some(loc), Some(t)) = (
                it.get("location"),
                it.get("_tpl").and_then(|v| v.as_str()),
            ) else {
                continue;
            };
            let (Some(ox), Some(oy)) = (
                loc.get("x").and_then(|v| v.as_i64()),
                loc.get("y").and_then(|v| v.as_i64()),
            ) else {
                continue;
            };
            let (ow, oh) = db
                .entries
                .get(t)
                .map(|p| (p.width.max(1), p.height.max(1)))
                .unwrap_or((1, 1));
            let r = is_vertical(loc);
            occ.push(if r { (ox, oy, oh, ow) } else { (ox, oy, ow, oh) });
        }
        (grid_rows, grid_cols, bw, bh, occ)
    };

    let (w, h) = if rot { (h, w) } else { (w, h) };
    if x + w > cols || y + h > rows {
        return Err("落点超出仓库范围".into());
    }
    if others
        .iter()
        .any(|&(ox, oy, ow, oh)| x < ox + ow && ox < x + w && y < oy + oh && oy < y + h)
    {
        return Err("这里已经有东西了".into());
    }

    let items = raw
        .pointer_mut("/characters/pmc/Inventory/items")
        .and_then(|v| v.as_array_mut())
        .ok_or("Inventory.items 缺失")?;
    let target = items
        .iter_mut()
        .find(|it| it.get("_id").and_then(|v| v.as_str()) == Some(id))
        .ok_or("找不到要移动的物品")?;
    let obj = target.as_object_mut().ok_or("物品结构异常")?;
    let loc = obj
        .entry("location")
        .or_insert_with(|| json!({ "x": 0, "y": 0, "r": "Horizontal" }));
    if let Some(l) = loc.as_object_mut() {
        // 只写真正变化的值：真实档里很多物品的 location 只有 x/y（没有 r），
        // 无条件 insert 会凭空多出 r，存档就被改脏了
        if l.get("x").and_then(|v| v.as_i64()) != Some(x) {
            l.insert("x".into(), json!(x));
        }
        if l.get("y").and_then(|v| v.as_i64()) != Some(y) {
            l.insert("y".into(), json!(y));
        }
    }
    if is_vertical(loc) != rot {
        set_vertical(loc, rot);
    }
    Ok(())
}

/// 跨父级转移的唯一落点描述。`Grid` 的 `slot` 是物品自身的 `slotId`：
/// 仓库顶层为 `hideout`，容器/胸挂内为模板网格原名；`Pocket`/`Special` 只存在于
/// PMC 口袋容器下。特殊槽物品没有网格坐标，落位时移除 `location`。
#[derive(Debug, Clone, PartialEq, Eq)]
enum TransferPlacement {
    Grid {
        parent: String,
        slot: String,
        x: i64,
        y: i64,
        rot: bool,
    },
    Pocket {
        parent: String,
        slot: String,
    },
    Special {
        parent: String,
        slot: String,
    },
}

#[derive(Debug, Clone, Copy)]
enum TransferDestSpec<'a> {
    Grid {
        slot: Option<&'a str>,
        x: i64,
        y: i64,
        rot: bool,
    },
    Slot(&'a str),
}

fn parse_transfer_destination(
    dest: &StashTransferDestination,
) -> Result<TransferDestSpec<'_>, String> {
    if dest.x.is_some() || dest.y.is_some() || dest.rot.is_some() {
        let (Some(x), Some(y), Some(rot)) = (dest.x, dest.y, dest.rot) else {
            return Err("网格落点必须同时提供 x、y、rot".into());
        };
        if dest.slot_id.as_deref() == Some("") {
            return Err("槽位标识不能为空".into());
        }
        if x < 0 || y < 0 {
            return Err("落点超出仓库范围".into());
        }
        return Ok(TransferDestSpec::Grid {
            slot: dest.slot_id.as_deref(),
            x,
            y,
            rot,
        });
    }
    match dest.slot_id.as_deref() {
        Some(slot) if !slot.is_empty() => Ok(TransferDestSpec::Slot(slot)),
        _ => Err("目标落点必须提供网格坐标（x、y、rot）或槽位标识".into()),
    }
}

fn transfer_unique_index(items: &[Value], id: &str, label: &str) -> Result<usize, String> {
    let mut found = None;
    for (i, it) in items.iter().enumerate() {
        if it.get("_id").and_then(Value::as_str) == Some(id) {
            if found.is_some() {
                return Err(format!("{label}编号重复，已停止移动以免改错"));
            }
            found = Some(i);
        }
    }
    found.ok_or_else(|| format!("找不到{label}"))
}

/// 模板里实际声明的网格名。和旧放置引擎的宽松 `slot_grid_index` 不同，
/// 转移必须精确匹配 `_name`；多页容器不能借用「只给数字」的模糊规则。
fn transfer_container_grid(
    db_dir: &str,
    tpl: &str,
    slot: Option<&str>,
) -> Result<(i64, i64), String> {
    let txt = crate::db::raw_text(db_dir).map_err(|e| e.to_string())?;
    let v: Value = serde_json::from_str(&txt).map_err(|e| e.to_string())?;
    let grids = v
        .get(tpl)
        .and_then(|it| it.pointer("/_props/Grids"))
        .and_then(Value::as_array)
        .ok_or("容器模板没有网格")?;
    let wanted = slot.ok_or("落到容器网格必须指定该网格的 slotId")?;
    let g = grids
        .iter()
        .find(|g| g.get("_name").and_then(Value::as_str) == Some(wanted))
        .and_then(|g| g.get("_props"))
        .ok_or_else(|| format!("容器模板没有名为 {wanted} 的网格"))?;
    let (rows, cols) = crate::adapter::item_grid::grid_rows_cols(g);
    if rows <= 0 || cols <= 0 {
        return Err("这个槽位的格子读不出来".into());
    }
    Ok((rows, cols))
}

/// 参与转移的物品资格。这里只读模板：未知/模组模板没有可信格径或规则，一律拒绝；
/// 带后坐力的武器、任务/剧情绑定件（包括后代标记）不搬动。删除/编辑余量的旧能力不变。
fn transfer_props<'a>(db: &'a ItemsDb, tpl: &str) -> Result<&'a ItemProps, String> {
    let props = db
        .entries
        .get(tpl)
        .ok_or("物品模板不在当前物品库中，不能参与转移")?;
    if props.recoil_force_up != 0.0 {
        return Err("武器及含可变配件的物品不能在槽位间转移".into());
    }
    if props.unremovable || props.undiscardable {
        return Err("该物品与任务或剧情绑定，不能在槽位间移动".into());
    }
    Ok(props)
}

fn reject_assembled_non_container(
    item: &Value,
    props: &ItemProps,
    items: &[Value],
) -> Result<(), String> {
    let id = item
        .get("_id")
        .and_then(Value::as_str)
        .ok_or("物品缺少编号")?;
    let has_children = items
        .iter()
        .any(|it| it.get("parentId").and_then(Value::as_str) == Some(id));
    if props.grids == 0 && has_children {
        return Err("带子件的物品可能改变占地，不能整体转移".into());
    }
    Ok(())
}

/// 单件物品对某类落点的模板资格。B 换回来源时也走同一函数。
fn check_transfer_target(
    db: &ItemsDb,
    pockets: Option<&(String, String)>,
    dest: &TransferPlacement,
    tpl: &str,
    props: &ItemProps,
) -> Result<(), String> {
    if props.special_only && !matches!(dest, TransferPlacement::Special { .. }) {
        return Err("该物品只能留在特殊槽，不能转入普通格".into());
    }
    match dest {
        TransferPlacement::Grid { .. } => Ok(()),
        TransferPlacement::Pocket { .. } => {
            if props.width.max(1) != 1 || props.height.max(1) != 1 {
                return Err("只有 1×1 物品能放进普通口袋格".into());
            }
            Ok(())
        }
        TransferPlacement::Special { slot, .. } => {
            let Some((_, pockets_tpl)) = pockets else {
                return Err("当前档案没有口袋特殊槽".into());
            };
            if !db.special_slot_allows(pockets_tpl, slot, tpl) {
                return Err("该物品不符合目标特殊槽的规则".into());
            }
            Ok(())
        }
    }
}

#[derive(Debug, Clone)]
struct TransferOcc {
    id: String,
    x: i64,
    y: i64,
    w: i64,
    h: i64,
    rot: bool,
}

fn transfer_footprint(props: &ItemProps, rot: bool) -> (i64, i64) {
    let (w, h) = (props.width.max(1), props.height.max(1));
    if rot {
        (h, w)
    } else {
        (w, h)
    }
}

/// 与旧放置引擎的占位收集不同，这里不跳过坏数据：同一父级/槽位里的物品
/// 若缺编号、缺格径或位置非法，宁可拒绝转移，也不假定那里是空格而覆盖。
fn transfer_grid_occupants(
    items: &[Value],
    db: &ItemsDb,
    parent: &str,
    slot: &str,
    exclude: &[&str],
) -> Result<Vec<TransferOcc>, String> {
    let mut out = Vec::new();
    for it in items {
        if it.get("parentId").and_then(Value::as_str) != Some(parent)
            || it.get("slotId").and_then(Value::as_str) != Some(slot)
        {
            continue;
        }
        let id = it
            .get("_id")
            .and_then(Value::as_str)
            .ok_or("格位内有缺少编号的物品，已停止移动")?;
        if exclude.contains(&id) {
            continue;
        }
        let tpl = it
            .get("_tpl")
            .and_then(Value::as_str)
            .ok_or("格位内有缺少模板的物品，已停止移动")?;
        let props = db
            .entries
            .get(tpl)
            .ok_or("格位内有模板不在当前物品库中的物品，已停止移动")?;
        let loc = it
            .get("location")
            .filter(|l| l.is_object())
            .ok_or("格位内有位置数据异常的物品，已停止移动")?;
        let x = loc
            .get("x")
            .and_then(Value::as_i64)
            .ok_or("格位内有位置数据异常的物品，已停止移动")?;
        let y = loc
            .get("y")
            .and_then(Value::as_i64)
            .ok_or("格位内有位置数据异常的物品，已停止移动")?;
        if x < 0 || y < 0 {
            return Err("格位内有位置数据异常的物品，已停止移动".into());
        }
        let rot = is_vertical(loc);
        let (w, h) = transfer_footprint(props, rot);
        out.push(TransferOcc {
            id: id.to_string(),
            x,
            y,
            w,
            h,
            rot,
        });
    }
    Ok(out)
}

fn transfer_slot_occupants(
    items: &[Value],
    parent: &str,
    slot: &str,
    exclude: &[&str],
) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for it in items {
        if it.get("parentId").and_then(Value::as_str) != Some(parent)
            || it.get("slotId").and_then(Value::as_str) != Some(slot)
        {
            continue;
        }
        let id = it
            .get("_id")
            .and_then(Value::as_str)
            .ok_or("槽位内有缺少编号的物品，已停止移动")?;
        if !exclude.contains(&id) {
            out.push(id.to_string());
        }
    }
    Ok(out)
}

fn transfer_rect_overlap(a: (i64, i64, i64, i64), b: (i64, i64, i64, i64)) -> bool {
    a.0 < b.0 + b.2 && b.0 < a.0 + a.2 && a.1 < b.1 + b.3 && b.1 < a.1 + a.3
}

fn transfer_grid_bounds(
    raw: &Value,
    items: &[Value],
    stash_id: &str,
    stash_tpl: &str,
    db_dir: &str,
    db: &ItemsDb,
    parent: &str,
    slot: &str,
) -> Result<(i64, i64), String> {
    if parent == stash_id {
        if slot != "hideout" {
            return Err("仓库顶层物品的槽位异常，已停止移动".into());
        }
        let (rows, cols) = stash_grid_size(db_dir, stash_tpl)?;
        let bonus = raw
            .pointer("/characters/pmc")
            .map(stash_rows_bonus)
            .unwrap_or(0);
        let rows = rows + bonus;
        if rows <= 0 || cols <= 0 {
            return Err("仓库网格尺寸异常，已停止移动".into());
        }
        return Ok((rows, cols));
    }
    let idx = transfer_unique_index(items, parent, "父级物品")?;
    let tpl = items[idx]
        .get("_tpl")
        .and_then(Value::as_str)
        .ok_or("父级物品缺少模板")?;
    let props = db
        .entries
        .get(tpl)
        .ok_or("父级物品模板不在当前物品库中，已停止移动")?;
    if props.grids == 0 {
        return Err("父级物品不是可放物品的容器".into());
    }
    transfer_container_grid(db_dir, tpl, Some(slot))
}

fn transfer_is_descendant_or_self(
    items: &[Value],
    node: &str,
    ancestor: &str,
) -> Result<bool, String> {
    let mut current = Some(node.to_string());
    let mut seen = HashSet::new();
    while let Some(id) = current {
        if id == ancestor {
            return Ok(true);
        }
        if !seen.insert(id.clone()) {
            return Err("物品父子关系异常，已停止移动".into());
        }
        let mut next = None;
        let mut matched = false;
        for it in items {
            if it.get("_id").and_then(Value::as_str) == Some(id.as_str()) {
                if matched {
                    return Err("物品编号重复，已停止移动以免改错".into());
                }
                matched = true;
                next = it
                    .get("parentId")
                    .and_then(Value::as_str)
                    .map(str::to_string);
            }
        }
        current = next;
    }
    Ok(false)
}

fn transfer_source_placement(
    items: &[Value],
    stash_id: &str,
    pockets: Option<&(String, String)>,
    db_dir: &str,
    db: &ItemsDb,
    s_idx: usize,
) -> Result<TransferPlacement, String> {
    let item = &items[s_idx];
    let parent = item
        .get("parentId")
        .and_then(Value::as_str)
        .ok_or("这件物品没有父级，已停止移动")?;
    let slot = item
        .get("slotId")
        .and_then(Value::as_str)
        .ok_or("这件物品没有槽位，已停止移动")?;
    if parent == stash_id {
        if slot != "hideout" {
            return Err("仓库顶层物品的槽位异常，已停止移动".into());
        }
        let loc = item
            .get("location")
            .filter(|l| l.is_object())
            .ok_or("物品缺位置数据，已停止移动")?;
        let x = loc
            .get("x")
            .and_then(Value::as_i64)
            .ok_or("物品位置数据异常，已停止移动")?;
        let y = loc
            .get("y")
            .and_then(Value::as_i64)
            .ok_or("物品位置数据异常，已停止移动")?;
        if x < 0 || y < 0 {
            return Err("物品位置数据异常，已停止移动".into());
        }
        return Ok(TransferPlacement::Grid {
            parent: parent.to_string(),
            slot: slot.to_string(),
            x,
            y,
            rot: is_vertical(loc),
        });
    }
    if let Some((pockets_id, pockets_tpl)) = pockets {
        if parent == pockets_id.as_str() {
            if slot.starts_with("SpecialSlot") {
                if !db.declares_special_slot(pockets_tpl, slot) {
                    return Err("当前口袋模板没有声明这个特殊槽，已停止移动".into());
                }
                return Ok(TransferPlacement::Special {
                    parent: parent.to_string(),
                    slot: slot.to_string(),
                });
            }
            let cells = pocket_cell_names(db_dir, pockets_tpl)?;
            if cells.iter().any(|c| c == slot) {
                return Ok(TransferPlacement::Pocket {
                    parent: parent.to_string(),
                    slot: slot.to_string(),
                });
            }
            return Err("物品所在的口袋格不在当前模板中，已停止移动".into());
        }
    }
    let p_idx = transfer_unique_index(items, parent, "所在容器")?;
    if p_idx == s_idx {
        return Err("物品父子关系异常，已停止移动".into());
    }
    let parent_tpl = items[p_idx]
        .get("_tpl")
        .and_then(Value::as_str)
        .ok_or("所在容器缺少模板，已停止移动")?;
    let parent_props = db
        .entries
        .get(parent_tpl)
        .ok_or("所在容器模板不在当前物品库中，已停止移动")?;
    if parent_props.grids == 0 {
        return Err("只能从仓库、容器网格、普通口袋格或特殊槽里转移物品".into());
    }
    // 精确校验来源网格是模板里头的那一块；mod 胸挂的额外格子没有模板依据，不搬。
    transfer_container_grid(db_dir, parent_tpl, Some(slot))?;
    let loc = item
        .get("location")
        .filter(|l| l.is_object())
        .ok_or("物品缺位置数据，已停止移动")?;
    let x = loc
        .get("x")
        .and_then(Value::as_i64)
        .ok_or("物品位置数据异常，已停止移动")?;
    let y = loc
        .get("y")
        .and_then(Value::as_i64)
        .ok_or("物品位置数据异常，已停止移动")?;
    if x < 0 || y < 0 {
        return Err("物品位置数据异常，已停止移动".into());
    }
    Ok(TransferPlacement::Grid {
        parent: parent.to_string(),
        slot: slot.to_string(),
        x,
        y,
        rot: is_vertical(loc),
    })
}

fn transfer_destination_placement(
    items: &[Value],
    stash_id: &str,
    pockets: Option<&(String, String)>,
    db_dir: &str,
    db: &ItemsDb,
    req: &StashTransferRequest,
) -> Result<TransferPlacement, String> {
    let spec = parse_transfer_destination(&req.destination)?;
    let to = req.to_parent_id.as_str();
    if to.is_empty() {
        return Err("目标父级不能为空".into());
    }
    if to == stash_id {
        return match spec {
            TransferDestSpec::Grid {
                slot: None,
                x,
                y,
                rot,
            } => Ok(TransferPlacement::Grid {
                parent: stash_id.to_string(),
                slot: "hideout".to_string(),
                x,
                y,
                rot,
            }),
            TransferDestSpec::Grid { slot: Some(_), .. } => {
                Err("仓库顶层网格不接受 slotId，请省略它并传 x、y、rot".into())
            }
            TransferDestSpec::Slot(_) => {
                Err("口袋或特殊槽必须用其父级编号和 slotId，不能直接挂到仓库根".into())
            }
        };
    }
    if let Some((pockets_id, pockets_tpl)) = pockets {
        if to == pockets_id.as_str() {
            let TransferDestSpec::Slot(slot) = spec else {
                return Err("口袋与特殊槽只接受 slotId，不接受网格坐标".into());
            };
            if slot.starts_with("SpecialSlot") {
                if !db.declares_special_slot(pockets_tpl, slot) {
                    return Err("当前口袋模板没有声明这个特殊槽".into());
                }
                return Ok(TransferPlacement::Special {
                    parent: pockets_id.clone(),
                    slot: slot.to_string(),
                });
            }
            let cells = pocket_cell_names(db_dir, pockets_tpl)?;
            if cells.iter().any(|c| c == slot) {
                return Ok(TransferPlacement::Pocket {
                    parent: pockets_id.clone(),
                    slot: slot.to_string(),
                });
            }
            return Err("目标不是模板声明的普通口袋格或特殊槽".into());
        }
    }
    let p_idx = transfer_unique_index(items, to, "目标父级物品")?;
    if p_idx == transfer_unique_index(items, &req.item_id, "要移动的物品")? {
        return Err("不能把物品放进它自己".into());
    }
    let tpl = items[p_idx]
        .get("_tpl")
        .and_then(Value::as_str)
        .ok_or("目标父级物品缺少模板")?;
    let props = db
        .entries
        .get(tpl)
        .ok_or("目标父级物品的模板不在当前物品库中，不能作为落点")?;
    if props.grids == 0 {
        return Err("目标不是可放物品的仓库或容器".into());
    }
    match spec {
        TransferDestSpec::Grid {
            slot: Some(slot),
            x,
            y,
            rot,
        } => {
            transfer_container_grid(db_dir, tpl, Some(slot))?;
            Ok(TransferPlacement::Grid {
                parent: to.to_string(),
                slot: slot.to_string(),
                x,
                y,
                rot,
            })
        }
        TransferDestSpec::Grid { slot: None, .. } => {
            Err("落到容器网格必须指定该模板的网格名 slotId".into())
        }
        TransferDestSpec::Slot(_) => {
            Err("普通容器只接受网格落点（slotId、x、y、rot），不接受槽位 id".into())
        }
    }
}

fn transfer_set_str(obj: &mut serde_json::Map<String, Value>, key: &str, want: &str) {
    if obj.get(key).and_then(Value::as_str) != Some(want) {
        obj.insert(key.to_string(), json!(want));
    }
}

/// 只在克隆副本上调用；只改落位所必需的字段，其余（_id/upd/自定义属性）原样保留。
/// 从网格/口袋进入特殊槽时清除 location；离开特殊槽时按普通物品约定补回 location。
fn transfer_write_placement(
    item: &mut Value,
    dest: &TransferPlacement,
) -> Result<(), String> {
    let obj = item.as_object_mut().ok_or("物品结构异常")?;
    match dest {
        TransferPlacement::Grid {
            parent,
            slot,
            x,
            y,
            rot,
        } => {
            transfer_set_str(obj, "parentId", parent);
            transfer_set_str(obj, "slotId", slot);
            let loc = obj
                .entry("location")
                .or_insert_with(|| json!({ "x": 0, "y": 0, "r": "Horizontal" }));
            let was_vertical = is_vertical(loc);
            if let Some(l) = loc.as_object_mut() {
                if l.get("x").and_then(Value::as_i64) != Some(*x) {
                    l.insert("x".into(), json!(x));
                }
                if l.get("y").and_then(Value::as_i64) != Some(*y) {
                    l.insert("y".into(), json!(y));
                }
            } else {
                return Err("物品位置数据异常，已停止移动".into());
            }
            if was_vertical != *rot {
                set_vertical(loc, *rot);
            }
        }
        TransferPlacement::Pocket { parent, slot } => {
            transfer_set_str(obj, "parentId", parent);
            transfer_set_str(obj, "slotId", slot);
            let loc = obj
                .entry("location")
                .or_insert_with(|| json!({ "x": 0, "y": 0, "r": "Horizontal" }));
            let was_vertical = is_vertical(loc);
            if let Some(l) = loc.as_object_mut() {
                if l.get("x").and_then(Value::as_i64) != Some(0) {
                    l.insert("x".into(), json!(0));
                }
                if l.get("y").and_then(Value::as_i64) != Some(0) {
                    l.insert("y".into(), json!(0));
                }
            } else {
                return Err("物品位置数据异常，已停止移动".into());
            }
            if was_vertical {
                set_vertical(loc, false);
            }
        }
        TransferPlacement::Special { parent, slot } => {
            transfer_set_str(obj, "parentId", parent);
            transfer_set_str(obj, "slotId", slot);
            // SPT 的特殊槽物品没有网格位置；保留一个旧 location 反而会被客户端当成网格件。
            obj.remove("location");
        }
    }
    Ok(())
}

struct TransferPlan {
    dest: TransferPlacement,
    displaced: Option<(String, TransferPlacement)>,
}

/// PMC 单件物品跨父级转移/互换（仓库顶层、容器网格、普通口袋格、模板特殊槽）。
///
/// 全流程先在克隆副本上校验并生成计划：资格、精确网格名、越界、占位、
/// 目标与来源/换回件的资格、祖先环全部通过后才改两件已知物品的落位字段。
/// 不增删物品、不合并堆叠、不改 upd/自定义数据。任何失败原 `raw` 不变。
pub(crate) fn transfer_stash_item(
    raw: &mut Value,
    stash_id: &str,
    req: &StashTransferRequest,
    db_dir: &str,
    db: &ItemsDb,
) -> Result<(), String> {
    if stash_id.is_empty() {
        return Err("仓库容器缺失".into());
    }
    if req.item_id.is_empty() {
        return Err("要移动的物品编号为空".into());
    }
    if req.from_parent_id.is_empty() {
        return Err("来源父级不能为空".into());
    }
    let mut next = raw.clone();
    let plan = {
        let items = next
            .pointer("/characters/pmc/Inventory/items")
            .and_then(Value::as_array)
            .ok_or("Inventory.items 缺失")?;
        let s_idx = transfer_unique_index(items, &req.item_id, "要移动的物品")?;
        let stash_idx = transfer_unique_index(items, stash_id, "仓库容器")?;
        let stash_tpl = items[stash_idx]
            .get("_tpl")
            .and_then(Value::as_str)
            .ok_or("仓库容器缺失")?;
        let pockets = pockets_of(&next);
        let s_item = &items[s_idx];
        let s_tpl = s_item
            .get("_tpl")
            .and_then(Value::as_str)
            .ok_or("物品缺模板")?;
        let s_props = transfer_props(db, s_tpl)?;
        let src = transfer_source_placement(
            items,
            stash_id,
            pockets.as_ref(),
            db_dir,
            db,
            s_idx,
        )?;
        let actual_from = s_item
            .get("parentId")
            .and_then(Value::as_str)
            .ok_or("这件物品没有父级，已停止移动")?;
        if actual_from != req.from_parent_id {
            return Err("来源位置已经变化，请刷新后重试".into());
        }
        reject_assembled_non_container(s_item, s_props, items)?;
        let dest = transfer_destination_placement(
            items,
            stash_id,
            pockets.as_ref(),
            db_dir,
            db,
            req,
        )?;
        if transfer_is_descendant_or_self(items, &req.to_parent_id, &req.item_id)? {
            return Err("不能把物品移进它自己或自己的后代容器".into());
        }
        check_transfer_target(db, pockets.as_ref(), &dest, s_tpl, s_props)?;
        match &src {
            TransferPlacement::Pocket { parent, slot }
            | TransferPlacement::Special { parent, slot } => {
                if !transfer_slot_occupants(items, parent, slot, &[req.item_id.as_str()])?
                    .is_empty()
                {
                    return Err("来源槽位里不止一件物品，已停止移动".into());
                }
            }
            TransferPlacement::Grid { .. } => {}
        }

        // 目标格至多有一件占位物品；有则整件互换，绝不做堆叠合并或拆分。
        let mut displaced: Option<(String, bool)> = None;
        match &dest {
            TransferPlacement::Grid {
                parent,
                slot,
                x,
                y,
                rot,
            } => {
                let (rows, cols) = transfer_grid_bounds(
                    &next, items, stash_id, stash_tpl, db_dir, db, parent, slot,
                )?;
                let (w, h) = transfer_footprint(s_props, *rot);
                if *x < 0 || *y < 0 || *x + w > cols || *y + h > rows {
                    return Err("落点超出仓库范围".into());
                }
                let occ = transfer_grid_occupants(
                    items,
                    db,
                    parent,
                    slot,
                    &[req.item_id.as_str()],
                )?;
                let mut hit: Option<&TransferOcc> = None;
                for o in &occ {
                    if transfer_rect_overlap((*x, *y, w, h), (o.x, o.y, o.w, o.h)) {
                        if hit.is_some() {
                            return Err("目标位置与多件物品重叠，已停止移动".into());
                        }
                        hit = Some(o);
                    }
                }
                if let Some(b) = hit {
                    displaced = Some((b.id.clone(), b.rot));
                }
            }
            TransferPlacement::Pocket { parent, slot }
            | TransferPlacement::Special { parent, slot } => {
                let occ = transfer_slot_occupants(
                    items,
                    parent,
                    slot,
                    &[req.item_id.as_str()],
                )?;
                match occ.as_slice() {
                    [] => {}
                    [b] => displaced = Some((b.clone(), false)),
                    _ => return Err("目标槽位里有多件物品，已停止移动".into()),
                }
            }
        }

        let mut plan = TransferPlan {
            dest: dest.clone(),
            displaced: None,
        };
        if let Some((b_id, b_old_rot)) = displaced {
            let b_idx = transfer_unique_index(items, &b_id, "目标格位里的物品")?;
            let b_item = &items[b_idx];
            let b_tpl = b_item
                .get("_tpl")
                .and_then(Value::as_str)
                .ok_or("目标格位里的物品缺少模板")?;
            let b_props = transfer_props(db, b_tpl)?;
            reject_assembled_non_container(b_item, b_props, items)?;
            // 例如把背包里的物品拖到背包本身占的仓库格：等于把容器塞进自己。
            if transfer_is_descendant_or_self(items, &req.item_id, &b_id)? {
                return Err("不能把包含该物品的容器与它互换，已停止移动".into());
            }
            // B 保持自己的朝向；只有它原来在网格里才沿用竖放标记。
            let b_dest = match &src {
                TransferPlacement::Grid {
                    parent, slot, x, y, ..
                } => TransferPlacement::Grid {
                    parent: parent.clone(),
                    slot: slot.clone(),
                    x: *x,
                    y: *y,
                    rot: b_old_rot,
                },
                TransferPlacement::Pocket { parent, slot } => TransferPlacement::Pocket {
                    parent: parent.clone(),
                    slot: slot.clone(),
                },
                TransferPlacement::Special { parent, slot } => TransferPlacement::Special {
                    parent: parent.clone(),
                    slot: slot.clone(),
                },
            };
            check_transfer_target(db, pockets.as_ref(), &b_dest, b_tpl, b_props)?;
            match &b_dest {
                TransferPlacement::Grid {
                    parent,
                    slot,
                    x,
                    y,
                    rot,
                } => {
                    let (rows, cols) = transfer_grid_bounds(
                        &next, items, stash_id, stash_tpl, db_dir, db, parent, slot,
                    )?;
                    let (bw, bh) = transfer_footprint(b_props, *rot);
                    if *x < 0 || *y < 0 || *x + bw > cols || *y + bh > rows {
                        return Err("原格位放不下换回的物品，已停止移动".into());
                    }
                    let occ = transfer_grid_occupants(
                        items,
                        db,
                        parent,
                        slot,
                        &[req.item_id.as_str(), b_id.as_str()],
                    )?;
                    if occ
                        .iter()
                        .any(|o| transfer_rect_overlap((*x, *y, bw, bh), (o.x, o.y, o.w, o.h)))
                    {
                        return Err("原格位放不下换回的物品，已停止移动".into());
                    }
                    if let TransferPlacement::Grid {
                        parent: sp,
                        slot: ss,
                        x: sx,
                        y: sy,
                        rot: srot,
                    } = &plan.dest
                    {
                        if sp == parent && ss == slot {
                            let (sw, sh) = transfer_footprint(s_props, *srot);
                            if transfer_rect_overlap(
                                (*x, *y, bw, bh),
                                (*sx, *sy, sw, sh),
                            ) {
                                return Err("互换后两件物品会重叠，已停止移动".into());
                            }
                        }
                    }
                }
                TransferPlacement::Pocket { parent, slot }
                | TransferPlacement::Special { parent, slot } => {
                    let remain = transfer_slot_occupants(
                        items,
                        parent,
                        slot,
                        &[req.item_id.as_str(), b_id.as_str()],
                    )?;
                    if !remain.is_empty() {
                        return Err("来源槽位放不下换回的物品，已停止移动".into());
                    }
                }
            }
            plan.displaced = Some((b_id, b_dest));
        }
        plan
    };

    // 至此所有校验已通过；只改克隆副本里两件已知物品的落位字段，再一次性提交。
    let items = next
        .pointer_mut("/characters/pmc/Inventory/items")
        .and_then(Value::as_array_mut)
        .ok_or("Inventory.items 缺失")?;
    let s_idx = transfer_unique_index(items, &req.item_id, "要移动的物品")?;
    transfer_write_placement(&mut items[s_idx], &plan.dest)?;
    if let Some((b_id, b_dest)) = &plan.displaced {
        let b_idx = transfer_unique_index(items, b_id, "目标格位里的物品")?;
        transfer_write_placement(&mut items[b_idx], b_dest)?;
    }
    *raw = next;
    Ok(())
}

/// 物品是否竖放：真实存档里 `location.r` 是字符串 `"Vertical"` / `"Horizontal"`，
/// 旧代码按布尔读写，导致 ① 竖放物品在放置引擎里被当成横放（占位算错）
/// ② 旋转后把 `"r": true` 写进档里，与游戏约定不一致。两种写法都认。
pub(crate) fn is_vertical(loc: &Value) -> bool {
    match loc.get("r") {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => s.eq_ignore_ascii_case("vertical"),
        _ => false,
    }
}

/// 按存档已有写法落 `r`：字符串就用 `"Vertical"` / `"Horizontal"`，布尔就写 bool，
/// 原来没有 r 的一律写字符串（与真实存档一致）。
pub(crate) fn set_vertical(loc: &mut Value, vertical: bool) {
    let Some(obj) = loc.as_object_mut() else {
        return;
    };
    match obj.get("r") {
        Some(Value::Bool(_)) => {
            obj.insert("r".into(), json!(vertical));
        }
        _ => {
            obj.insert(
                "r".into(),
                json!(if vertical { "Vertical" } else { "Horizontal" }),
            );
        }
    }
}

pub(crate) fn find_free_slot(
    raw: &Value,
    stash_id: &str,
    tpl: &str,
    db_dir: &str,
    db: &ItemsDb,
) -> Result<(i64, i64, bool), String> {
    let props = db
        .entries
        .get(tpl)
        .ok_or_else(|| format!("未知物品模板: {}", tpl))?;
    let (w, h) = (props.width.max(1), props.height.max(1));

    let items_arr = raw
        .pointer("/characters/pmc/Inventory/items")
        .and_then(|v| v.as_array())
        .ok_or("Inventory.items 缺失")?;
    let stash_item = items_arr
        .iter()
        .find(|it| it.get("_id").and_then(|v| v.as_str()) == Some(stash_id))
        .ok_or("仓库容器缺失")?;
    let stash_tpl = stash_item
        .get("_tpl")
        .and_then(|v| v.as_str())
        .ok_or("仓库容器缺模板")?;
    let (rows, cols) = stash_grid_size(db_dir, stash_tpl)?;
    let bonus = raw
        .pointer("/characters/pmc")
        .map(stash_rows_bonus)
        .unwrap_or(0);

    let rows_total = (rows + bonus).max(h);
    let cols_total = cols.max(w);
    // 占位网格
    let mut occ = vec![vec![false; cols_total as usize]; rows_total as usize];
    for it in items_arr.iter() {
        if it.get("parentId").and_then(|v| v.as_str()) != Some(stash_id) {
            continue;
        }
        let (Some(loc), Some(itpl)) = (
            it.get("location"),
            it.get("_tpl").and_then(|v| v.as_str()),
        ) else {
            continue;
        };
        let (Some(x), Some(y)) = (
            loc.get("x").and_then(|v| v.as_f64()),
            loc.get("y").and_then(|v| v.as_f64()),
        ) else {
            continue;
        };
        let r = is_vertical(loc);
        let (iw, ih) = db
            .entries
            .get(itpl)
            .map(|p| {
                if r {
                    (p.height, p.width)
                } else {
                    (p.width, p.height)
                }
            })
            .unwrap_or((1, 1));
        for yy in y as usize..((y as i64 + ih).min(rows_total) as usize) {
            for xx in x as usize..((x as i64 + iw).min(cols_total) as usize) {
                occ[yy][xx] = true;
            }
        }
    }

    // 行优先扫描找空位：先横放 (w×h)，再竖放 (h×w, r=1)
    let fits = |oy: i64, ox: i64, iw: i64, ih: i64| -> bool {
        oy >= 0
            && ox >= 0
            && oy + ih <= rows_total
            && ox + iw <= cols_total
            && ((oy as usize)..((oy + ih) as usize))
                .all(|yy| ((ox as usize)..((ox + iw) as usize)).all(|xx| !occ[yy][xx]))
    };
    (0..rows_total - h + 1)
        .flat_map(|y| (0..cols_total - w + 1).map(move |x| (y, x)))
        .find_map(|(y, x)| fits(y, x, w, h).then_some((x, y, false)))
        .or_else(|| {
            (0..rows_total - w + 1)
                .flat_map(|y| (0..cols_total - h + 1).map(move |x| (y, x)))
                .find_map(|(y, x)| fits(y, x, h, w).then_some((x, y, true)))
        })
        .ok_or("仓库已满，没有空位放置该物品".to_string())
}

/// 口袋容器：(物品 id, 模板 tpl)。即 equipment 下 `slotId == "Pockets"` 的那件。
pub(crate) fn pockets_of(raw: &Value) -> Option<(String, String)> {
    let equip = raw
        .pointer("/characters/pmc/Inventory/equipment")
        .and_then(Value::as_str)?;
    let items = raw
        .pointer("/characters/pmc/Inventory/items")
        .and_then(Value::as_array)?;
    let it = items.iter().find(|i| {
        i.get("parentId").and_then(Value::as_str) == Some(equip)
            && i.get("slotId").and_then(Value::as_str) == Some("Pockets")
    })?;
    Some((
        it.get("_id")?.as_str()?.to_string(),
        it.get("_tpl")?.as_str()?.to_string(),
    ))
}

/// 口袋格名：口袋模板 `Grids` 逐个 1×1，按 SPT 存盘约定命名 `pocket1..pocketN`
/// （真实档里口袋物品的 `slotId` 正是 `pocket1` / `pocket4`）。
pub(crate) fn pocket_cell_names(db_dir: &str, pockets_tpl: &str) -> Result<Vec<String>, String> {
    let txt = crate::db::raw_text(db_dir)
        .map_err(|e| e.to_string())?;
    let v: Value = serde_json::from_str(&txt).map_err(|e| e.to_string())?;
    let grids = v
        .get(pockets_tpl)
        .and_then(|t| t.pointer("/_props/Grids"))
        .and_then(|g| g.as_array())
        .ok_or("口袋模板没有网格")?;
    Ok((0..grids.len()).map(|i| format!("pocket{}", i + 1)).collect())
}

/// 往口袋放一件物品：占第一个空格；口袋格是 1×1，只接受 1×1 物品，满了报错不静默丢弃
pub(crate) fn add_item_to_pockets(
    raw: &mut Value,
    pocket_id: &str,
    tpl: &str,
    db_dir: &str,
    db: &ItemsDb,
    seq: u32,
) -> Result<(), String> {
    let props = db
        .entries
        .get(tpl)
        .ok_or_else(|| format!("未知物品模板: {}", tpl))?;
    if props.width.max(1) != 1 || props.height.max(1) != 1 {
        return Err("这件物品占多个格，口袋放不进去".into());
    }
    let (_, pockets_tpl) = pockets_of(raw).ok_or("当前档案没有口袋")?;
    let cells = pocket_cell_names(db_dir, &pockets_tpl)?;
    let used: Vec<String> = raw
        .pointer("/characters/pmc/Inventory/items")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter(|i| i.get("parentId").and_then(Value::as_str) == Some(pocket_id))
                .filter_map(|i| i.get("slotId").and_then(Value::as_str).map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let free = cells
        .iter()
        .find(|c| !used.contains(c))
        .cloned()
        .ok_or("四个口袋都装满了")?;
    let stack_max = props.stack_max.max(1);
    let items = raw
        .pointer_mut("/characters/pmc/Inventory/items")
        .and_then(|v| v.as_array_mut())
        .ok_or("Inventory.items 缺失")?;
    let mut new_it = json!({
        "_id": new_item_id(seq.wrapping_add(items.len() as u32)),
        "_tpl": tpl,
        "parentId": pocket_id,
        "slotId": free,
        "location": { "x": 0, "y": 0, "r": "Horizontal" }
    });
    if stack_max > 1 {
        new_it["upd"] = json!({ "StackObjectsCount": 1 });
    }
    let new_id = new_it
        .get("_id")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    items.push(new_it);
    // 1×1 的防弹插板 / 弹匣 / 弹药包同样要补子件（口袋目标没有开关，按装满处理）
    push_slot_children(items, &new_id, tpl, db, seq, SLOT_DEPTH);
    if let Some((ammo_tpl, ammo_max)) = &props.cartridge {
        push_cartridges(items, &new_id, ammo_tpl, *ammo_max, db, seq);
    }
    Ok(())
}

/// 口袋内换位：目标格空着就挪过去，有物品就两者换格（只换 slotId / location）
pub(crate) fn move_in_pocket(
    raw: &mut Value,
    pocket_id: &str,
    id: &str,
    slot: &str,
    db_dir: &str,
) -> Result<(), String> {
    let (_, pockets_tpl) = pockets_of(raw).ok_or("当前档案没有口袋")?;
    let cells = pocket_cell_names(db_dir, &pockets_tpl)?;
    if !cells.iter().any(|c| c == slot) {
        return Err("没有这个口袋格".into());
    }
    let items = raw
        .pointer_mut("/characters/pmc/Inventory/items")
        .and_then(|v| v.as_array_mut())
        .ok_or("Inventory.items 缺失")?;
    let in_pocket = |it: &Value| it.get("parentId").and_then(Value::as_str) == Some(pocket_id);
    let from = items
        .iter()
        .position(|i| in_pocket(i) && i.get("_id").and_then(Value::as_str) == Some(id))
        .ok_or("物品不在口袋里")?;
    let src_slot = items[from]
        .get("slotId")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if !cells.iter().any(|c| c == &src_slot) {
        return Err("只有普通口袋格里的物品可以在口袋内换位".into());
    }
    if src_slot == slot {
        return Ok(());
    }
    let to = items.iter().position(|i| {
        in_pocket(i) && i.get("slotId").and_then(Value::as_str) == Some(slot)
    });
    match to {
        Some(to) => {
            items[to]["slotId"] = json!(src_slot);
            items[from]["slotId"] = json!(slot);
        }
        None => {
            items[from]["slotId"] = json!(slot);
            items[from]["location"] = json!({ "x": 0, "y": 0, "r": "Horizontal" });
        }
    }
    Ok(())
}

/// 口袋取出到仓库：走仓库放置引擎定位，取出后 parentId=仓库、slotId=hideout
pub(crate) fn pocket_take_out(
    raw: &mut Value,
    stash_id: &str,
    pocket_id: &str,
    id: &str,
    db_dir: &str,
    db: &ItemsDb,
) -> Result<(), String> {
    let source_slot = raw
        .pointer("/characters/pmc/Inventory/items")
        .and_then(Value::as_array)
        .and_then(|arr| {
            arr.iter()
                .find(|i| {
                    i.get("parentId").and_then(Value::as_str) == Some(pocket_id)
                        && i.get("_id").and_then(Value::as_str) == Some(id)
                })
                .and_then(|i| i.get("slotId").and_then(Value::as_str))
        })
        .unwrap_or("")
        .to_string();
    if !is_pocket_cell_slot(&source_slot) {
        return Err("特殊槽物品不能在普通口袋操作中取出".into());
    }
    let tpl = raw
        .pointer("/characters/pmc/Inventory/items")
        .and_then(Value::as_array)
        .and_then(|arr| {
            arr.iter().find(|i| {
                i.get("parentId").and_then(Value::as_str) == Some(pocket_id)
                    && i.get("_id").and_then(Value::as_str) == Some(id)
            })
        })
        .and_then(|i| i.get("_tpl").and_then(Value::as_str))
        .ok_or("物品不在口袋里")?
        .to_string();
    let (x, y, rot) = find_free_slot(raw, stash_id, &tpl, db_dir, db)?;
    let items = raw
        .pointer_mut("/characters/pmc/Inventory/items")
        .and_then(|v| v.as_array_mut())
        .ok_or("Inventory.items 缺失")?;
    let it = items
        .iter_mut()
        .find(|i| {
            i.get("_id").and_then(Value::as_str) == Some(id)
                && i.get("parentId").and_then(Value::as_str) == Some(pocket_id)
                && i.get("slotId").and_then(Value::as_str).is_some_and(is_pocket_cell_slot)
        })
        .ok_or("找不到要取出的物品")?;
    it["parentId"] = json!(stash_id);
    it["slotId"] = json!("hideout");
    it["location"] = json!({
        "x": x,
        "y": y,
        "r": if rot { "Vertical" } else { "Horizontal" }
    });
    Ok(())
}

/// 特殊槽换位（PMC 入口）：只改 `slotId`（空槽→直接挪，占用→两件互换）。
/// 双方都必须属于口袋容器的 SpecialSlot*，目标槽必须由容器模板声明；
/// 物品是否可进某个槽完全按模板过滤器（含父级 Node）在写入前校验。
pub(crate) fn move_in_special_slot(
    raw: &mut Value,
    pockets_id: &str,
    id: &str,
    slot: &str,
    db: &ItemsDb,
) -> Result<(), String> {
    move_in_special_slot_at(
        raw,
        "/characters/pmc/Inventory/items",
        pockets_id,
        id,
        slot,
        db,
    )
}

/// 特殊槽换位：由调用方明确指定角色库存路径（PMC 或 Scav），规则完全一致。
pub(crate) fn move_in_special_slot_at(
    raw: &mut Value,
    items_ptr: &str,
    pockets_id: &str,
    id: &str,
    slot: &str,
    db: &ItemsDb,
) -> Result<(), String> {
    let items_ref = raw
        .pointer(items_ptr)
        .and_then(Value::as_array)
        .ok_or("Inventory.items 缺失")?;
    let container_tpl = items_ref
        .iter()
        .find(|it| it.get("_id").and_then(Value::as_str) == Some(pockets_id))
        .and_then(|it| it.get("_tpl").and_then(Value::as_str))
        .ok_or("口袋容器缺少模板编号")?;
    if !slot.starts_with("SpecialSlot") || !db.declares_special_slot(container_tpl, slot) {
        return Err("没有这个特殊槽".into());
    }
    let owned: Vec<usize> = items_ref
        .iter()
        .enumerate()
        .filter(|(_, it)| {
            it.get("parentId").and_then(Value::as_str) == Some(pockets_id)
                && it.get("_id").and_then(Value::as_str) == Some(id)
        })
        .map(|(i, _)| i)
        .collect();
    if owned.is_empty() {
        return Err("物品不在特殊槽里".into());
    }
    if owned.len() > 1 {
        return Err("该物品编号重复，已停止移动以免改错".into());
    }
    let si = owned[0];
    let src = &items_ref[si];
    let src_slot = src
        .get("slotId")
        .and_then(Value::as_str)
        .ok_or("物品缺少槽位")?
        .to_string();
    if !src_slot.starts_with("SpecialSlot") {
        return Err("只有特殊槽里的物品可以在这里换位".into());
    }
    let tpl = src
        .get("_tpl")
        .and_then(Value::as_str)
        .ok_or("物品缺少模板编号")?;
    if db.special_slot_protected(tpl) {
        return Err("该物品与任务或剧情绑定，不能在槽位间移动".into());
    }
    if src_slot == slot {
        return Ok(());
    }
    // 同一槽位若有多件（脏档）不能判断换谁，直接拒绝而不是静默覆盖。
    let occupants: Vec<usize> = items_ref
        .iter()
        .enumerate()
        .filter(|(_, it)| {
            it.get("parentId").and_then(Value::as_str) == Some(pockets_id)
                && it.get("slotId").and_then(Value::as_str) == Some(slot)
        })
        .map(|(i, _)| i)
        .collect();
    if occupants.len() > 1 {
        return Err("目标槽位数据异常，已停止移动".into());
    }
    let target = occupants.first().copied();
    if let Some(ti) = target {
        let target_tpl = items_ref[ti]
            .get("_tpl")
            .and_then(Value::as_str)
            .ok_or("目标槽物品缺少模板编号")?;
        if db.special_slot_protected(target_tpl) {
            return Err("目标槽物品与任务或剧情绑定，不能移动".into());
        }
        if !db.special_slot_allows(container_tpl, &src_slot, target_tpl) {
            return Err("目标槽物品不能放入当前槽位，无法互换".into());
        }
    }
    if !db.special_slot_allows(container_tpl, slot, tpl) {
        return Err("该物品不符合目标特殊槽的规则".into());
    }

    let items = raw
        .pointer_mut(items_ptr)
        .and_then(Value::as_array_mut)
        .ok_or("Inventory.items 缺失")?;
    match target {
        Some(ti) => {
            let old_src = items[si]["slotId"].clone();
            let old_tgt = items[ti]["slotId"].clone();
            items[si]["slotId"] = old_tgt;
            items[ti]["slotId"] = old_src;
        }
        None => items[si]["slotId"] = json!(slot),
    }
    Ok(())
}

/// 把预设物品树整树复制进仓库：根走放置引擎，零件挂根下原 slotId（无 location），
/// 全部物品 id 重映射避免与档案冲突（10 屏 / 12 屏「加入仓库」共用）
pub(crate) fn place_build_tree(
    raw: &mut Value,
    stash_id: &str,
    root_id: &str,
    pitems: &[Value],
    db_dir: &str,
    db: &ItemsDb,
    seq: u32,
) -> Result<(), String> {
    let root_tpl = pitems
        .iter()
        .find(|it| it.get("_id").and_then(|x| x.as_str()) == Some(root_id))
        .and_then(|it| it.get("_tpl").and_then(|x| x.as_str()))
        .ok_or("预设缺根模板")?
        .to_string();

    let (place_x, place_y, rotated) = find_free_slot(raw, stash_id, &root_tpl, db_dir, db)?;

    // id 重映射
    let mut id_map: HashMap<String, String> = HashMap::new();
    let mut nseq = seq;
    for it in pitems {
        if let Some(old) = it.get("_id").and_then(|x| x.as_str()) {
            nseq = nseq.wrapping_add(1);
            id_map.insert(old.to_string(), new_item_id(nseq));
        }
    }

    let items = raw
        .pointer_mut("/characters/pmc/Inventory/items")
        .and_then(|v| v.as_array_mut())
        .ok_or("Inventory.items 缺失")?;
    for it in pitems {
        let Some(old_id) = it.get("_id").and_then(|x| x.as_str()) else {
            continue;
        };
        let Some(new_id) = id_map.get(old_id) else {
            continue;
        };
        let tpl = it.get("_tpl").and_then(|x| x.as_str()).unwrap_or("");
        let is_root = old_id == root_id;
        let new_parent = it
            .get("parentId")
            .and_then(|x| x.as_str())
            .and_then(|p| id_map.get(p).cloned())
            .unwrap_or_else(|| stash_id.to_string());
        let mut obj = json!({
            "_id": new_id,
            "_tpl": tpl,
            "parentId": new_parent,
            "slotId": it.get("slotId").and_then(|x| x.as_str()).unwrap_or(if is_root { "hideout" } else { "" })
        });
        if is_root {
            obj["slotId"] = json!("hideout");
            obj["location"] = json!({ "x": place_x, "y": place_y, "r": if rotated { "Vertical" } else { "Horizontal" } });
        }
        items.push(obj);
    }
    Ok(())
}

/// 把全局武器预设整树复制进仓库（薄壳：读 globals 取根与物品表后调 place_build_tree）
pub(crate) fn add_build_to_stash(
    raw: &mut Value,
    stash_id: &str,
    preset_id: &str,
    db_dir: &str,
    db: &ItemsDb,
    seq: u32,
) -> Result<(), String> {
    let txt = fs::read_to_string(Path::new(db_dir).join("globals.json"))
        .map_err(|e| e.to_string())?;
    let v: Value = serde_json::from_str(&txt).map_err(|e| e.to_string())?;
    // 全局武器预设库在 globals 顶层（4.1.6）；条目字段以下划线开头：
    // `_parent` = 根物品 id、`_items` = 物品表（参考 ServerClasses/ItemPreset.cs 的 JsonProperty 映射）
    let preset = crate::character::item_presets(&v)
        .and_then(|p| p.get(preset_id))
        .ok_or("查无该预设")?;
    let Some(root_id) = preset
        .get("_parent")
        .or_else(|| preset.get("root"))
        .and_then(|r| r.as_str())
    else {
        return Err("预设缺根物品".to_string());
    };
    let pitems = preset
        .get("_items")
        .or_else(|| preset.get("items"))
        .and_then(|i| i.as_array())
        .ok_or("预设缺物品表")?;
    place_build_tree(raw, stash_id, root_id, pitems, db_dir, db, seq)
}

/// 仓库网格尺寸：stash 模板 Grids[0]._props 的 cellsV（行）/ cellsH（列），
/// 从 items.json 原始条目回读（ItemsDb 只存了计数，不存格径）。
/// 键名大小写随版本变动：4.1 起为小写 `cellsV/cellsH`，4.0 及更早为大写 `CellsV/CellsH`；
/// 双代键名读取由 `adapter::item_grid` 统一提供。
pub(crate) fn stash_grid_size(db_dir: &str, stash_tpl: &str) -> Result<(i64, i64), String> {
    let txt = crate::db::raw_text(db_dir)
    .map_err(|e| e.to_string())?;
    let v: Value = serde_json::from_str(&txt).map_err(|e| e.to_string())?;
    // 真实 items.json 是字典：{ tpl -> TarkovItem }
    let stash = v
        .get(stash_tpl)
        .ok_or("仓库模板不在物品库")?;
    let g = stash
        .pointer("/_props/Grids/0/_props")
        .ok_or("仓库模板无网格")?;
    Ok(crate::adapter::item_grid::grid_rows_cols(g))
}

/// 读某个容器模板第 `idx` 块网格的 (行, 列)。
/// 胸挂这类多网格容器一格一块，仓库/箱子通常只有一块（idx=0）。
fn grid_at(db_dir: &str, tpl: &str, idx: usize) -> Result<(i64, i64), String> {
    let txt = crate::db::raw_text(db_dir)
        .map_err(|e| e.to_string())?;
    let v: Value = serde_json::from_str(&txt).map_err(|e| e.to_string())?;
    let grids = v
        .get(tpl)
        .and_then(|it| it.pointer("/_props/Grids"))
        .and_then(|g| g.as_array())
        .ok_or("这个容器没有格子")?;
    let g = grids
        .get(idx)
        .and_then(|g| g.get("_props"))
        .ok_or("这个槽位没有格子")?;
    let (rows, cols) = crate::adapter::item_grid::grid_rows_cols(g);
    if rows <= 0 || cols <= 0 {
        return Err("这个槽位的格子读不出来".into());
    }
    Ok((rows, cols))
}

/// 把存档里的 `slotId` 映射成网格序号：
/// - 箱子/安全箱：`main`（或空）→ 第 0 块
/// - 胸挂：`"1".."12"` → 第 N-1 块
/// - 口袋容器：`pocket1..pocket4` → 第 N-1 块
/// 只有一块网格的容器，任何槽位都退回首块（真实档里 slotId 写法不统一）。
pub(crate) fn slot_grid_index(
    db_dir: &str,
    tpl: &str,
    slot: Option<&str>,
) -> Result<usize, String> {
    let txt = crate::db::raw_text(db_dir)
        .map_err(|e| e.to_string())?;
    let v: Value = serde_json::from_str(&txt).map_err(|e| e.to_string())?;
    let n = v
        .get(tpl)
        .and_then(|it| it.pointer("/_props/Grids"))
        .and_then(|g| g.as_array())
        .map(|g| g.len())
        .unwrap_or(0);
    if n == 0 {
        return Err("这个容器没有格子".into());
    }
    if n == 1 {
        return Ok(0);
    }
    let slot = slot.unwrap_or("");
    // 仓库里的容器自己挂的是 "hideout"，它肚子里的东西挂 "main"；两者都指第一块格子
    if slot.is_empty() || slot.eq_ignore_ascii_case("main") || slot.eq_ignore_ascii_case("hideout") {
        return Ok(0);
    }
    let digits: String = slot
        .chars()
        .filter(|c| c.is_ascii_digit())
        .collect();
    let idx = digits
        .parse::<usize>()
        .ok()
        .and_then(|k| k.checked_sub(1))
        .filter(|k| *k < n)
        .ok_or_else(|| format!("这个槽位（{}）在编辑器里不支持移动", slot))?;
    Ok(idx)
}

/// 打开一个容器：返回它的格子尺寸与里面所有子件（含坐标/旋转/发数）。
/// `slot` 为空时按「第一块网格」返回；多网格容器（胸挂、口袋）必须指定槽位。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BoxView {
    pub id: String,
    pub name: String,
    pub tpl: String,
    pub slot: String,
    pub cols: i64,
    pub rows: i64,
    /// 这个容器一共有几块网格（>1 时前端提示只能看指定槽位）
    pub grids: i64,
    pub items: Vec<StashItemRow>,
}

pub(crate) fn load_box(
    app: &AppHandle,
    id: &str,
    container_id: &str,
    slot: Option<&str>,
) -> Result<BoxView, String> {
    let dir = profiles_dir(app).ok_or("找不到存档目录")?;
    if !is_safe_id(id) {
        return Err("档案名不合法".into());
    }
    let path = Path::new(&dir).join(format!("{}.json", id));
    let raw: Value = serde_json::from_str(&fs::read_to_string(&path).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    let lang = crate::server::data_language(app, Some(&raw));
    let names = locales_table(app, &lang);
    let db = ItemsDb::load(app, names.as_ref());
    let db_dir = database_dir(app).ok_or("找不到数据目录")?;
    let items = raw
        .pointer("/characters/pmc/Inventory/items")
        .and_then(|v| v.as_array())
        .ok_or("Inventory.items 缺失")?;
    let box_item = items
        .iter()
        .find(|it| it.get("_id").and_then(|v| v.as_str()) == Some(container_id))
        .ok_or("找不到这个容器")?;
    let tpl = box_item
        .get("_tpl")
        .and_then(|v| v.as_str())
        .ok_or("容器缺模板")?
        .to_string();
    // 容器**自己**的 slotId（仓库里是 "hideout"）说的是它挂在哪，
    // 不是它肚子里的东西挂在哪（那些恒为 "main"）。所以缺省必须给 "main"，
    // 否则拿 "hideout" 去过滤子件会一件都查不到（2026-12-04 真机踩到）。
    let slot = slot.map(str::to_string).unwrap_or_else(|| "main".to_string());
    let grids = {
        let txt = crate::db::raw_text(&db_dir)
            .map_err(|e| e.to_string())?;
        let v: Value = serde_json::from_str(&txt).map_err(|e| e.to_string())?;
        v.get(&tpl)
            .and_then(|it| it.pointer("/_props/Grids"))
            .and_then(|g| g.as_array())
            .map(|g| g.len() as i64)
            .unwrap_or(0)
    };
    let idx = slot_grid_index(&db_dir, &tpl, Some(&slot))?;
    let (rows, cols) = grid_at(&db_dir, &tpl, idx)?;
    let mut out: Vec<StashItemRow> = items
        .iter()
        .filter(|it| it.get("parentId").and_then(|v| v.as_str()) == Some(container_id))
        .filter(|it| {
            it.get("slotId")
                .and_then(|v| v.as_str())
                .map(|s| s == slot.as_str())
                .unwrap_or(true)
        })
        .filter_map(|it| {
            Some(item_row(
                it.get("_id")?.as_str()?,
                it.get("_tpl")?.as_str()?,
                Some(it),
                &db,
            ))
        })
        .collect();
    // 子件按坐标排序，前端画格子时顺序稳定
    out.sort_by_key(|r| (r.y, r.x));
    Ok(BoxView {
        id: container_id.to_string(),
        name: item_row(
            container_id,
            &tpl,
            Some(box_item),
            &db,
        )
        .name,
        tpl,
        slot,
        cols,
        rows,
        grids,
        items: out,
    })
}

#[cfg(test)]
mod tests {    use super::*;

    #[test]
    fn stash_rows_updates_one_bonus_even_with_legacy_duplicates() {
        let mut raw = json!({"characters": {"pmc": {"Bonuses": [
            {"id": "old-1", "type": "StashRows", "value": 2, "passive": true},
            {"id": "skill", "type": "SkillRate", "value": 5},
            {"id": "old-2", "type": "StashRows", "value": 8, "passive": true}
        ]}}});
        set_stash_rows_bonus(&mut raw, 3).unwrap();
        let list = raw["characters"]["pmc"]["Bonuses"].as_array().unwrap();
        assert_eq!(list.len(), 2, "重复的 StashRows 应收敛为一条");
        assert_eq!(list.iter().filter(|b| b["type"] == "StashRows").count(), 1);
        assert_eq!(list[0]["value"], json!(4), "奇数按官方口径进位为偶数");
        assert_eq!(list[1]["id"], json!("skill"), "其他奖励不得改动");
        assert_eq!(stash_rows_bonus(&raw["characters"]["pmc"]), 4);

        set_stash_rows_bonus(&mut raw, 0).unwrap();
        let list = raw["characters"]["pmc"]["Bonuses"].as_array().unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0]["id"], json!("skill"));

        set_stash_rows_bonus(&mut raw, 2).unwrap();
        let list = raw["characters"]["pmc"]["Bonuses"].as_array().unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list.iter().filter(|b| b["type"] == "StashRows").count(), 1);
        assert_eq!(list.iter().find(|b| b["type"] == "StashRows").unwrap()["id"], json!("fac7b58e9883cd4945a8d5b0"));
    }

    /// 前端发的是 camelCase（`{op:'addBuild', presetId}`），
    /// enum 光加 rename_all 不会重命名字段，必须 rename_all_fields —— 否则报
    /// `missing field 'preset_id'`（v0.2.5 图鉴「加入仓库」事故）。
    #[test]
    fn add_build_op_accepts_camel_case_preset_id() {
        let d: StashSaveData =
            serde_json::from_str(r#"{"ops":[{"op":"addBuild","presetId":"6aeb01f9"}]}"#)
                .expect("camelCase presetId 应能反序列化");
        match d.ops.as_slice() {
            [StashOp::AddBuild { preset_id }] => assert_eq!(preset_id, "6aeb01f9"),
            other => panic!("变体不符: {:?}", other.len()),
        }
    }

    /// 其余变体的字段不受影响
    #[test]
    fn other_ops_still_deserialize() {
        let d: StashSaveData = serde_json::from_str(
            r#"{"ops":[{"op":"addMoney","tpl":"5696686a4bdc2da3298b456a","amount":1000},
                       {"op":"setBonusRows","count":2},
                       {"op":"removeItems","ids":["a"]},
                       {"op":"addItem","tpl":"x"}]}"#,
        )
        .expect("其它 op 应能反序列化");
        assert_eq!(d.ops.len(), 4);
    }

    /// 本机真实库自检（默认忽略）：4.1.6 的 stash 模板键为小写 cellsV/cellsH
    #[test]
    #[ignore = "需要本机 SPT 安装 E:\\EFT"]
    fn real_stash_grid_reads_lowercase_cells() {
        let (rows, cols) = stash_grid_size(
            r"E:\EFT\SPT_Runtime\SPT_Data\database",
            "5811ce772459770e9e5f9532",
        )
        .expect("读取 stash 网格失败");
        assert_eq!((rows, cols), (68, 10), "读到 {}x{}", rows, cols);
    }

    /// 在真实 profiles 目录里挑一个能用的档：优先带武器预设的，其次任意能解析的。
    /// 旧自检写死了 `6ae7b434451bc24b48942228.json`，玩家一删档整条自检就 panic
    /// （2026-12-03 之前一直红着），改成按内容挑档后就不会再跟着存档生死。
    fn real_profile() -> Value {
        let dir = Path::new(r"E:\EFT\SPT_Runtime\user\profiles");
        let mut fallback: Option<Value> = None;
        for e in std::fs::read_dir(dir).expect("读 profiles 目录失败").flatten() {
            let p = e.path();
            if p.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&p) else {
                continue;
            };
            let Ok(v) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            let has_builds = v
                .pointer("/userbuilds/weaponBuilds")
                .and_then(|b| b.as_array())
                .map(|a| !a.is_empty())
                .unwrap_or(false);
            if has_builds {
                return v;
            }
            if fallback.is_none() {
                fallback = Some(v);
            }
        }
        fallback.expect("profiles 目录里没有可解析的存档")
    }

    /// 端到端自检（默认忽略）：把真实档第一个武器预设落到 stash，只在内存里做、不写盘。
    /// 覆盖「加入仓库」整条链路：取 Root/Items → 找空位 → 重编 id → 挂树。
    #[test]
    #[ignore = "需要本机 SPT 存档 E:\\EFT"]
    fn real_weapon_build_lands_in_stash() {
        let db_dir = r"E:\EFT\SPT_Runtime\SPT_Data\database";
        let mut raw = real_profile();

        let build = raw
            .pointer("/userbuilds/weaponBuilds")
            .and_then(|v| v.as_array())
            .and_then(|a| a.first())
            .expect("没有武器预设")
            .clone();
        let root_id = build
            .get("Root")
            .and_then(|v| v.as_str())
            .expect("缺 Root")
            .to_string();
        let pitems: Vec<Value> = build
            .get("Items")
            .and_then(|v| v.as_array())
            .cloned()
            .expect("缺 Items");
        let stash_id = raw
            .pointer("/characters/pmc/Inventory/stash")
            .and_then(|v| v.as_str())
            .expect("缺 stash")
            .to_string();

        let db = ItemsDb::load_from(Path::new(db_dir), None);
        let raw_old_ids: Vec<String> = raw
            .pointer("/characters/pmc/Inventory/items")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|it| it.get("_id").and_then(|v| v.as_str()).map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let before = raw_old_ids.len();

        place_build_tree(&mut raw, &stash_id, &root_id, &pitems, db_dir, &db, 0)
            .expect("落位失败");

        let after_items = raw
            .pointer("/characters/pmc/Inventory/items")
            .and_then(|v| v.as_array())
            .expect("items 缺失");
        assert!(
            after_items.len() >= before + pitems.len(),
            "落位后 items {before} → {}（预设 {} 件）",
            after_items.len(),
            pitems.len()
        );
        let placed = after_items.iter().any(|it| {
            it.get("parentId").and_then(|v| v.as_str()) == Some(stash_id.as_str())
                && it.get("slotId").and_then(|v| v.as_str()) == Some("hideout")
                && it.get("location").is_some()
        });
        assert!(placed, "stash 下没有带坐标的新增根物品");

        // 落位后新根恰好一个；预设里每件物品都应落成一条新记录
        let before_ids: Vec<String> = raw_old_ids.clone();
        let new_root = after_items
            .iter()
            .filter(|it| {
                let id = it.get("_id").and_then(|v| v.as_str()).unwrap_or("");
                it.get("parentId").and_then(|v| v.as_str()) == Some(stash_id.as_str())
                    && it.get("slotId").and_then(|v| v.as_str()) == Some("hideout")
                    && !before_ids.iter().any(|b| b == id)
            })
            .count();
        assert_eq!(new_root, 1, "一次加入应只有一个新根，实际 {new_root}");
    }

    /// 端到端自检（默认忽略）：从**全局预设库**（globals 顶层 ItemPresets，_parent/_items 形态）
    /// 取一条落到 stash。此前读 config.ItemPresets + root/items 全取不到 → 图鉴「加入仓库」必失败。
    #[test]
    #[ignore = "需要本机 SPT 存档 E:\\EFT"]
    fn real_global_preset_lands_in_stash() {
        let db_dir = r"E:\EFT\SPT_Runtime\SPT_Data\database";
        let mut raw = real_profile();

        let gtxt = std::fs::read_to_string(Path::new(db_dir).join("globals.json")).unwrap();
        let g: Value = serde_json::from_str(&gtxt).unwrap();
        let presets = crate::character::item_presets(&g).expect("全局预设库未解析");
        // 挑一条能落位的：根模板必须在物品库里有格径（这里直接用第一条 AK-74N）
        let (pid, _) = presets
            .iter()
            .find(|(_, p)| p.get("_name").and_then(|v| v.as_str()) == Some("AK-74N"))
            .expect("全局预设里没有 AK-74N");

        let stash_id = raw
            .pointer("/characters/pmc/Inventory/stash")
            .and_then(|v| v.as_str())
            .expect("缺 stash")
            .to_string();
        let db = ItemsDb::load_from(Path::new(db_dir), None);
        let before = raw
            .pointer("/characters/pmc/Inventory/items")
            .and_then(|v| v.as_array())
            .map(|a| a.len())
            .unwrap_or(0);

        add_build_to_stash(&mut raw, &stash_id, pid, db_dir, &db, 0)
            .expect("全局预设入库失败");

        let after = raw
            .pointer("/characters/pmc/Inventory/items")
            .and_then(|v| v.as_array())
            .expect("items 缺失");
        assert!(after.len() > before, "落位后物品数没有增加");
        let placed = after.iter().any(|it| {
            it.get("parentId").and_then(|v| v.as_str()) == Some(stash_id.as_str())
                && it.get("slotId").and_then(|v| v.as_str()) == Some("hideout")
                && it.get("location").is_some()
        });
        assert!(placed, "stash 下没有带坐标的新增根物品");
    }

    /// 货币必须能从容器内部算到：玩家常把钱放进钱箱（59fb016586f7746d0d4b423a）。
    #[test]
    fn sum_money_counts_stacks_inside_containers() {
        let items: Vec<Value> = serde_json::from_str(
            r#"[
              {"_id":"cash1","_tpl":"59fb016586f7746d0d4b423a","parentId":"STASH","slotId":"hideout"},
              {"_id":"m1","_tpl":"5449016a4bdc2d6f028b456f","parentId":"cash1","slotId":"main","upd":{"StackObjectsCount":1000000}},
              {"_id":"m2","_tpl":"5449016a4bdc2d6f028b456f","parentId":"cash1","slotId":"main","upd":{"StackObjectsCount":706323}},
              {"_id":"m3","_tpl":"5449016a4bdc2d6f028b456f","parentId":"STASH","slotId":"hideout","upd":{"StackObjectsCount":5000}},
              {"_id":"d1","_tpl":"5696686a4bdc2da3298b456a","parentId":"cash1","slotId":"main","upd":{"StackObjectsCount":935}}
            ]"#,
        )
        .unwrap();
        assert_eq!(sum_money(&items, RUBLE_TPL), 1_711_323);
        assert_eq!(sum_money(&items, DOLLAR_TPL), 935);
        assert_eq!(sum_money(&items, EURO_TPL), 0);
    }

    /// 本机真实档自检（默认忽略）：钱在钱箱里也必须算出来，不能是 0。
    #[test]
    #[ignore = "需要本机 SPT 存档 E:\\EFT"]
    fn real_profile_money_is_counted() {
        let dir = r"E:\EFT\SPT_Runtime\user\profiles";
        let mut found = None;
        for e in std::fs::read_dir(dir).expect("读 profiles 失败").flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("json") {
                continue;
            }
            let txt = std::fs::read_to_string(&p).unwrap();
            let v: Value = serde_json::from_str(&txt).unwrap();
            let items = v
                .pointer("/characters/pmc/Inventory/items")
                .and_then(|x| x.as_array());
            if let Some(items) = items {
                let r = sum_money(items, RUBLE_TPL);
                if r > 0 {
                    found = Some((p.display().to_string(), r));
                    break;
                }
            }
        }
        let (path, rubles) = found.expect("没有任何存档能算出卢布");
        assert!(rubles > 1_000_000, "{} 只算出 {} 卢布", path, rubles);
    }

    /// 本机真实档自检（默认忽略）：仓库顶层物品必须带格位与模板尺寸 ——
    /// 「格子视图」靠这两个字段画，缺一个就会全挤在 (0,0)。
    #[test]
    #[ignore = "需要本机 SPT 存档 E:\\EFT"]
    fn real_stash_rows_carry_location_and_size() {
        let db_dir = r"E:\EFT\SPT_Runtime\SPT_Data\database";
        let db = ItemsDb::load_from(Path::new(db_dir), None);
        let dir = r"E:\EFT\SPT_Runtime\user\profiles";
        let mut checked = 0usize;
        for e in std::fs::read_dir(dir).expect("读 profiles 失败").flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("json") {
                continue;
            }
            let txt = std::fs::read_to_string(&p).unwrap();
            let v: Value = serde_json::from_str(&txt).unwrap();
            let Some(items) = v
                .pointer("/characters/pmc/Inventory/items")
                .and_then(|x| x.as_array())
            else {
                continue;
            };
            let stash_id = v
                .pointer("/characters/pmc/Inventory/stash")
                .and_then(|x| x.as_str())
                .unwrap_or("");
            for it in items {
                if it.get("parentId").and_then(|x| x.as_str()) != Some(stash_id) {
                    continue;
                }
                let row = item_row(
                    it.get("_id").and_then(|x| x.as_str()).unwrap_or(""),
                    it.get("_tpl").and_then(|x| x.as_str()).unwrap_or(""),
                    Some(it),
                    &db,
                );
                assert!(row.x >= 0 && row.y >= 0, "{} 缺格位: x={} y={}", row.name, row.x, row.y);
                assert!(row.w >= 1 && row.h >= 1, "{} 尺寸异常: {}×{}", row.name, row.w, row.h);
                // 旋转时占格要交换，否则画出来会压到相邻格
                let (cw, ch) = if row.rot { (row.h, row.w) } else { (row.w, row.h) };
                assert!(cw <= 10, "{} 横向占 {} 格，超过仓库 10 列", row.name, cw);
                assert!(ch <= 68, "{} 纵向占 {} 格，超过仓库 68 行", row.name, ch);
                checked += 1;
            }
            if checked > 0 {
                break;
            }
        }
        assert!(checked > 0, "没有任何存档的仓库能取到格位");
    }

    /// 图鉴「加入」的数量字段：camelCase 的 count 能解出，省略时为 None（按 1 件处理）    // ———————— MoveItem 拖动落位 ————————

    fn db_with(sizes: &[(&str, i64, i64)]) -> ItemsDb {
        let mut entries = HashMap::new();
        for (tpl, w, h) in sizes {
            entries.insert(
                (*tpl).to_string(),
                ItemProps {
                    parent: None,
                    width: *w,
                    height: *h,
                    stack_max: 1,
                    grids: 0,
                    recoil_force_up: 0.0,
                    short_name: String::new(),
                    cartridge: None,
                    plate_slots: Vec::new(),
                    max_durability: 0.0,
                    max_hp_resource: 0.0,
                    resource: 0.0,
                    max_resource: 0.0,
                    unremovable: false,
                    undiscardable: false,
                    special_only: false,
                    special_slots: Vec::new(),
                },
            );
        }
        ItemsDb { entries, names: None }
    }

    fn stash_fixture() -> Value {
        json!({
            "characters": { "pmc": { "Inventory": { "items": [
                { "_id": "STASH", "_tpl": "5811ce772459770e9e5f9532" },
                { "_id": "A", "_tpl": "T_W2H2", "parentId": "STASH",
                  "location": { "x": 0, "y": 0, "r": false, "isSearched": true } },
                { "_id": "B", "_tpl": "T_W1H1", "parentId": "STASH",
                  "location": { "x": 5, "y": 5, "r": false } },
                { "_id": "BOX", "_tpl": "T_W1H1", "parentId": "STASH",
                  "location": { "x": 8, "y": 8, "r": false } },
                { "_id": "INBOX", "_tpl": "T_W1H1", "parentId": "BOX" }
            ] } } }
        })
    }

    #[test]
    fn move_container_child_needs_database_grid() {
        // 2026-12-04 起容器子件也能换格子（箱内直接摆，比拿进拿出安全），
        // 它的网格尺寸来自父级模板，必须读服务器物品库；拿不到数据库时
        // 要干净拒绝，不能把子件写到猜出来的格子上。
        let mut raw = stash_fixture();
        let before = raw.clone();
        let db = db_with(&[("T_W1H1", 1, 1), ("T_W2H2", 2, 2)]);
        let err = move_item_in_stash(&mut raw, "STASH", "INBOX", 1, 1, false, "", &db).unwrap_err();
        // 断言不能认中文：GitHub Actions 的英文 Windows 报的是
        // "The system cannot find the path specified. (os error 3)"，
        // 只有 `os error` 这一段是跨语言稳定的。
        assert!(
            err.contains("os error") || err.contains("路径") || err.contains("找不到"),
            "缺少数据库时应报文件系统错误，实际：{}",
            err
        );
        assert_eq!(raw, before, "拒绝落位时不能改动存档");
    }

    #[test]
    fn move_refuses_when_grid_unknown() {
        // 读不到仓库网格尺寸时必须拒绝，而不是当成 0×0 硬写
        let db = db_with(&[("T_W1H1", 1, 1), ("T_W2H2", 2, 2)]);
        let mut raw = stash_fixture();
        let err = move_item_in_stash(&mut raw, "STASH", "B", 3, 3, false, "", &db);
        assert!(err.is_err(), "缺少网格信息时应拒绝落位");
    }

    #[test]
    fn move_keeps_other_fields_untouched() {
        let mut raw = stash_fixture();
        let db = db_with(&[("T_W1H1", 1, 1), ("T_W2H2", 2, 2)]);
        // 用一个孤立物品验证 location 之外的字段不被改写
        let before = raw["characters"]["pmc"]["Inventory"]["items"][1].clone();
        let _ = move_item_in_stash(&mut raw, "STASH", "A", 0, 0, false, "", &db);
        let after = &raw["characters"]["pmc"]["Inventory"]["items"][1];
        assert_eq!(before["_tpl"], after["_tpl"]);
        assert_eq!(before["parentId"], after["parentId"]);
        assert_eq!(before["location"]["isSearched"], after["location"]["isSearched"]);
    }

    /// 测试用：递归收集两份 JSON 的差异路径（只读比对）
    fn diff_paths_local(a: &Value, b: &Value, base: &str, out: &mut Vec<String>) {
        match (a, b) {
            (Value::Object(ma), Value::Object(mb)) => {
                let mut keys: Vec<&String> = ma.keys().chain(mb.keys()).collect();
                keys.sort();
                keys.dedup();
                for k in keys {
                    let p = format!("{}/{}", base, k);
                    match (ma.get(k), mb.get(k)) {
                        (Some(va), Some(vb)) => diff_paths_local(va, vb, &p, out),
                        _ => out.push(p),
                    }
                }
            }
            (Value::Array(va), Value::Array(vb)) if va.len() == vb.len() => {
                for (i, (x, y)) in va.iter().zip(vb.iter()).enumerate() {
                    diff_paths_local(x, y, &format!("{}/{}", base, i), out);
                }
            }
            _ => {
                if a != b {
                    out.push(base.to_string());
                }
            }
        }
    }

    #[test]
    #[ignore = "需要本机 SPT 存档 E:\\EFT"]
    fn real_move_item_in_place_is_byte_stable() {
        let dir = std::path::Path::new(r"E:\EFT\SPT_Runtime\user\profiles");
        let mut files: Vec<_> = std::fs::read_dir(dir)
            .expect("读不到存档目录")
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.extension().map(|x| x == "json").unwrap_or(false))
            .collect();
        files.sort();
        let db_dir = r"E:\EFT\SPT_Runtime\SPT_Data\database";
        let db = ItemsDb::load_from(std::path::Path::new(db_dir), None);
        for path in files {
            let txt = std::fs::read_to_string(&path).expect("读档失败");
            let mut raw: Value = serde_json::from_str(&txt).expect("解析失败");
            let stash_id = raw
                .pointer("/characters/pmc/Inventory/stash")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if stash_id.is_empty() {
                continue;
            }
            // 找一件直接挂在仓库下、带 location 的物品
            let pick = raw
                .pointer("/characters/pmc/Inventory/items")
                .and_then(|v| v.as_array())
                .and_then(|arr| {
                    arr.iter().find(|it| {
                        it.get("parentId").and_then(|v| v.as_str()) == Some(stash_id.as_str())
                            && it.get("location").is_some()
                    })
                })
                .cloned();
            let Some(item) = pick else { continue };
            let id = item.get("_id").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let lx = item.pointer("/location/x").and_then(|v| v.as_i64()).unwrap_or(0);
            let ly = item.pointer("/location/y").and_then(|v| v.as_i64()).unwrap_or(0);
            let lr = item.pointer("/location/r").and_then(|v| v.as_bool()).unwrap_or(false);
            let before = raw.clone();
            // 原地移动：坐标不变，应当成功且不产生任何字节差异
            let got = move_item_in_stash(&mut raw, &stash_id, &id, lx, ly, lr, db_dir, &db);
            assert!(got.is_ok(), "原地移动被拒：{:?}", got.err());
            let mut diffs = Vec::new();
            diff_paths_local(&before, &raw, "", &mut diffs);
            assert!(diffs.is_empty(), "原地移动改动了别的字段：{:?}", diffs);
            return;
        }
        panic!("没找到可测试的仓库物品");
    }

    #[test]
    fn dedupe_items_keeps_last_entry_per_id() {
        // 重复 `_id` 会让前端 `{#each (id)}` 直接抛 each_key_duplicate，整页渲染失败
        let raw = vec![
            json!({ "_id": "a", "_tpl": "t1", "upd": { "StackObjectsCount": 1 } }),
            json!({ "_id": "b", "_tpl": "t2" }),
            json!({ "_id": "a", "_tpl": "t3", "upd": { "StackObjectsCount": 9 } }),
            json!({ "_tpl": "no-id" }),
        ];
        let out = dedupe_items(&raw);
        assert_eq!(out.len(), 3, "重复 id 应被收敛、无 id 的条目保留");
        let first = out.iter().find(|x| x["_id"] == "a").unwrap();
        assert_eq!(first["_tpl"], "t3", "同 id 保留最后一条");
        assert_eq!(first["upd"]["StackObjectsCount"], 9);
    }

    #[test]
    fn add_item_accepts_optional_count() {
        let with: StashSaveData = serde_json::from_str(
            r#"{"ops":[{"op":"addItem","tpl":"5449016a4bdc2d6f028b456f","count":5}]}"#,
        )
        .unwrap();
        match &with.ops[0] {
            StashOp::AddItem { count, .. } => assert_eq!(*count, Some(5)),
            other => panic!("解成了 {:?}", other),
        }
        let without: StashSaveData = serde_json::from_str(
            r#"{"ops":[{"op":"addItem","tpl":"5449016a4bdc2d6f028b456f"}]}"#,
        )
        .unwrap();
        match &without.ops[0] {
            StashOp::AddItem { count, .. } => assert_eq!(*count, None),
            other => panic!("解成了 {:?}", other),
        }
    }

    /// 本机真实档自检（默认忽略）：一次加 12 件可堆叠小件，总量必须正好多 12。
    #[test]
    #[ignore = "需要本机 SPT 存档 E:\\EFT"]
    fn real_add_item_honours_count() {
        let db_dir = r"E:\EFT\SPT_Runtime\SPT_Data\database";
        let mut raw: Value = {
            let dir = r"E:\EFT\SPT_Runtime\user\profiles";
            let mut got = None;
            for e in std::fs::read_dir(dir).expect("读 profiles 失败").flatten() {
                let p = e.path();
                if p.extension().and_then(|x| x.to_str()) != Some("json") {
                    continue;
                }
                if let Ok(t) = std::fs::read_to_string(&p) {
                    if let Ok(v) = serde_json::from_str::<Value>(&t) {
                        if v.pointer("/characters/pmc/Inventory/stash").is_some() {
                            got = Some(v);
                            break;
                        }
                    }
                }
            }
            got.expect("没有可用存档")
        };
        let db = ItemsDb::load_from(Path::new(db_dir), None);
        // 挑一个可堆叠、1×1 的模板，保证仓库放得下 12 件
        let tpl = db
            .entries
            .iter()
            .find(|(_, p)| p.stack_max >= 8 && p.width == 1 && p.height == 1)
            .map(|(k, _)| k.clone())
            .expect("物品库里没有 1×1 可堆叠物品");
        let stash_id = raw
            .pointer("/characters/pmc/Inventory/stash")
            .and_then(|v| v.as_str())
            .expect("缺 stash")
            .to_string();

        let count_in = |v: &Value| -> i64 {
            v.pointer("/characters/pmc/Inventory/items")
                .and_then(|x| x.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter(|it| {
                            it.get("parentId").and_then(Value::as_str) == Some(stash_id.as_str())
                                && it.get("_tpl").and_then(Value::as_str) == Some(tpl.as_str())
                        })
                        .map(|it| {
                            it.pointer("/upd/StackObjectsCount")
                                .and_then(Value::as_i64)
                                .unwrap_or(1)
                        })
                        .sum()
                })
                .unwrap_or(0)
        };
        let before = count_in(&raw);
        add_item_to_stash(&mut raw, &stash_id, &tpl, db_dir, &db, 0, 12, true).expect("加物品失败");
        let after = count_in(&raw);
        assert_eq!(after - before, 12, "{} 加 12 件后差 {}", tpl, after - before);
    }

    /// 本机真实库自检（默认忽略）：真实 items.json 的 `Cartridges` 能解析出默认弹种，
    /// 且加一个真弹匣会写出 `slotId = "cartridges"` 子件（AK 6L23 = 30 发）。
    #[test]
    #[ignore = "需要本机 SPT 安装 E:\\EFT"]
    fn real_magazine_gets_cartridges() {
        let db_dir = r"E:\EFT\SPT_Runtime\SPT_Data\database";
        let db = ItemsDb::load_from(Path::new(db_dir), None);
        // 55d480c0… = mag_ak74_izhmash_6L23_545x39_30
        let mag_tpl = "55d480c04bdc2d1d4e8b456a";
        let (ammo_tpl, cap) = db
            .entries
            .get(mag_tpl)
            .and_then(|p| p.cartridge.clone())
            .expect("6L23 模板应带 Cartridges");
        assert_eq!(cap, 30, "6L23 容量应为 30，读到 {}", cap);
        assert!(
            db.entries.contains_key(&ammo_tpl),
            "默认弹种 {} 应在物品库里",
            ammo_tpl
        );

        let mut raw = stash_fixture();
        add_item_to_stash(&mut raw, "STASH", mag_tpl, db_dir, &db, 0, 1, true).expect("加弹匣");
        let items = raw
            .pointer("/characters/pmc/Inventory/items")
            .and_then(|v| v.as_array())
            .expect("items");
        let mag_id = items
            .iter()
            .find(|it| it.get("_tpl").and_then(|v| v.as_str()) == Some(mag_tpl))
            .and_then(|it| it.get("_id"))
            .and_then(|v| v.as_str())
            .expect("弹匣应写进仓库")
            .to_string();
        let child = items
            .iter()
            .find(|it| it.get("parentId").and_then(|v| v.as_str()) == Some(mag_id.as_str()))
            .expect("弹匣下应有弹药子件");
        assert_eq!(child.get("slotId").and_then(|v| v.as_str()), Some("cartridges"));
        assert_eq!(
            child.get("_tpl").and_then(|v| v.as_str()),
            Some(ammo_tpl.as_str())
        );
        assert_eq!(
            child.pointer("/upd/StackObjectsCount").and_then(|v| v.as_i64()),
            Some(cap)
        );
    }

    /// 本机真实库自检（默认忽略）：6B43 防弹衣应补出 12 个挂槽子件（槽名照抄模板），
    /// 弹药包里「满弹数 > 子弹单叠上限」的模板要拆多叠且每叠不超上限。
    #[test]
    #[ignore = "需要本机 SPT 安装 E:\\EFT"]
    fn real_armor_and_ammo_bag_fill_children() {
        let db_dir = r"E:\EFT\SPT_Runtime\SPT_Data\database";
        let db = ItemsDb::load_from(Path::new(db_dir), None);

        // 545cdb794bdc2d3a198b456a = 6B43 防弹衣（12 个 Plate 槽）
        let armor_tpl = "545cdb794bdc2d3a198b456a";
        let slots = db
            .entries
            .get(armor_tpl)
            .map(|p| p.plate_slots.clone())
            .expect("6B43 模板存在");
        assert_eq!(slots.len(), 12, "6B43 应有 12 个带板槽，读到 {}", slots.len());
        assert!(
            slots.iter().any(|(n, _)| n == "Soft_armor_front"),
            "槽名要照抄模板（Soft_armor_front 大写），实际 {:?}",
            slots
        );

        let mut raw = stash_fixture();
        add_item_to_stash(&mut raw, "STASH", armor_tpl, db_dir, &db, 0, 1, true).expect("加防弹衣");
        let items = raw
            .pointer("/characters/pmc/Inventory/items")
            .and_then(|v| v.as_array())
            .expect("items");
        let armor_id = items
            .iter()
            .find(|it| it.get("_tpl").and_then(|v| v.as_str()) == Some(armor_tpl))
            .and_then(|it| it.get("_id"))
            .and_then(|v| v.as_str())
            .expect("防弹衣应写进仓库")
            .to_string();
        let kids = items
            .iter()
            .filter(|it| it.get("parentId").and_then(|v| v.as_str()) == Some(armor_id.as_str()))
            .count();
        assert_eq!(kids, 12, "挂槽子件数 {}", kids);

        // 找一个「满弹数超过子弹单叠上限」的容器（弹匣或弹药包都算）：
        // 拆完每叠必须 ≤ 上限。弹药包不一定带 Grids，所以这里只看装弹槽。
        let bag = db
            .entries
            .iter()
            .find(|(_, p)| {
                p.cartridge.as_ref().map(|(ammo, cap)| {
                    *cap > db.entries.get(ammo).map(|a| a.stack_max.max(1)).unwrap_or(1)
                }).unwrap_or(false)
            })
            .map(|(tpl, _)| tpl.clone())
            .expect("真实库里应有超叠容器");
        let (ammo_tpl, cap) = db.entries.get(&bag).and_then(|p| p.cartridge.clone()).unwrap();
        let ammo_max = db.entries.get(&ammo_tpl).map(|a| a.stack_max.max(1)).unwrap_or(1);
        assert!(cap > ammo_max, "{} 满弹 {} > 单叠 {}", bag, cap, ammo_max);

        let mut raw = stash_fixture();
        add_item_to_stash(&mut raw, "STASH", &bag, db_dir, &db, 0, 1, true).expect("加弹药包");
        let items = raw
            .pointer("/characters/pmc/Inventory/items")
            .and_then(|v| v.as_array())
            .expect("items");
        let bag_id = items
            .iter()
            .filter(|it| it.get("_tpl").and_then(|v| v.as_str()) == Some(bag.as_str()))
            .find_map(|it| it.get("_id").and_then(|v| v.as_str()))
            .expect("弹药包应写进仓库")
            .to_string();
        let stacks: Vec<i64> = items
            .iter()
            .filter(|it| it.get("parentId").and_then(|v| v.as_str()) == Some(bag_id.as_str()))
            .filter_map(|it| it.pointer("/upd/StackObjectsCount").and_then(|v| v.as_i64()))
            .collect();
        assert!(!stacks.is_empty(), "弹药包应有弹药子件");
        assert!(
            stacks.iter().all(|n| *n <= ammo_max),
            "每叠不能超上限 {}，实际 {:?}",
            ammo_max,
            stacks
        );
        assert_eq!(stacks.iter().sum::<i64>(), cap, "总发数应等于容量 {}", cap);
    }

    /// 弹匣 / 弹药包装弹：装好的子弹是挂在容器下的独立子件
    /// （slotId = "cartridges"，upd.StackObjectsCount = 发数）。少了它，
    /// 游戏里显示 0/30 —— 2026-11-30 B 站反馈「加了子弹包里面没有子弹」。
    #[test]
    fn add_item_fills_magazine_with_cartridges() {
        let dir = std::env::temp_dir().join(format!("phx-mag-{}", new_item_id(1)));
        fs::create_dir_all(dir.join("templates")).expect("建临时目录");
        crate::atomic::write_atomic(
            dir.join("templates").join("items.json"),
            r#"{
              "5811ce772459770e9e5f9532": { "_props": { "Width": 10, "Height": 10,
                "Grids": [ { "_props": { "cellsH": 10, "cellsV": 10 } } ] } },
              "MAG": { "_props": { "Width": 1, "Height": 2, "StackMaxSize": 1,
                "Cartridges": [ { "_id": "MAGSLOT", "_max_count": 30,
                  "_props": { "filters": [ { "Filter": ["AMMO"] } ] } } ] } },
              "AMMO": { "_props": { "Width": 1, "Height": 1, "StackMaxSize": 60 } }
            }"#,
        )
        .expect("写 items.json");
        let db_dir = dir.to_string_lossy().to_string();
        let db = ItemsDb::load_from(Path::new(&db_dir), None);

        let mut raw = stash_fixture();
        add_item_to_stash(&mut raw, "STASH", "MAG", &db_dir, &db, 0, 1, true).expect("加弹匣");
        let items = raw
            .pointer("/characters/pmc/Inventory/items")
            .and_then(|v| v.as_array())
            .expect("items");
        let mag_id = items
            .iter()
            .find(|it| it.get("_tpl").and_then(|v| v.as_str()) == Some("MAG"))
            .and_then(|it| it.get("_id"))
            .and_then(|v| v.as_str())
            .expect("弹匣应写进仓库")
            .to_string();
        let child = items
            .iter()
            .find(|it| it.get("parentId").and_then(|v| v.as_str()) == Some(mag_id.as_str()))
            .expect("弹匣下应有弹药子件");
        assert_eq!(child.get("slotId").and_then(|v| v.as_str()), Some("cartridges"));
        assert_eq!(child.get("_tpl").and_then(|v| v.as_str()), Some("AMMO"));
        assert_eq!(
            child.pointer("/upd/StackObjectsCount").and_then(|v| v.as_i64()),
            Some(30)
        );

        // 关掉开关：只加空壳，不生成子件
        let mut raw2 = stash_fixture();
        add_item_to_stash(&mut raw2, "STASH", "MAG", &db_dir, &db, 0, 1, false).expect("加空弹匣");
        let items2 = raw2
            .pointer("/characters/pmc/Inventory/items")
            .and_then(|v| v.as_array())
            .expect("items");
        assert_eq!(
            items2
                .iter()
                .filter(|it| it.get("slotId").and_then(|v| v.as_str()) == Some("cartridges"))
                .count(),
            0,
            "关掉装满弹药后不应有 cartridges 子件"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    /// 满弹数超过子弹单叠上限必须拆多叠：一叠写 130 发会被读档器静默截成 60。
    /// 真实库命中面：224 个弹匣模板里 25 个、213 个弹药包里 55 个会踩到。
    #[test]
    fn cartridges_split_over_stack_limit() {
        let dir = std::env::temp_dir().join(format!("phx-magbig-{}", new_item_id(3)));
        fs::create_dir_all(dir.join("templates")).expect("建临时目录");
        crate::atomic::write_atomic(
            dir.join("templates").join("items.json"),
            r#"{
              "5811ce772459770e9e5f9532": { "_props": { "Width": 10, "Height": 10,
                "Grids": [ { "_props": { "cellsH": 10, "cellsV": 10 } } ] } },
              "BAG": { "_props": { "Width": 1, "Height": 1, "StackMaxSize": 1,
                "StackSlots": [ { "_id": "BAGSLOT", "_max_count": 130,
                  "_props": { "filters": [ { "Filter": ["AMMO"] } ] } } ] } },
              "AMMO": { "_props": { "Width": 1, "Height": 1, "StackMaxSize": 60 } }
            }"#,
        )
        .expect("写 items.json");
        let db_dir = dir.to_string_lossy().to_string();
        let db = ItemsDb::load_from(Path::new(&db_dir), None);

        let mut raw = stash_fixture();
        add_item_to_stash(&mut raw, "STASH", "BAG", &db_dir, &db, 0, 1, true).expect("加弹药包");
        let items = raw
            .pointer("/characters/pmc/Inventory/items")
            .and_then(|v| v.as_array())
            .expect("items");
        let bag_id = items
            .iter()
            .find(|it| it.get("_tpl").and_then(|v| v.as_str()) == Some("BAG"))
            .and_then(|it| it.get("_id"))
            .and_then(|v| v.as_str())
            .expect("弹药包应写进仓库")
            .to_string();
        let mut stacks: Vec<i64> = items
            .iter()
            .filter(|it| it.get("parentId").and_then(|v| v.as_str()) == Some(bag_id.as_str()))
            .filter(|it| it.get("slotId").and_then(|v| v.as_str()) == Some("cartridges"))
            .filter_map(|it| it.pointer("/upd/StackObjectsCount").and_then(|v| v.as_i64()))
            .collect();
        stacks.sort_unstable();
        assert_eq!(stacks, vec![10, 60, 60], "130 发要拆成 60+60+10");

        let _ = fs::remove_dir_all(&dir);
    }

    /// 防弹衣 / 头盔：插板与芳纶内衬是挂槽子件，不补就全空。
    /// 只有本身带耐久的东西写 `Repairable`；槽名照抄模板（大小写不一致也不许改）。
    #[test]
    fn add_item_fills_armor_plates() {
        let dir = std::env::temp_dir().join(format!("phx-armor-{}", new_item_id(4)));
        fs::create_dir_all(dir.join("templates")).expect("建临时目录");
        crate::atomic::write_atomic(
            dir.join("templates").join("items.json"),
            r#"{
              "5811ce772459770e9e5f9532": { "_props": { "Width": 10, "Height": 10,
                "Grids": [ { "_props": { "cellsH": 10, "cellsV": 10 } } ] } },
              "VEST": { "_props": { "Width": 3, "Height": 3, "StackMaxSize": 1,
                "Slots": [
                  { "_name": "Front_plate", "_props": { "filters": [ { "Plate": "PLATE" } ] } },
                  { "_name": "Soft_armor_front", "_props": { "filters": [ { "Plate": "SOFT" } ] } },
                  { "_name": "Pockets", "_props": { "filters": [ { } ] } }
                ] } },
              "PLATE": { "_props": { "Width": 1, "Height": 1, "StackMaxSize": 1, "MaxDurability": 50 } },
              "SOFT": { "_props": { "Width": 1, "Height": 1, "StackMaxSize": 1 } }
            }"#,
        )
        .expect("写 items.json");
        let db_dir = dir.to_string_lossy().to_string();
        let db = ItemsDb::load_from(Path::new(&db_dir), None);

        let mut raw = stash_fixture();
        add_item_to_stash(&mut raw, "STASH", "VEST", &db_dir, &db, 0, 1, true).expect("加防弹衣");
        let items = raw
            .pointer("/characters/pmc/Inventory/items")
            .and_then(|v| v.as_array())
            .expect("items");
        let vest_id = items
            .iter()
            .find(|it| it.get("_tpl").and_then(|v| v.as_str()) == Some("VEST"))
            .and_then(|it| it.get("_id"))
            .and_then(|v| v.as_str())
            .expect("防弹衣应写进仓库")
            .to_string();
        let kids: Vec<(String, String)> = items
            .iter()
            .filter(|it| it.get("parentId").and_then(|v| v.as_str()) == Some(vest_id.as_str()))
            .filter_map(|it| {
                Some((
                    it.get("slotId").and_then(|v| v.as_str())?.to_string(),
                    it.get("_tpl").and_then(|v| v.as_str())?.to_string(),
                ))
            })
            .collect();
        assert_eq!(
            kids,
            vec![
                ("Front_plate".to_string(), "PLATE".to_string()),
                ("Soft_armor_front".to_string(), "SOFT".to_string())
            ],
            "只补带 Plate 的槽，`Pockets` 这种装箱槽不能当板子补"
        );
        let plate = items
            .iter()
            .find(|it| it.get("_tpl").and_then(|v| v.as_str()) == Some("PLATE"))
            .expect("插板子件");
        assert_eq!(
            plate.pointer("/upd/Repairable/MaxDurability").and_then(|v| v.as_f64()),
            Some(50.0)
        );
        let soft = items
            .iter()
            .find(|it| it.get("_tpl").and_then(|v| v.as_str()) == Some("SOFT"))
            .expect("内衬子件");
        assert!(soft.get("upd").is_none(), "不带耐久的子件不该写 upd");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn pocket_rows_exclude_special_slots_from_same_container() {
        let items = vec![
            json!({ "_id": "armband", "parentId": "pockets", "slotId": "SpecialSlot1" }),
            json!({ "_id": "p1", "parentId": "pockets", "slotId": "pocket1" }),
            json!({ "_id": "compass", "parentId": "pockets", "slotId": "SpecialSlot3" }),
            json!({ "_id": "p4", "parentId": "pockets", "slotId": "pocket4" }),
            json!({ "_id": "other", "parentId": "rig", "slotId": "pocket2" }),
            json!({ "_id": "missing-slot", "parentId": "pockets" }),
        ];
        let ids: Vec<&str> = items
            .iter()
            .filter(|it| is_pocket_cell_item(it, "pockets"))
            .filter_map(|it| it.get("_id").and_then(Value::as_str))
            .collect();
        assert_eq!(ids, vec!["p1", "p4"]);
        assert!(!is_pocket_cell_item(&items[0], "pockets"));
        assert!(is_pocket_cell_item(&items[1], "pockets"));
        assert!(!is_pocket_cell_item(&items[2], "pockets"));
        assert!(is_pocket_cell_item(&items[3], "pockets"));
        assert!(!is_pocket_cell_item(&items[4], "pockets"));
        assert!(!is_pocket_cell_item(&items[5], "pockets"));
    }

    fn limit_db() -> ItemsDb {
        let mut db = db_with(&[
            ("ARMOR", 1, 1),
            ("MED", 1, 1),
            ("FUEL", 1, 1),
            ("TAG", 1, 1),
        ]);
        db.entries.get_mut("ARMOR").unwrap().max_durability = 100.0;
        db.entries.get_mut("MED").unwrap().max_hp_resource = 400.0;
        {
            let fuel = db.entries.get_mut("FUEL").unwrap();
            fuel.resource = 100.0;
            fuel.max_resource = 100.0;
        }
        db
    }

    fn limit_fixture() -> Value {
        json!({ "characters": { "pmc": { "Inventory": { "items": [
            { "_id": "STASH", "_tpl": "5811ce772459770e9e5f9532" },
            { "_id": "A", "_tpl": "ARMOR", "parentId": "STASH",
              "upd": { "StackObjectsCount": 1, "Repairable": { "Durability": 27.5, "MaxDurability": 80, "Keep": 7 } } },
            { "_id": "MED", "_tpl": "MED", "parentId": "STASH",
              "upd": { "MedKit": { "HpResource": 12.75, "Keep": 8 }, "Extra": { "K": 9 } } },
            { "_id": "FUEL", "_tpl": "FUEL", "parentId": "STASH",
              "upd": { "Resource": { "Value": 25.5, "UnitsConsumed": 74.5, "Keep": 10 } } },
            { "_id": "TAG", "_tpl": "TAG", "parentId": "STASH",
              "upd": { "Resource": { "Value": 0 } } },
            { "_id": "BARE_ARMOR", "_tpl": "ARMOR", "parentId": "STASH",
              "upd": { "StackObjectsCount": 1 } },
            { "_id": "BARE_MED", "_tpl": "MED", "parentId": "STASH" },
            { "_id": "BARE_FUEL", "_tpl": "FUEL", "parentId": "STASH" }
        ] } } } })
    }

    #[test]
    fn generated_limits_share_template_rules_and_preserve_decimals() {
        let db = limit_db();
        let props = |tpl: &str| db.entries.get(tpl).unwrap();
        let out = |v: Option<(&'static str, Value)>| v;
        let input = |current: Option<f64>, maximum: Option<f64>| Some(ItemLimitsInput { current, maximum });

        assert_eq!(
            out(generated_limit_component(props("ARMOR"), None).unwrap()),
            Some(("Repairable", json!({ "Durability": 100, "MaxDurability": 100 })))
        );
        assert_eq!(
            out(generated_limit_component(props("ARMOR"), input(Some(13.5), Some(42.25))).unwrap()),
            Some(("Repairable", json!({ "Durability": 13.5, "MaxDurability": 42.25 })))
        );
        assert_eq!(
            out(generated_limit_component(props("ARMOR"), input(Some(0.0), None)).unwrap()),
            Some(("Repairable", json!({ "Durability": 0, "MaxDurability": 100 })))
        );
        assert_eq!(
            out(generated_limit_component(props("MED"), input(Some(1.7326), Some(400.0))).unwrap()),
            Some(("MedKit", json!({ "HpResource": 1.7326 })))
        );
        assert_eq!(
            out(generated_limit_component(props("FUEL"), input(Some(0.0), None)).unwrap()),
            Some(("Resource", json!({ "Value": 0 })))
        );
        assert_eq!(out(generated_limit_component(props("TAG"), None).unwrap()), None);
        assert!(generated_limit_component(props("TAG"), input(Some(0.0), None)).is_err());
        assert_eq!(
            item_limit_row(props("ARMOR"), None),
            Some(ItemLimitRow { kind: "durability".into(), current: 100.0, maximum: 100.0, editable_maximum: true })
        );
        assert_eq!(
            item_limit_row(props("MED"), None),
            Some(ItemLimitRow { kind: "medical".into(), current: 400.0, maximum: 400.0, editable_maximum: false })
        );
        assert_eq!(
            item_limit_row(props("FUEL"), None),
            Some(ItemLimitRow { kind: "resource".into(), current: 100.0, maximum: 100.0, editable_maximum: false })
        );
        assert_eq!(item_limit_row(props("TAG"), None), None);

        for (tpl, current, maximum) in [
            ("ARMOR", Some(1.0), Some(100.5)),
            ("ARMOR", Some(1.0), Some(0.0)),
            ("ARMOR", Some(80.25), Some(80.0)),
            ("ARMOR", Some(-0.01), None),
            ("ARMOR", None, Some(f64::NAN)),
            ("MED", Some(0.0), None),
            ("MED", Some(400.5), None),
            ("MED", Some(100.0), Some(500.0)),
            ("FUEL", Some(100.5), None),
            ("FUEL", Some(-0.1), None),
            ("FUEL", Some(50.0), Some(90.0)),
            ("FUEL", Some(f64::INFINITY), None),
        ] {
            let mut db = limit_db();
            let p = db.entries.get_mut(tpl).unwrap();
            assert!(
                generated_limit_component(p, input(current, maximum)).is_err(),
                "应拒绝 {tpl} current={current:?} maximum={maximum:?}"
            );
        }
    }

    #[test]
    fn existing_limit_edits_only_own_numeric_fields_and_reject_out_of_range() {
        let db = limit_db();
        let mut raw = limit_fixture();
        let edit = |raw: &mut Value, id: &str, current: Option<f64>, maximum: Option<f64>| {
            set_item_limits(raw, id, &ItemLimitsInput { current, maximum }, &db)
        };
        let get = |raw: &Value, id: &str| {
            raw.pointer("/characters/pmc/Inventory/items")
                .and_then(Value::as_array)
                .unwrap()
                .iter()
                .find(|x| x.get("_id").and_then(Value::as_str) == Some(id))
                .unwrap()
                .clone()
        };

        edit(&mut raw, "A", Some(60.5), Some(64.25)).unwrap();
        assert_eq!(
            get(&raw, "A")["upd"],
            json!({ "StackObjectsCount": 1, "Repairable": { "Durability": 60.5, "MaxDurability": 64.25, "Keep": 7 } })
        );
        edit(&mut raw, "A", None, Some(70.0)).unwrap();
        assert_eq!(get(&raw, "A")["upd"]["Repairable"]["Durability"], json!(60.5));
        assert_eq!(get(&raw, "A")["upd"]["Repairable"]["MaxDurability"], json!(70));
        edit(&mut raw, "A", Some(0.0), None).unwrap();
        assert_eq!(get(&raw, "A")["upd"]["Repairable"]["MaxDurability"], json!(70));

        edit(&mut raw, "MED", Some(33.25), Some(400.0)).unwrap();
        assert_eq!(get(&raw, "MED")["upd"], json!({ "MedKit": { "HpResource": 33.25, "Keep": 8 }, "Extra": { "K": 9 } }));
        edit(&mut raw, "FUEL", Some(75.25), None).unwrap();
        assert_eq!(
            get(&raw, "FUEL")["upd"],
            json!({ "Resource": { "Value": 75.25, "UnitsConsumed": 74.5, "Keep": 10 } })
        );
        edit(&mut raw, "FUEL", Some(0.0), Some(100.0)).unwrap();
        assert_eq!(get(&raw, "FUEL")["upd"]["Resource"]["Value"], json!(0));
        assert_eq!(get(&raw, "FUEL")["upd"]["Resource"]["UnitsConsumed"], json!(74.5));

        let before = raw.clone();
        for (id, current, maximum) in [
            ("A", Some(71.0), Some(70.0)),
            ("A", Some(-1.0), None),
            ("A", Some(1.0), Some(100.01)),
            ("A", Some(1.0), Some(0.0)),
            ("MED", Some(0.0), None),
            ("MED", Some(400.01), None),
            ("MED", Some(100.0), Some(350.0)),
            ("FUEL", Some(100.01), None),
            ("FUEL", Some(-0.1), None),
            ("FUEL", Some(50.0), Some(90.0)),
            ("TAG", Some(0.0), None),
            ("BARE_ARMOR", Some(1.0), None),
            ("BARE_MED", Some(1.0), None),
            ("BARE_FUEL", Some(1.0), None),
            ("MISSING", Some(1.0), None),
            ("A", None, None),
        ] {
            assert!(edit(&mut raw, id, current, maximum).is_err(), "应拒绝 {id} {current:?} {maximum:?}");
            assert_eq!(raw, before, "拒绝 {id} 时不得留下半截改动");
        }
    }

    #[test]
    fn limit_ops_accept_camel_case_payload() {
        let d: StashSaveData = serde_json::from_str(
            r#"{"ops":[{"op":"addItem","tpl":"ARMOR","count":1,"limits":{"current":13.5,"maximum":42.25}},
                       {"op":"setItemLimits","id":"A","current":12.5,"maximum":34.25}]}"#,
        )
        .expect("物品上限操作应接受 camelCase 输入");
        assert!(matches!(d.ops[0], StashOp::AddItem { limits: Some(ItemLimitsInput { current: Some(c), maximum: Some(m) }), .. } if c == 13.5 && m == 42.25));
        assert!(matches!(d.ops[1], StashOp::SetItemLimits { current: Some(c), maximum: Some(m), .. } if c == 12.5 && m == 34.25));
    }

    // ———————— SPT 5 特殊槽：模板过滤器 / 读侧投影 / 安全换位 ————————
    const SPECIAL_DB: &str = r#"{
      "ITEM":  { "_props": { "Width": 1, "Height": 1 } },
      "NODE_A": { "_parent": "ITEM" },
      "ITEM_X": { "_parent": "NODE_A", "_props": { "Width": 2, "Height": 1, "StackMaxSize": 1 } },
      "ITEM_Y": { "_parent": "ITEM", "_props": { "Width": 1, "Height": 1 } },
      "ITEM_PROT": { "_parent": "NODE_A", "_props": { "Width": 1, "Height": 1, "IsUnremovable": true } },
      "POCKETS": { "_props": { "Width": 1, "Height": 1, "Grids": [
          { "_props": { "cellsH": 1, "cellsV": 1, "name": "pocket1" } },
          { "_props": { "cellsH": 1, "cellsV": 1, "name": "pocket2" } }
        ], "Slots": [
          { "_name": "SpecialSlot1", "_props": { "filters": [ { "Filter": ["NODE_A", "ITEM_Y"], "ExcludedFilter": [] } ] } },
          { "_name": "SpecialSlot2", "_props": { "filters": [ { "Filter": ["NODE_A", "ITEM_Y"], "ExcludedFilter": [] } ] } },
          { "_name": "SpecialSlot3", "_props": { "filters": [ { "Filter": ["NODE_A", "ITEM_Y"], "ExcludedFilter": ["ITEM_X"] } ] } },
          { "_name": "Pockets", "_props": { "filters": [ { "Filter": ["ITEM"] } ] } }
        ] } }
    }"#;

    fn special_db() -> (std::path::PathBuf, ItemsDb) {
        // 宿主隔离的测试进程可能对系统临时目录无写权限；测试夹具放进工程自己的 target 下，用完即删。
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("phx-special-db-{}", new_item_id(5)));
        fs::create_dir_all(dir.join("templates")).expect("建模板目录");
        crate::atomic::write_atomic(
            dir.join("templates").join("items.json"),
            SPECIAL_DB,
        )
        .expect("写模板");
        let db = ItemsDb::load_from(&dir, None);
        (dir, db)
    }

    fn special_raw(pockets_items: Vec<Value>) -> Value {
        let mut items = vec![
            json!({ "_id": "EQUIP", "_tpl": "ITEM", "parentId": "STASH", "slotId": "equipment" }),
            json!({ "_id": "POCKETS_CONT", "_tpl": "POCKETS", "parentId": "EQUIP", "slotId": "Pockets" }),
            json!({ "_id": "NORMAL", "_tpl": "ITEM_Y", "parentId": "POCKETS_CONT", "slotId": "pocket1" }),
        ];
        items.extend(pockets_items);
        json!({ "characters": { "pmc": { "Inventory": { "items": items } } } })
    }

    fn special_item(id: &str, tpl: &str, slot: &str) -> Value {
        json!({
            "_id": id, "_tpl": tpl, "parentId": "POCKETS_CONT", "slotId": slot,
            "upd": { "Repairable": { "Durability": 37.5, "MaxDurability": 80, "Canary": "keep" },
                     "StackObjectsCount": 1 },
            "keep": { "deep": [1, 2, 3] }
        })
    }

    #[test]
    fn special_slots_are_projected_separately_in_template_order() {
        let (dir, db) = special_db();
        let raw = special_raw(vec![
            special_item("x", "ITEM_X", "SpecialSlot1"),
            special_item("legacy", "ITEM_Y", "SpecialSlot9"),
        ]);
        let items = raw.pointer("/characters/pmc/Inventory/items").unwrap().as_array().unwrap();
        let rows = read_special_slots(items, "POCKETS_CONT", &db);
        let names: Vec<&str> = rows.iter().map(|r| r.slot.as_str()).collect();
        assert_eq!(names, vec!["SpecialSlot1", "SpecialSlot2", "SpecialSlot3", "SpecialSlot9"]);
        assert_eq!(rows[0].item.as_ref().map(|r| r.id.as_str()), Some("x"));
        assert!(rows[1].item.is_none());
        assert!(rows[2].item.is_none());
        assert_eq!(rows[3].item.as_ref().map(|r| r.id.as_str()), Some("legacy"));
        let pockets: Vec<&str> = items
            .iter()
            .filter(|it| is_pocket_cell_item(it, "POCKETS_CONT"))
            .filter_map(|it| it.get("_id").and_then(Value::as_str))
            .collect();
        assert_eq!(pockets, vec!["NORMAL"], "特殊槽不得混入普通口袋或占用 pocket1..N");
        assert!(is_special_slot_item(&items[3], "POCKETS_CONT"));
        assert!(!is_special_slot_item(&items[2], "POCKETS_CONT"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn special_slot_filters_follow_parent_nodes_and_exclusions() {
        let (dir, db) = special_db();
        assert!(db.special_slot_allows("POCKETS", "SpecialSlot1", "ITEM_X"), "父级 NODE_A 命中");
        assert!(db.special_slot_allows("POCKETS", "SpecialSlot1", "ITEM_Y"), "具体 tpl 命中");
        assert!(db.special_slot_allows("POCKETS", "SpecialSlot2", "ITEM_X"));
        assert!(db.special_slot_allows("POCKETS", "SpecialSlot3", "ITEM_Y"));
        assert!(db.special_slot_allows("POCKETS", "SpecialSlot1", "ITEM_PROT"), "父级 NODE_A 命中");
        assert!(db.special_slot_allows("POCKETS", "SpecialSlot2", "ITEM_PROT"), "父级 NODE_A 命中");
        assert!(db.special_slot_allows("POCKETS", "SpecialSlot3", "ITEM_PROT"), "已排除的只是 ITEM_X，不是整个父级");
        assert!(!db.special_slot_allows("POCKETS", "SpecialSlot3", "ITEM_X"), "ExcludedFilter 优先");
        assert!(!db.special_slot_allows("POCKETS", "pocket1", "ITEM_X"), "非特殊槽不经此入口放行");
        assert!(!db.special_slot_allows("ITEM", "SpecialSlot1", "ITEM_X"), "未声明特殊槽的模板拒绝");
        assert!(!db.special_slot_allows("UNKNOWN", "SpecialSlot1", "ITEM_X"));
        assert!(db.special_slot_protected("ITEM_PROT"));
        assert!(!db.special_slot_protected("ITEM_X"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn move_in_special_slot_moves_to_empty_and_keeps_everything_else() {
        let (dir, db) = special_db();
        let before = special_raw(vec![special_item("x", "ITEM_X", "SpecialSlot1")]);
        let mut raw = before.clone();
        move_in_special_slot(&mut raw, "POCKETS_CONT", "x", "SpecialSlot2", &db).expect("同族过滤器允许 X 进槽2");
        let items = raw.pointer("/characters/pmc/Inventory/items").unwrap().as_array().unwrap();
        let x = items.iter().find(|i| i["_id"] == "x").unwrap();
        assert_eq!(x["slotId"], "SpecialSlot2");
        let mut expected = special_item("x", "ITEM_X", "SpecialSlot2");
        assert_eq!(x, &mut expected, "只允许 slotId 变化，upd / 自定义字段 / parentId 原样保留");
        assert_eq!(items.iter().find(|i| i["_id"] == "NORMAL").unwrap()["slotId"], "pocket1");
        assert_eq!(items.len(), 4, "不新增、不删除任何物品");

        let mut bad = before.clone();
        let err = move_in_special_slot(&mut bad, "POCKETS_CONT", "x", "SpecialSlot3", &db).unwrap_err();
        assert!(err.contains("不符合"), "{}", err);
        assert_eq!(bad, before, "拒绝时整档不变");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn move_in_special_slot_swaps_only_when_both_directions_are_valid() {
        let (dir, db) = special_db();
        // X 进槽2合法、Y 进槽1合法 → 互换
        let before = special_raw(vec![
            special_item("x", "ITEM_X", "SpecialSlot1"),
            special_item("y", "ITEM_Y", "SpecialSlot2"),
        ]);
        let mut raw = before.clone();
        move_in_special_slot(&mut raw, "POCKETS_CONT", "x", "SpecialSlot2", &db).expect("双向合法应互换");
        let items = raw.pointer("/characters/pmc/Inventory/items").unwrap().as_array().unwrap();
        assert_eq!(items.iter().find(|i| i["_id"] == "x").unwrap()["slotId"], "SpecialSlot2");
        let y = items.iter().find(|i| i["_id"] == "y").unwrap();
        assert_eq!(y["slotId"], "SpecialSlot1");
        assert_eq!(y["upd"], special_item("y", "ITEM_Y", "SpecialSlot2")["upd"]);
        assert_eq!(y["keep"], special_item("y", "ITEM_Y", "SpecialSlot2")["keep"]);

        // Y 从槽3去槽1：Y 合法，但 X 不能进槽3（被 ExcludedFilter 拒绝）→ 整个互换拒绝
        let before = special_raw(vec![
            special_item("x", "ITEM_X", "SpecialSlot1"),
            special_item("y", "ITEM_Y", "SpecialSlot3"),
        ]);
        let mut raw = before.clone();
        let err = move_in_special_slot(&mut raw, "POCKETS_CONT", "y", "SpecialSlot1", &db).unwrap_err();
        assert!(err.contains("无法互换"), "{}", err);
        assert_eq!(raw, before, "反向不合格时不得留下单边移动");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn move_in_special_slot_rejects_wrong_source_target_protection_and_dirty_data() {
        let (dir, db) = special_db();
        let base = special_raw(vec![
            special_item("x", "ITEM_X", "SpecialSlot1"),
            special_item("prot", "ITEM_PROT", "SpecialSlot2"),
        ]);
        let mut raw = base.clone();
        assert!(move_in_special_slot(&mut raw, "POCKETS_CONT", "NORMAL", "SpecialSlot1", &db).is_err(), "普通口袋物品不能走特殊槽换位");
        assert!(move_in_special_slot(&mut raw, "POCKETS_CONT", "x", "pocket2", &db).is_err(), "特殊槽物品不能被塞进口袋格");
        assert!(move_in_special_slot(&mut raw, "POCKETS_CONT", "x", "SpecialSlot9", &db).is_err(), "模板未声明的槽拒绝");
        assert!(move_in_special_slot(&mut raw, "OTHER_POCKETS", "x", "SpecialSlot2", &db).is_err(), "不属于本口袋容器的物品拒绝");
        assert!(move_in_special_slot(&mut raw, "POCKETS_CONT", "prot", "SpecialSlot3", &db).is_err(), "任务绑定件不搬");
        assert!(move_in_special_slot(&mut raw, "POCKETS_CONT", "x", "SpecialSlot2", &db).is_err(), "目标槽为绑定件不能换");
        assert_eq!(raw, base, "所有拒绝均不改内存档");

        let mut dup = special_raw(vec![
            special_item("x", "ITEM_X", "SpecialSlot1"),
            special_item("x", "ITEM_Y", "SpecialSlot3"),
        ]);
        let before = dup.clone();
        assert!(move_in_special_slot(&mut dup, "POCKETS_CONT", "x", "SpecialSlot2", &db).is_err(), "重复 id 停止");
        assert_eq!(dup, before);
        let mut dirty = special_raw(vec![
            special_item("x", "ITEM_X", "SpecialSlot1"),
            special_item("y1", "ITEM_Y", "SpecialSlot2"),
            special_item("y2", "ITEM_Y", "SpecialSlot2"),
        ]);
        let before = dirty.clone();
        assert!(move_in_special_slot(&mut dirty, "POCKETS_CONT", "x", "SpecialSlot2", &db).is_err(), "目标槽多件脏数据停止");
        assert_eq!(dirty, before);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn special_slot_operation_accepts_camel_case_payload() {
        let d: StashSaveData = serde_json::from_str(
            r#"{"ops":[{"op":"moveInSpecialSlot","id":"compass","slot":"SpecialSlot2"}]}"#,
        )
        .expect("特殊槽操作应接受 camelCase 输入");
        assert!(matches!(&d.ops[0], StashOp::MoveInSpecialSlot { id, slot } if id == "compass" && slot == "SpecialSlot2"));
    }

    // ———————— 跨父级单件转移（网格 / 口袋 / 特殊槽） ————————
    const TRANSFER_DB: &str = r#"{
      "STASH": { "_props": { "Width": 1, "Height": 1, "Grids": [
        { "_name": "hideout", "_props": { "cellsH": 4, "cellsV": 4 } } ] } },
      "BACKPACK": { "_props": { "Width": 2, "Height": 2, "Grids": [
        { "_name": "main", "_props": { "cellsH": 3, "cellsV": 3 } } ] } },
      "RIG": { "_props": { "Width": 2, "Height": 2, "Grids": [
        { "_name": "1", "_props": { "cellsH": 2, "cellsV": 1 } },
        { "_name": "2", "_props": { "cellsH": 2, "cellsV": 2 } } ] } },
      "POCKETS": { "_props": { "Width": 1, "Height": 1, "Grids": [
          { "_props": { "cellsH": 1, "cellsV": 1, "name": "pocket1" } },
          { "_props": { "cellsH": 1, "cellsV": 1, "name": "pocket2" } }
        ], "Slots": [
          { "_name": "SpecialSlot1", "_props": { "filters": [ { "Filter": ["NODE_A", "ITEM_Y"], "ExcludedFilter": [] } ] } },
          { "_name": "SpecialSlot2", "_props": { "filters": [ { "Filter": ["NODE_A", "ITEM_Y"], "ExcludedFilter": [] } ] } },
          { "_name": "SpecialSlot3", "_props": { "filters": [ { "Filter": ["NODE_A", "ITEM_Y"], "ExcludedFilter": ["ITEM_X"] } ] } }
        ] } },
      "BASE": { "_props": { "Width": 1, "Height": 1 } },
      "NODE_A": { "_parent": "BASE" },
      "ITEM_X": { "_parent": "NODE_A", "_props": { "Width": 2, "Height": 1, "StackMaxSize": 1 } },
      "ITEM_Y": { "_parent": "BASE", "_props": { "Width": 1, "Height": 1, "StackMaxSize": 1 } },
      "ITEM_TALL": { "_parent": "BASE", "_props": { "Width": 1, "Height": 2, "StackMaxSize": 1 } },
      "ITEM_BIG": { "_parent": "BASE", "_props": { "Width": 2, "Height": 2, "StackMaxSize": 1 } },
      "ITEM_PROT": { "_parent": "NODE_A", "_props": { "Width": 1, "Height": 1, "IsUnremovable": true } },
      "ITEM_ONLY": { "_parent": "NODE_A", "_props": { "Width": 1, "Height": 1, "IsSpecialSlotOnly": true } },
      "GUN": { "_parent": "BASE", "_props": { "Width": 2, "Height": 1, "RecoilForceUp": 80 } },
      "ARMOR": { "_parent": "BASE", "_props": { "Width": 2, "Height": 2 } },
      "PLATE": { "_parent": "BASE", "_props": { "Width": 1, "Height": 1 } }
    }"#;

    fn transfer_db() -> (String, ItemsDb) {
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("phx-transfer-db-{}", new_item_id(9)));
        fs::create_dir_all(dir.join("templates")).expect("建模板目录");
        crate::atomic::write_atomic(
            dir.join("templates").join("items.json"),
            TRANSFER_DB,
        )
        .expect("写模板");
        let db = ItemsDb::load_from(&dir, None);
        (dir.to_string_lossy().into_owned(), db)
    }

    fn transfer_raw(extra: Vec<Value>) -> Value {
        let mut items = vec![
            json!({ "_id": "STASH", "_tpl": "STASH", "parentId": "OUTSIDE" }),
            json!({ "_id": "EQUIP", "_tpl": "ITEM_Y", "parentId": "STASH", "slotId": "equipment" }),
            json!({ "_id": "POCKETS_CONT", "_tpl": "POCKETS", "parentId": "EQUIP", "slotId": "Pockets" }),
        ];
        items.extend(extra);
        json!({
            "characters": { "pmc": { "Inventory": {
                "stash": "STASH", "equipment": "EQUIP", "items": items
            }, "StashRowsBonusCount": 0 } },
            "outside": { "keep": [1, 2, 3] }
        })
    }

    fn t_item(id: &str, tpl: &str, parent: &str, slot: &str, loc: Option<Value>) -> Value {
        let mut it = json!({
            "_id": id, "_tpl": tpl, "parentId": parent, "slotId": slot,
            "upd": { "Repairable": { "Durability": 37.5, "MaxDurability": 80, "Canary": "keep" },
                     "StackObjectsCount": 1 },
            "keep": { "deep": [1, 2, 3] }
        });
        if let Some(l) = loc {
            it.as_object_mut().unwrap().insert("location".into(), l);
        }
        it
    }

    fn t_grid(id: &str, tpl: &str, x: i64, y: i64, vertical: bool) -> Value {
        t_item(id, tpl, "STASH", "hideout", Some(json!({
            "x": x, "y": y, "r": if vertical { "Vertical" } else { "Horizontal" }
        })))
    }

    fn t_sub(id: &str, tpl: &str, parent: &str, slot: &str, x: i64, y: i64, vertical: bool) -> Value {
        t_item(id, tpl, parent, slot, Some(json!({
            "x": x, "y": y, "r": if vertical { "Vertical" } else { "Horizontal" }
        })))
    }

    fn t_pocket(id: &str, tpl: &str, slot: &str) -> Value {
        t_item(id, tpl, "POCKETS_CONT", slot, Some(json!({ "x": 0, "y": 0, "r": "Horizontal" })))
    }

    fn t_special(id: &str, tpl: &str, slot: &str) -> Value {
        t_item(id, tpl, "POCKETS_CONT", slot, None)
    }

    fn t_grid_req(
        item: &str, from: &str, to: &str, slot: Option<&str>, x: i64, y: i64, rot: bool,
    ) -> StashTransferRequest {
        let mut dest = json!({ "x": x, "y": y, "rot": rot });
        if let Some(s) = slot {
            dest["slotId"] = json!(s);
        }
        serde_json::from_value(json!({
            "itemId": item, "fromParentId": from, "toParentId": to, "destination": dest
        }))
        .expect("camelCase 转移请求应可反序列化")
    }

    fn t_slot_req(item: &str, from: &str, to: &str, slot: &str) -> StashTransferRequest {
        serde_json::from_value(json!({
            "itemId": item, "fromParentId": from, "toParentId": to,
            "destination": { "slotId": slot }
        }))
        .expect("camelCase 槽位请求应可反序列化")
    }

    fn t_item_ref<'a>(raw: &'a Value, id: &str) -> &'a Value {
        raw.pointer("/characters/pmc/Inventory/items").unwrap().as_array().unwrap()
            .iter().find(|i| i["_id"] == id).unwrap()
    }

    fn t_count(raw: &Value) -> usize {
        raw.pointer("/characters/pmc/Inventory/items").unwrap().as_array().unwrap().len()
    }

    #[test]
    fn transfer_request_contract_is_camel_case_and_rejects_unknown_fields() {
        let req: StashTransferRequest = serde_json::from_str(
            r#"{"itemId":"a","fromParentId":"STASH","toParentId":"BOX","destination":{"slotId":"main","x":2,"y":1,"rot":true}}"#,
        ).unwrap();
        assert_eq!(req.item_id, "a");
        assert_eq!(req.from_parent_id, "STASH");
        assert_eq!(req.destination.slot_id.as_deref(), Some("main"));
        assert_eq!((req.destination.x, req.destination.y, req.destination.rot), (Some(2), Some(1), Some(true)));
        let slot: StashTransferRequest = serde_json::from_str(
            r#"{"itemId":"a","fromParentId":"P","toParentId":"P","destination":{"slotId":"SpecialSlot1"}}"#,
        ).unwrap();
        assert_eq!((slot.destination.x, slot.destination.y, slot.destination.rot), (None, None, None));
        assert!(serde_json::from_str::<StashTransferRequest>(
            r#"{"itemId":"a","fromParentId":"P","toParentId":"P","destination":{"slotId":"pocket1"},"ops":[]}"#,
        ).is_err(), "不接受随请求夹带 op 列表");
        assert!(serde_json::from_str::<StashTransferDestination>(
            r#"{"slotId":"pocket1","gridIndex":0}"#,
        ).is_err(), "不猜 gridIndex，只认模板原名");
    }

    #[test]
    fn transfer_moves_pocket_to_special_and_back_without_touching_other_data() {
        let (dir, db) = transfer_db();
        let before = transfer_raw(vec![
            t_pocket("normal", "ITEM_Y", "pocket1"),
            t_special("x", "ITEM_X", "SpecialSlot1"),
        ]);
        let mut raw = before.clone();
        let to_special = t_slot_req("normal", "POCKETS_CONT", "POCKETS_CONT", "SpecialSlot2");
        transfer_stash_item(&mut raw, "STASH", &to_special, &dir, &db).unwrap();
        assert_eq!(t_item_ref(&raw, "normal"), &t_special("normal", "ITEM_Y", "SpecialSlot2"));
        assert_eq!(t_item_ref(&raw, "x"), t_item_ref(&before, "x"));
        assert_eq!(raw["outside"], before["outside"]);
        assert_eq!(t_count(&raw), t_count(&before));

        let to_pocket = t_slot_req("normal", "POCKETS_CONT", "POCKETS_CONT", "pocket2");
        transfer_stash_item(&mut raw, "STASH", &to_pocket, &dir, &db).unwrap();
        assert_eq!(t_item_ref(&raw, "normal"), &t_pocket("normal", "ITEM_Y", "pocket2"));
        assert_eq!(t_item_ref(&raw, "x"), t_item_ref(&before, "x"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn transfer_special_to_special_is_bidirectional_and_special_only_stays_in_slots() {
        let (dir, db) = transfer_db();
        let before = transfer_raw(vec![
            t_special("x", "ITEM_X", "SpecialSlot1"),
            t_special("y", "ITEM_Y", "SpecialSlot2"),
            t_special("only", "ITEM_ONLY", "SpecialSlot3"),
        ]);
        let mut raw = before.clone();
        let req = t_slot_req("x", "POCKETS_CONT", "POCKETS_CONT", "SpecialSlot2");
        transfer_stash_item(&mut raw, "STASH", &req, &dir, &db).unwrap();
        assert_eq!(t_item_ref(&raw, "x"), &t_special("x", "ITEM_X", "SpecialSlot2"));
        assert_eq!(t_item_ref(&raw, "y"), &t_special("y", "ITEM_Y", "SpecialSlot1"));
        assert_eq!(t_item_ref(&raw, "only"), t_item_ref(&before, "only"));
        assert_eq!(raw["outside"], before["outside"]);
        assert_eq!(t_count(&raw), t_count(&before));

        // 只许留特殊槽的物品不能进普通格，但可在双向都合法的特殊槽间换位。
        let mut only = before.clone();
        for req in [
            t_slot_req("only", "POCKETS_CONT", "POCKETS_CONT", "pocket1"),
            t_grid_req("only", "POCKETS_CONT", "STASH", None, 1, 0, false),
        ] {
            let err = transfer_stash_item(&mut only, "STASH", &req, &dir, &db).unwrap_err();
            assert!(err.contains("只能留在特殊槽"), "{}", err);
            assert_eq!(only, before);
        }
        let ok = t_slot_req("only", "POCKETS_CONT", "POCKETS_CONT", "SpecialSlot2");
        transfer_stash_item(&mut only, "STASH", &ok, &dir, &db).unwrap();
        assert_eq!(t_item_ref(&only, "only")["slotId"], "SpecialSlot2");
        assert_eq!(t_item_ref(&only, "y")["slotId"], "SpecialSlot3");
        assert!(t_item_ref(&only, "only").get("location").is_none());

        // Y 从被排除 X 的槽 3 去槽 1：X 无法换回槽 3，必须整次拒绝，不留单边移动。
        let before = transfer_raw(vec![
            t_special("x", "ITEM_X", "SpecialSlot1"),
            t_special("y", "ITEM_Y", "SpecialSlot3"),
        ]);
        let mut bad = before.clone();
        let req = t_slot_req("y", "POCKETS_CONT", "POCKETS_CONT", "SpecialSlot1");
        let err = transfer_stash_item(&mut bad, "STASH", &req, &dir, &db).unwrap_err();
        assert!(err.contains("不符合目标特殊槽"), "{}", err);
        assert_eq!(bad, before);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn transfer_grid_repositions_and_rotates_without_normalizing_unknown_location_fields() {
        let (dir, db) = transfer_db();
        let mut tall = t_grid("tall", "ITEM_TALL", 0, 0, false);
        tall["location"]["custom"] = json!({"keep": true});
        let before = transfer_raw(vec![tall]);
        let mut raw = before.clone();
        let req = t_grid_req("tall", "STASH", "STASH", None, 2, 1, true);
        transfer_stash_item(&mut raw, "STASH", &req, &dir, &db).unwrap();
        let moved = t_item_ref(&raw, "tall");
        assert_eq!(moved["location"]["x"], 2);
        assert_eq!(moved["location"]["y"], 1);
        assert_eq!(moved["location"]["r"], "Vertical");
        assert_eq!(moved["location"]["custom"], json!({"keep": true}));
        assert_eq!(moved["upd"], before["characters"]["pmc"]["Inventory"]["items"][3]["upd"]);
        assert_eq!(moved["keep"], before["characters"]["pmc"]["Inventory"]["items"][3]["keep"]);
        assert_eq!(raw["outside"], before["outside"]);
        assert_eq!(t_count(&raw), t_count(&before));
        let back = t_grid_req("tall", "STASH", "STASH", None, 2, 1, false);
        transfer_stash_item(&mut raw, "STASH", &back, &dir, &db).unwrap();
        assert_eq!(t_item_ref(&raw, "tall")["location"]["r"], "Horizontal");
        assert_eq!(t_item_ref(&raw, "tall")["location"]["custom"], json!({"keep": true}));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn transfer_grid_swap_moves_b_to_source_anchor_keeping_b_orientation() {
        let (dir, db) = transfer_db();
        let before = transfer_raw(vec![
            t_grid("s", "ITEM_X", 0, 0, false),
            t_grid("b", "ITEM_TALL", 2, 0, false),
        ]);
        let mut raw = before.clone();
        let req = t_grid_req("s", "STASH", "STASH", None, 2, 0, true);
        transfer_stash_item(&mut raw, "STASH", &req, &dir, &db).unwrap();
        assert_eq!(t_item_ref(&raw, "s"), &t_grid("s", "ITEM_X", 2, 0, true));
        assert_eq!(t_item_ref(&raw, "b"), &t_grid("b", "ITEM_TALL", 0, 0, false));
        assert_eq!(t_count(&raw), t_count(&before));
        assert_eq!(raw["outside"], before["outside"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn transfer_grid_and_special_slot_swap_both_directions_and_roundtrip() {
        let (dir, db) = transfer_db();
        let before = transfer_raw(vec![
            t_grid("s", "ITEM_X", 0, 0, false),
            t_special("y", "ITEM_Y", "SpecialSlot2"),
        ]);
        let mut raw = before.clone();
        let req = t_slot_req("s", "STASH", "POCKETS_CONT", "SpecialSlot2");
        transfer_stash_item(&mut raw, "STASH", &req, &dir, &db).unwrap();
        assert_eq!(t_item_ref(&raw, "s"), &t_special("s", "ITEM_X", "SpecialSlot2"));
        assert_eq!(t_item_ref(&raw, "y"), &t_grid("y", "ITEM_Y", 0, 0, false));
        assert_eq!(t_count(&raw), t_count(&before));
        assert_eq!(raw["outside"], before["outside"]);

        let undo = t_slot_req("y", "STASH", "POCKETS_CONT", "SpecialSlot2");
        transfer_stash_item(&mut raw, "STASH", &undo, &dir, &db).unwrap();
        assert_eq!(raw, before, "交换再换回只恢复落位字段，其他数据全程原样");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn transfer_uses_exact_template_grids_for_nested_containers_and_multipage_rigs() {
        let (dir, db) = transfer_db();
        let before = transfer_raw(vec![
            t_grid("pack", "BACKPACK", 0, 0, false),
            t_sub("inpack", "ITEM_X", "pack", "main", 0, 0, false),
            t_grid("rig", "RIG", 2, 0, false),
        ]);
        let mut raw = before.clone();
        let req = t_grid_req("inpack", "pack", "rig", Some("2"), 1, 0, true);
        transfer_stash_item(&mut raw, "STASH", &req, &dir, &db).unwrap();
        assert_eq!(t_item_ref(&raw, "inpack"), &t_sub("inpack", "ITEM_X", "rig", "2", 1, 0, true));
        assert_eq!(t_item_ref(&raw, "pack"), t_item_ref(&before, "pack"));
        assert_eq!(t_item_ref(&raw, "rig"), t_item_ref(&before, "rig"));
        assert_eq!(t_count(&raw), t_count(&before));

        // RIG 的 "1" 只有一行：2×1 旋转成 1×2 越界；不能拿另一页的尺寸凑数。
        let before_reject = raw.clone();
        let too_tall = t_grid_req("inpack", "rig", "rig", Some("1"), 0, 0, true);
        let err = transfer_stash_item(&mut raw, "STASH", &too_tall, &dir, &db).unwrap_err();
        assert!(err.contains("超出仓库范围"), "{}", err);
        assert_eq!(raw, before_reject);

        let bad_grids = transfer_raw(vec![
            t_grid("pack", "BACKPACK", 0, 0, false),
            t_grid("rig", "RIG", 2, 0, false),
            t_grid("s", "ITEM_Y", 0, 2, false),
        ]);
        raw = bad_grids.clone();
        for req in [
            t_grid_req("s", "STASH", "rig", Some("9"), 0, 0, false),
            t_grid_req("s", "STASH", "pack", Some("hideout"), 0, 0, false),
            t_grid_req("s", "STASH", "pack", None, 0, 0, false),
            t_grid_req("s", "STASH", "EQUIP", Some("main"), 0, 0, false),
            t_grid_req("s", "STASH", "POCKETS_CONT", Some("main"), 0, 0, false),
            t_grid_req("s", "STASH", "STASH", Some("hideout"), 0, 0, false),
        ] {
            let err = transfer_stash_item(&mut raw, "STASH", &req, &dir, &db).unwrap_err();
            assert!(!err.is_empty());
            assert_eq!(raw, bad_grids, "拒绝 {}: {}", req.to_parent_id, err);
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn transfer_swaps_item_inside_backpack_with_a_container_from_stash_grid() {
        let (dir, db) = transfer_db();
        let before = transfer_raw(vec![
            t_grid("pack", "BACKPACK", 0, 0, false),
            t_sub("inpack", "ITEM_X", "pack", "main", 0, 0, false),
            t_grid("rig", "RIG", 2, 0, false),
        ]);
        let mut raw = before.clone();
        let req = t_grid_req("inpack", "pack", "STASH", None, 2, 0, true);
        transfer_stash_item(&mut raw, "STASH", &req, &dir, &db).unwrap();
        assert_eq!(t_item_ref(&raw, "inpack"), &t_grid("inpack", "ITEM_X", 2, 0, true));
        assert_eq!(t_item_ref(&raw, "rig"), &t_sub("rig", "RIG", "pack", "main", 0, 0, false));
        assert_eq!(t_item_ref(&raw, "pack"), t_item_ref(&before, "pack"));
        assert_eq!(t_count(&raw), t_count(&before));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn transfer_rejects_mutual_overlap_ancestor_cycles_and_self_containment() {
        let (dir, db) = transfer_db();
        let before = transfer_raw(vec![
            t_grid("s", "ITEM_X", 1, 0, false),
            t_grid("b", "ITEM_BIG", 0, 1, false),
        ]);
        let mut raw = before.clone();
        let req = t_grid_req("s", "STASH", "STASH", None, 0, 1, false);
        let err = transfer_stash_item(&mut raw, "STASH", &req, &dir, &db).unwrap_err();
        assert!(err.contains("互换后两件物品会重叠"), "{}", err);
        assert_eq!(raw, before);

        let before = transfer_raw(vec![
            t_grid("rigtop", "RIG", 0, 0, false),
            t_sub("inner", "BACKPACK", "rigtop", "2", 0, 0, false),
        ]);
        let mut raw = before.clone();
        let req = t_grid_req("rigtop", "STASH", "inner", Some("main"), 0, 0, false);
        let err = transfer_stash_item(&mut raw, "STASH", &req, &dir, &db).unwrap_err();
        assert!(err.contains("自己的后代容器"), "{}", err);
        assert_eq!(raw, before);
        let req = t_grid_req("rigtop", "STASH", "rigtop", Some("2"), 0, 0, false);
        let err = transfer_stash_item(&mut raw, "STASH", &req, &dir, &db).unwrap_err();
        assert!(err.contains("放进它自己"), "{}", err);
        assert_eq!(raw, before);

        let before = transfer_raw(vec![
            t_grid("pack", "BACKPACK", 0, 0, false),
            t_sub("s", "ITEM_Y", "pack", "main", 0, 0, false),
        ]);
        let mut raw = before.clone();
        let req = t_grid_req("s", "pack", "STASH", None, 0, 0, false);
        let err = transfer_stash_item(&mut raw, "STASH", &req, &dir, &db).unwrap_err();
        assert!(err.contains("包含该物品的容器与它互换"), "{}", err);
        assert_eq!(raw, before);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn transfer_rejects_weapons_protected_unknown_assembled_and_protected_target_without_mutation() {
        let (dir, db) = transfer_db();
        let check = |before: &Value, req: &StashTransferRequest, needle: &str| {
            let mut raw = before.clone();
            let err = transfer_stash_item(&mut raw, "STASH", req, &dir, &db).unwrap_err();
            assert!(err.contains(needle), "期望“{needle}”，实际：{err}");
            assert_eq!(raw, *before, "拒绝后原档（含未改的占位物品）必须原样");
        };
        let gun = transfer_raw(vec![t_grid("gun", "GUN", 0, 0, false)]);
        check(&gun, &t_grid_req("gun", "STASH", "STASH", None, 0, 2, false), "武器");
        let prot = transfer_raw(vec![t_grid("prot", "ITEM_PROT", 0, 0, false)]);
        check(&prot, &t_grid_req("prot", "STASH", "STASH", None, 0, 2, false), "任务或剧情绑定");
        let unknown = transfer_raw(vec![t_grid("mod", "MODDED", 0, 0, false)]);
        check(&unknown, &t_grid_req("mod", "STASH", "STASH", None, 0, 2, false), "不在当前物品库");
        let armor = transfer_raw(vec![
            t_grid("armor", "ARMOR", 0, 0, false),
            json!({ "_id": "plate", "_tpl": "PLATE", "parentId": "armor", "slotId": "Soft_armor_front", "keep": 7 }),
        ]);
        check(&armor, &t_grid_req("armor", "STASH", "STASH", None, 2, 0, false), "带子件");
        let occupied = transfer_raw(vec![
            t_grid("s", "ITEM_Y", 0, 0, false),
            t_grid("prot", "ITEM_PROT", 1, 0, false),
        ]);
        check(&occupied, &t_grid_req("s", "STASH", "STASH", None, 1, 0, false), "任务或剧情绑定");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn transfer_rejects_multi_overlap_bounds_stale_parent_and_malformed_destination() {
        let (dir, db) = transfer_db();
        let check = |before: &Value, req: &StashTransferRequest, needle: &str| {
            let mut raw = before.clone();
            let err = transfer_stash_item(&mut raw, "STASH", req, &dir, &db).unwrap_err();
            assert!(err.contains(needle), "期望“{needle}”，实际：{err}");
            assert_eq!(raw, *before);
        };
        let crowded = transfer_raw(vec![
            t_grid("s", "ITEM_BIG", 0, 2, false),
            t_grid("b1", "ITEM_TALL", 1, 0, false),
            t_grid("b2", "ITEM_TALL", 2, 0, false),
        ]);
        check(&crowded, &t_grid_req("s", "STASH", "STASH", None, 1, 0, false), "多件物品重叠");
        let one = transfer_raw(vec![t_grid("s", "ITEM_BIG", 0, 0, false)]);
        check(&one, &t_grid_req("s", "STASH", "STASH", None, 3, 0, false), "超出仓库范围");
        check(&one, &t_grid_req("s", "STASH", "STASH", None, -1, 0, false), "超出仓库范围");
        let normal = transfer_raw(vec![t_grid("s", "ITEM_Y", 0, 0, false)]);
        check(&normal, &t_grid_req("s", "OTHER", "STASH", None, 0, 2, false), "来源位置已经变化");
        let malformed: StashTransferRequest = serde_json::from_value(json!({
            "itemId": "s", "fromParentId": "STASH", "toParentId": "STASH",
            "destination": { "x": 1, "y": 2 }
        })).unwrap();
        check(&normal, &malformed, "同时提供 x、y、rot");
        let missing: StashTransferRequest = serde_json::from_value(json!({
            "itemId": "s", "fromParentId": "STASH", "toParentId": "STASH", "destination": {}
        })).unwrap();
        check(&normal, &missing, "必须提供网格坐标");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn transfer_rejects_dirty_occupancy_duplicate_ids_and_invalid_pockets() {
        let (dir, db) = transfer_db();
        let check = |before: &Value, req: &StashTransferRequest, needle: &str| {
            let mut raw = before.clone();
            let err = transfer_stash_item(&mut raw, "STASH", req, &dir, &db).unwrap_err();
            assert!(err.contains(needle), "期望“{needle}”，实际：{err}");
            assert_eq!(raw, *before);
        };
        let dirty = transfer_raw(vec![
            t_grid("s", "ITEM_Y", 0, 0, false),
            json!({ "_id": "dirty", "_tpl": "ITEM_Y", "parentId": "STASH", "slotId": "hideout" }),
        ]);
        check(&dirty, &t_grid_req("s", "STASH", "STASH", None, 1, 0, false), "位置数据异常");
        let duplicates = transfer_raw(vec![
            t_grid("dup", "ITEM_Y", 0, 0, false),
            t_grid("dup", "ITEM_Y", 2, 0, false),
        ]);
        check(&duplicates, &t_grid_req("dup", "STASH", "STASH", None, 1, 0, false), "编号重复");
        let wide = transfer_raw(vec![t_grid("s", "ITEM_X", 0, 0, false)]);
        check(&wide, &t_slot_req("s", "STASH", "POCKETS_CONT", "pocket1"), "只有 1×1");
        let normal = transfer_raw(vec![t_grid("s", "ITEM_Y", 0, 0, false)]);
        check(&normal, &t_slot_req("s", "STASH", "POCKETS_CONT", "pocket9"), "目标不是模板声明");
        check(&normal, &t_slot_req("s", "STASH", "POCKETS_CONT", "SpecialSlot9"), "没有声明这个特殊槽");
        check(&normal, &t_grid_req("s", "STASH", "POCKETS_CONT", None, 0, 0, false), "只接受 slotId");
        let legacy = transfer_raw(vec![t_special("s", "ITEM_Y", "SpecialSlot9")]);
        check(&legacy, &t_slot_req("s", "POCKETS_CONT", "POCKETS_CONT", "SpecialSlot2"), "没有声明这个特殊槽");
        let dirty_pocket = transfer_raw(vec![
            t_pocket("s", "ITEM_Y", "pocket1"),
            t_pocket("other", "ITEM_Y", "pocket1"),
        ]);
        check(&dirty_pocket, &t_grid_req("s", "POCKETS_CONT", "STASH", None, 0, 0, false), "来源槽位里不止一件");
        let _ = fs::remove_dir_all(&dir);
    }
}
