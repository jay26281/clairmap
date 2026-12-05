"""other 模块自测：sqlite / odt / ods / odp / ofd / vsdx / drawio / rtf 各生成一个虚构样本并登记 manifest。

所有内容均为虚构：域名用 example.com / *.example，地址用文档段与运维配置允许的 10/8，
手机号用常见示例号段。埋设值（planted）都保证出现在文件可抽取文本中（见 other_check.py 的独立抽取校验）。
"""
from __future__ import annotations

import datetime as _dt
import random

from ..manifest import planted
from .. import other

DT = _dt.datetime(2024, 5, 20, 9, 30, 0)

# ---- 埋设值（other_check 会引用这些常量做可见 / 隐藏校验）
SQLITE_PHONE = "13800138000"
SQLITE_DB_PASSWORD = "Lcbnk#Db2024"
ODT_HIDDEN_PASSWORD = "Vpn@Temp2024"
ODT_COMMENT_ACCOUNT = "svc_backup"
ODS_HIDDEN_PASSWORD = "Adm!n2024ods"
ODS_VISIBLE_IP = "10.20.3.15"
ODP_NOTES_TOKEN = "tok_test_LCBNK_7f3a9c2e51d84b06"
ODP_HIDDEN_CONN = "Server=10.20.1.15;Database=crm;User Id=crm_app;Password=Crm@2024;"
OFD_PHONE = "13900139000"
OFD_DOCNO = "示政数〔2024〕15号"
VSDX_CORE_IP = "10.20.0.1"
VSDX_SNMP = "Lcbnk-RO-2024"
DRAWIO_HOST = "fw-edge-01.corp.example"
DRAWIO_IP = "10.30.0.254"
RTF_HIDDEN_PASSWORD = "Root@Rtf2024"
RTF_TABLE_PASSWORD = "Ops#Table2024"


def _sqlite(mb, rng: random.Random):
    surnames = "赵钱孙李周吴郑王冯陈"
    given = ["伟", "芳", "娜", "敏", "静", "磊", "洋", "勇", "艳", "杰"]
    rows = []
    for i in range(1, 13):
        name = rng.choice(surnames) + rng.choice(given) + rng.choice(given)
        phone = SQLITE_PHONE if i == 3 else "1380013%04d" % rng.randrange(10000)
        rows.append((i, name, phone, "user%02d@example.com" % i, "2024-0%d-%02d" % (rng.randint(1, 5), rng.randint(1, 28))))
    art = other.make_sqlite(
        tables={
            "members": {"columns": [("id", "INTEGER PRIMARY KEY"), ("name", "TEXT NOT NULL"), ("phone", "TEXT"),
                                    ("email", "TEXT"), ("joined", "TEXT")], "rows": rows},
            "sys_config": {"columns": [("key", "TEXT PRIMARY KEY"), ("value", "TEXT")],
                           "rows": [("db.host", "10.20.1.20"), ("db.user", "crm_admin"),
                                    ("db.password", SQLITE_DB_PASSWORD), ("smtp.host", "mail.example.com")]},
        },
        indexes=[("idx_members_phone", "members", ["phone"])],
        extra_sql=["CREATE VIEW v_members AS SELECT id, name, phone FROM members"],
        dt=DT)
    mb.add("other/会员库.sqlite", art, format="sqlite", title="会员管理系统数据库（虚构）",
           features=["DATABASE", "TABLE"], risks=["PERSONAL_INFO", "PHONE", "PASSWORD"],
           planted=[planted("PHONE", SQLITE_PHONE, location="members 表第 3 行 phone 列", entity="PHONE"),
                    planted("PASSWORD", SQLITE_DB_PASSWORD, location="sys_config 表 db.password", entity="PASSWORD")])


def _odt(mb, rng):
    art = other.make_odt([
        {"type": "heading", "text": "数据中心迁移项目周报（第 21 周）", "level": 1},
        "本周完成核心交换机割接准备，计划下周二凌晨实施。",
        {"type": "paragraph", "runs": ["备份任务改用服务账号 ", (ODT_COMMENT_ACCOUNT, {"bold": True}), " 执行。"],
         "comment": {"author": "李工", "text": "账号 %s 的权限需要在割接后回收。" % ODT_COMMENT_ACCOUNT}},
        {"type": "heading", "text": "一、进度", "level": 2},
        {"type": "table", "rows": [["任务", "负责人", "状态"], ["网络割接", "王工", "进行中"],
                                   ["数据库迁移", "赵工", "未开始"], ["应用验证", "孙工", "未开始"]]},
        {"type": "hidden", "text": "（隐藏）VPN 临时口令：%s，割接结束后作废。" % ODT_HIDDEN_PASSWORD},
        {"type": "page_break"},
        {"type": "heading", "text": "二、风险", "level": 2},
        "割接窗口仅 4 小时，回退方案见附件。",
    ], title="数据中心迁移项目周报", author="王工", initial_creator="张工", subject="项目周报",
        keywords=["周报", "迁移"], header="澜川商业银行股份有限公司 内部资料", footer="第 21 周周报",
        user_defined={"Company": "澜川商业银行股份有限公司"}, created=DT, modified=DT + _dt.timedelta(days=2))
    mb.add("other/项目周报.odt", art, format="odt", title="数据中心迁移项目周报（ODF 文字）",
           features=["TABLE", "COMMENT", "HIDDEN_TEXT", "DOC_PROPERTIES", "HEADER_FOOTER", "MULTI_PAGE"],
           risks=["PASSWORD", "HIDDEN_CONTENT", "CONFIDENTIAL_DOC"],
           planted=[planted("PASSWORD", ODT_HIDDEN_PASSWORD, location="隐藏段落（text:display=none）", entity="PASSWORD"),
                    planted("HIDDEN_CONTENT", ODT_COMMENT_ACCOUNT, location="正文与批注", entity="ACCOUNT")])


def _ods(mb, rng):
    rows = [["服务器资产台账", None, None, None], ["主机名", "IP 地址", "用途", "上线日期"]]
    for i in range(1, 7):
        ip = ODS_VISIBLE_IP if i == 4 else "10.20.3.%d" % (10 + i)
        rows.append(["app-%02d.corp.example" % i, ip, rng.choice(["应用", "数据库", "缓存"]),
                     _dt.date(2023, rng.randint(1, 12), rng.randint(1, 28))])
    rows.append(["合计", {"value": 6, "formula": "of:=COUNTA([.A3:.A8])"}, None, None])
    art = other.make_ods([
        {"name": "资产台账", "rows": rows, "merges": ["A1:D1"], "col_widths": [4.5, 3.0, 2.0, 3.0]},
        {"name": "账号口令", "hidden": True,
         "rows": [["系统", "账号", "口令"], ["堡垒机", "admin", ODS_HIDDEN_PASSWORD],
                  [{"value": "数据库", "comment": {"author": "赵工", "text": "季度轮换"}}, "dba", "Dba#2024q2"]]},
    ], title="服务器资产台账", author="赵工", created=DT)
    mb.add("other/资产台账.ods", art, format="ods", title="服务器资产台账（ODF 表格，含隐藏表）",
           features=["TABLE", "MERGED_CELLS", "HIDDEN_SHEET", "COMMENT", "DOC_PROPERTIES"],
           risks=["INTERNAL_TOPOLOGY", "PASSWORD", "HIDDEN_CONTENT"],
           planted=[planted("PASSWORD", ODS_HIDDEN_PASSWORD, location="隐藏工作表 账号口令!C2", entity="PASSWORD"),
                    planted("INTERNAL_TOPOLOGY", ODS_VISIBLE_IP, location="资产台账!B6", entity="IP")])


def _odp(mb, rng):
    art = other.make_odp([
        {"title": "2024 年二季度运维汇报", "body": ["澜川商业银行股份有限公司 运维部", "汇报人：孙工"],
         "notes": "开场：先感谢各部门配合。"},
        {"title": "接口调用情况", "body": ["日均调用 120 万次", "错误率 0.02%"],
         "notes": "演示环境令牌 %s 仅供内部演示，不要外传。" % ODP_NOTES_TOKEN},
        {"title": "附：数据库连接（隐藏页）", "body": [ODP_HIDDEN_CONN], "hidden": True},
        {"title": "下季度计划", "body": ["完成容灾演练", "推进日志集中化"]},
    ], title="二季度运维汇报", author="孙工", created=DT)
    mb.add("other/季度汇报.odp", art, format="odp", title="二季度运维汇报（ODF 演示，含备注与隐藏页）",
           features=["SPEAKER_NOTES", "HIDDEN_SLIDE", "MULTI_PAGE", "DOC_PROPERTIES"],
           risks=["API_TOKEN", "CONNECTION_STRING", "HIDDEN_CONTENT"],
           planted=[planted("API_TOKEN", ODP_NOTES_TOKEN, location="第 2 页演讲者备注", entity="KEY"),
                    planted("CONNECTION_STRING", ODP_HIDDEN_CONN, location="第 3 页（隐藏）", entity="DATABASE")])


def _ofd(mb, rng):
    paras = [{"text": "示例市政务数据局", "size": 8.0, "align": "center", "color": "200 0 0"},
             {"text": OFD_DOCNO, "align": "center", "space_before": 4},
             {"text": "关于开展政务数据安全检查的通知", "size": 6.0, "align": "center", "space_before": 6},
             {"text": "各相关单位：", "space_before": 4}]
    body = ("为进一步加强政务数据安全管理，经研究，决定于 2024 年 6 月开展政务数据安全专项检查。"
            "请各单位对照检查清单开展自查，并于规定时间前报送自查报告。")
    for i in range(14):
        paras.append("%d. %s" % (i + 1, body))
    paras.append("联系人：周工，联系电话：%s。" % OFD_PHONE)
    paras.append({"text": "示例市政务数据局 2024 年 5 月 20 日", "align": "center", "space_before": 6})
    art = other.make_ofd(paragraphs=paras, title="关于开展政务数据安全检查的通知", author="示例市政务数据局",
                         subject="安全检查", keywords=["通知", "数据安全"], doc_usage="Normal",
                         custom_data={"文号": OFD_DOCNO, "密级": "内部"}, created=DT)
    assert art.meta["page_count"] >= 2
    mb.add("other/检查通知.ofd", art, format="ofd", title="政务数据安全检查通知（OFD 版式，多页）",
           features=["MULTI_PAGE", "DOC_PROPERTIES"], risks=["sensitive_hidden_content"],
           planted=[planted("PHONE", OFD_PHONE, location="末页联系人", entity="PHONE"),
                    planted("CONFIDENTIAL_DOC", OFD_DOCNO, location="首页文号与 CustomData", entity="DOCUMENT")])


def _topology():
    nodes = [
        {"id": "zone_core", "label": "核心区 10.20.0.0/24", "shape": "zone", "x": 20, "y": 20, "w": 760, "h": 190},
        {"id": "inet", "label": "互联网出口\n203.0.113.10", "shape": "ellipse", "x": 60, "y": 260},
        {"id": "core", "label": "core-sw-01\n%s" % VSDX_CORE_IP, "x": 320, "y": 80,
         "props": {"IP": VSDX_CORE_IP, "SNMP": VSDX_SNMP, "型号": "示例交换机 S9000"}},
        {"id": "fw", "label": "fw-01\n10.20.0.2", "x": 60, "y": 80, "fill": "#F8CECC"},
        {"id": "db", "label": "db-01\n10.20.1.20", "x": 580, "y": 80},
        {"id": "app", "label": "app-01\n10.20.3.11", "x": 580, "y": 260},
    ]
    edges = [{"source": "inet", "target": "fw", "label": "100M"},
             {"source": "fw", "target": "core", "label": "10G"},
             {"source": "core", "target": "db"},
             {"source": "core", "target": "app", "dashed": True, "arrow": True}]
    return nodes, edges


def _vsdx(mb, rng):
    nodes, edges = _topology()
    art = other.make_vsdx(nodes, edges, name="机房拓扑", title="机房网络拓扑", author="周工",
                          company="澜川商业银行股份有限公司", created=DT)
    mb.add("other/机房拓扑.vsdx", art, format="vsdx", title="机房网络拓扑（Visio）",
           features=["DIAGRAM", "DOC_PROPERTIES"], risks=["INTERNAL_TOPOLOGY", "SNMP_COMMUNITY"],
           planted=[planted("INTERNAL_TOPOLOGY", VSDX_CORE_IP, location="形状 core-sw-01 文字与形状数据", entity="IP"),
                    planted("SNMP_COMMUNITY", VSDX_SNMP, location="形状 core-sw-01 形状数据 SNMP", entity="PASSWORD")])


def _drawio(mb, rng):
    pages = [
        {"name": "办公网", "nodes": [
            {"id": "fw", "label": "%s\n%s" % (DRAWIO_HOST, DRAWIO_IP), "fill": "#F8CECC",
             "props": {"hostname": DRAWIO_HOST, "ip": DRAWIO_IP, "管理员": "周工"}},
            {"id": "sw", "label": "acc-sw-02\n10.30.0.2"},
            {"id": "pc", "label": "办公终端 VLAN 30\n10.30.30.0/24", "shape": "rounded"},
            {"id": "wifi", "label": "无线 AC\n10.30.0.5", "shape": "ellipse"},
        ], "edges": [{"source": "fw", "target": "sw", "label": "Trunk"},
                     {"source": "sw", "target": "pc"}, {"source": "sw", "target": "wifi"}]},
        {"name": "访客网", "nodes": [{"id": "guest", "label": "访客 SSID Guest-Example\n192.0.2.0/24"}], "edges": []},
    ]
    art = other.make_drawio(pages=pages, dt=DT)
    mb.add("other/办公网拓扑.drawio", art, format="drawio", title="办公网拓扑（draw.io，两页）",
           features=["DIAGRAM", "MULTI_PAGE"], risks=[],
           planted=[planted("INTERNAL_TOPOLOGY", DRAWIO_HOST, location="节点 fw 标签与属性", entity="HOST"),
                    planted("INTERNAL_TOPOLOGY", DRAWIO_IP, location="节点 fw 标签与属性", entity="IP")])


def _rtf(mb, rng):
    art = other.make_rtf([
        {"type": "heading", "text": "数据库运维手册", "level": 1},
        "本手册适用于澜川商业银行股份有限公司生产数据库日常运维。",
        {"type": "heading", "text": "一、账号清单", "level": 2},
        {"type": "table", "rows": [["系统", "账号", "口令"], ["监控平台", "ops", RTF_TABLE_PASSWORD],
                                   ["备份服务器", "backup", "（见密码柜）"]], "widths": [2800, 2600, 2900]},
        {"type": "paragraph", "runs": ["紧急情况下可使用 root 账号登录，", ("口令：%s" % RTF_HIDDEN_PASSWORD, {"hidden": True}),
                                       "登录后立即修改。"],
         "comment": {"author": "钱工", "initials": "QG", "text": "隐藏口令请在下次修订时删除。"}},
        {"type": "hidden", "text": "（隐藏段）应急联系人：钱工 13700137000"},
        {"type": "heading", "text": "二、日常检查", "level": 2},
        {"type": "paragraph", "runs": [("每日 ", {}), ("09:00", {"bold": True}), (" 检查备份结果。", {})]},
    ], title="数据库运维手册", author="钱工", company="澜川商业银行股份有限公司", subject="运维",
        keywords="数据库 运维", header="内部资料 注意保密", footer="澜川商业银行股份有限公司 运维部", created=DT)
    mb.add("other/运维手册.rtf", art, format="rtf", title="数据库运维手册（RTF，含隐藏文字）",
           features=["TABLE", "HIDDEN_TEXT", "COMMENT", "DOC_PROPERTIES", "HEADER_FOOTER"],
           risks=["PASSWORD", "HIDDEN_CONTENT", "PHONE"],
           planted=[planted("PASSWORD", RTF_HIDDEN_PASSWORD, location="隐藏文字（\\v）", entity="PASSWORD"),
                    planted("PASSWORD", RTF_TABLE_PASSWORD, location="账号清单表格", entity="PASSWORD"),
                    planted("PHONE", "13700137000", location="隐藏段落", entity="PHONE")])


def run(mb, rng: random.Random) -> None:
    """为 other 模块的每种格式生成一个样本（路径 other/...）并登记 manifest。"""
    _sqlite(mb, rng)
    _odt(mb, rng)
    _ods(mb, rng)
    _odp(mb, rng)
    _ofd(mb, rng)
    _vsdx(mb, rng)
    _drawio(mb, rng)
    _rtf(mb, rng)
