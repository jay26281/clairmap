## fmtkit.kdbx —— KeePass 2.x 口令库（KDBX 3.1）

> 约定对齐说明（本次合并后补充）：本文档写于对齐 testdata/README.md 之前。测试标记、manifest 字段、特征 / 风险 / 实体代码以 `testdata/tools/README.md` 第 2 节和 `fmtkit/conventions.py` 为准；文中 `ManifestBuilder`、大写旧代码（如 `PASSWORD`、`ARCHIVE`）、`password=` / `title=` / `notes=` 等写法仍可用，由兼容层 `ManifestBuilder` 自动映射成新代码，新脚本请用 `Manifest` 与小写代码。注意：加密文件的口令不再写进 manifest，必须作为 credential 埋设在语料的另一个文件里（validate 用全部 credential 值作候选口令）。

```python
from fmtkit import kdbx as K
```

### kdbx(...)

```python
kdbx(*, password, entries, rng, dt=None, rounds=6000, database_name="示例数据库",
     description=None, root_group="Database", default_username="", generator="KeePass",
     compress=True, marker=True, path=None) -> Artifact
```

| 参数 | 说明 |
|---|---|
| `password` | 主口令（UTF-8）；**写进 manifest 的 `password` 字段** |
| `entries` | 条目 dict 列表：`title`、`username`、`password`、`url`、`notes`、`group`（子组名，同名归并，建在根组下）、`tags`、`fields`（额外字符串）、`protected`（额外受保护字符串）、`dt`、`icon` |
| `rng` | `random.Random`：MasterSeed、TransformSeed、EncryptionIV、ProtectedStreamKey、StreamStartBytes 与所有 UUID 都取自它 |
| `dt` | 所有时间字段（存为 UTC `YYYY-MM-DDTHH:MM:SSZ`，naive 按 +08:00） |
| `rounds` | AES-KDF 轮数，默认 6000（KeePass 默认 6 万以上；纯 Python AES 6000 轮约 0.3 秒） |
| `compress` | gzip 压缩 XML（CompressionFlags=1）或不压缩（0） |
| `marker` | 在 `DatabaseDescription` 中加入测试标记 |

文件结构严格按 KeePass 2.x（KdbxFile，FileVersion 0x00030001）：

1. 外层头：签名 `03 D9 A2 9A 67 FB 4B B5`、版本 `01 00 03 00`；TLV 字段（1 字节 id、2 字节 LE 长度）：
   CipherID(2)=AES `31C1F2E6BF714350BE5805216AFC5AFF`、CompressionFlags(3)、MasterSeed(4, 32B)、TransformSeed(5, 32B)、
   TransformRounds(6, uint64)、EncryptionIV(7, 16B)、ProtectedStreamKey(8, 32B)、StreamStartBytes(9, 32B)、
   InnerRandomStreamID(10)=2（Salsa20）、EndOfHeader(0)=`0D 0A 0D 0A`。
2. 复合密钥 `SHA256(SHA256(password))`；AES-KDF：以 TransformSeed 为 AES-256 密钥对复合密钥（两块）做 `rounds` 次 ECB，再 SHA256；
   主密钥 `SHA256(MasterSeed + transformed)`。
3. 负载：`AES-256-CBC(主密钥, IV, PKCS#7)( StreamStartBytes + HashedBlockStream(gzip(XML)) )`；
   HashedBlockStream 每块 `[uint32 序号][SHA256][uint32 长度][数据]`，以长度 0、哈希全 0 的块结束。
4. XML（KeePass 2.x 元素顺序，Tab 缩进、CRLF）：`<Meta>` 含 `HeaderHash`（外层头的 SHA256，KeePass 3.1 会校验）、库名、描述、
   `MemoryProtection`（只保护 Password）等；`<Root><Group>` 下先条目后子组，条目字符串按键名排序（Notes、Password、Title、URL、UserName…）。
5. 受保护值（Password 与 `protected` 字段）：按文档顺序与 Salsa20 密钥流异或后 base64，
   Salsa20 密钥 `SHA256(ProtectedStreamKey)`、nonce `E830094B97205D2A`。

返回 `Artifact(ext="kdbx")`：`texts` 为**解密后**可抽取的文字（库名、描述、组名、标题、用户名、明文口令、URL、备注、自定义字段）；
`meta` 含 `password`、`rounds`、`xml`（明文 XML，受保护值为密文形式）与头字段 hex。

```python
import random
a = K.kdbx(password="Keepass#Master2024", rng=random.Random(42), database_name="运维口令库",
           entries=[{"title": "OA 办公系统", "username": "zhangsan", "password": "Oa@Zs2024!",
                     "url": "https://oa.example.com"},
                    {"title": "核心交换机", "username": "admin", "password": "Sw!tch#Core01", "group": "网络设备"}],
           path="out/vault.kdbx")
```

### read_kdbx(data, password) -> dict

独立读取器：解析头、做 KDF、AES-CBC 解密、校验 StreamStartBytes、逐块校验 HashedBlockStream、gunzip、校验 HeaderHash、
按文档顺序用 Salsa20 还原受保护值。返回 `version`、`header`（id → bytes）、`rounds`、`xml`（受保护值已替换为明文）、`xml_raw`、
`meta`、`entries`（`[{group, Title, UserName, Password, URL, Notes, 自定义键…}]`）、`texts`。口令错误、签名/版本/哈希不符时抛 `ValueError`。
**validate 核验 .kdbx 的埋设值时应调用 `read_kdbx(data, manifest 的 password)["texts"]`**（文件本身全部加密，原始字节里没有可读文字，也没有测试标记）。

### Salsa20 / aes_kdf

- `Salsa20(key32, nonce8).process(data)` / `.keystream(n)`：自实现 Salsa20/20，已用 ECRYPT Set 1 向量 0（256 位密钥）验证。
- `aes_kdf(composite, transform_seed, rounds) -> bytes`。

### 与附录 B 的对应

| 附录 B 格式 | 函数 | 状态 |
|---|---|---|
| KeePass kdbx（KDBX 3.1，AES + AES-KDF + Salsa20） | `kdbx` / `read_kdbx` | 支持 |
| KDBX 4（Argon2 + ChaCha20 + HMAC 块） | — | 不支持（Argon2 无标准库实现，纯 Python 太慢） |
| 密钥文件（keyfile）复合密钥、Twofish/ChaCha20 外层加密、附件（Binaries）、历史版本 | — | 未实现 |

### 验证（`python3 -m fmtkit._selftest.archive_check` 的 [kdbx] 部分）

- Salsa20 ECRYPT 向量；同种子两次生成逐字节一致；`read_kdbx` 还原全部条目、明文口令、受保护自定义字段与组路径；错误口令被拒。
- **openssl 交叉验证**（rounds=3）：逐轮 `openssl enc -aes-256-ecb -nopad` 做 KDF、`openssl enc -d -aes-256-cbc` 解密负载，
  StreamStartBytes、HashedBlockStream 哈希、结束块、`gzip -dc` 解出的 XML、HeaderHash 都正确，并解出受保护口令（含中文）。
- `file(1)` 识别为 “Keepass password database 2.x KDBX”。

### 需要在 Windows 上复测

- 用 KeePass 2.x / KeePassXC 以主口令打开 `kdbx/ops_vault.kdbx`，确认条目、组与口令显示正确（本容器没有 KeePass，只做了独立实现 + openssl 的交叉验证）。
