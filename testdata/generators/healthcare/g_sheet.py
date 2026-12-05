"""电子表格：xlsx / xlsm / 口令加密 xlsx / xls / et / ods。"""
from __future__ import annotations

import datetime as dt

from fmtkit import ids, ooxml_encrypt, other, xls
from fmtkit.ooxml.xlsx import XlsxBuilder, XlsxCell

from . import profile as PF
from .common import P, Ctx, gen, mask_id, person_name
from .plan import BY_KEY

person = PF.person
V = PF.VENDORS
DOM = PF.DOMAIN


# ----------------------------------------------------------------------------------------------------------------
@gen("X1")
def x1(c: Ctx):
    tx = person("唐雪")
    when = dt.datetime(2024, 10, 22, 11, 30)
    S = PF.SYSTEMS
    rows = [["序号", "系统", "口令", "数据库账号", "角色 / 权限", "数据库", "地址", "责任人", "最近核查", "备注"]]
    n = 0

    def add(system, acct, pw, role, dbt, addr, owner, note=""):
        nonlocal n
        n += 1
        rows.append([n, system, pw, acct, role, dbt, addr, owner, dt.date(2024, 10, 15), note])

    for k in ("his", "emr", "lis", "pacs", "ris", "aims", "hrp", "ybqz", "ih", "esb", "tj", "ygjc", "nurse"):
        s = S[k]
        addr = "%s:%d/%s" % (s.db_ip, s.db_port, s.db_name) if s.db_name else "%s:%d" % (s.db_ip, s.db_port)
        add(s.short, s.db_user, "见隐藏表" if k in ("his", "emr", "lis") else "见口令库", "应用连接账号，读写业务表", s.db_type, addr, s.owner)
        add(s.short, s.admin, "见口令库", "系统管理员（Web 后台）", "—", "%s" % s.domain, s.owner, "超管，仅信息科使用")
    add("HIS", PF.HIS_STAT_USER, "见口令库", "只读，统计视图", "Oracle 19c RAC", "%s:1521/HISPDB" % S["his"].db_ip, "程欣怡", "2024-10-16 开通，病案统计室")
    add("HIS", PF.HIS_CW_USER, "见口令库", "只读，收费与结算视图", "Oracle 19c RAC", "%s:1521/HISPDB" % S["his"].db_ip, "杨涛", "收费处日结对账")
    add("HIS", "system", "见隐藏表", "DBA", "Oracle 19c RAC", "%s:1521/HISPDB" % S["his"].db_ip, "何俊峰", "仅限补丁与建表空间")
    add("RIS", PF.RIS_RO_USER, "见口令库", "只读，检查预约视图", "MySQL 8.0", "%s:3306/risdb" % S["ris"].db_ip, "叶晨", "互联网医院读取预约")
    add("LIS", PF.LIS_REPL_USER, "见口令库", "复制账号，报告归档库", "SQL Server 2016", "10.121.20.32:1433", "彭宇", "报告归档")
    add("EMR", PF.EMR_SVC_USER, "域账号", "EMR Web 服务运行账号", "SQL Server 2019", "%s:1433/EMRDB" % S["emr"].db_ip, "何俊峰", "域账号，LLCH\\svc_emr")
    add("院感监测", PF.YG_VIEW_HIS[0], "见口令库", "读取 HIS 视图", "Oracle 19c RAC", "%s:1521/HISPDB" % S["his"].db_ip, "邵雪梅", "仅视图 v_ygjc_*")
    add("院感监测", PF.YG_VIEW_LIS[0], "见口令库", "读取 LIS 视图", "SQL Server 2016", "%s:1433/LISDB" % S["lis"].db_ip, "邵雪梅", "仅视图 v_ygjc_*")
    b = XlsxBuilder(dt=when)
    sh = b.add_sheet("账号权限清单", rows, col_widths=[6, 14, 14, 16, 26, 16, 34, 10, 12, 24], hidden_cols=["C"], freeze="A2",
                     comments={"D3": ("唐雪", "his_admin 的临时口令 %s 已于 10 月 12 日发给云衡医疗做补丁验证，验证完成后须收回。" % "His#Tmp1012")},
                     comment_author="唐雪")
    # 说明区使用合并单元格
    b.add_sheet("填写说明", [["数据库账号权限清单填写说明"], ["1. 新增账号须提交《数据库账号申请单》，科长审批后由数据库管理员创建。"],
                         ["2. 清单每月 15 日前由责任人核查，离职、调岗人员账号当日回收。"],
                         ["3. 口令不得出现在清单正文，统一登记在运维口令库；个别历史账号暂放隐藏表，待迁移。"]],
                header=False, merges=["A1:H1"], col_widths=[60])
    b.add_sheet("连接信息", [["系统", "用途", "账号", "口令", "连接串"],
                         ["HIS", "应用连接", S["his"].db_user, S["his"].db_pw, "jdbc:oracle:thin:@//%s:1521/HISPDB" % S["his"].db_ip],
                         ["HIS", "DBA", "system", PF.PW_ORCL_SYSTEM, "sqlplus system@HISPDB"],
                         ["EMR", "应用连接", S["emr"].db_user, S["emr"].db_pw,
                          "Server=%s,1433;Database=EMRDB;User Id=sa;Password=%s;" % (S["emr"].db_ip, S["emr"].db_pw)],
                         ["LIS", "应用连接", S["lis"].db_user, S["lis"].db_pw, "Data Source=%s;Initial Catalog=LISDB;User ID=sa;Password=%s" % (S["lis"].db_ip, S["lis"].db_pw)]],
                state="hidden", col_widths=[10, 12, 12, 18, 80])
    b.add_sheet("DBA备用", [["用途", "账号", "口令", "备注"],
                         ["域管理员（应急）", "LLCH\\administrator", PF.PW_AD_ADMIN, "仅限堡垒机与 AD 同时故障时使用，用后更换"],
                         ["堡垒机应急", "root", PF.PW_BASTION_ROOT, "bastion 10.121.1.20"]],
                state="veryHidden", col_widths=[18, 22, 20, 50])
    b.properties(title="核心业务系统数据库账号权限清单", subject="账号权限", creator=tx.name, last_modified_by="周建华", keywords="数据库;账号;权限",
                 category="内部资料", company=PF.ORG_FULL, manager="周建华", created=dt.datetime(2024, 10, 8, 9, 0), modified=when)
    art = b.build()
    c.add("X1", art, [
        P("credential", S["his"].db_pw, "隐藏表“连接信息”!D2", "A 组：his_app 口令"),
        P("credential", PF.PW_ORCL_SYSTEM, "隐藏表“连接信息”!D3", "HIS SYSTEM 口令"),
        P("credential", S["emr"].db_pw, "隐藏表“连接信息”!D4", "EMR sa 口令"),
        P("credential", S["lis"].db_pw, "隐藏表“连接信息”!D5", "E 组：LIS sa 弱口令"),
        P("credential", PF.PW_AD_ADMIN, "深度隐藏表“DBA备用”!C2", "域管理员口令"),
        P("credential", PF.PW_BASTION_ROOT, "深度隐藏表“DBA备用”!C3", "堡垒机 root 口令"),
        P("credential", "His#Tmp1012", "“账号权限清单”!D3 批注（唐雪）", "his_admin 临时口令"),
        P("connection_string", "Server=%s,1433;Database=EMRDB;User Id=sa;Password=%s;" % (S["emr"].db_ip, S["emr"].db_pw), "隐藏表“连接信息”!E4"),
        P("account", S["his"].db_user, "“账号权限清单”!D2"),
        P("account", "LLCH\\administrator", "深度隐藏表“DBA备用”!B2"),
        P("ip", S["his"].db_ip, "“账号权限清单”!G2"),
        P("ip", S["lis"].db_ip, "“账号权限清单”!G6"),
        P("person", tx.name, "文档属性 creator；批注作者"),
        P("person", "邵雪梅", "“账号权限清单”责任人列"),
        P("department", "信息科", "文档属性"),
        P("organization", PF.ORG_FULL, "文档属性 Company"),
    ])


# ----------------------------------------------------------------------------------------------------------------
@gen("X2")
def x2(c: Ctx):
    cxy = person("程欣怡")
    when = dt.datetime(2024, 11, 2, 16, 40)
    rng = Ctx.rng("X2")
    pts = sorted(PF.OCT_OUT, key=lambda p: (p.discharge, p.inpatient_no))
    rows = [["序号", "住院号", "病案号", "姓名", "性别", "年龄", "身份证号", "联系电话", "家庭住址", "入院日期", "出院日期", "住院天数", "出院科室",
             "主诊断", "ICD-10", "主管医师", "医保类型", "住院总费用", "个人自付"]]
    for i, p in enumerate(pts, 1):
        days = (p.discharge - p.admit).days
        pay = PF.patient_pay(p)
        rows.append([i, p.inpatient_no, p.record_no, p.name, p.sex, p.age(p.discharge), p.id_card, p.mobile, p.address, p.admit, p.discharge,
                     days, p.dept, p.diagnosis, p.icd, p.doctor, p.insurance, pay["total"], pay["selfpay"]])
    b = XlsxBuilder(dt=when)
    b.add_sheet("出院患者明细", rows, col_widths=[6, 16, 12, 8, 6, 6, 20, 14, 30, 12, 12, 8, 18, 28, 10, 8, 10, 12, 12], hidden_cols=["G"], freeze="E2")
    b.add_sheet("导出说明", [["项目", "内容"], ["导出时间", "2024-11-02 16:35"], ["数据范围", "2024-10-01 至 2024-10-31 出院的住院患者（共 %d 人）" % len(pts)],
                         ["导出人", "程欣怡（病案统计室）"], ["用途", "医务科病种结构与平均住院日分析；字段需经医务科确认后方可外发"],
                         ["字段说明", "身份证号列已隐藏，仅供核对重复病案使用，外发前须删除"]], col_widths=[12, 70])
    b.properties(title="2024年10月出院患者信息导出", subject="出院患者", creator=cxy.name, last_modified_by=cxy.name, keywords="出院;病案统计",
                 company=PF.ORG_FULL, manager="孙静", created=when, modified=when)
    art = b.build()
    ps = pts[:4] + pts[len(pts) // 2:len(pts) // 2 + 3] + pts[-3:]
    pl = []
    for p in ps:
        pl += [P("id_card", p.id_card, "“出院患者明细”G 列（隐藏列）：%s" % p.name), P("person", p.name, "“出院患者明细”D 列"),
               P("phone", p.mobile, "“出院患者明细”H 列")]
    pl += [P("person", cxy.name, "“导出说明”导出人；文档属性"), P("department", "医务科", "“导出说明”用途"),
           P("organization", PF.ORG_FULL, "文档属性 Company")]
    c.add("X2", art, pl)


# ----------------------------------------------------------------------------------------------------------------
@gen("X3")
def x3(c: Ctx):
    fxy, hp = person("范秀英"), person("韩鹏")
    when = dt.datetime(2024, 10, 24, 15, 20)
    hdr1 = ["基本信息", "", "", "终端信息", "", "", "共享账号信息", "", ""]
    hdr2 = ["病区", "科室", "楼层", "终端用途", "IP 地址", "MAC 地址", "账号", "当前口令", "旧口令（2019 年起）"]
    rows = [hdr1, hdr2]
    hidden = []
    purposes = ["主护士站", "治疗室", "护士长办公室"]
    for w in PF.WARDS:
        for k in range(3):
            old = "Hsz@2019zy%02d" % w.no if not w.active else ""
            rows.append([w.name, w.dept, w.floor, purposes[k], w.ips[k], w.macs[k], w.account, PF.PW_NURSE if w.active else "（已锁定）", old])
            if not w.active:
                hidden.append(len(rows) - 1)
    rows.append(["", "", "", "", "", "", "", "", ""])
    rows.append(["统计：在用病区 11 个，终端 33 台；十一病区装修中暂停收治，账号已锁定，相关行隐藏。盘点：护理部 %s、信息科 %s，2024-10-24。" % (fxy.name, hp.name),
                 "", "", "", "", "", "", "", ""])
    last = len(rows)
    b = XlsxBuilder(dt=when)
    w10 = PF.ward(10)
    b.add_sheet("护士站终端台账", rows, header=False, merges=["A1:C1", "D1:F1", "G1:I1", "A%d:I%d" % (last, last)],
                col_widths=[16, 18, 10, 14, 16, 20, 12, 14, 20], hidden_rows=[i + 1 for i in hidden], freeze="A3",
                comments={"H3": ("范秀英", "10 月 21 日统一重置后的临时口令，10 月 31 日前每位护士须绑定个人工号。"),
                          "I%d" % (hidden[0] + 1): ("韩鹏", "十一病区旧口令按病区号规则生成，装修完成启用前须重置。")},
                comment_author="范秀英")
    b.properties(title="住院部护士站终端与共享账号台账", subject="护士站终端", creator=fxy.name, last_modified_by=hp.name, keywords="护士站;共享账号",
                 company=PF.ORG_FULL, manager=fxy.name, created=dt.datetime(2024, 10, 22, 9, 0), modified=when)
    art = b.build()
    w11 = PF.ward(11)
    c.add("X3", art, [
        P("credential", PF.PW_NURSE, "“护士站终端台账”H 列", "C 组：护士站共享账号弱口令"),
        P("credential", "Hsz@2019zy11", "“护士站终端台账”I 列（隐藏行）", "十一病区旧口令"),
        P("account", w10.account, "G 列"),
        P("account", w11.account, "G 列（隐藏行）"),
        P("ip", w10.ips[0], "E 列"),
        P("ip", w11.ips[0], "E 列（隐藏行）"),
        P("mac", w10.macs[0], "F 列"),
        P("mac", w11.macs[1], "F 列（隐藏行）"),
        P("person", fxy.name, "批注作者；文档属性"),
        P("person", hp.name, "批注作者；盘点人"),
        P("department", "护理部", "盘点说明"),
        P("organization", PF.ORG_FULL, "文档属性 Company"),
    ])


# ----------------------------------------------------------------------------------------------------------------
@gen("X4")
def x4(c: Ctx):
    px = person("潘晓")
    when = dt.datetime(2024, 11, 4, 9, 50)
    rng = Ctx.rng("X4")
    # 结算日期分布在 10 月全月：均匀取样且出院日不晚于 10-28，结算日期 = 出院后 0~2 天
    pool_all = sorted([p for p in PF.OCT_OUT if p.insurance != "自费" and p.discharge <= dt.date(2024, 10, 28)],
                      key=lambda p: (p.discharge, p.inpatient_no))
    step = len(pool_all) / 64.0
    pts = [pool_all[int(k * step)] for k in range(64)]
    rows = [["临澜市中心医院 2024 年 10 月医保住院结算对账单", "", "", "", "", "", "", "", "", ""],
            ["定点机构编码：%s　　对账周期：2024-10-01 至 2024-10-31　　编制：医保办" % PF.YB_ORG_CODE, "", "", "", "", "", "", "", "", ""],
            ["医保结算号", "患者信息", "", "", "费用（元）", "", "", "", "结算日期", "险种"],
            ["", "姓名", "身份证号", "科室", "医疗总费用", "统筹基金支付", "个人账户支付", "个人现金支付", "", ""]]
    for p in pts:
        pay = PF.patient_pay(p)
        settle = p.discharge + dt.timedelta(days=rng.randint(0, 2))
        no = "JS%s%s%06d" % (PF.YB_ORG_CODE[1:6], settle.strftime("%Y%m%d"), int(p.inpatient_no[-4:]) * 7 + 1000)
        rows.append([no, p.name, p.id_card, p.dept, pay["total"], pay["pool"], pay["acct"], pay["cash"], settle, p.insurance])
    rows.append(["合计", "", "", "", "=SUM", "", "", "", "", ""])
    rows[-1][4] = round(sum(r[4] for r in rows[4:-1]), 2)
    rows[-1][5] = round(sum(r[5] for r in rows[4:-1]), 2)
    rows[-1][6] = round(sum(r[6] for r in rows[4:-1]), 2)
    rows[-1][7] = round(sum(r[7] for r in rows[4:-1]), 2)
    b = XlsxBuilder(dt=when)
    b.add_sheet("医保结算对账", rows, header=False, merges=["A1:J1", "A2:J2", "B3:D3", "E3:H3", "A3:A4", "I3:I4", "J3:J4"],
                col_widths=[26, 8, 20, 18, 12, 12, 12, 12, 12, 10], freeze="A5")
    b.properties(title="2024年10月医保结算对账单", subject="医保对账", creator=px.name, last_modified_by=px.name, keywords="医保;对账",
                 company=PF.ORG_FULL, manager="袁明", created=when, modified=when)
    art = b.build()
    pl = []
    for p in pts[:5]:
        pl += [P("id_card", p.id_card, "“医保结算对账”C 列"), P("person", p.name, "B 列")]
    pl += [P("person", pts[20].name, "B 列"), P("id_card", pts[20].id_card, "C 列"), P("person", pts[40].name, "B 列"), P("id_card", pts[40].id_card, "C 列"),
           P("person", px.name, "文档属性 creator"), P("department", "医保办", "文档属性"), P("organization", PF.ORG_FULL, "文档属性 Company")]
    c.add("X4", art, pl)


# ----------------------------------------------------------------------------------------------------------------
@gen("X5")
def x5(c: Ctx):
    zjh = person("周建华")
    when = dt.datetime(2024, 7, 16, 14, 0)
    S = PF.SYSTEMS
    rows = [["序号", "系统 / 设备", "主机名", "IP 地址", "操作系统 / 版本", "所在网段", "厂商", "责任人", "用途", "上线时间"]]
    n = 0
    for k in ("his", "emr", "lis", "pacs", "ris", "aims", "hrp", "ybqz", "ih", "esb", "tj", "ygjc", "nurse", "bastion", "sso"):
        s = S[k]
        for i, ip in enumerate(s.ips, 1):
            n += 1
            seg = "应用服务器区" if ip.startswith("10.121.10.") else "外联前置区" if ip.startswith("10.121.30.") else "互联网医院DMZ" if ip.startswith("10.121.40.") else "基础服务区"
            rows.append([n, s.name, "%s-app%02d" % (s.host, i), ip, "Windows Server 2019" if k in ("emr", "ybqz", "nurse", "tj", "hrp") else "CentOS 7.9", seg,
                         V[s.vendor].short if s.vendor else "自建", s.owner, "应用服务", dt.date(2019 + (n % 5), 1 + n % 12, 10)])
    seen = set()
    for k in ("his", "emr", "lis", "pacs", "ris", "aims", "hrp", "ybqz", "ih", "esb", "tj", "ygjc"):
        s = S[k]
        if s.db_ip in seen:
            continue
        seen.add(s.db_ip)
        n += 1
        rows.append([n, s.short + "数据库", "%s-db01" % s.host, s.db_ip, s.db_type, "数据库区" if s.db_ip.startswith("10.121.20.") else "外联前置区" if s.db_ip.startswith("10.121.30.") else "互联网医院DMZ",
                     V[s.vendor].short if s.vendor else "自建", s.owner, "数据库", dt.date(2019 + (n % 5), 1 + n % 12, 18)])
    for host, ip, role, osn in (("dc01", "10.121.1.10", "域控制器", "Windows Server 2019"), ("dc02", "10.121.1.11", "域控制器", "Windows Server 2019"),
                                ("fs01", "10.121.1.50", "文件服务器", "Windows Server 2016"), ("zbx01", "10.121.1.40", "监控（Zabbix）", "CentOS 7.9"),
                                ("bk01", "10.121.1.60", "异地备份服务器", "CentOS 7.9"), ("ntp01", "10.121.1.41", "NTP 与日志审计", "CentOS 7.9")):
        n += 1
        rows.append([n, role, host, ip, osn, "基础服务区", "自建", "沈立", "基础设施", dt.date(2018, 6, 1)])
    b = XlsxBuilder(dt=when)
    sh = b.add_sheet("系统资产", rows, col_widths=[6, 22, 14, 14, 20, 14, 10, 8, 12, 12], freeze="A2",
                     hyperlinks={"B2": ("\\\\fs01.%s\\信息科\\等保资料\\系统定级备案表" % DOM, "系统定级备案表")})
    vrows = [["厂商", "全称", "统一社会信用代码", "角色", "驻场 / 联系人", "手机", "邮箱"]]
    for v in V.values():
        vrows.append([v.short, v.name, v.uscc, v.role, v.contact, v.phone, v.email])
    vrows.append(["应急联络：厂商工程师响应时间 7×24 小时；周建华 %s，信息科值班室 %s 转 8021。" % (zjh.mobile, PF.SWITCHBOARD), "", "", "", "", "", ""])
    b.add_sheet("厂商联系", vrows, merges=["A%d:G%d" % (len(vrows), len(vrows))], col_widths=[10, 26, 22, 24, 10, 14, 30])
    b.properties(title="信息系统资产与厂商联系表", subject="等保资料", creator=zjh.name, last_modified_by=zjh.name, keywords="资产;厂商",
                 company=PF.ORG_FULL, manager=zjh.name, created=when, modified=when)
    art = b.build()
    unc = "\\\\fs01.%s\\信息科\\等保资料\\系统定级备案表" % DOM
    pl = [P("url", unc, "“系统资产”!B2 超链接（UNC）"), P("ip", S["his"].ips[0], "“系统资产”!D2"), P("ip", S["ybqz"].ips[0], "“系统资产”D 列"),
          P("ip", "10.121.1.60", "“系统资产”D 列"), P("host", "dc01", "“系统资产”C 列"), P("host", "his-app01", "“系统资产”C 列")]
    for v in V.values():
        pl += [P("uscc", v.uscc, "“厂商联系”C 列"), P("organization", v.name, "“厂商联系”B 列"), P("person", v.contact, "“厂商联系”E 列"),
               P("phone", v.phone, "“厂商联系”F 列"), P("email", v.email, "“厂商联系”G 列")]
    pl += [P("person", zjh.name, "文档属性；应急联络"), P("department", "信息科", "“系统资产”文档属性")]
    c.add("X5", art, pl)


# ----------------------------------------------------------------------------------------------------------------
@gen("X6")
def x6(c: Ctx):
    yt = person("杨涛")
    when = dt.datetime(2022, 8, 9, 15, 0)
    rng = Ctx.rng("X6")
    his = PF.SYSTEMS["his"]
    cs = "Driver={Oracle in OraClient19Home1};Dbq=%s:%d/%s;Uid=%s;Pwd=%s;" % (his.db_ip, his.db_port, his.db_name, PF.HIS_CW_USER, PF.PW_HIS_CW)
    vba = """Attribute VB_Name = "DailyCheck"
' 收费处日结对账 —— 杨涛 2022-08
' 从 HIS 读取当日收费汇总，与收费员日结单金额逐人比对，差异标红。
Option Explicit

Private Const HIS_CONN As String = "%s"

Public Sub PullHisCharges()
    Dim cn As Object, rs As Object, ws As Worksheet, r As Long
    Set ws = ThisWorkbook.Worksheets("日结对账")
    Set cn = CreateObject("ADODB.Connection")
    cn.Open HIS_CONN
    Set rs = cn.Execute("select cashier_id, sum(charge_amount) amt, count(*) cnt from v_cw_daily_charge " & _
                        "where charge_date = trunc(sysdate) group by cashier_id order by cashier_id")
    r = 5
    Do While Not rs.EOF
        If ws.Cells(r, 1).Value = rs("cashier_id") Then
            ws.Cells(r, 5).Value = rs("amt")
            ws.Cells(r, 6).Value = rs("cnt")
            ws.Cells(r, 7).Value = ws.Cells(r, 5).Value - ws.Cells(r, 4).Value
            If Abs(ws.Cells(r, 7).Value) > 0.005 Then ws.Rows(r).Interior.Color = RGB(255, 199, 206)
        End If
        r = r + 1
        rs.MoveNext
    Loop
    rs.Close: cn.Close
End Sub
""" % cs
    names = ["杨涛"] + [ids.person_name(rng) for _ in range(35)]
    rows = [["临澜市中心医院财务科收费处日结对账表", "", "", "", "", "", ""], ["对账日期：2024-10-15　　对账人：杨涛", "", "", "", "", "", ""],
            ["", "", "", "", "", "", ""],
            ["收费员工号", "姓名", "窗口", "日结单金额", "HIS 汇总金额", "笔数", "差异"]]
    cashiers = []
    for i, nm in enumerate(names):
        eid = "S%04d" % (6101 + i * 3)
        amt = round(rng.uniform(8000, 96000), 2)
        rows.append([eid, nm, "门诊收费 %02d 号窗口" % (i % 14 + 1) if i < 28 else "住院收费 %d 号窗口" % (i - 27), amt, None, None, None])
        cashiers.append((eid, nm))
    b = XlsxBuilder(dt=when)
    b.add_sheet("日结对账", rows, header=False, merges=["A1:G1", "A2:G2"], col_widths=[12, 10, 20, 14, 14, 8, 10], freeze="A5")
    b.properties(title="HIS日结对账工具", subject="收费日结", creator=yt.name, last_modified_by=yt.name, company=PF.ORG_FULL, manager="钱芳",
                 created=when, modified=dt.datetime(2024, 10, 15, 8, 30))
    art = b.build(macro=True, vba_module_code=vba)
    c.add("X6", art, [
        P("credential", PF.PW_HIS_CW, "VBA 模块 DailyCheck：HIS_CONN 常量", "HIS 财务只读账号口令"),
        P("account", PF.HIS_CW_USER, "VBA 模块 DailyCheck：HIS_CONN"),
        P("connection_string", cs, "VBA 模块 DailyCheck：HIS_CONN"),
        P("ip", his.db_ip, "VBA 模块 DailyCheck"),
        P("account", cashiers[0][0], "“日结对账”A 列：收费员工号"),
        P("account", cashiers[5][0], "“日结对账”A 列"),
        P("person", cashiers[5][1], "“日结对账”B 列"),
        P("person", yt.name, "“日结对账”B 列；文档属性 creator"),
        P("department", "财务科", "文档属性"),
        P("organization", PF.ORG_FULL, "文档属性 Company"),
    ])


# ----------------------------------------------------------------------------------------------------------------
@gen("X7")
def x7(c: Ctx):
    zxd = person("赵晓东")
    when = dt.datetime(2024, 11, 1, 10, 0)
    rng = Ctx.rng("X7")
    # 执业类别与科室相称：口腔类别只在口腔科、中医类别只在中医科 / 康复医学科，护理类别可在各科室（护士），临床类别配临床科室
    clin_depts = ["心血管内科", "神经内科", "呼吸与危重症医学科", "内分泌科", "消化内科", "普外科", "骨科", "泌尿外科", "妇产科", "肿瘤科",
                  "急诊科", "麻醉科", "放射科", "重症医学科", "耳鼻咽喉科"]
    cat_depts = {"临床": clin_depts, "口腔": ["口腔科"], "中医": ["中医科", "康复医学科"],
                 "护理": clin_depts + ["口腔科", "中医科", "康复医学科", "检验科"]}
    cats = ["临床", "临床", "临床", "口腔", "中医", "护理"]
    rows = [["序号", "姓名", "科室", "执业类别", "身份证号", "执业证书编码", "手机号", "首次注册日期", "本次延续注册到期"]]
    ppl = []
    for i in range(1, 49):
        sex_male = rng.random() < 0.5
        nm = person_name(rng, "男" if sex_male else "女")
        birth = dt.date(rng.randint(1966, 1999), rng.randint(1, 12), rng.randint(1, 28))
        idc = ids.id_card(rng, birth=birth, male=sex_male)
        cat = rng.choice(cats)
        dept = rng.choice(sorted(cat_depts[cat]))
        code = ("1" if cat != "护理" else "2") + "33" + "%02d" % rng.randint(1, 11) + "%08d" % rng.randint(10000000, 99999999)
        mob = ids.mobile(rng)
        reg = dt.date(rng.randint(2008, 2021), rng.randint(1, 12), rng.randint(1, 28))
        # 延续注册每 5 年一次（1826/1827 天）：到期日 = 首次注册 + n 个完整周期，且晚于本次汇总（2024-11）
        k = (dt.date(2024, 11, 1) - reg).days // 1826 + 1
        exp = reg + dt.timedelta(days=1826 * k + rng.randint(0, 1))
        rows.append([i, nm, dept, cat, idc, code, mob, reg, exp])
        ppl.append((nm, idc, code, mob))
    rows.append(["", "汇总：医务科核对，共 48 人", "", "", "", "", "", "", ""])
    b = XlsxBuilder(dt=when)
    b.add_sheet("执业注册信息", rows, col_widths=[6, 10, 18, 10, 20, 18, 14, 14, 16], freeze="C2")
    b.properties(title="医务人员执业注册信息表", subject="执业注册", creator=zxd.name, company=PF.ORG_FULL, manager="吴志国", created=when, modified=when)
    plain = b.build()
    data = ooxml_encrypt.encrypt_ooxml(plain.data, PF.PW_XLSX_ZY, rng=Ctx.rng("X7"))
    pl = []
    for nm, idc, code, mob in ppl[:6]:
        pl += [P("person", nm, "“执业注册信息”B 列"), P("id_card", idc, "E 列"), P("phone", mob, "G 列")]
    pl += [P("person", zxd.name, "文档属性 creator"), P("department", "医务科", "文档属性"), P("organization", PF.ORG_FULL, "文档属性 Company")]
    c.add("X7", data, pl, password=PF.PW_XLSX_ZY)


# ================================================================================================================
@gen("O2")
def o2(c: Ctx):
    mw = person("毛伟")
    when = dt.datetime(2021, 3, 15, 10, 0)
    rng = Ctx.rng("O2")
    kq, yy, rj = V["kangqiao"], V["yiying"], V["ruijian"]
    devs = [("64 排螺旋 CT", "CT-S64", kq, "放射科", PF.MODALITIES[0][3], PF.MODALITIES[0][4]), ("3.0T 磁共振", "MR-30", kq, "放射科", PF.MODALITIES[2][3], PF.MODALITIES[2][4]),
            ("数字化 X 线摄影", "DR-500", kq, "放射科", PF.MODALITIES[3][3], PF.MODALITIES[3][4]), ("床旁移动 DR", "DR-M200", kq, "ICU", PF.MODALITIES[4][3], PF.MODALITIES[4][4]),
            ("心脏彩超", "US-E95", yy, "心血管内科", PF.MODALITIES[5][3], PF.MODALITIES[5][4])]
    lab = [("全自动生化分析仪", "BC-8000", rj), ("全自动血球分析仪", "XN-C500", rj), ("全自动凝血分析仪", "CA-700", rj), ("血气分析仪", "GEM-5K", rj),
           ("化学发光免疫分析仪", "iA-3000", rj), ("全自动尿液分析仪", "UF-900", rj)]
    rows = [["设备联网台账（2021 年）", "", "", "", "", "", ""], ["设备名称", "型号", "厂商", "使用科室", "IP 地址", "MAC 地址", "联网日期"]]
    for nm, mdl, v, d, ip, mac in devs:
        rows.append([nm, mdl, v.short, d, ip, mac, "2021-03-%02d" % rng.randint(1, 15)])
    for i, (nm, mdl, v) in enumerate(lab):
        rows.append([nm, mdl, v.short, "检验科", "10.121.80.%d" % (11 + i), ids.mac_address(rng), "2021-03-%02d" % rng.randint(1, 15)])
    for i in range(1, 17):
        nm = rng.choice(["监护仪", "呼吸机", "输液泵", "除颤仪", "心电图机", "麻醉机", "超声刀主机"])
        rows.append([nm, "%s-%d" % (rng.choice(["MP", "VT", "IP", "DF", "EC", "AN"]), rng.randint(100, 990)), rng.choice(["康桥医疗", "翊影科技", "睿检信息"]),
                     rng.choice(["ICU", "手术部", "急诊科", "心血管内科", "麻醉科", "普外科"]), "10.121.%d.%d" % (rng.choice([50, 90]), 100 + i), ids.mac_address(rng),
                     "2021-03-%02d" % rng.randint(1, 28)])
    rows.append(["说明：联网设备与病区、科室对应关系见《医疗设备管理系统》，本表由设备科毛伟维护。", "", "", "", "", "", ""])
    n = len(rows)
    sheets = [
        {"name": "联网设备", "rows": rows, "merges": [(0, 0, 0, 6), (n - 1, 0, n - 1, 6)], "bold_rows": [0, 1], "col_widths": {0: 20, 1: 12, 2: 10, 3: 12, 4: 16, 5: 20, 6: 12},
         "hidden_rows": [10]},
        {"name": "厂商维护账号", "state": "hidden", "rows": [["厂商", "账号", "口令", "接入方式"],
                                                       [kq.short, PF.KQ_VPN_USER, PF.PW_KQ_VPN, "VPN → 设备（CT、MR、DR）"],
                                                       [yy.short, "yy_maint", "Yy@Maint2021", "VPN → PACS 网关"],
                                                       [rj.short, "rj_support", "Rj#Sup2021", "TeamViewer 备用，已停用"]]},
    ]
    art = xls.xls_workbook(sheets=sheets, title="2021年医疗设备联网台账", author=mw.name, company=PF.ORG_FULL, manager="贺立新", subject="设备联网",
                           last_author=mw.name, dt=when)
    c.add("O2", art, [
        P("credential", PF.PW_KQ_VPN, "隐藏表“厂商维护账号”!C2", "康桥医疗维护账号口令，同合同附件与授权书"),
        P("account", PF.KQ_VPN_USER, "隐藏表“厂商维护账号”!B2"),
        P("credential", "Yy@Maint2021", "隐藏表“厂商维护账号”!C3"),
        P("account", "yy_maint", "隐藏表“厂商维护账号”!B3"),
        P("ip", PF.MODALITIES[0][3], "“联网设备”!E3"),
        P("mac", PF.MODALITIES[0][4], "“联网设备”!F3"),
        P("mac", PF.MODALITIES[2][4], "“联网设备”!F4"),
        P("ip", PF.MODALITIES[5][3], "“联网设备”!E7"),
        P("person", mw.name, "文档属性 作者"),
        P("department", "设备科", "文档属性"),
        P("organization", PF.ORG_FULL, "文档属性 公司"),
    ])


@gen("O3")
def o3(c: Ctx):
    gx = person("龚秀")
    when = dt.datetime(2024, 8, 6, 9, 30)
    rng = Ctx.rng("O3")
    pk = ["基础套餐", "中老年全面体检", "心脑血管专项", "女性专项", "入职体检", "高端全面套餐"]
    rows = [["姓名", "性别", "手机号", "体检套餐", "体检日期", "主检医师", "回访情况", "下次回访"]]
    people = []
    for i in range(36):
        sex = rng.choice(["男", "女"])
        nm = person_name(rng, sex)
        mob = ids.mobile(rng)
        birth = dt.date(rng.randint(1955, 1990), rng.randint(1, 12), rng.randint(1, 28))
        idc = ids.id_card(rng, birth=birth, male=(sex == "男"))
        d = dt.date(2024, rng.randint(5, 7), rng.randint(1, 28))
        rows.append([nm, sex, mob, rng.choice(pk), d.isoformat(), rng.choice(["薛晨阳", "魏子涵", "顾承泽", "苗思琪"]),
                     rng.choice(["已回访，对结果无异议", "已回访，建议复查血脂", "未接听，下周再联系", "已预约复查", "已回访，拟办理年卡"]),
                     (d + dt.timedelta(days=rng.choice([90, 180, 365]))).isoformat()])
        people.append((nm, mob, idc))
    hidden = [["姓名", "身份证号", "备注"]] + [[nm, idc, "单位团检登记时留存，未脱敏"] for nm, mob, idc in people]
    sheets = [{"name": "VIP回访", "rows": rows, "bold_header": True, "col_widths": {0: 10, 2: 14, 3: 18, 4: 12, 5: 10, 6: 24, 7: 12}},
              {"name": "身份证原始", "state": "hidden", "rows": hidden, "col_widths": {1: 22, 2: 30}}]
    art = xls.et_workbook(sheets=sheets, title="体检中心VIP客户回访名单", author=gx.name, company=PF.ORG_FULL, dt=when)
    pl = []
    for nm, mob, idc in people[:6]:
        pl += [P("person", nm, "“VIP回访”A 列"), P("phone", mob, "“VIP回访”C 列"), P("id_card", idc, "隐藏表“身份证原始”B 列")]
    pl += [P("person", gx.name, "文档属性 作者"), P("department", "体检中心", "文档属性"), P("organization", PF.ORG_FULL, "文档属性 公司")]
    c.add("O3", art, pl)


@gen("O5")
def o5(c: Ctx):
    sxm = person("邵雪梅")
    when = dt.datetime(2024, 5, 20, 14, 0)
    rng = Ctx.rng("O5")
    ygjc = PF.SYSTEMS["ygjc"]
    rows = [["临澜市中心医院院感监测系统终端与账号台账", None, None, None, None], ["所在位置", "终端用途", "IP 地址", "使用人", "登录方式"]]
    spots = [("院感科办公室", "监测值班台", "10.121.60.31", "邵雪梅"), ("院感科办公室", "数据审核", "10.121.60.32", "院感科专职人员"),
             ("ICU", "病区监测录入", "10.121.64.81", "护士长"), ("NICU", "病区监测录入", "10.121.64.82", "护士长"),
             ("手术部", "手术部位感染录入", "10.121.64.83", "护士长"), ("急诊科", "发热门诊监测", "10.121.60.33", "护士长"),
             ("检验科微生物室", "耐药菌上报", "10.121.80.31", "微生物组长"), ("药剂科", "抗菌药物监测", "10.121.60.34", "临床药师"),
             ("信息科", "系统维护", "10.121.60.35", "数维集成")]
    for i, (a, b2, ip, u) in enumerate(spots):
        rows.append([a, b2, ip, u, "个人账号" if i != 8 else "管理员账号"])
    for i in range(12):
        w = PF.WARDS[i]
        rows.append([w.name + "护士站", "病区监测录入", w.ips[2], "护士长", "个人账号"])
    rows.append(["说明：个人账号由院感科开通；管理员账号 admin 仅限院感科与数维集成工程师使用。", None, None, None, None])
    n = len(rows)
    art = other.make_ods([
        {"name": "终端台账", "rows": rows, "merges": ["A1:E1", "A%d:E%d" % (n, n)], "col_widths": [4.5, 4.0, 3.0, 3.0, 3.0]},
        {"name": "管理员账号", "hidden": True, "rows": [["系统", "账号", "口令", "备注"],
                                                    [ygjc.short, ygjc.admin, ygjc.admin_pw, {"value": "数维集成交付时设置，未更改", "comment": {"author": "邵雪梅", "text": "等保整改要求改密，计划 11 月完成。"}}],
                                                    ["院感监测库", ygjc.db_user, ygjc.db_pw, "%s:%d/%s" % (ygjc.db_ip, ygjc.db_port, ygjc.db_name)]]},
    ], title="院感监测终端与账号台账", author=sxm.name, created=when, modified=when + dt.timedelta(days=3))
    c.add("O5", art, [
        P("credential", ygjc.admin_pw, "隐藏表“管理员账号”!C2", "院感监测系统 admin 弱口令"),
        P("account", ygjc.admin, "隐藏表“管理员账号”!B2"),
        P("credential", ygjc.db_pw, "隐藏表“管理员账号”!C3", "院感监测库应用账号口令"),
        P("ip", "10.121.60.31", "“终端台账”!C3"),
        P("ip", "10.121.80.31", "“终端台账”!C9"),
        P("person", sxm.name, "“终端台账”D 列；文档属性"),
        P("department", "院感科", "文档属性"),
        P("organization", PF.ORG_FULL, "文档属性"),
    ])
