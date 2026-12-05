"""邮件与网页类：eml（转发嵌套、HTML、GBK、钓鱼样本）、msg（Outlook）、mht、html。"""
from __future__ import annotations

from fmtkit import images, mail, msg as MSG
from fmtkit.ooxml import docx as DX

from . import profile as PF
from .common import MARK, D, P, rng
from .profile import AG, CRED, DOMAIN, ORG, S, SVC, SYSTEMS, VENDORS

GOV = "linlan-gov.example"          # 委办局邮箱域名（虚构）
_AG_MAIL = {"rsj": ("hehui", "何慧"), "ybj": ("zhengkai", "郑凯")}


def _rcv(frm, ip, by, dt, for_addr):
    return mail.received_header(from_host=frm, from_ip=ip, by_host=by, dt=dt, for_addr=for_addr)


# =====================================================================================================
def m01_forward_handover(c):
    path = "邮件/转发_共享平台数据库账号交接.eml"
    fang, wu, wei, lu = S("方振东"), S("吴启明"), S("魏国栋"), S("卢一鸣")
    sj = SYSTEMS["share"]
    conn = "jdbc:oracle:thin:@%s:%d/%s" % (sj["db_host"], sj["db_port"], sj["db_name"])
    orig = mail.eml(
        subject="共享平台数据库账号交接说明（8 月 21 日）", sender=(wu.name, wu.email), to=[(fang.name, fang.email)],
        text=("方老师：\n\n您好！按照上周交接会议的安排，现将政务数据共享交换平台数据库的应用账号信息交接如下，请查收。\n\n"
              "数据库：Oracle 19c，服务名 %s，监听 %s:%d\n应用账号：%s\n口令：%s\n连接串：%s\n\n"
              "该账号仅用于共享平台应用服务器连接，权限为业务表读写，不含 DBA 角色。交接完成后我们将不再保留该口令，"
              "请贵单位尽快安排更换。如需了解表空间规划，可参考运维手册第 4 章。\n\n"
              "吴启明\n青篁信息技术有限公司　项目经理\n电话：%s\n") % (sj["db_name"], sj["db_host"], sj["db_port"], sj["db_user"],
                                                             CRED["share_db"], conn, wu.mobile),
        dt=D(2026, 8, 21, 9, 12), received=[_rcv("mail.qinghuang-it.example", "198.51.100.41", "mail01." + DOMAIN, D(2026, 8, 21, 9, 12),
                                               fang.email)], x_mailer="Foxmail 7.2")
    html = ("<div style=\"font-family:'Microsoft YaHei',sans-serif;font-size:14px\"><p>魏科长、卢工：</p>"
            "<p>青篁信息送来的共享平台数据库账号交接邮件，原邮件见附件。我已核对过连接串，请网络安全科按流程安排"
            "口令更换并纳入堡垒机托管。有两点需要说明：</p><ol><li>应用账号只在应用服务器 <b>%s</b> 上使用；</li>"
            "<li>历史上该账号的口令在多个配置文件里出现过，更换时需同步检查。</li></ol><p>方振东　信息中心　数据库管理员<br>"
            "电话 %s</p><p style=\"color:#888\">此邮件为内部工作邮件，请勿转发。</p></div>") % (sj["ip"], fang.mobile)
    art = mail.eml(subject="Fwd: 共享平台数据库账号交接说明（8 月 21 日）", sender=(fang.name, fang.email),
                   to=[(wei.name, wei.email), (lu.name, lu.email)], text="魏科长、卢工：\n\n转发青篁信息发来的共享平台数据库账号交接邮件，原邮件见附件。请按流程安排口令更换。\n\n方振东",
                   html=html, attachments=[("共享平台数据库账号交接说明.eml", orig, "message/rfc822")],
                   dt=D(2026, 8, 21, 10, 3), received=[_rcv("pc-fangzd." + DOMAIN, "10.61.40.57", "mail01." + DOMAIN, D(2026, 8, 21, 10, 3),
                                                          wei.email)], x_mailer="Microsoft Outlook 16.0")
    pl = [P("credential", CRED["share_db"], "附件 原邮件正文"), P("account", sj["db_user"], "附件 原邮件正文"),
          P("connection_string", conn, "附件 原邮件正文"), P("person", wu.name, "附件 原邮件发件人"), P("person", fang.name, "发件人"),
          P("email", wu.email, "附件 原邮件发件人"), P("email", fang.email, "发件人"), P("ip", sj["db_host"], "附件 原邮件正文")]
    c.add(path, art, pl)


# =====================================================================================================
def m02_open_permission(c):
    path = "邮件/关于开通委办局接口调用权限的通知.eml"
    sjg = S("宋婧")
    ags = [AG["rsj"], AG["ybj"], AG["scjgj"]]
    csvt = "单位,appKey,appSecret,前置机地址\r\n" + "".join("%s,%s,%s,%s\r\n" % (a.name, a.app_key, a.app_secret, a.ip) for a in ags)
    pix = "https://stat.%s/open.gif?mid=ln-sjgx-20261021-03" % DOMAIN
    portal = "https://%s/apply" % SYSTEMS["share"]["domain"]
    html = ("<html><body style=\"font-family:SimSun,serif;font-size:14px\"><p>市人社局、市医保局、市市场监管局数据联络员：</p>"
            "<p>根据你单位提交的《政务数据共享申请表》和 10 月 20 日数据对接会的意见，现已为你单位开通共享平台接口调用权限，"
            "相关调用凭证见附件。请注意：</p><p>1. appSecret 仅限数据联络员本人保存，不得转发；<br>"
            "2. 接口调用须从申请表登记的前置机地址发起，其他地址将被网关拒绝；<br>"
            "3. 首次调用前请登录共享平台门户 <a href=\"%s\">%s</a> 核对授权接口清单；<br>"
            "4. 凭证有效期一年，临期由平台提醒续期。</p><p>如有问题请联系数据资源处 %s（%s）。</p>"
            "<p>临澜市政务服务和数据管理局　数据资源处<br>数据共享科　%s</p><img src=\"%s\" width=\"1\" height=\"1\" alt=\"\"></body></html>"
            ) % (portal, portal, sjg.name, sjg.ext, sjg.name, pix)
    art = mail.eml(subject="关于开通委办局接口调用权限的通知", sender=(sjg.name, sjg.email),
                   to=[(AG["rsj"].contact, "hehui@rsj." + GOV), (AG["ybj"].contact, "zhengkai@ybj." + GOV),
                       (AG["scjgj"].contact, "zhaolijun@%s" % PF.ag_domain("scjgj"))],
                   cc=[("魏国栋", S("魏国栋").email)],
                   text="各位联络员：\n\n你单位的政务数据共享接口调用权限已开通，凭证见附件，请妥善保管，详情见 HTML 正文。\n\n宋婧\n数据资源处",
                   html=html, attachments=[("接口调用凭证表.csv", csvt.encode("utf-8-sig"), "text/csv")],
                   dt=D(2026, 10, 21, 16, 48), received=[_rcv("oa." + DOMAIN, SYSTEMS["oa"]["ip"], "mail01." + DOMAIN,
                                                            D(2026, 10, 21, 16, 48), "hehui@rsj." + GOV)], x_mailer="LinMail XT 5.2（临澜政务邮件）")
    pl = [P("access_key", ags[0].app_key, "附件 接口调用凭证表.csv"), P("access_key", ags[1].app_key, "附件 接口调用凭证表.csv"),
          P("access_key", ags[2].app_secret, "附件 接口调用凭证表.csv"), P("url", pix, "HTML 正文 1x1 外链图片"),
          P("url", portal, "HTML 正文链接"), P("person", sjg.name, "发件人"), P("email", "hehui@rsj." + GOV, "收件人"),
          P("email", "zhengkai@ybj." + GOV, "收件人"), P("email", "zhaolijun@%s" % PF.ag_domain("scjgj"), "收件人"),
          P("organization", "市人社局", "正文称谓")]
    c.add(path, art, pl)


# =====================================================================================================
def m03_password_notice_msg(c):
    path = "邮件/【口令通知】加密文件打开口令.msg"
    lu = S("卢一鸣")
    body = ("各处室经办人：\r\n\r\n近期因工作需要，网络安全科向各处室下发了几份加密文件。按照“文件与口令分离、通过不同渠道传递”的要求，"
            "现将其中三份的打开口令通知如下，请收到文件的同志核对后妥善保管，使用完毕请删除本邮件。\r\n\r\n"
            "1. 《关于2026年度政务云资源扩容采购预算的请示》（docx）：%s\r\n"
            "2. 《委办局接口调用凭证清单》（pdf）：%s\r\n"
            "3. 统一身份认证平台证书包（p12）：%s\r\n\r\n"
            "口令使用说明：以上口令仅用于打开对应文件，不得用于任何系统登录；文件打开后请另存为不加密副本前先报网络安全科备案。"
            "其余加密文件的口令已另行用文本方式通知。\r\n\r\n网络安全科　%s\r\n电话：%s\r\n") % (CRED["docx_budget"], CRED["pdf_gxpz"],
                                                                                CRED["p12_ids"], lu.name, lu.ext)
    note = "附件为《加密文件口令使用规范（试行）》，请阅读后执行。\r\n1. 口令由网络安全科统一生成，不得自行修改。\r\n2. 口令传递与文件传递分开渠道。\r\n3. 使用完毕及时销毁口令记录。\r\n"
    art = MSG.msg_file(subject="【口令通知】加密文件打开口令", body=body, sender_name=lu.name, sender_email=lu.email,
                       to=[("办公室", "bgs@" + DOMAIN), ("计划财务处", "jhcw@" + DOMAIN), ("电子政务处", "dzzw@" + DOMAIN)],
                       cc=[(S("魏国栋").name, S("魏国栋").email)], attachments=[("加密文件口令使用规范（试行）.txt", note.encode("utf-8"))],
                       dt=D(2026, 11, 6, 15, 20), importance=2)
    pl = [P("credential", CRED["docx_budget"], "正文第 1 项", "用于打开 公文/加密_关于2026年度政务云资源扩容采购预算的请示.docx"),
          P("credential", CRED["pdf_gxpz"], "正文第 2 项", "用于打开 数据共享/加密_委办局接口调用凭证清单.pdf"),
          P("credential", CRED["p12_ids"], "正文第 3 项", "用于打开 证书/统一身份认证/ids.linlan-data.example.p12"), P("person", lu.name, "发件人"), P("email", lu.email, "发件人")]
    c.add(path, art, pl)


# =====================================================================================================
def m04_cloud_receipt(c):
    path = "邮件/政务云资源开通回执_第三批.eml"
    deng, sl = S("邓佳怡"), S("邵凌峰")
    qy = VENDORS["qiyun"]
    # 网段与《政务云资源申请表（第三批）》一致：公安局 10.61.12.0/26、卫健委 10.61.12.64/26、自然资源和规划局 10.61.13.64/26
    ips = ["10.61.12.11", "10.61.12.75", "10.61.13.75"]
    lst = ("序号,虚拟机名称,内网地址,配置,操作系统\r\n1,gov-pol-pre01,%s,8C32G,麒麟V10\r\n2,gov-wjw-pre01,%s,4C16G,麒麟V10\r\n"
           "3,gov-zrzy-app01,%s,16C64G,麒麟V10\r\n") % tuple(ips)
    text = ("邵老师您好：\n\n第三批政务云资源首批 8 台虚拟机（公安局、卫健委、自然资源和规划局三个单位）已于今天上午开通完毕，"
            "其余单位的虚拟机按申请表排期陆续交付，开通清单见附件。其中前三台已完成网络联通测试：\n\n"
            "  gov-pol-pre01   %s\n  gov-wjw-pre01   %s\n  gov-zrzy-app01  %s\n\n"
            "所有虚拟机均基于 kylin-v10-tpl-202609 模板创建，模板 root 账号口令为 %s，请贵局收到后立即登录修改，"
            "并通过堡垒机纳管。我们的运维人员后续不会保留该口令。\n\n如有疑问请随时联系。\n\n"
            "邓佳怡\n%s　客户经理\n电话：%s\n") % (ips[0], ips[1], ips[2], CRED["cloud_root"], qy["name"], deng.mobile)
    art = mail.eml(subject="政务云资源开通回执（第三批）", sender=(deng.name, deng.email), to=[(sl.name, sl.email)],
                   cc=[("彭博", S("彭博").email)], text=text, attachments=[("第三批开通清单.csv", lst.encode("gbk"), "text/csv")],
                   dt=D(2026, 10, 12, 11, 36), charset="gbk", x_mailer="Foxmail 7.2",
                   received=[_rcv("mail." + qy["domain"], "203.0.113.57", "mail01." + DOMAIN, D(2026, 10, 12, 11, 36), sl.email)])
    pl = [P("credential", CRED["cloud_root"], "正文第 2 段（root 账号口令）"), P("account", "root", "正文第 2 段"),
          P("ip", ips[0], "正文 / 附件清单"), P("ip", ips[1], "正文 / 附件清单"), P("ip", ips[2], "正文 / 附件清单"),
          P("person", deng.name, "发件人"), P("email", deng.email, "发件人"), P("organization", qy["name"], "签名")]
    c.add(path, art, pl)


# =====================================================================================================
def m05_dengbao_submit_msg(c):
    path = "邮件/等保测评整改材料提交.msg"
    yao, hou, xia, wei = S("姚佳琪"), S("侯思琪"), S("夏文斌"), S("魏国栋")
    tc = VENDORS["tuochuan"]
    unc = r"\\fs01.%s\网络安全科\等保2026\整改证据" % DOMAIN
    d = DX.DocxBuilder(author=yao.name, dt=D(2026, 5, 6, 16, 0))
    d.title("等级保护测评问题整改情况说明（第一批）")
    d.heading("一、整改完成情况", 1)
    d.paragraph("截至 2026 年 5 月 6 日，三个被测系统共完成整改 29 项，其中高风险 4 项（边界访问控制、共享账号回收、sa 账号替换、"
                "培训账号删除），中风险 19 项，低风险 6 项。其余问题正在按计划推进，预计 6 月上旬完成。")
    d.paragraph("整改证据已按问题编号归档，包括配置截图、变更审批单、账号回收清单和日志审计配置，目录见邮件正文。")
    d.footer(MARK)
    d.properties(title="整改情况说明（第一批）", author=yao.name, company=ORG)
    body = ("侯经理、夏老师：\r\n\r\n你们好！\r\n\r\n我局三个系统的第一批整改材料已整理完毕，请查收。整改证据已上传至局文件服务器，"
            "路径如下：\r\n\r\n    %s\r\n\r\n该目录已为拓川安全开通只读权限（账号由网络安全科另行通知）。请你们在 5 月 13 日前反馈核验意见，"
            "对于核验不通过的项目，我们将在 5 月 20 日前补充整改。\r\n\r\n谢谢！\r\n\r\n姚佳琪\r\n临澜市政务服务和数据管理局　网络安全科　等级保护专员\r\n"
            "电话：%s　手机：%s\r\n") % (unc, yao.ext, yao.mobile)
    art = MSG.msg_file(subject="等保测评整改材料提交（第一批）", body=body, sender_name=yao.name, sender_email=yao.email,
                       to=[(hou.name, hou.email), (xia.name, xia.email)], cc=[(wei.name, wei.email)],
                       attachments=[("整改情况说明（第一批）.docx", d.build().data)], dt=D(2026, 5, 6, 16, 22))
    pl = [P("url", unc, "正文"), P("person", yao.name, "发件人"), P("person", hou.name, "收件人"), P("email", yao.email, "发件人"),
          P("email", hou.email, "收件人"), P("phone", yao.mobile, "签名"), P("department", "网络安全科", "签名")]
    c.add(path, art, pl)


# =====================================================================================================
def m06_phishing_sample(c):
    path = "邮件/钓鱼邮件样本_统一身份认证密码到期提醒.eml"
    login = "http://ids-linlan-data.example/sso/login?redirect=%2Fportal"
    pix = "http://track.ids-linlan-data.example/o.gif?u=cmVjaXBpZW50"
    spoof = "no-reply@ids-linlan-data.example"
    victim = S("钱志刚")
    html = ("<html><body style=\"font-family:Arial,'Microsoft YaHei';font-size:14px\"><table width=\"600\" style=\"border:1px solid #ddd\">"
            "<tr><td style=\"background:#1d4f91;color:#fff;padding:10px\">临澜市政务统一身份认证平台</td></tr><tr><td style=\"padding:16px\">"
            "<p>尊敬的用户 钱志刚：</p><p>系统检测到您的统一身份认证账号密码将于 <b>24 小时内</b>到期，到期后将无法登录 OA、一网通办等系统。"
            "为避免影响工作，请立即点击下方按钮完成密码更新：</p><p><a href=\"%s\" style=\"background:#d9534f;color:#fff;padding:8px 18px;"
            "text-decoration:none\">立即更新密码</a></p><p>如果按钮无法点击，请复制链接到浏览器：%s</p>"
            "<p style=\"color:#999\">本邮件由系统自动发出，请勿回复。信息中心　统一身份认证平台</p></td></tr></table>"
            "<img src=\"%s\" width=\"1\" height=\"1\"></body></html>") % (login, login, pix)
    art = mail.eml(subject="【重要】您的统一身份认证密码即将到期，请立即更新", sender=("统一身份认证平台", spoof),
                   to=[(victim.name, victim.email)], reply_to=spoof,
                   text="尊敬的用户：您的统一身份认证密码将于24小时内到期，请访问 %s 更新密码。" % login, html=html,
                   dt=D(2026, 10, 9, 8, 41), x_mailer="PHPMailer 6.5",
                   received=[_rcv("mail-relay.ids-linlan-data.example", "192.0.2.77", "mail01." + DOMAIN, D(2026, 10, 9, 8, 41), victim.email),
                             _rcv("unknown", "192.0.2.201", "mail-relay.ids-linlan-data.example", D(2026, 10, 9, 8, 40), victim.email)],
                   extra_headers=[("X-Original-Sender-IP", "192.0.2.201"), ("X-Report-By", S("魏国栋").email)])
    pl = [P("url", login, "HTML 正文按钮与纯文本"), P("url", pix, "HTML 正文 1x1 跟踪像素"), P("domain", "ids-linlan-data.example", "发件人域名"),
          P("email", spoof, "发件人"), P("email", victim.email, "收件人")]
    c.add(path, art, pl)


# =====================================================================================================
def m07_new_staff_notice(c):
    path = "邮件/新员工统一身份认证账号开通通知.eml"
    wc = S("汪晨曦")
    names = [("苗天宇", "miaotianyu"), ("付婷婷", "futingting")]
    portal = "https://%s/" % SYSTEMS["ids"]["domain"]
    text = ("苗天宇、付婷婷同志：\n\n欢迎加入临澜市政务服务和数据管理局。你们的统一身份认证账号已开通，信息如下：\n\n"
            "登录地址：%s\n账号：%s（苗天宇）、%s（付婷婷）\n初始口令：%s\n\n账号用于登录 OA、一网通办后台、邮件和培训平台。"
            "请在 10 月 15 日前登录并修改初始口令，口令至少 12 位。首次登录需绑定手机号用于短信验证。\n\n"
            "如遇登录问题，请联系电子政务处 汪晨曦，电话 %s。\n\n电子政务处　统一身份认证平台管理员\n") % (
        portal, names[0][1], names[1][1], CRED["init_pwd"], wc.ext)
    html = ("<p>苗天宇、付婷婷同志：</p><p>欢迎加入临澜市政务服务和数据管理局。你们的统一身份认证账号已开通：</p><table border=\"1\" cellpadding=\"6\">"
            "<tr><th>姓名</th><th>账号</th><th>初始口令</th></tr><tr><td>苗天宇</td><td>%s</td><td>%s</td></tr>"
            "<tr><td>付婷婷</td><td>%s</td><td>%s</td></tr></table><p>登录地址：<a href=\"%s\">%s</a>，请在 10 月 15 日前修改初始口令。</p>"
            "<p>电子政务处 汪晨曦　%s</p>") % (names[0][1], CRED["init_pwd"], names[1][1], CRED["init_pwd"], portal, portal, wc.ext)
    art = mail.eml(subject="统一身份认证平台账号开通通知", sender=(wc.name, wc.email),
                   to=[(names[0][0], names[0][1] + "@" + DOMAIN), (names[1][0], names[1][1] + "@" + DOMAIN)],
                   cc=[("人事处", S("吕萌").email)], text=text, html=html, dt=D(2026, 10, 12, 9, 25),
                   x_mailer="LinMail XT 5.2（临澜政务邮件）", body_encoding="quoted-printable")
    pl = [P("credential", CRED["init_pwd"], "正文 初始口令"), P("account", names[0][1], "正文 账号"), P("account", names[1][1], "正文 账号"),
          P("person", names[0][0], "收件人"), P("person", names[1][0], "收件人"), P("email", names[0][1] + "@" + DOMAIN, "收件人"),
          P("email", names[1][1] + "@" + DOMAIN, "收件人"), P("url", portal, "正文")]
    c.add(path, art, pl)


# =====================================================================================================
def m08_cms_mht(c):
    path = "网页/网站群后台_栏目管理页面另存.mht"
    fan = S("范思远")
    cms = SYSTEMS["cms"]
    token = "cmsTK_8e1c7d4ab92f4660b53a17c0de9f2a45"
    shot = images.table_screenshot([["站点", "服务器地址", "状态"], ["临澜市政府门户 www", cms["ip"], "运行中"],
                                    ["政务公开平台", cms["ip2"], "运行中"], ["局机关子站", cms["ip"], "运行中"]],
                                   title="网站群 · 站点节点状态", fmt="png", style="web", size=14)
    html = ("<html><head><meta charset=\"utf-8\"><title>网站群管理系统 - 栏目管理</title></head><body>"
            "<div style=\"background:#14538f;color:#fff;padding:8px\">临澜市政府网站群管理系统　当前用户：%s（超级管理员）</div>"
            "<h3>栏目管理 / 政务公开 / 规范性文件</h3><table border=\"1\" cellpadding=\"4\"><tr><th>栏目编号</th><th>栏目名称</th><th>文章数</th><th>操作</th></tr>"
            "<tr><td>ZWGK-0201</td><td>局规范性文件</td><td>38</td><td>编辑 / 排序 / 删除</td></tr>"
            "<tr><td>ZWGK-0202</td><td>政策解读</td><td>71</td><td>编辑 / 排序 / 删除</td></tr>"
            "<tr><td>ZWGK-0203</td><td>数据开放公告</td><td>24</td><td>编辑 / 排序 / 删除</td></tr></table>"
            "<p><img src=\"images/nodes.png\" alt=\"站点节点状态\"></p>"
            "<script>window.__SESSION__ = {token: \"%s\", user: \"%s\", base: \"https://%s/admin\"};</script>"
            "<p style=\"color:#888\">会话令牌有效期 8 小时。页面另存时间：2026-08-18 17:35</p></body></html>") % (cms["admin"], token, cms["admin"], cms["domain"])
    art = mail.mht(html=html, resources=[("images/nodes.png", shot.data)], title="网站群管理系统 - 栏目管理",
                   page_url="https://%s/admin/column/list" % cms["domain"], dt=D(2026, 8, 18, 17, 35), style="blink")
    pl = [P("account", cms["admin"], "页头与脚本 user 字段"), P("access_key", token, "页面脚本 __SESSION__.token"),
          P("url", "https://%s/admin" % cms["domain"], "页面脚本 base"), P("url", "https://%s/admin/column/list" % cms["domain"], "Content-Location"),
          P("ip", cms["ip"], "内嵌截图（OCR）")]
    c.add(path, art, pl, ocr_text=shot.meta["ocr_lines"])


# =====================================================================================================
def m09_api_doc_html(c):
    path = "数据共享/政务数据共享平台_接口文档在线版.html"
    sj = SYSTEMS["share"]
    ak = AG["gaj"].app_key
    joint_pwd = "Joint#Sjgx0719"
    base = "https://%s/gateway/v1" % sj["gw_domain"]
    pix = "https://stat.%s/api-doc.gif?page=sjgx-v1" % DOMAIN
    js = "https://stat.%s/api-doc.js" % DOMAIN
    ref = "https://%s/docs/sign-spec" % sj["domain"]
    body = ("<h2>1. 接口调用概述</h2><p>共享平台网关地址：<code>%s</code>。所有接口采用 HTTPS 与 JSON，请求头必须携带 <code>X-App-Key</code>、"
            "<code>X-Timestamp</code> 与 <code>X-Sign</code>。签名方法见 <a href=\"%s\">签名规范</a>。</p>"
            "<h2>2. 自然人基础信息核验</h2><p><code>POST %s/person/verify</code>，请求体：</p>"
            "<pre>{\"name\": \"张三\", \"idCardHash\": \"&lt;SM3 摘要&gt;\", \"scene\": \"zwfw-prefill\"}</pre>"
            "<p>返回 <code>verifyResult</code>（一致 / 不一致 / 无记录），不直接返回证件号。联调环境 appKey 示例：<code>%s</code>。</p>"
            "<h2>3. 错误码</h2><table border=\"1\" cellpadding=\"4\"><tr><th>code</th><th>说明</th></tr><tr><td>1001</td><td>签名错误</td></tr>"
            "<tr><td>1004</td><td>来源 IP 不在白名单</td></tr><tr><td>1029</td><td>调用频率超限</td></tr></table>"
            "<h2>4. 联系方式</h2><p>共享平台接口联调请联系青篁信息欧阳俊，或数据资源处宋婧。</p>") % (base, ref, base, ak)
    art = mail.html_page(title="政务数据共享平台 接口文档（在线版）", body_html=body, tracking_pixel=pix, script_src=js,
                         links=[("签名规范文档", ref)], author="青篁信息技术有限公司",
                         comment="联调环境测试账号：sjgx_joint，口令 %s（7 月联调结束后删除）" % joint_pwd)
    pl = [P("url", base, "正文 1 段"), P("url", pix, "外链统计像素"), P("url", ref, "签名规范链接"),
          P("access_key", ak, "第 2 节 appKey 示例"), P("credential", joint_pwd, "HTML 注释（联调测试账号）")]
    c.add(path, art, pl)


def run(c):
    m01_forward_handover(c)
    m02_open_permission(c)
    m03_password_notice_msg(c)
    m04_cloud_receipt(c)
    m05_dengbao_submit_msg(c)
    m06_phishing_sample(c)
    m07_new_staff_notice(c)
    m08_cms_mht(c)
    m09_api_doc_html(c)
