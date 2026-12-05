# energy（能源）测试语料报告

生成脚本：`testdata/generators/energy.py`（单位画像）+ `testdata/generators/energy/`（office、sheets、pdfimg、text、code、ops、mailarc 七个模块）+ 共享工具 `testdata/generators/_lib/`（corpus.py：落盘、种子、Windows 路径与口令登记检查；quota.py：README 第 2 节数量与篇幅下限检查）。

全部内容虚构。单位、人员、厂商、系统名均为编造；域名只用 `*.example`，公网地址只用 192.0.2.0/24、198.51.100.0/24、203.0.113.0/24，AWS 密钥只用官方 EXAMPLE 值。

## 0. 单位画像摘要

- 单位：坤舆能源集团有限公司及下属坤舆能源澄江发电有限公司（2×660MW 燃煤电厂），域名 `kunyu-energy.example`，AD 域 `corp.kunyu-energy.example`。
- 部门 9 个：生产技术部、调度中心、信息中心、安全环保部、燃料管理部、设备部、财务部、综合管理部、运行部。
- 人员 42 名（姓名、拼音账号、部门、岗位、工号、手机、邮箱、身份证号、分机，按固定种子生成）。
- 业务系统 14 个：1 号机组 DCS 工程师站、集控 SCADA、调度数据网接入、电力监控系统安全防护（横向隔离、纵向加密）、生产管理系统、燃料管理系统、ERP、远动 RTU、实时数据库（II 区主站 + III 区镜像）、两票系统、巡检 App 后端、视频监控平台、AD 域、运维堡垒机。
- 网络：管理信息大区 10.31.0.0/16（服务器、应用、镜像、视频、桌面、VPN 地址池分段），生产控制大区 192.168.31.0/24（I 区 /25、II 区 /25），互联网出口 203.0.113.0/28，调度数据网接入 198.51.100.0/29；核心设备 4 台（华为、H3C、Cisco、FortiGate 风格各一）。
- 外部合作方 5 家（虚构）：衡远自控（DCS/RTU）、澜拓电力（SCADA/实时库/安全防护集成）、青岑安防（视频监控）、北辰燃料（电煤供应）、磐石检修（A 级检修承包商）。
- 时间线：2026 年 3 月到 10 月，1 号机组 A 级检修在 9 月。
- 共用口令 14 组（SCADA、实时库、VPN、网络设备、域管理员、ERP、DCS、燃料、PMS、两票、NVR、巡检 App、SNMP 只读/读写），在不同格式的文件中重复出现，形成 15 个跨 ≥3 种格式的口令复用组。

## 1. 数量统计

文件 147 个，埋设值 942 个。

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
| ip | 104 | domain | 6 |
| url | 25 | email | 51 |
| phone | 143 | id_card | 35 |
| bank_card | 13 | uscc | 8 |
| account | 112 | credential | 133 |
| private_key | 4 | access_key | 13 |
| connection_string | 8 | password_hash | 32 |
| certificate | 5 | mac | 6 |
| cidr | 11 | host | 58 |
| business_system | 12 | person | 134 |
| organization | 19 | department | 10 |

### 7 种风险（声明该风险的文件数）

| 风险 | 说明 | 文件数 |
|---|---|---:|
| plaintext_credential | 明文凭据暴露 | 91 |
| password_reuse | 口令复用 | 69 |
| privileged_account_exposure | 高权限账号暴露 | 55 |
| default_or_weak_password | 默认 / 弱口令 | 34 |
| bulk_pii_exposure | 大量个人信息暴露 | 24 |
| sensitive_hidden_content | 隐藏内容含敏感信息 | 9 |
| external_reference_honeytoken | 外链 / 蜜标 | 21 |

### 28 个特征（声明该特征的文件数）

| 特征 | 说明 | 文件数 | 特征 | 说明 | 文件数 |
|---|---|---:|---|---|---:|
| hidden_sheet | 隐藏工作表 | 2 | very_hidden_sheet | 深度隐藏工作表 | 1 |
| hidden_row | 隐藏行 | 1 | hidden_column | 隐藏列 | 2 |
| hidden_slide | 隐藏幻灯片 | 2 | hidden_text | 隐藏文字 | 2 |
| comment | 批注 | 4 | revision | 修订痕迹 | 2 |
| speaker_notes | 演讲者备注 | 4 | doc_properties | 文档属性含信息 | 28 |
| macro_flag | 宏工程存在 | 3 | merged_cells | 合并单元格 | 6 |
| multi_row_header | 多行表头 | 2 | embedded_image_ocr | 内嵌图片含文字 | 3 |
| image_only_pdf | 无文本层的 PDF 页 | 1 | password_required | 需要密码才能打开 | 8 |
| extension_mismatch | 扩展名与实际格式不符 | 1 | nested_archive | 压缩包嵌套 | 1 |
| gbk_filename | 压缩包内 GBK 文件名 | 1 | non_utf8_encoding | GBK / GB18030 / UTF-16 编码 | 12 |
| key_path_config | 配置键路径含敏感键 | 8 | attachment | 邮件附件 | 4 |
| external_template | 远程模板引用 | 1 | external_image | 外链图片 | 2 |
| unc_path | UNC 路径 | 5 | pdf_uri_action | PDF 链接动作 | 2 |
| pdf_launch_action | PDF 启动动作 | 1 | large_table | 大表格（≥ 500 行） | 2 |

### gaps（工具包不支持、未生成的附录 B 条目）

- xlsb：BIFF12 二进制工作簿：没有可用的写入器，自行实现后也无法用 Excel 验证
- ppt：PowerPoint 97 二进制记录树无生成工具，自行实现无法用 PowerPoint 验证
- wps：WPS 文字二进制格式没有公开规范，也没有 WPS 可供验证
- dps：WPS 演示二进制格式与 ppt 同构，同样无法生成
- evtx：EVTX 为分块 + BinXML 模板的二进制格式，带 CRC；没有写入工具，且不允许导出本机真实日志
- mdb：Jet / ACE 格式未公开，没有写入工具

## 2. 第 6.1 节验收命令的实际输出摘要

以下命令均在本环境（Linux，Python 3.13）实际运行。

| 检查 | 命令 | 结果 |
|---|---|---|
| 生成 | `python3 testdata/generators/energy.py` | 退出码 0；末行“数量与篇幅下限：全部满足” |
| validate | `python3 -m fmtkit.validate ../corpus/energy --strict` | 退出码 0：`汇总：文件 147 个（2961.4 KB），埋设值 942 个：已核验 942（其中依据 ocr_text 59）；错误 0，警告 0。通过` |
| coverage | `python3 -m fmtkit.coverage ../corpus --markdown` | 本行业一行：`\| energy \| 147 \| 942 \| 6 \| 2764.7 \| 100 \| 7 \|`；“fmtkit 支持但尚未覆盖的附录 B 条目（0）：无”；7 种风险全部非 0；“没有任何文件触发的结构（0）：无” |
| windows_check | `python3 -m fmtkit._selftest.windows_check ../corpus/energy` | 退出码 0，`合计 18 项：失败 0，跳过 10`（见下表） |
| 确定性 | PYTHONHASHSEED=1 与 =2 各生成一次，`find … \| sort -z \| xargs -0 sha256sum` 后 diff | `两次生成一致`（148 个文件，含 manifest.json） |
| winpath_check | `python3 -m fmtkit._selftest.winpath_check ../corpus/energy` | 退出码 0：`路径检查：文件与目录 289 个，压缩包成员 18 个，问题 0 个。通过` |
| 工具包未改动 | `sha256sum -c /home/user/tools.sha256`（在 testdata/tools 下） | 全部一致 |

windows_check 汇总表（Linux 上只有 openssl 能运行，其余 10 项因缺少 Windows 工具跳过，**这 10 项在本环境没有验证**）：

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

抽查 11 个文件（docx、xlsx、pdf、jpg 截图、eml 转发、netdev、kdbx、7z、pptx、toml 配置、ini）：用 `fmtkit.extract` 和直接解析 OOXML / 邮件读出正文，内容与场景一致，无占位文字；docx 42 段无重复段落。另对全部 147 个文件做了两项全量扫描：需求列出的 6 个占位词命中 0；跨文件重复的中文长句（≥25 字）0 条。

## 3. 没做到的地方与不满意的样本

- windows_check 的 7z、tar、ssh-keygen、certutil、.NET、System.Drawing、Edge、Windows.Data.Pdf、Jet、RichEdit 共 10 项在 Linux 上跳过，没有交叉验证，需要在 Windows 上复验（第 6.2 节）。图片里的中文也只能靠 OCR 文本登记，没有人工看图。
- 附录 B 中 xlsb、ppt、wps、dps、evtx、mdb 6 项工具包不支持，按 gaps 登记，未生成。
- 华为 VRP、H3C Comware、FinalShell 的口令密文是工具包生成的“格式正确的虚构密文”（工具包 meta 中 real=False），不能被真实算法解开；Cisco type 5/7/9、FortiOS ENC/SH2、SecureCRT、Navicat、Xshell 用的是真实算法。
- 7z 用纯 Python 的 `seven_zip_py`（不加密；加密 7z 需要调用外部程序，按要求未做），加密压缩包只有 ZipCrypto zip 一种；rar 只有存储方式。
- KeePass 库只有 5 个条目，巡检 App 的 SQLite 缓存只有 3 张小表，体量偏小。
- 工具包的密钥缓存会在 `testdata/tools/.fmtkit-cache/` 下写缓存文件（工具包自身行为，源码没有改动，sha256 校验一致），打包时未包含。
- docx 的“正文 ≥1500 字”由 `_lib/quota.py` 按 `word/document.xml` 中 `<w:t>` 的非空白字符数统计，表格文字也计入；5 份 docx/docm 最初不到 1500 字，已补写实质段落（应急处置、作业记录、复查安排等）后达标。

## 4. 绕开的工具包缺陷

### 4.1 write_properties 转义后，抽取端不反转义，含 `= : # !` 或非 ASCII 的值无法核验

- 现象：`textfmt.write_properties` 按 `Properties.store` 规则把值里的 `!` 写成 `\!`、中文写成 `\uXXXX`，但 `extract._extract_text` 对 `.properties` 只做原文解码，不做反转义。于是 `Manifest.add(check=True)` / `validate` 找不到 `Rtdb!Kunyu88`、`澄江电厂` 这类埋设值。
- 最小复现：

  ```python
  from fmtkit import textfmt as T, extract as X
  a = T.write_properties([("db.password", "Rtdb!Kunyu88")])
  print(a.data)                                   # b'...db.password=Rtdb\\!Kunyu88\n'
  print("Rtdb!Kunyu88" in "\n".join(X.extract(a.data, "a.properties").texts))   # False
  ```

- 绕开：`实时库镜像/application.properties` 改用 `write_text(..., ext="properties")` 手写，值中的 `!` 不转义（`Properties.load` 接受未转义的值内 `!` / `#`）。
- 建议修改（只加抽取端的反转义文本，不改写入端；已在工具包副本上打补丁验证上面的复现变为 True，中文 `\uXXXX` 与 `a\=b\:c\#d` 也能还原；未在补丁版上重跑完整自测）：

```diff
--- a/fmtkit/extract.py
+++ b/fmtkit/extract.py
@@ -4188,6 +4188,19 @@
             ex.add(b.decode("utf-8", "replace").rstrip("\x00"))
     if "&" in text and kind not in ("xml", "drawio", "html"):
         ex.add(html.unescape(text))
+    if low.endswith(".properties") and "\\" in text:
+        ex.add(_properties_unescape(text))
+
+
+def _properties_unescape(text: str) -> str:
+    """按 java.util.Properties.load 规则反转义（\\uXXXX、\\t \\n \\r \\f、其余 \\x → x，行尾 \\ 续行）。"""
+    text = re.sub(r"\\\r?\n[ \t\f]*", "", text)
+    def rep(m):
+        c = m.group(1)
+        if c.startswith("u"):
+            return chr(int(c[1:], 16))
+        return {"t": "\t", "n": "\n", "r": "\r", "f": "\f"}.get(c, c)
+    return re.sub(r"\\(u[0-9a-fA-F]{4}|.)", rep, text)
 
 
 def _xml_bytes(data: bytes) -> bytes:
```

### 4.2 使用中遇到、但不算缺陷的情况（供参考）

- `images` 写 TIFF 默认不压缩，860 像素宽的扫描件就有 4.2 MB，超过单文件 2 MB 上限；脚本里临时 `set_tiff_compression("lzw")`，用完恢复。BMP 同理，改小字号。
- `opsfmt.write_ovpn` 的 `key` 参数只接受 PEM 文本、None 或 False，传 True 会在内部 `.strip()` 处报 AttributeError；文档写明了取值，属于调用方用错，但报错信息不直观。

## 附：文件计划与场景清单

| # | 路径 | format | 场景 |
|---:|---|---|---|
| 1 | ERP/erp-portal/web.config | xml | ERP 门户站点的 web.config，财务部报障时 IIS 站点目录被整个拷给厂家，连接串未加密 |
| 2 | SCADA/工程师站/HisClient.ini | ini | SCADA 工程师站历史曲线客户端的 INI（GBK、CRLF），勾选了记住密码，口令以明文写在登录节 |
| 3 | SCADA/工程师站/映射历史共享.bat | bat | SCADA 工程师站开机启动的映射共享批处理（ANSI 编码），域服务账号口令以明文传给 net use |
| 4 | 两票系统/db/init_ticketdb.sql | sql | 两票系统 2 月从生产库导出的初始化 SQL，用户表口令是不加盐的 MD5，配置表里还有明文 SMTP 口令 |
| 5 | 两票系统/tickets-web/WEB-INF/classes/datasource.xml | xml | 安全生产两票系统 Web 应用里的数据源 XML，部署包里的口令和生产环境一致 |
| 6 | 信息中心/ODBC/odbc.ini | odbc_ini | 报表服务器上配置的 ODBC 数据源，实时库镜像只读账号与燃料报表账号口令明文保存 |
| 7 | 信息中心/Oracle客户端/tnsnames.ora | tnsnames | 信息中心统一下发的 Oracle 客户端 tnsnames.ora，列出 ERP 与生产管理系统数据库地址 |
| 8 | 信息中心/SSL VPN登录审计导出（2026-09）.csv | csv | 邹梓涵为 9 月检修期远程运维复盘导出的 VPN 登录审计，用来核对厂家是否在批准时段登录 |
| 9 | 信息中心/scripts/New-StaffAccounts.ps1 | ps1 | 邹梓涵批量建新员工域账号的 PowerShell 脚本，脚本里写着域管理员口令和统一初始口令 |
| 10 | 信息中心/scripts/backup_fueldb.sh | sh | 燃料库每日备份脚本，放在数据库服务器 /opt/scripts 下由 crontab 调用，数据库口令写在变量里 |
| 11 | 信息中心/syslog/rsyslog-forward.conf | conf | 信息中心日志汇聚服务器的 rsyslog 转发配置，段鹏 4 月为等保整改接入日志审计时写 |
| 12 | 信息中心/tools/cert_check/cert_check.rb | rb | 白宇写的证书到期检查脚本，每周一由计划任务执行，SMTP 发信账号口令写在脚本里 |
| 13 | 信息中心/tools/vpnaudit/main.go | go | 邹梓涵 9 月写的 VPN 审计小工具，统计厂家非批准时段登录并推送到办公群，机器人令牌写在常量里 |
| 14 | 信息中心/域账号导出（2026-03-31）.txt | txt | 信息中心邹梓涵 3 月底为账号清理用 PowerShell 导出的域账号清单（默认 Unicode 编码），含手机号和组成员 |
| 15 | 信息中心/实时库镜像部署说明.md | md | 信息中心尹磊 6 月写的实时库镜像部署说明（放在内部 Git 仓库的 README），直接贴了带口令的连接串 |
| 16 | 信息中心/运维口令库/信息中心运维口令库.kdbx | kdbx | 信息中心共享盘上的 KeePass 口令库，集中保存域管理员、堡垒机、SCADA 和纵向加密装置口令 |
| 17 | 信息中心/运维终端hosts/hosts | noext | 信息中心运维终端上的 hosts 文件副本，2026 年 2 月 DNS 故障后白宇把所有重要系统都写死在里面 |
| 18 | 信息中心/重要信息系统及工控设备账号台账.xlsx | xlsx | 信息中心白宇维护、邹梓涵 3 月底复核的系统与工控设备账号台账，口令放在隐藏表，云密钥放在深度隐藏表，是 2026 年计划里要取消的 Excel 台账 |
| 19 | 公文/关于开展2026年网络安全专项检查的通知.ofd | ofd | 集团办公室 2026 年 5 月 28 日下发、各电厂从公文交换系统下载的 OFD 版网络安全专项检查通知 |
| 20 | 合同/视频监控平台维保合同（2026年度）.rtf | rtf | 信息中心邵欣然 2026 年 1 月从合同管理系统导出的视频监控维保合同 RTF 文本，合同条款要求乙方修改 NVR 出厂口令 |
| 21 | 培训/承包商入厂网络安全培训.odp | odp | 安全环保部安监专责侯雪 2026 年 8 月为 A 级检修承包商入厂培训准备的 ODP 课件，备注记了访客 Wi-Fi 口令 |
| 22 | 备份/RTU配置备份/cj-rtu01_cfg.dat | binary | 远动 RTU 维护软件导出的二进制配置备份，维护账号口令以字符串形式留在文件里 |
| 23 | 安全环保部/集控楼门禁通行记录（2026年9月1-7日）.csv | csv | 安全环保部侯雪从门禁系统导出的 9 月第一周集控楼通行记录（A 修开工），620 条，含承包商人员手机号 |
| 24 | 安全防护/2025年度电力监控系统等保测评报告（摘要）.pdf | pdf | 安全环保部钟晓东 1 月从测评机构正式报告里整理的等保测评摘要，列出高风险问题涉及的具体主机和地址 |
| 25 | 安全防护/2026年第一季度工控主机基线检查报告.docx | docx | 信息中心 2026 年 3 月底对生产控制大区 31 台主机做季度基线检查后，段鹏 4 月 3 日出具的检查报告 |
| 26 | 安全防护/vem-monitor/src/main.rs | rs | 白宇 4 月用 Rust 写的纵向加密装置隧道监控程序，装置只支持读写团体名，于是写进了常量 |
| 27 | 安全防护/工控主机基线检查明细（2026Q1）.xlsx | xlsx | 段鹏 3 月 27 日现场检查完 31 台工控主机后整理的基线检查明细表，现场口令核查原始记录藏在隐藏行里 |
| 28 | 安全防护/电力监控系统安全防护总体方案（2026版）.docx | docx | 信息中心工控安全工程师段鹏于 2026 年 3 月编写、梁建文审阅修订的澄江电厂安全防护总体方案送审稿，审阅批注里顺手留下了隔离装置的新管理口令 |
| 29 | 实时库镜像/rtdb-mirror/application.yml | yaml | 实时库镜像服务的 application.yml，镜像 REST 管理口令和只读账号口令都是明文 |
| 30 | 实时数据库/实时数据库接口说明V3.2.docx | docx | 信息中心数据库管理员尹磊编写、开发工程师薛文 4 月 25 日以修订模式改过的实时库接口说明，修订痕迹里同时留着新旧两个只读口令，发给各应用开发方 |
| 31 | 巡检App/android/app/src/main/java/com/kunyu/patrol/config/ApiConfig.kt | kt | 巡检 App 安卓端的 Kotlin 配置对象，3.4.2 版本把演示账号和对象存储密钥一起打进了正式包 |
| 32 | 巡检App/ios/KyPatrol-Config.plist | plist | 巡检 App iOS 工程里的配置 plist，测试包把调试账号口令留在了里面 |
| 33 | 巡检App/patrol-push/.env | env | 巡检推送服务的 .env，短信通道密钥和 Redis 口令都在里面，被打进了 Docker 镜像 |
| 34 | 巡检App/patrol-server/config/appsettings.json | json | 巡检 App 后端的 appsettings.json，开发薛文提交到内部 Git 时把数据库口令、JWT 密钥和推送密钥一起提交了 |
| 35 | 巡检App/patrol-web/src/api/request.ts | ts | 巡检 Web 管理端的 TypeScript 请求封装，联调时写死的服务令牌一直没删 |
| 36 | 巡检App/patrol-web/src/views/Login.vue | vue | 巡检 Web 管理端登录页组件，开发模式下自动填充管理员账号口令，用于给厂家做培训演示 |
| 37 | 巡检App/客户端缓存/patrol_cache.db | sqlite | 从巡检手机上导出的 App 本地 SQLite 缓存，保存了班组成员手机号和登录令牌 |
| 38 | 巡检App/巡检App后端部署手册.adoc | adoc | 信息中心开发薛文为巡检 App 后端写的 AsciiDoc 部署手册，数据库连接配置原样贴进了文档 |
| 39 | 巡检App/接口调试/openapi.yaml | openapi | 巡检 App 后端的 OpenAPI 文档，示例请求里直接用了管理员真实口令 |
| 40 | 巡检App/接口调试/巡检App接口.postman_collection.json | postman | 巡检 App 后端的 Postman 集合，集合变量里保存了管理员口令和服务令牌 |
| 41 | 应急预案/全厂停电（黑启动）网络与通信保障预案.odt | odt | 信息中心系统管理员邹梓涵 2026 年 5 月用 LibreOffice 起草的黑启动通信保障预案，白宇在 UPS 一段加了批注提醒默认口令没改 |
| 42 | 开发调试/ERP登录抓包（2026-06-18）.har | har | 薛文排查 ERP 登录慢时导出的浏览器 HAR，请求体里有会计的登录口令和返回令牌 |
| 43 | 归档/传输/工控主机加固脚本说明.txt | zip | 为绕过邮件网关把 zip 改名成 .txt 传输的工控主机加固脚本，脚本里有服务账号口令 |
| 44 | 归档/厂家交付/澜拓SCADA补丁V5.2.3交付包.rar | rar | SCADA 厂家交付的补丁包（RAR），升级说明里写着维保账号口令 |
| 45 | 归档/历史资料/2019年DCS改造竣工资料.zip | zip | 2019 年 DCS 改造竣工资料（旧 Windows 打包，GBK 文件名），账号移交清单至今未改口令 |
| 46 | 归档/工控主机补丁/2026Q3离线补丁包.zip | zip | 工控主机离线补丁包（三层嵌套 zip），最内层批处理里映射共享时写了 SCADA 管理员口令 |
| 47 | 归档/数据库/fueldb_users-20260901.sql.gz | gz | 燃料系统用户表的夜间导出（gzip），含全厂 42 名用户的手机号，口令列是不加盐的 MD5 |
| 48 | 归档/数据库/ticketdb-config-20260815.sql.bz2 | bz2 | 两票系统参数表导出（bz2），SMTP 发信口令以明文保存在参数表 |
| 49 | 归档/日志/scada-his-logs-202609.7z | 7z | SCADA 历史服务器 9 月日志打包（7z），其中一条重试日志把 sa 口令打了出来 |
| 50 | 归档/日志/sslvpn-auth-20260920.log.xz | xz | SSL VPN 认证日志归档（xz），失败记录里带出了用户输错的旧口令 |
| 51 | 归档/检修资料/1号机组A级检修图纸与人员资料（加密）.zip | zip | 共享盘上的检修资料加密压缩包，内含承包商 30 名入厂人员的身份证号与手机号 |
| 52 | 归档/配置备份/patrol01-etc-20260915.tar | tar | 巡检 App 后端服务器 /etc 的夜间备份 tar，含生产配置的数据库口令 |
| 53 | 归档/配置备份/vms-nginx-conf.tgz | tgz | 视频平台反向代理配置备份（tar.gz），把 NVR 默认账号写成了固定的 Basic 认证头 |
| 54 | 截图/ERP付款审批列表截图.png | png | 财务部姚静 4 月发给信息中心说明 ERP 审批列表卡顿时的截图，列表里有员工报销收款账号 |
| 55 | 截图/SCADA历史服务器连接排查截图.png | png | 运行部钱勇 3 月排查 SCADA 历史库查询变慢时截的命令行窗口，sqlcmd 命令行里带着 scadaadmin 的口令 |
| 56 | 截图/域控PowerShell批量重置口令.png | png | 信息中心邹梓涵 3 月批量给 5 名新员工重置域口令时在域控上截的 PowerShell 窗口，统一初始口令写在命令里 |
| 57 | 截图/堡垒机会话-燃料库备份.png | png | 付秀霞 6 月 11 日请信息中心手工备份燃料库时，白宇在堡垒机会话里截的操作过程，备份命令带了数据库口令 |
| 58 | 截图/工位便签照片-VPN与域账号.jpg | jpg | 安全检查组 9 月在信息中心工位拍到的便签照片（已转成图片存档），便签写着 VPN、域管理员和堡垒机口令 |
| 59 | 截图/检修协调群聊天记录（文件口令）.jpg | jpg | 检修协调群里各专业负责人在 8 月 30 日晚的聊天截图，江涛和付秀霞直接在群里发了两个加密文件的打开口令 |
| 60 | 截图/视频监控平台登录页（记住密码）.gif | gif | 邵欣然 5 月给厂家报故障时截的视频平台登录页，浏览器记住了口令且切换成了明文显示 |
| 61 | 截图/远动RTU 104点表配置截图.bmp | bmp | 调度中心黎晨给厂家确认远动 104 点表时截的维护工具画面，最后一行带着主站地址和 RTU 维护口令 |
| 62 | 截图/集控实时数据看板（实时库镜像）.webp | webp | 信息中心尹磊 6 月在管理信息大区搭的集控数据看板截图，看板角落标出了实时库镜像地址和接口账号 |
| 63 | 扫描件/厂家驻场人员身份证信息登记（扫描）.jpg | jpg | 综合管理部向娟 8 月为 4 名长期驻场厂家人员办出入证时手写登记后扫描的表格，含身份证号 |
| 64 | 扫描件/热控第一种工作票（DCS电源模块更换）.tif | tif | 设备部 9 月 4 日更换 DCS 电源模块时开的纸质工作票，扫描成 TIFF 存档，票面有三人的手机号 |
| 65 | 承包商管理/1号机组A级检修承包商入厂人员名单.xlsx | xlsx | 安全环保部侯雪 2026 年 8 月底汇总磐石检修报来的 520 名入厂人员信息，用于办理入厂证和安全培训考试，紧急联系人电话列被隐藏 |
| 66 | 数据分析/1号机组煤耗分析.ipynb | ipynb | 热控专工做煤耗分析的 Jupyter 笔记本，连接串里写着实时库只读账号口令 |
| 67 | 数据采集/iec104-collector/collector.toml | toml | 遥测采集程序的 TOML 配置，除了库连接串，还保存了远动 RTU 的 Telnet 维护口令 |
| 68 | 数据采集/iec104-collector/collector/iec104.py | py | 调度中心黎晨 9 月检修期间临时写的 104 规约比对脚本，顶部常量留着 RTU 维护口令 |
| 69 | 日志/fw-edge/traffic-20260904.log | log | 边界防火墙 9 月 4 日的转发流量日志片段，信息中心排查实时库镜像 8086 端口为何能从 VPN 访问时导出 |
| 70 | 日志/iec104-collector/collector.log | log | 管理信息大区遥测采集程序 9 月 2 日起的运行日志，启动时把数据库连接串完整打印了出来 |
| 71 | 日志/patrol-nginx/access.log | log | 巡检 App 后端 Nginx 9 月 8 日早班的访问日志，旧版本 App 把管理员令牌放在 URL 查询串里 |
| 72 | 日志/scada-his/ERRORLOG.log | log | SCADA 历史服务器数据库引擎 3 月的 ERRORLOG（UTF-16），操作员站不断用 sa 尝试登录，等保 H-02 的证据 |
| 73 | 日志/sslvpn/sslvpn-auth-2026-09-03.log | log | 9 月 3 日 SSL VPN 设备的认证日志，下午有一段针对 admin 的口令爆破，晚上 RADIUS 调试级别把口令记了下来 |
| 74 | 档案/2019年DCS改造竣工资料移交清单.doc | doc | 2019 年 DCS 改造竣工时厂家衡远自控移交、档案室保存至今的 Word 97 格式资料移交清单，2026 年基线检查时被翻出来，里面写着工程师站出厂口令 |
| 75 | 检修管理/1号机组A级检修总体计划（加密）.docx | docx | 设备部检修计划专责邱桂英 2026 年 6 月编制的 1 号机组 A 级检修总体计划，含外包费用，按指挥部要求用 Word 口令加密后发给指挥部成员 |
| 76 | 检修管理/A级检修启动会（宏版·自动计时）.pptm | pptm | 设备部部长龚春兰 2026 年 8 月 25 日检修启动会使用的带计时宏的演示文稿 |
| 77 | 检修管理/A级检修工时与费用统计.xlsm | xlsm | 设备部邱桂英在 A 级检修收尾阶段按工作票统计工时和外包费用的带宏工作簿，宏用于按专业汇总 |
| 78 | 汇报材料/2025年度网络安全工作总结与2026年计划.pptx | pptx | 信息中心主任梁建文 2026 年 1 月在厂年度工作会上的网络安全汇报，演讲者备注和一页隐藏的内部讨论幻灯片里写了 NVR 与域管理员口令 |
| 79 | 汇报材料/调度数据网接入改造方案（评审稿）.pptx | pptx | 调度中心自动化专责黎晨 2026 年 2 月为调度数据网双平面接入改造准备的方案评审幻灯片 |
| 80 | 灾备上云/main.tf | tf | ERP 灾备上云试点的 Terraform 主文件，数据库账号口令直接写在资源块里 |
| 81 | 灾备上云/terraform.tfstate | tfstate | 执行后留在目录里的 terraform.tfstate，敏感属性以明文保存 |
| 82 | 灾备上云/terraform.tfvars | tfvars | 同一目录下的 terraform.tfvars，保存云账号 AccessKey 和 Secret |
| 83 | 燃料管理/2026年燃料入厂验收与结算台账.xlsx | xlsx | 燃料管理部采购主管付秀霞维护的 2026 年上半年电煤入厂验收与结算台账，结算用的供应商收款账号放在隐藏列 |
| 84 | 燃料管理/FuelBridge/FuelSync.cs | cs | 燃料验收数据同步 ERP 应付的 C# 程序，两套数据库连接串以常量写在类里 |
| 85 | 燃料管理/fuel-db/my.cnf | cfg | 燃料管理系统数据库服务器上的 my.cnf，为了免输口令在 client 节写了管理员账号口令 |
| 86 | 燃料管理/北辰燃料2026年度电煤供应合同（加密）.pdf | pdf | 燃料管理部付秀霞 2 月底与北辰燃料签订的 2026 年度电煤供应合同扫描前电子版，按公司要求加密后外发 |
| 87 | 生产管理系统/pms-service/application.properties | properties | 生产管理系统后端的 Spring 配置，澜拓电力交付时包含 PMS 数据库和实时库镜像两套口令 |
| 88 | 生产管理系统/pms-service/src/main/java/com/kunyu/pms/rtdb/RtdbMirrorClient.java | java | 生产管理系统里取实时库镜像数据的 Java 客户端，厂家写了配置中心失效时用的兜底账号口令 |
| 89 | 综合管理/内网门户/网络安全宣传周通知.html | html | 内网门户上保存下来的网络安全宣传周通知，页面里嵌有外链跟踪像素（蜜标） |
| 90 | 综合管理/澄江电厂员工通讯录（2026年4月）.xlsx | xlsx | 综合管理部人事专员向娟 2026 年 4 月更新、群发给各部门的员工通讯录，末行链接到人事共享盘的证件照目录 |
| 91 | 网络拓扑/澄江电厂全厂网络拓扑（2026Q2）.vsdx | vsdx | 信息中心网络安全专责白宇 2026 年二季度更新的全厂网络拓扑 Visio 图，核心交换机形状数据里带着 SNMP 写团体名 |
| 92 | 网络拓扑/生产控制大区安全分区示意.drawio | drawio | 段鹏为安全防护方案绘制的安全分区与纵向加密示意图（draw.io 双页），RTU 节点属性里留了维护口令 |
| 93 | 网络设备/互联网边界/KY-FW-EDGE01_full-config.conf | netdev | 互联网边界防火墙全量配置备份，含与燃料供应商的 IPsec 预共享密钥和 AD LDAP 绑定口令（可逆 ENC） |
| 94 | 网络设备/核心交换/KY-CORE-SW01_display-current.cfg | netdev | 集团数据中心核心交换机的 display current-configuration 导出，用于等保整改前的配置比对 |
| 95 | 网络设备/生产控制大区/CJ-PROD-SW01.cfg | netdev | 1 号机组检修前从生产控制大区交换机导出的配置，netops 账号用 simple 明文口令保存 |
| 96 | 网络设备/调度数据网/CJ-DISP-RTR01_running-config.cfg | netdev | 信息中心备份的调度数据网接入路由器运行配置，含 type 5/7/9 口令、TACACS 密钥与 SNMP public 团体名 |
| 97 | 视频平台/NVR批量配置/nvr-batch.conf | conf | 青岑安防维保人员 5 月用批量配置工具导出的 6 台 NVR 连接清单（Windows 工具，CRLF），全部是出厂口令 |
| 98 | 视频平台/vms-deploy/docker-compose.yaml | yaml | 青岑安防交付的视频平台部署 compose 文件，NVR 出厂口令和数据库口令写在环境变量里 |
| 99 | 视频平台/vms-portal/api/snapshot.php | php | 视频门户里给集控大屏取抓图的 PHP 接口，用 NVR 出厂管理员口令直接访问 6 台录像机 |
| 100 | 设备部/SCADA历史库测点导出.tsv | tsv | 钱勇 4 月为 PMS 对接从 SCADA 历史库导出的 180 个测点清单，文件头记了导出用的管理账号 |
| 101 | 设备部/热控备品备件库存（LibreOffice导出）.ods | ods | 设备部邱桂英检修期间用 LibreOffice 维护的热控备件库存表，表尾记了备件库房门禁密码 |
| 102 | 证书/ca/坤舆能源内部根CA.cer | cer | 同一根 CA 的 DER 版本，供视频监控 NVR 等不认 PEM 的设备导入 |
| 103 | 证书/ca/坤舆能源内部根CA.crt | crt | 信息中心自建的内部根 CA 证书（PEM），域内终端组策略统一导入 |
| 104 | 证书/erp/erp-iis.pfx | pfx | ERP 门户 IIS 导入用 PFX，终端证书与私钥加密，根 CA 证书明文 |
| 105 | 证书/erp/erp.kunyu-energy.der | der | ERP 门户 HTTPS 证书（DER），财务部提交给外部审计核对用 |
| 106 | 证书/pms/keystore.jks | jks | 生产管理系统 Tomcat 的 JKS 密钥库，仍使用 JDK 默认口令 |
| 107 | 证书/pms/server.xml | xml | 生产管理系统 Tomcat 的 server.xml，HTTPS 连接器里写着密钥库口令 |
| 108 | 证书/vpn/vpn-fullchain.pem | pem | SSL VPN 网关的证书链（服务器证书 + 内部根 CA），续期时从网关导出 |
| 109 | 证书/vpn/vpn-portal.key | key_pem | SSL VPN 网关证书私钥，未加密，和证书放在同一共享目录 |
| 110 | 证书/vpn/vpn-portal.p12 | p12 | SSL VPN 网关证书与私钥的 PKCS#12 打包，供网关故障时快速重装 |
| 111 | 证书/证书导入口令（勿外传）.txt | txt | 信息中心证书目录里的导入口令登记，记录 p12 与 pfx 的打开口令 |
| 112 | 调度中心/2026年9月调度值班排班表.et | et | 调度中心调度员龙欣怡用 WPS 表格排的 9 月（检修月）调度值班表，底部附了值班人员手机号 |
| 113 | 调度中心/调度值班日志（2026年9月1日-9月10日）.log | log | 调度中心调度值班系统导出的 9 月上旬值班日志（ANSI 编码），记录了厂家远程改 ACL 和 SNMP 团体名核对 |
| 114 | 财务/2025年度网络安全与工控设备采购付款明细.xls | xls | 财务部会计戴敏 2026 年 1 月应审计要求从财务系统导出的 2025 年网安与工控设备采购付款明细（xls 老格式） |
| 115 | 运维密钥/bastion/id_ed25519 | key_openssh | 工控安全工程师登录堡垒机用的 ed25519 私钥，未设口令 |
| 116 | 运维密钥/bastion/id_ed25519.pub | ssh_pub | 上面私钥对应的公钥，注释里带账号与堡垒机主机名 |
| 117 | 运维密钥/bastion/known_hosts | known_hosts | 运维笔记本的 known_hosts（HashKnownHosts 已开），哈希后仍可对内网地址字典比对 |
| 118 | 运维密钥/bastion/ssh_config | ssh_config | 工控安全工程师笔记本上的 SSH 客户端配置，经堡垒机跳转到镜像库、巡检后端和燃料库 |
| 119 | 运维密钥/rtdb-mirror/authorized_keys | authorized_keys | 实时库镜像 root 账号的 authorized_keys，厂家维保公钥长期未清理 |
| 120 | 运维密钥/厂家/lantuo-xwj.ppk | ppk | 澜拓电力维保工程师交给电厂的 PuTTY 私钥，用于登录 SCADA 历史服务器 |
| 121 | 运维手册/DCS工程师站自动登录.reg | reg | DCS 厂家调试时留下的注册表导入文件，让工程师站开机自动登录 engineer 账号 |
| 122 | 运维手册/工控主机离线补丁与病毒库更新操作指引.pdf | pdf | 段鹏 4 月编写的工控主机离线打补丁指引 PDF，里面的 Launch 链接直接指向文件服务器共享目录里的安装脚本 |
| 123 | 运维手册/调度数据网路由器日常巡检手册.rst | rst | 调度中心黎晨整理的调度数据网路由器巡检手册（Sphinx 文档源文件），登录一节写了 netops 和 enable 口令 |
| 124 | 运行交接/SCADA工程师站交接说明（钱勇→万军）.docx | docx | 运行部集控值班员钱勇 2026 年 4 月调岗前写给接班人万军的 SCADA 工程师站交接说明，口令写成隐藏文字，正文里贴了一张历史服务器命令行截图 |
| 125 | 运行部/1号机组6kV厂用电倒闸操作票（扫描件）.pdf | pdf | 运行部 9 月 12 日检修前倒厂用电后扫描归档的纸质操作票，监护人在备注里手写了 DCS 操作员口令 |
| 126 | 运行部/值班电脑/自动登录两票.vbs | vbs | 运行部值班电脑上每班自动登录两票系统的 VBS 脚本（ANSI 编码），值班公共账号口令写在常量里 |
| 127 | 运行部/集控值长交接班记录（2026-09-15夜班）.txt | txt | 集控运行值长蒋立 9 月 15 日夜班结束时写的交接班记录（记事本另存为 ANSI），注意事项里写了 DCS 工程师站口令 |
| 128 | 远动/rtu-tools/rtu_cfg.c | c | 衡远自控交付的远动 RTU 维护命令行工具 C 源码，Telnet 维护账号口令编译进了宏定义 |
| 129 | 远程运维/FinalShell/conn/巡检App后端.json | finalshell | 开发人员 FinalShell 保存的巡检 App 后端服务器 root 连接 |
| 130 | 远程运维/MobaXterm/澄江电厂运维会话.mxtsessions | mobaxterm | 段鹏导出的 MobaXterm 会话书签，覆盖堡垒机、SCADA、RTU Telnet 和视频 NVR |
| 131 | 远程运维/Navicat/燃料与两票数据库连接.ncx | ncx | 数据库管理员从 Navicat 导出的连接，含燃料库、两票库口令和经堡垒机的 SSH 隧道口令 |
| 132 | 远程运维/RDP/SCADA服务器.rdp | rdp | 热控专工桌面上保存口令的 SCADA 服务器远程桌面连接，经 RD 网关跨区访问 |
| 133 | 远程运维/SecureCRT/Sessions/ERP应用服务器.ini | securecrt | 财务系统管理员 SecureCRT 里保存口令的 ERP 应用服务器会话 |
| 134 | 远程运维/VPN/坤舆能源远程运维.ovpn | ovpn | 发给澜拓电力维保工程师的 OpenVPN 客户端配置，内联证书并以明文写入用户名口令 |
| 135 | 远程运维/WireGuard/集团灾备中心.conf | wireguard | 澄江电厂备份服务器到集团灾备中心的 WireGuard 隧道配置，私钥与预共享密钥直接写在文件里 |
| 136 | 远程运维/Xshell/实时库镜像-root.xsh | xsh | 信息中心 Xshell 会话目录里的实时库镜像 root 会话，保存了 RC4 加密的口令 |
| 137 | 远程运维/厂家远程运维VPN账号开通清单（2026年8月）.pdf | pdf | 信息中心邹梓涵 8 月 25 日为 A 级检修给 4 家厂家开通 VPN 后导出的账号清单，所有账号用同一个初始口令 |
| 138 | 远程运维/厂家远程运维接入说明（网页存档）.mht | mht | 维保厂家用 IE 另存的门户页面，接入说明里写了 VPN 统一初始口令 |
| 139 | 远程运维/远程运维VPN接入审批单-澜拓电力-202605.docm | docm | 信息中心白宇 2026 年 5 月为澜拓电力工程师远程核查实时库开通临时 VPN 时填写的带宏审批单，开通信息栏里写了 VPN 初始口令 |
| 140 | 邮件/信息中心/2026-07-01 运维口令库启用通知.eml | eml | 信息中心主任群发的 KeePass 口令库启用通知，正文直接写了口令库主口令 |
| 141 | 邮件/信息中心/Fw 远程维保VPN账号续期申请.eml | eml | 网络安全专责把厂家续期申请作为附件转发给主任审批，内层邮件里有 VPN 口令 |
| 142 | 邮件/燃料管理/北辰燃料8月结算确认.msg | msg | 燃料管理部收到的供应商结算确认邮件（Outlook 另存 msg），正文有收款账号和信用代码 |
| 143 | 邮件/综合管理/【网络安全周】请完成账号安全自查.eml | eml | 综合管理部群发的 HTML 通知邮件，嵌了外链跟踪像素，还把在用弱口令当成“示例”写出来 |
| 144 | 邮件/设备部/1号机组A级检修资料（附件加密）.eml | eml | 设备部给检修承包商发送的加密资料包邮件，附件是 ZipCrypto 加密的 zip |
| 145 | 邮件/设备部/Re 检修资料压缩包口令.eml | eml | 紧接着发出的口令邮件，与加密附件发给同一收件人，还抄送了承包商项目部公共邮箱 |
| 146 | 邮件/调度中心/调度值班周报（第37周）.eml | eml | 值长用 Foxmail 发的 GBK 编码值班周报，附件里有调度路由器和 RTU 信息 |
| 147 | 防病毒/cj-av01/update.cfg | cfg | 安全 I 区防病毒服务器的病毒库同步配置，上游同步账号用的是弱口令 |
