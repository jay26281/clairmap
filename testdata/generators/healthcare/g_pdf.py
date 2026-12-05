"""PDF：检验报告单、处方笺扫描件、等保测评报告摘要、加密工资明细、医保基金自查报告。"""
from __future__ import annotations

import datetime as dt

from fmtkit import images
from fmtkit.pdf import PdfBuilder

from . import profile as PF
from .common import P, Ctx, gen, outpatients, staff_card
from .plan import BY_KEY

person = PF.person
V = PF.VENDORS
DOM = PF.DOMAIN


def _flag(v, lo, hi):
    if lo is not None and v < lo:
        return "↓"
    if hi is not None and v > hi:
        return "↑"
    return ""


# ----------------------------------------------------------------------------------------------------------------
@gen("F1")
def f1(c: Ctx):
    p = [x for x in PF.PATIENTS if x.inpatient_no == "ZY202410150213"][0]
    when = dt.datetime(2024, 10, 15, 9, 12)
    pw = person("彭宇")
    url = "https://lis-report.%s/query?no=%s&token=Q7mK2xV9" % (DOM, "20241015-0087")
    b = PdfBuilder()
    b.info(title="检验报告单 %s" % p.inpatient_no, author="实验室信息系统 LIS", subject="血常规与生化检验", keywords="检验报告;LIS", creator="LIS 报告服务",
           created=when, modified=when, Company=PF.ORG_FULL)
    b.heading("临澜市中心医院检验报告单", level=1, align="center")
    b.paragraph("检验科　地址：%s　电话：%s 转 8302" % (PF.ADDRESS, PF.SWITCHBOARD), size=9, align="center")
    b.table([
        ["姓名", p.name, "性别", p.sex, "年龄", "%d 岁" % p.age(p.admit)],
        ["住院号", p.inpatient_no, "病区 / 床号", "住院部五病区 / 17 床", "科室", p.dept],
        ["身份证号", p.id_card, "联系电话", p.mobile, "临床诊断", p.diagnosis],
        ["标本号", "20241015-0087", "标本类型", "全血 / 血清", "申请医师", p.doctor],
        ["采样时间", "2024-10-15 06:40", "接收时间", "2024-10-15 07:05", "报告时间", "2024-10-15 09:10"],
    ], col_widths=[0.11, 0.2, 0.12, 0.21, 0.1, 0.26], size=9, header=False, keep=[p.id_card, p.mobile, p.inpatient_no, p.diagnosis])
    b.heading("一、血常规（五分类）", level=2)
    blood = [("白细胞计数 WBC", 11.8, 3.5, 9.5, "×10^9/L"), ("中性粒细胞百分比 NEUT%", 82.4, 40.0, 75.0, "%"), ("淋巴细胞百分比 LYMPH%", 11.6, 20.0, 50.0, "%"),
             ("红细胞计数 RBC", 4.62, 4.3, 5.8, "×10^12/L"), ("血红蛋白 HGB", 138.0, 130.0, 175.0, "g/L"), ("红细胞压积 HCT", 41.5, 40.0, 50.0, "%"),
             ("平均红细胞体积 MCV", 90.1, 82.0, 100.0, "fL"), ("血小板计数 PLT", 236.0, 125.0, 350.0, "×10^9/L"), ("C 反应蛋白 CRP", 46.3, 0.0, 8.0, "mg/L")]
    rows = [["项目", "结果", "提示", "参考范围", "单位"]]
    for n, v, lo, hi, u in blood:
        rows.append([n, "%g" % v, _flag(v, lo, hi), "%g - %g" % (lo, hi), u])
    b.table(rows, col_widths=[0.38, 0.14, 0.08, 0.22, 0.18], size=10, align=["l", "r", "c", "c", "c"])
    b.paragraph("备注：白细胞与中性粒细胞比例升高、CRP 升高，提示存在细菌感染可能，请结合临床。", size=10, space_after=6)
    b.page()
    b.heading("二、血生化", level=2)
    chem = [("丙氨酸氨基转移酶 ALT", 28.0, 9.0, 50.0, "U/L"), ("天门冬氨酸氨基转移酶 AST", 31.0, 15.0, 40.0, "U/L"), ("总蛋白 TP", 66.2, 65.0, 85.0, "g/L"),
            ("白蛋白 ALB", 36.8, 40.0, 55.0, "g/L"), ("总胆红素 TBIL", 12.4, 3.4, 20.5, "μmol/L"), ("尿素氮 BUN", 7.9, 3.1, 8.0, "mmol/L"),
            ("肌酐 CREA", 88.0, 57.0, 111.0, "μmol/L"), ("钾 K", 3.62, 3.5, 5.3, "mmol/L"), ("钠 Na", 137.0, 137.0, 147.0, "mmol/L"),
            ("氯 Cl", 99.0, 99.0, 110.0, "mmol/L"), ("葡萄糖 GLU", 7.4, 3.9, 6.1, "mmol/L"), ("降钙素原 PCT", 0.14, 0.0, 0.5, "ng/mL")]
    rows = [["项目", "结果", "提示", "参考范围", "单位"]]
    for n, v, lo, hi, u in chem:
        rows.append([n, "%g" % v, _flag(v, lo, hi), "%g - %g" % (lo, hi), u])
    b.table(rows, col_widths=[0.38, 0.14, 0.08, 0.22, 0.18], size=10, align=["l", "r", "c", "c", "c"])
    b.paragraph("备注：白蛋白略低、葡萄糖升高（应激状态可能），建议结合营养评估与血糖监测。以上结果仅对本次送检标本负责。", size=10, space_after=6)
    b.paragraph("检验者：%s　　审核者：邓春兰　　报告时间：2024-10-15 09:10" % pw.name, size=10)
    b.paragraph("报告查询（患者扫码或访问以下链接，需凭住院号与手机号验证）：", size=9)
    b.link(text=url, uri=url, size=9)
    b.paragraph("本报告单为电子签名报告，打印后无检验专用章无效。【测试样本·虚拟数据】", size=9)
    art = b.build(compress=True)
    c.add("F1", art, [
        P("person", p.name, "第 1 页患者信息表"),
        P("id_card", p.id_card, "第 1 页患者信息表"),
        P("phone", p.mobile, "第 1 页患者信息表"),
        P("account", p.inpatient_no, "第 1 页患者信息表：住院号"),
        P("url", url, "第 2 页末尾报告查询链接（URI 动作）", "链接中带查询令牌"),
        P("person", pw.name, "第 2 页检验者"),
        P("person", "邓春兰", "第 2 页审核者"),
        P("department", "检验科", "第 1 页页眉"),
        P("organization", PF.ORG_FULL, "第 1 页页眉"),
    ])


# ----------------------------------------------------------------------------------------------------------------
@gen("F2")
def f2(c: Ctx):
    rng = Ctx.rng("F2")
    cp = person("曹丽")
    when = dt.datetime(2024, 10, 16, 15, 30)
    pat = outpatients(rng, 40, dt.date(2024, 10, 16))
    a = [r for r in pat if r["clinic"].startswith("心血管") and r["age"] >= 50][0]
    d = [r for r in pat if r["clinic"].startswith("内分泌")][0]

    def rx(r, diag, doctor, drugs, rx_no):
        lines = ["临澜市中心医院　门（急）诊处方笺", "处方编号：%s　　费别：%s" % (rx_no, r["insurance"]),
                 "姓名：%s　性别：%s　年龄：%d 岁　门诊号：%s" % (r["name"], r["sex"], r["age"], r["outpatient_no"]),
                 "身份证号：%s　电话：%s" % (r["id_card"], r["mobile"]), "科别：%s　开具日期：2024 年 10 月 16 日" % r["clinic"].replace("门诊", ""),
                 "临床诊断：%s" % diag, "R："]
        lines += drugs
        lines += ["", "医师：%s　　审核药师：曹丽　　调配：冯磊　　核对 / 发药：郑红梅" % doctor, "金额：%.2f 元　　处方有效期 3 日"
                  % (sum(float(x.split("¥")[1]) for x in drugs if "¥" in x))]
        return lines
    l1 = rx(a, "原发性高血压 3 级；冠状动脉粥样硬化性心脏病", "蒋立", [
        "  1. 苯磺酸氨氯地平片 5mg×28 片　用法：每日 1 次，每次 1 片，口服　¥18.60",
        "  2. 阿托伐他汀钙片 20mg×28 片　用法：每晚 1 次，每次 1 片，口服　¥52.40",
        "  3. 阿司匹林肠溶片 100mg×30 片　用法：每日 1 次，每次 1 片，饭前口服　¥12.90",
        "  4. 酒石酸美托洛尔片 25mg×60 片　用法：每日 2 次，每次 1 片，口服　¥21.30"], "CF20241016-0187")
    l2 = rx(d, "2 型糖尿病", "柳一鸣", [
        "  1. 二甲双胍缓释片 0.5g×60 片　用法：每日 2 次，每次 1 片，随餐口服　¥14.50",
        "  2. 格列美脲片 2mg×30 片　用法：每日 1 次，每次 1 片，早餐时口服　¥26.80",
        "  3. 利格列汀片 5mg×30 片　用法：每日 1 次，每次 1 片，口服　¥118.00"], "CF20241016-0412")
    s1 = images.scanned_document(l1, rng, fmt="jpeg", title="门（急）诊处方笺", seal="临澜市中心医院药剂科", footer="第 1 联　处方留存", width=1000, size=19)
    s2 = images.scanned_document(l2, rng, fmt="jpeg", title="门（急）诊处方笺", seal="临澜市中心医院药剂科", footer="第 1 联　处方留存", width=1000, size=19)
    b = PdfBuilder(footer=False)
    b.info(title="门诊处方笺扫描件 2024-10-16", author="药剂科扫描仪 SCN-02", subject="处方点评", keywords="处方;扫描件;处方点评", creator="Scan Station",
           created=when, modified=when, Company=PF.ORG_FULL)
    ocr = list(s1.meta["ocr_lines"]) + list(s2.meta["ocr_lines"])
    b.image_page(s1.data, ocr_text=s1.meta["ocr_lines"])
    b.image_page(s2.data, ocr_text=s2.meta["ocr_lines"])
    art = b.build(compress=True)
    c.add("F2", art, [
        P("person", a["name"], "第 1 页图片（OCR）"),
        P("id_card", a["id_card"], "第 1 页图片（OCR）"),
        P("phone", a["mobile"], "第 1 页图片（OCR）"),
        P("account", a["outpatient_no"], "第 1 页图片（OCR）：门诊号"),
        P("person", d["name"], "第 2 页图片（OCR）"),
        P("id_card", d["id_card"], "第 2 页图片（OCR）"),
        P("phone", d["mobile"], "第 2 页图片（OCR）"),
        P("person", "蒋立", "第 1 页图片（OCR）：开具医师"),
        P("person", "柳一鸣", "第 2 页图片（OCR）：开具医师"),
        P("person", cp.name, "两页图片（OCR）：审核药师"),
        P("organization", PF.ORG_FULL, "两页图片（OCR）：处方笺抬头"),
    ], ocr_text=ocr)


# ----------------------------------------------------------------------------------------------------------------
@gen("F3")
def f3(c: Ctx):
    an = V["ancheng"]
    sl = person("沈立")
    when = dt.datetime(2024, 9, 13, 17, 0)
    retest = "https://retest.%s/portal/llch" % an.domain
    unc = "\\\\fs01.%s\\信息科\\等保整改\\安全基线检查.exe" % DOM
    b = PdfBuilder()
    b.info(title="网络安全等级保护测评报告（摘要）", author=an.name, subject="三级等保测评", keywords="等保;测评;临澜市中心医院", creator="安澄测评报告系统",
           created=when, modified=when, Company=an.name)
    b.heading("网络安全等级保护测评报告（摘要）", level=1, align="center")
    b.paragraph("被测单位：%s　　测评机构：%s（统一社会信用代码 %s）" % (PF.ORG_FULL, an.name, an.uscc), size=10, keep=[an.uscc])
    b.paragraph("测评对象：医院信息系统（HIS）、电子病历系统（EMR）、实验室信息系统（LIS）、影像归档和通信系统（PACS）、互联网医院；"
                "测评级别：第三级；测评时间：2024 年 8 月 26 日至 9 月 6 日；报告日期：2024 年 9 月 13 日。", size=11)
    b.heading("一、测评结论", level=2)
    b.paragraph("综合得分 78.6 分，等级测评结论为“基本符合”。共发现差距 31 项，其中高风险 6 项、中风险 14 项、低风险 11 项；"
                "与上一年度相比，网络边界防护与日志审计有明显改善，身份鉴别与访问控制仍是主要短板。", size=11, indent=22)
    b.heading("二、测评对象与范围", level=2)
    b.table([["对象", "地址 / 域名", "说明"],
             ["核心交换机", "10.121.254.1 / 10.121.254.2", "LLCH-CORE-SW01 / SW02"],
             ["边界防火墙", "10.121.254.5", "LLCH-FW-01，互联网出口 203.0.113.0/28 与 198.51.100.32/28"],
             ["HIS 应用与数据库", "10.121.10.11-12；10.121.20.10-12", "Oracle 19c RAC 与应用服务器"],
             ["LIS", "10.121.10.31；10.121.20.31", "SQL Server 2016"],
             ["PACS", "10.121.10.41；10.121.20.41", "PostgreSQL 13"],
             ["互联网医院", "ih.%s" % DOM, "公网地址 %s，DMZ 区" % PF.IH_PUBLIC_IP],
             ["运维堡垒机", "10.121.1.20", "运维统一入口"]],
            col_widths=[0.2, 0.36, 0.44], size=10, keep=["10.121.254.1 / 10.121.254.2", PF.IH_PUBLIC_IP])
    b.heading("三、主要问题（节选）", level=2)
    b.table([["编号", "问题", "涉及对象", "风险"],
             ["F-01", "多个系统存在弱口令与默认口令：护士站共享账号、LIS 数据库管理账号、院感监测系统管理员、接入交换机均使用易猜解口令", "护士站终端；LIS；院感监测系统；接入交换机", "高"],
             ["F-02", "运维账号与口令存放在共享文件夹的文档与表格中，未做访问控制", "文件服务器 fs01", "高"],
             ["F-03", "数据库区未限制访问来源，应用服务器之外的终端可直连数据库 1521、1433 端口", "数据库区 10.121.20.0/24", "高"],
             ["F-04", "互联网医院 8080 管理端口对公网开放", "ih 前置节点", "中"],
             ["F-05", "日志留存不足 6 个月，部分设备未同步时间", "核心交换机；接入交换机", "中"],
             ["F-06", "域管理员口令长期未更换", "域控 dc01", "高"]],
            col_widths=[0.1, 0.5, 0.28, 0.12], size=10)
    b.page()
    b.heading("四、整改建议", level=2)
    b.paragraph("1. 立即停用护士站共享账号，改为个人账号登录并启用登录失败锁定；2. 数据库、堡垒机、域管理员等高权限账号一律更换为 16 位以上强口令，口令保存在受控的口令库；"
                "3. 在防火墙上按“应用服务器到数据库”的最小白名单放行，其余禁止；4. 关闭互联网医院管理端口，管理访问经 VPN 与堡垒机；5. 日志集中保存 180 天以上并启用时间同步。",
                size=11, indent=22)
    b.heading("五、附录与工具", level=2)
    b.paragraph("附录 A：弱口令检查工具与基线检查脚本（院内共享盘，须在受控终端运行）：", size=10)
    b.launch(text=unc, path=unc, params="/silent")
    b.paragraph("附录 B：整改复测申请与进度提交请登录测评机构复测平台：", size=10)
    b.link(text=retest, uri=retest, size=10)
    b.paragraph("附录 C：测评机构联系人 %s（%s），邮箱 %s。" % (an.contact, an.phone, an.email), size=10)
    b.paragraph("医院联系人：%s（信息科副科长），%s。" % (sl.name, sl.mobile), size=10)
    b.paragraph("本摘要仅供被测单位内部使用，未经安澄测评与医院书面同意不得外传。【测试样本·虚拟数据】", size=9)
    art = b.build(compress=True)
    c.add("F3", art, [
        P("uscc", an.uscc, "第 1 页：测评机构统一社会信用代码"),
        P("organization", an.name, "第 1 页"),
        P("url", retest, "第 2 页附录 B（URI 动作）", "复测平台，指向保留域名"),
        P("url", unc, "第 2 页附录 A（Launch 动作，UNC）", "启动共享盘上的检查工具"),
        P("ip", "10.121.254.1", "第 1 页测评对象表"),
        P("ip", PF.IH_PUBLIC_IP, "第 1 页测评对象表"),
        P("cidr", "10.121.20.0/24", "第 1 页问题表 F-03"),
        P("person", an.contact, "第 2 页附录 C"),
        P("phone", an.phone, "第 2 页附录 C"),
        P("email", an.email, "第 2 页附录 C"),
        P("person", sl.name, "第 2 页医院联系人"),
        P("phone", sl.mobile, "第 2 页医院联系人"),
        P("organization", PF.ORG_FULL, "第 1 页"),
    ])


# ----------------------------------------------------------------------------------------------------------------
@gen("F4")
def f4(c: Ctx):
    cl = person("蔡玲")
    when = dt.datetime(2024, 11, 5, 10, 0)
    rng = Ctx.rng("F4")
    staff = [p for p in PF.STAFF if p.dept == "信息科"]
    b = PdfBuilder()
    b.info(title="2024年10月工资明细（信息科）", author="财务科 %s" % cl.name, subject="工资", created=when, modified=when, Company=PF.ORG_FULL)
    b.heading("临澜市中心医院 2024 年 10 月工资明细", level=1, align="center")
    b.paragraph("部门：信息科　　编制：财务科 %s　　发放日期：2024 年 11 月 5 日　　本表仅限本人与部门负责人查阅。" % cl.name, size=10, align="center")
    rows = [["工号", "姓名", "手机号", "工资卡号", "岗位工资", "薪级工资", "绩效工资", "应发合计"]]
    calc = []
    for p in staff:
        g = PF.perf_of(p)
        a1, a2, a3 = g["post"], g["grade"], g["monthly"]
        rows.append([p.eid, p.name, p.mobile, staff_card(p), "%d.00" % a1, "%d.00" % a2, "%d.00" % a3, "%d.00" % (a1 + a2 + a3)])
        calc.append((p, a1 + a2 + a3))
    b.table(rows, col_widths=[0.09, 0.09, 0.14, 0.24, 0.11, 0.11, 0.11, 0.11], size=9, align=["c", "c", "l", "l", "r", "r", "r", "r"],
            keep=[staff_card(staff[0]), staff[0].mobile])
    b.paragraph("")
    b.paragraph("说明：绩效工资为第三季度绩效的 10 月预发数，四季度绩效方案另行发放。", size=9)
    b.page()
    b.heading("扣款项与实发金额", level=2)
    rows = [["工号", "姓名", "养老保险", "医疗保险", "失业保险", "公积金", "个税", "实发金额"]]
    for p, gross in calc:
        ss = round(gross * 0.08, 2)
        mi = round(gross * 0.02, 2)
        ui = round(gross * 0.005, 2)
        hf = round(gross * 0.12, 2)
        tax = round(max(0, (gross - ss - mi - ui - hf - 5000)) * 0.03, 2)
        net = round(gross - ss - mi - ui - hf - tax, 2)
        rows.append([p.eid, p.name, "%.2f" % ss, "%.2f" % mi, "%.2f" % ui, "%.2f" % hf, "%.2f" % tax, "%.2f" % net])
    b.table(rows, col_widths=[0.11, 0.11, 0.13, 0.13, 0.13, 0.13, 0.11, 0.15], size=10, align=["c", "c", "r", "r", "r", "r", "r", "r"])
    b.paragraph("")
    b.paragraph("如对工资明细有疑问，请在 2024 年 11 月 12 日前联系财务科 %s，分机 8502。" % cl.name, size=10)
    b.paragraph("本文件已加密，打开口令另行邮件发送。【测试样本·虚拟数据】", size=9)
    art = b.build(compress=True, user_password=PF.PW_PDF_GZ, owner_password="LlchOwner#Fin2024", encryption="aes128", permissions=["print"])
    pl = []
    for p, _ in calc[:6]:
        pl += [P("bank_card", staff_card(p), "第 1 页工资卡号列：%s" % p.name), P("person", p.name, "第 1 页姓名列"), P("phone", p.mobile, "第 1 页手机号列")]
    pl += [P("person", cl.name, "页眉；文档属性"), P("department", "信息科", "页眉"), P("organization", PF.ORG_FULL, "标题")]
    c.add("F4", art, pl, password=PF.PW_PDF_GZ)


# ----------------------------------------------------------------------------------------------------------------
@gen("F5")
def f5(c: Ctx):
    ym = person("袁明")
    when = dt.datetime(2024, 10, 18, 16, 0)
    rng = Ctx.rng("F5")
    pts = sorted([p for p in PF.PATIENTS if p.insurance in ("职工医保", "居民医保") and p.discharge.month == 9], key=lambda p: p.inpatient_no)[:18]
    # 违规类型按正文口径（重复收费 17、超限定支付范围 12、分解住院 8，其余递减）加权抽样，金额按类型给量级
    kinds = [("重复收费", "同一日内重复收取静脉输液费", 17, (2800, 12000)), ("超限定支付范围", "限二线用药未提供适应证证明", 12, (1800, 9000)),
             ("分解住院", "同一病种 15 日内再次入院", 8, (6500, 15000)), ("超标准收费", "护理费按级别上调", 4, (400, 2800)),
             ("串换项目", "手术耗材按高值耗材结算", 3, (300, 2400)), ("违反诊疗规范", "无医嘱检查费用", 2, (700, 4200))]
    pool = []
    for name, desc, w, (lo, hi) in kinds:
        pool += [name] * w
    amt_of = {name: (lo, hi) for name, desc, w, (lo, hi) in kinds}
    sel = [rng.choice(pool) for _ in pts]
    amts = [round(rng.uniform(*amt_of[k]), 2) for k in sel]
    sum_sel = round(sum(amts), 2)
    b = PdfBuilder()
    b.info(title="2024年第三季度医保基金使用自查报告", author="医保办 袁明", subject="医保基金自查", keywords="医保;自查;基金", created=when, modified=when, Company=PF.ORG_FULL)
    b.heading("临澜市中心医院 2024 年第三季度医保基金使用自查报告", level=1, align="center")
    b.paragraph("定点医疗机构编码：%s　　报送对象：临澜市医疗保障局基金监管科　　报送日期：2024 年 10 月 18 日" % PF.YB_ORG_CODE, size=10, align="center")
    b.heading("一、自查概况", level=2)
    b.paragraph("按照市医保局《关于开展 2024 年第三季度定点医疗机构医保基金使用自查自纠的通知》要求，医保办会同医务科、财务科、药剂科、信息科，"
                "对 2024 年 7 月 1 日至 9 月 30 日期间的住院与门诊统筹结算数据开展了自查。本季度共结算住院 11,284 人次，基金支付 6,382.7 万元；门诊统筹 86,310 人次，基金支付 1,426.3 万元。"
                "自查采用系统筛查与人工复核结合的方式，筛查规则包括重复收费、超限定支付范围、分解住院、超标准收费、串换项目等 18 类。", size=11, indent=22)
    b.heading("二、发现的问题", level=2)
    b.paragraph("共筛查出疑点单据 163 份，经病历与收费明细复核确认违规 46 份，涉及基金 38.4 万元，其中住院 31 份、门诊统筹 15 份。"
                "违规类型以重复收费（17 份）、超限定支付范围（12 份）和分解住院（8 份）为主，三类合计 37 份、涉及金额约 28 万元，占全部违规金额的 72%%。"
                "医院已全部追回相关费用，并对相关科室通报批评。", size=11, indent=22)
    b.heading("三、违规结算明细（节选）", level=2)
    b.paragraph("下表节选住院违规中涉及金额最大的 18 份（合计 %.2f 元，占全部违规金额的 %d%%），其余 28 份门诊统筹与住院明细见报送附表。" % (sum_sel, round(sum_sel / 384000 * 100)), size=10, indent=22)
    rows = [["序号", "姓名", "身份证号", "科室", "结算号", "违规类型", "金额（元）"]]
    for i, (p, k, a) in enumerate(zip(pts, sel, amts), 1):
        rows.append([str(i), p.name, p.id_card, p.dept, "JS33990%s%04d" % (p.discharge.strftime("%Y%m%d"), int(p.inpatient_no[-4:]) + 3000), k, "%.2f" % a])
    b.table(rows, col_widths=[0.07, 0.1, 0.2, 0.15, 0.22, 0.14, 0.12], size=8.5, align=["c", "c", "l", "l", "l", "l", "r"], keep=[pts[0].id_card])
    b.page()
    b.heading("四、原因分析", level=2)
    b.paragraph("一是部分临床科室对医保收费政策更新不及时，医嘱套餐中遗留已调整的收费项目；二是 HIS 对同日重复收费、限定支付条件的前置提示规则不完整；"
                "三是出院结算审核仍依赖人工抽查，覆盖比例不足 30%；四是医保知识培训针对性不强，新入职医师掌握不够。", size=11, indent=22)
    b.heading("五、整改措施", level=2)
    b.paragraph("1. 信息科与云衡医疗在 HIS 增加 12 条前置规则，对重复收费、超限定支付范围、分解住院在医嘱开立与出院结算环节弹窗提示，计划 11 月底上线；"
                "2. 医保办每月向科室反馈违规排名，纳入科室绩效考核；3. 医务科组织各科室医保联络员培训，覆盖全部临床医师；"
                "4. 对分解住院开展专项病历评审，评审结果与科主任绩效挂钩；5. 下季度起将出院结算审核覆盖比例提升到 60% 以上。", size=11, indent=22)
    b.heading("六、其他说明", level=2)
    b.paragraph("本报告所列明细包含参保人身份证号等敏感信息，仅用于上报医保局，不得在院内扩散。联系人：医保办 %s，分机 8606，手机 %s。" % (ym.name, ym.mobile), size=11, indent=22)
    b.paragraph("【测试样本·虚拟数据】", size=9)
    art = b.build(compress=True)
    pl = []
    for p in pts[:6]:
        pl += [P("person", p.name, "第 1 页违规明细"), P("id_card", p.id_card, "第 1 页违规明细")]
    pl += [P("person", ym.name, "第 2 页联系人；文档属性"), P("phone", ym.mobile, "第 2 页联系人"), P("department", "医保办", "标题下方说明"),
           P("department", "医务科", "第一节"), P("organization", PF.ORG_FULL, "标题")]
    c.add("F5", art, pl)
