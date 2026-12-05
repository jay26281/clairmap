//! UnRAR 薄层（`native/shim/rar.h`）的 Rust 镜像：`#[repr(C)]` 的结构、`extern "C"` 声明与最薄的调用包装。
//!
//! 这是 worker 里唯一允许写 `unsafe` 的文件（ADR-0036 D65 第 4 点“FFI 的 unsafe”；`cargo xtask arch` 的白名单登记了它）。
//! 这里的包装只做三件事：把闭包接到 C 的回调上（跳板里接住 panic）、把薄层交出的指针拷成自有字节、
//! 把句柄包成只能由 `open` 产生、`close` 销毁的类型——所以对调用方来说每个函数都是安全的。
//! 结果码、口令与条目的 Rust 形态和真正的安全包装在 [`super::shim`]。
//!
//! # 这里的 unsafe 为什么成立
//!
//! - [`Handle`] 只能由 [`open`] 交出；[`close`] 按值取走它，用过的句柄不能再用；句柄与闭包类型都不实现 `Send`，
//!   只在创建它的线程上使用（UnRAR 的文件层是进程全局的，[`super::shim`] 另用进程级的锁保证同一时刻只有一个句柄）；
//! - 回调的 `user` 指向调用期间栈上的一个闭包引用，薄层只在这一次调用的时长里调用回调；缓冲区指针与长度由薄层给出，
//!   调用期间有效；
//! - 条目里的指针归句柄所有，[`entry`] 在薄层交出之后、下一次调用之前拷走；
//! - 跳板里的 Rust 闭包 panic 时 `catch_unwind` 接住，转成失败码返回，不把展开带进 C；
//! - 布局：结构体两边都有静态断言（`size_of` 对 `sizeof`），对不上时编不过。

#![allow(
    unsafe_code,
    reason = "调 UnRAR 薄层的 FFI：worker 里唯一的例外（ADR-0036 D65 第 4 点），cargo xtask arch 的白名单登记了本文件"
)]
// 镜像按 `rar.h` 写全：结果码、链接与校验值类型里有几个常量生产代码用不到（留给核对与以后扩展），本文件不报 dead_code。
#![allow(dead_code, reason = "薄层头文件的完整镜像，部分常量只有核对与扩展用")]

use core::ffi::{c_int, c_uint, c_void};
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::NonNull;

/// 结果码（与 `enum clairmap_rar_status` 同值）。
pub(super) const OK: c_int = 0;
pub(super) const NEED_PASSWORD: c_int = 1;
pub(super) const WRONG_PASSWORD: c_int = 2;
pub(super) const DATA_ERROR: c_int = 3;
pub(super) const UNSUPPORTED: c_int = 4;
pub(super) const NOT_ARCHIVE: c_int = 5;
pub(super) const IO_ERROR: c_int = 6;
pub(super) const WRITE_ERROR: c_int = 7;
pub(super) const NO_MEMORY: c_int = 8;
pub(super) const INTERNAL: c_int = 9;
pub(super) const LIMIT: c_int = 10;

/// `clairmap_rar_open` 的 `out_flags`：认出了加密的头部。
pub(super) const FLAG_HEADER_ENCRYPTED: c_uint = 0x2;
/// `clairmap_rar_extract` 的 `out_flags`：口令已被校验值确认。
pub(super) const FLAG_PASSWORD_VERIFIED: c_uint = 0x1;

/// 链接类型（与 `enum clairmap_rar_link_type` 同值）。
pub(super) const LINK_NONE: u8 = 0;
pub(super) const LINK_UNIX_SYMLINK: u8 = 1;
pub(super) const LINK_WIN_SYMLINK: u8 = 2;
pub(super) const LINK_JUNCTION: u8 = 3;
pub(super) const LINK_HARDLINK: u8 = 4;
pub(super) const LINK_FILE_COPY: u8 = 5;

/// 校验值类型（与 `enum clairmap_rar_hash_type` 同值）。
pub(super) const HASH_NONE: u8 = 0;
pub(super) const HASH_CRC32: u8 = 1;
pub(super) const HASH_BLAKE2SP: u8 = 2;

/// 时间种类（与 `enum clairmap_rar_time_kind` 同值）。
pub(super) const TIME_NONE: u8 = 0;
pub(super) const TIME_DOS: u8 = 1;
pub(super) const TIME_UNIX: u8 = 2;
pub(super) const TIME_WIN: u8 = 3;

/// 从薄层的缓冲里至多拷这么多字节（名称、链接目标、流名）：够判定编码，更长的按限额截断。
pub(super) const COPY_MAX: usize = 64 * 1024;

/// 读回调：从输入的 `offset` 处取字节放进缓冲，返回取到的字节数（小于缓冲长度表示到末尾）。
pub(super) type Read<'a> = &'a mut dyn FnMut(u64, &mut [u8]) -> io::Result<usize>;
/// 写回调：收一段解出的字节；返回 `false` 要求中止。
pub(super) type Write<'a> = &'a mut dyn FnMut(&[u8]) -> bool;

/// 候选口令（UTF-8 字节）。
pub(super) type Passwords<'a> = &'a [&'a [u8]];

type RawReadFn = extern "C" fn(
    user: *mut c_void,
    offset: u64,
    buf: *mut u8,
    len: usize,
    out_read: *mut usize,
) -> c_int;
type RawWriteFn = extern "C" fn(user: *mut c_void, buf: *const u8, len: usize) -> c_int;

#[repr(C)]
struct RawReader {
    user: *mut c_void,
    read: Option<RawReadFn>,
}

#[repr(C)]
struct RawWriter {
    user: *mut c_void,
    write: Option<RawWriteFn>,
}

#[repr(C)]
struct RawPassword {
    data: *const u8,
    len: usize,
}

#[repr(C)]
struct RawIo {
    reader: RawReader,
    passwords: *const RawPassword,
    n_passwords: usize,
}

#[repr(C)]
struct RawOpenParams {
    io: RawIo,
    size: u64,
    max_scan: u64,
    mem_limit: u64,
}

/// 头部里记录的时间的原始形态（`clairmap_rar_time`）。
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct RawTime {
    pub(super) value: u64,
    pub(super) nanos: u32,
    pub(super) kind: u8,
    pub(super) defined: u8,
    pub(super) reserved: u16,
}

/// 薄层交出的条目（`clairmap_rar_entry`）；指针成员归句柄所有，只在 [`entry`] 里经 [`OwnedEntry`] 拷出。
#[repr(C)]
#[derive(Clone, Copy)]
struct RawEntry {
    name: *const u8,
    name_len: u32,
    link_target_len: u32,
    name_utf16: *const u8,
    name_utf16_len: u32,
    attrib: u32,
    link_target: *const u8,
    sub_data: *const u8,
    sub_data_len: u32,
    crc32: u32,
    size: u64,
    pack_size: u64,
    data_offset: u64,
    dict_size: u64,
    mtime: RawTime,
    ctime: RawTime,
    atime: RawTime,
    blake2sp: [u8; 32],
    has_unicode_name: u8,
    format: u8,
    method: u8,
    algo_version: u8,
    host_os: u8,
    hash_type: u8,
    link_type: u8,
    is_dir: u8,
    is_encrypted: u8,
    is_solid: u8,
    is_service: u8,
    split_before: u8,
    split_after: u8,
    size_defined: u8,
    reserved: [u8; 6],
}

// 与 native/shim/rar.h 里的静态断言对应：布局对不上时两边都编不过
const _: () = assert!(size_of::<RawEntry>() == 192);
const _: () = assert!(size_of::<RawOpenParams>() == 56);
const _: () = assert!(size_of::<RawIo>() == 32);
const _: () = assert!(size_of::<RawTime>() == 16);

unsafe extern "C" {
    fn clairmap_rar_open(
        params: *const RawOpenParams,
        out_handle: *mut *mut c_void,
        out_password_index: *mut c_int,
        out_flags: *mut c_uint,
    ) -> c_int;
    fn clairmap_rar_close(handle: *mut c_void);
    fn clairmap_rar_count(handle: *mut c_void) -> c_int;
    fn clairmap_rar_entry_info(handle: *mut c_void, index: c_int, out: *mut RawEntry) -> c_int;
    fn clairmap_rar_extract(
        handle: *mut c_void,
        io: *const RawIo,
        index: c_int,
        writer: *const RawWriter,
        out_password_index: *mut c_int,
        out_flags: *mut c_uint,
    ) -> c_int;
    fn clairmap_rar_extract_service(
        handle: *mut c_void,
        io: *const RawIo,
        index: c_int,
        writer: *const RawWriter,
        out_password_index: *mut c_int,
    ) -> c_int;
    fn clairmap_rar_archive_info(
        handle: *mut c_void,
        header_encrypted: *mut c_int,
        solid: *mut c_int,
        is_volume: *mut c_int,
        format: *mut c_int,
    ) -> c_int;
}

/// 打开着的压缩包：只能由 [`open`] 交出，[`close`] 销毁。不实现 `Send`：UnRAR 的句柄只在一个线程上用。
pub(super) struct Handle(NonNull<c_void>);

/// 打开的结果。
pub(super) struct Opened {
    pub(super) status: c_int,
    pub(super) handle: Option<Handle>,
    /// 解开头部所用的候选口令下标（-1：未用口令或失败）。
    pub(super) password_index: c_int,
    pub(super) flags: c_uint,
}

/// 解出的结果。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Extracted {
    pub(super) status: c_int,
    pub(super) password_index: c_int,
    pub(super) flags: c_uint,
}

/// 压缩包一级的信息。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct ArchiveInfo {
    pub(super) header_encrypted: bool,
    pub(super) solid: bool,
    pub(super) volume: bool,
    pub(super) format: u8,
}

/// 条目的自有形态：薄层里的指针已经拷成字节（名称等至多 [`COPY_MAX`] 字节）。不实现 `Debug`：名称与目标来自资料。
#[derive(Clone, PartialEq, Eq)]
pub(super) struct OwnedEntry {
    /// 名称的原始字节：RAR5 是 UTF-8；RAR4 是本地代码页。
    pub(super) name: Vec<u8>,
    /// RAR4 的 Unicode 名字段解码后的 UTF-16LE 名称；RAR5 为空。
    pub(super) name_utf16: Vec<u8>,
    /// RAR4 且头部带 Unicode 名字段并解出了名字。
    pub(super) has_unicode_name: bool,
    /// 链接目标的原始字节（UTF-8）；`link_type` 为 [`LINK_NONE`] 时为空。
    pub(super) link_target: Vec<u8>,
    /// 服务记录的附带数据（NTFS 流 STM 的流名：RAR5 为 UTF-8，RAR4 为 UTF-16LE）。
    pub(super) sub_data: Vec<u8>,
    pub(super) link_type: u8,
    pub(super) hash_type: u8,
    pub(super) crc32: u32,
    pub(super) blake2sp: [u8; 32],
    /// 解压后长度（`size_defined` 为假时无意义）。
    pub(super) size: u64,
    pub(super) size_defined: bool,
    pub(super) pack_size: u64,
    pub(super) dict_size: u64,
    pub(super) mtime: RawTime,
    pub(super) ctime: RawTime,
    pub(super) atime: RawTime,
    pub(super) format: u8,
    pub(super) method: u8,
    pub(super) host_os: u8,
    pub(super) is_dir: bool,
    pub(super) is_encrypted: bool,
    pub(super) is_solid: bool,
    pub(super) is_service: bool,
    pub(super) split_before: bool,
    pub(super) split_after: bool,
}

/// 读回调的跳板：`user` 指向一个 `Read`（调用期间栈上的闭包引用）。闭包给出多于缓冲长度的字节数时按缓冲长度截断；
/// 返回错误或 panic 都是读失败（非 0）。
extern "C" fn read_trampoline(
    user: *mut c_void,
    offset: u64,
    buf: *mut u8,
    len: usize,
    out_read: *mut usize,
) -> c_int {
    // SAFETY: `out_read` 由薄层给出、调用期间有效；`user` 是本文件的包装在调用期间放在栈上的闭包引用；
    // 缓冲区（buf, len）由薄层给出、调用期间有效，不与别的引用重叠（薄层交出缓冲期间自己不读它）。
    unsafe {
        if out_read.is_null() {
            return -1;
        }
        *out_read = 0;
        if user.is_null() || (buf.is_null() && len != 0) {
            return -1;
        }
        let read = &mut *(user as *mut Read<'_>);
        let out: &mut [u8] = if len == 0 {
            &mut []
        } else {
            std::slice::from_raw_parts_mut(buf, len)
        };
        match catch_unwind(AssertUnwindSafe(|| read(offset, out))) {
            Ok(Ok(done)) => {
                *out_read = done.min(len);
                0
            }
            _ => -1,
        }
    }
}

/// 写回调的跳板：`user` 指向一个 `Write`；返回 `false` 是中止（非 0），panic 同样按中止。
extern "C" fn write_trampoline(user: *mut c_void, buf: *const u8, len: usize) -> c_int {
    // SAFETY: 同 read_trampoline；缓冲区在调用期间只读。
    unsafe {
        if user.is_null() || (buf.is_null() && len != 0) {
            return -1;
        }
        let write = &mut *(user as *mut Write<'_>);
        let bytes: &[u8] = if len == 0 {
            &[]
        } else {
            std::slice::from_raw_parts(buf, len)
        };
        match catch_unwind(AssertUnwindSafe(|| write(bytes))) {
            Ok(true) => 0,
            _ => -1,
        }
    }
}

/// 调用期间才存在的 C 形态：闭包引用与口令字节的指针，调用返回即弃。`_passwords` 只为让 `io.passwords` 指向的数组
/// 活到调用结束（不被读）。
struct RawIoOnStack {
    io: RawIo,
    _passwords: Vec<RawPassword>,
}

fn raw_io(read: &mut Read<'_>, passwords: Passwords<'_>) -> RawIoOnStack {
    let passwords: Vec<RawPassword> = passwords
        .iter()
        .map(|slice| RawPassword {
            data: slice.as_ptr(),
            len: slice.len(),
        })
        .collect();
    let io = RawIo {
        reader: RawReader {
            // 闭包引用改成裸指针交给跳板；它在调用期间一直活着（`read` 的借用覆盖整次调用）
            user: (read as *mut Read<'_>).cast::<c_void>(),
            read: Some(read_trampoline),
        },
        passwords: passwords.as_ptr(),
        n_passwords: passwords.len(),
    };
    RawIoOnStack {
        io,
        _passwords: passwords,
    }
}

fn raw_writer(write: &mut Write<'_>) -> RawWriter {
    RawWriter {
        user: (write as *mut Write<'_>).cast::<c_void>(),
        write: Some(write_trampoline),
    }
}

/// 打开压缩包并读全部头部。`read` 与 `passwords` 只在调用期间被薄层使用。
pub(super) fn open(
    read: &mut Read<'_>,
    passwords: Passwords<'_>,
    size: u64,
    max_scan: u64,
    mem_limit: u64,
) -> Opened {
    let raw = raw_io(read, passwords);
    let params = RawOpenParams {
        io: RawIo {
            reader: RawReader { ..raw.io.reader },
            passwords: raw.io.passwords,
            n_passwords: raw.io.n_passwords,
        },
        size,
        max_scan,
        mem_limit,
    };
    let mut handle: *mut c_void = std::ptr::null_mut();
    let mut password_index: c_int = -1;
    let mut flags: c_uint = 0;
    // SAFETY: params 里的回调与口令在调用期间有效；三个输出指针可写。成功时薄层交出一个新句柄。
    let status =
        unsafe { clairmap_rar_open(&params, &mut handle, &mut password_index, &mut flags) };
    Opened {
        status,
        handle: NonNull::new(handle).map(Handle),
        password_index,
        flags,
    }
}

/// 关闭压缩包（按值取走句柄，用过的句柄不能再用）。
pub(super) fn close(handle: Handle) {
    // SAFETY: 句柄由 open 交出、尚未关闭，这里之后不再使用。
    unsafe { clairmap_rar_close(handle.0.as_ptr()) }
}

/// 条目数。
pub(super) fn count(handle: &Handle) -> c_int {
    // SAFETY: 句柄有效（只能由 open 产生，close 按值取走）。
    unsafe { clairmap_rar_count(handle.0.as_ptr()) }
}

/// 读第 `index` 个条目（从 0 起）并拷成自有形态。成功时状态码是 [`OK`]。
pub(super) fn entry(handle: &Handle, index: usize) -> Result<OwnedEntry, c_int> {
    // SAFETY: RawEntry 是纯数据（指针、整数、定长数组），全零是合法的初值。
    let mut raw: RawEntry = unsafe { std::mem::zeroed() };
    // SAFETY: 句柄有效；index 由薄层检查范围（越界返回 LIMIT，不写 out）。成功时 out 里的指针归句柄所有，
    // 下面的拷贝在下一次调用薄层之前完成。
    let status = match c_int::try_from(index) {
        Ok(index) => unsafe { clairmap_rar_entry_info(handle.0.as_ptr(), index, &mut raw) },
        Err(_) => LIMIT,
    };
    if status != OK {
        return Err(status);
    }
    // SAFETY: 同上，指针在这次调用之后、下次调用之前有效。
    let (name, name_utf16, link_target, sub_data) = unsafe {
        (
            copy_bytes(raw.name, raw.name_len),
            copy_bytes(raw.name_utf16, raw.name_utf16_len),
            copy_bytes(raw.link_target, raw.link_target_len),
            copy_bytes(raw.sub_data, raw.sub_data_len),
        )
    };
    Ok(OwnedEntry {
        name,
        name_utf16,
        has_unicode_name: raw.has_unicode_name != 0,
        link_target,
        sub_data,
        link_type: raw.link_type,
        hash_type: raw.hash_type,
        crc32: raw.crc32,
        blake2sp: raw.blake2sp,
        size: raw.size,
        size_defined: raw.size_defined != 0,
        pack_size: raw.pack_size,
        dict_size: raw.dict_size,
        mtime: raw.mtime,
        ctime: raw.ctime,
        atime: raw.atime,
        format: raw.format,
        method: raw.method,
        host_os: raw.host_os,
        is_dir: raw.is_dir != 0,
        is_encrypted: raw.is_encrypted != 0,
        is_solid: raw.is_solid != 0,
        is_service: raw.is_service != 0,
        split_before: raw.split_before != 0,
        split_after: raw.split_after != 0,
    })
}

/// 解出第 `index` 个文件条目到 `write`。
pub(super) fn extract(
    handle: &Handle,
    read: &mut Read<'_>,
    passwords: Passwords<'_>,
    index: usize,
    write: &mut Write<'_>,
) -> Extracted {
    let raw = raw_io(read, passwords);
    let writer = raw_writer(write);
    let mut password_index: c_int = -1;
    let mut flags: c_uint = 0;
    // SAFETY: 句柄有效；io 与 writer 里的回调、口令字节在调用期间有效。
    let status = match c_int::try_from(index) {
        Ok(index) => unsafe {
            clairmap_rar_extract(
                handle.0.as_ptr(),
                &raw.io,
                index,
                &writer,
                &mut password_index,
                &mut flags,
            )
        },
        Err(_) => LIMIT,
    };
    Extracted {
        status,
        password_index,
        flags,
    }
}

/// 解出第 `index` 个服务记录的数据到 `write`。
pub(super) fn extract_service(
    handle: &Handle,
    read: &mut Read<'_>,
    passwords: Passwords<'_>,
    index: usize,
    write: &mut Write<'_>,
) -> Extracted {
    let raw = raw_io(read, passwords);
    let writer = raw_writer(write);
    let mut password_index: c_int = -1;
    // SAFETY: 同 extract。
    let status = match c_int::try_from(index) {
        Ok(index) => unsafe {
            clairmap_rar_extract_service(
                handle.0.as_ptr(),
                &raw.io,
                index,
                &writer,
                &mut password_index,
            )
        },
        Err(_) => LIMIT,
    };
    Extracted {
        status,
        password_index,
        flags: 0,
    }
}

/// 压缩包一级的信息。
pub(super) fn archive_info(handle: &Handle) -> Result<ArchiveInfo, c_int> {
    let (mut header_encrypted, mut solid, mut volume, mut format) = (0, 0, 0, 0);
    // SAFETY: 句柄有效；四个输出指针可写。
    let status = unsafe {
        clairmap_rar_archive_info(
            handle.0.as_ptr(),
            &mut header_encrypted,
            &mut solid,
            &mut volume,
            &mut format,
        )
    };
    if status != OK {
        return Err(status);
    }
    Ok(ArchiveInfo {
        header_encrypted: header_encrypted != 0,
        solid: solid != 0,
        volume: volume != 0,
        format: u8::try_from(format).unwrap_or(0),
    })
}

/// 把薄层给的缓冲拷成自有字节：至多 [`COPY_MAX`] 字节（空指针或零长度给空串）。
///
/// # Safety
///
/// `ptr` 必须是薄层刚交出的、归句柄所有的缓冲，长度是 `len`，此刻有效。
unsafe fn copy_bytes(ptr: *const u8, len: u32) -> Vec<u8> {
    if ptr.is_null() || len == 0 {
        return Vec::new();
    }
    let len = (len as usize).min(COPY_MAX);
    // SAFETY: 调用方保证 ptr..ptr+len 在此刻有效，拷走之后不再使用。
    unsafe { std::slice::from_raw_parts(ptr, len).to_vec() }
}
