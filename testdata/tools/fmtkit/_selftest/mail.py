"""mail 模块自测：eml、mht、mhtml、html（蜜标）各生成一个样本。"""
from __future__ import annotations

import datetime as _dt
import random

from ..common import TEST_MARKER_LINE
from ..manifest import ManifestBuilder, planted
from .. import mail

DT = _dt.datetime(2024, 5, 20, 9, 30, 0)


def build(rng: random.Random) -> dict:
    """生成全部样本，返回 {相对路径: (Artifact, manifest 参数 dict)}。供 run() 与 mail_check 共用。"""
    out = {}

    # ---------------- eml：alternative + related(cid) + 中文附件 + 转发邮件 + Received 链
    fwd = mail.eml(
        subject="转发：值班手机号变更",
        sender="王五 <wangwu@example.net>", to="张三 <zhangsan@example.com>",
        text="各位好，本周值班手机：13800138000，请知悉。\n", dt=DT - _dt.timedelta(days=1),
        x_mailer="Foxmail 7.2.25.228")
    png = mail.placeholder_png(24, 12, (0x1F, 0x6F, 0xB2))
    att_txt = ("运维账号清单（内部）\r\n"
               "主机 10.20.1.15  账号 root  口令 Adm!n@2024\r\n"
               "主机 10.20.1.16  账号 oracle  口令 Ora#Test2024\r\n" + TEST_MARKER_LINE + "\r\n")
    html = ('<html><head><meta charset="utf-8"><title>VPN 开通通知</title></head><body>'
            '<p>李四，您好：</p><p>您的 VPN 账号 <b>lisi_vpn</b> 已开通，初始口令 <b>Vpn#Test2024</b>，'
            '首次登录后请修改。</p><p><img src="cid:logo001@example.com" alt="澜川银行 logo"></p>'
            '<p>客户端下载：<a href="https://vpn.example.com/client">https://vpn.example.com/client</a></p>'
            '</body></html>')
    text = ("李四，您好：\n您的 VPN 账号 lisi_vpn 已开通，初始口令 Vpn#Test2024，首次登录后请修改。\n"
            "客户端下载：https://vpn.example.com/client\n")
    a = mail.eml(
        subject="【内部】VPN 账号开通通知（虚构测试）",
        sender="张三 <zhangsan@example.com>",
        to=["李四 <lisi@example.com>"], cc=[("IT Service Desk", "itsd@example.com")],
        bcc="audit@example.org", reply_to="noreply-it@example.com",
        text=text, html=html,
        inline_images=[{"cid": "logo001@example.com", "filename": "澜川银行标志.png", "data": png}],
        attachments=[("运维账号清单_2024年第二季度（内部资料，请勿外传）.txt", att_txt.encode("utf-8"), "text/plain"),
                     ("转发：值班手机号变更.eml", fwd, "message/rfc822")],
        received=[
            mail.received_header(from_host="relay.example.net", from_ip="198.51.100.25",
                                 by_host="mx1.example.com", for_addr="lisi@example.com", dt=DT),
            mail.received_header(from_host="pc-zhangsan.corp.example.com", from_ip="192.0.2.45",
                                 by_host="relay.example.net", with_proto="ESMTPSA", dt=DT - _dt.timedelta(seconds=3)),
        ],
        x_mailer="Microsoft Outlook 16.0", dt=DT, body_encoding="quoted-printable",
        extra_headers=[("X-Priority", "1"), ("Importance", "high")])
    out["mail/vpn_notice.eml"] = (a, dict(
        format="eml", title="VPN 账号开通通知（含附件与内嵌图片）",
        features=["HTML_BODY", "ATTACHMENT", "INLINE_IMAGE", "EMBEDDED_IMAGE", "HYPERLINK", "CRLF"],
        risks=["PASSWORD", "PHONE", "CONFIDENTIAL_DOC"],
        planted=[planted("PASSWORD", "Vpn#Test2024", location="正文（纯文本与 HTML）", entity="PASSWORD"),
                 planted("PASSWORD", "Adm!n@2024", location="附件 运维账号清单…txt", entity="PASSWORD"),
                 planted("PHONE", "13800138000", location="附件 转发邮件正文", entity="PHONE")],
        notes="multipart/mixed > related > alternative；附件名 RFC 2231 + RFC 2047；附带 message/rfc822 转发邮件"))

    # ---------------- mht（IE 风格）
    css = "body{font-family:SimSun}\n/* " + TEST_MARKER_LINE + " */\n"
    page = ('<html><head><meta charset="utf-8"><title>内网巡检报告（虚构）</title>'
            '<link rel="stylesheet" href="css/style.css"></head><body>'
            '<h1>2024 年 5 月内网巡检报告</h1>'
            '<p>OA 数据库连接串：jdbc:mysql://10.20.30.40:3306/oa?user=oa_app&amp;password=OaApp#2024</p>'
            '<p><img src="images/chart.png" alt="CPU 使用率趋势"></p>'
            '<p>' + TEST_MARKER_LINE + '</p></body></html>')
    from .. import images as IMG
    chart_lines = ["CPU 使用率趋势（db01 10.20.30.40）", "峰值 92%  告警阈值 85%"]
    chart = IMG.render_text(chart_lines, "png", size=14, marker=False, backend="python").data
    a = mail.mht(html=page, resources=[("images/chart.png", chart),
                                       ("css/style.css", css.encode("utf-8"), "text/css")],
                 page_url="http://intranet.example.com/reports/2024-05/inspection.htm", dt=DT, style="ie")
    out["mail/inspection_report.mht"] = (a, dict(
        format="mht", title="内网巡检报告（MHT 网页归档）",
        features=["HTML_BODY", "embedded_image_ocr"], risks=["CONNECTION_STRING", "INTERNAL_TOPOLOGY"],
        ocr_text=chart_lines,
        planted=[planted("CONNECTION_STRING",
                         "jdbc:mysql://10.20.30.40:3306/oa?user=oa_app&password=OaApp#2024",
                         location="HTML 正文", entity="DATABASE"),
                 planted("ip", "10.20.30.40", "images/chart.png 图片中的文字（OCR）与正文连接串")],
        notes="IE 风格 MHT；资源以相对路径引用，Content-Location 为绝对 URL"))

    # ---------------- mhtml（Blink 风格）
    page2 = ('<!DOCTYPE html><html><head><meta charset="utf-8"><title>部署手册 - 示例知识库</title></head><body>'
             '<h2>对象存储访问密钥</h2><p>AccessKeyId: AKIAIOSFODNN7EXAMPLE</p>'
             '<p>SecretAccessKey: wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY</p>'
             '<img src="https://wiki.example.com/static/arch.png" alt="架构图">'
             '<p>' + TEST_MARKER_LINE + '</p></body></html>')
    a = mail.mhtml(html=page2, resources=[{"location": "https://wiki.example.com/static/arch.png",
                                           "data": mail.placeholder_png(20, 20, (0x20, 0xA0, 0x60))}],
                   page_url="https://wiki.example.com/pages/deploy-guide", dt=DT, style="blink")
    out["mail/wiki_snapshot.mhtml"] = (a, dict(
        format="mhtml", title="知识库部署手册快照（MHTML）",
        features=["HTML_BODY", "external_image"], risks=["API_TOKEN", "external_reference_honeytoken"],
        planted=[planted("API_TOKEN", "AKIAIOSFODNN7EXAMPLE", location="HTML 正文", entity="KEY"),
                 planted("API_TOKEN", "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY", location="HTML 正文", entity="KEY")],
        notes="Chrome/Blink 风格 MHTML（Snapshot-Content-Location）"))

    # ---------------- html 蜜标
    cid = "%016x" % rng.getrandbits(64)
    a = mail.html_page(
        title="2024 年度薪酬调整方案（内部）",
        paragraphs=["本文件仅限人力资源部内部查阅。", "调整方案详见附表，联系人：赵六，分机 8021。"],
        canary_id=cid, links=[("附表下载", "https://hr.example.com/files/salary-2024.xlsx")],
        author="人力资源部", comment="生成工具：fmtkit；蜜标编号 " + cid)
    url = "https://canary.example.com/t.gif?id=" + cid
    out["mail/salary_plan_canary.html"] = (a, dict(
        format="html", title="薪酬调整方案（蜜标网页）",
        features=["HTML_BODY", "HONEYTOKEN", "EXTERNAL_REF", "HYPERLINK"], risks=["HONEYTOKEN", "EXTERNAL_LINK"],
        planted=[planted("HONEYTOKEN", url, location="<img> 外链 1x1 图片", entity="URL"),
                 planted("HONEYTOKEN", "https://canary.example.com/t.js?id=" + cid, location="<script src>",
                         entity="URL")],
        notes="外链图片与脚本指向保留域名 canary.example.com"))
    return out


def run(mb: ManifestBuilder, rng: random.Random) -> None:
    """生成 mail 模块全部样本并登记到 manifest。"""
    for rel, (art, kw) in build(rng).items():
        mb.add(rel, art, **kw)
