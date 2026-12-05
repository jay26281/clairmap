# textfmt / opsfmt：文本格式与运维开发类配置

> 约定对齐说明（本次合并后补充）：本文档写于对齐 testdata/README.md 之前。测试标记、manifest 字段、特征 / 风险 / 实体代码以 `testdata/tools/README.md` 第 2 节和 `fmtkit/conventions.py` 为准；文中 `ManifestBuilder`、大写旧代码（如 `PASSWORD`、`ARCHIVE`）、`password=` / `title=` / `notes=` 等写法仍可用，由兼容层 `ManifestBuilder` 自动映射成新代码，新脚本请用 `Manifest` 与小写代码。注意：加密文件的口令不再写进 manifest，必须作为 credential 埋设在语料的另一个文件里（validate 用全部 credential 值作候选口令）。

`fmtkit.textfmt` 负责"按指定编码 / BOM / 换行写文本"以及常见文本格式；`fmtkit.opsfmt` 负责运维与开发类配置文件
（远程桌面、VPN、网络设备、注册表、终端与数据库客户端会话、Terraform、API 文档……）。`textfmt` 末尾
`from .opsfmt import *` 重新导出，所以 **只需 `from fmtkit import textfmt as T`，`T.write_rdp(...)` 等都可用**。

只依赖 Python 标准库（hashlib、plistlib、json、csv、ipaddress …，AES/RC4 用 `fmtkit.aes`）；兼容 3.9+。

## 1. 共同约定

- 所有写入函数只收关键字业务数据，返回 `fmtkit.common.Artifact`：
  - `data`：文件字节；`ext`：推荐扩展名（不带点）；
  - `texts`：**真正出现在文件里**的业务字符串（主机、账号、口令或密文、团体字、IP、测试标记……）。哈希类口令的明文
    不在文件里，因此**不在 texts 中**，只在 `meta["credentials"]`；
  - `meta`：`encoding` / `bom` / `newline`，口令相关函数另有
    `meta["credentials"] = [{"field", "account", "plaintext", "stored", "algorithm", "real"}]` 与
    `meta["plaintext_passwords"]`。`real=True` 表示 `stored` 由真实算法算出（可公开解密或校验），
    `real=False` 表示"格式正确的虚构密文"。
- 可选 `path=...` 同时写盘。
- 确定性：时间只来自 `dt` 参数（默认 `DEFAULT_DT`）；盐、IV、随机密钥只来自 `rng`。**不传 rng 时用参数内容的
  SHA-256 派生种子**，同样输入仍得到相同字节。批量生成时传一个种子化的 `random.Random`，调用顺序固定即可复现。
- 测试标记：每个文件都自动带 `TEST_MARKER_LINE`（注释行；无注释的 JSON 放在 `_comment`/`description`/`comment`/
  `notes` 一类字段；`.reg` 放在值 `"TestSampleMarker"`；`.rdp` 放在 `description:s:`；plist 放在键 `TestSampleMarker`；
  tfstate 放在输出 `test_sample_marker`）。目标编码表示不了中文标记行时（big5、latin-1）退回纯 ASCII 的 `TEST SAMPLE - FICTIONAL DATA`。

```python
import random
from fmtkit import textfmt as T
rng = random.Random(20240520)
art = T.write_cisco_ios(hostname="CORE-RTR-01",
                        users=[{"name": "netadmin", "password": "Cisco#Adm2024", "type": 9}],
                        enable_secret="Cisco#Enable2024", enable_secret_type=5,
                        snmp=[{"community": "Lcbnk-RO-2024", "access": "RO"}],
                        interfaces=[{"name": "GigabitEthernet0/1", "address": "10.20.0.1/24"}],
                        acls=[{"name": "MGMT", "rules": [{"action": "permit", "protocol": "tcp",
                               "src": "10.20.0.0/24", "dst": "any", "dst_port": 22}]}], rng=rng)
art.save("out/core.cfg")
for c in art.meta["credentials"]:
    print(c["field"], c["plaintext"], c["stored"], c["real"])
```

## 2. 编码核心（textfmt）

| encoding 参数 | 字节 | 默认 BOM |
|---|---|---|
| `"utf-8"` | UTF-8 | 无 |
| `"utf-8-sig"` | UTF-8 | EF BB BF |
| `"gbk"`（别名 cp936） | GBK | 不允许 |
| `"gb18030"` | GB18030（可编码 GBK 之外的 𠮷 等） | 不允许 |
| `"utf-16-le"`（别名 "utf-16"、"unicode"） | UTF-16LE | FF FE（记事本 "Unicode"） |
| `"utf-16-be"` | UTF-16BE | FE FF |
| 其他 codecs 名 | 原样 | 无 |

- `encode_text(text, encoding="utf-8", crlf=False, bom=None, errors="strict") -> bytes`：先把 `\r\n`/`\r`/`\n`
  统一，再按 `crlf` 输出；`bom=None` 按上表，`True/False` 强制（GBK + BOM 抛 ValueError）。
- `decode_text(data, encoding=None)`：按 BOM 优先解码；无 BOM 依次试 utf-8、gb18030。
- `normalize_newlines(text, newline)`、`norm_encoding(name)`、`ensure_marker(text, prefix)`、
  `make_artifact(text, texts=, ext=, encoding=, crlf=, bom=, path=, meta=)`（高级：自行拼好文本后统一编码）。

## 3. 常见文本格式（textfmt）

| 函数 | 说明 / 默认编码换行 | 测试标记位置 |
|---|---|---|
| `write_text(text, *, encoding, crlf, bom, marker=True, marker_prefix="", ext="txt")` | 任意编码纯文本 | 首行 |
| `write_csv(rows, *, header, delimiter=",", encoding="utf-8-sig", crlf=True, marker="comment"/"row"/None, quote_all)` | csv 模块转义；默认 UTF-8 BOM + CRLF（Excel 友好） | 首行 `# …` 或末行 |
| `write_tsv(rows, *, header, encoding="utf-8", crlf=False)` | 制表符分隔 | 同上 |
| `write_json(obj, *, indent=2, ensure_ascii=False, sort_keys=False, marker_key="_comment")` | 插入顺序；datetime→ISO，bytes→base64 | 顶层 `_comment`（顶层不是 dict 且无标记时报错） |
| `write_jsonl(records, *, marker_record=True)` | 每行一个 JSON | 首行 `{"_comment": …}` |
| `yaml_dump(obj)` / `yaml_scalar(v)` / `write_yaml(obj, *, comments)` | **手写序列化器**：块风格；安全字符串裸写，其余一律双引号（JSON 转义）；yes/no/on/off/null/数字样/日期样/含 `: `、`#` 等都会加引号 | 首行 `# …` |
| `write_xml(root, *, encoding, standalone, doctype, marker_comment=True)` / `xml_serialize(node)` | 节点规格 `(tag, {attr}, children)`，`("#comment", s)`、`("#cdata", s)`，也接受 ElementTree.Element；GBK 等无法编码的字符写成 `&#NNNN;` | 声明后 `<!-- … -->` |
| `write_ini(sections, *, defaults, comments, section_comments, sep="=", comment_prefix=";", crlf=True)` | Windows 风格 INI | 首行 `; …` |
| `write_conf(pairs, *, sep=" = ", comment_prefix="#", sections, section_style="ini"/"brace")` | sshd/redis/nginx 简单块；list 值→重复键 | 首行 `# …` |
| `write_properties(props, *, ascii_escape=True)` / `properties_escape` | java.util.Properties.store 规则；默认 ISO-8859-1 + `\uXXXX`；`ascii_escape=False` 写 UTF-8 | 首行 `#…`（中文部分被 `\u` 转义，ASCII 标记原样） |
| `write_env(variables, *, export=False)` / `env_quote` | dotenv / bash 可 `source`；需要时双引号并转义 `\ " $ `` ` | 首行 `# …` |
| `write_log(records, *, fmt, ts_format, millis=True, marker="comment"/"record")` | 记录 `(dt, level, source, message)` 或 dict；时间全部由调用方给 | 首行 |
| `write_md(blocks, *, title, marker="quote"/"comment")` | 块：段落、h1–h6、ul/ol、code、table（GFM，`|` 转义）、quote、hr | 标题下 `> …` |
| `write_sql(*, tables, statements, dialect="mysql"/"postgres"/"sqlite"/"oracle"/"mssql", create, drop)` / `sql_literal` / `sql_ident` | 建表 + 逐行 INSERT；字面量按方言转义（MySQL 额外转义 `\`，MSSQL `N''`，bytes→X''/0x/bytea） | 首行 `-- …` |

示例：

```python
T.write_text("口令：Fake@2024", encoding="utf-16-le", crlf=True)       # FF FE + CRLF
T.write_csv([["张三", "Init@2024"]], header=["姓名", "口令"], encoding="gbk")
T.write_yaml({"stringData": {"DB_PASSWORD": "Yaml#Secret: x", "FLAG": "yes"}})
T.write_xml(("configuration", {}, [("add", {"key": "pwd", "value": "a&b<c"}, None)]))
T.write_sql(dialect="postgres", tables=[{"name": "users", "columns": [("id", "INT"), ("pwd", "TEXT")],
                                         "rows": [[1, "o'brien"]]}])
```

## 4. 运维与开发类配置（opsfmt，经 textfmt 重新导出）

| 函数 | 文件 / 编码换行 | 口令字段与算法 | real |
|---|---|---|---|
| `write_rdp(*, full_address, username, password, domain, gateway, settings, description, rng)` | `.rdp`，UTF-16LE + BOM + CRLF | `password 51:b:<HEX>`：DPAPI blob（版本 1、provider GUID `D08C9DDF0115D1118C7A00C04FC297EB`、AES-256 + SHA-512 头、描述 "psw"、数据按 16 字节对齐、64 字节签名），**结构正确、内容虚构**；十六进制大写（与 mstsc 一致） | False |
| `write_ovpn(*, remote, port, proto, dev, ca, cert, key, tls_auth, auth_user_pass=(u, p) / auth_user_pass_file, cipher, auth, extra_lines, comments, rng)` | `.ovpn`，UTF-8 LF | 内联 `<auth-user-pass>` 明文；`<ca>/<cert>/<key>` 不传时为 PEM 外形的虚构块（`fake_pem`，**非合法 DER**；`key=False` 不写）；`<tls-auth>` 静态密钥随机生成，格式完全合法 | — |
| `write_wireguard(*, interface, peers, comments, rng)` | `wg0.conf` | **真实 X25519**（纯 Python RFC 7748）：私钥 clamp、公钥由私钥推出；PresharedKey 32 字节 | True |
| `write_ssh_config(*, hosts, global_options, comments)` | `~/.ssh/config` | 无口令字段（可放在 `comment`） | — |
| `write_tnsnames(*, entries, comments)` | `tnsnames.ora` | 单机 / RAC ADDRESS_LIST / SID | — |
| `write_odbc_ini(*, dsns, comments)` | unixODBC `odbc.ini` | `PWD=` 明文 | True |
| `write_cisco_ios(*, hostname, users, enable_secret, enable_secret_type=5/8/9, enable_password, interfaces, acls, snmp, vty_password, vty_acl, tacacs, domain, ntp_servers, logging_hosts, banner, service_password_encryption, extra_lines, dt, rng)` | `.cfg` | `secret 5 $1$`（MD5-crypt）/ `secret 8 $8$`（PBKDF2-SHA256 20000）/ `secret 9 $9$`（scrypt N=16384 r=1 p=1）/ `password 7`（type 7 可逆）——**全部真实算法** | True |
| `write_huawei_vrp(*, sysname, users(store="irreversible"/"cipher"), super_password, super_level, interfaces, acls, snmp, vty_acl, ntp_servers, extra_lines, version, dt, rng)` | `.cfg` | `irreversible-cipher $1a$<12>$<44>$`、`cipher %^%#…%^%#`（团体字、super 口令）：**格式正确的虚构密文** | False |
| `write_h3c_comware(*, sysname, users(store="hash"/"cipher"/"simple"), super_password, super_role, super_level, interfaces, acls, snmp, comware=7/5, vty_acl, extra_lines, version, rng)` | `.cfg` | V7 `password hash $h$6$<b64 盐>$<b64 64B>`、`super password role … hash`；V5/团体字 `cipher $c$3$<base64>`：**格式正确的虚构密文**；`simple` 为明文 | False |
| `write_fortigate(*, hostname, admins, interfaces, acls, snmp, ipsec, ldap, hash_format="SH2"/"AK1", model, fos_version, build, extra_lines, rng)` | `.conf` | 管理员 `set password ENC SH2…`/`AK1…`：base64(12 字节盐 + SHA256/SHA1(盐+口令+公开 magic))；IPsec PSK / LDAP 口令 `ENC <base64>`：按 CVE-2019-6693 公开的硬编码密钥 AES-128-CBC 加密（可解回）；SNMP 团体字明文 | True |
| `write_reg(*, keys, marker_value)` | `.reg`，UTF-16LE + BOM + CRLF，`Windows Registry Editor Version 5.00` | REG_SZ / EXPAND_SZ `hex(2)` / MULTI_SZ `hex(7)` / DWORD / QWORD `hex(b)` / BINARY / NONE；含换行的 REG_SZ 写 `hex(1)`；按 regedit 规则 80 列折行；`[-键]` 删除键、`"值"=-` 删除值 | — |
| `write_plist(obj, *, fmt="xml"/"binary", marker_key, sort_keys)` | `.plist`（plistlib） | — | — |
| `write_ipynb(*, cells, kernel, language, language_version, metadata, meta_key="lcbnk")` | `.ipynb`，nbformat 4.5，Jupyter 风格（indent=1、键排序、源码按行） | markdown/code/raw cell，outputs：stream / execute_result / display_data / error；cell id 确定（cell-0001…）；测试标记放在 `metadata[meta_key]`，默认键名 `lcbnk`（不变），其他行业传中性名如 `test_sample` | — |
| `write_har(*, entries, creator, browser, page_title, dt, timings=None, page_timings=None)` | `.har`，HAR 1.2 | 请求体 / 头 / Cookie 原样；queryString 自动解析；timings 之和 = time；`timings` / `page_timings` 覆盖各段与 pageTimings（默认仍是 -1、send 1.0、receive 2.0、wait = time - 3.0）；标记在 `log.comment` | — |
| `write_postman_collection(*, name, requests, auth, variables, description, rng)` | `.postman_collection.json`，v2.1 | auth：bearer / basic / apikey / oauth2 / noauth（或直接给 Postman 原生结构）；文件夹 `{"name", "items"}` 可嵌套；`{{var}}` URL | — |
| `write_openapi(*, title, version, servers, endpoints, security_schemes, global_security, description, fmt="yaml"/"json", paths)` | OpenAPI 3.0.3 | 由 example 推断 schema；YAML 与 JSON 语义完全一致（`meta["document"]`） | — |
| `write_terraform(*, blocks, comments)` + `HclBlock` / `HclExpr` / `hcl_value` / `hcl_body` | `.tf`（HCL 2） | 字符串中 `${` 自动转义为 `$${`；引用 / 类型用 `HclExpr("var.x")`；等号按 terraform fmt 对齐 | — |
| `write_tfvars(variables, *, comments)` | `.tfvars` | — | — |
| `write_tfstate(*, resources, outputs, terraform_version, serial, lineage, rng)` | `terraform.tfstate` v4 | attributes 中明文；`sensitive_attributes` 为 `[[{"type":"get_attr","value":…}]]`；outputs 类型自动推断 | — |
| `write_xshell_session(*, host, username, password, port, protocol, description, version="7.0", win_user, win_sid, user_key)` | `.xsh`，UTF-16LE + BOM + CRLF 的 INI | `Password=` base64：RC4；<5.1 密钥 MD5("!X@s#h$e%l^l&")，5.1–5.2 SHA256(SID)，5.2–7.0 SHA256(Windows 用户名+SID)，≥7.0 SHA256(reverse(reverse(用户名)+SID))；≥5.1 末尾附 SHA256(明文)。SID / 用户名为虚构值（在 meta） | True（7.x 见限制） |
| `write_securecrt_session(*, host, username, password, port, protocol, description, passphrase="", emulation, rng)` | 会话 `.ini`，UTF-8 BOM + CRLF | `S:"Password V2"=02:<hex>`：AES-256-CBC(key=SHA256(配置口令), IV=0)，明文 = 长度(4B LE)+口令+SHA256(口令)+随机填充；`D:` 端口十六进制，`Z:"Description"` 多行 | True |
| `write_mobaxterm_sessions(*, sessions, folder, encoding)` | `.mxtsessions`（`[Bookmarks]`/`[Bookmarks_1]`），CRLF | 不含口令；SSH(#109#0)/RDP(#91#4)/Telnet(#98#1) 会话串 | — |
| `write_mobaxterm_ini(*, sessions, master_password, folder, encoding)` | `MobaXterm.ini`：`[Misc]`+`[Bookmarks]`+`[Passwords]` | `ssh22:user@host=<base64>`：主密码模式 AES-256-CFB8，key=SHA512(主密码)[:32]，IV=AES-ECB(key, 0¹⁶) | True（见限制） |
| `write_finalshell_conn(*, name, host, username, password, port, description, conn_id, dt, rng)` | `<id>_connect_config.json`（`meta["suggested_name"]`） | `password`：base64(8 字节头 + DES 块对齐数据)，**格式正确的虚构密文** | False |
| `write_navicat_ncx(*, connections, win_user="lcbnk")` | `.ncx`，`<Connections Ver="1.1">`，CRLF | `Password` / `SSH_Password`：Navicat 12+ AES-128-CBC（key `libcckeylibcckey`、iv `libcciv libcciv `、PKCS#7、大写 hex），`navicat_decrypt` 可解回；`win_user` 是 SettingsSavePath 里的 Windows 用户名（默认 lcbnk 不变，其他行业传本单位人员账号） | True |

单独可用的算法函数：`md5_crypt`、`cisco_type7_encode/decode`、`cisco_type8`、`cisco_type9`、`cisco_salt`、`x25519`、
`x25519_public`、`wg_keypair`、`fortigate_ak1`、`fortigate_sh2`、`fortigate_enc_encrypt/decrypt`、`navicat_encrypt/decrypt`、
`securecrt_v2_encrypt/decrypt`、`xshell_encrypt/decrypt`、`mobaxterm_encrypt/decrypt`；虚构密文生成器
`dpapi_blob_fake`、`huawei_cipher_fake`、`huawei_irreversible_fake`、`h3c_cipher_fake`、`h3c_hash_fake`、
`finalshell_password_fake`、`fake_pem`、`openvpn_static_key`。

网络设备通用数据结构（四个厂商函数共用）：

```python
interfaces = [{"name": "GigabitEthernet0/1", "description": "To-Core", "address": "10.20.0.1/24",  # 或 "ip"+"mask"
               "shutdown": False, "acl_in": "MGMT"}]
acls = [{"name": "MGMT"} 或 {"number": 3000}, "rules": [
         {"action": "permit", "protocol": "tcp", "src": "10.20.0.0/24", "dst": "10.20.9.10",
          "dst_port": 22 /"1000-2000"/(1000, 2000), "src_port": None, "log": False, "remark": "说明"}]}]
snmp = [{"community": "Lcbnk-RO", "access": "RO"/"RW"/"read"/"write", "acl": 2000}]
users = [{"name": "admin", "password": "…", "privilege": 15, "type": 9, "store": "hash"}]
```

地址写法 `"any"` / `"10.0.0.5"`（主机）/ `"10.0.0.0/24"`；Cisco 渲染为 `any`/`host x`/`net wildcard`，华为/H3C 渲染为
`source net wildcard`（主机通配 0），FortiGate 渲染为 firewall address + service custom + policy。

更多示例：

```python
T.write_rdp(full_address="10.20.1.50:3389", domain="CORP", username="administrator", password="Rdp#2024", rng=rng)
T.write_wireguard(interface={"address": "10.8.0.2/24", "dns": "10.8.0.1"},
                  peers=[{"endpoint": "wg.example.com:51820", "allowed_ips": "0.0.0.0/0", "preshared_key": True}], rng=rng)
T.write_reg(keys=[{"path": r"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon",
                   "values": {"AutoAdminLogon": "1", "DefaultPassword": "Reg#2024"}}])
H, E = T.HclBlock, T.HclExpr
T.write_terraform(blocks=[H("variable", "db_password", body={"type": E("string"), "sensitive": True}),
                          H("resource", "aws_db_instance", "main", body={"password": E("var.db_password")})])
T.write_navicat_ncx(connections=[{"name": "prod", "type": "mysql", "host": "10.20.2.30",
                                  "username": "root", "password": "Ncx#2024"}])
```

## 5. 自测与验证

- 生成：`fmtkit/_selftest/textfmt.py` 的 `run(mb, rng)` 生成 48 个样本（`textfmt/...`）：6 种编码各一个 txt，
  csv/tsv/json/jsonl/yaml/xml/ini/conf/properties/env/log/md/sql 各一个，以及 rdp、ovpn、wg0.conf、ssh_config、
  tnsnames.ora、odbc.ini、Cisco/华为/H3C V7/H3C V5/FortiGate、.reg、plist(XML/二进制)、ipynb、har、Postman、
  OpenAPI(YAML/JSON)、.tf/.tfvars/.tfstate、Xshell 6 与 5.0 的 .xsh、SecureCRT、.mxtsessions、MobaXterm.ini、FinalShell、.ncx。
- 独立验证：`python3 -m fmtkit._selftest.textfmt_check [输出目录]`（需要 openssl；soffice/pdftotext/PyYAML/ruby/
  xmllint/jq 存在时做额外交叉验证）。内容：同种子两次运行逐字节一致；按 BOM 解码与换行检查；json/plistlib/
  configparser/ElementTree/sqlite3/bash source；自写的 YAML 子集、HCL 子集、Java properties、.reg 解析器；
  `openssl passwd -1` 校验 MD5-crypt；独立 type 7 解码与 scrypt 重算；openssl 解 Navicat/SecureCRT/FortiGate ENC/
  MobaXterm CFB8；openssl 由私钥推 X25519 公钥；独立 RC4 解 Xshell；hashcat 公开示例哈希（Cisco type 8/9、
  FortiGate AK1）、RFC 7748 X25519 向量；每个 planted 值与标记在解码文本中；每个 `Artifact.texts` 都能在文件中找到。

## 6. 已知限制 / 部分支持

- **格式正确的虚构密文（real=False）**：华为 `cipher %^%#…%^%#`、`irreversible-cipher $1a$…$`；H3C `$c$3$…`、
  `$h$6$…`（摘要用 SHA-512(盐+口令) 计算，长度结构对但不保证与真机一致）；FinalShell `password`（真实算法用
  Java Random 派生 DES 密钥，标准库无 DES，未实现）；RDP DPAPI blob（依赖 Windows 用户主密钥，无法离线生成可解密的
  blob）。这些密文的明文都在 `meta["credentials"]`。华为 / H3C 密文长度按经验规则生成，未与真机逐字比对。
- 按公开分析实现、未在真实软件上核对：FortiOS SH2（与 AK1 同构；AK1 已用 hashcat 示例验证）；FortiOS `ENC` 可逆字段
  用 CVE-2019-6693 的旧密钥（FortiOS 6.2 之前），新版本换了密钥且密文更长；Xshell ≥7.0 的密钥派生规则；
  MobaXterm 主密码模式（未实现"无主密码"模式与 `[Sesspass]` 主密码校验值）；MobaXterm 会话串字段顺序按公开样例拼装。
- Xshell 口令密钥依赖 Windows 用户名与 SID，这里使用虚构值（`meta["win_user"/"win_sid"]`），所以在真实机器上
  Xshell 会认为口令无法解密——这正是"格式正确的测试密文"的预期效果。
- ovpn 未传证书时 `<ca>/<cert>/<key>` 是 PEM 外形的随机 base64，不是合法 DER；需要可被 openssl 解析的证书请由调用方
  传入（例如 fmtkit 证书模块或 openssl 生成的 PEM 文本）。
- YAML 只实现序列化（块风格 + 双引号），不输出锚点 / 多文档 / 块标量；datetime 输出为未加引号的 ISO 时间戳。
  HCL 只覆盖属性、块、字符串、数字、布尔、null、元组、对象与原样表达式（`HclExpr`），不生成 heredoc 与 for 表达式。
- Python 的 expat 不支持多字节 GBK XML 的解析（标准库限制）；`write_xml(encoding="gbk")` 输出经 xmllint 验证良构。
- `.reg` 中 `hex(1)/hex(2)/hex(7)` 值里的字符串只有经 .reg 解析才能得到，这些字符串仍列在 `texts` 中。
- Navicat 11 及以前（Blowfish）、SecureCRT `Password`（V1, Blowfish）、Xshell 公钥文件未实现。
- `format` 字段：自测里按 fmtkit/appendix_b.py 的取值填写（如 `cisco_ios`、`huawei_vrp`、`h3c_comware`、`fortigate`、`wireguard`、`odbc`、`plist_xml`/`plist_binary`、`postman_collection`、`openapi`、`securecrt`、`mobaxterm_ini`、`finalshell`，其余为扩展名），网络设备另加 `vendor` 字段；ssh_config 用 `ssh_config`
  （文件无扩展名）。

## 7. 与附录 B 格式清单的对应

| 类别 | 格式 | 函数 |
|---|---|---|
| 纯文本 / 编码 | txt（UTF-8 / UTF-8 BOM / GBK / GB18030 / UTF-16LE BOM / UTF-16BE BOM，LF/CRLF） | `write_text` |
| 结构化文本 | csv、tsv、json、jsonl、yaml、xml、ini/conf、properties、env、log、md、sql | `write_csv` … `write_sql` |
| 远程访问 | rdp、ovpn、WireGuard conf、ssh_config | `write_rdp`、`write_ovpn`、`write_wireguard`、`write_ssh_config` |
| 数据库连接 | tnsnames.ora、odbc.ini、Navicat ncx | `write_tnsnames`、`write_odbc_ini`、`write_navicat_ncx` |
| 网络设备 | Cisco IOS、华为 VRP、H3C Comware 5/7、FortiGate | `write_cisco_ios`、`write_huawei_vrp`、`write_h3c_comware`、`write_fortigate` |
| Windows / Apple | .reg、plist（XML / 二进制） | `write_reg`、`write_plist` |
| 开发 | ipynb、har、Postman v2.1、OpenAPI 3（YAML/JSON）、Terraform tf/tfvars/tfstate | `write_ipynb`、`write_har`、`write_postman_collection`、`write_openapi`、`write_terraform`、`write_tfvars`、`write_tfstate` |
| 终端客户端 | Xshell .xsh、SecureCRT 会话 ini、MobaXterm mxtsessions / MobaXterm.ini、FinalShell 连接 JSON | `write_xshell_session`、`write_securecrt_session`、`write_mobaxterm_sessions`、`write_mobaxterm_ini`、`write_finalshell_conn` |

（附录 B 原文编号未提供给本模块，协调者合并时请按附录 B 的条目编号补齐对应列。）

## 8. 需要在 Windows 上复测

- 用 mstsc 打开 `jump.rdp`（应能读出地址 / 用户名；口令 blob 无法解密，mstsc 会提示输入口令）。
- 用 regedit 导入 `autologon.reg`（建议在虚拟机内）或用记事本查看编码（应显示为 "UTF-16 LE"）。
- 记事本打开 `enc_*.txt` 确认编码识别；Excel 打开 `staff_accounts.csv` 中文不乱码。
- 安装了相应软件时：Xshell 导入 `.xsh`、SecureCRT 读取会话 ini、MobaXterm 导入 `.mxtsessions`、Navicat 导入 `.ncx`
  （Navicat 应能解出口令）、FinalShell 读取连接 JSON（口令为虚构密文，预期无法解密）。
