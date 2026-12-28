//! 预设记录的字段名适配。
//!
//! 4.1 起官方客户端写 PascalCase（`Id/Name/Root/Items`）；旧档与本项目写侧
//! 用 camelCase。读侧两套都认，`_id` 是旧档的 id 回退；写侧不由这里决定。

use serde_json::Value;

/// 同一字段的 camelCase / PascalCase 读取：小写优先，保持基线选择顺序。
pub(crate) fn pick<'a>(value: &'a Value, lower: &str, upper: &str) -> Option<&'a Value> {
    value.get(lower).or_else(|| value.get(upper))
}

/// 预设 id：`id`/`Id`，两者都无时回退旧档 `_id`。
pub(crate) fn build_id(build: &Value) -> Option<&str> {
    pick(build, "id", "Id")
        .and_then(Value::as_str)
        .or_else(|| build.get("_id").and_then(Value::as_str))
}

pub(crate) fn build_name(build: &Value) -> Option<&str> {
    pick(build, "name", "Name").and_then(Value::as_str)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn preset_field_names_read_both_casing_generations() {
        let official = json!({"Id": "a", "Name": "M4", "Root": "r", "Items": []});
        let project = json!({"id": "b", "name": "AK", "root": "r", "items": []});
        let legacy = json!({"_id": "c", "name": "old"});
        assert_eq!(build_id(&official), Some("a"));
        assert_eq!(build_name(&official), Some("M4"));
        assert_eq!(build_id(&project), Some("b"));
        assert_eq!(build_name(&project), Some("AK"));
        assert_eq!(build_id(&legacy), Some("c"));
        let both = json!({"id": "lower", "Id": "upper", "name": "lower", "Name": "upper"});
        assert_eq!(build_id(&both), Some("lower"));
        assert_eq!(build_name(&both), Some("lower"));
    }
}
