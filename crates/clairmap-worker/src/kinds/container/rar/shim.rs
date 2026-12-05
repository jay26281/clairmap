//! UnRAR 薄层的安全包装与解压后端的接口。
//!
//! [`Unrar`] 是真实现：打开着的句柄（同时握着一把进程级的锁——UnRAR 的文件层是全局的，同一时刻只能打开一个压缩包，
//! 测试程序是多线程的，靠这把锁排开）、结果码与标志的 Rust 形态。读回调、写回调与候选口令都以闭包和字节切片的形式
//! 只在一次调用的时长里借给薄层。
//!
//! [`Backend`] 把“打开、数条目、读条目、解出”抽成几个方法，解析逻辑（[`super`]）只认这个接口：单元测试用假的后端
//! 走同一条解析逻辑，炸弹、超限、口令这些分支不必真造 RAR 文件（ADR-0036 D69 第 1 点）。
//!
//! 口令是秘密：这里只以 `&[u8]` 借用，不存副本、不实现 `Debug`、不进任何输出（红线 1、LOG-004）。

use std::io;
use std::sync::{Mutex, MutexGuard};

use super::ffi;

/// 结果码（`enum clairmap_rar_status` 的 Rust 形态）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Status {
    Ok,
    /// 已加密但没有给口令。
    NeedPassword,
    /// 候选口令被压缩包明确拒绝（有口令校验值）。
    WrongPassword,
    /// 数据损坏；没有口令校验值时口令不对也落在这里。
    DataError,
    Unsupported,
    NotArchive,
    /// 读回调失败（取数配额用尽，或会话断了）。
    IoError,
    /// 写回调要求中止。
    WriteError,
    NoMemory,
    Internal,
    Limit,
}

impl Status {
    fn from_code(code: core::ffi::c_int) -> Self {
        match code {
            ffi::OK => Status::Ok,
            ffi::NEED_PASSWORD => Status::NeedPassword,
            ffi::WRONG_PASSWORD => Status::WrongPassword,
            ffi::DATA_ERROR => Status::DataError,
            ffi::UNSUPPORTED => Status::Unsupported,
            ffi::NOT_ARCHIVE => Status::NotArchive,
            ffi::IO_ERROR => Status::IoError,
            ffi::WRITE_ERROR => Status::WriteError,
            ffi::NO_MEMORY => Status::NoMemory,
            ffi::LIMIT => Status::Limit,
            _ => Status::Internal,
        }
    }
}

/// 条目（薄层交出的自有形态）。
pub(super) type Entry = ffi::OwnedEntry;

/// 打开成功后的概况。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Opened {
    /// 解开加密头部所用的候选口令下标；头部不加密时为 `None`。
    pub(super) password_index: Option<u32>,
    pub(super) header_encrypted: bool,
    pub(super) solid: bool,
    pub(super) volume: bool,
    pub(super) format: u8,
}

/// 打开失败。`header_encrypted`：认出了加密的头部（随后以数据损坏失败时多半是口令不对）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct OpenError {
    pub(super) status: Status,
    pub(super) header_encrypted: bool,
}

/// 一次解出的结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Extracted {
    pub(super) status: Status,
    /// 所用的候选口令下标（成功且条目加密时）。
    pub(super) password_index: Option<u32>,
    /// 口令已被校验值确认：随后的数据损坏不再是口令问题（D63 第 2 点的“口令对但数据坏”）。
    pub(super) password_verified: bool,
}

/// 读回调：从输入的偏移处取字节。
pub(super) type Reader<'a> = &'a mut dyn FnMut(u64, &mut [u8]) -> io::Result<usize>;
/// 写回调：收一段解出的字节；返回 `false` 要求中止。
pub(super) type Writer<'a> = &'a mut dyn FnMut(&[u8]) -> bool;

fn password_index_of(code: core::ffi::c_int) -> Option<u32> {
    u32::try_from(code).ok()
}

/// 解压后端：解析逻辑只认这个接口。
pub(super) trait Backend {
    /// 打开并读全部头部。
    fn open(&mut self, read: Reader<'_>, passwords: &[&[u8]]) -> Result<Opened, OpenError>;
    /// 条目数。
    fn count(&self) -> usize;
    /// 第 `index` 个条目。
    fn entry(&self, index: usize) -> Option<Entry>;
    /// 解出第 `index` 个文件条目到 `write`。
    fn extract(
        &mut self,
        read: Reader<'_>,
        passwords: &[&[u8]],
        index: usize,
        write: Writer<'_>,
    ) -> Extracted;
    /// 解出第 `index` 个服务记录的数据到 `write`。
    fn extract_service(
        &mut self,
        read: Reader<'_>,
        passwords: &[&[u8]],
        index: usize,
        write: Writer<'_>,
    ) -> Extracted;
}

static OPEN_LOCK: Mutex<()> = Mutex::new(());

/// 打开着的压缩包：句柄，加上保证“同一时刻只有一个”的锁。字段顺序即析构顺序：先关句柄，后放锁。
struct Archive {
    handle: Option<ffi::Handle>,
    _lock: MutexGuard<'static, ()>,
    count: usize,
}

impl Drop for Archive {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            ffi::close(handle);
        }
    }
}

/// UnRAR 薄层的后端。
pub(super) struct Unrar {
    archive: Option<Archive>,
    size: u64,
    max_scan: u64,
    mem_limit: u64,
}

impl Unrar {
    /// `size` 是输入总长度；`max_scan` 是自解压包里找签名的最长扫描范围；`mem_limit` 是压缩成员字典的内存上限。
    pub(super) fn new(size: u64, max_scan: u64, mem_limit: u64) -> Self {
        Self {
            archive: None,
            size,
            max_scan,
            mem_limit,
        }
    }
}

impl Backend for Unrar {
    fn open(&mut self, read: Reader<'_>, passwords: &[&[u8]]) -> Result<Opened, OpenError> {
        self.archive = None; // 再打开之前先关掉上一个（放锁）
        let lock = OPEN_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut read = read;
        let opened = ffi::open(
            &mut read,
            passwords,
            self.size,
            self.max_scan,
            self.mem_limit,
        );
        let header_encrypted = opened.flags & ffi::FLAG_HEADER_ENCRYPTED != 0;
        let Some(handle) = opened.handle else {
            return Err(OpenError {
                status: Status::from_code(opened.status),
                header_encrypted,
            });
        };
        let info = ffi::archive_info(&handle).map_err(|code| OpenError {
            status: Status::from_code(code),
            header_encrypted,
        })?;
        let count = usize::try_from(ffi::count(&handle)).unwrap_or(0);
        self.archive = Some(Archive {
            handle: Some(handle),
            _lock: lock,
            count,
        });
        Ok(Opened {
            password_index: password_index_of(opened.password_index),
            header_encrypted: info.header_encrypted,
            solid: info.solid,
            volume: info.volume,
            format: info.format,
        })
    }

    fn count(&self) -> usize {
        self.archive.as_ref().map_or(0, |archive| archive.count)
    }

    fn entry(&self, index: usize) -> Option<Entry> {
        let archive = self.archive.as_ref()?;
        let handle = archive.handle.as_ref()?;
        ffi::entry(handle, index).ok()
    }

    fn extract(
        &mut self,
        read: Reader<'_>,
        passwords: &[&[u8]],
        index: usize,
        write: Writer<'_>,
    ) -> Extracted {
        let mut read = read;
        let mut write = write;
        let Some(archive) = self.archive.as_mut() else {
            return Extracted {
                status: Status::Internal,
                password_index: None,
                password_verified: false,
            };
        };
        let Some(handle) = archive.handle.as_ref() else {
            return Extracted {
                status: Status::Internal,
                password_index: None,
                password_verified: false,
            };
        };
        let extracted = ffi::extract(handle, &mut read, passwords, index, &mut write);
        Extracted {
            status: Status::from_code(extracted.status),
            password_index: password_index_of(extracted.password_index),
            password_verified: extracted.flags & ffi::FLAG_PASSWORD_VERIFIED != 0,
        }
    }

    fn extract_service(
        &mut self,
        read: Reader<'_>,
        passwords: &[&[u8]],
        index: usize,
        write: Writer<'_>,
    ) -> Extracted {
        let mut read = read;
        let mut write = write;
        let Some(archive) = self.archive.as_mut() else {
            return Extracted {
                status: Status::Internal,
                password_index: None,
                password_verified: false,
            };
        };
        let Some(handle) = archive.handle.as_ref() else {
            return Extracted {
                status: Status::Internal,
                password_index: None,
                password_verified: false,
            };
        };
        let extracted = ffi::extract_service(handle, &mut read, passwords, index, &mut write);
        Extracted {
            status: Status::from_code(extracted.status),
            password_index: password_index_of(extracted.password_index),
            password_verified: false,
        }
    }
}
