//! 地图解锁：逐存档的个人入口（破冰船）与按服务器生效的剧情门禁（其余可玩地图）。
//!
//! 只改门禁字段，不改任务、奖励、物资或难度：
//! - 个人入口：仅在当前存档 `characters.pmc.UnlockedLocations` 中追加地图 Id；
//! - 服务器门禁：将对应地点 `base.json` 的顶层 `LockedByQuest` 由 true 置为 false。
//!
//! 每次写文件前分别备份；`map-unlock.json` 只记「哪些改动是本工具做的」，用于恢复原状。
//! 写入前先检查所有目标，任何冲突都会在动盘前拒绝，不把半套方案写进去。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, Manager};

static MAP_LOCK: Mutex<()> = Mutex::new(());

/// 原型固定 11 张主地图；文件夹名用于定位数据，location_id 用于存档列表。
struct ZoneDef {
    id: &'static str,
    folder: &'static str,
    location_id: &'static str,
}

const ZONES: &[ZoneDef] = &[
    ZoneDef { id: "ground-zero", folder: "sandbox", location_id: "Sandbox" },
    ZoneDef { id: "interchange", folder: "interchange", location_id: "Interchange" },
    ZoneDef { id: "customs", folder: "bigmap", location_id: "bigmap" },
    ZoneDef { id: "factory", folder: "factory4_day", location_id: "factory4_day" },
    ZoneDef { id: "woods", folder: "woods", location_id: "Woods" },
    ZoneDef { id: "shoreline", folder: "shoreline", location_id: "Shoreline" },
    ZoneDef { id: "lighthouse", folder: "lighthouse", location_id: "Lighthouse" },
    ZoneDef { id: "reserve", folder: "rezervbase", location_id: "RezervBase" },
    ZoneDef { id: "lab", folder: "laboratory", location_id: "Laboratory" },
    ZoneDef { id: "streets", folder: "tarkovstreets", location_id: "TarkovStreets" },
    ZoneDef { id: "icebreaker", folder: "icebreaker", location_id: "Icebreaker" },
];

const ICEBREAKER: &str = "icebreaker";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MapZone {
    pub id: String,
    /// 该地图是否可由当前存档名单直接进入
    pub by_profile: bool,
    /// 该地图的服务器门禁是否已经解除
    pub by_server: bool,
    pub open: bool,
    /// 仅当前未开放、且门禁仍是本工具能识别的形态时为 true
    pub can_unlock: bool,
    /// `profile` = 只对当前存档；`server` = 全服务器
    pub scope: String,
    /// 玩家可见的路线提示仅取决于实际开放状态
    pub requires_restart: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Restorable {
    pub server_count: usize,
    pub profile_count: usize,
    pub total: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MapUnlockState {
    pub profile_id: String,
    pub profile_name: String,
    pub zones: Vec<MapZone>,
    pub restorable: Restorable,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyOutcome {
    pub unlocked: usize,
    pub global_count: usize,
    pub profile_count: usize,
    pub backup_count: usize,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreOutcome {
    pub global_count: usize,
    pub profile_count: usize,
}

struct MapPaths {
    database_dir: PathBuf,
    profiles_dir: PathBuf,
    ledger_path: PathBuf,
}

struct MapWorkspace {
    paths: MapPaths,
    server_key: String,
    profile_id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ServerUndo {
    #[serde(default)]
    global_maps: BTreeSet<String>,
    #[serde(default)]
    profile_maps: BTreeMap<String, BTreeSet<String>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UndoLedger {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    servers: BTreeMap<String, ServerUndo>,
}

impl ServerUndo {
    fn counts(&self) -> Restorable {
        let server_count = self.global_maps.len();
        let profile_count: usize = self.profile_maps.values().map(|v| v.len()).sum();
        Restorable {
            server_count,
            profile_count,
            total: server_count + profile_count,
        }
    }

    fn is_empty(&self) -> bool {
        self.global_maps.is_empty() && self.profile_maps.values().all(|v| v.is_empty())
    }
}

trait MapWriter {
    fn write(&mut self, path: &Path, bytes: &[u8]) -> Result<(), String>;
    fn remove(&mut self, path: &Path) -> Result<(), String>;
}

struct AtomicWriter;

impl MapWriter for AtomicWriter {
    fn write(&mut self, path: &Path, bytes: &[u8]) -> Result<(), String> {
        crate::atomic::write_atomic(path, bytes).map_err(|e| e.to_string())
    }

    fn remove(&mut self, path: &Path) -> Result<(), String> {
        match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
}

fn lock_maps() -> std::sync::MutexGuard<'static, ()> {
    MAP_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn valid_token(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn base_path(database_dir: &Path, folder: &str) -> PathBuf {
    database_dir.join("locations").join(folder).join("base.json")
}

fn profile_path(profiles_dir: &Path, profile_id: &str) -> Result<PathBuf, String> {
    if !valid_token(profile_id) {
        return Err("存档标识不合法".to_string());
    }
    Ok(profiles_dir.join(format!("{profile_id}.json")))
}

fn zone_by_id(id: &str) -> Option<&'static ZoneDef> {
    ZONES.iter().find(|z| z.id == id)
}

fn parse_json_text(text: &str, what: &str) -> Result<Value, String> {
    serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("无法读取{what}：{e}"))
}

fn read_json(path: &Path, what: &str) -> Result<Value, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("无法读取{what}：{e}"))?;
    parse_json_text(&text, what)
}

fn read_ledger(path: &Path) -> Result<UndoLedger, String> {
    match fs::read_to_string(path) {
        Ok(text) => {
            let ledger: UndoLedger = serde_json::from_str(text.trim_start_matches('\u{feff}'))
                .map_err(|e| format!("地图解锁记录损坏，已停止写入：{e}"))?;
            Ok(ledger)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(UndoLedger::default()),
        Err(e) => Err(format!("无法读取地图解锁记录：{e}")),
    }
}

fn ledger_bytes(ledger: &UndoLedger) -> Result<Vec<u8>, String> {
    let mut next = ledger.clone();
    next.version = 1;
    serde_json::to_vec_pretty(&next)
        .map_err(|e| format!("无法生成地图解锁记录：{e}"))
}

fn profile_unlocked(value: &Value) -> Option<Vec<String>> {
    let pmc = value.get("characters")?.get("pmc")?;
    match pmc.get("UnlockedLocations") {
        None => Some(Vec::new()),
        Some(Value::Array(list)) => Some(
            list.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect(),
        ),
        Some(_) => None,
    }
}

fn profile_nickname(value: &Value) -> String {
    value
        .get("characters")
        .and_then(|v| v.get("pmc"))
        .and_then(|v| v.get("Info"))
        .and_then(|v| v.get("Nickname"))
        .and_then(Value::as_str)
        .or_else(|| {
            value
                .get("info")
                .and_then(|v| v.get("nickname"))
                .and_then(Value::as_str)
        })
        .unwrap_or("—")
        .to_string()
}

fn top_bool(value: &Value, key: &str) -> Option<bool> {
    value.get(key).and_then(Value::as_bool)
}

fn load_state_at(
    paths: &MapPaths,
    server_key: &str,
    profile_id: &str,
) -> Result<MapUnlockState, String> {
    let ppath = profile_path(&paths.profiles_dir, profile_id)?;
    let profile = read_json(&ppath, "当前存档")?;
    let listed = profile_unlocked(&profile).ok_or_else(|| "当前存档的地图名单格式异常".to_string())?;
    let name = profile_nickname(&profile);
    let ledger = read_ledger(&paths.ledger_path)?;
    let restorable = ledger
        .servers
        .get(server_key)
        .map(ServerUndo::counts)
        .unwrap_or_default();

    let mut zones = Vec::new();
    for def in ZONES {
        let path = base_path(&paths.database_dir, def.folder);
        let Ok(text) = fs::read_to_string(&path) else { continue };
        let Ok(base) = parse_json_text(&text, "地图配置") else { continue };
        let enabled = top_bool(&base, "Enabled").unwrap_or(false);
        let hard_locked = top_bool(&base, "Locked").unwrap_or(false);
        if !enabled || hard_locked {
            continue;
        }
        let locked_by_quest = top_bool(&base, "LockedByQuest").unwrap_or(false);
        let by_profile = listed.iter().any(|x| x == def.location_id);
        let by_server = !locked_by_quest;
        let open = by_profile || by_server;
        let is_icebreaker = def.id == ICEBREAKER;
        zones.push(MapZone {
            id: def.id.to_string(),
            by_profile,
            by_server,
            open,
            can_unlock: !open,
            scope: if is_icebreaker { "profile" } else { "server" }.to_string(),
            requires_restart: !is_icebreaker,
        });
    }
    Ok(MapUnlockState {
        profile_id: profile_id.to_string(),
        profile_name: name,
        zones,
        restorable,
    })
}

fn apply_unlock_with(
    paths: &MapPaths,
    server_key: &str,
    profile_id: &str,
    ids: &[String],
    backup: &mut dyn FnMut(&Path) -> Result<(), String>,
    writer: &mut dyn MapWriter,
) -> Result<ApplyOutcome, String> {
    if ids.is_empty() {
        return Err("请先选择要解锁的地图".to_string());
    }
    let ledger = read_ledger(&paths.ledger_path)?;
    let old_ledger_bytes = fs::read(&paths.ledger_path).ok();
    let selected: BTreeSet<String> = ids.iter().cloned().collect();
    let mut updates: Vec<(PathBuf, Vec<u8>, Vec<u8>, bool)> = Vec::new();
    let mut global_count = 0usize;
    let mut profile_count = 0usize;

    for id in &selected {
        let def = zone_by_id(id).ok_or_else(|| format!("未知的地图项目：{id}"))?;
        if id == ICEBREAKER {
            let path = profile_path(&paths.profiles_dir, profile_id)?;
            let old = fs::read(&path).map_err(|e| format!("无法读取当前存档：{e}"))?;
            let text = String::from_utf8(old.clone()).map_err(|_| "当前存档不是有效的文本文件".to_string())?;
            let mut value = parse_json_text(&text, "当前存档")?;
            let pmc = value
                .get_mut("characters")
                .and_then(|v| v.get_mut("pmc"))
                .and_then(Value::as_object_mut)
                .ok_or_else(|| "当前存档缺少角色数据，无法解锁".to_string())?;
            let list = match pmc.get_mut("UnlockedLocations") {
                None => {
                    pmc.insert("UnlockedLocations".to_string(), Value::Array(Vec::new()));
                    pmc.get_mut("UnlockedLocations")
                        .and_then(Value::as_array_mut)
                        .ok_or_else(|| "无法准备当前存档的地图名单".to_string())?
                }
                Some(Value::Array(list)) => list,
                Some(_) => return Err("当前存档的地图名单格式异常，已停止写入".to_string()),
            };
            if list.iter().any(|v| v.as_str() == Some(def.location_id)) {
                return Err("地图状态已变化，请刷新后重试".to_string());
            }
            list.push(Value::String(def.location_id.to_string()));
            let new = serde_json::to_vec(&value).map_err(|e| format!("无法生成存档数据：{e}"))?;
            updates.push((path, old, new, true));
            profile_count += 1;
        } else {
            let path = base_path(&paths.database_dir, def.folder);
            let old = fs::read(&path).map_err(|e| format!("无法读取地图配置 {id}：{e}"))?;
            let text = String::from_utf8(old.clone()).map_err(|_| "地图配置不是有效的文本文件".to_string())?;
            let mut value = parse_json_text(&text, "地图配置")?;
            let object = value.as_object_mut().ok_or_else(|| "地图配置格式异常".to_string())?;
            let gate_is_intact = object.get("Enabled").and_then(Value::as_bool) == Some(true)
                && object.get("Locked").and_then(Value::as_bool) == Some(false)
                && object.get("LockedByQuest").and_then(Value::as_bool) == Some(true);
            if !gate_is_intact {
                return Err(format!("地图状态已变化或配置不兼容，请刷新后重试（{id}）"));
            }
            object.insert("LockedByQuest".to_string(), Value::Bool(false));
            let new = serde_json::to_vec_pretty(&value).map_err(|e| format!("无法生成地图配置：{e}"))?;
            updates.push((path, old, new, false));
            global_count += 1;
        }
    }

    // 先给每一个将要改的文件各留一份备份；任何一份失败都还没有开始写目标。
    for (path, _, _, _) in &updates {
        backup(path)?;
    }

    let mut next_ledger = ledger.clone();
    let undo = next_ledger.servers.entry(server_key.to_string()).or_default();
    for id in &selected {
        if let Some(def) = zone_by_id(id) {
            if id == ICEBREAKER {
                undo.profile_maps
                    .entry(profile_id.to_string())
                    .or_default()
                    .insert(def.location_id.to_string());
            } else {
                undo.global_maps.insert(def.folder.to_string());
            }
        }
    }
    let next_ledger_bytes = ledger_bytes(&next_ledger)?;
    // 先记录再改目标：中途崩溃时仍能靠「恢复原始地图」找回原值。
    writer.write(&paths.ledger_path, &next_ledger_bytes)?;

    let mut written: Vec<(&Path, &[u8])> = Vec::new();
    let mut failure: Option<String> = None;
    for (path, old, new, _) in &updates {
        match writer.write(path, new) {
            Ok(()) => written.push((path.as_path(), old.as_slice())),
            Err(e) => {
                failure = Some(e);
                break;
            }
        }
    }
    if let Some(err) = failure {
        let mut rollback_errors = Vec::new();
        for (path, old) in written.iter().rev() {
            if let Err(e) = writer.write(path, old) {
                rollback_errors.push(format!("{}：{e}", path.display()));
            }
        }
        if rollback_errors.is_empty() {
            let ledger_restored = match old_ledger_bytes.as_deref() {
                Some(bytes) => writer.write(&paths.ledger_path, bytes).is_ok(),
                None => writer.remove(&paths.ledger_path).is_ok(),
            };
            if ledger_restored {
                return Err(format!("写入失败，已还原所有改动：{err}"));
            }
            return Err(format!("文件已还原，但操作记录未能还原：{err}"));
        }
        return Err(format!("写入失败且自动还原未完成，请使用“恢复原始地图”：{err}"));
    }
    Ok(ApplyOutcome {
        unlocked: updates.len(),
        global_count,
        profile_count,
        backup_count: updates.len(),
    })
}

fn restore_maps_with(
    paths: &MapPaths,
    server_key: &str,
    backup: &mut dyn FnMut(&Path) -> Result<(), String>,
    writer: &mut dyn MapWriter,
) -> Result<RestoreOutcome, String> {
    let ledger = read_ledger(&paths.ledger_path)?;
    let Some(undo) = ledger.servers.get(server_key).cloned() else {
        return Ok(RestoreOutcome::default());
    };
    let mut remaining = undo.clone();
    let mut updates: Vec<(PathBuf, Vec<u8>, Vec<u8>, bool)> = Vec::new();

    for folder in &undo.global_maps {
        let def = ZONES
            .iter()
            .find(|z| z.folder == folder && z.id != ICEBREAKER)
            .ok_or_else(|| "地图解锁记录包含未知项目，已停止恢复".to_string())?;
        let path = base_path(&paths.database_dir, def.folder);
        let old = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                remaining.global_maps.remove(folder);
                continue;
            }
            Err(e) => return Err(format!("无法读取地图配置 {}：{e}", def.id)),
        };
        let text = String::from_utf8(old.clone()).map_err(|_| "地图配置不是有效的文本文件".to_string())?;
        let mut value = parse_json_text(&text, "地图配置")?;
        let object = value
            .as_object_mut()
            .ok_or_else(|| format!("地图配置格式异常，无法自动恢复（{}）", def.id))?;
        match object.get("LockedByQuest").and_then(Value::as_bool) {
            Some(true) => {
                remaining.global_maps.remove(folder);
                continue;
            }
            Some(false) => {}
            None => return Err(format!("地图配置已变更，无法自动恢复（{}）", def.id)),
        }
        object.insert("LockedByQuest".to_string(), Value::Bool(true));
        let new = serde_json::to_vec_pretty(&value).map_err(|e| format!("无法生成地图配置：{e}"))?;
        updates.push((path, old, new, false));
        remaining.global_maps.remove(folder);
    }

    for (pid, locations) in &undo.profile_maps {
        let path = profile_path(&paths.profiles_dir, pid)?;
        let old = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                remaining.profile_maps.remove(pid);
                continue;
            }
            Err(e) => return Err(format!("无法读取存档 {pid}：{e}")),
        };
        let text = String::from_utf8(old.clone()).map_err(|_| "存档不是有效的文本文件".to_string())?;
        let mut value = parse_json_text(&text, "存档")?;
        let pmc = value
            .get_mut("characters")
            .and_then(|v| v.get_mut("pmc"))
            .and_then(Value::as_object_mut)
            .ok_or_else(|| format!("存档 {pid} 缺少角色数据，无法自动恢复"))?;
        let Some(Value::Array(list)) = pmc.get_mut("UnlockedLocations") else {
            return Err(format!("存档 {pid} 的地图名单格式异常，无法自动恢复"));
        };
        let before = list.len();
        list.retain(|v| match v.as_str() {
            Some(s) => !locations.contains(s),
            None => true,
        });
        if list.len() == before {
            remaining.profile_maps.remove(pid);
            continue;
        }
        let new = serde_json::to_vec(&value).map_err(|e| format!("无法生成存档数据：{e}"))?;
        updates.push((path, old, new, true));
        remaining.profile_maps.remove(pid);
    }

    remaining.profile_maps.retain(|_, v| !v.is_empty());
    let mut next_ledger = ledger.clone();
    if remaining.is_empty() {
        next_ledger.servers.remove(server_key);
    } else {
        next_ledger.servers.insert(server_key.to_string(), remaining);
    }
    let next_ledger_bytes = ledger_bytes(&next_ledger)?;
    if updates.is_empty() {
        if next_ledger.servers.get(server_key) != ledger.servers.get(server_key) {
            writer.write(&paths.ledger_path, &next_ledger_bytes)?;
        }
        return Ok(RestoreOutcome::default());
    }

    for (path, _, _, _) in &updates {
        backup(path)?;
    }
    let mut written: Vec<(&Path, &[u8])> = Vec::new();
    let mut failure: Option<String> = None;
    for (path, old, new, _) in &updates {
        match writer.write(path, new) {
            Ok(()) => written.push((path.as_path(), old.as_slice())),
            Err(e) => {
                failure = Some(e);
                break;
            }
        }
    }
    if let Some(err) = failure {
        let mut rollback_failed = false;
        for (path, old) in written.iter().rev() {
            if writer.write(path, old).is_err() {
                rollback_failed = true;
            }
        }
        return Err(if rollback_failed {
            format!("恢复失败且部分文件未能还原，请检查地图配置：{err}")
        } else {
            format!("恢复失败，地图仍保持写入前的状态：{err}")
        });
    }
    writer
        .write(&paths.ledger_path, &next_ledger_bytes)
        .map_err(|e| format!("地图已恢复，但清理操作记录失败：{e}"))?;
    Ok(RestoreOutcome {
        global_count: updates.iter().filter(|(_, _, _, personal)| !personal).count(),
        profile_count: updates.iter().filter(|(_, _, _, personal)| *personal).count(),
    })
}

fn workspace(app: &AppHandle) -> Result<MapWorkspace, String> {
    let server = crate::server::current_server(app).ok_or_else(|| "请先选择 SPT 服务器".to_string())?;
    let spt = crate::server::spt_dir(&server.path);
    let profile_id = crate::profile::get_current_profile_id(app).ok_or_else(|| "请先选择一个存档".to_string())?;
    if !valid_token(&profile_id) {
        return Err("当前存档标识不合法".to_string());
    }
    let app_data = app.path().app_data_dir().map_err(|e| e.to_string())?;
    Ok(MapWorkspace {
        paths: MapPaths {
            database_dir: spt.join("SPT_Data").join("database"),
            profiles_dir: spt.join("user").join("profiles"),
            ledger_path: app_data.join("map-unlock.json"),
        },
        server_key: server.id,
        profile_id,
    })
}

#[tauri::command]
pub fn map_unlock_load(app: AppHandle) -> Result<MapUnlockState, String> {
    let _guard = lock_maps();
    let ws = workspace(&app)?;
    load_state_at(&ws.paths, &ws.server_key, &ws.profile_id)
}

#[tauri::command]
pub fn map_unlock_apply(app: AppHandle, ids: Vec<String>) -> Result<ApplyOutcome, String> {
    let _guard = lock_maps();
    let ws = workspace(&app)?;
    crate::runtime_guard::ensure_spt_stopped()?;
    let mut backup = |path: &Path| crate::backup::backup_before_write(&app, path).map(|_| ());
    let mut writer = AtomicWriter;
    apply_unlock_with(&ws.paths, &ws.server_key, &ws.profile_id, &ids, &mut backup, &mut writer)
}

#[tauri::command]
pub fn map_unlock_restore(app: AppHandle) -> Result<RestoreOutcome, String> {
    let _guard = lock_maps();
    let ws = workspace(&app)?;
    let ledger = read_ledger(&ws.paths.ledger_path)?;
    let has_changes = ledger
        .servers
        .get(&ws.server_key)
        .map(|u| !u.is_empty())
        .unwrap_or(false);
    if !has_changes {
        return Ok(RestoreOutcome::default());
    }
    crate::runtime_guard::ensure_spt_stopped()?;
    let mut backup = |path: &Path| crate::backup::backup_before_write(&app, path).map(|_| ());
    let mut writer = AtomicWriter;
    restore_maps_with(&ws.paths, &ws.server_key, &mut backup, &mut writer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct Fixture {
        root: PathBuf,
        paths: MapPaths,
    }

    impl Fixture {
        fn new() -> Self {
            let stamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("target")
                .join("map-unlock-tests")
                .join(format!("{}-{stamp}", std::process::id()));
            let database_dir = root.join("database");
            let profiles_dir = root.join("profiles");
            let appdata = root.join("appdata");
            fs::create_dir_all(&profiles_dir).unwrap();
            fs::create_dir_all(&appdata).unwrap();
            for def in ZONES {
                let path = base_path(&database_dir, def.folder);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                let open = matches!(def.id, "ground-zero" | "interchange");
                let value = json!({
                    "Id": def.location_id,
                    "Enabled": true,
                    "Locked": false,
                    "LockedByQuest": !open,
                    "HiddenWhenLockedByQuest": def.id == "icebreaker",
                    "IsSecret": def.id == "lab",
                    "Nested": { "keep": [1, 2, 3] }
                });
                fs::write(&path, serde_json::to_vec_pretty(&value).unwrap()).unwrap();
            }
            // 非主线变体必须被忽略，不能出现在列表或可解锁集合中。
            for folder in ["develop", "factory4_night", "sandbox_high", "terminal_ui"] {
                let path = base_path(&database_dir, folder);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(&path, br#"{"Enabled":false,"Locked":true}"#).unwrap();
            }
            let paths = MapPaths {
                database_dir,
                profiles_dir: profiles_dir.clone(),
                ledger_path: appdata.join("map-unlock.json"),
            };
            let profile = json!({
                "info": { "nickname": "legacy" },
                "characters": {
                    "pmc": {
                        "_id": "tester",
                        "Info": { "Nickname": "Tester", "Level": 4 },
                        "UnlockedLocations": ["Woods"]
                    },
                    "scav": { "keep": "untouched" }
                },
                "mystery": { "x": 7 }
            });
            fs::write(
                profiles_dir.join("tester.json"),
                serde_json::to_vec(&profile).unwrap(),
            )
            .unwrap();
            Self { root, paths }
        }

        fn profile(&self) -> Value {
            read_json(&self.paths.profiles_dir.join("tester.json"), "测试存档").unwrap()
        }

        fn base(&self, folder: &str) -> Value {
            read_json(&base_path(&self.paths.database_dir, folder), "测试地图").unwrap()
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    struct FailOnceWriter {
        fail_path: PathBuf,
        failed: bool,
    }

    impl MapWriter for FailOnceWriter {
        fn write(&mut self, path: &Path, bytes: &[u8]) -> Result<(), String> {
            if path == self.fail_path && !self.failed {
                self.failed = true;
                return Err("模拟写入失败".to_string());
            }
            AtomicWriter.write(path, bytes)
        }

        fn remove(&mut self, path: &Path) -> Result<(), String> {
            AtomicWriter.remove(path)
        }
    }

    #[test]
    fn state_reports_personal_and_server_gates_separately() {
        let f = Fixture::new();
        let state = load_state_at(&f.paths, "srv", "tester").unwrap();
        assert_eq!(state.profile_name, "Tester");
        assert_eq!(state.zones.len(), 11);
        let customs = state.zones.iter().find(|z| z.id == "customs").unwrap();
        assert!(!customs.open && customs.can_unlock);
        assert_eq!(customs.scope, "server");
        assert!(customs.requires_restart);
        let woods = state.zones.iter().find(|z| z.id == "woods").unwrap();
        assert!(woods.by_profile && woods.open && !woods.can_unlock);
        assert!(!woods.by_server);
        let ice = state.zones.iter().find(|z| z.id == "icebreaker").unwrap();
        assert!(!ice.open && ice.can_unlock);
        assert_eq!(ice.scope, "profile");
        assert!(!ice.requires_restart);
        let ground = state.zones.iter().find(|z| z.id == "ground-zero").unwrap();
        assert!(ground.by_server && ground.open);
        assert_eq!(state.restorable.total, 0);
    }

    #[test]
    fn apply_writes_both_scopes_with_backups_and_restore_reverts_them() {
        let f = Fixture::new();
        let mut backups: Vec<PathBuf> = Vec::new();
        let mut backup = |p: &Path| {
            backups.push(p.to_path_buf());
            Ok(())
        };
        let mut writer = AtomicWriter;
        let ids = vec!["icebreaker".to_string(), "customs".to_string()];
        let outcome = apply_unlock_with(&f.paths, "srv", "tester", &ids, &mut backup, &mut writer).unwrap();
        assert_eq!(outcome.unlocked, 2);
        assert_eq!(outcome.global_count, 1);
        assert_eq!(outcome.profile_count, 1);
        assert_eq!(outcome.backup_count, 2);
        assert!(backups.contains(&base_path(&f.paths.database_dir, "bigmap")));
        assert!(backups.contains(&f.paths.profiles_dir.join("tester.json")));

        let customs = f.base("bigmap");
        assert_eq!(customs["LockedByQuest"], false);
        assert_eq!(customs["Enabled"], true);
        assert_eq!(customs["Nested"]["keep"], json!([1, 2, 3]));
        // 其余地图与破冰船配置本身不动。
        assert_eq!(f.base("woods")["LockedByQuest"], true);
        assert_eq!(f.base("icebreaker")["HiddenWhenLockedByQuest"], true);
        let profile = f.profile();
        let list = profile["characters"]["pmc"]["UnlockedLocations"].as_array().unwrap();
        assert!(list.iter().any(|v| v == "Icebreaker"));
        assert!(list.iter().any(|v| v == "Woods"));
        assert_eq!(profile["characters"]["pmc"]["Info"]["Level"], 4);
        assert_eq!(profile["characters"]["scav"]["keep"], "untouched");
        assert_eq!(profile["mystery"]["x"], 7);
        let state = load_state_at(&f.paths, "srv", "tester").unwrap();
        assert_eq!(state.restorable.total, 2);
        assert!(state.zones.iter().find(|z| z.id == "customs").unwrap().by_server);
        assert!(state.zones.iter().find(|z| z.id == "icebreaker").unwrap().by_profile);
        // 只应用方案内的地图；未选中的门禁不受连带影响。
        assert!(!state.zones.iter().find(|z| z.id == "reserve").unwrap().open);

        let restore_backups = std::cell::Cell::new(0usize);
        let mut backup = |_: &Path| {
            restore_backups.set(restore_backups.get() + 1);
            Ok(())
        };
        let restored = restore_maps_with(&f.paths, "srv", &mut backup, &mut writer).unwrap();
        assert_eq!(restored.global_count, 1);
        assert_eq!(restored.profile_count, 1);
        assert_eq!(restore_backups.get(), 2);
        assert_eq!(f.base("bigmap")["LockedByQuest"], true);
        let restored_profile = f.profile();
        let list = restored_profile["characters"]["pmc"]["UnlockedLocations"].as_array().unwrap();
        assert!(!list.iter().any(|v| v == "Icebreaker"));
        assert!(list.iter().any(|v| v == "Woods"));
        assert_eq!(restored_profile, profile_without_icebreaker(&profile));
        assert_eq!(load_state_at(&f.paths, "srv", "tester").unwrap().restorable.total, 0);

        // 第二次恢复无事可做，也不产生新备份。
        let again = restore_maps_with(&f.paths, "srv", &mut backup, &mut writer).unwrap();
        assert_eq!(again.global_count + again.profile_count, 0);
        assert_eq!(restore_backups.get(), 2);
    }

    fn profile_without_icebreaker(after: &Value) -> Value {
        let mut expected = after.clone();
        expected["characters"]["pmc"]["UnlockedLocations"]
            .as_array_mut()
            .unwrap()
            .retain(|v| v != "Icebreaker");
        expected
    }

    #[test]
    fn plan_conflicts_and_invalid_ids_do_not_touch_disk() {
        let f = Fixture::new();
        let original = fs::read(base_path(&f.paths.database_dir, "bigmap")).unwrap();
        let backups = std::cell::Cell::new(0usize);
        let mut backup = |_: &Path| {
            backups.set(backups.get() + 1);
            Ok(())
        };
        let mut writer = AtomicWriter;
        let err = apply_unlock_with(
            &f.paths,
            "srv",
            "tester",
            &["customs".to_string(), "interchange".to_string()],
            &mut backup,
            &mut writer,
        )
        .unwrap_err();
        assert!(err.contains("已变化") || err.contains("不兼容"));
        assert_eq!(backups.get(), 0);
        assert_eq!(fs::read(base_path(&f.paths.database_dir, "bigmap")).unwrap(), original);
        assert!(!f.paths.ledger_path.exists());

        let err = apply_unlock_with(&f.paths, "srv", "tester", &["unknown".to_string()], &mut backup, &mut writer)
            .unwrap_err();
        assert!(err.contains("未知的地图"));
        let err = apply_unlock_with(&f.paths, "srv", "tester", &[], &mut backup, &mut writer).unwrap_err();
        assert!(err.contains("请先选择"));
        assert_eq!(backups.get(), 0);
    }

    #[test]
    fn failed_write_rolls_back_changed_file_and_operation_ledger() {
        let f = Fixture::new();
        let original_customs = fs::read(base_path(&f.paths.database_dir, "bigmap")).unwrap();
        let original_woods = fs::read(base_path(&f.paths.database_dir, "woods")).unwrap();
        let mut backups = 0usize;
        let mut backup = |_: &Path| {
            backups += 1;
            Ok(())
        };
        let mut writer = FailOnceWriter {
            fail_path: base_path(&f.paths.database_dir, "woods"),
            failed: false,
        };
        let err = apply_unlock_with(
            &f.paths,
            "srv",
            "tester",
            &["customs".to_string(), "woods".to_string()],
            &mut backup,
            &mut writer,
        )
        .unwrap_err();
        assert!(err.contains("已还原所有改动"), "{err}");
        assert_eq!(backups, 2);
        assert_eq!(fs::read(base_path(&f.paths.database_dir, "bigmap")).unwrap(), original_customs);
        assert_eq!(fs::read(base_path(&f.paths.database_dir, "woods")).unwrap(), original_woods);
        assert!(!f.paths.ledger_path.exists());
        let state = load_state_at(&f.paths, "srv", "tester").unwrap();
        assert_eq!(state.restorable.total, 0);
        assert!(!state.zones.iter().find(|z| z.id == "customs").unwrap().open);
    }

    #[test]
    fn backup_failure_stops_before_any_target_or_ledger_write() {
        let f = Fixture::new();
        let original = fs::read(base_path(&f.paths.database_dir, "bigmap")).unwrap();
        let mut backup = |_: &Path| Err("模拟备份失败".to_string());
        let mut writer = AtomicWriter;
        let err = apply_unlock_with(&f.paths, "srv", "tester", &["customs".to_string()], &mut backup, &mut writer)
            .unwrap_err();
        assert!(err.contains("模拟备份失败"));
        assert_eq!(fs::read(base_path(&f.paths.database_dir, "bigmap")).unwrap(), original);
        assert!(!f.paths.ledger_path.exists());
    }
}
