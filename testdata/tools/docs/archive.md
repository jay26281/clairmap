## fmtkit.archive —— 压缩包（zip / 嵌套 zip / GBK 名 zip / ZipCrypto / tar 系列 / gz / bz2 / xz / 7z）

> 约定对齐说明（本次合并后补充）：本文档写于对齐 testdata/README.md 之前。测试标记、manifest 字段、特征 / 风险 / 实体代码以 `testdata/tools/README.md` 第 2 节和 `fmtkit/conventions.py` 为准；文中 `ManifestBuilder`、大写旧代码（如 `PASSWORD`、`ARCHIVE`）、`password=` / `title=` / `notes=` 等写法仍可用，由兼容层 `ManifestBuilder` 自动映射成新代码，新脚本请用 `Manifest` 与小写代码。注意：加密文件的口令不再写进 manifest，必须作为 credential 埋设在语料的另一个文件里（validate 用全部 credential 值作候选口令）。

```python
from fmtkit import archive as A
```

zip 结构完全自己写（本地文件头、中央目录、EOCD），不用 `zipfile` 写入：`zipfile` 会对非 ASCII 名强制设置 UTF-8 标志位 0x800，
也不能写 ZipCrypto。所有时间来自 `dt`，属性固定，ZipCrypto 头部随机字节来自 `rng`，因此同样输入逐字节一致。

> deflate 结果取决于 zlib 实现：同一台机器、同一个 Python 上重复运行完全一致；换 Python 发行版（自带 zlib / zlib-ng 不同）时
> 压缩后的字节可能不同，但解压内容、文件名、时间、CRC 都相同。不需要压缩时可用 `compress=False`（STORED）。

### 条目

所有打包函数的 `entries` 都接受：`A.entry(...)` 返回的 dict、`(name, data)`、`(name, data, {选项})`。

```python
entry(name, data=b"", *, compress=True, dt=None, comment=None, encrypt=None, mode=None) -> dict
```

- `name` 用 `/` 分隔，以 `/` 结尾表示目录；`data` 可为 bytes、str（UTF-8 编码）或 `Artifact`（其 `texts` 并入压缩包 `texts`，用于嵌套其他格式）。
- `compress` zip 中 deflate / 存储；`dt` 条目时间；`comment` zip 条目注释；`encrypt=False` 让该条目在加密包中保持明文；`mode` tar 权限位。

### zip_archive(...)

```python
zip_archive(entries, *, dt=None, comment=None, name_encoding="utf-8", password=None,
            password_encoding="utf-8", rng=None, data_descriptor=False, compresslevel=6,
            unicode_extra=False, made_by="dos", marker_comment=True, path=None) -> Artifact
```

| 参数 | 说明 |
|---|---|
| `dt` | 条目默认时间（DOS 时间，2 秒精度，1980 年前截为 1980） |
| `comment` | 包注释（EOCD），未给且 `marker_comment=True` 时写 `TEST_MARKER_LINE` |
| `name_encoding` | `utf-8`（非 ASCII 名设 0x800）或 `cp936`/`gbk`/`gb18030`（不设 0x800） |
| `password` / `rng` | 给出口令即 ZipCrypto 加密；`rng` 提供每个条目 11 字节随机头（不给时由条目内容哈希派生，仍确定） |
| `data_descriptor` | 设通用标志 bit3：本地头 CRC/大小为 0，数据后写 `PK\x07\x08` 描述符；ZipCrypto 校验字节随之改为 DOS 时间高字节 |
| `compresslevel` | deflate 级别；通用标志 bit1/bit2 同步设置（与 Info-ZIP 一致） |
| `unicode_extra` | 非 UTF-8 名时附加 Info-ZIP Unicode Path 扩展域 0x7075（UTF-8 名 + 原名 CRC） |
| `made_by` | `"dos"`（外部属性为 DOS 属性 0x20/0x10）或 `"unix"`（外部属性高 16 位为 st_mode） |

返回 `Artifact(ext="zip")`：`texts` 含条目名（全路径与文件名）、条目注释、包注释、文本类条目内容；`meta["entries"]` 为每个条目的 flags/method/crc/大小/是否加密。

### gbk_zip / encrypted_zip / nested_zip

```python
gbk_zip(entries, *, encoding="cp936", **kw) -> Artifact
encrypted_zip(entries, *, password, rng=None, **kw) -> Artifact
nested_zip(entries, *, depth=2, names=None, outer_entries=(), dt=None, **kw) -> Artifact
```

- **GBK 名 zip**：文件名与条目注释按 cp936 字节写入、不设 0x800、made-by = MS-DOS。中文 Windows 资源管理器与 7-Zip 按 OEM 代码页 936
  正确显示；非中文区域设置会显示乱码（这正是该类样本要测试的）。`unicode_extra=True` 可额外附加 0x7075 扩展域。
- **ZipCrypto**（PKWARE 传统加密，APPNOTE 6.1）：密钥 0x12345678/0x23456789/0x34567890，按口令字节做 CRC32 / 乘 134775813 的密钥更新；
  每个条目前加 12 字节加密头（11 字节来自 `rng` + 1 字节校验：CRC 高字节，bit3 时为 DOS 时间高字节）；压缩后再加密，压缩大小含 12 字节头。
  Python `zipfile` 的 `pwd=`、unzip、7-Zip、Windows 资源管理器都能解开。**请把口令写进 manifest 的 `password` 字段**（validate 会用它解压）。建议只用 ASCII 口令（各工具对非 ASCII 口令的编码不一致）。
- **嵌套 zip**：最内层装 `entries`，每层外再包一层 zip；`names` 为由内向外每层的条目名（长度 depth-1），`outer_entries` 加在最外层。
  也可以直接把一个 zip 的 `Artifact` 当作另一个 zip 的条目数据，任意组合（zip 里放 tar.gz、eml、docx …）。

```python
import random
rng = random.Random(42)
A.zip_archive([A.entry("说明.txt", "TEST SAMPLE - FICTIONAL DATA ..."), A.entry("config/"),
               A.entry("config/db.ini", "password = Erp!Db2024", comment="生产库配置")],
              comment="项目交付包", path="out/bundle.zip")
A.gbk_zip([("员工花名册/通讯录.txt", "赵六,13900139000".encode("gb18030"))], path="out/gbk.zip")
A.encrypted_zip([("vpn/账号.txt", "口令 Vpn#Zip2024")], password="Zip#Pass2024", rng=rng, path="out/enc.zip")
A.nested_zip([("api_key.txt", "sk_test_...")], depth=3, names=["level2.zip", "level1.zip"], path="out/nested.zip")
```

### tar_archive / tar_gz

```python
tar_archive(entries, *, dt=None, compression=None, fmt="pax", uid=0, gid=0, uname="", gname="",
            level=9, gzip_filename=None, gzip_mtime=None, ext=None, path=None) -> Artifact
tar_gz(entries, *, ext="tar.gz", **kw) -> Artifact      # ext="tgz" 得到 .tgz
```

- 用 `tarfile` 写：mtime 为整数秒（取 `dt`，naive 按 +08:00），uid/gid/uname/gname 固定，权限默认文件 0644、目录 0755；
  `fmt="pax"` 时非 ASCII 名写 PAX `path` 记录（UTF-8），PAX 头里不会出现 atime/ctime。也可 `fmt="gnu"` / `"ustar"`。
- `compression`：`None` / `"gz"` / `"bz2"` / `"xz"`（得到 tar / tar.gz / tar.bz2 / tar.xz）。gzip 头 MTIME 取 `dt`（或 `gzip_mtime`），默认不写 FNAME，`gzip_filename` 可写固定文件名。

### 单文件压缩

```python
gzip_file(data, *, filename=None, dt=None, mtime=None, level=9, os_byte=255, path=None) -> Artifact  # .gz
bz2_file(data, *, level=9, path=None) -> Artifact                                                   # .bz2
xz_file(data, *, preset=6, check=lzma.CHECK_CRC64, path=None) -> Artifact                           # .xz
gzip_bytes(data, *, mtime=0, filename=None, level=9, os_byte=255) -> bytes                         # 底层 gzip 编码
```

gzip 头手工写：MTIME 固定（`dt` 的时间戳，或 `mtime=0` 表示无时间）、FNAME 可选（Latin-1，建议 ASCII）、XFL 按级别、OS 字段固定（默认 255）。bz2 / xz 格式本身不含时间与文件名。

### seven_zip(...)（需要 bsdtar）

```python
seven_zip(entries, *, dt=None, compression=None, level=None, tar_exe=None, timeout=120,
          verify=True, path=None) -> Artifact
find_bsdtar(tar_exe=None) -> str        # 不可用时抛 ToolUnavailable
```

- 查找顺序：`tar_exe` → Windows 的 `%SystemRoot%\System32\tar.exe` → PATH 中的 `bsdtar` → PATH 中的 `tar`。每个候选先看 `--version` 是否含
  bsdtar/libarchive，再**实际打包一个小 7z 并核对签名** `37 7A BC AF 27 1C`；结果缓存。都不可用时抛 `archive.ToolUnavailable`（消息列出每个候选的失败原因）。
- 做法：先在临时目录写一个确定性的 PAX tar（`in.tar`），再执行
  `bsdtar --format 7zip [--options 7zip:compression=X,7zip:compression-level=N] -cf out.7z @in.tar`（工作目录为临时目录，参数只用相对路径）。
  `@archive` 语法让 bsdtar 从 tar 读条目，**完全不读文件系统的 mtime/atime/ctime/属主**，所以不受临时文件时间影响。
  `verify=True` 时检查签名并用 `bsdtar -tf` 核对条目数。
- `compression=None` 用 bsdtar 默认（链接了 liblzma 时为 lzma1，否则 bzip2 → deflate → copy）。Windows 自带 tar.exe（bsdtar 3.5.2，
  `zlib/1.2.5.f-ipp bz2lib/1.0.6`，未链接 liblzma）默认应为 bzip2，指定 `lzma1/lzma2` 很可能报错（会抛 `RuntimeError` 并附 bsdtar 的错误输出）。
  可选值：`copy` / `deflate` / `bzip2` / `lzma1` / `lzma2` / `ppmd`。
- **7z 的确定性取决于 bsdtar/libarchive 版本及其压缩库**：同一台机器重复运行一致；不同版本的 tar.exe 可能产生不同字节（内容相同）。
  bsdtar 写 7z 不支持加密，所以不提供加密 7z。

### 读取（核验用）

- `sniff(data)`：按魔数判断 `zip` / `gz` / `bz2` / `xz` / `7z` / `tar`。
- `iter_members(data, *, password=None, name="")`：读出一层成员 `(名, 字节)`；zip 的非 UTF-8 名按 utf-8 → cp936 还原；加密 zip 用 `zipfile` 的 `pwd=`；7z 需要 bsdtar。
- `extract_texts(data, *, password=None, name="", max_depth=8)`：递归解开（含嵌套），返回成员名与文本内容；eml/mht 成员用 `mail.parse_texts` 解析。
  **validate 解压核验时可直接调用**。
- `ZipCrypto(password).encrypt(...)/decrypt(...)`、`unix_time(dt)`。

### 与附录 B 的对应

| 附录 B 格式 | 函数 | 状态 |
|---|---|---|
| zip（存储/压缩、条目注释、包注释） | `zip_archive` | 完整支持 |
| 嵌套 zip | `nested_zip` / 条目数据传 Artifact | 完整支持 |
| GBK 文件名 zip | `gbk_zip` | 完整支持 |
| 加密 zip（ZipCrypto） | `encrypted_zip` | 完整支持 |
| 加密 zip（WinZip AES-256，AE-1/AE-2） | — | 未实现（可在 aes.ctr 基础上补；需 HMAC-SHA1 + PBKDF2，标准库有） |
| tar / tar.gz / tgz / tar.bz2 / tar.xz | `tar_archive` / `tar_gz` | 完整支持 |
| gz / bz2 / xz 单文件 | `gzip_file` / `bz2_file` / `xz_file` | 完整支持 |
| 7z | `seven_zip_py` / `seven_zip` | 部分支持：不支持加密；Windows 上经 7-Zip 26.06 实测（Windows 自带 tar.exe 解不了 LZMA / LZMA2） |
| rar | `rar_store` | 部分支持：RAR 5.0 只用存储方式（不压缩、不加密）；独立读取器 `extract.rar5_store_members`；Windows 上经 7-Zip 26.06 实测 |

### 验证（`python3 -m fmtkit._selftest.archive_check`）

- 独立 zip 解析器（EOCD → 中央目录 → 本地头）：本地头与中央目录字段一致、独立 zlib 解压后 CRC32/大小正确；ZipCrypto 用另一份基于 `zlib.crc32` 的独立实现解密并核对校验字节；
  `zipfile.testzip()` + `pwd=` 读出全部条目；`unzip -t`、`unzip -P` 通过。
- GBK 名 zip：所有条目 flag 无 0x800、made-by 主机 0、名称字节与 `cp936` 编码逐字节相同且不是 UTF-8；`LC_ALL=C.UTF-8 unzip -O cp936 -l` 正确显示中文名与条目注释。
- tar/tgz：tarfile 读回，mtime/uid/gid/uname/gname 固定、PAX 头只含 path；GNU `tar -tvf` 通过；gzip 头 MTIME = dt、tgz 的 FNAME = `config_backup.tar`、tar.gz 无 FNAME（`gzip -lvN` 显示 May 20 09:30）。
- gz/bz2/xz：标准库与 `gzip -dc` / `bzip2 -dc` / `xz -dc` 结果一致，xz 校验为 CRC64。
- 额外：bit3 数据描述符 + ZipCrypto、unix made-by、0x7075 扩展域（`zipfile` 能识别）。
- 7z：用“假 bsdtar”脚本验证命令行（`--version` 探测 → 试打包 → 正式打包 → `-tf` 核对）、独立临时工作目录、中间 tar 的条目顺序/mtime/uid/无 atime；GNU tar 与不存在路径都抛 `ToolUnavailable`。
- `extract_texts` 递归解开每个样本后都能找到全部埋设值与测试标记；同一种子两次生成逐字节一致。

### 需要在 Windows 上复测

- 7z：`C:\Windows\System32\tar.exe` 实际生成、`tar -tf` 列出、7-Zip 打开；默认压缩方法与两次运行一致性。
- GBK 名 zip：资源管理器与 7-Zip 显示中文名；ZipCrypto 包在资源管理器 / 7-Zip 中用口令解压。
