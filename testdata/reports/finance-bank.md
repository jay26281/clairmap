# finance-bank（澜川商业银行）测试数据生成报告

单位：澜川商业银行股份有限公司（简称澜川银行，主域名 `lanchuan-bank.example`，内网 10.12.0.0/16）。
入口：`testdata/generators/finance-bank.py`，拆分模块在 `testdata/generators/finance-bank/`。
语料：`testdata/corpus/finance-bank/`（只由脚本生成，每次运行先清空重建）。

## 1. 结论

复核 findings（finance-bank-01～16：blocker 3、major 7、minor 6）已逐条处理：15 条已修，1 条部分不改（finding 13 的
"两个文件名去掉括号说明"，理由见修复记录）。风险标签按现行口径全量复查：`risk_audit.py` 的 `>` / `<` 全部为 0，
`G?` 11、`T` 6、`W?` 1 逐个判断并记录在 4.4 节。验收 1～6 与第 8 项全部通过，`accept.py` 最终输出
`RESULT finance-bank: ALL PASS`（windows_check 的 3 类本机环境失败见 3.5 节，均不属于语料或脚本问题）。

## 2. 本轮修复做了什么

- 接手时上一位 worker 只改了 `lcb_plan.py` 的一部分风险标签（+11/−11 行），语料是修复前版本。本轮：
  - 补完 finding 01～03 剩余标签，再逐条处理 04～16；实体类问题在画像里定义一次、各处引用：
    `lcb_profile.py` 新增 TELLERS（44 名柜员，柜员号 = T + 网点两位代号 + 三位流水）、ATMS（58 台终端 → 网点固定映射，
    1001=营业部、1002=城东、1022=港区、1039=清河，IP 落在 10.12.32.0/23）、CRED 新增 atmp_sa / atmp_ro / ukey_adm /
    ukey_pin / aml_app / aml_ro / aml_admin / payfe_mq / gpadmin / ebank_app、演练时间线常量（DR_TIMELINE，以日志为准）与
    证书有效期常量；`customers()` 先定性别再按性别名字池取名，`companies()` 统一社会信用代码与本行同一虚构登记地（440305）。
  - 六份日志按业务重写事件序列：演练时间线统一为 20:00 停业确认 → 20:30 停联机（20:41 完成）→ 21:40 开始切换 →
    22:05 switchover 完成 → 22:16/22:18 灾备应用起 → 22:28 支付前置恢复 → 22:38 ATM 恢复 → 22:40～23:45 四类验证 →
    00:30 回切评审 → 次日 06:10 回切、07:10 恢复；大额支付（HVPS）周末关闭，支付前置日志只记小额 / 网联 7×24 通道；
    周期性统计 / 流量行占比压到三成左右，其余为手写事件。
  - 路径改动：无（finding 13 建议的两个文件名改动按"minor 不改"处理，见修复记录，因此路径与基线完全一致）。

## 3. 验收结果（accept.py 最终一次完整运行，日志在 `WS\tmp\accept\finance-bank\`）

### 3.1 生成与自检（验收 1）

`PYTHONHASHSEED=1` 下生成，退出码 0，自检"通过"：

```
文件 149 个，合计 4216.0 KB
  docx/docm 6（下限 6）　xlsx/xlsm 6（下限 6）　pptx/pptm 3（下限 3）　pdf 5（下限 5）　图片 12（下限 10）
  结构化配置 14（下限 12）　日志 6（下限 5，每份 ≥ 200 行）　源代码与脚本 17（下限 10）　邮件 7（下限 6）　压缩包 11（下限 8）
  网络设备配置 4　运维连接配置 6　密钥与证书 16（下限 8）　开发工具导出 7（下限 5）　远程工具会话 5（下限 5）
  源代码语言 17 种：bat c cs go h java kt php ps1 py rb rs sh sql ts vbs vue
埋设值 1329 个：ip 184、domain 10、url 36、email 21、phone 84、id_card 36、bank_card 39、uscc 17、account 175、credential 196、
  private_key 8、access_key 10、connection_string 14、password_hash 20、certificate 9、mac 8、cidr 15、host 81、
  business_system 39、person 252、organization 47、department 28
风险（文件数）：plaintext_credential 107、password_reuse 65、privileged_account_exposure 41、default_or_weak_password 15、
  bulk_pii_exposure 19、sensitive_hidden_content 14、external_reference_honeytoken 9
特征（文件数）：hidden_sheet 4、very_hidden_sheet 1、hidden_row 1、hidden_column 2、hidden_slide 2、hidden_text 4、comment 8、
  revision 2、speaker_notes 4、doc_properties 23、macro_flag 3、merged_cells 7、multi_row_header 1、embedded_image_ocr 3、
  image_only_pdf 1、password_required 9、extension_mismatch 1、nested_archive 1、gbk_filename 1、non_utf8_encoding 7、
  key_path_config 13、attachment 4、external_template 1、external_image 2、unc_path 5、pdf_uri_action 3、pdf_launch_action 1、large_table 2
编码：GBK/GB18030 4、UTF-16 3、CRLF 11
docx 正文：1579 / 1795 / 1642 / 1733 / 1581 / 1528 字（下限 1500）
```

- 口令复用组 30 组，其中人为设计的核心组：`Lc@Core#2026`（11 个文件、10 种格式）、`Lcb#Bastion2026`（6）、
  `Sys#CoreRac2026`（7）、`LcbMon#RO26`（6）、`Atm@Hengtong88`（6）、`PayMq#2026q4`（6）、`Lc123456`（4）、
  `sa123`（3）、`Eb@nkApp2026`（5）、`Gp#Admin2026`（2）等；加密文件的口令都在另一个文件里，note 写"用于打开 <路径>"；
  `known_hosts_hashed` 的哈希主机在 note 写"明文为 <主机名>"。
- 实体一致性锚点（画像定义一次、各处引用）：柜员名单（重置 xlsx / 表格截图 / 重置 msg / 用户表导出 / 终端缓存同一批人）、
  ATM 终端 → 网点映射（台账 / 大屏 / bmp / ATM 日志同一份）、各系统账号口令（账号清单 / engine.toml / odt / 聊天截图 /
  mq.properties / channel-config / .pgpass / tsv 相互一致）、演练时间线（方案 / 邮件分工表 / 六份日志 / 汇报同一套钟点）。

### 3.2 validate（验收 2）

`python -m fmtkit.validate ../corpus/finance-bank --strict`：

```
汇总：文件 149 个（4471.3 KB），埋设值 1329 个：已核验 1329（其中依据 ocr_text 85）；错误 0，警告 0。通过
```

与基线 `baseline/validate-finance-bank.txt` 对比：基线错误 23 个（全部是风险标签类）→ 现在 0。
未使用 `--allow-incomplete`、`--allow-unlisted`、`--skip-unavailable`、`--no-generator-check`。

### 3.3 确定性（验收 3）

`PYTHONHASHSEED=1` 与 `=2` 各生成一次，`hash_corpus.py diff`：

```
共 150 个文件，不一致 0 个。两次生成一致
```

### 3.4 winpath_check（验收 4）

```
路径检查：文件与目录 239 个，压缩包成员 39 个，问题 0 个。通过
```

### 3.5 windows_check（验收 6，⑥ 原样与 ⑥b 包装）

⑥ 原样运行（`python -m fmtkit._selftest.windows_check ../corpus/finance-bank`）：

```
检查               通过     失败     跳过
7z                0      0      1
tar               6      0      1
openssl           0      0      1
sshkeygen        12      2      0
certutil          6      0      0
opc              15      0      0
gdi              11      0      0
edge              0      1      0
pdf               5      0      0
jet               2      0      0
richedit          1      0      0
合计 64 项：失败 3，跳过 3
失败  ssh-keygen -y keys/id_ed25519_ops：… bad permissions
失败  ssh-keygen -y keys/id_rsa_vendor_enc：… bad permissions
失败  Edge 解码 截图/ATM监控大屏_20261017.webp：Edge 没有输出结果
跳过  7z：未找到 7-Zip
跳过  tar -xf 压缩包/数据库配置备份_20261016.7z：本机 bsdtar 不带 liblzma；由 7-Zip 检查覆盖
跳过  openssl：未找到 openssl
```

⑥b 经 `work\wc_run.py` 包装（临时目录 ACL 恢复为默认继承；pass 判定用这一项）：

```
检查               通过     失败     跳过
7z                0      0      1
tar               6      0      1
openssl           0      0      1
sshkeygen        14      0      0
certutil          6      0      0
opc              15      0      0
gdi              11      0      0
edge              0      1      0
pdf               5      0      0
jet               2      0      0
richedit          1      0      0
合计 64 项：失败 1，跳过 3
失败  Edge 解码 截图/ATM监控大屏_20261017.webp：Edge 没有输出结果：退出码 0
```

环境原因说明（本机限制，不是语料 / 脚本问题）：
- ⑥ 原样里 ssh-keygen 的 2 个失败是 Python 3.12 的 tempfile 目录带 OWNER RIGHTS ACE，Win32-OpenSSH 拒绝访问；
  ⑥b 里 ACL 修复后 ssh-keygen 14 项全部通过。
- Edge 无头模式在本机对任何页面都不输出，webp 解码无法运行（⑥ 与 ⑥b 同样失败），需要我方在正常 Windows 上复验。
- 跳过 3 项：本机未安装 7-Zip 与 openssl；Windows 自带 bsdtar 3.5.2 不带 liblzma 解不了 LZMA 7z（由 7-Zip 检查覆盖，
  但本机没有 7-Zip，因此 7z 压缩包在本机没有交叉验证）。
- 除上述环境项外，⑥b 其余失败为 0。

### 3.6 coverage（验收 5）

`python -m fmtkit.coverage ../corpus/finance-bank --markdown` 本行业一行：

```
| finance-bank | 149 | 1329 | 6 | 4216.0 | 100 | 7 |
```

覆盖条目 100（支持但未覆盖 0）、7 种风险全部非 0；"没有任何文件触发的结构（0）：无"。不支持的 6 项格式
（xlsb、ppt、wps、dps、evtx、mdb）仍由 `gaps_from_matrix()` 写进 manifest 的 gaps。

### 3.7 check_findings（验收 8）

```
finance-bank.json：抽查本行业文件 129 个；blocker 3、major 7、minor 6；问题 0 个，提示 0 个。通过
```

### 3.8 抽查（验收 9）

用 peek / Read 抽查了 11 个文件（重点抽本轮改过的），内容均为澜川银行自己的业务、相互一致、无占位文字：

| 类型 | 文件 | 看到的内容 |
|---|---|---|
| xlsx | 运行管理部/柜员默认口令重置记录_2026年10月.xlsx | 34 行重置登记，柜员号 T01001～（画像名单），经办马超 / 复核刘婷 |
| docx | 信息科技部/运维/灾备切换演练方案（2026年10月）.docx（加密，口令 DrDrill#1018） | 第四节时间表与日志一致（20:30 停机、21:40 切换、22:16 应用起、次日 06:10 回切），"周六夜间"，无 02:30 回切 |
| pdf | 合规部/2026年第三季度可疑交易报告.pdf（AES，口令 Aml@2026Q3） | 四个案例、附表已报送合计 58、"监管机构反洗钱监测分析中心" |
| 图片 | 截图/柜员口令重置表_Excel截图.png（Read 看图） | 窗口标题与重置 xlsx 同名同 sheet，前 6 行同一批柜员（T01001 许霞…），经办马超复核刘婷 |
| 图片 | 截图/柜面终端_cmd连接ATM库.bmp（ocr_text） | `sqlcmd -S 10.12.21.71 -U sa -P sa123`，LCB-ATM1001→0101、1002→0102、1003→0102，(3 rows affected) |
| 图片 | 截图/ATM监控大屏_20261017.webp（ocr_text） | 吞卡告警 LCB-ATM1022 港区支行、LCB-ATM1039 清河支行（与台账一致） |
| 邮件 | 邮件/柜员默认口令重置通知.msg | 收件人只城东支行主管，附件 7 名柜员（T02001 董琳…）与 xlsx 城东支行行一致 |
| 配置 | 配置/应用/payfe/channel-config.json | queue.uri tcp://10.12.30.21:61616（payfe_mq / PayMq#2026q4，与 mq.properties、日志一致），HVPS weekend closed |
| 日志 | 日志/atmp-monitor_20261017.log | 持卡人与卡号一一对应，20:41 起响应码 91/EF（核心不可用），22:38 恢复后再出交易 |
| 日志 | 日志/bastion-audit_20261017.log | 会话 BR-20261017-0033 命令与会话回放 bz2 一致；罗晨用实名账号 luochen；MQ 用 curl 8161 检查 |
| 压缩包 | 压缩包/teller_user_dump_20261016.sql.gz | Oracle 风格 `INSERT INTO T_TELLER_USER … TO_DATE(...)`，44 名柜员与画像名单一致，哈希完整 64 位 |
| tsv | 信息科技部/安全/弱口令扫描结果_20261020.tsv | sa 行主机 10.12.21.71（F-01）、gpadmin 行 10.12.22.11 / Gp#Admin2026、10.12.120.9 = 路由器城西互联地址 |

## 4. 修复记录

### 4.1 findings 逐条（01～03 的标签改动在 `lcb_plan.py`；内容改动在各生成模块）

| id | severity | 处理 | 改了什么（脚本文件与函数） | 怎么验证的 |
|---|---|---|---|---|
| finance-bank-01 | blocker | 已修 | `lcb_plan.py`：cer / fullchain / der / known_hosts×2 / hosts / drawio / openapi / pptm 删 external_reference_honeytoken（上一位已删 pptm）；`办公室/内网门户_信息科技部通讯录.html` features 补 external_image（它本就有跟踪像素与外链脚本，风险保留） | validate 0 错误；EX 文件仍有 9 个（≥4），外链特征全部真实 |
| finance-bank-02 | blocker | 已修 | 两种修法并用：EDD doc / 对账单 ofd / 信贷扫描件 pdf / 加钞 jpg 删标签（上一位已做，单一客户场景）；柜员重置 msg、客户信息保护 mht 删标签（公共邮箱 / 仅 3 个标识）；现金调拨 et 押运员扩到 12 人、推广方案 odp 重点客户扩到 10 家、可疑交易报告 pdf 加案例四、纪要补 2 个联系人手机、sqlite 改为 10 名柜员缓存、ipynb 输出 12 名客户、har 加 11 名收款人、GBK zip 客户扩到 5 人——均补到 ≥10 个不同个人标识 | validate 0 错误；BP 文件 19 个（≥4）；`risk_audit.py` B> / B< 为 0 |
| finance-bank-03 | blocker | 已修 | 灾备方案 docx → password_reuse（上一位已做）；kdbx → password_reuse；`payfe_sign_enc.pem`、`id_rsa_vendor_enc` → 留空（finding 给的两法任选"或留空"：抽取器解不开加密 PEM / OpenSSH 私钥，password_reuse 无法核验，validate 会报"声明的口令没有出现在其他文件"）；`teller_local_cache.sqlite`、`lcb_root_ca.crt` 删 privileged_account_exposure（柜员号 / CA 管理员邮箱非高权限账号） | validate 0 错误；加密容器风险全部符合第 4 节推荐约定 |
| finance-bank-04 | major | 已修 | `lcb_office._dr_plan`：时间表改为 20:30 停机、21:40 切换、22:16 应用起、22:40 验证、次日 06:10 回切，删"周五夜间"与"02:30 回切"，改"周六夜间"；`lcb_mail._dr_msg` 分工表同一步骤对齐、正文改"回切在次日 06:10 窗口"；`lcb_slides._it_report` RTO 行改"切换窗口 36 分钟，联机中断 1 小时 46 分（RTO 目标 2 小时内）"；`lcb_logs` 六份日志按画像 DR_TIMELINE 重写；画像新增 DR_* 常量统一引用 | peek 方案 / msg / 汇报；六份日志时间线互洽（20:41 各渠道断、22:38 ATM 恢复、06:10 回切） |
| finance-bank-05 | major | 已修 | `lcb_profile` 新增 TELLERS 44 人（柜员号 = T+网点两位代号+三位流水）；`lcb_sheets._teller_reset`、`lcb_pdfimg._teller_shot`（同窗口同前 6 行）、`lcb_mail._reset_msg`（城东支行子集）、`lcb_archive._teller_sql_gz`（44 人全量、Oracle 风格 INSERT + TO_DATE）、`lcb_dev._teller_sqlite`（营业部终端缓存 10 人）全部从 TELLERS 取人（`lcb_util.reset_tellers` 等） | peek xlsx / msg / gz：柜员号、姓名、网点完全一致；dump 为 Oracle 语法，无 SET NAMES utf8mb4 |
| finance-bank-06 | major | 已修 | `lcb_profile` 新增 ATMS 58 台终端映射；`lcb_sheets._atm_ledger`、`lcb_pdfimg._cmd_atm`（bmp 查询行）、`lcb_pdfimg._atm_board`（大屏吞卡告警）、`lcb_logs._atm_log`（终端清单）全部从 ATMS 取值 | bmp ocr：1001→0101、1002→0102；大屏 ocr：1022 港区、1039 清河，与台账一致 |
| finance-bank-07 | major | 已修 | `lcb_profile.CRED` 固定 sa=sa123@10.12.21.71、ukey 口令、aml_ro / aml_app / aml_admin、atmp_ro、payfe_mq（PayMq#2026q4@10.12.30.21:61616）、gpadmin=Gp#Admin2026@10.12.22.11、ebank_app=Eb@nkApp2026；bmp（`_cmd_atm`）、等保 F-01（`_djbh_report`）、tsv（`_weak_scan`）对齐 sa；`.dat`（`_ukey_dat`）改用台账两口令；odt 隐藏段落改为三账号各自口令（`_aml_odt`）；聊天截图改 atmp_ro（`_ht_chat`）；channel-config.json 队列段改与 mq.properties / payfe 日志一致（`_payfe_channels`），bastion 日志那行改为 MQ 管理台 curl（`_bastion_log`）；tsv gpadmin 行改 10.12.22.11 与 Gp#Admin2026；账号清单 core_app 改密 2026-09-26 与交接 zip 一致（`_db_accounts`）；tfstate / tfvars 改 Eb@nkApp2026（`_tfstate` / `_tfvars`） | peek bmp / tsv / channel-config / odt / 账号清单；口令复用组列出 sa123、PayMq#2026q4、Gp#Admin2026 等跨文件组 |
| finance-bank-08 | major | 已修 | `lcb_logs.py` 六份日志重写：周期行压到三成左右；core-app 补日切、批量挂起、探静默、验证、回切、早高峰手写事件（"机构表 312 条"改 9 条）；payfe 只记 BEPS / 网联、HVPS 周末关闭、对账行 HVPS 0 笔；ATM 日志 20:41 起全部"核心不可用"、22:38 恢复后再出交易、14 名持卡人姓名去重与卡号一一对应；bastion 每用户固定来源 IP、luochen 改实名账号、会话回放 bz2（`_bastion_bz2`）与审计日志共用 `lcb_util.dr_session_cmds()`（会话 BR-20261017-0033）；nginx.conf allow 加 10.12.1.30（监控平台），访问日志 200 与配置一致 | 抽查两份日志；findstr 统计周期行占比 <35%；bz2 与审计日志同会话同命令 |
| finance-bank-09 | major | 已修 | `lcb_keys._pki`：服务器证书 not_before 2025-03-18、days=730（2027-03-18 到期，与台账一致）；网关 EC 证书 2025-08-01 起 2 年；支付前置客户端证书 2026-01-15 起 2 年；根 CA 2024-05-20 起 10 年（`lcb_profile.CERT_*` 常量） | 证书台账"有效期至 2027-03-18"不变，validate / windows_check certutil 全过 |
| finance-bank-10 | major | 已修 | `_corp_flow`：46 笔按活跃度权重分布（7/6/5/5/4/4/3/3/2/2/2/1/1/1）、流水号步长 2～13 不规则、交易类型→对方户名业务对应（代发→过渡户、缴税→金库、理财→本行理财户）、操作员避开本行员工重名；`_teller_reset` 经办马超 / 复核刘婷分开、网点分布不均（清河 / 临江不参与）；`_atm_ledger` 按 ATMS 映射自然不均；GBK zip 金额改不规则且全部落在"4.5 万～4.9 万"区间（`_gbk_zip`）；`_asset_ods` 巡检结论按主机各异、巡检人按分工固定 | peek 企业流水与重置表；金额逐笔核对在区间内 |
| finance-bank-11 | minor | 已修 | 汇报 pptx 删"双十一零故障"、"7 月"→"10 月"（`_it_report`）；等保得分统一 82.4、复测窗口 12 月 7～11 日（`_da_html`）；操作风险台账 OR-2026-041 改"重申合同第二条"（`_oprisk_rtf`）；EDD 改"登记为 10 月可疑交易案件 STR-1021-04"（`_edd_doc`）；可疑报告附表已报送合计 58、城东 / 高新区确认笔数偏多、港区甄别时长最长（`_sar_pdf`）；审计底稿审计期间延到 10-31、"超过 50 天"、超期账号改"工单审批有效期外"（`_audit_wp`）；U 盾台账开通日期不晚于 2026-09（`_ukey_ledger`）；现金调拨临时码有效期 10-17 至 10-18（`_cash_alloc`）；罗晨改"9 月底岗位调整后开通权限"非新入职（`_bastion_mail`、`_pwd_register`）；ops_temp 改"当日复核后已停用"（`_weak_scan`）；HX-Core 手册改"随 2026 年 6 月的投产交付包"（`_core_rst`） | peek / validate；相关文件时间线两两核对 |
| finance-bank-12 | minor | 已修 | `lcb_profile`：`cn_name(rng, male)` 先定性别再从对应名字池取名，`customers()` 改用；`companies()` 与 `_build_partners` 的 uscc 统一传 `USCC_REGION`（本行代码前缀 440305） | 生成后抽查客户"性别 + 身份证第 17 位"一致；"澜川市"企业信用代码前六位全部 91440305 |
| finance-bank-13 | minor | 部分不改 | 已修：docx keywords 按出具部门（`_props` 加参数；纪要=风险管理部、审计底稿=审计部、docm=运行管理部、等保=鼎安安全）；PDF Producer 改"澜川银行办公自动化 文档服务 3.2"（`lcb_pdfimg._info`）；drawio host/agent 改 lcb-ops-wiki / lcbdraw/2.1（`_drawio`）；"中国反洗钱监测分析中心"改"监管机构反洗钱监测分析中心"；纪要列席只写一次；ovpn 去重复指令、内联真实 CA / 客户端证书 / PKCS#8 私钥并登记 private_key（`_ovpn`）。不改：两个文件名去掉括号说明——findings 文件已冻结且其 sampled 清单引用原路径，验收第 8 项 check_findings 要求"问题 0"才能 ALL PASS；按"minor 可不改并写明理由"的规则保留原文件名，其余子项全部修复 | validate 0 错误；check_findings 问题 0；peek ovpn 看到真实 PEM 块 |
| finance-bank-14 | minor | 已修 | shadow / dump / xz 的哈希 planted 全量登记（`_shadow` 原本就是完整值，dump 重写后完整）；审计底稿三人 where 拆"正文 / 正文及文档属性"（`_audit_wp`）；账号清单 scenario 上一位已改"下次改密到期日列被隐藏"；nginx / esb / plist / oidc 的 FQDN planted 统一 host、删重复 domain（`_ebank_nginx` / `_esb_route` / `_ios_plist` / `_oidc_clients`）；ATM 终端号 planted 改 account 类型（`_atm_ledger` / `_cmd_atm` / `_atm_log`）；补登记路由器 netops secret 5、vty password 7、tacacs key 7（`_cisco`） | risk_audit T 项仅剩密文形态 6 处（见 4.4）；validate 0 错误 |
| finance-bank-15 | minor | 已修 | odt 批注"下调"改"上调"；EAST 主表补 2 行成 12 张、"由于涛"三处消歧（`_east_pdf`）；等保 F-05 改"团体字长期未轮换且 ACL 过宽"、F-01 主机改 10.12.21.71 责任人何文斌、F-03 责任人罗晨（`_djbh_report`）；堡垒机 gif footer 改"筛选：特权账号　共 7 条（全量 412 条见审计导出清单）"（`_bastion_list`）；bmp 补第三行查询结果成 top 3；core-app 日志"机构表 9 条"；弱口令扫描未命中行按资产台账实际开放端口填写、10.12.120.9 改路由器城西互联地址说明（`_weak_scan`）；巡检台账 BMC 批注挂到仍为 Admin@12345 的行（`_asset_ods`） | peek bmp / tsv / gif；validate 0 错误 |
| finance-bank-16 | minor | 已修 | engine.toml 阈值按规则说明：10 天、15 个对手、跨境 ≥6 笔且 ≥20 万元、休眠 6 个月（`_aml_engine`）；east-client.ini deadline 改"每月 12 日 17:00"（`_east_client`）；口令登记轮换计划改 2027 年 1 月与运维手册一致（`_pwd_register`）；InterestAccrualJob 注释改 23:10（`lcb_code._JAVA`） | peek toml / ini；odt 与 toml 阈值逐项一致 |

findings 之外顺带修的问题：
- 基线 23 个 validate 错误中有两个 findings 未点名的文件：`开发/反洗钱可疑交易模型分析.ipynb`（6 个标识）与
  `开发/网银登录抓包_20261012.har`（3 个标识）——按"让文件真的具备它"处理：ipynb 输出 12 名客户、har 加 11 名收款人。
- `邮件/灾备演练方案及打开口令.msg` 头部收发件人含 10 名员工个人邮箱，达到"≥10 个不同个人标识"口径，补标
  bulk_pii_exposure（`risk_audit.py` B< 清零）。
- `压缩包/teller_user_dump_20261016.sql.gz` 注释行明文含初始口令 Lc123456，补标 plaintext_credential（P< 清零）。
- 上一位交接清单中尚未完成的标签（hosts、drawio、根 CA、mht、msg、dump、sqlite、reg、bmp 加弱口令、har、html 补特征）
  本轮全部完成；`配置/vpn/lanchuan-sslvpn-chenli.ovpn` 去掉了与写入器默认值重复的 remote-cert-tls / persist-key /
  persist-tun / verb 3，并从 fmtkit.pki 生成真实客户端证书与 PKCS#8 私钥内联。

### 4.2 跨行业相似项（`review/cross-industry-evidence.json`，finance-bank 4 条，shared 0 条）

| 路径对 | 判断 | 处理 |
|---|---|---|
| 远程工具/MobaXterm/MobaXterm.ini ≈ healthcare/远程运维/会话/MobaXterm.ini（0.74） | 同一种文件格式自然相似：两边只有 MobaXterm 自身的 INI 骨架（[Misc]/[Bookmarks]/%编码会话行）相同，会话名、主机、账号、口令密文完全不同（本行 coreadm / ebank_ops / 10.12.x，医院 ops_linhao / 10.121.x） | 不改；逐条对比留证 |
| certs/core_truststore.jks ≈ healthcare/密钥证书/集成平台/truststore.jks（0.67） | 同格式自然相似：JKS 信任库都是"trustedCertEntry + 默认口令 changeit"，但别名与 CA 各不相同（本行 lcb-root-ca / 衡信 / 博睿，医院 llch-root-ca / 医保平台） | 不改 |
| 配置/odbc/odbc.ini ≈ healthcare/系统配置/LIS/odbc.ini（0.67） | 格式自然相似，但口令命名公式有模板痕迹：原"<系统>Rpt#年份"（AmlRpt#2026 / AtmRpt#2026 ≈ Lis#Rpt2023） | 已改成银行自己的口令命名 Lcb#RptAml26 / Lcb#RptAtm26（`lcb_ops._odbc`），并在修复记录写明 |
| 远程工具/Xshell/Sessions/coreapp01_root.xsh ≈ healthcare/远程运维/会话/PACS-Server.ini（0.67） | 两种工具格式（Xshell .xsh UTF-16 vs SecureCRT .ini），口令密文算法与文件结构都不同，仅"远程工具会话文件"这一场景相同 | 不改 |

### 4.3 风险标签复查（`python -I work\risk_audit.py bundle finance-bank`）

- `>`（声明了但内容不支持）与 `<`（内容够格但没标）全部为 0。
- 去掉：external_reference_honeytoken 8 个文件（三张证书、known_hosts×2、hosts、drawio、openapi、pptm；
  其中 pptm 由上一位删除）、privileged_account_exposure 10 个文件（根 CA、公钥、sqlite、dump、ATM 登录页 jpg、
  恒通 eml、ppk、agent.ini、reg；ATM 台账与合同由上一位删除）、bulk_pii_exposure 2 个文件（柜员重置 msg、mht；
  另有 EDD / ofd / 信贷扫描件 / 加钞 jpg 4 个由上一位删除）、plaintext_credential 4 个加密容器（灾备 docx→PR、
  kdbx→PR、payfe_sign_enc.pem→空、id_rsa_vendor_enc→空）。补上：bulk_pii_exposure 1 个（dr_msg 头部 10 个员工邮箱）、
  default_or_weak_password 1 个（bmp，sa123）、plaintext_credential 1 个（teller dump）、external_image 特征 1 个（通讯录 html）。
- 复查后 7 种风险每种文件数：PC 107、PR 65、PA 41、DW 15、BP 19、SH 14、EX 9，全部 ≥ 4。
- `G?` 11 个逐个判断（声明保留，内容确属高权限语境）：docm（VBA 创建本地管理员 lcbteller 加入 administrators 组）、
  交接 zip（核心服务器 root / coreadm 运维账号清单）、id_ed25519_ops（未加密私钥可免密登录生产服务器）、
  authorized_keys（root 账号的 authorized_keys 本体）、rdp（域管理员凭据 xujianing-adm）、Cisco WAN / 华为 SW / H3C AGG
  （privilege 15 / super_password / network-admin 及 enable 密码）、SecureCRT payfe01（payops 系统管理员）、
  Navicat（SSH 通道使用 DBA 何文斌的堡垒机凭据）、extract_daily.sql（临时授予 SELECT ANY TABLE 的账号）。
  另 2 个经内容修改消除：FW-PAY01 xz 补登记 admin 账号、reg 删 PA（tlrauto 普通自动登录账号）。
- `W?` 1 个：core_truststore.jks——changeit 是 JKS 厂商默认口令，机器字典判不出，按 README 口径保留 default_or_weak_password。
- `T` 6 个逐个判断（保留，均为真实格式的密文 / 令牌而非错误类型）：Cisco / 华为 type 7 可逆密文 2 处、Xshell RC4 密文、
  MobaXterm 主密码密文、FinalShell DES 密文（password_hash，均为已知密文格式，审计脚本的前缀表未收录）；
  har 的会话令牌与 nginx 日志的 URL token（credential，会话令牌即凭据，不改类型）。

### 4.4 没做到的地方、工具包缺陷与不满意的样本

- 没有在真机上用 Office、WPS、Outlook、Visio、OFD 阅读器、PuTTY、KeePass 打开过任何文件（本机没有这些软件）。
  能验证的部分是 .NET OPC、Jet、RichEdit、Windows.Data.Pdf、GDI+、Edge、7-Zip、openssl、ssh-keygen、certutil
  （见 3.5 节，其中 7-Zip / openssl 本机未安装、Edge 无头模式无输出）。doc、ppk、jks、kdbx、ofd、vsdx、msg 只有
  工具包自带的独立读取器核验。
- 本机未安装 7-Zip 与 openssl，`压缩包/数据库配置备份_20261016.7z` 在本机没有任何工具能解开交叉验证
  （bsdtar 无 liblzma、7-Zip 缺失），只由工具包自身的 7z 写入器与读取器核验。
- webp 在本机只有 Edge 能解码，而本机 Edge 无头模式对任何页面都不输出，需要我方在正常 Windows 上复验。
- 工具包缺陷：沿用底稿 4.2 节记录的 4 处（成对反斜杠误判 UNC / 点号域名、OOXML 相邻单元格文本连接、
  PKCS#12 不解密私钥包、JSON 内 \n 转义 PEM 触发 base64 检查），本轮未遇到新缺陷，继续按底稿方式绕开。
  另有一条行为变化说明：加密 PEM（BEGIN ENCRYPTED PRIVATE KEY）与带口令 OpenSSH 私钥在抽取时标记为 encrypted
  但不会用候选口令解开，因此这两类文件无法按 password_reuse 核验（本报告按 finding 03 允许的"留空"处理）。

## 5. 文件清单概览（按模块，与基线一致，路径无改动）

| 模块 | 文件数 | 内容 |
|---|---:|---|
| lcb_text | 8 | 口令分发登记（GBK + CRLF）、运维手册 md / rst / adoc、hosts、shadow 副本、弱口令扫描 tsv、注册用户 csv（GBK） |
| lcb_conf | 14 | 应用配置：properties / yaml / json / toml / xml / ini / env / conf / plist |
| lcb_office | 6 | 5 个 docx（批注、修订、隐藏文字、口令加密、远程模板）与 1 个 docm |
| lcb_sheets | 6 | xlsx（隐藏表、深度隐藏表、隐藏行列、≥ 600 行大表）、xlsm 宏、扩展名伪装 |
| lcb_legacy | 8 | xls、WPS et、Word 97 doc、odt、ods、odp、rtf、ofd |
| lcb_slides | 3 | 2 个 pptx（隐藏页、备注、内嵌拓扑图）与 1 个 pptm |
| lcb_pdfimg | 17 | 5 个 pdf（扫描件、AES 加密、URI 与 Launch 动作）与 12 张图片 |
| lcb_mail | 9 | 5 个 eml（转发嵌套、HTML 外链、附件）、2 个 msg、内网门户 html、mht |
| lcb_archive | 11 | zip（加密、GBK 文件名、嵌套）、7z、rar、tar、tgz、gz、bz2、xz |
| lcb_keys | 17 | 私钥、OpenSSH / PuTTY 密钥、known_hosts（含哈希）、证书链、p12 / pfx / jks、KeePass 口令库 |
| lcb_ops | 15 | rdp、ovpn、WireGuard、ssh config、tnsnames、odbc、四种风格网络设备配置、五种远程工具会话 |
| lcb_dev | 12 | Postman、OpenAPI、HAR、ipynb、Terraform 三件套、U 盾工具二进制、SQLite、.reg、Visio、draw.io |
| lcb_code + lcb_code2 | 17 | 17 种语言 / 脚本的业务代码，每个 ≥ 80 行 |
| lcb_logs | 6 | 同一条时间线的六份系统日志（2026-10-17 演练至 10-18 回切恢复） |

## 6. 复核摘要

复核（任务 B 前半）按 `review-rubric.md` 完成，`review/findings/finance-bank.json` 自复核后未再改动：
`python -I scripts/check_findings.py review/findings/finance-bank.json` → "抽查本行业文件 129 个；blocker 3、
major 7、minor 6；问题 0 个，提示 0 个。通过"。本轮修复阶段对该文件的全部 16 条 finding 逐条处理，
处理结果见第 4 节修复记录；findings 中两处文件名因按"minor 不改"保留原路径，check_findings 的 sampled 清单仍然全部命中。
