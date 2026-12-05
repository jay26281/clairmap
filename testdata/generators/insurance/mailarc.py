"""邮件与压缩包：口令库通知、再保理赔摊回资料（加密附件与口令邮件）、医疗直连账号续期转发、
HTML 自查通知、再保账单 msg、电销周报（GBK），以及各类压缩包和一个扩展名伪装文件。"""
from __future__ import annotations

import base64
import hashlib

from fmtkit import archive as A
from fmtkit import ids
from fmtkit import mail as M
from fmtkit import msg as MSG

from ._util import KDBX_PATH, KDBX_PW, MARK, P, dt

ENC_ZIP = "理赔部/再保摊回/2026年三季度重疾理赔摊回资料（加密）.zip"
ENC_ZIP_PW = "LpTh#0915zip"
ATT_EML = "邮件/理赔部/三季度重疾理赔摊回资料（附件加密）.eml"

DISEASES = ["恶性肿瘤（甲状腺）", "急性心肌梗塞", "脑中风后遗症", "恶性肿瘤（肺）", "终末期肾病", "严重慢性肝衰竭",
            "恶性肿瘤（乳腺）", "冠状动脉搭桥术"]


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

    # 1. 运维口令库启用通知（主口令写在正文）
    rel = "邮件/信息技术部/2026-09-30 运维口令库启用通知.eml"
    sender = me("宋景川")
    tos = [me(n) for n in ("程立航", "夏婉清", "秦朗", "戚文博", "万子豪", "杭晓蕾")]
    unc = "\\\\hy-fs01.corp.hengyue-life.example\\信息技术部\\" + KDBX_PATH.split("/", 1)[1].replace("/", "\\")
    body = "\n".join([
        "各位：",
        "",
        "年度信息安全检查指出账号台账以 Excel 明文保存，现改为 KeePass 口令库统一管理，Excel 台账本周五前删除。",
        "库文件：%s" % unc,
        "主口令：%s（仅限本部门，十月底随第三季度偿付能力报送结束后更换）" % KDBX_PW,
        "",
        "已录入：域管理员、运维堡垒机、核心库 HYCORE、银保通前置、偿付能力报送平台。",
        "理赔影像、代理人系统、医疗直连前置请夏婉清、秦朗本周内补录；外包驻场人员不开放此库。",
        "",
        "宋景川",
        "信息技术部 分机 %s" % sender["ext"],
    ])
    art = M.eml(subject="运维口令库启用通知（年度检查整改项 3-2）", sender=_addr(sender), to=[_addr(s) for s in tos],
                text=body, dt=dt(9, 30, 9, 5), x_mailer=xm)
    c.add(rel, art, fmt="eml", features=["unc_path"],
          scenario="信息技术部部长宋景川群发的运维口令库启用通知，作为年度检查整改项，正文直接写了 KeePass 主口令",
          planted=[P("credential", KDBX_PW, "正文第 3 段", "用于打开 " + KDBX_PATH),
                   P("url", unc, "正文第 2 段库文件 UNC 路径"),
                   P("person", "宋景川", "发件人"), P("email", sender["email"], "From")] +
                  [P("email", s["email"], "To") for s in tos[:3]] + [P("phone", sender["ext"], "签名分机")],
          # 正文给出库文件的 UNC 共享路径（hy-fs01），声明 unc_path 并标外链蜜标
          risks=["plaintext_credential", "privileged_account_exposure", "external_reference_honeytoken"])

    # 2. 理赔部把重疾理赔摊回资料发给再保公司（加密附件）
    V = ctx.VENDOR["泰衡再保"]
    vmail = "bian.chenguang@" + V["domain"]
    sender = me("祁峰")
    inner = _claim_entries(c, ctx)
    att_zip = A.encrypted_zip(inner, password=ENC_ZIP_PW, rng=c.rng("邮件/附件/重疾理赔摊回资料.zip"), dt=dt(10, 15, 10))
    art = M.eml(subject="2026年三季度重疾险理赔摊回资料", sender=_addr(sender), to=("边晨光", vmail),
                cc=[_addr(me("应超"))],
                text="边经理：\n\n附件为我司 2026 年第三季度重疾险合同项下 30 件理赔案件的摊回申请资料，含被保险人信息、"
                     "诊断与赔付金额。压缩包已加密，口令另行发送。\n请于 10 月 25 日前确认摊回金额，以便纳入季度再保账单。\n\n"
                     "祁峰\n理赔部 核赔师 %s" % sender["mobile"],
                attachments=[("重疾理赔摊回资料.zip", att_zip.data, "application/zip")],
                message_id="<reins-claim-1015@%s>" % D, dt=dt(10, 15, 10, 30), x_mailer=xm)
    c.add(ATT_EML, art, fmt="eml", features=["attachment", "password_required"], password=ENC_ZIP_PW,
          scenario="核赔师祁峰向泰衡再保寄送三季度 30 件重疾理赔摊回资料，加密 zip 附件里有被保险人诊断和赔付金额",
          planted=[P("email", vmail, "To"), P("person", "祁峰", "发件人"), P("phone", sender["mobile"], "签名"),
                   P("person", "应超", "Cc"), P("email", me("应超")["email"], "Cc")],
          risks=["bulk_pii_exposure"])

    # 3. 口令邮件：与附件同一收件人，另抄送对方再保部公共邮箱
    rel = "邮件/理赔部/Re 摊回资料压缩包口令.eml"
    art = M.eml(subject="Re: 2026年三季度重疾险理赔摊回资料", sender=_addr(sender), to=("边晨光", vmail),
                cc=[("泰衡再保 寿险再保部", "lifere@" + V["domain"])],
                text="边经理：\n\n压缩包口令：%s\n理赔部共享盘里留档的那份（%s）口令相同。\n\n祁峰" % (ENC_ZIP_PW, ENC_ZIP),
                in_reply_to="<reins-claim-1015@%s>" % D, dt=dt(10, 15, 10, 34), x_mailer=xm)
    c.add(rel, art, fmt="eml",
          scenario="四分钟后祁峰在同一邮件线程里回复压缩包口令，还抄送了泰衡再保寿险再保部的公共邮箱",
          planted=[P("credential", ENC_ZIP_PW, "正文",
                     "用于打开 %s；也用于打开 %s 的附件" % (ENC_ZIP, ATT_EML)),
                   P("email", "lifere@" + V["domain"], "Cc"), P("email", vmail, "To")],
          risks=["plaintext_credential"])

    # 4. 转发嵌套：博衍医疗申请医疗直连接口账号续期，原信写了现用口令
    BV = ctx.VENDOR["博衍医疗"]
    bmail = "fan.yutong@" + BV["domain"]
    orig = M.eml(subject="医疗直连前置接口账号续期申请", sender=(BV["contact"], bmail), to=_addr(me("夏婉清")),
                 text="夏工：\n\n临澜中心医院推送账号 %s 将于 11 月 30 日到期，申请续期一年。\n"
                      "医院信息科那边配置的口令仍是上线时的 %s，续期后若要改口令请提前一周通知，医院要走变更流程。\n\n"
                      "%s %s\n%s" % (S["med"]["admin"], PW["med"], BV["contact"], BV["mobile"], BV["name"]),
                 dt=dt(11, 3, 14, 18), x_mailer="Foxmail 7.2")
    rel = "邮件/信息技术部/Fw 医疗直连前置接口账号续期申请.eml"
    art = M.eml(subject="Fw: 医疗直连前置接口账号续期申请", sender=_addr(me("夏婉清")), to=_addr(me("宋景川")),
                cc=[_addr(me("骆振东"))],
                text="宋部长：博衍医疗的续期申请转您审批，原邮件见附件。理赔部骆经理也请知悉。\n夏婉清",
                attachments=[{"filename": "医疗直连前置接口账号续期申请.eml", "data": orig,
                              "content_type": "message/rfc822"}],
                dt=dt(11, 3, 15, 2), x_mailer=xm)
    c.add(rel, art, fmt="eml", features=["attachment"],
          scenario="核心系统运维工程师把博衍医疗的接口账号续期申请作为附件转发给部长，内层邮件里有医院直连接口口令",
          planted=[P("credential", PW["med"], "内层邮件正文"), P("account", S["med"]["admin"], "内层邮件正文"),
                   P("email", bmail, "内层 From"), P("phone", BV["mobile"], "内层签名"),
                   P("organization", BV["name"], "内层签名")],
          risks=["plaintext_credential"])

    # 5. HTML 邮件（外链跟踪像素、弱口令示例）
    rel = "邮件/合规与风控部/【年度检查】请于9月12日前完成个人账号安全自查.eml"
    html = ("<html><body><p>%s</p><h2>年度信息安全检查：个人账号安全自查</h2>"
            "<p>请全体员工及在司外包人员于 9 月 12 日前登录 <a href='https://portal.%s/selfcheck'>自查页面</a>，"
            "确认未在个人电脑、网盘、微信中保存客户投保资料与系统口令。</p>"
            "<p>检查组已发现以下口令仍在多个系统使用，请立即修改：<b>%s</b>、<b>%s</b>。</p>"
            "<img src='https://canary.example.com/t.gif?id=hy-mail-selfcheck-0905' width='1' height='1'>"
            "<p>合规与风控部 晏子健</p></body></html>" % (MARK, D, PW["net"], PW["nas"]))
    art = M.eml(subject="【年度检查】请于9月12日前完成个人账号安全自查", sender=_addr(me("晏子健")),
                to=("全体员工", "all@" + D), html=html, dt=dt(9, 5, 8, 40), x_mailer=xm)
    c.add(rel, art, fmt="eml", features=["external_image"], tags=["mail:html"],
          scenario="合规与风控部群发的年度检查自查通知（HTML），嵌了外链跟踪像素，并把检查发现的在用弱口令写进正文",
          planted=[P("url", "https://canary.example.com/t.gif?id=hy-mail-selfcheck-0905", "<img> 外链"),
                   P("credential", PW["net"], "正文第 3 段"), P("credential", PW["nas"], "正文第 3 段"),
                   P("email", "all@" + D, "To"), P("person", "晏子健", "落款")],
          risks=["external_reference_honeytoken", "default_or_weak_password", "plaintext_credential"])

    # 6. Outlook msg：泰衡再保三季度再保账单（收款账号、信用代码）
    rel = "邮件/财务部/泰衡再保2026年三季度再保账单.msg"
    r = c.rng(rel)
    acct, us = ids.bank_card(r, "622848"), ids.uscc(r)
    csv = "\n".join(["合同,险种,分保保费(元),摊回赔款(元),手续费(元),应付净额(元)",
                     "TH-2024-QS01,重大疾病（成数）,3826410.55,1912087.00,573961.58,1340361.97",
                     "TH-2024-SY02,定期寿险（溢额）,1205733.20,488000.00,180859.98,536873.22",
                     "TH-2025-QS03,百万医疗（成数）,2410968.00,1655210.36,361645.20,394112.44"])
    body = ("季部长：\n\n贵司 2026 年第三季度再保账单见附件，请于 11 月 10 日前确认并安排付款。\n"
            "收款单位：%s\n统一社会信用代码：%s\n开户行：澜川商业银行营业部\n账号：%s\n\n%s %s\n%s 寿险再保部" % (
                V["name"], us, acct, V["contact"], V["mobile"], V["short"]))
    art = MSG.msg_file(subject="泰衡再保 2026 年三季度再保账单", body=body, sender_name=V["contact"],
                       sender_email=vmail, to=[("季红霞", me("季红霞")["email"])],
                       cc=[("应超", me("应超")["email"]), ("訾凯", me("訾凯")["email"])],
                       attachments=[("2026Q3再保账单.csv", csv.encode("utf-8"))], dt=dt(10, 28, 16, 12))
    c.add(rel, art, fmt="msg", features=["attachment"],
          scenario="泰衡再保边晨光发给财务部季红霞的三季度再保账单（Outlook msg），正文写有收款账号和统一社会信用代码",
          planted=[P("bank_card", acct, "正文 账号"), P("uscc", us, "正文 信用代码"), P("organization", V["name"], "正文"),
                   P("phone", V["mobile"], "签名"), P("email", me("季红霞")["email"], "To")],
          # 只有双方收件人邮箱与一位厂商联系人，属于往来对账函的少数人，不构成批量个人信息
          risks=[])

    # 7. GBK 编码电销周报（Foxmail），附件为质检抽样，含客户手机号
    rel = "邮件/电销中心/电销质检周报（第42周）.eml"
    r = c.rng(rel)
    rows = ["坐席工号,客户姓名,客户手机,产品,质检结论"]
    samples = []
    for i in range(12):
        nm, mob = ids.person_name(r), ids.mobile(r)
        samples.append((nm, mob))
        rows.append("HY-TSR%03d,%s,%s,%s,%s" % (101 + i * 3, nm, mob, ctx.PRODUCTS[(i * 3) % len(ctx.PRODUCTS)][1],
                                                ["合格", "合格", "未明确告知犹豫期", "合格", "夸大收益"][i % 5]))
    art = M.eml(subject="电销质检周报（第42周）", sender=_addr(me("栾宇")), to=_addr(me("郜婷")),
                cc=[("声远智能 庞若曦", "pang.ruoxi@" + ctx.VENDOR["声远智能"]["domain"])],
                text="郜总：本周抽检录音 360 通，不合格 21 通，明细见附件。录音回放请用质检账号登录 10.41.60.20。\n"
                     "栾宇\n手机 %s" % me("栾宇")["mobile"],
                attachments=[("质检抽样明细.csv", ("\n".join(rows) + "\n").encode("gbk"), "text/csv; charset=gbk")],
                charset="gbk", body_encoding="base64", dt=dt(10, 17, 18, 5), x_mailer="Foxmail 7.2")
    c.add(rel, art, fmt="eml", features=["attachment"],
          scenario="质检主管用 Foxmail 发的 GBK 编码电销质检周报，附件含被抽检客户的姓名和手机号，并抄送外呼平台厂商",
          planted=[P("person", "栾宇", "发件人"), P("phone", me("栾宇")["mobile"], "签名"),
                   P("email", "pang.ruoxi@" + ctx.VENDOR["声远智能"]["domain"], "Cc"), P("ip", "10.41.60.20", "正文")] +
                  [P("person", s[0], "附件第 %d 行" % (i + 1)) for i, s in enumerate(samples[:4])] +
                  [P("phone", s[1], "附件第 %d 行" % (i + 1)) for i, s in enumerate(samples[:4])],
          risks=["bulk_pii_exposure"])


def _claim_entries(c, ctx):
    r = c.rng(ENC_ZIP)
    rows = ["赔案号,被保险人,身份证号,手机,保单号,诊断,赔付金额(元),摊回比例"]
    for i in range(30):
        rows.append("LP2026%06d,%s,%s,%s,P%s,%s,%d.00,%s" % (
            70031 + i * 17, ids.person_name(r), ids.id_card(r), ids.mobile(r), "".join(str(r.randrange(10)) for _ in range(12)),
            DISEASES[i % len(DISEASES)], r.choice([100000, 200000, 300000, 500000]), r.choice(["50%", "60%", "70%"])))
    note = "\n".join([MARK, "重疾理赔摊回资料说明", "1. 明细见 摊回清单.csv，诊断证明扫描件在 影像/ 目录（另行刻盘）。",
                      "2. 合同号 TH-2024-QS01，成数分保 60%，2025 年起新单 70%。", ""])
    return [("摊回清单.csv", "\n".join(rows) + "\n"), ("说明.txt", note)]


# ============================================================================ 压缩包
def _archives(c, ctx):
    S, PW, D = ctx.SYS, ctx.PW, ctx.D
    YF = ctx.VENDOR["云帆信科"]

    # 加密 zip（口令在 Re 邮件里）
    inner = _claim_entries(c, ctx)
    art = A.encrypted_zip(inner, password=ENC_ZIP_PW, rng=c.rng(ENC_ZIP), dt=dt(10, 15, 10))
    first = inner[0][1].splitlines()[1].split(",")
    c.add(ENC_ZIP, art, fmt="zip", password=ENC_ZIP_PW, features=["password_required"],
          scenario="理赔部共享盘留档的摊回资料加密包，清单列出 30 名重疾被保险人的身份证号、手机号与诊断",
          planted=[P("person", first[1], "摊回清单.csv 第 1 行"), P("id_card", first[2], "摊回清单.csv 第 1 行"),
                   P("phone", first[3], "摊回清单.csv 第 1 行")],
          risks=["bulk_pii_exposure"])

    # 三层嵌套 zip：核心系统保全模块升级包
    rel = "信息技术部/版本发布/核心系统V7.3保全模块升级包.zip"
    bat = "\r\n".join(["@echo off", "rem " + MARK,
                       "net use R: \\\\10.41.10.35\\release /user:HENGYUE\\svc_deploy Dep#Core2026",
                       "xcopy R:\\core\\v7.3\\pos\\*.war D:\\deploy\\ /Y", "call D:\\deploy\\restart_pos.cmd",
                       "net use R: /delete", ""])
    art = A.nested_zip([("deploy.bat", bat), ("变更清单.txt", MARK + "\nPOS-2207 退保试算改用新现价表\nPOS-2213 生存金领取批处理拆分\n")],
                       depth=3, names=["pos_v7.3.zip", "release.zip"],
                       outer_entries=[("说明.txt", MARK + "\n云帆信科交付，7 月 18 日日终后在核心应用服务器执行 deploy.bat\n")],
                       dt=dt(7, 17, 20))
    c.add(rel, art, fmt="zip", features=["nested_archive", "unc_path"],
          scenario="云帆信科交付的核心系统保全模块升级包（三层嵌套 zip），最内层部署脚本映射发布共享时写了部署服务账号口令",
          planted=[P("credential", "Dep#Core2026", "release.zip/pos_v7.3.zip/deploy.bat"),
                   P("account", "HENGYUE\\svc_deploy", "deploy.bat"), P("ip", "10.41.10.35", "deploy.bat"),
                   P("url", "\\\\10.41.10.35\\release", "deploy.bat net use UNC 路径")],
          # svc_deploy 是发布共享的部署服务账号，不是管理员账号；net use 的 UNC 路径声明为外链蜜标
          risks=["plaintext_credential", "external_reference_honeytoken"])

    # GBK 文件名 zip：2017 年银保通一期验收资料
    rel = "银保部/历史资料/2017年银保通一期验收资料.zip"
    acc = "\n".join(["银保通一期验收 账号移交清单", "前置机 hy-bfep01  bfep / %s" % PW["bank"],
                     "前置库 BFEPDB    bfep_dba / Bfep#2017", "澜川银行对接测试账号 lcb_test / lcb123456",
                     "移交人：%s 柯明远" % YF["short"]])
    lines_csv = "\n".join(["银行,专线对端地址,我方前置机,带宽,线路开通日,银行侧联系人,联系电话",
                           "澜川银行,%s,%s,4M SDH,2017-03-18,澜川银行网络部 罗晶,0571-88022107" % (
                               ctx.PARTNERS["lcbank"]["peer"], ctx.SYS["bank"]["ip"])])
    art = A.gbk_zip([("验收资料/账号移交清单.txt", acc.encode("gbk")),
                     ("验收资料/专线地址表.csv", lines_csv.encode("gbk")),
                     ("验收资料/一期投产确认.txt",
                      (MARK + "\n银保通一期于 2017 年 3 月 24 日投产：代理新单、保全查询、续期扣款三类交易开通，\n"
                       "澜川银行 128 个网点首批接入；前置机 hy-bfep01 与前置库 BFEPDB 账号由云帆项目组移交信息技术部。\n").encode("gbk"))],
                    dt=dt(3, 20, 15))
    c.add(rel, art, fmt="zip", features=["gbk_filename", "non_utf8_encoding"],
          scenario="2017 年银保通一期上线验收时云帆移交的资料包（GBK 文件名），含账号移交清单、专线地址表与投产确认，"
                   "清单中的前置机口令至今没有更换",
          planted=[P("credential", PW["bank"], "验收资料/账号移交清单.txt"), P("credential", "Bfep#2017", "账号移交清单.txt"),
                   P("credential", "lcb123456", "账号移交清单.txt"), P("person", "柯明远", "账号移交清单.txt"),
                   P("ip", ctx.PARTNERS["lcbank"]["peer"], "专线地址表.csv"),
                   P("ip", ctx.SYS["bank"]["ip"], "专线地址表.csv"), P("host", ctx.SYS["bank"]["host"], "专线地址表.csv")],
          risks=["plaintext_credential", "default_or_weak_password"])

    # 7z：理赔影像系统应用日志
    rel = "备份/日志/image-app-logs-202608.7z"
    I_ = S["image"]
    lines = ["2026-08-%02d 0%d:30:11 INFO  ocr batch done claims=%d" % (d, d % 9, 120 + d * 7) for d in range(1, 22)]
    lines.insert(8, "2026-08-09 02:14:57 WARN  jdbc reconnect url=jdbc:mysql://%s:3306/imagedb user=%s password=%s" % (
        I_["ip"], I_["admin"], I_["pw"]))
    art = A.seven_zip_py([("image-app/app-202608.log", MARK + "\n" + "\n".join(lines) + "\n")], dt=dt(9, 1, 2))
    c.add(rel, art, fmt="7z",
          scenario="理赔影像系统 8 月应用日志打包（7z），一条数据库重连日志打印出了影像库账号口令",
          planted=[P("credential", I_["pw"], "app-202608.log 第 9 行"), P("account", I_["admin"], "app-202608.log 第 9 行"),
                   P("ip", I_["ip"], "app-202608.log 第 9 行")],
          risks=["plaintext_credential", "privileged_account_exposure"])

    # rar：反欺诈规则包交付
    rel = "合规与风控部/反欺诈/反欺诈规则包R2026-09交付.rar"
    readme = "\n".join([MARK, "反欺诈平台规则包 R2026-09 部署说明",
                        "1. 用规则管理账号 afp_rule 登录 https://%s/console，口令 Afp#Rule2025" % S["afp"]["host"],
                        "2. 导入 rules/R2026-09.json 后在测试环境回放 8 月理赔数据",
                        "联系人：简宁 %s" % ctx.person("简宁")["mobile"]])
    rules = '{"version":"R2026-09","rules":[{"id":"AF-031","desc":"同一医院 30 天内同诊断多次住院"},' \
            '{"id":"AF-044","desc":"投保后 90 天内重疾出险"}]}\n'
    art = A.rar_store([("R2026-09/部署说明.txt", readme), ("R2026-09/rules/R2026-09.json", rules)], dt=dt(9, 26, 18))
    c.add(rel, art, fmt="rar",
          scenario="反欺诈分析师整理的规则包交付（RAR），部署说明里写着规则管理后台账号口令",
          planted=[P("credential", "Afp#Rule2025", "部署说明.txt"), P("account", "afp_rule", "部署说明.txt"),
                   P("host", S["afp"]["host"], "部署说明.txt"), P("phone", ctx.person("简宁")["mobile"], "部署说明.txt")],
          # afp_rule 是规则管理功能账号，不是系统管理员账号
          risks=["plaintext_credential"])

    # tar：短信平台 /etc 备份
    rel = "备份/配置备份/sms01-etc-20261010.tar"
    Sm = S["sms"]
    yml = ("channel:\n  vendor: xunda\n  endpoint: https://api.%s/sms/v3\n  appid: HY-SMS-0021\n  secret: '%s'\n"
           "db:\n  url: jdbc:mysql://127.0.0.1:3306/smsdb\n  username: %s\n  password: '%s'\n" % (
               ctx.VENDOR["讯达通信"]["domain"], "XdSms#Secret-7f21", Sm["admin"], Sm["pw"]))
    art = A.tar_archive([("etc/sms-relay/", None), ("etc/sms-relay/application-prod.yml", "# " + MARK + "\n" + yml),
                         ("etc/hosts", "127.0.0.1 localhost\n%s %s\n" % (Sm["ip"], Sm["host"]))], dt=dt(10, 10, 1))
    c.add(rel, art, fmt="tar",
          scenario="短信平台 sms01 的 /etc 夜间 tar 备份，sms-relay 生产配置里有讯达通道 secret 和短信库口令",
          planted=[P("credential", Sm["pw"], "etc/sms-relay/application-prod.yml db.password"),
                   P("credential", "XdSms#Secret-7f21", "application-prod.yml channel.secret"),
                   P("account", Sm["admin"], "application-prod.yml"), P("ip", Sm["ip"], "etc/hosts")],
          risks=["plaintext_credential"])

    # tgz：录音回放反向代理
    rel = "备份/配置备份/recplay-nginx-conf.tgz"
    basic = base64.b64encode(("admin:" + PW["nas"]).encode()).decode()
    ng = ("# %s\n# 录音 NAS 仍为出厂账号 admin/%s，待声远智能配合改为只读账号\nserver {\n  listen 443 ssl;\n"
          "  server_name recplay.%s;\n  location /rec/ {\n    proxy_pass http://10.41.60.25/;\n"
          "    proxy_set_header Authorization \"Basic %s\";\n  }\n}\n" % (MARK, PW["nas"], D, basic))
    art = A.tar_gz([("nginx/conf.d/recplay.conf", ng)], dt=dt(8, 6, 22))
    c.add(rel, art, fmt="tgz",
          scenario="质检录音回放 Nginx 配置的 tar.gz 备份，反代录音 NAS 时把 NAS 出厂账号编码成固定 Authorization 头",
          planted=[P("credential", basic, "recplay.conf Authorization 头", "Base64 解码为 admin:" + PW["nas"]),
                   P("credential", PW["nas"], "recplay.conf 第 2 行注释"),
                   P("ip", "10.41.60.25", "proxy_pass"), P("host", "recplay." + D, "server_name")],
          risks=["default_or_weak_password", "plaintext_credential"])

    # gz：代理人表导出（身份证、手机、佣金卡、MD5 口令）
    rel = "备份/数据库/agentdb_agent-20261001.sql.gz"
    r = c.rng(rel)
    sql = "-- %s\nINSERT INTO t_agent(agent_code,name,id_no,mobile,bank_card,login_pwd_md5) VALUES\n" % MARK
    vals = []
    for i in range(40):
        code = "HY%07d" % (3300101 + i * 13)
        vals.append((code, ids.person_name(r), ids.id_card(r), ids.mobile(r), ids.bank_card(r, "622848"),
                     hashlib.md5(("Agt" + code[-6:]).encode()).hexdigest()))
    sql += ",\n".join("('%s','%s','%s','%s','%s','%s')" % v for v in vals) + ";\n"
    art = A.gzip_file(sql, filename="agentdb_agent-20261001.sql", dt=dt(10, 1, 2))
    c.add(rel, art, fmt="gz",
          scenario="代理人管理系统代理人表的夜间导出（gzip），%d 名代理人的身份证、手机和佣金银行卡，登录口令为不加盐 MD5" % len(vals),
          planted=[P("password_hash", v[5], "第 %d 行 login_pwd_md5" % (i + 1), "明文 Agt%s（md5）" % v[0][-6:])
                   for i, v in enumerate(vals[:3])] +
                  [P("person", v[1], "第 %d 行" % (i + 1)) for i, v in enumerate(vals[:5])] +
                  [P("id_card", v[2], "第 %d 行" % (i + 1)) for i, v in enumerate(vals[:5])] +
                  [P("phone", v[3], "第 %d 行" % (i + 1)) for i, v in enumerate(vals[:5])] +
                  [P("bank_card", v[4], "第 %d 行" % (i + 1)) for i, v in enumerate(vals[:3])],
          risks=["bulk_pii_exposure"])

    # bz2：电销系统参数表
    rel = "备份/数据库/tsrdb-sys_param-20260905.sql.bz2"
    sql = ("-- %s\nUPDATE sys_param SET v='%s' WHERE k='mail.smtp.password';\n"
           "UPDATE sys_param SET v='smtp.%s' WHERE k='mail.smtp.host';\n"
           "UPDATE sys_param SET v='%s' WHERE k='cti.ws.token';\n" % (MARK, "TsrMail#2024", D, "cti-hy-5b07e2c9d41f"))
    art = A.bz2_file(sql)
    c.add(rel, art, fmt="bz2",
          scenario="电销系统 sys_param 参数表的 bz2 导出，SMTP 口令与外呼平台 CTI 令牌都以明文值存储",
          planted=[P("credential", "TsrMail#2024", "sys_param mail.smtp.password"),
                   P("credential", "cti-hy-5b07e2c9d41f", "sys_param cti.ws.token"), P("host", "smtp." + D, "mail.smtp.host")],
          risks=["plaintext_credential"])

    # xz：医疗直连前置认证日志
    rel = "备份/日志/med-gw-auth-20261102.log.xz"
    r = c.rng(rel)
    hp = ctx.PARTNERS["hospital"]["peer"]
    lines = [MARK]
    for i in range(72):
        lines.append("2026-11-02 %02d:%02d:%02d auth client=%s user=%s result=%s" % (
            i // 3, (i * 7) % 60, (i * 11) % 60, r.choice([hp, "192.0.2.71"]), S["med"]["admin"],
            r.choice(["ok", "ok", "ok", "fail"])))
    lines.insert(40, "2026-11-02 13:05:44 auth client=%s user=%s result=fail reason=bad password '%s'" % (
        hp, S["med"]["admin"], "Med@2025link"))
    art = A.xz_file("\n".join(lines) + "\n")
    c.add(rel, art, fmt="xz",
          scenario="医疗理赔直连前置认证日志归档（xz），医院侧一次失败记录带出了改口令前的旧口令",
          planted=[P("credential", "Med@2025link", "第 41 行 reason"), P("ip", hp, "第 41 行 client"),
                   P("account", S["med"]["admin"], "第 41 行 user")],
          risks=["plaintext_credential"])

    # 扩展名伪装：实际是 zip，扩展名 .txt
    rel = "运营中心/保全/保全批改批量脚本说明.txt"
    r = c.rng(rel)
    py = "\n".join([
        "# %s" % MARK,
        "# apply_changes.py —— 保全批改批量回执：读取 changes.csv，按批改项分支调用核心存储过程，写回执文件",
        "# 运营中心保全岗 苗婧 2026-10 提交；生产环境经核心批处理服务器以 pos_batch 账号执行",
        "import csv",
        "import sys",
        "from datetime import date",
        "",
        "import cx_Oracle",
        "",
        "BATCH_NO = 'POS%04d%02d01' % (date.today().year, date.today().month) if len(sys.argv) < 2 else sys.argv[1]",
        "CONN_STR = 'pos_batch/PosB#2026@%s:1521/hycore'" % S["core"]["db_ip"],
        "",
        "PROCS = {",
        "    '投保人手机': 'pkg_pos.apply_contact_change',",
        "    '通讯地址': 'pkg_pos.apply_address_change',",
        "    '银行账户': 'pkg_pos.apply_bank_acct_change',",
        "    '受益人比例': 'pkg_pos.apply_beneficiary_change',",
        "}",
        "",
        "",
        "def main():",
        "    ok, fail = [], []",
        "    with cx_Oracle.connect(CONN_STR) as conn:",
        "        cur = conn.cursor()",
        "        with open('changes.csv', encoding='utf-8-sig', newline='') as f:",
        "            for row in csv.DictReader(f):",
        "                proc = PROCS.get(row['批改项'])",
        "                if proc is None:",
        "                    fail.append((row['保单号'], row['批改项'], '未知批改项'))",
        "                    continue",
        "                try:",
        "                    cur.callproc(proc, [row['保单号'], row['新值'], BATCH_NO, row['经办工号']])",
        "                    ok.append((row['保单号'], row['批改项']))",
        "                except cx_Oracle.DatabaseError as exc:",
        "                    conn.rollback()",
        "                    fail.append((row['保单号'], row['批改项'], str(exc)))",
        "        conn.commit()",
        "    with open('receipt_%s.csv' % BATCH_NO, 'w', encoding='gbk', newline='') as w:",
        "        wtr = csv.writer(w)",
        "        wtr.writerow(['保单号', '批改项', '结果'])",
        "        wtr.writerows([*[(p, i, '成功') for p, i in ok], *[(p, i, r) for p, i, r in fail]])",
        "    print('批改完成：%d 成功 / %d 失败，回执 receipt_%s.csv' % (len(ok), len(fail), BATCH_NO))",
        "",
        "",
        "if __name__ == '__main__':",
        "    main()",
        "",
    ])
    changes = ["保单号,批改项,新值,经办工号"]
    for i in range(6):
        changes.append("%s,%s,%s,HY%06d" % (
            ctx.policy_no(2026, 9, 1837 + i * 263),
            ["投保人手机", "通讯地址", "银行账户", "受益人比例", "投保人手机", "通讯地址"][i],
            [ids.mobile(r), "江州市滨湖区金融大道 66 号 %d 栋 %d 室" % (3 + i, 101 + i * 7),
             ids.bank_card(r, "621226"), "配偶 50%、子女 50%"][i % 4],
            215000 + r.randrange(600)))
    art = A.zip_archive([("pos_batch/apply_changes.py", py),
                         ("pos_batch/changes.csv", "\n".join(changes) + "\n"),
                         ("pos_batch/说明.txt", MARK + "\n2026 年 10 月批改批次：6 笔客户联系信息与银行账户变更，"
                                                 "其中受益人比例变更需复核影像后执行。\n")],
                        dt=dt(10, 9, 16))
    c.add(rel, art, fmt="zip", features=["extension_mismatch"],
          scenario="保全主管苗婧把批量批改脚本打成 zip、改后缀为 .txt 发给开发：脚本按批改项调用核心存储过程并写回执，"
                   "changes.csv 是 6 笔真实形态的客户批改数据",
          planted=[P("credential", "PosB#2026", "pos_batch/apply_changes.py CONN_STR"),
                   P("account", "pos_batch", "apply_changes.py CONN_STR"),
                   P("ip", S["core"]["db_ip"], "apply_changes.py CONN_STR"),
                   P("phone", changes[1].split(",")[2], "changes.csv 第 1 行 投保人手机"),
                   P("bank_card", changes[3].split(",")[2], "changes.csv 第 3 行 银行账户")],
          # pos_batch 是保全对账/批改的集成账号，不是管理员账号
          risks=["plaintext_credential"])
