//! 数据库入口（0.4.0 地基的第一块）。
//!
//! 为什么要有这个模块：`templates/items.json` 是 19 MB 的库，历史上被 20 多个模块
//! 各自 `fs::read_to_string` + 各自解析，改一次读取口径就要改二十处。这里立一条规矩：
//!
//! **要模板事实，只走 `db::cached(dir)`；不许再自己拼 `templates/items.json` 的路径。**
//!
//! 失效判据（`docs/design/存档语义层.md` §2.0）：`(mtime, size)` 变了就重建。
//! 缓存是进程内的，不落盘 —— 落盘索引是 T3 的事，落盘那份带版本与快照指纹。
//!
//! 注意：这里只做「读一次、解析一次、给只读引用」，不承担任何写档职责。

use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

use crate::boxes::{self, TplMeta};

/// 库文件的规模指纹：够用来判「换了一套库」，不做内容哈希（19 MB 每次哈希太贵）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub mtime_ms: u128,
    pub size: u64,
}

/// 一个槽位的事实。迁移补板、体检校验都按这里说话。
#[derive(Clone, Debug, Default)]
pub struct SlotFact {
    /// `Slots[]._name`（真库位置，如 "Front_plate"；旧写法 `_props._name` 也兜底认）
    pub name: String,
    /// 该槽接受哪些模板（`filters[].Filter` 全部条目，不只取第 0 组）
    pub filters: Vec<String>,
    /// `ExcludedFilter`：命中即拒
    pub excluded: Vec<String>,
    pub required: bool,
}

/// 迁移与图鉴要用的模板事实投影。
///
/// 为什么单开一份而不是塞进 [`TplMeta`]：`TplMeta` 只收整理要的四面（父链/堆叠/网格/过滤器），
/// 而迁移还要名字、占地、护甲等级、槽位清单。两块都从**同一次** `items.json` 解析里抽，
/// 谁都不许再去读第二次盘。
#[derive(Default, Clone)]
pub struct TplFacts {
    /// 库里全部模板 id（含分类节点）
    pub known: HashSet<String>,
    /// tpl → 本地化名（没有 locales 时回落到 `_props.Name` 原文）
    pub names: HashMap<String, String>,
    /// tpl → 占地 (Width, Height)
    pub sizes: HashMap<String, (i64, i64)>,
    /// tpl → 直系父模板
    pub parents: HashMap<String, String>,
    /// tpl → `_props.armorClass`（护甲等级；插板也有）
    pub armor_class: HashMap<String, i64>,
    /// tpl → `_props.MaxDurability`
    pub max_durability: HashMap<String, i64>,
    /// tpl → `_props.StackMaxSize`
    pub stack_max: HashMap<String, i64>,
    /// tpl → 槽位清单（带每槽的过滤器）
    pub slots: HashMap<String, Vec<SlotFact>>,
    /// tpl → 容器首个网格 (cellsH, cellsV)（枪不进箱的判据）
    pub grids: HashMap<String, (i64, i64)>,
}

impl TplFacts {
    pub fn knows(&self, tpl: &str) -> bool {
        self.known.contains(tpl)
    }

    pub fn name(&self, tpl: &str) -> Option<&str> {
        self.names.get(tpl).map(|s| s.as_str())
    }

    pub fn size(&self, tpl: &str) -> Option<(i64, i64)> {
        self.sizes.get(tpl).copied()
    }

    pub fn armor_class_of(&self, tpl: &str) -> i64 {
        self.armor_class.get(tpl).copied().unwrap_or(0)
    }

    pub fn max_durability_of(&self, tpl: &str) -> i64 {
        self.max_durability.get(tpl).copied().unwrap_or(0)
    }

    pub fn stack_max_of(&self, tpl: &str) -> i64 {
        self.stack_max.get(tpl).copied().unwrap_or(1)
    }

    /// 模板自己声明的槽位；没有槽位返回空切片（容器网格不走这条）。
    pub fn slots_of(&self, tpl: &str) -> &[SlotFact] {
        self.slots.get(tpl).map(|v| v.as_slice()).unwrap_or(&[])
    }

    /// 「可穿戴件」：模板声明了至少一个槽位。
    pub fn is_wearable(&self, tpl: &str) -> bool {
        self.slots.get(tpl).map(|v| !v.is_empty()).unwrap_or(false)
    }

    /// 「插板候选」：自带护甲等级与耐久上限的实物（硬板 / 软衬 / 头盔板都算）。
    pub fn is_plate_tpl(&self, tpl: &str) -> bool {
        self.armor_class_of(tpl) > 0 && self.max_durability_of(tpl) > 0
    }

    /// 祖先链（含自己，最多 12 层防御成环）。
    pub fn chain(&self, tpl: &str) -> Vec<String> {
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

    /// 直系父模板
    pub fn parent_of(&self, tpl: &str) -> Option<&str> {
        self.parents.get(tpl).map(|s| s.as_str())
    }

    /// 容器网格；不在容器名单里返回 None。
    pub fn grid_of(&self, tpl: &str) -> Option<(i64, i64)> {
        self.grids.get(tpl).copied()
    }

    /// 武器判据：祖先链命中武器分类节点。与 `boxes::is_weapon` 同口径。
    pub fn is_weapon(&self, tpl: &str) -> bool {
        self.chain(tpl)
            .iter()
            .any(|a| a == "5422acb9af1c889c16000029")
    }
}

/// 从已解析的 `items.json` 抽迁移事实。调用方只许从 `Database::load` 里调，别自己解析。
pub fn facts_from_value(v: &Value) -> TplFacts {
    let mut out = TplFacts::default();
    let Some(map) = v.as_object() else {
        return out;
    };
    for (tpl, t) in map {
        out.known.insert(tpl.clone());
        if let Some(p) = t.get("_parent").and_then(|x| x.as_str()) {
            out.parents.insert(tpl.clone(), p.to_string());
        }
        // 名字键：本地化表里叫 `<tpl> Name`，locales 缺失时先拿它顶上。
        if let Some(n) = t.pointer("/_props/Name").and_then(|x| x.as_str()) {
            if !n.is_empty() {
                out.names.insert(tpl.clone(), n.to_string());
            }
        }
        let Some(props) = t.get("_props") else {
            continue;
        };
        // 老库（3.5.1 这一代）把 armorClass 这类数值写成字符串 "6"，新库是数字 6：
        // 两种都要认，否则旧件等级一律读成 0，插板一个都补不出来。
        let num = |k: &str| {
            props
                .get(k)
                .and_then(|x| {
                    x.as_f64()
                        .or_else(|| x.as_i64().map(|v| v as f64))
                        .or_else(|| x.as_str().and_then(|s| s.trim().parse::<f64>().ok()))
                })
                .map(|x| x as i64)
        };
        if let Some(w) = num("Width") {
            if let Some(h) = num("Height") {
                if w > 0 && h > 0 {
                    out.sizes.insert(tpl.clone(), (w, h));
                }
            }
        }
        if let Some(c) = num("armorClass") {
            out.armor_class.insert(tpl.clone(), c);
        }
        if let Some(d) = num("MaxDurability") {
            out.max_durability.insert(tpl.clone(), d);
        }
        if let Some(s) = num("StackMaxSize") {
            out.stack_max.insert(tpl.clone(), s.max(1));
        }
        if let Some(g) = props.pointer("/Grids/0/_props").and_then(|x| x.as_object()) {
            let h = g.get("cellsH").and_then(|x| x.as_f64());
            let v = g.get("cellsV").and_then(|x| x.as_f64());
            if let (Some(h), Some(v)) = (h, v) {
                if h as i64 > 0 && v as i64 > 0 {
                    out.grids.insert(tpl.clone(), (h as i64, v as i64));
                }
            }
        }
        if let Some(arr) = props.get("Slots").and_then(|x| x.as_array()) {
            let mut slots: Vec<SlotFact> = Vec::new();
            for slot in arr {
                let sp = slot.get("_props");
                // 真库里槽名挂在槽对象自己身上（`Slots[]._name`，如 "Front_plate"）；
                // `_props._name` 是旧写法/测试夹具用的位置，两处都认，先看真库那处。
                let name = slot
                    .get("_name")
                    .and_then(|x| x.as_str())
                    .or_else(|| sp.and_then(|p| p.get("_name")).and_then(|x| x.as_str()))
                    .unwrap_or("")
                    .to_string();
                let mut fact = SlotFact {
                    name,
                    required: sp
                        .and_then(|p| p.get("required"))
                        .and_then(|x| x.as_bool())
                        .or_else(|| slot.get("_required").and_then(|x| x.as_bool()))
                        .unwrap_or(false),
                    ..Default::default()
                };
                if let Some(groups) = sp.and_then(|p| p.get("filters")).and_then(|x| x.as_array()) {
                    for g in groups {
                        for key in ["Filter", "ExcludedFilter"] {
                            let dst = if key == "Filter" {
                                &mut fact.filters
                            } else {
                                &mut fact.excluded
                            };
                            if let Some(ids) = g.get(key).and_then(|x| x.as_array()) {
                                for id in ids {
                                    if let Some(s) = id.as_str() {
                                        if !dst.iter().any(|x| x == s) {
                                            dst.push(s.to_string());
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                slots.push(fact);
            }
            if !slots.is_empty() {
                out.slots.insert(tpl.clone(), slots);
            }
        }
    }
    out
}

/// 把 `<dir>/locales/global/en.json` 的正名贴回 `names`。
///
/// 为什么非要本地化表：`_props.Name` 是键（`<tpl> Name`），跨版本换了 tpl 键也跟着换，
/// 拿它当同名判据等于永远匹配不到。真名（"6B13 assault armor"）才是 R2 换号的绳。
fn attach_names(facts: &mut TplFacts, dir: &str) {
    let p = Path::new(dir)
        .join("locales")
        .join("global")
        .join("en.json");
    let Ok(text) = fs::read_to_string(&p) else {
        return;
    };
    let Ok(v) = serde_json::from_str::<Value>(&text) else {
        return;
    };
    let Some(map) = v.as_object() else {
        return;
    };
    for (k, val) in map {
        if let Some(tpl) = k.strip_suffix(" Name") {
            if let Some(s) = val.as_str() {
                if !s.is_empty() {
                    facts.names.insert(tpl.to_string(), s.to_string());
                }
            }
        }
    }
}

/// 一次解析得到的库视图。字段全部只读；需要别的切片时在这里加，别自己读文件。
pub struct Database {
    /// 服务器根目录（`<SPT>/SPT_Data/database`）
    pub dir: String,
    /// 模板元数据：父链 / 堆叠 / 网格 / 过滤器 / 槽位
    pub tpl: TplMeta,
    /// 迁移 / 图鉴要用的模板事实（名字、占地、护甲等级、槽位过滤器）
    pub facts: TplFacts,
    /// 顶层条目数（含 `_type == "Node"` 的分类节点）
    pub tpl_count: usize,
    /// 真物品数（顶层条目减去 Node）
    pub item_count: usize,
    /// 分类节点数
    pub node_count: usize,
    /// 建库时的规模指纹
    pub stamp: Stamp,
}

fn items_path(dir: &str) -> PathBuf {
    Path::new(dir).join("templates").join("items.json")
}

/// 库的摆法有两种，都要认：
///
/// - 真实 SPT 安装：`<database>/templates/items.json` + `<database>/locales/global/en.json`
/// - 语料仓：`<版本>/items.json` + `<版本>/db/locales/global/en.json`
///   （其中 `<版本>/db/templates/items.json` 往往只是十几行的占位，不能当库读）
///
/// 返回（真正的 items.json，本地化文件的基准目录）。几个候选同时存在时取最大的那个：
/// 占位只有几百字节，真库是 MB 级 —— 这比死抠文件名更稳，测试里的小库也照样认。
fn locate(dir: &str) -> Option<(PathBuf, String)> {
    let root = Path::new(dir).to_path_buf();
    let cands = [
        items_path(dir),
        root.join("items.json"),
        root.join("db").join("templates").join("items.json"),
        root.join("db").join("items.json"),
    ];
    let path = cands
        .into_iter()
        .filter_map(|p| p.metadata().ok().map(|m| (m.len(), m.is_file(), p)))
        .filter(|(_, is_file, _)| *is_file)
        .max_by_key(|(len, _, _)| *len)
        .map(|(_, _, p)| p)?;
    let base = [root.clone(), root.join("db")]
        .into_iter()
        .find(|b| b.join("locales").join("global").join("en.json").is_file())
        .unwrap_or(root);
    Some((path, base.to_string_lossy().to_string()))
}

fn stamp_of(path: &Path) -> Option<Stamp> {
    let meta = path.metadata().ok()?;
    let modified = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some(Stamp {
        mtime_ms: modified.as_millis(),
        size: meta.len(),
    })
}

impl Database {
    /// 从数据库目录读一次、解析一次。
    ///
    /// 目录里没有 `templates/items.json` 会返回 Err —— 调用方要么把它当「这套库不完整」
    /// 报给用户，要么在测试里造一个临时库；**不要**在调用处吞掉错误假装成功。
    pub fn load(dir: &str) -> Result<Database, String> {
        let (path, base) = locate(dir).ok_or_else(|| {
            format!(
                "找不到模板库：{}（也不在 {} 或 db/ 下）",
                items_path(dir).display(),
                dir
            )
        })?;
        let stamp = stamp_of(&path).ok_or_else(|| format!("找不到模板库：{}", path.display()))?;
        let txt = fs::read_to_string(&path).map_err(|e| format!("读模板库失败：{e}"))?;
        let v: Value =
            serde_json::from_str(&txt).map_err(|e| format!("模板库不是合法 JSON：{e}"))?;
        let map = v
            .as_object()
            .ok_or_else(|| "模板库顶层不是对象".to_string())?;

        let tpl_count = map.len();
        let node_count = map
            .values()
            .filter(|t| t.get("_type").and_then(|x| x.as_str()) == Some("Node"))
            .count();

        let mut facts = facts_from_value(&v);
        attach_names(&mut facts, &base);

        Ok(Database {
            dir: base,
            tpl: boxes::load_meta_from_value(&v),
            facts,
            tpl_count,
            item_count: tpl_count.saturating_sub(node_count),
            node_count,
            stamp,
        })
    }

    /// 磁盘上的库还是不是当初那一份。
    pub fn is_fresh(&self) -> bool {
        stamp_of(&items_path(&self.dir))
            .map(|s| s == self.stamp)
            .unwrap_or(false)
    }

    /// 指纹的字符串形式，写进落盘索引与报告页。
    #[allow(dead_code)] // T3 报告页与落盘索引会用到
    pub fn fingerprint(&self) -> String {
        format!("{}:{}", self.stamp.mtime_ms, self.stamp.size)
    }
}

static CACHE: Mutex<Option<Arc<Database>>> = Mutex::new(None);

/// 取当前库的只读视图；换目录或换库自动重建。
///
/// 返回 `Arc` 而不是引用，是为了让调用方可以跨 await / 跨线程拿着它，
/// 同时又不把锁暴露出去。
pub fn cached(dir: &str) -> Result<Arc<Database>, String> {
    let mut guard = CACHE.lock().map_err(|_| "数据库缓存锁被污染".to_string())?;

    let rebuild = match guard.as_ref() {
        Some(db) => db.dir != dir || !db.is_fresh(),
        None => true,
    };

    if rebuild {
        *guard = Some(Arc::new(Database::load(dir)?));
    }

    guard
        .as_ref()
        .map(Arc::clone)
        .ok_or_else(|| "数据库缓存异常".to_string())
}

/// 库文件的原文。给还在自己解析 JSON 的老模块做过渡：读盘只有这一处，
/// 解析仍留在调用方（它们要的是各自那几列，不是整份 Value）。
pub fn raw_text<P: AsRef<Path>>(dir: P) -> Result<String, String> {
    let path = dir.as_ref().join("templates").join("items.json");
    fs::read_to_string(&path).map_err(|e| format!("读模板库失败：{e}"))
}

/// 取当前库的原始 JSON（`tpl -> TarkovItem` 字典）。
///
/// 给「需要模板里任意字段」的老模块留的过渡口：它不缓存 Value（19 MB 解析成
/// `Value` 要上百 MB 常驻，桌面端不能这么占），只在调用时读一次。
/// **新代码不要用它** —— 需要什么事实就在 `Database` 上加投影字段，
/// 让内存占用跟着真实需求走，而不是跟着库的大小走。
#[allow(dead_code)] // 过渡口：老模块若需要整份 Value 再用，当前调用方都走 raw_text
pub fn raw(dir: &str) -> Result<Value, String> {
    let path = items_path(dir);
    let txt = fs::read_to_string(&path).map_err(|e| format!("读模板库失败：{e}"))?;
    serde_json::from_str(&txt).map_err(|e| format!("模板库不是合法 JSON：{e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_db(tag: &str, body: &str) -> String {
        let dir = std::env::temp_dir().join(format!("phx-db-{tag}-{}", std::process::id()));
        let tpl_dir = dir.join("templates");
        fs::create_dir_all(&tpl_dir).expect("建临时库目录");
        fs::write(tpl_dir.join("items.json"), body).expect("写临时 items.json");
        dir.to_string_lossy().to_string()
    }

    /// 分类节点与真物品要分开计数：图鉴里的条目数是 item_count，不是 tpl_count。
    #[test]
    fn counts_nodes_and_items_separately() {
        let dir = temp_db(
            "count",
            r#"{"n1":{"_type":"Node"},"a":{"_parent":"n1"},"b":{"_props":{}}}"#,
        );
        let db = Database::load(&dir).expect("应能建库");
        assert_eq!(db.tpl_count, 3);
        assert_eq!(db.node_count, 1);
        assert_eq!(db.item_count, 2);
        assert!(db.is_fresh());
        let _ = fs::remove_dir_all(&dir);
    }

    /// 库换了就必须失效 —— 否则「换了 SPT 版本还拿旧索引」会变成幽灵问题。
    #[test]
    fn cache_rebuilds_when_library_changes() {
        let dir = temp_db("stale", r#"{"a":{}}"#);
        let first = cached(&dir).expect("第一次建库");
        assert_eq!(first.tpl_count, 1);

        // 追加一个空格：大小变了，mtime 也可能没变 —— 所以判据必须带 size。
        let path = items_path(&dir);
        let mut body = fs::read_to_string(&path).expect("读回");
        body.push(' ');
        fs::write(&path, body).expect("改库");

        let second = cached(&dir).expect("重建");
        assert_ne!(first.stamp, second.stamp, "换库后指纹必须变化");
        assert!(second.is_fresh());
        let _ = fs::remove_dir_all(&dir);
    }

    /// 真库自检：条目数写死一个下限而不是精确值，避免以后 SPT 小版本加减一两件就红。
    #[test]
    #[ignore]
    fn real_database_loads() {
        let dir = "E:/EFT/SPT_Runtime/SPT_Data/database";
        if !Path::new(dir).join("templates/items.json").exists() {
            eprintln!("跳过：本机没有真实物品库");
            return;
        }
        let db = Database::load(dir).expect("真实库应能建库");
        assert!(db.tpl_count > 4000, "模板数不对：{}", db.tpl_count);
        assert!(db.item_count > 3000, "物品数不对：{}", db.item_count);
        assert!(db.is_fresh());
    }

    /// 守位（T6）：除了本模块，生产代码里不许再出现「自己拼 templates/items.json 路径」。
    /// 文档注释里提到文件名不算（那是解释），`join("templates/items.json")` 才算。
    #[test]
    fn only_db_module_joins_the_items_json_path() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut offenders: Vec<String> = Vec::new();
        for entry in std::fs::read_dir(&dir)
            .expect("读 src 目录")
            .filter_map(|e| e.ok())
        {
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("rs") {
                continue;
            }
            let name = path.file_name().unwrap().to_string_lossy().to_string();
            if name == "db.rs" {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            let prod = text.split("\n#[cfg(test)]").next().unwrap_or("");
            if prod.contains("join(\"templates/items.json\")") {
                offenders.push(name);
            }
        }
        assert!(
            offenders.is_empty(),
            "这些模块又自己拼 items.json 路径了，改用 crate::db::cached：{offenders:?}"
        );
    }
}
