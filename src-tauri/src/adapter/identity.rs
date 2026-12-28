//! 存档里的版本身份。
//!
//! `spt.version` 是 SPT 版本；4.1 起 `Info.GameVersion` 变成版本标识（如
//! `edge_of_darkness`），只在缺少前者时作显示回退。这里只负责如实取出标签，
//! 不用它做能力闸门——字段形状由各域的适配函数直接兼容。

use serde_json::Value;

/// 存档首页与角色页共用的版本标签；缺失或类型不符时返回空串（保持基线展示）。
pub(crate) fn profile_version_label(raw: &Value) -> String {
    raw.pointer("/spt/version")
        .and_then(Value::as_str)
        .or_else(|| {
            raw.pointer("/characters/pmc/Info/GameVersion")
                .and_then(Value::as_str)
        })
        .unwrap_or("")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn spt_version_wins_over_legacy_fallback() {
        let raw = json!({
            "spt": { "version": "4.1.6 (40743)" },
            "characters": { "pmc": { "Info": { "GameVersion": "edge_of_darkness" } } }
        });
        assert_eq!(profile_version_label(&raw), "4.1.6 (40743)");
    }

    #[test]
    fn game_version_is_only_a_display_fallback() {
        let raw = json!({
            "spt": { "version": 5 },
            "characters": { "pmc": { "Info": { "GameVersion": "edge_of_darkness" } } }
        });
        assert_eq!(profile_version_label(&raw), "edge_of_darkness");
        assert_eq!(profile_version_label(&json!({})), "");
    }
}
