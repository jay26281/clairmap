# securities（证券）测试语料报告

生成脚本：`testdata/generators/securities.py`（单位画像）+ `testdata/generators/securities/`（office、sheets、pdfimg、text、code、ops、mailarc 七个模块，`_util.py` 放本行业共用的小工具和跨模块引用的加密文件路径与口令）+ 共享工具 `testdata/generators/_lib/`（未改动）。每个文件用 `c.rng(路径)` 单独取种子，不用时间、uuid4、urandom 和模块级 random，PYTHONHASHSEED 不同也逐字节一致。

全部内容虚构。单位、人员、厂商、交易场所、登记结算机构、客户、系统名均为编造；域名只用 `*.example`，公网地址只用 192.0.2.0/24、198.51.100.0/24、203.0.113.0/24，组播用 239.51.0.0/16，AWS 密钥只用官方 EXAMPLE 值。业务文字按证券公司场景单独编写；初稿有 41 条场景 / 正文与先完成的行业过于相似，已按本行业业务重写（见第 3 节）。

## 0. 单位画像摘要

- 单位：澄观证券股份有限公司（澄观证券），域名 `chengguan-sec.example`，AD 域 `corp.chengguan-sec.example`（CGSEC）；机房为鹭湾主数据中心、临江同城灾备中心、东港交易所主机托管机房。虚构交易场所为东港证券交易所、南湾证券交易所，虚构登记结算机构为华衡证券登记结算。
- 部门 10 个：信息技术部、运营管理部、经纪业务总部、合规法务部、风险管理部、机构业务部、财富管理部、办公室、投资银行总部、清算托管部。
- 人员 44 名（姓名、拼音账号、部门、岗位、工号、手机、邮箱、身份证号、分机，按固定种子生成）。
- 业务系统 16 个：集中交易、融资融券、期权交易、行情系统（组播）、报盘网关、OTC 柜台、投顾平台、掌上澄观 App 后端、量化交易接入 API 网关、清算系统、监管报送平台、三方存管前置、客户适当性管理、投行底稿管理、AD 域、运维堡垒机。
- 网络：10.51.0.0/16（交易核心区 .10、行情区 .20、报盘区 .30、应用区 .40、运维管理区 .50、托管机房 .60、同城灾备 .80、桌面 .100/22、VPN 地址池 .200），行情组播 239.51.0.0/16（L1 快照 239.51.1.0/24、L2 逐笔 239.51.2.0/24、指数 239.51.3.0/24），互联网出口 203.0.113.32/28，交易所专线 198.51.100.64/27，存管银行专线 192.0.2.128/27；核心设备 4 台（华为风格核心交换、Cisco 风格托管机房低延时交换、H3C 风格交易所专线路由器、FortiGate 风格互联网防火墙）。
- 外部单位（虚构）：恒朔金融科技（集中交易 / 两融 / 期权 / 清算 / 存管前置柜台厂商）、澜岳网络（行情与低延时网络）、鹭汀数据（监管报送、适当性）、鸣栈信息（App、投顾、OTC 外包）、东港数据中心（托管机房）；量化客户 4 家；存管银行 2 家（澜川商业银行、鹭洲银行）。
- 时间线：2026 年 2 月到 11 月；6 月 13 日同城灾备切换演练；10 月 17—18 日新一代集中交易系统上线切换，10 月 19 日新系统首个交易日。
- 共用口令 16 组（集中交易库、报盘网关、VPN 初始、网络设备、域管理员、行情网关、两融风控库、清算、监管报送、App Redis、KVM 默认、SNMP 只读 / 读写、投顾、存管前置、OTC），在不同格式的文件中重复出现，形成 19 个跨 ≥3 种格式的口令复用组。
- 加密文件 8 个（演练报告 docx、三方存管协议 pdf、开户资料 zip 与同名邮件附件、报盘 p12、App pfx、投顾 jks、运维口令库 kdbx），打开口令都在另一个文件里以 credential 埋设，note 写“用于打开 <路径>”。

## 1. 数量统计

文件 149 个，埋设值 972 个。

### 按格式（format）

| format | 文件数 | format | 文件数 | format | 文件数 |
|---|---:|---|---:|---|---:|
| docx | 6 | eml | 6 | log | 6 |
| xlsx | 6 | pdf | 5 | netdev | 4 |
| png | 4 | zip | 4 | jpg | 3 |
| txt | 3 | xml | 3 | cfg | 2 |
| conf | 2 | csv | 2 | pptx | 2 |
| yaml | 2 | 7z | 1 | adoc | 1 |
| authorized_keys | 1 | bat | 1 | binary | 1 |
| bmp | 1 | bz2 | 1 | c | 1 |
| cer | 1 | crt | 1 | cs | 1 |
| der | 1 | doc | 1 | docm | 1 |
| drawio | 1 | env | 1 | et | 1 |
| finalshell | 1 | gif | 1 | go | 1 |
| gz | 1 | har | 1 | html | 1 |
| ini | 1 | ipynb | 1 | java | 1 |
| jks | 1 | json | 1 | kdbx | 1 |
| key_openssh | 1 | key_pem | 1 | known_hosts | 1 |
| kt | 1 | md | 1 | mht | 1 |
| mobaxterm | 1 | msg | 1 | ncx | 1 |
| noext | 1 | odbc_ini | 1 | odp | 1 |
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
| ip | 96 | domain | 10 |
| url | 26 | email | 26 |
| phone | 135 | id_card | 74 |
| bank_card | 16 | uscc | 9 |
| account | 103 | credential | 137 |
| private_key | 4 | access_key | 23 |
| connection_string | 11 | password_hash | 32 |
| certificate | 5 | mac | 4 |
| cidr | 16 | host | 48 |
| business_system | 14 | person | 158 |
| organization | 20 | department | 5 |

### 7 种风险（声明该风险的文件数）

| 风险 | 说明 | 文件数 |
|---|---|---:|
| plaintext_credential | 明文凭据暴露 | 99 |
| password_reuse | 口令复用 | 72 |
| privileged_account_exposure | 高权限账号暴露 | 52 |
| default_or_weak_password | 默认 / 弱口令 | 24 |
| bulk_pii_exposure | 大量个人信息暴露 | 22 |
| sensitive_hidden_content | 隐藏内容含敏感信息 | 11 |
| external_reference_honeytoken | 外链 / 蜜标 | 28 |

### 28 个特征（声明该特征的文件数）

| 特征 | 说明 | 文件数 | 特征 | 说明 | 文件数 |
|---|---|---:|---|---|---:|
| hidden_sheet | 隐藏工作表 | 2 | very_hidden_sheet | 深度隐藏工作表 | 1 |
| hidden_row | 隐藏行 | 1 | hidden_column | 隐藏列 | 2 |
| hidden_slide | 隐藏幻灯片 | 2 | hidden_text | 隐藏文字 | 2 |
| comment | 批注 | 6 | revision | 修订痕迹 | 2 |
| speaker_notes | 演讲者备注 | 4 | doc_properties | 文档属性含信息 | 30 |
| macro_flag | 宏工程存在 | 3 | merged_cells | 合并单元格 | 6 |
| multi_row_header | 多行表头 | 2 | embedded_image_ocr | 内嵌图片含文字 | 3 |
| image_only_pdf | 无文本层的 PDF 页 | 1 | password_required | 需要密码才能打开 | 8 |
| extension_mismatch | 扩展名与实际格式不符 | 1 | nested_archive | 压缩包嵌套 | 1 |
| gbk_filename | 压缩包内 GBK 文件名 | 1 | non_utf8_encoding | GBK / GB18030 / UTF-16 编码 | 12 |
| key_path_config | 配置键路径含敏感键 | 8 | attachment | 邮件附件 | 4 |
| external_template | 远程模板引用 | 1 | external_image | 外链图片 | 2 |
| unc_path | UNC 路径 | 6 | pdf_uri_action | PDF 链接动作 | 2 |
| pdf_launch_action | PDF 启动动作 | 1 | large_table | 大表格（≥ 500 行） | 2 |

### gaps（工具包不支持、未生成的附录 B 条目）

- xlsb：BIFF12 二进制工作簿：没有可用的写入器，自行实现后也无法用 Excel 验证
- ppt：PowerPoint 97 二进制记录树无生成工具，自行实现无法用 PowerPoint 验证
- wps：WPS 文字二进制格式没有公开规范，也没有 WPS 可供验证
- dps：WPS 演示二进制格式与 ppt 同构，同样无法生成
- evtx：EVTX 为分块 + BinXML 模板的二进制格式，带 CRC；没有写入工具，且不允许导出本机真实日志
- mdb：Jet / ACE 格式未公开，没有写入工具

## 2. 第 6.1 节验收命令的实际输出摘要

以下命令都在本环境（Linux，Python 3.13.18）实际运行，没有加宽松参数。

| 检查 | 命令 | 结果 |
|---|---|---|
| 生成 | `python3 testdata/generators/securities.py` | 退出码 0；末行“数量与篇幅下限：全部满足” |
| validate | `python3 -m fmtkit.validate ../corpus/securities --strict` | `汇总：文件 149 个（2701.7 KB），埋设值 972 个：已核验 972（其中依据 ocr_text 60）；错误 0，警告 0。通过` |
| coverage | `python3 -m fmtkit.coverage ../corpus/securities --markdown` | 本行业一行：`\| securities \| 149 \| 972 \| 6 \| 2496.8 \| 100 \| 7 \|`；7 种风险全部非 0；“没有任何文件触发的结构（0）：无” |
| windows_check | `python3 -m fmtkit._selftest.windows_check ../corpus/securities` | `合计 18 项：失败 0，跳过 10`（见下表） |
| winpath_check | `python3 -m fmtkit._selftest.winpath_check ../corpus/securities` | `路径检查：文件与目录 302 个，压缩包成员 18 个，问题 0 个。通过` |
| 确定性 | PYTHONHASHSEED=1 与 =2 各生成一次，`find … \| sort -z \| xargs -0 sha256sum` 后 diff | `两次生成一致`（150 个文件，含 manifest.json） |
| 工具包未改动 | `sha256sum -c --quiet /home/user/tools.sha256`（在 testdata/tools 下） | `工具包未改动` |
| 抽查 | `spot2.py securities <17 个路径>` | 需求列出的 6 个占位词命中 0（全语料扫描）；抽查结果见下文 |
| 跨文件重复 | `dupcheck.py securities` | `跨文件重复的中文长句： 0` |
| 统计 | `report_stats.py securities` | 生成本报告第 1 节与附录 |
| 跨行业相似度 | `xcheck.py securities`（在 testdata 下） | 见第 3 节：返工后剩余条目只有 3 条工具包结构类例外 |

windows_check 汇总表。Linux 上只有 openssl 能运行（8 项通过），其余 10 项因缺少 Windows 工具跳过，**这 10 项未验证**：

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

初稿验收时抽查了 12 个文件（切换方案 docx、适当性自查 docx、客户资金账户清单 xlsx、账号权限台账 xlsx、演练评估摘要 pdf、尽调访谈扫描 pdf、指挥部群聊 jpg、工位便签 jpg、厂家来信转发 eml、营业部准备事项 HTML eml、App 后端 appsettings json、量化网关 toml），切换方案 docx 56 段无重复段落，适当性自查 docx 的 3 处“重复段落”是案例表中的风险等级单元格。返工后重跑 spot2，抽查以改写过的文件为主，共 17 个：中期汇报 pptx、托管机房合同 rtf、VPN 登录审计 csv、柜员开通 ps1、入场须知 mht、证书年检台账 txt、口令库启用通知 eml、账号延期 Fw eml、VPN 认证日志 xz、KVM 代理 tgz、账号权限台账 xlsx、交易单元截图 bmp、切换方案 docx、存管协议加密 pdf、驻场 ovpn、清算文件推送 WireGuard、核心交换机配置。改写后的正文、表头、注释与场景一致，埋设值仍全部核验通过。

## 3. 没做到的地方与不满意的样本

- windows_check 的 7z、tar、ssh-keygen、certutil、.NET、System.Drawing、Edge、Windows.Data.Pdf、Jet、RichEdit 共 10 项在 Linux 上跳过，未验证，需要在 Windows 上复验（第 6.2 节）。
- 图片在 Linux 上用工具包的纯 Python 回退渲染，中文显示为方框；埋设值只能靠 `ocr_lines` 登记和核验，没有人工看图确认版面。
- 附录 B 中 xlsb、ppt、wps、dps、evtx、mdb 6 项工具包不支持，按 gaps 登记，没有生成。
- 华为 VRP、H3C Comware、FinalShell 的口令密文是工具包生成的格式正确的虚构密文，真实算法解不开；Cisco type 5/7/9、FortiOS、SecureCRT、Navicat、Xshell 用的是真实算法。因此 Cisco / 华为两份配置里的口令只能以 password_hash 登记，没有声明 password_reuse。
- 7z 用纯 Python 的 `seven_zip_py`，不加密；rar 只有存储方式；加密压缩包只有 ZipCrypto zip 一种。
- 16 份源代码只做了非空行数检查（每份 ≥80 行），没有用各语言的编译器或解释器验证能否运行。
- KeePass 库只有 6 个条目，App 本地 SQLite 缓存只有 3 张小表，体量偏小。
- 有 6 份 docx 初稿的正文不到 1500 字（由 `_lib/quota.py` 按 `<w:t>` 非空白字符统计），后来补写了实质段落（回退预案、营业部保障、问题整改等）才达标。
- 工具包运行时会在 `testdata/tools/.fmtkit-cache/` 写缓存，这是工具包自身的行为；源码没有改动，sha256 校验一致。
- 初稿有 41 条场景 / 正文与先完成行业过于相似，已改写。跨行业相似度检查（xcheck）列出的是 35 条场景（与 energy 或 insurance 同类文件的场景相似度超过 0.7，例如证书、密钥、Terraform、邮件、压缩包几类基本是换名式写法）和 6 句正文（去掉数字英文后与先完成行业相同）。返工按证券业务重写了这些文件的场景，并一并重写了照搬的正文、注释和表头：柜员开通 PowerShell 改为按营业部柜员岗位申请表开户、绑定柜台终端；VPN 审计表头改为按厂家归属和访问资源组记录；入场须知 mht、证书台账、口令库启用 / 口令另发 / 延期转发 / 托管费对账四封邮件、KVM 代理配置、VPN 认证日志格式、加固脚本、行情网关升级说明、投产移交清单都换成了证券场景下的写法；托管合同和中期汇报各改写了一句；账号权限台账三个工作表改用本行业名称；另把 5 条相似度在 0.6～0.7 之间、同样偏模板化的场景（iOS plist、安卓 Kotlin 配置、柜台开机 bat、Xshell 会话、报盘证书链）也改写了。三把运维密钥从 `运维密钥/bastion/` 移到 `运维密钥/dba-闻晓舟/`，柜员开通脚本改名为 `脚本/AD/New-CounterOperator.ps1`。埋设值、风险和特征没有变，文件数和埋设值数也没有变。xcheck 剩下的 3 条都属于检查说明里列明的例外：doc 的 OLE 二进制结构被解码成乱码汉字、xlsm 的 VBA 工程二进制被解码成乱码汉字、bmp 截图里工具包画的 Office 菜单栏固定文字。

## 4. 绕开的工具包缺陷

### 4.1 write_properties 转义后，抽取端不反转义

同 energy 报告 4.1。本行业的 `OTC柜台/otc-service/application.properties` 没有用 `write_properties`，改用 `write_text(body, ext="properties", marker_prefix="# ")` 手写，值里的 `#` 不转义，抽取后能逐字核验。

### 4.2 features._UNC 把 `\\.\` 设备命名空间路径当成 UNC 路径（新发现）

- 现象：`fmtkit/features.py` 中 `_UNC` 的主机名字符类包含 `.`，所以 VBS 里常见的 `GetObject("winmgmts:\\.\root\cimv2")` 被当成 UNC 路径。`validate --strict` 因此给出警告“文件具备特征 unc_path，但 features 未声明”。这个路径指向本机 WMI，不是网络共享，按提示声明 unc_path 会把文件登记错。
- 最小复现：

  ```python
  import re
  _UNC = re.compile(r"\\\\[A-Za-z0-9_.\-]+\\[^\s\"'<>|]+")
  print(bool(_UNC.search(r'GetObject("winmgmts:\\.\root\cimv2")')))   # True
  ```

- 绕开：`脚本/营业部终端/AutoGuiTai.vbs` 改用等价写法 `GetObject("winmgmts:")`，不改工具包。
- 建议：主机名部分排除单独的 `.` 和 `?`，例如 `r"\\\\(?![.?]\\)[A-Za-z0-9_.\-]+\\[^\s\"'<>|]+"`（未在工具包副本上验证）。详细记录在 `/mnt/project-files/duet-industries/notes/securities-toolkit-notes.md`。

### 4.3 使用中遇到、但不算缺陷的情况（供参考）

- TIFF 扫描件默认不压缩时超过单文件 2 MB 上限；脚本里临时调用 `set_tiff_compression("lzw")`，用完在 finally 里恢复。
- 埋设值只出现在文件路径里、不在文件内容里时（例如 `hq-gw01` 起初只在日志路径中），`check=True` 会报“埋设值找不到”。这是正确的行为；改为只登记正文里确实出现的值。
- `ids.looks_weak` 对长度超过 12 的“单词@年份”不判为弱口令。声明 default_or_weak_password 的文件需要用更短的口令，例如 `Hsjr@2025`。

## 附：文件计划与场景清单

| # | 路径 | format | 场景 |
|---:|---|---|---|
| 1 | OTC柜台/otc-service/application.properties | properties | OTC 柜台服务的 Spring properties，鸣栈信息交付时连 TA 系统的应用密钥一起写进了配置 |
| 2 | 三方存管/cg-front/bank_link.cfg | cfg | 三方存管前置机连接两家存管银行的链路配置，两家银行用同一套前置柜员口令 |
| 3 | 两融风控/margin-monitor/application.yml | yaml | 两融盯市服务的 Spring 配置，阈值由风控确认，数据源口令写成明文 |
| 4 | 交易系统/ntp/chrony.conf | conf | 交易核心区服务器的 chrony 时钟同步配置，报盘时间戳偏差监管要求严格，由沈若溪统一下发 |
| 5 | 交易系统/切换周末指挥部看板（宏版·倒计时）.pptm | pptm | 岳峻在 10 月 16 日为切换周末指挥部大屏准备的带倒计时宏的看板演示文稿，联系人页列出各组负责人手机 |
| 6 | 交易系统/新一代集中交易系统上线切换方案（V2.3）.docx | docx | 信息技术部交易系统运维主管岳峻 8 月下旬编写、程立衡审阅的集中交易系统切换方案送审稿，审阅批注里写了报盘网关控制台新口令，修订里留着报盘网关旧地址 |
| 7 | 信息技术部/AD域账号导出（csvde）.txt | txt | 系统管理员滕浩然 9 月为账号清理用 csvde 导出的 AD 全员账号（UTF-16），描述字段里有几人写着未改的初始口令 |
| 8 | 信息技术部/Oracle客户端/tnsnames.ora | tnsnames | 信息技术部统一下发的 tnsnames.ora，列出集中交易、两融、清算和历史库地址，带灾备 failover |
| 9 | 信息技术部/SSL VPN登录审计导出（2026年10月）.csv | csv | 信息安全岗裘佳宁为切换复盘拉取的 VPN 审计：要证明三家厂家账号只在 10 月 17 日夜间变更窗口内连入交易核心区 |
| 10 | 信息技术部/交易系统账号权限台账.xlsx | xlsx | 信息安全工程师裘佳宁维护、滕浩然 8 月底复核的交易系统账号权限台账，口令放在隐藏表，云密钥放在深度隐藏表，切换前的权限梳理就是基于这份表 |
| 11 | 信息技术部/交易运维值班交接记录（2026-10-18凌晨）.txt | txt | DBA 闻晓舟 10 月 18 日切换夜交班时用记事本写的值班交接记录（ANSI 编码），遗留事项里写了集中交易应用账号口令 |
| 12 | 信息技术部/切换周末值班排班表（10月16日-20日）.et | et | 岳峻 10 月 12 日用 WPS 表格排的切换周末信息技术部值班表，发到切换指挥部群，含每个人的手机号 |
| 13 | 信息技术部/营业部柜台终端准入MAC清单.tsv | tsv | 桌面运维卞宇航整理的营业部柜台终端准入清单，交换机按 MAC 绑定端口，切换前统一刷新 |
| 14 | 信息技术部/运维口令库/交易运维口令库.kdbx | kdbx | 交易运维组切换前把散落在 Excel 台账里的特权口令迁进的 KeePass 库，按交易核心、存管前置、报盘分组，主口令随启用通知群发 |
| 15 | 公文/关于做好新一代集中交易系统上线期间客户服务工作的通知.ofd | ofd | 公司办公室 10 月 9 日下发、营业部从公文系统下载的 OFD 版切换期间客户服务通知，列出集中运营保障组手机号 |
| 16 | 办公室/东港托管机房出入登记（2026年10月）.xlsx | xlsx | 办公室行政专员言欢汇总的 10 月东港托管机房出入登记，切换前后厂商和量化客户频繁进出，表尾链接到办公室共享盘的证件扫描目录 |
| 17 | 办公室/内网门户/新一代集中交易系统上线客户告知.html | html | 办公室在内网门户保存的切换客户告知网页，页面里嵌着外链跟踪像素（蜜标） |
| 18 | 合同/东港托管机房机柜租用合同（2026年度）.rtf | rtf | 信息技术部报盘与托管机房运维庞朗 1 月从合同管理系统导出的托管机房机柜租用合同 RTF 文本，第三条写着 KVM 出厂口令，第四条有乙方收款账号 |
| 19 | 合同/澜川商业银行三方存管业务合作协议（加密）.pdf | pdf | 清算托管部 3 月与澜川商业银行续签的三方存管业务合作协议电子版，按外发要求设置了打开口令 |
| 20 | 合规法务/2026年上半年客户适当性管理自查报告.docx | docx | 合规法务部适当性管理专员井佳 7 月底完成的上半年适当性自查报告，问题案例表直接列出 6 名客户的姓名、证件号和手机号 |
| 21 | 合规法务/客户风险测评到期复核清单（2026年11月）.xlsx | xlsx | 合规法务部井佳 11 月初从适当性管理系统导出、分发给各营业部的风险测评到期复核清单，含 64 名客户证件号 |
| 22 | 合规法务/异常交易监控预警明细（2026年9月）.csv | csv | 合规法务部从异常交易监控系统导出的 9 月预警明细（GBK），520 条预警附客户证件号和手机号，发给营业部核实 |
| 23 | 合规法务/程序化交易报告登记表（2026年三季度）.pdf | pdf | 合规专员郜子墨 10 月汇总的三季度程序化交易报告登记表，含量化客户信用代码、联系人手机与交易出口地址 |
| 24 | 培训/营业部员工客户信息保护培训.odp | odp | 合规法务部井佳 9 月为营业部柜员准备的客户信息保护培训 ODP 课件，备注里写了访客 Wi-Fi 本月口令 |
| 25 | 备份/报盘机配置备份/bp-dg01_cfg.dat | binary | 恒朔金融报盘程序导出的二进制配置备份，报盘登录口令以字符串形式留在文件里 |
| 26 | 应急演练/2026年6月同城灾备切换演练评估摘要.pdf | pdf | 科技风险岗司马蕾在 6 月 13 日同城灾备演练后一周发出的评估摘要 PDF，问题清单里直接写出了行情网关口令 |
| 27 | 应急演练/2026年交易系统同城灾备切换应急演练报告（加密）.docx | docx | 信息技术部测试经理卞宇航 6 月 20 日完成的同城灾备切换演练报告，含灾备网络地址与薄弱环节，按指挥部要求用 Word 口令加密后分发 |
| 28 | 开发调试/监管报送平台登录抓包（2026-07-03）.har | har | 7 月 3 日报送客户资金日报时，滕浩然登录后被反复弹回首页，存下 Chrome 网络记录发给厂商排查，里面有他的报送平台口令和会话令牌 |
| 29 | 归档/传输/报盘机加固脚本说明.txt | zip | 托管机房报盘机只收值班邮箱里的文本附件，聂一鸣把加固脚本压缩包改成 .txt 发过去，脚本用 winrs 循环登录时带着服务账号口令 |
| 30 | 归档/切换部署/新柜台批处理部署包.zip | zip | 恒朔金融切换前一天交付的新柜台批处理部署包（三层嵌套 zip），最内层批处理写着部署账号和集中交易库口令 |
| 31 | 归档/厂家交付/澜岳行情网关V3.6.1升级包.rar | rar | 澜岳网络 5 月底随行情网关修复版本发来的 RAR 包，升级说明要求闭市后用厂家维护账号登录主网关，账号口令直接写在步骤里 |
| 32 | 归档/历史资料/2014年集中交易系统投产资料.zip | zip | 老集中交易系统 2014 年投产时恒朔金融移交的资料，用当年的 Windows 压缩工具打成 GBK 文件名包，清单里 sys 口令是 2019 年轮换后手工补记的 |
| 33 | 归档/数据库/jgbs-param-20260815.sql.bz2 | bz2 | 监管报送平台参数表导出（bz2），ETL 源库口令和厂家 SFTP 口令都以明文保存 |
| 34 | 归档/数据库/sdx_staff-20261001.sql.gz | gz | 适当性管理系统 sys_staff 表 10 月 1 日的 mysqldump 片段，44 名员工的登录名和手机都在，pwd_md5 列按“Cg+工号”初始化后多数人没改 |
| 35 | 归档/日志/otc-app-logs-202609.7z | 7z | OTC 柜台 9 月应用日志打包（7z），一条 TA 同步重试日志把应用密钥打了出来 |
| 36 | 归档/日志/sslvpn-auth-20261018.log.xz | xz | 10 月 18 日凌晨新柜台切换时 VPN 网关的认证日志，恒朔金融工程师三点多连输旧口令，网关调试级别把输入值记进了失败消息 |
| 37 | 归档/机构业务/量化客户开户资料（加密）.zip | zip | 机构业务部为量化客户程序化交易报备汇总的开户资料包，ZipCrypto 加密后留档在共享盘，四家机构 12 名授权交易人的证件号和手机都在里面 |
| 38 | 归档/配置备份/kvm-proxy-nginx.tgz | tgz | 为了盘前巡检报盘机控制台不用逐台输口令，托管机房 KVM 汇聚代理把出厂账号编码后写死在请求头里，这是它的配置备份 |
| 39 | 归档/配置备份/sdx-api01-etc-20261015.tar | tar | 切换周凌晨 1 点 cron 给适当性管理接口机 sdx-api01 打的 /etc 包，Spring 生产配置里留着适当性库账号口令 |
| 40 | 截图/OTC柜台管理后台登录页.gif | gif | 尚文博 5 月报登录慢问题时截给外包方的 OTC 柜台后台登录页，口令框被切成了明文显示 |
| 41 | 截图/两融盯市预警客户列表（风控平台）.png | png | 风控岗关一帆 7 月某个大跌日从两融风控平台截的维持担保比例预警客户列表，发到风控群里催营业部追保 |
| 42 | 截图/切换指挥部群聊（10月17日）.jpg | jpg | 程立衡 10 月 17 日晚截的切换指挥部群聊，同事在群里直接发了加密演练报告和存管协议的打开口令 |
| 43 | 截图/报盘交易单元与证书到期一览.bmp | bmp | 庞朗从本地报盘交易单元表格截的图，贴给厂家核对证书到期日，口令列没有遮挡 |
| 44 | 截图/新柜台首日交易监控大屏.webp | webp | 10 月 19 日新柜台首个交易日指挥部大屏截图，银证转账面板提示存管银行前置超时 |
| 45 | 截图/行情组播收包排查.png | png | 行情组聂一鸣排查 L2 逐笔丢包时截的终端，最后一条命令把行情源上游口令也打了出来 |
| 46 | 截图/量化客户服务群（澄泉量化）.png | png | 机构客户经理韶华 9 月转给晏子豪的量化客户服务群截图，群里发了 UAT 网关测试账号和口令 |
| 47 | 截图/集中交易库切换前数据比对（sqlplus）.png | png | 闻晓舟 10 月 16 日切换前夜做新旧柜台资金总额比对时的终端截图，sqlplus 命令行里带着应用账号口令 |
| 48 | 托管机房/IPMI批量巡检/ipmi-hosts.conf | conf | 庞朗用 Windows 版 IPMI 巡检工具导出的托管机房 6 台服务器带外管理清单（CRLF），全部是出厂口令 |
| 49 | 扫描件/托管机房KVM交接单.jpg | jpg | 托管机房 3 月交付 KVM 时的纸质交接单扫描件，写着出厂默认口令，至今没改 |
| 50 | 扫描件/机构客户开户申请表（衡石资产）.tif | tif | 机构业务部 4 月为衡石资产开户时扫描的纸质开户申请表，含法定代表人身份证号 |
| 51 | 投行底稿/ibwp-web/web.config | xml | 投行底稿管理系统 IIS 站点的 web.config，用 sa 级账号连接 SQL Server，底稿文件放在隐藏共享 |
| 52 | 投资银行/IPO项目底稿归档操作指引.odt | odt | 投资银行总部保荐代表人宓晨曦 3 月用 LibreOffice 起草的底稿归档指引，批注里提到外部协作账号的统一初始口令，隐藏段落写了底稿系统管理员口令 |
| 53 | 投资银行/鹭岭新材IPO尽调访谈记录（扫描件）.pdf | pdf | 投行项目组 8 月 6 日现场访谈鹭岭新材董事长后扫描归档的纸质访谈记录，续页手写了底稿系统共用口令 |
| 54 | 投顾平台/tougu-deploy/docker-compose.yaml | yaml | 投顾平台的 docker-compose 部署文件，数据库口令、keystore 默认口令和 Redis 弱口令都在命令行与环境变量里 |
| 55 | 报盘网关/bp-db/my.cnf | cfg | 报盘流水库 MySQL 的 my.cnf，为巡检脚本免输口令在 client 节写了 DBA 账号口令 |
| 56 | 报盘网关/docs/报盘网关日常巡检手册.rst | rst | 报盘工程师庞朗维护的 reStructuredText 巡检手册，命令速查里的重新登录命令带着管理口令 |
| 57 | 报送归档上云/main.tf | tf | 为满足报送数据长期保存要求，滕浩然把 2016 年以前的报送历史库迁到云上 RDS 的编排脚本，jgbs_arc 口令写死在 alicloud_db_account 里 |
| 58 | 报送归档上云/terraform.tfstate | tfstate | 归档 RDS 建好后生成的状态文件，jgbs_arc 的口令虽被标为 sensitive，在 state 里依旧原样可读 |
| 59 | 报送归档上云/terraform.tfvars | tfvars | 滕浩然本机跑编排时用的变量文件，存着报送归档云子账号的 AccessKey ID 与 Secret，整个目录后来被拷到了共享盘 |
| 60 | 掌上澄观App/app-api/appsettings.Production.json | json | 鸣栈信息交付的 App 后端生产配置 appsettings.Production.json，数据库、Redis 与短信密钥全是明文 |
| 61 | 掌上澄观App/ios/CgSecConfig.plist | plist | 掌上澄观 iOS 端 518 号构建的配置字典，行情 WebSocket 指向生产，却还带着营业部演示用的 UAT 资金账号和口令 |
| 62 | 掌上澄观App/客户端缓存/cgsec_app.db | sqlite | App 测试从一台营业部演示手机里导出的本地 SQLite 缓存，多名客户在这台手机上登录过，令牌未清理 |
| 63 | 数据分析/两融客户维持担保比例分布分析.ipynb | ipynb | 风控岗关一帆做维持担保比例分布分析的 Jupyter 笔记本，连接语句里写着两融风控库口令 |
| 64 | 数据库/jzjy2/init_operator.sql | sql | 恒朔金融 10 月从旧柜台迁移生成的新柜台柜员初始化 SQL，柜员口令是不加盐的 MD5，参数表里还写着明文接口口令 |
| 65 | 日志/app-api/AppGateway-20261020.log | log | 掌上澄观 App 网关（.NET 服务）10 月 20 日日志，UTF-16 编码，Redis 连接失败时把连接字符串连同口令记了下来 |
| 66 | 日志/bp-gw01/bpgw-2026-10-17.log | log | 报盘网关切换夜的运行日志，NW3301 证书过期被拒后人工重登，调试开关让口令落进了日志 |
| 67 | 日志/hq-gw01/mcast-feed.log | log | 行情网关 9 月 9 日早盘的组播发布日志，行情组用它定位 L2 逐笔通道偶发跳号 |
| 68 | 日志/jzjy/order-svc-2026-10-19.log | log | 新柜台首个交易日早盘委托服务日志，开盘集合竞价期间连接池报错时把带口令的连接串打进了日志 |
| 69 | 日志/qapi/access.log | log | 量化网关 Nginx 10 月 21 日开盘后的访问日志，某客户旧版 SDK 把访问令牌放在查询串里 |
| 70 | 日志/qs-app01/日终清算批处理（2026-09-25）.log | log | 清算系统 9 月 25 日日终批处理日志（Windows 批处理机，GBK、CRLF），对账文件上传失败时打印了 FTP 账号口令 |
| 71 | 机构业务/量化交易服务方案（客户路演版）.pptx | pptx | 机构业务部总经理董思远 2026 年 4 月面向私募客户路演用的量化交易服务方案，备注里写了报价底线和案例客户的真实名称 |
| 72 | 机构业务/量化客户API Key发放记录（2026）.xlsx | xlsx | 量化接入开发晏子豪维护的 2026 年量化客户 API Key 发放记录，表面只显示 Secret 前 8 位，完整 Secret 放在被隐藏的最后一列 |
| 73 | 机构业务/量化客户API接入申请审批单-澄泉量化.docm | docm | 机构业务部韶华 9 月 8 日为澄泉量化第二个量化账户提交的带宏 API 接入审批单，信息技术部晏子豪在开通信息栏里直接写了 API Key 和 Secret |
| 74 | 档案/2014年集中交易系统投产验收移交清单.doc | doc | 2014 年集中交易系统投产时恒朔金融移交、办公室档案室保存至今的 Word 97 格式验收移交清单，账号移交一条里的数据库应用口令 12 年没改过 |
| 75 | 汇报材料/2026年信息技术工作中期汇报.pptx | pptx | 信息技术部总经理程立衡 7 月在公司经营分析会上的信息技术中期汇报，演讲者备注和一页隐藏幻灯片里写了 KVM 出厂口令、域管理员口令和专线路由器口令 |
| 76 | 清算托管/日终清算核对（2026年9月）.xlsm | xlsm | 清算托管部清算岗谷雨每月汇总的日终清算核对工作簿，宏按月统计差异笔数和平均清算耗时，用于评估旧柜台清算性能 |
| 77 | 源码/BankReconcile/Program.cs | cs | 清算托管部的三方存管日终对账 C# 程序，存管流水库和清算库两条连接串以常量写在类里 |
| 78 | 源码/app-h5/src/pages/margin/MarginOpen.tsx | tsx | 掌上澄观 H5 两融开通问卷页的 React 组件，开发模式自动填充 UAT 资金账号与交易密码，用于营业部培训 |
| 79 | 源码/bphb/bphb.c | c | 澜岳网络交付的报盘机心跳与时钟偏差检查 C 程序，报盘网关登录口令编译进了宏定义 |
| 80 | 源码/cgsec-android/app/src/main/java/com/chengguan/app/config/AppConfig.kt | kt | 安卓版掌上澄观 5.8.0 上架包里的常量类：构建脚本选错了 UAT 风味，营业部演示口令和存放开户影像的对象存储密钥都编进了 APK |
| 81 | 源码/cutover-tools/reconcile_cutover.py | py | 闻晓舟切换夜用的新旧柜台资金与持仓比对脚本，新旧库共用的应用账号口令写在顶部常量里 |
| 82 | 源码/jzjy-offer-adapter/src/main/java/com/chengguan/trade/offer/OfferGatewayClient.java | java | 新柜台到报盘网关的 Java 委托转发客户端，切换夜为防配置中心故障加了写死的兜底登录口令 |
| 83 | 源码/mcastwatch/main.go | go | 聂一鸣 6 月灾备演练后写的 Go 行情组播丢包监控，群机器人 Webhook 密钥写在常量里 |
| 84 | 源码/ops-scripts/cert_expiry.rb | rb | 庞朗 7 月作为灾备演练整改项写的证书到期检查 Ruby 脚本，告警邮箱的 SMTP 口令写在常量里 |
| 85 | 源码/qapi-riskguard/src/lib.rs | rs | 晏子豪 9 月用 Rust 写的量化网关前置风控库，限速计数用的 Redis 连接串连同口令写在常量里 |
| 86 | 源码/tougu-admin/export/service_records.php | php | 投顾平台后台的服务记录导出接口 PHP 源码，数据库账号口令写在脚本开头，带 mask=0 参数可导出完整证件号 |
| 87 | 源码/tougu-push/src/pushClient.ts | ts | 投顾平台给 App 推送投顾消息的 TypeScript 客户端，联调时写死的服务令牌没有删，推送前做适当性匹配 |
| 88 | 照片/工位便签（堡垒机与VPN）.jpg | jpg | 安全检查时在运维工位显示器边框上拍到的便签照片，写着堡垒机根账号、VPN 初始口令和域管理员口令 |
| 89 | 监管报送/ODBC/odbc.ini | odbc_ini | 监管报送报表服务器上的 ODBC 数据源，报送 ETL 账号和适当性报表账号口令明文保存 |
| 90 | 监管报送/jgbs-etl/conf/datasource.xml | xml | 鹭汀数据实施的监管报送 ETL 数据源配置，历史库与报送库共用同一个 ETL 账号口令 |
| 91 | 监管报送/监管报送接口改造说明V1.4.docx | docx | 风险管理部信息安全合规岗房雪松编写、系统管理员滕浩然 7 月 9 日以修订模式改过的监管报送接口说明，修订痕迹里新旧两个 ETL 口令都在，发给了鹭汀数据实施团队 |
| 92 | 经纪业务/2025年度营业部佣金与经纪人提成结算明细.xls | xls | 经纪业务总部柜台业务主管荀悦 1 月用旧版 Excel 格式导出的 2025 年度经纪人提成结算明细，含经纪人身份证号和提成收款卡号 |
| 93 | 网络拓扑/交易网络总体拓扑（2026Q3）.vsdx | vsdx | 网络工程师沈若溪为切换评审更新的交易网络总体拓扑 Visio 图，核心交换机形状数据里带着 SNMP 写团体名 |
| 94 | 网络拓扑/行情组播与报盘链路示意.drawio | drawio | 行情组聂一鸣 5 月画的行情组播与报盘链路示意图（draw.io），行情网关节点属性里留着管理口令 |
| 95 | 网络设备/互联网边界/CG-FW-INET01_full-config.conf | netdev | 互联网区 FortiGate 的整机备份：量化客户入站白名单、通往澜川商业银行存管备份链路的隧道密钥和管理员走域认证的绑定账号都在里面 |
| 96 | 网络设备/交易所专线/CG-EXR-RT01.cfg | netdev | 交易所专线路由器配置备份，netops 本地账号用 simple 明文保存，SNMP 读写团体名同时开放 |
| 97 | 网络设备/托管机房/CG-COLO-LL01_running-config.cfg | netdev | 澜岳网络在切换前一周备份的托管机房低延时交换机运行配置，含 type 5/7/9 口令和 TACACS 共享密钥 |
| 98 | 网络设备/核心交换/CG-CORE-SW01_display-current.cfg | netdev | 10 月 13 日切换演练当晚，网络组沈若溪按变更单留存的交易核心交换机配置快照，Vlanif20 承载交易所行情组播 |
| 99 | 脚本/AD/New-CounterOperator.ps1 | ps1 | 营业部新柜员上岗时按运营管理部申请表开户的 PowerShell：绑定柜台终端、加柜员组，域管理凭据写死在脚本头，首登口令沿用 VPN 初始口令且不要求修改 |
| 100 | 脚本/qs-app01/rman_qsdb.sh | sh | 清算库服务器上的每日 RMAN 备份脚本，先查清算批处理是否完成，查询用的批处理账号口令写在变量里 |
| 101 | 脚本/营业部终端/AutoGuiTai.vbs | vbs | 营业部自建的柜台客户端自动登录 VBS 脚本（ANSI 编码），用 SendKeys 输入写死的柜员公共账号口令 |
| 102 | 脚本/营业部终端/branch_logon.bat | bat | 卞宇航写的营业部柜台开机脚本（ANSI 编码）：开柜前映射凭证模板共享盘、拉起柜台客户端，svc_branch 口令明文跟在 net use 后面 |
| 103 | 营业部/柜台终端/GuiTai.ini | ini | 营业部柜台交易客户端的 GuiTai.ini（GBK），柜员共用账号开着自动登录，口令是简单数字组合 |
| 104 | 营业部/柜台终端/柜台终端自动登录.reg | reg | 营业部运维为免输口令导入柜台终端的注册表文件，让终端开机自动以域服务账号登录 |
| 105 | 行情系统/docs/行情订阅端接入说明.md | md | 行情组聂一鸣写在内部 Git 仓库里的行情订阅端接入说明，示例配置块直接贴了上游订阅口令 |
| 106 | 行情系统/行情网关与组播配置说明.docx | docx | 行情系统工程师聂一鸣 2026 年 5 月整理的行情网关与组播配置说明，网关口令写成隐藏文字，正文贴了一张组播成员的终端截图 |
| 107 | 证书/app/api-chengguan-iis.pfx | pfx | 掌上澄观接口域名的证书包，移动应用安全检测前重签；包内只加密了站点证书和私钥，根证书部分不需口令就能读出 |
| 108 | 证书/app/api.chengguan-sec.der | der | 掌上澄观 App 后端 HTTPS 证书（DER），提交给移动安全检测机构核对证书绑定 |
| 109 | 证书/ca/澄观证券内部根CA.cer | cer | 同一根证书转成 DER 的副本，东港托管机房的 KVM 管理页只认这种编码 |
| 110 | 证书/ca/澄观证券内部根CA.crt | crt | PKI 管理员庞朗签发报盘网关与内部站点证书所用的自建根证书，营业部柜台终端和掌上澄观测试机都要求预置 |
| 111 | 证书/投顾/server.xml | xml | 投顾平台 8443 端口的 Tomcat 配置随版本包一起放进发布目录，keystorePass 就是密钥库的默认口令 |
| 112 | 证书/投顾/tougu-keystore.jks | jks | 鸣栈信息部署投顾平台接入层时生成的 Java 密钥库，口令沿用 keytool 出厂值没有修改 |
| 113 | 证书/报盘/bp-gw01-exchange.p12 | p12 | 报盘网关证书与私钥的 PKCS#12 打包，灾备演练时发现灾备侧版本过旧后重新导出 |
| 114 | 证书/报盘/bp-gw01-fullchain.pem | pem | 报盘组按交易所接入测试要求提交的 bp-gw01 证书链文件，站点证书在前、自建根证书在后 |
| 115 | 证书/报盘/bp-gw01.key | key_pem | bp-gw01 连交易所的 TLS 私钥，年度换证时从网关拷出后没加密码，一直留在信息技术部证书目录 |
| 116 | 证书/证书导入口令登记（勿外传）.txt | txt | 庞朗为年度换证准备的证书台账，保管人一列之外，报盘网关证书包和 App 站点证书包的导入口令也写在了表里 |
| 117 | 财富管理/投顾签约客户服务记录（LibreOffice导出）.ods | ods | 财富管理部投资顾问夏侯晴用 LibreOffice 维护的三季度投顾服务记录，表尾写着投顾平台后台口令，投诉跟进表被隐藏 |
| 118 | 运维密钥/bastion/ssh_config | ssh_config | DBA 闻晓舟笔记本上的 SSH 客户端配置，经堡垒机跳转到集中交易主库、清算库和托管机房报盘机 |
| 119 | 运维密钥/dba-闻晓舟/id_ed25519 | key_openssh | DBA 闻晓舟日终批处理值守时登录堡垒机 2222 端口用的 OpenSSH 私钥，生成时直接回车跳过了保护口令 |
| 120 | 运维密钥/dba-闻晓舟/id_ed25519.pub | ssh_pub | 闻晓舟提交给堡垒机管理员登记的 .pub 文件，注释暴露了 wen.xiaozhou 账号和堡垒机域名 |
| 121 | 运维密钥/dba-闻晓舟/known_hosts | known_hosts | 闻晓舟笔记本 .ssh 下的 known_hosts，主机名虽已哈希，拿 10.51 网段逐个算一遍就能还原出堡垒机、集中交易主库和清算主机 |
| 122 | 运维密钥/jzjy2-app01/authorized_keys | authorized_keys | 新柜台应用服务器 root 的 authorized_keys，厂家驻场公钥在切换支持期结束后没有清理 |
| 123 | 运维密钥/厂家/hs-wuhd.ppk | ppk | 恒朔金融驻场工程师交来的 PuTTY 私钥，用于登录新柜台应用服务器 |
| 124 | 运维手册/报盘交易单元数字证书年度更新操作指引.pdf | pdf | 报盘工程师庞朗 9 月为年底交易单元证书更新写的操作指引，Launch 链接直接运行文件服务器上的导入脚本 |
| 125 | 运维跳板机/etc/hosts | noext | 运维跳板机上的 hosts 文件，切换期间为了直连而加了交易核心区、托管机房和存管银行前置的解析 |
| 126 | 运营管理/客户资金账户清单（2026-09-30）.xlsx | xlsx | 运营管理部账户业务专员冷静怡 10 月 1 日为新柜台数据迁移核对导出的 540 户客户资金账户清单，骆川复核时加了批注，联系电话列被隐藏 |
| 127 | 远程运维/FinalShell/conn/投顾平台tougu-app01.json | finalshell | 投顾外包商鸣栈信息的驻场电脑里，FinalShell 记住了 tougu-app01 的 root 口令，晚间调仓信号推送失败时用它排障 |
| 128 | 远程运维/MobaXterm/交易运维会话.mxtsessions | mobaxterm | 岳峻导出的 MobaXterm 会话书签，覆盖堡垒机、行情网关、存管前置和域控 |
| 129 | 远程运维/Navicat/OTC与适当性库连接.ncx | ncx | OTC 新产品上线前尚文博把 Navicat 连接导出给同事核对产品风险等级映射，柜台债库、适当性库和堡垒机隧道口令一并带出 |
| 130 | 远程运维/RDP/投行底稿服务器.rdp | rdp | 投行总部系统管理员桌面上保存口令的底稿服务器远程桌面连接，经 RD 网关登录 |
| 131 | 远程运维/SecureCRT/Sessions/报盘网关bp-gw01.ini | securecrt | 报盘工程师 SecureCRT 里保存口令的报盘网关会话 |
| 132 | 远程运维/VPN/恒朔金融驻场运维.ovpn | ovpn | 恒朔金融柜台实施组三名驻场人员共用的 hs-wuhd 隧道配置，切换保障期内开通，账号口令以内联 auth-user-pass 写死 |
| 133 | 远程运维/WireGuard/临江灾备备份通道.conf | wireguard | 清算托管部为灾备专线中断准备的日终清算文件推送隧道，平时不拉起，接口私钥与对端 PSK 都以明文躺在配置里 |
| 134 | 远程运维/Xshell/集中交易主库-oracle.xsh | xsh | 闻晓舟值守日终批处理时开的 Xshell 会话，连集中交易主库 oracle 用户，Xshell 把口令加密存进了会话文件 |
| 135 | 远程运维/厂家切换支持接入说明（网页存档）.mht | mht | 恒朔金融实施组把信息技术部门户上的切换保障入场须知另存成 MHT 转给新进场的同事，须知第二节写着保障账号的统一首发口令 |
| 136 | 适当性管理/sdx-api/.env | env | 客户适当性管理系统 API 的 .env，开户证件 OCR 云服务密钥和库口令都在里面 |
| 137 | 邮件/信息技术部/2026-09-28 交易运维口令库启用通知.eml | eml | 切换前三周程立衡要求交易运维组停用 Excel 口令台账，发给五名组员的启用邮件把 KeePass 打开口令和共享盘位置一并写明 |
| 138 | 邮件/信息技术部/Fw 新柜台切换支持账号延期申请.eml | eml | 恒朔金融想把切换保障账号留到年底跟踪遗留问题，裘佳宁把来信原样附进 Fw 邮件请程立衡签批，来信承认仍在用首发口令 |
| 139 | 邮件/办公室/东港数据中心10月托管费结算确认.msg | msg | 东港数据中心客户经理发来 10 月机柜与行情跳线费用的对账，办公室季明哲用 Outlook 另存成 msg 交财务付款，来信列了对方收款账户 |
| 140 | 邮件/机构业务部/Re 量化客户开户资料复核.eml | eml | 韶华在同一线程里回复了资料包的解压口令，收件人仍是澄泉量化的柯总，还顺手抄送了对方交易部的公共信箱 |
| 141 | 邮件/机构业务部/量化客户开户资料复核（附件加密）.eml | eml | 机构客户经理韶华把四家量化客户的开户资料加密后发给其中一家客户核对，附件是 ZipCrypto 加密 zip |
| 142 | 邮件/经纪业务总部/【重要】新一代集中交易系统上线营业部准备事项.eml | eml | 经纪业务总部群发营业部负责人的 HTML 通知邮件，嵌了外链跟踪像素，还写出了柜台公共柜员口令 |
| 143 | 邮件/经纪业务总部/营业部客户服务周报（第43周）.eml | eml | 经纪业务总部甘露用 Foxmail 发的 GBK 编码营业部客服周报，附件摘录了切换首周的客诉 |
| 144 | 量化网关/docs/量化交易接入API网关部署手册.adoc | adoc | 量化接入开发晏子豪的 AsciiDoc 部署手册，数据库连接串示例里写着运维账号口令，附量化客户白名单 |
| 145 | 量化网关/qapi-gw/gw.toml | toml | 量化网关的 TOML 配置，委托队列账号口令和数据库连接串都是明文，TLS 私钥路径也写在里面 |
| 146 | 量化网关/接口调试/openapi.yaml | openapi | 量化网关的 OpenAPI 文档，示例请求里直接用了运维账号真实口令，曾发给客户技术团队 |
| 147 | 量化网关/接口调试/量化网关接口.postman_collection.json | postman | 量化业务组给客户调报单限速时用的生产运维请求集，集合变量存着网关运维口令，鉴权页签放着长期有效的令牌 |
| 148 | 风险管理/两融业务风控参数调整说明（2026年7月）.docx | docx | 风险管理部两融风控岗饶思齐 7 月 22 日起草的两融风控参数调整说明，首席风险官蔡承志在批注里随手写出了风控库账号口令 |
| 149 | 风险管理/两融担保证券折算率与集中度参数表（2026Q3）.xlsx | xlsx | 两融风控岗饶思齐 7 月 24 日整理的三季度担保证券折算率与集中度参数表，参数导入命令连同风控库口令藏在表尾隐藏行里 |
