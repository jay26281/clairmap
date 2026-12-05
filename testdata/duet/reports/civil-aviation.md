# civil-aviation（民航）测试语料报告

生成脚本由三部分组成：
- `testdata/generators/civil-aviation.py`：单位画像与入口；
- `testdata/generators/civil-aviation/`：业务模块目录，含 office、sheets、pdfimg、text、code、ops、mailarc 七个模块和 `_util.py`；
- 共享工具 `testdata/generators/_lib/`，未改动。

模块目录名带连字符，不能直接 `import`。入口脚本里的 `_load_pkg()` 用 `importlib.util.spec_from_file_location` 把 `civil-aviation/__init__.py` 以包名 `civil_aviation` 载入，并登记到 `sys.modules`。七个模块再以 `civil_aviation.<模块>` 逐个载入，模块间用相对导入（`from ._util import …`）。

全部内容虚构。单位、人员、厂商、机场、航点、机号、系统名均为编造；航空公司二字/三字代码与机型名（NX320、WX350）也是虚构的。域名只用 `*.example`，公网地址只用 192.0.2.0/24、198.51.100.0/24、203.0.113.0/24，云密钥只用 EXAMPLE 形式的虚构值。生成按固定种子进行，PYTHONHASHSEED 不同时输出逐字节一致。

## 0. 单位画像摘要

- 单位：穹翼航空股份有限公司（Qiongyi Airlines Co., Ltd.，虚构二字代码 QY、三字代码 QYA，呼号 QIONGYI）。
  - 主运营基地：澜州云栖国际机场（虚构代码 LZY）。
  - 域名 `qiongyi-air.example`，AD 域 `corp.qiongyi-air.example`（NetBIOS 名 QIONGYI）。
  - 虚构航点 10 个。
- 机队（虚构）：NX320 窄体 24 架（B-Q301～B-Q324），WX350 宽体 6 架（B-Q501～B-Q506）。
- 部门 11 个：运行控制中心、机务工程部、信息技术部、市场销售部、地面服务部、安全监察部、飞行部、客舱服务部、货运部、财务部、综合管理部。
- 人员 48 名。每人有姓名、拼音账号、部门、岗位、工号（QY 加 6 位数字，如 QY208031）、手机、邮箱、身份证号和分机，按固定种子生成。
- 业务系统 15 个：
  - 旅客服务：离港系统接口（离港前置）、订座与电子客票、常旅客、行李查询、官网与 App 后端；
  - 运行：运行控制、机组排班、ACARS 地空数据链网关；
  - 机务：机务维修、飞行品质监控（QAR 译码）、航材管理；
  - 机场与接入：地服保障、机场 VPN 接入；
  - 基础设施：统一身份认证（AD 域）、运维堡垒机。
- 网络：办公与业务网 10.101.0.0/16，按区分段：

  | 区 | 网段 |
  |---|---|
  | 核心 | .0 |
  | 数据中心 | .10 |
  | 应用区 | .20 |
  | 运控区 | .30 |
  | 机务区 | .40 |
  | 机场接入区 | .50 |
  | 自助值机 | .52 |
  | 桌面 | .100/22 |
  | VPN 地址池 | .200 |

  - 互联网出口 203.0.113.32/28，与机场集团互联 198.51.100.64/28，地空数据链服务商接入 192.0.2.128/27。
  - 核心设备 4 台，各一种风格：QY-HQ-CORE01（华为）、QY-FW-INET01（FortiGate）、LZY-APT-RTR01（Cisco）、LZY-HGR-SW01（H3C）。另有机场 VPN 网关 QY-AVPN。
- 外部合作方 6 家（虚构）：
  - 云衡航信：订座离港托管、CUPPS 客户端；
  - 翼维航空：外委维修、C 检；
  - 衡宇航材：航材寄售；
  - 星舟数据：QAR 译码；
  - 云栖机场地服；
  - 云程数据链：ACARS 地空数据链。
- 时间线：2026 年 3 月到 11 月。
  - 7 月暑运包机；7 月 18 日强对流大面积延误。
  - 8 月 B-Q306 在翼维航空做 C 检。
  - 9 月 15 日离港前置机迁移割接；9 月网络安全周。
  - 10 月 25 日冬春航季换季。
- 共用口令 14 组：
  - 离港前置、运控、机场 VPN（弱）、网络设备（弱）、域管理员；
  - 机务库、常旅客、机组排班、QAR、订座接口；
  - 自助值机厂家默认口令、官网 App 后端、SNMP 只读/读写。

  它们在不同格式的文件里重复出现，形成 17 个跨 ≥3 种格式的口令复用组（生成器统计行 `reuse_groups=17`）。

## 1. 数量统计

文件 147 个，埋设值 984 个。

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
| ip | 105 | domain | 11 |
| url | 27 | email | 51 |
| phone | 157 | id_card | 36 |
| bank_card | 6 | uscc | 5 |
| account | 124 | credential | 143 |
| private_key | 4 | access_key | 13 |
| connection_string | 8 | password_hash | 31 |
| certificate | 5 | mac | 6 |
| cidr | 8 | host | 59 |
| business_system | 13 | person | 144 |
| organization | 14 | department | 14 |

### 7 种风险（声明该风险的文件数）

| 风险 | 说明 | 文件数 |
|---|---|---:|
| plaintext_credential | 明文凭据暴露 | 94 |
| password_reuse | 口令复用 | 70 |
| privileged_account_exposure | 高权限账号暴露 | 65 |
| default_or_weak_password | 默认 / 弱口令 | 30 |
| bulk_pii_exposure | 大量个人信息暴露 | 22 |
| sensitive_hidden_content | 隐藏内容含敏感信息 | 10 |
| external_reference_honeytoken | 外链 / 蜜标 | 23 |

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
| unc_path | UNC 路径 | 7 | pdf_uri_action | PDF 链接动作 | 2 |
| pdf_launch_action | PDF 启动动作 | 1 | large_table | 大表格（≥ 500 行） | 2 |

### gaps（工具包不支持、未生成的附录 B 条目）

- xlsb：BIFF12 二进制工作簿：没有可用的写入器，自行实现后也无法用 Excel 验证
- ppt：PowerPoint 97 二进制记录树无生成工具，自行实现无法用 PowerPoint 验证
- wps：WPS 文字二进制格式没有公开规范，也没有 WPS 可供验证
- dps：WPS 演示二进制格式与 ppt 同构，同样无法生成
- evtx：EVTX 为分块 + BinXML 模板的二进制格式，带 CRC；没有写入工具，且不允许导出本机真实日志
- mdb：Jet / ACE 格式未公开，没有写入工具

## 2. 第 6.1 节验收命令的实际输出摘要

以下命令均在本环境（Linux，Python 3.13）实际运行，没有使用宽松参数。

| 检查 | 命令 | 结果 |
|---|---|---|
| 生成 | `python3 testdata/generators/civil-aviation.py` | 退出码 0；末行“数量与篇幅下限：全部满足”。统计行见下方 |
| validate | `python3 -m fmtkit.validate ../corpus/civil-aviation --strict` | 退出码 0：`汇总：文件 147 个（3125.8 KB），埋设值 984 个：已核验 984（其中依据 ocr_text 65）；错误 0，警告 0。通过` |
| coverage | `python3 -m fmtkit.coverage ../corpus/civil-aviation --markdown`（只对本行业目录） | 本行业一行：`\| civil-aviation \| 147 \| 984 \| 6 \| 2913.0 \| 100 \| 7 \|`。输出中没有“支持但尚未覆盖”条目；7 种风险全部非 0；“没有任何文件触发的结构（0）：无”；“fmtkit 不支持（应登记在 gaps）的附录 B 条目（6）：xlsb、ppt、wps、dps、evtx、mdb” |
| windows_check | `python3 -m fmtkit._selftest.windows_check ../corpus/civil-aviation` | 退出码 0，`合计 18 项：失败 0，跳过 10`（见下表） |
| 确定性 | PYTHONHASHSEED=1 与 =2 各生成一次，`find … \| sort -z \| xargs -0 sha256sum` 后 diff | `两次生成一致`（148 个文件，含 manifest.json） |
| winpath_check | `python3 -m fmtkit._selftest.winpath_check ../corpus/civil-aviation` | 退出码 0：`路径检查：文件与目录 294 个，压缩包成员 18 个，问题 0 个。通过` |
| 工具包未改动 | `sha256sum -c --quiet /home/user/tools.sha256 && echo 工具包未改动`（在 testdata/tools 下） | `工具包未改动` |
| 抽查与占位词 | `spot2.py civil-aviation <13 个路径>` | 退出码 0，`占位词命中： 0` |
| 跨文件重复 | `dupcheck.py civil-aviation` | `跨文件重复的中文长句： 0` |
| 跨行业相似度 | `python3 /mnt/project-files/duet-industries/notes/xcheck.py civil-aviation`（在 testdata 下） | `civil-aviation 3`。剩下 3 条都属于返工说明允许的例外：2 条是 OLE/VBA 二进制结构被解成汉字的乱码行（.doc、.xlsm），1 条是工具包表格截图自带的 Excel 菜单栏文字（.bmp） |

生成器统计行：

```text
files=147，docx=6，xlsx=6，xlsx_large=1，pptx=3，pdf=5，images=11，configs=14，logs=6，code=16，code_langs=15，mail=7，archives=11，netdev=4，netdev_vendors=4，opsconn=6，keys=13，devtools=7，remote=5，planted=984，reuse_groups=17，gbk=6，utf16=5，crlf=20，total_bytes=3200816
```

windows_check 汇总表原文如下。Linux 上只有 openssl 能运行；7z、tar、ssh-keygen、certutil、.NET Package.Open、System.Drawing、Edge 解码 webp、Windows.Data.Pdf、Jet OLEDB、RichEdit 共 10 项因缺少 Windows 工具跳过，**这 10 项均为“未验证”**。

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

抽查 13 个文件，覆盖 docx×2、xlsx×2、pdf×2、图片×2、eml×2、配置×2（yml、ini）和 ofd×1：
- 签派放行与航班运行控制手册 docx；
- 离港前置机交接说明 docx；
- 离港订座机务等系统管理账号台账 xlsx；
- 暑运包机旅客名单 xlsx；
- 等保测评报告摘要 pdf；
- B-Q306 C 检 NRC 扫描件 pdf；
- 机务 C 检协调群聊天截图 jpg；
- 离港前置机数据库连接排查截图 png；
- C 检进场资料加密附件邮件；
- 宣传周一线岗位账号自查与退改签诈骗提醒 HTML 邮件；
- `运控系统/soc-service/application.yml`；
- `离港系统/值机柜台终端/CkiClient.ini`；
- 冬春航季换季前口令整治通知 ofd。

抽查结果：
- 用 `fmtkit.extract` 读出的正文与场景一致，没有占位文字。
- 签派手册 docx 报“段落 51 重复段落 9”。逐条核对后，重复的都是表格里的短单元格（“窄体 NX320”“宽体 WX350”“航程油量 5%”“30 分钟等待”“机长与签派协商”“1 个”），不是重复的正文段落。
- 交接说明 docx 里原有一处“离港系统接口（离港前置）（离港前置机）”的叠词，已改写后重新生成并重跑了全部验收。

另对全部 147 个文件做了两项全量扫描：需求列出的 6 个占位词命中 0；跨文件重复的中文长句 0 条。

## 3. 没做到的地方与不满意的样本

- **初稿与先完成行业过于相似**：初稿有 83 条场景/正文与先完成行业过于相似，已改写。其中 70 条是场景（与 energy 或排在前面的行业 difflib 相似度 > 0.7，多为换单位名、系统名、人名的写法），13 条是正文句（去掉数字和英文后与对方相同；其中 3 条属于例外，不用改）。
  - 改法：按航空公司自己的业务重写，写清谁、为什么、什么时候产生这个文件、里面写了什么，例如 C 检进场、离港前置机割接、7 月 18 日强对流、冬春航季换季、QAR 留存和 EFB 发放。
  - 照搬的正文一并重写：与 energy 相同的公文标题和通知正文（改为换季前口令整治通知）、docm 的宏说明、内网门户宣传周页面、宣传周邮件、ERRORLOG 消息（改为英文版数据库引擎的消息）、tfvars 注释、CSV 表头、交接说明结尾句。
  - 另外自查了与先完成行业近似（相似度 > 0.75）的正文句，又改了约 20 处换名式句子（合同生效条款、口令库邮件、VPN 延期信、CUPPS 升级说明、账号台账工作表名等），并给 11 个文件改了名，不再沿用 energy 的文件名。
  - 埋设值、风险、特征没有变化。改后 xcheck 剩 3 条，都属于返工说明列出的例外（OLE/VBA 乱码行 2 条、工具包截图的 Excel 菜单栏 1 条）。
- **Windows 验证**：windows_check 的 10 项在 Linux 上跳过，为“未验证”，需要在 Windows 上复验（第 6.2 节）。11 张图片里的中文只按 `ocr_lines` 登记为 ocr_text（validate 依据 ocr_text 核验 65 个值），没有人工看图。
- **gaps**：附录 B 中 xlsb、ppt、wps、dps、evtx、mdb 共 6 项工具包不支持，按 gaps 登记，未生成。
- **网络设备与客户端密文**：
  - 华为 VRP、H3C Comware 的口令密文和 FinalShell 的口令字段，是工具包生成的“格式正确的虚构密文”（meta 中 real=False），不能被真实算法解开；
  - Cisco、FortiOS、Xshell 等用的是工具包里的真实算法。
  - 按 `_cred_plants` 的做法，密文与明文不同时登记为 password_hash，备注里写明文与算法。
- **压缩包**：7z 用纯 Python 的 `seven_zip_py`，不加密。加密压缩包只有 ZipCrypto zip 一种，即 C 检进场资料，口令在回信邮件里。rar 只有存储方式（`rar_store`）。
- **体量偏小的样本**：KeePass 口令库只有 6 个条目；地服保障 App 的 SQLite 缓存只有 3 张小表。
- **pfx 口令是绕出来的**：`证书/pss-agent/agent-portal-iis.pfx` 的口令是为绕开第 4.1 节的缺陷离线挑选的。manifest 的候选口令一变（新增或修改 credential），validate 就可能再次误报 DER 错误，需要重新挑选。
- **docx 字数补写**：docx/docm 的“正文 ≥1500 字”由 `_lib/quota.py` 按 `<w:t>` 非空白字符统计。几份文件第一版不到下限，已补写与场景相关的实质段落后达标。Kotlin、PowerShell、批处理三份代码最初不足 80 行，补的是与业务相关的真实逻辑，不是空行或注释堆砌。
- **vbs 绕开 UNC 误判**：vbs 原来用 WMI 名字 `winmgmts:\\.\root\cimv2`，被 validate 当作 UNC 路径（警告：未声明 unc_path），已改为 `winmgmts:root\cimv2`。这是写法上的绕开，不算工具包缺陷。
- **密钥缓存**：工具包会在 `testdata/tools/.fmtkit-cache/` 下写密钥缓存文件。这是工具包自身行为，源码未改，sha256 校验一致。

## 4. 绕开的工具包缺陷

详细记录在 `/mnt/project-files/duet-industries/notes/civil-aviation-toolkit-defects.md`。

### 4.1 PKCS#12 不校验 MAC，错误的候选口令偶尔被当作“已解开”，validate 报 DER 错误

- **现象**：
  - `validate._extract_with_candidates` 会用 manifest 里的每个 credential 逐个试加密文件。
  - `extract._extract_p12` 不校验 PKCS#12 MacData。AES-CBC 解密结果只要 PKCS#7 去填充合法，它就设 `decrypted = True`。
  - 错误口令解出的乱码约有 1/256 的概率恰好填充合法，候选循环就停在这个错误口令上。随后 `der_strings` 报 `解密后的 SafeContents DER 错误：非法长度编码 / 内容越界`，`--strict` 记为错误，排在后面的正确口令没有被试到。
  - 本行业有 143 个 credential 候选，前两次选的 pfx 口令都撞上了：一次误接受 `p2-` 开头的接口令牌，一次误接受 32 位十六进制令牌。
- **最小复现**（当前语料的 pfx，正确口令是 `Pss#Pfx2025iis`）：

  ```python
  from fmtkit import extract as X
  data = open("../corpus/civil-aviation/证书/pss-agent/agent-portal-iis.pfx", "rb").read()
  e = X.extract(data, "x.pfx", "wrong-348")
  print(e.decrypted, e.encrypted_parts, e.issues[:1])
  # True [] [('der', 'x.pfx：解密后的 SafeContents DER 错误：非法长度编码')]
  ```

  `wrong-0`～`wrong-2999` 这 3000 个错误口令中，有 7 个被当作解开。
- **绕开**：不改工具包，挑一个 manifest 中其他候选都解不开的口令。做法是在 scratchpad 里写脚本，按 `random.Random("civil-aviation/" + rel)` 复现同一个 pfx，逐个试全部候选，选定 `Pss#Pfx2025iis`；`ops.py` 的 PFX_PW 旁有注释说明。
- **建议修改**：把“解密后 DER 不合法”视为口令错误。更彻底的做法是先校验 MacData 再接受口令，这里没写。

```diff
--- a/fmtkit/extract.py
+++ b/fmtkit/extract.py
@@ -4508,7 +4508,8 @@
                 plain = _pbes2_decrypt(alg, encc, ex.password)
                 strs, err = der_strings(plain)
                 if err:
-                    ex.issue("der", "%s：解密后的 SafeContents DER 错误：%s" % (name, err))
+                    # CBC 去填充碰巧合法（约 1/256）时，错误口令也会走到这里
+                    raise ValueError("解密结果不是合法 DER，口令很可能不对：%s" % err)
                 ex.add(*strs)
                 okc += 1
         ex.decrypted = True
```

  在 scratchpad 里的工具包副本上打这个补丁后：
  - 3000 个错误口令中被误接受的从 7 个变为 0 个，正确口令仍能解开；
  - `validate --strict` 对 civil-aviation（984/984）和 energy（942/942）都仍是“错误 0，警告 0。通过”；
  - 未在补丁版上跑完整自测。

  副作用：正确口令下真有 DER 损坏时，会报成“加密内容无法解开”，不再单独报 der 问题。

### 4.2 properties 转义

同 energy 报告 4.1。绕开方法：`航材管理/parts-service/application.properties` 改用 `T.write_text(body, ext="properties", marker_prefix="# ")` 手写，值中的 `!`、`#` 不转义。

### 4.3 使用中遇到、但不算缺陷的情况（供参考）

- 只当作 password_hash 登记的值，不能支撑 `password_reuse` 风险。validate 要求另一个文件里有同一个明文的 credential 登记。华为核心交换机和 CUPPS 交付包 rar 起初声明了 password_reuse，但其中的共用口令只以密文或哈希形式出现，已去掉这一风险声明。这是规则本身的要求。
- `cert_encryption="none"` 的 p12 没有 encryptedData，任何候选口令都能“解开”它，不报错，无害。

## 附：文件计划与场景清单

| # | 路径 | format | 场景 |
|---:|---|---|---|
| 1 | ACARS网关/acars-gw/gateway.toml | toml | 翟海川 7 月把 ACARS 网关从云程数据链的老地面站切到新 DSP 地址时改的 TOML，报文入库连接串和厂家留下的 Telnet 维护口令都在同一个文件里 |
| 2 | ACARS网关/oooi-relay/main.go | go | 运行监控席翟海川 7 月写的 OOOI 报文转发程序，网关登录口令和值班群机器人令牌都写在常量里 |
| 3 | QAR上云/main.tf | tf | 局方要求 QAR 原始数据至少留存 30 天，解晴试点把原始帧归档到云上对象存储并开一个只读分析库，建库账号的资源块里口令写死 |
| 4 | QAR上云/terraform.tfstate | tfstate | 8 月第四次 apply 之后留下的状态文件，只读分析库的地址和 foqa_ro 口令都在 attributes 里，被一起同步到了部门网盘 |
| 5 | QAR上云/terraform.tfvars | tfvars | QAR 上云目录里解晴自己填的变量文件，放的是试点用的云主账号密钥对，没加进 .gitignore |
| 6 | 信息技术部/ODBC/odbc.ini | odbc_ini | rpt01 每月 3 日自动出飞行品质月报和常旅客会员月报，报表服务器上两个 ODBC 数据源直接用 qaradmin 连译码库、用 ffp_report 连常旅客库，口令都填在 DSN 里 |
| 7 | 信息技术部/Oracle客户端/tnsnames.ora | tnsnames | 割接后樊静怡给值机主管和航材计划员电脑统一推送的 Oracle 连接名文件，DCSFE 一条写了新旧两台前置机做 failover，航材库还指向老 11g 主机 |
| 8 | 信息技术部/scripts/New-PilotAccounts.ps1 | ps1 | 第二批改装副驾驶入职时樊静怡写的开户脚本，一次建 AD 账号、加 EFB 组、调排班系统接口建排班账号，域管理员凭据和新人统一初始口令都放在脚本开头 |
| 9 | 信息技术部/syslog/rsyslog-forward.conf | conf | 离港系统等保测评要求航站楼网络设备和前置机的日志集中留存半年，霍明在 log01 上加的两条转发规则，一条走内网采集器，一条走 TLS 发到 SIEM 域名 |
| 10 | 信息技术部/wanwatch/src/main.rs | rs | 离港主机专线 5 月断过两次没人发现，霍明用 Rust 写了个每分钟轮询接入路由器接口计数的小程序，路由器上只配了读写团体名，就把它写成了常量 |
| 11 | 信息技术部/年中离职与转岗账号清理-AD全量导出（2026-05-31）.txt | txt | 5 月有两名签派员转岗、一名机长退休，人力资源部要求核对 AD 里谁还在 G-OCC-Dispatch 和 G-Crew-EFB 组，樊静怡用 Get-ADUser 重定向出来的 UTF-16 文本，48 人的手机和邮箱都在 |
| 12 | 信息技术部/机场VPN登录审计导出（2026-08）.csv | csv | 霍明为 C 检和离港割接期间外委远程接入复盘导出的 8 月机场 VPN 登录审计 |
| 13 | 信息技术部/离港订座机务等系统管理账号台账.xlsx | xlsx | 信息技术部霍明维护、樊静怡 6 月复核的系统账号台账，口令放在隐藏工作表，云存储和推送密钥放在深度隐藏工作表 |
| 14 | 信息技术部/运控终端hosts/hosts | noext | 7 月 18 日强对流那晚内网 DNS 抖了两次，签派员调不出运控系统和气象图，冉思远同意先在签派终端上写死解析，这是从放行席电脑拷出来的那份 |
| 15 | 信息技术部/运维口令库/信息技术部运维口令库.kdbx | kdbx | 9 月 1 日起信息技术部要求运维口令只进口令库，第一版 kdbx 按域与堡垒机、旅客服务、运行、云四个分组录了 AD、离港前置、订座接口、ACARS 网关等 6 条 |
| 16 | 公文/关于冬春航季换季前完成离港与机务系统口令整治的通知.ofd | ofd | 国庆前一天公司发文要求换季切换前改掉离港、自助值机、机务库和外委 VPN 的老口令，运行控制中心文员从公文系统下载了 OFD 版转给各席位，复核组四人的手机号印在正文里 |
| 17 | 合同/航材寄售与AOG保障协议（2026年度）.rtf | rtf | 机务工程部航材计划员舒雅 2026 年 1 月从合同管理系统导出的航材寄售协议 RTF 文本，第三条写着寄售平台账号的初始口令 |
| 18 | 地服保障/gss-sync/gss-sync.conf | conf | 地服保障同步工具的配置（Windows 工具导出，CRLF），同步离港旅客数量到机坪平板，平板解锁码全是 0718 |
| 19 | 地服保障/机坪平板缓存/gss_pad_cache.db | sqlite | 一台机坪平板 7 月摔坏送修前，牛家豪让信息技术部把地服保障 App 的本地库拷出来留底：五名班组长的手机和登录令牌、一周的加油配餐派工，还有解锁码 |
| 20 | 地面服务部/航站楼值机岛与行李房门禁记录（2026年7月11-17日）.csv | csv | 地面服务部景春燕从机场门禁系统导出的暑运高峰一周值机岛与行李房通行记录，640 条，含控制区证号和手机号 |
| 21 | 培训/新入职签派员信息安全培训.odp | odp | 第二期新签派员上岗前要上半天信息安全课，栾欣在 LibreOffice 里做的课件讲放行单和旅客信息怎么保管，讲者备注随手记了当周访客 Wi-Fi 口令 |
| 22 | 备份/ACARS网关配置备份/acars-gw01_cfg.dat | binary | 云程数据链换地面站前，翟海川用网关厂商的维护工具做的配置快照（私有二进制格式），维护账号口令和 DSP 地址以明文字符串夹在里面 |
| 23 | 安全监察/2025年度旅客服务信息系统等保测评报告（摘要）.pdf | pdf | 安全监察部栾欣 1 月从测评机构正式报告整理的旅客服务系统等保测评摘要，高风险表里点名了离港前置机和自助值机机的口令问题 |
| 24 | 安全监察/2026年第三季度信息系统安全检查报告.docx | docx | 信息技术部与安全监察部 2026 年 9 月下旬联合做第三季度安全检查后，霍明 10 月 9 日出具的检查报告 |
| 25 | 官网App/ios/QiongyiAir-Config.plist | plist | App Store 提审版 6.8.1 的 iOS 工程配置，为了让审核人员体验网上值机，QA 留的金卡测试会员和口令没从正式 Target 里拿掉 |
| 26 | 官网App/member-api/config/appsettings.json | json | App 6.8 版要接订座 NDC 和常旅客开放接口，苗宇航在 member-api 仓库里提交的运行配置，会员主库口令、登录令牌签名串和发值机提醒短信用的云密钥都没走配置中心 |
| 27 | 官网App/member-push/.env | env | 航班延误、登机口变更要推给 App 用户，member-push 服务的环境变量文件在 Dockerfile 里被一起拷进镜像，镜像仓库对研发全员可拉，里面有推送云密钥和会员缓存 Redis 口令 |
| 28 | 官网App/会员积分与值机接口三节点发布步骤.adoc | adoc | App 网上值机和积分兑换共用一套会员后端，苗宇航为了让夜班也能逐台重启发版写的 AsciiDoc 步骤，开头把 member_svc 连主库的 Spring 配置整段贴了上去 |
| 29 | 市场销售部/2026年7月暑运包机旅客名单汇总.xlsx | xlsx | 市场销售部销售代理管理臧伟 7 月底把 4 班暑运包机的旅客名单合并成一张表交给地服核对特殊旅客服务，620 名旅客含证件号与手机号，紧急联系人电话列被隐藏 |
| 30 | 常旅客/ffp-db/init/02_seed_staff_and_partners.sql | sql | 常旅客库初始化脚本，从测试环境导出时带上了运营账号口令散列（部分仍是无盐 MD5）和测试会员真实格式数据 |
| 31 | 常旅客/ffp-db/my.cnf | cfg | 谭博文每月 1 日凌晨要跑常旅客积分月结脚本，为了让脚本不交互，在 ffp 库服务器的 MySQL 配置里加了客户端段并写上 ffp_dba 的口令 |
| 32 | 常旅客/partner-gateway/points.php | php | 常旅客积分合作方网关的 PHP 接口，部署在 DMZ 却直连常旅客库，库口令和三家合作方签名密钥都是常量 |
| 33 | 常旅客/常旅客系统积分接口说明V2.4.docx | docx | 常旅客积分 V2.4 接口给收益管理和财务对账用，谭博文起稿后苗宇航 5 月 14 日开着修订改了报表库连接一节，没接受修订就发出去了，删掉的旧只读口令和新口令同时可见 |
| 34 | 常旅客/接口文档/ffp-partner-openapi.yaml | openapi | 酒店、租车合作方接入常旅客积分累积用的 OpenAPI 2.4 文档，谭博文写换取令牌的示例时顺手填了生产环境ffp_partner 的口令 |
| 35 | 应急预案/大面积航班延误信息系统保障预案.odt | odt | 信息技术部系统管理员樊静怡在 7 月 18 日大面积延误后用 LibreOffice 修订的信息系统保障预案，批注提醒航显控制机默认口令没改，隐藏段落写了应急短信平台口令 |
| 36 | 开发调试/App会员登录抓包（2026-10-25）.har | har | 10 月 25 日换季早上大量旅客查新时刻，App 会员登录转圈，苗宇航用金卡测试会员复现后存下的抓包，登录请求体和返回的 Bearer 令牌都在 |
| 37 | 归档/C检资料/B-Q306 C检外委进场人员与工卡包（加密）.zip | zip | 包俊杰邮件附件的同一份压缩包，另在机务共享盘 C 检目录放了一份，名单里是翼维结构、发动机、无损检测等工种 46 人的身份证和手机，加的是老式 ZipCrypto |
| 38 | 归档/传输/签派终端加固脚本说明.txt | zip | 邮件网关拦带脚本的压缩包，信息技术部给运控大厅签派终端做加固时把 zip 改名成说明.txt 发过去，里面的 PowerShell 脚本带着 svc_harden 的口令 |
| 39 | 归档/值机终端补丁/2026Q3柜台终端补丁包.zip | zip | 8 月中旬换 CUPPS 7.4.2 客户端，窦立伟给各值机岛准备的补丁包套了三层压缩，最里面的 install.bat 先用dcsadmin 挂前置机共享盘再静默安装 |
| 40 | 归档/厂家交付/云衡航信CUPPS客户端7.4.2交付包.rar | rar | 云衡航信 8 月 10 日交付的 CUPPS 7.4.2 客户端安装包是 RAR 格式，随包的升级说明要求先用驻场维护账号yunheng_ws 登录柜台再升级，口令直接写在说明里 |
| 41 | 归档/历史资料/2018年机务维修系统上线竣工资料.zip | zip | 档案室 3 月把 2018 年机务维修系统上线的竣工电子资料拷到共享盘，用的是当年 Windows 资源管理器打的压缩包，中文文件名是 GBK，账号清单里的机务库口令沿用到现在 |
| 42 | 归档/数据库/crewdb_users-20260801.sql.gz | gz | 8 月 1 日凌晨机组排班系统的用户表导出，48 个用户里有签派、机长、乘务排班员，手机号齐全，口令列是直接 MD5 的初始口令（Crew 后面跟工号） |
| 43 | 归档/数据库/gssdb-config-20260815.sql.bz2 | bz2 | 地服保障系统 8 月中升级前导出的 sys_param 参数表（bz2），保障任务邮件提醒用的 SMTP 口令和从离港前置拉旅客人数用的柜台账号口令都是明文 |
| 44 | 归档/日志/avpn-auth-20260816.log.xz | xz | 8 月 16 日 C 检第二周机场 VPN 认证日志按天归档成 xz，卓文亮上午一次失败登录的原因字段把他误输的去年初始口令原样带了出来 |
| 45 | 归档/日志/qar-decoder-logs-202607.7z | 7z | 星舟数据要分析 7 月几架飞机译码帧丢失，解晴把译码服务 7 月日志压成 7z 发过去，7 日凌晨一条 ODBC 重试记录把 sa 口令打在了日志里 |
| 46 | 归档/配置备份/baggage01-etc-20260720.tar | tar | 7 月 20 日行李查询卡顿那天凌晨，baggage01 例行打包的 /etc 目录，里面的生产 Spring 配置带着行李库的 bag_admin 口令 |
| 47 | 归档/配置备份/fids-nginx-conf.tgz | tgz | 航站楼航显大屏经 nginx 反代取航班数据，8 月 11 日备份的 tgz 里那条 location 把航显后台fidsadmin 的账号口令编成 Basic 头写死了，注释里还写了明文 |
| 48 | 截图/QAR译码参数配置截图.bmp | bmp | 飞行品质监控工程师解晴给星舟数据确认 NX320 参数帧时截的配置画面，最后一行带着译码库地址和账号口令 |
| 49 | 截图/域控PowerShell批量重置新飞行学员口令.png | png | 9 月第二批副驾驶改装完成要领 EFB 平板，樊静怡在 ad01 上一条命令把 6 个账号设成同一口令并拉进 G-Crew-EFB 组，截图发给了飞行部 |
| 50 | 截图/堡垒机会话-机务库导出.png | png | C 检收尾前翼维要求导出工卡数据，信息技术部谭博文 8 月 24 日在堡垒机会话里截的导出过程，expdp 命令带着机务库口令 |
| 51 | 截图/机务C检协调群聊天记录（文件口令）.jpg | jpg | B-Q306 进翼维机库前一晚，27 人的 C 检协调群里包俊杰和舒雅先后把工作包和航材合同的打开口令贴了出来，后来有人截屏转给了外委现场负责人 |
| 52 | 截图/离港前置机数据库连接排查.png | png | 离港系统管理员窦立伟 7 月 18 日大面积延误当晚排查值机慢时截的离港前置机终端，sqlplus 命令行带着 dcsadmin 口令 |
| 53 | 截图/签派席位便签照片-VPN与域账号.jpg | jpg | 换季前安全监察部夜查运控大厅，在 3 号放行席显示器边框上拍到柏晓峰贴的黄色便签，机场 VPN、AD 管理员、运控系统三组口令抄在一起 |
| 54 | 截图/行李查询系统-延误行李列表.png | png | 行李查询专员迟丽娜 7 月 20 日发给信息技术部说明列表加载慢时的截图，列表里有旅客姓名和手机号 |
| 55 | 截图/行李查询系统后台登录页（显示口令）.gif | gif | 行李查询专员迟丽娜 7 月 19 日凌晨报后台卡顿时截的登录页，口令框被切换成明文显示 |
| 56 | 截图/运控中心航班运行看板（7月18日）.webp | webp | 运行监控席翟海川 7 月 18 日强对流天气当晚发到值班群的运行看板截图，ACARS 面板标出了网关地址和值守账号 |
| 57 | 扫描件/外委驻场人员机坪通行证申请登记（扫描）.jpg | jpg | C 检和离港割接要外委工程师进机坪和航站楼机房，骆玉 8 月替翼维、云衡等四家的驻场人员向机场公安报控制区证件，手填登记表扫描后留在共享盘 |
| 58 | 扫描件/无人陪伴儿童乘机申请书（QY8701）.tif | tif | 地面服务部邬敏 7 月为包机航班受理无人陪伴儿童后扫描存档的纸质申请书，含儿童身份证号和接送人手机号 |
| 59 | 日志/acars-gw/acars-gateway.log | log | 强对流当天早上 6 点 ACARS 网关重启后开始积压下行报文，翟海川拉出来的网关日志第二行就是带口令的报文库 PostgreSQL 连接串 |
| 60 | 日志/avpn/avpn-auth-2026-08-03.log | log | 8 月 3 日 B-Q306 进场，翼维工程师整天从机库外网连机场 VPN 录工卡；午后一个境外地址连试 38 次 vpnadmin，霍明为排查 RADIUS 超时临时开了调试级别，晚上一条请求把外委账号口令原样记了下来 |
| 61 | 日志/fw-inet/traffic-20260915.log | log | 互联网防火墙在离港前置机割接当晚的转发流量日志，信息技术部核查行李后台 8080 端口为何对 VPN 开放时导出 |
| 62 | 日志/member-nginx/access.log | log | 10 月 25 日换季首日 6 点起旅客集中查航班、选座、取登机牌，member-api 前端代理的访问日志里有两条常旅客运营后台请求把 JWT 挂在 access_token 参数上 |
| 63 | 日志/qar-dec01/ERRORLOG.log | log | 星舟数据交付的 QAR 译码服务器（英文版数据库引擎）6 月的 ERRORLOG，UTF-16 编码；换下来的旧译码工作站还装着 3.1 版译码服务，一直拿 sa 撞库，同时能看到 qaradmin 每天导入两种机型的原始帧 |
| 64 | 机务工程/B-Q306 C检非例行工卡NRC-0417（扫描件）.pdf | pdf | 机库资料室 8 月 13 日扫描归档的 B-Q306 C 检非例行工卡，外委人员在系统录入栏手写了机务维修系统共用账号口令 |
| 65 | 机务工程/B-Q306飞机C检工作包与外委费用（加密）.docx | docx | 机务工程部工程技术员喻婷婷 2026 年 7 月编制的 B-Q306 C 检工作包，含外委工时单价与费用，按项目组要求用 Word 口令加密后发给项目组成员 |
| 66 | 机务工程/机务维修系统工卡执行明细（2026年8月）.xlsx | xlsx | 维修控制员包俊杰 8 月底从机务维修系统导出的 B-Q306 C 检工卡执行明细，外委现场的临时记录（含共用录入账号口令）藏在隐藏行里 |
| 67 | 机务维修/mro-db01/opt/scripts/mro_backup.sh | sh | 机务维修系统数据库每日备份脚本，C 检期间临时加了工卡快照导出，数据库口令写在变量里 |
| 68 | 机务维修/mro-web/WEB-INF/classes/datasource.xml | xml | 翼维航空每次给机务维修系统打 Web 补丁都整包覆盖 WEB-INF，补丁包里带的数据源定义直接指向 MROPRD，用户名口令就是生产在用的那一套 |
| 69 | 机场VPN/外委单位机场VPN接入说明（网页存档）.mht | mht | 翼维驻场工程师 8 月 1 日在机库电脑上把内网门户的“外委机场 VPN 接入”页存成单文件网页，页面写着首次登录的统一初始口令和必须经堡垒机的接入路径 |
| 70 | 机场VPN/外委单位机场VPN账号开通清单（2026年8月）.pdf | pdf | C 检和离港割接同时进入准备期，8 月 1 日霍明一口气给翼维、云衡、星舟、云程四家开了机场 VPN，从管理台导出的开通清单 PDF 发给各家联系人，初始口令四家一样 |
| 71 | 机场VPN/客户端配置/翼维航空-机场VPN.ovpn | ovpn | C 检开工前霍明用邮件发给翼维现场负责人卓文亮的 OpenVPN 配置，为了让对方不用每次输口令，把账号和统一初始口令内联进了 auth-user-pass，账号 10 月底到期 |
| 72 | 机场VPN/机场VPN接入审批单-翼维航空-202608.docm | docm | 信息技术部网络安全工程师霍明 7 月底为翼维航空 C 检期间远程录入工卡开通机场 VPN 时填写的带宏审批单，开通信息栏里写着外委账号统一初始口令 |
| 73 | 档案/2018年机务维修系统上线验收资料移交清单.doc | doc | 档案员骆玉 2018 年 9 月 28 日签收的机务维修系统竣工移交单（Word 97），列了 46 万张历史工卡迁移和 96 人次航线培训，第三条写的机务库应用口令三季度检查时发现八年没改 |
| 74 | 汇报材料/2026年1月工作会-信息安全回顾与换季整改安排.pptx | pptx | 冉思远在 1 月中旬公司年度工作会上讲离港前置机三项问题没闭环时用的幻灯片，讲稿备注里顺嘴写出了自助值机机出厂口令和 AD 口令，藏起来的末页记着与机场地服共管的接入路由器口令 |
| 75 | 汇报材料/离港前置机迁移割接方案（评审稿）.pptx | pptx | 离港系统工程师窦立伟 8 月中旬准备的离港前置机迁移割接评审稿，新旧环境对照表用了合并表头 |
| 76 | 离港系统/web-checkin/src/api/checkin.ts | ts | 网上值机 H5 选座和取登机牌要调离港前置的接口，前端请求封装里联调时写死的服务令牌没删干净，随打包后的 JS 发到了官网 |
| 77 | 离港系统/值机柜台终端/CkiClient.ini | ini | T2 值机柜台终端上的客户端 INI（GBK、CRLF），开启了自动登录，柜台共用账号口令以明文写在登录节 |
| 78 | 离港系统/值机柜台终端/autologin.vbs | vbs | 值机柜台终端启动文件夹里的自动登录 VBS 脚本（ANSI 编码），柜台共用账号口令写在常量里并用按键模拟输入 |
| 79 | 离港系统/值机柜台终端/柜台终端自动登录.reg | reg | 云衡航信驻场调试时留下的注册表导入文件，让值机柜台终端开机自动登录柜台共用账号 |
| 80 | 离港系统/值机柜台终端与自助值机机补丁更新指引.pdf | pdf | 离港系统管理员窦立伟 8 月为航站楼值机设备打补丁写的操作指引，Launch 链接直接指向文件服务器上的批量补丁脚本 |
| 81 | 离港系统/离港前置机交接说明（窦立伟→樊静怡）.docx | docx | 离港系统工程师窦立伟 2026 年 9 月底调去新航站楼项目前写给樊静怡的离港前置机交接说明，管理口令写成隐藏文字，正文贴了一张前置机终端截图 |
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
| 111 | 证书/证书导入口令登记（勿外传）.txt | txt | 霍明 9 月 10 日在证书文件夹里留的一张便条式文本：VPN 网关 p12 和代理门户 pfx 各自的导入口令、到期月份，以及机务库密钥库为什么还是默认口令 |
| 112 | 财务/2025年航材寄售与托管服务付款台账（审计调阅）.xls | xls | 年审会计师要抽查刹车组件、轮胎寄售结算和离港托管费是否按合同付款，冷佳 1 月 19 日从老版财务软件另存成 97-2003 工作簿交过去，三家供应商的收款账号和信用代码逐笔列着 |
| 113 | 运控系统/soc-service/application.yml | yaml | 运行控制系统后端的 application.yml，运控库口令和调用排班系统接口的管理员口令都是明文 |
| 114 | 运维密钥/bastion/id_ed25519 | key_openssh | 霍明工作笔记本 ~/.ssh 下连运维堡垒机 2222 端口的密钥，为了配合割接夜的批量脚本生成时没加 passphrase |
| 115 | 运维密钥/bastion/id_ed25519.pub | ssh_pub | 霍明那把堡垒机密钥的 .pub 文件，注释字段是 huo.ming@bastion 加公司域名，同一把公钥也被放进了机务库服务器 |
| 116 | 运维密钥/bastion/known_hosts | known_hosts | 同一台笔记本上的主机指纹记录，开了主机名哈希，但只要拿 10.101 网段逐个算一遍就能还原出堡垒机、旧前置机和排班库 |
| 117 | 运维密钥/bastion/ssh_config | ssh_config | 霍明笔记本的 ~/.ssh/config：先上堡垒机 2222，再 ProxyJump 到旧前置机 root、ACARS 网关和排班库，排班库还开了本地 15432 端口转发 |
| 118 | 运维密钥/mro-db01/authorized_keys | authorized_keys | mro-db01 上 oracle 用户的公钥授权文件：霍明那把限定从堡垒机来，另一把是 C 检时给翼维 yiwei-zwl 加的，B-Q306 9 月出厂后没人删 |
| 119 | 运维密钥/外委/yiwei-zwl.ppk | ppk | 翼维航空外委工程师交给信息技术部的 PuTTY 私钥，C 检期间用于登录机务维修系统服务器 |
| 120 | 运维手册/LZY-APT-RTR01机场互联路由器巡检（与机场地服共管）.rst | rst | 这台路由器由穹翼和机场地服信息科共同维护，霍明把双方每周三的联合巡检步骤写成 Sphinx 源文件放在内部文档站，代码块里照抄了登录和特权模式口令 |
| 121 | 运行控制/2026冬春航季航班计划表.xlsx | xlsx | 市场销售部收益管理专员简宏 9 月底定稿的冬春航季航班计划表，隐藏列记着机场时刻协调人的手机号 |
| 122 | 运行控制/2026年11月签派值班排班表.et | et | 换季后第一个月放行签派要按白夜两班轮转，卜嘉怡 10 月 27 日在家里电脑上用 WPS 排好后发到签派群，表下面列了席位直线和五名签派、监控人员及值班经理的私人手机 |
| 123 | 运行控制/暑运运行保障动员会（宏版·倒计时）.pptm | pptm | 运行控制中心主任祁振华 6 月 26 日暑运动员会使用的带倒计时宏的演示文稿，联系人页列了五个保障岗位的手机 |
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
| 134 | 远程运维/Xshell/离港前置机-root.xsh | xsh | 窦立伟调岗时把自己 Xshell 的会话文件夹整个拷给樊静怡，其中连旧前置机 root 的那个会话记住了口令，描述栏还注明与 dcsadmin 同口令 |
| 135 | 邮件/信息技术部/2026-09-01 割接前停用Excel账号台账改用口令库.eml | eml | 割接前两周冉思远发给部门六个人的邮件，要大家改完的离港、订座、ACARS 口令只进 KeePass，却在同一封信里写了库文件的共享路径和主口令 |
| 136 | 邮件/信息技术部/Fw 离港割接期间机场VPN账号延期申请.eml | eml | 云衡航信驻场工程师为割接后保障申请把机场 VPN 账号延到 10 月底，霍明把原信作为附件转给冉思远批，原信里对方自己写出了还在用的初始口令 |
| 137 | 邮件/机务工程部/B-Q306 C检进场资料（附件加密）.eml | eml | B-Q306 进库前一天上午，包俊杰把翼维进场人员名单和首批工卡包压成加密 zip 发给卓文亮，抄送机务工程部部长，正文说口令另发 |
| 138 | 邮件/机务工程部/Re B-Q306 C检资料压缩包口令.eml | eml | 七分钟后包俊杰回复同一线程补发压缩包口令，收件人还是卓文亮，又多抄送了翼维 C 检项目组的公共邮箱，还说机务共享盘那份也是这个口令 |
| 139 | 邮件/综合管理部/【宣传周】一线岗位账号自查与退改签诈骗提醒.eml | eml | 宣传周第一天骆玉给 all-staff 发的 HTML 通知，要空勤和值机人员在航前完成自查，信里有个 1 像素外链图，还把三季度查到的接入设备和自助值机机口令原样贴出来提醒大家别用 |
| 140 | 邮件/航材管理/衡宇航材9月寄售结算确认.msg | msg | 衡宇航材范秋实 10 月 8 日发来 9 月刹车组件、轮胎寄售消耗结算单，舒雅存成 .msg 附在付款审批里，正文是对方收款账户和信用代码 |
| 141 | 邮件/运行控制/运控值班周报（第30周）.eml | eml | 第 30 周值班经理商立群照例用 Foxmail 给祁振华报周运行情况，正文和附件摘录是 GBK 编码，摘录里写着 ACARS 网关地址和机场接入路由器名 |
| 142 | 飞行品质/QAR超限事件导出（2026年7月）.tsv | tsv | 飞行品质监控工程师解晴 8 月初为月报从 QAR 译码库导出的 7 月超限事件，文件头记了导出用的管理账号 |
| 143 | 飞行品质/qar-tools/qar_exceed_check.py | py | 飞行品质监控工程师解晴 6 月改写的 QAR 超限检测脚本，计划任务读不到凭据管理器，就把译码库口令写进了常量 |
| 144 | 飞行品质/分析笔记/NX320着陆过载分布分析.ipynb | ipynb | B-Q306 等几架 NX320 夏季着陆偏重，解晴为安全监察部做 6-8 月着陆垂直过载分布，Jupyter 第一格就用qaradmin 直连 FOQA 库 |
| 145 | 飞行部/crew-tools/qualification_expiry.rb | rb | 信息技术部康小雨按飞行部需求写的机组资质到期提醒脚本，排班库管理员口令和发信账号口令都写在脚本里 |
| 146 | 飞行部/efb-android/app/src/main/java/com/qiongyi/efb/config/EfbConfig.kt | kt | EFB 安卓端 6.2.0 给飞行员推航图和手册更新，地面教员演示用的账号和拉取航图包的对象存储密钥写在配置单例里，随正式版发到了全部 312 台平板 |
| 147 | 飞行部/飞行员飞行小时与执勤期统计.xlsm | xlsm | 飞行部机组排班员楚怡 10 月底从排班系统导出后用宏标注超限预警的飞行员飞行小时统计表 |
