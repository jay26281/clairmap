"""表格类：xlsx / xlsm / xls / et / ods / csv / tsv（办件导出、共享目录、工单、台账、通讯录、统计报表）。"""
from __future__ import annotations

import datetime as dt

from fmtkit import ids, other, textfmt as T
from fmtkit.conventions import TEST_MARKER_LINE
from fmtkit.ooxml.xlsx import XlsxBuilder, XlsxCell
from fmtkit.xls import et_workbook, xls_workbook

from . import profile as PF
from .common import (MARK, D, P, rng, catalog_code, citizen, citizens, hall_leaders, hl_night_pool, hotline_day,
                     seat_roster, vpn_table, CATALOG_RES, HL_TOPICS, _COMMUNITY, _ROADS)
from .profile import AG, CRED, DOMAIN, NET, ORG, S, SVC, SYSTEMS, VENDORS

_SHIJIAN = [  # (事项名称, 受理单位, 是否涉及待遇发放, 申请人年龄区间)
    ("个体工商户设立登记", "市场监督管理局", False, (22, 60)), ("居住证申领", "公安局", False, (18, 65)),
    ("职工基本养老保险参保登记", "人力资源和社会保障局", False, (22, 55)),
    ("社会保险关系转移接续", "人力资源和社会保障局", False, (22, 55)),
    ("城乡居民养老保险待遇领取", "人力资源和社会保障局", True, (60, 85)), ("医保个人账户一次性支取", "医疗保障局", True, (30, 75)),
    ("低保金申领", "民政局", True, (25, 70)), ("临时救助金申领", "民政局", True, (20, 70)),
    ("老年人高龄津贴申领", "民政局", True, (80, 95)),
    ("住房公积金提取", "住房公积金管理中心", True, (25, 55)), ("不动产登记信息查询", "不动产登记中心", False, (20, 70)),
    ("出生医学证明办理", "卫生健康委员会", False, (20, 40)), ("预防接种证补办", "卫生健康委员会", False, (22, 40)),
    ("企业开办一件事", "市场监督管理局", False, (22, 60)), ("建筑工程施工许可证核发", "住房和城乡建设局", False, (30, 60)),
    ("道路运输从业资格证换发", "交通运输局", False, (22, 60)), ("残疾人证新办", "残疾人联合会", False, (18, 70)),
    ("灵活就业人员社保补贴申领", "人力资源和社会保障局", True, (40, 55)), ("高校毕业生就业补贴申领", "人力资源和社会保障局", True, (22, 28)),
    ("学籍证明开具", "教育局", False, (16, 22)), ("婚姻登记预约", "民政局", False, (22, 45)),
    ("无犯罪记录证明开具", "公安局", False, (18, 60)), ("食品经营许可证新办", "市场监督管理局", False, (22, 60)),
    ("退役军人优待证办理", "退役军人事务局", False, (25, 70)),
]
_CHANNEL = ["窗口受理", "网上申报", "掌上办（App）", "自助终端", "邮政寄递"]
_HALL = ["市民服务中心", "澜湖区行政服务中心", "望江区行政服务中心", "青禾区行政服务中心", "临澜经济技术开发区服务大厅",
         "桂溪县便民服务中心", "南屏县便民服务中心"]


def _wd(d: dt.datetime) -> dt.datetime:
    """顺延到工作日（周六日往后推）。"""
    while d.weekday() >= 5:
        d += dt.timedelta(days=1)
    return d


# =====================================================================================================
def s01_zwfw_export(c):
    path = "政务服务/一网通办_群众办件信息导出_20261031.xlsx"
    r = rng(path)
    he = S("何晓岚")
    cs = citizens(r, 720)
    b = XlsxBuilder(dt=D(2026, 10, 31, 16, 40))
    rows = [[XlsxCell("一网通办政务服务平台　群众办件明细（2026 年 10 月 1 日至 10 月 31 日）", style="header")] + [None] * 9,
            [XlsxCell(x, style="header") for x in
             ("办件编号", "事项名称", "申请人", "身份证号码", "联系电话", "受理渠道", "受理单位", "受理时间", "办理状态",
              "待遇发放银行卡号")]]
    bank_rows = {}
    for i, cz in enumerate(cs):
        name, org, benefit, (age_lo, age_hi) = r.choice(_SHIJIAN)
        acc = _wd(D(2026, 10, 1, 8, 30) + dt.timedelta(minutes=r.randrange(0, 30 * 24 * 60)))
        acc = acc.replace(hour=r.randrange(8, 17), minute=r.randrange(0, 60), second=r.randrange(0, 60))
        st = r.choices(["已办结", "办理中", "已受理", "不予受理（材料不全）", "已退回补正"], [62, 20, 10, 4, 4])[0]
        card = ""
        if benefit and st in ("已办结", "办理中"):
            card = ids.bank_card(r, bin_prefix=r.choice(("622848", "621226", "622700")), length=19)
            bank_rows[i] = card
        birth = dt.date(2026 - r.randrange(age_lo, age_hi + 1), r.randrange(1, 13), r.randrange(1, 29))
        reg = PF.REGION if r.random() < 0.7 else r.choice(ids.REGIONS)
        idc = ids.id_card(r, region=reg, birth=birth)
        rows.append(["LS%s%05d" % (acc.strftime("%Y%m%d"), 10000 + i * 7 + r.randrange(0, 5)), name, cz["name"],
                     idc, cz["phone"], r.choice(_CHANNEL), org, acc, st, card])
    rows.append([MARK])
    sh = b.add_sheet("办件明细", rows, header=False, merges=["A1:J1"], hidden_cols=["D"], freeze="A3",
                     col_widths=[20, 28, 10, 20, 14, 14, 22, 20, 18, 22],
                     comments={"D2": (he.name, "身份证号码列涉及个人敏感信息，对外报送前已隐藏，如需明细请走数据申请流程。")},
                     comment_author=he.name)
    ts = [XlsxCell(x, style="bold") for x in ("统计项", "数量")]
    done = sum(1 for x in rows[2:-1] if x[8] == "已办结")
    b.add_sheet("汇总", [[XlsxCell("本月导出明细概况", style="header"), None], ts,
                       ["本次导出办件明细条数", len(cs)],
                       ["已办结", done], ["待遇发放类办件", len(bank_rows)],
                       ["统计口径", "本表为平台按月导出的明细数据（共 720 条），全市季度总量以"
                                     "《2026 年第三季度一网通办办件统计》为准，两者口径不同"]],
                header=False, merges=["A1:B1"], col_widths=[18, 32])
    b.properties(title="一网通办群众办件明细 2026年10月", subject="办件统计", creator=he.name, last_modified_by=he.name,
                 company=ORG, category="内部资料", keywords="一网通办;办件;月度导出",
                 description="导出自一网通办政务服务平台办件库，仅限政务服务处内部统计使用", custom={"数据来源": SYSTEMS["zwfw"]["name"]})
    art = b.build()
    pick = r.sample(range(len(cs)), 40)
    pl = []
    n_id = n_bank = 0
    for i in pick:
        if n_id >= 8:
            break
        row = rows[i + 2]
        if row[3] and n_id < 8:
            pl += [P("person", row[2], "办件明细第 %d 行 申请人" % (i + 3)),
                   P("id_card", row[3], "办件明细第 %d 行（身份证号码列已隐藏）" % (i + 3)),
                   P("phone", row[4], "办件明细第 %d 行 联系电话" % (i + 3))]
            n_id += 1
    for i, card in list(bank_rows.items())[:3]:
        pl.append(P("bank_card", card, "办件明细第 %d 行 待遇发放银行卡号" % (i + 3)))
    pl += [P("business_system", SYSTEMS["zwfw"]["name"], "文档属性 / 汇总表"), P("department", "政务服务处", "文档属性来源说明")]
    c.add(path, art, pl)


# =====================================================================================================
def s02_q3_stats(c):
    path = "报表/2026年第三季度一网通办办件统计.pdf"
    r = rng(path)
    du = S("杜文涛")
    b = XlsxBuilder(dt=D(2026, 10, 9, 18, 5))
    leaders = hall_leaders()[:4]
    points = hall_leaders()[4:]
    rows = [[XlsxCell("2026 年第三季度各服务大厅一网通办办件统计", style="header")] + [None] * 8,
            [XlsxCell(x, style="header") for x in ("服务大厅", "受理量", None, None, "办结情况", None, None, "窗口负责人", "联系电话")],
            [XlsxCell(x, style="header") for x in (None, "窗口受理", "网上申报", "合计", "即办件办结", "承诺件办结", "平均用时（小时）",
                                                   None, None)]]
    halls = [("市民服务中心", leaders[0]), ("澜湖区行政服务中心", leaders[1]), ("望江区行政服务中心", leaders[2]),
             ("临澜经济技术开发区服务大厅", leaders[3]), ("青禾区行政服务中心", points[0]), ("桂溪县便民服务中心", points[1]),
             ("南屏县便民服务中心", points[2])]
    for j, nm in enumerate(("澜湖区城南街道", "澜湖区城北街道", "澜湖区滨河街道", "澜湖区梅林街道", "澜湖区云栖街道", "澜湖区文星街道",
                            "望江区望江街道", "望江区青云街道", "望江区桂园街道", "望江区钟楼街道", "青禾区青禾街道", "青禾区新华街道",
                            "青禾区长塘街道", "经开区工业大道街道", "经开区科创园服务站", "桂溪县桂溪镇", "桂溪县北桥镇", "桂溪县白石镇",
                            "桂溪县云岭乡", "南屏县南屏镇", "南屏县东山镇", "南屏县临江镇", "南屏县石门乡")):
        halls.append((nm + "便民服务点", points[3 + j]))
    tot = [0, 0, 0, 0, 0]
    for name, ld in halls:
        w, o = r.randrange(9000, 52000), r.randrange(14000, 78000)
        i1, i2 = int((w + o) * r.uniform(0.38, 0.52)), int((w + o) * r.uniform(0.44, 0.58))
        rows.append([name, w, o, XlsxCell(w + o, formula="B%d+C%d" % (len(rows) + 1, len(rows) + 1)), i1, i2,
                     round(r.uniform(2.1, 9.6), 1), ld[0] if ld else "（联络员调整中）", ld[1] if ld else None])
        for k, v in enumerate((w, o, w + o, i1, i2)):
            tot[k] += v
    rows.append([XlsxCell("合计", style="bold"), tot[0], tot[1], tot[2], tot[3], tot[4], None, None, None])
    rows.append([None])
    note_row = len(rows) + 1
    rows.append(["备注：窗口受理量含一窗受理、综合窗口与帮办代办件；网上申报量含 App、小程序与自助终端；平均用时按工作时间折算。"])
    rows.append(["填报单位：政务服务处窗口管理科"])
    rows.append([MARK])
    b.add_sheet("三季度统计", rows, header=False, col_widths=[28, 11, 11, 11, 13, 13, 14, 12, 15],
                merges=["A1:I1", "A2:A3", "B2:D2", "E2:G2", "H2:H3", "I2:I3", "A%d:I%d" % (note_row, note_row)], freeze="B4")
    b.properties(title="2026年第三季度一网通办办件统计", creator=du.name, last_modified_by=du.name, company=ORG,
                 category="统计报表", keywords="季度统计;一网通办")
    art = b.build()
    pl = []
    for n, ph in leaders:
        pl += [P("person", n, "三季度统计 窗口负责人列"), P("phone", ph, "三季度统计 联系电话列")]
    pl.append(P("department", "政务服务处窗口管理科", "表末填报单位行"))
    c.add(path, art, pl)


# =====================================================================================================
def s03_share_catalog(c):
    path = "数据共享/政务数据共享目录与接口调用清单_2026版.xlsx"
    r = rng(path)
    tang = S("唐若琳")
    sj = SYSTEMS["share"]
    b = XlsxBuilder(dt=D(2026, 10, 22, 14, 10))
    cat = [[XlsxCell("临澜市政务数据共享目录（2026 版）", style="header")] + [None] * 7,
           [XlsxCell(x, style="header") for x in ("序号", "数据资源", None, "提供单位", "共享类型", "更新频率", "接口编码", "状态")],
           [XlsxCell(x, style="header") for x in (None, "名称", "信息项数", None, None, None, None, None)]]
    for i, (nm, n, code, typ, freq) in enumerate(CATALOG_RES):
        ag = AG[code]
        cat.append([i + 1, nm, n, ag.name, typ, freq, catalog_code(i),
                    r.choice(["已上线", "已上线", "已上线", "联调中", "待审核"])])
    cat.append([MARK])
    b.add_sheet("共享目录", cat, header=False, merges=["A1:H1", "A2:A3", "B2:C2", "D2:D3", "E2:E3", "F2:F3", "G2:G3", "H2:H3"],
                col_widths=[6, 22, 10, 28, 12, 10, 20, 10], freeze="A4",
                comments={"E2": (tang.name, "共享类型按《政务数据共享目录编制规范》分三类，无条件共享的资源可直接申请调用。"),
                          "G2": (tang.name, "接口编码规则：LLGX-提供单位代码-三位流水号，网关侧以此路由。")}, comment_author=tang.name)
    calls = [[x for x in ("调用单位", "接口编码", "调用场景", "日均调用量", "峰值 QPS", "白名单 IP", "授权到期", "联系人")]]
    for ag in AGENCIES_FOR_CALLS:
        for k in range(r.choice((1, 2, 3))):
            idx = r.randrange(len(CATALOG_RES))
            calls.append([ag.name, catalog_code(idx),
                          r.choice(["一网通办事项预填", "窗口核验", "年度检查数据比对", "待遇资格认证", "跨部门联办"]),
                          r.randrange(300, 90000), r.randrange(5, 48), ag.ip, dt.date(2027, r.randrange(1, 13), r.randrange(1, 28)),
                          ag.contact])
    b.add_sheet("接口调用清单", calls, col_widths=[26, 18, 18, 12, 10, 16, 12, 10], freeze="A2")
    keys = [["单位代码", "调用单位", "appKey", "appSecret", "前置机地址", "开通日期", "备注"]]
    for ag in AGENCIES_FOR_CALLS:
        keys.append([ag.code, ag.name, ag.app_key, ag.app_secret, ag.ip, dt.date(2026, r.randrange(1, 10), r.randrange(1, 28)),
                     "短信告知联系人" if r.random() < 0.5 else ""])
    b.add_sheet("委办局密钥", keys, state="hidden", col_widths=[10, 26, 22, 36, 16, 12, 16])
    b.add_sheet("网关管理", [["控制台", "账号", "口令", "说明"],
                          ["https://%s/console" % sj["gw_domain"], sj["admin"], CRED["share_admin"], "网关超级管理员，应急使用"],
                          [TEST_MARKER_LINE]],
                state="veryHidden", header=True, col_widths=[40, 16, 20, 30])
    b.properties(title="政务数据共享目录与接口调用清单", subject="数据共享", creator=tang.name, last_modified_by=tang.name,
                 company=ORG, category="工作文件", custom={"版本": "2026版", "维护处室": "数据资源处", "所属系统": sj["name"]})
    art = b.build()
    pl = []
    for ag in AGENCIES_FOR_CALLS[:4]:
        pl += [P("access_key", ag.app_key, "隐藏表「委办局密钥」%s appKey" % ag.name),
               P("access_key", ag.app_secret, "隐藏表「委办局密钥」%s appSecret" % ag.name)]
    pl += [P("account", sj["admin"], "深度隐藏表「网关管理」B2"), P("credential", CRED["share_admin"], "深度隐藏表「网关管理」C2"),
           P("url", "https://%s/console" % sj["gw_domain"], "深度隐藏表「网关管理」A2"),
           P("organization", AG["gaj"].name, "共享目录提供单位"), P("organization", AG["wjw"].name, "共享目录提供单位"),
           P("organization", AG["ybj"].name, "调用清单"), P("business_system", sj["name"], "文档自定义属性 所属系统")]
    c.add(path, art, pl)


AGENCIES_FOR_CALLS = [PF.AG[k] for k in ("gaj", "rsj", "scjgj", "wjw", "zrzyj", "zjj", "mzj", "ybj")]


# =====================================================================================================
def s04_hotline_orders(c):
    path = "热线/12345热线工单导出_2026年10月.xlsx"
    r = rng(path)
    he = S("贺丽娟")
    rx = SYSTEMS["rx"]
    rows = [["工单编号", "来电时间", "来电人", "联系电话", "诉求类别", "诉求内容", "承办单位", "办理状态", "满意度"]]
    # 工单督办口径：临近超期、重复来电与回访异议的工单（420 条，非全量）；按受理时间顺序编号并允许断号
    tickets = []
    used = set()
    night_pool = hl_night_pool()
    for k in range(420):
        cz = citizen(r)
        d = r.randrange(1, 32)
        minute = r.choices(range(1440), weights=[(10 if (510 <= m < 720 or 840 <= m < 1080) else
                                                  (4 if (420 <= m < 510 or 1080 <= m < 1200 or 720 <= m < 840) else 1))
                                                 for m in range(1440)])[0]
        t = dt.datetime(2026, 10, d, 0, 0) + dt.timedelta(minutes=minute, seconds=r.randrange(60))
        if minute >= 22 * 60 or minute < 6 * 60:  # 夜间来电只保留电梯、噪声、停水等真实夜间诉求
            cat, unit, text0 = r.choice(night_pool)
        else:
            cat_name = r.choices([x[0] for x in HL_TOPICS], weights=[9, 8, 6, 5, 6, 5, 5, 4, 5, 3, 3])[0]
            cat, unit, tpl = next(x for x in HL_TOPICS if x[0] == cat_name)
            text0 = r.choice(tpl)
        text = text0
        text = (text.replace("{小区}", r.choice(_COMMUNITY)).replace("{路}", r.choice(_ROADS))
                    .replace("{天}", str(r.randrange(2, 15))).replace("{栋}", str(r.randrange(1, 18))))
        st = r.choices(["办理中", "延期办理", "已办结（已回访）", "已办结（待回访）", "已退回补正", "待分办"],
                       [30, 22, 16, 12, 10, 10])[0]
        sat = ""
        if st == "已办结（已回访）":
            sat = r.choices(["基本满意", "不满意", "非常满意", "满意"], [44, 26, 16, 14])[0]
        tickets.append((t, ["", t, cz["name"], cz["phone"], cat, text, unit, st, sat]))
    tickets.sort(key=lambda x: x[0])
    seq = {}
    for _, row in tickets:
        d = row[1].strftime("%Y%m%d")
        seq[d] = seq.get(d, 0) + r.randrange(1, 4)
        row[0] = "HL%s%04d" % (d, seq[d])
    rows.extend(row for _, row in tickets)
    rows.append([MARK])
    b = XlsxBuilder(dt=D(2026, 11, 2, 9, 30))
    b.add_sheet("10月工单", rows, col_widths=[18, 20, 10, 14, 12, 52, 22, 16, 10], freeze="A2",
                comments={"E1": (he.name, "诉求类别按市级统一的 12345 分类编码口径归并，细类见系统字典表。"),
                          "H1": (he.name, "满意度仅对已办结且完成回访的工单填写，其余留空待回访。"),
                          "C1": (he.name, "来电人姓名与电话属个人信息，工单明细仅限督办使用，不得转发外单位。")}, comment_author=he.name)
    b.add_sheet("接口配置", [["项目", "值", "说明"],
                         ["派单接口", "https://%s/api/dispatch" % rx["domain"], "工单自动派发至委办局承办系统"],
                         ["接口账号", "rx_dispatch", "只读 + 派单"], ["接口口令", "Rx#Dispatch2026", "季度更换，上次更换 7 月"],
                         ["回访任务", "每日 18:00", "满意度回访"]],
                state="hidden", col_widths=[14, 48, 36])
    b.properties(title="12345 热线重点督办工单导出 2026 年 10 月", creator=he.name, company=ORG, category="督办资料",
                 description="督办清单：临近超期未办结、30 日内重复来电 3 次以上与回访异议工单，共 420 条（非全量导出）")
    art = b.build()
    pl = []
    for i in (3, 57, 120, 241, 388):
        pl += [P("person", rows[i][2], "10月工单第 %d 行 来电人" % (i + 1)), P("phone", rows[i][3], "10月工单第 %d 行 联系电话" % (i + 1))]
    pl += [P("account", "rx_dispatch", "隐藏表「接口配置」B4"), P("credential", "Rx#Dispatch2026", "隐藏表「接口配置」B5")]
    c.add(path, art, pl)


# =====================================================================================================
def s05_seat_schedule(c):
    path = "热线/话务坐席排班与系统账号.et"
    r = rng(path)
    fx = S("冯小燕")
    roster = seat_roster()
    days = ["11/02(一)", "11/03(二)", "11/04(三)", "11/05(四)", "11/06(五)", "11/07(六)", "11/08(日)"]
    rows = [["坐席工号", "姓名"] + days]
    for st in roster:
        rows.append([st["seat"], st["name"]] + [r.choice(["早班", "早班", "中班", "晚班", "休", "夜班"]) for _ in days])
    rows.append(["排班说明：早班 08:00-16:00，中班 12:00-20:00，晚班 16:00-24:00，夜班 00:00-08:00；节假日按值班表另行安排。"])
    rows.append(["调班需提前一天向话务班长申请，经系统管理员在 CTI 坐席管理中调整签入权限。"])
    acct = [["坐席工号", "姓名", "CTI 登录账号", "初始口令", "手机号码（外呼回拨）"]]
    plant_rows = []
    for st in roster[:10]:
        acct.append([st["seat"], st["name"], st["login"], CRED["seat_init"], st["mobile"] or "（值班机统一外呼号）"])
        plant_rows.append((st["login"], st["name"], st["mobile"]))
    art = et_workbook(sheets=[
        {"name": "11月第1周排班", "rows": rows, "bold_header": True, "merges": [(26, 0, 26, 8), (27, 0, 27, 8)],
         "col_widths": {0: 12, 1: 10, 2: 11, 3: 11, 4: 11, 5: 11, 6: 11, 7: 11, 8: 11}},
        {"name": "坐席账号", "rows": acct + [[MARK]], "state": "hidden", "bold_header": True,
         "col_widths": {0: 10, 1: 10, 2: 16, 3: 14, 4: 16}}],
        title="12345 热线 11 月排班表", author=fx.name, company=ORG, subject="坐席排班", keywords="排班;坐席",
        last_author=fx.name, dt=D(2026, 10, 30, 17, 20))
    pl = [P("account", plant_rows[0][0], "隐藏表「坐席账号」C2"), P("account", plant_rows[1][0], "隐藏表「坐席账号」C3"),
          P("account", plant_rows[2][0], "隐藏表「坐席账号」C4"),
          P("credential", CRED["seat_init"], "隐藏表「坐席账号」D 列（全部坐席相同）"),
          P("person", plant_rows[0][1], "隐藏表「坐席账号」B2"), P("person", plant_rows[1][1], "隐藏表「坐席账号」B3"),
          P("person", plant_rows[2][1], "隐藏表「坐席账号」B4"), P("phone", plant_rows[0][2], "隐藏表「坐席账号」E2"),
          P("phone", plant_rows[1][2], "隐藏表「坐席账号」E3")]
    c.add(path, art, pl)


# =====================================================================================================
def s06_vpn_assign(c):
    path = "网络/VPN账号分配表_2026Q4.xlsx"
    r = rng(path)
    lu = S("卢一鸣")
    gw = "vpn." + DOMAIN
    data, mac_bound = vpn_table()
    rows = [["序号", "使用人", "所属单位", "VPN 账号", "初始口令", "手机号", "可访问网段", "到期日", "审批人", "备注"]]
    shared_row = None
    for x in data:
        if x.get("hidden"):
            shared_row = len(rows) + 1
        rows.append([x["no"], x["name"], x["org"], x["acct"], x["pwd"], x["mobile"], x["net"], x["expire"],
                     x["approver"], x["note"]])
    rows.append([MARK])
    b = XlsxBuilder(dt=D(2026, 10, 8, 15, 45))
    b.add_sheet("2026Q4分配", rows, col_widths=[6, 12, 24, 20, 18, 14, 28, 12, 10, 24], hidden_rows=[shared_row],
                hidden_cols=["E"], freeze="A2",
                comments={"D1": (lu.name, "账号命名规则：vpn_ + 姓名拼音；到期前一周由网络安全科短信提醒续期。"),
                          "G1": (lu.name, "按最小权限只开放驻场系统所在网段，数据库区需另行审批。")}, comment_author=lu.name)
    b.add_sheet("设备绑定", [["使用人", "绑定终端 MAC", "SSL VPN 网关"]] + [[n, m, gw] for n, m in list(mac_bound.items())[:5]],
                col_widths=[12, 20, 28])
    b.properties(title="SSL VPN 账号分配表 2026Q4", creator=lu.name, company=ORG, category="安全运维")
    art = b.build()
    pl = [P("account", PF.VPN_OPS_USER, "「2026Q4分配」第 %d 行（隐藏行）D 列" % shared_row),
          P("credential", CRED["vpn_ops"], "「2026Q4分配」第 %d 行（隐藏行）E 列（隐藏列）" % shared_row),
          P("credential", data[0]["pwd"], "「2026Q4分配」E2（隐藏列）"), P("credential", data[2]["pwd"], "「2026Q4分配」E4（隐藏列）"),
          P("account", data[0]["acct"], "「2026Q4分配」D2"), P("account", data[2]["acct"], "「2026Q4分配」D4"),
          P("account", data[4]["acct"], "「2026Q4分配」D6")]
    for k in (0, 1, 3, 4):
        pl += [P("person", data[k]["name"], "「2026Q4分配」B%d" % data[k]["no"]),
               P("phone", data[k]["mobile"], "「2026Q4分配」F%d" % data[k]["no"])]
    pl += [P("cidr", NET["ops"], "「2026Q4分配」G 列"), P("mac", list(mac_bound.values())[0], "「设备绑定」B2")]
    c.add(path, art, pl)


# =====================================================================================================
def s07_asset_ledger(c):
    path = "资产/信息中心服务器与数据库资产台账.xlsx"
    r = rng(path)
    gy = S("高远")
    hosts = [("sjgx-app01", SYSTEMS["share"]["ip"], "政务数据共享交换平台", "应用服务器", "麒麟 V10 SP3", "root"),
             ("sjgx-db01", SYSTEMS["share"]["db_host"], "政务数据共享交换平台", "Oracle 19c 主库", "麒麟 V10 SP3", "oracle"),
             ("zwfw-app01", SYSTEMS["zwfw"]["ip"], "一网通办政务服务平台", "应用服务器", "麒麟 V10 SP3", "root"),
             ("zwfw-db01", SYSTEMS["zwfw"]["db_host"], "一网通办政务服务平台", "MySQL 8.0 主库", "麒麟 V10 SP3", "root"),
             ("dzzz-db01", SYSTEMS["dzzz"]["db_host"], "电子证照库", "PostgreSQL 14", "麒麟 V10 SP3", "postgres"),
             ("rx-app01", SYSTEMS["rx"]["ip"], "12345热线系统", "应用服务器", "Windows Server 2019", "Administrator"),
             ("rx-db01", SYSTEMS["rx"]["db_host"], "12345热线系统", "SQL Server 2019", "Windows Server 2019", "sa"),
             ("gwjh-db01", SYSTEMS["gwjh"]["db_host"], "公文交换系统", "Oracle 19c", "麒麟 V10 SP3", "oracle"),
             ("ids-app01", SYSTEMS["ids"]["ip"], "统一身份认证平台", "应用服务器", "麒麟 V10 SP3", "root"),
             ("cms-web01", SYSTEMS["cms"]["ip"], "网站群管理系统", "应用服务器", "麒麟 V10 SP3", "root"),
             ("cms-db01", SYSTEMS["cms"]["db_host"], "网站群管理系统", "MySQL 5.7 主库", "麒麟 V10 SP3", "root"),
             ("ioc-app01", SYSTEMS["ioc"]["ip"], "城市运行指挥中心（IOC）", "应用服务器", "麒麟 V10 SP3", "root"),
             ("opendata-app01", SYSTEMS["open"]["ip"], "数据开放平台", "应用服务器", "麒麟 V10 SP3", "root"),
             ("seal-app01", SYSTEMS["seal"]["ip"], "电子印章系统", "签章应用服务器", "Windows Server 2019", "Administrator"),
             ("bastion01", SYSTEMS["bastion"]["ip"], "运维堡垒机", "堡垒机", "定制 Linux", "admin"),
             ("soc01", SYSTEMS["soc"]["ip"], "安全日志审计平台", "审计平台", "麒麟 V10 SP3", "root"),
             ("sjgx-db02", "10.61.30.33", "政务数据共享交换平台", "Oracle 19c 备库", "麒麟 V10 SP3", "oracle"),
             ("sjgx-redis01", "10.61.21.26", "政务数据共享交换平台", "Redis 缓存", "麒麟 V10 SP3", "root"),
             ("zwfw-app02", SYSTEMS["zwfw"]["ip2"], "一网通办政务服务平台", "应用服务器", "麒麟 V10 SP3", "root"),
             ("zwfw-redis01", "10.61.20.15", "一网通办政务服务平台", "Redis 缓存", "麒麟 V10 SP3", "root"),
             ("ids-ldap01", SYSTEMS["ids"]["ldap"], "统一身份认证平台", "LDAP 目录服务", "麒麟 V10 SP3", "root"),
             ("ids-db01", SYSTEMS["ids"]["db_host"], "统一身份认证平台", "MySQL 8.0 主库", "麒麟 V10 SP3", "root"),
             ("gwjh-app01", SYSTEMS["gwjh"]["ip"], "公文交换系统", "应用服务器", "麒麟 V10 SP3", "root"),
             ("cms-web02", SYSTEMS["cms"]["ip2"], "网站群管理系统", "应用服务器", "麒麟 V10 SP3", "root"),
             ("opendata-db01", SYSTEMS["open"]["db_host"], "数据开放平台", "PostgreSQL 14", "麒麟 V10 SP3", "postgres"),
             ("ioc-redis01", SYSTEMS["ioc"]["redis"], "城市运行指挥中心（IOC）", "Redis 缓存", "麒麟 V10 SP3", "root"),
             ("ioc-kafka01", SYSTEMS["ioc"]["kafka"], "城市运行指挥中心（IOC）", "Kafka 消息队列", "麒麟 V10 SP3", "root"),
             ("ioc-db01", SYSTEMS["ioc"]["db_host"], "城市运行指挥中心（IOC）", "MySQL 8.0 主库", "麒麟 V10 SP3", "root"),
             ("seal-hsm01", SYSTEMS["seal"]["hsm"], "电子印章系统", "服务器密码机", "专用固件", "admin"),
             ("seal-db01", SYSTEMS["seal"]["db_host"], "电子印章系统", "MySQL 8.0 主库", "麒麟 V10 SP3", "root"),
             ("mcu01", SYSTEMS["vmeet"]["ip"], "视频会议系统", "MCU 主机", "专用固件", "mcuadmin"),
             ("mail01", SYSTEMS["mail"]["ip"], "邮件系统", "邮件服务器", "CentOS 7.9", "root"),
             ("dc01", SVC["dc01"], "基础服务", "AD 域控制器", "Windows Server 2019", "Administrator"),
             ("fs01", SVC["fs01"], "基础服务", "文件服务器", "Windows Server 2019", "Administrator"),
             ("nas01", SVC["nas"], "基础服务", "备份 NAS", "定制 Linux", "admin"),
             ("cmp-mgr01", SYSTEMS["cloud"]["ip"], "政务云管理平台", "云管理节点", "麒麟 V10 SP3", "root"),
             ("cmp-db01", SYSTEMS["cloud"]["db_host"], "政务云管理平台", "MySQL 8.0 主库", "麒麟 V10 SP3", "root")]
    pw = {"sjgx-db01": ("oracle", CRED["share_db"]), "zwfw-db01": ("zwfw_app", SYSTEMS["zwfw"]["db_pwd"]),
          "rx-db01": ("sa", CRED["rx_sa"]), "cms-db01": ("cms_app", SYSTEMS["cms"]["db_pwd"]),
          "bastion01": ("admin", CRED["bastion_admin"]), "dzzz-db01": ("dzzz_app", SYSTEMS["dzzz"]["db_pwd"])}
    rows = [[XlsxCell("信息中心机房服务器与数据库资产台账（2026 年 10 月核对）", style="header")] + [None] * 10,
            [XlsxCell(x, style="header") for x in ("资产编号", "主机名", "IP 地址", "MAC 地址", "所属系统", "用途", "操作系统",
                                                  "机架位", "责任人", "运维账号", "运维口令")]]
    macs = {}
    for i, (hn, ip, sysn, use, os_, adm) in enumerate(hosts):
        owner = {"政务数据共享交换平台": "方振东", "一网通办政务服务平台": "熊磊", "12345热线系统": "黎建业",
                 "网站群管理系统": "范思远", "电子印章系统": "江涛", "电子证照库": "秦海波", "统一身份认证平台": "汪晨曦",
                 "政务云管理平台": "邵凌峰", "视频会议系统": "白雅静", "数据开放平台": "梁子豪",
                 "城市运行指挥中心（IOC）": "邹浩然"}.get(sysn, gy.name)
        macs[hn] = ids.mac_address(r)
        pwd = pw.get(hn, (adm, "（堡垒机托管）"))
        rows.append(["LLSJ-IT-%04d" % (i + 21), hn, ip, macs[hn], sysn, use, os_, "A%02d-U%02d" % (r.randrange(1, 9), r.randrange(1, 40)),
                     owner, pwd[0], pwd[1]])
    rows.append([MARK])
    b = XlsxBuilder(dt=D(2026, 10, 19, 11, 15))
    b.add_sheet("服务器与数据库", rows, header=False, merges=["A1:K1"], hidden_cols=["K"], freeze="C3",
                col_widths=[14, 16, 14, 18, 24, 18, 20, 10, 8, 14, 18],
                comments={"B4": (gy.name, "sjgx-db01 的 SYS 口令已改为 %s，原口令作废，勿再使用旧文档。" % ("Sys#Sjgx" + "2026x")),
                          "J2": (gy.name, "日常运维统一走堡垒机，此表账号仅供应急。")}, comment_author=gy.name)
    b.properties(title="信息中心服务器与数据库资产台账", creator=gy.name, company=ORG, category="资产管理")
    art = b.build()
    # 表格行号：第 1 行标题、第 2 行表头，数据从第 3 行起（hosts[0] 在第 3 行）
    pl = [P("host", "sjgx-db01", "「服务器与数据库」B4"), P("host", "zwfw-db01", "B6"), P("host", "rx-db01", "B9"),
          P("host", "bastion01", "B17"),
          P("ip", SYSTEMS["share"]["db_host"], "C4"), P("ip", SYSTEMS["zwfw"]["db_host"], "C6"),
          P("ip", SYSTEMS["rx"]["db_host"], "C9"), P("ip", SYSTEMS["bastion"]["ip"], "C17"),
          P("mac", macs["sjgx-db01"], "D4"), P("mac", macs["zwfw-db01"], "D6"), P("mac", macs["rx-db01"], "D9"),
          P("account", "oracle", "J4"), P("account", "sa", "J9"), P("account", "zwfw_app", "J6"),
          P("credential", CRED["share_db"], "K4（隐藏列）"), P("credential", CRED["rx_sa"], "K9（隐藏列）"),
          P("credential", SYSTEMS["zwfw"]["db_pwd"], "K6（隐藏列）"), P("credential", SYSTEMS["dzzz"]["db_pwd"], "K7（隐藏列）"),
          P("credential", SYSTEMS["cms"]["db_pwd"], "K13（隐藏列）"), P("credential", CRED["bastion_admin"], "K17（隐藏列）"),
          P("credential", "Sys#Sjgx2026x", "B4 批注"),
          P("business_system", "政务数据共享交换平台", "E 列"), P("business_system", "12345热线系统", "E 列")]
    c.add(path, art, pl)


# =====================================================================================================
def s08_contacts_xls(c):
    path = "人事/局机关干部职工通讯录_内部.xls"
    r = rng(path)
    lv = S("吕萌")
    rows = [["局机关干部职工通讯录（2026 年 9 月更新）", None, None, None, None, None],
            ["姓名", "部门", "职务 / 岗位", "办公电话", "手机", "电子邮箱"]]
    for p in PF.STAFF:
        rows.append([p.name, p.dept, p.title, p.ext, p.mobile, p.email])
    rows.append(["说明：本通讯录仅限局机关内部使用，不得对外提供；人员变动请及时告知人事处吕萌（%s）。" % lv.ext])
    ext_rows = [["驻场外包人员备案表（2026 年 9 月）", None, None, None, None],
                ["姓名", "单位", "岗位", "身份证号码", "手机"]]
    for p in PF.VSTAFF[:8]:
        ext_rows.append([p.name, p.org, p.title, p.id_card, p.mobile])
    ext_rows.append([MARK])
    art = xls_workbook(sheets=[
        {"name": "机关通讯录", "rows": rows, "merges": [(0, 0, 0, 5), (len(rows) - 1, 0, len(rows) - 1, 5)], "bold_header": False,
         "bold_rows": [1], "col_widths": {0: 10, 1: 16, 2: 30, 3: 16, 4: 14, 5: 28}},
        {"name": "驻场人员备案", "rows": ext_rows, "state": "hidden", "merges": [(0, 0, 0, 4)], "bold_rows": [1],
         "col_widths": {0: 10, 1: 24, 2: 18, 3: 22, 4: 14}}],
        title="局机关干部职工通讯录", author=lv.name, company=ORG, last_author=lv.name, subject="内部通讯录",
        dt=D(2026, 9, 28, 16, 10))
    ex = PF.VSTAFF
    pl = [P("person", PF.STAFF[0].name, "「机关通讯录」A3"), P("phone", PF.STAFF[0].mobile, "「机关通讯录」E3"),
          P("person", PF.STAFF[13].name, "「机关通讯录」A16"), P("phone", PF.STAFF[13].mobile, "「机关通讯录」E16"),
          P("person", PF.STAFF[26].name, "「机关通讯录」A29"), P("phone", PF.STAFF[26].mobile, "「机关通讯录」E29"),
          P("email", PF.STAFF[0].email, "「机关通讯录」F3"), P("email", PF.STAFF[13].email, "F16"), P("email", PF.STAFF[26].email, "F29"),
          P("id_card", ex[0].id_card, "隐藏表「驻场人员备案」D3"), P("id_card", ex[1].id_card, "隐藏表「驻场人员备案」D4"),
          P("id_card", ex[2].id_card, "隐藏表「驻场人员备案」D5"),
          P("person", ex[0].name, "隐藏表 A3"), P("person", ex[1].name, "隐藏表 A4"), P("person", ex[2].name, "隐藏表 A5"),
          P("phone", ex[0].mobile, "隐藏表 E3"),
          P("department", "网络安全科", "「机关通讯录」B 列"), P("department", "12345热线中心", "「机关通讯录」B 列"),
          P("person", lv.name, "表末说明")]
    c.add(path, art, pl)


# =====================================================================================================
def s09_cloud_apply(c):
    path = "政务云/政务云资源申请表_2026年第三批.xlsm"
    r = rng(path)
    sl = S("邵凌峰")
    apply_ = [("临澜市公安局", "警务数据比对前置库", 8, 32, 500, "10.61.12.0/26", "MySQL 8.0"),
              ("临澜市卫生健康委员会", "健康档案接口前置机", 4, 16, 300, "10.61.12.64/26", "PostgreSQL 14"),
              ("临澜市医疗保障局", "医保结算前置机", 8, 32, 800, "10.61.12.128/26", "Oracle 19c"),
              ("临澜市教育局", "学籍数据交换节点", 4, 8, 200, "10.61.12.192/26", "MySQL 8.0"),
              ("临澜市民政局", "婚姻与救助数据共享前置", 4, 16, 400, "10.61.13.0/26", "MySQL 8.0"),
              ("临澜市自然资源和规划局", "规划审批协同系统", 16, 64, 1200, "10.61.13.64/26", "PostgreSQL 14"),
              ("临澜市交通运输局", "运政数据归集节点", 4, 16, 300, "10.61.13.128/26", "MySQL 8.0"),
              ("临澜市生态环境局", "环境监测数据汇聚", 8, 32, 1000, "10.61.13.192/26", "TimescaleDB")]
    extra = [("临澜市司法局", "法律援助案件协同", 4, 16, 200, "MySQL 8.0"), ("临澜市农业农村局", "农业补贴发放核验", 4, 16, 300, "MySQL 8.0"),
             ("临澜市文化和旅游局", "景区客流监测", 8, 32, 600, "PostgreSQL 14"), ("临澜市应急管理局", "应急资源调度台账", 8, 32, 500, "MySQL 8.0"),
             ("临澜市城市管理局", "城管案件流转", 8, 16, 400, "MySQL 8.0"), ("临澜市水利局", "水情监测数据汇聚", 4, 16, 800, "TimescaleDB"),
             ("临澜市税务局", "涉税信息比对前置", 8, 32, 600, "Oracle 19c"), ("临澜市商务局", "外贸企业备案核验", 2, 8, 100, "MySQL 8.0"),
             ("临澜市统计局", "统计联网直报", 4, 16, 300, "PostgreSQL 14"), ("临澜市审计局", "审计数据采集", 8, 32, 1500, "PostgreSQL 14"),
             ("临澜市财政局", "预算执行数据交换", 8, 32, 500, "Oracle 19c"), ("临澜市发展和改革委员会", "项目投资在线审批", 4, 16, 300, "MySQL 8.0"),
             ("临澜市科学技术局", "科技项目管理", 2, 8, 200, "MySQL 8.0"), ("临澜市退役军人事务局", "优待证核验", 2, 8, 100, "MySQL 8.0"),
             ("临澜市档案馆", "电子档案接收前置", 4, 16, 2000, "PostgreSQL 14"), ("临澜市人民防空办公室", "人防工程登记", 2, 8, 100, "MySQL 8.0"),
             ("临澜市医疗保障局", "药品耗材招采平台", 8, 32, 700, "Oracle 19c"), ("临澜市住房和城乡建设局", "施工图审查协同", 8, 32, 600, "MySQL 8.0"),
             ("临澜市市场监督管理局", "食品抽检数据归集", 4, 16, 400, "MySQL 8.0"), ("临澜市不动产登记中心", "登记档案影像前置", 8, 32, 3000, "PostgreSQL 14"),
             ("临澜市总工会", "职工服务卡对接", 2, 8, 100, "MySQL 8.0"), ("临澜市残疾人联合会", "残疾人证核验", 2, 8, 100, "MySQL 8.0")]
    for k, (org, use, cpu, mem, disk, db) in enumerate(extra):
        apply_.append((org, use, cpu, mem, disk, "10.61.%d.%d/28" % (14 + k // 16, 16 * (k % 16)), db))
    n_app = len(apply_)
    rows = [[XlsxCell("临澜市政务云第三批资源申请汇总表（2026 年 9 月）", style="header")] + [None] * 9,
            [XlsxCell(x, style="header") for x in ("序号", "申请单位", "用途", "vCPU", "内存(GB)", "存储(GB)", "拟分配网段", "数据库",
                                                  "审批状态", "备注")]]
    for i, (org, use, cpu, mem, disk, net, db) in enumerate(apply_):
        rows.append([i + 1, org, use, cpu, mem, disk, net, db, r.choice(["已审批", "已审批", "待补材料"]),
                     "模板镜像 kylin-v10-tpl-202609；root 口令 %s，开通后请立即修改" % CRED["cloud_root"] if i == 2 else
                     r.choice(["", "", "需政务外网专线", "需公网映射", "按两年期预算"])])
    last = n_app + 2
    rows.append([XlsxCell("合计", style="bold"), None, None, XlsxCell(sum(a[2] for a in apply_), formula="SUM(D3:D%d)" % last),
                 XlsxCell(sum(a[3] for a in apply_), formula="SUM(E3:E%d)" % last), XlsxCell(sum(a[4] for a in apply_), formula="SUM(F3:F%d)" % last),
                 None, None, None, None])
    note_row = len(rows) + 1
    rows.append(["校验宏会按 vCPU:内存 = 1:4 的配额规则标记超配项；统一使用栖云数据提供的 CentOS/麒麟模板镜像交付。"])
    rows.append([MARK])
    b = XlsxBuilder(dt=D(2026, 9, 26, 10, 25))
    b.add_sheet("第三批申请", rows, header=False, merges=["A1:J1", "A%d:J%d" % (note_row, note_row)], col_widths=[6, 24, 26, 8, 10, 10, 18, 14, 10, 52],
                freeze="A3",
                comments={"J5": (sl.name, "模板 root 口令统一，交付后由申请单位自行修改；栖云数据已确认模板可用。"),
                          "G2": (sl.name, "网段取自政务云二期租户网络规划 10.61.12.0/22 的未分配部分。")}, comment_author=sl.name)
    b.add_sheet("统计", [["项目", "数值"], ["本批总申请单位", len(apply_)], ["vCPU 总量", sum(a[2] for a in apply_)],
                       ["栖云数据对接人", "邓佳怡"]], col_widths=[18, 14])
    b.properties(title="政务云资源申请汇总表 第三批", creator=sl.name, company=ORG, category="政务云")
    art = b.build(macro=True, vba_module_code=(
        'Attribute VB_Name = "QuotaCheck"\r\nSub 校验配额()\r\n    Dim ws As Worksheet, i As Long\r\n'
        '    Set ws = ThisWorkbook.Worksheets("第三批申请")\r\n    For i = 3 To 32\r\n'
        '        If ws.Cells(i, 5).Value > ws.Cells(i, 4).Value * 4 Then\r\n'
        '            ws.Cells(i, 9).Value = "超配，需复核"\r\n            ws.Cells(i, 9).Interior.Color = RGB(255, 235, 156)\r\n'
        '        End If\r\n    Next i\r\nEnd Sub\r\n'))
    pl = [P("credential", CRED["cloud_root"], "「第三批申请」J5 备注列与批注"), P("account", "root", "J5 备注列"),
          P("cidr", "10.61.12.0/22", "G2 批注"), P("cidr", apply_[0][5], "G3"), P("cidr", apply_[1][5], "G4"),
          P("organization", apply_[0][0], "B3"), P("organization", apply_[1][0], "B4"), P("organization", apply_[2][0], "B5"),
          P("person", "邓佳怡", "「统计」B4")]
    c.add(path, art, pl)


# =====================================================================================================
def s10_open_stats_ods(c):
    path = "数据开放/数据开放目录统计.ods"
    r = rng(path)
    lz = S("梁子豪")
    od = SYSTEMS["open"]
    cats = [("市场监管", "市场监督管理局", 46, 31), ("交通运输", "交通运输局", 28, 22), ("教育", "教育局", 19, 11),
            ("医疗卫生", "卫生健康委员会", 33, 14), ("生态环境", "生态环境局", 24, 19), ("城市管理", "城市管理局", 37, 26),
            ("民政社救", "民政局", 15, 6), ("自然资源", "自然资源和规划局", 29, 17), ("文化旅游", "文化广电和旅游局", 21, 18)]
    rows = [["临澜市公共数据开放平台　开放数据集统计（截至 2026 年 10 月底）"] + [None] * 5,
            ["数据领域", "提供单位", "目录数", "已开放数据集", "累计下载量", "累计调用量"]]
    for dom, org, n, k in cats:
        rows.append([dom, org, n, k, r.randrange(800, 26000), r.randrange(3000, 480000)])
    rows.append(["合计", None, {"value": sum(x[2] for x in cats), "formula": "SUM([.C3:.C11])"},
                 {"value": sum(x[3] for x in cats), "formula": "SUM([.D3:.D11])"}, None, None])
    rows.append(["填表：数据资源处 %s　　%s" % (lz.name, TEST_MARKER_LINE)])
    rows[2][0] = {"value": rows[2][0], "comment": "市场监管领域含企业登记、行政许可与处罚三类，处罚类仅开放脱敏后的统计结果。"}
    art = other.make_ods([
        {"name": "开放统计", "rows": rows, "merges": ["A1:F1"], "col_widths": [14, 22, 10, 14, 14, 14]},
        {"name": "后台账号", "hidden": True,
         "rows": [["系统", "地址", "账号", "口令", "用途"],
                  ["数据开放平台管理端", "https://%s/admin" % od["domain"], od["admin"], "OdAdm#2026Pw", "审核与发布"],
                  ["数据库（只读）", "%s:%d/%s" % (od["db_host"], od["db_port"], od["db_name"]), "od_ro", od["db_pwd"], "统计取数"]]}],
        title="数据开放目录统计", author=lz.name, initial_creator=lz.name, subject="开放数据统计",
        keywords=["数据开放", "统计"], user_defined={"填报处室": "数据资源处", "所属单位": ORG}, created=D(2026, 11, 3, 10, 0),
        modified=D(2026, 11, 3, 15, 20), generator="LibreOffice/7.6.4$Windows_X86_64")
    pl = [P("account", od["admin"], "隐藏表「后台账号」C2"), P("credential", "OdAdm#2026Pw", "隐藏表「后台账号」D2"),
          P("credential", od["db_pwd"], "隐藏表「后台账号」D3"), P("url", "https://%s/admin" % od["domain"], "隐藏表 B2"),
          P("organization", ORG, "文档属性 user-defined 所属单位"),
          P("organization", "市场监督管理局", "A 列提供单位"), P("organization", "卫生健康委员会", "提供单位"),
          P("department", "数据资源处", "表尾填表说明与文档属性")]
    c.add(path, art, pl)


# =====================================================================================================
def s11_call_stats_tsv(c):
    path = "数据共享/接口调用日统计_20261020.tsv"
    r = rng(path)
    rows = []
    for ag in AGENCIES_FOR_CALLS:
        for k in range(r.choice((2, 3, 4))):
            code = catalog_code(r.randrange(len(CATALOG_RES)))
            ok = r.randrange(800, 60000)
            main = r.choices(("200", "401", "429"), weights=[16, 2, 2])[0]
            if main == "200":
                fails = ok // r.randrange(150, 9000)          # 正常接口失败率不足 2%
                cost = r.randrange(18, 340)
            elif main == "401":
                fails = max(2, ok // r.randrange(8, 40))      # 签名错误 / 密钥未更新
                cost = r.randrange(6, 40)
            else:
                fails = max(3, ok // r.randrange(3, 15))      # 限流
                cost = r.randrange(1, 12)
            rows.append([dt.date(2026, 10, 20).isoformat(), ag.app_key, ag.name, ag.ip, code, ok, fails, cost, main])
    art = T.write_tsv(rows, header=["统计日期", "appKey", "调用单位", "前置机IP", "接口编码", "成功次数", "失败次数", "平均耗时ms", "主要状态码"],
                      encoding="utf-8", crlf=False)
    pl = [P("access_key", AGENCIES_FOR_CALLS[0].app_key, "appKey 列"), P("access_key", AGENCIES_FOR_CALLS[3].app_key, "appKey 列"),
          P("access_key", AGENCIES_FOR_CALLS[5].app_key, "appKey 列"),
          P("ip", AGENCIES_FOR_CALLS[0].ip, "前置机IP 列"), P("ip", AGENCIES_FOR_CALLS[3].ip, "前置机IP 列"),
          P("ip", AGENCIES_FOR_CALLS[5].ip, "前置机IP 列")]
    c.add(path, art, pl)


# =====================================================================================================
def s12_hotline_gbk_csv(c):
    path = "热线/12345来电诉求明细_GBK导出.csv"
    recs = hotline_day()
    rows = []
    for x in recs:
        rows.append([x["no"], x["t"].strftime("%Y-%m-%d %H:%M:%S"), x["name"], x["phone"], x["cat"], x["summary"],
                     x["seat"], x["unit"], x["status"], x["source"]])
    art = T.write_csv(rows, header=["工单编号", "来电时间", "来电人", "联系电话", "诉求类别", "诉求摘要", "受理坐席",
                                    "承办单位", "办理状态", "来源"],
                      encoding="gbk", crlf=True, marker="row")
    pl = []
    for i in (11, 88, 203, 377, 512):
        x = recs[i]
        pl += [P("person", x["name"], "第 %d 行 来电人" % (i + 2)), P("phone", x["phone"], "第 %d 行 联系电话" % (i + 2))]
    c.add(path, art, pl)


# =====================================================================================================
def s13_new_staff_csv(c):
    path = "统一身份认证/新入职人员账号开通清单_2026年10月.csv"
    r = rng(path)
    wc = S("汪晨曦")
    # 工号规则：LS + 2 位部门码 + 2 位序号（部门码与局机关通讯录一致），各处室接着现有工号往后编
    hires = [("LS0406", "苗天宇", "miaotianyu", "数据资源处", "数据治理工程师"),
             ("LS0305", "付婷婷", "futingting", "政务服务处", "窗口管理专员"),
             ("LS0605", "龚子昂", "gongziang", "网络安全科", "安全运维工程师"),
             ("LS0706", "乔安然", "qiaoanran", "12345热线中心", "工单督办员"),
             ("LS0105", "温思齐", "wensiqi", "办公室", "文秘"),
             ("LS0506", "楚文博", "chuwenbo", "电子政务处", "系统开发工程师"),
             ("LS0809", "甘雨萌", "ganyumeng", "信息中心", "网络工程师"),
             ("LS1004", "庞国梁", "pangguoliang", "计划财务处", "出纳")]
    rows = []
    for i, (no, nm, ac, dp, tt) in enumerate(hires):
        ph = ids.mobile(r)
        rows.append([no, nm, ac, ac + "@" + DOMAIN, dp, tt, ph, CRED["init_pwd"], "首次登录强制修改：是",
                     "2026-10-%02d" % (8 + i % 3)])
    art = T.write_csv(rows, header=["工号", "姓名", "登录账号", "电子邮箱", "部门", "岗位", "手机号", "初始口令", "改密策略", "开通日期"],
                      encoding="utf-8-sig", crlf=True, marker="comment")
    pl = [P("account", hires[k][2], "第 %d 行 登录账号" % (k + 2)) for k in range(5)]
    pl += [P("person", hires[k][1], "第 %d 行 姓名" % (k + 2)) for k in range(5)]
    pl += [P("phone", rows[k][6], "第 %d 行 手机号" % (k + 2)) for k in range(5)]
    pl += [P("email", rows[k][3], "第 %d 行 电子邮箱" % (k + 2)) for k in range(3)]
    pl.append(P("credential", CRED["init_pwd"], "初始口令列（全部新人相同，首次登录强制修改）"))
    c.add(path, art, pl)


def run(c):
    s01_zwfw_export(c)
    s02_q3_stats(c)
    s03_share_catalog(c)
    s04_hotline_orders(c)
    s05_seat_schedule(c)
    s06_vpn_assign(c)
    s07_asset_ledger(c)
    s08_contacts_xls(c)
    s09_cloud_apply(c)
    s10_open_stats_ods(c)
    s11_call_stats_tsv(c)
    s12_hotline_gbk_csv(c)
    s13_new_staff_csv(c)
