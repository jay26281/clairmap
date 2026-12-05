"""表格类：xlsx / xlsm / xls / et / ods，以及图示 vsdx / drawio（证券业务台账与拓扑）。"""
from __future__ import annotations

import datetime as _dt

from fmtkit import ids, xls
from fmtkit.drawio import make_drawio
from fmtkit.odf import make_ods
from fmtkit.ooxml.xlsx import XlsxBuilder, XlsxCell
from fmtkit.vsdx import make_vsdx

from ._util import MARK, P, dt

RISK_LV = ["C1 保守型", "C2 谨慎型", "C3 稳健型", "C4 积极型", "C5 激进型"]


def build(c, ctx):
    _fund_accounts(c, ctx)
    _account_ledger(c, ctx)
    _margin_params(c, ctx)
    _apikey_register(c, ctx)
    _eod_clear_xlsm(c, ctx)
    _colo_access(c, ctx)
    _risk_review(c, ctx)
    _commission_xls(c, ctx)
    _cutover_roster_et(c, ctx)
    _advisory_ods(c, ctx)
    _topology_vsdx(c, ctx)
    _mcast_drawio(c, ctx)


def _fund_accounts(c, ctx):
    rel = "运营管理/客户资金账户清单（2026-09-30）.xlsx"
    rng = c.rng(rel)
    rows = [["客户资金账户清单（截至 2026-09-30 日终，供新一代集中交易系统迁移核对）"] + [""] * 12,
            ["资金账号", "客户信息", "", "", "", "存管信息", "", "资金（元）", "", "业务权限", "", "", "备注"],
            ["", "客户号", "姓名", "证件号码", "手机号", "存管银行", "银行卡号", "资产总值", "可用资金", "风险等级",
             "两融", "期权", "联系地址电话"]]
    # 权限开通受风险等级约束（适当性自查口径：等级不匹配的仅少量案例）；资产用重尾分布；账号留有随机间隔
    recs = []
    seen = set()
    fund_no, cust_no = 10023417, 610000000
    while len(recs) < 540:
        n = ids.person_name(rng)
        if n in seen:
            continue
        seen.add(n)
        i = len(recs)
        bank = ctx.BANKS[0 if rng.random() < 0.53 else 1]
        birth = _dt.date(1955 + rng.randrange(45), 1 + rng.randrange(12), 1 + rng.randrange(28))
        idc = ids.id_card(rng, birth=birth)
        mob = ids.mobile(rng)
        card = ids.bank_card(rng, "622848" if bank["code"] == "LCB" else "621799")
        u = rng.random()
        total = round(2e4 * (400.0 ** u), 2)            # 2 万～800 万，重尾
        total = min(total, 8e6)
        avail = round(total * rng.uniform(0.02, 0.6), 2)
        roll = rng.random()
        if roll < 0.06:
            lvl = RISK_LV[0]
        elif roll < 0.22:
            lvl = RISK_LV[1]
        elif roll < 0.62:
            lvl = RISK_LV[2]
        elif roll < 0.88:
            lvl = RISK_LV[3]
        else:
            lvl = RISK_LV[4]
        margin = lvl in (RISK_LV[3], RISK_LV[4]) and rng.random() < 0.42
        if not margin and lvl == RISK_LV[2] and rng.random() < 0.012:
            margin = True                                # 少量等级不匹配案例（自查报告口径）
        opt = lvl in (RISK_LV[3], RISK_LV[4]) and rng.random() < 0.25
        if not opt and lvl == RISK_LV[2] and rng.random() < 0.008:
            opt = True
        fund_no += rng.randrange(37, 402)
        cust_no += rng.randrange(5, 46)
        fund = "3105%08d" % fund_no
        tel = ids.mobile(rng)
        recs.append((fund, n, idc, mob, card, tel))
        rows.append([fund, "C%09d" % cust_no, n, idc, mob, bank["name"], card,
                     XlsxCell(total, style="thousands"), XlsxCell(avail, style="thousands"), lvl,
                     "是" if margin else "否", "二级" if opt else "无", tel])
    n_lcb = sum(1 for r in rows[3:] if r[5] == ctx.BANKS[0]["name"])
    rows.append(["合计户数 540；本表仅用于迁移核对，核对完成后按《客户信息保护办法》销毁。" + MARK] + [""] * 12)
    b = XlsxBuilder(dt=dt(10, 1, 18, 20))
    b.add_sheet("资金账户", rows, merges=["A1:M1", "A2:A3", "B2:E2", "F2:G2", "H2:I2", "J2:L2"], hidden_cols=["M"],
                freeze="C4", col_widths={"D": 21, "E": 13, "G": 22, "M": 14})
    b.sheet("资金账户").comment("I17", "可用资金与旧柜台差 0.01 元，迁移组确认是利息尾差。", author="骆川")
    stats = [["存管银行", "户数"], [ctx.BANKS[0]["name"], n_lcb], [ctx.BANKS[1]["name"], 540 - n_lcb]]
    b.add_sheet("按存管银行统计", stats)
    b.properties(title="客户资金账户清单（迁移核对）", creator="冷静怡", last_modified_by="骆川",
                 company=ctx.ORG["full"], keywords="资金账户;迁移核对;" + MARK)
    art = b.build()
    pl = []
    for k, (fund, n, idc, mob, card, tel) in enumerate(recs[:30]):
        r = k + 4
        pl += [P("person", n, "资金账户!C%d" % r), P("id_card", idc, "资金账户!D%d" % r),
               P("phone", mob, "资金账户!E%d" % r)]
    pl += [P("bank_card", recs[k][4], "资金账户!G%d" % (k + 4)) for k in range(8)]
    pl += [P("phone", recs[k][5], "资金账户!M%d（隐藏列）" % (k + 4)) for k in range(4)]
    pl += [P("organization", ctx.BANKS[0]["name"], "按存管银行统计!A2")]
    c.add(rel, art, fmt="xlsx",
          scenario="运营管理部账户业务专员冷静怡 10 月 1 日为新柜台数据迁移核对导出的 540 户客户资金账户清单，"
                   "骆川复核时加了批注，联系电话列被隐藏",
          planted=pl, risks=["bulk_pii_exposure", "sensitive_hidden_content"],
          features=["large_table", "merged_cells", "multi_row_header", "hidden_column", "comment", "doc_properties"])


def _account_ledger(c, ctx):
    rel = "信息技术部/交易系统账号权限台账.xlsx"
    S = ctx.SYS
    rng = c.rng(rel)
    hdr = ["序号", "系统", "主机名", "IP 地址", "所在区域", "数据库 / 服务", "管理账号", "责任人", "厂商", "最近复核"]
    owners = {"jzjy": "闻晓舟", "rzrq": "闻晓舟", "opt": "岳峻", "hq": "聂一鸣", "bp": "庞朗", "otc": "尚文博",
              "tg": "尚文博", "app": "尚文博", "qapi": "晏子豪", "clear": "谷雨", "report": "滕浩然", "cg": "祁海",
              "sdx": "井佳", "dg": "滕浩然", "ad": "滕浩然", "bastion": "裘佳宁"}
    rows = [hdr]
    for i, s in enumerate(ctx.SYSTEMS):
        rows.append([i + 1, s["name"], s["host"], s["ip"], s["zone"], s["db"], s["admin"], owners[s["key"]],
                     s["vendor"], "2026-08-%02d" % (3 + i)])
    extra = [("报盘机 %d（东港所）" % k, "bp-dg%02d" % k, "10.51.60.%d" % (10 + k), "托管机房", "交易单元", "bpuser", "庞朗",
              "恒朔金融") for k in range(1, 5)] + \
            [("报盘机 %d（南湾所）" % k, "bp-nw%02d" % k, "10.51.60.%d" % (20 + k), "托管机房", "交易单元", "bpuser",
              "庞朗", "恒朔金融") for k in range(1, 3)] + \
            [("托管服务器 KVM-%02d" % k, "colo-kvm%02d" % k, "10.51.60.%d" % (200 + k), "托管机房", "带外管理", "admin",
              "庞朗", "东港数据中心") for k in range(1, 7)] + \
            [("核心交换机", ctx.DEVICES["core"]["name"], ctx.DEVICES["core"]["ip"], "核心区", "—", "netadmin", "沈若溪", "—"),
             ("托管机房低延时交换机", ctx.DEVICES["colo_sw"]["name"], ctx.DEVICES["colo_sw"]["ip"], "托管机房", "—",
              "netops", "沈若溪", "澜岳网络"),
             ("交易所专线路由器", ctx.DEVICES["exr"]["name"], ctx.DEVICES["exr"]["ip"], "报盘区", "—", "netops",
              "沈若溪", "澜岳网络"),
             ("互联网防火墙", ctx.DEVICES["fw"]["name"], ctx.DEVICES["fw"]["ip"], "应用区边界", "—", "admin", "裘佳宁", "—")]
    for j, e in enumerate(extra):
        rows.append([len(rows)] + list(e) + ["2026-08-%02d" % (20 + j % 6)])
    pw_rows = [["主机名", "账号", "口令", "备注"]]
    for s in ctx.SYSTEMS:
        pw_rows.append([s["host"], s["admin"], s["pw"], "与厂商共用" if s["vendor"] != "—" else ""])
    pw_rows += [["colo-kvm01～06", "admin", ctx.PW["kvm"], "出厂口令未改"],
                ["全部交换机 / 路由器", "netops", ctx.PW["net"], "本地应急账号"],
                ["营业部柜台终端", "guitai", "Gt123456", "自动登录脚本"]]
    ak, sk = ids.aws_example_keys()
    tak, tsk = ids.tencent_keys(rng)
    key_rows = [["用途", "AccessKey ID", "AccessKey Secret", "负责人"],
                ["App 行情图片 CDN 回源（对象存储）", tak, tsk, "尚文博"],
                ["监管报送归档备份（试点上云）", ak, sk, "滕浩然"],
                ["量化网关运维 API", S["qapi"]["admin"], S["qapi"]["pw"], "晏子豪"]]
    b = XlsxBuilder(dt=dt(8, 31, 17))
    b.add_sheet("交易与报盘系统", rows, freeze="C2",
                comments={"G2": ("裘佳宁", "jzjy_app 多个批处理程序共用，改口令需要厂商重新部署。"),
                          "G16": ("滕浩然", "域管理员口令本季度已改：%s" % S["ad"]["pw"])})
    b.add_sheet("特权口令", pw_rows, state="hidden")
    b.add_sheet("上云及网关密钥", key_rows, state="veryHidden")
    b.properties(title="交易系统账号权限台账", creator="裘佳宁", last_modified_by="滕浩然", company=ctx.ORG["full"],
                 keywords="账号台账;" + MARK, description="仅限信息技术部内部使用")
    art = b.build()
    pl = [P("credential", s["pw"], "特权口令!C%d（隐藏表）" % (i + 2), "%s 管理口令" % s["name"])
          for i, s in enumerate(ctx.SYSTEMS)]
    pl += [P("account", s["admin"], "交易与报盘系统!G%d" % (i + 2)) for i, s in enumerate(ctx.SYSTEMS[:8])]
    pl += [P("host", s["host"], "交易与报盘系统!C%d" % (i + 2)) for i, s in enumerate(ctx.SYSTEMS[:6])]
    pl += [P("business_system", s["name"], "交易与报盘系统!B%d" % (i + 2)) for i, s in enumerate(ctx.SYSTEMS[:6])]
    pl += [P("access_key", tak, "上云及网关密钥!B2（深度隐藏表）"), P("access_key", tsk, "上云及网关密钥!C2（深度隐藏表）"),
           P("access_key", ak, "上云及网关密钥!B3（深度隐藏表）"), P("access_key", sk, "上云及网关密钥!C3（深度隐藏表）"),
           P("credential", ctx.PW["kvm"], "特权口令!C18（隐藏表）", "托管机房 KVM 出厂口令"),
           P("credential", ctx.PW["net"], "特权口令!C19（隐藏表）", "网络设备 netops 口令"),
           P("credential", "Gt123456", "特权口令!C20（隐藏表）", "营业部柜台终端自动登录口令")]
    c.add(rel, art, fmt="xlsx",
          scenario="信息安全工程师裘佳宁维护、滕浩然 8 月底复核的交易系统账号权限台账，口令放在隐藏表，云密钥放在"
                   "深度隐藏表，切换前的权限梳理就是基于这份表",
          planted=pl, risks=["plaintext_credential", "privileged_account_exposure", "sensitive_hidden_content",
                             "password_reuse", "default_or_weak_password"],
          features=["hidden_sheet", "very_hidden_sheet", "comment", "doc_properties"])


def _margin_params(c, ctx):
    rel = "风险管理/两融担保证券折算率与集中度参数表（2026Q3）.xlsx"
    rng = c.rng(rel)
    names = ["澄江电力", "滨湖银行", "观澜科技", "临港物流", "鹭洲医药", "东港港务", "南湾地产", "澄州水务", "湖光新材",
             "金岸半导体", "青石软件", "远帆汽车", "云栖食品", "沧浪传媒", "启明光电", "松涛化工", "北辰矿业", "晴川证券",
             "白鹭航运", "长岭建工"]
    rows = [["证券代码", "证券简称", "市场", "近20日涨幅", "市盈率", "原折算率", "新折算率", "融资保证金比例",
             "单票集中度上限", "调整原因"]]
    for k in range(42):
        nm = names[k % len(names)] + ("" if k < len(names) else ("B" if k < 40 else "转债"))
        up = round(rng.uniform(-12, 120), 1)
        pe = round(rng.uniform(8, 420), 1)
        new = 0.3 if (up > 80 or pe > 300) else 0.5
        rows.append(["%06d" % (600100 + k * 37 if k % 2 == 0 else 1200 + k * 29), nm, "东港所" if k % 2 == 0 else "南湾所",
                     "%.1f%%" % up, pe, "50%", "%d%%" % int(new * 100), "100%", "30%" if new < 0.5 else "50%",
                     "涨幅超 80%" if up > 80 else ("市盈率超 300 倍" if pe > 300 else "维持")])
    rows.append(["说明：以下隐藏行为参数导入脚本的运行记录，请勿删除。"] + [""] * 9)
    start = len(rows) + 1
    S = ctx.SYS["rzrq"]
    notes = [("导入脚本", "sqlplus %s/%s@RZRQDB @import_haircut.sql" % (S["admin"], S["pw"])),
             ("导入时间", "2026-07-24 16:42:10，导入 42 条，复核人 关一帆"),
             ("回退脚本", "sqlplus %s/%s@RZRQDB @rollback_haircut_0724.sql" % (S["admin"], S["pw"]))]
    for a, bb in notes:
        rows.append([a, bb] + [""] * 8)
    b = XlsxBuilder(dt=dt(7, 24, 17))
    b.add_sheet("折算率参数", rows, hidden_rows=list(range(start, start + len(notes))), freeze="C2")
    b.add_sheet("阈值", [["参数", "值"], ["预警线", "150%"], ["追保线", "135%"], ["提取线", "300%"]])
    b.properties(title="两融担保证券折算率参数表", creator="饶思齐", company=ctx.ORG["full"], keywords="两融;折算率;" + MARK)
    art = b.build()
    c.add(rel, art, fmt="xlsx",
          scenario="两融风控岗饶思齐 7 月 24 日整理的三季度担保证券折算率与集中度参数表，参数导入命令连同风控库口令"
                   "藏在表尾隐藏行里",
          planted=[P("credential", S["pw"], "折算率参数 隐藏行 %d" % start, "融资融券风控库口令"),
                   P("account", S["admin"], "折算率参数 隐藏行 %d" % start),
                   P("connection_string", "%s/%s@RZRQDB" % (S["admin"], S["pw"]), "折算率参数 隐藏行 %d" % start),
                   P("person", "关一帆", "折算率参数 隐藏行 %d" % (start + 1)),
                   P("person", "饶思齐", "文档属性 creator")],
          risks=["plaintext_credential", "sensitive_hidden_content", "password_reuse", "privileged_account_exposure"],
          features=["hidden_row", "doc_properties"])


def _apikey_register(c, ctx):
    rel = "机构业务/量化客户API Key发放记录（2026）.xlsx"
    rng = c.rng(rel)
    rows = [["2026 年量化客户 API Key 发放记录（一户一行，开通日期按时间排序）"] + [""] * 9,
            ["序号", "客户", "资金账号", "API Key", "Secret（前 8 位）", "出口地址", "开通日期", "客户经理", "状态",
             "完整 Secret"]]
    # 33 家其余机构客户：一户一个出口地址（托管机房出口段 203.0.113.48-80），按开通日期先后插入
    others = []
    other_names = ["临渊投资", "听涛资管", "揽月基金", "望舒私募", "青崖量化", "沧屿资管", "枫桥私募", "鹿鸣投资",
                   "白泽资本", "云岫量化", "观澜投资", "鹤鸣资产", "竹溪量化", "星阑私募", "曲水资管", "燕山投资",
                   "长庚量化", "芳洲资本", "疏影私募", "兰台资管", "赤湾量化", "翠微投资", "鹤洲资产", "汀洲量化",
                   "泊安私募", "潮声资管", "屿见投资", "栖梧量化", "眠云资本", "枕流私募", "拾贝资管", "闻莺投资",
                   "探骊量化"]
    manners = ["韶华", "申屠岩", "魏博文", "鲍欣妍"]
    d = _dt.date(2026, 1, 6)
    for k in range(33):
        while d.weekday() >= 5 or (d.month == 2 and 15 <= d.day <= 18) or (d.month == 10 and d.day == 1):
            d += _dt.timedelta(days=1)
        others.append((other_names[k], "8801%08d" % (2010015 + k * 507 + rng.randrange(500)),
                       "203.0.113.%d" % (48 + k), d.isoformat(),
                       "停用" if k in (9, 22) else "生效", manners[rng.randrange(len(manners))]))
        d += _dt.timedelta(days=rng.randrange(4, 12))
    # 合并为按开通日期排序的 37 行（澄泉两个账户两行），机构客户共 37 家
    allrows = [("澄泉量化投资管理有限公司", ctx.QUANT_CLIENTS[0]["fund_acct_first"], "203.0.113.41",
                "2025-11-24", "生效", "韶华"),
               ("北冥私募基金管理有限公司", ctx.QUANT_CLIENTS[1]["fund_acct"], ctx.QUANT_CLIENTS[1]["egress"][0],
                "2026-01-15", "生效", "申屠岩"),
               ("衡石资产管理有限公司", ctx.QUANT_CLIENTS[2]["fund_acct"], ctx.QUANT_CLIENTS[2]["egress"][0],
                "2026-03-06", "生效", "韶华"),
               ("砚池投资合伙企业（有限合伙）", ctx.QUANT_CLIENTS[3]["fund_acct"], ctx.QUANT_CLIENTS[3]["egress"][0],
                "2026-04-22", "生效", "申屠岩"),
               ("澄泉量化投资管理有限公司", ctx.QUANT_CLIENTS[0]["fund_acct"],
                "、".join(ctx.QUANT_CLIENTS[0]["egress"]), "2026-09-08", "生效", "韶华")] + \
              [(n, f, ip, dd, st, m) for (n, f, ip, dd, st, m) in others]
    allrows.sort(key=lambda r: r[3])
    pl = []
    keyidx = []
    for k, (nm, fa, ip, dd, st, mn) in enumerate(allrows):
        key = "CGQ-" + "".join(rng.choice("ABCDEFGHJKLMNPQRSTUVWXYZ23456789") for _ in range(16))
        sec = "".join(rng.choice("abcdef0123456789") for _ in range(40))
        rows.append([k + 1, nm, fa, key, sec[:8], ip, dd, mn, st, sec])
        if nm in ("澄泉量化投资管理有限公司", "北冥私募基金管理有限公司", "衡石资产管理有限公司",
                  "砚池投资合伙企业（有限合伙）") and st == "生效":
            keyidx.append(k)
    for k in keyidx[:4]:
        sec = rows[k + 2][9]
        pl += [P("access_key", rows[k + 2][3], "发放记录!D%d" % (k + 3)),
               P("access_key", sec, "发放记录!J%d（隐藏列）" % (k + 3))]
    b = XlsxBuilder(dt=dt(10, 10, 11))
    b.add_sheet("发放记录", rows, merges=["A1:J1"], hidden_cols=["J"], freeze="C3")
    b.properties(title="量化客户 API Key 发放记录", creator="晏子豪", company=ctx.ORG["full"], keywords="API Key;" + MARK)
    art = b.build()
    pl += [P("ip", rows[2][5], "发放记录!F3"),
           P("person", rows[2][7], "发放记录!H3"), P("organization", "澄泉量化", "发放记录!B3")]
    c.add(rel, art, fmt="xlsx",
          scenario="量化接入开发晏子豪维护的 2026 年量化客户 API Key 发放记录，一户一行、出口地址不重复、按开通日期排序，"
                   "表面只显示 Secret 前 8 位，完整 Secret 放在被隐藏的最后一列",
          planted=pl, risks=["plaintext_credential", "sensitive_hidden_content"],
          features=["hidden_column", "merged_cells", "doc_properties"])


def _eod_clear_xlsm(c, ctx):
    rel = "清算托管/日终清算核对（2026年9月）.xlsm"
    rng = c.rng(rel)
    rows = [["交易日", "成交笔数", "成交金额（亿元）", "交收资金（亿元）", "清算耗时（分钟）", "差异笔数", "核对人", "复核人"]]
    # 仅 9 月的 21 个交易日（周末与 9 月 25 日中秋休市日不出日终清算数据）
    d = _dt.date(2026, 9, 1)
    k = 0
    while d.month == 9:
        if d.weekday() < 5 and d != _dt.date(2026, 9, 25):
            n = 3_100_000 + rng.randrange(1_900_000)
            rows.append([d, n, round(n * rng.uniform(0.00008, 0.00012), 2), round(rng.uniform(-18, 18), 2),
                         160 + rng.randrange(80), 0 if rng.random() > 0.12 else rng.randrange(1, 4),
                         ["谷雨", "巫梓萱"][k % 2], "冉嘉禾"])
            k += 1
        d += _dt.timedelta(days=1)
    days_rows = rows[1:]
    rows.append(["说明：差异笔数非 0 的交易日须附差异说明，见清算批处理日志。", "", "", "", "", "", "", ""])
    # 周度小计（月末汇总核对用）
    rows.append(["9 月周度小计（自然周）", "成交笔数合计", "差异笔数合计", "平均清算耗时（分钟）", "", "", "", ""])
    wk_start = _dt.date(2026, 8, 31)                     # 8 月 31 日所在周周一
    while wk_start < _dt.date(2026, 9, 30):
        wk_end = wk_start + _dt.timedelta(days=6)
        bucket = [r for r in days_rows if isinstance(r[0], _dt.date) and wk_start <= r[0] <= wk_end]
        if bucket:
            nb = sum(r[1] for r in bucket)
            rows.append(["%02d-%02d～%02d-%02d" % (wk_start.month, wk_start.day, wk_end.month, wk_end.day),
                         nb, sum(r[5] for r in bucket),
                         round(sum(r[4] for r in bucket) / len(bucket), 1), "", "", "", ""])
        wk_start += _dt.timedelta(days=7)
    rows.append(["9 月全月合计（21 个交易日）", sum(r[1] for r in days_rows), sum(r[5] for r in days_rows),
                 round(sum(r[4] for r in days_rows) / len(days_rows), 1), "", "", "", ""])
    b = XlsxBuilder(dt=dt(10, 9, 17))
    b.add_sheet("日终核对", rows, freeze="A2")
    b.add_sheet("参数", [["项目", "值"], ["清算库", "%s / %s" % (ctx.SYS["clear"]["host"], ctx.SYS["clear"]["ip"])],
                       ["批处理账号", ctx.SYS["clear"]["admin"]]])
    b.define_name("清算耗时上限", "参数!$B$5", comment="清算耗时超过 240 分钟须报告")
    b.properties(title="日终清算核对", creator="谷雨", company=ctx.ORG["full"], keywords="清算;核对;" + MARK)
    vba = ("Attribute VB_Name = \"Module1\"\n"
           "' 日终清算核对：统计当月差异笔数与平均清算耗时（虚构测试宏）\n"
           "Sub MonthSummary()\n"
           "    Dim ws As Worksheet: Set ws = Worksheets(\"日终核对\")\n"
           "    ws.Range(\"J1\").Value = Application.WorksheetFunction.Sum(ws.Range(\"F2:F32\"))\n"
           "    ws.Range(\"J2\").Value = Application.WorksheetFunction.Average(ws.Range(\"E2:E32\"))\n"
           "End Sub\n")
    art = b.build(macro=True, vba_module_code=vba)
    c.add(rel, art, fmt="xlsm",
          scenario="清算托管部清算岗谷雨每月汇总的日终清算核对工作簿，宏按月统计差异笔数和平均清算耗时，"
                   "用于评估旧柜台清算性能",
          planted=[P("person", "谷雨", "日终核对 核对人列"), P("person", "巫梓萱", "日终核对 核对人列"),
                   P("person", "冉嘉禾", "日终核对 复核人列"), P("ip", ctx.SYS["clear"]["ip"], "参数!B2"),
                   P("account", ctx.SYS["clear"]["admin"], "参数!B3"), P("host", ctx.SYS["clear"]["host"], "参数!B2")],
          risks=[], features=["macro_flag", "doc_properties"])


def _colo_access(c, ctx):
    rel = "办公室/东港托管机房出入登记（2026年10月）.xlsx"
    rng = c.rng(rel)
    V = ctx.VENDOR
    visitors = [(p["name"], p["id_card"], p["mobile"], "澄观证券 " + p["dept"]) for p in
                [ctx.person(n) for n in ("庞朗", "沈若溪", "岳峻", "聂一鸣", "晏子豪")]]
    for v in ("恒朔金融", "澜岳网络"):
        for _ in range(3):
            visitors.append((ids.person_name(rng), ids.id_card(rng), ids.mobile(rng), V[v]["name"]))
    for cl in ctx.QUANT_CLIENTS:
        visitors.append((cl["contact"], cl["id_card"], cl["mobile"], cl["name"]))
    rows = [["日期", "姓名", "证件号码", "手机", "单位", "进入时间", "离开时间", "机柜", "事由", "陪同人"]]
    entries = []
    for k in range(48):
        v = visitors[rng.randrange(len(visitors))]
        day = rng.randrange(8, 29)                       # 10 月 8—28 日，出场顺序按时间排序
        enter = "%02d:%02d" % (rng.randrange(8, 18), rng.randrange(60))
        leave_h = min(19, int(enter[:2]) + rng.randrange(1, 6))
        entries.append((day, enter, "2026-10-%02d" % day, v, enter,
                        "%02d:%02d" % (leave_h, rng.randrange(60)), ["B07", "B08"][rng.randrange(2)],
                        ["报盘机上架", "专线跳线", "托管服务器巡检", "切换前硬件检查", "客户服务器上架"][rng.randrange(5)],
                        "庞朗" if rng.random() < 0.6 else "沈若溪"))
    entries.sort(key=lambda e: (e[2], e[1]))
    for e in entries:
        rows.append([e[2], e[3][0], e[3][1], e[3][2], e[3][3], e[4], e[5], e[6], e[7], e[8]])
    links = {"A51": ("\\\\fs01.corp.chengguan-sec.example\\办公室\\托管机房\\出入证件扫描\\", "证件扫描目录")}
    rows += [[""], ["证件扫描目录（办公室共享）"]]
    b = XlsxBuilder(dt=dt(10, 31, 17))
    b.add_sheet("出入登记", rows, hyperlinks=links, freeze="C2")
    b.add_sheet("授权人员", [["单位", "姓名", "授权期限"]] + [[v[3], v[0], "2026-12-31"] for v in visitors])
    b.properties(title="托管机房出入登记", creator="言欢", company=ctx.ORG["full"], keywords="托管机房;出入;" + MARK)
    art = b.build()
    pl = []
    for k in range(12):
        v = entries[k][3]
        pl += [P("person", v[0], "出入登记!B%d" % (k + 2)), P("id_card", v[1], "出入登记!C%d" % (k + 2))]
    pl += [P("phone", entries[k][3][2], "出入登记!D%d" % (k + 2)) for k in range(6)]
    pl += [P("organization", V["澜岳网络"]["name"], "出入登记 单位列"),
           P("url", "\\\\fs01.corp.chengguan-sec.example\\办公室\\托管机房\\出入证件扫描\\", "出入登记!A51 超链接（UNC）")]
    c.add(rel, art, fmt="xlsx",
          scenario="办公室行政专员言欢汇总的 10 月东港托管机房出入登记，切换前后厂商和量化客户频繁进出，"
                   "授权人员表覆盖全部 19 名进出人员，表尾链接到办公室共享盘的证件扫描目录",
          planted=pl, risks=["bulk_pii_exposure", "external_reference_honeytoken"],
          features=["unc_path", "doc_properties"])


def _risk_review(c, ctx):
    rel = "合规法务/客户风险测评到期复核清单（2026年11月）.xlsx"
    rng = c.rng(rel)
    rows = [["客户号", "姓名", "证件号码", "手机", "营业部", "原测评等级", "测评日期", "到期日", "持有高风险产品", "复核结果"]]
    keep = []
    for k in range(64):
        n = ids.person_name(rng)
        idc = ids.id_card(rng)
        mob = ids.mobile(rng)
        keep.append((n, idc, mob))
        dd = _dt.date(2024, 11, 1) + _dt.timedelta(days=k * 3)
        rows.append(["C%09d" % (610004000 + k * 211), n, idc, mob, ctx.BRANCHES[k % len(ctx.BRANCHES)] + "营业部",
                     RISK_LV[1 + k % 4], dd, dd.replace(year=dd.year + 2),
                     ["R4 私募", "股票期权", "融资融券", "无"][k % 4],
                     ["已重测", "待联系", "客户拒绝重测，已限制新增"][k % 3]])
    b = XlsxBuilder(dt=dt(11, 5, 10))
    b.add_sheet("到期复核", rows, freeze="C2", comments={"J4": ("井佳", "客户三次电话未接通，已发短信。")})
    b.properties(title="客户风险测评到期复核清单", creator="井佳", company=ctx.ORG["full"], keywords="适当性;复核;" + MARK)
    art = b.build()
    pl = []
    for k in range(10):
        pl += [P("person", keep[k][0], "到期复核!B%d" % (k + 2)), P("id_card", keep[k][1], "到期复核!C%d" % (k + 2)),
               P("phone", keep[k][2], "到期复核!D%d" % (k + 2))]
    c.add(rel, art, fmt="xlsx",
          scenario="合规法务部井佳 11 月初从适当性管理系统导出、分发给各营业部的风险测评到期复核清单，含 64 名客户证件号",
          planted=pl, risks=["bulk_pii_exposure"], features=["comment", "doc_properties"])


def _commission_xls(c, ctx):
    rel = "经纪业务/2025年度营业部佣金与经纪人提成结算明细.xls"
    rng = c.rng(rel)
    rows = [["营业部", "经纪人", "身份证号", "提成账号", "股基成交额（亿元）", "净佣金（万元）", "提成比例", "提成金额（元）"]]
    keep = []
    for k in range(40):
        n = ids.person_name(rng)
        idc = ids.id_card(rng)
        card = ids.bank_card(rng, "622848")
        vol = round(rng.uniform(0.8, 42.0), 2)
        net = round(vol * rng.uniform(1.6, 2.6), 2)
        keep.append((n, idc, card))
        rows.append([ctx.BRANCHES[k % len(ctx.BRANCHES)] + "营业部", n, idc, card, vol, net, "35%", round(net * 3500, 2)])
    art = xls.xls_workbook(sheets=[{"name": "提成明细", "rows": rows, "bold_rows": [0], "col_widths": {2: 22, 3: 24}}],
                           title="2025年度经纪人提成结算明细", author="荀悦", company=ctx.ORG["full"], dt=dt(1, 20, 10))
    pl = [P("person", keep[k][0], "提成明细 B%d" % (k + 2)) for k in range(5)]
    pl += [P("id_card", keep[k][1], "提成明细 C%d" % (k + 2)) for k in range(5)]
    pl += [P("bank_card", keep[k][2], "提成明细 D%d" % (k + 2)) for k in range(5)]
    c.add(rel, art, fmt="xls",
          scenario="经纪业务总部柜台业务主管荀悦 1 月用旧版 Excel 格式导出的 2025 年度经纪人提成结算明细，"
                   "含经纪人身份证号和提成收款卡号",
          planted=pl, risks=["bulk_pii_exposure"], features=["doc_properties"])


def _cutover_roster_et(c, ctx):
    rel = "信息技术部/切换周末值班排班表（10月16日-20日）.et"
    names = ["岳峻", "闻晓舟", "聂一鸣", "沈若溪", "庞朗", "裘佳宁", "尚文博", "晏子豪", "司马蕾", "滕浩然", "卞宇航"]
    rows = [["日期", "时段", "岗位", "值班人", "手机", "备岗"]]
    days = ["10-16（周五）", "10-17（周六）", "10-18（周日）", "10-19（周一）", "10-20（周二）"]
    posts = ["数据库", "报盘与网络", "行情", "应用", "安全与桌面", "测试验证"]
    for i, d in enumerate(days):
        for j, ts in enumerate(["08:00-20:00", "20:00-08:00"]):
            for k in range(3):
                p = ctx.person(names[(i * 6 + j * 3 + k) % len(names)])
                rows.append([d, ts, posts[(i + j + k) % len(posts)], p["name"], p["mobile"],
                             names[(i * 6 + j * 3 + k + 4) % len(names)]])
    art = xls.et_workbook(sheets=[{"name": "切换值班", "rows": rows, "bold_rows": [0]}], title="切换周末值班排班表",
                          author="岳峻", company=ctx.ORG["full"], dt=dt(10, 12, 16))
    used = sorted({r[3] for r in rows[1:]})
    c.add(rel, art, fmt="et",
          scenario="岳峻 10 月 12 日用 WPS 表格排的切换周末信息技术部值班表，发到切换指挥部群，含每个人的手机号",
          planted=[P("person", n, "切换值班 值班人列") for n in used[:6]] +
                  [P("phone", ctx.person(n)["mobile"], "切换值班 手机列") for n in used[:6]],
          risks=["bulk_pii_exposure"], features=["doc_properties"])


def _advisory_ods(c, ctx):
    rel = "财富管理/投顾签约客户服务记录（LibreOffice导出）.ods"
    rng = c.rng(rel)
    rows = [["投顾签约客户服务记录（2026 年三季度）", "", "", "", "", ""],
            ["服务日期", "客户号", "客户姓名", "服务方式", "服务内容", "投资顾问"]]
    keep = []
    for k in range(36):
        n = ids.person_name(rng)
        keep.append(n)
        rows.append(["2026-%02d-%02d" % (7 + k // 12, 1 + (k * 2) % 28), "C%09d" % (610020000 + k * 37), n,
                     ["电话", "App 消息", "面谈", "视频"][k % 4],
                     ["组合调仓提示", "市场周报解读", "风险测评到期提醒", "可转债配置建议", "持仓诊断"][k % 5],
                     ["夏侯晴", "钟离安"][k % 2]])
    rows.append(["说明：投顾平台后台管理账号 tg_app，口令 %s，导出数据请于月底删除。" % ctx.PW["tg"], "", "", "", "", ""])
    sheets = [{"name": "服务记录", "rows": rows, "merges": [(0, 0, 0, 5)]},
              {"name": "投诉跟进", "rows": [["日期", "客户姓名", "投诉内容", "处理人"],
                                         ["2026-08-14", keep[3], "调仓提示晚于市场异动", "夏侯晴"],
                                         ["2026-09-02", keep[8], "组合回撤超过预期", "柏雨桐"]], "hidden": True}]
    art = make_ods(sheets, title="投顾签约客户服务记录", author="夏侯晴", created=dt(10, 8, 16))
    c.add(rel, art, fmt="ods",
          scenario="财富管理部投资顾问夏侯晴用 LibreOffice 维护的三季度投顾服务记录，表尾写着投顾平台后台口令，"
                   "投诉跟进表被隐藏",
          planted=[P("credential", ctx.PW["tg"], "服务记录 表尾说明", "投顾平台后台口令"),
                   P("account", "tg_app", "服务记录 表尾说明"), P("person", keep[0], "服务记录!C3"),
                   P("person", keep[3], "投诉跟进（隐藏表）"), P("person", "柏雨桐", "投诉跟进（隐藏表）")],
          risks=["plaintext_credential", "sensitive_hidden_content", "password_reuse"],
          features=["merged_cells", "hidden_sheet", "doc_properties"])


def _topology_nodes(ctx):
    DV, S, N = ctx.DEVICES, ctx.SYS, ctx.NET
    nodes = [
        {"id": "inet", "label": "互联网出口\n%s" % N["internet"], "shape": "ellipse"},
        {"id": "fw", "label": "%s\n%s / %s" % (DV["fw"]["name"], DV["fw"]["ip"], DV["fw"]["wan"])},
        {"id": "app", "label": "应用区\n%s" % N["app"], "shape": "zone"},
        {"id": "core", "label": "%s\n%s" % (DV["core"]["name"], DV["core"]["ip"]), "props": {"SNMP": ctx.PW["snmp_rw"]}},
        {"id": "jzjy", "label": "集中交易主库\n%s %s" % (S["jzjy"]["host"], S["jzjy"]["ip"])},
        {"id": "hq", "label": "行情网关\n%s 组播 %s" % (S["hq"]["ip"], N["mcast"])},
        {"id": "bp", "label": "报盘网关\n%s" % S["bp"]["ip"]},
        {"id": "exr", "label": "%s\n%s → 交易所 198.51.100.65" % (DV["exr"]["name"], DV["exr"]["wan"])},
        {"id": "colo", "label": "%s\n%s" % (DV["colo_sw"]["name"], DV["colo_sw"]["ip"]),
         "props": {"机房": "东港托管 B07/B08"}},
        {"id": "dr", "label": "临江同城灾备\n%s" % N["dr"], "shape": "zone"},
    ]
    edges = [("inet", "fw"), ("fw", "app"), ("app", "core"), ("core", "jzjy"), ("core", "hq"), ("core", "bp"),
             ("bp", "exr"), ("exr", "colo"), ("colo", "hq"), ("core", "dr")]
    return nodes, [{"source": a, "target": b, "arrow": b == "exr"} for a, b in edges]


def _topology_vsdx(c, ctx):
    rel = "网络拓扑/交易网络总体拓扑（2026Q3）.vsdx"
    nodes, edges = _topology_nodes(ctx)
    art = make_vsdx(nodes, edges, name="交易网络", title="澄观证券交易网络总体拓扑", author="沈若溪",
                    company=ctx.ORG["full"], created=dt(9, 15, 11))
    DV = ctx.DEVICES
    c.add(rel, art, fmt="vsdx",
          scenario="网络工程师沈若溪为切换评审更新的交易网络总体拓扑 Visio 图，核心交换机形状数据里带着 SNMP 写团体名",
          planted=[P("credential", ctx.PW["snmp_rw"], "核心交换机形状数据 SNMP", "SNMP 读写团体名"),
                   P("ip", DV["fw"]["wan"], "防火墙形状"), P("ip", DV["exr"]["wan"], "专线路由器形状"),
                   P("ip", "198.51.100.65", "专线路由器形状"), P("cidr", ctx.NET["internet"], "互联网出口形状"),
                   P("host", DV["core"]["name"], "核心交换机形状"), P("cidr", ctx.NET["mcast"], "行情网关形状")],
          risks=["plaintext_credential"], features=["doc_properties"])


def _mcast_drawio(c, ctx):
    rel = "网络拓扑/行情组播与报盘链路示意.drawio"
    S = ctx.SYS
    pages = [
        {"name": "行情组播", "nodes": [
            {"id": "src", "label": "交易所行情源\n托管机房接收 10.51.60.31", "shape": "ellipse"},
            {"id": "gw", "label": "行情网关 hq-gw01\n%s" % S["hq"]["ip"],
             "props": {"管理账号": S["hq"]["admin"], "管理口令": S["hq"]["pw"]}},
            {"id": "l1", "label": "L1 快照\n%s" % ctx.NET["mcast_l1"], "shape": "zone"},
            {"id": "l2", "label": "L2 逐笔\n%s" % ctx.NET["mcast_l2"], "shape": "zone"},
            {"id": "sub", "label": "订阅方：风控 / 两融盯市 / 投顾 / App / 量化网关"}],
         "edges": [{"source": "src", "target": "gw"}, {"source": "gw", "target": "l1"},
                   {"source": "gw", "target": "l2"}, {"source": "l1", "target": "sub"}, {"source": "l2", "target": "sub"}]},
        {"name": "报盘链路", "nodes": [
            {"id": "bp", "label": "报盘网关\n%s" % S["bp"]["ip"]},
            {"id": "exr", "label": "交易所专线路由器\n%s" % ctx.DEVICES["exr"]["wan"]},
            {"id": "ex", "label": "东港所交易网关\n198.51.100.70", "shape": "ellipse"}],
         "edges": [{"source": "bp", "target": "exr", "label": "交易单元 0D0217/0D0218"},
                   {"source": "exr", "target": "ex", "label": "专线 A/B"}]},
    ]
    art = make_drawio(pages=pages, dt=dt(5, 18, 14))
    c.add(rel, art, fmt="drawio",
          scenario="行情组聂一鸣 5 月画的行情组播与报盘链路示意图（draw.io），行情网关节点属性里留着管理口令",
          planted=[P("credential", S["hq"]["pw"], "行情网关节点属性 管理口令", "行情网关 hqadmin 口令"),
                   P("account", S["hq"]["admin"], "行情网关节点属性"), P("cidr", ctx.NET["mcast_l1"], "L1 快照节点"),
                   P("ip", "198.51.100.70", "报盘链路页 交易网关"), P("ip", S["bp"]["ip"], "报盘链路页")],
          risks=["plaintext_credential", "password_reuse"], features=[])
