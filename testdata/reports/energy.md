# energy（能源）测试语料报告（2026-11-30 修复轮）

生成脚本：`testdata/generators/energy.py`（单位画像）+ `testdata/generators/energy/`（office、sheets、pdfimg、text、code、ops、mailarc 七个模块 + _util 共享工具）+ 共享库 `testdata/generators/_lib/`（corpus.py：落盘、种子、Windows 路径与口令登记检查；quota.py：README 第 2 节数量与篇幅下限检查）。

全部内容虚构。单位、人员、厂商、系统名均为编造；域名只用 `*.example`，公网地址只用 192.0.2.0/24、198.51.100.0/24、203.0.113.0/24，AWS 密钥只用官方 EXAMPLE 值。

## 0. 单位画像摘要

- 单位：坤舆能源集团有限公司及下属坤舆能源澄江发电有限公司（2×660MW 超超临界燃煤机组），域名 `kunyu-energy.example`，AD 域 `corp.kunyu-energy.example`（NetBIOS 名 KUNYU）。集团与电厂是两个法人，各有一个校验位有效的统一社会信用代码（集团代码与 manifest 的 organization.uscc 一致）。
- 部门 9 个：生产技术部、调度中心、信息中心、安全环保部、燃料管理部、设备部、财务部、综合管理部、运行部。
- 人员 55 名（姓名、拼音账号、部门、岗位、工号、手机、邮箱、身份证号、分机，按固定种子生成；含 2026 年 3 月入职的 5 名新员工与运行部五值轮值的 5 名值长）。
- 业务系统 14 个：1 号机组 DCS 工程师站、集控 SCADA、调度数据网接入、电力监控系统安全防护（横向隔离、纵向加密）、生产管理系统、燃料管理系统、ERP、远动 RTU、实时数据库（安全 II 区主站 cj-rtdb01 + 管理信息大区镜像 kyrtdb-mirror01）、两票系统、巡检 App 后端、视频监控平台、AD 域、运维堡垒机。
- 网络：管理信息大区 10.31.0.0/16（服务器 10.31.10.0/24、应用 10.31.20.0/24、III 区镜像 10.31.30.0/24、视频 10.31.40.0/24、桌面、VPN 地址池、灾备隧道分段），生产控制大区 192.168.31.0/24（安全 I 区 /25、安全 II 区 /25），互联网出口 203.0.113.0/28，调度数据网接入 198.51.100.0/29；核心设备 4 台（华为、H3C、Cisco、FortiGate 风格各一），另有 I/II 区防火墙 CJ-FW-ZONE12（.125/.129）、正向隔离装置 GLZ-01（.254，旧地址 .250 已停用）、UPS 管理卡 cj-ups01（.170，II 区）、TACACS 服务器 cj-tacacs01（.160，II 区）、时钟同步装置 cj-gps01（.110，兼 NTP 源）。
- 外部合作方 7 家（虚构，画像里各固定一份统一社会信用代码、对公收款账号、开户行）：衡远自控（DCS/RTU）、澜拓电力（SCADA/实时库/安全防护集成）、青岑安防（视频监控）、北辰燃料（电煤供应）、磐石检修（A 级检修承包商）、澄江港务、临港晋源（电煤供应）；厂家人员 11 名各有与画像一致的 VPN 账号（如 lantuo-xwj）。
- 时间线：2026 年 2—10 月。1 号机组 A 级检修：9 月 1 日解列、9 月 3 日开工、9 月 8 日揭缸、9 月 26 日 DCS 电源更换完成、10 月 20 日并网，总工期 50 天。37 张检修工作票（票号、专业、负责人、开完工日期、工时在 WORK_TICKETS 真值表中统一定义），值班日志、周报、交接班记录、工时统计、备件出库、操作票、扫描工作票全部引用同一份真值。
- 燃料结算口径：合同基准价 812 元/吨（4800 kcal/kg），每 100 kcal/kg 浮动 16 元（FuelSync.UnitPrice），年度计划量 48.8 万吨；3—8 月共 79 批次入厂台账、8 月北辰燃料三个结算批次、结算邮件三处共用同一公式与数据。
- 工控主机基线检查（2026 Q1）真值表：31 台主机、9 个检查项，检查报告与明细表由同一份 BASELINE_HOSTS 生成（符合 9、一般 17、严重 5，与 2025 年等保 H-01～H-04 一一对应）。
- A 级检修承包商 520 人（磐石检修，按班组人数不均匀分布、性别与姓名一致、考试有不及格者），入厂人员名单、加密资料包 30 人、门禁记录、聊天截图四处引用同一份名册。
- 共用口令 20 个（含轮换前旧值），跨格式口令复用组 19 组。

## 1. 数量统计

文件 147 个，埋设值 1239 个。

### 按格式（format）

|  |  |  |
|---|---|---|
| 7z: 1 | adoc: 1 | authorized_keys: 1 |
| bat: 1 | binary: 1 | bmp: 1 |
| bz2: 1 | c: 1 | cer: 1 |
| cfg: 2 | conf: 2 | crt: 1 |
| cs: 1 | csv: 2 | der: 1 |
| doc: 1 | docm: 1 | docx: 5 |
| drawio: 1 | eml: 6 | env: 1 |
| et: 1 | finalshell: 1 | gif: 1 |
| go: 1 | gz: 1 | har: 1 |
| html: 1 | ini: 1 | ipynb: 1 |
| java: 1 | jks: 1 | jpg: 3 |
| json: 1 | kdbx: 1 | key_openssh: 1 |
| key_pem: 1 | known_hosts: 1 | kt: 1 |
| log: 6 | md: 1 | mht: 1 |
| mobaxterm: 1 | msg: 1 | ncx: 1 |
| netdev: 4 | noext: 1 | odbc_ini: 1 |
| odp: 1 | ods: 1 | odt: 1 |
| ofd: 1 | openapi: 1 | ovpn: 1 |
| p12: 1 | pdf: 5 | pem: 1 |
| pfx: 1 | php: 1 | plist: 1 |
| png: 4 | postman: 1 | ppk: 1 |
| pptm: 1 | pptx: 2 | properties: 1 |
| ps1: 1 | py: 1 | rar: 1 |
| rb: 1 | rdp: 1 | reg: 1 |
| rs: 1 | rst: 1 | rtf: 1 |
| securecrt: 1 | sh: 1 | sql: 1 |
| sqlite: 1 | ssh_config: 1 | ssh_pub: 1 |
| tar: 1 | tf: 1 | tfstate: 1 |
| tfvars: 1 | tgz: 1 | tif: 1 |
| tnsnames: 1 | toml: 1 | ts: 1 |
| tsv: 1 | txt: 3 | vbs: 1 |
| vsdx: 1 | vue: 1 | webp: 1 |
| wireguard: 1 | xls: 1 | xlsm: 1 |
| xlsx: 5 | xml: 3 | xsh: 1 |
| xz: 1 | yaml: 2 | zip: 4 |

（docx+docm=6、xlsx+xlsm=6 且含 1 个 ≥500 行大表、pptx+pptm=3、pdf=5 含扫描件与加密件、图片 11、配置 14、日志 6、源代码 16/15 种语言、邮件 7、压缩包 11、网络设备 4 种厂商风格、运维连接 6、密钥证书 13、开发工具导出 7、远程工具会话 5。）

### 埋设值按实体类型（22 种全部 ≥3）

| 实体类型 | 个数 | 实体类型 | 个数 |
|---|---:|---|---:|
| access_key | 13 | account | 138 |
| bank_card | 16 | business_system | 14 |
| certificate | 5 | cidr | 11 |
| connection_string | 8 | credential | 149 |
| department | 12 | domain | 4 |
| email | 57 | host | 89 |
| id_card | 37 | ip | 135 |
| mac | 6 | organization | 43 |
| password_hash | 27 | person | 224 |
| phone | 205 | private_key | 5 |
| url | 27 | uscc | 14 |

### 7 种风险（声明该风险的文件数，每种 ≥4）

| 风险 | 说明 | 文件数 |
|---|---|---:|
| plaintext_credential | 明文凭据暴露 | 98 |
| password_reuse | 口令复用 | 72 |
| privileged_account_exposure | 高权限账号暴露 | 48 |
| default_or_weak_password | 默认 / 弱口令 | 36 |
| bulk_pii_exposure | 大量个人信息暴露 | 16 |
| sensitive_hidden_content | 隐藏内容含敏感信息 | 10 |
| external_reference_honeytoken | 外链 / 蜜标 | 8 |

### 28 个特征（声明该特征的文件数，全部 ≥1）

| 特征 | 文件数 | 特征 | 文件数 |
|---|---:|---|---:|
| attachment | 4 | comment | 4 |
| doc_properties | 28 | embedded_image_ocr | 3 |
| extension_mismatch | 1 | external_image | 2 |
| external_template | 1 | gbk_filename | 1 |
| hidden_column | 2 | hidden_row | 1 |
| hidden_sheet | 2 | hidden_slide | 2 |
| hidden_text | 2 | image_only_pdf | 1 |
| key_path_config | 8 | large_table | 2 |
| macro_flag | 3 | merged_cells | 6 |
| multi_row_header | 2 | nested_archive | 1 |
| non_utf8_encoding | 12 | password_required | 8 |
| pdf_launch_action | 1 | pdf_uri_action | 2 |
| revision | 2 | speaker_notes | 4 |
| unc_path | 5 | very_hidden_sheet | 1 |

### gaps（工具包不支持、未生成的附录 B 条目）

- xlsb：BIFF12 二进制工作簿没有可用的写入器
- ppt：PowerPoint 97 二进制记录树无生成工具，自行实现无法用 PowerPoint 验证
- wps / dps：WPS 文字 / 演示二进制格式没有公开规范，也没有 WPS 可供验证
- evtx：EVTX 为分块 + BinXML 模板的二进制格式（带 CRC），没有写入工具，且不允许导出本机真实日志
- mdb：Jet / ACE 格式未公开，没有写入工具

## 2. 修复记录

### 2.1 findings 逐条处理（blocker 1、major 10 全部已修；minor 19 条已修 17、不改 2）

| id | severity | 处理 | 改了什么（脚本文件与函数） | 怎么验证的 |
|---|---|---|---|---|
| energy-01 | blocker | 已修（选做法二） | `energy/_util.py` 新增 `rezip/docx_repeat_header_rows`；`energy/office.py` `_secprot_plan()` 表 1 改为两行表头（第 1 行“大区/安全区”纵向合并 + 第 2 行列名，两行都带 w:tblHeader），`_docx()` 对成品 zip 做确定性改写并保留 merged_cells | 解包 document.xml：第 1 表 12 行中前 2 行均带 tblHeader；validate 0 错误；coverage 的 multi_row_header 由本文件与承包商名单两处覆盖 |
| energy-02 | major | 已修 | `energy/office.py` `_baseline_report()` 按 BASELINE_HOSTS 真值表整篇重写（章节改为“检查概况/检查结果/存在严重问题的主机/一般问题/与 2025 年等保测评问题的对应/整改安排/复查”，逐台结论由 `baseline_stats()` 统计，无民航版套话） | peek 正文与新章节、数字（31 台、9/17/5）与明细表一致；xindustry 复扫（交付方复验）不再与 civil-aviation 同句 |
| energy-03 | major | 已修 | `energy/office.py` `_legacy_doc()` 重写为八条工程移交内容（合同号、DPU 28 对冗余、I/O 点数、FAT/SAT 验收、质保期、调试账号附记录），口令出现在“第八条调试账号记录”，删除与 media 相同的“厂家建议投运后由用户自行修改口令” | peek 正文八条结构；与 media 版无同句（跨行业扫描待交付方复验） |
| energy-04 | major | 已修 | `energy/ops.py` `_misc()` 用 `html_page(body_html=…)` 重写门户通知：发布部门/时间、结合 A 修承包商培训与两票账号自查的活动安排表、联系人分机，蜜标像素保留 | peek HTML：页面含门户元素与日程表；与 telecom 版无同句 |
| energy-05 | major | 已修 | `energy.py` 新增 BASELINE_HOSTS/BASE_ITEMS/baseline_level()/baseline_stats() 真值；`energy/sheets.py` `_baseline_detail()` 与 `energy/office.py` `_baseline_report()` 均由该真值生成，主表 31 台（含 cj-rtu01） | 明细表 31 行、结论列与报告 9/17/5 分类的数字完全一致；隐藏行为现场口令记录 |
| energy-06 | major | 已修 | `energy.py` 画像 `_PARTNER_DEFS/_build_partners()` 给 7 家合作方各固定一份 USCC/收款账号/开户行，ORG 增加 plant_uscc；`sheets._fuel_ledger()`、`mailarc._mails()`（结算 msg）、`pdfimg._fuel_contract()`、`office._contract_rtf()`、`sheets._payment_xls()`、`pdfimg._vpn_user_list()` 全部改为引用画像 | 三份文件（台账供应商表、结算 msg、合同 PDF）的北辰燃料 USCC 与收款账号逐字一致；电厂用 plant_uscc、集团公文用 group_uscc |
| energy-07 | major | 已修 | `energy.py` 新增运行部五值轮值 shift_lead()/shift_ops() 与调度中心四人轮值 dispatch_duty()/duty_dispatcher()；`pdfimg._operation_ticket_scan()`（发令人/受令人/监护人取当班值长与值班员）、`text._shift_handover_gbk()`（交接班值长取轮值）、`office._scada_handover()`（见证值长）、`office._overhaul_plan_encrypted()`/`_overhaul_kickoff_pptm()`（组织机构与现场联系人）、`pdfimg._scan_work_ticket()`（许可人取开工日值长）全部引用轮值 | peek 操作票 OCR：发令人=当日白班值长米春生，受令人/监护人=当班值班员钱勇/万军；交接班记录、值班日志、周报人名与轮值表一致 |
| energy-08 | major | 已修 | `energy/text.py` `_dispatch_log()` 整篇重写：A 修第 N 天由 `overhaul_day()` 按 9/1 解列、9/3 开工推导；1 号机解列后不再出现 AGC/负荷调整条目；新增交接班（夜班交白班/白班交夜班）、省调电话令、设备缺陷、工作票开完工（RK1-…-021、XX1-…-043、QJ1-…-011 等）、VPN 改 ACL、SNMP 核对条目；值班员一律取 `duty_dispatcher()`；`mailarc` 值班周报附件摘录与日志同一时间线 | peek 日志：9/2 答复“已解列停机，尚未开工”、9/3 起“A 修第 N 天”逐日递增；1 号机 9/1 后无 AGC 条目；交接班、工作票票号与 WORK_TICKETS 一致 |
| energy-09 | major | 已修 | 按口径（同文件 ≥10 个不同个人标识）逐个调整：`sheets._overhaul_hours_xlsm()`、`_payment_xls()` risks 去掉 bulk_pii；`code._sql()`（init_ticketdb.sql）去掉 bulk_pii；`pdfimg` 操作票/工作票 tif/结算 msg 去掉 bulk_pii；`ops._misc()` patrol_cache.db 用户扩为运行部 13 名轮值人员（手机号 ≥10）；`pdfimg._table_erp_payment()` 扩为 12 行（10 个银行卡号）；`_scan_id_copies()` 扩为四家厂家 11 人；加密 zip 的 30 人改为从 CONTRACTORS 520 人名册抽取（`mailarc._overhaul_entries()`）；燃料台账补回 bulk_pii（隐藏列 3 个银行卡 + 联系人手机 ≥10 个标识） | risk_audit：B> / B< 均为 0；带 bulk_pii 的 16 个文件全部经抽取器核对 ≥10 个个人标识（或声明 large_table） |
| energy-10 | major | 已修 | `energy/text.py` `_scada_points_tsv()` 重写：180 个真实测点（U1./U2./U0. 四段式命名，模拟量/开关量/指令量与单位对应，数值按量程给合理值），采集站统一为 OPC 采集接口机 cj-opc01（192.168.31.32） | peek tsv：U1.BLR.SH.MSP 主汽压力 MPa 25.88、U1.TUR.HP.EXT1T 抽汽温度 357.22 等，命名与接口说明 V3.2 一致；行数仍为 180 |
| energy-11 | major | 已修 | `energy/office.py` `_vpn_approval()` 访问目标改为 kyrtdb-mirror01（10.31.30.40），作业内容改为核查镜像服务器与同步延迟，堡垒机授权表列明“主站不授权”，保留“尝试访问主站被拦截”的作业记录 | peek 正文：访问目标、授权表、作业记录三处均指向镜像，主站地址只出现在“被拦截”记录 |
| energy-12 | minor | 已修 | `energy.py` PW 画像固定 DCS/SCADA 操作员站、路由器 enable、netops 各自口令（dcs_op=operator 出厂默认、scada_op、enable=Disp#En2022），域管理员按日期分 ad（2026-03-18 起）/ad_old；`mailarc` 2019 竣工 zip 的 Op#2019 改为 operator（出厂默认）；`ops._netdev()` 路由器 enable secret 用 Disp#En2022；pptx 隐藏页、台账隐藏表、交接班记录、便签照片、域控截图全部与画像一致 | grep 全部脚本无 Op#2019 / Ky-AD#Adm!2020 等旧值；peek 台账隐藏表与竣工 zip 口令一致 |
| energy-13 | minor | 已修 | ① `office._legacy_doc()`/`_baseline_report()`：engineer 口令统一为“2019 年 8 月改造移交后未更换（约 7 年）”；② `office._rtdb_interface()` 变更记录改为 V3.1（2026-03-12）“镜像服务器迁移至 10.31.30.40”，V3.2 只做口令轮换；③ `pdfimg._operation_ticket_scan()` 场景改为“A 修期间 6kV IA 段工作电源开关检查”配合 9/12 电气工作票；④ `text._shift_handover_gbk()` 改为汇报“进行中”的工作票（RK1-2026-09-032，9/14—9/23），不再出现“延期 12 天”；⑤ `office._vpn_approval()` 签字栏补齐作业结束后（5/15）的陪同人与账号注销确认 | peek 四份文件与 WORK_TICKETS 时间线一致；validate 0 错误 |
| energy-14 | minor | 已修 | `office._netsec_report_pptx()`：态势截图 dt 改为 2025-12-31 15:30、母版日期占位符经 `pptx_master_date()` 改为 2025/12/31；覆盖率改为 81%（年底）、2026Q1 达 94%；问题总数统一为 38（已闭环 31 项，余 7 项随 A 修） | peek 截图 meta/ocr：标题“2025 年网络安全态势”、时间 2025-12-31；幻灯片与备注数字一致 |
| energy-15 | minor | 已修 | `energy.py` `_build_contractors()`：TEAM_SIZES 按工种不均匀分布（28—78 人/班）、TEAM_FEMALE_RATE 按班组 0—12%、姓名与性别一致（男/女名字库分开）、考试 5% 不及格；`sheets._contractors()` 批注挂在第一个不及格单元格（`contractor_fail_cell()`）；特种作业证号改为“T+地区码+年份+7 位” | peek 名单：班组人数 41—78 不等；批注所在单元格分数 <80；ID 性别位与性别列一致 |
| energy-16 | minor | 已修 | `ops._opsconn()`：用与 证书/ca 同一确定性种子的内部根 CA 签发真实客户端证书（CN=lantuo-xwj）与私钥，经 `write_ovpn(ca=…, cert=…, key=…)` 内联真实 PEM | peek ovpn：<ca>/<cert> 均为 MII 开头的真实 base64（CN=Kunyu Energy Internal Root CA）；<key> 已登记 private_key |
| energy-17 | minor | 已修 | `ops._opsconn()` ncx 用 `with_data()` 把 SettingsSavePath 的 lcbnk 替换为 yin.lei；`ops._devtools()` ipynb 重排 JSON，把 metadata["lcbnk"] 改名为 kunyu-energy（含 owner） | peek ncx/ipynb：路径为 C:\Users\yin.lei\…；metadata 无 lcbnk 键 |
| energy-18 | minor | 已修 | `ops._keys()`：VPN 服务器证书 not_before=2026-08-20、365 天（到期 2027-08-20）；ERP 证书 2026-03-10 起 365 天（到期 2027-03）；与 证书/证书导入口令（勿外传）.txt 登记的到期月一致 | peek txt 与证书 meta（notAfter）一致；certutil/openssl 交叉验证通过（windows_check opc 15/15） |
| energy-19 | minor | 已修 | `pdfimg._assessment_report()`：删“（虚构）”，测评机构定名“江原电力测评中心”；新增“二、符合性说明”（按安全分区/网络专用/横向隔离/纵向认证逐项核对）与“五、低风险问题（节选）”节，问题数改为中文数字并注明合计三十八项 | peek PDF 文本：无“（虚构）”字样，结构含符合性说明；与 internet 版仅剩同类骨架的自然相似 |
| energy-20 | minor | 已修 | `pdfimg._vpn_user_list()` 第 2 页重写为“开通依据（审批单编号 YCYW-2026-0803～0806）/访问路径与堡垒机策略/账号与口令管理/到期回收流程”四节；表格列改为堡垒机授权目标（按厂家实际工作），衡远自控指向两票应用服务器与 fs01 的 dcs-config 共享 | peek PDF 第 2 页：无“用于 视频”“用于 机组 A 级检修承包商”式拼句；授权目标与画像一致 |
| energy-21 | minor | 已修 | `ops._netdev()` 路由器配置：TACACS→cj-tacacs01（192.168.31.160）、NTP→cj-gps01（192.168.31.110）、logging→cj-log01（192.168.31.113），extra_lines 增加 SPD-REAL/SPD-NONREAL 双 VRF、Tunnel1/Tunnel2（省调 198.51.100.6）与静态回程路由；`sheets._zones_drawio()` 三个大区方框坐标改为互不重叠、RTU 画入 I 区、防火墙用 .125/.129；`office._emergency_odt()` UPS 管理卡改为 cj-ups01（.170，安全 II 区，仅堡垒机可访问）；`office._secprot_plan()` 防火墙段落同步 | peek 路由器配置含 vrf/tunnel/route；drawio 坐标互不重叠；UPS/TACACS/NTP 地址在 drawio、预案、配置、台账四处一致 |
| energy-22 | minor | 已修 | `pdfimg._table_rtu_points()`：主站地址改 198.51.100.6，遥信地址改 1～5 段、遥测 16385 起、遥脉 25601 起；`_terminal_scada()` 截图主机改 cj-scada-os03（.43）；`_dashboard_unit()` 看板参数改 26.2 MPa/600 ℃；`text._sql_errorlog()` sa 失败与登录成功客户端限定 .41～.44 | Read 看图：RTU 点表地址分段正确、排查截图标题 cj-scada-os03、netstat 客户端 .43、看板 26.2 MPa/600 ℃ |
| energy-23 | minor | 已修 | 画像固定 VPN 账号命名（lantuo-xwj 等，VPN_EXPIRY=2026-10-31）；`mailarc` Fw 续期邮件账号与到期日同步、xz 归档日志账号改连字符；`ops._opsconn()` ovpn 同步 | grep 无 lantuo_xwj/hengyuan_lj/qingcen_txm；三处到期日均写 2026-10-31 |
| energy-24 | minor | 已修 | `text._vpn_log()` 重写：会话登录/登出严格成对、时间戳按作息加权（白天多夜间少）、针对 admin 的爆破段移到 14:02-14:58、封禁 15:02；`_access_csv()` 重写：9/1—9/7 全周、作息加权、本厂/承包商分池、承包商进工程师站室/网络机房可能被拒；`_collector_log()` 总召唤改固定 300 s 周期、异常穿插 | peek 三份日志：小时分布合理、无孤儿 logout、门禁覆盖 9/7、GI 间隔固定 5 分钟 |
| energy-25 | minor | 已修 | `energy.py` FUEL 口径（总量 48.8 万吨=月度计划合计、812/16 元公式）+ `_build_fuel_deliveries()` 不规则到货；`sheets._fuel_ledger()`、`pdfimg._fuel_contract()`（月度表+合计行）、`mailarc` 结算 msg、`code._cs()`（FuelSync.UnitPrice）共用同一公式 | peek msg 附件：5120 kcal→860 元/吨、5080→844、5210→876，金额=吨数×单价，与台账、合同一致 |
| energy-26 | minor | 已修 | 统一镜像对外接口（5450 网关 + 8086 REST，REST 路径 snapshot/history）：`text._rtdb_mirror_md()`、`_configs()` application.yml（mode=receive，只接收隔离装置外网侧 .254 推送）、`ops._opsconn()` odbc.ini 去掉 5432 rtmirror（换 ERP/PMS Oracle + FUELDB）、`ops._devtools()` ipynb 改走 8086 REST、`code._java()` 改 snapshot?tags=、`code` Python 采集脚本注释同步 | grep 无 points?tag、5432/rtmirror；接口说明返回码表注明“旧版 points 接口已于 V3.2 下线” |
| energy-27 | minor | 已修 | `energy.py` 画像新增 5 名 2026-03-16 入职员工（拼音.拼音账号），NEW_HIRE_ACCOUNTS 供截图使用；`pdfimg._terminal_ad()` 改用真新员工账号；通讯录含新员工 | Read 看图：命令行 5 个账号均为 zheng.yunxiang 等新员工格式，且在域账号导出与通讯录中存在 |
| energy-28 | minor | 已修 | 重复词已由 `office._secprot_plan()` 重写消除（“正向隔离装置（编号 GLZ-01）的内网侧地址为…”）；四份 docx 补实质内容而非泛化条款：SCADA 交接说明加“近半年故障处置记录”表与归档流程、审批单补作业记录与补丁编号、接口说明加返回码表/白名单流程/数据保持、基线报告按真值表重写 | `_docx()` 断言正文 ≥1500 汉字；peek 各文件无重复段落、结尾段为业务内容 |
| energy-29 | minor | 已修 | `ops._opsconn()` odbc.ini 换成三个自有数据源（ERP/PMS Oracle + FUELDB MySQL）与自己的注释；`text._configs()` .env 扩为 10 个变量（推送网关、回调地址、短信模板、日志级别等）；`mailarc._archives()` ticketdb sql.bz2 改为 pg_dump 多表导出（sys_param 多条 UPDATE + sys_dict + dept_scope INSERT + LDAP 只读账号） | peek 三份文件内容均为本行业业务；与 telecom/manufacturing 同类文件无同句（交付方复验） |
| energy-30 | minor | 已修 | 全部脚本按约定改型：服务器 FQDN 一律 host，证书 CN 的 domain 改 host（`ops._keys()`）；domain 类型只留给 corp.kunyu-energy.example（AD 域，域账号导出文件头、口令库邮件、kdbx 域管理员条目 URL）与 prod.kunyu-energy.example（hosts） | manifest 统计：domain 4 个（全部为裸域名）、host 89 个；无同一 FQDN 两种类型 |
| energy-07 备注 | minor | 不改 | — | 通讯录保留武超=综合管理部后勤主管的原岗位；所有运行/检修场景已改从运行部轮值名单取人，武超只出现在启动会“起重与起重机械”联系人（与其后勤职责相符） |
| energy-09 备注 | minor | 不改 | — | “A级检修工时与费用统计.xlsm”按 finding 建议去掉 bulk_pii（risks 留空，只有 4 个负责人姓名）；未按备选做法补手机号，因其业务上是内部工时台账 |

### 2.2 findings 之外顺带修复

- 上一任未完成部分的续修：`office._scada_handover()` 补“近半年故障处置记录”表与历史数据归档流程（正文 1359→约 1700 汉字）；`_vpn_approval()`、`_rtdb_interface()` 补实质段落至 ≥1500 汉字；`sheets.py` 补回被误删的 `make_vsdx` 导入；`pdfimg.py` 补回 `ids` 导入；`pdfimg._patch_guide()` 的 cj-av01 地址改为按主机名查真值表（原 BASELINE_HOSTS[27] 取错行）；结算台账删除已不存在的固定电话埋设值。
- 风险标签全量复查（`work/risk_audit.py`）：基线 flags={'B>': 16, 'G?': 25, 'P<': 5, 'T': 4, 'X<': 2, 'X>': 15} → 现在 flags={'G?': 16}，`>` / `<` 全部清零。
  - external_reference_honeytoken 去掉 15 个：hosts、traffic 日志、rsyslog conf、tnsnames、appsettings.json、request.ts、main.go、cert_check.rb、证书链 pem、p12、der、pfx、known_hosts、值班周报 eml、vsdx（均为 URL 文本或证书/hosts，非外链结构）；补上 2 个：运维口令库 eml 与 2026Q3 离线补丁包 zip（确有 UNC 路径）。
  - bulk_pii_exposure：去掉 9 个不够 10 人份的（工时 xlsm、付款 xls、init_ticketdb.sql、操作票、工作票 tif、结算 msg、检修计划 docx 之外的等）；保留/补足 16 个（含 patrol_cache.db 扩为 13 人、ERP 截图 12 行、身份证登记 11 人、加密 zip 30 人改自 520 人名册、燃料台账补回标签）。
  - plaintext_credential 补上 5 个：维保合同 rtf、黑启动预案 odt、入厂培训 odp、等保摘要 pdf、【网络安全周】eml、xsh、finalshell（可逆密文能读出口令）。
  - privileged_account_exposure 判定为普通账号而去掉 6 个：VPN 账号开通清单（厂家普通 VPN 账号）、SSL VPN 审计导出 csv、KyPatrol plist、ApiConfig.kt（patrol_test 调试账号）、自动登录两票.vbs（yxb_duty 值班公共账号）、id_ed25519.pub（公钥无凭据）；保留的 G? 判定见 2.3。
  - T 标记 4 个全部消除：main.go 机器人令牌改为非哈希形状（kybot…）；Cisco type 7 可逆密文改记 credential（`_cred_plants()`）；xsh / finalshell 的存储串改记 credential。
- 路径全部保持稳定，无删除文件、无删除标注（bulk_pii 的 9 处属于“标注本身错误”，按口径改为让文件真的具备标签或去掉错标）。
- 总控抽查后补充：`截图/ERP付款审批列表截图.png` 的单号原为公差 7 的等差数列（FK202603100、3107、…），一眼可见程序感——`pdfimg._table_erp_payment()` 改为按提交日期加不连续流水的固定序列（FK20260309-006、0310-002、0310-017…0317-007，日期分段且批次内不连续），收款账号与金额的随机序列不变（生成后 Read 看图确认：12 行单号无等差规律、账号金额与改前一致）；改后重跑 accept.py 仍为 `RESULT energy: ALL PASS`（tmp/accept-energy-2.txt）。
- `_lib/` 未改动；`testdata/tools/` 未改动。

### 2.3 risk_audit G? 逐个判定（16 个，机器判不了的 privileged_account_exposure）

| 文件 | 判定 | 理由 |
|---|---|---|
| 汇报材料/调度数据网接入改造方案（评审稿）.pptx | 保留 | netops 为网络设备 privilege 15 管理账号，且备注含 enable 口令归属说明 |
| 网络拓扑/生产控制大区安全分区示意.drawio | 保留 | RTU 节点属性含 maint 维护账号与维护口令（可重配远动装置） |
| 运维手册/工控主机离线补丁与病毒库更新操作指引.pdf | 保留 | engineer 为 DCS 工程师站本地管理员（组态授权） |
| 运行部/集控值长交接班记录（2026-09-15夜班）.txt | 保留 | 注意事项写明 DCS 工程师站管理员口令 |
| 信息中心/域账号导出（2026-03-31）.txt | 保留 | 含 Domain Admins 组成员名单（信息中心 5 人） |
| 运维手册/调度数据网路由器日常巡检手册.rst | 保留 | netops 登录口令 + enable 特权口令 |
| 数据采集/…/iec104.py、远动/rtu-tools/rtu_cfg.c | 保留 | RTU 维护账号 maint 及口令（设备特权维护） |
| SCADA/工程师站/映射历史共享.bat | 保留 | KUNYU\svc_scada 域服务账号凭据映射 SCADA 补丁共享 |
| 网络设备/调度数据网/CJ-DISP-RTR01_running-config.cfg | 保留 | 网络设备特权配置（enable secret、type 5/7/9） |
| 远程运维/SecureCRT/Sessions/ERP应用服务器.ini | 保留 | oracle 数据库维护账号及口令 |
| 运维密钥/rtdb-mirror/authorized_keys | 保留 | root 账号的密钥授权文件（root 授权属高权限暴露） |
| 运维手册/DCS工程师站自动登录.reg | 保留 | engineer 本地管理员口令写入 Winlogon |
| 邮件/信息中心/2026-07-01 运维口令库启用通知.eml | 保留 | 口令库主口令可打开含域管理员、堡垒机口令的库 |
| 归档/厂家交付/澜拓SCADA补丁V5.2.3交付包.rar | 保留 | lantuo_ws 系统级维保账号口令 |
| 归档/传输/工控主机加固脚本说明.txt | 保留 | KUNYU\svc_harden 域服务账号凭据 |

## 3. 跨行业相似项处理（review/cross-industry-evidence.json 的 energy 条目）

| 本行业文件 | 对方 | 判断 | 处理 |
|---|---|---|---|
| 安全防护/2026年第一季度工控主机基线检查报告.docx | civil-aviation 第三季度检查报告（shared ×2） | 照抄换名 | 按 energy-02 整篇重写（真值表驱动、章节与句式均不同） |
| 档案/2019年DCS改造竣工资料移交清单.doc | media 2018 年移交单（shared） | 照抄换名 | 按 energy-03 重写为八条工程移交，删除同句 |
| 综合管理/内网门户/网络安全宣传周通知.html | telecom 反诈宣传月通知（shared ×2） | 照抄换名 | 按 energy-04 重写门户通知，删除同句 |
| 安全防护/2025年度…等保测评报告（摘要）.pdf | internet 屿集App等保摘要（shared：“高风险 N 项、中风险 N 项、低风险 N 项”句式） | 骨架相近（自然相似） | 按 energy-19 加符合性说明与低风险节，数字句改为中文数字并注明合计三十八项；作为同类文件的骨架相似保留 |
| 证书/vpn/vpn-fullchain.pem | manufacturing srm-fullchain.pem（similar 0.71） | 同一工具包证书产物的自然相似 | 不改；均为同一内部根 CA 自签链的必然形态 |
| 备份/RTU配置备份/cj-rtu01_cfg.dat | internet hsm-01 bin、securities bp-dg01 dat（similar 0.68-0.71） | 同一工具包二进制产物（binary_blob）的自然相似 | 不改 |
| 日志/sslvpn/sslvpn-auth-2026-09-03.log | manufacturing sslvpn 日志（similar 0.69） | 同格式日志的自然相似；事件序列已按本行业业务重写（爆破段、会话配对、作息分布） | 已重写，保留格式级相似 |
| 巡检App/patrol-push/.env | manufacturing srm-notify/.env（similar 0.68） | 有模板痕迹 | 按 energy-29 扩为 10 个巡检推送业务变量 |
| 信息中心/ODBC/odbc.ini | telecom、securities 的 odbc.ini（similar 0.67-0.68） | 有模板痕迹 | 按 energy-29 换为三个 Oracle/MySQL 数据源与自有注释 |
| 归档/数据库/ticketdb-config-20260815.sql.bz2 | manufacturing qms-sys-param sql.bz2（similar 0.71） | 有模板痕迹（只有两条 UPDATE） | 按 energy-29 改为 pg_dump 多表导出 |

## 4. 验收结果（accept.py 实际输出，日志在 WS\tmp\accept\energy\）

| 检查 | 结果 |
|---|---|
| 1 生成 | 退出码 0（49 s）；末行“数量与篇幅下限：全部满足”：files=147，planted=1239，reuse_groups=19，gbk=6，utf16=5，crlf=20 |
| 2 validate --strict | `汇总：文件 147 个（3500.4 KB），埋设值 1239 个：已核验 1239（其中依据 ocr_text 88）；错误 0，警告 0。通过`（基线 baseline/validate-energy.txt 错误 31 → 现在 0） |
| 3 确定性 | `共 148 个文件，不一致 0 个。两次生成一致`（PYTHONHASHSEED=1 与 =2） |
| 4 winpath_check | `路径检查：文件与目录 289 个，压缩包成员 18 个，问题 0 个。通过` |
| 5 coverage | `\| energy \| 147 \| 1239 \| 6 \| 3253.3 \| 100 \| 7 \|`；“fmtkit 支持但尚未覆盖的附录 B 条目（0）：无”；7 种风险全部非 0；“没有任何文件触发的结构（0）：无” |
| 6 windows_check（原样） | `合计 55 项：失败 2，跳过 3`（见下表） |
| 6b windows_check（ACL 修复） | 见下表与说明 |
| 结果 | `RESULT energy: ALL PASS` |

windows_check 两张汇总表（本机 Windows 10 / Python 3.12）：

```text
⑥ 原样运行                     通过  失败  跳过        ⑥b 包装运行（普通 ACL 临时目录）  通过  失败  跳过
7z                0      0      1        7z                0      0      1
tar               6      0      1        tar               6      0      1
openssl           0      0      1        openssl           0      0      1
sshkeygen         5      1      0        sshkeygen         6      0      0
certutil          6      0      0        certutil          6      0      0
opc              15      0      0        opc              15      0      0
gdi              10      0      0        gdi              10      0      0
edge              0      1      0        edge              0      1      0
pdf               5      0      0        pdf               5      0      0
jet               2      0      0        jet               2      0      0
richedit          1      0      0        richedit          1      0      0
合计 55 项：失败 2，跳过 3                 合计 55 项：失败 1，跳过 3
```

- ⑥ 的 2 类失败均为简报预告的环境性失败：`ssh-keygen -y …bad permissions`（Python 3.12 tempfile 目录带 OWNER RIGHTS ACE，Win32-OpenSSH 拒绝；⑥b 中通过）与 `Edge 解码 …webp：Edge 没有输出结果`（本机 Edge 无头模式对任何页面都不输出）。⑥b 除 Edge 外失败为 0；Edge webp 解码在本机无法运行（环境原因），需要我方在 Windows 上复验。
- 跳过项 3 个及原因：7z（本机未装 7-Zip）、`tar -xf scada-his-logs-202609.7z`（系统自带 bsdtar 不带 liblzma，解不了 LZMA/LZMA2 的 7z，由 7-Zip 检查覆盖——但本机没有 7-Zip，所以 7z 压缩包在本机没有交叉验证）、openssl（未找到 openssl）。
- 工具链说明（如实）：accept.py 的 ⑥b 自动判定在本机误判——它以相对路径调用 `wc_run.py` 且 cwd 切入 tools 目录，导致 `sys.path` 插入失效（6b 日志为 ModuleNotFoundError），而判定逻辑只检查输出中的“失败”行，崩溃被当作 0 失败通过。本报告的 ⑥b 表来自手动以绝对 tools 路径重跑 `python -I work\wc_run.py <bundle>\testdata\tools ../corpus/energy` 的真实输出（`tmp/wc6b-manual.txt`）。建议修正：accept.py 调用 wc_run 时传绝对 tools 路径，或在 wc_run.py 内对参数做 `Path.resolve()`；判定前检查输出含“合计”行。

### 第 9 项抽查清单（12 个文件，均用 peek/解包或 Read 打开）

| 文件 | 类别 | 结论 |
|---|---|---|
| 运行交接/SCADA工程师站交接说明（钱勇→万军）.docx | docx | 正文约 1700 汉字，含交接背景/设备/账号（口令为隐藏文字）/巡检要点/故障处置记录表，无占位文字 |
| 安全防护/电力监控系统安全防护总体方案（2026版）.docx | docx | 第 1 表前 2 行均为 w:tblHeader（两行表头），纵向合并为正文列，无重复词 |
| 燃料管理/2026年燃料入厂验收与结算台账.xlsx | xlsx | 79 批次台账 + 供应商表 + 结算口径表，单价=812+floor((热值-4800)/100)×16，隐藏列为收款账号 |
| 承包商管理/1号机组A级检修承包商入厂人员名单.xlsx | xlsx | 520 人、班组 41—78 人不等、hidden_column L 列、comment 挂在不及格单元格 |
| 运行部/1号机组6kV厂用电倒闸操作票（扫描件）.pdf | pdf | 两页扫描图 OCR 与登记一致：发令人米春生（当日值长）、口令 operator（出厂默认） |
| 安全防护/2025年度电力监控系统等保测评报告（摘要）.pdf | pdf | 无“（虚构）”，含符合性说明与 H/M/L 编号问题表 |
| 设备部/SCADA历史库测点导出.tsv | 文本 | 180 行真实测点（四段式命名、单位对应、cj-opc01 采集） |
| 调度中心/调度值班日志（2026年9月1日-9月10日）.log | 日志 | 时间线连贯：9/1 解列、交接班轮值、A 修第 N 天递增、工作票开完工 |
| 邮件/调度中心/调度值班周报（第37周）.eml | 邮件 | GBK 编码、附件摘录与日志同时间线（第 37 周=9/7-9/13） |
| 邮件/燃料管理/北辰燃料8月结算确认.msg | 邮件 | USCC/收款账号与画像一致，三批次单价按合同公式 |
| 远程运维/VPN/坤舆能源远程运维.ovpn | 配置 | 内联真实 CA/客户端证书（MII 开头），账号 lantuo-xwj |
| 截图 4 张（SCADA 排查 png、检修协调群 jpg、域控 PowerShell png、视频登录页 gif） | 图片 | Read 看图：中文真实字形、埋设值在图上可见、os03/.43、新员工账号格式、品牌区单位名称均正确 |

结论：内容真实、无占位文字、无重复段落；图片中文清晰可读。

## 5. 没做到的地方与不满意的样本

- ⑥b 的 Edge webp 解码在本机无法运行（本机 Edge 无头模式对任何页面都不输出，包括空白页），该项需要我方在 Windows 环境复验；此外 7z 压缩包在本机没有交叉验证（无 7-Zip，bsdtar 无 liblzma），openssl 缺失使证书链的 openssl 侧校验跳过（certutil/Windows.Data.Pdf/GDI+/Jet/RichEdit 均已通过）。
- accept.py ⑥b 自动判定的误判（相对路径导致 wc_run 崩溃被当作通过）未修——accept.py 属工作目录共享工具，不在本行业授权修改范围内；已用手动重跑代替并在第 4 节如实说明，建议由总控修正。
- 附录 B 中 xlsb、ppt、wps、dps、evtx、mdb 6 项工具包不支持，按 gaps 登记，未生成。
- 华为 VRP、H3C Comware、FinalShell 的口令密文是工具包生成的“格式正确的虚构密文”（meta real=False），不能被真实算法解开；Cisco type 5/7/9、FortiOS ENC/SH2、SecureCRT、Navicat、Xshell 用真实算法。
- 7z 用纯 Python 的 `seven_zip_py`（不加密）；加密压缩包只有 ZipCrypto zip 一种；rar 只有存储方式。
- KeePass 库 5 个条目、巡检 SQLite 3 张小表，体量偏小（保留 duet 轮原状）。
- 工具包的密钥缓存会写 `testdata/tools/.fmtkit-cache/`（工具包自身行为，源码 sha256 校验一致），打包时未包含。
- 跨行业复扫（xindustry.py 全量 12 行业）需在 12 个行业全部重新生成后由总控统一执行；本报告的同句消除依据是逐文件重写与 peek 比对，最终以复扫为准。

## 6. 文件计划与场景清单

147 个文件的路径与场景同 duet 轮底稿（`testdata/duet/reports/energy.md` 附录），本轮全部路径保持不变；仅内容按第 2 节修复记录重写。变化较大的文件：基线检查报告/明细、DCS 竣工移交清单（doc 与 zip）、网络安全宣传周通知.html、SCADA 测点导出 tsv、调度值班日志/周报/交接班记录、sslvpn 日志、门禁记录 csv、collector 日志、实时库镜像部署说明/application.yml、odbc.ini、煤耗分析 ipynb、燃料台账/合同/结算 msg、VPN 账号开通清单与审批单、倒闸操作票与热控工作票扫描件、路由器配置、drawio、黑启动预案、证书三件（pem/p12/txt）与 ERP 证书等。
