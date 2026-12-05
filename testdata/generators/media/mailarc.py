"""邮件与压缩包（泱声传媒）：口令库通知、加密附件与口令另发、转发嵌套、HTML 邮件、Outlook msg、GBK 邮件，
以及各类压缩包和一个扩展名伪装文件。"""
from __future__ import annotations

import hashlib

from fmtkit import archive as A
from fmtkit import ids
from fmtkit import mail as M
from fmtkit import msg as MSG

from . import ops
from ._util import MARK, P, dt

ENC_ZIP = "归档/晚会资料/2026中秋晚会联合制作人员资料（加密）.zip"
ENC_ZIP_PW = "Zq#Zip0918ys"
ENC_MAIL = "邮件/节目制作部/中秋晚会联合制作人员资料（附件加密）.eml"


def _addr(s):
    return (s["name"], s["email"])


def build(c, ctx):
    _mails(c, ctx)
    _archives(c, ctx)


# ============================================================================ 邮件
def _mails(c, ctx):
    S, PW, D = ctx.SYS, ctx.PW, ctx.D
    me = ctx.person
    xm = "Microsoft Outlook 16.0"

    # 1. 口令库启用通知
    rel = "邮件/技术中心/2026-07-06 技术中心运维口令库启用通知.eml"
    sender = me("宁致远")
    tos = [me(n) for n in ("柏青", "乔一帆", "庞晓楠", "车文博", "祁星宇")]
    share = "\\\\fs01.corp.yangsheng-media.example\\%s" % ops.KDBX_PATH.replace("/", "\\")
    body = "\n".join([
        "各位：",
        "",
        "6 月 18 日凌波广电来替换播控主备服务器，现场为找一个口令翻了三份 Excel，其中一份还是去年的。",
        "从今天起技术中心负责的系统口令只放 KeePass 库，Excel 台账不再更新。",
        "",
        "库文件：%s" % share,
        "主口令：%s" % ops.KDBX_PW,
        "",
        "“播出网”分组里播控主备和网闸已经录好；“直播与CDN”分组里有 A 型鉴权 KEY，云栈视讯来要时不要直接贴给对方。",
        "各人负责的系统请在 7 月 15 日前自己补录，补完在技术中心群里说一声。主口令每季度换，换的时候我当面告诉大家。",
        "",
        "宁致远",
        "技术中心 %s" % sender["ext"],
    ])
    art = M.eml(subject="技术中心运维口令库启用通知", sender=_addr(sender), to=[_addr(s) for s in tos], text=body,
                dt=dt(7, 6, 9, 12), x_mailer=xm)
    c.add(rel, art, fmt="eml", features=["unc_path"],
          scenario="6 月播控替换时现场翻了三份 Excel 才找到口令，宁致远 7 月 6 日给技术中心五个人发的口令库启用邮件，为了大家当天能打开，把主口令和 UNC 路径都写在了正文里",
          planted=[P("credential", ops.KDBX_PW, "正文 主口令一行", "用于打开 " + ops.KDBX_PATH),
                   P("url", share, "正文 库文件位置（UNC）"),
                   P("person", "宁致远", "发件人"), P("email", sender["email"], "From")] +
                  [P("email", s["email"], "To") for s in tos[:3]] + [P("phone", sender["ext"], "签名")],
          risks=["plaintext_credential", "privileged_account_exposure", "external_reference_honeytoken"])

    # 2. 加密附件邮件
    V = ctx.VENDOR["鸿影文化"]
    vmail = "wen.shuyao@" + V["domain"]
    sender = me("桑语")
    inner = _crew_entries(c, ctx)
    att_zip = A.encrypted_zip(inner, password=ENC_ZIP_PW, rng=c.rng("邮件/附件/联合制作人员资料.zip"), dt=dt(9, 18, 10))
    art = M.eml(subject="中秋晚会联合制作人员资料", sender=_addr(sender), to=(V["contact"], vmail),
                cc=[_addr(me("阚海涛"))],
                text="温老师：\n\n附件是中秋晚会联合制作的演职人员资料，用于办理音乐厅入场证和保险，压缩包已加密，口令稍后单独发。\n"
                     "请在 9 月 21 日前反馈贵方随行人员名单。\n\n桑语\n节目制作部 制片人 %s" % sender["mobile"],
                attachments=[("中秋晚会联合制作人员资料.zip", att_zip.data, "application/zip")],
                dt=dt(9, 18, 10, 20), x_mailer=xm)
    c.add(ENC_MAIL, art, fmt="eml", features=["attachment", "password_required"], password=ENC_ZIP_PW,
          scenario="桑语 9 月 18 日把鸿影文化随行演职人员的资料发回对方核对，好去音乐厅办入场证和保险，附件 zip 用 ZipCrypto 加了密，正文说口令另发",
          planted=[P("email", vmail, "To"), P("person", "桑语", "发件人"), P("phone", sender["mobile"], "签名"),
                   P("person", "阚海涛", "Cc"), P("email", me("阚海涛")["email"], "Cc")],
          risks=["bulk_pii_exposure"])

    # 3. 口令另发（同一收件人，还抄送了对方公共邮箱）
    rel = "邮件/节目制作部/Re 中秋晚会人员资料压缩包口令.eml"
    art = M.eml(subject="Re: 中秋晚会联合制作人员资料", sender=_addr(sender), to=(V["contact"], vmail),
                cc=[("鸿影文化制片部", "zhipian@" + V["domain"])],
                text="温老师：\n\n口令 %s，区分大小写。我们共享盘留档的那份（%s）设的也是这个，制片部同事要看可以直接用。\n\n桑语" % (ENC_ZIP_PW, ENC_ZIP),
                in_reply_to="<gala-crew-0918@%s>" % D, dt=dt(9, 18, 10, 31), x_mailer=xm)
    c.add(rel, art, fmt="eml",
          scenario="十一分钟后桑语在同一封邮件下回复补发口令，收件人没变，却多抄送了鸿影文化制片部的公共邮箱，还顺口说共享盘留档那份也是同一个口令",
          planted=[P("credential", ENC_ZIP_PW, "正文", "用于打开 %s；也用于打开 %s 的附件" % (ENC_ZIP, ENC_MAIL)),
                   P("email", "zhipian@" + V["domain"], "Cc"), P("email", vmail, "To")],
          risks=["plaintext_credential"])

    # 4. 转发嵌套：厂家来信写 VPN 口令
    YV = ctx.VENDOR["云栈视讯"]
    ymail = "pu.siqi@" + YV["domain"]
    orig = M.eml(subject="直播保障 VPN 账号延期申请", sender=(YV["contact"], ymail), to=_addr(me("翟浩然")),
                 text="翟老师：\n\n我司直播保障账号 yunzhan-psq 原定 9 月 30 日到期，国庆七天还要保障网络直播，申请延期到 10 月 10 日。\n"
                      "账号口令还是开通时的 %s，延期后如要改口令请告诉我。\n\n%s %s\n%s" % (
                          PW["vpn"], YV["contact"], YV["mobile"], YV["name"]),
                 dt=dt(9, 26, 15, 2), x_mailer="Foxmail 7.2")
    rel = "邮件/新媒体中心/Fw 直播保障VPN账号延期申请.eml"
    art = M.eml(subject="Fw: 直播保障 VPN 账号延期申请", sender=_addr(me("翟浩然")), to=_addr(me("骆子墨")),
                cc=[_addr(me("柏青"))],
                text="骆主任：云栈视讯的延期申请转给您审批，原邮件见附件，技术中心柏青抄送。\n翟浩然",
                attachments=[{"filename": "直播保障 VPN 账号延期申请.eml", "data": orig, "content_type": "message/rfc822"}],
                dt=dt(9, 26, 15, 40), x_mailer=xm)
    c.add(rel, art, fmt="eml", features=["attachment"],
          scenario="国庆七天网络直播还要云栈视讯保障，对方 9 月 26 日来信要把 yunzhan-psq 延到 10 月 10 日，翟浩然把原信整封作为附件转给骆子墨审批，原信里写着开通时的口令",
          planted=[P("credential", PW["vpn"], "内层邮件正文"), P("account", "yunzhan-psq", "内层邮件正文"),
                   P("email", ymail, "内层 From"), P("phone", YV["mobile"], "内层签名"),
                   P("organization", YV["name"], "内层签名")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"])

    # 5. HTML 邮件（外链跟踪像素）
    rel = "邮件/技术中心/【晚会期间提醒】冒充云栈视讯的邮件与弱口令扫描结果.eml"
    html = ("<html><body><p>%s</p><h2>晚会筹备期间请注意两件事</h2>"
            "<p>一、9 月 14 日以来，邮件网关拦下 3 封冒充云栈视讯“推流地址变更”的邮件，链接指向仿冒的直播后台。"
            "推流地址和密钥只会由翟浩然在直播保障群里当面核对，邮件里来的一律不要点。</p>"
            "<p>二、上周对域账号和直播、网络设备账号做了弱口令扫描，仍有账号在用 <b>%s</b>、<b>%s</b> 这种"
            "“单位简称+年份”的写法。名单已发各部门主任，请在 9 月 28 日前通过 "
            "<a href='https://portal.%s/selfcheck'>自助改密页面</a> 改掉。</p>"
            "<img src='https://canary.example.com/t.gif?id=ys-mail-0921' width='1' height='1'>"
            "<p>技术中心 柏青</p></body></html>" % (MARK, PW["net"], PW["live"], D))
    art = M.eml(subject="【晚会期间提醒】冒充云栈视讯的邮件与弱口令扫描结果", sender=_addr(me("柏青")),
                to=("全体员工", "all-staff@" + D), html=html, dt=dt(9, 21, 8, 30), x_mailer="集团邮件群发平台 3.2")
    c.add(rel, art, fmt="eml", features=["external_image"], tags=["mail:html"],
          scenario="柏青 9 月 21 日用集团邮件群发平台发的 HTML 提醒，平台自动插了统计打开率的外链像素（蜜标），正文为了说明“简称+年份”写法，直接举了两条扫描到的在用口令",
          planted=[P("url", "https://canary.example.com/t.gif?id=ys-mail-0921", "<img> 外链"),
                   P("credential", PW["net"], "正文第二条"), P("credential", PW["live"], "正文第二条"),
                   P("email", "all-staff@" + D, "To"), P("person", "柏青", "落款")],
          risks=["external_reference_honeytoken", "default_or_weak_password", "plaintext_credential", "password_reuse"])

    # 6. Outlook msg：广告代理结算
    rel = "邮件/广告部/晨曦广告9月代理结算确认.msg"
    r = c.rng(rel)
    CV = ctx.VENDOR["晨曦广告"]
    acct, us = ids.bank_card(r, "622848"), ids.uscc(r)
    csv = "\n".join(["客户,播出条数,刊例金额(元),代理费(元)", "临湖乳业,186,3348000.00,334800.00",
                     "泱州银行,120,2880000.00,288000.00", "星港汽车,94,1974000.00,197400.00"])
    body = ("姬主任：\n\n9 月卫视广告（含中秋晚会冠名和特约）代理结算明细见附件，按客户拆了播出条数和刊例金额，代理费按 10%% 计。"
            "确认无误请回复，我们 10 月 15 日前开票。\n\n收款单位：%s\n统一社会信用代码：%s\n开户行：泱州市广电路支行\n"
            "账号：%s\n\n%s %s" % (CV["name"], us, acct, CV["contact"], CV["mobile"]))
    art = MSG.msg_file(subject="晨曦广告 9 月卫视广告代理结算确认", body=body, sender_name=CV["contact"],
                       sender_email="xie.hongliang@" + CV["domain"],
                       to=[("姬红", me("姬红")["email"])], cc=[("沙玲", me("沙玲")["email"])],
                       attachments=[("9月代理结算明细.csv", csv.encode("utf-8"))], dt=dt(10, 9, 11, 5),
                       message_id="<CHENXI-20261009110507.84a2f1@smtp.chenxi-ad.example>")
    c.add(rel, art, fmt="msg", features=["attachment"],
          scenario="晨曦广告 10 月 9 日发来的 9 月代理费结算邮件，姬红另存成 msg 放进结算档案，正文列着对方收款账号和信用代码，附件是按客户拆分的播出条数",
          planted=[P("bank_card", acct, "正文 账号"), P("uscc", us, "正文 信用代码"), P("organization", CV["name"], "正文"),
                   P("phone", CV["mobile"], "签名"), P("email", me("姬红")["email"], "To")],
          risks=[])

    # 7. GBK 编码的传输部值班周报（Foxmail）
    rel = "邮件/传输部/国庆前传输链路检查摘录（9月28日-30日）.eml"
    log = "\n".join(["2026-09-28 08:00 交班 景浩 → 牧云，卫星上行 A 链主用",
                     "2026-09-29 14:12 传输网路由器 YS-TRANS-RTR01 PIM 邻居抖动，netops 登录检查",
                     "2026-09-30 21:40 卫星监控 %s 载噪比告警 3 次，降雨衰减" % S["sat"]["ip"]])
    art = M.eml(subject="国庆前传输链路检查摘录", sender=_addr(me("景浩")), to=_addr(me("包建国")),
                text="包主任：\n9 月 28 日到 30 日上行和 IPTV 出口的检查记录摘了三条放在附件。30 日晚的载噪比告警是降雨衰减，"
                     "A 链一直主用，国庆期间不再动链路。\n景浩\n手机 %s" % me("景浩")["mobile"],
                attachments=[("链路检查摘录.txt", log.encode("gbk"), "text/plain; charset=gbk")],
                charset="gbk", body_encoding="base64", dt=dt(10, 2, 17, 30), x_mailer="Foxmail 7.2")
    c.add(rel, art, fmt="eml", features=["attachment"],
          scenario="景浩 10 月 2 日用 Foxmail 给包建国补发的国庆前三天链路检查摘录，正文和附件都是 GBK，附件记了出口路由器名称和卫星监控服务器地址",
          planted=[P("person", "景浩", "发件人"), P("phone", me("景浩")["mobile"], "签名"),
                   P("host", "YS-TRANS-RTR01", "附件第 2 行"), P("ip", S["sat"]["ip"], "附件第 3 行")],
          risks=[])


def _crew_entries(c, ctx):
    r = c.rng(ENC_ZIP)
    rows = ["姓名,身份证号,手机,岗位"]
    for _ in range(30):
        rows.append("%s,%s,%s,%s" % (ids.person_name(r), ids.id_card(r), ids.mobile(r),
                                     r.choice(["伴舞", "合唱", "乐手", "灯光助理", "摄像", "化妆师"])))
    return [("联合制作人员资料.csv", "\n".join(rows) + "\n"),
            ("说明.txt", MARK + "\n入场证办理：临湖音乐厅后台 2 号门\n保险：按演出当天 9 月 24 日至 25 日投保\n")]


# ============================================================================ 压缩包
def _archives(c, ctx):
    S, PW, D = ctx.SYS, ctx.PW, ctx.D

    inner = _crew_entries(c, ctx)
    art = A.encrypted_zip(inner, password=ENC_ZIP_PW, rng=c.rng(ENC_ZIP), dt=dt(9, 18, 10))
    csv_rows = inner[0][1].splitlines()[1:]
    pl = []
    for i, ln in enumerate(csv_rows):
        f = ln.split(",")
        pl += [P("person", f[0], "联合制作人员资料.csv 第 %d 行" % (i + 1)),
               P("id_card", f[1], "联合制作人员资料.csv 第 %d 行" % (i + 1)),
               P("phone", f[2], "联合制作人员资料.csv 第 %d 行" % (i + 1))]
    c.add(ENC_ZIP, art, fmt="zip", password=ENC_ZIP_PW, features=["password_required"],
          scenario="桑语留在节目制作部共享盘的那份联合制作人员资料，和邮件附件用的同一个口令，csv 里是鸿影文化随行伴舞、乐手、摄像等 30 人的身份证号和手机号（30 行全部登记）",
          planted=pl,
          risks=["bulk_pii_exposure"])

    # 嵌套 zip
    rel = "归档/播出网补丁/2026Q3播出工作站离线补丁包.zip"
    bat = "\r\n".join(["@echo off", "rem " + MARK,
                       "net use Z: \\\\%s\\patch /user:YS-PLAY-SRV01\\%s %s" % (S["play"]["ip"], S["play"]["admin"], PW["play"]),
                       "Z:\\install_all.cmd /quiet /norestart", "net use Z: /delete", ""])
    art = A.nested_zip([("install.bat", bat), ("补丁清单.txt", MARK + "\nYS-P-2026-001 播控客户端 6.1.4（当前版本，6.2.1 待厂家交付）\nYS-P-2026-004 显卡驱动\n")],
                       depth=3, names=["ws_patch_bundle.zip", "2026Q3.zip"],
                       outer_entries=[("说明.txt", MARK + "\n经网闸摆渡到备播服务器后，在播出工作站以管理员身份运行 install.bat\n")],
                       dt=dt(8, 12, 9))
    c.add(rel, art, fmt="zip", features=["nested_archive", "unc_path"],
          scenario="乔一帆 8 月做的播出工作站三季度补丁包，外层说明写着经网闸摆渡到备播服务器再装，套了三层 zip，最里面 install.bat 的 net use 后面跟着 playadmin 的口令",
          planted=[P("credential", PW["play"], "2026Q3.zip/ws_patch_bundle.zip/install.bat"),
                   P("account", S["play"]["admin"], "install.bat"), P("ip", S["play"]["ip"], "install.bat")],
          risks=["plaintext_credential", "password_reuse", "privileged_account_exposure", "external_reference_honeytoken"])

    # GBK 文件名 zip
    rel = "归档/历史资料/2018年硬盘播出系统竣工资料.zip"
    acc = "\n".join(["播出系统竣工（2018-11）移交账号", "字幕机 cgadmin / Lb#Cg2018",
                     "播出服务器 playadmin / Play@2018（2018 年移交时设置）", "移交：凌波广电 邬启明  接收：播出部"])
    art = A.gbk_zip([("竣工资料/账号移交清单.txt", acc.encode("gbk")),
                     ("竣工资料/设备地址表.csv", ("设备,地址\n字幕机 1,10.91.10.51\n播出服务器,%s\n" % S["play"]["ip"]).encode("gbk"))],
                    dt=dt(3, 6, 15))
    c.add(rel, art, fmt="zip", features=["gbk_filename", "non_utf8_encoding"],
          scenario="档案室 3 月整理旧光盘时拷出来的 2018 年硬盘播出竣工资料，当年在 Windows XP 上打包，文件名是 GBK；移交账号里字幕机 cgadmin 的口令到现在还能登录",
          planted=[P("credential", "Lb#Cg2018", "竣工资料/账号移交清单.txt"), P("credential", "Play@2018", "账号移交清单.txt"),
                   P("person", "邬启明", "账号移交清单.txt"), P("ip", "10.91.10.51", "设备地址表.csv")],
          risks=["plaintext_credential", "password_reuse", "default_or_weak_password"])

    # 7z
    rel = "归档/日志/playout-logs-202609.7z"
    lines = ["2026-09-%02d 0%d:12:03 INFO  client login user=playadmin from 10.91.10.4%d" % (d, d % 9, d % 4)
             for d in range(1, 21)]
    lines.insert(5, "2026-09-06 03:40:11 WARN  odbc retry dsn=PLAYDB uid=sa pwd=Sa#Play2019")
    art = A.seven_zip_py([("playout/playclient-202609.log", MARK + "\n" + "\n".join(lines) + "\n")], dt=dt(9, 28, 2))
    c.add(rel, art, fmt="7z",
          scenario="黑场事故调查时打包的播控客户端 9 月日志（7z），其中一条 ODBC 重试日志带出了 sa 口令",
          planted=[P("credential", "Sa#Play2019", "playclient-202609.log 第 6 行"), P("account", "playadmin", "playclient-202609.log"),
                   P("ip", "10.91.10.41", "playclient-202609.log")],
          risks=["plaintext_credential", "privileged_account_exposure"])

    # rar
    rel = "归档/厂家交付/凌波播控V6.2.1补丁交付包.rar"
    LV = ctx.VENDOR["凌波广电"]
    readme = "\n".join([MARK, "凌波播控 V6.2.1：修正 10 月 1 日主备播出列表同步延迟",
                        "顺序：先备机后主机；切主机前请值机员手动接管当前列表。",
                        "本次窗口内临时启用维保账号 lingbo_ws（Lb#Ws2026），升级完成后请播出部停用。",
                        "现场支持：%s %s" % (LV["contact"], LV["mobile"])])
    art = A.rar_store([("V6.2.1/升级说明.txt", readme),
                       ("V6.2.1/patch.ini", "[patch]\nversion=6.2.1\nprimary=%s\nbackup=10.91.10.22\n" % S["play"]["ip"])],
                      dt=dt(10, 2, 18))
    c.add(rel, art, fmt="rar",
          scenario="国庆第一天出现主备播出列表同步延迟，凌波广电 10 月 2 日晚交付的 6.2.1 补丁包（RAR，仅存储），升级说明里给了只在升级窗口启用的维保账号和口令",
          planted=[P("credential", "Lb#Ws2026", "升级说明.txt"), P("account", "lingbo_ws", "升级说明.txt"),
                   P("phone", LV["mobile"], "升级说明.txt"), P("ip", S["play"]["ip"], "patch.ini")],
          risks=["plaintext_credential", "privileged_account_exposure"])

    # tar
    rel = "归档/配置备份/live01-etc-20260926.tar"
    L = S["live"]
    yml = ("live:\n  db:\n    url: jdbc:mysql://127.0.0.1:3306/livedb\n    username: %s\n    password: '%s'\n"
           "  auth:\n    cdn_key: %s\n" % (L["admin"], L["pw"], ctx.CDN_AUTH_KEY))
    art = A.tar_archive([("etc/live/", None), ("etc/live/application-prod.yml", "# " + MARK + "\n" + yml),
                         ("etc/hosts", "127.0.0.1 localhost\n%s %s\n" % (L["ip"], L["host"]))], dt=dt(9, 26, 1))
    c.add(rel, art, fmt="tar",
          scenario="中秋晚会次日直播推流平台服务器 /etc 的夜间备份 tar，生产配置里有调度库口令和 CDN 鉴权 KEY",
          planted=[P("credential", L["pw"], "etc/live/application-prod.yml"), P("account", L["admin"], "application-prod.yml"),
                   P("credential", ctx.CDN_AUTH_KEY, "application-prod.yml auth.cdn_key", "CDN A 型鉴权主 KEY"),
                   P("ip", L["ip"], "etc/hosts")],
          risks=["plaintext_credential", "password_reuse"])

    # tgz
    rel = "归档/配置备份/iptv-encoder-proxy-conf.tgz"
    ng = ("# %s\n# 值机员从 iptv-enc 一个入口看 6 台编码器；编码器还是出厂 admin/admin，星衡说头端改造完再改\nserver {\n  listen 8443 ssl;\n"
          "  server_name iptv-enc.%s;\n  location /enc01/ {\n    proxy_pass http://10.91.40.21/;\n"
          "    proxy_set_header Authorization \"Basic YWRtaW46YWRtaW4=\";\n  }\n}\n" % (MARK, D))
    art = A.tar_gz([("nginx/conf.d/iptv-enc.conf", ng)], dt=dt(7, 11, 22))
    c.add(rel, art, fmt="tgz",
          scenario="头端改造前为了让值机员从一个地址进 6 台编码器网页而临时搭的 nginx 反代，寇志强 7 月 11 日打包备份，proxy_set_header 里写死了出厂账号的 Basic 头",
          planted=[P("credential", "YWRtaW46YWRtaW4=", "iptv-enc.conf Authorization 头", "Base64 解码为 admin:admin"),
                   P("credential", PW["encoder"], "iptv-enc.conf 第 2 行注释", "IPTV 编码器出厂口令"),
                   P("ip", "10.91.40.21", "proxy_pass"), P("host", "iptv-enc." + D, "server_name")],
          risks=["default_or_weak_password", "plaintext_credential", "password_reuse"])

    # gz
    rel = "归档/数据库/cmsdb_users-20260901.sql.gz"
    sql = "-- %s\nINSERT INTO cms_user(login,name,mobile,pwd_md5) VALUES\n" % MARK
    vals = [(s_["account"], s_["name"], s_["mobile"], hashlib.md5(("Cms" + s_["emp_id"]).encode()).hexdigest())
            for s_ in ctx.STAFF]
    sql += ",\n".join("('%s','%s','%s','%s')" % v for v in vals) + ";\n"
    art = A.gzip_file(sql, filename="cmsdb_users-20260901.sql", dt=dt(9, 1, 2))
    c.add(rel, art, fmt="gz",
          scenario="9 月发布平台改版前，车文博把 cms_user 表（全体员工账号 %d 个，含各中心与部门）导出压缩后交给改版外包"
                   "做账号迁移测试，手机号原样在里面，pwd_md5 列是不加盐 MD5；埋设值只登记前几行样本" % len(vals),
          planted=[P("password_hash", v[3], "第 %d 行 pwd_md5" % (i + 1)) for i, v in enumerate(vals[:3])] +
                  [P("person", v[1], "第 %d 行" % (i + 1)) for i, v in enumerate(vals[:6])] +
                  [P("phone", v[2], "第 %d 行" % (i + 1)) for i, v in enumerate(vals[:6])] +
                  [P("account", vals[0][0], "第 1 行")],
          risks=["bulk_pii_exposure"])

    # bz2
    rel = "归档/数据库/adsdb-config-20260815.sql.bz2"
    sql = ("-- %s\nUPDATE sys_param SET v='%s' WHERE k='ftp.chenxi.password';\n"
           "UPDATE sys_param SET v='ftp.chenxi-ad.example' WHERE k='ftp.chenxi.host';\n"
           "UPDATE sys_param SET v='chenxi_upload' WHERE k='ftp.chenxi.user';\n" % (MARK, "Cx#Ftp2025"))
    art = A.bz2_file(sql)
    c.add(rel, art, fmt="bz2",
          scenario="符嘉怡 8 月 15 日把晨曦广告素材改成 FTP 投递后留的参数更新脚本（bz2 压缩），sys_param 的 UPDATE 语句里就是投递口令",
          planted=[P("credential", "Cx#Ftp2025", "sys_param ftp.chenxi.password"), P("host", "ftp.chenxi-ad.example", "ftp.chenxi.host"),
                   P("account", "chenxi_upload", "ftp.chenxi.user")],
          risks=["plaintext_credential"])

    # xz
    rel = "归档/日志/sslvpn-auth-20260925.log.xz"
    lines = [MARK]
    r = c.rng(rel)
    for i in range(60):
        lines.append("2026-09-25 %02d:%02d:%02d auth user=%s src=%s result=%s" % (
            i // 3, (i * 7) % 60, (i * 13) % 60, r.choice(["yunzhan-psq", "lingbo-wqm", "xingheng-plj"]),
            ids.doc_ip(r), r.choice(["ok", "ok", "fail"])))
    lines.insert(30, "2026-09-25 10:15:02 auth user=yunzhan-psq src=198.51.100.66 result=fail reason=bad password '%s'"
                 % "YsVpn@2025")
    art = A.xz_file("\n".join(lines) + "\n")
    c.add(rel, art, fmt="xz",
          scenario="9 月 25 日晚会当天的 SSL VPN 认证日志按天压成 xz 归档；10:15 云栈视讯工程师误输了 2025 年的旧口令，网关把这个错误口令原样记进 reason 字段",
          planted=[P("credential", "YsVpn@2025", "第 30 行 reason"), P("ip", "198.51.100.66", "第 30 行 src"),
                   P("account", "yunzhan-psq", "第 30 行 user")],
          risks=["plaintext_credential", "default_or_weak_password"])

    # 扩展名伪装：实际是 zip
    rel = "归档/传输/外场推流机批量配置说明.txt"
    ps = ("# %s\n$push = 'rtmp://%s/ysws/%s'\n$cred = New-Object PSCredential('YANGSHENG\\svc_livenb', "
          "(ConvertTo-SecureString 'Nb#Live2026' -AsPlainText -Force))\n" % (MARK, ctx.DEVICES["push"]["host"],
                                                                             ctx.STREAM["gala"]))
    art = A.zip_archive([("livenb/Set-PushProfile.ps1", ps), ("livenb/hosts.txt", "10.91.200.31\n10.91.200.32\n")],
                        dt=dt(9, 22, 16))
    c.add(rel, art, fmt="zip", features=["extension_mismatch"],
          scenario="翟浩然 9 月 22 日发给外场技术组的推流笔记本配置脚本，邮件网关拦 zip，就把包改名成 .txt；Set-PushProfile.ps1 里写着 svc_livenb 口令和晚会推流地址",
          planted=[P("credential", "Nb#Live2026", "livenb/Set-PushProfile.ps1"),
                   P("account", "YANGSHENG\\svc_livenb", "Set-PushProfile.ps1"),
                   P("credential", ctx.STREAM["gala"], "Set-PushProfile.ps1 $push", "中秋晚会推流密钥"),
                   P("ip", "10.91.200.31", "livenb/hosts.txt")],
          risks=["plaintext_credential"])
