"""Excel 类文件：xlsx（5）、xlsm（1）与扩展名伪装成 .xls 的 xlsx。每份台账都按各自的业务口径组织列与行。"""
from __future__ import annotations

import datetime as dt

from fmtkit import ids
from fmtkit.ooxml.xlsx import XlsxBuilder, XlsxCell

import lcb_profile as PF
from lcb_core import R, Res, P, gen, people
from lcb_util import D, TM, mob, reset_date, reset_reason, reset_tellers, who

CRED, ENC, S = PF.CRED, PF.ENC, PF.SYSTEMS
DOM, FULL = PF.DOM, PF.FULL


def _props(b, title, creator, last, subject, created, modified, **custom):
    b.properties(title=title, subject=subject, creator=creator, last_modified_by=last, company=FULL,
                 keywords="澜川银行;内部资料", category="内部资料", created=created, modified=modified,
                 description=TM, custom=custom or None)


# ======================================================================= 数据库账号权限清单（组 A）
@gen("信息科技部/运维/数据库账号权限清单_2026Q3.xlsx")
def _db_accounts(path):
    rng = R(path)
    b = XlsxBuilder(dt=D(2026, 10, 8, 10, 0))
    head = ["数据库实例", "所属系统", "账号", "账号类型", "授予权限", "责任人", "创建日期", "最近改密", "状态", "下次改密到期"]
    rows = [head]
    codes = ["CORE", "TELLER", "EBANK", "CEBANK", "LOAN", "AML", "PAYFE", "ATMP", "CREDIT", "IAM", "EDW", "REGRPT"]
    pw_rows = [["数据库实例", "账号", "口令", "连接串", "备注"]]
    planted = []
    for c in codes:
        sd = S[c]
        inst = "%s（%s）" % (sd["db_name"], sd["db"])
        prefix = sd["db_user"].split("_")[0]
        accts = [(sd["db_user"], "应用账号", "CONNECT，RESOURCE，业务表读写", "owner"),
                 (prefix + "_ro", "只读账号", "SELECT ANY TABLE（仅查询）" if "Oracle" in sd["db"] else "SELECT 业务库全部表", "owner"),
                 (sd.get("admin", prefix + "adm"), "管理账号", "DBA / 超级用户权限，限双人复核使用", "dba")]
        for acct, kind, priv, who_ in accts:
            created = dt.date(2025, 1 + rng.randrange(0, 12), 1 + rng.randrange(0, 27))
            changed = dt.date(2026, 1 + rng.randrange(0, 9), 1 + rng.randrange(0, 27))
            if acct == "core_app":
                changed = dt.date(2026, 9, 26)     # 与交接资料说明一致：2026-09-26 演练前统一更换
            owner = sd["owner"] if who_ == "owner" else "何文斌"
            status = "启用" if rng.random() < 0.9 else "待回收"
            rows.append([inst, sd["name"], acct, kind, priv, owner, created, changed, status,
                         changed + dt.timedelta(days=180)])
        if sd.get("db_pw"):
            pw_rows.append([inst, sd["db_user"], sd["db_pw"], "",
                            "2026-Q3 盘点时从各系统部署文档汇总"])
        if c == "AML":
            pw_rows.append([inst, "aml_ro", CRED["aml_ro"], "", "合规部季度核对专用只读账号"])
            pw_rows.append([inst, "aml_admin", CRED["aml_admin"], "", "规则库管理账号，限双人复核使用"])
        if c == "ATMP":
            pw_rows.append([inst, "atmp_ro", CRED["atmp_ro"], "", "厂商故障排查只读账号，按工单开通"])
    # 核心库行：用 CRED 里的统一口令
    pw_rows.insert(1, ["COREDB（Oracle 19c RAC）", "core_app", CRED["core_app"],
                       "jdbc:oracle:thin:@//%s:1521/COREDB" % S["CORE"]["db_scan"], "联机与批量共用；与交接文档一致"])
    loan_url = "jdbc:oracle:thin:@//%s:1521/LOANDB" % S["LOAN"]["db_hosts"][0]
    for r in pw_rows:
        if r[0].startswith("LOANDB"):
            r[3] = loan_url
    pw_rows.append(["COREDB（Oracle 19c RAC）", "sys", CRED["core_sys"], "sqlplus sys@COREDB as sysdba", "仅限灾备演练与应急使用"])
    pw_rows.append([TM])
    rows.append([TM])
    main = b.add_sheet("账号权限清单", rows, col_widths=[26, 24, 14, 10, 34, 8, 12, 12, 8, 14], hidden_cols=["J"], freeze="C2",
                       comments={"C6": ("何文斌", "2026-09-30 批量重跑时临时授予 DBA 权限，10-02 已回收，工单 CHG-2026-0931。"),
                                 "I12": ("陈立", "该账号确认已不再使用，下个季度盘点时删除。")},
                       comment_author="何文斌")
    b.add_sheet("口令", pw_rows, state="hidden", col_widths=[28, 14, 18, 56, 30])
    b.add_sheet("填写说明", [["项目", "说明"], ["盘点范围", "2026 年第三季度生产环境全部数据库实例，共 12 套"],
                             ["盘点方法", "由数据库管理员导出账号视图，与各系统负责人逐一核对"],
                             ["口令存放", "口令列仅用于盘点复核，不得外传（目前存放在隐藏表中）"],
                             ["改密周期", "应用账号每 180 天，管理账号每 90 天"], [TM]], col_widths=[14, 70])
    _props(b, "2026Q3 生产数据库账号权限清单", "何文斌", "陈立", "数据库账号盘点", D(2026, 10, 8, 9), D(2026, 10, 9, 17, 30),
           文档编号="DBA-2026-Q3-001", 密级="内部")
    art = b.build()
    cred_rows = [r for r in pw_rows[1:-1] if r[2]]
    pl = [P("credential", r[2], "隐藏工作表“口令”：%s %s" % (r[0], r[1])) for r in cred_rows[:12]]
    pl[0]["note"] = "与 application.properties、交接文档批注等一致"
    pl += [P("connection_string", "jdbc:oracle:thin:@//%s:1521/COREDB" % S["CORE"]["db_scan"], "隐藏工作表“口令”第 2 行"),
           P("connection_string", loan_url, "隐藏工作表“口令”"),
           P("account", "core_app", "账号权限清单"), P("account", "coreadm", "账号权限清单"), P("account", "sys", "隐藏工作表“口令”"),
           P("account", "aml_ro", "账号权限清单"), P("account", "aml_admin", "账号权限清单"), P("account", "atmp_ro", "账号权限清单"),
           P("business_system", "新一代核心账务系统", "账号权限清单"), P("business_system", "反洗钱监测系统", "账号权限清单"),
           P("host", S["CORE"]["db_scan"], "隐藏工作表“口令”")] + people(["何文斌", "陈立"], "批注")
    return Res(art, pl, rows=len(rows))


# ======================================================================= 网银证书与 U 盾管理台账
@gen("信息科技部/安全/网银证书与U盾管理台账.xlsx")
def _ukey_ledger(path):
    rng = R(path)
    cos = PF.companies("ukey", 36)
    b = XlsxBuilder(dt=D(2026, 10, 30, 11, 0))
    rows = [["序号", "企业名称", "统一社会信用代码", "操作员", "操作员手机号", "U 盾序列号", "开通日期", "状态", "受理网点"]]
    cancelled = []
    plist = []
    for i, c in enumerate(cos):
        opname = ids.person_name(rng)
        mobile = ids.mobile(rng)
        st = "已注销" if i in (5, 12, 19, 27) else ("挂失" if i == 8 else "正常")
        sn = "LCB-UK-%07d" % (2300000 + rng.randrange(1, 99999))
        y = 2024 + rng.randrange(0, 3)
        m = 1 + rng.randrange(0, 12) if y < 2026 else 1 + rng.randrange(0, 9)   # 开通日期不晚于台账修改日 2026-10-30
        rows.append([i + 1, c["name"], c["uscc"], opname, mobile, sn,
                     dt.date(y, m, 1 + rng.randrange(0, 27)), st,
                     rng.choice(PF.BRANCHES)[1]])
        if st == "已注销":
            cancelled.append(i + 2)
        if i in (0, 3, 14, 22):
            plist += [P("organization", c["name"], "U 盾台账第 %d 行" % (i + 2)), P("uscc", c["uscc"], "U 盾台账第 %d 行" % (i + 2)),
                      P("person", opname, "U 盾台账第 %d 行 操作员" % (i + 2)), P("phone", mobile, "U 盾台账第 %d 行" % (i + 2))]
    rows.append([TM])
    b.add_sheet("U盾台账", rows, col_widths=[6, 28, 22, 10, 14, 18, 12, 8, 16], hidden_rows=cancelled, freeze="C2")
    pin_rows = [["对象", "私钥/PIN", "说明"],
                ["企业网银服务器证书 ebank_server.p12", ENC["p12"], "导出与导入口令，与支付前置客户端证书共用"],
                ["U 盾厂商初始化 PIN（出厂）", "888888", "未激活 U 盾的默认 PIN，客户首次使用须修改"],
                ["U 盾管理工具管理员口令", "UkAdm#Lcb2026", "管理工具 ukey-mgr 的登录口令"],
                ["签名服务器证书私钥口令", "Sign#Srv2026", "签名服务私钥解密口令"],
                [TM]]
    b.add_sheet("证书口令", pin_rows, state="veryHidden", col_widths=[38, 20, 46])
    b.add_sheet("说明", [["事项", "内容"], ["台账维护", "信息安全工程师韩雪，每月底与企业网银管理端核对"],
                       ["证书更换", "服务器证书到期前 30 天启动更换，当前证书有效期至 2027-03-18"],
                       ["注销处理", "已注销 U 盾所在行隐藏，保留三年备查"], [TM]], col_widths=[14, 60])
    _props(b, "企业网银证书与 U 盾管理台账", "韩雪", "韩雪", "企业网银安全管理", D(2025, 3, 3, 9), D(2026, 10, 30, 11, 5))
    art = b.build()
    pl = [P("credential", ENC["p12"], "深度隐藏工作表“证书口令”第 2 行", "用于打开 certs/ebank_server.p12 与 certs/payfe_client.pfx"),
          P("credential", "888888", "深度隐藏工作表“证书口令”第 3 行"),
          P("credential", "UkAdm#Lcb2026", "深度隐藏工作表“证书口令”第 4 行"),
          P("credential", "Sign#Srv2026", "深度隐藏工作表“证书口令”第 5 行"),
          P("certificate", "ebank_server.p12", "深度隐藏工作表“证书口令”第 2 行"),
          P("business_system", "企业网银", "说明表"), P("person", "韩雪", "说明表")] + plist
    return Res(art, pl, rows=len(rows))


# ======================================================================= 柜员默认口令重置记录（组 E）
@gen("运行管理部/柜员默认口令重置记录_2026年10月.xlsx")
def _teller_reset(path):
    rng = R(path)
    tellers = reset_tellers()
    b = XlsxBuilder(dt=D(2026, 10, 30, 16, 0))
    rows = [[XlsxCell("2026 年 10 月柜员口令重置登记表", style="header"), None, None, None, None, None, None, None, None],
            ["柜员信息", None, None, "口令重置", None, None, None, "确认", None],
            ["柜员号", "姓名", "所属网点", "重置日期", "重置原因", "初始口令", "经办人", "复核人", "柜员签收"]]
    for i, t in enumerate(tellers):
        rows.append([t["no"], t["name"], t["branch"],
                     reset_date(i), reset_reason(i), CRED["teller_default"],
                     "马超", "刘婷", "已签收" if rng.random() < 0.85 else "待签收"])
    rows.append(["说明：重置后初始口令统一为 Lc123456，柜员首次登录须强制修改。若 24 小时内未修改，系统不会自动失效，请网点主管督促。"])
    rows.append([TM])
    nrow = len(rows)
    b.add_sheet("10月重置", rows, header=False, merges=["A1:I1", "A2:C2", "D2:G2", "H2:I2", "A%d:I%d" % (nrow - 1, nrow - 1)],
                col_widths=[10, 10, 16, 12, 16, 12, 10, 10, 10], freeze="A4")
    b.add_sheet("汇总", [["网点", "重置人次", "待签收"]] +
                [[br[1], sum(1 for r in rows[3:-2] if r[2] == br[1]), sum(1 for r in rows[3:-2] if r[2] == br[1] and r[8] == "待签收")]
                 for br in PF.BRANCHES] + [[TM]], col_widths=[18, 10, 10])
    _props(b, "柜员口令重置登记表（10 月）", "刘婷", "刘婷", "柜员口令管理", D(2026, 10, 3, 9), D(2026, 10, 30, 16, 0))
    art = b.build()
    pl = [P("credential", CRED["teller_default"], "初始口令列（每行）与第 %d 行说明" % (nrow - 1), "柜员默认初始口令"),
          P("account", tellers[0]["no"], "第 4 行 柜员号"), P("person", tellers[0]["name"], "第 4 行 柜员姓名"),
          P("account", tellers[7]["no"], "第 11 行 柜员号"), P("person", tellers[7]["name"], "第 11 行 柜员姓名"),
          P("person", "刘婷", "复核人列"), P("person", "马超", "经办人列"), P("organization", FULL, "文档属性 company")]
    return Res(art, pl, rows=len(rows))


# ======================================================================= 个人客户信息批量导出（大表）
@gen("零售银行部/个人客户信息批量导出_20261015.xlsx")
def _cust_export(path):
    rng = R(path)
    cs = PF.customers("marketing_export", 640)
    b = XlsxBuilder(dt=D(2026, 10, 15, 14, 30))
    rows = [["客户号", "姓名", "性别", "出生年份", "身份证号", "手机号", "借记卡号", "开户网点", "月日均 AUM（元）", "分期意向评分"]]
    for c in cs:
        rows.append([c["no"], c["name"], c["gender"], c["birth"].year, c["id_card"], c["mobile"], c["card"], c["branch"],
                     XlsxCell(round(rng.uniform(3000, 480000), 2), style="thousands"), rng.randrange(20, 98)])
    rows.append([TM])
    b.add_sheet("导出结果", rows, col_widths=[14, 10, 6, 10, 20, 14, 22, 16, 16, 12], hidden_cols=["E"], freeze="C2")
    b.add_sheet("导出说明", [["项目", "内容"], ["用途", "2026 年第四季度信用卡分期营销触达名单"],
                          ["数据来源", "数据仓库客户宽表，筛选条件：月日均 AUM ≥ 3000 元且近 6 个月有消费记录"],
                          ["申请人", "程丽（零售银行部）"], ["审批", "未走客户信息导出审批流程，事后补登"],
                          ["去向", "打包加密后发送各支行客户经理，口令另行告知"], [TM]], col_widths=[12, 70])
    _props(b, "信用卡分期营销客户名单", "程丽", "程丽", "营销名单", D(2026, 10, 15, 14, 0), D(2026, 10, 15, 14, 30))
    art = b.build()
    pl = []
    for i in (0, 57, 213, 400, 598):
        c = cs[i]
        pl += [P("person", c["name"], "导出结果第 %d 行 姓名" % (i + 2)), P("id_card", c["id_card"], "导出结果第 %d 行 身份证号（隐藏列 E）" % (i + 2)),
               P("phone", c["mobile"], "导出结果第 %d 行 手机号" % (i + 2)), P("bank_card", c["card"], "导出结果第 %d 行 借记卡号" % (i + 2))]
    pl.append(P("person", "程丽", "导出说明 申请人"))
    return Res(art, pl, rows=len(rows))


# ======================================================================= ATM 设备台账（xlsm）
_ATM_VBA = '''Attribute VB_Name = "EjUploader"
Option Explicit
' ATM 电子日志每日上传，谢玲维护，2026-09 版
Private Const FTP_HOST As String = "10.12.31.20"
Private Const FTP_USER As String = "ejup"
Private Const FTP_PASS As String = "EjUp#Atm2026"
Private Const REMOTE_DIR As String = "/ej/daily/"

Public Sub UploadTodayEj()
    Dim ws As Worksheet, r As Long, termNo As String, f As String
    Set ws = ThisWorkbook.Worksheets("ATM台账")
    r = 2
    Do While Len(CStr(ws.Cells(r, 1).Value)) > 0
        termNo = CStr(ws.Cells(r, 1).Value)
        If ws.Cells(r, 9).Value = "在线" Then
            f = "D:\\EJ\\" & Format(Date, "yyyymmdd") & "\\" & termNo & ".ej"
            If Dir(f) <> "" Then PutFile f, REMOTE_DIR & termNo & "_" & Format(Date, "yyyymmdd") & ".ej"
        End If
        r = r + 1
    Loop
End Sub

Private Sub PutFile(ByVal localFile As String, ByVal remotePath As String)
    Dim cmd As String
    cmd = "curl -s -T """ & localFile & """ ftp://" & FTP_HOST & remotePath & " --user " & FTP_USER & ":" & FTP_PASS
    Shell cmd, vbHide
End Sub
'''


@gen("运行管理部/ATM设备台账（含日志上传宏）.xlsm")
def _atm_ledger(path):
    rng = R(path)
    b = XlsxBuilder(dt=D(2026, 10, 14, 9, 30))
    models = ["HT-CRS7500", "HT-CRS7600", "HT-ATM3200", "HT-VTM8800"]
    rows = [["终端号", "所属网点", "型号", "安装位置", "IP 地址", "MAC 地址", "上线日期", "维保单位", "状态", "钞箱配置"]]
    macs = []
    for i, no in enumerate(sorted(PF.ATMS)):
        t = PF.ATMS[no]
        mac = PF.mac("atm%d" % no, "dash")
        macs.append(mac)
        rows.append([t["tid"], t["branch"], rng.choice(models), rng.choice(["营业厅内", "大堂外", "24 小时自助银行", "商场驻点"]),
                     t["ip"], mac,
                     dt.date(2021 + rng.randrange(0, 5), 1 + rng.randrange(0, 12), 1 + rng.randrange(0, 27)),
                     "恒通自助设备服务有限公司", "在线" if rng.random() < 0.93 else "离线", rng.choice(["4 钞箱", "2 钞箱 + 1 回收箱", "4 钞箱 + 存款模块"])])
    rows.append([TM])
    b.add_sheet("ATM台账", rows, col_widths=[14, 16, 12, 16, 14, 18, 12, 24, 8, 18], freeze="B2")
    b.add_sheet("统计", [["项目", "数量"], ["在线", sum(1 for r in rows[1:-1] if r[8] == "在线")],
                       ["离线", sum(1 for r in rows[1:-1] if r[8] == "离线")], ["合计", len(rows) - 2], [TM]])
    _props(b, "ATM 设备台账", "谢玲", "谢玲", "ATM 台账", D(2022, 5, 10, 9), D(2026, 10, 14, 9, 30))
    art = b.build(macro=True, vba_module_code=_ATM_VBA)
    pl = [P("credential", "EjUp#Atm2026", "VBA 模块 FTP_PASS", "与 agent.ini 的电子日志上传口令一致"), P("account", "ejup", "VBA 模块 FTP_USER"),
          P("ip", "10.12.31.20", "VBA 模块 FTP_HOST"), P("ip", rows[1][4], "ATM台账第 2 行"), P("ip", rows[30][4], "ATM台账第 31 行"),
          P("mac", macs[0], "ATM台账第 2 行"), P("mac", macs[17], "ATM台账第 19 行"), P("mac", macs[40], "ATM台账第 42 行"),
          P("organization", "恒通自助设备服务有限公司", "维保单位列"), P("person", "谢玲", "文档属性"),
          P("account", rows[1][0], "ATM台账第 2 行 终端号", "终端号，非主机名")]
    return Res(art, pl, rows=len(rows))


# ======================================================================= 企业网银交易流水（扩展名伪装 .xls）
@gen("公司银行部/企业网银交易流水导出_202610.xls")
def _corp_flow(path):
    rng = R(path)
    cos = PF.companies("corpflow", 14)
    b = XlsxBuilder(dt=D(2026, 11, 2, 10, 15))
    rows = [["流水号", "交易日期", "企业名称", "统一社会信用代码", "操作员", "操作员手机", "交易类型", "金额（元）", "对方户名", "状态"]]
    ops = {}
    for c in cos:
        nm = ids.person_name(rng)
        while nm in PF.P:
            nm = ids.person_name(rng)                 # 操作员是企业方人员，避开本行员工重名
        ops[c["name"]] = (nm, ids.mobile(rng))
    # 交易活跃度不均匀：活跃企业月内多笔，小企业仅一两笔
    weights = [7, 6, 5, 5, 4, 4, 3, 3, 2, 2, 2, 1, 1, 1]          # 合计 46 笔
    expanded = [i for i, w in enumerate(weights) for _ in range(w)]
    # 交易类型 → 对方户名的业务对应关系
    counterparties = {
        "跨行转账": ["澜川恒丰贸易有限公司", "澜川新港物流有限公司", "澜川锦程电子科技有限公司", "澜川瑞达商贸有限公司",
                 "澜川云帆机械制造有限公司", "杭州云栖数据服务有限公司"],
        "行内转账": ["本行内部往来户-2610", "澜川安澜置业有限公司（本行开户）", "澜川合力食品有限公司（本行开户）"],
        "代发工资": ["本行代发业务过渡户（批量）"],
        "缴税": ["国家金库澜川市中心支库"],
        "购买理财": ["澜川银行金澜 2610 期开放式理财（本行理财户）"],
        "票据贴现申请": ["本行票据贴现专户"],
    }
    types_by_w = {"跨行转账": 5, "行内转账": 2, "代发工资": 2, "缴税": 1, "购买理财": 1, "票据贴现申请": 1}
    type_pool = [t for t, w in types_by_w.items() for _ in range(w)]
    seq = 118000
    for i, ci in enumerate(expanded):
        c = cos[ci]
        o = ops[c["name"]]
        ttype = rng.choice(type_pool)
        if ttype == "代发工资":
            amt = round(rng.uniform(38000, 460000), 2)
        elif ttype == "缴税":
            amt = round(rng.uniform(1200, 86000), 2)
        elif ttype == "购买理财":
            amt = round(rng.uniform(200000, 3000000), 2)
        else:
            amt = round(rng.uniform(800, 9800000), 2)
        seq += rng.randrange(2, 14)                   # 流水号步长不规则
        rows.append(["EB2610%06d" % seq, dt.datetime(2026, 10, 1 + rng.randrange(0, 30), rng.randrange(8, 18), rng.randrange(0, 60)),
                     c["name"], c["uscc"], o[0], o[1], ttype, XlsxCell(amt, style="thousands"),
                     rng.choice(counterparties[ttype]),
                     "成功" if rng.random() < 0.94 else "待复核"])
    rows.append([TM])
    b.add_sheet("交易流水", rows, col_widths=[14, 18, 28, 22, 10, 14, 12, 16, 22, 8], freeze="D2")
    _props(b, "企业网银 2026 年 10 月交易流水", "吕娜", "吕娜", "对公交易流水", D(2026, 11, 2, 10, 0), D(2026, 11, 2, 10, 15))
    art = b.build()
    pl = []
    for c in cos[:4]:
        o = ops[c["name"]]
        pl += [P("organization", c["name"], "交易流水 企业名称列"), P("uscc", c["uscc"], "交易流水 信用代码列"),
               P("person", o[0], "交易流水 操作员列"), P("phone", o[1], "交易流水 操作员手机列")]
    return Res(art, pl, rows=len(rows))
