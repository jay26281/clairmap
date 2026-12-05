"""邮件与压缩包：护网整改通知、政企专线资料外发与口令另发、厂家来信转发、实名制通报 HTML 邮件、代维结算 msg、
GBK 值班周报，以及专线资料加密包、营业厅驱动嵌套包、BOSS 割接移交包、RADIUS 日志 7z、OMC 补丁 rar、
短信网关 /etc 备份、CDN 回源配置、营业员用户表导出、计费参数表、TACACS 命令审计日志和改名为 .txt 的证书导入脚本包。"""
from __future__ import annotations

import hashlib

from fmtkit import archive as A
from fmtkit import ids
from fmtkit import mail as M
from fmtkit import msg as MSG

from . import ops
from ._util import MARK, P, dt

ENC_ZIP = "政企事业部/专线开通/北枢云二期专线开通资料（加密）.zip"
ENC_ZIP_PW = "Zq#Bs2026-0915"
ENC_MAIL = "邮件/政企事业部/北枢云二期专线开通资料（附件加密）.eml"


def _addr(s):
    return (s["name"], s["email"])


def build(c, ctx):
    _mails(c, ctx)
    _archives(c, ctx)


# ============================================================================ 邮件
def _mails(c, ctx):
    S, PW, D, ORG = ctx.SYS, ctx.PW, ctx.D, ctx.ORG
    me = ctx.person
    xm = "Microsoft Outlook 16.0"

    # 1. 护网复盘整改通知：口令库主口令写在正文
    rel = "邮件/网络安全部/2026-08-28 护网复盘整改：运维口令统一入库.eml"
    sender = me("鲁海涛")
    tos = [me(n) for n in ("杜国梁", "沈立群", "袁振华", "潘振宇", "韩旭", "祁梦瑶")]
    unc = "\\\\fs01.%s\\网络安全\\%s" % (ORG["ad_fqdn"], ops.KDBX_PATH.replace("/", "\\"))
    body = "\n".join([
        "各位同事：",
        "",
        "8 月护网行动中，红队在一台营业厅终端上翻到了“网元账号.xlsx”，随后用里面的 TACACS 密钥和 netops 口令",
        "登录了两台汇聚交换机。复盘会决定：网元、堡垒机、域管理员口令一律迁入网络安全部口令库，表格台账 9 月 15 日前删除。",
        "",
        "口令库位置：%s" % unc,
        "打开口令：%s（请勿转发，下一次护网开始前统一更换）" % ops.KDBX_PW,
        "",
        "库里已录入：域管理员、运维堡垒机、5GC 网元 OAM、TACACS+ 共享密钥。BRAS / OLT 本地应急账号请程子昂 9 月 5 日前补录。",
        "厂家维保账号不入库，由各专业在堡垒机上按工单临时授权。",
        "",
        "鲁海涛",
        "网络安全部 %s" % sender["ext"],
    ])
    art = M.eml(subject="护网复盘整改：运维口令统一入库", sender=_addr(sender), to=[_addr(s) for s in tos], text=body,
                dt=dt(8, 28, 18, 5), x_mailer=xm)
    c.add(rel, art, fmt="eml", features=["unc_path"],
          scenario="网络安全部部长在护网复盘后群发的口令入库整改通知，正文直接写了口令库的打开口令和共享路径",
          planted=[P("credential", ops.KDBX_PW, "正文 打开口令", "用于打开 " + ops.KDBX_PATH),
                   P("person", "鲁海涛", "发件人"), P("email", sender["email"], "From"),
                   P("phone", sender["ext"], "签名"), P("host", "fs01." + ORG["ad_fqdn"], "正文 UNC 路径")] +
                  [P("email", s["email"], "To") for s in tos[:4]],
          risks=["plaintext_credential", "privileged_account_exposure", "external_reference_honeytoken"])

    # 2. 政企专线开通资料：加密附件
    BV = ctx.VENDOR["北枢云"]
    vmail = "yan.zhuo@" + BV["domain"]
    sender = me("戚丽娜")
    inner = _line_entries(c, ctx)
    att = A.encrypted_zip(inner, password=ENC_ZIP_PW, rng=c.rng("邮件/附件/北枢云专线开通资料.zip"), dt=dt(9, 15, 14))
    art = M.eml(subject="北枢云二期 10G 专线开通资料", sender=_addr(sender), to=(BV["contact"], vmail),
                cc=[_addr(me("齐浩然"))],
                text="严总：\n\n二期两条 10G 互联网专线已完成数据制作，附件是 IP 地址分配表和贵方现场对接人资料，"
                     "压缩包已加密，口令另行发送。\n割接窗口定在 9 月 18 日 00:00—04:00，请安排人员到高新区 IDC 机房配合。\n\n"
                     "戚丽娜\n政企事业部 大客户经理 %s" % sender["mobile"],
                attachments=[("北枢云二期专线开通资料.zip", att.data, "application/zip")],
                dt=dt(9, 15, 14, 32), x_mailer=xm)
    c.add(ENC_MAIL, art, fmt="eml", features=["attachment", "password_required"], password=ENC_ZIP_PW,
          scenario="政企大客户经理给北枢云发送的专线开通资料邮件，附件是加密 zip，内有客户对接人证件信息",
          planted=[P("email", vmail, "To"), P("person", "戚丽娜", "发件人"), P("phone", sender["mobile"], "签名"),
                   P("person", "齐浩然", "Cc"), P("email", me("齐浩然")["email"], "Cc"),
                   P("person", BV["contact"], "To 显示名", "北枢云对接人")],
          risks=["bulk_pii_exposure"])

    # 3. 口令另发，但收件人相同且抄送了客户运维群
    rel = "邮件/政企事业部/Re 北枢云二期专线开通资料（口令）.eml"
    art = M.eml(subject="Re: 北枢云二期 10G 专线开通资料", sender=_addr(sender), to=(BV["contact"], vmail),
                cc=[("北枢云网络运维", "noc@" + BV["domain"])],
                text="严总：\n\n附件口令：%s\n共享盘里那份（%s）也是这个口令，贵方运维同事可直接用。\n\n戚丽娜" % (
                    ENC_ZIP_PW, ENC_ZIP),
                in_reply_to="<zq-bs-0915@%s>" % D, dt=dt(9, 15, 14, 36), x_mailer=xm)
    c.add(rel, art, fmt="eml",
          scenario="戚丽娜在同一邮件线程里补发 zip 口令：口令和附件进了严卓同一个收件箱，抄送里还多了北枢云 noc 公共邮箱，等于发给了对方整个运维组",
          planted=[P("credential", ENC_ZIP_PW, "正文",
                     "用于打开 %s；也用于打开 %s 的附件" % (ENC_ZIP, ENC_MAIL)),
                   P("email", "noc@" + BV["domain"], "Cc"), P("email", vmail, "To")],
          risks=["plaintext_credential"])

    # 4. 转发厂家来信（message/rfc822 附件）：远程维保 VPN 与 OMC 账号
    CV = ctx.VENDOR["澄峰网络"]
    cmail = "shao.qiming@" + CV["domain"]
    orig = M.eml(subject="OMC 远程维保账号延期及 5GC 升级窗口申请", sender=(CV["contact"], cmail),
                 to=_addr(me("潘振宇")),
                 text="潘工：\n\n1. 我司远程维保 VPN 账号 cf_shaoqm 将于 10 月 31 日到期，申请延期到明年 4 月，口令仍是 %s。\n"
                      "2. OMC 客户端账号 omcadmin 口令 %s，升级期间需要借用一下，用完请贵方修改。\n"
                      "3. 5GC UPF 补丁 V3.2.1 申请 11 月 12 日 01:00—05:00 窗口加载。\n\n%s %s\n%s" % (
                          PW["vpn"], PW["omc"], CV["contact"], CV["mobile"], CV["name"]),
                 dt=dt(10, 22, 16, 8), x_mailer="Foxmail 7.2")
    rel = "邮件/网络运维中心/Fw OMC远程维保账号延期及5GC升级窗口申请.eml"
    art = M.eml(subject="Fw: OMC 远程维保账号延期及 5GC 升级窗口申请", sender=_addr(me("潘振宇")),
                to=_addr(me("杜国梁")), cc=[_addr(me("卫宸浩"))],
                text="杜主任：澄峰的延期和升级窗口申请转给您审批，原邮件见附件。UPF 窗口卫宸浩已确认无冲突。\n潘振宇",
                attachments=[{"filename": "OMC 远程维保账号延期及 5GC 升级窗口申请.eml", "data": orig,
                              "content_type": "message/rfc822"}],
                dt=dt(10, 22, 16, 50), x_mailer=xm)
    c.add(rel, art, fmt="eml", features=["attachment"],
          scenario="潘振宇把澄峰网络邵启明的来信原样作为 message/rfc822 附件转给杜国梁审批，内层信里邵启明顺手写了 VPN 口令和借用的 omcadmin 口令",
          planted=[P("credential", PW["vpn"], "内层邮件正文第 1 条"), P("credential", PW["omc"], "内层邮件正文第 2 条"),
                   P("account", "cf_shaoqm", "内层邮件正文"), P("account", "omcadmin", "内层邮件正文"),
                   P("email", cmail, "内层 From"), P("phone", CV["mobile"], "内层签名"),
                   P("organization", CV["name"], "内层签名")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse", "privileged_account_exposure"])

    # 5. HTML 邮件：实名制违规通报（外链跟踪像素；营业员工号取自统一营业员表）
    rel = "邮件/客户服务中心/【通报】10月实名制稽核违规情况.eml"
    r = c.rng(rel)
    picked = [ctx.OPERATORS[21], ctx.OPERATORS[37], ctx.OPERATORS[52]]
    problems = ["一证超五号", "人证不符未拦截", "代办未留存委托书"]
    rows = [(o["hall"], o["op_id"], o["name"], problems[i]) for i, o in enumerate(picked)]
    trs = "".join("<tr><td>%s</td><td>%s</td><td>%s</td><td>%s</td></tr>" % x for x in rows)
    html = ("<html><body><p>%s</p><h2>10 月实名制稽核违规情况通报</h2>"
            "<p>本月抽检 530 笔新入网与补换卡业务，发现违规 3 笔，涉及营业员如下：</p>"
            "<table border='1'><tr><th>营业厅</th><th>工号</th><th>营业员</th><th>问题</th></tr>%s</table>"
            "<p>另：多个营业厅终端仍使用初始口令 <b>%s</b>，请店长本周内督促修改。</p>"
            "<p>稽核明细请登录 <a href='https://%s/audit/2026-10'>实名制核验平台</a> 查看。</p>"
            "<img src='https://canary.example.com/t.gif?id=jy-rnv-audit-1031' width='1' height='1'>"
            "<p>客户服务中心 温晓光</p></body></html>" % (MARK, trs, PW["hall"], S["rnv"]["host"]))
    art = M.eml(subject="【通报】10月实名制稽核违规情况", sender=_addr(me("温晓光")),
                to=("全体营业厅店长", "hall-managers@" + D), cc=[_addr(me("尚美玲"))], html=html,
                dt=dt(10, 31, 17, 20), x_mailer=xm)
    c.add(rel, art, fmt="eml", features=["external_image"], tags=["mail:html"],
          scenario="实名制稽核专员群发的 HTML 违规通报，按统一营业员表点名营业员工号与厅店，嵌有外链跟踪像素，"
                   "正文写出了营业厅终端初始口令",
          planted=[P("url", "https://canary.example.com/t.gif?id=jy-rnv-audit-1031", "<img> 外链"),
                   P("credential", PW["hall"], "正文 初始口令"), P("email", "hall-managers@" + D, "To"),
                   P("person", "温晓光", "落款"), P("account", rows[0][1], "表格第 1 行"),
                   P("person", rows[0][2], "表格第 1 行"), P("person", rows[1][2], "表格第 2 行"),
                   P("organization", rows[0][0], "表格第 1 行 营业厅")],
          risks=["external_reference_honeytoken", "default_or_weak_password", "password_reuse",
                 "plaintext_credential"])

    # 6. Outlook msg：远拓工程代维费结算（收款账号、信用代码）
    rel = "邮件/无线网络优化中心/远拓工程三季度基站代维费结算确认.msg"
    r = c.rng(rel)
    YV = ctx.VENDOR["远拓工程"]
    acct, us = ids.bank_card(r, "622848"), ids.uscc(r)
    csv = "\n".join(["区域,站点数,代维等级,季度费用(元)", "高新区,186,A,1488000.00", "临港区,142,B,923000.00",
                     "东湖区,97,B,630500.00", "光缆线路,312km,—,436800.00"])
    body = ("邢工：\n\n三季度基站及光缆代维费结算单见附件，共计 3478300.00 元，请确认后走付款流程。\n"
            "收款单位：%s\n统一社会信用代码：%s\n开户行：沧澜市高新支行\n账号：%s\n\n%s %s" % (
                YV["name"], us, acct, YV["contact"], YV["mobile"]))
    art = MSG.msg_file(subject="远拓工程 2026 年三季度代维费结算确认", body=body, sender_name=YV["contact"],
                       sender_email="shan.zhiguo@" + YV["domain"],
                       to=[("邢立", me("邢立")["email"])], cc=[("储建平", me("储建平")["email"])],
                       attachments=[("三季度代维费结算明细.csv", csv.encode("utf-8"))], dt=dt(10, 9, 10, 40))
    c.add(rel, art, fmt="msg", features=["attachment"],
          scenario="邢立把远拓工程单志国发来的三季度基站与光缆代维费结算邮件另存成 .msg，附在付款审批单后面，正文写着远拓的开户行账号和信用代码",
          planted=[P("bank_card", acct, "正文 账号"), P("uscc", us, "正文 信用代码"), P("organization", YV["name"], "正文"),
                   P("phone", YV["mobile"], "签名"), P("email", me("邢立")["email"], "To"),
                   P("person", "单志国", "发件人")],
          risks=[])

    # 7. GBK 编码的网管值班周报（Foxmail），附件为告警摘录
    rel = "邮件/网络运维中心/网管值班周报（第42周）.eml"
    log = "\n".join(["2026-10-12 08:00 交班 冯雅琴 → 蔡明轩，全网告警 1372 条，一级 0",
                     "2026-10-14 02:31 %s 端口 GE0/2/7 光功率低 -27.8dBm，已派远拓工程处理" % ctx.DEVICES["olt"]["name"],
                     "2026-10-15 22:10 AMF 注册成功率 98.2%%，低于门限，5GC 值守 %s 登录 %s 检查" % (
                         S["5gc"]["admin"], S["5gc"]["ip"]),
                     "2026-10-17 00:30 高新区 BRAS 扩容割接开始，03:55 完成，在线用户回升至 41 万"])
    art = M.eml(subject="网管值班周报（第42周）", sender=_addr(me("冯雅琴")), to=_addr(me("杜国梁")),
                text="杜主任：本周值班情况见附件，割接期间无投诉升级。\n冯雅琴\n手机 %s" % me("冯雅琴")["mobile"],
                attachments=[("告警与值守摘录.txt", log.encode("gbk"), "text/plain; charset=gbk")],
                charset="gbk", body_encoding="base64", dt=dt(10, 18, 17, 45), x_mailer="Foxmail 7.2")
    c.add(rel, art, fmt="eml", features=["attachment"],
          scenario="BRAS 割接那一周冯雅琴用 Foxmail 发给杜国梁的值班周报（GBK），附件摘录了 OLT 光功率告警和 5GC 值守登录 nfadmin 的记录",
          planted=[P("person", "冯雅琴", "发件人"), P("phone", me("冯雅琴")["mobile"], "签名"),
                   P("host", ctx.DEVICES["olt"]["name"], "附件第 2 行"), P("ip", S["5gc"]["ip"], "附件第 3 行"),
                   P("account", S["5gc"]["admin"], "附件第 3 行")],
          risks=["privileged_account_exposure"])


def _line_entries(c, ctx):
    r = c.rng(ENC_ZIP)
    rows = ["姓名,身份证号,手机,角色"]
    for role in ("现场负责人", "网络工程师", "网络工程师", "机房值守", "机房值守", "商务"):
        rows.append("%s,%s,%s,%s" % (ids.person_name(r), ids.id_card(r), ids.mobile(r), role))
    ipplan = "\n".join([MARK, "北枢云二期专线 IP 地址分配（IDC 客户公网段 203.0.113.64/26 内）",
                        "专线A 互联 203.0.113.112/30（本端 203.0.113.113 / 客户侧 203.0.113.114）VLAN 2101",
                        "专线B 互联 203.0.113.116/30（本端 203.0.113.117 / 客户侧 203.0.113.118）VLAN 2102",
                        "客户公网段沿用一期 203.0.113.96/28，不另分配",
                        "BGP  本端 AS %d  对端 AS 64601  MD5 Bs#Bgp2026" % ctx.ORG["asn"], ""])
    return [("北枢云对接人员.csv", "\n".join(rows) + "\n"), ("IP地址分配.txt", ipplan)]


# ============================================================================ 压缩包
def _archives(c, ctx):
    S, PW, D, ORG = ctx.SYS, ctx.PW, ctx.D, ctx.ORG

    # 加密 zip（口令在 Re 邮件里）
    inner = _line_entries(c, ctx)
    art = A.encrypted_zip(inner, password=ENC_ZIP_PW, rng=c.rng(ENC_ZIP), dt=dt(9, 15, 14))
    first = inner[0][1].splitlines()[1].split(",")
    c.add(ENC_ZIP, art, fmt="zip", password=ENC_ZIP_PW, features=["password_required"],
          scenario="政企事业部共享盘上的专线开通资料加密包，内含客户对接人证件号与 BGP MD5 口令",
          planted=[P("person", first[0], "北枢云对接人员.csv 第 1 行"), P("id_card", first[1], "北枢云对接人员.csv 第 1 行"),
                   P("phone", first[2], "北枢云对接人员.csv 第 1 行"), P("credential", "Bs#Bgp2026", "IP地址分配.txt"),
                   P("ip", "203.0.113.114", "IP地址分配.txt（专线A 客户侧互联地址）")],
          risks=["bulk_pii_exposure", "plaintext_credential"])

    # 嵌套 zip：营业厅终端读卡器驱动升级包
    rel = "营业厅终端/软件分发/二代证读卡器驱动升级包V4.1.zip"
    cmd = "\r\n".join(["@echo off", "rem " + MARK,
                       "net use R: \\\\%s\\drivers /user:HALL-TERM\\hall_admin %s" % (S["tms"]["ip"], PW["hall"]),
                       "R:\\idreader\\v4.1\\setup.exe /S", "reg add HKLM\\SOFTWARE\\Jiuyu\\IdReader /v Ver /d 4.1 /f",
                       "net use R: /delete /y", ""])
    art = A.nested_zip([("install.cmd", cmd), ("适配型号.txt", MARK + "\n恒信读卡 HR-628\n辰光识别 CR-100U\n")], depth=3,
                       names=["idreader_v41.zip", "driver_pkg.zip"],
                       outer_entries=[("说明.txt", MARK + "\n营业厅终端以本地管理员运行 install.cmd，升级后重启高拍仪服务\n"
                                       "适配型号：恒信读卡 HR-628、辰光识别 CR-100U（读卡驱动 V4.1 统一适配）\n")],
                       dt=dt(9, 8, 10))
    c.add(rel, art, fmt="zip", features=["nested_archive", "unc_path"],
          scenario="营业厅终端二代证读卡器驱动升级包（三层嵌套 zip），最内层脚本映射共享时写了终端本地管理员口令",
          planted=[P("credential", PW["hall"], "driver_pkg.zip/idreader_v41.zip/install.cmd"),
                   P("account", "hall_admin", "install.cmd"), P("ip", S["tms"]["ip"], "install.cmd")],
          risks=["plaintext_credential", "password_reuse", "privileged_account_exposure", "default_or_weak_password",
                 "external_reference_honeytoken"])

    # GBK 文件名 zip：2017 年 BOSS 割接移交资料
    rel = "归档/历史资料/2017年BOSS三期割接移交资料.zip"
    acc = "\n".join(["BOSS 三期割接移交 账号清单（翰云软件 → 九域通信 IT 支撑中心）",
                     "计费库 bill_app / Jy#Boss2017（2018 年 4.0 升级沿用；2023-08 等保整改后已更换，见口令台账）",
                     "CRM 库 crm_app / Crm#2017jy", "帐务批价主机 root / Acct@2017",
                     "移交人：翰云软件 黎书航   接收人：费俊岭"])
    art = A.gbk_zip([("割接资料/账号移交清单.txt", acc.encode("gbk")),
                     ("割接资料/主机清单.csv", ("主机,地址\n计费库,%s\nCRM库,%s\n" % (S["billing"]["ip"], S["crm"]["ip"])).encode("gbk"))],
                    dt=dt(3, 20, 16))
    c.add(rel, art, fmt="zip", features=["gbk_filename", "non_utf8_encoding"],
          scenario="2017 年 BOSS 三期割接时翰云黎书航移交给费俊岭的资料包（旧 WinRAR 打的 GBK 文件名 zip），"
                   "所记 Jy#Boss2017 为当年初始口令，2023 年整改后已更换",
          planted=[P("credential", "Jy#Boss2017", "割接资料/账号移交清单.txt", "2017 年初始口令（已于 2023 年更换）"),
                   P("credential", "Crm#2017jy", "账号移交清单.txt"),
                   P("credential", "Acct@2017", "账号移交清单.txt"), P("person", "黎书航", "账号移交清单.txt"),
                   P("ip", S["billing"]["ip"], "主机清单.csv")],
          risks=["plaintext_credential", "default_or_weak_password"])

    # 7z：RADIUS 认证日志（auth_badpass 打开）
    rel = "IT支撑中心/日志归档/radius-auth-20261017.7z"
    r = c.rng(rel)
    lines, okusers = [], []
    for i in range(40):
        u = "%s@gx" % ids.mobile(r)
        okusers.append(u)
        lines.append("Sat Oct 17 0%d:%02d:%02d 2026 : Auth: (%d) Login OK: [%s] (from client CL-GX-BRAS-01 port %d)" % (
            i % 6, (i * 7) % 60, (i * 11) % 60, 88100 + i, u, 1000 + i))
    bad_user = "%s@gx" % ids.mobile(r)
    lines.insert(17, "Sat Oct 17 02:14:09 2026 : Auth: (88117) Login incorrect (pap: Cleartext password does not match): "
                     "[%s/Bb%s] (from client CL-GX-BRAS-01 port 1017)" % (bad_user, "123456"))
    lines.insert(25, "Sat Oct 17 02:40:51 2026 : Error: rlm_sql_mysql: Access denied for user '%s'@'10.131.30.10' "
                     "(using password: YES) pwd='%s'" % (S["aaa"]["admin"], PW["radius_db"]))
    art = A.seven_zip_py([("radius/radius.log", MARK + "\n" + "\n".join(lines) + "\n")], dt=dt(10, 18, 2))
    c.add(rel, art, fmt="7z",
          scenario="割接当晚的 RADIUS 认证日志打包（7z），开启了失败口令记录，还有一条带出后端库口令的连接错误",
          planted=[P("credential", PW["radius_db"], "radius.log 第 26 行"), P("credential", "Bb123456", "radius.log 第 18 行"),
                   P("account", bad_user, "radius.log 第 18 行"), P("ip", "10.131.30.10", "radius.log 第 26 行"),
                   P("phone", bad_user.split("@")[0], "radius.log 第 18 行 宽带账号")] +
                  [P("phone", u.split("@")[0], "radius.log 第 %d 行 宽带账号" % (i + 2)) for i, u in enumerate(okusers[:4])],
          risks=["plaintext_credential", "password_reuse", "bulk_pii_exposure"])

    # rar：OMC 补丁交付包
    CV = ctx.VENDOR["澄峰网络"]
    rel = "网络运维中心/厂家交付/澄峰OMC-R23C10补丁交付包.rar"
    readme = "\n".join([MARK, "澄峰网络 OMC R23C10 补丁交付说明",
                        "1. 加载前用维保账号 cf_maint 登录 OMC 服务器，口令 Cf#Omc2023",
                        "2. 数据库升级脚本需 omcdb 超级用户 postgres，口令沿用出厂 postgres",
                        "技术支持：%s %s" % (CV["contact"], CV["mobile"])])
    art = A.rar_store([("R23C10/加载说明.txt", readme),
                       ("R23C10/patch.ini", "[patch]\nversion=R23C10SPC200\ntarget=%s\n" % S["omc"]["ip"])],
                      dt=dt(6, 12, 18))
    c.add(rel, art, fmt="rar",
          scenario="澄峰网络 6 月交付的 OMC R23C10SPC200 补丁（RAR 存储方式），加载说明给出维保账号 cf_maint 的口令，还要求用 postgres 出厂口令升级 OMC 性能库",
          planted=[P("credential", "Cf#Omc2023", "加载说明.txt"), P("account", "cf_maint", "加载说明.txt"),
                   P("phone", CV["mobile"], "加载说明.txt"), P("ip", S["omc"]["ip"], "patch.ini"),
                   P("credential", "postgres", "加载说明.txt 第 2 条", "出厂口令")],
          risks=["plaintext_credential", "privileged_account_exposure", "default_or_weak_password"])

    # tar：短信网关 /etc 备份
    rel = "IT支撑中心/配置备份/smgw01-etc-20261020.tar"
    conf = "\n".join(["# " + MARK, "[smpp_server]", "bind = 0.0.0.0:7890", "[sp.xingxun]",
                      "system_id = sp_xingxun", "password = %s" % PW["sms"], "src_addr = 1069013188",
                      "[db]", "url = mysql://smgw_admin:%s@127.0.0.1:3306/smgw" % PW["sms"], ""])
    art = A.tar_archive([("etc/smgw/", None), ("etc/smgw/smgw.conf", conf),
                         ("etc/hosts", "127.0.0.1 localhost\n%s smgw.%s\n" % (S["sms"]["ip"], D))], dt=dt(10, 20, 1))
    c.add(rel, art, fmt="tar",
          scenario="短信网关服务器 smgw01（CentOS）/etc 的夜间备份 tar，星迅短信 SP 接入账号与本地库口令相同并明文保存",
          planted=[P("credential", PW["sms"], "etc/smgw/smgw.conf"), P("account", "sp_xingxun", "smgw.conf system_id"),
                   P("ip", S["sms"]["ip"], "etc/hosts")],
          risks=["plaintext_credential", "password_reuse"])

    # tgz：CDN 回源 nginx 配置
    rel = "IDC事业部/CDN/cdn-edge-nginx-conf.tgz"
    ng = ("# %s\n# 回源鉴权临时用 origin/origin123，正式切换后改为签名 URL\nupstream origin_jy {\n  server 10.131.60.21:8080;\n}\n"
          "server {\n  listen 443 ssl;\n  server_name cdn.%s;\n  location / {\n    proxy_pass http://origin_jy;\n"
          "    proxy_set_header Authorization \"Basic b3JpZ2luOm9yaWdpbjEyMw==\";\n  }\n}\n" % (MARK, D))
    art = A.tar_gz([("nginx/conf.d/cdn-edge.conf", ng)], dt=dt(8, 6, 23))
    c.add(rel, art, fmt="tgz",
          scenario="狄飞给 CDN 边缘节点做的 nginx 配置打包备份（tar.gz），回源鉴权还是试运行时写死的 Basic 头，注释里留着 origin 账号口令",
          planted=[P("credential", "b3JpZ2luOm9yaWdpbjEyMw==", "cdn-edge.conf Authorization 头", "Base64 解码为 origin:origin123"),
                   P("credential", "origin123", "cdn-edge.conf 第 2 行注释"),
                   P("ip", "10.131.60.21", "upstream"), P("host", "cdn." + D, "server_name")],
          risks=["default_or_weak_password", "plaintext_credential"])

    # gz：CRM 营业员与后台账号表导出（营业员来自统一营业员表；后台账号仅 IT 支撑中心少量几个）
    rel = "IT支撑中心/数据库导出/crm_operator-20261001.sql.gz"
    sql = ("-- %s\n"
           "INSERT INTO crm_operator(op_id,login,name,mobile,hall_code,hall,role,pwd_md5) VALUES\n" % MARK)
    vals = []
    for o in ctx.OPERATORS:
        h = hashlib.md5(("Crm" + o["op_id"] + o["id_card"][-4:]).encode()).hexdigest()
        vals.append((o["op_id"], o["login"], o["name"], o["mobile"], o["hall_code"], o["hall"], o["role"], h))
    for op_id, login, name, hall_code, role in (("YY9001", "crm_sysop", "CRM系统管理员", "HQ00", "后台管理员"),
                                                ("YY9002", "rnv_audit_sync", "稽核同步账号", "HQ00", "后台查询"),
                                                ("YY9003", "report_reader", "报表只读账号", "HQ00", "后台查询"),
                                                ("YY9004", "hallapi_svc", "渠道接口账号", "HQ00", "后台接口")):
        h = hashlib.md5(("Crm" + op_id + "svc").encode()).hexdigest()
        vals.append((op_id, login, name, "—", hall_code, "分公司后台", role, h))
    sql += ",\n".join("('%s','%s','%s','%s','%s','%s','%s','%s')" % v for v in vals) + ";\n"
    art = A.gzip_file(sql, filename="crm_operator-20261001.sql", dt=dt(10, 1, 2))
    c.add(rel, art, fmt="gz",
          scenario="10 月 1 日 CRM 营业员与操作员表的月度 gzip 导出，供实名稽核比对工号：营业员与店长 %d 人（统一营业员表）"
                   "加后台账号 4 个，pwd_md5 列是无盐 MD5" % (len(vals) - 4),
          planted=[P("password_hash", v[7], "第 %d 行 pwd_md5" % (i + 1)) for i, v in enumerate(vals[:3])] +
                  [P("person", v[2], "第 %d 行" % (i + 1)) for i, v in enumerate(vals[:6])] +
                  [P("phone", v[3], "第 %d 行" % (i + 1)) for i, v in enumerate(vals[:6])] +
                  [P("account", vals[0][1], "第 1 行"), P("account", vals[0][0], "第 1 行 工号")],
          risks=["bulk_pii_exposure"])

    # bz2：计费系统参数表（支付通道密钥）
    rel = "IT支撑中心/数据库导出/billdb-sys_param-20260930.sql.bz2"
    sql = ("-- %s\nUPDATE sys_param SET v='%s' WHERE k='pay.unionpay.merchant_key';\n"
           "UPDATE sys_param SET v='898430148160001' WHERE k='pay.unionpay.merchant_id';\n"
           "UPDATE sys_param SET v='https://pay-gw.example.com/gateway' WHERE k='pay.unionpay.url';\n" % (
               MARK, "Mk7Hq2Lp9Xv4Rt6Bw3Nz"))
    art = A.bz2_file(sql)
    c.add(rel, art, fmt="bz2",
          scenario="计费库参数表导出（bz2），话费充值支付通道的商户密钥以明文保存",
          planted=[P("access_key", "Mk7Hq2Lp9Xv4Rt6Bw3Nz", "sys_param pay.unionpay.merchant_key"),
                   P("url", "https://pay-gw.example.com/gateway", "pay.unionpay.url")],
          risks=["plaintext_credential"])

    # xz：TACACS+ 命令审计日志
    rel = "网络安全/审计日志/tacacs-acct-20261017.log.xz"
    r = c.rng(rel)
    lines = [MARK]
    devs = [ctx.DEVICES[k] for k in ("cr", "bras", "agg", "olt")]
    for i in range(70):
        d = devs[i % 4]
        lines.append("Oct 17 %02d:%02d:%02d\t%s\tnetops\ttty%d\t%s\tstop\ttask_id=%d\tservice=shell\tcmd=%s" % (
            i // 12, (i * 7) % 60, (i * 13) % 60, d["ip"], i % 4, S["bastion"]["ip"], 52000 + i,
            r.choice(["display interface brief <cr>", "display ip routing-table <cr>", "show ip bgp summary <cr>",
                      "display access-user online-total <cr>"])))
    lines.insert(40, "Oct 17 03:21:44\t%s\tnetops\ttty1\t%s\tstop\ttask_id=52040\tservice=shell\t"
                     "cmd=snmp-agent community write %s <cr>" % (ctx.DEVICES["bras"]["ip"], S["bastion"]["ip"], PW["snmp_rw"]))
    art = A.xz_file("\n".join(lines) + "\n")
    c.add(rel, art, fmt="xz",
          scenario="割接当晚的 TACACS+ 命令审计日志归档（xz），一条配置命令把 SNMP 读写团体名记了下来",
          planted=[P("credential", PW["snmp_rw"], "第 41 行 cmd"), P("ip", ctx.DEVICES["bras"]["ip"], "第 41 行"),
                   P("account", "netops", "第 41 行"), P("ip", S["bastion"]["ip"], "第 41 行 源地址")],
          risks=["plaintext_credential", "password_reuse"])

    # 扩展名伪装：zip 改名 .txt，内含证书批量导入脚本
    rel = "营业厅终端/软件分发/终端证书批量导入说明.txt"
    ps = ("# %s\n$pw = ConvertTo-SecureString '%s' -AsPlainText -Force\n"
          "Import-PfxCertificate -FilePath \\\\%s\\certs\\tms-portal-iis.pfx -CertStoreLocation Cert:\\LocalMachine\\My -Password $pw\n"
          "Import-Certificate -FilePath .\\jiuyu-root.cer -CertStoreLocation Cert:\\LocalMachine\\Root\n" % (
              MARK, ops.PFX_PW, S["tms"]["ip"]))
    art = A.zip_archive([("certimport/Import-HallCerts.ps1", ps), ("certimport/halls.txt", "GX01\nLG02\nDH03\n")],
                        dt=dt(9, 2, 16))
    c.add(rel, art, fmt="zip", features=["extension_mismatch", "unc_path"],
          scenario="彭晓峰给各营业厅发终端证书导入脚本时，邮件网关拦截 zip，于是把包改名成 .txt 发出；里面的 PowerShell 写着 PFX 导入口令",
          planted=[P("credential", ops.PFX_PW, "certimport/Import-HallCerts.ps1", "用于打开 " + ops.PFX_PATH),
                   P("ip", S["tms"]["ip"], "Import-HallCerts.ps1 UNC 路径")],
          risks=["plaintext_credential", "password_reuse", "external_reference_honeytoken"])
