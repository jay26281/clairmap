//! 项目的口令本（ADR-0036 D63 第 4 点、D66）：候选口令的加入、列出、删除、取候选与记成功，以及补上口令后 `blocked` 的重排。
//!
//! 约定：
//!
//! - 口令在核心里一律放 [`Zeroizing`]（加入时由命令层从 [`crate::Engine::with_password_input`] 的一次性输入取出）；
//!   不进日志、错误信息、审计细节（只有序号与个数）、尝试记录与临时文件（红线 1、LOG-004）；
//! - 口令本是本机类（`prs_password`，L 类）：不随同步、不随项目导出；至多 32 条（`store::passwords::CAPACITY`）；
//! - 列表按最近一次成功的时间从新到旧，没用过的按加入时间排在后面；序号（从 1 起）是 `password remove <序号>` 的序号，
//!   条目 ID 不变，`password remove` 也可按它删；
//! - 列出时按显示模式（SEC-012）：遮挡模式下核心给出的就是固定的遮挡串，长度不随口令变。

use std::fmt;

use clairmap_contracts::password_cmd::{CAPACITY, MASKED_VALUE, PasswordEntry, PasswordList};
use zeroize::Zeroizing;

use super::store::{CAPACITY as STORE_CAPACITY, SECRET_MAX_BYTES};
use crate::infra::db::{Query, SqlError, Tx};
use crate::infra::ids::uuid_v7;

/// `password add` 的结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PasswordAdded {
    /// 这条口令在口令本里的序号（列表顺序，从 1 起）。
    pub(crate) index: u32,
    /// 是否真的加进去了：口令本里已有同一个口令时为假（不重复存）。
    pub(crate) added: bool,
    /// 加入之后以新代次重新入队的任务数（原先 `blocked` 的）。`added` 为假时为 0。
    pub(crate) requeued: u64,
}

/// `password list` 的输出（契约类型不实现 `Debug`，这里包一层只为模块间转手；命令层直接拿契约类型）。
#[allow(dead_code, reason = "模块间转手用的别名；命令层直接用契约类型")]
pub(crate) type PasswordListOutput = PasswordList;

/// 删除的目标：全部、列表里的序号（从 1 起）或条目 ID（完整 ID 或至少 8 个字符的前缀）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RemoveTarget {
    /// `--all`。
    All,
    /// 序号。
    Ordinal(u32),
    /// 条目 ID 或前缀。
    Id(String),
}

/// 口令本操作的失败。文字写死，不含口令。
#[derive(Debug)]
pub(crate) enum PasswordError {
    /// 用法错误（`remove` 既没给序号或 ID 也没给 `--all`，或同时给了；序号不是正整数）：命令层映射为 `USAGE`。
    Usage { reason: &'static str },
    /// 序号或 ID 没有对应的条目：`NOT_FOUND`。
    NotFound { what: &'static str },
    /// ID 前缀匹配了多条：`CONFLICT`，列出候选。
    Ambiguous { ids: Vec<String> },
    /// 口令本已满（至多 32 条）：`CONFLICT`。
    Full,
    /// 项目库层失败。
    Sql(SqlError),
}

impl fmt::Display for PasswordError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Usage { reason } => write!(f, "参数无效：{reason}"),
            Self::NotFound { what } => write!(f, "找不到{what}"),
            Self::Ambiguous { ids } => write!(
                f,
                "有多个候选匹配，请给出完整的 ID（候选：{}）",
                ids.join("、")
            ),
            Self::Full => f.write_str("口令本已满（至多 32 条）：先删除不用的口令"),
            Self::Sql(error) => write!(f, "项目库操作失败：{error}"),
        }
    }
}

impl std::error::Error for PasswordError {}

impl From<SqlError> for PasswordError {
    fn from(error: SqlError) -> Self {
        Self::Sql(error)
    }
}

impl crate::infra::db::OpError for PasswordError {
    /// 失败事件的 `error_class`（只含字母、数字与下划线；不含口令）。
    fn error_class(&self) -> &'static str {
        match self {
            Self::Usage { .. } => "invalid_input",
            Self::NotFound { .. } => "not_found",
            Self::Ambiguous { .. } => "ambiguous",
            Self::Full => "password_book_full",
            Self::Sql(error) => error.error_class(),
        }
    }
}

/// 条目 ID 在列表顺序里的序号（从 1 起）。
fn position_of(view: &Query<'_>, password_id: &str) -> Result<u32, SqlError> {
    let rows = super::store::list_passwords(view)?;
    let position = rows
        .iter()
        .position(|row| row.id == password_id)
        .ok_or_else(|| SqlError::row_shape(0))?;
    u32::try_from(position.saturating_add(1)).map_err(|_| SqlError::row_shape(0))
}

/// 把一条候选口令加进口令本（`password add`；ADR-0036 D63 第 4 点）。在调用方的写事务里：
///
/// 1. 校验：非空、至多 256 字节的合法 UTF-8（不合是以 [`PasswordError::Usage`] 失败，错误信息不含口令）；已满（32 条）
///    是 [`PasswordError::Full`]；
/// 2. 判重：口令本里已有字节完全相同的一条时不重复存，`added = false`，也不重新入队（那些任务已经拿它试过）；
///    只把它“当作刚用过”（最近一次成功的时间置为现在，不累计成功次数），列表里排到最前；
/// 3. 加入：条目 ID 是 UUIDv7，`secret` 存 UTF-8 字节；序号是它在列表里的位置；
/// 4. 重新入队：`added` 为真时调用 [`super::requeue_blocked`]（本项目全部 `blocked` 的任务以新代次入队），
///    返回重新入队的任务数；命令层随后接着消费（触发方式 `password`），审计记 `password_add`（`detail = {index, added}`）。
///
/// 口令只在本函数与 `store::passwords` 之间以 [`Zeroizing`] 转手；事务失败时随调用方的作用域一起清零。
pub(crate) fn add_password(
    tx: &mut Tx<'_>,
    ids: &crate::infra::ids::HmacIds,
    secret: &Zeroizing<String>,
) -> Result<PasswordAdded, PasswordError> {
    // 条目 ID 是随机生成的 UUIDv7（见 `migrations/0002_password.sql`），不由项目 ID 密钥派生：`ids` 留着是为了签名不变。
    let _ = ids;
    let bytes = secret.as_bytes();
    if bytes.is_empty() {
        return Err(PasswordError::Usage {
            reason: "口令不能为空",
        });
    }
    if bytes.len() > SECRET_MAX_BYTES {
        return Err(PasswordError::Usage {
            reason: "口令超过 256 字节",
        });
    }
    if let Some(existing) = super::store::find_password_by_secret(&tx.query_view(), bytes)? {
        super::store::touch_password(tx, &existing.id)?;
        let index = position_of(&tx.query_view(), &existing.id)?;
        return Ok(PasswordAdded {
            index,
            added: false,
            requeued: 0,
        });
    }
    if super::store::count_passwords(&tx.query_view())? >= STORE_CAPACITY {
        return Err(PasswordError::Full);
    }
    let password_id = uuid_v7().map_err(|_| SqlError::id_unavailable())?;
    super::store::insert_password(tx, &password_id, bytes)?;
    let index = position_of(&tx.query_view(), &password_id)?;
    let requeued = super::requeue_blocked(tx, None, u64::MAX)?;
    Ok(PasswordAdded {
        index,
        added: true,
        requeued,
    })
}

/// 口令本（`password list`，只读）：按列表顺序的条目、遮挡模式是否生效、容量。`masked` 为真（显示模式是遮挡，SEC-012）时
/// 每一项的 `value` 都是固定的遮挡串 [`clairmap_contracts::password_cmd::MASKED_VALUE`]，不是口令；为假时是口令本身。
/// 序号从 1 起；`last_success_at` 由 `last_success_hlc` 转成 RFC 3339。
pub(crate) fn list_passwords(view: &Query<'_>, masked: bool) -> Result<PasswordList, SqlError> {
    let mut rows = super::store::list_passwords(view)?;
    let mut entries = Vec::with_capacity(rows.len());
    for (position, row) in rows.iter_mut().enumerate() {
        let index =
            u32::try_from(position.saturating_add(1)).map_err(|_| SqlError::row_shape(0))?;
        let value = if masked {
            MASKED_VALUE.to_string()
        } else {
            // 口令存的是 UTF-8 字节（加入时校验过）；库里出现非 UTF-8 的值是库损坏。
            String::from_utf8(std::mem::take(&mut *row.secret))
                .map_err(|_| SqlError::row_shape(0))?
        };
        entries.push(PasswordEntry {
            index,
            id: row.id.clone(),
            value,
            added_at: crate::modules::ingest::rfc3339_hlc(row.created_hlc),
            last_success_at: row
                .last_success_hlc
                .map(crate::modules::ingest::rfc3339_hlc),
            success_count: row.success_count,
        });
    }
    Ok(PasswordList {
        entries,
        masked,
        capacity: CAPACITY,
    })
}

/// 删除（`password remove`）：按 [`RemoveTarget`]，在调用方的写事务里。序号或 ID 没有对应条目、前缀含糊是
/// [`PasswordError::NotFound`] / [`PasswordError::Ambiguous`]；返回删掉的条数（`All` 时是全部）。不重新入队任何任务。
/// 审计记 `password_remove`（`detail = {removed}`，按序号删时另有 `index`）。
pub(crate) fn remove_password(tx: &mut Tx<'_>, target: RemoveTarget) -> Result<u64, PasswordError> {
    match target {
        RemoveTarget::All => Ok(super::store::delete_all_passwords(tx)?),
        RemoveTarget::Ordinal(ordinal) => {
            if ordinal == 0 {
                return Err(PasswordError::Usage {
                    reason: "序号从 1 起",
                });
            }
            let rows = super::store::list_passwords(&tx.query_view())?;
            let row = rows
                .get(
                    usize::try_from(ordinal)
                        .unwrap_or(usize::MAX)
                        .saturating_sub(1),
                )
                .ok_or(PasswordError::NotFound {
                    what: "这个序号对应的口令",
                })?;
            let removed = super::store::delete_password(tx, &row.id)?;
            Ok(u64::from(removed))
        }
        RemoveTarget::Id(text) => {
            if text.chars().count() < 8 {
                return Err(PasswordError::Usage {
                    reason: "条目 ID 至少给 8 个字符",
                });
            }
            let matches = super::store::find_passwords_by_prefix(&tx.query_view(), &text)?;
            match matches.as_slice() {
                [] => Err(PasswordError::NotFound {
                    what: "这个 ID 对应的口令",
                }),
                [only] => {
                    let removed = super::store::delete_password(tx, &only.id)?;
                    Ok(u64::from(removed))
                }
                many => Err(PasswordError::Ambiguous {
                    ids: many.iter().map(|row| row.id.clone()).collect(),
                }),
            }
        }
    }
}

/// 候选口令的快照：按列表顺序的（条目 ID，口令）。组装 `task` 时取一次；收到 `done.password_index` 时按下标在这份快照里
/// 找到条目 ID 再记成功——口令本在任务进行中可能被改（`password add` / `remove`），按下标直接查库会对错条目。
pub(crate) fn password_snapshot(
    view: &Query<'_>,
) -> Result<Vec<(String, Zeroizing<String>)>, SqlError> {
    let mut rows = super::store::list_passwords(view)?;
    let mut snapshot = Vec::with_capacity(rows.len());
    for row in rows.iter_mut() {
        let secret = String::from_utf8(std::mem::take(&mut *row.secret))
            .map_err(|_| SqlError::row_shape(0))?;
        snapshot.push((row.id.clone(), Zeroizing::new(secret)));
    }
    Ok(snapshot)
}

/// 组装好的 `task.passwords`（D63 第 1 点）：候选口令与每个候选对应的口令本条目 ID。
#[derive(Default)]
pub(crate) struct TaskCandidates {
    /// 候选口令，按交给 worker 的顺序（下标即 `done.password_index`）。
    pub(crate) passwords: Vec<Zeroizing<String>>,
    /// 与 `passwords` 一一对应：口令本条目 ID；不是口令本里的候选（wxapkg 的 AppID）为 `None`，记成功时跳过。
    pub(crate) entry_ids: Vec<Option<String>>,
}

/// wxapkg 的 AppID 候选（ADR-0036 D70 第 6 点）：出处路径里形如 `wx` 加 16 位十六进制的目录名（微信小程序的 AppID；
/// PC 端缓存的加密包以它为口令）。按出现的先后去重；路径分隔符 `/` 与 `\` 都算。路径是不可信文本，这里只按形状取。
pub(crate) fn wxapkg_appids(paths: &[String]) -> Vec<String> {
    let mut appids = Vec::new();
    for path in paths {
        for segment in path.split(['/', '\\']) {
            let Some(hex) = segment.strip_prefix("wx") else {
                continue;
            };
            if hex.len() == 16
                && hex.bytes().all(|byte| byte.is_ascii_hexdigit())
                && !appids.iter().any(|known| known == segment)
            {
                appids.push(segment.to_string());
            }
        }
    }
    appids
}

/// 组装一个任务的候选：AppID 候选在前、口令本的候选（按列表顺序）在后，总数至多
/// [`PASSWORD_CANDIDATES_MAX`](clairmap_contracts::worker::PASSWORD_CANDIDATES_MAX)。
pub(crate) fn task_candidates(
    appids: Vec<String>,
    snapshot: Vec<(String, Zeroizing<String>)>,
) -> TaskCandidates {
    let max = clairmap_contracts::worker::PASSWORD_CANDIDATES_MAX;
    let mut passwords: Vec<Zeroizing<String>> = Vec::with_capacity(max);
    let mut entry_ids = Vec::with_capacity(max);
    for appid in appids.into_iter().take(max) {
        passwords.push(Zeroizing::new(appid));
        entry_ids.push(None);
    }
    for (id, secret) in snapshot {
        if passwords.len() >= max {
            break;
        }
        passwords.push(secret);
        entry_ids.push(Some(id));
    }
    TaskCandidates {
        passwords,
        entry_ids,
    }
}

/// 记一次成功：`password_id` 是条目 ID（组装 `task` 时的快照里 `done.password_index` 下标对应的那一条），在把任务记
/// `done` / `blocked` 的写事务里调用；条目在这次运行里被删掉时什么也不做。
pub(crate) fn note_password_success(tx: &mut Tx<'_>, password_id: &str) -> Result<(), SqlError> {
    super::store::mark_password_success(tx, password_id).map(|_| ())
}
