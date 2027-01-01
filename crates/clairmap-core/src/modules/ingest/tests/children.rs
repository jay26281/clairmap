//! 子文件成为文档（ING-009；ADR-0036 D61）：成员出处、`expand` 批次、“所在位置”与 `doc list --parent`。
//!
//! 这里不起 worker：暂存的子文件直接经 `Vault::stage_stream` 准备，再在写事务里交给 `record_children`——消费循环在任务提交时
//! 调用的就是它（接线在 `modules::parse::lane` 与 `infra::sandbox::pool_tests` 的端到端用例里）。

use clairmap_contracts::ingest::{DuplicatePolicy, codes};
use clairmap_contracts::ir::ChildRelation;
use sha2::{Digest, Sha256};

use super::support::{TestProject, ids_of, vault_of, write_tx};
use crate::infra::db::SqlError;
use crate::infra::ids::HmacIds;
use crate::infra::jobs::{self, Claimed, JobKind, TaskState};
use crate::infra::vault::{Expect, StagedObject, Vault};
use crate::modules::ingest::store;
use crate::modules::ingest::{
    ChildInput, ChildRecorded, ChildSpec, ContentContext, ExpandBatch, FileOrigin, IngestError,
    Prepared, ProvenanceKind, count_children, document_detail, document_location,
    finish_expand_batch, list_children, member_provenance_id, prepare_bytes, record_children,
    record_content,
};
use crate::modules::project::ProjectSession;

/// 经读事务调用 `children` 的查询：它们的失败是 `IngestError`，读事务只认 `SqlError`（与 `report` 里同一套映射）。
fn read_children<T>(
    session: &ProjectSession,
    query: impl FnOnce(&crate::infra::db::Query<'_>) -> Result<T, IngestError>,
) -> T {
    session
        .db
        .read(|view| {
            query(view).map_err(|error| match error {
                IngestError::Sql(error) => error,
                _ => SqlError::row_shape(0),
            })
        })
        .expect("读")
}

const BATCH: &str = "0190aaaa-0000-7000-8000-0000000000b1";
const OP_ID: &str = "op-children";

/// 把一段内容当作磁盘上导入的文件登记（批次 [`BATCH`]），返回它的 `Prepared`（含文档 ID）。
fn import_file(session: &ProjectSession, name: &str, bytes: &[u8]) -> Prepared {
    let prepared = prepare_bytes(session, bytes).expect("准备");
    let ids = ids_of(session);
    let abs = format!("/资料/{name}");
    let item = crate::modules::ingest::file_item_ids(&ids, BATCH, abs.as_bytes()).expect("ID");
    write_tx(session, |tx| {
        record_content(
            tx,
            &prepared,
            &ContentContext {
                on_duplicate: DuplicatePolicy::Append,
                source: None,
                kind: ProvenanceKind::File {
                    batch_id: BATCH,
                    ordinal: 0,
                    origin: FileOrigin {
                        provenance_id: &item.provenance_id,
                        method: codes::method::FILE,
                        parent_document_id: None,
                        relation: None,
                        abs_path: &abs,
                        path_raw: None,
                        rel_path: None,
                        file_name: name,
                        size: Some(prepared.size),
                        modified_ms: None,
                        created_ms: None,
                        zone_raw: None,
                        origin_url: None,
                        referrer_url: None,
                        zone_id: None,
                    },
                },
            },
        )
    });
    prepared
}

/// 入队并认领 `subject` 的解析任务（代次 0）。
fn claim(session: &ProjectSession, subject: &str) -> Claimed {
    write_tx(session, |tx| {
        jobs::enqueue_once(tx, JobKind::Parse, subject, 0)?;
        Ok::<_, SqlError>(
            jobs::claim_next(tx, OP_ID, &std::collections::BTreeSet::new())?.expect("刚入队的任务"),
        )
    })
}

/// 一个成员的描述（名字、原始字节、关系、修改时间）与内容。
struct Member {
    name: String,
    raw: Option<Vec<u8>>,
    content: Vec<u8>,
    relation: ChildRelation,
    modified: Option<i64>,
}

impl Member {
    fn new(name: &str, content: &[u8]) -> Self {
        Self {
            name: name.to_string(),
            raw: None,
            content: content.to_vec(),
            relation: ChildRelation::ArchiveMember,
            modified: None,
        }
    }

    fn raw(mut self, raw: &[u8]) -> Self {
        self.raw = Some(raw.to_vec());
        self
    }

    fn modified(mut self, ms: i64) -> Self {
        self.modified = Some(ms);
        self
    }
}

/// 把成员暂存进对象存储（`Vault::stage_stream`），返回 `record_children` 的输入。
fn stage<'a, 'v>(
    vault: &'v Vault,
    ids: &HmacIds,
    members: &'a [Member],
) -> Vec<ChildInput<'a, 'v>> {
    members
        .iter()
        .map(|member| {
            let sha256: [u8; 32] = Sha256::digest(&member.content).into();
            let staged: StagedObject<'v> = vault
                .stage_stream(
                    &ids.object_id(&sha256),
                    &member.content[..],
                    Expect {
                        sha256,
                        len: member.content.len() as u64,
                    },
                )
                .expect("暂存");
            ChildInput {
                staged,
                sha256,
                size: member.content.len() as u64,
                spec: ChildSpec {
                    name: &member.name,
                    name_raw: member.raw.as_deref(),
                    relation: member.relation,
                    modified: member.modified,
                },
            }
        })
        .collect()
}

/// 发布 `members`（`parent` 是容器任务），返回每个子文件的结果与本次用的 `expand` 批次状态。
fn record(
    session: &ProjectSession,
    parent: &Claimed,
    members: &[Member],
) -> (Vec<ChildRecorded>, ExpandBatch) {
    let vault = vault_of(session);
    let ids = ids_of(session);
    let inputs = stage(&vault, &ids, members);
    let mut batch = ExpandBatch::new();
    let recorded = write_tx(session, |tx| {
        record_children(tx, &ids, parent, &mut batch, inputs)
    });
    (recorded, batch)
}

fn documents(session: &ProjectSession) -> i64 {
    session
        .db
        .read(|view| view.query_i64("SELECT count(*) FROM ing_document WHERE deleted = 0", &[]))
        .expect("计数")
}

fn batches_of_kind(session: &ProjectSession, kind: &str) -> i64 {
    session
        .db
        .read(|view| {
            view.query_i64(
                "SELECT count(*) FROM ing_batch WHERE kind = ?1 AND deleted = 0",
                &[crate::infra::db::Param::from(kind)],
            )
        })
        .expect("计数")
}

// REQ: ING-009（子文件成为文档：发布对象、建文档、入队解析任务、写成员出处；ADR-0036 D61 第 1、2 点）
#[test]
fn ing_009_children_become_documents_with_member_provenance_and_parse_tasks() {
    let project = TestProject::new();
    let session = &project.session;
    let outer = import_file(session, "外层.zip", b"outer archive bytes");
    let parent = claim(session, &outer.document_id);
    let objects_before = vault_of(session).scan_ids().count();
    let gbk = [0xB1, 0xA8, 0xB8, 0xE6, 0x2E, 0x74, 0x78, 0x74];
    let members = [
        Member::new("a/内层.rar", b"inner archive").modified(1_700_000_000_000),
        Member::new("b/c.txt", b"leaf text"),
        Member::new("报告.txt", b"gbk named").raw(&gbk),
    ];
    let (recorded, batch) = record(session, &parent, &members);
    assert!(recorded.iter().all(|child| child.new_document));
    assert!(batch.is_open());
    assert_eq!(batch.published(), 3);

    // 对象发布（3 个），暂存不留。
    let vault = vault_of(session);
    assert_eq!(vault.scan_ids().count(), objects_before + 3);
    assert_eq!(vault.sweep_child_staging().expect("清扫"), 0);
    // 文档：容器自己 1 个加 3 个子文件。
    assert_eq!(documents(session), 4);
    let ids = ids_of(session);
    for (child, member) in recorded.iter().zip(&members) {
        let sha256: [u8; 32] = Sha256::digest(&member.content).into();
        assert_eq!(
            child.document_id,
            crate::modules::ingest::document_id_of(&ids.object_id(&sha256))
        );
        let row = session
            .db
            .read(|view| store::find_document(view, &child.document_id))
            .expect("读")
            .expect("文档存在");
        assert_eq!(row.size, member.content.len() as u64);
        assert_eq!(row.sha256, crate::modules::ingest::sha256_hex(&sha256));
        // 内容读得回来（对象完整、密钥与关联数据对得上）。
        assert_eq!(
            vault.verify(&ids.object_id(&sha256)).expect("校验"),
            row.size
        );
        // 入队的解析任务：指向整棵树的根，层数为父任务加一。
        let task = session
            .db
            .read(|view| jobs::latest_task(view, &child.document_id))
            .expect("读")
            .expect("有任务");
        assert_eq!(
            session
                .db
                .read(|view| jobs::root_task_of(view, &child.document_id))
                .expect("读")
                .as_deref(),
            Some(parent.root_task_id.as_str())
        );
        assert_eq!(task.generation, 0);
        // 成员出处。
        let provenance = session
            .db
            .read(|view| store::list_provenance(view, &child.document_id, 10, 0))
            .expect("读");
        assert_eq!(provenance.len(), 1);
        let row = &provenance[0];
        assert_eq!(row.provenance_id, child.provenance_id);
        assert_eq!(row.method, codes::method::MEMBER);
        assert_eq!(
            row.parent_document_id.as_deref(),
            Some(outer.document_id.as_str())
        );
        assert_eq!(
            row.relation.as_deref(),
            Some(codes::relation::ARCHIVE_MEMBER)
        );
        assert_eq!(row.rel_path.as_deref(), Some(member.name.as_str()));
        assert_eq!(row.abs_path, None);
        assert_eq!(row.size, Some(member.content.len() as u64));
        assert_eq!(row.file_modified_ms, member.modified);
        assert_eq!(row.path_raw.as_deref(), member.raw.as_deref());
    }
    // `doc list --parent`：按成员展开的先后（一次提交里的出处 HLC 相同，先后靠批内序号）。
    let listed = read_children(session, |view| {
        list_children(view, &outer.document_id, 10, 0)
    });
    assert_eq!(
        listed
            .0
            .iter()
            .map(|row| row.document_id.as_str())
            .collect::<Vec<_>>(),
        recorded
            .iter()
            .map(|child| child.document_id.as_str())
            .collect::<Vec<_>>()
    );
    // `file_name` 是路径最后一段。
    let names: Vec<Option<String>> = recorded
        .iter()
        .map(|child| {
            session
                .db
                .read(|view| store::list_provenance(view, &child.document_id, 1, 0))
                .expect("读")[0]
                .file_name
                .clone()
        })
        .collect();
    assert_eq!(
        names,
        [
            Some("内层.rar".to_string()),
            Some("c.txt".to_string()),
            Some("报告.txt".to_string())
        ]
    );

    // `expand` 批次：懒建、运行中；收尾后记 `done`，计数是累计值。
    let expand_id = expand_batch_id(session);
    let batch_id = session
        .db
        .read(|view| store::find_batch(view, &expand_id))
        .expect("读")
        .expect("批次");
    assert_eq!(batch_id.kind, codes::kind::EXPAND);
    assert_eq!(
        batch_id.run.as_ref().expect("运行记录").state,
        codes::state::RUNNING
    );
    write_tx(session, |tx| finish_expand_batch(tx, &batch));
    let finished = session
        .db
        .read(|view| store::find_batch(view, batch_id.batch_id.as_str()))
        .expect("读")
        .expect("批次");
    let run = finished.run.expect("运行记录");
    assert_eq!(run.state, codes::state::DONE);
    assert_eq!(run.counts.files_seen, 3);
    assert_eq!(run.counts.imported, 3);
    assert_eq!(run.counts.duplicate, 0);
    assert_eq!(batches_of_kind(session, codes::kind::EXPAND), 1);
}

// REQ: ING-009（内容已在库里的子文件只追加出处、不重复存储、不入队；同名成员有序号；ADR-0036 D61 第 1、3 点）
#[test]
fn ing_009_duplicate_content_only_appends_a_provenance_with_a_same_name_ordinal() {
    let project = TestProject::new();
    let session = &project.session;
    let outer = import_file(session, "外层.zip", b"outer");
    let parent = claim(session, &outer.document_id);
    let jobs_before = session
        .db
        .read(|view| jobs::count(view, JobKind::Parse))
        .expect("计数");
    let members = [
        Member::new("dup.bin", b"same content"),
        Member::new("dup.bin", b"same content"),
        Member::new("dup.bin", b"other content"),
    ];
    let (recorded, batch) = record(session, &parent, &members);
    assert_eq!(
        recorded
            .iter()
            .map(|child| child.new_document)
            .collect::<Vec<_>>(),
        [true, false, true]
    );
    assert_eq!(recorded[0].document_id, recorded[1].document_id);
    assert_ne!(recorded[0].document_id, recorded[2].document_id);
    // 同名同内容的两个成员：出处 ID 不同（同名序号 0 与 1），文档只有一个。
    assert_ne!(recorded[0].provenance_id, recorded[1].provenance_id);
    assert_ne!(recorded[0].provenance_id, recorded[2].provenance_id);
    let first = session
        .db
        .read(|view| store::list_provenance(view, &recorded[0].document_id, 10, 0))
        .expect("读");
    assert_eq!(first.len(), 2, "重复内容追加了一条出处");
    // 解析任务：只给新内容入队（重复内容不入队）。
    assert_eq!(
        session
            .db
            .read(|view| jobs::count(view, JobKind::Parse))
            .expect("计数"),
        jobs_before + 2
    );
    // 批次计数：3 个成员，2 个新文档、1 个重复。
    write_tx(session, |tx| finish_expand_batch(tx, &batch));
    let expand_id = expand_batch_id(session);
    let run = session
        .db
        .read(|view| store::find_batch(view, &expand_id))
        .expect("读")
        .expect("批次")
        .run
        .expect("运行记录");
    assert_eq!(run.counts.files_seen, 3);
    assert_eq!(run.counts.imported, 2);
    assert_eq!(run.counts.duplicate, 1);
    // 容器的直接子文件（去重）：两个文档。
    assert_eq!(
        read_children(session, |view| count_children(
            view,
            &outer.document_id,
            false
        )),
        2
    );
}

/// 本项目唯一的 `expand` 批次 ID。
fn expand_batch_id(session: &ProjectSession) -> String {
    session
        .db
        .read(|view| {
            view.query_opt(
                "SELECT batch_id FROM ing_batch WHERE kind = 'expand' AND deleted = 0",
                &[],
                |row| row.get_text(0),
            )
        })
        .expect("读")
        .expect("有 expand 批次")
}

// REQ: ING-009（重新解析同一个容器不生重复的出处；成员出处 ID 用容器里存的名称字节；ADR-0036 D61 第 3 点）
#[test]
fn ing_009_reparsing_the_same_container_adds_no_provenance_and_ids_use_the_stored_name_bytes() {
    let project = TestProject::new();
    let session = &project.session;
    let ids = ids_of(session);
    let outer = import_file(session, "外层.zip", b"outer");
    let parent = claim(session, &outer.document_id);
    // UTF-16LE 存的名称（“a.txt”）：无损字节里有 0x00。
    let utf16 = [0x61, 0x00, 0x2E, 0x00, 0x74, 0x00, 0x78, 0x00, 0x74, 0x00];
    let members = [
        Member::new("dir/a.txt", b"member a").raw(&utf16),
        Member::new("dir/b.txt", b"member b"),
    ];
    let (first, _) = record(session, &parent, &members);
    // 第二代（解析器升级、补了口令之后）：同样的成员再发布一遍。
    let (second, _) = record(session, &parent, &members);
    assert_eq!(
        first
            .iter()
            .map(|child| child.provenance_id.clone())
            .collect::<Vec<_>>(),
        second
            .iter()
            .map(|child| child.provenance_id.clone())
            .collect::<Vec<_>>()
    );
    for child in &first {
        let rows = session
            .db
            .read(|view| store::list_provenance(view, &child.document_id, 10, 0))
            .expect("读");
        assert_eq!(rows.len(), 1, "出处没有重复");
    }
    assert_eq!(documents(session), 3, "文档也没有重复");

    // 出处 ID 的输入：容器文档、关系、名称的无损字节、同名序号。名称字节含 0x00 也能算（UTF-16 存的名称）。
    // 公式：`prv_` + hex(HMAC(id_key, "member" ‖ 0x00 ‖ 容器文档 ‖ 0x00 ‖ 关系 ‖ 0x00 ‖ 名称字节 ‖ 0x00 ‖ 序号))[0..32]。
    let with_nul = member_provenance_id(&ids, &outer.document_id, "archive_member", &utf16, 0)
        .expect("含 0x00 的名称");
    let mut input = Vec::new();
    input.extend_from_slice(b"member\0");
    input.extend_from_slice(outer.document_id.as_bytes());
    input.push(0);
    input.extend_from_slice(b"archive_member\0");
    input.extend_from_slice(&utf16);
    // 名称之后的分隔符与不带前导零的十进制同名序号（0）。
    input.push(0);
    input.push(b'0');
    // 独立地按公式算一遍（不经 `member_provenance_id` 用的那个 HMAC 入口）。
    let mut mac =
        <hmac::Hmac<sha2::Sha256> as hmac::KeyInit>::new_from_slice(&*session.keys.id_key())
            .expect("HMAC 接受任意长度的密钥");
    hmac::Mac::update(&mut mac, &input);
    let expected = crate::infra::db::hex_lower(&hmac::Mac::finalize(mac).into_bytes());
    assert_eq!(with_nul, format!("prv_{}", &expected[..32]));
    assert_ne!(
        with_nul,
        member_provenance_id(&ids, &outer.document_id, "archive_member", &utf16, 1)
            .expect("序号 1")
    );
    assert_ne!(
        with_nul,
        member_provenance_id(&ids, &outer.document_id, "attachment", &utf16, 0)
            .expect("另一种关系")
    );
    // 名称是合法 UTF-8 时，带不带 `name_raw` 算出来的一样（原始字节就是 UTF-8 字节）。
    assert_eq!(
        member_provenance_id(
            &ids,
            &outer.document_id,
            "archive_member",
            "目录/文件.txt".as_bytes(),
            0
        )
        .expect("无 raw"),
        member_provenance_id(
            &ids,
            &outer.document_id,
            "archive_member",
            "目录/文件.txt".as_bytes(),
            0
        )
        .expect("有 raw")
    );
    // 容器文档或关系含 0x00 仍然被拒绝（不静默拼接）。
    assert!(member_provenance_id(&ids, "doc_\0x", "archive_member", b"a", 0).is_err());
    assert!(member_provenance_id(&ids, &outer.document_id, "archive\0member", b"a", 0).is_err());
}

// REQ: ING-009（没有发布任何子文件的运行不建 expand 批次；ADR-0036 D61 第 4 点）
#[test]
fn ing_009_expand_batch_is_only_created_when_a_child_is_published() {
    let project = TestProject::new();
    let session = &project.session;
    let outer = import_file(session, "外层.zip", b"outer");
    let parent = claim(session, &outer.document_id);
    let empty = ExpandBatch::new();
    assert!(!empty.is_open());
    write_tx(session, |tx| finish_expand_batch(tx, &empty));
    assert_eq!(batches_of_kind(session, codes::kind::EXPAND), 0);
    // 发布过子文件、但批次状态没有交给收尾的调用方：批次不在库里（状态是调用方带着走的）。
    let (_, batch) = record(session, &parent, &[Member::new("a.txt", b"a")]);
    assert_eq!(batches_of_kind(session, codes::kind::EXPAND), 1);
    let id = expand_batch_id(session);
    write_tx(session, |tx| finish_expand_batch(tx, &batch));
    assert_eq!(
        session
            .db
            .read(|view| store::find_batch(view, &id))
            .expect("读")
            .expect("批次")
            .run
            .expect("运行记录")
            .state,
        codes::state::DONE
    );
    // 收尾只对 `running` 的批次生效：再收一次什么也不变。
    write_tx(session, |tx| finish_expand_batch(tx, &batch));
    assert_eq!(batches_of_kind(session, codes::kind::EXPAND), 1);
}

// REQ: ING-009（doc show 的“所在位置”：从最早一条成员出处回溯到磁盘上的文件；doc list --parent；ADR-0036 D61 第 7 点）
#[test]
fn ing_009_document_location_walks_up_to_the_file_on_disk_and_lists_children() {
    let project = TestProject::new();
    let session = &project.session;
    let outer = import_file(session, "外层.zip", b"outer archive");
    let root = claim(session, &outer.document_id);
    // 外层.zip › a/内层.rar › b/c.txt
    let (inner, _) = record(
        session,
        &root,
        &[Member::new("a/内层.rar", b"inner archive")],
    );
    let inner_id = inner[0].document_id.clone();
    let inner_task = claim(session, &inner_id);
    assert_eq!(inner_task.root_task_id, root.root_task_id);
    assert_eq!(inner_task.depth, 1);
    let (leaf, _) = record(session, &inner_task, &[Member::new("b/c.txt", b"leaf")]);
    let leaf_id = leaf[0].document_id.clone();

    // 磁盘上的文件没有“所在位置”。
    assert!(read_children(session, |view| document_location(view, &outer.document_id)).is_none());
    let location =
        read_children(session, |view| document_location(view, &leaf_id)).expect("有所在位置");
    assert_eq!(location.member_name, "b/c.txt");
    assert_eq!(location.other_occurrences, 0);
    assert_eq!(location.containers.len(), 2);
    assert_eq!(location.containers[0].document_id, outer.document_id);
    assert_eq!(location.containers[0].name, "外层.zip");
    assert_eq!(location.containers[0].method, codes::method::FILE);
    assert_eq!(location.containers[0].relation, None);
    assert_eq!(location.containers[1].document_id, inner_id);
    assert_eq!(location.containers[1].name, "a/内层.rar");
    assert_eq!(location.containers[1].method, codes::method::MEMBER);
    assert_eq!(
        location.containers[1].relation.as_deref(),
        Some(codes::relation::ARCHIVE_MEMBER)
    );
    // 内层自己的所在位置只有一层。
    let inner_location =
        read_children(session, |view| document_location(view, &inner_id)).expect("有所在位置");
    assert_eq!(inner_location.containers.len(), 1);
    assert_eq!(inner_location.member_name, "a/内层.rar");

    // 同一内容出现在多处：取最早一条成员出处，其余的处数记在 `other_occurrences`。
    // 叶子的解析任务先消费掉（队列里不留它），再导入另一个容器。
    let leaf_task = claim(session, &leaf_id);
    write_tx(session, |tx| {
        let outcome = crate::infra::sandbox::AttemptOutcome::bare(
            clairmap_contracts::worker::AttemptResult::Done,
            None,
        );
        jobs::finish_with_budget(tx, &leaf_task, &outcome, jobs::TreeBudget::ABSOLUTE)
    });
    let second_outer = import_file(session, "另一个.zip", b"another archive");
    let second_root = claim(session, &second_outer.document_id);
    assert_eq!(second_root.subject_id, second_outer.document_id);
    record(session, &second_root, &[Member::new("x/c.txt", b"leaf")]);
    let again =
        read_children(session, |view| document_location(view, &leaf_id)).expect("有所在位置");
    assert_eq!(again.member_name, "b/c.txt", "仍然显示最早的一处");
    assert_eq!(again.other_occurrences, 1);

    // `doc list --parent`：外层的直接子文件只有内层；内层的直接子文件是叶子。
    let (rows, total) = read_children(session, |view| {
        list_children(view, &outer.document_id, 10, 0)
    });
    assert_eq!(total, 1);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].document_id, inner_id);
    let (rows, total) = read_children(session, |view| list_children(view, &inner_id, 10, 0));
    assert_eq!(total, 1);
    assert_eq!(rows[0].document_id, leaf_id);
    // 分页。
    let (rows, total) = read_children(session, |view| {
        list_children(view, &second_outer.document_id, 10, 1)
    });
    assert_eq!(total, 1);
    assert!(rows.is_empty());
}

// REQ: ING-009（库里的记录自相矛盾时拒绝：同一个文档 ID 对应不同长度的内容）
#[test]
fn ing_009_a_document_row_whose_size_differs_from_the_child_is_an_integrity_error() {
    let project = TestProject::new();
    let session = &project.session;
    let outer = import_file(session, "外层.zip", b"outer");
    let parent = claim(session, &outer.document_id);
    let ids = ids_of(session);
    let vault = vault_of(session);
    // 先让一个文档行登记成“内容 X、长度 1”，再把同一份内容（长度 4）当子文件发布。
    let sha256: [u8; 32] = Sha256::digest(b"abcd").into();
    let document_id = crate::modules::ingest::document_id_of(&ids.object_id(&sha256));
    write_tx(session, |tx| {
        store::insert_document(
            tx,
            &store::NewDocument {
                document_id: &document_id,
                object_id: &crate::infra::db::hex_lower(&ids.object_id(&sha256).0),
                sha256: &crate::modules::ingest::sha256_hex(&sha256),
                size: 1,
            },
        )
    });
    let members = [Member::new("abcd.txt", b"abcd")];
    let inputs = stage(&vault, &ids, &members);
    let mut batch = ExpandBatch::new();
    let result = session.db.write(
        crate::infra::db::OpSpec::new(
            clairmap_contracts::audit::AuditAction::Import,
            clairmap_contracts::audit::Via::Cli,
        ),
        |tx| record_children(tx, &ids, &parent, &mut batch, inputs),
    );
    assert!(
        matches!(
            result,
            Err(crate::infra::db::WriteError::Op(
                IngestError::Integrity { .. }
            ))
        ),
        "{result:?}"
    );
    // 事务回滚：文档行没有被改写。
    assert_eq!(documents(session), 2);
}

// REQ: PRS-014（出处路径的公开查询：成员出处给成员路径，文件出处给绝对路径；wxapkg 的 AppID 候选从这里取路径，
//       解析模块不读 `ing_` 表；ADR-0036 D70 第 6 点）
#[test]
fn prs_014_provenance_paths_give_member_and_file_paths_for_the_appid_candidates() {
    use crate::modules::ingest::provenance_paths;
    use crate::modules::parse::wxapkg_appids;
    let project = TestProject::new();
    let session = &project.session;
    // 磁盘上的文件在 AppID 目录下；它的一个成员又在另一个 AppID 目录下。
    let outer = import_file(session, "wx1234567890abcdef/__APP__.wxapkg", b"outer");
    let parent = claim(session, &outer.document_id);
    let members = [
        Member::new("wxabcdef0123456789/app-service.js", b"js"),
        Member::new("plain.txt", b"text"),
    ];
    let (recorded, _) = record(session, &parent, &members);
    let paths_of = |document: &str| {
        session
            .db
            .read(|view| {
                provenance_paths(view, document).map_err(|error| match error {
                    IngestError::Sql(error) => error,
                    _ => SqlError::row_shape(0),
                })
            })
            .expect("读")
    };
    assert_eq!(
        paths_of(&outer.document_id),
        ["/资料/wx1234567890abcdef/__APP__.wxapkg"]
    );
    assert_eq!(
        paths_of(&recorded[0].document_id),
        ["wxabcdef0123456789/app-service.js"]
    );
    assert_eq!(paths_of(&recorded[1].document_id), ["plain.txt"]);
    assert_eq!(
        wxapkg_appids(&paths_of(&recorded[0].document_id)),
        ["wxabcdef0123456789"]
    );
    assert_eq!(
        wxapkg_appids(&paths_of(&outer.document_id)),
        ["wx1234567890abcdef"]
    );
    assert!(wxapkg_appids(&paths_of(&recorded[1].document_id)).is_empty());
    // 没有出处的文档：空。
    assert!(paths_of("doc_0000000000000000000000000000").is_empty());
}

// REQ: ING-004、ING-009（`doc list --parent` 列出容器的直接子文件；`doc show` 带“所在位置”；磁盘上的文件两者都没有；
//       ADR-0036 D61 第 7 点）
#[test]
fn ing_009_doc_list_parent_and_doc_show_location_go_through_the_read_queries() {
    use crate::modules::ingest::report;
    use clairmap_contracts::ingest::codes;
    use clairmap_contracts::ingest::{DocListParams, DocShowParams};
    let project = TestProject::new();
    let session = &project.session;
    let outer = import_file(session, "外层.zip", b"outer");
    let parent = claim(session, &outer.document_id);
    let members = [
        Member::new("a.txt", b"content a"),
        Member::new("dir/b.txt", b"content b"),
    ];
    let (recorded, _) = record(session, &parent, &members);

    // `doc list --parent`：按成员的先后列出子文件，总数是去重后的个数。
    let list = report::document_list(
        session,
        &DocListParams {
            parent: Some(outer.document_id.clone()),
            limit: Some(1),
            offset: Some(1),
            ..DocListParams::default()
        },
    )
    .expect("列子文件");
    assert_eq!(list.page.total, 2);
    assert_eq!(list.page.offset, 1);
    assert_eq!(list.page.limit, 1);
    assert_eq!(
        list.documents
            .iter()
            .map(|doc| doc.document_id.as_str())
            .collect::<Vec<_>>(),
        [recorded[1].document_id.as_str()]
    );
    // 父文档可以只给能唯一确定它的前缀。
    let by_prefix = report::document_list(
        session,
        &DocListParams {
            parent: Some(outer.document_id[..12].to_string()),
            ..DocListParams::default()
        },
    )
    .expect("列子文件");
    assert_eq!(by_prefix.page.total, 2);
    // 磁盘上的文件没有子文件；含糊或不存在的前缀是错误。
    let plain = report::document_list(
        session,
        &DocListParams {
            parent: Some(recorded[0].document_id.clone()),
            ..DocListParams::default()
        },
    )
    .expect("列子文件");
    assert_eq!(plain.page.total, 0);
    assert!(plain.documents.is_empty());
    assert!(
        report::document_list(
            session,
            &DocListParams {
                parent: Some("doc_00000000".to_string()),
                ..DocListParams::default()
            },
        )
        .is_err(),
        "不存在的前缀"
    );

    // `doc show`：子文件带“所在位置”，容器自己与磁盘上的文件没有。
    let show = |document: &str| DocShowParams {
        document: document.to_string(),
        project: None,
        content: false,
        limit: None,
        offset: None,
    };
    let detail = document_detail(session, &show(&recorded[1].document_id)).expect("详情");
    let location = detail.location.expect("子文件有所在位置");
    assert_eq!(location.containers.len(), 1);
    assert_eq!(location.containers[0].document_id, outer.document_id);
    assert_eq!(location.containers[0].name, "外层.zip");
    assert_eq!(location.containers[0].method, codes::method::FILE);
    assert_eq!(location.containers[0].relation, None);
    assert_eq!(location.member_name, "dir/b.txt");
    assert_eq!(location.other_occurrences, 0);
    assert!(detail.hints.is_none(), "提示由命令层填");
    let container = document_detail(session, &show(&outer.document_id)).expect("详情");
    assert!(container.location.is_none(), "磁盘上的文件没有所在位置");
    // 成员出处也出现在 `doc provenance` 里（容器与关系随行）。
    let provenance = report::document_provenance(
        session,
        &clairmap_contracts::ingest::DocProvenanceParams {
            document: recorded[0].document_id.clone(),
            project: None,
            limit: None,
            offset: None,
        },
    )
    .expect("出处");
    assert_eq!(provenance.provenance.len(), 1);
    let entry = &provenance.provenance[0];
    assert_eq!(entry.method, codes::method::MEMBER);
    assert_eq!(
        entry.parent_document_id.as_deref(),
        Some(outer.document_id.as_str())
    );
    assert_eq!(
        entry.relation.as_deref(),
        Some(codes::relation::ARCHIVE_MEMBER)
    );
    // 成员路径在 `rel_path` 里（规范 ingest.md 第 9 节）；`path`（`abs_path`）为空。
    assert_eq!(entry.path, None);
    assert_eq!(entry.rel_path.as_deref(), Some("a.txt"));
    assert_eq!(entry.file_name.as_deref(), Some("a.txt"));
    assert!(!entry.path_lossy);
    assert!(entry.path_raw_b64.is_none());
}

#[test]
fn ing_009_log_003_doc_delete_preserves_shared_children_and_suppresses_explicit_members() {
    let project = TestProject::new();
    let session = &project.session;
    let engine = project.env.engine();
    let outer = import_file(session, "容器.zip", b"synthetic container");
    let parent = claim(session, &outer.document_id);
    let members = [
        Member::new("保留.txt", b"independent document"),
        Member::new("撤下.txt", b"explicitly removed member"),
        Member::new("随容器退出.txt", b"dependent document"),
    ];
    let (recorded, _) = record(session, &parent, &members);
    let shared = &recorded[0].document_id;
    let removed = &recorded[1].document_id;
    let dependent = &recorded[2].document_id;
    let independent = import_file(session, "另一个文件.txt", &members[0].content);
    assert_eq!(independent.document_id, *shared);
    let delete = |doc: &str| {
        engine
            .run_command("doc.delete", serde_json::json!({"document":doc,"yes":true}))
            .unwrap()
            .data
    };
    assert_eq!(delete(removed)["deleted"], 1);
    let (expanded, _) = record(session, &parent, &members);
    assert!(!expanded.iter().any(|record| record.document_id == *removed));
    assert_eq!(delete(&outer.document_id)["deleted"], 2);
    session
        .db
        .read(|view| {
            assert!(super::super::search_document(view, shared)?);
            assert!(!super::super::search_document(view, removed)?);
            assert!(!super::super::search_document(view, dependent)?);
            assert!(!jobs::owns_attempt(view, &parent)?);
            assert_eq!(
                jobs::latest_task(view, dependent)?.unwrap().state,
                TaskState::Retired
            );
            Ok(())
        })
        .unwrap();
}

// REQ: ING-004、ING-009（容器连同成员注销后再展开：成员也是重新登记，不是普通的重复）
#[test]
fn ing_009_members_of_a_deleted_container_are_counted_as_registered_again() {
    let project = TestProject::new();
    let session = &project.session;
    let outer = import_file(session, "容器.zip", b"synthetic container");
    let parent = claim(session, &outer.document_id);
    let members = [
        Member::new("甲.txt", b"member one"),
        Member::new("乙.txt", b"member two"),
        Member::new("丙.txt", b"member two"),
    ];
    let counts = |batch: &ExpandBatch| {
        write_tx(session, |tx| finish_expand_batch(tx, batch));
        let id = session
            .db
            .read(|view| store::batch_ids(view, Some(codes::kind::EXPAND)))
            .expect("读")
            .pop()
            .expect("批次");
        let run = session
            .db
            .read(|view| store::find_batch(view, &id))
            .expect("读")
            .and_then(|row| row.run)
            .expect("运行记录");
        assert!(!run.counts.restored_unknown);
        (
            run.counts.imported,
            run.counts.duplicate,
            run.counts.restored,
        )
    };
    let (_, batch) = record(session, &parent, &members);
    assert_eq!(counts(&batch), (2, 1, 0));

    let deleted = project
        .env
        .engine()
        .run_command(
            "doc.delete",
            serde_json::json!({"document": outer.document_id, "yes": true}),
        )
        .expect("注销")
        .data;
    assert_eq!(deleted["deleted"], 3);
    let (_, batch) = record(session, &parent, &members);
    assert_eq!(counts(&batch), (0, 3, 2));
}

// REQ: ING-017、ING-009（同一批两个容器里有同一份，另一个很晚才展开：用户中途改的类别不算没改）
#[test]
fn ing_017_a_choice_made_between_two_expansions_is_not_reported_as_kept() {
    use clairmap_contracts::classify::{DocClassifyParams, KeptSource};

    let project = TestProject::new();
    let session = &project.session;
    write_tx(session, |tx| {
        crate::modules::classify::save_batch(tx, BATCH, Some("business_data"), &[])
    });
    let early = import_file(session, "先展开.zip", b"first container");
    let early = claim(session, &early.document_id);
    let late = import_file(session, "后展开.zip", b"second container");
    let member = [Member::new("甲.txt", b"shared member")];
    let (recorded, _) = record(session, &early, &member);
    let document = &recorded[0].document_id;
    let current = || {
        session
            .db
            .read(|view| crate::modules::classify::human_category(view, document))
            .expect("读")
            .map(|kept| kept.category)
    };
    assert_eq!(current().as_deref(), Some("business_data"));
    write_tx(session, |tx| {
        let params = DocClassifyParams {
            category: Some("credentials".into()),
            ..DocClassifyParams::default()
        };
        crate::modules::classify::apply(tx, document, &params, "cli").map(|_| ())
    });
    let late = claim(session, &late.document_id);
    record(session, &late, &member);
    assert_eq!(current().as_deref(), Some("credentials"), "后展开的不盖掉");
    for source in [KeptSource::Manual, KeptSource::Import] {
        let kept = session
            .db
            .read(|view| crate::modules::ingest::kept_category::kept(view, BATCH, source))
            .expect("读");
        assert!(kept.is_empty(), "{source:?}");
    }
}
