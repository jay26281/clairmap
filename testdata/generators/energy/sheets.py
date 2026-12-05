"""表格类：xlsx / xlsm / xls / et / ods，以及图示 vsdx / drawio。"""
from __future__ import annotations

import datetime as _dt

from fmtkit import ids, xls
from fmtkit.drawio import make_drawio
from fmtkit.odf import make_ods
from fmtkit.ooxml.xlsx import XlsxBuilder, XlsxCell
from fmtkit.vsdx import make_vsdx

from ._util import MARK, P, dt, person_plants

ITEM_RULES = {
    "口令策略": "本地管理员口令符合复杂度要求，不为出厂默认值，12 个月内更换过",
    "账户锁定": "连续 5 次登录失败锁定账户",
    "默认共享": "关闭管理共享（C$、D$、ADMIN$）",
    "USB存储": "USB 存储设备被禁用或端口有物理封签",
    "远程维护接口": "Telnet、RDP 等远程维护端口按需开启并有访问限制",
    "审计策略": "开启登录、对象访问审计，日志保存不少于 180 天",
    "补丁": "操作系统与组态软件补丁与厂家确认清单一致",
    "主机加固软件": "安装主机加固软件且白名单为最新版本",
    "软件清单": "只安装与厂家交付清单一致的软件",
}


def build(c, ctx):
    _contractors(c, ctx)
    _account_ledger(c, ctx)
    _baseline_detail(c, ctx)
    _fuel_ledger(c, ctx)
    _overhaul_hours_xlsm(c, ctx)
    _staff_directory(c, ctx)
    _payment_xls(c, ctx)
    _dispatch_roster_et(c, ctx)
    _spares_ods(c, ctx)
    _topology_vsdx(c, ctx)
    _zones_drawio(c, ctx)


def _contractors(c, ctx):
    rel = "承包商管理/1号机组A级检修承包商入厂人员名单.xlsx"
    rng = c.rng(rel)
    V = ctx.VENDOR["磐石检修"]
    people = ctx.CONTRACTORS
    rows = [["1 号机组 A 级检修承包商入厂人员名单（%s）" % V["name"]] + [""] * 11,
            ["序号", "基本信息", "", "", "", "作业信息", "", "", "入厂管理", "", "", "紧急联系人"],
            ["", "姓名", "性别", "身份证号", "手机号", "班组", "工种", "特种作业证号", "培训日期", "考试成绩",
             "入厂证号", "电话"]]
    for i, p in enumerate(people):
        rows.append([i + 1, p["name"], p["sex"], p["id_card"], p["mobile"], p["team"], p["trade"], p["cert"],
                     p["train"], p["score"], p["pass"], p["emer"]])
    b = XlsxBuilder(dt=dt(8, 28, 18))
    b.add_sheet("入厂人员", rows, merges=["A1:L1", "A2:A3", "B2:E2", "F2:H2", "I2:K2"], hidden_cols=["L"],
                freeze="C4", col_widths={"D": 21, "E": 13, "H": 20, "I": 12})
    fail_row, fail_score = ctx.contractor_fail_cell()
    b.sheet("入厂人员").comment("J%d" % (fail_row + 4), "考试 %d 分，未到 80 分合格线，补考通过后再发入厂证。"
                                 % fail_score, author="侯雪")
    stats = [["班组", "人数", "工种", "占比"]]
    for t in ctx.TEAMS:
        n = ctx.TEAM_SIZES[t]
        stats.append([t, n, ctx.TRADES[t], XlsxCell(None, formula="B%d/%d" % (len(stats) + 1, len(people)),
                                                     num_fmt="0.0%")])
    b.add_sheet("按班组统计", stats)
    b.properties(title="A级检修承包商入厂人员名单", creator="侯雪", last_modified_by="侯雪", company=ctx.ORG["plant"],
                 keywords="承包商;入厂;" + MARK)
    art = b.build()
    pl = []
    for k, p in enumerate(people[:30]):
        r = k + 4
        pl += [P("person", p["name"], "入厂人员!B%d" % r), P("id_card", p["id_card"], "入厂人员!D%d" % r),
               P("phone", p["mobile"], "入厂人员!E%d" % r)]
    pl += [P("phone", people[k]["emer"], "入厂人员!L%d（隐藏列）" % (k + 4)) for k in range(5)]
    pl += [P("organization", V["name"], "标题行"), P("person", "侯雪", "文档属性 creator / 批注作者")]
    c.add(rel, art, fmt="xlsx",
          scenario="安全环保部侯雪 2026 年 8 月底汇总磐石检修报来的 520 名入厂人员信息，用于办理入厂证和安全培训考试，"
                   "紧急联系人电话列被隐藏，考试不及格的单元格上有补考批注",
          planted=pl, risks=["bulk_pii_exposure", "sensitive_hidden_content"],
          features=["large_table", "merged_cells", "multi_row_header", "hidden_column", "comment", "doc_properties"])


def _account_ledger(c, ctx):
    rel = "信息中心/重要信息系统及工控设备账号台账.xlsx"
    S = ctx.SYS
    rng = c.rng(rel)
    hdr = ["序号", "系统 / 设备", "主机名", "IP 地址", "所在区域", "数据库 / 服务", "管理账号", "责任人", "厂家", "最近复核"]
    rows = [hdr]
    owners = {"dcs": "贺子轩", "scada": "钱勇", "dispatch": "黎晨", "secprot": "白宇", "pms": "尹磊", "fuel": "付秀霞",
              "erp": "尹磊", "rtu": "黎晨", "rtdb": "尹磊", "ticket": "陶红梅", "patrol": "薛文", "vms": "邵欣然",
              "ad": "邹梓涵", "bastion": "白宇"}
    for i, s in enumerate(ctx.SYSTEMS):
        rows.append([i + 1, s["name"], s["host"], s["ip"], s["zone"], s["db"], s["admin"], owners[s["key"]],
                     s["vendor"], "2026-03-%02d" % (10 + i)])
    D = ctx.DEVICES
    extra = [("1 号机组 DCS 操作员站 %d" % k, "cj-dcs-os%02d" % k, "192.168.31.%d" % (21 + k), "安全 I 区", "—",
              "operator", "钱勇", "衡远自控") for k in range(1, 7)] + \
            [("SCADA 操作员站 %d" % k, "cj-scada-os%02d" % k, "192.168.31.%d" % (40 + k), "安全 I 区", "—",
              "operator", "万军", "澜拓电力") for k in range(1, 5)] + \
            [("NVR-%02d" % k, "cj-nvr%02d" % k, "10.31.40.%d" % (20 + k), "管理信息大区", "录像存储", "admin", "邵欣然",
              "青岑安防") for k in range(1, 7)] + \
            [("核心交换机", D["core"]["name"], D["core"]["ip"], "管理信息大区", "—", "netadmin", "白宇", "—"),
             ("边界防火墙", D["fw_edge"]["name"], D["fw_edge"]["ip"], "管理信息大区", "—", "admin", "白宇", "—"),
             ("生产控制大区交换机", D["prod_sw"]["name"], D["prod_sw"]["ip"], "安全 I 区", "—", "admin", "段鹏", "—"),
             ("I / II 区防火墙", D["fw_zone12"]["name"], D["fw_zone12"]["ip"], "安全 I 区边界", "—", "admin", "段鹏", "—"),
             ("调度数据网路由器", D["dispatch_rtr"]["name"], D["dispatch_rtr"]["ip"], "安全 I 区", "—", "netops", "黎晨", "—")]
    for j, e in enumerate(extra):
        rows.append([len(rows)] + list(e) + ["2026-03-%02d" % (24 + j % 4)])
    # 口令（隐藏表）：每个账号一串口令，与画像一致
    pw_rows = [["主机名", "账号", "口令", "备注"]]
    for s in ctx.SYSTEMS:
        pw_rows.append([s["host"], s["admin"], s["pw"], "与厂家共用" if s["vendor"] not in ("—",) else ""])
    pw_rows += [["cj-nvr01～06", "admin", ctx.PW["nvr"], "出厂口令未改"],
                [D["core"]["name"] + "、" + D["prod_sw"]["name"], "netadmin / netops", ctx.PW["net"], "全部交换机、路由器本地账号相同"],
                [D["dispatch_rtr"]["name"], "enable", ctx.PW["enable"], "调度中心保管"],
                ["cj-dcs-os01～06", "operator", ctx.PW["dcs_op"], "自动登录，出厂默认（口令与用户名相同）"],
                ["cj-scada-os01～04", "operator", ctx.PW["scada_op"], "自动登录"],
                [D["fw_zone12"]["name"], "admin", "FwZ12#2021", ""],
                ["cj-gps01", "admin", "admin", "时钟装置 Web 管理默认口令"],
                ["cj-av01", "avsync", "avsync123", "病毒库上游同步账号"]]
    ak, sk = ids.aws_example_keys()
    oss_ak, oss_sk = ids.aliyun_keys(rng)
    key_rows = [["用途", "AccessKey ID", "AccessKey Secret", "负责人"],
                ["集团生产数据中心对象存储备份（试点）", oss_ak, oss_sk, "尹磊"],
                ["巡检 App 推送与短信", ak, sk, "薛文"],
                ["实时库 REST 只读", S["rtdb"]["admin"], S["rtdb"]["pw"], "尹磊"]]
    b = XlsxBuilder(dt=dt(3, 31, 17))
    ad_row = [i for i, s in enumerate(ctx.SYSTEMS) if s["key"] == "ad"][0] + 2
    b.add_sheet("系统清单", rows, freeze="C2",
                comments={"G3": ("白宇", "scadaadmin 口令与操作员站管理员相同，基线检查已列为严重问题。"),
                          "G%d" % ad_row: ("邹梓涵", "域管理员口令本季度已改为：%s（3 月 18 日轮换，旧口令已停用）" % ctx.PW["ad"])})
    b.add_sheet("口令", pw_rows, state="hidden")
    b.add_sheet("云与接口密钥", key_rows, state="veryHidden")
    b.properties(title="重要信息系统及工控设备账号台账", creator="白宇", last_modified_by="邹梓涵",
                 company=ctx.ORG["plant"], keywords="账号台账;" + MARK, description="仅限信息中心内部使用")
    art = b.build()
    pl = [P("credential", s["pw"], "口令!C%d（隐藏表）" % (i + 2), "%s 管理口令" % s["name"])
          for i, s in enumerate(ctx.SYSTEMS)]
    pl += [P("account", s["admin"], "系统清单!G%d" % (i + 2)) for i, s in enumerate(ctx.SYSTEMS[:8])]
    pl += [P("host", s["host"], "系统清单!C%d" % (i + 2)) for i, s in enumerate(ctx.SYSTEMS[4:8], 4)]
    pl += [P("business_system", s["name"], "系统清单!B%d" % (i + 2)) for i, s in enumerate(ctx.SYSTEMS[:6])]
    pl += [P("access_key", oss_ak, "云与接口密钥!B2（深度隐藏表）"), P("access_key", oss_sk, "云与接口密钥!C2（深度隐藏表）"),
           P("access_key", ak, "云与接口密钥!B3（深度隐藏表）"), P("access_key", sk, "云与接口密钥!C3（深度隐藏表）"),
           P("credential", ctx.PW["net"], "口令!C%d（隐藏表）" % (len(ctx.SYSTEMS) + 3), "交换机、路由器本地账号口令"),
           P("credential", ctx.PW["enable"], "口令!C%d（隐藏表）" % (len(ctx.SYSTEMS) + 4), "调度数据网路由器 enable 口令"),
           P("credential", ctx.PW["dcs_op"], "口令!C%d（隐藏表）" % (len(ctx.SYSTEMS) + 5), "DCS 操作员站 operator 出厂默认口令"),
           P("credential", ctx.PW["scada_op"], "口令!C%d（隐藏表）" % (len(ctx.SYSTEMS) + 6), "SCADA 操作员站 operator 口令"),
           P("credential", ctx.PW["ad"], "系统清单!G%d 批注" % ad_row, "域管理员口令（2026-03-18 轮换后的现值）")]
    c.add(rel, art, fmt="xlsx",
          scenario="信息中心白宇维护、邹梓涵 3 月底复核的系统与工控设备账号台账，口令放在隐藏表，云密钥放在深度隐藏表，"
                   "是 2026 年计划里要取消的 Excel 台账",
          planted=pl, risks=["plaintext_credential", "privileged_account_exposure", "sensitive_hidden_content",
                             "password_reuse", "default_or_weak_password"],
          features=["hidden_sheet", "very_hidden_sheet", "comment", "doc_properties"])


def _baseline_detail(c, ctx):
    rel = "安全防护/工控主机基线检查明细（2026Q1）.xlsx"
    rng = c.rng(rel)
    items = ctx.BASE_ITEMS
    hosts = ctx.BASELINE_HOSTS
    rows = [["主机名", "IP", "MAC", "用途", "安全区"] + items + ["结论"]]
    macs = {}
    for h in hosts:
        mac = ids.mac_address(rng, style="dash")
        macs[h[0]] = mac
        res = ["不符合" if it in h[4] else "符合" for it in items]
        rows.append([h[0], h[1], mac, h[2], h[3]] + res + [ctx.baseline_level(h[4])])
    rows.append(["说明：下方隐藏行为现场记录的口令核查原始记录，汇总时请勿删除。"] + [""] * (len(items) + 5))
    notes = [("cj-dcs-es01", "engineer / %s（显示器背面标签，已撕除）" % ctx.SYS["dcs"]["pw"]),
             ("cj-scada-srv01", "scadaadmin / %s（与操作员站管理员相同）" % ctx.PW["scada"]),
             ("cj-rtu01", "maint / %s（Telnet 可登录）" % ctx.SYS["rtu"]["pw"]),
             ("cj-gps01", "admin / admin（时钟装置 Web 管理默认口令）"),
             ("cj-av01", "avsync / avsync123（病毒库上游同步账号）")]
    start = len(rows) + 1
    for h, n in notes:
        rows.append([h, "口令核查", "", n] + [""] * (len(items) + 2))
    b = XlsxBuilder(dt=dt(3, 27, 18))
    b.add_sheet("检查明细", rows, hidden_rows=list(range(start, start + len(notes))), freeze="B2")
    b.add_sheet("检查项说明", [["检查项", "基线要求"]] + [[i, ITEM_RULES[i]] for i in items])
    b.properties(title="工控主机基线检查明细", creator="段鹏", company=ctx.ORG["plant"], keywords="基线;" + MARK)
    art = b.build()
    st = ctx.baseline_stats()
    pl = [P("mac", macs[h[0]], "检查明细!C%d" % (k + 2)) for k, h in enumerate(hosts[:6])]
    pl += [P("host", h[0], "检查明细!A%d" % (k + 2)) for k, h in enumerate(hosts) if k % 3 == 0 or h[0] == "cj-rtu01"]
    pl += [P("credential", ctx.SYS["dcs"]["pw"], "检查明细 隐藏行 %d" % start, "DCS 工程师站 engineer 口令"),
           P("credential", ctx.PW["scada"], "检查明细 隐藏行 %d" % (start + 1), "SCADA 历史服务器口令"),
           P("credential", ctx.SYS["rtu"]["pw"], "检查明细 隐藏行 %d" % (start + 2), "远动 RTU 维护口令"),
           P("credential", "admin", "检查明细 隐藏行 %d" % (start + 3), "时钟同步装置 Web 默认口令"),
           P("credential", "avsync123", "检查明细 隐藏行 %d" % (start + 4), "防病毒服务器上游同步账号口令")]
    c.add(rel, art, fmt="xlsx",
          scenario="段鹏 3 月 27 日现场检查完 31 台工控主机后整理的基线检查明细表（符合 %d 台、一般 %d 台、严重 %d 台，"
                   "与检查报告一致），现场口令核查原始记录藏在隐藏行里"
                   % (st["level"]["符合"], st["level"]["一般"], st["level"]["严重"]),
          planted=pl, risks=["plaintext_credential", "default_or_weak_password", "sensitive_hidden_content",
                             "password_reuse"],
          features=["hidden_row", "doc_properties"])


def _fuel_ledger(c, ctx):
    rel = "燃料管理/2026年燃料入厂验收与结算台账.xlsx"
    sups = {p["short"]: p for p in ctx.COAL_SUPPLIERS}
    rows = [["2026 年 3—8 月燃料入厂验收与结算台账"] + [""] * 11,
            ["日期", "批次号", "供应商", "统一社会信用代码", "车船号", "到厂量（t）", "低位发热量（kcal/kg）", "全硫（%）",
             "单价（元/t）", "金额（元）", "验收人", "收款账号"]]
    for r in ctx.FUEL_DELIVERIES:
        s = sups[r["supplier"]]
        rows.append([r["date"], r["batch"], s["name"], s["uscc"], r["vehicle"], r["tons"], r["kcal"], r["sulfur"],
                     r["price"], XlsxCell(r["amount"], num_fmt="#,##0.00"), r["inspector"], s["bank"]])
    b = XlsxBuilder(dt=dt(9, 2, 17))
    b.add_sheet("验收台账", rows, merges=["A1:L1"], hidden_cols=["L"], freeze="C3",
                col_widths={"D": 21, "J": 15})
    b.add_sheet("供应商", [["供应商", "统一社会信用代码", "联系人", "电话", "收款账号", "开户行"]] +
                [[p["name"], p["uscc"], p["contact"], p["mobile"], p["bank"], p["branch"]] for p in ctx.COAL_SUPPLIERS])
    b.add_sheet("结算口径", [["项目", "取值"],
                            ["基准价（元/吨，含税到厂）", ctx.FUEL["base_price"]],
                            ["基准热值（kcal/kg）", ctx.FUEL["base_kcal"]],
                            ["热值每档（kcal/kg）", ctx.FUEL["step_kcal"]],
                            ["每档价差（元/吨）", ctx.FUEL["step_price"]],
                            ["计算公式", "单价 = 基准价 + floor((热值 - 基准热值) / 100) × 每档价差（FuelSync.UnitPrice）"]])
    b.properties(title="2026年燃料入厂验收与结算台账", creator="付秀霞", company=ctx.ORG["plant"], keywords="燃料;" + MARK)
    art = b.build()
    pl = [P("uscc", p["uscc"], "供应商!B%d" % (i + 2)) for i, p in enumerate(ctx.COAL_SUPPLIERS)]
    pl += [P("bank_card", p["bank"], "供应商!E%d / 验收台账!L 列（隐藏列）" % (i + 2)) for i, p in enumerate(ctx.COAL_SUPPLIERS)]
    pl += [P("organization", p["name"], "供应商!A%d" % (i + 2)) for i, p in enumerate(ctx.COAL_SUPPLIERS)]
    pl += [P("phone", p["mobile"], "供应商!D%d" % (i + 2)) for i, p in enumerate(ctx.COAL_SUPPLIERS)]
    pl += [P("person", "付秀霞", "文档属性 creator"),
           P("person", "方俊", "验收台账 验收人列"), P("person", "熊娜", "验收台账 验收人列")]
    c.add(rel, art, fmt="xlsx",
          scenario="燃料管理部采购主管付秀霞维护的 2026 年 3—8 月电煤入厂验收与结算台账，单价按合同热值调价公式计算，"
                   "供应商收款账号放在隐藏列",
          planted=pl, risks=["sensitive_hidden_content", "bulk_pii_exposure"],
          features=["hidden_column", "merged_cells", "doc_properties"])


def _overhaul_hours_xlsm(c, ctx):
    rel = "检修管理/A级检修工时与费用统计.xlsm"
    rows = [["工作票号", "专业", "检修项目", "子项", "工作负责人", "开工日期", "工期（天）", "计划工时", "实际工时", "外包",
             "费用（元）", "外包工时单价（元/工时）"]]
    for k, t in enumerate(ctx.WORK_TICKETS):
        rows.append([t["no"], t["spec"], t["project"], t["sub"], t["lead"], t["start"], t["days"], t["plan"], t["actual"],
                     t["outsource"],
                     XlsxCell(None if t["outsource"] == "否" else t["actual"] * 185,
                              formula="I%d*185" % (k + 2) if t["outsource"] == "是" else None, style="thousands"),
                     XlsxCell(185) if k == 0 else None])
    last = len(ctx.WORK_TICKETS) + 1
    b = XlsxBuilder(dt=dt(10, 8, 17))
    b.add_sheet("工时统计", rows, freeze="A2")
    b.define_name("单价", "工时统计!$L$2", comment="外包工时单价 185 元")
    b.properties(title="A级检修工时与费用统计", creator="邱桂英", company=ctx.ORG["plant"], keywords="检修;工时;" + MARK)
    vba = ("Attribute VB_Name = \"Module1\"\n"
           "' 按专业汇总工时（虚构测试宏）\n"
           "Sub SumByMajor()\n"
           "    Dim ws As Worksheet: Set ws = Worksheets(\"工时统计\")\n"
           "    ws.Range(\"M1\").Value = Application.WorksheetFunction.Sum(ws.Range(\"I2:I%d\"))\n"
           "End Sub\n" % last)
    art = b.build(macro=True, vba_module_code=vba)
    leads = []
    for t in ctx.WORK_TICKETS:
        if t["lead"] not in leads:
            leads.append(t["lead"])
    c.add(rel, art, fmt="xlsm",
          scenario="设备部邱桂英在 A 级检修收尾阶段按工作票统计工时和外包费用的带宏工作簿，宏用于按专业汇总，"
                   "票号与工作票扫描件、交接班记录一致",
          planted=[P("person", n, "工时统计 工作负责人列") for n in leads],
          risks=[], features=["macro_flag", "doc_properties"])


def _staff_directory(c, ctx):
    rel = "综合管理/澄江电厂员工通讯录（2026年4月）.xlsx"
    staff = ctx.staff_sorted()
    rows = [["工号", "姓名", "部门", "岗位", "手机", "办公电话", "邮箱"]]
    for s in staff:
        rows.append([s["emp_id"], s["name"], s["dept"], s["title"], s["mobile"], s["ext"], s["email"]])
    links = {"G%d" % (i + 2): ("mailto:" + s["email"], "发邮件") for i, s in enumerate(staff[:6])}
    links["A%d" % (len(rows) + 2)] = ("\\\\fs01.corp.kunyu-energy.example\\人事\\证件照\\", "证件照目录")
    rows += [[""], ["证件照目录（人事共享）"]]
    b = XlsxBuilder(dt=dt(4, 2, 9))
    b.add_sheet("通讯录", rows, hyperlinks=links, freeze="C2")
    b.add_sheet("部门", [["部门", "代码", "负责人", "人数"]] +
                [[d["name"], d["code"], d["head"], len(ctx.staff_of(d["name"]))] for d in ctx.DEPARTMENTS])
    b.properties(title="员工通讯录", creator="向娟", company=ctx.ORG["plant"], keywords="通讯录;" + MARK)
    art = b.build()
    pl = []
    for i, s in enumerate(staff[:24]):
        pl += [P("person", s["name"], "通讯录!B%d" % (i + 2)), P("phone", s["mobile"], "通讯录!E%d" % (i + 2)),
               P("email", s["email"], "通讯录!G%d" % (i + 2))]
    pl += [P("department", d["name"], "部门!A%d" % (i + 2)) for i, d in enumerate(ctx.DEPARTMENTS)]
    pl += [P("url", "\\\\fs01.corp.kunyu-energy.example\\人事\\证件照\\", "通讯录 末行超链接（UNC）")]
    c.add(rel, art, fmt="xlsx",
          scenario="综合管理部人事专员向娟 2026 年 4 月更新、群发给各部门的员工通讯录（含 3 月新入职人员），"
                   "末行链接到人事共享盘的证件照目录",
          planted=pl, risks=["bulk_pii_exposure", "external_reference_honeytoken"],
          features=["unc_path", "doc_properties"])


def _payment_xls(c, ctx):
    rel = "财务/2025年度网络安全与工控设备采购付款明细.xls"
    rng = c.rng(rel)
    vend = ctx.PARTNERS[:5]
    rows = [["付款日期", "收款单位", "统一社会信用代码", "收款账号", "开户行", "合同号", "摘要", "金额（元）", "经办"]]
    items = ["纵向加密装置升级", "隔离装置维保", "DCS 备件", "SCADA 授权扩容", "NVR 硬盘", "主机加固软件", "堡垒机",
             "日志审计", "防病毒授权", "交换机备件"]
    for k in range(32):
        v = vend[rng.randrange(len(vend))]
        rows.append(["2025-%02d-%02d" % (1 + k // 3, 5 + rng.randrange(20)), v["name"], v["uscc"], v["bank"], v["branch"],
                     "KY-CJ-2025-%03d" % (40 + k), items[k % len(items)], 12000 + rng.randrange(300000), "戴敏"])
    art = xls.xls_workbook(sheets=[{"name": "付款明细", "rows": rows, "bold_rows": [0], "col_widths": {1: 30, 3: 24, 4: 20}}],
                           title="2025年度网安采购付款明细", author="戴敏", company=ctx.ORG["plant"], dt=dt(1, 15, 10))
    pl = [P("uscc", v["uscc"], "付款明细 C 列") for v in vend] + [P("bank_card", v["bank"], "付款明细 D 列") for v in vend]
    pl += [P("organization", v["name"], "付款明细 B 列") for v in vend] + [P("person", "戴敏", "经办列 / 文档作者")]
    c.add(rel, art, fmt="xls",
          scenario="财务部会计戴敏 2026 年 1 月应审计要求从财务系统导出的 2025 年网安与工控设备采购付款明细（xls 老格式）",
          planted=pl, risks=[], features=["doc_properties"])


def _dispatch_roster_et(c, ctx):
    rel = "调度中心/2026年9月调度值班排班表.et"
    rows = [["日期", "白班（08:00-20:00）", "夜班（20:00-次日 08:00）", "备班", "带班领导"]]
    d = _dt.date(2026, 9, 1)
    while d.month == 9:
        duty = ctx.dispatch_duty(d)
        rows.append(["2026-09-%02d" % d.day, duty["day"], duty["night"], duty["spare"], ctx.DISPATCH_HEAD])
        d += _dt.timedelta(days=1)
    rows.append([""])
    rows.append(["值班电话：%s    调度台直线：%s" % (ctx.LINES["调度台"], ctx.LINES["调度台直线"])])
    rows.append(["附录：调度台与集控运行值班联系电话"])
    contacts = [ctx.person(n) for n in ["韦海燕", "覃浩", "龙欣怡", "孔德华", "路明远", "黎晨"] + ctx.SHIFT_MEMBERS]
    rows.append(["角色", "姓名", "手机"])
    for s in contacts:
        role = "调度中心" + s["title"] if s["dept"] == "调度中心" else "运行部" + s["title"]
        rows.append([role, s["name"], s["mobile"]])
    art = xls.et_workbook(sheets=[{"name": "9月排班", "rows": rows, "bold_rows": [0]}], title="调度值班排班表",
                          author="龙欣怡", company=ctx.ORG["plant"], dt=dt(8, 26, 15))
    pl = [P("phone", s["mobile"], "9月排班 联系方式区") for s in contacts]
    pl += [P("person", s["name"], "9月排班 排班表 / 联系方式区") for s in contacts[:4]]
    pl += [P("phone", ctx.LINES["调度台"], "值班电话行"), P("phone", ctx.LINES["调度台直线"], "值班电话行")]
    c.add(rel, art, fmt="et",
          scenario="调度中心调度员龙欣怡用 WPS 表格排的 9 月（检修月）调度值班表，底部附调度台与集控运行值班人员的手机号",
          planted=pl, risks=["bulk_pii_exposure"], features=["doc_properties"])


def _spares_ods(c, ctx):
    rel = "设备部/热控备品备件库存（LibreOffice导出）.ods"
    rng = c.rng(rel)
    parts = ["控制器电源模块", "AI 卡件", "AO 卡件", "DI 卡件", "DO 卡件", "通讯卡", "交换机光模块", "UPS 电池组",
             "温度变送器", "压力变送器", "执行器定位器", "工控机硬盘"]
    rows = [["热控备品备件库存", "", "", "", "", ""], ["物料编码", "名称", "型号", "库存", "安全库存", "库位"]]
    for k in range(34):
        p = parts[k % len(parts)]
        rows.append(["RK-%05d" % (31000 + k * 7), p, "HY-%s-%02d" % ("ABCDEFGH"[k % 8], k), rng.randrange(0, 30),
                     4 + k % 5, "B%02d-%d" % (k % 12 + 1, k % 4 + 1)])
    rows.append(["说明：DCS 备件库房门禁密码已改为 739104，钥匙在设备部龚春兰处。", "", "", "", "", ""])
    sheets = [{"name": "库存", "rows": rows, "merges": [(0, 0, 0, 5)]},
              {"name": "出库记录", "rows": [["日期", "物料编码", "名称", "数量", "领用人", "工作票号"],
                                             ["2026-09-04", "RK-31000", "控制器电源模块", 6, "贺子轩", ctx.WORK_TICKETS[0]["no"]],
                                             ["2026-09-08", "RK-31000", "控制器电源模块", 12, "贺子轩", ctx.WORK_TICKETS[1]["no"]],
                                             ["2026-09-08", "RK-31025", "通讯卡", 2, "贺子轩", ctx.WORK_TICKETS[3]["no"]]],
               "hidden": True}]
    art = make_ods(sheets, title="热控备品备件库存", author="邱桂英", created=dt(9, 14, 16))
    c.add(rel, art, fmt="ods",
          scenario="设备部邱桂英检修期间用 LibreOffice 维护的热控备品备件库存表，表尾记了备件库房门禁密码，"
                   "隐藏的出库记录表按工作票号登记领用",
          planted=[P("credential", "739104", "库存 表尾说明", "DCS 备件库房门禁密码"),
                   P("person", "龚春兰", "库存 表尾说明"), P("person", "贺子轩", "出库记录（隐藏表）领用人"),
                   P("person", "邱桂英", "文档作者")],
          risks=["plaintext_credential", "default_or_weak_password", "sensitive_hidden_content"],
          features=["merged_cells", "hidden_sheet", "doc_properties"])


def _topology_nodes(ctx):
    D, S = ctx.DEVICES, ctx.SYS
    nodes = [
        {"id": "inet", "label": "互联网出口\n%s" % ctx.NET["internet"], "shape": "ellipse"},
        {"id": "fw", "label": "%s\n%s / %s" % (D["fw_edge"]["name"], D["fw_edge"]["ip"], D["fw_edge"]["wan"]),
         "props": {"管理账号": "admin", "型号": "FGT60F"}},
        {"id": "vpn", "label": "SSL VPN\n%s" % D["vpn"]["host"], "props": {"地址": D["vpn"]["ip"]}},
        {"id": "core", "label": "%s\n%s" % (D["core"]["name"], D["core"]["ip"]), "props": {"SNMP": ctx.PW["snmp_rw"]}},
        {"id": "app", "label": "应用服务器区\n%s" % ctx.NET["app"], "shape": "zone"},
        {"id": "mirror", "label": "实时库镜像\n%s\n%s" % (S["rtdb"]["mirror_host"], S["rtdb"]["mirror_ip"])},
        {"id": "iso", "label": "%s\n%s ↔ %s" % (D["isolator"]["name"], D["isolator"]["ip"], D["isolator"]["peer"])},
        {"id": "prodsw", "label": "%s\n%s" % (D["prod_sw"]["name"], D["prod_sw"]["ip"])},
        {"id": "scada", "label": "%s\n%s" % (S["scada"]["host"], S["scada"]["ip"])},
        {"id": "dcs", "label": "%s\n%s" % (S["dcs"]["host"], S["dcs"]["ip"])},
        {"id": "rtr", "label": "%s\n%s → 省调 198.51.100.6" % (D["dispatch_rtr"]["name"], D["dispatch_rtr"]["wan"])},
    ]
    edges = [("inet", "fw"), ("fw", "vpn"), ("fw", "core"), ("core", "app"), ("core", "mirror"), ("mirror", "iso"),
             ("iso", "prodsw"), ("prodsw", "scada"), ("prodsw", "dcs"), ("prodsw", "rtr")]
    return nodes, [{"source": a, "target": b, "arrow": a == "iso"} for a, b in edges]


def _topology_vsdx(c, ctx):
    rel = "网络拓扑/澄江电厂全厂网络拓扑（2026Q2）.vsdx"
    nodes, edges = _topology_nodes(ctx)
    art = make_vsdx(nodes, edges, name="全厂拓扑", title="澄江电厂全厂网络拓扑", author="白宇", company=ctx.ORG["plant"],
                    created=dt(6, 15, 11))
    D = ctx.DEVICES
    c.add(rel, art, fmt="vsdx",
          scenario="信息中心网络安全专责白宇 2026 年二季度更新的全厂网络拓扑 Visio 图，核心交换机形状数据里带着 SNMP 写团体名",
          planted=[P("credential", ctx.PW["snmp_rw"], "核心交换机形状数据 SNMP", "SNMP 读写团体名"),
                   P("ip", D["fw_edge"]["wan"], "防火墙形状"), P("host", D["vpn"]["host"], "VPN 形状"),
                   P("ip", D["core"]["ip"], "核心交换机形状"), P("cidr", ctx.NET["internet"], "互联网出口形状"),
                   P("host", D["core"]["name"], "核心交换机形状")],
          risks=["plaintext_credential", "password_reuse"], features=["doc_properties"])


def _zones_drawio(c, ctx):
    rel = "网络拓扑/生产控制大区安全分区示意.drawio"
    S, D = ctx.SYS, ctx.DEVICES
    pages = [
        {"name": "安全分区", "nodes": [
            {"id": "z1", "label": "安全 I 区\n%s" % ctx.NET["zone1"], "shape": "zone", "x": 40, "y": 100, "w": 400, "h": 520},
            {"id": "z2", "label": "安全 II 区\n%s" % ctx.NET["zone2"], "shape": "zone", "x": 620, "y": 100, "w": 360, "h": 520},
            {"id": "z3", "label": "管理信息大区\n%s" % ctx.NET["office"], "shape": "zone", "x": 1150, "y": 100, "w": 380, "h": 520},
            {"id": "dcs", "label": "1 号机组 DCS\n%s\n%s" % (S["dcs"]["host"], S["dcs"]["ip"]), "x": 70, "y": 180, "w": 170, "h": 80},
            {"id": "scada", "label": "集控 SCADA\n%s\n%s" % (S["scada"]["host"], S["scada"]["ip"]), "x": 260, "y": 180, "w": 150, "h": 80},
            {"id": "rtu", "label": "远动 RTU\n%s:2404" % S["rtu"]["ip"], "x": 70, "y": 480, "w": 170, "h": 100,
             "props": {"维护账号": S["rtu"]["admin"], "维护口令": S["rtu"]["pw"]}},
            {"id": "vem", "label": "纵向加密认证装置\n%s\n%s" % (S["secprot"]["host"], S["secprot"]["ip"]),
             "x": 260, "y": 480, "w": 150, "h": 100},
            {"id": "fw12", "label": "I / II 区防火墙\n%s\n%s ↔ %s" % (D["fw_zone12"]["name"], D["fw_zone12"]["ip"], D["fw_zone12"]["peer"]),
             "x": 470, "y": 320, "w": 120, "h": 90},
            {"id": "rtdb", "label": "实时库主站\n%s\n%s" % (S["rtdb"]["host"], S["rtdb"]["ip"]), "x": 650, "y": 180, "w": 150, "h": 80},
            {"id": "ems", "label": "电能量采集、保信子站\ncj-ems01 / cj-bx01\n192.168.31.150", "x": 820, "y": 180, "w": 150, "h": 90},
            {"id": "ups", "label": "UPS 管理卡\n%s\n%s" % (D["ups"]["name"], D["ups"]["ip"]), "x": 650, "y": 480, "w": 150, "h": 80},
            {"id": "iso", "label": "正向隔离装置\n%s\n%s" % (D["isolator"]["name"], D["isolator"]["ip"]),
             "x": 1005, "y": 320, "w": 120, "h": 90},
            {"id": "mirror", "label": "实时库镜像\n%s\n%s" % (S["rtdb"]["mirror_host"], S["rtdb"]["mirror_ip"]),
             "x": 1180, "y": 180, "w": 180, "h": 90},
         ], "edges": [{"source": "z1", "target": "fw12"}, {"source": "fw12", "target": "z2"},
                     {"source": "z2", "target": "iso", "arrow": True}, {"source": "iso", "target": "z3", "arrow": True},
                     {"source": "rtu", "target": "vem", "label": "104 规约"}, {"source": "dcs", "target": "scada", "dashed": True}]},
        {"name": "纵向加密", "nodes": [
            {"id": "rtu", "label": "远动 RTU\n%s" % S["rtu"]["ip"], "x": 40, "y": 120, "w": 160, "h": 70},
            {"id": "vem", "label": "纵向加密认证装置\n%s" % S["secprot"]["ip"], "x": 300, "y": 120, "w": 200, "h": 70},
            {"id": "rtr", "label": "%s\n%s → %s" % (D["dispatch_rtr"]["name"], D["dispatch_rtr"]["wan"], D["dispatch_rtr"]["ip"]),
             "x": 600, "y": 120, "w": 220, "h": 70},
            {"id": "disp", "label": "省调主站\n198.51.100.6", "shape": "ellipse", "x": 900, "y": 120, "w": 160, "h": 70}],
         "edges": [{"source": "rtu", "target": "vem", "label": "TCP 2404"}, {"source": "vem", "target": "rtr", "label": "IPSec T1/T2"},
                   {"source": "rtr", "target": "disp", "label": "IPSec 隧道 T1/T3"}]},
    ]
    art = make_drawio(pages=pages, dt=dt(3, 16, 14))
    c.add(rel, art, fmt="drawio",
          scenario="段鹏为安全防护方案绘制的安全分区与纵向加密示意图（draw.io 双页），三个大区方框并列不重叠，"
                   "RTU 节点属性里留了维护口令",
          planted=[P("credential", S["rtu"]["pw"], "安全分区页 RTU 节点属性", "远动 RTU 维护口令"),
                   P("account", S["rtu"]["admin"], "RTU 节点属性"),
                   P("cidr", ctx.NET["zone1"], "安全分区页"), P("cidr", ctx.NET["zone2"], "安全分区页"),
                   P("ip", D["fw_zone12"]["ip"], "I/II 区防火墙节点"), P("ip", D["fw_zone12"]["peer"], "I/II 区防火墙节点"),
                   P("ip", S["secprot"]["ip"], "纵向加密认证装置节点"), P("ip", D["ups"]["ip"], "UPS 管理卡节点"),
                   P("ip", D["isolator"]["ip"], "正向隔离装置节点"), P("host", S["rtdb"]["mirror_host"], "实时库镜像节点")],
          risks=["plaintext_credential", "privileged_account_exposure"], features=[])
