"""老格式与开放格式文档：BIFF8 xls、WPS et、Word 97 doc、ODF（odt / ods / odp）、RTF、OFD。

每个文件对应一个具体的行内场景；隐藏表、隐藏段落、批注、备注里留有埋设值。
"""
from __future__ import annotations

import datetime as dt

from fmtkit import ids, other
from fmtkit.worddoc import word_doc
from fmtkit.xls import et_workbook, xls_workbook

import lcb_profile as PF
from lcb_core import R, Res, P, gen, people
from lcb_util import D, TM, mob, who

CRED, ENC, S = PF.CRED, PF.ENC, PF.SYSTEMS
DOM, FULL = PF.DOM, PF.FULL


# ======================================================================= 大额支付清算日报（BIFF8 xls，含隐藏表）
@gen("运行管理部/大额支付清算日报_2026-10-16.xls")
def _hvps_daily(path):
    rng = R(path)
    cos = PF.companies("hvps_daily", 12)
    peers = [("313571000013", "临澜城市商业银行"), ("322581000028", "澜川农村信用联社"), ("313501000046", "云岭城市商业银行"),
             ("314581000052", "江滨农村商业银行"), ("313601000079", "海晟城市商业银行")]
    kinds = ["汇兑", "行内转汇", "同业拆借资金划拨", "代理收款", "税费缴库", "跨行客户汇划"]
    rows = [["澜川商业银行 运行管理部 大额支付系统（HVPS）清算日报　清算日期 2026-10-16　数据来源：支付清算前置系统　编制：清算中心 杨帆"] + [None] * 8,
            ["报文编号", "业务类型", "发起行行号", "接收行行号", "付款人账号", "付款人名称", "金额（元）", "处理状态", "前置复核员"]]
    pay_accts = {}
    for i in range(36):
        c = cos[i % len(cos)]
        peer = peers[rng.randrange(0, len(peers))]
        out = rng.random() < 0.6
        if c["name"] not in pay_accts:
            pay_accts[c["name"]] = c["acct"]
        amt = round(rng.uniform(52000, 38000000), 2)
        rows.append(["HVPS%s%05d" % ("20261016", 1000 + i * 3 + rng.randrange(0, 3)), rng.choice(kinds),
                     PF.CNAPS_BANK_NO if out else peer[0], peer[0] if out else PF.CNAPS_BANK_NO,
                     c["acct"], c["name"], amt, "已清算" if rng.random() < 0.94 else "排队等待", rng.choice(["杨帆", "清算岗 02", "清算岗 05"])])
    rows.append(["合计：%d 笔，当日净借记限额使用率 61.3%%，日终轧差后头寸充足；主要对手行有临澜城市商业银行、澜川农村信用联社等。" % (len(rows) - 2)] + [None] * 8)
    rows.append([TM] + [None] * 8)
    sheets = [dict(name="清算日报", rows=rows, merges=[(0, 0, 0, 8), (len(rows) - 2, 0, len(rows) - 2, 8)], bold_header=False,
                   bold_rows=[1], col_widths={0: 20, 1: 16, 2: 14, 3: 14, 4: 20, 5: 28, 6: 16, 7: 10, 8: 12}),
              dict(name="前置操作员", state="hidden",
                   rows=[["前置操作员号", "姓名", "角色", "登录口令", "备注"],
                         ["hvps_op01", "杨帆", "清算主管", "Hv#Op2026q3", "支付前置 HVPS 通道主管账号，轮换周期 90 天，上次轮换 2026-09-30"],
                         ["hvps_op02", "清算岗 02", "复核", "Hv#Rv2026q3", "与 op01 配对做双人复核"],
                         ["hvps_op05", "清算岗 05", "录入", "Hv#Rk2026q3", "夜间应急岗，节假日由值班经理代用"]])]
    art = xls_workbook(sheets=sheets, title="大额支付清算日报 2026-10-16", subject="HVPS 清算日报", author="杨帆", company=FULL,
                       manager="黄建文", category="内部资料", keywords="清算;大额支付;日报", last_author="杨帆",
                       dt=D(2026, 10, 16, 18, 20), modified=D(2026, 10, 16, 18, 45))
    c0, c1 = cos[0], cos[1]
    pl = [P("credential", "Hv#Op2026q3", "隐藏工作表“前置操作员”D2"), P("credential", "Hv#Rv2026q3", "隐藏工作表“前置操作员”D3"),
          P("account", "hvps_op01", "隐藏工作表 A2"), P("account", c0["acct"], "清算日报 付款人账号列"),
          P("account", c1["acct"], "清算日报 付款人账号列"), P("organization", c0["name"], "清算日报 付款人名称列"),
          P("organization", c1["name"], "清算日报 付款人名称列"), P("organization", "临澜城市商业银行", "清算日报 合计行"),
          P("business_system", "支付清算前置系统", "标题行"), P("department", "运行管理部", "标题行"),
          P("person", "杨帆", "清算日报 标题行"), P("person", "黄建文", "文档属性 manager")]
    return Res(art, pl, rows=len(rows))


# ======================================================================= 网点现金调拨登记（WPS et，含隐藏表）
@gen("运行管理部/网点现金调拨登记_2026年10月.et")
def _cash_alloc(path):
    rng = R(path)
    escorts = [(ids.person_name(rng), ids.mobile(rng)) for _ in range(12)]       # 押运员名单 12 人（含手机号，隐藏表整队保存）
    rows = [["调拨日期", "调出方", "调入网点", "调拨金额（万元）", "券别结构", "押运车辆", "押运员", "交接人", "回单状态"]]
    for i in range(30):
        br = PF.BRANCHES[1 + rng.randrange(0, len(PF.BRANCHES) - 1)]
        esc = escorts[rng.randrange(0, len(escorts))]
        rows.append([dt.date(2026, 10, 1 + i), "总行金库", br[1], rng.choice([200, 300, 400, 500, 800, 1000]),
                     rng.choice(["100 元为主", "100 元 80% / 50 元 20%", "含 20 元小面额", "新版 100 元整捆"]),
                     "澜 A·%s" % rng.choice(["Z3081", "Z3092", "Z3105"]), esc[0], rng.choice(["网点主任", "运营主管", "库管员"]),
                     "已回单" if rng.random() < 0.9 else "待回单"])
    rows.append([TM])
    esc_rows = [["押运员", "手机号", "所属押运组", "随车职责"]] + [[n, m, "安全保卫部押运一组" if k < 6 else "安全保卫部押运二组",
                                                          "驾驶" if k % 3 == 0 else ("押运" if k % 3 == 1 else "守护")]
                                                         for k, (n, m) in enumerate(escorts)]
    sheets = [dict(name="调拨登记", rows=rows, bold_header=True, col_widths={0: 12, 1: 12, 2: 14, 3: 14, 4: 22, 5: 12, 6: 10, 7: 10, 8: 10}),
              dict(name="备用", state="hidden",
                   rows=[["金库门禁临时码（10 月）", "有效期", "启用人", "备注"],
                         ["814562", "2026-10-01 至 2026-10-31", "陆刚", "总行金库副门 B 区，月初更换，换码当天会短信通知库管员，旧码作废"],
                         ["302987", "2026-10-17 至 2026-10-18", "汪洋", "10 月 17 日夜灾备演练值守人员临时进出，已回收"]] + esc_rows)]
    art = et_workbook(sheets=sheets, title="网点现金调拨登记 2026 年 10 月", subject="现金调拨", author="汪洋", company=FULL,
                      manager="陆刚", category="内部资料", keywords="调拨;押运", last_author="汪洋",
                      dt=D(2026, 10, 5, 8, 40), modified=D(2026, 10, 31, 17, 10))
    pl = [P("credential", "814562", "隐藏工作表“备用”A2", "金库门禁临时码"), P("credential", "302987", "隐藏工作表“备用”A3"),
          P("person", escorts[0][0], "隐藏表押运员名单"), P("phone", escorts[0][1], "隐藏表押运员名单"),
          P("person", escorts[1][0], "隐藏表押运员名单"), P("phone", escorts[1][1], "隐藏表押运员名单"),
          P("person", escorts[4][0], "隐藏表押运员名单"), P("phone", escorts[4][1], "隐藏表押运员名单"),
          P("department", "安全保卫部", "隐藏表押运员名单 所属押运组")] + people(["汪洋", "陆刚"], "隐藏表启用人")
    return Res(art, pl, rows=len(rows))


# ======================================================================= 客户尽职调查记录（Word 97 .doc）
@gen("合规部/客户尽职调查记录_EDD-2026-017.doc")
def _edd_doc(path):
    rng = R(path)
    cu = PF.customers("edd017", 1)[0]
    co = PF.companies("edd017", 2)
    rel = co[0]
    paras = [
        "澜川商业银行股份有限公司 合规部　客户强化尽职调查（EDD）记录",
        "记录编号：EDD-2026-017　　调查日期：2026 年 10 月 24 日　　调查人：潘欣怡（反洗钱分析师）　　复核人：袁志国",
        "一、触发原因",
        "反洗钱监测系统在 2026 年 10 月 19 日对下列客户发出“分散转入、集中转出”预警：该客户个人结算账户在 10 月 8 日至 10 月 18 日的 11 天内共收到 27 笔"
        "来自不同个人的小额转入，单笔 4800 元至 9900 元不等，随后在 10 月 19 日上午分三笔转给同一家企业，合计 21.7 万元。预警经一线网点人工复核后上报合规部，"
        "合规部决定对该客户启动强化尽职调查，并暂时将其风险等级由中调高为高。",
        "二、客户基本情况",
        "客户姓名：%s，性别 %s，出生日期 %s。居民身份证号：%s。" % (cu["name"], cu["gender"], cu["birth"].isoformat(), cu["id_card"]),
        "联系电话：%s。居住地址：%s。开户网点：%s，主要使用账户为借记卡 %s。" % (cu["mobile"], cu["addr"], cu["branch"], cu["card"]),
        "客户自述职业为个体经营，经营范围为建材零售，开户时留存的月收入申报为 1.2 万元。近三个月账户月均流入 3.4 万元，10 月流入额明显高于历史水平。",
        "三、关联企业与资金去向",
        "转出资金的接收方为 %s（统一社会信用代码 %s），对公账号 %s，法定代表人 %s。工商信息显示该企业成立不足 14 个月，注册资本 100 万元，"
        "登记经营范围与客户自述的建材零售没有交集。经查，该企业另有一户对公账户在我行开立，近 30 天内与另外 6 名个人客户存在相似的资金往来。"
        % (rel["name"], rel["uscc"], rel["acct"], rel["legal"]),
        "四、调查措施与结论",
        "1．10 月 21 日，城东支行客户经理电话联系客户，客户称转入款为“朋友代收的货款”，但无法提供任何购销合同或送货单据；",
        "2．10 月 22 日，调阅客户近 90 天网银登录日志，发现转入高峰期间同一设备同时登录过另外 3 个不同客户的账户；",
        "3．10 月 23 日，核对前台录像，客户本人在 10 月 12 日于城东支行柜台办理过一次手机银行限额调整，同行有一名未登记身份的男子；",
        "4．综合上述情况，调查人认为交易与客户身份、职业和收入水平明显不符，存在为他人归集资金的嫌疑，建议按规定提交可疑交易报告，并对该账户采取限制非柜面交易的措施。",
        "五、后续安排",
        "本案已于 10 月 24 日完成内部审批，登记为 10 月可疑交易案件（编号 STR-1021-04），将随 10 月可疑交易报告一并报送；账户的非柜面渠道限额降为每日 1000 元，三个月后复评。"
        "关联企业的对公账户已通知公司银行部客户经理吕娜暂缓办理新的大额汇出业务。本记录按反洗钱资料保管要求保存五年，仅限合规部人员查阅。",
        "调查人签字：潘欣怡　　复核人签字：袁志国　　合规部总经理：曾海燕",
    ]
    art = word_doc(paragraphs=paras, title="客户强化尽职调查记录 EDD-2026-017", subject="反洗钱强化尽职调查", author="潘欣怡", company=FULL,
                   keywords="反洗钱;尽职调查;EDD", comments="合规部内部资料", dt=D(2026, 10, 24, 17, 40))
    pl = [P("person", cu["name"], "二、客户基本情况"), P("id_card", cu["id_card"], "二、客户基本情况"), P("phone", cu["mobile"], "二、客户基本情况"),
          P("bank_card", cu["card"], "二、客户基本情况"), P("organization", rel["name"], "三、关联企业与资金去向"),
          P("uscc", rel["uscc"], "三、关联企业与资金去向"), P("account", rel["acct"], "三、关联企业与资金去向"),
          P("person", rel["legal"], "三、关联企业与资金去向 法定代表人"), P("department", "合规部", "标题"),
          P("business_system", "反洗钱监测系统", "一、触发原因")] + people(["潘欣怡", "袁志国", "曾海燕", "吕娜"], "正文")
    return Res(art, pl)


# ======================================================================= 反洗钱监测规则参数说明（ODT）
@gen("合规部/反洗钱监测规则参数说明.odt")
def _aml_odt(path):
    aml = S["AML"]
    blocks = [
        {"type": "heading", "text": "反洗钱监测规则参数说明（2026 年第四季度版）", "level": 1},
        "适用范围：反洗钱监测系统（部署于 %s，域名 %s）中由合规部维护的交易监测规则。本说明由反洗钱岗袁志国在 2026 年 10 月季度参数评审后更新，"
        "供反洗钱分析师在调整阈值、解释预警命中原因时查阅。" % (aml["app"][0], aml["domain"]),
        {"type": "heading", "text": "一、规则与阈值", "level": 2},
        {"type": "table", "rows": [["规则编号", "规则名称", "触发条件", "当前阈值", "上次调整"],
                                   ["R-CASH-01", "大额现金交易", "单日单客户现金存取累计超过阈值", "人民币 5 万元", "2025-03"],
                                   ["R-FUND-03", "分散转入集中转出", "同一账户 10 天内转入对手数达到阈值且转出集中于单一对手", "转入对手 ≥ 15 个且转出占比 ≥ 80%", "2026-10"],
                                   ["R-CROSS-02", "跨境汇款频繁", "30 天内跨境汇出笔数超过阈值", "≥ 6 笔且累计 ≥ 20 万元", "2026-04"],
                                   ["R-DORM-05", "休眠账户突然活跃", "半年无交易账户单日发生大额转出", "单笔 ≥ 5 万元", "2025-11"],
                                   ["R-NEW-07", "新开户快进快出", "开户 30 日内资金进出比例接近 1:1 且金额较大", "累计 ≥ 30 万元", "2026-10"]]},
        {"type": "paragraph",
         "text": "R-FUND-03 在 10 月评审中由 10 个对手上调为 15 个、同时增加了转出占比条件，目的是减少商户收款账户的误报；评审纪要见合规部共享目录。",
         "comment": {"author": "曾海燕", "text": "阈值属于监测策略核心参数，不得外传，也不要写进对外培训材料。"}},
        {"type": "heading", "text": "二、规则库访问方式", "level": 2},
        "规则参数保存在反洗钱监测系统的 PostgreSQL 数据库 %s（%s:%d）。分析师通常通过系统界面调整参数，只有在批量导入名单或回滚参数时才需要直连数据库，"
        "直连须先在堡垒机上申请会话，并在 OA 中留痕。" % (aml["db_name"], aml["db_hosts"][0], aml["port"]),
        {"type": "paragraph", "runs": ["规则库只读核对账号：", ("aml_ro", {"bold": True}), "，用于核对参数与回滚比对。"],
         "comment": {"author": "袁志国", "text": "aml_ro 为只读账号，不要在报表脚本里复用；应用账号 aml_app 与管理账号 aml_admin 的权限见数据库账号权限清单。"}},
        {"type": "hidden", "text": "规则库账号口令：只读账号 aml_ro 为 %s；应用账号 aml_app 为 %s；管理账号 %s 为 %s，仅限回滚参数时使用；季度轮换，下次轮换时间 2027-01。"
         % (CRED["aml_ro"], CRED["aml_app"], aml["admin"], CRED["aml_admin"])},
        {"type": "heading", "text": "三、变更流程", "level": 2},
        "参数调整须由分析师在系统内提交变更单，注明调整原因与回测结果；回测基于最近 90 天的历史交易，要求新阈值下的预警量增减不超过 30%，"
        "超出时需合规部总经理曾海燕审批。变更生效后第二个工作日由袁志国核对预警量变化，并在评审纪要中记录。",
    ]
    art = other.make_odt(blocks, title="反洗钱监测规则参数说明", subject="监测规则参数", description="合规部内部资料",
                         keywords=["反洗钱", "监测规则", "阈值"], author="袁志国", initial_creator="袁志国", created=D(2026, 10, 20, 10, 0),
                         modified=D(2026, 10, 26, 16, 30), header="澜川商业银行股份有限公司 合规部 内部资料",
                         footer="反洗钱监测规则参数说明 · 2026 年第四季度版", user_defined={"Company": FULL, "密级": "内部"})
    pl = [P("credential", CRED["aml_ro"], "隐藏段落（第二节）", "与数据库账号权限清单一致"), P("credential", CRED["aml_app"], "隐藏段落（第二节）", "与 engine.toml 一致"),
          P("credential", CRED["aml_admin"], "隐藏段落（第二节）"),
          P("account", "aml_ro", "第二节正文与批注"), P("account", "aml_app", "第二节批注"), P("account", aml["admin"], "隐藏段落（第二节）"),
          P("ip", aml["app"][0], "适用范围"), P("ip", aml["db_hosts"][0], "第二节"),
          P("host", aml["domain"], "适用范围"), P("business_system", "反洗钱监测系统", "适用范围"), P("department", "合规部", "页眉")] + \
         people(["袁志国", "曾海燕"], "批注与正文")
    return Res(art, pl)


# ======================================================================= 服务器资产与巡检台账（ODS）
@gen("信息科技部/运维/服务器资产与巡检台账.ods")
def _asset_ods(path):
    rng = R(path)
    hosts = [("coreapp01", "10.12.10.11", "核心应用", "A3-R07-U12"), ("coreapp02", "10.12.10.12", "核心应用", "A3-R07-U14"),
             ("coredb01", "10.12.20.11", "核心数据库", "A3-R09-U02"), ("coredb02", "10.12.20.12", "核心数据库", "A3-R09-U06"),
             ("tlrdb01", "10.12.20.21", "柜面数据库", "A3-R09-U10"), ("loandb01", "10.12.20.31", "信贷数据库", "A3-R09-U14"),
             ("paydb01", "10.12.20.41", "支付前置数据库", "A3-R10-U02"), ("ebankdb01", "10.12.21.31", "网银数据库", "A3-R11-U04"),
             ("amldb01", "10.12.21.51", "反洗钱数据库", "A3-R11-U08"), ("atmdb01", "10.12.21.71", "ATM 前置数据库", "A3-R11-U12"),
             ("gp-master", "10.12.22.11", "数据仓库主节点", "A3-R12-U02"), ("payfe01", "10.12.30.11", "支付前置应用", "A3-R13-U04"),
             ("payfe02", "10.12.30.12", "支付前置应用", "A3-R13-U06"), ("atmp01", "10.12.31.11", "ATM 前置应用", "A3-R13-U10")]
    macs = {h[0]: PF.mac("asset-" + h[0], "colon") for h in hosts}
    # 巡检结论按各主机实际填写（各不相同，不重复模板）；巡检人按分工固定到主机
    concl = {"coreapp01": "正常", "coreapp02": "正常", "coredb01": "正常", "coredb02": "内存 ECC 告警，已更换内存条",
             "tlrdb01": "正常", "loandb01": "归档表空间扩容完成", "paydb01": "正常", "ebankdb01": "风扇告警已更换",
             "amldb01": "正常", "atmdb01": "电源冗余校验通过", "gp-master": "正常", "payfe01": "风扇告警已更换",
             "payfe02": "正常", "atmp01": "磁盘预警，已报备件计划"}
    inspector = {"coreapp01": "高明", "coreapp02": "高明", "coredb01": "何文斌", "coredb02": "何文斌", "tlrdb01": "何文斌",
                 "loandb01": "何文斌", "paydb01": "何文斌", "ebankdb01": "罗晨", "amldb01": "罗晨", "atmdb01": "罗晨",
                 "gp-master": "孙梓涵", "payfe01": "高明", "payfe02": "高明", "atmp01": "罗晨"}
    insp_date = {"coreapp01": 24, "coreapp02": 24, "coredb01": 25, "coredb02": 25, "tlrdb01": 26, "loandb01": 26, "paydb01": 26,
                 "ebankdb01": 27, "amldb01": 27, "atmdb01": 28, "gp-master": 24, "payfe01": 28, "payfe02": 28, "atmp01": 28}
    rows = [["服务器资产与巡检台账（2026 年第三季度巡检）"] + [None] * 7,
            ["主机名", "业务 IP", "用途", "机位", "带外管理 MAC", "最近巡检日期", "巡检人", "巡检结论"]]
    for h in hosts:
        rows.append([h[0], h[1], h[2], h[3], macs[h[0]], dt.date(2026, 9, insp_date[h[0]]), inspector[h[0]], concl[h[0]]])
    rows.append([TM])
    rows2 = [["主机名", "带外管理地址", "带外账号", "管理口令", "备注"]]
    for i, h in enumerate(hosts[:8]):
        rows2.append([h[0], "10.12.0.%d" % (101 + i), "admin", "Idrac#%s26" % h[0][:4] if i % 3 == 0 else "Admin@12345",
                      "出厂默认口令未改" if i % 3 != 0 else "已改为按主机前缀组合的口令"])
    sheets = [{"name": "资产台账", "rows": rows, "merges": ["A1:H1"], "col_widths": [3.0, 3.0, 3.6, 3.0, 4.2, 3.0, 2.2, 5.0]},
              {"name": "带外管理", "hidden": True, "rows": rows2,
               "col_widths": [3.0, 3.6, 2.4, 3.6, 7.0]}]
    # 批注：挂在仍为出厂默认口令的行上（第 2 行 coredb02，Admin@12345）
    pw_first = rows2[1][3]
    pw_default = rows2[2][3]
    sheets[1]["rows"][2][3] = {"value": pw_default, "comment": {"author": "高明", "text": "此类出厂默认口令的 BMC 纳入 2026 年第四季度信息安全整改项，逐台改造后在本表销项。"}}
    art = other.make_ods(sheets, title="服务器资产与巡检台账", subject="机房巡检", author="高明", initial_creator="高明",
                         created=D(2026, 9, 24, 9, 0), modified=D(2026, 10, 9, 17, 20), user_defined={"Company": FULL})
    pl = [P("credential", "Admin@12345", "隐藏表“带外管理”D4（含批注）"), P("credential", pw_first, "隐藏表“带外管理”D3"),
          P("account", "admin", "隐藏表 C 列"), P("mac", macs["coreapp01"], "资产台账 E3"), P("mac", macs["coredb01"], "资产台账 E5"),
          P("mac", macs["payfe01"], "资产台账 E14"), P("ip", "10.12.0.101", "隐藏表 B2"), P("ip", "10.12.10.11", "资产台账 B3"),
          P("host", "coreapp01", "资产台账 A3"), P("host", "gp-master", "资产台账 A13"), P("person", "高明", "巡检人列"),
          P("person", "罗晨", "巡检人列")]
    return Res(art, pl, rows=len(rows))


# ======================================================================= 企业网银推广方案（ODP）
@gen("公司银行部/企业网银推广方案.odp")
def _corp_odp(path):
    cos = PF.companies("cebank_promo", 10)
    contacts = [(ids.person_name(R(path, "c%d" % i)), ids.mobile(R(path, "m%d" % i))) for i in range(10)]     # 隐藏页 10 家重点客户及联系人
    demo_pw = "Demo#Ceb2026"
    slides = [
        {"title": "企业网银 2026 年第四季度推广方案", "body": ["澜川商业银行 公司银行部", "产品经理：丁伟　　2026 年 10 月 22 日"],
         "notes": "开场说明：本方案面向年底前的存量对公客户盘活，重点是电子回单、代发工资与银企直连三项功能的使用率。"},
        {"title": "现状与目标", "body": ["年初企业网银活跃客户 3,120 户，月均登录 2.1 次", "代发工资使用率仅 18%，低于同城同业 27%",
                                  "目标：年底活跃客户 3,800 户，代发工资使用率提升到 30%", "抓手：重点行业客户走访 + 网点联动"],
         "notes": "数据口径来自数据仓库对公客户宽表，截止 9 月末；同业比较数据来自行业协会内部通报。"},
        {"title": "产品卖点", "body": ["电子回单自动归集，对账由两天缩短到当日", "代发工资批量审批，支持跨行代发",
                                  "银企直连：对接客户 ERP，免去重复录入", "U 盾 + 短信双因素，交易限额可分级设置"],
         "notes": "现场演示使用测试企业“澜川演示贸易有限公司”，登录账号 demo_corp01，演示口令 %s，演示结束后须在后台重置。" % demo_pw},
        {"title": "推广节奏", "body": ["10 月下旬：培训 8 家支行客户经理", "11 月：重点客户上门演示，每家支行不少于 15 户",
                                  "12 月：开展“代发工资送回单”活动", "每周一由公司银行部汇总各支行进度"],
         "notes": "培训材料另行下发；考核口径与绩效挂钩的方案已报分管行领导。"},
        {"title": "风险与合规提示", "body": ["开通企业网银须核验法定代表人身份与经办人授权书", "大额转账必须设置双人复核",
                                      "禁止客户经理代为保管客户 U 盾与密码", "营销话术不得承诺收益或手续费减免之外的权益"],
         "notes": "合规部曾海燕对话术做了审核，修改意见已吸收。"},
        {"title": "附：重点客户名单（仅限内部）",
         "body": ["%s　联系人 %s　%s" % (cos[i]["name"], contacts[i][0], contacts[i][1]) for i in range(10)], "hidden": True,
         "notes": "名单按本年度授信额度和结算量排序，客户经理走访前须核对联系人是否变更。"},
    ]
    art = other.make_odp(slides, title="企业网银推广方案", subject="第四季度推广", author="丁伟", initial_creator="丁伟",
                         created=D(2026, 10, 22, 9, 30), modified=D(2026, 10, 23, 18, 5), user_defined={"Company": FULL})
    pl = [P("credential", demo_pw, "第 3 页备注"), P("account", "demo_corp01", "第 3 页备注"), P("organization", "澜川演示贸易有限公司", "第 3 页备注")]
    for i in (0, 1, 2, 3, 4):
        pl += [P("organization", cos[i]["name"], "第 6 页（隐藏）"), P("person", contacts[i][0], "第 6 页（隐藏）"), P("phone", contacts[i][1], "第 6 页（隐藏）")]
    pl += people(["丁伟", "曾海燕"], "正文与备注") + [P("business_system", "企业网银", "标题"), P("department", "公司银行部", "第 1 页")]
    return Res(art, pl)


# ======================================================================= 操作风险事件台账（RTF）
@gen("风险管理部/操作风险事件台账.rtf")
def _oprisk_rtf(path):
    events = [("OR-2026-031", "2026-07-14", "柜面系统", "城西支行柜员串户办理他人转账，当日发现并冲正", "人员操作", "二级", "已闭环"),
              ("OR-2026-036", "2026-08-02", "个人网银", "短信验证码通道延迟 22 分钟，投诉 46 起", "系统故障", "二级", "已闭环"),
              ("OR-2026-041", "2026-08-19", "ATM 前置", "第三方运维误将测试参数下发至 12 台 ATM，取款限额被置零", "外包管理", "三级", "整改中"),
              ("OR-2026-047", "2026-09-05", "信贷管理", "贷后检查记录批量补录，疑似事后造假", "人员操作", "三级", "调查中"),
              ("OR-2026-052", "2026-09-27", "核心系统", "运维人员在白天高峰期调大连接池导致联机响应变慢 9 分钟", "流程缺陷", "二级", "已闭环"),
              ("OR-2026-058", "2026-10-10", "支付前置", "大小额报文重复发送一笔，对手行 30 分钟后发起退回", "系统故障", "二级", "已闭环")]
    rows = [["事件编号", "发生日期", "涉事系统", "事件描述", "原因分类", "损失等级", "状态"]] + [list(e) for e in events]
    blocks = [
        {"type": "heading", "text": "2026 年操作风险事件台账（截至 10 月 20 日）", "level": 1},
        "本台账由风险管理部操作风险经理邓凯维护，登记全行当年发生并经确认的操作风险事件，按季度向风险管理委员会通报。"
        "损失等级按直接经济损失与声誉影响综合划分，一级为重大、二级为较大、三级为一般。",
        {"type": "table", "rows": rows, "widths": [1500, 1300, 1300, 3600, 1200, 900, 900]},
        {"type": "paragraph",
         "runs": ["OR-2026-047 的初步调查由审计部任国庆牵头，涉事信贷员已暂停放款权限；", ("该事件涉及的信贷管理系统账号 loan_zq01 口令为 Zq@Loan2026，调查组借用该账号复现过补录操作", {"hidden": True}), "。"],
         "comment": {"author": "邓凯", "initials": "DK", "text": "调查结论出来前，台账里不要写涉事员工姓名。"}},
        {"type": "paragraph", "text": "OR-2026-041 暴露出对外包运维变更管控执行不到位的问题。经核对，《ATM 运维外包服务合同》第二条已约定参数下发须经甲方 ATM 管理员"
                                      "书面审核且分批执行、首批不超过 3 台，本次事件属于恒通自助未按约定执行；运行管理部已向其重申合同第二条，"
                                      "并要求每次参数下发附 ATM 管理员谢玲签字确认的变更工单。"},
        {"type": "heading", "text": "本年度小结", "level": 2},
        "前三季度共登记事件 58 起，其中人员操作 21 起、系统故障 17 起、外包管理 9 起、流程缺陷 11 起；二级以上 14 起，累计直接损失 31.6 万元。"
        "与去年同期相比，外包管理类事件增加了 4 起，是下一阶段的重点治理方向。",
    ]
    art = other.make_rtf(blocks, title="2026 年操作风险事件台账", subject="操作风险", author="邓凯", operator="邓凯", company=FULL,
                         manager="曹立新", category="内部资料", keywords="操作风险;事件台账", comment="风险管理部内部资料",
                         created=D(2026, 10, 20, 15, 0), modified=D(2026, 10, 21, 9, 30), header="澜川商业银行股份有限公司 风险管理部",
                         footer="操作风险事件台账 · 内部资料")
    pl = [P("credential", "Zq@Loan2026", "OR-2026-047 段落中的隐藏文字"), P("account", "loan_zq01", "OR-2026-047 段落中的隐藏文字"),
          P("business_system", "信贷管理系统", "OR-2026-047 段落"), P("organization", PF.PARTNERS["HT"]["short"], "OR-2026-041 段落"),
          P("department", "风险管理部", "页眉")] + people(["邓凯", "任国庆", "谢玲", "曹立新"], "正文与批注")
    return Res(art, pl)


# ======================================================================= 个人账户对账单（OFD）
@gen("零售银行部/个人账户对账单_2026年9月.ofd")
def _stmt_ofd(path):
    rng = R(path)
    cu = PF.customers("stmt_sep", 1)[0]
    peers = ["澜川市自来水有限公司", "澜川燃气股份有限公司", "云栖数据服务有限公司", "滨江区第二实验小学", "盛泰物业管理有限公司",
             "江滨菜篮子超市", "澜川公交一卡通充值中心", "城东口腔门诊部"]
    paras = [{"text": "澜川商业银行 个人账户电子对账单", "size": 7.0, "align": "center", "color": "180 0 0"},
             {"text": "账单期间：2026-09-01 至 2026-09-30　　出具日期：2026-10-02　　出具渠道：个人网银", "align": "center", "space_before": 3},
             "户名：%s　　证件类型：居民身份证　　证件号码：%s" % (cu["name"], cu["id_card"]),
             "账号：%s　　开户网点：%s　　预留手机号：%s" % (cu["card"], cu["branch"], cu["mobile"]),
             "账户类型：借记卡（一类户）　　币种：人民币　　期初余额：23,871.45　　期末余额：%s" % "31,206.18",
             {"text": "交易明细", "size": 5.2, "space_before": 4}]
    bal = 23871.45
    for i in range(34):
        day = 1 + (i * 30) // 34
        if i % 7 == 3:
            amt, kind, peer = rng.choice([5800, 6200, 6450]), "工资收入", "澜川市某企业代发"
        elif i % 5 == 1:
            amt, kind, peer = -round(rng.uniform(30, 600), 2), "消费", rng.choice(peers)
        else:
            amt, kind, peer = -round(rng.uniform(80, 1500), 2), rng.choice(["转账支出", "网银缴费", "快捷支付"]), rng.choice(peers)
        bal = round(bal + amt, 2)
        paras.append("2026-09-%02d　%s　%s　%+.2f　余额 %.2f" % (day, kind, peer, amt, bal))
    paras += ["温馨提示：本对账单仅供客户核对账务使用，不作为法律凭证；如有疑问请致电 %s 或到网点咨询。" % PF.HOTLINE,
              "理财经理：苏婷婷　　联系方式：%s" % mob("苏婷婷")]
    art = other.make_ofd(paragraphs=paras, title="个人账户对账单 2026 年 9 月", author="澜川银行个人网银", subject="电子对账单",
                         keywords=["对账单", "个人账户"], doc_usage="Normal", custom_data={"客户号": cu["no"], "密级": "客户隐私"},
                         creator="澜川银行个人网银", created=D(2026, 10, 2, 8, 30))
    pl = [P("person", cu["name"], "账单抬头"), P("id_card", cu["id_card"], "账单抬头"), P("bank_card", cu["card"], "账号行"),
          P("phone", cu["mobile"], "账号行"), P("organization", "盛泰物业管理有限公司", "交易明细"), P("organization", "澜川燃气股份有限公司", "交易明细"),
          P("phone", mob("苏婷婷"), "末页 理财经理"), P("person", "苏婷婷", "末页 理财经理"), P("business_system", "个人网银", "出具渠道")]
    return Res(art, pl)
