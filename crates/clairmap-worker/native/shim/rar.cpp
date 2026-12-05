// rar.cpp —— UnRAR 7.3.2（打过补丁，见 ../unrar/PATCHES.md）之上的 C ABI 薄层（ADR-0036 D65 第 4 点）。
//
// 不改解压算法：输入经补丁加的回调文件层（FileCallback）按（偏移，长度）取字节，解出的目标文件是空输出，
// 数据走 UnRAR 在 RARDLL 模式下已有的 UCM_PROCESSDATA 回调；其余文件系统操作由补丁改成不发系统调用。
// 名称与时间从头部的原始记录取（补丁保留了它们），编码识别与时间换算由 Rust 侧做。本文件没有文件、网络、
// 环境变量与打印。
//
// UnRAR 源码不得用来开发 RAR（WinRAR）兼容的压缩器（UnRAR 许可第 2 条）。

#include "rar.h"

#include "rar.hpp"

namespace {

const size_t kMaxEntries = 1 << 20;                        // 条目数上限（worker 自己的限额更小）
const uint64 kDefaultMemLimit = (uint64)1 << 30;           // 调用方没给内存上限时的缺省值：1 GiB
const wchar *const kNeverMatch = L"clairmap-6f1c0d2e-4b7a-4e9d-9a51-0c3b7e5f8d21/*"; // 固实链前面要跳过的条目

struct EntryRec
{
  int64 HeaderPos;   // 头部在输入里的位置
  size_t HeaderSize; // Archive::ReadHeader() 的返回值
  bool Service;      // HEAD_SERVICE / HEAD3_SERVICE
  bool BrokenHeader; // 读头部时头部校验值不符（内容仍可能解得出）

  std::string NameRaw;
  // RAR4 的 Unicode 名字段解码后的名字（UTF-16），与平台无关。不用 UnRAR 的 FileHead.FileName：它随后被按所在平台
  // 换算了分隔符（Windows 上是反斜杠），成员名在两个平台上要一样。
  std::wstring NameDecoded;
  bool HasUnicodeName;
  int64 UnpSize;
  int64 PackSize;
  bool UnknownUnpSize;
  uint64 DataPos;
  uint64 WinSize;
  RarTime mtime, ctime, atime;
  uint FileAttr;
  HOST_SYSTEM_TYPE HSType;
  uint UnpVer;
  byte Method;
  bool Encrypted, Solid, Dir, SplitBefore, SplitAfter;
  FILE_SYSTEM_REDIRECT RedirType;
  std::string RedirNameRaw;
  HASH_TYPE HashType;
  uint Crc32;
  byte Digest[SHA256_DIGEST_SIZE];
  std::vector<byte> SubData; // 服务记录的附带数据（NTFS 流名等）
  size_t ChainStart;         // 固实链的第一个条目（解出时要从它开始）
};

struct CHandle
{
  clairmap_rar_reader Reader = {};
  uint64 Size = 0;
  const clairmap_rar_password *Passwords = NULL;
  size_t NumPasswords = 0;
  int CurrentPassword = -1;
  bool PasswordRequested = false;
  bool AcceptData = false;      // 这一轮要不要把解出的字节交给写回调
  bool WriteFailed = false;     // 写回调报过失败
  uint64 MemLimit = 0;          // 解压内存上限（字节）；0 表示用薄层的缺省值
  int OpenedPassword = -1;      // 头部加密时打开阶段选中的候选下标；否则 -1
  int Format = 0;               // 0：还没打开；15：RAR 1.5–4.x；50：RAR5
  bool HeaderEncrypted = false, ArcSolid = false, ArcVolume = false;

  FileCallbackDriver Driver = {};
  bool DriverInstalled = false;
  CommandData *Cmd = NULL;
  Archive *Arc = NULL;
  CmdExtract *Extract = NULL;
  std::vector<EntryRec> Entries;
  // 供 clairmap_rar_entry 指向的缓冲
  std::vector<byte> U16Buf;
  const clairmap_rar_writer *Writer = NULL;       // RunChain 里实际生效的写回调
  const clairmap_rar_writer *WriterParam = NULL;  // 调用方给的

  ~CHandle();
  int Recreate();      // 每次试口令都用全新的 CommandData / Archive / CmdExtract
  int ReadHeaders();   // 列出全部条目
  bool PasswordVerified() const; // 口令是否被压缩包里的校验值确认过
};

CHandle::~CHandle()
{
  delete Extract;
  delete Arc;
  delete Cmd;
  if (DriverInstalled)
    FileCallback = NULL;
}

int DriverRead(void *User, uint64 Offset, byte *Data, size_t Size, size_t *Done)
{
  CHandle *h = (CHandle *)User;
  *Done = 0;
  if (Size == 0)
    return 0;
  size_t want = (size_t)Size;
  if (Offset >= h->Size)
    return 0;
  if (want > (size_t)(h->Size - Offset))
    want = (size_t)(h->Size - Offset);
  if (h->Reader.read(h->Reader.user, Offset, Data, want, Done) != 0)
    return -1;
  if (*Done > want)
    *Done = want;
  return 0;
}

#if defined(CLAIRMAP_DEFINE_CPU_MODEL)
// clang 的 __builtin_cpu_supports() 读全局的 __cpu_model（compiler-rt 的 cpu_model.c 在启动时按 cpuid 填好）。
// Zig 自带的 compiler_rt 只有一个全零的占位，于是 UnRAR（rijndael.cpp、system.cpp）用 __builtin_cpu_supports
// 探测 AES-NI 与 SSE 时永远得到“不支持”，只能走纯 C 的实现。这里补上初始化：
//  - 位的位置随 clang 版本变过，所以不写死：先逐个特性试置一位，再用同一个编译器的 __builtin_cpu_supports
//    读回来核对，对不上就保持全零（退回纯 C 实现）；
//  - AVX / AVX2 还要求操作系统启用了 YMM 状态（XGETBV），否则用了会 SIGILL。
// MSVC 与 GCC 不走这里（它们的运行库自己提供 __cpu_model）。cpuid、xgetbv 都是指令，不是系统调用。
extern "C" {
unsigned int __cpu_model[4] = {0, 0, 0, 0};     // clang 读偏移 8 处的 32 位特性字
unsigned int __cpu_features2[4] = {0, 0, 0, 0}; // 扩展特性（sha、avx10 等）：一律不置
}

// 名字与 clang 22 给出的位（只是起点：下面会校准）。__builtin_cpu_supports 只接受字面量，
// 所以读回放在单独的编译单元 rar_cpu.cpp 里，按 which 编号取。
#define CLAIRMAP_CPU_FEATURES(X) \
  X(0, 3) X(1, 4) X(2, 6) X(3, 7) X(4, 9) X(5, 10) X(6, 18) X(7, 19)

extern "C" bool ClairmapBuiltinCpuSupport(int which);

void Cpuid(unsigned leaf, unsigned subleaf, unsigned *a, unsigned *b, unsigned *c, unsigned *d)
{
  __asm__ __volatile__("cpuid"
      : "=a"(*a), "=b"(*b), "=c"(*c), "=d"(*d)
      : "a"(leaf), "c"(subleaf));
}

bool XmmYmmEnabled()
{
  unsigned a, b, c, d;
  Cpuid(1, 0, &a, &b, &c, &d);
  if (!(c & (1u << 27))) // OSXSAVE
    return false;
  unsigned lo, hi;
  __asm__ __volatile__("xgetbv" : "=a"(lo), "=d"(hi) : "c"(0));
  return (lo & 0x6u) == 0x6u; // XMM 与 YMM 状态都开着
}

// 校准：逐个特性单独置一位，从单独的编译单元读回。不同编译器可能把特性字放在 __cpu_model 的
// 第 3 或第 4 个 32 位字（clang 的布局换过），这里两个位置都试，选读得回的那个。
int CalibrateCpuModel()
{
  for (int idx = 2; idx <= 3; idx++)
  {
    __cpu_model[idx] = 1u << 3; // sse
    const bool seen = ClairmapBuiltinCpuSupport(0);
    __cpu_model[idx] = 0;
    if (seen)
      return idx;
  }
  return -1; // 校准不了：保持全零，UnRAR 走纯 C 的实现
}

unsigned ComposeFeatures()
{
  unsigned a, b, c, d;
  Cpuid(1, 0, &a, &b, &c, &d);
  unsigned f = 0;
  if (d & (1u << 25)) f |= 1u << 3;  // sse
  if (d & (1u << 26)) f |= 1u << 4;  // sse2
  if (c & (1u << 9))  f |= 1u << 6;  // ssse3
  if (c & (1u << 19)) f |= 1u << 7;  // sse4.1
  if (c & (1u << 25)) f |= 1u << 18; // aes
  if (c & (1u << 1))  f |= 1u << 19; // pclmul
  if (XmmYmmEnabled() && (c & (1u << 28)))
  {
    f |= 1u << 9; // avx
    Cpuid(7, 0, &a, &b, &c, &d);
    if (b & (1u << 5))
      f |= 1u << 10; // avx2
  }
  return f;
}

// 填好之后再用同一视角复核一遍：所有设为支持的特性都必须读得回来
bool VerifyCpuModel(int idx, unsigned features)
{
  bool ok = true;
#define CLAIRMAP_VERIFY_ONE(which, bit) \
  if (((features >> (bit)) & 1u) != (ClairmapBuiltinCpuSupport(which) ? 1u : 0u)) \
    ok = false;
  CLAIRMAP_CPU_FEATURES(CLAIRMAP_VERIFY_ONE)
#undef CLAIRMAP_VERIFY_ONE
  return ok;
}

void InitCpuModel()
{
  static bool done = false;
  if (done)
    return;
  done = true;
  const int idx = CalibrateCpuModel();
  if (idx < 0)
    return;
  const unsigned features = ComposeFeatures();
  __cpu_model[idx] = features;
  if (!VerifyCpuModel(idx, features))
    __cpu_model[idx] = 0; // 位布局对不上：保持全零，退回纯 C 实现
}
#else
void InitCpuModel() {}
#endif

// UTF-8 → wchar（Linux 上是 UCS-4 码点，Windows 上是 UTF-16 码元）。有损时用 U+FFFD。
size_t Utf8ToWchar(const uint8_t *s, size_t n, wchar *dst, size_t cap)
{
  size_t out = 0;
  for (size_t i = 0; i < n && out + 2 < cap;)
  {
    uint32_t cp;
    uint8_t c = s[i];
    size_t extra;
    if (c < 0x80)       { cp = c; extra = 0; }
    else if ((c & 0xE0) == 0xC0) { cp = c & 0x1F; extra = 1; }
    else if ((c & 0xF0) == 0xE0) { cp = c & 0x0F; extra = 2; }
    else if ((c & 0xF8) == 0xF0) { cp = c & 0x07; extra = 3; }
    else                { cp = 0xFFFD; extra = 0; }
    if (extra == 0)
    {
      dst[out++] = (wchar)cp;
      i++;
      continue;
    }
    if (i + extra >= n)
      break;
    bool bad = false;
    for (size_t k = 1; k <= extra; k++)
    {
      if ((s[i + k] & 0xC0) != 0x80) { bad = true; break; }
      cp = (cp << 6) | (s[i + k] & 0x3F);
    }
    if (bad)
    {
      dst[out++] = (wchar)0xFFFD;
      i++;
      continue;
    }
    i += extra + 1;
    if (cp > 0x10FFFF || (cp >= 0xD800 && cp <= 0xDFFF))
      cp = 0xFFFD;
    if (sizeof(wchar_t) == 2 && cp >= 0x10000)
    {
      cp -= 0x10000;
      dst[out++] = (wchar)(0xD800 + ((cp >> 10) & 0x3FF));
      dst[out++] = (wchar)(0xDC00 + (cp & 0x3FF));
    }
    else
      dst[out++] = (wchar)cp;
  }
  dst[out] = 0;
  return out;
}

int CALLBACK UcmCallback(UINT Msg, LPARAM UserData, LPARAM P1, LPARAM P2)
{
  CHandle *h = (CHandle *)UserData;
  switch (Msg)
  {
    case UCM_PROCESSDATA:
      if (!h->AcceptData || !h->Writer)
        return 0;
      if (h->WriteFailed)
        return -1;
      if (h->Writer->write(h->Writer->user, (const uint8_t *)P1, (size_t)P2) != 0)
      {
        h->WriteFailed = true;
        return -1; // UnRAR 以 RARX_USERBREAK 停下
      }
      return 0;
    case UCM_NEEDPASSWORDW:
    {
      wchar *buf = (wchar *)P1;
      size_t cap = (size_t)P2;
      if (cap == 0)
        return -1;
      buf[0] = 0;
      h->PasswordRequested = true;
      if (h->CurrentPassword < 0 || (size_t)h->CurrentPassword >= h->NumPasswords)
        return -1;
      const clairmap_rar_password &p = h->Passwords[h->CurrentPassword];
      Utf8ToWchar(p.data, p.len, buf, cap);
      return 0;
    }
    case UCM_NEEDPASSWORD: // 只在上面的宽字符回调没给出口令时才会来：同样拒绝
      if (P1 && P2)
        *(char *)P1 = 0;
      return -1;
    case UCM_CHANGEVOLUME:
    case UCM_CHANGEVOLUMEW:
      return -1; // 分卷压缩包不解（D65 第 5 点）
    case UCM_LARGEDICT:
      return 0;  // 超过 UnRAR 缺省字典上限（64 GB 以上）：不继续
    default:
      return 0;
  }
}

// 把候选口令直接写进 Cmd->Password（服务记录的数据经 ReadSubData 解出时，UnRAR 从这里取口令、不经回调）。
// 返回 false 表示候选下标无效。
bool SetCmdPassword(CHandle *h, int index)
{
  h->Cmd->Password.Clean();
  if (index < 0 || (size_t)index >= h->NumPasswords)
    return false;
  const clairmap_rar_password &p = h->Passwords[(size_t)index];
  std::vector<wchar> W(p.len + 1);
  Utf8ToWchar(p.data, p.len, W.data(), W.size());
  h->Cmd->Password.Set(W.data());
  return true;
}

int CHandle::Recreate()
{
  delete Extract;
  delete Arc;
  delete Cmd;
  Cmd = NULL; Arc = NULL; Extract = NULL;
  try
  {
    Cmd = new CommandData;
    Cmd->Init();
    // UnRAR 的内存上限（命令行 -qmN、dll 接口的 MaxAllocate）：压缩成员的字典超过它就拒绝解出。
    // 不设的话 UnRAR 按头部声明的字典大小分配（RAR5 最大 4 GiB，RAR 7.x 最大 64 GB）。
    Cmd->MaxAllocate = MemLimit ? MemLimit : kDefaultMemLimit;
    Cmd->Command = L"X";
    Cmd->Overwrite = OVERWRITE_ALL;
    Cmd->VersionControl = 1; // 与 unrar.dll 一致：带版本号的文件名照常解出
    Cmd->Callback = UcmCallback;
    Cmd->UserData = (LPARAM)this;
    Cmd->FileArgs.AddString(L"*");
    Arc = new Archive(Cmd);
    Extract = new CmdExtract(Cmd);
  }
  catch (...)
  {
    return CLAIRMAP_RAR_NO_MEMORY;
  }
  return CLAIRMAP_RAR_OK;
}

// 固实链的链首：上游 AnalyseArchive 的规则——一个“不固实、非目录、非重定向、有压缩”的文件可以从这里开始解，
// 之后的固实文件都接着它的解压器状态；中间的目录、只存储的文件、链接与服务记录不在固实流里，往前找时跳过。
size_t ChainStartOf(const std::vector<EntryRec> &Entries, bool Solid)
{
  if (!Solid)
    return Entries.size();
  for (size_t k = Entries.size(); k-- > 0;)
  {
    const EntryRec &p = Entries[k];
    if (p.Service || p.Dir || p.RedirType != FSREDIR_NONE || p.Method == 0)
      continue;
    return p.ChainStart;
  }
  return 0;
}

int CHandle::ReadHeaders()
{
  Entries.clear();
  HeaderEncrypted = Arc->Encrypted != 0;
  ArcSolid = Arc->Solid != 0;
  ArcVolume = Arc->Volume != 0;
  bool endArc = false;
  for (;;)
  {
    size_t hs;
    try
    {
      hs = Arc->ReadHeader();
    }
    catch (...)
    {
      return CLAIRMAP_RAR_NO_MEMORY;
    }
    if (hs == 0)
      break;
    const HEADER_TYPE type = Arc->GetHeaderType();
    if (type == HEAD_ENDARC || type == HEAD3_ENDARC)
    {
      endArc = true;
      break;
    }
    if (type == HEAD_FILE || type == HEAD_SERVICE || type == HEAD3_SERVICE)
    {
      if (Entries.size() >= kMaxEntries)
        return CLAIRMAP_RAR_LIMIT;
      const bool service = (type != HEAD_FILE);
      const FileHeader &hd = service ? Arc->SubHead : Arc->FileHead;
      // 值初始化：std::string / std::wstring 成员走它们自己的默认构造，其余置零。
      // 不能 memset 成全零——libstdc++ 的空串要求内部指针指向自己的小缓冲，全零的串在赋值时会写空指针。
      EntryRec r = {};
      r.HeaderPos = Arc->CurBlockPos;
      r.HeaderSize = hs;
      r.Service = service;
      r.BrokenHeader = Arc->BrokenHeader != 0;
      r.NameRaw = hd.FileNameRaw;
      r.NameDecoded = hd.FileNameDecoded;
      r.HasUnicodeName = hd.HasUnicodeName;
      r.UnpSize = hd.UnpSize;
      r.PackSize = hd.PackSize;
      r.UnknownUnpSize = hd.UnknownUnpSize != 0;
      r.DataPos = Arc->NextBlockPos - hd.PackSize;
      r.WinSize = hd.WinSize;
      r.mtime = hd.mtime; r.ctime = hd.ctime; r.atime = hd.atime;
      r.FileAttr = hd.FileAttr;
      r.HSType = hd.HSType;
      r.UnpVer = hd.UnpVer;
      r.Method = hd.Method;
      r.Encrypted = hd.Encrypted;
      r.Solid = hd.Solid;
      r.Dir = hd.Dir;
      r.SplitBefore = hd.SplitBefore;
      r.SplitAfter = hd.SplitAfter;
      r.RedirType = hd.RedirType;
      r.RedirNameRaw = hd.RedirNameRaw;
      r.HashType = hd.FileHash.Type;
      r.Crc32 = hd.FileHash.CRC32;
      memcpy(r.Digest, hd.FileHash.Digest, SHA256_DIGEST_SIZE);
      if (service && !hd.SubData.empty() && hd.SubData.size() <= 0x10000)
        r.SubData = hd.SubData;
      r.ChainStart = ChainStartOf(Entries, !service && hd.Solid);
      Entries.push_back(r);
    }
    Arc->SeekToNext();
  }
  // 完整的压缩包以结尾头收尾（RAR5 的 HEAD_ENDARC / RAR4 的 HEAD3_ENDARC）。没读到它就是头部链断了：
  // 文件被截断，或头部损坏。一个条目都没读出来就断了，按数据损坏报；已经读出了条目就照常打开
  // （能展开的先展开，D63 第 3 点），截断的事交给解出时报数据损坏。RAR4 还有本来就没有结尾头的老压缩包：
  // 那里只认“最后一个头部正好结束在输入末尾”。
  if (!endArc)
  {
    const bool chainBroken = Format == 50 || (uint64)Arc->CurBlockPos != Size;
    if (chainBroken && Entries.empty())
      return CLAIRMAP_RAR_DATA_ERROR;
  }
  return CLAIRMAP_RAR_OK;
}

bool CHandle::PasswordVerified() const
{
  // RAR5 的文件头带口令校验值时，UnRAR 在解出前核对它（不符是 WRONG_PASSWORD，不会走到这里）；
  // 头部加密的压缩包同理，靠它解开了头部就是确认过。
  if (Format == 50 && Arc->FileHead.UsePswCheck && !Arc->BrokenHeader)
    return true;
  return HeaderEncrypted && OpenedPassword >= 0 && Arc->CryptHead.UsePswCheck;
}

// 打开失败的原因归类；返回 -1 表示“还有候选口令，换下一个再试”
int ClassifyOpenFailure(CHandle *h, size_t attempt)
{
  if (h->Driver.ReadFailed)
    return CLAIRMAP_RAR_IO_ERROR;
  if (h->Arc == NULL || h->Cmd == NULL)
    return CLAIRMAP_RAR_INTERNAL;
  const RAR_EXIT err = ErrHandler.GetErrorCode();
  if (err == RARX_MEMORY || h->Cmd->DllError == ERAR_NO_MEMORY)
    return CLAIRMAP_RAR_NO_MEMORY;
  // 头部加密且口令校验值不符：UnRAR 抛 RARX_BADPWD 并在 DllError 里记 ERAR_BAD_PASSWORD
  const bool bad_password = h->Arc->FailedHeaderDecryption
      || h->Cmd->DllError == ERAR_BAD_PASSWORD
      || err == RARX_BADPWD;
  const bool missing_password = h->Cmd->DllError == ERAR_MISSING_PASSWORD;
  if (bad_password || missing_password)
  {
    if (h->CurrentPassword < 0)
      return CLAIRMAP_RAR_NEED_PASSWORD;
    if (bad_password && attempt + 1 < h->NumPasswords)
      return -1; // 换下一个候选
    return bad_password ? CLAIRMAP_RAR_WRONG_PASSWORD : CLAIRMAP_RAR_NEED_PASSWORD;
  }
  return CLAIRMAP_RAR_NOT_ARCHIVE;
}

int MapExtractError(CHandle *h, int dllError, RAR_EXIT err)
{
  if (h->Driver.ReadFailed)
    return CLAIRMAP_RAR_IO_ERROR;
  if (h->WriteFailed)
    return CLAIRMAP_RAR_WRITE_ERROR;
  if (dllError == ERAR_MISSING_PASSWORD)
    return CLAIRMAP_RAR_NEED_PASSWORD;
  if (dllError == ERAR_BAD_PASSWORD || err == RARX_BADPWD)
    return CLAIRMAP_RAR_WRONG_PASSWORD; // 有口令校验值且不符
  if (dllError == ERAR_UNKNOWN_FORMAT || dllError == ERAR_LARGE_DICT)
    return CLAIRMAP_RAR_UNSUPPORTED;
  if (dllError == ERAR_USER_LIMIT || err == RARX_USERLIMIT)
    return CLAIRMAP_RAR_NO_MEMORY; // 字典超过内存上限（薄层只设了 MaxAllocate 这一种用户限额）
  if (dllError == ERAR_EOPEN || err == RARX_OPEN)
    return CLAIRMAP_RAR_UNSUPPORTED; // 缺下一卷
  if (dllError == ERAR_ECREATE || dllError == ERAR_EREFERENCE)
    return CLAIRMAP_RAR_UNSUPPORTED; // 要真实的文件系统（文件副本的链接等）
  if (dllError == ERAR_NO_MEMORY || err == RARX_MEMORY)
    return CLAIRMAP_RAR_NO_MEMORY;
  if (dllError == ERAR_BAD_DATA || err == RARX_CRC)
    return CLAIRMAP_RAR_DATA_ERROR;
  if (dllError == ERAR_SUCCESS && err == RARX_SUCCESS)
    return CLAIRMAP_RAR_OK;
  if (err == RARX_FATAL || err == RARX_BADARC || err == RARX_READ || err == RARX_WRITE)
    return CLAIRMAP_RAR_DATA_ERROR;
  return CLAIRMAP_RAR_INTERNAL;
}

// 从固实链的链首解到第 index 个条目：前面的条目用跳过模式解（不出数据），只为维持解压器状态。
// h->CurrentPassword 是这一轮的候选，h->WriterParam 非空时把目标条目的字节交给它。
int RunChain(CHandle *h, int index)
{
  const EntryRec &target = h->Entries[(size_t)index];
  try
  {
    ErrHandler.Clean();
    h->Cmd->DllError = ERAR_SUCCESS;
    h->Cmd->Password.Clean(); // 让 UnRAR 经回调来要这一轮的候选口令
    h->Extract->ExtractArchiveInit(*h->Arc);

    for (size_t j = target.ChainStart;; j++)
    {
      const EntryRec &e = h->Entries[j];
      const bool isTarget = ((int)j == index);
      if (!isTarget && (e.Service || e.RedirType != FSREDIR_NONE))
        continue; // 不在固实流里的条目
      h->Arc->Seek(e.HeaderPos, SEEK_SET);
      if (h->Arc->ReadHeader() == 0 || h->Arc->GetHeaderType() != HEAD_FILE)
        return CLAIRMAP_RAR_DATA_ERROR;
      h->Cmd->FileArgs.Reset();
      h->Cmd->FileArgs.AddString(isTarget ? L"*" : kNeverMatch);
      h->Cmd->Command = isTarget ? L"X" : L"T";
      h->Cmd->Test = !isTarget;
      h->Cmd->DllOpMode = isTarget ? RAR_EXTRACT : RAR_SKIP;
      h->AcceptData = isTarget;
      h->Writer = isTarget ? h->WriterParam : NULL;
      bool Repeat = false;
      const bool ok = h->Extract->ExtractCurrentFile(*h->Arc, e.HeaderSize, Repeat);
      if (isTarget)
      {
        const int r = MapExtractError(h, h->Cmd->DllError, ErrHandler.GetErrorCode());
        // ok 为 false 但没留下错误码（不该发生）：按数据损坏处理，别报成功
        return (!ok && r == CLAIRMAP_RAR_OK) ? CLAIRMAP_RAR_DATA_ERROR : r;
      }
      if (!ok)
        return CLAIRMAP_RAR_DATA_ERROR;
    }
  }
  catch (RAR_EXIT err)
  {
    return MapExtractError(h, h->Cmd->DllError, err);
  }
  catch (const std::bad_alloc &)
  {
    return CLAIRMAP_RAR_NO_MEMORY;
  }
  catch (...)
  {
    return CLAIRMAP_RAR_INTERNAL;
  }
}

// 解出第 index 个文件条目。条目加密时按候选口令逐个试：错的候选解出的是垃圾，最后校验值不符，
// 这轮交给写回调的字节由调用方作废。候选的顺序：头部加密的压缩包在打开时已经靠某个候选解出了头部，
// 条目先用它，再按顺序试其余的；头部不加密时从第 0 个开始。
int ExtractEntry(CHandle *h, int index, int *out_password_index, uint32_t *out_flags)
{
  *out_password_index = -1;
  *out_flags = 0;
  if (index < 0 || (size_t)index >= h->Entries.size())
    return CLAIRMAP_RAR_LIMIT;
  const EntryRec &target = h->Entries[(size_t)index];
  if (target.Service || target.RedirType != FSREDIR_NONE)
    return CLAIRMAP_RAR_UNSUPPORTED; // 服务记录走 ExtractService；链接类只在清单里给类型与目标
  if (target.SplitBefore || target.SplitAfter || h->ArcVolume)
    return CLAIRMAP_RAR_UNSUPPORTED; // 分卷（D65 第 5 点）
  if (target.Dir)
    return CLAIRMAP_RAR_OK;
  if (target.UnknownUnpSize)
    return CLAIRMAP_RAR_UNSUPPORTED; // 自报长度不可信，没法向核心承诺长度

  const bool encrypted = target.Encrypted;
  const size_t n = h->NumPasswords;
  if (encrypted && n == 0)
    return CLAIRMAP_RAR_NEED_PASSWORD;
  size_t idx = (h->OpenedPassword >= 0 && (size_t)h->OpenedPassword < n) ? (size_t)h->OpenedPassword : 0;
  for (size_t tried = 0;; tried++)
  {
    h->CurrentPassword = (encrypted && tried < n) ? (int)idx : -1;
    h->PasswordRequested = false;
    h->WriteFailed = false;
    const int r = RunChain(h, index);
    if (r == CLAIRMAP_RAR_OK)
    {
      if (encrypted)
        *out_password_index = h->CurrentPassword;
      return r;
    }
    // 口令不对（有校验值）与数据损坏（没有校验值时错口令也落在这里）都换下一个候选，只要还有候选。
    if (encrypted && (r == CLAIRMAP_RAR_WRONG_PASSWORD || r == CLAIRMAP_RAR_DATA_ERROR) && tried + 1 < n)
    {
      idx = (idx + 1) % n;
      continue;
    }
    if (r == CLAIRMAP_RAR_DATA_ERROR && encrypted && h->PasswordVerified())
      *out_flags |= CLAIRMAP_RAR_FLAG_PASSWORD_VERIFIED;
    return r;
  }
}

void FillTime(clairmap_rar_time *t, const RarTime &rt)
{
  memset(t, 0, sizeof(*t));
  const byte kind = rt.GetRawKind();
  const uint64 value = rt.GetRawValue();
  t->kind = kind;
  t->value = value;
  t->nanos = rt.GetRawNs();
  // DOS 时间字为 0（或月、日为 0）是没记时间，不是 1980 年
  if (kind == RarTime::RAW_NONE)
    t->defined = 0;
  else if (kind == RarTime::RAW_DOS && (((value >> 21) & 0x0f) == 0 || ((value >> 16) & 0x1f) == 0))
    t->defined = 0;
  else
    t->defined = 1;
}

void FillEntry(CHandle *h, size_t index, clairmap_rar_entry *e)
{
  const EntryRec &r = h->Entries[index];
  memset(e, 0, sizeof(*e));
  e->name = (const uint8_t *)r.NameRaw.data();
  e->name_len = (uint32_t)r.NameRaw.size();
  if (h->Format == 15)
  {
    // RAR4：Unicode 名字段解码后的名字给 UTF-16LE（有损与否由调用方对照原始字节判断）。只在解码结果里取，
    // 不用 UnRAR 按所在平台换算过的 FileHead.FileName：成员名在两个平台上要一样。解码结果里混进 0 时在第一个 0 处截断
    // （与 UnRAR 的 TruncateAtZero 一致）。
    h->U16Buf.clear();
    for (size_t i = 0; i < r.NameDecoded.size(); i++)
    {
      uint32_t c = (uint32)r.NameDecoded[i];
      if (c == 0)
        break;
      if (sizeof(wchar_t) == 4 && c >= 0x10000 && c < 0x110000)
      {
        c -= 0x10000;
        const uint32_t hi = 0xd800 + ((c >> 10) & 0x3ff);
        const uint32_t lo = 0xdc00 + (c & 0x3ff);
        h->U16Buf.push_back((byte)hi); h->U16Buf.push_back((byte)(hi >> 8));
        h->U16Buf.push_back((byte)lo); h->U16Buf.push_back((byte)(lo >> 8));
        continue;
      }
      if (sizeof(wchar_t) == 4 && c > 0xffff)
        c = 0xfffd;
      h->U16Buf.push_back((byte)c); h->U16Buf.push_back((byte)(c >> 8));
    }
    e->name_utf16 = h->U16Buf.data();
    e->name_utf16_len = (uint32_t)h->U16Buf.size();
    e->has_unicode_name = r.HasUnicodeName ? 1 : 0;
  }
  e->sub_data = (const uint8_t *)r.SubData.data();
  e->sub_data_len = (uint32_t)r.SubData.size();
  e->size = (uint64_t)r.UnpSize;
  e->size_defined = r.UnknownUnpSize ? 0 : 1;
  e->pack_size = (uint64_t)r.PackSize;
  e->data_offset = (uint64_t)r.DataPos;
  e->dict_size = r.WinSize;
  FillTime(&e->mtime, r.mtime);
  FillTime(&e->ctime, r.ctime);
  FillTime(&e->atime, r.atime);
  e->attrib = r.FileAttr;
  e->host_os = (r.HSType == HSYS_UNIX) ? 1 : 0;
  if (r.HashType == HASH_CRC32)
  {
    e->hash_type = CLAIRMAP_RAR_HASH_CRC32;
    e->crc32 = r.Crc32;
  }
  else if (r.HashType == HASH_BLAKE2)
  {
    e->hash_type = CLAIRMAP_RAR_HASH_BLAKE2SP;
    memcpy(e->blake2sp, r.Digest, 32);
  }
  else
    e->hash_type = CLAIRMAP_RAR_HASH_NONE;
  if (r.RedirType >= FSREDIR_UNIXSYMLINK && r.RedirType <= FSREDIR_FILECOPY)
  {
    e->link_type = (uint8_t)r.RedirType; // 顺序与 enum clairmap_rar_link_type 相同
    e->link_target = (const uint8_t *)r.RedirNameRaw.data();
    e->link_target_len = (uint32_t)r.RedirNameRaw.size();
  }
  else
    e->link_type = CLAIRMAP_RAR_LINK_NONE;
  e->format = (uint8_t)h->Format;
  e->method = (uint8_t)(r.Method >= 0x30 && r.Method <= 0x35 ? r.Method - 0x30 : r.Method);
  e->algo_version = (uint8_t)(h->Format == 50 ? (r.UnpVer >= VER_PACK7 ? 1 : 0) : r.UnpVer);
  e->is_dir = r.Dir ? 1 : 0;
  e->is_encrypted = r.Encrypted ? 1 : 0;
  e->is_solid = r.Solid ? 1 : 0;
  e->is_service = r.Service ? 1 : 0;
  e->split_before = r.SplitBefore ? 1 : 0;
  e->split_after = r.SplitAfter ? 1 : 0;
}

} // namespace

extern "C" {

int clairmap_rar_open(const clairmap_rar_open_params *params, void **out_handle, int *out_password_index,
                   uint32_t *out_flags)
{
  *out_handle = NULL;
  *out_password_index = -1;
  if (out_flags)
    *out_flags = 0;
  if (!params || !params->io.reader.read || !out_handle || !out_password_index)
    return CLAIRMAP_RAR_INTERNAL;
  if (FileCallback != NULL)
    return CLAIRMAP_RAR_LIMIT; // UnRAR 的文件层是全局的：同一时刻只能打开一个压缩包
  InitCpuModel();
  CHandle *h = new (std::nothrow) CHandle();
  if (!h)
    return CLAIRMAP_RAR_NO_MEMORY;
  try
  {
    h->Reader = params->io.reader;
    h->Size = params->size;
    h->Passwords = params->io.passwords;
    h->NumPasswords = params->io.passwords ? params->io.n_passwords : 0;
    h->MemLimit = params->mem_limit;

    // 先按 max_scan 找签名（与 V5 的两个薄层同一规则）。UnRAR 自己固定扫前 4 MiB，不看调用方的要求；
    // 这里找到后把输入定位到签名处再交给它。
    uint64 marker = 0;
    const int found = clairmap_rar_find_marker(&params->io.reader, params->size, params->max_scan, &marker);
    if (found == -2)
    {
      delete h;
      return CLAIRMAP_RAR_IO_ERROR;
    }
    if (found != 0)
    {
      delete h;
      return CLAIRMAP_RAR_NOT_ARCHIVE;
    }

    int status = CLAIRMAP_RAR_INTERNAL;
    for (size_t attempt = 0;; attempt++)
    {
      int rc = h->Recreate();
      if (rc != CLAIRMAP_RAR_OK)
      {
        status = rc;
        break;
      }
      h->CurrentPassword = attempt < h->NumPasswords ? (int)attempt : -1;
      h->PasswordRequested = false;
      ErrHandler.Clean();
      h->Driver.User = h;
      h->Driver.Read = DriverRead;
      h->Driver.Size = params->size;
      h->Driver.ReadFailed = false;
      h->Driver.Bound = false;
      FileCallback = &h->Driver;
      h->DriverInstalled = true;

      bool ok = false;
      try
      {
        ok = h->Arc->Open(L"archive.rar", 0); // 名字没有意义：文件层已绑到回调
        if (ok && marker > 0)
          h->Arc->Seek((int64)marker, SEEK_SET); // 签名不在开头：定位到它，UnRAR 就当它是偏移 0
        if (ok)
          ok = h->Arc->IsArchive(true);
        if (ok && h->Arc->Format == RARFMT_FUTURE)
          ok = false;
        if (ok)
        {
          if (h->Arc->Format != RARFMT15 && h->Arc->Format != RARFMT50)
          {
            status = CLAIRMAP_RAR_UNSUPPORTED; // RAR 1.4 / 2.0 之前的格式
            break;
          }
          h->Format = h->Arc->Format == RARFMT50 ? 50 : 15;
          // IsArchive 以“容忍损坏”的方式打开，签名后面没有主头部也返回成功（只有一个签名：截断的，或别的
          // 东西里恰好嵌了这几个字节）。那不是压缩包，按数据损坏报；头部加密时走下面“换下一个候选”的同一个判断。
          status = h->Arc->MainHead.HeadSize == 0 ? CLAIRMAP_RAR_DATA_ERROR : h->ReadHeaders();
          if (status == CLAIRMAP_RAR_OK && h->PasswordRequested)
          {
            // 头部是靠这个候选解开的：条目先试它，再试其余的
            *out_password_index = h->CurrentPassword;
            h->OpenedPassword = h->CurrentPassword;
          }
          // 头部加密但没有口令校验值：口令不对时 UnRAR 不会抛“口令错误”，只是解出一串坏头部（这里表现为
          // 头部链断了）。还有候选就换下一个再试；都试完仍是数据损坏——与“口令对、头部坏”分不开，如实报。
          if (status == CLAIRMAP_RAR_DATA_ERROR && h->Arc->Encrypted != 0 && attempt + 1 < h->NumPasswords)
            continue;
          break;
        }
      }
      catch (RAR_EXIT) // UnRAR 在错误处理里 throw；口令问题在 DllError / 错误码里
      {
      }
      if (h->Arc->Format == RARFMT_FUTURE)
      {
        status = CLAIRMAP_RAR_UNSUPPORTED;
        break;
      }
      status = ClassifyOpenFailure(h, attempt);
      if (status != -1)
        break;
    }
    if (status != CLAIRMAP_RAR_OK)
    {
      // 头部是加密的而打开失败：多半是口令不对，让调用方按等口令处理
      if (out_flags && h->Arc != NULL && h->Arc->Encrypted != 0)
        *out_flags |= CLAIRMAP_RAR_FLAG_HEADER_ENCRYPTED;
      delete h;
      return status;
    }
    *out_handle = h;
    return CLAIRMAP_RAR_OK;
  }
  catch (const std::bad_alloc &)
  {
    delete h;
    return CLAIRMAP_RAR_NO_MEMORY;
  }
  catch (...)
  {
    delete h;
    return CLAIRMAP_RAR_INTERNAL;
  }
}

void clairmap_rar_close(void *handle)
{
  try { delete (CHandle *)handle; } catch (...) {}
}

int clairmap_rar_count(void *handle)
{
  if (!handle)
    return 0;
  CHandle *h = (CHandle *)handle;
  if (FileCallback != &h->Driver)
    return 0; // 别的句柄后来打开了：全局文件层不是我们的了
  return (int)h->Entries.size();
}

int clairmap_rar_entry_info(void *handle, int index, clairmap_rar_entry *out)
{
  if (!handle || !out)
    return CLAIRMAP_RAR_INTERNAL;
  memset(out, 0, sizeof(*out));
  CHandle *h = (CHandle *)handle;
  if (FileCallback != &h->Driver)
    return CLAIRMAP_RAR_LIMIT;
  if (index < 0 || (size_t)index >= h->Entries.size())
    return CLAIRMAP_RAR_LIMIT;
  try
  {
    FillEntry(h, (size_t)index, out);
    return CLAIRMAP_RAR_OK;
  }
  catch (const std::bad_alloc &) { return CLAIRMAP_RAR_NO_MEMORY; }
  catch (...) { return CLAIRMAP_RAR_INTERNAL; }
}

// 每次调用都把读回调与候选口令换成这一次交来的（它们只在调用的时长里有效）
bool BindIo(CHandle *h, const clairmap_rar_io *io)
{
  if (!io || !io->reader.read)
    return false;
  h->Reader = io->reader;
  h->Passwords = io->passwords;
  h->NumPasswords = io->passwords ? io->n_passwords : 0;
  return true;
}

int clairmap_rar_extract(void *handle, const clairmap_rar_io *io, int index, const clairmap_rar_writer *writer,
                      int *out_password_index, uint32_t *out_flags)
{
  if (!handle || !writer || !writer->write || !out_password_index || !out_flags)
    return CLAIRMAP_RAR_INTERNAL;
  *out_password_index = -1;
  *out_flags = 0;
  CHandle *h = (CHandle *)handle;
  if (FileCallback != &h->Driver)
    return CLAIRMAP_RAR_LIMIT;
  if (!BindIo(h, io))
    return CLAIRMAP_RAR_INTERNAL;
  try
  {
    h->WriterParam = writer;
    return ExtractEntry(h, index, out_password_index, out_flags);
  }
  catch (...) { return CLAIRMAP_RAR_INTERNAL; }
}

int clairmap_rar_extract_service(void *handle, const clairmap_rar_io *io, int index, const clairmap_rar_writer *writer,
                              int *out_password_index)
{
  if (!handle || !writer || !writer->write || !out_password_index)
    return CLAIRMAP_RAR_INTERNAL;
  *out_password_index = -1;
  CHandle *h = (CHandle *)handle;
  if (FileCallback != &h->Driver)
    return CLAIRMAP_RAR_LIMIT;
  if (!BindIo(h, io))
    return CLAIRMAP_RAR_INTERNAL;
  if (index < 0 || (size_t)index >= h->Entries.size())
    return CLAIRMAP_RAR_LIMIT;
  const EntryRec &e = h->Entries[(size_t)index];
  if (!e.Service || e.SplitBefore || e.SplitAfter || h->ArcVolume)
    return CLAIRMAP_RAR_UNSUPPORTED;
  const size_t n = h->NumPasswords;
  if (e.Encrypted && n == 0)
    return CLAIRMAP_RAR_NEED_PASSWORD;
  // 候选的顺序同 ExtractEntry
  size_t idx = (h->OpenedPassword >= 0 && (size_t)h->OpenedPassword < n) ? (size_t)h->OpenedPassword : 0;
  for (size_t tried = 0;; tried++)
  {
    int r = CLAIRMAP_RAR_INTERNAL;
    try
    {
      ErrHandler.Clean();
      h->Cmd->DllError = ERAR_SUCCESS;
      if (e.Encrypted && !SetCmdPassword(h, (tried < n) ? (int)idx : -1))
        return CLAIRMAP_RAR_NEED_PASSWORD;
      h->Arc->Seek(e.HeaderPos, SEEK_SET);
      if (h->Arc->ReadHeader() == 0 || h->Arc->GetHeaderType() != HEAD_SERVICE)
        return CLAIRMAP_RAR_DATA_ERROR;
      h->Cmd->DllOpMode = RAR_EXTRACT;
      h->Cmd->Test = false;
      h->AcceptData = true;
      h->Writer = writer;
      h->WriteFailed = false;
      // UnRAR 要求给一个目标文件（哪怕只是空输出）；回调模式下 Create 不碰系统调用。
      File Tmp;
      if (!Tmp.Create(L"clairmap-service"))
        return CLAIRMAP_RAR_UNSUPPORTED;
      const bool ok = h->Arc->ReadSubData(NULL, &Tmp, false);
      Tmp.Close();
      h->AcceptData = false;
      h->Writer = NULL;
      r = ok ? CLAIRMAP_RAR_OK : CLAIRMAP_RAR_DATA_ERROR;
      if (h->WriteFailed)
        r = CLAIRMAP_RAR_WRITE_ERROR;
      else if (h->Driver.ReadFailed)
        r = CLAIRMAP_RAR_IO_ERROR;
      else if (!ok && h->Cmd->DllError == ERAR_NO_MEMORY)
        r = CLAIRMAP_RAR_NO_MEMORY;
    }
    catch (RAR_EXIT err)
    {
      h->AcceptData = false;
      h->Writer = NULL;
      r = MapExtractError(h, h->Cmd->DllError, err);
    }
    catch (...)
    {
      h->AcceptData = false;
      h->Writer = NULL;
      r = CLAIRMAP_RAR_INTERNAL;
    }
    if (r == CLAIRMAP_RAR_OK)
    {
      if (e.Encrypted)
        *out_password_index = (int)idx;
      return r;
    }
    // 没有校验值的服务记录，口令不对也表现为数据损坏：还有候选就换下一个
    if (e.Encrypted && (r == CLAIRMAP_RAR_WRONG_PASSWORD || r == CLAIRMAP_RAR_DATA_ERROR) && tried + 1 < n)
    {
      idx = (idx + 1) % n;
      continue;
    }
    return r;
  }
}

int clairmap_rar_archive_info(void *handle, int *header_encrypted, int *solid, int *is_volume, int *format)
{
  if (!handle)
    return CLAIRMAP_RAR_INTERNAL;
  CHandle *h = (CHandle *)handle;
  if (header_encrypted) *header_encrypted = h->HeaderEncrypted ? 1 : 0;
  if (solid) *solid = h->ArcSolid ? 1 : 0;
  if (is_volume) *is_volume = h->ArcVolume ? 1 : 0;
  if (format) *format = h->Format;
  return CLAIRMAP_RAR_OK;
}

const char *clairmap_rar_backend_name(void)
{
  return "UnRAR 7.3.2";
}

} // extern "C"
