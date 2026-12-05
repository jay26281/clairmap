## crypto：私钥、证书、PKCS#12、JKS、OpenSSH / PuTTY 密钥

> 约定对齐说明（本次合并后补充）：本文档写于对齐 testdata/README.md 之前。测试标记、manifest 字段、特征 / 风险 / 实体代码以 `testdata/tools/README.md` 第 2 节和 `fmtkit/conventions.py` 为准；文中 `ManifestBuilder`、大写旧代码（如 `PASSWORD`、`ARCHIVE`）、`password=` / `title=` / `notes=` 等写法仍可用，由兼容层 `ManifestBuilder` 自动映射成新代码，新脚本请用 `Manifest` 与小写代码。注意：加密文件的口令不再写进 manifest，必须作为 credential 埋设在语料的另一个文件里（validate 用全部 credential 值作候选口令）。

入口模块 `fmtkit.crypto`（实现拆在 `fmtkit/pki.py`、`fmtkit/sshkeys.py`、`fmtkit/pubkey.py`、`fmtkit/ed25519.py`、
`fmtkit/blowfish.py`、`fmtkit/argon2.py`、`fmtkit/asn1.py`、`fmtkit/keycache.py`，公共函数都从 `fmtkit.crypto` 再导出）。

```python
import random
from fmtkit import crypto
rng = random.Random(2024)

ca  = crypto.ca_certificate(rng)                               # 自签 RSA-2048 CA（PEM .crt）
srv = crypto.server_certificate(ca, rng, cn="www.example.com",
                                san=["www.example.com", "192.0.2.10"])
srv.save("out/server.crt")
srv.meta["key_artifact"].save("out/server.key")               # 配对私钥（PKCS#1 PEM）
crypto.convert_certificate(ca, encoding="der", ext="cer").save("out/ca.cer")
crypto.pkcs12(key=srv, cert=srv, ca_certs=[ca], password="Fake@2024",
              cert_encryption="leaf", rng=rng, ext="pfx").save("out/server.pfx")

ed = crypto.gen_ed25519_key(rng)
k = crypto.openssh_private_key(ed, comment="ops@bastion.example.com", password="Fake@2024", rng=rng)
k.save("out/id_ed25519"); k.meta["public_artifact"].save("out/id_ed25519.pub")
crypto.putty_ppk(k, rng=rng).save("out/id_ed25519.ppk")
crypto.known_hosts([("bastion.example.com", ed)], hashed=True, rng=rng).save("out/known_hosts")
```

### 生成方式（每种产物）

**全部产物都由纯 Python（只用标准库）确定性生成，不调用 openssl / ssh-keygen。** 同样的 `rng` 种子与参数，
两次运行字节完全一致（自测中逐字节比较了 39 个文件）。

| 产物 | 实现 | 随机来源 |
|---|---|---|
| RSA 密钥 | 纯 Python：从 rng 取 256 位种子 → 内部 `random.Random(种子)` 生成素数（小素数筛 + 40 轮 Miller-Rabin），d = e⁻¹ mod λ(n)，带 CRT 参数 | rng |
| EC P-256 密钥 / ECDSA | 纯 Python Jacobian 坐标标量乘；ECDSA 用 RFC 6979 确定性 k（HMAC-SHA256） | rng（私钥标量） |
| Ed25519 | 纯 Python RFC 8032 | rng（32 字节种子） |
| PEM 加密 | AES 用 `fmtkit.aes`；EVP_BytesToKey 用 hashlib.md5；PBKDF2 用 `hashlib.pbkdf2_hmac` | rng（IV、盐） |
| X.509 证书 | 自写 DER 编码器 + 上面的签名算法 | rng（序列号） |
| PKCS#12 | 自写；PBES2/PBKDF2/AES-256-CBC + PKCS#12 KDF + HMAC-SHA256 | rng（盐、IV） |
| JKS | 自写；Sun KeyProtector（SHA-1 流）+ SHA-1 完整性摘要 | rng（KeyProtector 盐） |
| OpenSSH 私钥 | 自写 openssh-key-v1；加密用自写 Blowfish/bcrypt_pbkdf + aes256-ctr | rng（checkint、盐） |
| known_hosts 哈希 | hashlib/hmac（HMAC-SHA1） | rng（20 字节盐） |
| PuTTY ppk | 自写；v3 加密用自写 Argon2id + AES-256-CBC；v2 用 SHA-1 | rng（Argon2 盐） |

速度（本容器 Python 3.13）：RSA-1024 约 0.1 秒、2048 约 0.7~1 秒、3072 约 1.5~2 秒；bcrypt_pbkdf 16 轮（ssh-keygen
默认）约 13 秒；Argon2id 8192 KiB × 3 轮约 7 秒。慢操作结果按“参数哈希”缓存（见下），再次运行只需毫秒。

**缓存（`fmtkit.keycache`）**：bcrypt_pbkdf、Argon2 的派生结果，以及 ≥3072 位 RSA 的素数，写到
`FMTKIT_CACHE` 环境变量指定的目录；未设置时为 `testdata/tools/.fmtkit-cache/`（建议加入 .gitignore）。
`FMTKIT_CACHE=off` 关闭缓存。缓存键 = sha256(JSON[类别, 全部参数])，缓存只是加速——命中与重新计算结果完全相同。
`keycache.find_tool(name)` / `run_tool(...)` 用于可选的外部工具调用（Windows 上先查
`%LOCALAPPDATA%\Programs\PortableGit\usr\bin\<name>.exe`，再查 `%ProgramFiles%\Git\usr\bin` 与 PATH；
`run_tool(..., cache=True)` 也走同一缓存）；`keycache.msys_path(p)` 把 Windows 路径转成 `C:/...` 正斜杠形式供 MSYS 工具使用。
fmtkit 本身不依赖它们，只有 `crypto_check` 用它们做交叉验证。

### 测试标记（TEST_MARKER）放在哪里

| 产物 | 标记位置 | 说明 |
|---|---|---|
| PEM 私钥 / 公钥 / 证书 | BEGIN 行之前的注释行 `# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA`（`marker="comment"`，默认） | OpenSSL 允许 PEM 前有任意文本；部分严格解析器（如某些 Java/Go 代码直接要求以 `-----BEGIN` 开头）不允许，此时用 `marker="none"` |
| PEM 证书 | 另加 `# Subject: ...`、`# Issuer: ...`、`# SAN: ...`、`# SHA256 Fingerprint: ...` 注释行（`comment_subject=True`） | 类似 ca-bundle 的写法，使 CN / SAN 可直接文本检索 |
| 证书（所有编码） | 主题默认含 `OU=TEST SAMPLE - FICTIONAL DATA`（UTF8String） | DER / p12 明文 certBag / JKS 中以明文字节出现；`make_name(..., marker_ou=False)` 可去掉 |
| OpenSSH 私钥 | **END 行之后**追加标记行 | OpenSSH 要求文件以 `-----BEGIN OPENSSH PRIVATE KEY-----` 开头（sshkey.c private2_uudecode），END 之后的内容被忽略 |
| .pub / known_hosts / authorized_keys | 首行 `# ...` 注释 | 三者都把 `#` 开头的行当注释 |
| PuTTY ppk | `Comment:` 字段追加 ` TEST SAMPLE - FICTIONAL DATA`（受 MAC 保护） | ppk 头部顺序固定，不能加额外行 |
| p12 / pfx | 明文 certBag 中证书的 OU | `cert_encryption="all"`（OpenSSL 默认，全部证书加密）时文件中**没有**明文标记，所以自测用 `"none"` / `"leaf"` |
| DER 私钥 | 无法放标记 | DER 私钥只含整数；需要标记时用 PEM |

### 公共函数

密钥对象：`RSAKey`（n, e, d, p, q, dp, dq, qi；`.sign()/.verify()` PKCS#1 v1.5）、`ECKey`（P-256；`.sign()` 返回 DER
ECDSA 签名）、`Ed25519Key`（seed, pub）。都有 `pkcs8_der()`、`spki_der()`、`params()`。
所有接受密钥的参数也接受“meta['key'] 为密钥对象的 Artifact”（例如证书 Artifact、OpenSSH 私钥 Artifact）。

```python
gen_rsa_key(rng=None, bits=2048, e=65537, cache=None) -> RSAKey
gen_ec_key(rng=None, curve="P-256") -> ECKey
gen_ed25519_key(rng=None) -> Ed25519Key
```

**私钥 / 公钥**

```python
private_key(key, *, format="traditional", password=None, cipher="aes-256-cbc", iterations=2048, prf="sha256",
            encoding="pem", rng=None, marker="comment", marker_text=None, ext=None, path=None) -> Artifact
rsa_private_key(rng=None, *, bits=2048, key=None, format="pkcs1", password=None, cipher="aes-256-cbc", ...)
ec_private_key(rng=None, *, key=None, format="sec1", password=None, ...)
ed25519_private_key(rng=None, *, key=None, password=None, ...)           # 只有 PKCS#8
public_key(key, *, format="spki", encoding="pem", marker="comment", ...)  # format="pkcs1" → RSA PUBLIC KEY
```

- `format`："traditional"/"pkcs1"/"sec1" → `RSA PRIVATE KEY` / `EC PRIVATE KEY`；"pkcs8" → `PRIVATE KEY`。
- 加密：traditional → `Proc-Type: 4,ENCRYPTED` + `DEK-Info: AES-128-CBC|AES-192-CBC|AES-256-CBC,<IV 十六进制大写>`，
  密钥 = EVP_BytesToKey(MD5, 口令, IV 前 8 字节, 1 次)；pkcs8 → `ENCRYPTED PRIVATE KEY`，PBES2 + PBKDF2-HMAC-SHA256
  （16 字节盐，默认 2048 次）+ AES-256-CBC（与 OpenSSL 3 默认一致）。
- 返回 `texts`=[标记行, BEGIN 行, 头部行…, PEM 全文]；`meta`={key, kind, bits, format, label, password, cipher, der,
  params（私钥参数整数）, public_artifact（配对公钥 PEM 的 Artifact）, spki_sha256, pem}。

```python
a = crypto.rsa_private_key(rng, bits=2048, password="Fake@2024", cipher="aes-128-cbc")
b = crypto.private_key(a, format="pkcs8", password="Fake@2024", rng=rng)   # 同一把钥匙的 PKCS#8 加密版
```

**证书**

```python
make_name(cn, *, o="澜川商业银行股份有限公司", ou=None, c="CN", st=None, l=None, email=None, marker_ou=True) -> [(属性, 值)]
certificate(*, subject, key, issuer=None, issuer_key=None, serial=None, not_before=None, not_after=None, days=3650,
            is_ca=False, path_len=None, san=(), key_usage=None, ext_key_usage=None, ski=True, aki=True,
            hash="sha256", encoding="pem", ext=None, marker="comment", marker_text=None, comment_subject=True,
            rng=None, path=None) -> Artifact
ca_certificate(rng=None, *, key=None, key_type="rsa", bits=2048, cn="澜川银行测试根CA", o="澜川商业银行股份有限公司",
               ou=None, c="CN", st=None, l=None, subject=None, serial=None, not_before=None, days=3650,
               path_len=None, hash="sha256", encoding="pem", ext=None, marker="comment", ...) -> Artifact
server_certificate(ca, rng=None, *, key=None, key_type=None, bits=2048, cn="www.example.com", san=None,
                   o=..., ou=None, c="CN", ..., client_auth=False, ...) -> Artifact
client_certificate(ca, rng=None, *, cn="zhangsan@example.com", email="zhangsan@example.com", ...) -> Artifact
convert_certificate(cert, *, encoding="der", ext=None, marker="comment", ...) -> Artifact   # PEM↔DER，换扩展名
cert_chain_pem(*certs, marker="comment", ext="pem", path=None) -> Artifact                 # fullchain / bundle
```

- X.509 v3；名称中 C 为 PrintableString、emailAddress 为 IA5String，其余（O、OU、CN…）为 UTF8String。
- 时间：`not_before` 默认 `DEFAULT_DT`（naive 按 +08:00 → UTC），`not_after` 默认 +3650 天；2050 年前用 UTCTime，之后 GeneralizedTime。
- 序列号：默认从 rng 取 16 字节（最高位清零，正数）。
- 扩展：basicConstraints（critical）、keyUsage（critical；CA 默认 digitalSignature/keyCertSign/cRLSign，RSA 终端
  digitalSignature/keyEncipherment，EC 终端 digitalSignature）、extendedKeyUsage（服务器 serverAuth，可加 clientAuth）、
  subjectAltName（`"DNS:x"`/`"IP:x"`/`"email:x"`/`"URI:x"` 或裸值自动识别，IPv4/IPv6 均可）、
  subjectKeyIdentifier（subjectPublicKey 的 SHA-1）、authorityKeyIdentifier（keyIdentifier = 颁发者 SKI）。
- 签名算法由颁发者密钥决定：RSA → sha256WithRSAEncryption，EC → ecdsa-with-SHA256，Ed25519 → Ed25519。
- 扩展名：PEM 默认 `crt`，DER 默认 `der`；可用 `ext="cer"/"pem"/"der"/"crt"`。
- `meta`：der, pem, key（主题私钥对象）, key_artifact（配对私钥 PEM Artifact）, subject, issuer, subject_str, issuer_str,
  cn, serial, serial_hex, not_before, not_after, sha256_fingerprint, sha1_fingerprint（OpenSSL 冒号格式）, ski, san,
  is_ca, sig_alg, issuer_artifact。`texts`：标记 / 注释行、主题与颁发者各字段值、`C=CN, O=…, CN=…` 串、SAN 条目、PEM 全文。

**PKCS#12 / JKS**

```python
pkcs12(*, key, cert, ca_certs=(), password="Fake@2024", friendly_name=None, cert_encryption="all", iterations=2048,
       mac_iterations=2048, mac_hash="sha256", cipher="aes-256-cbc", local_key_id=None, ext="p12", rng=None,
       path=None) -> Artifact
jks_keystore(*, trusted=(), private=(), password="changeit", key_password=None, dt=None, rng=None, ext="jks",
             path=None) -> Artifact
```

- PKCS#12：PFX v3；AuthenticatedSafe = [证书 SafeContents, 明文 SafeContents{pkcs8ShroudedKeyBag}]；
  keybag 与加密证书包都用 PBES2/PBKDF2-HMAC-SHA256/AES-256-CBC（口令按 UTF-8 字节）；MAC = HMAC-SHA256，密钥由
  PKCS#12 KDF（RFC 7292 附录 B，ID=3，口令 BMPString+双零）派生，8 字节盐；终端证书包与密钥包都带
  friendlyName（默认证书 CN）和 localKeyID（默认证书 DER 的 SHA-1）。`cert_encryption`："all"（OpenSSL 默认）、
  "leaf"（终端证书加密、CA 证书明文）、"none"（证书全部明文）。`meta.plain_texts` 列出无需口令即可在字节中看到的字符串。
- JKS：`trusted=[(别名, 证书)]` → trustedCertEntry；`private=[(别名, 私钥, [证书链])]` → PrivateKeyEntry
  （PKCS#8 经 Sun KeyProtector OID 1.3.6.1.4.1.42.2.17.1.1 保护）；别名转小写（同 keytool）；`dt` → Java 毫秒时间戳。

**SSH / PuTTY**

```python
openssh_private_key(key, *, comment="user@host.example.com", password=None, rounds=16, salt=None, checkint=None,
                    rng=None, marker="comment", marker_text=None, cache=None, path=None) -> Artifact
openssh_public_key(key, *, comment="user@host.example.com", marker="comment", ...) -> Artifact      # .pub
known_hosts(entries, *, hashed=False, rng=None, marker="comment", ...) -> Artifact
known_hosts_hash(host, salt) -> "|1|salt|hash"
authorized_keys(entries, *, marker="comment", ...) -> Artifact
putty_ppk(key, *, comment=None, password=None, version=3, argon2_flavour="Argon2id", argon2_memory=8192,
          argon2_passes=3, argon2_parallelism=1, salt=None, rng=None, marker="comment", cache=None, path=None)
ssh_fingerprint(key, hash="sha256") -> "SHA256:..."；ssh_public_blob(key)；ssh_key_type(key)
tls_bundle(rng=None, *, cn=..., ...) -> dict      # 一次生成 CA/服务器证书、私钥、链、p12、pfx、jks
ssh_identity(rng=None, *, key_type="ed25519", ...) -> dict   # 私钥 + .pub + ppk
```

- 支持 ssh-ed25519、ssh-rsa、ecdsa-sha2-nistp256。私钥文件 LF 换行、base64 每行 70 字符，与 ssh-keygen 一致；
  未加密 cipher/kdf 为 none、块大小 8；加密为 bcrypt（16 字节盐、默认 16 轮）+ aes256-ctr、块大小 16；填充 1,2,3…。
  `meta`：fingerprint（SHA256:…）、fingerprint_md5、public_artifact、public_line、comment、password、rounds、checkint。
- known_hosts `entries`：`(hosts, key)` 或 `{"hosts": [...], "key": k, "port": 2222, "marker": "@cert-authority", "comment": ...}`；
  非 22 端口写成 `[host]:port`；`hashed=True` 时每个主机名一行（同 `ssh-keygen -H`），`meta.hosts` 给出 (哈希字段, 明文, salt)。
- authorized_keys `entries`：`{"key": k, "comment": "user@host", "options": ['from="198.51.100.0/24"', "no-port-forwarding"]}`。
- ppk v3：未加密时 MAC = HMAC-SHA256(key=空串)，私钥 blob 不填充；加密时 Argon2id(口令, 盐) 输出 80 字节 =
  AES-256 密钥 + IV + MAC 密钥，blob 按 16 字节对齐（填充取未填充 blob 的 SHA-1，同 PuTTY）。
  ppk v2（`version=2`）：HMAC-SHA1(SHA1("putty-private-key-file-mac-key"+口令))，AES-256-CBC 密钥 = SHA1(0000‖口令)‖SHA1(0001‖口令)，IV 全零。
  可直接传 `openssh_private_key()` 的 Artifact，沿用其注释（“由 OpenSSH 私钥转换”）。

**工具函数**：`pem_encode(label, der, headers=None)`、`pem_decode(text)`、`fingerprint(der, "sha256")`、
`evp_bytes_to_key(...)`、`pkcs12_kdf(...)`、`bcrypt_pbkdf(pw, salt, keylen, rounds)`、`argon2(variant, pw, salt, ...)`，
以及 `fmtkit.asn1`（DER 编解码）。

### 格式对应（附录 B 中“密钥与证书 / 凭据存储”类）

| 扩展名 / 文件名 | 格式 | 函数 |
|---|---|---|
| .pem / .key | PKCS#1、SEC1、PKCS#8（含加密）私钥；SPKI / PKCS#1 公钥 | private_key / rsa_private_key / ec_private_key / ed25519_private_key / public_key |
| .crt / .cer / .pem / .der | X.509 v3 证书（PEM / DER） | certificate / ca_certificate / server_certificate / client_certificate / convert_certificate |
| .pem（链） | PEM 证书链 / CA bundle | cert_chain_pem |
| .p12 / .pfx | PKCS#12 | pkcs12 |
| .jks / .keystore | Java KeyStore | jks_keystore |
| id_ed25519 / id_rsa / id_ecdsa | openssh-key-v1 私钥 | openssh_private_key |
| *.pub | OpenSSH 公钥 | openssh_public_key |
| known_hosts | 明文 / 哈希 | known_hosts |
| authorized_keys | 带选项 | authorized_keys |
| .ppk | PuTTY v3 / v2 | putty_ppk |

### 验证（`python3 -m fmtkit._selftest.crypto_check [输出目录]`）

- 测试向量：Blowfish（Schneier 4 组）、bcrypt_pbkdf（3 组）、Ed25519（RFC 8032 TEST 1-3）、ECDSA P-256/SHA-256
  （RFC 6979 A.2.5 "sample"/"test"，k、r、s 全部一致）、Argon2d/i/id（RFC 9106 §5）、EVP_BytesToKey 与
  `openssl enc -P -md md5` 一致、PKCS#12 KDF 与 `openssl kdf PKCS12KDF` 一致。
- openssl 3.0.13：`rsa -check`（含 `-passin`、错误口令失败）、`ec -check`、`pkey`、`x509 -text`、`verify -CAfile`（RSA 与 EC 两条链均 OK，
  错误 CA 失败）、DER 与 PEM 指纹一致、证书 / 私钥公钥一致与 modulus 一致、`pkcs12 -info -nodes`（MAC 校验通过、读出 key + 2 cert、
  错误口令 MAC 失败、p12 内私钥与证书匹配）。
- 独立解析器（写在 crypto_check.py 中，解密一律调 `openssl enc`，不复用 fmtkit.aes）：openssh-key-v1（checkint 相等、填充、
  口令解密、ed25519 公钥 = 种子推导公钥、签名验签、与 `openssl pkeyutl -sign -rawin` 的 Ed25519 签名逐字节一致、RSA 导出 PKCS#1 后
  `openssl rsa -check`、ECDSA 导出 SEC1 后 `openssl ec -check`）、.pub、known_hosts（独立 HMAC-SHA1）、authorized_keys、ppk（独立 MAC 校验 +
  解密 + 与 OpenSSH 私钥参数比对）、JKS（SHA-1 摘要、KeyProtector 解密后 `openssl pkey` 与证书公钥一致）。
- 确定性：同种子生成两遍，全部文件逐字节一致；首遍约 40 秒（bcrypt/Argon2），命中缓存后约 3~4 秒。
- 若本机有 ssh-keygen（Windows PortableGit），脚本会自动执行 `ssh-keygen -y -f`、`-l -f`、`-F` 复测。
- 抽取器解密加密私钥（`fmtkit.extract`，PKCS#8 `ENCRYPTED PRIVATE KEY` 与带口令的 OpenSSH 私钥）：脚本里有一节“extract：加密私钥的口令处理”，正确口令 / 错误口令 / 无口令各一遍，不依赖 openssl；还原出的明文块与未加密的同一私钥对照（OpenSSH 用文件内独立的 openssh-key-v1 解析器读出）。另用 ssh-keygen -Z 生成的 aes128 / 192 / 256 的 ctr 与 cbc 密钥、openssl pkcs8 生成的 PBES2 密钥手工核对过（ssh-keygen -y 能读出还原块，口令错时都报“无法解开”）。

### 已知限制 / 需要在 Windows 上复测

- **OpenSSH 密钥、known_hosts 没有经过真正的 ssh-keygen 验证**（本容器无 ssh-keygen），请在 Windows 上运行
  `python -m fmtkit._selftest.crypto_check` 让脚本调用 PortableGit 的 `ssh-keygen -y -f` 复测（尤其是 END 行后带标记行的私钥）。
- **PuTTY ppk 没有经过 PuTTY / puttygen 验证**（按 PuTTY 源码规则实现，用独立解析器校验 MAC 与内容）。
- **JKS 没有经过 keytool 验证**（用户机器无 Java；按 sun.security.provider.JavaKeyStore / KeyProtector 实现）。
- 只支持 P-256 曲线；不支持 DSA、P-384/P-521、RSA-PSS、ECDSA 证书的 SHA-384、PKCS#12 旧式 3DES/RC2 PBE、JCEKS/PKCS#12 型 Java 密钥库、
  OpenSSH 证书（*-cert.pub）、带 FIDO 的 sk- 密钥。
- `cert_encryption="all"` 的 p12 文件中没有明文测试标记；DER 私钥无法放标记。
- RSA-1024 证书在 OpenSSL 默认安全级别 2 下 `verify` 会失败（密钥太短），证书请用 ≥2048 位。
- 纯 Python bcrypt_pbkdf（约 0.4 秒/次 bcrypt_hash）与 Argon2 较慢，已用缓存缓解；`rounds` / `argon2_*` 可调小以提速（文件仍然合法）。
