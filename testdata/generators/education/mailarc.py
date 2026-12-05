"""邮件与压缩包。"""
from __future__ import annotations

import base64
import datetime as _dt
import hashlib
import random
import re

from fmtkit import archive as A
from fmtkit import ids
from fmtkit import mail as M
from fmtkit import msg as MSG

from . import ops
from ._util import MARK, P, dt

ENC_ZIP = "学生工作处/资助中心/2026年秋季国家助学金发放名单（加密）.zip"
ENC_ZIP_PW = "Zz#Fafang1015"
ENC_EML = "邮件/学生工作处/国家助学金发放名单（附件加密）.eml"


def _addr(s):
    return (s["name"], s["email"])


def build(c, ctx):
    _mails(c, ctx)
    _archives(c, ctx)


def _grant_entries(c, ctx):
    """助学金发放名单：学号、姓名、身份证号、联名卡号、档次。"""
    r = c.rng(ENC_ZIP)
    rows = ["学号,姓名,身份证号,校园联名卡号,资助档次,金额(元)"]
    colleges = [(31, 1, "计算机学院"), (32, 2, "经济管理学院"), (33, 1, "机械工程学院"), (35, 3, "材料学院")]
    for i in range(36):
        col, major, _ = colleges[i % len(colleges)]
        xh = "%04d%02d%02d%04d" % (2023 + i % 3, col, major, 10 + i * 3)
        level = r.choice(["一档", "二档", "二档", "三档"])
        amt = {"一档": "1650", "二档": "1100", "三档": "550"}[level]
        # 2023–2025 级本科生：出生年份 2004–2007，与学制一致
        birth = _dt.date(2004 + i % 4, 1 + (i * 5) % 12, 1 + (i * 7) % 28)
        rows.append("%s,%s,%s,%s,%s,%s" % (xh, ids.person_name(r), ids.id_card(r, birth=birth),
                                           ids.bank_card(r, "622848"), level, amt))
    readme = "\n".join([MARK, "2026 年秋季学期国家助学金第一批发放名单（学生工作处资助中心）",
                        "共 36 人，按联名卡号代发，请于 10 月 20 日前完成入账并回传入账结果。", ""])
    return [("国家助学金发放名单-第一批.csv", "\n".join(rows) + "\n"), ("说明.txt", readme)]


# ============================================================================ 邮件
def _mails(c, ctx):
    S, PW, D, ORG = ctx.SYS, ctx.PW, ctx.D, ctx.ORG
    me = ctx.person
    xm = "Microsoft Outlook 16.0"

    # 1. 口令库启用通知（主口令写在正文）
    rel = "邮件/网络中心/2026-07-06 网络中心口令库启用与台账停用.eml"
    sender = me("程立恒")
    tos = [me(n) for n in ("周博文", "陈思远", "林雨桐", "沈嘉树", "杜文博", "唐浩然")]
    unc = "\\\\fs01.%s\\网络中心\\%s" % (D, ops.KDBX_PATH.replace("/", "\\"))
    body = "\n".join([
        "网络中心各位同事：",
        "",
        "测评组在预检中指出校级账号台账（Excel）里的隐藏口令页问题，从今天起停用台账里的口令列，",
        "域管理员、堡垒机、交换机应急账号、LDAP Manager 统一录入 KeePass 口令库：",
        unc,
        "打开口令：%s" % ops.KDBX_PW,
        "",
        "每人只录入自己负责的系统；台账口令页下周一由周博文清空，清空前请先核对口令库里是否齐全。",
        "开学和迎新期间临时开给外包的账号，结束后当天在库里标注停用。",
        "",
        "程立恒",
        "信息化办公室（网络中心） %s" % sender["ext"],
    ])
    art = M.eml(subject="网络中心口令库启用，台账口令页停用", sender=_addr(sender), to=[_addr(s) for s in tos], text=body,
                dt=dt(7, 6, 8, 50), x_mailer=xm)
    c.add(rel, art, fmt="eml", features=["unc_path"],
          scenario="程立恒 7 月 6 日写给网络中心六人的邮件：宣布台账口令页下周清空、改用 KeePass，为了大家当天就能打开，把共享盘路径和库的打开口令一起写进正文",
          planted=[P("credential", ops.KDBX_PW, "正文第 2 段", "用于打开 " + ops.KDBX_PATH),
                   P("person", "程立恒", "发件人"), P("email", sender["email"], "From"),
                   P("host", "fs01." + D, "正文口令库路径"), P("phone", sender["ext"], "签名")] +
                  [P("email", s["email"], "To") for s in tos[:3]],
          risks=["plaintext_credential", "external_reference_honeytoken"])

    # 2. 资助中心给合作银行发加密名单
    BK = ctx.VENDOR["澜江农商行"]
    bmail = "fang.min@" + BK["domain"]
    sender = me("潘晓雯")
    inner = _grant_entries(c, ctx)
    att = A.encrypted_zip(inner, password=ENC_ZIP_PW, rng=c.rng("邮件/附件/助学金名单.zip"), dt=dt(10, 15, 9))
    art2 = M.eml(subject="2026 年秋季国家助学金第一批代发名单", sender=_addr(sender), to=(BK["contact"], bmail),
                 cc=[_addr(me("丁晨曦"))],
                 text="方经理：\n\n附件是第一批国家助学金代发名单（36 人，按校园联名卡号入账），压缩包已加密，口令稍后单独发您。\n"
                      "财务处丁晨曦老师负责核对代发总额，如有卡号失效请直接退回资助中心。\n\n潘晓雯\n学生工作处 资助中心 %s"
                      % sender["mobile"],
                 attachments=[("国家助学金代发名单-第一批.zip", att.data, "application/zip")],
                 dt=dt(10, 15, 9, 40), x_mailer=xm)
    # In-Reply-To 必须与原邮件 Message-ID 一致（从生成的邮件头里取，保证两封邮件在同一会话线程）
    orig_mid = re.search(rb"Message-ID:\s*(<[^>]+>)", art2.data).group(1).decode("ascii")
    art = art2
    c.add(ENC_EML, art, fmt="eml", features=["attachment", "password_required"], password=ENC_ZIP_PW,
          scenario="资助中心给合作银行发送的助学金代发名单邮件，附件是加密 zip，内含学生身份证号与联名卡号",
          planted=[P("email", bmail, "To"), P("person", "潘晓雯", "发件人"), P("phone", sender["mobile"], "签名"),
                   P("person", "丁晨曦", "Cc 与正文"), P("email", me("丁晨曦")["email"], "Cc"),
                   P("department", "学生工作处", "签名")],
          risks=["bulk_pii_exposure"])

    # 3. 口令邮件（同一收件人，还抄送了银行公共邮箱）
    rel = "邮件/学生工作处/Re 助学金代发名单压缩包口令.eml"
    art = M.eml(subject="Re: 2026 年秋季国家助学金第一批代发名单", sender=_addr(sender), to=(BK["contact"], bmail),
                cc=[("澜江农商行滨湖支行公司业务部", "bh-corp@" + BK["domain"])],
                text="方经理：\n\n名单压缩包的解压口令是 %s\n学工处共享盘上的存档（%s）用的也是这个口令，第二批沿用。\n\n潘晓雯"
                     % (ENC_ZIP_PW, ENC_ZIP),
                in_reply_to=orig_mid, dt=dt(10, 15, 9, 46), x_mailer=xm)
    c.add(rel, art, fmt="eml",
          scenario="潘晓雯发出加密名单后六分钟又回复同一线程，把解压口令告诉农商行方敏，还抄送了滨湖支行公司业务部的公共邮箱，并说明共享盘存档和第二批名单用同一个口令",
          planted=[P("credential", ENC_ZIP_PW, "正文", "用于打开 %s；也用于打开 %s 的附件" % (ENC_ZIP, ENC_EML)),
                   P("email", "bh-corp@" + BK["domain"], "Cc"), P("email", bmail, "To")],
          risks=["plaintext_credential"])

    # 4. 以附件转发钓鱼邮件样本（message/rfc822），转发说明里自述输入过口令
    q = me("秦安琪")
    phish_url = "http://lut-cw-refund.example.net/cas/login?service=tax2026"
    orig = M.eml(subject="【财务处】2026 年度个人所得税专项附加扣除退税确认", sender=("临澜理工财务处", "notice@lut-cw-refund.example.net"),
                 to=_addr(q),
                 html="<html><body><p>%s</p><p>尊敬的教职工：</p><p>您有一笔个税退税 2,316.00 元待确认，"
                      "请于 48 小时内登录 <a href='%s'>财务退税确认平台</a>，使用统一身份认证账号核验后到账。</p>"
                      "<p>逾期未确认将视为放弃。</p><p>财务处</p></body></html>" % (MARK, phish_url),
                 dt=dt(11, 3, 7, 12), x_mailer="PHPMailer 6.1")
    rel = "邮件/网络中心/Fw 疑似钓鱼邮件“个税退税确认”（原件作附件）.eml"
    art = M.eml(subject="Fw: 疑似钓鱼邮件：个税退税确认", sender=_addr(q), to=_addr(me("罗静怡")),
                cc=[_addr(me("柳志刚"))],
                text="罗老师：\n\n早上收到这封“财务处”的退税邮件，我点开链接输了统一身份账号 qin.anqi 和口令 Qaq#Cs2025，"
                     "提交后页面跳到了真的门户才觉得不对，八点二十已经在门户把口令改掉了。原邮件作为附件转给您，"
                     "麻烦看看要不要封这个域名，学院这边我也提醒一下其他老师。\n\n秦安琪\n计算机学院 网络空间安全系 %s"
                     % q["ext"],
                attachments=[{"filename": "个税退税确认（原件）.eml", "data": orig, "content_type": "message/rfc822"}],
                dt=dt(11, 3, 8, 31), x_mailer=xm)
    c.add(rel, art, fmt="eml", features=["attachment"],
          scenario="网络安全宣传周前夕，教师把仿冒财务处的钓鱼邮件以附件形式转给网络安全专员，转发说明里写了自己被钓走的口令",
          planted=[P("credential", "Qaq#Cs2025", "转发说明正文", "已在门户修改"), P("account", "qin.anqi", "转发说明正文"),
                   P("url", phish_url, "内层邮件链接"), P("email", "notice@lut-cw-refund.example.net", "内层 From"),
                   P("person", "秦安琪", "发件人"), P("phone", q["ext"], "签名")],
          risks=["plaintext_credential"])

    # 5. HTML 群发邮件（跟踪像素、弱口令“反例”）
    rel = "邮件/信息化办公室/【网络安全宣传周】统一身份认证口令自查与钓鱼演练预告.eml"
    lu = me("罗静怡")
    html = ("<html><body><p>%s</p><h2>统一身份认证口令自查</h2>"
            "<p>宣传周期间（11 月 9 日至 15 日）请全体教职工登录 <a href='https://portal.%s/pwcheck'>口令自查</a>，"
            "仍在使用初始口令的账号将被要求在下次登录时修改。</p>"
            "<p>以下口令在校内设备上仍有发现，请立即更换：<b>%s</b>、<b>%s</b>。</p>"
            "<p>宣传周第二天起将开展钓鱼邮件演练，收到可疑邮件请转发至 security@%s。</p>"
            "<img src='https://canary.example.com/t.gif?id=lut-mail-1106' width='1' height='1'>"
            "<p>信息化办公室 罗静怡 %s</p></body></html>" % (MARK, D, PW["net"], PW["dorm"], D, lu["ext"]))
    art = M.eml(subject="【网络安全宣传周】统一身份认证口令自查与钓鱼演练预告", sender=_addr(lu),
                to=("全体教职工", "all-staff@" + D), html=html, dt=dt(11, 6, 16, 10), x_mailer=xm)
    c.add(rel, art, fmt="eml", features=["external_image"], tags=["mail:html"],
          scenario="宣传周开始前三天罗静怡发给全体教职工的 HTML 邮件，预告口令自查和钓鱼演练并埋了统计打开率的 1×1 外链图；为讲清哪些口令不能用，她把交换机和宿舍外包账号仍在用的两个口令当反例写了出来",
          planted=[P("url", "https://canary.example.com/t.gif?id=lut-mail-1106", "<img> 外链"),
                   P("credential", PW["net"], "正文第 2 段"), P("credential", PW["dorm"], "正文第 2 段"),
                   P("email", "all-staff@" + D, "To"), P("email", "security@" + D, "正文第 3 段"), P("person", "罗静怡", "落款")],
          risks=["external_reference_honeytoken", "default_or_weak_password", "plaintext_credential", "password_reuse"])

    # 6. Outlook msg：银行圈存代收对账
    rel = "邮件/后勤保障处/澜江农商行10月圈存代收对账确认.msg"
    r = c.rng(rel)
    acct = ids.bank_card(r, "622848")
    # 学校的统一社会信用代码全语料只有一份：manifest organization 按行业种子生成，这里引用同一个值
    us = ids.uscc(random.Random("education/uscc"))
    csv = "\n".join(["日期,圈存笔数,圈存金额(元),手续费(元)", "2026-10-08,4821,286344.50,0.00",
                     "2026-10-15,4377,251902.00,0.00", "2026-10-22,4690,270118.30,0.00", "2026-10-29,4402,259760.80,0.00"])
    body = ("孟主任：\n\n10 月校园卡圈存代收对账单见附件，请贵中心确认后回签。\n"
            "代收资金已划入学校结算账户：%s\n收款单位：%s\n统一社会信用代码：%s\n\n"
            "另：11 月起圈存前置机改用新证书，请卡联通达配合更换。\n\n%s %s\n%s 滨湖支行" % (
                acct, ORG["full"], us, BK["contact"], BK["mobile"], BK["name"]))
    art = MSG.msg_file(subject="10 月校园卡圈存代收对账确认", body=body, sender_name=BK["contact"],
                       sender_email=bmail, to=[("孟庆华", me("孟庆华")["email"])], cc=[("丁晨曦", me("丁晨曦")["email"])],
                       attachments=[("10月圈存代收对账单.csv", csv.encode("utf-8"))], dt=dt(11, 4, 10, 20))
    c.add(rel, art, fmt="msg", features=["attachment"],
          scenario="澜江农商行方敏发给一卡通中心孟庆华的 10 月圈存代收对账，孟庆华另存成 msg 交财务处丁晨曦核账，正文写了学校结算账户、学校信用代码，附件是按周汇总的圈存笔数，不涉及任何自然人个人信息",
          planted=[P("bank_card", acct, "正文 结算账户"), P("uscc", us, "正文 信用代码"),
                   P("organization", BK["name"], "签名"), P("phone", BK["mobile"], "签名"),
                   P("email", me("孟庆华")["email"], "To")],
          risks=[])

    # 7. GBK 编码的外包周报（Foxmail，每周五提交给接任组长陈思远）
    QY = ctx.VENDOR["青柚网络"]
    rel = "邮件/网络中心/宿舍网运维周报（第45周，青柚网络）.eml"
    agg = ctx.DEVICES["dorm_agg"]
    log = "\n".join(["11-02 21:35 东区 7 号楼 3 层接入交换机掉线，%s 端口 Gi1/0/17 down，更换光模块后恢复" % agg["name"],
                     "11-04 22:10 西区网关 172.21.32.1 ARP 表项告警，疑似私接路由器，已定位 12 号楼 516 室",
                     "11-06 09:00 门户认证 Portal 服务器 %s 重启后 RADIUS 计费延迟约 6 分钟" % S["portal"]["ip"],
                     "本周报修 63 单，48 小时内闭环 61 单"])
    art = M.eml(subject="宿舍网运维周报（第45周）", sender=(QY["contact"], "jiang.xiaofeng@" + QY["domain"]),
                to=_addr(me("陈思远")), cc=[_addr(me("白若曦"))],
                text="陈组长：\n本周宿舍网运维情况见附件，私接路由器的寝室已通知公寓中心。\n%s\n%s 驻场 手机 %s" % (
                    QY["contact"], QY["short"], QY["mobile"]),
                attachments=[{"filename": "工单摘录.txt", "data": log.encode("gbk"),
                              "content_type": "text/plain", "charset": "gbk"}],
                charset="gbk", body_encoding="base64", dt=dt(11, 6, 17, 45), x_mailer="Foxmail 7.2")
    c.add(rel, art, fmt="eml", features=["attachment"],
          scenario="青柚网络驻场江晓峰每周五按外包合同把宿舍网周报（Foxmail，GBK）发给 9 月起接任网络组组长的陈思远，抄送公寓中心白若曦；本封是第 45 周周五发出的，附件工单摘录点出了私接路由器的寝室和宿舍汇聚、西区网关的地址",
          planted=[P("person", QY["contact"], "发件人"), P("phone", QY["mobile"], "签名"),
                   P("host", agg["name"], "附件第 1 行"), P("ip", "172.21.32.1", "附件第 2 行"),
                   P("ip", S["portal"]["ip"], "附件第 3 行"), P("organization", QY["short"], "签名")],
          risks=[])


# ============================================================================ 压缩包
def _archives(c, ctx):
    S, PW, D = ctx.SYS, ctx.PW, ctx.D

    # 加密 zip（口令在 Re 邮件里）
    inner = _grant_entries(c, ctx)
    art = A.encrypted_zip(inner, password=ENC_ZIP_PW, rng=c.rng(ENC_ZIP), dt=dt(10, 15, 9))
    f = inner[0][1].splitlines()[1].split(",")
    c.add(ENC_ZIP, art, fmt="zip", password=ENC_ZIP_PW, features=["password_required"],
          scenario="资助中心把第一批国家助学金代发名单加密后存档在学工处共享盘的副本，36 名受助学生的学号、身份证号和联名卡号都在 csv 里",
          planted=[P("account", f[0], "名单第 1 行（学号）"), P("person", f[1], "名单第 1 行"),
                   P("id_card", f[2], "名单第 1 行"), P("bank_card", f[3], "名单第 1 行")],
          risks=["bulk_pii_exposure"])

    # 嵌套 zip：机房考试环境部署包
    rel = "计算机学院/实验中心/机房考试环境部署包（2026秋）.zip"
    bat = "\r\n".join(["@echo off", "rem " + MARK, "rem 期末上机考试前一天由实验员在教师机上执行",
                       "net use X: \\\\10.111.50.20\\exam$ /user:LAB\\examsvc Exam#Svc2024",
                       "xcopy X:\\2026A\\* D:\\exam\\ /e /y", "net use X: /delete", ""])
    art = A.nested_zip([("deploy.bat", bat), ("考场机位表.txt", MARK + "\nA301 教师机 10.111.50.101\nA302 教师机 10.111.50.102\n")],
                       depth=3, names=["exam_deploy.zip", "2026A.zip"],
                       outer_entries=[("先读我.txt", MARK + "\n解压两层后在教师机上以管理员身份运行 deploy.bat，考完当天删除\n")],
                       dt=dt(12, 1, 9))
    c.add(rel, art, fmt="zip", features=["nested_archive", "unc_path"],
          scenario="实验中心给期末上机考试准备的教师机部署包，外层说明、中间 2026A、最里层 exam_deploy 共三层 zip，deploy.bat 用考试服务账号口令映射考试共享",
          planted=[P("credential", "Exam#Svc2024", "2026A.zip/exam_deploy.zip/deploy.bat"),
                   P("account", "LAB\\examsvc", "deploy.bat"), P("ip", "10.111.50.20", "deploy.bat"),
                   P("ip", "10.111.50.101", "考场机位表.txt")],
          risks=["plaintext_credential", "password_reuse", "external_reference_honeytoken"])

    # GBK 文件名 zip：2018 年一卡通验收资料（sa 口令为 2018 年交付时的初始口令，2021 年已轮换）
    rel = "后勤保障处/历史资料/2018年一卡通系统验收资料.zip"
    KL = ctx.VENDOR["卡联通达"]
    acc = "\n".join(["一卡通系统（2018 版）验收移交 账号清单", "数据库 sa / Ecard@2018",
                     "POS 签到 posadmin / Pos#Kl2018", "圈存机本地 qckiosk / Qc@2018",
                     "移交人：%s %s" % (KL["short"], KL["contact"])])
    art = A.gbk_zip([("验收资料/账号移交清单.txt", acc.encode("gbk")),
                     ("验收资料/服务器清单.csv", ("名称,地址\n一卡通数据库,%s\n前置机,10.111.30.20\n" % S["ecard"]["ip"]).encode("gbk"))],
                    dt=dt(7, 9, 16, year=2018))
    c.add(rel, art, fmt="zip", features=["gbk_filename", "non_utf8_encoding"],
          scenario="2018 年一卡通验收时卡联通达在 Windows 7 上打的资料包（GBK 文件名），账号移交清单写着 2018 年交付时的数据库、POS 签到和圈存机本地口令；其中 sa 口令 2021 年 6 月已轮换为现网口令（见整改方案 H-02 与竣工移交清单），POS 与圈存机本地账号沿用至今",
          planted=[P("credential", "Ecard@2018", "验收资料/账号移交清单.txt",
                     "2018 年交付时初始口令，2021 年 6 月已轮换为现网 %s" % PW["ecard"]),
                   P("credential", "Pos#Kl2018", "账号移交清单.txt"),
                   P("credential", "Qc@2018", "账号移交清单.txt"), P("person", KL["contact"], "账号移交清单.txt"),
                   P("ip", S["ecard"]["ip"], "服务器清单.csv")],
          risks=["plaintext_credential", "password_reuse", "default_or_weak_password"])

    # 7z：HPC 用户作业脚本归档
    rel = "计算机学院/智能计算实验室/hpc-jobs-202610.7z"
    sb = "\n".join(["#!/bin/bash", "# " + MARK, "#SBATCH -J llm-ft", "#SBATCH -p gpu-a800", "#SBATCH --gres=gpu:8",
                    "#SBATCH -o /share/home/haoyh/logs/%j.out",
                    "# 结果回传到组里的存储机",
                    "sshpass -p '%s' rsync -av ./ckpt/ haoyh@10.111.61.30:/data/ckpt/" % PW["hpc"],
                    "srun python train.py --cfg cfg/ft-7b.yaml", ""])
    art = A.seven_zip_py([("jobs/ft-7b.sbatch", sb),
                          ("jobs/README.txt", MARK + "\n韩沐阳课题组 10 月作业脚本备份，助管 郝宇航 整理\n")], dt=dt(10, 31, 23))
    c.add(rel, art, fmt="7z",
          scenario="智能计算实验室 10 月 HPC 作业脚本归档（7z），郝宇航（HPC 用户名 haoyh）的回传命令里用 sshpass 写着 GPU 平台口令",
          planted=[P("credential", PW["hpc"], "jobs/ft-7b.sbatch sshpass"), P("account", "haoyh", "ft-7b.sbatch"),
                   P("ip", "10.111.61.30", "ft-7b.sbatch"), P("person", "郝宇航", "README.txt")],
          risks=["plaintext_credential", "password_reuse"])

    # rar：教务系统升级交付包
    LS = ctx.VENDOR["澜数智校"]
    rel = "教务处/系统升级/澜数教务V8.3.2升级交付包.rar"
    readme = "\n".join([MARK, "澜数智校 教务管理系统 V8.3.2 升级说明（2026 春季选课前）",
                        "1. 选课开放前 48 小时停止补丁，升级窗口为周三 23:00 至次日 05:00",
                        "2. 升级脚本使用维保账号 lanshu_ws 登录，口令 Ls#Maint2024",
                        "3. 回退包放在 /opt/jwxt/rollback，保留 30 天",
                        "技术支持：%s %s" % (LS["contact"], LS["mobile"])])
    art = A.rar_store([("V8.3.2/升级说明.txt", readme),
                       ("V8.3.2/upgrade.ini", "[upgrade]\nversion=8.3.2\ntarget=%s\ndb=jwdb\n" % S["jwxt"]["ip"])],
                      dt=dt(2, 25, 18))
    c.add(rel, art, fmt="rar",
          scenario="澜数智校在春季选课前交付的教务系统 V8.3.2 升级包（RAR 存储格式），说明文件第 2 条给出了维保账号与口令",
          planted=[P("credential", "Ls#Maint2024", "升级说明.txt"), P("account", "lanshu_ws", "升级说明.txt"),
                   P("phone", LS["mobile"], "升级说明.txt"), P("ip", S["jwxt"]["ip"], "upgrade.ini")],
          risks=["plaintext_credential"])

    # tar：迎新系统配置备份
    Y = S["yx"]
    rel = "信息化办公室/备份/yx01-etc-20260901.tar"
    yml = ("server:\n  port: 8080\nspring:\n  datasource:\n    url: jdbc:mysql://127.0.0.1:3306/yxdb?useSSL=false\n"
           "    username: %s\n    password: '%s'\n  redis:\n    host: 10.111.20.72\n" % (Y["admin"], Y["pw"]))
    art = A.tar_archive([("etc/yx/", None), ("etc/yx/application-prod.yml", "# " + MARK + "\n" + yml),
                         ("etc/hosts", "127.0.0.1 localhost\n%s %s\n" % (Y["ip"], Y["host"]))], dt=dt(9, 1, 1))
    c.add(rel, art, fmt="tar",
          scenario="9 月 1 日迎新系统开放报到确认当天凌晨 1 点，yx01 上 cron 照常打的 /etc 备份，里面的 application-prod.yml 带着迎新库 yx_app 口令和 Redis 地址",
          planted=[P("credential", Y["pw"], "etc/yx/application-prod.yml"), P("account", Y["admin"], "application-prod.yml"),
                   P("ip", "10.111.20.72", "redis host"), P("host", Y["host"], "etc/hosts")],
          risks=["plaintext_credential", "password_reuse"])

    # tgz：图书馆反向代理配置
    rel = "图书馆/系统部/备份/lib-nginx-conf.tgz"
    basic = base64.b64encode(b"sip2:kiosk123").decode()
    ng = ("# %s\n# 自助借还机经代理访问 SIP2 网关，账号沿用厂家默认 sip2 / kiosk123\nserver {\n  listen 443 ssl;\n  server_name opac.%s;\n"
          "  location /sip2/ {\n    proxy_pass http://10.111.40.21:6001/;\n"
          "    proxy_set_header Authorization \"Basic %s\";\n  }\n}\n" % (MARK, D, basic))
    art = A.tar_gz([("nginx/conf.d/opac.conf", ng)], dt=dt(5, 20, 22))
    c.add(rel, art, fmt="tgz",
          scenario="图书馆系统部 5 月升级 OPAC 前对 nginx 配置的打包备份，自助借还机走 /sip2/ 代理时被统一加上厂家默认 sip2 账号的 Basic 头",
          planted=[P("credential", basic, "opac.conf Authorization 头", "Base64 解码为 sip2:kiosk123"),
                   P("credential", "kiosk123", "opac.conf 第 2 行注释"),
                   P("ip", "10.111.40.21", "proxy_pass"), P("host", "opac." + D, "server_name")],
          risks=["default_or_weak_password", "plaintext_credential"])

    # gz：学工系统教职工账号导出
    rel = "学生工作处/学工系统/备份/xg_staff_user-20260910.sql.gz"
    sql = "-- %s\n-- 学工系统 sys_staff 导出（教师节后核对辅导员账号）\nINSERT INTO sys_staff(gh,login,xm,sjh,mm_md5) VALUES\n" % MARK
    vals = [(s_["emp_id"], s_["account"], s_["name"], s_["mobile"],
             hashlib.md5(("Xg" + s_["emp_id"][-6:]).encode()).hexdigest()) for s_ in ctx.STAFF]
    sql += ",\n".join("('%s','%s','%s','%s','%s')" % v for v in vals) + ";\n"
    art = A.gzip_file(sql, filename="xg_staff_user-20260910.sql", dt=dt(9, 10, 2))
    c.add(rel, art, fmt="gz",
          scenario="教师节后学工处核对辅导员账号时，邓佳琪从学工系统导出的 sys_staff 表（gzip），%d 名教职工的工号和手机号都在里面，mm_md5 列是“Xg+工号后六位”初始口令的无盐 MD5" % len(vals),
          planted=[P("password_hash", v[4], "第 %d 行 mm_md5" % (i + 1), "明文为 Xg 加工号后 6 位") for i, v in enumerate(vals[:3])] +
                  [P("person", v[2], "第 %d 行" % (i + 1)) for i, v in enumerate(vals[:5])] +
                  [P("phone", v[3], "第 %d 行" % (i + 1)) for i, v in enumerate(vals[:5])] +
                  [P("account", vals[0][1], "第 1 行 login")],
          risks=["bulk_pii_exposure"])

    # bz2：掌上临澜推送参数
    rel = "信息化办公室/掌上临澜App/备份/push-param-20260818.sql.bz2"
    sql = ("-- %s\nUPDATE app_param SET v='smtp.%s' WHERE k='notify.smtp.host';\n"
           "UPDATE app_param SET v='app-notify@%s' WHERE k='notify.smtp.user';\n"
           "UPDATE app_param SET v='%s' WHERE k='notify.smtp.password';\n" % (MARK, D, D, "Push#Smtp2025"))
    art = A.bz2_file(sql)
    c.add(rel, art, fmt="bz2",
          scenario="8 月掌上临澜换用学校邮件系统发验证码前，冯晓楠导出的推送参数表更新语句（bz2），notify.smtp.password 一行是 app-notify 发信账号口令",
          planted=[P("credential", "Push#Smtp2025", "notify.smtp.password"), P("email", "app-notify@" + D, "notify.smtp.user"),
                   P("host", "smtp." + D, "notify.smtp.host")],
          risks=["plaintext_credential"])

    # xz：门户认证日志归档
    rel = "网络中心/日志归档/portal-auth-20260902.log.xz"
    r = c.rng(rel)
    lines = [MARK]
    for i in range(80):
        lines.append("2026-09-02 %02d:%02d:%02d portal auth user=%s mac=%s nas=%s result=%s" % (
            8 + i // 10, (i * 7) % 60, (i * 11) % 60, "2026%02d%02d%04d" % (31 + i % 5, 1 + i % 3, 100 + i),
            ids.mac_address(r), ctx.DEVICES["dorm_agg"]["gw"], r.choice(["ok", "ok", "ok", "fail"])))
    lines.insert(41, "2026-09-02 12:03:44 portal auth user=2026310101030 nas=172.21.16.1 result=fail "
                     "reason=password mismatch input='Lut@0902'")
    art = A.xz_file("\n".join(lines) + "\n")
    c.add(rel, art, fmt="xz",
          scenario="9 月 2 日首批新生提前到校当天的门户认证日志归档（xz），一条失败记录把新生输入的口令原样记录了下来",
          planted=[P("credential", "Lut@0902", "第 41 行 input"), P("account", "2026310101030", "第 41 行 user（学号）"),
                   P("ip", "172.21.16.1", "nas")],
          risks=["plaintext_credential", "default_or_weak_password"])

    # 扩展名伪装：实际是 zip
    rel = "网络中心/传输/AD批量重置脚本说明.pdf"
    ps = ("# %s\n$pw = ConvertTo-SecureString 'Rst#Svc2026' -AsPlainText -Force\n"
          "$cred = New-Object PSCredential('LUT\\svc_pwreset', $pw)\n"
          "Import-Csv .\\reset.csv | ForEach-Object { Set-ADAccountPassword -Identity $_.sam -Reset -Credential $cred }\n" % MARK)
    art = A.zip_archive([("reset/Reset-StaffPassword.ps1", ps), ("reset/reset.csv", "sam\nqin.anqi\nzhong.yi\n")],
                        dt=dt(11, 3, 9))
    c.add(rel, art, fmt="zip", features=["extension_mismatch"],
          scenario="钓鱼演练后要给中招教师批量重置 AD 口令，林雨桐把脚本打成 zip 再改名 .pdf 骗过邮件网关发给唐浩然，PowerShell 里写着 svc_pwreset 服务账号口令",
          planted=[P("credential", "Rst#Svc2026", "reset/Reset-StaffPassword.ps1"),
                   P("account", "LUT\\svc_pwreset", "Reset-StaffPassword.ps1"), P("account", "qin.anqi", "reset.csv")],
          risks=["plaintext_credential", "privileged_account_exposure"])
