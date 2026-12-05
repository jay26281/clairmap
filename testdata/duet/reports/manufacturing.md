# manufacturing（装备制造）测试语料报告

生成脚本：`testdata/generators/manufacturing.py`（单位画像：部门、人员、网络、设备、口令、系统、外部单位）+ `testdata/generators/manufacturing/`（`_util.py`、`refs.py` 两个辅助模块，以及 office、sheets、pdfimg、text、code、ops、mailarc 七个内容模块）+ 共享工具 `testdata/generators/_lib/`（未改动）。每个文件用 `c.rng(相对路径)` 取独立种子，不依赖时间、uuid 或集合遍历顺序。

全部内容虚构。单位、人员、厂商、系统、图号、订单号均为编造；域名只用 `*.example`，公网地址只用 203.0.113.0/24 和 198.51.100.0/24，AWS 密钥只用官方 EXAMPLE 值。业务文字按装备制造场景单独撰写（MES 报工与追溯、PLM 图纸外发、工艺 BOM、ERP/WMS、PLC/HMI 工程口令、OPC UA 数采、设备 OEE、SRM 供应商协同、视觉检测、DNC），没有沿用 energy 的文字或 SCADA/两票内容。

## 0. 单位画像摘要

- 单位：衡钧智能装备股份有限公司（衡钧装备）溧川总装基地，产品为 HJ-VMC 立式加工中心、HJ-HMC 卧式加工中心、HJ-FMS 柔性制造单元；域名 `hengjun-equip.example`，AD 域 `corp.hengjun-equip.example`（HENGJUN）。
- 部门 11 个：智能制造部、信息管理部、工艺部、质量部、采购部、装配车间、设备动力部、研发中心、机加车间、财务部、人力行政部。
- 人员 45 名（姓名、拼音账号、部门、岗位、工号、手机、邮箱、身份证号、分机，按固定种子生成）。
- 业务系统 16 个：MES V4.2、ERP、PLM、WMS、QMS 质量追溯、SRM 供应商协同门户、产线 SCADA、L1 立加线主控 PLC、OPC UA 数采网关、设备联网与 OEE 平台、ST03 机器视觉工位、能源管理、工业防火墙、机加 DNC、AD 域、运维堡垒机。
- 网络：办公网 10.71.0.0/16（服务器 10.71.10.0/24、应用 10.71.20.0/24、数采区 10.71.30.0/24、DMZ 10.71.50.0/24 等），产线网 192.168.71.0/24（核心、L1、L2、DNC、视觉、工控运维各 /27），互联网出口 203.0.113.16/28；核心设备 4 台（H3C 风格办公网核心、华为风格车间汇聚、Cisco 风格产线环网交换机、FortiGate 风格边界防火墙），另有工业防火墙 1 台。
- 外部合作方 6 家（虚构）：璟拓自动化（PLC/HMI/SCADA 集成与维保）、澈视智能（视觉检测）、栎川数控（数控系统与 DNC）、朔方软件（MES 实施）、岱衡精密（铸件供应商）、鸿屹传动（丝杠导轨供应商）。
- 时间线：2026 年 2 月到 11 月；4 月 L1 线 PLC 程序升级，6 月工控安全专项检查与 PLM 外发中心上线，9 月 L2 卧加线 MES V4.2 切换，10 月 HJ-VMC850 五轴机型量产导入。
- 共用口令 18 组（画像中的 PW 字典）；按 manifest 统计，34 个口令值出现在 ≥2 个文件中，其中 20 个跨 ≥3 种格式（口令复用组）。
- 加密文件 8 个（docx、pdf、zip、p12、pfx、jks、kdbx，以及带加密附件的 eml），打开口令都作为 credential（note“用于打开 …”）埋设在另一个文件里。

## 1. 数量统计

文件 147 个，埋设值 992 个。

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

### 埋设值按实体类型

| 实体类型 | 个数 | 实体类型 | 个数 |
|---|---:|---|---:|
| ip | 114 | domain | 8 |
| url | 28 | email | 59 |
| phone | 138 | id_card | 14 |
| bank_card | 20 | uscc | 19 |
| account | 135 | credential | 149 |
| private_key | 4 | access_key | 13 |
| connection_string | 9 | password_hash | 32 |
| certificate | 5 | mac | 5 |
| cidr | 9 | host | 55 |
| business_system | 15 | person | 124 |
| organization | 24 | department | 13 |

### 7 种风险（声明该风险的文件数）

| 风险 | 说明 | 文件数 |
|---|---|---:|
| plaintext_credential | 明文凭据暴露 | 92 |
| password_reuse | 口令复用 | 75 |
| privileged_account_exposure | 高权限账号暴露 | 56 |
| default_or_weak_password | 默认 / 弱口令 | 37 |
| bulk_pii_exposure | 大量个人信息暴露 | 23 |
| sensitive_hidden_content | 隐藏内容含敏感信息 | 10 |
| external_reference_honeytoken | 外链 / 蜜标 | 19 |

### 28 个特征（声明该特征的文件数）

| 特征 | 说明 | 文件数 | 特征 | 说明 | 文件数 |
|---|---|---:|---|---|---:|
| hidden_sheet | 隐藏工作表 | 2 | very_hidden_sheet | 深度隐藏工作表 | 1 |
| hidden_row | 隐藏行 | 1 | hidden_column | 隐藏列 | 3 |
| hidden_slide | 隐藏幻灯片 | 2 | hidden_text | 隐藏文字 | 2 |
| comment | 批注 | 4 | revision | 修订痕迹 | 2 |
| speaker_notes | 演讲者备注 | 4 | doc_properties | 文档属性含信息 | 28 |
| macro_flag | 宏工程存在 | 3 | merged_cells | 合并单元格 | 5 |
| multi_row_header | 多行表头 | 2 | embedded_image_ocr | 内嵌图片含文字 | 3 |
| image_only_pdf | 无文本层的 PDF 页 | 1 | password_required | 需要密码才能打开 | 8 |
| extension_mismatch | 扩展名与实际格式不符 | 1 | nested_archive | 压缩包嵌套 | 1 |
| gbk_filename | 压缩包内 GBK 文件名 | 1 | non_utf8_encoding | GBK / GB18030 / UTF-16 编码 | 12 |
| key_path_config | 配置键路径含敏感键 | 8 | attachment | 邮件附件 | 4 |
| external_template | 远程模板引用 | 1 | external_image | 外链图片 | 2 |
| unc_path | UNC 路径 | 9 | pdf_uri_action | PDF 链接动作 | 2 |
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
| 生成 | `python3 testdata/generators/manufacturing.py` | 退出码 0；末行“数量与篇幅下限：全部满足” |
| validate | `python3 -m fmtkit.validate ../corpus/manufacturing --strict` | 退出码 0：`汇总：文件 147 个（3093.5 KB），埋设值 992 个：已核验 992（其中依据 ocr_text 65）；错误 0，警告 0。通过` |
| coverage | `python3 -m fmtkit.coverage ../corpus/manufacturing --markdown` | 本行业一行：`\| manufacturing \| 147 \| 992 \| 6 \| 2884.8 \| 100 \| 7 \|`；没有“支持但尚未覆盖”条目；7 种风险全部非 0；“没有任何文件触发的结构（0）：无” |
| windows_check | `python3 -m fmtkit._selftest.windows_check ../corpus/manufacturing` | 退出码 0，`合计 18 项：失败 0，跳过 10`（见下表） |
| 确定性 | PYTHONHASHSEED=1 与 =2 各生成一次，`find … \| sort -z \| xargs -0 sha256sum` 后 diff | `两次生成一致`（148 个文件，含 manifest.json） |
| winpath_check | `python3 -m fmtkit._selftest.winpath_check ../corpus/manufacturing` | 退出码 0：`路径检查：文件与目录 291 个，压缩包成员 19 个，问题 0 个。通过` |
| 工具包未改动 | `sha256sum -c --quiet /home/user/tools.sha256`（在 testdata/tools 下） | `工具包未改动` |
| 跨行业相似度 | `python3 /mnt/project-files/duet-industries/notes/xcheck.py manufacturing`（在 testdata 下） | `manufacturing 3`：剩余 3 条均为例外（2 条是 doc/xlsm 中 OLE/VBA 二进制结构被解成的乱码行，1 条是工具包截图自动画出的 Excel 菜单栏文字） |
| 全量扫描 | `spot2.py manufacturing <11 个路径>` / `dupcheck.py manufacturing` | `占位词命中： 0`（需求列出的 6 个占位词命中 0）；`跨文件重复的中文长句： 0` |

windows_check 汇总表（Linux 上只有 openssl 能运行，其余 10 项因缺少 Windows 工具跳过，**这 10 项未验证**）：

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

抽查 11 个文件（检查报告 docx、工艺 BOM xlsx、DNC 指引 pdf、域控 PowerShell 截图 png、Fw 转发 eml、对账 msg，以及返工改写过的 PLM web.config、机床传输参数 conf、MES server.xml、L2 线数据流向 vsdx、点检 App plist）：用 spot2.py 抽取正文，内容与场景一致，无占位文字。检查报告 docx 54 段中只有“设备动力部”一个单元格文字在两张表里各出现一次，其余无重复。

## 3. 没做到的地方与不满意的样本

- 初稿有 35 条场景/正文与先完成行业（energy、securities）过于相似（31 条场景按换名方式改写、1 条 PLM 数据库日志正文句与 energy 相同，另 3 条属工具包结构数据例外），已按本行业业务重写场景，并一并改写了 web.config、机床传输参数、点检 App plist、MES server.xml、Navicat 连接、RDP（改为 RemoteApp）、Terraform 状态、L2 线数据流向图（原为全厂拓扑）和 SQL Server ERRORLOG 的正文；xcheck 复查剩 3 条例外。
- windows_check 的 7z、tar、ssh-keygen、certutil、.NET Package.Open、System.Drawing、Edge、Windows.Data.Pdf、Jet、RichEdit 共 10 项在 Linux 上跳过，未验证，需要在 Windows 上复验。图片中的文字只按 OCR 文本登记，没有人工看图。
- 附录 B 中 xlsb、ppt、wps、dps、evtx、mdb 6 项工具包不支持，按 gaps 登记，未生成。
- 华为 VRP、H3C Comware、FinalShell 的口令密文是工具包生成的格式正确的虚构密文，不能被真实算法解开。
- 7z 用纯 Python 的 `seven_zip_py`（不加密），rar 只有存储方式，加密压缩包只有 ZipCrypto zip 一种。
- 画像里桌面网段与车间无线原计划为 /22，因第 4.1 节的问题，网络设备配置里的接口全部改成 /24，与计划文件 `notes/manufacturing-plan.md` 的网段描述略有出入。
- 点检 App SQLite 缓存只有 3 张小表、KeePass 库 6 个条目，体量偏小；HMI 工程备份是带字符串区的通用二进制块，不是真实 HMI 工程格式。
- docx 正文 ≥1500 字按 `_lib/quota.py` 的统计口径计算，6 份 docx/docm 分别为 1558、1539、2126、1548、1539（加密，解密后统计）、1529 字，接近下限的几份是补写实质段落后达标的。

## 4. 绕开的工具包缺陷

详细记录见 `/mnt/project-files/duet-industries/notes/manufacturing-toolkit-notes.md`。

### 4.1 网络设备写入器输出的短于 /24 的掩码被 validate 当成公网地址报警告

- 现象：`write_huawei_vrp`、`write_h3c_comware`、`write_fortigate` 把 /22、/16 接口写成 `255.255.252.0`、`255.255.0.0`；validate 的虚构数据扫描把掩码当地址检查，`ids.ip_allowed` 只放行 `255.255.255.0/24`，`--strict` 下出现“正文中出现非保留的地址：IPv4 255.255.252.0”警告。
- 最小复现：`from fmtkit import ids; ids.ip_allowed("255.255.252.0")` 返回 False（`255.255.255.0` 返回 True）。
- 绕开：本行业网络设备接口只用 /24 及更长的前缀。
- 建议 diff：在 `fmtkit/validate.py` 的 IPv4 扫描循环里，先用 `ipaddress.ip_network("0.0.0.0/" + a)` 判断是否为合法连续掩码，是则 `continue`。

### 4.2 write_properties 转义

同 energy 报告 4.1。ERP `application.properties` 用 `T.write_text(body, ext="properties", marker_prefix="# ")` 手写，值中的 `= : # !` 原样保留，埋设值可以正常核验。

## 附：文件计划与场景清单

| # | 路径 | format | 场景 |
|---:|---|---|---|
| 1 | ERP/erp-interface/application.properties | properties | ERP 与 MES 生产订单接口服务的 Spring 配置，ERP 数据库口令和 MES 接口服务账号口令都是明文 |
| 2 | MES/MES V4.2部署与运维手册.docx | docx | 智能制造部 MES 项目经理闫晓峰在 9 月 L2 线切换前整理的 MES V4.2 部署与运维手册，切换期临时口令写成了隐藏文字，并贴了一张应用节点的检查命令截图 |
| 3 | MES/logs/station-report-20260920.log | log | L2 线 MES V4.2 切换第二天过站报工服务的应用日志（GBK、CRLF），启动时 DEBUG 级别把数据源口令打印了出来 |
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
| 15 | SRM/srm-notify/.env | env | SRM 供应商通知服务的 .env，短信通道密钥和 Redis 口令被一起打进了容器镜像 |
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
| 27 | 信息管理部/SSL VPN登录审计（2026年9月）.csv | csv | 涂小川为 L2 线切换复盘导出的 9 月 VPN 登录审计，用来核对集成商是否只在切换窗口内登录 |
| 28 | 信息管理部/scripts/New-LineTerminalAccounts.ps1 | ps1 | L2 线切换前一周涂小川按工位号给报工终端批量开域账号的 PowerShell 脚本，要以域管理员身份运行，该口令和 12 台终端共用的初始口令都写在参数区 |
| 29 | 信息管理部/syslog/rsyslog-ot.conf | conf | 信息管理部日志汇聚服务器的 rsyslog 配置，谭思远 7 月为专项检查整改把工业防火墙日志接入日志审计 |
| 30 | 信息管理部/域账号与组成员导出（2026-09-30）.txt | txt | 信息管理部涂小川 9 月底季度账号清理时用 PowerShell 导出的域账号与组成员清单（UTF-16），含手机号和工号 |
| 31 | 信息管理部/数据库/月结对账连接（Navicat导出）.ncx | ncx | 财务月结要核对 PLM 发布状态、QMS 放行和 WMS 盘点三方数据，宁佳慧从 Navicat 导出连接发给成本会计洪雅芝，库口令和堡垒机 SSH 隧道口令都在里面 |
| 32 | 信息管理部/生产与业务系统账号台账（2026Q3）.xlsx | xlsx | 信息管理部系统管理员涂小川维护、卓文彬 9 月底季度复核的生产与业务系统账号台账，当前口令在隐藏表，对象存储和短信接口密钥在深度隐藏表 |
| 33 | 信息管理部/运维终端hosts/hosts | noext | 信息管理部运维终端上的 hosts 副本，涂小川在 9 月 MES 切换前把所有业务系统和产线主机都写死在里面 |
| 34 | 信息管理部/集成商远程维保VPN账号开通清单（2026年9月）.pdf | pdf | 信息管理部涂小川 9 月 11 日为 L2 线 MES 切换给 4 家集成商开通远程维保 VPN 后导出的清单，账号统一初始口令 |
| 35 | 公文/关于加强产品图纸与技术资料外发管控的通知.ofd | ofd | 公司办公室 6 月 26 日印发、各部门从公文系统下载的 OFD 版图纸外发管控通知，列出外发管控联络组成员手机号 |
| 36 | 图纸外发/图纸外发审批单-岱衡精密-202606.docm | docm | 研发中心结构设计工程师欧阳清 2026 年 6 月向岱衡精密外发 HJ-VMC850 铸件图纸时填写的带宏审批单，PLM 外发链接和提取码被一起写进了审批单 |
| 37 | 图纸归档上云/main.tf | tf | 符浩然 8 月试点把停产机型的已发布图纸冷备到对象存储，Terraform 里给同步程序建 RAM 用户时顺手写了控制台登录口令 |
| 38 | 图纸归档上云/terraform.tfstate | tfstate | apply 之后留在研发共享盘试点目录里的状态文件，同步用 RAM 用户的控制台口令以明文记录，且没有要求绑定 MFA |
| 39 | 图纸归档上云/terraform.tfvars | tfvars | 图纸冷备试点目录里给 provider 传参的变量文件，云账号的 AccessKey 和 Secret 直接写着，目录整体放在研发共享盘上 |
| 40 | 备份/HMI工程备份/L2-HMI-01_project.dat | binary | L2 线 1 号工位 HMI 画面工程的二进制备份，工程师级口令以字符串形式留在文件里 |
| 41 | 工控安全/2026年产线工控安全专项检查报告.docx | docx | 信息管理部工控安全工程师谭思远 2026 年 6 月 22 日完成的产线工控安全专项检查报告送审稿，部长卓文彬审阅时在批注里写出了工业防火墙和 L1 主控 PLC 的口令 |
| 42 | 工控安全/L1立加线工控网络分区与数据流.drawio | drawio | 设备动力部阮俊杰在 4 月 L1 线 PLC 程序升级后画的工控分区与数据流示意图（draw.io 两页），PLC 节点属性写着项目口令 |
| 43 | 工控安全/icsfw-logparse/src/main.rs | rs | 谭思远 6 月专项检查时用 Rust 写的工业防火墙日志统计工具，导出接口的管理账号口令写进了常量 |
| 44 | 工艺部/HJ-VMC850整机工艺BOM（量产版V1.0）.xlsx | xlsx | 工艺部工艺 BOM 专员冉启航 9 月 28 日从 PLM 导出、葛建平复核的 HJ-VMC850 量产版整机工艺 BOM，523 行，采购单价列被隐藏 |
| 45 | 开发调试/SRM供应商登录抓包（2026-03-16）.har | har | 符浩然排查供应商登录后不提示改口令的问题时导出的浏览器 HAR，请求体里有供应商初始口令和返回令牌 |
| 46 | 归档/L1线PLC程序升级/2026-04 L1主控PLC程序升级包.zip | zip | 璟拓自动化交付的 L1 线主控 PLC 程序升级包（三层嵌套 zip），最内层批处理写着工程共享账号口令和 PLC 项目口令 |
| 47 | 归档/传输/HMI画面工程备份说明.txt | zip | 为通过邮件网关把 HMI 工程导出包改名成 .txt 传给集成商，runtime.ini 里有工程师级口令 |
| 48 | 归档/厂家交付/澈视ST03视觉程序V2.3交付包.rar | rar | 视觉检测厂家交付的程序包（RAR），交付说明里要求保留出厂弱口令 |
| 49 | 归档/历史资料/2018年机加车间DNC联网验收资料.zip | zip | 2018 年 DNC 联网项目的验收资料（旧 Windows 打包，GBK 文件名），移交的管理员口令和机床 FTP 口令一直沿用 |
| 50 | 归档/图纸外发/HJ-VMC850床身立柱铸件图纸（加密）.zip | zip | PLM 外发中心上线前从共享盘直接外发的床身立柱铸件图纸包（加密 zip），内含外发登记和接收人手机号 |
| 51 | 归档/数据库/mes_sys_user-20260918.sql.gz | gz | MES 切换前夜导出的用户表（gzip），45 名员工的手机号和工号齐全，口令列是不加盐的 MD5 |
| 52 | 归档/数据库/qms-sys-param-20261012.sql.bz2 | bz2 | QMS 系统参数表导出（bz2），发信口令和 MES 回调令牌明文保存 |
| 53 | 归档/日志/L1工程师站审计-202610.log.xz | xz | L1 线工程师站 10 月操作审计日志（xz），一条解锁失败记录带出了集成商输入的旧项目口令 |
| 54 | 归档/日志/视觉工位ST03日志-202610.7z | 7z | 澈视智能视觉检测工位 10 月日志打包（7z），一条图片上传重试日志把 FTP 口令打了出来 |
| 55 | 归档/配置备份/hj-opcua-gw01-etc-20261020.tar | tar | OPC UA 数采网关 /etc 的夜间备份 tar，采集账号口令明文写在 collector.conf |
| 56 | 归档/配置备份/srm-nginx-conf.tgz | tgz | SRM 门户 Nginx 配置备份（tar.gz），把运维后台账号写成了固定的 Basic 认证头 |
| 57 | 截图/HJ-VMC850导入小组群聊天记录.jpg | jpg | 研发中心宓立辰和采购部霍玉婷 9 月 18 日在导入小组群里直接发了两个加密文件的打开口令，被组员截图转发 |
| 58 | 截图/L1主控PLC变量表截图.bmp | bmp | 设备动力部阮俊杰 4 月 L1 线 PLC 升级后给 MES 项目组核对信号地址时截的变量表，末行备注写着项目口令 |
| 59 | 截图/L2线HMI屏边便签照片.jpg | jpg | 工控安全专项检查组 6 月在 L2 线线头总控 HMI 屏边拍到的便签照片，写着 HMI、环网交换机和工程师站口令 |
| 60 | 截图/PLM文件库服务账号连接排查.png | png | 信息管理部符浩然 8 月排查 PLM 检入变慢时截的命令行窗口，sqlcmd 参数里带着 PLM 服务账号口令 |
| 61 | 截图/ST03视觉检测软件登录页.gif | gif | 质量部苗欣妍 6 月专项检查时截的视觉检测软件登录页，浏览器自动填充了出厂口令并切换成明文显示 |
| 62 | 截图/WMS入库差异清单截图.png | png | 采购员濮凯 8 月发给仓库说明收货差异时截的 WMS 页面，列表含供应商送货人姓名和手机号 |
| 63 | 截图/域控PowerShell批量创建产线报工账号.png | png | 信息管理部涂小川 9 月为 L2 线 12 个报工终端批量建域账号时截的 PowerShell 窗口，统一初始口令写在命令里 |
| 64 | 截图/堡垒机会话-WMS库手工备份.png | png | 8 月 18 日 WMS 盘点前，数据库管理员宁佳慧在堡垒机会话里手工备份 WMS 库时的截图，命令行带着数据库口令 |
| 65 | 截图/设备联网平台车间OEE看板.webp | webp | 智能制造部牛振宇 10 月发到经营例会群的车间大屏看板截图，数采网关面板标出了双网卡地址和采集账号 |
| 66 | 扫描件/HJ-VMC650主轴单元更换维修工单.tif | tif | 售后服务 4 月为客户更换 HJ-VMC650 主轴单元的纸质维修工单，扫描成 TIFF 归档到 8D 资料，票面有三人的手机号 |
| 67 | 扫描件/集成商驻场调试人员身份证登记（扫描）.jpg | jpg | 人力行政部寿立伟 9 月为 4 名集成商驻场工程师办门禁卡时手写登记后扫描的表格，含身份证号 |
| 68 | 数据分析/L2线切换后OEE损失分析.ipynb | ipynb | OEE 分析工程师牛振宇做 L2 线切换后损失分析的 Jupyter 笔记本，连接参数里写着设备联网平台管理员口令 |
| 69 | 数采/OPC UA数采网关接口说明V2.1.docx | docx | 智能制造部数字化工程师柏雨桐编写、信息管理部符浩然 5 月 8 日用修订模式改过的 OPC UA 网关接口说明，修订痕迹同时保留了采集账号的新旧口令 |
| 70 | 数采/OPC UA节点导出（L1线）.tsv | tsv | 柏雨桐 5 月为 MES V4.2 扭矩采集对接从数采网关导出的 L1 线 190 个节点，文件头记了导出账号 |
| 71 | 数采/opcua-gateway/README.md | md | 智能制造部柏雨桐放在内部 Git 仓库里的数采网关 README，直接贴了缓冲库连接串和采集账号联调口令 |
| 72 | 数采/opcua-gateway/gateway.toml | toml | 数采网关的 TOML 配置，用户表直接用明文保存 OPC UA 采集账号口令，缓冲库连接串也在里面 |
| 73 | 数采/tools/opcua_snapshot.py | py | 柏雨桐 4 月 L1 线 PLC 升级后写的 OPC UA 节点快照脚本，采集账号口令写在模块常量里 |
| 74 | 日志/icsfw/HJ-ICSFW-01-alert-20260612.log | log | 工控安全专项检查第 5 天从工业防火墙导出的告警日志，学习模式下车间无线和办公桌面对 PLC 的 S7 写操作全部放行 |
| 75 | 日志/opcua-gateway/gateway.log | log | 数采网关 5 月 8 日更换证书和口令后的运行日志，启动时把缓冲库连接串完整打印了出来 |
| 76 | 日志/plm-db/ERRORLOG.log | log | PLM 数据库服务器 8 月的 ERRORLOG（UTF-16），桌面网段不断尝试 sa 登录，plm_svc 同时用于应用和备份 |
| 77 | 日志/srm-nginx/access.log | log | SRM 门户 Nginx 3 月 16 日上午的访问日志，旧版供应商登录接口用 GET 传口令，初始口令留在了查询串里 |
| 78 | 日志/sslvpn/sslvpn-auth-2026-09-19.log | log | MES 切换前一天 SSL VPN 的认证日志，清晨有一段针对 vpnadmin 的口令爆破，夜里 LDAP 调试把集成商口令记了下来 |
| 79 | 智能制造部/L2切换/L2线数据流向与边界评审图（V4.2切换版）.vsdx | vsdx | 9 月 15 日切换评审会前，柏雨桐画、谭思远补边界策略的 L2 线数据流向图，为说明数采区汇聚交换机由谁管理，把它的 SNMP 写团体名填进了形状数据 |
| 80 | 机加车间/DNC程序传输与机床工控机病毒查杀操作指引.pdf | pdf | 机加车间数控程序员闵晓刚 7 月编写的 DNC 程序传输与病毒查杀指引 PDF，Launch 链接直接指向文件服务器上的批处理和查杀程序 |
| 81 | 机加车间/dnc-send/dnc_send.c | c | 栎川数控为机加车间定制的 DNC 批量下发工具 C 源码，DNC 管理口令和机床 FTP 出厂口令编译进了宏 |
| 82 | 机加车间/hj-dnc01/LcDnc.ini | ini | 机加车间 DNC 服务器上栎川 DNC 客户端的 INI（GBK、CRLF），开启了自动登录，口令和机床 FTP 口令都是明文 |
| 83 | 机加车间/机床FTP批量配置/cnc-ftp.conf | conf | 10 月机加车间到了两台五轴样机，闵晓刚在 DNC 配置工具里加完机床后导出的传输参数（CRLF），五台机床 FTP 仍是出厂口令，两台卧加是 2018 年验收时改的口令 |
| 84 | 档案/2020年L1立加装配线电控系统竣工移交清单.doc | doc | 2020 年 L1 装配线自动化改造竣工时集成商璟拓自动化移交、档案室保存的 Word 97 格式清单，2026 年专项检查时发现里面的 PLC、HMI 和 SCADA 口令从未修改 |
| 85 | 汇报材料/2026年上半年智能制造推进汇报.pptx | pptx | 智能制造部部长祝明远 7 月 8 日在公司半年经营会上的智能制造推进汇报，演讲者备注和一页隐藏幻灯片里写了视觉工位、设备联网平台和环网交换机的口令 |
| 86 | 点检App/android/app/src/main/java/com/hengjun/inspect/config/AppConfig.kt | kt | 设备点检 App 安卓端的 Kotlin 配置对象，1.8.0 正式包里仍带着演示账号口令和照片对象存储密钥 |
| 87 | 点检App/ios/HjInspect-Config.plist | plist | 应雪峰找外包开发的点检 App 在空压站和 L1 拧紧轴试点 NFC 标签点检，发 TestFlight 版时把测试账号口令写进了 Info 配置字典 |
| 88 | 研发中心/HJ-VMC850五轴机型量产导入方案（加密）.docx | docx | 研发中心主任宓立辰 9 月 18 日编制的 HJ-VMC850 量产导入方案，含目标成本与对外报价，按导入小组要求用 Word 口令加密后发到小组邮箱 |
| 89 | 网络设备/互联网边界/HJ-FW-EDGE01_full-config.conf | netdev | 6 月 PLM 外发中心上线前，甘立群为给岱衡精密开图纸交换专线改了边界防火墙策略，改前导出的全量备份里有专线的 IPsec 预共享密钥和 AD 认证用的 LDAP 绑定口令 |
| 90 | 网络设备/产线环网/HJ-LINE-SW01_running-config.txt | netdev | 璟拓自动化在 L2 线切换结束后交回的产线环网主交换机运行配置，admin 用 type 7 可逆口令，SNMP 读写团体名明文 |
| 91 | 网络设备/办公网核心/HJ-CORE-SW01_current-config.cfg | netdev | 信息管理部甘立群 8 月为基地拓扑更新导出的办公网核心交换机配置，SNMP 读写团体名和本地账号都在里面 |
| 92 | 网络设备/车间汇聚/HJ-PLANT-AGG01_display-current.cfg | netdev | 工控安全专项检查期间导出的车间汇聚交换机 display current-configuration，集成商维护账号仍在 |
| 93 | 能源管理/ems-collector/meter.cfg | cfg | 能源管理系统电表采集程序的配置，应雪峰为接入空压站电表时修改，上报接口口令为明文 |
| 94 | 装配车间/L2卧加线MES V4.2切换启动会（宏版）.pptm | pptm | MES 项目经理闫晓峰 9 月 14 日 L2 线切换启动会使用的带计时宏演示文稿，联系人页列出切换小组手机号 |
| 95 | 装配车间/L2卧加线交接班记录（2026-09-20夜班）.txt | txt | L2 线班长包志刚 9 月 20 日 MES 切换夜班结束时用记事本写的交接班记录（ANSI 编码），遗留问题里抄了数据库临时口令 |
| 96 | 装配车间/L2线MES切换期间班组排班表（9月）.et | et | L2 卧加线班长包志刚用 WPS 表格排的 9 月班组排班，MES 切换三天标了值守人员，底部附了手机号 |
| 97 | 装配车间/报工终端/L2报工终端自动登录.reg | reg | L2 线报工终端批量导入的注册表文件，让终端开机自动以域账号登录并连接 MES |
| 98 | 装配车间/报工终端/mes_autologin.vbs | vbs | L2 线报工终端开机自动登录 MES 的 VBS 脚本（ANSI 编码），切换期共享账号口令写在常量里 |
| 99 | 视觉/vision-result-uploader/main.go | go | 澈视智能为 ST03 工位写的检测结果上传程序 Go 源码，QMS 接口令牌和对象存储口令写在常量里 |
| 100 | 视觉/vision-uploader/docker-compose.yaml | yaml | 澈视智能交付的检测图片上传服务 compose 文件，视觉软件出厂口令和对象存储口令写在环境变量里 |
| 101 | 设备动力部/2026年10月设备OEE与产能月报.xlsx | xlsx | 智能制造部 OEE 分析工程师牛振宇 11 月 3 日汇总的 10 月设备 OEE 与产能月报，底部几行数控机床网卡与 DHCP 保留记录被隐藏 |
| 102 | 设备动力部/工程口令库/装配线PLC与HMI工程口令库.kdbx | kdbx | 专项检查整改后设备动力部建立的 KeePass 工程口令库，集中保存 PLC、HMI、SCADA、工业防火墙和数采口令 |
| 103 | 设备动力部/工程师站/map_eng.bat | bat | 阮俊杰 4 月 PLC 程序升级后挂进 L1 工程师站计划任务的批处理（ANSI 编码），每次登录映射 PLC 程序库和 HMI 备份盘，服务账号口令就写在 set PASS= 一行 |
| 104 | 设备动力部/点检平板返修/hj_inspect_cache.db | sqlite | 一台点检平板屏幕摔坏送修前，桑红霞让外包开发把 App 数据导出来备份，SQLite 缓存里有 5 名点检员的手机号、登录令牌和 40 条点检任务 |
| 105 | 设备动力部/装配线PLC与HMI年度维保合同（璟拓自动化）.docx | docx | 设备动力部部长季长青 2026 年 2 月起草、采购部霍玉婷改定的装配线电控系统年度维保合同，含集成商远程维保账号与收款账号 |
| 106 | 设备动力部/装配线电控备件库存（LibreOffice）.ods | ods | 设备动力部备件管理员桑红霞用 LibreOffice 维护的装配线电控备件库存表，表尾记了备件柜密码锁号码 |
| 107 | 设备动力部/远程桌面/LineView产线总览（RemoteApp）.rdp | rdp | 阮俊杰为了在办公室看 L1、L2 线停机状态，把 SCADA 上的 LineView 总览发布成 RemoteApp 并另存的连接文件，勾了记住凭据，用的是 SCADA 工程账号 |
| 108 | 设备动力部/集成商交接/璟拓驻场维护书签.mxtsessions | mobaxterm | 璟拓驻场工程师离场前交给设备动力部的 MobaXterm 书签，产线维护常去的堡垒机、SCADA、环网交换机 Telnet 和 DNC 都在一个文件夹里 |
| 109 | 设备联网平台/docs/部署手册.adoc | adoc | 智能制造部牛振宇维护的设备联网平台部署手册（AsciiDoc），初始化命令里写着 MySQL 管理员口令和时序库默认口令 |
| 110 | 证书/7月证书续期交接（给涂小川）.txt | txt | 甘立群 7 月休假前留给涂小川的证书续期交接便条，写明 SRM 的 p12 和 PLM 的 pfx 各用什么口令导入 |
| 111 | 证书/mes/mes-tomcat.jks | jks | MES V4.2 门户 Tomcat 的 JKS 密钥库，朔方软件交付时沿用 JDK 默认口令 |
| 112 | 证书/mes/server.xml | xml | 朔方软件交付的 MES V4.2 门户 Tomcat 主配置，9 月切换时把生产库 JNDI 数据源也挪进了 server.xml，密钥库口令和 MES 库口令同在一个文件 |
| 113 | 证书/opcua/hj-opcua-gw01.der | der | 5 月 8 日更换的 OPC UA 数采网关应用实例证书（DER），由 OT 根 CA 签发 |
| 114 | 证书/ot-ca/衡钧装备OT根CA.cer | cer | 同一 OT 根 CA 的 DER 版本，供只认 DER 的 HMI 和视觉工控机导入 |
| 115 | 证书/ot-ca/衡钧装备OT根CA.crt | crt | 信息管理部为 OPC UA 客户端认证自建的 OT 根 CA 证书（PEM），数采网关和 MES 都信任它 |
| 116 | 证书/plm/plm-iis.pfx | pfx | PLM 外发中心上线前给 plm 站点换证书，甘立群从 OT 根 CA 签好后导出给 IIS 的 PFX；根 CA 证书明文，站点证书和私钥加密 |
| 117 | 证书/srm/srm-fullchain.pem | pem | SRM 供应商门户的证书链（服务器证书 + 根 CA），续期时从 Nginx 目录导出 |
| 118 | 证书/srm/srm-portal.key | key_pem | 7 月续期 SRM 证书时 Nginx 目录被整体拷到信息管理部共享盘做备份，证书私钥没有设口令，和链文件放在一起 |
| 119 | 证书/srm/srm-portal.p12 | p12 | SRM 门户证书与私钥的 PKCS#12 打包，供门户服务器重装时快速导入 |
| 120 | 财务部/2026年1-9月设备与软件采购付款明细.xls | xls | 财务部出纳郜敏 10 月为内审导出的 1—9 月设备与软件采购付款明细（Excel 97-2003 格式） |
| 121 | 质量部/2026年IQC来料检验批次统计（宏）.xlsm | xlsm | 质量部来料检验员鲍文杰记录 1—8 月 IQC 批次的带宏工作簿，宏按供应商统计让步接收批次 |
| 122 | 质量部/HJ-VMC850首台整机首件检验记录（扫描件）.pdf | pdf | 质量部 10 月 23 日扫描归档的 HJ-VMC850 首台整机首件检验纸质记录，检验员手写了数控系统维护口令 |
| 123 | 质量部/HJ-VMC系列主轴异响质量问题8D报告.pptx | pptx | 质量部庞国庆 4 月 17 日向质量例会汇报的 HJ-VMC650 主轴异响 8D 报告，原因分析表用了合并单元格 |
| 124 | 质量部/整机质量追溯与首件检验管理规定（征求意见稿）.odt | odt | 质量部庞国庆 5 月用 LibreOffice 起草的整机质量追溯规定征求意见稿，计量室苗欣妍在三坐标一段加了批注，隐藏段落里还有 QMS 公共账号口令 |
| 125 | 运维密钥/mes-app01/authorized_keys | authorized_keys | MES 应用节点 mes 账号的 authorized_keys，朔方软件驻场公钥在切换结束后仍未清理 |
| 126 | 运维密钥/tan.siyuan/id_ed25519 | key_openssh | 专项检查期间谭思远在自己笔记本 hj-sec-lt07 上生成、用来登录堡垒机做配置核查的 ed25519 私钥，为跑批量脚本没有设口令 |
| 127 | 运维密钥/tan.siyuan/id_ed25519.pub | ssh_pub | 同一把密钥的公钥，已提交给堡垒机管理员登记，注释是谭思远账号和笔记本主机名 |
| 128 | 运维密钥/tan.siyuan/known_hosts | known_hosts | 谭思远笔记本里的 known_hosts，开了 HashKnownHosts，但条目只覆盖堡垒机、数采网关和设备联网平台几台，拿内网地址表逐个算哈希就能还原 |
| 129 | 运维密钥/tan.siyuan/ssh_config | ssh_config | 工控安全工程师谭思远笔记本上的 SSH 客户端配置，经堡垒机跳到数采网关、MES 应用节点和设备联网平台 |
| 130 | 运维密钥/集成商/sf-toux.ppk | ppk | 朔方软件驻场工程师交给信息管理部的 PuTTY 私钥，用于登录 MES 应用节点 |
| 131 | 运维手册/产线环网交换机巡检手册.rst | rst | 设备动力部阮俊杰写的产线环网交换机月度巡检手册（Sphinx 文档），登录示例里留了全部交换机共用的本地口令 |
| 132 | 远程运维/FinalShell/conn/设备联网平台.json | finalshell | OEE 分析工程师牛振宇 FinalShell 保存的设备联网平台服务器 root 连接 |
| 133 | 远程运维/SecureCRT/Sessions/MES应用节点01.ini | securecrt | MES 项目经理闫晓峰 SecureCRT 里保存口令的 MES 应用节点会话 |
| 134 | 远程运维/VPN/衡钧装备集成商远程维保.ovpn | ovpn | 璟拓自动化维保合同续签后，信息管理部给驻外工程师邬建中单独开的 OpenVPN 配置，为省去每次输入，把维保账号和口令内联进了文件 |
| 135 | 远程运维/WireGuard/PLM图纸异地备份.conf | wireguard | 研发中心常州分中心要能离线调阅受控图纸，信息管理部在 PLM 文件服务器上加的 WireGuard 隧道，每晚同步增量，私钥和预共享密钥都在配置里 |
| 136 | 远程运维/Xshell/数采网关-root.xsh | xsh | 柏雨桐 4 月排查 L1 线 PLC 升级后数采断点时建的 Xshell 会话，root 口令和工程师站相同，会话文件随智能制造部共享盘同步 |
| 137 | 邮件/机加车间/Fw DNC服务器升级V6.1远程协助安排.eml | eml | 机加车间数控程序员把厂家的远程升级来信作为附件转给工控安全工程师，内层邮件写着 DNC 管理员口令 |
| 138 | 邮件/装配车间/L2卧加线MES切换第1周情况.eml | eml | L2 线班长用 Foxmail 发的 GBK 编码切换周报，附件记录了终端账号、数采网关和 PLC 地址 |
| 139 | 邮件/设备动力部/2026-09-28 工程口令库启用通知.eml | eml | 设备动力部部长群发的工程口令库启用通知，正文写了 KeePass 主口令和库文件的共享路径 |
| 140 | 邮件/质量部/2026质量月活动与整机扫码追溯通知.eml | eml | 质量部群发的 HTML 质量月通知，嵌了外链跟踪像素，还把班组临时用的 QMS 公共账号口令写进了正文 |
| 141 | 邮件/采购部/HJ-VMC850首批毛坯图外发（附件加密）.eml | eml | 采购部 SQE 给铸件供应商外发五轴机型毛坯图的邮件，附件为 ZipCrypto 加密的 zip |
| 142 | 邮件/采购部/Re HJ-VMC850首批毛坯图压缩包口令.eml | eml | 7 分钟后发出的口令邮件，收件人和加密附件邮件完全相同，并抄送了供应商技术科公共邮箱 |
| 143 | 邮件/采购部/鸿屹传动9月对账确认.msg | msg | 鸿屹传动 10 月 8 日发来的丝杠导轨 9 月对账，霍玉婷转存为 msg 附在付款申请后面；对方顺带反映 SRM 账号还是初始口令，正文里有收款账号和信用代码 |
| 144 | 采购部/SRM供应商门户账号与付款信息（2026年度）.xlsx | xlsx | 采购主管霍玉婷维护的 2026 年度 SRM 供应商门户账号与付款信息表，大部分供应商仍是统一初始口令，收款账号列被隐藏 |
| 145 | 采购部/供应商门户操作指南（网页存档）.mht | mht | 供应商用浏览器另存的 SRM 门户操作指南页面，被转回采购部存档，指南里写着统一初始口令 |
| 146 | 采购部/岱衡精密2026年度铸件采购框架合同（加密）.pdf | pdf | 采购主管霍玉婷 1 月与岱衡精密签订的 2026 年度铸件采购框架合同电子版，含铸件单价，按公司要求加密后发给供应商 |
| 147 | 采购部/机器视觉检测系统采购合同（澈视智能）.rtf | rtf | 采购部供应商质量工程师管思敏从合同管理系统导出的视觉检测系统采购合同 RTF 文本，第三条写着检测软件出厂口令 |
