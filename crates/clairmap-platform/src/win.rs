//! Windows 实现：DACL 设置与读回、当前用户 SID、卷能力、云同步根、WER 配置、进程加固，
//! 以及源文件访问（文件标识、重解析标签、最终路径、可用空间）、剪贴板与子进程峰值内存的安全封装（ADR-0032）。
//!
//! 全部 `unsafe` 都集中在本文件，对外是安全的 Rust 函数。依赖只有 windows-sys（Microsoft 官方原始绑定），
//! 不调用 icacls 等外部命令（ADR-0026）。
//!
//! 本模块是低层接口：目录权限请用 [`crate::private_dir`]，进程加固请用 [`crate::harden`]，
//! `doctor` 的位置分析请用 [`crate::location`]。这里公开的函数主要供测试读回与诊断输出使用。
#![allow(unsafe_code)]

use std::ffi::{OsString, c_void};
use std::fs::File;
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, RawHandle};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::{Mutex, MutexGuard};

use zeroize::Zeroizing;

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_INVALID_OWNER, ERROR_INVALID_PRIMARY_GROUP, ERROR_SUCCESS, FreeLibrary,
    GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE, LocalFree,
};
use windows_sys::Win32::Security::Authorization::{
    BuildTrusteeWithSidW, ConvertSecurityDescriptorToStringSecurityDescriptorW,
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
    ConvertStringSidToSidW, GetEffectiveRightsFromAclW, GetNamedSecurityInfoW, SDDL_REVISION_1,
    SE_FILE_OBJECT, SetNamedSecurityInfoW, TRUSTEE_W,
};
use windows_sys::Win32::Security::{
    ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, ACL_SIZE_INFORMATION, AclSizeInformation, CopySid,
    DACL_SECURITY_INFORMATION, GetAce, GetAclInformation, GetLengthSid,
    GetSecurityDescriptorControl, GetSecurityDescriptorDacl, GetTokenInformation, IsValidSid,
    OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
    SE_DACL_PRESENT, SE_DACL_PROTECTED, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser,
    UNPROTECTED_DACL_SECURITY_INFORMATION,
};
use windows_sys::Win32::Storage::CloudFilters::{
    CF_SYNC_ROOT_INFO_PROVIDER, CF_SYNC_ROOT_PROVIDER_INFO,
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, CREATE_NEW, CreateDirectoryW, CreateFileW, FILE_ATTRIBUTE_NORMAL,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_TAG_INFO, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_FLAG_SEQUENTIAL_SCAN, FILE_ID_INFO, FILE_NAME_NORMALIZED,
    FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_TYPE_DISK,
    FileAttributeTagInfo, FileIdInfo, GetDiskFreeSpaceExW, GetFileInformationByHandle,
    GetFileInformationByHandleEx, GetFileType, GetFinalPathNameByHandleW, GetVolumeInformationW,
    GetVolumePathNameW, VOLUME_NAME_DOS,
};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
};
use windows_sys::Win32::System::Diagnostics::Debug::{
    EXCEPTION_EXECUTE_HANDLER, EXCEPTION_POINTERS, GetErrorMode, SEM_FAILCRITICALERRORS,
    SEM_NOGPFAULTERRORBOX, SEM_NOOPENFILEERRORBOX, SetErrorMode, SetUnhandledExceptionFilter,
};
use windows_sys::Win32::System::ErrorReporting::{
    WER_FAULT_REPORTING_DISABLE_SNAPSHOT_CRASH, WER_FAULT_REPORTING_DISABLE_SNAPSHOT_HANG,
    WER_FAULT_REPORTING_FLAG_NOHEAP, WER_FAULT_REPORTING_NO_UI, WerGetFlags, WerSetFlags,
};
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows_sys::Win32::System::Ole::CF_UNICODETEXT;
use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY, REG_DWORD, RegCloseKey, RegOpenKeyExW,
    RegQueryValueExW,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenProcessToken, TerminateProcess,
};

use crate::clipboard::{
    CLIPBOARD_MAX_BYTES, CLIPBOARD_OPEN_RETRIES, CLIPBOARD_RETRY_DELAY, ClipboardError,
};
use crate::eval::{
    ACE_TYPE_ACCESS_ALLOWED, ACE_TYPE_ACCESS_DENIED, AceSnapshot, AclSnapshot, LocalDumpsConfig,
    WindowsHardeningState,
};
use crate::finding::Finding;
use crate::harden::{Level, Step};
use crate::source::FileId;

// ---------- 小工具 ----------

fn last_error() -> io::Error {
    io::Error::last_os_error()
}

fn win32(code: u32) -> io::Error {
    // Win32 错误码在 i32 的正数范围内，这里按系统约定直接重解释。
    io::Error::from_raw_os_error(code as i32)
}

/// 路径转以 NUL 结尾的 UTF-16，并转成 `\\?\` 形式（绝对路径；UNC 用 `\\?\UNC\`）。
///
/// 不加前缀时，系统调用受 MAX_PATH（约 260 个字符）限制：`std::fs` 会为超长路径自动加前缀，本模块自己调用的
/// `CreateDirectoryW`、`CreateFileW`、`GetNamedSecurityInfoW` 等不会，同一个路径在 `std::fs` 里能用、在这里却失败。
/// 加前缀前先用 `std::path::absolute`（`GetFullPathNameW`）绝对化并规整 `.`、`..` 与斜杠，因为带前缀的路径系统不再做这些。
/// 含内嵌 NUL 的路径无法传给系统调用，直接拒绝。
fn wide(path: &Path) -> io::Result<Vec<u16>> {
    reject_nul(path)?;
    let absolute = std::path::absolute(path)?;
    let mut units = to_verbatim(absolute.as_os_str().encode_wide().collect());
    units.push(0);
    Ok(units)
}

/// 路径转以 NUL 结尾的 UTF-16，不加 `\\?\` 前缀。给不一定认识该前缀的 API 用（云文件 API）。
fn wide_plain(path: &Path) -> io::Result<Vec<u16>> {
    reject_nul(path)?;
    let mut units: Vec<u16> = path.as_os_str().encode_wide().collect();
    units.push(0);
    Ok(units)
}

fn reject_nul(path: &Path) -> io::Result<()> {
    if path.as_os_str().encode_wide().any(|unit| unit == 0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "路径含 NUL 字符",
        ));
    }
    Ok(())
}

/// 在标准输入上无回显读一行（口令；见 [`crate::terminal::read_secret_line`]）。`stdin` 是控制台时关掉 `ENABLE_ECHO_INPUT`，
/// 读完（含出错与 panic 展开）恢复原模式；不是控制台时照常读。提示写到标准错误。
pub fn read_secret_line(prompt: &str) -> io::Result<Option<Zeroizing<String>>> {
    use std::io::{BufRead, Write};
    use windows_sys::Win32::System::Console::{
        ENABLE_ECHO_INPUT, GetConsoleMode, GetStdHandle, STD_INPUT_HANDLE, SetConsoleMode,
    };

    // SAFETY: `GetStdHandle` 没有前置条件；控制台模式是 `u32`，`GetConsoleMode` 成功时写入它。失败（不是控制台）时不改任何设置。
    let (handle, original) = unsafe {
        let handle = GetStdHandle(STD_INPUT_HANDLE);
        let mut mode = 0_u32;
        if GetConsoleMode(handle, &mut mode) != 0 {
            if SetConsoleMode(handle, mode & !ENABLE_ECHO_INPUT) == 0 {
                return Err(io::Error::last_os_error());
            }
            (handle, Some(mode))
        } else {
            (handle, None)
        }
    };
    let _restore = ConsoleModeRestore { handle, original };
    let mut stderr = io::stderr();
    let _ = write!(stderr, "{prompt}");
    let _ = stderr.flush();
    let mut line = Zeroizing::new(String::new());
    let read = io::stdin().lock().read_line(&mut line);
    if original.is_some() {
        // 回车没有回显：补一个换行，后面的输出另起一行。
        let _ = writeln!(stderr);
        let _ = stderr.flush();
    }
    match read {
        Ok(0) => Ok(None),
        Ok(_) => {
            if line.ends_with('\n') {
                line.pop();
                if line.ends_with('\r') {
                    line.pop();
                }
            }
            Ok(Some(line))
        }
        Err(error) => Err(error),
    }
}

/// 恢复标准输入的控制台模式（[`read_secret_line`] 用；离开作用域时恢复，含出错与 panic 展开）。
struct ConsoleModeRestore {
    handle: HANDLE,
    original: Option<u32>,
}

impl Drop for ConsoleModeRestore {
    fn drop(&mut self) {
        if let Some(mode) = self.original {
            // SAFETY: `handle` 是 `GetStdHandle` 给的标准输入句柄，`mode` 是 `GetConsoleMode` 读出的原模式；恢复失败没有可用的补救。
            unsafe {
                windows_sys::Win32::System::Console::SetConsoleMode(self.handle, mode);
            }
        }
    }
}

// ---------- Ctrl-C（见 crate::interrupt） ----------

/// 控制台控制事件的处理函数：系统在一个新线程上调用它。
///
/// - `CTRL_C_EVENT`、`CTRL_BREAK_EVENT`：第一次只置中断标志，返回 TRUE（已处理，系统不再调用缺省处理、不结束进程）；
///   第二次立即 `TerminateProcess(当前进程, 130)`。不用 `ExitProcess`：它会在其他线程停在任意位置时跑 DLL 卸载与
///   C 运行库的 atexit（含 OpenSSL 的清理），可能死锁或崩溃；强制退出本来就是崩溃路径，由下次启动的恢复收拾。
/// - `CTRL_CLOSE_EVENT`、`CTRL_LOGOFF_EVENT`、`CTRL_SHUTDOWN_EVENT` 不处理（返回 FALSE，交给缺省处理结束进程）：
///   关窗口、注销与关机时系统只给几秒，处理函数一返回进程就被结束，来不及等核心收尾；优雅收尾要的是“等进行中的工作”，
///   做不到就不假装做到——走进程被杀的路径，下次启动时恢复。
///
/// 只做原子操作与 `TerminateProcess`，不分配、不加锁、不写输出。
unsafe extern "system" fn console_ctrl_handler(event: u32) -> windows_sys::core::BOOL {
    use windows_sys::Win32::System::Console::{CTRL_BREAK_EVENT, CTRL_C_EVENT};

    match event {
        CTRL_C_EVENT | CTRL_BREAK_EVENT => {
            if let Some(code) = crate::interrupt::on_signal(crate::interrupt::EXIT_CODE_INTERRUPT) {
                // SAFETY: `GetCurrentProcess` 是伪句柄，不需要关闭；结束的是本进程。
                unsafe {
                    TerminateProcess(GetCurrentProcess(), u32::from(code));
                }
            }
            1
        }
        _ => 0,
    }
}

/// 安装控制台控制事件的处理函数（[`crate::interrupt::install`] 调用，只调用一次）。
///
/// 进程以 `CREATE_NEW_PROCESS_GROUP` 启动时，Ctrl-C 对它是关闭的（父进程的选择），这里不改；Ctrl-Break 仍会送到。
/// 没有控制台的进程也能安装成功，只是收不到事件。
pub(crate) fn install_interrupt_handler() -> io::Result<()> {
    use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;

    // SAFETY: 处理函数是 `'static` 的函数，签名与 `PHANDLER_ROUTINE` 一致；第二个参数 TRUE 表示加入处理链。
    if unsafe { SetConsoleCtrlHandler(Some(console_ctrl_handler), 1) } == 0 {
        return Err(last_error());
    }
    Ok(())
}

/// 绝对路径加 `\\?\` 前缀：`C:\a` 变成 `\\?\C:\a`，`\\server\share\a` 变成 `\\?\UNC\server\share\a`；
/// 已经是 `\\?\` 或 `\\.\` 形式的、以及不是绝对路径的原样返回。
pub(crate) fn to_verbatim(units: Vec<u16>) -> Vec<u16> {
    let starts_with = |prefix: &str| {
        units.len() >= prefix.encode_utf16().count()
            && units
                .iter()
                .zip(prefix.encode_utf16())
                .all(|(a, b)| *a == b)
    };
    if starts_with(r"\\?\") || starts_with(r"\\.\") {
        return units;
    }
    if starts_with(r"\\") {
        let mut out: Vec<u16> = r"\\?\UNC\".encode_utf16().collect();
        out.extend_from_slice(&units[2..]);
        return out;
    }
    let drive_absolute = units.len() >= 3
        && u8::try_from(units[0]).is_ok_and(|letter| letter.is_ascii_alphabetic())
        && units[1] == u16::from(b':')
        && units[2] == u16::from(b'\\');
    if drive_absolute {
        let mut out: Vec<u16> = r"\\?\".encode_utf16().collect();
        out.extend_from_slice(&units);
        return out;
    }
    units
}

fn wide_str(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

struct HandleGuard(HANDLE);

impl Drop for HandleGuard {
    fn drop(&mut self) {
        if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
            // SAFETY: 句柄由本模块打开且只关闭一次。
            unsafe { CloseHandle(self.0) };
        }
    }
}

/// 由系统用 LocalAlloc 分配的内存，离开作用域时 LocalFree。
struct LocalGuard(*mut c_void);

impl Drop for LocalGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: 指针来自返回 LocalAlloc 内存的系统调用，只释放一次。
            unsafe { LocalFree(self.0) };
        }
    }
}

/// 读取以 NUL 结尾的宽字符串。
///
/// # Safety
/// `text` 必须指向以 NUL 结尾的有效 UTF-16 序列。
unsafe fn read_wide_z(text: *const u16) -> String {
    // SAFETY: 由调用者保证以 NUL 结尾；逐个读取直到 NUL，再按长度建切片。
    unsafe {
        let mut len = 0usize;
        while *text.add(len) != 0 {
            len += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(text, len))
    }
}

// ---------- SID ----------

/// 一个 SID 的自有拷贝。
#[derive(Clone)]
pub struct Sid(Vec<u8>);

impl Sid {
    /// # Safety
    /// `psid` 必须为空或指向有效 SID。
    unsafe fn copy_from(psid: PSID) -> io::Result<Sid> {
        // SAFETY: 由调用者保证 psid 有效；先用 IsValidSid 再取长度并拷贝到自有缓冲区。
        unsafe {
            if psid.is_null() || IsValidSid(psid) == 0 {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "无效的 SID"));
            }
            let len = GetLengthSid(psid);
            let mut buffer = vec![0u8; len as usize];
            if CopySid(len, buffer.as_mut_ptr().cast(), psid) == 0 {
                return Err(last_error());
            }
            Ok(Sid(buffer))
        }
    }

    /// `S-1-5-21-…` 形式。
    pub fn to_sid_string(&self) -> io::Result<String> {
        // SAFETY: self.0 是 copy_from 校验过的有效 SID。
        unsafe { sid_to_string(self.0.as_ptr() as PSID) }
    }
}

/// # Safety
/// `psid` 必须指向有效 SID。
unsafe fn sid_to_string(psid: PSID) -> io::Result<String> {
    // SAFETY: ConvertSidToStringSidW 返回以 NUL 结尾的 LocalAlloc 宽字符串，由 LocalGuard 释放。
    unsafe {
        let mut text: *mut u16 = null_mut();
        if ConvertSidToStringSidW(psid, &mut text) == 0 {
            return Err(last_error());
        }
        let _guard = LocalGuard(text.cast());
        Ok(read_wide_z(text))
    }
}

/// 把 SID 文本规范成 `S-1-…` 形式：既接受 `S-1-…`，也接受 SDDL 的 SID 别名（`LA`、`BA`、`WD` 等）。
///
/// [`sddl_of`] 输出的 SDDL 会把知名 SID 写成别名（例如以内置 Administrator 账户运行时，所有者与 ACE 的
/// 受托人都写作 `LA`），所以拿 SDDL 里的 SID 记号与 `S-1-…` 比较之前要先经过这里。只用于测试与诊断输出。
pub fn canonical_sid_string(text: &str) -> io::Result<String> {
    if text.contains('\0') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "SID 文本含 NUL",
        ));
    }
    // SAFETY: text 以 NUL 结尾；ConvertStringSidToSidW 输出的 SID 由 LocalAlloc 分配、交给 LocalGuard，
    // 转换成功时它是有效 SID，sid_to_string 只读取它。
    unsafe {
        let wide_text = wide_str(text);
        let mut sid: PSID = null_mut();
        if ConvertStringSidToSidW(wide_text.as_ptr(), &mut sid) == 0 {
            return Err(last_error());
        }
        let _sid = LocalGuard(sid);
        sid_to_string(sid)
    }
}

/// 当前进程令牌的用户 SID（TokenUser）。
///
/// 注意：用提升后的管理员令牌运行时，令牌的“默认所有者”是 Administrators 组而不是用户本人，
/// 所以创建对象时要显式指定所有者，不能依赖默认值。
pub fn current_user_sid() -> io::Result<Sid> {
    // SAFETY: 按 GetTokenInformation 的两次调用约定取 TOKEN_USER；缓冲区按 u64 对齐，满足指针字段对齐。
    unsafe {
        let mut token: HANDLE = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(last_error());
        }
        let _token = HandleGuard(token);
        let mut needed = 0u32;
        GetTokenInformation(token, TokenUser, null_mut(), 0, &mut needed);
        if needed == 0 {
            return Err(last_error());
        }
        let mut buffer = vec![0u64; (needed as usize).div_ceil(8)];
        if GetTokenInformation(
            token,
            TokenUser,
            buffer.as_mut_ptr().cast(),
            needed,
            &mut needed,
        ) == 0
        {
            return Err(last_error());
        }
        let user = &*(buffer.as_ptr() as *const TOKEN_USER);
        Sid::copy_from(user.User.Sid)
    }
}

// ---------- 创建与设置 ----------

/// 目录：所有者与 DACL 都是当前用户；P = 断开继承；OICI = 子目录与文件继承；FA = 完全控制。
fn dir_sddl(sid: &str, with_owner: bool) -> String {
    let owner = if with_owner {
        format!("O:{sid}")
    } else {
        String::new()
    };
    format!("{owner}D:P(A;OICI;FA;;;{sid})")
}

/// 文件：同上，但 ACE 不带继承标志。
fn file_sddl(sid: &str, with_owner: bool) -> String {
    let owner = if with_owner {
        format!("O:{sid}")
    } else {
        String::new()
    };
    format!("{owner}D:P(A;;FA;;;{sid})")
}

fn sd_from_sddl(sddl: &str) -> io::Result<LocalGuard> {
    // SAFETY: 输出的安全描述符由 LocalAlloc 分配，交给 LocalGuard。
    unsafe {
        let text = wide_str(sddl);
        let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            text.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            null_mut(),
        ) == 0
        {
            return Err(last_error());
        }
        Ok(LocalGuard(descriptor))
    }
}

/// 个别环境不允许把所有者显式设为自己（ERROR_INVALID_OWNER 等）：此时退回只设 DACL。
fn is_owner_rejected(error: &io::Error) -> bool {
    matches!(
        error.raw_os_error(),
        Some(code) if code as u32 == ERROR_INVALID_OWNER
            || code as u32 == ERROR_INVALID_PRIMARY_GROUP
    )
}

/// 原子创建仅当前用户可访问的目录：创建时就带 DACL，不存在“先创建再收紧”的窗口。父目录必须已存在。
pub fn create_private_dir(path: &Path) -> io::Result<()> {
    let sid = current_user_sid()?.to_sid_string()?;
    let target = wide(path)?;
    let mut last = None;
    for with_owner in [true, false] {
        let descriptor = sd_from_sddl(&dir_sddl(&sid, with_owner))?;
        let attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0,
            bInheritHandle: 0,
        };
        // SAFETY: target 以 NUL 结尾；attributes 与其中的描述符在调用期间有效。
        if unsafe { CreateDirectoryW(target.as_ptr(), &attributes) } != 0 {
            return Ok(());
        }
        let error = last_error();
        if with_owner && is_owner_rejected(&error) {
            last = Some(error);
            continue;
        }
        return Err(error);
    }
    Err(last.unwrap_or_else(last_error))
}

/// 原子创建仅当前用户可访问的新文件（`CREATE_NEW`，已存在则失败）。用于 `key export` 等写到任意位置的密钥文件。
pub fn create_private_file(path: &Path) -> io::Result<File> {
    let sid = current_user_sid()?.to_sid_string()?;
    let target = wide(path)?;
    let mut last = None;
    for with_owner in [true, false] {
        let descriptor = sd_from_sddl(&file_sddl(&sid, with_owner))?;
        let attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0,
            bInheritHandle: 0,
        };
        // SAFETY: 参数均有效；返回的句柄转成 File 后由 File 负责关闭。
        let handle = unsafe {
            CreateFileW(
                target.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                &attributes,
                CREATE_NEW,
                FILE_ATTRIBUTE_NORMAL,
                null_mut(),
            )
        };
        if handle != INVALID_HANDLE_VALUE {
            // SAFETY: handle 是刚打开、有效且唯一的文件句柄。
            return Ok(unsafe { File::from_raw_handle(handle as _) });
        }
        let error = last_error();
        if with_owner && is_owner_rejected(&error) {
            last = Some(error);
            continue;
        }
        return Err(error);
    }
    Err(last.unwrap_or_else(last_error))
}

/// 给已有目录写入“受保护、仅当前用户完全控制、可继承”的 DACL。
/// SetNamedSecurityInfoW 会把新的可继承 ACE 传播到已有子项，并清掉它们旧的继承 ACE。
pub fn protect_existing(path: &Path) -> io::Result<()> {
    let sid = current_user_sid()?.to_sid_string()?;
    set_dacl_from_sddl(path, &dir_sddl(&sid, false))
}

/// 清掉对象上显式添加的 ACE，只保留从上级继承来的（等价于 `icacls /reset`）：
/// 空 DACL 加“不受保护”标志，系统会重新计算继承。用于收紧已有目录下的子项。
pub fn reset_to_inherited(path: &Path) -> io::Result<()> {
    set_dacl_from_sddl(path, "D:")
}

/// 用 SDDL 描述的 DACL 覆盖对象的 DACL；SDDL 里带 `P` 则同时断开继承。
///
/// 只供测试构造被篡改的状态使用，生产代码请用 [`protect_existing`]。
#[doc(hidden)]
pub fn set_dacl_from_sddl(path: &Path, sddl: &str) -> io::Result<()> {
    let descriptor = sd_from_sddl(sddl)?;
    // SAFETY: descriptor 是有效安全描述符；DACL 指针指向其内部，调用期间 descriptor 存活。
    unsafe {
        let (mut present, mut defaulted) = (0i32, 0i32);
        let mut dacl: *mut ACL = null_mut();
        if GetSecurityDescriptorDacl(descriptor.0, &mut present, &mut dacl, &mut defaulted) == 0 {
            return Err(last_error());
        }
        let mut control: u16 = 0;
        let mut revision = 0u32;
        if GetSecurityDescriptorControl(descriptor.0, &mut control, &mut revision) == 0 {
            return Err(last_error());
        }
        let mut information = DACL_SECURITY_INFORMATION;
        // 不显式给出保护标志时，SetNamedSecurityInfoW 会保留对象原有的保护状态，所以两种情形都要明确指定。
        information |= if control & SE_DACL_PROTECTED != 0 {
            PROTECTED_DACL_SECURITY_INFORMATION
        } else {
            UNPROTECTED_DACL_SECURITY_INFORMATION
        };
        let target = wide(path)?;
        let code = SetNamedSecurityInfoW(
            target.as_ptr(),
            SE_FILE_OBJECT,
            information,
            null_mut(),
            null_mut(),
            dacl,
            null(),
        );
        if code != ERROR_SUCCESS {
            return Err(win32(code));
        }
    }
    Ok(())
}

// ---------- 读回 ----------

/// 读取对象的所有者与 DACL。不修改任何东西。
pub fn read_snapshot(path: &Path) -> io::Result<AclSnapshot> {
    // SAFETY: GetNamedSecurityInfoW 的输出指针都指向 descriptor 内部，descriptor 由 LocalGuard 持有到函数结束。
    unsafe {
        let target = wide(path)?;
        let mut owner: PSID = null_mut();
        let mut dacl: *mut ACL = null_mut();
        let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
        let code = GetNamedSecurityInfoW(
            target.as_ptr(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            &mut dacl,
            null_mut(),
            &mut descriptor,
        );
        if code != ERROR_SUCCESS {
            return Err(win32(code));
        }
        let _guard = LocalGuard(descriptor);
        let mut control: u16 = 0;
        let mut revision = 0u32;
        if GetSecurityDescriptorControl(descriptor, &mut control, &mut revision) == 0 {
            return Err(last_error());
        }
        let owner_text = if owner.is_null() {
            None
        } else {
            Some(sid_to_string(owner)?)
        };
        let dacl_present = control & SE_DACL_PRESENT != 0;
        let mut snapshot = AclSnapshot {
            owner: owner_text,
            dacl_present,
            dacl_is_null: dacl_present && dacl.is_null(),
            protected: control & SE_DACL_PROTECTED != 0,
            aces: Vec::new(),
        };
        if dacl.is_null() {
            return Ok(snapshot);
        }
        let mut size = ACL_SIZE_INFORMATION::default();
        if GetAclInformation(
            dacl,
            (&raw mut size).cast(),
            size_of::<ACL_SIZE_INFORMATION>() as u32,
            AclSizeInformation,
        ) == 0
        {
            return Err(last_error());
        }
        for index in 0..size.AceCount {
            let mut ace: *mut c_void = null_mut();
            if GetAce(dacl, index, &mut ace) == 0 {
                return Err(last_error());
            }
            let header = &*(ace as *const ACE_HEADER);
            // 允许与拒绝两种 ACE 的布局相同：头、掩码、SID。其他类型（对象 ACE、回调 ACE 等）不解析。
            if header.AceType == ACE_TYPE_ACCESS_ALLOWED || header.AceType == ACE_TYPE_ACCESS_DENIED
            {
                let body = &*(ace as *const ACCESS_ALLOWED_ACE);
                let sid = sid_to_string((&raw const body.SidStart) as PSID)?;
                snapshot.aces.push(AceSnapshot {
                    ace_type: header.AceType,
                    flags: header.AceFlags,
                    mask: body.Mask,
                    sid,
                });
            } else {
                snapshot.aces.push(AceSnapshot {
                    ace_type: header.AceType,
                    flags: header.AceFlags,
                    mask: 0,
                    sid: "?".into(),
                });
            }
        }
        Ok(snapshot)
    }
}

/// 把所有者与 DACL 转成 SDDL 文本，用于测试与诊断输出（与读回结构互为独立的第二种表示）。
pub fn sddl_of(path: &Path) -> io::Result<String> {
    // SAFETY: 同 read_snapshot；字符串由 LocalGuard 释放。
    unsafe {
        let target = wide(path)?;
        let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
        let code = GetNamedSecurityInfoW(
            target.as_ptr(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
            &mut descriptor,
        );
        if code != ERROR_SUCCESS {
            return Err(win32(code));
        }
        let _descriptor = LocalGuard(descriptor);
        let mut text: *mut u16 = null_mut();
        if ConvertSecurityDescriptorToStringSecurityDescriptorW(
            descriptor,
            SDDL_REVISION_1,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut text,
            null_mut(),
        ) == 0
        {
            return Err(last_error());
        }
        let _text = LocalGuard(text.cast());
        Ok(read_wide_z(text))
    }
}

/// 某个受托人（SID 字符串）在对象 DACL 上的有效权限掩码。用于测试里验证“其他人没有任何权限”。
/// 注意：只按 DACL 计算，不含所有者隐含的 READ_CONTROL / WRITE_DAC。
pub fn effective_rights_for(path: &Path, trustee_sid: &str) -> io::Result<u32> {
    // SAFETY: DACL 指针指向 descriptor 内部（descriptor 存活）；trustee 的 SID 由 LocalGuard 持有。
    unsafe {
        let target = wide(path)?;
        let mut dacl: *mut ACL = null_mut();
        let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
        let code = GetNamedSecurityInfoW(
            target.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            &mut dacl,
            null_mut(),
            &mut descriptor,
        );
        if code != ERROR_SUCCESS {
            return Err(win32(code));
        }
        let _descriptor = LocalGuard(descriptor);
        let text = wide_str(trustee_sid);
        let mut sid: PSID = null_mut();
        if ConvertStringSidToSidW(text.as_ptr(), &mut sid) == 0 {
            return Err(last_error());
        }
        let _sid = LocalGuard(sid);
        let mut trustee: TRUSTEE_W = std::mem::zeroed();
        BuildTrusteeWithSidW(&mut trustee, sid);
        let mut rights = 0u32;
        let code = GetEffectiveRightsFromAclW(dacl, &trustee, &mut rights);
        if code != ERROR_SUCCESS {
            return Err(win32(code));
        }
        Ok(rights)
    }
}

// ---------- 卷与云同步 ----------

/// 路径所在卷是否支持持久 ACL（NTFS / ReFS 支持，FAT32 / exFAT 不支持）。路径须存在。
pub fn volume_supports_acls(path: &Path) -> io::Result<bool> {
    // SAFETY: 缓冲区大小与长度参数一致。
    unsafe {
        let target = wide(path)?;
        let mut root = vec![0u16; 1024];
        if GetVolumePathNameW(target.as_ptr(), root.as_mut_ptr(), root.len() as u32) == 0 {
            return Err(last_error());
        }
        let mut flags = 0u32;
        if GetVolumeInformationW(
            root.as_ptr(),
            null_mut(),
            0,
            null_mut(),
            null_mut(),
            &mut flags,
            null_mut(),
            0,
        ) == 0
        {
            return Err(last_error());
        }
        const FILE_PERSISTENT_ACLS: u32 = 0x0000_0008;
        Ok(flags & FILE_PERSISTENT_ACLS != 0)
    }
}

/// `CfGetSyncRootInfoByPath` 的签名（cfapi.h）。
type CfGetSyncRootInfoByPath =
    unsafe extern "system" fn(*const u16, i32, *mut c_void, u32, *mut u32) -> i32;

/// 路径是否位于已注册的云同步根之内；是则返回提供方名称（如 `OneDrive`）。
///
/// cldapi.dll 在 Windows 10 1709+ 才有，Server 2016 没有，所以用动态加载（且只从 System32 加载）；
/// 找不到就当作“不支持”，避免静态导入导致整个程序在旧系统上无法启动。
/// 路径不存在时取最近的已存在祖先去查询（`doctor` 要能检查尚未创建的目录）。
pub fn cloud_sync_provider(path: &Path) -> Option<String> {
    let mut existing = path;
    while !existing.exists() {
        existing = existing.parent()?;
    }
    // 云文件 API 不一定认识 `\\?\` 前缀，用原样的路径。
    let target = wide_plain(existing).ok()?;
    // SAFETY: 导出名与签名取自 cfapi.h；缓冲区是零初始化的 CF_SYNC_ROOT_PROVIDER_INFO；库在调用结束后释放。
    unsafe {
        let library = LoadLibraryExW(
            wide_str("cldapi.dll").as_ptr(),
            null_mut(),
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        );
        if library.is_null() {
            return None;
        }
        let provider = match GetProcAddress(library, c"CfGetSyncRootInfoByPath".as_ptr().cast()) {
            None => None,
            Some(procedure) => {
                let call: CfGetSyncRootInfoByPath = std::mem::transmute(procedure);
                let mut info: CF_SYNC_ROOT_PROVIDER_INFO = std::mem::zeroed();
                let mut returned = 0u32;
                let hresult = call(
                    target.as_ptr(),
                    CF_SYNC_ROOT_INFO_PROVIDER,
                    (&raw mut info).cast(),
                    size_of::<CF_SYNC_ROOT_PROVIDER_INFO>() as u32,
                    &mut returned,
                );
                // 失败含 HRESULT_FROM_WIN32(ERROR_NOT_A_CLOUD_SYNC_ROOT)：不在任何同步根内。
                if hresult < 0 {
                    None
                } else {
                    let name: Vec<u16> = info
                        .ProviderName
                        .iter()
                        .copied()
                        .take_while(|&unit| unit != 0)
                        .collect();
                    Some(String::from_utf16_lossy(&name))
                }
            }
        };
        FreeLibrary(library);
        provider
    }
}

// ---------- WER LocalDumps（只读）----------

/// 读取 `<root>\<key>` 的 DumpType：键不存在为 `None`；键存在但没有写 DumpType 时按系统默认迷你转储（1）。只读。
fn read_dump_type(root: HKEY, key: &str) -> io::Result<Option<u32>> {
    // SAFETY: 句柄与缓冲区均在本函数内有效。
    unsafe {
        let name = wide_str(key);
        let mut handle: HKEY = null_mut();
        let code = RegOpenKeyExW(
            root,
            name.as_ptr(),
            0,
            KEY_READ | KEY_WOW64_64KEY,
            &mut handle,
        );
        // ERROR_FILE_NOT_FOUND / ERROR_PATH_NOT_FOUND：未配置
        if code == 2 || code == 3 {
            return Ok(None);
        }
        if code != ERROR_SUCCESS {
            return Err(win32(code));
        }
        let value = wide_str("DumpType");
        let (mut kind, mut data, mut size) = (0u32, 0u32, size_of::<u32>() as u32);
        let code = RegQueryValueExW(
            handle,
            value.as_ptr(),
            null(),
            &mut kind,
            (&raw mut data).cast(),
            &mut size,
        );
        RegCloseKey(handle);
        // 键存在但没有写 DumpType：系统默认迷你转储（1）。
        Ok(Some(if code == ERROR_SUCCESS && kind == REG_DWORD {
            data
        } else {
            1
        }))
    }
}

/// HKLM 上 WER LocalDumps 的根键。
const WER_KEY: &str = r"SOFTWARE\Microsoft\Windows\Windows Error Reporting";

/// 本机 HKLM 上全局的 LocalDumps 键（存在时返回其 DumpType）。只读。沙箱的 D 判定用（规范第 3.6 节）。
pub fn local_dumps_global() -> io::Result<Option<u32>> {
    read_dump_type(HKEY_LOCAL_MACHINE, &format!(r"{WER_KEY}\LocalDumps"))
}

/// 本机 HKLM 上针对可执行文件名 `exe`（不含路径）的 LocalDumps 子键（存在时返回其 DumpType）。只读。
pub fn local_dumps_for(exe: &str) -> io::Result<Option<u32>> {
    read_dump_type(HKEY_LOCAL_MACHINE, &format!(r"{WER_KEY}\LocalDumps\{exe}"))
}

/// 读取 `<root>\<base>\LocalDumps[\<exe>]` 的 DumpType。默认 root 为 HKLM。
///
/// 全局配置与针对本程序的配置并存时，后者优先（系统也是这样处理的）。只读，不写注册表。
pub fn local_dumps_in(root: HKEY, base: &str, exe: &str) -> io::Result<Option<LocalDumpsConfig>> {
    let global = read_dump_type(root, &format!(r"{base}\LocalDumps"))?;
    let per_app = read_dump_type(root, &format!(r"{base}\LocalDumps\{exe}"))?;
    Ok(match (global, per_app) {
        (None, None) => None,
        (_, Some(dump_type)) => Some(LocalDumpsConfig {
            dump_type,
            per_app: true,
        }),
        (Some(dump_type), None) => Some(LocalDumpsConfig {
            dump_type,
            per_app: false,
        }),
    })
}

/// 本机 HKLM 上的 LocalDumps 配置。
pub fn local_dumps(exe: &str) -> io::Result<Option<LocalDumpsConfig>> {
    local_dumps_in(HKEY_LOCAL_MACHINE, WER_KEY, exe)
}

/// 当前可执行文件名对应的 LocalDumps 配置评估。读取失败（无权限等）时不报告，避免误报。
pub fn check_local_dumps() -> Vec<Finding> {
    let exe = std::env::current_exe().ok().and_then(|path| {
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
    });
    let Some(exe) = exe else {
        return Vec::new();
    };
    match local_dumps(&exe) {
        Ok(found) => crate::eval::evaluate_local_dumps(found),
        Err(_) => Vec::new(),
    }
}

// ---------- 进程加固 ----------

/// 串行化本 crate 对进程级未处理异常过滤器的读写：读回过滤器只能“取出再放回”，
/// 两个线程同时读回会互相把对方放回的过滤器当成“当前值”，最终把过滤器清空。
static FILTER_LOCK: Mutex<()> = Mutex::new(());

fn lock_filter() -> MutexGuard<'static, ()> {
    FILTER_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// 未处理异常过滤器：直接以异常码结束进程，不进入 WER，因此不产生含进程内存的转储。
/// 过滤器里不分配内存、不写日志，避免二次崩溃与明文外泄。
unsafe extern "system" fn terminate_filter(info: *const EXCEPTION_POINTERS) -> i32 {
    // SAFETY: 系统保证 info 指向有效的 EXCEPTION_POINTERS；空指针时退回通用失败码（STATUS_STACK_BUFFER_OVERRUN）。
    unsafe {
        let code = if info.is_null() || (*info).ExceptionRecord.is_null() {
            0xC000_0409u32
        } else {
            (*(*info).ExceptionRecord).ExceptionCode as u32
        };
        TerminateProcess(GetCurrentProcess(), code);
    }
    EXCEPTION_EXECUTE_HANDLER
}

/// 按级别应用加固。`Full` 是生产用法，其余级别只用于崩溃实验里隔离各措施的效果。
pub fn harden(level: Level) -> Vec<Step> {
    let mut steps = Vec::new();
    // SAFETY: 都是进程级、无指针参数的系统调用；过滤器是本文件内的 extern "system" 函数。
    unsafe {
        // 任何级别都先关掉 WER 界面，避免实验和无人值守运行时弹窗卡住进程。
        let mut flags = 0u32;
        let base = if WerGetFlags(GetCurrentProcess(), &mut flags) >= 0 {
            flags
        } else {
            0
        };
        let wer_flags = match level {
            Level::Baseline | Level::ErrorMode | Level::Filter => base | WER_FAULT_REPORTING_NO_UI,
            Level::Full => {
                base | WER_FAULT_REPORTING_FLAG_NOHEAP
                    | WER_FAULT_REPORTING_NO_UI
                    | WER_FAULT_REPORTING_DISABLE_SNAPSHOT_CRASH
                    | WER_FAULT_REPORTING_DISABLE_SNAPSHOT_HANG
            }
        };
        let hresult = WerSetFlags(wer_flags);
        steps.push(Step {
            name: "wer_flags",
            ok: hresult >= 0,
            detail: format!("WerSetFlags(0x{wer_flags:X}) -> 0x{:08X}", hresult as u32),
        });

        if !matches!(level, Level::ErrorMode | Level::Full) {
            // 仅实验用：把继承来的错误模式重置为系统默认，代表“从资源管理器 / cmd 直接启动”的情形。
            SetErrorMode(0);
        }
        if matches!(level, Level::ErrorMode | Level::Full) {
            let previous = GetErrorMode();
            let mode =
                previous | SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX;
            SetErrorMode(mode);
            let now = GetErrorMode();
            steps.push(Step {
                name: "error_mode",
                ok: now & SEM_NOGPFAULTERRORBOX != 0,
                detail: format!("SetErrorMode 0x{previous:X} -> 0x{now:X}"),
            });
        }
        if matches!(level, Level::Filter | Level::Full) {
            let _guard = lock_filter();
            let previous = SetUnhandledExceptionFilter(Some(terminate_filter));
            steps.push(Step {
                name: "unhandled_filter",
                ok: true,
                detail: if previous.is_some() {
                    "已替换原有过滤器".into()
                } else {
                    "已安装（此前无过滤器）".into()
                },
            });
        }
    }
    steps
}

/// 当前进程的加固状态快照。
pub fn hardening_state() -> WindowsHardeningState {
    // SAFETY: 进程级系统调用；过滤器检查采用“取出再放回”（有锁串行化），只在读回的瞬间清空过滤器，
    // 期间若别的线程恰好崩溃会落到系统默认处理，窗口只有两次系统调用。
    unsafe {
        let mut flags = 0u32;
        let wer_flags = if WerGetFlags(GetCurrentProcess(), &mut flags) >= 0 {
            Some(flags)
        } else {
            None
        };
        let current = {
            let _guard = lock_filter();
            let current = SetUnhandledExceptionFilter(None);
            SetUnhandledExceptionFilter(current);
            current
        };
        let ours: unsafe extern "system" fn(*const EXCEPTION_POINTERS) -> i32 = terminate_filter;
        WindowsHardeningState {
            error_mode: GetErrorMode(),
            wer_flags,
            own_filter_installed: current.map(|filter| filter as usize) == Some(ours as usize),
        }
    }
}

/// 读回当前进程的加固状态，缺什么就报什么（供 `doctor` 与测试使用）。
pub fn verify() -> Vec<Finding> {
    crate::eval::evaluate_windows_hardening(&hardening_state())
}

/// 制造崩溃与观察 WER 的辅助函数，只供崩溃探针与崩溃矩阵使用（ADR-0026 第 7 条 c）。
#[cfg(feature = "crash-probe")]
pub mod probe {
    use std::collections::HashSet;
    use std::ptr::{null, null_mut};

    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::Debug::{GetErrorMode, RaiseFailFastException};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };

    unsafe extern "C" {
        fn abort() -> !;
    }

    /// 向空指针写入：访问冲突 0xC0000005。
    pub fn access_violation() -> ! {
        // SAFETY: 故意制造崩溃。
        unsafe { null_mut::<u8>().write_volatile(1) };
        std::process::abort()
    }

    /// 快速失败：RaiseFailFastException，退出码 0xC0000602。
    pub fn fast_fail() -> ! {
        // SAFETY: 故意终止进程。
        unsafe { RaiseFailFastException(null(), null(), 0) };
        std::process::abort()
    }

    /// C 运行库的 `abort()`。
    pub fn crt_abort() -> ! {
        // SAFETY: 故意终止进程。
        unsafe { abort() }
    }

    /// 从父进程继承来的（或本进程设置过的）错误模式。
    pub fn error_mode() -> u32 {
        // SAFETY: 只读进程级状态。
        unsafe { GetErrorMode() }
    }

    /// 当前所有 WerFault.exe / WerFaultSecure.exe 的 PID。
    pub fn wer_fault_pids() -> HashSet<u32> {
        wer_fault_processes()
            .into_iter()
            .map(|(pid, _)| pid)
            .collect()
    }

    /// 当前所有 WerFault.exe / WerFaultSecure.exe：（PID，父进程 PID）。对照组的诊断用它高频轮询，
    /// 看有没有父进程是探针、活得很短的 WerFault（规范第 16.3 节）。
    pub fn wer_fault_processes() -> Vec<(u32, u32)> {
        let mut found = Vec::new();
        // SAFETY: 标准的 ToolHelp 进程枚举；快照句柄用后关闭。
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snapshot == INVALID_HANDLE_VALUE {
                return found;
            }
            let mut entry: PROCESSENTRY32W = std::mem::zeroed();
            entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
            let mut more = Process32FirstW(snapshot, &mut entry) != 0;
            while more {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|&unit| unit == 0)
                    .unwrap_or(entry.szExeFile.len());
                let name = String::from_utf16_lossy(&entry.szExeFile[..len]).to_lowercase();
                if name == "werfault.exe" || name == "werfaultsecure.exe" {
                    found.push((entry.th32ProcessID, entry.th32ParentProcessID));
                }
                more = Process32NextW(snapshot, &mut entry) != 0;
            }
            CloseHandle(snapshot);
        }
        found
    }
}

// ---------- 源文件访问（ADR-0032，设计 6.3） ----------

/// 全部共享方式：读取别人正在写的文件不能因为共享冲突失败，也不能挡住别人写入或删除。
const SHARE_ALL: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;

/// 绝对化并转成 `\\?\` 形式（UNC 为 `\\?\UNC\…`）。
///
/// 带前缀的路径不再经过系统的名称规整：保留设备名（`CON`、`NUL`）与末尾的点或空格都是普通文件名，
/// 也没有 260 字符的限制。已是 `\\?\` 形式的路径不再改写（`std::path::absolute` 对它原样返回）。
/// 注意：对**不带前缀**的路径，绝对化本身会把 `CON` 改写成 `\\.\CON`、把 `file.` 改成 `file`，
/// 所以用户给的根路径必须先经 `source::validate_root_text` 校验，再进入这里；遍历产生的子路径都在
/// 规范根（已带前缀）之下，不受影响。含 NUL 的路径拒绝。
pub(crate) fn verbatim_path(path: &Path) -> io::Result<PathBuf> {
    reject_nul(path)?;
    let absolute = std::path::absolute(path)?;
    let units = to_verbatim(absolute.as_os_str().encode_wide().collect());
    Ok(PathBuf::from(OsString::from_wide(&units)))
}

/// 命名管道是设备或 SMB 的专用共享，不能当作项目锁文件打开。
pub fn is_named_pipe_path(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    match path.components().next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::DeviceNS(name)
            | Prefix::Verbatim(name)
            | Prefix::UNC(_, name)
            | Prefix::VerbatimUNC(_, name) => name.eq_ignore_ascii_case("pipe"),
            _ => false,
        },
        _ => false,
    }
}

/// 打开锁文件本身，路径在检查后被换成重解析点时也不跟随。
pub fn open_lock_file(path: &Path, write: bool) -> io::Result<File> {
    std::fs::OpenOptions::new()
        .read(!write)
        .write(write)
        .create(write)
        .truncate(false)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
}

/// 包括符号链接和其他重解析点在内，锁文件只接受普通磁盘文件。
pub fn is_regular_lock_metadata(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.is_file() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
}

/// 只读打开文件内容（路径须是 `verbatim_path` 的结果）。只请求读权限，共享读、写、删除。
///
/// `open_reparse_point` 为真时带 `FILE_FLAG_OPEN_REPARSE_POINT`：路径若在打开前被换成符号链接或联接点，
/// 得到的是链接本身而不是目标，由调用者在句柄上复核后拒绝。已知的透明重解析文件（已在本地的云文件、
/// WOF 压缩、重复数据删除）必须传 `false`，否则读到的是存根。
pub fn open_for_read(path: &Path, open_reparse_point: bool) -> io::Result<File> {
    let mut flags = FILE_FLAG_SEQUENTIAL_SCAN;
    if open_reparse_point {
        flags |= FILE_FLAG_OPEN_REPARSE_POINT;
    }
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(SHARE_ALL)
        .custom_flags(flags)
        .open(path)
}

/// 只请求 `FILE_READ_ATTRIBUTES` 权限打开文件或目录，且不跟随重解析点：读取标签与标识用，
/// 不触发云文件下载（没有数据访问权限）。
pub fn open_attributes(path: &Path) -> io::Result<File> {
    std::fs::OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(SHARE_ALL)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
}

/// 只读打开 NTFS 备用数据流（路径形如 `\\?\C:\a.txt:Zone.Identifier`），不跟随重解析点。
pub fn open_stream_for_read(path: &Path) -> io::Result<File> {
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(SHARE_ALL)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
}

/// 按句柄枚举数据流（ADR-0036 D67；`crate::source::alternate_streams_of` 的 Windows 实现）：
/// `GetFileInformationByHandleEx(FileStreamInfo)` 的原始缓冲，由 `source::parse_stream_info` 解析（纯函数，所有平台可测）。
///
/// 基于**已经安全打开并复核过的句柄**，所以枚举到的就是打开的那个文件的流，打开与枚举之间没有按路径再查一次的窗口。
/// - 没有任何流（`ERROR_HANDLE_EOF`）返回空缓冲；
/// - 文件系统或过滤驱动不支持按句柄查询（`ERROR_INVALID_PARAMETER`、`ERROR_NOT_SUPPORTED`、`ERROR_INVALID_FUNCTION`，
///   如 FAT、部分网络文件系统）返回 `Ok(None)`，调用方退回按路径的 [`find_streams`]；
/// - 缓冲从 16 KiB 起按 `ERROR_MORE_DATA` 翻倍，至多 `max_bytes`，仍不够返回 `InvalidData`（流的个数异常地多）。
pub fn stream_info(file: &File, max_bytes: usize) -> io::Result<Option<Vec<u8>>> {
    use windows_sys::Win32::Foundation::{
        ERROR_HANDLE_EOF, ERROR_INSUFFICIENT_BUFFER, ERROR_INVALID_FUNCTION,
        ERROR_INVALID_PARAMETER, ERROR_MORE_DATA, ERROR_NOT_SUPPORTED, GetLastError,
    };
    use windows_sys::Win32::Storage::FileSystem::FileStreamInfo;
    let handle = file.as_raw_handle();
    let mut words = 16 * 1024 / size_of::<u64>();
    loop {
        // 按 8 字节对齐（FILE_STREAM_INFO 含 64 位字段）；清零，解析只沿 NextEntryOffset 走、并按缓冲长度设界。
        let mut buffer = vec![0u64; words];
        let bytes = buffer.len() * size_of::<u64>();
        // SAFETY: handle 在 file 存活期间有效；buffer 的字节数与传入的长度一致，函数只在其中写入。
        let ok = unsafe {
            GetFileInformationByHandleEx(
                handle,
                FileStreamInfo,
                buffer.as_mut_ptr().cast(),
                u32::try_from(bytes).unwrap_or(u32::MAX),
            )
        };
        if ok != 0 {
            let mut out = Vec::with_capacity(bytes);
            for word in &buffer {
                out.extend_from_slice(&word.to_ne_bytes());
            }
            return Ok(Some(out));
        }
        // SAFETY: 只读取本线程的最后错误码。
        let code = unsafe { GetLastError() };
        match code {
            ERROR_HANDLE_EOF => return Ok(Some(Vec::new())),
            ERROR_MORE_DATA | ERROR_INSUFFICIENT_BUFFER if bytes < max_bytes => {
                words = words.saturating_mul(2);
            }
            ERROR_MORE_DATA | ERROR_INSUFFICIENT_BUFFER => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "数据流的个数超出上限",
                ));
            }
            ERROR_INVALID_PARAMETER | ERROR_NOT_SUPPORTED | ERROR_INVALID_FUNCTION => {
                return Ok(None);
            }
            other => return Err(win32(other)),
        }
    }
}

/// 按路径枚举数据流（`FindFirstStreamW` / `FindNextStreamW`，`FindStreamInfoStandard`）：[`stream_info`] 不可用时的退路，
/// 也是 `crate::source::alternate_streams` 的实现。返回每条流的原始名称（UTF-16，形如 `:名称:$DATA`）与大小。
///
/// 路径须是 `verbatim_path` 的结果。按路径查询与之前打开的句柄之间有窗口（路径可能已被换掉），所以调用方在打开每条流之后
/// 还要核对它与宿主文件是同一个文件（`source::open_alternate_stream_checked`）。没有流、卷不支持备用数据流
/// （`ERROR_HANDLE_EOF`、`ERROR_INVALID_PARAMETER`、`ERROR_NOT_SUPPORTED`）返回空列表；最多收 `max_entries` 条，
/// 超出返回 `InvalidData`。
pub fn find_streams(path: &Path, max_entries: usize) -> io::Result<Vec<(Vec<u16>, u64)>> {
    use windows_sys::Win32::Foundation::{
        ERROR_HANDLE_EOF, ERROR_INVALID_FUNCTION, ERROR_INVALID_PARAMETER, ERROR_NOT_SUPPORTED,
        GetLastError,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FindClose, FindFirstStreamW, FindNextStreamW, FindStreamInfoStandard,
        WIN32_FIND_STREAM_DATA,
    };
    /// 查找句柄，丢弃时关闭。
    struct FindGuard(HANDLE);
    impl Drop for FindGuard {
        fn drop(&mut self) {
            // SAFETY: 句柄来自 FindFirstStreamW 且只关闭一次。
            unsafe {
                FindClose(self.0);
            }
        }
    }
    fn entry(data: &WIN32_FIND_STREAM_DATA) -> (Vec<u16>, u64) {
        let end = data
            .cStreamName
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(data.cStreamName.len());
        (
            data.cStreamName[..end].to_vec(),
            u64::try_from(data.StreamSize).unwrap_or(0),
        )
    }
    let units = wide(path)?;
    let mut data = WIN32_FIND_STREAM_DATA::default();
    // SAFETY: units 以 NUL 结尾；data 是本函数的栈变量，类型与 FindStreamInfoStandard 要求的结构一致。
    let handle = unsafe {
        FindFirstStreamW(
            units.as_ptr(),
            FindStreamInfoStandard,
            (&raw mut data).cast(),
            0,
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        // SAFETY: 只读取本线程的最后错误码。
        let code = unsafe { GetLastError() };
        return match code {
            ERROR_HANDLE_EOF
            | ERROR_INVALID_PARAMETER
            | ERROR_NOT_SUPPORTED
            | ERROR_INVALID_FUNCTION => Ok(Vec::new()),
            other => Err(win32(other)),
        };
    }
    let guard = FindGuard(handle);
    let mut found = vec![entry(&data)];
    loop {
        // SAFETY: guard.0 是有效的查找句柄；data 同上。
        if unsafe { FindNextStreamW(guard.0, (&raw mut data).cast()) } == 0 {
            // SAFETY: 只读取本线程的最后错误码。
            let code = unsafe { GetLastError() };
            if code == ERROR_HANDLE_EOF {
                return Ok(found);
            }
            return Err(win32(code));
        }
        if found.len() >= max_entries {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "数据流的个数超出上限",
            ));
        }
        found.push(entry(&data));
    }
}

/// 文件标识：优先用 `FileIdInfo`（卷序列号 64 位、文件 ID 128 位，ReFS 上 64 位索引不唯一），
/// 不支持时退回 `GetFileInformationByHandle`（卷序列号 32 位、索引 64 位）。硬链接得到相同的标识。
pub fn file_identity(file: &File) -> io::Result<FileId> {
    let handle = file.as_raw_handle();
    // SAFETY: handle 在 file 存活期间有效；两个输出结构都是本函数的栈变量，大小参数与结构一致。
    unsafe {
        let mut info = FILE_ID_INFO::default();
        if GetFileInformationByHandleEx(
            handle,
            FileIdInfo,
            (&raw mut info).cast(),
            size_of::<FILE_ID_INFO>() as u32,
        ) != 0
        {
            return Ok(FileId::new(
                info.VolumeSerialNumber,
                u128::from_le_bytes(info.FileId.Identifier),
            ));
        }
        let mut basic: BY_HANDLE_FILE_INFORMATION = std::mem::zeroed();
        if GetFileInformationByHandle(handle, &mut basic) == 0 {
            return Err(last_error());
        }
        let index = (u64::from(basic.nFileIndexHigh) << 32) | u64::from(basic.nFileIndexLow);
        Ok(FileId::new(
            u64::from(basic.dwVolumeSerialNumber),
            u128::from(index),
        ))
    }
}

/// 句柄是否是磁盘文件（排除管道、字符设备等）。
pub fn file_type_is_disk(file: &File) -> bool {
    // SAFETY: handle 在 file 存活期间有效；GetFileType 只读。
    unsafe { GetFileType(file.as_raw_handle()) == FILE_TYPE_DISK }
}

/// 句柄的文件属性与重解析标签（无重解析点时标签为 0）。
pub fn attribute_tag(file: &File) -> io::Result<(u32, u32)> {
    let mut info = FILE_ATTRIBUTE_TAG_INFO::default();
    // SAFETY: handle 在 file 存活期间有效；输出结构是栈变量，大小参数与结构一致。
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileAttributeTagInfo,
            (&raw mut info).cast(),
            size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
        )
    };
    if ok == 0 {
        return Err(last_error());
    }
    Ok((info.FileAttributes, info.ReparseTag))
}

/// 路径自身（不跟随）的重解析标签；不是重解析点返回 `None`。
/// 只请求读属性权限、带 `OPEN_REPARSE_POINT`：云占位文件上也不会触发下载。路径须是 `verbatim_path` 的结果。
pub fn reparse_tag(path: &Path) -> io::Result<Option<u32>> {
    let file = open_attributes(path)?;
    let (attributes, tag) = attribute_tag(&file)?;
    Ok((attributes & crate::source::attr::REPARSE_POINT != 0).then_some(tag))
}

/// 句柄的最终路径（`GetFinalPathNameByHandleW`，规范化名称、DOS 卷名）：已解析全部链接与联接点，
/// 形如 `\\?\C:\dir\file` 或 `\\?\UNC\server\share\file`。
pub fn final_path(file: &File) -> io::Result<OsString> {
    let handle = file.as_raw_handle();
    let mut buffer = vec![0u16; 1024];
    // 最多按系统报告的长度重试两次：路径在两次调用之间变长是极端情形。
    for _ in 0..3 {
        // SAFETY: buffer 长度与传入的字符数一致；返回值小于长度时是不含结尾 NUL 的字符数。
        let written = unsafe {
            GetFinalPathNameByHandleW(
                handle,
                buffer.as_mut_ptr(),
                buffer.len() as u32,
                FILE_NAME_NORMALIZED | VOLUME_NAME_DOS,
            )
        } as usize;
        if written == 0 {
            return Err(last_error());
        }
        if written < buffer.len() {
            return Ok(OsString::from_wide(&buffer[..written]));
        }
        buffer.resize(written + 1, 0);
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidData,
        "最终路径在读取期间持续变长",
    ))
}

/// 路径所在卷对当前用户的可用字节数（计入配额）。路径是文件时退回它的上级目录。
pub fn free_space(path: &Path) -> io::Result<u64> {
    fn at(directory: &Path) -> io::Result<u64> {
        // 必须以反斜杠结尾（UNC 路径的要求，本地目录也接受）。
        let mut units: Vec<u16> = directory.as_os_str().encode_wide().collect();
        if units.last() != Some(&u16::from(b'\\')) {
            units.push(u16::from(b'\\'));
        }
        units.push(0);
        let mut available = 0u64;
        // SAFETY: units 以 NUL 结尾；两个可空的输出参数传空指针。
        let ok =
            unsafe { GetDiskFreeSpaceExW(units.as_ptr(), &mut available, null_mut(), null_mut()) };
        if ok == 0 {
            return Err(last_error());
        }
        Ok(available)
    }
    let native = verbatim_path(path)?;
    match at(&native) {
        Ok(bytes) => Ok(bytes),
        Err(first) => match native.parent() {
            Some(parent) => at(parent).map_err(|_| first),
            None => Err(first),
        },
    }
}

// ---------- 剪贴板 ----------

struct ClipboardGuard;

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        // SAFETY: 只在 OpenClipboard 成功之后构造；关闭一次。
        unsafe { CloseClipboard() };
    }
}

/// 读取剪贴板的 `CF_UNICODETEXT`，返回第一个 NUL 之前的 UTF-16 单元（没有结尾 NUL 时到 `GlobalSize` 为止）。
///
/// 被别的进程占用时（`ERROR_ACCESS_DENIED`）每 20 ms 重试，最多 10 次（总计不超过约 200 ms），仍失败返回
/// [`ClipboardError::Busy`]。扫描严格以 `GlobalSize` 为界，且至多 `CLIPBOARD_MAX_BYTES + 1` 个单元，
/// 超过上限返回 [`ClipboardError::TooLarge`]。结果放在 `Zeroizing` 里，句柄内存只读、不修改。
pub fn read_clipboard_utf16() -> Result<Zeroizing<Vec<u16>>, ClipboardError> {
    let mut opened = false;
    let mut denied = false;
    for attempt in 0..CLIPBOARD_OPEN_RETRIES {
        // SAFETY: 空窗口句柄表示与当前任务关联，只读剪贴板不需要窗口。
        if unsafe { OpenClipboard(null_mut()) } != 0 {
            opened = true;
            break;
        }
        denied = last_error().raw_os_error() == Some(5);
        if attempt + 1 < CLIPBOARD_OPEN_RETRIES {
            std::thread::sleep(CLIPBOARD_RETRY_DELAY);
        }
    }
    if !opened {
        return Err(if denied {
            ClipboardError::Busy
        } else {
            ClipboardError::Unavailable
        });
    }
    let _guard = ClipboardGuard;
    let format = u32::from(CF_UNICODETEXT);
    // SAFETY: 剪贴板已由本线程打开；句柄归剪贴板所有，不释放、不修改，只在锁定期间读取。
    unsafe {
        if IsClipboardFormatAvailable(format) == 0 {
            return Err(ClipboardError::NoText);
        }
        let handle = GetClipboardData(format);
        if handle.is_null() {
            return Err(ClipboardError::Failed);
        }
        let available = GlobalSize(handle) / size_of::<u16>();
        if available == 0 {
            return Err(ClipboardError::NoText);
        }
        let pointer = GlobalLock(handle).cast::<u16>();
        if pointer.is_null() {
            return Err(ClipboardError::Failed);
        }
        // GlobalLock 的内存对齐到至少 8 字节；只读取分配范围内、不超过上限的单元。
        let scan = available.min(CLIPBOARD_MAX_BYTES + 1);
        let units = std::slice::from_raw_parts(pointer, scan);
        let result = match units.iter().position(|&unit| unit == 0) {
            Some(end) => Ok(Zeroizing::new(units[..end].to_vec())),
            None if available > scan => Err(ClipboardError::TooLarge),
            None => Ok(Zeroizing::new(units.to_vec())),
        };
        GlobalUnlock(handle);
        result
    }
}

// ---------- 子进程峰值内存 ----------

/// 子进程的峰值工作集字节数（`Child` 的句柄带 `PROCESS_QUERY_INFORMATION | PROCESS_VM_READ`）。
/// 进程已退出但 `Child` 仍然持有句柄时也能读到退出时的数值。
pub fn process_peak_working_set(child: &std::process::Child) -> io::Result<u64> {
    let process: RawHandle = child.as_raw_handle();
    let mut counters = PROCESS_MEMORY_COUNTERS {
        cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        ..Default::default()
    };
    // SAFETY: counters 是栈上的有效结构，cb 与其大小一致。
    let ok = unsafe { GetProcessMemoryInfo(process, &mut counters, counters.cb) };
    if ok == 0 {
        return Err(last_error());
    }
    Ok(counters.PeakWorkingSetSize as u64)
}

/// 物理内存的总量与可用量（字节；`GlobalMemoryStatusEx`，LLM-008）。失败为 `None`。
pub fn memory_status() -> Option<(u64, u64)> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY：MEMORYSTATUSEX 是纯数据结构，全零是合法的初始值；按要求先填 dwLength。
    let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    status.dwLength = u32::try_from(std::mem::size_of::<MEMORYSTATUSEX>()).ok()?;
    // SAFETY：传入的指针指向本函数栈上已初始化、dwLength 正确的结构。
    let ok = unsafe { GlobalMemoryStatusEx(&mut status) };
    if ok == 0 {
        return None;
    }
    Some((status.ullTotalPhys, status.ullAvailPhys))
}

#[cfg(test)]
mod tests {
    use std::os::windows::ffi::OsStringExt;

    use super::*;
    use crate::eval;

    /// 真实的处理函数：装上后，第一次 Ctrl-C 只置标志、返回“已处理”，进程不退出；关窗口等事件不处理。
    /// 不经 `GenerateConsoleCtrlEvent` 发真事件：它会发给同一控制台上的所有进程（含运行测试的 cargo）。
    /// 只调用一次 Ctrl-C：第二次会按设计结束测试进程；本进程里也没有别的测试碰进程级的中断状态。
    // REQ: NFR-005
    #[test]
    fn nfr_006_named_pipe_paths_are_not_lock_files() {
        for path in [
            r"\\.\pipe\project.db.upgrade.lock",
            r"\\?\PIPE\project.db.upgrade.lock",
            r"\\server\pipe\project.db.upgrade.lock",
            r"\\?\UNC\server\pipe\project.db.upgrade.lock",
        ] {
            assert!(is_named_pipe_path(Path::new(path)), "{path}");
        }
        assert!(!is_named_pipe_path(Path::new(
            r"\\server\projects\pipe\project.db.upgrade.lock"
        )));
    }

    #[test]
    fn nfr_005_the_console_handler_sets_the_flag_on_the_first_ctrl_c_without_exiting() {
        use windows_sys::Win32::System::Console::{CTRL_C_EVENT, CTRL_CLOSE_EVENT};

        let interrupt = crate::interrupt::install().expect("安装处理函数");
        let again = crate::interrupt::install().expect("重复安装是幂等的");
        assert!(!interrupt.requested());
        // SAFETY: 直接调用处理函数，与系统的调用方式相同。
        assert_eq!(
            unsafe { console_ctrl_handler(CTRL_CLOSE_EVENT) },
            0,
            "关窗口不处理"
        );
        assert!(!interrupt.requested(), "没处理的事件不置标志");
        // SAFETY: 同上；第一次 Ctrl-C 不会结束进程。
        assert_eq!(
            unsafe { console_ctrl_handler(CTRL_C_EVENT) },
            1,
            "Ctrl-C 已处理"
        );
        assert!(interrupt.requested() && again.requested(), "同一个标志");
        assert_eq!(
            interrupt.exit_code(),
            Some(crate::interrupt::EXIT_CODE_INTERRUPT)
        );
    }

    // REQ: SEC-008
    #[test]
    fn sec_008_flag_constants_match_the_windows_headers() {
        assert_eq!(eval::SEM_FAILCRITICALERRORS, SEM_FAILCRITICALERRORS);
        assert_eq!(eval::SEM_NOGPFAULTERRORBOX, SEM_NOGPFAULTERRORBOX);
        assert_eq!(eval::SEM_NOOPENFILEERRORBOX, SEM_NOOPENFILEERRORBOX);
        assert_eq!(eval::WER_FLAG_NOHEAP, WER_FAULT_REPORTING_FLAG_NOHEAP);
    }

    // REQ: SEC-002
    #[test]
    fn sec_002_sddl_templates_use_owner_protected_dacl_and_full_control() {
        let sid = "S-1-5-21-1-2-3-1001";
        assert_eq!(
            dir_sddl(sid, true),
            "O:S-1-5-21-1-2-3-1001D:P(A;OICI;FA;;;S-1-5-21-1-2-3-1001)"
        );
        assert_eq!(dir_sddl(sid, false), "D:P(A;OICI;FA;;;S-1-5-21-1-2-3-1001)");
        assert_eq!(
            file_sddl(sid, true),
            "O:S-1-5-21-1-2-3-1001D:P(A;;FA;;;S-1-5-21-1-2-3-1001)"
        );
    }

    fn verbatim_of(text: &str) -> String {
        String::from_utf16_lossy(&to_verbatim(text.encode_utf16().collect()))
    }

    // REQ: SEC-002
    #[test]
    fn sec_002_long_path_prefix_covers_drive_and_unc_paths_and_keeps_special_forms() {
        assert_eq!(
            verbatim_of(r"C:\keys\master.key"),
            r"\\?\C:\keys\master.key"
        );
        assert_eq!(verbatim_of(r"d:\密钥 目录"), r"\\?\d:\密钥 目录");
        assert_eq!(
            verbatim_of(r"\\server\share\keys"),
            r"\\?\UNC\server\share\keys"
        );
        // 已经带前缀的（含设备路径）原样保留，不得重复加。
        assert_eq!(verbatim_of(r"\\?\C:\keys"), r"\\?\C:\keys");
        assert_eq!(
            verbatim_of(r"\\?\UNC\server\share"),
            r"\\?\UNC\server\share"
        );
        assert_eq!(verbatim_of(r"\\.\PIPE\x"), r"\\.\PIPE\x");
        // 不是绝对路径的原样返回（wide 会先绝对化，到不了这里）。
        assert_eq!(verbatim_of(r"keys\master.key"), r"keys\master.key");
        assert_eq!(verbatim_of(""), "");
    }

    #[test]
    fn sec_002_wide_makes_relative_paths_absolute_and_rejects_nul() {
        let units = wide(Path::new(r"keys\.\sub\..\master.key")).expect("相对路径");
        assert_eq!(units.last(), Some(&0), "以 NUL 结尾");
        let text = String::from_utf16_lossy(&units[..units.len() - 1]);
        assert!(text.starts_with(r"\\?\"), "{text}");
        assert!(
            text.ends_with(r"\keys\master.key"),
            "`.` 与 `..` 应已规整：{text}"
        );
        assert!(!text.contains(r"\.\") && !text.contains(r"\..\"), "{text}");

        let plain = wide_plain(Path::new(r"C:\keys")).expect("原样路径");
        assert_eq!(
            String::from_utf16_lossy(&plain[..plain.len() - 1]),
            r"C:\keys"
        );

        let with_nul = std::ffi::OsString::from_wide(&[u16::from(b'a'), 0, u16::from(b'b')]);
        assert!(wide(Path::new(&with_nul)).is_err());
        assert!(wide_plain(Path::new(&with_nul)).is_err());
    }

    // REQ: SEC-002
    #[test]
    fn sec_002_canonical_sid_string_resolves_sddl_aliases_and_keeps_full_sids() {
        // 托管 CI 运行器以内置 Administrator 账户（RID 500）运行，SDDL 把它写成 LA：别名要能还原成完整 SID。
        let resolve = |text: &str| canonical_sid_string(text).expect(text);
        assert_eq!(resolve("WD"), "S-1-1-0");
        assert_eq!(resolve("BA"), "S-1-5-32-544");
        assert_eq!(resolve("BU"), "S-1-5-32-545");
        assert_eq!(resolve("SY"), "S-1-5-18");
        let local_admin = resolve("LA");
        assert!(
            local_admin.starts_with("S-1-5-21-") && local_admin.ends_with("-500"),
            "{local_admin}"
        );
        assert_eq!(resolve("S-1-5-21-1-2-3-1001"), "S-1-5-21-1-2-3-1001");
        let me = current_user_sid()
            .and_then(|sid| sid.to_sid_string())
            .expect("当前用户 SID");
        assert_eq!(resolve(&me), me);
        assert!(canonical_sid_string("not a sid").is_err());
        assert!(canonical_sid_string("WD\0").is_err());
    }

    #[test]
    fn sec_002_current_user_sid_looks_like_a_user_sid() {
        let sid = current_user_sid().and_then(|sid| sid.to_sid_string());
        assert!(
            matches!(&sid, Ok(text) if text.starts_with("S-1-5-")),
            "{sid:?}"
        );
    }

    // REQ: ING-002
    #[test]
    fn ing_002_source_constants_match_the_windows_headers() {
        use crate::source::{attr, reparse};
        use windows_sys::Win32::Storage::FileSystem as fs;
        use windows_sys::Win32::System::SystemServices as services;
        assert_eq!(attr::HIDDEN, fs::FILE_ATTRIBUTE_HIDDEN);
        assert_eq!(attr::SYSTEM, fs::FILE_ATTRIBUTE_SYSTEM);
        assert_eq!(attr::DIRECTORY, fs::FILE_ATTRIBUTE_DIRECTORY);
        assert_eq!(attr::REPARSE_POINT, fs::FILE_ATTRIBUTE_REPARSE_POINT);
        assert_eq!(attr::OFFLINE, fs::FILE_ATTRIBUTE_OFFLINE);
        assert_eq!(attr::RECALL_ON_OPEN, fs::FILE_ATTRIBUTE_RECALL_ON_OPEN);
        assert_eq!(
            attr::RECALL_ON_DATA_ACCESS,
            fs::FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
        );
        assert_eq!(reparse::SYMLINK, services::IO_REPARSE_TAG_SYMLINK);
        assert_eq!(reparse::MOUNT_POINT, services::IO_REPARSE_TAG_MOUNT_POINT);
        assert_eq!(reparse::APPEXECLINK, services::IO_REPARSE_TAG_APPEXECLINK);
        assert_eq!(reparse::CLOUD, services::IO_REPARSE_TAG_CLOUD);
        assert_eq!(reparse::CLOUD_MASK, services::IO_REPARSE_TAG_CLOUD_MASK);
        assert_eq!(reparse::WOF, services::IO_REPARSE_TAG_WOF);
        assert_eq!(reparse::DEDUP, services::IO_REPARSE_TAG_DEDUP);
        // IO_REPARSE_TAG_LX_SYMLINK 在 windows-sys 的 Wdk 里是 i32（-1610612707），按位重解释后与本模块一致。
        assert_eq!(reparse::LX_SYMLINK, 0xA000_001D_u32);
        assert_eq!(reparse::LX_SYMLINK as i32, -1_610_612_707);
        // 云文件的 16 个子类型全部归入云类
        for tag in [
            services::IO_REPARSE_TAG_CLOUD,
            services::IO_REPARSE_TAG_CLOUD_1,
            services::IO_REPARSE_TAG_CLOUD_2,
            services::IO_REPARSE_TAG_CLOUD_3,
            services::IO_REPARSE_TAG_CLOUD_4,
            services::IO_REPARSE_TAG_CLOUD_5,
            services::IO_REPARSE_TAG_CLOUD_6,
            services::IO_REPARSE_TAG_CLOUD_7,
            services::IO_REPARSE_TAG_CLOUD_8,
            services::IO_REPARSE_TAG_CLOUD_9,
            services::IO_REPARSE_TAG_CLOUD_A,
            services::IO_REPARSE_TAG_CLOUD_B,
            services::IO_REPARSE_TAG_CLOUD_C,
            services::IO_REPARSE_TAG_CLOUD_D,
            services::IO_REPARSE_TAG_CLOUD_E,
            services::IO_REPARSE_TAG_CLOUD_F,
        ] {
            assert_eq!(
                reparse::classify_tag(tag),
                reparse::TagClass::Cloud,
                "{tag:#x}"
            );
        }
        // 旧式 OneDrive、ProjFS、WCI、HSM、SIS 等占位类标签不放行
        for tag in [
            services::IO_REPARSE_TAG_ONEDRIVE,
            services::IO_REPARSE_TAG_PROJFS,
            services::IO_REPARSE_TAG_WCI,
            services::IO_REPARSE_TAG_WCI_1,
            services::IO_REPARSE_TAG_HSM,
            services::IO_REPARSE_TAG_HSM2,
            services::IO_REPARSE_TAG_SIS,
            services::IO_REPARSE_TAG_AF_UNIX,
            services::IO_REPARSE_TAG_NFS,
            services::IO_REPARSE_TAG_DFS,
        ] {
            assert_eq!(
                reparse::classify_tag(tag),
                reparse::TagClass::Unknown,
                "{tag:#x}"
            );
        }
        for tag in [
            services::IO_REPARSE_TAG_SYMLINK,
            services::IO_REPARSE_TAG_MOUNT_POINT,
            services::IO_REPARSE_TAG_GLOBAL_REPARSE,
            services::IO_REPARSE_TAG_WCI_LINK,
        ] {
            assert!(reparse::is_name_surrogate(tag), "{tag:#x}");
        }
    }

    // REQ: ING-002
    #[test]
    fn ing_002_verbatim_path_makes_paths_absolute_and_leaves_verbatim_forms_alone() {
        let verbatim = |text: &str| verbatim_path(Path::new(text)).expect(text);
        assert_eq!(verbatim(r"C:\a\.\b\..\c"), PathBuf::from(r"\\?\C:\a\c"));
        assert_eq!(verbatim(r"C:/a/b"), PathBuf::from(r"\\?\C:\a\b"));
        assert_eq!(
            verbatim(r"\\srv\share\a"),
            PathBuf::from(r"\\?\UNC\srv\share\a")
        );
        // 已带前缀的路径原样保留：保留设备名与末尾的点、空格是普通文件名
        for text in [
            r"\\?\C:\a\CON",
            r"\\?\C:\a\NUL.txt",
            r"\\?\C:\a\file.",
            r"\\?\C:\a\trailing ",
            r"\\?\UNC\srv\share\a",
        ] {
            assert_eq!(verbatim(text), PathBuf::from(text), "{text}");
        }
        let relative = verbatim(r"relative\file.txt");
        assert!(relative.to_string_lossy().starts_with(r"\\?\"));
        assert!(verbatim_path(Path::new("")).is_err());
        let with_nul = OsString::from_wide(&[u16::from(b'a'), 0]);
        assert!(verbatim_path(Path::new(&with_nul)).is_err());
    }

    // REQ: ING-002
    #[test]
    fn ing_002_handle_queries_report_identity_tag_and_final_path_of_an_ordinary_file() {
        let directory =
            std::env::temp_dir().join(format!("clairmap-win-handle-{}", std::process::id()));
        std::fs::create_dir_all(&directory).expect("建目录");
        // 临时目录可能是 8.3 短名形式（托管 CI 运行器上是 `C:\Users\RUNNER~1\…`），而最终路径总是长名：
        // 先解析成规范路径，与产品里导入根经 `source::resolve_root` 规范化之后再打开的做法一致。
        let directory = std::fs::canonicalize(&directory).expect("规范化目录");
        let file_path = directory.join("a.txt");
        std::fs::write(&file_path, b"x").expect("写文件");
        let native = verbatim_path(&file_path).expect("verbatim");

        let file = open_for_read(&native, true).expect("以读打开");
        assert!(file_type_is_disk(&file));
        let (attributes, tag) = attribute_tag(&file).expect("属性与标签");
        assert_eq!(attributes & crate::source::attr::REPARSE_POINT, 0);
        assert_eq!(tag, 0);
        let first = file_identity(&file).expect("标识");
        let again = file_identity(&open_attributes(&native).expect("读属性打开")).expect("标识");
        assert_eq!(first, again, "两种打开方式的标识一致");
        let found = final_path(&file).expect("最终路径");
        assert!(
            crate::source::final_path_matches(
                &found.encode_wide().collect::<Vec<_>>(),
                &native.as_os_str().encode_wide().collect::<Vec<_>>()
            ),
            "最终路径应与打开的路径相同"
        );
        assert_eq!(reparse_tag(&native).expect("读标签"), None);
        assert!(free_space(&native).expect("可用空间") > 0);
        // 只读：写入失败
        let mut writer: &File = &file;
        assert!(std::io::Write::write_all(&mut writer, b"y").is_err());
        drop(file);
        let _ = std::fs::remove_dir_all(&directory);
    }
}
