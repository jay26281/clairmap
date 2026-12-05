"""生成后自检：按实际文件与 manifest 统计 README 第 2 节下限与第 3 节篇幅要求，并输出报告用的分布。"""
from __future__ import annotations

from collections import Counter, defaultdict
from pathlib import Path

from fmtkit.conventions import ENTITY_TYPES, FEATURES, RISKS

SRC = {"java", "py", "js", "ts", "go", "c", "cpp", "h", "cs", "php", "rb", "rs", "kt", "vue", "jsx", "tsx", "sql", "sh",
       "ps1", "bat", "cmd", "vbs"}
TEXTISH = SRC | {"txt", "log", "md", "rst", "adoc", "noext", "csv", "tsv", "json", "yaml", "toml", "xml", "ini", "cfg",
                 "conf", "properties", "env", "rdp", "ovpn", "wireguard", "ssh_config", "tnsnames", "odbc_ini", "netdev",
                 "xsh", "securecrt", "mobaxterm", "finalshell", "ncx", "reg", "html", "known_hosts", "authorized_keys",
                 "ssh_pub", "har", "postman", "openapi", "ipynb", "tf", "tfvars", "tfstate", "drawio"}
GROUPS = [("docx/docm", {"docx", "docm"}), ("xlsx/xlsm", {"xlsx", "xlsm"}), ("pptx/pptm", {"pptx", "pptm"}),
          ("pdf", {"pdf"}), ("图片", {"png", "jpg", "bmp", "gif", "tif", "webp"}),
          ("结构化配置", {"json", "yaml", "toml", "xml", "ini", "cfg", "properties", "env", "conf", "plist"}),
          ("日志", {"log"}), ("源代码与脚本", SRC), ("邮件", {"eml", "msg"}),
          ("压缩包", {"zip", "7z", "rar", "tar", "gz", "tgz", "bz2", "xz"}), ("网络设备配置", {"netdev"}),
          ("运维连接配置", {"rdp", "ovpn", "wireguard", "ssh_config", "tnsnames", "odbc_ini"}),
          ("密钥与证书", {"key_pem", "key_openssh", "ppk", "crt", "cer", "pem", "der", "p12", "pfx", "jks", "known_hosts",
                     "authorized_keys", "ssh_pub"}),
          ("开发工具导出", {"har", "postman", "openapi", "ipynb", "tf", "tfvars", "tfstate"}),
          ("远程工具会话", {"xsh", "securecrt", "mobaxterm", "finalshell", "ncx"})]
MINS = {"docx/docm": 6, "xlsx/xlsm": 6, "pptx/pptm": 3, "pdf": 5, "图片": 10, "结构化配置": 12, "日志": 5,
        "源代码与脚本": 10, "邮件": 6, "压缩包": 8, "网络设备配置": 4, "运维连接配置": 6, "密钥与证书": 8,
        "开发工具导出": 5, "远程工具会话": 5}


def _enc(data: bytes) -> str:
    if data[:2] in (b"\xff\xfe", b"\xfe\xff"):
        return "utf16"
    try:
        data.decode("utf-8")
        return "utf8"
    except UnicodeDecodeError:
        pass
    try:
        data.decode("gb18030")
        return "gbk"
    except UnicodeDecodeError:
        return "?"


def check(man: dict, root: Path, stats: dict) -> dict:
    files = man["files"]
    out, probs = [], []
    fmt = Counter(e["format"] for e in files)
    total = sum((root / e["path"]).stat().st_size for e in files)
    out.append("文件 %d 个，合计 %.1f KB" % (len(files), total / 1024))
    if len(files) < 120:
        probs.append("文件数 %d < 120" % len(files))
    if total > 15 * 1024 * 1024:
        probs.append("目录合计超过 15 MB")
    for e in files:
        if (root / e["path"]).stat().st_size > 2 * 1024 * 1024:
            probs.append("%s 超过 2 MB" % e["path"])
    out.append("按格式：" + "、".join("%s %d" % kv for kv in sorted(fmt.items(), key=lambda kv: (-kv[1], kv[0]))))
    for name, codes in GROUPS:
        n = sum(v for k, v in fmt.items() if k in codes)
        out.append("  %s：%d（下限 %d）" % (name, n, MINS[name]))
        if n < MINS[name]:
            probs.append("%s 只有 %d 个" % (name, n))
    langs = {f for f in fmt if f in SRC}
    out.append("  源代码语言 %d 种：%s" % (len(langs), " ".join(sorted(langs))))
    # ---- 埋设值
    types = Counter(p["type"] for e in files for p in e["planted"])
    np_ = sum(types.values())
    out.append("埋设值 %d 个：" % np_ + "、".join("%s %d" % (t, types.get(t, 0)) for t in ENTITY_TYPES))
    if np_ < 500:
        probs.append("埋设值 %d < 500" % np_)
    for t in ENTITY_TYPES:
        if types.get(t, 0) < 3:
            probs.append("实体类型 %s 只有 %d 个" % (t, types.get(t, 0)))
    # ---- 风险与特征
    rc = Counter(r for e in files for r in e["risks"])
    out.append("风险（文件数）：" + "、".join("%s %d" % (r, rc.get(r, 0)) for r in RISKS))
    for r in RISKS:
        if rc.get(r, 0) < 4:
            probs.append("风险 %s 只有 %d 个文件" % (r, rc.get(r, 0)))
    fc = Counter(f for e in files for f in e["features"])
    out.append("特征（文件数）：" + "、".join("%s %d" % (f, fc.get(f, 0)) for f in FEATURES))
    for f in FEATURES:
        if not fc.get(f):
            probs.append("特征 %s 没有文件" % f)
    # ---- 口令复用组
    where = defaultdict(set)
    for e in files:
        for p in e["planted"]:
            where[p["value"]].add(e["path"])
    fmt_of = {e["path"]: e["format"] for e in files}
    groups = []
    for e in files:
        for p in e["planted"]:
            if p["type"] == "credential" and len(where[p["value"]]) >= 2:
                groups.append(p["value"])
    groups = list(dict.fromkeys(groups))
    good = 0
    out.append("口令复用组：")
    for v in groups:
        fs = sorted({fmt_of[x] for x in where[v]})
        if len(fs) >= 3:
            good += 1
        out.append("  %s：%d 个文件，格式 %s" % (v, len(where[v]), "/".join(fs)))
    if good < 3:
        probs.append("出现在 ≥3 种格式的口令复用组只有 %d 组" % good)
    # ---- 编码
    enc = Counter()
    for e in files:
        if e["format"] not in TEXTISH:
            continue
        data = (root / e["path"]).read_bytes()
        enc[_enc(data)] += 1
        if b"\r\n" in data:
            enc["crlf"] += 1
    out.append("编码：GBK/GB18030 %d、UTF-16 %d、CRLF %d" % (enc["gbk"], enc["utf16"], enc["crlf"]))
    if enc["gbk"] < 3 or enc["utf16"] < 2 or enc["crlf"] < 3:
        probs.append("编码样本不足 %s" % dict(enc))
    # ---- 篇幅
    def need(e, key, n, what):
        v = stats.get(e["path"], {}).get(key)
        if v is None:
            probs.append("%s 没有统计 %s" % (e["path"], key))
        elif v < n:
            probs.append("%s %s %d < %d" % (e["path"], what, v, n))
        return v
    lens = []
    for e in files:
        f = e["format"]
        data = (root / e["path"]).read_bytes()
        if f in ("docx", "docm"):
            lens.append("%s 正文 %s 字" % (e["path"].rsplit("/", 1)[-1], need(e, "body_chars", 1500, "正文字数")))
        elif f in ("xlsx", "xlsm"):
            need(e, "rows", 30, "主表行数")
        elif f in ("pptx", "pptm"):
            need(e, "slides", 6, "幻灯片数")
        elif f == "pdf":
            need(e, "pages", 2, "页数")
        elif f == "log":
            n = data.count(b"\n")
            if n < 200:
                probs.append("%s 只有 %d 行" % (e["path"], n))
        elif f in SRC:
            n = data.replace(b"\r\n", b"\n").count(b"\n")
            if n < 80:
                probs.append("%s 只有 %d 行" % (e["path"], n))
    out.append("docx 篇幅：" + "；".join(lens))
    out.append("自检：%s" % ("通过" if not probs else "未通过（%d 项）" % len(probs)))
    out.extend("  - " + p for p in probs)
    return {"ok": not probs, "text": "\n".join(out)}
