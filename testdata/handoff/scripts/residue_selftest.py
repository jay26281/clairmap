"""residue_scan.py 的自测：用 fmtkit 的默认参数（不传任何时间）生成各种格式，确认扫描器对每种机制都能报出 exact_default=True；
再用传了业务时间的同类文件确认不误报；另有本地午夜（datetime(2024,5,20)，UTC 前一天 16:00）、fake_pem、--fingerprints、
白名单与退出码、7z 外部回退、观察值口径等专项用例。

运行（在解压后的根目录；务必加 -I）：
    交接包布局：  python -I scripts/residue_selftest.py [--tools <fmtkit 所在目录>] [--out <临时目录>] [-v]
    本仓库布局：  python -I testdata/handoff/scripts/residue_selftest.py
需要与 residue_scan.py 放在同一目录；fmtkit 与扫描器用同一种方式查找（从本脚本所在目录往上找
<目录>/testdata/tools 或 <目录>/tools 里含 fmtkit/__init__.py 的那个）。
只写 --out 指定的目录（默认系统临时目录下的 residue_selftest/），不改仓库、不碰语料。
退出码：0 = 全部通过；1 = 有用例不符；2 = 找不到 fmtkit。"""
import argparse
import base64
import contextlib
import datetime as dt
import io
import json
import pathlib
import random
import shutil
import struct
import sys
import tempfile
import zlib

sys.dont_write_bytecode = True          # 只读：不在脚本目录与 fmtkit 目录写 __pycache__（必须在导入 residue_scan 与 fmtkit 之前）
HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import residue_scan as RS  # noqa: E402  与本脚本同目录

ap = argparse.ArgumentParser()
ap.add_argument("--tools", default=None, help="fmtkit 所在目录（含 fmtkit/__init__.py）；默认与扫描器一样从本脚本所在目录往上找")
ap.add_argument("--out", default=str(pathlib.Path(tempfile.gettempdir()) / "residue_selftest"))
ap.add_argument("-v", "--verbose", action="store_true", help="打印每次扫描的完整输出")
a = ap.parse_args()
tools = pathlib.Path(a.tools).resolve() if a.tools else RS.find_tools(HERE)
if tools is None or not (tools / "fmtkit" / "__init__.py").is_file():
    print("找不到 fmtkit：已从脚本所在目录 %s 起逐级向上查找 <目录>/testdata/tools 与 <目录>/tools（需含 fmtkit/__init__.py），都没有。\n"
          "请用 --tools 指向含 fmtkit/ 的目录，或把本脚本放在 <包根>/scripts/ 下。" % HERE, file=sys.stderr)
    sys.exit(2)
sys.path.insert(0, str(tools))
from fmtkit import archive, crypto, images, kdbx, mail, msg, opsfmt, other, pdf, pki, worddoc, xls  # noqa: E402
from fmtkit.ooxml import docx, pptx, xlsx  # noqa: E402

PW = "Selftest#1"
BASE = pathlib.Path(a.out)
if BASE.exists():
    shutil.rmtree(BASE, ignore_errors=True)
BASE.mkdir(parents=True, exist_ok=True)
BIZ = dt.datetime(2026, 3, 18, 10, 15, 0)             # 业务时间（不应命中）
MIDNIGHT = dt.datetime(2024, 5, 20)                   # 本地午夜：同一天但不是默认值；写成 UTC 是 2024-05-19 16:00:00Z
bad = 0
ncase = 0


def fail(msg_):
    global bad
    bad += 1
    print("FAIL " + msg_)


def run_scan(root, *extra, jobs="1"):
    """进程内运行扫描器，返回 (退出码, 输出文本, JSON 文档)。"""
    js = pathlib.Path(root).parent / (pathlib.Path(root).name + ".json")
    buf, err = io.StringIO(), io.StringIO()
    with contextlib.redirect_stdout(buf), contextlib.redirect_stderr(err):
        rc = RS.main([str(root), "--tools", str(tools), "--jobs", jobs, "--json", str(js)] + list(extra))
    if a.verbose:
        print(buf.getvalue())
    return rc, buf.getvalue(), json.loads(js.read_text(encoding="utf-8"))


class Corpus:
    """一个临时的单行业语料目录：put() 写文件并登记 manifest。"""

    def __init__(self, name, industry="selftest"):
        self.root = BASE / name / industry
        self.root.mkdir(parents=True, exist_ok=True)
        self.industry = industry
        self.files = []
        self.expect = {}       # 相对路径 -> 应命中且 exact（或 legit）的机制
        self.nonexact = {}     # 相对路径 -> 应命中、且没有任何 exact 的机制（同一天的其他时刻）
        self.absent = {}       # 相对路径 -> 不应出现的机制

    def put(self, rel, data, mechs=(), no=(), nonexact=(), planted=None):
        d = data.data if hasattr(data, "data") else data
        d = d.encode("utf-8") if isinstance(d, str) else d
        p = self.root / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_bytes(d)
        self.files.append({"path": rel, "format": rel.rsplit(".", 1)[-1], "planted": planted or []})
        self.expect[rel], self.absent[rel], self.nonexact[rel] = set(mechs), set(no), set(nonexact)

    def scan(self, *extra):
        (self.root / "manifest.json").write_text(json.dumps({"industry": self.industry, "files": self.files}, ensure_ascii=False),
                                                 encoding="utf-8")
        return run_scan(self.root, *extra)

    def check(self, doc):
        """逐文件核对 expect / nonexact / absent；返回按文件分组的命中。"""
        global ncase
        got = {}
        for h in doc["hits"]:
            got.setdefault(h["file"].split("!")[0], {}).setdefault(h["mechanism"], []).append(h)
        for rel in self.expect:
            g = got.get(rel, {})
            for m in sorted(self.expect[rel]):
                ncase += 1
                hs = g.get(m)
                if not (bool(hs) and any(h["exact_default"] or h["legit"] for h in hs)):
                    fail("应命中 %-18s %s（实际机制 %s）" % (m, rel, sorted(g)))
            for m in sorted(self.nonexact[rel]):
                ncase += 1
                hs = g.get(m)
                if not hs:
                    fail("应报同一天（非 exact）%-14s %s（实际机制 %s）" % (m, rel, sorted(g)))
                elif any(h["exact_default"] for h in hs):
                    fail("应是同一天的非 exact，却被判成 exact：%-14s %s" % (m, rel))
            for m in sorted(self.absent[rel]):
                ncase += 1
                if m in g:
                    fail("不应命中 %-14s %s" % (m, rel))
        return got


def png_with_time(png, when=(2024, 5, 20, 1, 30, 0)):
    # 在 IDAT 前插入 tIME 与 tEXt(Creation Time)
    def chunk(t, b):
        return struct.pack(">I", len(b)) + t + b + struct.pack(">I", zlib.crc32(t + b) & 0xFFFFFFFF)
    i = png.index(b"IDAT") - 4
    return png[:i] + chunk(b"tIME", struct.pack(">HBBBBB", *when)) + \
        chunk(b"tEXt", b"Creation Time\x002024-05-20T09:30:00") + png[i:]


def tiff_with_dt(s=b"2024:05:20 09:30:00\x00"):
    e = "<"
    # 头 8 字节 + IFD0（1 项：DateTime 306 ASCII 20 字节，值放在 IFD 之后）
    ifd = struct.pack(e + "H", 1) + struct.pack(e + "HHII", 306, 2, len(s), 8 + 2 + 12 + 4) + struct.pack(e + "I", 0)
    return b"II*\x00" + struct.pack(e + "I", 8) + ifd + s


def jpeg_with_exif(jpg):
    app1 = b"Exif\x00\x00" + tiff_with_dt()
    seg = b"\xff\xe1" + struct.pack(">H", len(app1) + 2) + app1
    return jpg[:2] + seg + jpg[2:]


def webp_with_exif(webp):
    ex = b"Exif\x00\x00" + tiff_with_dt()
    chunk = b"EXIF" + struct.pack("<I", len(ex)) + ex + (b"\x00" if len(ex) & 1 else b"")
    body = webp[8:] + chunk
    return b"RIFF" + struct.pack("<I", len(body)) + body


# ======================================================================================
# 一、主语料：默认参数 -> 应命中；业务时间 -> 不应命中
# ======================================================================================
M = Corpus("main")
rng = random.Random(7)
# ---- 容器
M.put("c/default.zip", archive.zip_archive([archive.entry("a.txt", "hello")]), {"zip_member_mtime"})
M.put("c/biz.zip", archive.zip_archive([archive.entry("a.txt", "hello")], dt=BIZ), (), {"zip_member_mtime"})
M.put("c/default.tgz", archive.tar_gz([archive.entry("a.txt", "hello")]), {"gzip_mtime", "tar_mtime"})
M.put("c/biz.tgz", archive.tar_gz([archive.entry("a.txt", "hello")], dt=BIZ), (), {"gzip_mtime", "tar_mtime"})
M.put("c/default.txt.gz", archive.gzip_file("hello", filename="a.txt"), {"gzip_mtime"})
M.put("c/default.7z", archive.seven_zip_py([archive.entry("a.txt", "hello")]), {"7z_time"})
M.put("c/bsd.7z", archive.seven_zip([archive.entry("a.txt", "hello")]), {"7z_time"})
M.put("c/biz.7z", archive.seven_zip_py([archive.entry("a.txt", "hello")], dt=BIZ), (), {"7z_time"})
M.put("c/default.rar", archive.rar_store([archive.entry("a.txt", "hello")]), {"rar_mtime"})
M.put("c/biz.rar", archive.rar_store([archive.entry("a.txt", "hello")], dt=BIZ), (), {"rar_mtime"})
M.put("c/nested.zip", archive.nested_zip([archive.entry("in.txt", "x")], depth=2), {"zip_member_mtime"})
# ---- PDF
M.put("p/default.pdf", pdf.make_pdf(pages=[["hello"]], title="t"), {"pdf_info"})
M.put("p/biz.pdf", pdf.make_pdf(pages=[["hello"]], title="t", created=BIZ), (), {"pdf_info"})
M.put("p/enc.pdf", pdf.make_pdf(pages=[["hello"]], title="t", user_password=PW), {"pdf_info"})
# ---- Office
M.put("o/default.docx", docx.make_docx(blocks=["hi", {"ins": "x"}, {"del": "y"}], title="t", author="a"),
      {"zip_member_mtime", "ooxml_core", "docx_revision"})
M.put("o/biz.docx", docx.make_docx(blocks=["hi", {"ins": "x", "dt": BIZ}], title="t", author="a", dt=BIZ), (),
      {"zip_member_mtime", "ooxml_core"})
M.put("o/default.xlsx", xlsx.make_xlsx([{"name": "s", "rows": [["a", 1]]}]), {"zip_member_mtime", "ooxml_core"})
M.put("o/default.pptx", pptx.make_pptx([{"title": "t", "body": ["x"]}]), {"zip_member_mtime", "ooxml_core"})
M.put("o/default.doc", worddoc.word_doc(paragraphs=["hello"]), {"cfb_summary", "word_dop"})
M.put("o/biz.doc", worddoc.word_doc(paragraphs=["hello"], dt=BIZ), (), {"cfb_summary", "word_dop"})
M.put("o/default.xls", xls.xls_workbook(sheets=[{"name": "s", "rows": [["a"]]}]), {"cfb_summary"})
M.put("o/default.msg", msg.msg_file(subject="s", body="b", sender_name="A", sender_email="a@example.com",
                                    to=["b@example.com"]), {"msg_prop"})
M.put("o/biz.msg", msg.msg_file(subject="s", body="b", sender_name="A", sender_email="a@example.com",
                                to=["b@example.com"], dt=BIZ), (), {"msg_prop"})
M.put("o/default.odt", other.make_odt(["p1"]), {"zip_member_mtime", "odf_meta"})
M.put("o/default.ofd", other.make_ofd(paragraphs=["x"]), {"zip_member_mtime", "ofd_date"})
M.put("o/default.vsdx", other.make_vsdx(nodes=[{"id": "a", "label": "x"}], edges=[]), {"zip_member_mtime", "ooxml_core"})
M.put("o/default.drawio", other.make_drawio(nodes=[{"id": "a", "label": "x"}]), {"drawio_modified"})
M.put("o/default.rtf", other.make_rtf(["p1"], title="t"), {"rtf_creatim"})
M.put("o/default.sqlite", other.make_sqlite({"t": {"columns": [("a", "TEXT")], "rows": [("x",)]}}), {"text"})
M.put("o/default.har", opsfmt.write_har(entries=[{"url": "https://a.example.com/x"}]), {"har_started"})
M.put("o/default.eml", mail.eml(subject="s", sender="a@example.com", to=["b@example.com"], text="hi"), {"mime_date_header"})
M.put("o/biz.eml", mail.eml(subject="s", sender="a@example.com", to=["b@example.com"], text="hi", dt=BIZ), (), {"mime_date_header"})
# ---- 证书、密钥库（默认时间）
b = crypto.tls_bundle(random.Random(1), password=PW)
M.put("k/ca.pem", b["ca_crt"], {"x509_time"}, {"fake_pem"})
M.put("k/ca.der", b["ca_der"], {"x509_time"})
M.put("k/server.der", b["server_der"], {"x509_time"})
M.put("k/trust.jks", b["jks"], {"jks_entry", "x509_time"})
M.put("k/leaf.p12", b["p12"], {"x509_time"})
M.put("k/vault.kdbx", kdbx.kdbx(password=PW, entries=[{"title": "a", "username": "u", "password": "p"}], rng=random.Random(1), rounds=6000),
      {"kdbx_time"})
M.put("k/cred.txt", "口令 %s" % PW, (), (), planted=[{"type": "credential", "value": PW, "where": "k/vault.kdbx k/leaf.p12 p/enc.pdf"}])
# 真实的私钥 PEM（RSA / PKCS#8 / 加密 PKCS#8）：是合法 DER，不能报 fake_pem
M.put("k/server_rsa.key", b["server_key"], (), {"fake_pem"})
M.put("k/server_pkcs8.key", b["server_key_pkcs8"], (), {"fake_pem"})
M.put("k/server_enc.key", b["server_key_encrypted"], (), {"fake_pem"})
# ---- 本地午夜：datetime(2024,5,20) 写成 UTC 是 2024-05-19 16:00:00Z，必须按瞬间判成"同一天、非 exact"
ca_mid = crypto.ca_certificate(random.Random(2), bits=1024, not_before=MIDNIGHT)
M.put("k/ca_midnight.crt", ca_mid, (), (), nonexact={"x509_time"})
ca_mid_der = crypto.ca_certificate(random.Random(2), bits=1024, not_before=MIDNIGHT, encoding="der", ext="cer")
M.put("k/ca_midnight.cer", ca_mid_der, (), (), nonexact={"x509_time"})
ca_biz = crypto.ca_certificate(random.Random(3), bits=1024, not_before=BIZ)
M.put("k/ca_biz.crt", ca_biz, (), {"x509_time", "fake_pem"})
M.put("k/midnight.jks", pki.jks_keystore(trusted=[("biz-ca", ca_biz)], dt=MIDNIGHT, rng=random.Random(4)), (),
      {"x509_time"}, nonexact={"jks_entry"})
M.put("k/biz.jks", pki.jks_keystore(trusted=[("biz-ca", ca_biz)], dt=BIZ, rng=random.Random(4)), (), {"jks_entry", "x509_time"})
# ---- p12：终端证书在加密的 SafeContents 里、CA 证书（明文）是业务时间：只有用 manifest 里的口令解开才看得到默认时间
ca_pb = pki.ca_certificate(random.Random(8), bits=1024, not_before=BIZ)
srv_pb = pki.server_certificate(ca_pb, random.Random(9), bits=1024)                   # 不传 not_before = 默认值
M.put("k/enc_leaf.p12", pki.pkcs12(key=srv_pb.meta["key"], cert=srv_pb, ca_certs=[ca_pb], password=PW, cert_encryption="leaf",
                                   rng=random.Random(10)), {"x509_time"})
M.put("k/enc_leaf_nopw.p12", pki.pkcs12(key=srv_pb.meta["key"], cert=srv_pb, ca_certs=[ca_pb], password="NotInManifest#9",
                                        cert_encryption="leaf", rng=random.Random(10)), (), {"x509_time"})   # 口令不在 manifest：读不出，不应命中
# ---- fake_pem：write_ovpn 的 ca/cert/key 缺省 = 随机字节的 PEM 外形
M.put("v/default.ovpn", opsfmt.write_ovpn(remote="vpn.example.com"), {"fake_pem"})
b2 = crypto.tls_bundle(random.Random(5), bits=1024, password=PW, not_before=BIZ)
M.put("v/real.ovpn", opsfmt.write_ovpn(remote="vpn.example.com", ca=b2["ca_crt"].data.decode(), cert=b2["server_crt"].data.decode(),
                                       key=b2["server_key_pkcs8"].data.decode()), (), {"fake_pem", "x509_time"})
M.put("v/in_zip.zip", archive.zip_archive([archive.entry("a.ovpn", opsfmt.write_ovpn(remote="vpn.example.com").data)], dt=BIZ),
      {"fake_pem"}, {"zip_member_mtime"})
fake_body = "\n".join(base64.b64encode(bytes([0x84]) + rng.randbytes(300)).decode()[i:i + 64] for i in range(0, 404, 64))
M.put("v/embedded.json", json.dumps({"key": "-----BEGIN PRIVATE KEY-----\n%s\n-----END PRIVATE KEY-----\n" % fake_body}), {"fake_pem"})
M.put("v/legacy_enc.pem", "-----BEGIN RSA PRIVATE KEY-----\nProc-Type: 4,ENCRYPTED\nDEK-Info: AES-128-CBC,00112233445566778899AABBCCDDEEFF\n\n%s\n"
      "-----END RSA PRIVATE KEY-----\n" % fake_body, (), {"fake_pem"})                 # RFC 1421 头：跳过
M.put("v/openssh.txt", "-----BEGIN OPENSSH PRIVATE KEY-----\n%s\n-----END OPENSSH PRIVATE KEY-----\n" % fake_body, (), {"fake_pem"})
M.put("v/static.txt", opsfmt.openvpn_static_key(random.Random(6)), (), {"fake_pem"})   # OpenVPN Static key V1：跳过
# ---- 图片：fmtkit 编码器不写时间；这里手工注入，验证解析器本身
png = images.small_png("t")
jpg = images.small_jpeg("t")
M.put("i/clean.png", png, (), {"png_time", "image_exif", "image_text"})
M.put("i/time.png", png_with_time(png), {"png_time", "image_text"})
M.put("i/time_midnight.png", png_with_time(png, (2024, 5, 19, 16, 0, 0)), (), {"image_exif"}, nonexact={"png_time"})   # tIME 是 UTC 瞬间
M.put("i/exif.jpg", jpeg_with_exif(jpg), {"image_exif"})
M.put("i/time.tif", tiff_with_dt(), {"image_exif"})
try:
    webp = images.render_text(["x"], fmt="webp", backend="python").data
except Exception:  # noqa: BLE001
    webp = None
if webp:
    M.put("i/exif.webp", webp_with_exif(webp), {"image_exif"})
try:
    gifb = images.render_text(["x"], fmt="gif", backend="python").data
    i = 13 + (3 * (1 << ((gifb[10] & 7) + 1)) if gifb[10] & 0x80 else 0)
    cm = b"2024-05-20 09:30:00"
    M.put("i/comment.gif", gifb[:i] + b"\x21\xfe" + bytes([len(cm)]) + cm + b"\x00" + gifb[i:], {"image_text"})
except Exception as e:  # noqa: BLE001
    print("跳过 GIF 注释用例：", e)
# ---- 文本残留与"UTC 写法的北京时间午夜"
M.put("t/ppt_footer.txt", "页脚 2024/5/20 与 20240520 以及 Mon, 20 May 2024 09:30:00 +0800 与 lcbnk 与 1716168600000", {"text"})
M.put("t/legit.bat", "echo %date:~0,4%%date:~5,2%%date:~8,2%", (), (), nonexact={"text"})     # 没有白名单条目时照常报告（pct2）
M.put("t/utc_prev.txt", "导出时间 2024-05-19T16:00:00Z；Sun, 19 May 2024 16:00:00 +0000", (), (), nonexact={"text"})
M.put("t/utc_prev_ok.txt", "业务时间 2024-05-19T10:00:00Z 与 Sun, 19 May 2024 10:00:00 +0000", (), {"text"})   # 19 日 16 点之前不是同一天
M.put("x/attr.xml", '<doc created="2024-05-19T16:00:00Z" mtime="Sun, 19 May 2024 16:30:00 +0000"/>', (), (), nonexact={"text"})
M.put("x/biz.xml", '<doc created="2026-03-18T10:15:00Z" mtime="Wed, 18 Mar 2026 10:15:00 +0000"/>', (), {"xml_attr", "text"})

rc, out, doc = M.scan("--quiet")
M.check(doc)
if rc != 1:
    fail("主语料应有非白名单命中，退出码应为 1，实际 %s" % rc)
ncase += 1

# ======================================================================================
# 二、--fingerprints：工具包指纹只报告，不影响退出码
# ======================================================================================
F = Corpus("fp")
F.put("p/biz.pdf", pdf.make_pdf(pages=[["hello"]], title="t", created=BIZ))
F.put("o/biz.odt", other.make_odt(["p1"], created=BIZ, modified=BIZ))
F.put("o/biz.ofd", other.make_ofd(paragraphs=["x"], created=BIZ, modified=BIZ))
F.put("o/biz.drawio", other.make_drawio(nodes=[{"id": "a", "label": "x"}], dt=BIZ))
F.put("o/biz.msg", msg.msg_file(subject="s", body="b", sender_name="A", sender_email="a@example.com", to=["b@example.com"], dt=BIZ))
F.put("o/biz.eml", mail.eml(subject="s", sender="a@example.com", to=["b@example.com"], text="hi", dt=BIZ,
                            message_id="<fmtkit.abc123@example.com>"))
F.put("p/enc_biz.pdf", pdf.make_pdf(pages=[["hello"]], title="t", created=BIZ, user_password=PW))
F.put("k/cred.txt", "口令 %s" % PW, planted=[{"type": "credential", "value": PW, "where": "p/enc_biz.pdf"}])
rc0, out0, doc0 = F.scan("--quiet")
ncase += 1
if rc0 != 0 or doc0["hits"]:
    fail("业务时间的指纹语料不应有命中，退出码应为 0（实际 %s，命中 %s）" % (rc0, [(h["file"], h["mechanism"]) for h in doc0["hits"]]))
if "fingerprints" in doc0:
    ncase += 1
    fail("不加 --fingerprints 时 JSON 里不应有 fingerprints")
rc1, out1, doc1 = F.scan("--quiet", "--fingerprints")
kinds = {}
for f in doc1.get("fingerprints", []):
    kinds.setdefault(f["kind"], set()).add(f["file"].split("!")[0])
for rel, ks in (("p/biz.pdf", {"pdf_producer", "pdf_creator"}), ("p/enc_biz.pdf", {"pdf_producer", "pdf_creator"}),
                ("o/biz.odt", {"odf_generator"}), ("o/biz.ofd", {"ofd_creator"}),
                ("o/biz.drawio", {"drawio_host", "drawio_agent"}), ("o/biz.msg", {"message_id"}), ("o/biz.eml", {"message_id"})):
    for k in ks:
        ncase += 1
        if rel not in kinds.get(k, set()):
            fail("--fingerprints 应列出 %s 的 %s（实际 %s）" % (rel, k, {kk: sorted(v) for kk, v in kinds.items()}))
ncase += 1
if rc1 != 0 or doc1["hits"]:
    fail("--fingerprints 不应改变命中与退出码（退出码 %s，命中 %d 条）" % (rc1, len(doc1["hits"])))
ncase += 1
if "fingerprint_summary" not in doc1:
    fail("--fingerprints 的 JSON 应有 fingerprint_summary")
# 刻意的测试标记不算指纹：sqlite 的 test_sample_marker、pptx 的 fmtkit-marker 形状
G = Corpus("fp_marker")
G.put("o/marker.sqlite", other.make_sqlite({"t": {"columns": [("a", "TEXT")], "rows": [("x",)]}}))
G.put("o/marker.pptx", pptx.make_pptx([{"title": "t", "body": ["x"]}], dt=BIZ))
_, _, docg = G.scan("--quiet", "--fingerprints")
ncase += 1
if docg.get("fingerprints"):
    fail("sqlite 的 test_sample_marker 与 pptx 的 fmtkit-marker 是刻意的测试标记，不应列为指纹：%s" % docg["fingerprints"])

# scan_xml_part 的日期粗筛：UTC 写法的北京时间午夜（ISO 与 RFC 2822 两种）不能在分类之前被滤掉
cu = RS.Collector("selftest", "u.xml")
RS.scan_xml_part(cu, "u.xml", '<doc created="2024-05-19T16:00:00Z" mtime="Sun, 19 May 2024 16:30:00 +0000" ok="Sun, 19 May 2024 10:00:00 +0000"/>',
                 "u.xml")
ncase += 1
if sorted((p[2], p[4]) for p in cu.pending) != [("created", False), ("mtime", False)]:
    fail("scan_xml_part 应把两个 UTC 前一天 16 点之后的值都当成同一天（非 exact），实际 %s" % [(p[2], p[4]) for p in cu.pending])

# ======================================================================================
# 三、白名单：narrow 匹配 + 退出码语义（1 = 还有非白名单命中；0 = 只有白名单命中）
# ======================================================================================
WL = ("selftest", RS._p("t/wl.bat"), "text", "pct2", RS._BAT_CTX, "自测白名单：bat 取日期片段")
W1 = Corpus("wl_only")
W1.put("t/wl.bat", "echo %date:~0,4%%date:~5,2%%date:~8,2%")
W2 = Corpus("wl_new")
W2.put("t/wl.bat", "echo %date:~0,4%%date:~5,2%%date:~8,2%\r\necho 完成率 88%% 已核对\r\n")       # 同一文件里的新残留（88%%）
W3 = Corpus("wl_other_file")
W3.put("t/other.bat", "echo %date:~0,4%%date:~5,2%%date:~8,2%")                                      # 路径不同，不能沾白名单的光
RS.WHITELIST.append(WL)
try:
    rcw1, _, docw1 = W1.scan("--quiet", "--show-legit")
    rcw2, _, docw2 = W2.scan("--quiet", "--show-legit")
    rcw3, _, docw3 = W3.scan("--quiet")
finally:
    RS.WHITELIST.remove(WL)
for nm, cond in (("只有白名单命中应退出 0", rcw1 == 0 and docw1["hits"] and all(h["legit"] and "自测白名单" in h["note"] for h in docw1["hits"])),
                 ("同一文件的新残留仍应报告并退出 1",
                  rcw2 == 1 and any(not h["legit"] and "88%%" in h["value"] for h in docw2["hits"])
                  and any(h["legit"] for h in docw2["hits"])),
                 ("白名单只认登记的文件路径", rcw3 == 1 and all(not h["legit"] for h in docw3["hits"]))):
    ncase += 1
    if not cond:
        fail("白名单语义：" + nm)

# 退出码 2 = 参数或环境问题：目录不存在、一个可扫描的文件都没有，都不能被当成"干净"（退出码 0）或"有残留"（退出码 1）
for nm, argv_ in (("目录不存在", [str(BASE / "没有这个目录"), "--tools", str(tools)]),
                  ("--files 没有匹配项", [str(W1.root), "--tools", str(tools), "--files", "没有这个文件"])):
    ncase += 1
    with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
        rc_ = RS.main(argv_)
    if rc_ != 2:
        fail("退出码语义：%s 应返回 2，实际 %s" % (nm, rc_))

# ======================================================================================
# 四、观察值口径：正文里长得像日期的文字不计入 docx_revision，只计 w:date
# ======================================================================================
O = Corpus("obs")
O.put("o/body.docx", docx.make_docx(blocks=["2026-09-15", "2026-09-16", {"ins": "x", "dt": BIZ}], title="t", author="a", dt=BIZ))
_, _, doco = O.scan("--quiet")
import zipfile  # noqa: E402
n_attr = zipfile.ZipFile(O.root / "o/body.docx").read("word/document.xml").decode("utf-8").count("w:date=")
n_rev = sum(sum(v.values()) for v in doco["observed"].get("docx_revision", {}).values())
n_txt = sum(sum(v.values()) for v in doco["observed"].get("text", {}).values())
ncase += 1
if n_rev != n_attr or n_attr < 1:
    fail("docx_revision 观察值应只数 w:date 属性（%d 个；正文里的两个日期不算），实际 %d" % (n_attr, n_rev))
ncase += 1
if n_txt < 2:
    fail("正文里的日期应记在 text 观察值下，实际 %d" % n_txt)

# ======================================================================================
# 五、7z 外部回退：7-Zip 按本机时区打印，不能当 +08:00 墙上时间
# ======================================================================================
exe7 = RS._find_7z_exe()
if exe7:
    # 5.1 换算函数：本机不是 +08:00 时，"2024-05-20 09:30:00" 不是 exact；是 +08:00 时才是
    naive = dt.datetime(2024, 5, 20, 9, 30, 0)
    off = naive.astimezone().utcoffset()
    day_, ex_, man_, _n = RS._classify_7z_local("2024-05-20 09:30:00")
    ncase += 1
    if (not man_) and ex_ != (off == dt.timedelta(hours=8)):
        fail("_classify_7z_local：本机偏移 %s 时 09:30:00 的 exact 判断不对（%s）" % (off, ex_))
    # 5.2 把默认 7z 与业务 7z 交给外部 7z.exe 读（强制 _7z_times 失败）
    X7 = Corpus("x7z")
    X7.put("c/default.7z", archive.seven_zip_py([archive.entry("a.txt", "hello")]), {"7z_time"})
    X7.put("c/midnight.7z", archive.seven_zip_py([archive.entry("a.txt", "hello")], dt=MIDNIGHT), (), (), nonexact={"7z_time"})
    X7.put("c/biz.7z", archive.seven_zip_py([archive.entry("a.txt", "hello")], dt=BIZ), (), {"7z_time"})
    real_times = RS._7z_times

    def boom(data, password):
        raise ValueError("selftest：强制走外部 7z")
    RS._7z_times = boom
    try:
        _, _, doc7 = X7.scan("--quiet")
    finally:
        RS._7z_times = real_times
    X7.check(doc7)
else:
    print("跳过 7z 外部回退用例：没有可用的 7-Zip 命令行（7z / 7za / 7zz）")

# ======================================================================================
# 六、fmtkit 查找：交接包布局与本仓库布局
# ======================================================================================
T = BASE / "layout"
for sub, tool_rel in (("bundle/scripts", "bundle/testdata/tools"), ("repo/testdata/handoff/scripts", "repo/testdata/tools"),
                      ("flat/scripts", "flat/tools")):
    (T / sub).mkdir(parents=True, exist_ok=True)
    (T / tool_rel / "fmtkit").mkdir(parents=True, exist_ok=True)
    (T / tool_rel / "fmtkit" / "__init__.py").write_text("", encoding="utf-8")
    ncase += 1
    if RS.find_tools(T / sub) != (T / tool_rel).resolve():
        fail("find_tools(%s) 应找到 %s，实际 %s" % (sub, tool_rel, RS.find_tools(T / sub)))

print("\n自测 %s：%d 个检查项，%d 处不符" % ("通过" if not bad else "失败", ncase, bad))
print("没有任何命中的主语料文件：", [r for r in M.expect if not any(h["file"].split("!")[0] == r for h in doc["hits"])])
sys.exit(1 if bad else 0)
