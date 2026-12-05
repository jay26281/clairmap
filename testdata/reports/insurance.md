# insurance（恒岳人寿）测试语料修复报告

生成脚本：`testdata/generators/insurance.py`（单位画像）+ `testdata/generators/insurance/`（office、sheets、pdfimg、text、code、ops、mailarc 七个模块与 `_util.py`）+ 共享工具 `testdata/generators/_lib/`（只读，未改动）。本轮按 `review/findings/insurance.json` 的 25 条 finding（blocker 2、major 5、minor 18）逐条修复，并对全部 148 个文件做了风险标签逐文件复查。修复由两段工作完成：第一段改了 `insurance.py`、`insurance/office.py`、`insurance/sheets.py`、`insurance/text.py`；第二段补完其余 finding 并改了 `insurance/code.py`、`insurance/ops.py`、`insurance/mailarc.py`、`insurance/pdfimg.py`。本轮全部数字与命令输出均取自 `WS\tmp\accept\insurance\` 的验收日志。

全部内容虚构。单位、人员、合作银行、医院、外包厂商、保单与客户均为编造；域名只用 `*.example`（含 `canary.example.com`），公网地址只用 192.0.2.0/24、198.51.100.0/24、203.0.113.0/24，AWS 密钥只用官方 EXAMPLE 值。

## 0. 单位画像摘要

- 单位：恒岳人寿保险股份有限公司（总公司）及江州分公司，域名 `hengyue-life.example`，AD 域 `corp.hengyue-life.example`（NetBIOS 名 HENGYUE）。
- 部门 10 个：信息技术部、运营中心（新契约、保全、核保、单证）、理赔部、个险事业部、银保部、电销中心、精算部、合规与风控部、客户服务中心、财务部。
- 人员 43 名（姓名、拼音账号、部门、岗位、工号、手机、邮箱、身份证号、分机，按固定种子生成）。
- 业务系统 17 个：核心业务系统（承保、保全、理赔）、理赔影像系统、代理人管理系统（含佣金）、个险渠道系统（恒岳展业 App 后端）、银保通前置、电销系统、再保系统、精算平台、客服系统、反欺诈平台、医疗理赔直连前置、短信平台、数据中台、反洗钱监测系统、偿付能力报送平台、AD 域、运维堡垒机。
- 网络：总公司 10.41.0.0/16，划分核心业务区 10.41.10.0/24、渠道应用区 10.41.20.0/24、外联前置区 10.41.30.0/24、数据区 10.41.40.0/24、运维管理区 10.41.50.0/24、坐席区 10.41.60.0/23、办公桌面、分公司与 VPN 地址池；互联网出口 203.0.113.32/28，银保通银行专线 198.51.100.64/27，医院直连专线 192.0.2.64/27；核心网络设备 4 台（华为、H3C、Cisco、FortiGate 风格各一）。同城灾备中心 10.42.0.0/16 经 WireGuard 互联。
- 外部单位（虚构）：外包与服务商 5 家（云帆信科、博衍医疗、讯达通信、声远智能、泰衡再保），每家在画像里固定一份统一社会信用代码与对公收款账号（`_build_vendor_accounts()`），付款明细、合同、账单只引用；合作银行 2 家（澜川银行、江州农商银行）；直连医院 1 家（临澜市中心医院）。
- 共享名册：代理人 46 人（`AGENTS`，工号、营业部、证件、工资卡与佣金分项）、外包驻场 12 人（`ONSITE`，证件与 VPN 账号）、营业部联系人 12 人（`AGENCY_CONTACTS`），佣金核算表 / 发放明细截图 / 新契约清单 / VPN 清单 / 驻场登记表 / 冲刺课件只引用，不再各自生成。
- 保单号统一函数 `policy_no()`：15 位（8806 + 年后两位 + 月两位 + 7 位流水），理赔申请书、新契约清单、日终日志、批改脚本一律用它。
- 产品 7 款（终身寿、重疾、百万医疗、年金、定期寿、意外、万能两全）。
- 时间线：2017 年 3 月银保通一期上线（澜川银行），2018 年 10 月新一代核心业务系统上线；2026 年 3—11 月：6 月 5 日医疗直连上线，7 月 18 日晚核心系统保全模块升级并做核心库切换（主库由 hy-core-db02 / 10.41.10.13 切到 hy-core-db01 / 10.41.10.12，旧库只读保留到 9 月底），8 月江州农商银行接入银保通（8-10 起联调、8-24 投产），9 月年度信息安全检查，10 月三季度偿付能力报送与电销质检，11 月再保账单与客户信息保护宣传月。各文件的核心库地址、口令年份（Hy#Core2018、HyOra#Sys2018、BankFep@2017、Hy-AD#Adm!2026 等）按这条时间线统一。
- 共用口令 15 组，生成时统计出 14 个跨 ≥3 种格式的口令复用组。

## 1. 数量统计

文件 148 个，埋设值 1250 个，口令复用组 14 个。行业目录合计 3514.3 KB（validate 口径），单文件均 ≤ 2 MB。

### 按格式（format）

docx 5、docm 1、doc 1、xlsx 6、xlsm 1、xls 1、et 1、ods 1、pptx 2、pptm 1、odp 1、odt 1、ofd 1、pdf 5、png 4、jpg 3、bmp 1、gif 1、tif 1、webp 1、log 6、eml 6、msg 1、zip 4、7z 1、rar 1、tar 1、tgz 1、gz 1、bz2 1、xz 1、netdev 4、cfg 2、conf 2、ini 1、properties 1、env 1、toml 1、yaml 2、json 1、xml 3、csv 2、tsv 1、txt 3、md 1、rst 1、adoc 1、html 1、mht 1、rtf 1、java / py / go / c / cs / php / rb / rs / kt / ts / vue / sh / ps1 / bat / vbs / sql 各 1、har 1、postman 1、openapi 1、ipynb 1、tf / tfvars / tfstate 各 1、rdp / ovpn / wireguard / ssh_config / tnsnames / odbc_ini / securecrt / xsh / mobaxterm / finalshell / ncx 各 1、crt / cer / der / pem / key_pem / key_openssh / p12 / pfx / jks / ppk / ssh_pub / authorized_keys / known_hosts 各 1、kdbx 1、sqlite 1、vsdx 1、drawio 1、reg 1、plist 1、binary 1、noext 1。

### 埋设值按实体类型

| 实体类型 | 个数 | 实体类型 | 个数 |
|---|---:|---|---:|
| phone | 220 | person | 231 |
| id_card | 84 | bank_card | 54 |
| account | 134 | credential | 139 |
| ip | 114 | host | 71 |
| password_hash | 32 | access_key | 18 |
| url | 26 | email | 34 |
| organization | 29 | business_system | 15 |
| certificate | 6 | cidr | 12 |
| connection_string | 7 | domain | 6 |
| uscc | 6 | department | 5 |
| private_key | 3 | mac | 4 |

### 7 种风险（声明该风险的文件数）

| 风险 | 文件数 |
|---|---:|
| plaintext_credential | 94 |
| password_reuse | 71 |
| privileged_account_exposure | 46 |
| default_or_weak_password | 30 |
| bulk_pii_exposure | 21 |
| external_reference_honeytoken | 11 |
| sensitive_hidden_content | 10 |

### 28 个特征（声明该特征的文件数）

doc_properties 29、non_utf8_encoding 12、key_path_config 8、unc_path 8、password_required 8、merged_cells 6、attachment 4、comment 4、speaker_notes 4、embedded_image_ocr 3、hidden_column 2、hidden_row 1、hidden_sheet 2、hidden_slide 2、hidden_text 2、macro_flag 3、multi_row_header 2、large_table 2、external_image 2、pdf_uri_action 2、revision 2、very_hidden_sheet 1、image_only_pdf 1、extension_mismatch 1、nested_archive 1、gbk_filename 1、external_template 1、pdf_launch_action 1。

### gaps（工具包不支持、未生成的附录 B 条目）

- xlsb：BIFF12 二进制工作簿没有可用的写入器
- ppt：PowerPoint 97 二进制记录树无生成工具
- wps / dps：WPS 二进制格式没有公开规范，也无法验证
- evtx：分块 + BinXML 模板的二进制格式，带 CRC，没有写入工具
- mdb：Jet / ACE 格式未公开，没有写入工具

## 2. 修复记录

两种修法的选择：finding 给出"去掉标签 / 补足内容"两选的，按文件业务性质选——名单 / 清单 / 台账 / 日志原文类补足真实内容，合同 / 单一案件 / 统计汇总类去掉标签。逐条如下：

| id | severity | 处理 | 改了什么（脚本文件与函数） | 怎么验证的 |
|---|---|---|---|---|
| insurance-01 | blocker | 已修 | 13 个无外链文件的 `external_reference_honeytoken` 全部去掉：`office.py` 无（第一段已改 vsdx、hosts、fw 日志）；`text.py` `_configs`(appsettings.json)、`_rsyslog`；`code.py` `_ts`(request.ts)、`_go`(main.go)；`ops.py` `_opsconn`(tnsnames)、`_keys`(med-gw pem/p12、portal der、core-portal pfx、bastion known_hosts) | risk_audit `X>` 0；validate 0 错误 |
| insurance-02 | blocker | 已修 | 名单类补足 ≥10 人份：`sheets.py` `_seat_roster_et`(42 名坐席名册，第一段)；`pdfimg.py` `_vendor_vpn_list`(改用 ONSITE 12 人)、`_table_commission`(AGENTS 前 12 行)、`_table_bank_txn`(12 行)、`_scan_id_copies`(ONSITE 12 人)；`text.py` `_bfep_trade_log`(5 条验签失败原始报文 × 4 类标识)；`code.py` `_sql`(sys_user 加 mobile 列，18 个手机号)；天然少数人的去掉标签：`pdfimg.py` `_claim_material_scan`、`_scan_death_claim`；`mailarc.py` 再保账单 msg、`office.py` 偿付能力 docx / 灾备 odt / 反洗钱 ofd、`sheets.py` 理赔时效 xlsm / 付款 xls（第一段） | risk_audit `B>` 0；bulk_pii 21 个文件全部 ≥10 个不同个人标识 |
| insurance-03 | major | 已修 | `sheets.py` `_cs_tickets`（第一段）：42 条摘要按 7 类工单逐条写成不同业务情节，处理人 6 人，工单号 / 时间不规则 | peek 看到逐条不同的投诉、理赔进度、续期扣款摘要；validate 0 错误 |
| insurance-04 | major | 已修 | `text.py` `_cashflow_fields_tsv`（第一段）：重写为真实字段字典（30 个基础字段 + 10 个现金流项目 × t=0..14，类型 / 单位 / 样例值 / 取数口径一致） | 文件 180 行，样例值与类型匹配；validate 0 错误 |
| insurance-05 | major | 已修 | `text.py` `_eod_batch_log`（第一段）：按真实作业顺序重写 15 个步骤，累计 = 本步骤已处理之和，各步骤告警按业务写，补齐 00:58—01:52 的记账汇总 / 报送抽数 / RMAN 备份 / 校验 | 文本抽查步骤序列与时间线连贯；validate 0 错误 |
| insurance-06 | major | 已修 | `sheets.py` `_outsourcing_payment_xls`（第一段）：付款摘要按厂商分工（云帆 = 驻场 / 影像 / 展业；讯达 = 短信通道按月；声远 = 外呼线路 / 质检授权；博衍 = 2025-12 直连调研一笔），同一合同多期共用合同号；本轮改为引用画像里每家固定的 uscc / 收款账号 | peek 付款明细：合同号复用、备注与月份一致；validate 0 错误 |
| insurance-07 | major | 已修 | `office.py` `_legacy_doc`（第一段）：移交清单重写为"签收单"式条目（交付明细 / 交接方式 / 培训与遗留），不再与其他行业共用"三、账号移交……厂家建议……自行修改口令"骨架；口令改为 2018 年份的 Hy#Core2018（画像 `PW["core"]`），账号台账批注的 SYS 口令同步改 HyOra#Sys2018、上线年份统一 2018 | peek 正文：签收单条目独立、口令 2018 年份；跨行业骨架句不再出现 |
| insurance-08 | minor | 已修 | `mailarc.py` 2017 年银保通 zip：专线地址表补 7 列（银行、对端地址、我方前置机、带宽、开通日、联系人、电话），新增"一期投产确认.txt"；口令沿用画像 BankFep@2017 | 解包看到完整 csv 表头与数据行 |
| insurance-09 | minor | 已修 | `office.py` `_security_report`（第一段）：高风险数改 7、"HYCORE 部署在 hy-core-db02（10.41.10.13）"、删除 / 插入修订改写为切换前后地址、批注时间改北京时间 09:10 | peek 正文与修订；validate 0 错误 |
| insurance-10 | minor | 已修 | `pdfimg.py` `_core_contract`：总价改 466.0 万元（分项 46×32k + 18×32k + 72×26k + 380k + 12×30k = 466 万，表加金额列），"完成上线"改"计划于 2026 年 7 月上线"；乙方 uscc / 收款账号改用画像固定值 | peek 合同文本：总价与分项一致、时态正确 |
| insurance-11 | minor | 已修 | `pdfimg.py` `_assessment_report`：删"（虚构）"；H-01 涉及资产改 hy-core-db02（10.41.10.13，测评时主库）；H-03 改"银行渠道账号沿用 2017 年一期上线时的初始口令"（江州农商尚未接入）；总体结论删"与医院专线" | peek 文本；validate 0 错误 |
| insurance-12 | minor | 已修 | `office.py` `_it_review_pptx`（第一段）：截图时间 2025-12-31 17:00、备注改"只在 Excel 账号台账里有"、AD 轮换改一年、核心库备注"2018 年上线至今未改" | peek OCR 与备注；validate 0 错误 |
| insurance-13 | minor | 已修 | `pdfimg.py` `_table_commission`：工号 / 姓名 / 营业部 / 卡号 / 实发取 `AGENTS` 前 12 行（与佣金核算表同源）；场景改"核对发放明细" | Read 看图：12 行与名册一致，末行数据库账号 |
| insurance-14 | minor | 已修 | `pdfimg.py` `_terminal_image_backup` 场景改"上线后第 10 天（6 月 15 日）"；`_sticky_note` 场景改"桌面便签软件贴着口令，拍照留存"；`_scan_id_copies` 改用 ONSITE 名册（沈一鸣用自己的手机号）；`_scan_death_claim` 受益人出生年份与关系相符（配偶 1960、长子 1979、长女 1986） | Read 看登记 jpg；peek 受益人 tif 的 ocr_text |
| insurance-15 | minor | 已修 | `text.py` `_zhanye_access_log`：submit / face 改 POST，UA 混合（Android / iOS / Firefox / iPhone Safari），令牌只在第 59 / 175 行（含标记行的物理行号）`/admin/verify/list` 上，来源混合公网文档段与分公司段 | findstr 核对 POST / UA / 令牌行号 |
| insurance-16 | minor | 已修 | `text.py` `_vpn_log`（第一段）：场景改"上线后第二天"，客户端来源改用 192.0.2 / 198.51.100 文档段（排除自身出口段） | 抽取文本核对 src 字段；validate 0 错误 |
| insurance-17 | minor | 已修 | `office.py` `_bfep_approval`（第一段）：一事一单、联调记录最后更新 8 月 21 日、投产前检查事项改表格（含"未完成"项）、落款带三个日期、宏说明换本行业说法；本轮 `ops.py` `_netdev` 外联路由器配置补 Gi0/0 `ip access-group BANK-LINE-IN in`（放行 10.41.30.21 的 8443 / 22）与 `router bgp 64512`（邻居 198.51.100.70/.74），与审批单检查清单和巡检手册口径一致 | Read 配置文件第 26—52、63—69 行 |
| insurance-18 | minor | 已修 | `sheets.py` `_new_policy_list`（第一段）：N15 批注行回访结果改"转二次回访"，关系 / 渠道 / 险种按权重抽取、保单号 `policy_no()` 15 位、生效日随承保推进 | peek 工单 / 清单：批注与值一致；保单号与其他文件同格式 |
| insurance-19 | minor | 已修 | `mailarc.py` 保全批改 zip：`apply_changes.py` 重写为真实批改逻辑（cx_Oracle 连接、按批改项调用 `pkg_pos.*` 存储过程、写回执 receipt），changes.csv 6 行真实批改数据，保单号统一 `policy_no()` 格式 | 解包读脚本与 csv |
| insurance-20 | minor | 已修 | `sheets.py` `_claim_timeliness_xlsm`（第一段）：平均时效由 5 日内结案率推出（必然吻合），直连占比 6 月起逐月上升（31%→73%），宏按案件类型分组汇总并去掉元信息注释 | 抽取文本核对数值关系；validate 0 错误 |
| insurance-21 | minor | 已修 | `office.py` `_uw_rules`（第一段）：核保规则 docx 的 risks 清空（uw_rule_admin 是测试环境维护账号，无口令）；本轮 `ops.py` `_keys`：CA 证书 crt / cer 的 risks 清空（pki-admin 只是主题邮箱本地部分，note 已改写） | risk_audit 无对应 `G>`/`G?` 异常；validate 0 错误 |
| insurance-22 | minor | 已修 | 选择的修法：名单 / 会议 / 演练类补足人数，天然少数人的去掉——偿付能力 docx 改 `password_reuse`（第一段）、灾备 odt 补 11 人联系人表（第一段）、个险 pptm 联系人页改 12 人（第一段）、反洗钱 ofd 去标签（第一段）、VPN 清单 pdf 改 12 人（本轮） | risk_audit `B>` 0；各文件 ≥10 个不同个人标识或 risks 已清 |
| insurance-23 | minor | 已修 | `ops.py` `_keys`：known_hosts 的 zhanye 条目改用独立生成的主机密钥（不再复用戚文博用户密钥）；ovpn 内嵌 `<ca>` 改传真实根 CA 的 PEM（同一文件种子重新生成同一张证书），`cert=False / key=False`（口令认证），tls-auth 用合法静态密钥；`证书导入口令（勿外传）.txt` 到期时间改用证书 meta 的实际 not_after | 解包 ovpn 看到 `MII…` 真实证书块；比对登记表到期日期 |
| insurance-24 | minor | 已修 | `office.py` `_tsr_qc_pptx`（第一段）：违规类型表补 5 行并加合计列（合计 190 = 严重 23 + 一般 167），备注改"四通里有三通是新人" | peek 表格与备注；validate 0 错误 |
| insurance-25 | minor | 已修 | `sheets.py` `_seat_roster_et`（第一段）：排班表 42 名坐席分 4 组按周轮换并加坐席名册页（规模与域控截图 186 账号对齐）；`_mortality_ods`（第一段）：经验/行业列可由前四列算出、女性 30—50 岁发生率高于男性 | Read 排班表 / ODS 抽取文本 |

### 跨行业相似项

| 路径对 | 判断 | 处理 |
|---|---|---|
| insurance `档案/2018年核心业务系统上线移交清单.doc` ↔ securities `2014年集中交易系统投产验收移交清单.doc` | 复核认定：不是整段照抄（业务内容各自不同），但属于同一句式骨架换名词（"三、账号移交：数据库……厂家建议……自行修改口令"），且两份历史文件口令都带 2023 | 照抄换名处理：重写为本行业自己的"上线移交签收单"（档案编号、交付明细、环境与账号交接方式、密封信封、培训与遗留、签章栏），口令改 2018 年份的 Hy#Core2018 并与画像里"至今未改"的复用口令同值（insurance-07 同一条） |

`review/cross-industry-evidence.json` 里本行业只有这一条 shared/similar。

### findings 之外顺带修的问题

- 时间线统一：画像新增 `CORE_DB_OLD_IP` 与 core 系统的 db_host / db_old_host 字段，`sheets.py` 账号台账、`office.py` 交接说明、`text.py` 数据中台 README、`pdfimg.py` 等保摘要、`ops.py` tnsnames 全部按"2018-10 上线 → 2026-07-18 切换"同一口径引用。
- 实体一致性：五家外部单位的统一社会信用代码与对公收款账号在画像里各固定一份（`_build_vendor_accounts()`），付款明细、外包合同、再保账单只引用；代理人 / 驻场 / 营业部联系人三份共享名册同上。
- 值类型修正：`bfep_pack.c` 的 MAC 密钥 planted 由 credential 改为 access_key；`id_ed25519.pub` 的 qi.wenbo 个人账号不再标高权限。
- 顺带修正：access.log 的 Chrome UA "126.0.0.0" 会被 validate 当作非保留 IPv4，UA 改用 Firefox；`_core_contract` 移除未用的 rng；`pdfimg.py` 补 `import datetime`。

### 风险标签复查（全部 148 个文件）

判定口径见 `WS\work\notes\insurance-fix.md`（external 仅看五类外链特征；bulk ≥10 个不同个人标识；privileged 按本行业明确名单；加密容器本身不算明文凭据）。`python -I work\risk_audit.py bundle insurance` 最终输出 `files=148 flags={'G?': 13, 'T': 3}`：`B>`/`B<`、`X>`/`X<`、`P>`/`P<`、`H>`/`W>` 全部为 0。

- external_reference_honeytoken：去掉 13 个（vsdx 拓扑、hosts、fw 流量日志、appsettings.json、rsyslog.conf、request.ts、main.go、tnsnames.ora、med-gw 证书链与 p12、portal der、core-portal pfx、bastion known_hosts）；补上 3 个（reins ERRORLOG 的 `\\hy-bak01\reins\log`、口令库启用通知 eml 的 `\\hy-fs01\...`、V7.3 升级包 deploy.bat 的 `\\10.41.10.35\release`，三者都声明了 unc_path）；保留 8 个真外链（html 外链图片、自查 eml 跟踪像素、坐席补丁 PDF 的 Launch/URI、5 个含 UNC / 远程模板的文件）。最终 11 个。
- bulk_pii_exposure：补足到 ≥10 人份 9 个（坐席排班表 42 人、个险冲刺 pptm 12 人、灾备 odt 11 人、VPN 清单 12 人、佣金 bmp 12 行、银保通截图 12 行、身份证登记 12 人、bfep 日志 20 个标识、init_agentdb.sql 18 个手机号）；去掉 10 个（理赔时效 xlsm、付款 xls、偿付能力 docx、反洗钱 ofd、再保账单 msg、外包合同 pdf、理赔扫描 pdf、受益人 tif、客服工单导出未变保留 42 人、理财类天然少数人等，以 manifest 现值为准）。最终 21 个。
- plaintext_credential：补上 3 个（等保测评 pdf 的 admin888、年度检查自查 eml 的 Hy@123456 与 admin888、灾备 odt 批注的 admin/password）；加密容器改标 password_reuse（偿付能力 docx、外包合同 pdf）。最终 94 个。
- privileged_account_exposure：去掉 17 个（银行渠道 / 服务集成账号 bfep_jzrcb、bfep_lcb、hyrs_notify、svc_deploy、svc_qc、print_svc×2、pos_batch、afp_rule、yf_kemy、yf-*、seat、med_link、演示代理人工号 A9999001×2、qi.wenbo 个人公钥、uw_rule_admin、CA 主题邮箱 pki-admin、银行侧通道账号等）；保留 core_app、netops、netadmin、zy_svc、bfep、reins_app、agent_admin、img_admin、sms_admin、sysadmin、root 授权文件、KeePass 主口令（库内含域管理员口令）等 13 个经人工判断成立文件的标签（机器 G? 的 13 条逐个判断记录见工作笔记）。最终 46 个。
- sensitive_hidden_content、default_or_weak_password：`H>`/`W>` 全程为 0，未动。
- `T`（埋设值类型与取值形状）3 个文件保留并说明：外联路由器 cfg 的 3 个 Cisco type 7 密文、Xshell xsh 的口令字段、FinalShell json 的 password 字段——均为真实算法的可逆密文（真实格式），审计脚本的白名单正则不认识这三种格式，validate 与 windows_check 都能核验明文，不是标注错误。其余 T（bfep_pack.c 的 MAC 密钥）已把类型改为 access_key 归零。

## 3. 验收结果（第 7 节第 1—6 项）

在 WS 下运行 `python -I -X utf8 work\accept.py <WS>\bundle <WS>\tmp\accept\insurance insurance`，最终轮完整输出：

```text
== insurance
[OK ] 1 generator                              rc=0  46s
[OK ] 2 validate --strict                      rc=0  汇总：文件 148 个（3514.3 KB），埋设值 1250 个：已核验 1250（其中依据 ocr_text 121）；错误 0，警告 0。通过
[OK ] 3 determinism (seed 1 vs 2)              rc=0  共 149 个文件，不一致 0 个。两次生成一致
[OK ] 4 winpath_check                          rc=0  路径检查：文件与目录 298 个，压缩包成员 20 个，问题 0 个。通过
[OK ] 5 coverage (single industry)             rc=0  | insurance | 148 | 1250 | 6 | 3261.8 | 100 | 7 | ‖ **没有任何文件触发的结构（0）**：无
[FAIL] 6 windows_check (raw)                   rc=1  合计 56 项：失败 2，跳过 3
[OK ] 6b windows_check (normal-ACL temp dirs)  rc=0  合计 56 项：失败 1，跳过 3 | other failures: 0
RESULT insurance: ALL PASS
```

与基线对比：`baseline/validate-insurance.txt` 错误 29 个（全是 risk 类）→ 现在 0 错误 0 警告。

windows_check ⑥（原样运行）汇总表：

```text
检查         通过   失败   跳过
7z             0      0      1
tar            6      0      1
openssl        0      0      1
sshkeygen      5      1      0
certutil       6      0      0
opc           16      0      0
gdi           10      0      0
edge           0      1      0
pdf            5      0      0
jet            2      0      0
richedit       1      0      0
合计 56 项：失败 2，跳过 3
```

⑥ 的 2 个失败均为本机环境性失败：`ssh-keygen -y` 因 Python 3.12 tempfile 目录带 OWNER RIGHTS ACE 被 Win32-OpenSSH 拒绝（bad permissions）；Edge 无头模式对本机任何页面都不输出（webp 解码无结果）。

windows_check ⑥b（`work\wc_run.py` 包装，临时目录 ACL 恢复为默认继承）汇总表：

```text
检查         通过   失败   跳过
7z             0      0      1
tar            6      0      1
openssl        0      0      1
sshkeygen      6      0      0
certutil       6      0      0
opc           16      0      0
gdi           10      0      0
edge           0      1      0
pdf            5      0      0
jet            2      0      0
richedit       1      0      0
合计 56 项：失败 1，跳过 3
```

⑥b 中除 Edge 外失败为 0（ssh-keygen 恢复正常，6 项全部通过）。**Edge webp 解码在本机无法运行（Edge 无头模式不输出），需要我方在 Windows 上复验**。

跳过项（⑥ 与 ⑥b 相同）：7z（本机未安装 7-Zip）、tar 解 7z（本机 bsdtar 不带 liblzma，解不了 LZMA2 的 7z，本应由 7-Zip 检查覆盖，但本机没有 7-Zip，因此 7z 压缩包在本机没有交叉验证）、openssl（本机未安装 openssl，证书类检查由 certutil 覆盖）。其余 tar、ssh-keygen、certutil、.NET（opc/gdi）、Windows.Data.Pdf、Jet、RichEdit 在本机可用且失败 0。

### 第 9 项抽查（12 个文件，覆盖要求的全部类别）

| 文件 | 类别 | 结论 |
|---|---|---|
| 档案/2018年核心业务系统上线移交清单.doc | docx/doc（老格式） | 重写后的签收单条目完整、句式独立、口令 2018 年份、实体与画像一致 |
| 客户服务中心/客服工单导出（2026年10月）.xlsx | xlsx | 42 条摘要逐条不同且符合业务，处理人 6 人，保单号 15 位统一 |
| 合同/核心系统外包开发合同（云帆信科2026）（加密）.pdf | pdf（加密，用口令打开） | 总价 466.0 万与分项之和一致，"计划 7 月上线"时态正确，乙方代码 / 账号取画像固定值 |
| 扫描件/外包驻场人员身份证信息登记（扫描）.jpg | 图片（扫描） | Read 看图：12 人证件与手机号独立，沈一鸣不再与柯明远同号，印章与登记人齐全 |
| 截图/代理人佣金系统发放明细截图.bmp | 图片（表格截图） | Read 看图：12 行工号 / 姓名 / 营业部 / 卡号 / 实发与 AGENTS 名册一致，末行数据库账号 |
| 扫描件/身故理赔受益人信息确认书（CL2026101100062）.tif | 图片（ocr_text 核对） | 配偶 1960 / 长子 1979 / 长女 1986，出生年份与关系相符；risks 已清空 |
| 邮件/信息技术部/2026-09-30 运维口令库启用通知.eml | 邮件 | 头部 / 正文 / 签名完整，UNC 路径与主口令与 kdbx 一致 |
| 网络设备/外联前置区/HY-EXT-RTR01_running-config.cfg | 配置（网络设备） | Gi0/0 挂 BANK-LINE-IN（放行前置机 8443/22）、BGP 邻居与审批单 / 巡检手册口径一致 |
| 日志/zhanye-nginx/access.log | 日志 | submit / face 为 POST，四种 UA 混合，令牌只在两行 /admin/ 请求上，物理行号与 manifest 一致 |
| 远程运维/VPN/恒岳人寿外包远程运维.ovpn | 运维配置 | `<ca>` 块为真实 X.509 证书（DER 以 30 82 开头），不再有随机 PEM 块 |
| 银保部/历史资料/2017年银保通一期验收资料.zip | 压缩包（GBK 文件名） | 专线地址表 7 列齐全，投产确认与 2017-03-24 时间线一致 |
| 运营中心/保全/保全批改批量脚本说明.txt | 压缩包（扩展名伪装） | apply_changes.py 有真实批改逻辑与回执，changes.csv 6 行真实数据，保单号 15 位 |

结论：内容真实、无占位文字、无重复段落；场景与画面 / 数值一致。

## 4. 工具包缺陷（绕开情况，未改 `testdata/tools/`）

- accept.py（验收工具，包外）的两点观察，供合并时参考：① 6b 判定用日志行首"失败"匹配，而 windows_check 在 GBK 控制台输出中文，读回时可能因编码判断不到失败行——本轮以人工核对 ⑥b 日志原文为准（失败仅 Edge 1 项）；② accept.py 自身用 `python -I` 启动时 stdout 为 GBK，打印含 U+FFFD 的摘要会 UnicodeEncodeError，需加 `-X utf8` 运行。语料侧本轮未发现需要绕开的 fmtkit 缺陷（上一轮报告的 4.1—4.3 缺陷已由工具包修正或不再影响本行业，未再使用绕开写法）。

## 5. 没做到的地方

- windows_check 的 7z、tar 解 7z、openssl 三项在本机跳过（未安装 7-Zip / openssl，bsdtar 无 liblzma）；7z 压缩包在本机没有交叉验证。
- Edge webp 解码在 ⑥ 与 ⑥b 均失败（本机 Edge 无头模式不输出），无法在本机验证，需在 Windows 上复验。
- ⑥ 原样的 ssh-keygen 失败是本机 tempfile ACL 环境问题（⑥b 已通过），不是语料问题。
- 华为 VRP、H3C Comware、FinalShell 的口令密文是工具包生成的格式正确的虚构密文；Cisco type 5/7/9、FortiOS ENC、SecureCRT、Navicat、Xshell 用真实算法。二者都不能在本机用厂商工具解开。
- 附录 B 中 xlsb、ppt、wps、dps、evtx、mdb 6 项工具包不支持，按 gaps 登记，未生成。
- accept.py 未加 `--findings`（insurance 是 duet 行业，第 8 项 check_findings 不适用）。
- 未修改 `testdata/tools/`、`testdata/generators/_lib/`、其他行业的任何文件；`review/findings/insurance.json` 未改动。

## 附：文件计划与场景清单（本轮最终 manifest 全量 148 条）

| # | 路径 | format | 场景 |
|---:|---|---|---|
| 1 | 信息技术部/2026年度信息安全检查方案与整改报告.docx | docx | 合规与风控部信息安全合规专员晏子健 2026 年 9 月牵头编写、信息技术部部长宋景川修订的年度信息安全检查报告，数据库管理员秦朗在批注里写出了核心库 SYS 口令 |
| 2 | 运营中心/核心系统保全批处理运维交接说明（夏婉清→万子豪）.docx | docx | 信息技术部核心系统运维工程师夏婉清 2026 年 7 月保全模块升级后转岗前写给万子豪的批处理交接说明，核心库口令写成了隐藏文字，正文贴了一张批处理服务器命令行截图 |
| 3 | 银保部/银保通新增合作银行接入审批单-江州农商银行-202608.docm | docm | 银保部银保通运维支持蓝天佑 2026 年 8 月为江州农商银行接入银保通前置填写的带宏审批单（8 月 4 日申请、8 月 21 日补记联调记录），开通信息栏写了银行侧登录账号沿用至今的初始口令 |
| 4 | 精算部/2026年第三季度偿付能力报告编报计划（加密）.docx | docx | 精算部偿付能力专员訾凯 2026 年 9 月底编制的三季度偿付能力报告编报计划，含未披露的充足率测算，按总精算师要求用 Word 口令加密后发给编报小组 |
| 5 | 理赔部/医疗理赔直连接口说明V2.1（临澜市中心医院）.docx | docx | 信息技术部夏婉清编写、架构师程立航 6 月 5 日上线前以修订模式更新的医疗理赔直连接口说明，修订痕迹同时保留了联调期旧口令与上线后新口令，发给了临澜市中心医院信息科和博衍医疗 |
| 6 | 运营中心/核保规则说明（2026版）.docx | docx | 运营中心核保师尚青 2026 年 3 月整理、鲁海鹰审定的 2026 版个人寿险核保规则说明，向各渠道下发前定稿 |
| 7 | 信息技术部/汇报材料/2025年度信息科技工作总结与2026年规划.pptx | pptx | 宋景川 1 月年度工作会上的信息科技汇报，讲稿备注和一张隐藏页里留有影像 NAS、域管理员和网络设备口令 |
| 8 | 电销中心/2026年三季度电销质检报告.pptx | pptx | 电销中心质检主管栾宇 2026 年 10 月中旬在季度经营分析会上汇报的三季度电销质检报告，违规类型表合计 190 通与概况一致 |
| 9 | 个险事业部/2026年四季度个险冲刺启动会（宏版·倒计时）.pptm | pptm | 邬建平在 9 月 28 日个险四季度冲刺动员会上放映的 pptm，宏驱动倒计时页，联系人页列出六个营业部经理与内勤、事业部支持和厂家的手机，会后发给了全体代理人 |
| 10 | 档案/2018年核心业务系统上线移交清单.doc | doc | 2018 年新一代核心业务系统上线时云帆信科项目组签署、档案室保存至今的 Word 97 格式移交签收单，2026 年年度检查调阅档案时发现里面写着核心库应用账号的初始口令，且该口令至今未改 |
| 11 | 合同/短信平台年度服务合同（讯达通信2026）.rtf | rtf | 信息技术部闵浩然 2026 年 1 月从合同管理系统导出的短信通道年度服务合同 RTF 文本，第三条写着通道接口初始口令 |
| 12 | 应急预案/核心业务系统同城灾备切换演练预案.odt | odt | 信息技术部数据库管理员秦朗 2026 年 5 月用 LibreOffice 起草的核心系统同城灾备切换演练预案，联系人表列出 11 个角色的手机号，网络安全工程师戚文博在存储一段批注里写出了出厂口令 |
| 13 | 培训/展业App与客户信息保护培训.odp | odp | 濮丽娟为 11 月新人岗前培训做的 ODP 课件，讲者备注里顺手记下了培训教室的访客 Wi-Fi 口令 |
| 14 | 公文/关于开展2026年反洗钱客户身份资料专项检查的通知.ofd | ofd | 11 月 3 日总公司办公室发文、江州分公司在公文系统下载的 OFD 通知，部署反洗钱客户身份资料专项检查 |
| 15 | 运营中心/2026年9月新契约保单清单（回访与佣金核对）.xlsx | xlsx | 运营中心新契约专员温雅 10 月初从核心业务系统导出的 9 月新契约保单清单，含投保人身份证、手机和扣款卡号，邮件发给个险事业部和银保部做回访与佣金核对，卡号列只是被隐藏 |
| 16 | 信息技术部/重要业务系统账号台账（2026版）.xlsx | xlsx | 年度检查要求废止的 Excel 账号台账，戚文博维护、杭晓蕾 4 月底复核，口令列在隐藏表，云 AK/SK 藏在 veryHidden 表 |
| 17 | 个险事业部/2026年8月代理人佣金核算表.xlsx | xlsx | 个险事业部佣金核算专员车晓燕 9 月初从代理人管理系统导出、加工后交财务部萧敏发放的 8 月佣金核算表，身份证与工资卡号两列被隐藏 |
| 18 | 合规与风控部/反欺诈重点关注名单（2026Q3）.xlsx | xlsx | 合规与风控部反欺诈分析师简宁 2026 年 10 月整理的三季度反欺诈重点关注名单，表尾隐藏行里放着反欺诈平台账号，供理赔调查员临时查询 |
| 19 | 理赔部/理赔时效统计（2026年1-9月）.xlsm | xlsm | 理赔部经理骆振东 10 月为季度经营分析会准备的理赔时效统计带宏工作簿，宏按案件类型汇总 1—9 月的件数与加权时效 |
| 20 | 客户服务中心/客服工单导出（2026年10月）.xlsx | xlsx | 客户服务中心工单专员农家豪 11 月初从客服系统导出的 10 月工单（42 条，投诉、理赔进度、续期扣款等各类型的处理摘要逐条不同），录音列直接链接到坐席区录音服务器共享目录 |
| 21 | 银保部/合作银行网点与客户经理名单（2026年11月）.xlsx | xlsx | 银保部银保渠道经理储佳怡 11 月按银行报送汇总的网点与客户经理名单，用于在银保通前置控制可出单的柜员号 |
| 22 | 财务部/2025年度信息化外包与通道服务付款明细.xls | xls | 年审会计师要求提供信息化外包付款流水，应超 2026 年 1 月从财务系统导出的老版 xls，35 笔付款对应 8 份合同，列有四家外包与通道供应商的收款账号和信用代码 |
| 23 | 电销中心/2026年11月坐席排班表.et | et | 电销中心坐席班长宫月用 WPS 表格排的 11 月坐席班表：42 名坐席分 4 个班组按周轮换早晚班，名册页有每名坐席的手机，表尾写了新坐席的统一初始口令 |
| 24 | 精算部/经验发生率假设表（2026版，LibreOffice）.ods | ods | 精算部精算分析师冷雪 2026 年 4 月用 LibreOffice 维护的重疾经验发生率假设表，隐藏工作表记着精算平台取数账号 |
| 25 | 信息技术部/网络拓扑/恒岳人寿数据中心网络拓扑（2026Q3）.vsdx | vsdx | 三季度保全升级后戚文博重画的数据中心 Visio 拓扑，核心交换机图元的形状数据字段带出了 SNMP 写团体名 |
| 26 | 信息技术部/网络拓扑/外联前置区逻辑图.drawio | drawio | 银保部蓝天佑为江州农商银行接入画的外联前置区逻辑图（draw.io 双页），银保通前置节点属性里留了银行侧初始口令 |
| 27 | 合同/核心系统外包开发合同（云帆信科2026）（加密）.pdf | pdf | 信息技术部架构师程立航 3 月与云帆信科签订的 2026 年核心系统外包合同电子版（总价 466.0 万元与分项金额一致），按合同管理要求加密后发给乙方 |
| 28 | 合规与风控部/2025年度核心业务系统等级保护测评报告（摘要）.pdf | pdf | 晏子健 1 月根据测评机构正式报告摘编的核心系统等保测评摘要（测评时主库仍是 hy-core-db02，江州农商银行尚未接入），高风险问题一栏写明了涉事主机和仍在用的出厂口令 |
| 29 | 信息技术部/运维手册/坐席终端补丁与录音插件更新指引.pdf | pdf | 信息技术部运维工程师万子豪 8 月编写的坐席终端补丁指引 PDF，Launch 链接直接指向共享目录里的补丁脚本和插件安装程序 |
| 30 | 理赔部/影像归档/重疾理赔案件材料（CL2026091800417，扫描件）.pdf | pdf | 理赔部影像录入员符晓 9 月 18 日扫描归档的一件重大疾病理赔材料，含出院记录和理赔申请书，影像同步到理赔影像系统时另存了一份 PDF |
| 31 | 信息技术部/外包与合作方VPN账号开通清单（2026年7月）.pdf | pdf | 信息技术部戚文博 7 月保全升级前给 4 家外包与合作方的 12 名驻场人员逐人开通 VPN 后导出的账号清单，全部账号用同一个初始口令 |
| 32 | 截图/核心库连接排查截图（保全升级后）.png | png | 夏婉清 7 月 19 日保全升级后排查批单数量时截的命令行窗口，sqlplus 命令行里带着核心库应用账号口令 |
| 33 | 截图/精算与合同协调群聊天记录（文件口令）.jpg | jpg | 9 月 28 日晚偿付能力编报与外包合同两件事撞在一起，訾凯和程立航在临时协调群里各自贴出了加密文件口令，截图被转存 |
| 34 | 截图/代理人佣金系统发放明细截图.bmp | bmp | 个险事业部车晓燕 9 月初核对 8 月佣金发放明细时截的画面，与核算表同批代理人，含工资卡号 |
| 35 | 扫描件/身故理赔受益人信息确认书（CL2026101100062）.tif | tif | 理赔部谭沐阳 10 月调查一件身故理赔时让三位受益人（配偶与两名子女）签字确认的信息表，扫描成 TIFF 存入影像系统 |
| 36 | 截图/短信平台管理后台登录页（记住密码）.gif | gif | 5 月短信通道延迟报障时闵浩然发给讯达通信的登录页截图，浏览器已记住口令并被切到明文显示 |
| 37 | 截图/理赔运营监控大屏（医疗直连）.webp | webp | 理赔部 6 月医院直连上线后挂在办公区的运营监控大屏截图，角落面板标出了直连前置地址和接口账号（只有账号名，无口令） |
| 38 | 截图/堡垒机会话-影像库备份.png | png | 医院直连 6 月 5 日上线后第 10 天（6 月 15 日），夏婉清在堡垒机会话里手工补一次影像库备份时截的操作过程，备份命令带了影像库口令 |
| 39 | 截图/工位便签照片-VPN与堡垒机.jpg | jpg | 9 月年度检查现场，检查组发现一名运维工程师在桌面便签软件里贴着 VPN、堡垒机和银保通前置三组口令，拍照留存 |
| 40 | 截图/银保通交易查询截图.png | png | 银保部蓝天佑 8 月江州农商银行联调时截给银行看的交易查询页面，列表里有投保人银行卡号 |
| 41 | 扫描件/外包驻场人员身份证信息登记（扫描）.jpg | jpg | 7 月为全部 12 名外包驻场人员换发新版门禁卡，杭晓蕾把在册人员证件信息登记后扫描留档，表里有完整身份证号 |
| 42 | 截图/域控PowerShell批量重置新坐席口令.png | png | 9 月电销中心新进 5 名坐席，杭晓蕾在域控 PowerShell 里批量重置口令后截图发到运维群，命令行里能看到统一初始口令 |
| 43 | 理赔部/理赔值班交接记录（2026-10-08夜班）.txt | txt | 理赔部理赔审核员甘小雨 10 月 8 日国庆后首个夜班结束时写的交接记录（记事本另存为 ANSI），记了影像库排查用的口令 |
| 44 | 信息技术部/域账号导出（2026-04-30）.txt | txt | 4 月底离职账号清理前，杭晓蕾用 Export-Csv 默认的 Unicode 编码导出的 AD 用户清单，字段含手机号、工号和所属组，信息技术部 9 个账号都带 Domain Admins 成员身份 |
| 45 | 数据中台/核心库抽数作业部署说明.md | md | 数据库管理员秦朗 7 月保全升级后更新的数据中台抽数作业 README（内部 Git 仓库），直接贴了带口令的核心库连接串 |
| 46 | 信息技术部/运维手册/外联路由器日常巡检手册.rst | rst | 外联路由器巡检手册的 Sphinx 源文件，戚文博把登录步骤写得很细，netops 本地账号口令和 enable 口令都在里面 |
| 47 | 展业App/展业App后端部署手册.adoc | adoc | 闵浩然写给云帆驻场的展业后端发布手册，交代投保、人脸核身、核保三条链路和灰度步骤，生产 yml 连同库口令原样摘录在里面 |
| 48 | 信息技术部/运维终端hosts/hosts | noext | 3 月内网 DNS 宕机时，万子豪为恢复柜面访问在运维终端 hosts 里手工绑定了核心、影像、银保通等系统地址，事后没有撤回 |
| 49 | 电销中心/2026年11月外呼名单（数据中台出数）.csv | csv | 电销中心坐席班长阙敏 10 月底从数据中台取出、准备导入声远智能外呼平台的 11 月外呼名单（Excel 另存为 CSV，GBK） |
| 50 | 信息技术部/SSL VPN登录审计导出（2026-07）.csv | csv | 戚文博为 7 月保全升级期间外包远程运维复盘导出的 VPN 登录审计，用来核对云帆驻场是否共用账号 |
| 51 | 精算部/保单级现金流数据字段导出.tsv | tsv | 精算分析师冷雪 4 月为偿二代模型升级从精算平台导出的 180 个保单级现金流字段清单（30 个基础字段 + 10 个项目 × 15 年预测期），文件头记了导出账号 |
| 52 | 日志/core-batch/eod_20260718.log | log | 7 月 18 日保全模块升级当晚核心日终批处理日志（GBK、CRLF）：保全升级后首个日终，云帆信科临时打开 DEBUG 级别，把数据源口令打了出来 |
| 53 | 日志/sslvpn/sslvpn-auth-2026-07-20.log | log | 保全模块上线后第二天（7 月 20 日）的外包接入网关认证记录：中午 admin 被连续试错 38 次并封锁一小时，入夜排查 RADIUS 时开了调试级别，云帆共用账号的口令就此落进日志 |
| 54 | 日志/fw-inet/traffic-20260915.log | log | 互联网防火墙 9 月 15 日的转发流量日志片段，年度检查组核实短信平台管理后台 8443 端口对外开放时导出 |
| 55 | 日志/bfep/bfep-trade-20260818.log | log | 江州农商银行联调期间 8 月 18 日银保通前置交易日志，出单验签失败时把 5 条原始报文（含投保人证件、卡号与手机号）整条写进了日志 |
| 56 | 日志/reins-db/ERRORLOG.log | log | 再保系统库 4 月的 SQL Server 错误日志（UTF-16），夹着分出保费月结作业和日志备份记录，泰衡对账工具仍配置 sa，一直撞在已禁用的登录名上 |
| 57 | 日志/zhanye-nginx/access.log | log | 9 月 29 日季末冲刺日早高峰的展业后端 Nginx 访问日志：App 提交投保单与人脸核身走 POST、Android / iOS / 浏览器 UA 混合，运维从后台管理页打开核保列表时把管理员令牌拼在 URL 查询串里被完整记录 |
| 58 | 展业App/zhanye-server/config/appsettings.json | json | 展业后端配置文件随代码进了内部 Git，提交人闵浩然，库口令、JWT 签名密钥和人脸核身接口密钥同在一个 JSON 里 |
| 59 | 医疗直连/med-gateway/application.yml | yaml | 医疗直连前置网关的 Spring 配置文件，网关管理端口口令与医院推送接口账号口令都没有使用配置加密 |
| 60 | 电销中心/tsr-qc-deploy/docker-compose.yaml | yaml | 声远智能交付的电销质检引擎 compose 文件，电销库口令和 Redis 口令写在环境变量与启动命令里 |
| 61 | 短信平台/sms-relay/relay.toml | toml | 短信平台中继程序的 TOML 配置，保存了讯达通信通道账号口令和 Redis 连接串 |
| 62 | 代理人系统/agent-web/WEB-INF/classes/datasource.xml | xml | 云帆信科为代理人系统打的 WAR 包自带的数据源配置，测试与生产共用一套口令，包放在发布共享上 |
| 63 | 客服系统/cs-portal/web.config | xml | 客服门户 IIS 站点报障时客户服务中心把整个站点目录打包给外包排查，web.config 里的连接串没有做加密节保护 |
| 64 | 单证管理/单证打印客户端/PrintClient.ini | ini | 单证管理员柏志强电脑上保单打印客户端的配置（GBK、CRLF），因启用了“记住登录”，登录段保存着明文口令 |
| 65 | 影像系统/img-sync/sync.cfg | cfg | 理赔影像分公司同步程序的配置，影像 NAS 仍使用出厂管理口令 |
| 66 | 代理人系统/agent-db/my.cnf | cfg | 佣金月结跑批时秦朗不想每次输口令，在代理人库服务器 my.cnf 的 [client] 段加上了管理员账号与口令 |
| 67 | 信息技术部/syslog/rsyslog-forward.conf | conf | 等保整改要求日志集中留存，戚文博 4 月在日志汇聚服务器上配置的 rsyslog 转发规则 |
| 68 | 反洗钱/aml-engine/application.properties | properties | 反洗钱监测引擎的 Spring 配置，包含反洗钱库和数据中台 Hive 两套口令 |
| 69 | 客服系统/cs-bot/.env | env | 智能客服机器人容器的环境变量文件，语音识别密钥和 Redis 口令在构建时被 COPY 进了镜像层 |
| 70 | 电销中心/软电话批量配置/softphone-batch.conf | conf | 声远智能工程师 9 月用 Windows 批量配置工具导出的 8 个坐席软电话注册清单（CRLF），全部使用统一初始口令 |
| 71 | 展业App/ios/HengyueZhanye-Config.plist | plist | 展业 App iOS 测试包的配置 plist，联调用的代理人工号和登录口令随测试包发给了营业部试用人员 |
| 72 | 核心业务系统/core-batch/src/main/java/com/hengyue/core/batch/renewal/RenewalDeductJob.java | java | 云帆信科写的续期扣款文件生成批处理 Java 类，配置中心失效时用的兜底核心库账号口令写在常量里 |
| 73 | 精算部/reserve-check/reserve_check.py | py | 精算分析师冷雪 4 月写的净保费准备金比对脚本，连精算平台的口令写在 DSN 常量里 |
| 74 | 客服系统/cs-workbench/src/api/request.ts | ts | 客服工作台前端的请求封装，联调阶段为绕过登录写死在请求头里的服务令牌随生产构建发布 |
| 75 | 代理人系统/agent-web/src/views/Login.vue | vue | 代理人管理系统登录页组件，演示模式自动填充管理员账号口令，给营业部内勤培训时用后一直没关 |
| 76 | 短信平台/tools/smsaudit/main.go | go | 闵浩然 3 月写的短信平台审计小工具，统计发送量并检查营销用语，数据库口令与机器人令牌写在常量里 |
| 77 | 银保通/bfep-tools/bfep_pack.c | c | 银保部蓝天佑 8 月江州农商银行联调时写的银保通报文打包工具 C 源码，前置登录口令和 MAC 密钥写在宏定义里 |
| 78 | 影像系统/ImageSync/ClaimImageSync.cs | cs | 云帆信科交付的分公司理赔扫描站影像同步 C# 程序，影像库连接串和 NAS 出厂口令以常量写在类里 |
| 79 | 客服系统/cs-portal/api/recording.php | php | 声远智能交付的坐席录音调取 PHP 接口，用录音服务器管理员账号以 Basic 认证直接取录音 |
| 80 | 代理人系统/tools/license_remind/license_remind.rb | rb | 卢佳琪 2 月编写、每周一由计划任务执行的代理人执业证到期提醒，连接代理人库和发信 SMTP 的口令写在脚本中 |
| 81 | 反欺诈平台/afp-score/src/main.rs | rs | 云帆信科 5 月用 Rust 重写的反欺诈理赔规则评分服务，Elasticsearch 管理账号口令写进了常量 |
| 82 | 展业App/android/app/src/main/java/com/hengyue/zhanye/config/ApiConfig.kt | kt | 恒岳展业 App 5.1.3 正式版的安卓配置类，给营业部演示用的代理人账号和对象存储 AK/SK 没有从发布构建里剔除 |
| 83 | 代理人系统/db/init_agentdb.sql | sql | 云帆驻场为搭代理人系统测试环境从生产 agentdb 拷出的建库语句，内勤与营业部经理账号带着无盐 MD5 摘要，邮件参数表连 SMTP 口令一起导出 |
| 84 | 影像系统/scripts/backup_imagedb.sh | sh | 理赔影像库凌晨的 mysqldump 备份脚本，导出结果推到影像 NAS，影像库账号口令以 shell 变量出现在脚本头部 |
| 85 | 信息技术部/scripts/New-SeatAccounts.ps1 | ps1 | 电销中心每批新坐席入职时由杭晓蕾运行的建号脚本，域管理员凭据和新坐席统一初始口令硬编码在脚本开头 |
| 86 | 电销中心/质检坐席/映射录音共享.bat | bat | 电销质检坐席每次开机自动执行的批处理（GBK 编码），net use 映射录音共享时质检服务账号口令就写在命令行参数里 |
| 87 | 运营中心/单证岗电脑/自动登录打印服务.vbs | vbs | 单证岗电脑开班时自动登录保单打印服务的 VBS（ANSI 编码），脚本用 Const 声明了打印服务账号和口令 |
| 88 | 网络设备/外联前置区/HY-EXT-RTR01_running-config.cfg | netdev | 8 月接入江州农商银行专线后保存的外联路由器配置备份：Gi0/0 入方向挂 BANK-LINE-IN 只放行前置机交易与 SFTP 端口，与两家银行跑 eBGP；外包账号 yf_support 用可逆的 type 7 存储，SNMP 只读仍是 public |
| 89 | 网络设备/数据中心核心/HY-DC-CORE01_display-current.cfg | netdev | 年度检查组为核对五个业务分区的网关地址，要求网络组导出的数据中心核心交换机当前配置 |
| 90 | 网络设备/坐席区/HY-CC-SW01.cfg | netdev | 坐席网段隔离改造立项前，网络组导出的坐席区接入交换机配置作为改造基线，netops 账号口令以 simple 方式存储 |
| 91 | 网络设备/互联网区/HY-FW-INET01_full-config.conf | netdev | 互联网出口防火墙整机配置备份，涉及再保数据交换隧道 TO-TAIHENG-RE 的预共享密钥和对接 AD 认证的绑定口令 |
| 92 | 远程运维/RDP/再保系统应用服务器.rdp | rdp | 财务部会计应超桌面上保存口令的再保系统应用服务器远程桌面连接，季末与泰衡再保对账时使用 |
| 93 | 远程运维/VPN/恒岳人寿外包远程运维.ovpn | ovpn | 信息技术部为云帆驻场负责人柯明远单独签发的 OpenVPN 客户端文件，auth-user-pass 段内联了账号口令，导入即可连接 |
| 94 | 远程运维/WireGuard/总公司到同城灾备.conf | wireguard | 核心库备份与 Data Guard 管理流量去往同城灾备中心所走的 WireGuard 隧道，接口私钥与对端预共享密钥明文出现在 conf 中 |
| 95 | 运维密钥/bastion/ssh_config | ssh_config | 戚文博运维笔记本的 ~/.ssh/config，经堡垒机 ProxyJump 到核心批处理、展业后端和医疗直连前置，展业后端还关闭了主机指纹校验 |
| 96 | 信息技术部/Oracle客户端/tnsnames.ora | tnsnames | Oracle 客户端连接描述文件，HYCORE 带同城备库的 failover 地址列表，另有银保通前置库、反洗钱库与灾备库别名 |
| 97 | 信息技术部/ODBC/odbc.ini | odbc_ini | 经营分析报表机上的 ODBC 数据源定义，取精算平台和数据中台 ClickHouse 数据用的两个账号口令写在 DSN 里 |
| 98 | 远程运维/Xshell/核心批处理-root.xsh | xsh | 核心批处理服务器 root 的 Xshell 会话文件，口令以 Xshell 6 的可逆加密存储，并且与核心库应用账号同口令 |
| 99 | 远程运维/SecureCRT/Sessions/银保通前置.ini | securecrt | 银保部蓝天佑 SecureCRT 里保存口令的银保通前置会话 |
| 100 | 远程运维/MobaXterm/恒岳人寿运维会话.mxtsessions | mobaxterm | 万子豪换电脑前从 MobaXterm 导出的会话清单，影像 NAS 仍走 Telnet，另含堡垒机、再保应用和录音服务器 |
| 101 | 远程运维/FinalShell/conn/展业App后端.json | finalshell | 闵浩然在 FinalShell 里为展业后端 zy-app01 建的 root 连接，导出 json 的 password 字段可被还原 |
| 102 | 远程运维/Navicat/代理人与电销数据库连接.ncx | ncx | 秦朗为季度佣金核对导出的 Navicat 连接文件，代理人库连接配置了经堡垒机的 SSH 隧道，隧道与库口令一并导出 |
| 103 | 证书/ca/恒岳人寿内部根CA.crt | crt | 恒岳人寿自建 PKI 的根证书，信息技术部通过组策略推送到办公终端和坐席终端的受信任根存储 |
| 104 | 证书/ca/恒岳人寿内部根CA.cer | cer | 根证书的 DER 编码副本，银保通前置与录音服务器的导入界面只认二进制格式 |
| 105 | 证书/med-gw/med-gw-fullchain.pem | pem | 医疗理赔直连前置的双向 TLS 服务器证书链（服务器证书 + 内部根 CA），上线前发给医院信息科导入 |
| 106 | 证书/med-gw/med-gw.key | key_pem | 博衍医疗索要的医疗直连前置 TLS 私钥（PEM，没有口令保护），和证书链一起放在信息技术部共享目录 |
| 107 | 证书/med-gw/med-gw.hengyue-life.p12 | p12 | 为方便博衍医疗在网关宕机时重装，医疗直连前置证书与私钥另打了一个 PKCS#12 包 |
| 108 | 证书/core-portal/portal.hengyue-life.der | der | 柜面与客服使用的核心系统门户 HTTPS 证书（DER），提交给等保测评机构核对 |
| 109 | 证书/core-portal/core-portal-iis.pfx | pfx | 柜面与客服访问核心系统门户所用证书的 PKCS#12 包，服务器证书和私钥受口令保护，随附的恒岳根 CA 未加密 |
| 110 | 证书/reins/keystore.jks | jks | 泰衡再保数据交换用的再保系统 HTTPS 证书库，云帆部署时口令没改，还是 keytool 文档里那个默认值 |
| 111 | 证书/reins/server.xml | xml | 再保系统 Tomcat 主配置，8443 HTTPS 连接器的 keystorePass 属性直接给出了密钥库口令 |
| 112 | 证书/证书导入口令（勿外传）.txt | txt | 程立航 6 月登记的证书导入口令清单，医疗直连 p12 与核心门户 pfx 的打开口令逐条写明 |
| 113 | 运维密钥/bastion/id_ed25519 | key_openssh | 戚文博登录运维堡垒机所用的 OpenSSH ed25519 私钥，生成时没有设置私钥口令 |
| 114 | 运维密钥/bastion/id_ed25519.pub | ssh_pub | 与戚文博堡垒机私钥配对的公钥，末尾注释带出了他的账号和堡垒机完整主机名 |
| 115 | 运维密钥/外包/yf-kemy.ppk | ppk | 云帆信科驻场负责人交给信息技术部登记的 PuTTY 私钥，用于登录核心批处理服务器 |
| 116 | 运维密钥/bastion/known_hosts | known_hosts | 戚文博笔记本 ~/.ssh 下的主机指纹记录，条目做了 HMAC 哈希，但堡垒机、核心批处理等地址可按 10.41.0.0/16 枚举还原 |
| 117 | 运维密钥/core-batch/authorized_keys | authorized_keys | 核心批处理 root 的公钥授权文件，除限定来源的运维密钥外，还留着云帆驻场 yf-kemy 的 RSA 公钥 |
| 118 | 精算部/经验分析/2026年退保率经验分析.ipynb | ipynb | 冷雪的退保率经验分析笔记本，第一个代码单元用 psycopg2 直连精算平台，账号口令写在 connect 参数中 |
| 119 | 开发调试/客服系统登录抓包（2026-05-21）.har | har | 客服主管反映工作台登录慢，农家豪抓包导出的 HAR，登录请求体里有包晓萌的口令，响应里有会话令牌 |
| 120 | 展业App/接口调试/展业App接口.postman_collection.json | postman | 展业后端联调用的 Postman 集合，环境指向生产，集合变量 admin_pass 和 bearer 令牌随集合一并导出共享 |
| 121 | 医疗直连/接口文档/openapi.yaml | openapi | 发给临澜中心医院信息科的医疗直连 OpenAPI 文档，获取令牌接口的请求示例填的是真实接口账号口令 |
| 122 | 电子保单归档上云/main.tf | tf | 电子保单 PDF 归档上云试点的 Terraform 定义，RDS 索引库账号资源块中的 account_password 是明文 |
| 123 | 电子保单归档上云/terraform.tfvars | tfvars | 卢佳琪为电子保单归档试点在本机 apply 时用的变量文件，阿里云 AccessKey 对和 main.tf 放在一起 |
| 124 | 电子保单归档上云/terraform.tfstate | tfstate | 试点资源创建后 Terraform 回写的状态文件，索引库账号口令虽标了 sensitive，在 state 里仍可直接读出 |
| 125 | 电销中心/坐席终端/坐席终端自动登录.reg | reg | 声远智能部署坐席终端时留下的注册表导入文件，让坐席终端开机自动以本地 seat 账号登录 |
| 126 | 信息技术部/运维口令库/信息技术部运维口令库.kdbx | kdbx | 年度检查整改后启用的信息技术部 KeePass 库，收录域管理员、堡垒机、核心库、银保通前置和偿付能力报送平台口令 |
| 127 | 展业App/客户端缓存/zhanye_cache.db | sqlite | 营业部经理薄云飞手机换机时导出的展业 App 本地 SQLite 缓存，保存了未提交投保单的投保人身份证和手机号 |
| 128 | 备份/录音服务器配置备份/hy-rec01_cfg.dat | binary | 录音服务器 hy-rec01 的二进制配置备份，用 strings 就能读出 recadmin 管理员账号和口令 |
| 129 | 综合管理/内网门户/客户信息保护宣传月通知.html | html | 内网门户 11 月客户信息保护宣传月通知的离线副本，正文嵌入一张 1×1 外链图片用于访问追踪 |
| 130 | 远程运维/外包远程运维接入说明（网页存档）.mht | mht | 博衍医疗驻场工程师从内网门户另存的外包接入说明网页（MHT 单文件），写有外包 VPN 统一初始口令 |
| 131 | 邮件/信息技术部/2026-09-30 运维口令库启用通知.eml | eml | 信息技术部部长宋景川群发的运维口令库启用通知，作为年度检查整改项，正文直接写了 KeePass 主口令 |
| 132 | 邮件/理赔部/三季度重疾理赔摊回资料（附件加密）.eml | eml | 核赔师祁峰向泰衡再保寄送三季度 30 件重疾理赔摊回资料，加密 zip 附件里有被保险人诊断和赔付金额 |
| 133 | 邮件/理赔部/Re 摊回资料压缩包口令.eml | eml | 四分钟后祁峰在同一邮件线程里回复压缩包口令，还抄送了泰衡再保寿险再保部的公共邮箱 |
| 134 | 邮件/信息技术部/Fw 医疗直连前置接口账号续期申请.eml | eml | 核心系统运维工程师把博衍医疗的接口账号续期申请作为附件转发给部长，内层邮件里有医院直连接口口令 |
| 135 | 邮件/合规与风控部/【年度检查】请于9月12日前完成个人账号安全自查.eml | eml | 合规与风控部群发的年度检查自查通知（HTML），嵌了外链跟踪像素，并把检查发现的在用弱口令写进正文 |
| 136 | 邮件/财务部/泰衡再保2026年三季度再保账单.msg | msg | 泰衡再保边晨光发给财务部季红霞的三季度再保账单（Outlook msg），正文写有收款账号和统一社会信用代码 |
| 137 | 邮件/电销中心/电销质检周报（第42周）.eml | eml | 质检主管用 Foxmail 发的 GBK 编码电销质检周报，附件含被抽检客户的姓名和手机号，并抄送外呼平台厂商 |
| 138 | 理赔部/再保摊回/2026年三季度重疾理赔摊回资料（加密）.zip | zip | 理赔部共享盘留档的摊回资料加密包，清单列出 30 名重疾被保险人的身份证号、手机号与诊断 |
| 139 | 信息技术部/版本发布/核心系统V7.3保全模块升级包.zip | zip | 云帆信科交付的核心系统保全模块升级包（三层嵌套 zip），最内层部署脚本映射发布共享时写了部署服务账号口令 |
| 140 | 银保部/历史资料/2017年银保通一期验收资料.zip | zip | 2017 年银保通一期上线验收时云帆移交的资料包（GBK 文件名），含账号移交清单、专线地址表与投产确认，清单中的前置机口令至今没有更换 |
| 141 | 备份/日志/image-app-logs-202608.7z | 7z | 理赔影像系统 8 月应用日志打包（7z），一条数据库重连日志打印出了影像库账号口令 |
| 142 | 合规与风控部/反欺诈/反欺诈规则包R2026-09交付.rar | rar | 反欺诈分析师整理的规则包交付（RAR），部署说明里写着规则管理后台账号口令 |
| 143 | 备份/配置备份/sms01-etc-20261010.tar | tar | 短信平台 sms01 的 /etc 夜间 tar 备份，sms-relay 生产配置里有讯达通道 secret 和短信库口令 |
| 144 | 备份/配置备份/recplay-nginx-conf.tgz | tgz | 质检录音回放 Nginx 配置的 tar.gz 备份，反代录音 NAS 时把 NAS 出厂账号编码成固定 Authorization 头 |
| 145 | 备份/数据库/agentdb_agent-20261001.sql.gz | gz | 代理人管理系统代理人表的夜间导出（gzip），40 名代理人的身份证、手机和佣金银行卡，登录口令为不加盐 MD5 |
| 146 | 备份/数据库/tsrdb-sys_param-20260905.sql.bz2 | bz2 | 电销系统 sys_param 参数表的 bz2 导出，SMTP 口令与外呼平台 CTI 令牌都以明文值存储 |
| 147 | 备份/日志/med-gw-auth-20261102.log.xz | xz | 医疗理赔直连前置认证日志归档（xz），医院侧一次失败记录带出了改口令前的旧口令 |
| 148 | 运营中心/保全/保全批改批量脚本说明.txt | zip | 保全主管苗婧把批量批改脚本打成 zip、改后缀为 .txt 发给开发：脚本按批改项调用核心存储过程并写回执，changes.csv 是 6 笔真实形态的客户批改数据 |

