# telecom（电信运营商）测试语料报告

生成脚本：`testdata/generators/telecom.py`（单位画像）+ `testdata/generators/telecom/`（office、sheets、pdfimg、text、code、code_more、ops、mailarc 八个模块，`_util.py` 放本行业共用的小工具）+ 共享工具 `testdata/generators/_lib/`（未改动）。运行 `python3 testdata/generators/telecom.py` 即在 `testdata/corpus/telecom/` 下重新生成全部文件与 `manifest.json`；每个文件的随机数都来自 `c.rng(相对路径)`，不读时钟、不用 uuid4 / urandom。

全部内容虚构。单位、人员、厂商、系统名均为编造；域名只用 `*.example` 和 `example.com`，公网地址只用 192.0.2.0/24、198.51.100.0/24、203.0.113.0/24 与 2001:db8::/32，云厂商密钥由工具包按格式生成，AWS 密钥只用官方 EXAMPLE 值。业务内容按 README 第 6 节 telecom 画像单独撰写（BOSS 计费与营业、RADIUS/AAA、5GC 与 OMC 网管、OLT/BRAS 割接、号卡与实名制、话单与信令、IDC 与 CDN、政企专线、护网），没有沿用 energy 的文字。

## 0. 单位画像摘要

- 单位：九域通信股份有限公司沧澜分公司（省级分公司，固网、移动、IDC 全业务），域名 `jiuyu-telecom.example`，AD 域 `corp.jiuyu-telecom.example`，网元管理网内部域 `mgmt.jiuyu-telecom.example`，城域网私有 ASN 64512。
- 部门 9 个：网络运维中心、IT 支撑中心、政企事业部、客户服务中心、网络安全部、IDC 事业部、市场部、综合部、无线网络优化中心。
- 人员 46 名（姓名、拼音账号、部门、岗位、工号、手机、邮箱、身份证号、分机，按固定种子生成）。
- 业务系统 15 个：BOSS 计费、BOSS CRM 营业、OMC 无线与传输网管、5GC 网元管理（AMF/SMF/UPF）、城域网 DNS 递归、AAA/RADIUS、短信网关、IDC 资源管理、CDN 调度、ITSM、实名制核验平台、营业厅终端管理、信令监测、AD 域、运维堡垒机。
- 网络：IT 支撑网 10.131.0.0/16（基础服务、BOSS/CRM、AAA、短信、IDC、CDN、营业厅、桌面、VPN 地址池分段），网元管理网 172.22.0.0/16（设备 Loopback、OMC、5GC OAM、信令探针），宽带用户地址池 198.51.100.0/24，IDC 客户公网段 203.0.113.64/26，骨干上联 203.0.113.0/30，IPv6 2001:db8:131::/48。网络设备 7 台：城域网出口路由器（Cisco 风格）、BRAS 与 OLT（华为风格）、汇聚交换机（H3C 风格）、IDC 出口防火墙（FortiGate 风格）、SSL VPN、TACACS+。
- 外部合作方 6 家（虚构）：澄峰网络（BRAS/OLT/5GC/OMC 供货与维保）、翰云软件（BOSS/CRM/实名制开发驻场）、星迅短信（行业短信 SP）、恒睿信安（等保测评与护网值守）、北枢云（IDC 托管与政企专线客户）、远拓工程（光缆与基站代维）。
- 时间线：2026 年 3 月到 11 月；7 月 14 日城域网 DNS 随机前缀攻击故障，8 月护网行动，10 月 17 日夜间高新区 BRAS 扩容割接。
- 共用口令 19 组（BOSS、CRM、RADIUS 共享密钥与后端库、TACACS+、SNMP 只读/读写、网络设备 netops、OMC、SSL VPN、域管理员、短信网关、IDC、ITSM、实名制、信令库、5GC 网元、营业厅终端、堡垒机），在不同格式的文件里重复出现，形成 20 个跨 ≥3 种格式的口令复用组。

## 1. 数量统计

文件 148 个，埋设值 1098 个。

### 按格式（format）

| format | 文件数 | format | 文件数 | format | 文件数 |
|---|---:|---|---:|---|---:|
| eml | 6 | log | 6 | docx | 5 |
| netdev | 5 | pdf | 5 | xlsx | 5 |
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
| vbs | 1 | vsdx | 1 | vue | 1 |
| webp | 1 | wireguard | 1 | xls | 1 |
| xlsm | 1 | xsh | 1 | xz | 1 |

### 埋设值按实体类型

| 实体类型 | 个数 | 实体类型 | 个数 |
|---|---:|---|---:|
| ip | 117 | domain | 7 |
| url | 23 | email | 44 |
| phone | 193 | id_card | 52 |
| bank_card | 11 | uscc | 13 |
| account | 109 | credential | 162 |
| private_key | 4 | access_key | 22 |
| connection_string | 7 | password_hash | 35 |
| certificate | 5 | mac | 12 |
| cidr | 14 | host | 62 |
| business_system | 20 | person | 151 |
| organization | 26 | department | 9 |

### 7 种风险（声明该风险的文件数）

| 风险 | 说明 | 文件数 |
|---|---|---:|
| plaintext_credential | 明文凭据暴露 | 99 |
| password_reuse | 口令复用 | 79 |
| privileged_account_exposure | 高权限账号暴露 | 52 |
| default_or_weak_password | 默认 / 弱口令 | 33 |
| bulk_pii_exposure | 大量个人信息暴露 | 26 |
| sensitive_hidden_content | 隐藏内容含敏感信息 | 10 |
| external_reference_honeytoken | 外链 / 蜜标 | 17 |

### 28 个特征（声明该特征的文件数）

| 特征 | 说明 | 文件数 | 特征 | 说明 | 文件数 |
|---|---|---:|---|---|---:|
| hidden_sheet | 隐藏工作表 | 2 | very_hidden_sheet | 深度隐藏工作表 | 1 |
| hidden_row | 隐藏行 | 1 | hidden_column | 隐藏列 | 2 |
| hidden_slide | 隐藏幻灯片 | 2 | hidden_text | 隐藏文字 | 2 |
| comment | 批注 | 4 | revision | 修订痕迹 | 2 |
| speaker_notes | 演讲者备注 | 4 | doc_properties | 文档属性含信息 | 28 |
| macro_flag | 宏工程存在 | 3 | merged_cells | 合并单元格 | 7 |
| multi_row_header | 多行表头 | 2 | embedded_image_ocr | 内嵌图片含文字 | 3 |
| image_only_pdf | 无文本层的 PDF 页 | 1 | password_required | 需要密码才能打开 | 8 |
| extension_mismatch | 扩展名与实际格式不符 | 1 | nested_archive | 压缩包嵌套 | 1 |
| gbk_filename | 压缩包内 GBK 文件名 | 1 | non_utf8_encoding | GBK / GB18030 / UTF-16 编码 | 12 |
| key_path_config | 配置键路径含敏感键 | 8 | attachment | 邮件附件 | 4 |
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

以下命令均在本环境（Linux，Python 3.13.18）实际运行，没有使用 `--allow-incomplete` 等宽松参数。

| 检查 | 命令 | 结果 |
|---|---|---|
| 生成 | `python3 testdata/generators/telecom.py` | 退出码 0；末行“数量与篇幅下限：全部满足” |
| validate | `python3 -m fmtkit.validate ../corpus/telecom --strict` | 退出码 0：`汇总：文件 148 个（2936.8 KB），埋设值 1098 个：已核验 1098（其中依据 ocr_text 62）；错误 0，警告 0。通过` |
| coverage | `python3 -m fmtkit.coverage ../corpus/telecom --markdown`（只对本行业目录） | 本行业一行：`\| telecom \| 148 \| 1098 \| 6 \| 2711.9 \| 100 \| 7 \|`；输出中没有“支持但尚未覆盖”条目；7 种风险全部非 0；“没有任何文件触发的结构（0）：无” |
| windows_check | `python3 -m fmtkit._selftest.windows_check ../corpus/telecom` | `合计 18 项：失败 0，跳过 10`（见下表） |
| 确定性 | PYTHONHASHSEED=1 与 =2 各生成一次，`find … \| sort -z \| xargs -0 sha256sum` 后 diff | 两次生成一致（149 个文件，含 manifest.json） |
| winpath_check | `python3 -m fmtkit._selftest.winpath_check ../corpus/telecom` | `路径检查：文件与目录 304 个，压缩包成员 18 个，问题 0 个。通过` |
| 工具包未改动 | `sha256sum -c --quiet /home/user/tools.sha256`（在 testdata/tools 下） | `工具包未改动` |
| 占位词全量扫描 | `spot2.py telecom <12 个路径>` | `占位词命中： 0` |
| 跨文件重复长句 | `dupcheck.py telecom` | `跨文件重复的中文长句： 0` |
| 跨行业相似度 | `xcheck.py telecom`（在 testdata 下） | `telecom 3`，剩下 3 条都属于返工说明列出的例外（见第 3 节） |

windows_check 汇总表（Linux 上只有 openssl 能运行；7z、tar、ssh-keygen、certutil、.NET Package.Open、System.Drawing、Edge 解码 webp、Windows.Data.Pdf、Jet OLEDB、RichEdit 这 10 项因缺少 Windows 工具跳过，**均未验证**）：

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

返工后重新抽查 12 个文件（账号台账 xlsx、付款明细 xls、实名制接口规范 docx、DNS 故障报告 docx、加密 IDC 合同 pdf、值班台便签 jpg、补发口令的 Re 邮件 eml、代维结算 msg、厂家接入说明 mht、CDN 试点 tfvars、营业厅 App appsettings.json、OMC 客户端 ini），其中多数是本轮改写过的文件：用 `spot2.py`（基于 `fmtkit.extract`）读出正文，内容与场景一致，无占位文字。加密 PDF 在抽查脚本里不带口令，读出 0 个文本段，属预期；validate 用 manifest 中登记的口令解开并核验了它的全部埋设值。全量扫描：需求列出的 6 个占位词命中 0；跨文件重复的中文长句 0 条。

## 3. 没做到的地方与不满意的样本

- 初稿有 40 条场景/正文与先完成行业过于相似（35 条 scenario 相似度超过 0.7，5 条正文句去掉数字英文后相同），已按本行业业务改写。另外把相似度在 0.6—0.7 之间、句式明显套用同一模板的 33 条场景也一并重写，相关正文同步改了：付款明细 xls 的经办人、CDN 试点 tfvars 的注释、厂家接入说明 mht 的正文。xcheck 剩余 3 条都是例外：2 条是 doc / xlsm 中 OLE/VBA 二进制结构被解成的汉字乱码，1 条是工具包 Excel 风格表格截图自带的菜单栏文字。
- windows_check 的 10 项在 Linux 上跳过，未验证，需要在 Windows 上复验（第 6.2 节）。图片里的中文只能靠 ocr_text 登记，没有人工看图。
- 附录 B 中 xlsb、ppt、wps、dps、evtx、mdb 6 项工具包不支持，按 gaps 登记，未生成。
- 华为 VRP（BRAS、OLT）、H3C Comware 的 cipher / irreversible-cipher 口令和 FinalShell 口令是工具包生成的“格式正确的虚构密文”（meta 中 real=False），不能被真实算法解开；Cisco type 5/7/9、FortiOS、SecureCRT、Navicat、Xshell、RDP 用的是工具包的真实算法。因此 OLT 配置里 root 的出厂口令只能以密文形式出现，这个文件没有声明 default_or_weak_password（出厂口令 admin 在 OLT 二进制备份和账号台账隐藏表里以明文出现，那两处声明了）。FortiGate 配置里的管理员口令同为哈希，也没有声明弱口令风险。
- 7z 用纯 Python 的 `seven_zip_py`（不加密）；加密压缩包只有 ZipCrypto zip 一种；rar 只有存储方式。
- KeePass 口令库只有 5 个条目，营业厅 App 的 SQLite 缓存只有 3 张小表，RADIUS 日志 7z 只有 42 行，体量偏小。
- 宽带用户地址池 198.51.100.0/24 与部分政企专线客户的 /29 地址段在虚构画像里落在同一个文档网段内，真实网络不会这样分配；文档网段只有三个 /24，未再细分。
- 篇幅：4 份 docx/docm（专线审批单、护网方案、实名制接口规范、DNS 故障报告）最初不到 1500 字，2 份 xlsx（账号台账、专线客户清单）主表不到 30 行，已补写售后维护约定、纪律要求、渠道接入流程、客户服务处置等实质段落，并补充网元与客户行后达标。
- 开发过程中的一个流程问题：会话共用的临时目录里有一个复制到 wip 目录的辅助脚本，中途被另一个行业的子任务改成了复制它自己的文件，导致 `/mnt/project-files/duet-industries/wip/telecom/` 有一段时间只停留在早期版本（只有 office 模块）。发现后已改用本行业专用的脚本名重新复制，现在 wip 中的 telecom.py 与 telecom/ 下全部 10 个 .py 与源码逐字一致（diff 为空）。这期间那个被改过的脚本也执行过几次，内容是把 education 的源码复制到 education 自己的 wip 目录，没有改动 education 的源码。
- 工具包的密钥缓存会在 `testdata/tools/.fmtkit-cache/` 下写缓存文件（工具包自身行为，源码没有改动，sha256 校验一致）。

## 4. 绕开的工具包缺陷

- `textfmt.write_properties` 的转义问题同 energy 报告 4.1。本行业的 `BOSS/crm-service/application.properties` 改为手写正文，用 `T.write_text(body, ext="properties", marker_prefix="# ")` 落盘，值中的 `!`、`#` 与中文保持原样，抽取与核验正常。
- 本行业没有发现新的工具包缺陷。开发中遇到的 `write_log` 传 3 元组报 KeyError、BRAS syslog 中 `%` 需要写成 `%%` 等，都是调用方用错，已在脚本里改正。

## 附：文件计划与场景清单

| # | 路径 | format | 场景 |
|---:|---|---|---|
| 1 | AAA平台/aaa-db01/my.cnf | cfg | radius 后端库 aaa-db01 的 /etc/my.cnf，韩旭接手 AAA 后为了直接敲 mysql 查在线会话，在 client 节补上了 radius 账号口令 |
| 2 | AAA平台/radacct导出-高新区BRAS（2026-10-16）.csv | csv | AAA 管理员韩旭割接前一天导出的高新区 BRAS 宽带会话记录（关联了装机联系电话），作为割接前后在线用户对比基线 |
| 3 | AAA平台/raddb/clients.conf | conf | AAA 主用机 FreeRADIUS 的 NAS 客户端列表：高新、开发区、老城三台 BRAS 用同一个 RADIUS 共享密钥，localhost 那条 testing123 一直没删 |
| 4 | AAA平台/scripts/reconcile_bb.py | py | AAA 平台管理员每周运行的宽带话单核对脚本，同时写死了 RADIUS 后端库与 BOSS 计费库两套口令 |
| 5 | BOSS/billing-db/scripts/backup_billdb.sh | sh | 计费数据库管理员宋嘉豪写的 BILLDB 每日 expdp 备份脚本，system、应用账号与灾备同步口令都写在变量里 |
| 6 | BOSS/crm-service/application.properties | properties | BOSS CRM 营业服务后端的 Spring 配置，翰云软件交付时含 CRM 库口令和实名制平台营业厅渠道密钥 |
| 7 | BOSS/rating-engine/src/main/java/com/jiuyu/boss/rating/RatingEngine.java | java | BOSS 计费语音批价引擎的 Java 源码，翰云软件 2018 年割接时写的配置中心兜底连接参数至今未删 |
| 8 | CDN/cdn-scheduler/scheduler.cfg | cfg | CDN 调度平台回源鉴权配置，陆欣妍维护，回源账号与平台运维账号同一个口令 |
| 9 | CDN/云回源/main.tf | tf | CDN 访问日志上云分析试点，陆欣妍在阿里云深圳区建 VPC 和 RDS 日志库，cdnlog 账号口令以字面量写在 alicloud_db_account 资源里 |
| 10 | CDN/云回源/terraform.tfstate | tfstate | 首次 apply 后生成的 CDN 试点状态文件，RDS 连接地址和 cdnlog 口令明文落在 attributes 里，sensitive 标记只管命令行回显 |
| 11 | CDN/云回源/terraform.tfvars | tfvars | 试点目录里的 tfvars 存着 CDN 试点子账号的 AccessKey 对，整个目录后来被拷进 IT 支撑中心共享盘 |
| 12 | IDC事业部/CDN/cdn-edge-nginx-conf.tgz | tgz | 狄飞给 CDN 边缘节点做的 nginx 配置打包备份（tar.gz），回源鉴权还是试运行时写死的 Basic 头，注释里留着 origin 账号口令 |
| 13 | IDC事业部/IDC机柜上架单汇总（2026Q3）.xlsx | xlsx | IDC 事业部资源与交付专员景小雨汇总的三季度机柜上架单，带外管理口令与机柜锁密码记在隐藏的现场记录行里 |
| 14 | IDC事业部/idc-portal-api/public/index.php | php | IDC 客户自助门户后端 PHP 入口文件，外包开发把资源管理库的管理员账号口令写成常量 |
| 15 | IDC事业部/idc-portal-web/src/views/IdcPower.vue | vue | IDC 客户自助门户的机柜用电页面 Vue 组件，开发联调用的资源管理系统管理员账号口令留在了源码里 |
| 16 | IDC事业部/北枢云IDC机柜租赁及带宽服务合同（加密）.pdf | pdf | IDC 事业部景小雨 6 月与北枢云签订的机柜租赁及带宽服务合同电子版，按法务要求加密后通过邮件发给客户 |
| 17 | IDC事业部/高新区IDC三期扩容项目启动会（宏版·自动计时）.pptm | pptm | IDC 事业部总经理袁振华 9 月 7 日三期扩容项目启动会使用的带计时宏演示文稿，附现场联系人手机号 |
| 18 | ITSM/db/init_itsmdb.sql | sql | ITSM 升级 7.4 前用 mysqldump 从生产库导出、留在部署目录的 itsmdb 初始化脚本：工程师表口令是无盐 md5，sys_config 里有告警邮件 SMTP 口令，AD 同步竟用了域管理员口令 |
| 19 | ITSM/itsm-deploy/docker-compose.yaml | yaml | ITSM 4 月由 7.2 升到 7.4 时改为容器部署，陆欣妍写的 compose 没用 secrets，itsm_app 库口令和 MySQL root 口令直接放在 environment 段 |
| 20 | IT支撑中心/ODBC/odbc.ini | odbc_ini | 报表服务器 rpt01 上给月度宽带话单报表用的 ODBC 数据源，RADIUS 库只读账号和 ITSM 报表账号的口令都以 PWD 明文保存 |
| 21 | IT支撑中心/Oracle客户端/tnsnames.ora | tnsnames | IT 支撑中心给营业报表、实名稽核和话费核对人员装 Instant Client 时统一拷贝的 tnsnames.ora，BILLDB 配了主备两个节点，还留着 2018 年旧计费库 BILL11G 的连接 |
| 22 | IT支撑中心/scripts/Sync-HallOperators.ps1 | ps1 | 系统管理员韩旭按 CRM 营业员导出同步域账号的 PowerShell 脚本，新账号统一初始口令以明文写在变量里 |
| 23 | IT支撑中心/数据库导出/billdb-sys_param-20260930.sql.bz2 | bz2 | 计费库参数表导出（bz2），话费充值支付通道的商户密钥以明文保存 |
| 24 | IT支撑中心/数据库导出/crm_operator-20261001.sql.gz | gz | 10 月 1 日 CRM 营业员与操作员表的月度 gzip 导出，供实名稽核比对工号，全部 46 人的手机号都在，pwd_md5 列是无盐 MD5 |
| 25 | IT支撑中心/日志归档/radius-auth-20261017.7z | 7z | 割接当晚的 RADIUS 认证日志打包（7z），开启了失败口令记录，还有一条带出后端库口令的连接错误 |
| 26 | IT支撑中心/网元与支撑系统账号台账（2026年6月复核）.xlsx | xlsx | 等保复测前庞宇牵头、韩旭 6 月逐行核对的网元与支撑系统账号台账：首表列 15 个系统和 18 台网元的管理账号，口令另放在隐藏表，云存储 AccessKey 藏在深度隐藏表 |
| 27 | IT支撑中心/配置备份/smgw01-etc-20261020.tar | tar | 短信网关服务器 /etc 的夜间备份 tar，SP 接入口令与本地库口令相同并明文保存 |
| 28 | OMC/客户端/OmcClient.ini | ini | 网管中心 NOC-PC03 是三班倒共用的值班机，OMC 网管客户端登录的是公共账号 omcadmin，客户端 GBK 编码的 OmcClient.ini 里存着它的口令，任何值班员开机即可进 OMC |
| 29 | 交接/AAA认证计费平台运维交接说明（曹文博→韩旭）.docx | docx | IT 支撑中心 AAA 平台管理员曹文博 2026 年 4 月借调前写给韩旭的交接说明，隐藏文字里留了 RADIUS 后端数据库口令，截图里有拨测账号口令 |
| 30 | 信令监测/sig-collector/application.yml | yaml | 葛天宇 8 月给信令采集服务加 SIP 探针时改的 Spring 配置，ClickHouse 只读账号和采集管理后台 sigadmin 的口令都没走配置中心 |
| 31 | 信令监测/sipprobe/src/main.rs | rs | 信令分析员葛天宇护网期间写的 SIP 信令探针（Rust），写入 ClickHouse 的账号口令是常量 |
| 32 | 公文/关于开展涉诈号卡专项治理工作的通知.ofd | ofd | 9 月 2 日分公司按上级反诈要求印发的涉诈号卡专项治理通知，营业厅店长从公文系统下载的是 OFD 版，附件列出了核查组成员手机号 |
| 33 | 割接方案/2026年10月高新区BRAS扩容割接实施方案（V3）.docx | docx | 网络运维中心宽带接入工程师程子昂 2026 年 10 月为高新区 BRAS 扩容编写的割接方案 V3，AAA 管理员曹文博在批注里写出了现网 RADIUS 共享密钥，主任杜国梁审核时修订了汇聚口地址 |
| 34 | 合同/行业短信SP接入合作协议（星迅短信2026年度）.rtf | rtf | IT 支撑中心短信网关工程师谭思远 1 月从合同管理系统导出的星迅短信 SP 接入协议（RTF），接入参数条款写了 SMPP 账号口令 |
| 35 | 培训/营业厅实名制与反诈受理规范培训.odp | odp | 实名制稽核专员温晓光 8 月为各营业厅营业员准备的实名制与反诈受理培训 ODP 课件，备注里记了营业厅终端本地管理员口令 |
| 36 | 备份/OLT配置备份/CL-GX-OLT-03_cfg.dat | binary | OLT 网管每周自动拉取的 CL-GX-OLT-03 二进制配置备份，用 strings 就能看到 root 出厂口令、SNMP 团体名和 RADIUS 共享密钥 |
| 37 | 实名制/2026年9月新入网用户实名登记稽核抽样.xlsx | xlsx | 客户服务中心实名制稽核专员温晓光 10 月初汇总的 9 月新入网用户实名登记抽样表，530 条记录含证件号与入网号码，第二联系号码列被隐藏 |
| 38 | 实名制/rnv-service/WEB-INF/classes/datasource.xml | xml | 翰云软件打的实名制核验平台 war 包里自带的 RNVDB 数据源定义，测试和生产共用这一份，rnv_app 口令就是生产口令 |
| 39 | 实名制/实名制核验平台接口规范V2.1.docx | docx | IT 支撑中心 CRM 工程师许佳宁 5 月编写的实名制核验平台接口规范，实名制稽核专员温晓光用修订方式把泄露后更换的营业厅渠道 appSecret 写进了正文 |
| 40 | 实名制/接口文档/rnv-openapi.yaml | openapi | 实名制核验平台的 OpenAPI 文档，证件核验示例请求里直接写了营业厅渠道真实密钥 |
| 41 | 客户服务中心/CRM营业员工号导出（2026-09-30）.txt | txt | 客户服务中心实名制稽核组柳青 9 月底从 CRM 导出的营业员工号清单（Unicode 文本），含营业员身份证号与手机号 |
| 42 | 宽带接入/OLT批量开通/olt-batch.conf | conf | 6 月高新区 FTTH 扩容放号前，澄峰网络工程师用 Windows 版 OLT 批量开通工具导出的参数文件（CRLF），OLT-03 到 OLT-08 的 root 仍是出厂口令 |
| 43 | 市场部/2026年第四季度融合套餐资费配置表.ods | ods | 市场部产品经理车怡然用 LibreOffice 编制的四季度融合套餐资费配置表，隐藏的审批权限页记了 BOSS 折扣授权码 |
| 44 | 应急预案/2026沧澜城市马拉松通信保障预案.odt | odt | 无线网络优化中心卓雅 10 月用 LibreOffice 起草的城市马拉松通信保障预案，代维管理邢立在应急通信车一段加了批注提醒口令没改，隐藏段落里有指挥中心 Wi-Fi 后台口令 |
| 45 | 开发调试/CRM营业登录抓包（2026-09-03）.har | har | 9 月 3 日高新营业厅反映 CRM 登录要转半分钟，翰云驻场开发在营业员 YY2137 的电脑上抓的 HAR，登录请求体有工号口令，响应里有会话令牌 |
| 46 | 归档/历史资料/2017年BOSS三期割接移交资料.zip | zip | 2017 年 BOSS 三期割接时翰云黎书航移交给宋嘉豪的资料包（旧 WinRAR 打的 GBK 文件名 zip），计费库 bill_app 的口令至今沿用同一写法只换了年份 |
| 47 | 截图/BRAS拨号691排查-RADIUS配置截图.png | png | 宽带接入工程师程子昂 9 月排查晚高峰“拨号 691”时截的 BRAS 命令行，设备以明文显示了 RADIUS 共享密钥 |
| 48 | 截图/ITSM投诉工单导出列表截图.png | png | 客户服务中心投诉处理组柳青 7 月 DNS 故障后导出投诉工单时截的 ITSM 列表，发给网络运维中心做故障影响分析 |
| 49 | 截图/信令监测大屏（Diameter与SIP）.webp | webp | 护网期间信令分析员葛天宇 8 月 9 日夜里截的信令监测大屏，采集库面板标出了 ClickHouse 地址和查询账号 |
| 50 | 截图/分公司运维协同群聊天记录（文件口令）.jpg | jpg | 8 月 1 日护网开始前一晚的运维协同群截图：鲁海涛把防守方案的打开口令直接打在群里，景小雨跟着贴出北枢云机柜合同 PDF 的口令，两个加密文件的口令就这样进了群聊 |
| 51 | 截图/域控PowerShell批量创建营业员账号.png | png | 9 月营业厅新入职一批营业员，韩旭在 dc01 上用 PowerShell 按 CRM 工号一次开了 6 个域账号时截的窗口，命令行里能看到统一初始口令 |
| 52 | 截图/短信网关管理后台登录页（记住密码）.gif | gif | 短信网关工程师谭思远 5 月向星迅短信报登录异常时截的网关管理后台登录页，浏览器记住的口令被切换成明文 |
| 53 | 截图/网管SNMP采集配置表截图.bmp | bmp | OMC 网管管理员潘振宇给厂家核对 SNMP 采集范围时截的 Excel 表，最后一行写着读写团体名 |
| 54 | 截图/网管值班台便签照片.jpg | jpg | 8 月护网复盘时从网管中心值班台显示器边框上取下的黄色便签（拍照存档），值班长冯雅琴为方便三班倒交接，把 OMC 公共账号、SSL VPN、设备应急 netops 和堡垒机口令抄在了一起 |
| 55 | 截图/计费库话单核对sqlplus截图.png | png | 计费数据库管理员宋嘉豪 10 月核对 9 月宽带话单与 radacct 差异时的 sqlplus 截图，登录命令把账号口令写在了一起 |
| 56 | 扫描件/基站代维故障处理回执（CL-LJ-014）.tif | tif | 远拓工程代维人员单志国 9 月 17 日处理临江县基站退服后手写的纸质回执，扫描成 TIFF 交给无线网络优化中心存档 |
| 57 | 扫描件/营业厅补换卡登记表（2026年8月）.jpg | jpg | 老城区解放路营业厅营业员金晨曦 8 月手工登记的补换卡业务表，月底扫描后报实名制稽核组，含客户身份证号 |
| 58 | 政企专线/政企互联网专线客户清单（含托收账号）.xlsx | xlsx | 政企事业部商务助理邓秋月 9 月整理、事业部总经理范志伟修改的互联网专线客户清单，托收银行账号放在隐藏列 |
| 59 | 政企专线/政企互联网专线开通审批单-北枢云-202608.docm | docm | 政企事业部大客户经理戚丽娜 8 月为北枢云 10G 互联网专线发起的开通审批单（带宏模板），运维填写栏里写了客户自助门户初始口令 |
| 60 | 政企事业部/专线开通/北枢云二期专线开通资料（加密）.zip | zip | 政企事业部共享盘上的专线开通资料加密包，内含客户对接人证件号与 BGP MD5 口令 |
| 61 | 故障报告/2026-07-14城域网DNS递归解析异常故障处理报告.docx | docx | 网络运维中心 DNS 工程师魏一鸣 7 月 16 日提交的城域网 DNS 随机前缀攻击故障报告，附录列出了全部递归服务器地址与管理账号 |
| 62 | 数据分析/9月异常话务与信令关联分析.ipynb | ipynb | 信令分析员葛天宇为涉诈号卡专项做的 Jupyter 分析笔记本，同时连接信令库和计费库，口令写在代码单元里 |
| 63 | 无线网络优化中心/2026年9月基站退服统计（宏）.xlsm | xlsm | 无线网络优化中心基站代维管理邢立 10 月初统计的 9 月 5G 基站退服明细，宏用于计算代维超时考核 |
| 64 | 无线网络优化中心/高新区5G基站工参表.tsv | tsv | 无线优化工程师卓雅 10 月为规划院从 OMC 导出的高新区 5G 基站工参，文件头记了导出用的 OMC 共用账号 |
| 65 | 日志/freeradius/radius.log | log | AAA 主用服务器割接前一晚的 FreeRADIUS 日志，曹文博为排查拨测失败临时开了调试，把拨测口令和后端库口令记进了日志 |
| 66 | 日志/hallapp-nginx/access.log | log | 9 月 25 日 iPhone 新机上市当天早高峰，掌上营业厅后端 Nginx 的访问日志，运营同事用调试页时把管理员 JWT 放进了 access_token 查询参数 |
| 67 | 日志/sigmon/sig-collector.log | log | 信令监测系统采集进程 8 月 9 日护网期间的运行日志，启动时把 ClickHouse 连接串连同口令打印出来 |
| 68 | 日志/smgw/smpp-server.log | log | 短信网关 SMPP 服务 9 月 21 日的运行日志（Windows 版网关，UTF-16），一次调试级别绑定记录写出了 SP 口令 |
| 69 | 日志/syslog/CL-GX-BRAS-01-20261017.log | log | 日志服务器收到的高新区 BRAS 割接当晚 syslog，命令审计记录把切换 RADIUS 组时输入的共享密钥原样记了下来 |
| 70 | 核心网/chfdec/chfdec.c | c | 核心网组卢俊杰写的 5GC CHF 离线话单解码 C 程序，话单 SFTP 拉取账号口令写在宏定义里 |
| 71 | 档案/2018年BOSS计费系统割接验收资料移交清单.doc | doc | 宋嘉豪 2026 年清理计费库账号时从档案室调出的 2018 年 BOSS 计费割接验收移交清单（Word 97），2023 年改口令后有人直接在这份清单上改了账号栏，所列 bill_app 口令就是生产现用口令 |
| 72 | 汇报材料/2026年上半年网络运行质量分析.pptx | pptx | 网络运维中心主任杜国梁 7 月在分公司半年经营分析会上的网络质量汇报，演讲者备注和一页隐藏幻灯片里写了 OMC、网络设备应急账号和 5GC 网元管理员口令 |
| 73 | 汇报材料/5G核心网UPF下沉高新区IDC方案（评审稿）.pptx | pptx | 核心网维护工程师卢俊杰 6 月为 5G 专网 UPF 下沉高新区 IDC 准备的方案评审幻灯片，含网元 OAM 地址规划 |
| 74 | 短信网关/smppnotify/main.go | go | IT 支撑中心谭思远写的营业通知短信 SMPP 客户端（Go），网关 SP 账号默认口令写成了常量 |
| 75 | 短信网关/sms-notify/.env | env | 营业厅受理成功后给用户下发通知短信的 sms-notify 服务，谭思远构建镜像时漏写 .dockerignore，.env 里的 SMGW 账号口令、阿里云备用短信通道 AccessKey 和 Redis 口令都进了镜像层 |
| 76 | 短信网关/行业短信SP账号开通清单（2026年第三季度）.pdf | pdf | IT 支撑中心短信网关工程师谭思远 9 月底导出的三季度新增 SP 账号开通清单，四个 SMPP 账号使用同一个初始口令 |
| 77 | 综合部/内网门户/反诈宣传月活动通知.html | html | 简宁为 11 月反电信网络诈骗宣传月做的内网门户通知页被另存到本地，页面底部那张 1×1 外链图片用来统计员工打开率 |
| 78 | 综合部/沧澜分公司员工通讯录（2026年10月）.xlsx | xlsx | 综合部人力资源专员简宁 10 月更新并群发到全员邮件组的分公司员工通讯录，末行超链接指向综合部共享盘的员工照片目录 |
| 79 | 网络安全/2025年度BOSS与AAA系统等保测评报告（摘要）.pdf | pdf | 网络安全部合规专员祁梦瑶 1 月根据恒睿信安正式报告整理的 BOSS 与 AAA 系统等保测评摘要，高风险项列出了具体主机 |
| 80 | 网络安全/2026年护网行动防守方案（加密）.docx | docx | 网络安全部部长鲁海涛 7 月底下发的护网行动防守方案，整份文档按要求加了打开口令，内含防守组全体成员手机号与外部驻场人员联系方式 |
| 81 | 网络安全/口令库/网络安全部运维口令库.kdbx | kdbx | 护网复盘后按整改要求建立的网络安全部 KeePass 库，放在 fs01 共享盘，录入了域管理员、堡垒机、5GC 网元 OAM 和 TACACS+ 共享密钥 |
| 82 | 网络安全/审计日志/tacacs-acct-20261017.log.xz | xz | 割接当晚的 TACACS+ 命令审计日志归档（xz），一条配置命令把 SNMP 读写团体名记了下来 |
| 83 | 网络拓扑/5GC网元组网与接口示意.drawio | drawio | 核心网组卢俊杰为 UPF 下沉评审画的 5GC 控制面与用户面组网示意（draw.io 两页），OAM 节点属性里写了网元管理员口令 |
| 84 | 网络拓扑/沧澜城域网核心汇聚层拓扑（2026-10割接后）.vsdx | vsdx | 网络运维中心传输与 IP 工程师苏婉清 10 月割接后更新的城域网核心汇聚层 Visio 拓扑，出口路由器形状数据带 SNMP 写团体名 |
| 85 | 网络设备/IDC出口/CL-IDC-FW01_full-config.conf | netdev | 关志强 7 月底护网资产收敛、改策略之前给 IDC 出口防火墙做的全量备份，里面有到北枢云机房的 IPsec 预共享密钥和读 AD 的 LDAP 绑定账号口令 |
| 86 | 网络设备/城域网出口/CL-CR-01_running-config.cfg | netdev | IP 承载网工程师苏婉清割接后备份的城域网出口路由器配置，含 BGP 对等 MD5 口令、TACACS 密钥与 SNMP 团体名 |
| 87 | 网络设备/宽带接入/CL-GX-BRAS-01_display-current.cfg | netdev | 宽带接入组程子昂 10 月 17 日割接完成后导出的 BRAS 配置，新 RADIUS 模板的共享密钥以 simple 方式明文保存 |
| 88 | 网络设备/宽带接入/CL-GX-OLT-03_current-config.cfg | netdev | 割接前一晚备份的高新区 OLT 配置，root 仍是出厂口令（已加密存储），Telnet 未关闭 |
| 89 | 网络设备/汇聚层/CL-GX-AGG-SW01.cfg | netdev | 10 月 17 日割接前苏婉清在高新区汇聚交换机上 display current 存下来的 Comware 配置，netops 是 simple 明文口令，HWTACACS key 也没加密 |
| 90 | 网络运维中心/2026年10月网管中心值班表.et | et | 网管中心值班长冯雅琴用 WPS 表格排的 10 月值班表，17 日割接夜标注了总指挥，表尾附 OMC 告警接收手机号 |
| 91 | 网络运维中心/DNS递归集群部署与RRL配置说明.md | md | DNS 工程师魏一鸣在故障整改后更新、放在运维 Git 仓库里的递归集群说明（Markdown），贴了 rndc 共享密钥和登录口令 |
| 92 | 网络运维中心/OMC告警处理值班日志（2026年10月上旬）.log | log | 网管值班系统导出的 10 月 1—10 日 OMC 告警处理日志（ANSI），国庆保障期间值班员核对 SNMP 团体名、解锁被锁的 omcadmin 公共账号都记在里面 |
| 93 | 网络运维中心/dns-tools/zone_audit.rb | rb | DNS 工程师魏一鸣为故障整改写的权威区周审计 Ruby 脚本，AXFR 用的 TSIG 密钥与服务器登录口令都写在常量里 |
| 94 | 网络运维中心/值班台/omc_autologin.vbs | vbs | 潘振宇放在值班台开机启动目录的 VBS（ANSI 编码），开机后自动拉起 OMC 客户端并用 SendKeys 敲入 omcadmin 公共账号口令 |
| 95 | 网络运维中心/厂家交付/澄峰OMC-R23C10补丁交付包.rar | rar | 澄峰网络 6 月交付的 OMC R23C10SPC200 补丁（RAR 存储方式），加载说明给出维保账号 cf_maint 的口令，还要求用 postgres 出厂口令升级 OMC 性能库 |
| 96 | 网络运维中心/网管中心交接班记录（2026-10-17割接夜）.txt | txt | 网管中心值班长冯雅琴 10 月 17 日割接夜下班前写的交接班记录（记事本 ANSI），遗留问题里写了设备应急账号口令 |
| 97 | 网络运维中心/运维终端hosts/hosts | noext | DNS 故障当晚网管中心运维终端临时启用、后来一直没删的 hosts 文件，列出了全部支撑系统与设备管理地址 |
| 98 | 营业厅/客户入网服务协议（扫描件-高新区信通路营业厅）.pdf | pdf | 高新区信通路营业厅营业员阮佳怡 9 月 14 日用高拍仪扫描上传的客户入网协议两页，含客户证件号和紧急联系人电话 |
| 99 | 营业厅/营业厅受理终端系统镜像安装指引（2026版）.pdf | pdf | IT 支撑中心桌面运维彭晓峰 3 月编写的营业厅受理终端镜像安装指引，Launch 链接直接运行共享目录里的部署脚本，正文写了镜像内置本地管理员口令 |
| 100 | 营业厅App/android/app/src/main/java/com/jiuyu/hall/config/ApiConfig.kt | kt | 掌上营业厅安卓 6.3.0 的 Kotlin 常量文件，营业厅样机演示用的 Test#Hall01 账号和照片中转用的华为云 OBS 密钥被一起编进了应用市场正式包 |
| 101 | 营业厅App/h5/src/api/hallApi.ts | ts | 掌上营业厅 H5 前端的接口封装，开发构建用的运营后台管理员令牌写成了常量并被打进生产包 |
| 102 | 营业厅App/hallapp-server/config/appsettings.json | json | 掌上营业厅 6.3 版后端发版前，陆欣妍把本机联调用的 appsettings.json 原样推到 GitLab release 分支：App 库口令、CRM ESB 口令、JWT 签名密钥和头像桶的腾讯云密钥全在里面 |
| 103 | 营业厅App/ios/JyHall-Config.plist | plist | 掌上营业厅 iOS 6.3.0 的 Release 配置沿用了 TestFlight 内测包，内测营业员账号 test_hall01 及口令随 App Store 上架包一起发布 |
| 104 | 营业厅App/客户端缓存/jyhall_cache.db | sqlite | 营业厅样机 Pad 上导出的掌上营业厅本地 SQLite 缓存，代客办理后留下了客户号码、证件号和登录令牌 |
| 105 | 营业厅App/掌上营业厅App后端部署手册.adoc | adoc | 陆欣妍为掌上营业厅 App 后端交接给运维写的 AsciiDoc 部署手册，配置一节把带 App 库口令的 appsettings 片段整段贴了进去 |
| 106 | 营业厅App/接口调试/掌上营业厅运营后台.postman_collection.json | postman | 掌上营业厅运营后台的 Postman 集合，集合认证里保存了管理员令牌，变量里有运营账号口令 |
| 107 | 营业厅终端/HallIdReader/RnvClient.cs | cs | 营业厅受理终端二代证读卡与实名核验的 C# 组件，泄露事件后更换的营业厅渠道 appSecret 又被写成了内置默认值 |
| 108 | 营业厅终端/软件分发/二代证读卡器驱动升级包V4.1.zip | zip | 营业厅终端二代证读卡器驱动升级包（三层嵌套 zip），最内层脚本映射共享时写了终端本地管理员口令 |
| 109 | 营业厅终端/软件分发/终端证书批量导入说明.txt | zip | 彭晓峰给各营业厅发终端证书导入脚本时，邮件网关拦截 zip，于是把包改名成 .txt 发出；里面的 PowerShell 写着 PFX 导入口令 |
| 110 | 营业厅终端/镜像脚本/hall_autologon.reg | reg | 营业厅终端镜像里的注册表导入文件，让样机开机自动登录本地管理员账号 |
| 111 | 营业厅终端/镜像脚本/hall_init.bat | bat | 营业厅终端镜像内置的开机初始化批处理（ANSI 编码），共享服务账号与本地管理员口令都以明文写在变量里 |
| 112 | 营业厅终端管理/tms-portal/web.config | xml | 营业厅终端管理门户报错时，彭晓峰把整个 IIS 站点目录压缩发给厂家排查，web.config 里的 TMSDB 连接串连同 tms_sa 口令一起出去了 |
| 113 | 计费/2026年9月语音话单抽样（稽核用）.csv | csv | 计费数据库管理员宋嘉豪为季度计费稽核从话单库抽取的 9 月 12 日语音详单 600 条（GBK），含主被叫号码与小区 |
| 114 | 计费/cdr-etl/etl.toml | toml | 5G 话单 ETL 程序的 TOML 配置，从 CHF 拉取话单的 SFTP 口令和计费库连接串都写在里面 |
| 115 | 证书/ca/九域通信内部根CA.cer | cer | 这张内部根证书转成 DER 后发给各营业厅，二代证读卡器管理程序和高拍仪固件只能导入二进制 .cer |
| 116 | 证书/ca/九域通信内部根CA.crt | crt | 网络安全部 3 月用离线机签发的 Jiuyu Telecom Canglan Internal Root CA，营业厅终端镜像和 SSL VPN 客户端安装包都预置了这张根证书（PEM） |
| 117 | 证书/rnv/rnv-tomcat.jks | jks | 翰云软件部署实名制核验平台时用 keytool 生成的 rnv-tomcat.jks，验收后再没动过，口令还是 keytool 默认的 changeit |
| 118 | 证书/rnv/server.xml | xml | 实名制核验平台 8443 连接器的 Tomcat 配置，keystorePass 属性明写着 rnv-tomcat.jks 的口令，conf 目录对翰云驻场账号可读 |
| 119 | 证书/selfcare/selfcare.der | der | 政企自助门户 selfcare 站点的 HTTPS 证书（DER），政企事业部发给北枢云等专线客户，让对方在出口代理上把门户加入白名单 |
| 120 | 证书/sslvpn/sslvpn-fullchain.pem | pem | 护网前 CL-SSLVPN 网关证书到期，关志强续签后把 vpn 服务器证书和内部根 CA 拼成 fullchain，供厂家远程接入客户端校验网关身份 |
| 121 | 证书/sslvpn/sslvpn-gateway.key | key_pem | 续签时一并从 CL-SSLVPN 导出的 vpn.jiuyu-telecom.example 私钥，明文 RSA PEM 没有口令，就躺在 fullchain 旁边 |
| 122 | 证书/sslvpn/sslvpn-gateway.p12 | p12 | 关志强为 CL-SSLVPN 万一换机准备的 PKCS#12 包，服务器证书、私钥和根 CA 打在一起，导入口令另记在证书目录的登记文本里 |
| 123 | 证书/tms/tms-portal-iis.pfx | pfx | 营业厅终端管理门户 tms 站点的 IIS 证书 PFX，供各营业厅终端批量导入：叶子证书和私钥加密，CA 证书没加密，打开口令写在分发脚本里 |
| 124 | 证书/证书导入口令登记（网络安全部）.txt | txt | 关志强 7 月底续签 SSL VPN 和终端门户证书后随手记的导入口令，和 p12、pfx 文件放在同一个目录 |
| 125 | 财务/2025年度网络设备与支撑系统采购付款明细.xls | xls | 上级公司审计组进场核查 2025 年网络投资，财务主管储建平按审计清单从财务系统筛出澄峰网络、翰云软件、远拓工程三家共 36 笔合同付款，另存为 Excel 97 格式交给审计组 |
| 126 | 运维密钥/noc-laptop/id_ed25519 | key_openssh | 苏婉清笔记本 noc-laptop 上经堡垒机跳转城域网设备用的 ed25519 私钥，生成时一路回车没设 passphrase |
| 127 | 运维密钥/noc-laptop/id_ed25519.pub | ssh_pub | 苏婉清那把 ed25519 私钥的公钥，注释是 su.wanqing@bastion 主机名，她曾把它贴进运维群请韩旭加到 OMC 服务器上 |
| 128 | 运维密钥/noc-laptop/known_hosts | known_hosts | 苏婉清笔记本的 known_hosts，堡垒机、AAA 和信令监测主机名都已哈希，但 10.131 与 172.22 两个已知网段几分钟就能枚举还原 |
| 129 | 运维密钥/noc-laptop/ssh_config | ssh_config | 苏婉清在 noc-laptop 上为割接夜排障整理的 ~/.ssh/config，aaa01、sigmon、dns01 都设了 ProxyJump 经运维堡垒机，sigmon 还开了本地端口转发 |
| 130 | 运维密钥/omc-server/authorized_keys | authorized_keys | OMC 服务器 root 的 authorized_keys：苏婉清的公钥限定只能从堡垒机来，邵启明 2025 年留下的维保公钥没有 from 限制，护网清理时被漏掉 |
| 131 | 运维密钥/厂家/chengfeng-shaoqm.ppk | ppk | 澄峰网络邵启明为远程处理 OMC 告警，把自己没加口令的 RSA 2048 PuTTY 私钥用邮件发给潘振宇，请网管中心代为部署公钥 |
| 132 | 运维手册/BRAS与OLT日常巡检手册.rst | rst | 宽带接入组程子昂整理的 BRAS 与 OLT 巡检手册（Sphinx 源文件），登录一节写了应急账号与 super 口令 |
| 133 | 远程运维/FinalShell/conn/短信网关smgw01.json | finalshell | 谭思远笔记本 FinalShell 里存的 smgw01 root 连接，SP 投诉短信延迟时他直接用它登录网关排查，没走运维堡垒机 |
| 134 | 远程运维/MobaXterm/沧澜分公司网管会话.mxtsessions | mobaxterm | 潘振宇交接给新值班员时导出的 MobaXterm 书签，一个文件夹里有堡垒机 SSH、OMC 服务器 RDP、OLT-03 Telnet 和 TACACS 服务器 SSH |
| 135 | 远程运维/Navicat/AAA与ITSM数据库连接.ncx | ncx | 韩旭 4 月接手 AAA 时从曹文博电脑上导出的 Navicat 连接，radius 生产库经堡垒机 SSH 隧道连接，itsmdb 直连，三套口令全在 ncx 里 |
| 136 | 远程运维/RDP/营业厅终端管理服务器.rdp | rdp | ITSM 管理员彭晓峰兼管营业厅终端，保存了口令的营业厅终端管理服务器远程桌面连接，经 RD 网关访问 |
| 137 | 远程运维/SecureCRT/Sessions/CL-GX-BRAS-01.ini | securecrt | 程子昂 SecureCRT 里给高新区 BRAS 建的应急会话，TACACS 挂掉时用本地 netops 登录，口令按 Password V2 格式保存在会话文件里 |
| 138 | 远程运维/VPN/澄峰网络远程技术支持.ovpn | ovpn | 护网结束后网络安全部给澄峰网络邵启明重新开通远程维保 VPN 时发出的 .ovpn，为了对方双击即连，把账号 cf_shaoqm 和统一初始口令直接内联进 auth-user-pass 段 |
| 139 | 远程运维/WireGuard/IDC到灾备机房.conf | wireguard | IDC 事业部每晚把高新区机房的话单与网元配置备份同步到临港灾备点，备份机这份 wg0.conf 带着本端私钥和对端预共享密钥，AllowedIPs 还放开了整个 IT 支撑网 |
| 140 | 远程运维/Xshell/5GC网元OAM-nfadmin.xsh | xsh | 卢俊杰 Xshell 会话目录里那条直连 5GC 网元 OAM 的会话，UPF 升级夜他存了 nfadmin 口令图省事，口令以 Xshell 自带加密保存 |
| 141 | 远程运维/厂家远程技术支持接入说明（网页存档）.mht | mht | 澄峰网络工程师接入前从分公司门户另存的 MHT 单文件网页，讲 SSL VPN 拨入、堡垒机工单授权和 5GC 割接窗口，顺带写出了开通短信里的统一初始口令 |
| 142 | 邮件/客户服务中心/【通报】10月实名制稽核违规情况.eml | eml | 实名制稽核专员群发的 HTML 违规通报，点名营业员工号，嵌有外链跟踪像素，还写出了营业厅终端初始口令 |
| 143 | 邮件/政企事业部/Re 北枢云二期专线开通资料（口令）.eml | eml | 戚丽娜在同一邮件线程里补发 zip 口令：口令和附件进了严卓同一个收件箱，抄送里还多了北枢云 noc 公共邮箱，等于发给了对方整个运维组 |
| 144 | 邮件/政企事业部/北枢云二期专线开通资料（附件加密）.eml | eml | 政企大客户经理给北枢云发送的专线开通资料邮件，附件是加密 zip，内有客户对接人证件信息 |
| 145 | 邮件/无线网络优化中心/远拓工程三季度基站代维费结算确认.msg | msg | 邢立把远拓工程单志国发来的三季度基站与光缆代维费结算邮件另存成 .msg，附在付款审批单后面，正文写着远拓的开户行账号和信用代码 |
| 146 | 邮件/网络安全部/2026-08-28 护网复盘整改：运维口令统一入库.eml | eml | 网络安全部部长在护网复盘后群发的口令入库整改通知，正文直接写了口令库的打开口令和共享路径 |
| 147 | 邮件/网络运维中心/Fw OMC远程维保账号延期及5GC升级窗口申请.eml | eml | 潘振宇把澄峰网络邵启明的来信原样作为 message/rfc822 附件转给杜国梁审批，内层信里邵启明顺手写了 VPN 口令和借用的 omcadmin 口令 |
| 148 | 邮件/网络运维中心/网管值班周报（第42周）.eml | eml | BRAS 割接那一周冯雅琴用 Foxmail 发给杜国梁的值班周报（GBK），附件摘录了 OLT 光功率告警和 5GC 值守登录 nfadmin 的记录 |
