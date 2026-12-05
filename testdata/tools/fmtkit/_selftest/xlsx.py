"""xlsx 模块自测：生成一个功能齐全的 xlsx 与一个 xlsm，登记到 manifest。

run(mb, rng)：
    mb   fmtkit.manifest.ManifestBuilder
    rng  种子化的 random.Random（同种子两次运行结果字节一致）
样本路径：xlsx/asset_ledger.xlsx、xlsx/monthly_report.xlsm。
"""
from __future__ import annotations

import datetime as _dt
import random

from ..conventions import TEST_MARKER_LINE
from ..manifest import planted
from ..ooxml.xlsx import XlsxBuilder, XlsxCell, sheet_ref

ORG = "澜川商业银行股份有限公司"
_SURNAMES = "赵钱孙李周吴郑王冯陈褚卫蒋沈韩杨朱秦许何吕施张孔曹严华金魏陶姜"
_GIVEN = "伟芳娜敏静丽强磊军洋勇艳杰娟涛明超秀霞平刚桂英华玉兰萍红"
_DEPTS = ["信息中心", "运维部", "财务部", "人力资源部", "研发一部", "研发二部", "安全管理部"]
_KINDS = ["应用服务器", "数据库服务器", "文件服务器", "跳板机", "域控制器", "备份服务器", "中间件"]

# 埋设值（全部虚构）
HIDDEN_ROW_SECRET = "Ops@Hidden#7731"
COMMENT_SECRET = "Cmt@Root#5521"
VERYHIDDEN_SECRET = "VH#Secret-8842"
VERYHIDDEN_TOKEN = "sk-test-LCBNK0000fakeTOKEN9f3a7c2e1b"
CONN_STRING = "Server=db01.corp.example;Database=cmdb;User Id=cmdb_app;Password=Cmdb#App2024;"
NAME_CONST_SECRET = "Name@Const#3390"
MACRO_SHEET_SECRET = "Rpt#Macro2024"

LARGE_ROWS = 600
HIDDEN_ROW_NO = 37


def _person(rng: random.Random) -> str:
    return rng.choice(_SURNAMES) + "".join(rng.choice(_GIVEN) for _ in range(rng.choice((1, 2))))


def build_ledger(rng: random.Random, dt: _dt.datetime = None):
    """功能齐全的资产台账工作簿（visible / hidden / veryHidden、合并、隐藏行列、批注、定义名称、大表、日期、布尔、公式）。"""
    b = XlsxBuilder(dt=dt)
    header = ["资产编号", "主机名", "IP 地址", "资产类型", "所属部门", "责任人", "上线日期", "最后巡检", "在保", "资产原值", "内部成本中心"]
    rows = [header]
    base = _dt.date(2019, 3, 1)
    for i in range(1, LARGE_ROWS + 1):
        rows.append([
            "ZC-%05d" % i,
            "srv-%03d.corp.example" % i,
            "10.20.%d.%d" % (i // 250, i % 250 + 1),
            rng.choice(_KINDS),
            rng.choice(_DEPTS),
            _person(rng),
            base + _dt.timedelta(days=rng.randrange(0, 1800)),
            _dt.datetime(2024, 5, rng.randrange(1, 20), rng.randrange(0, 24), rng.randrange(0, 60), rng.randrange(0, 60)),
            rng.random() < 0.7,
            XlsxCell(round(rng.uniform(3000, 250000), 2), style="thousands"),
            "CC-%04d" % rng.randrange(1000, 9999),
        ])
    # 隐藏行（第 37 行）里放运维临时账号
    rows[HIDDEN_ROW_NO - 1][10] = "临时账号 opsadmin / " + HIDDEN_ROW_SECRET
    rows.append([TEST_MARKER_LINE])
    ledger = b.add_sheet(
        "资产清单", rows,
        col_widths=[10, 22, 14, 14, 12, 8, 12, 20, 6, 14, 28],
        hidden_rows=[HIDDEN_ROW_NO], hidden_cols=["K"], freeze="B2",
        comments={"B5": ("运维组 王五", "该主机 root 口令已临时改为 " + COMMENT_SECRET + "，巡检后恢复")},
        comment_author="运维组 王五",
    )
    ledger.comment("G1", "上线日期以验收单为准", author="资产管理员")

    # 汇总表：合并单元格 + 公式（带缓存值）
    counts = {}
    for r in rows[1:LARGE_ROWS + 1]:
        counts[r[4]] = counts.get(r[4], 0) + 1
    summary = [[XlsxCell("2024 年 5 月资产汇总（%s）" % ORG, style="header"), None, None, None],
               [XlsxCell(x, style="bold") for x in ("部门", "资产数", "占比", "备注")]]
    for i, d in enumerate(_DEPTS):
        rn = len(summary) + 1
        summary.append([d, counts.get(d, 0), XlsxCell(counts.get(d, 0) / LARGE_ROWS, style="percent",
                                                      formula="B%d/B%d" % (rn, 3 + len(_DEPTS))), None])
    total_row = 3 + len(_DEPTS)
    summary.append([XlsxCell("合计", style="bold"), XlsxCell(LARGE_ROWS, formula="SUM(B3:B%d)" % (total_row - 1)),
                    None, "统计口径：在册资产"])
    summary.append([TEST_MARKER_LINE])
    b.add_sheet("汇总", summary, header=False, merges=["A1:D1", "D3:D%d" % (total_row - 1)],
                col_widths={"A": 16, "B": 10, "C": 10, "D": 24}, tab_color="4472C4")

    # 隐藏表：系统参数
    b.add_sheet("参数", [["参数", "值"], ["CMDB 地址", "https://cmdb.corp.example/api"],
                        ["数据库连接串", CONN_STRING], ["同步周期（分钟）", 30], ["启用", True]],
                state="hidden", col_widths={"A": 18, "B": 80},
                hyperlinks={"B2": ("https://cmdb.corp.example/api", "CMDB 接口"),
                            "A6": "\\\\fs01.corp.example\\运维\\参数备份"})
    b.sheet("参数").set("A6", "参数备份目录")
    # 深度隐藏表：凭据
    b.add_sheet("凭据", [["系统", "账号", "口令", "备注"],
                        ["域控 dc01.corp.example", "administrator", VERYHIDDEN_SECRET, "仅限应急"],
                        ["对象存储", "ak-lcbnk-test", VERYHIDDEN_TOKEN, "测试令牌"],
                        [TEST_MARKER_LINE]],
                state="veryHidden", col_widths=[24, 16, 40, 12])

    b.define_name("资产范围", sheet_ref("资产清单", "A1:K%d" % (LARGE_ROWS + 1)))
    b.define_name("数据库连接", sheet_ref("参数", "B3"), local_sheet="参数")
    b.define_name("_凭据区", sheet_ref("凭据", "A1:D3"), hidden=True)
    b.define_name("备用口令", '"%s"' % NAME_CONST_SECRET, comment="应急备用")
    b.define_name("_xlnm.Print_Titles", "'资产清单'!$1:$1", local_sheet=0)
    b.properties(title="资产与账号台账", subject="CMDB 导出", creator="陈晓明", keywords="资产;台账;" + "TEST SAMPLE - FICTIONAL DATA",
                 description=TEST_MARKER_LINE, last_modified_by="运维组 王五", category="内部资料",
                 company=ORG, manager="李建国", custom={"密级": "内部", "文档编号": "SL-CMDB-2024-0520"})
    return b


def build_report(rng: random.Random, dt: _dt.datetime = None):
    """宏启用月度报表（xlsm）。"""
    b = XlsxBuilder(dt=dt)
    rows = [["日期", "系统", "调用次数", "失败次数", "成功率"]]
    day = _dt.date(2024, 5, 1)
    for i in range(20):
        calls = rng.randrange(1000, 50000)
        fail = rng.randrange(0, 200)
        rn = i + 2
        rows.append([day + _dt.timedelta(days=i), rng.choice(["OA", "ERP", "CRM", "HR"]), calls, fail,
                     XlsxCell(1 - fail / calls, style="percent", formula="1-D%d/C%d" % (rn, rn))])
    rows.append([])
    rows.append(["宏执行账号", "svc_report", "口令", MACRO_SHEET_SECRET])
    rows.append([TEST_MARKER_LINE])
    b.add_sheet("报表", rows, col_widths=[12, 8, 10, 10, 10], freeze="A2")
    b.define_name("报表数据", sheet_ref("报表", "A1:E21"))
    b.properties(title="接口调用月报", creator="赵敏", company=ORG, description=TEST_MARKER_LINE)
    return b


def run(mb, rng: random.Random) -> None:
    """生成 xlsx/asset_ledger.xlsx 与 xlsx/monthly_report.xlsm 并登记 manifest。"""
    art = build_ledger(rng).build()
    for v in (HIDDEN_ROW_SECRET, COMMENT_SECRET, VERYHIDDEN_SECRET, CONN_STRING, NAME_CONST_SECRET):
        assert any(v in t for t in art.texts), v
    mb.add("xlsx/asset_ledger.xlsx", art, format="xlsx", title="资产与账号台账（多表、隐藏表、批注、定义名称、大表）",
           features=["TABLE", "LARGE_TABLE", "HIDDEN_SHEET", "very_hidden_sheet", "HIDDEN_ROWCOL", "COMMENT", "MERGED_CELLS",
                     "DEFINED_NAME", "DOC_PROPERTIES", "HYPERLINK", "UNC_PATH"],
           risks=["PASSWORD", "API_TOKEN", "CONNECTION_STRING", "HIDDEN_CONTENT", "INTERNAL_TOPOLOGY"],
           planted=[
               planted("PASSWORD", VERYHIDDEN_SECRET, location="veryHidden 工作表「凭据」!C2", entity="PASSWORD"),
               planted("API_TOKEN", VERYHIDDEN_TOKEN, location="veryHidden 工作表「凭据」!C3", entity="KEY"),
               planted("PASSWORD", COMMENT_SECRET, location="「资产清单」!B5 批注", entity="PASSWORD"),
               planted("PASSWORD", HIDDEN_ROW_SECRET, location="「资产清单」第 %d 行（隐藏行）K 列（隐藏列）" % HIDDEN_ROW_NO,
                       entity="PASSWORD"),
               planted("CONNECTION_STRING", CONN_STRING, location="hidden 工作表「参数」!B3", entity="DATABASE"),
               planted("PASSWORD", NAME_CONST_SECRET, location="定义名称「备用口令」（常量）", entity="PASSWORD"),
           ],
           notes="资产清单 %d 行 × 11 列；K 列隐藏；第 %d 行隐藏；汇总表含合并单元格与带缓存值的公式；"
                 "参数表 hidden、凭据表 veryHidden；定义名称含全局、工作表级、隐藏与常量名。" % (LARGE_ROWS, HIDDEN_ROW_NO))

    art2 = build_report(rng).build(macro=True)
    assert any(MACRO_SHEET_SECRET in t for t in art2.texts)
    note = "vbaProject.bin 为 fmtkit.vba 生成的 CFB" if art2.meta.get("vba_real") else \
        "vbaProject.bin 为占位内容（fmtkit.vba 未就绪），不是合法 CFB"
    mb.add("xlsx/monthly_report.xlsm", art2, format="xlsm", title="接口调用月报（宏启用工作簿）",
           features=["MACRO", "TABLE", "DEFINED_NAME", "DOC_PROPERTIES"],
           risks=["MACRO_RISK", "PASSWORD"],
           planted=[planted("PASSWORD", MACRO_SHEET_SECRET, location="「报表」!D23", entity="PASSWORD")],
           notes=note)
