//! S4 拆叠命令的结构化错误边界。
//!
//! 规划器与独立事务核心仍返回带前缀的内部码；Tauri 边界将内部码规范化为
//! `native_split:<code>`，并附带处置级别、阶段、操作 ID 与已证实的请求上下文。
//! 前端据 disposition 判断是否锁闭，不解析可读句子；写/撤回阶段未登记的码保守归 W3。

use crate::native_merge_error::Disposition;
use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SplitErrorContext {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observed_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_template_fingerprint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_plan_digest: Option<String>,
}

impl Default for SplitErrorContext {
    fn default() -> Self {
        Self {
            role: None,
            source_id: None,
            new_id: None,
            field: Some(crate::native_split::FIELD.to_string()),
            expected_sha256: None,
            observed_sha256: None,
            expected_template_fingerprint: None,
            expected_plan_digest: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SplitError {
    /// 形如 `native_split:template_changed`；码表与可读语言分离。
    pub code: String,
    pub disposition: Disposition,
    pub stage: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operation_id: Option<String>,
    /// 保留核心原始内部串，便于日志与回归定位。
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<SplitErrorContext>,
}

impl SplitError {
    fn suffix(message: &str) -> &str {
        message
            .strip_prefix("native_split_txn:")
            .or_else(|| message.strip_prefix("native_split:"))
            .unwrap_or(message)
    }

    /// 只按登记码分类；写/撤回阶段未登记或证据含义有歧义的码保守归 W3。
    pub fn classify(code: &str, stage: &str) -> Disposition {
        let suffix = Self::suffix(code);
        if matches!(suffix, "rolled_back" | "undo_rolled_back") {
            return Disposition::W1;
        }
        if matches!(suffix, "already_applied" | "committed_audit_pending")
            || suffix.contains("audit_pending")
        {
            return Disposition::W2;
        }
        if suffix.contains("recovery")
            || suffix.starts_with("ledger_")
            || suffix.starts_with("manifest_")
            || matches!(
                suffix,
                "ledger_state_inconsistent"
                    | "backup_invalid_recovery_required"
                    | "write_outcome_unknown"
                    | "undo_failed"
            )
        {
            return Disposition::W3;
        }
        if matches!(stage, "apply" | "undo") {
            let known_no_write = matches!(
                suffix,
                "busy"
                    | "not_current_profile"
                    | "app_data_unavailable"
                    | "database_unavailable"
                    | "clock_unavailable"
                    | "new_id_generation_failed"
                    | "absolute_paths_required"
                    | "operation_id_invalid"
                    | "operation_reused"
                    | "transaction_pending"
                    | "nothing_to_undo"
                    | "undo_conflict"
                    | "stale_preview"
                    | "template_changed"
                    | "plan_mismatch"
                    | "plan_before_hash_mismatch"
                    | "backup_failed"
                    | "backup_verify_failed"
                    | "write_failed"
                    | "bad_role"
                    | "new_id_invalid"
                    | "profile_json_invalid"
                    | "inventory_shape_unknown"
                    | "item_id_invalid"
                    | "item_id_ambiguous"
                    | "new_id_collision"
                    | "template_unusable"
                    | "amount_invalid"
                    | "occupancy_unproven"
                    | "no_empty_cell"
                    | "plan_digest_failed"
                    | "profile_span_lost"
                    | "unsupported_scalar_encoding"
                    | "plan_patch_failed"
                    | "source_id_invalid"
                    | "item_not_found"
                    | "not_top_level"
                    | "has_children"
                    | "unsupported_item"
                    | "gate_blocked"
            );
            if known_no_write {
                Disposition::W0
            } else {
                // `profile_unreadable` 在持久 COMMITTING 之后也可能返回，无法仅靠码区分阶段；
                // 未登记写码同样保守归 W3，由下一次 status 核对账本与盘面再决定门禁。
                Disposition::W3
            }
        } else {
            Disposition::W0
        }
    }

    pub fn new(code: &str, stage: &str, operation_id: Option<&str>) -> Self {
        let full = if code.starts_with("native_split:") {
            code.to_string()
        } else {
            format!("native_split:{code}")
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

    /// 兼容事务核心的 `native_split_txn:` 与规划器的 `native_split:`；畸形串归未分类。
    pub fn from_internal(message: String, stage: &str, operation_id: Option<&str>) -> Self {
        let suffix = message
            .strip_prefix("native_split_txn:")
            .or_else(|| message.strip_prefix("native_split:"))
            .unwrap_or("");
        let full = if !suffix.is_empty()
            && suffix
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            format!("native_split:{suffix}")
        } else {
            "native_split:unclassified_failure".to_string()
        };
        let mut error = Self::new(&full, stage, operation_id);
        if matches!(stage, "apply" | "undo") && error.code == "native_split:unclassified_failure" {
            error.disposition = Disposition::W3;
        }
        error.message = message;
        error
    }

    pub fn with_request(mut self, role: &str, source_id: &str, new_id: Option<&str>) -> Self {
        let ctx = self.context.get_or_insert_with(SplitErrorContext::default);
        ctx.role = Some(role.to_string());
        ctx.source_id = Some(source_id.to_string());
        ctx.new_id = new_id.map(str::to_string);
        self
    }

    pub fn with_hash(
        mut self,
        expected_sha256: Option<&str>,
        observed_sha256: Option<&str>,
    ) -> Self {
        let ctx = self.context.get_or_insert_with(SplitErrorContext::default);
        ctx.expected_sha256 = expected_sha256.map(str::to_string);
        ctx.observed_sha256 = observed_sha256.map(str::to_string);
        self
    }

    pub fn with_expected_plan(mut self, template_fingerprint: &str, plan_digest: &str) -> Self {
        let ctx = self.context.get_or_insert_with(SplitErrorContext::default);
        ctx.expected_template_fingerprint = Some(template_fingerprint.to_string());
        ctx.expected_plan_digest = Some(plan_digest.to_string());
        self
    }
}

impl fmt::Display for SplitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for SplitError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disposition_mapping_is_stable_and_conservative() {
        for (code, stage, want) in [
            ("native_split:stale_preview", "apply", Disposition::W0),
            (
                "native_split_txn:template_changed",
                "apply",
                Disposition::W0,
            ),
            ("native_split:plan_mismatch", "apply", Disposition::W0),
            (
                "native_split_txn:operation_reused",
                "apply",
                Disposition::W0,
            ),
            ("native_split_txn:undo_conflict", "undo", Disposition::W0),
            ("native_split:busy", "apply", Disposition::W0),
            ("native_split:amount_invalid", "preview", Disposition::W0),
            (
                "native_split:profile_unreadable",
                "preview",
                Disposition::W0,
            ),
            // 同一码可能在 COMMITTING 之后出现；写阶段保守要求下一次 status 核对。
            (
                "native_split_txn:profile_unreadable",
                "apply",
                Disposition::W3,
            ),
            (
                "native_split_txn:write_failed_recovery_required",
                "apply",
                Disposition::W3,
            ),
            (
                "native_split_txn:verify_failed_recovery_required",
                "apply",
                Disposition::W3,
            ),
            (
                "native_split_txn:undo_verify_failed_recovery_required",
                "undo",
                Disposition::W3,
            ),
            (
                "native_split_txn:manifest_write_failed",
                "apply",
                Disposition::W3,
            ),
            (
                "native_split_txn:ledger_decode_failed",
                "undo",
                Disposition::W3,
            ),
            (
                "native_split:unclassified_failure",
                "apply",
                Disposition::W3,
            ),
            (
                "native_split:unclassified_failure",
                "preview",
                Disposition::W0,
            ),
        ] {
            assert_eq!(SplitError::classify(code, stage), want, "{code}");
        }
    }

    #[test]
    fn internal_prefix_is_canonicalized_without_losing_raw_message() {
        let err = SplitError::from_internal(
            "native_split_txn:operation_reused".to_string(),
            "apply",
            Some("apply-1"),
        );
        assert_eq!(err.code, "native_split:operation_reused");
        assert_eq!(err.message, "native_split_txn:operation_reused");
        assert_eq!(err.disposition, Disposition::W0);
        assert_eq!(err.operation_id.as_deref(), Some("apply-1"));

        let malformed = SplitError::from_internal("panic: half message".to_string(), "apply", None);
        assert_eq!(malformed.code, "native_split:unclassified_failure");
        assert_eq!(malformed.message, "panic: half message");
        assert_eq!(malformed.disposition, Disposition::W3);
        let read = SplitError::from_internal(String::new(), "preview", None);
        assert_eq!(read.code, "native_split:unclassified_failure");
        assert_eq!(read.disposition, Disposition::W0);
    }

    #[test]
    fn serialized_object_keeps_camel_fields_and_request_context() {
        let err = SplitError::new("plan_mismatch", "apply", Some("apply-1"))
            .with_request("pmc", "source", Some("new-id"))
            .with_hash(Some("before"), Some("after"))
            .with_expected_plan("tpl-fp", "plan-digest");
        let v = serde_json::to_value(&err).unwrap();
        assert_eq!(v["code"], "native_split:plan_mismatch");
        assert_eq!(v["disposition"], "W0");
        assert_eq!(v["stage"], "apply");
        assert_eq!(v["operationId"], "apply-1");
        assert_eq!(v["message"], "native_split:plan_mismatch");
        assert_eq!(v["context"]["role"], "pmc");
        assert_eq!(v["context"]["sourceId"], "source");
        assert_eq!(v["context"]["newId"], "new-id");
        assert_eq!(v["context"]["field"], "upd.StackObjectsCount");
        assert_eq!(v["context"]["expectedSha256"], "before");
        assert_eq!(v["context"]["observedSha256"], "after");
        assert_eq!(v["context"]["expectedTemplateFingerprint"], "tpl-fp");
        assert_eq!(v["context"]["expectedPlanDigest"], "plan-digest");
        let back: SplitError = serde_json::from_value(v).unwrap();
        assert_eq!(back, err);
    }
}
