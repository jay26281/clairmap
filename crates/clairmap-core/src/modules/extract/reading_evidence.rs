//! 读法更新名单所需的只读模型证据。
use std::collections::BTreeMap;

use crate::infra::db::{Query, SqlError};

use super::{FactProducer, commit, store};

#[derive(Clone, Copy, Default)]
pub(crate) struct ReadingModelEvidence {
    pub(crate) header: bool,
    pub(crate) body_only: bool,
    pub(crate) body_committed: bool,
}

pub(crate) fn changed_reading_model_sources(
    view: &Query<'_>,
    sources: &[(String, u32)],
) -> Result<BTreeMap<String, ReadingModelEvidence>, SqlError> {
    let ids: Vec<_> = sources.iter().map(|(id, _)| id.clone()).collect();
    let mentions = store::changed_reading_model_sources(view, &ids)?;
    let stamps = commit::revisions_for(view, &ids)?;
    Ok(sources
        .iter()
        .map(|(id, generation)| {
            let (header, body_only) = mentions.get(id).copied().unwrap_or_default();
            let committed = |producer| {
                stamps
                    .get(id)
                    .and_then(|s| s.get(&producer))
                    .is_some_and(|s| s.generation == *generation)
            };
            (
                id.clone(),
                ReadingModelEvidence {
                    header: header || committed(FactProducer::ModelHeader),
                    body_only,
                    body_committed: committed(FactProducer::ModelNote)
                        || committed(FactProducer::ModelText),
                },
            )
        })
        .collect())
}
