//! 内容索引（0.4.0 地基第二块）：把「这套库 + 这份档案」摊成一份可落盘的只读索引。
//!
//! 它回答三个问题，别的一概不管：
//! 1. 这套库里认得出多少东西（模板数 / 物品数）；
//! 2. 这份档案里有多少件东西**库不认识**（mod 物品、被删掉的模板）；
//! 3. 库里有多少「同名同尺寸但不同模板」的疑似重复（给孤儿映射与后续迁移做候选）。
//!
//! 落盘位置：`%APPDATA%\com.phoenix.drx\index\<档案id>.json`。
//! 失效判据：库的 `(mtime,size)` 指纹 + 档案的 `(mtime,size)` 都变了才重建；
//! 只读，不碰档案本体。

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::PathBuf;
use std::time::Instant;
use tauri::{AppHandle, Manager};

use crate::atomic::write_atomic;
use crate::character::database_dir;
use crate::profile::{get_current_profile_id, profiles_dir};

/// 库不认识的条目（同一 tpl 出现多次只算一行，`count` 记件数）
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UnknownTpl {
    pub tpl: String,
    pub count: usize,
    /// 第一次出现时它的父级（多为容器 id），帮用户判断它是哪堆东西里的
    pub parent: Option<String>,
}

/// 库里「名字 + 占地」撞车但模板不同的候选（最多保留 200 组）
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DupCandidate {
    pub name: String,
    pub tpls: Vec<String>,
}

/// 用户手工指定的映射：把库里不认识的 tpl 指到一件库认识的模板
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MappedTpl {
    pub tpl: String,
    pub target: String,
    pub count: usize,
}

/// 报告主体：既是要落盘的内容，也是发给前端的结构
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexReport {
    pub profile: String,
    pub db_fingerprint: String,
    pub profile_fingerprint: String,
    /// 当前手工映射表的签名；映射改了，即使档案与数据库未变也不能沿用旧索引
    #[serde(default)]
    pub overrides_fingerprint: String,
    /// 建索引花的时间（毫秒），给「这张表到底贵不贵」留证据
    pub built_ms: u64,
    /// 这次是命中缓存还是现建
    pub from_cache: bool,
    pub tpl_count: usize,
    pub item_count: usize,
    /// 档案里出现的不同 tpl 数
    pub used_tpl_count: usize,
    /// 其中库认识的
    pub known_tpl_count: usize,
    pub unknown: Vec<UnknownTpl>,
    /// 已由用户手工指定的未知项（写进 overrides，只改索引不改档案）
    pub mapped: Vec<MappedTpl>,
    pub dups: Vec<DupCandidate>,
    /// 落盘路径（前端只显示，不编辑）
    pub path: String,
}

fn index_dir(app: &AppHandle) -> Option<PathBuf> {
    Some(app.path().app_data_dir().ok()?.join("index"))
}

fn stamp_of(path: &std::path::Path) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    let mtime = meta
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_millis();
    Some(format!("{}:{}", mtime, meta.len()))
}

/// 收集档案里所有 `_tpl`（含子件），按 tpl 聚合件数与首个父级。
fn collect_used(root: &serde_json::Value) -> (HashMap<String, usize>, HashMap<String, String>) {
    let mut counts: HashMap<String, usize> = HashMap::new();
    let mut parent_of: HashMap<String, String> = HashMap::new();

    fn walk(v: &serde_json::Value, counts: &mut HashMap<String, usize>, parent_of: &mut HashMap<String, String>) {
        match v {
            serde_json::Value::Object(map) => {
                if let Some(tpl) = map.get("_tpl").and_then(|x| x.as_str()) {
                    *counts.entry(tpl.to_string()).or_insert(0) += 1;
                    if let Some(p) = map.get("parentId").and_then(|x| x.as_str()) {
                        parent_of.entry(tpl.to_string()).or_insert_with(|| p.to_string());
                    }
                }
                for child in map.values() {
                    walk(child, counts, parent_of);
                }
            }
            serde_json::Value::Array(arr) => {
                for child in arr {
                    walk(child, counts, parent_of);
                }
            }
            _ => {}
        }
    }

    walk(root, &mut counts, &mut parent_of);
    (counts, parent_of)
}

/// 库内「同名 + 同占地」的多模板组，给孤儿映射当候选池。
fn dup_candidates(db: &serde_json::Value) -> Vec<DupCandidate> {
    let Some(map) = db.as_object() else {
        return Vec::new();
    };
    let mut groups: BTreeMap<(String, i64, i64), Vec<String>> = BTreeMap::new();
    for (tpl, entry) in map {
        let name = entry
            .pointer("/_props/Name")
            .and_then(|x| x.as_str())
            .unwrap_or("");
        if name.is_empty() {
            continue;
        }
        let w = entry.pointer("/_props/Width").and_then(|x| x.as_i64()).unwrap_or(1);
        let h = entry.pointer("/_props/Height").and_then(|x| x.as_i64()).unwrap_or(1);
        groups
            .entry((name.to_string(), w, h))
            .or_default()
            .push(tpl.clone());
    }
    groups
        .into_iter()
        .filter(|(_, tpls)| tpls.len() > 1)
        .map(|((name, _, _), mut tpls)| {
            tpls.sort();
            tpls.truncate(12);
            DupCandidate { name, tpls }
        })
        .take(200)
        .collect()
}

/// 现建一份索引（不落盘）。
fn build(app: &AppHandle, profile_id: &str) -> Result<IndexReport, String> {
    let started = Instant::now();

    let db_dir = database_dir(app).ok_or("未找到服务器数据库目录")?;
    let db = crate::db::cached(&db_dir)?;
    let raw = crate::db::raw(&db_dir)?;

    let profiles = profiles_dir(app).ok_or("未找到存档目录")?;
    let profile_path = std::path::Path::new(&profiles).join(format!("{profile_id}.json"));
    let profile_text = fs::read_to_string(&profile_path)
        .map_err(|e| format!("读档案失败（{profile_id}）：{e}"))?;
    let profile: serde_json::Value =
        serde_json::from_str(&profile_text).map_err(|e| format!("档案不是合法 JSON：{e}"))?;

    let (used, parent_of) = collect_used(&profile);

    let overrides = load_overrides(app);
    let (unknown, mapped) = split_unknown(&used, &parent_of, &overrides, &|t: &str| db.tpl.knows(t));

    let path = index_dir(app)
        .map(|d| d.join(format!("{profile_id}.json")))
        .ok_or("取不到索引目录")?;

    Ok(IndexReport {
        profile: profile_id.to_string(),
        db_fingerprint: db.fingerprint(),
        profile_fingerprint: stamp_of(&profile_path).unwrap_or_default(),
        overrides_fingerprint: overrides_fingerprint(&overrides),
        built_ms: started.elapsed().as_millis() as u64,
        from_cache: false,
        tpl_count: db.tpl_count,
        item_count: db.item_count,
        used_tpl_count: used.len(),
        known_tpl_count: used.len().saturating_sub(unknown.len() + mapped.len()),
        unknown,
        mapped,
        dups: dup_candidates(&raw),
        path: path.to_string_lossy().to_string(),
    })
}

/// 读缓存或现建。指纹全中就直接返回盘上那份（`from_cache = true`）。
fn load_or_build(app: &AppHandle, profile_id: &str) -> Result<IndexReport, String> {
    let dir = index_dir(app).ok_or("取不到索引目录")?;
    let path = dir.join(format!("{profile_id}.json"));

    let db_dir = database_dir(app).ok_or("未找到服务器数据库目录")?;
    let db_fp = crate::db::cached(&db_dir)?.fingerprint();
    let overrides_fp = overrides_fingerprint(&load_overrides(app));

    let profiles = profiles_dir(app).ok_or("未找到存档目录")?;
    let profile_path = std::path::Path::new(&profiles).join(format!("{profile_id}.json"));
    let profile_fp = stamp_of(&profile_path).unwrap_or_default();

    if let Ok(text) = fs::read_to_string(&path) {
        if let Ok(mut cached) = serde_json::from_str::<IndexReport>(&text) {
            if cached.db_fingerprint == db_fp
                && cached.profile_fingerprint == profile_fp
                && cached.overrides_fingerprint == overrides_fp
            {
                cached.from_cache = true;
                cached.path = path.to_string_lossy().to_string();
                return Ok(cached);
            }
        }
    }

    let report = build(app, profile_id)?;
    fs::create_dir_all(&dir).map_err(|e| format!("建索引目录失败：{e}"))?;
    let json = serde_json::to_vec_pretty(&report).map_err(|e| format!("索引序列化失败：{e}"))?;
    write_atomic(&path, json).map_err(|e| format!("写索引失败：{e}"))?;
    Ok(report)
}


/// 把「库里不认识」的集合拆成两块：用户指定过且目标真在库里的算 mapped，其余才是 unknown。
fn split_unknown(
    used: &HashMap<String, usize>,
    parent_of: &HashMap<String, String>,
    overrides: &BTreeMap<String, String>,
    knows: &dyn Fn(&str) -> bool,
) -> (Vec<UnknownTpl>, Vec<MappedTpl>) {
    let mut unknown = Vec::new();
    let mut mapped = Vec::new();
    for (tpl, count) in used {
        if knows(tpl) {
            continue;
        }
        match overrides.get(tpl) {
            Some(target) if knows(target) => mapped.push(MappedTpl {
                tpl: tpl.clone(),
                target: target.clone(),
                count: *count,
            }),
            _ => unknown.push(UnknownTpl {
                tpl: tpl.clone(),
                count: *count,
                parent: parent_of.get(tpl).cloned(),
            }),
        }
    }
    unknown.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.tpl.cmp(&b.tpl)));
    mapped.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.tpl.cmp(&b.tpl)));
    (unknown, mapped)
}

fn overrides_path(app: &AppHandle) -> Option<PathBuf> {
    Some(index_dir(app)?.join("overrides.json"))
}

/// 映射表的稳定签名（FNV-1a；键来自有序 BTreeMap，同一张表始终得到同一结果）
fn overrides_fingerprint(map: &BTreeMap<String, String>) -> String {
    let bytes = serde_json::to_vec(map).unwrap_or_default();
    let mut hash = 0xcbf29ce484222325u64;
    for byte in bytes {
        hash ^= byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

/// 读映射表；文件缺失或损坏都当空表（不阻断报告）。
pub fn load_overrides(app: &AppHandle) -> BTreeMap<String, String> {
    let Some(path) = overrides_path(app) else {
        return BTreeMap::new();
    };
    let Ok(text) = fs::read_to_string(&path) else {
        return BTreeMap::new();
    };
    serde_json::from_str::<BTreeMap<String, String>>(&text).unwrap_or_default()
}

fn save_overrides(app: &AppHandle, map: &BTreeMap<String, String>) -> Result<(), String> {
    let path = overrides_path(app).ok_or("取不到索引目录")?;
    let dir = path.parent().ok_or("索引目录异常")?;
    fs::create_dir_all(dir).map_err(|e| format!("建索引目录失败：{e}"))?;
    let json = serde_json::to_vec_pretty(map).map_err(|e| format!("映射序列化失败：{e}"))?;
    write_atomic(&path, json).map_err(|e| format!("写映射失败：{e}"))
}

/// 映射变了就把当前档案的索引删掉，下一次打开自然重建（不猜旧指纹）。
fn drop_index(app: &AppHandle) {
    if let (Some(dir), Some(id)) = (index_dir(app), get_current_profile_id(app)) {
        let _ = fs::remove_file(dir.join(format!("{id}.json")));
    }
}

/// 手工指定：把 `tpl` 指到库里存在的 `target`。只写索引，不碰档案。
#[tauri::command]
pub fn index_map(app: AppHandle, tpl: String, target: String) -> Result<(), String> {
    let tpl = tpl.trim();
    let target = target.trim();
    if tpl.is_empty() || target.is_empty() {
        return Err("模板 id 不能为空".into());
    }
    let db_dir = database_dir(&app).ok_or("未找到服务器数据库目录")?;
    if !crate::db::cached(&db_dir)?.tpl.knows(target) {
        return Err(format!("这套库里没有模板 {target}"));
    }
    let mut map = load_overrides(&app);
    map.insert(tpl.to_string(), target.to_string());
    save_overrides(&app, &map)?;
    drop_index(&app);
    Ok(())
}

/// 撤回一条手工指定。
#[tauri::command]
pub fn index_unmap(app: AppHandle, tpl: String) -> Result<(), String> {
    let mut map = load_overrides(&app);
    if map.remove(tpl.trim()).is_none() {
        return Ok(());
    }
    save_overrides(&app, &map)?;
    drop_index(&app);
    Ok(())
}

/// 前端入口：当前档案的内容索引报告（只读）。
#[tauri::command]
pub fn index_report(app: AppHandle) -> Result<IndexReport, String> {
    let id = get_current_profile_id(&app).ok_or("未选择存档")?;
    let r = load_or_build(&app, &id);
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn overrides_move_unknown_into_mapped() {
        let mut used: HashMap<String, usize> = HashMap::new();
        used.insert("mod_item".to_string(), 3);
        let parent_of: HashMap<String, String> = HashMap::new();

        let mut ov: BTreeMap<String, String> = BTreeMap::new();
        ov.insert("mod_item".to_string(), "real".to_string());

        let knows_real = |t: &str| t == "real";
        let (u, m) = split_unknown(&used, &parent_of, &ov, &knows_real);
        assert!(u.is_empty(), "指定过且目标存在时应从未知里消失");
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].target, "real");
        assert_eq!(m[0].count, 3);

        // 目标模板不在库里：映射不算数，仍然报未知
        let knows_other = |t: &str| t == "other";
        let (u2, m2) = split_unknown(&used, &parent_of, &ov, &knows_other);
        assert_eq!(u2.len(), 1);
        assert!(m2.is_empty());
    }

    #[test]
    fn collects_all_tpls_with_counts_and_first_parent() {
        let root = json!({
            "characters": { "pmc": { "Inventory": { "items": [
                {"_id": "A", "_tpl": "tpl1", "parentId": null},
                {"_id": "B", "_tpl": "tpl1", "parentId": "A"},
                {"_id": "C", "_tpl": "tpl2", "parentId": "B"}
            ]}}}
        });
        let (counts, parents) = collect_used(&root);
        assert_eq!(counts.get("tpl1"), Some(&2));
        assert_eq!(counts.get("tpl2"), Some(&1));
        assert_eq!(parents.get("tpl1").map(String::as_str), Some("A"));
    }

    #[test]
    fn dup_candidates_group_by_name_and_size() {
        let db = json!({
            "a": {"_props": {"Name": "X", "Width": 2, "Height": 2}},
            "b": {"_props": {"Name": "X", "Width": 2, "Height": 2}},
            "c": {"_props": {"Name": "Y", "Width": 1, "Height": 1}}
        });
        let dups = dup_candidates(&db);
        assert_eq!(dups.len(), 1);
        assert_eq!(dups[0].tpls, vec!["a".to_string(), "b".to_string()]);
    }

    #[test]
    fn overrides_fingerprint_changes_when_mapping_changes() {
        let mut first: BTreeMap<String, String> = BTreeMap::new();
        let mut reordered: BTreeMap<String, String> = BTreeMap::new();
        assert_eq!(overrides_fingerprint(&first), overrides_fingerprint(&reordered));

        first.insert("mod_item".into(), "real".into());
        let initial = overrides_fingerprint(&first);
        reordered.insert("mod_item".into(), "real".into());
        assert_eq!(initial, overrides_fingerprint(&reordered));

        // 同一未知项改指另一件模板，或撤回映射，都必须使旧索引失效。
        first.insert("mod_item".into(), "other".into());
        assert_ne!(initial, overrides_fingerprint(&first));
        first.remove("mod_item");
        assert_ne!(initial, overrides_fingerprint(&first));
        assert_eq!(overrides_fingerprint(&first), overrides_fingerprint(&BTreeMap::new()));
    }
}
