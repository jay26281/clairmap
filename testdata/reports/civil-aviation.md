# civil-aviation（民航）测试语料报告（修复轮）

生成脚本由三部分组成：
- `testdata/generators/civil-aviation.py`：单位画像与入口；
- `testdata/generators/civil-aviation/`：业务模块目录，含 office、sheets、pdfimg、text、code、ops、mailarc 七个模块和 `_util.py`；
- 共享工具 `testdata/generators/_lib/`，未改动。

模块目录名带连字符，不能直接 `import`。入口脚本里的 `_load_pkg()` 用 `importlib.util.spec_from_file_location` 把 `civil-aviation/__init__.py` 以包名 `civil_aviation` 载入并登记到 `sys.modules`，七个模块再以 `civil_aviation.<模块>` 逐个载入，模块间用相对导入。

全部内容虚构。单位、人员、厂商、机场、航点、机号、系统名均为编造；航空公司二字/三字代码与机型名（NX320、WX350）也是虚构的。域名只用 `*.example`，公网地址只用 192.0.2.0/24、198.51.100.0/24、203.0.113.0/24，云密钥只用 EXAMPLE 形式的虚构值。生成按固定种子进行，PYTHONHASHSEED 不同时输出逐字节一致。

本轮在 duet 轮底稿基础上按 `review/findings/civil-aviation.json` 的 24 条 finding 逐条修复，并按需求 §3.1/§6 第 6 条对全部 147 个文件重做了风险标签复查。与底稿相比：文件数不变（147），埋设值 984 → 1074（扩展名单类文件与新增标注所致），validate 错误 29（基线全部为 risk 类）→ 0。

## 1. 修复记录

### 1.1 findings 逐条处理

| id | severity | 处理 | 改了什么（脚本文件与函数） | 怎么验证的 |
|---|---|---|---|---|
| civil-aviation-01 | blocker | 已修 | `civil-aviation/mailarc.py` 7z 段：decoder 日志首行写明译码服务主机 qar-dec01，planted host 由 B-Q302（机号）改为 qar-dec01，另加 ip 10.101.40.30 | peek 7z 看到首行 host；validate 0 错误 |
| civil-aviation-02 | major | 已修 | `civil-aviation/office.py` `_q3_inspection()`：按民航行业检查重写——局方年度检查通知依据（虚构文号）、采集窗口避开航班波次（离港凌晨 01:30—04:30、订座昼间低峰、运控随值守、机务机库夜班）、按离港/订座/运控/机务与 QAR/机场接入/VPN 分系统的覆盖范围表、严重问题与等保高风险项及局方监察整改台账挂钩、复查改为账号责任人现场登录演示；与 energy/media 同构句全部去除，埋设 host/ip/account/person 保持在对应位置 | peek 全文，五节结构与句式不再对应 energy；validate 0 错误 |
| civil-aviation-03 | major | 已修 | `office.py` `_dcs_handover()`：改为值机链路视角（订座→托管主机→前置机→CUPPS/自助机），新增运行节奏、02:30 对账、dcs-msgconv 服务账号说明、T1 应急柜台人工值机预案；与 energy 相同的固定句式全部换写；隐藏口令、截图、签字栏埋设值保持 | peek 全文比对 energy 不再同构；validate 0 错误 |
| civil-aviation-04 | major | 已修 | `civil-aviation/sheets.py` `_account_ledger()`：表头改 8 列（业务系统/主机/地址/责任部门/系统管理员/厂家/最近复核），新增备份运控席、地服共管路由器、航显控制机、值机终端分批、自助机分组等航司特有条目，新增“值机终端复核”分批复核页；批注改为航司场景句；`civil-aviation.py` 画像 PW["ad"] 改为 `Qy-AD#Vn7kR2m`（不带年份），与 pptx“去年 11 月换过一次”口径一致 | peek 台账；便签截图（Read 看图）显示新域口令；validate 0 错误 |
| civil-aviation-05 | major | 已修 | 割接统一为 lzy-dcsfe00(10.101.50.10)→lzy-dcsfe01(10.101.50.11)：`text.py` `_cutover_checklist_md()` 表格改旧/新机、窗口改为 9/14 23:30—9/15 05:00（与路由器配置 9/14 23:40 ACL 变更一致）；`ops.py` tnsnames DCSFE failover 第二地址 50.12→50.10（注明保留 7 天回退）；ssh_config/xsh/known_hosts 的“旧前置机”措辞改为现网口径 | 全库 grep 无 dcsfe02/50.12 残留；validate 0 错误 |
| civil-aviation-06 | major | 已修 | `sheets.py` `_charter_pax()`：QY8701/8702 为研学团（约 84% 学生 9—14 岁 + 带队老师），QY8705/8706 为旅行社包机；UMNR 仅 3 名（含邱东峰 10 岁，证件号/座位 03A/送机人电话与扫描件一致），轮椅 4、视障 1、素食 12；批注挂到邱东峰行；按航班统计页加“18 岁以下/特殊服务”列 | peek 名单与统计页；manifest planted 含邱东峰三处 |
| civil-aviation-07 | major | 已修 | `text.py` `_avpn_log()`：yiwei-zwl 全天 8 次登录、全部来自机库出口 198.51.100.76、隧道地址固定 10.101.200.15，首次登录 07:20（与审批单一致），每 30 分钟一条计费更新；夜间只有值班运维 huoming；爆破 38 次集中在 13:05—13:58 后封禁；21:48:12 DEBUG radius 口令行保留 | peek 日志；与审批单 41 次（全周期）口径在 scenario 中说明 |
| civil-aviation-08 | minor | 已修 | `text.py` `_occ_duty_log()` 重写：7/18 完整时间线（15:40 流控→15:42 地面停止→三批取消至 37 班→QY1215/B-Q312 备降汀州 19:30→20:10 恢复→21:10 合并→22:35 ACARS 积压 1240→23:30 全天统计→23:50 排班锁死→次日 02:15 告警），与交接记录/看板截图一致；常规日约 21 行/天（总量 >200 行）；`_acars_gw_log()` 积压从 15:43 开始、22:36 云程远程重启后回落排空 | peek 两个日志；日志 ≥200 行由 quota 检查保证 |
| civil-aviation-09 | minor | 已修 | `mailarc.py` 7z 段：译码日志按 21 天 × 每天多次落地生成，帧数随机，含丢帧告警与重试，时间戳升序；7 日 03:40 sa 口令行保留 | peek 7z 内容 |
| civil-aviation-10 | minor | 已修 | `mailarc.py` xz 段：登录记录按递增时间戳生成后排序写入；planted where 用真实行号（含第 1 行测试标记的计数） | peek xz 内容；行号与文件一致 |
| civil-aviation-11 | minor | 已修 | `office.py` `_infosec_pptx()`：态势看板传入 `dt=2025-12-31 23:47:10`（不再用工具包默认 2024-05-20），覆盖率 97→89，与季度报告“二季度 88%→三季度 97%”时间线一致；ocr_text 随 meta 自动更新 | manifest ocr_text 含 2025-12-31 时间串 |
| civil-aviation-12 | minor | 已修 | `ops.py` 新增 `_root_ca()`（与证书目录同一把内部根 CA），`write_ovpn` 传真实 CA PEM、`cert=False/key=False`（auth-user-pass 认证），不再有假 PEM 块；planted 增加 certificate（CA CN） | peek ovpn：`<ca>` 为真实证书；无 `-----BEGIN PRIVATE KEY-----` 假块 |
| civil-aviation-13 | minor | 已修 | `sheets.py` `_season_schedule()`：往返航班号奇偶成对、块时间按航线距离 85—205 分钟、WX350 只投北溟/寒山且每天有班、座位数与机型一致（NX320=174，WX350=280） | peek 计划表 |
| civil-aviation-14 | minor | 已修 | `sheets.py` `_workcard_detail()`：46 张工卡按 ATA 章节配真实工作（孔探对发动机、润滑做起落架/舱门等）、编号 QY-C2-0306-0101..0146 连续（⊂全包 212 张例行卡）；NRC 统一为 NRC-B306-C2-XXXX（与审批单 0047、扫描件 0052 同规则且 <63）；可见提示行改为自然的“补录记录已核对”说明 | peek 工卡表；manifest planted 不变 |
| civil-aviation-15 | minor | 已修 | `office.py` `_vpn_approval()`：文档属性 created=7/28、modified=10/9、revision=4；新增“补记说明”段（8 月记录归档前补记、10 月 9 日随检查报告归档）；“已列入第三季度安全检查整改项（2026-10-09 检查报告第四节）”；文件名 202608 保留（8 月批次含义） | peek docm 属性与正文 |
| civil-aviation-16 | minor | 已修 | `pdfimg.py` `_contractor_vpn_list()`：清单标题有效期 2026-10-31 → **2026-09-30**，与延期邮件“原定 9 月 30 日到期”一致；ovpn 注释“10 月底到期”对应延期后状态 | peek PDF 标题；与 eml 内层信对照 |
| civil-aviation-17 | minor | 已修 | `ops.py` 证书导入口令登记 txt：日期 2026-09-10 → **2026-09-16（割接当晚核对过）**；接手会话再把 scenario 措辞由“割接次日”改为“割接收尾复核时”（割接窗 9/14 23:30—9/15 05:00，9/16 非次日） | peek txt 首行与 manifest scenario |
| civil-aviation-18 | minor | 已修 | `sheets.py` `_pilot_hours_xlsm()`：各列按机型/等级独立随机（不再互为固定倍数），工号 QY+6 位（前 4 人用画像工号），新增证件号/手机号列使 bulk_pii_exposure 成立；宏同步改为按第 5/7 列判断 | peek xlsm；bulk_pii 由 validate 通过 |
| civil-aviation-19 | minor | 已修 | 内容补足 8 件、改标 5 件：C检工作包 docx/延误预案 odt/口令整治 ofd/动员会 pptm 联系人扩到 12 人；机坪平板缓存 sqlite 的 user 表扩为 12 名班组值守人员（手机+令牌）；延误行李 png 9→11 行；机坪登记 jpg 4→8 人；VPN 开通清单 4→6 账号并加邮箱列与备份手机；飞行员小时 xlsm 加证件号/手机号列（见 ca-18）；结算 msg、付款台账 xls、签派排班 et、UMNR tif、航材合同 pdf 改标（内容天然只涉及少数人） | validate bulk_pii 类错误 14→0；risk_audit `<` 0 |
| civil-aviation-20 | minor | 已修 | `mailarc.py` 宣传周 eml HTML 重写：按飞行/客舱/运控/地服/机关分岗位写自查入口，附退改签诈骗三条识别要点与弱口令通报；不再沿用 energy 的“请全体员工于 X 月 X 日前登录…完成自查”句式；canary 外链像素保留 | peek HTML |
| civil-aviation-21 | minor | 已修 | `office.py` `_dispatcher_odp()`：改为签派专项（资产分级、放行单/舱单保管、NOTAM 与 ACARS 保密、两个内部案例、席位安全五条、机考 90 分+跟班见习），页数与版式与 manufacturing 区分；Wi-Fi 口令备注保留 | peek odp |
| civil-aviation-22 | minor | 已修 | `text.py` `_configs()` my.cnf：补 `[client]` 段头（host/user/password 在段下），planted where 改 client.password；scenario 与文件账号统一为 ffp_admin | peek my.cnf |
| civil-aviation-23 | minor | 已修 | `mailarc.py` 三个压缩包成员补足：补丁包 install.bat 扩为挂盘/停客户端/静默安装/固件升级/7.3.9 回退分支，加补丁清单与配置模板；2018 竣工资料 zip 扩为 4 个成员（账号清单/服务器清单/验收意见摘录/培训签到统计）；加固 zip 的 Invoke-OccHarden.ps1 扩为 60+ 行真实加固逻辑 + hosts.txt + 加固说明.txt；埋设口令全部保留 | peek 三个压缩包成员 |
| civil-aviation-24 | minor | 已修 | `mailarc.py` 周报 eml：附件 Content-Type 不再重复 charset（content_type 去掉 charset 参数，改用附件 dict 的 charset 键）；正文扩为运控周报常规内容（执行航班、正常率、延误原因分类、重点事件、待办）；附件摘录扩为 9 行 | peek eml 原始头只有一个 charset 参数 |

无“不改”的 finding：24 条全部已修。

### 1.2 findings 之外顺带修复的问题

- 跨文件一致性与文案：ssh_config 注释、xsh/known_hosts scenario 去掉“旧前置机”表述（dcsfe01 为现网机）；acars 日志、周报附件、看板截图、交接记录四处的 7/18 事件口径统一（取消 37/备降 6/积压 1240）。
- 生成期修正：`_charter_pax` 旅客年龄/特殊服务回填逻辑、`_season_schedule` 往返配对逻辑重写；日志类文件行数补足到 ≥200（occ duty、avpn、acars）。
- `civil-aviation/office.py` 态势看板、`ops.py` ovpn 内联证书等见上表。

### 1.3 路径变化

- 旧路径 `机务工程/B-Q306 C检非例行工卡NRC-0417（扫描件）.pdf` → 新路径 `机务工程/B-Q306 C检非例行工卡NRC-B306-C2-0052（扫描件）.pdf`（finding-14 编号统一；内容为扫描件，格式与特征不变）。
- 其余 146 个文件路径未变。

### 1.4 跨行业相似项处理（`review/cross-industry-evidence.json`）

| 条目 | 判断 | 处理 |
|---|---|---|
| 安全监察/2026年第三季度信息系统安全检查报告.docx ≈ energy 基线检查报告（shared 两条同源） | 照抄换名 | 按 §1.1 civil-aviation-02 重写：章节、句式、表格列、数字全部另起，靠民航业务内容过 1500 字；与 energy 逐句对应的 5 类句子（口令复查只核对是否更换/不拍照、借阅需部长批准、抽查比例不低于 30%、USB 与防病毒对比句、“基线采集脚本…作为附件”）全部去除或改为航司场景 |
| 信息技术部/离港订座机务等系统管理账号台账.xlsx ≈ media 账号台账（similar 0.65） | 照抄换名 | 按 §1.1 civil-aviation-04 重写：表头列数、行内容、批注、新增工作表均与 media 不同；隐藏表/深度隐藏表/批注/云密钥结构保留（这是 finding 要求保留的埋设位置）；AWS 示例密钥行为 README 规定的固定示例值，属同一工具包约定，保留 |
| 自助值机/kiosk-maint/kmaint.c ≈ energy/远动/rtu-tools/rtu_cfg.c（similar 0.67） | 同格式自然相似 | 两边对比：共享的只有 C 语言套接字样板代码与“维护账号/口令宏定义”这一惯用写法，业务逻辑（CUSS 终端维护 vs RTU 配置）完全不同，宏名 MAINT_USER/MAINT_PASS 为常见命名。不改，报告中记录判断 |
| 离港系统/值机柜台终端/柜台终端自动登录.reg ≈ energy DCS 工程师站自动登录.reg（similar 0.67） | 同格式自然相似 | Winlogon 自动登录的固定键值（AutoAdminLogon/DefaultUserName/DefaultPassword/DefaultDomainName）是 Windows 注册表的固定格式，两边业务（值机柜台 ckiop vs DCS 工程师站）不同。不改，报告中记录判断 |

### 1.5 风险标签复查（全部 147 个文件）

做法：`python -I work/risk_audit.py bundle civil-aviation`，按 validate 同一套抽取器逐文件核对。两轮结果：

- 第一轮：`>`（声明但内容不支持）0 个；`<`（内容够格但未标）4 个；`G?`（机器判不了）32 个；`T`（埋设值类型形状）4 处。
- `<` 的 4 个已补标：等保测评摘要 pdf、宣传周 eml 补 `plaintext_credential`；New-PilotAccounts.ps1、2026Q3 补丁包 zip 补 `external_reference_honeytoken`（补丁包同时补声明 `unc_path`）。
- 第二轮（接手前会话，当前脚本）：`>` 0、`<` 0、`G?` 21、`T` 4。
- 第三轮（接手后会话复核，最终脚本重新生成后）：`>` 0、`<` 0、`G?` 21 个文件全部判定保留（均为 dcsadmin/mro_app/pss_app/qaradmin/kioskmaint/yunheng_ws/netops/svc_harden 等生产库、维护与设备特权账号，或 kdbx 主口令、AD 导出含 Domain Admins 成员行）；`T` 4 个文件 6 条判定保留（main.go 的 32 位十六进制值班群机器人令牌、Cisco type 7 密文 3 条、Xshell V2 与 FinalShell 工具密文各 1 条——均为工具密文格式或业务上的令牌，非标注错误）。

`G?` 逐个判定（21 个保留 + 12 个去掉，全部记录）：

- **去掉 `privileged_account_exposure` 12 个**：航材采购合同（加密）pdf（hy_supplier 只是供应商查询账号）、运控看板 webp（只出现值守账号名，无口令）、机场 VPN 登录审计 csv（普通外委接入账号）、CkiClient.ini / 柜台终端自动登录.reg / autologin.vbs（ckiop 为受限自动登录的柜台共用账号）、iOS 配置 plist（QA 测试会员）、常旅客 seed sql（运营/审计账号散列，非管理员）、startup.bat（svc_occshare 为文件共享服务账号）、内部根 CA .crt/.cer（只暴露 pki 邮箱，无凭据）、运维口令库 kdbx（加密容器按约定不算，口令在他文件出现标 password_reuse）。
- **保留 `privileged_account_exposure` 21 个**：mro_app/qaradmin（sysadmin）/pss_app/bag_admin/crew_admin/soc_admin 等生产库应用与管理员账号及其口令、离港前置机 root 会话（xsh）、行李查询 root（FinalShell）、dcsadmin 前置库 DBA、路由器 netops+enable 特权口令、svc_harden/yunheng_ws 本地管理员级维护账号、AD 域管理员组导出（txt）、堡垒机管理员公钥（配合同目录私钥）、oracle 属主 authorized_keys、ACARS 网关维护账号（drawio/SecureCRT）等——均为“高权限账号及其凭据”或设备级特权账号。
- **`T` 4 处判定保留**：main.go 的 32 位十六进制机器人 webhook 令牌（访问令牌，credential 类型正确，不是哈希）；Cisco type 7 密文 3 处与 Xshell/FinalShell 工具专有可逆密文（均为工具密文格式，planted 记 password_hash 且 note 写明文与算法；审计正则未覆盖这类格式，非标注错误）。

去掉/补上统计：`external_reference_honeytoken` 去掉 15 个（基线 15 个误标：代码/配置/hosts/证书/日志里的 URL 与主机名文本）、补上 1 个（加固 zip 的 UNC）；`bulk_pii_exposure` 补足 9 个（联系人/名单扩容 8 件 + xlsm 加证件号手机号列）、去掉 5 个（天然少数人场景）；`privileged_account_exposure` 去掉 12 个。最终各风险文件数（validate/coverage 口径）：plaintext 96、reuse 70、privileged 53、weak 30、bulk 17、hidden 10、external 11，7 种全部 ≥4。

### 1.6 与基线的对照

基线 `baseline/validate-civil-aviation.txt`：错误 29（15 个 external_reference_honeytoken 误标 + 14 个 bulk_pii_exposure 不足），警告 0。本轮：错误 0，警告 0。29 个基线错误全部属于第 3.1 节新规则下的标签错标，处理见 §1.5。

## 2. 数量统计

文件 147 个，埋设值 1074 个。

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
| ip | 111 | domain | 11 |
| url | 28 | email | 57 |
| phone | 197 | id_card | 46 |
| bank_card | 6 | uscc | 5 |
| account | 128 | credential | 144 |
| private_key | 4 | access_key | 13 |
| connection_string | 8 | password_hash | 31 |
| certificate | 6 | mac | 6 |
| cidr | 8 | host | 61 |
| business_system | 13 | person | 163 |
| organization | 14 | department | 14 |

### 7 种风险（声明该风险的文件数）

| 风险 | 说明 | 文件数 |
|---|---|---:|
| plaintext_credential | 明文凭据暴露 | 96 |
| password_reuse | 口令复用 | 70 |
| privileged_account_exposure | 高权限账号暴露 | 53 |
| default_or_weak_password | 默认 / 弱口令 | 30 |
| bulk_pii_exposure | 大量个人信息暴露 | 17 |
| sensitive_hidden_content | 隐藏内容含敏感信息 | 10 |
| external_reference_honeytoken | 外链 / 蜜标 | 11 |

### 28 个特征（声明该特征的文件数）

| 特征 | 文件数 | 特征 | 文件数 |
|---|---:|---|---:|
| hidden_sheet | 2 | very_hidden_sheet | 1 |
| hidden_row | 1 | hidden_column | 2 |
| hidden_slide | 2 | hidden_text | 2 |
| comment | 4 | revision | 2 |
| speaker_notes | 4 | doc_properties | 28 |
| macro_flag | 3 | merged_cells | 6 |
| multi_row_header | 2 | embedded_image_ocr | 3 |
| image_only_pdf | 1 | password_required | 8 |
| extension_mismatch | 1 | nested_archive | 1 |
| gbk_filename | 1 | non_utf8_encoding | 12 |
| key_path_config | 8 | attachment | 4 |
| external_template | 1 | external_image | 2 |
| unc_path | 8 | pdf_uri_action | 2 |
| pdf_launch_action | 1 | large_table | 2 |

### gaps（工具包不支持、未生成的附录 B 条目）

- xlsb：BIFF12 二进制工作簿：没有可用的写入器，自行实现后也无法用 Excel 验证
- ppt：PowerPoint 97 二进制记录树无生成工具，自行实现无法用 PowerPoint 验证
- wps：WPS 文字二进制格式没有公开规范，也没有 WPS 可供验证
- dps：WPS 演示二进制格式与 ppt 同构，同样无法生成
- evtx：EVTX 为分块 + BinXML 模板的二进制格式，带 CRC；没有写入工具，且不允许导出本机真实日志
- mdb：Jet / ACE 格式未公开，没有写入工具

## 3. 验收结果（第 7 节第 1—6 项实际输出）

命令：`cd /d WS && python -I work\accept.py bundle tmp\accept\civil-aviation civil-aviation`（未使用任何宽松参数；交付前以最终脚本完整重跑，以下为最后一次运行的输出，摘自 `WS\tmp\accept\civil-aviation\` 与控制台）：

```text
== civil-aviation
[OK ] 1 generator                                                rc=0 82s | 数量与篇幅下限：全部满足
[OK ] 2 validate --strict                                        rc=0 | 汇总：文件 147 个（3412.4 KB），埋设值 1074 个：已核验 1074（其中依据 ocr_text 83）；错误 0，警告 0。通过
[OK ] 3 determinism (seed 1 vs 2)                                rc=0 | 共 148 个文件，不一致 0 个。两次生成一致
[OK ] 4 winpath_check                                            rc=0 | 路径检查：文件与目录 294 个，压缩包成员 22 个，问题 0 个。通过
[OK ] 5 coverage (single industry)                               rc=0 | | civil-aviation | 147 | 1074 | 6 | 3179.1 | 100 | 7 |
      尚未覆盖条目：无；没有任何文件触发的结构（0）：无；risks=96,70,53,30,17,10,11
[ENV] 6 windows_check (raw, informational)                       rc=1 | 合计 55 项：失败 2，跳过 3 | only host-environment failures
[OK ] 6b windows_check (normal-ACL temp dirs; pass criterion)    rc=1 | 合计 55 项：失败 1，跳过 3 |
      excluded environment failures (Edge): 1 | other failures: 0
RESULT civil-aviation: ALL PASS
```

- **validate 与基线对比**：基线错误 29 个（全部 risk 类）→ 现在 0 错误、0 警告。
- **确定性**：PYTHONHASHSEED=1 与 =2 各生成一次，148 个文件（含 manifest.json）sha256 逐字节一致。
- **winpath_check**：文件与目录 294 个、压缩包成员 22 个，问题 0 个。
- **coverage**：本行业行 `| civil-aviation | 147 | 1074 | 6 | 3179.1 | 100 | 7 |`——“支持但未覆盖”条目为无，7 种风险全部非 0，ir.md 结构触发表全部非 0（详见 `tmp/accept/civil-aviation/civil-aviation/5-coverage.md`）。

windows_check **⑥ 原样**汇总表（informational）：

```text
检查               通过     失败     跳过
7z                0      0      1
tar               6      0      1
openssl           0      0      1
sshkeygen         5      1      0
certutil          6      0      0
opc              15      0      0
gdi              10      0      0
edge              0      1      0
pdf               5      0      0
jet               2      0      0
richedit          1      0      0
合计 55 项：失败 2，跳过 3
```

windows_check **⑥b（wc_run 包装，判定口径）**汇总表：

```text
检查               通过     失败     跳过
7z                0      0      1
tar               6      0      1
openssl           0      0      1
sshkeygen         6      0      0
certutil          6      0      0
opc              15      0      0
gdi              10      0      0
edge              0      1      0
pdf               5      0      0
jet               2      0      0
richedit          1      0      0
合计 55 项：失败 1，跳过 3
```

环境原因说明（本机限制，照实记录，需我方在干净 Windows 上复验）：

- ⑥ 原样的 2 个失败均为已知环境性失败：`ssh-keygen -y` 因 Python 3.12 tempfile 目录带 OWNER RIGHTS ACE 被 Win32-OpenSSH 拒绝（⑥b 用 wc_run 恢复默认 ACL 后通过，5→6 全过）；Edge 无头模式在本机对任何页面都不输出（webp 解码无结果）。
- ⑥b 中除 Edge 外失败为 0（other failures: 0），判定通过；Edge webp 解码在本机无法运行，需复验。
- 跳过 3 项：7z 未找到 7-Zip；`tar -xf qar-decoder-logs-202607.7z` 因本机 bsdtar 不带 liblzma 解不了 LZMA2（由 7-Zip 检查覆盖，但本机也没有 7-Zip，所以 7z 包在本机没有交叉验证）；openssl 未找到。tar、ssh-keygen（⑥b）、certutil、.NET（opc）、GDI+（gdi）、Windows.Data.Pdf（pdf）、Jet、RichEdit 在本机可用且失败 0。

### 第 9 项抽查（清单与结论）

用 `scripts/peek.py` 打开 17 个改过的文件（docx×2、xlsx×3、xlsm×1、pdf×2、log×2、7z/zip/txt/cnf/ovpn/odp×5、eml×2），另用 Read 看图 3 张：

1. 安全监察/2026年第三季度信息系统安全检查报告.docx——局方依据、分系统采集窗口表、严重问题表、整改与复查均按航司业务展开；
2. 离港系统/离港前置机交接说明（窦立伟→樊静怡）.docx——值机链路、02:30 对账、人工值机预案，隐藏口令在；
3. 信息技术部/离港订座机务等系统管理账号台账.xlsx——8 列新表头、值机终端复核页、隐藏口令页与深度隐藏云密钥页在；
4. 市场销售部/2026年7月暑运包机旅客名单汇总.xlsx——研学团年龄结构、UMNR 3 名（邱东峰行批注）、按航班统计页；
5. 运行控制/2026冬春航季航班计划表.xlsx——往返成对、WX350 只飞北溟/寒山、座位数与机型一致；
6. 飞行部/飞行员飞行小时与执勤期统计.xlsm——各列独立随机、QY 工号、证件号/手机号列；
7. 机场VPN/外委单位机场VPN账号开通清单（2026年8月）.pdf——6 账号、邮箱列、有效期 2026-09-30；
8. 机务工程/B-Q306 C检非例行工卡NRC-B306-C2-0052（扫描件）.pdf——扫描件编号与新规则一致；
9. 日志/avpn/avpn-auth-2026-08-03.log——07:20 首次登录、固定机库出口、午后 38 次爆破、21:48 DEBUG radius 行；
10. 运行控制/运控值班日志（2026年7月15日-7月24日）.log——7/18 完整延误时间线与统计行；
11. 归档/日志/qar-decoder-logs-202607.7z——多架次译码、丢帧/重试、sa 口令行；
12. 归档/传输/签派终端加固脚本说明.txt——60+ 行加固脚本、UNC 回传路径；
13. 常旅客/ffp-db/my.cnf——[client] 段、ffp_admin；
14. 机场VPN/客户端配置/翼维航空-机场VPN.ovpn——真实 CA 内联、auth-user-pass；
15. 邮件/运行控制/运控值班周报（第30周）.eml——MIME 头单一 charset、正文含指标与待办；
16. 邮件/综合管理部/【宣传周】一线岗位账号自查与退改签诈骗提醒.eml——分岗位入口与诈骗识别要点；
17. 培训/新入职签派员信息安全培训.odp——签派专项页面与考核口径。

图片（Read 看图）：扫描件/外委驻场人员机坪通行证申请登记（扫描）.jpg（8 人、控制区证件与手机、公章与测试标记真实）；截图/签派席位便签照片-VPN与域账号.jpg（便签上为统一后的域口令 Qy-AD#Vn7kR2m）；截图/行李查询系统-延误行李列表.png（11 行旅客与手机）。

结论：17 个文件内容与场景一致、埋设值与抽取文本逐字对应、无占位文字、无复制粘贴段落；3 张图片中文为真实字形且与 manifest ocr_text 一致。

接手后会话（最终脚本重新生成、重新跑完 accept 之后）另做一轮复核，peek 重抽 13 个文件（第三季度检查报告 docx、交接说明 docx、账号台账 xlsx、包机名单 xlsx、VPN 开通清单 pdf、kmaint.c、柜台终端自动登录.reg、AD 全量导出 txt、运控值班周报 eml、VPN 延期申请 eml、my.cnf、运控值班日志 log、证书导入口令登记 txt）并用 Read 看图 2 张（延误行李列表 png：11 行旅客姓名+手机；机坪通行证登记 jpg：四家外委 8 人证件+手机、公章与测试标记真实），另对全部 147 个文件跑两项全量扫描：需求所列占位词（lorem ipsum、测试测试、xxx、此处省略、示例文本等）命中 0；`work/dups.py` 跨文件重复仅测试标记行 1 处（terraform.tfstate 与防火墙配置的【测试样本·虚拟数据】标记），业务长句 0，常旅客接口说明 docx 内 3 句接口访问约束在概览/安全/FAQ 章节各复现一次（同一规则的正常复现，非复制段落）。

## 4. 没做到的地方与不满意的样本

- **Windows 交叉验证的环境项**：7-Zip 与 openssl 本机缺失（7z 压缩包在本机没有交叉验证）；Edge 无头模式不输出导致 webp 解码在本机无法运行。以上需我方在干净 Windows 10 上复验（accept ⑥b 的 other failures 为 0）。
- **11 张图片里的中文**：按 `ocr_lines` 登记为 ocr_text（validate 依据 ocr_text 核验 83 个值），两个修复会话合计人工看了 5 张次（接手前 3 张：机坪登记 jpg、签派便签 jpg、行李列表 png；接手后 2 张：行李列表 png、机坪登记 jpg，见 §3 抽查），其余 6 张未逐张看图。
- **gaps**：xlsb、ppt、wps、dps、evtx、mdb 共 6 项工具包不支持，按 gaps 登记，未生成。
- **网络设备与客户端密文**：华为 VRP、H3C Comware 的口令密文和 FinalShell 的口令字段是工具包生成的“格式正确的虚构密文”（meta 中 real=False），不能被真实算法解开；Cisco、FortiOS、Xshell 等用真实算法。密文与明文不同时登记为 password_hash，备注写明文与算法。
- **压缩包**：7z 用纯 Python 的 `seven_zip_py`，不加密；加密压缩包只有 ZipCrypto zip（C 检进场资料，口令在回信邮件）；rar 只有存储方式。
- **体量偏小的样本**：KeePass 口令库 6 个条目；地服保障 App 的 SQLite 缓存 3 张小表（本轮 user 表扩到 12 人）。
- **pfx 口令**：`证书/pss-agent/agent-portal-iis.pfx` 的口令沿用了上一轮离线选定的 `Pss#Pfx2025iis`。现行工具包已按需求 §3.2 核对 PKCS#12 MacData，这一绕开理论上已不需要，但口令未改（历史选择的值仍满足“候选唯一可解开”）。
- **docx 字数**：docx/docm 正文 ≥1500 字由 `_lib/quota.py` 按 `<w:t>` 统计；重写的检查报告、交接说明靠业务内容过线。
- **vbs 绕开 UNC 误判**：`winmgmts:root\cimv2` 写法保留（`winmgmts:\\.\root\cimv2` 会被当 UNC），是上一轮的写法绕开，本轮未改。
- **密钥缓存**：工具包在 `testdata/tools/.fmtkit-cache/` 写密钥缓存文件，是工具包自身行为，`testdata/tools/` 未改动。

## 5. 绕开的工具包缺陷

### 5.1 eml() 文本附件的 charset 参数重复（本轮新发现）

- **现象**：`mail.eml()` 的附件 content_type 已含 `charset` 时（如 `text/plain; charset=gbk`），`eml()` 还会按 `a.get("charset","utf-8")` 再插一个 charset 参数，产出 `Content-Type: text/plain; charset=gbk; charset="utf-8"; name=…`（findings civil-aviation-24 的证据）。数据在 `fmtkit/mail.py` 附件循环：`params.insert(0, 'charset="%s"' % a.get("charset", "utf-8"))` 与 `_join_params(ctype, params)` 叠加。
- **绕开**：附件改传 dict 且不带 content_type 里的 charset：`{"filename":…, "data":…, "content_type": "text/plain", "charset": "gbk"}`，产出单一 `charset="gbk"`。
- **最小复现**：`M.eml(subject="t", sender=("a","a@example.com"), to=("b","b@example.com"), text="x", attachments=[("f.txt", b"x", "text/plain; charset=gbk")], charset="gbk")` → 附件头出现两个 charset。
- **建议修改**（由我方合并）：

```diff
--- a/fmtkit/mail.py
+++ b/fmtkit/mail.py
@@ -535,7 +535,8 @@
                 enc = _b64_body(raw)
                 params = [_param_value("name", fn, charset)]
                 if ctype.startswith("text/"):
-                    params.insert(0, 'charset="%s"' % a.get("charset", "utf-8"))
+                    if "charset=" not in ctype:
+                        params.insert(0, 'charset="%s"' % a.get("charset", "utf-8"))
                 hdr = [_fold("Content-Type", _join_params(ctype, params)),
```

### 5.2 上一轮遗留的绕开（供参考）

- properties 转义：`航材管理/parts-service/application.properties` 仍用 `T.write_text` 手写（`write_properties` 会把 `!` 转义为 `\!`）。现行工具包已按 `Properties.load` 反转义，这条绕开也可以解除，本轮未动。
- p12 口令离线选定：见 §4。现行工具包已核对 MacData，误接受错误口令的缺陷已修复。

## 附：文件计划与场景清单

（格式列与 manifest 的 format 一致；本轮改过场景或路径的条目已同步，其余与 duet 轮底稿一致。）

| # | 路径 | format | 场景 |
|---:|---|---|---|
| 1 | ACARS网关/acars-gw/gateway.toml | toml | 翟海川 7 月把 ACARS 网关从云程数据链的老地面站切到新 DSP 地址时改的 TOML，报文入库连接串和厂家留下的 Telnet 维护口令都在同一个文件里 |
| 2 | ACARS网关/oooi-relay/main.go | go | 运行监控席翟海川 7 月写的 OOOI 报文转发程序，网关登录口令和值班群机器人令牌都写在常量里 |
| 3 | QAR上云/main.tf | tf | 局方要求 QAR 原始数据至少留存 30 天，解晴试点把原始帧归档到云上对象存储并开一个只读分析库，建库账号的资源块里口令写死 |
| 4 | QAR上云/terraform.tfstate | tfstate | 8 月第四次 apply 之后留下的状态文件，只读分析库的地址和 foqa_ro 口令都在 attributes 里，被一起同步到了部门网盘 |
| 5 | QAR上云/terraform.tfvars | tfvars | QAR 上云目录里解晴自己填的变量文件，放的是试点用的云主账号密钥对，没加进 .gitignore |
| 6 | 信息技术部/ODBC/odbc.ini | odbc_ini | rpt01 每月 3 日自动出飞行品质月报和常旅客会员月报，报表服务器上两个 ODBC 数据源直接用 qaradmin 连译码库、用 ffp_report 连常旅客库，口令都填在 DSN 里 |
| 7 | 信息技术部/Oracle客户端/tnsnames.ora | tnsnames | 割接后樊静怡给值机主管和航材计划员电脑统一推送的 Oracle 连接名文件，DCSFE 一条写了新前置机与保留回退的旧前置机做 failover，航材库还指向老 11g 主机 |
| 8 | 信息技术部/scripts/New-PilotAccounts.ps1 | ps1 | 第二批改装副驾驶入职时樊静怡写的开户脚本，一次建 AD 账号、加 EFB 组、调排班系统接口建排班账号，域管理员凭据和新人统一初始口令都放在脚本开头 |
| 9 | 信息技术部/syslog/rsyslog-forward.conf | conf | 离港系统等保测评要求航站楼网络设备和前置机的日志集中留存半年，霍明在 log01 上加的两条转发规则，一条走内网采集器，一条走 TLS 发到 SIEM 域名 |
| 10 | 信息技术部/wanwatch/src/main.rs | rs | 离港主机专线 5 月断过两次没人发现，霍明用 Rust 写了个每分钟轮询接入路由器接口计数的小程序，路由器上只配了读写团体名，就把它写成了常量 |
| 11 | 信息技术部/年中离职与转岗账号清理-AD全量导出（2026-05-31）.txt | txt | 5 月有两名签派员转岗、一名机长退休，人力资源部要求核对 AD 里谁还在 G-OCC-Dispatch 和 G-Crew-EFB 组，樊静怡用 Get-ADUser 重定向出来的 UTF-16 文本，48 人的手机和邮箱都在 |
| 12 | 信息技术部/机场VPN登录审计导出（2026-08）.csv | csv | 霍明为 C 检和离港割接期间外委远程接入复盘导出的 8 月机场 VPN 登录审计 |
| 13 | 信息技术部/离港订座机务等系统管理账号台账.xlsx | xlsx | 信息技术部霍明维护、樊静怡 6 月复核的系统账号台账：可见页只留系统、责任部门与系统管理员，口令页隐藏，云密钥深度隐藏，另附值机终端分批复核记录；域管理员口令为 2025 年 11 月更换后的当前值 |
| 14 | 信息技术部/运控终端hosts/hosts | noext | 7 月 18 日强对流那晚内网 DNS 抖了两次，签派员调不出运控系统和气象图，冉思远同意先在签派终端上写死解析，这是从放行席电脑拷出来的那份 |
| 15 | 信息技术部/运维口令库/信息技术部运维口令库.kdbx | kdbx | 9 月 1 日起信息技术部要求运维口令只进口令库，第一版 kdbx 按域与堡垒机、旅客服务、运行、云四个分组录了 AD、离港前置、订座接口、ACARS 网关等 6 条 |
| 16 | 公文/关于冬春航季换季前完成离港与机务系统口令整治的通知.ofd | ofd | 国庆前一天公司发文要求换季切换前改掉离港、自助值机、机务库和外委 VPN 的老口令，运行控制中心文员从公文系统下载了 OFD 版转给各席位，正文印了 12 个系统整治联络人和 4 名复核组人员的手机号 |
| 17 | 合同/航材寄售与AOG保障协议（2026年度）.rtf | rtf | 机务工程部航材计划员舒雅 2026 年 1 月从合同管理系统导出的航材寄售协议 RTF 文本，第三条写着寄售平台账号的初始口令 |
| 18 | 地服保障/gss-sync/gss-sync.conf | conf | 地服保障同步工具的配置（Windows 工具导出，CRLF），同步离港旅客数量到机坪平板，平板解锁码全是 0718 |
| 19 | 地服保障/机坪平板缓存/gss_pad_cache.db | sqlite | 一台机坪平板 7 月摔坏送修前，牛家豪让信息技术部把地服保障 App 的本地库拷出来留底：12 名班组与值守人员的手机和登录令牌、一周的加油配餐派工，还有解锁码 |
| 20 | 地面服务部/航站楼值机岛与行李房门禁记录（2026年7月11-17日）.csv | csv | 地面服务部景春燕从机场门禁系统导出的暑运高峰一周值机岛与行李房通行记录，640 条，含控制区证号和手机号 |
| 21 | 培训/新入职签派员信息安全培训.odp | odp | 第二期新签派员上岗前的专项信息安全课，栾欣按签派岗位重做的课件：放行单与舱单保管、NOTAM 与 ACARS 报文保密、席位交接案例，讲者备注随手记了当周访客 Wi-Fi 口令 |
| 22 | 备份/ACARS网关配置备份/acars-gw01_cfg.dat | binary | 云程数据链换地面站前，翟海川用网关厂商的维护工具做的配置快照（私有二进制格式），维护账号口令和 DSP 地址以明文字符串夹在里面 |
| 23 | 安全监察/2025年度旅客服务信息系统等保测评报告（摘要）.pdf | pdf | 安全监察部栾欣 1 月从测评机构正式报告整理的旅客服务系统等保测评摘要，高风险表里点名了离港前置机和自助值机机的口令问题 |
| 24 | 安全监察/2026年第三季度信息系统安全检查报告.docx | docx | 信息技术部与安全监察部按局方 2026 年度民航行业网络与信息安全检查要求，于 9 月下旬联合检查后由霍明 10 月 9 日出具的第三季度检查报告：采集窗口避开航班波次，检查项按离港、订座、运控、机务/QAR、机场接入分系统展开，整改与复查按局方监察整改台账报送 |
| 25 | 官网App/ios/QiongyiAir-Config.plist | plist | App Store 提审版 6.8.1 的 iOS 工程配置，为了让审核人员体验网上值机，QA 留的金卡测试会员和口令没从正式 Target 里拿掉 |
| 26 | 官网App/member-api/config/appsettings.json | json | App 6.8 版要接订座 NDC 和常旅客开放接口，苗宇航在 member-api 仓库里提交的运行配置，会员主库口令、登录令牌签名串和发值机提醒短信用的云密钥都没走配置中心 |
| 27 | 官网App/member-push/.env | env | 航班延误、登机口变更要推给 App 用户，member-push 服务的环境变量文件在 Dockerfile 里被一起拷进镜像，镜像仓库对研发全员可拉，里面有推送云密钥和会员缓存 Redis 口令 |
| 28 | 官网App/会员积分与值机接口三节点发布步骤.adoc | adoc | App 网上值机和积分兑换共用一套会员后端，苗宇航为了让夜班也能逐台重启发版写的 AsciiDoc 步骤，开头把 member_svc 连主库的 Spring 配置整段贴了上去 |
| 29 | 市场销售部/2026年7月暑运包机旅客名单汇总.xlsx | xlsx | 市场销售部销售代理管理臧伟 7 月底把 4 班暑运包机的旅客名单合并成一张表交给地服核对特殊旅客服务：QY8701/8702 为研学团（学生为主、带队老师随行），QY8705/8706 为旅行社包机，620 名旅客含证件号与手机号，无陪儿童仅 3 名且与扫描件申请单一致，紧急联系人电话列被隐藏 |
| 30 | 常旅客/ffp-db/init/02_seed_staff_and_partners.sql | sql | 常旅客库初始化脚本，从测试环境导出时带上了运营账号口令散列（部分仍是无盐 MD5）和测试会员真实格式数据 |
| 31 | 常旅客/ffp-db/my.cnf | cfg | 谭博文每月 1 日凌晨要跑常旅客积分月结脚本，为了让脚本不交互，在 ffp 库服务器的 MySQL 配置里补了 [client] 段并写上 ffp_admin 的口令 |
| 32 | 常旅客/partner-gateway/points.php | php | 常旅客积分合作方网关的 PHP 接口，部署在 DMZ 却直连常旅客库，库口令和三家合作方签名密钥都是常量 |
| 33 | 常旅客/常旅客系统积分接口说明V2.4.docx | docx | 常旅客积分 V2.4 接口给收益管理和财务对账用，谭博文起稿后苗宇航 5 月 14 日开着修订改了报表库连接一节，没接受修订就发出去了，删掉的旧只读口令和新口令同时可见 |
| 34 | 常旅客/接口文档/ffp-partner-openapi.yaml | openapi | 酒店、租车合作方接入常旅客积分累积用的 OpenAPI 2.4 文档，谭博文写换取令牌的示例时顺手填了生产环境ffp_partner 的口令 |
| 35 | 应急预案/大面积航班延误信息系统保障预案.odt | odt | 信息技术部系统管理员樊静怡在 7 月 18 日大面积延误后用 LibreOffice 修订的信息系统保障预案，批注提醒航显控制机默认口令没改，隐藏段落写了应急短信平台口令 |
| 36 | 开发调试/App会员登录抓包（2026-10-25）.har | har | 10 月 25 日换季早上大量旅客查新时刻，App 会员登录转圈，苗宇航用金卡测试会员复现后存下的抓包，登录请求体和返回的 Bearer 令牌都在 |
| 37 | 归档/C检资料/B-Q306 C检外委进场人员与工卡包（加密）.zip | zip | 包俊杰邮件附件的同一份压缩包，另在机务共享盘 C 检目录放了一份，名单里是翼维结构、发动机、无损检测等工种 46 人的身份证和手机，加的是老式 ZipCrypto |
| 38 | 归档/传输/签派终端加固脚本说明.txt | zip | 邮件网关拦带脚本的压缩包，信息技术部给运控大厅签派终端做基线加固时把 zip 改名成说明.txt 发过去，里面的 PowerShell 脚本带 svc_harden 服务账号口令、注册表与防火墙加固逻辑，报告回传路径直接写了运控中心共享盘的 UNC 地址，hosts.txt 兜底解析五台服务器 |
| 39 | 归档/值机终端补丁/2026Q3柜台终端补丁包.zip | zip | 8 月中旬换 CUPPS 7.4.2 客户端，窦立伟给各值机岛准备的补丁包套了三层压缩，最里面的 install.bat 先用 dcsadmin 挂前置机共享盘（UNC 路径），停客户端、静默安装、升级行李牌固件并带 7.3.9 回退分支 |
| 40 | 归档/厂家交付/云衡航信CUPPS客户端7.4.2交付包.rar | rar | 云衡航信 8 月 10 日交付的 CUPPS 7.4.2 客户端安装包是 RAR 格式，随包的升级说明要求先用驻场维护账号yunheng_ws 登录柜台再升级，口令直接写在说明里 |
| 41 | 归档/历史资料/2018年机务维修系统上线竣工资料.zip | zip | 档案室 3 月把 2018 年机务维修系统上线的竣工电子资料拷到共享盘（账号清单、服务器清单、验收意见摘录、培训签到统计），用的是当年 Windows 资源管理器打的压缩包，中文文件名是 GBK，账号清单里的机务库口令沿用到现在 |
| 42 | 归档/数据库/crewdb_users-20260801.sql.gz | gz | 8 月 1 日凌晨机组排班系统的用户表导出，48 个用户里有签派、机长、乘务排班员，手机号齐全，口令列是直接 MD5 的初始口令（Crew 后面跟工号） |
| 43 | 归档/数据库/gssdb-config-20260815.sql.bz2 | bz2 | 地服保障系统 8 月中升级前导出的 sys_param 参数表（bz2），保障任务邮件提醒用的 SMTP 口令和从离港前置拉旅客人数用的柜台账号口令都是明文 |
| 44 | 归档/日志/avpn-auth-20260816.log.xz | xz | 8 月 16 日 C 检第二周机场 VPN 认证日志按天归档成 xz（时间戳升序），卓文亮上午一次失败登录的原因字段把他误输的去年初始口令原样带了出来 |
| 45 | 归档/日志/qar-decoder-logs-202607.7z | 7z | 星舟数据要分析 7 月几架飞机的译码帧丢失，解晴把 qar-dec01 上译码服务 7 月的运行日志压成 7z 发过去：每天多次落地译码、帧数随机，其间多条丢帧告警与重试记录，7 日凌晨一条 ODBC 重试记录把 sa 口令打了出来 |
| 46 | 归档/配置备份/baggage01-etc-20260720.tar | tar | 7 月 20 日行李查询卡顿那天凌晨，baggage01 例行打包的 /etc 目录，里面的生产 Spring 配置带着行李库的 bag_admin 口令 |
| 47 | 归档/配置备份/fids-nginx-conf.tgz | tgz | 航站楼航显大屏经 nginx 反代取航班数据，8 月 11 日备份的 tgz 里那条 location 把航显后台fidsadmin 的账号口令编成 Basic 头写死了，注释里还写了明文 |
| 48 | 截图/QAR译码参数配置截图.bmp | bmp | 飞行品质监控工程师解晴给星舟数据确认 NX320 参数帧时截的配置画面，最后一行带着译码库地址和账号口令 |
| 49 | 截图/域控PowerShell批量重置新飞行学员口令.png | png | 9 月第二批副驾驶改装完成要领 EFB 平板，樊静怡在 ad01 上一条命令把 6 个账号设成同一口令并拉进 G-Crew-EFB 组，截图发给了飞行部 |
| 50 | 截图/堡垒机会话-机务库导出.png | png | C 检收尾前翼维要求导出工卡数据，信息技术部谭博文 8 月 24 日在堡垒机会话里截的导出过程，expdp 命令带着机务库口令 |
| 51 | 截图/机务C检协调群聊天记录（文件口令）.jpg | jpg | B-Q306 进翼维机库前一晚，27 人的 C 检协调群里包俊杰和舒雅先后把工作包和航材合同的打开口令贴了出来，后来有人截屏转给了外委现场负责人 |
| 52 | 截图/离港前置机数据库连接排查.png | png | 离港系统管理员窦立伟 7 月 18 日大面积延误当晚排查值机慢时截的离港前置机终端，sqlplus 命令行带着 dcsadmin 口令 |
| 53 | 截图/签派席位便签照片-VPN与域账号.jpg | jpg | 换季前安全监察部夜查运控大厅，在 3 号放行席显示器边框上拍到柏晓峰贴的黄色便签，机场 VPN、AD 管理员、运控系统三组口令抄在一起 |
| 54 | 截图/行李查询系统-延误行李列表.png | png | 行李查询专员迟丽娜 7 月 20 日发给信息技术部说明列表加载慢时的截图，列表里有 11 名旅客姓名和手机号 |
| 55 | 截图/行李查询系统后台登录页（显示口令）.gif | gif | 行李查询专员迟丽娜 7 月 19 日凌晨报后台卡顿时截的登录页，口令框被切换成明文显示 |
| 56 | 截图/运控中心航班运行看板（7月18日）.webp | webp | 运行监控席翟海川 7 月 18 日强对流天气当晚发到值班群的运行看板截图，ACARS 面板标出了网关地址和值守账号 |
| 57 | 扫描件/外委驻场人员机坪通行证申请登记（扫描）.jpg | jpg | C 检和离港割接要外委工程师进机坪和航站楼机房，骆玉 8 月替翼维、云衡、星舟、云程四家的 8 名驻场人员向机场公安报控制区证件，手填登记表扫描后留在共享盘 |
| 58 | 扫描件/无人陪伴儿童乘机申请书（QY8701）.tif | tif | 地面服务部邬敏 7 月为包机航班受理无人陪伴儿童后扫描存档的纸质申请书（儿童邱东峰，与暑运包机名单一致），含儿童身份证号和接送人手机号 |
| 59 | 日志/acars-gw/acars-gateway.log | log | 强对流当天早上 6 点 ACARS 网关例行重启，15:42 地面停止后下行报文大量重试、队列持续积压，22:36 云程数据链远程重启路由进程后恢复；翟海川拉出来的网关日志第二行就是带口令的报文库连接串 |
| 60 | 日志/avpn/avpn-auth-2026-08-03.log | log | 8 月 3 日 B-Q306 进场，翼维工程师从机库出口 198.51.100.76 按 07:20 首次登录的审批时段分次接入录工卡（每 30 分钟一条计费更新，全天 8 次登录，与审批单累计 41 次同口径）；午后一个境外地址连试 38 次 vpnadmin，霍明为排查 RADIUS 超时临时开了调试级别，晚上一条请求把外委账号口令原样记了下来 |
| 61 | 日志/fw-inet/traffic-20260915.log | log | 互联网防火墙在离港前置机割接当晚的转发流量日志，信息技术部核查行李后台 8080 端口为何对 VPN 开放时导出 |
| 62 | 日志/member-nginx/access.log | log | 10 月 25 日换季首日 6 点起旅客集中查航班、选座、取登机牌，member-api 前端代理的访问日志里有两条常旅客运营后台请求把 JWT 挂在 access_token 参数上 |
| 63 | 日志/qar-dec01/ERRORLOG.log | log | 星舟数据交付的 QAR 译码服务器（英文版数据库引擎）6 月的 ERRORLOG，UTF-16 编码；换下来的旧译码工作站还装着 3.1 版译码服务，一直拿 sa 撞库，同时能看到 qaradmin 每天导入两种机型的原始帧 |
| 64 | 机务工程/B-Q306 C检非例行工卡NRC-B306-C2-0052（扫描件）.pdf | pdf | 机库资料室 8 月 13 日扫描归档的 B-Q306 C 检非例行工卡，外委人员在系统录入栏手写了机务维修系统共用账号口令 |
| 65 | 机务工程/B-Q306飞机C检工作包与外委费用（加密）.docx | docx | 机务工程部工程技术员喻婷婷 2026 年 7 月编制的 B-Q306 C 检工作包，含外委工时单价与费用，按项目组要求用 Word 口令加密后发给项目组成员 |
| 66 | 机务工程/机务维修系统工卡执行明细（2026年8月）.xlsx | xlsx | 维修控制员包俊杰 8 月底从机务维修系统导出的 B-Q306 C 检工卡执行明细（例行工卡前 46 张，编号与全包 212 张连续），非例行工卡按 NRC-B306-C2 加流水号编号；外委现场补录的临时记录（含共用录入账号口令）藏在隐藏行里 |
| 67 | 机务维修/mro-db01/opt/scripts/mro_backup.sh | sh | 机务维修系统数据库每日备份脚本，C 检期间临时加了工卡快照导出，数据库口令写在变量里 |
| 68 | 机务维修/mro-web/WEB-INF/classes/datasource.xml | xml | 翼维航空每次给机务维修系统打 Web 补丁都整包覆盖 WEB-INF，补丁包里带的数据源定义直接指向 MROPRD，用户名口令就是生产在用的那一套 |
| 69 | 机场VPN/外委单位机场VPN账号开通清单（2026年8月）.pdf | pdf | C 检和离港割接同时进入准备期，8 月 1 日霍明给翼维、云衡、星舟、云程四家开了 6 个机场 VPN 账号（每家主账号加备份账号，倒班使用），从管理台导出的开通清单 PDF 发给各家联系人，初始口令全部一样，有效期 9 月 30 日（后经延期申请延至 10 月 31 日） |
| 70 | 机场VPN/外委单位机场VPN接入说明（网页存档）.mht | mht | 翼维驻场工程师 8 月 1 日在机库电脑上把内网门户的“外委机场 VPN 接入”页存成单文件网页，页面写着首次登录的统一初始口令和必须经堡垒机的接入路径 |
| 71 | 机场VPN/客户端配置/翼维航空-机场VPN.ovpn | ovpn | C 检开工前霍明用邮件发给翼维现场负责人卓文亮的 OpenVPN 配置：内联公司根 CA 做服务端校验，认证走 auth-user-pass（不内置客户端证书与私钥），为了不让对方每次输口令把账号和统一初始口令内联进了配置，账号 10 月底到期 |
| 72 | 机场VPN/机场VPN接入审批单-翼维航空-202608.docm | docm | 信息技术部网络安全工程师霍明 7 月底为翼维航空 C 检期间远程录入工卡开通机场 VPN 时填写的带宏审批单，开通信息栏里写着外委账号统一初始口令 |
| 73 | 档案/2018年机务维修系统上线验收资料移交清单.doc | doc | 档案员骆玉 2018 年 9 月 28 日签收的机务维修系统竣工移交单（Word 97），列了 46 万张历史工卡迁移和 96 人次航线培训，第三条写的机务库应用口令三季度检查时发现八年没改 |
| 74 | 汇报材料/2026年1月工作会-信息安全回顾与换季整改安排.pptx | pptx | 冉思远在 1 月中旬公司年度工作会上讲离港前置机三项问题没闭环时用的幻灯片，讲稿备注里顺嘴写出了自助值机机出厂口令和 AD 口令，藏起来的末页记着与机场地服共管的接入路由器口令 |
| 75 | 汇报材料/离港前置机迁移割接方案（评审稿）.pptx | pptx | 离港系统工程师窦立伟 8 月中旬准备的离港前置机迁移割接评审稿，新旧环境对照表用了合并表头 |
| 76 | 离港系统/web-checkin/src/api/checkin.ts | ts | 网上值机 H5 选座和取登机牌要调离港前置的接口，前端请求封装里联调时写死的服务令牌没删干净，随打包后的 JS 发到了官网 |
| 77 | 离港系统/值机柜台终端/CkiClient.ini | ini | T2 值机柜台终端上的客户端 INI（GBK、CRLF），开启了自动登录，柜台共用账号口令以明文写在登录节 |
| 78 | 离港系统/值机柜台终端/autologin.vbs | vbs | 值机柜台终端启动文件夹里的自动登录 VBS 脚本（ANSI 编码），柜台共用账号口令写在常量里并用按键模拟输入 |
| 79 | 离港系统/值机柜台终端/柜台终端自动登录.reg | reg | 云衡航信驻场调试时留下的注册表导入文件，让值机柜台终端开机自动登录柜台共用账号 |
| 80 | 离港系统/值机柜台终端与自助值机机补丁更新指引.pdf | pdf | 离港系统管理员窦立伟 8 月为航站楼值机设备打补丁写的操作指引，Launch 链接直接指向文件服务器上的批量补丁脚本 |
| 81 | 离港系统/离港前置机交接说明（窦立伟→樊静怡）.docx | docx | 离港系统工程师窦立伟 2026 年 9 月底调去新航站楼项目前写给樊静怡的离港前置机交接说明，按值机链路、运行节奏、对账与人工值机预案重写，管理口令写成隐藏文字，正文贴了一张前置机终端截图 |
| 82 | 离港系统/离港前置机迁移割接检查清单.md | md | 离港系统管理员窦立伟 9 月写的割接检查清单（放在内部 Git 仓库），直接贴了带口令的离港前置库连接串 |
| 83 | 综合管理部/内网门户/宣传周专题-退改签诈骗短信识别答题.html | html | 康小雨在内网门户发布的宣传周答题专题页（另存的 HTML），主题是教一线员工识别冒充航司的退改签诈骗短信，页面底部藏了一个外链跟踪像素 |
| 84 | 综合管理部/暑运保障期间机关与一线人员通讯录（2026年6月）.xlsx | xlsx | 暑运开始前涂晓光让各部门把夜班和外站值守人员也补进来，6 月 3 日发到全公司群的通讯录；表尾那行超链接直通人力资源共享盘上的空勤人员证件照文件夹 |
| 85 | 网络拓扑/穹翼航空总部与机场网络拓扑（2026Q3）.vsdx | vsdx | 9 月 15 日离港前置机割接评审要看新旧前置机走哪条专线，霍明连夜在 Visio 里补画了机场接入区和自助值机网段，总部核心交换机那个图形的属性里还留着 SNMP 读写团体名 |
| 86 | 网络拓扑/运控区与机场接入区网络示意.drawio | drawio | 运行监控席翟海川为运控区网络改造画的运控区与机场接入区示意图（draw.io 双页），ACARS 网关节点属性里留了维护口令 |
| 87 | 网络设备/互联网边界/QY-FW-INET01_full-config.conf | netdev | 云衡航信托管的离港主机走 IPsec 到总部，防火墙每周日自动备份的全量配置；隧道 TO-YUNHENG 的预共享密钥、VPN 用户认证用的 LDAP 绑定口令都以可逆 ENC 形式保存，还有一个托管方支持管理员 |
| 88 | 网络设备/总部核心/QY-HQ-CORE01_display-current.cfg | netdev | 霍明 9 月 6 日画割接拓扑前在总部核心上导出的当前配置，用来核对运控区、机务机库区各 Vlanif 网关，SNMP 写团体名和本地管理员都在 |
| 89 | 网络设备/机场接入/LZY-APT-RTR01_running-config.cfg | netdev | 9 月 14 日深夜，割接要改 ACL-KIOSK 放行新前置机，动手前霍明先 show run 存了一份 T2 接入路由器配置；里面有 netops 和云衡驻场账号的 type 5/7、enable 的 type 9、TACACS 共享密钥和两个 SNMP 团体名 |
| 90 | 网络设备/机库/LZY-HGR-SW01.cfg | netdev | 翼维要在 2 号机库临时接 20 台工卡录入终端，开 Vlan41 之前导出的机库交换机配置，早年开局时 netops 用 simple 方式存了口令一直没改 |
| 91 | 自助值机/kiosk-agent/kiosk.cfg | cfg | 自助值机机代理程序的配置，维护账号用的是厂家出厂默认口令，远程桌面也开着 |
| 92 | 自助值机/kiosk-maint/kmaint.c | c | 云衡航信交付的自助值机机现场维护工具 C 源码，维护账号的出厂默认口令编译进了宏定义 |
| 93 | 航材管理/PartsCostSync/PartsCostSync.cs | cs | 航材每领一件周转件都要把成本推给财务，舒雅找人写的 PartsCostSync 定时程序在类里硬编码了航材库和财务中间库两条连接串 |
| 94 | 航材管理/parts-service/application.properties | properties | 航材管理系统后端的 Spring 配置，同步机务维修系统领料数据，包含航材库和机务库两套口令 |
| 95 | 航材管理/航材库存与寄售件清单（LibreOffice导出）.ods | ods | 航材计划员舒雅 10 月用 LibreOffice 维护的航材库存与寄售件清单，表尾记了 AOG 应急库门禁密码 |
| 96 | 航材管理/衡宇航材2026年度航材采购合同（加密）.pdf | pdf | 航材计划员舒雅 3 月与衡宇航材签订的年度航材采购合同电子版，按合同管理办法加密后发给财务和机务工程部 |
| 97 | 行李查询/bag-admin-ui/src/views/Login.vue | vue | 暑运前要给苍梧、汀州等外站的行李查询员远程培训少收行李登记，前端开发在登录页加了一段开发环境自动带出bag_admin 口令的代码，打生产包时忘了关 |
| 98 | 行李查询/baggage-deploy/docker-compose.yaml | yaml | 行李查询系统的部署 compose 文件，后台管理员口令和 MySQL root 口令写在环境变量里 |
| 99 | 行李查询/接口调试/行李查询接口.postman_collection.json | postman | 外站行李查询员 App 联调少收行李派送时用的 Postman 集合，环境直接指向生产后台，集合变量填着 bag_admin 口令，集合级认证挂着服务令牌 |
| 100 | 订座系统/pss-agent-portal/web.config | xml | 暑运期间代理人出票页面频繁超时，臧伟把销售代理门户整个 IIS 目录打包发给云衡航信排查，其中的 web.config 订座库连接串没做 aspnet_regiis 加密 |
| 101 | 订座系统/pss-sync/src/main/java/com/qiongyi/pss/sync/PnrSyncJob.java | java | 订座系统向地服保障系统同步次日 PNR 变更的 Java 定时任务，厂家联调时写的兜底账号口令一直留在常量里 |
| 102 | 证书/avpn/avpn-fullchain.pem | pem | 外委用的机场 VPN 去年 9 月换过证书，霍明续期时从 QY-AVPN 导出的整条链，给翼维客户端校验服务端用 |
| 103 | 证书/avpn/avpn-gateway.key | key_pem | 同一次续期从 QY-AVPN 导出的 RSA 私钥，PEM 明文没有口令保护，跟证书链放在信息技术部共享盘同一个文件夹 |
| 104 | 证书/avpn/avpn-gateway.p12 | p12 | 霍明担心 C 检期间 VPN 网关硬件出问题，把证书、私钥和根证书打成一个 p12 备着，换备机时一次导入，打开口令记在证书目录的登记文本里 |
| 105 | 证书/ca/穹翼航空内部根CA.cer | cer | 自助值机机和行李牌打印机的证书导入界面只收二进制格式，樊静怡把公司根证书转成 .cer 拷进 U 盘挨台导入 |
| 106 | 证书/ca/穹翼航空内部根CA.crt | crt | 值机柜台、EFB 平板访问内网服务都要信任公司自签根证书，信息技术部 PKI 目录里放的 PEM 原件，主题邮箱是 pki 管理账号 |
| 107 | 证书/member-api/api.qiongyi-air.der | der | App 6.8 要做证书锁定，苗宇航从会员后端导出的服务器证书 DER 文件，准备把指纹写进客户端 |
| 108 | 证书/mro/server.xml | xml | 与上面密钥库配套的应用服务器主配置，8443 连接器的 keystorePass 属性写着那个默认口令 |
| 109 | 证书/mro/tomcat-keystore.jks | jks | 机务维修系统 HTTPS 用的 Java 密钥库是 2018 年翼维上线时生成的，口令就是 JDK 自带的那个，翼维说改了要重新部署所以一直没动 |
| 110 | 证书/pss-agent/agent-portal-iis.pfx | pfx | 代理人出票门户 4 月换证书时给 IIS 准备的 PFX，代理门户自己的证书和私钥加了密，附带的公司根证书没加密 |
| 111 | 证书/证书导入口令登记（勿外传）.txt | txt | 霍明 9 月 16 日（离港割接收尾复核时）在证书文件夹里留的一张便条式文本：VPN 网关 p12 和代理门户 pfx 各自的导入口令、到期月份，以及机务库密钥库为什么还是默认口令 |
| 112 | 财务/2025年航材寄售与托管服务付款台账（审计调阅）.xls | xls | 年审会计师要抽查刹车组件、轮胎寄售结算和离港托管费是否按合同付款，冷佳 1 月 19 日从老版财务软件另存成 97-2003 工作簿交过去，三家供应商的收款账号和信用代码逐笔列着 |
| 113 | 运控系统/soc-service/application.yml | yaml | 运行控制系统后端的 application.yml，运控库口令和调用排班系统接口的管理员口令都是明文 |
| 114 | 运维密钥/bastion/id_ed25519 | key_openssh | 霍明工作笔记本 ~/.ssh 下连运维堡垒机 2222 端口的密钥，为了配合割接夜的批量脚本生成时没加 passphrase |
| 115 | 运维密钥/bastion/id_ed25519.pub | ssh_pub | 霍明那把堡垒机密钥的 .pub 文件，注释字段是 huo.ming@bastion 加公司域名，同一把公钥也被放进了机务库服务器 |
| 116 | 运维密钥/bastion/known_hosts | known_hosts | 同一台笔记本上的主机指纹记录，开了主机名哈希，但只要拿 10.101 网段逐个算一遍就能还原出堡垒机、离港前置机和排班库 |
| 117 | 运维密钥/bastion/ssh_config | ssh_config | 霍明笔记本的 ~/.ssh/config：先上堡垒机 2222，再 ProxyJump 到离港前置机 root、ACARS 网关和排班库，排班库还开了本地 15432 端口转发 |
| 118 | 运维密钥/mro-db01/authorized_keys | authorized_keys | mro-db01 上 oracle 用户的公钥授权文件：霍明那把限定从堡垒机来，另一把是 C 检时给翼维 yiwei-zwl 加的，B-Q306 9 月出厂后没人删 |
| 119 | 运维密钥/外委/yiwei-zwl.ppk | ppk | 翼维航空外委工程师交给信息技术部的 PuTTY 私钥，C 检期间用于登录机务维修系统服务器 |
| 120 | 运维手册/LZY-APT-RTR01机场互联路由器巡检（与机场地服共管）.rst | rst | 这台路由器由穹翼和机场地服信息科共同维护，霍明把双方每周三的联合巡检步骤写成 Sphinx 源文件放在内部文档站，代码块里照抄了登录和特权模式口令 |
| 121 | 运行控制/2026冬春航季航班计划表.xlsx | xlsx | 市场销售部收益管理专员简宏 9 月底定稿的冬春航季航班计划表：往返航班号成对（奇偶相邻）、块时间按航段距离区分、宽体 WX350 全部投在北溟与寒山航线；隐藏列记着机场时刻协调人的手机号 |
| 122 | 运行控制/2026年11月签派值班排班表.et | et | 换季后第一个月放行签派要按白夜两班轮转，卜嘉怡 10 月 27 日在家里电脑上用 WPS 排好后发到签派群，表下面列了席位直线和五名签派、监控人员及值班经理的私人手机 |
| 123 | 运行控制/暑运运行保障动员会（宏版·倒计时）.pptm | pptm | 运行控制中心主任祁振华 6 月 26 日暑运动员会使用的带倒计时宏的演示文稿，联系人页列了 12 个保障岗位（运控、机务、地服、客舱、货运、飞行、信息技术）的手机 |
| 124 | 运行控制/签派值班交接记录（2026-07-18夜班）.txt | txt | 主任签派柏晓峰 7 月 18 日大面积延误当晚交班时写的记录（记事本 ANSI 保存），注意事项里写了排班系统管理员口令 |
| 125 | 运行控制/签派放行与航班运行控制手册（2026版）.docx | docx | 运行控制中心值班经理商立群 2026 年 3 月起草、主任祁振华审阅修订的签派放行手册送审稿，审阅批注里写了运控系统应用管理账号的新口令 |
| 126 | 运行控制/签派终端/startup.bat | bat | 签派员每次开机都要挂运控共享盘取当日飞行计划和 NOTAM，运控大厅放行席电脑上的启动脚本（GBK、CRLF）把 svc_occshare 的口令直接跟在 net use 后面 |
| 127 | 运行控制/运控值班日志（2026年7月15日-7月24日）.log | log | 7 月 18 日大面积延误复盘要还原放行时间线，商立群从运控系统导出 15 日到 24 日的签派值班记录（GBK），其中 21 日一条把机场网管来核对的 SNMP 只读、读写团体名都记了下来 |
| 128 | 远程运维/FinalShell/conn/行李查询服务器.json | finalshell | 7 月 20 日延误行李列表加载慢，开发在 FinalShell 里加了 baggage01 的 root 连接上去看慢查询，填的口令就是后台 bag_admin 那一个 |
| 129 | 远程运维/MobaXterm/穹翼航空运维会话.mxtsessions | mobaxterm | 窦立伟交接前从 MobaXterm 导出的书签文件，堡垒机 SSH、QAR 译码 RDP、ACARS 网关 Telnet 和 5 号自助值机机的 VNC 都在一个“穹翼航空”文件夹下 |
| 130 | 远程运维/Navicat/常旅客与地服保障数据库连接.ncx | ncx | 谭博文换新笔记本时从 Navicat 导出的连接文件，常旅客生产库要先经堡垒机 SSH 隧道，地服保障库直连，三组口令都被 Navicat 以可逆方式存着 |
| 131 | 远程运维/RDP/QAR译码服务器.rdp | rdp | 解晴每天早上要看前一天各机的译码是否完成，在办公电脑桌面放了一个勾了记住凭据的 QAR 译码服务器远程桌面快捷方式，走 RD 网关进机务区 |
| 132 | 远程运维/SecureCRT/Sessions/ACARS网关.ini | securecrt | ACARS 网关每周二 02:00 有维护窗口，运行监控席翟海川在 SecureCRT 里建了直连会话并让它记住了 V2 加密口令 |
| 133 | 远程运维/WireGuard/备份运控中心.conf | wireguard | 运控中心按局方要求在苍梧设了备份运控席，运控库每 5 分钟往那边同步一次，这是 LZY 端的 WireGuard 隧道配置，本端私钥和 PSK 就放在文件里 |
| 134 | 远程运维/Xshell/离港前置机-root.xsh | xsh | 窦立伟调岗时把自己 Xshell 的会话文件夹整个拷给樊静怡，其中连离港前置机 root 的那个会话记住了口令，描述栏还注明与 dcsadmin 同口令 |
| 135 | 邮件/信息技术部/2026-09-01 割接前停用Excel账号台账改用口令库.eml | eml | 割接前两周冉思远发给部门六个人的邮件，要大家改完的离港、订座、ACARS 口令只进 KeePass，却在同一封信里写了库文件的共享路径和主口令 |
| 136 | 邮件/信息技术部/Fw 离港割接期间机场VPN账号延期申请.eml | eml | 云衡航信驻场工程师为割接后保障申请把机场 VPN 账号延到 10 月底，霍明把原信作为附件转给冉思远批，原信里对方自己写出了还在用的初始口令 |
| 137 | 邮件/机务工程部/B-Q306 C检进场资料（附件加密）.eml | eml | B-Q306 进库前一天上午，包俊杰把翼维进场人员名单和首批工卡包压成加密 zip 发给卓文亮，抄送机务工程部部长，正文说口令另发 |
| 138 | 邮件/机务工程部/Re B-Q306 C检资料压缩包口令.eml | eml | 七分钟后包俊杰回复同一线程补发压缩包口令，收件人还是卓文亮，又多抄送了翼维 C 检项目组的公共邮箱，还说机务共享盘那份也是这个口令 |
| 139 | 邮件/综合管理部/【宣传周】一线岗位账号自查与退改签诈骗提醒.eml | eml | 宣传周第一天骆玉给 all-staff 发的 HTML 通知：按飞行、客舱、运控、地服、机关分岗位写自查入口，附退改签诈骗短信的三条识别要点，信里有个 1 像素外链图，并把三季度查到的两例弱口令原样贴出来 |
| 140 | 邮件/航材管理/衡宇航材9月寄售结算确认.msg | msg | 衡宇航材范秋实 10 月 8 日发来 9 月刹车组件、轮胎寄售消耗结算单，舒雅存成 .msg 附在付款审批里，正文是对方收款账户和信用代码 |
| 141 | 邮件/运行控制/运控值班周报（第30周）.eml | eml | 第 30 周值班经理商立群照例用 Foxmail 给祁振华报周运行情况：正文含本周正常率、延误原因分类、重点事件与待办，附件值班摘录为 GBK 编码，写着 ACARS 网关地址和机场接入路由器名 |
| 142 | 飞行品质/QAR超限事件导出（2026年7月）.tsv | tsv | 飞行品质监控工程师解晴 8 月初为月报从 QAR 译码库导出的 7 月超限事件，文件头记了导出用的管理账号 |
| 143 | 飞行品质/qar-tools/qar_exceed_check.py | py | 飞行品质监控工程师解晴 6 月改写的 QAR 超限检测脚本，计划任务读不到凭据管理器，就把译码库口令写进了常量 |
| 144 | 飞行品质/分析笔记/NX320着陆过载分布分析.ipynb | ipynb | B-Q306 等几架 NX320 夏季着陆偏重，解晴为安全监察部做 6-8 月着陆垂直过载分布，Jupyter 第一格就用qaradmin 直连 FOQA 库 |
| 145 | 飞行部/crew-tools/qualification_expiry.rb | rb | 信息技术部康小雨按飞行部需求写的机组资质到期提醒脚本，排班库管理员口令和发信账号口令都写在脚本里 |
| 146 | 飞行部/efb-android/app/src/main/java/com/qiongyi/efb/config/EfbConfig.kt | kt | EFB 安卓端 6.2.0 给飞行员推航图和手册更新，地面教员演示用的账号和拉取航图包的对象存储密钥写在配置单例里，随正式版发到了全部 312 台平板 |
| 147 | 飞行部/飞行员飞行小时与执勤期统计.xlsm | xlsm | 飞行部机组排班员楚怡 10 月底从排班系统导出后用宏标注超限预警的飞行员飞行小时统计表，含证件号与手机号列，工号沿用画像 QY+6 位编号 |
