#!/usr/bin/env python3
"""对 UnRAR 7.3.2 的原始源码就地打 clairmap 的补丁。

用法：python3 -I patch_unrar.py <解开的 unrar 源码目录>（例如 unrarsrc-7.3.2/unrar 的一份副本）

每处修改都有断言：锚点在源码里出现的次数必须与期望一致，对不上就失败（上游改了代码，补丁要人工重新对位）。
同一版本的补丁也可以直接用 unrar.patch：patch -p1 -d <源码目录> < unrar.patch。
改了什么、为什么，见同目录的 PATCHES.md。

UnRAR 源码不得用来开发 RAR（WinRAR）兼容的压缩器（unRAR 许可第 2 条）。"""
import sys, re

root = sys.argv[1].rstrip("/")


def read(path):
    with open(f"{root}/{path}", encoding="utf-8", newline="") as f:
        return f.read()


def write(path, s):
    with open(f"{root}/{path}", "w", encoding="utf-8", newline="") as f:
        f.write(s)
    print("patched", path)


def edit(path, pairs):
    """pairs: [(old, new, count)]"""
    s = read(path)
    for old, new, count in pairs:
        n = s.count(old)
        assert n == count, f"{path}: 锚点出现 {n} 次（期望 {count}）：{old[:60]!r}"
        s = s.replace(old, new)
    write(path, s)


def insert_after(path, pattern, text):
    """在正则 pattern（必须恰好匹配一次）之后插入 text。"""
    s = read(path)
    ms = list(re.finditer(pattern, s))
    assert len(ms) == 1, f"{path}: 正则 {pattern!r} 匹配 {len(ms)} 次（期望 1）"
    m = ms[0]
    write(path, s[: m.end()] + text + s[m.end():])


def replace_function(path, start, end, new_body):
    """把从 start（含）到 end（不含）之间的文本换成 new_body；start、end 都必须恰好出现一次且 start 在 end 之前。"""
    s = read(path)
    assert s.count(start) == 1, f"{path}: {start[:50]!r} 出现 {s.count(start)} 次"
    i = s.index(start)
    j = s.find(end, i + len(start))
    assert j >= 0 and s.count(end) == 1, f"{path}: {end[:50]!r} 出现 {s.count(end)} 次"
    write(path, s[:i] + new_body + s[j:])


# ---------------------------------------------------------------- file.hpp
edit("file.hpp", [
("""enum FILE_READ_ERROR_MODE {""",
"""// ---- clairmap 补丁（ADR-0036 D65 第 4 点）----
// 回调文件驱动。嵌入方在打开压缩包前设置 FileCallback：此后 UnRAR 的文件读取只经 Read 回调按
// （偏移，长度）取字节，解出的目标文件变成空输出（数据经 RARDLL 的 UCM_PROCESSDATA 回调交出），
// 其余文件系统操作（建目录、删、改名、设属性与时间）一律假装成功、不发系统调用。
// FileCallback 为空时行为与原版完全相同。UnRAR 源码不得用来开发 RAR（WinRAR）兼容的压缩器。
struct FileCallbackDriver
{
  void *User;
  int (*Read)(void *User, uint64 Offset, byte *Data, size_t Size, size_t *Done); // 返回 0 成功
  uint64 Size;     // 输入总长度
  bool ReadFailed;   // 读回调失败过
  bool Bound;        // 输入已被压缩包本体绑定；之后的 Open（下一卷、文件副本的源）一律失败
};
extern FileCallbackDriver *FileCallback;
// ---- 补丁结束 ----

enum FILE_READ_ERROR_MODE {""", 1),
("""    int64 CurFilePos; // Used for forward seeks in stdin files.
  protected:""",
"""    int64 CurFilePos; // Used for forward seeks in stdin files.

    // clairmap 补丁：CbCtx 非空时这个 File 不碰系统调用。CbPos 是回调输入的当前位置（绝对偏移），
    // CbOutput 为 true 表示它是解出用的空输出。
    void *CbCtx;
    int64 CbPos;
    bool CbOutput;
  protected:""", 1),
("""    virtual bool IsOpened() {return hFile!=FILE_BAD_HANDLE;} // 'virtual' for MultiFile class.""",
"""    virtual bool IsOpened() {return hFile!=FILE_BAD_HANDLE || CbCtx!=NULL;} // 'virtual' for MultiFile class.
    bool IsCbOutput() const {return CbOutput;} // clairmap 补丁：解出用的空输出""", 1),
])

# ---------------------------------------------------------------- file.cpp
edit("file.cpp", [
("""    if (HandleType==FILE_HANDLESTD && !LineInput && ReadSize>0 && (uint)ReadSize<Size)
    {
      // Unlike regular files, for pipe we can read only as much as was""",
"""    // clairmap 补丁：回调输入（CbCtx 非空）与管道一样，一次可能给不满，要补齐到要的长度再返回。
    // 上游对普通文件假定“要么读满，要么到末尾”；嵌入方的读回调按帧给字节，不能这样假定。
    if ((HandleType==FILE_HANDLESTD || CbCtx!=NULL) && !LineInput && ReadSize>0 && (uint)ReadSize<Size)
    {
      // Unlike regular files, for pipe we can read only as much as was""", 1),
("""#include "rar.hpp"

File::File()
{
  hFile=FILE_BAD_HANDLE;""",
"""#include "rar.hpp"

FileCallbackDriver *FileCallback=NULL; // clairmap 补丁

File::File()
{
  hFile=FILE_BAD_HANDLE;
  CbCtx=NULL; // clairmap 补丁
  CbPos=0;
  CbOutput=false;""", 1),
("""  TruncatedAfterReadError=SrcFile.TruncatedAfterReadError;
  FileName=SrcFile.FileName;
  SrcFile.SkipClose=true;""",
"""  TruncatedAfterReadError=SrcFile.TruncatedAfterReadError;
  FileName=SrcFile.FileName;
  CbCtx=SrcFile.CbCtx; // clairmap 补丁
  CbPos=SrcFile.CbPos;
  CbOutput=SrcFile.CbOutput;
  SrcFile.SkipClose=true;""", 1),
("""bool File::Open(const std::wstring &Name,uint Mode)
{
  ErrorType=FILE_SUCCESS;""",
"""bool File::Open(const std::wstring &Name,uint Mode)
{
  ErrorType=FILE_SUCCESS;
  if (FileCallback!=NULL) // clairmap 补丁：压缩包本体绑到回调输入
  {
    if (FileCallback->Bound)
    {
      ErrorType=FILE_NOTFOUND; // 下一卷、文件副本的源：没有这些东西
      return false;
    }
    NewFile=false;
    HandleType=FILE_HANDLENORMAL;
    SkipClose=false;
    hFile=FILE_BAD_HANDLE;
    CbCtx=FileCallback;
    CbOutput=false;
    CbPos=0;
    FileName=Name;
    TruncatedAfterReadError=false;
    FileCallback->Bound=true;
    return true;
  }""", 1),
("""bool File::Create(const std::wstring &Name,uint Mode)
{
""",
"""bool File::Create(const std::wstring &Name,uint Mode)
{
  if (FileCallback!=NULL) // clairmap 补丁：解出的目标文件是空输出，不建文件
  {
    NewFile=true;
    HandleType=FILE_HANDLENORMAL;
    SkipClose=false;
    hFile=FILE_BAD_HANDLE;
    CbCtx=FileCallback;
    CbOutput=true;
    CbPos=0;
    FileName=Name;
    return true;
  }
""", 1),
("""bool File::Close()
{
  bool Success=true;
""",
"""bool File::Close()
{
  bool Success=true;
  if (CbCtx!=NULL) // clairmap 补丁：回调文件没有系统句柄；压缩包本体关掉后允许重新绑定
  {
    if (!CbOutput && FileCallback!=NULL)
      FileCallback->Bound=false;
    CbCtx=NULL;
    CbOutput=false;
    return true;
  }
""", 1),
("""bool File::Delete()
{
""",
"""bool File::Delete()
{
  if (CbCtx!=NULL) // clairmap 补丁：不删文件
  {
    Close();
    return true;
  }
""", 1),
("""bool File::Rename(const std::wstring &NewName)
{
""",
"""bool File::Rename(const std::wstring &NewName)
{
  if (CbCtx!=NULL) // clairmap 补丁：不改名
    return false;
""", 1),
("""bool File::Write(const void *Data,size_t Size)
{
  if (Size==0)
    return true;""",
"""bool File::Write(const void *Data,size_t Size)
{
  if (CbCtx!=NULL) // clairmap 补丁：空输出丢弃数据（数据已由 UCM_PROCESSDATA 交给嵌入方）
  {
    LastWrite=true;
    return true;
  }
  if (Size==0)
    return true;""", 1),
("""int File::DirectRead(void *Data,size_t Size)
{
""",
"""int File::DirectRead(void *Data,size_t Size)
{
  if (CbCtx!=NULL) // clairmap 补丁：按当前位置向嵌入方要字节
  {
    FileCallbackDriver *D=(FileCallbackDriver *)CbCtx;
    if (CbOutput || D->ReadFailed || Size==0)
      return 0;
    size_t Done=0;
    if (D->Read(D->User,(uint64_t)CbPos,(byte *)Data,Size,&Done)!=0)
    {
      D->ReadFailed=true;
      return -1;
    }
    CbPos+=Done;
    return (int)Done;
  }
""", 1),
("""bool File::RawSeek(int64 Offset,int Method)
{
  if (hFile==FILE_BAD_HANDLE)
    return true;""",
"""bool File::RawSeek(int64 Offset,int Method)
{
  if (CbCtx!=NULL) // clairmap 补丁：回调输入上定位只改记录的位置
  {
    FileCallbackDriver *D=(FileCallbackDriver *)CbCtx;
    int64 NewPos=Offset;
    if (Method==SEEK_CUR)
      NewPos=CbPos+Offset;
    if (Method==SEEK_END)
      NewPos=(int64)D->Size+Offset;
    if (NewPos<0)
      return false;
    CbPos=NewPos;
    return true;
  }
  if (hFile==FILE_BAD_HANDLE)
    return true;""", 1),
("""int64 File::Tell()
{
""",
"""int64 File::Tell()
{
  if (CbCtx!=NULL) // clairmap 补丁
    return CbPos;
""", 1),
("""void File::Prealloc(int64 Size)
{
""",
"""void File::Prealloc(int64 Size)
{
  if (CbCtx!=NULL) // clairmap 补丁
    return;
""", 1),
("""bool File::Truncate()
{
""",
"""bool File::Truncate()
{
  if (CbCtx!=NULL) // clairmap 补丁
    return true;
""", 1),
("""void File::Flush()
{
""",
"""void File::Flush()
{
  if (CbCtx!=NULL) // clairmap 补丁
    return;
""", 1),
("""void File::SetOpenFileTime(RarTime *ftm,RarTime *ftc,RarTime *fta)
{
""",
"""void File::SetOpenFileTime(RarTime *ftm,RarTime *ftc,RarTime *fta)
{
  if (FileCallback!=NULL) // clairmap 补丁：回调模式下不设时间（Close 之后 CbCtx 已清，按全局判断）
    return;
""", 1),
("""void File::SetCloseFileTime(RarTime *ftm,RarTime *fta)
{
""",
"""void File::SetCloseFileTime(RarTime *ftm,RarTime *fta)
{
  if (FileCallback!=NULL) // clairmap 补丁：同上（解出流程在 Close 之后才设关闭时间）
    return;
""", 1),
("""void File::SetCloseFileTimeByName(const std::wstring &Name,RarTime *ftm,RarTime *fta)
{
""",
"""void File::SetCloseFileTimeByName(const std::wstring &Name,RarTime *ftm,RarTime *fta)
{
  if (FileCallback!=NULL) // clairmap 补丁：static，SetDirTime 以外的调用点也挡住
    return;
""", 1),
("""void File::GetOpenFileTime(RarTime *ftm,RarTime *ftc,RarTime *fta)
{
""",
"""void File::GetOpenFileTime(RarTime *ftm,RarTime *ftc,RarTime *fta)
{
  if (CbCtx!=NULL) // clairmap 补丁
    return;
""", 1),
])
insert_after("file.cpp", r"int64 File::FileLength\(\)\n\{\n",
             """  if (CbCtx!=NULL) // clairmap 补丁
    return (int64_t)((FileCallbackDriver *)CbCtx)->Size;
""")
insert_after("file.cpp", r"bool File::IsDevice\(\)\n\{\n",
             """  if (CbCtx!=NULL) // clairmap 补丁
    return false;
""")

# ---------------------------------------------------------------- filefn.cpp
edit("filefn.cpp", [
("""MKDIR_CODE MakeDir(const std::wstring &Name,bool SetAttr,uint Attr)
{
""",
"""MKDIR_CODE MakeDir(const std::wstring &Name,bool SetAttr,uint Attr)
{
  if (FileCallback!=NULL) // clairmap 补丁：不建目录，假装成功
    return MKDIR_SUCCESS;
""", 1),
("""void SetDirTime(const std::wstring &Name,RarTime *ftm,RarTime *ftc,RarTime *fta)
{
""",
"""void SetDirTime(const std::wstring &Name,RarTime *ftm,RarTime *ftc,RarTime *fta)
{
  if (FileCallback!=NULL) // clairmap 补丁
    return;
""", 1),
("""bool FileExist(const std::wstring &Name)
{
""",
"""bool FileExist(const std::wstring &Name)
{
  if (FileCallback!=NULL) // clairmap 补丁：沙箱里没有别的文件
    return false;
""", 1),
("""uint GetFileAttr(const std::wstring &Name)
{
""",
"""uint GetFileAttr(const std::wstring &Name)
{
  if (FileCallback!=NULL) // clairmap 补丁
    return 0;
""", 1),
("""bool SetFileAttr(const std::wstring &Name,uint Attr)
{
""",
"""bool SetFileAttr(const std::wstring &Name,uint Attr)
{
  if (FileCallback!=NULL) // clairmap 补丁：不设属性
    return true;
""", 1),
("""bool MkTemp(std::wstring &Name,const wchar *Ext)
{
""",
"""bool MkTemp(std::wstring &Name,const wchar *Ext)
{
  if (FileCallback!=NULL) // clairmap 补丁：不建临时文件（也不取进程号）
    return false;
""", 1),
("""bool RenameFile(const std::wstring &SrcName,const std::wstring &DestName)
{
""",
"""bool RenameFile(const std::wstring &SrcName,const std::wstring &DestName)
{
  if (FileCallback!=NULL) // clairmap 补丁
    return true;
""", 1),
("""bool DelFile(const std::wstring &Name)
{
""",
"""bool DelFile(const std::wstring &Name)
{
  if (FileCallback!=NULL) // clairmap 补丁：不删文件
    return true;
""", 1),
("""bool DelDir(const std::wstring &Name)
{
""",
"""bool DelDir(const std::wstring &Name)
{
  if (FileCallback!=NULL) // clairmap 补丁
    return true;
""", 1),
])

# ---------------------------------------------------------------- find.cpp
insert_after("find.cpp", r"bool FindFile::FastFind\([^\n]*\)\n\{\n",
             """  if (FileCallback!=NULL) // clairmap 补丁：不查文件系统
    return false;
""")

# ---------------------------------------------------------------- volume.cpp
insert_after("volume.cpp", r"bool MergeArchive\(Archive &Arc,ComprDataIO \*DataIO,bool ShowFileName,wchar Command\)\n\{\n",
             """  if (FileCallback!=NULL) // clairmap 补丁：worker 一次只拿到一卷，分卷压缩包不解（D65 第 5 点）
    return false;
""")

# ---------------------------------------------------------------- secpassword.cpp
# getpid 不在 worker 的 seccomp 放行清单里；Windows 上不去 LoadLibrary(Crypt32.dll)：
# CryptProtectMemory 只是进程内的口令内存混淆，没有它时上游自己退回同样的异或混淆（UWP 下就是这样），
# 沙箱里少一次动态库加载，也免得它在受限环境里失败时 UnRAR 直接以致命错误退出。
edit("secpassword.cpp", [
("""      if (!LoadCalled)
      {
        hCrypt = LoadSysLibrary(L"Crypt32.dll");
        if (hCrypt != NULL)
        {
          // Available since Vista.
          pCryptProtectMemory = (CRYPTPROTECTMEMORY)GetProcAddress(hCrypt, "CryptProtectMemory");
          pCryptUnprotectMemory = (CRYPTUNPROTECTMEMORY)GetProcAddress(hCrypt, "CryptUnprotectMemory");
        }
        LoadCalled=true;
      }""",
"""      if (!LoadCalled)
      {
#ifndef CLAIRMAP_UNRAR_EMBEDDED
        // clairmap 补丁：嵌入 worker 时不加载 Crypt32.dll，直接走下面的异或混淆
        hCrypt = LoadSysLibrary(L"Crypt32.dll");
        if (hCrypt != NULL)
        {
          // Available since Vista.
          pCryptProtectMemory = (CRYPTPROTECTMEMORY)GetProcAddress(hCrypt, "CryptProtectMemory");
          pCryptUnprotectMemory = (CRYPTUNPROTECTMEMORY)GetProcAddress(hCrypt, "CryptUnprotectMemory");
        }
#endif
        LoadCalled=true;
      }""", 1),
("""  uint Key;
#ifdef _WIN_ALL
  Key=GetCurrentProcessId();
#elif defined(_UNIX)
  Key=getpid();
#else
  Key=0; // Just an arbitrary value.
#endif""",
"""  uint Key;
#ifdef _WIN_ALL
  Key=GetCurrentProcessId();
#elif defined(_UNIX)
  // clairmap 补丁：worker 的 seccomp 不放行 getpid（只放行 gettid）。这一层只是把口令在内存里
  // 稍微打散，键取常数与取进程号没有安全上的差别；回调模式下用 0。
  Key=FileCallback!=NULL ? 0 : getpid();
#else
  Key=0; // Just an arbitrary value.
#endif""", 1),
])

# ---------------------------------------------------------------- os.hpp：单线程
# 上游在 Windows 上无条件定义 RAR_SMP（线程池、多线程解压与哈希）；Unix 上由 makefile 的 -DRAR_SMP 给。
# worker 是单线程进程（沙箱规范第 4.6 节），嵌入时用宏关掉。
edit("os.hpp", [
("""#if !defined(ZIPSFX)
#define RAR_SMP
#endif""",
"""// clairmap 补丁：嵌入 worker 时单线程（build.rs 定义 CLAIRMAP_UNRAR_EMBEDDED）：沙箱里不建线程。
#if !defined(ZIPSFX) && !defined(CLAIRMAP_UNRAR_EMBEDDED)
#define RAR_SMP
#endif""", 1),
# MSVC 的 #pragma comment(lib) 会把这些库自动加进链接。它们的函数回调模式下都用不到，嵌入时不加：
# 哪里残留一处引用，链接就报错，而不是悄悄让 worker 多导入一个 DLL（shell32、user32、advapi32 没有这样的
# pragma，所以主会话看到的是 LNK2019；powrprof、bcrypt 原本会悄悄链进来）。
("""#include <shlwapi.h>
#pragma comment(lib, "Shlwapi.lib")
#include <PowrProf.h>
#pragma comment(lib, "PowrProf.lib")
#include <psapi.h>
#pragma comment(lib, "Psapi.lib") // For GetProcessMemoryInfo().
#include <shellapi.h>
#include <shlobj.h>
#include <winioctl.h>
#pragma comment(lib, "bcrypt.lib") // For BCryptGenRandom().
#include <bcrypt.h>
""",
"""#include <shlwapi.h>
// clairmap 补丁：这几个库（Shlwapi、PowrProf、Psapi、bcrypt、wbemuuid）里的函数回调模式下都用不到，嵌入时不让 MSVC
// 自动把它们链进来——残留一处引用时链接就报错，而不是悄悄让 worker 多导入一个 DLL。
#ifndef CLAIRMAP_UNRAR_EMBEDDED
#pragma comment(lib, "Shlwapi.lib")
#endif
#include <PowrProf.h>
#ifndef CLAIRMAP_UNRAR_EMBEDDED
#pragma comment(lib, "PowrProf.lib")
#endif
#include <psapi.h>
#ifndef CLAIRMAP_UNRAR_EMBEDDED
#pragma comment(lib, "Psapi.lib") // For GetProcessMemoryInfo().
#endif
#include <shellapi.h>
#include <shlobj.h>
#include <winioctl.h>
#ifndef CLAIRMAP_UNRAR_EMBEDDED
#pragma comment(lib, "bcrypt.lib") // For BCryptGenRandom().
#endif
#include <bcrypt.h>
""", 1),
("""#include <Wbemidl.h>
#pragma comment(lib, "wbemuuid.lib")
""",
"""#include <Wbemidl.h>
#ifndef CLAIRMAP_UNRAR_EMBEDDED // clairmap 补丁：同上
#pragma comment(lib, "wbemuuid.lib")
#endif
""", 1),
])

# ---------------------------------------------------------------- crypt.cpp：不引用 BCryptGenRandom
# GetRnd 只被 crc.cpp 里 #if 0 掉的 TestCRC 调用；但 MSVC 把整个目标文件链进来，引用了就会让
# worker 导入 bcrypt.dll（Server 2016 的 LPAC 里它初始化失败）。嵌入时填零。
edit("crypt.cpp", [
("""  bool Success=false;
#if defined(_WIN_ALL)
  Success = BCryptGenRandom(NULL, RndBuf, (ULONG)BufSize, BCRYPT_USE_SYSTEM_PREFERRED_RNG) == 0;""",
"""  bool Success=false;
#ifdef CLAIRMAP_UNRAR_EMBEDDED
  // clairmap 补丁：嵌入 worker 时不用系统的随机数接口（唯一的调用点在上游的 #if 0 里）。填零即可。
  memset(RndBuf,0,BufSize);
  Success=true;
#elif defined(_WIN_ALL)
  Success = BCryptGenRandom(NULL, RndBuf, (ULONG)BufSize, BCRYPT_USE_SYSTEM_PREFERRED_RNG) == 0;""", 1),
])

# ---------------------------------------------------------------- headers.hpp / headers.cpp：名称与链接目标的原始字节
# 另记下 RAR4 Unicode 名字段解码后的名字：UnRAR 随后的 ConvertFileHeader 按所在平台把分隔符换成本平台的、在 Windows 上
# 把冒号与反斜杠换成下划线并做 Unicode 预组合——成员名不能随平台变，Rust 一侧只用这里记下的字节与解码结果。
edit("headers.hpp", [
("""  std::wstring FileName;

  std::vector<byte> SubData;""",
"""  std::wstring FileName;
  std::string FileNameRaw; // clairmap 补丁：头部里名称的原始字节（RAR5 为 UTF-8，RAR4 为本地代码页）
  std::wstring FileNameDecoded; // clairmap 补丁：RAR4 的 Unicode 名字段解码后的名字，赶在 UnRAR 按所在平台换算分隔符与冒号之前
  bool HasUnicodeName;     // clairmap 补丁：RAR4 头部带 Unicode 名字段且解出了名字

  std::vector<byte> SubData;""", 1),
("""  std::wstring RedirName;
""", """  std::wstring RedirName;
  std::string RedirNameRaw; // clairmap 补丁：RAR5 头部里链接目标的原始字节（UTF-8）
""", 1),
])
edit("headers.cpp", [
("""  FileHash.Init(HASH_NONE);
  mtime.Reset();""",
"""  FileHash.Init(HASH_NONE);
  FileNameRaw.clear(); // clairmap 补丁
  FileNameDecoded.clear();
  HasUnicodeName=false;
  RedirNameRaw.clear();
  mtime.Reset();""", 1),
("""  RedirType=FSREDIR_NONE;
""", """  RedirType=FSREDIR_NONE;
  RedirNameRaw.clear(); // clairmap 补丁
""", 1),
])

# ---------------------------------------------------------------- arcread.cpp：填原始字节
edit("arcread.cpp", [
("""        else
        {
          CharToWide(FileName.data(),hd->FileName);

          // Calculate the size of optional data.""",
"""        else
        {
          hd->FileNameRaw.assign(FileName.data(),strnlen(FileName.data(),ReadNameSize)); // clairmap 补丁：子块的类型名（CMT、STM 等）也要给
          CharToWide(FileName.data(),hd->FileName);

          // Calculate the size of optional data.""", 1),
("""        if (FileBlock)
        {
          hd->FileName.clear();
          if ((hd->Flags & LHD_UNICODE)!=0)
          {
            EncodeFileName NameCoder;
            size_t Length=strlen(FileName.data());
            Length++;
            if (ReadNameSize>Length)
              NameCoder.Decode(FileName.data(),ReadNameSize,
                               (byte *)&FileName[Length],
                               ReadNameSize-Length,hd->FileName);
          }

          if (hd->FileName.empty())
            ArcCharToWide(FileName.data(),hd->FileName,ACTW_OEM);
""",
"""        if (FileBlock)
        {
          hd->FileNameRaw.assign(FileName.data(),strnlen(FileName.data(),ReadNameSize)); // clairmap 补丁：原始名称字节
          hd->FileName.clear();
          if ((hd->Flags & LHD_UNICODE)!=0)
          {
            EncodeFileName NameCoder;
            size_t Length=strlen(FileName.data());
            Length++;
            if (ReadNameSize>Length)
              NameCoder.Decode(FileName.data(),ReadNameSize,
                               (byte *)&FileName[Length],
                               ReadNameSize-Length,hd->FileName);
          }

          hd->FileNameDecoded=hd->FileName; // clairmap 补丁：Unicode 名字段解码后的名字，赶在 ConvertFileHeader 按所在平台换算分隔符与冒号之前
          hd->HasUnicodeName=(hd->Flags & LHD_UNICODE)!=0 && !hd->FileName.empty(); // clairmap 补丁

          if (hd->FileName.empty())
            ArcCharToWide(FileName.data(),hd->FileName,ACTW_OEM);
""", 1),
("""        if (ReadNameSize>0) // Can't refer to str[0] below if str.size()==0.
          Raw.GetB((byte *)&FileName[0],ReadNameSize);

        UtfToWide(FileName.data(),hd->FileName);
""",
"""        if (ReadNameSize>0) // Can't refer to str[0] below if str.size()==0.
          Raw.GetB((byte *)&FileName[0],ReadNameSize);

        hd->FileNameRaw.assign(FileName.data(),strnlen(FileName.data(),ReadNameSize)); // clairmap 补丁：原始名称字节（UTF-8）

        UtfToWide(FileName.data(),hd->FileName);
""", 1),
("""        hd->RedirType=FSREDIR_NONE;

        // RAR 4.x Unix symlink.""", """        hd->RedirType=FSREDIR_NONE;
        hd->RedirNameRaw.clear(); // clairmap 补丁

        // RAR 4.x Unix symlink.""", 1),
("""        hd->RedirType=FSREDIR_NONE;

        uint CompInfo=(uint)Raw.GetV();""", """        hd->RedirType=FSREDIR_NONE;
        hd->RedirNameRaw.clear(); // clairmap 补丁

        uint CompInfo=(uint)Raw.GetV();""", 1),
("""              Raw->GetB(&UtfName[0],NameSize);
              UtfToWide(&UtfName[0],hd->RedirName);""", """              Raw->GetB(&UtfName[0],NameSize);
              hd->RedirNameRaw.assign(UtfName.data(),NameSize); // clairmap 补丁：原始字节，不经平台相关的斜杠与冒号替换
              UtfToWide(&UtfName[0],hd->RedirName);""", 1),
])

# ---------------------------------------------------------------- extract.cpp：geteuid 不在 worker 的 seccomp 放行清单里
edit("extract.cpp", [
("""#ifdef _UNIX
          if (geteuid()!=0) // Unless root.
            FileAttr &= ~(S_ISUID|S_ISGID); // Strip SUID and SGID for standard users.
#endif
          if (!SetFileAttr(DestFileName,FileAttr))""",
"""#ifdef _UNIX
          if (FileCallback==NULL && geteuid()!=0) // Unless root. clairmap 补丁：回调模式下不取有效用户号（沙箱里是违规调用）
            FileAttr &= ~(S_ISUID|S_ISGID); // Strip SUID and SGID for standard users.
#endif
          if (!SetFileAttr(DestFileName,FileAttr))""", 1),
("""  auto FileAttr=Arc.FileHead.FileAttr;
#ifdef _UNIX
  if (geteuid()!=0) // Unless root.
    FileAttr &= ~S_ISUID; // Strip SUID and keep SGID for standard users.
#endif""",
"""  auto FileAttr=Arc.FileHead.FileAttr;
#ifdef _UNIX
  if (FileCallback==NULL && geteuid()!=0) // Unless root. clairmap 补丁：回调模式下不取有效用户号
    FileAttr &= ~S_ISUID; // Strip SUID and keep SGID for standard users.
#endif""", 1),
])

# ---------------------------------------------------------------- Windows：只导入 kernel32
# MSVC 没有 /Gy 时静态库是整块目标文件拉进来的：链接进来的 UnRAR 代码里凡是引用了 kernel32 / ntdll 之外的 DLL 的调用，
# 都会让 worker 多导入一个 DLL（shell32、user32、advapi32、powrprof）。回调模式下用不到的直接关掉；用得到的换成
# kernel32 里的等价调用。清单见 PATCHES.md“Windows 上 kernel32 之外的 API”。
edit("filefn.cpp", [
(r"""bool RecycleFile(std::wstring &Name)
{
  Name.push_back(L'\0'); // SHFileOperation expects the name to end with \0\0.
""",
r"""bool RecycleFile(std::wstring &Name)
{
#ifdef CLAIRMAP_UNRAR_EMBEDDED
  // clairmap 补丁：SHFileOperation 在 shell32.dll 里，沙箱里的 worker 不导入它；回调模式下也从不删文件。
  return false;
#else
  Name.push_back(L'\0'); // SHFileOperation expects the name to end with \0\0.
""", 1),
(r"""  fop.pFrom=Name.c_str();
  return SHFileOperation(&fop)==0;
}
""",
r"""  fop.pFrom=Name.c_str();
  return SHFileOperation(&fop)==0;
#endif
}
""", 1),
])

edit("pathfn.cpp", [
(r"""bool GetAppDataPath(std::wstring &Path,bool Create)
{
  LPMALLOC g_pMalloc;
""",
r"""bool GetAppDataPath(std::wstring &Path,bool Create)
{
#ifdef CLAIRMAP_UNRAR_EMBEDDED
  // clairmap 补丁：SHGetMalloc、SHGetSpecialFolderLocation 在 shell32.dll 里，沙箱里的 worker 不导入它；
  // 回调模式不读别的文件，这里只报“没有这个目录”。
  Path.clear();
  return false;
#else
  LPMALLOC g_pMalloc;
""", 1),
(r"""  g_pMalloc->Free(ppidl);
  return Success;
}
""",
r"""  g_pMalloc->Free(ppidl);
  return Success;
#endif
}
""", 1),
(r"""bool SHGetPathStrFromIDList(PCIDLIST_ABSOLUTE pidl,std::wstring &Path)
{
""",
r"""bool SHGetPathStrFromIDList(PCIDLIST_ABSOLUTE pidl,std::wstring &Path)
{
#ifdef CLAIRMAP_UNRAR_EMBEDDED
  return false; // clairmap 补丁：SHGetPathFromIDList 在 shell32.dll 里（只有 GetAppDataPath 调它）
#else
""", 1),
(r"""  if (Success)
    Path=Buf.data();
  return Success;
}
#endif
""",
r"""  if (Success)
    Path=Buf.data();
  return Success;
#endif
}
#endif
""", 1),
(r"""  // This option to change %AppData% location is documented in wunrar.chm.
  HKEY hKey;
""",
r"""  // This option to change %AppData% location is documented in wunrar.chm.
#ifndef CLAIRMAP_UNRAR_EMBEDDED // clairmap 补丁：不读注册表（Reg* 在 advapi32.dll 里，沙箱里读注册表也是按路径的调用）
  HKEY hKey;
""", 1),
(r"""    RegCloseKey(hKey);
  }

  if (Path.empty() || !FileExist(Path))
""",
r"""    RegCloseKey(hKey);
  }
#endif

  if (Path.empty() || !FileExist(Path))
""", 1),
])

edit("system.cpp", [
(r"""bool SetPrivilege(LPCTSTR PrivName)
{
  bool Success=false;
""",
r"""bool SetPrivilege(LPCTSTR PrivName)
{
#ifdef CLAIRMAP_UNRAR_EMBEDDED
  // clairmap 补丁：OpenProcessToken、LookupPrivilegeValue、AdjustTokenPrivileges 在 advapi32.dll 里，沙箱里的
  // worker 不导入它，也不改自己的令牌。回调模式用不到：一律报“没有这项特权”。
  return false;
#else
  bool Success=false;
""", 1),
(r"""    CloseHandle(hToken);
  }

  return Success;
}
#endif
""",
r"""    CloseHandle(hToken);
  }

  return Success;
#endif
}
#endif
""", 1),
(r"""void Shutdown(POWER_MODE Mode)
{
  SetPrivilege(SE_SHUTDOWN_NAME);
""",
r"""void Shutdown(POWER_MODE Mode)
{
#ifdef CLAIRMAP_UNRAR_EMBEDDED
  // clairmap 补丁：ExitWindowsEx（user32.dll）与 SetSuspendState（powrprof.dll）都是命令行 -ioff 用的，回调模式用不到。
  return;
#else
  SetPrivilege(SE_SHUTDOWN_NAME);
""", 1),
(r"""  if (Mode==POWERMODE_RESTART)
    ExitWindowsEx(EWX_REBOOT|EWX_FORCE,SHTDN_REASON_FLAG_PLANNED);
}
""",
r"""  if (Mode==POWERMODE_RESTART)
    ExitWindowsEx(EWX_REBOOT|EWX_FORCE,SHTDN_REASON_FLAG_PLANNED);
#endif
}
""", 1),
(r"""bool IsUserAdmin()
{
  SID_IDENTIFIER_AUTHORITY NtAuthority = SECURITY_NT_AUTHORITY;
""",
r"""bool IsUserAdmin()
{
#ifdef CLAIRMAP_UNRAR_EMBEDDED
  // clairmap 补丁：AllocateAndInitializeSid、CheckTokenMembership、FreeSid 在 advapi32.dll 里；回调模式不往文件系统上
  // 写权限，用不到是不是管理员：按“不是”报。
  return false;
#else
  SID_IDENTIFIER_AUTHORITY NtAuthority = SECURITY_NT_AUTHORITY;
""", 1),
(r"""    FreeSid(AdministratorsGroup); 
  }
  return b!=FALSE;
}
""",
r"""    FreeSid(AdministratorsGroup); 
  }
  return b!=FALSE;
#endif
}
""", 1),
])

# CharLower / CharUpper（user32.dll）换成它们在 kernel32 里的本体 LCMapStringW；大小写映射照旧是 Unicode 的。
CASE_NOTE = (
    "  // clairmap 补丁：Char{0} 在 user32.dll 里，沙箱里的 worker 不导入它。Char{0}W 自己就是 LCMapStringW\n"
    "  // （kernel32）包出来的，这里直接调它。\n")
edit("unicode.cpp", [
(r"""#include "rar.hpp"
#define MBFUNCTIONS
""",
r"""#include "rar.hpp"
#define MBFUNCTIONS
#if defined(_WIN_ALL) && defined(CLAIRMAP_UNRAR_EMBEDDED)
#include <limits.h> // clairmap 补丁：下面的补丁用 INT_MAX
#endif
""", 1),
(r"""  // _wcslwr requires setlocale and we do not want to depend on setlocale
  // in Windows. Also CharLower involves less overhead.
  CharLower(s);
""",
r"""  // _wcslwr requires setlocale and we do not want to depend on setlocale
  // in Windows. Also CharLower involves less overhead.
#ifdef CLAIRMAP_UNRAR_EMBEDDED
""" + CASE_NOTE.format("Lower") + r"""  size_t Len=wcslen(s);
  if (Len>0 && Len<=(size_t)INT_MAX)
    LCMapStringW(LOCALE_USER_DEFAULT,LCMAP_LOWERCASE,s,(int)Len,s,(int)Len);
#else
  CharLower(s);
#endif
""", 1),
(r"""  // _wcsupr requires setlocale and we do not want to depend on setlocale
  // in Windows. Also CharUpper involves less overhead.
  CharUpper(s);
""",
r"""  // _wcsupr requires setlocale and we do not want to depend on setlocale
  // in Windows. Also CharUpper involves less overhead.
#ifdef CLAIRMAP_UNRAR_EMBEDDED
""" + CASE_NOTE.format("Upper") + r"""  size_t Len=wcslen(s);
  if (Len>0 && Len<=(size_t)INT_MAX)
    LCMapStringW(LOCALE_USER_DEFAULT,LCMAP_UPPERCASE,s,(int)Len,s,(int)Len);
#else
  CharUpper(s);
#endif
""", 1),
(r"""  return (int)(INT_PTR)CharUpper((wchar *)(INT_PTR)(ch&0xffff));
""",
r"""#ifdef CLAIRMAP_UNRAR_EMBEDDED
  // clairmap 补丁：CharUpper 在 user32.dll 里，沙箱里的 worker 不导入它（同 wcslower）。换不了的原样返回。
  {
    wchar Src=(wchar)(ch&0xffff),Mapped=0;
    if (LCMapStringW(LOCALE_USER_DEFAULT,LCMAP_UPPERCASE,&Src,1,&Mapped,1)==1)
      return Mapped;
    return ch;
  }
#else
  return (int)(INT_PTR)CharUpper((wchar *)(INT_PTR)(ch&0xffff));
#endif
""", 1),
(r"""  return (int)(INT_PTR)CharLower((wchar *)(INT_PTR)(ch&0xffff));
""",
r"""#ifdef CLAIRMAP_UNRAR_EMBEDDED
  // clairmap 补丁：CharLower 在 user32.dll 里，沙箱里的 worker 不导入它（同 wcslower）。换不了的原样返回。
  {
    wchar Src=(wchar)(ch&0xffff),Mapped=0;
    if (LCMapStringW(LOCALE_USER_DEFAULT,LCMAP_LOWERCASE,&Src,1,&Mapped,1)==1)
      return Mapped;
    return ch;
  }
#else
  return (int)(INT_PTR)CharLower((wchar *)(INT_PTR)(ch&0xffff));
#endif
""", 1),
])
# OemToCharA / OemToCharBuffA（user32.dll）的替身：同一个换算分两步走 kernel32。
write("unicode.cpp", read("unicode.cpp") + r"""
#if defined(_WIN_ALL) && defined(CLAIRMAP_UNRAR_EMBEDDED)
// ---- clairmap 补丁 ----
// OemToCharA / OemToCharBuffA 在 user32.dll 里，沙箱里的 worker 不导入它。同一个换算分两步走 kernel32：
// OEM 代码页 → UTF-16 → ANSI 代码页。就地写回、不超过传进来的长度（OemToCharBuffA 也是这样：不只在 0 处停、
// 换算整段）；放不下（双字节代码页之间长度不同）时原样保留。只在 Windows 上编译。
void OemToAnsiBuff(char *Data,size_t Size)
{
  if (Data==NULL || Size==0 || Size>(size_t)INT_MAX)
    return;
  int WideSize=MultiByteToWideChar(CP_OEMCP,0,Data,(int)Size,NULL,0);
  if (WideSize<=0)
    return;
  std::wstring Wide(WideSize,L'\0');
  if (MultiByteToWideChar(CP_OEMCP,0,Data,(int)Size,&Wide[0],WideSize)!=WideSize)
    return;
  std::string Ansi(Size,'\0');
  int AnsiSize=WideCharToMultiByte(CP_ACP,0,Wide.data(),WideSize,&Ansi[0],(int)Size,NULL,NULL);
  if (AnsiSize<=0)
    return;
  memcpy(Data,Ansi.data(),(size_t)AnsiSize);
}
#endif
""")
edit("unicode.hpp", [
(r"""int tolowerw(int ch);
""",
r"""int tolowerw(int ch);
#if defined(_WIN_ALL) && defined(CLAIRMAP_UNRAR_EMBEDDED)
// clairmap 补丁：OemToCharA / OemToCharBuffA 的替身（user32.dll → kernel32），见 unicode.cpp。
void OemToAnsiBuff(char *Data,size_t Size);
#endif
""", 1),
])
edit("strfn.cpp", [
(r"""  // OemToCharA use seems to be discouraged. So we use OemToCharBuffA,
  // which doesn't stop at 0 and converts the entire passed length.
  OemToCharBuffA(&Dest[0],&Dest[0],(DWORD)Dest.size());
""",
r"""  // OemToCharA use seems to be discouraged. So we use OemToCharBuffA,
  // which doesn't stop at 0 and converts the entire passed length.
#ifdef CLAIRMAP_UNRAR_EMBEDDED
  OemToAnsiBuff(&Dest[0],Dest.size()); // clairmap 补丁：OemToCharBuffA 在 user32.dll 里
#else
  OemToCharBuffA(&Dest[0],&Dest[0],(DWORD)Dest.size());
#endif
""", 1),
])
edit("arccmt.cpp", [
(r"""        OemToCharBuffA((char *)UnpData,(char *)UnpData,(DWORD)UnpDataSize);
""",
r"""#ifdef CLAIRMAP_UNRAR_EMBEDDED
        OemToAnsiBuff((char *)UnpData,UnpDataSize); // clairmap 补丁：OemToCharBuffA 在 user32.dll 里
#else
        OemToCharBuffA((char *)UnpData,(char *)UnpData,(DWORD)UnpDataSize);
#endif
""", 1),
(r"""    OemToCharA((char *)CmtRaw.data(),(char *)CmtRaw.data());
""",
r"""#ifdef CLAIRMAP_UNRAR_EMBEDDED
    // clairmap 补丁：OemToCharA 在 user32.dll 里。它遇 0 停，这里按 C 字符串的长度换算（末尾已补了 0）。
    OemToAnsiBuff((char *)CmtRaw.data(),strlen((const char *)CmtRaw.data()));
#else
    OemToCharA((char *)CmtRaw.data(),(char *)CmtRaw.data());
#endif
""", 1),
])
edit("filestr.cpp", [
(r"""    if (SrcCharset==RCH_OEM)
      OemToCharA((char *)Data.data(),(char *)Data.data());
""",
r"""    if (SrcCharset==RCH_OEM)
#ifdef CLAIRMAP_UNRAR_EMBEDDED
      // clairmap 补丁：OemToCharA 在 user32.dll 里，遇 0 停（Data 末尾刚补了 0）。
      OemToAnsiBuff((char *)Data.data(),strlen((const char *)Data.data()));
#else
      OemToCharA((char *)Data.data(),(char *)Data.data());
#endif
""", 1),
])
edit("extract.cpp", [
(r"""    char PswA[MAXPASSWORD];
    CharToOemBuffW(PlainPsw,PswA,ASIZE(PswA));
""",
r"""    char PswA[MAXPASSWORD];
#ifdef CLAIRMAP_UNRAR_EMBEDDED
    // clairmap 补丁：CharToOemBuffW 在 user32.dll 里，沙箱里的 worker 不导入它。它自己就是 WideCharToMultiByte(CP_OEMCP)
    // 包出来的（kernel32），这里直接调：PlainPsw 以 0 结尾，连结尾的 0 一起换算，之后的 CharToWide 也只读到 0。
    WideCharToMultiByte(CP_OEMCP,0,PlainPsw,-1,PswA,(int)ASIZE(PswA),NULL,NULL);
#else
    CharToOemBuffW(PlainPsw,PswA,ASIZE(PswA));
#endif
""", 1),
])
ACL_TAIL = """    if (LastError==ERROR_ACCESS_DENIED && !IsUserAdmin())
      uiMsg(UIERROR_NEEDADMIN);
    ErrHandler.SetErrorCode(RARX_WARNING);
  }
"""
edit("win32acl.cpp", [
(r"""void ExtractACL20(Archive &Arc,const std::wstring &FileName)
{
  SetACLPrivileges();
""",
r"""void ExtractACL20(Archive &Arc,const std::wstring &FileName)
{
#ifdef CLAIRMAP_UNRAR_EMBEDDED
  return; // clairmap 补丁：SetFileSecurity 在 advapi32.dll 里；回调模式不往文件系统上写权限
#else
  SetACLPrivileges();
""", 1),
(r"""""" + ACL_TAIL + r"""}
#endif
""",
r"""""" + ACL_TAIL + r"""#endif
}
#endif
""", 1),
(r"""void ExtractACL(Archive &Arc,const std::wstring &FileName)
{
  std::vector<byte> SubData;
""",
r"""void ExtractACL(Archive &Arc,const std::wstring &FileName)
{
#ifdef CLAIRMAP_UNRAR_EMBEDDED
  return; // clairmap 补丁：同 ExtractACL20
#else
  std::vector<byte> SubData;
""", 1),
(r"""""" + ACL_TAIL + r"""}


void SetACLPrivileges()
""",
r"""""" + ACL_TAIL + r"""#endif
}


void SetACLPrivileges()
""", 1),
])

# ---------------------------------------------------------------- timefn.hpp / timefn.cpp：时间原样保存，不查时区
# 用户 2026-12-04 定（ADR-0036 D65 第 4 点“时间原样显示”）：压缩包里记录的时间原样显示、当作 UTC 换算。
# 上游 RarTime::SetDos → SetLocal → mktime / TzSpecificLocalTimeToSystemTime 要查时区（Linux 上 libc 打开
# /etc/localtime，沙箱里是一次按路径的读取）。这里做两件事：
#  1. RarTime 另存头部里的原始值（DOS 时间字 / Unix 秒 / FILETIME，外加纳秒增量），嵌入方按 UTC 自行换算；
#  2. GetLocal / SetLocal 改成纯算术的 UTC 换算，不再调用任何时区相关的系统接口（只剩列表输出用到它们）。
edit("timefn.hpp", [
("""    uint64 itime;
  public:""",
"""    uint64 itime;

    // clairmap 补丁：头部里原始记录的时间，与 itime 分开保存、不做任何换算（嵌入方按 UTC 自行换算）。
    // RawKind：RAW_NONE 没有；RAW_DOS 是 DOS 时间字（RAR 2.x–4.x）；RAW_UNIX 是 Unix 秒（RAR5）；
    // RAW_WIN 是 Windows FILETIME（RAR5）。RawNs 是记录里另加的纳秒（RAR4 的 EXTTIME、RAR5 的 UNIX_NS）。
    uint64 RawValue;
    uint32 RawNs;
    byte RawKind;
  public:
    enum RawTimeKind { RAW_NONE=0, RAW_DOS=1, RAW_UNIX=2, RAW_WIN=3 };
    byte GetRawKind() const {return RawKind;}   // clairmap 补丁：嵌入方读取原始值
    uint64 GetRawValue() const {return RawValue;}
    uint32 GetRawNs() const {return RawNs;}""", 1),
("""    void Reset() {itime=0;}""",
"""    void Reset() {itime=0; RawValue=0; RawNs=0; RawKind=RAW_NONE;} // clairmap 补丁：原始值一并清零""", 1),
])

GET_LOCAL = """void RarTime::GetLocal(RarLocalTime *lt)
{
  // clairmap 补丁：按 UTC 做纯算术换算，不调 localtime / TzSpecificLocalTimeToSystemTime（不读时区）。
  // 算法是 Howard Hinnant 的 days_from_civil / civil_from_days（公有领域）。
  static const uint64 NS_PER_DAY=86400000000000ULL;
  static const int64 DAYS_1601_TO_1970=134774; // 1601-01-01 到 1970-01-01 的天数
  const int64 Days=(int64)(itime/NS_PER_DAY);
  const uint64 Left=itime%NS_PER_DAY;
  lt->Hour=(uint)(Left/3600000000000ULL);
  lt->Minute=(uint)(Left%3600000000000ULL/60000000000ULL);
  lt->Second=(uint)(Left%60000000000ULL/1000000000ULL);
  lt->Reminder=(uint)(Left%1000000000ULL);
  CivilFromDays(Days-DAYS_1601_TO_1970,&lt->Year,&lt->Month,&lt->Day);
  const int64 WeekDay=(Days-DAYS_1601_TO_1970+4)%7; // 1970-01-01 是星期四
  lt->wDay=(uint)(WeekDay<0 ? WeekDay+7:WeekDay);
  lt->yDay=(uint)(DaysFromCivil(lt->Year,lt->Month,lt->Day)-DaysFromCivil(lt->Year,1,1));
}

"""

SET_LOCAL = """void RarTime::SetLocal(RarLocalTime *lt)
{
  // clairmap 补丁：GetLocal 的逆运算，同样是纯算术的 UTC 换算，不调 mktime / TzSpecificLocalTimeToSystemTime。
  // 月、日、时、分、秒超出正常范围时结果按算术外推（与 mktime 的归一化一致），不报错。
  static const uint64 NS_PER_DAY=86400000000000ULL;
  static const int64 DAYS_1601_TO_1970=134774;
  const int64 Days=DaysFromCivil(lt->Year,lt->Month,lt->Day)+DAYS_1601_TO_1970;
  itime=(uint64)Days*NS_PER_DAY+(uint64)lt->Hour*3600000000000ULL+
        (uint64)lt->Minute*60000000000ULL+(uint64)lt->Second*1000000000ULL+(uint64)lt->Reminder%1000000000ULL;
  if (RawKind==RAW_DOS)
  {
    // RAR4 的 EXTTIME：上游在 DOS 时间的本地表示上加一秒与 100 ns 增量后再 SetLocal，
    // 这里把加上的部分记进 RawNs，原始的 DOS 时间字不动。
    const uint DosSecond=(uint)(RawValue&0x1f)*2;
    const uint Extra=lt->Second>=DosSecond && lt->Second<=DosSecond+1 ? lt->Second-DosSecond:0;
    RawNs=Extra*1000000000u+(uint32)(lt->Reminder%1000000000u);
  }
}

"""

HELPERS = """// clairmap 补丁：公历日期与天数（自 1970-01-01）的互转，纯整数算术。
// 出自 Howard Hinnant 的 chrono 库文档（公有领域）。对 3 月 1 日为界的“年”做 400 年周期的拆分。
static int64 DaysFromCivil(int64 y, uint m, uint d)
{
  y -= m <= 2;
  const int64 era = (y >= 0 ? y : y-399) / 400;
  const uint yoe = (uint)(y - era * 400);            // [0, 399]
  const uint doy = (153*(m + (m > 2 ? -3 : 9)) + 2)/5 + d-1; // [0, 365]
  const uint doe = yoe * 365 + yoe/4 - yoe/100 + doy;        // [0, 146096]
  return era * 146097 + (int64_t)doe - 719468;
}

static void CivilFromDays(int64 z, uint *y, uint *m, uint *d)
{
  z += 719468;
  const int64 era = (z >= 0 ? z : z - 146096) / 146097;
  const uint64 doe = (uint64_t)(z - era * 146097);          // [0, 146096]
  const uint64 yoe = (doe - doe/1460 + doe/36524 - doe/146096) / 365; // [0, 399]
  const int64 yy = (int64_t)yoe + era * 400;
  const uint64 doy = doe - (365*yoe + yoe/4 - yoe/100);     // [0, 365]
  const uint64 mp = (5*doy + 2)/153;                        // [0, 11]
  const uint64 dd = doy - (153*mp+2)/5 + 1;                 // [1, 31]
  const uint64 mm = mp + (mp < 10 ? 3 : (uint64_t)-9);      // [1, 12]
  *y = (uint)(yy + (mm <= 2));
  *m = (uint)mm;
  *d = (uint)dd;
}

"""

replace_function("timefn.cpp",
                 "void RarTime::GetLocal(RarLocalTime *lt)\n",
                 "void RarTime::SetLocal(RarLocalTime *lt)\n",
                 HELPERS + GET_LOCAL)
replace_function("timefn.cpp",
                 "void RarTime::SetLocal(RarLocalTime *lt)\n",
                 "#ifdef _WIN_ALL\nvoid RarTime::GetWinFT",
                 SET_LOCAL)
edit("timefn.cpp", [
("""// Set 64-bit representation of Windows FILETIME (100ns since 01.01.1601).
void RarTime::SetWin(uint64 WinTime)
{
  itime=WinTime*(TICKS_PER_SECOND/10000000);
}""",
"""// Set 64-bit representation of Windows FILETIME (100ns since 01.01.1601).
void RarTime::SetWin(uint64 WinTime)
{
  itime=WinTime*(TICKS_PER_SECOND/10000000);
  RawKind=RAW_WIN; // clairmap 补丁：记下原始值
  RawValue=WinTime;
  RawNs=0;
}""", 1),
("""// Set the high precision Unix time in nanoseconds since 01-01-1970.
void RarTime::SetUnixNS(uint64 ns)
{
  const uint64 ushift=11644473600000000000ULL; // ns between 01-01-1601 and 01-01-1970.
  itime=(ns+ushift)/(1000000000/TICKS_PER_SECOND);
}""",
"""// Set the high precision Unix time in nanoseconds since 01-01-1970.
void RarTime::SetUnixNS(uint64 ns)
{
  const uint64 ushift=11644473600000000000ULL; // ns between 01-01-1601 and 01-01-1970.
  itime=(ns+ushift)/(1000000000/TICKS_PER_SECOND);
  RawKind=RAW_UNIX; // clairmap 补丁：记下原始值
  RawValue=ns/1000000000;
  RawNs=(uint32)(ns%1000000000);
}""", 1),
("""  lt.Year=(DosTime>>25)+1980;
  lt.Reminder=0;
  SetLocal(&lt);""",
"""  lt.Year=(DosTime>>25)+1980;
  lt.Reminder=0;
  RawKind=RAW_DOS; // clairmap 补丁：记下原始的 DOS 时间字
  RawValue=DosTime;
  RawNs=0;
  SetLocal(&lt);""", 1),
("""#else
  time_t st;
  time(&st);
  SetUnix(st);
#endif
}""",
"""#else
  time_t st;
  time(&st);
  SetUnix(st);
#endif
  RawKind=RAW_NONE; // clairmap 补丁：当前时间不是头部里记录的时间
}""", 1),
("""void RarTime::Adjust(int64 ns)
{
  ns/=1000000000/TICKS_PER_SECOND; // Convert ns to internal ticks.
  itime+=(uint64)ns;
}""",
"""void RarTime::Adjust(int64 ns)
{
  ns/=1000000000/TICKS_PER_SECOND; // Convert ns to internal ticks.
  itime+=(uint64)ns;
  if (RawKind==RAW_UNIX) // clairmap 补丁：RAR5 的 UNIX_NS 增量一并记下
    RawNs+=(uint32)ns;
}""", 1),
])

# ---------------------------------------------------------------- 许可声明
# unRAR 许可要求：分发修改过的源码时，要在文档与源码注释里写明“不得用于开发 RAR（WinRAR）兼容的压缩器”。
# 上游的源码文件里没有这句话（只在 license.txt / readme.txt 里），所以给每个改过的文件加一个文件头注释。
# file.hpp 的补丁块里已经写了，不重复加。
BANNER = """// ---- clairmap 补丁（2026-12-04，clairmap-worker 接入 UnRAR，ADR-0036 D65 第 4 点）----
// 本文件被修改过，修改点都以“clairmap 补丁”标注，清单与理由见 PATCHES.md，套用脚本 patch_unrar.py。
// 按 unRAR 许可：unRAR 源码（含修改后的版本）不得用于开发 RAR（WinRAR）兼容的压缩器。
// ---- 补丁结束 ----

"""
for name in ["file.cpp", "filefn.cpp", "find.cpp", "volume.cpp", "secpassword.cpp", "os.hpp", "crypt.cpp",
             "headers.hpp", "headers.cpp", "arcread.cpp", "extract.cpp", "timefn.hpp", "timefn.cpp",
             # Windows 上只导入 kernel32（见上面“Windows：只导入 kernel32”一节）
             "pathfn.cpp", "system.cpp", "unicode.cpp", "unicode.hpp", "strfn.cpp", "arccmt.cpp",
             "filestr.cpp", "win32acl.cpp"]:
    s = read(name)
    assert not s.startswith("// ---- clairmap 补丁"), name
    write(name, BANNER + s)
print("done")
