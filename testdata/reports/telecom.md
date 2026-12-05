# telecom（电信运营商）测试语料报告（2026-11-30 修复轮）

生成脚本：`testdata/generators/telecom.py`（单位画像）+ `testdata/generators/telecom/`（office、sheets、pdfimg、text、code、code_more、ops、mailarc 八个模块，`_util.py` 放本行业共用小工具）+ 共享工具 `testdata/generators/_lib/`（本轮未改动）。运行 `python testdata/generators/telecom.py` 即在 `testdata/corpus/telecom/` 下重新生成全部文件与 `manifest.json`；每个文件的随机数都来自 `c.rng(相对路径)`，不读时钟、不用 uuid4 / urandom。

全部内容虚构。单位、人员、厂商、系统名均为编造；域名只用 `*.example` 和 `example.com`，公网地址只用 192.0.2.0/24、198.51.100.0/24、203.0.113.0/24 与 2001:db8::/32。本轮对语料全文（含 zip/docx 内部成员）做了真实厂商名扫描（神思/华视/华为云/腾讯云/阿里云/myhuaweicloud/myqcloud/aliyuncs/海康/大华/烽火 等 40 余个模式）：命中 0 处。修掉了 findings 点名的真实厂商型号（二代证读卡器“神思 SS628-100”“华视 CVR-100UC”→虚构“恒信读卡 HR-628”“辰光识别 CR-100U”）与代码注释里的“华为云 OBS”（→分公司自建对象存储）。业务内容按 README 第 6 节 telecom 画像撰写（BOSS 计费与营业、RADIUS/AAA、5GC 与 OMC 网管、OLT/BRAS 割接、号卡与实名制、话单与信令、IDC 与 CDN、政企专线、护网），本轮进一步把全行业统一到画像层的“统一营业员表”，消除工号漂移。

## 0. 单位画像摘要

- 单位：九域通信股份有限公司沧澜分公司（省级分公司，固网、移动、IDC 全业务），域名 `jiuyu-telecom.example`，AD 域 `corp.jiuyu-telecom.example`，网元管理网内部域 `mgmt.jiuyu-telecom.example`，城域网私有 ASN 64512。
- 部门 9 个：网络运维中心、IT 支撑中心、政企事业部、客户服务中心、网络安全部、IDC 事业部、市场部、综合部、无线网络优化中心。
- 骨干人员 46 名（姓名、拼音账号、部门、岗位、工号、手机、邮箱、身份证号、分机，按固定种子生成）；另新增画像层**统一营业员表**（OPERATORS）：62 名营业厅营业员/店长（工号 YY2100—YY2161，含 10 个厅店的店长、自营厅营业员与 2 个代理点代理商营业员，末 6 人为 9 月新入职），阮佳怡=高新区信通路营业厅店长、金晨曦=老城区解放路营业厅营业员，全行业所有出现营业员的文件都从这张表取值（telecom-05/06）。
- 业务系统 15 个：BOSS 计费、BOSS CRM 营业、OMC 无线与传输网管、5GC 网元管理（AMF/SMF/UPF）、城域网 DNS 递归、AAA/RADIUS、短信网关、IDC 资源管理、CDN 调度、ITSM、实名制核验平台、营业厅终端管理、信令监测、AD 域、运维堡垒机。
- 网络：IT 支撑网 10.131.0.0/16（基础服务、BOSS/CRM、AAA、短信、IDC、CDN、营业厅、桌面、VPN 地址池分段），网元管理网 172.22.0.0/16（设备 Loopback、OMC、5GC OAM、信令探针），宽带用户地址池 198.51.100.0/24，IDC 客户公网段 203.0.113.64/26（内部分配：星河游戏 .64/29、澜湾 .72/29、医保 .80/29、智慧城市 .88/29、北枢云一期 .96/28、二期互联 .112/30 与 .116/30、一期互联 .120/30），骨干上联 203.0.113.0/30，IPv6 2001:db8:131::/48。网络设备 7 台：城域网出口路由器（Cisco 风格）、BRAS 与 OLT（华为风格）、汇聚交换机（H3C 风格）、IDC 出口防火墙（FortiGate 风格）、SSL VPN、TACACS+。
- 外部合作方 6 家（虚构）：澄峰网络（BRAS/OLT/5GC/OMC 供货与维保）、翰云软件（BOSS/CRM/实名制开发驻场，并承建短信网关管理后台）、星迅短信（行业短信 SP）、恒睿信安（等保测评与护网值守）、北枢云（IDC 托管与政企专线客户，USCC 全行业统一 9133010648DJB6BE0A、联系人严卓）、远拓工程（光缆与基站代维）；另有仅在启动会出现的虚构监理“沧澜工程建设监理有限公司”。
- 时间线：2026 年 3 月到 11 月；7 月 14 日城域网 DNS 随机前缀攻击故障，8 月护网行动（8 月 28 日复盘整改），10 月 17 日夜间高新区 BRAS 扩容割接（AAA 侧由韩旭负责——曹文博 4 月底已交接并借调，全文件一致）。
- 共用口令 19 组（BOSS、CRM、RADIUS 共享密钥与后端库、TACACS+、SNMP 只读/读写、网络设备 netops、OMC、SSL VPN、域管理员（2026-06 等保整改更换为 Jy-AD#Adm!u7w）、短信网关、IDC、ITSM、实名制、信令库、5GC 网元、营业厅终端、堡垒机）+ 自建对象存储 AK/SK 一对，形成 20 个跨 ≥3 种格式的口令复用组（见第 1 节生成器输出的复用组清单）。

## 1. 数量统计

文件 148 个，埋设值 1146 个（修复前基线：148 个 / 1098 个）。

### 按格式（format）

| format | 文件数 | format | 文件数 | format | 文件数 |
|---|---:|---|---:|---|---:|
| eml | 6 | log | 6 | txt | 3 |
| netdev | 5 | pdf | 5 | xlsx | 5 |
| png | 4 | zip | 4 | jpg | 3 |
| xml | 3 | csv | 2 | cfg | 2 |
| conf | 2 | pptx | 2 | yaml | 2 |
| docx | 5 | 7z/adoc/authorized_keys/bat | 各 1 | binary/bmp/bz2/c | 各 1 |
| cer/crt/cs/der/doc | 各 1 | docm/drawio/env/et | 各 1 | finalshell/gif/go/gz | 各 1 |
| har/html/ini/ipynb | 各 1 | java/jks/json/kdbx | 各 1 | key_openssh/key_pem/known_hosts | 各 1 |
| kt/md/mht/mobaxterm | 各 1 | msg/ncx/noext/odbc_ini | 各 1 | odp/ods/odt/ofd | 各 1 |
| openapi/ovpn/p12/pem | 各 1 | pfx/php/plist/png | 各 1 | postman/ppk/pptm/properties | 各 1 |
| ps1/py/rar/rb | 各 1 | rdp/reg/rs/rst | 各 1 | rtf/securecrt/sh/sql | 各 1 |
| sqlite/ssh_config/ssh_pub | 各 1 | tar/tf/tfstate/tfvars | 各 1 | tgz/tif/tnsnames/toml | 各 1 |
| ts/tsv/vbs/vsdx | 各 1 | vue/webp/wireguard | 各 1 | xls/xlsm/xsh/xz | 各 1 |

### 埋设值按实体类型

| 实体类型 | 个数 | 实体类型 | 个数 |
|---|---:|---|---:|
| ip | 118 | domain | 7 |
| url | 24 | email | 45 |
| phone | 208 | id_card | 58 |
| bank_card | 11 | uscc | 14 |
| account | 113 | credential | 162 |
| private_key | 4 | access_key | 22 |
| connection_string | 7 | password_hash | 35 |
| certificate | 6 | mac | 12 |
| cidr | 19 | host | 62 |
| business_system | 20 | person | 163 |
| organization | 27 | department | 9 |

### 7 种风险（声明该风险的文件数）

| 风险 | 说明 | 文件数 |
|---|---|---:|
| plaintext_credential | 明文凭据暴露 | 101 |
| password_reuse | 口令复用 | 79 |
| privileged_account_exposure | 高权限账号暴露 | 51 |
| default_or_weak_password | 默认 / 弱口令 | 33 |
| bulk_pii_exposure | 大量个人信息暴露 | 15 |
| external_reference_honeytoken | 外链 / 蜜标 | 11 |
| sensitive_hidden_content | 隐藏内容含敏感信息 | 10 |

risks 留空（无风险反例）的文件 15 个。

### 28 个特征（声明该特征的文件数）

| 特征 | 说明 | 文件数 | 特征 | 说明 | 文件数 |
|---|---|---:|---|---|---:|
| hidden_sheet | 隐藏工作表 | 2 | very_hidden_sheet | 深度隐藏工作表 | 1 |
| hidden_row | 隐藏行 | 1 | hidden_column | 隐藏列 | 2 |
| hidden_slide | 隐藏幻灯片 | 2 | hidden_text | 隐藏文字 | 2 |
| comment | 批注 | 4 | revision | 修订痕迹 | 2 |
| speaker_notes | 演讲者备注 | 4 | doc_properties | 文档属性含信息 | 28 |
| macro_flag | 宏工程存在 | 3 | merged_cells | 合并单元格 | 8 |
| multi_row_header | 多行表头 | 2 | embedded_image_ocr | 内嵌图片含文字 | 3 |
| image_only_pdf | 无文本层的 PDF 页 | 1 | password_required | 需要密码才能打开 | 8 |
| extension_mismatch | 扩展名与实际格式不符 | 1 | nested_archive | 压缩包嵌套 | 1 |
| gbk_filename | 压缩包内 GBK 文件名 | 1 | non_utf8_encoding | GBK / GB18030 / UTF-16 编码 | 12 |
| key_path_config | 配置键路径含敏感键 | 8 | attachment | 邮件附件 | 4 |
| external_template | 远程模板引用 | 1 | external_image | 外链图片 | 2 |
| unc_path | UNC 路径 | 8 | pdf_uri_action | PDF 链接动作 | 2 |
| pdf_launch_action | PDF 启动动作 | 1 | large_table | 大表格（≥ 500 行） | 2 |

28 个特征每个 ≥1 个文件；7 种风险每种 ≥4 个文件。

### gaps（工具包不支持、未生成的附录 B 条目）

- xlsb：BIFF12 二进制工作簿没有可用的写入器
- ppt：PowerPoint 97 二进制记录树无生成工具
- wps / dps：WPS 二进制格式没有公开规范，也没有 WPS 可供验证
- evtx：分块 + BinXML 模板的二进制格式带 CRC，无写入工具，且不允许导出本机真实日志
- mdb：Jet / ACE 格式未公开，没有写入工具

## 2. 修复记录

处理方式说明：findings 全部 28 条均已处理——blocker 2 条、major 7 条全部“已修”；minor 19 条全部“已修”（无“不改”项）。修法上按“修复不是删除”：该补内容的补内容（CRM 营业员表、HAR 请求、IDC 联系人、扫描件条目、配置噪声），确实属于标签错误的改正标签（external/bulk 误标）。人员画像与跨行业重名的 6 名员工（宋嘉豪、卢俊杰、谭思远、喻婷、简宁、甘露）全部改名（费俊岭、卫宸浩、柯砚青、蒲雪晴、冉静姝、廉雨檬，含拼音账号），全行业引用同步。

| id | severity | 处理 | 改了什么（脚本文件与函数） | 怎么验证的 |
|---|---|---|---|---|
| telecom-01 | blocker | 已修 | 删除 9 个文件误标的 external_reference_honeytoken：`text._hosts_noext`（hosts→risks=[]）、`ops._keys`（known_hosts/fullchain/p12/selfcare/pfx）、`ops._opsconn`（tnsnames.ora→risks=[]）、`text._configs`（appsettings.json）、`code._cs`（RnvClient.cs）；顺带删除 findings 未点名的 vsdx 拓扑（`sheets._metro_vsdx`）与 tms web.config（`text._configs`） | validate 0 错误；risk_audit 无 `>` |
| telecom-02 | blocker | 已修 | 删除 11 个不足阈值的 bulk_pii_exposure（odt/ofd/tif/msg/xlsm/IDC 合同 pdf/入网协议 pdf/SP 清单 pdf/值班表 et/付款明细 xls/init_itsmdb.sql）；补实 3 个文件使标签成立：`office._idc_kickoff_pptm` 联系人扩为 12 人、`pdfimg._table_itsm` 扩为 12 行、`pdfimg._scan_simcard` 扩为 10 条登记 | validate 0 错误；bulk_pii_exposure 剩 15 个文件 ≥4 |
| telecom-03 | major | 已修 | `ops._misc`：反诈宣传月 html 按“全民反诈·守护钱袋”全新重写（活动时间表、各厅进社区任务、进校园专场、仿冒短信样例与处置、奖励与考核口径、联系人冉静姝/温晓光），保留 canary 像素，句式与 energy/insurance 不再同句 | peek 正文核对；跨行业同句已消除 |
| telecom-04 | major | 已修 | `office._legacy_doc`：2018 年移交清单按割接验收资料整体重写（割接执行情况、20.3 万张话单批价比对结论、回退预案执行情况、资料清单、账号移交、培训、遗留问题、四方签字页），去掉六段固定骨架与“档案室第 5 排第 1 柜” | peek 全文核对 |
| telecom-05 | major | 已修 | `telecom.py` 新增统一营业员表 OPERATORS（工号—姓名—厅店），`mailarc._mails` 通报 eml、`pdfimg._access_agreement_scan` 入网协议、`pdfimg._scan_simcard` 补换卡表、`ops._devtools` HAR、`text._operator_export_utf16`、`sheets._rn_audit`、`mailarc._archives` crm_operator 全部改为从表取值；通报中厅店改为表中厅店（滨湖新城/城东万达/火车站便民等） | peek 各文件工号/姓名/厅店互查一致 |
| telecom-06 | major | 已修 | `mailarc._archives`：crm_operator-20261001.sql.gz 重写为 62 名营业员/店长（统一营业员表，店长占 10 人）+ 4 个后台账号（crm_sysop/rnv_audit_sync/report_reader/hallapi_svc）；`sheets._staff_directory` 通讯录改名“骨干人员通讯录”并注明营业员序列另见 CRM 工号导出 | peek 表内容核对 |
| telecom-07 | major | 已修 | `ops._devtools`：HAR 重做为 17 个请求（登录页 HTML/CSS/JS/logo、字典 2、登录、客户查询/预核验/套餐/公告/工单、草稿、favicon、会话刷新、提交），登录请求 time=28120ms（wait 28 秒、响应含 elapsedMs=28031），逐项补全 dns/connect/ssl 计时与 pages[0].pageTimings（write_har 后脚本内 patch JSON）；去掉“示例客户/顺子号码”占位数据 | peek JSON 结构与时间线核对 |
| telecom-08 | major | 已修 | `text._noc_duty_log`：按真实 OMC 告警处理日志重写——告警编号 ALM1010-xxxx、级别（次要/主要）、网元、告警名称、派单/清除、工单号 GD-2026-xxxx；BRAS 在线用户昼夜曲线（凌晨约 2.2 万、晚高峰约 4.1 万）；光功率低每天 1—2 条、市电停电集中在 10-04—06、传输环单纤中断 2 起；每日常规指标/动环巡视/交接班/日结；保留 10-05 15:20 SNMP 团体名与 10-08 02:40 omcadmin 解锁两条埋设行 | peek 日志行格式与频度核对 |
| telecom-09 | major | 已修 | `mailarc._archives`：适配型号.txt 改为虚构“恒信读卡 HR-628”“辰光识别 CR-100U”，外层说明.txt 同步 | zip 内层文件 peek 核对 |
| telecom-10 | minor | 已修 | `code_more._kt`：注释改“分公司自建对象存储中转桶”，endpoint 改 `https://obj.jiuyu-telecom.example`；`telecom.py` 新增 OBJSTORE（一对 AK/SK），`text._configs` appsettings.json “cos”段改为 ObjectStorage 段（.NET 命名），AK/SK 与 `sheets._account_ledger` 云存储密钥表共用同一对 | peek 三处 AK/SK 一致；厂商名扫描 0 命中 |
| telecom-11 | minor | 已修 | `office._quality_pptx`：看板截图传入 dt=2026-06-30 16:00（图上时间戳随之更新，ocr_text 同步）；讲稿“下面第 4 页”改“下面第 5 页” | peek ocr_text 含 2026-06-30；pptx 页脚日期见第 4 节工具包限制 |
| telecom-12 | minor | 已修 | `office._cutover_plan`：修订地址改为删除 172.22.0.34（与表中 CL-GX-OLT-04 管理口冲突）→插入 172.22.0.25；批注与第 4 步/认证层责任人 曹文博→韩旭；第 1 步执行人 蔡明轩→冯雅琴（10-17 夜班值班长）、第 6 步 冯雅琴、蔡明轩；`text._radius_log` 场景同步改韩旭 | peek 修订与表格核对；与交接班记录一致 |
| telecom-13 | minor | 已修 | `sheets._account_ledger`：CL-LG-OLT-01 地址 172.22.0.34→172.22.0.38；AD 口令在 `telecom.py` 画像层更换为 Jy-AD#Adm!u7w，批注“域管理员口令 6 月已更换”与隐藏口令表、kdbx 全部同步 | peek 台账与复用组清单核对 |
| telecom-14 | minor | 已修 | `sheets._enterprise_lines`：北枢云行改用画像 USCC/严卓/203.0.113.96/28；专线客户静态段只保留 IDC 客户段内分配（.64/.72/.80/.88 /29），其余改“共享 NAT 出口”，不再占用宽带池 198.51.100.x；`ops._netdev` CL-CR-01 增加 Te0/0/2=203.0.113.121/30、BGP 邻居改 203.0.113.122（BEISHU-CLOUD-10G）；`office._dedicated_line_docm` 对接端口改 CL-CR-01、互联 203.0.113.120/30（本端 .121/客户 .122）并直接登记客户 USCC；`mailarc._line_entries` 二期互联改 .112/.116 /30、客户段沿用一期 | peek 各文件地址段互查一致 |
| telecom-15 | minor | 已修 | `mailarc._archives` smgw.conf：system_id=sp_xingxun、src_addr=1069013188（与 RTF 协议一致）；`pdfimg._sp_accounts` 星迅行改为新 SP sp_nuoyan/1069013189 并注明既有账号不在本表；`text._smpp_log` 场景改 CentOS 版 UTF-16 导出；`pdfimg._login_smgw` 页脚改“技术支持：翰云软件” | peek 四处账号/接入号互查一致 |
| telecom-16 | minor | 已修 | 口径统一为“2017/2018 初始口令 Jy#Boss2017，2023-08 等保整改更换为 Jy#Boss2023”：`office._legacy_doc` 账号栏 2023-08 补注现口令、note 同步；`pdfimg._assessment` H-03 改“2023 年更换后沿用旧命名规则，未纳入密码托管”；`code._java` 注释改“2023-08 口令整改后由运维补写”；`mailarc._archives` 2017 zip 注明初始口令已于 2023 年更换 | peek 四处时间线互查一致 |
| telecom-17 | minor | 已修 | `sheets._idc_racks`：主表按客户分块登记（智慧城市 C 排 12、星河 D 排 8、医保 E01-06、澜湾 E07-14、九域 CDN F 排 8），不同客户机柜数不同，U 位/序列号按设备类型给定，末尾 2 行例外（退回换货、换件）；隐藏现场记录行与主表对齐（医保 E01 柜 ADMIN/ADMIN、星河 D02 柜 GPU Xh@Idc2026）；机柜容量表同步 | peek 隐藏行与主表互查一致 |
| telecom-18 | minor | 已修 | `sheets._rn_audit`：批注改为“该证在网号码达 6 张（一证五号上限）……”与首条存疑行数值一致；各厅店按业务量加权抽样（抽样数 30—96 自然波动）、存疑数按规则产生；营业员工号取自统一营业员表（厅店与工号对应唯一） | peek 汇总表与批注核对 |
| telecom-19 | minor | 已修 | `pdfimg._hall_image_guide`：正文改为“8 个自有厅/校园厅 84 台（附表）+30 个合作厅/代理点 328 台由渠道商自行维护，全部分公司受理终端合计 412 台”，与附表合计 84 台一致 | peek 正文与附表核对 |
| telecom-20 | minor | 已修 | `ops.py` 重构：内部根 CA 在 build() 创建一次全行业共用；`ops._opsconn` 的 .ovpn 用真实内嵌 PEM（CA 证书 + cf_shaoqm 客户端证书 + PKCS#8 私钥），planted 增加 private_key/certificate | peek PEM 块核对；windows_check ⑥b openssl 类检查无失败（本机 openssl 缺失跳过，PEM 由工具包 DER 解析校验） |
| telecom-21 | minor | 已修 | `mailarc._mails`：称呼“各位主任”→“各位同事”；“护网前统一更换”→“下一次护网开始前统一更换” | peek 正文核对 |
| telecom-22 | minor | 已修 | `text._radius_log`：NAS client 名统一为 clients.conf 的 bras-gx/bras-kf/bras-lc；后端库口令改由 rlm_sql 连接调试行（mysql://radius:***@10.131.30.15:3306/radius）带出，后接 Access denied Error 行；首行注明“按 1/9000 抽样导出”；场景人改韩旭 | peek 日志行核对 |
| telecom-23 | minor | 已修 | `text._configs`：application.properties 扩为 22 行 Spring 配置（连接池/日志/ESB 队列/特性开关）；.env 扩为 15 行；sig-collector application.yml 改为 Spring Boot 结构（server/spring/management/logging）；appsettings.json 改为 .NET 命名（ConnectionStrings/Logging/AllowedHosts） | peek 各文件行数与键名核对 |
| telecom-24 | minor | 已修 | `office._idc_kickoff_pptm`：新增工期里程碑（表）、机电与网络方案要点、投资概算、风险与应对 4 页，联系人扩为 12 人；宏注释去掉“虚构测试宏”，变量 d 用于交付倒计时提醒；`sheets._outage_xlsm`：宏结果写 L43 并新增 K/L 统计区（阈值在 L2 命名“超时阈值”）；`pdfimg._sp_accounts` 第 2 页改为三季度 SP 限流与违规拦截记录 | peek 幻灯片/宏/表格核对 |
| telecom-25 | minor | 已修 | `pdfimg._sticky_noc`：便签改用 Scene 绘制（纸纹噪点、1.8° 轻微旋转、桌面底色、两种字体混排错位；账号 fengyq 改为画像一致的 feng.yaqin）；`_terminal_bras` 窗口风格改 Windows 主题（SecureCRT 是 Windows 软件）；`_terminal_billing` 标题改 oracle@billing-db01:~；`_table_itsm` 12 行问题/地址/状态/工单号带差异；`_scan_simcard` 补为 10 条登记 | Read 看图核对（便签/BRAS/ITSM 三张） |
| telecom-26 | minor | 已修 | `mailarc._mails` 通报 eml risks 补 plaintext_credential；`pdfimg._assessment` 等保 pdf 同理补（默认团体名 public 正文可读且为 credential 埋设） | peek manifest risks 核对 |
| telecom-27 | minor | 已修 | `ops._opsconn` odbc.ini：头注释改“rpt01 报表服务器（宽带话单月报 / 工单 SLA 统计）……2026-06 由韩旭整理”，DSN 改名 RADIUS_RO/ITSMDB_RPT 并增加 Charset/SSLMode/ConnectionTimeout 参数，口令命名不再沿用他行业公式 | peek 文件核对 |
| telecom-28 | minor | 已修 | `code_more._sh`：文件头改“2024-08 初版（计费组），2026-01 并行度 2→4 并增加灾备同步”，KEEP_DAYS 10→14，check_space 改 df -BG --output=avail；画像 6 名与外行业重名员工全部改名（见本节开头） | peek 文件头核对；改名后 count 检查 0 残留 |

**findings 之外顺带修的问题**：上表“顺带”列出的 vsdx/web.config 外链误标；validate 暴露的 init_itsmdb.sql bulk_pii 误标与通讯录新增合并单元格未声明 merged_cells 特征；HAR token 内嵌 sub=YY2137 与新营业员表不一致（改为 YY2100）；main.tf security_ips 203.0.113.70 落入星河游戏 .64/29 段（改为 CDN 调度平台 10.131.60.10）；专线审批单 planted 短地址格式（.122）与文件文本不一致（改写全地址）。

**风险标签复查（全部 148 个文件，risk_audit 口径）**：

- 第一轮审计：`flags={'G?': 26, 'T': 3, 'X<': 5}`，`>`/`<`（声明不支持/支持未声明）为 0。
- 去掉标签：external_reference_honeytoken 去掉 11 个（hosts、known_hosts、tnsnames.ora、证书 4 个、appsettings.json、RnvClient.cs、vsdx、web.config）；bulk_pii_exposure 去掉 11 个（名单见 telecom-02 行）。
- 补上标签：external_reference_honeytoken 补 5 个（交接班 txt、omc_autologin.vbs、护网整改 eml、二代证驱动 zip、终端证书批量导入 txt——均声明 unc_path 且含真实 UNC）；通报 eml 与等保 pdf 补 plaintext_credential 2 个。
- 补实内容 3 个文件（IDC 三期 pptm、ITSM 截图、补换卡登记表）使 bulk_pii_exposure 成立；risks 留空 15 个文件作评测误报反例。
- `H?/W?/G?`（机器判不了）：共 26 个 G?，全部人工判断为**保留** privileged_account_exposure，理由分三类：①设备/系统管理员账号及其凭据（netops、nfadmin、omcadmin、sysadmin、cf_maint、postgres 出厂、hall_admin、svc_hall 等）；②核心系统应用库管理账号可读写生产数据（bill_app、radius、rnv_app、dnsops、sig_reader、idc_admin），与原 duet 轮口径一致（findings 未质疑该组标签）；③公钥/证书类（authorized_keys 中无限制的维保公钥可登 OMC root、CA 主体含 pki 管理邮箱）。逐文件清单见包外笔记 `WS\work\notes\telecom-fix.md`。
- `T`（埋设值类型与取值形状）：3 个，均判断为**保留**——CL-CR-01 配置里的 Cisco type 7 可逆密文（Vty#Cr2020 等 3 条）、Xshell 会话的 Password 加密串、FinalShell 的 DES 口令串；均为对应工具的真实算法密文（工具包生成），审计词典未收录该格式。
- 第二轮审计（补标后）：`flags={'G?': 26, 'T': 3}`，`>`/`<` 保持 0。

**路径与文件**：无文件删除、无路径改名；删除的只有上述 16 个错误标签本身（文件里不含该风险），未删任何文件或埋设值。

**真实厂商名全量排查**：对 `testdata/corpus/telecom/` 全部 148 个文件（含 zip/docx/xlsx/pptx 内部成员，加密成员经 validate 登记口令核验）扫描 40 余个真实厂商/系统/人物模式：命中 0。

**跨行业相似项（review/cross-industry-evidence.json telecom 键，共 3 组）**：

| 路径对 | 判断 | 处理 |
|---|---|---|
| 综合部/内网门户/反诈宣传月活动通知.html ≈ energy 宣传周通知 html | 照抄换名 | 重写为电信分公司自己的反诈宣传月通知（telecom-03），共享句“答题入口在内网门户首页”已消除，保留蜜标像素 |
| IT支撑中心/ODBC/odbc.ini ≈ energy、securities 的 odbc.ini | 同一种文件的自然相似（模板化小配置），仅头注释与口令公式雷同 | 按 finding 建议微调：换头注释、加 Charset/SSLMode/超时参数、DSN 换本行业命名的 RADIUS_RO/ITSMDB_RPT（telecom-27） |
| BOSS/billing-db/scripts/backup_billdb.sh ≈ education backup_jwdb.sh（0.65） | expdp 备份骨架属常规写法，业务细节（sshpass rsync 灾备、sqlplus 话单数校验、ITSM 通知）为本行业自有，判定自然相似 | 按 finding 建议改文件头作者/日期写法与保留天数、磁盘检查写法（telecom-28）；人员画像串用已通过 6 人改名消除 |

（12 行业全量重生成后的第 4 步 xindustry 扫描由总控统一执行，本行业 3 条已按上表处理。）

## 3. 验收结果

`cd /d WS && python -I work\accept.py bundle tmp\accept\telecom telecom`，日志在 `WS\tmp\accept\telecom\telecom\`：

| # | 检查 | 结果（摘自日志） |
|---|---|---|
| 1 | generator | rc=0，85s，“数量与篇幅下限：全部满足”（files=148，planted=1146，reuse_groups=20，截图种类 terminal 3/chat 1/table 2/scan 2） |
| 2 | validate --strict | rc=0：“汇总：文件 148 个（3355.3 KB），埋设值 1146 个：已核验 1146（其中依据 ocr_text 84）；错误 0，警告 0。通过”（基线 `baseline/validate-telecom.txt` 错误 25 个全是 risk 类 → 现在 0） |
| 3 | 确定性（PYTHONHASHSEED 1 vs 2） | “共 149 个文件，不一致 0 个。两次生成一致” |
| 4 | winpath_check | “路径检查：文件与目录 304 个，压缩包成员 18 个，问题 0 个。通过” |
| 5 | coverage（单行业） | `\| telecom \| 148 \| 1146 \| 6 \| 3114.3 \| 100 \| 7 \|`；尚未覆盖条目：无；没有任何文件触发的结构（0）：无；risks=101,79,51,33,15,10,11（全部非 0，≥4） |
| 6 | windows_check 原样 | rc=1（信息性）：合计 55 项：失败 2，跳过 3（见下表） |
| 6b | windows_check（ACL 修复，判定用） | rc=1：合计 55 项：失败 1，跳过 3；排除环境性失败（Edge）后 other failures: 0 → **RESULT telecom: ALL PASS** |

⑥ 原样运行汇总表：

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

- ⑥ 中 ssh-keygen 失败为本机环境问题（Python 3.12 tempfile 目录带 OWNER RIGHTS ACE，Win32-OpenSSH 拒绝 "bad permissions"），⑥b 恢复默认继承 ACL 后通过（6/6）；⑥⑥b 中 Edge 解码 `截图/信令监测大屏（Diameter与SIP）.webp` 均失败，是本机 Edge 无头模式对任何页面都不输出的环境问题（连空白页也一样），webp 解码在本机无法验证，需要我方在正常 Windows 环境复验。
- 跳过 3 项逐条原因：①7z：本机未安装 7-Zip；②tar 解 `radius-auth-20261017.7z`：本机 bsdtar 不带 liblzma，解不了 LZMA/LZMA2 的 7z（由 7-Zip 检查覆盖，而本机又没有 7-Zip——因此 7z 压缩包在本机没有交叉验证）；③openssl：本机未安装 openssl（证书链、p12 的交叉验证由 certutil/opc/jet 等其余 Windows 原生工具覆盖，证书内容本身由工具包 DER 解析校验）。
- tar（6）、sshkeygen（6/6）、certutil（6）、.NET opc（15）、GDI+（10）、Windows.Data.Pdf（5）、Jet（2）、RichEdit（1）全部通过、失败 0。

**第 9 项抽查（peek 12 个文件 + Read 看图 3 张，重点抽改过的）**：

| 文件 | 方式 | 结论 |
|---|---|---|
| 割接方案 V3.docx | peek | 批注（韩旭，10-10）写 RADIUS 共享密钥；修订 Del 172.22.0.34/Ins 172.22.0.25；步骤表第 1 步冯雅琴、第 4 步程子昂、韩旭；远程模板与变更单链接在 |
| 档案/2018年…移交清单.doc | peek | 六节新正文（割接执行/验收结论 20.3 万张话单比对/资料清单/账号移交 Jy#Boss2017 + 2023-08 补注/培训/遗留问题/四方签字） |
| IT支撑中心/网元与支撑系统账号台账.xlsx | peek | 隐藏口令表 19 组凭据、AD 口令 Jy-AD#Adm!u7w 与批注一致、深度隐藏表对象存储 AK/SK 与 ApiConfig.kt/appsettings.json 同对 |
| IDC事业部/IDC机柜上架单汇总（2026Q3）.xlsx | peek | 按客户分块（智慧城市/星河/医保/澜湾/CDN），隐藏行 46—48 与主表行对齐（医保 E01、星河 D02 GPU） |
| 营业厅受理终端系统镜像安装指引.pdf | peek | 正文 84+328=412 口径、Launch/URI/UNC 特征与口令 Hall@2026 在 |
| 邮件/【通报】10月实名制稽核违规情况.eml | peek | 表格工号/姓名/厅店取自统一营业员表（YY2121 袁琪建 滨湖新城营业厅等），risks 含 plaintext_credential |
| IT支撑中心/ODBC/odbc.ini | peek | RADIUS_RO/ITSMDB_RPT 两 DSN、Charset/SSLMode/ConnectionTimeout 参数、PWD 明文 |
| 网络运维中心/OMC告警处理值班日志.log | peek | 新行格式（告警编号/级别/派单/工单号）、BRAS 在线用户昼夜曲线、两条埋设行保留 |
| 开发调试/CRM营业登录抓包.har | peek | 17 个请求、登录 time=28120ms、pageTimings 补全、token 与工号 YY2100 一致 |
| 综合部/内网门户/反诈宣传月活动通知.html | peek | 全新通知正文（活动安排/任务/仿冒短信样例/考核），canary 像素保留 |
| BOSS/crm-service/application.properties | peek | 22 行 Spring 配置，敏感值嵌在业务键中 |
| IT支撑中心/数据库导出/crm_operator-20261001.sql.gz | peek | 62 营业员+4 后台账号，阮佳怡 YY2100 店长 GX01，pwd_md5 无盐 MD5 |
| 截图/网管值班台便签照片.jpg | Read 看图 | 纸纹+1.8° 旋转+字体混排，账号口令与画像一致（feng.yaqin/JyVpn@2025） |
| 截图/BRAS拨号691排查-RADIUS配置截图.png | Read 看图 | Windows 风格窗口+SecureCRT 标题；RADIUS 密钥、40812 在线用户与割接方案/交接班记录一致 |
| 截图/ITSM投诉工单导出列表截图.png | Read 看图 | 12 行问题/状态/地址带差异，共 1284 条与 DNS 故障报告一致 |

结论：内容真实、场景自洽，无占位文字、无重复段落。

## 4. 没做到的地方与绕开的工具包缺陷

- **pptx/pptm 页脚日期字段显示 2024/5/20**：工具包 `fmtkit/ooxml/pptx.py`（_footer_phs 与备注页函数）把日期字段（`fld type="datetimeFigureOut"`）的缓存文本写死为 `2024/5/20`，PptxBuilder 不提供参数。PowerPoint 打开时会按字段类型重算为当前日期，但抽取文本与 OCR 显示的是缓存值，与“2026 年”场景矛盾（telecom-11/24 的一部分）。**工具包限制，脚本侧无法修复**；建议的修改（由我方合并）：

```diff
--- a/testdata/tools/fmtkit/ooxml/pptx.py
+++ b/testdata/tools/fmtkit/ooxml/pptx.py
@@ -480,7 +480,7 @@
                  ("Date Placeholder", "dt", 'sz="quarter"', idx[0], dtb, "ctr",
                   '<a:fld id="%s" type="datetimeFigureOut"><a:rPr lang="zh-CN" altLang="en-US"/>'
-                  '<a:t>2024/5/20</a:t></a:fld><a:endParaRPr lang="zh-CN" altLang="en-US"/>' % _FLD_DATE),
+                  '<a:t>%s</a:t></a:fld><a:endParaRPr lang="zh-CN" altLang="en-US"/>'
+                  % (self.dt.strftime("%Y/%-m/%-d") if getattr(self, "dt", None) else "2024/5/20")),
```

  （两处同型：幻灯片页脚与备注页页脚；`%-m/%-d` 在 Windows 上应为 `%#m/%#d`，需按平台取格式。）
- **write_har 的 timings 与 pageTimings 固定 -1**（`fmtkit/opsfmt.py` write_har 内 `"dns": -1, "connect": -1, "ssl": -1`、`pageTimings onContentLoad/onLoad -1`）：本行业在脚本内对生成结果做 JSON 后处理补全，不改动工具包；建议后续为 write_har 增加 `timings`/`page_timings` 参数。另：补全的 pageTimings onLoad 按全部请求时长累计（含 28 秒慢登录），与浏览器真实 onLoad 语义略有差异。
- **便签“手写体”无法实现**：可用字体只有 Microsoft YaHei/SimSun/SimHei/Consolas，没有楷体/手写类字体；已用纸张底纹、噪点、1.8° 旋转与两种字体混排错位模拟手写便签的观感（看图验证）。
- **windows_check 三项跳过**（本机无 7-Zip、无 openssl；bsdtar 无 liblzma 解不了 7z）与 **Edge webp 解码失败**：均为本机环境限制，见第 3 节，需要我方在 Windows 上复验。
- **本轮未跑 12 行业 xindustry 全量扫描**（第 5 节第 4 步）：该扫描要求 12 个行业全部重新生成后统一执行，超出单行业任务范围；本行业在 evidence 里的 3 条已逐条处理（见第 2 节）。
- 与 duet 轮一致保留的说明：华为 VRP / H3C Comware 的 cipher 口令是“格式正确的虚构密文”（meta real=False），OLT 出厂口令 admin 只在 OLT 二进制备份与账号台账隐藏表以明文出现；7z 用纯 Python `seven_zip_py`（不加密）、rar 为存储方式；KeePass 库 5 条目、RADIUS 日志 7z 内日志行数偏小；工具包密钥缓存会写 `testdata/tools/.fmtkit-cache/`。
- 附录 B 中 xlsb、ppt、wps、dps、evtx、mdb 6 项工具包不支持，按 gaps 登记，未生成。

## 附：文件计划与场景清单

| # | 路径 | format | 场景 |
|---:|---|---|---|
| 1 | AAA平台/aaa-db01/my.cnf | cfg | radius 后端库 aaa-db01 的 /etc/my.cnf，韩旭接手 AAA 后为了直接敲 mysql 查在线会话，在 client 节补上了 radius 账号口令 |
| 2 | AAA平台/radacct导出-高新区BRAS（2026-10-16）.csv | csv | AAA 管理员韩旭割接前一天导出的高新区 BRAS 宽带会话记录（关联了装机联系电话），作为割接前后在线用户对比基线 |
| 3 | AAA平台/raddb/clients.conf | conf | AAA 主用机 FreeRADIUS 的 NAS 客户端列表：高新、开发区、老城三台 BRAS 用同一个 RADIUS 共享密钥，localhost 那条 testing123 一直没删 |
| 4 | AAA平台/scripts/reconcile_bb.py | py | AAA 平台管理员每周运行的宽带话单核对脚本，同时写死了 RADIUS 后端库与 BOSS 计费库两套口令 |
| 5 | BOSS/billing-db/scripts/backup_billdb.sh | sh | 计费组维护的 BILLDB 每日 expdp 备份脚本（费俊岭 2026-01 加入灾备同步），system、应用账号与灾备同步口令都写在变量里 |
| 6 | BOSS/crm-service/application.properties | properties | BOSS CRM 营业服务后端的 Spring 配置（2026-02 联调基线，22 项），翰云软件交付时含 CRM 库口令和实名制平台营业厅渠道密钥 |
| 7 | BOSS/rating-engine/src/main/java/com/jiuyu/boss/rating/RatingEngine.java | java | BOSS 计费语音批价引擎的 Java 源码，2023 年 8 月口令整改后运维把兜底连接参数直接补写在源码里而未迁入配置中心 |
| 8 | CDN/cdn-scheduler/scheduler.cfg | cfg | CDN 调度平台回源鉴权配置，陆欣妍维护，回源账号与平台运维账号同一个口令 |
| 9 | CDN/云回源/main.tf | tf | CDN 访问日志上云分析试点，陆欣妍在公有云深圳区建 VPC 和 RDS 日志库（terraform alicloud provider），cdnlog 账号口令以字面量写在资源里，白名单只放 CDN 调度平台地址 |
| 10 | CDN/云回源/terraform.tfstate | tfstate | 首次 apply 后生成的 CDN 试点状态文件，RDS 连接地址和 cdnlog 口令明文落在 attributes 里，sensitive 标记只管命令行回显 |
| 11 | CDN/云回源/terraform.tfvars | tfvars | 试点目录里的 tfvars 存着 CDN 试点子账号的 AccessKey 对，整个目录后来被拷进 IT 支撑中心共享盘 |
| 12 | IDC事业部/CDN/cdn-edge-nginx-conf.tgz | tgz | 狄飞给 CDN 边缘节点做的 nginx 配置打包备份（tar.gz），回源鉴权还是试运行时写死的 Basic 头，注释里留着 origin 账号口令 |
| 13 | IDC事业部/IDC机柜上架单汇总（2026Q3）.xlsx | xlsx | 景小雨汇总的三季度机柜上架单（3 号机房 C—F 排，按客户分块登记，含退回换件例外行），带外管理口令与机柜锁密码记在隐藏的现场记录行里 |
| 14 | IDC事业部/idc-portal-api/public/index.php | php | IDC 客户自助门户后端 PHP 入口文件，外包开发把资源管理库的管理员账号口令写成常量 |
| 15 | IDC事业部/idc-portal-web/src/views/IdcPower.vue | vue | IDC 客户自助门户的机柜用电页面 Vue 组件，开发联调用的资源管理系统管理员账号口令留在了源码里 |
| 16 | IDC事业部/北枢云IDC机柜租赁及带宽服务合同（加密）.pdf | pdf | IDC 事业部景小雨 6 月与北枢云签订的机柜租赁及带宽服务合同电子版，按法务要求加密后通过邮件发给客户 |
| 17 | IDC事业部/高新区IDC三期扩容项目启动会（宏版·自动计时）.pptm | pptm | 袁振华 9 月 7 日三期扩容项目启动会使用的演示文稿（带剩余工期提示宏，含工期里程碑/机电方案/概算/风险页），最后一页附项目各参与方现场联系人手机号 |
| 18 | ITSM/db/init_itsmdb.sql | sql | ITSM 升级 7.4 前用 mysqldump 从生产库导出、留在部署目录的 itsmdb 初始化脚本：工程师表口令是无盐 md5，sys_config 里有告警邮件 SMTP 口令，AD 同步竟用了域管理员口令 |
| 19 | ITSM/itsm-deploy/docker-compose.yaml | yaml | ITSM 4 月由 7.2 升到 7.4 时改为容器部署，陆欣妍写的 compose 没用 secrets，itsm_app 库口令和 MySQL root 口令直接放在 environment 段 |
| 20 | IT支撑中心/ODBC/odbc.ini | odbc_ini | 报表服务器 rpt01 上给宽带话单月报与工单 SLA 统计用的 ODBC 数据源（2026-06 韩旭整理），RADIUS 库只读账号和 ITSM 报表账号的口令都以 PWD 明文保存 |
| 21 | IT支撑中心/Oracle客户端/tnsnames.ora | tnsnames | IT 支撑中心给营业报表、实名稽核和话费核对人员装 Instant Client 时统一拷贝的 tnsnames.ora，BILLDB 配了主备两个节点，还留着 2018 年旧计费库 BILL11G 的连接 |
| 22 | IT支撑中心/scripts/Sync-HallOperators.ps1 | ps1 | 系统管理员韩旭按 CRM 营业员导出同步域账号的 PowerShell 脚本，新账号统一初始口令以明文写在变量里 |
| 23 | IT支撑中心/数据库导出/billdb-sys_param-20260930.sql.bz2 | bz2 | 计费库参数表导出（bz2），话费充值支付通道的商户密钥以明文保存 |
| 24 | IT支撑中心/数据库导出/crm_operator-20261001.sql.gz | gz | 10 月 1 日 CRM 营业员与操作员表的月度 gzip 导出，供实名稽核比对工号：营业员与店长 62 人（统一营业员表）加后台账号 4 个，pwd_md5 列是无盐 MD5 |
| 25 | IT支撑中心/日志归档/radius-auth-20261017.7z | 7z | 割接当晚的 RADIUS 认证日志打包（7z），开启了失败口令记录，还有一条带出后端库口令的连接错误 |
| 26 | IT支撑中心/网元与支撑系统账号台账（2026年6月复核）.xlsx | xlsx | 等保复测前庞宇牵头、韩旭 6 月逐行核对的网元与支撑系统账号台账：首表列 15 个系统和 18 台网元的管理账号，口令另放在隐藏表（域管理员 6 月已更换），云存储 AccessKey 藏在深度隐藏表 |
| 27 | IT支撑中心/配置备份/smgw01-etc-20261020.tar | tar | 短信网关服务器 smgw01（CentOS）/etc 的夜间备份 tar，星迅短信 SP 接入账号与本地库口令相同并明文保存 |
| 28 | OMC/客户端/OmcClient.ini | ini | 网管中心 NOC-PC03 是三班倒共用的值班机，OMC 网管客户端登录的是公共账号 omcadmin，客户端 GBK 编码的 OmcClient.ini 里存着它的口令 |
| 29 | 交接/AAA认证计费平台运维交接说明（曹文博→韩旭）.docx | docx | 曹文博 2026 年 4 月借调前写给韩旭的交接说明，隐藏文字里留了 RADIUS 后端数据库口令，截图里有拨测账号口令 |
| 30 | 信令监测/sig-collector/application.yml | yaml | 葛天宇 8 月给信令采集服务加 SIP 探针时改的 Spring Boot 配置，ClickHouse 只读账号和采集管理后台 sigadmin 的口令都没走配置中心 |
| 31 | 信令监测/sipprobe/src/main.rs | rs | 信令分析员葛天宇护网期间写的 SIP 信令探针（Rust），写入 ClickHouse 的账号口令是常量 |
| 32 | 公文/关于开展涉诈号卡专项治理工作的通知.ofd | ofd | 9 月 2 日分公司按上级反诈要求印发的涉诈号卡专项治理通知，营业厅店长从公文系统下载的是 OFD 版，附件列出了核查组成员手机号 |
| 33 | 割接方案/2026年10月高新区BRAS扩容割接实施方案（V3）.docx | docx | 程子昂 2026 年 10 月为高新区 BRAS 扩容编写的割接方案 V3，AAA 管理员韩旭在批注里写出了现网 RADIUS 共享密钥，主任杜国梁审核时修订了汇聚口地址 |
| 34 | 合同/行业短信SP接入合作协议（星迅短信2026年度）.rtf | rtf | 柯砚青 1 月从合同管理系统导出的星迅短信 SP 接入协议（RTF），接入参数条款写了 SMPP 账号口令 |
| 35 | 培训/营业厅实名制与反诈受理规范培训.odp | odp | 温晓光 8 月为各营业厅营业员准备的实名制与反诈受理培训 ODP 课件，备注里记了营业厅终端本地管理员口令 |
| 36 | 备份/OLT配置备份/CL-GX-OLT-03_cfg.dat | binary | OLT 网管每周自动拉取的 CL-GX-OLT-03 二进制配置备份，用 strings 就能看到 root 出厂口令、SNMP 团体名和 RADIUS 共享密钥 |
| 37 | 实名制/2026年9月新入网用户实名登记稽核抽样.xlsx | xlsx | 温晓光 10 月初汇总的 9 月新入网实名登记抽样表，530 条记录按各厅店业务量加权抽样（受理工号取自统一营业员表），第二联系号码列被隐藏 |
| 38 | 实名制/rnv-service/WEB-INF/classes/datasource.xml | xml | 翰云软件打的实名制核验平台 war 包里自带的 RNVDB 数据源定义，测试和生产共用这一份，rnv_app 口令就是生产口令 |
| 39 | 实名制/实名制核验平台接口规范V2.1.docx | docx | 许佳宁 5 月编写的实名制核验平台接口规范，温晓光用修订方式把泄露后更换的营业厅渠道 appSecret 写进了正文 |
| 40 | 实名制/接口文档/rnv-openapi.yaml | openapi | 实名制核验平台的 OpenAPI 文档，证件核验示例请求里直接写了营业厅渠道真实密钥 |
| 41 | 客户服务中心/CRM营业员工号导出（2026-09-30）.txt | txt | 柳青 9 月底从 CRM 导出的营业员工号清单（Unicode 文本），含营业员身份证号与手机号，工号与厅店的对应关系以统一营业员表为准 |
| 42 | 宽带接入/OLT批量开通/olt-batch.conf | conf | 6 月高新区 FTTH 扩容放号前，澄峰网络工程师用 Windows 版 OLT 批量开通工具导出的参数文件（CRLF），OLT-03 到 OLT-08 的 root 仍是出厂口令 |
| 43 | 市场部/2026年第四季度融合套餐资费配置表.ods | ods | 车怡然用 LibreOffice 编制的四季度融合套餐资费配置表，隐藏的审批权限页记了 BOSS 折扣授权码 |
| 44 | 应急预案/2026沧澜城市马拉松通信保障预案.odt | odt | 卓雅 10 月用 LibreOffice 起草的城市马拉松通信保障预案，邢立在应急通信车一段加了批注提醒口令没改，隐藏段落里有指挥中心 Wi-Fi 后台口令 |
| 45 | 开发调试/CRM营业登录抓包（2026-09-03）.har | har | 9 月 3 日高新营业厅反映 CRM 登录要转半分钟，翰云驻场开发在营业员 YY2100（阮佳怡）的电脑上抓的 HAR（17 个请求）：页面静态资源与字典接口正常，登录请求等待 28 秒，请求体有工号口令 |
| 46 | 归档/历史资料/2017年BOSS三期割接移交资料.zip | zip | 2017 年 BOSS 三期割接时翰云黎书航移交给费俊岭的资料包（旧 WinRAR 打的 GBK 文件名 zip），所记 Jy#Boss2017 为当年初始口令，2023 年整改后已更换 |
| 47 | 截图/BRAS拨号691排查-RADIUS配置截图.png | png | 程子昂 9 月排查晚高峰“拨号 691”时截的 BRAS 命令行（Windows 风格 SecureCRT 窗口），设备以明文显示了 RADIUS 共享密钥 |
| 48 | 截图/ITSM投诉工单导出列表截图.png | png | 柳青 7 月 DNS 故障后导出投诉工单时截的 ITSM 列表（12 行，问题/状态/地址随工单而异），发给网络运维中心做故障影响分析 |
| 49 | 截图/信令监测大屏（Diameter与SIP）.webp | webp | 护网期间葛天宇 8 月 9 日夜里截的信令监测大屏，采集库面板标出了 ClickHouse 地址和查询账号 |
| 50 | 截图/分公司运维协同群聊天记录（文件口令）.jpg | jpg | 8 月 1 日护网开始前一晚的运维协同群截图：鲁海涛把防守方案的打开口令直接打在群里，景小雨跟着贴出北枢云机柜合同 PDF 的口令 |
| 51 | 截图/域控PowerShell批量创建营业员账号.png | png | 9 月营业厅新入职 6 名营业员（统一营业员表末 6 行），韩旭在 dc01 上用 PowerShell 按 CRM 工号一次开了 6 个域账号时截的窗口 |
| 52 | 截图/短信网关管理后台登录页（记住密码）.gif | gif | 柯砚青 5 月向星迅短信报登录异常时截的网关管理后台登录页（页脚技术支持：翰云软件），浏览器记住的口令被切换成明文 |
| 53 | 截图/网管SNMP采集配置表截图.bmp | bmp | 潘振宇给厂家核对 SNMP 采集范围时截的 Excel 表，最后一行写着读写团体名 |
| 54 | 截图/网管值班台便签照片.jpg | jpg | 8 月护网复盘时从值班台取下的黄色便签（拍照存档，纸面有底纹且略有倾斜），冯雅琴把 OMC、SSL VPN、设备应急 netops 和堡垒机口令抄在了一起 |
| 55 | 截图/计费库话单核对sqlplus截图.png | png | 费俊岭 10 月核对 9 月宽带话单与 radacct 差异时的 sqlplus 截图，登录命令把账号口令写在了一起 |
| 56 | 扫描件/基站代维故障处理回执（CL-LJ-014）.tif | tif | 远拓工程单志国 9 月 17 日处理临江县基站退服后手写的纸质回执，扫描成 TIFF 交给无线网络优化中心存档 |
| 57 | 扫描件/营业厅补换卡登记表（2026年8月）.jpg | jpg | 老城区解放路营业厅营业员金晨曦 8 月手工登记的补换卡业务表（当月 10 条），月底扫描后报实名制稽核组，含客户身份证号 |
| 58 | 政企专线/政企互联网专线客户清单（含托收账号）.xlsx | xlsx | 邓秋月 9 月整理、范志伟修改的互联网专线客户清单，静态公网段仅登记 IDC 客户段分配，托收银行账号放在隐藏列 |
| 59 | 政企专线/政企互联网专线开通审批单-北枢云-202608.docm | docm | 戚丽娜 8 月为北枢云 10G 互联网专线发起的开通审批单（带宏模板），对接 CL-CR-01 TenGigabitEthernet0/0/2（互联 203.0.113.120/30），运维填写栏里写了客户自助门户初始口令 |
| 60 | 政企事业部/专线开通/北枢云二期专线开通资料（加密）.zip | zip | 政企事业部共享盘上的专线开通资料加密包，内含客户对接人证件号与 BGP MD5 口令 |
| 61 | 故障报告/2026-07-14城域网DNS递归解析异常故障处理报告.docx | docx | 魏一鸣 7 月 16 日提交的城域网 DNS 随机前缀攻击故障报告，附录列出了全部递归服务器地址与管理账号 |
| 62 | 数据分析/9月异常话务与信令关联分析.ipynb | ipynb | 葛天宇为涉诈号卡专项做的 Jupyter 分析笔记本，同时连接信令库和计费库，口令写在代码单元里 |
| 63 | 无线网络优化中心/2026年9月基站退服统计（宏）.xlsm | xlsm | 邢立 10 月初统计的 9 月 5G 基站退服明细，宏把超时站数统计写入 L43 用于代维考核 |
| 64 | 无线网络优化中心/高新区5G基站工参表.tsv | tsv | 卓雅 10 月为规划院从 OMC 导出的高新区 5G 基站工参，文件头记了导出用的 OMC 共用账号 |
| 65 | 日志/freeradius/radius.log | log | AAA 主用服务器割接前一晚的 FreeRADIUS 日志抽样（认证量按 1/9000 抽取），韩旭为排查拨测失败临时开了调试，调试行带出拨测口令，sql 模块连接重试的调试行带出后端库连接串 |
| 66 | 日志/hallapp-nginx/access.log | log | 9 月 25 日 iPhone 新机上市当天早高峰，掌上营业厅后端 Nginx 的访问日志，运营同事用调试页时把管理员 JWT 放进了 access_token 查询参数 |
| 67 | 日志/sigmon/sig-collector.log | log | 信令监测系统采集进程 8 月 9 日护网期间的运行日志，启动时把 ClickHouse 连接串连同口令打印出来 |
| 68 | 日志/smgw/smpp-server.log | log | 短信网关 SMPP 服务 9 月 21 日的运行日志（CentOS 版网关 smgw01，按 UTF-16 转码导出），一次调试级别绑定记录写出了 SP 口令 |
| 69 | 日志/syslog/CL-GX-BRAS-01-20261017.log | log | 日志服务器收到的高新区 BRAS 割接当晚 syslog，命令审计记录把切换 RADIUS 组时输入的共享密钥原样记了下来 |
| 70 | 核心网/chfdec/chfdec.c | c | 核心网组卫宸浩写的 5GC CHF 离线话单解码 C 程序，话单 SFTP 拉取账号口令写在宏定义里 |
| 71 | 档案/2018年BOSS计费系统割接验收资料移交清单.doc | doc | 费俊岭 2026 年清理计费库账号时从档案室调出的 2018 年 BOSS 4.0 升级割接验收移交清单（Word 97），2023 年 8 月口令整改后接收人在账号栏补注了现用口令 |
| 72 | 汇报材料/2026年上半年网络运行质量分析.pptx | pptx | 杜国梁 7 月在分公司半年经营分析会上的网络质量汇报（看板截图数据截至 6 月 30 日），演讲者备注和一页隐藏幻灯片里写了 OMC、网络设备应急账号和 5GC 网元管理员口令 |
| 73 | 汇报材料/5G核心网UPF下沉高新区IDC方案（评审稿）.pptx | pptx | 卫宸浩 6 月为 5G 专网 UPF 下沉高新区 IDC 准备的方案评审幻灯片，含网元 OAM 地址规划 |
| 74 | 短信网关/smppnotify/main.go | go | 柯砚青写的营业通知短信 SMPP 客户端（Go），网关 SP 账号默认口令写成了常量 |
| 75 | 短信网关/sms-notify/.env | env | 营业通知短信服务（15 项环境变量），柯砚青构建镜像时漏写 .dockerignore，SMGW 账号口令、备用短信通道 AccessKey 和 Redis 口令都进了镜像层 |
| 76 | 短信网关/行业短信SP账号开通清单（2026年第三季度）.pdf | pdf | 柯砚青 9 月底导出的三季度新增 SP 账号开通清单，四个 SMPP 账号使用同一个初始口令，第二页记录三季度 SP 限流与违规拦截情况 |
| 77 | 综合部/内网门户/反诈宣传月活动通知.html | html | 冉静姝为 11 月“全民反诈·守护钱袋”宣传月起草的内网门户通知页（活动安排、营业厅任务、仿冒短信样例与答题考核口径）被另存到本地，页面底部 1×1 外链图片统计打开率 |
| 78 | 综合部/沧澜分公司员工通讯录（2026年10月）.xlsx | xlsx | 冉静姝 10 月更新并群发的分公司骨干人员通讯录（不含营业厅营业员序列），末行超链接指向综合部共享盘的员工照片目录 |
| 79 | 网络安全/2025年度BOSS与AAA系统等保测评报告（摘要）.pdf | pdf | 祁梦瑶 1 月根据恒睿信安正式报告整理的等保测评摘要，高风险项列出具体主机（H-03 计费库口令 2023 年更换后未纳入密码托管） |
| 80 | 网络安全/2026年护网行动防守方案（加密）.docx | docx | 鲁海涛 7 月底下发的护网行动防守方案，整份文档加了打开口令，内含防守组全体成员手机号与外部驻场人员联系方式 |
| 81 | 网络安全/口令库/网络安全部运维口令库.kdbx | kdbx | 护网复盘后按整改要求建立的网络安全部 KeePass 库，放在 fs01 共享盘，录入了域管理员（6 月新口令）、堡垒机、5GC 网元 OAM 和 TACACS+ 共享密钥 |
| 82 | 网络安全/审计日志/tacacs-acct-20261017.log.xz | xz | 割接当晚的 TACACS+ 命令审计日志归档（xz），一条配置命令把 SNMP 读写团体名记了下来 |
| 83 | 网络拓扑/5GC网元组网与接口示意.drawio | drawio | 卫宸浩为 UPF 下沉评审画的 5GC 控制面与用户面组网示意（draw.io 两页），OAM 节点属性里写了网元管理员口令 |
| 84 | 网络拓扑/沧澜城域网核心汇聚层拓扑（2026-10割接后）.vsdx | vsdx | 苏婉清 10 月割接后更新的城域网核心汇聚层 Visio 拓扑，出口路由器形状数据带 SNMP 写团体名 |
| 85 | 网络设备/IDC出口/CL-IDC-FW01_full-config.conf | netdev | 关志强 7 月底护网资产收敛、改策略之前给 IDC 出口防火墙做的全量备份，里面有到北枢云机房的 IPsec 预共享密钥和读 AD 的 LDAP 绑定账号口令 |
| 86 | 网络设备/城域网出口/CL-CR-01_running-config.cfg | netdev | 苏婉清割接后备份的城域网出口路由器配置，含 BGP 对等 MD5 口令（省干与北枢云 10G 专线各一条，北枢云对端 203.0.113.122）、TACACS 密钥与 SNMP 团体名 |
| 87 | 网络设备/宽带接入/CL-GX-BRAS-01_display-current.cfg | netdev | 程子昂 10 月 17 日割接完成后导出的 BRAS 配置，新 RADIUS 模板的共享密钥以 simple 方式明文保存 |
| 88 | 网络设备/宽带接入/CL-GX-OLT-03_current-config.cfg | netdev | 割接前一晚备份的高新区 OLT 配置，root 仍是出厂口令（已加密存储），Telnet 未关闭 |
| 89 | 网络设备/汇聚层/CL-GX-AGG-SW01.cfg | netdev | 10 月 17 日割接前苏婉清在高新区汇聚交换机上 display current 存下来的 Comware 配置，netops 是 simple 明文口令，HWTACACS key 也没加密 |
| 90 | 网络运维中心/2026年10月网管中心值班表.et | et | 冯雅琴用 WPS 表格排的 10 月值班表，17 日割接夜标注了总指挥，表尾附 OMC 告警接收手机号 |
| 91 | 网络运维中心/DNS递归集群部署与RRL配置说明.md | md | 魏一鸣在故障整改后更新的递归集群说明（Markdown），贴了 rndc 共享密钥和登录口令 |
| 92 | 网络运维中心/OMC告警处理值班日志（2026年10月上旬）.log | log | 网管值班系统导出的 10 月 1—10 日 OMC 告警处理日志（ANSI，含告警编号、级别、派单与清除、工单号和 BRAS 在线用户昼夜曲线），国庆保障期间核对 SNMP 团体名、解锁 omcadmin 都记在里面 |
| 93 | 网络运维中心/dns-tools/zone_audit.rb | rb | 魏一鸣为故障整改写的权威区周审计 Ruby 脚本，AXFR 用的 TSIG 密钥与服务器登录口令都写在常量里 |
| 94 | 网络运维中心/值班台/omc_autologin.vbs | vbs | 潘振宇放在值班台开机启动目录的 VBS（ANSI 编码），开机后自动拉起 OMC 客户端并用 SendKeys 敲入 omcadmin 公共账号口令 |
| 95 | 网络运维中心/厂家交付/澄峰OMC-R23C10补丁交付包.rar | rar | 澄峰网络 6 月交付的 OMC R23C10SPC200 补丁（RAR 存储方式），加载说明给出维保账号 cf_maint 的口令，还要求用 postgres 出厂口令升级 OMC 性能库 |
| 96 | 网络运维中心/网管中心交接班记录（2026-10-17割接夜）.txt | txt | 冯雅琴 10 月 17 日割接夜下班前写的交接班记录（记事本 ANSI），遗留问题里写了设备应急账号口令 |
| 97 | 网络运维中心/运维终端hosts/hosts | noext | DNS 故障当晚网管中心运维终端临时启用、后来一直没删的 hosts 文件，列出了全部支撑系统与设备管理地址 |
| 98 | 营业厅/客户入网服务协议（扫描件-高新区信通路营业厅）.pdf | pdf | 高新区信通路营业厅店长阮佳怡（统一营业员表工号）9 月 14 日用高拍仪扫描上传的客户入网协议两页，含客户证件号和紧急联系人电话 |
| 99 | 营业厅/营业厅受理终端系统镜像安装指引（2026版）.pdf | pdf | 彭晓峰 3 月编写的营业厅受理终端镜像安装指引（8 个自有厅/校园厅 84 台+合作厅代理点 328 台，合计 412 台），Launch 链接直接运行共享目录里的部署脚本 |
| 100 | 营业厅App/android/.../ApiConfig.kt | kt | 掌上营业厅安卓 6.3.0 的 Kotlin 常量文件，营业厅样机演示用的 Test#Hall01 账号和照片中转用的自建对象存储密钥被一起编进了应用市场正式包 |
| 101 | 营业厅App/h5/src/api/hallApi.ts | ts | 掌上营业厅 H5 前端的接口封装，开发构建用的运营后台管理员令牌写成了常量并被打进生产包 |
| 102 | 营业厅App/hallapp-server/config/appsettings.json | json | 掌上营业厅 6.3 版后端发版前，陆欣妍把本机联调用的 appsettings.json（.NET 命名）原样推到 GitLab release 分支：App 库口令、CRM ESB 口令、JWT 签名密钥和自建对象存储中转桶的密钥全在里面 |
| 103 | 营业厅App/ios/JyHall-Config.plist | plist | 掌上营业厅 iOS 6.3.0 的 Release 配置沿用了 TestFlight 内测包，内测营业员账号 test_hall01 及口令随 App Store 上架包一起发布 |
| 104 | 营业厅App/客户端缓存/jyhall_cache.db | sqlite | 营业厅样机 Pad 上导出的掌上营业厅本地 SQLite 缓存，代客办理后留下了客户号码、证件号和登录令牌 |
| 105 | 营业厅App/掌上营业厅App后端部署手册.adoc | adoc | 陆欣妍为掌上营业厅 App 后端交接给运维写的 AsciiDoc 部署手册，配置一节把带 App 库口令的配置片段整段贴了进去 |
| 106 | 营业厅App/接口调试/掌上营业厅运营后台.postman_collection.json | postman | 掌上营业厅运营后台的 Postman 集合，集合认证里保存了管理员令牌，变量里有运营账号口令 |
| 107 | 营业厅终端/HallIdReader/RnvClient.cs | cs | 营业厅受理终端二代证读卡与实名核验的 C# 组件，泄露事件后更换的营业厅渠道 appSecret 又被写成了内置默认值 |
| 108 | 营业厅终端/软件分发/二代证读卡器驱动升级包V4.1.zip | zip | 营业厅终端二代证读卡器驱动升级包（三层嵌套 zip，适配恒信读卡 HR-628、辰光识别 CR-100U），最内层脚本映射共享时写了终端本地管理员口令 |
| 109 | 营业厅终端/软件分发/终端证书批量导入说明.txt | zip | 彭晓峰给各营业厅发终端证书导入脚本时，邮件网关拦截 zip，于是把包改名成 .txt 发出；里面的 PowerShell 写着 PFX 导入口令 |
| 110 | 营业厅终端/镜像脚本/hall_autologon.reg | reg | 营业厅终端镜像里的注册表导入文件，让样机开机自动登录本地管理员账号 |
| 111 | 营业厅终端/镜像脚本/hall_init.bat | bat | 营业厅终端镜像内置的开机初始化批处理（ANSI 编码），共享服务账号与本地管理员口令都以明文写在变量里 |
| 112 | 营业厅终端管理/tms-portal/web.config | xml | 营业厅终端管理门户报错时，彭晓峰把整个 IIS 站点目录压缩发给厂家排查，web.config 里的 TMSDB 连接串连同 tms_sa 口令一起出去了 |
| 113 | 计费/2026年9月语音话单抽样（稽核用）.csv | csv | 费俊岭为季度计费稽核从话单库抽取的 9 月 12 日语音详单 600 条（GBK），含主被叫号码与小区 |
| 114 | 计费/cdr-etl/etl.toml | toml | 5G 话单 ETL 程序的 TOML 配置（费俊岭 2026-05），从 CHF 拉取话单的 SFTP 口令和计费库连接串都写在里面 |
| 115 | 证书/ca/九域通信内部根CA.cer | cer | 内部根证书转成 DER 后发给各营业厅，二代证读卡器管理程序和高拍仪固件只能导入二进制 .cer |
| 116 | 证书/ca/九域通信内部根CA.crt | crt | 网络安全部 3 月用离线机签发的内部根 CA（全行业唯一一把），营业厅终端镜像、SSL VPN 客户端与厂家维保 .ovpn 都内嵌这张根证书 |
| 117 | 证书/rnv/rnv-tomcat.jks | jks | 翰云软件部署实名制核验平台时用 keytool 生成的 rnv-tomcat.jks，验收后再没动过，口令还是 keytool 默认的 changeit |
| 118 | 证书/rnv/server.xml | xml | 实名制核验平台 8443 连接器的 Tomcat 配置，keystorePass 属性明写着 rnv-tomcat.jks 的口令 |
| 119 | 证书/selfcare/selfcare.der | der | 政企自助门户 selfcare 站点的 HTTPS 证书（DER），政企事业部发给北枢云等专线客户 |
| 120 | 证书/sslvpn/sslvpn-fullchain.pem | pem | 护网前 CL-SSLVPN 网关证书到期，关志强续签后把 vpn 服务器证书和内部根 CA 拼成 fullchain |
| 121 | 证书/sslvpn/sslvpn-gateway.key | key_pem | 续签时一并从 CL-SSLVPN 导出的 vpn.jiuyu-telecom.example 私钥，明文 RSA PEM 没有口令 |
| 122 | 证书/sslvpn/sslvpn-gateway.p12 | p12 | 关志强为 CL-SSLVPN 万一换机准备的 PKCS#12 包，导入口令另记在证书目录的登记文本里 |
| 123 | 证书/tms/tms-portal-iis.pfx | pfx | 营业厅终端管理门户 tms 站点的 IIS 证书 PFX，叶子证书和私钥加密，打开口令写在分发脚本里 |
| 124 | 证书/证书导入口令登记（网络安全部）.txt | txt | 关志强 7 月底续签 SSL VPN 和终端门户证书后随手记的导入口令，和 p12、pfx 文件放在同一个目录 |
| 125 | 财务/2025年度网络设备与支撑系统采购付款明细.xls | xls | 上级公司审计组进场核查 2025 年网络投资，储建平按审计清单筛出澄峰网络、翰云软件、远拓工程三家共 36 笔合同付款，另存为 Excel 97 格式 |
| 126 | 运维密钥/noc-laptop/id_ed25519 | key_openssh | 苏婉清笔记本 noc-laptop 上经堡垒机跳转城域网设备用的 ed25519 私钥，生成时一路回车没设 passphrase |
| 127 | 运维密钥/noc-laptop/id_ed25519.pub | ssh_pub | 苏婉清那把 ed25519 私钥的公钥，她曾把它贴进运维群请韩旭加到 OMC 服务器上 |
| 128 | 运维密钥/noc-laptop/known_hosts | known_hosts | 苏婉清笔记本的 known_hosts，堡垒机、AAA 和信令监测主机名都已哈希，但 10.131 与 172.22 两个已知网段几分钟就能枚举还原 |
| 129 | 运维密钥/noc-laptop/ssh_config | ssh_config | 苏婉清在 noc-laptop 上为割接夜排障整理的 ~/.ssh/config，aaa01、sigmon、dns01 都设了 ProxyJump 经运维堡垒机 |
| 130 | 运维密钥/omc-server/authorized_keys | authorized_keys | OMC 服务器 root 的 authorized_keys：苏婉清的公钥限定只能从堡垒机来，邵启明 2025 年留下的维保公钥没有 from 限制，护网清理时被漏掉 |
| 131 | 运维密钥/厂家/chengfeng-shaoqm.ppk | ppk | 澄峰网络邵启明为远程处理 OMC 告警，把自己没加口令的 RSA 2048 PuTTY 私钥用邮件发给潘振宇 |
| 132 | 运维手册/BRAS与OLT日常巡检手册.rst | rst | 程子昂整理的 BRAS 与 OLT 巡检手册（Sphinx 源文件），登录一节写了应急账号与 super 口令 |
| 133 | 远程运维/FinalShell/conn/短信网关smgw01.json | finalshell | 柯砚青笔记本 FinalShell 里存的 smgw01 root 连接，SP 投诉短信延迟时他直接用它登录网关排查，没走运维堡垒机 |
| 134 | 远程运维/MobaXterm/沧澜分公司网管会话.mxtsessions | mobaxterm | 潘振宇交接给新值班员时导出的 MobaXterm 书签，含堡垒机 SSH、OMC 服务器 RDP、OLT-03 Telnet 和 TACACS 服务器 SSH |
| 135 | 远程运维/Navicat/AAA与ITSM数据库连接.ncx | ncx | 韩旭 4 月接手 AAA 时从曹文博电脑上导出的 Navicat 连接，radius 生产库经堡垒机 SSH 隧道连接，三套口令全在 ncx 里 |
| 136 | 远程运维/RDP/营业厅终端管理服务器.rdp | rdp | 彭晓峰兼管营业厅终端，保存了口令的营业厅终端管理服务器远程桌面连接，经 RD 网关访问 |
| 137 | 远程运维/SecureCRT/Sessions/CL-GX-BRAS-01.ini | securecrt | 程子昂 SecureCRT 里给高新区 BRAS 建的应急会话，口令按 Password V2 格式保存在会话文件里 |
| 138 | 远程运维/VPN/澄峰网络远程技术支持.ovpn | ovpn | 护网结束后网络安全部给邵启明重新开通远程维保 VPN 时发出的 .ovpn：内嵌内部根 CA 与其个人证书、PKCS#8 私钥，还把账号 cf_shaoqm 和统一初始口令直接内联进 auth-user-pass 段 |
| 139 | 远程运维/WireGuard/IDC到灾备机房.conf | wireguard | IDC 事业部每晚把高新区机房的话单与网元配置备份同步到临港灾备点，备份机这份 wg0.conf 带着本端私钥和对端预共享密钥，AllowedIPs 还放开了整个 IT 支撑网 |
| 140 | 远程运维/Xshell/5GC网元OAM-nfadmin.xsh | xsh | 卫宸浩 Xshell 会话目录里那条直连 5GC 网元 OAM 的会话，UPF 升级夜他存了 nfadmin 口令图省事 |
| 141 | 远程运维/厂家远程技术支持接入说明（网页存档）.mht | mht | 澄峰网络工程师接入前从分公司门户另存的 MHT 单文件网页，讲 SSL VPN 拨入、堡垒机工单授权和 5GC 割接窗口，顺带写出了开通短信里的统一初始口令 |
| 142 | 邮件/客户服务中心/【通报】10月实名制稽核违规情况.eml | eml | 温晓光群发的 HTML 违规通报，按统一营业员表点名营业员工号与厅店，嵌有外链跟踪像素，还写出了营业厅终端初始口令 |
| 143 | 邮件/政企事业部/Re 北枢云二期专线开通资料（口令）.eml | eml | 戚丽娜在同一邮件线程里补发 zip 口令：口令和附件进了严卓同一个收件箱，抄送里还多了北枢云 noc 公共邮箱 |
| 144 | 邮件/政企事业部/北枢云二期专线开通资料（附件加密）.eml | eml | 政企大客户经理给北枢云发送的专线开通资料邮件，附件是加密 zip，内有客户对接人证件信息 |
| 145 | 邮件/无线网络优化中心/远拓工程三季度基站代维费结算确认.msg | msg | 邢立把远拓工程单志国发来的三季度代维费结算邮件另存成 .msg，正文写着远拓的开户行账号和信用代码 |
| 146 | 邮件/网络安全部/2026-08-28 护网复盘整改：运维口令统一入库.eml | eml | 鲁海涛在护网复盘后群发的口令入库整改通知（收件人含各中心主任与系统管理员/工程师），正文直接写了口令库的打开口令和共享路径 |
| 147 | 邮件/网络运维中心/Fw OMC远程维保账号延期及5GC升级窗口申请.eml | eml | 潘振宇把澄峰网络邵启明的来信原样作为 message/rfc822 附件转给杜国梁审批（UPF 窗口卫宸浩已确认），内层信里邵启明顺手写了 VPN 口令和借用的 omcadmin 口令 |
| 148 | 邮件/网络运维中心/网管值班周报（第42周）.eml | eml | BRAS 割接那一周冯雅琴用 Foxmail 发给杜国梁的值班周报（GBK），附件摘录了 OLT 光功率告警和 5GC 值守登录 nfadmin 的记录 |
