"""表格类：xlsx / xlsm / xls / et / ods，以及图示 vsdx / drawio（穹翼航空）。"""
from __future__ import annotations

import datetime as _dt

from fmtkit import ids, xls
from fmtkit.drawio import make_drawio
from fmtkit.odf import make_ods
from fmtkit.ooxml.xlsx import XlsxBuilder
from fmtkit.vsdx import make_vsdx

from ._util import MARK, P, dt

CHARTERS = [("QY8701", "2026-07-11", "LZY", "YLG", "WX350"), ("QY8702", "2026-07-11", "YLG", "LZY", "WX350"),
            ("QY8705", "2026-07-25", "LZY", "HSE", "NX320"), ("QY8706", "2026-07-29", "HSE", "LZY", "NX320")]
# 与扫描件《无人陪伴儿童乘机申请书（QY8701）》一致的真正无陪儿童（pdfimg._scan_umnr 同值）
UMNR_PINNED = {"name": "邱东峰", "id_card": "330106201604096877", "flight": "QY8701", "date": "2026-07-11",
               "seg": "LZY-YLG", "seat": "03A", "emer": "15000070190", "birth": (2016, 4, 9)}


def build(c, ctx):
    _charter_pax(c, ctx)
    _account_ledger(c, ctx)
    _workcard_detail(c, ctx)
    _season_schedule(c, ctx)
    _pilot_hours_xlsm(c, ctx)
    _staff_directory(c, ctx)
    _payment_xls(c, ctx)
    _dispatch_roster_et(c, ctx)
    _parts_ods(c, ctx)
    _topology_vsdx(c, ctx)
    _occ_drawio(c, ctx)


def _seat(rng, cabin_rows):
    return "%d%s" % (rng.randrange(1, cabin_rows + 1), rng.choice("ABCDEFHJK"[:6]))


def _charter_pax(c, ctx):
    rel = "市场销售部/2026年7月暑运包机旅客名单汇总.xlsx"
    rng = c.rng(rel)
    rows = [["2026 年 7 月暑运包机旅客名单汇总（研学团与旅行社包机，共 4 班）"] + [""] * 13,
            ["序号", "旅客信息", "", "", "", "", "航班信息", "", "", "", "", "服务信息", "", "紧急联系人"],
            ["", "姓名", "性别", "证件类型", "证件号", "手机号", "航班号", "日期", "航段", "座位", "电子客票号",
             "常旅客卡号", "特殊服务", "电话"]]
    seen, recs, age_of = set(), [], {}

    def new_pax(birth_year_lo, span):
        while True:
            n = ids.person_name(rng)
            if n not in seen:
                seen.add(n)
                break
        birth = _dt.date(birth_year_lo + rng.randrange(span), 1 + rng.randrange(12), 1 + rng.randrange(28))
        idc = ids.id_card(rng, birth=birth)
        sex = "男" if int(idc[16]) % 2 else "女"
        mob = ids.mobile(rng)
        emer = ids.mobile(rng)
        return {"name": n, "idc": idc, "sex": sex, "mob": mob, "emer": emer, "age": 2026 - birth.year}

    # 每班旅客构成：QY8701/QY8702 研学团（学生 9-14 岁 + 带队老师），QY8705/QY8706 旅行社包机（成人为主，
    # 各带 1 名由旅行社代办送接的无陪儿童）
    plan = {"QY8701": ("study", 220), "QY8702": ("study", 200), "QY8705": ("tour", 100), "QY8706": ("tour", 100)}
    pin = UMNR_PINNED
    k = 0
    umnr_rows, tour_rows = [], []
    for fl in CHARTERS:
        fno, fdate, seg, act = fl[0], fl[1], "%s-%s" % (fl[2], fl[3]), fl[4]
        kind, total = plan[fno]
        cabin = 48 if act == "WX350" else 30
        bucket = []
        if kind == "study":
            n_stu, n_tea = int(total * 0.84), int(total * 0.12)
            for _ in range(n_stu):
                bucket.append(new_pax(2012, 6))          # 9-14 岁学生
            for _ in range(n_tea):
                bucket.append(new_pax(1978, 21))         # 带队老师
            for _ in range(total - n_stu - n_tea):
                bucket.append(new_pax(1965, 45))         # 随队工作人员 / 家长
            # 邱东峰：与扫描件《无人陪伴儿童乘机申请书（QY8701）》一致，坐在研学航班学生段首位
            p = new_pax(2016, 1)
            p.update({"name": pin["name"], "idc": pin["id_card"], "sex": "男", "mob": ids.mobile(rng),
                      "emer": pin["emer"], "age": 10, "umnr": True})
            bucket[0] = p
        else:
            for _ in range(total):
                bucket.append(new_pax(1958, 46))         # 旅行社散客 23-68 岁
            c1 = new_pax(2015 + (fno == "QY8706"), 1)    # 无陪儿童：QY8705 为 11 岁，QY8706 为 10 岁
            c1["umnr"] = True
            bucket[0] = c1
        for p in bucket:
            tkt = "781-%010d" % (2603110000 + k * 7 + rng.randrange(7))
            ffp = ("QY%09d" % rng.randrange(10 ** 8, 10 ** 9)) if rng.random() < 0.3 else ""
            rows.append([k + 1, p["name"], p["sex"], "身份证", p["idc"], p["mob"], fno, fdate, seg,
                         _seat(rng, cabin), tkt, ffp, "", p["emer"]])
            recs.append((p["name"], p["idc"], p["mob"], p["emer"], tkt))
            age_of[id(rows[-1])] = p["age"]
            if p.get("umnr"):
                umnr_rows.append(rows[-1])
            if kind == "tour" and p["age"] >= 23:
                tour_rows.append(rows[-1])
            k += 1
    # 邱东峰座位固定为前舱 3 排（与扫描件一致）
    umnr_rows[0][9] = pin["seat"]
    # ---- 特殊服务按旅客年龄与身份回填：UMNR 仅 3 名儿童；轮椅 / 视障 / 素食均为个位数
    for r in umnr_rows:
        r[12] = "UMNR 无陪儿童"
    wchr_rows = sorted(tour_rows, key=lambda r: -age_of[id(r)])[:4]
    for r in wchr_rows:
        r[12] = "WCHR 轮椅"
    blnd_row = next(r for r in tour_rows if r[12] == "")
    blnd_row[12] = "BLND 视障"
    vgml_left = 12
    for r in tour_rows:
        if vgml_left == 0:
            break
        if r[12] == "":
            r[12] = "VGML 素食"
            vgml_left -= 1
    umnr_row = 4 + rows.index(umnr_rows[0])
    b = XlsxBuilder(dt=dt(7, 30, 18))
    b.add_sheet("旅客名单", rows, merges=["A1:N1", "A2:A3", "B2:F2", "G2:K2", "L2:M2"], hidden_cols=["N"],
                freeze="C4", col_widths={"E": 21, "F": 13, "K": 16})
    b.sheet("旅客名单").comment("M%d" % umnr_row,
                                "无陪儿童已与旅行社确认送机人与接机人信息（送机 杜梅军 15000070190，接机 孔国 17822188276），"
                                "座位安排前舱 3 排。", author="邬敏")
    stats = [["航班号", "日期", "航段", "人数", "18 岁以下", "特殊服务"]]
    for fl in CHARTERS:
        sub = [r for r in rows[3:] if r[6] == fl[0]]
        ssr_desc = "、".join(sorted({r[12] for r in sub if r[12]})) or "—"
        stats.append([fl[0], fl[1], "%s-%s" % (fl[2], fl[3]), len(sub),
                      sum(1 for r in sub if 2026 - int(r[4][6:10]) < 18), ssr_desc])
    b.add_sheet("按航班统计", stats)
    b.properties(title="暑运包机旅客名单汇总", creator="臧伟", last_modified_by="邬敏", company=ctx.ORG["full"],
                 keywords="包机;旅客名单;" + MARK)
    art = b.build()
    pl = []
    for i, (n, idc, mob, emer, tkt) in enumerate(recs[:30]):
        r = i + 4
        pl += [P("person", n, "旅客名单!B%d" % r), P("id_card", idc, "旅客名单!E%d" % r), P("phone", mob, "旅客名单!F%d" % r)]
    pl += [P("phone", pin["emer"], "旅客名单!N%d（隐藏列，送机人）" % umnr_row),
           P("person", "杜梅军", "批注（送机人）"), P("person", "孔国", "批注（接机人）"),
           P("phone", "17822188276", "批注（接机人手机）")]
    pl += [P("phone", recs[i][3], "旅客名单!N%d（隐藏列）" % (i + 4)) for i in range(5)]
    pl += [P("person", "邬敏", "批注作者 / 文档属性")]
    c.add(rel, art, fmt="xlsx",
          scenario="市场销售部销售代理管理臧伟 7 月底把 4 班暑运包机的旅客名单合并成一张表交给地服核对特殊旅客服务："
                   "QY8701/8702 为研学团（学生为主、带队老师随行），QY8705/8706 为旅行社包机，620 名旅客含证件号与"
                   "手机号，无陪儿童仅 3 名且与扫描件申请单一致，紧急联系人电话列被隐藏",
          planted=pl, risks=["bulk_pii_exposure", "sensitive_hidden_content"],
          features=["large_table", "merged_cells", "multi_row_header", "hidden_column", "comment", "doc_properties"])


def _account_ledger(c, ctx):
    rel = "信息技术部/离港订座机务等系统管理账号台账.xlsx"
    rng = c.rng(rel)
    S = ctx.SYS
    # 系统管理员与责任部门（与画像人员一致）
    owners = {"dcs": "窦立伟", "pss": "苗宇航", "soc": "商立群", "mro": "包俊杰", "qar": "解晴", "ffp": "谭博文",
              "bag": "迟丽娜", "crew": "楚怡", "gss": "牛家豪", "parts": "舒雅", "avpn": "霍明", "web": "苗宇航",
              "acars": "翟海川", "ad": "樊静怡", "bastion": "霍明"}
    dept_of = {}
    for s in ctx.STAFF:
        dept_of[s["name"]] = s["dept"]
    vendor_note = {"云衡航信": "云衡驻场服务依赖", "翼维航空": "翼维实施依赖", "星舟数据": "星舟交付依赖",
                   "云栖机场地服": "地服共管", "衡宇航材（接口）": "寄售接口", "云程数据链": "数据链服务依赖"}
    rows = [["序号", "业务系统", "主机 / 设备", "地址", "责任部门", "系统管理员", "运维厂家", "最近复核"]]
    for i, s in enumerate(ctx.SYSTEMS):
        rows.append([i + 1, s["name"], s["host"], s["ip"], dept_of[owners[s["key"]]], s["admin"],
                     s["vendor"], "2026-06-%02d" % (8 + i)])
    # 航司特有共管 / 分组设备：备份运控席、地服共管路由器、航显控制机、值机终端与自助机分批复核
    extra = [
        ("备份运控席（苍梧）", "cwu-occ01", "203.0.113.45", "运行控制中心", "sysadmin", "—"),
        ("机场接入路由器（与机场地服共管）", ctx.DEVICES["apt_rtr"]["name"], ctx.DEVICES["apt_rtr"]["ip"],
         "信息技术部", "netops", "云栖机场地服"),
        ("航显控制机（候机楼弱电间）", "lzy-fids01", "10.101.50.60", "地面服务部", "fidsadmin", "云衡航信"),
        ("值机柜台终端 01-36（分批复核）", "LZY-CKI-01～36", "10.101.50.101～136", "地面服务部", "ckiop", "云衡航信"),
        ("自助值机机 01-18", "LZY-KSK-01～18", "10.101.52.11～28", "地面服务部", "kioskmaint", "云衡航信"),
        ("行李牌打印机 01-08", "LZY-BTP-01～08", "10.101.52.41～48", "地面服务部", "svc_print", "云衡航信"),
        ("航站楼航显大屏（与机场共管）", "lzy-fids-lcd01～08", "10.101.50.61～68", "地面服务部", "fidsadmin", "云栖机场地服"),
        ("EFB 移动设备管理（MDM）", "efb-mdm01", "10.101.10.40", "信息技术部", "mdm_svc", "—"),
        ("备用运控席位终端 01-06", "LZY-OCC-BS01～06", "10.101.30.61～66", "运行控制中心", "sysadmin", "—"),
        ("机库工卡录入终端 01-20", "LZY-HGR-PT01～20", "10.101.41.10～29", "机务工程部", "mro_app", "翼维航空"),
        ("QAR 译码工作站（旧，待下线）", "qar-dec00", "10.101.40.31", "信息技术部", "qaradmin", "星舟数据"),
        ("核心交换机", ctx.DEVICES["core"]["name"], ctx.DEVICES["core"]["ip"], "信息技术部", "netadmin", "—"),
        ("互联网防火墙", ctx.DEVICES["fw_edge"]["name"], ctx.DEVICES["fw_edge"]["ip"], "信息技术部", "admin", "—"),
        ("机库交换机", ctx.DEVICES["hangar_sw"]["name"], ctx.DEVICES["hangar_sw"]["ip"], "机务工程部", "admin", "—"),
    ]
    for e in extra:
        rows.append([len(rows)] + list(e) + ["2026-06-%02d" % (24 + (len(rows) - 16) % 5)])
    pw_rows = [["主机名", "账号", "口令", "备注"]]
    for s in ctx.SYSTEMS:
        pw_rows.append([s["host"], s["admin"], s["pw"], vendor_note.get(s["vendor"], "")])
    pw_rows += [["LZY-KSK-01～18", "kioskmaint", ctx.PW["kiosk"], "出厂默认未改，换季前统一更换"],
                [ctx.DEVICES["core"]["name"], "netadmin", ctx.PW["net"], "全部交换机与路由器相同，弱口令"],
                ["LZY-CKI-01～36", "ckiop", "Ckiop#2022", "柜台自动登录，与前置库口令分离前禁改"],
                [S["ad"]["host"], "QIONGYI\\Administrator", S["ad"]["pw"], "域管理员，2025-11-19 更换"]]
    ak, sk = ids.aws_example_keys()
    oak, osk = ids.aliyun_keys(rng)
    key_rows = [["用途", "AccessKey ID", "AccessKey Secret", "负责人"],
                ["QAR 原始数据云归档对象存储（局方 30 天留存）", oak, osk, "解晴"],
                ["官网 App 推送与短信网关（境外节点）", ak, sk, "苗宇航"],
                ["订座接口 PSS API 账号", S["pss"]["admin"], S["pss"]["pw"], "苗宇航"]]
    # 值机终端分批复核记录（航司特有的批量复核台账）
    check_rows = [["批次", "终端范围", "复核日期", "复核人", "自动登录口令验证", "结果"]]
    for bt in range(6):
        lo = bt * 6 + 1
        check_rows.append(["B%d" % (bt + 1), "LZY-CKI-%02d～%02d" % (lo, lo + 5),
                           "2026-06-%02d" % (8 + bt * 2), ["牛家豪", "康小雨"][bt % 2],
                           "已验证" if bt != 3 else "待复验（B19 打印队列慢）", "通过" if bt != 3 else "复验中"])
    b = XlsxBuilder(dt=dt(6, 30, 17))
    b.add_sheet("在用系统与责任", rows, freeze="C2",
                comments={"F2": ("霍明", "dcsadmin 同时是前置库 DBA 与报文转换服务的运行账号，三季度检查已列为严重问题，"
                                          "9 月割接后随 19c 迁移一并评估改口令。"),
                          "F15": ("樊静怡", "域管理员口令 2025 年 11 月 19 日更换并录入隐藏表，换季前不再改；"
                                            "改完先经堡垒机验证再同步口令库。")})
    b.add_sheet("运维口令", pw_rows, state="hidden")
    b.add_sheet("云密钥与接口令牌", key_rows, state="veryHidden")
    b.add_sheet("值机终端复核", check_rows)
    b.properties(title="系统管理账号台账", creator="霍明", last_modified_by="樊静怡", company=ctx.ORG["full"],
                 keywords="账号台账;" + MARK, description="仅限信息技术部内部使用")
    art = b.build()
    pl = [P("credential", s["pw"], "运维口令!C%d（隐藏表）" % (i + 2), "%s 管理口令" % s["name"])
          for i, s in enumerate(ctx.SYSTEMS)]
    pl += [P("account", s["admin"], "在用系统与责任!F%d" % (i + 2)) for i, s in enumerate(ctx.SYSTEMS[:8])]
    pl += [P("host", s["host"], "在用系统与责任!C%d" % (i + 2)) for i, s in enumerate(ctx.SYSTEMS[:6])]
    pl += [P("business_system", s["name"], "在用系统与责任!B%d" % (i + 2)) for i, s in enumerate(ctx.SYSTEMS[:8])]
    pl += [P("access_key", oak, "云密钥与接口令牌!B2（深度隐藏）"), P("access_key", osk, "云密钥与接口令牌!C2（深度隐藏）"),
           P("access_key", ak, "云密钥与接口令牌!B3"), P("access_key", sk, "云密钥与接口令牌!C3"),
           P("credential", ctx.PW["kiosk"], "口令 隐藏表", "自助值机机出厂默认口令"),
           P("credential", ctx.PW["net"], "口令 隐藏表", "交换机本地账号口令"),
           P("credential", "Ckiop#2022", "口令 隐藏表", "值机柜台终端自动登录账号口令"),
           P("ip", "10.101.50.60", "在用系统与责任!D19（航显控制机）"),
           P("account", "fidsadmin", "在用系统与责任!F19")]
    c.add(rel, art, fmt="xlsx",
          scenario="信息技术部霍明维护、樊静怡 6 月复核的系统账号台账：可见页只留系统、责任部门与系统管理员，"
                   "口令页隐藏，云密钥深度隐藏，另附值机终端分批复核记录；域管理员口令为 2025 年 11 月更换后的当前值",
          planted=pl, risks=["plaintext_credential", "privileged_account_exposure", "sensitive_hidden_content",
                             "password_reuse", "default_or_weak_password"],
          features=["hidden_sheet", "very_hidden_sheet", "comment", "doc_properties"])


def _workcard_detail(c, ctx):
    rel = "机务工程/机务维修系统工卡执行明细（2026年8月）.xlsx"
    rng = c.rng(rel)
    stations = [("HGR-WS-%02d" % k, ids.mac_address(rng, style="colon")) for k in range(1, 7)]
    # C 检例行工卡按 ATA 章节与区域配对（编号连续，属于全包 212 张例行工卡的前 46 张）
    tasks = [
        ("发动机", "左发高压涡轮叶片孔探检查（ATA 72）", 4.5), ("发动机", "右发高压涡轮叶片孔探检查（ATA 72）", 4.5),
        ("发动机", "发动机滑油滤取出检查（ATA 79）", 1.5), ("发动机", "IDG 滑油量检查与补充（ATA 24）", 1.0),
        ("发动机", "APU 起动机更换（ATA 49）", 2.5), ("发动机", "发动机风扇整流罩锁扣检查（ATA 78）", 1.0),
        ("起落架", "主起落架减震支柱充气勤务（ATA 32）", 3.0), ("起落架", "前起落架转弯作动筒密封件更换（ATA 32）", 2.5),
        ("起落架", "主轮轮胎磨损测量与换位（ATA 32）", 2.0), ("起落架", "刹车磨损指示杆测量（ATA 32）", 1.0),
        ("起落架", "起落架收放功能测试（ATA 32）", 2.5), ("起落架", "机轮舱门连锁机构润滑（ATA 32）", 1.0),
        ("机身", "47-52 框蒙皮搭接处详细目视检查（ATA 53）", 3.5), ("机身", "勤务门铰链与锁销润滑（ATA 52）", 1.0),
        ("机身", "客舱窗框密封检查（ATA 53）", 1.5), ("机身", "紧急出口滑梯包检查（ATA 25）", 2.0),
        ("机身", "APU 灭火瓶称重（ATA 26）", 1.0), ("机身", "饮水与污水系统勤务（ATA 38）", 1.5),
        ("机翼", "主翼前缘一般目视检查（ATA 57）", 2.0), ("机翼", "襟翼滑轨润滑与磨损检查（ATA 27）", 2.0),
        ("机翼", "副翼铰链间隙测量（ATA 27）", 1.5), ("机翼", "油箱放沉淀与取样（ATA 28）", 1.0),
        ("机翼", "翼尖放电刷检查（ATA 57）", 0.8),
        ("客舱", "座椅滑轨润滑与锁扣检查（ATA 25）", 2.0), ("客舱", "乘务员座椅锁扣更换（ATA 25）", 1.5),
        ("客舱", "旅客氧气面罩发生器检查（ATA 35）", 1.5), ("客舱", "安全带张力抽检（ATA 25）", 1.0),
        ("客舱", "厨房插件功能测试（ATA 25）", 1.5), ("客舱", "客舱照明与告示牌检查（ATA 33）", 1.0),
        ("客舱", "盥洗室烟雾探测器功能测试（ATA 26）", 1.0),
        ("货舱", "后货舱地板梁腐蚀检查（ATA 53）", 3.0), ("货舱", "货舱门密封件检查（ATA 52）", 1.5),
        ("货舱", "货舱防火层完整性检查（ATA 26）", 1.5), ("货舱", "装载限动装置功能测试（ATA 50）", 1.0),
        ("航电舱", "飞行数据采集组件软件升级（ATA 31）", 2.5), ("航电舱", "气象雷达收发机功能测试（ATA 34）", 1.5),
        ("航电舱", "蓄电池容量测试（ATA 24）", 2.0), ("航电舱", "静压系统渗漏检查（ATA 34）", 1.5),
        ("航电舱", "ECAM 警告测试（ATA 31）", 1.0),
        ("尾翼", "升降舵连接螺栓无损检测（ATA 55）", 3.0), ("尾翼", "方向舵作动筒液压油补充（ATA 29）", 1.0),
        ("尾翼", "平尾配平机构润滑（ATA 27）", 1.5), ("发动机", "反推作动筒注油（ATA 78）", 1.2),
        ("机身", "天线与射频馈线外观检查（ATA 23）", 1.0), ("航电舱", "QAR 快速下载模块加装后测试（ATA 31）", 2.0),
        ("客舱", "乘务员便携式氧气瓶压力检查（ATA 35）", 1.0),
    ]
    assert len(tasks) == 46
    rows = [["工卡号", "区域", "工作内容", "工时", "执行人", "检验人", "完成日期", "录入终端", "终端 MAC", "状态"]]
    execs = ["翼维航空 卓文亮", "翼维航空 外委结构组", "翼维航空 外委发动机组", "翼维航空 外委航电组",
             "翼维航空 外委客舱组"]
    checkers = ["阎振宇", "裴志刚", "包俊杰", "喻婷婷", "申立"]
    for k, (zone, desc, hrs) in enumerate(tasks):
        st = stations[rng.randrange(len(stations))]
        pending = k in (9, 30, 40)
        rows.append(["QY-C2-0306-%04d" % (101 + k), zone, desc, hrs, execs[rng.randrange(len(execs))],
                     checkers[rng.randrange(len(checkers))], "2026-08-%02d" % (4 + rng.randrange(22)),
                     st[0], st[1], "待工程评估" if pending else "已关闭"])
    rows.append(["备注：8 月 12 日、20 日外委现场补录的原始记录 3 条附在下方，已与系统逐条核对。"] + [""] * 9)
    notes = [("HGR-WS-03", "非例行 NRC-B306-C2-0047 后货舱地板梁腐蚀；录入账号 机务维修系统 %s / %s（外委共用）"
              % (ctx.SYS["mro"]["admin"], ctx.PW["mro"])),
             ("HGR-WS-05", "机库无线 QY-Hangar 口令 Hangar#0806"),
             ("HGR-WS-06", "QAR 快速下载工具 %s / %s" % (ctx.SYS["qar"]["admin"], ctx.PW["qar"]))]
    start = len(rows) + 1
    for h, n in notes:
        rows.append([h, "补录记录", n] + [""] * 7)
    b = XlsxBuilder(dt=dt(8, 31, 18))
    b.add_sheet("工卡明细", rows, hidden_rows=list(range(start, start + len(notes))), freeze="B2")
    b.add_sheet("区域说明", [["区域", "对应 ATA / 维修手册范围"],
                            ["发动机", "ATA 49 / 72 / 78 / 79"], ["起落架", "ATA 32"],
                            ["机身", "ATA 26 / 38 / 52 / 53"], ["机翼", "ATA 27 / 28 / 57"],
                            ["客舱", "ATA 25 / 26 / 33 / 35"], ["货舱", "ATA 26 / 50 / 52 / 53"],
                            ["航电舱", "ATA 23 / 24 / 31 / 34"], ["尾翼", "ATA 27 / 29 / 55"]])
    b.properties(title="机务维修系统工卡执行明细", creator="包俊杰", company=ctx.ORG["full"], keywords="工卡;C检;" + MARK)
    art = b.build()
    pl = [P("mac", stations[k][1], "工卡明细!I%d" % (k + 2)) for k in range(6)]
    pl += [P("host", stations[k][0], "工卡明细!H%d" % (k + 2)) for k in range(3)]
    pl += [P("credential", ctx.PW["mro"], "工卡明细 隐藏行 %d" % start, "机务维修系统数据库应用口令"),
           P("credential", "Hangar#0806", "工卡明细 隐藏行 %d" % (start + 1), "机库无线口令"),
           P("credential", ctx.PW["qar"], "工卡明细 隐藏行 %d" % (start + 2), "QAR 译码平台口令"),
           P("account", ctx.SYS["mro"]["admin"], "工卡明细 隐藏行 %d" % start)]
    c.add(rel, art, fmt="xlsx",
          scenario="维修控制员包俊杰 8 月底从机务维修系统导出的 B-Q306 C 检工卡执行明细（例行工卡前 46 张，编号与"
                   "全包 212 张连续），非例行工卡按 NRC-B306-C2 加流水号编号；外委现场补录的临时记录（含共用录入"
                   "账号口令）藏在隐藏行里",
          planted=pl, risks=["plaintext_credential", "sensitive_hidden_content", "password_reuse",
                             "privileged_account_exposure"],
          features=["hidden_row", "doc_properties"])


def _season_schedule(c, ctx):
    rel = "运行控制/2026冬春航季航班计划表.xlsx"
    rng = c.rng(rel)
    # 每条航线的单程块时间（分钟）与班期；宽体 WX350 只飞北溟、寒山两条高高原/长航线
    routes = [("CWU", 85, "1234567", 3), ("TZX", 95, "12345", 2), ("LYX", 120, "1234567", 2),
              ("QXC", 105, "135", 1), ("YLG", 150, "1234567", 2), ("BMN", 190, "1234567", 2),
              ("WJG", 130, "246", 1), ("JCH", 155, "135", 1), ("HSE", 205, "12345", 2)]
    rows = [["2026/2027 冬春航季航班计划（2026-10-25 起执行）", "", "", "", "", "", "", "", ""],
            ["航班号", "航段", "机型", "班期", "离港", "到港", "座位数", "时刻协调备注（内部）", "航线经理"]]
    mgr = ["简宏", "臧伟", "宁可欣"]
    no = 1201
    for k, (a, blk, dow, pairs) in enumerate(routes):
        act = "WX350" if a in ("BMN", "HSE") else "NX320"
        seats = 280 if act == "WX350" else 174
        for p in range(pairs):
            dep = 6 + k + p * 4                        # 出港时刻按航线错开
            out_dep = "%02d:%02d" % (dep, (k * 9 + p * 20) % 60)
            arr_m = dep * 60 + (k * 9 + p * 20) % 60 + blk
            out_arr = "%02d:%02d" % ((arr_m // 60) % 24, arr_m % 60)
            ret_dep_m = arr_m + 55                     # 过站 55 分钟
            ret_dep = "%02d:%02d" % ((ret_dep_m // 60) % 24, ret_dep_m % 60)
            ret_arr_m = ret_dep_m + blk + 10           # 回程逆风多留 10 分钟
            ret_arr = "%02d:%02d" % ((ret_arr_m // 60) % 24, ret_arr_m % 60)
            note = "时刻待确认，协调人顾长风 %s" % ctx.VENDOR["云栖机场地服"]["mobile"] if (no + p * 2) % 12 == 1 else ""
            rows.append(["QY%d" % no, "LZY-%s" % a, act, dow, out_dep, out_arr, seats, note, mgr[k % 3]])
            rows.append(["QY%d" % (no + 1), "%s-LZY" % a, act, dow, ret_dep, ret_arr, seats, note, mgr[k % 3]])
            no += 2
    rows.append(["航线：%s" % "、".join("%s %s" % kv for kv in ctx.AIRPORTS), "", "", "", "", "", "", "", ""])
    b = XlsxBuilder(dt=dt(9, 28, 16))
    b.add_sheet("航班计划", rows, merges=["A1:I1"], hidden_cols=["H"], freeze="B3")
    b.add_sheet("运力汇总", [["机型", "架数", "日利用率（小时）"], ["NX320", 24, 10.6], ["WX350", 6, 12.1]])
    b.properties(title="2026冬春航季航班计划表", creator="简宏", company=ctx.ORG["full"], keywords="航季;航班计划;" + MARK)
    art = b.build()
    c.add(rel, art, fmt="xlsx",
          scenario="市场销售部收益管理专员简宏 9 月底定稿的冬春航季航班计划表：往返航班号成对（奇偶相邻）、"
                   "块时间按航段距离区分、宽体 WX350 全部投在北溟与寒山航线；隐藏列记着机场时刻协调人的手机号",
          planted=[P("phone", ctx.VENDOR["云栖机场地服"]["mobile"], "航班计划 H 列（隐藏）"),
                   P("person", "顾长风", "航班计划 H 列（隐藏）"), P("person", "简宏", "航线经理列"),
                   P("organization", ctx.ORG["full"], "文档属性 Company")],
          risks=["sensitive_hidden_content"], features=["hidden_column", "merged_cells", "doc_properties"])


def _pilot_hours_xlsm(c, ctx):
    rel = "飞行部/飞行员飞行小时与执勤期统计.xlsm"
    rng = c.rng(rel)
    # 前 4 行为画像中的飞行部人员（工号与画像一致），其余为排班系统里的其他飞行员
    fixed = [("晏子豪", "NX320", "机长"), ("沈慕白", "NX320", "副驾驶"), ("蓝天佑", "WX350", "机长"),
             ("杭建国", "WX350", "教员")]
    names, seen = [], set()
    while len(names) < 36:
        n = ids.person_name(rng)
        if n not in seen:
            seen.add(n)
            names.append(n)
    rows = [["工号", "姓名", "机型", "技术等级", "本月飞行小时", "本月执勤期（小时）", "连续 7 日飞行",
             "年度累计", "证件号", "手机号", "是否超限"]]
    plants = []
    for k in range(40):
        if k < 4:
            n, act, level = fixed[k]
            emp = ctx.person(n)["emp_id"]
            idc, mob = ctx.person(n)["id_card"], ctx.person(n)["mobile"]
        else:
            n = names[k - 4]
            emp = "QY%06d" % (315700 + k * 13)
            birth = _dt.date(1980 + rng.randrange(18), 1 + rng.randrange(12), 1 + rng.randrange(28))
            idc, mob = ids.id_card(rng, birth=birth), ids.mobile(rng)
            act = rng.choice(["NX320", "NX320", "WX350"])
            level = rng.choice(["机长", "副驾驶", "第二副驾驶", "教员"])
        h = round((46 if act == "NX320" else 58) + rng.random() * (38 if act == "NX320" else 34), 1)
        duty = round(h * (1.15 + rng.random() * 0.6), 1)          # 执勤期与小时相关但非固定倍数
        w7 = round(h * (0.22 + rng.random() * 0.1), 1)
        year = round(h * (9 + rng.random() * 2.5), 1)
        warn = "是" if (h > 88 or w7 > 25) else "否"
        rows.append([emp, n, act, level, h, duty, w7, year, idc, mob, warn])
        if k < 6:
            plants += [P("person", n, "10月统计 姓名列"), P("id_card", idc, "10月统计 证件号列"),
                       P("phone", mob, "10月统计 手机号列")]
    b = XlsxBuilder(dt=dt(10, 31, 17))
    b.add_sheet("10月统计", rows, freeze="C2")
    b.define_name("月上限", "'10月统计'!$E$1", comment="月飞行小时上限 90")
    b.properties(title="飞行员飞行小时与执勤期统计", creator="楚怡", company=ctx.ORG["full"], keywords="飞行小时;执勤期;" + MARK)
    vba = ("Attribute VB_Name = \"Module1\"\n"
           "' 标出飞行小时或连续 7 日飞行接近上限的飞行员（虚构测试宏）\n"
           "Sub MarkLimit()\n"
           "    Dim r As Long\n"
           "    For r = 2 To 41\n"
           "        If Worksheets(\"10月统计\").Cells(r, 5).Value > 90 Or Worksheets(\"10月统计\").Cells(r, 7).Value > 25 Then\n"
           "            Worksheets(\"10月统计\").Cells(r, 11).Value = \"是\"\n"
           "        End If\n"
           "    Next r\n"
           "End Sub\n")
    art = b.build(macro=True, vba_module_code=vba)
    c.add(rel, art, fmt="xlsm",
          scenario="飞行部机组排班员楚怡 10 月底从排班系统导出后用宏标注超限预警的飞行员飞行小时统计表，"
                   "含证件号与手机号列，工号沿用画像 QY+6 位编号",
          planted=plants + [P("person", "楚怡", "文档属性 Creator")],
          risks=["bulk_pii_exposure"], features=["macro_flag", "doc_properties"])


def _staff_directory(c, ctx):
    rel = "综合管理部/暑运保障期间机关与一线人员通讯录（2026年6月）.xlsx"
    rows = [["工号", "姓名", "部门", "岗位", "手机", "办公电话", "邮箱"]]
    for s in ctx.STAFF:
        rows.append([s["emp_id"], s["name"], s["dept"], s["title"], s["mobile"], s["ext"], s["email"]])
    links = {"G%d" % (i + 2): ("mailto:" + s["email"], "发邮件") for i, s in enumerate(ctx.STAFF[:6])}
    unc = "\\\\fs01.corp.qiongyi-air.example\\人力资源\\空勤证件照\\"
    links["A%d" % (len(rows) + 2)] = (unc, "空勤证件照目录")
    rows += [[""], ["空勤证件照目录（人力资源共享）"]]
    b = XlsxBuilder(dt=dt(6, 3, 9))
    b.add_sheet("通讯录", rows, hyperlinks=links, freeze="C2")
    b.add_sheet("部门", [["部门", "代码", "负责人"]] + [[d["name"], d["code"], d["head"]] for d in ctx.DEPARTMENTS])
    b.properties(title="暑运保障通讯录", creator="涂晓光", company=ctx.ORG["full"], keywords="通讯录;" + MARK)
    art = b.build()
    pl = []
    for i, s in enumerate(ctx.STAFF[:20]):
        pl += [P("person", s["name"], "通讯录!B%d" % (i + 2)), P("phone", s["mobile"], "通讯录!E%d" % (i + 2)),
               P("email", s["email"], "通讯录!G%d" % (i + 2))]
    pl += [P("department", d["name"], "部门!A%d" % (i + 2)) for i, d in enumerate(ctx.DEPARTMENTS)]
    pl += [P("url", unc, "通讯录 末行超链接（UNC）")]
    c.add(rel, art, fmt="xlsx",
          scenario="暑运开始前涂晓光让各部门把夜班和外站值守人员也补进来，6 月 3 日发到全公司群的通讯录；"
                   "表尾那行超链接直通人力资源共享盘上的空勤人员证件照文件夹",
          planted=pl, risks=["bulk_pii_exposure", "external_reference_honeytoken"], features=["unc_path", "doc_properties"])


def _payment_xls(c, ctx):
    rel = "财务/2025年航材寄售与托管服务付款台账（审计调阅）.xls"
    rng = c.rng(rel)
    vend = [(ctx.VENDOR[k]["name"], ids.uscc(rng), ids.bank_card(rng, "622575"))
            for k in ("衡宇航材", "云衡航信", "星舟数据")]
    items = ["刹车组件寄售结算", "轮胎寄售结算", "离港系统托管费", "订座接口年费", "QAR 译码服务费", "飞行品质分析报告",
             "滤芯批量采购", "厨房插件送修", "电子客票处理费", "数据链报文费"]
    rows = [["付款日期", "收款单位", "统一社会信用代码", "收款账号", "合同号", "摘要", "金额（元）", "经办"]]
    for k in range(33):
        v = vend[k % 3]
        rows.append(["2025-%02d-%02d" % (1 + k // 3, 6 + (k % 3) * 8), v[0], v[1], v[2], "QY-CW-2025-%03d" % (61 + k),
                     items[k % len(items)], 8600 + rng.randrange(680000), "冷佳"])
    art = xls.xls_workbook(sheets=[{"name": "付款明细", "rows": rows, "bold_rows": [0], "col_widths": {1: 30, 3: 24}}],
                           title="2025年航材寄售与托管服务付款台账", author="冷佳", company=ctx.ORG["full"],
                           dt=dt(1, 19, 10))
    pl = [P("uscc", v[1], "付款明细 C 列") for v in vend] + [P("bank_card", v[2], "付款明细 D 列") for v in vend]
    pl += [P("organization", v[0], "付款明细 B 列") for v in vend] + [P("person", "冷佳", "经办列")]
    c.add(rel, art, fmt="xls",
          scenario="年审会计师要抽查刹车组件、轮胎寄售结算和离港托管费是否按合同付款，冷佳 1 月 19 日从老版财务软件"
                   "另存成 97-2003 工作簿交过去，三家供应商的收款账号和信用代码逐笔列着",
          planted=pl, risks=[], features=["doc_properties"])


def _dispatch_roster_et(c, ctx):
    rel = "运行控制/2026年11月签派值班排班表.et"
    names = ["柏晓峰", "甘雨桐", "车文博", "卜嘉怡", "翟海川"]
    rows = [["日期", "主任签派", "放行签派（白）", "放行签派（夜）", "运行监控", "值班经理"]]
    for d in range(1, 31):
        rows.append(["2026-11-%02d" % d, names[d % 3], names[(d + 1) % 3], names[(d + 2) % 3], names[3 + d % 2], "商立群"])
    rows.append([""])
    rows.append(["签派席位电话：0573-6630555    值班经理直线：0573-6630556"])
    for n in names + ["商立群"]:
        p = ctx.person(n)
        rows.append([n, p["title"], p["mobile"]])
    art = xls.et_workbook(sheets=[{"name": "11月排班", "rows": rows, "bold_rows": [0]}], title="签派值班排班表",
                          author="卜嘉怡", company=ctx.ORG["full"], dt=dt(10, 27, 15))
    pl = [P("phone", ctx.person(n)["mobile"], "11月排班 联系方式区") for n in names]
    pl += [P("person", n, "11月排班") for n in names[:3]] + [P("phone", "0573-6630555", "席位电话行")]
    c.add(rel, art, fmt="et",
          scenario="换季后第一个月放行签派要按白夜两班轮转，卜嘉怡 10 月 27 日在家里电脑上用 WPS 排好后发到签派群，"
                   "表下面列了席位直线和五名签派、监控人员及值班经理的私人手机",
          planted=pl, risks=[], features=["doc_properties"])


def _parts_ods(c, ctx):
    rel = "航材管理/航材库存与寄售件清单（LibreOffice导出）.ods"
    rng = c.rng(rel)
    parts = ["主轮刹车组件", "主轮轮胎", "前轮轮胎", "液压滤芯", "燃油滤芯", "航行灯组件", "厨房烧水杯", "座椅安全带",
             "氧气面罩组件", "滑梯压力瓶", "空调组件活门", "APU 起动机"]
    rows = [["航材库存与寄售件清单", "", "", "", "", ""], ["件号", "名称", "适用机型", "库存", "其中寄售", "库位"]]
    for k in range(36):
        rows.append(["QP-%05d" % (52000 + k * 13), parts[k % len(parts)], "NX320" if k % 5 else "WX350",
                     rng.randrange(0, 24), rng.randrange(0, 6), "L%02d-%d" % (k % 12 + 1, k % 4 + 1)])
    rows.append(["说明：AOG 应急库门禁密码已改为 360517，钥匙在维修控制中心包俊杰处。", "", "", "", "", ""])
    sheets = [{"name": "库存", "rows": rows, "merges": [(0, 0, 0, 5)]},
              {"name": "领用记录", "rows": [["日期", "件号", "数量", "领用人"],
                                         ["2026-10-12", "QP-52000", 2, "阎振宇"], ["2026-10-14", "QP-52013", 4, "阎振宇"]],
               "hidden": True}]
    art = make_ods(sheets, title="航材库存与寄售件清单", author="舒雅", created=dt(10, 15, 16))
    c.add(rel, art, fmt="ods",
          scenario="航材计划员舒雅 10 月用 LibreOffice 维护的航材库存与寄售件清单，表尾记了 AOG 应急库门禁密码",
          planted=[P("credential", "360517", "库存 表尾说明", "AOG 应急库门禁密码"),
                   P("person", "包俊杰", "库存 表尾说明"), P("person", "阎振宇", "领用记录（隐藏表）")],
          risks=["plaintext_credential", "default_or_weak_password", "sensitive_hidden_content"],
          features=["merged_cells", "hidden_sheet", "doc_properties"])


def _topology_vsdx(c, ctx):
    rel = "网络拓扑/穹翼航空总部与机场网络拓扑（2026Q3）.vsdx"
    DV, S, N = ctx.DEVICES, ctx.SYS, ctx.NET
    nodes = [
        {"id": "inet", "label": "互联网出口\n%s" % N["internet"], "shape": "ellipse"},
        {"id": "fw", "label": "%s\n%s / %s" % (DV["fw_edge"]["name"], DV["fw_edge"]["ip"], DV["fw_edge"]["wan"]),
         "props": {"管理账号": "admin", "型号": "FGT100F"}},
        {"id": "vpn", "label": "机场 VPN\n%s" % DV["vpn"]["host"], "props": {"地址": DV["vpn"]["ip"]}},
        {"id": "core", "label": "%s\n%s" % (DV["core"]["name"], DV["core"]["ip"]), "props": {"SNMP": ctx.PW["snmp_rw"]}},
        {"id": "app", "label": "应用区\n%s" % N["app"], "shape": "zone"},
        {"id": "soc", "label": "运控区\n%s" % N["soc"], "shape": "zone"},
        {"id": "hgr", "label": "%s\n%s" % (DV["hangar_sw"]["name"], DV["hangar_sw"]["ip"])},
        {"id": "apt", "label": "%s\n%s → 机场 %s" % (DV["apt_rtr"]["name"], DV["apt_rtr"]["ip"], DV["apt_rtr"]["wan"])},
        {"id": "dcs", "label": "%s\n%s" % (S["dcs"]["host"], S["dcs"]["ip"])},
        {"id": "kiosk", "label": "自助值机机\n%s" % N["kiosk"]},
    ]
    edges = [("inet", "fw"), ("fw", "vpn"), ("fw", "core"), ("core", "app"), ("core", "soc"), ("core", "hgr"),
             ("core", "apt"), ("apt", "dcs"), ("apt", "kiosk")]
    art = make_vsdx(nodes, [{"source": a, "target": b, "arrow": a == "apt"} for a, b in edges], name="总部与机场拓扑",
                    title="穹翼航空总部与机场网络拓扑", author="霍明", company=ctx.ORG["full"], created=dt(9, 6, 11))
    c.add(rel, art, fmt="vsdx",
          scenario="9 月 15 日离港前置机割接评审要看新旧前置机走哪条专线，霍明连夜在 Visio 里补画了机场接入区和"
                   "自助值机网段，总部核心交换机那个图形的属性里还留着 SNMP 读写团体名",
          planted=[P("credential", ctx.PW["snmp_rw"], "核心交换机形状数据 SNMP", "SNMP 读写团体名"),
                   P("ip", DV["fw_edge"]["wan"], "防火墙形状"), P("host", DV["vpn"]["host"], "机场 VPN 形状"),
                   P("ip", DV["apt_rtr"]["wan"], "接入路由器形状"), P("cidr", N["internet"], "互联网出口形状"),
                   P("cidr", N["kiosk"], "自助值机机形状"), P("host", DV["core"]["name"], "核心交换机形状")],
          risks=["plaintext_credential", "password_reuse"], features=["doc_properties"])


def _occ_drawio(c, ctx):
    rel = "网络拓扑/运控区与机场接入区网络示意.drawio"
    S, N = ctx.SYS, ctx.NET
    pages = [
        {"name": "运控区", "nodes": [
            {"id": "soc", "label": "运行控制系统\n%s" % S["soc"]["ip"], "props": {"数据库": S["soc"]["db"]}},
            {"id": "crew", "label": "机组排班系统\n%s" % S["crew"]["ip"]},
            {"id": "acars", "label": "ACARS 网关\n%s" % S["acars"]["ip"],
             "props": {"维护账号": S["acars"]["admin"], "维护口令": S["acars"]["pw"], "管理口": "Telnet 23"}},
            {"id": "dl", "label": "数据链服务商\n%s" % N["acars_wan"], "shape": "ellipse"}],
         "edges": [{"source": "soc", "target": "acars"}, {"source": "crew", "target": "soc"},
                   {"source": "acars", "target": "dl", "label": "专线 MPLS", "dashed": True}]},
        {"name": "机场接入区", "nodes": [
            {"id": "rtr", "label": "机场接入路由器\n%s" % ctx.DEVICES["apt_rtr"]["ip"]},
            {"id": "fe", "label": "离港前置机\n%s" % S["dcs"]["ip"]},
            {"id": "cki", "label": "值机柜台 36 台\n10.101.50.101-136", "shape": "zone"},
            {"id": "ksk", "label": "自助值机机 18 台\n%s" % N["kiosk"], "props": {"维护账号": "kioskmaint"}}],
         "edges": [{"source": "rtr", "target": "fe"}, {"source": "fe", "target": "cki"},
                   {"source": "fe", "target": "ksk", "arrow": True}]},
    ]
    art = make_drawio(pages=pages, dt=dt(9, 2, 14))
    c.add(rel, art, fmt="drawio",
          scenario="运行监控席翟海川为运控区网络改造画的运控区与机场接入区示意图（draw.io 双页），ACARS 网关节点属性里留了维护口令",
          planted=[P("credential", S["acars"]["pw"], "运控区页 ACARS 网关节点属性", "ACARS 网关维护口令"),
                   P("account", S["acars"]["admin"], "ACARS 网关节点属性"), P("cidr", N["acars_wan"], "运控区页"),
                   P("ip", S["soc"]["ip"], "运控区页"), P("ip", S["dcs"]["ip"], "机场接入区页"),
                   P("account", "kioskmaint", "自助值机机节点属性")],
          risks=["plaintext_credential", "privileged_account_exposure", "password_reuse"], features=[])
