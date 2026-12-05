"""mail 模块独立验证：python3 -m fmtkit._selftest.mail_check [输出目录]

检查项：
  * 确定性：同一种子两次生成逐字节一致
  * eml：email 标准库 policy.default 解析无缺陷；头部解码（主题 / 发件人 / 收件人 / Cc / Bcc / Reply-To / Date / Message-ID）；
    全部 CRLF、头部纯 ASCII、行长 ≤ 998；multipart 结构；纯文本与 HTML 正文；附件文件名（RFC 2231 / RFC 2047）与内容；
    HTML 中 cid: 引用都有对应 Content-ID；message/rfc822 附件可解析
  * mht / mhtml：multipart/related; type="text/html"、MIME-Version；HTML 中引用的资源（按根部件 Content-Location 解析）都存在
  * html：外链都指向保留域名
  * 埋设值都出现在独立解析得到的文本里
  * （可选）LibreOffice 把 html / mht 转 pdf，pdftotext 抽出中文
"""
from __future__ import annotations

import email
import html.parser
import os
import random
import re
import shutil
import subprocess
import sys
import urllib.parse
from email import policy
from pathlib import Path

from ..common import TEST_MARKER
from .. import mail
from . import mail as st

OUT = Path(sys.argv[1] if len(sys.argv) > 1 else
           "/tmp/claude-0/-home-user/9d41a253-5120-552e-883a-71dc305eb2e7/scratchpad/mail")
FAIL = []


def check(cond, msg):
    print(("  ok   " if cond else "  FAIL ") + msg)
    if not cond:
        FAIL.append(msg)


class Refs(html.parser.HTMLParser):
    def __init__(self):
        super().__init__()
        self.refs = []

    def handle_starttag(self, tag, attrs):
        for k, v in attrs:
            if k in ("src", "href") and v and not (tag == "a"):
                self.refs.append(v)


def raw_checks(name, data):
    check(b"\n" not in data.replace(b"\r\n", b""), "%s 全部换行为 CRLF（无裸 LF）" % name)
    check(b"\r" not in data.replace(b"\r\n", b""), "%s 无裸 CR" % name)
    hdr = data.split(b"\r\n\r\n", 1)[0]
    check(all(b < 0x80 for b in hdr), "%s 顶层头部纯 ASCII" % name)
    check(max(len(l) for l in data.split(b"\r\n")) <= 998, "%s 行长 ≤ 998" % name)
    hl = [l for l in data.split(b"\r\n") if b"=?" in l]
    check(all(len(l) <= 76 for l in hl), "%s 含编码词的头部行 ≤ 76 字符（RFC 2047 §2）" % name)
    if name.endswith(".eml"):  # Blink 的 MHTML boundary 本身就超过 78 字符（与 Chrome 一致），只对 eml 检查
        check(max(len(l) for l in data.split(b"\r\n\r\n", 1)[0].split(b"\r\n")) <= 78, "%s 顶层头部行 ≤ 78" % name)
    check(all(b < 0x80 for b in data), "%s 全文 7bit ASCII" % name)


def all_defects(msg):
    d = list(msg.defects)
    for p in msg.walk():
        d += list(p.defects)
    return d


def check_eml(name, art, kw):
    print("[eml] " + name)
    data = art.data
    raw_checks(name, data)
    m = email.message_from_bytes(data, policy=policy.default)
    check(not all_defects(m), "policy.default 解析无缺陷 %s" % all_defects(m))
    check(str(m["Subject"]) == "【内部】VPN 账号开通通知（虚构测试）", "Subject 解码：%s" % m["Subject"])
    check(m["From"].addresses[0].display_name == "张三" and m["From"].addresses[0].addr_spec == "zhangsan@example.com",
          "From 解码：%s" % m["From"])
    check([a.display_name for a in m["To"].addresses] == ["李四"], "To 解码：%s" % m["To"])
    check(m["Cc"].addresses[0].display_name == "IT Service Desk", "Cc：%s" % m["Cc"])
    check(m["Bcc"].addresses[0].addr_spec == "audit@example.org", "Bcc：%s" % m["Bcc"])
    check(m["Reply-To"].addresses[0].addr_spec == "noreply-it@example.com", "Reply-To：%s" % m["Reply-To"])
    check(str(m["Date"]) == "Mon, 20 May 2024 09:30:00 +0800", "Date：%s" % m["Date"])
    check(re.fullmatch(r"<[0-9A-F]{16}\.[0-9A-F]{8}@example\.com>", str(m["Message-ID"])) is not None,
          "Message-ID：%s" % m["Message-ID"])
    check(len(m.get_all("Received")) == 2, "Received 头 2 条")
    check(m["X-Mailer"] == "Microsoft Outlook 16.0", "X-Mailer")
    check(m.get_content_type() == "multipart/mixed", "顶层 multipart/mixed")
    parts = list(m.iter_parts())
    rel = parts[0]
    check(rel.get_content_type() == "multipart/related" and rel.get_param("type") == "multipart/alternative",
          "related; type=multipart/alternative")
    alt = list(rel.iter_parts())[0]
    check(alt.get_content_type() == "multipart/alternative", "alternative")
    tp, hp = list(alt.iter_parts())
    check(tp.get_content_type() == "text/plain" and "Vpn#Test2024" in tp.get_content(), "纯文本正文含口令")
    check(hp.get_content_type() == "text/html" and "Vpn#Test2024" in hp.get_content(), "HTML 正文含口令")
    check(tp["Content-Transfer-Encoding"] == "quoted-printable", "正文 quoted-printable")
    # cid
    r = Refs()
    r.feed(hp.get_content())
    cids = {str(p["Content-ID"]).strip("<>") for p in rel.iter_parts() if p["Content-ID"]}
    refs = [u[4:] for u in r.refs if u.startswith("cid:")]
    check(refs and all(c in cids for c in refs), "cid 引用 %s 都有对应 Content-ID %s" % (refs, cids))
    img = [p for p in rel.iter_parts() if p["Content-ID"]][0]
    check(img.get_filename() == "澜川银行标志.png" and img.get_content()[:8] == b"\x89PNG\r\n\x1a\n",
          "内嵌图片文件名解码与 PNG 内容")
    # attachments
    atts = list(m.iter_attachments())
    names = [a.get_filename() for a in atts]
    check(names == ["运维账号清单_2024年第二季度（内部资料，请勿外传）.txt", "转发：值班手机号变更.eml"],
          "附件文件名解码 %s" % names)
    a0 = atts[0]
    check("filename*" in str(a0.get("Content-Disposition", "")) or b"filename*0*=UTF-8''" in data,
          "附件使用 RFC 2231 filename*")
    check(a0.get_param("name") == names[0], "Content-Type name=（RFC 2047）解码一致")
    check("Adm!n@2024" in a0.get_content(), "文本附件内容")
    a1 = atts[1]
    check(a1.get_content_type() == "message/rfc822", "message/rfc822 附件")
    inner = a1.get_content()
    check(str(inner["Subject"]) == "转发：值班手机号变更" and "13800138000" in inner.get_body(("plain",)).get_content(),
          "转发邮件主题与正文")
    texts = mail.parse_texts(data)
    alltext = "\n".join(texts)
    for p in kw["planted"]:
        check(p["value"] in alltext, "埋设值 %s 出现在独立解析文本中" % p["value"])
        check(any(p["value"] in t for t in art.texts), "埋设值 %s 出现在 Artifact.texts" % p["value"])
    check(TEST_MARKER in alltext, "测试标记")


def check_mht(name, art, kw):
    print("[mht] " + name)
    data = art.data
    raw_checks(name, data)
    m = email.message_from_bytes(data, policy=policy.default)
    check(not all_defects(m), "policy.default 解析无缺陷 %s" % all_defects(m))
    check(m["MIME-Version"] == "1.0", "MIME-Version: 1.0")
    check(m.get_content_type() == "multipart/related" and m.get_param("type") == "text/html",
          'multipart/related; type="text/html"')
    parts = list(m.iter_parts())
    root = parts[0]
    check(root.get_content_type() == "text/html" and root["Content-Location"], "根部件 text/html 带 Content-Location")
    base = str(root["Content-Location"])
    locs = {str(p["Content-Location"]) for p in parts[1:]}
    r = Refs()
    r.feed(root.get_content())
    resolved = [urllib.parse.urljoin(base, u) for u in r.refs]
    check(resolved and all(u in locs for u in resolved), "HTML 引用 %s 都在 Content-Location %s 中" % (resolved, locs))
    for p in parts[1:]:
        if p.get_content_type() == "image/png":
            check(p.get_content()[:4] == b"\x89PNG", "资源 %s 为 PNG" % p["Content-Location"])
    texts = "\n".join(mail.parse_texts(data))
    for p in kw["planted"]:
        check(p["value"] in texts, "埋设值 %s 出现在独立解析文本中" % p["value"])
    check(TEST_MARKER in texts, "测试标记")
    check(str(m["Subject"]) == art.texts[0], "Subject 解码：%s" % m["Subject"])


def check_html(name, art, kw):
    print("[html] " + name)
    s = art.data.decode("utf-8")
    r = Refs()
    r.feed(s)
    hosts = [urllib.parse.urlsplit(u).hostname for u in r.refs]
    check(hosts and all(h.endswith(".example.com") for h in hosts), "外链主机均为保留域名 %s" % hosts)
    check('width="1" height="1"' in s and "<script src=" in s, "含 1x1 外链图片与外链脚本")
    for p in kw["planted"]:
        check(p["value"] in s, "埋设值 %s 出现在 HTML 源中" % p["value"])
    check(TEST_MARKER in s, "测试标记")
    check(b"\r\n" in art.data and b"\n" not in art.data.replace(b"\r\n", b""), "CRLF 换行")


def libreoffice(files):
    soffice = shutil.which("soffice")
    if not soffice or not shutil.which("pdftotext"):
        print("[lo] 跳过：没有 soffice / pdftotext")
        return
    od = OUT / "lo_pdf"
    od.mkdir(parents=True, exist_ok=True)
    for f in files:
        cmd = [soffice, "-env:UserInstallation=file:///tmp/lo_mail", "--headless", "--convert-to", "pdf",
               "--outdir", str(od), str(f)]
        try:
            subprocess.run(cmd, capture_output=True, timeout=180)
        except subprocess.TimeoutExpired:
            print("[lo] %s 超时" % f.name)
            continue
        pdf = od / (f.stem + ".pdf")
        if not pdf.exists():
            print("[lo] %s 未能转换为 pdf（LibreOffice 不支持该格式时属正常）" % f.name)
            continue
        txt = subprocess.run(["pdftotext", "-enc", "UTF-8", str(pdf), "-"], capture_output=True).stdout.decode()
        first = " / ".join(l.strip() for l in txt.splitlines() if l.strip())[:160]
        if txt.lstrip().startswith("From:"):
            print("[lo] %s -> pdf：LibreOffice 把它当纯文本导入（LibreOffice 不渲染 MHT，仅供参考）：%s" % (f.name, first))
            continue
        print("[lo] %s -> pdf 成功，pdftotext：%s" % (f.name, first))
        check(TEST_MARKER in txt, "LibreOffice 渲染 %s 后可抽取测试标记" % f.name)


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    s1 = st.build(random.Random(42))
    s2 = st.build(random.Random(42))
    for rel in s1:
        check(s1[rel][0].data == s2[rel][0].data, "确定性：%s 两次生成一致" % rel)
    s3 = st.build(random.Random(7))
    check(s3["mail/vpn_notice.eml"][0].data == s1["mail/vpn_notice.eml"][0].data, "eml 不依赖 rng")
    paths = []
    for rel, (art, kw) in s1.items():
        p = OUT / rel
        art.save(p)
        paths.append(p)
        if kw["format"] == "eml":
            check_eml(rel, art, kw)
        elif kw["format"] in ("mht", "mhtml"):
            check_mht(rel, art, kw)
        else:
            check_html(rel, art, kw)
    # 额外：GBK 字符集与 8bit / base64、自定义 boundary
    a = mail.eml(subject="测试 GBK 编码主题", sender="赵六 <zhaoliu@example.com>", to="x@example.com",
                 text="正文", html="<p>正文</p>", charset="gbk", body_encoding="base64",
                 boundaries={"alternative": "==fixed-boundary-001=="})
    m = email.message_from_bytes(a.data, policy=policy.default)
    check(str(m["Subject"]) == "测试 GBK 编码主题" and b"=?GBK?B?" in a.data, "GBK 编码词主题")
    check(m.get_boundary() == "==fixed-boundary-001==", "调用方指定 boundary")
    check(m.get_body(("plain",)).get_content().startswith("正文"), "GBK base64 正文")
    try:
        mail.html_page(title="x", tracking_pixel="https://canary.realcompany.cn/t.gif")
        check(False, "非保留域名外链应被拒绝")
    except ValueError:
        check(True, "非保留域名外链被拒绝")
    # file(1)
    if shutil.which("file"):
        for p in paths:
            out = subprocess.run(["file", "-b", str(p)], capture_output=True, text=True).stdout.strip()
            print("[file] %s: %s" % (p.name, out))
    libreoffice([p for p in paths if p.suffix in (".html", ".mht", ".mhtml")])
    print("\n结果：%s（%d 项失败）" % ("全部通过" if not FAIL else "有失败", len(FAIL)))
    sys.exit(1 if FAIL else 0)


if __name__ == "__main__":
    main()
