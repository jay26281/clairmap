"""邮件与网页：eml（5）、Outlook msg（2）、内网门户 html、MHT 网页归档。"""
from __future__ import annotations

import datetime as dt

from fmtkit import images, mail
from fmtkit.msg import msg_file
from fmtkit.ooxml.xlsx import XlsxBuilder

import lcb_profile as PF
from lcb_core import R, Res, P, gen, people
from lcb_util import D, TM, mail_of, mob, reset_date, reset_tellers, who

CRED, ENC, S = PF.CRED, PF.ENC, PF.SYSTEMS
DOM, FULL = PF.DOM, PF.FULL


def _addr(name):
    return "%s <%s>" % (name, mail_of(name))


def _recv(frm_host, frm_ip, by_host, t, for_addr):
    return mail.received_header(from_host=frm_host, from_ip=frm_ip, by_host=by_host, dt=t, for_addr=for_addr)


# ======================================================================= 恒通自助回复：ATM 远程维护账号开通（带附件，组 C）
@gen("邮件/ATM远程维护账号开通（恒通自助）.eml")
def _ht_mail(path):
    ht = PF.PARTNERS["HT"]
    qin, xiong = ht["contacts"][1], ht["contacts"][0]
    wg = PF.VPN
    t = D(2026, 10, 12, 16, 48)
    att = ("ATM 远程维护开通说明（恒通自助 → 澜川银行运行管理部）\r\n"
           "一、接入方式\r\n  1. 使用 WireGuard 客户端，接入点 %s:51820，对端公网地址 %s；\r\n  2. 分配的隧道地址 10.12.241.11/32，只允许访问 10.12.31.0/24。\r\n"
           "二、维护账号\r\n  账号 htmaint，口令 %s，仅在每日 09:00 至 18:00 有效；\r\n  电子日志上传使用 ejup，口令由工程师首次登录后自行修改。\r\n"
           "三、使用约束\r\n  不得在非维护窗口登录；变更参数前须取得谢玲书面确认。\r\n" % (wg["wg"], wg["wg_ip"], CRED["atm_vendor"]))
    text = ("谢玲您好：\n\n按您 10 月 9 日邮件的要求，并依据合同附件三，我们已为现场工程师秦朗开通 ATM 远程维护所需的访问信息，汇总如下：\n\n"
            "1. WireGuard 接入点：%s（%s），端口 51820；\n2. 维护账号：htmaint，口令 %s；\n3. 隧道地址：10.12.241.11，访问范围限定 ATM 前置区 10.12.31.0/24。\n\n"
            "详细步骤见附件《ATM 远程维护开通说明》。请您确认源地址已在贵行防火墙放通，确认后我们安排秦朗在 10 月 14 日上午做一次联通测试，"
            "测试期间不会下发任何参数。\n\n如口令需要变更，请直接回复本邮件，我们会通知秦朗同步修改终端上的保存项。\n\n"
            "> 谢玲 2026-10-09 10:22 写道：\n> 请提供第四季度 ATM 远程维护的接入方式，并确认账号责任人。\n\n"
            "此致\n敬礼！\n\n熊伟\n恒通自助设备服务有限公司 服务经理\n电话：%s　邮箱：%s\n" % (wg["wg"], wg["wg_ip"], CRED["atm_vendor"], xiong["mobile"], xiong["email"]))
    art = mail.eml(subject="回复：【恒通自助】ATM 远程维护账号开通及接入信息", sender="%s <%s>" % (xiong["name"], xiong["email"]), to=[_addr("谢玲")],
                   cc=["%s <%s>" % (qin["name"], qin["email"])], text=text, attachments=[("ATM远程维护开通说明.txt", att.encode("utf-8"), "text/plain")],
                   received=[_recv("mail-gw." + ht["domain"], "198.51.100.37", "mx." + DOM, t, mail_of("谢玲")),
                             _recv("pc-xiongwei." + ht["domain"], "192.0.2.58", "mail-gw." + ht["domain"], t - dt.timedelta(seconds=4), mail_of("谢玲"))],
                   x_mailer="Foxmail 7.2.25.170", dt=t)
    pl = [P("credential", CRED["atm_vendor"], "正文第 2 点与附件第二节", "恒通 ATM 远程维护账号"), P("account", "htmaint", "正文第 2 点"), P("host", wg["wg"], "正文第 1 点"),
          P("ip", wg["wg_ip"], "正文第 1 点"), P("cidr", "10.12.31.0/24", "正文第 3 点"),
          P("ip", "10.12.241.11", "正文第 3 点"), P("phone", xiong["mobile"], "签名"), P("email", xiong["email"], "签名"), P("email", qin["email"], "抄送"),
          P("organization", ht["name"], "签名"), P("person", xiong["name"], "签名"), P("person", qin["name"], "抄送"), P("person", "谢玲", "收件人")]
    return Res(art, pl)


# ======================================================================= 转发嵌套：可疑交易报送材料
@gen("邮件/转发：三季度可疑交易报告报送材料.eml")
def _fwd_sar(path):
    cs = PF.customers("fwd_sar", 2)
    t0, t1 = D(2026, 10, 23, 17, 5), D(2026, 10, 24, 9, 12)
    orig_text = ("曾总、各位同事：\n\n城东支行 2026 年第三季度发现的两笔可疑交易材料已整理完毕，请合规部审核后随季度报告一并报送。\n\n"
                 "一、客户 %s，身份证号 %s，借记卡 %s，手机号 %s。9 月 5 日至 9 月 12 日账户收到 11 笔小额转入后一次性取现 9.5 万元，客户称为“亲戚周转”，但无法提供来源说明。\n\n"
                 "二、客户 %s，身份证号 %s，借记卡 %s，手机号 %s。账户 8 月开立，9 月连续 6 天夜间在 ATM 转出，每笔金额均在 4.9 万元以下，疑似规避大额交易报告。\n\n"
                 "两位客户的柜面影像与交易流水已上传至反洗钱监测系统，案例编号分别为 STR-0917-03 与 STR-0921-11。\n\n城东支行 反洗钱联络员　谭秀兰\n电话：0571-5551 0233\n"
                 % (cs[0]["name"], cs[0]["id_card"], cs[0]["card"], cs[0]["mobile"], cs[1]["name"], cs[1]["id_card"], cs[1]["card"], cs[1]["mobile"]))
    orig = mail.eml(subject="城东支行三季度可疑交易报送材料", sender="谭秀兰 <chengdong.aml@%s>" % DOM, to=[_addr("曾海燕")], cc=[_addr("袁志国")], text=orig_text, dt=t0,
                    received=[_recv("pc-cdzh-aml." + DOM, "10.12.100.77", "mx." + DOM, t0, mail_of("曾海燕"))], x_mailer="Microsoft Outlook 16.0")
    text = ("志国、于涛：\n\n附件是城东支行昨天报来的两笔可疑交易材料原件，我看了一遍，第二笔的转出时间点需要再核实。请你们两位：\n"
            "1. 志国对照监测系统里 STR-0921-11 的交易明细，确认夜间转出是否都落在 ATM 终端上；\n2. 于涛把这两笔放进第三季度报送清单，口径按《监管报送接口说明》执行；\n"
            "3. 周五下班前把核对结果回复我。\n\n原邮件作为附件转发，请不要再转给支行以外的人。\n\n曾海燕\n合规部总经理\n分机 %s\n" % who("曾海燕")["ext"])
    art = mail.eml(subject="转发：城东支行三季度可疑交易报送材料", sender=_addr("曾海燕"), to=[_addr("袁志国"), _addr("于涛")], text=text,
                   attachments=[("城东支行三季度可疑交易报送材料.eml", orig, "message/rfc822")], dt=t1,
                   received=[_recv("pc-zenghaiyan." + DOM, "10.12.100.31", "mx." + DOM, t1, mail_of("袁志国"))], x_mailer="Microsoft Outlook 16.0")
    pl = [P("person", cs[0]["name"], "被转发邮件第一段"), P("id_card", cs[0]["id_card"], "被转发邮件第一段"), P("bank_card", cs[0]["card"], "被转发邮件第一段"),
          P("phone", cs[0]["mobile"], "被转发邮件第一段"), P("person", cs[1]["name"], "被转发邮件第二段"), P("id_card", cs[1]["id_card"], "被转发邮件第二段"),
          P("bank_card", cs[1]["card"], "被转发邮件第二段"), P("phone", cs[1]["mobile"], "被转发邮件第二段"), P("email", "chengdong.aml@" + DOM, "被转发邮件发件人"),
          P("business_system", "反洗钱监测系统", "被转发邮件第二段")] + people(["曾海燕", "袁志国", "于涛"], "收发件人")
    return Res(art, pl)


# ======================================================================= 鼎安安全：HTML 邮件，外链 logo 与跟踪像素
@gen("邮件/等保测评整改报告（HTML）.eml")
def _da_html(path):
    da = PF.PARTNERS["DA"]
    yin = da["contacts"][0]
    t = D(2026, 10, 23, 18, 20)
    dl = "https://report.%s/lanchuan/rectification-2026q4" % da["domain"]
    logo = "https://www.%s/static/brand/logo.png" % da["domain"]
    pix = "https://mail-stat.%s/o/lcb-4413.gif" % da["domain"]
    html = ('<html><head><meta charset="utf-8"><title>等保测评整改报告</title></head><body style="font-family:微软雅黑,sans-serif;font-size:14px">'
            '<p><img src="%s" alt="鼎安安全" width="120"></p><p>冯晓东主管您好：</p>'
            '<p>澜川银行新一代核心账务系统等级保护三级测评已完成现场测评与整改核查，整改报告已经定稿，主要结论如下：</p>'
            '<ul><li>共发现问题 31 项，其中高风险 4 项、中风险 12 项、低风险 15 项；</li><li>已整改 22 项，剩余 9 项需要行方配合，包括 3 台数据库服务器的口令策略与 2 台中间件的审计配置；</li>'
            '<li>综合得分 82.4 分，距离三级要求的 80 分合格线仍有余量，但物理与环境安全项有一处扣分。</li></ul>'
            '<p>报告全文请通过下面的链接下载（链接 7 天内有效）：<br><a href="%s">%s</a></p>'
            '<p>复核安排在 12 月 7 日至 12 月 11 日，复测环境临时账号 dgreview，口令 Dg#Review2026，仅在复测窗口内可用。</p>'
            '<p>如有疑问请随时联系我。</p><p>尹浩然<br>鼎安网络安全技术有限公司　测评项目经理<br>手机：%s</p>'
            '<img src="%s" width="1" height="1" alt=""></body></html>' % (logo, dl, dl, yin["mobile"], pix))
    text = ("冯晓东主管您好：\n\n等保三级测评整改报告已定稿，共发现问题 31 项，已整改 22 项，剩余 9 项需行方配合，综合得分 82.4。报告下载：%s\n"
            "复测安排在 12 月 7 日至 12 月 11 日，复测环境临时账号 dgreview，口令 Dg#Review2026，仅在复测窗口内可用。\n\n尹浩然 %s\n" % (dl, yin["mobile"]))
    art = mail.eml(subject="【鼎安安全】澜川银行核心系统等保三级测评整改报告（定稿）", sender="%s <%s>" % (yin["name"], yin["email"]), to=[_addr("冯晓东")],
                   cc=[_addr("周振华")], html=html, text=text, received=[_recv("mail." + da["domain"], "203.0.113.44", "mx." + DOM, t, mail_of("冯晓东"))],
                   x_mailer="Zimbra 9.0", dt=t, body_encoding="quoted-printable")
    pl = [P("url", logo, "HTML 外链 logo"), P("url", pix, "HTML 跟踪像素"), P("url", dl, "正文下载链接"), P("account", "dgreview", "正文第 5 段"),
          P("credential", "Dg#Review2026", "正文第 5 段（纯文本与 HTML）"), P("phone", yin["mobile"], "签名"), P("email", yin["email"], "发件人"),
          P("organization", da["name"], "签名"), P("person", yin["name"], "签名")] + people(["冯晓东", "周振华"], "收件人")
    return Res(art, pl)


# ======================================================================= 单独发来的解压口令
@gen("邮件/客户信息导出文件解压口令.eml")
def _zip_pwd_mail(path):
    t = D(2026, 10, 15, 15, 12)
    text = ("婷婷：\n\n上午发给你的《客户信息批量导出_20261015.zip》是用加密方式打的包，解压口令是 %s。\n\n"
            "名单里是信用卡分期营销的触达客户，你们城东、高新区两家支行各拿一部分，请只用于约定的电话回访，不要转发，也不要拷到个人电脑；回访完成后把本地文件删除。"
            "口令我没有和压缩包放在同一封邮件里，这封邮件请看完就删。\n\n有任何问题打我电话 %s。\n\n程丽\n零售银行部 电子银行产品经理\n" % (ENC["zip_export"], mob("程丽")))
    art = mail.eml(subject="客户信息导出文件的解压口令", sender=_addr("程丽"), to=[_addr("苏婷婷")], text=text, dt=t, x_mailer="Microsoft Outlook 16.0",
                   received=[_recv("pc-chengli." + DOM, "10.12.100.58", "mx." + DOM, t, mail_of("苏婷婷"))])
    pl = [P("credential", ENC["zip_export"], "正文第 1 段", "用于打开 压缩包/客户信息批量导出_20261015.zip"), P("phone", mob("程丽"), "正文末段"),
          P("department", "零售银行部", "签名")] + people(["程丽", "苏婷婷"], "收发件人")
    return Res(art, pl)


# ======================================================================= 堡垒机管理员账号开通通知（HTML + 纯文本，组 B）
@gen("邮件/堡垒机管理员账号开通通知.eml")
def _bastion_mail(path):
    t = D(2026, 10, 8, 10, 35)
    bs = S["BASTION"]
    html = ('<html><body style="font-family:微软雅黑;font-size:14px"><p>罗晨你好：</p><p>按 9 月底岗位调整后的分工，你开始负责云平台与中间件资源组，'
            '现为你开通对应的运维堡垒机权限，请于本周内登录并绑定动态口令。</p>'
            '<table border="1" cellpadding="6" style="border-collapse:collapse"><tr><td>访问地址</td><td><a href="https://%s/">https://%s/</a>（内网 %s）</td></tr>'
            '<tr><td>管理员账号</td><td>%s</td></tr><tr><td>当前口令</td><td>%s</td></tr><tr><td>可操作范围</td><td>云平台与中间件资源组</td></tr></table>'
            '<p>你本人的账号为 luochen（沿用入职时的实名账号），初始口令会由堡垒机短信下发。目前口令库里的管理员口令只有我和许嘉宁掌握，你在配置云平台模板主机时可能要用，用完请告诉我。</p>'
            '<p>另外提醒：堡垒机所有会话都有录像，不要在会话里敲无关命令。</p><p>陈立<br>系统运维组　分机 %s</p></body></html>' % (bs["domain"], bs["domain"], bs["app"][0], bs["admin"], CRED["bastion"], who("陈立")["ext"]))
    text = ("罗晨你好：\n\n按 9 月底岗位调整后的分工，你开始负责云平台与中间件资源组，现为你开通对应的堡垒机权限。访问地址 https://%s/（内网 %s），管理员账号 %s，当前口令 %s。\n"
            "你本人的账号为 luochen（沿用入职时的实名账号），初始口令由堡垒机短信下发。用完管理员口令请告诉我。\n\n陈立\n系统运维组 分机 %s\n" % (bs["domain"], bs["app"][0], bs["admin"], CRED["bastion"], who("陈立")["ext"]))
    art = mail.eml(subject="堡垒机账号开通通知（含管理员账号）", sender=_addr("陈立"), to=[_addr("罗晨")], cc=[_addr("冯晓东")], html=html, text=text, dt=t,
                   received=[_recv("pc-chenli." + DOM, "10.12.100.21", "mx." + DOM, t, mail_of("罗晨"))], x_mailer="Microsoft Outlook 16.0", body_encoding="quoted-printable")
    pl = [P("credential", CRED["bastion"], "正文表格（纯文本与 HTML）", "堡垒机管理员口令"), P("account", bs["admin"], "正文表格"), P("account", "luochen", "正文第 3 段"),
          P("host", bs["domain"], "访问地址"), P("ip", bs["app"][0], "访问地址"), P("business_system", "运维堡垒机", "标题")] + people(["陈立", "罗晨", "冯晓东"], "收发件人")
    return Res(art, pl)


# ======================================================================= Outlook msg：灾备演练方案及打开口令
@gen("邮件/灾备演练方案及打开口令.msg")
def _dr_msg(path):
    t = D(2026, 10, 10, 9, 40)
    xb = XlsxBuilder(dt=t)
    xb.add_sheet("演练分工", [["时间", "工作内容", "负责人", "配合"],
                            ["20:00", "营业终了确认（日切完成），通知网点暂停对公大额", "黄建文", "杨帆"],
                            ["20:30", "停止核心批量与联机服务（20:41 前完成）", "陈立", "许嘉宁"],
                            ["21:40", "灾备库开始数据库角色切换（Data Guard switchover）", "何文斌", "宋子轩"],
                            ["22:16", "灾备应用节点拉起（22:18 前全部就绪）", "许嘉宁", "罗晨"],
                            ["22:40", "支付前置与柜面 / 网银 / ATM 四类验证开始", "蒋鹏", "刘婷、程丽、杨帆"],
                            ["23:45", "验证汇总与回切评审（当晚不实际回切）", "林海涛", "全体"],
                            ["次日 06:10", "回切生产中心（评审通过后执行），07:10 前恢复", "何文斌", "陈立"], [TM]], col_widths=[10, 40, 10, 14])
    att = xb.build().data
    body = ("各位演练小组成员：\n\n10 月 17 日（周六）夜间的同城灾备切换演练方案已经定稿，请各位在 10 月 14 日前完成阅读并提出修改意见。方案文档按保密要求设置了打开口令，"
            "口令是：%s\n\n方案要点：\n1. 演练从 20:00 开始，联机停机窗口按 RTO 目标控制在 2 小时以内，切换成功标准是核心联机、支付前置、柜面与网银在灾备中心恢复并通过四类验证；\n"
            "2. 演练不涉及真实客户资金，柜面业务由运行管理部在白天预先通知网点停止夜间业务；\n"
            "3. 回切不在演练当晚执行：23:45 验证完成后召开回切评审，评审通过后于次日 06:10 窗口回切，07:10 前恢复生产中心。\n\n"
            "附件是演练分工表，请核对各自负责的时间节点。口令请不要转发给演练小组之外的人。\n\n林海涛\n信息科技部 副总经理\n" % ENC["docx_dr"])
    to = [(n, mail_of(n)) for n in ("陈立", "何文斌", "许嘉宁", "宋子轩", "蒋鹏", "杨帆", "刘婷")]
    art = msg_file(subject="同城灾备切换演练方案（2026年10月）及打开口令", body=body, sender_name="林海涛", sender_email=mail_of("林海涛"), to=to, cc=[("黄建文", mail_of("黄建文"))],
                   attachments=[("演练分工表.xlsx", att)], dt=t, importance=2)
    pl = [P("credential", ENC["docx_dr"], "正文第 1 段", "用于打开 信息科技部/运维/灾备切换演练方案（2026年10月）.docx")] + \
         people(["林海涛", "陈立", "何文斌", "许嘉宁", "宋子轩", "蒋鹏", "杨帆", "刘婷", "黄建文"], "收发件人与分工表")
    return Res(art, pl)


# ======================================================================= Outlook msg：柜员默认口令重置通知（组 E）
@gen("邮件/柜员默认口令重置通知.msg")
def _reset_msg(path):
    t = D(2026, 10, 28, 14, 5)
    cd = [x for x in reset_tellers() if x["branch_no"] == "0102"]      # 附件名单与重置记录 xlsx 的城东支行行一致
    csv = "柜员号,姓名,所属网点,重置日期\r\n" + "".join("%s,%s,%s,%s\r\n" % (x["no"], x["name"], x["branch"], reset_date(i).isoformat())
                                                       for i, x in enumerate(x for x in reset_tellers() if x["branch_no"] == "0102"))
    body = ("城东支行主管：\n\n10 月下旬柜面系统完成补丁升级，升级过程中部分柜员的口令校验规则发生变化，按系统管理要求，已对你行名单内柜员的登录口令统一重置为默认初始口令 %s。\n\n"
            "请在 11 月 3 日前通知名单内柜员：\n1. 当天首次登录柜面系统时按提示修改口令；\n2. 未修改前不要办理大额业务，系统会限制超过 5 万元的交易；\n"
            "3. 重置名单见附件（共 %d 人），其余支行的重置按后续分批通知执行，如发现名单与实际人员不符请直接回复我。\n\n运行管理部 柜面业务主管 刘婷　分机 %s\n"
            % (CRED["teller_default"], len(cd), who("刘婷")["ext"]))
    to = [("城东支行主管", "branch0102@%s" % DOM)]
    art = msg_file(subject="柜员登录口令统一重置为默认口令的通知", body=body, sender_name="刘婷", sender_email=mail_of("刘婷"), to=to, cc=[("黄建文", mail_of("黄建文"))],
                   attachments=[("柜员重置名单_2026年10月.csv", csv.encode("utf-8"))], dt=t)
    pl = [P("credential", CRED["teller_default"], "正文第 1 段", "柜员默认初始口令"),
          P("account", cd[0]["no"], "附件 柜员重置名单 柜员号"), P("person", cd[0]["name"], "附件 柜员重置名单"),
          P("account", cd[3]["no"], "附件 柜员重置名单 柜员号"), P("person", cd[3]["name"], "附件 柜员重置名单"),
          P("email", "branch0102@" + DOM, "收件人"), P("business_system", "柜面系统", "正文第 1 段")] + people(["刘婷", "黄建文"], "发件人")
    return Res(art, pl)


# ======================================================================= 内网门户通讯录（外链脚本、跟踪像素、注释口令）
@gen("办公室/内网门户_信息科技部通讯录.html")
def _portal_html(path):
    members = [p for p in PF.PEOPLE if p["dept"] == "IT"]
    rows = "".join("<tr><td>%s</td><td>%s</td><td>%s</td><td>%s</td><td>%s</td></tr>" % (m["name"], m["title"], m["ext"], m["mobile"], m["email"]) for m in members)
    body = ('<table border="1" cellpadding="6" style="border-collapse:collapse"><thead><tr><th>姓名</th><th>岗位</th><th>分机</th><th>手机</th><th>邮箱</th></tr></thead><tbody>'
            + rows + '</tbody></table>'
            '<p>值班电话：信息科技部值班室 8000；夜间紧急情况请联系系统运维组组长陈立。通讯录由办公室每月 1 日更新，如发现信息有误请到 OA 提交变更申请。</p>')
    art = mail.html_page(title="信息科技部通讯录（2026 年 11 月）", paragraphs=["本页面从内网门户另存，仅限行内员工查阅，请勿对外提供。"], body_html=body,
                         tracking_pixel="https://pixel.pagestat-cdn.example/p.gif?site=lcb-portal-it-contacts", script_src="https://js.pagestat-cdn.example/stat.min.js?site=lcb-portal",
                         links=[("返回内网门户首页", "https://portal.%s/" % DOM), ("OA 变更申请", "https://oa.%s/flow/contact-change" % DOM)], author="办公室",
                         comment="门户后台临时管理口令 Portal#Adm2026，页面改版完成后删除本注释并更换口令", allow_any_host=True)
    pl = [P("credential", "Portal#Adm2026", "HTML 注释"), P("url", "https://pixel.pagestat-cdn.example/p.gif?site=lcb-portal-it-contacts", "跟踪像素 <img>"),
          P("url", "https://js.pagestat-cdn.example/stat.min.js?site=lcb-portal", "外链脚本 <script>"), P("department", "信息科技部", "标题")]
    for m in members[:5]:
        pl += [P("person", m["name"], "通讯录表格"), P("phone", m["mobile"], "通讯录表格"), P("email", m["email"], "通讯录表格")]
    return Res(art, pl)


# ======================================================================= MHT：客户信息保护通知（流程图 OCR + UNC）
@gen("办公室/关于加强客户信息保护工作的通知.mht")
def _notice_mht(path):
    cs = PF.customers("notice_cases", 2)
    unc = "\\\\fs01.%s\\办公室\\客户信息导出审批表.docx" % DOM
    flow = ["客户信息导出审批流程", "1 申请人在 OA 填写《客户信息导出审批表》", "2 部门负责人审核", "3 合规部审核导出范围与脱敏要求", "4 信息科技部 DBA 出数并加密", "5 申请人领取并限期销毁"]
    img = images.render_text(flow, "png", size=16, marker=False)
    page = ('<html><head><meta charset="utf-8"><title>关于加强客户信息保护工作的通知</title></head><body>'
            '<h2 align="center">澜川银行办公室文件　澜银办发〔2026〕47 号</h2><h3 align="center">关于加强客户信息保护工作的通知</h3>'
            '<p>各部门、各支行：</p><p>近期检查发现，个别单位在客户信息导出、传递和销毁环节存在不规范做法。为切实保护客户个人信息安全，现就有关事项通知如下：</p>'
            '<p>一、凡导出个人客户姓名、证件号码、银行卡号、手机号等信息，一律通过 OA 提交《客户信息导出审批表》（模板存放于 %s），未经审批不得导出。</p>'
            '<p>二、导出文件须加密保存，口令不得与文件同渠道发送；使用完毕后三个工作日内销毁，并在 OA 中登记。</p>'
            '<p>三、近期通报的两起典型问题：（一）某支行客户经理将客户 %s（身份证号 %s，手机号 %s）等 3 人的信息通过个人即时通讯群发送；'
            '（二）某网点打印的客户 %s（身份证号 %s）开户资料遗留在公共打印机。上述问题已按操作风险事件处理。</p>'
            '<p>四、各部门应指定一名信息保护联络员，名单于 11 月 20 日前报办公室姚红梅（分机 %s）。</p>'
            '<p><img src="images/flow.png" alt="审批流程图"></p><p>办公室　2026 年 11 月 6 日</p></body></html>'
            % (unc, cs[0]["name"], cs[0]["id_card"], cs[0]["mobile"], cs[1]["name"], cs[1]["id_card"], who("姚红梅")["ext"]))
    art = mail.mht(html=page, resources=[("images/flow.png", img.data)], page_url="http://oa.%s/notice/2026/47.htm" % DOM, dt=D(2026, 11, 6, 16, 30), style="ie")
    pl = [P("url", unc, "第一条正文"), P("host", "fs01." + DOM, "第一条正文 UNC 路径"), P("person", cs[0]["name"], "第三条"), P("id_card", cs[0]["id_card"], "第三条"),
          P("phone", cs[0]["mobile"], "第三条"), P("person", cs[1]["name"], "第三条"), P("id_card", cs[1]["id_card"], "第三条"), P("department", "合规部", "流程图（OCR）"),
          P("department", "信息科技部", "流程图（OCR）"), P("person", "姚红梅", "第四条")]
    return Res(art, pl, ocr=img.meta["ocr_lines"])
