# cfb：复合文档（CFB/OLE2）及其上的二进制格式

> 约定对齐说明（本次合并后补充）：本文档写于对齐 testdata/README.md 之前。测试标记、manifest 字段、特征 / 风险 / 实体代码以 `testdata/tools/README.md` 第 2 节和 `fmtkit/conventions.py` 为准；文中 `ManifestBuilder`、大写旧代码（如 `PASSWORD`、`ARCHIVE`）、`password=` / `title=` / `notes=` 等写法仍可用，由兼容层 `ManifestBuilder` 自动映射成新代码，新脚本请用 `Manifest` 与小写代码。注意：加密文件的口令不再写进 manifest，必须作为 credential 埋设在语料的另一个文件里（validate 用全部 credential 值作候选口令）。

本组模块都只用标准库，输出确定（同参数两次运行字节一致），并且每种格式都配有**与写入器不共享代码的独立读取器**，用于往返校验。

| 模块 | 格式 | 主要函数 | 独立读取 / 校验 |
|---|---|---|---|
| `fmtkit.cfb` | [MS-CFB] 复合文档 v3；[MS-OLEPS] 属性集 | `CfbWriter`、`build_cfb`、`summary_information`、`document_summary_information`、`property_set_stream` | `CfbReader`、`read_property_set` |
| `fmtkit.msg` | Outlook `.msg`（[MS-OXMSG]，Unicode） | `msg_file` | `read_msg` |
| `fmtkit.xls` | Excel 97-2003 `.xls`（BIFF8）、WPS 表格 `.et`（结构与 xls 相同） | `xls_workbook`、`et_workbook` | `read_xls` |
| `fmtkit.vba` | `vbaProject.bin`（[MS-OVBA]），供 docm / xlsm / pptm 使用 | `vba_project_bin`、`ovba_compress`、`ovba_encrypt` | `read_vba_project`、`ovba_decompress`、`ovba_decrypt` |
| `fmtkit.ooxml_encrypt` | 口令加密的 docx / xlsx / pptx（[MS-OFFCRYPTO] Agile Encryption） | `encrypt_ooxml`、`encrypted_docx`、`minimal_docx` | `decrypt_ooxml`、`is_encrypted_ooxml` |
| `fmtkit.worddoc` | Word 97-2003 `.doc`（[MS-DOC]，nFib 0x00C1，最小纯文本结构） | `word_doc` | `read_doc` |

与附录 B 的对应：`cfb`（通用 CFB）、`vba_bin`、`msg`、`xls`、`et`、`doc`、`ooxml-encrypted`（docx/xlsx/pptx 加密版）。`ppt`、`wps`（WPS 文字）、`dps` **不支持**（见文末）。

---

## fmtkit.cfb

```python
from fmtkit.cfb import CfbWriter, CfbReader

w = CfbWriter(root_clsid="{00020D0B-0000-0000-C000-000000000046}", dt=None)
w.add_storage("Sub", clsid="{00020906-0000-0000-C000-000000000046}", created=dt1, modified=dt2)
w.add_stream("Sub/Data", b"...")            # 父存储自动创建
w.add_stream("\x05SummaryInformation", summary_information(title="标题", author="张三"))
data = w.to_bytes()

r = CfbReader(data)            # strict=True：结构问题直接抛 CfbError
r.list_streams()               # ['Sub/Data', '\x05SummaryInformation']
r.open("Sub/Data")             # bytes（路径大小写不敏感）
r.entry("Sub").clsid / .ctime / .mtime
```

- `CfbWriter(root_clsid=None, dt=None)`：`dt` 为存储默认的创建/修改时间（`None` 写 0，许多真实文件如此）；Root Entry 创建时间按规范恒为 0，修改时间取 `dt`。流的时间与 CLSID 恒为 0（规范要求）。
- `add_storage(path, clsid=None, created=None, modified=None, state_bits=0)`、`add_stream(path, data)`、`set_root(clsid=, modified=)`、`has(path)`、`to_bytes()`。
- 路径用 `/` 分隔（或元组）；名称 ≤31 个 UTF-16 码元，不得含 `/ \ : !`；同一存储下不区分大小写重名会报错。
- `build_cfb(streams, root_clsid=None, storages=(), dt=None)`：一次性生成。
- 实现细节：v3、512 字节扇区、64 字节迷你扇区、cutoff 4096；FAT / DIFAT（头部 109 项 + DIFAT 扇区链）/ MiniFAT；目录兄弟树为平衡二叉树，按"先比长度、再比逐码元大写化 UTF-16"排序，最深一层染红，满足全部红黑树不变量。**每个流的扇区连续分配**，所以 UTF-16LE / ASCII 文本可以直接在文件字节里扫描到。
- 属性集：`summary_information(title, subject, author, keywords, comments, last_author, app_name, created, modified, template, revision, security, codepage=1200)`、`document_summary_information(company, manager, category, app_version, codepage=1200)`、`property_set_stream(fmtid, [(pid, vt, value)], codepage)`。默认代码页 1200，VT_LPSTR 字符串以 UTF-16LE 存放（`file` 命令对 1200 代码页的字符串显示为乱码，这是 libmagic 的限制；LibreOffice 能正确读出标题/作者）。
- `CfbReader` 校验项：签名/版本/字节序/扇区移位、DIFAT 链、FAT 中 FAT/DIFAT 扇区标记、所有链无环且不越界、**每个扇区/迷你扇区只被使用一次**、链长与流大小一致、未用扇区为 FREESECT、空闲目录项、名称终止符、流时间戳为 0、兄弟树排序与红黑不变量、所有目录项可达。`strict=False` 时把问题收集到 `r.warnings`。

## fmtkit.msg

```python
from fmtkit.msg import msg_file, read_msg
art = msg_file(subject="【内部】VPN 账号开通", body="……", sender_name="信息中心",
               sender_email="it@corp.example.com",
               to=[("赵六", "zhao.liu@corp.example.com")], cc=["安全组 <sec@corp.example.com>"], bcc=[],
               attachments=[("说明.txt", b"..."), {"filename": "a.png", "data": png, "content_id": "img1"}],
               html_body="<p>…</p>", dt=None, message_id=None, transport_headers=True, path=None)
info = read_msg(art.data)   # subject/body/sender/recipients/attachments/props…
```

- 结构：根 CLSID `{00020D0B-0000-0000-C000-000000000046}`；`__properties_version1.0`（顶层 32 字节头 + 16 字节属性项）；`__substg1.0_XXXXYYYY`；`__nameid_version1.0`（三个必需流，空）；`__recip_version1.0_#XXXXXXXX`、`__attach_version1.0_#XXXXXXXX`（属性头 8 字节保留）。
- 写入的属性：MessageClass `IPM.Note`、Subject / NormalizedSubject / ConversationTopic、Body、可选 Html（PT_BINARY UTF-8）、Sender*/SentRepresenting*（SMTP）、DisplayTo/Cc/Bcc、InternetMessageId、ClientSubmitTime / MessageDeliveryTime / Creation / LastModification（PT_SYSTIME）、MessageFlags（READ|HASATTACH）、HasAttachments、Importance、StoreSupportMask（UNICODE_OK）、Internet/MessageCodepage 65001、TransportMessageHeaders（自动生成，含 `X-Test-Sample`）。收件人：DisplayName、AddressType `SMTP`、EmailAddress、SmtpAddress、RecipientType（1/2/3）、Rowid、ObjectType、DisplayType。附件：AttachFilename（8.3）、AttachLongFilename、DisplayName、AttachExtension、AttachMimeTag、AttachDataBinary、AttachMethod=1、AttachSize、AttachNumber、RenderingPosition、可选 AttachContentId。
- `extra_props=[(属性ID, 类型, 值)]` 可追加/覆盖顶层属性；`add_marker=True` 时正文末尾自动追加测试标记行。
- texts：主题、正文、发件人与收件人、Message-ID、附件名，以及可按 UTF-8 解码的文本附件内容。
- 限制：不写 RTF 正文（PidTagRtfCompressed），Outlook 显示纯文本/HTML 正文；不支持嵌入式邮件附件（ATTACH_EMBEDDED_MSG）与命名属性。

## fmtkit.xls（同时生成 .et）

```python
from fmtkit.xls import xls_workbook, et_workbook, read_xls
art = xls_workbook(sheets=[
    {"name": "服务器清单", "rows": [["主机", "IP", "上线日期"], ["app01", "10.20.0.11", datetime.date(2024, 1, 1)]],
     "bold_header": True, "merges": [(5, 0, 5, 2)], "col_widths": {0: 24}, "hidden_cols": [3], "hidden_rows": [4],
     "header": "&C内部资料", "footer": "&R第 &P 页"},
    {"name": "账号口令", "state": "hidden", "rows": [["admin", "Fake@2024"]]},
    {"name": "密钥", "state": "veryHidden", "rows": [["token", "AKIDFAKE…"]]},
], title="台账", author="王五", company="澜川商业银行股份有限公司", dt=None)
et = et_workbook(sheets=[...], author="李四")     # 扩展名 et，结构与 xls 相同
read_xls(art.data)["sheets"][1]["state"]          # 'hidden'
```

- 单元格值：`str`→LABELSST（SST 共享字符串，全部字符 <256 时 8 位压缩存放，否则 UTF-16），整数→RK，其他数字→NUMBER，`bool`→BOOLERR，`date`/`datetime`→NUMBER + 日期 XF（`yyyy-mm-dd` / `yyyy-mm-dd hh:mm:ss`），`None`→空；含换行的字符串自动用换行 XF。
- 全局子流记录与工作表子流记录见模块 docstring；SST 超过 8224 字节自动拆分 CONTINUE（字符串跨记录时续记录首字节重写 grbit），EXTSST 正确给出桶偏移；BOUNDSHEET8 的 lbPlyPos 回填；工作表含 INDEX + 每 32 行 DBCELL。
- `add_marker=True`：若没有任何单元格含 `TEST SAMPLE - FICTIONAL DATA`，在第一个可见表数据下方空一行写测试标记行，并在 SummaryInformation 备注中加标记。
- 文档属性：`\x05SummaryInformation`（标题、主题、作者、关键词、备注、最后保存者、应用名、创建/保存时间）、`\x05DocumentSummaryInformation`（公司、经理、类别）、`\x01CompObj`。
- 限制：无公式、无批注、无图片、无定义名称、无数据验证；字体/样式只有固定的几种（常规、加粗、日期、换行、合并标题）；最多 65536 行 × 256 列；单个字符串 ≤32767 字符。
- `.et`：WPS 表格的二进制格式就是 CFB + BIFF8 Workbook，`et_workbook` 只改扩展名、应用名（"WPS 表格"）和 CompObj 用户类型。manifest notes 注明"结构与 xls 相同"。

## fmtkit.vba

```python
from fmtkit.vba import vba_project_bin, read_vba_project
b = vba_project_bin(host="excel", module_code=None, module_name="Module1",
                    excel_sheets=("Sheet1",), description="TEST SAMPLE - FICTIONAL DATA demo project")
info = read_vba_project(b)     # modules[*]["source"] 为解压后的源码
```

- `host`："word"（ThisDocument + 标准模块）、"excel"（ThisWorkbook + 每个 `excel_sheets` 的文档模块 + 标准模块；xlsx 写入器会让 `<sheetPr codeName>` 与之一致）、"powerpoint"（只有标准模块）。也接受 "docm"/"xlsm"/"pptm"。
- 其它参数：`project_name`、`codepage`（None：源码 ASCII 用 1252，否则 936）、`project_id`、`rng`（CMG/DPB/GC 种子）、`extra_modules=[(名, 源码)]`、`description`（写入 PROJECTDOCSTRING 与 PROJECT 流 `Description=`，未压缩，可被文本扫描到——自测的 planted 值放在这里）。
- dir 记录：PROJECTSYSKIND、LCID、LCIDINVOKE、CODEPAGE、NAME、DOCSTRING、HELPFILEPATH、HELPCONTEXT、LIBFLAGS、VERSION、CONSTANTS、REFERENCE（stdole）、PROJECTMODULES/COOKIE、每模块 MODULENAME/NAMEUNICODE/STREAMNAME/DOCSTRING/OFFSET=0/HELPCONTEXT/COOKIE/TYPE/Terminator、dir Terminator。`_VBA_PROJECT` = `CC 61 FF FF 00 00 00`（无性能缓存，Office 打开时按源码重新编译）。CMG/DPB/GC 用 2.4.3 数据加密算法真实生成（未保护 / 无口令 / 可见）。
- 宏内容默认只有 `MsgBox "TEST SAMPLE - FICTIONAL DATA"`。模块源码是 MS-OVBA 压缩数据，**不能**按明文扫描到；需要用 `ovba_decompress` 解压（`fmtkit.extract` 已支持）。
- `fmtkit.ooxml._opc.vba_project_bin(kind, module_code)` 会调用本模块；xlsx/docx/pptx 写入器 `build(macro=True)` 使用它。

## fmtkit.ooxml_encrypt

```python
from fmtkit.ooxml_encrypt import encrypt_ooxml, decrypt_ooxml, encrypted_docx
enc = encrypt_ooxml(plain_zip_bytes, "Lcbnk@Open2024", rng=random.Random(1), spin_count=100000)
plain = decrypt_ooxml(enc, "Lcbnk@Open2024")            # 口令错抛 ValueError；默认校验 HMAC
art = encrypted_docx(paragraphs=["…口令 Sw1tch#Fake77…"], password="Lcbnk@Open2024", rng=rng)
art = encrypted_docx(paragraphs=[...], password=pw, plain_docx=DocxBuilder(...).build().data)   # 加密任意 docx/xlsx/pptx 明文包
```

- AES-256-CBC + SHA-512，spinCount 默认 100000（hashlib 迭代约 0.1 秒，不需要降低）；EncryptionInfo 4.4 / flags 0x40；EncryptedPackage 4096 字节分段；dataIntegrity HMAC-SHA512；`\x06DataSpaces` 全套流。
- manifest：`mb.add(..., password=pw)`，planted 用 `verify=False`；**validate 若要解密核验，调用 `fmtkit.ooxml_encrypt.decrypt_ooxml(data, password)`**（`fmtkit.extract` 自带独立的 `ooxml_decrypt`，已能直接解开，并以本函数为后备）。
- `minimal_docx(paragraphs, title, author, dt)`：仅供加密样本的最小 docx；需要丰富内容时先用 `fmtkit.ooxml.docx` 生成明文包再传 `plain_docx`。
- 限制：只实现口令型 Agile Encryption（不含 Standard Encryption / RC4 CryptoAPI / 证书加密），不支持加密 xls/doc（BIFF8 FilePass、Word fEncrypted）。

## fmtkit.worddoc（最小 .doc）

```python
from fmtkit.worddoc import word_doc, read_doc
art = word_doc(paragraphs=["通知（虚构）", "联系人 电话 13600000003"], title="通知", author="行政部",
               company="澜川商业银行股份有限公司", dt=None)
read_doc(art.data)["text"]
```

- 结构：WordDocument（FIB：wIdent 0xA5EC、nFib 0x00C1、fWhichTblStm=1、fExtChar=1；正文从 0x400 起为 UTF-16LE；Sepx A4；CHPX/PAPX FKP 页）+ 1Table（Stsh：Normal / Default Paragraph Font 共 15 个固定槽、PlcfSed、PlcBteChpx、PlcBtePapx、SttbfFfn：Times New Roman / 宋体 / Arial、Dop97 500 字节、Clx：单片段 Unicode，不设压缩位）+ 属性集 + CompObj。
- 限制：只有纯文本段落（段内 `\n` 写成手动换行），全部用 Normal 样式（中文字体宋体、10.5 磅）；无表格、图片、页眉页脚、批注、字符格式。**仅用 LibreOffice 验证过（txt/pdf/docx 转换、样式与页面设置正确识别），Microsoft Word 能否打开未验证，需 Windows 复测。**

---

## 验证（`python3 -m fmtkit._selftest.cfb_check [输出目录]`，Linux 云端 90 项全部通过）

- CFB：727 个流 / 772 个目录项（含 0、1、63、64、65、511、512、513、4095、4096、4097、8192、20000、100000 字节边界、中文名、`\x05` 名、31 字符名）逐字节一致；8 MB 流产生 130 个 FAT 扇区（DIFAT 扇区链）；严格模式无告警；`file` 识别为 *Composite Document File V2 Document*；另用 `fmtkit.extract.CFB`（另一份独立实现）交叉读回。
- msg：`read_msg` 读回主题、正文、发件人、To/Cc/Bcc、附件（含 >4096 字节附件）、HTML、时间；`file` 识别为 *CDFV2 Microsoft Outlook Message*。（LibreOffice 不支持 msg。）
- xls / et：`read_xls` 还原 409 个跨 20 个 CONTINUE 的字符串、hidden / veryHidden 状态、合并/隐藏行列、属性集；LibreOffice 转 csv / pdf（pdftotext 抽出中文）/ xlsx（隐藏表 `state="hidden"`；veryHidden 被 LibreOffice 映射为 hidden，这是 LibreOffice 的限制），并读到标题/作者；`.et` 同样可被 LibreOffice 打开。
- vba：三种宿主的 dir / 模块流解压还原；解压器通过 MS-OVBA 规范 3.2 示例；`fmtkit.extract.ovba_decompress` 交叉解压；**LibreOffice 通过 UNO 加载 xlsm / docm / pptm 并导入了 `VBAProject.Module1` 宏模块源码**。
- 加密 docx：独立解密逐字节一致、错口令被拒绝、HMAC 校验；`fmtkit.extract` 的独立解密器解开；**LibreOffice 通过 UNO 用正确口令打开并导出正文，错误口令无法打开**。
- doc：`read_doc` 还原正文；LibreOffice 转 txt / pdf / docx，正文、A4 页面、Normal 样式字体（宋体）、70+ 段（多个 PAPX FKP 页）均正确。
- 自测 `run(mb, rng)` 两次输出逐字节一致；7 个样本均被 `fmtkit.extract` 抽出全部 planted 值且无结构问题。

## 需要在 Windows 上复测

- 用 Excel / WPS 打开 `cfb/server_inventory.xls`、`cfb/contacts.et`（检查隐藏表、veryHidden 表在"取消隐藏"列表中不可见）。
- 用 Outlook 打开 `cfb/vpn_notice.msg`（正文、收件人、两个附件）。
- 用 Word / Excel / PowerPoint 打开含 `vbaProject.bin` 的 docm / xlsm / pptm（VBA 编辑器里应能看到 Module1；首次打开 Office 会按源码重新编译，因为 `_VBA_PROJECT` 不含性能缓存）。
- 用 Word 以口令打开 `cfb/encrypted_notice.docx`。
- 用 Word 打开 `cfb/notice.doc`（只在 LibreOffice 下验证过）。

## 不支持 / 部分支持

- `ppt`（PowerPoint 97 二进制）、WPS 文字 `.wps`、WPS 演示 `.dps`：结构复杂（PowerPoint Document 流的记录树、持久化目录、绘图层），未实现。
- CFB v4（4096 字节扇区）：写入器只写 v3；读取器按规范接受 v4 头，但未用真实 v4 文件测试。
- xls 加密（FilePass）、doc 加密、Standard / RC4 加密的 OOXML：未实现。
- msg：无 RTF 正文、无嵌入邮件附件、命名属性表为空。
