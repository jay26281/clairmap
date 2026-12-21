//! 问答和导出使用本项目的完整请求复核拆分确认。

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use clairmap_contracts::cli::ErrorCode;
use serde_json::{Value, json};

use super::{ArgSpec, CommandError};
use crate::{infra::ids::HmacIds, modules::resolve::SplitId};

pub(super) const FIELD: &str = "current_confirmation";
pub(super) const ARG: ArgSpec =
    ArgSpec::option(FIELD, "凭据", "拆分错误的 JSON 回包中签发的确认凭据");
const LABEL: &str = "split-confirmation-v1";

pub(super) struct Request(Vec<u8>);

impl Request {
    pub(super) fn new(command: &str, split: &SplitId, inputs: Value) -> Result<Self, CommandError> {
        let mut payload = json!([command, split.requested, split.current, inputs]);
        payload.sort_all_objects();
        serde_json::to_vec(&payload)
            .map(Self)
            .map_err(|_| unavailable())
    }

    pub(super) fn issue(&self, ids: &HmacIds) -> Result<String, CommandError> {
        ids.labelled(LABEL, &[&self.0])
            .map(|tag| URL_SAFE_NO_PAD.encode(tag))
            .map_err(|_| unavailable())
    }

    fn matches(&self, ids: &HmacIds, credential: &str) -> bool {
        credential.len() == 43
            && URL_SAFE_NO_PAD.decode(credential).is_ok_and(|tag| {
                ids.labelled_verifies(LABEL, &[&self.0], &tag)
                    .unwrap_or(false)
            })
    }
}

pub(super) fn unavailable() -> CommandError {
    CommandError::new(ErrorCode::Internal, "无法生成拆分确认凭据")
}

#[derive(Clone, Copy)]
pub(super) enum Rejection {
    Missing,
    Mismatch,
}

impl Rejection {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Missing => "missing",
            Self::Mismatch => "mismatch",
        }
    }

    pub(super) fn error(self) -> CommandError {
        let message = match self {
            Self::Missing => "缺少本次请求的拆分确认凭据，请重新确认",
            Self::Mismatch => "确认之后模型或参数变了，请重新确认",
        };
        CommandError::new(ErrorCode::Conflict, message)
            .with_hint("先移除 --current 和 --current-confirmation，按当前参数重新执行并核对提示。")
    }
}

pub(super) fn verify(
    ids: &HmacIds,
    credential: Option<&str>,
    request: Option<&Request>,
) -> Result<(), Rejection> {
    let credential = credential.ok_or(Rejection::Missing)?;
    if request.is_some_and(|request| request.matches(ids, credential)) {
        Ok(())
    } else {
        Err(Rejection::Mismatch)
    }
}
