"""表格类：xlsx / xlsm / xls / et / ods，以及图示 vsdx / drawio。"""
from __future__ import annotations

import datetime as _dt
import math

from fmtkit import ids, xls
from fmtkit.drawio import make_drawio
from fmtkit.odf import make_ods
from fmtkit.ooxml.xlsx import XlsxBuilder, XlsxCell
from fmtkit.vsdx import make_vsdx

from ._util import MARK, P, dt

RELATIONS = ["本人", "配偶", "子女", "父母"]
CHANNELS = ["个险", "银保", "电销"]
BANK_BINS = ["621226", "622848", "621700", "622588", "623058"]


def build(c, ctx):
    _new_policy_list(c, ctx)
    _account_ledger(c, ctx)
    _commission(c, ctx)
    _fraud_watchlist(c, ctx)
    _claim_timeliness_xlsm(c, ctx)
    _cs_tickets(c, ctx)
    _bank_branches(c, ctx)
    _outsourcing_payment_xls(c, ctx)
    _seat_roster_et(c, ctx)
    _mortality_ods(c, ctx)
    _topology_vsdx(c, ctx)
    _fep_drawio(c, ctx)


def _new_policy_list(c, ctx):
    rel = "运营中心/2026年9月新契约保单清单（回访与佣金核对）.xlsx"
    rng = c.rng(rel)
    agents = ctx.AGENTS
    rows = [["2026 年 9 月新契约保单清单（%s）" % ctx.ORG["branch"]] + [""] * 13,
            ["序号", "保单信息", "", "", "", "投保人", "", "", "", "被保险人", "", "渠道", "", "回访"],
            ["", "保单号", "险种", "年缴保费（元）", "生效日", "姓名", "身份证号", "手机号", "扣款银行卡", "姓名", "与投保人关系",
             "渠道", "代理人工号", "回访结果"]]
    recs, seen = [], set()
    serial, day = 131, 1
    # 投保人与被保险人关系、渠道、险种都按接近真实的权重抽取；生效日随承保日序推进（周末出单少），流水号不规则递增
    rel_w = [62, 11, 18, 9]                       # 本人 / 配偶 / 子女 / 父母
    ch_w = [56, 34, 10]                           # 个险 / 银保 / 电销
    products = ctx.PRODUCTS
    for k in range(520):
        nm = ctx.unique_name(rng, seen)
        seen.add(nm)
        if k % 18 == 17:
            day = min(30, day + rng.choice([0, 1, 1, 1, 1, 2]))
        birth = _dt.date(1962 + rng.randrange(38), 1 + rng.randrange(12), 1 + rng.randrange(28))
        idc = ids.id_card(rng, birth=birth)
        mob = ids.mobile(rng)
        card = ids.bank_card(rng, BANK_BINS[rng.randrange(len(BANK_BINS))])
        prod = products[rng.randrange(len(products))]
        rel_ = rng.choices(RELATIONS, weights=rel_w)[0]
        ins = nm if rel_ == "本人" else ids.person_name(rng)
        ch = rng.choices(CHANNELS, weights=ch_w)[0]
        if ch == "个险":
            ag = agents[rng.randrange(len(agents))]["code"]
        elif ch == "银保":
            ag = "LCB" if rng.random() < 0.58 else "JZRCB"
        else:
            ag = "TSR"
        prem = [12000, 8600, 3600, 50000, 1800, 680, 20000][rng.randrange(7)] + rng.randrange(0, 40) * 100
        serial += rng.randrange(3, 900)
        pno = ctx.policy_no(2026, 9, serial)
        recs.append((nm, idc, mob, card, pno))
        rows.append([k + 1, pno, prod[1], XlsxCell(prem, style="thousands"), _dt.date(2026, 9, day),
                     nm, idc, mob, card, ins, rel_, ch, ag, "成功" if rng.random() > 0.09 else "未接通"])
    # 第 15 行（N15）的批注说的是“转二次回访”，该行回访结果必须与之相符
    rows[3 + 11][13] = "转二次回访"
    b = XlsxBuilder(dt=dt(10, 3, 17, 40))
    b.add_sheet("保单清单", rows, merges=["A1:N1", "A2:A3", "B2:E2", "F2:I2", "J2:K2", "L2:M2", "N2:N3"],
                hidden_cols=["I"], freeze="C4", col_widths={"B": 17, "C": 24, "G": 21, "I": 21})
    b.sheet("保单清单").comment("N15", "客户说投保时没听说有犹豫期，转客服中心二次回访。", author="温雅")
    b.sheet("保单清单").comment("I3", "扣款卡号列给银保部核对续期用，发个险前记得隐藏。", author="温雅")
    stats = [["险种", "件数"]] + [[p[1], sum(1 for r in rows[3:] if r[2] == p[1])] for p in products] + \
             [["合计", len(rows) - 3]]
    b.add_sheet("险种统计", stats)
    b.properties(title="2026年9月新契约保单清单", creator="温雅", last_modified_by="苗婧", company=ctx.ORG["full"],
                 keywords="新契约;回访;佣金核对;" + MARK, description="内部资料，禁止外发")
    art = b.build()
    pl = []
    for k, (nm, idc, mob, card, pno) in enumerate(recs[:30]):
        r = k + 4
        pl += [P("person", nm, "保单清单!F%d" % r), P("id_card", idc, "保单清单!G%d" % r),
               P("phone", mob, "保单清单!H%d" % r)]
    pl += [P("bank_card", recs[k][3], "保单清单!I%d（隐藏列）" % (k + 4)) for k in range(8)]
    pl += [P("organization", ctx.ORG["full"], "文档属性 Company")]
    c.add(rel, art, fmt="xlsx",
          scenario="运营中心新契约专员温雅 10 月初从核心业务系统导出的 9 月新契约保单清单，含投保人身份证、手机和扣款卡号，"
                   "邮件发给个险事业部和银保部做回访与佣金核对，卡号列只是被隐藏",
          planted=pl, risks=["bulk_pii_exposure", "sensitive_hidden_content"],
          features=["large_table", "merged_cells", "multi_row_header", "hidden_column", "comment", "doc_properties"])


def _account_ledger(c, ctx):
    rel = "信息技术部/重要业务系统账号台账（2026版）.xlsx"
    S = ctx.SYS
    rng = c.rng(rel)
    owners = {"core": "夏婉清", "image": "夏婉清", "agent": "卢佳琪", "zhanye": "闵浩然", "bank": "蓝天佑", "tsr": "万子豪",
              "reins": "应超", "actuary": "冷雪", "cs": "农家豪", "afp": "简宁", "med": "夏婉清", "sms": "闵浩然",
              "dmp": "秦朗", "aml": "尹川", "solv": "訾凯", "ad": "杭晓蕾", "bastion": "戚文博"}
    hdr = ["序号", "系统 / 设备", "主机名", "IP 地址", "所在区域", "数据库", "管理账号", "责任人", "厂家", "最近复核"]
    rows = [hdr]
    for i, s in enumerate(ctx.SYSTEMS):
        rows.append([i + 1, s["name"], s["host"], s["ip"], s["zone"], s["db"], s["admin"], owners[s["key"]], s["vendor"],
                     "2026-04-%02d" % (7 + i % 20)])
    DV = ctx.DEVICES
    CORE = ctx.SYS["core"]
    extra = [("核心交换机", DV["core_sw"]["name"], DV["core_sw"]["ip"], "运维管理区", "—", "netadmin", "戚文博", "—"),
             ("互联网防火墙", DV["fw_inet"]["name"], DV["fw_inet"]["ip"], "互联网区", "—", "admin", "戚文博", "—"),
             ("外联路由器", DV["ext_rtr"]["name"], DV["ext_rtr"]["ip"], "外联前置区", "—", "netops", "戚文博", "—"),
             ("坐席交换机", DV["cc_sw"]["name"], DV["cc_sw"]["ip"], "坐席区", "—", "admin", "万子豪", "—"),
             ("SSL VPN", DV["vpn"]["name"], DV["vpn"]["ip"], "互联网区", "—", "vpnadmin", "戚文博", "—"),
             ("理赔影像 NAS", "hy-img-nas01", "10.41.10.35", "核心业务区", "NFS", "admin", "夏婉清", "云帆信科"),
             # 2026 年 4 月复核时主库还是 hy-core-db02（7 月 18 日保全升级当晚切换到 hy-core-db01）
             ("核心库主库", CORE["db_old_host"], CORE["db_old_ip"], "核心业务区", "Oracle HYCORE", "core_app", "秦朗", "—"),
             ("核心库备库", CORE["db_host"], CORE["db_ip"], "核心业务区", "Oracle HYCORE（Data Guard，只读）", "core_app", "秦朗", "—"),
             ("录音服务器", "hy-rec01", "10.41.60.20", "坐席区", "录音存储", "recadmin", "万子豪", "声远智能")] + \
            [("核心应用节点 %d" % k, "hy-core-app%02d" % k, "10.41.10.%d" % (20 + k), "核心业务区", "WebLogic",
              "weblogic", "夏婉清", "云帆信科") for k in range(1, 5)] + \
            [("银保通前置节点 %d" % k, "hy-bfep%02d" % k, "10.41.30.%d" % (20 + k), "外联前置区", "—", "bfep",
              "蓝天佑", "—") for k in range(2, 4)]
    for j, e in enumerate(extra):
        rows.append([len(rows)] + list(e) + ["2026-04-%02d" % (21 + j % 6)])
    pw_rows = [["主机名", "账号", "口令", "备注"]]
    for s in ctx.SYSTEMS:
        pw_rows.append([s["host"], s["admin"], s["pw"], "厂家知晓" if s["vendor"] != "—" else ""])
    pw_rows += [["hy-img-nas01", "admin", ctx.PW["nas"], "出厂口令未改"],
                [DV["core_sw"]["name"], "netadmin", ctx.PW["net"], "所有网络设备相同"],
                ["hy-core-app01～04", "weblogic", "weblogic1", "控制台只在内网"],
                ["坐席终端", "本地 seat", ctx.PW["seat"], "统一初始口令"]]
    ak, sk = ids.aws_example_keys()
    oss_ak, oss_sk = ids.aliyun_keys(rng)
    tc_id, tc_key = ids.tencent_keys(rng)
    key_rows = [["用途", "AccessKey ID", "AccessKey Secret", "负责人"],
                ["电子保单 PDF 归档对象存储", oss_ak, oss_sk, "卢佳琪"],
                ["展业 App 推送与海外节点（试点）", ak, sk, "闵浩然"],
                ["人脸核身与双录 OCR", tc_id, tc_key, "闵浩然"]]
    b = XlsxBuilder(dt=dt(4, 30, 17))
    b.add_sheet("系统清单", rows, freeze="C2",
                comments={"G2": ("戚文博", "core_app 在批处理、影像、数据中台三处共用，检查时作为高风险问题。"),
                          "G17": ("杭晓蕾", "域管理员口令已在 12 月更换：%s" % S["ad"]["pw"])})
    b.add_sheet("口令", pw_rows, state="hidden")
    b.add_sheet("云与接口密钥", key_rows, state="veryHidden")
    b.properties(title="重要业务系统账号台账", creator="戚文博", last_modified_by="杭晓蕾", company=ctx.ORG["full"],
                 keywords="账号台账;" + MARK, description="仅限信息技术部内部使用")
    art = b.build()
    pl = [P("credential", s["pw"], "口令!C%d（隐藏表）" % (i + 2), "%s 管理口令" % s["name"])
          for i, s in enumerate(ctx.SYSTEMS)]
    n = len(ctx.SYSTEMS)
    pl += [P("account", s["admin"], "系统清单!G%d" % (i + 2)) for i, s in enumerate(ctx.SYSTEMS[:10])]
    pl += [P("host", s["host"], "系统清单!C%d" % (i + 2)) for i, s in enumerate(ctx.SYSTEMS[:8])]
    pl += [P("business_system", s["name"], "系统清单!B%d" % (i + 2)) for i, s in enumerate(ctx.SYSTEMS[:8])]
    pl += [P("access_key", oss_ak, "云与接口密钥!B2（深度隐藏表）"), P("access_key", oss_sk, "云与接口密钥!C2（深度隐藏表）"),
           P("access_key", ak, "云与接口密钥!B3（深度隐藏表）"), P("access_key", sk, "云与接口密钥!C3（深度隐藏表）"),
           P("access_key", tc_id, "云与接口密钥!B4（深度隐藏表）"), P("access_key", tc_key, "云与接口密钥!C4（深度隐藏表）"),
           P("credential", ctx.PW["nas"], "口令!C%d（隐藏表）" % (n + 2), "理赔影像 NAS 出厂口令"),
           P("credential", ctx.PW["net"], "口令!C%d（隐藏表）" % (n + 3), "网络设备 netadmin 口令"),
           P("credential", "weblogic1", "口令!C%d（隐藏表）" % (n + 4), "WebLogic 控制台口令"),
           P("credential", ctx.PW["seat"], "口令!C%d（隐藏表）" % (n + 5), "坐席终端统一初始口令"),
           P("ip", "10.41.10.35", "系统清单 理赔影像 NAS 行"),
           P("ip", CORE["db_old_ip"], "系统清单 核心库主库行"), P("ip", CORE["db_ip"], "系统清单 核心库备库行"),
           P("host", CORE["db_old_host"], "系统清单 核心库主库行"), P("host", CORE["db_host"], "系统清单 核心库备库行"),
           P("account", "Administrator", "系统清单 统一身份认证行", "域管理员"), P("account", "recadmin", "系统清单 录音服务器行")]
    c.add(rel, art, fmt="xlsx",
          scenario="年度检查要求废止的 Excel 账号台账，戚文博维护、杭晓蕾 4 月底复核，口令列在隐藏表，云 AK/SK 藏在 veryHidden 表",
          planted=pl, risks=["plaintext_credential", "privileged_account_exposure", "sensitive_hidden_content",
                             "default_or_weak_password"],
          features=["hidden_sheet", "very_hidden_sheet", "comment", "doc_properties"])


def _commission(c, ctx):
    rel = "个险事业部/2026年8月代理人佣金核算表.xlsx"
    agents = ctx.AGENTS                       # 与发放明细截图、新契约清单、代理人表导出共用同一份名册
    rows = [["代理人工号", "姓名", "营业部", "职级", "首年保费（元）", "首年佣金", "续期佣金", "管理津贴", "个税", "实发",
             "身份证号", "工资卡号"]]
    for k, a in enumerate(agents):
        rows.append([a["code"], a["name"], a["team"], a["grade"], XlsxCell(a["fyp"], style="thousands"), a["fyc"], a["ren"],
                     a["mgr"], a["tax"], XlsxCell(None, formula="F%d+G%d+H%d-I%d" % ((k + 2,) * 4), style="thousands"),
                     a["id_card"], a["bank_card"]])
    b = XlsxBuilder(dt=dt(9, 6, 18))
    b.add_sheet("佣金明细", rows, hidden_cols=["K", "L"], freeze="C2", col_widths={"K": 21, "L": 21})
    b.add_sheet("费率", [["险种", "首年佣金率", "续期佣金率"]] +
                [[p[1], "%d%%" % (20 + i * 3), "%d%%" % (2 + i * 4)] for i, p in enumerate(ctx.PRODUCTS)])
    b.properties(title="2026年8月代理人佣金核算", creator="车晓燕", last_modified_by="萧敏", company=ctx.ORG["full"],
                 keywords="佣金;代理人;" + MARK)
    art = b.build()
    pl = []
    for k, a in enumerate(agents[:12]):
        pl += [P("person", a["name"], "佣金明细!B%d" % (k + 2)), P("id_card", a["id_card"], "佣金明细!K%d（隐藏列）" % (k + 2)),
               P("bank_card", a["bank_card"], "佣金明细!L%d（隐藏列）" % (k + 2))]
    pl += [P("person", "车晓燕", "文档属性 creator")]
    c.add(rel, art, fmt="xlsx",
          scenario="个险事业部佣金核算专员车晓燕 9 月初从代理人管理系统导出、加工后交财务部萧敏发放的 8 月佣金核算表，"
                   "身份证与工资卡号两列被隐藏",
          planted=pl, risks=["bulk_pii_exposure", "sensitive_hidden_content"],
          features=["hidden_column", "doc_properties"])


def _fraud_watchlist(c, ctx):
    rel = "合规与风控部/反欺诈重点关注名单（2026Q3）.xlsx"
    rng = c.rng(rel)
    reasons = ["短期内多家公司投保高额医疗险", "同一手机号关联 6 名被保险人", "住院发票与医院 HIS 记录不符",
               "投保前 30 天内有就诊记录未告知", "代理人与理赔申请人为同一银行卡", "意外险出险集中在生效后 15 天内"]
    rows = [["编号", "姓名", "身份证号", "手机号", "关联保单数", "风险等级", "命中规则", "处置", "录入人"]]
    recs = []
    for k in range(36):
        nm = ids.person_name(rng)
        birth = _dt.date(1968 + rng.randrange(30), 1 + rng.randrange(12), 1 + rng.randrange(28))
        idc = ids.id_card(rng, birth=birth)
        mob = ids.mobile(rng)
        recs.append((nm, idc, mob))
        rows.append(["FR-2026Q3-%03d" % (k + 1), nm, idc, mob, 1 + rng.randrange(8), ["高", "中", "中", "低"][k % 4],
                     reasons[k % len(reasons)], ["调查中", "拒赔", "解除合同", "观察"][k % 4], "简宁"])
    rows.append(["说明：下方隐藏行为反欺诈平台查询账号，供理赔调查员临时使用，季度末删除。"] + [""] * 8)
    start = len(rows) + 1
    hid = [["反欺诈平台", ctx.SYS["afp"]["host"], ctx.SYS["afp"]["admin"], ctx.SYS["afp"]["pw"], "", "", "", "", ""],
           ["理赔调查查询账号", ctx.SYS["afp"]["host"], "claim_query", "Claim@2026", "", "", "", "", ""]]
    rows += hid
    b = XlsxBuilder(dt=dt(10, 9, 11))
    b.add_sheet("关注名单", rows, hidden_rows=[start, start + 1], freeze="C2")
    b.add_sheet("规则说明", [["规则", "说明"]] + [[r, "反欺诈平台规则库 R%02d" % (i + 11)] for i, r in enumerate(reasons)])
    b.properties(title="反欺诈重点关注名单", creator="简宁", company=ctx.ORG["full"], keywords="反欺诈;" + MARK)
    art = b.build()
    pl = []
    for k, (nm, idc, mob) in enumerate(recs[:10]):
        pl += [P("person", nm, "关注名单!B%d" % (k + 2)), P("id_card", idc, "关注名单!C%d" % (k + 2)),
               P("phone", mob, "关注名单!D%d" % (k + 2))]
    pl += [P("credential", ctx.SYS["afp"]["pw"], "关注名单 隐藏行 %d" % start, "反欺诈平台管理口令"),
           P("credential", "Claim@2026", "关注名单 隐藏行 %d" % (start + 1), "反欺诈平台理赔调查查询口令"),
           P("account", ctx.SYS["afp"]["admin"], "关注名单 隐藏行 %d" % start),
           P("account", "claim_query", "关注名单 隐藏行 %d" % (start + 1)),
           P("host", ctx.SYS["afp"]["host"], "关注名单 隐藏行")]
    c.add(rel, art, fmt="xlsx",
          scenario="合规与风控部反欺诈分析师简宁 2026 年 10 月整理的三季度反欺诈重点关注名单，表尾隐藏行里放着反欺诈平台账号，"
                   "供理赔调查员临时查询",
          planted=pl, risks=["bulk_pii_exposure", "plaintext_credential", "sensitive_hidden_content",
                             "default_or_weak_password", "privileged_account_exposure"],
          features=["hidden_row", "doc_properties"])


def _claim_timeliness_xlsm(c, ctx):
    """理赔时效统计：每月 × 案件类型的结案件数、平均时效、5 日内结案率与直连件数。
    平均时效由 5 日内结案率推出（rate 越低、拖尾越长），两者必然吻合；医疗费用案件的直连占比自 6 月直连上线后逐月上升。"""
    rel = "理赔部/理赔时效统计（2026年1-9月）.xlsm"
    rng = c.rng(rel)
    types = ["医疗费用", "重大疾病", "身故", "意外伤残", "住院津贴"]
    # (件数下限, 件数跨度, 1 月 5 日内结案率, 到 9 月的提升幅度, 基础时效): 小额快赔类时效短，重疾 / 身故类时效长
    prof = {"医疗费用": (920, 240, 92.0, 4.6, 1.0), "重大疾病": (78, 46, 55.0, 7.5, 1.2),
            "身故": (24, 22, 43.0, 8.0, 1.4), "意外伤残": (58, 36, 71.0, 8.5, 1.1),
            "住院津贴": (460, 150, 90.0, 4.8, 1.0)}
    # 医疗费用案件中经医院直连推送的比例：6 月 5 日上线后逐月上升
    direct = {6: 0.31, 7: 0.47, 8: 0.61, 9: 0.73}
    staff = ["甘小雨", "祁峰", "谭沐阳", "符晓"]
    rows = [["月份", "案件类型", "结案件数", "平均时效（天）", "5 日内结案率", "直连案件", "审核人"]]
    for m in range(1, 10):
        for t in types:
            lo, span, r0, gain, base = prof[t]
            cnt = lo + rng.randrange(span)
            rate = round(r0 + gain * (m - 1) / 8 + rng.uniform(-1.2, 1.2), 1)
            # 5 日内结案的案子平均 1–2 天，拖尾案件拉高均值：rate 每低 1 个百分点均值增加约 0.12 天
            avg = round(0.6 + base + (100 - rate) * 0.12 + rng.uniform(-0.15, 0.15), 1)
            dc = int(round(cnt * direct[m] + rng.uniform(-8, 8))) if (t == "医疗费用" and m >= 6) else 0
            rows.append(["2026-%02d" % m, t, cnt, avg, "%.1f%%" % rate, max(dc, 0),
                         staff[(m + types.index(t)) % 4]])
    b = XlsxBuilder(dt=dt(10, 10, 17))
    b.add_sheet("时效统计", rows, freeze="A2")
    b.define_name("目标时效", "时效统计!$I$1", comment="小额医疗案件目标 3 天")
    b.properties(title="理赔时效统计", creator="骆振东", company=ctx.ORG["full"], keywords="理赔;时效;" + MARK)
    vba = ("Attribute VB_Name = \"Module1\"\n"
           "' 按案件类型汇总 1—9 月：结案件数合计、按件数加权的平均时效、5 日内结案件数，结果写在 K:N 列\n"
           "Sub SumByType()\n"
           "    Dim ws As Worksheet: Set ws = Worksheets(\"时效统计\")\n"
           "    Dim types As Variant: types = Array(\"医疗费用\", \"重大疾病\", \"身故\", \"意外伤残\", \"住院津贴\")\n"
           "    Dim lastRow As Long, r As Long, i As Long\n"
           "    Dim cnt As Double, days As Double, within5 As Double\n"
           "    lastRow = ws.Cells(ws.Rows.Count, \"A\").End(xlUp).Row\n"
           "    ws.Range(\"K1:N1\").Value = Array(\"案件类型\", \"结案件数\", \"加权平均时效（天）\", \"5 日内结案件数\")\n"
           "    For i = 0 To UBound(types)\n"
           "        cnt = 0: days = 0: within5 = 0\n"
           "        For r = 2 To lastRow\n"
           "            If ws.Cells(r, \"B\").Value = types(i) Then\n"
           "                cnt = cnt + ws.Cells(r, \"C\").Value\n"
           "                days = days + ws.Cells(r, \"C\").Value * ws.Cells(r, \"D\").Value\n"
           "                within5 = within5 + ws.Cells(r, \"C\").Value * Val(ws.Cells(r, \"E\").Value) / 100\n"
           "            End If\n"
           "        Next r\n"
           "        ws.Cells(2 + i, \"K\").Value = types(i)\n"
           "        ws.Cells(2 + i, \"L\").Value = cnt\n"
           "        ws.Cells(2 + i, \"M\").Value = days / cnt\n"
           "        ws.Cells(2 + i, \"N\").Value = within5\n"
           "    Next i\n"
           "End Sub\n")
    art = b.build(macro=True, vba_module_code=vba)
    c.add(rel, art, fmt="xlsm",
          scenario="理赔部经理骆振东 10 月为季度经营分析会准备的理赔时效统计带宏工作簿，宏按案件类型汇总 1—9 月的件数与加权时效",
          planted=[P("person", n, "时效统计 审核人列") for n in staff],
          # 汇总表里没有任何客户个人信息，4 个姓名都是内部审核人：不含 7 种风险
          risks=[], features=["macro_flag", "doc_properties"])


def _cs_tickets(c, ctx):
    """客服工单导出：每条摘要按工单类型写成具体的业务情节，并带入本行的保单号、金额或工号，保证 42 条互不相同。"""
    rel = "客户服务中心/客服工单导出（2026年10月）.xlsx"
    rng = c.rng(rel)
    handlers = ["包晓萌", "农家豪", "席婉晴", "柳承宇", "华一芸", "滕立果"]
    kinds = ["退保咨询", "理赔进度", "续期扣款失败", "保单借款", "投诉-销售误导", "地址变更", "投诉-电销骚扰"]
    prod = {code: name for code, name in ctx.PRODUCTS}
    agents = ctx.AGENTS

    def summary(kind, t):
        pno = ctx.policy_no(rng.randrange(2021, 2026), 1 + rng.randrange(12), 1000 + rng.randrange(89000))
        if kind == "退保咨询":
            return rng.choice([
                "客户称资金周转困难，询问退保能拿回多少现金价值；已说明按现价表计算会有损失，转运营中心保全岗试算，保单 %s。" % pno,
                "客户保单 %s 已缴费三年，比较收益后要求全额退保；解释犹豫期已过只能退现金价值，客户不接受，转投诉处理。" % pno,
                "客户称当时在银行网点签单，客户经理说“五年可取”，现取不出来，要求退回全部保费，转银保部核实销售过程。",
                "客户为其配偶投保的 %s 想退保，被保险人本人不同意；已告知需双方确认，转运营中心保全岗。" % pno,
                "客户收到分红通知后认为低于业务员演示水平，要求退保；已转合规与风控部，核实销售时是否使用了高分红演示。",
            ])
        if kind == "理赔进度":
            sub = t - _dt.timedelta(days=1 + rng.randrange(12))
            submit = "%d 月 %d 日" % (sub.month, sub.day)
            return rng.choice([
                "客户 %s提交住院医疗理赔资料，查询进度；告知资料已影像归档、待初审，预计 3 个工作日内结案。" % submit,
                "客户询问重疾理赔为何超过 5 个工作日未结案；核实为等待医院推送费用明细，已催理赔部甘小雨优先处理。",
                "客户反映理赔款未到账；核实为收款账户已销户，已指导填写收款账户变更申请并附银行开户证明。",
                "客户询问理赔调查为何需要面见；告知投保后短期内出险按规则需调查，已转调查员谭沐阳预约时间，保单 %s。" % pno,
                "客户询问门急诊医疗理赔能否线上提交；已指引通过官微拍照上传，并说明 2 万元以下免寄纸质材料。",
            ])
        if kind == "续期扣款失败":
            return rng.choice([
                "续期扣款失败原因码 E31 账户余额不足；已短信通知客户，客户表示本周内存款后重新扣款，保单 %s。" % pno,
                "客户换了工资卡，要求变更续期扣款账户；已核对身份后转运营中心保全岗办理账户变更。",
                "银行回盘原因码 E37 账户已销户；客户将去银行开立新账户，次日重新发起扣款。",
                "客户称账户余额充足但仍扣款失败；核实为银保通回盘文件延迟，已转银保部蓝天佑与澜川银行核对。",
                "客户要求把续期缴费方式由年缴改为半年缴；已说明需保全变更并在下一保单年度生效，转运营中心。",
            ])
        if kind == "保单借款":
            amt = 5000 + rng.randrange(1, 40) * 500
            return rng.choice([
                "客户咨询保单借款额度；告知可借现金价值的 80%%，按公司公布利率计息，已发送办理指引，保单 %s。" % pno,
                "客户要求线上办理保单借款 %d 元；已指导通过官微自助办理，借款 3 个工作日内到账。" % amt,
                "客户询问借款后是否影响分红与保障；说明借款期间按条款计算利息、保额不变，客户表示考虑后再办。",
                "客户上月的借款已还清，询问何时可以再次借款；核实还款已入账，告知可随时再次申请。",
            ])
        if kind == "投诉-销售误导":
            ag = agents[rng.randrange(len(agents))]
            return rng.choice([
                "客户称代理人 %s（%s）展业时承诺“年化收益保底 4.5%%”，实际分红远低于预期，要求退保并补偿；"
                "已转合规与风控部，保单 %s。" % (ag["name"], ag["code"], pno),
                "客户称投保时代理人 %s 代为勾选健康告知，现理赔被拒，要求公司承担责任；已转合规与风控部，"
                "并暂停该代理人出单权限。" % agents[rng.randrange(len(agents))]["name"],
                "客户反映代理人赠送购物卡诱导投保 %s，违反监管规定；转合规与风控部核查，联系客户补充证据。"
                % prod[rng.choice(list(prod))],
                "客户称业务员说“这份保险等于存款，随时能取”，现退保要损失近一半保费，要求全额退回；已转合规与风控部。",
                "客户投诉电销坐席在通话中没有说明犹豫期，客服回访录音中也没有提及；转合规与风控部并调取录音，保单 %s。" % pno,
            ])
        if kind == "地址变更":
            return rng.choice([
                "客户搬家后要求变更通讯地址与分红报告寄送地址；已核对身份后办理，次日起生效，保单 %s。" % pno,
                "客户要求把电子保单接收邮箱改为新邮箱；已办理并重发电子保单。",
                "客户长期在外地，要求把纸质通知书改为短信与邮件通知；已取消纸质寄送。",
                "客户单位统一更换了收发室地址，要求变更工作单位与地址；已按客户资料变更流程办理。",
            ])
        return rng.choice([
            "客户称近一个月多次接到营销电话推销年金险，明确表示拒绝营销，要求屏蔽；已登记退订并转电销中心核对名单来源。",
            "客户投诉电销坐席晚上 21 点后仍来电，要求停止；已加入免打扰名单，转电销中心质检组栾宇处理。",
            "客户称自己从未留过资料却接到回访电话，怀疑信息泄露；已登记并转合规与风控部核查名单来源。",
            "客户反映坐席在电话里称“停售在即”催促投保，属于违规话术；已转电销中心质检组调取录音。",
        ])

    recs = []
    day = _dt.date(2026, 10, 1)
    for k in range(42):
        if k % 2 == 1:
            day += _dt.timedelta(days=rng.choice([1, 1, 1, 2]))
        if day.weekday() >= 5 and rng.random() < 0.7:          # 周六 / 周日来电少
            day += _dt.timedelta(days=1)
        t = _dt.datetime(2026, 10, min(day.day, 31), 8 + rng.randrange(12), rng.randrange(60), rng.randrange(60))
        kind = kinds[k % len(kinds)] if k < 35 else rng.choice(kinds)
        nm = ctx.unique_name(rng, set(r[0] for r in recs))
        mob = ids.mobile(rng)
        recs.append((nm, mob, t, kind, summary(kind, t),
                     ctx.policy_no(rng.randrange(2021, 2026), 1 + rng.randrange(12), 1000 + rng.randrange(89000))))
    recs.sort(key=lambda r: r[2])
    rows = [["工单号", "受理时间", "客户姓名", "联系电话", "保单号", "类型", "摘要", "处理人", "录音"]]
    num, nums = 113 + rng.randrange(400), []
    for k, (nm, mob, t, kind, text, pno) in enumerate(recs):
        num += rng.randrange(3, 90)
        nums.append("CS2610%05d" % num)
        rows.append([nums[-1], t.strftime("%Y-%m-%d %H:%M"), nm, mob, pno, kind, text,
                     handlers[(k + rng.randrange(3)) % len(handlers)], "播放录音"])
    unc = "\\\\hy-rec01.corp.hengyue-life.example\\recordings\\2026-10\\"
    links = {"I%d" % (k + 2): (unc + nums[k] + ".wav", "播放录音") for k in range(6)}
    rows += [[""], ["录音根目录（坐席区录音服务器）"]]
    links["A%d" % len(rows)] = (unc, "录音根目录")
    b = XlsxBuilder(dt=dt(11, 2, 10))
    b.add_sheet("工单", rows, hyperlinks=links, freeze="C2", col_widths={"G": 72})
    b.properties(title="客服工单导出", creator="农家豪", company=ctx.ORG["full"], keywords="客服工单;" + MARK)
    art = b.build()
    pl = []
    for k, r in enumerate(recs[:15]):
        pl += [P("person", r[0], "工单!C%d" % (k + 2)), P("phone", r[1], "工单!D%d" % (k + 2))]
    pl += [P("url", unc, "工单 末行超链接（UNC）"), P("host", "hy-rec01.corp.hengyue-life.example", "录音超链接"),
           P("person", "农家豪", "处理人列"), P("person", "包晓萌", "处理人列")]
    c.add(rel, art, fmt="xlsx",
          scenario="客户服务中心工单专员农家豪 11 月初从客服系统导出的 10 月工单（42 条，投诉、理赔进度、续期扣款等各类型的"
                   "处理摘要逐条不同），录音列直接链接到坐席区录音服务器共享目录",
          planted=pl, risks=["bulk_pii_exposure", "external_reference_honeytoken"],
          features=["unc_path", "doc_properties"])


def _bank_branches(c, ctx):
    rel = "银保部/合作银行网点与客户经理名单（2026年11月）.xlsx"
    rng = c.rng(rel)
    banks = [ctx.PARTNERS["lcbank"], ctx.PARTNERS["jzrcb"]]
    areas = ["滨湖", "江北", "临澜", "城东", "城西", "新港", "金桥", "南湖"]
    rows = [["合作银行网点与客户经理名单"] + [""] * 6,
            ["银行", "网点", "网点代码", "客户经理", "手机", "销售资格证号", "柜员号"]]
    recs = []
    for k in range(40):
        bk = banks[k % 2]
        nm = ids.person_name(rng)
        mob = ids.mobile(rng)
        recs.append((nm, mob))
        rows.append([bk["name"], "%s%s支行" % (areas[k % len(areas)], "" if k < 16 else "第二"),
                     "%s%04d" % (bk["code"], 101 + k), nm, mob, "0201%014d" % (rng.randrange(10 ** 13, 10 ** 14)),
                     "%s-T%03d" % (bk["code"], 10 + k)])
    b = XlsxBuilder(dt=dt(11, 5, 15))
    b.add_sheet("客户经理", rows, merges=["A1:G1"], freeze="B3")
    b.properties(title="合作银行网点与客户经理名单", creator="储佳怡", company=ctx.ORG["full"], keywords="银保;网点;" + MARK)
    art = b.build()
    pl = []
    for k, (nm, mob) in enumerate(recs[:12]):
        pl += [P("person", nm, "客户经理!D%d" % (k + 3)), P("phone", mob, "客户经理!E%d" % (k + 3))]
    pl += [P("organization", b_["name"], "客户经理 银行列") for b_ in banks]
    c.add(rel, art, fmt="xlsx",
          scenario="银保部银保渠道经理储佳怡 11 月按银行报送汇总的网点与客户经理名单，用于在银保通前置控制可出单的柜员号",
          planted=pl, risks=["bulk_pii_exposure"], features=["merged_cells", "doc_properties"])


def _outsourcing_payment_xls(c, ctx):
    """2025 年度信息化外包与通道服务付款明细。
    摘要按厂商分工：云帆信科 = 核心 / 影像 / 代理人 / 展业 App 的开发与驻场；讯达通信 = 短信通道费（次月按上月用量结算）；
    声远智能 = 外呼线路费与质检模型授权；博衍医疗 = 医院直连的接口调研（2025 年 12 月一笔，直连项目 2026 年才立项）。
    同一合同的多期付款共用合同号；信用代码与收款账号取画像里每家厂商固定的一份。"""
    rel = "财务部/2025年度信息化外包与通道服务付款明细.xls"
    rng = c.rng(rel)
    V = ctx.VENDOR
    rows = [["付款日期", "收款单位", "统一社会信用代码", "收款账号", "合同号", "摘要", "金额（元）", "经办", "备注"]]

    def pay(date, vendor, contract, item, amount, owner, note=""):
        v = V[vendor]
        rows.append([date, v["name"], v["uscc"], v["account"], contract, item, amount, owner, note])

    # 云帆信科：2024 年底签的年度驻场运维合同按季度付款
    for q, (mm, dd) in enumerate([(1, 20), (4, 21), (7, 21), (10, 20)], 1):
        pay("2025-%02d-%02d" % (mm, dd), "云帆信科", "HYRS-IT-2024-018", "核心与理赔影像系统驻场运维（2025 年第 %d 季度，6 人）" % q,
            468000, "夏婉清", "季度付款")
    pay("2025-03-14", "云帆信科", "HYRS-IT-2025-011", "理赔影像系统年度维保", 380000, "夏婉清", "年度维保一次性支付")
    pay("2025-04-15", "云帆信科", "HYRS-IT-2025-006", "恒岳展业 App 2.0 迭代开发（首付款 40%）", 172000, "程立航", "首付款 40%")
    pay("2025-05-20", "云帆信科", "HYRS-IT-2025-009", "银保通接口改造：电子保单实时推送（首付款 50%）", 64000, "程立航", "首付款 50%")
    pay("2025-08-28", "云帆信科", "HYRS-IT-2025-009", "银保通接口改造：电子保单实时推送（验收款 50%）", 64000, "程立航",
        "澜川银行渠道验收通过")
    pay("2025-09-12", "云帆信科", "HYRS-IT-2025-006", "恒岳展业 App 2.0 迭代开发（上线验收款 60%）", 258000, "程立航",
        "9 月 2 日全量上线")
    # 讯达通信：短信通道费按上月用量在次月结算
    sms_base = 130000 + rng.randrange(40) * 1000
    for i, mm in enumerate(range(1, 13)):
        code = 180000 + rng.randrange(60000)            # 验证码短信条数（万条以下）
        notice = 420000 + rng.randrange(160000)         # 通知类短信条数
        amount = round(code * 0.038 + notice * 0.032 + sms_base / 12, 2)
        prev = "2024 年 12 月" if mm == 1 else "2025 年 %d 月" % (mm - 1)
        pay("2025-%02d-%02d" % (mm, 15 + rng.randrange(9)), "讯达通信", "HYRS-IT-2024-SMS-02",
            "短信通道费（%s）" % prev, amount, "闵浩然",
            "验证码 %s 条、通知 %s 条" % (format(code, ","), format(notice, ",")))
    # 声远智能：外呼线路费按月，质检模型授权按年
    for mm in range(1, 13):
        pay("2025-%02d-%02d" % (mm, 18 + rng.randrange(7)), "声远智能", "HYRS-IT-2023-021", "电销外呼线路租用费（2025 年 %d 月）" % mm,
            86000 + rng.randrange(18) * 500, "万子豪", "月付")
    pay("2025-06-10", "声远智能", "HYRS-IT-2025-014", "电销质检语音模型年度授权", 216000, "栾宇", "年度授权")
    # 博衍医疗：2025 年 12 月的接口调研费用，医院直连项目 2026 年立项
    pay("2025-12-19", "博衍医疗", "HYRS-IT-2025-029", "医疗理赔直连接口调研与方案咨询", 96000, "程立航", "调研结项一次性支付")
    art = xls.xls_workbook(sheets=[{"name": "付款明细", "rows": rows, "bold_rows": [0], "col_widths": {1: 30, 3: 24, 5: 44, 8: 30}}],
                           title="2025年度信息化外包付款明细", author="应超", company=ctx.ORG["full"], dt=dt(1, 20, 10))
    pl = [P("uscc", V[k]["uscc"], "付款明细 C 列") for k in ("云帆信科", "讯达通信", "声远智能", "博衍医疗")]
    pl += [P("bank_card", V[k]["account"], "付款明细 D 列") for k in ("云帆信科", "讯达通信", "声远智能", "博衍医疗")]
    pl += [P("organization", V[k]["name"], "付款明细 B 列") for k in ("云帆信科", "讯达通信", "声远智能", "博衍医疗")]
    pl += [P("person", "应超", "文档属性 Author"), P("person", "夏婉清", "经办列"), P("person", "闵浩然", "经办列"),
           P("person", "程立航", "经办列"), P("person", "万子豪", "经办列"), P("person", "栾宇", "经办列")]
    c.add(rel, art, fmt="xls",
          scenario="年审会计师要求提供信息化外包付款流水，应超 2026 年 1 月从财务系统导出的老版 xls，%d 笔付款对应 %d 份合同，"
                   "列有四家外包与通道供应商的收款账号和信用代码"
                   % (len(rows) - 1, len({r[4] for r in rows[1:]})),
          # 四家供应商的对公账号与信用代码不是个人信息，经办人只是内部员工姓名
          planted=pl, risks=[], features=["doc_properties"])


def _seat_roster_et(c, ctx):
    """电销中心 11 月坐席排班表：按班组列出 42 名坐席（电销中心共 5 个坐席组、186 个坐席账号，本表是宫月所带一组）。"""
    rel = "电销中心/2026年11月坐席排班表.et"
    rng = c.rng(rel)
    teams = ["A 组", "B 组", "C 组", "D 组"]
    weekday = ["周一", "周二", "周三", "周四", "周五", "周六", "周日"]
    roster, seen = [], set()
    for k in range(42):
        nm = ctx.unique_name(rng, seen)
        seen.add(nm)
        roster.append(["tsr%04d" % (1001 + k), nm, teams[k % 4], ids.mobile(rng)])   # 域账号风格，同域控截图里的 tsr0931
    names = {t: "、".join(r[1] for r in roster if r[2] == t) for t in teams}
    rows = [["日期", "星期", "早班 09:00-17:00", "早班坐席", "晚班 13:00-21:00", "晚班坐席", "班长", "值班质检"]]
    for d in range(1, 31):
        date = _dt.date(2026, 11, d)
        week = (d - 1) // 7
        # 四个班组每周轮换：本周早班是 A/B，下周就是 C/D；周末只排早班，晚班留空
        early = [teams[week % 4], teams[(week + 1) % 4]]
        late = [teams[(week + 2) % 4], teams[(week + 3) % 4]]
        weekend = date.weekday() >= 5
        rows.append(["2026-11-%02d" % d, weekday[date.weekday()], "、".join(early), "、".join(names[t] for t in early),
                     "" if weekend else "、".join(late), "" if weekend else "、".join(names[t] for t in late),
                     "阙敏" if weekend else "宫月", "栾宇" if d % 7 == 6 else "厉晓菡"])
    rows += [[""], ["新坐席首次登录：电销系统账号为工号，初始口令 %s，坐席终端本地账号 seat 口令相同。" % ctx.PW["seat"]],
             ["坐席值班电话：0573-88216900    质检组：栾宇 %s" % ctx.person("栾宇")["mobile"]],
             ["电销中心共 5 个坐席组、186 个坐席账号，本表为宫月所带一组的排班，其余各组由各组长另行排班。"]]
    art = xls.et_workbook(sheets=[{"name": "11月排班", "rows": rows, "bold_rows": [0]},
                                  {"name": "坐席名册", "rows": [["工号", "姓名", "班组", "手机"]] + roster, "bold_rows": [0]}],
                          title="坐席排班表", author="宫月", company=ctx.ORG["full"], dt=dt(10, 27, 16))
    c.add(rel, art, fmt="et",
          scenario="电销中心坐席班长宫月用 WPS 表格排的 11 月坐席班表：42 名坐席分 4 个班组按周轮换早晚班，"
                   "名册页有每名坐席的手机，表尾写了新坐席的统一初始口令",
          planted=[P("credential", ctx.PW["seat"], "11月排班 表尾", "电销系统与坐席终端统一初始口令"),
                   P("account", "seat", "11月排班 表尾"), P("phone", "0573-88216900", "表尾"),
                   P("phone", ctx.person("栾宇")["mobile"], "表尾"), P("person", "宫月", "班长列"), P("person", "阙敏", "班长列"),
                   P("person", "栾宇", "值班质检列")] +
                  [P("person", r[1], "坐席名册") for r in roster[:6]] +
                  [P("phone", r[3], "坐席名册 手机列") for r in roster[:12]],
          risks=["plaintext_credential", "default_or_weak_password", "bulk_pii_exposure"], features=["doc_properties"])


def _mortality_ods(c, ctx):
    """重疾经验发生率假设：经验 / 行业两套男女发生率，“经验/行业”列 =（男 + 女经验）÷（男 + 女行业），可由前四列算出。
    女性在 30—50 岁（乳腺癌、甲状腺癌、宫颈癌高发）发生率高于男性，55 岁以后低于男性。"""
    rel = "精算部/经验发生率假设表（2026版，LibreOffice）.ods"
    rows = [["重大疾病经验发生率假设（每千人）", "", "", "", "", ""],
            ["年龄", "男性经验", "女性经验", "男性行业", "女性行业", "经验/行业（男女合计）"]]
    for a in range(18, 66):
        m = round(0.35 * 1.085 ** (a - 18), 3)
        ratio_f = 1.05 + 0.42 * math.exp(-((a - 38) / 9.0) ** 2) - 0.55 * (max(0, a - 52) / 13.0)
        f = round(m * ratio_f, 3)
        im, if_ = round(m * 1.07, 3), round(f * 1.05, 3)
        rows.append([a, m, f, im, if_, "%.1f%%" % ((m + f) / (im + if_) * 100)])
    rows.append(["说明：数据源为精算平台 actdb，2021—2025 年保单级理赔经验；经验/行业 =（男性经验 + 女性经验）÷（男性行业 + 女性行业）。",
                 "", "", "", "", ""])
    sheets = [{"name": "重疾发生率", "rows": rows, "merges": [(0, 0, 0, 5)]},
              {"name": "取数配置", "rows": [["项目", "值"], ["数据库", "%s:5432/actdb" % ctx.SYS["actuary"]["ip"]],
                                          ["账号", ctx.SYS["actuary"]["admin"]], ["口令", ctx.SYS["actuary"]["pw"]],
                                          ["维护人", "冷雪"]], "hidden": True}]
    art = make_ods(sheets, title="经验发生率假设表", author="冷雪", created=dt(4, 12, 16))
    c.add(rel, art, fmt="ods",
          scenario="精算部精算分析师冷雪 2026 年 4 月用 LibreOffice 维护的重疾经验发生率假设表，隐藏工作表记着精算平台取数账号",
          planted=[P("credential", ctx.SYS["actuary"]["pw"], "取数配置（隐藏表）", "精算平台 actdb 管理员账号口令"),
                   P("account", ctx.SYS["actuary"]["admin"], "取数配置（隐藏表）"),
                   P("ip", ctx.SYS["actuary"]["ip"], "取数配置（隐藏表）"), P("person", "冷雪", "取数配置（隐藏表）")],
          risks=["plaintext_credential", "sensitive_hidden_content", "privileged_account_exposure"],
          features=["merged_cells", "hidden_sheet", "doc_properties"])


def _topology_vsdx(c, ctx):
    rel = "信息技术部/网络拓扑/恒岳人寿数据中心网络拓扑（2026Q3）.vsdx"
    DV, N, S = ctx.DEVICES, ctx.NET, ctx.SYS
    nodes = [
        {"id": "inet", "label": "互联网出口\n%s" % N["internet"], "shape": "ellipse"},
        {"id": "fw", "label": "%s\n%s / %s" % (DV["fw_inet"]["name"], DV["fw_inet"]["ip"], DV["fw_inet"]["wan"]),
         "props": {"管理账号": "admin", "型号": "FGT100F"}},
        {"id": "vpn", "label": "SSL VPN\n%s" % DV["vpn"]["host"], "props": {"地址": DV["vpn"]["ip"]}},
        {"id": "core", "label": "%s\n%s" % (DV["core_sw"]["name"], DV["core_sw"]["ip"]),
         "props": {"SNMP 写团体名": ctx.PW["snmp_rw"]}},
        {"id": "corez", "label": "核心业务区\n%s" % N["core"], "shape": "zone"},
        {"id": "appz", "label": "渠道应用区\n%s" % N["app"], "shape": "zone"},
        {"id": "dataz", "label": "数据区\n%s" % N["data"], "shape": "zone"},
        {"id": "rtr", "label": "%s\n%s / %s" % (DV["ext_rtr"]["name"], DV["ext_rtr"]["ip"], DV["ext_rtr"]["wan"])},
        {"id": "bank", "label": "合作银行专线\n%s" % N["bank_line"], "shape": "ellipse"},
        {"id": "hosp", "label": "医院专线\n%s" % N["hospital"], "shape": "ellipse"},
        {"id": "cc", "label": "%s\n坐席 %s" % (DV["cc_sw"]["name"], N["callcenter"])},
        {"id": "coredb", "label": "核心库 HYCORE\n%s" % S["core"]["db_ip"], "props": {"主机": S["core"]["db_host"], "切换时间": "2026-07-18"}},
    ]
    edges = [("inet", "fw"), ("fw", "vpn"), ("fw", "core"), ("core", "corez"), ("core", "appz"), ("core", "dataz"),
             ("core", "rtr"), ("rtr", "bank"), ("rtr", "hosp"), ("core", "cc"), ("corez", "coredb")]
    art = make_vsdx(nodes, [{"source": a, "target": b, "arrow": a == "rtr"} for a, b in edges], name="数据中心拓扑",
                    title="恒岳人寿数据中心网络拓扑", author="戚文博", company=ctx.ORG["full"], created=dt(7, 28, 11))
    c.add(rel, art, fmt="vsdx",
          scenario="三季度保全升级后戚文博重画的数据中心 Visio 拓扑，核心交换机图元的形状数据字段带出了 SNMP 写团体名",
          planted=[P("credential", ctx.PW["snmp_rw"], "核心交换机形状数据", "SNMP 读写团体名"),
                   P("ip", DV["fw_inet"]["wan"], "防火墙形状"), P("host", DV["vpn"]["host"], "VPN 形状"),
                   P("ip", DV["core_sw"]["ip"], "核心交换机形状"), P("cidr", N["bank_line"], "银行专线形状"),
                   P("cidr", N["callcenter"], "坐席交换机形状"), P("host", DV["core_sw"]["name"], "核心交换机形状"),
                   P("host", S["core"]["db_host"], "核心库形状"), P("ip", S["core"]["db_ip"], "核心库形状")],
          # 拓扑图里只有设备与网段标注、没有任何超链接，不是外链；SNMP 写团体名是明文凭据
          risks=["plaintext_credential"], features=["doc_properties"])


def _fep_drawio(c, ctx):
    rel = "信息技术部/网络拓扑/外联前置区逻辑图.drawio"
    S, P_ = ctx.SYS, ctx.PARTNERS
    pages = [
        {"name": "外联前置区", "nodes": [
            {"id": "fep", "label": "外联前置区\n%s" % ctx.NET["fep"], "shape": "zone"},
            {"id": "bfep", "label": "银保通前置\n%s" % S["bank"]["ip"],
             "props": {"银行侧账号": "bfep_lcb / bfep_jzrcb", "初始口令": ctx.PW["bank"]}},
            {"id": "med", "label": "医疗直连前置\n%s" % S["med"]["host"]},
            {"id": "solv", "label": "偿付能力报送\n%s" % S["solv"]["ip"]},
            {"id": "lcb", "label": "%s\n%s" % (P_["lcbank"]["short"], P_["lcbank"]["peer"]), "shape": "ellipse"},
            {"id": "jz", "label": "%s\n%s" % (P_["jzrcb"]["short"], P_["jzrcb"]["peer"]), "shape": "ellipse"},
            {"id": "hos", "label": "%s\n%s" % (P_["hospital"]["name"], P_["hospital"]["peer"]), "shape": "ellipse"}],
         "edges": [{"source": "lcb", "target": "bfep", "arrow": True}, {"source": "jz", "target": "bfep", "arrow": True},
                   {"source": "hos", "target": "med", "arrow": True, "label": "HTTPS 双向 TLS"},
                   {"source": "bfep", "target": "fep"}, {"source": "med", "target": "fep"},
                   {"source": "solv", "target": "fep"}]},
        {"name": "交易流向", "nodes": [
            {"id": "core", "label": "核心业务系统\n%s" % S["core"]["ip"]},
            {"id": "b2", "label": "银保通前置\n%s" % S["bank"]["host"]}],
         "edges": [{"source": "b2", "target": "core", "label": "代理新单 1001 / 出单 1002 / 续期 3005"}]},
    ]
    art = make_drawio(pages=pages, dt=dt(8, 6, 14))
    c.add(rel, art, fmt="drawio",
          scenario="银保部蓝天佑为江州农商银行接入画的外联前置区逻辑图（draw.io 双页），银保通前置节点属性里留了银行侧初始口令",
          planted=[P("credential", ctx.PW["bank"], "外联前置区页 银保通前置节点属性", "银保通前置银行侧账号初始口令（2017 年起各银行渠道相同）"),
                   P("account", "bfep_jzrcb", "银保通前置节点属性"), P("account", "bfep_lcb", "银保通前置节点属性"),
                   P("cidr", ctx.NET["fep"], "外联前置区页"),
                   P("ip", P_["jzrcb"]["peer"], "江州农商银行节点"), P("ip", P_["hospital"]["peer"], "医院节点"),
                   P("host", S["med"]["host"], "医疗直连前置节点")],
          # bfep_jzrcb / bfep_lcb 是银行渠道对接账号，不是管理员账号；口令是 2017 年沿用至今的厂商初始值
          risks=["plaintext_credential", "default_or_weak_password"], features=[])
