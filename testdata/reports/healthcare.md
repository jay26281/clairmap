# healthcare 行业测试语料生成报告（修复后）

单位：临澜市中心医院（简称临澜中心医院，三级甲等综合医院，主域名 `linlan-hospital.example`，内网 `10.121.0.0/16`）。
生成脚本：`testdata/generators/healthcare.py`（入口）与 `testdata/generators/healthcare/`（画像 `profile.py`、文件计划 `plan.py`、各格式生成模块 `g_*.py`）。
语料：`testdata/corpus/healthcare/`，只由脚本生成。本报告所列命令的输出均为修复完成后 `work/accept.py` 最终运行（`tmp/accept/healthcare/`）的实际结果。

本轮为**复核后修复**：复核结论见 `review/findings/healthcare.json`（抽查 108 个文件，blocker 3、major 10、minor 7），修复记录见第 5 节，验收结果见第 6 节，最终 `RESULT healthcare: ALL PASS`。

## 1. 规模与分布

- 文件 139 个（合计约 3.1 MB，下限 120 个、15 MB），单文件均小于 1 MB；埋设值 1265 个；`gaps` 6 条（xlsb、ppt、wps、dps、evtx、mdb，工具包无写入器）。
- 口令复用：23 组口令出现在 ≥ 2 个文件里（下限要求的 3 组、每组 ≥ 3 种格式远超），例如 `Llch@His2024` 出现在 docx / java / kdbx / log / png / properties / xlsx / zip 共 8 个文件，`Lis@2022` 出现在 c / docm / docx / eml / kdbx / odbc_ini / png / tar / vbs / xlsx 共 10 个文件，`Hsz@123456` 出现在 bmp / docx / eml / netdev / ps1 / sqlite / txt / xlsx，`Pacs#2023adm` 出现在 7z / eml / jpg / kdbx / log / pptx / yaml，接入交换机出厂默认口令改为虚构的 `Sw@Factory2024`（docx / eml / netdev）。
- 编码：GBK 5 个、UTF-16 3 个、CRLF 14 个。

按类别（括号内为格式与个数）：

| 类别 | 个数 | 格式 |
|---|---:|---|
| docx / docm | 7 | docx 6、docm 1（其中 1 个口令加密 docx） |
| xlsx / xlsm | 7 | xlsx 6（1 个 1132 行大表、1 个口令加密、1 个扩展名伪装为 .xls）、xlsm 1 |
| pptx / pptm | 3 | pptx 2、pptm 1 |
| 旧版与开放文档 | 8 | doc、xls、et、odt、ods、odp、rtf、ofd 各 1 |
| pdf | 5 | 含扫描件 1、AES-128 加密 1 |
| 图片 | 10 | png 4、jpg 2、bmp、tif、webp、gif 各 1（聊天 1、终端 3、登录页 1、表格 2、监控大屏 1、扫描件 1、便签 1） |
| 邮件 | 7 | eml 6（含 HTML 正文 2、附件 3、转发嵌套 1、纯文本 1）、msg 1 |
| 压缩包 | 10 | zip 3（嵌套、GBK 文件名、ZipCrypto 加密）、7z、rar、tar、tgz、gz、bz2、xz 各 1 |
| 结构化配置 | 12 | properties、yaml 2、json 2、ini 2、toml、xml、cfg、conf、env、plist |
| 日志 | 5 | log 5（每个 ≥ 200 行） |
| 源代码与脚本 | 16 | 15 种以上语言（java、py、ts、go、c、cs、php、rb、rs、kt、vue、sql、sh、ps1、bat、vbs 等） |
| 网络设备配置 | 4 | 华为 VRP、Cisco IOS、H3C Comware、FortiGate 风格各 1（设备型号全部为自造虚构型号） |
| 运维连接配置 | 6 | rdp、ovpn、WireGuard、ssh_config、tnsnames.ora、odbc.ini |
| 远程工具会话 | 5 | Xshell、SecureCRT、MobaXterm、FinalShell、Navicat |
| 开发工具导出 | 5 | har、Postman、OpenAPI、ipynb、Terraform |
| 密钥与证书 | 13 | crt、cer、pem 私钥、fullchain.pem、der、p12、pfx、jks、OpenSSH 私钥、known_hosts、authorized_keys、ppk、kdbx |
| 其他 | 其余 | txt、md、adoc、rst、无扩展名、csv、tsv、二进制参数文件、mht、html、reg、vsdx、drawio、sqlite |

埋设值按实体类型（22 种全部 ≥ 3 个）：person 217、ip 165、credential 152、account 133、phone 99、id_card 70、organization 60、department 55、host 50、email 41、url 39、access_key 24、domain 24、bank_card 22、password_hash 21、cidr 20、connection_string 19、business_system 15、uscc 12、mac 11、certificate 11、private_key 5。

7 种风险各自声明的文件数：plaintext_credential 96、password_reuse 72、privileged_account_exposure 34、default_or_weak_password 21、sensitive_hidden_content 17、bulk_pii_exposure 16、external_reference_honeytoken 13（全部 ≥ 4）。

28 个结构特征声明的文件数（28 项全部 ≥ 1）：attachment 4、comment 8、doc_properties 28、embedded_image_ocr 4、extension_mismatch 1、external_image 3、external_template 1、gbk_filename 1、hidden_column 2、hidden_row 2、hidden_sheet 4、hidden_slide 2、hidden_text 3、image_only_pdf 1、key_path_config 15、large_table 1、macro_flag 3、merged_cells 12、multi_row_header 2、nested_archive 1、non_utf8_encoding 8、password_required 9、pdf_launch_action 1、pdf_uri_action 2、revision 3、speaker_notes 4、unc_path 9、very_hidden_sheet 1。

## 2. 验收命令的实际输出（accept.py 最终运行，日志在 `WS/tmp/accept/healthcare/`）

1. `python testdata/generators/healthcare.py`（PYTHONHASHSEED=1）：退出码 0，生成 139 个文件，用时 44.9 秒；末尾自检输出“数量与篇幅下限：全部满足”（files=139，docx=7，xlsx=7，xlsx_large=1，pptx=3，pdf=5，images=10，configs=12，logs=5，code=16，code_langs=15，mail=7，archives=10，netdev=4，netdev_vendors=4，opsconn=6，keys=12，devtools=5，remote=5，planted=1265，reuse_groups=23，gbk=5，utf16=3，crlf=14）。
2. `python -m fmtkit.validate ../corpus/healthcare --strict`：退出码 0。汇总行：`汇总：文件 139 个（3071.4 KB），埋设值 1265 个：已核验 1265（其中依据 ocr_text 83）；错误 0，警告 0。通过`。没有使用 `--allow-incomplete` 等宽松参数。与基线对比：`baseline/validate-healthcare.txt` 的 24 个错误（全部为 risk 标签错标）→ 现在 0。
3. 确定性：分别在 `PYTHONHASHSEED=1` 与 `PYTHONHASHSEED=2` 下生成，两次都退出码 0；`共 140 个文件，不一致 0 个。两次生成一致`。
4. `winpath_check`：`路径检查：文件与目录 224 个，压缩包成员 30 个，问题 0 个。通过`。
5. `coverage --markdown` 中本行业一行：`| healthcare | 139 | 1265 | 6 | 2816.6 | 100 | 7 |`，即 100 个“支持”与“部分支持”条目全部覆盖（支持但未覆盖 0），7 种风险全部非 0，ir.md 结构触发表里本行业所有行均非 0（“没有任何文件触发的结构（0）：无”）。
6. `windows_check` 两张汇总表见第 6 节（⑥ 原样运行失败 2、跳过 3，均为本机环境原因；⑥b 包装运行失败 1，其余失败 0）。
8. `check_findings`：`healthcare.json：抽查本行业文件 108 个；blocker 3、major 10、minor 7；问题 0 个，提示 0 个。通过`。

最终：`RESULT healthcare: ALL PASS`。

## 3. 抽查记录（第 9 项，修复后重新抽查）

重点抽修改过的文件，覆盖 docx、xlsx、pdf、图片、邮件、配置各至少 1 个；图片用 Read 看图（tif 用 manifest 的 `ocr_text` 验证，它是图片文字的标准答案）。

| 类型 | 文件 | 结论 |
|---|---|---|
| 图片（重绘） | `截图/出院患者信息导出Excel截图.tif` | ocr_text 与真实导出文件同构：同一窗口标题与工作表名，A–F 列（序号/住院号/病案号/姓名/性别/年龄）与 X2 前 9 行逐格一致（严国浩 ZY202409180502…），X2 中隐藏的身份证列（G 列）不在截图可见范围，finding-11 的“同一文件两种形态”消除 |
| 图片（看图） | `截图/信息科运维群聊天记录_20241016.png` | Read 打开：中文为真实字形，zip 解压口令、HIS 库口令、账号地址都在气泡里，“群里别发口令”的对话与口令库场景呼应 |
| 图片（看图） | `扫描件/医疗设备厂商远程维护授权书.jpg` | Read 打开：倾斜扫描质感、红章、康桥医疗 USCC、kq_service 账号与初始口令、设备地址 LLCH_CT02JZ 与 VPN 域名齐全，与合同附件三、防火墙 VPN 日志互相印证 |
| 图片（OCR） | `扫描件/门诊处方笺扫描件_20241016.pdf` | 两张处方金额、用法用量合理；年龄按实岁：严栋旭（身份证出生 1960-01-10）2024-10-16 写 64 岁，覃茜婵（1966-11-25）写 57 岁——原“差一岁”样本已自洽 |
| pdf | `报告/检验报告单_ZY202410150213.pdf` | 患者为男性慢阻肺患者（汤文刚，80 岁），白细胞/中性粒/CRP 升高与诊断吻合；住院号与文件名一致且入院日自洽 |
| pdf | `报告/2024年第三季度医保基金使用自查报告.pdf` | 18 行违规类型按比例随机分布（不再 6 类轮转）；正文“46 份 38.4 万、三类合计 37 份约 28 万元占 72%”，节选说明句“金额最大的 18 份合计 112002.26 元、占 29%”由实际合计计算写入，量级自洽 |
| xlsx | `数据导出/2024年10月出院患者信息导出.xlsx` | 1132 行覆盖 2024-10-01 至 10-31 全部 31 个出院日期，导出说明注明“共 1132 人”；身份证列隐藏 |
| xlsx | `财务/2024年10月医保结算对账单.xls` | 64 行结算日期分布在 10-02 至 10-30（在“对账周期 2024-10-01 至 2024-10-31”内）；与导出表 64 名共同患者的“医疗总费用”逐行一致 |
| xlsx（加密） | `加密文件/医务人员执业注册信息表（加密）.xlsx` | 口令可解；类别与科室全部相称（口腔→口腔科、中医→中医科/康复医学科、护理→各科室）；延续注册间隔恰为 1826/1827 天的 1~4 倍 |
| docx（加密） | `加密文件/2024年第四季度绩效分配方案（加密）.docx` | 明细表岗位排序正确：科长周建华基础绩效 8710 > 副科长沈立 7600 > 工程师何俊峰 4710 > 数据统计分析师程欣怡 4650，工资卡号与工资明细 PDF 一致 |
| pdf（加密） | `加密文件/2024年10月工资明细_信息科.pdf` | 岗位工资/薪级工资按同一系数表：周建华 5300/3210 > 沈立 4700/2790 > 普通工程师 3200/1860 |
| 邮件 | `邮件/RE：云衡厂商远程维护VPN账号申请.msg` | Message-ID 为 `<9C4F7A2E15D80B36.4E21A8C7@linlan-hospital.example>`，无工具前缀；附件中的 VPN 账号口令与 ovpn、堡垒机日志一致 |
| 配置 | `系统配置/自助机/kiosk.ini` | GB18030+CRLF；银联前置 FrontIp=10.121.30.31（注释写明与 2024-10 迁移后的医保前置 10.121.30.21/22 无关）；维护热线 0659-86128021 |
| 配置 | `系统配置/互联网医院/sms-gateway.json` | AppKey/AppSecret 与开通邮件、评审纪要、.env 同为一组（1b292c38…/fedaf6af…） |
| 会话 | `远程运维/会话/HIS数据库连接导出.ncx` | SettingsSavePath 为 `C:\Users\tangxue\...`（导出人唐雪），无工具默认用户残留 |
| 日志 | `日志/HIS应用服务器/his-app01_2024-10-15.log` | 13 种“科室 医师”配对全部与画像出诊关系及门诊挂号 CSV 一致 |
| 日志 | `日志/集成平台/hl7-mllp-gateway_2024-10-16.log` | ADT→PACS,RIS,EMR、ORU→HIS,EMR、ORM→PACS,EMR，路由方向符合集成平台业务 |
| 源码 | `源码/HIS/patch_20241016_create_readonly_user.sql` | 头注释写明“重置既有账号 his_stat 口令并回收 select any table”，正文为 alter user / revoke / grant 序列，与 2023-06 即在使用该账号的导出脚本不再矛盾 |

对全部文件抽取文本扫描占位文字（lorem ipsum、测试测试、xxx、此处省略、示例文本等）命中 0 处；`checks.selfcheck` 核对场景不重复、加密文件口令均有“用于打开 <路径>”的载体。全语料抽取文本与 ocr_text 中搜索真实设备型号与厂商口令（CE6881、FG-600E、FG600E、ISR4331、S5130、Huawei@123）与真实区号邮编（0573、315899）均无残留（命中的 `0573` 均为手机号/身份证号/住院号内部的随机数字子串）。

## 4. 与作者版本的差异（修复之外顺带改动的部分）

- 真实厂商痕迹清除：设备型号与 `Huawei@123` 出厂口令、`0573`/`315899` 区号邮编（见修复记录 healthcare-10、-15）。
- `g_logs.py` L2 值班日志：迁移记录中的“新前置机 10.121.30.12”改为 10.121.30.21（原与迁移方案、路由器 ACL 矛盾）。
- 埋设类型修正：D6 短信 AppKey/AppSecret 由 credential 改为 access_key（与其他三处一致）；C6 `my.cnf` 与 S1 Java 源码中以 host 类型埋设的 IP 改为 ip；R5 tnsnames 删除 SERVICE_NAME 上类型不符的 connection_string 埋设（value 与文件一致但类型不是连接串）。
- DV4 ipynb：fmtkit 把测试标记写进 metadata 的固定键 `"lcbnk"`（默认用户缩写），替换为 `"his_stat_room"`；测试标记本身仍在第一个 markdown cell，不影响任何检查。
- F1 患者池锚点：性别化姓名池改变了患者池的随机序列，`profile._ensure_anchor()` 保证文件名中的住院号 ZY202410150213 仍存在（对齐一名 10-15 入院的男性慢阻肺患者，其余字段不变）。
- S11 `DoctorLogin.vue` 整体重写（总控在 12 行业跨行业扫描后完成，判断依据见第 5 节跨行业表）：不再沿用 government 的 Login.vue 组件模板，结构、类名、变量名、CSS 全部换为本行业自己的写法；埋设值不变，manifest 中该文件的 4 条 planted 的 `where` 同步更新（`data().doctor.doctorAccount 预填值` 等）。本次改动后重新生成并重跑了第 1–6、8 项验收，第 2、6 节的数字已按最终结果更新（validate 3071.4 KB、coverage 2816.6 KB）。

## 5. 修复记录

### 5.1 findings 逐条（severity / 处理 / 改动 / 验证）

| id | severity | 处理 | 改了什么（脚本文件与函数） | 怎么验证的 |
|---|---|---|---|---|
| healthcare-01 | blocker | 已修 | `plan.py`：I7、I10、C5、S2、S15、MS1 六个声明 `unc_path` 且含真实 UNC 埋设的文件补 `external_reference_honeytoken`；MS1 的 UNC 埋设按新工具包改为原值 url 类型 | manifest 抽查 6 个文件 risks 均含 EXT；validate 0 错误；risk_audit 的 EXT 类 `<` 为 0 |
| healthcare-02 | blocker | 已修 | `plan.py`：X6（his_cw 财务只读账号）与 S7（svc_sso 域服务绑定账号）删除 `privileged_account_exposure` | manifest 中两文件 risks 仅剩 PC；validate 0 |
| healthcare-03 | blocker | 已修 | `plan.py`：K9（bcrypt 加密 OpenSSH 私钥）删除 `plaintext_credential`，risks 留空（finding 给出“改 password_reuse 或留空”两种，选留空：validate 不解 bcrypt 私钥，标 PR 会被误判为无复用） | manifest risks=[]、features 仍 password_required；validate 0 |
| healthcare-04 | major | 已修 | `common.py` 新增性别化姓名池与 `person_name(rng, sex)`；`profile.make_patients`、`common.outpatients`、`g_sheet.py` x7/o3、`g_archive.py` a2/a5、`g_config.py` c11 全部改为“先定性别、按性别取名”（护士名单全为女性名） | 用姓名性别倾向字典（FEM/MAL 字符集）对 15 个含姓名+性别的文件自检：可疑 0 处 |
| healthcare-05 | major | 已修 | `g_sheet.py` x2：使用全部 OCT_OUT（1132 行），不再截断 | 解析工作表：1132 行，出院日期覆盖 10-01 至 10-31 全部 31 天；导出说明注明“共 1132 人” |
| healthcare-06 | major | 已修 | `profile.py` 新增 `patient_fee`/`patient_pay`（同一住院号唯一总费用，按险种拆分）；x2、x4 共用；x4 改为均匀取样覆盖全月、结算日期=出院后 0~2 天；`g_ops.py` dv4 的 TOTAL_FEE 同源 | X4 与 X2 的 64 名共同患者费用 64/64 一致；结算日期 10-02~10-30 全部落在对账周期内；DV4 输出与 X2 同值 |
| healthcare-07 | major | 已修 | `g_config.py` c10 改为 `key, sec = sms_keys()`，与 C8、M4、D6 同组 | 四处文本均含同一 AppKey/AppSecret；旧随机值 `bf292dbf…` 全语料无残留 |
| healthcare-08 | major | 已修 | `g_logs.py` l1：挂号行改为从 `common.CLINICS` 成组加权抽样（科室编号映射 `_dept_code`） | 日志中 13 种“科室 医师”配对全部合法，随机错配 0 |
| healthcare-09 | major | 已修 | `g_pdf.py` f5：违规类型按正文比例（17/12/8/4/3/2）加权抽样并随机分布；金额按类型量级区间；新增节选说明段，18 份合计 112002.26 元、占比由实际合计计算写入正文 | 类型序列非循环；正文与节选合计自洽（38.4 万、72%、29% 三个百分比互相吻合） |
| healthcare-10 | major | 已修 | `profile.py` DEVICES 改虚构型号 LL-CE-8800 / LL-FG-6000 / LL-RT-4300 / LL-S5300（保留“华为 VRP 风格”等风格描述）；`PW_SWITCH_ADMIN`→`Sw@Factory2024`；`g_ops.py` n3 注释、n4 model、ms2 形状数据与 `g_logs.py` l5 设备序列号同步 | 全语料抽取文本+ocr 搜索 CE6881 / FG-600E / FG600E / ISR4331 / S5130 / Huawei@123：0 命中 |
| healthcare-11 | major | 已修 | `g_images.py` i5 按 X2 真实列集重绘：同窗口标题/工作表名/前 9 行，显示 A–F 六列，隐藏的身份证列不可见；risks 去 PII（截图内无身份类标识） | ocr_text 与 X2 明细逐格一致（见第 3 节抽查） |
| healthcare-12 | major | 已修 | `profile.py` 新增 `pay_grade`/`perf_of`/`quarter_perf` 岗位系数表（科长 > 副科长 > 科主任/高级 > 组长 > 一般）；`g_office.py` d8 用 quarter_perf，`g_pdf.py` f4 用 perf_of | F4 岗位工资 科长 5300 > 副科长 4700 > 普通 3200；D8 基础绩效 8710 > 7600 > 4710 > 4650；工资卡号两文件一致 |
| healthcare-13 | major | 已修 | `g_sheet.py` x7：类别按科室限定取值；延续注册到期=首次注册+1826/1827 天×n（按 2024-11 倒推 1~4 个完整周期）；姓名按性别 | 解析加密表：48 行类别-科室违规配对 0；间隔集合恰为 {1826,1827,3652,3653,5478,5479,7304,7305} |
| healthcare-14 | minor | 已修 | `common.py` outpatients：出生日期生成后按实岁重算登记年龄 | 处方 OCR：两处年龄与身份证出生日期、开方日期自洽（原差一岁样本已修复） |
| healthcare-15 | minor | 已修 | `profile.py` POSTCODE=369099、SWITCHBOARD=0659-86120000；`g_text.py` t9、`g_config.py` c5 的号码同步 | 全语料搜索 0573/315899：无区号邮编残留（仅随机数字子串） |
| healthcare-16 | minor | 已修 | `g_ops.py` ss5：`art.data.replace(b"C:\\Users\\lcbnk\\", b"C:\\Users\\tangxue\\")`；`g_mail.py` m7 传 `message_id` 字面量 | ncx 的 SettingsSavePath=C:\Users\tangxue\…；msg 的 Message-ID 为医院域名格式、无工具前缀 |
| healthcare-17 | minor | 已修 | `g_logs.py` l2：条目按时间排序后工单号按当日唯一分配（IT-24MMDD-NNN）；OA 卡顿模板拆为 3 类现象 × 多种处理动作；电话模板加变体；每天工单模板不放回抽样 | 52 个工单号无重复；原逐字重复的“OA 操作卡顿”两条不再出现完全相同句子 |
| healthcare-18 | minor | 已修 | `g_source.py` s12：由“创建账号”改为“重置既有账号口令并回收 select any table”（create user→alter user，变更台账措辞同步）；`plan.py` scenario 与 `g_logs.py` l2 的 10-16 条目同步；S2 的 2023-06 编写时间保持不变 | SQL 文本中 create user 0 处、alter user 1 处；三处时间线一致 |
| healthcare-19 | minor | 已修 | `g_logs.py` l3：转发目标按消息类型固定（ADT→PACS,RIS,EMR；ORU→HIS,EMR；ORM→PACS,EMR） | 日志中 4 类消息 54 条记录的转发目标全部符合业务路由 |
| healthcare-20 | minor | 已修 | `g_config.py` c5：银联前置 FrontIp→10.121.30.31，注释写明与医保前置 10.121.30.21/22 无关 | kiosk.ini 中 FrontIp=10.121.30.31；与迁移方案、路由器 ACL 无地址冲突 |

无“不改”的 finding：blocker 3、major 10、minor 7 共 20 条全部已修。

### 5.2 findings 之外顺带修复

- **baseline 的 24 处风险标签错标全部处理**（validate 基线 24 错误 → 0）：15 处贴在无外链文件上的 `external_reference_honeytoken` 去掉 14 个（根 CA 证书 crt/cer、fullchain.pem、yb-client.der/p12、esb-server.pfx、known_hosts、hosts、tnsnames、两张拓扑图、防火墙 VPN 日志、OFD 公文、ODP 培训课件）；停机公告 T9 补声明 `external_image` 特征保留 EXT（页面确实嵌 1×1 统计像素 img src）。9 处标识不足 10 个的 `bulk_pii_exposure`：8 个去掉（O1 应急预案、F1 检验报告单、F2 处方笺、T4 接口规范、T8 危急值登记、T10 报告查询页、DV1 抓包、DV4 Notebook——场景天然只涉及少数人或不含身份类标识）；MS4（PDA 离线缓存）改为补齐 14 名患者的身份证号与联系电话列，使 PII 真实成立（修复不是删除）。
- L2 值班日志迁移记录中的“新前置机 10.121.30.12”改为 10.121.30.21，与迁移方案、路由器 ACL、kiosk.ini 统一。
- 埋设类型修正：D6 短信密钥 credential→access_key；C6/S1 的 IP 由 host 改 ip；R5 删除类型不符的 connection_string 埋设（均为 risk_audit 的 T/P< 提示）。
- DV4 ipynb metadata 的工具默认键 `"lcbnk"` 替换为 `"his_stat_room"`。
- `profile._ensure_anchor()` 患者池锚点（见第 4 节）。
- 删除文件：无；改动路径：无（全部 139 个文件路径与底稿一致）。

### 5.3 风险标签逐文件复查

用 `work/risk_audit.py`（与 validate 同一套抽取器）对全部 139 个文件复查，最终 `>`（声明无内容）与 `<`（内容无声明）均为 0，`H?` 0。逐类结果：

- 去掉标签的文件 26 个：`external_reference_honeytoken` 去 14、`bulk_pii_exposure` 去 9（8 个 baseline + I5 截图改版后不含身份类标识）、`privileged_account_exposure` 去 2（X6、S7）、`plaintext_credential` 去 1（K9，risks 留空）。
- 补上标签的文件 6 个（healthcare-01，另 T9 补 `external_image` 特征以保留 EXT）。
- 机器判不了、人工逐个判断并**保留**的：`G?` 11 个——D5 与 I7（ybqz 为医保前置机管理员级系统账号及口令）、L5（防火墙日志记录了对 root/admin/oracle/sa 等高权限账号的爆破尝试，账号名暴露、凭据未泄露）、S12（以 SYSTEM 执行的 DBA 补丁，含 dba_* 视图查询）、N4（FortiOS super_admin 管理员口令哈希）、SS1/SS3/SS5（oracle / 堡垒机运维账号的远程会话）、DV2（互联网医院管理端管理员 ih_ops 口令）、K11（oracle 账号 authorized_keys）、K12（运维工程师服务器私钥）；`W?` 1 个——K8（jks 仍用厂商默认口令 changeit，弱口令词典未收录该值，人工确认成立）；`T` 4 个文件——N2 的 Cisco type 7 密文（可逆编码，行业惯例与 type 5 哈希一样归入 password_hash，明文在 note）与 SS1/SS3/SS4 的远程工具会话口令密文（同 finance-bank 等行业的同类文件），判断保留。
- 修改后 7 种风险的文件数（validate 与 coverage 双重核对）：PC 96、PR 72、PA 34、WK 21、HID 17、PII 16、EXT 13，全部 ≥ 4。

### 5.4 跨行业相似项（`review/cross-industry-evidence.json` 的 healthcare 条目，7 条全部处理）

| 路径对 | 判断 | 处理 |
|---|---|---|
| 远程运维/会话/MobaXterm.ini ≈ finance-bank MobaXterm.ini | 同一种文件格式自然相似（工具自身 INI 骨架；会话、地址、口令全不同） | 不改 |
| 源码/…/DoctorLogin.vue ≈ government Login.vue（场景相似度 0.70） | 修复会话初判“登录页骨架同源、桥段轻微模板痕迹”，只改写了注释文案。总控在 12 行业扫描后做行级比对，发现 91 行里有 33 行与 government 的 Login.vue 完全相同，相同的不是框架样板，而是自定义类名（`.login-card`、`.captcha-row`）、变量名（`formRef`、`needCaptcha`、`captchaUrl`、`refreshCaptcha`）和 CSS 数值——属于同一份组件模板各改业务字段，改判为“照抄换名” | 已重写（`g_source.py` s11，总控完成）：改为左右分栏布局（品牌区 + 登录面板）与 Options API 写法，类名、变量名、函数名、验证码阈值（失败 2 次后出现）、CSS 数值全部换掉；埋设值不变（测试医生账号与口令的预填、验证码绕过参数 `ih-dev-8817`、标题“互联网医院”）。重写后两文件相同行 23 行，只剩闭合标签与 `display: flex;`、`try {` 这类通用写法；validate 0 错 0 警，重新跑 accept.py 仍为 ALL PASS |
| 密钥证书/集成平台/truststore.jks ≈ finance-bank core_truststore.jks | 自然相似（信任库别名与 CA 主体各不相同） | 不改 |
| 密钥证书/集成平台/truststore.jks ≈ government dzzz-truststore.jks | 自然相似（同上） | 不改 |
| 系统配置/LIS/odbc.ini ≈ finance-bank odbc.ini | 自然相似（数据源、驱动、头注释不同） | 不改 |
| 远程运维/会话/PACS-Server.ini ≈ finance-bank coreapp01_root.xsh | 自然相似（SecureCRT 与 Xshell 是不同工具格式，内容无关） | 不改 |
| 网络设备/LLCH-CORE-SW01_display-current.cfg ≈ government LL-CORE-SW01_vrp.cfg | 同为 VRP 模板骨架（acl 3001、super password、snmp-agent 段落顺序一致）但网络对象全不同。`fmtkit.write_huawei_vrp` 的段落输出顺序在工具包内固定（super→ntp→acl→aaa→interface→snmp→extra→vty），不改工具包就无法调整段落顺序 | 判定为“同一种格式自然相似”，不改；两文件的 extra_lines、账号、ACL 对象、注释已全部不同 |

### 5.5 工具包缺陷与绕开（本轮新增 2 条；不改 `testdata/tools/`）

1. `write_navicat_ncx` 的 `SettingsSavePath` 固定写默认用户 `C:\Users\lcbnk`（`opsfmt.py` 的 `WIN_USER_DEFAULT`）。绕开：`g_ops.py` ss5 对 `art.data` 做字节替换为场景导出人 `C:\Users\tangxue\`（education/energy/securities 生成器同此做法）。建议：给写入器加 `win_user` 参数，默认值不再指向具体虚构单位缩写。
2. `write_ipynb` 把测试标记写进 metadata 的固定键 `"lcbnk"`。绕开：`g_ops.py` dv4 将该键字节替换为 `"his_stat_room"`（测试标记本身仍在第一个 markdown cell，不影响标记检查）。建议：键名改为中性（如 `"test_note"`）或允许传入。

此前报告的 5 条绕开（docm VBA 乱码假警告、.reg 的 UNC 埋设、JSON 反斜杠路径、login_screen 的 org 丢失、VRP SNMP 团体字密文）维持不变；其中 .reg UNC 与 p12 私钥两条已随工具包修正改回直接写法（MS1 现按原值埋设 UNC）。

## 6. 验收结果（第 7 节各项实际输出，含复核摘要）

第 1–6、8 项由 `python -I work\accept.py bundle tmp\accept\healthcare healthcare --findings` 一次运行完成，结果行：

```
[OK ] 2 validate --strict                                      rc=0 | 汇总：文件 139 个（3071.4 KB），埋设值 1265 个：已核验 1265（其中依据 ocr_text 83）；错误 0，警告 0。通过
[OK ] 3 determinism (seed 1 vs 2)                              rc=0 | 共 140 个文件，不一致 0 个。两次生成一致
[OK ] 4 winpath_check                                          rc=0 | 路径检查：文件与目录 224 个，压缩包成员 30 个，问题 0 个。通过
[OK ] 5 coverage (single industry)                             rc=0 | | healthcare | 139 | 1265 | 6 | 2816.6 | 100 | 7 |
[ENV] 6 windows_check (raw, informational)                     rc=1 | 合计 53 项：失败 2，跳过 3 | only host-environment failures
[OK ] 6b windows_check (normal-ACL temp dirs; pass criterion)  rc=1 | 合计 53 项：失败 1，跳过 3 | excluded environment failures (Edge): 1 | other failures: 0
[OK ] 8 check_findings                                         rc=0 | healthcare.json：抽查本行业文件 108 个；blocker 3、major 10、minor 7；问题 0 个，提示 0 个。通过
RESULT healthcare: ALL PASS
```

**windows_check ⑥（原样运行，informational）**：

| 检查 | 通过 | 失败 | 跳过 |
|---|---:|---:|---:|
| 7z | 0 | 0 | 1 |
| tar | 5 | 0 | 1 |
| openssl | 0 | 0 | 1 |
| sshkeygen | 4 | 1 | 0 |
| certutil | 6 | 0 | 0 |
| opc | 16 | 0 | 0 |
| gdi | 9 | 0 | 0 |
| edge | 0 | 1 | 0 |
| pdf | 5 | 0 | 0 |
| jet | 2 | 0 | 0 |
| richedit | 1 | 0 | 0 |
| 合计 | 48 | 2 | 3 |

跳过项（本机环境原因）：本机未安装 7-Zip；bsdtar（libarchive 3.5.2）不带 liblzma，解不了 LZMA/LZMA2 的 7z（由 7-Zip 检查覆盖，但本机同样没有 7-Zip，因此 7z 压缩包在本机没有交叉验证）；本机未安装 openssl。

**windows_check ⑥b（wc_run.py 包装，判定口径）**：

| 检查 | 通过 | 失败 | 跳过 |
|---|---:|---:|---:|
| 7z | 0 | 0 | 1 |
| tar | 5 | 0 | 1 |
| openssl | 0 | 0 | 1 |
| sshkeygen | 5 | 0 | 0 |
| certutil | 6 | 0 | 0 |
| opc | 16 | 0 | 0 |
| gdi | 9 | 0 | 0 |
| edge | 0 | 1 | 0 |
| pdf | 5 | 0 | 0 |
| jet | 2 | 0 | 0 |
| richedit | 1 | 0 | 0 |
| 合计 | 49 | 1 | 3 |

⑥b 中除 Edge 外失败 0；ssh-keygen 经包装（恢复临时目录 ACL）后 5 项全部通过。⑥ 原样运行的两类失败均为本机环境性失败：`ssh-keygen -y` 报 `bad permissions`（Python 3.12 的 tempfile 目录带 OWNER RIGHTS ACE，Win32-OpenSSH 拒绝）；`Edge 解码 webp：Edge 没有输出结果`（本机 Edge 无头模式对任何页面都不输出）。**Edge webp 解码在本机无法运行（环境原因），需要我方在正常 Windows 环境复验**；⑥ 与 ⑥b 的全部跳过项已在上面逐条列出原因。

**复核摘要**：`review/findings/healthcare.json` 由复核阶段按 `review-rubric.md` 独立产出，`check_findings` 抽查本行业文件 108 个（含 docx/docm 7、表格 8、演示文稿 4、pdf 5、图片 10 张全部看图、邮件 7、结构化配置 12、日志 5、源代码 9、网络设备 4、运维连接 5、密钥证书 8、开发工具导出 5、远程工具会话 5、压缩包 10），结论 blocker 3、major 10、minor 7，问题 0 个；本轮 20 条全部修复（见第 5 节），验收后最终 `RESULT healthcare: ALL PASS`。

**第 9 项抽查**：见第 3 节（重点抽修改过的文件，docx/xlsx/pdf/图片/邮件/配置均覆盖，图片 3 张看图 + 1 张以 ocr_text 核对）。

## 7. 没做到的地方与仍不满意的样本

- 本机没有 7-Zip 与 openssl，依赖它们的 windows_check 检查跳过；bsdtar 无 liblzma，7z 压缩包在本机没有交叉验证（语料中的 7z 由 `archive.seven_zip_py` 写出，格式本身受 fmtkit 自测覆盖）。
- Edge 对 webp 的解码在本机无法运行（无头模式无输出），webp 文件仅经 GDI+/抽取器验证，需我方在正常 Windows 环境复验。
- 姓名+性别的自检用“姓名性别倾向字字典”启发式（复同一套 FEM/MAL 字符集），不是权威姓名库；字典内的字均为单性别倾向字，结论“0 可疑”指字典可判定的部分。
- tif 图片无法用 Read 直接查看，用 manifest 的 `ocr_text`（绘制时生成的图片文字标准答案）核对内容；其余 9 张图片中 2 张用 Read 看图确认渲染。
- 本机没有 Office / WPS / Outlook / Visio / OFD 阅读器，doc、et、ppk、jks、kdbx、ofd、vsdx、msg 未用对应商业软件打开过，只经过工具包自带读取器、.NET OPC、Jet、RichEdit、Windows.Data.Pdf、ssh-keygen、certutil、GDI+ 的交叉验证。
- 口令复用组中短信 AppKey/AppSecret（4 处一致）自 D6 埋设类型改为 access_key 后不再计入 `mark_password_reuse` 的 credential 复用组统计（下限由其余 23 组满足）；四处数值的一致性由文本验证确认。
- 图片由本机 GDI+ 渲染，同一台机器上两次生成一致；跨机器不保证逐字节一致（工具包 README 已说明，确定性检查以内容一致为准）。
