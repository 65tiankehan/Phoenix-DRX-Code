//! S4 合并命令的结构化错误边界。
//!
//! 核心规划器继续使用带 `native_merge:` 前缀的稳定内部码；Tauri 边界将其连同处置级别、
//! 阶段与上下文序列化为对象。前端据 disposition 判断能否解锁，不解析可读句子，也不把
//! 未知写错误当成已恢复。

use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Disposition {
    /// 原档未动，未产生成功。
    #[serde(rename = "W0")]
    W0,
    /// 已证实恢复到操作前的完整字节。
    #[serde(rename = "W1")]
    W1,
    /// 已提交或幂等已提交，不是回滚失败。
    #[serde(rename = "W2")]
    W2,
    /// 未判明或需恢复：停止该档合并写入与撤回，等待受控恢复。
    #[serde(rename = "W3")]
    W3,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeErrorContext {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observed_sha256: Option<String>,
}

impl Default for MergeErrorContext {
    fn default() -> Self {
        Self {
            role: None,
            target_id: None,
            source_id: None,
            field: Some(crate::native_merge_txn::FIELD.to_string()),
            expected_sha256: None,
            observed_sha256: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeError {
    /// 形如 `native_merge:write_result_unknown`；码表与可读语言分离。
    pub code: String,
    pub disposition: Disposition,
    pub stage: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operation_id: Option<String>,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<MergeErrorContext>,
}

impl MergeError {
    fn suffix(message: &str) -> &str {
        message.strip_prefix("native_merge:").unwrap_or(message)
    }

    /// 只按已登记码分类。写/撤回阶段出现未登记码时保守归 W3；只读阶段未写原档归 W0。
    pub fn classify(code: &str, stage: &str) -> Disposition {
        let suffix = Self::suffix(code);
        if matches!(
            suffix,
            "verify_failed_rolled_back" | "journal_failed_rolled_back" | "rolled_back"
        ) {
            return Disposition::W1;
        }
        if matches!(suffix, "already_applied" | "committed_audit_pending")
            || suffix.contains("audit_pending")
        {
            return Disposition::W2;
        }
        if suffix.contains("recovery")
            || suffix.contains("rollback_failed")
            || suffix.contains("rollback_skipped")
            || suffix.contains("needs_recovery")
            || suffix == "write_result_unknown"
            || suffix == "undo_failed"
            || suffix == "ledger_unreadable"
            || suffix == "ledger_stale"
        {
            return Disposition::W3;
        }
        if matches!(stage, "apply" | "undo") {
            let known_no_write = matches!(
                suffix,
                "busy"
                    | "not_current_profile"
                    | "profile_unreadable"
                    | "app_data_unavailable"
                    | "database_unavailable"
                    | "operation_id_invalid"
                    | "transaction_pending"
                    | "operation_reused"
                    | "nothing_to_undo"
                    | "undo_conflict"
                    | "undo_intent_failed"
                    | "intent_failed"
                    | "backup_failed"
                    | "backup_unavailable"
                    | "stale_preview"
                    | "profile_changed"
                    | "template_changed"
                    | "plan_mismatch"
                    | "write_failed"
                    | "not_enough_room"
                    | "source_would_empty"
                    | "unsupported_item"
                    | "metadata_mismatch"
                    | "target_missing"
                    | "source_missing"
                    | "item_id_ambiguous"
                    | "complex_upd"
                    | "invalid_count"
                    | "template_unusable"
                    | "gate_blocked"
                    | "unsupported_profile"
                    | "version_unsupported"
                    | "invalid_operation"
            );
            if known_no_write {
                Disposition::W0
            } else {
                Disposition::W3
            }
        } else {
            Disposition::W0
        }
    }

    pub fn new(code: &str, stage: &str, operation_id: Option<&str>) -> Self {
        let full = if code.starts_with("native_merge:") {
            code.to_string()
        } else {
            format!("native_merge:{code}")
        };
        Self {
            disposition: Self::classify(&full, stage),
            code: full.clone(),
            stage: stage.to_string(),
            operation_id: operation_id.map(str::to_string),
            message: full,
            context: None,
        }
    }

    pub fn with_pair(mut self, role: &str, target_id: &str, source_id: &str) -> Self {
        let ctx = self.context.get_or_insert_with(MergeErrorContext::default);
        ctx.role = Some(role.to_string());
        ctx.target_id = Some(target_id.to_string());
        ctx.source_id = Some(source_id.to_string());
        self
    }

    pub fn with_hash(
        mut self,
        expected_sha256: Option<&str>,
        observed_sha256: Option<&str>,
    ) -> Self {
        let ctx = self.context.get_or_insert_with(MergeErrorContext::default);
        ctx.expected_sha256 = expected_sha256.map(str::to_string);
        ctx.observed_sha256 = observed_sha256.map(str::to_string);
        self
    }

    /// 兼容旧核心返回的 `native_merge:<internal>`；空/畸形串不伪装成已知 W0。
    pub fn from_internal(message: String, stage: &str, operation_id: Option<&str>) -> Self {
        let suffix = message.strip_prefix("native_merge:").unwrap_or("");
        let full = if !suffix.is_empty()
            && suffix
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            format!("native_merge:{suffix}")
        } else {
            "native_merge:unclassified_failure".to_string()
        };
        let mut error = Self::new(&full, stage, operation_id);
        if matches!(stage, "apply" | "undo") && error.code == "native_merge:unclassified_failure" {
            error.disposition = Disposition::W3;
        }
        error.message = message;
        error
    }
}

impl fmt::Display for MergeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for MergeError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disposition_mapping_is_stable_and_conservative() {
        for (code, stage, want) in [
            (
                "native_merge:verify_failed_rolled_back",
                "apply",
                Disposition::W1,
            ),
            (
                "native_merge:verify_failed_rollback_failed",
                "apply",
                Disposition::W3,
            ),
            (
                "native_merge:write_result_unknown",
                "apply",
                Disposition::W3,
            ),
            ("native_merge:backup_failed", "apply", Disposition::W0),
            ("native_merge:transaction_pending", "apply", Disposition::W0),
            ("native_merge:recovery_required", "undo", Disposition::W3),
            (
                "native_merge:unclassified_failure",
                "apply",
                Disposition::W3,
            ),
            (
                "native_merge:ledger_decode_failed",
                "preview",
                Disposition::W0,
            ),
        ] {
            assert_eq!(MergeError::classify(code, stage), want, "{code}");
        }
    }

    #[test]
    fn serialized_object_keeps_legacy_message_and_camel_fields() {
        let err = MergeError::new("backup_failed", "apply", Some("apply-1"))
            .with_pair("pmc", "target", "source")
            .with_hash(Some("aa"), None);
        let v = serde_json::to_value(&err).unwrap();
        assert_eq!(v["disposition"], "W0");
        assert_eq!(v["stage"], "apply");
        assert_eq!(v["operationId"], "apply-1");
        assert_eq!(v["message"], "native_merge:backup_failed");
        assert_eq!(v["context"]["targetId"], "target");
        assert_eq!(v["context"]["expectedSha256"], "aa");
        assert!(v["context"].get("observedSha256").is_none());
        let back: MergeError = serde_json::from_value(v).unwrap();
        assert_eq!(back, err);
    }

    #[test]
    fn malformed_internal_error_never_claims_unmodified() {
        let err = MergeError::from_internal("panic: half message".to_string(), "apply", Some("a"));
        assert_eq!(err.disposition, Disposition::W3);
        assert_eq!(err.code, "native_merge:unclassified_failure");
    }
}
