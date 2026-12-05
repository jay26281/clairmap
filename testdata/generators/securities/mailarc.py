"""邮件与压缩包：口令库启用、量化客户开户资料加密外发、口令另发、厂家来信转发、HTML 告知邮件、Outlook msg，
以及各类压缩包和一个扩展名伪装文件。"""
from __future__ import annotations

import hashlib

from fmtkit import archive as A
from fmtkit import ids
from fmtkit import mail as M
from fmtkit import msg as MSG

from ._util import ENC_ZIP, ENC_ZIP_PW, KDBX_PATH, KDBX_PW, MARK, P, dt


def _addr(s):
    return (s["name"], s["email"])


def build(c, ctx):
    _mails(c, ctx)
    _archives(c, ctx)


def _open_entries(c, ctx):
    """量化客户开户资料：机构信息（USCC 与画像一致）、授权交易人身份证、联系方式。"""
    r = c.rng(ENC_ZIP)
    rows = ["机构名称,统一社会信用代码,授权交易人,身份证号,手机,资金账号"]
    for cl in ctx.QUANT_CLIENTS:
        for k in range(3):
            rows.append("%s,%s,%s,%s,%s,%s" % (cl["name"], cl["uscc"], ids.person_name(r), ids.id_card(r),
                                               ids.mobile(r), cl["fund_acct"]))
    note = "\n".join([MARK, "量化客户开户资料清单（机构业务部 韶华 2026-10-09）",
                      "1. 营业执照副本扫描件、法定代表人身份证复印件、授权委托书原件扫描",
                      "2. 程序化交易报告表、交易终端出口地址白名单申请", "3. 风险测评问卷（机构版）"])
    return [("开户资料/授权交易人信息.csv", "\n".join(rows) + "\n"), ("开户资料/资料清单.txt", note + "\n")]


# ============================================================================ 邮件
def _mails(c, ctx):
    S, PW, D = ctx.SYS, ctx.PW, ctx.D
    me = ctx.person
    xm = "Microsoft Outlook 16.0"
    fs = "\\\\fs01.corp.chengguan-sec.example\\" + KDBX_PATH.replace("/", "\\")

    # 1. 口令库启用通知
    rel = "邮件/信息技术部/2026-09-28 交易运维口令库启用通知.eml"
    sender = me("程立衡")
    tos = [me(n) for n in ("岳峻", "闻晓舟", "聂一鸣", "庞朗", "裘佳宁")]
    body = "\n".join([
        "岳峻、晓舟、一鸣、庞朗、佳宁：",
        "",
        "按《新一代集中交易系统上线切换方案（V2.3）》第四节切换步骤与指挥部纪律的账号管控要求，",
        "交易运维组从今天起停用《交易系统账号权限台账.xlsx》，",
        "集中交易 sys、报盘网关、三方存管前置、域管理员和堡垒机 root 已全部录入 KeePass，按交易核心 / 存管前置 / 报盘分组。",
        "10 月 17 日切换指挥部开始值守后，任何口令变更都先在库里改、再在值班日志登记，盘中不改报盘与存管口令。",
        "",
        "库文件放在部门共享盘：%s" % fs,
        "打开口令：%s（切换完成、跟踪期结束后由我统一更换）" % KDBX_PW,
        "",
        "Excel 台账 10 月 9 日由庞朗粉碎删除，请各位不要再留本地副本。",
        "",
        "程立衡",
        "信息技术部总经理  分机 %s" % sender["ext"],
    ])
    art = M.eml(subject="交易运维口令库启用通知", sender=_addr(sender), to=[_addr(s) for s in tos], text=body,
                dt=dt(9, 28, 9, 40), x_mailer=xm)
    c.add(rel, art, fmt="eml", features=["unc_path"],
          scenario="切换前三周程立衡要求交易运维组停用 Excel 口令台账，发给五名组员的启用邮件把 KeePass 打开口令和共享盘位置一并写明",
          planted=[P("credential", KDBX_PW, "正文 打开口令 行", "用于打开 " + KDBX_PATH),
                   P("person", "程立衡", "发件人"), P("email", sender["email"], "From")] +
                  [P("email", s["email"], "To") for s in tos[:3]] + [P("phone", sender["ext"], "签名")],
          risks=["plaintext_credential", "privileged_account_exposure", "external_reference_honeytoken"])

    # 2. 开户资料加密附件
    cl = ctx.QUANT_CLIENTS[0]
    cmail = "ke.mingche@chengquan-quant.example"
    sender = me("韶华")
    att = A.encrypted_zip(_open_entries(c, ctx), password=ENC_ZIP_PW, rng=c.rng("邮件/附件/开户资料.zip"),
                          dt=dt(10, 9, 10))
    rel = "邮件/机构业务部/量化客户开户资料复核（附件加密）.eml"
    art = M.eml(subject="量化客户开户资料复核", sender=_addr(sender), to=(cl["contact"], cmail),
                cc=[_addr(me("董思远"))],
                text="柯总：\n\n附件是贵司及另外三家量化客户的开户资料汇总，请帮忙核对授权交易人信息。压缩包已加密，口令另发。\n"
                     "请在 10 月 12 日前回复确认。\n\n韶华\n机构业务部 %s" % sender["mobile"],
                attachments=[("量化客户开户资料.zip", att.data, "application/zip")], dt=dt(10, 9, 10, 15), x_mailer=xm)
    art2 = art
    c.add(rel, art, fmt="eml", features=["attachment", "password_required"], password=ENC_ZIP_PW,
          scenario="机构客户经理韶华把四家量化客户的开户资料加密后发给其中一家客户核对，附件是 ZipCrypto 加密 zip",
          planted=[P("email", cmail, "To"), P("person", "韶华", "发件人"), P("phone", sender["mobile"], "签名"),
                   P("person", "董思远", "Cc"), P("email", me("董思远")["email"], "Cc")],
          risks=["bulk_pii_exposure"])

    # 3. 口令另发（In-Reply-To 与原邮件 Message-ID 同线程）
    rel = "邮件/机构业务部/Re 量化客户开户资料复核.eml"
    art = M.eml(subject="Re: 量化客户开户资料复核", sender=_addr(sender), to=(cl["contact"], cmail),
                cc=[("澄泉量化交易部", "trading@chengquan-quant.example")],
                text="柯总：\n\n刚才那封的资料包解压用 %s 。包里另外三家机构的授权交易人信息请核对完贵司部分后删除，"
                     "程序化交易报告表请按交易所模板盖章回传。\n我这边留档在 %s ，同一个口令。\n\n韶华\n机构业务部" % (ENC_ZIP_PW, ENC_ZIP),
                in_reply_to=art2.meta["message_id"], dt=dt(10, 9, 10, 21), x_mailer=xm)
    c.add(rel, art, fmt="eml",
          scenario="韶华在同一线程里回复了资料包的解压口令，收件人仍是澄泉量化的柯总，还顺手抄送了对方交易部的公共信箱",
          planted=[P("credential", ENC_ZIP_PW, "正文",
                     "用于打开 %s；也用于打开 邮件/机构业务部/量化客户开户资料复核（附件加密）.eml 的附件" % ENC_ZIP),
                   P("email", "trading@chengquan-quant.example", "Cc"), P("email", cmail, "To")],
          risks=["plaintext_credential"])

    # 4. 转发嵌套：恒朔金融来信
    HV = ctx.VENDOR["恒朔金融"]
    hmail = "wu.hongda@" + HV["domain"]
    orig = M.eml(subject="新柜台切换支持账号延期申请", sender=(HV["contact"], hmail), to=_addr(me("裘佳宁")),
                 text="裘工好：\n\n切换后遗留的三个问题（两融负债利息日终计提偏差、银证转账冲正回报、柜台债 T+0 回款）"
                      "还在跟踪，原定 11 月 30 日回收的保障账号 hs-wuhd 想再保留到 12 月 31 日，仍只走堡垒机。\n"
                      "目前登录用的还是贵司开通时下发的 %s，没改过；如延期需要换口令，请短信发我。\n\n%s %s\n%s 柜台实施组" % (
                          PW["vpn"], HV["contact"], HV["mobile"], HV["name"]),
                 dt=dt(11, 20, 14, 2), x_mailer="Foxmail 7.2")
    rel = "邮件/信息技术部/Fw 新柜台切换支持账号延期申请.eml"
    art = M.eml(subject="Fw: 新柜台切换支持账号延期申请", sender=_addr(me("裘佳宁")), to=_addr(me("程立衡")),
                text="程总：恒朔要把保障账号延到年底，理由是三个切换遗留问题。按第三方账号管理办法需要您签批，来信原文附后。\n"
                     "另：来信提到账号仍用首发口令，我建议批准的同时强制改密。\n裘佳宁（信息安全岗）",
                attachments=[{"filename": "新柜台切换支持账号延期申请.eml", "data": orig, "content_type": "message/rfc822"}],
                dt=dt(11, 20, 14, 35), x_mailer=xm)
    c.add(rel, art, fmt="eml", features=["attachment"],
          scenario="恒朔金融想把切换保障账号留到年底跟踪遗留问题，裘佳宁把来信原样附进 Fw 邮件请程立衡签批，来信承认仍在用首发口令",
          planted=[P("credential", PW["vpn"], "内层邮件正文"), P("account", "hs-wuhd", "内层邮件正文"),
                   P("email", hmail, "内层 From"), P("phone", HV["mobile"], "内层签名"),
                   P("organization", HV["name"], "内层签名")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"])

    # 5. HTML 邮件（外链图片、蜜标）
    rel = "邮件/经纪业务总部/【重要】新一代集中交易系统上线营业部准备事项.eml"
    html = ("<html><body><p>%s</p><h2>新一代集中交易系统上线：营业部准备事项</h2>"
            "<p>请各营业部于 10 月 16 日前登录 <a href='https://portal.%s/cutover/branch'>准备事项确认页</a> 逐项确认。</p>"
            "<p>上线当日柜台终端临时统一使用柜员号 <b>guitai</b>、口令 <b>Gt123456</b> 登录验证，验证后立即改回个人柜员号。</p>"
            "<img src='https://canary.example.com/t.gif?id=cgsec-mail-1012' width='1' height='1'>"
            "<p>经纪业务总部 包振宇</p></body></html>" % (MARK, D))
    art = M.eml(subject="【重要】新一代集中交易系统上线营业部准备事项", sender=_addr(me("包振宇")),
                to=("全体营业部负责人", "branch-heads@" + D), html=html, dt=dt(10, 12, 8, 30), x_mailer=xm)
    c.add(rel, art, fmt="eml", features=["external_image"], tags=["mail:html"],
          scenario="经纪业务总部群发营业部负责人的 HTML 通知邮件，嵌了外链跟踪像素，还写出了柜台公共柜员口令",
          planted=[P("url", "https://canary.example.com/t.gif?id=cgsec-mail-1012", "<img> 外链"),
                   P("credential", "Gt123456", "正文第 2 段"), P("account", "guitai", "正文第 2 段"),
                   P("email", "branch-heads@" + D, "To"), P("person", "包振宇", "落款")],
          risks=["external_reference_honeytoken", "default_or_weak_password", "password_reuse",
                 "plaintext_credential"])

    # 6. Outlook msg：东港数据中心托管费结算
    rel = "邮件/办公室/东港数据中心10月托管费结算确认.msg"
    r = c.rng(rel)
    V = ctx.VENDOR["东港数据中心"]
    acct, us = V["bank_acct"], ids.uscc(r)
    csv = "\n".join(["项目,数量,单价(元/月),金额(元)", "机柜 B07,1,18600,18600", "机柜 B08,1,18600,18600",
                     "交易所行情接入跳线,4,800,3200", "临时上架服务（切换周末）,1,6600,6600"])
    body = ("季主任您好：\n\n10 月机柜租金及行情跳线、临时上架费用合计 47,000 元，明细见附件（按交易所行情跳线实际开通 4 条计）；"
            "年度合同项下的电力与值守服务费按季度结算，Q4 账单 12 月初另发。\n"
            "确认无误后请于 11 月 10 日前付款，发票随款项到账后寄出。\n\n"
            "收款户名：%s\n统一社会信用代码：%s\n开户行：%s\n收款账号：%s\n\n"
            "东港数据中心 客户经理 %s\n手机 %s" % (V["name"], us, V["bank_branch"], acct, V["contact"], V["mobile"]))
    art = MSG.msg_file(subject="东港数据中心 10 月托管服务费结算确认", body=body, sender_name=V["contact"],
                       sender_email="puyang.lin@" + V["domain"],
                       to=[("季明哲", me("季明哲")["email"])], cc=[("言欢", me("言欢")["email"])],
                       attachments=[("10月托管费明细.csv", csv.encode("utf-8"))], dt=dt(11, 3, 11, 5))
    c.add(rel, art, fmt="msg", features=["attachment"],
          scenario="东港数据中心客户经理发来 10 月机柜租金与跳线费用的对账（明细合计与正文一致），办公室季明哲用 Outlook 另存成 msg 交财务付款，"
                   "收款账户与年度租用合同一致",
          planted=[P("bank_card", acct, "正文 账号"), P("uscc", us, "正文 信用代码"), P("organization", V["name"], "正文"),
                   P("phone", V["mobile"], "签名"), P("email", me("季明哲")["email"], "To")],
          risks=[])

    # 7. GBK 编码的营业部周报（Foxmail），附件为客诉摘录
    rel = "邮件/经纪业务总部/营业部客户服务周报（第43周）.eml"
    log = "\n".join(["10-19 09:31 观澜路营业部 客户反映新 App 登录提示交易密码错误，已指导重置",
                     "10-19 10:05 临江大道营业部 银证转账失败 3 笔，鹭洲银行前置 %s 超时" % ctx.BANKS[1]["front"],
                     "10-20 14:20 东港金融港营业部 两融客户询问折算率调整，已解释",
                     "处理指引：https://portal.%s/kb/app-login-reset" % D])
    art = M.eml(subject="营业部客户服务周报（第43周）", sender=_addr(me("甘露")), to=_addr(me("包振宇")),
                text="包总：本周营业部客户服务情况见附件，切换后首周客诉 41 起，均已处理。\n甘露\n手机 %s" % me("甘露")["mobile"],
                attachments=[{"filename": "客诉摘录.txt", "data": log.encode("gbk"), "content_type": "text/plain",
                              "charset": "gbk"}],
                charset="gbk", body_encoding="base64", dt=dt(10, 23, 17, 30), x_mailer="Foxmail 7.2")
    c.add(rel, art, fmt="eml", features=["attachment"],
          scenario="经纪业务总部甘露用 Foxmail 发的 GBK 编码营业部客服周报，附件摘录了切换首周的客诉",
          planted=[P("person", "甘露", "发件人"), P("phone", me("甘露")["mobile"], "签名"),
                   P("ip", ctx.BANKS[1]["front"], "附件第 2 行"),
                   P("url", "https://portal.%s/kb/app-login-reset" % D, "附件第 4 行")],
          risks=[])


# ============================================================================ 压缩包
def _archives(c, ctx):
    S, PW, D = ctx.SYS, ctx.PW, ctx.D

    inner = _open_entries(c, ctx)
    art = A.encrypted_zip(inner, password=ENC_ZIP_PW, rng=c.rng(ENC_ZIP), dt=dt(10, 9, 10))
    first = inner[0][1].splitlines()[1].split(",")
    c.add(ENC_ZIP, art, fmt="zip", password=ENC_ZIP_PW, features=["password_required"],
          scenario="机构业务部为量化客户程序化交易报备汇总的开户资料包，ZipCrypto 加密后留档在共享盘，四家机构 12 名授权交易人的证件号和手机都在里面",
          planted=[P("person", first[2], "授权交易人信息.csv 第 1 行"), P("id_card", first[3], "授权交易人信息.csv 第 1 行"),
                   P("phone", first[4], "授权交易人信息.csv 第 1 行"), P("uscc", first[1], "授权交易人信息.csv 第 1 行")],
          risks=["bulk_pii_exposure"])

    # 嵌套 zip
    rel = "归档/切换部署/新柜台批处理部署包.zip"
    bat = "\r\n".join(["@echo off", "rem " + MARK,
                       "net use Q: \\\\fs01.corp.chengguan-sec.example\\jzjy2$ /user:CGSEC\\svc_deploy Dep#Jzjy2026",
                       "sqlplus %s/%s@JZJYDB @Q:\\batch\\install_batch.sql" % (S["jzjy"]["admin"], PW["jzjy"]),
                       "net use Q: /delete", ""])
    art = A.nested_zip([("deploy_batch.bat", bat), ("批处理清单.txt", MARK + "\nBATCH_EOD_FUND\nBATCH_EOD_MARGIN\n")], depth=3,
                       names=["batch_bundle.zip", "jzjy2-batch-1016.zip"],
                       outer_entries=[("部署说明.txt", MARK + "\n在批处理服务器以管理员身份运行 deploy_batch.bat\n")],
                       dt=dt(10, 16, 18))
    c.add(rel, art, fmt="zip", features=["nested_archive", "unc_path"],
          scenario="恒朔金融切换前一天交付的新柜台批处理部署包（三层嵌套 zip），部署说明里带共享盘 UNC 路径，最内层批处理写着部署账号和集中交易库口令",
          planted=[P("credential", "Dep#Jzjy2026", "jzjy2-batch-1016.zip/batch_bundle.zip/deploy_batch.bat"),
                   P("credential", PW["jzjy"], "deploy_batch.bat sqlplus 行"), P("account", "CGSEC\\svc_deploy", "deploy_batch.bat")],
          risks=["plaintext_credential", "password_reuse", "external_reference_honeytoken"])

    # GBK 文件名 zip
    rel = "归档/历史资料/2014年集中交易系统投产资料.zip"
    acc = "\n".join(["集中交易系统（2014 版）投产移交：数据库与应用账号",
                     "主库 sys：JzSys#Ora2019    ← 2019-03-21 等保整改轮换后补记，2014 年投产时的 sys 口令已作废",
                     "柜台应用连库账号：%s / %s（委托、清算批处理共用）" % (S["jzjy"]["admin"], PW["jzjy"]),
                     "    ← 2023-12-02 口令专项治理轮换后补记，投产口令 Jz#Ora14Cg 已作废",
                     "移交：%s 邬宏达    接收：信息技术部 交易运维组    与纸质移交清单（档案 CGZQ-YS-2014-09）一致" %
                     ctx.VENDOR["恒朔金融"]["short"]])
    art = A.gbk_zip([("投产资料/账号移交清单.txt", acc.encode("gbk")),
                     ("投产资料/服务器清单.csv", ("主机,地址\n集中交易主库,%s\n" % S["jzjy"]["ip"]).encode("gbk"))],
                    dt=dt(2, 26, 15))
    c.add(rel, art, fmt="zip", features=["gbk_filename", "non_utf8_encoding"],
          scenario="老集中交易系统 2014 年投产时恒朔金融移交的资料，用当年的 Windows 压缩工具打成 GBK 文件名包，"
                   "清单里 sys 与应用账号口令分别注明 2019、2023 两次轮换补记，与纸质移交清单同源",
          planted=[P("credential", "JzSys#Ora2019", "投产资料/账号移交清单.txt"), P("credential", PW["jzjy"], "账号移交清单.txt"),
                   P("credential", "Jz#Ora14Cg", "账号移交清单.txt 补记行", "2014 年投产口令（已作废）"),
                   P("account", "sys", "账号移交清单.txt"), P("person", "邬宏达", "账号移交清单.txt"),
                   P("ip", S["jzjy"]["ip"], "服务器清单.csv")],
          risks=["plaintext_credential", "password_reuse", "privileged_account_exposure"])

    # 7z
    rel = "归档/日志/otc-app-logs-202609.7z"
    lines = ["2026-09-%02d 0%d:20:13 INFO  login ok user=otc_admin from 10.51.50.20" % (d, d % 9) for d in range(1, 21)]
    lines.insert(5, "2026-09-06 02:40:11 WARN  ta sync retry url=https://ta.hengshuo-fintech.example appsecret=ta-otc-9c41e7d2b8a35f06")
    art = A.seven_zip_py([("otc/app-202609.log", MARK + "\n" + "\n".join(lines) + "\n")], dt=dt(9, 21, 2))
    c.add(rel, art, fmt="7z",
          scenario="OTC 柜台 9 月应用日志打包（7z），一条 TA 同步重试日志把应用密钥打了出来",
          planted=[P("credential", "ta-otc-9c41e7d2b8a35f06", "app-202609.log 第 6 行"), P("account", "otc_admin", "app-202609.log"),
                   P("ip", "10.51.50.20", "app-202609.log")],
          risks=["plaintext_credential", "password_reuse"])

    # rar
    rel = "归档/厂家交付/澜岳行情网关V3.6.1升级包.rar"
    readme = "\n".join([MARK, "澜岳网络 行情网关 V3.6.1 升级说明",
                        "适用：东港所 L2 逐笔行情组播接入；本版修复集合竞价阶段组播重传请求丢失",
                        "升级窗口：闭市 15:30 以后，先把行情切到备用网关，再以维护账号 lanyue_fe（口令 Ly#Colo2025）登录主网关",
                        "升级后用回放工具核对 9:15-9:25 快照与交易所测试数据一致",
                        "技术支持：阙子安 %s" % ctx.VENDOR["澜岳网络"]["mobile"]])
    art = A.rar_store([("V3.6.1/升级说明.txt", readme), ("V3.6.1/upgrade.ini", "[upgrade]\nversion=3.6.1\ntarget=%s\n" % S["hq"]["ip"])],
                      dt=dt(5, 30, 18))
    c.add(rel, art, fmt="rar",
          scenario="澜岳网络 5 月底随行情网关修复版本发来的 RAR 包，升级说明要求闭市后用厂家维护账号登录主网关，账号口令直接写在步骤里",
          planted=[P("credential", "Ly#Colo2025", "升级说明.txt"), P("account", "lanyue_fe", "升级说明.txt"),
                   P("phone", ctx.VENDOR["澜岳网络"]["mobile"], "升级说明.txt"), P("ip", S["hq"]["ip"], "upgrade.ini")],
          risks=["plaintext_credential"])

    # tar
    rel = "归档/配置备份/sdx-api01-etc-20261015.tar"
    yml = ("spring:\n  datasource:\n    url: jdbc:mysql://10.51.40.72:3306/sdx\n    username: %s\n    password: '%s'\n"
           % (S["sdx"]["admin"], S["sdx"]["pw"]))
    art = A.tar_archive([("etc/sdx/", None), ("etc/sdx/application-prod.yml", "# " + MARK + "\n" + yml),
                         ("etc/hosts", "127.0.0.1 localhost\n%s %s\n" % (S["sdx"]["ip"], S["sdx"]["host"]))], dt=dt(10, 15, 1))
    c.add(rel, art, fmt="tar",
          scenario="切换周凌晨 1 点 cron 给适当性管理接口机 sdx-api01 打的 /etc 包，Spring 生产配置里留着适当性库账号口令",
          planted=[P("credential", S["sdx"]["pw"], "etc/sdx/application-prod.yml"), P("account", S["sdx"]["admin"], "application-prod.yml"),
                   P("ip", S["sdx"]["ip"], "etc/hosts")],
          risks=["plaintext_credential", "password_reuse", "privileged_account_exposure"])

    # tgz
    rel = "归档/配置备份/kvm-proxy-nginx.tgz"
    ng = ("# %s\n# 东港托管机房 带外 KVM 汇聚：盘前 8:45 巡检报盘机控制台用，免去逐台登录\n"
          "# KVM 账号仍为出厂 admin/admin123，澜岳网络称改了会让带外告警推送失效，待机房统一处理\n"
          "upstream colo_kvm01 {\n  server 10.51.60.201:443;\n}\n\nserver {\n  listen 8443 ssl;\n"
          "  server_name kvm.colo.%s;\n  allow 10.51.50.0/24;\n  deny all;\n\n  location /bp-dg01/console/ {\n"
          "    proxy_pass https://colo_kvm01/;\n    proxy_ssl_verify off;\n"
          "    proxy_set_header Authorization \"Basic YWRtaW46YWRtaW4xMjM=\";\n  }\n}\n" % (MARK, D))
    art = A.tar_gz([("nginx/conf.d/kvm.conf", ng)], dt=dt(3, 11, 22))
    c.add(rel, art, fmt="tgz",
          scenario="为了盘前巡检报盘机控制台不用逐台输口令，托管机房 KVM 汇聚代理把出厂账号编码后写死在请求头里，这是它的配置备份",
          planted=[P("credential", "YWRtaW46YWRtaW4xMjM=", "kvm.conf Authorization 头", "Base64 解码为 admin:admin123"),
                   P("credential", PW["kvm"], "kvm.conf 第 3 行注释"),
                   P("ip", "10.51.60.201", "upstream colo_kvm01"), P("host", "kvm.colo." + D, "server_name")],
          risks=["default_or_weak_password", "plaintext_credential", "password_reuse"])

    # gz
    rel = "归档/数据库/sdx_staff-20261001.sql.gz"
    sql = "-- %s\nINSERT INTO sys_staff(login,name,mobile,pwd_md5) VALUES\n" % MARK
    vals = [(s_["account"], s_["name"], s_["mobile"], hashlib.md5(("Cg" + s_["emp_id"]).encode()).hexdigest())
            for s_ in ctx.STAFF]
    sql += ",\n".join("('%s','%s','%s','%s')" % v for v in vals) + ";\n"
    art = A.gzip_file(sql, filename="sdx_staff-20261001.sql", dt=dt(10, 1, 2))
    c.add(rel, art, fmt="gz",
          scenario="适当性管理系统 sys_staff 表 10 月 1 日的 mysqldump 片段，%d 名员工的登录名和手机都在，pwd_md5 列按“Cg+工号”初始化后多数人没改" % len(vals),
          planted=[P("password_hash", v[3], "第 %d 行 pwd_md5" % (i + 1)) for i, v in enumerate(vals[:3])] +
                  [P("person", v[1], "第 %d 行" % (i + 1)) for i, v in enumerate(vals[:6])] +
                  [P("phone", v[2], "第 %d 行" % (i + 1)) for i, v in enumerate(vals[:6])] +
                  [P("account", vals[0][0], "第 1 行")],
          risks=["bulk_pii_exposure"])

    # bz2
    rel = "归档/数据库/jgbs-param-20260815.sql.bz2"
    sql = ("-- %s\nUPDATE t_param SET v='%s' WHERE k='etl.source.password';\n"
           "UPDATE t_param SET v='sftp.luting-data.example' WHERE k='vendor.sftp.host';\n"
           "UPDATE t_param SET v='LtSftp#2026' WHERE k='vendor.sftp.password';\n" % (MARK, PW["report"]))
    art = A.bz2_file(sql)
    c.add(rel, art, fmt="bz2",
          scenario="监管报送平台参数表导出（bz2），ETL 源库口令和厂家 SFTP 口令都以明文保存",
          planted=[P("credential", PW["report"], "t_param etl.source.password"),
                   P("credential", "LtSftp#2026", "t_param vendor.sftp.password"),
                   P("host", "sftp.luting-data.example", "vendor.sftp.host")],
          risks=["plaintext_credential", "password_reuse"])

    # xz
    rel = "归档/日志/sslvpn-auth-20261018.log.xz"
    lines = [MARK]
    r = c.rng(rel)
    for i in range(60):
        ok = r.choice([True, True, False])
        lines.append("Oct 18 %02d:%02d:%02d cg-sslvpn01 sslvpnd[2213]: %s user=%s client=%s vip=%s realm=vendor" % (
            i // 3, (i * 7) % 60, (i * 13) % 60, "AUTH_OK " if ok else "AUTH_FAIL",
            r.choice(["hs-wuhd", "ly-quezian", "mz-guilf"]), ids.doc_ip(r), "10.51.200.%d" % (20 + i) if ok else "-"))
    lines.insert(30, "Oct 18 03:15:02 cg-sslvpn01 sslvpnd[2213]: AUTH_FAIL user=hs-wuhd client=198.51.100.88 vip=- "
                     "realm=vendor msg=\"local password mismatch, input='%s'\"" % "Hsjr@2025")
    art = A.xz_file("\n".join(lines) + "\n")
    c.add(rel, art, fmt="xz",
          scenario="10 月 18 日凌晨新柜台切换时 VPN 网关的认证日志，恒朔金融工程师三点多连输旧口令，网关调试级别把输入值记进了失败消息",
          planted=[P("credential", "Hsjr@2025", "第 30 行 msg"), P("ip", "198.51.100.88", "第 30 行 client"),
                   P("account", "hs-wuhd", "第 30 行 user")],
          risks=["plaintext_credential", "default_or_weak_password"])

    # 扩展名伪装
    rel = "归档/传输/报盘机加固脚本说明.txt"
    ps = ("# %s\n# 报盘机加固：关 SMBv1、禁 Guest、只留到交易所前置的静态路由；只能在闭市 15:30 以后执行\n"
          "$svc = 'CGSEC\\svc_harden'\n$pwd = 'Hd#Bp2026'\n"
          "foreach ($h in Get-Content .\\hosts.txt) {\n"
          "    winrs -r:$h -u:$svc -p:$pwd powershell -NoProfile -File C:\\CGSEC\\harden\\Harden-Bp.ps1\n"
          "    Write-Host \"$h 加固完成，请在值班日志登记\"\n}\n" % MARK)
    art = A.zip_archive([("harden/Invoke-Harden.ps1", ps), ("harden/hosts.txt", "10.51.60.11\n10.51.60.13\n")],
                        dt=dt(9, 5, 16))
    c.add(rel, art, fmt="zip", features=["extension_mismatch"],
          scenario="托管机房报盘机只收值班邮箱里的文本附件，聂一鸣把加固脚本压缩包改成 .txt 发过去，脚本用 winrs 循环登录时带着服务账号口令",
          planted=[P("credential", "Hd#Bp2026", "harden/Invoke-Harden.ps1"), P("account", "CGSEC\\svc_harden", "Invoke-Harden.ps1"),
                   P("ip", "10.51.60.13", "harden/hosts.txt")],
          risks=["plaintext_credential"])
