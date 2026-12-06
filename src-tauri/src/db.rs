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

/// 一次解析得到的库视图。字段全部只读；需要别的切片时在这里加，别自己读文件。
pub struct Database {
    /// 服务器根目录（`<SPT>/SPT_Data/database`）
    pub dir: String,
    /// 模板元数据：父链 / 堆叠 / 网格 / 过滤器 / 槽位
    pub tpl: TplMeta,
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
        let path = items_path(dir);
        let stamp = stamp_of(&path).ok_or_else(|| format!("找不到模板库：{}", path.display()))?;
        let txt = fs::read_to_string(&path).map_err(|e| format!("读模板库失败：{e}"))?;
        let v: Value = serde_json::from_str(&txt).map_err(|e| format!("模板库不是合法 JSON：{e}"))?;
        let map = v.as_object().ok_or_else(|| "模板库顶层不是对象".to_string())?;

        let tpl_count = map.len();
        let node_count = map
            .values()
            .filter(|t| t.get("_type").and_then(|x| x.as_str()) == Some("Node"))
            .count();

        Ok(Database {
            dir: dir.to_string(),
            tpl: boxes::load_meta_from_value(&v),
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
        let dir = temp_db("count", r#"{"n1":{"_type":"Node"},"a":{"_parent":"n1"},"b":{"_props":{}}}"#);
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
}
