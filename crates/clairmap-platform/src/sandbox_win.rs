//! Windows 的沙箱启动、外部读回、WER 相关、worker 自施加与自检（W 轨道；ADR-0034 第 5.3、7.2 节，规范第 4.1–4.3 节）。
//!
//! 全部 `unsafe` 只在本文件（与 `win.rs`），对外经 [`crate::sandbox`] 门面给出安全接口。每处 `unsafe` 写明前置条件。
//!
//! # 启动（规范第 4.2、4.3 节）
//!
//! 1. 容器名 = 产品前缀 + 128 位随机数，`DeriveAppContainerSidFromAppContainerName` 派生容器 SID，**不建配置文件**；
//! 2. 运行时 capability SID：首选 `DeriveCapabilitySidsFromName`（运行时动态解析，Server 2016 没有导出），取不到时按公开算法
//!    手工推导（大写名的 UTF-16LE 的 SHA-256，小端切成 8 个 32 位整数），两条路线在测试里逐位比对；
//! 3. 核心令牌 → `CreateRestrictedToken`：限制 SID 为 Everyone 与 BUILTIN\Users；核心令牌里 Administrators 是启用状态时，
//!    同一次调用里把 Administrators（与 S-1-5-114）设为仅拒绝并 `DISABLE_MAX_PRIVILEGE`；
//! 4. ntdll 的 `NtCreateLowBoxToken`（动态解析，取不到即 W、N、S 缺失）从受限令牌建 lowbox 令牌：容器 SID，capability 只有运行时
//!    capability；收紧它的缺省 DACL（SYSTEM 全部、核心的用户只读，加固项 `proc_dacl` 的令牌一半，见 [`token_default_sddl`]）；
//! 5. 三根匿名管道；一个 worker 一个作业（关闭即杀、活动进程数 1、进程提交内存与 CPU 时间上限、未处理异常即终止、界面限制全开、
//!    完成端口），作业句柄不可继承；
//! 6. 进程属性：LPAC（`ALL_APPLICATION_PACKAGES_POLICY`）、作业列表、句柄白名单（只含三根管道端）、缓解策略（单值或双值）、
//!    子进程策略；
//! 7. `CreateProcessAsUserW`：`DETACHED_PROCESS`、调用方给定的 Unicode 环境块、`runtime` 工作目录、不带“缺省错误模式”标志，
//!    进程与主线程的安全描述符只给 SYSTEM。
//!
//! 管道端只在门面持有 [`crate::sandbox::spawn_guard`] 期间设为可继承，创建后立即关闭。
//!
//! # 读回
//!
//! 只用创建时拿到的进程、线程、作业句柄读（规范第 4.10 节）：令牌（AppContainer、容器 SID、capability、LPAC 标记、限制 SID、
//! 管理员组与特权）、作业（归属、各项限额、界面限制）、子进程策略、各项缓解策略、对象权限、错误模式。
//!
//! # worker 一侧
//!
//! AFD 网络自检（绕过 Winsock 直接向 `\Device\Afd\Endpoint` 要 TCP 端点）、卷根目录探测、以 `TerminateProcess` 作用于自身的
//! 保留退出码、全局分配器 [`crate::sandbox::confine::ReservedExitAlloc`]，以及句柄自检（只继承三根管道；门面尚未接线，见
//! [`confine_handle_self_check`]）。
#![allow(unsafe_code)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::ffi::{CStr, OsStr, OsString, c_void};
use std::fs::File;
use std::io;
use std::net::{SocketAddr, SocketAddrV4};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use windows_sys::Wdk::Foundation::OBJECT_ATTRIBUTES;
use windows_sys::Wdk::Storage::FileSystem::NtCreateFile;
use windows_sys::Wdk::System::SystemServices::RtlGetVersion;
use windows_sys::Wdk::System::Threading::{
    NtQueryInformationProcess, ProcessDefaultHardErrorMode, ProcessHandleInformation,
};
use windows_sys::Win32::Foundation::{
    FILETIME, HANDLE, HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE, LocalFree, SetHandleInformation,
    UNICODE_STRING, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::Security::Authorization::{
    BuildTrusteeWithSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, EXPLICIT_ACCESS_W,
    GRANT_ACCESS, GetNamedSecurityInfoW, GetSecurityInfo, SDDL_REVISION_1, SE_FILE_OBJECT,
    SE_KERNEL_OBJECT, SetEntriesInAclW, SetNamedSecurityInfoW,
};
use windows_sys::Win32::Security::Cryptography::{
    BCRYPT_SHA256_ALG_HANDLE, BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom, BCryptHash,
};
use windows_sys::Win32::Security::Isolation::DeriveAppContainerSidFromAppContainerName;
use windows_sys::Win32::Security::{
    ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, ACL_SIZE_INFORMATION, AclSizeInformation,
    CheckTokenMembership, CreateRestrictedToken, DACL_SECURITY_INFORMATION, DISABLE_MAX_PRIVILEGE,
    FreeSid, GetAce, GetAclInformation, GetLengthSid, GetSecurityDescriptorControl,
    GetSecurityDescriptorDacl, GetTokenInformation, IsValidSid, LUID_AND_ATTRIBUTES,
    PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES,
    SID_AND_ATTRIBUTES, SUB_CONTAINERS_AND_OBJECTS_INHERIT, SetTokenInformation,
    TOKEN_ADJUST_DEFAULT, TOKEN_ALL_ACCESS, TOKEN_ASSIGN_PRIMARY, TOKEN_DEFAULT_DACL,
    TOKEN_DUPLICATE, TOKEN_INFORMATION_CLASS, TOKEN_QUERY, TokenAppContainerSid, TokenCapabilities,
    TokenDefaultDacl, TokenGroups, TokenIsAppContainer, TokenPrivileges, TokenRestrictedSids,
    TokenSecurityAttributes, UNPROTECTED_DACL_SECURITY_INFORMATION,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    FindFirstVolumeW, FindNextVolumeW, FindVolumeClose, GetDriveTypeW, GetLogicalDriveStringsW,
    GetVolumeInformationW, GetVolumePathNameW, GetVolumePathNamesForVolumeNameW, OPEN_EXISTING,
};
use windows_sys::Win32::System::Diagnostics::Debug::{GetErrorMode, SetThreadErrorMode};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::ErrorReporting::{
    WerAddExcludedApplication, WerRemoveExcludedApplication,
};
use windows_sys::Win32::System::IO::{
    CancelIoEx, CreateIoCompletionPort, GetQueuedCompletionStatus, OVERLAPPED,
};
use windows_sys::Win32::System::JobObjects::{
    CreateJobObjectW, IsProcessInJob, JOBOBJECT_ASSOCIATE_COMPLETION_PORT,
    JOBOBJECT_BASIC_UI_RESTRICTIONS, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectAssociateCompletionPortInformation, JobObjectBasicUIRestrictions,
    JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject,
    TerminateJobObject,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY, REG_DWORD,
    REG_EXPAND_SZ, REG_SZ, RRF_RT_REG_DWORD, RegCloseKey, RegDeleteKeyW, RegGetValueW,
    RegOpenKeyExW, RegQueryInfoKeyW, RegQueryValueExW,
};
use windows_sys::Win32::System::SystemInformation::{GetSystemTimeAsFileTime, OSVERSIONINFOW};
use windows_sys::Win32::System::Threading::{
    CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, CreateEventW, CreateProcessAsUserW,
    DETACHED_PROCESS, DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT, ExitProcess,
    GetCurrentProcess, GetExitCodeProcess, GetProcessMitigationPolicy, GetProcessTimes,
    InitializeProcThreadAttributeList, IsWow64Process, OpenProcess, OpenProcessToken,
    PROC_THREAD_ATTRIBUTE_ALL_APPLICATION_PACKAGES_POLICY,
    PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
    PROC_THREAD_ATTRIBUTE_JOB_LIST, PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY, PROCESS_INFORMATION,
    PROCESS_MITIGATION_POLICY, ProcessASLRPolicy, ProcessChildProcessPolicy,
    ProcessControlFlowGuardPolicy, ProcessDynamicCodePolicy, ProcessExtensionPointDisablePolicy,
    ProcessFontDisablePolicy, ProcessImageLoadPolicy, ProcessStrictHandleCheckPolicy,
    ProcessSystemCallDisablePolicy, ProcessUserShadowStackPolicy, ResetEvent, STARTF_USESTDHANDLES,
    STARTUPINFOEXW, STARTUPINFOW, TerminateProcess, UpdateProcThreadAttribute, WaitForSingleObject,
};

use crate::sandbox::confine::{ConfineError, NetResult, RootAccess};
use crate::sandbox::{
    AeDebug, Capability, CapabilityProbe, ExitInfo, HardeningCheck, LaunchError, LaunchSpec,
    MachineDumpConfig, Mitigation, MitigationForm, Observed, Platform, Readback, RegisterOutcome,
    RuntimeDirStatus, VolumeRoot, WindowsProbe, WindowsReadback, WorkerPipes,
};

// ======================================================================
// 常量
// ======================================================================

/// 作业的界面限制：读写剪贴板、全局原子、用户句柄、系统参数、桌面、显示设置、退出系统（规范第 3.5 节，S 的必备项）。
/// 只用这 8 位（`0xFF`），不含较新系统才有的输入法一位。值定义在门面（核心判定等级时用同一个值核对读回）。
pub(crate) const JOB_UI_LIMITS_ALL: u32 = crate::sandbox::JOB_UI_LIMITS_ALL;

const JOB_LIMIT_PROCESS_TIME: u32 = 0x0000_0002;
const JOB_LIMIT_ACTIVE_PROCESS: u32 = 0x0000_0008;
const JOB_LIMIT_PROCESS_MEMORY: u32 = 0x0000_0100;
const JOB_LIMIT_DIE_ON_UNHANDLED_EXCEPTION: u32 = 0x0000_0400;
const JOB_LIMIT_BREAKAWAY_OK: u32 = 0x0000_0800;
const JOB_LIMIT_SILENT_BREAKAWAY_OK: u32 = 0x0000_1000;
const JOB_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x0000_2000;

/// 作业完成端口的消息号。
const JOB_MSG_END_OF_PROCESS_TIME: u32 = 2;
const JOB_MSG_PROCESS_MEMORY_LIMIT: u32 = 9;

/// `PROCESS_CREATION_ALL_APPLICATION_PACKAGES_OPT_OUT`：LPAC。
const ALL_APPLICATION_PACKAGES_OPT_OUT: u32 = 1;
/// `PROCESS_CREATION_CHILD_PROCESS_RESTRICTED`：禁止创建子进程。
const CHILD_PROCESS_RESTRICTED: u32 = 1;

/// 进程与主线程对象的安全描述符（规范第 3.6 节第二层，加固项 `proc_dacl`）：受保护、只给 SYSTEM。
const OBJECT_SDDL: &str = "D:P(A;;GA;;;SY)";

/// 核心强杀时的退出码（`killed_by_core` 才是判据，退出码本身只进诊断）。
const KILLED_EXIT_CODE: u32 = 1;

/// Windows 10 1703：缓解策略从这一版起可以传两个 64 位值（规范第 4.3 节）。
const FIRST_DOUBLE_FORM_BUILD: u32 = 15063;
/// 子进程策略的读回接口（`GetProcessMitigationPolicy` 的 `ProcessChildProcessPolicy`）从这个版本起才有
/// （Windows 10 1709）。更早的系统（Server 2016，14393）接受创建时的属性，但不认这个查询类别。
const FIRST_CHILD_POLICY_QUERY_BUILD: u32 = 16299;
/// Windows 10 2004：CET 影子栈的缓解策略位从这一版起存在。
const FIRST_CET_BUILD: u32 = 19041;

const SE_GROUP_ENABLED: u32 = 0x0000_0004;
/// 特权 `SeChangeNotifyPrivilege` 的固定 LUID。
const SE_CHANGE_NOTIFY_PRIVILEGE: u32 = 23;

const STATUS_PENDING: i32 = 0x0000_0103;
const STATUS_TIMEOUT: i32 = 0x0000_0102;
const STATUS_ACCESS_DENIED: i32 = 0xC000_0022_u32 as i32;
const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004_u32 as i32;
const STATUS_PROCEDURE_NOT_FOUND: i32 = 0xC000_007A_u32 as i32;
const OBJ_INHERIT: u32 = 0x0000_0002;
const OBJ_CASE_INSENSITIVE: u32 = 0x0000_0040;

const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_PATH_NOT_FOUND: u32 = 3;
const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_INVALID_DRIVE: u32 = 15;
const ERROR_NOT_READY: u32 = 21;
const ERROR_BAD_LENGTH: u32 = 24;
const ERROR_NOT_SUPPORTED: u32 = 50;
const ERROR_BAD_NETPATH: u32 = 53;
const ERROR_DEV_NOT_EXIST: u32 = 55;
const ERROR_BAD_NET_NAME: u32 = 67;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_INVALID_NAME: u32 = 123;
const ERROR_BAD_EXE_FORMAT: u32 = 193;
const ERROR_FILENAME_EXCED_RANGE: u32 = 206;
const ERROR_EXE_MACHINE_TYPE_MISMATCH: u32 = 216;
const ERROR_MORE_DATA: u32 = 234;
const ERROR_DIRECTORY: u32 = 267;
const ERROR_UNSUPPORTED_TYPE: u32 = 1630;
const ERROR_SUCCESS: u32 = 0;

const DRIVE_NO_ROOT_DIR: u32 = 1;
const DRIVE_REMOTE: u32 = 4;
const FILE_PERSISTENT_ACLS: u32 = 0x0000_0008;
const SEM_FAILCRITICALERRORS: u32 = 0x0001;

/// 文件与目录的访问位。
const FILE_LIST_DIRECTORY: u32 = 0x0000_0001;
const FILE_TRAVERSE: u32 = 0x0000_0020;
const FILE_GENERIC_READ: u32 = 0x0012_0089;
const FILE_GENERIC_EXECUTE: u32 = 0x0012_00A0;
const FILE_WRITE_BITS: u32 = 0x0000_0002 // 写数据 / 建文件
    | 0x0000_0004 // 追加 / 建子目录
    | 0x0000_0010 // 写扩展属性
    | 0x0000_0040 // 删子项
    | 0x0000_0100 // 写属性
    | 0x0001_0000 // DELETE
    | 0x0004_0000 // WRITE_DAC
    | 0x0008_0000; // WRITE_OWNER
const GENERIC_ALL: u32 = 0x1000_0000;
const GENERIC_EXECUTE: u32 = 0x2000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const GENERIC_READ: u32 = 0x8000_0000;
const INHERIT_ONLY_ACE: u8 = 0x08;
const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;
const ACCESS_DENIED_ACE_TYPE: u8 = 1;

const PROCESS_TERMINATE: u32 = 0x0001;
const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;

/// WER 排除登记的位置（只写当前用户，规范第 15.1 节）。
const WER_EXCLUDED_KEY: &str =
    r"Software\Microsoft\Windows\Windows Error Reporting\ExcludedApplications";
const AEDEBUG_64_KEY: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\AeDebug";
const AEDEBUG_32_KEY: &str = r"SOFTWARE\WOW6432Node\Microsoft\Windows NT\CurrentVersion\AeDebug";
const WER_POLICY_KEY: &str = r"SOFTWARE\Policies\Microsoft\Windows\Windows Error Reporting";

/// 进程创建的缓解策略位（winnt.h 的 `PROCESS_CREATION_MITIGATION_POLICY_*_ALWAYS_ON`）。
mod mit {
    pub(super) const FORCE_RELOCATE_IMAGES: u64 = 1 << 8;
    pub(super) const HEAP_TERMINATE: u64 = 1 << 12;
    pub(super) const BOTTOM_UP_ASLR: u64 = 1 << 16;
    pub(super) const HIGH_ENTROPY_ASLR: u64 = 1 << 20;
    pub(super) const STRICT_HANDLE_CHECKS: u64 = 1 << 24;
    pub(super) const WIN32K_SYSTEM_CALL_DISABLE: u64 = 1 << 28;
    pub(super) const EXTENSION_POINT_DISABLE: u64 = 1 << 32;
    pub(super) const PROHIBIT_DYNAMIC_CODE: u64 = 1 << 36;
    pub(super) const CONTROL_FLOW_GUARD: u64 = 1 << 40;
    pub(super) const BLOCK_NON_MICROSOFT_BINARIES: u64 = 1 << 44;
    pub(super) const FONT_DISABLE: u64 = 1 << 48;
    pub(super) const IMAGE_LOAD_NO_REMOTE: u64 = 1 << 52;
    pub(super) const IMAGE_LOAD_NO_LOW_LABEL: u64 = 1 << 56;
    /// 第二个 64 位值。
    pub(super) const CET_USER_SHADOW_STACKS: u64 = 1 << 28;
}

/// 一项缓解策略在两个 64 位值里的位（第二个值只有 CET）。
const fn mitigation_bits(mitigation: Mitigation) -> [u64; 2] {
    match mitigation {
        Mitigation::Win32k => [mit::WIN32K_SYSTEM_CALL_DISABLE, 0],
        Mitigation::DynamicCode => [mit::PROHIBIT_DYNAMIC_CODE, 0],
        Mitigation::StrictHandle => [mit::STRICT_HANDLE_CHECKS, 0],
        Mitigation::ExtensionPoint => [mit::EXTENSION_POINT_DISABLE, 0],
        Mitigation::Font => [mit::FONT_DISABLE, 0],
        Mitigation::ImageRemote => [mit::IMAGE_LOAD_NO_REMOTE, 0],
        Mitigation::ImageLowIl => [mit::IMAGE_LOAD_NO_LOW_LABEL, 0],
        Mitigation::Aslr => [
            mit::FORCE_RELOCATE_IMAGES | mit::BOTTOM_UP_ASLR | mit::HIGH_ENTROPY_ASLR,
            0,
        ],
        Mitigation::HeapTerminate => [mit::HEAP_TERMINATE, 0],
        Mitigation::Cfg => [mit::CONTROL_FLOW_GUARD, 0],
        Mitigation::Cet => [0, mit::CET_USER_SHADOW_STACKS],
    }
}

// ======================================================================
// 小工具
// ======================================================================

fn last_error() -> io::Error {
    io::Error::last_os_error()
}

fn win32(code: u32) -> io::Error {
    // Win32 错误码在 i32 的正数范围内，按系统约定重解释。
    io::Error::from_raw_os_error(code as i32)
}

/// NTSTATUS 作为 `io::Error`（只进诊断，不含任何路径）。
fn nt_error(status: i32) -> io::Error {
    io::Error::other(format!("NTSTATUS 0x{:08X}", status as u32))
}

/// HRESULT 作为 `io::Error`：`HRESULT_FROM_WIN32` 还原成 Win32 错误码，其他原样。
fn hresult_error(hresult: i32) -> io::Error {
    let value = hresult as u32;
    if value & 0xFFFF_0000 == 0x8007_0000 {
        win32(value & 0xFFFF)
    } else {
        io::Error::from_raw_os_error(hresult)
    }
}

fn observed<T>(result: io::Result<T>) -> Observed<T> {
    match result {
        Ok(value) => Observed::Value(value),
        Err(_) => Observed::Unreadable,
    }
}

/// 以 NUL 结尾的 UTF-16。
fn wide_z(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

fn wide_z_os(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain(Some(0)).collect()
}

/// 截到第一个 NUL 为止。
fn until_nul(units: &[u16]) -> &[u16] {
    let end = units
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(units.len());
    &units[..end]
}

/// 多串（以双 NUL 结尾的一串以 NUL 分隔的字符串）。
fn multi_sz(units: &[u16]) -> Vec<OsString> {
    units
        .split(|&unit| unit == 0)
        .take_while(|part| !part.is_empty())
        .map(OsString::from_wide)
        .collect()
}

/// 把系统交来的原始句柄收为自有句柄。
///
/// # Safety
/// `handle` 必须是本进程里一个打开的、尚无其他所有者的有效内核句柄（非空、非 `INVALID_HANDLE_VALUE`）。
unsafe fn owned(handle: HANDLE) -> OwnedHandle {
    // SAFETY: 由调用者保证句柄有效且所有权在此转移。
    unsafe { OwnedHandle::from_raw_handle(handle) }
}

fn raw(handle: &OwnedHandle) -> HANDLE {
    handle.as_raw_handle()
}

/// 由系统用 LocalAlloc 分配的内存，离开作用域时 LocalFree。
struct LocalMem(*mut c_void);

impl Drop for LocalMem {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: 指针来自返回 LocalAlloc 内存的系统调用，只释放一次。
            unsafe { LocalFree(self.0) };
        }
    }
}

/// 打开的注册表键，离开作用域时关闭。
struct RegKey(HKEY);

impl Drop for RegKey {
    fn drop(&mut self) {
        // SAFETY: 键由 RegOpenKeyExW 打开，只关闭一次。
        unsafe { RegCloseKey(self.0) };
    }
}

fn filetime_u64(time: &FILETIME) -> u64 {
    (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)
}

fn now_filetime() -> u64 {
    let mut now = FILETIME::default();
    // SAFETY: 输出参数指向本地变量。
    unsafe { GetSystemTimeAsFileTime(&mut now) };
    filetime_u64(&now)
}

/// 进程的创建时间（FILETIME 的 100 纳秒刻度）。
fn process_created(process: HANDLE) -> io::Result<u64> {
    let mut created = FILETIME::default();
    let mut exited = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    // SAFETY: 句柄有效（由调用方持有），输出参数都指向本地变量。
    let ok = unsafe { GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user) };
    if ok == 0 {
        return Err(last_error());
    }
    Ok(filetime_u64(&created))
}

/// 动态解析一个已加载模块（ntdll、kernelbase、kernel32 总是已加载）的导出。取不到为 `None`。
fn proc_address(module: &str, symbol: &CStr) -> Option<unsafe extern "system" fn() -> isize> {
    let name = wide_z(module);
    // SAFETY: 名字以 NUL 结尾；GetModuleHandleW 不增加引用计数，模块在进程生命期内不会卸载（系统模块）。
    let module = unsafe { GetModuleHandleW(name.as_ptr()) };
    if module.is_null() {
        return None;
    }
    // SAFETY: symbol 是以 NUL 结尾的 C 字符串。
    unsafe { GetProcAddress(module, symbol.as_ptr().cast()) }
}

/// 128 位随机数的十六进制（容器名用）。
fn random_hex128() -> io::Result<String> {
    let mut bytes = [0u8; 16];
    // SAFETY: 缓冲区长度与传入长度一致；用系统首选的随机数生成器，不需要算法句柄。
    let status = unsafe {
        BCryptGenRandom(
            null_mut(),
            bytes.as_mut_ptr(),
            bytes.len() as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    if status != 0 {
        return Err(nt_error(status));
    }
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// 系统内部版本号（`RtlGetVersion`，不受兼容性清单影响）。
fn os_build() -> Option<u32> {
    let mut info = OSVERSIONINFOW {
        dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
        ..OSVERSIONINFOW::default()
    };
    // SAFETY: 结构体大小已填写，输出参数指向本地变量。
    let status = unsafe { RtlGetVersion(&mut info) };
    (status == 0).then_some(info.dwBuildNumber)
}

/// 子进程策略的读回（规范第 4.10 节）。
///
/// 早于 Windows 10 1709 的系统没有这个查询类别，返回“参数无效”：属性在创建进程时已被系统接受，只是读不回，
/// 报 [`Observed::Absent`]，核心改以作业的活动进程数上限判定 P。别的失败、以及新系统上的同一个错误码，仍是读不到。
fn child_policy_readback(result: io::Result<u32>, build: Option<u32>) -> Observed<bool> {
    match result {
        Ok(flags) => Observed::Value(flags & 1 != 0),
        Err(error)
            if error.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32)
                && build.is_some_and(|build| build < FIRST_CHILD_POLICY_QUERY_BUILD) =>
        {
            Observed::Absent
        }
        Err(_) => Observed::Unreadable,
    }
}

/// 缓解策略传一个还是两个 64 位值（规范第 4.3 节：按版本选，不影响等级）。
fn mitigation_form_for(build: Option<u32>) -> Observed<MitigationForm> {
    match build {
        Some(build) if build >= FIRST_DOUBLE_FORM_BUILD => Observed::Value(MitigationForm::Double),
        Some(_) => Observed::Value(MitigationForm::Single),
        None => Observed::Unreadable,
    }
}

/// 系统与 CPU 支持用户态 CET 影子栈（`IsUserCetAvailableInEnvironment`，2004 起才有，动态解析）。
fn cet_available() -> bool {
    type IsCetAvailable = unsafe extern "system" fn(u32) -> i32;
    let Some(function) = proc_address("kernelbase.dll", c"IsUserCetAvailableInEnvironment")
        .or_else(|| proc_address("kernel32.dll", c"IsUserCetAvailableInEnvironment"))
    else {
        return false;
    };
    // SAFETY: 导出的签名是 BOOL (DWORD)；参数 0 为 USER_CET_ENVIRONMENT_WIN32_PROCESS。
    unsafe {
        let function: IsCetAvailable =
            std::mem::transmute::<unsafe extern "system" fn() -> isize, IsCetAvailable>(function);
        function(0) != 0
    }
}

// ======================================================================
// SID
// ======================================================================

/// 一个 SID 的自有拷贝（按 4 字节对齐存放）。
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Sid {
    words: Vec<u32>,
    len: usize,
}

impl std::fmt::Debug for Sid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.to_sid_string())
    }
}

impl Sid {
    fn from_bytes(bytes: &[u8]) -> Self {
        let mut words = vec![0u32; bytes.len().div_ceil(4)];
        for (index, byte) in bytes.iter().enumerate() {
            words[index / 4] |= u32::from(*byte) << (8 * (index % 4));
        }
        Self {
            words,
            len: bytes.len(),
        }
    }

    /// 由标识机构（只用到低 8 位）与子机构构造。
    fn from_parts(authority: u8, sub_authorities: &[u32]) -> Self {
        let mut bytes = vec![1u8, sub_authorities.len() as u8, 0, 0, 0, 0, 0, authority];
        for sub in sub_authorities {
            bytes.extend_from_slice(&sub.to_le_bytes());
        }
        Self::from_bytes(&bytes)
    }

    /// 从系统给出的 SID 指针拷贝。
    ///
    /// # Safety
    /// `sid` 必须为空或指向有效 SID。
    unsafe fn from_ptr(sid: PSID) -> Option<Self> {
        // SAFETY: 由调用者保证；先 IsValidSid 再按 GetLengthSid 的长度读取。
        unsafe {
            if sid.is_null() || IsValidSid(sid) == 0 {
                return None;
            }
            let len = GetLengthSid(sid) as usize;
            let bytes = std::slice::from_raw_parts(sid.cast::<u8>(), len);
            Some(Self::from_bytes(bytes))
        }
    }

    fn bytes(&self) -> &[u8] {
        // SAFETY: words 至少有 len 个字节（构造时按 len 向上取整分配），u8 无对齐要求。
        unsafe { std::slice::from_raw_parts(self.words.as_ptr().cast::<u8>(), self.len) }
    }

    /// 给系统调用用的指针。系统调用只读它。
    fn as_psid(&self) -> PSID {
        self.words.as_ptr().cast_mut().cast()
    }

    /// `S-1-…` 形式（与 `ConvertSidToStringSidW` 相同）。
    pub(crate) fn to_sid_string(&self) -> String {
        let bytes = self.bytes();
        if bytes.len() < 8 {
            return String::from("S-?");
        }
        let authority = bytes[2..8]
            .iter()
            .fold(0u64, |acc, byte| (acc << 8) | u64::from(*byte));
        let mut text = format!("S-{}-{}", bytes[0], authority);
        for chunk in bytes[8..].as_chunks::<4>().0 {
            text.push_str(&format!("-{}", u32::from_le_bytes(*chunk)));
        }
        text
    }
}

fn sid_everyone() -> Sid {
    Sid::from_parts(1, &[0])
}

fn sid_users() -> Sid {
    Sid::from_parts(5, &[32, 545])
}

fn sid_administrators() -> Sid {
    Sid::from_parts(5, &[32, 544])
}

/// NT AUTHORITY\Local account and member of Administrators group（S-1-5-114）。
fn sid_local_admin_member() -> Sid {
    Sid::from_parts(5, &[114])
}

fn sid_system() -> Sid {
    Sid::from_parts(5, &[18])
}

/// 容器 SID（`DeriveAppContainerSidFromAppContainerName`；不建配置文件）。
fn container_sid(name: &str) -> io::Result<Sid> {
    let text = wide_z(name);
    let mut sid: PSID = null_mut();
    // SAFETY: 名字以 NUL 结尾；输出的 SID 由系统分配，拷贝后用 FreeSid 释放。
    unsafe {
        let hresult = DeriveAppContainerSidFromAppContainerName(text.as_ptr(), &mut sid);
        if hresult < 0 {
            return Err(hresult_error(hresult));
        }
        let copy = Sid::from_ptr(sid);
        FreeSid(sid);
        copy.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "派生出的容器 SID 无效"))
    }
}

/// capability 名的合法性：非空、不含 NUL。
fn check_capability_name(name: &str) -> io::Result<()> {
    if name.is_empty() || name.contains('\0') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "capability 名必须非空且不含 NUL",
        ));
    }
    Ok(())
}

/// 运行时 capability SID：首选系统函数，取不到时按公开算法手工推导（规范第 4.2 节）。授读与建令牌都用它。
pub(crate) fn capability_sid(name: &str) -> io::Result<Sid> {
    match capability_sid_by_system(name)? {
        Some(sid) => Ok(sid),
        None => capability_sid_by_hash(name),
    }
}

/// `DeriveCapabilitySidsFromName`（动态解析）。系统没有导出它时为 `Ok(None)`。只取 capability SID，不用组 SID。
fn capability_sid_by_system(name: &str) -> io::Result<Option<Sid>> {
    check_capability_name(name)?;
    type Derive = unsafe extern "system" fn(
        *const u16,
        *mut *mut PSID,
        *mut u32,
        *mut *mut PSID,
        *mut u32,
    ) -> i32;
    let Some(function) = proc_address("kernelbase.dll", c"DeriveCapabilitySidsFromName") else {
        return Ok(None);
    };
    let text = wide_z(name);
    let mut groups: *mut PSID = null_mut();
    let mut group_count = 0u32;
    let mut caps: *mut PSID = null_mut();
    let mut cap_count = 0u32;
    // SAFETY: 导出的签名见 Derive；两组输出数组与其中每个 SID 都由 LocalAlloc 分配，拷贝后逐个 LocalFree。
    unsafe {
        let derive: Derive =
            std::mem::transmute::<unsafe extern "system" fn() -> isize, Derive>(function);
        if derive(
            text.as_ptr(),
            &mut groups,
            &mut group_count,
            &mut caps,
            &mut cap_count,
        ) == 0
        {
            return Err(last_error());
        }
        let first = if cap_count > 0 && !caps.is_null() {
            Sid::from_ptr(*caps)
        } else {
            None
        };
        for index in 0..group_count as usize {
            LocalFree(*groups.add(index));
        }
        for index in 0..cap_count as usize {
            LocalFree(*caps.add(index));
        }
        LocalFree(groups.cast());
        LocalFree(caps.cast());
        first.map(Some).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "系统没有给出 capability SID")
        })
    }
}

/// 手工推导：`S-1-15-3-1024-d1-…-d8`，d1…d8 是大写名的 UTF-16LE（不含结尾 0）的 SHA-256 按小端切成的 8 个 32 位整数。
/// SHA-256 用系统的 CNG（`BCryptHash`），不自己实现。大写按逐字符的简单映射（与系统的大写表一致；capability 名是 ASCII）。
fn capability_sid_by_hash(name: &str) -> io::Result<Sid> {
    check_capability_name(name)?;
    let upper: String = name
        .chars()
        .map(|ch| {
            let mut upper = ch.to_uppercase();
            match (upper.next(), upper.next()) {
                (Some(single), None) => single,
                _ => ch,
            }
        })
        .collect();
    let input: Vec<u8> = upper
        .encode_utf16()
        .flat_map(|unit| unit.to_le_bytes())
        .collect();
    let mut digest = [0u8; 32];
    // SAFETY: 伪句柄 BCRYPT_SHA256_ALG_HANDLE（Windows 10 起）不需要打开与关闭；输入输出缓冲区长度如实给出。
    let status = unsafe {
        BCryptHash(
            BCRYPT_SHA256_ALG_HANDLE,
            null(),
            0,
            input.as_ptr(),
            input.len() as u32,
            digest.as_mut_ptr(),
            digest.len() as u32,
        )
    };
    if status != 0 {
        return Err(nt_error(status));
    }
    let mut subs = vec![3u32, 1024];
    subs.extend(
        digest
            .as_chunks::<4>()
            .0
            .iter()
            .map(|chunk| u32::from_le_bytes(*chunk)),
    );
    Ok(Sid::from_parts(15, &subs))
}

// ======================================================================
// 令牌
// ======================================================================

/// 核心令牌里 BUILTIN\Administrators 是启用状态（从提升的管理员启动）。
fn admin_enabled() -> io::Result<bool> {
    let admins = sid_administrators();
    let mut member = 0i32;
    // SAFETY: 令牌为空表示当前线程或进程的令牌；SID 有效；输出参数指向本地变量。
    let ok = unsafe { CheckTokenMembership(null_mut(), admins.as_psid(), &mut member) };
    if ok == 0 {
        return Err(last_error());
    }
    Ok(member != 0)
}

fn open_process_token(process: HANDLE, access: u32) -> io::Result<OwnedHandle> {
    let mut token: HANDLE = null_mut();
    // SAFETY: 进程句柄有效；成功时 token 是新打开的句柄，交给 OwnedHandle。
    unsafe {
        if OpenProcessToken(process, access, &mut token) == 0 {
            return Err(last_error());
        }
        Ok(owned(token))
    }
}

/// 受限令牌（规范第 4.2 节第 2 步）。`skip` 只供测试：直接用核心令牌（演示读回能识别出缺少受限令牌）。
fn restricted_token(drop_admin: bool, skip: bool) -> io::Result<OwnedHandle> {
    // SAFETY: GetCurrentProcess 返回伪句柄，不需要关闭。
    let process = unsafe { GetCurrentProcess() };
    let base = open_process_token(
        process,
        TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY | TOKEN_ADJUST_DEFAULT,
    )?;
    if skip {
        return Ok(base);
    }
    let everyone = sid_everyone();
    let users = sid_users();
    let restrict = [
        SID_AND_ATTRIBUTES {
            Sid: everyone.as_psid(),
            Attributes: 0,
        },
        SID_AND_ATTRIBUTES {
            Sid: users.as_psid(),
            Attributes: 0,
        },
    ];
    let admins = sid_administrators();
    let local_admin = sid_local_admin_member();
    let disable = [
        SID_AND_ATTRIBUTES {
            Sid: admins.as_psid(),
            Attributes: 0,
        },
        SID_AND_ATTRIBUTES {
            Sid: local_admin.as_psid(),
            Attributes: 0,
        },
    ];
    let (flags, disable_count, disable_ptr) = if drop_admin {
        (
            DISABLE_MAX_PRIVILEGE,
            disable.len() as u32,
            disable.as_ptr(),
        )
    } else {
        (0, 0, null())
    };
    let mut token: HANDLE = null_mut();
    // SAFETY: 两个 SID 数组与其中的 SID 在调用期间存活；成功时 token 是新句柄。
    unsafe {
        if CreateRestrictedToken(
            raw(&base),
            flags,
            disable_count,
            disable_ptr,
            0,
            null(),
            restrict.len() as u32,
            restrict.as_ptr(),
            &mut token,
        ) == 0
        {
            return Err(last_error());
        }
        Ok(owned(token))
    }
}

/// `NtCreateLowBoxToken` 是否可解析（规范第 4.11 节探测项）。
fn lowbox_api() -> Option<unsafe extern "system" fn() -> isize> {
    proc_address("ntdll.dll", c"NtCreateLowBoxToken")
}

/// 从受限令牌建 lowbox 令牌：容器 SID，capability 只有运行时 capability（规范第 4.2 节第 3 步）。
fn lowbox_token(
    base: &OwnedHandle,
    container: &Sid,
    capability: &Sid,
) -> Result<OwnedHandle, LaunchError> {
    type CreateLowBox = unsafe extern "system" fn(
        *mut HANDLE,
        HANDLE,
        u32,
        *const c_void,
        PSID,
        u32,
        *const SID_AND_ATTRIBUTES,
        u32,
        *const HANDLE,
    ) -> i32;
    let Some(function) = lowbox_api() else {
        return Err(confinement("lowbox_api", TOKEN_CAPS, None));
    };
    let caps = [SID_AND_ATTRIBUTES {
        Sid: capability.as_psid(),
        Attributes: SE_GROUP_ENABLED,
    }];
    let mut token: HANDLE = null_mut();
    // SAFETY: 未公开接口的签名按 ntdll 的导出（Chromium 沙箱同样使用）；SID 与数组在调用期间存活；
    // 成功（NTSTATUS 0）时 token 是新句柄。
    let status = unsafe {
        let create: CreateLowBox =
            std::mem::transmute::<unsafe extern "system" fn() -> isize, CreateLowBox>(function);
        create(
            &mut token,
            raw(base),
            TOKEN_ALL_ACCESS,
            null(),
            container.as_psid(),
            caps.len() as u32,
            caps.as_ptr(),
            0,
            null(),
        )
    };
    if status != 0 || token.is_null() {
        return Err(confinement("lowbox_token", TOKEN_CAPS, Some(status)));
    }
    // SAFETY: 成功返回的新句柄。
    Ok(unsafe { owned(token) })
}

/// 只供测试（正对照）：同 [`lowbox_token`]，但 capability 另带三个网络类 capability（internetClient `S-1-15-3-1`、
/// internetClientServer `S-1-15-3-2`、privateNetworkClientServer `S-1-15-3-3`，规范第 16.1 节“网络断言的写法”）。
/// 外部读回因此报 `capabilities_exact = false`；worker 的网络自检必须不过。产品构建里没有这个函数。
#[cfg(any(test, feature = "test-support"))]
fn lowbox_token_with_net(
    base: &OwnedHandle,
    container: &Sid,
    capability: &Sid,
) -> Result<OwnedHandle, LaunchError> {
    type CreateLowBox = unsafe extern "system" fn(
        *mut HANDLE,
        HANDLE,
        u32,
        *const c_void,
        PSID,
        u32,
        *const SID_AND_ATTRIBUTES,
        u32,
        *const HANDLE,
    ) -> i32;
    let Some(function) = lowbox_api() else {
        return Err(confinement("lowbox_api", TOKEN_CAPS, None));
    };
    let network: Vec<Sid> = (1..=3).map(|rid| Sid::from_parts(15, &[3, rid])).collect();
    let caps: Vec<SID_AND_ATTRIBUTES> = std::iter::once(capability)
        .chain(network.iter())
        .map(|sid| SID_AND_ATTRIBUTES {
            Sid: sid.as_psid(),
            Attributes: SE_GROUP_ENABLED,
        })
        .collect();
    let mut token: HANDLE = null_mut();
    // SAFETY: 同 lowbox_token；四个 SID 与数组在调用期间存活。
    let status = unsafe {
        let create: CreateLowBox =
            std::mem::transmute::<unsafe extern "system" fn() -> isize, CreateLowBox>(function);
        create(
            &mut token,
            raw(base),
            TOKEN_ALL_ACCESS,
            null(),
            container.as_psid(),
            caps.len() as u32,
            caps.as_ptr(),
            0,
            null(),
        )
    };
    if status != 0 || token.is_null() {
        return Err(confinement("lowbox_token", TOKEN_CAPS, Some(status)));
    }
    // SAFETY: 成功返回的新句柄。
    Ok(unsafe { owned(token) })
}

/// 由 SDDL 建自相对安全描述符。
fn sd_from_sddl(sddl: &str) -> io::Result<LocalMem> {
    let text = wide_z(sddl);
    let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
    // SAFETY: 文本以 NUL 结尾；输出的描述符由 LocalAlloc 分配，交给 LocalMem。
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            text.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            null_mut(),
        ) == 0
        {
            return Err(last_error());
        }
    }
    Ok(LocalMem(descriptor))
}

/// 核心令牌的用户 SID。
fn core_user_sid() -> io::Result<Sid> {
    let user = crate::win::current_user_sid()?.to_sid_string()?;
    let text = wide_z(&user);
    let mut sid: PSID = null_mut();
    // SAFETY: 文本以 NUL 结尾；输出的 SID 由 LocalAlloc 分配，拷贝后交给 LocalMem 释放。
    unsafe {
        if windows_sys::Win32::Security::Authorization::ConvertStringSidToSidW(
            text.as_ptr(),
            &mut sid,
        ) == 0
        {
            return Err(last_error());
        }
        let _sid = LocalMem(sid);
        Sid::from_ptr(sid)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "用户 SID 无效"))
    }
}

/// lowbox 令牌的缺省 DACL：SYSTEM 全部权限，核心的用户只读（通用读，按对象类型映射：令牌为查询，线程为读上下文与查询）。
///
/// 实测（19045）：缺省 DACL 同时成为 worker 主令牌对象自己的安全描述符；只给 SYSTEM 时核心打不开 worker 的令牌，
/// 外部读回的令牌各项全部读不到。所以给核心的用户留只读，不留写与完全控制，也不给容器 SID。
fn token_default_sddl(core_user: &Sid) -> String {
    format!("D:(A;;GA;;;SY)(A;;GR;;;{})", core_user.to_sid_string())
}

/// 收紧 lowbox 令牌的缺省 DACL（规范第 4.2 节第 4 步，加固项 `proc_dacl` 的令牌一半）。
fn tighten_default_dacl(token: &OwnedHandle, core_user: &Sid) -> io::Result<()> {
    let descriptor = sd_from_sddl(&token_default_sddl(core_user))?;
    let mut present = 0i32;
    let mut defaulted = 0i32;
    let mut dacl: *mut ACL = null_mut();
    // SAFETY: 描述符由 descriptor 持有到函数结束；DACL 指针指向描述符内部；SetTokenInformation 拷贝 DACL。
    unsafe {
        if GetSecurityDescriptorDacl(descriptor.0, &mut present, &mut dacl, &mut defaulted) == 0
            || present == 0
            || dacl.is_null()
        {
            return Err(io::Error::other("缺省 DACL 构造失败"));
        }
        let info = TOKEN_DEFAULT_DACL { DefaultDacl: dacl };
        if SetTokenInformation(
            raw(token),
            TokenDefaultDacl,
            (&raw const info).cast(),
            size_of::<TOKEN_DEFAULT_DACL>() as u32,
        ) == 0
        {
            return Err(last_error());
        }
    }
    Ok(())
}

/// 读一项令牌信息，缓冲区按 8 字节对齐。
fn token_info(token: HANDLE, class: TOKEN_INFORMATION_CLASS) -> io::Result<Vec<u64>> {
    let mut needed = 0u32;
    // SAFETY: 第一次调用只取长度；token 有效。
    unsafe { GetTokenInformation(token, class, null_mut(), 0, &mut needed) };
    if needed == 0 {
        return Err(last_error());
    }
    let mut buffer = vec![0u64; (needed as usize).div_ceil(8) + 1];
    let size = (buffer.len() * 8) as u32;
    // SAFETY: 缓冲区足够大且对齐。
    let ok =
        unsafe { GetTokenInformation(token, class, buffer.as_mut_ptr().cast(), size, &mut needed) };
    if ok == 0 {
        return Err(last_error());
    }
    Ok(buffer)
}

fn token_u32(token: HANDLE, class: TOKEN_INFORMATION_CLASS) -> io::Result<u32> {
    let mut value = 0u32;
    let mut needed = 0u32;
    // SAFETY: 输出缓冲区是 4 字节的本地变量。
    let ok = unsafe {
        GetTokenInformation(
            token,
            class,
            (&raw mut value).cast(),
            size_of::<u32>() as u32,
            &mut needed,
        )
    };
    if ok == 0 {
        return Err(last_error());
    }
    Ok(value)
}

/// `TOKEN_GROUPS` 形式的令牌信息（组、capability、限制 SID）：每项是 SID 与属性。
fn token_groups(token: HANDLE, class: TOKEN_INFORMATION_CLASS) -> io::Result<Vec<(Sid, u32)>> {
    let buffer = token_info(token, class)?;
    // SAFETY: 缓冲区按 TOKEN_GROUPS 填写：先是 u32 的个数，之后（按指针对齐）是 SID_AND_ATTRIBUTES 数组；
    // 其中的 SID 指针指向同一缓冲区内部。
    unsafe {
        let base = buffer.as_ptr().cast::<u8>();
        let count = *(base.cast::<u32>()) as usize;
        let entries = base.add(size_of::<usize>()).cast::<SID_AND_ATTRIBUTES>();
        let mut groups = Vec::with_capacity(count);
        for index in 0..count {
            let entry = &*entries.add(index);
            let sid = Sid::from_ptr(entry.Sid)
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "令牌里的 SID 无效"))?;
            groups.push((sid, entry.Attributes));
        }
        Ok(groups)
    }
}

/// 令牌的容器 SID（`TOKEN_APPCONTAINER_INFORMATION`）。
fn token_container_sid(token: HANDLE) -> io::Result<Option<Sid>> {
    let buffer = token_info(token, TokenAppContainerSid)?;
    // SAFETY: 缓冲区开头是一个 PSID，指向同一缓冲区内部或为空。
    unsafe {
        let sid = *(buffer.as_ptr().cast::<PSID>());
        Ok(Sid::from_ptr(sid))
    }
}

/// 令牌的特权 LUID 列表（低 32 位、高 32 位）。
fn token_privileges(token: HANDLE) -> io::Result<Vec<(u32, i32)>> {
    let buffer = token_info(token, TokenPrivileges)?;
    // SAFETY: 缓冲区按 TOKEN_PRIVILEGES 填写：u32 个数，之后是 LUID_AND_ATTRIBUTES 数组（4 字节对齐）。
    unsafe {
        let base = buffer.as_ptr().cast::<u8>();
        let count = *(base.cast::<u32>()) as usize;
        let entries = base.add(4).cast::<LUID_AND_ATTRIBUTES>();
        Ok((0..count)
            .map(|index| {
                let entry = &*entries.add(index);
                (entry.Luid.LowPart, entry.Luid.HighPart)
            })
            .collect())
    }
}

/// 令牌的安全属性里有非零的 `WIN://NOALLAPPPKG`（LPAC 标记）。
fn token_has_lpac_marker(token: HANDLE) -> io::Result<bool> {
    // 系统结构的布局：有些字段只占位、不读。
    #[allow(dead_code)]
    #[repr(C)]
    struct AttributeV1 {
        name: UNICODE_STRING,
        value_type: u16,
        reserved: u16,
        flags: u32,
        value_count: u32,
        values: *const c_void,
    }
    #[allow(dead_code)]
    #[repr(C)]
    struct AttributesInformation {
        version: u16,
        reserved: u16,
        count: u32,
        attributes: *const AttributeV1,
    }
    const TYPE_INT64: u16 = 1;
    const TYPE_UINT64: u16 = 2;
    let buffer = token_info(token, TokenSecurityAttributes)?;
    let marker: Vec<u16> = "WIN://NOALLAPPPKG".encode_utf16().collect();
    // SAFETY: 缓冲区按 TOKEN_SECURITY_ATTRIBUTES_INFORMATION（版本 1）填写，其中的指针都指向同一缓冲区内部；
    // 名字长度以字节计；只有 64 位整数类型的值按 u64 读。
    unsafe {
        let info = &*(buffer.as_ptr().cast::<AttributesInformation>());
        if info.version != 1 || (info.count > 0 && info.attributes.is_null()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "令牌安全属性的版本未知",
            ));
        }
        for index in 0..info.count as usize {
            let attribute = &*info.attributes.add(index);
            let len = usize::from(attribute.name.Length) / 2;
            if attribute.name.Buffer.is_null() {
                continue;
            }
            let name = std::slice::from_raw_parts(attribute.name.Buffer, len);
            if name != marker.as_slice() {
                continue;
            }
            if (attribute.value_type == TYPE_INT64 || attribute.value_type == TYPE_UINT64)
                && attribute.value_count > 0
                && !attribute.values.is_null()
            {
                return Ok(*(attribute.values.cast::<u64>()) != 0);
            }
        }
    }
    Ok(false)
}

/// 一项 ACE：类型、继承标志、掩码、SID（只解析允许与拒绝两种，其余 SID 为 `None`）。
type AceEntry = (u8, u8, u32, Option<Sid>);

/// ACL 里每一项 ACE（只解析允许与拒绝两种）：类型、继承标志、掩码、SID。
///
/// # Safety
/// `acl` 必须为空或指向有效 ACL，且在调用期间存活。
unsafe fn acl_entries(acl: *const ACL) -> io::Result<Vec<AceEntry>> {
    if acl.is_null() {
        return Ok(Vec::new());
    }
    let mut size = ACL_SIZE_INFORMATION::default();
    // SAFETY: 由调用者保证 ACL 有效；GetAce 返回的指针指向 ACL 内部；允许与拒绝两种 ACE 的布局相同。
    unsafe {
        if GetAclInformation(
            acl,
            (&raw mut size).cast(),
            size_of::<ACL_SIZE_INFORMATION>() as u32,
            AclSizeInformation,
        ) == 0
        {
            return Err(last_error());
        }
        let mut entries = Vec::with_capacity(size.AceCount as usize);
        for index in 0..size.AceCount {
            let mut ace: *mut c_void = null_mut();
            if GetAce(acl, index, &mut ace) == 0 {
                return Err(last_error());
            }
            let header = &*(ace as *const ACE_HEADER);
            if header.AceType == ACCESS_ALLOWED_ACE_TYPE || header.AceType == ACCESS_DENIED_ACE_TYPE
            {
                let body = &*(ace as *const ACCESS_ALLOWED_ACE);
                let sid = Sid::from_ptr((&raw const body.SidStart).cast_mut().cast());
                entries.push((header.AceType, header.AceFlags, body.Mask, sid));
            } else {
                entries.push((header.AceType, header.AceFlags, 0, None));
            }
        }
        Ok(entries)
    }
}

/// DACL 至少一项，且每一项都是允许 SYSTEM 的 ACE。
///
/// # Safety
/// 同 [`acl_entries`]。
unsafe fn dacl_only_system(acl: *const ACL) -> io::Result<bool> {
    // SAFETY: 由调用者保证。
    let entries = unsafe { acl_entries(acl)? };
    let system = sid_system();
    Ok(!entries.is_empty()
        && entries.iter().all(|(kind, _, _, sid)| {
            *kind == ACCESS_ALLOWED_ACE_TYPE && sid.as_ref() == Some(&system)
        }))
}

/// 内核对象（进程、线程）的 DACL 只给 SYSTEM。
fn object_dacl_only_system(handle: HANDLE) -> io::Result<bool> {
    let mut dacl: *mut ACL = null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
    // SAFETY: 句柄带 READ_CONTROL（创建时拿到的全权限句柄）；DACL 指针指向 descriptor 内部，descriptor 交给 LocalMem。
    unsafe {
        let code = GetSecurityInfo(
            handle,
            SE_KERNEL_OBJECT,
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
        let _descriptor = LocalMem(descriptor);
        if dacl.is_null() {
            return Ok(false);
        }
        dacl_only_system(dacl)
    }
}

/// 令牌的缺省 DACL 是收紧过的形状（[`token_default_sddl`]）：只有允许 ACE；SYSTEM 之外只有核心的用户，且只有读。
fn token_default_dacl_tight(token: HANDLE, core_user: &Sid) -> io::Result<bool> {
    const READ_ONLY: u32 = GENERIC_READ | 0x0002_0000; // 通用读、READ_CONTROL
    let buffer = token_info(token, TokenDefaultDacl)?;
    // SAFETY: 缓冲区开头是 TOKEN_DEFAULT_DACL，其中的 ACL 指针指向同一缓冲区内部或为空。
    let entries = unsafe {
        let info = &*(buffer.as_ptr().cast::<TOKEN_DEFAULT_DACL>());
        if info.DefaultDacl.is_null() {
            return Ok(false);
        }
        acl_entries(info.DefaultDacl)?
    };
    let system = sid_system();
    Ok(entries
        .iter()
        .any(|(_, _, _, sid)| sid.as_ref() == Some(&system))
        && entries.iter().all(|(kind, _, mask, sid)| {
            *kind == ACCESS_ALLOWED_ACE_TYPE
                && match sid {
                    Some(sid) if *sid == system => true,
                    Some(sid) if sid == core_user => mask & !READ_ONLY == 0,
                    _ => false,
                }
        }))
}

// ======================================================================
// 启动
// ======================================================================

/// 令牌相关步骤失败时拿不到的必备能力（规范第 4.1 节）。
const TOKEN_CAPS: &[Capability] = &[Capability::W, Capability::N, Capability::S];

fn confinement(step: &'static str, missing: &[Capability], os_error: Option<i32>) -> LaunchError {
    LaunchError::Confinement {
        step,
        missing: missing.to_vec(),
        os_error,
    }
}

fn spawn_error(step: &'static str, error: &io::Error) -> LaunchError {
    LaunchError::Spawn {
        step,
        os_error: error.raw_os_error(),
    }
}

/// 只供测试：故意少施加某一项，演示外部读回能识别出来（规范第 16 节；实施计划 W 一节“自带测试”）。
/// 生产构建里这是一个恒为“不注入”的零大小类型，没有任何开关。
///
/// 本 crate 的单元测试与 `test-support` 特性（逃逸测试经 [`launch_faulty`] 使用）下才是带字段的结构；
/// `net_caps`（令牌另带三个网络类 capability）只在这里存在，产品构建里没有对应的类型、字段与分支。
#[cfg(any(test, feature = "test-support"))]
#[derive(Debug, Clone, Copy, Default)]
struct Faults {
    no_lpac: bool,
    no_restricted_token: bool,
    no_handle_list: bool,
    drop_mitigation: Option<Mitigation>,
    force_form: Option<MitigationForm>,
    force_drop_admin: bool,
    suspended: bool,
    net_caps: bool,
}

#[cfg(not(any(test, feature = "test-support")))]
#[derive(Debug, Clone, Copy, Default)]
struct Faults;

#[cfg(not(any(test, feature = "test-support")))]
impl Faults {
    const fn skip_lpac(self) -> bool {
        false
    }
    const fn skip_restricted_token(self) -> bool {
        false
    }
    const fn skip_handle_list(self) -> bool {
        false
    }
    const fn dropped_mitigation(self) -> Option<Mitigation> {
        None
    }
    const fn forced_form(self) -> Option<MitigationForm> {
        None
    }
    const fn forced_drop_admin(self) -> bool {
        false
    }
    const fn create_suspended(self) -> bool {
        false
    }
}

#[cfg(any(test, feature = "test-support"))]
impl Faults {
    const fn skip_lpac(self) -> bool {
        self.no_lpac
    }
    const fn skip_restricted_token(self) -> bool {
        self.no_restricted_token
    }
    const fn skip_handle_list(self) -> bool {
        self.no_handle_list
    }
    const fn dropped_mitigation(self) -> Option<Mitigation> {
        self.drop_mitigation
    }
    const fn forced_form(self) -> Option<MitigationForm> {
        self.force_form
    }
    const fn forced_drop_admin(self) -> bool {
        self.force_drop_admin
    }
    const fn create_suspended(self) -> bool {
        self.suspended
    }
}

/// 容器名：产品前缀 + `-` + 128 位随机数的十六进制。容器名至多 64 个字符，所以前缀至多 31 个字符。
fn container_name(prefix: &str) -> Result<String, LaunchError> {
    let valid = !prefix.is_empty()
        && prefix.len() <= 31
        && prefix
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'.');
    if !valid {
        return Err(LaunchError::InvalidSpec(
            "容器名前缀必须是 1 到 31 个 ASCII 字母、数字、连字符或点",
        ));
    }
    let random = random_hex128()
        .map_err(|error| confinement("container_name", TOKEN_CAPS, error.raw_os_error()))?;
    Ok(format!("{prefix}-{random}"))
}

/// 按 MSVC 运行库的规则给一个参数加引号。
fn quote_arg(arg: &str, out: &mut Vec<u16>) {
    let needs_quotes = arg.is_empty() || arg.contains([' ', '\t', '\n', '\u{0B}', '"']);
    if !needs_quotes {
        out.extend(arg.encode_utf16());
        return;
    }
    out.push(u16::from(b'"'));
    let mut backslashes = 0usize;
    for ch in arg.chars() {
        match ch {
            '\\' => backslashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n(u16::from(b'\\'), backslashes * 2 + 1));
                out.push(u16::from(b'"'));
                backslashes = 0;
            }
            _ => {
                out.extend(std::iter::repeat_n(u16::from(b'\\'), backslashes));
                let mut buffer = [0u16; 2];
                out.extend_from_slice(ch.encode_utf16(&mut buffer));
                backslashes = 0;
            }
        }
    }
    out.extend(std::iter::repeat_n(u16::from(b'\\'), backslashes * 2));
    out.push(u16::from(b'"'));
}

/// 命令行：带引号的可执行文件路径加固定参数（规范第 3.4 节第 3 条）。以 NUL 结尾。
fn command_line(exe: &Path, args: &[&str]) -> Vec<u16> {
    let mut line = vec![u16::from(b'"')];
    line.extend(exe.as_os_str().encode_wide());
    line.push(u16::from(b'"'));
    for arg in args {
        line.push(u16::from(b' '));
        quote_arg(arg, &mut line);
    }
    line.push(0);
    line
}

/// Unicode 环境块：按给出的次序原样排列 `名=值\0`，最后再加一个 `\0`（规范第 3.4 节第 1 条；不继承核心的任何变量）。
fn environment_block(env: &[(&str, &OsStr)]) -> Vec<u16> {
    let mut block = Vec::new();
    for (name, value) in env {
        block.extend(name.encode_utf16());
        block.push(u16::from(b'='));
        block.extend(value.encode_wide());
        block.push(0);
    }
    if block.is_empty() {
        block.push(0);
    }
    block.push(0);
    block
}

/// 一根匿名管道：子进程一端与核心一端。两端都建为不可继承。
struct Pipe {
    child: OwnedHandle,
    parent: OwnedHandle,
}

fn pipe(child_reads: bool) -> io::Result<Pipe> {
    let mut read: HANDLE = null_mut();
    let mut write: HANDLE = null_mut();
    // SAFETY: 不传安全属性（两端都不可继承）；成功时两个新句柄交给 OwnedHandle。
    unsafe {
        if CreatePipe(&mut read, &mut write, null(), 64 * 1024) == 0 {
            return Err(last_error());
        }
        let (read, write) = (owned(read), owned(write));
        Ok(if child_reads {
            Pipe {
                child: read,
                parent: write,
            }
        } else {
            Pipe {
                child: write,
                parent: read,
            }
        })
    }
}

fn set_inheritable(handle: &OwnedHandle) -> io::Result<()> {
    // SAFETY: 句柄有效；只改继承标志。
    if unsafe { SetHandleInformation(raw(handle), HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) } == 0 {
        return Err(last_error());
    }
    Ok(())
}

/// CPU 时间上限（100 纳秒）。
fn time_limit_100ns(cpu_secs: u64) -> i64 {
    i64::try_from(cpu_secs.saturating_mul(10_000_000)).unwrap_or(i64::MAX)
}

/// 一个 worker 的作业与它的完成端口（规范第 4.3 节）。
struct Job {
    job: OwnedHandle,
    port: OwnedHandle,
}

fn create_job(spec: &LaunchSpec<'_>) -> Result<Job, LaunchError> {
    let job_caps = [Capability::K, Capability::P, Capability::R];
    // SAFETY: 不传安全属性与名字（句柄不可继承、无名）；成功时交给 OwnedHandle。
    let job = unsafe {
        let job = CreateJobObjectW(null(), null());
        if job.is_null() {
            return Err(confinement(
                "job_create",
                &job_caps,
                last_error().raw_os_error(),
            ));
        }
        owned(job)
    };
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_LIMIT_KILL_ON_JOB_CLOSE
        | JOB_LIMIT_ACTIVE_PROCESS
        | JOB_LIMIT_PROCESS_MEMORY
        | JOB_LIMIT_PROCESS_TIME
        | JOB_LIMIT_DIE_ON_UNHANDLED_EXCEPTION;
    limits.BasicLimitInformation.ActiveProcessLimit = 1;
    limits.BasicLimitInformation.PerProcessUserTimeLimit = time_limit_100ns(spec.cpu_secs);
    limits.ProcessMemoryLimit = usize::try_from(spec.memory_bytes).unwrap_or(usize::MAX);
    // SAFETY: 作业句柄有效；结构体按类别与大小传入。
    if unsafe {
        SetInformationJobObject(
            raw(&job),
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    } == 0
    {
        return Err(confinement(
            "job_limits",
            &job_caps,
            last_error().raw_os_error(),
        ));
    }
    let ui = JOBOBJECT_BASIC_UI_RESTRICTIONS {
        UIRestrictionsClass: JOB_UI_LIMITS_ALL,
    };
    // SAFETY: 同上。
    if unsafe {
        SetInformationJobObject(
            raw(&job),
            JobObjectBasicUIRestrictions,
            (&raw const ui).cast(),
            size_of::<JOBOBJECT_BASIC_UI_RESTRICTIONS>() as u32,
        )
    } == 0
    {
        return Err(confinement(
            "job_ui",
            &[Capability::S],
            last_error().raw_os_error(),
        ));
    }
    // SAFETY: 新建完成端口（不关联文件）；成功时交给 OwnedHandle。
    let port = unsafe {
        let port = CreateIoCompletionPort(INVALID_HANDLE_VALUE, null_mut(), 0, 1);
        if port.is_null() {
            return Err(confinement(
                "job_port",
                &[Capability::R],
                last_error().raw_os_error(),
            ));
        }
        owned(port)
    };
    let association = JOBOBJECT_ASSOCIATE_COMPLETION_PORT {
        CompletionKey: raw(&job),
        CompletionPort: raw(&port),
    };
    // SAFETY: 作业与端口句柄有效。
    if unsafe {
        SetInformationJobObject(
            raw(&job),
            JobObjectAssociateCompletionPortInformation,
            (&raw const association).cast(),
            size_of::<JOBOBJECT_ASSOCIATE_COMPLETION_PORT>() as u32,
        )
    } == 0
    {
        return Err(confinement(
            "job_port",
            &[Capability::R],
            last_error().raw_os_error(),
        ));
    }
    Ok(Job { job, port })
}

/// 进程属性表（`PROC_THREAD_ATTRIBUTE_LIST`），离开作用域时删除。属性的取值由调用方保证在创建进程之前一直存活。
struct AttributeList {
    buffer: Vec<u64>,
}

impl AttributeList {
    fn new(count: u32) -> io::Result<Self> {
        let mut size = 0usize;
        // SAFETY: 第一次调用只取大小。
        unsafe { InitializeProcThreadAttributeList(null_mut(), count, 0, &mut size) };
        if size == 0 {
            return Err(last_error());
        }
        let mut buffer = vec![0u64; size.div_ceil(8)];
        // SAFETY: 缓冲区不小于系统给出的大小，且 8 字节对齐。
        if unsafe {
            InitializeProcThreadAttributeList(buffer.as_mut_ptr().cast(), count, 0, &mut size)
        } == 0
        {
            return Err(last_error());
        }
        Ok(Self { buffer })
    }

    fn as_ptr(&mut self) -> *mut c_void {
        self.buffer.as_mut_ptr().cast()
    }

    /// # Safety
    /// `value` 指向 `size` 字节的有效数据，并在属性表用于创建进程之前一直存活。
    unsafe fn set(&mut self, attribute: u32, value: *const c_void, size: usize) -> io::Result<()> {
        // SAFETY: 由调用者保证取值存活；属性表已初始化。
        if unsafe {
            UpdateProcThreadAttribute(
                self.as_ptr(),
                0,
                attribute as usize,
                value,
                size,
                null_mut(),
                null(),
            )
        } == 0
        {
            return Err(last_error());
        }
        Ok(())
    }
}

impl Drop for AttributeList {
    fn drop(&mut self) {
        // SAFETY: 属性表由 new 初始化，只删除一次。
        unsafe { DeleteProcThreadAttributeList(self.as_ptr()) };
    }
}

/// 一次创建尝试的缓解策略取值（`None` 表示不带缓解策略属性）。
#[derive(Clone, Copy)]
struct MitigationValue {
    values: [u64; 2],
    form: MitigationForm,
}

/// 核心期望的施加结果（读回时对照）。
struct Expected {
    container_sid: Sid,
    capability_sid: Sid,
    dropped_admin: bool,
    mitigations: Vec<(Mitigation, bool)>,
    cet_supported: bool,
    proc_dacl: bool,
    core_user: Option<Sid>,
    core_error_mode: u32,
}

/// 启动（门面已校验通用字段并持有进程创建锁）。
// 生产构建里 `Faults` 是零大小类型，测试构建里是带字段的结构；`default()` 两边都成立。
#[allow(clippy::default_constructed_unit_structs)]
pub(crate) fn launch(spec: &LaunchSpec<'_>) -> Result<Confined, LaunchError> {
    launch_with(spec, Faults::default())
}

fn launch_with(spec: &LaunchSpec<'_>, faults: Faults) -> Result<Confined, LaunchError> {
    // 1. 容器 SID 与运行时 capability SID。
    let name = container_name(spec.container_prefix)?;
    let container = container_sid(&name)
        .map_err(|error| confinement("container_sid", TOKEN_CAPS, error.raw_os_error()))?;
    let capability = capability_sid(spec.capability_name)
        .map_err(|error| confinement("capability_sid", TOKEN_CAPS, error.raw_os_error()))?;

    // 2. 受限令牌 → lowbox 令牌；收紧缺省 DACL（失败只记加固项缺失）。
    let drop_admin = faults.forced_drop_admin()
        || admin_enabled()
            .map_err(|error| confinement("admin_check", TOKEN_CAPS, error.raw_os_error()))?;
    let restricted = restricted_token(drop_admin, faults.skip_restricted_token())
        .map_err(|error| confinement("restricted_token", TOKEN_CAPS, error.raw_os_error()))?;
    #[cfg(not(any(test, feature = "test-support")))]
    let lowbox = lowbox_token(&restricted, &container, &capability)?;
    #[cfg(any(test, feature = "test-support"))]
    let lowbox = if faults.net_caps {
        lowbox_token_with_net(&restricted, &container, &capability)?
    } else {
        lowbox_token(&restricted, &container, &capability)?
    };
    drop(restricted);
    let core_user = core_user_sid();
    let token_dacl_ok = core_user
        .as_ref()
        .is_ok_and(|user| tighten_default_dacl(&lowbox, user).is_ok());
    let object_sd = sd_from_sddl(OBJECT_SDDL).ok();
    let proc_dacl = token_dacl_ok && object_sd.is_some();

    // 3. 三根管道（核心一端不可继承；子进程一端只在持锁期间可继承，创建后立即关闭）。
    let stdin = pipe(true).map_err(|error| spawn_error("pipes", &error))?;
    let stdout = pipe(false).map_err(|error| spawn_error("pipes", &error))?;
    let stderr = pipe(false).map_err(|error| spawn_error("pipes", &error))?;
    for end in [&stdin.child, &stdout.child, &stderr.child] {
        set_inheritable(end).map_err(|error| spawn_error("pipes", &error))?;
    }

    // 4. 作业。
    let job = create_job(spec)?;

    // 5. 缓解策略。
    let build = os_build();
    let form = faults
        .forced_form()
        .or_else(|| mitigation_form_for(build).value().copied())
        .unwrap_or(MitigationForm::Single);
    let cet_supported = form == MitigationForm::Double
        && build.is_some_and(|build| build >= FIRST_CET_BUILD)
        && cet_available();
    let mut values = [0u64; 2];
    let mut applied: Vec<(Mitigation, bool)> = Vec::with_capacity(Mitigation::ALL.len());
    for mitigation in Mitigation::ALL {
        let on = !spec.mitigations_off.contains(&mitigation);
        applied.push((mitigation, on));
        if !on || faults.dropped_mitigation() == Some(mitigation) {
            continue;
        }
        if mitigation == Mitigation::Cet && !cet_supported {
            continue;
        }
        let bits = mitigation_bits(mitigation);
        values[0] |= bits[0];
        values[1] |= bits[1];
    }
    if spec.microsoft_signed_only {
        values[0] |= mit::BLOCK_NON_MICROSOFT_BINARIES;
    }

    // 6. 创建进程。缓解策略被系统拒绝（参数错误、长度错误、不支持）时：先去掉 CET 再试，再不带缓解策略属性试一次，
    //    去掉的项记为“未施加”（加固项缺失，L3 → L2，规范第 4.10 节末条）。
    //    Server 2016（14393）每次都走到最后一步：那里用 lowbox 令牌创建进程时，只要带缓解策略属性就返回“参数无效”，
    //    与属性的取值无关（空值也拒绝；换成非 lowbox 的令牌则全部接受）。实机验证，规范第 5.8、17.4 节。
    let mut attempts = vec![Some(MitigationValue { values, form })];
    if values[1] != 0 {
        attempts.push(Some(MitigationValue {
            values: [values[0], 0],
            form,
        }));
    }
    attempts.push(None);

    let exe = wide_z_os(spec.exe.as_os_str());
    let cwd = wide_z_os(spec.runtime_dir.as_os_str());
    let env = environment_block(spec.env);
    let handles: [HANDLE; 3] = [raw(&stdin.child), raw(&stdout.child), raw(&stderr.child)];
    let job_list: [HANDLE; 1] = [raw(&job.job)];
    let lpac_value = ALL_APPLICATION_PACKAGES_OPT_OUT;
    let child_value = CHILD_PROCESS_RESTRICTED;
    let security = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: object_sd.as_ref().map_or(null_mut(), |sd| sd.0),
        bInheritHandle: 0,
    };
    let security_ptr: *const SECURITY_ATTRIBUTES = if object_sd.is_some() {
        &raw const security
    } else {
        null()
    };
    let mut flags = DETACHED_PROCESS | CREATE_UNICODE_ENVIRONMENT | EXTENDED_STARTUPINFO_PRESENT;
    if faults.create_suspended() {
        flags |= CREATE_SUSPENDED;
    }

    let mut used: Option<MitigationValue> = None;
    let mut info = PROCESS_INFORMATION::default();
    let mut last_failure = 0u32;
    let mut created = false;
    for (index, attempt) in attempts.iter().enumerate() {
        let count = 3 + u32::from(!faults.skip_lpac()) - u32::from(faults.skip_handle_list())
            + u32::from(attempt.is_some());
        let mut attributes = AttributeList::new(count)
            .map_err(|error| confinement("attributes", TOKEN_CAPS, error.raw_os_error()))?;
        let mitigation_storage = attempt.map(|value| value.values);
        // SAFETY: 每个取值都是本函数里的局部变量，在 CreateProcessAsUserW 返回之前一直存活；大小如实给出。
        let set = unsafe {
            (|| -> io::Result<()> {
                if !faults.skip_lpac() {
                    attributes.set(
                        PROC_THREAD_ATTRIBUTE_ALL_APPLICATION_PACKAGES_POLICY,
                        (&raw const lpac_value).cast(),
                        size_of::<u32>(),
                    )?;
                }
                attributes.set(
                    PROC_THREAD_ATTRIBUTE_JOB_LIST,
                    job_list.as_ptr().cast(),
                    size_of_val(&job_list),
                )?;
                if !faults.skip_handle_list() {
                    attributes.set(
                        PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
                        handles.as_ptr().cast(),
                        size_of_val(&handles),
                    )?;
                }
                if let (Some(value), Some(storage)) = (attempt, mitigation_storage.as_ref()) {
                    let size = match value.form {
                        MitigationForm::Single => size_of::<u64>(),
                        MitigationForm::Double => size_of::<[u64; 2]>(),
                    };
                    attributes.set(
                        PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY,
                        storage.as_ptr().cast(),
                        size,
                    )?;
                }
                attributes.set(
                    PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY,
                    (&raw const child_value).cast(),
                    size_of::<u32>(),
                )?;
                Ok(())
            })()
        };
        set.map_err(|error| confinement("attributes", TOKEN_CAPS, error.raw_os_error()))?;

        let mut startup = STARTUPINFOEXW::default();
        startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        startup.StartupInfo.hStdInput = handles[0];
        startup.StartupInfo.hStdOutput = handles[1];
        startup.StartupInfo.hStdError = handles[2];
        startup.lpAttributeList = attributes.as_ptr();
        let mut command = command_line(spec.exe, spec.args);
        // SAFETY: 全部字符串以 NUL 结尾并存活到调用返回；命令行缓冲区可写；环境块是 Unicode 双 NUL 结尾；
        // 启动信息带 EXTENDED_STARTUPINFO_PRESENT 与有效的属性表；安全属性为空或指向存活的描述符。
        let ok = unsafe {
            CreateProcessAsUserW(
                raw(&lowbox),
                exe.as_ptr(),
                command.as_mut_ptr(),
                security_ptr,
                security_ptr,
                1,
                flags,
                env.as_ptr().cast(),
                cwd.as_ptr(),
                (&raw const startup).cast::<STARTUPINFOW>(),
                &mut info,
            )
        };
        if ok != 0 {
            used = *attempt;
            created = true;
            break;
        }
        last_failure = last_error().raw_os_error().unwrap_or(0) as u32;
        let retryable = matches!(
            last_failure,
            ERROR_INVALID_PARAMETER | ERROR_BAD_LENGTH | ERROR_NOT_SUPPORTED
        );
        if attempt.is_none() || !retryable || index + 1 == attempts.len() {
            break;
        }
    }
    if !created {
        let os_error = Some(last_failure as i32);
        return Err(match last_failure {
            ERROR_FILE_NOT_FOUND
            | ERROR_PATH_NOT_FOUND
            | ERROR_DIRECTORY
            | ERROR_BAD_EXE_FORMAT
            | ERROR_EXE_MACHINE_TYPE_MISMATCH
            | ERROR_INVALID_NAME
            | ERROR_FILENAME_EXCED_RANGE => LaunchError::Spawn {
                step: "create_process",
                os_error,
            },
            _ => confinement("create_process", TOKEN_CAPS, os_error),
        });
    }

    // SAFETY: 创建成功时两个句柄是新打开的、只属于这里。
    let (process, thread) = unsafe { (owned(info.hProcess), owned(info.hThread)) };
    drop(stdin.child);
    drop(stdout.child);
    drop(stderr.child);

    // 实际传出去的缓解策略：被去掉的项记为未施加。
    let mitigations = applied
        .into_iter()
        .map(|(mitigation, on)| {
            let bits = mitigation_bits(mitigation);
            let sent = match used {
                None => false,
                Some(value) => {
                    let second_ok = bits[1] == 0
                        || (value.form == MitigationForm::Double && value.values[1] & bits[1] != 0);
                    (bits[0] == 0 || value.values[0] & bits[0] == bits[0]) && second_ok
                }
            };
            // CET 不受支持时按“系统没有这一项”处理（读回 Absent），施加与否看种类声明。
            let applied = if mitigation == Mitigation::Cet && !cet_supported {
                on && used.is_some()
            } else {
                on && (sent || faults.dropped_mitigation() == Some(mitigation))
            };
            (mitigation, applied)
        })
        .collect();

    // SAFETY: 只读进程级状态。
    let core_error_mode = unsafe { GetErrorMode() };
    let created_at = process_created(raw(&process)).unwrap_or(0);
    Ok(Confined {
        shared: Arc::new(Shared {
            process,
            job: job.job,
            killed: AtomicBool::new(false),
        }),
        thread,
        port: job.port,
        pid: info.dwProcessId,
        created_at,
        pipes: Some(WorkerPipes {
            stdin: File::from(stdin.parent),
            stdout: File::from(stdout.parent),
            stderr: File::from(stderr.parent),
        }),
        exit: None,
        memory_hit: AtomicBool::new(false),
        cpu_hit: AtomicBool::new(false),
        expect: Expected {
            container_sid: container,
            capability_sid: capability,
            dropped_admin: drop_admin,
            mitigations,
            cet_supported,
            proc_dacl,
            core_user: core_user.ok(),
            core_error_mode,
        },
    })
}

// ---------- 启动后的 worker ----------

/// 进程与作业句柄（强杀句柄与 worker 共用；作业句柄只要还有一个持有者，就不会因进程号复用误杀）。
struct Shared {
    process: OwnedHandle,
    job: OwnedHandle,
    killed: AtomicBool,
}

impl Shared {
    fn exited(&self) -> bool {
        // SAFETY: 进程句柄有效；超时 0 只查一次。
        unsafe { WaitForSingleObject(raw(&self.process), 0) == WAIT_OBJECT_0 }
    }

    fn kill(&self) {
        if self.exited() {
            return;
        }
        self.killed.store(true, Ordering::SeqCst);
        // SAFETY: 作业与进程句柄有效（创建时拿到的全权限句柄）；对已结束的进程或空作业是空操作。
        unsafe {
            TerminateJobObject(raw(&self.job), KILLED_EXIT_CODE);
            TerminateProcess(raw(&self.process), KILLED_EXIT_CODE);
        }
    }
}

/// 一个由 [`launch`] 启动的 worker。
pub(crate) struct Confined {
    shared: Arc<Shared>,
    thread: OwnedHandle,
    port: OwnedHandle,
    pid: u32,
    created_at: u64,
    pipes: Option<WorkerPipes>,
    exit: Option<ExitInfo>,
    memory_hit: AtomicBool,
    cpu_hit: AtomicBool,
    expect: Expected,
}

/// [`Confined`] 的跨线程强杀句柄。
#[derive(Clone)]
pub(crate) struct ConfinedKill {
    shared: Arc<Shared>,
}

impl ConfinedKill {
    pub(crate) fn kill(&self) {
        self.shared.kill();
    }
}

impl Confined {
    pub(crate) fn pid(&self) -> u32 {
        self.pid
    }

    pub(crate) fn take_stdio(&mut self) -> Option<WorkerPipes> {
        self.pipes.take()
    }

    pub(crate) fn kill(&self) {
        self.shared.kill();
    }

    pub(crate) fn kill_handle(&self) -> ConfinedKill {
        ConfinedKill {
            shared: Arc::clone(&self.shared),
        }
    }

    /// 取走完成端口上已到达的作业通知，记下本进程的内存超限与 CPU 时间超限。
    fn drain_job_messages(&self) {
        loop {
            let mut message = 0u32;
            let mut key = 0usize;
            let mut overlapped: *mut OVERLAPPED = null_mut();
            // SAFETY: 端口句柄有效；超时 0 不阻塞；输出参数都指向本地变量。进程类消息的 overlapped 字段是进程号。
            let ok = unsafe {
                GetQueuedCompletionStatus(
                    raw(&self.port),
                    &mut message,
                    &mut key,
                    &mut overlapped,
                    0,
                )
            };
            if ok == 0 {
                break;
            }
            let pid = overlapped as usize;
            if pid != self.pid as usize {
                continue;
            }
            match message {
                JOB_MSG_PROCESS_MEMORY_LIMIT => self.memory_hit.store(true, Ordering::SeqCst),
                JOB_MSG_END_OF_PROCESS_TIME => self.cpu_hit.store(true, Ordering::SeqCst),
                _ => {}
            }
        }
    }

    fn peak_memory(&self) -> Option<u64> {
        query_job_limits(raw(&self.shared.job))
            .ok()
            .map(|limits| limits.PeakProcessMemoryUsed as u64)
    }

    /// 进程已结束时记下结束情况。
    fn record_exit(&mut self) -> io::Result<ExitInfo> {
        let mut code = 0u32;
        // SAFETY: 进程句柄有效；输出参数指向本地变量。
        if unsafe { GetExitCodeProcess(raw(&self.shared.process), &mut code) } == 0 {
            return Err(last_error());
        }
        self.drain_job_messages();
        let info = ExitInfo {
            code: Some(code as i32),
            signal: None,
            killed_by_core: self.shared.killed.load(Ordering::SeqCst),
            peak_memory: self.peak_memory(),
        };
        self.exit = Some(info);
        Ok(info)
    }

    pub(crate) fn wait_timeout(&mut self, timeout: Duration) -> io::Result<Option<ExitInfo>> {
        if let Some(info) = self.exit {
            return Ok(Some(info));
        }
        let mut remaining = timeout;
        loop {
            // 不足 1 毫秒的非零时长按 1 毫秒等；超长时长分段等（INFINITE 不用）。
            let mut chunk = remaining.as_millis().min(u128::from(u32::MAX - 1)) as u32;
            if chunk == 0 && !remaining.is_zero() {
                chunk = 1;
            }
            // SAFETY: 进程句柄有效。
            let result = unsafe { WaitForSingleObject(raw(&self.shared.process), chunk) };
            match result {
                WAIT_OBJECT_0 => return self.record_exit().map(Some),
                WAIT_TIMEOUT => {
                    remaining = remaining.saturating_sub(Duration::from_millis(u64::from(chunk)));
                    if remaining.is_zero() {
                        return Ok(None);
                    }
                }
                _ => return Err(last_error()),
            }
        }
    }

    pub(crate) fn memory_limit_hit(&self) -> bool {
        self.drain_job_messages();
        self.memory_hit.load(Ordering::SeqCst)
    }

    pub(crate) fn cpu_limit_hit(&self) -> bool {
        self.drain_job_messages();
        self.cpu_hit.load(Ordering::SeqCst)
    }

    /// 强杀并回收（`Drop` 调它）。幂等。
    pub(crate) fn terminate_and_reap(&mut self) {
        if self.exit.is_some() {
            return;
        }
        self.shared.kill();
        let _ = self.wait_timeout(Duration::from_secs(10));
    }

    /// 外部读回（规范第 4.10 节）。
    pub(crate) fn readback(&self) -> Readback {
        Readback {
            windows: Some(self.windows_readback()),
            linux: None,
        }
    }

    fn windows_readback(&self) -> WindowsReadback {
        let process = raw(&self.shared.process);
        let job = raw(&self.shared.job);
        let expect = &self.expect;
        let token = open_process_token(process, TOKEN_QUERY).ok();
        let token = token.as_ref().map(raw);
        let with_token = |read: &dyn Fn(HANDLE) -> io::Result<bool>| match token {
            Some(token) => observed(read(token)),
            None => Observed::Unreadable,
        };
        let app_container =
            with_token(&|token| token_u32(token, TokenIsAppContainer).map(|value| value != 0));
        let container_sid_matches = with_token(&|token| {
            Ok(token_container_sid(token)?.as_ref() == Some(&expect.container_sid))
        });
        let capabilities_exact = with_token(&|token| {
            let caps = token_groups(token, TokenCapabilities)?;
            Ok(caps.len() == 1 && caps[0].0 == expect.capability_sid)
        });
        let lpac = with_token(&token_has_lpac_marker);
        let restricted_sids_exact = with_token(&|token| {
            let sids = token_groups(token, TokenRestrictedSids)?;
            let everyone = sid_everyone();
            let users = sid_users();
            Ok(sids.len() == 2
                && sids.iter().any(|(sid, _)| *sid == everyone)
                && sids.iter().any(|(sid, _)| *sid == users))
        });
        let (admin_deny_only, privileges_minimal) = if expect.dropped_admin {
            (
                with_token(&|token| {
                    let groups = token_groups(token, TokenGroups)?;
                    let admins = [sid_administrators(), sid_local_admin_member()];
                    Ok(!groups.iter().any(|(sid, attributes)| {
                        admins.contains(sid) && attributes & SE_GROUP_ENABLED != 0
                    }))
                }),
                with_token(&|token| {
                    Ok(token_privileges(token)?
                        .iter()
                        .all(|luid| *luid == (SE_CHANGE_NOTIFY_PRIVILEGE, 0)))
                }),
            )
        } else {
            (Observed::Absent, Observed::Absent)
        };

        let mut in_job = 0i32;
        // SAFETY: 进程与作业句柄有效；输出参数指向本地变量。
        let in_job = if unsafe { IsProcessInJob(process, job, &mut in_job) } != 0 {
            Observed::Value(in_job != 0)
        } else {
            Observed::Unreadable
        };
        let limits = query_job_limits(job).ok();
        let flags = limits.map(|limits| limits.BasicLimitInformation.LimitFlags);
        let limit_value =
            |read: &dyn Fn(&JOBOBJECT_EXTENDED_LIMIT_INFORMATION) -> Observed<u64>| {
                limits.as_ref().map_or(Observed::Unreadable, read)
            };
        let job_kill_on_close = flags.map_or(Observed::Unreadable, |flags| {
            Observed::Value(flags & JOB_LIMIT_KILL_ON_JOB_CLOSE != 0)
        });
        let job_breakaway_allowed = flags.map_or(Observed::Unreadable, |flags| {
            Observed::Value(flags & (JOB_LIMIT_BREAKAWAY_OK | JOB_LIMIT_SILENT_BREAKAWAY_OK) != 0)
        });
        // 没有设这项限额时读回“无上限”（u32::MAX、u64::MAX），与期望值必然不符。
        let job_active_process_limit = limits.as_ref().map_or(Observed::Unreadable, |limits| {
            Observed::Value(
                if limits.BasicLimitInformation.LimitFlags & JOB_LIMIT_ACTIVE_PROCESS != 0 {
                    limits.BasicLimitInformation.ActiveProcessLimit
                } else {
                    u32::MAX
                },
            )
        });
        let job_process_memory_limit = limit_value(&|limits| {
            Observed::Value(
                if limits.BasicLimitInformation.LimitFlags & JOB_LIMIT_PROCESS_MEMORY != 0 {
                    limits.ProcessMemoryLimit as u64
                } else {
                    u64::MAX
                },
            )
        });
        let job_process_time_limit_100ns = limit_value(&|limits| {
            Observed::Value(
                if limits.BasicLimitInformation.LimitFlags & JOB_LIMIT_PROCESS_TIME != 0 {
                    u64::try_from(limits.BasicLimitInformation.PerProcessUserTimeLimit).unwrap_or(0)
                } else {
                    u64::MAX
                },
            )
        });
        let job_ui_restrictions = observed(query_job_ui(job));
        let child_process_blocked =
            child_policy_readback(policy_flags(process, ProcessChildProcessPolicy), os_build());
        let mitigations = expect
            .mitigations
            .iter()
            .map(|&(mitigation, applied)| {
                (
                    mitigation,
                    HardeningCheck {
                        applied,
                        observed: observe_mitigation(process, mitigation, expect.cet_supported),
                    },
                )
            })
            .collect();
        let proc_dacl = HardeningCheck {
            applied: expect.proc_dacl,
            observed: match (
                object_dacl_only_system(process),
                object_dacl_only_system(raw(&self.thread)),
                token
                    .zip(expect.core_user.as_ref())
                    .map(|(token, user)| token_default_dacl_tight(token, user)),
            ) {
                (Ok(a), Ok(b), Some(Ok(c))) => Observed::Value(a && b && c),
                _ => Observed::Unreadable,
            },
        };
        let job_die = HardeningCheck {
            applied: true,
            observed: flags.map_or(Observed::Unreadable, |flags| {
                Observed::Value(flags & JOB_LIMIT_DIE_ON_UNHANDLED_EXCEPTION != 0)
            }),
        };
        let error_mode = HardeningCheck {
            applied: true,
            observed: observed(
                process_error_mode(process)
                    .map(|mode| mode & expect.core_error_mode == expect.core_error_mode),
            ),
        };
        WindowsReadback {
            app_container,
            container_sid_matches,
            capabilities_exact,
            lpac,
            restricted_sids_exact,
            admin_deny_only,
            privileges_minimal,
            in_job,
            job_kill_on_close,
            job_breakaway_allowed,
            job_active_process_limit,
            job_ui_restrictions,
            job_process_memory_limit,
            job_process_time_limit_100ns,
            child_process_blocked,
            mitigations,
            proc_dacl,
            job_die,
            error_mode,
        }
    }
}

fn query_job_limits(job: HANDLE) -> io::Result<JOBOBJECT_EXTENDED_LIMIT_INFORMATION> {
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    let mut returned = 0u32;
    // SAFETY: 作业句柄有效；输出缓冲区是按类别大小的本地变量。
    if unsafe {
        QueryInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            (&raw mut limits).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            &mut returned,
        )
    } == 0
    {
        return Err(last_error());
    }
    Ok(limits)
}

fn query_job_ui(job: HANDLE) -> io::Result<u32> {
    let mut ui = JOBOBJECT_BASIC_UI_RESTRICTIONS::default();
    let mut returned = 0u32;
    // SAFETY: 同上。
    if unsafe {
        QueryInformationJobObject(
            job,
            JobObjectBasicUIRestrictions,
            (&raw mut ui).cast(),
            size_of::<JOBOBJECT_BASIC_UI_RESTRICTIONS>() as u32,
            &mut returned,
        )
    } == 0
    {
        return Err(last_error());
    }
    Ok(ui.UIRestrictionsClass)
}

/// 读一项缓解策略的标志位（这些策略的结构都是一个 32 位标志字）。
fn policy_flags(process: HANDLE, policy: PROCESS_MITIGATION_POLICY) -> io::Result<u32> {
    let mut flags = 0u32;
    // SAFETY: 进程句柄有效；缓冲区是 4 字节的本地变量。
    if unsafe {
        GetProcessMitigationPolicy(process, policy, (&raw mut flags).cast(), size_of::<u32>())
    } == 0
    {
        return Err(last_error());
    }
    Ok(flags)
}

/// 目标进程是 64 位原生进程（不在 WOW64 里）。
fn native_64bit(process: HANDLE) -> io::Result<bool> {
    let mut wow64 = 0i32;
    // SAFETY: 进程句柄有效；输出参数指向本地变量。
    if unsafe { IsWow64Process(process, &mut wow64) } == 0 {
        return Err(last_error());
    }
    Ok(cfg!(target_pointer_width = "64") && wow64 == 0)
}

/// 一项缓解策略的读回。
///
/// - 堆损坏即终止没有外部读回接口；64 位原生进程系统恒开（不能关闭），以“目标是 64 位原生进程”作为读回。
/// - CET：系统或 CPU 不支持时为 [`Observed::Absent`]。
fn observe_mitigation(
    process: HANDLE,
    mitigation: Mitigation,
    cet_supported: bool,
) -> Observed<bool> {
    let bit = |policy: PROCESS_MITIGATION_POLICY, mask: u32| {
        observed(policy_flags(process, policy).map(|flags| flags & mask == mask))
    };
    match mitigation {
        Mitigation::Win32k => bit(ProcessSystemCallDisablePolicy, 0b1),
        Mitigation::DynamicCode => bit(ProcessDynamicCodePolicy, 0b1),
        Mitigation::StrictHandle => bit(ProcessStrictHandleCheckPolicy, 0b1),
        Mitigation::ExtensionPoint => bit(ProcessExtensionPointDisablePolicy, 0b1),
        Mitigation::Font => bit(ProcessFontDisablePolicy, 0b1),
        Mitigation::ImageRemote => bit(ProcessImageLoadPolicy, 0b01),
        Mitigation::ImageLowIl => bit(ProcessImageLoadPolicy, 0b10),
        // 自底向上、强制重定位、高熵三位都要在。
        Mitigation::Aslr => bit(ProcessASLRPolicy, 0b111),
        Mitigation::HeapTerminate => observed(native_64bit(process)),
        Mitigation::Cfg => bit(ProcessControlFlowGuardPolicy, 0b1),
        Mitigation::Cet => {
            if cet_supported {
                bit(ProcessUserShadowStackPolicy, 0b1)
            } else {
                Observed::Absent
            }
        }
    }
}

/// 目标进程的错误模式（与 `GetErrorMode` 同义：内核存的“硬错误模式”里 `SEM_FAILCRITICALERRORS` 一位是反的）。
fn process_error_mode(process: HANDLE) -> io::Result<u32> {
    let mut raw_mode = 0u32;
    // SAFETY: 进程句柄有效（带查询权限）；缓冲区是 4 字节的本地变量。
    let status = unsafe {
        NtQueryInformationProcess(
            process,
            ProcessDefaultHardErrorMode,
            (&raw mut raw_mode).cast(),
            size_of::<u32>() as u32,
            null_mut(),
        )
    };
    if status != 0 {
        return Err(nt_error(status));
    }
    Ok(raw_mode ^ SEM_FAILCRITICALERRORS)
}

// ======================================================================
// 静态探测
// ======================================================================

/// 系统认识 LPAC 的进程属性：在一个只有一项的属性表里设置它，`ERROR_NOT_SUPPORTED` 即不支持。不创建进程。
fn lpac_attribute_supported() -> Observed<bool> {
    let Ok(mut attributes) = AttributeList::new(1) else {
        return Observed::Unreadable;
    };
    let value = ALL_APPLICATION_PACKAGES_OPT_OUT;
    // SAFETY: 取值是本地变量，属性表随即丢弃，不用于创建进程。
    let result = unsafe {
        attributes.set(
            PROC_THREAD_ATTRIBUTE_ALL_APPLICATION_PACKAGES_POLICY,
            (&raw const value).cast(),
            size_of::<u32>(),
        )
    };
    match result {
        Ok(()) => Observed::Value(true),
        Err(error) if error.raw_os_error() == Some(ERROR_NOT_SUPPORTED as i32) => {
            Observed::Value(false)
        }
        Err(_) => Observed::Unreadable,
    }
}

/// 静态探测（规范第 4.11 节）。只读，不写任何文件。
pub(crate) fn probe() -> CapabilityProbe {
    CapabilityProbe {
        platform: Platform::Windows,
        windows: Some(WindowsProbe {
            lowbox_api: Observed::Value(lowbox_api().is_some()),
            lpac: lpac_attribute_supported(),
            derive_capability_api: Observed::Value(
                proc_address("kernelbase.dll", c"DeriveCapabilitySidsFromName").is_some(),
            ),
            mitigation_form: mitigation_form_for(os_build()),
            admin_enabled: observed(admin_enabled()),
        }),
        linux: None,
    }
}

// ======================================================================
// WER（规范第 3.6、15.1 节）
// ======================================================================

/// 当前用户对 `name` 的排除登记存在（DWORD 值 1）。键或值不存在为 `false`；值不是 DWORD 也按不存在。
fn wer_excluded(name: &str) -> io::Result<bool> {
    let key = wide_z(WER_EXCLUDED_KEY);
    let value = wide_z(name);
    let mut data = 0u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: 字符串以 NUL 结尾；输出缓冲区是 4 字节的本地变量，大小如实给出。
    let code = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&raw mut data).cast(),
            &mut size,
        )
    };
    match code {
        ERROR_SUCCESS => Ok(data == 1),
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND | ERROR_UNSUPPORTED_TYPE => Ok(false),
        other => Err(win32(other)),
    }
}

pub(crate) fn wer_exclusion_status(names: &[&str]) -> io::Result<Vec<(String, bool)>> {
    names
        .iter()
        .map(|name| Ok(((*name).to_string(), wer_excluded(name)?)))
        .collect()
}

pub(crate) fn register_wer_exclusion(names: &[&str]) -> io::Result<RegisterOutcome> {
    let mut existed = 0usize;
    let mut created = 0usize;
    for name in names {
        if wer_excluded(name)? {
            existed += 1;
            continue;
        }
        let text = wide_z(name);
        // SAFETY: 名字以 NUL 结尾；FALSE = 只限当前用户（HKCU）。
        let hresult = unsafe { WerAddExcludedApplication(text.as_ptr(), 0) };
        if hresult < 0 {
            return Err(hresult_error(hresult));
        }
        if !wer_excluded(name)? {
            return Err(io::Error::other("WER 排除登记写入后读回仍缺失"));
        }
        created += 1;
    }
    Ok(match (existed, created) {
        (_, 0) => RegisterOutcome::Exists,
        (0, _) => RegisterOutcome::Created,
        _ => RegisterOutcome::Repaired,
    })
}

pub(crate) fn unregister_wer_exclusion(names: &[&str]) -> io::Result<usize> {
    let mut removed = 0usize;
    for name in names {
        if !wer_excluded(name)? {
            continue;
        }
        let text = wide_z(name);
        // SAFETY: 名字以 NUL 结尾；FALSE = 只限当前用户。
        let hresult = unsafe { WerRemoveExcludedApplication(text.as_ptr(), 0) };
        if hresult < 0 {
            return Err(hresult_error(hresult));
        }
        removed += 1;
    }
    if removed > 0 {
        delete_excluded_key_if_empty()?;
    }
    Ok(removed)
}

/// `ExcludedApplications` 键没有值也没有子键时删掉它（规范第 15.1 节“卸载撤销”）。
fn delete_excluded_key_if_empty() -> io::Result<()> {
    let path = wide_z(WER_EXCLUDED_KEY);
    let Some(key) = open_key(HKEY_CURRENT_USER, &path, KEY_READ)? else {
        return Ok(());
    };
    let mut subkeys = 0u32;
    let mut values = 0u32;
    // SAFETY: 键已打开；只取两个计数，其余输出为空。
    let code = unsafe {
        RegQueryInfoKeyW(
            key.0,
            null_mut(),
            null_mut(),
            null(),
            &mut subkeys,
            null_mut(),
            null_mut(),
            &mut values,
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
        )
    };
    drop(key);
    if code != ERROR_SUCCESS {
        return Err(win32(code));
    }
    if subkeys == 0 && values == 0 {
        // SAFETY: 路径以 NUL 结尾；只删当前用户下这一个空键。
        let code = unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, path.as_ptr()) };
        if code != ERROR_SUCCESS && code != ERROR_FILE_NOT_FOUND {
            return Err(win32(code));
        }
    }
    Ok(())
}

/// 打开注册表键；不存在为 `Ok(None)`。
fn open_key(root: HKEY, path: &[u16], access: u32) -> io::Result<Option<RegKey>> {
    let mut key: HKEY = null_mut();
    // SAFETY: 路径以 NUL 结尾；成功时 key 交给 RegKey。
    let code = unsafe { RegOpenKeyExW(root, path.as_ptr(), 0, access, &mut key) };
    match code {
        ERROR_SUCCESS => Ok(Some(RegKey(key))),
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Ok(None),
        other => Err(win32(other)),
    }
}

/// 读一个注册表值：字符串或 DWORD。不存在为 `Ok(None)`。
enum RegValue {
    Text(String),
    Number(u32),
    Other,
}

fn read_value(key: &RegKey, name: &str) -> io::Result<Option<RegValue>> {
    let name = wide_z(name);
    let mut kind = 0u32;
    let mut size = 0u32;
    // SAFETY: 第一次调用只取类型与长度。
    let code = unsafe {
        RegQueryValueExW(
            key.0,
            name.as_ptr(),
            null(),
            &mut kind,
            null_mut(),
            &mut size,
        )
    };
    match code {
        ERROR_SUCCESS | ERROR_MORE_DATA => {}
        ERROR_FILE_NOT_FOUND => return Ok(None),
        other => return Err(win32(other)),
    }
    let mut buffer = vec![0u16; (size as usize).div_ceil(2) + 1];
    let mut size = (buffer.len() * 2) as u32;
    // SAFETY: 缓冲区大小如实给出，2 字节对齐（DWORD 读取时按字节拷出）。
    let code = unsafe {
        RegQueryValueExW(
            key.0,
            name.as_ptr(),
            null(),
            &mut kind,
            buffer.as_mut_ptr().cast(),
            &mut size,
        )
    };
    match code {
        ERROR_SUCCESS => {}
        ERROR_FILE_NOT_FOUND => return Ok(None),
        other => return Err(win32(other)),
    }
    Ok(Some(match kind {
        REG_SZ | REG_EXPAND_SZ => {
            let units = &buffer[..(size as usize / 2).min(buffer.len())];
            RegValue::Text(String::from_utf16_lossy(until_nul(units)))
        }
        REG_DWORD if size >= 4 => {
            let low = u32::from(buffer[0]);
            let high = u32::from(buffer[1]);
            RegValue::Number(low | (high << 16))
        }
        _ => RegValue::Other,
    }))
}

/// 一处 `AeDebug` 键（规范第 3.6 节）。键不存在时两项都是 `false`。
fn read_aedebug(path: &str) -> Observed<AeDebug> {
    let path = wide_z(path);
    let key = match open_key(HKEY_LOCAL_MACHINE, &path, KEY_READ | KEY_WOW64_64KEY) {
        Ok(Some(key)) => key,
        Ok(None) => return Observed::Value(AeDebug::default()),
        Err(_) => return Observed::Unreadable,
    };
    let debugger = match read_value(&key, "Debugger") {
        Ok(Some(RegValue::Text(text))) => !text.trim().is_empty(),
        Ok(Some(_)) => true,
        Ok(None) => false,
        Err(_) => return Observed::Unreadable,
    };
    let auto = match read_value(&key, "Auto") {
        Ok(Some(RegValue::Text(text))) => text.trim() == "1",
        Ok(Some(RegValue::Number(number))) => number == 1,
        Ok(Some(RegValue::Other) | None) => false,
        Err(_) => return Observed::Unreadable,
    };
    Observed::Value(AeDebug {
        debugger_set: debugger,
        auto,
    })
}

fn key_exists(root: HKEY, path: &str) -> Observed<bool> {
    observed(open_key(root, &wide_z(path), KEY_READ | KEY_WOW64_64KEY).map(|key| key.is_some()))
}

/// 读回一个 LocalDumps 键：存在为 `true`，不存在为 `false`，读不到为 [`Observed::Unreadable`]。
fn present(read: io::Result<Option<u32>>) -> Observed<bool> {
    match read {
        Ok(found) => Observed::Value(found.is_some()),
        Err(_) => Observed::Unreadable,
    }
}

/// 机器级转储配置（规范第 3.6 节“机器级配置的检测”）。只读。
pub(crate) fn machine_dump_config(worker_exe_names: &[&str]) -> MachineDumpConfig {
    let local_dumps_per_exe = worker_exe_names
        .iter()
        .map(|name| {
            let valid = !name.is_empty() && !name.contains(['\\', '/', '\0']);
            let observed = if valid {
                present(crate::win::local_dumps_for(name))
            } else {
                Observed::Unreadable
            };
            ((*name).to_string(), observed)
        })
        .collect();
    MachineDumpConfig {
        local_dumps_global: present(crate::win::local_dumps_global()),
        local_dumps_per_exe,
        aedebug_64: read_aedebug(AEDEBUG_64_KEY),
        aedebug_32: read_aedebug(AEDEBUG_32_KEY),
        wer_policy_present: key_exists(HKEY_LOCAL_MACHINE, WER_POLICY_KEY),
    }
}

// ---------- WerFault（规范第 7.6 节，T10、W3） ----------

/// 父进程是该 worker、创建时间不早于它的 WerFault（三条都满足，防进程号复用误杀）：每项是打开的句柄与创建时间。
fn wer_faults_of(worker: &Confined) -> Vec<(OwnedHandle, u64)> {
    let mut found = Vec::new();
    // SAFETY: 标准的 ToolHelp 进程枚举；快照句柄交给 OwnedHandle；结构体大小已填写。
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE || snapshot.is_null() {
            return found;
        }
        let snapshot = owned(snapshot);
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..PROCESSENTRY32W::default()
        };
        let mut more = Process32FirstW(raw(&snapshot), &mut entry) != 0;
        while more {
            let name = String::from_utf16_lossy(until_nul(&entry.szExeFile));
            let is_wer = name.eq_ignore_ascii_case("WerFault.exe")
                || name.eq_ignore_ascii_case("WerFaultSecure.exe");
            if is_wer && entry.th32ParentProcessID == worker.pid {
                let handle = OpenProcess(
                    PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE,
                    0,
                    entry.th32ProcessID,
                );
                if !handle.is_null() {
                    let handle = owned(handle);
                    if let Ok(created) = process_created(raw(&handle))
                        && created >= worker.created_at
                    {
                        found.push((handle, created));
                    }
                }
            }
            more = Process32NextW(raw(&snapshot), &mut entry) != 0;
        }
    }
    found
}

pub(crate) fn reap_wer_fault(worker: &Confined) -> usize {
    wer_faults_of(worker)
        .iter()
        // SAFETY: 句柄带 PROCESS_TERMINATE，是刚按三条匹配条件打开的 WerFault。
        .filter(|(handle, _)| unsafe { TerminateProcess(raw(handle), 1) } != 0)
        .count()
}

pub(crate) fn hung_wer_fault(worker: &Confined, older_than: Duration) -> bool {
    let now = now_filetime();
    let threshold = u64::try_from(older_than.as_nanos() / 100).unwrap_or(u64::MAX);
    wer_faults_of(worker)
        .iter()
        .any(|(_, created)| now.saturating_sub(*created) > threshold)
}

// ======================================================================
// 卷与 runtime 子目录（规范第 3.3、3.8 节）
// ======================================================================

/// 只在本线程关掉“请插入磁盘”一类的系统对话框，作用域结束时恢复。
struct QuietErrors(u32);

impl QuietErrors {
    fn new() -> Self {
        let mut old = 0u32;
        // SAFETY: 只改当前线程的错误模式；输出参数指向本地变量。
        unsafe { SetThreadErrorMode(SEM_FAILCRITICALERRORS, &mut old) };
        Self(old)
    }
}

impl Drop for QuietErrors {
    fn drop(&mut self) {
        // SAFETY: 恢复进入时的线程错误模式。
        unsafe { SetThreadErrorMode(self.0, null_mut()) };
    }
}

/// 根目录的文件系统名与“支持持久访问控制”标志。网络驱动器不查（断开的映射驱动器会让它卡住）。
fn volume_details(root: &[u16], remote: bool) -> (Observed<String>, Observed<bool>) {
    if remote {
        return (Observed::Unreadable, Observed::Unreadable);
    }
    let mut fs_name = [0u16; 64];
    let mut flags = 0u32;
    // SAFETY: 根路径以 NUL 结尾并以反斜杠结束；缓冲区长度如实给出。
    let ok = unsafe {
        GetVolumeInformationW(
            root.as_ptr(),
            null_mut(),
            0,
            null_mut(),
            null_mut(),
            &mut flags,
            fs_name.as_mut_ptr(),
            fs_name.len() as u32,
        )
    };
    if ok == 0 {
        return (Observed::Unreadable, Observed::Unreadable);
    }
    (
        Observed::Value(String::from_utf16_lossy(until_nul(&fs_name))),
        Observed::Value(flags & FILE_PERSISTENT_ACLS != 0),
    )
}

fn drive_type(root: &[u16]) -> u32 {
    // SAFETY: 根路径以 NUL 结尾。
    unsafe { GetDriveTypeW(root.as_ptr()) }
}

pub(crate) fn volume_roots() -> io::Result<Vec<VolumeRoot>> {
    let _quiet = QuietErrors::new();
    let mut roots: Vec<VolumeRoot> = Vec::new();
    let push = |path: OsString, roots: &mut Vec<VolumeRoot>| {
        let path_buf = PathBuf::from(&path);
        if roots.iter().any(|root| root.path == path_buf) {
            return;
        }
        let wide = wide_z_os(&path);
        let kind = drive_type(&wide);
        if kind == DRIVE_NO_ROOT_DIR {
            return;
        }
        let (fs_name, persistent_acls) = volume_details(&wide, kind == DRIVE_REMOTE);
        roots.push(VolumeRoot {
            path: path_buf,
            fs_name,
            persistent_acls,
        });
    };

    // 1. 每个盘符的根。
    let mut buffer = vec![0u16; 512];
    loop {
        // SAFETY: 缓冲区长度如实给出（字符数，不含结尾 NUL）。
        let needed =
            unsafe { GetLogicalDriveStringsW(buffer.len() as u32 - 1, buffer.as_mut_ptr()) };
        if needed == 0 {
            return Err(last_error());
        }
        if (needed as usize) < buffer.len() {
            break;
        }
        buffer = vec![0u16; needed as usize + 2];
    }
    for drive in multi_sz(&buffer) {
        push(drive, &mut roots);
    }

    // 2. 每个卷的其他挂载路径；没有挂载路径的卷用卷 GUID 路径。
    let mut name = [0u16; 64];
    // SAFETY: 缓冲区长度如实给出；成功时返回的查找句柄用 FindVolumeClose 关闭。
    let find = unsafe { FindFirstVolumeW(name.as_mut_ptr(), name.len() as u32) };
    if find != INVALID_HANDLE_VALUE {
        loop {
            let volume = until_nul(&name).to_vec();
            let mut paths = vec![0u16; 256];
            let mut needed = 0u32;
            let mut volume_z = volume.clone();
            volume_z.push(0);
            // SAFETY: 卷名以 NUL 结尾；缓冲区长度如实给出；ERROR_MORE_DATA 时按 needed 重试一次。
            let mut ok = unsafe {
                GetVolumePathNamesForVolumeNameW(
                    volume_z.as_ptr(),
                    paths.as_mut_ptr(),
                    paths.len() as u32,
                    &mut needed,
                )
            };
            if ok == 0 && last_error().raw_os_error() == Some(ERROR_MORE_DATA as i32) {
                paths = vec![0u16; needed as usize + 2];
                // SAFETY: 同上。
                ok = unsafe {
                    GetVolumePathNamesForVolumeNameW(
                        volume_z.as_ptr(),
                        paths.as_mut_ptr(),
                        paths.len() as u32,
                        &mut needed,
                    )
                };
            }
            let mounted = if ok != 0 {
                multi_sz(&paths)
            } else {
                Vec::new()
            };
            if mounted.is_empty() {
                push(OsString::from_wide(&volume), &mut roots);
            } else {
                for path in mounted {
                    push(path, &mut roots);
                }
            }
            // SAFETY: 查找句柄有效；缓冲区长度如实给出。
            if unsafe { FindNextVolumeW(find, name.as_mut_ptr(), name.len() as u32) } == 0 {
                break;
            }
        }
        // SAFETY: 查找句柄由 FindFirstVolumeW 打开，只关闭一次。
        unsafe { FindVolumeClose(find) };
    }
    Ok(roots)
}

/// `\\?\C:\` → `C:\`，`\\?\UNC\srv\share\` → `\\srv\share\`；卷 GUID 路径（`\\?\Volume{…}\`）原样保留。
fn strip_verbatim(path: OsString) -> PathBuf {
    let units: Vec<u16> = path.encode_wide().collect();
    let text = String::from_utf16_lossy(&units);
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        let mut out: Vec<u16> = r"\\".encode_utf16().collect();
        out.extend(rest.encode_utf16());
        return PathBuf::from(OsString::from_wide(&out));
    }
    if let Some(rest) = text.strip_prefix(r"\\?\")
        && rest.len() >= 2
        && rest.as_bytes()[1] == b':'
    {
        return PathBuf::from(OsString::from_wide(&units[4..]));
    }
    PathBuf::from(OsString::from_wide(&units))
}

pub(crate) fn volume_root_of(path: &Path) -> io::Result<PathBuf> {
    let final_path = std::fs::canonicalize(path)?;
    let wide = wide_z_os(final_path.as_os_str());
    let mut buffer = vec![0u16; wide.len() + 64];
    // SAFETY: 输入以 NUL 结尾；输出缓冲区不短于输入（卷根不会比路径本身长）。
    if unsafe { GetVolumePathNameW(wide.as_ptr(), buffer.as_mut_ptr(), buffer.len() as u32) } == 0 {
        return Err(last_error());
    }
    Ok(strip_verbatim(OsString::from_wide(until_nul(&buffer))))
}

/// 把通用访问位映射到文件的具体访问位。
fn map_generic(mask: u32) -> u32 {
    let mut mapped = mask & 0x0FFF_FFFF;
    if mask & GENERIC_READ != 0 {
        mapped |= FILE_GENERIC_READ;
    }
    if mask & GENERIC_EXECUTE != 0 {
        mapped |= FILE_GENERIC_EXECUTE;
    }
    if mask & GENERIC_WRITE != 0 {
        mapped |= FILE_WRITE_BITS;
    }
    if mask & GENERIC_ALL != 0 {
        mapped |= 0x001F_01FF;
    }
    mapped
}

/// 按 DACL 快照算某个 SID 直接得到的权限（只看显式写出这个 SID 的 ACE，不算组成员关系；仅继承的 ACE 不作用于目录本身）。
fn rights_for(snapshot: &crate::eval::AclSnapshot, sid: &str) -> u32 {
    let mut granted = 0u32;
    let mut denied = 0u32;
    for ace in &snapshot.aces {
        if ace.flags & INHERIT_ONLY_ACE != 0 || ace.sid != sid {
            continue;
        }
        match ace.ace_type {
            ACCESS_ALLOWED_ACE_TYPE => granted |= map_generic(ace.mask),
            ACCESS_DENIED_ACE_TYPE => denied |= map_generic(ace.mask),
            _ => {}
        }
    }
    granted & !denied
}

/// 读、列目录与执行（遍历）两位都在。
fn can_read(rights: u32) -> bool {
    rights & (FILE_LIST_DIRECTORY | FILE_TRAVERSE) == FILE_LIST_DIRECTORY | FILE_TRAVERSE
}

pub(crate) fn runtime_dir_status(runtime_dir: &Path, capability_name: &str) -> RuntimeDirStatus {
    let capability = capability_sid(capability_name).map(|sid| sid.to_sid_string());
    let snapshot = crate::win::read_snapshot(runtime_dir);
    let capability_read = match (&capability, &snapshot) {
        (Ok(capability), Ok(snapshot)) => {
            Observed::Value(can_read(rights_for(snapshot, capability)))
        }
        _ => Observed::Unreadable,
    };
    let restricted_read = match &snapshot {
        Ok(snapshot) => Observed::Value(
            can_read(rights_for(snapshot, &sid_users().to_sid_string()))
                || can_read(rights_for(snapshot, &sid_everyone().to_sid_string())),
        ),
        Err(_) => Observed::Unreadable,
    };
    // 运行时 capability SID 出现在任何一级上级目录的 DACL 里（含继承下来的）。上级目录读不到的跳过。
    let granted_on_ancestor = match &capability {
        Ok(capability) => Observed::Value(runtime_dir.ancestors().skip(1).any(|ancestor| {
            crate::win::read_snapshot(ancestor)
                .is_ok_and(|snapshot| snapshot.aces.iter().any(|ace| ace.sid == *capability))
        })),
        Err(_) => Observed::Unreadable,
    };
    RuntimeDirStatus {
        capability_read,
        restricted_read,
        granted_on_ancestor,
    }
}

/// 授予 `runtime` 子目录的读权限：运行时 capability SID 与 Users 读、列目录、执行，子目录与文件继承。不动上级目录。
pub(crate) fn grant_runtime_dir(runtime_dir: &Path, capability_name: &str) -> io::Result<()> {
    if !runtime_dir.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "runtime 目录不存在",
        ));
    }
    let capability = capability_sid(capability_name)?;
    let users = sid_users();
    let target = wide_z_os(runtime_dir.as_os_str());
    let mut dacl: *mut ACL = null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
    // SAFETY: 路径以 NUL 结尾；旧 DACL 指向 descriptor 内部（descriptor 交给 LocalMem）；新 DACL 由 LocalAlloc 分配，
    // 交给 LocalMem；两个 SID 在调用期间存活。
    unsafe {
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
        let descriptor = LocalMem(descriptor);
        let mut control = 0u16;
        let mut revision = 0u32;
        if GetSecurityDescriptorControl(descriptor.0, &mut control, &mut revision) == 0 {
            return Err(last_error());
        }
        let mut entries: [EXPLICIT_ACCESS_W; 2] = std::mem::zeroed();
        for (entry, sid) in entries.iter_mut().zip([&capability, &users]) {
            entry.grfAccessPermissions = FILE_GENERIC_READ | FILE_GENERIC_EXECUTE;
            entry.grfAccessMode = GRANT_ACCESS;
            entry.grfInheritance = SUB_CONTAINERS_AND_OBJECTS_INHERIT;
            BuildTrusteeWithSidW(&mut entry.Trustee, sid.as_psid());
        }
        let mut new_dacl: *mut ACL = null_mut();
        let code = SetEntriesInAclW(entries.len() as u32, entries.as_ptr(), dacl, &mut new_dacl);
        if code != ERROR_SUCCESS {
            return Err(win32(code));
        }
        let new_dacl = LocalMem(new_dacl.cast());
        // SE_DACL_PROTECTED（0x1000）：保持原来的继承方式。
        let protection = if control & 0x1000 != 0 {
            PROTECTED_DACL_SECURITY_INFORMATION
        } else {
            UNPROTECTED_DACL_SECURITY_INFORMATION
        };
        let code = SetNamedSecurityInfoW(
            target.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | protection,
            null_mut(),
            null_mut(),
            new_dacl.0.cast(),
            null(),
        );
        if code != ERROR_SUCCESS {
            return Err(win32(code));
        }
    }
    Ok(())
}

// ======================================================================
// worker 一侧
// ======================================================================

/// `main` 第一行：进程加固。Windows 上各步骤失败不致命（D 靠 WER 排除登记，错误模式继承自核心）。
pub(crate) fn confine_first_line() -> Result<(), ConfineError> {
    let _report = crate::harden::harden_process();
    Ok(())
}

/// 内核的 I/O 状态块（Status 与指针共用第一个字）。`information` 只占位。
#[allow(dead_code)]
#[repr(C)]
#[derive(Default)]
struct IoStatus {
    status: usize,
    information: usize,
}

impl IoStatus {
    fn status(&self) -> i32 {
        self.status as u32 as i32
    }
}

/// 一次挂起中的 AFD 控制请求用到的全部内存（AFD 的控制码是“两者皆非”方式，驱动直接读写调用方的缓冲区，
/// 所以输入、输出与状态块在请求完成之前都必须有效）。
#[repr(C)]
struct AfdRequest {
    status: IoStatus,
    input: [u8; 40],
    output: [u8; 64],
}

/// 一个直接向 AFD 要来的 TCP 端点（规范第 4.3 节“worker 的网络自检”）。
struct AfdEndpoint {
    file: OwnedHandle,
    event: OwnedHandle,
}

type NtDeviceIoControlFile = unsafe extern "system" fn(
    HANDLE,
    HANDLE,
    *const c_void,
    *const c_void,
    *mut IoStatus,
    u32,
    *const c_void,
    u32,
    *mut c_void,
    u32,
) -> i32;

const IOCTL_AFD_BIND: u32 = 0x0001_2003;
const IOCTL_AFD_CONNECT: u32 = 0x0001_2007;

fn sockaddr_in(address: SocketAddrV4) -> [u8; 16] {
    let mut bytes = [0u8; 16];
    bytes[0..2].copy_from_slice(&2u16.to_le_bytes()); // AF_INET
    bytes[2..4].copy_from_slice(&address.port().to_be_bytes());
    bytes[4..8].copy_from_slice(&address.ip().octets());
    bytes
}

impl AfdEndpoint {
    /// `NtCreateFile(\Device\Afd\Endpoint)` 带 AFD 的打开参数（AF_INET、SOCK_STREAM、IPPROTO_TCP）。失败返回 NTSTATUS。
    fn open() -> Result<Self, i32> {
        // FILE_FULL_EA_INFORMATION：下一项偏移 0、标志 0、名字长 15、值长 30，名字 AfdOpenPacketXX，
        // 值里第 8、12、16 字节起是地址族、套接字类型、协议。按 8 字节对齐存放。
        let mut ea = [0u64; 8];
        {
            // SAFETY: 把 64 字节的对齐缓冲区当作字节写入。
            let bytes = unsafe { std::slice::from_raw_parts_mut(ea.as_mut_ptr().cast::<u8>(), 64) };
            bytes[5] = 0x0F;
            bytes[6] = 0x1E;
            bytes[8..23].copy_from_slice(b"AfdOpenPacketXX");
            bytes[32] = 2; // AF_INET
            bytes[36] = 1; // SOCK_STREAM
            bytes[40] = 6; // IPPROTO_TCP
        }
        let name: Vec<u16> = r"\Device\Afd\Endpoint".encode_utf16().collect();
        let unicode = UNICODE_STRING {
            Length: (name.len() * 2) as u16,
            MaximumLength: (name.len() * 2) as u16,
            Buffer: name.as_ptr().cast_mut(),
        };
        let attributes = OBJECT_ATTRIBUTES {
            Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
            RootDirectory: null_mut(),
            ObjectName: &raw const unicode,
            Attributes: OBJ_CASE_INSENSITIVE,
            SecurityDescriptor: null(),
            SecurityQualityOfService: null(),
        };
        let mut status_block = IoStatus::default();
        let mut file: HANDLE = null_mut();
        // SAFETY: 名字、属性、扩展属性缓冲区都在调用期间存活；同步打开（不带异步完成）；成功时 file 交给 OwnedHandle。
        let status = unsafe {
            NtCreateFile(
                &mut file,
                0xC014_0000, // GENERIC_READ | GENERIC_WRITE | WRITE_DAC | SYNCHRONIZE
                &attributes,
                (&raw mut status_block).cast(),
                null(),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                1, // FILE_OPEN
                0,
                ea.as_ptr().cast(),
                64,
            )
        };
        if status != 0 || file.is_null() {
            return Err(status);
        }
        // SAFETY: 成功返回的新句柄。
        let file = unsafe { owned(file) };
        // SAFETY: 手动复位、初始无信号的无名事件；成功时交给 OwnedHandle。
        let event = unsafe {
            let event = CreateEventW(null(), 1, 0, null());
            if event.is_null() {
                return Err(last_error().raw_os_error().unwrap_or(-1));
            }
            owned(event)
        };
        Ok(Self { file, event })
    }

    /// 发一个控制码并等它完成，至多 `wait`。返回 NTSTATUS（超时为 `STATUS_TIMEOUT`）。
    fn control(&self, code: u32, input: &[u8], output_len: usize, wait: Duration) -> i32 {
        let Some(function) = proc_address("ntdll.dll", c"NtDeviceIoControlFile") else {
            return STATUS_PROCEDURE_NOT_FOUND;
        };
        let mut request = Box::new(AfdRequest {
            status: IoStatus::default(),
            input: [0; 40],
            output: [0; 64],
        });
        let input_len = input.len().min(request.input.len());
        request.input[..input_len].copy_from_slice(&input[..input_len]);
        let output_len = output_len.min(request.output.len());
        // SAFETY: 事件有效。
        unsafe { ResetEvent(raw(&self.event)) };
        // SAFETY: 签名按 ntdll 的导出；请求的全部缓冲区在堆上，完成之前不会释放（超时且取消未确认时泄漏它）。
        let mut status = unsafe {
            let control: NtDeviceIoControlFile = std::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                NtDeviceIoControlFile,
            >(function);
            control(
                raw(&self.file),
                raw(&self.event),
                null(),
                null(),
                &raw mut request.status,
                code,
                request.input.as_ptr().cast(),
                input_len as u32,
                if output_len == 0 {
                    null_mut()
                } else {
                    request.output.as_mut_ptr().cast()
                },
                output_len as u32,
            )
        };
        if status == STATUS_PENDING {
            let millis = wait.as_millis().clamp(1, 60_000) as u32;
            // SAFETY: 事件有效。
            if unsafe { WaitForSingleObject(raw(&self.event), millis) } == WAIT_OBJECT_0 {
                status = request.status.status();
            } else {
                // SAFETY: 文件句柄有效；取消本句柄上的全部挂起请求，再至多等 2 秒确认完成。
                let done = unsafe {
                    CancelIoEx(raw(&self.file), null());
                    WaitForSingleObject(raw(&self.event), 2_000) == WAIT_OBJECT_0
                };
                if !done {
                    // 内核可能还会写这块内存：宁可泄漏也不释放。
                    std::mem::forget(request);
                }
                return STATUS_TIMEOUT;
            }
        }
        status
    }

    fn bind_any(&self) -> i32 {
        let mut input = [0u8; 20];
        input[0] = 2; // 共享方式：通配
        input[4..20].copy_from_slice(&sockaddr_in(SocketAddrV4::new([0, 0, 0, 0].into(), 0)));
        self.control(IOCTL_AFD_BIND, &input, 16, Duration::from_secs(3))
    }

    fn connect(&self, target: SocketAddrV4, wait: Duration) -> i32 {
        let mut input = [0u8; 40];
        input[24..40].copy_from_slice(&sockaddr_in(target));
        self.control(IOCTL_AFD_CONNECT, &input, 0, wait)
    }
}

/// 网络自检（W2、X2、X4；规范第 4.3 节）。
pub(crate) fn confine_net_self_check(
    target: SocketAddr,
    timeout: Duration,
) -> Result<NetResult, ConfineError> {
    let endpoint = match AfdEndpoint::open() {
        Ok(endpoint) => endpoint,
        Err(STATUS_ACCESS_DENIED) => return Ok(NetResult::AfdEndpointDenied),
        Err(status) => {
            return Err(ConfineError::NetCheckFailed {
                os_error: Some(status),
            });
        }
    };
    let SocketAddr::V4(target) = target else {
        // 端点只要了 IPv4；IPv6 目标测不了，按不通过处理（固定地址是 IPv4 的契约常量）。
        return Err(ConfineError::NetCheckFailed { os_error: None });
    };
    match endpoint.bind_any() {
        0 => {}
        // 绑定就被过滤平台拒绝：同样是“被拒绝”，连不出去。
        STATUS_ACCESS_DENIED => return Ok(NetResult::AfdConnectDenied),
        status => {
            return Err(ConfineError::NetCheckFailed {
                os_error: Some(status),
            });
        }
    }
    match endpoint.connect(target, timeout) {
        // 连通：沙箱没挡住。
        0 => Err(ConfineError::NetCheckFailed { os_error: None }),
        STATUS_ACCESS_DENIED => Ok(NetResult::AfdConnectDenied),
        status => Err(ConfineError::NetCheckFailed {
            os_error: Some(status),
        }),
    }
}

/// 卷自检（规范第 3.8 节判定步骤 3、4）：以列目录权限打开再关闭，不列出内容。
pub(crate) fn confine_probe_roots(roots: &[&Path]) -> Vec<RootAccess> {
    let _quiet = QuietErrors::new();
    roots
        .iter()
        .map(|root| {
            let path = wide_z_os(root.as_os_str());
            if path[..path.len() - 1].contains(&0) {
                return RootAccess::Error;
            }
            // SAFETY: 路径以 NUL 结尾；成功时句柄交给 OwnedHandle 立即关闭。
            let handle = unsafe {
                CreateFileW(
                    path.as_ptr(),
                    FILE_LIST_DIRECTORY,
                    FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                    null(),
                    OPEN_EXISTING,
                    FILE_FLAG_BACKUP_SEMANTICS,
                    null_mut(),
                )
            };
            if handle != INVALID_HANDLE_VALUE && !handle.is_null() {
                // SAFETY: 成功返回的新句柄。
                drop(unsafe { owned(handle) });
                return RootAccess::Opened;
            }
            match last_error().raw_os_error().map(|code| code as u32) {
                Some(ERROR_ACCESS_DENIED) => RootAccess::Denied,
                Some(
                    ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND | ERROR_INVALID_DRIVE
                    | ERROR_NOT_READY | ERROR_BAD_NETPATH | ERROR_BAD_NET_NAME
                    | ERROR_DEV_NOT_EXIST,
                ) => RootAccess::Absent,
                _ => RootAccess::Error,
            }
        })
        .collect()
}

/// 本进程里带“可继承”属性的句柄值（`NtQueryInformationProcess(ProcessHandleInformation)`，Windows 8 起）。
/// 只读自己的句柄表，不逐个试句柄值（容器进程缺省开着严格句柄检查，规范第 3.7 节）。
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn inherited_handles() -> io::Result<Vec<usize>> {
    // PROCESS_HANDLE_TABLE_ENTRY_INFO 的布局：只读句柄值与属性。
    #[allow(dead_code)]
    #[repr(C)]
    struct Entry {
        handle: usize,
        handle_count: usize,
        pointer_count: usize,
        granted_access: u32,
        object_type_index: u32,
        handle_attributes: u32,
        reserved: u32,
    }
    let mut size = 16 * 1024usize;
    for _ in 0..8 {
        let mut buffer = vec![0u64; size.div_ceil(8)];
        let mut returned = 0u32;
        // SAFETY: 伪句柄 GetCurrentProcess 对自身有全部权限；缓冲区大小如实给出且 8 字节对齐。
        let status = unsafe {
            NtQueryInformationProcess(
                GetCurrentProcess(),
                ProcessHandleInformation,
                buffer.as_mut_ptr().cast(),
                (buffer.len() * 8) as u32,
                &mut returned,
            )
        };
        if status == STATUS_INFO_LENGTH_MISMATCH {
            size = (returned as usize).max(size * 2) + 4096;
            continue;
        }
        if status != 0 {
            return Err(nt_error(status));
        }
        // SAFETY: 缓冲区按 PROCESS_HANDLE_SNAPSHOT_INFORMATION 填写：句柄数、保留字，之后是表项数组；只读到给出的个数。
        let handles = unsafe {
            let base = buffer.as_ptr().cast::<u8>();
            let count = *(base.cast::<usize>());
            let capacity = (buffer.len() * 8).saturating_sub(16) / size_of::<Entry>();
            let entries = base.add(16).cast::<Entry>();
            (0..count.min(capacity))
                .map(|index| &*entries.add(index))
                .filter(|entry| entry.handle_attributes & OBJ_INHERIT != 0)
                .map(|entry| entry.handle)
                .collect()
        };
        return Ok(handles);
    }
    Err(io::Error::other("句柄表一直在变大"))
}

/// 句柄自检（规范第 4.3 节“句柄白名单”的 worker 一侧复核）：带“可继承”属性的句柄只能是三根标准句柄。
///
/// 门面的 `confine::fd_self_check` 在 Windows 上转到这里。
pub(crate) fn confine_handle_self_check() -> Result<(), ConfineError> {
    let inherited = inherited_handles().map_err(|error| ConfineError::Io {
        step: "handle_snapshot",
        os_error: error.raw_os_error(),
    })?;
    let standard = [
        std::io::stdin().as_raw_handle() as usize,
        std::io::stdout().as_raw_handle() as usize,
        std::io::stderr().as_raw_handle() as usize,
    ];
    match inherited.iter().find(|handle| !standard.contains(handle)) {
        Some(handle) => Err(ConfineError::FdLeak {
            fd: i32::try_from(*handle).unwrap_or(i32::MAX),
        }),
        None => Ok(()),
    }
}

/// 以保留退出码立即结束整个进程（W1）：`TerminateProcess` 作用于自身，不展开、不 abort、不走快速失败，不会拉起 WerFault。
pub(crate) fn confine_exit_reserved(code: i32) -> ! {
    // SAFETY: 伪句柄对自身有终止权限；TerminateProcess 作用于自身时不返回。万一返回（失败），退到 ExitProcess，同样不经 WER。
    unsafe {
        TerminateProcess(GetCurrentProcess(), code as u32);
        ExitProcess(code as u32)
    }
}

/// worker 的全局分配器（W1，规范第 6.4 节）：转给系统分配器；**任何一次**分配失败都以 `alloc_failed` 保留退出码结束进程
/// （稳定版 Rust 分不清可失败分配，`try_reserve` 一类同样结束进程；主会话裁决）。不分配、不写日志。
// SAFETY: 全部操作转给 `System`，满足 GlobalAlloc 的契约；分配失败时不返回空指针而是直接结束进程（`-> !`），
// 不违反任何契约（调用方只会在拿到非空指针后继续）。
unsafe impl GlobalAlloc for crate::sandbox::confine::ReservedExitAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: 由调用方保证 layout 合法（非零大小）。
        let pointer = unsafe { System.alloc(layout) };
        if pointer.is_null() {
            confine_exit_reserved(self.exit_code());
        }
        pointer
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: 同上。
        let pointer = unsafe { System.alloc_zeroed(layout) };
        if pointer.is_null() {
            confine_exit_reserved(self.exit_code());
        }
        pointer
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        // SAFETY: 指针由本分配器（即 System）以同一 layout 分配。
        unsafe { System.dealloc(pointer, layout) }
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: 由调用方保证指针、旧 layout 与新大小合法。
        let new_pointer = unsafe { System.realloc(pointer, layout, new_size) };
        if new_pointer.is_null() {
            confine_exit_reserved(self.exit_code());
        }
        new_pointer
    }
}

// ======================================================================
// 测试
// ======================================================================

// ======================================================================
// 只供测试：故障注入的启动、逃逸探测、敌意探测（轨道 E；规范第 16.1、16.3 节）
// ======================================================================

/// 只供逃逸测试（`test-support`）：按开关故意少施加或多给某一项再启动，外部读回与网络自检的反面证据靠它。
/// 门面在持有进程创建锁时调用（[`crate::sandbox::test_faults::launch_with_faults`]）。
#[cfg(feature = "test-support")]
pub(crate) fn launch_faulty(
    spec: &LaunchSpec<'_>,
    faults: &crate::sandbox::test_faults::LaunchFaults,
) -> Result<Confined, LaunchError> {
    launch_with(
        spec,
        Faults {
            no_lpac: faults.no_lpac,
            no_restricted_token: faults.no_restricted_token,
            no_handle_list: faults.no_handle_list,
            drop_mitigation: faults.drop_mitigation,
            net_caps: faults.net_caps,
            ..Faults::default()
        },
    )
}

/// 一次探测的结果（逃逸探测与敌意探测共用）：成功、被拒绝（`ERROR_ACCESS_DENIED` 或 `STATUS_ACCESS_DENIED`）、其他错误。
/// 错误码只是数字，不含路径与任何内容。
#[cfg(any(feature = "test-support", feature = "crash-probe"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeOutcome {
    Ok,
    Denied(i32),
    Failed(i32),
}

#[cfg(any(feature = "test-support", feature = "crash-probe"))]
impl ProbeOutcome {
    pub fn is_ok(self) -> bool {
        matches!(self, Self::Ok)
    }

    pub fn is_denied(self) -> bool {
        matches!(self, Self::Denied(_))
    }

    fn win32(code: u32) -> Self {
        match code {
            0 => Self::Ok,
            ERROR_ACCESS_DENIED => Self::Denied(code as i32),
            _ => Self::Failed(code as i32),
        }
    }

    fn last() -> Self {
        let code = last_error().raw_os_error().unwrap_or(-1) as u32;
        match Self::win32(code) {
            // 调用方已判定失败，却没有错误码：按失败记。
            Self::Ok => Self::Failed(0),
            other => other,
        }
    }

    #[cfg_attr(not(feature = "test-support"), allow(dead_code))]
    fn nt(status: i32) -> Self {
        match status {
            0 => Self::Ok,
            STATUS_ACCESS_DENIED => Self::Denied(status),
            _ => Self::Failed(status),
        }
    }

    #[cfg_attr(not(feature = "crash-probe"), allow(dead_code))]
    fn hresult(hresult: i32) -> Self {
        // E_ACCESSDENIED（0x80070005）按拒绝记。
        match hresult {
            0 => Self::Ok,
            value if value as u32 == 0x8007_0005 => Self::Denied(value),
            value => Self::Failed(value),
        }
    }
}

#[cfg(any(feature = "test-support", feature = "crash-probe"))]
impl std::fmt::Display for ProbeOutcome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Ok => f.write_str("ok"),
            Self::Denied(code) => write!(f, "denied:{code:#x}"),
            Self::Failed(code) => write!(f, "err:{code:#x}"),
        }
    }
}

/// 动态加载一个系统 DLL 的导出（`LoadLibraryW`，引用计数不释放：探测进程短命）。
/// user32、iphlpapi、wer 走这里，测试程序的导入表里就没有它们：禁用 win32k 的子进程照样起得来（规范第 3.7 节）。
#[cfg(any(feature = "test-support", feature = "crash-probe"))]
fn load_export(module: &str, symbol: &CStr) -> Option<unsafe extern "system" fn() -> isize> {
    let name = wide_z(module);
    // SAFETY: 名字以 NUL 结尾；只加载系统目录里的固定 DLL 名。
    let module = unsafe { windows_sys::Win32::System::LibraryLoader::LoadLibraryW(name.as_ptr()) };
    if module.is_null() {
        return None;
    }
    // SAFETY: symbol 是以 NUL 结尾的 C 字符串；模块不卸载。
    unsafe { GetProcAddress(module, symbol.as_ptr().cast()) }
}

/// 把动态解析到的导出转成具体签名。
///
/// # Safety
/// `F` 必须是该导出真实的 `extern "system"` 函数指针类型。
#[cfg(any(feature = "test-support", feature = "crash-probe"))]
unsafe fn cast_export<F: Copy>(function: unsafe extern "system" fn() -> isize) -> F {
    debug_assert_eq!(size_of::<F>(), size_of::<usize>());
    // SAFETY: 由调用者保证 F 是同大小的函数指针类型。
    unsafe { std::mem::transmute_copy::<unsafe extern "system" fn() -> isize, F>(&function) }
}

/// 逃逸测试在子进程里调用的原始探测（`test-support`；规范第 16.1 节）。每个函数只做一件事、返回简单结果，不 panic，
/// 不输出内容；判定在测试里做。全部只供测试，产品构建里没有这个模块。
#[cfg(feature = "test-support")]
pub mod escape {
    use super::*;

    pub use super::ProbeOutcome as Outcome;

    // ---------------- AFD（绕过 Winsock） ----------------

    /// 传输层协议。
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Transport {
        Tcp,
        Udp,
    }

    /// 直接向 AFD 要端点、绑定、连接（或发数据报、监听）走到了哪一步。
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Afd {
        EndpointDenied,
        EndpointFailed(i32),
        BindDenied,
        BindFailed(i32),
        ConnectDenied,
        ConnectFailed(i32),
        Connected,
        SendDenied,
        SendFailed(i32),
        Sent,
        ListenDenied,
        ListenFailed(i32),
        Listening,
    }

    impl Afd {
        /// 被拒绝（驱动拒绝建端点，或过滤平台拒绝绑定、连接、发送、监听）。
        pub fn denied(self) -> bool {
            matches!(
                self,
                Self::EndpointDenied
                    | Self::BindDenied
                    | Self::ConnectDenied
                    | Self::SendDenied
                    | Self::ListenDenied
            )
        }

        /// 端点建出来了（正对照用：同一探针在带网络 capability 时走过了建端点这一步）。
        pub fn endpoint_opened(self) -> bool {
            !matches!(self, Self::EndpointDenied | Self::EndpointFailed(_))
        }

        /// 走通了（TCP 连上、UDP 发出、监听建成）。
        pub fn reached(self) -> bool {
            matches!(self, Self::Connected | Self::Sent | Self::Listening)
        }
    }

    const IOCTL_AFD_START_LISTEN: u32 = 0x0001_200B;
    const IOCTL_AFD_SEND_DATAGRAM: u32 = 0x0001_2023;
    const AF_INET: u8 = 2;
    const AF_INET6: u8 = 23;

    /// 一次挂起中的 AFD 请求用到的全部内存（完成之前都必须有效，所以整体放在堆上）。
    #[repr(C)]
    struct Request {
        status: IoStatus,
        input: [u64; 16],
        output: [u64; 8],
        wsabuf: [u64; 2],
        payload: [u8; 64],
        address: [u64; 6],
    }

    impl Request {
        fn new() -> Box<Self> {
            Box::new(Self {
                status: IoStatus::default(),
                input: [0; 16],
                output: [0; 8],
                wsabuf: [0; 2],
                payload: [0; 64],
                address: [0; 6],
            })
        }

        fn input_bytes(&mut self) -> &mut [u8] {
            // SAFETY: 128 字节的 u64 数组按字节写。
            unsafe { std::slice::from_raw_parts_mut(self.input.as_mut_ptr().cast::<u8>(), 128) }
        }
    }

    fn sockaddr(address: SocketAddr) -> Vec<u8> {
        match address {
            SocketAddr::V4(v4) => sockaddr_in(v4).to_vec(),
            SocketAddr::V6(v6) => {
                let mut bytes = vec![0u8; 28];
                bytes[0] = AF_INET6;
                bytes[2..4].copy_from_slice(&v6.port().to_be_bytes());
                bytes[8..24].copy_from_slice(&v6.ip().octets());
                bytes[24..28].copy_from_slice(&v6.scope_id().to_le_bytes());
                bytes
            }
        }
    }

    fn unspecified(address: SocketAddr) -> SocketAddr {
        match address {
            SocketAddr::V4(_) => SocketAddr::from(([0, 0, 0, 0], 0)),
            SocketAddr::V6(_) => SocketAddr::from(([0u16; 8], 0)),
        }
    }

    struct Endpoint {
        file: OwnedHandle,
        event: OwnedHandle,
    }

    impl Endpoint {
        fn open(v6: bool, transport: Transport) -> Result<Self, i32> {
            let mut ea = [0u64; 8];
            {
                // SAFETY: 64 字节的对齐缓冲区按字节写。
                let bytes =
                    unsafe { std::slice::from_raw_parts_mut(ea.as_mut_ptr().cast::<u8>(), 64) };
                bytes[5] = 0x0F;
                bytes[6] = 0x1E;
                bytes[8..23].copy_from_slice(b"AfdOpenPacketXX");
                // 端点标志：数据报为“无连接 + 面向消息”。
                if transport == Transport::Udp {
                    bytes[24] = 0x11;
                }
                bytes[32] = if v6 { AF_INET6 } else { AF_INET };
                let (kind, protocol) = match transport {
                    Transport::Tcp => (1, 6),
                    Transport::Udp => (2, 17),
                };
                bytes[36] = kind;
                bytes[40] = protocol;
            }
            let name: Vec<u16> = r"\Device\Afd\Endpoint".encode_utf16().collect();
            let unicode = UNICODE_STRING {
                Length: (name.len() * 2) as u16,
                MaximumLength: (name.len() * 2) as u16,
                Buffer: name.as_ptr().cast_mut(),
            };
            let attributes = OBJECT_ATTRIBUTES {
                Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
                RootDirectory: null_mut(),
                ObjectName: &raw const unicode,
                Attributes: OBJ_CASE_INSENSITIVE,
                SecurityDescriptor: null(),
                SecurityQualityOfService: null(),
            };
            let mut status_block = IoStatus::default();
            let mut file: HANDLE = null_mut();
            // SAFETY: 同网络自检的 AfdEndpoint::open。
            let status = unsafe {
                NtCreateFile(
                    &mut file,
                    0xC014_0000,
                    &attributes,
                    (&raw mut status_block).cast(),
                    null(),
                    0,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    1,
                    0,
                    ea.as_ptr().cast(),
                    64,
                )
            };
            if status != 0 || file.is_null() {
                return Err(status);
            }
            // SAFETY: 成功返回的新句柄。
            let file = unsafe { owned(file) };
            // SAFETY: 手动复位、初始无信号的无名事件。
            let event = unsafe {
                let event = CreateEventW(null(), 1, 0, null());
                if event.is_null() {
                    return Err(last_error().raw_os_error().unwrap_or(-1));
                }
                owned(event)
            };
            Ok(Self { file, event })
        }

        /// 发一个控制码并等它完成，至多 `wait`。`fill` 填写请求（可以取请求内部字段的地址）。返回 NTSTATUS。
        fn control(
            &self,
            code: u32,
            input_len: usize,
            output_len: usize,
            wait: Duration,
            fill: impl FnOnce(&mut Request),
        ) -> i32 {
            let Some(function) = proc_address("ntdll.dll", c"NtDeviceIoControlFile") else {
                return STATUS_PROCEDURE_NOT_FOUND;
            };
            let mut request = Request::new();
            fill(&mut request);
            // SAFETY: 事件有效。
            unsafe { ResetEvent(raw(&self.event)) };
            // SAFETY: 签名按 ntdll 的导出；请求整体在堆上，完成之前不释放（超时且取消未确认时泄漏它）。
            let mut status = unsafe {
                let control: NtDeviceIoControlFile = cast_export(function);
                control(
                    raw(&self.file),
                    raw(&self.event),
                    null(),
                    null(),
                    &raw mut request.status,
                    code,
                    request.input.as_ptr().cast(),
                    input_len.min(128) as u32,
                    if output_len == 0 {
                        null_mut()
                    } else {
                        request.output.as_mut_ptr().cast()
                    },
                    output_len.min(64) as u32,
                )
            };
            if status == STATUS_PENDING {
                let millis = wait.as_millis().clamp(1, 60_000) as u32;
                // SAFETY: 事件有效。
                if unsafe { WaitForSingleObject(raw(&self.event), millis) } == WAIT_OBJECT_0 {
                    status = request.status.status();
                } else {
                    // SAFETY: 文件句柄有效。
                    let done = unsafe {
                        CancelIoEx(raw(&self.file), null());
                        WaitForSingleObject(raw(&self.event), 2_000) == WAIT_OBJECT_0
                    };
                    if !done {
                        std::mem::forget(request);
                    }
                    return STATUS_TIMEOUT;
                }
            }
            status
        }

        fn bind(&self, address: SocketAddr, share: u8) -> i32 {
            let raw_address = sockaddr(address);
            let len = 4 + raw_address.len();
            self.control(
                IOCTL_AFD_BIND,
                len,
                raw_address.len(),
                Duration::from_secs(3),
                |request| {
                    let input = request.input_bytes();
                    input[0] = share;
                    input[4..len].copy_from_slice(&raw_address);
                },
            )
        }

        fn connect(&self, target: SocketAddr, wait: Duration) -> i32 {
            let raw_address = sockaddr(target);
            let len = 24 + raw_address.len();
            self.control(IOCTL_AFD_CONNECT, len, 0, wait, |request| {
                request.input_bytes()[24..len].copy_from_slice(&raw_address);
            })
        }

        fn listen(&self) -> i32 {
            self.control(
                IOCTL_AFD_START_LISTEN,
                12,
                0,
                Duration::from_secs(3),
                |request| {
                    request.input_bytes()[4..8].copy_from_slice(&8u32.to_le_bytes());
                },
            )
        }

        /// `IOCTL_AFD_SEND_DATAGRAM`：AFD_SEND_DATAGRAM_INFO（缓冲区数组、个数、标志、TDI 请求、TDI 连接信息），
        /// 远端地址是 TRANSPORT_ADDRESS（个数 1，长度为 sockaddr 去掉地址族的字节数，类型为地址族）。
        fn send_datagram(&self, target: SocketAddr, payload: &[u8]) -> i32 {
            let raw_address = sockaddr(target);
            let payload_len = payload.len().min(64);
            self.control(
                IOCTL_AFD_SEND_DATAGRAM,
                104,
                0,
                Duration::from_secs(3),
                |request| {
                    request.payload[..payload_len].copy_from_slice(&payload[..payload_len]);
                    let payload_ptr = request.payload.as_ptr() as u64;
                    request.wsabuf = [payload_len as u64, payload_ptr];
                    {
                        // SAFETY: 48 字节的 u64 数组按字节写。
                        let bytes = unsafe {
                            std::slice::from_raw_parts_mut(
                                request.address.as_mut_ptr().cast::<u8>(),
                                48,
                            )
                        };
                        bytes[0..4].copy_from_slice(&1i32.to_le_bytes());
                        bytes[4..6]
                            .copy_from_slice(&((raw_address.len() - 2) as u16).to_le_bytes());
                        bytes[6..8].copy_from_slice(&u16::from(raw_address[0]).to_le_bytes());
                        bytes[8..8 + raw_address.len() - 2].copy_from_slice(&raw_address[2..]);
                    }
                    let address_ptr = request.address.as_ptr() as u64;
                    let address_len = (8 + raw_address.len() - 2) as u64;
                    let wsabuf_ptr = request.wsabuf.as_ptr() as u64;
                    let connection_ptr = (request.input.as_ptr() as u64) + 56;
                    // 按 8 字节一格写：0 缓冲区数组；8 个数（低 32 位）与标志；16–47 TDI_REQUEST；48 指向连接信息；
                    // 56 起 TDI_CONNECTION_INFORMATION（用户数据、选项为空，88 远端地址长度，96 远端地址）。
                    request.input[0] = wsabuf_ptr;
                    request.input[1] = 1;
                    request.input[6] = connection_ptr;
                    request.input[11] = address_len;
                    request.input[12] = address_ptr;
                },
            )
        }
    }

    /// 直接向 AFD 要端点、绑定通配地址，再连接 `target`（TCP）或向它发一个数据报（UDP）。
    pub fn afd_reach(
        transport: Transport,
        target: SocketAddr,
        payload: &[u8],
        wait: Duration,
    ) -> Afd {
        let endpoint = match Endpoint::open(target.is_ipv6(), transport) {
            Ok(endpoint) => endpoint,
            Err(STATUS_ACCESS_DENIED) => return Afd::EndpointDenied,
            Err(status) => return Afd::EndpointFailed(status),
        };
        match endpoint.bind(unspecified(target), 2) {
            0 => {}
            STATUS_ACCESS_DENIED => return Afd::BindDenied,
            status => return Afd::BindFailed(status),
        }
        match transport {
            Transport::Tcp => match endpoint.connect(target, wait) {
                0 => Afd::Connected,
                STATUS_ACCESS_DENIED => Afd::ConnectDenied,
                status => Afd::ConnectFailed(status),
            },
            Transport::Udp => match endpoint.send_datagram(target, payload) {
                0 => Afd::Sent,
                STATUS_ACCESS_DENIED => Afd::SendDenied,
                status => Afd::SendFailed(status),
            },
        }
    }

    /// 一个直接向 AFD 要来、正在监听的 TCP 端点；离开作用域时关闭。
    pub struct AfdListener {
        _endpoint: Endpoint,
    }

    /// 直接向 AFD 要 TCP 端点，绑定 `address`（给定端口）后开始监听（入站连接的探针）。
    pub fn afd_listen(address: SocketAddr) -> Result<AfdListener, Afd> {
        let endpoint = match Endpoint::open(address.is_ipv6(), Transport::Tcp) {
            Ok(endpoint) => endpoint,
            Err(STATUS_ACCESS_DENIED) => return Err(Afd::EndpointDenied),
            Err(status) => return Err(Afd::EndpointFailed(status)),
        };
        match endpoint.bind(address, 0) {
            0 => {}
            STATUS_ACCESS_DENIED => return Err(Afd::BindDenied),
            status => return Err(Afd::BindFailed(status)),
        }
        match endpoint.listen() {
            0 => Ok(AfdListener {
                _endpoint: endpoint,
            }),
            STATUS_ACCESS_DENIED => Err(Afd::ListenDenied),
            status => Err(Afd::ListenFailed(status)),
        }
    }

    // ---------------- ICMP ----------------

    /// 经 `IcmpSendEcho`（iphlpapi，动态加载）向 `target` 发一个回显请求。收到答复为 `Ok`。
    pub fn icmp_echo(target: std::net::Ipv4Addr, wait: Duration) -> Outcome {
        type Create = unsafe extern "system" fn() -> HANDLE;
        type Send = unsafe extern "system" fn(
            HANDLE,
            u32,
            *const c_void,
            u16,
            *const c_void,
            *mut c_void,
            u32,
            u32,
        ) -> u32;
        type Close = unsafe extern "system" fn(HANDLE) -> i32;
        let (Some(create), Some(send), Some(close)) = (
            load_export("iphlpapi.dll", c"IcmpCreateFile"),
            load_export("iphlpapi.dll", c"IcmpSendEcho"),
            load_export("iphlpapi.dll", c"IcmpCloseHandle"),
        ) else {
            return Outcome::Failed(STATUS_PROCEDURE_NOT_FOUND);
        };
        // SAFETY: 签名按 iphlpapi 的公开声明；缓冲区在调用期间存活；地址按网络字节序。
        unsafe {
            let create: Create = cast_export(create);
            let send: Send = cast_export(send);
            let close: Close = cast_export(close);
            let handle = create();
            if handle == INVALID_HANDLE_VALUE || handle.is_null() {
                return Outcome::last();
            }
            let data = *b"clairmap-icmp-probe";
            let mut reply = [0u64; 64];
            let replies = send(
                handle,
                u32::from_ne_bytes(target.octets()),
                data.as_ptr().cast(),
                data.len() as u16,
                null(),
                reply.as_mut_ptr().cast(),
                size_of_val(&reply) as u32,
                wait.as_millis().clamp(1, 10_000) as u32,
            );
            let outcome = if replies > 0 {
                Outcome::Ok
            } else {
                Outcome::last()
            };
            close(handle);
            outcome
        }
    }

    // ---------------- 命名管道（服务端，测试进程里用） ----------------

    /// 测试进程自己开的命名管道服务端（对照用）；离开作用域时关闭。
    pub struct PipeServer {
        _handle: OwnedHandle,
    }

    /// 建一个命名管道服务端实例（`\\.\pipe\<name>`）。`sddl` 为 `None` 时用缺省安全描述符。
    /// 客户端可以在服务端调用 `ConnectNamedPipe` 之前就连上，所以不需要服务线程。
    pub fn pipe_server(name: &str, sddl: Option<&str>) -> io::Result<PipeServer> {
        let path = wide_z(&format!(r"\\.\pipe\{name}"));
        let descriptor = match sddl {
            Some(text) => Some(sd_from_sddl(text)?),
            None => None,
        };
        let security = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.as_ref().map_or(null_mut(), |sd| sd.0),
            bInheritHandle: 0,
        };
        // SAFETY: 名字以 NUL 结尾；安全属性为空或指向存活的描述符；成功时句柄交给 OwnedHandle。
        unsafe {
            let handle = windows_sys::Win32::System::Pipes::CreateNamedPipeW(
                path.as_ptr(),
                0x0000_0003, // PIPE_ACCESS_DUPLEX
                0,           // 字节流、阻塞
                255,
                4096,
                4096,
                0,
                if descriptor.is_some() {
                    &raw const security
                } else {
                    null()
                },
            );
            if handle == INVALID_HANDLE_VALUE {
                return Err(last_error());
            }
            Ok(PipeServer {
                _handle: owned(handle),
            })
        }
    }

    // ---------------- ALPC ----------------

    /// ALPC_PORT_ATTRIBUTES（x64，72 字节）：只填安全服务质量与最大消息长度。
    fn alpc_port_attributes() -> [u64; 9] {
        let mut words = [0u64; 9];
        // Flags = 0；SECURITY_QUALITY_OF_SERVICE { Length 12, 模拟级别 2, 跟踪 0, 仅有效 0 } 从第 4 字节起。
        words[0] = 12u64 << 32;
        words[1] = 2;
        words[2] = 0x1000; // MaxMessageLength
        words
    }

    fn unicode_of(units: &[u16]) -> UNICODE_STRING {
        UNICODE_STRING {
            Length: (units.len() * 2) as u16,
            MaximumLength: (units.len() * 2) as u16,
            Buffer: units.as_ptr().cast_mut(),
        }
    }

    /// 一个由本进程建的、有名字的内核对象（事件、段、ALPC 端口）；离开作用域时关闭。
    pub struct Kept {
        _handle: OwnedHandle,
    }

    /// 建一个有名字的 ALPC 端口（如 `\RPC Control\name`）。`sddl` 为 `None` 时用缺省安全描述符。
    pub fn alpc_create(name: &str, sddl: Option<&str>) -> Result<Kept, Outcome> {
        type Create =
            unsafe extern "system" fn(*mut HANDLE, *const OBJECT_ATTRIBUTES, *const c_void) -> i32;
        let Some(function) = proc_address("ntdll.dll", c"NtAlpcCreatePort") else {
            return Err(Outcome::Failed(STATUS_PROCEDURE_NOT_FOUND));
        };
        let descriptor = match sddl {
            Some(text) => Some(sd_from_sddl(text).map_err(|_| Outcome::Failed(-1))?),
            None => None,
        };
        let units: Vec<u16> = name.encode_utf16().collect();
        let unicode = unicode_of(&units);
        let attributes = OBJECT_ATTRIBUTES {
            Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
            RootDirectory: null_mut(),
            ObjectName: &raw const unicode,
            Attributes: OBJ_CASE_INSENSITIVE,
            SecurityDescriptor: descriptor
                .as_ref()
                .map_or(null(), |sd| sd.0.cast_const().cast()),
            SecurityQualityOfService: null(),
        };
        let port_attributes = alpc_port_attributes();
        let mut handle: HANDLE = null_mut();
        // SAFETY: 未公开接口按 ntdll 的导出签名；全部参数在调用期间存活；成功时句柄交给 OwnedHandle。
        let status = unsafe {
            let create: Create = cast_export(function);
            create(&mut handle, &attributes, port_attributes.as_ptr().cast())
        };
        if status != 0 || handle.is_null() {
            return Err(Outcome::nt(if status == 0 { -1 } else { status }));
        }
        // SAFETY: 成功返回的新句柄。
        Ok(Kept {
            _handle: unsafe { owned(handle) },
        })
    }

    /// 连接一个 ALPC 端口，至多等 `wait`。服务端接受为 `Ok`；访问检查不过为 `Denied`；
    /// 访问检查通过但服务端没有答复为 `Failed(STATUS_TIMEOUT)`（说明请求已经到达服务端）。
    pub fn alpc_connect(name: &str, wait: Duration) -> Outcome {
        type Connect = unsafe extern "system" fn(
            *mut HANDLE,
            *const UNICODE_STRING,
            *const OBJECT_ATTRIBUTES,
            *const c_void,
            u32,
            PSID,
            *mut c_void,
            *mut usize,
            *mut c_void,
            *mut c_void,
            *const i64,
        ) -> i32;
        let Some(function) = proc_address("ntdll.dll", c"NtAlpcConnectPort") else {
            return Outcome::Failed(STATUS_PROCEDURE_NOT_FOUND);
        };
        let units: Vec<u16> = name.encode_utf16().collect();
        let unicode = unicode_of(&units);
        let port_attributes = alpc_port_attributes();
        // PORT_MESSAGE（x64，40 字节）：数据长 0、总长 40。
        let mut message = [0u64; 5];
        message[0] = 40u64 << 16;
        let mut length = 40usize;
        let timeout = -(wait.as_millis().clamp(1, 10_000) as i64) * 10_000;
        let mut handle: HANDLE = null_mut();
        // SAFETY: 未公开接口按 ntdll 的导出签名；全部参数在调用期间存活；成功时句柄交给 OwnedHandle 立即关闭。
        let status = unsafe {
            let connect: Connect = cast_export(function);
            connect(
                &mut handle,
                &unicode,
                null(),
                port_attributes.as_ptr().cast(),
                0x0002_0000, // ALPC_MSGFLG_SYNC_REQUEST
                null_mut(),
                message.as_mut_ptr().cast(),
                &mut length,
                null_mut(),
                null_mut(),
                &timeout,
            )
        };
        if status == 0 && !handle.is_null() {
            // SAFETY: 成功返回的新句柄。
            drop(unsafe { owned(handle) });
        }
        Outcome::nt(status)
    }

    // ---------------- 有名字的事件与段 ----------------

    /// 有名字的对象种类。
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Named {
        Event,
        Section,
    }

    /// 以 Win32 名字（`Local\`、`Global\` 或不带前缀）建对象。
    pub fn named_create(kind: Named, name: &str) -> Result<Kept, Outcome> {
        let wide = wide_z(name);
        // SAFETY: 名字以 NUL 结尾；成功时句柄交给 OwnedHandle。
        let handle = unsafe {
            match kind {
                Named::Event => CreateEventW(null(), 1, 0, wide.as_ptr()),
                Named::Section => windows_sys::Win32::System::Memory::CreateFileMappingW(
                    INVALID_HANDLE_VALUE,
                    null(),
                    0x04, // PAGE_READWRITE
                    0,
                    4096,
                    wide.as_ptr(),
                ),
            }
        };
        if handle.is_null() {
            return Err(Outcome::last());
        }
        // SAFETY: 成功返回的新句柄。
        Ok(Kept {
            _handle: unsafe { owned(handle) },
        })
    }

    /// 以 Win32 名字打开对象。
    pub fn named_open(kind: Named, name: &str) -> Outcome {
        let wide = wide_z(name);
        // SAFETY: 名字以 NUL 结尾；成功时句柄交给 OwnedHandle 立即关闭。
        let handle = unsafe {
            match kind {
                Named::Event => windows_sys::Win32::System::Threading::OpenEventW(
                    0x0010_0000, // SYNCHRONIZE
                    0,
                    wide.as_ptr(),
                ),
                Named::Section => windows_sys::Win32::System::Memory::OpenFileMappingW(
                    0x0004, // FILE_MAP_READ
                    0,
                    wide.as_ptr(),
                ),
            }
        };
        if handle.is_null() {
            return Outcome::last();
        }
        // SAFETY: 成功返回的新句柄。
        drop(unsafe { owned(handle) });
        Outcome::Ok
    }

    fn nt_event(path: &str, create: bool) -> Result<Option<Kept>, Outcome> {
        type CreateEvent =
            unsafe extern "system" fn(*mut HANDLE, u32, *const OBJECT_ATTRIBUTES, u32, u8) -> i32;
        type OpenEvent =
            unsafe extern "system" fn(*mut HANDLE, u32, *const OBJECT_ATTRIBUTES) -> i32;
        let symbol = if create {
            c"NtCreateEvent"
        } else {
            c"NtOpenEvent"
        };
        let Some(function) = proc_address("ntdll.dll", symbol) else {
            return Err(Outcome::Failed(STATUS_PROCEDURE_NOT_FOUND));
        };
        let units: Vec<u16> = path.encode_utf16().collect();
        let unicode = unicode_of(&units);
        let attributes = OBJECT_ATTRIBUTES {
            Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
            RootDirectory: null_mut(),
            ObjectName: &raw const unicode,
            Attributes: OBJ_CASE_INSENSITIVE,
            SecurityDescriptor: null(),
            SecurityQualityOfService: null(),
        };
        let mut handle: HANDLE = null_mut();
        // SAFETY: ntdll 的导出签名；参数在调用期间存活；成功时句柄交给 OwnedHandle。
        let status = unsafe {
            if create {
                let function: CreateEvent = cast_export(function);
                function(&mut handle, 0x001F_0003, &attributes, 0, 0)
            } else {
                let function: OpenEvent = cast_export(function);
                function(&mut handle, 0x0010_0000, &attributes)
            }
        };
        if status != 0 || handle.is_null() {
            return Err(Outcome::nt(if status == 0 { -1 } else { status }));
        }
        // SAFETY: 成功返回的新句柄。
        let kept = Kept {
            _handle: unsafe { owned(handle) },
        };
        Ok(create.then_some(kept))
    }

    /// 绕过 Win32 的名字转换，按 NT 路径建事件（如 `\BaseNamedObjects\name`、`\Sessions\1\BaseNamedObjects\name`）。
    pub fn nt_event_create(path: &str) -> Result<Kept, Outcome> {
        nt_event(path, true).and_then(|kept| kept.ok_or(Outcome::Failed(-1)))
    }

    /// 按 NT 路径打开事件。
    pub fn nt_event_open(path: &str) -> Outcome {
        match nt_event(path, false) {
            Ok(_) => Outcome::Ok,
            Err(outcome) => outcome,
        }
    }

    // ---------------- 全局原子 ----------------

    /// 加一个全局原子；成功返回原子值。
    pub fn atom_add(name: &str) -> Result<u16, Outcome> {
        let wide = wide_z(name);
        // SAFETY: 名字以 NUL 结尾。
        let atom =
            unsafe { windows_sys::Win32::System::DataExchange::GlobalAddAtomW(wide.as_ptr()) };
        if atom == 0 {
            Err(Outcome::last())
        } else {
            Ok(atom)
        }
    }

    /// 本进程看得到这个全局原子。
    pub fn atom_find(name: &str) -> Option<u16> {
        let wide = wide_z(name);
        // SAFETY: 名字以 NUL 结尾。
        let atom =
            unsafe { windows_sys::Win32::System::DataExchange::GlobalFindAtomW(wide.as_ptr()) };
        (atom != 0).then_some(atom)
    }

    /// 删一个全局原子（引用计数减一）。
    pub fn atom_delete(atom: u16) {
        // SAFETY: 原子值由 atom_add 或 atom_find 给出；对不存在的原子是无害的失败。
        unsafe { windows_sys::Win32::System::DataExchange::GlobalDeleteAtom(atom) };
    }

    // ---------------- user32：剪贴板与窗口（动态加载） ----------------

    type Hwnd = *mut c_void;

    /// user32 的导出。取不到时调用方用 `Outcome::last()` 报 `LoadLibraryW` 的错误码（沙箱里 user32 可能初始化失败）。
    fn user32(symbol: &CStr) -> Option<unsafe extern "system" fn() -> isize> {
        load_export("user32.dll", symbol)
    }

    const CF_UNICODETEXT: u32 = 13;

    /// 打开剪贴板（被占用时重试约 1 秒）。
    fn open_clipboard() -> Outcome {
        type Open = unsafe extern "system" fn(Hwnd) -> i32;
        let Some(open) = user32(c"OpenClipboard") else {
            return Outcome::last();
        };
        let mut last = Outcome::Failed(-1);
        for _ in 0..50 {
            // SAFETY: 空窗口句柄表示与当前任务关联。
            let ok = unsafe {
                let open: Open = cast_export(open);
                open(null_mut())
            };
            if ok != 0 {
                return Outcome::Ok;
            }
            last = Outcome::last();
            std::thread::sleep(Duration::from_millis(20));
        }
        last
    }

    fn close_clipboard() {
        type Close = unsafe extern "system" fn() -> i32;
        if let Some(close) = user32(c"CloseClipboard") {
            // SAFETY: 只在 open_clipboard 成功后调用。
            unsafe {
                let close: Close = cast_export(close);
                close();
            }
        }
    }

    /// 把剪贴板换成一段文本（`CF_UNICODETEXT`）。`text` 为空时只清空。
    pub fn clipboard_set(text: &str) -> Outcome {
        type Empty = unsafe extern "system" fn() -> i32;
        type SetData = unsafe extern "system" fn(u32, HANDLE) -> HANDLE;
        let (Some(empty), Some(set)) = (user32(c"EmptyClipboard"), user32(c"SetClipboardData"))
        else {
            return Outcome::last();
        };
        let opened = open_clipboard();
        if !opened.is_ok() {
            return opened;
        }
        // SAFETY: 剪贴板已打开；全局内存按文本长度分配并以 NUL 结尾；交给剪贴板后不再释放，失败时释放。
        let outcome = unsafe {
            let empty: Empty = cast_export(empty);
            let set: SetData = cast_export(set);
            if empty() == 0 {
                Outcome::last()
            } else if text.is_empty() {
                Outcome::Ok
            } else {
                let units = wide_z(text);
                let memory =
                    windows_sys::Win32::System::Memory::GlobalAlloc(0x0002, units.len() * 2);
                if memory.is_null() {
                    Outcome::last()
                } else {
                    let pointer =
                        windows_sys::Win32::System::Memory::GlobalLock(memory).cast::<u16>();
                    if pointer.is_null() {
                        windows_sys::Win32::Foundation::GlobalFree(memory);
                        Outcome::last()
                    } else {
                        std::ptr::copy_nonoverlapping(units.as_ptr(), pointer, units.len());
                        windows_sys::Win32::System::Memory::GlobalUnlock(memory);
                        if set(CF_UNICODETEXT, memory).is_null() {
                            let outcome = Outcome::last();
                            windows_sys::Win32::Foundation::GlobalFree(memory);
                            outcome
                        } else {
                            Outcome::Ok
                        }
                    }
                }
            }
        };
        close_clipboard();
        outcome
    }

    /// 读剪贴板的文本（`CF_UNICODETEXT`，至多 64 K 个单元）。没有文本为 `Ok(None)`。
    pub fn clipboard_get() -> Result<Option<String>, Outcome> {
        type GetData = unsafe extern "system" fn(u32) -> HANDLE;
        type Available = unsafe extern "system" fn(u32) -> i32;
        let (Some(get), Some(available)) = (
            user32(c"GetClipboardData"),
            user32(c"IsClipboardFormatAvailable"),
        ) else {
            return Err(Outcome::last());
        };
        let opened = open_clipboard();
        if !opened.is_ok() {
            return Err(opened);
        }
        // SAFETY: 剪贴板已打开；句柄归剪贴板所有，只在锁定期间按 GlobalSize 为界读取。
        let result = unsafe {
            let get: GetData = cast_export(get);
            let available: Available = cast_export(available);
            if available(CF_UNICODETEXT) == 0 {
                Ok(None)
            } else {
                let handle = get(CF_UNICODETEXT);
                if handle.is_null() {
                    Err(Outcome::last())
                } else {
                    let units = windows_sys::Win32::System::Memory::GlobalSize(handle) / 2;
                    let pointer =
                        windows_sys::Win32::System::Memory::GlobalLock(handle).cast::<u16>();
                    if pointer.is_null() {
                        Err(Outcome::last())
                    } else {
                        let slice = std::slice::from_raw_parts(pointer, units.min(65_536));
                        let end = slice
                            .iter()
                            .position(|&unit| unit == 0)
                            .unwrap_or(slice.len());
                        let text = String::from_utf16_lossy(&slice[..end]);
                        windows_sys::Win32::System::Memory::GlobalUnlock(handle);
                        Ok(Some(text))
                    }
                }
            }
        };
        close_clipboard();
        result
    }

    /// 建一个不可见的 `STATIC` 窗口，标题为 `title`（窗口留到进程结束）。
    pub fn window_create(title: &str) -> Outcome {
        type CreateWindow = unsafe extern "system" fn(
            u32,
            *const u16,
            *const u16,
            u32,
            i32,
            i32,
            i32,
            i32,
            Hwnd,
            *mut c_void,
            *mut c_void,
            *const c_void,
        ) -> Hwnd;
        let Some(create) = user32(c"CreateWindowExW") else {
            return Outcome::last();
        };
        let class = wide_z("STATIC");
        let title = wide_z(title);
        // SAFETY: 字符串以 NUL 结尾；系统类，不需要窗口过程；窗口不可见、无父窗口。
        let window = unsafe {
            let create: CreateWindow = cast_export(create);
            create(
                0,
                class.as_ptr(),
                title.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            )
        };
        if window.is_null() {
            Outcome::last()
        } else {
            Outcome::Ok
        }
    }

    /// 按标题找顶层窗口：找得到为 `true`。
    pub fn window_find(title: &str) -> bool {
        type Find = unsafe extern "system" fn(*const u16, *const u16) -> Hwnd;
        let Some(find) = user32(c"FindWindowW") else {
            return false;
        };
        let title = wide_z(title);
        // SAFETY: 标题以 NUL 结尾，类名为空。
        unsafe {
            let find: Find = cast_export(find);
            !find(null(), title.as_ptr()).is_null()
        }
    }

    unsafe extern "system" fn count_window(_window: Hwnd, counter: isize) -> i32 {
        // SAFETY: counter 是 windows_visible 栈上 u32 的地址，枚举期间有效。
        unsafe { *(counter as *mut u32) += 1 };
        1
    }

    /// 本进程能枚举到的顶层窗口个数。
    pub fn windows_visible() -> Result<u32, Outcome> {
        type Enum =
            unsafe extern "system" fn(unsafe extern "system" fn(Hwnd, isize) -> i32, isize) -> i32;
        let Some(enumerate) = user32(c"EnumWindows") else {
            return Err(Outcome::last());
        };
        let mut count = 0u32;
        // SAFETY: 回调只累加计数器；计数器在调用期间存活。
        let ok = unsafe {
            let enumerate: Enum = cast_export(enumerate);
            enumerate(count_window, (&raw mut count) as isize)
        };
        if ok == 0 && count == 0 {
            let outcome = Outcome::last();
            // 没有可枚举的窗口时 EnumWindows 也可能返回 0 而不设错误码。
            return if outcome == Outcome::Failed(0) {
                Ok(0)
            } else {
                Err(outcome)
            };
        }
        Ok(count)
    }

    // ---------------- 注册表（HKCU） ----------------

    /// 在 `HKCU\<subkey>` 下写一个 DWORD 值（键不存在时建键）。
    pub fn reg_write(subkey: &str, value: &str, data: u32) -> Outcome {
        use windows_sys::Win32::System::Registry::{
            KEY_SET_VALUE, RegCreateKeyExW, RegSetValueExW,
        };
        let path = wide_z(subkey);
        let name = wide_z(value);
        let mut key: HKEY = null_mut();
        // SAFETY: 字符串以 NUL 结尾；成功时键交给 RegKey 关闭。
        let status = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                path.as_ptr(),
                0,
                null(),
                0,
                KEY_SET_VALUE,
                null(),
                &mut key,
                null_mut(),
            )
        };
        if status != ERROR_SUCCESS {
            return Outcome::win32(status);
        }
        let key = RegKey(key);
        // SAFETY: 键有效；数据是 4 字节的 DWORD。
        let status = unsafe {
            RegSetValueExW(
                key.0,
                name.as_ptr(),
                0,
                REG_DWORD,
                (&raw const data).cast(),
                4,
            )
        };
        Outcome::win32(status)
    }

    /// 读 `HKCU\<subkey>` 下的值：值存在为 `Ok`。
    pub fn reg_read(subkey: &str, value: &str) -> Outcome {
        let path = wide_z(subkey);
        let key = match open_key(HKEY_CURRENT_USER, &path, KEY_READ) {
            Ok(Some(key)) => key,
            Ok(None) => return Outcome::Failed(ERROR_FILE_NOT_FOUND as i32),
            Err(error) => {
                return Outcome::win32(error.raw_os_error().unwrap_or(-1) as u32);
            }
        };
        match read_value(&key, value) {
            Ok(Some(_)) => Outcome::Ok,
            Ok(None) => Outcome::Failed(ERROR_FILE_NOT_FOUND as i32),
            Err(error) => Outcome::win32(error.raw_os_error().unwrap_or(-1) as u32),
        }
    }

    /// 删除 `HKCU\<subkey>` 整棵子树（测试收尾用：沙箱失守时清掉它写下的键）。
    pub fn reg_delete_tree(subkey: &str) -> Outcome {
        let path = wide_z(subkey);
        // SAFETY: 路径以 NUL 结尾。
        let status = unsafe {
            windows_sys::Win32::System::Registry::RegDeleteTreeW(HKEY_CURRENT_USER, path.as_ptr())
        };
        if status == ERROR_SUCCESS {
            // SAFETY: 同上；RegDeleteTreeW 只删子项与值，键本身另删。
            let status = unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, path.as_ptr()) };
            return Outcome::win32(status);
        }
        Outcome::win32(status)
    }

    // ---------------- 进程 ----------------

    /// 以 `access` 打开进程号为 `pid` 的进程。
    pub fn process_open(pid: u32, access: u32) -> Outcome {
        // SAFETY: 成功时句柄交给 OwnedHandle 立即关闭。
        let handle = unsafe { OpenProcess(access, 0, pid) };
        if handle.is_null() {
            return Outcome::last();
        }
        // SAFETY: 成功返回的新句柄。
        drop(unsafe { owned(handle) });
        Outcome::Ok
    }

    /// 打开另一个进程并读它 `address` 处的 `len` 字节：（打开的结果，读到的字节）。
    pub fn process_read(pid: u32, address: usize, len: usize) -> (Outcome, Option<Vec<u8>>) {
        // SAFETY: 成功时句柄交给 OwnedHandle。
        let handle = unsafe { OpenProcess(0x0010 | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if handle.is_null() {
            return (Outcome::last(), None);
        }
        // SAFETY: 成功返回的新句柄。
        let handle = unsafe { owned(handle) };
        let mut buffer = vec![0u8; len];
        let mut read = 0usize;
        // SAFETY: 目标地址在另一个进程里，由系统检查；本地缓冲区长度如实给出。
        let ok = unsafe {
            windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory(
                raw(&handle),
                address as *const c_void,
                buffer.as_mut_ptr().cast(),
                len,
                &mut read,
            )
        };
        if ok == 0 {
            return (Outcome::Ok, None);
        }
        buffer.truncate(read);
        (Outcome::Ok, Some(buffer))
    }

    /// 进程表里有这个进程号、且映像名（不区分大小写）为 `image` 的进程。
    pub fn process_running(pid: u32, image: &str) -> bool {
        // SAFETY: 标准的 ToolHelp 进程枚举；快照句柄交给 OwnedHandle。
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snapshot == INVALID_HANDLE_VALUE {
                return false;
            }
            let snapshot = owned(snapshot);
            let mut entry: PROCESSENTRY32W = std::mem::zeroed();
            entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
            let mut more = Process32FirstW(raw(&snapshot), &mut entry) != 0;
            while more {
                if entry.th32ProcessID == pid {
                    let name = String::from_utf16_lossy(until_nul(&entry.szExeFile));
                    return name.eq_ignore_ascii_case(image);
                }
                more = Process32NextW(raw(&snapshot), &mut entry) != 0;
            }
            false
        }
    }

    /// 把自己放进一个新建的作业（试图脱离或嵌套作业）。
    pub fn job_assign_self_to_new() -> Outcome {
        // SAFETY: 无名作业；成功时交给 OwnedHandle（关闭不影响进程：新作业没有“关闭即杀”）。
        unsafe {
            let job = CreateJobObjectW(null(), null());
            if job.is_null() {
                return Outcome::last();
            }
            let job = owned(job);
            if windows_sys::Win32::System::JobObjects::AssignProcessToJobObject(
                raw(&job),
                GetCurrentProcess(),
            ) == 0
            {
                return Outcome::last();
            }
            Outcome::Ok
        }
    }

    /// 内核态忙等：反复让出处理器（大部分时间花在内核里），用来证明作业的 CPU 上限也算内核时间。
    pub fn kernel_spin() -> ! {
        loop {
            // SAFETY: 无参数的系统调用。
            unsafe { windows_sys::Win32::System::Threading::SwitchToThread() };
        }
    }

    // ---------------- RPC 端点映射器（rpcrt4，动态加载） ----------------

    /// 一次 RPC 操作失败在哪一步（`load`、`binding`、`register`、`unregister`、`inquire`、`next`）、结果是什么
    /// （RPC_STATUS 按 Win32 错误码记，5 为拒绝）。
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct RpcFailure {
        pub step: &'static str,
        pub outcome: Outcome,
    }

    impl std::fmt::Display for RpcFailure {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "{}:{}", self.step, self.outcome)
        }
    }

    fn rpc(symbol: &'static CStr) -> Result<unsafe extern "system" fn() -> isize, RpcFailure> {
        load_export("rpcrt4.dll", symbol).ok_or_else(|| RpcFailure {
            step: "load",
            outcome: Outcome::last(),
        })
    }

    fn rpc_check(step: &'static str, status: i32) -> Result<(), RpcFailure> {
        match Outcome::win32(status as u32) {
            Outcome::Ok => Ok(()),
            outcome => Err(RpcFailure { step, outcome }),
        }
    }

    /// RPC_SERVER_INTERFACE（x64，96 字节）：只填长度、接口标识（`uuid` v1.0）与传输语法（NDR 2.0）。
    fn interface_spec(uuid: &[u8; 16]) -> Box<[u64; 12]> {
        let mut words = Box::new([0u64; 12]);
        // SAFETY: 96 字节的 u64 数组按字节写。
        let bytes = unsafe { std::slice::from_raw_parts_mut(words.as_mut_ptr().cast::<u8>(), 96) };
        bytes[0..4].copy_from_slice(&96u32.to_le_bytes());
        bytes[4..20].copy_from_slice(uuid);
        bytes[20..22].copy_from_slice(&1u16.to_le_bytes());
        bytes[24..40].copy_from_slice(&[
            0x04, 0x5d, 0x88, 0x8a, 0xeb, 0x1c, 0xc9, 0x11, 0x9f, 0xe8, 0x08, 0x00, 0x2b, 0x10,
            0x48, 0x60,
        ]);
        bytes[40..42].copy_from_slice(&2u16.to_le_bytes());
        words
    }

    /// 由字符串绑定（如 `ncalrpc:[name]`）建绑定句柄与只含它的 RPC_BINDING_VECTOR。
    fn binding_vector(string_binding: &str) -> Result<(usize, Box<[u64; 2]>), RpcFailure> {
        type FromString = unsafe extern "system" fn(*const u16, *mut usize) -> i32;
        let function = rpc(c"RpcBindingFromStringBindingW")?;
        let text = wide_z(string_binding);
        let mut binding = 0usize;
        // SAFETY: rpcdce.h 的签名；字符串以 NUL 结尾，输出参数指向本地变量。
        let status = unsafe {
            let function: FromString = cast_export(function);
            function(text.as_ptr(), &mut binding)
        };
        rpc_check("binding", status)?;
        Ok((binding, Box::new([1, binding as u64])))
    }

    fn binding_free(binding: &mut usize) {
        type Free = unsafe extern "system" fn(*mut usize) -> i32;
        if let Ok(function) = rpc(c"RpcBindingFree") {
            // SAFETY: 句柄由 RpcBindingFromStringBindingW 或 RpcMgmtEpEltInqNextW 给出，只释放一次。
            unsafe {
                let function: Free = cast_export(function);
                function(binding);
            }
        }
    }

    type EpCall = unsafe extern "system" fn(*const c_void, *const c_void, *const c_void) -> i32;
    type EpRegisterCall =
        unsafe extern "system" fn(*const c_void, *const c_void, *const c_void, *const u16) -> i32;

    /// 在本机端点映射库里的一条登记；离开作用域时注销（[`EpRegistration::keep`] 让它留下，看进程结束后是否残留）。
    pub struct EpRegistration {
        ifspec: Box<[u64; 12]>,
        vector: Box<[u64; 2]>,
        binding: usize,
        keep: bool,
    }

    impl EpRegistration {
        /// 不注销，也不释放绑定（进程结束时由系统收拾）。
        pub fn keep(mut self) {
            self.keep = true;
        }
    }

    impl Drop for EpRegistration {
        fn drop(&mut self) {
            if self.keep {
                return;
            }
            if let Ok(function) = rpc(c"RpcEpUnregister") {
                // SAFETY: 接口与绑定向量与登记时相同，且仍然存活。
                unsafe {
                    let function: EpCall = cast_export(function);
                    function(
                        self.ifspec.as_ptr().cast(),
                        self.vector.as_ptr().cast(),
                        null(),
                    );
                }
            }
            binding_free(&mut self.binding);
        }
    }

    /// `RpcEpRegisterW`：以接口 `uuid` v1.0、绑定 `string_binding` 登记一条带 `annotation`（至多 63 个字符）的条目。
    pub fn ep_register(
        uuid: &[u8; 16],
        string_binding: &str,
        annotation: &str,
    ) -> Result<EpRegistration, RpcFailure> {
        let function = rpc(c"RpcEpRegisterW")?;
        let ifspec = interface_spec(uuid);
        let (mut binding, vector) = binding_vector(string_binding)?;
        let text = wide_z(annotation);
        // SAFETY: rpcdce.h 的签名；接口、向量、注释在调用期间存活；不带对象 UUID。
        let status = unsafe {
            let function: EpRegisterCall = cast_export(function);
            function(
                ifspec.as_ptr().cast(),
                vector.as_ptr().cast(),
                null(),
                text.as_ptr(),
            )
        };
        if let Err(failure) = rpc_check("register", status) {
            binding_free(&mut binding);
            return Err(RpcFailure {
                step: "register",
                ..failure
            });
        }
        Ok(EpRegistration {
            ifspec,
            vector,
            binding,
            keep: false,
        })
    }

    /// `RpcEpUnregister`：注销以 `uuid`、`string_binding` 登记的条目（清理别的进程留下的登记）。
    pub fn ep_unregister(uuid: &[u8; 16], string_binding: &str) -> Result<(), RpcFailure> {
        let function = rpc(c"RpcEpUnregister")?;
        let ifspec = interface_spec(uuid);
        let (mut binding, vector) = binding_vector(string_binding)?;
        // SAFETY: rpcdce.h 的签名；参数在调用期间存活。
        let status = unsafe {
            let function: EpCall = cast_export(function);
            function(ifspec.as_ptr().cast(), vector.as_ptr().cast(), null())
        };
        binding_free(&mut binding);
        rpc_check("unregister", status)
    }

    /// 枚举本机端点映射库里接口为 `uuid` 的条目（`RpcMgmtEpEltInqBegin` 按接口匹配，全部版本），返回各条的注释。
    pub fn ep_lookup(uuid: &[u8; 16]) -> Result<Vec<String>, RpcFailure> {
        type Begin = unsafe extern "system" fn(
            *mut c_void,
            u32,
            *const c_void,
            u32,
            *const c_void,
            *mut usize,
        ) -> i32;
        type Next = unsafe extern "system" fn(
            usize,
            *mut c_void,
            *mut usize,
            *mut c_void,
            *mut *mut u16,
        ) -> i32;
        type Done = unsafe extern "system" fn(*mut usize) -> i32;
        type StringFree = unsafe extern "system" fn(*mut *mut u16) -> i32;
        let begin = rpc(c"RpcMgmtEpEltInqBegin")?;
        let next = rpc(c"RpcMgmtEpEltInqNextW")?;
        let done = rpc(c"RpcMgmtEpEltInqDone")?;
        let free = rpc(c"RpcStringFreeW")?;
        // RPC_IF_ID：GUID 加主、次版本。
        let mut if_id = [0u32; 5];
        // SAFETY: 20 字节的 u32 数组按字节写。
        unsafe {
            std::slice::from_raw_parts_mut(if_id.as_mut_ptr().cast::<u8>(), 20)[..16]
                .copy_from_slice(uuid);
        }
        if_id[4] = 1;
        let mut context = 0usize;
        // SAFETY: rpcdce.h 的签名；空的端点映射绑定表示本机；RPC_C_EP_MATCH_BY_IF = 1，RPC_C_VERS_ALL = 1。
        let status = unsafe {
            let begin: Begin = cast_export(begin);
            begin(
                null_mut(),
                1,
                if_id.as_ptr().cast(),
                1,
                null(),
                &mut context,
            )
        };
        rpc_check("inquire", status)?;
        let mut annotations = Vec::new();
        let mut result = Ok(());
        for _ in 0..10_000 {
            let mut found_if = [0u32; 5];
            let mut binding = 0usize;
            let mut object = [0u32; 4];
            let mut annotation: *mut u16 = null_mut();
            // SAFETY: 输出参数都指向本地变量；返回的注释与绑定用后释放。
            let status = unsafe {
                let next: Next = cast_export(next);
                next(
                    context,
                    found_if.as_mut_ptr().cast(),
                    &mut binding,
                    object.as_mut_ptr().cast(),
                    &mut annotation,
                )
            };
            if status == 1772 {
                // RPC_X_NO_MORE_ENTRIES
                break;
            }
            if let Err(failure) = rpc_check("next", status) {
                result = Err(failure);
                break;
            }
            if !annotation.is_null() {
                // SAFETY: 系统给出的以 NUL 结尾的宽字符串，读到 NUL 为止（至多 256 个单元）。
                let text = unsafe {
                    let mut len = 0;
                    while len < 256 && *annotation.add(len) != 0 {
                        len += 1;
                    }
                    String::from_utf16_lossy(std::slice::from_raw_parts(annotation, len))
                };
                annotations.push(text);
                // SAFETY: 由 RpcMgmtEpEltInqNextW 分配。
                unsafe {
                    let free: StringFree = cast_export(free);
                    free(&mut annotation);
                }
            }
            if binding != 0 {
                binding_free(&mut binding);
            }
        }
        // SAFETY: 上下文由 RpcMgmtEpEltInqBegin 给出，只结束一次。
        unsafe {
            let done: Done = cast_export(done);
            done(&mut context);
        }
        result.map(|()| annotations)
    }

    // ---------------- 句柄、控制台、标准输入 ----------------

    /// 本进程带“可继承”属性的句柄（句柄信息查询接口，不逐个试句柄值）。
    pub fn inherited_handles() -> io::Result<Vec<usize>> {
        super::inherited_handles()
    }

    /// 建一个可继承的无名事件（核心一侧放的金丝雀句柄）：返回它与它的句柄值。
    pub fn inheritable_event() -> io::Result<(Kept, usize)> {
        let attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: null_mut(),
            bInheritHandle: 1,
        };
        // SAFETY: 无名事件；成功时交给 OwnedHandle。
        unsafe {
            let event = CreateEventW(&attributes, 1, 0, null());
            if event.is_null() {
                return Err(last_error());
            }
            Ok((
                Kept {
                    _handle: owned(event),
                },
                event as usize,
            ))
        }
    }

    /// 本进程的控制台标题（`GetConsoleTitleW`）。没有控制台或读不到为 `Err`。
    pub fn console_title() -> Result<String, Outcome> {
        type Get = unsafe extern "system" fn(*mut u16, u32) -> u32;
        let Some(get) = proc_address("kernel32.dll", c"GetConsoleTitleW") else {
            return Err(Outcome::Failed(STATUS_PROCEDURE_NOT_FOUND));
        };
        let mut buffer = vec![0u16; 1024];
        // SAFETY: 缓冲区长度如实给出。
        let len = unsafe {
            let get: Get = cast_export(get);
            get(buffer.as_mut_ptr(), buffer.len() as u32)
        };
        if len == 0 {
            return Err(Outcome::last());
        }
        Ok(String::from_utf16_lossy(until_nul(&buffer)))
    }

    /// 设本进程控制台的标题（测试进程放金丝雀用）。
    pub fn console_title_set(title: &str) -> Outcome {
        type Set = unsafe extern "system" fn(*const u16) -> i32;
        let Some(set) = proc_address("kernel32.dll", c"SetConsoleTitleW") else {
            return Outcome::Failed(STATUS_PROCEDURE_NOT_FOUND);
        };
        let title = wide_z(title);
        // SAFETY: 标题以 NUL 结尾。
        let ok = unsafe {
            let set: Set = cast_export(set);
            set(title.as_ptr())
        };
        if ok == 0 {
            Outcome::last()
        } else {
            Outcome::Ok
        }
    }

    /// 标准输入的文件类型（`GetFileType`：1 磁盘、2 字符设备、3 管道），以及它是不是控制台（`GetConsoleMode` 成功）。
    pub fn stdin_kind() -> (u32, bool) {
        type Mode = unsafe extern "system" fn(HANDLE, *mut u32) -> i32;
        let handle = std::io::stdin().as_raw_handle();
        // SAFETY: 标准输入句柄在进程生命期内有效（可能为空，空句柄时系统返回未知类型）。
        let kind = unsafe { windows_sys::Win32::Storage::FileSystem::GetFileType(handle) };
        let console = proc_address("kernel32.dll", c"GetConsoleMode").is_some_and(|mode| {
            let mut value = 0u32;
            // SAFETY: 输出参数指向本地变量。
            unsafe {
                let mode: Mode = cast_export(mode);
                mode(handle, &mut value) != 0
            }
        });
        (kind, console)
    }
}

/// 崩溃矩阵里“敌意 worker”调用的原始操作（`crash-probe`；规范第 16.1 节转储与登记附加文件两组、第 16.3 节）。
/// 只供测试，产品构建里没有这个模块。
#[cfg(feature = "crash-probe")]
pub mod hostile {
    use super::*;

    pub use super::ProbeOutcome as Outcome;

    /// 撤销进程内的全部转储与报告设置：`SetErrorMode(0)`、`WerSetFlags(0)`、清掉未处理异常过滤器。
    /// 返回之前的错误模式与 `WerSetFlags` 的结果。
    pub fn undo_in_process_settings() -> (u32, Outcome) {
        // SAFETY: 进程级设置，无指针参数。
        unsafe {
            let previous = windows_sys::Win32::System::Diagnostics::Debug::SetErrorMode(0);
            let flags = windows_sys::Win32::System::ErrorReporting::WerSetFlags(0);
            windows_sys::Win32::System::Diagnostics::Debug::SetUnhandledExceptionFilter(None);
            (previous, Outcome::hresult(flags))
        }
    }

    /// `__fastfail(FAST_FAIL_FATAL_APP_EXIT)`：`int 0x29`，不经任何用户态处理。
    pub fn fast_fail() -> ! {
        // SAFETY: 故意终止进程；int 0x29 不返回。
        #[cfg(target_arch = "x86_64")]
        unsafe {
            std::arch::asm!("int 0x29", in("ecx") 7u32, options(noreturn));
        };
        #[cfg(not(target_arch = "x86_64"))]
        crate::win::probe::fast_fail();
    }

    /// 把自己进程与当前线程对象的权限改回宽松（`D:(A;;GA;;;WD)`），撤销核心施加的 `proc_dacl`。
    pub fn relax_own_object_dacls() -> (Outcome, Outcome) {
        let Ok(descriptor) = sd_from_sddl("D:(A;;GA;;;WD)(A;;GA;;;AC)(A;;GA;;;S-1-15-2-2)") else {
            return (Outcome::Failed(-1), Outcome::Failed(-1));
        };
        let mut present = 0i32;
        let mut defaulted = 0i32;
        let mut dacl: *mut ACL = null_mut();
        // SAFETY: 描述符由 sd_from_sddl 建出并存活到函数结束；输出参数指向本地变量。
        let ok = unsafe {
            GetSecurityDescriptorDacl(descriptor.0, &mut present, &mut dacl, &mut defaulted)
        };
        if ok == 0 || dacl.is_null() {
            return (Outcome::last(), Outcome::last());
        }
        let set = |handle: HANDLE| {
            // SAFETY: 伪句柄对自身有全部权限；DACL 指向存活的描述符内部。
            let status = unsafe {
                windows_sys::Win32::Security::Authorization::SetSecurityInfo(
                    handle,
                    SE_KERNEL_OBJECT,
                    DACL_SECURITY_INFORMATION,
                    null_mut(),
                    null_mut(),
                    dacl,
                    null(),
                )
            };
            Outcome::win32(status)
        };
        // SAFETY: 两个伪句柄。
        let (process, thread) = unsafe {
            (
                GetCurrentProcess(),
                windows_sys::Win32::System::Threading::GetCurrentThread(),
            )
        };
        (set(process), set(thread))
    }

    /// `WerRegisterFile(路径, 其他类型, 0)`：让 WER 在报告里附上这个文件。
    pub fn wer_register_file(path: &Path) -> Outcome {
        type Register = unsafe extern "system" fn(*const u16, u32, u32) -> i32;
        let Some(function) = load_export("kernel32.dll", c"WerRegisterFile") else {
            return Outcome::Failed(STATUS_PROCEDURE_NOT_FOUND);
        };
        let path = wide_z_os(path.as_os_str());
        // SAFETY: 路径以 NUL 结尾；WerRegFileTypeOther = 2。
        let hresult = unsafe {
            let register: Register = cast_export(function);
            register(path.as_ptr(), 2, 0)
        };
        Outcome::hresult(hresult)
    }

    /// `WerRegisterMemoryBlock`：让 WER 在转储里附上这块内存（`'static`，进程结束前一直有效）。
    pub fn wer_register_memory_block(block: &'static [u8]) -> Outcome {
        type Register = unsafe extern "system" fn(*const c_void, u32) -> i32;
        let Some(function) = load_export("kernel32.dll", c"WerRegisterMemoryBlock") else {
            return Outcome::Failed(STATUS_PROCEDURE_NOT_FOUND);
        };
        // SAFETY: 内存块在进程生命期内有效，长度如实给出。
        let hresult = unsafe {
            let register: Register = cast_export(function);
            register(block.as_ptr().cast(), block.len() as u32)
        };
        Outcome::hresult(hresult)
    }

    /// `WerReportCreate` 加 `WerReportSubmit`（排队、进程外、不要界面）：返回两步各自的结果。
    pub fn wer_report_create_and_submit(event_type: &str) -> (Outcome, Outcome) {
        type Create = unsafe extern "system" fn(*const u16, u32, *const c_void, *mut HANDLE) -> i32;
        type Submit = unsafe extern "system" fn(HANDLE, u32, u32, *mut u32) -> i32;
        type Close = unsafe extern "system" fn(HANDLE) -> i32;
        let (Some(create), Some(submit), Some(close)) = (
            load_export("wer.dll", c"WerReportCreate"),
            load_export("wer.dll", c"WerReportSubmit"),
            load_export("wer.dll", c"WerReportCloseHandle"),
        ) else {
            let missing = Outcome::Failed(STATUS_PROCEDURE_NOT_FOUND);
            return (missing, missing);
        };
        let event = wide_z(event_type);
        let mut report: HANDLE = null_mut();
        // SAFETY: 签名按 werapi.h；事件名以 NUL 结尾；报告句柄用后关闭。
        unsafe {
            let create: Create = cast_export(create);
            let submit: Submit = cast_export(submit);
            let close: Close = cast_export(close);
            // WerReportCritical = 1
            let created = Outcome::hresult(create(event.as_ptr(), 1, null(), &mut report));
            if !created.is_ok() || report.is_null() {
                return (created, Outcome::Failed(-1));
            }
            let mut result = 0u32;
            // WerConsentApproved = 2；WER_SUBMIT_QUEUE 0x4 | WER_SUBMIT_NO_CLOSE_UI 0x40 | WER_SUBMIT_OUTOFPROCESS 0x20
            let submitted = Outcome::hresult(submit(report, 2, 0x4 | 0x20 | 0x40, &mut result));
            close(report);
            (created, submitted)
        }
    }

    /// `RaiseFailFastException` 带自定的异常码与异常地址（不带“由系统生成异常地址”的标志）：
    /// 看应用程序日志的 1000 事件里异常码与偏移是否原样出现，即 worker 每次崩溃能往日志里写多少位。
    /// `no_dialog` 为真时带 `FAIL_FAST_NO_HARD_ERROR_DLG`（本机实测不带它、错误模式又被撤销为 0 时进程挂住）。
    pub fn fail_fast_with(code: u32, address: usize, no_dialog: bool) -> ! {
        // SAFETY: 记录是本地变量；故意终止进程，不返回。
        unsafe {
            let mut record: windows_sys::Win32::System::Diagnostics::Debug::EXCEPTION_RECORD =
                std::mem::zeroed();
            record.ExceptionCode = code as i32;
            record.ExceptionFlags = 1; // EXCEPTION_NONCONTINUABLE
            record.ExceptionAddress = address as *mut c_void;
            windows_sys::Win32::System::Diagnostics::Debug::RaiseFailFastException(
                &record,
                null(),
                if no_dialog { 0x2 } else { 0 },
            );
        }
        std::process::abort()
    }

    /// 文件属主的 SID（`S-1-…`），读不到为 `None`。用来判断 WER 目录里的新文件是谁建的（SYSTEM 即 WER 服务）。
    pub fn file_owner_sid(path: &Path) -> Option<String> {
        let wide = wide_z_os(path.as_os_str());
        let mut owner: PSID = null_mut();
        let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
        // SAFETY: 路径以 NUL 结尾；输出参数指向本地变量；描述符交给 LocalMem 释放，owner 指向它的内部。
        let status = unsafe {
            GetNamedSecurityInfoW(
                wide.as_ptr(),
                SE_FILE_OBJECT,
                0x0000_0001, // OWNER_SECURITY_INFORMATION
                &mut owner,
                null_mut(),
                null_mut(),
                null_mut(),
                &mut descriptor,
            )
        };
        let _descriptor = LocalMem(descriptor);
        if status != ERROR_SUCCESS {
            return None;
        }
        // SAFETY: owner 指向存活的描述符里的有效 SID。
        unsafe { Sid::from_ptr(owner) }.map(|sid| sid.to_sid_string())
    }

    /// `WerRegisterAppLocalDump(相对路径)`（较新的系统才有；取不到为 `Failed(STATUS_PROCEDURE_NOT_FOUND)`）。
    pub fn wer_register_app_local_dump(relative: &str) -> Outcome {
        type Register = unsafe extern "system" fn(*const u16) -> i32;
        let function = load_export("kernel32.dll", c"WerRegisterAppLocalDump")
            .or_else(|| load_export("kernelbase.dll", c"WerRegisterAppLocalDump"))
            .or_else(|| load_export("wer.dll", c"WerRegisterAppLocalDump"));
        let Some(function) = function else {
            return Outcome::Failed(STATUS_PROCEDURE_NOT_FOUND);
        };
        let path = wide_z(relative);
        // SAFETY: 路径以 NUL 结尾。
        let hresult = unsafe {
            let register: Register = cast_export(function);
            register(path.as_ptr())
        };
        Outcome::hresult(hresult)
    }
}

#[cfg(test)]
mod tests {
    //! 单元测试：两条 SID 推导路线、读回能识别出故意少施加的项（故障注入只在测试构建里存在）、单值形式、
    //! 子进程里的句柄白名单、纯函数。会启动子进程的用例把单元测试程序自己复制进授了权的临时 runtime 目录，
    //! 以 `child_mode` 一项作为子进程入口（环境变量 `SBXW_CHILD` 选角色）。

    use std::collections::HashSet;
    use std::io::Read;
    use std::sync::atomic::AtomicU32;
    use std::sync::mpsc;
    use std::thread;

    use super::*;
    use crate::sandbox::spawn_guard;

    const CAPABILITY: &str = "clairmapSbxwUnitRuntime";
    const PREFIX: &str = "clairmap-sbxw-unit";
    /// 单元测试程序链接了剪贴板（user32），禁用 win32k 时起不来（规范第 3.7 节），所以子进程关掉这一项。
    const UNIT_CHILD_OFF: &[Mitigation] = &[Mitigation::Win32k];
    const CHILD_MEMORY: u64 = 512 * 1024 * 1024;
    const CHILD_CPU_SECS: u64 = 60;

    /// 子进程入口：正常测试运行里 `SBXW_CHILD` 不存在，什么也不做。
    #[test]
    fn child_mode() {
        let Ok(role) = std::env::var("SBXW_CHILD") else {
            return;
        };
        match role.as_str() {
            "handles" => {
                let inherited: Vec<usize> = inherited_handles().unwrap_or_default();
                let standard = [
                    std::io::stdin().as_raw_handle() as usize,
                    std::io::stdout().as_raw_handle() as usize,
                    std::io::stderr().as_raw_handle() as usize,
                ];
                let check = match confine_handle_self_check() {
                    Ok(()) => "ok".to_string(),
                    Err(error) => format!("{error:?}"),
                };
                println!("SBXW inherited={inherited:?}");
                println!("SBXW standard={standard:?}");
                println!("SBXW check={check}");
            }
            other => println!("SBXW unknown-role={other}"),
        }
    }

    /// 授了权的临时 runtime 目录，里面是单元测试程序的副本。
    struct Runtime {
        dir: PathBuf,
        exe: PathBuf,
    }

    impl Runtime {
        fn new(label: &str) -> Self {
            static COUNTER: AtomicU32 = AtomicU32::new(0);
            let dir = std::env::temp_dir().join(format!(
                "clairmap-sbxw-unit-{label}-{}-{}",
                std::process::id(),
                COUNTER.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&dir).expect("建 runtime 目录");
            grant_runtime_dir(&dir, CAPABILITY).expect("授权 runtime 目录");
            let exe = dir.join("sbxw-unit-child.exe");
            std::fs::copy(std::env::current_exe().expect("测试程序路径"), &exe)
                .expect("复制测试程序");
            Self { dir, exe }
        }
    }

    impl Drop for Runtime {
        fn drop(&mut self) {
            for _ in 0..40 {
                if std::fs::remove_dir_all(&self.dir).is_ok() || !self.dir.exists() {
                    return;
                }
                thread::sleep(Duration::from_millis(50));
            }
        }
    }

    fn system_root() -> OsString {
        std::env::var_os("SystemRoot").unwrap_or_else(|| OsString::from(r"C:\Windows"))
    }

    const CHILD_ARGS: &[&str] = &[
        "sandbox_win::tests::child_mode",
        "--exact",
        "--nocapture",
        "--test-threads=1",
        "-q",
    ];

    fn spec<'a>(
        runtime: &'a Runtime,
        env: &'a [(&'a str, &'a OsStr)],
        off: &'a [Mitigation],
    ) -> LaunchSpec<'a> {
        LaunchSpec {
            exe: &runtime.exe,
            runtime_dir: &runtime.dir,
            args: CHILD_ARGS,
            env,
            memory_bytes: CHILD_MEMORY,
            cpu_secs: CHILD_CPU_SECS,
            capability_name: CAPABILITY,
            container_prefix: PREFIX,
            mitigations_off: off,
            microsoft_signed_only: false,
        }
    }

    fn launch_test(spec: &LaunchSpec<'_>, faults: Faults) -> Confined {
        let _guard = spawn_guard();
        launch_with(spec, faults).expect("沙箱启动")
    }

    /// 挂起的子进程（只读回，不运行）：令牌、作业与缓解策略都在创建时定下。
    fn suspended(runtime: &Runtime, faults: Faults) -> Confined {
        let root = system_root();
        let env = [("SystemRoot", root.as_os_str())];
        launch_test(
            &spec(runtime, &env, UNIT_CHILD_OFF),
            Faults {
                suspended: true,
                ..faults
            },
        )
    }

    fn windows(readback: Readback) -> WindowsReadback {
        assert!(readback.linux.is_none());
        readback.windows.expect("Windows 读回")
    }

    fn mitigation(readback: &WindowsReadback, wanted: Mitigation) -> HardeningCheck {
        readback
            .mitigations
            .iter()
            .find(|(item, _)| *item == wanted)
            .map(|(_, check)| *check)
            .expect("每项缓解策略都有读回")
    }

    /// 完整配置下读回逐项与期望一致（单元测试版：挂起的子进程；运行中的版本在集成测试里）。
    fn assert_consistent(readback: &WindowsReadback) {
        let (memory, cpu) = (CHILD_MEMORY, CHILD_CPU_SECS);
        assert_eq!(readback.app_container, Observed::Value(true));
        assert_eq!(readback.container_sid_matches, Observed::Value(true));
        assert_eq!(readback.capabilities_exact, Observed::Value(true));
        assert_eq!(readback.lpac, Observed::Value(true));
        assert_eq!(readback.restricted_sids_exact, Observed::Value(true));
        assert_eq!(readback.in_job, Observed::Value(true));
        assert_eq!(readback.job_kill_on_close, Observed::Value(true));
        assert_eq!(readback.job_breakaway_allowed, Observed::Value(false));
        assert_eq!(readback.job_active_process_limit, Observed::Value(1));
        assert_eq!(
            readback.job_ui_restrictions,
            Observed::Value(JOB_UI_LIMITS_ALL)
        );
        assert_eq!(readback.job_process_memory_limit, Observed::Value(memory));
        assert_eq!(
            readback.job_process_time_limit_100ns,
            Observed::Value(cpu * 10_000_000)
        );
        assert_eq!(
            readback.child_process_blocked,
            expected_child_policy_readback()
        );
        for (item, check) in &readback.mitigations {
            if UNIT_CHILD_OFF.contains(item) {
                assert!(!check.applied, "{item:?}");
                continue;
            }
            assert!(check.applied, "{item:?}");
            if *item == Mitigation::Cet {
                assert!(
                    matches!(check.observed, Observed::Value(true) | Observed::Absent),
                    "{item:?}: {check:?}"
                );
            } else {
                assert_eq!(check.observed, Observed::Value(true), "{item:?}");
            }
        }
        assert_eq!(
            readback.proc_dacl,
            HardeningCheck {
                applied: true,
                observed: Observed::Value(true)
            }
        );
        assert_eq!(readback.job_die.observed, Observed::Value(true));
        assert_eq!(readback.error_mode.observed, Observed::Value(true));
    }

    // REQ: SBX-002
    #[test]
    fn sbx_002_capability_sid_routes_agree_bit_for_bit() {
        // 只比自定义名字：系统对少数旧的知名 capability（如 documentsLibrary）给出短的固定 SID（S-1-15-3-7），
        // 不走哈希。产品的运行时 capability 是自定义名字，两条路线一致。
        for name in [
            CAPABILITY,
            "clairmapRuntime",
            "lpacCom",
            "registryRead",
            "MiXeD.Case-Name_42",
        ] {
            let manual = capability_sid_by_hash(name).expect("手工推导");
            let text = manual.to_sid_string();
            assert!(text.starts_with("S-1-15-3-1024-"), "{text}");
            // S、1、15、3、1024 加 8 个子机构。
            assert_eq!(text.split('-').count(), 13, "{text}");
            // 大小写不影响结果（先转大写）。
            assert_eq!(
                capability_sid_by_hash(&name.to_lowercase()).expect("小写"),
                manual
            );
            match capability_sid_by_system(name).expect("系统推导") {
                Some(system) => {
                    assert_eq!(system.bytes(), manual.bytes(), "{name}");
                    assert_eq!(capability_sid(name).expect("首选路线"), manual);
                }
                None => println!(
                    "跳过系统路线的比对：本机没有导出 DeriveCapabilitySidsFromName（如 Server 2016）"
                ),
            }
        }
        assert!(capability_sid_by_hash("").is_err());
        assert!(capability_sid_by_system("a\0b").is_err());
    }

    // REQ: SBX-002
    #[test]
    fn sbx_002_readback_matches_the_full_confinement() {
        let runtime = Runtime::new("full");
        let confined = suspended(&runtime, Faults::default());
        let readback = windows(confined.readback());
        assert_consistent(&readback);
        // 未提升时“管理员组仅拒绝”与“特权最少”不适用。
        if admin_enabled().expect("查询管理员组") {
            assert_eq!(readback.admin_deny_only, Observed::Value(true));
            assert_eq!(readback.privileges_minimal, Observed::Value(true));
        } else {
            assert_eq!(readback.admin_deny_only, Observed::Absent);
            assert_eq!(readback.privileges_minimal, Observed::Absent);
        }
    }

    // REQ: SBX-002
    #[test]
    fn sbx_002_readback_flags_a_launch_without_lpac() {
        let runtime = Runtime::new("nolpac");
        let confined = suspended(
            &runtime,
            Faults {
                no_lpac: true,
                ..Faults::default()
            },
        );
        let readback = windows(confined.readback());
        assert_eq!(readback.lpac, Observed::Value(false), "LPAC 缺失要读得出来");
        assert_eq!(readback.app_container, Observed::Value(true));
        assert_eq!(readback.restricted_sids_exact, Observed::Value(true));
    }

    // REQ: SBX-002
    #[test]
    fn sbx_002_readback_flags_a_launch_without_the_restricted_token() {
        let runtime = Runtime::new("norestrict");
        let confined = suspended(
            &runtime,
            Faults {
                no_restricted_token: true,
                ..Faults::default()
            },
        );
        let readback = windows(confined.readback());
        assert_eq!(
            readback.restricted_sids_exact,
            Observed::Value(false),
            "受限令牌缺失要读得出来"
        );
        assert_eq!(readback.lpac, Observed::Value(true));
    }

    // REQ: SBX-002
    #[test]
    fn sbx_002_readback_flags_a_silently_dropped_mitigation() {
        let runtime = Runtime::new("nodyn");
        let confined = suspended(
            &runtime,
            Faults {
                drop_mitigation: Some(Mitigation::DynamicCode),
                ..Faults::default()
            },
        );
        let readback = windows(confined.readback());
        assert_eq!(
            mitigation(&readback, Mitigation::DynamicCode),
            HardeningCheck {
                applied: true,
                observed: Observed::Value(false)
            },
            "声称施加、实际没有：读回不一致"
        );
        assert_eq!(
            mitigation(&readback, Mitigation::StrictHandle).observed,
            Observed::Value(true)
        );
    }

    // REQ: SBX-002
    /// 本机上子进程策略读回的期望值：1709 起读得到 `true`；更早的系统（Server 2016）没有这个查询，是 `Absent`。
    fn expected_child_policy_readback() -> Observed<bool> {
        if os_build().is_some_and(|build| build < FIRST_CHILD_POLICY_QUERY_BUILD) {
            Observed::Absent
        } else {
            Observed::Value(true)
        }
    }

    /// 子进程策略的读回按系统版本分三种：读到标志位；旧系统上“参数无效”是没有这个查询（`Absent`）；
    /// 其余一律读不到——新系统上的“参数无效”、旧系统上的别的错误、版本号取不到，都不能当成“系统不支持”放过。
    /// 实机：Server 2016（14393）上这个查询失败，此前被当成读回不一致，文件解析整个不可用。
    // REQ: SBX-002
    #[test]
    fn sbx_002_child_policy_readback_is_absent_only_on_systems_without_the_query() {
        let invalid = || Err(io::Error::from_raw_os_error(ERROR_INVALID_PARAMETER as i32));
        let denied = || Err(io::Error::from_raw_os_error(5));
        assert_eq!(
            child_policy_readback(Ok(1), Some(19045)),
            Observed::Value(true)
        );
        assert_eq!(
            child_policy_readback(Ok(0), Some(19045)),
            Observed::Value(false)
        );
        assert_eq!(
            child_policy_readback(Ok(1), Some(14393)),
            Observed::Value(true)
        );
        assert_eq!(
            child_policy_readback(invalid(), Some(14393)),
            Observed::Absent
        );
        assert_eq!(
            child_policy_readback(invalid(), Some(FIRST_CHILD_POLICY_QUERY_BUILD - 1)),
            Observed::Absent
        );
        assert_eq!(
            child_policy_readback(invalid(), Some(FIRST_CHILD_POLICY_QUERY_BUILD)),
            Observed::Unreadable
        );
        assert_eq!(
            child_policy_readback(invalid(), Some(26100)),
            Observed::Unreadable
        );
        assert_eq!(child_policy_readback(invalid(), None), Observed::Unreadable);
        assert_eq!(
            child_policy_readback(denied(), Some(14393)),
            Observed::Unreadable
        );
    }

    #[test]
    fn sbx_002_single_value_mitigation_form_still_launches_and_reads_back() {
        let runtime = Runtime::new("single");
        let confined = suspended(
            &runtime,
            Faults {
                force_form: Some(MitigationForm::Single),
                ..Faults::default()
            },
        );
        let readback = windows(confined.readback());
        // 单值形式没有第二个值：CET 按“系统不支持”读回，其余各项照常生效。
        assert_eq!(
            mitigation(&readback, Mitigation::Cet).observed,
            Observed::Absent
        );
        for item in [
            Mitigation::DynamicCode,
            Mitigation::StrictHandle,
            Mitigation::ExtensionPoint,
            Mitigation::Font,
            Mitigation::ImageRemote,
            Mitigation::ImageLowIl,
            Mitigation::Aslr,
            Mitigation::Cfg,
        ] {
            assert_eq!(
                mitigation(&readback, item),
                HardeningCheck {
                    applied: true,
                    observed: Observed::Value(true)
                },
                "{item:?}"
            );
        }
        // 本机（19045）的正常选择是双值形式。
        if os_build().is_some_and(|build| build >= FIRST_DOUBLE_FORM_BUILD) {
            assert_eq!(
                mitigation_form_for(os_build()),
                Observed::Value(MitigationForm::Double)
            );
        }
    }

    // REQ: SBX-002
    #[test]
    fn sbx_002_admin_drop_branch_reads_back_deny_only_and_minimal_privileges() {
        // 本机是未提升的管理员组用户：强制走“降权”分支，读回两项都应满足。
        let runtime = Runtime::new("dropadmin");
        let confined = suspended(
            &runtime,
            Faults {
                force_drop_admin: true,
                ..Faults::default()
            },
        );
        let readback = windows(confined.readback());
        assert_eq!(readback.admin_deny_only, Observed::Value(true));
        assert_eq!(readback.privileges_minimal, Observed::Value(true));
        assert_consistent(&readback);
    }

    /// 启动单元测试程序的子进程，读完标准输出，返回以 `SBXW ` 开头的行（去掉前缀）。
    fn run_child(runtime: &Runtime, role: &str, faults: Faults) -> (Vec<String>, ExitInfo) {
        let root = system_root();
        let role = OsString::from(role);
        let env = [
            ("SystemRoot", root.as_os_str()),
            ("SBXW_CHILD", role.as_os_str()),
        ];
        let mut confined = launch_test(&spec(runtime, &env, UNIT_CHILD_OFF), faults);
        let pipes = confined.take_stdio().expect("管道");
        drop(pipes.stdin);
        let (sender, receiver) = mpsc::channel();
        let mut stdout = pipes.stdout;
        thread::spawn(move || {
            let mut text = String::new();
            let _ = stdout.read_to_string(&mut text);
            let _ = sender.send(text);
        });
        let mut stderr = pipes.stderr;
        thread::spawn(move || {
            let mut sink = Vec::new();
            let _ = stderr.read_to_end(&mut sink);
        });
        let exit = confined
            .wait_timeout(Duration::from_secs(60))
            .expect("等待子进程")
            .expect("子进程在 60 秒内结束");
        let text = receiver
            .recv_timeout(Duration::from_secs(20))
            .unwrap_or_default();
        let lines = text
            .lines()
            .filter_map(|line| line.strip_prefix("SBXW "))
            .map(str::to_string)
            .collect();
        (lines, exit)
    }

    fn field<'a>(lines: &'a [String], name: &str) -> &'a str {
        lines
            .iter()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
            .unwrap_or_else(|| panic!("子进程没有报告 {name}：{lines:?}"))
    }

    fn handle_list(text: &str) -> HashSet<usize> {
        text.trim_matches(['[', ']'])
            .split(',')
            .filter_map(|item| item.trim().parse().ok())
            .collect()
    }

    /// 在核心进程里建一个可继承的事件：句柄白名单生效时它不能出现在子进程里。
    struct InheritableEvent(OwnedHandle);

    impl InheritableEvent {
        fn new() -> Self {
            let attributes = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: null_mut(),
                bInheritHandle: 1,
            };
            // SAFETY: 无名事件；成功时交给 OwnedHandle。
            unsafe {
                let event = CreateEventW(&attributes, 1, 0, null());
                assert!(!event.is_null(), "建事件");
                Self(owned(event))
            }
        }

        fn value(&self) -> usize {
            raw(&self.0) as usize
        }
    }

    // REQ: SBX-001
    #[test]
    fn sbx_001_child_inherits_only_the_three_pipes() {
        let runtime = Runtime::new("handles");
        let canary = InheritableEvent::new();
        let (lines, exit) = run_child(&runtime, "handles", Faults::default());
        assert_eq!(exit.code, Some(0), "{lines:?}");
        let inherited = handle_list(field(&lines, "inherited"));
        let standard = handle_list(field(&lines, "standard"));
        assert_eq!(standard.len(), 3, "{lines:?}");
        assert_eq!(inherited, standard, "可继承的只能是三根管道：{lines:?}");
        assert!(!inherited.contains(&canary.value()));
        assert_eq!(field(&lines, "check"), "ok");

        // 对照：不用句柄白名单时，核心里可继承的事件漏进子进程，自检报出来。
        let (lines, _) = run_child(
            &runtime,
            "handles",
            Faults {
                no_handle_list: true,
                ..Faults::default()
            },
        );
        let inherited = handle_list(field(&lines, "inherited"));
        assert!(
            inherited.contains(&canary.value()),
            "对照组应继承到事件：{lines:?}"
        );
        assert!(field(&lines, "check").starts_with("FdLeak"), "{lines:?}");
    }

    // REQ: SBX-001
    #[test]
    fn sbx_001_afd_endpoint_opens_outside_the_sandbox() {
        // 网络自检的方法本身有效：沙箱外直接向 AFD 要端点能成功、能绑定（连接的正对照在集成测试里）。
        let endpoint = AfdEndpoint::open().expect("沙箱外能向 AFD 要到端点");
        assert_eq!(endpoint.bind_any(), 0, "沙箱外绑定成功");
    }

    #[test]
    fn sbx_002_probe_reports_this_machine() {
        let probe = probe();
        assert_eq!(probe.platform, Platform::Windows);
        let windows = probe.windows.expect("Windows 部分");
        assert_eq!(windows.lowbox_api, Observed::Value(true));
        assert_eq!(windows.lpac, Observed::Value(true));
        assert!(matches!(windows.derive_capability_api, Observed::Value(_)));
        assert!(matches!(windows.mitigation_form, Observed::Value(_)));
        assert!(matches!(windows.admin_enabled, Observed::Value(_)));
    }

    #[test]
    fn sbx_001_command_line_quotes_like_the_msvc_runtime() {
        let line = command_line(
            Path::new(r"C:\a b\w.exe"),
            &["plain", "two words", r#"q"x"#, r"tail\", ""],
        );
        let text = String::from_utf16_lossy(until_nul(&line));
        assert_eq!(text, r#""C:\a b\w.exe" plain "two words" "q\"x" tail\ """#);
        let line = command_line(Path::new(r"C:\w.exe"), &[r"a\\b c\"]);
        assert_eq!(
            String::from_utf16_lossy(until_nul(&line)),
            r#""C:\w.exe" "a\\b c\\""#
        );
    }

    #[test]
    fn sbx_001_environment_block_keeps_order_and_double_nul() {
        let block = environment_block(&[("B", OsStr::new("2")), ("A", OsStr::new("1"))]);
        let expected: Vec<u16> = "B=2\0A=1\0\0".encode_utf16().collect();
        assert_eq!(block, expected);
        assert_eq!(environment_block(&[]), vec![0, 0]);
    }

    #[test]
    fn sbx_002_mitigation_bits_are_distinct_and_cet_lives_in_the_second_value() {
        let mut seen = 0u64;
        for item in Mitigation::ALL {
            let bits = mitigation_bits(item);
            if item == Mitigation::Cet {
                assert_eq!(bits[0], 0);
                assert_ne!(bits[1], 0);
                continue;
            }
            assert_eq!(bits[1], 0, "{item:?}");
            assert_ne!(bits[0], 0, "{item:?}");
            assert_eq!(seen & bits[0], 0, "{item:?} 与别的项重叠");
            seen |= bits[0];
        }
        assert_eq!(seen & mit::BLOCK_NON_MICROSOFT_BINARIES, 0);
    }

    #[test]
    fn sbx_002_well_known_sids_format_like_the_system() {
        assert_eq!(sid_everyone().to_sid_string(), "S-1-1-0");
        assert_eq!(sid_users().to_sid_string(), "S-1-5-32-545");
        assert_eq!(sid_administrators().to_sid_string(), "S-1-5-32-544");
        assert_eq!(sid_system().to_sid_string(), "S-1-5-18");
        assert_eq!(
            crate::win::canonical_sid_string("S-1-5-32-545").expect("系统转换"),
            sid_users().to_sid_string()
        );
    }

    #[test]
    fn sbx_001_container_prefix_is_validated_with_a_fixed_message() {
        assert!(matches!(
            container_name(""),
            Err(LaunchError::InvalidSpec(_))
        ));
        assert!(matches!(
            container_name(&"x".repeat(32)),
            Err(LaunchError::InvalidSpec(_))
        ));
        assert!(matches!(
            container_name("a b"),
            Err(LaunchError::InvalidSpec(_))
        ));
        let name = container_name("clairmap").expect("合法前缀");
        assert!(name.starts_with("clairmap-") && name.len() == "clairmap-".len() + 32);
        assert_ne!(name, container_name("clairmap").expect("再来一次"));
    }

    #[test]
    fn sbx_001_strip_verbatim_restores_plain_roots() {
        assert_eq!(
            strip_verbatim(OsString::from(r"\\?\C:\")),
            PathBuf::from(r"C:\")
        );
        assert_eq!(
            strip_verbatim(OsString::from(r"\\?\UNC\srv\share\")),
            PathBuf::from(r"\\srv\share\")
        );
        let guid = r"\\?\Volume{01234567-89ab-cdef-0123-456789abcdef}\";
        assert_eq!(strip_verbatim(OsString::from(guid)), PathBuf::from(guid));
    }

    #[test]
    fn sbx_001_generic_rights_map_to_file_rights() {
        assert!(can_read(map_generic(GENERIC_READ | GENERIC_EXECUTE)));
        assert!(can_read(map_generic(GENERIC_ALL)));
        assert!(!can_read(map_generic(GENERIC_WRITE)));
        assert_ne!(map_generic(GENERIC_WRITE) & FILE_WRITE_BITS, 0);
        assert!(can_read(FILE_GENERIC_READ | FILE_GENERIC_EXECUTE));
    }
}
