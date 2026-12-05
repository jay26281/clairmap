"""邮件与压缩包（穹翼航空）：口令库通知、加密附件与口令分发、转发嵌套、HTML 邮件、Outlook msg、GBK 周报，
以及各类压缩包和一个扩展名伪装文件。"""
from __future__ import annotations

import base64
import datetime as _dt
import hashlib

from fmtkit import archive as A
from fmtkit import ids
from fmtkit import mail as M
from fmtkit import msg as MSG

from . import ops
from ._util import MARK, P, dt

ENC_ZIP = "归档/C检资料/B-Q306 C检外委进场人员与工卡包（加密）.zip"
ENC_ZIP_PW = "Yw#Zip0802qy"
ENC_MAIL = "邮件/机务工程部/B-Q306 C检进场资料（附件加密）.eml"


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

    # 1. 口令库启用通知
    rel = "邮件/信息技术部/2026-09-01 割接前停用Excel账号台账改用口令库.eml"
    sender = me("冉思远")
    tos = [me(n) for n in ("霍明", "樊静怡", "窦立伟", "谭博文", "苗宇航", "解晴")]
    unc = "\\\\fs01.corp.qiongyi-air.example\\信息技术部\\" + ops.KDBX_PATH.replace("/", "\\")
    body = "\n".join([
        "各位：",
        "",
        "9 月 15 日离港前置机割接要改一批口令，改完的新口令不要再回填到那张隐藏了口令页的 Excel 台账，统一录进 KeePass。",
        "放在部门共享盘（%s），只有信息技术部组有读写权限" % unc,
        "主口令：%s（不转发，每季度更换一次）" % ops.KDBX_PW,
        "",
        "我先录了 AD、堡垒机、离港前置库、订座接口和 ACARS 网关；QAR 译码、常旅客、排班请解晴、谭博文各自补。",
        "台账 Excel 里的口令表请在 9 月 15 日割接结束后删除。",
        "",
        "冉思远",
        "信息技术部 %s" % sender["ext"],
    ])
    art = M.eml(subject="割接前停用 Excel 账号台账，运维口令改进 KeePass", sender=_addr(sender), to=[_addr(s) for s in tos], text=body,
                dt=dt(9, 1, 9, 5), x_mailer=xm)
    c.add(rel, art, fmt="eml", features=["unc_path"],
          scenario=("割接前两周冉思远发给部门六个人的邮件，要大家改完的离港、订座、ACARS 口令只进 KeePass，"
                   "却在同一封信里写了库文件的共享路径和主口令"),
          planted=[P("credential", ops.KDBX_PW, "正文第 3 段", "用于打开 " + ops.KDBX_PATH),
                   P("person", "冉思远", "发件人"), P("email", sender["email"], "From"), P("url", unc, "正文 库文件位置（UNC）")] +
                  [P("email", s["email"], "To") for s in tos[:3]] + [P("phone", sender["ext"], "签名")],
          risks=["plaintext_credential", "privileged_account_exposure", "external_reference_honeytoken"])

    # 2. 给外委维修单位发加密资料包（带附件）
    V = ctx.VENDOR["翼维航空"]
    vmail = "zhuo.wenliang@" + V["domain"]
    sender = me("包俊杰")
    inner = _ccheck_entries(c, ctx)
    att_zip = A.encrypted_zip(inner, password=ENC_ZIP_PW, rng=c.rng("邮件/附件/C检进场资料.zip"), dt=dt(8, 2, 10))
    art = M.eml(subject="B-Q306 C检进场人员与工卡包", sender=_addr(sender), to=("卓文亮", vmail),
                cc=[_addr(me("鲁国强"))],
                text="卓经理：\n\n附件是 B-Q306 C 检贵方进场人员名单和首批工卡包，压缩包已加密，口令另行发送。\n"
                     "8 月 3 日 08:00 飞机进库，请提前一天把人员控制区通行证办好。\n\n包俊杰\n机务工程部 维修控制 %s"
                     % sender["mobile"],
                attachments=[("B-Q306_C检进场资料.zip", att_zip.data, "application/zip")],
                dt=dt(8, 2, 10, 20), x_mailer=xm)
    c.add(ENC_MAIL, art, fmt="eml", features=["attachment", "password_required"], password=ENC_ZIP_PW,
          scenario=("B-Q306 进库前一天上午，包俊杰把翼维进场人员名单和首批工卡包压成加密 zip 发给卓文亮，"
                   "抄送机务工程部部长，正文说口令另发"),
          planted=[P("email", vmail, "To"), P("person", "包俊杰", "发件人"), P("phone", sender["mobile"], "签名"),
                   P("person", "鲁国强", "Cc"), P("email", me("鲁国强")["email"], "Cc"), P("domain", V["domain"], "To 域名")],
          risks=["bulk_pii_exposure"])

    # 3. 口令单独发送，但发给同一收件人且抄送了外委项目群
    rel = "邮件/机务工程部/Re B-Q306 C检资料压缩包口令.eml"
    art = M.eml(subject="Re: B-Q306 C检进场人员与工卡包", sender=_addr(sender), to=("卓文亮", vmail),
                cc=[("翼维航空 C 检项目组", "c-check@" + V["domain"])],
                text="卓经理：\n\n压缩包口令：%s\n机务共享盘上那份（%s）也是这个口令。\n\n包俊杰" % (ENC_ZIP_PW, ENC_ZIP),
                in_reply_to="<bq306-c2-0802@%s>" % D, dt=dt(8, 2, 10, 27), x_mailer=xm)
    c.add(rel, art, fmt="eml",
          scenario=("七分钟后包俊杰回复同一线程补发压缩包口令，收件人还是卓文亮，又多抄送了翼维 C 检项目组的公共邮箱，"
                   "还说机务共享盘那份也是这个口令"),
          planted=[P("credential", ENC_ZIP_PW, "正文",
                     "用于打开 %s；也用于打开 %s 的附件" % (ENC_ZIP, ENC_MAIL)),
                   P("email", "c-check@" + V["domain"], "Cc"), P("email", vmail, "To")],
          risks=["plaintext_credential"])

    # 4. 转发嵌套：托管方来信里写 VPN 账号口令
    YV = ctx.VENDOR["云衡航信"]
    ymail = "dai.mingxuan@" + YV["domain"]
    orig = M.eml(subject="离港割接期间机场 VPN 账号延期申请", sender=(YV["contact"], ymail), to=_addr(me("霍明")),
                 text="霍工：\n\n我司驻场账号 yunheng-dmx 原定 9 月 30 日到期，离港前置机割接后还要保障一个月，申请延期到 10 月 31 日。\n"
                      "账号还在用 8 月 1 日开通邮件里那个 %s，没改过，延期时要不要一起换由贵方定。\n\n%s %s\n%s" % (
                          PW["vpn"], YV["contact"], YV["mobile"], YV["name"]),
                 dt=dt(9, 22, 15, 2), x_mailer="Foxmail 7.2")
    rel = "邮件/信息技术部/Fw 离港割接期间机场VPN账号延期申请.eml"
    art = M.eml(subject="Fw: 离港割接期间机场 VPN 账号延期申请", sender=_addr(me("霍明")), to=_addr(me("冉思远")),
                text="冉部长：云衡航信的延期申请转给您审批，原邮件见附件。\n霍明",
                attachments=[{"filename": "离港割接期间机场VPN账号延期申请.eml", "data": orig,
                              "content_type": "message/rfc822"}],
                dt=dt(9, 22, 15, 40), x_mailer=xm)
    c.add(rel, art, fmt="eml", features=["attachment"],
          scenario=("云衡航信驻场工程师为割接后保障申请把机场 VPN 账号延到 10 月底，霍明把原信作为附件转给冉思远批，"
                   "原信里对方自己写出了还在用的初始口令"),
          planted=[P("credential", PW["vpn"], "内层邮件正文"), P("account", "yunheng-dmx", "内层邮件正文"),
                   P("email", ymail, "内层 From"), P("phone", YV["mobile"], "内层签名"),
                   P("organization", YV["name"], "内层签名")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"])

    # 5. HTML 邮件（外链跟踪像素、蜜标）
    rel = "邮件/综合管理部/【宣传周】一线岗位账号自查与退改签诈骗提醒.eml"
    html = ("<html><body><p>%s</p>"
            "<h2>账号安全宣传周（9 月 21 日—27 日）：分岗位自查安排</h2>"
            "<p>各单位按下面入口完成自查，不需要统一登录：</p>"
            "<ul>"
            "<li>飞行部、客舱服务部：航前准备室终端（EFB 登录页右下角入口），航班前 40 分钟完成；</li>"
            "<li>运行控制中心：放行席内网门户“账号自查”图标，席位交接班时完成；</li>"
            "<li>地面服务部值机、售票岗位：柜台后台浏览器打开 portal 域名的 /selfcheck 页，晚班交接后完成；</li>"
            "<li>机关与保障部门：办公电脑自行完成，结果截图发部门安全员。</li>"
            "</ul>"
            "<h2>顺便提醒：最近冒充航司的退改签诈骗短信又多了</h2>"
            "<p>识别要点三条：一是航班取消类短信一律先看发送号码，官方只认 95 开头短号和 App 推送；"
            "二是“理赔补偿”要先交手续费的，百分之百是诈骗；三是改签只通过官网、App 或原出票渠道办理，"
            "不要点短信里的链接。暑运以来客服中心已接到 31 起旅客被骗求助，值机柜台遇到旅客当场要转账的，"
            "请直接帮旅客拨打机场派出所值班电话。</p>"
            "<p>三季度安全检查在接入设备和自助值机机上查到过 <b>%s</b>、<b>%s</b> 这类口令，"
            "同名号请对照自查页面立即改掉，换季前信息技术部会逐台验证。</p>"
            "<img src='https://canary.example.com/t.gif?id=qy-mail-0921' width='1' height='1'>"
            "<p>综合管理部 骆玉　协办：信息技术部、安全监察部</p></body></html>" % (MARK, PW["net"], PW["kiosk"]))
    art = M.eml(subject="【宣传周】一线岗位账号自查与退改签诈骗提醒", sender=_addr(me("骆玉")),
                to=("全体员工", "all-staff@" + D), html=html, dt=dt(9, 21, 8, 30), x_mailer=xm)
    c.add(rel, art, fmt="eml", features=["external_image"], tags=["mail:html"],
          scenario=("宣传周第一天骆玉给 all-staff 发的 HTML 通知：按飞行、客舱、运控、地服、机关分岗位写自查入口，"
                   "附退改签诈骗短信的三条识别要点，信里有个 1 像素外链图，并把三季度查到的两例弱口令原样贴出来"),
          planted=[P("url", "https://canary.example.com/t.gif?id=qy-mail-0921", "<img> 外链"),
                   P("credential", PW["net"], "正文弱口令举例"), P("credential", PW["kiosk"], "正文弱口令举例"),
                   P("email", "all-staff@" + D, "To"), P("person", "骆玉", "落款")],
          risks=["external_reference_honeytoken", "default_or_weak_password", "password_reuse", "plaintext_credential"])

    # 6. Outlook msg：航材寄售结算确认
    rel = "邮件/航材管理/衡宇航材9月寄售结算确认.msg"
    r = c.rng(rel)
    HV = ctx.VENDOR["衡宇航材"]
    acct, us = ids.bank_card(r, "621226"), ids.uscc(r)
    csv = "\n".join(["件号,名称,消耗数量,结算金额(元)", "QP-52000,主轮刹车组件,4,862400.00",
                     "QP-52013,主轮轮胎,10,318600.00", "QP-52039,液压滤芯,26,41860.00"])
    body = ("舒工：\n\n9 月寄售件消耗结算单见附件，请确认后转财务。\n收款单位：%s\n统一社会信用代码：%s\n"
            "开户行：澜州市临港支行\n账号：%s\n\n%s %s" % (HV["name"], us, acct, HV["contact"], HV["mobile"]))
    art = MSG.msg_file(subject="衡宇航材 9 月寄售结算确认", body=body, sender_name=HV["contact"],
                       sender_email="fan.qiushi@" + HV["domain"],
                       to=[("舒雅", me("舒雅")["email"])], cc=[("冷佳", me("冷佳")["email"])],
                       attachments=[("9月寄售结算明细.csv", csv.encode("utf-8"))], dt=dt(10, 8, 11, 5))
    c.add(rel, art, fmt="msg", features=["attachment"],
          scenario=("衡宇航材范秋实 10 月 8 日发来 9 月刹车组件、轮胎寄售消耗结算单，舒雅存成 .msg 附在付款审批里，"
                   "正文是对方收款账户和信用代码"),
          planted=[P("bank_card", acct, "正文 账号"), P("uscc", us, "正文 信用代码"), P("organization", HV["name"], "正文"),
                   P("phone", HV["mobile"], "签名"), P("email", me("舒雅")["email"], "To")],
          risks=[])

    # 7. GBK 编码的运控值班周报（Foxmail），附件为值班摘录
    rel = "邮件/运行控制/运控值班周报（第30周）.eml"
    log = "\n".join(["运控中心第 30 周值班摘录（7 月 18 日—24 日，按运控内部周序）",
                     "2026-07-18 15:42 澜州云栖机场强对流，地面停止，启动大面积延误预案",
                     "2026-07-18 19:30 QY1215（B-Q312）备降汀州，机组超执勤期调机过夜",
                     "2026-07-18 23:30 全天统计：取消 37 班，备降 6 班，延误超过 4 小时 52 班",
                     "2026-07-18 22:35 ACARS 网关 %s 报文积压 1240 条，云程数据链远程重启路由进程后恢复" % S["acars"]["ip"],
                     "2026-07-19 07:30 B-Q312 新机组汀州置位，回程 QY1216 正常",
                     "2026-07-21 10:05 机场网管核对 %s SNMP 配置" % ctx.DEVICES["apt_rtr"]["name"],
                     "2026-07-22 14:10 换季前第一次燃油政策宣贯，放行席全员参加",
                     "2026-07-24 21:40 周内第二次雷雨预警解除，运行恢复正常"])
    body = "\n".join([
        "祁主任：",
        "第 30 周（7 月 18 日—24 日）运控值班情况汇报如下：",
        "一、运行指标：本周执行航班 1,261 班，始发正常率 78.4%，受 18 日强对流影响较上周下降 9.1 个百分点；",
        "    航班取消 41 班（18 日 37 班），备降 6 班，延误超过 4 小时 52 班。",
        "二、延误原因分类：天气 61%、空管流量控制 22%、公司保障原因 9%、其他 8%。",
        "三、重点事件：18 日 15:42 地面停止持续 3 小时 20 分；ACARS 网关 22:35 报文积压 1,240 条，",
        "    云程数据链远程处理后 23:05 排空；19 日凌晨 B-Q312 调汀州过夜，07:30 新机组置位回程。",
        "四、待办事项：18 日大面积延误复盘材料周一提交运管会；ACARS 积压告警阈值从 800 调到 1,200 的变更单待批；",
        "    排班系统并发锁死的应急解锁流程培训安排在下周二席位会。",
        "附件为本周值班记录摘录。",
        "",
        "商立群",
        "手机 %s" % me("商立群")["mobile"],
    ])
    art = M.eml(subject="运控值班周报（第30周）", sender=_addr(me("商立群")), to=_addr(me("祁振华")), text=body,
                attachments=[{"filename": "值班记录摘录.txt", "data": log.encode("gbk"),
                              "content_type": "text/plain", "charset": "gbk"}],
                charset="gbk", body_encoding="base64", dt=dt(7, 25, 17, 30), x_mailer="Foxmail 7.2")
    c.add(rel, art, fmt="eml", features=["attachment"],
          scenario=("第 30 周值班经理商立群照例用 Foxmail 给祁振华报周运行情况：正文含本周正常率、延误原因分类、"
                   "重点事件与待办，附件值班摘录为 GBK 编码，写着 ACARS 网关地址和机场接入路由器名"),
          planted=[P("person", "商立群", "发件人"), P("phone", me("商立群")["mobile"], "签名"),
                   P("host", ctx.DEVICES["apt_rtr"]["name"], "附件第 7 行"), P("ip", S["acars"]["ip"], "附件第 5 行")],
          risks=[])


def _ccheck_entries(c, ctx):
    r = c.rng(ENC_ZIP)
    rows = ["姓名,身份证号,手机,工种"]
    for _ in range(46):
        rows.append("%s,%s,%s,%s" % (ids.person_name(r), ids.id_card(r), ids.mobile(r),
                                     r.choice(["结构修理", "发动机", "航电", "无损检测", "客舱", "喷漆"])))
    return [("进场人员名单.csv", "\n".join(rows) + "\n"),
            ("首批工卡目录.txt", MARK + "\nQY-C2-0306-0110 机身详细目视检查\nQY-C2-0306-0113 机翼一般目视检查\n"
                                  "QY-C2-0306-0116 起落架润滑\n")]


# ============================================================================ 压缩包
def _archives(c, ctx):
    S, PW, D = ctx.SYS, ctx.PW, ctx.D

    # 加密 zip（口令在 Re 邮件里）
    inner = _ccheck_entries(c, ctx)
    art = A.encrypted_zip(inner, password=ENC_ZIP_PW, rng=c.rng(ENC_ZIP), dt=dt(8, 2, 10))
    first = inner[0][1].splitlines()[1].split(",")
    c.add(ENC_ZIP, art, fmt="zip", password=ENC_ZIP_PW, features=["password_required"],
          scenario=("包俊杰邮件附件的同一份压缩包，另在机务共享盘 C 检目录放了一份，名单里是翼维结构、发动机、"
                   "无损检测等工种 46 人的身份证和手机，加的是老式 ZipCrypto"),
          planted=[P("person", first[0], "进场人员名单.csv 第 1 行"), P("id_card", first[1], "进场人员名单.csv 第 1 行"),
                   P("phone", first[2], "进场人员名单.csv 第 1 行")],
          risks=["bulk_pii_exposure"])

    # 嵌套 zip
    rel = "归档/值机终端补丁/2026Q3柜台终端补丁包.zip"
    bat = "\r\n".join([
        "@echo off",
        "rem " + MARK,
        "rem 2026Q3 柜台终端补丁：CUPPS 客户端 7.4.2 + 行李牌打印机固件 4.12",
        "setlocal enabledelayedexpansion",
        "set LOG=C:\\CUPPS\\patch\\install_%date:~0,4%%date:~5,2%%date:~8,2%.log",
        "if not exist C:\\CUPPS\\patch mkdir C:\\CUPPS\\patch",
        "net use Z: /delete /y >nul 2>&1",
        "net use Z: \\\\%s\\patch /user:LZY-DCSFE\\%s %s >> \"%%LOG%%\"" % (S["dcs"]["ip"], S["dcs"]["admin"], PW["dcs"]),
        "if errorlevel 1 ( echo [ERROR] 挂载前置机共享盘失败，检查 VPN 或专线 >> \"%LOG%\" & exit /b 2 )",
        "echo [%time%] stop CkiClient >> \"%LOG%\"",
        "taskkill /im CkiClient.exe /f >> \"%LOG%\" 2>&1",
        "msiexec /i Z:\\cupps_client_7.4.2.msi /quiet /norestart /l*v \"%LOG%\" ALLUSERS=1",
        "if errorlevel 1 ( echo [ERROR] CUPPS 7.4.2 安装失败，回退 7.3.9 >> \"%LOG%\""
        " & msiexec /i Z:\\cupps_client_7.3.9.msi /quiet >> \"%LOG%\" & net use Z: /delete /y & exit /b 3 )",
        "Z:\\cupps\\tools\\bagtag_fw_update.exe --device BAG-01 --image Z:\\bagtag_printer_fw_4.12.bin --verify >> \"%LOG%\"",
        "copy /y Z:\\config\\CkiClient.ini.template C:\\CUPPS\\CkiClient.ini >> \"%LOG%\"",
        "echo [%time%] done, start CkiClient >> \"%LOG%\"",
        "start \"\" \"C:\\CUPPS\\CkiClient.exe\" /server=%s" % S["dcs"]["ip"],
        "net use Z: /delete /y >> \"%LOG%\"",
        "endlocal",
        "",
    ])
    listing = "\n".join([MARK, "2026Q3 柜台终端补丁清单（窦立伟 8 月 18 日）", "",
                         "cupps_client_7.4.2.msi        CUPPS 客户端 7.4.2（静默安装）",
                         "cupps_client_7.3.9.msi        回退用 7.3.9 安装包",
                         "bagtag_printer_fw_4.12.bin    行李牌打印机固件 4.12",
                         "tools/bagtag_fw_update.exe    固件升级工具（校验后写入）",
                         "config/CkiClient.ini.template 柜台客户端配置模板（前置地址 1521）", "",
                         "安装窗口：各值机岛末班关闭柜台后逐台安装，每个岛先装 1 台验证打印，凌晨 5 点前全部恢复。", ""])
    art = A.nested_zip([("install.bat", bat), ("补丁清单.txt", listing),
                         ("config/CkiClient.ini.template",
                          "[前置机]\r\n地址=%s\r\n端口=1521\r\n服务名=DCSFE\r\n[登录]\r\n自动登录=1\r\n" % S["dcs"]["ip"])],
                       depth=3, names=["cki_patch.zip", "2026Q3.zip"],
                       outer_entries=[("说明.txt", MARK + "\n2026Q3 柜台终端补丁包（三层压缩：说明 → 2026Q3.zip → cki_patch.zip）\n"
                                       "解压后在柜台终端以本地管理员运行 install.bat；每个值机岛先装 1 台验证登机牌与行李牌打印，"
                                       "再批量下发。失败时按 install.bat 里的回退命令恢复 7.3.9，并报离港值班 0573-6630718。\n")],
                       dt=dt(8, 18, 9))
    c.add(rel, art, fmt="zip", features=["nested_archive", "unc_path"],
          scenario=("8 月中旬换 CUPPS 7.4.2 客户端，窦立伟给各值机岛准备的补丁包套了三层压缩，最里面的 install.bat "
                   "先用 dcsadmin 挂前置机共享盘（UNC 路径），停客户端、静默安装、升级行李牌固件并带 7.3.9 回退分支"),
          planted=[P("credential", PW["dcs"], "2026Q3.zip/cki_patch.zip/install.bat"),
                   P("account", S["dcs"]["admin"], "install.bat"), P("ip", S["dcs"]["ip"], "install.bat / CkiClient.ini.template")],
          risks=["plaintext_credential", "password_reuse", "privileged_account_exposure", "external_reference_honeytoken"])

    # GBK 文件名 zip
    rel = "归档/历史资料/2018年机务维修系统上线竣工资料.zip"
    acc = "\n".join([
        "机务维修系统上线竣工移交 账号清单（2018-09-28 移交）",
        "数据库应用账号 %s / %s（MROPRD，工卡读写）" % (S["mro"]["admin"], PW["mro"]),
        "系统超级管理员 mroadmin / Mro@2018（首次登录后应修改，当年未强制）",
        "Web 控制台账号 mroweb / MroWeb#2018（查询专用）",
        "移交人：翼维航空 卓文亮 13958821306    接收：机务工程部 包俊杰",
        "备注：以上账号 2018 年上线后一直沿用，口令轮换按当时合同附件四执行。",
    ])
    csv = "\n".join([
        "设备,地址,用途,责任人",
        "机务库服务器(mro-db01),%s,Oracle MROPRD 主库,信息技术部" % S["mro"]["ip"],
        "机务应用服务器(mro-app01),10.101.40.11,工卡录入 Web,信息技术部",
        "机务应用服务器(mro-app02),10.101.40.12,工卡录入 Web（备）,信息技术部",
        "机务打印终端(LZY-HGR-PT01),10.101.40.51,机库工卡打印,机务工程部",
    ])
    accept_txt = "\n".join([
        "机务维修系统一期 验收意见摘录（验收委员会 2018-09-26）",
        "一、功能验收：工卡管理、NRC 开具、航材领用、适航指令跟踪四个模块通过验收，历史工卡迁移抽检 2,000 张，",
        "    与纸质档案比对差错 3 张（均为录入笔误，已更正）。",
        "二、性能验收：高峰 200 并发工卡录入响应时间 1.8 秒，满足验收标准。",
        "三、遗留事项：航材接口与供应商寄售平台对账功能延期至 2018 年 12 月上线；数据库口令轮换机制由公司",
        "    信息安全部门另行制定（当年未纳入合同）。",
        "验收委员会（代表签字）：机务工程部、运行控制中心、信息技术部、翼维航空。",
    ])
    train_csv = "\n".join([
        "期次,培训对象,人数,日期,讲师",
        "第 1 期,维修控制员,18,2018-08-21,翼维航空",
        "第 2 期,维修控制员,20,2018-08-28,翼维航空",
        "第 3 期,航线维修人员,24,2018-09-04,翼维航空",
        "第 4 期,航线维修人员,26,2018-09-11,翼维航空",
        "第 5 期,航线维修人员,23,2018-09-18,翼维航空",
        "第 6 期,航材管理员,23,2018-09-22,机务工程部",
    ])
    art = A.gbk_zip([("竣工资料/账号移交清单.txt", acc.encode("gbk")),
                     ("竣工资料/服务器清单.csv", csv.encode("gbk")),
                     ("竣工资料/验收意见摘录.txt", accept_txt.encode("gbk")),
                     ("竣工资料/培训签到统计.csv", train_csv.encode("gbk"))],
                    dt=dt(3, 6, 15))
    c.add(rel, art, fmt="zip", features=["gbk_filename", "non_utf8_encoding"],
          scenario=("档案室 3 月把 2018 年机务维修系统上线的竣工电子资料拷到共享盘（账号清单、服务器清单、验收意见摘录、"
                   "培训签到统计），用的是当年 Windows 资源管理器打的压缩包，中文文件名是 GBK，账号清单里的机务库口令"
                   "沿用到现在"),
          planted=[P("credential", PW["mro"], "竣工资料/账号移交清单.txt"), P("credential", "Mro@2018", "账号移交清单.txt"),
                   P("credential", "MroWeb#2018", "账号移交清单.txt"),
                   P("person", "卓文亮", "账号移交清单.txt"), P("phone", "13958821306", "账号移交清单.txt"),
                   P("ip", S["mro"]["ip"], "服务器清单.csv"), P("ip", "10.101.40.11", "服务器清单.csv")],
          risks=["plaintext_credential", "password_reuse", "default_or_weak_password"])

    # 7z
    rel = "归档/日志/qar-decoder-logs-202607.7z"
    r = c.rng(rel)
    dec_host = ctx.SYS["qar"]["host"]           # qar-dec01，译码服务所在主机
    lines = ["%s  INFO  qar-decoder service 4.8.1 on %s (FOQA / SQL Server), config=/etc/qar-decoder/decoder.yaml"
             % (ctx.SYS["qar"]["ip"], dec_host)]
    day_slots = [(1, 7), (2, 9), (3, 8), (4, 10), (5, 7), (6, 9), (7, 11), (8, 8), (9, 10), (10, 9),
                 (11, 12), (12, 9), (13, 10), (14, 11), (15, 9), (16, 10), (17, 12), (18, 10), (19, 11),
                 (20, 9), (21, 10)]
    tails = ctx.FLEET[:12]
    sa_line_inserted = False
    for d, n in day_slots:
        for j in range(n):
            reg = tails[r.randrange(len(tails))]
            hh = r.randrange(1, 24)
            mn = r.randrange(60)
            frames = r.randrange(2800, 4600)
            lines.append("2026-07-%02d %02d:%02d:%02d INFO  decode ok tail=%s flight=QY1%03d frames=%d param_rate=256 wps/sec"
                         % (d, hh, mn, r.randrange(60), reg, 200 + r.randrange(80), frames))
            if r.random() < 0.16:
                lost = r.randrange(3, 21)
                lines.append("2026-07-%02d %02d:%02d:%02d WARN  frame loss detected tail=%s lost=%d (gap %d s), "
                             "re-request uplink via ACARS"
                             % (d, hh, (mn + 1) % 60, r.randrange(60), reg, lost, r.randrange(2, 9)))
                lines.append("2026-07-%02d %02d:%02d:%02d INFO  retry ok tail=%s recovered=%d frames_after=%d"
                             % (d, hh, (mn + 2) % 60, r.randrange(60), reg, lost,
                                frames + r.randrange(10, 400)))
        if d == 7 and not sa_line_inserted:
            lines.append("2026-07-07 03:40:11 WARN  odbc retry dsn=FOQA uid=sa pwd=Sa#Foqa2019")
            sa_line_inserted = True
    lines.append("2026-07-21 23:58:44 INFO  monthly raw archive uploaded to oss://qy-qar-raw-archive/2026/07/, "
                 "files=%d" % (60 + r.randrange(30)))
    lines = [lines[0]] + sorted(lines[1:])          # 时间戳升序，译码记录与丢帧/重试行按时间相邻
    art = A.seven_zip_py([("qar-decoder/decoder-202607.log", MARK + "\n" + "\n".join(lines) + "\n")], dt=dt(8, 1, 2))
    c.add(rel, art, fmt="7z",
          scenario=("星舟数据要分析 7 月几架飞机的译码帧丢失，解晴把 qar-dec01 上译码服务 7 月的运行日志压成 7z 发过去："
                   "每天多次落地译码、帧数随机，其间多条丢帧告警与重试记录，7 日凌晨一条 ODBC 重试记录把 sa 口令打了出来"),
          planted=[P("credential", "Sa#Foqa2019", "decoder-202607.log 7 月 7 日 03:40 行"),
                   P("account", "sa", "decoder-202607.log 7 月 7 日 03:40 行"),
                   P("host", dec_host, "decoder-202607.log 首行服务主机"),
                   P("ip", ctx.SYS["qar"]["ip"], "decoder-202607.log 首行服务地址")],
          risks=["plaintext_credential", "privileged_account_exposure"])

    # rar
    rel = "归档/厂家交付/云衡航信CUPPS客户端7.4.2交付包.rar"
    readme = "\n".join([MARK, "云衡航信 CUPPS 客户端 7.4.2 交付说明", "柜台终端先以 yunheng_ws（口令 Yh#Cupps2023）登录 Windows，卸载 7.3 版后再装 7.4.2",
                        "技术支持：戴明轩 %s" % ctx.VENDOR["云衡航信"]["mobile"]])
    art = A.rar_store([("7.4.2/升级说明.txt", readme),
                       ("7.4.2/cupps.ini", "[frontend]\nhost=%s\nport=7001\n" % S["dcs"]["ip"])], dt=dt(8, 10, 18))
    c.add(rel, art, fmt="rar",
          scenario=("云衡航信 8 月 10 日交付的 CUPPS 7.4.2 客户端安装包是 RAR 格式，随包的升级说明要求先用驻场维护账号"
                   "yunheng_ws 登录柜台再升级，口令直接写在说明里"),
          planted=[P("credential", "Yh#Cupps2023", "升级说明.txt"), P("account", "yunheng_ws", "升级说明.txt"),
                   P("phone", ctx.VENDOR["云衡航信"]["mobile"], "升级说明.txt"), P("ip", S["dcs"]["ip"], "cupps.ini")],
          risks=["plaintext_credential", "privileged_account_exposure"])

    # tar
    rel = "归档/配置备份/baggage01-etc-20260720.tar"
    yml = ("spring:\n  datasource:\n    url: jdbc:mysql://127.0.0.1:3306/bagdb\n    username: %s\n    password: '%s'\n"
           % (S["bag"]["admin"], S["bag"]["pw"]))
    art = A.tar_archive([("etc/baggage/", None), ("etc/baggage/application-prod.yml", "# " + MARK + "\n" + yml),
                         ("etc/hosts", "127.0.0.1 localhost\n%s %s\n" % (S["bag"]["ip"], S["bag"]["host"]))],
                        dt=dt(7, 20, 1))
    c.add(rel, art, fmt="tar",
          scenario=("7 月 20 日行李查询卡顿那天凌晨，baggage01 例行打包的 /etc 目录，里面的生产 Spring 配置带着"
                   "行李库的 bag_admin 口令"),
          planted=[P("credential", S["bag"]["pw"], "etc/baggage/application-prod.yml"),
                   P("account", S["bag"]["admin"], "application-prod.yml"), P("ip", S["bag"]["ip"], "etc/hosts")],
          risks=["plaintext_credential", "password_reuse"])

    # tgz
    rel = "归档/配置备份/fids-nginx-conf.tgz"
    basic = base64.b64encode(b"fidsadmin:fids2019").decode()
    ng = ("# %s\n# 航显后台账号 fidsadmin/fids2019，等离港割接后改成只读账号\nserver {\n  listen 443 ssl;\n"
          "  server_name fids.%s;\n  location /board/ {\n    proxy_pass http://10.101.50.60/;\n"
          "    proxy_set_header Authorization \"Basic %s\";\n  }\n}\n" % (MARK, D, basic))
    art = A.tar_gz([("nginx/conf.d/fids.conf", ng)], dt=dt(8, 11, 22))
    c.add(rel, art, fmt="tgz",
          scenario=("航站楼航显大屏经 nginx 反代取航班数据，8 月 11 日备份的 tgz 里那条 location 把航显后台"
                   "fidsadmin 的账号口令编成 Basic 头写死了，注释里还写了明文"),
          planted=[P("credential", basic, "fids.conf Authorization 头", "Base64 解码为 fidsadmin:fids2019"),
                   P("credential", "fids2019", "fids.conf 第 2 行注释"),
                   P("ip", "10.101.50.60", "proxy_pass"), P("host", "fids." + D, "server_name")],
          risks=["default_or_weak_password", "plaintext_credential", "password_reuse"])

    # gz（单文件）
    rel = "归档/数据库/crewdb_users-20260801.sql.gz"
    sql = "-- %s\nINSERT INTO sys_user(login,name,mobile,pwd_md5) VALUES\n" % MARK
    vals = [(s_["account"], s_["name"], s_["mobile"], hashlib.md5(("Crew" + s_["emp_id"]).encode()).hexdigest())
            for s_ in ctx.STAFF]
    sql += ",\n".join("('%s','%s','%s','%s')" % v for v in vals) + ";\n"
    art = A.gzip_file(sql, filename="crewdb_users-20260801.sql", dt=dt(8, 1, 2))
    c.add(rel, art, fmt="gz",
          scenario=("8 月 1 日凌晨机组排班系统的用户表导出，%d 个用户里有签派、机长、乘务排班员，手机号齐全，"
                    "口令列是直接 MD5 的初始口令（Crew 后面跟工号）" % len(vals)),
          planted=[P("password_hash", v[3], "第 %d 行 pwd_md5" % (i + 1), "明文 Crew%s（md5）" % ctx.STAFF[i]["emp_id"])
                   for i, v in enumerate(vals[:3])] +
                  [P("person", v[1], "第 %d 行" % (i + 1)) for i, v in enumerate(vals[:6])] +
                  [P("phone", v[2], "第 %d 行" % (i + 1)) for i, v in enumerate(vals[:6])] +
                  [P("account", vals[0][0], "第 1 行")],
          risks=["bulk_pii_exposure"])

    # bz2
    rel = "归档/数据库/gssdb-config-20260815.sql.bz2"
    sql = ("-- %s\nUPDATE sys_param SET v='%s' WHERE k='mail.smtp.password';\n"
           "UPDATE sys_param SET v='smtp.%s' WHERE k='mail.smtp.host';\n"
           "UPDATE sys_param SET v='%s' WHERE k='dcs.sync.password';\n" % (MARK, "Gss#Mail2024", D, "Ckiop#2022"))
    art = A.bz2_file(sql)
    c.add(rel, art, fmt="bz2",
          scenario=("地服保障系统 8 月中升级前导出的 sys_param 参数表（bz2），保障任务邮件提醒用的 SMTP 口令和从离港前置"
                   "拉旅客人数用的柜台账号口令都是明文"),
          planted=[P("credential", "Gss#Mail2024", "sys_param mail.smtp.password"), P("host", "smtp." + D, "mail.smtp.host"),
                   P("credential", "Ckiop#2022", "sys_param dcs.sync.password")],
          risks=["plaintext_credential", "password_reuse"])

    # xz
    rel = "归档/日志/avpn-auth-20260816.log.xz"
    r = c.rng(rel)
    recs = []
    t = _dt.datetime(2026, 8, 16, 0, 5, 12)
    for _ in range(60):
        t += _dt.timedelta(minutes=r.randrange(8, 30), seconds=r.randrange(60))
        recs.append((t, "auth user=%s src=%s result=%s" % (
            r.choice(["yiwei-zwl", "yunheng-dmx", "xingzhou-yzq"]), ids.doc_ip(r),
            r.choice(["ok", "ok", "fail"]))))
    fail_t = _dt.datetime(2026, 8, 16, 10, 15, 2)
    recs.append((fail_t, "auth user=yiwei-zwl src=198.51.100.88 result=fail reason=bad password '%s'" % "QyVpn@2023"))
    recs.sort(key=lambda x: x[0])
    lines = [MARK] + ["%s %s" % (ts.strftime("%Y-%m-%d %H:%M:%S"), msg) for ts, msg in recs]
    fail_no = 1 + next(i for i, (ts, _) in enumerate(recs) if ts == fail_t) + 1   # 第 1 行是测试标记
    art = A.xz_file("\n".join(lines) + "\n")
    c.add(rel, art, fmt="xz",
          scenario=("8 月 16 日 C 检第二周机场 VPN 认证日志按天归档成 xz（时间戳升序），卓文亮上午一次失败登录的"
                   "原因字段把他误输的去年初始口令原样带了出来"),
          planted=[P("credential", "QyVpn@2023", "第 %d 行 reason" % fail_no), P("ip", "198.51.100.88", "第 %d 行 src" % fail_no),
                   P("account", "yiwei-zwl", "第 %d 行 user" % fail_no)],
          risks=["plaintext_credential", "default_or_weak_password"])

    # 扩展名伪装：实际是 zip，扩展名 .txt
    rel = "归档/传输/签派终端加固脚本说明.txt"
    ps = "\n".join([
        "# " + MARK,
        "# Invoke-OccHarden.ps1 —— 运控大厅签派终端基线加固（信息技术部 康小雨 2026-09）",
        "# 用法：以 svc_harden 服务账号在管理员 PowerShell 里执行；逐台跑完把结果 CSV 放回共享盘。",
        "param(",
        "    [string]$Computers = 'LZY-OCC-DS01,LZY-OCC-DS02,LZY-OCC-DS03,LZY-OCC-DS04,LZY-OCC-DS05',",
        "    [string]$ReportPath = '\\\\fs02.corp.qiongyi-air.example\\运控中心\\终端加固\\2026Q3'",
        ")",
        "$cred = New-Object PSCredential('QIONGYI\\svc_harden', (ConvertTo-SecureString 'Hd#Occ2026' -AsPlainText -Force))",
        "",
        "function Invoke-Harden([string]$name) {",
        "    Write-Host \"== $name ==\"",
        "    # 1. 屏保锁屏与密码保护（离开席位 5 分钟锁屏）",
        "    $reg = @{",
        "        'HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows\\Control Panel\\Desktop\\ScreenSaveActive' = 1",
        "        'HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows\\Control Panel\\Desktop\\ScreenSaverIsSecure' = 1",
        "        'HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows\\Control Panel\\Desktop\\ScreenSaveTimeOut' = 300",
        "    }",
        "    foreach ($k in $reg.Keys) {",
        "        $v = $reg[$k]",
        "        $leaf = Split-Path $k -Leaf",
        "        Set-RegistryValue -Path (Split-Path $k) -Name $leaf -Value $v",
        "    }",
        "    # 2. 关闭可移动存储写入（放行资料不落盘）",
        "    Set-RegistryValue -Path 'HKLM:\\SYSTEM\\CurrentControlSet\\Control\\StorageDevicePolicies' -Name WriteProtect -Value 1",
        "    # 3. 服务基线：停用 Print Spooler 之外的打印服务依赖、启用审计策略",
        "    auditpol /set /subcategory:'Logon' /success:enable /failure:enable",
        "    auditpol /set /subcategory:'Account Logon' /success:enable /failure:enable",
        "    # 4. 防火墙：只放行运控系统 8443、ACARS 5020 与堡垒机 2222",
        "    netsh advfirewall firewall add rule name='OCC-SOC-8443' dir=out action=allow remoteport=8443 protocol=TCP",
        "    netsh advfirewall firewall add rule name='OCC-ACARS-5020' dir=out action=allow remoteport=5020 protocol=TCP",
        "    netsh advfirewall firewall add rule name='OCC-BASTION-2222' dir=out action=allow remoteport=2222 protocol=TCP",
        "    # 5. 本地管理员组清理：移除历史遗留的机场调试账号",
        "    $members = Get-LocalGroupMember -Group 'Administrators' | Where-Object Name -like '*yunheng*'",
        "    foreach ($m in $members) { Remove-LocalGroupMember -Group 'Administrators' -Member $m.Name }",
        "    return (Get-Service 'CkiAgent' -ErrorAction SilentlyContinue) -ne $null",
        "}",
        "",
        "function Set-RegistryValue([string]$Path, [string]$Name, [object]$Value) {",
        "    if (-not (Test-Path $Path)) { New-Item -Path $Path -Force | Out-Null }",
        "    Set-ItemProperty -Path $Path -Name $Name -Value $Value",
        "}",
        "",
        "$results = foreach ($c in $Computers.Split(',')) {",
        "    $ok = Invoke-Command -ComputerName $c.Trim() -Credential $cred -ScriptBlock ${function:Invoke-Harden}",
        "    [pscustomobject]@{ 终端 = $c.Trim(); 加固完成 = [bool]$ok; 时间 = (Get-Date -Format 'yyyy-MM-dd HH:mm:ss') }",
        "}",
        "$results | Export-Csv -Path (Join-Path $ReportPath 'harden_result.csv') -NoTypeInformation -Encoding UTF8",
        "Write-Host '加固完成，结果已写回共享盘。口令问题联系康小雨（分机 6630233），不要在会话里明文传口令。'",
        "",
    ])
    hosts_txt = "\n".join([
        "# " + MARK,
        "# 运控签派终端本地解析兜底（内网 DNS 抖动时手工维护，勿手工改动注释行）",
        "10.101.30.61    soc.qiongyi-air.example",
        "10.101.30.62    crew.qiongyi-air.example",
        "10.101.30.40    acars-gw01",
        "10.101.10.20    bastion.qiongyi-air.example",
        "",
    ])
    art = A.zip_archive([("harden/Invoke-OccHarden.ps1", ps), ("harden/hosts.txt", hosts_txt),
                         ("harden/加固说明.txt",
                          "# " + MARK + "\n签派终端 2026Q3 基线加固包：锁屏策略、USB 写保护、审计策略、防火墙出站白名单、\n"
                          "本地管理员组清理。逐台执行 Invoke-OccHarden.ps1，结果 CSV 放回运控中心共享盘。\n"
                          "执行账号 svc_harden 由信息技术部口令库保管，脚本内的口令为轮换前的旧值，勿外传。\n")],
                        dt=dt(9, 5, 16))
    c.add(rel, art, fmt="zip", features=["extension_mismatch", "unc_path"],
          scenario=("邮件网关拦带脚本的压缩包，信息技术部给运控大厅签派终端做基线加固时把 zip 改名成说明.txt 发过去，"
                   "里面的 PowerShell 脚本带 svc_harden 服务账号口令、注册表与防火墙加固逻辑，报告回传路径直接写"
                   "了运控中心共享盘的 UNC 地址，hosts.txt 兜底解析五台服务器"),
          planted=[P("credential", "Hd#Occ2026", "harden/Invoke-OccHarden.ps1"),
                   P("account", "QIONGYI\\svc_harden", "Invoke-OccHarden.ps1"),
                   P("ip", "10.101.30.61", "harden/hosts.txt"), P("ip", "10.101.30.40", "harden/hosts.txt"),
                   P("host", "bastion.qiongyi-air.example", "harden/hosts.txt"),
                   P("url", "\\\\fs02.corp.qiongyi-air.example\\运控中心\\终端加固\\2026Q3", "ReportPath 参数（UNC）")],
          risks=["plaintext_credential", "privileged_account_exposure", "external_reference_honeytoken"])
