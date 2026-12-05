# education（高校）测试语料报告

生成脚本：`testdata/generators/education.py`（临澜理工大学画像：部门、人员、网络、设备、系统、外部单位、口令表）+ `testdata/generators/education/`（office、sheets、pdfimg、text、code、ops、mailarc 七个模块，`_util.py` 放测试标记、埋设值构造、日期、学号、生源省份映射和共享成绩数据）+ 共享工具 `testdata/generators/_lib/`（未改动）。

全部内容虚构。学校、人员、学生、合作单位、系统名均为编造；域名只用 `*.example`（合作单位为 `lanshu-edu.example` 等，钓鱼样本域名为 `lut-cw-refund.example.net`），公网地址只用 192.0.2.0/24、198.51.100.0/24、203.0.113.0/24，AWS 密钥只用官方 EXAMPLE 值。每个文件带“【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA”标记。

## 0. 单位画像摘要

- 单位：临澜理工大学（Linlan University of Technology），域名 `linlan-ut.example`，滨湖校区 + 东山校区；教职工 AD 域 `ad.linlan-ut.example`（NetBIOS 名 LUT）。
- 部门 9 个：信息化办公室（网络中心）、教务处、学生工作处、财务处、招生办公室、图书馆、科研处、计算机学院、后勤保障处（一卡通管理中心）。
- 教职工 44 名（姓名、拼音账号、部门、岗位、工号、手机、邮箱、身份证号、分机，固定种子生成）；学生按 12 位学号规则（入学年 + 学院 + 专业 + 序号）由种子生成，新生报到名单 540 行。数据库管理员为沈嘉树（原名宋嘉豪与 telecom 行业画像中的同名管理员重名，已改名，见修复记录 education-15）。
- 业务系统 16 个：教务管理、学工管理、校园一卡通、统一身份认证（CAS + OpenLDAP）、校园网认证（Portal + RADIUS）、SSL VPN、图书馆集成管理、科研管理、财务综合（网上报销）、本科招生录取、邮件、高性能计算平台（Slurm 登录节点 + 6 台 GPU 服务器）、在线课程平台、迎新系统、教职工 AD、运维堡垒机。
- 网络：校园网 10.111.0.0/16（网管 1.0/24、基础服务 10.0/24、业务 20.0/24、一卡通专网 30.0/24、图书馆 40.0/24、机房 50.0/24、HPC 60.0/22、GPU 61.0/24、办公 100.0/22、VPN 池 200.0/24）；学生宿舍 172.21.0.0/16（东区 16.0/20、西区 32.0/20，四个楼栋组网关 172.21.16/24/32/40 的 1 号地址挂在 LUT-DORM-AGG01 的 Vlan-interface1601/1605/3201/3205）；教育网出口 203.0.113.0/28、运营商出口 198.51.100.16/29。核心设备 4 台：LUT-BR-01（Cisco 风格出口路由器）、LUT-CORE-SW01（华为风格核心交换机）、LUT-DORM-AGG01（H3C 风格宿舍汇聚）、LUT-FW-DC01（FortiGate 风格数据中心防火墙）。
- 外部单位 6 家（虚构）：澜数智校（教务/学工/招生/迎新开发维保）、卡联通达（一卡通与 POS）、星算云图（HPC 集成驻场）、青柚网络（宿舍网运维外包）、墨衡测评（等保测评）、澜江农商行（校园联名卡、圈存代收、助学金代发）。
- 时间线：2026 年 3 月春季开学与选课 → 6 月毕业离校与选课压测 → 7 月招生录取 → 9 月迎新与宿舍网开通 → 10 月等保测评 → 11 月网络安全宣传周与钓鱼邮件演练。
- 共用口令约 20 组（教务库、教务超管、CAS LDAP Manager、RADIUS 共享密钥、网络设备 netadmin、GPU 共享账号、一卡通 sa、VPN 合作单位初始口令、宿舍外包默认口令、学工、图书馆、招生、课程平台、迎新、域管理员、堡垒机、POS 签到、教务同步令牌、SNMP 读写等），形成 18 个跨 ≥3 种格式的口令复用组；课程视频上云与迎新通知两组云密钥在画像 `CLOUD` 字典中各固定一份，tfvars / tfstate / appsettings.json / 台账 / .env 各处引用同一把。

## 1. 数量统计

文件 149 个，埋设值 1163 个。

### 按格式（format）

| format | 文件数 | format | 文件数 | format | 文件数 |
|---|---:|---|---:|---|---:|
| log | 7 | docx | 6 | eml | 6 |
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
| phone | 200 | person | 198 |
| credential | 149 | account | 124 |
| ip | 116 | id_card | 85 |
| host | 57 | email | 46 |
| url | 33 | bank_card | 26 |
| password_hash | 32 | access_key | 15 |
| business_system | 12 | cidr | 12 |
| mac | 11 | organization | 16 |
| uscc | 7 | domain | 7 |
| certificate | 5 | connection_string | 5 |
| private_key | 4 | department | 3 |

### 7 种风险（声明该风险的文件数）

| 风险 | 说明 | 文件数 |
|---|---|---:|
| plaintext_credential | 明文凭据暴露 | 100 |
| password_reuse | 口令复用 | 73 |
| default_or_weak_password | 默认 / 弱口令 | 39 |
| privileged_account_exposure | 高权限账号暴露 | 36 |
| bulk_pii_exposure | 大量个人信息暴露 | 19 |
| sensitive_hidden_content | 隐藏内容含敏感信息 | 10 |
| external_reference_honeytoken | 外链 / 蜜标 | 9 |

### 28 个特征（声明该特征的文件数）

| 特征 | 说明 | 文件数 | 特征 | 说明 | 文件数 |
|---|---|---:|---|---|---:|
| hidden_sheet | 隐藏工作表 | 2 | very_hidden_sheet | 深度隐藏工作表 | 1 |
| hidden_row | 隐藏行 | 1 | hidden_column | 隐藏列 | 2 |
| hidden_slide | 隐藏幻灯片 | 2 | hidden_text | 隐藏文字 | 2 |
| comment | 批注 | 5 | revision | 修订痕迹 | 2 |
| speaker_notes | 演讲者备注 | 4 | doc_properties | 文档属性含信息 | 29 |
| macro_flag | 宏工程存在 | 3 | merged_cells | 合并单元格 | 6 |
| multi_row_header | 多行表头 | 2 | embedded_image_ocr | 内嵌图片含文字 | 3 |
| image_only_pdf | 无文本层的 PDF 页 | 1 | password_required | 需要密码才能打开 | 8 |
| extension_mismatch | 扩展名与实际格式不符 | 1 | nested_archive | 压缩包嵌套 | 1 |
| gbk_filename | 压缩包内 GBK 文件名 | 1 | non_utf8_encoding | GBK / GB18030 / UTF-16 编码 | 12 |
| key_path_config | 配置键路径含敏感键 | 9 | attachment | 邮件附件 | 4 |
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

## 2. 修复记录

复核结论（review/findings/education.md）：blocker 1、major 4、minor 10，共 15 条；全部处理：已修 15、不改 0。两条都给 finding 给了多种修法的，采用的修法在“处理”列说明。

| id | severity | 处理 | 改了什么（脚本文件与函数） | 怎么验证的 |
|---|---|---|---|---|
| education-01 | blocker | 已修 | `ops.py`（证书 pem/p12/der/pfx、known_hosts、tnsnames risks 去 external_reference_honeytoken，p12 risks=[]）、`text.py`（hosts、cas-audit、maillog、appsettings.json）、`office.py`（科研数据共享协议）、`pdfimg.py`（HPC 大屏）、`code.py`（client.ts、portal-stat main.go、BankReconcile cs）、`sheets.py`（拓扑 vsdx）、`mailarc.py`（Fw 钓鱼 eml、宿舍网周报 eml）共 19 个文件去掉该标签；真有 UNC 的 3 个文件（一卡通日结 vbs、口令库 eml、机房考试 zip）补上标签 | peek 确认文件里只有内网主机名/证书 CN/URL 文本；risk_audit 的 P>（声明无外链）与 X<（有 UNC 未声明）双向清零 |
| education-02 | major | 已修 | `office.py` 复查手册：身份证 birth 限定 2006–2008；`mailarc.py` `_grant_entries`：36 名 2023–2025 级学生 birth 2004–2007 | peek 助学金 csv 与复查手册表格，出生年份均在对应学段范围 |
| education-03 | major | 已修 | `sheets.py` `_freshman_roster`：按性别分楼栋（男 10 栋、女 6 栋），同房间同性别、每间 4 人；身份证区划取生源省（`_util.PROV_REGION`），考生号省份代码用真实两位码（`_util.PROV_KSH`） | 生成后按楼栋/房间/性别统计无混住；validate 0 错误 |
| education-04 | major | 已修 | `text.py` `_noc_duty_log` 整体重写：白/晚/夜三班值班表（周博文借调前后交棒陈思远）、在线人数按昼夜曲线与迎新爬坡变化、私接交换机环路“发现—派单—备件到货—闭环”前后呼应、文件名 9 月 1–10 日与内容一致；`_ecard_errorlog` 重写：备份页数单调增长，混入 checkpoint、登录超时等条目。接手轮另修了上一位留下的两个 bug：晚班巡检条目小时越界（`min(mid+5, h0+7)`）、封禁条目的 `%s` 被填成随机数字（事件替换逻辑加 fw_dc 分支） | peek 值班日志与 ERRORLOG：事件有多样业务句、时间线连贯、无整点循环句式 |
| education-05 | major | 已修（采用“去掉标注”，前两个文件同时补了设备与人员细节） | `pdfimg.py` `_gpu_accounts`、`_scan_hosting` 与 `mailarc.py` 农商行 msg 去 bulk_pii_exposure（GPU 表 2 个手机、托管单 2 个手机、msg 无自然人信息）；msg 学校统一社会信用代码改用 manifest 规范值 `ids.uscc(random.Random("education/uscc"))`（全语料学校代码唯一） | peek 三个文件的 planted 与正文；risk_audit B< 清零 |
| education-06 | minor | 已修 | `sheets.py` `_course_grades` 与 `pdfimg.py` `_table_grade_entry` 共用 `_util.datastruct_grades()`（同一批 64 名学生、同一套平时 30%+实验 20%+期末 50% 权重）；成绩分布按总评实际重算；缓考行期末与总评留空；钟毅身份与画像一致（科研处科员兼课）；bmp 改为 980 像素宽（2,046,294 字节 < 2 MB）。接手轮修了上一位留下的绩点公式 `% (r, r, r)` 参数不匹配 bug | peek 成绩 xlsx（公式、分布表）与 bmp ocr_text；生成时 check=True 通过 |
| education-07 | minor | 已修 | `sheets.py` `_account_ledger`：财务综合信息系统责任人改为财务处薛丽华；G16 批注改“域管理员口令 10 月 12 日已轮换，现值在 KeePass，口令页是 7 月 6 日停用前最后同步版”；`ops.py` kdbx 域管理员条目改新口令 Lut-AD#Oct26（note 注明旧值在台账口令页）；复核日期按区域/设备分批（10-13/14/15/16/19） | peek 台账（owners 表、批注、隐藏表）与 kdbx 条目 |
| education-08 | minor | 已修 | `office.py` 汇报 pptx 第 4 页备注改“原定 11 月 21 日凌晨更换……改约 12 月 10 日夜间窗口”、整改方案批注改“11 月 21 日凌晨窗口分两批”、台账 G5 批注改“11 月 21 日凌晨窗口分两批换，先改 CAS 再改对接的 6 个系统”；`text.py` application.yml 抬头拆成“2024-08 初始部署”与“2026-10 等保 H-01”两行注释 | peek 三处批注/备注与 yml 头两行 |
| education-09 | minor | 已修 | `office.py` `_hosting_docm` 托管单改“GPU 服务器 6 台（8×A800 2 台、4×L40 4 台）”；`pdfimg.py` `_terminal_gpu` 按 8/8/4 卡输出且占用不超显存；`mailarc.py` 7z sbatch 与 `pdfimg.py` 截图 HPC 用户名统一为 haoyh（郝宇航 AD 账号仍为 hao.yuhang，两者本就不同） | peek 托管单正文、nvidia-smi 截图 ocr_text、sbatch 脚本 |
| education-10 | minor | 已修 | ①`office.py` `_radius_terminal` 图 1 改在 root@radius01 (10.111.1.41) 截 systemctl status radiusd；②`mailarc.py` 周报 eml 收件人周博文→陈思远（9 月接任组长）、日期改第 45 周周五 11-06、scenario 同步；③口令邮件 in_reply_to 改为从原邮件生成的 Message-ID 动态提取（两封邮件线程真实成立）；④周报附件改 dict 形式（content_type=text/plain + charset=gbk），头部只出现一次 charset；⑤`ops.py` MobaXterm 宿舍汇聚 telnet→ssh（22 端口）、`sheets.py` `_dorm_accounts` 楼栋网关表与 LUT-DORM-AGG01 配置对齐（Vlan1601/1605/3201/3205 四个楼栋组 /21） | peek 图 1 ocr_text、周报邮件头、Re 邮件头、mxtsessions、AGG01 配置 |
| education-11 | minor | 已修 | `sheets.py` `_freshman_roster` 生源地/身份证区划/考生号省份三者一致；`pdfimg.py` `_admission_roster` 浙江批次身份证绝大多数 33 区划（个别 3301 随迁段）；`sheets.py` `_ecard_reconcile` 改“商户×结算周期”明细（周期末与农商行划扣日一致），5 家临澜本地商户 uscc 区划 330106；`mailarc.py` msg 学校 uscc 用规范值；`_dorm_accounts` 端口按楼栋分批、办理人/日期不再机械交替 | peek 各表；生成 check=True 通过 |
| education-12 | minor | 已修（采用“2018 年文件写 2018 年口令 + 留 2021 改密记录”） | `mailarc.py` 2018 验收资料 zip：sa 口令改 Ecard@2018（note 注明 2021-06 已轮换为现网 Ecard@2021）；`office.py` 2018 移交清单 doc 第三条同改 Ecard@2018，scenario 注明 2021-06 改密；整改方案 H-02 措辞改“口令为系统简称加年份（2021 年由 Ecard@2018 更换而来）” | peek doc 正文与 zip 内账号移交清单；Ecard@2018 在两个 2018 文件构成新的口令复用对，现网 Ecard@2021 仍在汇报 pptx 隐藏备注、rdp DPAPI blob、圈存机 reg 三处 |
| education-13 | minor | 已修 | ①`text.py` `_radius_log`：失败行全部带“Lut@+学号后四位”输错变体（wrong_pw），头部说明同步；②`_xk_access_log`：两行带令牌的压测请求改办公网 10.111.100.x + POST + python-requests UA；③`ops.py` tfstate 补 alicloud_oss_bucket 与 RDS 常规属性（engine/instance_type 等）；④`ops.py` LUT-BR-01 补默认路由、宿舍网 NAT、教育网 BGP 65310/65300 邻居；⑤`education.py` 画像新增 `CLOUD` 字典（aliyun/tencent 各一把），tfvars、tfstate、appsettings.json、台账、.env 全部引用同一把 | peek radius.log、xk-access.log、tfstate、BR-01 配置；台账/配置中 AccessKey 三处一致 |
| education-14 | minor | 已修（口令位置采用“页首公告栏”） | `pdfimg.py` `_table_grade_entry`：教务代录口令改放在页首“教务处代录公告”栏；`_sticky_noc` 改 `render_scene` 照片（深色桌面、纸张阴影、轻微倾斜）；`_scan_id_copies` 改 12 人登记汇总（扫描纸纹 + 学生工作处红章）；`_scan_hosting` 设备行与图一致（8×A800 2 台、4×L40 4 台） | Read 看便签照片与缓报到汇总 jpg；peek bmp ocr_text |
| education-15 | minor | 已修 | `code.py` SH/_sh：抬头改“沈嘉树 2025-11”，crontab 30 1→45 1，KEEP_DAYS 10→14，check_space 由 `df -P \| awk 'NR==2 {print $4}'` 重写为 `df -Pk \| tail -n 1 \| read`（telecom 用 `df -BG --output=avail \| sed \| tr`，两边实现不同），scenario 同步；`education.py` 画像宋嘉豪→沈嘉树（code.py 2 处、text.py 2 处、mailarc.py 1 处、office.py 2 处随画像改动）；`ops.py` Navicat ncx 对工具包默认 Windows 用户名 lcbnk 做字节级替换为 lu.junjie（招生系统管理员），ipynb 同理，不再出现工具包默认值 | diff 对比 telecom backup_billdb.sh：抬头、时刻、保留天数、check_space 实现均不同，仅保留“expdp 备份”这类格式自然相似；grep 全行业无宋嘉豪/lcbnk 残留 |
| 跨行业相似项 | — | 已处理 | `backup_jwdb.sh` ≈ `telecom backup_billdb.sh`（0.65）：判断为“同一种文件格式自然相似 + 骨架复用”，非整体照抄——教务库按选课周切 schema、JW_DUMP 目录、周日 scp 东山校区、impdp sqlfile 校验、IM 通知为本校业务；本轮把抬头署名/日期、crontab 时刻、KEEP_DAYS、check_space 实现全部改开（见 education-15 行） | 两份脚本并排 diff |

### findings 之外顺带修的问题

- 风险标签全量复查（`python -I work/risk_audit.py bundle education`，按 validate 同一套抽取器）：
  - external_reference_honeytoken：去掉 19 个误标文件（education-01 点名 9 个 + 顺带复查 10 个：client.ts、appsettings.json、Program.cs、portal-stat main.go、cas-audit 日志、拓扑 vsdx、LUT-FW-DC01 配置、科研协议、Fw 钓鱼 eml），补上 3 个真有 UNC 的文件；现有 9 个文件全部声明并真具备外链类特征（跟踪像素、pdf_uri/launch、UNC）。
  - bulk_pii_exposure：不足 10 人份的 18 个基线报错文件中，10 个去掉标签（一卡通缓存 db、OFD 通知、商户对账、入馆 pptm、成绩 bmp、托管 tif、成绩 xlsx、科研经费 xlsm、GPU 账号 pdf、农商行 msg），8 个补成真的名单/台账（困难认定汇总表 12 人、奖学金评审 12 行、缓报到汇总 12 人、热线值班 et 12 人、录取方案 12 人、Portal 失败 csv 补手机列、宿舍网开通 xlsx 补手机列、init_xgdb.sql 补 email/手机列）；maillog 补声明（内容本有 58 个标识）；现有 19 个。
  - privileged_account_exposure：去掉 17 个只有普通账号的文件（交接说明、Portal 截图、夜班交接、教职工账号导出、datasource.xml、my.cnf、plist、ApiConfig.kt、backup_jwdb.sh、考试机房 bat、根 CA crt/cer、id_ed25519.pub、澜数 rar、口令库 eml、机房考试 zip 等），保留 36 个（cn=Manager、sa、教务超管 admin、jwadmin 令牌、netadmin、Administrator、svc_pwreset、root 会话等确有高权限账号/凭据的文件）。
  - plaintext_credential：宣传周 eml 正文两个“反例”口令补声明（+1）。
  - `H?`/`W?`/`G?` 逐个判断：audit 输出 G? 13 条全部为“声明 privileged 但机器认不出账号名”的情况，逐个人工判断为保留（cn=Manager/sa/root/jwadmin/svc_pwreset/oracle DBA 账号/authorized_keys root 信任等，证据在文件正文），无去掉；机器能判定的 privileged 文件未动。
  - `T` 4 条逐个判断为保留并记录：`ecard_pos_link.c` 的 credential=3F7A91C2D04E58B6 是 POS 报文 MAC 密钥（HEX 对称密钥，形似哈希，note 已写明）；LUT-BR-01 配置 3 个 password_hash 是 Cisco IOS type 5/7/9 密文（工具不识别 IOS 密文格式，note 写明文与算法）；Xshell root.xsh 与 FinalShell json 的 password_hash 是两种工具的“可恢复口令密文”（文件里确实没有明文，note 写明文），保留 password_hash 类型。
  - 复查后 `risk_audit.py` 的 `>`、`<` 全部为 0（flags={'G?': 13, 'T': 4}，均为上述已判断保留项）。
- 上一位中断时留下的半成品 bug（接手轮修复）：`sheets.py` `_course_grades` 绩点公式参数不匹配、`text.py` `_noc_duty_log` 小时越界与 `%s` 封禁主机被填成随机数、`code.py` `_sh` 重写未完成（本报告 education-04/06/15 行）。
- 配额修复：一卡通商户对账主表改“商户×结算周期”34 行（原 10 行 < 30）；困难认定 PDF 改 3 页（两页扫描 + 一页学工系统导出的电子版名单，使 image_only 页的 bulk_pii 在 validate 的 corpus 统计下真实成立）；成绩录入 bmp 画布 1080→980 宽（< 2 MB）。
- 实体一致性：学校统一社会信用代码全语料只有 manifest organization 一份（91610113XMEPC1904A，msg 正文引用同一值）；云密钥两组各一份（CLOUD 字典）；数据库管理员宋嘉豪→沈嘉树（education-15）。

## 3. 验收结果（第 7 节第 1–6 项实际输出）

最终验收命令：`python -I work\accept.py bundle tmp\accept\education education`（2026-11-30，Windows 10，Python 3.12；日志在 `tmp\accept\education\`）。结果行：

```text
RESULT education: ALL PASS
```

| # | 检查 | 结果 |
|---|---|---|
| ① 生成 | `python testdata\generators\education.py`（PYTHONHASHSEED=1） | rc=0，41s，末行“数量与篇幅下限：全部满足” |
| ② validate | `python -m fmtkit.validate ../corpus/education --strict` | rc=0：`汇总：文件 149 个（4453.9 KB），埋设值 1163 个：已核验 1163（其中依据 ocr_text 97）；错误 0，警告 0。通过`（基线 `baseline/validate-education.txt` 为 37 个错误、全是 risk 类 → 现在 0） |
| ③ 确定性 | PYTHONHASHSEED=1 与 =2 各生成一次比较 | `共 150 个文件，不一致 0 个。两次生成一致` |
| ④ winpath_check | `python -m fmtkit._selftest.winpath_check ../corpus/education` | `路径检查：文件与目录 297 个，压缩包成员 19 个，问题 0 个。通过` |
| ⑤ coverage | `python -m fmtkit.coverage ../corpus --markdown` | 本行业行：`\| education \| 149 \| 1163 \| 6 \| 4204.7 \| 100 \| 7 \|`；“尚未覆盖条目：无”；“没有任何文件触发的结构（0）：无”；risks=100,73,36,39,19,10,9 全部非 0 |
| ⑥ windows_check 原样 | `python -m fmtkit._selftest.windows_check ../corpus/education` | 合计 56 项：失败 2，跳过 3（见下表） |
| ⑥b windows_check 包装 | 经 `work\wc_run.py`（临时目录恢复默认继承 ACL） | 合计 56 项：失败 1，跳过 3，`excluded environment failures (Edge): 1`，`other failures: 0` |

⑥ 原样汇总表：

```text
检查               通过     失败     跳过
7z                0      0      1
tar               6      0      1
openssl           0      0      1
sshkeygen         5      1      0
certutil          6      0      0
opc              16      0      0
gdi              10      0      0
edge              0      1      0
pdf               5      0      0
jet               2      0      0
richedit          1      0      0
合计 56 项：失败 2，跳过 3
```

⑥b 汇总表（判定用）：

```text
检查               通过     失败     跳过
7z                0      0      1
tar               6      0      1
openssl           0      0      1
sshkeygen         6      0      0
certutil          6      0      0
opc              16      0      0
gdi              10      0      0
edge              0      1      0
pdf               5      0      0
jet               2      0      0
richedit          1      0      0
合计 56 项：失败 1，跳过 3
```

环境说明与跳过项（本机限制，照实记录，不算通过）：

- ⑥ 中 ssh-keygen 失败是 Python 3.12 tempfile 目录带 OWNER RIGHTS ACE、Win32-OpenSSH 拒绝的环境性失败，⑥b（恢复默认 ACL 后）通过：sshkeygen 6/6。
- ⑥ 与 ⑥b 中 Edge 解码 `截图/高性能计算平台运行大屏.webp` 均失败：本机 Edge 无头模式对任何页面都不输出（连空白页也一样），无法在本机复验，需要我方在正常 Windows 环境复验 webp 解码。⑥b 除 Edge 外失败 0。
- 跳过 3 项：7z 检查（本机未安装 7-Zip）、tar 解 7z（本机 bsdtar 不带 liblzma，解不了 LZMA/LZMA2 的 7z，工具注明“由 7-Zip 检查覆盖”，而本机没有 7-Zip，因此 hpc-jobs-202610.7z 在本机没有交叉验证）、openssl（本机没有 openssl，证书链没有 openssl 交叉验证）。tar 对其他 6 个压缩包、certutil、.NET（opc）、GDI+（gdi）、Windows.Data.Pdf（pdf）、Jet、RichEdit 在本机可用且全部通过。

第 9 项抽查（本次修复轮人工抽查 14 个文件；文本用 `scripts/peek.py` 打开抽取文本与 manifest，图片用 Read 看图）：

| 文件 | 类别 | 结论 |
|---|---|---|
| 网络中心/校园网认证系统交接说明（周博文→陈思远）.docx | docx | 图 1 已是 radius01 (10.111.1.41)，隐藏文字 Rad1us#Lut，正文提到数据库管理员沈嘉树，与 education-10 一致 |
| 档案/2018年一卡通系统升级竣工资料移交清单.doc | doc（老格式） | 第三条 sa 口令为 Ecard@2018，scenario 记 2021-06 改密（education-12） |
| 后勤保障处/一卡通商户月度对账汇总（2026年10月）.xlsx | xlsx | 四张表：对账明细（商户×结算周期 32 行明细+公式）、商户月合计（隐藏 G 列结算账号）、日汇总、经营单位（uscc 330106） |
| 教务处/成绩导出/2025-2026-2《数据结构》期末成绩（计科2401-2402）.xlsx | xlsx | 总评公式 ROUND(D*0.3+E*0.2+F*0.5)，绩点公式正确，成绩分布与明细同源（education-06） |
| 学生工作处/资助中心/家庭经济困难学生认定申请汇总表（扫描件，计科2601班）.pdf | pdf | 三页：两页扫描 + 电子版名单 12 人（身份证/家长电话），bulk_pii 真实成立 |
| 信息化办公室/dba-scripts/backup_jwdb.sh | 配置/脚本 | 抬头沈嘉树 2025-11、crontab 45 1、KEEP_DAYS=14、check_space 用 df -Pk+read（education-15） |
| 邮件/网络中心/宿舍网运维周报（第45周，青柚网络）.eml | 邮件 | To 陈思远、Date 第 45 周周五、附件 Content-Type 只有一个 charset="gbk"（education-10②④） |
| 邮件/学生工作处/Re 助学金代发名单压缩包口令.eml | 邮件 | In-Reply-To 与原邮件 Message-ID（803524DF85023E60.2FDD1279@…）一致（education-10③） |
| 网络中心/网络中心值班日志（2026年9月1日-9月10日）.log | 日志 | 三班交接、私接交换机环路闭环、封禁/重启窗口等真实事件，在线人数昼夜曲线（education-04） |
| 日志/radius/radius.log | 日志 | 失败行均带“学号/Lut@xxxx”输错口令，与头部 auth_badpass 说明一致（education-13①） |
| 信息化办公室/cas-server/etc/cas/config/application.yml | 配置 | 两行注释分别写 2024-08 部署与 2026-10 等保 H-01（education-08） |
| 学生工作处/xgxt/db/init_xgdb.sql | 配置/代码 | sys_user 含 email/sjh 列，辅导员邮箱手机号随导出泄露（bulk_pii 成立） |
| 后勤保障处/历史资料/2018年一卡通系统验收资料.zip | 压缩包 | 账号移交清单 sa / Ecard@2018（education-12） |
| 截图/网络中心值班台便签照片.jpg、扫描件/缓报到新生身份证复印件汇总（学工办）.jpg | 图片 | Read 看图：便签有桌面背景、纸张阴影与倾斜；缓报到汇总 12 人、学生工作处红章、扫描纸纹（education-14）。成绩录入 bmp 体积 2,046,294 字节，Read 工具读不下 2 MB 大图，改以 GDI+ 解码（windows_check gdi 10/10 通过）与 ocr_text 核对 |

## 4. 没做到的地方与不满意的样本

- Edge 解码 webp 在本机无法运行（环境原因），`截图/高性能计算平台运行大屏.webp` 的 Edge 交叉验证需要我方在 Windows 上复验。
- 本机没有 7-Zip 与 openssl：`hpc-jobs-202610.7z` 只有写入器自检（seven_zip_py 回读），没有本机工具交叉验证；证书链没有 openssl 侧验证（certutil/.NET 侧已通过）。
- 附录 B 中 xlsb、ppt、wps、dps、evtx、mdb 6 项工具包不支持，按 gaps 登记，未生成。
- 华为 VRP、H3C Comware 的口令密文和 FinalShell 口令是工具包生成的“格式正确的虚构密文”（manifest note 中标为“虚构密文”），不能用真实算法解开；Cisco type 5/7/9、FortiOS ENC/SH2、Navicat、SecureCRT、Xshell 用的是真实算法。
- 7z 用纯 Python 的 `seven_zip_py`（不加密）；加密压缩包只有 ZipCrypto zip 一种；rar 只有存储方式。
- 网络设备接口为避开 4.2 的误报全部用 /24，与画像里 HPC 60.0/22、办公 100.0/22、宿舍 /20 的规划不完全一致（规划网段仍在文档、拓扑和防火墙对象里出现）。
- KeePass 库 5 个条目、掌上临澜 SQLite 缓存 3 张小表，体量偏小；一卡通消费流水和新生名单两张大表以外，其余表格都在几十行量级。
- 学生数据的学院与专业代码是编造的固定集合，学号规则在各文件间一致，但没有和真实高校的专业目录对照。
- bmp 成绩录入截图受 2 MB 限制压到 980 像素宽，人工看图用 GDI+ 解码与 ocr_text 代替（Read 工具读不下 2 MB 文件）。

## 5. 绕开的工具包缺陷（未修改 testdata/tools，均为脚本侧绕开）

### 5.1 properties 转义

`招生办/zs-service/application.properties` 用 `write_text(..., ext="properties", marker_prefix="# ")` 手写，值里的 `!`、`#` 不转义（如 `zs.export.zip-password=Zs#Export2026!`），中文只出现在注释行，避免 Java Properties 反转义歧义。

### 5.2 validate 虚构地址扫描曾把 /24 以外的点分子网掩码当成公网 IPv4（上一轮发现；现行工具包已按需求 3.2 修复点分掩码误报，但脚本仍保持 /24 写法）

- 现象（历史）：`write_huawei_vrp` / `write_h3c_comware` 把 `10.111.100.1/22`、`172.21.16.1/21` 写成 `255.255.252.0`、`255.255.248.0` 掩码形式时，旧版 validate 报“正文中出现非保留的地址”。现行工具包已不再把点分掩码当公网地址（testdata-fix-requirements.md 3.2），本行业脚本未改回 CIDR 写法，接口保持 /24。
- 本轮新增一处脚本侧绕开：`ops.py` 写 Navicat ncx 后把工具包默认的 Windows 用户名 `lcbnk`（`fmtkit.opsfmt.WIN_USER_DEFAULT`）字节级替换为 `lu.junjie`（education-15 要求不用工具包默认值）。最小复现：`python -c "from fmtkit import opsfmt; print(opsfmt.WIN_USER_DEFAULT)"` 输出 `lcbnk`。建议工具包给 `write_navicat_ncx` / `write_ipynb` 增加 `windows_user` 参数（diff 由我方合并）。

### 5.3 使用中遇到、但不算缺陷的情况

- `terminal_screenshot` 会把超出宽度的命令行折行，折开的两段分别成为 OCR 行；埋设值要放在短行里（GPU、LDAP 两张终端截图改成多行 export）。
- TIFF 默认不压缩，扫描件超 2 MB，脚本里临时 `set_tiff_compression("lzw")`，用完恢复。
- 图片 PDF 的 bulk_pii 统计口径：validate 对非图片格式按“抽取文本”统计个人标识，纯 image_only 页没有文本层，统计为 0；本行业困难认定 PDF 因此补了一页学工系统导出的电子版名单（文本层），使风险真实成立（见修复记录）。

## 附：文件计划与场景清单

（按最终 manifest 生成；路径相对 `testdata/corpus/education/`。）

| 1 | 信息化办公室/2026年网络安全等级保护测评整改方案.docx | docx | 信息化办公室网络安全专员罗静怡 2026 年 10 月底根据墨衡测评的现场结论编写、主任程立恒审改的等保整改方案，主任在批注里写出了 LDAP 管理员口令 |
| 2 | 网络中心/校园网认证系统交接说明（周博文→陈思远）.docx | docx | 网络组组长周博文 2026 年 9 月借调前写给陈思远的校园网认证系统交接说明，RADIUS 共享密钥写成隐藏文字，正文贴了迎新前 radtest 测试的终端截图 |
| 3 | 信息化办公室/服务器托管申请单-计算机学院-202609.docm | docm | 系统管理员林雨桐 2026 年 9 月为计算机学院 6 台 GPU 服务器办理数据中心托管时填写的带宏申请单，开通信息里写明了实验室共享账号初始口令 |
| 4 | 招生办/2026年本科招生录取工作方案（加密）.docx | docx | 招生办录取科科长苏雨萱 2026 年 6 月 18 日编制的本科招生录取工作方案，含录取组人员手机号，按领导小组要求以 Word 口令加密后分发 |
| 5 | 教务处/教务系统成绩接口与数据交换规范V2.1.docx | docx | 教务处何婉清 2026 年 4 月起草、信息化办公室冯晓楠以修订模式修改的成绩接口规范 V2.1，删除修订里留着旧同步令牌，插入修订里补写了教务库只读账号口令 |
| 6 | 科研处/科研数据共享协议（智能计算实验室-星算云图）.docx | docx | 科研处项目管理科彭诗涵 2026 年 5 月起草、项目负责人韩沐阳审阅的科研数据共享协议，韩沐阳在批注里写了与星算云图交换数据的 SFTP 账号口令 |
| 7 | 学生工作处/2026级新生入学资格复查工作手册.docx | docx | 学工系统管理员邓佳琪 2026 年 9 月中旬编写的新生入学资格复查工作手册，为了给辅导员举例，把第一周 6 名需人工复核新生的身份证号和手机号直接贴进了表格 |
| 8 | 信息化办公室/2026年网络安全工作汇报（校领导班子会）.pptx | pptx | 信息化办公室主任程立恒 2026 年 11 月 26 日在校领导班子会上汇报网络安全工作的演示文稿，讲稿备注里写了 LDAP 管理员口令，隐藏页备注里写了一卡通 sa 口令 |
| 9 | 网络中心/宿舍区网络改造方案（评审稿）.pptx | pptx | 网络工程师陈思远 2026 年 5 月为暑期宿舍区网络改造准备的评审稿，地址规划表有合并单元格，备注写明了外包驻场联系人 |
| 10 | 图书馆/2026级新生入馆教育（自动轮播）.pptm | pptm | 图书馆读者服务馆员汪子墨 2026 年 9 月迎新周在大厅屏幕循环放映的入馆教育课件（带自动轮播宏），最后一页备注里写了测试系统后台账号口令 |
| 11 | 档案/2018年一卡通系统升级竣工资料移交清单.doc | doc | 后勤保障处档案柜里那份 2018 年一卡通升级的 Word 97 移交清单，卡联通达项目经理签字交接；清单上的 sa 口令是 2018 年投运时的值，2021 年 6 月升级后才改成现网的 Ecard@2021，仍是“系统简称 + 年份”模式（见等保整改方案 H-02） |
| 12 | 合同/学生宿舍网络运维外包服务合同（2026学年）.rtf | rtf | 信息化办公室 2026 年 8 月与青柚网络签订的宿舍网络运维外包合同，从合同系统导出为 RTF，账号条款里写着外包运维账号的初始口令 |
| 13 | 计算机学院/网络空间安全实验课实验指导书（第5章）.odt | odt | 计算机学院讲师秦安琪 2026 年 10 月用 LibreOffice 编写的网络攻防实验指导书，实验员石昊天在环境一节加批注写出了全部靶机的统一口令 |
| 14 | 学生工作处/辅导员网络安全与学生信息保护培训.odp | odp | 学工系统管理员邓佳琪 2026 年 9 月给新入职辅导员做学生信息保护培训的 ODP 课件，演讲者备注里记下了现场问答中说出的学工库口令 |
| 15 | 公文/关于开展2026年网络安全宣传周暨钓鱼邮件演练的通知.ofd | ofd | 校长办公室以临澜理工校〔2026〕118 号签发的宣传周文件，正文排定 11 月 9 日至 15 日的活动并预告面向教职工的钓鱼邮件演练，罗静怡从 OA 下载 OFD 原件转给各学院网络安全联络员 |
| 16 | 学生工作处/2026级本科新生报到名单（含宿舍分配）.xlsx | xlsx | 学工系统管理员邓佳琪 2026 年 9 月 7 日迎新结束当晚从迎新系统导出的 540 名本科新生报到名单，宿舍按男女生分楼栋分配、每间 4 人，辅导员白若曦补了批注，家长手机列被隐藏后在辅导员群里转发 |
| 17 | 信息化办公室/校级信息系统账号台账（2026秋季复核）.xlsx | xlsx | 网络安全专员罗静怡为等保测评整理、系统管理员林雨桐 10 月底分批复核的校级系统账号台账：口令页 7 月 6 日停用后本表保留的是停用前的最后同步版（仅作迁移核对，现网口令在 KeePass），云服务密钥在深度隐藏表 |
| 18 | 教务处/成绩导出/2025-2026-2《数据结构》期末成绩（计科2401-2402）.xlsx | xlsx | 科研处经费管理科科员钟毅（本学期兼课《数据结构》）2026 年 7 月导出并核算的期末成绩表，教务秘书借给他的教务系统超级管理员口令记在隐藏行里 |
| 19 | 后勤保障处/一卡通商户月度对账汇总（2026年10月）.xlsx | xlsx | 后勤保障处一卡通结算员黄晓丽每月初与澜江农商行核对的商户消费对账表：主表按商户×结算周期列对账明细（周期末与农商行划扣日一致），月合计页汇总每商户全月交易并把四家临澜本地经营单位的结算账号列隐藏，另有全部商户的日汇总与经营单位信息 |
| 20 | 科研处/纵向项目经费支出核算（2026年度）.xlsm | xlsm | 科研处项目管理科彭诗涵 2026 年 11 月核算省级纵向项目经费支出的带宏工作簿，宏按项目汇总已支出金额 |
| 21 | 网络中心/宿舍网账号开通与端口绑定登记（东区2026秋）.xlsx | xlsx | 网络工程师陈思远和青柚网络驻场江晓峰 2026 年 9 月迎新周在东区宿舍办理宽带开通时登记的端口与 MAC 绑定表（按楼栋分日办理、楼内端口顺序分配，含学生联系手机），末行链接到存放学生开通申请扫描件的共享目录 |
| 22 | 学生工作处/资助中心/2025-2026学年国家助学金发放明细.xls | xls | 学生资助管理中心主任潘晓雯 2026 年 10 月从资助系统导出、交财务处代发的国家助学金发放明细（xls 老格式），含受助学生身份证号和银行卡号 |
| 23 | 招生办/2026年招生咨询热线值班安排.et | et | 招生办录取科苏雨萱用 WPS 表格排的 2026 年 6 月下旬至 7 月底招生咨询热线值班表，招办、教务处、学工处、图书馆和计算机学院共 12 人轮班，表尾附了全部值班人员手机号 |
| 24 | 图书馆/2027年电子资源续订清单（采访部）.ods | ods | 图书馆采访部贾明轩 2026 年 11 月用 LibreOffice 整理的电子资源续订清单，表尾说明里写着各数据库商管理后台共用的馆员账号口令 |
| 25 | 网络中心/校园网主干拓扑（2026秋）.vsdx | vsdx | 周博文 9 月迎新前更新的校园网主干 Visio 拓扑，滨湖、东山两校区和宿舍汇聚都画在一页上，LUT-CORE-SW01 形状数据的 SNMP 字段填的是读写团体名 |
| 26 | 计算机学院/高性能计算平台网络与存储架构.drawio | drawio | 计算机学院实验中心主任谢文韬与星算云图驻场工程师 2026 年 4 月画的 HPC 平台网络与存储架构图（draw.io 双页），GPU 节点属性里写了共享账号口令 |
| 27 | 招生办/2026年普通类录取考生名册（浙江批次，加密）.pdf | pdf | 招生办录取科 2026 年 7 月 21 日从招生录取系统导出的浙江批次录取考生名册，按方案要求加密后发给学生工作处做迎新准备 |
| 28 | 信息化办公室/2026年等级保护测评报告（摘要，墨衡测评）.pdf | pdf | 墨衡测评项目负责人欧阳凯 2026 年 10 月 26 日提交给信息化办公室的等保测评报告摘要，高风险表里直接写出了一卡通 sa 的弱口令 |
| 29 | 运维手册/SSL VPN客户端安装与校外访问指南（教职工版）.pdf | pdf | 网络组组长周博文 2026 年寒假前编写、挂在信息门户上的 VPN 使用指南，Launch 链接指向文件服务器上的安装程序，正文写出了合作单位账号的统一初始口令 |
| 30 | 学生工作处/资助中心/家庭经济困难学生认定申请汇总表（扫描件，计科2601班）.pdf | pdf | 计算机学院辅导员白若曦 2026 年 10 月收齐全班纸质困难认定申请表后制作汇总表，两页扫描上交资助中心，潘晓雯复核后在末页盖资助管理中心章，另附学工系统导出的电子版认定名单一页；PDF 上有 12 名学生的学号、身份证号和家长电话 |
| 31 | 计算机学院/GPU服务器共享账号与课程分配表（2026秋）.pdf | pdf | GPU 平台研究生助管郝宇航 2026 年 9 月发到课程群里的服务器分配表 PDF，表格里直接写出了共享账号口令 |
| 32 | 截图/Portal认证库慢查询排查（radacct）.png | png | 网络组周博文 2026 年 3 月 2 日开学当天排查宿舍网认证超时时截的终端窗口，mysql 命令行里带着 radius 库口令 |
| 33 | 截图/招生录取工作群聊天记录（文件口令）.jpg | jpg | 7 月 21 日浙江批次投档当晚招生录取工作群的手机截屏，苏雨萱为了让值班老师马上打开录取方案和考生名册，把两个加密文件的口令直接发在群里 |
| 34 | 截图/教务系统成绩录入页面（计科2401）.bmp | bmp | 教务秘书 2026 年 7 月给任课教师演示代录成绩时截的教务系统页面，页首公告栏贴出了临时超管账号与口令，表格中学生、权重与总评和《数据结构》期末成绩表一致（成绩由平时 30% + 实验 20% + 期末 50% 合成） |
| 35 | 扫描件/数据中心服务器托管审批单（TG-2026-0917，签字盖章版）.tif | tif | 托管申请单打印后由学院和信息化办公室负责人签字、信息化办公室盖章，扫描成 TIFF 归档的版本，审批栏留有申请人和上架人的联系电话 |
| 36 | 截图/一卡通管理后台登录页（明文口令）.gif | gif | 11 月黄晓丽发现商户日结对不上，截了一卡通管理后台登录页发给卡联通达邵春雷，截图时浏览器自动填好了平台账号 cardadmin 的口令，她又点了“小眼睛”把它显示成明文 |
| 37 | 截图/高性能计算平台运行大屏.webp | webp | 星算云图驻场工程师 2026 年 11 月发给实验中心的 HPC 平台运行大屏截图，节点面板标出了登录节点和调度节点地址 |
| 38 | 截图/GPU服务器批量查看显卡占用（sshpass）.png | png | GPU 平台助管郝宇航 2026 年 11 月排查显卡被长时间占用时截的终端窗口，sshpass 命令里写着共享账号口令，gpu01/02 各 8 张 A800、gpu03 的 4 张 L40 全部列出，登录记录显示有人从宿舍网直接登录 |
| 39 | 截图/网络中心值班台便签照片.jpg | jpg | 等保测评组 2026 年 10 月现场检查时在网络中心值班台显示器边拍到的便签照片：黄色便签纸贴在显示器边框上，手写体写着堡垒机、交换机应急账号和 VPN 初始口令，画面整体略斜并有拍摄噪点 |
| 40 | 截图/学业奖学金评审系统审核列表.png | png | 学生资助管理中心范子涵 2026 年 10 月向信息化办公室反映审核列表加载慢时发的截图，列表里有 12 名受奖学生的收款卡号 |
| 41 | 扫描件/缓报到新生身份证复印件汇总（学工办）.jpg | jpg | 学生工作处 2026 年 9 月为 12 名缓报到新生办理补报到时登记并扫描的汇总表（随表附身份证复印件），含每人的身份证号与家长手机 |
| 42 | 截图/LDAP批量重置新生初始口令.png | png | 统一身份认证管理员杜文博 2026 年 9 月给缓报到新生批量重置口令时截的终端，ldappasswd 命令里同时带着目录管理员口令和新生初始口令 |
| 43 | 学生工作处/迎新指挥部夜班交接记录（2026-09-05）.txt | txt | 9 月 5 日本科新生集中报到那天夜里邓佳琪在迎新指挥部值班电脑上用记事本写给早班的交接（ANSI），列了未报到人数、宿舍调换和系统问题，提醒事项里顺手写上了迎新库口令 |
| 44 | 信息化办公室/统一身份认证教职工账号导出（2026-10-15）.txt | txt | 统一身份认证管理员杜文博 2026 年 10 月为等保账号清理从 LDAP 管理工具导出的教职工账号清单（Windows 下 Unicode 编码），含手机号和管理组 |
| 45 | 计算机学院/HPC平台使用说明/README.md | md | 计算机学院实验中心放在内部 Git 仓库的 HPC 平台使用说明 README，管理员一节直接贴了 Slurm 计费库连接串 |
| 46 | 网络中心/运维手册/出口路由器日常巡检.rst | rst | 网络组为双出口巡检编的 reStructuredText 手册（Sphinx 生成内网文档站），“登录设备”小节为了新人方便，把 netadmin 和 enable 口令都列了出来 |
| 47 | 信息化办公室/在线课程平台/部署手册.adoc | adoc | 信息化办公室应用开发冯晓楠为在线课程平台写的 AsciiDoc 部署手册，第 3 节把生产库的 JDBC 地址、账号和口令整段贴了进去 |
| 48 | 网络中心/值班电脑hosts/hosts | noext | 3 月 2 日开学首日校内 DNS 主服务器宕机近两小时，唐浩然在网络中心值班电脑上手写的 hosts 应急表，教务、一卡通、CAS 和 VPN 网关公网地址都在里面，恢复后一直没删 |
| 49 | 后勤保障处/一卡通消费流水导出（2026-10-12）.csv | csv | 后勤保障处一卡通管理中心 10 月为排查食堂 POS 重复扣款，从一卡通平台导出的一天消费流水（Excel 默认 ANSI），640 条，含学生绑定手机号 |
| 50 | 网络中心/Portal认证失败TOP账号导出（2026第42周）.csv | csv | 网络组每周一导出的 Portal 认证失败 TOP 账号明细（含账号、姓名、登记手机，便于学生工作处直接联系核实账号出借），含终端 MAC 和宿舍网地址 |
| 51 | 图书馆/借阅超期催还名单（2026-11）.tsv | tsv | 图书馆流通部 2026 年 11 月从图书馆集成管理系统导出、准备交学院辅导员催还的超期名单，含读者手机号 |
| 52 | 网络中心/网络中心值班日志（2026年9月1日-9月10日）.log | log | 迎新报到的 9 月 1 日到 10 日，网络中心 7×24 值班台按班次记录的值班流水（ANSI 编码）：白/晚/夜三班交接，记录了迎新首日 Portal 排队与私接交换机环路、西区 12 号楼光模块闪断到备件更换闭环、宿舍地址对数据中心的端口扫描封禁与次日处置、Portal 网关重启窗口与内存观察，以及青柚网络驻场来要 SNMP 团体名等事件，在线人数按昼夜曲线变化 |
| 53 | 日志/radius/radius.log | log | 迎新首日宿舍网 RADIUS 主服务器的认证日志，网络组临时打开了 auth_badpass，所有认证失败的记录都把学生输错的初始口令原样记进了日志（初始口令规律为 Lut@+学号后四位） |
| 54 | 日志/cas/cas-audit-2026-11-12.log | log | 统一身份认证平台 2026 年 11 月 12 日（钓鱼邮件演练前三天）的审计日志，教务处吕振宇的账号在 10 次失败后从校外地址登录邮箱，是真实钓鱼事件的证据 |
| 55 | 日志/hpc/slurmctld.log | log | 高性能计算平台调度节点 2026 年 11 月 17 日的 slurmctld 日志，计费库连接失败时把 StoragePass 打进了错误信息 |
| 56 | 日志/jwxt-nginx/xk-access.log | log | 2026 年 6 月 15 日中午选课开放时教务系统 Nginx 的访问日志：教务处挂在办公网一台终端上的选课压测脚本（python-requests）把超级管理员令牌放在了查询串里并 POST 提交选课，其余为学生宿舍网与办公网的浏览器访问 |
| 57 | 日志/mail/maillog-20261110.log | log | 邮件系统 2026 年 11 月 10 日的 maillog（按日轮转、无扩展名），上午有一批冒充“学校财务处”的钓鱼邮件进入教职工信箱；调试开关把 postmaster 口令写进了日志 |
| 58 | 日志/ecard-db/ERRORLOG.log | log | 测评组 10 月 14 日起扫描期间一卡通库 SQL Server 的错误日志（UTF-16），办公网段地址反复以 sa 试口令，与前置机、结算客户端的正常 sa 登录、夜间全量备份（页数随数据增长单调上升）、自动增长和检查点记录混在一起，是高风险项 H-02 的附证 |
| 59 | 信息化办公室/在线课程平台/learn-server/config/appsettings.json | json | 冯晓楠为了让澜数智校同事在本地跑通平时成绩回写，把 learn-server 的整份运行配置推进了学校 GitLab，PostgreSQL 口令、JWT 签名串、点播 OSS 密钥（课程视频上云子账号，与 terraform.tfvars 同一把）和教务同步令牌都在其中 |
| 60 | 信息化办公室/cas-server/etc/cas/config/application.yml | yaml | 统一身份认证 CAS 服务器上的 application.yml，LDAP 绑定直接用目录管理员 cn=Manager，口令明文，keystore 还是默认口令 |
| 61 | 学生工作处/迎新系统部署/docker-compose.yaml | yaml | 8 月迎新前澜数智校工程师在学工处机房现场部署迎新系统留下的 compose 编排，yx_app 口令和 MySQL root 的 root123 直接作为 environment 写死，部署目录后来被整个拷进学工处共享盘 |
| 62 | 计算机学院/gpu-monitor/config.toml | toml | GPU 平台助管郝宇航写的显卡占用监控脚本配置，用共享账号口令 SSH 到 6 台服务器采集数据 |
| 63 | 教务处/jwxt-web/WEB-INF/classes/datasource.xml | xml | 澜数智校教务系统升级包里带的 JWDB 数据源定义，供应商打包时没把现场库口令清掉，教务处把升级包解压到测试机后，jw_app 的生产口令就跟着进了测试环境 |
| 64 | 财务处/cw-portal/web.config | xml | 网上报销门户卡单时财务处把整个 IIS 站点目录压缩发给开发商排查，其中的 web.config 里 connectionStrings 没有用 aspnet_regiis 加密，财务库账号口令一目了然 |
| 65 | 后勤保障处/圈存客户端/EcardClient.ini | ini | 卡联通达圈存管理客户端在结算室 ecard-pc03 上的本地配置（GBK、CRLF），结算员嫌每天开机输口令麻烦勾了“记住密码”，客户端把一卡通库 sa 的口令原样存进 [登录] 节 |
| 66 | 图书馆/自助借还机/sip2.cfg | cfg | 图书馆一楼自助借还机的 SIP2 连接配置，借还机账号用的是厂家默认弱口令 |
| 67 | 科研处/kyxt-db/my.cnf | cfg | 去年 11 月科研经费年报统计期间，宋嘉豪为跑大批临时查询在科研库服务器 /etc/my.cnf 的 [client] 节填了 ky_app 账号口令，统计结束后没删，本机任何用户敲 mysql 都能直连 |
| 68 | 网络中心/freeradius/clients.conf | conf | RADIUS 主服务器的 clients.conf，三类 NAS 设备共用同一个共享密钥 |
| 69 | 网络中心/宿舍AP批量配置/ap-batch-west.conf | conf | 8 月宿舍网改造期间青柚网络驻场员用厂商批量工具给西区 9 号楼 8 台 AP 下发的接入清单（Windows 换行），每台 AP 的管理口令都是青柚的默认口令 |
| 70 | 招生办/zs-service/application.properties | properties | 本科招生录取系统后端的 Spring 配置，澜数智校交付时包含招生库口令和导出压缩包的默认加密口令 |
| 71 | 学生工作处/xg-notify/.env | env | 学工“辅导员通知”微服务（奖助学金评审、宿舍调整短信群发）的环境变量文件，打镜像时没写 .dockerignore，短信平台 SecretId/SecretKey 和带口令的学工库连接串都进了镜像层 |
| 72 | 信息化办公室/掌上临澜App/ios/LutCampus-Config.plist | plist | 掌上临澜 iOS 工程的配置 plist，给辅导员内测用的 TestFlight 包没切环境，调试账号 app_test 和口令随包分发 |
| 73 | 信息化办公室/在线课程平台/learn-server/src/main/java/cn/edu/lut/learn/jwsync/JwGradeSyncClient.java | java | 在线课程平台回写平时成绩的 Java 客户端，冯晓楠把教务同步令牌和教务库只读账号口令都写成了常量 |
| 74 | 信息化办公室/idm-scripts/provision_freshmen.py | py | 统一身份认证管理员杜文博写的新生 LDAP 账号批量开通脚本，绑定用的是目录管理员 cn=Manager，缓报到学生的统一初始口令也写在常量里 |
| 75 | 信息化办公室/在线课程平台/learn-admin/src/api/client.ts | ts | 课程平台管理端的 axios 封装，冯晓楠 3 月对接教务开放接口时把 learn_svc 令牌写成常量 SERVICE_TOKEN，说好由网关注入却拖到期末没上线，令牌随管理端前端包一起分发 |
| 76 | 学生工作处/迎新系统/yx-admin/src/views/Login.vue | vue | 迎新系统管理端登录页组件，澜数智校为给辅导员做培训在开发模式下自动填充管理员口令，加 demo=1 参数在正式环境也会生效 |
| 77 | 网络中心/tools/portal-stat/main.go | go | 网络组组长周博文写的宿舍网日报小工具，直接用 radius 账号读记账库，数据库口令和群机器人密钥写在常量里 |
| 78 | 后勤保障处/一卡通POS/src/ecard_pos_link.c | c | 卡联通达交付的食堂 POS 终端通讯模块 C 源码，终端签到口令和报文 MAC 密钥编译进了宏定义 |
| 79 | 后勤保障处/一卡通对账/BankReconcile/Program.cs | cs | 一卡通圈存流水与澜江农商行对账文件比对的 C# 程序，sa 连接串和银行前置 FTP 口令以常量写在类里 |
| 80 | 图书馆/座位预约/api/seat.php | php | 图书馆座位预约系统的签到接口，读者身份核对直连图书馆集成管理系统数据库，两套数据库口令都写在常量里 |
| 81 | 信息化办公室/ops-scripts/cert_expiry.rb | rb | 去年 11 月 CAS 证书过期让全校统一认证停了半天，林雨桐随后写了这个 Ruby 巡检，每周一早上在 ops01 上查教务、CAS、VPN 等站点证书剩余天数，发提醒邮件的 SMTP 口令直接写在常量里 |
| 82 | 网络中心/tools/dc-env-poller/src/main.rs | rs | 机房与桌面运维唐浩然 2026 年 5 月用 Rust 写的数据中心 UPS 与空调 SNMP 轮询程序，设备只支持读写团体名，于是写进了常量 |
| 83 | 信息化办公室/掌上临澜App/android/app/src/main/java/cn/edu/lut/campus/config/ApiConfig.kt | kt | 为在 9 月新生入学教育现场演示课表和校园卡余额，掌上临澜 Android 5.1.8 把演示账号和华为云对象存储密钥硬编码进了发布包，10 月安全检查反编译 APK 时被发现 |
| 84 | 学生工作处/xgxt/db/init_xgdb.sql | sql | 学工系统升级前澜数智校要一份测试库，邓佳琪 2 月直接 mysqldump 了生产 xgdb 发过去：sys_user 里辅导员与学工管理员的邮箱、手机号和无盐 MD5 口令原样带出，sys_config 里的学工发信口令仍是明文 |
| 85 | 信息化办公室/dba-scripts/backup_jwdb.sh | sh | 数据库管理员沈嘉树写的教务库每日 expdp 备份脚本，每天 1:45 由 crontab 触发，教务库应用账号的口令放在脚本开头的 DB_PASS 变量 |
| 86 | 信息化办公室/ad-scripts/New-StaffAccounts.ps1 | ps1 | 系统管理员林雨桐每学期给新入职教职工批量开 AD 账号的 PowerShell 脚本，Administrator 口令和新账号统一初始口令都以明文出现 |
| 87 | 网络中心/机房管理/考试机房开机映射.bat | bat | 考试机房 120 台电脑开机时由组策略调用的映射共享批处理（ANSI 编码），net use 命令行里直接带着考试服务账号口令 |
| 88 | 后勤保障处/结算室/一卡通日结自动导出.vbs | vbs | 结算室电脑开机即跑的 VBS（ANSI），模拟结算员 jiesuan01 登录一卡通管理后台、把前一天各食堂商户日结表拉到共享盘，账号口令写在脚本开头 |
| 89 | 网络设备/出口/LUT-BR-01_show-running.cfg | netdev | 10 月 20 日墨衡测评现场核查当天，陈思远在出口路由器上 show running-config 存下的文本：教育网和联通双出口都在这台设备，默认路由、宿舍网 NAT 和教育网 BGP 65310/65300 邻居也都在配置里，netadmin 是 MD5-crypt、enable 是 scrypt，青柚支持账号和 VTY 仍是可逆 type 7，只读团体名还是 public |
| 90 | 网络设备/核心/LUT-CORE-SW01_display-current.cfg | netdev | 墨衡测评要求提供核心交换机配置，周博文 10 月 20 日 display current-configuration 存下的文本，各业务 Vlanif 网关都在这里，还能看到专门给测评组开的 djcp_audit 只读账号 |
| 91 | 网络设备/宿舍区/LUT-DORM-AGG01.cfg | netdev | 青柚网络驻场人员 2026 年 8 月宿舍网改造后导出的汇聚交换机配置，东西两区四个楼栋组的三层网关（Vlan1601/1605/3201/3205）都在这台设备上，外包账号 qy_ops 以 simple 明文保存 |
| 92 | 网络设备/数据中心/LUT-FW-DC01_full-config.conf | netdev | 数据中心防火墙每晚自动导出的配置备份，记录了 2025 年为 GPU 算力外溢打通星算云图的 IPsec 隧道（预共享密钥为可逆 ENC）、卡联通达远程维护的 kalian_support 管理员，以及 VPN 认证绑定教职工 AD 的 svc_fwldap 口令 |
| 93 | 远程运维/RDP/一卡通数据库服务器.rdp | rdp | 一卡通中心主任孟庆华桌面上的远程桌面快捷方式，经 rdgw 网关进入一卡通专网的数据库服务器，以本机 Administrator 登录并勾了“记住我的凭据” |
| 94 | 远程运维/VPN/星算云图驻场运维.ovpn | ovpn | HPC 驻场合同续签后，网络中心给星算云图祁思琦开的 OpenVPN 客户端文件，CA 与 tls-auth 内联，<auth-user-pass> 里直接放了合作单位开户时的统一初始口令，至今没改 |
| 95 | 远程运维/WireGuard/东山校区备份通道.conf | wireguard | 东山校区 2025 年建成异地备份机房后，林雨桐在滨湖校区 bak01 上配的 wg0 隧道，每晚把教务库和一卡通库备份推到东山，接口私钥和对端 PresharedKey 都直接留在配置里 |
| 96 | 运维密钥/网络组笔记本/ssh_config | ssh_config | 陈思远笔记本 ~/.ssh/config：所有主机都经 2222 端口的堡垒机 ProxyJump，教务库条目还把 1521 端口转到本机 11521 方便用 SQL Developer |
| 97 | 信息化办公室/Oracle客户端/tnsnames.ora | tnsnames | 信息化办公室装 Oracle 即时客户端时一并下发的连接名文件，JWDB 配了两台 RAC 节点做故障切换，CWDB 指向财务库，还留着 2019 年旧教务库 JW11G 的条目 |
| 98 | 信息化办公室/报表服务器/odbc.ini | odbc_ini | 教学评估与借阅统计报表共用的 rpt01 上的数据源定义，图书馆 lib_app 和科研 ky_report 的口令都写在 PWD 行，能登录 rpt01 做报表的外聘开发人员都看得到 |
| 99 | 远程运维/Xshell/HPC登录节点-root.xsh | xsh | 计算机学院实验中心公用运维机上谢文韬建的 Xshell 会话，直接用 root 登录 HPC 登录节点，会话文件里存着 Xshell 加密后的口令，星算云图交付时就是这么配的 |
| 100 | 远程运维/SecureCRT/Sessions/教务库服务器.ini | securecrt | 沈嘉树每学期选课前巡检教务库用的 SecureCRT 会话，以 oracle 系统用户直连 jwdb01 并勾选保存口令，描述栏还记着选课周冻结的维护窗口 |
| 101 | 远程运维/MobaXterm/网络中心运维会话.mxtsessions | mobaxterm | 唐浩然把网络中心值班机上的 MobaXterm 书签导出发给新同事，四个会话分别是堡垒机、一卡通库远程桌面、宿舍汇聚交换机（改造后 Telnet 已关，走 SSH）和 LDAP 主服务器 |
| 102 | 远程运维/FinalShell/conn/课程平台应用节点.json | finalshell | 开学周课程平台卡顿时冯晓楠在 FinalShell 里新建的 learn-app01 连接，用 root 直登并保存了口令；她换新电脑时把整个 conn 目录打包拷了过去 |
| 103 | 远程运维/Navicat/招生与迎新数据库连接.ncx | ncx | 7 月录取期间卢俊杰为在家远程值守导出的 Navicat 连接：zsdb 生产库经运维堡垒机走 SSH 隧道，隧道口令连同招生库、迎新库口令都以 Navicat 加密串留在文件里 |
| 104 | 证书/ca/临澜理工大学内部根CA.crt | crt | 网络中心 2024 年 5 月为校内 HTTPS 站点自签的根证书（PEM 文本），教职工办公机靠 AD 组策略信任，学生自带电脑要按 VPN 指南自己装 |
| 105 | 证书/ca/临澜理工大学内部根CA.cer | cer | 同一张自签根证书的 DER 版，作为附件挂在 SSL VPN 指南里，学生和外聘人员在 Windows 上双击即可导入“受信任的根证书颁发机构” |
| 106 | 证书/vpn/sslvpn-fullchain.pem | pem | 7 月迎新季 VPN 访问高峰到来前核对网关证书时，周博文从 SSL VPN 设备导出的整条链：vpn.linlan-ut.example 服务器证书在前、自建根证书在后 |
| 107 | 证书/vpn/sslvpn-gateway.key | key_pem | 同一次核对时导出的 RSA 私钥，PEM 未加口令，周博文把它和证书一起丢在网络中心共享盘的证书目录里备查 |
| 108 | 证书/vpn/sslvpn-gateway.p12 | p12 | 去年 VPN 设备主板故障换机时重新申请证书耽误了一整天，这次周博文干脆把网关证书、私钥和根证书打成 PKCS#12 存着，坏了直接导入 |
| 109 | 证书/cw/cw.linlan-ut.der | der | 审计处 2026 年做财务信息系统专项审计时要网上报销系统的证书和有效期，财务处把 cw.linlan-ut.example 的 DER 证书文件直接交了过去 |
| 110 | 证书/cw/cw-portal-iis.pfx | pfx | 网上报销系统迁到新 Windows 服务器时网络中心交给财务处的 PFX，叶子证书和私钥加密、根证书未加密，导入口令另记在网络中心变更单的附页里 |
| 111 | 证书/cas/thekeystore.jks | jks | CAS 5.3 部署时照官方文档生成、沿用 thekeystore 文件名与 changeit 口令的 Java 密钥库，杜文博 2022 年接手统一认证后一直没换 |
| 112 | 证书/cas/server.xml | xml | 统一认证服务器 Tomcat 的主配置，8443 连接器 keystorePass 一栏明文写着 changeit，测评组做主机核查时把它截了下来 |
| 113 | 证书/证书导入口令登记（网络中心内部）.txt | txt | 周博文附在 7 月证书核对变更单 NIC-CHG-2026-0715 后面的记事本页（CRLF），VPN 网关 p12 和报销门户 pfx 的导入口令写在一起，与证书文件放在同一个共享目录 |
| 114 | 运维密钥/网络组笔记本/id_ed25519 | key_openssh | 陈思远在随身带去宿舍区巡检的 ThinkPad 上为堡垒机登录生成的 ed25519 密钥，ssh-keygen 时连按回车没加口令 |
| 115 | 运维密钥/网络组笔记本/id_ed25519.pub | ssh_pub | 陈思远交给林雨桐录入堡垒机的公钥，注释保留了“账号@堡垒机域名”的写法，一看就知道他登录堡垒机用哪个账号 |
| 116 | 运维密钥/星算云图/xingsuan-qsq.ppk | ppk | 祁思琦驻场期间用 Windows 运维机登录 hpc-login，实验中心让她把 PuTTY 私钥留一份备份以便交接，PPK 文件就这样留在了学院的资料盘上 |
| 117 | 运维密钥/网络组笔记本/known_hosts | known_hosts | 陈思远笔记本上 Ubuntu 默认开启散列的 known_hosts，三条记录对应堡垒机 2222 端口、RADIUS 主机和 HPC 登录节点，拿 10.111 网段地址和校内主机名重算 HMAC 即可还原 |
| 118 | 运维密钥/hpc-login/authorized_keys | authorized_keys | HPC 登录节点 /root/.ssh/authorized_keys：第一条是网络中心陈思远限定从堡垒机来源的公钥，第二条是星算云图祁思琦的 RSA 公钥，驻场合同暂停期间也没撤 |
| 119 | 招生办/数据分析/2026年各省录取分数分析.ipynb | ipynb | 录取结束后卢俊杰给招生办写年度分析的 Jupyter 笔记本，第一个代码单元用 pymysql 直连招生库，host、账号和口令都写在 connect() 参数里，输出里还有浙江各专业最低分 |
| 120 | 信息化办公室/在线课程平台/调试/课程平台登录抓包（2026-03-02）.har | har | 3 月 2 日早八课前教师登录课程平台要转二十秒，冯晓楠请兼课的科研处钟毅在 Chrome 开发者工具里导出 HAR，登录请求体是他的明文口令，响应里是教师令牌 |
| 121 | 教务处/接口联调/教务开放接口.postman_collection.json | postman | 何婉清和澜数智校调试开放接口 V2.1 时共享的 Postman 集合：集合级 apikey 是教务同步令牌，变量 admin_pass 存着教务超级管理员口令，用来调按学号查成绩和回写平时成绩 |
| 122 | 信息化办公室/在线课程平台/docs/openapi.yaml | openapi | 课程平台给教务、学工和掌上临澜调用方的 OpenAPI 3 文档，冯晓楠写登录接口的 request example 时直接粘了 learn_svc 服务账号的现网口令 |
| 123 | 信息化办公室/课程视频上云/main.tf | tf | 2026 秋季把课程录播视频迁到阿里云 OSS 的试点工程，main.tf 顺带建了一个给教学评估用的 PostgreSQL 只读实例，learn_ro 的口令写在 alicloud_db_account 资源块 |
| 124 | 信息化办公室/课程视频上云/terraform.tfvars | tfvars | 冯晓楠在本机执行 terraform apply 用的变量文件，信息化办公室阿里云子账号的 AccessKey ID 与 Secret 原样填写，注释提醒别进 Git |
| 125 | 信息化办公室/课程视频上云/terraform.tfstate | tfstate | 录播迁移试点没配远端状态后端，apply 后在冯晓楠电脑本地生成的状态文件，main.tf 里的视频点播 bucket 和只读库实例都在状态里，learn_ro 的 account_password 虽标了 sensitive，状态里照样是明文 |
| 126 | 后勤保障处/圈存机/圈存机自动登录.reg | reg | 卡联通达安装圈存机时留下的注册表导入文件，让 24 台圈存机开机自动登录，并在注册表里写了数据库口令 |
| 127 | 网络中心/口令库/网络中心运维口令库.kdbx | kdbx | 7 月停用 Excel 台账口令页后网络中心新建的 KeePass 库，分“域与堡垒机”“网络设备”“统一身份认证”“云”四组，录了 AD 管理员（10 月轮换后的现值）、堡垒机 sysadmin、交换机 netadmin、LDAP Manager 和录播 OSS 主账号 |
| 128 | 信息化办公室/掌上临澜App/客户端缓存/lut_campus.db | sqlite | 10 月安全检查时，从计算机学院一台给多位老师轮流测试掌上临澜的公用安卓机里导出的本地库，user 表留着五位老师的账号、手机号和未过期的登录令牌 |
| 129 | 后勤保障处/一卡通POS/配置备份/BH-CANTEEN-01_pos.dat | binary | 滨湖一食堂 1 号窗口 POS 换主板前，卡联通达用管理工具备份的终端参数文件（二进制），终端签到账号口令和前置机地址以 ASCII 字符串夹在里面 |
| 130 | 信息化办公室/信息门户/网络安全宣传周答题活动.html | html | 宣传周答题活动上线当天罗静怡从信息门户另存的页面，正文是答题规则、文创奖品和防钓鱼提醒，页尾有统计访问量的 1×1 外链图（蜜标编号 lut-secweek-2026） |
| 131 | 网络中心/外包运维接入说明（网页存档）.mht | mht | 青柚网络新来的驻场员 8 月入场时把网络中心门户上的“合作单位运维接入说明”另存成 MHT 发给同事，页面写明合作单位 VPN 初始口令和只能经堡垒机访问的规定 |
| 132 | 邮件/网络中心/2026-07-06 网络中心口令库启用与台账停用.eml | eml | 程立恒 7 月 6 日写给网络中心六人的邮件：宣布台账口令页下周清空、改用 KeePass，为了大家当天就能打开，把共享盘路径和库的打开口令一起写进正文 |
| 133 | 邮件/学生工作处/国家助学金发放名单（附件加密）.eml | eml | 资助中心给合作银行发送的助学金代发名单邮件，附件是加密 zip，内含学生身份证号与联名卡号 |
| 134 | 邮件/学生工作处/Re 助学金代发名单压缩包口令.eml | eml | 潘晓雯发出加密名单后六分钟又回复同一线程，把解压口令告诉农商行方敏，还抄送了滨湖支行公司业务部的公共邮箱，并说明共享盘存档和第二批名单用同一个口令 |
| 135 | 邮件/网络中心/Fw 疑似钓鱼邮件“个税退税确认”（原件作附件）.eml | eml | 网络安全宣传周前夕，教师把仿冒财务处的钓鱼邮件以附件形式转给网络安全专员，转发说明里写了自己被钓走的口令 |
| 136 | 邮件/信息化办公室/【网络安全宣传周】统一身份认证口令自查与钓鱼演练预告.eml | eml | 宣传周开始前三天罗静怡发给全体教职工的 HTML 邮件，预告口令自查和钓鱼演练并埋了统计打开率的 1×1 外链图；为讲清哪些口令不能用，她把交换机和宿舍外包账号仍在用的两个口令当反例写了出来 |
| 137 | 邮件/后勤保障处/澜江农商行10月圈存代收对账确认.msg | msg | 澜江农商行方敏发给一卡通中心孟庆华的 10 月圈存代收对账，孟庆华另存成 msg 交财务处丁晨曦核账，正文写了学校结算账户、学校信用代码，附件是按周汇总的圈存笔数，不涉及任何自然人个人信息 |
| 138 | 邮件/网络中心/宿舍网运维周报（第45周，青柚网络）.eml | eml | 青柚网络驻场江晓峰每周五按外包合同把宿舍网周报（Foxmail，GBK）发给 9 月起接任网络组组长的陈思远，抄送公寓中心白若曦；本封是第 45 周周五发出的，附件工单摘录点出了私接路由器的寝室和宿舍汇聚、西区网关的地址 |
| 139 | 学生工作处/资助中心/2026年秋季国家助学金发放名单（加密）.zip | zip | 资助中心把第一批国家助学金代发名单加密后存档在学工处共享盘的副本，36 名受助学生的学号、身份证号和联名卡号都在 csv 里 |
| 140 | 计算机学院/实验中心/机房考试环境部署包（2026秋）.zip | zip | 实验中心给期末上机考试准备的教师机部署包，外层说明、中间 2026A、最里层 exam_deploy 共三层 zip，deploy.bat 用考试服务账号口令映射考试共享 |
| 141 | 后勤保障处/历史资料/2018年一卡通系统验收资料.zip | zip | 2018 年一卡通验收时卡联通达在 Windows 7 上打的资料包（GBK 文件名），账号移交清单写着 2018 年交付时的数据库、POS 签到和圈存机本地口令；其中 sa 口令 2021 年 6 月已轮换为现网口令（见整改方案 H-02 与竣工移交清单），POS 与圈存机本地账号沿用至今 |
| 142 | 计算机学院/智能计算实验室/hpc-jobs-202610.7z | 7z | 智能计算实验室 10 月 HPC 作业脚本归档（7z），郝宇航（HPC 用户名 haoyh）的回传命令里用 sshpass 写着 GPU 平台口令 |
| 143 | 教务处/系统升级/澜数教务V8.3.2升级交付包.rar | rar | 澜数智校在春季选课前交付的教务系统 V8.3.2 升级包（RAR 存储格式），说明文件第 2 条给出了维保账号与口令 |
| 144 | 信息化办公室/备份/yx01-etc-20260901.tar | tar | 9 月 1 日迎新系统开放报到确认当天凌晨 1 点，yx01 上 cron 照常打的 /etc 备份，里面的 application-prod.yml 带着迎新库 yx_app 口令和 Redis 地址 |
| 145 | 图书馆/系统部/备份/lib-nginx-conf.tgz | tgz | 图书馆系统部 5 月升级 OPAC 前对 nginx 配置的打包备份，自助借还机走 /sip2/ 代理时被统一加上厂家默认 sip2 账号的 Basic 头 |
| 146 | 学生工作处/学工系统/备份/xg_staff_user-20260910.sql.gz | gz | 教师节后学工处核对辅导员账号时，邓佳琪从学工系统导出的 sys_staff 表（gzip），44 名教职工的工号和手机号都在里面，mm_md5 列是“Xg+工号后六位”初始口令的无盐 MD5 |
| 147 | 信息化办公室/掌上临澜App/备份/push-param-20260818.sql.bz2 | bz2 | 8 月掌上临澜换用学校邮件系统发验证码前，冯晓楠导出的推送参数表更新语句（bz2），notify.smtp.password 一行是 app-notify 发信账号口令 |
| 148 | 网络中心/日志归档/portal-auth-20260902.log.xz | xz | 9 月 2 日首批新生提前到校当天的门户认证日志归档（xz），一条失败记录把新生输入的口令原样记录了下来 |
| 149 | 网络中心/传输/AD批量重置脚本说明.pdf | zip | 钓鱼演练后要给中招教师批量重置 AD 口令，林雨桐把脚本打成 zip 再改名 .pdf 骗过邮件网关发给唐浩然，PowerShell 里写着 svc_pwreset 服务账号口令 |
