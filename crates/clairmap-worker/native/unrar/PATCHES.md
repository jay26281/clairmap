# UnRAR 源码子集与 clairmap 的补丁

本目录是 UnRAR 7.3.2 源码的一个子集（打过补丁），由 `clairmap-worker` 的 `build.rs` 编成静态库，经 `native/shim/`
的薄层给 `kinds/container/rar/ffi.rs` 调用（ADR-0036 D65 第 4 点）。解压算法没有动；补丁只做四件事：
**不碰文件系统**（输入经回调读、解出的数据经回调交出、其他文件操作一律空操作）、**不建线程、不取系统随机数、
不加载系统 DLL**（嵌入沙箱 worker）、**Windows 上只导入 kernel32**（见下面“Windows 上 kernel32 之外的 API”）、
**保留名称与时间的原始记录**（名称按 D64 第 2 点解码，时间原样显示）。

## 来源

- 上游：<https://www.rarlab.com/rar/unrarsrc-7.3.2.tar.gz>（UnRAR 7.3.2，2026-10-27，见 `src/version.hpp`）。
- 压缩包 SHA-256：`f61a1160d6e2ebbda2ad353c8e82f62ab4312f97fde23c6c2c982d25e0014f99`。
- `license.txt`、`readme.txt`、`acknow.txt` 是上游原件，没有改动（本目录的 `.gitattributes` 把它们标成 `-text` 逐字节保存：
  `acknow.txt` 在上游是 CRLF，仓库根的换行符转换会把它改成 LF）。许可是 UnRAR 专有的“禁止用它开发 RAR 压缩器”条款，
  其余接近 BSD；本产品只用它解压（许可第 1 条）。许可的审计与登记（`deny.toml`、第三方声明）不在本目录的范围，
  见 ADR-0036 D65 第 4 点的 2026-12-04 补充。

## 子集

`src/` 是上游 `unrar/` 目录里编译所需的全部文件：`files.txt` 列出的 45 个 `.cpp`（上游 `makefile` 的 `lib` 目标共 48 个
目标文件，去掉 unrar 可执行文件的入口 `main.cpp`、只给命令行用的目录树扫描 `scantree.cpp`（Windows 清单里补回，见下）、
导出 C 接口的 `dll.cpp`——薄层直接用 C++ 类；`smallfn.cpp` 与 `list.cpp` 在上游的 `lib` 目标里，照留），以及它们
`#include` 的其余 `.cpp` 与全部头文件（`dll.hpp` 含 `UCM_*` 回调码），外加只在 Windows 上编的四个文件
（`isnt.cpp`、`motw.cpp`、`rs.cpp`、`scantree.cpp`，`build.rs` 按目标选）。
`src/` 里没有的文件（`makefile`、`rar.1`、`whatsnew.txt`、`techinfo.txt` 等）用不上，没有带进来。

## 编译开关（`build.rs`）

| 宏 | 来源 | 作用 |
|---|---|---|
| `RARDLL` | UnRAR 自己的 | 嵌入模式：不提示、不交互，解出的数据经 `UCM_PROCESSDATA` 回调交出 |
| `SILENT` | UnRAR 自己的 | 不往标准输出打印 |
| `CLAIRMAP_UNRAR_EMBEDDED` | clairmap 补丁（见下） | 单线程、不取系统随机数、不加载 Crypt32、Windows 上只导入 kernel32 |

## 改了哪些文件、为什么

`unrar.patch`（22 个文件）与 `patch_unrar.py` 是同一份补丁的两种形态。

| 文件 | 改动 | 原因 |
|---|---|---|
| `file.hpp`、`file.cpp`、`filefn.cpp`、`find.cpp`、`volume.cpp` | 文件层换成回调驱动：`FileCallback` / `FileCallbackDriver`。压缩包输入只经 `Read(user, offset, data, size)` 回调读；“解出”的文件是空输出，字节经 `UCM_PROCESSDATA` 交给薄层；打开、改名、删除、设属性、设时间、建目录、查找、枚举卷等一律空操作 | 红线 2：worker 在沙箱里不能打开任何文件，不可信字节不落盘（SBX-001、SBX-006） |
| `os.hpp` | `RAR_SMP` 改为在 `CLAIRMAP_UNRAR_EMBEDDED` 下不定义；`#pragma comment(lib, …)` 自动链接 Shlwapi、PowrProf、Psapi、bcrypt、wbemuuid 的五行同样只在非嵌入时保留 | 沙箱里不建线程（UnRAR 只在线程池里建线程，`threadpool.cpp`）；这几个库里的函数回调模式都用不到，不自动链进来，残留一处引用时链接就报错，而不是悄悄多导入一个 DLL |
| `secpassword.cpp` | `Load()`（`LoadLibrary("Crypt32.dll")` + `CryptProtectMemory`）包在 `#ifndef CLAIRMAP_UNRAR_EMBEDDED` 里 | 不加载系统 DLL；退回上游自带的 XOR 混淆，口令照样只在内存里 |
| `crypt.cpp` | `GetRnd()` 在 `CLAIRMAP_UNRAR_EMBEDDED` 下不调 `BCryptGenRandom`，填零后返回成功 | 不取系统随机数，Windows 上 worker 也就不导入 `bcrypt.dll`；它只服务 `TestCRC`，而 `TestCRC` 在上游就是 `#if 0` |
| `headers.hpp`、`headers.cpp`、`arcread.cpp` | `FileHeader` 增加 `FileNameRaw`、`RedirNameRaw` 与 `FileNameDecoded`：读头部时记下名称与链接目标的原始字节（RAR4 的子块也记），以及 RAR4 Unicode 名字段**解码后**的名字（赶在 `ConvertFileHeader` 按所在平台换算之前）；`Reset()` 清掉它们 | D64 第 2 点：名称按原始字节解码，UTF-16 名称带无损字节。成员名必须与平台无关：UnRAR 自己的 `FileName` 随后会被换成本平台的分隔符（Windows 上是反斜杠），在 Windows 上还会把冒号换成下划线、做 Unicode 预组合，Rust 一侧不用它 |
| `extract.cpp` | 两处 `geteuid()` 的判断加上 `FileCallback == NULL &&`（回调模式下不取有效用户号）；`CmdExtract::ConvertDosPassword` 里的 `CharToOemBuffW` 换成 `WideCharToMultiByte(CP_OEMCP, …)` | `geteuid` 不在 worker 的 seccomp 放行清单里，链接进来就是一次违规调用；`CharToOemBuffW` 在 user32.dll 里，`WideCharToMultiByte` 是它在 kernel32 里的本体（DOS 版 RAR 加密的口令要按 OEM 代码页换算，这步不能省） |
| `filefn.cpp`（续）、`pathfn.cpp`、`system.cpp`、`win32acl.cpp` | 回调模式用不到、又引用了 kernel32 之外的 DLL 的函数在 `CLAIRMAP_UNRAR_EMBEDDED` 下直接返回：`RecycleFile`、`GetAppDataPath`、`SHGetPathStrFromIDList`、`SetPrivilege`、`IsUserAdmin` 报失败，`Shutdown`、`ExtractACL20`、`ExtractACL` 什么也不做；`GetRarDataPath` 不读注册表 | Windows 上只导入 kernel32：这些函数引的是 shell32、advapi32、user32、powrprof（见下表） |
| `unicode.cpp`、`unicode.hpp`、`strfn.cpp`、`arccmt.cpp`、`filestr.cpp` | 回调模式用得到的换算改走 kernel32：大小写映射（`wcslower`、`wcsupper`、`toupperw`、`tolowerw`）用 `LCMapStringW`；新增 `OemToAnsiBuff`（OEM → UTF-16 → ANSI）替下 `OemToCharA` / `OemToCharBuffA` 的四处调用 | `CharLowerW`、`CharUpperW`、`OemToChar*` 在 user32.dll 里；这几个换算在名称匹配、RAR 2.x 的注释与文件名里真的会执行，不能关，只能换成等价的 kernel32 调用 |
| `timefn.hpp`、`timefn.cpp` | `RarTime` 增加 `RawValue` / `RawNs` / `RawKind` 与 `GetRawKind()` 等取值函数，`SetDos` / `SetUnixNS` / `SetWin` / `Adjust` 记下原始记录；`GetLocal` / `SetLocal` 改成纯整数算术的 UTC 换算（公历与天数互转出自 Howard Hinnant 的 chrono 文档，公有领域） | D65 第 4 点“时间原样显示”：不经 `localtime` / `mktime` / `TzSpecificLocalTimeToSystemTime`，Linux 上不读 `/etc/localtime` |
| 以上 21 个文件 | 文件头加上“clairmap 补丁”声明 | 一眼看出哪些文件动过 |

`patch_unrar.py` 对每处修改都有断言：锚点在源码里出现的次数必须与期望一致，对不上就失败。

## Windows 上 kernel32 之外的 API

MSVC 没有 `/Gy` 时，静态库是整个目标文件拉进来的：从薄层出发的链接闭包（`files.txt` 的 45 个目标文件、只在 Windows 上
编的四个、薄层自己，共 50 个，其中 45 个在闭包内；闭包外只有 `list.o`、`resource.o`、`rs.o`、`rs16.o`、`threadpool.o`）
里，凡是被编进去的代码引用了 kernel32 / ntdll 之外的 DLL，worker 就会多导入一个 DLL。按“`RARDLL` + `SILENT` + `CLAIRMAP_UNRAR_EMBEDDED`、Windows x64”逐个核对 `_WIN_ALL` 分支
的结果如下（Zig 的 mingw 目标把同一份源码编成 Windows 目标文件后读符号表核对过：补丁前 20 个，补丁后 0 个）。

### 被编进去、会被链接的（已全部处理）

| 文件 | 函数 | API（所属 DLL） | `CLAIRMAP_UNRAR_EMBEDDED` 下的处理 |
|---|---|---|---|
| `pathfn.cpp` | `GetAppDataPath` | `SHGetMalloc`、`SHGetSpecialFolderLocation`（shell32） | 清空 `Path`，返回 `false` |
| `pathfn.cpp` | `SHGetPathStrFromIDList` | `SHGetPathFromIDListEx` / `SHGetPathFromIDList`（shell32） | 返回 `false`（只有 `GetAppDataPath` 调它） |
| `pathfn.cpp` | `GetRarDataPath` | `RegOpenKeyExW`、`RegQueryValueExW`、`RegCloseKey`（advapi32） | 读注册表的那一段不编（沙箱里读注册表也是按路径的调用）；退回“程序所在目录”的分支 |
| `filefn.cpp` | `RecycleFile` | `SHFileOperationW`（shell32） | 返回 `false` |
| `system.cpp` | `SetPrivilege` | `OpenProcessToken`、`LookupPrivilegeValueW`、`AdjustTokenPrivileges`（advapi32） | 返回 `false`（不改自己的令牌）。调用方 `win32acl.cpp` 的 `SetACLPrivileges`、`win32lnk.cpp` 的 `CreateReparsePoint` 随之拿不到特权 |
| `system.cpp` | `IsUserAdmin` | `AllocateAndInitializeSid`、`CheckTokenMembership`、`FreeSid`（advapi32） | 返回 `false`。调用方同上两个文件 |
| `system.cpp` | `Shutdown` | `ExitWindowsEx`（user32）、`SetSuspendState`（powrprof） | 什么也不做（命令行 `-ioff` 用的） |
| `win32acl.cpp` | `ExtractACL20`、`ExtractACL` | `SetFileSecurityW`（advapi32） | 什么也不做（回调模式不往文件系统上写权限） |
| `unicode.cpp` | `wcslower`、`tolowerw` | `CharLowerW`（user32） | `LCMapStringW(LOCALE_USER_DEFAULT, LCMAP_LOWERCASE, …)`（kernel32；`CharLowerW` 自己就是它包出来的） |
| `unicode.cpp` | `wcsupper`、`toupperw` | `CharUpperW`（user32） | 同上，`LCMAP_UPPERCASE` |
| `extract.cpp` | `CmdExtract::ConvertDosPassword` | `CharToOemBuffW`（user32） | `WideCharToMultiByte(CP_OEMCP, …)`（kernel32 里的本体） |
| `strfn.cpp` | `OemToExt` | `OemToCharBuffA`（user32） | 新增的 `OemToAnsiBuff`：`MultiByteToWideChar(CP_OEMCP)` 再 `WideCharToMultiByte(CP_ACP)`（kernel32） |
| `arccmt.cpp` | `Archive::ReadComment`（两处） | `OemToCharBuffA`、`OemToCharA`（user32） | 同上 |
| `filestr.cpp` | `ReadTextFile` | `OemToCharA`（user32） | 同上（命令行的列表文件、口令文件才走这里） |
| `os.hpp` | — | `#pragma comment(lib, …)`：Shlwapi、PowrProf、Psapi、bcrypt、wbemuuid | 五行都只在非嵌入时保留：不自动链进来，残留引用时链接就报错 |

`secpassword.cpp` 的 `Load()`（`LoadLibrary("Crypt32.dll")` 之后 `GetProcAddress` 取 `CryptProtectMemory` /
`CryptUnprotectMemory`）与 `crypt.cpp` 的 `GetRnd()`（`BCryptGenRandom`，bcrypt.dll）在第一版补丁里已经关掉；
析构里的 `FreeLibrary`（kernel32）还编着，句柄永远是空、不执行。

### 在这个构建里根本不编的（不用处理）

| 文件 | 代码 | API | 为什么不编 |
|---|---|---|---|
| `isnt.cpp` | `WMI_IsWindows10` | `CoCreateInstance`、`CoSetProxyBlanket`（ole32）、`_bstr_t`（comsuppw） | 整个函数在上游的 `#if 0` 里；编着的只有 `WinNT`、`IsWindows11OrGreater`（`GetVersionEx`，kernel32） |
| `largepage.cpp` | 大页内存的特权授予 | `ShellExecuteEx`（shell32）、`LsaOpenPolicy` / `LsaAddAccountRights` / `LsaClose`、`OpenProcessToken`、`GetTokenInformation`（advapi32） | 整个文件在 `ALLOW_LARGE_PAGES` 下，它要求 `!RARDLL` |
| `consio.cpp` | 重定向输出的编码转换 | `CharToOemA`（user32） | 在 `#ifndef SILENT` 里 |
| `threadpool.cpp` | 线程池 | `CreateSemaphore`、`SetEvent` 等（都是 kernel32） | 在 `RAR_SMP` 下，补丁已关 |

核对办法（在没有 MSVC 的机器上）：用 Zig 的 mingw 目标把 `files.txt` 加四个 Windows 文件逐个编成 Windows 目标文件
（`zig c++ -target x86_64-windows-gnu -c -DRARDLL -DSILENT -DCLAIRMAP_UNRAR_EMBEDDED …`，`PowrProf.h`、`Psapi.h`、
`Sddl.h`、`Shlwapi.h`、`Wbemidl.h` 用只含一行 `#include` 的替身头文件），`nm` 读每个目标文件的定义与未定义符号，
从薄层的目标文件出发算闭包，闭包内的 `__imp_*` 就是导入；逐个对 mingw 的 `kernel32.def`。2026-12-04 的结果：
补丁前 `AdjustTokenPrivileges`、`AllocateAndInitializeSid`、`CharLowerW`、`CharToOemBuffW`、`CharUpperW`、
`CheckTokenMembership`、`ExitWindowsEx`、`FreeSid`、`LookupPrivilegeValueW`、`OemToCharA`、`OemToCharBuffA`、
`OpenProcessToken`、`RegCloseKey`、`RegOpenKeyExW`、`RegQueryValueExW`、`SHGetMalloc`、`SHGetPathFromIDListEx`、
`SHGetSpecialFolderLocation`、`SetFileSecurityW`、`SetSuspendState` 共 20 个不在 kernel32 里；补丁后只剩 kernel32 的导出
（外加 C 运行库的 `__acrt_iob_func`，静态链接时不是导入）。

## 升级时怎样重放

1. 下载新版 `unrarsrc-<版本>.tar.gz`，核对 SHA-256，解到一个**新的空目录**（源码是不可信的第三方文件，脚本不要放在那个目录里）。
2. 先试直接打补丁：`patch -p1 -d <新源码目录> < unrar.patch`。没有 reject 就编一遍（`cargo build -p clairmap-worker`），
   再用脚本对一份**未打补丁**的副本核对一遍结果是否相同：`python3 -I patch_unrar.py <另一份干净副本>`，`diff -r` 两份。
3. 有 reject 时改 `patch_unrar.py` 的锚点（它逐处断言，能直接指出上游改了哪里），用它打补丁，再重新生成 `unrar.patch`
   （`diff -u` 原始文件与打完补丁的文件，路径前缀 `a/`、`b/`），两份保持一致。
4. 按 `files.txt` 重新拷出子集到 `src/`，更新上面的版本号与 SHA-256，以及 `native/shim/rar.cpp` 里
   `clairmap_rar_backend_name()` 报的版本。
5. 跑 `cargo test -p clairmap-worker kinds::container::rar::`（入库的样本见 `tests/data/rar/`）与
   `cargo xtask arch`；Windows 上另跑 `cargo build -p clairmap-worker`、`cargo test -p clairmap-worker`、
   `cargo xtask crt-static`，并按上面“核对办法”重做一遍 Windows 导入的核对（上游新增的 `_WIN_ALL` 代码可能引入新的 DLL）。

## 许可提醒

UnRAR 许可第 2 条：不得用这份源码（或它的部分）开发 RAR（WinRAR）兼容的压缩器。本产品只解压。
