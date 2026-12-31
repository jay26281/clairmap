//! 打开加密库：打开参数与固定的打开序列（ADR-0029 第 3 条、crypto.md 第 7 节）。
//!
//! 进程首次打开文件库之前，先用一个内存连接等 SQLCipher 的进程级初始化返回，不占用任何库文件的锁。
//!
//! 写连接的序列（在首次触页前设置密钥）：
//!
//! 1. 读回 `cipher_memory_security`。缺省跳过 `ON`，接受 0 或 1；明确开启或配置读不出时执行 `ON`，要求读回 1（D202）；
//! 2. `PRAGMA key = "x'<64 位十六进制>'"`（raw key，不经过口令派生）。十六进制文本与拼好的 SQL 放在 `Zeroizing`
//!    里，用后清零；不进日志与错误信息；不用 `prepare_cached`，不进语句缓存；
//! 3. `PRAGMA temp_store = MEMORY`，读回必须为 2（临时表与排序不落盘）；
//! 4. `PRAGMA recursive_triggers = ON`，读回必须为 1：`REPLACE` 冲突删除旧行时也要触发 `DELETE` 触发器，
//!    审计表的“禁止删除”才挡得住 `INSERT OR REPLACE`（log-events.md 第 4.4 节）；
//! 5. 读 `sqlite_master` 验证密钥；
//! 6. 引擎检查：SQLite 版本不低于 3.37（STRICT 表）；连接开启 `DEFENSIVE`
//!    （`writable_schema` 与影子表写入失效，授权回调之外的又一层）；
//! 7. `PRAGMA journal_mode = WAL`，读回必须为 `wal`；设 `journal_size_limit`，使 WAL 在检查点之后能缩回；
//!    global.db 再开 `secure_delete`（ADR-0027 第 10 条）；
//! 8. 装上授权回调（`authorizer.rs`）：此后连接上的每条语句都在编译时按角色授权，打开序列自己的语句不受影响。
//!
//! 读连接用同样的 1–6 步，以只读方式打开，确认已是 WAL，再设 `query_only = ON`。
//!
//! 失败的归类：密钥错与文件坏（SQLCipher 对两者都返回 `NOTADB`）、以及安全设置读回不符，统一归为
//! [`DbError::Integrity`]，不说明是哪一种；数据库被占用是 [`DbError::Busy`]，磁盘与权限问题是
//! [`DbError::Storage`] / [`DbError::CannotOpen`]（见 [`DbError::from_open_failure`]）。
//! 错误里只有路径与写死的文字，没有密钥。
//! 不启用 rusqlite 的 `trace`、`log` 特性；授权回调只看动作与对象名，看不到数据，也不记录；
//! SQLCipher 自己打到 stderr 的日志在最开始关掉。

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant};

use clairmap_contracts::audit::Via;
use rusqlite::config::DbConfig;
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags};
use zeroize::Zeroizing;

use super::authorizer::{self, Policy};
use super::error::DbError;
#[cfg(test)]
use crate::infra::hlc::WallClock;

/// 要求的最低 SQLite 版本（STRICT 表，ADR-0027 第 9 条）。
const MIN_SQLITE: (u32, u32) = (3, 37);

/// 库文件的类别：每个类别、每个库文件各有自己的迁移版本线与审计链（ADR-0028 第 5 条）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DbKind {
    /// 全局库 `global.db`：项目注册表、全局审计链。
    Global,
    /// 项目库 `project.db`。
    Project { project_id: String },
}

impl DbKind {
    /// `global` 或 `project`，写入 `sys_meta`。
    pub(crate) fn name(&self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::Project { .. } => "project",
        }
    }

    /// 项目库的项目 ID。
    pub(crate) fn project_id(&self) -> Option<&str> {
        match self {
            Self::Global => None,
            Self::Project { project_id } => Some(project_id),
        }
    }

    /// 审计链的作用域文本：`global` 或 `project:<项目 ID>`（检查点签名消息用，见 log-events.md）。
    pub(crate) fn scope(&self) -> String {
        match self {
            Self::Global => "global".to_string(),
            Self::Project { project_id } => format!("project:{project_id}"),
        }
    }
}

/// 打开参数。
pub(crate) struct OpenOptions {
    /// 库的类别。
    pub(crate) kind: DbKind,
    /// 当前客户端 ID（client.json，ADR-0010），写入事件与记录的 `created_by`。
    pub(crate) client_id: String,
    /// 系统事件（迁移、启动恢复）的入口；业务操作的入口由各自的 `OpSpec` 给出。
    pub(crate) via: Via,
    /// 是否开启 `secure_delete`：global.db 必须开启（ADR-0027 第 10 条）。
    pub(crate) secure_delete: bool,
    /// 索引维护只打开已存在的库，只恢复本动作的任务。
    pub(super) search_maintenance: bool,
    /// 这个库早就建好了：文件没了、空了、一张表都没有，是坏了，不能当成新库从头建。
    pub(super) existing: bool,
    /// 等待写锁的最长时间。
    pub(crate) busy_timeout: Duration,
    /// 迁移前备份的目录；`None` 时用库文件所在目录下的 `backups`。
    pub(crate) backup_dir: Option<PathBuf>,
    /// 物理时钟，测试注入以模拟回拨；`None` 为系统时钟。只存在于测试构建：生产代码不能扭曲 HLC 的物理时间。
    #[cfg(test)]
    pub(super) wall_clock: Option<Box<dyn WallClock>>,
}

impl OpenOptions {
    /// 默认参数：入口 `cli`；global.db 开 `secure_delete`；等待写锁 5 秒。
    pub(crate) fn new(kind: DbKind, client_id: impl Into<String>) -> Self {
        let secure_delete = kind == DbKind::Global;
        Self {
            kind,
            client_id: client_id.into(),
            via: Via::Cli,
            secure_delete,
            search_maintenance: false,
            existing: false,
            busy_timeout: Duration::from_secs(5),
            backup_dir: None,
            #[cfg(test)]
            wall_clock: None,
        }
    }

    pub(crate) fn for_search_maintenance(mut self) -> Self {
        self.search_maintenance = true;
        self
    }

    /// 要打开的是已经建好的库，见 [`OpenOptions::existing`]。
    pub(crate) fn existing(mut self, existing: bool) -> Self {
        self.existing = existing;
        self
    }

    /// 设置系统事件的入口。
    pub(crate) fn via(mut self, via: Via) -> Self {
        self.via = via;
        self
    }

    /// 设置等待写锁的最长时间。
    pub(crate) fn busy_timeout(mut self, timeout: Duration) -> Self {
        self.busy_timeout = timeout;
        self
    }

    /// 注入物理时钟（测试用，模拟系统时钟回拨）。
    #[cfg(test)]
    pub(crate) fn wall_clock(mut self, clock: impl WallClock + 'static) -> Self {
        self.wall_clock = Some(Box::new(clock));
        self
    }
}

/// 把 [`WallClock`] 装箱后仍然是 [`WallClock`]。
#[cfg(test)]
pub(super) struct BoxedClock(pub(super) Box<dyn WallClock>);

#[cfg(test)]
impl WallClock for BoxedClock {
    fn now_ms(&self) -> u64 {
        self.0.now_ms()
    }
}

const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";

/// `PRAGMA key = "x'…'"` 的 SQL 文本，含密钥的十六进制。容量一次分配，避免扩容在内存里留下副本；离开作用域时清零。
fn key_pragma(key: &[u8; 32]) -> Zeroizing<String> {
    const PREFIX: &str = "PRAGMA key = \"x'";
    const SUFFIX: &str = "'\"";
    let mut sql = Zeroizing::new(String::with_capacity(PREFIX.len() + 64 + SUFFIX.len()));
    sql.push_str(PREFIX);
    for byte in key {
        sql.push(char::from(HEX_DIGITS[usize::from(byte >> 4)]));
        sql.push(char::from(HEX_DIGITS[usize::from(byte & 0x0f)]));
    }
    sql.push_str(SUFFIX);
    sql
}

/// 执行一条 PRAGMA 或查询，返回每行第一列的文本。不使用语句缓存。
///
/// 只用于数据库层自己写死的语句，所以在特权范围里编译（见 `authorizer.rs`）；业务 SQL 不经过这里。
pub(super) fn pragma_rows(conn: &Connection, sql: &str) -> rusqlite::Result<Vec<String>> {
    authorizer::internal(|| {
        let mut statement = conn.prepare(sql)?;
        let mut rows = statement.query([])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(match row.get_ref(0)? {
                ValueRef::Null => String::new(),
                ValueRef::Integer(value) => value.to_string(),
                ValueRef::Real(value) => value.to_string(),
                ValueRef::Text(text) => String::from_utf8_lossy(text).into_owned(),
                ValueRef::Blob(_) => String::new(),
            });
        }
        Ok(out)
    })
}

/// 第一行第一列；没有行时为空串。
fn pragma_first(conn: &Connection, sql: &str) -> rusqlite::Result<String> {
    Ok(pragma_rows(conn, sql)?
        .into_iter()
        .next()
        .unwrap_or_default())
}

/// 这个连接读到过解不开的页，见 [`SqlError::on`](super::error::SqlError::on)。
pub(super) fn met_damaged_page(conn: &Connection) -> bool {
    pragma_first(conn, "PRAGMA cipher_status").is_ok_and(|status| status == "0")
}

/// `PRAGMA wal_checkpoint(TRUNCATE)` 的结果：三列分别是 `busy`、WAL 里的帧数、已检查点的帧数。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Checkpoint {
    /// 有其他连接占着读快照或写锁，没能做完。
    pub(super) busy: bool,
    /// WAL 里的帧数；检查点并截断成功后为 0。
    pub(super) log: i64,
    /// 已并入主库文件的帧数。
    pub(super) checkpointed: i64,
}

impl Checkpoint {
    /// 全部帧都已并入主库文件、WAL 已截断。
    pub(super) fn is_complete(&self) -> bool {
        !self.busy && self.log == self.checkpointed
    }
}

/// 把 WAL 并入主库文件并截断 WAL 文件。返回的结果必须检查：`busy` 表示没有做完。
pub(super) fn checkpoint_truncate(conn: &Connection) -> rusqlite::Result<Checkpoint> {
    authorizer::internal(|| {
        conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
            Ok(Checkpoint {
                busy: row.get::<_, i64>(0)? != 0,
                log: row.get(1)?,
                checkpointed: row.get(2)?,
            })
        })
    })
}

/// 重试检查点的间隔。
const CHECKPOINT_RETRY_INTERVAL: Duration = Duration::from_millis(10);

/// [`checkpoint_truncate`]，在 `deadline` 之前遇到“别的连接占着”时反复重试；返回最后一次的结果。
///
/// 不能指望 `busy_timeout`：`wal_checkpoint(TRUNCATE)` 一旦碰到停在旧快照上的读者或正在提交的写者，
/// SQLite 就不再调用忙处理器，立即以 `busy = 1` 返回（等也等不到更新的快照）。多个进程同时启动、彼此都在
/// 读写同一个库时，这是常态而不是故障：每个进程的读事务与提交都很短，隔几毫秒再试就能做完。
/// 所以由这里按期限自己重试；期限到了仍没做完，才把“没做完”（`!is_complete()`）或 `Busy` 错误交给调用方。
/// 其他错误不重试。
pub(super) fn checkpoint_truncate_until(
    conn: &Connection,
    deadline: Instant,
) -> rusqlite::Result<Checkpoint> {
    loop {
        let result = checkpoint_truncate(conn);
        let finished = match &result {
            Ok(done) => done.is_complete(),
            Err(err) => !is_busy(err),
        };
        if finished || Instant::now() >= deadline {
            return result;
        }
        std::thread::sleep(CHECKPOINT_RETRY_INTERVAL);
    }
}

/// 解析 `3.54.1` 形式的版本号的前两段。
fn parse_version(text: &str) -> Option<(u32, u32)> {
    let mut parts = text.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    Some((major, minor))
}

fn is_busy(err: &rusqlite::Error) -> bool {
    matches!(
        err.sqlite_error_code(),
        Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
    )
}

/// 连接的角色。
#[derive(Clone, Copy)]
enum Role {
    /// 写连接：建库、切到 WAL。
    Writer {
        secure_delete: bool,
        exclusive: bool,
    },
    /// 读连接：只读打开，`query_only = ON`。
    Reader,
}

impl Role {
    /// 打开序列走完后装上的授权规则。
    fn policy(self) -> Policy {
        match self {
            Self::Writer { .. } => Policy::Write,
            Self::Reader => Policy::Read,
        }
    }

    /// 测试诊断用的名字。
    #[cfg(test)]
    fn label(self) -> &'static str {
        match self {
            Self::Writer { .. } => "writer",
            Self::Reader => "reader",
        }
    }
}

/// 打开序列里一步失败的原因，由 [`Failure::into_db_error`] 映射成对用户有意义的错误。
#[derive(Debug)]
enum Failure {
    /// SQLite 返回了错误。
    Sqlite(rusqlite::Error),
    /// SQLCipher 设置 raw key 时返回了错误。
    Key(rusqlite::Error),
    /// SQLite 没有报错，但读回的设置不是要求的值（安全设置没有生效）；文字是哪一项设置（只有测试诊断读它）。
    Mismatch(#[cfg_attr(not(test), allow(dead_code))] &'static str),
    /// 这个文件系统上无法切到 WAL。
    WalUnavailable,
}

impl Failure {
    /// 测试诊断：失败在哪一步、SQLite 的结果码（主码与扩展码的数值）。只有固定文字、路径与数字，没有 SQL、密钥与
    /// SQLite 的错误消息（消息里可能带 SQL 文本）。只在测试构建里打印；libtest 收集每个测试的输出，失败时才显示，
    /// 所以偶发的“完整性检查失败”能看出是哪一步、什么码。
    #[cfg(test)]
    fn diagnose(&self, role: Role, path: &Path) {
        let label = role.label();
        match self {
            Failure::Mismatch(setting) => eprintln!(
                "db open（{label}，{}）失败：设置 {setting} 的读回不是要求的值",
                path.display()
            ),
            Failure::WalUnavailable => {
                eprintln!("db open（{label}，{}）失败：切不到 WAL", path.display())
            }
            Failure::Sqlite(err) | Failure::Key(err) => {
                let stage = if matches!(self, Failure::Key(_)) {
                    "设置数据库密钥"
                } else {
                    "配置连接"
                };
                note_open_failure(role, path, stage, err);
            }
        }
    }
}

impl From<rusqlite::Error> for Failure {
    fn from(err: rusqlite::Error) -> Self {
        Self::Sqlite(err)
    }
}

impl Failure {
    // `role` 只有测试诊断用。
    #[cfg_attr(not(test), allow(unused_variables))]
    fn into_db_error(self, path: &Path, role: Role) -> DbError {
        #[cfg(test)]
        self.diagnose(role, path);
        match self {
            Self::Key(err)
                if DbError::sqlite_failure(&err).is_some_and(|failure| {
                    failure.extended_code == rusqlite::ffi::SQLITE_ERROR
                }) =>
            {
                // 设置 key 只安装 codec；密钥与文件是否匹配要等下一步实际读页才能知道。
                DbError::OpenEngine {
                    path: path.to_path_buf(),
                    stage: "SQLCipher 无法设置数据库密钥",
                    code: Some(rusqlite::ffi::SQLITE_ERROR),
                }
            }
            Self::Sqlite(err) | Self::Key(err) => DbError::from_open_failure(&err, path),
            Self::Mismatch(_) => integrity_error(path),
            Self::WalUnavailable => DbError::Storage {
                path: path.to_path_buf(),
                reason: "无法启用 WAL 日志模式（文件系统可能不支持共享内存文件）",
            },
        }
    }
}

/// 打开写连接并完成固定序列。库文件不存在时按同一序列新建。
pub(super) fn open_writer(
    path: &Path,
    key: &[u8; 32],
    secure_delete: bool,
    busy_timeout: Duration,
    existing: bool,
    exclusive: bool,
) -> Result<Connection, DbError> {
    let mut flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    if !existing && !exclusive {
        flags |= OpenFlags::SQLITE_OPEN_CREATE;
    }
    open_with(
        path,
        key,
        flags,
        Role::Writer {
            secure_delete,
            exclusive,
        },
        busy_timeout,
    )
}

/// 打开读连接：以只读方式打开同一个库，再设 `query_only = ON`（两道保险）。
pub(super) fn open_reader(
    path: &Path,
    key: &[u8; 32],
    busy_timeout: Duration,
) -> Result<Connection, DbError> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    open_with(path, key, flags, Role::Reader, busy_timeout)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MemoryProtection {
    Off,
    On,
    UnreadableConfig,
}

static MEMORY_PROTECTION: OnceLock<MemoryProtection> = OnceLock::new();
// 0 未读回，1 关闭，2 开启。SQLCipher 的开关一旦打开，就不能在本进程撤掉。
static PROTECTION_ACTIVE: AtomicU8 = AtomicU8::new(0);

pub(super) fn choose_memory_protection(path: &Path, kind: &DbKind) {
    select_memory_protection(if *kind == DbKind::Global {
        path.parent()
    } else {
        None
    });
}

/// 首次可能绕过全局库的入口（自检）用已知的数据目录提前定值。
pub(crate) fn prepare_memory_protection(data_dir: &Path) {
    select_memory_protection(Some(data_dir));
}

/// 测试进程里几千条用例共用一个进程，谁先开库说不准：某条用例写的坏配置要是定了值，别的用例就都带上“配置读不出来”的
/// 提示。所以同一进程里的用例一律按默认（关）跑，要按配置定值的另起进程，并设这个变量。
#[cfg(test)]
pub(crate) const REAL_CHOICE_VAR: &str = "CLAIRMAP_TEST_MEMORY_PROTECTION_FROM_CONFIG";

fn select_memory_protection(data_dir: Option<&Path>) -> MemoryProtection {
    #[cfg(test)]
    if std::env::var_os(REAL_CHOICE_VAR).is_none() {
        return *MEMORY_PROTECTION.get_or_init(|| MemoryProtection::Off);
    }
    *MEMORY_PROTECTION.get_or_init(|| match data_dir.map(crate::config::load) {
        Some(Ok(file)) => {
            if file.config.performance.database_memory_protection() == Some(true) {
                MemoryProtection::On
            } else {
                MemoryProtection::Off
            }
        }
        Some(Err(_)) => MemoryProtection::UnreadableConfig,
        None => MemoryProtection::On,
    })
}

pub(crate) fn memory_protection_requested() -> Option<bool> {
    MEMORY_PROTECTION
        .get()
        .map(|choice| *choice != MemoryProtection::Off)
}

pub(crate) fn memory_protection_fell_back() -> bool {
    MEMORY_PROTECTION.get() == Some(&MemoryProtection::UnreadableConfig)
}

pub(crate) fn memory_protection_active() -> Option<bool> {
    match PROTECTION_ACTIVE.load(Ordering::Relaxed) {
        1 => Some(false),
        2 => Some(true),
        _ => None,
    }
}

fn read_memory_protection(conn: &Connection) -> rusqlite::Result<Option<bool>> {
    let active = match pragma_first(conn, "PRAGMA cipher_memory_security")?.as_str() {
        "0" => false,
        "1" => true,
        _ => return Ok(None),
    };
    PROTECTION_ACTIVE.fetch_max(if active { 2 } else { 1 }, Ordering::Relaxed);
    Ok(Some(active))
}

pub(crate) fn probe_memory_protection(data_dir: &Path) {
    prepare_memory_protection(data_dir);
    let _ = ensure_engine_initialized(data_dir, Role::Reader);
}

fn probe_engine() -> rusqlite::Result<bool> {
    let conn = Connection::open_in_memory()?;
    // 保持库引擎的日志静默；探针不需要真实密钥，也不执行查询中的导出函数。
    let _ = pragma_rows(&conn, "PRAGMA cipher_log_level = NONE");
    if pragma_first(&conn, "PRAGMA cipher_version")?.is_empty() {
        return Ok(false);
    }
    conn.prepare("SELECT sqlcipher_export('main')")?;
    if select_memory_protection(None) != MemoryProtection::Off {
        pragma_rows(&conn, "PRAGMA cipher_memory_security = ON")?;
    }
    // 自检没有文件库可开时，也要在分配器工作后实际读回。
    conn.execute_batch("SELECT 1")?;
    read_memory_protection(&conn)?;
    Ok(true)
}

/// 让进程中的首批打开者等 SQLCipher 初始化完成，再各自去打开文件。
/// SQLite 先公布 `isInit`，才在初始化锁外调用 `SQLITE_EXTRA_INIT`；后到的线程可能在
/// `sqlcipher_extra_init` 完成之前就执行 `PRAGMA key`，得到 `SQLITE_ERROR`（不是 `SQLITE_AUTH`）。
/// 内存连接触发初始化，不需要密钥、不会创建文件；不把 WAL 等文件操作放在这个等待点内。
fn ensure_engine_initialized(path: &Path, role: Role) -> Result<(), DbError> {
    static INITIALIZED: OnceLock<Result<bool, Option<i32>>> = OnceLock::new();
    // rusqlite 的线程模式检查可能先经 sqlite3_mutex_alloc 触发初始化，并吞掉那次初始化的错误；
    // 探测 SQLCipher 在 extra init 最后注册的函数，只编译，不执行，不接触数据库文件。
    let result = INITIALIZED.get_or_init(|| {
        probe_engine().map_err(|err| {
            note_open_failure(role, path, "初始化引擎", &err);
            DbError::sqlite_failure(&err).map(|failure| failure.extended_code)
        })
    });
    match *result {
        Ok(true) => Ok(()),
        Ok(false) => Err(DbError::CipherUnavailable),
        Err(code) => Err(DbError::OpenEngine {
            path: path.to_path_buf(),
            stage: "SQLCipher 初始化失败",
            code,
        }),
    }
}

fn open_with(
    path: &Path,
    key: &[u8; 32],
    flags: OpenFlags,
    role: Role,
    busy_timeout: Duration,
) -> Result<Connection, DbError> {
    ensure_engine_initialized(path, role)?;
    let mut conn = Connection::open_with_flags(path, flags)
        .inspect_err(|err| note_open_failure(role, path, "打开文件", err))
        .map_err(|err| match DbError::from_open_failure(&err, path) {
            // 打开文件本身的失败与密钥无关，没见过的失败按“打不开”报告。
            DbError::Integrity { .. } => DbError::CannotOpen {
                path: path.to_path_buf(),
            },
            other => other,
        })?;
    let failed = |failure: Failure| failure.into_db_error(path, role);
    conn.busy_timeout(busy_timeout)
        .map_err(|err| failed(err.into()))?;
    configure(&conn, path, key, role, busy_timeout)?;
    // 序列走完之后才装授权回调：打开序列自己的 PRAGMA 不需要特权范围，装上后连接上的每条语句都要授权。
    authorizer::install(&mut conn, role.policy()).map_err(|err| failed(err.into()))?;
    super::note_database_access();
    Ok(conn)
}

fn configure(
    conn: &Connection,
    path: &Path,
    key: &[u8; 32],
    role: Role,
    busy_timeout: Duration,
) -> Result<(), DbError> {
    let failed = |failure: Failure| failure.into_db_error(path, role);
    // 1–5. 内存安全、密钥、temp_store、递归触发器、验证密钥。文件连接必须在首次触页前完成设密钥。
    open_keyed(
        conn,
        key,
        matches!(
            role,
            Role::Writer {
                exclusive: true,
                ..
            }
        ),
    )
    .map_err(failed)?;

    // 6. SQLite 版本与 DEFENSIVE；SQLCipher 已在打开文件前确认。
    let version =
        pragma_first(conn, "SELECT sqlite_version()").map_err(|err| failed(err.into()))?;
    match parse_version(&version) {
        Some(found) if found >= MIN_SQLITE => {}
        _ => return Err(DbError::SqliteTooOld { found: version }),
    }
    // DEFENSIVE：writable_schema 与影子表写入失效。授权回调装上后也拒绝业务 PRAGMA。
    let defensive = conn
        .set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)
        .map_err(|err| failed(err.into()))?;
    if !defensive {
        return Err(failed(Failure::Mismatch("SQLITE_DBCONFIG_DEFENSIVE")));
    }

    // 7. 日志模式与连接角色相关的设置。
    configure_role(conn, role, busy_timeout).map_err(failed)
}

/// 步骤 1–5；失败原因由调用方映射。
fn open_keyed(conn: &Connection, key: &[u8; 32], exclusive: bool) -> Result<(), Failure> {
    // SQLCipher 默认把页解密失败等内部错误打到 stderr；错误已经经 `DbError` 返回，命令行输出面向脚本与 agent，不要这些杂音。
    // 这条 PRAGMA 与密钥、数据都无关，设置失败也不影响安全，所以忽略结果。
    let _ = pragma_rows(conn, "PRAGMA cipher_log_level = NONE");

    // 在设置密钥前读回。期望关闭时也接受更安全的结果。
    match read_memory_protection(conn)? {
        Some(true) => (),
        Some(false) if memory_protection_requested() == Some(false) => (),
        _ => return Err(Failure::Mismatch("cipher_memory_security")),
    }

    {
        let sql = key_pragma(key);
        pragma_rows(conn, &sql).map_err(Failure::Key)?;
    }

    // 临时表与排序不落盘。
    pragma_rows(conn, "PRAGMA temp_store = MEMORY")?;
    expect(conn, "PRAGMA temp_store", "2")?;

    // REPLACE 冲突删除旧行时也触发 DELETE 触发器（审计表的只追加保护依赖它）。
    pragma_rows(conn, "PRAGMA recursive_triggers = ON")?;
    expect(conn, "PRAGMA recursive_triggers", "1")?;

    // 第一次触页之前设置 EXCLUSIVE，使 WAL pager 真正取得主文件独占锁，而不是只取得 WAL 的写锁。
    if exclusive {
        expect(conn, "PRAGMA locking_mode = EXCLUSIVE", "exclusive")?;
    }
    // 验证密钥并触页：库被旧连接占用时不能取得主文件独占锁。
    pragma_first(conn, "SELECT count(*) FROM sqlite_master")?;
    Ok(())
}

/// 读回设置，不是要求的值就算失败。
fn expect(conn: &Connection, pragma: &'static str, wanted: &str) -> Result<(), Failure> {
    if pragma_first(conn, pragma)? == wanted {
        Ok(())
    } else {
        Err(Failure::Mismatch(
            pragma.strip_prefix("PRAGMA ").unwrap_or(pragma),
        ))
    }
}

/// WAL 的体积上限：检查点把 WAL 清空之后，文件缩回不超过这个大小，批量写入不会让它一直占着磁盘。
const JOURNAL_SIZE_LIMIT: &str = "67108864";

/// 步骤 7：写连接切到 WAL（global.db 再开 secure_delete）；读连接确认 WAL 并设 `query_only`。
fn configure_role(conn: &Connection, role: Role, busy_timeout: Duration) -> Result<(), Failure> {
    match role {
        Role::Writer { secure_delete, .. } => {
            enable_wal(conn, busy_timeout)?;
            pragma_rows(
                conn,
                &format!("PRAGMA journal_size_limit = {JOURNAL_SIZE_LIMIT}"),
            )?;
            expect(conn, "PRAGMA journal_size_limit", JOURNAL_SIZE_LIMIT)?;
            pragma_rows(conn, "PRAGMA synchronous = FULL")?;
            pragma_rows(conn, "PRAGMA foreign_keys = ON")?;
            if secure_delete {
                pragma_rows(conn, "PRAGMA secure_delete = ON")?;
                expect(conn, "PRAGMA secure_delete", "1")?;
            }
        }
        Role::Reader => {
            expect(conn, "PRAGMA journal_mode", "wal")?;
            pragma_rows(conn, "PRAGMA query_only = ON")?;
            expect(conn, "PRAGMA query_only", "1")?;
        }
    }
    Ok(())
}

/// 切到 WAL 并读回。新库首次切换需要独占锁，并发首启时 `busy_timeout` 不覆盖这条语句，所以显式重试。
fn enable_wal(conn: &Connection, busy_timeout: Duration) -> Result<(), Failure> {
    let deadline = Instant::now() + busy_timeout;
    loop {
        match pragma_rows(conn, "PRAGMA journal_mode = WAL") {
            Ok(rows) => {
                return if rows.first().map(String::as_str) == Some("wal") {
                    Ok(())
                } else {
                    Err(Failure::WalUnavailable)
                };
            }
            Err(err) if is_busy(&err) && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(err) => return Err(err.into()),
        }
    }
}

fn integrity_error(path: &Path) -> DbError {
    DbError::Integrity {
        path: path.to_path_buf(),
    }
}

/// 测试诊断：只记录打开阶段与 SQLite 结果码，不记录 SQL、密钥或 SQLite 的错误消息。
#[cfg(test)]
fn note_open_failure(role: Role, path: &Path, stage: &str, err: &rusqlite::Error) {
    let (primary, extended) = DbError::sqlite_failure(err)
        .map(|failure| (failure.extended_code & 0xff, failure.extended_code))
        .unwrap_or((-1, -1));
    eprintln!(
        "db open（{}，{}）{stage}失败：SQLite 结果码 {primary}（扩展码 {extended}）",
        role.label(),
        path.display()
    );
}

#[cfg(not(test))]
fn note_open_failure(_role: Role, _path: &Path, _stage: &str, _err: &rusqlite::Error) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sec_005_key_pragma_is_raw_hex_form() {
        let key: [u8; 32] = std::array::from_fn(|i| u8::try_from(i).unwrap());
        let sql = key_pragma(&key);
        assert_eq!(
            &**sql,
            "PRAGMA key = \"x'000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f'\""
        );
        assert_eq!(sql.capacity(), sql.len(), "一次分配，没有扩容留下的副本");
    }

    #[test]
    fn sec_005_key_setup_failure_is_distinct_from_key_validation_failure() {
        let path = Path::new("global.db");
        let role = Role::Writer {
            secure_delete: true,
            exclusive: false,
        };
        let err = Failure::Key(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_ERROR),
            Some("synthetic sensitive diagnostic".to_string()),
        ))
        .into_db_error(path, role);
        assert!(matches!(
            err,
            DbError::OpenEngine {
                code: Some(rusqlite::ffi::SQLITE_ERROR),
                ..
            }
        ));
        assert!(!format!("{err} {err:?}").contains("synthetic sensitive diagnostic"));
        let err = Failure::Sqlite(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_NOTADB),
            None,
        ))
        .into_db_error(path, role);
        assert!(matches!(err, DbError::Integrity { .. }));
    }

    #[test]
    fn sec_005_version_parsing() {
        assert_eq!(parse_version("3.54.1"), Some((3, 54)));
        assert_eq!(parse_version("3.37.0"), Some((3, 37)));
        assert_eq!(
            parse_version("3.36.0").map(|v| v >= MIN_SQLITE),
            Some(false)
        );
        assert_eq!(parse_version("4.0.0").map(|v| v >= MIN_SQLITE), Some(true));
        assert_eq!(parse_version("garbage"), None);
        assert_eq!(parse_version(""), None);
    }

    #[test]
    fn arc_009_db_kind_scope_text() {
        assert_eq!(DbKind::Global.scope(), "global");
        assert_eq!(DbKind::Global.name(), "global");
        let project = DbKind::Project {
            project_id: "p1".to_string(),
        };
        assert_eq!(project.scope(), "project:p1");
        assert_eq!(project.project_id(), Some("p1"));
        assert_eq!(DbKind::Global.project_id(), None);
    }

    #[test]
    fn arc_009_open_options_defaults() {
        let global = OpenOptions::new(DbKind::Global, "c");
        assert!(global.secure_delete, "global.db 默认开启 secure_delete");
        let project = OpenOptions::new(
            DbKind::Project {
                project_id: "p".to_string(),
            },
            "c",
        );
        assert!(!project.secure_delete);
        assert_eq!(project.via, Via::Cli);
    }
}

#[cfg(test)]
mod memory_protection_tests {
    use super::*;

    const CHILD: &str = "CLAIRMAP_SQLCIPHER_TEST_CHILD";

    fn run_child(name: &str, value: &str) {
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                &format!("infra::db::open::memory_protection_tests::{name}"),
                "--nocapture",
            ])
            .env(CHILD, value)
            .env(REAL_CHOICE_VAR, "1")
            .output()
            .unwrap();
        assert!(
            result.status.success()
                && String::from_utf8_lossy(&result.stdout).contains("内存保护读回已核对"),
            "独立进程的内存保护断言失败（{name}，{value}）：{}",
            String::from_utf8_lossy(&result.stdout)
        );
    }

    #[test]
    fn sec_007_memory_protection_has_process_scope() {
        for value in ["false", "true"] {
            run_child("sec_007_process_scope_child", value);
        }
    }

    #[test]
    fn sec_007_the_first_choice_wins_and_unknown_means_on() {
        for case in [
            "good-first",
            "bad-first",
            "together",
            "project-first",
            "on-but-reads-off",
        ] {
            run_child("sec_007_first_choice_child", case);
        }
    }

    #[test]
    fn sec_007_first_choice_child() {
        let Ok(case) = std::env::var(CHILD) else {
            return;
        };
        let good = tempfile::tempdir().unwrap();
        let bad = tempfile::tempdir().unwrap();
        std::fs::write(bad.path().join("config.toml"), "[performance").unwrap();
        let readback = |dir: &Path| {
            let path = dir.join("other.db");
            let conn = open_writer(&path, &[0x61; 32], true, Duration::ZERO, false, false).unwrap();
            pragma_first(&conn, "PRAGMA cipher_memory_security").unwrap()
        };
        match case.as_str() {
            // 先定下的算数，后来读成读坏都不改。
            "good-first" => {
                prepare_memory_protection(good.path());
                prepare_memory_protection(bad.path());
                assert!(!memory_protection_fell_back());
                assert_eq!(memory_protection_requested(), Some(false));
                assert_eq!(readback(good.path()), "0");
            }
            "bad-first" => {
                prepare_memory_protection(bad.path());
                prepare_memory_protection(good.path());
                assert!(memory_protection_fell_back());
                assert_eq!(readback(good.path()), "1");
            }
            // 几个线程一起抢：都等到同一个结果才往下走。
            "together" => {
                let start = std::sync::Barrier::new(8);
                let seen: Vec<_> = std::thread::scope(|scope| {
                    let threads: Vec<_> = (0..8)
                        .map(|index| {
                            let dir = if index % 2 == 0 {
                                good.path()
                            } else {
                                bad.path()
                            };
                            let start = &start;
                            scope.spawn(move || {
                                start.wait();
                                prepare_memory_protection(dir);
                                memory_protection_requested()
                            })
                        })
                        .collect();
                    threads.into_iter().map(|one| one.join().unwrap()).collect()
                });
                assert!(seen[0].is_some() && seen.iter().all(|one| *one == seen[0]));
                let expected = if seen[0] == Some(true) { "1" } else { "0" };
                assert_eq!(readback(good.path()), expected);
            }
            // 项目库先开、不知道数据目录在哪：按开着。
            "project-first" => {
                let kind = DbKind::Project {
                    project_id: "01900000-0000-7000-8000-000000000001".to_string(),
                };
                choose_memory_protection(&good.path().join("project.db"), &kind);
                assert_eq!(readback(good.path()), "1");
            }
            // 选了开、实际却读回关：拒绝开库，不能悄悄按关着用。
            "on-but-reads-off" => {
                select_memory_protection(None);
                let conn = Connection::open(good.path().join("off.db")).unwrap();
                assert_eq!(
                    pragma_first(&conn, "PRAGMA cipher_memory_security").unwrap(),
                    "0"
                );
                assert!(matches!(
                    open_keyed(&conn, &[0x61; 32], false),
                    Err(Failure::Mismatch("cipher_memory_security"))
                ));
            }
            other => panic!("未知情形 {other}"),
        }
        println!("内存保护读回已核对");
    }

    #[test]
    fn sec_007_process_scope_child() {
        let Ok(value) = std::env::var(CHILD) else {
            return;
        };
        let env = crate::runtime::test_support::Env::new();
        let dir = env.data_dir();
        std::fs::create_dir_all(&dir).unwrap();
        let config = dir.join("config.toml");
        std::fs::write(
            &config,
            format!("[performance]\nhigh_throughput = {value}\n"),
        )
        .unwrap();
        let runtime = env.init();
        let desired = if value == "true" { "0" } else { "1" };
        assert_eq!(
            runtime
                .global
                .writer_pragma_for_tests("cipher_memory_security"),
            desired
        );
        assert_eq!(
            runtime
                .global
                .reader_pragma_for_tests("cipher_memory_security"),
            desired
        );

        let path = dir.join("protection-test.db");
        let first = open_writer(&path, &[0x61; 32], true, Duration::ZERO, false, false).unwrap();
        let engine = Connection::open_in_memory().unwrap();
        let mode = |conn: &Connection| pragma_first(conn, "PRAGMA cipher_memory_security").unwrap();
        assert_eq!(mode(&first), desired);
        assert_eq!(mode(&engine), desired, "读回跨库一致");
        assert_eq!(memory_protection_active(), Some(value == "false"));
        authorizer::migration(|| first.execute_batch("CREATE TABLE sample (v INTEGER)")).unwrap();
        authorizer::internal(|| first.execute("INSERT INTO sample VALUES (1)", [])).unwrap();

        // 改文件只有下一个进程才生效。
        std::fs::write(
            &config,
            format!("[performance]\nhigh_throughput = {}\n", value != "true"),
        )
        .unwrap();
        let reader = open_reader(&path, &[0x61; 32], Duration::ZERO).unwrap();
        assert_eq!(mode(&reader), desired);
        assert_eq!(pragma_first(&reader, "SELECT v FROM sample").unwrap(), "1");

        // SQLCipher 自己使用的锁页与一般分配器的开关独立。锁页由操作系统尽力执行。
        #[cfg(target_os = "linux")]
        if value == "true" {
            let status = std::fs::read_to_string("/proc/self/status").unwrap();
            let locked: u64 = status
                .lines()
                .find_map(|line| {
                    line.strip_prefix("VmLck:")?
                        .split_whitespace()
                        .next()?
                        .parse()
                        .ok()
                })
                .unwrap();
            let limits = std::fs::read_to_string("/proc/self/limits").unwrap();
            let can_lock = limits
                .lines()
                .find_map(|line| {
                    line.strip_prefix("Max locked memory")?
                        .split_whitespace()
                        .next()
                })
                .is_some_and(|limit| {
                    limit == "unlimited" || limit.parse::<u64>().is_ok_and(|n| n >= 65536)
                });
            if can_lock {
                assert!(locked > 0, "一般内存保护关闭时 SQLCipher 仍尝试锁住私有堆");
            }
        }

        pragma_rows(&engine, "PRAGMA cipher_memory_security = ON").unwrap();
        engine
            .execute_batch("CREATE TABLE probe (v INTEGER)")
            .unwrap();
        assert_eq!(mode(&reader), "1", "先执行过分配器才读回为 1");
        pragma_rows(&engine, "PRAGMA cipher_memory_security = OFF").unwrap();
        assert_eq!(mode(&reader), "1", "OFF 无法撤销同一进程里的 ON");
        let protected = open_reader(&path, &[0x61; 32], Duration::ZERO).unwrap();
        assert_eq!(mode(&protected), "1", "期望关闭时接受实际仍开启保护");
        assert_eq!(memory_protection_active(), Some(true));
        println!("内存保护读回已核对");
    }
}
