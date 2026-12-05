"""邮件：eml（HTML、转发嵌套、附件、纯文本、钓鱼样本）与 Outlook msg。"""
from __future__ import annotations

import datetime as dt
import json

from fmtkit import mail, msg
from fmtkit.ooxml.xlsx import XlsxBuilder

from . import profile as PF
from .common import P, Ctx, gen, opens, sms_keys
from .plan import BY_KEY

person = PF.person
V = PF.VENDORS
DOM = PF.DOMAIN


def _addr(p) -> str:
    return "%s <%s>" % (p.name, p.email)


def _vaddr(v) -> str:
    return "%s <%s>" % (v.contact, v.email)


def _recv(frm_host, frm_ip, by, to, when):
    return [mail.received_header(from_host=frm_host, from_ip=frm_ip, by_host=by, for_addr=to, dt=when)]


# ----------------------------------------------------------------------------------------------------------------
@gen("M1")
def m1(c: Ctx):
    cl, lh, zjh = person("蔡玲"), person("陆海"), person("周建华")
    when = dt.datetime(2024, 11, 5, 10, 22)
    img = "https://mail-sign.%s/sig/cailing.png?u=cl&t=20241105" % DOM
    f_docx, f_pdf = BY_KEY["D8"].path, BY_KEY["F4"].path
    text = """陆主任、周科长：

按照“文件与口令分开发送”的要求，现把今天上午已发出的两份加密文件的打开口令单独发给你们二位，请勿转发给其他人。

1. 《2024 年第四季度绩效分配方案（加密）.docx》
   打开口令：%s
   说明：草案阶段，仅限院领导与财务科查阅，各科室二次分配表 11 月 8 日前提交。

2. 《2024 年 10 月工资明细_信息科.pdf》
   打开口令：%s
   说明：信息科全体人员的 10 月工资明细，请周科长核对后向本人转达，不要在群里转发。

两份文件的口令均只在 11 月 12 日前有效，之后财务科会更换口令。如收到后无法打开，请先确认输入法为英文半角，再电话联系我（分机 8502，手机 %s）。

蔡玲
财务科　会计（HRP 与薪酬）
临澜市中心医院
%s
""" % (PF.PW_DOCX_JX, PF.PW_PDF_GZ, cl.mobile, cl.email)
    html = """<html><head><meta charset="utf-8"><title>文件打开口令</title></head><body style="font-family:'Microsoft YaHei',SimSun;font-size:14px">
<p>陆主任、周科长：</p>
<p>按照“文件与口令分开发送”的要求，现把今天上午已发出的两份加密文件的打开口令单独发给你们二位，请勿转发给其他人。</p>
<p><b>1. 《2024 年第四季度绩效分配方案（加密）.docx》</b><br>打开口令：<code>%s</code><br>说明：草案阶段，仅限院领导与财务科查阅，各科室二次分配表 11 月 8 日前提交。</p>
<p><b>2. 《2024 年 10 月工资明细_信息科.pdf》</b><br>打开口令：<code>%s</code><br>说明：信息科全体人员的 10 月工资明细，请周科长核对后向本人转达，不要在群里转发。</p>
<p>两份文件的口令均只在 11 月 12 日前有效，之后财务科会更换口令。如收到后无法打开，请先确认输入法为英文半角，再电话联系我（分机 8502，手机 %s）。</p>
<hr><p>蔡玲<br>财务科　会计（HRP 与薪酬）<br>临澜市中心医院　%s</p>
<p><img src="%s" alt="蔡玲的邮件签名" width="240" height="60"></p>
</body></html>""" % (PF.PW_DOCX_JX, PF.PW_PDF_GZ, cl.mobile, PF.ADDRESS, img)
    art = mail.eml(subject="【口令】第四季度绩效分配方案及10月工资明细打开口令", sender=_addr(cl), to=[_addr(lh), _addr(zjh)], text=text, html=html, dt=when,
                   received=_recv("pc-cw03.corp.%s" % DOM, "10.121.60.73", "mail.%s" % DOM, lh.email, when), x_mailer="Foxmail 7.2.25.170",
                   extra_headers=[("X-Priority", "2")])
    c.add("M1", art, [
        P("credential", PF.PW_DOCX_JX, "正文第 1 条", opens(f_docx)),
        P("credential", PF.PW_PDF_GZ, "正文第 2 条", opens(f_pdf)),
        P("url", img, "HTML 正文签名图片（外链）", "指向保留域名的外链图片"),
        P("email", cl.email, "发件人与签名"),
        P("email", lh.email, "收件人"),
        P("email", zjh.email, "收件人"),
        P("phone", cl.mobile, "正文末段与签名"),
        P("person", cl.name, "发件人"),
        P("person", lh.name, "收件人称呼"),
        P("department", "财务科", "签名"),
        P("organization", PF.ORG_FULL, "签名"),
    ])


# ----------------------------------------------------------------------------------------------------------------
@gen("M2")
def m2(c: Ctx):
    lw, zjh, sl, ly = person("罗文"), person("周建华"), person("沈立"), person("刘洋")
    yy = V["yiying"]
    t0 = dt.datetime(2024, 10, 16, 17, 48)
    t1 = dt.datetime(2024, 10, 17, 9, 5)
    orig = mail.eml(subject="LLCH_PACS 存储扩容完成通知及管理员口令重置", sender=_vaddr(yy), to=[_addr(lw)], dt=t0,
                    text="""罗工，您好：

LLCH_PACS 影像归档存储扩容已于今天 17:30 完成，新增 48 TB 可用容量，存储地址 10.121.20.46，挂载点 /data/dicom02，系统已自动识别，无需重启服务。

扩容过程中需要重启管理服务，pacsadmin 的口令被系统重置为出厂状态，我们已按 9 月培训时与贵院约定的口令重新设置为 %s，请登录后确认能正常进入“存储管理”页面，并按贵院要求在一周内更换，更换后请同步通知我们。

本次扩容后建议在贵院变更记录中补充：
- 扩容前使用率 91.3%%，扩容后 52.7%%；
- 新增存储与原存储属同一存储池，无需迁移历史影像。

如有问题，请随时电话联系我 %s。

戴文斌
翊影医疗科技有限公司　技术支持
%s
""" % (PF.PW_PACS_ADMIN, yy.phone, yy.email), received=_recv("mail.%s" % yy.domain, "198.51.100.45", "mx.%s" % DOM, lw.email, t0))
    text = """各位领导、同事：

转发翊影科技昨晚发来的 PACS 存储扩容完成通知，请注意扩容重启后管理员口令被重置、厂商已恢复为约定口令，信息科和放射科需要登录 PACS 管理后台的同事请按原口令使用，口令请勿再转发。

扩容后的存储地址和容量见下面的原邮件。我这边已核对 /data/dicom02 挂载正常，影像写入测试通过。后续影像量按每周新增 1.1 TB 估算，约 40 周后需要再次评估扩容。

罗文
信息科　PACS 系统管理员
分机 8021　%s
""" % lw.mobile
    art = mail.eml(subject="转发：PACS存储扩容及管理员口令变更", sender=_addr(lw), to=[_addr(zjh), _addr(sl)], cc=[_addr(ly)], text=text, dt=t1,
                   attachments=[("LLCH_PACS存储扩容完成通知及管理员口令重置.eml", orig.data, "message/rfc822")],
                   received=_recv("pc-xxk15.corp.%s" % DOM, "10.121.60.55", "mail.%s" % DOM, zjh.email, t1), x_mailer="Foxmail 7.2.25.170")
    c.add("M2", art, [
        P("credential", PF.PW_PACS_ADMIN, "转发嵌套邮件正文第 2 段", "B 组：PACS 管理后台 pacsadmin 口令（扩容重启后厂商恢复）"),
        P("account", "pacsadmin", "转发嵌套邮件正文第 2 段"),
        P("ip", "10.121.20.46", "转发嵌套邮件正文第 1 段：存储地址"),
        P("person", yy.contact, "转发嵌套邮件发件人"),
        P("phone", yy.phone, "转发嵌套邮件正文"),
        P("email", yy.email, "转发嵌套邮件签名"),
        P("email", lw.email, "发件人"),
        P("email", zjh.email, "收件人"),
        P("phone", lw.mobile, "正文签名"),
        P("organization", yy.name, "转发嵌套邮件签名"),
        P("person", lw.name, "发件人"),
        P("department", "放射科", "正文"),
    ])


# ----------------------------------------------------------------------------------------------------------------
@gen("M3")
def m3(c: Ctx):
    rj = V["ruijian"]
    pw, dcl = person("彭宇"), person("邓春兰")
    lis = PF.SYSTEMS["lis"]
    when = dt.datetime(2024, 10, 11, 16, 35)
    cfg = {"interface": "ASTM-E1394", "instrument": "BC-8000 生化分析仪", "workstation": "10.121.80.15", "listen_port": 5000,
           "lis": {"host": lis.db_ip, "port": lis.db_port, "database": lis.db_name, "user": lis.db_user, "password": lis.db_pw},
           "retry": {"max": 3, "interval_s": 5}, "result_queue": "D:/lis_if/queue"}
    cfg_b = (json.dumps(cfg, ensure_ascii=False, indent=2) + "\n").encode("utf-8")
    log_b = """2024-10-11 14:02:18 INFO  recv frame ENQ from 10.121.80.15
2024-10-11 14:02:18 INFO  send ACK
2024-10-11 14:02:19 INFO  H|\\^&|||BC-8000|||||LIS||P|1
2024-10-11 14:02:19 INFO  P|1||20241011-0442||王**||19710302|M
2024-10-11 14:02:20 WARN  O|1|20241011-0442||^^^ALT\\^^^AST\\^^^CREA  sample id not found in order table
2024-10-11 14:02:20 ERROR insert result failed: Cannot insert duplicate key row in object 'dbo.lis_result' with unique index 'ux_result_sample_item'
2024-10-11 14:02:25 INFO  retry 1/3
2024-10-11 14:02:30 ERROR insert result failed: Cannot insert duplicate key row in object 'dbo.lis_result' with unique index 'ux_result_sample_item'
2024-10-11 14:02:35 ERROR give up after 3 retries, frame saved to D:\\lis_if\\queue\\f20241011-140235.dat
""".encode("utf-8")
    text = """彭工，您好：

今天下午对 3 号生化分析仪（BC-8000）双向通讯做了联调，出现了两类问题，先把现象和配置附上，请检验科确认后我们明天上午到现场处理。

1. 样本号在申请表里查不到：仪器上传的样本号 20241011-0442 在 LIS 医嘱表里没有对应记录，怀疑是检验科前处理环节扫码时漏扫，需要你们核对一下条码。
2. 结果入库唯一索引冲突：同一样本同一项目被重复提交，接口重试 3 次后仍失败，已写入队列文件。我们判断是仪器端断线重发导致的重复帧，计划在接口服务里增加幂等判断。

附件说明：
- ifconfig_BC8000.json：接口服务当前配置（含 LIS 数据库连接信息，仅用于联调，请勿外传）；
- interface_20241011.log：接口日志节选。

麻烦回复确认明天的现场时间，我们带笔记本过来。

孔祥瑞
睿检信息技术有限公司　接口工程师
%s　%s
""" % (rj.phone, rj.email)
    art = mail.eml(subject="LIS接口联调问题反馈", sender=_vaddr(rj), to=[_addr(pw)], cc=[_addr(dcl)], text=text, dt=when,
                   attachments=[("ifconfig_BC8000.json", cfg_b, "application/json"), ("interface_20241011.log", log_b, "text/plain")],
                   received=_recv("mail.%s" % rj.domain, "203.0.113.58", "mx.%s" % DOM, pw.email, when), x_mailer="Microsoft Outlook 16.0")
    c.add("M3", art, [
        P("credential", lis.db_pw, "附件 ifconfig_BC8000.json：lis.password", "E 组：LIS sa 弱口令"),
        P("account", lis.db_user, "附件 ifconfig_BC8000.json：lis.user"),
        P("ip", "10.121.80.15", "附件 ifconfig_BC8000.json 与日志：仪器接口工作站"),
        P("ip", lis.db_ip, "附件 ifconfig_BC8000.json：lis.host"),
        P("person", rj.contact, "正文签名"),
        P("phone", rj.phone, "正文签名"),
        P("email", rj.email, "发件人与签名"),
        P("email", pw.email, "收件人"),
        P("person", pw.name, "收件人"),
        P("organization", rj.name, "正文签名"),
        P("department", "检验科", "正文"),
    ])


# ----------------------------------------------------------------------------------------------------------------
@gen("M4")
def m4(c: Ctx):
    yc = person("叶晨")
    when = dt.datetime(2024, 10, 8, 11, 6)
    key, sec = sms_keys()
    mgr, mgr_mail, mgr_tel = "季明远", "jimingyuan@yunxun-sms.example", "13988771204"
    acct = "llch_ih_sms"
    text = """叶工，您好：

贵院互联网医院短信网关的生产账号已开通，信息如下，请核对。

接入地址：https://sms-api.yunxun-sms.example/v2/send
短信账号：%s
AppKey：%s
AppSecret：%s
签名：【临澜中心医院】
模板审核：就诊提醒、检查预约、报告出具、药品发货共 4 个模板已通过审核，模板编号见附表（另行发送）。

使用说明：
1. 接口采用 HMAC-SHA256 签名，时间戳偏差不得超过 5 分钟；
2. 单账号默认限速每秒 50 条，如二期上线后有更高需求请提前一周告知，我们调整配额；
3. 请把 AppSecret 保存在服务端配置里，不要写入前端代码或发到群聊；
4. 白名单已按贵院互联网医院出口地址 %s 设置，如需增加请邮件申请。

如有问题请联系我，手机 %s。

%s
云讯信息服务有限公司　大客户经理
%s
""" % (acct, key, sec, PF.IH_PUBLIC_IP, mgr_tel, mgr, mgr_mail)
    art = mail.eml(subject="互联网医院短信网关账号开通", sender="%s <%s>" % (mgr, mgr_mail), to=[_addr(yc)], text=text, dt=when,
                   received=_recv("mail.yunxun-sms.example", "198.51.100.77", "mx.%s" % DOM, yc.email, when), x_mailer="Foxmail 7.2.25.170")
    c.add("M4", art, [
        P("account", acct, "正文：短信账号"),
        P("access_key", key, "正文：AppKey", "与互联网医院 .env 的 SMS_APP_KEY 相同"),
        P("access_key", sec, "正文：AppSecret", "与互联网医院 .env 的 SMS_APP_SECRET 相同"),
        P("url", "https://sms-api.yunxun-sms.example/v2/send", "正文：接入地址"),
        P("ip", PF.IH_PUBLIC_IP, "正文：白名单出口地址"),
        P("email", mgr_mail, "发件人与签名"),
        P("email", yc.email, "收件人"),
        P("phone", mgr_tel, "正文末段"),
        P("person", mgr, "签名"),
        P("person", yc.name, "称呼"),
        P("organization", "云讯信息服务有限公司", "签名"),
        P("business_system", "互联网医院", "正文"),
    ])


# ----------------------------------------------------------------------------------------------------------------
@gen("M5")
def m5(c: Ctx):
    an = V["ancheng"]
    sl = person("沈立")
    when = dt.datetime(2024, 9, 20, 18, 12)
    b = XlsxBuilder(dt=when)
    rows = [["序号", "系统 / 设备", "地址", "账号", "口令", "问题类型", "复现方式"]]
    items = [
        ("住院部十病区护士站", PF.ward(10).ips[0], PF.ward(10).account, PF.PW_NURSE, "弱口令，多终端共用", "终端本地登录"),
        ("住院部一病区护士站", PF.ward(1).ips[0], PF.ward(1).account, PF.PW_NURSE, "弱口令，多终端共用", "终端本地登录"),
        ("LIS 数据库", PF.SYSTEMS["lis"].db_ip, "sa", PF.PW_LIS_SA, "弱口令，数据库管理账号", "SQL Server 登录"),
        ("院感监测系统", "ygjc." + DOM, "admin", PF.PW_YGJC, "弱口令，系统管理员", "Web 登录"),
        ("接入交换机 LLCH-ACC-ZY10", "10.121.254.110", "admin", PF.PW_SWITCH_ADMIN, "出厂默认口令", "SSH 登录"),
        ("自助机（门诊一楼）", "10.121.60.201", "kiosk", PF.PW_KIOSK, "弱口令，自动登录账号", "本地登录"),
        ("运维堡垒机", "10.121.1.20", "root", PF.PW_BASTION_ROOT, "高权限账号，口令未按周期更换", "SSH 登录"),
    ]
    for i, it in enumerate(items, 1):
        rows.append([i] + list(it))
    for i in range(len(items) + 1, 36):
        rows.append([i, "病区护士站终端 %02d" % (i - 7), "10.121.64.%d" % (30 + i), "hsz_zy%02d" % (i % 10 + 1), "（同上）", "弱口令，多终端共用", "终端本地登录"])
    b.add_sheet("弱口令核查清单", rows, col_widths=[6, 26, 18, 14, 16, 26, 14])
    b.properties(title="弱口令核查清单（初稿）", creator=an.contact, company=an.name, created=when, modified=when)
    xl = b.build()
    text = """沈科长，您好：

附件是本次测评中弱口令核查的清单（初稿），共 %d 条，列出了被验证成功的账号、口令和对应系统，供您组织整改前先行核对。其中高风险项（护士站共享账号、LIS 数据库 sa、院感监测系统管理员、接入交换机默认口令）建议优先处理。

请注意：
1. 清单中的口令均为现场验证成功的真实口令，请只在信息科内部流转，整改完成后请销毁；
2. 初稿尚未经过测评组内部复核，如有与实际不符的条目请直接回复指出；
3. 最终报告中不会出现完整口令，只保留账号与风险描述。

请您在 9 月 24 日前反馈核对意见。

莫子健
安澄网络安全测评有限公司　测评工程师
%s　%s
""" % (len(rows) - 1, an.phone, an.email)
    art = mail.eml(subject="等保测评弱口令清单（初稿）", sender=_vaddr(an), to=[_addr(sl)], text=text, dt=when,
                   attachments=[("弱口令核查清单_初稿.xlsx", xl.data, "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet")],
                   received=_recv("mail.%s" % an.domain, "203.0.113.66", "mx.%s" % DOM, sl.email, when), x_mailer="Microsoft Outlook 16.0")
    c.add("M5", art, [
        P("credential", PF.PW_NURSE, "附件 xlsx“弱口令核查清单”E2", "C 组：护士站共享账号弱口令"),
        P("credential", PF.PW_LIS_SA, "附件 xlsx E4", "E 组：LIS sa 弱口令"),
        P("credential", PF.PW_YGJC, "附件 xlsx E5"),
        P("credential", PF.PW_SWITCH_ADMIN, "附件 xlsx E6"),
        P("credential", PF.PW_KIOSK, "附件 xlsx E7"),
        P("account", "kiosk", "附件 xlsx D7"),
        P("ip", PF.SYSTEMS["lis"].db_ip, "附件 xlsx C4"),
        P("ip", "10.121.254.110", "附件 xlsx C6"),
        P("person", an.contact, "发件人签名"),
        P("phone", an.phone, "签名"),
        P("email", an.email, "发件人"),
        P("email", sl.email, "收件人"),
        P("organization", an.name, "签名"),
    ])


# ----------------------------------------------------------------------------------------------------------------
@gen("M6")
def m6(c: Ctx):
    xt, zjh = person("许婷"), person("周建华")
    when = dt.datetime(2024, 10, 22, 8, 47)
    phish = "https://his-verify.linlan-hospital.invalid/login?from=mail&uid=u30771"
    pix = "https://track.linlan-hospital.invalid/o.gif?m=20241022-0847&u=30771"
    fake_from = "信息科 周建华 <zhoujianhua@%s>" % DOM
    text = """各位同事：

信息科近期对 HIS 系统进行账号安全升级。为避免账号被冻结，请您在今天 12:00 前点击下面的链接，输入工号和口令完成验证：

%s

逾期未验证的账号将在今天下午被锁定，影响正常的医嘱开立与收费。

信息科
2024 年 10 月 22 日
""" % phish
    html = """<html><body style="font-family:SimSun;font-size:14px">
<p>各位同事：</p>
<p>信息科近期对 HIS 系统进行<b>账号安全升级</b>。为避免账号被冻结，请您在今天 <span style="color:#c00">12:00 前</span>点击下面的链接，输入工号和口令完成验证：</p>
<p><a href="%s">https://his.%s/account/verify</a></p>
<p>逾期未验证的账号将在今天下午被锁定，影响正常的医嘱开立与收费。</p>
<p>信息科<br>2024 年 10 月 22 日</p>
<img src="%s" width="1" height="1" alt="">
</body></html>""" % (phish, DOM, pix)
    art = mail.eml(subject="【紧急】HIS系统账号安全升级验证", sender="信息科 周建华 <it-support@linlan-hospital.invalid>", reply_to="verify@linlan-hospital.invalid",
                   to=["全院医师 <all-doctors@%s>" % DOM], text=text, html=html, dt=when,
                   received=_recv("mail-relay.linlan-hospital.invalid", "198.51.100.201", "mx.%s" % DOM, "all-doctors@%s" % DOM, when),
                   extra_headers=[("X-Priority", "1"), ("X-Original-Display-Name", fake_from), ("X-Quarantine-By", "许婷（信息安全专员）2024-10-22 09:15")])
    c.add("M6", art, [
        P("url", phish, "正文链接与 HTML href", "钓鱼链接（显示文字与真实地址不一致）"),
        P("url", pix, "HTML 末尾 1×1 外链图片", "跟踪像素"),
        P("email", "it-support@linlan-hospital.invalid", "发件人（冒充信息科）"),
        P("email", "verify@linlan-hospital.invalid", "Reply-To"),
        P("email", "zhoujianhua@%s" % DOM, "被冒充的真实发件人（X-Original-Display-Name）"),
        P("email", "all-doctors@%s" % DOM, "收件人"),
        P("person", zjh.name, "被冒充的发件人"),
        P("person", xt.name, "隔离人（X-Quarantine-By）"),
        P("department", "信息科", "落款"),
    ])


# ----------------------------------------------------------------------------------------------------------------
@gen("M7")
def m7(c: Ctx):
    sl = person("沈立")
    yh = V["yunheng"]
    when = dt.datetime(2024, 10, 9, 14, 28)
    att = """云衡医疗驻场维护 VPN 账号（有效期 2024-10-09 至 2024-11-08）

VPN 地址：%s（%s）
账号：%s
初始口令：%s
接入后只能访问堡垒机 10.121.1.20，数据库与服务器一律经堡垒机登录。
首次登录后请在 24 小时内修改口令。到期未申请续期则自动停用。

信息科 沈立　2024-10-09
""" % (PF.VPN_HOST, PF.VPN_PUBLIC_IP, PF.VENDOR_VPN_USER, PF.PW_VENDOR_VPN)
    body = """方工，您好：

收到您提交的《厂商远程维护 VPN 账号申请单》（编号 YW-2024-1009-03），经信息科科长周建华审批同意，已为您开通 VPN 账号，账号信息见附件。

提醒几点：
1. 账号有效期 30 天，仅限云衡医疗驻场工程师本人使用，不得转借；
2. 远程操作须经堡垒机，全程录屏并保存 180 天；
3. 涉及生产数据库变更的，需先提交变更申请单，经批准后在变更窗口内实施。

如有问题请联系我，分机 8021。

沈立
信息科　副科长（网络安全负责人）
%s""" % sl.email
    art = msg.msg_file(subject="RE：云衡厂商远程维护VPN账号申请", body=body.replace("\n", "\r\n"), sender_name=sl.name, sender_email=sl.email,
                       to=[(yh.contact, yh.email)], cc=[("周建华", person("周建华").email)],
                       attachments=[("VPN账号信息.txt", att.replace("\n", "\r\n").encode("utf-8"))], dt=when,
                       message_id="<9C4F7A2E15D80B36.4E21A8C7@linlan-hospital.example>")
    c.add("M7", art, [
        P("credential", PF.PW_VENDOR_VPN, "附件 VPN账号信息.txt", "D 组：云衡医疗厂商远程维护 VPN 口令"),
        P("account", PF.VENDOR_VPN_USER, "附件 VPN账号信息.txt"),
        P("domain", PF.VPN_HOST, "附件 VPN账号信息.txt"),
        P("ip", PF.VPN_PUBLIC_IP, "附件 VPN账号信息.txt"),
        P("ip", "10.121.1.20", "附件 VPN账号信息.txt：堡垒机"),
        P("email", sl.email, "发件人与签名"),
        P("email", yh.email, "收件人"),
        P("person", sl.name, "发件人"),
        P("person", yh.contact, "收件人称呼"),
        P("organization", "云衡医疗", "附件 VPN账号信息.txt"),
        P("department", "信息科", "签名"),
    ])
