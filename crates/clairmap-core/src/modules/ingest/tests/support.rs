//! 测试辅助：开好的临时项目与项目会话。随手记、流水线与命令层的测试复用（`ingest::test_support`）。

use clairmap_contracts::audit::{AuditAction, Via};
use clairmap_contracts::common::Hlc;

use crate::infra::db::{OpError, OpSpec, SqlError, Tx};
use crate::infra::ids::HmacIds;
use crate::infra::vault::Vault;
use crate::modules::project::{
    LifecycleLock, NewProject, ProjectSession, create, open_session_for_write,
};
use crate::runtime::Runtime;
use crate::runtime::test_support::Env;

/// 一个临时环境里的默认项目与它的写会话。
///
/// 字段顺序就是释放顺序：会话（项目库）先于运行时，临时目录最后。
pub(crate) struct TestProject {
    /// 默认项目的写会话。
    pub(crate) session: ProjectSession,
    /// 运行时（全局库、主密钥）。
    pub(crate) runtime: Runtime,
    /// 默认项目的 ID。
    pub(crate) project_id: String,
    /// 临时目录。
    pub(crate) env: Env,
}

impl TestProject {
    /// 初始化临时环境并打开默认项目的写会话。
    pub(crate) fn new() -> Self {
        let env = Env::new();
        let runtime = env.init();
        let project_id = runtime.default_project_id.clone();
        let session = open_session_for_write(&runtime.project_env(), &project_id).expect("会话");
        Self {
            session,
            runtime,
            project_id,
            env,
        }
    }

    /// 同一个项目的另一个写会话（另一组数据库连接）。
    pub(crate) fn open_session(&self) -> ProjectSession {
        self.session_of(&self.project_id)
    }

    /// 任意项目的写会话。
    pub(crate) fn session_of(&self, project_id: &str) -> ProjectSession {
        open_session_for_write(&self.runtime.project_env(), project_id).expect("会话")
    }

    /// 新建一个正式项目，返回它的 ID。
    pub(crate) fn create_project(&self, company: &str, short: &str) -> String {
        let lock = LifecycleLock::acquire(&self.env.data_dir(), std::time::Duration::from_secs(5))
            .expect("取生命周期锁");
        create(
            &self.runtime.project_env(),
            &lock,
            &NewProject {
                company_name: company.to_string(),
                short_name: short.to_string(),
                ..NewProject::default()
            },
        )
        .expect("创建项目")
        .id
    }
}

/// 打开会话所属项目的对象存储。
pub(crate) fn vault_of(session: &ProjectSession) -> Vault {
    Vault::open(&session.dir, &session.keys).expect("打开对象存储")
}

/// 会话所属项目的 ID 计算器。
pub(crate) fn ids_of(session: &ProjectSession) -> HmacIds {
    HmacIds::new(session.keys.id_key())
}

/// 在会话的项目库里开一个单事务写（记 `import` 事件）；闭包失败时测试直接失败。
pub(crate) fn write_tx<R, E: OpError + std::fmt::Debug>(
    session: &ProjectSession,
    body: impl FnOnce(&mut Tx<'_>) -> Result<R, E>,
) -> R {
    session
        .db
        .write(OpSpec::new(AuditAction::Import, Via::Cli), body)
        .expect("写事务")
}

/// 给排序夹具指定导入时间，使同毫秒的样本不受实际提交节奏影响。
pub(crate) fn seed_document_import_hlc(
    tx: &mut Tx<'_>,
    document: &str,
    hlc: Hlc,
) -> Result<(), SqlError> {
    let packed = hlc.pack().map_err(|_| SqlError::row_shape(0))?;
    tx.execute(
        "UPDATE ing_document SET created_hlc=?2 WHERE document_id=?1",
        &[document.into(), packed.into()],
    )?;
    Ok(())
}

/// 只为合成的 IR 或提及登记资料身份。此夹具不提供可读取的对象。
pub(crate) fn seed_document(
    tx: &mut Tx<'_>,
    document: &str,
) -> Result<(), crate::infra::db::SqlError> {
    use sha2::{Digest, Sha256};
    let digest = crate::infra::db::hex_lower(&Sha256::digest(document.as_bytes()));
    super::super::store::insert_document(
        tx,
        &super::super::store::NewDocument {
            document_id: document,
            object_id: &digest,
            sha256: &digest,
            size: 4096,
        },
    )?;
    Ok(())
}

/// 计时用的真实出处记录。外包可直接超限，也可逐层展开后超限。
pub(crate) fn seed_shared_container_places(
    session: &ProjectSession,
    members: &[String],
    nested: bool,
) {
    write_tx(session, |tx| {
        let outer = "doc_fffffffffffffffffffffffffffffff0";
        let client = tx.client_id().to_owned();
        let clock = tx.hlc_packed();
        seed_document(tx, outer)?;
        let copies = if nested { 10_001i64 } else { 250_001i64 };
        tx.execute(
            "WITH RECURSIVE numbers(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM numbers WHERE n<?1)
             INSERT INTO ing_provenance (provenance_id,batch_id,document_id,method,ordinal,abs_path,file_name,created_hlc,created_by)
             SELECT printf('root-%d',n),'batch',?2,'file',n,printf('/root-%d.zip',n),'outer.zip',?3,?4 FROM numbers",
            &[copies.into(), outer.into(), clock.into(), client.as_str().into()],
        )?;
        let mut parent = outer.to_owned();
        let mut add_member = |doc: &str, container: &str, copies: i64| {
            seed_document(tx, doc)?;
            tx.execute(
                "WITH RECURSIVE numbers(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM numbers WHERE n<?1)
                 INSERT INTO ing_provenance (provenance_id,batch_id,document_id,method,ordinal,rel_path,file_name,created_hlc,created_by,parent_document_id,relation)
                 SELECT printf('%s-%d',?2,n),'batch',?2,'member',n,'member','member',?3,?4,?5,'archive_member' FROM numbers",
                &[copies.into(), doc.into(), clock.into(), client.as_str().into(), container.into()],
            )?;
            Ok::<_, SqlError>(())
        };
        if nested {
            for level in 1..=3 {
                let doc = format!("doc_{:032x}", 10_000 + level);
                add_member(&doc, &parent, 3)?;
                parent = doc;
            }
        }
        for member in members {
            add_member(member, &parent, 1)?;
        }
        Ok::<_, SqlError>(())
    });
}

/// 让 `parent` 展开出一个压缩包成员，走正式的登记入口；返回成员的资料编号。
pub(crate) fn expand_member(
    session: &ProjectSession,
    parent: &str,
    name: &str,
    content: &[u8],
) -> String {
    use super::super::children::{ChildInput, ChildSpec, ExpandBatch, record_children};
    use crate::infra::{
        jobs::{self, JobKind},
        vault::Expect,
    };
    use sha2::{Digest, Sha256};
    let sha256: [u8; 32] = Sha256::digest(content).into();
    let size = content.len() as u64;
    let (vault, ids) = (vault_of(session), ids_of(session));
    let staged = vault
        .stage_stream(
            &ids.object_id(&sha256),
            content,
            Expect { sha256, len: size },
        )
        .expect("暂存");
    let input = ChildInput {
        staged,
        sha256,
        size,
        spec: ChildSpec {
            name,
            name_raw: None,
            relation: clairmap_contracts::ir::ChildRelation::ArchiveMember,
            modified: None,
        },
    };
    let recorded = write_tx(session, |tx| {
        jobs::enqueue_next(tx, JobKind::Parse, parent)?;
        let claimed = loop {
            let next = jobs::claim_next(tx, "op_expand", &std::collections::BTreeSet::new())?;
            let next = next.expect("刚入队的任务");
            if next.subject_id == parent {
                break next;
            }
        };
        record_children(tx, &ids, &claimed, &mut ExpandBatch::new(), vec![input])
    });
    recorded[0].document_id.clone()
}
