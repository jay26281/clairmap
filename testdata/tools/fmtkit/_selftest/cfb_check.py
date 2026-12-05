"""cfb 模块独立验证脚本：python3 -m fmtkit._selftest.cfb_check [输出目录]

验证内容：
  1. CFB：独立读取器逐字节比对（>4096 普通流、<4096 迷你流、空流、大量目录项、DIFAT>109 的大文件），
     红黑树/排序/扇区占用校验，CLSID 与时间戳，`file` 识别；确定性（两次一致）。
  2. msg：read_msg 按 MS-OXMSG 解析主题、正文、收件人、附件；`file` 识别。
  3. xls / et：read_xls 独立解析（含 SST CONTINUE 拆分、BOUNDSHEET 偏移、INDEX/DBCELL）；
     LibreOffice 转 csv / pdf（pdftotext 看中文）/ xlsx（检查隐藏表 state）。
  4. vba：read_vba_project 解压 dir 与模块流；xlsm / docm / pptm 交给 LibreOffice（UNO）加载，读取导入的宏模块源码。
  5. 加密 docx：decrypt_ooxml 解密比对、错口令拒绝；LibreOffice（UNO）用口令打开并导出文本。
  6. 用协调者的独立抽取器 fmtkit.extract 交叉验证 planted 值。
  7. 自测样本确定性：两次 run 字节一致。
需要 LibreOffice / pdftotext / file 的步骤缺工具时跳过并提示。
"""
from __future__ import annotations

import datetime as _dt
import hashlib
import io
import os
import random
import shutil
import struct
import subprocess
import sys
import tempfile
import textwrap
import zipfile
from pathlib import Path

from .. import cfb as C
from .. import msg as M
from .. import vba as V
from .. import xls as X
from .. import ooxml_encrypt as E

OK = []
FAIL = []


def check(cond, what):
    (OK if cond else FAIL).append(what)
    print(("  [OK]   " if cond else "  [FAIL] ") + what)
    return cond


def check_ft(ft, cond, what):
    """libmagic `file` 的识别结果；本机没有 file 命令（如 Windows）时 ft 为空，跳过而不算失败。"""
    if not ft:
        print("  [SKIP] " + what.split("：")[0] + "（本机没有 file 命令）")
        return True
    return check(cond, what)


def sh(cmd, timeout=180, cwd=None):
    try:
        p = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout, cwd=cwd)
        return p.returncode, p.stdout + p.stderr
    except (OSError, subprocess.TimeoutExpired) as e:
        return -1, str(e)


def file_cmd(path):
    if not shutil.which("file"):
        return ""
    return sh(["file", "-b", str(path)])[1].strip()


LO_PROFILE = "-env:UserInstallation=file:///tmp/lo_cfb"


def soffice_convert(path: Path, fmt: str, outdir: Path):
    if not shutil.which("soffice"):
        return None
    rc, out = sh(["soffice", "--headless", LO_PROFILE, "--convert-to", fmt, "--outdir", str(outdir), str(path)])
    target = outdir / (path.stem + "." + fmt.split(":")[0])
    return target if target.exists() else None


# ---------------------------------------------------------------------------
UNO_SCRIPT = textwrap.dedent(r'''
import sys, time, subprocess, json, uno
from com.sun.star.beans import PropertyValue
def pv(n, v):
    p = PropertyValue(); p.Name = n; p.Value = v; return p
jobs = json.loads(sys.argv[1])
proc = subprocess.Popen(["soffice", "--headless", "--invisible", "-env:UserInstallation=file:///tmp/lo_cfb_uno",
                         "--accept=pipe,name=fmtkitcfb;urp;"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
local = uno.getComponentContext()
res = local.ServiceManager.createInstanceWithContext("com.sun.star.bridge.UnoUrlResolver", local)
ctx = None
for i in range(120):
    try:
        ctx = res.resolve("uno:pipe,name=fmtkitcfb;urp;StarOffice.ComponentContext"); break
    except Exception:
        time.sleep(0.5)
desk = ctx.ServiceManager.createInstanceWithContext("com.sun.star.frame.Desktop", ctx)
results = []
for job in jobs:
    r = {"src": job["src"]}
    try:
        args = [pv("Hidden", True)]
        if job.get("password") is not None:
            args.append(pv("Password", job["password"]))
        doc = desk.loadComponentFromURL(uno.systemPathToFileUrl(job["src"]), "_blank", 0, tuple(args))
        r["loaded"] = doc is not None
        if doc is not None:
            if job.get("macros"):
                mods = {}
                try:
                    libs = doc.BasicLibraries
                    for ln in libs.getElementNames():
                        lib = libs.getByName(ln)
                        for mn in lib.getElementNames():
                            mods[ln + "." + mn] = lib.getByName(mn)
                except Exception as e:
                    r["macro_error"] = str(e)
                r["modules"] = mods
            if job.get("out"):
                doc.storeToURL(uno.systemPathToFileUrl(job["out"]), (pv("FilterName", job["filter"]),))
            doc.close(True)
    except Exception as e:
        r["loaded"] = False
        r["error"] = type(e).__name__ + ": " + str(e)[:200]
    results.append(r)
try:
    desk.terminate()
except Exception:
    pass
try:
    proc.wait(timeout=60)
except Exception:
    proc.kill()
print("@@RESULT@@" + json.dumps(results, ensure_ascii=False))
''')


def uno_jobs(jobs, workdir: Path):
    try:
        import uno  # noqa: F401
    except ImportError:
        return None
    import json
    script = workdir / "_uno_cfb.py"
    script.write_text(UNO_SCRIPT, encoding="utf-8")
    rc, out = sh([sys.executable, str(script), json.dumps(jobs)], timeout=600)
    for line in out.splitlines():
        if line.startswith("@@RESULT@@"):
            return json.loads(line[len("@@RESULT@@"):])
    print(out[-2000:])
    return None


# ---------------------------------------------------------------------------
def test_cfb(out: Path):
    print("== CFB 容器 ==")
    r = random.Random(7)
    w = C.CfbWriter(root_clsid="{12345678-1234-5678-9ABC-DEF012345678}", dt=_dt.datetime(2024, 1, 2, 3, 4, 5))
    w.add_storage("StorageA", clsid="{00020906-0000-0000-C000-000000000046}",
                  created=_dt.datetime(2023, 3, 4, 5, 6, 7), modified=_dt.datetime(2023, 4, 5, 6, 7, 8))
    expect = {}
    sizes = [0, 1, 63, 64, 65, 511, 512, 513, 4095, 4096, 4097, 8192, 20000, 100000]
    for i, sz in enumerate(sizes):
        d = bytes(r.getrandbits(8) for _ in range(sz))
        p = "StorageA/stream_%02d_%d" % (i, sz)
        w.add_stream(p, d)
        expect[p] = d
    # 大量目录项 + 名称排序规则（长度优先、大写比较）+ 中文名 + 控制字符名
    names = ["a", "B", "ab", "AC", "Zz", "abc", "数据", "\x05SummaryInformation", "x" * 31, "Y" * 30,
             "ÄÖÜ", "äöü2", "__substg1.0_0037001F"]
    for n in names:
        d = n.encode("utf-16-le") * 3
        w.add_stream("Names/" + n, d)
        expect["Names/" + n] = d
    for i in range(700):
        p = "Many/S%03d/item%04d" % (i % 37, i)
        d = ("TEST SAMPLE - FICTIONAL DATA item %d " % i).encode() * (i % 9)
        w.add_stream(p, d)
        expect[p] = d
    w.add_storage("Empty/Nested/Deeper")
    data = w.to_bytes()
    data2 = None
    path = out / "cfb_roundtrip.bin"
    path.write_bytes(data)
    rd = C.CfbReader(data, strict=True)
    got = set(rd.list_streams())
    check(got == set(expect), "独立读取器列出全部 %d 个流（含 %d 个目录项）" % (len(expect), len(rd.entries)))
    bad = [p for p, d in expect.items() if rd.open(p) != d]
    check(not bad, "全部流逐字节一致（含 0/63/4095/4096/4097/100000 字节等边界）")
    check(rd.exists("Empty/Nested/Deeper") and rd.entry("Empty/Nested/Deeper").is_storage, "空存储保留")
    e = rd.entry("StorageA")
    check(C.clsid_str(e.clsid) == "{00020906-0000-0000-C000-000000000046}", "存储 CLSID 读回一致")
    from ..common import filetime
    check(e.ctime == filetime(_dt.datetime(2023, 3, 4, 5, 6, 7)) and e.mtime == filetime(_dt.datetime(2023, 4, 5, 6, 7, 8)),
          "存储创建/修改时间读回一致")
    check(C.clsid_str(rd.root.clsid) == "{12345678-1234-5678-9ABC-DEF012345678}" and rd.root.ctime == 0
          and rd.root.mtime == filetime(_dt.datetime(2024, 1, 2, 3, 4, 5)), "Root CLSID / 时间（创建时间为 0）")
    check(all(x.ctime == 0 and x.mtime == 0 for _, x in rd.walk() if x.is_stream), "流的时间戳均为 0")
    check(not rd.warnings, "严格模式无告警（红黑树不变量、排序、扇区占用、FREESECT）")
    reds = sum(1 for x in rd.entries if x.type and x.color == 0)
    check(reds > 0, "红黑树含红节点（%d 个），黑高一致" % reds)
    check((rd.major, rd.minor, rd.ssize, rd.msize, rd.cutoff) == (3, 0x3E, 512, 64, 4096), "头：v3 / 0x3E / 512 / 64 / 4096")
    check(w.to_bytes() == data, "确定性：同一写入器两次输出一致")
    ft = file_cmd(path)
    check_ft(ft, "Composite Document File V2" in ft or "CDFV2" in ft, "file 识别：%s" % ft[:80])

    # 名称规则拒绝
    try:
        w.add_stream("Names/A", b"dup")
        check(False, "重名（不区分大小写）应被拒绝")
    except C.CfbError:
        check(True, "重名（不区分大小写）被拒绝")
    try:
        C.CfbWriter().add_stream("x" * 32, b"")
        check(False, "32 字符名称应被拒绝")
    except C.CfbError:
        check(True, "超过 31 字符的名称被拒绝")

    # DIFAT > 109
    print("== 大文件（DIFAT 扇区链） ==")
    big = hashlib.sha256(b"seed").digest() * (8 * 1024 * 1024 // 32 + 7)
    wb = C.CfbWriter()
    wb.add_stream("Big", big)
    wb.add_stream("small", b"tiny TEST SAMPLE - FICTIONAL DATA")
    bd = wb.to_bytes()
    rb = C.CfbReader(bd)
    check(rb.n_fat > 109 and rb.n_difat >= 1, "FAT 扇区 %d 个 > 109，DIFAT 扇区 %d 个" % (rb.n_fat, rb.n_difat))
    check(rb.open("Big") == big and rb.open("small") == b"tiny TEST SAMPLE - FICTIONAL DATA", "8 MB 流与迷你流读回一致")
    bp = out / "cfb_big_difat.bin"
    bp.write_bytes(bd)
    ft = file_cmd(bp)
    check_ft(ft, "Composite Document File V2" in ft or "CDFV2" in ft, "file 识别大文件：%s" % ft[:60])
    bp.unlink()

    # 用协调者独立 CFB 解析器交叉验证
    try:
        from .. import extract as X2
        c2 = X2.CFB(data)
        same = all(c2.streams.get(p) == d for p, d in expect.items())
        check(same, "fmtkit.extract.CFB（另一独立实现）读回全部流一致")
        c3 = X2.CFB(bd)
        check(c3.streams.get("Big") == big, "fmtkit.extract.CFB 读回 DIFAT 大文件一致")
    except Exception as ex:  # pragma: no cover
        check(False, "fmtkit.extract.CFB 交叉验证异常：%r" % ex)


def test_msg(out: Path):
    print("== MSG ==")
    att = ("附件内容 口令 Fake@2024 " * 300).encode("utf-8")  # >4096，走普通扇区
    a = M.msg_file(subject="季度报表 TEST SAMPLE - FICTIONAL DATA", body="正文第一行\r\n第二行：联系电话 13800000000",
                   sender_name="张三", sender_email="zhangsan@example.com",
                   to=[("李四", "lisi@example.com"), ("Bob", "bob@example.net")], cc=["王五 <wangwu@example.org>"],
                   bcc=[("审计", "audit@example.com")],
                   attachments=[("报表.txt", att), ("a.csv", b"k,v\r\nTEST SAMPLE - FICTIONAL DATA,1\r\n")],
                   html_body="<p>HTML 正文</p>")
    p = out / "check.msg"
    p.write_bytes(a.data)
    m = M.read_msg(a.data)
    check(m["subject"] == "季度报表 TEST SAMPLE - FICTIONAL DATA" and m["message_class"] == "IPM.Note", "主题 / 消息类读回")
    check("13800000000" in m["body"], "正文读回")
    check(m["sender_name"] == "张三" and m["sender_email"] == "zhangsan@example.com", "发件人读回")
    check([(x["name"], x["email"], x["type"]) for x in m["recipients"]] ==
          [("李四", "lisi@example.com", 1), ("Bob", "bob@example.net", 1), ("王五", "wangwu@example.org", 2),
           ("审计", "audit@example.com", 3)], "收件人（To/Cc/Bcc、RecipientType）读回")
    check(m["display_to"] == "李四; Bob", "DisplayTo 汇总")
    check(m["attachments"][0]["long_filename"] == "报表.txt" and m["attachments"][0]["data"] == att
          and m["attachments"][0]["method"] == 1 and m["attachments"][1]["filename"] == "a.csv",
          "附件文件名 / 8.3 名 / 数据 / AttachMethod=1 读回")
    check(m["next_recipient_id"] == 4 and m["next_attachment_id"] == 2, "顶层头 NextRecipientID / NextAttachmentID")
    check(C.clsid_str(m["root_clsid"]) == M.CLSID_MAIL_MESSAGE, "根 CLSID = {00020D0B-...}")
    check(m["nameid_streams"] == ["__substg1.0_00020102", "__substg1.0_00030102", "__substg1.0_00040102"],
          "__nameid_version1.0 三个必需流存在")
    check(m["html"] == "<p>HTML 正文</p>".encode("utf-8"), "PidTagHtml 读回")
    check(m["submit_time"] == m["delivery_time"] != 0, "PT_SYSTIME 时间属性")
    ft = file_cmd(p)
    check_ft(ft, "Outlook" in ft or "CDFV2" in ft, "file 识别：%s" % ft[:60])
    b2 = M.msg_file(subject="季度报表 TEST SAMPLE - FICTIONAL DATA", body="正文第一行\r\n第二行：联系电话 13800000000",
                    sender_name="张三", sender_email="zhangsan@example.com",
                    to=[("李四", "lisi@example.com"), ("Bob", "bob@example.net")], cc=["王五 <wangwu@example.org>"],
                    bcc=[("审计", "audit@example.com")],
                    attachments=[("报表.txt", att), ("a.csv", b"k,v\r\nTEST SAMPLE - FICTIONAL DATA,1\r\n")],
                    html_body="<p>HTML 正文</p>")
    check(b2.data == a.data, "确定性：两次生成一致")


def _sst_workbook():
    """制造跨 CONTINUE 的字符串：大量长字符串（8 位与 UTF-16 混合）。"""
    rows = []
    for i in range(400):
        if i % 2:
            s = ("中文长字符串%04d-" % i) * 23 + "尾"
        else:
            s = ("latin string %04d " % i) * 17 + "end"
        rows.append([s, i, i * 1.5])
    return rows


def test_xls(out: Path):
    print("== XLS / ET ==")
    rows = _sst_workbook()
    sheets = [{"name": "长字符串", "rows": rows, "bold_header": False},
              {"name": "隐藏表", "state": "hidden", "rows": [["口令", "Hidden@Pass1"]]},
              {"name": "深度隐藏", "state": "veryHidden", "rows": [["令牌", "VeryHidden-Token-01"]]},
              {"name": "合并与日期", "rows": [["标题合并"], ["日期", _dt.date(2024, 2, 29), _dt.datetime(2024, 5, 20, 9, 30)],
                                           ["布尔", True, False], ["大数", 12345678901, -0.125]],
               "merges": [(0, 0, 0, 3)], "hidden_rows": [3], "hidden_cols": [3]}]
    a = X.xls_workbook(sheets=sheets, title="SST 拆分测试", author="测试员", company="澜川商业银行股份有限公司", add_marker=True)
    p = out / "check.xls"
    p.write_bytes(a.data)
    info = X.read_xls(a.data)
    print("   ", info["checks"])
    cells = info["sheets"][0]["cells"]
    check(all(cells[(i, 0)] == rows[i][0] for i in range(len(rows))), "独立读取器还原全部跨 CONTINUE 的 SST 字符串")
    check(int(info["checks"][0].split("CONTINUE=")[1]) >= 3, "SST 产生多个 CONTINUE 记录")
    check([(s["name"], s["state"]) for s in info["sheets"]] ==
          [("长字符串", "visible"), ("隐藏表", "hidden"), ("深度隐藏", "veryHidden"), ("合并与日期", "visible")],
          "BOUNDSHEET hsState：visible / hidden / veryHidden")
    s4 = info["sheets"][3]
    check(s4["merges"] == [(0, 0, 0, 3)] and s4["hidden_rows"] == [3] and s4["hidden_cols"] == [3], "合并单元格 / 隐藏行列")
    check(s4["cells"][(2, 1)] is True and s4["cells"][(3, 1)] == 12345678901 and s4["cells"][(3, 2)] == -0.125,
          "BOOLERR / NUMBER / RK 读回")
    summ = info["summary"]
    si = summ.get(C.FMTID_SUMMARY, {})
    dsi = summ.get(C.FMTID_DOCSUMMARY, {})
    check(si.get(2) == "SST 拆分测试" and si.get(4) == "测试员" and dsi.get(15) == "澜川商业银行股份有限公司",
          "SummaryInformation 标题/作者 + DocumentSummaryInformation 公司")
    check(X.xls_workbook(sheets=sheets, title="SST 拆分测试", author="测试员", company="澜川商业银行股份有限公司").data == a.data,
          "确定性：两次生成一致")
    ft = file_cmd(p)
    check_ft(ft, "Composite Document File V2" in ft, "file 识别：%s" % ft[:70])

    et = X.et_workbook(sheets=[{"name": "WPS表", "rows": [["姓名", "电话"], ["测试人", "13900000009"]]},
                                {"name": "隐藏", "state": "hidden", "rows": [["x", "y"]]}], author="李四")
    pe = out / "check.et"
    pe.write_bytes(et.data)
    check(X.read_xls(et.data)["sheets"][0]["cells"][(1, 1)] == "13900000009", "et 独立读回")

    if not shutil.which("soffice"):
        print("  [SKIP] 无 LibreOffice")
        return
    lo = out / "lo"
    lo.mkdir(exist_ok=True)
    csv = soffice_convert(p, "csv", lo)
    if check(csv is not None, "LibreOffice 转 csv 成功"):
        txt = csv.read_text("utf-8", "replace")
        check(rows[1][0] in txt and rows[398][0] in txt, "LibreOffice 读到跨 CONTINUE 的长字符串（中文/拉丁）")
    pdf = soffice_convert(p, "pdf", lo)
    if check(pdf is not None, "LibreOffice 转 pdf 成功") and shutil.which("pdftotext"):
        rc, t = sh(["pdftotext", str(pdf), "-"])
        check("中文长字符串" in t and "标题合并" in t, "pdftotext 抽出中文（单元格文字按列宽截断属正常排版）")
    xl = soffice_convert(p, "xlsx", lo)
    if check(xl is not None, "LibreOffice 转 xlsx 成功"):
        wbx = zipfile.ZipFile(xl).read("xl/workbook.xml").decode("utf-8")
        check('name="隐藏表" sheetId="2" state="hidden"' in wbx, "xlsx 中隐藏表 state=hidden")
        check('name="深度隐藏" sheetId="3" state="hidden"' in wbx or 'name="深度隐藏" sheetId="3" state="veryHidden"' in wbx,
              "xlsx 中 veryHidden 表为隐藏（LibreOffice 把 veryHidden 映射为 hidden）")
        core = zipfile.ZipFile(xl).read("docProps/core.xml").decode("utf-8")
        check("<dc:title>SST 拆分测试</dc:title>" in core and "测试员" in core, "LibreOffice 读到 SummaryInformation 标题/作者")
    ecsv = soffice_convert(pe, "csv", lo)
    check(ecsv is not None and "13900000009" in ecsv.read_text("utf-8", "replace"), "LibreOffice 打开 .et 并转 csv")


def test_vba(out: Path):
    print("== VBA ==")
    for host, mods in (("word", ["ThisDocument", "Module1"]), ("excel", ["ThisWorkbook", "Sheet1", "Module1"]),
                       ("powerpoint", ["Module1"])):
        b = V.vba_project_bin(host=host)
        info = V.read_vba_project(b)
        check([m["name"] for m in info["modules"]] == mods, "%s：dir 解压后模块记录 %s" % (host, mods))
        src = info["modules"][-1]["source"]
        check('MsgBox "TEST SAMPLE - FICTIONAL DATA"' in src and src.startswith('Attribute VB_Name = "Module1"'),
              "%s：模块流解压还原源码" % host)
        check(info["vba_project_header"] == b"\xCC\x61\xFF\xFF\x00\x00\x00" and info["cmg"] == b"\x00" * 4
              and info["dpb"] == b"\x00" and info["gc"] == b"\xFF" and info.get("terminated"),
              "%s：_VBA_PROJECT 头、CMG/DPB/GC 解密、dir Terminator" % host)
    check(V.vba_project_bin(host="excel") == V.vba_project_bin(host="excel"), "确定性：两次一致")
    # MS-OVBA 3.2 规范示例（解压）
    spec = bytes.fromhex("012FB00023616161626364656582660070616768696A013808616B6C00306D6E6F700671027004107273747576107778797A003C")
    spec = spec[:11] + spec[12:]
    check(V.ovba_decompress(spec) == b"#aaabcdefaaaaghijaaaaaklaaamnopqaaaaaaaaaaaarstuvwxyzaaa", "解压器通过 MS-OVBA 规范示例")
    r = random.Random(1)
    okc = True
    for n in (1, 100, 4095, 4096, 4097, 12000):
        for d in (bytes(r.choice(b"ab c\r\n") for _ in range(n)), (b"Sub A()\r\nMsgBox 1\r\nEnd Sub\r\n" * 500)[:n]):
            okc &= V.ovba_decompress(V.ovba_compress(d)) == d
    check(okc, "压缩 → 独立解压往返（多块、块边界）")
    try:
        from .. import extract as X2
        b = V.vba_project_bin(host="excel")
        c2 = X2.CFB(b)
        dd = X2.ovba_decompress(c2.streams["VBA/Module1"])
        check(b'MsgBox "TEST SAMPLE - FICTIONAL DATA"' in dd, "fmtkit.extract.ovba_decompress（另一独立实现）解出模块源码")
    except Exception as ex:
        check(False, "extract 交叉验证异常 %r" % ex)

    # 宏文档交给 LibreOffice
    jobs = []
    try:
        from ..ooxml.xlsx import XlsxBuilder
        xb = XlsxBuilder()
        xb.add_sheet("Sheet1", [["宏测试", "TEST SAMPLE - FICTIONAL DATA"]])
        xm = xb.build(macro=True)
        px = out / "check_macro.xlsm"
        px.write_bytes(xm.data)
        check(xm.meta.get("vba_real") in (True, None), "xlsx 写入器使用真实 vbaProject.bin")
        jobs.append({"src": str(px), "macros": True, "out": str(out / "check_macro_lo.csv"), "filter": "Text - txt - csv (StarCalc)"})
    except Exception as ex:
        print("  [SKIP] xlsm：", ex)
    try:
        from ..ooxml.docx import DocxBuilder
        db = DocxBuilder()
        db.paragraph("宏文档测试 TEST SAMPLE - FICTIONAL DATA")
        dm = db.build(macro=True)
        pd = out / "check_macro.docm"
        pd.write_bytes(dm.data)
        jobs.append({"src": str(pd), "macros": True, "out": str(out / "check_macro_docm.txt"), "filter": "Text"})
    except Exception as ex:
        print("  [SKIP] docm：", ex)
    try:
        from ..ooxml.pptx import PptxBuilder
        pb = PptxBuilder()
        pb.slide(title="宏演示", body=["TEST SAMPLE - FICTIONAL DATA"])
        pm = pb.build(macro=True)
        pp = out / "check_macro.pptm"
        pp.write_bytes(pm.data)
        jobs.append({"src": str(pp), "macros": True})
    except Exception as ex:
        print("  [SKIP] pptm：", ex)
    if jobs and shutil.which("soffice"):
        res = uno_jobs(jobs, out)
        if res is None:
            print("  [SKIP] UNO 不可用")
        else:
            for rr in res:
                name = Path(rr["src"]).name
                mods = rr.get("modules", {})
                hit = [k for k, v in mods.items() if 'MsgBox "TEST SAMPLE - FICTIONAL DATA"' in v]
                check(rr.get("loaded"), "LibreOffice 加载 %s %s" % (name, rr.get("error", "")))
                check(bool(hit), "LibreOffice 从 %s 的 vbaProject.bin 导入宏模块 %s" % (name, hit or sorted(mods)))


def test_encrypt(out: Path):
    print("== 加密 OOXML ==")
    plain = E.minimal_docx(["加密测试正文 TEST SAMPLE - FICTIONAL DATA", "口令 Fake@2024"] * 200, title="t")
    enc = E.encrypt_ooxml(plain, "Pw@12345", rng=random.Random(3), spin_count=100000)
    p = out / "check_encrypted.docx"
    p.write_bytes(enc)
    check(E.decrypt_ooxml(enc, "Pw@12345") == plain, "独立解密器解出包与原文逐字节一致（%d 字节，%d 段）"
          % (len(plain), (len(plain) + 4095) // 4096))
    try:
        E.decrypt_ooxml(enc, "wrong")
        check(False, "错口令应被拒绝")
    except ValueError:
        check(True, "错口令被 verifier 拒绝")
    rd = C.CfbReader(enc)
    check(set(rd.list_streams()) == {"\x06DataSpaces/Version", "\x06DataSpaces/DataSpaceMap",
                                     "\x06DataSpaces/DataSpaceInfo/StrongEncryptionDataSpace",
                                     "\x06DataSpaces/TransformInfo/StrongEncryptionTransform/\x06Primary",
                                     "EncryptionInfo", "EncryptedPackage"}, "CFB 内含 DataSpaces 全部流 + EncryptionInfo + EncryptedPackage")
    check(rd.open("EncryptionInfo")[:8] == b"\x04\x00\x04\x00\x40\x00\x00\x00", "EncryptionInfo 版本 4.4 flags 0x40")
    ft = file_cmd(p)
    check_ft(ft, "Encrypted" in ft or "CDFV2" in ft, "file 识别：%s" % ft)
    check(E.encrypt_ooxml(plain, "Pw@12345", rng=random.Random(3)) == enc, "确定性：同一 rng 种子两次一致")
    try:
        from .. import extract as X2
        ex = X2.extract(enc, "check_encrypted.docx", password="Pw@12345")
        check(ex.decrypted and any("口令 Fake@2024" in t for t in ex.texts) and not any("decrypt_ooxml 解开" in n for n in getattr(ex, "notes", [])),
              "fmtkit.extract 的独立解密器（ooxml_decrypt）解开并抽出正文")
    except Exception as e:
        check(False, "extract 异常 %r" % e)
    if shutil.which("soffice"):
        res = uno_jobs([{"src": str(p), "password": "Pw@12345", "out": str(out / "check_encrypted.txt"), "filter": "Text"},
                        {"src": str(p), "password": "wrong-password"}], out)
        if res is None:
            print("  [SKIP] UNO 不可用")
        else:
            t = (out / "check_encrypted.txt").read_text("utf-8", "replace") if (out / "check_encrypted.txt").exists() else ""
            check(res[0].get("loaded") and "口令 Fake@2024" in t, "LibreOffice 用正确口令打开并导出正文")
            check(not res[1].get("loaded"), "LibreOffice 用错误口令无法打开（%s）" % res[1].get("error", "")[:60])


def test_doc(out: Path):
    try:
        from .. import worddoc as W
    except ImportError:
        print("== DOC：worddoc 模块未实现，跳过 ==")
        return
    print("== DOC ==")
    a = W.word_doc(paragraphs=["Word 97 测试文档", "第二段 电话 13600000003 TEST SAMPLE - FICTIONAL DATA", "Third paragraph ASCII"],
                   title="doc 测试", author="行政部")
    p = out / "check.doc"
    p.write_bytes(a.data)
    info = W.read_doc(a.data)
    check(info["text"].split("\r")[:3] == ["Word 97 测试文档", "第二段 电话 13600000003 TEST SAMPLE - FICTIONAL DATA", "Third paragraph ASCII"],
          "独立读取器按片段表还原正文")
    ft = file_cmd(p)
    check_ft(ft, "Composite Document File V2" in ft, "file 识别：%s" % ft[:80])
    if shutil.which("soffice"):
        lo = out / "lo"
        lo.mkdir(exist_ok=True)
        t = soffice_convert(p, "txt:Text", lo)
        txt = t.read_text("utf-8", "replace") if t else ""
        check("第二段 电话 13600000003" in txt and "Third paragraph ASCII" in txt, "LibreOffice 转 txt 读到正文")
        pdf = soffice_convert(p, "pdf", lo)
        if pdf and shutil.which("pdftotext"):
            check("Word 97 测试文档" in sh(["pdftotext", str(pdf), "-"])[1], "LibreOffice 转 pdf + pdftotext 抽出中文")
        res = uno_jobs([{"src": str(p), "out": str(out / "check_doc_props.txt"), "filter": "Text"}], out)


def test_selftest_determinism(out: Path):
    print("== 自测样本：确定性与独立抽取器核验 ==")
    from ..manifest import ManifestBuilder
    from . import cfb as S
    d1, d2 = out / "st1", out / "st2"
    mbs = {}
    for d in (d1, d2):
        if d.exists():
            shutil.rmtree(d)
        mb = ManifestBuilder(d, industry="finance-bank")
        S.run(mb, random.Random(20240520))
        mb.write()
        mbs[d] = mb
    mb, d = mbs[d1], d1           # 口令不写进 manifest，从 ManifestBuilder.passwords 取
    files = sorted(str(p.relative_to(d1)) for p in d1.rglob("*") if p.is_file())
    same = all((d1 / f).read_bytes() == (d2 / f).read_bytes() for f in files)
    check(same, "两次 run(mb, rng) 输出 %d 个文件逐字节一致" % len(files))
    import json
    man = json.loads((d1 / "manifest.json").read_text("utf-8"))
    try:
        from .. import extract as X2
    except ImportError:
        return
    for f in man["files"]:
        data = (d1 / f["path"]).read_bytes()
        ex = X2.extract(data, f["path"], password=mb.passwords.get(f["path"]) if d is d1 else None)
        corpus = X2.normalize("\n".join(ex.texts))
        miss = [pl["value"] for pl in f["planted"] if not X2.contains(corpus, pl["value"])]
        check(not miss and not ex.issues and "TEST SAMPLE - FICTIONAL DATA" in corpus,
              "extract 核验 %s（kind=%s）planted 全部命中、无结构问题、含测试标记 %s" % (f["path"], ex.kind, miss or ""))


def main(argv=None):
    argv = sys.argv[1:] if argv is None else argv
    out = Path(argv[0]) if argv else Path(tempfile.gettempdir()) / "fmtkit_cfb_check"
    out.mkdir(parents=True, exist_ok=True)
    print("输出目录：", out)
    test_cfb(out)
    test_msg(out)
    test_xls(out)
    test_vba(out)
    test_encrypt(out)
    test_doc(out)
    test_selftest_determinism(out)
    print("\n通过 %d 项，失败 %d 项" % (len(OK), len(FAIL)))
    for f in FAIL:
        print("  失败：", f)
    return 1 if FAIL else 0


if __name__ == "__main__":
    sys.exit(main())
