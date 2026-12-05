"""表格类：xlsx / xlsm / xls / et / ods，以及图示 vsdx / drawio。"""
from __future__ import annotations

import datetime as _dt

from fmtkit import ids, xls
from fmtkit.drawio import make_drawio
from fmtkit.odf import make_ods
from fmtkit.ooxml.xlsx import XlsxBuilder, XlsxCell
from fmtkit.vsdx import make_vsdx

from ._util import MARK, P, dt

HALLS = ["高新区信通路营业厅", "老城区解放路营业厅", "开发区科创营业厅", "滨湖新城营业厅", "城东万达营业厅", "沧澜大学校园营业厅",
         "火车站便民营业厅", "临江县城营业厅", "青川镇授权代理点", "南湾工业园代理点"]
CHANNELS = ["自有厅", "自有厅", "自有厅", "自有厅", "合作厅", "校园厅", "合作厅", "自有厅", "代理商", "代理商"]


def build(c, ctx):
    _rn_audit(c, ctx)
    _account_ledger(c, ctx)
    _idc_racks(c, ctx)
    _enterprise_lines(c, ctx)
    _outage_xlsm(c, ctx)
    _staff_directory(c, ctx)
    _payment_xls(c, ctx)
    _noc_roster_et(c, ctx)
    _tariff_ods(c, ctx)
    _metro_vsdx(c, ctx)
    _core5g_drawio(c, ctx)


def _rn_audit(c, ctx):
    rel = "实名制/2026年9月新入网用户实名登记稽核抽样.xlsx"
    rng = c.rng(rel)
    rows = [["2026 年 9 月新入网移动用户实名登记稽核抽样（客户服务中心实名制稽核组）"] + [""] * 11,
            ["序号", "用户信息", "", "", "", "受理信息", "", "", "核验结果", "", "", "联系人号码"],
            ["", "姓名", "证件号码", "入网号码", "入网日期", "受理厅店", "营业员工号", "渠道类型", "人像比对分值",
             "该证在网号码数", "稽核结论", "第二联系号码"]]
    # 各厅店按业务量加权抽样，抽样数与存疑数带自然波动
    weights = [96, 88, 70, 62, 55, 48, 44, 52, 34, 30]
    total_w = sum(weights)
    halls_used = {h: 0 for h in range(len(HALLS))}
    seen, recs, hall_of = set(), [], []
    while len(recs) < 530:
        n = ids.person_name(rng)
        if n in seen:
            continue
        seen.add(n)
        pick = rng.randrange(total_w)
        acc = 0
        for h, w in enumerate(weights):
            acc += w
            if pick < acc:
                break
        halls_used[h] += 1
        birth = _dt.date(1958 + rng.randrange(48), 1 + rng.randrange(12), 1 + rng.randrange(28))
        recs.append((n, ids.id_card(rng, birth=birth), ids.mobile(rng), ids.mobile(rng)))
        hall_of.append(h)
    flagged = []
    infos = []
    for i, (n, idc, mob, alt) in enumerate(recs):
        h = hall_of[i]
        ops = [o for o in ctx.OPERATORS if o["hall"] == HALLS[h]]
        op = ops[rng.randrange(len(ops))]
        score = round(0.80 + rng.random() * 0.19, 3)
        cnt = 1 + rng.randrange(5) if h < 8 else 3 + rng.randrange(4)
        concl = ""
        if cnt > 5 or (score < 0.86 and h >= 8):
            concl = "存疑，转核查"
            flagged.append(i)
        elif score < 0.86:
            concl = "临界通过，复核"
        else:
            concl = "合规"
        infos.append((n, idc, mob, alt, h, op, score, cnt, concl))
    # 首条存疑行：在网号码数定为 6，与批注口径一致
    r0i = flagged[0]
    n0, idc0, mob0, alt0, h0, op0, s0, c0, cc0 = infos[r0i]
    infos[r0i] = (n0, idc0, mob0, alt0, h0, op0, s0, 6, cc0)
    for i, (n, idc, mob, alt, h, op, score, cnt, concl) in enumerate(infos):
        rows.append([i + 1, n, idc, mob, _dt.date(2026, 9, 1 + i % 30), HALLS[h],
                     op["op_id"], CHANNELS[h], score, cnt, concl, alt])
    b = XlsxBuilder(dt=dt(10, 9, 17))
    b.add_sheet("抽样明细", rows, merges=["A1:L1", "A2:A3", "B2:E2", "F2:H2", "I2:K2"], hidden_cols=["L"],
                freeze="C4", col_widths={"C": 21, "D": 13, "F": 20})
    r0 = r0i + 4
    b.sheet("抽样明细").comment("K%d" % r0, "该证在网号码达 6 张（一证五号上限），受理工号已暂停代理点新增受理权限，"
                             "转网络安全部核查涉诈风险。", author="温晓光")
    stat = [["厅店", "渠道", "抽样数", "存疑数"]]
    for h, name in enumerate(HALLS):
        idx = [i for i in range(len(infos)) if hall_of[i] == h]
        stat.append([name, CHANNELS[h], len(idx), sum(1 for i in idx if i in flagged)])
    b.add_sheet("按厅店汇总", stat)
    b.properties(title="新入网用户实名登记稽核抽样", creator="温晓光", last_modified_by="柳青",
                 company=ctx.ORG["branch"], keywords="实名制;稽核;" + MARK, description="2026 年 9 月抽样")
    art = b.build()
    pl = []
    for k, (n, idc, mob, alt, h, op, score, cnt, concl) in enumerate(infos[:30]):
        r = k + 4
        pl += [P("person", n, "抽样明细!B%d" % r), P("id_card", idc, "抽样明细!C%d" % r),
               P("phone", mob, "抽样明细!D%d" % r)]
    pl += [P("phone", infos[k][3], "抽样明细!L%d（隐藏列）" % (k + 4)) for k in range(6)]
    pl += [P("person", "温晓光", "批注作者 / 文档属性"), P("organization", ctx.ORG["branch"], "文档属性 Company")]
    c.add(rel, art, fmt="xlsx",
          scenario="客户服务中心实名制稽核专员温晓光 10 月初汇总的 9 月新入网用户实名登记抽样表，530 条记录含证件号与入网号码，"
                   "各厅店按业务量加权抽样，第二联系号码列被隐藏",
          planted=pl, risks=["bulk_pii_exposure", "sensitive_hidden_content"],
          features=["large_table", "merged_cells", "multi_row_header", "hidden_column", "comment", "doc_properties"])


def _account_ledger(c, ctx):
    rel = "IT支撑中心/网元与支撑系统账号台账（2026年6月复核）.xlsx"
    S, DV = ctx.SYS, ctx.DEVICES
    rng = c.rng(rel)
    owners = {"billing": "费俊岭", "crm": "许佳宁", "omc": "冯雅琴", "5gc": "卫宸浩", "dns": "魏一鸣", "aaa": "韩旭",
              "sms": "柯砚青", "idc": "景小雨", "cdn": "陆欣妍", "itsm": "陆欣妍", "rnv": "许佳宁", "tms": "彭晓峰",
              "sig": "葛天宇", "ad": "韩旭", "bastion": "庞宇"}
    rows = [["序号", "系统 / 网元", "主机名", "IP 地址", "所在网络", "数据库 / 服务", "管理账号", "责任人", "厂家", "复核日期"]]
    for i, s in enumerate(ctx.SYSTEMS):
        rows.append([i + 1, s["name"], s["host"], s["ip"], s["zone"], s["db"], s["admin"], owners[s["key"]], s["vendor"],
                     "2026-06-%02d" % (8 + i)])
    devs = [("出口路由器", DV["cr"]["name"], DV["cr"]["ip"], "netops", "苏婉清", "澄峰网络"),
            ("BRAS", DV["bras"]["name"], DV["bras"]["ip"], "netops", "程子昂", "澄峰网络"),
            ("汇聚交换机", DV["agg"]["name"], DV["agg"]["ip"], "netops", "苏婉清", "澄峰网络"),
            ("OLT", DV["olt"]["name"], DV["olt"]["ip"], "root", "程子昂", "澄峰网络"),
            ("IDC 出口防火墙", DV["idc_fw"]["name"], DV["idc_fw"]["ip"], "admin", "关志强", "—"),
            ("TACACS+ 服务器", DV["tacacs"]["name"], DV["tacacs"]["ip"], "root", "庞宇", "—")]
    for j, d in enumerate(devs):
        rows.append([len(rows), d[0], d[1], d[2], "管理网", "—", d[3], d[4], d[5], "2026-06-%02d" % (24 + j % 4)])
    more = [("BRAS", "CL-LG-BRAS-02", "172.22.0.12", "netops", "程子昂"),
            ("BRAS", "CL-DH-BRAS-03", "172.22.0.13", "netops", "程子昂"),
            ("汇聚交换机", "CL-LG-AGG-SW02", "172.22.0.22", "netops", "苏婉清"),
            ("汇聚交换机", "CL-DH-AGG-SW03", "172.22.0.23", "netops", "苏婉清"),
            ("OLT", "CL-GX-OLT-01", "172.22.0.31", "root", "程子昂"),
            ("OLT", "CL-GX-OLT-02", "172.22.0.32", "root", "程子昂"),
            ("OLT", "CL-LG-OLT-01", "172.22.0.38", "root", "程子昂"),
            ("5GC AMF", "CL-AMF-01", "172.22.20.11", "nfadmin", "卫宸浩"),
            ("5GC SMF", "CL-SMF-01", "172.22.20.12", "nfadmin", "卫宸浩"),
            ("5GC UPF", "CL-UPF-GX01", "172.22.20.13", "nfadmin", "卫宸浩"),
            ("信令探针", "CL-SIG-PRB01", "172.22.30.31", "sigops", "葛天宇"),
            ("DNS 递归", "dns02." + ctx.D, "10.131.10.54", "dnsops", "魏一鸣")]
    for j, d in enumerate(more):
        rows.append([len(rows), d[0], d[1], d[2], "管理网" if d[2].startswith("172.") else "IT 支撑网", "—", d[3], d[4],
                     "澄峰网络" if d[2].startswith("172.") else "—", "2026-06-%02d" % (26 + j % 4)])
    pw_rows = [["主机名", "账号", "口令", "备注"]]
    for s in ctx.SYSTEMS:
        pw_rows.append([s["host"], s["admin"], s["pw"], "厂家驻场共用" if s["vendor"] != "—" else ""])
    pw_rows += [["城域网全部路由交换设备", "netops", ctx.PW["net"], "本地应急账号，TACACS 不可用时使用"],
                ["TACACS+ 共享密钥", "—", ctx.PW["tacacs"], "所有设备相同"],
                ["SNMP 读写团体名", "—", ctx.PW["snmp_rw"], "OMC 与 Zabbix 共用"],
                [DV["olt"]["name"], "root", "admin", "OLT 出厂口令，割接时改"]]
    oss_ak, oss_sk = ids.aliyun_keys(rng)
    obs_ak, obs_sk = ctx.OBJSTORE["ak"], ctx.OBJSTORE["sk"]
    key_rows = [["用途", "AccessKey ID", "AccessKey Secret", "负责人"],
                ["话单归档冷备份（对象存储试点）", oss_ak, oss_sk, "费俊岭"],
                ["营业厅 App 图片与实名照片中转桶（%s）" % ctx.OBJSTORE["bucket"], obs_ak, obs_sk, "彭晓峰"],
                ["CDN 日志回传接口", S["cdn"]["admin"], S["cdn"]["pw"], "陆欣妍"]]
    b = XlsxBuilder(dt=dt(6, 30, 18))
    b.add_sheet("账号清单", rows, freeze="C2",
                comments={"G4": ("冯雅琴", "omcadmin 澄峰网络工程师也在用，计划下半年按人分配账号。"),
                          "G15": ("韩旭", "域管理员口令 6 月已更换：%s" % S["ad"]["pw"])})
    b.add_sheet("口令", pw_rows, state="hidden")
    b.add_sheet("云存储密钥", key_rows, state="veryHidden")
    b.properties(title="网元与支撑系统账号台账", creator="庞宇", last_modified_by="韩旭", company=ctx.ORG["branch"],
                 keywords="账号台账;复核;" + MARK, description="IT 支撑中心与网络运维中心联合复核")
    art = b.build()
    pl = [P("credential", s["pw"], "口令!C%d（隐藏表）" % (i + 2), "%s %s 口令" % (s["name"], s["admin"]))
          for i, s in enumerate(ctx.SYSTEMS)]
    n = len(ctx.SYSTEMS) + 2
    pl += [P("credential", ctx.PW["net"], "口令!C%d（隐藏表）" % n, "网络设备 netops 应急口令"),
           P("credential", ctx.PW["tacacs"], "口令!C%d（隐藏表）" % (n + 1), "TACACS+ 共享密钥"),
           P("credential", ctx.PW["snmp_rw"], "口令!C%d（隐藏表）" % (n + 2), "SNMP 读写团体名"),
           P("credential", "admin", "口令!C%d（隐藏表）" % (n + 3), "OLT root 出厂口令"),
           P("credential", S["ad"]["pw"], "账号清单!G15 批注", "域管理员口令")]
    pl += [P("account", s["admin"], "账号清单!G%d" % (i + 2)) for i, s in enumerate(ctx.SYSTEMS[:10])]
    pl += [P("host", s["host"], "账号清单!C%d" % (i + 2)) for i, s in enumerate(ctx.SYSTEMS)]
    pl += [P("business_system", s["name"], "账号清单!B%d" % (i + 2)) for i, s in enumerate(ctx.SYSTEMS)]
    pl += [P("ip", d[2], "账号清单 设备行") for d in devs]
    pl += [P("access_key", oss_ak, "云存储密钥!B2（深度隐藏表）"), P("access_key", oss_sk, "云存储密钥!C2（深度隐藏表）"),
           P("access_key", obs_ak, "云存储密钥!B3（深度隐藏表）"), P("access_key", obs_sk, "云存储密钥!C3（深度隐藏表）")]
    c.add(rel, art, fmt="xlsx",
          scenario="等保复测前庞宇牵头、韩旭 6 月逐行核对的网元与支撑系统账号台账：首表列 15 个系统和 18 台网元的管理账号，口令另放在隐藏表，云存储 AccessKey 藏在深度隐藏表",
          planted=pl, risks=["plaintext_credential", "privileged_account_exposure", "sensitive_hidden_content",
                             "password_reuse", "default_or_weak_password"],
          features=["hidden_sheet", "very_hidden_sheet", "comment", "doc_properties"])


def _idc_racks(c, ctx):
    rel = "IDC事业部/IDC机柜上架单汇总（2026Q3）.xlsx"
    rng = c.rng(rel)
    # 按客户分块登记：同一客户集中机房排，不同客户机柜数不同；末尾两行为例外（退回换件）
    blocks = [
        # (客户, 排, 机柜数, 设备类型池, 施工人, 业务公网地址段)
        ("高新区智慧城市运营中心", "C", 12, ["2U 通用服务器", "1U 计算节点"], "欧阳晨", "203.0.113.88/29"),
        ("沧澜星河游戏科技有限公司", "D", 8, ["GPU 服务器", "2U 通用服务器", "万兆接入交换机"], "欧阳晨", "203.0.113.64/29"),
        ("沧澜市医保信息中心", "E", 6, ["4U 存储服务器", "1U 计算节点", "2U 通用服务器"], "狄飞", "203.0.113.80/29"),
        ("澜湾跨境电商有限公司", "E", 8, ["1U 计算节点", "2U 通用服务器"], "狄飞", "203.0.113.72/29"),
        ("九域通信 CDN 节点", "F", 8, ["2U 通用服务器", "万兆接入交换机", "负载均衡设备"], "狄飞", "—"),
    ]
    u_of = {"1U 计算节点": ("U03", "U03"), "万兆接入交换机": ("U01", "U01"), "负载均衡设备": ("U05", "U06"),
            "2U 通用服务器": ("U08", "U09"), "4U 存储服务器": ("U15", "U18"), "GPU 服务器": ("U20", "U23")}
    rows = [["上架单号", "客户", "机房 / 机柜", "U 位", "设备类型", "带外地址", "序列号", "管理口 MAC", "施工人",
             "业务公网地址", "上架日期"]]
    macs, oob = [], []
    sn_no = 0
    for cust, rank, n, models, builder, pub_seg in blocks:
        for k in range(n):
            sn_no += 1
            rack = "%s%02d" % (rank, k + 1)
            model = models[k % len(models)]
            if model == "GPU 服务器" and k >= 1:
                model = ["GPU 服务器", "2U 通用服务器"][k % 2]
            lo, hi = u_of[model]
            mac = ids.mac_address(rng, style="dash")
            macs.append(mac)
            oob.append("10.131.51.%d" % (20 + sn_no - 1))
            rows.append(["SJ-2026Q3-%03d" % sn_no, cust, "3 号机房 %s 排 %s" % (rank, rack),
                         "%s-%s" % (lo, hi), model, oob[-1],
                         "SN%s%06d" % ("ABHKMR"[sn_no % 6], rng.randrange(10 ** 6)), mac, builder, pub_seg,
                         _dt.date(2026, 7 if sn_no <= 14 else (8 if sn_no <= 30 else 9), 3 + (sn_no * 2) % 27)])
    # 例外行：一台到货外观变形退回换货、一台交换机到货即换件
    for note in [("SJ-2026Q3-043", "澜湾跨境电商有限公司", "3 号机房 E 排 E07", "U03-U03", "1U 计算节点（到货外观变形，退回换货）", "—"),
                 ("SJ-2026Q3-044", "九域通信 CDN 节点", "3 号机房 F 排 F08", "U01-U01", "万兆接入交换机（开箱自检失败，厂商换件）", "—")]:
        mac = ids.mac_address(rng, style="dash")
        macs.append(mac)
        rows.append([note[0], note[1], note[2], note[3], note[4], note[5],
                     "SN%s%06d" % ("ABHKMR"[rng.randrange(6)], rng.randrange(10 ** 6)), mac, "欧阳晨", "—",
                     _dt.date(2026, 9, 12)])
    start = len(rows) + 1
    notes = [["现场记录", "医保 E01 柜存储服务器带外口默认账号 ADMIN / ADMIN，客户要求我方代为初始化"],
             ["现场记录", "星河游戏 D02 柜 GPU 服务器带外口令 Xh@Idc2026，客户运维 13 号前自行修改"],
             ["现场记录", "机房门禁临时卡 3F-T07 已交施工方，口令锁柜密码 306915"]]
    rows += [n + [""] * 9 for n in notes]
    b = XlsxBuilder(dt=dt(9, 30, 18))
    b.add_sheet("上架单", rows, hidden_rows=list(range(start, start + len(notes))), freeze="C2",
                col_widths={"B": 28, "H": 20})
    b.add_sheet("机柜容量", [["机房", "机柜数", "已用", "可用"], ["3 号机房 C 排", 24, 21, 3], ["3 号机房 D 排", 24, 18, 6],
                           ["3 号机房 E 排", 24, 14, 10], ["3 号机房 F 排", 24, 8, 16]])
    b.properties(title="IDC机柜上架单汇总2026Q3", creator="景小雨", company=ctx.ORG["branch"], keywords="IDC;上架;" + MARK)
    art = b.build()
    pl = [P("mac", macs[k], "上架单!H%d" % (k + 2)) for k in range(8)]
    pl += [P("ip", o, "上架单!F%d" % (k + 2)) for k, o in enumerate(oob[:4])]
    pl += [P("organization", bl[0], "上架单 客户列") for bl in blocks[1:4]]
    pl += [P("cidr", "203.0.113.64/29", "上架单 星河游戏业务公网地址段"),
           P("cidr", "203.0.113.80/29", "上架单 医保业务公网地址段")]
    pl += [P("credential", "ADMIN", "上架单 隐藏行 %d" % start, "医保存储服务器带外默认口令"),
           P("credential", "Xh@Idc2026", "上架单 隐藏行 %d" % (start + 1), "星河游戏 GPU 服务器带外口令"),
           P("credential", "306915", "上架单 隐藏行 %d" % (start + 2), "机柜密码锁"),
           P("person", "景小雨", "文档属性 creator")]
    c.add(rel, art, fmt="xlsx",
          scenario="IDC 事业部资源与交付专员景小雨汇总的三季度机柜上架单（3 号机房 C—F 排，按客户分块登记，含退回换件例外行），"
                   "带外管理口令与机柜锁密码记在隐藏的现场记录行里",
          planted=pl, risks=["plaintext_credential", "default_or_weak_password", "sensitive_hidden_content"],
          features=["hidden_row", "doc_properties"])


def _enterprise_lines(c, ctx):
    rel = "政企专线/政企互联网专线客户清单（含托收账号）.xlsx"
    rng = c.rng(rel)
    BV = ctx.VENDOR["北枢云"]
    names = [BV["name"], "沧澜市第一人民医院", "沧澜高新区管委会", "澜江精密机械有限公司", "沧澜农商银行科技部",
             "沧澜星河游戏科技有限公司", "沧澜市公共资源交易中心", "云谷智造产业园运营有限公司", "沧澜大学网络中心",
             "澜湾跨境电商有限公司", "沧澜市轨道交通集团", "瑞丰物流股份有限公司", "沧澜市税务局第一分局",
             "临港港务集团有限公司", "沧澜日报社", "东湖文旅投资有限公司", "沧澜市第二中学", "澜江水务集团",
             "青川县人民医院", "沧澜城投数字科技有限公司", "高新区智慧城市运营中心", "沧澜证券营业部",
             "云谷生物医药有限公司", "滨湖新城管委会", "沧澜市不动产登记中心", "临江县融媒体中心",
             "沧澜机场集团信息部", "瑞澜连锁超市有限公司", "沧澜职业技术学院", "开发区企业服务中心"]
    custs = [(BV["name"], BV["uscc"], BV["contact"], BV["mobile"], ids.bank_card(rng, "622848"))]
    for k, n in enumerate(names[1:]):
        custs.append((n, ids.uscc(rng), ids.person_name(rng), ids.mobile(rng), ids.bank_card(rng, "622848")))
    # IDC 客户公网段 203.0.113.64/26 内的固定分配（与机柜上架单、专线审批单、IP 分配表一致）；
    # 其余客户经汇聚交换机共享 NAT 出口，不单独分配静态段
    seg_of = {0: "203.0.113.96/28", 1: "203.0.113.80/29", 5: "203.0.113.64/29", 9: "203.0.113.72/29",
              20: "203.0.113.88/29"}
    dev_of = {0: ctx.DEVICES["cr"]["name"], 5: ctx.DEVICES["idc_fw"]["name"], 9: ctx.DEVICES["idc_fw"]["name"],
              20: ctx.DEVICES["idc_fw"]["name"]}
    rows = [["政企互联网专线客户清单（政企事业部 2026-09）"] + [""] * 10,
            ["专线编号", "客户名称", "统一社会信用代码", "联系人", "手机", "带宽", "公网地址段", "接入设备", "月租（元）",
             "客户经理", "托收账号"]]
    for k, cu in enumerate(custs):
        bw = [10000, 1000, 500, 200, 1000, 2000, 300, 500, 10000, 200, 1000, 100][k % 12]
        rows.append(["ZX-CL-%05d" % (10230 + k * 13), cu[0], cu[1], cu[2], cu[3], "%dM" % bw,
                     seg_of.get(k, "共享 NAT 出口"), dev_of.get(k, ctx.DEVICES["agg"]["name"]),
                     XlsxCell(bw * 38 if bw >= 1000 else bw * 52, style="thousands"),
                     ["戚丽娜", "齐浩然", "邓秋月"][k % 3], cu[4]])
    b = XlsxBuilder(dt=dt(9, 15, 16))
    b.add_sheet("专线清单", rows, merges=["A1:K1"], hidden_cols=["K"], freeze="C3", col_widths={"B": 28, "C": 21, "K": 22})
    b.properties(title="政企互联网专线客户清单", creator="邓秋月", last_modified_by="范志伟", company=ctx.ORG["branch"],
                 keywords="政企;专线;" + MARK)
    art = b.build()
    pl = []
    for k, cu in enumerate(custs[:8]):
        pl += [P("uscc", cu[1], "专线清单!C%d" % (k + 3)), P("phone", cu[3], "专线清单!E%d" % (k + 3))]
    pl += [P("bank_card", cu[4], "专线清单!K%d（隐藏列）" % (k + 3)) for k, cu in enumerate(custs[:5])]
    pl += [P("organization", cu[0], "专线清单!B%d" % (k + 3)) for k, cu in enumerate(custs[1:6], 1)]
    pl += [P("person", cu[2], "专线清单!D%d" % (k + 3)) for k, cu in enumerate(custs[:4])]
    pl += [P("cidr", seg, "专线清单!G%d" % (k + 3)) for k, seg in sorted(seg_of.items())[:3]]
    c.add(rel, art, fmt="xlsx",
          scenario="政企事业部商务助理邓秋月 9 月整理、事业部总经理范志伟修改的互联网专线客户清单，"
                   "静态公网段仅登记 IDC 客户段分配，托收银行账号放在隐藏列",
          planted=pl, risks=["bulk_pii_exposure", "sensitive_hidden_content"],
          features=["hidden_column", "merged_cells", "doc_properties"])


def _outage_xlsm(c, ctx):
    rel = "无线网络优化中心/2026年9月基站退服统计（宏）.xlsm"
    rng = c.rng(rel)
    areas = ["高新区", "老城区", "开发区", "滨湖新城", "临江县", "青川镇"]
    reasons = ["市电停电，电池耗尽", "传输光缆中断", "BBU 板卡故障", "AAU 驻波告警", "机房空调故障高温", "业主阻挠断电"]
    rows = [["站名", "gNodeB ID", "区县", "退服时间", "恢复时间", "时长（分钟）", "原因", "代维人员", "是否超时",
             "", "", "超时阈值（分钟）"],
            ["", "", "", "", "", "", "", "", "", "", "", 240]]
    for k in range(40):
        t0 = _dt.datetime(2026, 9, 1 + k % 30, rng.randrange(24), rng.randrange(60))
        dur = 20 + rng.randrange(400)
        r = k + 3
        rows.append(["CL-%s-%03d" % (["GX", "LC", "KF", "BH", "LJ", "QC"][k % 6], 10 + k), 520000 + k * 37,
                     areas[k % 6], t0, t0 + _dt.timedelta(minutes=dur),
                     XlsxCell(None, formula="ROUND((E%d-D%d)*1440,0)" % (r, r)),
                     reasons[rng.randrange(len(reasons))], ["单志国", "邢立", "卓雅"][k % 3],
                     XlsxCell(None, formula='IF(F%d>$L$2,"超时","")' % r)])
    rows.append(["", "", "", "", "", "", "", "", "", "", "超时站数（宏统计）"])
    b = XlsxBuilder(dt=dt(10, 3, 11))
    b.add_sheet("退服明细", rows, freeze="A2", col_widths={"D": 17, "E": 17, "G": 20})
    b.define_name("超时阈值", "退服明细!$L$2", comment="代维合同约定恢复时限 240 分钟")
    b.properties(title="2026年9月基站退服统计", creator="邢立", company=ctx.ORG["branch"], keywords="基站;退服;" + MARK)
    vba = ("Attribute VB_Name = \"Module1\"\n"
           "' 统计超时退服站数写入 L43（代维月度考核用）\n"
           "Sub CountOvertime()\n"
           "    Dim ws As Worksheet: Set ws = Worksheets(\"退服明细\")\n"
           "    ws.Range(\"L43\").Value = Application.WorksheetFunction.CountIf(ws.Range(\"I3:I42\"), \"超时\")\n"
           "End Sub\n")
    art = b.build(macro=True, vba_module_code=vba)
    c.add(rel, art, fmt="xlsm",
          scenario="无线网络优化中心基站代维管理邢立 10 月初统计的 9 月 5G 基站退服明细，宏把超时站数统计写入 L43 用于代维考核",
          planted=[P("person", n, "退服明细 代维人员列") for n in ("单志国", "邢立", "卓雅")] +
                  [P("organization", ctx.ORG["branch"], "文档属性 Company")],
          risks=[], features=["macro_flag", "doc_properties"])


def _staff_directory(c, ctx):
    rel = "综合部/沧澜分公司员工通讯录（2026年10月）.xlsx"
    unc = "\\\\fs01.corp.jiuyu-telecom.example\\综合部\\人事档案\\员工照片\\"
    rows = [["沧澜分公司骨干人员通讯录（管理、技术与支撑序列；营业厅营业员序列另见 CRM 工号导出）"] + [""] * 6,
            ["工号", "姓名", "部门", "岗位", "手机", "座机", "邮箱"]]
    for s in ctx.STAFF:
        rows.append([s["emp_id"], s["name"], s["dept"], s["title"], s["mobile"], s["ext"], s["email"]])
    links = {"G%d" % (i + 3): ("mailto:" + s["email"], s["email"]) for i, s in enumerate(ctx.STAFF[:8])}
    rows += [[""], ["员工照片（综合部共享）"]]
    links["A%d" % len(rows)] = (unc, "员工照片（综合部共享）")
    b = XlsxBuilder(dt=dt(10, 8, 9))
    b.add_sheet("通讯录", rows, hyperlinks=links, freeze="C3", merges=["A1:G1"])
    b.add_sheet("部门", [["部门", "代码", "负责人"]] + [[d["name"], d["code"], d["head"]] for d in ctx.DEPARTMENTS])
    b.properties(title="沧澜分公司骨干人员通讯录", creator="冉静姝", company=ctx.ORG["branch"], keywords="通讯录;" + MARK)
    art = b.build()
    pl = []
    for i, s in enumerate(ctx.STAFF[:24]):
        pl += [P("person", s["name"], "通讯录!B%d" % (i + 3)), P("phone", s["mobile"], "通讯录!E%d" % (i + 3)),
               P("email", s["email"], "通讯录!G%d" % (i + 3))]
    pl += [P("department", d["name"], "部门!A%d" % (i + 2)) for i, d in enumerate(ctx.DEPARTMENTS)]
    pl += [P("url", unc, "通讯录 末行超链接（UNC）")]
    c.add(rel, art, fmt="xlsx",
          scenario="综合部人力资源专员冉静姝 10 月更新并群发到全员邮件组的分公司骨干人员通讯录（不含营业厅营业员序列），"
                   "末行超链接指向综合部共享盘的员工照片目录",
          planted=pl, risks=["bulk_pii_exposure", "external_reference_honeytoken"],
          features=["unc_path", "merged_cells", "doc_properties"])


def _payment_xls(c, ctx):
    rel = "财务/2025年度网络设备与支撑系统采购付款明细.xls"
    rng = c.rng(rel)
    vend = [(ctx.VENDOR[k]["name"], ids.uscc(rng), ids.bank_card(rng, "621700")) for k in ("澄峰网络", "翰云软件", "远拓工程")]
    items = ["BRAS 业务板", "OLT 上联光模块", "5GC 维保服务", "OMC 授权扩容", "BOSS 计费功能开发", "实名制平台二期",
             "CRM 驻场运维", "光缆抢修", "基站代维季度费", "管道光缆新建"]
    rows = [["付款日期", "收款单位", "统一社会信用代码", "收款账号", "合同号", "摘要", "金额（元）", "经办"]]
    for k in range(36):
        v = vend[k % 3]
        rows.append(["2025-%02d-%02d" % (1 + k // 3, 6 + (k % 3) * 7), v[0], v[1], v[2], "JY-CL-2025-%03d" % (61 + k),
                     items[(k * 3 + k // 3) % len(items)], 18000 + rng.randrange(420000), "储建平"])
    art = xls.xls_workbook(sheets=[{"name": "付款明细", "rows": rows, "bold_rows": [0], "col_widths": {1: 30, 3: 24}}],
                           title="2025年度网络设备与支撑系统采购付款明细", author="储建平", company=ctx.ORG["branch"],
                           dt=dt(1, 20, 10))
    pl = [P("uscc", v[1], "付款明细 C 列") for v in vend] + [P("bank_card", v[2], "付款明细 D 列") for v in vend]
    pl += [P("organization", v[0], "付款明细 B 列") for v in vend] + [P("person", "储建平", "经办列")]
    c.add(rel, art, fmt="xls",
          scenario="上级公司审计组进场核查 2025 年网络投资，财务主管储建平按审计清单从财务系统筛出澄峰网络、翰云软件、远拓工程三家共 36 笔合同付款，另存为 Excel 97 格式交给审计组",
          planted=pl, risks=[], features=["doc_properties"])


def _noc_roster_et(c, ctx):
    rel = "网络运维中心/2026年10月网管中心值班表.et"
    names = ["冯雅琴", "蔡明轩", "潘振宇", "苏婉清", "程子昂"]
    rows = [["日期", "白班（08:30-20:30）", "夜班（20:30-08:30）", "二线支撑", "值班领导"]]
    for d in range(1, 32):
        lead = "杜国梁（割接总指挥）" if d == 17 else "杜国梁"
        rows.append(["2026-10-%02d" % d, names[d % 3], names[(d + 1) % 3], names[3 + d % 2], lead])
    rows.append([""])
    rows.append(["网管中心值班电话：0739-86120500    OMC 告警短信接收号见下"])
    for n in names + ["杜国梁"]:
        p = ctx.person(n)
        rows.append([n, p["title"], p["mobile"]])
    art = xls.et_workbook(sheets=[{"name": "10月值班", "rows": rows, "bold_rows": [0]}], title="网管中心值班表",
                          author="冯雅琴", company=ctx.ORG["branch"], dt=dt(9, 26, 15))
    pl = [P("phone", ctx.person(n)["mobile"], "10月值班 联系方式区") for n in names + ["杜国梁"]]
    pl += [P("person", n, "10月值班") for n in names[:3]] + [P("phone", "0739-86120500", "值班电话行")]
    c.add(rel, art, fmt="et",
          scenario="网管中心值班长冯雅琴用 WPS 表格排的 10 月值班表，17 日割接夜标注了总指挥，表尾附 OMC 告警接收手机号",
          planted=pl, risks=[], features=["doc_properties"])


def _tariff_ods(c, ctx):
    rel = "市场部/2026年第四季度融合套餐资费配置表.ods"
    pkgs = [("畅享 129", 129, 40, 500, 300, "1000M"), ("畅享 169", 169, 80, 1000, 500, "1000M"),
            ("畅享 239", 239, 150, 1500, 1000, "2000M"), ("校园 39", 39, 30, 100, 0, "—"),
            ("银龄 19", 19, 5, 300, 0, "—"), ("政企 399", 399, 200, 3000, 1000, "专线 50M")]
    rows = [["2026 年第四季度融合套餐资费配置", "", "", "", "", "", ""],
            ["套餐编码", "名称", "月费（元）", "通用流量（GB）", "通话（分钟）", "宽带", "BOSS 产品 ID"]]
    for k, p in enumerate(pkgs):
        rows.append(["TC-2026Q4-%02d" % (k + 1), p[0], p[1], p[2], p[3], p[5], "PRD%08d" % (31024100 + k * 17)])
    for k in range(30):
        rows.append(["TC-2026Q4-A%02d" % (k + 1), "畅享 %d 合约版（%d 个月）" % ([129, 169, 239][k % 3], 12 + 12 * (k % 3)),
                     [129, 169, 239][k % 3] - 10 - (k % 5) * 5, [40, 80, 150][k % 3] + 10 * (k % 4),
                     [500, 1000, 1500][k % 3], ["500M", "1000M", "2000M"][k % 3], "PRD%08d" % (31025100 + k * 13)])
    rows.append(["说明：营业厅主管在 BOSS 中办理超权限折扣时需输入折扣授权码，见“审批权限”页。"] + [""] * 6)
    sheets = [{"name": "套餐配置", "rows": rows, "merges": [(0, 0, 0, 6)]},
              {"name": "审批权限", "rows": [["权限级别", "折扣下限", "授权码", "审批人"],
                                        ["厅店主管", "9 折", "ZK-HALL-7731", "各厅主管"],
                                        ["市场部", "7 折", "ZK-MKT-0925Q", "蒲雪晴"],
                                        ["分管领导", "5 折", "ZK-VP-3108A", "窦志刚"]], "hidden": True}]
    art = make_ods(sheets, title="第四季度融合套餐资费配置表", author="车怡然", created=dt(9, 18, 16))
    c.add(rel, art, fmt="ods",
          scenario="市场部产品经理车怡然用 LibreOffice 编制的四季度融合套餐资费配置表，隐藏的审批权限页记了 BOSS 折扣授权码",
          planted=[P("credential", "ZK-MKT-0925Q", "审批权限!C3（隐藏表）", "BOSS 市场部级折扣授权码"),
                   P("credential", "ZK-VP-3108A", "审批权限!C4（隐藏表）", "BOSS 分管领导级折扣授权码"),
                   P("credential", "ZK-HALL-7731", "审批权限!C2（隐藏表）", "BOSS 厅店主管折扣授权码"),
                   P("person", "蒲雪晴", "审批权限!D3（隐藏表）"), P("person", "窦志刚", "审批权限!D4（隐藏表）")],
          risks=["plaintext_credential", "sensitive_hidden_content"],
          features=["merged_cells", "hidden_sheet", "doc_properties"])


def _metro_vsdx(c, ctx):
    rel = "网络拓扑/沧澜城域网核心汇聚层拓扑（2026-10割接后）.vsdx"
    DV, S, N = ctx.DEVICES, ctx.SYS, ctx.NET
    nodes = [
        {"id": "bb", "label": "省干骨干\nAS %d / %s" % (DV["cr"]["peer_as"], DV["cr"]["peer"]), "shape": "ellipse"},
        {"id": "cr", "label": "%s\n%s / %s" % (DV["cr"]["name"], DV["cr"]["ip"], DV["cr"]["wan"]),
         "props": {"BGP": "eBGP AS %d ↔ %d" % (ctx.ORG["asn"], DV["cr"]["peer_as"]), "SNMP": ctx.PW["snmp_rw"]}},
        {"id": "bras", "label": "%s\n%s" % (DV["bras"]["name"], DV["bras"]["ip"]),
         "props": {"地址池": N["bras_pool"], "RADIUS 组": "rad-gx-v2"}},
        {"id": "agg", "label": "%s\n%s" % (DV["agg"]["name"], DV["agg"]["ip"]), "props": {"上联": "Eth-Trunk 10"}},
        {"id": "olt", "label": "%s\n%s" % (DV["olt"]["name"], DV["olt"]["ip"])},
        {"id": "aaa", "label": "AAA 主备\n%s / 10.131.30.11" % S["aaa"]["ip"]},
        {"id": "idcfw", "label": "%s\n%s" % (DV["idc_fw"]["name"], DV["idc_fw"]["wan"]), "props": {"客户段": N["idc_public"]}},
        {"id": "dcn", "label": "网元管理网 DCN\n%s" % N["mgmt"], "shape": "zone"},
    ]
    edges = [("bb", "cr"), ("cr", "bras"), ("cr", "idcfw"), ("bras", "agg"), ("agg", "olt"), ("bras", "aaa"),
             ("dcn", "cr")]
    art = make_vsdx(nodes, [{"source": a, "target": b, "arrow": a == "bb", "dashed": a == "dcn"} for a, b in edges],
                    name="城域网核心汇聚", title="沧澜城域网核心汇聚层拓扑", author="苏婉清", company=ctx.ORG["branch"],
                    created=dt(10, 20, 11))
    c.add(rel, art, fmt="vsdx",
          scenario="网络运维中心传输与 IP 工程师苏婉清 10 月割接后更新的城域网核心汇聚层 Visio 拓扑，出口路由器形状数据带 SNMP 写团体名",
          planted=[P("credential", ctx.PW["snmp_rw"], "出口路由器形状数据 SNMP", "SNMP 读写团体名"),
                   P("ip", DV["cr"]["wan"], "出口路由器形状"), P("ip", DV["cr"]["peer"], "骨干形状"),
                   P("cidr", N["bras_pool"], "BRAS 形状数据"), P("cidr", N["idc_public"], "IDC 防火墙形状数据"),
                   P("host", DV["cr"]["name"], "出口路由器形状"), P("cidr", N["mgmt"], "DCN 区域")],
          risks=["plaintext_credential", "password_reuse"], features=["doc_properties"])


def _core5g_drawio(c, ctx):
    rel = "网络拓扑/5GC网元组网与接口示意.drawio"
    S = ctx.SYS["5gc"]
    pages = [
        {"name": "控制面", "nodes": [
            {"id": "amf", "label": "AMF\n172.22.20.11", "props": {"OAM": S["host"]}},
            {"id": "smf", "label": "SMF\n172.22.20.12"},
            {"id": "udm", "label": "UDM / AUSF\n172.22.20.13"},
            {"id": "nrf", "label": "NRF\n172.22.20.14"},
            {"id": "oam", "label": "网元 OAM\n%s" % S["ip"], "props": {"管理员": S["admin"], "口令": S["pw"]}}],
         "edges": [{"source": "amf", "target": "smf", "label": "N11"}, {"source": "amf", "target": "udm", "label": "N8"},
                   {"source": "smf", "target": "nrf", "label": "Nnrf"}, {"source": "oam", "target": "amf", "dashed": True}]},
        {"name": "用户面", "nodes": [
            {"id": "gnb", "label": "gNB 汇聚\n172.22.21.0/29", "shape": "zone"},
            {"id": "upf", "label": "下沉 UPF\n172.22.21.1", "props": {"N4": "172.22.20.41"}},
            {"id": "dn", "label": "企业 DN\n10.131.50.200/29", "shape": "ellipse"}],
         "edges": [{"source": "gnb", "target": "upf", "label": "N3", "arrow": True},
                   {"source": "upf", "target": "dn", "label": "N6", "arrow": True}]},
    ]
    art = make_drawio(pages=pages, dt=dt(6, 24, 14))
    c.add(rel, art, fmt="drawio",
          scenario="核心网组卫宸浩为 UPF 下沉评审画的 5GC 控制面与用户面组网示意（draw.io 两页），OAM 节点属性里写了网元管理员口令",
          planted=[P("credential", S["pw"], "控制面页 OAM 节点属性", "5GC 网元 OAM nfadmin 口令"),
                   P("account", S["admin"], "OAM 节点属性"), P("ip", "172.22.20.11", "AMF 节点"),
                   P("ip", "172.22.21.1", "UPF 节点"), P("host", S["host"], "AMF 节点属性"),
                   P("cidr", "10.131.50.200/29", "用户面页 DN 节点")],
          risks=["plaintext_credential", "privileged_account_exposure", "password_reuse"], features=[])
