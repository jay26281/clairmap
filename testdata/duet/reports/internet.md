# internet（互联网）测试语料报告

生成脚本：`testdata/generators/internet.py`（单位画像与主流程）+ `testdata/generators/internet/`（_util 与 office、sheets、pdfimg、text、code、ops、mailarc 七个模块）+ 共享工具 `testdata/generators/_lib/`（未改动）。内容按 README 第 6 节 internet 画像单独编写，围绕 K8s 与容器、CI/CD、配置中心、用户中心与风控、推荐与数仓、云账号与对象存储、灰度发布、On-call 展开。

全部内容虚构。单位、人员、合作方、系统名均为编造；域名只用 `*.example`，公网地址只用 192.0.2.0/24、198.51.100.0/24、203.0.113.0/24 与 2001:db8::/32，AWS 密钥只用官方 EXAMPLE 值。

## 0. 单位画像摘要

- 单位：芃屿网络科技有限公司（芃屿科技），本地生活电商与内容社区 App“屿集”的运营方。域名 `pengyu-tech.example`，AD 域 `PENGYU` / `corp.pengyu-tech.example`。生产 K8s 集群 prod-ly1 托管在栈桥云临屿一号机房。
- 部门 9 个：平台研发部、SRE 运维部、安全部、数据部、产品部、客服部、法务部、行政部、风控与支付部。
- 人员 46 名。姓名、拼音账号、部门和岗位是手写的，工号、手机、邮箱、身份证号和分机按固定种子生成。
- 业务系统 17 个：用户中心、支付网关、订单服务（16 分库）、推荐服务（Milvus 向量库）、配置中心 pyconf、对象存储（S3 兼容）、日志平台（ES）、监控告警（Prometheus + Grafana）、CI/CD、容器平台（Kubernetes）、数据仓库（ClickHouse + Hive）、App 网关、镜像仓库 Harbor、运维堡垒机、统一认证（SSO / LDAP）、客服工单系统、风控引擎。
- 网络：
  - 10.81.0.0/16 按用途分段：基础设施 .10、交易虚机 .20、推荐与风控 .30、存储 .40、日志监控 .50、K8s 节点 .60、数仓 .70、办公网 .100/22、客服坐席区 .104/24、VPN 池 .200。
  - 容器网段 172.20.0.0/16，其中 Pod 172.20.0.0/17，Service 172.20.128.0/20。
  - IDC 出口 203.0.113.16/28，CDN 与第三方回调 198.51.100.0/26，IPv6 2001:db8:81::/48。
  - 网络设备 4 台：PY-BR-RT01 是 Cisco 风格，PY-CORE-SW01 是华为风格，PY-OA-SW03 是 H3C 风格，PY-FW-IDC01 是 FortiGate 风格。
- 外部单位 6 家（虚构）：
  - 栈桥云：IDC 托管与云主机。
  - 羽信通讯：短信通道。
  - 汇岚支付：支付通道与清结算。
  - 衡安信息：渗透测试。
  - 知微客服：外包坐席。
  - 律衡律所：个人信息保护法律顾问。
- 时间线：2026 年 4—11 月。
  - 5 月 12 日：K8s 1.30 升级。
  - 6 月 18 日：大促。
  - 8 月 17 日：白帽经 SRC 报告对象存储公开桶。
  - 9 月：配置中心迁移；9 月 30 日 SRE 口令库上线。
  - 10 月 15 日：支付网关 P1 故障，412 笔重复扣款。
  - 10 月：屿集 6.8 灰度。
  - 11 月 11 日：双十一值守。
- 共用口令：画像里定义了 20 组（LDAP 初始口令、历史 root、Harbor 默认、Redis、外包 VPN、坐席统一口令、网络设备、数仓、MinIO、配置中心等）。加上文件里新增的几处，生成后统计出 21 个跨 ≥3 种格式的口令复用组。

## 1. 数量统计

文件 149 个，埋设值 1048 个。

### 按格式（format）

| format | 文件数 | format | 文件数 | format | 文件数 |
|---|---:|---|---:|---|---:|
| eml | 6 | log | 6 | docx | 5 |
| pdf | 5 | xlsx | 5 | netdev | 4 |
| png | 4 | yaml | 4 | zip | 4 |
| jpg | 3 | xml | 3 | cfg | 2 |
| conf | 2 | csv | 2 | noext | 2 |
| pptx | 2 | txt | 2 | 7z | 1 |
| adoc | 1 | authorized_keys | 1 | bat | 1 |
| binary | 1 | bmp | 1 | bz2 | 1 |
| c | 1 | cer | 1 | crt | 1 |
| cs | 1 | der | 1 | doc | 1 |
| docm | 1 | drawio | 1 | env | 1 |
| et | 1 | finalshell | 1 | gif | 1 |
| go | 1 | gz | 1 | har | 1 |
| html | 1 | ini | 1 | ipynb | 1 |
| java | 1 | jks | 1 | json | 1 |
| kdbx | 1 | key_openssh | 1 | key_pem | 1 |
| known_hosts | 1 | kt | 1 | md | 1 |
| mht | 1 | mobaxterm | 1 | msg | 1 |
| ncx | 1 | odbc_ini | 1 | odp | 1 |
| ods | 1 | odt | 1 | ofd | 1 |
| openapi | 1 | ovpn | 1 | p12 | 1 |
| pem | 1 | pfx | 1 | php | 1 |
| plist | 1 | postman | 1 | ppk | 1 |
| pptm | 1 | properties | 1 | ps1 | 1 |
| py | 1 | rar | 1 | rb | 1 |
| rdp | 1 | reg | 1 | rs | 1 |
| rst | 1 | rtf | 1 | securecrt | 1 |
| sh | 1 | sql | 1 | sqlite | 1 |
| ssh_config | 1 | ssh_pub | 1 | tar | 1 |
| tf | 1 | tfstate | 1 | tfvars | 1 |
| tgz | 1 | tif | 1 | tnsnames | 1 |
| toml | 1 | ts | 1 | tsv | 1 |
| tsx | 1 | vbs | 1 | vsdx | 1 |
| webp | 1 | wireguard | 1 | xls | 1 |
| xlsm | 1 | xsh | 1 | xz | 1 |

### 埋设值按实体类型

| 实体类型 | 个数 | 实体类型 | 个数 |
|---|---:|---|---:|
| ip | 87 | domain | 9 |
| url | 35 | email | 62 |
| phone | 154 | id_card | 45 |
| bank_card | 21 | uscc | 5 |
| account | 106 | credential | 167 |
| private_key | 4 | access_key | 11 |
| connection_string | 8 | password_hash | 26 |
| certificate | 5 | mac | 6 |
| cidr | 13 | host | 55 |
| business_system | 18 | person | 179 |
| organization | 15 | department | 17 |

### 7 种风险（声明该风险的文件数）

| 风险 | 说明 | 文件数 |
|---|---|---:|
| plaintext_credential | 明文凭据暴露 | 101 |
| password_reuse | 口令复用 | 73 |
| privileged_account_exposure | 高权限账号暴露 | 63 |
| default_or_weak_password | 默认 / 弱口令 | 31 |
| bulk_pii_exposure | 大量个人信息暴露 | 24 |
| sensitive_hidden_content | 隐藏内容含敏感信息 | 10 |
| external_reference_honeytoken | 外链 / 蜜标 | 31 |

### 28 个特征（声明该特征的文件数）

| 特征 | 说明 | 文件数 | 特征 | 说明 | 文件数 |
|---|---|---:|---|---|---:|
| hidden_sheet | 隐藏工作表 | 2 | very_hidden_sheet | 深度隐藏工作表 | 1 |
| hidden_row | 隐藏行 | 1 | hidden_column | 隐藏列 | 2 |
| hidden_slide | 隐藏幻灯片 | 2 | hidden_text | 隐藏文字 | 2 |
| comment | 批注 | 4 | revision | 修订痕迹 | 2 |
| speaker_notes | 演讲者备注 | 4 | doc_properties | 文档属性含信息 | 29 |
| macro_flag | 宏工程存在 | 3 | merged_cells | 合并单元格 | 6 |
| multi_row_header | 多行表头 | 1 | embedded_image_ocr | 内嵌图片含文字 | 3 |
| image_only_pdf | 无文本层的 PDF 页 | 1 | password_required | 需要密码才能打开 | 8 |
| extension_mismatch | 扩展名与实际格式不符 | 1 | nested_archive | 压缩包嵌套 | 1 |
| gbk_filename | 压缩包内 GBK 文件名 | 1 | non_utf8_encoding | GBK / GB18030 / UTF-16 编码 | 12 |
| key_path_config | 配置键路径含敏感键 | 9 | attachment | 邮件附件 | 4 |
| external_template | 远程模板引用 | 1 | external_image | 外链图片 | 2 |
| unc_path | UNC 路径 | 8 | pdf_uri_action | PDF 链接动作 | 2 |
| pdf_launch_action | PDF 启动动作 | 1 | large_table | 大表格（≥ 500 行） | 2 |

### gaps（工具包不支持、未生成的附录 B 条目）

- xlsb：BIFF12 二进制工作簿：没有可用的写入器，自行实现后也无法用 Excel 验证
- ppt：PowerPoint 97 二进制记录树无生成工具，自行实现无法用 PowerPoint 验证
- wps：WPS 文字二进制格式没有公开规范，也没有 WPS 可供验证
- dps：WPS 演示二进制格式与 ppt 同构，同样无法生成
- evtx：EVTX 为分块 + BinXML 模板的二进制格式，带 CRC；没有写入工具，且不允许导出本机真实日志
- mdb：Jet / ACE 格式未公开，没有写入工具

## 2. 第 6.1 节验收命令的实际输出摘要

以下命令都在本环境（Linux，Python 3.13.18）实际运行过，没有使用任何宽松参数。表中是跨行业相似度返工之后的最后一轮结果。

| 检查 | 命令 | 结果 |
|---|---|---|
| 生成 | `python3 testdata/generators/internet.py` | 退出码 0；末行“数量与篇幅下限：全部满足” |
| validate | `python3 -m fmtkit.validate ../corpus/internet --strict` | 退出码 0：`汇总：文件 149 个（2909.0 KB），埋设值 1048 个：已核验 1048（其中依据 ocr_text 65）；错误 0，警告 0。通过` |
| coverage | `python3 -m fmtkit.coverage ../corpus/internet --markdown` | 退出码 0。本行业一行：`\| internet \| 149 \| 1048 \| 6 \| 2688.4 \| 100 \| 7 \|`；7 种风险全部非 0；“没有任何文件触发的结构（0）：无”；“fmtkit 不支持（应登记在 gaps）的附录 B 条目（6）：xlsb、ppt、wps、dps、evtx、mdb” |
| windows_check | `python3 -m fmtkit._selftest.windows_check ../corpus/internet` | 退出码 0，`合计 18 项：失败 0，跳过 10`（见下表） |
| 确定性 | PYTHONHASHSEED=1 与 =2 各生成一次，`find … \| sort -z \| xargs -0 sha256sum` 后 diff | `两次生成一致`（150 个文件，含 manifest.json） |
| winpath_check | `python3 -m fmtkit._selftest.winpath_check ../corpus/internet` | 退出码 0：`路径检查：文件与目录 318 个，压缩包成员 19 个，问题 0 个。通过` |
| 工具包未改动 | `sha256sum -c --quiet /home/user/tools.sha256 && echo 工具包未改动`（在 testdata/tools 下） | `工具包未改动` |

windows_check 汇总表如下。Linux 上只有 openssl 能运行，其余 10 项缺少 Windows 工具而跳过，这 10 项**未验证**：

```text
检查               通过     失败     跳过
7z                0      0      1
tar               0      0      1
openssl           8      0      0
sshkeygen         0      0      1
certutil          0      0      1
opc               0      0      1
gdi               0      0      1
edge              0      0      1
pdf               0      0      1
jet               0      0      1
richedit          0      0      1
合计 18 项：失败 0，跳过 10
```

抽查：用 `spot2.py internet` 读了 13 个文件的正文，结果与场景一致，没有凑数的空话。

- 抽查的 13 个文件：
  - K8s 升级方案 docx、On-call 交接 docx。
  - 密钥台账 xlsx、员工通讯录 xlsx。
  - 等保测评摘要 pdf、大促回滚指引 pdf。
  - 作战室白板 jpg、kubectl 终端 png。
  - 知微坐席开通 eml、Re 解压码 eml。
  - VPN 登录审计 csv（返工后的新表头）。
  - 支付网关 `.env` 配置、Cisco 边界路由器配置。
- On-call 交接 docx 有 39 段，没有重复段落。
- K8s 升级方案 docx 有 3 段重复，都是服务器规格表里的单元格（“32C128G”出现 3 次、“16C64G”出现 2 次），不是正文重复。
- spot2 对 xlsx 报的“重复文本段”数来自 OOXML 包内的内容类型和关系文本，不是表格内容重复。

两项全量扫描：

- 同一个 `spot2.py` 对全部 149 个文件扫了占位词，需求列出的 6 个占位词命中 0。
- `dupcheck.py internet` 输出“跨文件重复的中文长句： 0”。

体积：语料目录合计 3.9 MB，没有超过 2 MB 的单个文件。

## 3. 没做到的地方与不满意的样本

- windows_check 有 10 项在 Linux 上跳过，未验证，需要在 Windows 上复验（第 6.2 节）。这 10 项是 7z、tar、ssh-keygen、certutil、.NET、System.Drawing、Edge、Windows.Data.Pdf、Jet 和 RichEdit。
- 图片在 Linux 上由纯 Python 后端渲染，中文画成方块，属于预期行为。图片里的文字只按 `ocr_lines` 登记为 `ocr_text`，没有人工看图。
- 附录 B 中 xlsb、ppt、wps、dps、evtx、mdb 6 项工具包不支持，由 Corpus 登记为 gaps，未生成。
- 华为 VRP、H3C Comware、FinalShell 的口令密文是工具包生成的格式正确的虚构密文（meta 中 real=False），真实算法解不开。Cisco type 5/7/9、FortiOS ENC、SecureCRT V2、Navicat 和 Xshell 用的是真实算法。
- 华为与 H3C 的写入函数总把 SNMP 团体名存成 cipher，没法让拓扑图 vsdx 里的读写团体名与这两台设备构成明文复用。最后放到 Cisco 边界路由器上作为 RW 团体名。核心交换机因此只剩 cipher 形式的账号，只声明了 privileged_account_exposure 一种风险。
- 为避开两处校验误报（见第 4 节），有两处改动偏离了画像：
  - 办公网接入交换机 PY-OA-SW03 的管理接口用 /24，而画像里办公网是 /22。
  - 员工通讯录的列顺序调整为邮箱在分机前，不是最自然的排法。
- 两份根 CA 证书（crt / cer）的风险只能挂 external_reference_honeytoken。依据是主题 emailAddress 里的单位域名，算是牵强；证书写入函数不支持 CRL / AIA 地址，没有更合适的外链可埋。
- 7z 用纯 Python 的 `seven_zip_py`，不加密；rar 只有存储方式。加密压缩包只有 ZipCrypto zip 一种，按要求不调用外部程序。
- KeePass 库只有 6 个条目，App 本地 SQLite 缓存是 3 张小表（6 个账号、24 条地址），体量偏小。
- 工具包运行时会在 `testdata/tools/.fmtkit-cache/` 写密钥缓存。这是工具包自身行为，源码 sha256 校验一致。
- 没有用 Office、WPS、Outlook、KeePass、Navicat 等真实软件打开验证文件。可读性只靠 fmtkit 抽取与 validate 核验。
- 初稿有 12 条场景 / 正文与先完成行业过于相似，已按本行业业务改写。另有 2 条是 doc 与 xlsm 里的 OLE / VBA 结构数据被解成汉字的乱码行，属于工具包写出的结构，未改。
  - 改写了 11 条场景：FortiGate 备份、Xshell 会话、网关私钥、IIS PFX、JKS 与 server.xml、ed25519 公钥、known_hosts、tfstate、解压码回复邮件、汇岚差异确认 msg。
  - 解压码回复邮件和汇岚差异确认 msg 的正文也一并重写。
  - 重写了 VPN 登录审计 csv 的表头和列：SSO 账号、认证方式、终端与客户端版本、网关判定。
  - 顺带改写了几条虽未超阈值、但沿用了 energy 写法的内容：坐席资料邮件正文、HTML 演练通报、VPN 日志 xz、改名 .txt 的探针包。
  - 改后运行 `xcheck.py internet`，只剩上述 2 条结构数据。

## 4. 绕开的工具包缺陷

两条新缺陷的完整记录见 `/mnt/project-files/duet-industries/notes/internet-toolkit-issues.md`。

### 4.1 write_properties 转义问题

同 energy 报告 4.1。internet 的 `平台研发部/risk-engine/src/main/resources/application-prod.properties` 用 `textfmt.write_text(body, ext="properties", marker_prefix="# ")` 手写，值中的 `#`、`!`、`@` 不转义，埋设值能正常核验。

### 4.2 xlsx 相邻单元格在平铺抽取文本里无分隔拼接，导致“非保留的地址”误报

- 现象：
  - 员工通讯录 xlsx 中，邮箱一列后面紧接“办公域账号”列（`PENGYU\…`），validate --strict 报警告：`fictional | 正文中出现非保留的地址：邮箱域名 …examplepengyu`。
  - 原因：`extract.xml_texts` 的变体 1 把全部文本节点直接拼接，本意是应对 Word 把一句话拆成多个 run，但它也作用于 SpreadsheetML 的单元格和共享字符串。`_EMAIL_RE` 于是把下一格的字母吃进了域名。
- 最小复现（testdata/tools 下）：

  ```python
  from fmtkit.ooxml.xlsx import XlsxBuilder
  from fmtkit import extract as X
  import re
  b = XlsxBuilder(); b.add_sheet("s", [["邮箱", "账号"], ["a@corp.example", "PENGYU\\a"]])
  t = "\n".join(X.extract(b.build().data, "t.xlsx").texts)
  print(re.findall(r"corp\.example\w*", t))   # ['corp.examplePENGYU', 'corp.example']
  ```

- 绕开：把“邮箱”列移到“分机”列（数字开头）之前，sheets.py 里有注释说明。
- 建议修改：

  ```diff
  --- a/fmtkit/extract.py
  +++ b/fmtkit/extract.py
  @@ def xml_texts(data: bytes, out: List[str], drawio: bool = True) -> Optional[str]:
           tag = _local(el.tag)
           if tag in _BLOCK_TAGS:
               blocky.append("\n")
  +        if tag in ("c", "si") and flat:   # SpreadsheetML 单元格 / 共享字符串：平铺变体也要分隔
  +            flat.append("\t")
  ```

- 验证情况：
  - 已在 scratchpad 里的工具包副本上打补丁，复现输出变为 `['corp.example', 'corp.example']`。只加 `c` 不够，因为 XlsxBuilder 把字符串写在 sharedStrings 的 `<si>` 里。
  - 用补丁副本对本行业语料跑 validate --strict：1048 个埋设值全部核验，0 警告。另有 2 个错误，只因副本目录名与 generator 路径不同。
  - 没有在补丁版上跑工具包自测，也没有检查其他行业语料。

### 4.3 非 /24 的点分子网掩码被当成公网 IPv4 误报

- 现象：
  - H3C 接入交换机配置 `ip address 10.81.100.1 255.255.252.0` 触发警告：`fictional | 正文中出现非保留的地址：IPv4 255.255.252.0`。
  - 原因：`conventions.py` 的 `allowed_special_ipv4` 只放行 `255.255.255.0/24`，所以 255.255.252.0、255.255.254.0、255.255.240.0、255.255.0.0 都会被报。
  - 网络设备配置里写点分掩码是常态，/16～/23 网段都会撞上。
- 最小复现：`[ids.ip_allowed(x) for x in ("255.255.255.0", "255.255.252.0", "255.255.0.0")]` 得到 `[True, False, False]`。
- 绕开：PY-OA-SW03 的 Vlan-interface100 改为 /24。
- 建议修改（validate.py 虚构数据扫描，跳过连续 1 位的掩码）：

  ```diff
       for m in _IPV4_RE.finditer(corpus):
           a = m.group(1)
  +        n = int.from_bytes(bytes(int(x) for x in a.split(".")), "big")
  +        if n and (n | (n - 1)) == 0xFFFFFFFF:      # 点分子网掩码，如 255.255.252.0
  +            continue
  ```

- 验证情况：
  - 只验证了表达式本身：255.255.252.0、255.255.0.0 判为掩码；10.81.100.1、203.0.113.17、255.0.255.0 不判为掩码。
  - 副作用：128.0.0.0 这类掩码形状的地址也会被放过；如介意，可再加 `a.startswith("255.")`。

### 4.4 使用中遇到、但不算缺陷的情况

- env 格式要求扩展名为 `.env` 或无扩展名，所以 `.env.prod` 会报格式不符。支付网关配置因此放在 `deploy/prod/.env`。
- `ssh_config` 格式不接受 `ning.siyuan-laptop-ssh_config` 这类带后缀的文件名，改为目录 `ning.siyuan-laptop/` 下的 `config`。
- PDF 表格单元格会自动换行，长 URL 放在表格里时埋设值核验不到，所以把它移到了正文段落。

## 附：文件计划与场景清单

| # | 路径 | format | 场景 |
|---:|---|---|---|
| 1 | CI/build-win01/agent-pipeline-kefu-desktop-20261103.log | log | CI 的 Windows 构建机 build-win01 在 11 月 3 日打包客服桌面端时的流水线日志（PowerShell 重定向，UTF-16），签名步骤把代码签名证书口令带进了命令行 |
| 2 | CI/runner-03/.docker/config.json | json | CI/CD 工程师鄢家豪在 GitLab runner-03 上用 admin 执行 docker login 后留下的 ~/.docker/config.json，凭据以 base64 明文保存 |
| 3 | SRE/MobaXterm/SRE生产会话.mxtsessions | mobaxterm | 网络工程师聂远导出的 MobaXterm 会话书签，覆盖堡垒机、客服服务器和两台交换机（办公网交换机仍用 Telnet） |
| 4 | SRE/Navicat/生产数据库连接（骆诗雨导出）.ncx | ncx | DBA 骆诗雨换电脑时从 Navicat 导出的生产库连接，含用户中心、支付、风控三个库和经堡垒机的 SSH 隧道口令 |
| 5 | SRE/SecureCRT/Sessions/k8s-master-1.ini | securecrt | 容器平台负责人凌峰 SecureCRT 里保存口令的 K8s master-1 root 会话，5 月升级时创建 |
| 6 | SRE/Xshell/Sessions/ucenter-db01-root.xsh | xsh | 公开桶事件当晚骆诗雨为直连 ucenter-db01 拉 binlog 临时建的 Xshell 7 会话，勾了记住口令，存下的是 2019 年那批虚机的 root 口令 |
| 7 | SRE/backup-host/etc/my.cnf | cfg | DBA 骆诗雨在备份机上配置的 my.cnf，为让夜间备份脚本免输口令在 client 节写了用户中心备份账号口令 |
| 8 | SRE/backup-host/scripts/backup_ucenter_db.sh | sh | DBA 骆诗雨部署在备份机上的用户中心每日备份脚本，备份账号口令和 MinIO 根账号密钥都写在变量里 |
| 9 | SRE/haproxy/haproxy.cfg | cfg | 机房 SLB 后面那组 HAProxy 的配置，统计页开启了管理功能，登录口令是 admin:haproxy@123 这种默认格式 |
| 10 | SRE/jump/etc/hosts | noext | 容器平台负责人凌峰 5 月 K8s 升级前为防 DNS 故障在堡垒机 /etc/hosts 里写的兜底解析，列全了生产核心系统和数据库主机 |
| 11 | SRE/kubeconfig/prod-ly1-oncall.yaml | yaml | 鄢家豪为双十一值守放到 SRE 共享盘的 prod-ly1 值班 kubeconfig，用长期有效的服务账号令牌并关闭了证书校验 |
| 12 | SRE/log-shipper/src/main.rs | rs | SRE 宁思远替换 Filebeat 的 Rust 日志采集试点程序，暂时用 Kafka 超级账号 kafka-admin 的 SCRAM 口令写死在常量里 |
| 13 | SRE/nginx/conf.d/internal-tools.conf | conf | SRE 宁思远搭的内部工具统一入口 nginx 配置，为让 Kibana 免登录把 elastic 超级用户凭据做成 basic auth 头透传 |
| 14 | SRE/scripts/oncall_rota.rb | rb | SRE 滕书豪写的 On-call 轮值 Ruby 脚本，每周把值班人和手机号推到告警群，IM 机器人令牌写在 webhook 地址里 |
| 15 | SRE/ssh/jump-test01_authorized_keys | authorized_keys | 测试跳板机 jump-test01 root 的 authorized_keys，渗透测试结束一个多月后衡安的公钥还没清理 |
| 16 | SRE/ssh/keys/id_ed25519_py | key_openssh | SRE 宁思远登录堡垒机用的 ed25519 私钥，未设口令，跟 ssh_config 放在同一个备份目录 |
| 17 | SRE/ssh/keys/id_ed25519_py.pub | ssh_pub | 宁思远贴到堡垒机“个人公钥”页的 ed25519 公钥文件，注释 ning.siyuan@jump 让审计一眼对上了同目录的私钥 |
| 18 | SRE/ssh/known_hosts | known_hosts | 宁思远 MacBook 里的 ~/.ssh/known_hosts，主机名虽是 \|1\| 哈希，但只有三条，把 10.81.0.0/16 和 *.pengyu-tech.example 常用名枚举一遍就能对出堡垒机、用户中心库和日志节点 |
| 19 | SRE/ssh/ning.siyuan-laptop/config | ssh_config | SRE 宁思远笔记本上的 SSH 客户端配置，经堡垒机跳转到 K8s master、用户中心主库和日志热节点 |
| 20 | SRE/wireguard/sre-home-wg0.conf | wireguard | 容器平台负责人凌峰自己搭的居家值班 WireGuard 隧道配置，绕过 SSL VPN 直连 IDC 和 Pod 网段 |
| 21 | SRE/作战室/双十一值守须知（内网门户存档）.html | html | SRE 运维部发布在内网门户的双十一值守须知页面存档，页面里嵌有外链跟踪像素（蜜标） |
| 22 | SRE/口令库/SRE生产口令库.kdbx | kdbx | SRE 共享盘上的 KeePass 口令库，9 月底台账复核后由卢景行建立，集中保存堡垒机、域管理员、Jenkins、MinIO 和网络设备口令 |
| 23 | SRE/台账/生产环境账号与密钥台账（2026Q3）.xlsx | xlsx | SRE 负责人卢景行维护、DBA 骆诗雨 9 月 30 日季度复核的生产账号与密钥过渡台账，口令在隐藏表，三家云厂商的访问密钥在深度隐藏表，计划年底迁入 Vault |
| 24 | SRE/成本/2026年10月云资源与IDC成本分摊.xlsm | xlsm | SRE 实习生褚星河 11 月 6 日按部门分摊 10 月云资源与 IDC 成本的带宏工作簿，宏负责标红超预算部门，由卢景行审核后提交行政部 |
| 25 | SRE/手册/大促期间紧急回滚操作指引.pdf | pdf | CI/CD 工程师鄢家豪 11 月 3 日为双十一值守写的紧急回滚 Runbook PDF，Launch 链接直接运行共享盘里的回滚脚本并引用值班 kubeconfig |
| 26 | SRE/文档/日志平台接入手册.rst | rst | SRE 宁思远维护的日志平台接入手册（Sphinx 文档），虚机 Filebeat 配置示例直接用了 elastic 超级用户口令 |
| 27 | SRE/机房/栈桥云临屿一号机房资产清单.ods | ods | SRE 工程师滕书豪 11 月 5 日去机房接收备件时顺带用 LibreOffice 盘点的 B 列 36 台服务器资产清单，表尾备注写了新机柜的带外管理口令 |
| 28 | SSO/LDAP全员账号导出（迁移核对用）.txt | txt | 安全部佟一帆 9 月为 SSO 迁移核对账号，在 Windows 上用 PowerShell 导出 LDAP 全员与系统账号（Out-File 默认 UTF-16），系统账号的描述字段里写着口令 |
| 29 | 产品部/屿集App 6.8灰度发布排期表.et | et | 增长产品经理禹晓萱用 WPS 表格排的屿集 App 6.8 分阶段灰度计划，10 月 15 日因支付故障暂停了一次，表尾附了研发与产品联系人手机号 |
| 30 | 产品部/运营导出/国庆拉新活动注册用户明细.csv | csv | 增长产品经理禹晓萱 10 月 9 日从运营后台导出、用 Excel 另存为 ANSI CSV 发给数据部核对奖励的国庆拉新注册明细（560 人），含完整手机号 |
| 31 | 值班交接/SRE On-call交接说明（第45周 宁思远→滕书豪）.docx | docx | SRE 工程师宁思远 2026 年 11 月 2 日（双十一前一周）交班给滕书豪时写的 On-call 交接说明，日志平台超级用户口令写成了隐藏文字，正文贴了订单服务 CrashLoop 的排查截图 |
| 32 | 培训/新员工研发环境上手指南（宏版）.pptm | pptm | 行政部人事专员裴蕾 7 月为新员工入职培训做的带宏演示文稿，备注里写了测试环境数据库的统一口令 |
| 33 | 安全部/2026年第三季度渗透测试报告（衡安信息）.docx | docx | 安全众测合作方衡安信息 10 月 9 日提交、安全部韶华归档的第三季度渗透测试报告，列出了高危问题涉及的资产与弱口令 |
| 34 | 安全部/SRC白帽奖金发放明细（2026年第三季度）.pdf | pdf | 安全运营佟一帆 10 月 10 日整理、交行政部代发的第三季度 SRC 白帽奖金明细，含 9 名白帽的实名、身份证与收款卡号 |
| 35 | 安全部/VPN登录审计导出（2026年10月）.csv | csv | 安全运营佟一帆从 SSL VPN 设备导出的 10 月登录审计，用来核查渗透测试结束后衡安测试账号是否仍在使用 |
| 36 | 安全部/wiki存档/生产访问申请流程（wiki另存）.mht | mht | 知微客服驻场主管用 IE 另存的芃屿 wiki 页面，生产访问流程说明里写了外包 VPN 统一初始口令 |
| 37 | 安全部/安全意识培训-钓鱼邮件与社工.odp | odp | 安全运营工程师佟一帆 10 月为第四季度全员安全意识培训做的 ODP 课件，备注记了访客 Wi-Fi 口令，一页演练结果设为隐藏 |
| 38 | 安全部/屿集App后台等保三级测评报告（摘要）.pdf | pdf | 安全部负责人阎子墨 6 月底从测评机构正式报告中整理给管理层的等保三级测评摘要，列出了高风险资产 |
| 39 | 安全部/渗透测试/衡安交付/hengan-pt01.ppk | ppk | 衡安信息测试人员第三季度渗透测试交还的 PuTTY 私钥，对应公钥仍留在一台跳板机的 authorized_keys 里 |
| 40 | 安全部/漏洞跟踪台账（SRC与内部发现）.xlsx | xlsx | 安全部应用安全韶华汇总 SRC 白帽、衡安渗透与红队演练发现的 42 个漏洞的跟踪台账，验证时用到的口令和公开桶地址留在隐藏行 |
| 41 | 安全部/生产数据库临时访问审批单-DBA-20261012.docm | docm | SRE 数据库管理员骆诗雨 10 月 12 日为风控分析师阮清扬开通 ucenter 只读从库临时账号时填写的带宏审批单，开通信息栏里写了临时库账号的初始口令 |
| 42 | 客服部/kefu-ticket/Web.config | xml | 客服工单系统（IIS 上的 ASP.NET 程序）的 Web.config，卜子健部署时没有加密 connectionStrings 节，附件目录指向行政 NAS 的共享 |
| 43 | 客服部/kefu-ticket/src/TicketSync/RefundSyncJob.cs | cs | 客服工单系统管理员卜子健 10·15 后写的退款结果同步 Windows 服务，连接串和支付网关内部令牌硬编码在类常量里 |
| 44 | 客服部/交接/双十一夜班交接记录（11-11 客服作战室）.txt | txt | 客服主管麦嘉琪双十一夜班结束时在作战室电脑上用记事本写的交接记录（ANSI 编码），写进了工单系统超级管理员口令和新坐席初始口令 |
| 45 | 客服部/呼叫中心/sip-trunk.conf | conf | 客服部工单系统管理员卜子健在 Windows 电脑上编辑后上传到呼叫中心服务器的 SIP 中继配置（CRLF），含中继口令 |
| 46 | 客服部/坐席工具/KF-PC自动登录域账号.reg | reg | IT 桌面支持桂晨曦给客服区公共电脑做的注册表导入文件，开机自动登录域里的坐席共享账号 |
| 47 | 客服部/坐席工具/SoftPhone/AgentClient.ini | ini | 外包坐席电脑 KF-PC-037 上软电话客户端的配置文件（GBK），分机密码按“分机号@Kf”规则设置并开了自动登录 |
| 48 | 客服部/坐席工具/坐席电脑初始化.bat | bat | 客服部卜子健给双十一新增外包坐席电脑写的初始化批处理（GBK），用客服同步服务账号映射共享盘，口令写在变量里 |
| 49 | 客服部/坐席工具/工单自动登录.vbs | vbs | 卜子健为双十一减少坐席登录排队写的工单系统自动登录 VBScript（GBK），所有坐席共用的初始口令写在脚本里 |
| 50 | 客服部/扫描件/用户账号注销申请书（扫描件）.pdf | pdf | 客服质检戚婉婷 9 月 22 日复核后扫描归档的一份用户手写账号注销申请书，第二页是外包坐席的处理记录 |
| 51 | 客服部/日志/kefu-ticket-ops-20261111.log | log | 客服工单系统（Windows 服务器上的 .NET 程序）11 月 11 日写的坐席操作日志（ANSI 编码），管理员重置口令时把新口令也记进了日志 |
| 52 | 客服部/知微客服外包坐席账号分配表（双十一扩容）.xls | xls | 客服部工单系统管理员卜子健 10 月 30 日为双十一扩容的 40 名知微客服外包坐席批量开账号后，用老版 Excel 格式发给外包方的分配表，初始口令全部相同 |
| 53 | 客服部/远程桌面/KF-APP01工单服务器.rdp | rdp | 工单系统管理员卜子健桌面上保存了口令的 KF-APP01 远程桌面连接，经 RD 网关登录 |
| 54 | 平台研发部/FinalShell/conn/rec-gpu-node07.json | finalshell | 推荐工程开发鲍逸飞 FinalShell 里保存的 GPU 推理节点 root 连接，8 月排查风扇告警时建 |
| 55 | 平台研发部/app-gateway/docs/部署手册.adoc | adoc | 架构师谭一鸣写的 App 网关（APISIX）部署手册 AsciiDoc，Admin API 示例里是安装默认的 admin key，还写了 Dashboard 运维账号口令 |
| 56 | 平台研发部/crash-archive/main.tf | tf | 移动端崩溃日志归档的 Terraform 主文件（腾讯云），PostgreSQL 实例 root 口令直接写在资源块里 |
| 57 | 平台研发部/crash-archive/terraform.tfstate | tfstate | 苗苗本地跑完崩溃归档的 Terraform 后没配远端 backend，state 跟着代码目录进了 Git，PostgreSQL 实例的 root_password 在 attributes 里一字不差 |
| 58 | 平台研发部/crash-archive/terraform.tfvars | tfvars | 同一目录下的 terraform.tfvars，保存腾讯云 SecretId / SecretKey，曾被误提交到代码库 |
| 59 | 平台研发部/nginx-modules/ngx_http_py_sign_module.c | c | 架构师谭一鸣给网关前置 nginx 写的签名校验 C 模块，三个客户端的 HMAC 密钥以静态数组编译进了模块 |
| 60 | 平台研发部/ops-admin/src/pages/refund/RefundReview.tsx | tsx | 前端邝浩然 10 月 16 日为重复扣款批量退款赶出来的运营后台审核页，SSO 不稳时回退用的后台服务令牌写在了组件里 |
| 61 | 平台研发部/ops-admin/调试/运营后台登录抓包（2026-10-16）.har | har | 前端邝浩然 10 月 16 日排查运营后台 SSO 偶发 401 时让资金结算连若曦导出的浏览器 HAR，请求体里有她的登录口令和返回令牌 |
| 62 | 平台研发部/order-service/README.md | md | 订单服务仓库根目录的 README，覃宇航 9 月迁移配置中心时在表格里写了“即将失效”的生产旧口令，至今仍有效 |
| 63 | 平台研发部/pay-gateway/.gitlab-ci.yml | yaml | 支付网关仓库的 .gitlab-ci.yml，10·15 后紧急修复时为了省事把镜像仓库 admin 口令和部署令牌写进了 variables |
| 64 | 平台研发部/pay-gateway/Dockerfile | noext | 支付网关开发车雨桐 10·15 故障后为快速回滚临时把通道参数写进 Dockerfile 的版本，通道客户端证书口令以 ENV 形式进了镜像层 |
| 65 | 平台研发部/pay-gateway/channel/huilan/client.go | go | 支付网关开发车雨桐写的汇岚支付通道 Go 客户端，代码里留着沙箱商户密钥和与 Dockerfile 相同的客户端证书口令 |
| 66 | 平台研发部/pay-gateway/deploy/prod/.env | env | 支付网关部署目录 deploy/prod 下的 .env，10·15 之后为了把通道对账单归档到海外对象存储加入了访问密钥 |
| 67 | 平台研发部/pyconf/调试/pyconf管理接口.postman_collection.json | postman | 架构师谭一鸣配置中心迁移联调用的 Postman 集合，集合变量保存了 pyconf 生产管理员口令，认证用的是新跨应用令牌 |
| 68 | 平台研发部/rec-online/config/rec.toml | toml | 推荐工程开发鲍逸飞维护的推荐在线服务 TOML 配置，向量库与 Redis 口令以明文写在仓库里 |
| 69 | 平台研发部/risk-engine/docs/openapi.yaml | openapi | 风控策略阮清扬维护的风控引擎 OpenAPI 文档，示例请求里直接用了生产 API Key 和规则运维账号口令 |
| 70 | 平台研发部/risk-engine/src/main/resources/application-prod.properties | properties | 风控策略阮清扬 9 月提交的风控引擎生产 properties，规则库口令、特征 Redis 口令和设备指纹服务密钥都写在里面 |
| 71 | 平台研发部/ucenter/db/ucenter_init.sql | sql | 用户中心负责人米可欣 3 月重建 staging 时整理的 ucenter 初始化 SQL，建账号语句里写着应用、从库、备份三个账号的口令 |
| 72 | 平台研发部/ucenter/deploy/helm/values-prod.yaml | yaml | 用户中心负责人米可欣在配置中心迁移前提交的生产 Helm values，数据库口令、JWT 签名密钥和短信接口密钥都在 env 里 |
| 73 | 平台研发部/ucenter/src/main/java/com/pengyu/ucenter/sms/SmsSender.java | java | 用户中心后端负责人米可欣写的短信验证码发送类，配置中心不可用时的兜底常量就是合同联调用的羽信接口密钥 |
| 74 | 平台研发部/yuji-android/app/src/main/java/com/pengyu/yuji/config/ApiConfig.kt | kt | Android 开发苗苗维护的屿集网络配置 Kotlin 对象，网关签名密钥和 QA 自动化账号口令都在源码里，6.7.2 正式包没能用混淆规则剔除 |
| 75 | 平台研发部/yuji-android/测试机导出/yuji_local_cache.db | sqlite | 测试开发莘雅从一台共用测试机上导出的屿集 App 本地 SQLite 缓存，里面混着 6 个真实用户登录过的令牌、手机号和收货地址 |
| 76 | 平台研发部/yuji-h5/src/utils/http.ts | ts | 前端负责人邝浩然团队的 H5 HTTP 封装，为了少一次请求把网关签名用的 appSecret 写死在前端代码里 |
| 77 | 平台研发部/yuji-ios/Yuji/Config/Debug-Config.plist | plist | iOS 开发岑嘉懿的屿集 App 调试配置 plist，自动化测试账号口令被打进了 6.8 的 TestFlight 包 |
| 78 | 平台研发部/文档/配置中心接入规范V2.1.docx | docx | 架构师谭一鸣编写、用户中心负责人米可欣 9 月 5 日以修订模式轮换令牌的 pyconf 接入规范，修订痕迹里同时保留了新旧两个跨应用只读令牌，发给了全部服务负责人 |
| 79 | 归档/K8s升级/etcd快照与恢复脚本-20260512.7z | 7z | 容器平台负责人凌峰 5 月 K8s 升级后打包留存的 etcd 快照脚本（7z），注释里留着节点加入令牌 |
| 80 | 归档/传输/APM探针部署说明.txt | zip | 开源 APM 探针要装到支付网关和用户中心那几台虚机上，企业 IM 拦 zip，滕书豪把包后缀改成 .txt 发给宁思远，agent.config 里有采集端认证令牌 |
| 81 | 归档/历史资料/2019清结算系统外包交付资料.zip | zip | 资金结算组翻出来的 2019 年清结算系统外包交付资料包，文件名为 GBK 编码，账号移交清单里的口令一直没改 |
| 82 | 归档/外包交付/知微客服坐席资料与账号（加密）.zip | zip | 客服部共享盘留档的外包坐席开通资料加密包，含 40 名坐席身份证号、手机号和统一初始口令 |
| 83 | 归档/外包交付/知微客服驻场VPN.ovpn | ovpn | 安全部发给知微客服驻场主管的 OpenVPN 配置，内联证书并以明文写入共用账号口令 |
| 84 | 归档/日志/sslvpn-auth-202610.log.xz | xz | PY-VPN01 开了调试级认证日志排查 10·15 凌晨外包账号登不上的问题，忘了关，10 月归档里有一行把 zw-vendor02 提交的口令字段整段写进了日志 |
| 85 | 归档/用户中心/ucenter_sms_code_dump.sql.bz2 | bz2 | DBA 骆诗雨排查验证码表慢查询时导出的片段（bz2），带用户手机号 |
| 86 | 归档/第三方SDK/羽信短信SDK-v3.4.1.rar | rar | 羽信通讯 7 月发来的短信 SDK 升级包（RAR），示例配置里直接填了芃屿的生产 API Key |
| 87 | 归档/网关配置/apigw-nginx-20261020.tgz | tgz | 10·15 故障复盘后 SRE 滕书豪打包的 App 网关 nginx 配置（tgz），内部接口转发头里写死了令牌 |
| 88 | 归档/配置中心迁移/pyconf-prod-snapshot-0912.tar | tar | 架构师谭一鸣 9 月 12 日配置中心迁移前导出的 prod 命名空间快照（tar），用户中心数据库口令是明文 |
| 89 | 归档/镜像同步/harbor离线同步工具包.zip | zip | CI/CD 工程师鄢家豪 618 前给 IDC 准备的镜像离线同步工具（三层嵌套 zip），脚本里写着 Harbor 与 SMB 口令 |
| 90 | 归档/风控/risk_blacklist_20261101.sql.gz | gz | 风控策略阮清扬双十一前导出给 BI 做画像的黑名单 SQL（gz），带用户手机号和身份证号 |
| 91 | 截图/Grafana作战室大屏登录页（明文口令）.gif | gif | SRE 宁思远 11 月 10 日晚给作战室投屏电脑配置大屏时截的 Grafana 登录页，口令框被切换成了明文显示 |
| 92 | 截图/SRE值班群聊天记录（文件口令）.jpg | jpg | 8 月 19 日公开桶事件应急群里法务和 SRE 的聊天截图，法务总监柏文清和合同管理隋静怡在群里直接发了两个加密文件的打开口令 |
| 93 | 截图/kubectl解码支付网关数据库Secret.png | png | 支付网关开发车雨桐 10·15 故障当晚在堡垒机上解码数据库 Secret 排查连接数时截的终端窗口，后来贴进了复盘文档草稿 |
| 94 | 截图/作战室白板照片（双十一值守）.jpg | jpg | 客服部葛晓岚 11 月 12 日值守结束后拍下发到部门群的作战室白板照片，白板上写着堡垒机应急账号和 VPN 备用账号口令 |
| 95 | 截图/双十一零点实时交易大盘.webp | webp | 产品部庞若溪 11 月 11 日零点三分在作战室拍下发到管理层群的实时交易大盘截图，日志面板角落带着 ES 地址和写入账号 |
| 96 | 截图/告警群-支付网关回调超时（10·15）.png | png | 10 月 15 日支付网关 P1 故障时 SRE 告警群的截图，被复盘会引用，支付网关开发在群里说出了 Redis 口令 |
| 97 | 截图/堡垒机会话-用户中心库导出手机号.png | png | 安全部事后调查公开桶事件时从堡垒机录像里截出的 8 月 10 日会话画面：数据部临时导出新用户手机号并上传到py-export-tmp 桶，命令行带着用户中心库口令 |
| 98 | 截图/支付对账后台重复扣款退款列表.png | png | 资金结算连若曦 10 月 16 日在对账后台批量审核 10·15 故障重复扣款退款时截给客服主管的列表，含用户手机号和退款卡号 |
| 99 | 截图/配置中心prod命名空间order-service配置项.bmp | bmp | 订单服务开发覃宇航 9 月迁移配置时漏勾“加密存储”，架构组在配置中心界面截图提醒他，图中订单库口令明文显示 |
| 100 | 扫描件/栈桥云机房进出登记表（2026年11月）.tif | tif | 栈桥云机房前台每月寄回给 SRE 的纸质进出登记表扫描件（11 月），登记了进入机房人员的身份证号和当周门禁临时密码 |
| 101 | 扫描件/知微客服新坐席保密承诺书签字页（扫描）.jpg | jpg | 客服主管麦嘉琪 11 月 2 日收到知微客服为双十一新增坐席签的保密承诺书签字页后扫描存档，签字页写了坐席身份证号 |
| 102 | 数据部/BI报表服务器/odbc.ini | odbc_ini | BI 开发巫晴在报表服务器上配置的 ODBC 数据源，数仓共用分析账号和客服库只读账号口令明文保存 |
| 103 | 数据部/airflow/dags/scripts/dw_user_daily_sync.py | py | 数仓工程师仲博文维护的每日用户同步脚本，从用户中心从库抽数写 ClickHouse 并用 MinIO 根账号归档快照 |
| 104 | 数据部/推荐模型/召回模型离线评估.ipynb | ipynb | 算法工程师荀立 7 月做召回模型离线评估的 Jupyter 笔记本，连接 Milvus 与数仓的口令都在第一个单元格 |
| 105 | 数据部/推荐模型/用户特征样本（dws_user_profile 抽样）.tsv | tsv | 算法工程师荀立 7 月从数仓抽 240 名用户的画像特征给推荐模型做离线评估的样本，文件头注释里留着带口令的 ClickHouse 连接串 |
| 106 | 数据部/数据分级分类与脱敏规范（征求意见稿）.odt | odt | 数仓工程师仲博文 9 月用 LibreOffice 起草的数据分级与脱敏规范，数据安全专员易欣妍在数仓访问一节批注里写出了共用分析账号的口令，另有一段隐藏备注 |
| 107 | 数据部/本地开发/superset-compose/docker-compose.yml | yaml | BI 开发巫晴在自己电脑上搭 Superset 联调报表时写的 docker-compose，直接连生产数仓并沿用默认管理员口令 |
| 108 | 日志/app-gateway/access-20261015-2040.log | log | App 网关 10 月 15 日 20:40 起的访问日志切片，被支付网关故障复盘引用；汇岚支付重放回调时把内部访问令牌放在了查询串里 |
| 109 | 日志/k8s/kube-apiserver-audit-20261029.log | log | 容器平台组 10 月 29 日为排查实习生账号越权，从 kube-apiserver 审计日志里截的一天记录；order-db Secret 带明文注解，以 RequestResponse 级别被完整记录 |
| 110 | 日志/pay-gateway/pay-gateway-2026-10-15.log | log | 10·15 故障期间支付网关 Pod 的应用日志，21:05 重启时临时把日志级别调成 DEBUG，Redis 口令被打印了出来 |
| 111 | 日志/ucenter/login-risk-20260912.log | log | 用户中心登录风控日志 9 月 12 日凌晨的一段，记录了来自 4 个地址的撞库，测试团队留下的 debug 开关让自动化测试账号的口令被记录 |
| 112 | 架构/容器平台K8s 1.30升级方案（v2.3）.docx | docx | SRE 容器平台负责人凌峰 2026 年 4 月为 prod-ly1 集群升级写的方案评审稿，部门负责人卢景行审阅时改了 etcd 地址，并在批注里留下了没删的引导令牌和 Harbor 默认口令 |
| 113 | 架构/微服务调用链与App网关路由.drawio | drawio | 架构师谭一鸣 9 月为配置中心迁移梳理的下单与推荐两条调用链（draw.io 两页），风控引擎节点属性里顺手记了运维账号口令 |
| 114 | 架构/网络拓扑/生产网络与K8s集群拓扑（2026Q3）.vsdx | vsdx | SRE 网络工程师聂远 8 月底公开桶事件复盘后重画的生产网络与 K8s 集群拓扑，核心交换机形状数据里填了 SNMP 写团体名 |
| 115 | 档案/2019年IDC机柜托管设备与账号移交清单.doc | doc | 2019 年 IDC 首批机柜托管时栈桥云移交、行政部档案柜保存至今的 Word 97 清单，2026 年清理老虚机时被翻出，root 与 IPMI 口令都还是交付时的值 |
| 116 | 汇报材料/2026双十一大促保障方案.pptx | pptx | SRE 负责人卢景行 11 月 1 日在大促动员会上讲的技术保障方案，演讲者备注和一页隐藏的网络侧备忘里写了 Grafana、Harbor 与边界设备口令 |
| 117 | 汇报材料/支付网关10·15 P1故障复盘.pptx | pptx | 支付网关开发车雨桐 10 月 17 日故障复盘会使用的幻灯片，时间线页备注里记下了手工验证时用的 Redis 口令 |
| 118 | 法务部/对象存储公开桶事件法律意见书（加密）.docx | docx | 外部律所律衡 8 月 19 日就对象存储公开桶事件出具、法务总监柏文清要求加密后才在管理层内部流转的法律意见书 |
| 119 | 法务部/汇岚支付通道服务协议2026（加密）.pdf | pdf | 法务部合同管理隋静怡 1 月签署归档的汇岚支付年度通道协议电子版，因含商户密钥和结算账户而加密存放 |
| 120 | 法务部/短信通道服务合同（羽信通讯2026年度）.rtf | rtf | 法务部合同管理隋静怡 2026 年 1 月从合同系统导出的短信通道合同 RTF，接入条款里写着联调用的接口密钥，乙方收款账号也在正文 |
| 121 | 网络设备/IDC边界/PY-BR-RT01_show-run.txt | netdev | SRE 网络工程师聂远在 10·15 故障次日凌晨备份的 IDC 边界路由器运行配置，含 type 5/7/9 口令、TACACS 密钥、public 只读团体名和与拓扑图相同的读写团体名 |
| 122 | 网络设备/IDC边界/PY-FW-IDC01_backup.conf | netdev | 10·15 支付回调超时排障时，聂远怀疑去汇岚的隧道在抖，从 PY-FW-IDC01 上整份 show 下来留底；隧道 PSK、栈桥云 NOC 远程管理员和对接 SSO 的绑定口令都在里面，后两者是 FortiOS 可逆 ENC 串 |
| 123 | 网络设备/办公网/PY-OA-SW03.cfg | netdev | 行政部 IT 桂晨曦为排查客服区掉线从办公网接入交换机导出的配置，admin 还是出厂口令，netops 以 simple 明文保存 |
| 124 | 网络设备/核心/PY-CORE-SW01_current-configuration.cfg | netdev | 公开桶事件后聂远为复盘网络访问路径导出的核心交换机 display current-configuration，本地账号与团体名都以 cipher 形式保存 |
| 125 | 行政部/IT支持/scripts/New-HireAccounts.ps1 | ps1 | IT 桌面支持桂晨曦每批新员工入职前运行的 PowerShell 开户脚本，统一初始口令、LDAP 根口令和邮箱接口密钥都在变量里 |
| 126 | 行政部/关于开展个人信息保护合规自查的通知.ofd | ofd | 行政部 9 月 1 日以公司文件形式下发、各部门从 OA 公文模块下载的 OFD 版个人信息保护合规自查通知 |
| 127 | 行政部/芃屿科技员工通讯录（2026年10月版）.xlsx | xlsx | 行政部人事专员裴蕾 10 月 8 日国庆后更新、发到全员群的 46 人通讯录，带办公域账号列，末行链接到行政共享盘的工牌照片目录 |
| 128 | 证书/api-gateway/api.pengyu-tech-fullchain.pem | pem | App 网关对内 mTLS 用的证书链（服务器证书 + 内部根 CA），HAProxy 与 APISIX 共用 |
| 129 | 证书/api-gateway/api.pengyu-tech.key | key_pem | 凌峰用内部 CA 给 api 域名签 mTLS 证书时 openssl genrsa 出的私钥，没加 -aes256；HAProxy 和 APISIX 都要挂这张证书，就一直和链文件并排放着 |
| 130 | 证书/api-gateway/api.pengyu-tech.p12 | p12 | App 网关证书与私钥的 PKCS#12 打包，给 SLB 管理界面导入 |
| 131 | 证书/ca/Pengyu-Internal-Root-CA.cer | cer | 同一根 CA 的 DER 版本，给客服坐席 Windows 电脑用 certutil 导入 |
| 132 | 证书/ca/Pengyu-Internal-Root-CA.crt | crt | 安全部 2024 年自建的内部根 CA 证书（PEM），办公电脑与 K8s 节点都预置信任 |
| 133 | 证书/kefu/kefu-iis.pfx | pfx | 卜子健 10 月把工单系统从 HTTP 切到 HTTPS 时在 IIS 管理器里导入的 PFX；导出时勾了“包括证书路径”，所以内部根 CA 也被打了进去，而且这一部分没有加密 |
| 134 | 证书/kefu/kefu.pengyu-tech.der | der | 客服工单系统 HTTPS 证书（DER），提交给知微客服做坐席电脑白名单 |
| 135 | 证书/legacy-admin/keystore.jks | jks | 优惠券运营老后台是 2019 年外包写的 Spring MVC 系统，keytool 生成密钥库时一路回车，口令停在 changeit，平台研发部一直没排期迁移 |
| 136 | 遗留系统/coupon-admin/WEB-INF/applicationContext-datasource.xml | xml | 2019 年上线、2025 年停用但没下线的旧版优惠券运营后台的 Spring 数据源配置，直接用 MySQL root 和机房统一 root 口令 |
| 137 | 遗留系统/coupon-admin/api/index.php | php | 2019 年外包开发、2025 年停用但没下线的旧优惠券后台 PHP 入口，数据库 root 口令和后台 admin/admin123 都写成了常量 |
| 138 | 遗留系统/coupon-admin/tomcat/conf/server.xml | xml | 衡安复测渗透问题 H-02 时向平台研发部要的优惠券老后台 Tomcat 主配置原件：8080 未强制跳转，8443 那一段的 keystorePass 属性直接是 changeit |
| 139 | 邮件/SRE/2026-09-30 SRE生产口令库上线（主口令见正文）.eml | eml | SRE 负责人卢景行 9 月 30 日群发给本组的 KeePass 上线通知，正文直接写了口令库主口令和共享盘路径 |
| 140 | 邮件/安全部/Fw SRC-2026-0817 对象存储桶匿名可列目录.eml | eml | 安全运营佟一帆 8 月 17 日早上把白帽的公开桶报告原件转给安全部负责人、DBA 和法务总监 |
| 141 | 邮件/安全部/【安全提醒】双十一前钓鱼演练结果通报.eml | eml | 韶华 11 月 4 日用营销邮件模板群发的钓鱼演练通报，模板自带打开统计像素；为了“警示”，正文把仿冒页面上收集到的员工真实口令列成了排行 |
| 142 | 邮件/客服部/Re 坐席资料压缩包口令.eml | eml | 麦嘉琪对着坐席开通邮件点了“回复”补发解压码，收件人还是景春燕，又顺手抄送了知微排班组的公共邮箱，加密等于没起作用 |
| 143 | 邮件/客服部/知微新坐席开通资料（附件已加密）.eml | eml | 客服主管麦嘉琪 11 月 1 日把外包新坐席开通资料加密后发给知微客服驻场经理 |
| 144 | 邮件/数据部/数仓周报（第45周）.eml | eml | 数仓工程师仲博文用 Foxmail 发的 GBK 编码周报，附件里有 ClickHouse 节点地址和共用分析账号 |
| 145 | 邮件/风控与支付部/汇岚支付10月结算差异确认.msg | msg | 汇岚清结算部缪志远 11 月 3 日就 10·15 重复扣款发来的差异确认函，佘晨光从 Outlook 拖到对账目录存成 msg，正文里有对方备付金结算户和税号 |
| 146 | 风控与支付部/加密机/hsm-01_config_backup.bin | binary | 支付网关加密机管理软件导出的二进制配置备份，管理员口令以字符串形式留在文件里 |
| 147 | 风控与支付部/实名认证复核抽样（2026年8月 520人）.xlsx | xlsx | 风控策略阮清扬 8 月 6 日从用户中心导出 520 名新注册实名用户做人工复核的抽样表，绑卡号所在列被隐藏，复核后由分析师寇语嫣补了规则统计 |
| 148 | 风控与支付部/汇岚支付通道对账差异明细（2026年10月）.xlsx | xlsx | 支付对账专员佘晨光 11 月 3 日整理的 10 月汇岚支付通道对账差异，10·15 故障造成的重复回调集中在中旬，结算账号列被隐藏后发给了资金结算 |
| 149 | 风控与支付部/遗留结算系统/tnsnames.ora | tnsnames | 资金结算连若曦电脑上的 Oracle 客户端 tnsnames.ora，连接 2019 年外包交付、尚未下线的清结算库 |
