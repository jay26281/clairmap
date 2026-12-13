//! 从业务模块取得可索引字段；不读取原始导入对象，不解析资料。

use clairmap_contracts::ir::{BlockKind, Locator};
use clairmap_contracts::search::SearchField::{self, *};

use crate::infra::db::{Query, SqlError};
use crate::modules::{ingest, note, parse};

use super::{
    Channel,
    store::{Progress, Target},
};

pub(super) fn proof(view: &Query<'_>, target: &Target) -> Result<String, SqlError> {
    if !ingest::search_document(view, &target.document)? {
        return Ok("deleted".into());
    }
    Ok(match target.channel {
        Channel::Metadata => "metadata".into(), // 变动由同事务的目标 revision 栅栏覆盖。
        Channel::Ir => parse::search_generation(view, &target.document)?
            .map_or_else(|| "empty".into(), |g| g.to_string()),
        Channel::Note => note::search_version(view, &target.document, None)?.map_or_else(
            || "empty".into(),
            |v| format!("{}/{}", v.note_id, v.version_id),
        ),
    })
}

pub(super) struct Field {
    pub field: SearchField,
    pub text: String,
    pub id: String,
    pub version: String,
}

pub(super) fn provenance_fields(p: ingest::SearchProvenance) -> [(SearchField, Option<String>); 5] {
    [
        (FileName, p.file_name),
        (MemberPath, p.member_path),
        (Source, p.source),
        (OriginUrl, p.origin_url),
        (ReferrerUrl, p.referrer_url),
    ]
}

type BlockFields = [Option<(SearchField, String)>; 2];

pub(super) fn block_fields(
    view: &Query<'_>,
    document: &str,
    block: parse::IrBlock,
) -> Result<(BlockFields, Locator), SqlError> {
    let fields = match block.kind {
        BlockKind::Member { .. } => {
            // 只抑制完整路径一一对应的成员，叶名相同不能作为证据。
            let path = if ingest::search_has_unique_member(view, document, &block.text)? {
                None
            } else {
                Some((MemberPath, block.text))
            };
            [path, None]
        }
        BlockKind::KeyValue { key } => [Some((Text, block.text)), Some((Key, key))],
        _ => [Some((Text, block.text)), None],
    };
    Ok((fields, block.locator))
}

/// 找到下一字段。每次只读一条出处或一块；无内容也推进持久游标。
pub(super) enum Step {
    End,
    Skip(Progress),
    Field(Field),
}

pub(super) enum Fields {
    Metadata([(SearchField, Option<String>); 5]),
    Ir(BlockFields),
}

pub(super) fn next(
    view: &Query<'_>,
    target: &Target,
    p: &mut Progress,
    cached: &mut Option<Fields>,
) -> Result<Step, SqlError> {
    let doc = &target.document;
    if matches!(p.proof.as_str(), "deleted" | "empty") {
        return Ok(Step::End);
    }
    // 只在换出处、换块或从已持久化的偏移恢复时读库。
    let next_source = p.slot == 0 && p.offset == 0;
    if next_source || cached.is_none() {
        *cached = Some(match target.channel {
            Channel::Metadata => {
                let origin = if next_source {
                    ingest::search_provenance_after(view, doc, &p.source, 1)?.pop()
                } else {
                    Some(
                        ingest::search_provenance(view, doc, &p.source)?
                            .ok_or_else(|| SqlError::row_shape(0))?,
                    )
                };
                let Some(origin) = origin else {
                    return Ok(Step::End);
                };
                p.source.clone_from(&origin.id);
                if origin.note && note::search_version(view, doc, Some(&origin.id))?.is_none() {
                    let mut skip = p.clone();
                    skip.slot = 0;
                    skip.offset = 0;
                    return Ok(Step::Skip(skip));
                }
                Fields::Metadata(provenance_fields(origin))
            }
            Channel::Ir => {
                let generation = p.proof.parse().map_err(|_| SqlError::row_shape(0))?;
                let after = if p.source.is_empty() {
                    None
                } else if next_source {
                    Some(p.ordinal)
                } else {
                    p.ordinal.checked_sub(1)
                };
                let Some(block) = parse::ir_blocks_after(view, doc, generation, after, 1)?.pop()
                else {
                    return Ok(Step::End);
                };
                p.ordinal = block.seq;
                p.source.clone_from(&block.block_id);
                let (fields, _) = block_fields(view, doc, block)?;
                Fields::Ir(fields)
            }
            Channel::Note => return Ok(Step::End),
        });
    }
    let (field, text, version) = match cached.as_mut().expect("已加载字段") {
        Fields::Metadata(fields) => {
            let (field, text) = fields
                .get_mut(p.slot)
                .ok_or_else(|| SqlError::row_shape(0))?;
            (*field, text.take().unwrap_or_default(), String::new())
        }
        Fields::Ir(fields) => {
            let (field, text) = fields
                .get_mut(p.slot)
                .and_then(Option::take)
                .unwrap_or((Text, String::new()));
            (field, text, p.proof.clone())
        }
    };
    Ok(Step::Field(Field {
        field,
        text,
        id: p.source.clone(),
        version,
    }))
}

pub(super) fn slots(channel: Channel) -> usize {
    match channel {
        Channel::Metadata => 5,
        Channel::Ir => 2,
        Channel::Note => 1,
    }
}

pub(super) fn advance_field(channel: Channel, p: &mut Progress) {
    p.offset = 0;
    p.slot = (p.slot + 1) % slots(channel);
}
