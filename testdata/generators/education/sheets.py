"""表格类：xlsx / xlsm / xls / et / ods，以及图示 vsdx / drawio。"""
from __future__ import annotations

import datetime as _dt

from fmtkit import ids, xls
from fmtkit.drawio import make_drawio
from fmtkit.odf import make_ods
from fmtkit.ooxml.xlsx import XlsxBuilder, XlsxCell
from fmtkit.vsdx import make_vsdx

from ._util import MARK, P, dt, student_no, PROV_KSH, PROV_REGION, datastruct_grades

COLLEGES = [("01", "计算机学院", ["计算机科学与技术", "软件工程", "网络空间安全", "人工智能"]),
            ("02", "机械工程学院", ["机械设计制造及其自动化", "车辆工程", "智能制造工程"]),
            ("03", "电气与电子工程学院", ["电气工程及其自动化", "电子信息工程", "通信工程"]),
            ("04", "土木与建筑学院", ["土木工程", "建筑学", "工程管理"]),
            ("05", "经济管理学院", ["会计学", "工商管理", "信息管理与信息系统"]),
            ("06", "材料与化工学院", ["材料科学与工程", "化学工程与工艺"])]
PROVINCES = ["浙江", "江苏", "安徽", "江西", "河南", "湖北", "湖南", "四川", "山东", "福建", "广西", "贵州", "甘肃", "河北"]
# 宿舍按性别分楼栋（男 10 栋 / 女 6 栋），同一房间同性别、每间 4 人
MALE_BUILDINGS = ["东%d号楼" % k for k in range(1, 7)] + ["西%d号楼" % k for k in (9, 10, 13, 14)]
FEMALE_BUILDINGS = ["东%d号楼" % k for k in (7, 8)] + ["西%d号楼" % k for k in (11, 12, 15, 16)]


def build(c, ctx):
    _freshman_roster(c, ctx)
    _account_ledger(c, ctx)
    _course_grades(c, ctx)
    _ecard_reconcile(c, ctx)
    _research_funds_xlsm(c, ctx)
    _dorm_accounts(c, ctx)
    _scholarship_xls(c, ctx)
    _admission_hotline_et(c, ctx)
    _eresources_ods(c, ctx)
    _topology_vsdx(c, ctx)
    _hpc_drawio(c, ctx)


def _freshman_roster(c, ctx):
    rel = "学生工作处/2026级本科新生报到名单（含宿舍分配）.xlsx"
    rng = c.rng(rel)
    rows = [["临澜理工大学 2026 级本科新生报到名单（学生工作处 迎新系统 9 月 7 日导出）"] + [""] * 12,
            ["学号", "基本信息", "", "", "", "录取信息", "", "", "住宿", "", "联系方式", "", ""],
            ["", "姓名", "性别", "身份证号", "生源地", "学院", "专业", "考生号", "楼栋", "房间", "本人手机", "家长手机",
             "报到状态"]]
    seen, recs = set(), []
    room_used = {}          # 楼栋 → 已分配床位数（每间 4 人，同一房间同性别）
    male_cnt = female_cnt = 0
    i = 0
    while len(recs) < 540:
        n = ids.person_name(rng)
        if n in seen:
            continue
        seen.add(n)
        ci = i % len(COLLEGES)
        code, col, majors = COLLEGES[ci]
        mi = (i // len(COLLEGES)) % len(majors)
        xh = student_no(2026, int(code) + 30, mi + 1, 1 + i // (len(COLLEGES) * len(majors)) + (i % 7) * 40)
        birth = _dt.date(2007 + rng.randrange(2), 1 + rng.randrange(12), 1 + rng.randrange(28))
        sex = "男" if rng.randrange(10) < 6 else "女"          # 男生比例略高
        prov = PROVINCES[rng.randrange(len(PROVINCES))]
        idc = ids.id_card(rng, region=PROV_REGION[prov], birth=birth, male=(sex == "男"))
        ksh = "26%s%010d" % (PROV_KSH[prov], rng.randrange(10 ** 10))
        if sex == "男":
            bld = MALE_BUILDINGS[male_cnt % len(MALE_BUILDINGS)]
            slot = male_cnt
            male_cnt += 1
        else:
            bld = FEMALE_BUILDINGS[female_cnt % len(FEMALE_BUILDINGS)]
            slot = female_cnt
            female_cnt += 1
        used = room_used.get(bld, 0)
        room_used[bld] = used + 1
        room = "%d%02d" % (1 + used // 4 // 10, 1 + (used // 4) % 10)   # 每层 10 间，每间 4 人
        mob, par = ids.mobile(rng), ids.mobile(rng)
        status = "已报到" if i % 53 else "未报到"
        recs.append((xh, n, idc, mob, par))
        rows.append([xh, n, sex, idc, prov, col, majors[mi], ksh, bld, room, mob, par, status])
        i += 1
    b = XlsxBuilder(dt=dt(9, 7, 23, 10))
    b.add_sheet("报到名单", rows, merges=["A1:M1", "A2:A3", "B2:E2", "F2:H2", "I2:J2", "K2:M2"], hidden_cols=["L"],
                freeze="C4", col_widths={"A": 14, "D": 21, "G": 20, "H": 16, "K": 13, "L": 13})
    b.sheet("报到名单").comment("M57", "未报到，辅导员电话联系家长：家中有事，9 月 12 日前补报到。", author="白若曦")
    stat = [["学院", "应报到", "已报到"]]
    for code, col, _m in COLLEGES:
        tot = sum(1 for r in rows[3:] if r[5] == col)
        done = sum(1 for r in rows[3:] if r[5] == col and r[12] == "已报到")
        stat.append([col, tot, done])
    b.add_sheet("分院统计", stat)
    b.properties(title="2026级本科新生报到名单", creator="邓佳琪", last_modified_by="白若曦", company=ctx.ORG["full"],
                 keywords="迎新;报到;宿舍;" + MARK)
    pl = []
    for k, (xh, n, idc, mob, par) in enumerate(recs[:30]):
        r = k + 4
        pl += [P("person", n, "报到名单!B%d" % r), P("id_card", idc, "报到名单!D%d" % r),
               P("phone", mob, "报到名单!K%d" % r)]
    pl += [P("phone", recs[k][4], "报到名单!L%d（隐藏列）" % (k + 4)) for k in range(5)]
    pl += [P("account", recs[k][0], "报到名单!A%d" % (k + 4)) for k in range(3)]
    pl += [P("department", "学生工作处", "报到名单!A1 标题")]
    c.add(rel, b.build(), fmt="xlsx",
          scenario="学工系统管理员邓佳琪 2026 年 9 月 7 日迎新结束当晚从迎新系统导出的 540 名本科新生报到名单，"
                   "宿舍按男女生分楼栋分配、每间 4 人，辅导员白若曦补了批注，家长手机列被隐藏后在辅导员群里转发",
          planted=pl, risks=["bulk_pii_exposure", "sensitive_hidden_content"],
          features=["large_table", "merged_cells", "multi_row_header", "hidden_column", "comment", "doc_properties"])


def _account_ledger(c, ctx):
    rel = "信息化办公室/校级信息系统账号台账（2026秋季复核）.xlsx"
    rng = c.rng(rel)
    owners = {"jwxt": "何婉清", "xgxt": "邓佳琪", "ecard": "孟庆华", "cas": "杜文博", "portal": "陈思远", "vpn": "周博文",
              "lib": "贾明轩", "ky": "彭诗涵", "cw": "薛丽华", "zs": "卢俊杰", "mail": "林雨桐", "hpc": "郝宇航",
              "learn": "冯晓楠", "yx": "邓佳琪", "ad": "林雨桐", "bastion": "罗静怡"}
    # 复核日期按批次（同一安全域同一天复核），不再逐行递增
    review_day = {"基础服务区": "2026-10-13", "业务区": "2026-10-14", "一卡通专网": "2026-10-15",
                  "图书馆": "2026-10-15", "高性能计算区": "2026-10-16", "互联网出口": "2026-10-16",
                  "网络管理区": "2026-10-19"}
    hdr = ["序号", "系统名称", "主机名", "IP 地址", "安全域", "数据库 / 目录", "管理账号", "责任人", "开发 / 运维单位",
           "复核日期"]
    rows = [hdr]
    for i, s in enumerate(ctx.SYSTEMS):
        rows.append([i + 1, s["name"], s["host"], s["ip"], s["zone"], s["db"], s["admin"], owners[s["key"]], s["vendor"],
                     review_day.get(s["zone"], "2026-10-19")])
    D = ctx.DEVICES
    extra = [("核心交换机", D["core"]["name"], D["core"]["ip"], "网络管理区", "—", "netadmin", "周博文", "—"),
             ("出口路由器", D["br"]["name"], D["br"]["ip"], "网络管理区", "—", "netadmin", "周博文", "—"),
             ("宿舍汇聚交换机", D["dorm_agg"]["name"], D["dorm_agg"]["ip"], "网络管理区", "—", "qy_ops", "陈思远", "青柚网络"),
             ("数据中心防火墙", D["fw_dc"]["name"], D["fw_dc"]["ip"], "网络管理区", "—", "admin", "罗静怡", "—"),
             ("无线控制器", D["ac"]["name"], D["ac"]["ip"], "网络管理区", "—", "admin", "陈思远", "青柚网络")]
    extra += [("GPU 服务器 %d" % (k + 1), g["host"], g["ip"], "高性能计算区", "—", "labshare", "郝宇航", "计算机学院")
              for k, g in enumerate(ctx.GPU_SERVERS)]
    extra += [("一卡通圈存前置机", "ecard-fe01", "10.111.30.20", "一卡通专网", "—", "Administrator", "孟庆华", "卡联通达"),
              ("一卡通 POS 汇聚", "ecard-pos01", "10.111.30.30", "一卡通专网", "—", "posadmin", "孟庆华", "卡联通达"),
              ("日志审计", "logaudit." + ctx.D, "10.111.10.40", "基础服务区", "—", "auditadmin", "罗静怡", "—"),
              ("DNS 主", "ns1." + ctx.D, "10.111.10.2", "基础服务区", "BIND", "root", "林雨桐", "—")]
    extra_day = {"核心交换机": "2026-10-19", "出口路由器": "2026-10-19", "宿舍汇聚交换机": "2026-10-19",
                 "数据中心防火墙": "2026-10-19", "无线控制器": "2026-10-19", "一卡通圈存前置机": "2026-10-15",
                 "一卡通 POS 汇聚": "2026-10-15", "日志审计": "2026-10-13", "DNS 主": "2026-10-13"}
    for e in extra:
        rows.append([len(rows)] + list(e) + [extra_day.get(e[0], "2026-10-16")])
    pw_rows = [["主机名", "账号", "口令", "备注"]]
    for s in ctx.SYSTEMS:
        note = "外包单位知晓" if s["vendor"] != "—" else ""
        if s["key"] == "ad":
            note = "7 月 6 日停用口令页前的最后同步值；10 月 12 日已轮换，现值在 KeePass"
        pw_rows.append([s["host"], s["admin"], s["pw"], note])
    pw_rows += [["全部交换机 / 路由器", "netadmin", ctx.PW["net"], "设备本地应急账号，同一口令"],
                ["gpu01～06", "labshare", ctx.PW["hpc"], "实验室共享账号"],
                ["LUT-DORM-AGG01 及楼栋交换机", "qy_ops", ctx.PW["dorm"], "外包默认口令"],
                ["jwxt Web 后台", "admin", ctx.PW["jw_admin"], "教务系统超级管理员"]]
    ak, sk = ids.aws_example_keys()
    oss_ak, oss_sk = ctx.CLOUD["aliyun"]
    tc_ak, tc_sk = ctx.CLOUD["tencent"]
    key_rows = [["用途", "AccessKey ID", "AccessKey Secret", "负责人"],
                ["课程平台视频点播（对象存储，与 terraform.tfvars / learn-server 同一把）", oss_ak, oss_sk, "冯晓楠"],
                ["迎新短信与语音通知（与 xg-notify .env 同一把）", tc_ak, tc_sk, "邓佳琪"],
                ["国际合作项目课程资源镜像（试点，AWS 官方示例值）", ak, sk, "冯晓楠"]]
    b = XlsxBuilder(dt=dt(10, 30, 17, 40))
    b.add_sheet("系统清单", rows, freeze="C2",
                comments={"G5": ("杜文博", "cn=Manager 口令 11 月 21 日凌晨窗口分两批换，先改 CAS 再改对接的 6 个系统（详见整改方案）。"),
                          "G16": ("林雨桐", "域管理员口令 10 月 12 日已轮换，现值在 KeePass“域与堡垒机”组；口令页 7 月 6 日停用，本表是停用前的最后同步版，仅作迁移核对。")})
    b.add_sheet("口令", pw_rows, state="hidden")
    b.add_sheet("云服务密钥", key_rows, state="veryHidden")
    b.properties(title="校级信息系统账号台账", creator="罗静怡", last_modified_by="林雨桐", company=ctx.ORG["full"],
                 keywords="账号台账;等保;" + MARK, description="仅限信息化办公室内部使用；口令页为 7 月 6 日停用前的最后同步版，10 月复核只更新系统清单")
    S = ctx.SYSTEMS
    pl = [P("credential", s["pw"], "口令!C%d（隐藏表）" % (i + 2), "%s 管理口令" % s["name"]) for i, s in enumerate(S)]
    n0 = len(S) + 2
    pl += [P("credential", ctx.PW["net"], "口令!C%d（隐藏表）" % n0, "网络设备 netadmin 口令"),
           P("credential", ctx.PW["hpc"], "口令!C%d（隐藏表）" % (n0 + 1), "GPU 服务器 labshare 口令"),
           P("credential", ctx.PW["dorm"], "口令!C%d（隐藏表）" % (n0 + 2), "宿舍网外包 qy_ops 口令"),
           P("credential", ctx.PW["jw_admin"], "口令!C%d（隐藏表）" % (n0 + 3), "教务系统 Web 超级管理员口令")]
    pl += [P("account", s["admin"], "系统清单!G%d" % (i + 2)) for i, s in enumerate(S[:6])]
    pl += [P("host", s["host"], "系统清单!C%d" % (i + 2)) for i, s in enumerate(S[6:10], 6)]
    pl += [P("business_system", s["name"], "系统清单!B%d" % (i + 2)) for i, s in enumerate(S[:8])]
    pl += [P("access_key", oss_ak, "云服务密钥!B2（深度隐藏表）"), P("access_key", oss_sk, "云服务密钥!C2（深度隐藏表）"),
           P("access_key", tc_ak, "云服务密钥!B3（深度隐藏表）"), P("access_key", tc_sk, "云服务密钥!C3（深度隐藏表）"),
           P("access_key", ak, "云服务密钥!B4（深度隐藏表）"), P("access_key", sk, "云服务密钥!C4（深度隐藏表）"),
           P("ip", "10.111.30.20", "系统清单 一卡通圈存前置机行")]
    c.add(rel, b.build(), fmt="xlsx",
          scenario="网络安全专员罗静怡为等保测评整理、系统管理员林雨桐 10 月底分批复核的校级系统账号台账："
                   "口令页 7 月 6 日停用后本表保留的是停用前的最后同步版（仅作迁移核对，现网口令在 KeePass），云服务密钥在深度隐藏表",
          planted=pl, risks=["plaintext_credential", "privileged_account_exposure", "sensitive_hidden_content",
                             "password_reuse", "default_or_weak_password"],
          features=["hidden_sheet", "very_hidden_sheet", "comment", "doc_properties"])


def _course_grades(c, ctx):
    rel = "教务处/成绩导出/2025-2026-2《数据结构》期末成绩（计科2401-2402）.xlsx"
    rng = c.rng(rel)
    grades = datastruct_grades()          # 与成绩录入截图共用同一份学生与分数（_util.datastruct_grades）
    rows = [["学号", "姓名", "班级", "平时（30%）", "实验（20%）", "期末（50%）", "总评", "绩点", "备注"]]
    marks = []
    for k, g in enumerate(grades):
        r = len(rows) + 1
        if g["make_up"]:                   # 缓考：期末与总评留空
            rows.append([g["xh"], g["name"], g["cls"], g["ps"], g["sy"], "", "缓考", "", "缓考，下学期开学补考"])
        else:
            rows.append([g["xh"], g["name"], g["cls"], g["ps"], g["sy"], g["qm"],
                         XlsxCell(None, formula="ROUND(D%d*0.3+E%d*0.2+F%d*0.5,0)" % (r, r, r)),
                         XlsxCell(None, formula="IF(G%d<60,0,ROUND((G%d-50)/10,1))" % (r, r)), ""])
        marks.append((g["xh"], g["name"]))
    rows.append(["说明：总评由公式计算（平时 30% + 实验 20% + 期末 50%），录入教务系统前请复核缓考、重修学生。"] + [""] * 8)
    note_start = len(rows) + 1
    rows += [["录入记录", "", "", "教务系统 admin / %s（何婉清临时借用，录完即改）" % ctx.PW["jw_admin"]] + [""] * 5,
             ["录入记录", "", "", "成绩录入截止 7 月 10 日 17:00，逾期须经教务处审批"] + [""] * 5]
    # 成绩分布按总评实际重算（与公式口径一致，四舍五入取整）
    buckets = {"90-100": 0, "80-89": 0, "70-79": 0, "60-69": 0, "<60": 0}
    for g in grades:
        if g["make_up"]:
            continue
        z = g["zong"]
        key = "90-100" if z >= 90 else "80-89" if z >= 80 else "70-79" if z >= 70 else "60-69" if z >= 60 else "<60"
        buckets[key] += 1
    b = XlsxBuilder(dt=dt(7, 8, 21, 30))
    b.add_sheet("期末成绩", rows, hidden_rows=[note_start, note_start + 1], freeze="C2",
                col_widths={"A": 14, "I": 10})
    b.add_sheet("成绩分布", [["分数段", "人数"]] + [[k, v] for k, v in buckets.items()])
    b.properties(title="数据结构期末成绩", creator="钟毅", company=ctx.ORG["full"], keywords="成绩;" + MARK)
    pl = [P("person", n, "期末成绩!B%d" % (k + 2)) for k, (xh, n) in enumerate(marks[:10])]
    pl += [P("account", xh, "期末成绩!A%d" % (k + 2)) for k, (xh, n) in enumerate(marks[:4])]
    pl += [P("credential", ctx.PW["jw_admin"], "期末成绩 隐藏行 %d" % note_start, "教务系统 Web 超级管理员口令"),
           P("account", "admin", "期末成绩 隐藏行 %d" % note_start), P("person", "钟毅", "文档属性 creator")]
    c.add(rel, b.build(), fmt="xlsx",
          scenario="科研处经费管理科科员钟毅（本学期兼课《数据结构》）2026 年 7 月导出并核算的期末成绩表，"
                   "教务秘书借给他的教务系统超级管理员口令记在隐藏行里",
          planted=pl, risks=["plaintext_credential", "privileged_account_exposure", "sensitive_hidden_content",
                             "default_or_weak_password", "password_reuse"],
          features=["hidden_row", "doc_properties"])


def _ecard_reconcile(c, ctx):
    rel = "后勤保障处/一卡通商户月度对账汇总（2026年10月）.xlsx"
    rng = c.rng(rel)
    merchants = [("滨湖校区第一食堂", "临澜市滨湖餐饮管理有限公司"), ("滨湖校区第二食堂", "临澜市滨湖餐饮管理有限公司"),
                 ("东山校区学生食堂", "临澜东山膳食服务有限公司"), ("校园超市（滨湖）", "临澜市澜湖商贸有限公司"),
                 ("校园超市（东山）", "临澜市澜湖商贸有限公司"), ("浴室（东区）", "临澜市洁润后勤服务有限公司"),
                 ("开水房与洗衣房", "临澜市洁润后勤服务有限公司"), ("打印复印中心", "临澜文印科技有限公司")]
    comp = {}
    for _m, co in merchants:
        if co not in comp:
            comp[co] = (ids.uscc(rng, region="330106"), ids.bank_card(rng, "621700"))
    # 主表：商户×结算周期（对账周期与农商行划扣日 10-08/15/22/29 对应），每商户 4 行
    periods = ["10-01 至 10-08", "10-09 至 10-15", "10-16 至 10-22", "10-23 至 10-31"]
    rows = [["2026 年 10 月一卡通商户消费对账明细（对账人 黄晓丽，与澜江农商行按结算周期核对）"] + [""] * 7,
            ["商户", "经营单位", "结算周期", "交易笔数", "交易金额（元）", "手续费（元）", "应结算（元）", "对账人"]]
    monthly = [["2026 年 10 月商户月合计"] + [""] * 7,
               ["商户", "经营单位", "交易笔数", "交易金额（元）", "手续费（元）", "应结算（元）", "结算账号", "对账人"]]
    daily = [["2026 年 10 月全部商户日汇总"] + [""] * 4, ["日期", "交易笔数", "交易金额（元）", "手续费（元）", "应结算（元）"]]
    day_tot = {}
    for m, co in merchants:
        m_cnt = m_amt = 0.0
        for w, period in enumerate(periods):
            cnt = 9800 + rng.randrange(8200)
            amt = round(cnt * (6.5 + rng.random() * 3.5), 2)
            m_cnt += cnt
            m_amt += amt
            r = len(rows) + 1
            rows.append([m, co, period, cnt, XlsxCell(amt, style="thousands"),
                         XlsxCell(None, formula="ROUND(E%d*0.003,2)" % r),
                         XlsxCell(None, formula="E%d-F%d" % (r, r), style="thousands"), "黄晓丽"])
        r2 = len(monthly) + 1
        monthly.append([m, co, m_cnt, XlsxCell(round(m_amt, 2), style="thousands"),
                        XlsxCell(None, formula="ROUND(D%d*0.003,2)" % r2),
                        XlsxCell(None, formula="D%d-E%d" % (r2, r2), style="thousands"), comp[co][1], "黄晓丽"])
    for d in range(1, 32):
        cnt = 3000 + rng.randrange(2200)
        amt = round(cnt * (8.2 + rng.random() * 2.4), 2)
        r = len(daily) + 1
        daily.append([_dt.date(2026, 10, d), cnt, XlsxCell(amt, style="thousands"),
                      XlsxCell(None, formula="ROUND(C%d*0.003,2)" % r),
                      XlsxCell(None, formula="C%d-D%d" % (r, r), style="thousands")])
    b = XlsxBuilder(dt=dt(11, 4, 16))
    b.add_sheet("对账明细", rows, merges=["A1:H1"], freeze="C3")
    b.add_sheet("商户月合计", monthly, merges=["A1:H1"], hidden_cols=["G"], freeze="C3")
    b.add_sheet("日汇总", daily, merges=["A1:E1"])
    b.add_sheet("经营单位", [["经营单位", "统一社会信用代码", "结算账号", "开户行"]] +
                [[co, v[0], v[1], "%s滨湖支行" % ctx.VENDOR["澜江农商行"]["name"]] for co, v in comp.items()])
    b.properties(title="一卡通商户月度对账汇总", creator="黄晓丽", company=ctx.ORG["full"], keywords="一卡通;对账;" + MARK)
    pl = []
    for i, (co, v) in enumerate(comp.items()):
        pl += [P("uscc", v[0], "经营单位!B%d" % (i + 2)), P("bank_card", v[1], "经营单位!C%d / 商户月合计 G 列（隐藏列）" % (i + 2)),
               P("organization", co, "经营单位!A%d" % (i + 2))]
    pl += [P("person", "黄晓丽", "对账明细 对账人列"), P("organization", ctx.VENDOR["澜江农商行"]["name"], "经营单位 开户行列")]
    c.add(rel, b.build(), fmt="xlsx",
          scenario="后勤保障处一卡通结算员黄晓丽每月初与澜江农商行核对的商户消费对账表：主表按商户×结算周期列对账明细（周期末与农商行划扣日一致），"
                   "月合计页汇总每商户全月交易并把四家临澜本地经营单位的结算账号列隐藏，另有全部商户的日汇总与经营单位信息",
          planted=pl, risks=["sensitive_hidden_content"],
          features=["hidden_column", "merged_cells", "doc_properties"])


def _research_funds_xlsm(c, ctx):
    rel = "科研处/纵向项目经费支出核算（2026年度）.xlsm"
    rng = c.rng(rel)
    projects = [("LZ26F020013", "面向校园能耗的时空预测模型研究", "韩沐阳"),
                ("LQ25E050021", "装配式建筑节点抗震性能试验", "柳志刚"),
                ("2026C01017", "高校数据安全分级分类方法", "秦安琪"),
                ("LY26F030044", "边缘计算环境下的联邦学习调度", "郑一鸣")]
    cats = ["设备费", "材料费", "测试化验加工费", "差旅费", "会议费", "劳务费", "专家咨询费", "出版文献费", "高性能计算机时"]
    rows = [["凭证号", "项目编号", "项目名称", "负责人", "支出科目", "金额（元）", "报销日期", "经办"]]
    for k in range(44):
        p = projects[k % 4]
        rows.append(["KY-2026-%04d" % (311 + k * 3), p[0], p[1], p[2], cats[(k * 5) % len(cats)],
                     XlsxCell(round(800 + rng.random() * 46000, 2), style="thousands"),
                     _dt.date(2026, 1 + k // 4, 3 + (k * 7) % 25), "彭诗涵"])
    b = XlsxBuilder(dt=dt(11, 20, 17))
    b.add_sheet("支出明细", rows, freeze="C2")
    b.add_sheet("预算", [["项目编号", "总预算（元）", "已支出（元）"]] +
                [[p[0], 300000 + k * 120000, XlsxCell(None, formula="SUMIF(支出明细!B:B,A%d,支出明细!F:F)" % (k + 2))]
                 for k, p in enumerate(projects)])
    b.define_name("计算机时单价", "预算!$E$1", comment="高性能计算平台校内机时单价")
    b.properties(title="纵向项目经费支出核算", creator="彭诗涵", company=ctx.ORG["full"], keywords="科研经费;" + MARK)
    vba = ("Attribute VB_Name = \"Module1\"\n"
           "' 按科目汇总当前选中项目的支出（虚构测试宏）\n"
           "Sub SumByCategory()\n"
           "    Dim ws As Worksheet: Set ws = Worksheets(\"支出明细\")\n"
           "    Dim r As Long, tot As Double\n"
           "    For r = 2 To ws.Cells(ws.Rows.Count, 1).End(xlUp).Row\n"
           "        If ws.Cells(r, 2).Value = ActiveCell.Value Then tot = tot + ws.Cells(r, 6).Value\n"
           "    Next r\n"
           "    MsgBox \"该项目已支出 \" & Format(tot, \"#,##0.00\") & \" 元\"\n"
           "End Sub\n")
    c.add(rel, b.build(macro=True, vba_module_code=vba), fmt="xlsm",
          scenario="科研处项目管理科彭诗涵 2026 年 11 月核算省级纵向项目经费支出的带宏工作簿，宏按项目汇总已支出金额",
          planted=[P("person", p[2], "支出明细 负责人列") for p in projects] + [P("person", "彭诗涵", "支出明细 经办列")],
          risks=[], features=["macro_flag", "doc_properties"])


def _dorm_accounts(c, ctx):
    rel = "网络中心/宿舍网账号开通与端口绑定登记（东区2026秋）.xlsx"
    rng = c.rng(rel)
    rows = [["学号", "姓名", "楼栋", "房间", "端口", "终端 MAC", "分配地址", "联系手机", "套餐", "开通日期", "办理人"]]
    recs = []
    seen = set()
    # 迎新周按楼栋分日办理：端口在楼内接入交换机上顺序分配，地址在楼栋网段内随机取
    schedule = [(1, 1), (1, 2), (2, 3), (2, 4), (3, 5), (3, 6), (4, 7), (4, 8)]   # (9月几日, 楼栋)
    k = 0
    for day, b_no in schedule:
        port = 1
        for _j in range(6):
            n = ids.person_name(rng)
            if n in seen:
                continue
            seen.add(n)
            xh = student_no(2026, 31 + k % 6, 1 + k % 3, 50 + k)
            mac = ids.mac_address(rng, style="dash" if k % 2 else "colon")
            mob = ids.mobile(rng)
            ip = "172.21.%d.%d" % (15 + b_no, 2 + rng.randrange(250))
            rows.append([xh, n, "东%d号楼" % b_no, "%d%02d" % (2 + rng.randrange(5), 1 + rng.randrange(28)),
                         "GE1/0/%d" % port, mac, ip, mob, ["20 元/月", "30 元/月", "教学免费"][k % 3],
                         "2026-09-%02d" % day, ["江晓峰", "江晓峰", "陈思远"][k % 3]])
            recs.append((xh, n, mac, ip, mob))
            port += 1
            k += 1
    unc = "\\\\fs01.%s\\网络中心\\宿舍网\\开通申请扫描件\\" % ctx.D
    rows += [[""], ["开通申请扫描件（网络中心共享目录）"]]
    b = XlsxBuilder(dt=dt(9, 9, 18))
    b.add_sheet("开通登记", rows, hyperlinks={"A%d" % len(rows): (unc, "开通申请扫描件")}, freeze="C2",
                col_widths={"A": 14, "F": 19, "G": 14, "H": 13})
    b.add_sheet("楼栋网关", [["楼栋组", "地址段", "网关", "VLAN 接口", "汇聚设备"]] +
                [["东1-4号楼", "172.21.16.0/21", "172.21.16.1", "Vlan-interface1601", ctx.DEVICES["dorm_agg"]["name"]],
                 ["东5-8号楼", "172.21.24.0/21", "172.21.24.1", "Vlan-interface1605", ctx.DEVICES["dorm_agg"]["name"]],
                 ["西9-12号楼", "172.21.32.0/21", "172.21.32.1", "Vlan-interface3201", ctx.DEVICES["dorm_agg"]["name"]],
                 ["西13-16号楼", "172.21.40.0/21", "172.21.40.1", "Vlan-interface3205", ctx.DEVICES["dorm_agg"]["name"]]])
    b.properties(title="宿舍网账号开通与端口绑定登记", creator="陈思远", company=ctx.ORG["full"], keywords="宿舍网;MAC;" + MARK)
    pl = [P("mac", recs[k][2], "开通登记!F%d" % (k + 2)) for k in range(8)]
    pl += [P("ip", recs[k][3], "开通登记!G%d" % (k + 2)) for k in range(3)]
    pl += [P("person", recs[k][1], "开通登记!B%d" % (k + 2)) for k in range(6)]
    pl += [P("phone", recs[k][4], "开通登记!H%d" % (k + 2)) for k in range(10)]
    pl += [P("url", unc, "开通登记 末行超链接（UNC）"), P("cidr", "172.21.16.0/21", "楼栋网关!B2"),
           P("ip", "172.21.24.1", "楼栋网关!C3"), P("host", ctx.DEVICES["dorm_agg"]["name"], "楼栋网关 汇聚设备列"),
           P("person", "江晓峰", "开通登记 办理人列")]
    c.add(rel, b.build(), fmt="xlsx",
          scenario="网络工程师陈思远和青柚网络驻场江晓峰 2026 年 9 月迎新周在东区宿舍办理宽带开通时登记的端口与 MAC 绑定表（按楼栋分日办理、楼内端口顺序分配，含学生联系手机），"
                   "末行链接到存放学生开通申请扫描件的共享目录",
          planted=pl, risks=["bulk_pii_exposure", "external_reference_honeytoken"],
          features=["unc_path", "doc_properties"])


def _scholarship_xls(c, ctx):
    rel = "学生工作处/资助中心/2025-2026学年国家助学金发放明细.xls"
    rng = c.rng(rel)
    rows = [["序号", "学号", "姓名", "学院", "身份证号", "资助档次", "金额（元）", "银行卡号", "发放日期"]]
    recs = []
    for k in range(40):
        n = ids.person_name(rng)
        code, col, _m = COLLEGES[k % len(COLLEGES)]
        xh = student_no(2023 + k % 3, int(code) + 30, 1 + k % 3, 10 + k * 2)
        idc = ids.id_card(rng, birth=_dt.date(2004 + k % 3, 1 + k % 12, 1 + (k * 3) % 28))
        card = ids.bank_card(rng, "623168")
        lvl, amt = [("一档", 4400), ("二档", 3300), ("三档", 2200)][k % 3]
        rows.append([k + 1, xh, n, col, idc, lvl, amt, card, "2026-%02d-15" % (3 if k % 2 else 10)])
        recs.append((n, idc, card))
    art = xls.xls_workbook(sheets=[{"name": "发放明细", "rows": rows, "bold_rows": [0], "col_widths": {4: 21, 7: 22}}],
                           title="国家助学金发放明细", author="潘晓雯", company=ctx.ORG["full"], dt=dt(10, 20, 11))
    pl = []
    for k, (n, idc, card) in enumerate(recs[:12]):
        pl += [P("person", n, "发放明细!C%d" % (k + 2)), P("id_card", idc, "发放明细!E%d" % (k + 2)),
               P("bank_card", card, "发放明细!H%d" % (k + 2))]
    pl += [P("person", "潘晓雯", "文档属性 author")]
    c.add(rel, art, fmt="xls",
          scenario="学生资助管理中心主任潘晓雯 2026 年 10 月从资助系统导出、交财务处代发的国家助学金发放明细（xls 老格式），"
                   "含受助学生身份证号和银行卡号",
          planted=pl, risks=["bulk_pii_exposure"], features=["doc_properties"])


def _admission_hotline_et(c, ctx):
    rel = "招生办/2026年招生咨询热线值班安排.et"
    staff = ["苏雨萱", "卢俊杰", "任志远", "彭诗涵", "钟毅", "金诗雨", "曹雅琴", "吕振宇",
             "袁梦洁", "范子涵", "汪子墨", "石昊天"]
    n = len(staff)
    rows = [["日期", "上午（8:00-12:00）", "下午（13:00-17:30）", "晚间（18:00-22:00）", "带班"]]
    for d in range(0, 34):
        day = _dt.date(2026, 6, 25) + _dt.timedelta(days=d)
        rows.append([day.isoformat(), staff[(d * 3) % n], staff[(d * 3 + 5) % n], staff[(d * 3 + 8) % n],
                     "任志远" if day.day <= 15 else "苏雨萱"])
    rows.append([""])
    rows.append(["咨询热线：0573-88906600、0573-88906601    录取查询：zs.%s" % ctx.D])
    for name in staff:
        p = ctx.person(name)
        rows.append([name, p["dept"], p["mobile"]])
    art = xls.et_workbook(sheets=[{"name": "值班表", "rows": rows, "bold_rows": [0]}], title="招生咨询热线值班安排",
                          author="苏雨萱", company=ctx.ORG["full"], dt=dt(6, 20, 15))
    pl = [P("phone", ctx.person(name)["mobile"], "值班表 联系方式区") for name in staff]
    pl += [P("phone", "0573-88906600", "热线行"), P("person", "卢俊杰", "值班表"), P("host", "zs." + ctx.D, "热线行")]
    c.add(rel, art, fmt="et",
          scenario="招生办录取科苏雨萱用 WPS 表格排的 2026 年 6 月下旬至 7 月底招生咨询热线值班表，"
                   "招办、教务处、学工处、图书馆和计算机学院共 12 人轮班，表尾附了全部值班人员手机号",
          planted=pl, risks=["bulk_pii_exposure"], features=["doc_properties"])


def _eresources_ods(c, ctx):
    rel = "图书馆/2027年电子资源续订清单（采访部）.ods"
    rng = c.rng(rel)
    dbs = ["中文学术期刊全文库", "外文工程技术期刊库", "学位论文库", "标准全文数据库", "专利检索平台", "电子图书平台",
           "考试学习资源库", "计算机技术视频库", "引文索引数据库", "经济统计数据库", "建筑设计资源库", "化工文献库"]
    rows = [["2027 年电子资源续订清单", "", "", "", "", ""],
            ["数据库", "供应商", "访问方式", "2026 年费用（万元）", "2027 年报价（万元）", "续订意见"]]
    for k in range(32):
        d = dbs[k % len(dbs)] + ("" if k < len(dbs) else "（%s子库）" % ["理工", "人文", "医学"][k % 3])
        price = round(8 + rng.random() * 60, 1)
        rows.append([d, "数据库商 %02d" % (k % 9 + 1), ["IP 控制", "IP + CARSI", "IP + 统一认证代理"][k % 3], price,
                     round(price * (1.03 + rng.random() * 0.05), 1), ["续订", "续订", "压价后续订", "停订"][k % 4]])
    rows.append(["说明：数据库商管理后台统一使用馆员账号 lut_lib，口令 Tsg@2025，续订谈判前不要改。", "", "", "", "", ""])
    sheets = [{"name": "续订清单", "rows": rows, "merges": [(0, 0, 0, 5)]},
              {"name": "使用统计", "rows": [["数据库", "2026 年下载量", "篇均成本（元）"],
                                         [dbs[0], 418230, 0.9], [dbs[1], 96214, 6.2], [dbs[2], 53120, 3.4]],
               "hidden": True}]
    art = make_ods(sheets, title="2027年电子资源续订清单", author="贾明轩", created=dt(11, 12, 15))
    c.add(rel, art, fmt="ods",
          scenario="图书馆采访部贾明轩 2026 年 11 月用 LibreOffice 整理的电子资源续订清单，"
                   "表尾说明里写着各数据库商管理后台共用的馆员账号口令",
          planted=[P("credential", "Tsg@2025", "续订清单 表尾说明", "数据库商管理后台 lut_lib 口令"),
                   P("account", "lut_lib", "续订清单 表尾说明"), P("person", "贾明轩", "文档属性 author")],
          risks=["plaintext_credential", "default_or_weak_password"],
          features=["merged_cells", "hidden_sheet", "doc_properties"])


def _topology_vsdx(c, ctx):
    rel = "网络中心/校园网主干拓扑（2026秋）.vsdx"
    D, N, S = ctx.DEVICES, ctx.NET, ctx.SYS
    nodes = [
        {"id": "cer", "label": "教育网出口\n%s" % N["cernet"], "shape": "ellipse"},
        {"id": "isp", "label": "运营商出口\n%s" % N["isp"], "shape": "ellipse"},
        {"id": "br", "label": "%s\n%s / %s" % (D["br"]["name"], D["br"]["wan"], D["br"]["wan2"]),
         "props": {"管理账号": "netadmin", "型号": "ASR1002-X"}},
        {"id": "vpn", "label": "SSL VPN\n%s" % D["vpn"]["host"], "props": {"地址": D["vpn"]["ip"]}},
        {"id": "core", "label": "%s\n%s" % (D["core"]["name"], D["core"]["ip"]),
         "props": {"SNMP 写": ctx.PW["snmp_rw"], "型号": "CE12808"}},
        {"id": "fw", "label": "%s\n%s" % (D["fw_dc"]["name"], D["fw_dc"]["ip"])},
        {"id": "dc", "label": "数据中心业务区\n%s" % N["app"], "shape": "zone"},
        {"id": "ecard", "label": "一卡通专网\n%s" % N["ecard"], "shape": "zone"},
        {"id": "dorm", "label": "%s\n宿舍网 %s" % (D["dorm_agg"]["name"], N["dorm"])},
        {"id": "portal", "label": "Portal / RADIUS\n%s" % S["portal"]["ip"]},
        {"id": "hpc", "label": "高性能计算区\n%s" % N["hpc"], "shape": "zone"},
    ]
    edges = [("cer", "br"), ("isp", "br"), ("br", "vpn"), ("br", "core"), ("core", "fw"), ("fw", "dc"), ("fw", "ecard"),
             ("core", "dorm"), ("dorm", "portal"), ("core", "hpc")]
    art = make_vsdx(nodes, [{"source": a, "target": b, "arrow": a == "fw"} for a, b in edges], name="主干拓扑",
                    title="校园网主干拓扑", author="周博文", company=ctx.ORG["full"], created=dt(9, 2, 11))
    c.add(rel, art, fmt="vsdx",
          scenario="周博文 9 月迎新前更新的校园网主干 Visio 拓扑，滨湖、东山两校区和宿舍汇聚都画在一页上，LUT-CORE-SW01 形状数据的 SNMP 字段填的是读写团体名",
          planted=[P("credential", ctx.PW["snmp_rw"], "核心交换机形状数据", "SNMP 读写团体名"),
                   P("ip", D["br"]["wan"], "出口路由器形状"), P("ip", D["br"]["wan2"], "出口路由器形状"),
                   P("host", D["vpn"]["host"], "VPN 形状"), P("cidr", N["cernet"], "教育网出口形状"),
                   P("host", D["core"]["name"], "核心交换机形状"), P("cidr", N["dorm"], "宿舍汇聚形状")],
          risks=["plaintext_credential", "password_reuse"], features=["doc_properties"])


def _hpc_drawio(c, ctx):
    rel = "计算机学院/高性能计算平台网络与存储架构.drawio"
    S, N = ctx.SYS, ctx.NET
    pages = [
        {"name": "网络", "nodes": [
            {"id": "login", "label": "登录节点\n%s" % S["hpc"]["host"], "props": {"地址": S["hpc"]["ip"]}},
            {"id": "mgmt", "label": "管理网\n%s" % N["hpc"], "shape": "zone"},
            {"id": "ib", "label": "IB 计算网 HDR 200G\n10.111.62.0/24", "shape": "zone"},
            {"id": "gpu", "label": "GPU 服务器 ×6\n%s" % N["gpu"],
             "props": {"共享账号": "labshare", "共享口令": ctx.PW["hpc"]}},
            {"id": "slurm", "label": "slurmctld\n10.111.60.11"}],
         "edges": [{"source": "login", "target": "mgmt"}, {"source": "mgmt", "target": "slurm"},
                   {"source": "slurm", "target": "ib"}, {"source": "ib", "target": "gpu", "dashed": True}]},
        {"name": "存储", "nodes": [
            {"id": "lustre", "label": "Lustre 并行存储 1.2PB\n10.111.60.30-33"},
            {"id": "nfs", "label": "NFS 家目录\n10.111.60.40"},
            {"id": "xfer", "label": "数据交换节点\nhpc-xfer.%s" % ctx.D}],
         "edges": [{"source": "xfer", "target": "lustre", "label": "SFTP 中转"}, {"source": "nfs", "target": "lustre"}]},
    ]
    art = make_drawio(pages=pages, dt=dt(4, 18, 14))
    c.add(rel, art, fmt="drawio",
          scenario="计算机学院实验中心主任谢文韬与星算云图驻场工程师 2026 年 4 月画的 HPC 平台网络与存储架构图（draw.io 双页），"
                   "GPU 节点属性里写了共享账号口令",
          planted=[P("credential", ctx.PW["hpc"], "网络页 GPU 服务器节点属性", "GPU 服务器共享账号 labshare 口令"),
                   P("account", "labshare", "GPU 服务器节点属性"), P("cidr", N["gpu"], "网络页"),
                   P("ip", "10.111.60.11", "slurmctld 节点"), P("host", "hpc-xfer." + ctx.D, "存储页")],
          risks=["plaintext_credential", "password_reuse"], features=[])
