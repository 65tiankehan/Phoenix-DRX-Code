//! 健康页的档案形状适配与精确补丁。
//!
//! 当前只声明一套形状：角色 `Health.BodyParts.{部位}.Health.{Current,Maximum}`
//! 与直挂的 `Health.{Hydration|Energy}.{Current,Maximum}`。读取按旧口径向零取整；
//! 写入只动确实变化的数值叶，未改的小数、缺失容器和未知字段原样保留。
//! 非负夹限由领域层决定，这里不读文件、不备份、不写盘。

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthVital {
    pub current: i64,
    pub maximum: i64,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthSide {
    pub head: HealthVital,
    pub chest: HealthVital,
    pub stomach: HealthVital,
    pub left_arm: HealthVital,
    pub right_arm: HealthVital,
    pub left_leg: HealthVital,
    pub right_leg: HealthVital,
    pub hydration: HealthVital,
    pub energy: HealthVital,
}

fn projection(v: Option<&Value>) -> i64 {
    v.and_then(Value::as_f64).unwrap_or(0.0) as i64
}

fn vital(v: Option<&Value>) -> HealthVital {
    HealthVital {
        current: projection(v.and_then(|x| x.get("Current"))),
        maximum: projection(v.and_then(|x| x.get("Maximum"))),
    }
}

/// 读取一侧角色；缺角色/缺容器/非数字均沿用旧口径投影为 0。
pub(crate) fn read_health_side(side: Option<&Value>) -> HealthSide {
    let health = side.and_then(|s| s.get("Health"));
    let body = health.and_then(|h| h.get("BodyParts"));
    let part = |name: &str| vital(body.and_then(|b| b.get(name)).and_then(|p| p.get("Health")));
    HealthSide {
        head: part("Head"),
        chest: part("Chest"),
        stomach: part("Stomach"),
        left_arm: part("LeftArm"),
        right_arm: part("RightArm"),
        left_leg: part("LeftLeg"),
        right_leg: part("RightLeg"),
        hydration: vital(health.and_then(|h| h.get("Hydration"))),
        energy: vital(health.and_then(|h| h.get("Energy"))),
    }
}

fn patch_vital(target: &mut serde_json::Map<String, Value>, desired: HealthVital) -> bool {
    let mut changed = false;
    for (key, wanted) in [("Current", desired.current), ("Maximum", desired.maximum)] {
        // 入参等于旧投影时保持原叶不动：80.9 被 UI 读成 80 后原样保存，
        // 不会因为另一项被编辑就把未改的小数截掉。缺失/错类型叶则按旧行为补写。
        if projection(target.get(key)) == wanted {
            continue;
        }
        target.insert(key.to_string(), json!(wanted));
        changed = true;
    }
    changed
}

/// 对一个已存在的角色侧打值补丁；只写旧路径上已存在的容器。
/// 返回是否真的改动了 JSON。非对象/缺容器保持原样，不新建结构或对坏形状 panic。
pub(crate) fn write_health_side(side: Option<&mut Value>, data: &HealthSide) -> bool {
    let Some(health) = side.and_then(Value::as_object_mut).and_then(|s| s.get_mut("Health")).and_then(Value::as_object_mut) else {
        return false;
    };
    let mut changed = false;
    if let Some(body) = health.get_mut("BodyParts").and_then(Value::as_object_mut) {
        for (key, wanted) in [
            ("Head", data.head), ("Chest", data.chest), ("Stomach", data.stomach),
            ("LeftArm", data.left_arm), ("RightArm", data.right_arm),
            ("LeftLeg", data.left_leg), ("RightLeg", data.right_leg),
        ] {
            if let Some(hp) = body.get_mut(key).and_then(|p| p.get_mut("Health")).and_then(Value::as_object_mut) {
                changed |= patch_vital(hp, wanted);
            }
        }
    }
    for (key, wanted) in [("Hydration", data.hydration), ("Energy", data.energy)] {
        if let Some(stat) = health.get_mut(key).and_then(Value::as_object_mut) {
            changed |= patch_vital(stat, wanted);
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_nested_and_direct_vitals_with_legacy_truncation() {
        let side = json!({"Health": {
            "BodyParts": {
                "Head": {"Health": {"Current": 80.9, "Maximum": 100.2}},
                "RightArm": {"Health": {"Current": -1.9, "Maximum": "bad"}, "Effects": {"keep": 1}}
            },
            "Hydration": {"Current": 61.8, "Maximum": 100},
            "Energy": {"Current": 49.1, "Maximum": 100},
            "Temperature": {"Current": 36.6}
        }});
        let s = read_health_side(Some(&side));
        assert_eq!((s.head.current, s.head.maximum), (80, 100));
        assert_eq!((s.right_arm.current, s.right_arm.maximum), (-1, 0));
        assert_eq!((s.hydration.current, s.energy.current), (61, 49));
        let empty = read_health_side(None);
        assert_eq!((empty.head.current, empty.chest.maximum), (0, 0));
        assert_eq!((empty.hydration.current, empty.energy.maximum), (0, 0));
    }

    #[test]
    fn patch_only_changes_target_leaf_and_preserves_untouched_fractions_and_unknowns() {
        let mut side = json!({"Health": {
            "BodyParts": {
                "Head": {"Health": {"Current": 80.9, "Maximum": 100.2, "Extra": "keep"}},
                "Chest": {"Health": {"Current": 70.5}},
                "RightArm": {"Effects": {"Fracture": {"Time": -1}}},
                "Stomach": {"Health": {"Current": 50.25, "Maximum": 60.75}}
            },
            "Hydration": {"Current": 61.8, "Maximum": 100.0},
            "Energy": {"Current": 49.1},
            "Temperature": {"Current": 36.6}
        }});
        let before = side.clone();
        let mut data = read_health_side(Some(&before));
        assert!(!write_health_side(Some(&mut side), &data), "投影未变不应触碰任何叶");
        assert_eq!(side, before);

        data.head.maximum = 45;
        assert!(write_health_side(Some(&mut side), &data));
        let mut expected = before.clone();
        expected["Health"]["BodyParts"]["Head"]["Health"]["Maximum"] = json!(45);
        assert_eq!(side, expected, "只改 Head.Maximum，80.9/未知字段/缺少叶全部原样");
        assert!(!write_health_side(Some(&mut Value::Null), &data));
    }
}
