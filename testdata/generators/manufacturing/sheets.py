"""表格类（xlsx / xlsm / xls / et / ods）与图示（vsdx / drawio）。"""
from __future__ import annotations

from fmtkit import ids, xls
from fmtkit.drawio import make_drawio
from fmtkit.odf import make_ods
from fmtkit.ooxml.xlsx import XlsxBuilder, XlsxCell
from fmtkit.vsdx import make_vsdx

from ._util import MARK, P, dt


def build(c, ctx):
    _process_bom(c, ctx)
    _account_ledger(c, ctx)
    _oee_monthly(c, ctx)
    _srm_supplier(c, ctx)
    _iqc_xlsm(c, ctx)
    _directory(c, ctx)
    _payment_xls(c, ctx)
    _roster_et(c, ctx)
    _spares_ods(c, ctx)
    _topology_vsdx(c, ctx)
    _l1_zones_drawio(c, ctx)


# 工艺 BOM：部件组 → 二级零件（手写，名称 / 规格 / 单位 / 用量 / 单价 / 供应商一一对应）。
# 关键四大项价格与《HJ-VMC850 五轴机型量产导入方案》的成本拆分一致：
#   大件铸件（床身 16,800 + 立柱 13,400 + 滑座 7,400 + 工作台 3,400）= 4.1 万；
#   电主轴单元 6.2 万；摇篮转台本体 9.8 万；数控装置 7.5 万。
# 其余零件合计后由 13 组“柜内布线与辅材”平衡到整机材料成本 41.6 万（导入方案第四节）。
_BOM_GROUPS = [
    ("01", "床身组件", "ST01", [
        ("床身铸件", "HT300 时效处理", "件", 1, 16800, "岱衡精密", "Y", 45),
        ("导轨安装板", "HT250 淬硬", "件", 2, 850, "—", "", 30),
        ("排屑槽铸件", "HT200", "件", 1, 950, "岱衡精密", "", 30),
        ("冷却水箱支架", "Q235-A 焊接件", "件", 1, 380, "—", "", 15),
        ("调平垫铁", "S78-2 型", "件", 6, 45, "—", "", 7),
    ]),
    ("02", "立柱组件", "ST02", [
        ("立柱铸件", "HT300 时效处理", "件", 1, 13400, "岱衡精密", "Y", 45),
        ("配重块", "HT200 含护罩", "套", 1, 720, "—", "", 30),
        ("配重链条", "LH0822 环链", "条", 1, 250, "—", "", 15),
        ("链轮座", "45 钢", "件", 2, 90, "—", "", 15),
        ("立柱导轨防护带", "铠甲式", "条", 2, 300, "—", "", 15),
    ]),
    ("03", "滑座与工作台", "ST03", [
        ("滑座铸件", "HT300 时效处理", "件", 1, 7400, "岱衡精密", "", 45),
        ("工作台", "HT250 矩形", "件", 1, 3400, "岱衡精密", "", 45),
        ("T 形槽镶条", "D 型 18 mm", "条", 3, 170, "—", "", 15),
        ("压板", "45 钢 淬火", "件", 4, 58, "—", "", 15),
        ("楔铁", "镶铜", "件", 2, 72, "—", "", 15),
        ("定位销", "φ12 h6×40", "件", 2, 33, "—", "", 7),
    ]),
    ("04", "X 向进给", "ST04", [
        ("滚珠丝杠 X", "R40-10 L=1150", "根", 1, 6300, "鸿屹传动", "", 60),
        ("直线导轨 X", "HGH35 配副", "根", 4, 890, "鸿屹传动", "", 60),
        ("丝杠轴承座", "BK40 / BF40", "套", 1, 800, "鸿屹传动", "", 45),
        ("联轴器", "膜片 φ55", "套", 1, 360, "—", "", 30),
        ("伺服电机 X", "3.0 kW 绝对值", "台", 1, 4150, "—", "", 45),
        ("防护伸缩罩 X", "风琴式", "套", 1, 720, "—", "", 30),
    ]),
    ("05", "Y 向进给", "ST05", [
        ("滚珠丝杠 Y", "R40-10 L=1320", "根", 1, 6300, "鸿屹传动", "", 60),
        ("直线导轨 Y", "HGH35 配副", "根", 4, 890, "鸿屹传动", "", 60),
        ("丝杠轴承座", "BK40 / BF40", "套", 1, 800, "鸿屹传动", "", 45),
        ("联轴器", "膜片 φ55", "套", 1, 360, "—", "", 30),
        ("伺服电机 Y", "3.0 kW 绝对值", "台", 1, 4150, "—", "", 45),
        ("防护伸缩罩 Y", "风琴式", "套", 1, 720, "—", "", 30),
    ]),
    ("06", "Z 向进给", "ST06", [
        ("滚珠丝杠 Z", "R40-12 L=980", "根", 1, 6550, "鸿屹传动", "", 60),
        ("直线导轨 Z", "HGH35 配副", "根", 4, 890, "鸿屹传动", "", 60),
        ("丝杠支撑座", "EK40 / FK40", "套", 1, 800, "鸿屹传动", "", 45),
        ("抱闸制动器", "电磁失电型", "只", 1, 640, "—", "", 30),
        ("联轴器", "膜片 φ55", "套", 1, 360, "—", "", 30),
        ("伺服电机 Z", "3.5 kW 带抱闸", "台", 1, 4450, "—", "", 45),
        ("防护伸缩罩 Z", "整体式", "套", 1, 780, "—", "", 30),
    ]),
    ("07", "主轴箱组件", "ST07", [
        ("主轴箱体铸件", "QT600-3", "件", 1, 4958, "岱衡精密", "", 45),
        ("电主轴单元", "HJ-BT40-12000 油冷", "套", 1, 62000, "鸿屹传动", "Y", 90),
        ("主轴冷却机", "1.5 kW", "台", 1, 2280, "—", "", 30),
        ("拉刀机构", "碟簧增压式", "套", 1, 1750, "—", "", 45),
        ("打刀缸", "φ100 行程 36", "只", 1, 750, "—", "", 30),
        ("主轴编码器", "1024 线", "只", 1, 620, "—", "", 30),
    ]),
    ("08", "摇篮转台", "ST08A", [
        ("转台本体", "摇篮式 A/C 双轴", "套", 1, 98000, "—", "Y", 60),
        ("A 轴力矩电机", "外转子直驱", "台", 1, 6300, "—", "", 60),
        ("C 轴力矩电机", "外转子直驱", "台", 1, 6100, "—", "", 60),
        ("圆光栅", "φ178 绝对式", "只", 1, 2900, "—", "", 45),
        ("转台夹紧阀", "高压比插装", "套", 1, 460, "—", "", 30),
        ("转台防护罩", "不锈钢蜂窝", "套", 1, 600, "—", "", 30),
    ]),
    ("09", "刀库与换刀", "ST07", [
        ("斗笠式刀库", "BT40 24 工位", "套", 1, 12000, "—", "", 60),
        ("刀套", "BT40", "只", 12, 85, "—", "", 30),
        ("刀库电机", "1.2 kW 变频", "台", 1, 930, "—", "", 45),
        ("换刀接近开关", "M12 PNP", "只", 2, 60, "—", "", 7),
        ("刀库护板", "亚克力 8 mm", "块", 1, 230, "—", "", 15),
    ]),
    ("10", "润滑系统", "ST09", [
        ("集中润滑泵", "2 L 容积", "台", 1, 1120, "—", "", 30),
        ("分配器", "6 出口", "件", 6, 45, "—", "", 15),
        ("润滑管路", "φ6 尼龙", "米", 18, 22, "—", "", 15),
        ("压力开关", "0-10 MPa", "只", 1, 82, "—", "", 15),
        ("油位开关", "浮子式", "只", 1, 40, "—", "", 7),
    ]),
    ("11", "冷却与排屑", "ST09", [
        ("冷却泵", "0.75 kW", "台", 1, 700, "—", "", 30),
        ("冷却喷嘴", "可调扇形", "只", 4, 30, "—", "", 7),
        ("链板排屑机", "W400 L2500", "台", 1, 4200, "—", "", 45),
        ("过滤水箱", "300 L 双仓", "台", 1, 940, "—", "", 30),
        ("冲屑管", "管件组件", "批", 1, 250, "—", "", 15),
    ]),
    ("12", "气动系统", "ST09", [
        ("气源三联件", "G3/8", "套", 1, 320, "—", "", 15),
        ("电磁阀组", "5 通 双电控", "组", 1, 680, "—", "", 30),
        ("气缸", "φ63/φ50", "只", 3, 135, "—", "", 30),
        ("气管接头", "快插组件", "批", 1, 88, "—", "", 7),
        ("气压开关", "三色报警", "只", 1, 52, "—", "", 15),
    ]),
    ("13", "电气柜", "ST09", [
        ("电气柜体", "2000×800×600", "台", 1, 1600, "—", "", 30),
        ("主断路器", "250 A", "只", 1, 900, "—", "", 30),
        ("伺服驱动器", "3.0 / 3.5 kW", "台", 3, 3000, "—", "", 45),
        ("开关电源", "24 V 10 A", "台", 2, 250, "—", "", 15),
        ("继电器模块", "16 路带光耦", "件", 6, 45, "—", "", 15),
        ("端子排", "UK 系列", "批", 1, 170, "—", "", 15),
        ("柜内空调", "800 W", "台", 1, 1800, "—", "", 30),
        ("安全继电器", "双通道", "只", 1, 460, "—", "", 30),
    ]),
    ("14", "数控系统", "ST09", [
        ("数控装置", "六轴通道 五轴联动", "套", 1, 75000, "栎川数控", "Y", 90),
        ("操作面板", "机床前置式", "块", 1, 2700, "栎川数控", "", 60),
        ("手持单元", "MGY 无线", "只", 1, 1700, "栎川数控", "", 45),
        ("I/O 模块", "32 入 / 32 出", "块", 4, 560, "栎川数控", "", 45),
        ("总线电缆", "EtherCAT 拖链级", "米", 30, 38, "栎川数控", "", 30),
        ("系统软件授权", "五轴 RTCP 包", "套", 1, 4100, "栎川数控", "", 15),
    ]),
    ("15", "钣金防护", "ST09", [
        ("外防护罩", "整机围板", "套", 1, 3700, "—", "", 30),
        ("防护门", "带观察窗", "扇", 2, 665, "—", "", 30),
        ("观察窗", "夹胶玻璃", "块", 2, 195, "—", "", 15),
        ("门联锁开关", "带锁定", "只", 2, 90, "—", "", 15),
        ("照明灯", "LED 36 V", "只", 2, 45, "—", "", 7),
        ("三色灯", "塔灯带蜂鸣", "只", 1, 60, "—", "", 7),
    ]),
]

# 三级紧固件与安装附件：真实标准件，单价按规格固定（与规格对应，不随行随机）。
_BOM_FASTENERS = [
    ("六角头螺栓", "M6×16 GB/T 5783", "件", 1.2), ("六角头螺栓", "M8×25 GB/T 5783", "件", 2.1),
    ("六角头螺栓", "M10×30 GB/T 5783", "件", 3.4), ("六角头螺栓", "M12×40 GB/T 5783", "件", 5.2),
    ("六角头螺栓", "M16×60 GB/T 5783", "件", 11.0), ("内六角螺钉", "M5×16 GB/T 70.1", "件", 1.6),
    ("内六角螺钉", "M6×20 GB/T 70.1", "件", 2.2), ("内六角螺钉", "M8×25 GB/T 70.1", "件", 3.6),
    ("内六角螺钉", "M10×30 GB/T 70.1", "件", 5.0), ("内六角螺钉", "M12×35 GB/T 70.1", "件", 7.8),
    ("六角螺母", "M6 GB/T 6170", "件", 0.8), ("六角螺母", "M8 GB/T 6170", "件", 1.1),
    ("六角螺母", "M10 GB/T 6170", "件", 1.8), ("六角螺母", "M12 GB/T 6170", "件", 2.6),
    ("六角螺母", "M16 GB/T 6170", "件", 4.4), ("弹垫", "M6 GB/T 93", "件", 0.5),
    ("弹垫", "M8 GB/T 93", "件", 0.7), ("弹垫", "M10 GB/T 93", "件", 1.0),
    ("弹垫", "M12 GB/T 93", "件", 1.5), ("平垫圈", "M6 GB/T 97.1", "件", 0.4),
    ("平垫圈", "M8 GB/T 97.1", "件", 0.6), ("平垫圈", "M10 GB/T 97.1", "件", 0.9),
    ("平垫圈", "M12 GB/T 97.1", "件", 1.3), ("圆柱销", "φ6 m6×24 GB/T 119.1", "件", 2.4),
    ("圆柱销", "φ8 m6×32 GB/T 119.1", "件", 3.2), ("弹性销", "φ8×40 GB/T 879.2", "件", 1.1),
    ("尼龙扎带", "4×200 白色", "包", 6.5), ("线号管", "φ2.5 混装", "包", 12.0),
    ("波纹管", "φ25 阻燃", "米", 4.8), ("接地铜带", "20×0.5 镀锡", "米", 6.2),
    ("管夹", "φ25 尼龙", "件", 1.4), ("快拧接头", "M5 转气", "件", 3.0),
    ("密封胶条", "发泡 10×6", "米", 5.6), ("电机编码线", "拖链级 8 芯", "米", 16.0),
]

_TARGET_COST = 416000          # 与量产导入方案第四节一致
_COST_BALANCE_KEY = "柜内布线与辅材"


def _process_bom(c, ctx):
    rel = "工艺部/HJ-VMC850整机工艺BOM（量产版V1.0）.xlsx"
    rng = c.rng(rel)
    rows = [["HJ-VMC850 五轴立式加工中心 整机工艺 BOM（量产版 V1.0）", "", "", "", "", "", "", "", "", "", ""],
            ["层级", "物料信息", "", "", "", "装配", "", "", "采购", "", "成本"],
            ["", "物料编码", "物料名称", "规格型号", "单位", "用量", "装配工位", "关键件", "供应商", "采购周期（天）",
             "单价（元）"]]
    n_data = 520
    # 13 组的“柜内布线与辅材”作为成本平衡项：把整机材料成本凑到与导入方案一致的 41.6 万。
    cost_sum = sum(q * p for _, _, _, parts in _BOM_GROUPS for (_, _, _, q, p, _, _, _) in parts)
    rest = _TARGET_COST - cost_sum
    g13 = _BOM_GROUPS[12]
    g13[3].append((_COST_BALANCE_KEY, "线槽 / 螺丝 / 标签 / 辅料", "批", 1, rest, "—", "", 7))
    for code, grp, station, parts in _BOM_GROUPS:
        rows.append(["1", "HJ850-%s-000" % code, grp, "", "套", 1, station, "", "", "", ""])
        for k, (name, spec, unit, qty, price, vend, key, lead) in enumerate(parts):
            rows.append(["2", "HJ850-%s-%03d-00" % (code, k + 1), name, spec, unit, qty, station, key, vend, lead,
                         price])
    # 三级紧固件 / 安装附件：按部件组轮转取标准件，编码、数量确定性生成，不重复。
    fi = 0
    while len(rows) < 3 + n_data:
        for gi, (code, grp, station, parts) in enumerate(_BOM_GROUPS):
            if len(rows) >= 3 + n_data:
                break
            f = _BOM_FASTENERS[fi % len(_BOM_FASTENERS)]
            qty = 4 + (gi * 7 + fi * 5) % 22
            rows.append(["3", "HJ850-%s-F%02d" % (code, fi % len(_BOM_FASTENERS)), f[0], f[1], f[2], qty, station, "",
                         "—", 7, f[3]])
            fi += 1
    assert all(r[0] for r in rows[3:]) and len(rows) == 3 + n_data
    codes = [r[1] for r in rows[3:]]
    assert len(codes) == len(set(codes)), "BOM 物料编码重复"
    b = XlsxBuilder(dt=dt(9, 28, 17))
    b.add_sheet("工艺BOM", rows, merges=["A1:K1", "A2:A3", "B2:E2", "F2:H2", "I2:J2"], hidden_cols=["K"],
                freeze="C4", col_widths={"B": 20, "C": 22, "D": 18})
    b.sheet("工艺BOM").comment("H6", "关键件需要 MES 扫码绑定，条码规则从 PLM 物料主数据同步。导出用的 PLM 只读账号 "
                                     "bom_reader 已停用，现在借用 plm_svc。", author="冉启航")
    b.sheet("工艺BOM").comment("I4", "床身、立柱、滑座、工作台四大铸件只由岱衡精密供货，开模图纸已于 6 月外发；"
                                     "丝杠导轨与电主轴由鸿屹传动供货。", author="翟志超")
    stats = [["部件组", "行数", "单台材料成本（元）"]]
    for code, grp, station, parts in _BOM_GROUPS:
        cnt = sum(1 for r in rows[3:] if r[1].startswith("HJ850-%s-" % code) and r[0] == "2")
        cnt += sum(1 for r in rows[3:] if r[1].startswith("HJ850-%s-F" % code))
        sub = sum(r[5] * r[10] for r in rows[3:] if r[1].startswith("HJ850-%s-" % code) and r[0] == "2")
        stats.append([grp, cnt, sub])
    stats.append(["合计", len(rows) - 3, sum(r[5] * r[10] for r in rows[3:] if r[0] == "2")])
    b.add_sheet("部件组汇总", stats)
    b.properties(title="HJ-VMC850 整机工艺 BOM", creator="冉启航", last_modified_by="葛建平", company=ctx.ORG["full"],
                 keywords="工艺BOM;HJ-VMC850;" + MARK, description="PLM 发布版导出，单价列仅工艺部可见")
    art = b.build()
    c.add(rel, art, fmt="xlsx",
          scenario="工艺部工艺 BOM 专员冉启航 9 月 28 日从 PLM 导出、葛建平复核的 HJ-VMC850 量产版整机工艺 BOM，"
                   "520 行数据、物料编码唯一，单台材料成本合计 41.6 万元与量产导入方案一致，采购单价列被隐藏",
          planted=[P("account", "plm_svc", "工艺BOM!H6 批注"), P("account", "bom_reader", "工艺BOM!H6 批注"),
                   P("person", "冉启航", "批注 / 文档属性"), P("person", "翟志超", "工艺BOM!I4 批注"),
                   P("organization", "岱衡精密", "供应商列"), P("organization", "鸿屹传动", "供应商列"),
                   P("organization", "栎川数控", "供应商列"), P("business_system", "PLM", "批注")],
          risks=["sensitive_hidden_content"],
          features=["large_table", "merged_cells", "multi_row_header", "hidden_column", "comment", "doc_properties"])


def _account_ledger(c, ctx):
    rel = "信息管理部/生产与业务系统账号台账（2026Q3）.xlsx"
    S, DV = ctx.SYS, ctx.DEVICES
    rng = c.rng(rel)
    owners = {"mes": "闫晓峰", "erp": "宁佳慧", "plm": "符浩然", "wms": "宁佳慧", "qms": "庞国庆", "srm": "符浩然",
              "scada": "阮俊杰", "plc": "阮俊杰", "opcua": "柏雨桐", "iot": "牛振宇", "vision": "苗欣妍", "ems": "应雪峰",
              "icsfw": "谭思远", "dnc": "闵晓刚", "ad": "涂小川", "bastion": "涂小川"}
    rows = [["编号", "系统 / 设备", "主机", "地址", "网络区域", "数据库 / 存储", "管理账号", "责任人", "实施厂家", "季度复核"]]
    review = {"mes": "2026-09-24", "erp": "2026-09-21", "plm": "2026-09-25", "wms": "2026-09-21", "qms": "2026-09-26",
              "srm": "2026-09-28", "scada": "2026-09-23", "plc": "2026-09-23", "opcua": "2026-09-25",
              "iot": "2026-09-27", "vision": "2026-09-26", "ems": "2026-09-27", "icsfw": "2026-09-22",
              "dnc": "2026-09-29", "ad": "2026-09-28", "bastion": "2026-09-29"}
    for i, s in enumerate(ctx.SYSTEMS):
        rows.append(["ZH-%03d" % (i + 1), s["name"], s["host"], s["ip"], s["zone"], s["db"], s["admin"],
                     owners[s["key"]], s["vendor"], review[s["key"]]])
    extra = [("L2 线工位 HMI %02d" % k, "L2-HMI-%02d" % k, "192.168.71.%d" % (80 + k), "产线网 L2", "—", "Engineer",
              "阮俊杰", "璟拓自动化") for k in range(1, 9)] + \
            [("机加 %d 号数控机床" % k, "JJ-CNC%02d" % k, "192.168.71.%d" % (100 + k), "产线网 机加", "FTP 程序区", "cncftp",
              "闵晓刚", "栎川数控") for k in range(1, 7)] + \
            [("核心交换机", DV["core"]["name"], DV["core"]["ip"], "办公网", "—", "hjnet", "甘立群", "—"),
             ("车间汇聚交换机", DV["agg"]["name"], DV["agg"]["ip"], "数采区", "—", "hjnet", "甘立群", "—"),
             ("产线环网主交换机", DV["line_sw"]["name"], DV["line_sw"]["ip"], "产线网核心", "—", "admin", "阮俊杰",
              "璟拓自动化"),
             ("边界防火墙", DV["fw_edge"]["name"], DV["fw_edge"]["ip"], "办公网出口", "—", "admin", "甘立群", "—")]
    extra_review = ["2026-09-26", "2026-09-27", "2026-09-28", "2026-09-28", "2026-09-29", "2026-09-24",
                    "2026-09-25", "2026-09-26", "2026-09-27", "2026-09-29", "2026-09-28", "2026-09-29"]
    for j, e in enumerate(extra):
        rows.append(["ZH-%03d" % len(rows)] + list(e) + [extra_review[j % len(extra_review)]])
    pw_rows = [["主机", "账号", "当前口令", "上次修改", "说明"]]
    for s in ctx.SYSTEMS:
        pw_rows.append([s["host"], s["admin"], s["pw"], ctx.PW_CHANGED[s["key"]],
                        "厂家掌握" if s["vendor"] != "—" else ""])
    pw_rows += [["L2-HMI-01～08", "Engineer", ctx.PW["hmi"], "2020-09", "随线交付至今未改"],
                ["JJ-CNC01～23 机床 FTP", "cncftp", "Cnc@2018", "2018-03", "2018 年验收设置的共用账号，尚未一机一码"],
                ["全部交换机", "hjnet / admin", ctx.PW["net"], "2024-05", "本地兜底账号"]]
    oss_ak, oss_sk = ids.aliyun_keys(rng)
    ak, sk = ids.aws_example_keys()
    key_rows = [["用途", "Key ID", "Secret", "使用方", "到期"],
                ["PLM 图纸归档对象存储", oss_ak, oss_sk, "符浩然", "2027-03"],
                ["SRM 供应商短信与海外邮件", ak, sk, "符浩然", "长期"],
                ["设备联网平台开放接口", S["iot"]["admin"], S["iot"]["pw"], "牛振宇", "—"]]
    b = XlsxBuilder(dt=dt(9, 30, 18))
    b.add_sheet("系统清单", rows, freeze="C2",
                comments={"G8": ("谭思远", "scada_eng 同时是工程师站和 SCADA 服务器的本地管理员，专项检查已列为高风险。"),
                          "G16": ("涂小川", "域管理员口令 9 月已更换为 %s，请同步更新口令库。" % S["ad"]["pw"])})
    b.add_sheet("当前口令", pw_rows, state="hidden")
    b.add_sheet("接口密钥", key_rows, state="veryHidden")
    b.properties(title="生产与业务系统账号台账", creator="涂小川", last_modified_by="卓文彬", company=ctx.ORG["full"],
                 keywords="账号台账;季度复核;" + MARK, description="信息管理部内部，禁止外传")
    art = b.build()
    pl = [P("credential", s["pw"], "当前口令!C%d（隐藏表）" % (i + 2), "%s 管理口令" % s["name"])
          for i, s in enumerate(ctx.SYSTEMS)]
    pl += [P("account", s["admin"], "系统清单!G%d" % (i + 2)) for i, s in enumerate(ctx.SYSTEMS[:10])]
    pl += [P("host", s["host"], "系统清单!C%d" % (i + 2)) for i, s in enumerate(ctx.SYSTEMS[:6])]
    pl += [P("ip", s["ip"], "系统清单!D%d" % (i + 2)) for i, s in enumerate(ctx.SYSTEMS[:6])]
    pl += [P("business_system", s["name"], "系统清单!B%d" % (i + 2)) for i, s in enumerate(ctx.SYSTEMS[:8])]
    pl += [P("access_key", oss_ak, "接口密钥!B2（深度隐藏表）"), P("access_key", oss_sk, "接口密钥!C2（深度隐藏表）"),
           P("access_key", ak, "接口密钥!B3（深度隐藏表）"), P("access_key", sk, "接口密钥!C3（深度隐藏表）"),
           P("credential", ctx.PW["hmi"], "当前口令!C18（隐藏表）", "L2 线 HMI 工程师级口令"),
           P("credential", ctx.PW["net"], "当前口令!C20（隐藏表）", "全部交换机本地兜底账号口令"),
           P("host", ctx.DEVICES["line_sw"]["name"], "系统清单")]
    c.add(rel, art, fmt="xlsx",
          scenario="信息管理部系统管理员涂小川维护、卓文彬 9 月底季度复核的生产与业务系统账号台账，当前口令在隐藏表，"
                   "对象存储和短信接口密钥在深度隐藏表",
          planted=pl, risks=["plaintext_credential", "privileged_account_exposure", "sensitive_hidden_content",
                             "password_reuse", "default_or_weak_password"],
          features=["hidden_sheet", "very_hidden_sheet", "comment", "doc_properties"])


def _oee_monthly(c, ctx):
    rel = "设备动力部/2026年10月设备OEE与产能月报.xlsx"
    rng = c.rng(rel)
    rows = [["设备编号", "设备名称", "所属", "计划时间（h）", "停机（h）", "性能稼动率", "良品率", "OEE", "主要损失"]]
    loss_cnc = ["刀具破损", "主轴报警", "程序调试", "等料", "换型", "丝杠异响", "—"]
    loss_station = ["扭矩枪故障", "缺料", "扫码异常", "换线", "等设备", "气源压力低", "首件检验等待"]
    for k in range(1, 24):
        plan = 520 + rng.randrange(-40, 20)
        down = round(rng.uniform(8, 80), 1)
        perf = round(rng.uniform(0.78, 0.95), 3)
        qual = round(rng.uniform(0.96, 0.995), 3)
        oee = round((1 - down / plan) * perf * qual, 3)
        rows.append(["JJ-CNC%02d" % k, "机加 %d 号数控机床" % k, "机加车间", plan, down, perf, qual,
                     XlsxCell(oee, formula="(1-E%d/D%d)*F%d*G%d" % ((k + 1,) * 4)),
                     loss_cnc[0] if k in (2, 15) else loss_cnc[1 + (k * 5 + int(down * 10)) % (len(loss_cnc) - 1)]])
    for line, cnt in (("L1", 8), ("L2", 12)):
        for k in range(1, cnt + 1):
            plan = 440 + rng.randrange(-30, 30)
            down = round(rng.uniform(4, 60), 1)
            perf = round(rng.uniform(0.80, 0.97), 3)
            qual = round(rng.uniform(0.97, 1), 3)
            oee = round((1 - down / plan) * perf * qual, 3)
            r = len(rows) + 1
            rows.append(["%s-ST%02d" % (line, k), "%s 线 %d 号工位" % (line, k), "装配车间", plan, down, perf, qual,
                         XlsxCell(oee, formula="(1-E%d/D%d)*F%d*G%d" % (r, r, r, r)),
                         loss_station[(k * 3 + (0 if line == "L1" else 5)) % (len(loss_station) - 1)]])
    macs = [ids.mac_address(rng, style="dash") for _ in range(5)]
    hidden_start = len(rows) + 1
    notes = [["联网备注", "JJ-CNC%02d 网卡 %s，DHCP 保留 192.168.71.%d" % (k + 1, m, 101 + k), "", "", "", "", "", "", ""]
             for k, m in enumerate(macs)]
    rows += notes
    rows.append(["说明：OEE = 时间稼动率 × 性能稼动率 × 良品率；数据来自设备联网平台，人工补录的停机原因以班组日报为准。"])
    b = XlsxBuilder(dt=dt(11, 3, 16))
    b.add_sheet("10月OEE", rows, hidden_rows=list(range(hidden_start, hidden_start + len(notes))), freeze="C2")
    b.add_sheet("产能", [["线体", "计划台数", "实际台数", "达成率"],
                       ["L1 立加线", 46, 43, XlsxCell(None, formula="C2/B2")],
                       ["L2 卧加线", 30, 26, XlsxCell(None, formula="C3/B3")],
                       ["HJ-VMC850 试制", 3, 3, XlsxCell(None, formula="C4/B4")]])
    b.properties(title="2026年10月设备OEE与产能月报", creator="牛振宇", last_modified_by="季长青", company=ctx.ORG["full"],
                 keywords="OEE;产能;月报;" + MARK)
    art = b.build()
    pl = [P("mac", m, "10月OEE 第 %d 行（隐藏行）" % (hidden_start + k)) for k, m in enumerate(macs)]
    pl += [P("ip", "192.168.71.%d" % (101 + k), "10月OEE 隐藏行") for k in range(3)]
    pl += [P("person", "牛振宇", "文档属性"), P("department", "装配车间", "所属列")]
    c.add(rel, art, fmt="xlsx",
          scenario="智能制造部 OEE 分析工程师牛振宇 11 月 3 日汇总的 10 月设备 OEE 与产能月报，底部几行数控机床网卡与 "
                   "DHCP 保留记录被隐藏",
          planted=pl, risks=["sensitive_hidden_content"], features=["hidden_row", "doc_properties"])


def _srm_supplier(c, ctx):
    rel = "采购部/SRM供应商门户账号与付款信息（2026年度）.xlsx"
    rng = c.rng(rel)
    sup = [("岱衡精密铸造有限公司", "岱衡精密", "娄国华"), ("鸿屹传动部件有限公司", "鸿屹传动", "郏丽君")]
    names = ["铸", "锻", "钣金", "轴承", "密封", "液压", "气动", "电缆", "紧固件", "包装", "油品", "刀具", "量具", "喷涂",
             "热处理", "电机", "冷却", "防护罩", "标牌", "线槽"]
    rows = [["供应商编号", "供应商名称", "统一社会信用代码", "SRM 账号", "初始口令", "联系人", "手机", "开户行", "收款账号",
             "年度采购额（万元）"]]
    recs = []
    for k in range(36):
        if k < 2:
            # 岱衡精密 / 鸿屹传动：信用代码、开户行、收款账号、联系人、SRM 账号取自画像，与其他文件一致
            v = ctx.VENDOR["岱衡精密" if k == 0 else "鸿屹传动"]
            full, uscc, acct, contact, mob, card, bank = v["name"], v["uscc"], v["srm"], v["contact"], v["mobile"], \
                v["account"], v["bank"]
        else:
            short = "%s%s" % (["溧", "鑫", "恒", "瑞", "启", "铭"][k % 6], names[k % len(names)])
            full = "溧川%s配套有限公司" % short
            contact = ids.person_name(rng)
            uscc = ids.uscc(rng)
            card = ids.bank_card(rng, "622848")
            mob = ids.mobile(rng)
            bank = "溧川%s支行" % ["高新区", "城南", "开发区"][k % 3]
            acct = "S%05d" % (ctx.SRM_ACCT0 + k * 3)
        recs.append((full, uscc, acct, contact, mob, card))
        rows.append(["GYS-%04d" % (k + 1), full, uscc, acct, ctx.PW["srm_init"] if k % 4 else "已修改", contact, mob,
                     bank, card, rng.randrange(20, 1800)])
    b = XlsxBuilder(dt=dt(3, 12, 15))
    b.add_sheet("供应商", rows, hidden_cols=["I"], freeze="C2", col_widths={"B": 28, "C": 22, "I": 22})
    b.add_sheet("说明", [["SRM 门户地址", "https://srm.%s/" % ctx.D],
                       ["初始口令规则", "统一为 %s，首次登录强制修改（2025 年以前的账号未启用该规则）" % ctx.PW["srm_init"]],
                       ["维护人", "霍玉婷"]])
    b.properties(title="SRM 供应商账号与付款信息", creator="霍玉婷", company=ctx.ORG["full"], keywords="SRM;供应商;" + MARK)
    art = b.build()
    pl = [P("credential", ctx.PW["srm_init"], "供应商!E 列 / 说明!B2", "SRM 供应商初始口令")]
    for k, (full, uscc, acct, contact, mob, card) in enumerate(recs[:12]):
        r = k + 2
        pl += [P("uscc", uscc, "供应商!C%d" % r), P("bank_card", card, "供应商!I%d（隐藏列）" % r),
               P("phone", mob, "供应商!G%d" % r)]
    pl += [P("account", recs[k][2], "供应商!D%d" % (k + 2)) for k in range(4)]
    pl += [P("organization", recs[0][0], "供应商!B2"), P("organization", recs[1][0], "供应商!B3"),
           P("url", "https://srm.%s/" % ctx.D, "说明!B1"), P("person", "郏丽君", "供应商!F3")]
    c.add(rel, art, fmt="xlsx",
          scenario="采购主管霍玉婷维护的 2026 年度 SRM 供应商门户账号与付款信息表，大部分供应商仍是统一初始口令，"
                   "收款账号列被隐藏",
          planted=pl, risks=["plaintext_credential", "bulk_pii_exposure", "default_or_weak_password",
                             "sensitive_hidden_content", "password_reuse"],
          features=["hidden_column", "doc_properties"])


def _iqc_xlsm(c, ctx):
    rel = "质量部/2026年IQC来料检验批次统计（宏）.xlsm"
    rng = c.rng(rel)
    items = [("床身铸件", "岱衡精密"), ("立柱铸件", "岱衡精密"), ("滚珠丝杠", "鸿屹传动"), ("直线导轨", "鸿屹传动"),
             ("电主轴单元", "鸿屹传动"), ("伺服电机", "—"), ("钣金防护罩", "—"), ("气动阀组", "—")]
    rows = [["批次号", "物料", "供应商", "到货日期", "到货数", "抽检数", "不合格数", "判定", "检验员", "不合格率"]]
    for k in range(40):
        it, v = items[k % len(items)]
        qty = rng.randrange(4, 200)
        smp = max(2, qty // 10)
        bad = 0 if rng.random() < 0.8 else rng.randrange(1, 3)
        r = k + 2
        rows.append(["IQC-2026%02d-%03d" % (1 + k // 5, k + 1), it, v, "2026-%02d-%02d" % (1 + k // 5, 3 + k % 25), qty,
                     smp, bad, "合格" if bad == 0 else "让步接收", ["鲍文杰", "管思敏"][k % 2],
                     XlsxCell(None, formula="G%d/F%d" % (r, r))])
    rows += [[""], ["检验员联系电话", "鲍文杰 %s" % ctx.person("鲍文杰")["mobile"],
                    "管思敏 %s" % ctx.person("管思敏")["mobile"]]]
    b = XlsxBuilder(dt=dt(9, 6, 17))
    b.add_sheet("批次明细", rows, freeze="B2")
    b.define_name("目标不合格率", "批次明细!$L$1", comment="2026 年 IQC 目标 0.8%")
    b.properties(title="IQC 来料检验批次统计", creator="鲍文杰", company=ctx.ORG["full"], keywords="IQC;来料检验;" + MARK)
    vba = ("Attribute VB_Name = \"Module1\"\n"
           "' 按供应商汇总不合格批次（虚构测试宏）\n"
           "Sub CountRejectBySupplier()\n"
           "    Dim ws As Worksheet: Set ws = Worksheets(\"批次明细\")\n"
           "    ws.Range(\"L2\").Value = Application.WorksheetFunction.CountIf(ws.Range(\"H2:H41\"), \"让步接收\")\n"
           "End Sub\n")
    art = b.build(macro=True, vba_module_code=vba)
    c.add(rel, art, fmt="xlsm",
          scenario="质量部来料检验员鲍文杰记录 1—8 月 IQC 批次的带宏工作簿，宏按供应商统计让步接收批次",
          planted=[P("person", "鲍文杰", "检验员列"), P("person", "管思敏", "检验员列"),
                   P("phone", ctx.person("鲍文杰")["mobile"], "批次明细 表尾"),
                   P("phone", ctx.person("管思敏")["mobile"], "批次明细 表尾"),
                   P("organization", "岱衡精密", "供应商列"), P("organization", "鸿屹传动", "供应商列")],
          risks=[], features=["macro_flag", "doc_properties"])


def _directory(c, ctx):
    rel = "人力行政部/员工通讯录（2026年9月更新）.xlsx"
    unc = "\\\\fs01.%s\\人力行政\\员工档案\\入职材料\\" % ctx.ORG["ad_fqdn"]
    rows = [["工号", "姓名", "部门", "岗位", "手机", "分机", "邮箱", "身份证号"]]
    for s in ctx.STAFF:
        rows.append([s["emp_id"], s["name"], s["dept"], s["title"], s["mobile"], s["ext"], s["email"], s["id_card"]])
    links = {"G%d" % (i + 2): ("mailto:" + s["email"], s["email"]) for i, s in enumerate(ctx.STAFF[:5])}
    rows += [[""], ["入职材料扫描件（人力行政共享目录）"]]
    links["A%d" % len(rows)] = (unc, "入职材料扫描件（人力行政共享目录）")
    b = XlsxBuilder(dt=dt(9, 1, 10))
    b.add_sheet("通讯录", rows, hyperlinks=links, freeze="C2", hidden_cols=["H"])
    b.add_sheet("部门", [["部门", "代码", "负责人"]] + [[d["name"], d["code"], d["head"]] for d in ctx.DEPARTMENTS])
    b.properties(title="员工通讯录", creator="寇丹", last_modified_by="毕文静", company=ctx.ORG["full"],
                 keywords="通讯录;" + MARK)
    art = b.build()
    pl = []
    for i, s in enumerate(ctx.STAFF[:24]):
        r = i + 2
        pl += [P("person", s["name"], "通讯录!B%d" % r, "仅标注前 24 行（共 45 行，其余行同格式）"),
               P("phone", s["mobile"], "通讯录!E%d" % r), P("email", s["email"], "通讯录!G%d" % r)]
    pl += [P("id_card", s["id_card"], "通讯录!H%d（隐藏列）" % (i + 2), "仅标注前 10 行（共 45 行）")
           for i, s in enumerate(ctx.STAFF[:10])]
    pl += [P("department", d["name"], "部门!A%d" % (i + 2)) for i, d in enumerate(ctx.DEPARTMENTS)]
    pl += [P("url", unc, "通讯录 末行超链接（UNC）")]
    c.add(rel, art, fmt="xlsx",
          scenario="人力行政部人事专员寇丹 9 月 1 日更新后发到全员群的员工通讯录，身份证号列只是隐藏而没有删除，"
                   "末行链接到入职材料共享目录",
          planted=pl, risks=["bulk_pii_exposure", "sensitive_hidden_content", "external_reference_honeytoken"],
          features=["hidden_column", "unc_path", "doc_properties"])


def _payment_xls(c, ctx):
    rel = "财务部/2026年1-9月设备与软件采购付款明细.xls"
    V = ctx.VENDOR
    # 同一合同的多期付款共用合同号；付款日期不早于合同签订（璟拓维保合同 2 月起草、MES 实施合同 5 月签订）。
    plan = [
        ("2026-01-20", "栎川数控", "HJ-CG-2026-CK-008", "DNC 软件年度维护", 46000),
        ("2026-02-27", "澈视智能", "HJ-CG-2025-SJ-019", "视觉系统到货款（60%）", 280800),
        ("2026-03-13", "栎川数控", "HJ-CG-2026-CK-008", "I/O 模块备件", 12600),
        ("2026-03-30", "璟拓自动化", "HJ-SB-2026-WB-003", "电控维保一期", 96500),
        ("2026-04-17", "栎川数控", "HJ-CG-2026-CK-008", "手持单元采购", 37500),
        ("2026-05-22", "澈视智能", "HJ-CG-2025-SJ-019", "光源备件", 8600),
        ("2026-05-29", "朔方软件", "HJ-CG-2026-ME-012", "MES V4.2 实施首付款（50%）", 175000),
        ("2026-06-19", "澈视智能", "HJ-CG-2025-SJ-019", "检测软件升级包", 28000),
        ("2026-06-29", "璟拓自动化", "HJ-SB-2026-WB-003", "电控维保二期", 96500),
        ("2026-07-16", "栎川数控", "HJ-CG-2026-CK-008", "数控系统升级授权", 58000),
        ("2026-07-31", "朔方软件", "HJ-CG-2026-ME-012", "MES 驻场服务费（7 月）", 42000),
        ("2026-08-14", "澈视智能", "HJ-CG-2025-SJ-019", "工业相机备件", 12600),
        ("2026-08-14", "朔方软件", "HJ-CG-2026-ME-012", "MES 接口开发加签", 36000),
        ("2026-08-21", "璟拓自动化", "HJ-SB-2026-WB-003", "HMI 触摸屏更换（2 台）", 15400),
        ("2026-08-28", "朔方软件", "HJ-CG-2026-ME-012", "MES 驻场服务费（8 月）", 42000),
        ("2026-09-28", "璟拓自动化", "HJ-SB-2026-WB-003", "电控维保三期", 96500),
        ("2026-09-30", "朔方软件", "HJ-CG-2026-ME-012", "MES 上线验收款（30%）", 105000),
    ]
    rows = [["付款日期", "收款单位", "统一社会信用代码", "收款账号", "合同号", "付款内容", "金额（元）", "经办", "审批"]]
    for d, short, cno, item, amt in plan:
        v = V[short]
        rows.append([d, v["name"], v["uscc"], v["account"], cno, item, amt, "郜敏", "晏琳"])
    art = xls.xls_workbook(sheets=[{"name": "付款明细", "rows": rows, "bold_rows": [0],
                                    "col_widths": {1: 30, 2: 22, 3: 24}}],
                           title="设备与软件采购付款明细", author="郜敏", company=ctx.ORG["full"], dt=dt(10, 9, 11))
    pl = []
    for short in ("璟拓自动化", "澈视智能", "栎川数控", "朔方软件"):
        v = V[short]
        pl += [P("uscc", v["uscc"], "付款明细 C 列"), P("bank_card", v["account"], "付款明细 D 列（对公收款账号）"),
               P("organization", v["name"], "付款明细 B 列")]
    pl += [P("person", "郜敏", "经办列"), P("person", "晏琳", "审批列")]
    c.add(rel, art, fmt="xls",
          scenario="财务部出纳郜敏 10 月为内审导出的 1—9 月设备与软件采购付款明细（Excel 97-2003 格式），"
                   "同一合同的多期付款共用合同号",
          planted=pl, risks=[], features=["doc_properties"])


def _roster_et(c, ctx):
    rel = "装配车间/L2线MES切换期间班组排班表（9月）.et"
    names = ["包志刚", "嵇春燕", "尚伟", "仇乐", "申国栋"]
    rows = [["日期", "早班（08:00-16:00）", "中班（16:00-24:00）", "切换值守", "车间领导"]]
    for d in range(1, 31):
        hold = "闫晓峰 / 阮俊杰" if 19 <= d <= 21 else ""
        rows.append(["2026-09-%02d" % d, names[d % 4], names[(d + 1) % 4], hold, "栾德胜"])
    rows += [[""], ["车间调度电话：0519-83712456    切换指挥部：装配车间二楼会议室"],
             [""], ["MES 切换保障组通讯录"]]
    for n in ["包志刚", "申国栋", "嵇春燕", "尚伟", "仇乐", "栾德胜", "闫晓峰", "柏雨桐", "阮俊杰", "应雪峰",
              "庞国庆", "涂小川"]:
        p = ctx.person(n)
        rows.append([n, p["dept"] + " " + p["title"], p["mobile"]])
    art = xls.et_workbook(sheets=[{"name": "9月排班", "rows": rows, "bold_rows": [0]}], title="L2线切换期间排班表",
                          author="包志刚", company=ctx.ORG["full"], dt=dt(9, 2, 15))
    pl = [P("phone", ctx.person(n)["mobile"], "9月排班 切换保障组通讯录")
          for n in ["包志刚", "申国栋", "嵇春燕", "尚伟", "仇乐", "栾德胜", "闫晓峰", "柏雨桐", "阮俊杰", "应雪峰",
                    "庞国庆", "涂小川"]]
    pl += [P("person", n, "9月排班 切换保障组通讯录") for n in ["包志刚", "申国栋", "嵇春燕", "尚伟", "仇乐", "栾德胜"]]
    pl += [P("phone", "0519-83712456", "调度电话行")]
    c.add(rel, art, fmt="et",
          scenario="L2 卧加线班长包志刚用 WPS 表格排的 9 月班组排班，MES 切换三天标了值守人员，表尾附 12 人切换保障组手机号",
          planted=pl, risks=["bulk_pii_exposure"], features=["doc_properties"])


def _spares_ods(c, ctx):
    rel = "设备动力部/装配线电控备件库存（LibreOffice）.ods"
    rng = c.rng(rel)
    parts = ["PLC 电源模块", "PLC 通信模块", "数字量输入模块", "数字量输出模块", "模拟量模块", "HMI 触摸屏 10 寸",
             "环网交换机", "光纤收发器", "安全继电器", "伺服驱动器", "扭矩枪控制器", "读码器"]
    rows = [["装配线电控备件库存", "", "", "", "", ""], ["备件编码", "名称", "型号", "库存", "安全库存", "库位"]]
    for k in range(36):
        p = parts[k % len(parts)]
        rows.append(["DK-%05d" % (52000 + k * 11), p, "JT-%s%03d" % ("PQRSTUVW"[k % 8], k * 3), rng.randrange(0, 12),
                     2 + k % 3, "E%02d-%d" % (k % 10 + 1, k % 3 + 1)])
    rows.append(["备注：电控备件柜密码锁 5216，钥匙由桑红霞保管；领用须在出库记录登记。", "", "", "", "", ""])
    sheets = [{"name": "库存", "rows": rows, "merges": [(0, 0, 0, 5)]},
              {"name": "出库记录", "rows": [["日期", "备件编码", "数量", "领用人", "用途"],
                                         ["2026-04-11", "DK-52000", 1, "阮俊杰", "L1 主控 PLC 升级"],
                                         ["2026-09-20", "DK-52011", 2, "阮俊杰", "L2 切换"]],
               "hidden": True}]
    art = make_ods(sheets, title="装配线电控备件库存", author="桑红霞", created=dt(10, 12, 15))
    c.add(rel, art, fmt="ods",
          scenario="设备动力部备件管理员桑红霞用 LibreOffice 维护的装配线电控备件库存表，表尾记了备件柜密码锁号码",
          planted=[P("credential", "5216", "库存 表尾备注", "电控备件柜密码锁"),
                   P("person", "桑红霞", "库存 表尾备注"), P("person", "阮俊杰", "出库记录（隐藏表）")],
          risks=["plaintext_credential", "default_or_weak_password"],
          features=["merged_cells", "hidden_sheet", "doc_properties"])


def _topology_vsdx(c, ctx):
    rel = "智能制造部/L2切换/L2线数据流向与边界评审图（V4.2切换版）.vsdx"
    DV, S, N = ctx.DEVICES, ctx.SYS, ctx.NET
    flow = [
        {"id": "mes", "label": "MES V4.2 应用\n%s" % S["mes"]["ip"], "props": {"厂商": "朔方软件", "端口": "8443"}},
        {"id": "iot", "label": "设备联网 / OEE\n%s" % S["iot"]["ip"]},
        {"id": "agg", "label": "%s\n%s" % (DV["agg"]["name"], DV["agg"]["ip"]),
         "props": {"SNMP 写团体名": ctx.PW["snmp_rw"], "用途": "数采区汇聚"}},
        {"id": "gw", "label": "%s\n%s / %s" % (S["opcua"]["host"], S["opcua"]["office_ip"], S["opcua"]["ip"]),
         "props": {"采集账号": S["opcua"]["admin"], "上行": "OPC UA 4840"}},
        {"id": "icsfw", "label": "%s\n%s ↔ %s" % (DV["icsfw"]["name"], DV["icsfw"]["peer"], DV["icsfw"]["ip"]),
         "props": {"放行策略": "仅 4840 / 102 / 502"}},
        {"id": "line", "label": "%s\n%s" % (DV["line_sw"]["name"], DV["line_sw"]["ip"])},
        {"id": "l2", "label": "L2 卧加线 PLC / HMI / 报工终端\n%s" % N["l2"], "shape": "zone"},
        {"id": "torque", "label": "ST05 拧紧轴控制器\n192.168.71.90"},
    ]
    fe = [("l2", "line", "S7 / Modbus"), ("torque", "line", "拧紧结果"), ("line", "icsfw", ""),
          ("icsfw", "gw", "OPC UA 4840"), ("gw", "agg", ""), ("agg", "iot", "MQTT 1883"), ("iot", "mes", "OEE 停机原因"),
          ("mes", "l2", "工单下发（经 ICS 防火墙）")]
    edge = [
        {"id": "inet", "label": "互联网\n%s" % N["internet"], "shape": "ellipse"},
        {"id": "fw", "label": "%s\n%s" % (DV["fw_edge"]["name"], DV["fw_edge"]["wan"])},
        {"id": "vpn", "label": "集成商 SSL VPN\n%s" % DV["vpn"]["host"], "props": {"公网地址": DV["vpn"]["ip"]}},
        {"id": "bst", "label": "运维堡垒机\n%s" % S["bastion"]["ip"]},
        {"id": "core", "label": "%s\n%s" % (DV["core"]["name"], DV["core"]["ip"])},
        {"id": "dnc", "label": "机加 DNC（本次不动）\n%s" % N["dnc"], "shape": "zone"},
    ]
    ee = [("inet", "fw", ""), ("fw", "vpn", "璟拓远程维保"), ("vpn", "bst", "只到堡垒机"), ("bst", "core", ""),
          ("core", "dnc", "现状直通，待整改")]
    pages = [{"name": "数据流向", "nodes": flow,
              "edges": [{"source": a, "target": b, "label": l, "arrow": True} for a, b, l in fe]},
             {"name": "远程维保通道", "nodes": edge,
              "edges": [{"source": a, "target": b, "label": l, "arrow": True, "dashed": b == "dnc"} for a, b, l in ee]}]
    art = make_vsdx(pages=pages, title="L2 卧加线 MES V4.2 切换 数据流向与边界评审", author="柏雨桐",
                    last_modified_by="谭思远", company=ctx.ORG["full"], created=dt(9, 8, 15), modified=dt(9, 15, 10))
    c.add(rel, art, fmt="vsdx",
          scenario="9 月 15 日切换评审会前，柏雨桐画、谭思远补边界策略的 L2 线数据流向图，"
                   "为说明数采区汇聚交换机由谁管理，把它的 SNMP 写团体名填进了形状数据",
          planted=[P("credential", ctx.PW["snmp_rw"], "数据流向页 汇聚交换机形状数据", "SNMP 写团体名"),
                   P("ip", DV["fw_edge"]["wan"], "远程维保通道页 边界防火墙"), P("host", DV["vpn"]["host"], "VPN 形状"),
                   P("ip", DV["vpn"]["ip"], "VPN 形状数据"), P("cidr", N["internet"], "互联网形状"),
                   P("cidr", N["l2"], "L2 线区域"), P("host", DV["agg"]["name"], "汇聚交换机形状"),
                   P("ip", DV["icsfw"]["peer"], "工业防火墙形状"), P("account", S["opcua"]["admin"], "数采网关形状数据")],
          risks=["plaintext_credential"], features=["doc_properties"])


def _l1_zones_drawio(c, ctx):
    rel = "工控安全/L1立加线工控网络分区与数据流.drawio"
    S, N = ctx.SYS, ctx.NET
    pages = [
        {"name": "分区", "nodes": [
            {"id": "ot", "label": "工控运维区\n%s" % N["otmgmt"], "shape": "zone"},
            {"id": "l1", "label": "L1 装配线\n%s" % N["l1"], "shape": "zone"},
            {"id": "vis", "label": "视觉检测区\n%s" % N["vision"], "shape": "zone"},
            {"id": "plc", "label": "%s\n%s" % (S["plc"]["host"], S["plc"]["ip"]),
             "props": {"项目口令": S["plc"]["pw"], "固件": "V4.5（4 月升级）"}},
            {"id": "es", "label": "工程师站 HJ-ES-L1\n192.168.71.230", "props": {"本地管理员": S["scada"]["admin"]}},
            {"id": "st03", "label": "%s\n%s" % (S["vision"]["host"], S["vision"]["ip"])}],
         "edges": [{"source": "ot", "target": "l1", "label": "S7 TCP 102"},
                   {"source": "es", "target": "plc", "dashed": True, "label": "程序下载"},
                   {"source": "st03", "target": "plc", "label": "结果信号"},
                   {"source": "vis", "target": "l1"}]},
        {"name": "数据流", "nodes": [
            {"id": "gw", "label": "%s\n%s" % (S["opcua"]["host"], S["opcua"]["ip"])},
            {"id": "mes", "label": "MES 过站服务\n%s:8443" % S["mes"]["ip"]},
            {"id": "iot", "label": "设备联网平台\n%s" % S["iot"]["ip"]}],
         "edges": [{"source": "gw", "target": "iot", "arrow": True, "label": "OPC UA 4840"},
                   {"source": "gw", "target": "mes", "arrow": True, "label": "扭矩数据推送"}]},
    ]
    art = make_drawio(pages=pages, dt=dt(4, 22, 15))
    c.add(rel, art, fmt="drawio",
          scenario="设备动力部阮俊杰在 4 月 L1 线 PLC 程序升级后画的工控分区与数据流示意图（draw.io 两页），PLC 节点属性写着项目口令",
          planted=[P("credential", S["plc"]["pw"], "分区页 PLC 节点属性", "L1 主控 PLC 项目口令"),
                   P("account", S["scada"]["admin"], "工程师站节点属性"), P("ip", "192.168.71.230", "工程师站节点"),
                   P("cidr", N["otmgmt"], "分区页"), P("cidr", N["vision"], "分区页"),
                   P("ip", S["mes"]["ip"], "数据流页"), P("host", S["plc"]["host"], "分区页 PLC 节点")],
          risks=["plaintext_credential", "privileged_account_exposure", "password_reuse"], features=[])
