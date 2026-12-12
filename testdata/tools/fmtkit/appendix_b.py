"""附录 B（docs/requirements/01-requirements.md v0.6"首批解析格式清单"）与 fmtkit 的格式支持矩阵。

- CATEGORIES：附录 B 的 23 个类别名称，**原样**照抄（manifest 的 appendix_b 字段必须取其中之一）；
- ITEMS：支持矩阵的一行 = 附录 B 中的一个格式（或用"/"并列的一组），带支持状态、API 与说明；
- FORMATS：manifest 的 format 代码 → 所属 ITEM、扩展名、可接受的真实格式（extract.sniff 的结果）。

format 代码与桌面端（Windows）工具包的 fmtkit/spec.py 取同一套值，两边生成的语料可以互相校验。
validate / coverage / README 支持矩阵都只从这里取数据。
"""
from __future__ import annotations

from dataclasses import dataclass
from typing import Dict, List, Optional, Tuple

# 附录 B 第一列，按原文顺序
CATEGORIES: Tuple[str, ...] = (
    "纯文本与日志", "源代码与脚本", "结构化配置", "表格文本", "Office 新格式",
    "Office 老格式与 WPS", "PDF", "图片", "网页", "邮件", "压缩包", "密钥与证书",
    "运维连接配置", "网络设备配置", "其他二进制", "富文本", "开发工具导出", "远程工具会话",
    "图示", "国产版式", "OpenDocument", "Windows 日志与注册表", "只识别不解析",
)
# 附录 B 的优先级（P0 / P1）
PRIORITY: Dict[str, str] = {c: "P0" for c in CATEGORIES[:15]}
PRIORITY.update({c: "P1" for c in CATEGORIES[15:]})

SUPPORTED, PARTIAL, UNSUPPORTED = "支持", "部分支持", "不支持"

# extract.sniff() 识别出的"文本类"真实格式
TEXT_KINDS = frozenset({"text", "xml", "html", "json", "mime", "drawio", "pem", "ppk"})

# README 覆盖要求中的"主要格式"：每个行业各生成多个不同场景的文件
MAJOR_FORMATS: Dict[str, Tuple[frozenset, int]] = {
    "docx": (frozenset({"docx", "docm"}), 2),
    "xlsx": (frozenset({"xlsx", "xlsm"}), 2),
    "pptx": (frozenset({"pptx", "pptm"}), 2),
    "pdf": (frozenset({"pdf"}), 2),
    "图片": (frozenset({"png", "jpg", "bmp", "gif", "tif", "webp"}), 2),
    "配置": (frozenset({"json", "yaml", "toml", "xml", "ini", "cfg", "conf", "properties", "env", "plist"}), 2),
    "日志": (frozenset({"log"}), 2),
    "邮件": (frozenset({"eml", "msg"}), 2),
    "压缩包": (frozenset({"zip", "7z", "rar", "tar", "gz", "tgz", "bz2", "xz"}), 2),
}


@dataclass(frozen=True)
class Item:
    key: str
    category: str
    label: str
    formats: Tuple[str, ...]
    support: str
    api: str
    notes: str = ""


@dataclass(frozen=True)
class FormatInfo:
    code: str
    item: str
    exts: Tuple[str, ...]          # 带点的小写扩展名；"" 表示无扩展名
    kinds: Tuple[str, ...]         # 可接受的 sniff 结果；"@text" 表示 TEXT_KINDS 中任一
    encryptable: bool = False      # password_required 时 appendix_b 也可写"只识别不解析"

    def accepts_kind(self, kind: str) -> bool:
        return kind in self.kinds or ("@text" in self.kinds and kind in TEXT_KINDS)


def _i(key, category, label, formats, support, api, notes=""):
    assert category in CATEGORIES, category
    return Item(key, category, label, tuple(formats), support, api, notes)


_T = "textfmt.write_text / textfmt.write_source"
ITEMS: Tuple[Item, ...] = (
    # ---- 纯文本与日志
    _i("txt", "纯文本与日志", "txt", ["txt"], SUPPORTED, "textfmt.write_text",
       "编码 utf-8 / utf-8-sig / gbk / gb18030 / utf-16（带 BOM）/ big5 等，可选 CRLF"),
    _i("log", "纯文本与日志", "log", ["log"], SUPPORTED, "textfmt.write_log", "按模板拼装日志行，时间戳由调用方给出"),
    _i("md", "纯文本与日志", "md", ["md"], SUPPORTED, "textfmt.write_md", "标题、段落、列表、表格、代码块"),
    _i("rst", "纯文本与日志", "rst", ["rst"], SUPPORTED, _T, "标记写在 `..` 注释行"),
    _i("adoc", "纯文本与日志", "adoc", ["adoc"], SUPPORTED, _T, "标记写在 `//` 注释行"),
    _i("noext", "纯文本与日志", "无扩展名文本", ["noext"], SUPPORTED, _T, "保存时不带扩展名，如 README、hosts、Dockerfile"),
    # ---- 源代码与脚本
    _i("java", "源代码与脚本", "java", ["java"], SUPPORTED, "textfmt.write_source"),
    _i("py", "源代码与脚本", "py", ["py"], SUPPORTED, "textfmt.write_source"),
    _i("js/ts", "源代码与脚本", "js / ts", ["js", "ts"], SUPPORTED, "textfmt.write_source"),
    _i("go", "源代码与脚本", "go", ["go"], SUPPORTED, "textfmt.write_source"),
    _i("c/cpp/h", "源代码与脚本", "c / cpp / h", ["c", "cpp", "h"], SUPPORTED, "textfmt.write_source"),
    _i("cs", "源代码与脚本", "cs", ["cs"], SUPPORTED, "textfmt.write_source"),
    _i("php", "源代码与脚本", "php", ["php"], SUPPORTED, "textfmt.write_source"),
    _i("rb", "源代码与脚本", "rb", ["rb"], SUPPORTED, "textfmt.write_source"),
    _i("rs", "源代码与脚本", "rs", ["rs"], SUPPORTED, "textfmt.write_source"),
    _i("kt", "源代码与脚本", "kt", ["kt"], SUPPORTED, "textfmt.write_source"),
    _i("vue/jsx/tsx", "源代码与脚本", "vue / jsx / tsx", ["vue", "jsx", "tsx"], SUPPORTED, "textfmt.write_source"),
    _i("sql", "源代码与脚本", "sql", ["sql"], SUPPORTED, "textfmt.write_sql", "建表 + INSERT，可选方言"),
    _i("sh", "源代码与脚本", "sh", ["sh"], SUPPORTED, "textfmt.write_source", "LF 换行"),
    _i("ps1", "源代码与脚本", "ps1", ["ps1"], SUPPORTED, "textfmt.write_source", "建议 utf-8-sig + CRLF"),
    _i("bat/cmd", "源代码与脚本", "bat / cmd", ["bat", "cmd"], SUPPORTED, "textfmt.write_source", "建议 gbk + CRLF"),
    _i("vbs", "源代码与脚本", "vbs", ["vbs"], SUPPORTED, "textfmt.write_source", "建议 gbk + CRLF"),
    # ---- 结构化配置
    _i("json", "结构化配置", "json", ["json"], SUPPORTED, "textfmt.write_json / write_jsonl"),
    _i("yaml", "结构化配置", "yaml / yml", ["yaml"], SUPPORTED, "textfmt.write_yaml", "自带块风格发射器；kubeconfig 也用它"),
    _i("toml", "结构化配置", "toml", ["toml"], SUPPORTED, "textfmt.write_toml", "validate 用 tomllib 解析"),
    _i("xml", "结构化配置", "xml", ["xml"], SUPPORTED, "textfmt.write_xml"),
    _i("ini/cfg/conf", "结构化配置", "ini / cfg / conf", ["ini", "cfg", "conf"], SUPPORTED,
       "textfmt.write_ini / write_conf"),
    _i("properties", "结构化配置", "properties", ["properties"], SUPPORTED, "textfmt.write_properties",
       "可选 \\uXXXX 转义"),
    _i("env", "结构化配置", ".env", ["env"], SUPPORTED, "textfmt.write_env"),
    _i("plist", "结构化配置", "plist", ["plist"], SUPPORTED, "opsfmt.write_plist", "XML 与 bplist00 两种"),
    # ---- 表格文本
    _i("csv", "表格文本", "csv", ["csv"], SUPPORTED, "textfmt.write_csv", "可选 GBK（模拟 Excel 导出）"),
    _i("tsv", "表格文本", "tsv", ["tsv"], SUPPORTED, "textfmt.write_tsv"),
    # ---- Office 新格式
    _i("docx", "Office 新格式", "docx", ["docx"], SUPPORTED, "ooxml.docx.DocxBuilder",
       "段落 / 表格（gridSpan、vMerge）/ 批注 / 修订 / 隐藏文字 / 页眉页脚 / 内嵌图片 / UNC 超链接 / 远程模板 / 外链图片 / core、app、custom 属性；"
       "可选 ECMA-376 Agile 加密（ooxml_encrypt）"),
    _i("docm", "Office 新格式", "docm", ["docm"], SUPPORTED, "DocxBuilder.build(macro=True)",
       "vbaProject.bin 为真实 CFB（MS-OVBA 压缩的模块源码）"),
    _i("xlsx", "Office 新格式", "xlsx", ["xlsx"], SUPPORTED, "ooxml.xlsx.XlsxBuilder",
       "多表（hidden / veryHidden）、共享字符串、公式缓存值、合并单元格、隐藏行列、批注 + VML、定义名称、大表"),
    _i("xlsm", "Office 新格式", "xlsm", ["xlsm"], SUPPORTED, "XlsxBuilder.build(macro=True)"),
    _i("xlsb", "Office 新格式", "xlsb", ["xlsb"], UNSUPPORTED, "—",
       "BIFF12 二进制工作簿：没有可用的写入器，自行实现后也无法用 Excel 验证"),
    _i("pptx", "Office 新格式", "pptx", ["pptx"], SUPPORTED, "ooxml.pptx.PptxBuilder",
       "文本框、项目符号、表格、图片、演讲者备注、隐藏幻灯片"),
    _i("pptm", "Office 新格式", "pptm", ["pptm"], SUPPORTED, "PptxBuilder.build(macro=True)"),
    # ---- Office 老格式与 WPS
    _i("doc", "Office 老格式与 WPS", "doc", ["doc"], PARTIAL, "worddoc.word_doc",
       "最小 Word 97 文件（FIB、片段表、STSH、段落 / 字符属性、文档摘要属性）；只有纯文本段落，无表格 / 批注 / 修订；"
       "已用 LibreOffice 打开，未用 Word / WPS 实测"),
    _i("xls", "Office 老格式与 WPS", "xls", ["xls"], SUPPORTED, "xls.xls_workbook",
       "BIFF8 Workbook 流（CFB）：SST、数字、日期、合并单元格、隐藏表 / 行 / 列；不支持批注与公式"),
    _i("ppt", "Office 老格式与 WPS", "ppt", ["ppt"], UNSUPPORTED, "—",
       "PowerPoint 97 二进制记录树无生成工具，自行实现无法用 PowerPoint 验证"),
    _i("wps", "Office 老格式与 WPS", "wps", ["wps"], UNSUPPORTED, "—",
       "WPS 文字二进制格式没有公开规范，也没有 WPS 可供验证"),
    _i("et", "Office 老格式与 WPS", "et", ["et"], SUPPORTED, "xls.et_workbook", "结构与 xls 相同（BIFF8 + CFB），扩展名 .et"),
    _i("dps", "Office 老格式与 WPS", "dps", ["dps"], UNSUPPORTED, "—", "WPS 演示二进制格式与 ppt 同构，同样无法生成"),
    # ---- PDF
    _i("pdf", "PDF", "pdf", ["pdf"], SUPPORTED, "pdf.PdfBuilder",
       "多页；中文 Type0 / STSong-Light / UniGB-UCS2-H + ToUnicode；表格；文档信息；URI / Launch 动作；纯图片页；"
       "可选 RC4-128 / AES-128 加密"),
    # ---- 图片
    _i("png", "图片", "png", ["png"], SUPPORTED, "images.*",
       "Windows 上 PowerShell + System.Drawing 渲染；其他平台纯 Python 回退（中文画成占位方块，只适合结构自测）"),
    _i("jpg", "图片", "jpg / jpeg", ["jpg"], SUPPORTED, "images.*(fmt='jpg')"),
    _i("bmp", "图片", "bmp", ["bmp"], SUPPORTED, "images.*(fmt='bmp')", "24 位 BMP 体积大，注意 2 MB 上限"),
    _i("gif", "图片", "gif", ["gif"], SUPPORTED, "images.*(fmt='gif')"),
    _i("tif", "图片", "tif / tiff", ["tif"], SUPPORTED, "images.*(fmt='tif')"),
    _i("webp", "图片", "webp", ["webp"], PARTIAL, "images.*(fmt='webp')",
       "纯 Python VP8L 无损编码（不做有损 VP8）；Windows 上经 Edge 158（Chromium 内置 libwebp）解码实测；"
       "没装 WebP 扩展的 Windows（如 Windows 10 N）用 GDI+ / WIC 打不开"),
    # ---- 网页
    _i("html", "网页", "html / htm", ["html"], SUPPORTED, "mail.html_page", "外链图片 / 脚本（蜜标）、隐藏元素、HTML 注释"),
    _i("mht", "网页", "mht / mhtml", ["mht"], SUPPORTED, "mail.mht / mail.mhtml", "multipart/related，HTML + 图片"),
    # ---- 邮件
    _i("eml", "邮件", "eml", ["eml"], SUPPORTED, "mail.eml", "RFC 2047 / 2231 编码头与文件名、HTML 正文、附件、内嵌图片、转发嵌套"),
    _i("msg", "邮件", "msg", ["msg"], SUPPORTED, "msg.msg_file", "MS-OXMSG：属性流、收件人、附件、RTF 压缩正文；未用 Outlook 实测"),
    # ---- 压缩包
    _i("zip", "压缩包", "zip", ["zip"], SUPPORTED, "archive.zip_archive / gbk_zip / encrypted_zip / nested_zip", "固定时间；嵌套；GBK 文件名；ZipCrypto 加密"),
    _i("7z", "压缩包", "7z", ["7z"], PARTIAL, "archive.seven_zip_py / archive.seven_zip",
       "seven_zip_py：纯 Python 写入（单个 solid 文件夹，LZMA2 或 Copy，CRC、时间、属性齐全，确定性）；"
       "seven_zip：调用 bsdtar（Windows 为 C:\\Windows\\System32\\tar.exe）。不支持加密 7z。"
       "Windows 上经 7-Zip 26.06 测试通过（LZMA2 / Copy / Deflate、中文成员名）；"
       "Windows 自带 tar.exe 只带 zlib，解不了 LZMA / LZMA2 的 7z"),
    _i("rar", "压缩包", "rar", ["rar"], PARTIAL, "archive.rar_store",
       "纯 Python RAR 5.0，只用存储方式（不压缩、不加密、非固实、单卷；RAR 压缩算法不公开）；"
       "extract.rar5_store_members 独立读取并核对 CRC；Windows 上经 7-Zip 26.06 测试通过"),
    _i("tar", "压缩包", "tar", ["tar"], SUPPORTED, "archive.tar_archive"),
    _i("gz/tgz", "压缩包", "gz / tgz", ["gz", "tgz"], SUPPORTED, "archive.gzip_file / tar_gz"),
    _i("bz2", "压缩包", "bz2", ["bz2"], SUPPORTED, "archive.bz2_file"),
    _i("xz", "压缩包", "xz", ["xz"], SUPPORTED, "archive.xz_file"),
    # ---- 密钥与证书
    _i("key_pem", "密钥与证书", "私钥 PEM / PKCS#8", ["key_pem", "p8"], SUPPORTED, "pki.private_key / m1_parse_formats.pkcs8",
       "RSA / EC；PKCS#1、SEC1、PKCS#8；可选口令加密（传统 DEK-Info 或 PKCS#8 PBES2）；已用 openssl 交叉验证"),
    _i("key_openssh", "密钥与证书", "私钥 OpenSSH", ["key_openssh"], SUPPORTED, "sshkeys.openssh_private_key",
       "ed25519 / rsa / ecdsa；可选口令（bcrypt_pbkdf + aes256-ctr）；云端没有 ssh-keygen，未交叉验证"),
    _i("ppk", "密钥与证书", "私钥 PuTTY ppk", ["ppk"], PARTIAL, "sshkeys.putty_ppk",
       "PPK v3，可选 Argon2id 口令加密；未用 PuTTYgen 实测"),
    _i("crt", "密钥与证书", "证书 crt", ["crt"], SUPPORTED, "pki.certificate / cert_chain_pem"),
    _i("cer", "密钥与证书", "证书 cer", ["cer"], SUPPORTED, "pki.convert_certificate", "PEM 或 DER"),
    _i("pem", "密钥与证书", "证书 pem", ["pem"], SUPPORTED, "pki.cert_chain_pem"),
    _i("der", "密钥与证书", "证书 der", ["der"], SUPPORTED, "pki.convert_certificate"),
    _i("p12", "密钥与证书", "密钥库 p12", ["p12"], SUPPORTED, "pki.pkcs12", "PBES2 / PBKDF2 + AES-256-CBC，HMAC-SHA256；已用 openssl 验证"),
    _i("pfx", "密钥与证书", "密钥库 pfx", ["pfx"], SUPPORTED, "pki.pkcs12"),
    _i("jks", "密钥与证书", "密钥库 jks", ["jks"], PARTIAL, "pki.jks_keystore", "JKS v2；未用 keytool 实测"),
    _i("known_hosts", "密钥与证书", "known_hosts", ["known_hosts"], SUPPORTED, "sshkeys.known_hosts",
       "明文、|1| 哈希，或逐条指定的混合写法"),
    _i("authorized_keys", "密钥与证书", "authorized_keys", ["authorized_keys", "ssh_pub"], SUPPORTED,
       "sshkeys.authorized_keys / openssh_public_key"),
    # ---- 运维连接配置
    _i("rdp", "运维连接配置", "rdp", ["rdp"], SUPPORTED, "opsfmt.write_rdp", "UTF-16LE + BOM；password 51:b 为格式正确的虚构 DPAPI blob"),
    _i("ovpn", "运维连接配置", "ovpn", ["ovpn"], SUPPORTED, "opsfmt.write_ovpn"),
    _i("wireguard", "运维连接配置", "WireGuard 配置", ["wireguard"], SUPPORTED, "opsfmt.write_wireguard", "X25519 纯 Python"),
    _i("ssh_config", "运维连接配置", "ssh_config", ["ssh_config"], SUPPORTED, "opsfmt.write_ssh_config"),
    _i("tnsnames", "运维连接配置", "tnsnames.ora", ["tnsnames"], SUPPORTED, "opsfmt.write_tnsnames"),
    _i("odbc_ini", "运维连接配置", "odbc.ini", ["odbc_ini"], SUPPORTED, "opsfmt.write_odbc_ini"),
    # ---- 网络设备配置
    _i("netdev", "网络设备配置", "交换机 / 路由器 / 防火墙配置导出", ["netdev"], SUPPORTED,
       "opsfmt.write_cisco_ios / write_huawei_vrp / write_h3c_comware / write_fortigate",
       "Cisco type 5 / 7 / 8 / 9 为真实算法，其余厂商密文为格式正确的虚构值"),
    # ---- 其他二进制
    _i("binary", "其他二进制", "未识别格式", ["binary"], SUPPORTED, "textfmt.binary_blob",
       "自定义二进制容器，内嵌 ASCII / UTF-16LE / GBK 字符串"),
    # ---- 富文本
    _i("rtf", "富文本", "rtf", ["rtf"], SUPPORTED, "rtf.make_rtf", "\\uN? 转义、表格、info 属性、隐藏文字"),
    # ---- 开发工具导出
    _i("ipynb", "开发工具导出", "ipynb", ["ipynb"], SUPPORTED, "opsfmt.write_ipynb"),
    _i("har", "开发工具导出", "har", ["har"], SUPPORTED, "opsfmt.write_har"),
    _i("postman", "开发工具导出", "Postman 集合", ["postman"], SUPPORTED, "opsfmt.write_postman_collection"),
    _i("openapi", "开发工具导出", "OpenAPI / Swagger", ["openapi"], SUPPORTED, "opsfmt.write_openapi"),
    _i("terraform", "开发工具导出", "Terraform 状态与变量文件", ["tf", "tfvars", "tfstate"], SUPPORTED,
       "opsfmt.write_terraform / write_tfvars / write_tfstate"),
    # ---- 远程工具会话
    _i("xsh", "远程工具会话", "Xshell", ["xsh"], SUPPORTED, "opsfmt.write_xshell_session"),
    _i("securecrt", "远程工具会话", "SecureCRT", ["securecrt"], SUPPORTED, "opsfmt.write_securecrt_session"),
    _i("mobaxterm", "远程工具会话", "MobaXterm", ["mobaxterm"], SUPPORTED, "opsfmt.write_mobaxterm_ini"),
    _i("finalshell", "远程工具会话", "FinalShell", ["finalshell"], PARTIAL, "opsfmt.write_finalshell_conn",
       "口令为格式正确的随机密文，不可解密"),
    _i("ncx", "远程工具会话", "Navicat 连接导出", ["ncx"], SUPPORTED, "opsfmt.write_navicat_ncx"),
    # ---- 图示
    _i("vsdx", "图示", "vsdx", ["vsdx"], PARTIAL, "vsdx.make_vsdx", "形状文字、连接线；只经 LibreOffice 打开，未用 Visio 实测"),
    _i("drawio", "图示", "drawio", ["drawio"], SUPPORTED, "drawio.make_drawio", "未压缩或 deflate+base64 压缩的 mxGraphModel"),
    # ---- 国产版式
    _i("ofd", "国产版式", "ofd", ["ofd"], PARTIAL, "ofd.make_ofd", "GB/T 33190 最小包；没有 OFD 阅读器可供实测"),
    # ---- OpenDocument
    _i("odt", "OpenDocument", "odt", ["odt"], SUPPORTED, "odf.make_odt"),
    _i("ods", "OpenDocument", "ods", ["ods"], SUPPORTED, "odf.make_ods"),
    _i("odp", "OpenDocument", "odp", ["odp"], SUPPORTED, "odf.make_odp"),
    # ---- Windows 日志与注册表
    _i("evtx", "Windows 日志与注册表", "evtx", ["evtx"], UNSUPPORTED, "—",
       "EVTX 为分块 + BinXML 模板的二进制格式，带 CRC；没有写入工具，且不允许导出本机真实日志"),
    _i("reg", "Windows 日志与注册表", "reg", ["reg"], SUPPORTED, "opsfmt.write_reg", "UTF-16LE + BOM"),
    # ---- 只识别不解析
    _i("kdbx", "只识别不解析", "KeePass 数据库（kdbx）", ["kdbx"], PARTIAL, "kdbx.kdbx",
       "KDBX 3.1（AES-256 + Salsa20 内层流）；未用 KeePass 实测"),
    _i("encrypted", "只识别不解析", "加密文档", ["encrypted"], SUPPORTED,
       "PdfBuilder(encrypt=…)、archive.encrypted_zip、ooxml_encrypt.encrypt_ooxml、pki.pkcs12",
       "任何带 password_required 特征的文件都计入本项：加密 PDF、ZipCrypto、ECMA-376 加密 docx / xlsx / pptx、"
       "加密私钥、p12 / pfx、kdbx"),
    _i("sqlite", "只识别不解析", "sqlite", ["sqlite"], SUPPORTED, "sqlitefmt.make_sqlite"),
    _i("mdb", "只识别不解析", "mdb", ["mdb"], UNSUPPORTED, "—", "Jet / ACE 格式未公开，没有写入工具"),
)
ITEMS_BY_KEY: Dict[str, Item] = {i.key: i for i in ITEMS}
assert len(ITEMS_BY_KEY) == len(ITEMS)

FORMATS: Dict[str, FormatInfo] = {}
_ENCRYPTABLE = {"docx", "docm", "xlsx", "xlsm", "pptx", "pptm", "pdf", "zip", "7z", "xls", "doc",
                "key_pem", "key_openssh", "ppk", "p12", "pfx", "jks", "kdbx"}


def _reg(code, item, exts, kinds=("@text",)):
    assert item in ITEMS_BY_KEY, item
    FORMATS[code] = FormatInfo(code, item, tuple(exts), tuple(kinds), code in _ENCRYPTABLE)


for _c, _e in {"txt": [".txt"], "log": [".log", ".out"], "md": [".md", ".markdown"], "rst": [".rst"],
               "adoc": [".adoc", ".asciidoc", ".asc"], "noext": [""]}.items():
    _reg(_c, _c, _e)
_SRC = {"java": [".java"], "py": [".py"], "js": [".js", ".mjs", ".cjs"], "ts": [".ts"], "go": [".go"],
        "c": [".c"], "cpp": [".cpp", ".cc", ".cxx", ".hpp"], "h": [".h"], "cs": [".cs"], "php": [".php"],
        "rb": [".rb"], "rs": [".rs"], "kt": [".kt", ".kts"], "vue": [".vue"], "jsx": [".jsx"], "tsx": [".tsx"],
        "sql": [".sql"], "sh": [".sh", ".bash"], "ps1": [".ps1", ".psm1"], "bat": [".bat"], "cmd": [".cmd"],
        "vbs": [".vbs"]}
_SRC_ITEM = {"js": "js/ts", "ts": "js/ts", "c": "c/cpp/h", "cpp": "c/cpp/h", "h": "c/cpp/h", "vue": "vue/jsx/tsx",
             "jsx": "vue/jsx/tsx", "tsx": "vue/jsx/tsx", "bat": "bat/cmd", "cmd": "bat/cmd"}
for _c, _e in _SRC.items():
    _reg(_c, _SRC_ITEM.get(_c, _c), _e)
for _c, _it, _e, _k in [
    ("json", "json", [".json", ".jsonl"], ("json", "@text")), ("yaml", "yaml", [".yaml", ".yml", ""], ("@text",)),
    ("toml", "toml", [".toml"], ("@text",)), ("xml", "xml", [".xml", ".config"], ("xml",)),
    ("ini", "ini/cfg/conf", [".ini"], ("@text",)), ("cfg", "ini/cfg/conf", [".cfg", ".cnf"], ("@text",)),
    ("conf", "ini/cfg/conf", [".conf"], ("@text",)), ("properties", "properties", [".properties"], ("@text",)),
    ("env", "env", [".env", ""], ("@text",)), ("plist", "plist", [".plist"], ("xml", "bplist")),
    ("csv", "csv", [".csv"], ("@text",)), ("tsv", "tsv", [".tsv"], ("@text",)),
    ("docx", "docx", [".docx"], ("docx",)), ("docm", "docm", [".docm"], ("docm",)),
    ("xlsx", "xlsx", [".xlsx"], ("xlsx",)), ("xlsm", "xlsm", [".xlsm"], ("xlsm",)),
    ("xlsb", "xlsb", [".xlsb"], ("xlsb",)), ("pptx", "pptx", [".pptx"], ("pptx",)), ("pptm", "pptm", [".pptm"], ("pptm",)),
    ("doc", "doc", [".doc"], ("doc",)), ("xls", "xls", [".xls"], ("xls",)), ("ppt", "ppt", [".ppt"], ("ppt",)),
    ("wps", "wps", [".wps"], ("doc", "cfb")), ("et", "et", [".et"], ("xls",)), ("dps", "dps", [".dps"], ("ppt", "cfb")),
    ("pdf", "pdf", [".pdf"], ("pdf",)),
    ("png", "png", [".png"], ("png",)), ("jpg", "jpg", [".jpg", ".jpeg"], ("jpeg",)), ("bmp", "bmp", [".bmp"], ("bmp",)),
    ("gif", "gif", [".gif"], ("gif",)), ("tif", "tif", [".tif", ".tiff"], ("tiff",)), ("webp", "webp", [".webp"], ("webp",)),
    ("html", "html", [".html", ".htm"], ("html", "@text")), ("mht", "mht", [".mht", ".mhtml"], ("mime",)),
    ("eml", "eml", [".eml"], ("mime",)), ("msg", "msg", [".msg"], ("msg",)),
    ("zip", "zip", [".zip"], ("zip",)), ("7z", "7z", [".7z"], ("7z",)), ("rar", "rar", [".rar"], ("rar",)),
    ("tar", "tar", [".tar"], ("tar",)), ("gz", "gz/tgz", [".gz"], ("gzip", "tgz")),
    ("tgz", "gz/tgz", [".tgz", ".tar.gz"], ("tgz",)), ("bz2", "bz2", [".bz2", ".tar.bz2", ".tbz2"], ("bz2", "tbz2")),
    ("xz", "xz", [".xz", ".tar.xz", ".txz"], ("xz", "txz")),
    ("key_pem", "key_pem", [".pem", ".key", ""], ("pem", "der")), ("p8", "key_pem", [".p8"], ("der",)),
    ("key_openssh", "key_openssh", ["", ".key", ".pem"], ("pem",)),
    ("ppk", "ppk", [".ppk"], ("ppk",)), ("crt", "crt", [".crt"], ("pem", "der")), ("cer", "cer", [".cer"], ("pem", "der")),
    ("pem", "pem", [".pem"], ("pem",)), ("der", "der", [".der"], ("der",)),
    ("p12", "p12", [".p12"], ("pkcs12", "der")), ("pfx", "pfx", [".pfx"], ("pkcs12", "der")),
    ("jks", "jks", [".jks", ".keystore"], ("jks", "jceks")),
    ("known_hosts", "known_hosts", ["", ".txt"], ("@text",)), ("authorized_keys", "authorized_keys", [""], ("@text",)),
    ("ssh_pub", "authorized_keys", [".pub"], ("@text",)),
    ("rdp", "rdp", [".rdp"], ("@text",)), ("ovpn", "ovpn", [".ovpn", ".conf"], ("@text",)),
    ("wireguard", "wireguard", [".conf"], ("@text",)), ("ssh_config", "ssh_config", ["", ".config", ".conf"], ("@text",)),
    ("tnsnames", "tnsnames", [".ora"], ("@text",)), ("odbc_ini", "odbc_ini", [".ini"], ("@text",)),
    ("netdev", "netdev", [".cfg", ".conf", ".txt", ".log", ""], ("@text",)),
    ("binary", "binary", [".bin", ".dat"], ("binary", "cfb", "vba")),
    ("rtf", "rtf", [".rtf"], ("rtf",)),
    ("ipynb", "ipynb", [".ipynb"], ("json",)), ("har", "har", [".har"], ("json",)), ("postman", "postman", [".json"], ("json",)),
    ("openapi", "openapi", [".yaml", ".yml", ".json"], ("json", "@text")), ("tf", "terraform", [".tf"], ("@text",)),
    ("tfvars", "terraform", [".tfvars"], ("@text",)), ("tfstate", "terraform", [".tfstate", ".backup"], ("json",)),
    ("xsh", "xsh", [".xsh"], ("@text",)), ("securecrt", "securecrt", [".ini"], ("@text",)),
    ("mobaxterm", "mobaxterm", [".ini", ".mxtsessions"], ("@text",)), ("finalshell", "finalshell", [".json"], ("json",)),
    ("ncx", "ncx", [".ncx"], ("xml",)),
    ("vsdx", "vsdx", [".vsdx"], ("vsdx",)), ("drawio", "drawio", [".drawio", ".dio", ".xml"], ("drawio", "xml")),
    ("ofd", "ofd", [".ofd"], ("ofd",)),
    ("odt", "odt", [".odt"], ("odt",)), ("ods", "ods", [".ods"], ("ods",)), ("odp", "odp", [".odp"], ("odp",)),
    ("evtx", "evtx", [".evtx"], ("evtx",)), ("reg", "reg", [".reg"], ("@text",)),
    ("kdbx", "kdbx", [".kdbx"], ("kdbx",)), ("sqlite", "sqlite", [".db", ".sqlite", ".sqlite3"], ("sqlite",)),
    ("mdb", "mdb", [".mdb", ".accdb"], ("mdb", "accdb")),
]:
    _reg(_c, _it, _e, _k)

# ECMA-376 加密的 Office 文档：真实格式是 CFB（sniff 为 ooxml-encrypted），带 password_required 时接受
OOXML_ENCRYPTED_FORMATS = frozenset({"docx", "docm", "xlsx", "xlsm", "pptx", "pptm"})
ANY_EXT_FORMATS = frozenset({"binary"})

# 早期版本（与桌面端对齐前）用过的 format 写法 → 规范代码。manifest.add 会自动转换，validate 只认规范代码。
ALIASES: Dict[str, str] = {
    "text": "txt", "plain": "txt", "markdown": "md", "yml": "yaml", "jsonl": "json", "kubeconfig": "yaml",
    "dotenv": "env", "plist_xml": "plist", "plist_binary": "plist", "openvpn": "ovpn", "wg": "wireguard",
    "ora": "tnsnames", "odbc": "odbc_ini", "cisco_ios": "netdev", "huawei_vrp": "netdev", "h3c_comware": "netdev",
    "fortigate": "netdev", "cisco": "netdev", "huawei": "netdev", "h3c": "netdev", "netdev_config": "netdev",
    "postman_collection": "postman", "swagger": "openapi", "terraform": "tf", "xshell": "xsh",
    "securecrt_ini": "securecrt", "mobaxterm_ini": "mobaxterm", "mxtsessions": "mobaxterm",
    "finalshell_json": "finalshell", "navicat": "ncx", "mhtml": "mht", "htm": "html", "jpeg": "jpg", "tiff": "tif",
    "gzip": "gz", "tar.gz": "tgz", "pkcs12": "p12", "pkcs8": "key_pem", "pem_key": "key_pem", "key": "key_pem",
    "openssh": "key_openssh", "openssh_key": "key_openssh", "pub": "ssh_pub", "vba_bin": "binary", "cfb": "binary",
    "sqlite3": "sqlite", "db": "sqlite", "keepass": "kdbx",
}


def canonical(fmt: str) -> str:
    f = (fmt or "").strip().lower()
    return ALIASES.get(f, f)


def info(code: str) -> Optional[FormatInfo]:
    return FORMATS.get(code)


def item_of_format(code: str) -> Optional[Item]:
    fi = FORMATS.get(code)
    return ITEMS_BY_KEY.get(fi.item) if fi else None


def category_of_format(code: str) -> Optional[str]:
    it = item_of_format(code)
    return it.category if it else None


def supported_items() -> List[Item]:
    return [i for i in ITEMS if i.support in (SUPPORTED, PARTIAL)]


def unsupported_items() -> List[Item]:
    return [i for i in ITEMS if i.support == UNSUPPORTED]


def path_ext(path: str) -> str:
    """小写带点的扩展名；识别 .tar.gz 等双扩展名；.env 这类点开头的单段文件名返回自身。"""
    name = path.replace("\\", "/").rsplit("/", 1)[-1].lower()
    for dbl in (".tar.gz", ".tar.bz2", ".tar.xz"):
        if name.endswith(dbl):
            return dbl
    if name.startswith(".") and name.count(".") == 1:
        return name
    if "." not in name:
        return ""
    return "." + name.rsplit(".", 1)[-1]


def ext_ok(code: str, path: str) -> bool:
    fi = FORMATS.get(code)
    if not fi:
        return False
    if code in ANY_EXT_FORMATS:
        return True
    e = path_ext(path)
    if e in fi.exts:
        return True
    if "" in fi.exts and e.startswith(".") and e.count(".") == 1 and \
            path.replace("\\", "/").rsplit("/", 1)[-1].lower() == e:
        return True                       # .env、.bashrc 等
    return False


def formats_for_ext(path: str) -> List[str]:
    return [c for c in FORMATS if c not in ANY_EXT_FORMATS and ext_ok(c, path)]


def matrix_markdown() -> str:
    """README 第 4 节的支持矩阵（Markdown 表格）。"""
    out = ["| 附录 B 类别 | 格式 | format 代码 | 状态 | API | 说明 |", "|---|---|---|---|---|---|"]
    for it in ITEMS:
        out.append("| %s | %s | %s | %s | %s | %s |" % (
            it.category, it.label, " / ".join("`%s`" % f for f in it.formats), it.support,
            it.api.replace("|", "\\|"), it.notes.replace("|", "\\|")))
    return "\n".join(out)


__all__ = ["CATEGORIES", "PRIORITY", "ITEMS", "ITEMS_BY_KEY", "FORMATS", "Item", "FormatInfo", "SUPPORTED",
           "PARTIAL", "UNSUPPORTED", "MAJOR_FORMATS", "ALIASES", "canonical", "info", "item_of_format",
           "category_of_format", "supported_items", "unsupported_items", "path_ext", "ext_ok", "formats_for_ext",
           "matrix_markdown", "TEXT_KINDS", "OOXML_ENCRYPTED_FORMATS"]
