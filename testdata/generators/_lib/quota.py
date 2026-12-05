"""按 testdata/generators/README.md 第 2 节（数量下限）与第 3 节第 4 条（篇幅下限）检查一个行业语料目录。

validate 只检查附录 B 每项 ≥ 1、主要格式 ≥ 2 等；这里补上 README 的全部硬性下限，读的是磁盘上的
manifest.json 与文件本身（篇幅、页数、行数、编码都从文件字节里数），不信任生成脚本的自述。

    from _lib import quota
    res = quota.check(root, tags)     # tags：{相对路径: {"image:terminal", "vendor:cisco", ...}}（截图种类、设备厂商）
    print(quota.render(res))
    res["failures"]                   # 未满足的项目（字符串列表）

只用标准库与 fmtkit。
"""
from __future__ import annotations

import io
import json
import re
import zipfile
from html import unescape
from pathlib import Path
from typing import Dict, List, Optional

DOCX = {"docx", "docm"}
XLSX = {"xlsx", "xlsm"}
PPTX = {"pptx", "pptm"}
IMAGES = {"png", "jpg", "bmp", "gif", "tif", "webp"}
CONFIGS = {"json", "yaml", "toml", "xml", "ini", "cfg", "conf", "properties", "env"}
LOGS = {"log"}
CODE = {"java", "py", "js", "ts", "go", "c", "cpp", "h", "cs", "php", "rb", "rs", "kt", "vue", "jsx", "tsx",
        "sql", "sh", "ps1", "bat", "cmd", "vbs"}
LANG_OF = {"js": "js/ts", "ts": "js/ts", "c": "c/cpp", "cpp": "c/cpp", "h": "c/cpp", "vue": "js/ts", "jsx": "js/ts",
           "tsx": "js/ts", "bat": "bat/cmd", "cmd": "bat/cmd"}
MAIL = {"eml", "msg"}
ARCHIVES = {"zip", "7z", "rar", "tar", "gz", "tgz", "bz2", "xz"}
NETDEV = {"netdev"}
OPSCONN = {"rdp", "ovpn", "wireguard", "ssh_config", "tnsnames", "odbc_ini"}
KEYS = {"key_pem", "key_openssh", "ppk", "crt", "cer", "pem", "der", "p12", "pfx", "jks", "known_hosts",
        "authorized_keys", "ssh_pub"}
DEVTOOLS = {"har", "postman", "openapi", "ipynb", "tf", "tfvars", "tfstate"}
REMOTE = {"xsh", "securecrt", "mobaxterm", "finalshell", "ncx"}
# 计入编码统计的文本类格式（邮件、网页归档本身就是 CRLF，不计）
TEXTISH = (CONFIGS | LOGS | CODE | OPSCONN | DEVTOOLS | REMOTE |
           {"txt", "md", "rst", "adoc", "noext", "csv", "tsv", "plist", "reg", "html", "known_hosts",
            "authorized_keys", "ssh_pub", "netdev", "rtf"})

MIN = {"files": 120, "docx": 6, "xlsx": 6, "pptx": 3, "pdf": 5, "images": 10, "configs": 12, "logs": 5,
       "code": 10, "code_langs": 6, "mail": 6, "archives": 8, "netdev": 4, "netdev_vendors": 3, "opsconn": 6,
       "keys": 8, "devtools": 5, "remote": 5, "planted": 500, "per_entity": 3, "per_risk": 4,
       "reuse_groups": 3, "reuse_formats": 3, "gbk": 3, "utf16": 2, "crlf": 3,
       "docx_chars": 1500, "xlsx_rows": 30, "pptx_slides": 6, "pdf_pages": 2, "log_lines": 200, "code_lines": 80,
       "large_rows": 500}
MAX_FILE = 2 * 1024 * 1024
MAX_DIR = 15 * 1024 * 1024


def _zip(data: bytes) -> Optional[zipfile.ZipFile]:
    try:
        return zipfile.ZipFile(io.BytesIO(data))
    except zipfile.BadZipFile:
        return None


def _decrypt_ooxml(data: bytes, password: Optional[str]) -> bytes:
    if data[:4] == b"PK\x03\x04" or not password:
        return data
    from fmtkit import ooxml_encrypt
    return ooxml_encrypt.decrypt_ooxml(data, password)


def docx_chars(data: bytes) -> int:
    """word/document.xml 正文 <w:t> 文字的非空白字符数。"""
    z = _zip(data)
    if z is None:
        return -1
    xml = z.read("word/document.xml").decode("utf-8")
    text = "".join(unescape(m) for m in re.findall(r"<w:t(?:\s[^>]*)?>([^<]*)</w:t>", xml))
    return len(re.sub(r"\s+", "", text))


def xlsx_main_rows(data: bytes) -> int:
    """第一张工作表（工作簿中的第一个 sheet）的行数。"""
    z = _zip(data)
    if z is None:
        return -1
    wb = z.read("xl/workbook.xml").decode("utf-8")
    rels = z.read("xl/_rels/workbook.xml.rels").decode("utf-8")
    m = re.search(r"<sheet\b[^>]*r:id=\"([^\"]+)\"", wb)
    target = None
    if m:
        t = re.search(r"<Relationship\b[^>]*Id=\"%s\"[^>]*Target=\"([^\"]+)\"" % re.escape(m.group(1)), rels) or \
            re.search(r"<Relationship\b[^>]*Target=\"([^\"]+)\"[^>]*Id=\"%s\"" % re.escape(m.group(1)), rels)
        if t:
            target = t.group(1).lstrip("/")
            if not target.startswith("xl/"):
                target = "xl/" + target
    if target is None:
        target = "xl/worksheets/sheet1.xml"
    return len(re.findall(r"<row\b", z.read(target).decode("utf-8")))


def max_sheet_rows(data: bytes) -> int:
    z = _zip(data)
    if z is None:
        return -1
    best = 0
    for n in z.namelist():
        if n.startswith("xl/worksheets/") and n.endswith(".xml"):
            best = max(best, len(re.findall(r"<row\b", z.read(n).decode("utf-8"))))
    return best


def pptx_slides(data: bytes) -> int:
    z = _zip(data)
    if z is None:
        return -1
    return len([n for n in z.namelist() if re.fullmatch(r"ppt/slides/slide\d+\.xml", n)])


def pdf_pages(data: bytes) -> int:
    return len(re.findall(rb"/Type\s*/Page(?![a-zA-Z])", data))


def text_of(data: bytes) -> str:
    from fmtkit import extract as X
    r = X.decode_text(data)
    return r[0] if r else data.decode("utf-8", "replace")


def line_count(data: bytes) -> int:
    t = text_of(data)
    return len([ln for ln in t.splitlines() if ln.strip()])


def encoding_kind(data: bytes) -> str:
    if data[:2] in (b"\xff\xfe", b"\xfe\xff"):
        return "utf16"
    body = data[3:] if data[:3] == b"\xef\xbb\xbf" else data
    try:
        body.decode("utf-8")
        return "utf8"
    except UnicodeDecodeError:
        pass
    try:
        body.decode("gb18030")
        return "gbk"
    except UnicodeDecodeError:
        return "other"


def check(root, tags: Optional[Dict[str, set]] = None, passwords: Optional[Dict[str, str]] = None) -> dict:
    root = Path(root)
    tags = tags or {}
    passwords = passwords or {}
    man = json.loads((root / "manifest.json").read_bytes().decode("utf-8"))
    files = man["files"]
    fails: List[str] = []
    stat: Dict[str, object] = {}

    def need(key: str, val, label: str):
        stat[key] = val
        if val < MIN[key]:
            fails.append("%s：%s < %s" % (label, val, MIN[key]))

    by_fmt: Dict[str, List[dict]] = {}
    for e in files:
        by_fmt.setdefault(e["format"], []).append(e)

    def of(fmts):
        return [e for e in files if e["format"] in fmts]

    def data(e) -> bytes:
        return (root / e["path"]).read_bytes()

    need("files", len(files), "文件总数")
    # ---- Office
    docs = of(DOCX)
    need("docx", len(docs), "docx / docm")
    for e in docs:
        pw = passwords.get(e["path"])
        n = docx_chars(_decrypt_ooxml(data(e), pw)) if (pw or data(e)[:2] == b"PK") else -1
        if n < MIN["docx_chars"]:
            fails.append("%s 正文 %d 字 < %d" % (e["path"], n, MIN["docx_chars"]))
    xs = of(XLSX)
    need("xlsx", len(xs), "xlsx / xlsm")
    large = 0
    for e in xs:
        d = _decrypt_ooxml(data(e), passwords.get(e["path"]))
        n = xlsx_main_rows(d)
        if n < MIN["xlsx_rows"]:
            fails.append("%s 主表 %d 行 < %d" % (e["path"], n, MIN["xlsx_rows"]))
        if "large_table" in e["features"] and max_sheet_rows(d) >= MIN["large_rows"]:
            large += 1
    stat["xlsx_large"] = large
    if large < 1:
        fails.append("没有 ≥ 500 行且声明 large_table 的 xlsx")
    ps = of(PPTX)
    need("pptx", len(ps), "pptx / pptm")
    for e in ps:
        n = pptx_slides(_decrypt_ooxml(data(e), passwords.get(e["path"])))
        if n < MIN["pptx_slides"]:
            fails.append("%s 只有 %d 页 < %d" % (e["path"], n, MIN["pptx_slides"]))
    pdfs = of({"pdf"})
    need("pdf", len(pdfs), "pdf")
    if not any("image_only_pdf" in e["features"] for e in pdfs):
        fails.append("pdf 中没有扫描件（image_only_pdf）")
    if not any("password_required" in e["features"] for e in pdfs):
        fails.append("pdf 中没有加密件（password_required）")
    for e in pdfs:
        n = pdf_pages(data(e))
        if n < MIN["pdf_pages"]:
            fails.append("%s 只有 %d 页 < %d" % (e["path"], n, MIN["pdf_pages"]))
    # ---- 图片
    imgs = of(IMAGES)
    need("images", len(imgs), "图片")
    kinds = {}
    for e in imgs:
        for t in sorted(tags.get(e["path"], ())):
            if t.startswith("image:"):
                kinds[t[6:]] = kinds.get(t[6:], 0) + 1
    stat["image_kinds"] = kinds
    for k in ("terminal", "chat", "table", "scan"):
        if not kinds.get(k):
            fails.append("缺少 %s 类截图" % k)
    # ---- 文本类
    need("configs", len(of(CONFIGS)), "结构化配置")
    logs = of(LOGS)
    need("logs", len(logs), "日志")
    for e in logs:
        n = line_count(data(e))
        if n < MIN["log_lines"]:
            fails.append("%s 只有 %d 行 < %d" % (e["path"], n, MIN["log_lines"]))
    code = of(CODE)
    need("code", len(code), "源代码与脚本")
    need("code_langs", len({LANG_OF.get(e["format"], e["format"]) for e in code}), "源代码语言种数")
    for e in code:
        n = line_count(data(e))
        if n < MIN["code_lines"]:
            fails.append("%s 只有 %d 行 < %d" % (e["path"], n, MIN["code_lines"]))
    # ---- 邮件
    mails = of(MAIL)
    need("mail", len(mails), "邮件")
    if not any("attachment" in e["features"] for e in mails):
        fails.append("邮件中没有带附件的")
    if not any(e["format"] == "eml" and b"message/rfc822" in data(e) for e in mails):
        fails.append("邮件中没有转发嵌套（message/rfc822）")
    if not any((e["format"] == "eml" and b"text/html" in data(e)) or "mail:html" in tags.get(e["path"], ())
               for e in mails):
        fails.append("邮件中没有 HTML 正文")
    # ---- 压缩包
    arcs = of(ARCHIVES)
    need("archives", len(arcs), "压缩包")
    for label, ok in (("嵌套", any("nested_archive" in e["features"] for e in arcs)),
                      ("GBK 文件名", any("gbk_filename" in e["features"] for e in arcs)),
                      ("加密", any("password_required" in e["features"] for e in arcs)),
                      ("7z", any(e["format"] == "7z" for e in arcs)),
                      ("rar", any(e["format"] == "rar" for e in arcs))):
        if not ok:
            fails.append("压缩包缺少 %s" % label)
    nd = of(NETDEV)
    need("netdev", len(nd), "网络设备配置")
    need("netdev_vendors", len({t for e in nd for t in tags.get(e["path"], ()) if t.startswith("vendor:")}),
         "网络设备厂商风格")
    need("opsconn", len(of(OPSCONN)), "运维连接配置")
    need("keys", len(of(KEYS)), "密钥与证书")
    need("devtools", len(of(DEVTOOLS)), "开发工具导出")
    need("remote", len(of(REMOTE)), "远程工具会话")
    # ---- 埋设值、风险、特征
    planted = [p for e in files for p in e["planted"]]
    need("planted", len(planted), "埋设值")
    from fmtkit.conventions import ENTITY_TYPES, RISKS, FEATURES
    ent = {t: 0 for t in ENTITY_TYPES}
    for p in planted:
        ent[p["type"]] = ent.get(p["type"], 0) + 1
    stat["entities"] = ent
    for t in ENTITY_TYPES:
        if ent.get(t, 0) < MIN["per_entity"]:
            fails.append("实体 %s 只有 %d 个 < %d" % (t, ent.get(t, 0), MIN["per_entity"]))
    rk = {r: sum(1 for e in files if r in e["risks"]) for r in RISKS}
    stat["risks"] = rk
    for r in RISKS:
        if rk[r] < MIN["per_risk"]:
            fails.append("风险 %s 只有 %d 个文件 < %d" % (r, rk[r], MIN["per_risk"]))
    ft = {f: sum(1 for e in files if f in e["features"]) for f in FEATURES}
    stat["features"] = ft
    for f in FEATURES:
        if ft[f] < 1:
            fails.append("特征 %s 没有文件" % f)
    # ---- 口令复用：credential 值出现在 ≥ 3 种格式
    fmts_of: Dict[str, set] = {}
    for e in files:
        for p in e["planted"]:
            fmts_of.setdefault(p["value"], set()).add(e["format"])
    creds = sorted({p["value"] for p in planted if p["type"] == "credential"})
    groups = {v: sorted(fmts_of[v]) for v in creds if len(fmts_of[v]) >= MIN["reuse_formats"]}
    stat["reuse"] = groups
    need("reuse_groups", len(groups), "跨 ≥ 3 种格式复用的口令组数")
    # ---- 编码
    enc = {"gbk": [], "utf16": [], "crlf": []}
    for e in files:
        if e["format"] not in TEXTISH:
            continue
        d = data(e)
        k = encoding_kind(d)
        if k in ("gbk", "utf16"):
            enc[k].append(e["path"])
        if b"\r\n" in d or b"\r\x00\n\x00" in d or b"\x00\r\x00\n" in d:
            enc["crlf"].append(e["path"])
    stat["encodings"] = {k: len(v) for k, v in enc.items()}
    need("gbk", len(enc["gbk"]), "GBK / GB18030 文件")
    need("utf16", len(enc["utf16"]), "UTF-16 文件")
    need("crlf", len(enc["crlf"]), "CRLF 换行文件")
    # ---- 体积
    total = 0
    for p in sorted(root.rglob("*")):
        if p.is_file():
            sz = p.stat().st_size
            total += sz
            if sz > MAX_FILE:
                fails.append("%s 体积 %d > 2 MB" % (p.relative_to(root).as_posix(), sz))
    stat["total_bytes"] = total
    if total > MAX_DIR:
        fails.append("目录合计 %d > 15 MB" % total)
    # ---- 附录 B 覆盖（validate 也查，这里提前报）
    from fmtkit import appendix_b as AB
    have = {e["format"] for e in files}
    enc_files = any("password_required" in e["features"] for e in files)
    miss = []
    for it in AB.supported_items():
        if it.key == "encrypted":
            if not enc_files:
                miss.append(it.key)
        elif not (set(it.formats) & have):
            miss.append(it.key)
    stat["appendix_b_missing"] = miss
    if miss:
        fails.append("附录 B 未覆盖：%s" % ", ".join(miss))
    stat["by_format"] = {k: len(v) for k, v in sorted(by_fmt.items())}
    return {"stat": stat, "failures": fails}


def render(res: dict) -> str:
    s = res["stat"]
    keys = ["files", "docx", "xlsx", "xlsx_large", "pptx", "pdf", "images", "configs", "logs", "code", "code_langs",
            "mail", "archives", "netdev", "netdev_vendors", "opsconn", "keys", "devtools", "remote", "planted",
            "reuse_groups", "gbk", "utf16", "crlf", "total_bytes"]
    out = ["数量下限检查（testdata/generators/README.md 第 2 节）："]
    out.append("  " + "，".join("%s=%s" % (k, s.get(k)) for k in keys if k in s))
    if "image_kinds" in s:
        out.append("  截图种类：%s" % s["image_kinds"])
    if s.get("reuse"):
        out.append("  口令复用组：" + "；".join("%s→%s" % (k, "/".join(v)) for k, v in sorted(s["reuse"].items())))
    return "\n".join(out)
