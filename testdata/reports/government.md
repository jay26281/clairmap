# 政府行业测试数据报告：临澜市政务服务和数据管理局（修复后最终版）

- 单位：临澜市政务服务和数据管理局（临澜数管局），主域名 `linlan-data.example`，内网 10.61.0.0/16
- 生成脚本：`testdata/generators/government.py`，模块在 `testdata/generators/government/`（15 个模块 + profile / plan / common / pkiobj）
- 语料：`testdata/corpus/government/`（146 个文件 + `manifest.json`，只由脚本生成）
- 结论：`accept.py` 全部 8 项通过，末行 `RESULT government: ALL PASS`；复核阶段 14 条 findings（blocker 1、major 7、minor 6）全部修复，无"不改"项；风险标签机器错标清零。详见第 6、7 节。

## 1. 规模与分布

- 文件 146 个，体积 2.81 MB（validate 口径 2877.6 KB），埋设值 939 个，22 种实体类型每种 ≥ 3 个。
- 按目录：代码 16、运维 14、证书 14、配置 13、截图 9、归档 9、邮件 7、开发 7、网络 6、数据共享 5、热线 5、日志 5、其他 5、公文 4、
  数据开放 3、汇报 3、制度 2、等保 2、交接 2、会议纪要 2、政务服务 2、扫描件 2，其余各 1。
- 按格式（README 第 2 节下限对照）：

| 类别 | 实际 | 下限 |
|---|---|---|
| docx / docm | 7（6 + 1），正文主文本 ≥ 1500 汉字（1923 / 1624 / 1575 / 1572 / 1559 / 1552 / 1545） | 6 |
| xlsx / xlsm | 7（6 + 1）；办件导出 723 行（≥ 500 行大表格），工单导出 422 行，其余主表 35 至 40 行 | 6，其中 1 个 ≥ 500 行，主表 ≥ 30 行 |
| pptx / pptm | 3（2 + 1），另有 odp 1 | 3 |
| pdf | 6（含扫描件 1、AES-128 加密 1） | 5 |
| 图片 | 11（png 4、jpg 3、tif、gif、bmp、webp 各 1，另有 2 张扫描件在其中） | 10 |
| 结构化配置（json/yaml/toml/xml/ini/properties/env/conf） | 12，另有 plist、cfg 各 1 | 12 |
| 日志 | 5（310、305、303、288、244 行） | 5，每个 ≥ 200 行 |
| 源代码与脚本 | 16，涉及 java、py、ts、go、c、cs、php、rb、rs、kt、vue、sql、sh、ps1、bat、vbs 共 16 种语言 | 10，≥ 6 种语言 |
| 邮件 | 7（eml 5、msg 2） | 6 |
| 压缩包 | 9（zip 3、7z、rar、tgz、bz2、xz、tar 各 1） | 8 |
| 网络设备配置 | 5（华为 VRP、FortiGate、H3C Comware 7 与 5、Cisco IOS） | 4，≥ 3 种厂商 |
| 运维连接配置 | 6（rdp、ovpn、WireGuard、ssh_config、tnsnames、odbc.ini） | 6 |
| 密钥与证书 | 14 | 8 |
| 开发工具导出 | 7（har、Postman、OpenAPI、ipynb、tf、tfvars、tfstate） | 5 |
| 远程工具会话 | 5（Xshell、SecureCRT、MobaXterm、FinalShell、Navicat） | 5 |

### 埋设值按实体类型

person 132、credential 131、ip 124、account 105、phone 98、access_key 62、url 46、organization 35、host 32、email 26、id_card 23、
password_hash 22、cidr 18、connection_string 17、business_system 13、domain 13、department 11、certificate 8、uscc 7、bank_card 6、
private_key 6、mac 4。合计 939。

### 7 种风险覆盖的文件数（全部 ≥ 4）

plaintext_credential 107、password_reuse 51、privileged_account_exposure 34、sensitive_hidden_content 19、default_or_weak_password 16、
bulk_pii_exposure 12、external_reference_honeytoken 10。另有 19 个文件 risks 为空（不含风险的评测误报反例）。

### 28 个特征代码覆盖的文件数（全部 ≥ 1）

attachment 5、comment 15、doc_properties 31、embedded_image_ocr 4、extension_mismatch 1、external_image 3、external_template 1、
gbk_filename 1、hidden_column 3、hidden_row 1、hidden_sheet 5、hidden_slide 3、hidden_text 5、image_only_pdf 1、key_path_config 10、
large_table 2、macro_flag 3、merged_cells 17、multi_row_header 2、nested_archive 1、non_utf8_encoding 9、password_required 8、
pdf_launch_action 1、pdf_uri_action 2、revision 3、speaker_notes 4、unc_path 5、very_hidden_sheet 1。

### 口令复用组（跨文件出现的明文值）

| 口令 / 值 | 文件数 | 格式 |
|---|---|---|
| 共享平台 Oracle 应用账号 sjgx_app（复用组 A）Sjgx@Ora2026! | 8 | docm、eml、log、ora、png、sh、xlsx、yml |
| 统一身份认证新账号初始口令（D）Linlan@2026!（12 位，首次登录强制修改） | 5 | csv、doc、eml、log、ps1 |
| 人社局生产 appKey LLGXRSJ1015337B73E0 | 5 | eml、json、log、pdf、xlsx |
| 政务云虚拟机模板 root（C）YunPing@2026# | 5 | 7z、eml、md、tfvars、xlsm |
| 运维共享 VPN 账号 ops_shared（B）Llsj#Vpn0618 | 4 | kdbx、ovpn、txt、xlsx |
| 热线库 sa 口令 Sa#Hotline2026 | 4 | bmp、cs、ini、xlsx |
| SNMP 只读团体字 Llsj-RO-2026 | 4 | cfg、conf、png、vsdx |
| 共享平台库 JDBC 串 jdbc:oracle:thin:@10.61.30.31:1521/SJGX | 4 | eml、java、log、yml |
| 12345 坐席系统统一初始口令 Hotline@2026 | 2 | et、xz |
| 联调测试密钥 LLGXTESTA6855AB8BB9E / wkZfDsBM…（rst 与纪要批注同一对） | 2 + 2 | docx、rst |

其余 2 文件级复用（Cms#Site2026、Od#Pg2026x、Zwfw#Db2026m、Dzzz@Pg2026、Bastion@Llsj26、Vpn@2026、加密容器口令 msg/txt 等）
均由 `mark_password_reuse()` 按真实复用补标，与计划逐文件比对一致。

### 编码与换行

- GBK / GB18030 文本 6 个：来电明细 csv、映射共享盘 bat、热线巡检 vbs、坐席客户端 ini、口令通知 txt（GB18030）、机房值班交接 txt。
- UTF-16LE 3 个：rdp、Xshell 会话、自助终端 reg。
- 文本类 CRLF 13 个。
- 入口脚本 `_encoding_stats` 的 GBK 判定包含二进制证书与密钥库（cer、der、p12、pfx、jks），上面是剔除后的真实数字。

### 加密文件与口令

8 个加密文件：docx（ECMA-376）、pdf（AES-128）、zip（ZipCrypto）、p12、pfx、PKCS#8 加密私钥、jks、kdbx。
口令都写在另一个文件里（口令通知 msg、口令通知 txt、运维群聊截图），作为 credential 埋设，note 写"用于打开 <路径>"，共 12 条。
known_hosts 的两条哈希主机在 note 里写了"明文为 <主机名>"。

### 全局业务真值（修复阶段引入，profile.py `TRUTH`）

部门数 46、区县 7、目录 1,286、接口 412、1—5 月调用 2,317 万次（月均约 463 万）、政务云 2021 一期 / 2024 二期承载 46 部门 213 系统、
12345 三层口径（来电总量 → 登记受理 → 派单）：8 月 18.6 万个 / 9.1 万件 / 4.2 万件，9 月 92,517 件，10 月 19.4 万个 / 96,284 件。
纪要、请示、汇报 pptx、月报、运维手册、共享目录清单全部引用同一组数字。

## 2. 命令输出摘要（最终代码状态，日志在 `WS\tmp\accept\government\`）

1. `python testdata/generators/government.py`：退出码 0，末行 `文件 146 个，埋设值 939 个，22 种实体类型，体积 2.81 MB`。
2. `python -m fmtkit.validate ../corpus/government --strict`：退出码 0，汇总行
   `汇总：文件 146 个（2877.6 KB），埋设值 939 个：已核验 939（其中依据 ocr_text 82）；错误 0，警告 0。通过`。
   与基线 `baseline/validate-government.txt` 对比：基线错误 23 个（全是 risk 类错标）→ 现在 0。
3. 确定性：`PYTHONHASHSEED=1` 与 `PYTHONHASHSEED=2` 各生成一次，`scripts/hash_corpus.py` 比较 147 个文件（146 语料 + manifest）sha256，
   `共 147 个文件，不一致 0 个。两次生成一致`。
4. `winpath_check`：`路径检查：文件与目录 226 个，压缩包成员 27 个，问题 0 个。通过`。
5. `coverage --markdown` 本行业一行：`| government | 146 | 939 | 6 | 2667.3 | 100 | 7 |`（覆盖条目 100、风险类型 7，
   "支持但未覆盖"无；ir.md 结构触发表无 0 行；7 种风险 107/51/34/19/16/12/10 全部非 0）。
6. `windows_check` 原样运行与 ⑥b 包装运行的两张汇总表、`check_findings` 输出见第 7 节"验收结果"。

## 3. 抽查记录（验收第 9 项，修复阶段复核，共 20 余个文件）

| 类别 | 文件 | 看到的内容与结论 |
|---|---|---|
| docx | 公文/加密_关于2026年度政务云资源扩容采购预算的请示.docx（口令 Ysqs#2026Q4 解开） | 正文主文本 1572 汉字；采购清单、测算依据、需求测算过程、进度与考核、三期衔接；附件 1 专家劳务费、附件 2 对账接口密钥；无占位文字 |
| docm | 交接/政务数据共享交换平台运维手册_v3.2.docm | 主文本 1575 汉字；部署环境表、账号轮换（2026-09-26 更换 / 12-26 下次）、巡检表、故障处置、变更预案、宏说明；宏源码只读账号 sjgx_ro |
| docx | 会议纪要、数据开放审批表、网站群交接文档、等保整改方案、21号文 | 主文本 1552 / 1545 / 1559 / 1624 / 1923 汉字；章节编号连续（交接文档六至十一节）；审批表只有一个"五、审核意见" |
| xlsx | 政务服务/一网通办_群众办件信息导出_20261031.xlsx | 重建 XML 行统计：高龄津贴申请人 80—95 岁、出生医学证明 20—40、毕业生补贴 22—28、学籍证明 16—22、养老金领取 60—85；汇总"本次导出办件明细条数 720"并注明与季度统计口径不同 |
| xlsx | 热线/12345热线工单导出_2026年10月.xlsx | 420 行全部有诉求类别/内容/承办单位/状态；满意度仅在"已办结（已回访）"行；编号按受理时间排序并断号 |
| xlsx | 资产台账、VPN账号分配表 | 台账 planted 行号与表格对位（B4/B6/B9/B17，隐藏列 K4/K9，补登记 K6/K7/K13/K17）；VPN 表与截图逐列一致 |
| pdf | 热线月报、API 接入指南、等保测评报告、加密凭证清单、季度统计 | 月报"接听群众来电 19.4 万个，登记受理群众诉求 96,284 件"；指南第 2 页为返回码说明与版本记录表；等保报告"共 2 份"；凭证清单第二页"使用与保管要求"六条；季度统计负责人列无占位（"联络员调整中"0 次） |
| 图片 | 截图/VPN账号分配表_截图.jpg（Read 打开） | Excel 风格截图，列序 A 序号/B 使用人/C 所属单位/D VPN账号/E 初始口令/F 手机号/G 到期日，四行口令与源表逐一相同（Vpn@2026、KmJ-uqP3rkUh、MraF!XR!l9ls、Vpn@2029），到期日 2026-12-31 |
| 图片 | 截图/运维群聊天记录_共享平台数据库口令.png（Read 打开） | 群聊 2026-10-15 21:03—21:10，贾晓峰与方振东核对 10.61.30.31、sjgx_app 口令 Sjgx@Ora2026!、质检名单解压密码 Rx2026#Zjmd，与网关日志故障时段、口令通知一致 |
| 图片 | 扫描件/12345热线工单处理单_签批扫描件.jpg、坐席排班表_截图.tif（OCR） | 处理单编号 HL202610150077 / 冯刚军 / 18594388992 同一分钟在来电 CSV 中为同一行（同一工单数据源）；tif 的 Z106—Z109 姓名手机号与排班 et 完全同源 |
| 邮件 | 关于开通委办局接口调用权限的通知.eml、转发_共享平台数据库账号交接.eml | 前者三个称谓对应三个收件人（人社/医保/市监），X-Mailer: LinMail XT 5.2（临澜政务邮件）；后者真实 Received 链与转发嵌套 |
| 配置 | 配置/cms/nginx.conf、配置/sjgx-gateway/application.yml | nginx 头注释为 proxy-www01 站点配置（与交接文档一致）；yml 数据源指向 10.61.30.31 / sjgx_app / Sjgx@Ora2026!，与台账 K4、日志同一口令 |
| 日志 | 统一身份认证_auth、12345热线_CTI | auth：每账号固定办公网段 IP、MFA 按账号固定、无同秒登录，RESET_PASSWORD 40 条在第 269—308 行（与 planted 一致）；CTI：工单号 HL202610150xxx、坐席 seat101/Z101 与 CSV、et 同一套 |
| 文本/网络/数据 | 接口规范说明.rst、tnsnames.ora、接口调用日统计.tsv、LL-FW-01_fortigate.conf、LL-RTR-EXT-01_ios.cfg、局长办公会汇报.pptx | rst 环境表两行网关地址齐全、curl 示例目录编码 LLGX-ZRZYJ-010 与目录清单同源；tnsnames SJGX=.31 / STANDBY=.33 / GWDB=.32 与台账一致；tsv 接口编码全部来自目录 34 个编码、状态码与失败率联动（429 行失败率 12%）；设备配置 planted 值与文件逐字节对应；pptx 数字与 TRUTH 一致，旧矛盾数字（26 部门/312 目录/1,860 万/118 系统/9.2 万）0 次出现 |

占位词全语料扫描与跨行业比对在创建轮已完成；修复阶段重点复核了 findings 涉及文件，未发现新增占位文字或重复段落。

## 4. 创建轮完成的内容（保持不变，摘要）

- 15 个模块 + profile / plan / common / pkiobj 共 146 个文件；证书与私钥全部取自 `pkiobj`（固定种子、模块内缓存）；五份日志与值班记录、
  群聊截图事件互相印证；源代码 16 种语言与配置互相对应（同一 Kafka / Redis 口令、同一网关 appKey）。
- 详见上一版报告（git 无历史，创建轮的模块清单与关键设计此节为摘要，完整描述见上一轮交付说明）。

## 5. 绕开的工具包行为（未改 testdata/tools）

1. `write_fortigate` 的子网一律写成"地址 掩码"，不出现 CIDR 写法。绕开：不登记该 cidr。
2. `known_hosts(..., hashed=True)` 会把所有条目都哈希，没有混合写法。绕开：分别生成哈希版与明文版（`marker="none"`）后拼接字节。
3. `make_drawio` 的节点属性名不能含空格（抛 `ValueError`）。绕开：属性名改为 `DBA账号` 之类。
4. **`write_navicat_ncx` 的 `SettingsSavePath` 固定写死默认 Windows 用户名 `lcbnk`（澜川银行缩写，跨行业默认值残留）**。
   最小复现：`write_navicat_ncx(...)` 输出的 XML 中 `SettingsSavePath="C:\Users\lcbnk\Documents\Navicat\..."`，无参数可改。
   绕开（g_netops.py）：生成后 `art.data = art.data.replace(b"lcbnk", b"fangzd")` 改为本单位人员账号。建议工具包增加
   `settings_user` 参数或把该路径改为可配置。finance-bank / healthcare 的同类文件同样出现该默认值，属共性问题，由总控统一处理。

## 6. 修复记录（复核 findings 14 条全部已修，无"不改"项）

| id | severity | 处理 | 改了什么（脚本文件与函数） | 怎么验证的 |
|---|---|---|---|---|
| government-01 | blocker | 已修 | `g_netops.py` `n02_fw_forti`（psksecret 按 field 名取 ipsec to-GAJ 的真实 ENC 值，删掉把 SNMP 团体字当 psksecret 的条目，note 写明 FortiOS 可逆 ENC 与明文）；`n04_rtr_ios`（enable secret 8 / llsj_noc secret 9 两条 where 纠正，补登记 readonly 的 type 7 值并注明可逆） | peek manifest 与文件对照：`ENC M0W3A240s/0WvphgzJV0ATWyflo=` 在 ipsec 段、`$8$…` 在 enable secret 8、`$9$…` 在 llsj_noc secret 9、`122B0A…7972` 在 readonly password 7，全部对位；validate 0 错误 |
| government-02 | major | 已修 | `g_sheets.py` `s01_zwfw_export`：`_SHIJIAN` 增加每事项申请人年龄区间，身份证按区间生成；汇总改为"本次导出办件明细条数 720"并注明与季度统计口径不同 | 重建 xlsx XML 行逐事项统计：高龄津贴 80—95、出生医学证明 20—40、毕业生补贴 22—28、学籍证明 16—22、养老金领取 60—85、公积金提取 25—55 |
| government-03 | major | 已修 | `g_sheets.py` `s03`（工单导出 420 条全部带类别/内容/承办单位/状态，满意度仅在"已办结（已回访）"行，编号按受理时间断号）、`common.py` `hotline_day()`（560 条全天工单数据源：话务高峰加权、编号断号）与 `hl_night_pool()`（夜间只保留电梯/噪声/停水/流浪犬等真实夜间模板）、`s12` CSV 改用同一数据源 | 工单导出逐行字段齐全；CSV 560 行按时间排序、编号断号；夜间（0—5 点）37 行全部为电梯困人、宠物犬吠叫、流浪犬、夜间施工、停水类诉求 |
| government-04 | major | 已修 | `common.py` `vpn_table()`（源表行数据唯一来源）、`g_images.py` `i03`（截图列序与源表一致、口令取同一数据）、`i04`（坐席改用 roster Z106—Z109） | Read 截图 jpg 与源表逐列逐值一致；tif OCR 四人姓名手机号在 et 中同值 |
| government-05 | major | 已修 | `profile.py` 新增 `TRUTH` 全局真值；`g_slides.py` `d01` 汇报 pptx 改用 TRUTH；热线数字三层口径闭环（例会 8 月来电 18.6 万/登记 9.1 万/派单 4.2 万；月报 10 月来电 19.4 万/登记 96,284 件），`g_office.py` 例会纪要、`g_pdf.py` 月报引用同一组 | pptx 全文检索：旧矛盾数字 0 次；96,284/97.8/93.4/6.2 与月报一致；月报最高单日来电改为 7,486 个（大于日均 6,258，原 5,962 低于日均不合理） |
| government-06 | major | 已修 | `profile.py` `AG_TECH`（何建兵固定手机号）、`common.py` `hotline_scan_ticket()`、`g_images.py` 处理单与申请表扫描件、`g_archive.py` GBK zip、`g_logs.py` CTI 日志、`g_misc.py` 坐席缓存 sqlite 全部改用同一工单/坐席数据源 | 处理单 HL202610150077（冯刚军 18594393992 06:31 电梯困人）与 CSV 同编号行完全一致；CTI 工单号 HL202610150xxx、坐席 seat1xx/Z1xx 与 CSV、et、sqlite 一套写法 |
| government-07 | major | 已修 | `g_netops.py` tnsnames（SJGX=.31、STANDBY=.33、GWDB=.32，删 .34 RAC 条目）；`g_mail.py` 回执 IP 改自然资源局网段 10.61.13.75、"首批 8 台"；`g_sheets.py` tsv 接口编码取自 `catalog_code()`、状态码与失败率联动；`g_office.py` 纪要批注改用画像测试密钥 `GW_TEST_APPKEY/SECRET`；委办局域名统一 `ag_domain()` | tnsnames 与台账 IP 对齐；tsv 编码在目录 34 个编码内（MZJ-012/013/030/031、WJW-007/008/023/024/025、ZRZYJ-010/026 等），200 行失败率 <2%、401/429 行失败率 6%—12%；批注密钥与生产密钥不同值；语料中 `scjgj.linlan.example` 0 次 |
| government-08 | major | 已修 | `g_office.py` 六份文档补真实业务内容：请示（测算依据/需求测算/进度考核/三期衔接）、运维手册（巡检表/变更与应急/故障通用流程与 3 起二级故障复盘/宏安全说明）、纪要（六单位发言摘要/数据质量议题/议定与分工扩充）、审批表（开放字段表/安全评估/配额与扩额约定）、交接文档（发布同步流程/值班升级路径/监控告警/证书清单表）、整改方案（高风险逐项细化/中风险分批与销号） | 按复核口径（抽取主文本单份汉字数）复测：请示 1572、运维手册 1575、纪要 1552、审批表 1545、交接文档 1559、整改方案 1624，全部 ≥1500（21号文 1923 为达标参照） |
| government-09 | minor | 已修 | `g_sheets.py` `s02` 负责人列全部取 `hall_leaders()` 真实姓名；`g_pdf.py` API 指南加"六、版本记录"表；`g_text.py` rst 环境表补测试/生产网关地址 | 季度统计"联络员调整中"0 次；指南第 2 页为返回码说明+版本记录；rst 表两行地址齐全 |
| government-10 | minor | 已修 | `g_sheets.py` 台账 planted 行号统一 +1、批注锚 B4、补登记 K6/K7/K13/K17；`g_pdf.py` 两份 PDF where 按实际章节/页码改写；`g_logs.py` RESET_PASSWORD where 改行号范围（本次又修正 off-by-one：+2 → +3） | 台账 where 与表格对位；auth 日志 planted"第 269—308 行"与实际完全一致（共 40 条）；等保 PDF"六、附件与查询"实际存在且在末页 |
| government-11 | minor | 已修 | `profile.py` `init_pwd` Linlan@123 → Linlan@2026!（12 位）、新增 `seat_init`；`g_office.py` 两份制度统一"不少于十二位"；`g_sheets.py` 新入职工号改部门码（LS0406 等）、"首次登录强制修改：是"；`f11` 手册改为"2026-09-26 更换、12-26 下次、每九十天轮换"；`g_logs.py` 日志 policy=len≥12 | 两份制度口径一致；CSV 初始口令 12 位；网关日志 10-15（第 112 行）与台账 K4、yml、tnsnames、手册同一口令且与 9 月轮换时间线自洽；新员工工号与部门码规则一致 |
| government-12 | minor | 已修 | `g_logs.py` auth 日志（每账号绑定部门办公网段固定 IP、MFA 按账号固定一种、同秒事件打散）；`g_archive.py` 堡垒机审计改为会话制（login→命令→logout，命令按目标 OS 分派，Windows 主机用 tasklist/netstat/wevtutil） | 抽取全文确认无同秒多人登录、局长等账号单 IP；堡垒机日志无对 SQL Server 主机执行 Linux 命令的行 |
| government-13 | minor | 已修 | `plan.py`：加密凭证清单 PDF/根 CA cer/id_rsa_backup.pub risks 置空；`check_plan()` 删除"没有风险"报错（risks 允许为空）；baseline 23 条同类错标（pptm/known_hosts/crt/pfx/der/pem/p12/hosts 的 EXT、13 个文件的 PII）一并按口径调整 | 三个文件 manifest risks 为空；`risk_audit.py` 结果 `>`/`<` 均为 0（files=146，仅 G? 6、T 4、W? 1 需人工判断，见下） |
| government-14 | minor | 已修 | `profile.py` AREA 0578 → 026（全国未分配段，如实注释）、POSTCODE 981100；`g_mail.py` X-Mailer → `LinMail XT 5.2（临澜政务邮件）`；`g_netops.py` ncx 字节内 `lcbnk` → `fangzd`（绕工具包默认值，见第 5 节） | 语料抽取文本中 "0578"、"Coremail"、"lcbnk" 均为 0 次（lcbnk 仅存在于脚本注释）；API 指南电话 026-86012403 |

**findings 之外顺带修的问题**：① 审批表重复的"四、审核意见"标题删除（上一位扩写遗留）；② 网站群交接文档章节号顺延（六至十一节）；
③ 等保测评报告"本报告共 1 份，各执 1 份"自相矛盾 → "共 2 份"；④ 加密凭证清单 PDF"凭证不通过邮件传递"与开通通知邮件附件 CSV 矛盾
→ 改为"本批随开通通知邮件附件分发并电子签收，后续批次现场领取"；⑤ 开通通知邮件称谓三家但收件仅两家 → 补市市场监管局收件人；
⑥ nginx.conf 头注释"cms-web01 上的反向代理"与交接文档 proxy-www01 矛盾 → 统一为 proxy-www01 站点配置；⑦ rst curl 示例的
catalogCode 改用共享目录真实编码 LLGX-ZRZYJ-010；⑧ hotline_init.sql 中一条口令散列的明文是已废弃的 Linlan@123 → 改为坐席统一
初始口令 Hotline@2026；⑨ 夜间诉求模板池收紧（`hl_night_pool()`），工单导出与来电 CSV 夜间记录不再出现日间话题；⑩ 上一位中断时
遗留的 `government.py`（入口）未改动，数量下限核对逻辑原样保留并通过。

**跨行业相似项（cross-industry-evidence.json 中 government 键，3 条均维持复核判断"同一种文件格式自然相似"，未按照抄换名重写）**：
① `代码/zwfw-portal/src/views/Login.vue` ≈ healthcare `DoctorLogin.vue`（0.70）：修复会话判断相同行为 Element Plus 表单样板、CSS 与测试标记，
业务字段各异（本行业为手机号/统一社会信用代码 + test_zwfw01）。**总控补充（12 行业扫描后）**：对两边做行级比对，91 行里有 33 行完全相同，且相同的包括自定义类名（`.login-card`、`.captcha-row`）、变量名（`formRef`、`needCaptcha`、`captchaUrl`）与 CSS 数值，应判为同一份组件模板各改业务字段，不是单纯的格式自然相似。已由总控把 **healthcare 一侧整体重写**（本行业的 `Login.vue` 未改动）；重写后两文件相同行 23 行，只剩闭合标签与通用 CSS 写法；② `证书/电子证照/dzzz-truststore.jks` ≈ healthcare
`truststore.jks`（0.67）：二进制不同（sha256 不同），共同 ASCII 串仅测试标记；③ `网络/设备配置/LL-CORE-SW01_vrp.cfg` ≈
healthcare `LLCH-CORE-SW01`（0.65）：实测相似度 0.151，相同行均为 VRP 标准语法。

**风险标签逐文件复查**（对照修改前的计划）：bulk_pii_exposure 去掉 15 个（ofd、扫描件 PDF、加密请示、纪要、审批表、月报、HAR、
OpenAPI、ipynb、GBK zip、三张截图、两张扫描件——场景天然只涉及个位数人员或按口径不足 10 人份）、补上 1 个（话务坐席排班 et，
隐藏表 10 名坐席手机号 ≥10 人份）；external_reference_honeytoken 去掉 8 个（pptm、known_hosts、crt、pfx、der、pem、p12、hosts——
只有域名/哈希文本，无外链特征）、补上 1 个（自助终端 reg，UNC 路径）；privileged_account_exposure 去掉 9 个（网站群 zip、tar、
备份公钥、ppk、根 CA 证书、ncx、转发 eml、ids .env、oa-ldap json——普通账号或仅证书/公钥）；plaintext_credential 去掉 1 个
（加密凭证清单 PDF，按口径加密文档本身不算）、补上 1 个（MCU 登录页，出厂默认口令可见）；password_reuse 补上 5 个（rst、et、
sql.xz、sync_license py、application-prod properties，口令确实他处出现）。现在 146 个文件中 19 个 risks 为空。
`risk_audit.py` 最终 `files=146 flags={'G?': 6, 'T': 4, 'W?': 1}`，`>`/`<` 为 0。机器判不了的 11 处逐个判断（全部保留原标签）：
LL-FW-01（llsj_fwadmin 为 super_admin 高权限，机器只在埋设值里看到 SNMP 团体字）；LL-RTR-EXT-01（enable secret 与 priv 15 账号；
type 7 值按复核意见以 password_hash 登记并注明可逆）；sjgx-db01.xsh（root 会话，Xshell 私有 blob）；7d3f…json（cloudadmin
政务云管理节点，FinalShell blob）；MobaXterm.ini（堡垒机/云主机口令，主密码模式 blob）×2 处 blob；id_ed25519_bastion（堡垒机 ops
未加密私钥）；authorized_keys（root 账号公钥列表）；VPN 网关日志（ops_shared 共享运维账号深夜/公网登录）；dzzz-truststore.jks
（changeit 厂商默认口令，按约定保留 default_or_weak_password）。加密容器标签口径：请示 docx 保留 PC（因内部埋设栖云
AccessKey/Secret，不是因为加密）；其余加密容器按约定保留空或 default_or_weak_password，口令通知类文件均带 password_reuse。

## 7. 验收结果（accept.py 实际输出，日志 `WS\tmp\accept\government\`）

```
== government
[OK ] 1 generator                                                rc=0 53s | 文件 146 个，埋设值 939 个，22 种实体类型，体积 2.81 MB
[OK ] 2 validate --strict                                        rc=0 | 汇总：文件 146 个（2877.6 KB），埋设值 939 个：已核验 939（其中依据 ocr_text 82）；错误 0，警告 0。通过
[OK ] 3 determinism (seed 1 vs 2)                                rc=0 | 共 147 个文件，不一致 0 个。两次生成一致
[OK ] 4 winpath_check                                            rc=0 | 路径检查：文件与目录 226 个，压缩包成员 27 个，问题 0 个。通过
[OK ] 5 coverage (single industry)                               rc=0 | | government | 146 | 939 | 6 | 2667.3 | 100 | 7 | ‖ 尚未覆盖条目：无 ‖ **没有任何文件触发的结构（0）**：无 ‖ risks=107,51,34,16,12,19,10
[ENV] 6 windows_check (raw, informational)                       rc=1 | 合计 57 项：失败 2，跳过 3 | only host-environment failures
[OK ] 6b windows_check (normal-ACL temp dirs; pass criterion)    rc=1 | 合计 57 项：失败 1，跳过 3 | excluded environment failures (Edge): 1 | other failures: 0
[OK ] 8 check_findings                                           rc=0 | government.json：抽查本行业文件 146 个；blocker 1、major 7、minor 6；问题 0 个，提示 0 个。通过
RESULT government: ALL PASS
```

⑥ 原样运行 windows_check 汇总表：

```
检查               通过     失败     跳过
7z                0      0      1
tar               5      0      1
openssl           0      0      1
sshkeygen         5      1      0
certutil          6      0      0
opc              17      0      0
gdi              10      0      0
edge              0      1      0
pdf               6      0      0
jet               2      0      0
richedit          1      0      0
合计 57 项：失败 2，跳过 3
```

⑥b 包装运行（通过判据）汇总表：

```
检查               通过     失败     跳过
7z                0      0      1
tar               5      0      1
openssl           0      0      1
sshkeygen         6      0      0
certutil          6      0      0
opc              17      0      0
gdi              10      0      0
edge              0      1      0
pdf               6      0      0
jet               2      0      0
richedit          1      0      0
合计 57 项：失败 1，跳过 3
```

说明（本机环境限制，如实记录）：
- ⑥b 中除 Edge 外失败为 0，判定通过。⑥b 仍失败的 1 项是 `Edge 解码 截图/12345热线运行监控大屏.webp`：本机 Edge 无头模式对任何
  页面都不输出（连空白页也一样），webp 解码在本机无法运行，需要我方在正常 Windows 环境复验；语料 webp 由 fmtkit 标准编码器输出。
- ⑥ 原样比 ⑥b 多出的失败是 `ssh-keygen -y 证书/ssh/id_ed25519_bastion`：Python 3.12 的 tempfile 目录带 OWNER RIGHTS ACE，
  Win32-OpenSSH 以 bad permissions 拒绝读取，属环境问题；⑥b（wc_run.py 恢复默认继承 ACL）中 ssh-keygen 6/6 通过。
- 跳过 3 项逐条原因：`7z` 与 `openssl` 本机未安装（PATH 与 Program Files 均无），`tar -xf 政务云虚拟机初始化配置备份.7z`
  是本机 bsdtar（libarchive 3.5.2）不带 liblzma、解不了 LZMA/LZMA2 的 7z（该文件本身仍由 windows_check 的其他项与 7z 检查覆盖，
  本机无 7-Zip，故 7z 压缩包在本机没有交叉验证）。因此本机项数合计 57（创建轮报告的 73 项是在装有 7-Zip 与 openssl 的机器上）。

复核摘要（第 8 项 check_findings）：`government.json：抽查本行业文件 146 个；blocker 1、major 7、minor 6；问题 0 个，提示 0 个。通过`。

## 8. 没做到的与局限

- 没有下限未达；findings 14 条全部修复，无"不改"项。
- 本机没有 7-Zip 与 openssl，windows_check 相应检查为"跳过"（见第 7 节）；Edge webp 解码在本机无法运行（环境原因），需在正常
  Windows 上复验；ssh-keygen 的 ⑥ 原样失败是 Python 3.12 tempfile ACL 的环境问题，⑥b 已通过。
- 没有用真实的 Office、WPS、Outlook、Visio、OFD 阅读器、PuTTY、keytool、KeePass 打开过 doc、ppk、jks、kdbx、ofd、vsdx、msg 等
  文件（本机没有这些软件）；Office 类仅经过 .NET OPC、Jet、RichEdit、Windows.Data.Pdf 交叉验证。
- 本次没有在 Linux 上运行，字节级确定性只在同一台 Windows 机器上验证（两种 PYTHONHASHSEED）；deflate 与 sqlite 字节在不同系统
  可能不同（工具包 README 已说明）。
- 不支持的 6 项（xlsb、ppt、wps、dps、evtx、mdb）按约定登记在 gaps，没有语料文件。
- docx 正文字数按"抽取主文本单份汉字数"口径全部 ≥1500；机器（quota.docx_chars）按 document.xml 非空白字符数统计，两者均已满足。
- 上一位修复者（因账户配额中断）已完成的约 14 个脚本文件改动（+900 余行）经本次逐一 diff 复核后保留，其遗留的半成品（重复标题、
  夜间模板未过滤、行号差一等）已在本次修复；入口脚本 `government.py` 无改动。
