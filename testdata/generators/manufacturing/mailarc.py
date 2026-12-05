"""邮件与压缩包：口令库启用通知、图纸外发（加密附件 + 口令另发）、转发嵌套、HTML 质量月通知、
Outlook msg 对账单、GBK 编码周报，以及各类压缩包和一个改了扩展名的 zip。"""
from __future__ import annotations

import base64
import hashlib

from fmtkit import archive as A
from fmtkit import ids
from fmtkit import mail as M
from fmtkit import msg as MSG

from . import refs
from ._util import MARK, P, dt

XM = "Microsoft Outlook 16.0"


def _addr(s):
    return (s["name"], s["email"])


def build(c, ctx):
    _mails(c, ctx)
    _archives(c, ctx)


# ============================================================================================ 邮件
def _drawing_attachment(c, ctx):
    """随邮件外发的图纸包（与归档目录里那份内容不同：这是首批 3 张毛坯图）。"""
    rows = ["图号,名称,版本,材质,备注",
            "HJ850-01-001,床身毛坯图,B,HT300,导轨面留量 6mm",
            "HJ850-02-004,立柱毛坯图,A,HT300,内腔筋板按 3D 模型",
            "HJ850-02-011,主轴箱毛坯图,A,QT600-3,首件三坐标全尺寸"]
    note = "\n".join([MARK, "岱衡精密 首批毛坯图（2026-06-15 外发）",
                      "三维模型仅供铸造工艺设计，不得转给第三方模型厂。",
                      "联系人：管思敏 采购部 供应商质量工程师"])
    return [("首批毛坯图清单.csv", "\n".join(rows) + "\n"), ("外发须知.txt", note + "\n")]


def _mails(c, ctx):
    S, PW, D = ctx.SYS, ctx.PW, ctx.D
    me = ctx.person

    # 1. 工程口令库启用通知（主口令写在正文）
    rel = "邮件/设备动力部/2026-09-28 工程口令库启用通知.eml"
    sender = me("季长青")
    tos = [me(n) for n in ("阮俊杰", "应雪峰", "谭思远", "申国栋", "包志刚")]
    unc = "\\\\fs01.%s\\设备动力部\\%s" % (ctx.ORG["ad_fqdn"], refs.KDBX_PATH.split("/", 1)[1].replace("/", "\\"))
    body = "\n".join([
        "各位：",
        "",
        "按工控安全专项检查的整改要求，装配线 PLC、HMI、SCADA 和工业防火墙的工程口令即日起统一放进 KeePass 库，",
        "纸质口令本和 HMI 侧面的贴纸本周五前全部收回销毁。",
        "",
        "库文件：%s" % unc,
        "主口令：%s（只发给本邮件收件人，不要转发到班组群）" % refs.KDBX_PW,
        "",
        "璟拓自动化的远程维保账号也已录入，集成商来现场调试时由阮俊杰从库里取口令，现场改完当天回填。",
        "L2 线 MES 切换期间新增的报工终端账号，请包志刚整理后交阮俊杰补录。",
        "",
        "季长青",
        "设备动力部 %s" % sender["ext"],
    ])
    art = M.eml(subject="装配线 PLC/HMI 工程口令库启用通知", sender=_addr(sender), to=[_addr(s) for s in tos],
                text=body, dt=dt(9, 28, 8, 45), x_mailer=XM)
    c.add(rel, art, fmt="eml", features=["unc_path"],
          scenario="设备动力部部长群发的工程口令库启用通知，正文写了 KeePass 主口令和库文件的共享路径",
          planted=[P("credential", refs.KDBX_PW, "正文第 3 段", "用于打开 " + refs.KDBX_PATH),
                   P("person", "季长青", "发件人"), P("email", sender["email"], "From")] +
                  [P("email", s["email"], "To") for s in tos[:4]] + [P("phone", sender["ext"], "签名")],
          risks=["plaintext_credential", "privileged_account_exposure", "external_reference_honeytoken"])

    # 2. 图纸外发（加密附件）
    V = ctx.VENDOR["岱衡精密"]
    vmail = "lou.guohua@" + V["domain"]
    sq = me("管思敏")
    att = A.encrypted_zip(_drawing_attachment(c, ctx), password=refs.DWG_ZIP_PW, rng=c.rng("邮件/附件/首批毛坯图.zip"),
                          dt=dt(6, 15, 9, 50))
    rel = "邮件/采购部/HJ-VMC850首批毛坯图外发（附件加密）.eml"
    art = M.eml(subject="HJ-VMC850 首批毛坯图及铸造技术要求", sender=_addr(sq), to=(V["contact"], vmail),
                cc=[_addr(me("欧阳清"))],
                text="娄总：\n\n附件是 HJ-VMC850 床身、立柱、主轴箱三张毛坯图和清单，压缩包已加密，口令稍后单独发。\n"
                     "请贵司工艺科 6 月 22 日前反馈浇注方案和分型面建议，样件节点按框架合同执行。\n\n"
                     "管思敏\n采购部 供应商质量工程师 %s" % sq["mobile"],
                attachments=[("HJ-VMC850首批毛坯图.zip", att.data, "application/zip")],
                message_id="<dwg-0615-hj850@%s>" % D, dt=dt(6, 15, 10, 2), x_mailer=XM)
    c.add(rel, art, fmt="eml", features=["attachment", "password_required"], password=refs.DWG_ZIP_PW,
          scenario="采购部 SQE 给铸件供应商外发五轴机型毛坯图的邮件，附件为 ZipCrypto 加密的 zip",
          planted=[P("email", vmail, "To"), P("person", "管思敏", "发件人"), P("phone", sq["mobile"], "签名"),
                   P("person", "欧阳清", "Cc"), P("email", me("欧阳清")["email"], "Cc"),
                   P("person", "娄国华", "正文称呼对应收件人显示名")],
          risks=[])

    # 3. 口令紧接着发给同一个人，还抄送供应商公共邮箱
    rel = "邮件/采购部/Re HJ-VMC850首批毛坯图压缩包口令.eml"
    art = M.eml(subject="Re: HJ-VMC850 首批毛坯图及铸造技术要求", sender=_addr(sq), to=(V["contact"], vmail),
                cc=[("岱衡精密技术科", "jishu@" + V["domain"])],
                text="娄总：\n\n解压口令 %s\n归档目录里整套床身立柱铸件图（%s）用的也是这个口令，技术科同事可以直接打开。\n\n管思敏"
                     % (refs.DWG_ZIP_PW, refs.DWG_ZIP),
                in_reply_to="<dwg-0615-hj850@%s>" % D, dt=dt(6, 15, 10, 9), x_mailer=XM)
    c.add(rel, art, fmt="eml",
          scenario="7 分钟后发出的口令邮件，收件人和加密附件邮件完全相同，并抄送了供应商技术科公共邮箱",
          planted=[P("credential", refs.DWG_ZIP_PW, "正文",
                     "用于打开 %s；也用于打开 邮件/采购部/HJ-VMC850首批毛坯图外发（附件加密）.eml 的附件" % refs.DWG_ZIP),
                   P("email", "jishu@" + V["domain"], "Cc"), P("email", vmail, "To")],
          risks=["plaintext_credential"])

    # 4. 转发嵌套：数控系统厂家来信里写 DNC 管理员口令
    LV = ctx.VENDOR["栎川数控"]
    lmail = "ke.mingliang@" + LV["domain"]
    orig = M.eml(subject="DNC 服务器升级 V6.1 远程协助安排", sender=(LV["contact"], lmail), to=_addr(me("闵晓刚")),
                 text="闵工：\n\n周四晚 20:00 我们远程给 %s 升级到 V6.1，请提前开通向日葵或经堡垒机放行 3389。\n"
                      "登录用现在的管理员 %s / %s，升级完会提示改口令，届时再和您确认新口令。\n"
                      "程序库请先备份到 D:\\NCBACK，升级会重建刀具表索引。\n\n%s %s\n%s" % (
                          S["dnc"]["ip"], S["dnc"]["admin"], S["dnc"]["pw"], LV["contact"], LV["mobile"], LV["name"]),
                 dt=dt(10, 13, 16, 20), x_mailer="Foxmail 7.2")
    rel = "邮件/机加车间/Fw DNC服务器升级V6.1远程协助安排.eml"
    art = M.eml(subject="Fw: DNC 服务器升级 V6.1 远程协助安排", sender=_addr(me("闵晓刚")), to=_addr(me("谭思远")),
                cc=[_addr(me("戚永强"))],
                text="谭工：栎川周四晚要远程升级 DNC，原邮件附上，麻烦按工控远程运维流程在堡垒机上给他们开临时账号。\n闵晓刚",
                attachments=[{"filename": "DNC 服务器升级 V6.1 远程协助安排.eml", "data": orig,
                              "content_type": "message/rfc822"}],
                dt=dt(10, 13, 16, 41), x_mailer=XM)
    c.add(rel, art, fmt="eml", features=["attachment"],
          scenario="机加车间数控程序员把厂家的远程升级来信作为附件转给工控安全工程师，内层邮件写着 DNC 管理员口令",
          planted=[P("credential", S["dnc"]["pw"], "内层邮件正文"), P("account", S["dnc"]["admin"], "内层邮件正文"),
                   P("ip", S["dnc"]["ip"], "内层邮件正文"), P("email", lmail, "内层 From"),
                   P("phone", LV["mobile"], "内层签名"), P("organization", LV["name"], "内层签名")],
          risks=["plaintext_credential", "privileged_account_exposure", "password_reuse"])

    # 5. HTML 质量月通知（外链跟踪像素）
    rel = "邮件/质量部/2026质量月活动与整机扫码追溯通知.eml"
    qms = "https://%s/trace/scan" % S["qms"]["host"]
    html = ("<html><body><p>%s</p><h2>2026 年质量月：整机扫码追溯全覆盖</h2>"
            "<p>9 月起所有出厂整机须在总装下线、整机调试、包装三个节点扫码，未扫码的整机 QMS 不放行发运。</p>"
            "<p>扫码入口：<a href='%s'>QMS 追溯扫码页</a>。班组暂未开通个人账号的，先用质量部公共账号 "
            "<b>qms_quality</b> / <b>Quality#2026</b> 登录，10 月 15 日后停用。</p>"
            "<p>质量月期间每周五公布各线扫码完整率，低于 98%% 的班组扣当月质量分。</p>"
            "<img src='https://canary.example.com/t.gif?id=hj-quality-month-0901' width='1' height='1'>"
            "<p>质量部 施美玲</p></body></html>" % (MARK, qms))
    art = M.eml(subject="【质量月】整机扫码追溯全覆盖要求", sender=_addr(me("施美玲")),
                to=("制造系统全体", "mfg-all@" + D), html=html, dt=dt(9, 1, 8, 10), x_mailer=XM)
    c.add(rel, art, fmt="eml", features=["external_image"], tags=["mail:html"],
          scenario="质量部群发的 HTML 质量月通知，嵌了外链跟踪像素，还把班组临时用的 QMS 公共账号口令写进了正文",
          planted=[P("url", "https://canary.example.com/t.gif?id=hj-quality-month-0901", "<img> 外链"),
                   P("credential", "Quality#2026", "正文第 2 段"), P("account", "qms_quality", "正文第 2 段"),
                   P("url", qms, "扫码入口链接"), P("email", "mfg-all@" + D, "To"), P("person", "施美玲", "落款")],
          risks=["external_reference_honeytoken", "plaintext_credential", "password_reuse"])

    # 6. Outlook msg：鸿屹传动 9 月对账（信用代码 / 收款账号 / SRM 账号与画像一致）
    rel = "邮件/采购部/鸿屹传动9月对账确认.msg"
    r = c.rng(rel)
    HV = ctx.VENDOR["鸿屹传动"]
    acct, us = HV["account"], HV["uscc"]
    csv = "\n".join(["入库单号,物料编码,名称,数量,含税金额(元)",
                     "RK2609-0117,7105-0032,滚珠丝杠 R40-10 L=1150,12,86400.00",
                     "RK2609-0142,7110-0018,直线导轨 HGH35 L=1380,24,103680.00",
                     "RK2609-0205,7105-0047,滚珠丝杠 R32-10 L=720,8,31360.00"])
    body = ("霍主管：\n\n9 月对账单见附件，三笔入库合计 221440.00 元，请核对后安排付款。\n"
            "收款单位：%s\n统一社会信用代码：%s\n开户行：%s\n账号：%s\n\n"
            "另：SRM 上我司账号 %s 还是初始口令，登录后没有提示修改，麻烦信息部看一下。\n\n%s %s"
            % (HV["name"], us, HV["bank"], acct, HV["srm"], HV["contact"], HV["mobile"]))
    art = MSG.msg_file(subject="鸿屹传动 9 月对账确认", body=body, sender_name=HV["contact"],
                       sender_email="jia.lijun@" + HV["domain"],
                       to=[("霍玉婷", me("霍玉婷")["email"])], cc=[("郜敏", me("郜敏")["email"])],
                       attachments=[("9月对账明细.csv", csv.encode("utf-8"))], dt=dt(10, 8, 14, 25))
    c.add(rel, art, fmt="msg", features=["attachment"],
          scenario="鸿屹传动 10 月 8 日发来的丝杠导轨 9 月对账，霍玉婷转存为 msg 附在付款申请后面；对方顺带反映 SRM 账号还是初始口令，正文里有收款账号和信用代码",
          planted=[P("bank_card", acct, "正文 账号"), P("uscc", us, "正文 信用代码"), P("organization", HV["name"], "正文"),
                   P("phone", HV["mobile"], "签名"), P("email", me("霍玉婷")["email"], "To"),
                   P("account", HV["srm"], "正文 SRM 账号")],
          risks=[])

    # 7. GBK 编码的 L2 线切换周报（Foxmail）
    rel = "邮件/装配车间/L2卧加线MES切换第1周情况.eml"
    log = "\n".join(["09-22 07:50 包志刚 L2-ST01 报工终端无法登录，域账号 l2-st01 被锁，涂小川解锁",
                     "09-23 10:12 L2-ST06 刀库装配工位扫码枪离线，%s 上看到网关重连 4 次" % S["opcua"]["host"],
                     "09-24 15:30 整机 H500-26077 拧紧数据缺 2 条，PLC %s 补传后正常" % "192.168.71.65",
                     "09-26 09:05 璟拓 邬建中 远程修改 ST09 节拍参数，事后补单"])
    bz = me("包志刚")
    art = M.eml(subject="L2 卧加线 MES 切换第 1 周情况", sender=_addr(bz), to=_addr(me("栾德胜")),
                cc=[_addr(me("闫晓峰"))],
                text="栾主任：切换第一周问题记录见附件，报工终端和扫码问题已基本处理。\n包志刚\n手机 %s" % bz["mobile"],
                attachments=[("切换问题记录.txt", log.encode("gbk"), "text/plain; charset=gbk")],
                charset="gbk", body_encoding="base64", dt=dt(9, 27, 17, 40), x_mailer="Foxmail 7.2")
    c.add(rel, art, fmt="eml", features=["attachment"],
          scenario="L2 线班长用 Foxmail 发的 GBK 编码切换周报，附件记录了终端账号、数采网关和 PLC 地址",
          planted=[P("person", "包志刚", "发件人"), P("phone", bz["mobile"], "签名"),
                   P("account", "l2-st01", "附件第 1 行"), P("host", S["opcua"]["host"], "附件第 2 行"),
                   P("ip", "192.168.71.65", "附件第 3 行"), P("person", "邬建中", "附件第 4 行")],
          risks=[])


# ============================================================================================ 压缩包
def _archives(c, ctx):
    S, PW, D = ctx.SYS, ctx.PW, ctx.D
    V = ctx.VENDOR

    # 加密 zip：整套床身立柱铸件图纸（口令在 Re 邮件里）
    r = c.rng(refs.DWG_ZIP)
    reg = ["外发日期,图号,接收单位,接收人,手机,用途"]
    recv = [("娄国华", V["岱衡精密"]["mobile"])] + [(ids.person_name(r), ids.mobile(r)) for _ in range(9)]
    for i, (n, m) in enumerate(recv):
        reg.append("2026-06-%02d,HJ850-0%d-%03d,岱衡精密,%s,%s,%s" % (
            15 + i // 2, 1 + i % 2, 1 + 3 * i, n, m, r.choice(["铸造工艺设计", "木模制作", "砂芯设计"])))
    inner = [("外发登记.csv", "\n".join(reg) + "\n"),
             ("图纸目录.txt", MARK + "\nHJ850-01-001 床身毛坯图 B 版\nHJ850-01-007 床身精加工图 A 版\n"
                              "HJ850-02-004 立柱毛坯图 A 版\nHJ850-02-019 立柱导轨面加工图 A 版\n")]
    art = A.encrypted_zip(inner, password=refs.DWG_ZIP_PW, rng=r, dt=dt(6, 15, 9, 40))
    pl_zip = []
    for i, (n, m) in enumerate(recv):
        pl_zip += [P("person", n, "外发登记.csv 第 %d 行" % (i + 1)), P("phone", m, "外发登记.csv 第 %d 行" % (i + 1))]
    pl_zip.append(P("organization", "岱衡精密", "外发登记.csv 接收单位"))
    c.add(refs.DWG_ZIP, art, fmt="zip", password=refs.DWG_ZIP_PW, features=["password_required"],
          scenario="PLM 外发中心上线前从共享盘直接外发的床身立柱铸件图纸包（加密 zip），内含外发登记和接收人手机号",
          planted=pl_zip, risks=["bulk_pii_exposure"])

    # 三层嵌套 zip：L1 线 PLC 程序升级包
    rel = "归档/L1线PLC程序升级/2026-04 L1主控PLC程序升级包.zip"
    bat = "\r\n".join(["@echo off", "rem " + MARK,
                       "net use P: \\\\hj-eng01\\plc_bak /user:HENGJUN\\svc_engbak %s" % "Svc#EngBak2020",
                       "xcopy /e /y P:\\L1\\2026-04\\*.* D:\\Projects\\L1_MAIN\\",
                       "echo 项目口令 %s，下载前在编程软件里输入" % S["plc"]["pw"],
                       "net use P: /delete", ""])
    art = A.nested_zip([("restore_project.bat", bat),
                        ("版本说明.txt", MARK + "\nL1_MAIN V3.4.2 2026-04-18\n新增 ST05 拧紧轴扭矩上传\n")],
                       depth=3, names=["L1_MAIN_V342.zip", "plc_upgrade_0418.zip"],
                       outer_entries=[("先读我.txt", MARK + "\n在 L1 工程师站以本地管理员身份运行最内层的批处理\n")],
                       dt=dt(4, 18, 21))
    c.add(rel, art, fmt="zip", features=["nested_archive", "unc_path"],
          scenario="璟拓自动化交付的 L1 线主控 PLC 程序升级包（三层嵌套 zip），最内层批处理写着工程共享账号口令和 PLC 项目口令",
          planted=[P("credential", "Svc#EngBak2020", "plc_upgrade_0418.zip/L1_MAIN_V342.zip/restore_project.bat"),
                   P("credential", S["plc"]["pw"], "restore_project.bat 第 5 行"),
                   P("account", "HENGJUN\\svc_engbak", "restore_project.bat"), P("host", "hj-eng01", "restore_project.bat")],
          risks=["plaintext_credential", "password_reuse", "privileged_account_exposure", "external_reference_honeytoken"])

    # GBK 文件名 zip：2018 年 DNC 联网验收资料
    rel = "归档/历史资料/2018年机加车间DNC联网验收资料.zip"
    acc = "\n".join(["机加车间 DNC 联网验收 账号移交", "DNC 服务器管理员 %s / %s" % (S["dnc"]["admin"], S["dnc"]["pw"]),
                     "机床 FTP 统一账号 cncftp / Cnc@2018（当时 23 台机床共用）",
                     "移交人：%s %s" % (V["栎川数控"]["short"], V["栎川数控"]["contact"])])
    net = "机床,控制系统,地址\nJJ-CNC01,栎川 LC-9M,192.168.71.101\nJJ-CNC02,栎川 LC-9M,192.168.71.102\nJJ-CNC11,栎川 LC-9H,192.168.71.111\n"
    art = A.gbk_zip([("验收资料/账号移交.txt", acc.encode("gbk")), ("验收资料/机床地址表.csv", net.encode("gbk"))],
                    dt=dt(3, 2, 14))
    c.add(rel, art, fmt="zip", features=["gbk_filename", "non_utf8_encoding"],
          scenario="2018 年 DNC 联网项目的验收资料（旧 Windows 打包，GBK 文件名），移交的管理员口令和机床 FTP 口令一直沿用",
          planted=[P("credential", S["dnc"]["pw"], "验收资料/账号移交.txt"), P("credential", "Cnc@2018", "账号移交.txt"),
                   P("account", "cncftp", "账号移交.txt"), P("person", "柯明亮", "账号移交.txt"),
                   P("ip", "192.168.71.101", "机床地址表.csv")],
          risks=["plaintext_credential", "password_reuse", "default_or_weak_password"])

    # 7z：视觉工位日志
    rel = "归档/日志/视觉工位ST03日志-202610.7z"
    vis = S["vision"]
    lines = ["2026-10-%02d %02d:0%d:14 INFO  inspect sn=V850-%05d holes=24 result=%s" % (
        d, 7 + d % 12, d % 10, 26100 + d * 3, "OK" if d % 6 else "NG") for d in range(1, 26)]
    lines.insert(9, "2026-10-09 23:10:52 WARN  ftp upload retry host=10.71.30.20 user=visftp pass=VisFtp#2025")
    art = A.seven_zip_py([("st03/vision-202610.log", MARK + "\n" + "\n".join(lines) + "\n"),
                          ("st03/station.ini", "[station]\nname=%s\nip=%s\n" % (vis["host"], vis["ip"]))],
                         dt=dt(10, 31, 23))
    c.add(rel, art, fmt="7z",
          scenario="澈视智能视觉检测工位 10 月日志打包（7z），一条图片上传重试日志把 FTP 口令打了出来",
          planted=[P("credential", "VisFtp#2025", "vision-202610.log 第 10 行"), P("account", "visftp", "vision-202610.log"),
                   P("ip", vis["ip"], "station.ini"), P("host", vis["host"], "station.ini")],
          risks=["plaintext_credential"])

    # rar：视觉程序交付包
    rel = "归档/厂家交付/澈视ST03视觉程序V2.3交付包.rar"
    cv = V["澈视智能"]
    readme = "\n".join([MARK, "澈视智能 ST03 主轴箱孔位检测程序 V2.3 交付说明",
                        "安装后用出厂账号 admin / %s 登录配置界面，标定完成前不要改口令，便于我方远程复核" % PW["vision"],
                        "现场调试：%s %s" % (cv["contact"], cv["mobile"])])
    art = A.rar_store([("V2.3/交付说明.txt", readme),
                       ("V2.3/deploy.ini", "[deploy]\nversion=2.3.0\ntarget=%s\ncamera=GigE-01\n" % vis["ip"])],
                      dt=dt(8, 6, 17))
    c.add(rel, art, fmt="rar",
          scenario="视觉检测厂家交付的程序包（RAR），交付说明里要求保留出厂弱口令",
          planted=[P("credential", PW["vision"], "交付说明.txt"), P("account", "admin", "交付说明.txt"),
                   P("phone", cv["mobile"], "交付说明.txt"), P("person", cv["contact"], "交付说明.txt"),
                   P("ip", vis["ip"], "deploy.ini")],
          risks=["default_or_weak_password", "plaintext_credential", "password_reuse"])

    # tar：数采网关 /etc 备份
    rel = "归档/配置备份/hj-opcua-gw01-etc-20261020.tar"
    op = S["opcua"]
    cfg = ("# %s\n[upstream]\nendpoint = opc.tcp://%s:4840\nsecurity = Basic256Sha256\nusername = %s\npassword = %s\n"
           "[downstream]\ntdengine = %s:6030\n" % (MARK, op["ip"], op["admin"], op["pw"], S["iot"]["ip"]))
    art = A.tar_archive([("etc/hjgw/", None), ("etc/hjgw/collector.conf", cfg),
                         ("etc/hosts", "127.0.0.1 localhost\n%s %s\n%s iot.%s\n" % (op["office_ip"], op["host"], S["iot"]["ip"], D))],
                        dt=dt(10, 20, 2))
    c.add(rel, art, fmt="tar",
          scenario="OPC UA 数采网关 /etc 的夜间备份 tar，采集账号口令明文写在 collector.conf",
          planted=[P("credential", op["pw"], "etc/hjgw/collector.conf"), P("account", op["admin"], "collector.conf"),
                   P("ip", op["ip"], "collector.conf endpoint"), P("ip", op["office_ip"], "etc/hosts")],
          risks=["plaintext_credential", "password_reuse"])

    # tgz：SRM 门户 Nginx 配置备份（upstream / TLS / 限流 / 日志 / 门户与运维后台分流）
    rel = "归档/配置备份/srm-nginx-conf.tgz"
    basic = base64.b64encode(("%s:%s" % (S["srm"]["admin"], PW["srm"])).encode()).decode()
    ng = ("# %s\nupstream srm_web {\n  server %s:8080 max_fails=3 fail_timeout=15s;\n  keepalive 16;\n}\n"
          "limit_req_zone $binary_remote_addr zone=srm_login:10m rate=5r/s;\n"
          "log_format srm_main '$remote_addr - $remote_user [$time_local] \"$request\" $status $body_bytes_sent "
          "\"$http_referer\" \"$http_user_agent\" rt=$request_time';\n"
          "server {\n  listen 443 ssl http2;\n  server_name %s;\n"
          "  ssl_certificate /etc/nginx/ssl/srm-fullchain.pem;\n  ssl_certificate_key /etc/nginx/ssl/srm-portal.key;\n"
          "  ssl_protocols TLSv1.2 TLSv1.3;\n  ssl_ciphers HIGH:!aNULL:!MD5;\n  ssl_session_cache shared:SRM:10m;\n"
          "  access_log /var/log/nginx/srm.access.log srm_main;\n"
          "  add_header Strict-Transport-Security \"max-age=31536000\" always;\n"
          "  location / {\n    proxy_pass http://srm_web;\n    proxy_set_header X-Real-IP $remote_addr;\n"
          "    proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;\n"
          "    proxy_http_version 1.1;\n    proxy_set_header Connection \"\";\n  }\n"
          "  location = /api/v1/login {\n    limit_req zone=srm_login burst=3 nodelay;\n"
          "    proxy_pass http://srm_web;\n  }\n"
          "  location /ops/ {\n    allow 10.71.10.0/24;\n    deny all;\n"
          "    proxy_pass http://srm_web/ops/;\n"
          "    proxy_set_header Authorization \"Basic %s\";\n  }\n"
          "  location /static/ {\n    expires 7d;\n    root /var/www/srm;\n  }\n}\n"
          % (MARK, S["srm"]["ip"], S["srm"]["host"], basic))
    art = A.tar_gz([("nginx/conf.d/srm.conf", ng), ("nginx/nginx.conf",
                      "# %s\nuser nginx;\nworker_processes auto;\nerror_log /var/log/nginx/error.log warn;\n"
                      "events { worker_connections 2048; }\nhttp { include /etc/nginx/conf.d/*.conf; }\n" % MARK)],
                   dt=dt(7, 30, 22))
    c.add(rel, art, fmt="tgz",
          scenario="SRM 门户 Nginx 配置备份（tar.gz）：upstream、TLS 参数、登录接口限流、访问日志格式、供应商门户与 "
                   "/ops/ 运维后台分流都在 srm.conf，运维后台账号写成了固定的 Basic 认证头",
          planted=[P("credential", basic, "srm.conf /ops/ Authorization 头", "Base64 解码为 %s:%s" % (S["srm"]["admin"], PW["srm"])),
                   P("host", S["srm"]["host"], "server_name"), P("ip", S["srm"]["ip"], "upstream server"),
                   P("cidr", "10.71.10.0/24", "/ops/ allow 网段")],
          risks=["plaintext_credential", "privileged_account_exposure"])

    # gz：MES 用户表导出
    rel = "归档/数据库/mes_sys_user-20260918.sql.gz"
    staff = ctx.STAFF
    vals = [(s_["account"], s_["name"], s_["mobile"], s_["emp_id"],
             hashlib.md5(("Mes" + s_["emp_id"][-4:]).encode()).hexdigest()) for s_ in staff]
    sql = "-- %s\n-- MES V4.2 切换前用户表备份\nINSERT INTO mes_sys_user(login_name,real_name,mobile,emp_no,pwd) VALUES\n" % MARK
    sql += ",\n".join("('%s','%s','%s','%s','%s')" % v for v in vals) + ";\n"
    art = A.gzip_file(sql, filename="mes_sys_user-20260918.sql", dt=dt(9, 18, 23, 30))
    c.add(rel, art, fmt="gz",
          scenario="MES 切换前夜导出的用户表（gzip），%d 名员工的手机号和工号齐全，口令列是不加盐的 MD5" % len(vals),
          planted=[P("password_hash", v[4], "第 %d 行 pwd" % (i + 1)) for i, v in enumerate(vals[:3])] +
                  [P("person", v[1], "第 %d 行" % (i + 1)) for i, v in enumerate(vals[4:10])] +
                  [P("phone", v[2], "第 %d 行" % (i + 5)) for i, v in enumerate(vals[4:10])] +
                  [P("account", vals[1][0], "第 2 行")],
          risks=["bulk_pii_exposure"])

    # bz2：QMS 系统参数表导出（表结构 + 全量 INSERT，含追溯阈值 / 放行规则 / 发信与回调参数）
    rel = "归档/数据库/qms-sys-param-20261012.sql.bz2"
    params = [
        ("trace.scan.interval.minutes", "30", "整机扫码节点扫描周期"),
        ("trace.keypart.rules", "主轴单元,刀库,转台,数控系统", "强制追溯的关键件类别"),
        ("trace.missing.allow.release", "false", "追溯链缺失时是否允许放行"),
        ("faqr.defer.hours", "72", "首件检验记录归档延迟小时数"),
        ("release.qa.sign.required", "true", "整机放行是否需质量部签字"),
        ("release.rework.max.count", "2", "同台整机返修次数上限"),
        ("iqc.concession.auto.approve", "false", "让步接收是否自动审批"),
        ("scan.completeness.warn.rate", "0.98", "扫码完整率预警阈值"),
        ("oee.downtime.grain.minutes", "5", "停机原因录入最小粒度"),
        ("mail.smtp.host", "smtp." + D, "通知发信服务器"),
        ("mail.smtp.port", "25", "发信端口"),
        ("mail.smtp.user", "qms-notice@" + D, "发信账号"),
        ("mail.smtp.password", "QmsMail#2026", "发信口令"),
        ("mes.callback.url", "https://mes.hengjun-equip.example/api/v4/trace/callback", "MES 追溯回调地址"),
        ("mes.callback.token", "qms-mes-4e19c7b02a", "MES 回调令牌"),
        ("wms.sync.batch.size", "200", "WMS 批次同步批量"),
        ("attachment.max.mb", "20", "检验报告附件上限"),
        ("session.idle.timeout.minutes", "15", "会话空闲超时"),
    ]
    sql = "-- %s\n-- QMS 追溯库 sys_param 参数表导出（宁佳慧 2026-10-12，供演示环境初始化）\n" \
          "CREATE TABLE sys_param (k varchar(64) PRIMARY KEY, v varchar(256) NOT NULL, remark varchar(256));\n" % MARK
    sql += "INSERT INTO sys_param (k, v, remark) VALUES\n"
    sql += ",\n".join("('%s', '%s', '%s')" % p_ for p_ in params) + ";\n"
    art = A.bz2_file(sql)
    c.add(rel, art, fmt="bz2",
          scenario="QMS 追溯库 sys_param 参数表导出（bz2，宁佳慧 2026-10-12 为 HJ-VMC850 演示环境初始化导出），"
                   "18 条参数含追溯阈值、放行规则，发信口令和 MES 回调令牌明文保存",
          planted=[P("credential", "QmsMail#2026", "mail.smtp.password"), P("credential", "qms-mes-4e19c7b02a", "mes.callback.token"),
                   P("email", "qms-notice@" + D, "mail.smtp.user"), P("host", "smtp." + D, "mail.smtp.host"),
                   P("url", "https://mes.hengjun-equip.example/api/v4/trace/callback", "mes.callback.url")],
          risks=["plaintext_credential", "password_reuse"])

    # xz：工程师站审计日志
    rel = "归档/日志/L1工程师站审计-202610.log.xz"
    r = c.rng(rel)
    lines = [MARK]
    for i in range(80):
        lines.append("2026-10-%02d %02d:%02d:%02d ENG-L1 project=L1_MAIN op=%s user=%s src=192.168.71.%d" % (
            1 + i // 4, 8 + i % 10, (i * 7) % 60, (i * 11) % 60, r.choice(["open", "online", "download", "compare"]),
            r.choice(["ruan.junjie", "jt_wujz", "jt_wujz"]), 230 + i % 8))
    lines.insert(41, "2026-10-11 22:47:05 ENG-L1 project=L1_MAIN op=unlock user=jt_wujz src=192.168.71.233 "
                     "result=fail detail=\"wrong project password 'L1plc#2019'\"")
    art = A.xz_file("\n".join(lines) + "\n")
    c.add(rel, art, fmt="xz",
          scenario="L1 线工程师站 10 月操作审计日志（xz），一条解锁失败记录带出了集成商输入的旧项目口令",
          planted=[P("credential", "L1plc#2019", "第 42 行 detail"), P("account", "jt_wujz", "第 42 行 user"),
                   P("ip", "192.168.71.233", "第 42 行 src")],
          risks=["plaintext_credential"])

    # 扩展名伪装：zip 改名 .txt
    rel = "归档/传输/HMI画面工程备份说明.txt"
    cfg = ("; %s\n[runtime]\nstation=L2-ST01\nplc=192.168.71.65\nuser=Engineer\npassword=%s\nsecurity_level=3\n"
           % (MARK, PW["hmi"]))
    art = A.zip_archive([("L2-HMI-01/runtime.ini", cfg),
                         ("L2-HMI-01/alarm_text.csv", "id,text\n101,ST01 夹紧未到位\n102,ST01 光栅被遮挡\n")],
                        dt=dt(9, 30, 18))
    c.add(rel, art, fmt="zip", features=["extension_mismatch"],
          scenario="为通过邮件网关把 HMI 工程导出包改名成 .txt 传给集成商，runtime.ini 里有工程师级口令",
          planted=[P("credential", PW["hmi"], "L2-HMI-01/runtime.ini"), P("account", "Engineer", "runtime.ini"),
                   P("ip", "192.168.71.65", "runtime.ini")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"])
