//! 健康页（07-health）数据服务 —— 读全量 / 写回。
//! 结构对照参考编辑器（CharacterInfo.cs 健康区 + CharacterMetric setter）：
//! - 档案侧：characters.{pmc|scav}.Health——七部位在 BodyParts.{部位}.Health.{Current,
//!   Maximum}，水分 / 能量直挂 Health.{Hydration|Energy}.{Current, Maximum}；
//! - 联动口径（参考 CharacterMetric.Current setter）：用户通过“当前值”控件抬高到
//!   上限以上时，由界面同步抬高上限；上限可单独下调到当前值以下，不反向改动当前值。
//!   写盘层只把两侧数值分别限制为不低于 0，不用一次全量载荷重新推断操作顺序；
//! - 写回铁律：先备份，后定点替换；只触碰 Health 子树，不动档案其他字段。

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::AppHandle;

use crate::backup::backup_before_write;
use crate::adapter::health_wire::{read_health_side, write_health_side};
use crate::profile::{is_safe_id, profiles_dir, SaveResult};

// ———————— 类型 ————————

pub use crate::adapter::health_wire::{HealthSide, HealthVital};

/// 健康页全量数据：PMC / Scav 双侧
#[derive(Debug, Clone, Copy, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthData {
    pub pmc: HealthSide,
    pub scav: HealthSide,
}

/// 保存载荷（双侧全量）
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthSaveData {
    pub pmc: HealthSide,
    pub scav: HealthSide,
}

// ———————— 命令实现 ————————

/// 健康页全量数据；档案缺失或不可读时为 None
pub fn load_health(app: &AppHandle, id: &str) -> Option<HealthData> {
    if !is_safe_id(id) {
        return None;
    }
    let dir = profiles_dir(app)?;
    let raw: Value =
        serde_json::from_str(&fs::read_to_string(Path::new(&dir).join(format!("{}.json", id))).ok()?)
            .ok()?;
    Some(HealthData {
        pmc: read_health_side(raw.pointer("/characters/pmc")),
        scav: read_health_side(raw.pointer("/characters/scav")),
    })
}

// ———————— 写回 ————————

fn non_negative(data: &HealthSide) -> HealthSide {
    let clamp = |v: HealthVital| HealthVital { current: v.current.max(0), maximum: v.maximum.max(0) };
    HealthSide {
        head: clamp(data.head), chest: clamp(data.chest), stomach: clamp(data.stomach),
        left_arm: clamp(data.left_arm), right_arm: clamp(data.right_arm),
        left_leg: clamp(data.left_leg), right_leg: clamp(data.right_leg),
        hydration: clamp(data.hydration), energy: clamp(data.energy),
    }
}

/// 健康页写回：双侧候选在内存完成，确有变化才备份并原子替换；未改小数叶不动。
pub fn save_health(app: &AppHandle, id: &str, data: &HealthSaveData) -> Result<SaveResult, String> {
    if !is_safe_id(id) {
        return Err(format!("Invalid profile id: {}", id));
    }
    let dir = profiles_dir(app).ok_or_else(|| "未选择 SPT 服务器".to_string())?;
    let path = Path::new(&dir).join(format!("{}.json", id));
    let txt = fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let raw: Value = serde_json::from_str(&txt).map_err(|e| e.to_string())?;
    let mut updated = raw.clone();
    let pmc = non_negative(&data.pmc);
    let scav = non_negative(&data.scav);
    write_health_side(updated.pointer_mut("/characters/pmc"), &pmc);
    write_health_side(updated.pointer_mut("/characters/scav"), &scav);
    if updated == raw {
        return Ok(SaveResult { backup_path: None });
    }
    let backup_path = backup_before_write(app, &path)?;
    let out = serde_json::to_string(&updated).map_err(|e| e.to_string())?;
    crate::atomic::write_atomic(&path, out).map_err(|e| e.to_string())?;
    Ok(SaveResult {
        backup_path: backup_path.map(|p| p.to_string_lossy().to_string()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn write_side_keeps_lowered_maximum_and_unrelated_health_fields() {
        let mut side = json!({
            "Health": {
                "BodyParts": {
                    "Head": { "Health": { "Current": 80.0, "Maximum": 100.0, "Extra": "keep" } },
                    "RightArm": {
                        "Effects": { "Fracture": { "Time": -1 } },
                        "Health": { "Current": 60.0, "Maximum": 60.0 }
                    }
                },
                "Hydration": { "Current": 100.0, "Maximum": 100.0 },
                "Energy": { "Current": 95.0, "Maximum": 100.0 },
                "Temperature": { "Current": 36.6 }
            }
        });
        let mut data = read_health_side(Some(&side));
        data.head.maximum = 45;
        data.hydration.maximum = 60;
        data.energy.current = -10;
        data.energy.maximum = -5;

        assert!(write_health_side(Some(&mut side), &non_negative(&data)));

        assert_eq!(side.pointer("/Health/BodyParts/Head/Health/Current").and_then(Value::as_f64), Some(80.0));
        assert_eq!(side.pointer("/Health/BodyParts/Head/Health/Maximum").and_then(Value::as_i64), Some(45));
        assert_eq!(side.pointer("/Health/BodyParts/Head/Health/Extra").and_then(Value::as_str), Some("keep"));
        assert_eq!(side.pointer("/Health/BodyParts/RightArm/Effects/Fracture/Time").and_then(Value::as_i64), Some(-1));
        assert_eq!(side.pointer("/Health/Hydration/Current").and_then(Value::as_f64), Some(100.0));
        assert_eq!(side.pointer("/Health/Hydration/Maximum").and_then(Value::as_i64), Some(60));
        assert_eq!(side.pointer("/Health/Energy/Current").and_then(Value::as_i64), Some(0));
        assert_eq!(side.pointer("/Health/Energy/Maximum").and_then(Value::as_i64), Some(0));
        assert_eq!(side.pointer("/Health/Temperature/Current").and_then(Value::as_f64), Some(36.6));
    }
}
