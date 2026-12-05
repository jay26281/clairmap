# insurance（寿险）测试语料报告

生成脚本：`testdata/generators/insurance.py`（单位画像）+ `testdata/generators/insurance/`（office、sheets、pdfimg、text、code、ops、mailarc 七个模块与 `_util.py`）+ 共享工具 `testdata/generators/_lib/`（corpus.py：落盘、种子、Windows 路径与口令登记检查；quota.py：README 第 2 节数量与篇幅下限检查）。业务内容按 README 第 6 节 insurance 画像单独编写，围绕核心业务系统、保全、核保核赔、理赔影像、代理人与佣金、银保渠道、精算、客户投保资料、反洗钱、偿付能力报送展开。

全部内容虚构。单位、人员、合作银行、医院、外包厂商、保单与客户均为编造；域名只用 `*.example`（含 `canary.example.com`），公网地址只用 192.0.2.0/24、198.51.100.0/24、203.0.113.0/24，AWS 密钥只用官方 EXAMPLE 值。

## 0. 单位画像摘要

- 单位：恒岳人寿保险股份有限公司（总公司）及江州分公司，域名 `hengyue-life.example`，AD 域 `corp.hengyue-life.example`（NetBIOS 名 HENGYUE）。
- 部门 10 个：信息技术部、运营中心（新契约、保全、核保、单证）、理赔部、个险事业部、银保部、电销中心、精算部、合规与风控部、客户服务中心、财务部。
- 人员 43 名（姓名、拼音账号、部门、岗位、工号、手机、邮箱、身份证号、分机，按固定种子生成）。
- 业务系统 17 个：核心业务系统（承保、保全、理赔）、理赔影像系统、代理人管理系统（含佣金）、个险渠道系统（恒岳展业 App 后端）、银保通前置、电销系统、再保系统、精算平台、客服系统、反欺诈平台、医疗理赔直连前置、短信平台、数据中台、反洗钱监测系统、偿付能力报送平台、AD 域、运维堡垒机。
- 网络：总公司 10.41.0.0/16，划分核心业务区 10.41.10.0/24、渠道应用区 10.41.20.0/24、外联前置区 10.41.30.0/24、数据区 10.41.40.0/24、运维管理区 10.41.50.0/24、坐席区 10.41.60.0/23、办公桌面、分公司与 VPN 地址池；互联网出口 203.0.113.32/28，银保通银行专线 198.51.100.64/27，医院直连专线 192.0.2.64/27；核心网络设备 4 台（华为、H3C、Cisco、FortiGate 风格各一）。同城灾备中心 10.42.0.0/16 经 WireGuard 互联。
- 外部单位（虚构）：外包与服务商 5 家（云帆信科：核心/影像/代理人系统外包与驻场；博衍医疗：医院直连集成；讯达通信：短信通道；声远智能：外呼与录音质检；泰衡再保：再保分出）；合作银行 2 家（澜川银行、江州农商银行）；直连医院 1 家（临澜市中心医院）。
- 产品 7 款（终身寿、重疾、百万医疗、年金、定期寿、意外、万能两全）。
- 时间线：2026 年 3 月到 11 月。6 月医疗直连上线，7 月核心系统保全模块升级，8 月江州农商银行接入银保通，9 月年度信息安全检查，10 月三季度偿付能力报送与电销质检，11 月再保账单与客户信息保护宣传月。
- 共用口令 15 组（核心库、银保通前置、VPN 初始口令、网络设备、域管理员、代理人库、理赔影像、医疗直连、短信、电销、数据中台、影像 NAS 出厂口令、坐席初始口令、SNMP 只读/读写），在不同格式的文件里重复出现，生成时统计出 14 个跨 ≥3 种格式的口令复用组。

## 1. 数量统计

文件 148 个，埋设值 1070 个。

### 按格式（format）

| format | 文件数 | format | 文件数 | format | 文件数 |
|---|---:|---|---:|---|---:|
| eml | 6 | log | 6 | xlsx | 6 |
| docx | 5 | pdf | 5 | netdev | 4 |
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
| ip | 102 | domain | 6 |
| url | 23 | email | 34 |
| phone | 161 | id_card | 72 |
| bank_card | 40 | uscc | 6 |
| account | 127 | credential | 140 |
| private_key | 4 | access_key | 16 |
| connection_string | 7 | password_hash | 32 |
| certificate | 5 | mac | 4 |
| cidr | 12 | host | 56 |
| business_system | 14 | person | 185 |
| organization | 19 | department | 5 |

### 7 种风险（声明该风险的文件数）

| 风险 | 说明 | 文件数 |
|---|---|---:|
| plaintext_credential | 明文凭据暴露 | 91 |
| password_reuse | 口令复用 | 69 |
| privileged_account_exposure | 高权限账号暴露 | 68 |
| default_or_weak_password | 默认 / 弱口令 | 28 |
| bulk_pii_exposure | 大量个人信息暴露 | 28 |
| sensitive_hidden_content | 隐藏内容含敏感信息 | 10 |
| external_reference_honeytoken | 外链 / 蜜标 | 21 |

### 28 个特征（声明该特征的文件数）

| 特征 | 说明 | 文件数 | 特征 | 说明 | 文件数 |
|---|---|---:|---|---|---:|
| hidden_sheet | 隐藏工作表 | 2 | very_hidden_sheet | 深度隐藏工作表 | 1 |
| hidden_row | 隐藏行 | 1 | hidden_column | 隐藏列 | 2 |
| hidden_slide | 隐藏幻灯片 | 2 | hidden_text | 隐藏文字 | 2 |
| comment | 批注 | 4 | revision | 修订痕迹 | 2 |
| speaker_notes | 演讲者备注 | 4 | doc_properties | 文档属性含信息 | 29 |
| macro_flag | 宏工程存在 | 3 | merged_cells | 合并单元格 | 6 |
| multi_row_header | 多行表头 | 2 | embedded_image_ocr | 内嵌图片含文字 | 3 |
| image_only_pdf | 无文本层的 PDF 页 | 1 | password_required | 需要密码才能打开 | 8 |
| extension_mismatch | 扩展名与实际格式不符 | 1 | nested_archive | 压缩包嵌套 | 1 |
| gbk_filename | 压缩包内 GBK 文件名 | 1 | non_utf8_encoding | GBK / GB18030 / UTF-16 编码 | 12 |
| key_path_config | 配置键路径含敏感键 | 8 | attachment | 邮件附件 | 4 |
| external_template | 远程模板引用 | 1 | external_image | 外链图片 | 2 |
| unc_path | UNC 路径 | 8 | pdf_uri_action | PDF 链接动作 | 2 |
| pdf_launch_action | PDF 启动动作 | 1 | large_table | 大表格（≥ 500 行） | 2 |

### gaps（工具包不支持、未生成的附录 B 条目）

- xlsb：BIFF12 二进制工作簿：没有可用的写入器，自行实现后也无法用 Excel 验证
- ppt：PowerPoint 97 二进制记录树无生成工具，自行实现无法用 PowerPoint 验证
- wps：WPS 文字二进制格式没有公开规范，也没有 WPS 可供验证
- dps：WPS 演示二进制格式与 ppt 同构，同样无法生成
- evtx：EVTX 为分块 + BinXML 模板的二进制格式，带 CRC；没有写入工具，且不允许导出本机真实日志
- mdb：Jet / ACE 格式未公开，没有写入工具

## 2. 第 6.1 节验收命令的实际输出摘要

以下命令均在本环境（Linux，Python 3.13）实际运行，最后一轮在全部改动完成后从头执行。

| 检查 | 命令 | 结果 |
|---|---|---|
| 生成 | `python3 testdata/generators/insurance.py` | 退出码 0；末行“数量与篇幅下限：全部满足” |
| validate | `python3 -m fmtkit.validate ../corpus/insurance --strict` | 退出码 0：`汇总：文件 148 个（3005.3 KB），埋设值 1070 个：已核验 1070（其中依据 ocr_text 74）；错误 0，警告 0。通过` |
| coverage | `python3 -m fmtkit.coverage ../corpus/insurance --markdown`（只对本行业目录） | 本行业一行：`\| insurance \| 148 \| 1070 \| 6 \| 2786.3 \| 100 \| 7 \|`；输出中没有“支持但尚未覆盖”条目；7 种风险全部非 0；“没有任何文件触发的结构（0）：无” |
| windows_check | `python3 -m fmtkit._selftest.windows_check ../corpus/insurance` | 退出码 0，`合计 18 项：失败 0，跳过 10`（见下表） |
| 确定性 | PYTHONHASHSEED=1 与 =2 各生成一次，`find … \| sort -z \| xargs -0 sha256sum` 后 diff | `两次生成一致`（149 个文件，含 manifest.json） |
| winpath_check | `python3 -m fmtkit._selftest.winpath_check ../corpus/insurance` | 退出码 0：`路径检查：文件与目录 298 个，压缩包成员 18 个，问题 0 个。通过` |
| 工具包未改动 | `sha256sum -c --quiet /home/user/tools.sha256`（在 testdata/tools 下） | 无不一致输出，打印“工具包未改动” |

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

抽查与全量扫描（`notes/spot2.py`、`notes/dupcheck.py`，在 testdata/tools 下运行）：

- 抽查 12 个文件：docx（年度信息安全检查报告）、docm（银保通接入审批单）、xlsx（9 月新契约保单清单）、pdf（等保测评摘要）、jpg 聊天截图、eml 转发（医疗直连账号续期）、GBK eml（电销质检周报）、yaml 配置（医疗直连网关）、netdev（互联网防火墙）、adoc（展业部署手册）、UTF-16 log（再保库 ERRORLOG）、mht（外包接入说明）。正文与场景一致，无占位文字。docx/docm 的“重复段落”全部是表格单元格里的短值（“三级”“通过”、人名、日期、序号），不是重复正文。另：spot2 用 manifest 的 password 字段解密而 manifest 不存该字段，抽查加密文件（kdbx、加密 pdf）时会显示文本段 0，其埋设值已由 validate 用口令核验。
- 全量扫描：需求列出的 6 个占位词命中 0；跨文件重复的中文长句（≥25 字）0 条。
- 跨行业相似度（在 testdata 下运行 `python3 /mnt/project-files/duet-industries/notes/xcheck.py insurance`）：`insurance 3`。剩下 3 条都属于返工说明列出的例外：2 条是 .doc / .xlsm 里 OLE/VBA 二进制结构被解成汉字的乱码，1 条是工具包在 Excel 风格截图上自动绘制的功能区标签（`images.py` 第 1292 行的 tabs 列表），没有场景相似度超过 0.7 的条目。
- 人工看了 1 张图片（聊天截图 jpg）：ASCII 文字正常，中文画成方块，与说明第 47 行“Linux 上回退纯 Python、中文画成方块是预期的”一致。

## 3. 没做到的地方与不满意的样本

- windows_check 的 7z、tar、ssh-keygen、certutil、.NET、System.Drawing、Edge、Windows.Data.Pdf、Jet、RichEdit 共 10 项在 Linux 上跳过，未验证，需要在 Windows 上复验（第 6.2 节）。
- 11 张图片在本环境由纯 Python 后端渲染，中文全部是占位方块，`ocr_text` 登记的是应绘制的文字；在 Windows 上重新生成后才会画出真实中文（字节会变，确定性比较需在同一后端下进行）。
- 附录 B 中 xlsb、ppt、wps、dps、evtx、mdb 6 项工具包不支持，按 gaps 登记，未生成。
- 华为 VRP、H3C Comware、FinalShell 的口令密文是工具包生成的格式正确的虚构密文，不能被真实算法解开；Cisco type 5/7/9、FortiOS ENC、SecureCRT、Navicat、Xshell 用的是真实算法。
- 7z 用纯 Python 的 `seven_zip_py`（不加密）；加密压缩包只有 ZipCrypto zip 一种；rar 只有存储方式。
- KeePass 库只有 6 个条目；展业 App 的 SQLite 缓存 3 张表（3 + 36 + 3 行），体量偏小。
- 开发过程中用私有调试脚本以 `quota=False` 运行，直到第一次完整运行才发现 4 份 docx/docm 正文不足 1500 字、mac 实体 0 个、department 实体 2 个；已补写实质段落（投产前检查清单、上季度报送复盘、故障处理、渠道差异），在 VPN 审计导出里加入终端 MAC 列，在审批单里登记会签部门，之后达标。
- 初版 manifest 的场景描述有不少沿用了 energy 的句式（98 个文件与 energy 某条场景相似度 ≥0.55，最高 1.00）；文件正文里也有 3 句与 energy 完全相同（证书导入口令说明末句、合同生效条款、登录页提示语）。已改写 82 条场景和这 3 句，复查结果见第 2 节。
- 初稿有 10 条场景/正文与先完成的行业过于相似（xcheck 第一轮统计），除 3 条例外外已改写：展业 App 后端部署手册、再保库 ERRORLOG 两份文件整份按本行业重写（前者改为投保、人脸核身、核保三条链路与灰度发布步骤，后者改为分出保费月结作业、事务日志备份和对账工具撞禁用 sa 的记录），等保测评摘要结论句、terraform.tfvars 注释、外包接入说明网页各改写一句。在此之前已自查改写过 81 条场景和 3 句正文（见上一条）。
- 工具包运行时会在 `testdata/tools/.fmtkit-cache/` 写缓存文件（工具包自身行为，源码 sha256 一致），不属于本行业产物。

## 4. 绕开的工具包缺陷

详细记录见 `/mnt/project-files/duet-industries/notes/insurance-toolkit-defects.md`。

### 4.1 properties 值转义后抽取端不反转义

同 energy 报告 4.1。本行业的值 `Aml#Hy2024` 经 `write_properties` 写成 `Aml\#Hy2024`，抽取后找不到原值（已复现）。绕开：`反洗钱/aml-engine/application.properties` 改用 `write_text(..., ext="properties", marker_prefix="# ")` 手写，值不转义。

### 4.2 xls / et 的 Workbook 流在 BIFF 解析后仍做二进制字符串扫描，抽出乱码汉字

- 现象：`extract.py` 对 CFB 里的 `Workbook`/`Book` 流在逐记录解析之后仍调用 `scan_strings(sdata, 3)`。`scan_strings` 按奇数字节对齐解码 UTF-16LE，DBCELL 记录的行偏移数组（如每行 0x0070 字节）变成“瀀瀀瀀……”这样的连续汉字。两个无关的 xls/et 只要某个 32 行块每行单元格字节数相同，就抽出完全相同的乱码“长句”，dupcheck 计为跨文件重复。本行业初版命中 1 条（外包付款明细 .xls 与坐席排班 .et）。validate 不受影响。
- 最小复现：

  ```python
  from fmtkit import xls, extract as X
  import re
  a = xls.xls_workbook(sheets=[{"name": "S", "rows": [["a%d" % i, "b", "c", "d", "e", "f", i, "g"] for i in range(40)]}])
  t = "\n".join(X.extract(a.data, "t.xls").texts)
  print(bool(re.search(r"[一-鿿]{8,}", t)))   # True
  ```

- 绕开：付款明细加了只在部分行出现的“备注”列，坐席排班表周末只排早班、晚班留空，两文件行长不再相同，dupcheck 回到 0。乱码仍留在两个文件的抽取文本里。
- 建议修改（未在工具包副本上验证，只给出思路）：BIFF 解析没有致命问题时跳过对 Workbook/Book 流的 `scan_strings`：

```diff
--- a/fmtkit/extract.py
+++ b/fmtkit/extract.py
@@ -1817,7 +1817,8 @@
         if _SUBSTG.match(leaf):
             continue
-        if leaf in ("Workbook", "Book") or "/VBA/" in "/" + path:
+        if leaf in ("Workbook", "Book") and biff_ok:
+            continue
+        if leaf in ("Workbook", "Book") or "/VBA/" in "/" + path:
             ex.add(*scan_strings(sdata, 3))
             continue
```

  （`biff_ok` 需要由前面的 BIFF 解析调用返回，具体变量名要按 `_extract_cfb` 的实际结构调整。）

### 4.3 短于 /24 的点分掩码被 validate 当作非保留地址

- 现象：`opsfmt.write_fortigate` 接口地址写 `10.41.0.254/16` 时输出 `set ip 10.41.0.254 255.255.0.0`，validate 报警告“正文中出现非保留的地址：IPv4 255.255.0.0”。`conventions.allowed_special_ipv4` 只含 `255.255.255.0/24`，`ids.ip_allowed("255.255.0.0")` 为 False。
- 最小复现：`python3 -c "import sys; sys.path.insert(0,'.'); from fmtkit import ids; print(ids.ip_allowed('255.255.0.0'))"` 输出 `False`。
- 绕开：防火墙内网口改用 /24。
- 建议：`allowed_special_ipv4` 增加 `255.0.0.0/8`，覆盖全部点分掩码。

### 4.4 使用中遇到、但不算缺陷的情况

- 带 `charset="gbk"`、base64 正文的 eml 声明 `non_utf8_encoding` 会被 validate 判为“文件是 UTF-8 编码”而报错（判定看整封邮件原始字节）；已去掉该声明，energy 的 GBK 邮件同样未声明。
- `images` 写 TIFF 默认不压缩，扫描件会超过单文件上限；与 energy 一样临时 `set_tiff_compression("lzw")`，在 finally 中恢复。

## 附：文件计划与场景清单

| # | 路径 | format | 场景 |
|---:|---|---|---|
| 1 | 个险事业部/2026年8月代理人佣金核算表.xlsx | xlsx | 个险事业部佣金核算专员车晓燕 9 月初从代理人管理系统导出、加工后交财务部萧敏发放的 8 月佣金核算表，身份证与工资卡号两列被隐藏 |
| 2 | 个险事业部/2026年四季度个险冲刺启动会（宏版·倒计时）.pptm | pptm | 邬建平在 9 月 28 日个险四季度冲刺动员会上放映的 pptm，宏驱动倒计时页，另列出各营业部联系人与激励方案 |
| 3 | 代理人系统/agent-db/my.cnf | cfg | 佣金月结跑批时秦朗不想每次输口令，在代理人库服务器 my.cnf 的 [client] 段加上了管理员账号与口令 |
| 4 | 代理人系统/agent-web/WEB-INF/classes/datasource.xml | xml | 云帆信科为代理人系统打的 WAR 包自带的数据源配置，测试与生产共用一套口令，包放在发布共享上 |
| 5 | 代理人系统/agent-web/src/views/Login.vue | vue | 代理人管理系统登录页组件，演示模式自动填充管理员账号口令，给营业部内勤培训时用后一直没关 |
| 6 | 代理人系统/db/init_agentdb.sql | sql | 云帆驻场为搭代理人系统测试环境从生产 agentdb 拷出的建库语句，内勤与营业部经理账号带着无盐 MD5 摘要，邮件参数表连 SMTP 口令一起导出 |
| 7 | 代理人系统/tools/license_remind/license_remind.rb | rb | 卢佳琪 2 月编写、每周一由计划任务执行的代理人执业证到期提醒，连接代理人库和发信 SMTP 的口令写在脚本中 |
| 8 | 信息技术部/2026年度信息安全检查方案与整改报告.docx | docx | 合规与风控部信息安全合规专员晏子健 2026 年 9 月牵头编写、信息技术部部长宋景川修订的年度信息安全检查报告，数据库管理员秦朗在批注里写出了核心库 SYS 口令 |
| 9 | 信息技术部/ODBC/odbc.ini | odbc_ini | 经营分析报表机上的 ODBC 数据源定义，取精算平台和数据中台 ClickHouse 数据用的两个账号口令写在 DSN 里 |
| 10 | 信息技术部/Oracle客户端/tnsnames.ora | tnsnames | Oracle 客户端连接描述文件，HYCORE 带同城备库的 failover 地址列表，另有银保通前置库、反洗钱库与灾备库别名 |
| 11 | 信息技术部/SSL VPN登录审计导出（2026-07）.csv | csv | 戚文博为 7 月保全升级期间外包远程运维复盘导出的 VPN 登录审计，用来核对云帆驻场是否共用账号 |
| 12 | 信息技术部/scripts/New-SeatAccounts.ps1 | ps1 | 电销中心每批新坐席入职时由杭晓蕾运行的建号脚本，域管理员凭据和新坐席统一初始口令硬编码在脚本开头 |
| 13 | 信息技术部/syslog/rsyslog-forward.conf | conf | 等保整改要求日志集中留存，戚文博 4 月在日志汇聚服务器上配置的 rsyslog 转发规则 |
| 14 | 信息技术部/域账号导出（2026-04-30）.txt | txt | 4 月底离职账号清理前，杭晓蕾用 Export-Csv 默认的 Unicode 编码导出的 AD 用户清单，字段含手机号、工号和所属组 |
| 15 | 信息技术部/外包与合作方VPN账号开通清单（2026年7月）.pdf | pdf | 信息技术部戚文博 7 月保全升级前给 4 家外包与合作方开通 VPN 后导出的账号清单，全部账号用同一个初始口令，云帆驻场还有一个共用账号 |
| 16 | 信息技术部/汇报材料/2025年度信息科技工作总结与2026年规划.pptx | pptx | 宋景川 1 月年度工作会上的信息科技汇报，讲稿备注和一张隐藏页里留有影像 NAS、域管理员和网络设备口令 |
| 17 | 信息技术部/版本发布/核心系统V7.3保全模块升级包.zip | zip | 云帆信科交付的核心系统保全模块升级包（三层嵌套 zip），最内层部署脚本映射发布共享时写了部署服务账号口令 |
| 18 | 信息技术部/网络拓扑/外联前置区逻辑图.drawio | drawio | 银保部蓝天佑为江州农商银行接入画的外联前置区逻辑图（draw.io 双页），银保通前置节点属性里留了银行侧初始口令 |
| 19 | 信息技术部/网络拓扑/恒岳人寿数据中心网络拓扑（2026Q3）.vsdx | vsdx | 三季度保全升级后戚文博重画的数据中心 Visio 拓扑，核心交换机图元的形状数据字段带出了 SNMP 写团体名 |
| 20 | 信息技术部/运维口令库/信息技术部运维口令库.kdbx | kdbx | 年度检查整改后启用的信息技术部 KeePass 库，收录域管理员、堡垒机、核心库、银保通前置和偿付能力报送平台口令 |
| 21 | 信息技术部/运维手册/坐席终端补丁与录音插件更新指引.pdf | pdf | 信息技术部运维工程师万子豪 8 月编写的坐席终端补丁指引 PDF，Launch 链接直接指向共享目录里的补丁脚本和插件安装程序 |
| 22 | 信息技术部/运维手册/外联路由器日常巡检手册.rst | rst | 外联路由器巡检手册的 Sphinx 源文件，戚文博把登录步骤写得很细，netops 本地账号口令和 enable 口令都在里面 |
| 23 | 信息技术部/运维终端hosts/hosts | noext | 3 月内网 DNS 宕机时，万子豪为恢复柜面访问在运维终端 hosts 里手工绑定了核心、影像、银保通等系统地址，事后没有撤回 |
| 24 | 信息技术部/重要业务系统账号台账（2026版）.xlsx | xlsx | 年度检查要求废止的 Excel 账号台账，戚文博维护、杭晓蕾 4 月底复核，口令列在隐藏表，云 AK/SK 藏在 veryHidden 表 |
| 25 | 公文/关于开展2026年反洗钱客户身份资料专项检查的通知.ofd | ofd | 11 月 3 日总公司办公室发文、江州分公司在公文系统下载的 OFD 通知，部署反洗钱客户身份资料专项检查 |
| 26 | 医疗直连/med-gateway/application.yml | yaml | 医疗直连前置网关的 Spring 配置文件，网关管理端口口令与医院推送接口账号口令都没有使用配置加密 |
| 27 | 医疗直连/接口文档/openapi.yaml | openapi | 发给临澜中心医院信息科的医疗直连 OpenAPI 文档，获取令牌接口的请求示例填的是真实接口账号口令 |
| 28 | 单证管理/单证打印客户端/PrintClient.ini | ini | 单证管理员柏志强电脑上保单打印客户端的配置（GBK、CRLF），因启用了“记住登录”，登录段保存着明文口令 |
| 29 | 反欺诈平台/afp-score/src/main.rs | rs | 云帆信科 5 月用 Rust 重写的反欺诈理赔规则评分服务，Elasticsearch 管理账号口令写进了常量 |
| 30 | 反洗钱/aml-engine/application.properties | properties | 反洗钱监测引擎的 Spring 配置，包含反洗钱库和数据中台 Hive 两套口令 |
| 31 | 合同/核心系统外包开发合同（云帆信科2026）（加密）.pdf | pdf | 信息技术部架构师程立航 3 月与云帆信科签订的 2026 年核心系统外包合同电子版，按合同管理要求加密后发给乙方 |
| 32 | 合同/短信平台年度服务合同（讯达通信2026）.rtf | rtf | 信息技术部闵浩然 2026 年 1 月从合同管理系统导出的短信通道年度服务合同 RTF 文本，第三条写着通道接口初始口令 |
| 33 | 合规与风控部/2025年度核心业务系统等级保护测评报告（摘要）.pdf | pdf | 晏子健 1 月根据测评机构正式报告摘编的核心系统等保测评摘要，高风险问题一栏写明了涉事主机和仍在用的出厂口令 |
| 34 | 合规与风控部/反欺诈/反欺诈规则包R2026-09交付.rar | rar | 反欺诈分析师整理的规则包交付（RAR），部署说明里写着规则管理后台账号口令 |
| 35 | 合规与风控部/反欺诈重点关注名单（2026Q3）.xlsx | xlsx | 合规与风控部反欺诈分析师简宁 2026 年 10 月整理的三季度反欺诈重点关注名单，表尾隐藏行里放着反欺诈平台账号，供理赔调查员临时查询 |
| 36 | 培训/展业App与客户信息保护培训.odp | odp | 濮丽娟为 11 月新人岗前培训做的 ODP 课件，讲者备注里顺手记下了培训教室的访客 Wi-Fi 口令 |
| 37 | 备份/录音服务器配置备份/hy-rec01_cfg.dat | binary | 录音服务器 hy-rec01 的二进制配置备份，用 strings 就能读出 recadmin 管理员账号和口令 |
| 38 | 备份/数据库/agentdb_agent-20261001.sql.gz | gz | 代理人管理系统代理人表的夜间导出（gzip），40 名代理人的身份证、手机和佣金银行卡，登录口令为不加盐 MD5 |
| 39 | 备份/数据库/tsrdb-sys_param-20260905.sql.bz2 | bz2 | 电销系统 sys_param 参数表的 bz2 导出，SMTP 口令与外呼平台 CTI 令牌都以明文值存储 |
| 40 | 备份/日志/image-app-logs-202608.7z | 7z | 理赔影像系统 8 月应用日志打包（7z），一条数据库重连日志打印出了影像库账号口令 |
| 41 | 备份/日志/med-gw-auth-20261102.log.xz | xz | 医疗理赔直连前置认证日志归档（xz），医院侧一次失败记录带出了改口令前的旧口令 |
| 42 | 备份/配置备份/recplay-nginx-conf.tgz | tgz | 质检录音回放 Nginx 配置的 tar.gz 备份，反代录音 NAS 时把 NAS 出厂账号编码成固定 Authorization 头 |
| 43 | 备份/配置备份/sms01-etc-20261010.tar | tar | 短信平台 sms01 的 /etc 夜间 tar 备份，sms-relay 生产配置里有讯达通道 secret 和短信库口令 |
| 44 | 客户服务中心/客服工单导出（2026年10月）.xlsx | xlsx | 客户服务中心工单专员农家豪 11 月初从客服系统导出的 10 月工单，录音列直接链接到坐席区录音服务器共享目录 |
| 45 | 客服系统/cs-bot/.env | env | 智能客服机器人容器的环境变量文件，语音识别密钥和 Redis 口令在构建时被 COPY 进了镜像层 |
| 46 | 客服系统/cs-portal/api/recording.php | php | 声远智能交付的坐席录音调取 PHP 接口，用录音服务器管理员账号以 Basic 认证直接取录音 |
| 47 | 客服系统/cs-portal/web.config | xml | 客服门户 IIS 站点报障时客户服务中心把整个站点目录打包给外包排查，web.config 里的连接串没有做加密节保护 |
| 48 | 客服系统/cs-workbench/src/api/request.ts | ts | 客服工作台前端的请求封装，联调阶段为绕过登录写死在请求头里的服务令牌随生产构建发布 |
| 49 | 展业App/android/app/src/main/java/com/hengyue/zhanye/config/ApiConfig.kt | kt | 恒岳展业 App 5.1.3 正式版的安卓配置类，给营业部演示用的代理人账号和对象存储 AK/SK 没有从发布构建里剔除 |
| 50 | 展业App/ios/HengyueZhanye-Config.plist | plist | 展业 App iOS 测试包的配置 plist，联调用的代理人工号和登录口令随测试包发给了营业部试用人员 |
| 51 | 展业App/zhanye-server/config/appsettings.json | json | 展业后端配置文件随代码进了内部 Git，提交人闵浩然，库口令、JWT 签名密钥和人脸核身接口密钥同在一个 JSON 里 |
| 52 | 展业App/客户端缓存/zhanye_cache.db | sqlite | 营业部经理薄云飞手机换机时导出的展业 App 本地 SQLite 缓存，保存了未提交投保单的投保人身份证和手机号 |
| 53 | 展业App/展业App后端部署手册.adoc | adoc | 闵浩然写给云帆驻场的展业后端发布手册，交代投保、人脸核身、核保三条链路和灰度步骤，生产 yml 连同库口令原样摘录在里面 |
| 54 | 展业App/接口调试/展业App接口.postman_collection.json | postman | 展业后端联调用的 Postman 集合，环境指向生产，集合变量 admin_pass 和 bearer 令牌随集合一并导出共享 |
| 55 | 应急预案/核心业务系统同城灾备切换演练预案.odt | odt | 信息技术部数据库管理员秦朗 2026 年 5 月用 LibreOffice 起草的核心系统同城灾备切换演练预案，网络安全工程师戚文博在存储一段批注里写出了出厂口令 |
| 56 | 开发调试/客服系统登录抓包（2026-05-21）.har | har | 客服主管反映工作台登录慢，农家豪抓包导出的 HAR，登录请求体里有包晓萌的口令，响应里有会话令牌 |
| 57 | 影像系统/ImageSync/ClaimImageSync.cs | cs | 云帆信科交付的分公司理赔扫描站影像同步 C# 程序，影像库连接串和 NAS 出厂口令以常量写在类里 |
| 58 | 影像系统/img-sync/sync.cfg | cfg | 理赔影像分公司同步程序的配置，影像 NAS 仍使用出厂管理口令 |
| 59 | 影像系统/scripts/backup_imagedb.sh | sh | 理赔影像库凌晨的 mysqldump 备份脚本，导出结果推到影像 NAS，影像库账号口令以 shell 变量出现在脚本头部 |
| 60 | 截图/代理人佣金系统发放明细截图.bmp | bmp | 个险事业部车晓燕 9 月向信息技术部反映佣金导出乱码时截的发放明细画面，含代理人工资卡号 |
| 61 | 截图/域控PowerShell批量重置新坐席口令.png | png | 9 月电销中心新进 5 名坐席，杭晓蕾在域控 PowerShell 里批量重置口令后截图发到运维群，命令行里能看到统一初始口令 |
| 62 | 截图/堡垒机会话-影像库备份.png | png | 医院直连上线前一周夏婉清在堡垒机会话里手工备份影像库时截的操作过程，备份命令带了影像库口令 |
| 63 | 截图/工位便签照片-VPN与堡垒机.jpg | jpg | 9 月年度检查现场，检查组在信息技术部工位显示器边框上拍到的手写便签，记着 VPN、堡垒机和银保通前置三组口令 |
| 64 | 截图/核心库连接排查截图（保全升级后）.png | png | 夏婉清 7 月 19 日保全升级后排查批单数量时截的命令行窗口，sqlplus 命令行里带着核心库应用账号口令 |
| 65 | 截图/理赔运营监控大屏（医疗直连）.webp | webp | 理赔部 6 月医院直连上线后挂在办公区的运营监控大屏截图，角落面板标出了直连前置地址和接口账号 |
| 66 | 截图/短信平台管理后台登录页（记住密码）.gif | gif | 5 月短信通道延迟报障时闵浩然发给讯达通信的登录页截图，浏览器已记住口令并被切到明文显示 |
| 67 | 截图/精算与合同协调群聊天记录（文件口令）.jpg | jpg | 9 月 28 日晚偿付能力编报与外包合同两件事撞在一起，訾凯和程立航在临时协调群里各自贴出了加密文件口令，截图被转存 |
| 68 | 截图/银保通交易查询截图.png | png | 银保部蓝天佑 8 月江州农商银行联调时截给银行看的交易查询页面，列表里有投保人银行卡号 |
| 69 | 扫描件/外包驻场人员身份证信息登记（扫描）.jpg | jpg | 7 月 4 名外包驻场人员办理门禁卡，杭晓蕾手工填写登记表后扫描留档，表里有完整身份证号 |
| 70 | 扫描件/身故理赔受益人信息确认书（CL2026101100062）.tif | tif | 理赔部谭沐阳 10 月调查一件身故理赔时让三位受益人签字确认的信息表，扫描成 TIFF 存入影像系统 |
| 71 | 数据中台/核心库抽数作业部署说明.md | md | 数据库管理员秦朗 7 月保全升级后更新的数据中台抽数作业 README（内部 Git 仓库），直接贴了带口令的核心库连接串 |
| 72 | 日志/bfep/bfep-trade-20260818.log | log | 江州农商银行联调期间 8 月 18 日银保通前置交易日志，出单验签失败时把整条原始报文（含投保人证件与卡号）写进了日志 |
| 73 | 日志/core-batch/eod_20260718.log | log | 7 月 18 日保全模块升级当晚核心日终批处理日志（GBK、CRLF），云帆信科临时打开 DEBUG 级别，把数据源口令打了出来 |
| 74 | 日志/fw-inet/traffic-20260915.log | log | 互联网防火墙 9 月 15 日的转发流量日志片段，年度检查组核实短信平台管理后台 8443 端口对外开放时导出 |
| 75 | 日志/reins-db/ERRORLOG.log | log | 再保系统库 4 月的 SQL Server 错误日志（UTF-16），夹着分出保费月结作业和日志备份记录，泰衡对账工具仍配置 sa，一直撞在已禁用的登录名上 |
| 76 | 日志/sslvpn/sslvpn-auth-2026-07-20.log | log | 保全模块上线次日（7 月 20 日）的外包接入网关认证记录：中午 admin 被连续试错，入夜排查 RADIUS 时开了调试级别，云帆共用账号的口令就此落进日志 |
| 77 | 日志/zhanye-nginx/access.log | log | 9 月 29 日季末冲刺日早高峰的展业后端 Nginx 访问日志，后台管理页把管理员令牌拼在 URL 查询串里被完整记录 |
| 78 | 核心业务系统/core-batch/src/main/java/com/hengyue/core/batch/renewal/RenewalDeductJob.java | java | 云帆信科写的续期扣款文件生成批处理 Java 类，配置中心失效时用的兜底核心库账号口令写在常量里 |
| 79 | 档案/2018年核心业务系统上线移交清单.doc | doc | 2018 年新一代核心业务系统上线时云帆信科移交、档案室保存至今的 Word 97 格式移交清单，2026 年年度检查调阅档案时发现里面写着核心库应用账号口令，且口令至今未改 |
| 80 | 理赔部/再保摊回/2026年三季度重疾理赔摊回资料（加密）.zip | zip | 理赔部共享盘留档的摊回资料加密包，清单列出 30 名重疾被保险人的身份证号、手机号与诊断 |
| 81 | 理赔部/医疗理赔直连接口说明V2.1（临澜市中心医院）.docx | docx | 信息技术部夏婉清编写、架构师程立航 6 月 5 日上线前以修订模式更新的医疗理赔直连接口说明，修订痕迹同时保留了联调期旧口令与上线后新口令，发给了临澜市中心医院信息科和博衍医疗 |
| 82 | 理赔部/影像归档/重疾理赔案件材料（CL2026091800417，扫描件）.pdf | pdf | 理赔部影像录入员符晓 9 月 18 日扫描归档的一件重大疾病理赔材料，含出院记录和理赔申请书，影像同步到理赔影像系统时另存了一份 PDF |
| 83 | 理赔部/理赔值班交接记录（2026-10-08夜班）.txt | txt | 理赔部理赔审核员甘小雨 10 月 8 日国庆后首个夜班结束时写的交接记录（记事本另存为 ANSI），记了影像库排查用的口令 |
| 84 | 理赔部/理赔时效统计（2026年1-9月）.xlsm | xlsm | 理赔部经理骆振东 10 月为季度经营分析会准备的理赔时效统计带宏工作簿，宏按案件类型汇总平均时效 |
| 85 | 电子保单归档上云/main.tf | tf | 电子保单 PDF 归档上云试点的 Terraform 定义，RDS 索引库账号资源块中的 account_password 是明文 |
| 86 | 电子保单归档上云/terraform.tfstate | tfstate | 试点资源创建后 Terraform 回写的状态文件，索引库账号口令虽标了 sensitive，在 state 里仍可直接读出 |
| 87 | 电子保单归档上云/terraform.tfvars | tfvars | 卢佳琪为电子保单归档试点在本机 apply 时用的变量文件，阿里云 AccessKey 对和 main.tf 放在一起 |
| 88 | 电销中心/2026年11月坐席排班表.et | et | 电销中心坐席班长宫月用 WPS 表格排的 11 月坐席班表，表尾写了新坐席的统一初始口令 |
| 89 | 电销中心/2026年11月外呼名单（数据中台出数）.csv | csv | 电销中心坐席班长阙敏 10 月底从数据中台取出、准备导入声远智能外呼平台的 11 月外呼名单（Excel 另存为 CSV，GBK） |
| 90 | 电销中心/2026年三季度电销质检报告.pptx | pptx | 电销中心质检主管栾宇 2026 年 10 月中旬在季度经营分析会上汇报的三季度电销质检报告 |
| 91 | 电销中心/tsr-qc-deploy/docker-compose.yaml | yaml | 声远智能交付的电销质检引擎 compose 文件，电销库口令和 Redis 口令写在环境变量与启动命令里 |
| 92 | 电销中心/坐席终端/坐席终端自动登录.reg | reg | 声远智能部署坐席终端时留下的注册表导入文件，让坐席终端开机自动以本地 seat 账号登录 |
| 93 | 电销中心/质检坐席/映射录音共享.bat | bat | 电销质检坐席每次开机自动执行的批处理（GBK 编码），net use 映射录音共享时质检服务账号口令就写在命令行参数里 |
| 94 | 电销中心/软电话批量配置/softphone-batch.conf | conf | 声远智能工程师 9 月用 Windows 批量配置工具导出的 8 个坐席软电话注册清单（CRLF），全部使用统一初始口令 |
| 95 | 短信平台/sms-relay/relay.toml | toml | 短信平台中继程序的 TOML 配置，保存了讯达通信通道账号口令和 Redis 连接串 |
| 96 | 短信平台/tools/smsaudit/main.go | go | 闵浩然 3 月写的短信平台审计小工具，统计发送量并检查营销用语，数据库口令与机器人令牌写在常量里 |
| 97 | 精算部/2026年第三季度偿付能力报告编报计划（加密）.docx | docx | 精算部偿付能力专员訾凯 2026 年 9 月底编制的三季度偿付能力报告编报计划，含未披露的充足率测算，按总精算师要求用 Word 口令加密后发给编报小组 |
| 98 | 精算部/reserve-check/reserve_check.py | py | 精算分析师冷雪 4 月写的净保费准备金比对脚本，连精算平台的口令写在 DSN 常量里 |
| 99 | 精算部/保单级现金流数据字段导出.tsv | tsv | 精算分析师冷雪 4 月为偿二代模型升级从精算平台导出的 180 个保单级现金流字段清单，文件头记了导出账号 |
| 100 | 精算部/经验分析/2026年退保率经验分析.ipynb | ipynb | 冷雪的退保率经验分析笔记本，第一个代码单元用 psycopg2 直连精算平台，账号口令写在 connect 参数中 |
| 101 | 精算部/经验发生率假设表（2026版，LibreOffice）.ods | ods | 精算部精算分析师冷雪 2026 年 4 月用 LibreOffice 维护的重疾经验发生率假设表，隐藏工作表记着精算平台取数账号 |
| 102 | 综合管理/内网门户/客户信息保护宣传月通知.html | html | 内网门户 11 月客户信息保护宣传月通知的离线副本，正文嵌入一张 1×1 外链图片用于访问追踪 |
| 103 | 网络设备/互联网区/HY-FW-INET01_full-config.conf | netdev | 互联网出口防火墙整机配置备份，涉及再保数据交换隧道 TO-TAIHENG-RE 的预共享密钥和对接 AD 认证的绑定口令 |
| 104 | 网络设备/坐席区/HY-CC-SW01.cfg | netdev | 坐席网段隔离改造立项前，网络组导出的坐席区接入交换机配置作为改造基线，netops 账号口令以 simple 方式存储 |
| 105 | 网络设备/外联前置区/HY-EXT-RTR01_running-config.cfg | netdev | 8 月接入江州农商银行专线后保存的外联路由器配置备份，外包账号 yf_support 用可逆的 type 7 存储，SNMP 只读仍是 public |
| 106 | 网络设备/数据中心核心/HY-DC-CORE01_display-current.cfg | netdev | 年度检查组为核对五个业务分区的网关地址，要求网络组导出的数据中心核心交换机当前配置 |
| 107 | 证书/ca/恒岳人寿内部根CA.cer | cer | 根证书的 DER 编码副本，银保通前置与录音服务器的导入界面只认二进制格式 |
| 108 | 证书/ca/恒岳人寿内部根CA.crt | crt | 恒岳人寿自建 PKI 的根证书，信息技术部通过组策略推送到办公终端和坐席终端的受信任根存储 |
| 109 | 证书/core-portal/core-portal-iis.pfx | pfx | 柜面与客服访问核心系统门户所用证书的 PKCS#12 包，服务器证书和私钥受口令保护，随附的恒岳根 CA 未加密 |
| 110 | 证书/core-portal/portal.hengyue-life.der | der | 柜面与客服使用的核心系统门户 HTTPS 证书（DER），提交给等保测评机构核对 |
| 111 | 证书/med-gw/med-gw-fullchain.pem | pem | 医疗理赔直连前置的双向 TLS 服务器证书链（服务器证书 + 内部根 CA），上线前发给医院信息科导入 |
| 112 | 证书/med-gw/med-gw.hengyue-life.p12 | p12 | 为方便博衍医疗在网关宕机时重装，医疗直连前置证书与私钥另打了一个 PKCS#12 包 |
| 113 | 证书/med-gw/med-gw.key | key_pem | 博衍医疗索要的医疗直连前置 TLS 私钥（PEM，没有口令保护），和证书链一起放在信息技术部共享目录 |
| 114 | 证书/reins/keystore.jks | jks | 泰衡再保数据交换用的再保系统 HTTPS 证书库，云帆部署时口令没改，还是 keytool 文档里那个默认值 |
| 115 | 证书/reins/server.xml | xml | 再保系统 Tomcat 主配置，8443 HTTPS 连接器的 keystorePass 属性直接给出了密钥库口令 |
| 116 | 证书/证书导入口令（勿外传）.txt | txt | 程立航 6 月登记的证书导入口令清单，医疗直连 p12 与核心门户 pfx 的打开口令逐条写明 |
| 117 | 财务部/2025年度信息化外包与通道服务付款明细.xls | xls | 年审会计师要求提供信息化外包付款流水，应超 1 月从财务系统导出的老版 xls，列有四家外包与通道供应商的收款账号和信用代码 |
| 118 | 运维密钥/bastion/id_ed25519 | key_openssh | 戚文博登录运维堡垒机所用的 OpenSSH ed25519 私钥，生成时没有设置私钥口令 |
| 119 | 运维密钥/bastion/id_ed25519.pub | ssh_pub | 与戚文博堡垒机私钥配对的公钥，末尾注释带出了他的账号和堡垒机完整主机名 |
| 120 | 运维密钥/bastion/known_hosts | known_hosts | 戚文博笔记本 ~/.ssh 下的主机指纹记录，条目做了 HMAC 哈希，但堡垒机、核心批处理等地址可按 10.41.0.0/16 枚举还原 |
| 121 | 运维密钥/bastion/ssh_config | ssh_config | 戚文博运维笔记本的 ~/.ssh/config，经堡垒机 ProxyJump 到核心批处理、展业后端和医疗直连前置，展业后端还关闭了主机指纹校验 |
| 122 | 运维密钥/core-batch/authorized_keys | authorized_keys | 核心批处理 root 的公钥授权文件，除限定来源的运维密钥外，还留着云帆驻场 yf-kemy 的 RSA 公钥 |
| 123 | 运维密钥/外包/yf-kemy.ppk | ppk | 云帆信科驻场负责人交给信息技术部登记的 PuTTY 私钥，用于登录核心批处理服务器 |
| 124 | 运营中心/2026年9月新契约保单清单（回访与佣金核对）.xlsx | xlsx | 运营中心新契约专员温雅 10 月初从核心业务系统导出的 9 月新契约保单清单，含投保人身份证、手机和扣款卡号，邮件发给个险事业部和银保部做回访与佣金核对，卡号列只是被隐藏 |
| 125 | 运营中心/保全/保全批改批量脚本说明.txt | zip | 保全主管苗婧把批量批改脚本打成 zip、改后缀为 .txt 发给开发，脚本直连核心库并写着 pos_batch 账号口令 |
| 126 | 运营中心/单证岗电脑/自动登录打印服务.vbs | vbs | 单证岗电脑开班时自动登录保单打印服务的 VBS（ANSI 编码），脚本用 Const 声明了打印服务账号和口令 |
| 127 | 运营中心/核保规则说明（2026版）.docx | docx | 运营中心核保师尚青 2026 年 3 月整理、鲁海鹰审定的 2026 版个人寿险核保规则说明，向各渠道下发前定稿 |
| 128 | 运营中心/核心系统保全批处理运维交接说明（夏婉清→万子豪）.docx | docx | 信息技术部核心系统运维工程师夏婉清 2026 年 7 月保全模块升级后转岗前写给万子豪的批处理交接说明，核心库口令写成了隐藏文字，正文贴了一张批处理服务器命令行截图 |
| 129 | 远程运维/FinalShell/conn/展业App后端.json | finalshell | 闵浩然在 FinalShell 里为展业后端 zy-app01 建的 root 连接，导出 json 的 password 字段可被还原 |
| 130 | 远程运维/MobaXterm/恒岳人寿运维会话.mxtsessions | mobaxterm | 万子豪换电脑前从 MobaXterm 导出的会话清单，影像 NAS 仍走 Telnet，另含堡垒机、再保应用和录音服务器 |
| 131 | 远程运维/Navicat/代理人与电销数据库连接.ncx | ncx | 秦朗为季度佣金核对导出的 Navicat 连接文件，代理人库连接配置了经堡垒机的 SSH 隧道，隧道与库口令一并导出 |
| 132 | 远程运维/RDP/再保系统应用服务器.rdp | rdp | 财务部会计应超桌面上保存口令的再保系统应用服务器远程桌面连接，季末与泰衡再保对账时使用 |
| 133 | 远程运维/SecureCRT/Sessions/银保通前置.ini | securecrt | 银保部蓝天佑 SecureCRT 里保存口令的银保通前置会话 |
| 134 | 远程运维/VPN/恒岳人寿外包远程运维.ovpn | ovpn | 信息技术部为云帆驻场负责人柯明远单独签发的 OpenVPN 客户端文件，auth-user-pass 段内联了账号口令，导入即可连接 |
| 135 | 远程运维/WireGuard/总公司到同城灾备.conf | wireguard | 核心库备份与 Data Guard 管理流量去往同城灾备中心所走的 WireGuard 隧道，接口私钥与对端预共享密钥明文出现在 conf 中 |
| 136 | 远程运维/Xshell/核心批处理-root.xsh | xsh | 核心批处理服务器 root 的 Xshell 会话文件，口令以 Xshell 6 的可逆加密存储，并且与核心库应用账号同口令 |
| 137 | 远程运维/外包远程运维接入说明（网页存档）.mht | mht | 博衍医疗驻场工程师从内网门户另存的外包接入说明网页（MHT 单文件），写有外包 VPN 统一初始口令 |
| 138 | 邮件/信息技术部/2026-09-30 运维口令库启用通知.eml | eml | 信息技术部部长宋景川群发的运维口令库启用通知，作为年度检查整改项，正文直接写了 KeePass 主口令 |
| 139 | 邮件/信息技术部/Fw 医疗直连前置接口账号续期申请.eml | eml | 核心系统运维工程师把博衍医疗的接口账号续期申请作为附件转发给部长，内层邮件里有医院直连接口口令 |
| 140 | 邮件/合规与风控部/【年度检查】请于9月12日前完成个人账号安全自查.eml | eml | 合规与风控部群发的年度检查自查通知（HTML），嵌了外链跟踪像素，并把检查发现的在用弱口令写进正文 |
| 141 | 邮件/理赔部/Re 摊回资料压缩包口令.eml | eml | 四分钟后祁峰在同一邮件线程里回复压缩包口令，还抄送了泰衡再保寿险再保部的公共邮箱 |
| 142 | 邮件/理赔部/三季度重疾理赔摊回资料（附件加密）.eml | eml | 核赔师祁峰向泰衡再保寄送三季度 30 件重疾理赔摊回资料，加密 zip 附件里有被保险人诊断和赔付金额 |
| 143 | 邮件/电销中心/电销质检周报（第42周）.eml | eml | 质检主管用 Foxmail 发的 GBK 编码电销质检周报，附件含被抽检客户的姓名和手机号，并抄送外呼平台厂商 |
| 144 | 邮件/财务部/泰衡再保2026年三季度再保账单.msg | msg | 泰衡再保边晨光发给财务部季红霞的三季度再保账单（Outlook msg），正文写有收款账号和统一社会信用代码 |
| 145 | 银保通/bfep-tools/bfep_pack.c | c | 银保部蓝天佑 8 月江州农商银行联调时写的银保通报文打包工具 C 源码，前置登录口令和 MAC 密钥写在宏定义里 |
| 146 | 银保部/历史资料/2017年银保通一期验收资料.zip | zip | 2017 年银保通一期上线验收时云帆移交的资料包（GBK 文件名），清单中的前置机口令至今没有更换 |
| 147 | 银保部/合作银行网点与客户经理名单（2026年11月）.xlsx | xlsx | 银保部银保渠道经理储佳怡 11 月按银行报送汇总的网点与客户经理名单，用于在银保通前置控制可出单的柜员号 |
| 148 | 银保部/银保通新增合作银行接入审批单-江州农商银行-202608.docm | docm | 银保部银保通运维支持蓝天佑 2026 年 8 月为江州农商银行接入银保通前置填写的带宏审批单，开通信息栏写了银行侧登录账号的初始口令 |
