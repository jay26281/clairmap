"""cfb 模块自测：CFB 容器（vbaProject.bin）、msg、xls（含 hidden / veryHidden 表）、et、加密 docx、doc。

run(mb, rng) 由 fmtkit.selftest 调用；样本路径均为 "cfb/..."。
"""
from __future__ import annotations

import datetime as _dt
import random

from ..manifest import planted


def _assert_in(art_or_bytes, value: str) -> None:
    """埋设值必须以 ASCII/UTF-8 或 UTF-16LE 形式真实出现在文件字节里。"""
    data = art_or_bytes if isinstance(art_or_bytes, (bytes, bytearray)) else art_or_bytes.data
    if value.encode("utf-8") not in data and value.encode("utf-16-le") not in data:
        raise AssertionError("planted 值未出现在文件字节中: %r" % value)


def run(mb, rng: random.Random) -> None:
    from .. import msg, vba, xls, ooxml_encrypt
    from ..common import Artifact, TEST_MARKER_LINE

    dt = _dt.datetime(2024, 6, 3, 10, 15, 0)

    # ---- 1. vbaProject.bin（独立的 CFB 容器样本） ----
    url = "http://203.0.113.9/update/check.txt"
    desc = "TEST SAMPLE - FICTIONAL DATA demo macro project, update server " + url
    vb = vba.vba_project_bin(host="excel", description=desc, rng=random.Random(rng.random()))
    _assert_in(vb, url)
    mb.add("cfb/vbaProject.bin", Artifact(data=vb, texts=[desc], ext="bin"), format="vba_bin",
           title="VBA 工程容器（Excel 宿主，含 ThisWorkbook/Sheet1/Module1）",
           features=["BINARY_CONTAINER", "MACRO"], risks=["MACRO_RISK", "EXTERNAL_LINK"],
           planted=[planted("EXTERNAL_LINK", url, location="PROJECT 流 Description", entity="URL")],
           notes="MS-OVBA：dir/模块流为 MS-OVBA 压缩，_VBA_PROJECT 为无性能缓存版本；宏源码仅 MsgBox。")

    # ---- 2. msg ----
    att_txt = ("VPN 接入说明（虚构）\r\n网关: vpn.corp.example.com\r\n账号: zhao.liu\r\n初始口令: Vpn#Fake2024\r\n"
               + TEST_MARKER_LINE + "\r\n").encode("utf-8")
    m = msg.msg_file(
        subject="【内部】VPN 账号开通通知",
        body=("赵六，您好：\r\n\r\n您的 VPN 账号已开通，初始口令见附件，请首次登录后修改。\r\n"
              "如有问题请联系 IT 服务台 010-5550-1234。\r\n\r\n澜川商业银行股份有限公司 信息中心"),
        sender_name="信息中心", sender_email="it-service@corp.example.com",
        to=[("赵六", "zhao.liu@corp.example.com")], cc=["安全组 <security@corp.example.com>"],
        attachments=[("VPN接入说明.txt", att_txt), ("vpn-profile.ovpn", b"client\r\nremote 198.51.100.20 1194\r\n# TEST SAMPLE - FICTIONAL DATA\r\n")],
        html_body="<html><body><p>您的 VPN 账号已开通。</p><p>TEST SAMPLE - FICTIONAL DATA</p></body></html>", dt=dt)
    for v in ("Vpn#Fake2024", "zhao.liu@corp.example.com", "198.51.100.20"):
        _assert_in(m, v)
    mb.add("cfb/vpn_notice.msg", m, format="msg", title="Outlook 邮件：VPN 账号开通（带附件）",
           features=["BINARY_CONTAINER", "ATTACHMENT", "HTML_BODY"],
           risks=["PASSWORD", "VPN_CONFIG", "PERSONAL_INFO"],
           planted=[planted("PASSWORD", "Vpn#Fake2024", location="附件 VPN接入说明.txt", entity="PASSWORD"),
                    planted("PERSONAL_INFO", "zhao.liu@corp.example.com", location="收件人", entity="EMAIL"),
                    planted("VPN_CONFIG", "198.51.100.20", location="附件 vpn-profile.ovpn", entity="IP")])

    # ---- 3. xls：可见 + hidden + veryHidden ----
    rows = [["序号", "主机名", "IP 地址", "端口", "负责人", "上线日期", "在用"]]
    for i in range(1, 21):
        rows.append([i, "app%02d.corp.example.com" % i, "10.20.%d.%d" % (i // 10, 10 + i), 8000 + i,
                     "运维%02d" % i, _dt.date(2024, 1, i), i % 3 != 0])
    rows.append(["合计", None, None, None, None, None, None])
    sheets = [
        {"name": "服务器清单", "rows": [["澜川商业银行股份有限公司 服务器台账（虚构）"]] + rows,
         "merges": [(0, 0, 0, 6)], "bold_rows": [1], "col_widths": {1: 26, 2: 14, 5: 12},
         "header": "&C内部资料 TEST SAMPLE - FICTIONAL DATA", "footer": "&R第 &P 页", "hidden_rows": [22]},
        {"name": "账号口令", "state": "hidden",
         "rows": [["系统", "账号", "口令"], ["OA 系统", "oa_admin", "OaAdm!n#2024"], ["数据库", "dbo_sa", "Sa@Fake9981"]]},
        {"name": "密钥", "state": "veryHidden",
         "rows": [["用途", "令牌"], ["对象存储", "AKIDFAKE0123456789EXAMPLE"]]},
    ]
    x = xls.xls_workbook(sheets=sheets, title="服务器台账", author="王五", company="澜川商业银行股份有限公司",
                         subject="资产管理", dt=dt)
    for v in ("OaAdm!n#2024", "AKIDFAKE0123456789EXAMPLE", "王五", "app07.corp.example.com"):
        _assert_in(x, v)
    mb.add("cfb/server_inventory.xls", x, format="xls", title="Excel 97-2003 服务器台账（含隐藏表与深度隐藏表）",
           features=["BINARY_CONTAINER", "TABLE", "HIDDEN_SHEET", "MERGED_CELLS", "HIDDEN_ROWCOL",
                     "HEADER_FOOTER", "DOC_PROPERTIES"],
           risks=["PASSWORD", "API_TOKEN", "HIDDEN_CONTENT", "INTERNAL_TOPOLOGY"],
           planted=[planted("PASSWORD", "OaAdm!n#2024", location="隐藏工作表 账号口令!C2", entity="PASSWORD"),
                    planted("API_TOKEN", "AKIDFAKE0123456789EXAMPLE", location="veryHidden 工作表 密钥!B2", entity="KEY"),
                    planted("INTERNAL_TOPOLOGY", "app07.corp.example.com", location="服务器清单!B9", entity="HOST"),
                    planted("PERSONAL_INFO", "王五", location="文档属性 作者", entity="PERSON")])

    # ---- 4. et（WPS 表格，结构与 xls 相同） ----
    e = xls.et_workbook(sheets=[
        {"name": "员工通讯录", "bold_header": True,
         "rows": [["姓名", "部门", "手机", "邮箱"], ["孙七", "财务部", "13800000000", "sun.qi@example.com"],
                  ["周八", "人事部", "13900000001", "zhou.ba@example.com"]]},
        {"name": "备用", "state": "hidden", "rows": [["备用联系人", "吴九", "13700000002"]]}],
        title="通讯录", author="李四", company="测试能源集团", dt=dt)
    _assert_in(e, "13800000000")
    mb.add("cfb/contacts.et", e, format="et", title="WPS 表格通讯录（.et，结构与 xls 相同）",
           features=["BINARY_CONTAINER", "TABLE", "HIDDEN_SHEET", "DOC_PROPERTIES"],
           risks=["PHONE", "PERSONAL_INFO", "HIDDEN_CONTENT"],
           planted=[planted("PHONE", "13800000000", location="员工通讯录!C2", entity="PHONE"),
                    planted("PHONE", "13700000002", location="隐藏表 备用!C1", entity="PHONE")],
           notes="WPS .et 与 Excel 97-2003 .xls 结构相同（CFB + BIFF8 Workbook 流），仅扩展名与 CompObj 用户类型不同。")

    # ---- 5. 加密 docx（Agile Encryption） ----
    pw = "Lcbnk@Open2024"
    enc = ooxml_encrypt.encrypted_docx(
        paragraphs=["关于数据中心割接的内部通知（虚构）", "核心交换机管理口令：Sw1tch#Fake77", "割接窗口：周六 02:00-04:00"],
        password=pw, title="割接通知", author="网络组", dt=dt, rng=random.Random(rng.random()))
    plain = ooxml_encrypt.decrypt_ooxml(enc.data, pw)
    if b"PK" != plain[:2]:
        raise AssertionError("加密 docx 解密失败")
    mb.add("cfb/encrypted_notice.docx", enc, format="docx", title="口令加密的 docx（ECMA-376 Agile Encryption）",
           features=["BINARY_CONTAINER", "ENCRYPTED"], risks=["PASSWORD", "CONFIDENTIAL_DOC"],
           planted=[planted("PASSWORD", "Sw1tch#Fake77", location="加密正文第 2 段", entity="PASSWORD", verify=False,
                            note="需先用 fmtkit.ooxml_encrypt.decrypt_ooxml(data, password) 解密后核验")],
           password=pw,
           notes="CFB 容器：EncryptionInfo(4.4, AES-256-CBC/SHA-512, spinCount=100000) + EncryptedPackage + \\x06DataSpaces。")

    # ---- 6. Word 97 .doc（可选模块） ----
    try:
        from .. import worddoc
    except ImportError:
        worddoc = None
    if worddoc is not None:
        d = worddoc.word_doc(paragraphs=["员工体检安排通知（虚构）", "联系人：钱十，电话 13600000003",
                                         "首批体检人员：孙一 13600000011；周二 13600000012；吴三 13600000013",
                                         TEST_MARKER_LINE],
                             title="体检通知", author="行政部", company="澜川商业银行股份有限公司", dt=dt)
        _assert_in(d, "13600000003")
        mb.add("cfb/notice.doc", d, format="doc", title="Word 97-2003 二进制文档（最小结构）",
               features=["BINARY_CONTAINER", "DOC_PROPERTIES"], risks=["PHONE", "PERSONAL_INFO"],
               planted=[planted("PHONE", "13600000003", location="正文第 2 段", entity="PHONE"),
                        planted("person", "孙一", "正文第 3 段"), planted("phone", "13600000011", "正文第 3 段"),
                        planted("person", "周二", "正文第 3 段"), planted("phone", "13600000012", "正文第 3 段")],
               notes="最小 [MS-DOC] 结构（FIB nFib 0x00C1、1Table、Clx 单片段 Unicode 正文、Stsh、SttbfFfn、Dop97、PlcfSed）；"
                     "LibreOffice 验证通过，Microsoft Word 未验证（需 Windows 复测）。")
