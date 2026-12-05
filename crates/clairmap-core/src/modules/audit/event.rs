//! 审计事件的内存形态与哈希（ADR-0028 第 6 条、docs/specs/log-events.md 第 4 节）。
//!
//! `hash = hex(SHA-256(prev_hash 的 64 个 ASCII 字符 ‖ 0x00 ‖ JCS(去掉 hash 字段的事件)))`。
//!
//! 事件对象由数据库列重建，字段名与省略规则与契约 `clairmap_contracts::audit::AuditEvent` 一致
//! （`project_id`、`target` 为空时省略；`detail` 为空时省略）。`via`、`action`、`outcome` 在这里保持为文本，
//! 校验链时不要求本程序认识每个动作，所以较新的程序写入的新动作不会让旧程序无法校验。

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use super::jcs::{self, JcsError};
use crate::infra::db::hex_lower;

/// 链上第一条事件的 `prev_hash`：64 个 `0`。
pub(crate) const GENESIS_HASH: &str =
    "0000000000000000000000000000000000000000000000000000000000000000";

/// 一条事件（不含 `hash`）。
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct EventFields {
    pub(crate) schema_version: u32,
    pub(crate) id: String,
    pub(crate) seq: u64,
    pub(crate) time: String,
    pub(crate) client_id: String,
    pub(crate) project_id: Option<String>,
    pub(crate) via: String,
    pub(crate) action: String,
    pub(crate) outcome: String,
    pub(crate) target: Option<String>,
    pub(crate) detail: Option<Value>,
    pub(crate) prev_hash: String,
}

impl EventFields {
    /// 去掉 `hash` 字段的事件对象，哈希的输入。
    pub(crate) fn body(&self) -> Value {
        let mut map = Map::new();
        map.insert("schema_version".into(), Value::from(self.schema_version));
        map.insert("id".into(), Value::from(self.id.as_str()));
        map.insert("seq".into(), Value::from(self.seq));
        map.insert("time".into(), Value::from(self.time.as_str()));
        map.insert("client_id".into(), Value::from(self.client_id.as_str()));
        if let Some(project_id) = &self.project_id {
            map.insert("project_id".into(), Value::from(project_id.as_str()));
        }
        map.insert("via".into(), Value::from(self.via.as_str()));
        map.insert("action".into(), Value::from(self.action.as_str()));
        map.insert("outcome".into(), Value::from(self.outcome.as_str()));
        if let Some(target) = &self.target {
            map.insert("target".into(), Value::from(target.as_str()));
        }
        if let Some(detail) = &self.detail {
            map.insert("detail".into(), detail.clone());
        }
        map.insert("prev_hash".into(), Value::from(self.prev_hash.as_str()));
        Value::Object(map)
    }

    /// 本条事件的哈希。
    pub(crate) fn hash(&self) -> Result<String, JcsError> {
        event_hash(&self.prev_hash, &self.body())
    }

    /// `detail` 的规范化文本，存入 `aud_event.detail`；没有 detail 时为 `None`。
    pub(crate) fn detail_text(&self) -> Result<Option<String>, JcsError> {
        self.detail.as_ref().map(jcs::canonicalize).transpose()
    }
}

/// `SHA-256(prev_hash ‖ 0x00 ‖ JCS(body))` 的小写十六进制。
pub(crate) fn event_hash(prev_hash: &str, body: &Value) -> Result<String, JcsError> {
    let canonical = jcs::canonicalize(body)?;
    let mut hasher = Sha256::new();
    hasher.update(prev_hash.as_bytes());
    hasher.update([0u8]);
    hasher.update(canonical.as_bytes());
    Ok(hex_lower(&hasher.finalize()))
}

#[cfg(test)]
mod tests {
    use clairmap_contracts::audit::{AUDIT_EVENT_VERSION, AuditAction, AuditEvent, Outcome, Via};
    use serde_json::json;

    use super::*;

    fn sample() -> EventFields {
        EventFields {
            schema_version: 1,
            id: "0190aaaa-0000-7000-8000-000000000001".to_string(),
            seq: 1,
            time: "2026-11-29T00:00:00.000Z".to_string(),
            client_id: "0190aaaa-0000-7000-8000-0000000000c1".to_string(),
            project_id: None,
            via: "cli".to_string(),
            action: "import".to_string(),
            outcome: "success".to_string(),
            target: None,
            detail: None,
            prev_hash: GENESIS_HASH.to_string(),
        }
    }

    #[test]
    fn log_002_genesis_is_64_zero_characters() {
        assert_eq!(GENESIS_HASH.len(), 64);
        assert!(GENESIS_HASH.bytes().all(|b| b == b'0'));
    }

    #[test]
    fn log_002_hash_formula_is_prev_hash_text_nul_jcs() {
        let fields = sample();
        let body = fields.body();
        let jcs_text = jcs::canonicalize(&body).unwrap();
        let mut expected = Sha256::new();
        expected.update(format!("{GENESIS_HASH}\u{0}{jcs_text}").as_bytes());
        assert_eq!(fields.hash().unwrap(), hex_lower(&expected.finalize()));
        assert_eq!(fields.hash().unwrap().len(), 64);
        // prev_hash 以 64 个 ASCII 字符（而不是 32 字节）进入输入：改一个字符哈希就变
        let mut other = fields.clone();
        other.prev_hash = format!("1{}", &GENESIS_HASH[1..]);
        assert_ne!(other.hash().unwrap(), fields.hash().unwrap());
    }

    #[test]
    fn log_002_hash_is_a_fixed_known_value() {
        // 固定的已知答案：格式一旦发布就不能变（ADR-0028 第 6 条）。换实现时用它对拍。
        let mut fields = sample();
        fields.detail = Some(json!({ "files": 3, "phase": "done" }));
        fields.target = Some("batch-1".to_string());
        let canonical = jcs::canonicalize(&fields.body()).unwrap();
        assert_eq!(
            canonical,
            "{\"action\":\"import\",\"client_id\":\"0190aaaa-0000-7000-8000-0000000000c1\",\
             \"detail\":{\"files\":3,\"phase\":\"done\"},\"id\":\"0190aaaa-0000-7000-8000-000000000001\",\
             \"outcome\":\"success\",\"prev_hash\":\"0000000000000000000000000000000000000000000000000000000000000000\",\
             \"schema_version\":1,\"seq\":1,\"target\":\"batch-1\",\"time\":\"2026-11-29T00:00:00.000Z\",\"via\":\"cli\"}"
        );
        // 用 Python 的 hashlib 独立算出的结果：SHA-256(64 个 '0' ‖ 0x00 ‖ 上面的规范化文本)
        assert_eq!(
            fields.hash().unwrap(),
            "c59baec588d207e77d133884398637031281a16a8ac104ea3bd60826cc6c624c"
        );
    }

    #[test]
    fn log_002_each_field_change_changes_the_hash() {
        let base = sample();
        let reference = base.hash().unwrap();
        let variants: Vec<EventFields> = vec![
            EventFields {
                id: "x".into(),
                ..base.clone()
            },
            EventFields {
                seq: 2,
                ..base.clone()
            },
            EventFields {
                time: "2026-11-29T00:00:01.000Z".into(),
                ..base.clone()
            },
            EventFields {
                client_id: "other".into(),
                ..base.clone()
            },
            EventFields {
                project_id: Some("p".into()),
                ..base.clone()
            },
            EventFields {
                via: "gui".into(),
                ..base.clone()
            },
            EventFields {
                action: "export".into(),
                ..base.clone()
            },
            EventFields {
                outcome: "failure".into(),
                ..base.clone()
            },
            EventFields {
                target: Some("t".into()),
                ..base.clone()
            },
            EventFields {
                detail: Some(json!({ "n": 1 })),
                ..base.clone()
            },
            EventFields {
                schema_version: 2,
                ..base.clone()
            },
        ];
        for variant in variants {
            assert_ne!(variant.hash().unwrap(), reference, "{variant:?}");
        }
    }

    #[test]
    fn log_001_body_matches_the_contract_shape() {
        // 事件对象与契约 AuditEvent 的序列化（去掉 hash）逐字段一致，包括省略规则。
        for (project_id, target, detail) in [
            (None, None, None),
            (
                Some("p1"),
                Some("t1"),
                Some(json!({ "n": 2, "phase": "begin" })),
            ),
            (None, Some("t1"), None),
        ] {
            let fields = EventFields {
                project_id: project_id.map(str::to_string),
                target: target.map(str::to_string),
                detail: detail.clone(),
                action: "db_migrate".to_string(),
                ..sample()
            };
            let event = AuditEvent {
                schema_version: AUDIT_EVENT_VERSION,
                id: fields.id.clone(),
                seq: fields.seq,
                time: fields.time.clone(),
                client_id: fields.client_id.clone(),
                project_id: fields.project_id.clone(),
                via: Via::Cli,
                action: AuditAction::DbMigrate,
                outcome: Outcome::Success,
                target: fields.target.clone(),
                detail: detail.unwrap_or(Value::Null),
                prev_hash: fields.prev_hash.clone(),
                hash: "a".repeat(64),
            };
            let mut contract = serde_json::to_value(&event).unwrap();
            contract.as_object_mut().unwrap().remove("hash");
            assert_eq!(fields.body(), contract);
        }
    }

    #[test]
    fn log_002_floats_in_detail_are_rejected() {
        let mut fields = sample();
        fields.detail = Some(json!({ "ratio": 0.5 }));
        assert_eq!(fields.hash(), Err(JcsError::Float));
        assert_eq!(fields.detail_text(), Err(JcsError::Float));
    }
}
