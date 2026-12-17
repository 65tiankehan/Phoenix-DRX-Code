//! 仓库整理 · 归箱与造箱的地基（P2 / P3）
//!
//! 口径（2026-12-02 与用户拍板）：
//! - **只认真实 `items.json`**：能补建的箱子一律是库里真有的 tpl，缺模板绝不凭想象造。
//! - 归箱判定照 EFT 规矩：物品模板沿 `_parent` 往上走，任一层出现在容器
//!   `Grids[0]._props.filters[].Filter` 里就算「收得进去」（真机验过：弹药箱收子弹、
//!   钱箱收卢布、手榴弹箱收手雷、医疗物品箱收医疗包）。
//! - 合并同类堆叠只合并 `StackMaxSize > 1` 且 `StackObjectsCount` 未满的组合，按堆叠上限拆。
//! - 一切以「先算后写」为前提：本模块只改内存里的 `Value`，不写盘、不备份（写盘在 organize.rs）。

use crate::stash::{new_item_id, ItemsDb};
use serde_json::{json, Value};
use std::collections::HashMap;

/// 容器 / 物品的模板元数据。只收整理要用的四个面：
/// 父级链、堆叠上限、第一个网格尺寸、第一个网格的过滤器。
#[derive(Default, Clone)]
pub struct TplMeta {
    parents: HashMap<String, String>,
    stack_max: HashMap<String, i64>,
    grids: HashMap<String, (i64, i64)>,
    filters: HashMap<String, Vec<String>>,
    /// 网格的 `ExcludedFilter`：命中即必须拒收（2026-12-03 事故后新增）
    excluded: HashMap<String, Vec<String>>,
    /// 模板自带 `Slots` 的槽位名（`Soft_armor_front`、`Groin`、`Front_plate`…）。
    /// 有槽位的模板是「穿戴件」（胸挂 / 防弹衣 / 头盔 / 背心），它们内部不是仓库那种
    /// 连续网格，槽位语义也跟箱子的 main/cartridges 完全不同 —— 体检要据此跳过。
    slot_names: HashMap<String, Vec<String>>,
    /// 全部网格的内格尺寸（胸挂是多网格，`Grids[0]` 只是其中一格）。
    grids_all: HashMap<String, Vec<(i64, i64)>>,
    /// 多网格容器的逐格规格（宽、高、该格接受的过滤器）；胸挂与口袋都走这条路径。
    grid_specs: HashMap<String, Vec<(i64, i64, Vec<String>)>>,
    /// 库里出现过的全部 tpl（含 Node 分类节点）。判断「库认不认识这件东西」用它，
    /// 不要拿 parents 猜 —— 有些模板没有 `_parent` 但有 `_props`。
    known: std::collections::HashSet<String>,
}

/// 武器的公共祖类（真实模板实测：AK 链 `5ac4cd10 → 5447b5f1 Item → 5422acb9 …`）
const WEAPON_CLASS: &str = "5422acb9af1c889c16000029";

impl TplMeta {
    /// 模板自身的祖先链（含自己，最多 12 层防御成环）
    fn chain(&self, tpl: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut cur = tpl.to_string();
        for _ in 0..12 {
            out.push(cur.clone());
            match self.parents.get(&cur) {
                Some(p) if p != &cur => cur = p.clone(),
                _ => break,
            }
        }
        out
    }

    /// 容器能不能收这件物品。
    ///
    /// 三道判定（按顺序）：
    /// 1. `ExcludedFilter` 命中 → 拒收（模板里全是空数组，但规则要在）；
    /// 2. **武器一律不进任何箱子** —— 2026-12-03 真机事故后加的硬规则。
    ///    枪的实际占地随配件变化（长消音器会把 2×5 撑成 3×5），模板里的
    ///    `Width/Height` 是裸枪尺寸，我们按它摆放，客户端一算成越界就把整把枪
    ///    丢进「整理台」。算得准需要配件偏移数据（运行时才有一半），所以宁可不放；
    /// 3. 沿 `_parent` 上溯命中过滤器即视为能收。
    pub fn allows(&self, container_tpl: &str, item_tpl: &str) -> bool {
        if self.is_weapon(item_tpl) {
            return false;
        }
        let ch = self.chain(item_tpl);
        if let Some(ex) = self.excluded.get(container_tpl) {
            if ch.iter().any(|t| ex.iter().any(|x| x == t)) {
                return false;
            }
        }
        let Some(f) = self.filters.get(container_tpl) else {
            return false;
        };
        if f.is_empty() {
            return false;
        }
        ch.iter().any(|t| f.iter().any(|x| x == t))
    }

    /// 这套库认不认识这个 tpl（含分类节点）。
    pub fn knows(&self, tpl: &str) -> bool {
        self.known.contains(tpl)
    }

    /// 是不是武器（祖先链命中武器公共祖类）
    pub fn is_weapon(&self, tpl: &str) -> bool {
        self.chain(tpl).iter().any(|t| t == WEAPON_CLASS)
    }

    /// 容器的内格尺寸（宽, 高）；没有网格返回 None
    pub fn grid_of(&self, tpl: &str) -> Option<(i64, i64)> {
        self.grids.get(tpl).copied()
    }

    pub fn stack_max(&self, tpl: &str) -> i64 {
        self.stack_max.get(tpl).copied().unwrap_or(1)
    }

    /// 这个模板是不是「穿戴件」（自带 `Slots`）。
    /// 多网格容器的逐格规格（宽、高、过滤器）；口袋与胸挂都走这条路径。
    pub fn grid_specs(&self, tpl: &str) -> Option<&Vec<(i64, i64, Vec<String>)>> {
        self.grid_specs.get(tpl)
    }

    /// 物品能否放进某个网格：过滤器为空视为不设限，否则沿祖先链命中即可。
    pub fn fits_filters(&self, filters: &[String], item_tpl: &str) -> bool {
        if filters.is_empty() {
            return true;
        }
        let ch = self.chain(item_tpl);
        ch.iter().any(|t| filters.iter().any(|x| x == t))
    }

    /// 真机撞出来的误报源：胸挂 / 防弹衣 / 头盔的槽位叫 `Soft_armor_front`、`Groin`、
    /// `Front_plate`，它们既不是箱子的 main/cartridges，也不是连续网格，
    /// 用箱子的口径去量必然报错，所以体检遇到它们要整块跳过。
    pub fn is_wearable(&self, tpl: &str) -> bool {
        self.slot_names
            .get(tpl)
            .map(|v| !v.is_empty())
            .unwrap_or(false)
    }
}

pub fn load_meta(db_dir: &str) -> TplMeta {
    // 走统一的库入口：命中缓存时不再碰磁盘（19 MB 的库被每页各读一遍是历史包袱）。
    // 这里仍然返回 owned 值，是为了不动既有调用方；需要零拷贝的调用方
    // 应该直接 `db::cached(dir)` 拿 `Arc<Database>` 借 `tpl`。
    match crate::db::cached(db_dir) {
        Ok(db) => db.tpl.clone(),
        Err(_) => TplMeta::default(),
    }
}

/// 从已经解析好的 `items.json` 建元数据。
///
/// 拆出来是为了让 `crate::db` 只读一次盘：19 MB 的库被解析两遍纯属浪费，
/// 以后所有「要模板事实」的模块都走 `db::cached(dir)`，不要自己再读文件。
pub fn load_meta_from_value(v: &Value) -> TplMeta {
    let mut meta = TplMeta {
        parents: HashMap::new(),
        stack_max: HashMap::new(),
        grids: HashMap::new(),
        filters: HashMap::new(),
        excluded: HashMap::new(),
        slot_names: HashMap::new(),
        grids_all: HashMap::new(),
        grid_specs: HashMap::new(),
        known: std::collections::HashSet::new(),
    };
    let Some(map) = v.as_object() else {
        return meta;
    };
    for (tpl, t) in map {
        meta.known.insert(tpl.clone());
        if let Some(p) = t.get("_parent").and_then(|x| x.as_str()) {
            meta.parents.insert(tpl.clone(), p.to_string());
        }
        let Some(props) = t.get("_props") else {
            continue;
        };
        if let Some(sm) = props.get("StackMaxSize").and_then(|x| x.as_f64()) {
            meta.stack_max.insert(tpl.clone(), sm as i64);
        }
        // 穿戴件的槽位（有无网格都要记，胸挂常常是多网格 + 槽位并存）。
        // 注意：真实模板里胸挂 `Slots[]._props._name` 常常是空串甚至没有该字段，
        // 所以「有没有槽位」只能按数组长度判断，不能按名字是否为空判断。
        if let Some(arr) = props.get("Slots").and_then(|x| x.as_array()) {
            let mut slots: Vec<String> = Vec::new();
            for slot in arr {
                let n = slot
                    .pointer("/_props/_name")
                    .and_then(|x| x.as_str())
                    .unwrap_or("");
                slots.push(n.to_string());
            }
            if !slots.is_empty() {
                meta.slot_names.insert(tpl.clone(), slots);
            }
        }
        let Some(g0) = props.pointer("/Grids/0/_props") else {
            continue;
        };
        // 多网格容器的全部内格与逐格过滤器：胸挂 12 块、口袋 4 块，
        // 只记 `Grids[0]` 会把其余几块当不存在（2026-12-04 踩过）。
        if let Some(arr) = props.get("Grids").and_then(|x| x.as_array()) {
            let mut all: Vec<(i64, i64)> = Vec::new();
            let mut specs: Vec<(i64, i64, Vec<String>)> = Vec::new();
            for g in arr {
                if let Some(p) = g.get("_props") {
                    let n = |k: &str| p.get(k).and_then(|x| x.as_f64()).unwrap_or(0.0) as i64;
                    let (w, h) = (n("cellsH"), n("cellsV"));
                    if w > 0 && h > 0 {
                        all.push((w, h));
                        let mut f: Vec<String> = Vec::new();
                        if let Some(fl) = p
                            .get("filters")
                            .and_then(|x| x.as_array())
                            .and_then(|a| a.first())
                            .and_then(|x| x.get("Filter"))
                            .and_then(|x| x.as_array())
                        {
                            for x in fl {
                                if let Some(s) = x.as_str() {
                                    f.push(s.to_string());
                                }
                            }
                        }
                        specs.push((w, h, f));
                    }
                }
            }
            if all.len() > 1 {
                meta.grids_all.insert(tpl.clone(), all);
                meta.grid_specs.insert(tpl.clone(), specs);
            }
        }
        let num = |k: &str| g0.get(k).and_then(|x| x.as_f64()).unwrap_or(0.0) as i64;
        let (cw, ch) = (num("cellsH"), num("cellsV"));
        if cw > 0 && ch > 0 {
            meta.grids.insert(tpl.clone(), (cw, ch));
        }
        let mut fl: Vec<String> = Vec::new();
        let mut ex: Vec<String> = Vec::new();
        if let Some(arr) = g0.get("filters").and_then(|x| x.as_array()) {
            for f in arr {
                if let Some(inner) = f.get("Filter").and_then(|x| x.as_array()) {
                    for id in inner {
                        if let Some(s) = id.as_str() {
                            fl.push(s.to_string());
                        }
                    }
                }
                if let Some(inner) = f.get("ExcludedFilter").and_then(|x| x.as_array()) {
                    for id in inner {
                        if let Some(s) = id.as_str() {
                            ex.push(s.to_string());
                        }
                    }
                }
            }
        }
        meta.filters.insert(tpl.clone(), fl);
        meta.excluded.insert(tpl.clone(), ex);
    }
    meta
}

/// 可补建的箱子：key → (真实 tpl, 中文名)。tpl 全部取自真实 `items.json`（2026-12-02 核对）。
pub const BOX_TYPES: &[(&str, &str, &str)] = &[
    ("ammo", "5aafbde786f774389d0cbc0f", "弹药箱"),
    ("money", "59fb016586f7746d0d4b423a", "钱箱"),
    ("grenade", "5e2af55f86f7746d4159f07c", "手榴弹箱"),
    ("meds", "5aafbcd986f7745e590fff23", "医疗物品箱"),
    ("items", "59fb042886f7746c5005a7b2", "物品箱"),
    ("weapon", "59fb023c86f7746d0d4b423c", "武器箱"),
    ("thicc", "5c0a840b86f7742ffa4f2482", "THICC 物品箱"),
    ("thiccWeapon", "5b6d9ce188a4501afc1b2b25", "THICC 武器箱"),
    ("keys", "59fafd4b86f7745ca07e1232", "钥匙包"),
    ("keycards", "619cbf9e0a7c3a1a2731940a", "钥匙卡夹"),
];

pub fn box_tpl(key: &str) -> Option<&'static str> {
    BOX_TYPES
        .iter()
        .find(|(k, _, _)| *k == key)
        .map(|(_, tpl, _)| *tpl)
}

fn items_mut(raw: &mut Value) -> Result<&mut Vec<Value>, String> {
    raw.pointer_mut("/characters/pmc/Inventory/items")
        .and_then(|v| v.as_array_mut())
        .ok_or_else(|| "Inventory.items 缺失".to_string())
}

fn count_of(it: &Value) -> i64 {
    it.pointer("/upd/StackObjectsCount")
        .and_then(|v| v.as_f64())
        .unwrap_or(1.0) as i64
}

fn set_count(it: &mut Value, n: i64) {
    if it.get("upd").is_none() {
        it["upd"] = json!({});
    }
    it["upd"]["StackObjectsCount"] = json!(n);
}

/// 合并顶层同类堆叠：同一 tpl、能叠、都没装满 → 按上限合并。
/// 返回实际消掉的物品件数（被并进来的条目从 items 里移除）。
pub fn merge_loose_stacks(raw: &mut Value, stash_id: &str, meta: &TplMeta) -> i64 {
    let Ok(items) = items_mut(raw) else {
        return 0;
    };
    // 按 tpl 收顶层物品的下标（只收可堆叠的）
    let mut groups: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, it) in items.iter().enumerate() {
        if it.get("parentId").and_then(|v| v.as_str()) != Some(stash_id) {
            continue;
        }
        let Some(tpl) = it.get("_tpl").and_then(|v| v.as_str()) else {
            continue;
        };
        if meta.stack_max(tpl) <= 1 {
            continue;
        }
        groups.entry(tpl.to_string()).or_default().push(i);
    }
    let mut dead: Vec<usize> = Vec::new();
    for (tpl, idxs) in groups {
        if idxs.len() < 2 {
            continue;
        }
        let max = meta.stack_max(&tpl).max(1);
        let mut pool: i64 = idxs.iter().map(|&i| count_of(&items[i])).sum();
        for &i in &idxs {
            let take = pool.min(max);
            pool -= take;
            if take > 0 {
                set_count(&mut items[i], take);
            } else {
                dead.push(i);
            }
        }
    }
    if dead.is_empty() {
        return 0;
    }
    dead.sort_unstable();
    let dead_set: std::collections::HashSet<usize> = dead.iter().copied().collect();
    let mut keep = Vec::with_capacity(items.len());
    for (i, it) in items.iter().enumerate() {
        if !dead_set.contains(&i) {
            keep.push(it.clone());
        }
    }
    *items = keep;
    dead.len() as i64
}

/// 缺箱补建：只针对 `keys` 里点到、且仓库里当前**一个都没有**的箱型。
/// 新建的箱子先落在 (0,0)，随后由整理器排位（它自己也是顶层物品）。
/// 返回新建件数。
pub fn create_missing_boxes(
    raw: &mut Value,
    stash_id: &str,
    db: &ItemsDb,
    keys: &[String],
    seq_start: u32,
) -> i64 {
    let Ok(items) = items_mut(raw) else {
        return 0;
    };
    let existing: std::collections::HashSet<String> = items
        .iter()
        .filter(|it| it.get("parentId").and_then(|v| v.as_str()) == Some(stash_id))
        .filter_map(|it| {
            it.get("_tpl")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
        })
        .collect();
    let mut made = 0i64;
    let mut seq = seq_start;
    for key in keys {
        let Some(tpl) = box_tpl(key) else { continue };
        if !db.entries.contains_key(tpl) {
            continue; // 真实库里没有这个模板 → 不造（诚实原则）
        }
        if existing.contains(tpl) {
            continue;
        }
        let id = new_item_id(seq);
        seq = seq.wrapping_add(1);
        items.push(json!({
            "_id": id,
            "_tpl": tpl,
            "parentId": stash_id,
            "slotId": "hideout",
            "location": { "x": 0, "y": 0, "r": "Horizontal" },
            "upd": { "StackObjectsCount": 1 }
        }));
        made += 1;
    }
    made
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::Path;

    /// 真库自检：过滤器判定必须靠祖先链 —— 这是「归箱会不会塞错东西」的唯一判据
    #[test]
    #[ignore]
    fn real_db_filters_use_ancestor_chain() {
        let dir = "E:/EFT/SPT_Runtime/SPT_Data/database";
        if !Path::new(dir).join("templates/items.json").exists() {
            eprintln!("跳过：本机没有真实物品库");
            return;
        }
        let meta = load_meta(dir);
        assert!(
            meta.parents.len() > 3000,
            "模板数不对：{}",
            meta.parents.len()
        );
        let ammo = "56dff061d2720bb5668b4567"; // PS 5.45x39
        let rifle = "5447a9cd4bdc2dbd208b4567"; // M4A1
        assert!(
            meta.allows("5aafbde786f774389d0cbc0f", ammo),
            "弹药箱应接收子弹"
        );
        assert!(
            !meta.allows("5aafbde786f774389d0cbc0f", rifle),
            "弹药箱不该接收步枪"
        );
        assert!(
            meta.allows("5c0a840b86f7742ffa4f2482", ammo),
            "THICC 物品箱应接收子弹"
        );
        assert!(
            meta.grid_of("5aafbde786f774389d0cbc0f").is_some(),
            "弹药箱应该有网格"
        );
        assert!(meta.stack_max(ammo) > 1, "子弹应该可堆叠");

        // 2026-12-03 事故后的硬规则：武器一律不进箱子。
        // 枪的实际占地随配件变化（裸枪模板是 2×5，装长消音器会撑大），我们按模板
        // 尺寸摆进去，客户端一算成越界就把整把枪丢进「整理台」——真机复现两次。
        assert!(
            !meta.allows("59fb042886f7746c5005a7b2", rifle),
            "物品箱不该接收步枪"
        );
        assert!(
            !meta.allows("59fb023c86f7746d0d4b423c", rifle),
            "武器箱也不该接收步枪"
        );
        assert!(
            !meta.allows("5b6d9ce188a4501afc1b2b25", rifle),
            "THICC 武器箱也不该接收步枪"
        );
        assert!(
            !meta.allows("5aafbcd986f7745e590fff23", rifle),
            "医疗箱不该接收步枪"
        );
        assert!(meta.is_weapon(rifle), "M4A1 应被判成武器");
        assert!(!meta.is_weapon(ammo), "子弹不是武器");

        // 钥匙包 / 钥匙卡夹（2026-12-05 新增）：各收各的，互不吞
        let key = "64ce572331dd890873175115"; // city_key41（钥匙 / KeyMechanical）
        let keycard = "6711039f9e648049e50b3307"; // item_keycard_opara_room_white（Keycard）
        assert!(
            meta.allows("59fafd4b86f7745ca07e1232", key),
            "钥匙包应接收钥匙"
        );
        assert!(
            !meta.allows("59fafd4b86f7745ca07e1232", rifle),
            "钥匙包不该接收步枪"
        );
        assert!(
            meta.grid_of("59fafd4b86f7745ca07e1232").is_some(),
            "钥匙包应该有网格"
        );
        assert!(
            meta.allows("619cbf9e0a7c3a1a2731940a", keycard),
            "钥匙卡夹应接收钥匙卡"
        );
        assert!(
            !meta.allows("619cbf9e0a7c3a1a2731940a", key),
            "钥匙卡夹不该接收普通钥匙"
        );
    }

    fn sample_raw() -> Value {
        json!({
            "characters": { "pmc": { "Inventory": {
                "stash": "STASH",
                "items": [
                    { "_id": "STASH", "_tpl": "stashtpl", "parentId": null },
                    { "_id": "A1", "_tpl": "ammoA", "parentId": "STASH", "slotId": "hideout",
                      "location": { "x": 0, "y": 0, "r": "Horizontal" },
                      "upd": { "StackObjectsCount": 40 } },
                    { "_id": "A2", "_tpl": "ammoA", "parentId": "STASH", "slotId": "hideout",
                      "location": { "x": 1, "y": 0, "r": "Horizontal" },
                      "upd": { "StackObjectsCount": 50 } }
                ]
            } } }
        })
    }

    #[test]
    fn merge_combines_identical_stacks_up_to_cap() {
        let mut meta = TplMeta::default();
        meta.stack_max.insert("ammoA".into(), 60);
        let mut raw = sample_raw();
        // 样本是 40 + 50 = 90 > 60：两堆装得下，一件都不该消失
        assert_eq!(merge_loose_stacks(&mut raw, "STASH", &meta), 0);
        let items = raw
            .pointer("/characters/pmc/Inventory/items")
            .unwrap()
            .as_array()
            .unwrap();
        let left: Vec<i64> = items
            .iter()
            .filter(|i| i["_tpl"] == "ammoA")
            .map(count_of)
            .collect();
        assert_eq!(left, vec![60, 30], "应重排成 60 + 30");

        // 40 + 10 = 50 ≤ 60：合成一堆，多出来的条目被移除
        let mut meta2 = TplMeta::default();
        meta2.stack_max.insert("ammoA".into(), 60);
        let mut raw2 = sample_raw();
        if let Some(arr) = raw2
            .pointer_mut("/characters/pmc/Inventory/items")
            .and_then(|v| v.as_array_mut())
        {
            for it in arr.iter_mut() {
                if it["_id"] == "A2" {
                    it["upd"]["StackObjectsCount"] = json!(10);
                }
            }
        }
        assert_eq!(
            merge_loose_stacks(&mut raw2, "STASH", &meta2),
            1,
            "50 应并成一堆"
        );
        let items2 = raw2
            .pointer("/characters/pmc/Inventory/items")
            .unwrap()
            .as_array()
            .unwrap();
        assert_eq!(items2.len(), 2, "STASH + 一堆");
        let left2: Vec<i64> = items2
            .iter()
            .filter(|i| i["_tpl"] == "ammoA")
            .map(count_of)
            .collect();
        assert_eq!(left2, vec![50]);
    }

    #[test]
    fn create_only_missing_selected_boxes() {
        let mut raw = sample_raw();
        let mut db = ItemsDb::default();
        db.entries.insert("tplAmmoBox".into(), Default::default());
        // 造一个能覆盖 box_tpl("ammo") 的假模板：直接借用真实 key 的 tpl 字符串
        let ammo_box = box_tpl("ammo").unwrap().to_string();
        db.entries.insert(ammo_box.clone(), Default::default());
        let keys = vec!["ammo".to_string(), "money".to_string()];
        let made = create_missing_boxes(&mut raw, "STASH", &db, &keys, 100);
        assert_eq!(made, 1, "只有 ammo 在物品库里有模板，money 没有 → 只造一个");
        let items = raw
            .pointer("/characters/pmc/Inventory/items")
            .unwrap()
            .as_array()
            .unwrap();
        assert!(items
            .iter()
            .any(|i| i["_tpl"] == ammo_box.as_str() && i["parentId"] == "STASH"));
        // 再跑一次：已经有一个了 → 不重复造
        assert_eq!(create_missing_boxes(&mut raw, "STASH", &db, &keys, 200), 0);
    }
}
