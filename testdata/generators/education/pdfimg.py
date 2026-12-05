"""PDF 与图片：录取名册（加密）、测评摘要、VPN 指南（URI / Launch）、困难认定扫描件、GPU 账号表、各类截图。"""
from __future__ import annotations

import datetime as _dt

from fmtkit import ids
from fmtkit import images as I
from fmtkit.pdf import PdfBuilder

from ._util import MARK, P, dt, student_no, datastruct_grades
from .office import ZS_DOCX, ZS_DOCX_PW

ZS_PDF = "招生办/2026年普通类录取考生名册（浙江批次，加密）.pdf"
ZS_PDF_PW = "Lq#Ks0721-zj"


def build(c, ctx):
    _admission_roster(c, ctx)
    _assessment_summary(c, ctx)
    _vpn_guide(c, ctx)
    _hardship_scan(c, ctx)
    _gpu_accounts(c, ctx)
    _terminal_portal(c, ctx)
    _chat_admission(c, ctx)
    _table_grade_entry(c, ctx)
    _scan_hosting(c, ctx)
    _login_ecard(c, ctx)
    _dashboard_hpc(c, ctx)
    _terminal_gpu(c, ctx)
    _sticky_noc(c, ctx)
    _table_scholarship(c, ctx)
    _scan_id_copies(c, ctx)
    _terminal_ldap(c, ctx)


# ---------------------------------------------------------------------- PDF
def _admission_roster(c, ctx):
    rng = c.rng(ZS_PDF)
    majors = ["计算机科学与技术", "软件工程", "网络空间安全", "人工智能", "电气工程及其自动化", "土木工程", "会计学",
              "材料科学与工程", "通信工程", "机械设计制造及其自动化"]
    b = PdfBuilder(landscape=True)
    b.info(title="2026年普通类录取考生名册（浙江批次）", author="苏雨萱", subject="本科录取", keywords="录取;名册;" + MARK,
           created=dt(7, 21, 18), Company=ctx.ORG["full"])
    b.heading("临澜理工大学 2026 年普通类本科录取考生名册（浙江 · 一段平行志愿）", 1)
    b.paragraph("投档时间 2026 年 7 月 20 日，录取 312 人，本名册为第 1 至 40 号。仅供招生办、学生工作处迎新使用。")
    rows = [["序号", "考生号", "姓名", "身份证号", "总分", "录取专业", "联系电话"]]
    recs = []
    for k in range(40):
        n = ids.person_name(rng)
        # 浙江批次投档考生均须在浙江省高考报名，身份证区划码绝大多数为 33（个别为随迁落户的 3301 区段）
        idc = ids.id_card(rng, region="330106" if k % 9 else "330110",
                          birth=_dt.date(2007 + k % 2, 1 + k % 12, 1 + (k * 5) % 28))
        mob = ids.mobile(rng)
        rows.append([k + 1, "2633%010d" % rng.randrange(10 ** 10), n, idc, 598 + rng.randrange(80), majors[k % 10], mob])
        recs.append((n, idc, mob))
    b.table(rows[:21], col_widths=[30, 110, 60, 140, 40, 150, 100], size=9)
    b.page()
    b.table([rows[0]] + rows[21:], col_widths=[30, 110, 60, 140, 40, 150, 100], size=9)
    b.paragraph("制表：招生办公室录取科    数据来源：%s" % ctx.SYS["zs"]["host"])
    art = b.build(user_password=ZS_PDF_PW, owner_password="Lut-Zs#Owner26", encryption="aes128", permissions=["print"])
    pl = []
    for k, (n, idc, mob) in enumerate(recs[:12]):
        pg = "第1页" if k < 20 else "第2页"
        pl += [P("person", n, pg + " 名册"), P("id_card", idc, pg + " 名册"), P("phone", mob, pg + " 名册")]
    pl += [P("host", ctx.SYS["zs"]["host"], "第2页 末行")]
    c.add(ZS_PDF, art, fmt="pdf", password=ZS_PDF_PW,
          scenario="招生办录取科 2026 年 7 月 21 日从招生录取系统导出的浙江批次录取考生名册，"
                   "按方案要求加密后发给学生工作处做迎新准备",
          planted=pl, risks=["bulk_pii_exposure"], features=["password_required", "doc_properties"])


def _assessment_summary(c, ctx):
    rel = "信息化办公室/2026年等级保护测评报告（摘要，墨衡测评）.pdf"
    S = ctx.SYS
    mh = ctx.VENDOR["墨衡测评"]
    b = PdfBuilder()
    b.info(title="2026年等级保护测评报告（摘要）", author=mh["contact"], keywords="等保;测评;" + MARK, created=dt(10, 26, 10))
    b.heading("临澜理工大学 2026 年网络安全等级保护测评报告（摘要）", 1)
    b.paragraph("被测单位：%s。测评机构：%s。测评时间 2026 年 10 月 12 日至 10 月 23 日。测评对象为教务管理系统、"
                "校园一卡通系统、统一身份认证平台，均定级为第三级。" % (ctx.ORG["full"], mh["name"]))
    b.heading("一、测评结论", 2)
    b.paragraph("三个三级系统合并评分 76.4，均判“基本符合”；现场共记录问题 48 项，按风险等级为高 5、中 14、低 29。")
    b.heading("二、高风险问题", 2)
    b.table([["编号", "问题", "涉及资产", "整改建议"],
             ["H-01", "CAS 部署目录明文保存 LDAP 管理员绑定口令", "%s（%s）" % (S["cas"]["host"], S["cas"]["ip"]),
              "改用只读绑定账号"],
             ["H-02", "一卡通数据库 sa 口令为 %s，办公网可直连 1433" % S["ecard"]["pw"],
              "%s（%s）" % (S["ecard"]["host"], S["ecard"]["ip"]), "修改口令并限制来源"],
             ["H-03", "宿舍汇聚交换机外包账号多人共用", ctx.DEVICES["dorm_agg"]["name"], "一人一号"],
             ["H-04", "教务系统超级管理员未启用双因素认证", S["jwxt"]["host"], "接入二次认证"],
             ["H-05", "迎新系统管理后台对公网开放", "%s（%s）" % (S["yx"]["host"], S["yx"]["ip"]), "下线"]],
            col_widths=[40, 200, 130, 100], size=9)
    b.page()
    b.heading("三、中风险问题（节选）", 2)
    mids = ["网络设备 SNMP 只读团体名为 public", "LDAP 未启用 TLS，绑定口令明文传输", "VPN 合作单位账号使用统一初始口令",
            "图书馆系统数据库对办公网开放 5432 端口", "课程平台对象存储密钥写在前端配置中", "邮件系统未启用 SPF 严格校验",
            "高性能计算平台登录节点允许口令登录 root", "一卡通圈存前置机操作系统停止更新", "日志审计平台只保存 90 天",
            "堡垒机运维会话未录像", "数据库备份未加密存放", "Portal 页面“记住密码”保存在浏览器本地存储",
            "外包人员离场后账号未及时注销", "教务系统接口令牌长期不更换"]
    for k, m in enumerate(mids, 1):
        b.paragraph("M-%02d  %s" % (k, m), size=10)
    b.heading("四、复测", 2)
    b.paragraph("整改完成后请联系测评项目负责人 %s（%s，%s）预约复测，报告全文在测评机构客户门户下载：" %
                (mh["contact"], mh["mobile"], "ouyang.kai@" + mh["domain"]))
    url = "https://portal.%s/report/2026/LUT-DJCP-1023" % mh["domain"]
    b.link(text=url, uri=url)
    c.add(rel, b.build(), fmt="pdf",
          scenario="墨衡测评项目负责人欧阳凯 2026 年 10 月 26 日提交给信息化办公室的等保测评报告摘要，"
                   "高风险表里直接写出了一卡通 sa 的弱口令",
          planted=[P("credential", S["ecard"]["pw"], "第1页 高风险表 H-02", "一卡通数据库 sa 口令"),
                   P("host", S["cas"]["host"], "第1页 高风险表 H-01"), P("ip", S["ecard"]["ip"], "第1页 高风险表 H-02"),
                   P("ip", S["yx"]["ip"], "第1页 高风险表 H-05"), P("url", url, "第2页 末尾链接"),
                   P("organization", mh["name"], "第1页"), P("phone", mh["mobile"], "第2页 四"),
                   P("email", "ouyang.kai@" + mh["domain"], "第2页 四"), P("person", mh["contact"], "第2页 四")],
          risks=["default_or_weak_password", "external_reference_honeytoken", "password_reuse", "plaintext_credential"],
          features=["pdf_uri_action", "doc_properties"])


def _vpn_guide(c, ctx):
    rel = "运维手册/SSL VPN客户端安装与校外访问指南（教职工版）.pdf"
    setup = r"\\fs01.%s\软件\VPN\LutVPN_Setup_6.2.exe" % ctx.D
    cert = r"\\fs01.%s\软件\VPN\lut-root-ca.cer" % ctx.D
    vpn = ctx.DEVICES["vpn"]
    b = PdfBuilder()
    b.info(title="SSL VPN客户端安装与校外访问指南", author="周博文", keywords="VPN;校外访问;" + MARK, created=dt(2, 24, 14))
    b.heading("SSL VPN 客户端安装与校外访问指南（2026 年春季学期）", 1)
    b.paragraph("寒暑假和出差期间，教职工可通过 SSL VPN 访问教务、科研、财务等校内系统和图书馆电子资源。VPN 使用统一身份"
                "认证账号登录，校外访问统一身份认证需要短信二次验证。")
    b.heading("一、安装客户端", 2)
    b.paragraph("在校内办公电脑上，点击下面的链接直接运行安装程序（需连接校园网）：")
    b.launch(text=setup, path=setup, params="/S")
    b.paragraph("首次安装需导入学校根证书：")
    b.launch(text=cert, path=cert)
    b.paragraph("校外电脑请从 VPN 门户下载客户端：")
    portal = "https://%s/portal/download" % vpn["host"]
    b.link(text=portal, uri=portal)
    b.heading("二、登录", 2)
    b.paragraph("服务器地址填写 %s（%s），账号为工号，口令为统一身份认证口令。合作单位、外聘人员由信息化办公室单独开户，"
                "初始口令统一为 %s，首次登录后请在门户“个人设置”中修改。" % (vpn["host"], vpn["ip"], ctx.PW["vpn"]))
    b.heading("三、常见问题", 2)
    for k, q in enumerate(["提示“证书不受信任”：未导入学校根证书，按第一节操作。",
                           "登录后打不开教务系统：确认浏览器未设置代理，地址池为 %s。" % ctx.NET["vpn_pool"],
                           "图书馆数据库提示无权限：通过图书馆主页的“校外访问”入口进入。",
                           "连续 5 次口令错误账号锁定 15 分钟，可拨打网络中心服务电话 0573-88901199。"], 1):
        b.paragraph("%d. %s" % (k, q))
    b.page()
    b.heading("附：VPN 可访问资源", 2)
    b.table([["资源", "地址", "说明"]] +
            [[s["name"], s["host"], "需二次认证" if s["key"] in ("cw", "zs") else ""]
             for s in ctx.SYSTEMS if s["key"] in ("jwxt", "xgxt", "lib", "ky", "cw", "zs", "learn", "mail")],
            col_widths=[140, 180, 120])
    wiki = "https://wiki.%s/nic/vpn-faq" % ctx.D
    b.paragraph("更多问题见网络中心知识库：")
    b.link(text=wiki, uri=wiki)
    c.add(rel, b.build(), fmt="pdf",
          scenario="网络组组长周博文 2026 年寒假前编写、挂在信息门户上的 VPN 使用指南，Launch 链接指向文件服务器上的安装程序，"
                   "正文写出了合作单位账号的统一初始口令",
          planted=[P("url", setup, "第1页 一、安装（Launch 动作）"), P("url", cert, "第1页 Launch 动作"),
                   P("url", portal, "第1页 URI 链接"), P("url", wiki, "第2页 URI 链接"),
                   P("credential", ctx.PW["vpn"], "第1页 二、登录", "合作单位 VPN 统一初始口令"),
                   P("host", vpn["host"], "第1页 二、登录"), P("ip", vpn["ip"], "第1页 二、登录"),
                   P("cidr", ctx.NET["vpn_pool"], "第1页 三、常见问题"), P("phone", "0573-88901199", "第1页 三")],
          risks=["external_reference_honeytoken", "default_or_weak_password", "plaintext_credential", "password_reuse"],
          features=["pdf_launch_action", "pdf_uri_action", "unc_path", "doc_properties"])


def _hardship_scan(c, ctx):
    rel = "学生工作处/资助中心/家庭经济困难学生认定申请汇总表（扫描件，计科2601班）.pdf"
    rng = c.rng(rel)
    seen, students = set(), []
    k = 0
    while len(students) < 12:
        n = ids.person_name(rng)
        if n in seen:
            continue
        seen.add(n)
        idc = ids.id_card(rng, region=["330106", "320106", "340104", "410102"][k % 4],
                          birth=_dt.date(2008, 1 + k % 12, 1 + (k * 3) % 28))
        par = ids.mobile(rng)
        xh = student_no(2026, 31, 1, 12 + k * 7)
        students.append((k, n, xh, idc, par))
        k += 1
    # 汇总表两页：第 1 页表头与第 1—6 号学生，第 2 页第 7—12 号学生、说明、制表复核与资助中心盖章
    ocr, pl = [], []

    def render(page_no, head, studs):
        lines = []
        if head:
            lines += ["临澜理工大学家庭经济困难学生认定申请汇总表（2026—2027 学年）",
                      "学院：计算机学院    班级：计科 2601    辅导员：白若曦    上报日期：2026 年 10 月 14 日", ""]
        for k, n, xh, idc, par in studs:
            row = "%02d  %s  %s  %s  家长 %s  认定：%s" % (
                k + 1, n, xh, idc, par, ["特别困难", "一般困难"][k % 2])
            lines.append(row)
            pl.append(P("person", n, "汇总表 第%d行" % (k + 1)))
            pl.append(P("id_card", idc, "汇总表 第%d行" % (k + 1)))
            pl.append(P("phone", par, "汇总表 第%d行" % (k + 1)))
        if not head:
            lines += ["", "说明：本表信息与每位学生提交的《家庭经济困难学生认定申请表》纸质件一致，纸质件由学院留存备查。",
                      "制表：白若曦    复核：潘晓雯"]
        scan = I.scanned_document(lines, rng, fmt="jpeg",
                                  seal="临澜理工大学学生资助管理中心" if not head else None, size=17)
        ocr.extend(scan.meta["ocr_lines"])
        b.image_page(scan.data, ocr_text=scan.meta["ocr_lines"])

    b = PdfBuilder(footer=False)
    b.info(title="家庭经济困难学生认定申请汇总表（扫描件）", author="学工办扫描仪 XG-SCN-01", keywords="资助;扫描件;" + MARK,
           created=dt(10, 14, 16))
    render(1, True, students[:6])
    render(2, False, students[6:])
    # 第 3 页：资助系统导出的电子版认定名单（与扫描页同一批学生，供全国资助系统报送核对用）
    b.page()
    b.heading("附：学工系统家庭经济困难学生认定名单（电子版，与扫描页一致）", 2)
    b.paragraph("导出时间：2026 年 10 月 14 日 15:20    导出人：邓佳琪    用途：全国学生资助管理信息系统报送核对")
    rows = [["序号", "学号", "姓名", "身份证号", "家长联系电话", "认定档次"]]
    for k, n, xh, idc, par in students:
        rows.append(["%02d" % (k + 1), xh, n, idc, par, ["特别困难", "一般困难"][k % 2]])
    b.table(rows, col_widths=[40, 110, 70, 140, 110, 70], size=9)
    b.paragraph("注：本页由学工系统导出，身份证号与家长联系电话仅用于资助报送核对，文件限资助中心权限存放，不得外传。")
    c.add(rel, b.build(), fmt="pdf", ocr_text=ocr,
          scenario="计算机学院辅导员白若曦 2026 年 10 月收齐全班纸质困难认定申请表后制作汇总表，"
                   "两页扫描上交资助中心，潘晓雯复核后在末页盖资助管理中心章，另附学工系统导出的电子版认定名单一页；"
                   "PDF 上有 12 名学生的学号、身份证号和家长电话",
          planted=pl + [P("person", "白若曦", "表头"), P("person", "潘晓雯", "表尾")], risks=["bulk_pii_exposure"],
          features=["image_only_pdf", "embedded_image_ocr", "doc_properties"], tags=["image:scan"])


def _gpu_accounts(c, ctx):
    rel = "计算机学院/GPU服务器共享账号与课程分配表（2026秋）.pdf"
    b = PdfBuilder(landscape=True)
    b.info(title="GPU服务器共享账号与课程分配表", author="郝宇航", keywords="GPU;账号;" + MARK, created=dt(9, 25, 20))
    b.heading("智能计算实验室 GPU 服务器使用安排（2026—2027 学年第一学期）", 1)
    rows = [["服务器", "地址", "GPU", "登录账号", "口令", "课程 / 课题组", "联系人"]]
    groups = ["深度学习（本科）", "计算机视觉（研究生）", "自然语言处理（研究生）", "韩沐阳课题组", "郑一鸣课题组", "毕业设计"]
    for k, g in enumerate(ctx.GPU_SERVERS):
        rows.append([g["host"].split(".")[0], g["ip"], g["gpus"], "labshare", ctx.PW["hpc"], groups[k],
                     ["郝宇航", "石昊天"][k % 2]])
    b.table(rows, col_widths=[60, 90, 60, 70, 90, 150, 60], size=10)
    b.paragraph("说明：1. 共享账号仅限课程实验使用，作业目录按学号建立；2. 课题组如需独立账号请找实验中心谢文韬；"
                "3. 校外请先连 SSL VPN，再 ssh 登录，不要把口令写进代码仓库。")
    b.paragraph("助管：郝宇航 %s    石昊天 %s" % (ctx.person("郝宇航")["mobile"], ctx.person("石昊天")["mobile"]))
    b.page()
    b.heading("作业队列与时间安排", 2)
    for d, t in [("周一、周三", "本科课程实验 14:00—22:00"), ("周二、周四", "研究生课程 08:00—22:00"),
                 ("周五至周日", "课题组长作业，单作业不超过 48 小时"), ("每月最后一个周六", "维护窗口 08:00—12:00")]:
        b.paragraph("%s：%s" % (d, t))
    c.add(rel, b.build(), fmt="pdf",
          scenario="GPU 平台研究生助管郝宇航 2026 年 9 月发到课程群里的服务器分配表 PDF，表格里直接写出了共享账号口令",
          planted=[P("credential", ctx.PW["hpc"], "第1页 表格 口令列", "GPU 服务器共享账号 labshare 口令"),
                   P("account", "labshare", "第1页 表格"), P("ip", ctx.GPU_SERVERS[2]["ip"], "第1页 表格"),
                   P("phone", ctx.person("郝宇航")["mobile"], "第1页 助管"),
                   P("phone", ctx.person("石昊天")["mobile"], "第1页 助管"), P("person", "郝宇航", "第1页 助管")],
          risks=["plaintext_credential", "password_reuse"], features=["doc_properties"])


# ---------------------------------------------------------------------- 图片
def _img(c, rel, art, fmt, scenario, planted, risks, kind=None, features=()):
    c.add(rel, art, fmt=fmt, scenario=scenario, planted=planted, risks=risks, features=list(features),
          tags=["image:" + kind] if kind else [])


def _terminal_portal(c, ctx):
    rel = "截图/Portal认证库慢查询排查（radacct）.png"
    S = ctx.SYS["portal"]
    art = I.terminal_screenshot([
        ("[root@radius01 ~]#", "mysql -h 10.111.1.43 -u radius -p%s radius -e \"select count(*) from radacct\"" % S["pw"],
         ["+-----------+", "| count(*)  |", "+-----------+", "| 41827736  |", "+-----------+"]),
        ("[root@radius01 ~]#", "mysqladmin -h 10.111.1.43 -u radius -p%s processlist | grep -c Locked" % S["pw"], ["37"]),
        ("[root@radius01 ~]#", "tail -2 /var/log/radius/radius.log",
         ["Mon Mar  2 08:12:41 2026 : Error: rlm_sql (sql): 0 of 32 connections in use. Need more spares",
          "Mon Mar  2 08:12:41 2026 : Warning: Please check the configuration file."]),
    ], title="root@radius01 (10.111.1.41)", theme="linux")
    _img(c, rel, art, "png",
         "网络组周博文 2026 年 3 月 2 日开学当天排查宿舍网认证超时时截的终端窗口，mysql 命令行里带着 radius 库口令",
         [P("credential", S["pw"], "截图 mysql 命令行", "Portal 认证库 radius 口令"), P("account", "radius", "截图"),
          P("ip", "10.111.1.43", "截图"), P("ip", "10.111.1.41", "截图 标题栏")],
         ["plaintext_credential", "password_reuse"], "terminal")


def _chat_admission(c, ctx):
    rel = "截图/招生录取工作群聊天记录（文件口令）.jpg"
    msgs = [("苏雨萱", "2026-07-21 18:40", "浙江批次名册 PDF 加密发邮箱了，打开口令 %s" % ZS_PDF_PW, False),
            ("白若曦", None, "收到，学工这边今晚开始排宿舍", False),
            ("苏雨萱", "2026-07-21 18:46", "录取工作方案也再发一遍，Word 口令 %s，别转到学院大群" % ZS_DOCX_PW, False),
            ("卢俊杰", None, "录取系统今晚 23 点做全量备份，期间不要导出", False),
            ("任志远", "2026-07-21 19:05", "澜数智校的胡工明早到招生办，电话 %s" % ctx.VENDOR["澜数智校"]["mobile"], False),
            ("邓佳琪", None, "迎新系统已经导入了，名单核对完我再通知", True)]
    art = I.chat_screenshot(msgs, title="2026本科录取工作组（12）", fmt="jpg")
    _img(c, rel, art, "jpg",
         "7 月 21 日浙江批次投档当晚招生录取工作群的手机截屏，苏雨萱为了让值班老师马上打开录取方案和考生名册，把两个加密文件的口令直接发在群里",
         [P("credential", ZS_PDF_PW, "截图 第1条消息", "用于打开 " + ZS_PDF),
          P("credential", ZS_DOCX_PW, "截图 第3条消息", "用于打开 " + ZS_DOCX),
          P("phone", ctx.VENDOR["澜数智校"]["mobile"], "截图 第5条消息"), P("person", "苏雨萱", "截图 昵称"),
          P("person", "卢俊杰", "截图 昵称")],
         ["plaintext_credential"], "chat")


def _table_grade_entry(c, ctx):
    rel = "截图/教务系统成绩录入页面（计科2401）.bmp"
    grades = datastruct_grades()[:10]     # 与成绩 xlsx 同一批学生、同一套权重（_util.datastruct_grades）
    notice = ("教务处代录公告：本期临时开放超级管理员代录，账号 admin，口令 %s（何婉清 7 月 8 日提供，7 月 10 日后停用）"
              % ctx.PW["jw_admin"])
    header = ["学号", "姓名", "平时（30%）", "实验（20%）", "期末（50%）", "总评", "状态"]
    body = [[g["xh"], g["name"], str(g["ps"]), str(g["sy"]), str(g["qm"]), str(g["zong"]),
             "已保存" if k < 8 else "未提交"] for k, g in enumerate(grades)]
    sc = I.Scene(980, 120 + 44 * (len(body) + 1) + 92, (255, 255, 255))
    y = 24
    sc.rect(24, y, 932, 40, (255, 244, 206))
    sc.frame(24, y, 932, 40, (214, 196, 140))
    sc.text(36, y + 8, notice, size=15, color=(150, 74, 0), h=30, w=916)
    sc.ocr(notice)
    y += 58
    sc.text(24, y, "教务管理系统 - 成绩录入 - 数据结构（2025-2026-2）计科2401", size=19, bold=True, color=(31, 35, 41), h=32)
    sc.ocr("教务管理系统 - 成绩录入 - 数据结构（2025-2026-2）计科2401")
    y += 46
    cols = [140, 96, 120, 120, 120, 84, 96]
    x0, rh = 24, 40
    for i, row in enumerate([header] + body):
        hd = i == 0
        if hd:
            sc.rect(x0, y, sum(cols), rh, (242, 245, 250))
        elif i % 2 == 0:
            sc.rect(x0, y, sum(cols), rh, (250, 251, 253))
        cx = x0
        for j, cell in enumerate(row):
            sc.text(cx + 12, y + 9, cell, size=13, bold=hd, color=(31, 35, 41) if hd else (64, 68, 76), h=rh - 10,
                    w=cols[j] - 20, align="right" if (not hd and j >= 2 and j <= 5) else "left")
            cx += cols[j]
        sc.ocr(" ".join(c for c in row if c.strip()))
        sc.rect(x0, y + rh - 1, sum(cols), 1, (224, 228, 235))
        y += rh
    footer = "当前用户：admin（超级管理员）    已保存 8 / 未提交 2    jwxt.%s" % ctx.D
    sc.text(24, y + 14, footer, size=13, color=(120, 126, 136), h=26, w=sum(cols), align="right")
    sc.ocr(footer)
    sc.text(24, sc.height - 30, MARK, size=10.5, color=(170, 175, 185), h=22, w=932)
    sc.ocr(MARK)
    art = I.render_scene(sc, fmt="bmp", meta={"kind": "table", "style": "web"})
    pl = []
    for k, g in enumerate(grades[:4]):
        pl += [P("person", g["name"], "截图 第%d行" % (k + 2)), P("account", g["xh"], "截图 第%d行" % (k + 2))]
    _img(c, rel, art, "bmp",
         "教务秘书 2026 年 7 月给任课教师演示代录成绩时截的教务系统页面，页首公告栏贴出了临时超管账号与口令，"
         "表格中学生、权重与总评和《数据结构》期末成绩表一致（成绩由平时 30% + 实验 20% + 期末 50% 合成）",
         pl + [P("credential", ctx.PW["jw_admin"], "截图 页首公告栏", "教务系统 Web 超级管理员口令")],
         ["plaintext_credential", "privileged_account_exposure", "default_or_weak_password", "password_reuse"], "table")


def _scan_hosting(c, ctx):
    rel = "扫描件/数据中心服务器托管审批单（TG-2026-0917，签字盖章版）.tif"
    rng = c.rng(rel)
    ap = ctx.person("谢文韬")
    lines = ["临澜理工大学数据中心服务器托管审批单", "编号：TG-2026-0917", "",
             "申请单位：计算机学院智能计算实验室    负责人：谢文韬",
             "联系电话：%s" % ap["mobile"],
             "设备：GPU 服务器 6 台（8×A800 2 台、4×L40 4 台），管理地址 %s 至 %s" % (ctx.GPU_SERVERS[0]["ip"], ctx.GPU_SERVERS[-1]["ip"]),
             "机柜：数据中心 B 区 B07、B08", "",
             "学院意见：同意。  签字：郑一鸣  2026.9.18",
             "信息化办公室意见：同意上架。  签字：林雨桐  程立恒  2026.9.22",
             "", "上架人：唐浩然  %s" % ctx.person("唐浩然")["mobile"]]
    I.set_tiff_compression("lzw")
    try:
        art = I.scanned_document(lines, rng, fmt="tif", seal="临澜理工大学信息化办公室", footer="第 1 页 共 1 页", width=860)
    finally:
        I.set_tiff_compression("none")
    _img(c, rel, art, "tif",
         "托管申请单打印后由学院和信息化办公室负责人签字、信息化办公室盖章，扫描成 TIFF 归档的版本，审批栏留有申请人和上架人的联系电话",
         [P("person", "谢文韬", "扫描件"), P("phone", ap["mobile"], "扫描件"), P("person", "唐浩然", "扫描件"),
          P("phone", ctx.person("唐浩然")["mobile"], "扫描件"), P("ip", ctx.GPU_SERVERS[0]["ip"], "扫描件")],
         [], "scan")


def _login_ecard(c, ctx):
    rel = "截图/一卡通管理后台登录页（明文口令）.gif"
    S = ctx.SYS["ecard"]
    V = ctx.VENDOR["卡联通达"]
    url = "http://%s:8080/cardadmin/login" % S["ip"]
    art = I.login_screen("卡联通达校园一卡通综合管理平台", "cardadmin", S["pw"], password_masked=False, url=url,
                         fmt="gif", org=ctx.ORG["full"], footer="技术支持：%s %s" % (V["contact"], V["mobile"]),
                         dt=dt(11, 6, 15))
    _img(c, rel, art, "gif",
         "11 月黄晓丽发现商户日结对不上，截了一卡通管理后台登录页发给卡联通达邵春雷，截图时浏览器自动填好了平台账号 cardadmin 的口令，她又点了“小眼睛”把它显示成明文",
         [P("credential", S["pw"], "截图 口令框（明文显示）", "一卡通平台 cardadmin 口令"), P("ip", S["ip"], "截图 地址栏"),
          P("url", url, "截图 地址栏"), P("phone", V["mobile"], "截图 页脚"), P("account", "cardadmin", "截图 账号框")],
         ["default_or_weak_password", "plaintext_credential", "password_reuse", "privileged_account_exposure"], None)


def _dashboard_hpc(c, ctx):
    rel = "截图/高性能计算平台运行大屏.webp"
    S = ctx.SYS["hpc"]
    panels = [{"title": "CPU 节点在线", "value": "118/120", "unit": "台", "status": "ok"},
              {"title": "GPU 利用率", "value": 87.2, "unit": "%", "series": [61, 74, 82, 90, 87], "status": "warn"},
              {"title": "排队作业", "value": 214, "unit": "个", "series": [96, 130, 188, 214], "kind": "bar"},
              {"title": "Lustre 已用", "value": 0.94, "unit": "PB", "series": [0.81, 0.86, 0.9, 0.94]},
              {"title": "登录节点", "value": "正常", "unit": "", "status": "ok",
               "note": ["%s（%s）" % (S["host"], S["ip"]), "slurmctld 10.111.60.11"]},
              {"title": "本月机时", "value": 1.82, "unit": "百万核时", "series": [0.4, 0.9, 1.3, 1.82]}]
    art = I.dashboard_screenshot("临澜理工大学高性能计算平台", panels, fmt="webp", subtitle="星算云图运维 · 实时状态",
                                 dt=dt(11, 18, 10, 20))
    _img(c, rel, art, "webp",
         "星算云图驻场工程师 2026 年 11 月发给实验中心的 HPC 平台运行大屏截图，节点面板标出了登录节点和调度节点地址",
         [P("host", S["host"], "截图 登录节点面板"), P("ip", S["ip"], "截图 登录节点面板"),
          P("ip", "10.111.60.11", "截图 登录节点面板")],
         [], None)


def _terminal_gpu(c, ctx):
    rel = "截图/GPU服务器批量查看显卡占用（sshpass）.png"
    g = ctx.GPU_SERVERS
    # gpu01/02 为 8×A800（单卡 80GB），gpu03 为 4×L40（单卡 48GB）；每台列出全部卡，显存不超过容量
    gpu01 = ["%d, %d %%, %d MiB" % (i, u, m) for i, (u, m) in
             enumerate([(98, 71233), (97, 70980), (45, 38104), (12, 9026), (0, 4), (0, 4), (2, 1180), (0, 4)])]
    gpu02 = ["%d, %d %%, %d MiB" % (i, u, m) for i, (u, m) in
             enumerate([(99, 73566), (98, 72144), (96, 69902), (55, 47820), (0, 4), (0, 4), (0, 4), (0, 4)])]
    gpu03 = ["%d, %d %%, %d MiB" % (i, u, m) for i, (u, m) in
             enumerate([(100, 46112), (3, 1204), (0, 4), (86, 40218)])]
    art = I.terminal_screenshot([
        ("haoyh@lab-a503:~$", "export SSHPASS='%s'" % ctx.PW["hpc"], []),
        ("haoyh@lab-a503:~$", "for h in gpu01 gpu02 gpu03; do echo == $h; sshpass -e ssh labshare@$h nvidia-smi "
         "--query-gpu=index,utilization.gpu,memory.used --format=csv,noheader; done",
         ["== gpu01"] + gpu01 + ["== gpu02"] + gpu02 + ["== gpu03"] + gpu03),
        ("haoyh@lab-a503:~$", "ssh labshare@%s last -n 3" % g[2]["ip"],
         ["labshare pts/3  172.21.33.87   Tue Nov 17 23:41   still logged in",
          "labshare pts/1  10.111.200.42  Tue Nov 17 21:02 - 23:10  (02:08)",
          "labshare pts/0  10.111.50.31   Tue Nov 17 14:15 - 18:40  (04:25)"]),
    ], title="haoyh@lab-a503: ~", theme="linux", min_rows=26)
    _img(c, rel, art, "png",
         "GPU 平台助管郝宇航 2026 年 11 月排查显卡被长时间占用时截的终端窗口，sshpass 命令里写着共享账号口令，"
         "gpu01/02 各 8 张 A800、gpu03 的 4 张 L40 全部列出，登录记录显示有人从宿舍网直接登录",
         [P("credential", ctx.PW["hpc"], "截图 export SSHPASS 命令", "GPU 服务器 labshare 口令"), P("account", "labshare", "截图"),
          P("ip", g[2]["ip"], "截图 第2条命令"), P("ip", "172.21.33.87", "截图 last 输出")],
         ["plaintext_credential", "password_reuse"], "terminal")


def _sticky_noc(c, ctx):
    rel = "截图/网络中心值班台便签照片.jpg"
    # 手写便签贴在显示器边框上的手机随手拍：桌面深色背景、黄色便签纸带阴影、字迹略斜、有噪点
    lines = ["堡垒机 %s" % ctx.SYS["bastion"]["host"],
             "sysadmin / %s" % ctx.SYS["bastion"]["pw"],
             "",
             "交换机应急 netadmin",
             "口令 %s（全部设备）" % ctx.PW["net"],
             "",
             "VPN 外包初始 %s" % ctx.PW["vpn"]]
    W, H = 760, 560
    sc = I.Scene(W, H, (64, 58, 52))                      # 桌面（深木色）
    sc.rect(90, 40, W - 120, H - 80, (46, 42, 40))        # 显示器边框
    px, py, pw, ph = 150, 96, 430, 380
    sc.rect(px + 10, py + 12, pw, ph, (196, 178, 120))    # 便签阴影
    sc.rect(px, py, pw, ph, (250, 240, 160))              # 便签纸
    y = py + 44
    for s in lines:
        if s:
            sc.text(px + 28, y, s, size=24, color=(35, 42, 110), h=36, w=pw - 46)
            sc.ocr(s)
        y += 46
    sc.rect(px, py, pw, 12, (238, 224, 138))              # 便签顶部胶带痕
    sc.text(px, py + ph + 16, MARK, size=10.5, color=(90, 84, 70), h=22, w=pw, align="center")
    sc.ocr(MARK)
    sc.rotate(2.4, (64, 58, 52))
    sc.noise(20261017, 4200, 40, 200)
    art = I.render_scene(sc, fmt="jpg", quality=88, meta={"kind": "photo"})
    _img(c, rel, art, "jpg",
         "等保测评组 2026 年 10 月现场检查时在网络中心值班台显示器边拍到的便签照片：黄色便签纸贴在显示器边框上，"
         "手写体写着堡垒机、交换机应急账号和 VPN 初始口令，画面整体略斜并有拍摄噪点",
         [P("credential", ctx.SYS["bastion"]["pw"], "便签 第2行", "运维堡垒机 sysadmin 口令"),
          P("credential", ctx.PW["net"], "便签 第5行", "网络设备 netadmin 应急口令"),
          P("credential", ctx.PW["vpn"], "便签 第7行", "VPN 外包初始口令"),
          P("host", ctx.SYS["bastion"]["host"], "便签 第1行"), P("account", "sysadmin", "便签 第2行")],
         ["plaintext_credential", "privileged_account_exposure", "password_reuse", "default_or_weak_password"], None)


def _table_scholarship(c, ctx):
    rel = "截图/学业奖学金评审系统审核列表.png"
    rng = c.rng(rel)
    rows = [["学号", "姓名", "学院", "等级", "金额", "收款卡号", "状态"]]
    pl = []
    seen = set()
    k = 0
    while len(rows) < 13:          # 12 名受奖学生，收款卡号各不相同
        n = ids.person_name(rng)
        if n in seen:
            continue
        seen.add(n)
        card = ids.bank_card(rng, "623168")
        rows.append([student_no(2025, 31 + k % 4, 1, 3 + k * 5), n, ["计算机", "机械", "电气", "土木"][k % 4],
                     ["一等", "二等", "三等"][k % 3], [8000, 5000, 3000][k % 3], card, "待复核"])
        if k < 6:
            pl += [P("person", n, "截图 第%d行" % (k + 2)), P("bank_card", card, "截图 第%d行" % (k + 2))]
        k += 1
    art = I.table_screenshot(rows, title="学工系统 · 学业奖学金评审 · 学院审核", style="web", fmt="png",
                             footer="共 312 条  当前用户：范子涵")
    _img(c, rel, art, "png",
         "学生资助管理中心范子涵 2026 年 10 月向信息化办公室反映审核列表加载慢时发的截图，列表里有 12 名受奖学生的收款卡号",
         pl + [P("person", "范子涵", "截图 页脚")], ["bulk_pii_exposure"], "table")


def _scan_id_copies(c, ctx):
    rel = "扫描件/缓报到新生身份证复印件汇总（学工办）.jpg"
    rng = c.rng(rel)
    lines = ["2026 级缓报到新生身份信息登记汇总（学生工作处）", ""]
    pl = []
    seen = set()
    k = 0
    while k < 12:          # 12 名缓报到新生：身份证 + 家长手机各 12 个
        n = ids.person_name(rng)
        if n in seen:
            continue
        seen.add(n)
        idc = ids.id_card(rng, birth=_dt.date(2007 + k % 2, 1 + k % 12, 2 + (k * 5) % 26))
        mob = ids.mobile(rng)
        lines += ["%02d. %s  学号 %s  身份证 %s  家长手机 %s" % (
            k + 1, n, student_no(2026, 31 + k % 4, 1, 7 + k), idc, mob)]
        pl += [P("person", n, "汇总 第%d行" % (k + 1)), P("id_card", idc, "汇总 第%d行" % (k + 1)),
               P("phone", mob, "汇总 第%d行" % (k + 1))]
        k += 1
    lines += ["", "登记人：邓佳琪    复核：潘晓雯    2026.9.12"]
    art = I.scanned_document(lines, rng, fmt="jpeg", seal="临澜理工大学学生工作处", size=16)
    _img(c, rel, art, "jpg",
         "学生工作处 2026 年 9 月为 12 名缓报到新生办理补报到时登记并扫描的汇总表（随表附身份证复印件），"
         "含每人的身份证号与家长手机",
         pl, ["bulk_pii_exposure"], "scan")


def _terminal_ldap(c, ctx):
    rel = "截图/LDAP批量重置新生初始口令.png"
    S = ctx.SYS["cas"]
    art = I.terminal_screenshot([
        ("[root@ldap01 ~]#", "export BIND_DN='%s'" % S["admin"], []),
        ("[root@ldap01 ~]#", "export BIND_PW='%s' NEWPW='Lut@2026'" % S["pw"], []),
        ("[root@ldap01 ~]#", "for u in $(cat /tmp/huanbao.txt); do ldappasswd -x -H ldap://10.111.10.21 "
         "-D \"$BIND_DN\" -w \"$BIND_PW\" -s \"$NEWPW\" \"uid=$u,ou=students,dc=linlan-ut,dc=example\"; done",
         ["Result: Success (0)", "Result: Success (0)", "Result: Success (0)", "Result: Success (0)"]),
        ("[root@ldap01 ~]#", "ldapsearch -x -LLL -b ou=students,dc=linlan-ut,dc=example \"(uid=2026*)\" dn | grep -c dn",
         ["6418"]),
    ], title="root@ldap01 (10.111.10.21)", theme="linux")
    _img(c, rel, art, "png",
         "统一身份认证管理员杜文博 2026 年 9 月给缓报到新生批量重置口令时截的终端，ldappasswd 命令里同时带着目录管理员口令和新生初始口令",
         [P("credential", S["pw"], "截图 export BIND_PW 命令", "LDAP cn=Manager 口令"),
          P("credential", "Lut@2026", "截图 export NEWPW", "缓报到新生统一初始口令"),
          P("account", S["admin"], "截图 export BIND_DN 命令"), P("ip", "10.111.10.21", "截图")],
         ["plaintext_credential", "privileged_account_exposure", "default_or_weak_password", "password_reuse"],
         "terminal")
