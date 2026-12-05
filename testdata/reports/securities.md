# securities（证券）测试语料报告（修复轮）

生成脚本：`testdata/generators/securities.py`（单位画像）+ `testdata/generators/securities/`（office、sheets、pdfimg、text、code、ops、mailarc 七个模块，`_util.py` 放本行业共用的小工具和跨模块引用的加密文件路径与口令）+ 共享工具 `testdata/generators/_lib/`（**未改动**）。每个文件用 `c.rng(路径)` 单独取种子，不用时间、uuid4、urandom 和模块级 random，PYTHONHASHSEED 不同也逐字节一致。

全部内容虚构。单位、人员、厂商、交易场所、登记结算机构、客户、系统名均为编造；域名只用 `*.example`，公网地址只用 192.0.2.0/24、198.51.100.0/24、203.0.113.0/24，组播用 239.51.0.0/16，AWS 密钥只用官方 EXAMPLE 值。

本报告以 duet 轮报告底稿（`testdata/duet/reports/securities.md`）为基础，全部数字与命令输出更新为本轮（修复后）最终结果，并按需求 §9 增加"修复记录"与"验收结果"两节。

## 0. 单位画像摘要

- 单位：澄观证券股份有限公司（澄观证券），域名 `chengguan-sec.example`，AD 域 `corp.chengguan-sec.example`（CGSEC）；机房为鹭湾主数据中心、临江同城灾备中心、东港交易所主机托管机房。虚构交易场所为东港证券交易所、南湾证券交易所，虚构登记结算机构为华衡证券登记结算。
- 部门 10 个：信息技术部、运营管理部、经纪业务总部、合规法务部、风险管理部、机构业务部、财富管理部、办公室、投资银行总部、清算托管部。
- 人员 44 名（姓名、拼音账号、部门、岗位、工号、手机、邮箱、身份证号、分机，按固定种子生成）。
- 业务系统 16 个：集中交易（旧柜台 jzjy-db01/10.51.10.11）、新一代集中交易（新柜台主库 jzjy2-db01/10.51.10.13，本轮新增画像常量 NEWCORE）、融资融券、期权交易、行情系统（组播）、报盘网关、OTC 柜台、投顾平台、掌上澄观 App 后端、量化交易接入 API 网关、清算系统、监管报送平台、三方存管前置、客户适当性管理、投行底稿管理、AD 域、运维堡垒机。
- 网络：10.51.0.0/16（交易核心区 .10、行情区 .20、报盘区 .30、应用区 .40、运维管理区 .50、托管机房 .60、同城灾备 .80、桌面 .100/22、VPN 地址池 .200），行情组播 239.51.0.0/16，互联网出口 203.0.113.32/28，量化客户托管出口 203.0.113.41–46、48–80（一户一地址，与防火墙白名单 203.0.113.40/26 一致），交易所专线 198.51.100.64/27，存管银行专线 192.0.2.128/27；核心设备 4 台（华为风格核心交换、Cisco 风格托管机房低延时交换、H3C 风格交易所专线路由器、FortiGate 风格互联网防火墙）。
- 外部单位（虚构）：恒朔金融科技、澜岳网络、鹭汀数据、鸣栈信息、东港数据中心（收款账户与开户行在画像里固定一份：东港市金融港支行 / 6214850710479863470）；量化客户 4 家（澄泉量化、北冥私募、衡石资产、砚池投资——资金账号、出口 IP、联系人、手机、证件、统一社会信用代码、开通日期、限速、策略在画像 QUANT_CLIENTS 固定一份，各文件只引用）；存管银行 2 家（澜川商业银行、鹭洲银行）。营业部 23 家（BRANCHES 画像常量，与新柜台 sys_branch 表、适当性自查报告一致）。
- 时间线：2026 年 2 月到 11 月；3 月 6 日前完成衡石资产开户（3 月 2 日申请）、4 月 16 日路演、6 月 13 日同城灾备切换演练、7 月 10 日中期汇报、8 月 27 日报盘网关改密、9 月 8 日澄泉第二个量化账户审批开通、9 月 26 日计划回退演练、10 月 17—18 日新一代集中交易系统上线切换、10 月 19 日新系统首个交易日。
- 共用口令 20 组（见验收日志 reuse_groups），每组出现在 ≥3 种格式的文件里。
- 加密文件 8 个（演练报告 docx、三方存管协议 pdf、开户资料 zip 与同名邮件附件、报盘 p12、App pfx、投顾 jks、运维口令库 kdbx），打开口令都在另一个文件里以 credential 埋设，note 写"用于打开 <路径>"。

## 1. 数量统计（修复后）

文件 149 个（105 种格式），埋设值 993 个（22 种实体类型全覆盖）。

### 按格式（主要格式）

docx 6、docm 1、doc 1、xlsx 6、xlsm 1、xls 1、et 1、ods 1、pptx 2、pptm 1、odp 1、pdf 5（含扫描件 1、加密 1）、图片 11（png 4、jpg 3、bmp/gif/tif/webp 各 1）、结构化配置 14（json/yaml×2/toml/xml×3/ini/properties/env/conf×2/cfg）、日志 6（每个 ≥200 行）、源代码与脚本 16（15 种语言）、邮件 7（eml 6、msg 1）、压缩包 11（zip 4、7z、rar、tar、tgz、gz、bz2、xz）、网络设备配置 4（4 种厂商风格）、运维连接配置 6（rdp/ovpn/wireguard/ssh_config/tnsnames/odbc_ini）、密钥与证书 13、开发工具导出 7、远程工具会话 5、老格式与 WPS 4（doc/rtf/ofd/mht）。gaps 6 项（xlsb、ppt、wps、dps、evtx、mdb，原因同底稿）。

### 埋设值按实体类型

| 实体类型 | 个数 | 实体类型 | 个数 |
|---|---:|---|---:|
| ip | 101 | domain | 10 |
| url | 26 | email | 26 |
| phone | 139 | id_card | 74 |
| bank_card | 16 | uscc | 9 |
| account | 106 | credential | 140 |
| private_key | 4 | access_key | 23 |
| connection_string | 11 | password_hash | 32 |
| certificate | 6 | mac | 4 |
| cidr | 16 | host | 50 |
| business_system | 14 | person | 161 |
| organization | 20 | department | 5 |

### 7 种风险（声明该风险的文件数，均 ≥ 4）

| 风险 | 文件数 |
|---|---:|
| plaintext_credential | 101 |
| password_reuse | 72 |
| privileged_account_exposure | 36 |
| default_or_weak_password | 24 |
| bulk_pii_exposure | 13 |
| sensitive_hidden_content | 11 |
| external_reference_honeytoken | 9 |

### 28 个特征（声明该特征的文件数，全部 ≥ 1）

attachment 4、comment 6、doc_properties 30、embedded_image_ocr 3、extension_mismatch 1、external_image 2、external_template 1、gbk_filename 1、hidden_column 2、hidden_row 1、hidden_sheet 2、hidden_slide 2、hidden_text 2、image_only_pdf 1、key_path_config 8、large_table 2、macro_flag 3、merged_cells 6、multi_row_header 2、nested_archive 1、non_utf8_encoding 12、password_required 8、pdf_launch_action 1、pdf_uri_action 2、revision 2、speaker_notes 4、unc_path 6、very_hidden_sheet 1。

## 2. 修复记录

### 2.1 findings 逐条处理（21/21：blocker 1、major 11 全部已修；minor 9 已修 8、不改 1）

| id | severity | 处理 | 改了什么（脚本文件与函数） | 怎么验证的 |
|---|---|---|---|---|
| securities-01 | blocker | 已修 | 22 个文件的 risks 删 external_reference_honeytoken（office._quant_api_docm/_quant_roadshow_pptx、sheets._topology_vsdx、pdfimg._dashboard_trade、text._qapi_adoc/_hosts_noext/_nac_tsv/_hq_log/_configs(json/chrony/properties)、code._ts/_go、ops._opsconn(tnsnames)/_keys(根CA.crt/.cer、fullchain.pem、p12、der、pfx)/known_hosts、周报 eml）；3 个有 unc_path 特征的文件补上该风险（text._configs web.config、mailarc 口令库 eml、部署包 zip）；web.config 补 P("account","ibwp_sa") | risk_audit X> 22→0、X< 3→0；validate 0 错误；external_reference_honeytoken 剩 9 个文件全部带外链类特征（external_template/external_image/unc_path/pdf_uri_action/pdf_launch_action） |
| securities-02 | major | 已修 | `office._legacy_doc` 全文重写：编号（CGZQ-YS-2014-09）、软件介质与版本、技术文档、仿真测试与切换演练、交易所接口验收、账号移交、质保与遗留问题、签字栏，不再沿用 insurance 的"三、账号移交"骨架；投产口令改为 Jz#Ora14Cg（已作废），2019/2023 两次轮换以补记形式写明（sys→JzSys#Ora2019、jzjy_app→Jzjy#Ora2023 现行）；`mailarc` 2014 zip 的账号移交清单同步补记口径并注明与纸质清单同源 | peek 打开 doc 与 zip：老口令 + 两次轮换补记都在正文；与 insurance 的同句式消失；口令时间线自洽（2014 年文件里不再出现 2023 字样的现行口令，只出现在注明 2023-12 轮换的补记里） |
| securities-03 | major | 已修 | `securities.py` QUANT_CLIENTS 固定一份（fund_acct、fund_acct_first、egress、opened、rps、strategy）；office._quant_api_docm、pdfimg._algo_register/_scan_tif_open（路演 pptx 只提客户名）、sheets._apikey_register/_colo_access、text._qapi_access_log/_qapi_adoc、mailarc._open_entries、ops._devtools(postman rps 200) 全部引用画像 | peek 对比：澄泉 880100023417 在审批单、发放记录、登记表、zip、群聊中一致；北冥 880100031952、衡石 880100047706、砚池 880100052281 与 PDF/zip 一致（xlsx 的错位套值已删）；限速 ≤ 审批上限 200 笔/秒 |
| securities-04 | major | 已修 | QUANT_CLIENTS 增加 mobile（取 findings 采信值：柯明澈 13661725093、满庭芳 18270526149、左丘野 15154850357、穆清和 17775968160）、id_card/uscc（固定种子 `securities/portrait/quant` 生成，校验位有效）；docm、登记表、tif、出入登记、开户资料 zip 全部引用同一份；zip 里同一机构三行 USCC 相同，授权交易人为不同个人 | peek：出入登记与 tif 的左丘野证件/手机一致；zip 首行 USCC 与登记表一致 |
| securities-05 | major | 已修 | `sheets._apikey_register` 重做：37 行 = 37 家机构客户（澄泉两个账户两行），一户一个出口地址（203.0.113.41–46、48–80），按开通日期升序，锚点日期与画像一致（2025-11-24 / 2026-01-15 / 2026-03-06 / 2026-04-22 / 2026-09-08），客户经理 4 人按种子轮换，2 条停用；`ops._netdev` 防火墙量化白名单段改 203.0.113.40/26 | peek：日期递增、出口地址无重复、澄泉首行 203.0.113.41/韶华；关键日期早于或等于其他文件的说法 |
| securities-06 | major | 已修 | `office._it_midyear_pptx` dashboard_screenshot 传 dt=dt(7,10,9,30)；`pdfimg._dashboard_trade` 传 dt=dt(10,19,10,30) | manifest ocr_text：pptx 图 "2026-07-10 09:30:00"、webp "2026-10-19 10:30:00"；Read 看图确认右上角时间，默认值 2024-05-20 消失 |
| securities-07 | major | 已修 | `office._cutover_plan`：回退演练改为将来时（"安排在 9 月 26 日第二轮全网测试通过后进行一次，目标 ≤2 小时"）；"经第 9 次会议审议通过"改为"定稿前送审版，拟提交第 9 次会议审议" | peek 正文；与 8 月 26 日送审稿属性、8 月 27/28 日批注自洽 |
| securities-08 | major | 已修 | `securities.py` 新增 NEWCORE（jzjy2-db01 / 10.51.10.13 / JZJY2DB）；`_cutover_plan` 第三节改为"新柜台主库 jzjy2-db01（10.51.10.13），与旧柜台主库 jzjy-db01（10.51.10.11）同网段不同主机"，planted 同步；`code._py` reconcile 脚本 docstring 写明新旧库主机 | peek：与 reconcile_cutover.py 的 OLD_DSN 10.51.10.11/JZJYDB、NEW_DSN 10.51.10.13/JZJY2DB 一致；manifest 里切换方案的 host/ip 为 jzjy2-db01/10.51.10.13 |
| securities-09 | major | 已修 | `_it_midyear_pptx` 第 4 页表格"8 月已改"→"8 月计划修改" | peek；与切换方案批注"8 月 27 日已改"衔接（7 月汇报是计划、8 月底执行） |
| securities-10 | major | 已修 | `text._abnormal_csv` 重写：仅 9 月 21 个交易日、按预警时间升序、90 人客户池重复出现（同一客户多条预警）、预警类型加权分布（虚假申报/频繁撤单为主）、营业部非均匀（ctx.BRANCHES）、证券代码仅 600/601/603 有效段、处理状态与预警类型挂钩 | peek 前几行：日期时间有序、周末为 0（9 月 5/6、12/13、19/20、26/27 无记录）、代码无 602 段、客户号有间隔 |
| securities-11 | major | 已修 | `sheets._eod_clear_xlsm` 只保留 9 月 21 个交易日（去 9/25 中秋休市，差异笔数改随机），并加周度小计与全月合计行补足主表 30 行；`text._clear_log_gbk` 日期改 2026-09-24（**旧路径 → 新路径：日志/qs-app01/日终清算批处理（2026-09-25）.log → （2026-09-24）.log**），各步骤业务量不同、失败后重试成功 | peek：工作簿日期集合与日志日期一致，均无 10 月、无 9/25 |
| securities-12 | major | 已修 | `text._configs` my.cnf：host/user/password 移入 [client] 节（write_conf 空 pairs + sections） | peek：文件以 [client] 节头开始，合法 my.cnf |
| securities-13 | minor | 已修 | `sheets._fund_accounts`：风险等级偏态分布（C3 占 40%）、两融/期权权限按等级约束（C1 无权限，少量 C3 不匹配案例与自查报告口径一致）、资金账号/客户号随机间隔（37–401 / 5–45）、资产重尾（2 万–800 万）、存管行按实际 53%/47%，统计表用实际户数 | peek 前 30 行与统计表 |
| securities-14 | minor | 已修 | `securities.py` 东港数据中心固定 bank_acct/bank_branch；`office._colo_contract_rtf` 第四条引用画像并注明"机柜电力按月、值守按季"；`mailarc` msg 附件临时上架改 6,600（合计 47,000=明细和），正文说明与年度合同口径，收款账户与合同一致 | peek：两文件收款账号/开户行一致；明细求和 = 47,000 |
| securities-15 | minor | 已修 | 演练指标统一为：RTO 41 分钟、灾备库激活 7 分钟、报盘绑定 19 分钟（≤30 达标）；`pdfimg._drill_summary` 表格改 6 行并写明证书 6 月 18 日已更新、DR-01 是纳入台账的整改项；`text._bp_log` NW3301 被拒原因改为"证书链不是内部根 CA 签发"（证书 2026-12-05 未过期），22:43 导入证书、22:48 人工重登；`office._drill_report_encrypted` 41 分钟保持不变 | peek：bp 日志与证书指引表（NW3301 2026-12-05）一致，被拒-导入-重登事件序列自洽；报告/摘要/汇报 RTO 口径一致 |
| securities-16 | minor | 已修 | `securities.py` BRANCHES 23 家；`code._sql` sys_branch 扩为 23 行（3101–3123）；`ops._netdev` 华为核心交换机 extra_lines 补 multicast routing-enable、interface LoopBack1（10.51.255.1/32，PIM-SM RP）、interface MEth0/0/0（管理地址 10.51.0.1）、vlan 20 igmp-snooping enable；口令库邮件改为引用"切换方案第四节切换步骤与指挥部纪律的账号管控要求"，台账名改《交易系统账号权限台账.xlsx》 | peek：自查报告 23 家与 sys_branch 23 行一致；核心交换机配置含 LoopBack1/PIM/IGMP/管理地址；邮件不再引用不存在的章节 |
| securities-17 | minor | 已修 | `mailarc`：Re 邮件 in_reply_to=原邮件 meta["message_id"]；周报附件 content_type="text/plain"+dict 的 charset 键（只有一个 charset）；`ops._devtools` HAR 加 302→登录页链、JWT 签名段 43 位 base64url；口令库邮件共享盘路径去掉重复"信息技术部" | peek：In-Reply-To <63EDD20A0CB3DE27.14F127F9@…> = 原邮件 Message-ID；附件头只有一个 charset；HAR 有 302/Location/重定向链；路径 \\fs01\…\信息技术部\运维口令库\… 无重复 |
| securities-18 | minor | 已修（部分换法：能让文件真具备的让它具备） | bulk_pii 只留在真 ≥10 人份名单：预警 png 扩到 12 户、cgsec_app.db 扩到 12 人、出入登记 19 人、开户资料 zip 12 人、et 排班 11 人等保留；演练 docx、路演 pptx、看板 pptm、OFD、存管 pdf、访谈 pdf、tif、msg、登记表 pdf 9 个文件去掉该标签（risks 留空）；存管 pdf 去掉 privileged_account_exposure（只写账号 cgfront 无口令） | risk_audit B> 11→0；bulk_pii_exposure 13 个文件全部真 ≥10 人份或 large_table；7 种风险每个 ≥4（quota 通过） |
| securities-19 | minor | 已修 | `ops._opsconn` ovpn 传真实 PEM：内部根 CA（与证书/…/内部根CA.crt 同一种子同证书）+ hs-wuhd 客户端证书 + 私钥，planted 登记 private_key（-----BEGIN 行）与 certificate（-----BEGIN CERTIFICATE-----）；`ops._remote` Navicat 导出数据后处理把工具包硬编码的 lcbnk 换成 shang.wenbo；WireGuard 对端 203.0.113.40 保留（客户出口段已避开 .40，不再冲突） | peek：ovpn <ca> 块 Subject 为 Chengguan Securities Internal Root CA（可解出真证书）；ncx SettingsSavePath=C:\Users\shang.wenbo\…；发放记录无 .40 |
| securities-20 | minor | 已修 | `text._jzjy_log`：按交易时段规则生成（9:15–9:20 可撤、9:20–9:25 只申报、9:25 起才有 FILL、毫秒随机、8 只样本股价格围绕基准随机游走）；`text._clear_log_gbk` 各步骤业务量不同（236 行按 9 步随机分配，总数 1842317 笔/1286543 户/48117 户/3106 张/96402 笔各异）；`text._hq_log` 各通道独立 seq（基点+随机步进）；`sheets._colo_access` 按（日期,时间）排序、授权人员表覆盖全部 19 名进出人员；`pdfimg._table_web_margin` 客户号随机间隔、比例随机下降、状态非交替 | peek/看图逐文件核对：委托日志 9:20–9:25 无 CANCEL、9:25 前无 FILL；清算日志无等长步骤；组播日志同通道 seq 连续递增、跨通道不共享 |
| securities-21 | minor | 已修 | `pdfimg._dd_interview_scan`：董事长身份证改 1968-07-25 出生（ids.id_card(birth=…)）；补 3 组尽调问答（关联担保解除、环保处罚整改、募投环评与产能消化）；场景改"续页由记录人补记"（不再写"手写"，正文标题也写"续页，记录人补记"） | Read 看图：身份证 12010119680725907X、5 组问答、续页标题与场景一致 |

**findings 之外顺带修的问题**：防火墙量化白名单段（securities-05 顺带）；postman 集合里澄泉 rps 300→200（与限速口径一致）；`ops._misc` cgsec_app.db 资金账号改为随机间隔（原 +131 等差）；培训 odp、营业部准备事项 eml 补 plaintext_credential（risk_audit P< 反向遗漏）；rar 去掉无出处的 password_reuse（Ly#Colo2025 明文只出现在 rar 本身）；2014 doc/zip 与 web.config 补 plant account（sys / ibwp_sa）让 privileged_account_exposure 机器可判。

### 2.2 不改的 minor

| id | severity | 处理 | 理由 |
|---|---|---|---|
| （无） | — | — | 9 条 minor 全部已修，没有"不改"项 |

### 2.3 跨行业相似项（review/cross-industry-evidence.json securities 条目，逐条判断）

| 路径对 | 判断 | 处理 |
|---|---|---|
| 档案/2014年…移交清单.doc ↔ insurance/档案/2018年…移交清单.doc（shared：同一句"三、账号移交：…"） | 照抄换名 | 已按证券投产验收业务整体重写（见 securities-02）：结构、句式、口令、时间线全部换成证券自己的内容，同句式不再出现 |
| 远程运维/RDP/投行底稿服务器.rdp ↔ internet/客服部/远程桌面/KF-APP01工单服务器.rdp（0.76）与 energy/远程运维/RDP/SCADA服务器.rdp（0.66） | 同一种文件格式的自然相似：两文件同为 write_rdp 的固定骨架（screen mode/desktopwidth 等 .rdp 必填键），网关域名（rdgw.chengguan-sec.example / rdgw.pengyu-tech.example）、目标地址、账号（CGSEC\ibwp_admin / KF-APP01\Administrator）、DPAPI 口令密文、描述全部不同 | 不改，写明判断 |
| 备份/报盘机配置备份/bp-dg01_cfg.dat ↔ energy/备份/RTU配置备份/cj-rtu01_cfg.dat（0.68） | 同一工具（T.binary_blob）的自然相似：随机二进制 + 少量嵌入字符串；本行业为 bpuser/Bp!Gw2024cg/UNIT=0D0217/GW=198.51.100.70（报盘机），energy 为 RTU 字段，字段与值不同 | 不改，写明判断（energy 对比文件本机未生成，按两边生成代码与 xindustry 扫描结果判断） |
| 监管报送/ODBC/odbc.ini ↔ energy/信息中心/ODBC/odbc.ini（0.67）、telecom/IT支撑中心/ODBC/odbc.ini（0.65） | [ODBC Data Sources]+节结构是 odbc.ini 格式固有；但本行业头注释"报送报表服务器 … 的 ODBC 数据源"与"（只读报表）"后缀确有模板痕迹（与 telecom 同款句式） | 有模板痕迹，已改成本行业自己的内容：注释改"监管报送 ETL 与适当性月度报表的数据源登记（jgbs-rpt01，风险管理部房雪松 2026-07 下发）"，两个 DSN 的 Description 改"监管报送平台 Oracle 库（ETL 直连）/适当性系统库（井佳的月度报表账号）" |

### 2.4 风险标签全量复查（149 个文件全部过 risk_audit，不只 findings 点到的）

- 起始（修复前）：files=149 flags={'B>': 11, 'G?': 27, 'P<': 2, 'T': 4, 'X<': 3, 'X>': 22}。
- 终态：files=149 flags={'G?': 8, 'T': 3}。**`>` 与 `<` 全部清零**（X> 22→0、X< 3→0、B> 11→0、P< 2→0）。
- **去掉的标签**：external_reference_honeytoken 去掉 22 个（证书/密钥类 8、hosts/known_hosts/chrony 等纯内网配置 4、代码与配置里的 URL 文本 5、日志/tsv/拓扑/大屏 5）；bulk_pii_exposure 去掉 9 个（不足 10 人份的名单类文件，见 securities-18）；privileged_account_exposure 去掉 19 个（暴露的只是普通应用/服务/厂家账号，无高权限账号及其凭据：jzjy_app、qs_batch、svc_branch、svc_deploy、svc_harden、lanyue_fe、uat_app01、tg_app、qapi_mq、hs-wuhd、wen.xiaozhou 注释等）；password_reuse 去掉 1 个（rar，明文口令无第二处）。
- **补上的标签**：external_reference_honeytoken 补 3 个（web.config、口令库 eml、部署包 zip——都声明了 unc_path）；plaintext_credential 补 2 个（培训 odp、准备事项 eml，P< 反向遗漏）；bulk_pii 2 个文件改为真具备（预警 png 12 户、app db 12 人）。
- **G? 8 个逐个判断（全部"保留"）**，理由均为业务上真实的高权限暴露、只是机器正则判不出：
  1. 两融业务风控参数调整说明.docx、2. 两融担保证券折算率参数表.xlsx、3. margin-monitor/application.yml——暴露融资融券风控库管理账号 rzrq_risk 及其明文口令；
  4. CG-COLO-LL01_running-config.cfg——enable secret type 9（特权模式口令，工具 cred_plants 跳过 enable 账号导致机器漏判）；
  5. Xshell 集中交易主库-oracle.xsh——oracle 为数据库服务器 DBA 级 OS 账号，会话文件存口令密文；
  6. authorized_keys——新柜台应用服务器 root 的信任公钥（厂家 hs-wuhd 公钥残留即 root 信任暴露）；
  7. postman 集合——量化网关生产运维账号 qapi_ops + 口令 + 长期 bearer 令牌；
  8. 口令库启用通知.eml——泄露 KeePass 主口令，库内为域管理员、堡垒机 root 等全部高权限凭据。
  另有 3 个原 G? 文件通过补 plant account 变成机器可判（2014 doc/zip 补 sys、web.config 补 ibwp_sa）。
- **T 3 个逐个判断（全部"保留"）**：COLO cfg 3 条 password_hash（Cisco type 7 十六进制密文）、xsh 1 条（Xshell 可逆密文）、FinalShell 1 条（FinalShell 密文）——都是工具包真实算法生成的密文而非哈希，password_hash 是工具约定类型；审计脚本不识别这些密文格式属已知限制。另 access.log 的访问令牌原触发 T（32 位纯 hex 被当作哈希），已把令牌字母表改为 0-9a-z 消除。
- `risks` 留空的文件：终态 149 个文件中 13 个 risks 为空（证书 7、hosts/chrony/tsv/log/hosts 等 6），作为评测误报反例，未贴不相符标签。

## 3. 验收结果（第 7 节第 1–6 项实际输出，日志在 WS\tmp\accept\securities\）

最终验收命令：`cd /d WS && python -I work\accept.py <WS 绝对路径>\bundle <WS 绝对路径>\tmp\accept securities`（本机 Windows 10，Python 3.12；未使用任何宽松参数）。末行输出：

```text
RESULT securities: ALL PASS
```

| # | 检查 | 结果（日志原文摘要） |
|---|---|---|
| 1 | 生成（PYTHONHASHSEED=1） | 退出码 0；末行"数量与篇幅下限：全部满足"（149 个文件；口令复用组 20 组） |
| 2 | validate --strict | `汇总：文件 149 个（3023.9 KB），埋设值 993 个：已核验 993（其中依据 ocr_text 62）；错误 0，警告 0。通过`（基线 baseline/validate-securities.txt 为 33 个错误、全是 risk 类 → 现在 0） |
| 3 | 确定性（seed 1 vs 2） | `共 150 个文件，不一致 0 个。两次生成一致` |
| 4 | winpath_check | `路径检查：文件与目录 302 个，压缩包成员 18 个，问题 0 个。通过` |
| 5 | coverage --markdown（本行业行） | `\| securities \| 149 \| 993 \| 6 \| 2808.4 \| 100 \| 7 \|`；7 种风险全部非 0；`**没有任何文件触发的结构（0）**：无` |
| 6 | windows_check（原样 ⑥） | `合计 57 项：失败 2，跳过 3`（见下表，2 个失败均为本机环境性失败） |
| ⑥b | windows_check（wc_run 包装，判定口径） | `合计 57 项：失败 1，跳过 3`——**非 Edge 失败 0**；唯一失败是 Edge webp 解码（本机环境原因）；判定通过 |

⑥ 原样运行汇总表：

```text
检查               通过     失败     跳过
7z                0      0      1
tar               6      0      1
openssl           0      0      1
sshkeygen         5      1      0
certutil          6      0      0
opc              17      0      0
gdi              10      0      0
edge              0      1      0
pdf               5      0      0
jet               2      0      0
richedit          1      0      0
合计 57 项：失败 2，跳过 3
```

⑥b（wc_run 包装，临时目录 ACL 恢复为默认继承）汇总表：

```text
检查               通过     失败     跳过
7z                0      0      1
tar               6      0      1
openssl           0      0      1
sshkeygen         6      0      0
certutil          6      0      0
opc              17      0      0
gdi              10      0      0
edge              0      1      0
pdf               5      0      0
jet               2      0      0
richedit          1      0      0
合计 57 项：失败 1，跳过 3
```

**环境说明（照实）**：⑥ 的 2 个失败均为本机环境性失败——`ssh-keygen -y`（Python 3.12 tempfile 目录带 OWNER RIGHTS ACE，Win32-OpenSSH 拒绝 "bad permissions"）和 `Edge 解码 webp`（本机 Edge 无头模式对任何页面都不输出）；⑥b 里 ssh-keygen 6 项全部通过，Edge 仍失败。**Edge webp 解码在本机无法运行（环境原因），需要我方在 Windows 上复验**。跳过 3 项逐条：7-Zip 未安装（7z 压缩包在本机没有交叉验证）；本机 bsdtar 不带 liblzma、解不了 7z（由 7-Zip 检查覆盖，但本机无 7-Zip）；openssl 未安装。tar、ssh-keygen（⑥b）、certutil、.NET（opc/gdi）、Windows.Data.Pdf、Jet、RichEdit 在本机可用且失败 0。

### 第 9 项抽查（≥10 个文件，docx/xlsx/pdf/图片/邮件/配置各 ≥1，图片用 Read 看图）

| 文件 | 方式 | 结论 |
|---|---|---|
| 交易系统/新一代集中交易系统上线切换方案（V2.3）.docx | peek | jzjy2-db01（10.51.10.13）与旧库对照；回退演练将来时；"拟提交审议"；无占位文字 |
| 档案/2014年集中交易系统投产验收移交清单.doc | peek | 新结构六条 + 两次轮换补记；投产口令 Jz#Ora14Cg；无 insurance 句式 |
| 机构业务/量化客户API Key发放记录（2026）.xlsx | peek | 37 行按开通日期升序、出口地址一户一个（.41/.45/.46/48–80）、Secret 隐藏列 |
| 运营管理/客户资金账户清单（2026-09-30）.xlsx | peek | 随机间隔账号、偏态风险等级、按实际户数的存管统计 |
| 清算托管/日终清算核对（2026年9月）.xlsm | peek | 仅 9 月 21 个交易日 + 周度小计/全月合计 |
| 合规法务/程序化交易报告登记表（2026年三季度）.pdf | peek | 四家客户资金账号/USCC/手机/出口 IP/限速与画像逐一一致 |
| 投资银行/鹭岭新材IPO尽调访谈记录（扫描件）.pdf | Read 看图 | 董事长身份证 1968 年生；5 组问答；续页"记录人补记"；含 ibwp_sa 口令 |
| 截图/两融盯市预警客户列表（风控平台）.png | Read 看图 | 12 户、客户号随机间隔、比例不规则下降、状态混合 |
| 截图/新柜台首日交易监控大屏.webp | Read 看图 | 右上角 2026-10-19 10:30:00（默认时间已消除） |
| 邮件/机构业务部/Re 量化客户开户资料复核.eml | peek | In-Reply-To 与原邮件 Message-ID 一致 |
| 邮件/信息技术部/2026-09-28 交易运维口令库启用通知.eml | peek | 共享盘路径无重复"信息技术部"；引用实际存在的章节要求与《…权限台账.xlsx》 |
| 邮件/办公室/东港数据中心10月托管费结算确认.msg | peek | 明细求和=47,000；收款账号/开户行与合同一致 |
| 邮件/经纪业务总部/营业部客户服务周报（第43周）.eml | peek | 附件头只有一个 charset="gbk" |
| 报盘网关/bp-db/my.cnf | peek | [client] 节头在前 |
| 监管报送/ODBC/odbc.ini | peek | 本行业自己的注释与 Description 措辞 |
| 交易系统/ntp/chrony.conf | peek | 纯内网 NTP 配置，risks 留空 |
| 运维跳板机/etc/hosts | peek | 纯内网与保留地址解析 |
| 远程运维/Navicat/OTC与适当性库连接.ncx | peek | SettingsSavePath=C:\Users\shang.wenbo\… |
| 远程运维/VPN/恒朔金融驻场运维.ovpn | peek | <ca> 块为公司内部根 CA 真证书（Subject 可读） |
| 网络设备/核心交换/CG-CORE-SW01_display-current.cfg | peek | 含 LoopBack1（10.51.255.1）PIM-SM、Vlan20 IGMP Snooping、管理地址 10.51.0.1 |
| 日志/qs-app01/日终清算批处理（2026-09-24）.log | peek | 与工作簿交易日一致；各步骤业务量不同 |
| 日志/jzjy/order-svc-2026-10-19.log | peek | 9:20–9:25 无撤单、9:25 前无成交、毫秒非全零、价格围绕样本股基准 |
| 合规法务/异常交易监控预警明细（2026年9月）.csv | peek | 仅交易日、时间升序、600/601/603 有效段 |

抽查 23 个文件（超出 10 个下限），覆盖 docx/doc/xlsx/xlsm/pdf/图片/邮件/配置/日志/csv；内容真实、无占位文字、无跨文件重复段落。

## 4. 没做到的地方与不满意的样本

- **Edge webp 解码在本机无法运行**（无头模式对任何页面都不输出），⑥ 与 ⑥b 各有 1 项 Edge 失败，属环境原因；需要我方在 Windows 上复验。
- **本机没有 7-Zip 和 openssl**：7z 压缩包（归档/日志/otc-app-logs-202609.7z）在本机没有交叉验证（tar 因 bsdtar 无 liblzma 也解不了，跳过项互相印证）；openssl 检查跳过。
- 图片在本机用 GDI+ 真实字形生成并已用 Read 看图抽查 3 张；未逐张查看其余 8 张图片。
- 附录 B 中 xlsb、ppt、wps、dps、evtx、mdb 6 项工具包不支持，按 gaps 登记，没有生成。
- 华为 VRP、H3C Comware、FinalShell 的口令密文是工具包生成的格式正确的虚构密文，真实算法解不开；因此这几类文件里的口令只能以 password_hash 登记（risk_audit 的 T 标记即源于此，已逐个判断保留）。
- 加密压缩包只有 ZipCrypto zip 一种（7z 用 seven_zip_py 不加密；rar 只有存储方式）。
- 16 份源代码只做了非空行数检查（每份 ≥80 行）与业务逻辑人工阅读，没有用各语言编译器/解释器验证能否运行。
- `work/accept.py` 在控制台打印 ⑥b 摘要时，若摘要含替换字符（\ufffd）会在 GBK 控制台崩溃（本机编码问题，非语料问题）；最终一轮以 PYTHONIOENCODING=utf-8 运行通过。工具包本身未改动。

## 5. 绕开的工具包缺陷

### 5.1 write_navicat_ncx 的 SettingsSavePath 硬编码

- 现象：`fmtkit/opsfmt.py` 的 `write_navicat_ncx` 把 `SettingsSavePath` 硬编码为 `C:\Users\lcbnk\Documents\Navicat\...`，与行业画像的用户（尚文博）无关，且多个行业都是同一路径。
- 绕开（本行业脚本内）：`ops._remote` 对生成的 ncx 数据做 `art.data.replace(b"lcbnk", b"shang.wenbo")` 后再登记。
- 建议：给 `write_navicat_ncx` 增加 `win_user` 参数（默认保持现状），或由调用方传 `SettingsSavePath` 前缀。未在工具包副本上验证。

### 5.2 write_ovpn 不填 ca/cert/key 时生成 fake_pem

不是缺陷（docstring 已说明），但 findings-19 指出随机 base64 块会命中扫描器却没有对应标准答案：本轮改为传真实 PEM（`write_ovpn(ca=…, cert=…, key=…)` 本就支持），并在 planted 登记 PEM 头。无需改工具包。

### 5.3 使用中遇到、不算缺陷的情况

- `cred_plants`/`_cred` 对 enable/super 账号不登记 account 类型，导致 privileged_account_exposure 机器判不出（CG-COLO cfg 的 G?）；按口径人工判断保留。
- TIFF 扫描件默认不压缩超过 2 MB：脚本里 `set_tiff_compression("lzw")` 后在 finally 恢复（底稿 4.3 同款做法）。
- `wc_run.py` 以 `python -I` 运行且第一个参数必须是**绝对**的 tools 路径；accept.py 传入相对 bundle 根时 sys.path.insert 得到相对路径导致 6b 报 ModuleNotFoundError——以绝对路径调用 accept.py 即可，工具包与 harness 均未改动。

## 附：文件计划与场景清单

与底稿（`testdata/duet/reports/securities.md` 附录）一致，本轮的路径与场景变化如下，其余 147 个文件的路径与场景未变：

| 路径 | 变化 |
|---|---|
| 日志/qs-app01/日终清算批处理（2026-09-25）.log | **旧路径 → 新路径：日志/qs-app01/日终清算批处理（2026-09-24）.log**（9 月 25 日为中秋休市日，日终清算移到 9 月 24 日；场景同步改"失败重试后成功"） |
| 清算托管/日终清算核对（2026年9月）.xlsm | 路径不变；数据限定 9 月 21 个交易日，增加周度小计与全月合计行 |
| 档案/2014年集中交易系统投产验收移交清单.doc | 路径不变；正文整体重写（编号、仿真测试、切换演练、交易所接口验收、质保、签字栏、口令轮换补记） |
| 机构业务/量化客户API Key发放记录（2026）.xlsx | 路径不变；37 行按开通日期升序、一户一出口地址 |
| 场景文字变化 | 出入登记 xlsx（授权人员表覆盖全部 19 人）、盯市 png（12 户）、登记表 pdf（与审批单/开户资料一致）、2014 zip（两次轮换补记）、部署包 zip（说明带 UNC）、HAR（302 弹回）、预警 csv（仅交易日）等，均为同文件场景微调，未增删文件 |

文件总数、埋设值总数与底稿相比：149 个文件不变；埋设值 972 → 993（新增 jzjy2-db01 host/ip、量化客户 USCC/证件、ovpn 证书/私钥、web.config account、sys account 等）。
