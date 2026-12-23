//! 一份资料能不能发布进图谱的大小判断：给导入与重新解析的回执、流水线状态用。上限只有 [`extract::DOCUMENT_LIMIT`] 一处。

use super::maintenance::FAILED_PROJECTION;
use crate::infra::db::{Query, SqlError};
use crate::modules::{extract, parse};

/// 平均一格连同分隔符不少于几个字节，只用来在读完之前估“可能太大”。
const CELL_BYTES: u64 = 4;

/// 资料放不下（或可能放不下）时的结论。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OverLimit {
    /// 已经算出来确实超过；为假是只能估。
    pub(crate) certain: bool,
    /// 以前发布过，别的资料的风险会跟着停住。
    pub(crate) holds_others: bool,
}

/// 内容这么短的不可能超过：一格至少占一个字节（分隔符）。
pub(crate) fn may_exceed(bytes: u64) -> bool {
    bytes >= u64::from(extract::DOCUMENT_LIMIT)
}

/// 按表格读的资料放不放得下。`parsed` 为真是要问的那一代已经读完；没读完时按文件大小估。
pub(crate) fn over_limit(
    view: &Query<'_>,
    document: &str,
    parsed: bool,
    bytes: u64,
) -> Result<Option<OverLimit>, SqlError> {
    let limit = u64::from(extract::DOCUMENT_LIMIT);
    let certain = if !parsed {
        if bytes < limit * CELL_BYTES {
            return Ok(None);
        }
        false
    } else {
        let Some(head) = parse::current_ir(view, document)? else {
            return Ok(None);
        };
        if head.blocks > limit {
            true
        } else if extract::graph_input(view, document, head.generation)?.latest_done {
            // 段与提及都没超、图谱试过仍放不下的（关系太多），以图谱的结论为准。
            if !extract::exceeds_document_limit(view, document)? && !refused(view, document)? {
                return Ok(None);
            }
            true
        } else if head.blocks > limit / 2 {
            // 一格可以认出不止一条提及，抽取完才知道。
            false
        } else {
            return Ok(None);
        }
    };
    Ok(Some(OverLimit {
        certain,
        holds_others: published(view, document)?,
    }))
}

fn refused(view: &Query<'_>, document: &str) -> Result<bool, SqlError> {
    Ok(unpublished(view)?
        .iter()
        .any(|row| row.document == document && row.reason == "budget_exceeded"))
}

fn published(view: &Query<'_>, document: &str) -> Result<bool, SqlError> {
    if !crate::infra::db::has_migration(view, "grf", 1)? {
        return Ok(false);
    }
    Ok(view.query_i64(
        "SELECT EXISTS(SELECT 1 FROM grf_doc_projection
                       WHERE document_id=?1 AND published_input IS NOT NULL)",
        &[document.into()],
    )? != 0)
}

/// 图谱没能更新的一份资料。
pub(crate) struct Unpublished {
    pub(crate) document: String,
    pub(crate) reason: String,
    /// 以前发布过。没有发布过的不影响别的资料。
    pub(crate) published: bool,
}

/// 等着更新、而最近一次已经失败的资料；重排以后不在里面。
pub(crate) fn unpublished(view: &Query<'_>) -> Result<Vec<Unpublished>, SqlError> {
    if !crate::infra::db::has_migration(view, "grf", 1)? {
        return Ok(Vec::new());
    }
    view.query_all(
        &format!(
            "SELECT document_id,reason,published_input IS NOT NULL FROM grf_doc_projection
             WHERE state='pending' AND reason IN ({FAILED_PROJECTION}) ORDER BY document_id"
        ),
        &[],
        |row| {
            Ok(Unpublished {
                document: row.get_text(0)?,
                reason: row.get_text(1)?,
                published: row.get_i64(2)? != 0,
            })
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::extract::{
        ExtractRequest, ExtractScope, RulesetOptions, run_extract_committing,
    };
    use crate::modules::graph::{invalidate_document, maintain_session, stage_paragraphs};
    use crate::modules::ingest::test_support::TestProject;
    use clairmap_contracts::extract_cmd::ExtractTrigger;

    /// 抽取并真的发布一次；回（图谱拒收了没有，按大小判断的结论）。
    fn publish(paragraphs: &[&str]) -> (bool, Option<OverLimit>) {
        let project = TestProject::new();
        let reply = project
            .env
            .engine()
            .run_command(
                "note.add",
                serde_json::json!({"text": "虚构的大表", "no_parse": true}),
            )
            .expect("登记资料");
        let doc = reply.data["document_id"].as_str().expect("文档 ID");
        stage_paragraphs(&project.session, doc, 1, false, paragraphs);
        let summary = run_extract_committing(
            &project.session,
            &project.runtime.global,
            &ExtractRequest {
                trigger: ExtractTrigger::Manual,
                scope: ExtractScope::Queued,
                threads: 1,
                doc_timeout: std::time::Duration::from_secs(300),
                max_mentions: 50_000,
                interrupt: None,
                yara_max_mb: 1,
                sandbox: None,
            },
            None,
            Some(&invalidate_document),
        )
        .expect("抽取");
        assert_eq!((summary.failed, summary.truncated), (0, 0));
        // 要验的是大小，不是机器快慢。
        super::super::maintenance::with_test_run_budget(
            std::time::Duration::from_secs(3_600),
            || {
                maintain_session(
                    &project.session,
                    &project.runtime,
                    false,
                    RulesetOptions::default(),
                    None,
                )
            },
        )
        .expect("推进图谱");
        project
            .session
            .db
            .read(|view| {
                let refused = refused(view, doc)?;
                assert_ne!(refused, published(view, doc)?, "要么发布，要么报超过");
                Ok((refused, over_limit(view, doc, true, 0)?))
            })
            .expect("读")
    }

    const TOO_LARGE: Option<OverLimit> = Some(OverLimit {
        certain: true,
        holds_others: false,
    });

    // REQ: ING-001、GRF-001（D201：回执说的“太大”与图谱真正拒收的界线是同一个数，按内容块）
    #[test]
    fn ing_001_grf_001_the_block_limit_told_is_the_limit_enforced() {
        let limit = extract::DOCUMENT_LIMIT as usize;
        assert_eq!(publish(&vec!["甲"; limit]), (false, None));
        assert_eq!(publish(&vec!["甲"; limit + 1]), (true, TOO_LARGE));
    }

    // REQ: ING-001、GRF-001（D201：同上，按提及）
    #[test]
    fn ing_001_grf_001_the_mention_limit_told_is_the_limit_enforced() {
        let limit = extract::DOCUMENT_LIMIT as usize;
        let addresses: Vec<String> = (0..=limit)
            .map(|n| format!("10.20.{}.{}", n / 200, n % 200 + 1))
            .collect();
        let lines = |count: usize| -> Vec<String> {
            addresses[..count]
                .chunks(8)
                .map(|chunk| chunk.join(" , "))
                .collect()
        };
        for (count, expected) in [(limit, (false, None)), (limit + 1, (true, TOO_LARGE))] {
            let lines = lines(count);
            let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
            assert_eq!(publish(&lines), expected, "{count} 条提及");
        }
    }
}
