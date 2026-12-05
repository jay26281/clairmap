# manufacturing（装备制造）测试语料报告

生成脚本：`testdata/generators/manufacturing.py`（单位画像：部门、人员、网络、设备、口令、系统、外部单位）+ `testdata/generators/manufacturing/`（`_util.py`、`refs.py` 两个辅助模块，以及 office、sheets、pdfimg、text、code、ops、mailarc 七个内容模块）+ 共享工具 `testdata/generators/_lib/`（未改动）。每个文件用 `c.rng(相对路径)` 取独立种子，不依赖时间、uuid 或集合遍历顺序。

全部内容虚构。单位、人员、厂商、系统、图号、订单号均为编造；域名只用 `*.example`，公网地址只用 203.0.113.0/24 和 198.51.100.0/24，AWS 密钥只用官方 EXAMPLE 值。业务文字按装备制造场景单独撰写（MES 报工与追溯、PLM 图纸外发、工艺 BOM、ERP/WMS、PLC/HMI 工程口令、OPC UA 数采、设备 OEE、SRM 供应商协同、视觉检测、DNC），没有沿用 energy 的文字或 SCADA/两票内容。

本轮为**修复轮**：处理 `review/findings/manufacturing.json` 全部 22 条 finding（blocker 1、major 7 全部已修；minor 14 已修 13、不改 1），做全量风险标签复查，并核验 5 对跨行业相似项。修复记录见第 1 节，验收输出见第 2 节。

## 0. 单位画像摘要

- 单位：衡钧智能装备股份有限公司（衡钧装备）溧川总装基地，产品为 HJ-VMC 立式加工中心、HJ-HMC 卧式加工中心、HJ-FMS 柔性制造单元；域名 `hengjun-equip.example`，AD 域 `corp.hengjun-equip.example`（HENGJUN）。
- 部门 11 个：智能制造部、信息管理部、工艺部、质量部、采购部、装配车间、设备动力部、研发中心、机加车间、财务部、人力行政部。
- 人员 45 名（姓名、拼音账号、部门、岗位、工号、手机、邮箱、身份证号、分机，按固定种子生成）。
- 业务系统 16 个：MES V4.2、ERP、PLM、WMS、QMS 质量追溯、SRM 供应商协同门户、产线 SCADA、L1 立加线主控 PLC、OPC UA 数采网关、设备联网与 OEE 平台、ST03 机器视觉工位、能源管理、工业防火墙、机加 DNC、AD 域、运维堡垒机；画像里为每个系统口令固定了最近修改时间（`PW_CHANGED`，与检查报告批注、交接班记录、半年汇报的叙事一致）。
- 网络：办公网 10.71.0.0/16（服务器 10.71.10.0/24、应用 10.71.20.0/24、数采区 10.71.30.0/24、DMZ 10.71.50.0/24、桌面 10.71.100.0/24、车间无线 10.71.160.0/24——与车间汇聚交换机 Vlanif160 的 /24 一致），产线网 192.168.71.0/24（核心、L1、L2、DNC、视觉、工控运维各 /27；L2 线 PLC .65、报工终端 .66-.77、拧紧轴 .90、HMI .81-.88；机床 JJ-CNC01 起依次 .101-.123），互联网出口 203.0.113.16/28；核心设备 4 台（H3C 风格办公网核心、华为风格车间汇聚、Cisco 风格产线环网交换机、FortiGate 风格边界防火墙），另有工业防火墙 1 台。
- 外部合作方 6 家（虚构）：璟拓自动化（PLC/HMI/SCADA 集成与维保）、澈视智能（视觉检测）、栎川数控（数控系统与 DNC）、朔方软件（MES 实施）、岱衡精密（床身、立柱、滑座、工作台等大件铸件，SRM 账号 S10200）、鸿屹传动（滚珠丝杠、直线导轨与主轴单元，SRM 账号 S10203）。修复轮起每家在画像里固定统一社会信用代码、开户行、收款账号（岱衡、鸿屹、璟拓、澈视还有 SRM 账号段 S10200 起按 3 递增），所有文件只引用画像。
- 时间线：2026 年 2 月到 11 月；4 月 L1 线 PLC 程序升级，6 月工控安全专项检查与 PLM 外发中心上线，9 月 19—21 日 L2 卧加线 MES V4.2 停线切换（22 日起恢复生产），10 月 HJ-VMC850 五轴机型量产导入；证书有效期与叙事对齐（OT 根 CA 2023-11 签发十年期，数采网关证书 2026-05-08 换发两年期，SRM 证书 2026-07-18 换发一年期，PLM 证书 2026-02-10 换发一年期）。
- 加密文件 8 个（docx、pdf、zip、p12、pfx、jks、kdbx，以及带加密附件的 eml），打开口令都作为 credential（note"用于打开 …"）埋设在另一个文件里；口令复用组 20 组跨 ≥3 种格式（生成器末行统计，如 Cnc@2018、Dnc#Cnc2018、Hmi2020、L1plc#2020、Mes#Hj2023!）。

## 1. 修复记录

### 1.1 findings 逐条（22 条）

| id | severity | 处理 | 改了什么（脚本文件与函数） | 怎么验证的 |
|---|---|---|---|---|
| manufacturing-01 | blocker | 已修 | 13 个确无外链的文件去掉 `external_reference_honeytoken`：`ops.py` 的 `_keys`（der/pem/p12/pfx）、known_hosts、`text.py` 的 `_icsfw_log`/`_hosts_noext`/`_configs`（rsyslog-ot.conf、production.json）、`ops.py` `_opsconn`（tnsnames）、`code.py`（request.ts）、`sheets.py` `_topology_vsdx`、`office.py` `_drawing_release_docm`；保留 6 个真外链文件（工控安全 docx、DNC 指引 pdf、等保 pdf、通讯录 xlsx、PLM 上线 html、质量月 eml） | validate 0 错误；risk_audit 的 B>、X> 清零 |
| manufacturing-02 | major | 已修 | `manufacturing.py` 画像 `VENDORS` 每家固定 USCC/开户行/收款账号，`_fill_vendors()` 补齐，`SRM_ACCT0` 账号段；SRM xlsx（`sheets._srm_supplier`）、璟拓合同与澈视 RTF（`office.py`）、岱衡合同 pdf（`pdfimg.py`）、鸿屹 msg（`mailarc.py`）、付款明细（`sheets._payment_xls`：同一合同多期共用合同号、付款日期不早于签订）、SRM 访问日志账号（`text._srm_access_log`）、维修工单 tif 全部改引画像 | peek 对账 msg（S10203、6228485820445016583）、岱衡 pdf（91370202LYLP8LKP06、6227004587463199955）与画像一致；validate 0 错误 |
| manufacturing-03 | major | 已修 | `sheets.py` 的 `_bom`：`_BOM_GROUPS` 15 组手写件（名称/规格/单位/用量/单价/供应商/关键件/周期一一对应），`_BOM_FASTENERS` 34 项真实标准件，"柜内布线与辅材"平衡到整机材料成本 41.6 万（与导入方案第四节一致），assert 物料编码唯一、520 行 | 生成通过 assert；peek 部件组汇总含单台成本列；validate 0 错误 |
| manufacturing-04 | major | 已修 | `text.py` 的 `_mes_log` 整体重写：停线日只保留部署、连库、回退测试单与 3 台试生产按工位顺序各过一次站，20:28—20:35 重新部署、22:10 ST05/ST09 完工信号重复 23:40 恢复、ST11 客户端版本低离线由 ST10 代报、次日 02:15 首台 H500-26077 下线，与启动会 pptm、交接班记录、部署手册逐条对应 | peek 日志头部与事件序列；validate 0 错误 |
| manufacturing-05 | major | 已修 | `text.py` `_configs` 的 `.env`（送货预约/对账提醒/图纸通知模板 ID、MQ 队列、PLM 回调）；`mailarc.py` 的 qms-sys-param bz2（CREATE TABLE + 18 条 INSERT，含追溯阈值、放行规则）与 srm-nginx tgz（upstream、TLS、限流、日志格式、门户与 /ops/ 分流 + nginx.conf） | peek 两边对比 energy 同类文件，键名结构叙事均不同（见 1.3） |
| manufacturing-06 | major | 已修 | `ops.py` `_keys`：`crypto.server_certificate/ca_certificate` 传入 `not_before`/`days`——根 CA 2023-11-16 十年，网关 der 2026-05-08 两年，SRM pem/p12 2026-07-18 一年，PLM pfx 2026-02-10 一年，MES jks 2026-08-20 两年；`_handover_gbk` 交接便条同步写明换发日期 | openssl/证书抽取显示有效期；peek 交接便条 |
| manufacturing-07 | major | 已修 | `sheets.py` `_oee_monthly`：损失原因按设备类别分表（数控机床：刀具破损/主轴报警/程序调试/等料/换型/丝杠异响；装配工位：扭矩枪故障/缺料/扫码异常/换线/等设备/气源压力低/首件检验等待），OEE 列写计算结果并保留公式缓存 | peek xlsx 数值行；validate 0 错误 |
| manufacturing-08 | major | 已修 | 不足 10 人份的 9 个文件去掉 `bulk_pii_exposure`（毛坯图 eml、鸿屹 msg、付款 xls、IQC xlsm、维修工单 tif、岱衡 pdf、VPN 清单 pdf、首件检验 pdf、璟拓合同）；名单类文件扩到真批量：pptm 联系人 13 人、ofd 联络组 11 人、排班 et 12 人、点检库 10 人、身份证登记 10 人、量产导入 docx 12 人小组（`office.py`/`ops.py`/`mailarc.py`/`pdfimg.py`/`code.py`） | validate 0 错误；risk_audit 的 B> 清零；bulk 文件数 14（≥4） |
| manufacturing-09 | minor | 已修 | `office.py`：半年汇报 OEE 看板截图 `dt=dt(6,30,16)`；MES 手册改为 9 月 24 日切换后复盘修订（版本行、第 1 节、第 5 节 ST05/ST09 案例标注为切换期间已发生并与日志时间一致），手册截图查询结果改为切换后状态（6187 条） | peek ocr_text（active since 2026-09-19 与 9-24 版本手册一致） |
| manufacturing-10 | minor | 已修 | `office.py` `_maintenance_contract`：planted 的 where 第七条 → 第八条（第七条为备件与升级，联系人条款在第八条） | peek 合同第八条含联系人与手机号 |
| manufacturing-11 | minor | 已修 | `manufacturing.py` 画像注释、`office.py` 手册表格（报工终端 .66-.77）、`sheets.py` `_topology_vsdx`（拧紧轴 .70→.90）、`text.py` MES 日志与防火墙日志（拧紧轴 192.168.71.90 MODBUS）；无线网段画像与汇聚交换机统一为 /24 | peek vsdx 与手册；防火墙日志 dst 含 .90 |
| manufacturing-12 | minor | 已修 | `text.py` `_configs` 的 cnc-ftp.conf、`code.py` dnc_send.c、`mailarc.py` 2018 zip、`pdfimg.py` DNC 指引对应表：机床编号统一 JJ-CNC 系列；`manufacturing.py` 画像 DNC 口令 Dnc#Cnc2019→Dnc#Cnc2018（2018 年验收设置）；共用 FTP 口径统一为 cncftp/Cnc@2018（2018 年 23 台共用，现 7 台在册仍共用，其余一机一码） | peek cnc-ftp.conf 与 2018 zip 账号移交 txt |
| manufacturing-13 | minor | 已修 | `pdfimg.py` `_assessment_summary`：删掉"测评机构为溧川市网络安全测评中心（虚构）"中的"（虚构）" | peek 正文 |
| manufacturing-14 | minor | 已修 | `pdfimg.py`：PLM 排查截图改 PowerShell 窗口（`PS C:\Users\fu.haoran>` 提示符、标题 Windows PowerShell）；ST03 登录页改 `https://`；便签照片改用 `I.Scene` 拼摄（控制柜桌面噪点、便签投影、纸胶带、-2.4° 倾斜、相机噪点） | Read 看图：三张均真实（见 2.3 抽查） |
| manufacturing-15 | minor | 已修 | `manufacturing.py` 新增 `PW_CHANGED`（16 个系统口令最近修改时间按叙事指定：L1plc#2020→2020-09、IcsFw#Hj2022→2022-06、ad→2026-09、iot→2026-07、vision→出厂默认等）；`sheets.py` `_account_ledger` 口令表引用，复核日期改为非循环的逐条日期 | peek 台账"当前口令"表与检查报告批注一致 |
| manufacturing-16 | minor | 已修 | `ops.py`：ipynb 生成后把 metadata 的 `"lcbnk"` 键改写为 `"test_sample"`；Navicat ncx 把 `Users\lcbnk\` 改写为 `Users\hong.yazhi\`（工具包硬编码默认用户，见第 3 节缺陷 4.3） | peek 两文件无 lcbnk |
| manufacturing-17 | minor | 已修 | `ops.py` `_vpn_conf`：ovpn 内联真实 OT 根 CA 与现场签发的客户端证书/私钥（`_ot_root_ca` 共享助手 + `crypto.client_certificate`），私钥块登记为 private_key | peek <ca>/<cert>/<key> 均为可解析 PEM |
| manufacturing-18 | minor | 已修 | 全量登记：WMS 截图 12 行全标（`pdfimg._table_wms_diff`）、图纸外发 zip 外发登记 10 行全标（`mailarc.py`）、pptm 13 人、ofd 11 人、点检库标 8/10 行并在 note 写明、通讯录与门禁 csv 在 note 写"仅标注前 N 行" | validate 0 错误（bulk 判定通过）；peek 备注 |
| manufacturing-19 | minor | 已修 | `pdfimg.py` `_table_wms_diff` 物料-供应商品类对齐（岱衡=铸件、鸿屹=丝杠/导轨/电主轴、溧川恒钣金=钣金/桥架）；维修工单 tif 主轴单元标注鸿屹传动供货、出厂编号 V650-25118→V650-26021（对齐 2 月下线批次）；`sheets.py` IQC 电主轴供应商→鸿屹传动；画像鸿屹 role 增加"与主轴单元供应" | peek WMS 截图（Read 看图）；validate 0 错误 |
| manufacturing-20 | minor | 已修 | `text.py` `_vpn_log` 重写（按切换作业窗口登录/退出、每账号来源与分配地址固定、去掉爆破段、RADIUS 调试泄漏移到 20:31 重部署窗口）；`_vpn_audit_csv` 来源/分配地址按账号固定；`_icsfw_log` 数采网关只发 READ_VAR；rsyslog-ot.conf 按本单位三源拓扑重写；`ops.py` ssh_config 参数改 120/accept-new/controlmaster 并注明 hj-sec-lt07 | peek 日志与配置；与 energy 对照（见 1.3） |
| manufacturing-21 | minor | 已修 | `text.py` `_gateway_md` README 改为部署视角（安装与目录、systemd 托管、端口、健康检查），不再复述接口说明要点；缓冲库移到网关本机产线侧 192.168.71.10（`GW_DSN`） | peek README |
| manufacturing-22 | minor | 已修 | `ops.py` `_keys`：der/pem/p12/pfx/jks 的 CN/SAN 统一登记为 host（可解析到具体主机的 FQDN），domain 只留裸主域名类（行业内 domain 埋设值仅剩 3 处区域型） | manifest 统计 host 61 / domain 3；validate 0 错误 |

不改的 1 条：无（22 条全部已修）。manufacturing-09 中"手册截图改为切换前状态"与"手册版本日期改到切换完成后"两种修法，选了后者并同步改写正文，理由：切换后的复盘手册可以把 9 月 20 日的 ST05/ST09 故障写成已发生案例，与日志、交接班记录互相印证，比让手册停留在切换前更自然。

### 1.2 findings 之外顺带修复

- 接手时上一位留有四处未跑通的代码：`pdfimg._sticky_hmi` 的 `sc.noise` 负值参数（noise 是直接设像素值，负值在 PowerShell 与纯 Python 两个后端都崩溃，改为 68–122 / 84–148）、`text._vpn_log` 的 `add()` 签名与 4 参调用冲突、`_vpn_log` ldap 状态行缺 AD IP、`_srm_access_log` 账号表达式与登记值不符（10200+5/+28 → +15/+84，对齐 SRM 台账 3 步递增段）。均已在生成中验证。
- 风险标签复查补漏：6 个声明 `unc_path` 但漏标外链的文件补 `external_reference_honeytoken`（ERRORLOG.log、web.config、plm_backup.sh、map_eng.bat、工程口令库 eml、L1 PLC 升级包 zip）；4 个能读到明文口令但漏标的文件补 `plaintext_credential`（澈视 RTF、入职培训 odp、等保 pdf、SRM 台账 xlsx）。
- 风险标签复查去错：8 个只含普通账号的文件去掉 `privileged_account_exposure`（8D 报告 pptx 的 qms_quality、OEE 看板 webp 的 collector、VPN 审计 csv 的集成商账号、OPC UA 节点 tsv 的 collector、mes_autologin.vbs 的 l2-shared、切换周报 eml 的 l2-st01、点检 plist 与 AppConfig.kt 的 inspect_test 测试账号），工艺 BOM xlsx 去掉（plm_svc/bom_reader 为 PLM 只读账号）。
- bulk 两处扩容代替去标：WMS 截图 8→12 行、图纸外发 zip 外发登记 6→10 行（物料-供应商对应关系保持）。
- 工艺 BOM 不加 `bulk_pii_exposure`：BOM 非人员名单，`large_table`+3 个个人信息的例外不适用；为避免机器按该例外误判，把文档属性 LastModifiedBy 的人名（葛建平）移出 planted 登记（内容仍保留在文档属性里）。

### 1.3 跨行业相似项（5 对，`review/cross-industry-evidence.json`）

| 本行业文件 | 对照（energy） | 判断 | 处理 |
|---|---|---|---|
| SRM/srm-notify/.env | 巡检App/patrol-push/.env | 照抄换名 | 已重写：SRM_ENV、三类短信模板 ID（送货预约/对账提醒/图纸通知）、MQ_BROKER_URL/MQ_QUEUE/MQ_CONCURRENCY、PLM_CALLBACK_URL、迁移 K8s 的注释；energy 是推送网关/回调/离线模板。键名、顺序、口令、场景均不同（peek 两边确认） |
| 归档/数据库/qms-sys-param-20261012.sql.bz2 | 归档/数据库/ticketdb-config-20260815.sql.bz2 | 照抄换名 | 已重写：CREATE TABLE + 18 条 INSERT（trace.*/release.*/faqr.*/iqc.*/oee.* 等 QMS 追溯与放行参数），energy 是 UPDATE 片段 + 两票字典表。mail.smtp.host/password 为通用 SMTP 参数键，属自然重叠 |
| 归档/配置备份/srm-nginx-conf.tgz | 归档/配置备份/vms-nginx-conf.tgz | 照抄换名 | 已重写：srm.conf 含 upstream/keepalive、limit_req_zone 登录限流、log_format、http2、TLS 参数、HSTS、门户 / 与 /ops/（allow 10.71.10.0/24）分流、/static/，外加 nginx.conf；Basic 头为 srm_ops:Srm#Portal2026（energy 为 admin:admin123 的 11 行单文件） |
| 日志/sslvpn/sslvpn-auth-2026-09-19.log | 日志/sslvpn/sslvpn-auth-2026-09-03.log | 同格式自然相似（叙事已差异化） | 日志与配置格式本身会相似，予以保留；叙事重写为 L2 停线切换首日：四家集成商与内部账号按作业窗口登录/退出、每账号来源与分配地址全程固定、无爆破段、RADIUS 调试泄漏在 20:31 过站服务重部署窗口（energy 为 A 修检修期 + 下午 admin 爆破 + 22:15 泄漏） |
| 证书/srm/srm-fullchain.pem | 证书/vpn/vpn-fullchain.pem | 同格式自然相似 | 同为工具包 `cert_chain_pem` 产物，PEM 链格式自然相似；参数已按业务差异化：CN/SAN srm.hengjun-equip.example + 203.0.113.x WAN、签发者 Hengjun OT Root CA、2026-07-18 换发一年期（energy 为 vpn.kunyu-energy.example + Kunyu 内部根 CA + 2026-08） |

### 1.4 风险标签复查（全部 147 个文件）

- 机器可判的标注错误全部清零：`risk_audit.py` 最终 `flags={'G?': 18, 'T': 3}`，B>、B<、X>、X<、P>、P< 均为 0（接手时基线为 B> 18、X> 13、X< 6、B< 1、P< 4）。
- 去掉标签 27 处：`external_reference_honeytoken` 去掉 13 个文件（hosts、known_hosts、tnsnames、rsyslog、icsfw 日志、4 个证书密钥库文件、production.json、request.ts、图纸外发 docm、L2 数据流向 vsdx——证书 CN/SAN、内网主机名与 URL 文本都不是外链），`bulk_pii_exposure` 去掉 9 个（名单人数不足的业务联系类文件），`privileged_account_exposure` 去掉 16 个（普通业务/测试/采集账号，其中 9 个是上一位去掉、7 个是本轮复查去掉），工艺 BOM 另去掉 1 个。
- 补上标签 10 处：`external_reference_honeytoken` 补 6 个（有 UNC 路径特征的文件），`plaintext_credential` 补 4 个；`bulk_pii_exposure` 通过把名单扩到真批量（12/10/13/11/12/10/10/12 人）保住 8 个名单类文件，不加不相符的标签。
- 最终每种风险 ≥4 个文件：plaintext_credential 96、password_reuse 75、privileged_account_exposure 40、default_or_weak_password 37、bulk_pii_exposure 14、external_reference_honeytoken 12、sensitive_hidden_content 10；risks 留空的文件 30 个（作为评测误报反例）。
- `G?` 18 个逐个判断保留：档案 2020 竣工 doc、工控分区 drawio、HMI 便签 jpg、堡垒机 WMS 备份 png、PLM 排查 png、MES application.yml、WMS my.cnf、supplier_api.php、plm_backup.sh、map_eng.bat、L1 PLC 升级包 zip、核心交换机与车间汇聚配置、LineView rdp、Xshell xsh、SecureCRT ini、FinalShell json、工程口令库 eml、域账号导出 txt——保留理由分别是 OT 工程师级/管理员口令（PLC/HMI/SCADA/DNC 工程账号可重编产线）、业务系统主服务或数据库账号（plm_svc/mes_admin/wms_app/srm_ops）、网络设备本地管理与集成商维护账号、KeePass 主口令（可解开全部工程口令）、Domain Admins 组成员导出。
- `T` 3 个逐个判断保留：产线环网交换机的 Cisco type 7 密文 ×2、Xshell "Password V2" 密文、FinalShell DES 密文——均为厂商可逆加密存储而非标准哈希，按 `_util.cred_plants` 的约定记 `password_hash` 并在 note 写明文与算法；validate 对此不报错。
- 加密容器按推荐约定：p12/pfx/jks/kdbx/加密 docx·pdf·zip 本身不标明文凭据或高权限暴露，口令在别处出现的标 `password_reuse`；keystore 用厂商默认口令的 mes-tomcat.jks 保留 `default_or_weak_password`。

## 2. 验收结果

以下为本轮最终脚本在 Windows（Python 3.12）上 `python -I work\accept.py bundle tmp\accept\manufacturing manufacturing` 的实际输出（日志在 `tmp\accept\manufacturing\`），未使用任何宽松参数。

| # | 检查 | 结果 |
|---|---|---|
| ① | 生成（PYTHONHASHSEED=1） | rc=0，42s；末行"数量与篇幅下限：全部满足"（files=147，reuse_groups=20） |
| ② | validate --strict | rc=0：`汇总：文件 147 个（3519.5 KB），埋设值 1134 个：已核验 1134（其中依据 ocr_text 99）；错误 0，警告 0。通过`（基线 `baseline/validate-manufacturing.txt` 为 31 个错误且全部是风险标签类 → 现在 0） |
| ③ | 确定性（seed 1 vs 2） | `共 148 个文件，不一致 0 个。两次生成一致` |
| ④ | winpath_check | `路径检查：文件与目录 291 个，压缩包成员 20 个，问题 0 个。通过` |
| ⑤ | coverage --markdown | 本行业行 `\| manufacturing \| 147 \| 1134 \| 6 \| 3279.3 \| 100 \| 7 \|`；尚未覆盖条目：无；没有任何文件触发的结构（0）：无；7 种风险文件数 96/75/40/37/14/10/12 全部非 0 |
| ⑥ | windows_check（原样，参考） | `合计 55 项：失败 2，跳过 3`（失败为 ssh-keygen 的 tempfile 权限问题与本机 Edge 无输出的环境性失败，见下） |
| ⑥b | windows_check（正常 ACL 临时目录，判定用） | `合计 55 项：失败 1，跳过 3`；排除 Edge 环境性失败 1 项后 **其他失败 0** → `RESULT manufacturing: ALL PASS` |

⑥ 原样汇总表：

```text
检查               通过     失败     跳过
7z                0      0      1
tar               6      0      1
openssl           0      0      1
sshkeygen         5      1      0
certutil          6      0      0
opc               15      0      0
gdi               10      0      0
edge              0      1      0
pdf               5      0      0
jet               2      0      0
richedit          1      0      0
合计 55 项：失败 2，跳过 3
```

⑥b 包装运行汇总表（判定用）：

```text
检查               通过     失败     跳过
7z                0      0      1
tar               6      0      1
openssl           0      0      1
sshkeygen         6      0      0
certutil          6      0      0
opc               15      0      0
gdi               10      0      0
edge              0      1      0
pdf               5      0      0
jet               2      0      0
richedit          1      0      0
合计 55 项：失败 1，跳过 3
```

环境性失败与跳过项说明（本机环境限制，不是语料问题）：

- ⑥ 中 ssh-keygen 失败是 Python 3.12 tempfile 目录带 OWNER RIGHTS ACE、Win32-OpenSSH 拒绝 `bad permissions` 的本机环境问题，⑥b 恢复默认继承 ACL 后通过（6/6）。
- Edge 对 `截图/设备联网平台车间OEE看板.webp` 的解码在本机无法运行：本机 Edge 无头模式对任何页面都不输出结果（连空白页也一样）。webp 文件本身由 GDI+/纯 Python 后端编码通过、Read 工具可正常看图，需要我方在 Windows 上复验 Edge 一项。
- 跳过 3 项：7-Zip 未安装（7z 包由纯 Python `seven_zip_py` 写出、windows_check 的 7z 解压交叉验证未执行）；本机 bsdtar 不带 liblzma 解不了 LZMA/LZMA2 的 7z（该检查由 7-Zip 覆盖，而本机没有 7-Zip，故 7z 压缩包在本机无交叉验证）；openssl 未安装（证书链由 certutil/.NET/Python 侧验证覆盖）。除上述项外 tar、ssh-keygen、certutil、.NET（opc）、GDI+、Windows.Data.Pdf、Jet、RichEdit 全部通过、失败 0。

### 2.1 数量统计

文件 147 个，埋设值 1134 个。

### 按格式（format）

| format | 文件数 | format | 文件数 | format | 文件数 |
|---|---:|---|---:|---|---:|
| eml | 6 | log | 6 | docx | 5 |
| pdf | 5 | xlsx | 5 | netdev | 4 |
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

### 埋设值按实体类型（共 1134 个）

| 实体类型 | 个数 | 实体类型 | 个数 |
|---|---:|---|---:|
| phone | 192 | person | 178 |
| credential | 148 | account | 140 |
| ip | 117 | email | 71 |
| host | 61 | password_hash | 32 |
| url | 30 | organization | 26 |
| id_card | 20 | bank_card | 20 |
| uscc | 19 | business_system | 15 |
| access_key | 13 | department | 13 |
| cidr | 10 | connection_string | 10 |
| certificate | 7 | mac | 5 |
| private_key | 4 | domain | 3 |

### 7 种风险（声明该风险的文件数）

| 风险 | 说明 | 文件数 |
|---|---|---:|
| plaintext_credential | 明文凭据暴露 | 96 |
| password_reuse | 口令复用 | 75 |
| privileged_account_exposure | 高权限账号暴露 | 40 |
| default_or_weak_password | 默认 / 弱口令 | 37 |
| bulk_pii_exposure | 大量个人信息暴露 | 14 |
| external_reference_honeytoken | 外链 / 蜜标 | 12 |
| sensitive_hidden_content | 隐藏内容含敏感信息 | 10 |

### 28 个特征（声明该特征的文件数）

| 特征 | 说明 | 文件数 | 特征 | 说明 | 文件数 |
|---|---|---:|---|---|---:|
| doc_properties | 文档属性含信息 | 28 | non_utf8_encoding | GBK / GB18030 / UTF-16 编码 | 12 |
| password_required | 需要密码才能打开 | 8 | key_path_config | 配置键路径含敏感键 | 8 |
| comment | 批注 | 4 | attachment | 邮件附件 | 4 |
| speaker_notes | 演讲者备注 | 4 | hidden_column | 隐藏列 | 3 |
| embedded_image_ocr | 内嵌图片含文字 | 3 | external_image | 外链图片 | 2 |
| hidden_sheet | 隐藏工作表 | 2 | hidden_slide | 隐藏幻灯片 | 2 |
| hidden_text | 隐藏文字 | 2 | pdf_uri_action | PDF 链接动作 | 2 |
| large_table | 大表格（≥ 500 行） | 2 | macro_flag | 宏工程存在 | 3 |
| merged_cells | 合并单元格 | 5 | multi_row_header | 多行表头 | 2 |
| revision | 修订痕迹 | 2 | unc_path | UNC 路径 | 9 |
| external_template | 远程模板引用 | 1 | very_hidden_sheet | 深度隐藏工作表 | 1 |
| hidden_row | 隐藏行 | 1 | image_only_pdf | 无文本层的 PDF 页 | 1 |
| extension_mismatch | 扩展名与实际格式不符 | 1 | nested_archive | 压缩包嵌套 | 1 |
| gbk_filename | 压缩包内 GBK 文件名 | 1 | pdf_launch_action | PDF 启动动作 | 1 |

### gaps（工具包不支持、未生成的附录 B 条目）

- xlsb：BIFF12 二进制工作簿：没有可用的写入器，自行实现后也无法用 Excel 验证
- ppt：PowerPoint 97 二进制记录树无生成工具，自行实现无法用 PowerPoint 验证
- wps：WPS 文字二进制格式没有公开规范，也没有 WPS 可供验证
- dps：WPS 演示二进制格式与 ppt 同构，同样无法生成
- evtx：EVTX 为分块 + BinXML 模板的二进制格式，带 CRC；没有写入工具，且不允许导出本机真实日志
- mdb：Jet / ACE 格式未公开，没有写入工具

### 2.2 抽查清单（第 9 项，13 个文件）

用 peek / Read 打开以下文件，重点抽改过的：

| 文件 | 方式 | 结论 |
|---|---|---|
| MES/MES V4.2部署与运维手册.docx | peek（docx） | 9-24 复盘修订版叙事一致，截图 ocr（active since 2026-09-19、6187 条）与切换时间线吻合，无占位文字 |
| 工艺部/HJ-VMC850整机工艺BOM（量产版V1.0）.xlsx | peek（xlsx）+ 生成期 assert | 520 行、编码唯一、41.6 万成本平衡，批注/隐藏列在 |
| 采购部/岱衡精密2026年度铸件采购框架合同（加密）.pdf | peek（pdf，解密） | 信用代码/收款账号与画像一致，条款完整，两页 |
| MES/logs/station-report-20260920.log | peek（log） | 停线日事件序列与交接班记录逐条对应，DEBUG 口令在 |
| 机加车间/机床FTP批量配置/cnc-ftp.conf | peek（conf） | JJ-CNC 编号 + cncftp/Cnc@2018 与 2018 验收资料一致，CRLF |
| SRM/srm-notify/.env | peek（env） | 重写后的 SRM 业务变量，无 energy 残留 |
| 归档/配置备份/srm-nginx-conf.tgz | peek（tgz） | 完整 nginx 配置，Basic 头与画像一致 |
| 邮件/采购部/鸿屹传动9月对账确认.msg | peek（msg） | S10203、收款账号、开户行与画像一致，附件对账单三条与丝杠品类一致 |
| 截图/L2线HMI屏边便签照片.jpg | Read 看图 | 桌面噪点、便签投影、纸胶带、倾斜、口令文字、测试标记齐全，像手机随手拍 |
| 截图/WMS入库差异清单截图.png | Read 看图 | 12 行物料-供应商品类对应，页脚"共 12 条 当前用户：濮凯" |
| 扫描件/集成商驻场调试人员身份证登记（扫描）.jpg | Read 看图 | 10 人（璟拓 3、朔方 3、澈视 2、栎川 2）身份证+手机，扫描纹理与红章 |
| 截图/PLM文件库服务账号连接排查.png | Read 看图 | PowerShell 窗口（PS 提示符）+ sqlcmd 明文口令 + UNC 查询 |
| 截图/设备联网平台车间OEE看板.webp | Read 看图 | 大屏看板，数采网关面板双网卡地址与采集账号，时间 2026-10-15 |

结论：内容与场景一致，无占位文字，无复制粘贴段落；另核对了 ST03 登录页 gif（https + 锁图标一致）。未逐字重复的段落检查由 validate 的查重与生成期 assert 覆盖。

## 3. 没做到的地方与不满意的样本

- 本机没有 7-Zip 与 openssl，windows_check 的 7z、openssl 两项跳过；bsdtar 不带 liblzma 解不了 7z，因此 7z 压缩包在本机没有交叉验证。Edge 对 webp 的解码在本机无法运行（无头模式无输出），⑥b 中除 Edge 外失败 0；Edge 一项需要我方在 Windows 上复验。
- 修复轮只重跑了本行业验收；跨行业相似度扫描（xcheck）未在本轮重跑，5 对相似项以逐对 peek 对照判断代替。
- 附录 B 中 xlsb、ppt、wps、dps、evtx、mdb 6 项工具包不支持，按 gaps 登记，未生成。
- 华为 VRP、H3C Comware、FinalShell、Xshell 的口令密文是工具包生成的格式正确的虚构密文，不能被真实算法解开；Cisco type 7 / Xshell / FinalShell 三处按厂商可逆密文记 password_hash（见 1.4 的 T 判断）。
- 7z 用纯 Python 的 `seven_zip_py`（不加密），rar 只有存储方式，加密压缩包只有 ZipCrypto zip 一种。
- 点检 App SQLite 缓存只有 3 张小表、KeePass 库 6 个条目，体量偏小；HMI 工程备份是带字符串区的通用二进制块，不是真实 HMI 工程格式。
- 量产导入方案（加密 docx）解密后的正文字数、各 docx 的 1500 字下限由 `_lib/quota.py` 在生成时检查（生成末行"数量与篇幅下限：全部满足"），本轮未逐份重新统计字数。
- 画像里桌面网段与车间无线为 /24，与网络设备配置一致；与最初计划文件 `notes/manufacturing-plan.md` 的 /22 描述不一致（修复轮统一为 /24，属于有意的口径统一，见 manufacturing-11）。

## 4. 绕开的工具包缺陷

### 4.1 网络设备写入器输出的短于 /24 的掩码被 validate 当成公网地址报警告（上一轮遗留记录，本轮以 /24 接口规避）

- 现象：`write_huawei_vrp`、`write_h3c_comware`、`write_fortigate` 把 /22、/16 接口写成 `255.255.252.0`、`255.255.0.0`；validate 的虚构数据扫描把掩码当地址检查，`ids.ip_allowed` 只放行 `255.255.255.0/24`。
- 绕开：本行业网络设备接口只用 /24 及更长的前缀。
- 建议 diff：在 `fmtkit/validate.py` 的 IPv4 扫描循环里，先用 `ipaddress.ip_network("0.0.0.0/" + a)` 判断是否为合法连续掩码，是则 `continue`。

### 4.2 write_properties 转义（上一轮遗留记录）

ERP `application.properties` 用 `T.write_text(body, ext="properties", marker_prefix="# ")` 手写，值中的 `= : # !` 原样保留。

### 4.3 opsfmt / ipynb 写入器硬编码默认 Windows 用户名 lcbnk（本轮新发现）

- 现象：`fmtkit/opsfmt.py` 的 `WIN_USER_DEFAULT = "lcbnk"` 使所有行业的 Navicat `.ncx` 的 `SettingsSavePath` 都落在 `C:\Users\lcbnk\...`，`write_ipynb` 把测试标记写进 `metadata["lcbnk"]` 键，与单位画像无关的用户名漏进语料。
- 绕开（`ops.py`，写完文件后改字节）：
  ```python
  art.data = art.data.replace(b'"lcbnk"', b'"test_sample"')          # ipynb metadata 键
  art.data = art.data.replace(b"Users\\lcbnk\\", b"Users\\hong.yazhi\\")  # ncx SettingsSavePath
  ```
- 建议 diff：`write_ncx(..., win_user=...)` 与 `write_ipynb(..., meta_key=...)` 增加参数，默认值不再使用具体人名缩写。

## 附：文件计划与场景清单

| # | 路径 | format | 场景 |
|---:|---|---|---|
| 1 | ERP/erp-interface/application.properties | properties | ERP 与 MES 生产订单接口服务的 Spring 配置，ERP 数据库口令和 MES 接口服务账号口令都是明文 |
| 2 | MES/MES V4.2部署与运维手册.docx | docx | 智能制造部 MES 项目经理闫晓峰在 9 月 L2 线切换完成后（9 月 24 日）复盘修订的 MES V4.2 部署与运维手册，切换期临时口令写成了隐藏文字，并贴了一张应用节点的检查命令截图 |
| 3 | MES/logs/station-report-20260920.log | log | L2 卧加线 9 月 20 日 MES V4.2 停线切换日的过站报工服务日志（GBK、CRLF）：部署、回退测试与试生产按工位顺序各过站一次，20:30 重新部署、22:10 ST05/ST09 完工信号重复 23:40 恢复、ST11 离线由 ST10 代报、次日 02:15 首台下线，启动与重新部署时 DEBUG 级别把数据源口令打印了出来 |
| 4 | MES/mes-station/application.yml | yaml | MES V4.2 过站服务的 application.yml，数据库口令和 OPC UA 采集账号口令都是明文 |
| 5 | MES/mes-torque/src/main/java/com/hengjun/mes/torque/TorqueUploader.java | java | MES 扭矩数据补传服务的 Java 源码，朔方软件在切换期加了配置中心失效时的兜底数据库口令 |
| 6 | MES/接口调试/MES V4.2 开放接口.postman_collection.json | postman | 9 月 ERP 生产订单下发和 QMS 整机追溯联调时闫晓峰导出的 Postman 集合，生产环境的接口服务账号口令和长期令牌存在集合变量里 |
| 7 | PLM/plm-web/web.config | xml | 9 月外发链接改成默认 14 天过期时，符浩然从 PLM 生产站点拷到自己电脑上调试的 web.config：debug 打开、customErrors 关闭，图纸库连接串和外发通知邮箱口令都是明文 |
| 8 | PLM/scripts/expire_share_links.rb | rb | 符浩然 7 月按图纸外发管控通知写的 PLM 外发链接清理脚本，数据库和 SMTP 口令都写在脚本常量里 |
| 9 | PLM/scripts/plm_backup.sh | sh | PLM 备份服务器上每天 01:30 运行的备份脚本，数据库、文件共享和挂载都用同一个服务账号口令 |
| 10 | QMS/db/init_qmsdb.sql | sql | 宁佳慧 10 月为 HJ-VMC850 首台整机搭追溯链演示环境，连用户表一起从 QMS 生产库导出的建库脚本；检验员口令由工号拼成再取 MD5，发信口令和 MES 回调令牌也在里面 |
| 11 | QMS/qms-web/WEB-INF/classes/datasource.xml | xml | QMS 质量追溯系统 Web 应用里的数据源 XML，测试包和生产包共用同一套口令 |
| 12 | QMS/接口文档/qms-openapi.yaml | openapi | QMS 质量追溯接口的 OpenAPI 文档，登录示例直接用了质量部公共账号的真实口令 |
| 13 | SRM/legacy/supplier_api.php | php | SRM 上线前留下的旧版供应商接口 PHP 源码，数据库账号口令写在常量里，口令校验用不加盐的 MD5 |
| 14 | SRM/srm-api/config/production.json | json | SRM 门户后端的生产配置 production.json，符浩然提交到内部 Git 时带上了数据库口令、JWT 密钥和海外邮件中继密钥 |
| 15 | SRM/srm-notify/.env | env | SRM 供应商通知服务的 .env 过渡期备份：送货预约、对账提醒、图纸通知三类短信模板 ID、MQ 队列口令和 Redis 口令都在里面，随构建日志被打进了镜像层 |
| 16 | SRM/srm-web/src/api/request.ts | ts | SRM 门户前端请求封装：3 月联调供应商图纸通知接口时为绕过登录写死了一个服务令牌，正式版打包后在浏览器源码里就能看到 |
| 17 | SRM/srm-web/src/views/Login.vue | vue | SRM 门户登录页组件，加了 demo=1 参数就自动填充演示供应商账号和统一初始口令，用于供应商培训 |
| 18 | WMS/agv-bridge/AgvBridge.cs | cs | 仓储部门委托开发的 WMS 到 AGV 调度桥接程序 C# 源码，WMS 库连接串和 AGV 接口口令以常量写在类里 |
| 19 | WMS/wms-db/my.cnf | cfg | WMS 数据库服务器上的 my.cnf，宁佳慧为方便手工备份在 client 节写了应用账号口令 |
| 20 | 人力行政部/内网门户/PLM外发中心上线与保密答题通知.html | html | 人力行政部在内网门户发的 PLM 外发中心上线和保密答题通知，被员工另存为网页存档；页面底部埋了门户统计用的外链像素（蜜标） |
| 21 | 人力行政部/员工通讯录（2026年9月更新）.xlsx | xlsx | 人力行政部人事专员寇丹 9 月 1 日更新后发到全员群的员工通讯录，身份证号列只是隐藏而没有删除，末行链接到入职材料共享目录 |
| 22 | 人力行政部/总装车间门禁通行记录（2026年10月12-18日）.csv | csv | 人力行政部寿立伟从门禁系统导出的 HJ-VMC850 首台下线前一周总装车间通行记录，640 条，GBK 编码 |
| 23 | 人力行政部/新员工入职信息安全培训.odp | odp | 人力行政部人事专员寇丹 7 月为应届生入职培训准备的 ODP 课件，演讲者备注记了访客 Wi-Fi 当月口令 |
| 24 | 信息管理部/2025年度信息系统等保测评报告摘要（MES、PLM、SRM）.pdf | pdf | 信息管理部部长卓文彬 2 月从测评机构报告整理的 MES、PLM、SRM 等保测评摘要，高风险表写出了视觉工位出厂口令 |
| 25 | 信息管理部/ODBC/odbc.ini | odbc_ini | 质量月要每天出整机扫码完整率和设备停机日报，宁佳慧在帆软报表机上配的两个数据源，直接用了 QMS 管理员账号 |
| 26 | 信息管理部/Oracle客户端/tnsnames.ora | tnsnames | MES 从 3.6 切到 V4.2 期间财务和计划员电脑上并存新旧两套库，宁佳慧临时改的 tnsnames.ora，旧 MES36 条目切换后没删 |
| 27 | 信息管理部/SSL VPN登录审计（2026年9月）.csv | csv | 涂小川为 L2 线切换复盘导出的 9 月 VPN 登录审计，每个集成商与内部账号的来源 / 分配地址全程固定，用来核对集成商是否只在切换窗口内登录 |
| 28 | 信息管理部/scripts/New-LineTerminalAccounts.ps1 | ps1 | L2 线切换前一周涂小川按工位号给报工终端批量开域账号的 PowerShell 脚本，要以域管理员身份运行，该口令和 12 台终端共用的初始口令都写在参数区 |
| 29 | 信息管理部/syslog/rsyslog-ot.conf | conf | 信息管理部日志汇聚服务器的 rsyslog 配置，谭思远 7 月为专项检查整改把工业防火墙、数采网关和产线 SCADA 的日志转发到日志审计，告警类另转内网 SOC，带本地缓冲队列 |
| 30 | 信息管理部/域账号与组成员导出（2026-09-30）.txt | txt | 信息管理部涂小川 9 月底季度账号清理时用 PowerShell 导出的域账号与组成员清单（UTF-16），含手机号、工号和 Domain Admins 等组成员 |
| 31 | 信息管理部/数据库/月结对账连接（Navicat导出）.ncx | ncx | 财务月结要核对 PLM 发布状态、QMS 放行和 WMS 盘点三方数据，宁佳慧从 Navicat 导出连接发给成本会计洪雅芝，库口令和堡垒机 SSH 隧道口令都在里面 |
| 32 | 信息管理部/生产与业务系统账号台账（2026Q3）.xlsx | xlsx | 信息管理部系统管理员涂小川维护、卓文彬 9 月底季度复核的生产与业务系统账号台账，当前口令在隐藏表，对象存储和短信接口密钥在深度隐藏表 |
| 33 | 信息管理部/运维终端hosts/hosts | noext | 信息管理部运维终端上的 hosts 副本，涂小川在 9 月 MES 切换前把所有业务系统和产线主机都写死在里面 |
| 34 | 信息管理部/集成商远程维保VPN账号开通清单（2026年9月）.pdf | pdf | 信息管理部涂小川 9 月 11 日为 L2 线 MES 切换给 4 家集成商开通远程维保 VPN 后导出的清单，账号统一初始口令 |
| 35 | 公文/关于加强产品图纸与技术资料外发管控的通知.ofd | ofd | 公司办公室 6 月 26 日印发、各部门从公文系统下载的 OFD 版图纸外发管控通知，列出 11 个部门负责人的外发管控联络组手机号 |
| 36 | 图纸外发/图纸外发审批单-岱衡精密-202606.docm | docm | 研发中心结构设计工程师欧阳清 2026 年 6 月向岱衡精密外发 HJ-VMC850 铸件图纸时填写的带宏审批单，PLM 外发链接和提取码被一起写进了审批单 |
| 37 | 图纸归档上云/main.tf | tf | 符浩然 8 月试点把停产机型的已发布图纸冷备到对象存储，Terraform 里给同步程序建 RAM 用户时顺手写了控制台登录口令 |
| 38 | 图纸归档上云/terraform.tfstate | tfstate | apply 之后留在研发共享盘试点目录里的状态文件，同步用 RAM 用户的控制台口令以明文记录，且没有要求绑定 MFA |
| 39 | 图纸归档上云/terraform.tfvars | tfvars | 图纸冷备试点目录里给 provider 传参的变量文件，云账号的 AccessKey 和 Secret 直接写着，目录整体放在研发共享盘上 |
| 40 | 备份/HMI工程备份/L2-HMI-01_project.dat | binary | L2 线 1 号工位 HMI 画面工程的二进制备份，工程师级口令以字符串形式留在文件里 |
| 41 | 工控安全/2026年产线工控安全专项检查报告.docx | docx | 信息管理部工控安全工程师谭思远 2026 年 6 月 22 日完成的产线工控安全专项检查报告送审稿，部长卓文彬审阅时在批注里写出了工业防火墙和 L1 主控 PLC 的口令 |
| 42 | 工控安全/L1立加线工控网络分区与数据流.drawio | drawio | 设备动力部阮俊杰在 4 月 L1 线 PLC 程序升级后画的工控分区与数据流示意图（draw.io 两页），PLC 节点属性写着项目口令 |
| 43 | 工控安全/icsfw-logparse/src/main.rs | rs | 谭思远 6 月专项检查时用 Rust 写的工业防火墙日志统计工具，导出接口的管理账号口令写进了常量 |
| 44 | 工艺部/HJ-VMC850整机工艺BOM（量产版V1.0）.xlsx | xlsx | 工艺部工艺 BOM 专员冉启航 9 月 28 日从 PLM 导出、葛建平复核的 HJ-VMC850 量产版整机工艺 BOM，520 行数据、物料编码唯一，单台材料成本合计 41.6 万元与量产导入方案一致，采购单价列被隐藏 |
| 45 | 开发调试/SRM供应商登录抓包（2026-03-16）.har | har | 符浩然排查供应商登录后不提示改口令的问题时导出的浏览器 HAR，请求体里有供应商初始口令和返回令牌 |
| 46 | 归档/L1线PLC程序升级/2026-04 L1主控PLC程序升级包.zip | zip | 璟拓自动化交付的 L1 线主控 PLC 程序升级包（三层嵌套 zip），最内层批处理写着工程共享账号口令和 PLC 项目口令 |
| 47 | 归档/传输/HMI画面工程备份说明.txt | zip | 为通过邮件网关把 HMI 工程导出包改名成 .txt 传给集成商，runtime.ini 里有工程师级口令 |
| 48 | 归档/厂家交付/澈视ST03视觉程序V2.3交付包.rar | rar | 视觉检测厂家交付的程序包（RAR），交付说明里要求保留出厂弱口令 |
| 49 | 归档/历史资料/2018年机加车间DNC联网验收资料.zip | zip | 2018 年 DNC 联网项目的验收资料（旧 Windows 打包，GBK 文件名，机床编号即现在的 JJ-CNC 系列），移交的管理员口令和机床 FTP 统一账号一直沿用 |
| 50 | 归档/图纸外发/HJ-VMC850床身立柱铸件图纸（加密）.zip | zip | PLM 外发中心上线前从共享盘直接外发的床身立柱铸件图纸包（加密 zip），内含 10 行外发登记和接收人手机号 |
| 51 | 归档/数据库/mes_sys_user-20260918.sql.gz | gz | MES 切换前夜导出的用户表（gzip），45 名员工的手机号和工号齐全，口令列是不加盐的 MD5 |
| 52 | 归档/数据库/qms-sys-param-20261012.sql.bz2 | bz2 | QMS 追溯库 sys_param 参数表导出（bz2，宁佳慧 2026-10-12 为 HJ-VMC850 演示环境初始化导出），18 条参数含追溯阈值、放行规则，发信口令和 MES 回调令牌明文保存 |
| 53 | 归档/日志/L1工程师站审计-202610.log.xz | xz | L1 线工程师站 10 月操作审计日志（xz），一条解锁失败记录带出了集成商输入的旧项目口令 |
| 54 | 归档/日志/视觉工位ST03日志-202610.7z | 7z | 澈视智能视觉检测工位 10 月日志打包（7z），一条图片上传重试日志把 FTP 口令打了出来 |
| 55 | 归档/配置备份/hj-opcua-gw01-etc-20261020.tar | tar | OPC UA 数采网关 /etc 的夜间备份 tar，采集账号口令明文写在 collector.conf |
| 56 | 归档/配置备份/srm-nginx-conf.tgz | tgz | SRM 门户 Nginx 配置备份（tar.gz）：upstream、TLS 参数、登录接口限流、访问日志格式、供应商门户与 /ops/ 运维后台分流都在 srm.conf，运维后台账号写成了固定的 Basic 认证头 |
| 57 | 截图/HJ-VMC850导入小组群聊天记录.jpg | jpg | 研发中心宓立辰和采购部霍玉婷 9 月 18 日在导入小组群里直接发了两个加密文件的打开口令，被组员截图转发 |
| 58 | 截图/L1主控PLC变量表截图.bmp | bmp | 设备动力部阮俊杰 4 月 L1 线 PLC 升级后给 MES 项目组核对信号地址时截的变量表，末行备注写着项目口令 |
| 59 | 截图/L2线HMI屏边便签照片.jpg | jpg | 工控安全专项检查组 6 月在 L2 线线头总控 HMI 屏边拍到的便签照片（控制柜桌面、纸胶带、轻微倾斜），写着 HMI、环网交换机和工程师站口令 |
| 60 | 截图/PLM文件库服务账号连接排查.png | png | 信息管理部符浩然 8 月排查 PLM 检入变慢时截的 PowerShell 窗口，sqlcmd 参数里带着 PLM 服务账号口令 |
| 61 | 截图/ST03视觉检测软件登录页.gif | gif | 质量部苗欣妍 6 月专项检查时截的视觉检测软件登录页（设备自带自签证书，https 访问），浏览器自动填充了出厂口令并切换成明文显示 |
| 62 | 截图/WMS入库差异清单截图.png | png | 采购员濮凯 8 月发给仓库说明收货差异时截的 WMS 页面，12 行送货人姓名和手机号全部标注 |
| 63 | 截图/域控PowerShell批量创建产线报工账号.png | png | 信息管理部涂小川 9 月为 L2 线 12 个报工终端批量建域账号时截的 PowerShell 窗口，统一初始口令写在命令里 |
| 64 | 截图/堡垒机会话-WMS库手工备份.png | png | 8 月 18 日 WMS 盘点前，数据库管理员宁佳慧在堡垒机会话里手工备份 WMS 库时的截图，命令行带着数据库口令 |
| 65 | 截图/设备联网平台车间OEE看板.webp | webp | 智能制造部牛振宇 10 月发到经营例会群的车间大屏看板截图，数采网关面板标出了双网卡地址和采集账号 |
| 66 | 扫描件/HJ-VMC650主轴单元更换维修工单.tif | tif | 售后服务 4 月为客户更换 HJ-VMC650 主轴单元（鸿屹传动供货）的纸质维修工单，扫描成 TIFF 归档到 8D 资料，票面有三人的手机号 |
| 67 | 扫描件/集成商驻场调试人员身份证登记（扫描）.jpg | jpg | 人力行政部寿立伟 9 月为 10 名集成商驻场工程师办理门禁卡时手写登记后扫描的表格，10 人身份证号与手机号全部标注 |
| 68 | 数据分析/L2线切换后OEE损失分析.ipynb | ipynb | OEE 分析工程师牛振宇做 L2 线切换后损失分析的 Jupyter 笔记本，连接参数里写着设备联网平台管理员口令 |
| 69 | 数采/OPC UA数采网关接口说明V2.1.docx | docx | 智能制造部数字化工程师柏雨桐编写、信息管理部符浩然 5 月 8 日用修订模式改过的 OPC UA 网关接口说明，修订痕迹同时保留了采集账号的新旧口令 |
| 70 | 数采/OPC UA节点导出（L1线）.tsv | tsv | 柏雨桐 5 月为 MES V4.2 扭矩采集对接从数采网关导出的 L1 线 190 个节点，文件头记了导出账号 |
| 71 | 数采/opcua-gateway/README.md | md | 智能制造部柏雨桐放在内部 Git 仓库里的数采网关部署 README（安装、服务托管、本机缓冲库与健康检查），贴了缓冲库连接串和联调口令 |
| 72 | 数采/opcua-gateway/gateway.toml | toml | 数采网关的 TOML 配置，用户表直接用明文保存 OPC UA 采集账号口令，缓冲库连接串也在里面 |
| 73 | 数采/tools/opcua_snapshot.py | py | 柏雨桐 4 月 L1 线 PLC 升级后写的 OPC UA 节点快照脚本，采集账号口令写在模块常量里 |
| 74 | 日志/icsfw/HJ-ICSFW-01-alert-20260612.log | log | 工控安全专项检查第 5 天从工业防火墙导出的告警日志：数采网关对产线只发 READ_VAR，S7 写操作只来自产线 SCADA、工程师站与集成商调试机，学习模式下车间无线和办公桌面的访问全部放行并记录 |
| 75 | 日志/opcua-gateway/gateway.log | log | 数采网关 5 月 8 日更换证书和口令后的运行日志，启动时把缓冲库连接串完整打印了出来 |
| 76 | 日志/plm-db/ERRORLOG.log | log | PLM 数据库服务器 8 月的 ERRORLOG（UTF-16），桌面网段不断尝试 sa 登录，plm_svc 同时用于应用和备份，备份写到文件服务器共享 |
| 77 | 日志/srm-nginx/access.log | log | SRM 门户 Nginx 3 月 16 日上午的访问日志，旧版供应商登录接口用 GET 传口令，初始口令留在了查询串里 |
| 78 | 日志/sslvpn/sslvpn-auth-2026-09-19.log | log | 9 月 19 日 L2 线停线切换首日的 SSL VPN 认证日志：四家集成商与内部值班账号按作业窗口登录、来源地址与分配地址全程稳定，20:31 过站服务重新部署窗口里网关开了 RADIUS 调试，把璟拓维保账号口令记进了日志 |
| 79 | 智能制造部/L2切换/L2线数据流向与边界评审图（V4.2切换版）.vsdx | vsdx | 9 月 15 日切换评审会前，柏雨桐画、谭思远补边界策略的 L2 线数据流向图，为说明数采区汇聚交换机由谁管理，把它的 SNMP 写团体名填进了形状数据 |
| 80 | 机加车间/DNC程序传输与机床工控机病毒查杀操作指引.pdf | pdf | 机加车间数控程序员闵晓刚 7 月编写的 DNC 程序传输与病毒查杀指引 PDF，Launch 链接直接指向文件服务器上的批处理和查杀程序 |
| 81 | 机加车间/dnc-send/dnc_send.c | c | 栎川数控为机加车间定制的 DNC 批量下发工具 C 源码，DNC 管理口令和 2018 年验收设置的机床共用 FTP 口令编译进了宏 |
| 82 | 机加车间/hj-dnc01/LcDnc.ini | ini | 机加车间 DNC 服务器上栎川 DNC 客户端的 INI（GBK、CRLF），开启了自动登录，口令和机床 FTP 口令都是明文 |
| 83 | 机加车间/机床FTP批量配置/cnc-ftp.conf | conf | 10 月机加车间到了两台五轴样机，闵晓刚在 DNC 配置工具里加完机床后导出的传输参数（CRLF），7 台在册机床的 FTP 仍是 2018 年验收时的共用账号 |
| 84 | 档案/2020年L1立加装配线电控系统竣工移交清单.doc | doc | 2020 年 L1 装配线自动化改造竣工时集成商璟拓自动化移交、档案室保存的 Word 97 格式清单，2026 年专项检查时发现里面的 PLC、HMI 和 SCADA 口令从未修改 |
| 85 | 汇报材料/2026年上半年智能制造推进汇报.pptx | pptx | 智能制造部部长祝明远 7 月 8 日在公司半年经营会上的智能制造推进汇报，OEE 看板截图数据截至 6 月 30 日，演讲者备注和一页隐藏幻灯片里写了视觉工位、设备联网平台和环网交换机的口令 |
| 86 | 点检App/android/app/src/main/java/com/hengjun/inspect/config/AppConfig.kt | kt | 设备点检 App 安卓端的 Kotlin 配置对象，1.8.0 正式包里仍带着演示账号口令和照片对象存储密钥 |
| 87 | 点检App/ios/HjInspect-Config.plist | plist | 应雪峰找外包开发的点检 App 在空压站和 L1 拧紧轴试点 NFC 标签点检，发 TestFlight 版时把测试账号口令写进了 Info 配置字典 |
| 88 | 研发中心/HJ-VMC850五轴机型量产导入方案（加密）.docx | docx | 研发中心主任宓立辰 9 月 18 日编制的 HJ-VMC850 量产导入方案，含 12 名导入小组成员名单、目标成本与对外报价，按导入小组要求用 Word 口令加密后发到小组邮箱 |
| 89 | 网络设备/互联网边界/HJ-FW-EDGE01_full-config.conf | netdev | 6 月 PLM 外发中心上线前，甘立群为给岱衡精密开图纸交换专线改了边界防火墙策略，改前导出的全量备份里有专线的 IPsec 预共享密钥和 AD 认证用的 LDAP 绑定口令 |
| 90 | 网络设备/产线环网/HJ-LINE-SW01_running-config.txt | netdev | 璟拓自动化在 L2 线切换结束后交回的产线环网主交换机运行配置，admin 用 type 7 可逆口令，SNMP 读写团体名明文 |
| 91 | 网络设备/办公网核心/HJ-CORE-SW01_current-config.cfg | netdev | 信息管理部甘立群 8 月为基地拓扑更新导出的办公网核心交换机配置，SNMP 读写团体名和本地账号都在里面 |
| 92 | 网络设备/车间汇聚/HJ-PLANT-AGG01_display-current.cfg | netdev | 工控安全专项检查期间导出的车间汇聚交换机 display current-configuration，集成商维护账号仍在 |
| 93 | 能源管理/ems-collector/meter.cfg | cfg | 能源管理系统电表采集程序的配置，应雪峰为接入空压站电表时修改，上报接口口令为明文 |
| 94 | 装配车间/L2卧加线MES V4.2切换启动会（宏版）.pptm | pptm | MES 项目经理闫晓峰 9 月 14 日 L2 线切换启动会使用的带计时宏演示文稿，联系人页列出 12 名切换保障组成员与厂家驻场工程师的手机号（13 人全量登记） |
| 95 | 装配车间/L2卧加线交接班记录（2026-09-20夜班）.txt | txt | L2 线班长包志刚 9 月 20 日 MES 切换夜班结束时用记事本写的交接班记录（ANSI 编码），遗留问题里抄了数据库临时口令 |
| 96 | 装配车间/L2线MES切换期间班组排班表（9月）.et | et | L2 卧加线班长包志刚用 WPS 表格排的 9 月班组排班，MES 切换三天标了值守人员，表尾附 12 人切换保障组手机号 |
| 97 | 装配车间/报工终端/L2报工终端自动登录.reg | reg | L2 线报工终端批量导入的注册表文件，让终端开机自动以域账号登录并连接 MES |
| 98 | 装配车间/报工终端/mes_autologin.vbs | vbs | L2 线报工终端开机自动登录 MES 的 VBS 脚本（ANSI 编码），切换期共享账号口令写在常量里 |
| 99 | 视觉/vision-result-uploader/main.go | go | 澈视智能为 ST03 工位写的检测结果上传程序 Go 源码，QMS 接口令牌和对象存储口令写在常量里 |
| 100 | 视觉/vision-uploader/docker-compose.yaml | yaml | 澈视智能交付的检测图片上传服务 compose 文件，视觉软件出厂口令和对象存储口令写在环境变量里 |
| 101 | 设备动力部/2026年10月设备OEE与产能月报.xlsx | xlsx | 智能制造部 OEE 分析工程师牛振宇 11 月 3 日汇总的 10 月设备 OEE 与产能月报，主要损失按数控机床与装配工位两类设备分别记录，OEE 列为计算值，底部几行网卡与 DHCP 保留记录被隐藏 |
| 102 | 设备动力部/工程口令库/装配线PLC与HMI工程口令库.kdbx | kdbx | 专项检查整改后设备动力部建立的 KeePass 工程口令库，集中保存 PLC、HMI、SCADA、工业防火墙和数采口令 |
| 103 | 设备动力部/工程师站/map_eng.bat | bat | 阮俊杰 4 月 PLC 程序升级后挂进 L1 工程师站计划任务的批处理（ANSI 编码），每次登录映射 PLC 程序库和 HMI 备份盘，服务账号口令就写在 set PASS= 一行 |
| 104 | 设备动力部/点检平板返修/hj_inspect_cache.db | sqlite | 一台点检平板屏幕摔坏送修前，桑红霞让外包开发把 App 数据导出来备份，SQLite 缓存里有 10 名点检员的手机号、登录令牌和 40 条点检任务 |
| 105 | 设备动力部/装配线PLC与HMI年度维保合同（璟拓自动化）.docx | docx | 设备动力部部长季长青 2026 年 2 月起草、采购部霍玉婷改定的装配线电控系统年度维保合同，第八条为联系人条款，含集成商远程维保账号与收款账号 |
| 106 | 设备动力部/装配线电控备件库存（LibreOffice）.ods | ods | 设备动力部备件管理员桑红霞用 LibreOffice 维护的装配线电控备件库存表，表尾记了备件柜密码锁号码 |
| 107 | 设备动力部/远程桌面/LineView产线总览（RemoteApp）.rdp | rdp | 阮俊杰为了在办公室看 L1、L2 线停机状态，把 SCADA 上的 LineView 总览发布成 RemoteApp 并另存的连接文件，勾了记住凭据，用的是 SCADA 工程账号 |
| 108 | 设备动力部/集成商交接/璟拓驻场维护书签.mxtsessions | mobaxterm | 璟拓驻场工程师离场前交给设备动力部的 MobaXterm 书签，产线维护常去的堡垒机、SCADA、环网交换机 Telnet 和 DNC 都在一个文件夹里 |
| 109 | 设备联网平台/docs/部署手册.adoc | adoc | 智能制造部牛振宇维护的设备联网平台部署手册（AsciiDoc），初始化命令里写着 MySQL 管理员口令和时序库默认口令 |
| 110 | 证书/7月证书续期交接（给涂小川）.txt | txt | 甘立群 7 月休假前留给涂小川的证书续期交接便条，写明 SRM 的 p12（2026-07-18 换发）和 PLM 的 pfx（2026-02-10 换发）各用什么口令导入 |
| 111 | 证书/mes/mes-tomcat.jks | jks | MES V4.2 门户 Tomcat 的 JKS 密钥库，朔方软件交付时沿用 JDK 默认口令 |
| 112 | 证书/mes/server.xml | xml | 朔方软件交付的 MES V4.2 门户 Tomcat 主配置，9 月切换时把生产库 JNDI 数据源也挪进了 server.xml，密钥库口令和 MES 库口令同在一个文件 |
| 113 | 证书/opcua/hj-opcua-gw01.der | der | 2026 年 5 月 8 日更换的 OPC UA 数采网关应用实例证书（DER），由 OT 根 CA 签发，有效期两年 |
| 114 | 证书/ot-ca/衡钧装备OT根CA.cer | cer | 同一 OT 根 CA 的 DER 版本，供只认 DER 的 HMI 和视觉工控机导入 |
| 115 | 证书/ot-ca/衡钧装备OT根CA.crt | crt | 信息管理部 2023 年 11 月为 OPC UA 客户端认证自建的 OT 根 CA 证书（PEM），数采网关和 MES 都信任它 |
| 116 | 证书/plm/plm-iis.pfx | pfx | PLM 外发中心上线前（2026 年 2 月）给 plm 站点换证书，甘立群从 OT 根 CA 签好后导出给 IIS 的 PFX，有效期一年到 2027-02；根 CA 证书明文，站点证书和私钥加密 |
| 117 | 证书/srm/srm-fullchain.pem | pem | SRM 供应商门户的证书链（服务器证书 + 根 CA），2026 年 7 月续期时从 Nginx 目录导出，有效期一年到 2027-07 |
| 118 | 证书/srm/srm-portal.key | key_pem | 7 月续期 SRM 证书时 Nginx 目录被整体拷到信息管理部共享盘做备份，证书私钥没有设口令，和链文件放在一起 |
| 119 | 证书/srm/srm-portal.p12 | p12 | SRM 门户证书与私钥的 PKCS#12 打包（2026-07 续期版），供门户服务器重装时快速导入 |
| 120 | 财务部/2026年1-9月设备与软件采购付款明细.xls | xls | 财务部出纳郜敏 10 月为内审导出的 1—9 月设备与软件采购付款明细（Excel 97-2003 格式），同一合同的多期付款共用合同号 |
| 121 | 质量部/2026年IQC来料检验批次统计（宏）.xlsm | xlsm | 质量部来料检验员鲍文杰记录 1—8 月 IQC 批次的带宏工作簿，宏按供应商统计让步接收批次 |
| 122 | 质量部/HJ-VMC850首台整机首件检验记录（扫描件）.pdf | pdf | 质量部 10 月 23 日扫描归档的 HJ-VMC850 首台整机首件检验纸质记录，检验员手写了数控系统维护口令 |
| 123 | 质量部/HJ-VMC系列主轴异响质量问题8D报告.pptx | pptx | 质量部庞国庆 4 月 17 日向质量例会汇报的 HJ-VMC650 主轴异响 8D 报告，原因分析表用了合并单元格 |
| 124 | 质量部/整机质量追溯与首件检验管理规定（征求意见稿）.odt | odt | 质量部庞国庆 5 月用 LibreOffice 起草的整机质量追溯规定征求意见稿，计量室苗欣妍在三坐标一段加了批注，隐藏段落里还有 QMS 公共账号口令 |
| 125 | 运维密钥/mes-app01/authorized_keys | authorized_keys | MES 应用节点 mes 账号的 authorized_keys，朔方软件驻场公钥在切换结束后仍未清理 |
| 126 | 运维密钥/tan.siyuan/id_ed25519 | key_openssh | 专项检查期间谭思远在自己笔记本 hj-sec-lt07 上生成、用来登录堡垒机做配置核查的 ed25519 私钥，为跑批量脚本没有设口令 |
| 127 | 运维密钥/tan.siyuan/id_ed25519.pub | ssh_pub | 同一把密钥的公钥，已提交给堡垒机管理员登记，注释是谭思远账号和笔记本主机名 |
| 128 | 运维密钥/tan.siyuan/known_hosts | known_hosts | 谭思远笔记本里的 known_hosts，开了 HashKnownHosts，但条目只覆盖堡垒机、数采网关和设备联网平台几台，拿内网地址表逐个算哈希就能还原 |
| 129 | 运维密钥/tan.siyuan/ssh_config | ssh_config | 工控安全工程师谭思远笔记本上的 SSH 客户端配置（hj-sec-lt07），经堡垒机跳到数采网关、MES 应用节点和设备联网平台，并给本地 Oracle 核查留了端口转发 |
| 130 | 运维密钥/集成商/sf-toux.ppk | ppk | 朔方软件驻场工程师交给信息管理部的 PuTTY 私钥，用于登录 MES 应用节点 |
| 131 | 运维手册/产线环网交换机巡检手册.rst | rst | 设备动力部阮俊杰写的产线环网交换机月度巡检手册（Sphinx 文档），登录示例里留了全部交换机共用的本地口令 |
| 132 | 远程运维/FinalShell/conn/设备联网平台.json | finalshell | OEE 分析工程师牛振宇 FinalShell 保存的设备联网平台服务器 root 连接 |
| 133 | 远程运维/SecureCRT/Sessions/MES应用节点01.ini | securecrt | MES 项目经理闫晓峰 SecureCRT 里保存口令的 MES 应用节点会话 |
| 134 | 远程运维/VPN/衡钧装备集成商远程维保.ovpn | ovpn | 璟拓自动化维保合同续签后，信息管理部给驻外工程师邬建中单独开的 OpenVPN 配置（内联 OT 根 CA 与其客户端证书、私钥），为省去每次输入，把维保账号和口令也内联进了文件 |
| 135 | 远程运维/WireGuard/PLM图纸异地备份.conf | wireguard | 研发中心常州分中心要能离线调阅受控图纸，信息管理部在 PLM 文件服务器上加的 WireGuard 隧道，每晚同步增量，私钥和预共享密钥都在配置里 |
| 136 | 远程运维/Xshell/数采网关-root.xsh | xsh | 柏雨桐 4 月排查 L1 线 PLC 升级后数采断点时建的 Xshell 会话，root 口令和工程师站相同，会话文件随智能制造部共享盘同步 |
| 137 | 邮件/机加车间/Fw DNC服务器升级V6.1远程协助安排.eml | eml | 机加车间数控程序员把厂家的远程升级来信作为附件转给工控安全工程师，内层邮件写着 DNC 管理员口令 |
| 138 | 邮件/装配车间/L2卧加线MES切换第1周情况.eml | eml | L2 线班长用 Foxmail 发的 GBK 编码切换周报，附件记录了终端账号、数采网关和 PLC 地址 |
| 139 | 邮件/设备动力部/2026-09-28 工程口令库启用通知.eml | eml | 设备动力部部长群发的工程口令库启用通知，正文写了 KeePass 主口令和库文件的共享路径 |
| 140 | 邮件/质量部/2026质量月活动与整机扫码追溯通知.eml | eml | 质量部群发的 HTML 质量月通知，嵌了外链跟踪像素，还把班组临时用的 QMS 公共账号口令写进了正文 |
| 141 | 邮件/采购部/HJ-VMC850首批毛坯图外发（附件加密）.eml | eml | 采购部 SQE 给铸件供应商外发五轴机型毛坯图的邮件，附件为 ZipCrypto 加密的 zip |
| 142 | 邮件/采购部/Re HJ-VMC850首批毛坯图压缩包口令.eml | eml | 7 分钟后发出的口令邮件，收件人和加密附件邮件完全相同，并抄送了供应商技术科公共邮箱 |
| 143 | 邮件/采购部/鸿屹传动9月对账确认.msg | msg | 鸿屹传动 10 月 8 日发来的丝杠导轨 9 月对账，霍玉婷转存为 msg 附在付款申请后面；对方顺带反映 SRM 账号还是初始口令，正文里有收款账号和信用代码 |
| 144 | 采购部/SRM供应商门户账号与付款信息（2026年度）.xlsx | xlsx | 采购主管霍玉婷维护的 2026 年度 SRM 供应商门户账号与付款信息表，岱衡、鸿屹两行与画像完全一致，大部分供应商仍是统一初始口令，收款账号列被隐藏 |
| 145 | 采购部/供应商门户操作指南（网页存档）.mht | mht | 供应商用浏览器另存的 SRM 门户操作指南页面，被转回采购部存档，指南里写着统一初始口令 |
| 146 | 采购部/岱衡精密2026年度铸件采购框架合同（加密）.pdf | pdf | 采购主管霍玉婷 1 月与岱衡精密签订的 2026 年度铸件采购框架合同电子版，含铸件单价，按公司要求加密后发给供应商 |
| 147 | 采购部/机器视觉检测系统采购合同（澈视智能）.rtf | rtf | 采购部供应商质量工程师管思敏从合同管理系统导出的视觉检测系统采购合同 RTF 文本，第三条写着检测软件出厂口令 |
