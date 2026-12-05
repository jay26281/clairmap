/* rar.h —— clairmap-worker 调 UnRAR 的 C ABI 薄层（ADR-0036 D65 第 4 点）。
 *
 * 约定：
 *  - 不读文件、不写文件、不碰网络、不读环境变量、不打印：输入只经读回调按（偏移，长度）取字节，
 *    解出的数据只经写回调流式交回；
 *  - 名称给头部里的原始字节（名称编码的识别由 Rust 侧按 D64 做）；
 *  - 时间给头部里记录的原始值（DOS 时间字 / Unix 秒 / FILETIME），换算在 Rust 侧按 UTC 做；
 *  - 薄层内部不 panic、不吞下失败：所有异常都在边界上吃掉并转成结果码；
 *  - UnRAR 的文件层是进程全局的：同一时刻只能打开一个压缩包（第二个 open 返回 LIMIT）；
 *  - 句柄不是线程安全的：一个句柄同一时刻只由一个线程用；读回调与候选口令只在一次调用的时长里有效
 *    （每次调用都经 clairmap_rar_io 交来，句柄不保留它们）。
 *
 * UnRAR 源码不得用来开发 RAR（WinRAR）兼容的压缩器（unRAR 许可第 2 条）。 */
#ifndef CLAIRMAP_RAR_H
#define CLAIRMAP_RAR_H

#include <stddef.h>
#include <stdint.h>
#include <string.h>

#ifdef __cplusplus
extern "C" {
#endif

/* 结果码 */
enum clairmap_rar_status {
  CLAIRMAP_RAR_OK = 0,             /* 成功 */
  CLAIRMAP_RAR_NEED_PASSWORD = 1,  /* 已加密但没有给口令 */
  CLAIRMAP_RAR_WRONG_PASSWORD = 2, /* 候选口令被压缩包明确拒绝（有口令校验值） */
  CLAIRMAP_RAR_DATA_ERROR = 3,     /* 数据损坏：解压出错或校验值不符。没有口令校验值时，口令不对也落在这里 */
  CLAIRMAP_RAR_UNSUPPORTED = 4,    /* 不支持的特性：算法版本、分卷、不支持的链接类型等 */
  CLAIRMAP_RAR_NOT_ARCHIVE = 5,    /* 不是 RAR（或在允许的扫描范围内没找到签名） */
  CLAIRMAP_RAR_IO_ERROR = 6,       /* 读回调失败 */
  CLAIRMAP_RAR_WRITE_ERROR = 7,    /* 写回调要求中止 */
  CLAIRMAP_RAR_NO_MEMORY = 8,      /* 分配失败，或压缩成员的字典超过内存上限 */
  CLAIRMAP_RAR_INTERNAL = 9,       /* 薄层内部错误 */
  CLAIRMAP_RAR_LIMIT = 10          /* 超过薄层自己的上限（条目数等），或已有别的压缩包打开着 */
};

/* clairmap_rar_open 的 out_flags */
#define CLAIRMAP_RAR_FLAG_HEADER_ENCRYPTED 0x2u /* 头部是加密的：随后以 DATA_ERROR 失败时，多半是口令不对 */

/* clairmap_rar_extract 的 out_flags */
#define CLAIRMAP_RAR_FLAG_PASSWORD_VERIFIED 0x1u /* 口令已被校验值确认：随后的 DATA_ERROR 不再是口令问题 */

/* 读回调：从输入的 offset 处取至多 len 字节到 buf，*out_read 是实际取到的字节数（可小于 len，表示到末尾）。
 * 返回 0 成功，非 0 表示读失败。 */
typedef int (*clairmap_rar_read_fn)(void *user, uint64_t offset, uint8_t *buf, size_t len, size_t *out_read);

/* 写回调：交给调用方一段解出的字节。返回 0 成功；非 0 表示调用方中止，解出以 WRITE_ERROR 结束。 */
typedef int (*clairmap_rar_write_fn)(void *user, const uint8_t *buf, size_t len);

typedef struct clairmap_rar_reader {
  void *user;
  clairmap_rar_read_fn read;
} clairmap_rar_reader;

typedef struct clairmap_rar_writer {
  void *user;
  clairmap_rar_write_fn write;
} clairmap_rar_writer;

/* 候选口令：UTF-8 字节（task.passwords 的形态） */
typedef struct clairmap_rar_password {
  const uint8_t *data;
  size_t len;
} clairmap_rar_password;

/* 输入与候选口令：每次调用都交来，只在这一次调用的时长里有效 */
typedef struct clairmap_rar_io {
  clairmap_rar_reader reader;
  const clairmap_rar_password *passwords;
  size_t n_passwords;
} clairmap_rar_io;

typedef struct clairmap_rar_open_params {
  clairmap_rar_io io;
  uint64_t size;      /* 输入总长度 */
  uint64_t max_scan;  /* 自解压包里找签名的最长扫描范围（字节），0 表示只认开头 */
  uint64_t mem_limit; /* 解压内存上限（字节）：压缩成员的字典超过它就拒绝解出（NO_MEMORY）。0 表示 1 GiB */
} clairmap_rar_open_params;

/* 头部里记录的时间的原始形态 */
enum clairmap_rar_time_kind {
  CLAIRMAP_RAR_TIME_NONE = 0,
  CLAIRMAP_RAR_TIME_DOS = 1,  /* RAR 2.x–4.x：DOS 时间字 */
  CLAIRMAP_RAR_TIME_UNIX = 2, /* RAR5：Unix 秒（32 位） */
  CLAIRMAP_RAR_TIME_WIN = 3   /* RAR5：Windows FILETIME */
};

typedef struct clairmap_rar_time {
  uint64_t value;  /* 按 kind：DOS 时间字 / Unix 秒 / FILETIME */
  uint32_t nanos;  /* 记录里另加的纳秒（RAR4 的 EXTTIME、RAR5 的 UNIX_NS） */
  uint8_t kind;    /* enum clairmap_rar_time_kind */
  uint8_t defined; /* 头部记录了它 */
  uint16_t reserved;
} clairmap_rar_time; /* 16 字节 */

/* 链接类型 */
enum clairmap_rar_link_type {
  CLAIRMAP_RAR_LINK_NONE = 0,
  CLAIRMAP_RAR_LINK_UNIX_SYMLINK = 1,
  CLAIRMAP_RAR_LINK_WIN_SYMLINK = 2,
  CLAIRMAP_RAR_LINK_JUNCTION = 3,
  CLAIRMAP_RAR_LINK_HARDLINK = 4,
  CLAIRMAP_RAR_LINK_FILE_COPY = 5
};

/* 校验值类型 */
enum clairmap_rar_hash_type {
  CLAIRMAP_RAR_HASH_NONE = 0,
  CLAIRMAP_RAR_HASH_CRC32 = 1,
  CLAIRMAP_RAR_HASH_BLAKE2SP = 2
};

/* 一个条目。指针成员归句柄所有，下一次调用本接口之前有效（调用方马上拷走）。 */
typedef struct clairmap_rar_entry {
  const uint8_t *name;        /* 名称的原始字节：RAR5 是 UTF-8；RAR4 是本地代码页 */
  uint32_t name_len;
  uint32_t link_target_len;
  const uint8_t *name_utf16;  /* RAR4：Unicode 名字段解码后的 UTF-16LE 名称（与平台无关，分隔符照压缩包里存的）；RAR5 为空 */
  uint32_t name_utf16_len;
  uint32_t attrib;            /* host_os 为 Windows 时是 Windows 属性，为 Unix 时是 POSIX mode */
  const uint8_t *link_target; /* 链接目标的原始字节（UTF-8），link_type 为 NONE 时为空 */
  const uint8_t *sub_data;    /* 服务记录的附带数据：NTFS 流（STM）的流名（RAR5 为 UTF-8，RAR4 为 UTF-16LE） */
  uint32_t sub_data_len;
  uint32_t crc32;             /* hash_type 为 CRC32 时的 CRC；无校验值为 0 */
  uint64_t size;              /* 解压后长度（size_defined 为 0 时无意义） */
  uint64_t pack_size;         /* 压缩后长度 */
  uint64_t data_offset;       /* 压缩数据在输入里的偏移（自解压时相对签名处） */
  uint64_t dict_size;         /* 头部声明的字典大小 */
  clairmap_rar_time mtime;
  clairmap_rar_time ctime;
  clairmap_rar_time atime;
  uint8_t blake2sp[32];       /* hash_type 为 BLAKE2SP 时的摘要 */
  uint8_t has_unicode_name;   /* RAR4 且头部带 Unicode 名字段并解出了名字 */
  uint8_t format;             /* 15：RAR 1.5–4.x；50：RAR5 及以后 */
  uint8_t method;             /* 压缩方法 0–5，0 为只存储 */
  uint8_t algo_version;       /* RAR4 为 UnpVer（如 20、29），RAR5 为 0（5.0）或 1（7.x） */
  uint8_t host_os;            /* 0 Windows，1 Unix */
  uint8_t hash_type;          /* enum clairmap_rar_hash_type */
  uint8_t link_type;          /* enum clairmap_rar_link_type */
  uint8_t is_dir;
  uint8_t is_encrypted;
  uint8_t is_solid;
  uint8_t is_service;         /* 服务记录（NTFS 流 STM、ACL、注释 CMT 等） */
  uint8_t split_before;       /* 从上一卷续来的部分 */
  uint8_t split_after;        /* 在下一卷继续 */
  uint8_t size_defined;       /* 自报长度可信（RAR4 的“长度未知”标志未置） */
  uint8_t reserved[6];
} clairmap_rar_entry; /* 192 字节 */

/* 布局固定：Rust 侧有同样的断言 */
#ifdef __cplusplus
#define CLAIRMAP_RAR_STATIC_ASSERT(cond, msg) static_assert(cond, msg)
#else
#define CLAIRMAP_RAR_STATIC_ASSERT(cond, msg) _Static_assert(cond, msg)
#endif
CLAIRMAP_RAR_STATIC_ASSERT(sizeof(clairmap_rar_entry) == 192, "clairmap_rar_entry 的大小变了");
CLAIRMAP_RAR_STATIC_ASSERT(sizeof(clairmap_rar_open_params) == 56, "clairmap_rar_open_params 的大小变了");
CLAIRMAP_RAR_STATIC_ASSERT(sizeof(clairmap_rar_io) == 32, "clairmap_rar_io 的大小变了");
CLAIRMAP_RAR_STATIC_ASSERT(sizeof(clairmap_rar_time) == 16, "clairmap_rar_time 的大小变了");

/* 在输入开头找 RAR 签名（RAR 1.5–4.x 的 7 字节签名、RAR5 的 8 字节签名）：
 *  - max_scan 为 0：只认偏移 0；
 *  - 否则签名的起始偏移不能超过 max_scan，且只读前 max_scan + 8 字节。
 * 返回 0：找到，*out_offset 是签名在输入里的偏移；-1：没找到；-2：读回调失败。
 * 只用栈上的 16 KiB 缓冲，不分配内存。 */
static inline int clairmap_rar_find_marker(const clairmap_rar_reader *reader, uint64_t size, uint64_t max_scan,
                                        uint64_t *out_offset)
{
  static const uint8_t kPrefix[6] = { 'R', 'a', 'r', '!', 0x1a, 0x07 };
  uint8_t buf[0x4000 + 8];
  const uint64_t limit = (max_scan == 0 || size == 0) ? 0 : (max_scan < size - 1 ? max_scan : size - 1);
  const uint64_t end = limit + 8 < size ? limit + 8 : size; /* 起点不超过 limit、签名最长 8 字节：读到这里为止 */
  uint64_t pos = 0;   /* buf[0] 在输入里的偏移 */
  size_t have = 0;
  for (;;)
  {
    const uint64_t left = pos + have < end ? end - (pos + have) : 0;
    size_t want = left < sizeof(buf) - have ? (size_t)left : sizeof(buf) - have;
    size_t done = 0;
    if (want != 0 && reader->read(reader->user, pos + have, buf + have, want, &done) != 0)
      return -2;
    if (done > want)
      done = want;
    have += done;
    for (size_t i = 0; i + 7 <= have && pos + i <= limit; i++)
    {
      if (buf[i] != 'R' || memcmp(buf + i, kPrefix, 6) != 0)
        continue;
      if (buf[i + 6] == 0 || (buf[i + 6] == 1 && i + 8 <= have && buf[i + 7] == 0))
      {
        *out_offset = pos + i;
        return 0;
      }
    }
    if (done == 0 || pos + have >= end)
      return -1;
    {
      const size_t keep = have < 7 ? have : 7; /* 签名可能跨块：留 7 字节重叠 */
      memmove(buf, buf + have - keep, keep);
      pos += have - keep;
      have = keep;
    }
  }
}

/* 打开并读全部头部。头部也加密时按候选口令逐个试：成功则 *out_password_index 是所用下标，
 * 都被拒绝返回 WRONG_PASSWORD，没给口令返回 NEED_PASSWORD。头部不加密时 *out_password_index 为 -1。
 * *out_flags 可为空；非空时带 CLAIRMAP_RAR_FLAG_HEADER_ENCRYPTED 表示认出了加密的头部。 */
int clairmap_rar_open(const clairmap_rar_open_params *params, void **out_handle, int *out_password_index,
                   uint32_t *out_flags);
void clairmap_rar_close(void *handle);

/* 条目数 */
int clairmap_rar_count(void *handle);
/* 读第 index 个条目的信息（index 从 0 起） */
int clairmap_rar_entry_info(void *handle, int index, clairmap_rar_entry *out);

/* 解出第 index 个文件条目到写回调（流式）。条目加密时按候选口令逐个试，*out_password_index 是最终所用的下标
 * （未用口令或失败时为 -1）。固实压缩包里解第 N 个条目要先把同组前面的条目解一遍。
 * 返回 DATA_ERROR 时 *out_flags 带不带 PASSWORD_VERIFIED 区分“口令对但数据坏”与“可能只是口令不对”；
 * 写回调要求中止时返回 WRITE_ERROR，之前交给它的字节一律作废。 */
int clairmap_rar_extract(void *handle, const clairmap_rar_io *io, int index, const clairmap_rar_writer *writer,
                      int *out_password_index, uint32_t *out_flags);

/* 解出第 index 个服务记录的数据（压缩包注释 CMT、NTFS 流 STM 等）到写回调。 */
int clairmap_rar_extract_service(void *handle, const clairmap_rar_io *io, int index, const clairmap_rar_writer *writer,
                              int *out_password_index);

/* 压缩包一级的信息：头部是否加密、是否固实、是否分卷、格式（15 或 50） */
int clairmap_rar_archive_info(void *handle, int *header_encrypted, int *solid, int *is_volume, int *format);

/* 薄层的名字与 UnRAR 的版本 */
const char *clairmap_rar_backend_name(void);

#ifdef __cplusplus
}
#endif

#endif
