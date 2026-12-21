use super::*;
use crate::modules::ingest::test_support::{TestProject, write_tx};
use serde_json::json;

const IP: &str = "192.0.2.42";

struct Fixture {
    project: TestProject,
    document: String,
    block: String,
    body_len: usize,
}

impl Fixture {
    fn new() -> Self {
        let project = TestProject::new();
        let engine = project.env.engine();
        let added = engine
            .run_command("note.add", json!({"text": "虚构夹具", "no_parse": true}))
            .unwrap();
        let document = added.data["document_id"].as_str().unwrap().to_owned();
        let body = format!("{IP} ").repeat(8);
        graph::stage_paragraphs(&project.session, &document, 0, false, &[&body]);
        engine
            .run_command("pipeline.run", json!({"segment": ["extract", "graph"]}))
            .unwrap();
        let mentions = engine
            .run_command("mention.list", json!({"doc": document}))
            .unwrap();
        let items = mentions.data["items"].as_array().unwrap();
        assert_eq!(items.len(), 8);
        let block = items[0]["block_id"].as_str().unwrap().to_owned();
        assert!(items.iter().all(|item| item["block_id"] == block));
        Self {
            project,
            document,
            block,
            body_len: body.len(),
        }
    }

    fn extend_body(&self, bytes: usize) {
        write_tx(&self.project.session, |tx| {
            let affected = parse::pad_block_text_for_test(
                tx,
                &self.document,
                0,
                &self.block,
                "",
                &" ".repeat(bytes),
            )?;
            assert_eq!(affected, 1);
            Ok::<_, SqlError>(())
        });
    }

    fn read<T>(&self, f: impl FnOnce(&Snapshot<'_, '_>, &Scope<'_>) -> ReadResult<T>) -> T {
        self.project
            .runtime
            .global
            .read(|global| {
                Ok(self.project.session.db.read(|view| {
                    let epoch = ingest::location_document(view, &self.document)?.unwrap();
                    let scope = Scope {
                        project: &self.project.project_id,
                        document: &self.document,
                        epoch,
                    };
                    Ok(graph::with_snapshot(view, global, |snap| f(snap, &scope)))
                }))
            })
            .unwrap()
            .unwrap()
            .unwrap()
    }

    fn page(&self, start: &Position) -> (Vec<String>, Option<Position>) {
        self.read(|snap, scope| {
            let mut result = output(LocateState::Exact, None, snap.projection());
            let next = reverse(
                snap,
                scope,
                0,
                &self.block,
                None,
                start,
                8,
                true,
                &mut result,
            )?;
            assert_eq!(result.entities.len(), 1);
            assert_eq!(result.entities[0].supports.len(), result.mentions.len());
            let ids = result.mentions.into_iter().map(|m| m.mention_id).collect();
            Ok((ids, next))
        })
    }
}

#[test]
fn prv_003_cached_supports_keep_reverse_location_eight_mib_boundary() {
    let fixture = Fixture::new();
    // 每条扣块正文、原文和规范值、八条共享支持及本提及的支持。
    let full_block = MAX_EVIDENCE_BYTES / 8 - 2 * IP.len() - 8 * 512 - 512;
    assert_eq!(full_block, 1_043_948);
    fixture.extend_body(full_block - fixture.body_len);
    let (all, next) = fixture.page(&Position::default());
    assert_eq!(all.len(), 8);
    assert!(next.is_none());

    fixture.extend_body(1);
    let (first, next) = fixture.page(&Position::default());
    assert_eq!(first, all[..7]);
    let (second, next) = fixture.page(&next.expect("多一字节时应续页"));
    assert_eq!(second, all[7..]);
    assert!(next.is_none());
}

#[test]
fn prv_003_cached_location_block_still_rejects_second_misaligned_mention() {
    let fixture = Fixture::new();
    fixture.read(|snap, scope| {
        let ids =
            extract::evidence_at_block(snap.view, scope.document, &fixture.block, None, None, 8)?;
        assert_eq!(ids.len(), 8);
        let check = |id: &str, offset: u32| {
            let loc = extract::evidence_location(snap.view, id)?.unwrap();
            let span = Span {
                start: loc.span.start + offset,
                end: loc.span.end + offset,
            };
            checked_mention(
                snap,
                scope,
                0,
                id,
                (&loc.block_id, span, &loc.parts),
                mention_revision(loc.revision, &loc.revision_by)?,
                true,
                &mut EvidenceBudget::default(),
            )
        };
        assert_eq!(check(&ids[0], 0)?.unwrap().windows.len(), 1);
        let block = snap
            .location_block(scope.document, 0, &fixture.block)?
            .unwrap();
        assert!(matches!(
            check(&ids[1], 1),
            Err(ReadError::Sql(error)) if error == SqlError::row_shape(0)
        ));
        let reused = snap
            .location_block(scope.document, 0, &fixture.block)?
            .unwrap();
        assert!(std::rc::Rc::ptr_eq(&block, &reused));
        Ok(())
    });
}
