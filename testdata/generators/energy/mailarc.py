"""邮件与压缩包：通知、口令分发、转发嵌套、HTML 邮件、Outlook msg，以及各类压缩包和一个扩展名伪装文件。"""
from __future__ import annotations

import datetime as _dt

from fmtkit import archive as A
from fmtkit import ids
from fmtkit import mail as M
from fmtkit import msg as MSG
from fmtkit import textfmt as T

from . import ops
from ._util import MARK, P, dt

ENC_ZIP = "归档/检修资料/1号机组A级检修图纸与人员资料（加密）.zip"
ENC_ZIP_PW = "Jx#Zip0901cj"


def _addr(s, D):
    return (s["name"], s["email"])


def build(c, ctx):
    _mails(c, ctx)
    _archives(c, ctx)


# ============================================================================ 邮件
def _mails(c, ctx):
    S, PW, D, ORG = ctx.SYS, ctx.PW, ctx.D, ctx.ORG
    me = ctx.person
    xm = "Microsoft Outlook 16.0"

    # 1. 口令库启用通知（KeePass 主口令明文写在正文里）
    rel = "邮件/信息中心/2026-07-01 运维口令库启用通知.eml"
    sender = me("梁建文")
    tos = [me(n) for n in ("白宇", "邹梓涵", "尹磊", "段鹏", "雷婷")]
    body = "\n".join([
        "各位：",
        "",
        "按等保整改要求，信息中心运维口令即日起统一放进 KeePass 口令库，不再使用 Excel 台账。",
        "库文件位置：\\\\fs01.corp.kunyu-energy.example\\信息中心\\%s" % ops.KDBX_PATH.replace("/", "\\"),
        "主口令：%s（请勿转发，季度更换）" % ops.KDBX_PW,
        "",
        "库里目前有域管理员、堡垒机、SCADA 服务器和纵向加密装置的口令，其余系统请各自补录。",
        "条目按用途分组，域相关条目（corp.kunyu-energy.example）统一放在“域与堡垒机”组下。",
        "如需新增条目，请在库里新建，不要另存副本。",
        "",
        "梁建文",
        "信息中心 %s" % sender["ext"],
    ])
    art = M.eml(subject="运维口令库启用通知", sender=_addr(sender, D), to=[_addr(s, D) for s in tos], text=body,
                dt=dt(7, 1, 9, 12), x_mailer=xm)
    c.add(rel, art, fmt="eml",
          features=["unc_path"],
          scenario="信息中心主任群发的 KeePass 口令库启用通知，正文直接写了口令库主口令，库文件走 UNC 共享路径",
          planted=[P("credential", ops.KDBX_PW, "正文第 3 段", "用于打开 " + ops.KDBX_PATH),
                   P("domain", "corp.kunyu-energy.example", "正文第 5 段（AD 域名）"),
                   P("person", "梁建文", "发件人"), P("email", sender["email"], "From")] +
                  [P("email", s["email"], "To") for s in tos[:3]] + [P("phone", sender["ext"], "签名")],
          risks=["plaintext_credential", "privileged_account_exposure", "external_reference_honeytoken"])

    # 2. 给检修承包商发加密资料包（带附件）
    V = ctx.VENDOR["磐石检修"]
    vmail = "zeng.chun@" + V["domain"]
    sender = me("邱桂英")
    inner = _overhaul_entries(c, ctx)
    att_zip = A.encrypted_zip(inner, password=ENC_ZIP_PW, rng=c.rng("邮件/附件/检修资料.zip"), dt=dt(9, 1, 10))
    rel = "邮件/设备部/1号机组A级检修资料（附件加密）.eml"
    art = M.eml(subject="1号机组A级检修图纸与人员资料", sender=_addr(sender, D), to=("曾春", vmail),
                cc=[_addr(me("龚春兰"), D)],
                text="曾经理：\n\n附件是 1 号机组 A 级检修图纸目录和贵方入厂人员资料，压缩包已加密，口令另行发送。\n"
                     "请于 9 月 3 日前完成人员安全培训报名。\n\n邱桂英\n设备部 检修计划专责 %s" % sender["mobile"],
                attachments=[("1号机组A级检修资料.zip", att_zip.data, "application/zip")],
                dt=dt(9, 1, 10, 20), x_mailer=xm)
    c.add(rel, art, fmt="eml", features=["attachment", "password_required"], password=ENC_ZIP_PW,
          scenario="设备部给检修承包商发送的加密资料包邮件，附件是 ZipCrypto 加密的 zip",
          planted=[P("email", vmail, "To"), P("person", "邱桂英", "发件人"), P("phone", sender["mobile"], "签名"),
                   P("person", "龚春兰", "Cc"), P("email", me("龚春兰")["email"], "Cc")],
          risks=["bulk_pii_exposure"])

    # 3. 口令单独发送（但发给了同一收件人，也抄送了承包商项目群）
    rel = "邮件/设备部/Re 检修资料压缩包口令.eml"
    art = M.eml(subject="Re: 1号机组A级检修图纸与人员资料", sender=_addr(sender, D), to=("曾春", vmail),
                cc=[("磐石检修项目部", "xmb@" + V["domain"])],
                text="曾经理：\n\n压缩包口令：%s\n共享盘上那份（%s）也是同一个口令。\n\n邱桂英" % (ENC_ZIP_PW, ENC_ZIP),
                in_reply_to="<overhaul-0901@%s>" % D, dt=dt(9, 1, 10, 26), x_mailer=xm)
    c.add(rel, art, fmt="eml",
          scenario="紧接着发出的口令邮件，与加密附件发给同一收件人，还抄送了承包商项目部公共邮箱",
          planted=[P("credential", ENC_ZIP_PW, "正文", "用于打开 %s；也用于打开 邮件/设备部/1号机组A级检修资料（附件加密）.eml 的附件" % ENC_ZIP), P("email", "xmb@" + V["domain"], "Cc"),
                   P("email", vmail, "To")],
          risks=["plaintext_credential"])

    # 4. 转发嵌套：厂家来信里写 VPN 账号口令
    LV = ctx.VENDOR["澜拓电力"]
    lmail = "xu.wenjie@" + LV["domain"]
    orig = M.eml(subject="远程维保 VPN 账号续期申请", sender=(LV["contact"], lmail), to=_addr(me("白宇"), D),
                 text="白工：\n\n我司维保账号 lantuo-xwj 将于 %s 到期，申请续期半年。\n"
                      "目前口令仍是开通时的 %s，续期后如需改口令请告知。\n\n%s %s\n%s" % (
                          ctx.VPN_EXPIRY, PW["vpn"], LV["contact"], LV["mobile"], LV["name"]),
                 dt=dt(9, 18, 15, 2), x_mailer="Foxmail 7.2")
    rel = "邮件/信息中心/Fw 远程维保VPN账号续期申请.eml"
    art = M.eml(subject="Fw: 远程维保 VPN 账号续期申请", sender=_addr(me("白宇"), D), to=_addr(me("梁建文"), D),
                text="梁主任：澜拓的续期申请转给您审批，原邮件见附件。\n白宇",
                attachments=[{"filename": "远程维保 VPN 账号续期申请.eml", "data": orig, "content_type": "message/rfc822"}],
                dt=dt(9, 18, 15, 40), x_mailer=xm)
    c.add(rel, art, fmt="eml", features=["attachment"],
          scenario="网络安全专责把厂家续期申请作为附件转发给主任审批，内层邮件里的账号名、口令与开通清单、"
                   "sslvpn 日志一致（lantuo-xwj），到期日与开通清单相同（%s）" % ctx.VPN_EXPIRY,
          planted=[P("credential", PW["vpn"], "内层邮件正文"), P("account", "lantuo-xwj", "内层邮件正文"),
                   P("email", lmail, "内层 From"), P("phone", LV["mobile"], "内层签名"),
                   P("organization", LV["name"], "内层签名")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"])

    # 5. HTML 邮件（外链图片、蜜标）
    rel = "邮件/综合管理/【网络安全周】请完成账号安全自查.eml"
    html = ("<html><body><p>%s</p><h2>网络安全宣传周：账号安全自查</h2>"
            "<p>请全体员工于 9 月 20 日前登录 <a href='https://portal.%s/selfcheck'>自查页面</a> 完成自查。</p>"
            "<p>常见弱口令示例：<b>%s</b>、<b>%s</b>，请勿使用。</p>"
            "<img src='https://canary.example.com/t.gif?id=ky-mail-0914' width='1' height='1'>"
            "<p>综合管理部 汤明</p></body></html>" % (MARK, D, PW["net"], PW["nvr"]))
    art = M.eml(subject="【网络安全周】请完成账号安全自查", sender=_addr(me("汤明"), D),
                to=("全体员工", "all-staff@" + D), html=html, dt=dt(9, 14, 8, 30), x_mailer=xm)
    c.add(rel, art, fmt="eml", features=["external_image"], tags=["mail:html"],
          scenario="综合管理部群发的 HTML 通知邮件，嵌了外链跟踪像素，还把在用弱口令当成“示例”写出来",
          planted=[P("url", "https://canary.example.com/t.gif?id=ky-mail-0914", "<img> 外链"),
                   P("credential", PW["net"], "正文弱口令示例"), P("credential", PW["nvr"], "正文弱口令示例"),
                   P("email", "all-staff@" + D, "To"), P("person", "汤明", "落款")],
          risks=["external_reference_honeytoken", "default_or_weak_password", "plaintext_credential"])

    # 6. Outlook msg：燃料结算确认（银行账号、统一社会信用代码与画像、台账、合同一致）
    rel = "邮件/燃料管理/北辰燃料8月结算确认.msg"
    BV = ctx.VENDOR["北辰燃料"]
    rows = ctx.FUEL_AUGUST_BEICHEN          # 8 月北辰三个批次，与结算台账、合同调价公式一致
    csv = ["批次,入厂量(t),热值(kcal/kg),单价(元/t),结算金额(元)"]
    for rr in rows:
        csv.append("%s,%.1f,%d,%d,%.2f" % (rr["batch"], rr["tons"], rr["kcal"], rr["price"], rr["amount"]))
    total = sum(rr["amount"] for rr in rows)
    body = ("田部长：\n\n8 月电煤结算单见附件，三船合计结算金额 %.2f 元，请确认。\n收款单位：%s\n"
            "统一社会信用代码：%s\n开户行：%s\n账号：%s\n\n%s %s"
            % (total, BV["name"], BV["uscc"], BV["branch"], BV["bank"], BV["contact"], BV["mobile"]))
    art = MSG.msg_file(subject="北辰燃料 8 月电煤结算确认", body=body, sender_name=BV["contact"],
                       sender_email="feng.guodong@" + BV["domain"],
                       to=[("田志国", me("田志国")["email"])], cc=[("付秀霞", me("付秀霞")["email"])],
                       attachments=[("8月结算明细.csv", "\n".join(csv).encode("utf-8"))], dt=dt(9, 3, 11, 5))
    c.add(rel, art, fmt="msg", features=["attachment"],
          scenario="燃料管理部收到的供应商结算确认邮件（Outlook 另存 msg），统一社会信用代码与收款账号取自单位画像"
                   "（与结算台账供应商表、年度合同一致），三个批次的单价按合同热值调价公式计算",
          planted=[P("bank_card", BV["bank"], "正文 账号"), P("uscc", BV["uscc"], "正文 信用代码"),
                   P("organization", BV["name"], "正文"), P("person", BV["contact"], "正文 / 发件人"),
                   P("phone", BV["mobile"], "签名"), P("email", me("田志国")["email"], "To")],
          risks=[])

    # 7. GBK 编码的值班周报（Foxmail），附件为日志片段
    rel = "邮件/调度中心/调度值班周报（第37周）.eml"
    tk = {w["sub"]: w for w in ctx.WORK_TICKETS}
    gl_water = tk["水冷壁防磨防爆检查及缺陷处理"]
    d0 = _dt.datetime(2026, 9, 7, 8, 0)
    ch1 = (ctx.duty_dispatcher(d0), ctx.duty_dispatcher(d0 - _dt.timedelta(minutes=5)))
    d1 = _dt.datetime(2026, 9, 7, 20, 0)
    ch2 = (ctx.duty_dispatcher(d1), ctx.duty_dispatcher(d1 - _dt.timedelta(minutes=5)))
    log = "\n".join([
        "第 37 周值班记录摘录（9 月 7 日至 9 月 13 日）",
        "2026-09-07 08:02 交接班：夜班值班员 %s 交 白班值班员 %s，2 号机 AGC、一次调频投入" % (ch1[1], ch1[0]),
        "2026-09-07 09:30 省调询问 1 号机检修进度，答复：%s" % ctx.overhaul_day(_dt.date(2026, 9, 7)),
        "2026-09-07 20:03 交接班：白班值班员 %s 交 夜班值班员 %s" % (ch2[1], ch2[0]),
        "2026-09-08 14:12 调度数据网接入路由器 CJ-DISP-RTR01 网管巡检正常，两条 IPSec 隧道活动",
        "2026-09-09 16:05 锅炉工作票 %s（%s）进度过半，12 处割管检查完成 7 处" % (gl_water["no"], gl_water["sub"]),
        "2026-09-10 21:40 2 号机组 RTU %s 104 通道中断 3 分钟，已恢复" % S["rtu"]["ip"],
        "本周 1 号机组 A 级检修正常推进，2 号机组无考核事故，AGC 投入率 100%。"])
    art = M.eml(subject="调度值班周报（第37周）", sender=_addr(me("覃浩"), D), to=_addr(me("韦海燕"), D),
                text="韦主任：本周值班情况见附件，无重大异常。\n覃浩\n手机 %s" % me("覃浩")["mobile"],
                attachments=[("值班记录摘录.txt", log.encode("gbk"), "text/plain; charset=gbk")],
                charset="gbk", body_encoding="base64", dt=dt(9, 12, 17, 30), x_mailer="Foxmail 7.2")
    c.add(rel, art, fmt="eml", features=["attachment"],
          scenario="调度中心值长用 Foxmail 发的 GBK 编码值班周报，附件摘录与 9 月值班日志同一时间线"
                   "（1 号机组检修进度、工作票进度、2 号机运行），第 37 周为 9 月 7 日至 13 日",
          planted=[P("person", "覃浩", "发件人"), P("phone", me("覃浩")["mobile"], "签名"),
                   P("host", "CJ-DISP-RTR01", "附件第 5 行"),
                   P("ip", S["rtu"]["ip"], "附件第 7 行"), P("person", ch1[0], "附件第 1 行（交接班）")],
          risks=[])


def _overhaul_entries(c, ctx):
    """加密包里的 30 名人员全部取自磐石检修 520 人入厂名单（与承包商管理/入厂人员名单.xlsx 一致）。"""
    r = c.rng(ENC_ZIP)
    picks = []
    seen = set()
    k = 7
    while len(picks) < 30:
        p = ctx.CONTRACTORS[(k * 17 + 3) % len(ctx.CONTRACTORS)]
        k += 11
        if p["name"] in seen:
            continue
        seen.add(p["name"])
        picks.append(p)
    rows = ["姓名,身份证号,手机,班组,工种"]
    for p in picks:
        rows.append("%s,%s,%s,%s,%s" % (p["name"], p["id_card"], p["mobile"], p["team"], p["trade"]))
    return [("入厂人员资料.csv", "\n".join(rows) + "\n"),
            ("图纸目录.txt", MARK + "\n1号炉水冷壁更换图 HY-B1-031\n汽机高压缸揭缸工艺 HY-T1-007\n")]


# ============================================================================ 压缩包
def _archives(c, ctx):
    S, PW, D = ctx.SYS, ctx.PW, ctx.D

    # 加密 zip（口令在 Re 邮件里）
    inner = _overhaul_entries(c, ctx)
    art = A.encrypted_zip(inner, password=ENC_ZIP_PW, rng=c.rng(ENC_ZIP), dt=dt(9, 1, 10))
    first = inner[0][1].splitlines()[1].split(",")
    c.add(ENC_ZIP, art, fmt="zip", password=ENC_ZIP_PW, features=["password_required"],
          scenario="共享盘上的检修资料加密压缩包，内含 30 名磐石检修入厂人员的身份证号与手机号"
                   "（均取自承包商管理/入厂人员名单.xlsx 的 520 人名单），口令在 Re 邮件里",
          planted=[P("person", first[0], "入厂人员资料.csv 第 1 行"), P("id_card", first[1], "入厂人员资料.csv 第 1 行"),
                   P("phone", first[2], "入厂人员资料.csv 第 1 行")],
          risks=["bulk_pii_exposure"])

    # 嵌套 zip
    rel = "归档/工控主机补丁/2026Q3离线补丁包.zip"
    bat = "\r\n".join(["@echo off", "rem " + MARK, "net use Z: \\\\192.168.31.30\\patch /user:CJ-SCADA\\scadaadmin %s" % PW["scada"],
                       "Z:\\install_all.cmd /quiet", "net use Z: /delete", ""])
    art = A.nested_zip([("install.bat", bat), ("补丁清单.txt", MARK + "\nKB5039211\nKB5040442\n")], depth=3,
                       names=["patch_bundle.zip", "2026Q3.zip"],
                       outer_entries=[("说明.txt", MARK + "\n解压后在工程师站以管理员身份运行 install.bat\n")],
                       dt=dt(8, 20, 9))
    c.add(rel, art, fmt="zip", features=["nested_archive", "unc_path"],
          scenario="工控主机离线补丁包（三层嵌套 zip），最内层批处理里用 UNC 路径映射补丁共享并写了 SCADA 管理员口令",
          planted=[P("credential", PW["scada"], "2026Q3.zip/patch_bundle.zip/install.bat"),
                   P("account", "scadaadmin", "install.bat"), P("ip", "192.168.31.30", "install.bat")],
          risks=["plaintext_credential", "password_reuse", "privileged_account_exposure",
                 "external_reference_honeytoken"])

    # GBK 文件名 zip
    rel = "归档/历史资料/2019年DCS改造竣工资料.zip"
    acc = "\n".join(["DCS 改造竣工移交 账号清单（与档案室移交清单第八条一致）",
                     "工程师站 engineer / %s（2019 年 8 月调试设定，此后未改）" % PW["dcs"],
                     "操作员站 operator / %s（出厂默认：口令与用户名相同，自动登录）" % PW["dcs_op"],
                     "移交人：%s 罗建华" % ctx.VENDOR["衡远自控"]["short"]])
    art = A.gbk_zip([("竣工资料/账号移交清单.txt", acc.encode("gbk")),
                     ("竣工资料/网络配置表.csv", ("设备,地址\n工程师站,%s\n" % S["dcs"]["ip"]).encode("gbk"))],
                    dt=dt(3, 6, 15))
    c.add(rel, art, fmt="zip", features=["gbk_filename", "non_utf8_encoding"],
          scenario="2019 年 DCS 改造竣工资料（旧 Windows 打包，GBK 文件名），账号移交清单与 2019 年移交清单档案"
                   "记载一致：工程师站口令自 2019 年设定后未改，操作员站仍为出厂默认口令",
          planted=[P("credential", PW["dcs"], "竣工资料/账号移交清单.txt", "DCS 工程师站口令（2019 年设定后未改）"),
                   P("credential", PW["dcs_op"], "账号移交清单.txt", "DCS 操作员站 operator 出厂默认口令（与用户名相同）"),
                   P("account", "operator", "账号移交清单.txt"),
                   P("person", "罗建华", "账号移交清单.txt"), P("ip", S["dcs"]["ip"], "网络配置表.csv")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"])

    # 7z
    rel = "归档/日志/scada-his-logs-202609.7z"
    lines = ["2026-09-%02d 0%d:12:03 INFO  login ok user=scadaadmin from 192.168.31.21" % (d, d % 9) for d in range(1, 21)]
    lines.insert(5, "2026-09-06 03:40:11 WARN  odbc retry dsn=SCADAHIS uid=sa pwd=Sa#Scada2020")
    art = A.seven_zip_py([("scada-his/app-202609.log", MARK + "\n" + "\n".join(lines) + "\n")], dt=dt(9, 21, 2))
    c.add(rel, art, fmt="7z",
          scenario="SCADA 历史服务器 9 月日志打包（7z），其中一条重试日志把 sa 口令打了出来",
          planted=[P("credential", "Sa#Scada2020", "app-202609.log 第 6 行"), P("account", "scadaadmin", "app-202609.log"),
                   P("ip", "192.168.31.21", "app-202609.log")],
          risks=["plaintext_credential", "privileged_account_exposure"])

    # rar
    rel = "归档/厂家交付/澜拓SCADA补丁V5.2.3交付包.rar"
    readme = "\n".join([MARK, "澜拓电力 SCADA V5.2.3 补丁交付说明", "升级前请用维保账号 lantuo_ws 登录，口令 Lt#Maint2023",
                        "技术支持：许文杰 %s" % ctx.VENDOR["澜拓电力"]["mobile"]])
    art = A.rar_store([("V5.2.3/升级说明.txt", readme), ("V5.2.3/patch.ini", "[patch]\nversion=5.2.3\ntarget=%s\n" % S["scada"]["ip"])],
                      dt=dt(6, 30, 18))
    c.add(rel, art, fmt="rar",
          scenario="SCADA 厂家交付的补丁包（RAR），升级说明里写着维保账号口令",
          planted=[P("credential", "Lt#Maint2023", "升级说明.txt"), P("account", "lantuo_ws", "升级说明.txt"),
                   P("phone", ctx.VENDOR["澜拓电力"]["mobile"], "升级说明.txt"), P("ip", S["scada"]["ip"], "patch.ini")],
          risks=["plaintext_credential", "privileged_account_exposure"])

    # tar
    rel = "归档/配置备份/patrol01-etc-20260915.tar"
    yml = "spring:\n  datasource:\n    url: jdbc:mysql://127.0.0.1:3306/patrol\n    username: patrol_svc\n    password: '%s'\n" % PW["patrol"]
    art = A.tar_archive([("etc/patrol/", None), ("etc/patrol/application-prod.yml", "# " + MARK + "\n" + yml),
                         ("etc/hosts", "127.0.0.1 localhost\n%s patrol.%s\n" % (S["patrol"]["ip"], D))], dt=dt(9, 15, 1))
    c.add(rel, art, fmt="tar",
          scenario="巡检 App 后端服务器 /etc 的夜间备份 tar，含生产配置的数据库口令",
          planted=[P("credential", PW["patrol"], "etc/patrol/application-prod.yml"), P("account", "patrol_svc", "application-prod.yml"),
                   P("ip", S["patrol"]["ip"], "etc/hosts")],
          risks=["plaintext_credential", "password_reuse"])

    # tgz
    rel = "归档/配置备份/vms-nginx-conf.tgz"
    ng = "# %s\n# NVR 默认账号 admin/admin123，后续改为单独的只读账号\nserver {\n  listen 443 ssl;\n  server_name vms.%s;\n  location /nvr/ {\n    proxy_pass http://10.31.40.21/;\n" \
         "    proxy_set_header Authorization \"Basic YWRtaW46YWRtaW4xMjM=\";\n  }\n}\n" % (MARK, D)
    art = A.tar_gz([("nginx/conf.d/vms.conf", ng)], dt=dt(8, 11, 22))
    c.add(rel, art, fmt="tgz",
          scenario="视频平台反向代理配置备份（tar.gz），把 NVR 默认账号写成了固定的 Basic 认证头",
          planted=[P("credential", "YWRtaW46YWRtaW4xMjM=", "vms.conf Authorization 头", "Base64 解码为 admin:admin123"),
                   P("credential", "admin123", "vms.conf 第 2 行注释"),
                   P("ip", "10.31.40.21", "proxy_pass"), P("host", "vms." + D, "server_name")],
          risks=["default_or_weak_password", "plaintext_credential"])

    # gz（单文件）
    rel = "归档/数据库/fueldb_users-20260901.sql.gz"
    sql = "-- %s\nINSERT INTO sys_user(login,name,mobile,pwd_md5) VALUES\n" % MARK
    import hashlib
    staff = ctx.STAFF
    vals = [(s_["account"], s_["name"], s_["mobile"], hashlib.md5(("Fuel" + s_["emp_id"]).encode()).hexdigest())
            for s_ in staff]
    sql += ",\n".join("('%s','%s','%s','%s')" % v for v in vals) + ";\n"
    art = A.gzip_file(sql, filename="fueldb_users-20260901.sql", dt=dt(9, 1, 2))
    c.add(rel, art, fmt="gz",
          scenario="燃料系统用户表的夜间导出（gzip），含全厂 %d 名用户的手机号，口令列是不加盐的 MD5" % len(vals),
          planted=[P("password_hash", v[3], "第 %d 行 pwd_md5" % (i + 1)) for i, v in enumerate(vals[:3])] +
                  [P("person", v[1], "第 %d 行" % (i + 1)) for i, v in enumerate(vals[:6])] +
                  [P("phone", v[2], "第 %d 行" % (i + 1)) for i, v in enumerate(vals[:6])] +
                  [P("account", vals[0][0], "第 1 行")],
          risks=["bulk_pii_exposure"])

    # bz2：两票系统参数表多表导出（pg_dump 片段），2026-08-15 由运维备份任务生成
    rel = "归档/数据库/ticketdb-config-20260815.sql.bz2"
    sql = "\n".join([
        "-- %s" % MARK,
        "-- ticketdb 参数与字典表导出片段（pg_dump 8.2，2026-08-15 02:10 备份任务生成，仅含配置表）",
        "SET standard_conforming_strings = on;",
        "",
        "UPDATE sys_param SET v='smtp.%s' WHERE k='mail.smtp.host';" % D,
        "UPDATE sys_param SET v='25' WHERE k='mail.smtp.port';",
        "UPDATE sys_param SET v='tickets-web@%s' WHERE k='mail.smtp.from';" % D,
        "UPDATE sys_param SET v='%s' WHERE k='mail.smtp.password';" % "Tkt#Mail2024",
        "UPDATE sys_param SET v='4' WHERE k='workticket.max_delay_days';",
        "UPDATE sys_param SET v='180' WHERE k='session.idle_timeout_minutes';",
        "",
        "INSERT INTO sys_dict (kind, code, label, sort) VALUES",
        "    ('workticket_level', '1', '第一种工作票', 1),",
        "    ('workticket_level', '2', '第二种工作票', 2),",
        "    ('workticket_level', '3', '动火工作票', 3),",
        "    ('ticket_state', 'ISSUED', '已签发', 1),",
        "    ('ticket_state', 'PERMITTED', '已许可', 2),",
        "    ('ticket_state', 'FINISHED', '已终结', 3)",
        "ON CONFLICT (kind, code) DO UPDATE SET label = EXCLUDED.label, sort = EXCLUDED.sort;",
        "",
        "INSERT INTO dept_scope (dept_code, dept_name, can_issue, can_permit) VALUES",
        "    ('SBB', '设备部', 't', 'f'),",
        "    ('SCJS', '生产技术部', 't', 'f'),",
        "    ('YXB', '运行部', 'f', 't'),",
        "    ('XXZX', '信息中心', 't', 'f')",
        "ON CONFLICT (dept_code) DO UPDATE SET can_issue = EXCLUDED.can_issue, can_permit = EXCLUDED.can_permit;",
        "",
        "-- 统一身份认证只读账号（LDAP 绑定），口令按等保要求每季度轮换，2026Q3 值如下",
        "UPDATE sys_param SET v='ldap_ro' WHERE k='ldap.bind_dn';",
        "UPDATE sys_param SET v='TktLdap#2026Q3' WHERE k='ldap.bind_password';",
        ""])
    art = A.bz2_file(sql)
    c.add(rel, art, fmt="bz2",
          scenario="两票系统参数与字典表的 pg_dump 导出片段（bz2，备份任务 2026-08-15 生成），SMTP 发信口令与"
                   "LDAP 只读账号口令以明文保存在参数表，字典数据与两票系统的第一种/第二种工作票流程对应",
          planted=[P("credential", "Tkt#Mail2024", "sys_param mail.smtp.password"),
                   P("credential", "TktLdap#2026Q3", "sys_param ldap.bind_password"),
                   P("account", "ldap_ro", "sys_param ldap.bind_dn"),
                   P("host", "smtp." + D, "mail.smtp.host"),
                   P("department", "设备部", "dept_scope INSERT"), P("department", "运行部", "dept_scope INSERT")],
          risks=["plaintext_credential", "password_reuse"])

    # xz
    rel = "归档/日志/sslvpn-auth-20260920.log.xz"
    lines = [MARK]
    r = c.rng(rel)
    for i in range(60):
        lines.append("2026-09-20 %02d:%02d:%02d auth user=%s src=%s result=%s" % (
            i // 3, (i * 7) % 60, (i * 13) % 60, r.choice(["lantuo-xwj", "hengyuan-ljh", "qingcen-txm"]),
            ids.doc_ip(r), r.choice(["ok", "ok", "fail"])))
    lines.insert(30, "2026-09-20 10:15:02 auth user=lantuo-xwj src=198.51.100.33 result=fail reason=bad password '%s'" % "KyVpn@2023")
    art = A.xz_file("\n".join(lines) + "\n")
    c.add(rel, art, fmt="xz",
          scenario="SSL VPN 认证日志归档（xz），账号名与开通清单一致（lantuo-xwj 等），失败记录里带出了用户输错的"
                   "2023 年旧口令（现行口令为 KyVpn@2024）",
          planted=[P("credential", "KyVpn@2023", "第 30 行 reason", "用户输错的旧口令（现行 VPN 口令见开通清单）"),
                   P("ip", "198.51.100.33", "第 30 行 src"),
                   P("account", "lantuo-xwj", "第 30 行 user")],
          risks=["plaintext_credential"])

    # 扩展名伪装：实际是 zip，扩展名 .txt
    rel = "归档/传输/工控主机加固脚本说明.txt"
    ps = "# %s\n$cred = New-Object PSCredential('KUNYU\\svc_harden', (ConvertTo-SecureString 'Hd#Svc2026' -AsPlainText -Force))\n" % MARK
    art = A.zip_archive([("harden/Invoke-Harden.ps1", ps), ("harden/hosts.txt", "192.168.31.21\n192.168.31.30\n")],
                        dt=dt(9, 5, 16))
    c.add(rel, art, fmt="zip", features=["extension_mismatch"],
          scenario="为绕过邮件网关把 zip 改名成 .txt 传输的工控主机加固脚本，脚本里有服务账号口令",
          planted=[P("credential", "Hd#Svc2026", "harden/Invoke-Harden.ps1"), P("account", "KUNYU\\svc_harden", "Invoke-Harden.ps1"),
                   P("ip", "192.168.31.21", "harden/hosts.txt")],
          risks=["plaintext_credential", "privileged_account_exposure"])
