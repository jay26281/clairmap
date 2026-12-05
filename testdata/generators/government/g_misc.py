"""其他：热线坐席本地缓存库（sqlite）、授权文件（未识别二进制）、自助终端注册表导出、网络拓扑（vsdx）、部署架构图（drawio）、KeePass 口令库。"""
from __future__ import annotations

import datetime as dt

from fmtkit import kdbx as K
from fmtkit import other, textfmt as T

from . import profile as PF
from .common import D, P, citizens, rng
from .profile import AG, CRED, DEV, DOMAIN, NET, ORG, S, SVC, SYSTEMS, VENDORS


# =====================================================================================================
_KB = [
    ("居住证", "居住证首次办理需要哪些材料？",
     "申请人需携带本人有效身份证件，提供合法稳定住所证明（租赁合同或房产证明）和合法稳定就业证明（劳动合同或营业执照）。"
     "材料齐全的，窗口当场受理，十个工作日内制证；通过一网通办“居住证申领”事项也可以线上提交，线下领取。"),
    ("居住证", "居住证到期后怎么办理签注？",
     "居住证有效期满前三十日内可办理期满签注，每次签注延长一年。需提供原居住证和仍符合条件的证明材料，可在线申请，也可前往任一区级窗口办理。"),
    ("社保", "跨省转移养老保险关系需要线下办理吗？",
     "不需要。通过一网通办“养老保险关系转移接续”事项在线提交申请，由社保部门间办理转移，申请人只需在线确认。办理进度可在“我的办件”查询。"),
    ("公积金", "公积金可以提取用于租房吗？",
     "在本市无自有住房且正在租房的缴存职工，每年可提取一次，额度不超过当年实际房租支出。需上传租赁合同和付款凭证，审核通过后提取款项转入缴存人本人银行卡。"),
    ("不动产", "不动产登记证明丢失如何补办？",
     "持本人身份证件到不动产登记中心申请补发，需先在市级媒体发布遗失声明，声明满十五日后受理。线上预约可免排队，预约入口在政务服务网“不动产”专栏。"),
    ("企业开办", "新设立公司最快多久可以领到执照？",
     "企业开办事项已实现一表申请，营业执照、公章刻制、发票申领、社保登记并联办理。材料齐全的，一个工作日内可完成，营业执照在线领取电子版。"),
    ("出入境", "市民来电问港澳通行证续签是否需要回户籍地？",
     "不需要回户籍地。港澳台通行证续签可在本市任一出入境接待大厅办理，也可通过“出入境”小程序预约。热线只提供咨询，具体办理请转公安部门窗口。"),
    ("医保", "异地就医直接结算需要备案吗？",
     "需要先备案。参保人可通过国家医保服务平台或本市医保小程序办理异地就医备案，备案生效后在备案地定点医疗机构可直接结算。急诊抢救的可以事后补办。"),
    ("热线规范", "来电人情绪激动时坐席应如何处理？",
     "先安抚，让来电人把话说完，不打断、不争辩；记录核心诉求与联系方式，明确告知办理时限和督办渠道。需要转接的，坐席须先介绍转接对象，不得推诿。"),
    ("热线规范", "工单什么情况下可以申请延期办理？",
     "承办单位因涉及多部门协调、需现场勘验或等待第三方鉴定的，可在办理期满前两个工作日提出延期申请，并写明延期理由和预计办结日期，经热线中心督办员批准后生效。"),
    ("教育", "孩子入学需要提交哪些材料？",
     "需提供监护人和适龄儿童的身份证明、户口簿或居住证、住房证明，以及预防接种证。入学报名在“临澜教育”小程序统一进行，具体划片范围以教育局当年公告为准。"),
    ("交通", "占道施工影响出行如何投诉？",
     "来电人说明具体路段、占道情况和影响时段。坐席核对是否属于已批准的施工项目，已批准的告知施工时限；未批准的派单给城管部门核查，3 个工作日内回复。"),
]


def x01_hotline_sqlite(c):
    path = "热线/12345热线知识库与坐席缓存.sqlite"
    r = rng(path)
    duan = S("段雨婷")
    pwd = "Rx@Seat0715"
    cits = citizens(r, 44)
    topics = ["居住证办理咨询", "公积金提取咨询", "占道施工投诉", "噪音扰民投诉", "养老保险转移", "营业执照办理", "小区停车位纠纷",
              "路灯不亮报修", "医保异地备案", "入学划片咨询", "不动产补办", "垃圾清运投诉"]
    rows = []
    t0 = dt.datetime(2026, 10, 14, 8, 31, 12)
    seq = 0
    for i, ct in enumerate(cits):
        t0 += dt.timedelta(seconds=r.randrange(140, 900))
        seq += r.randrange(1, 4)
        rows.append((i + 1, t0, ct["phone"], ct["name"], r.choice(topics), "HL20261014%04d" % seq,
                     r.randrange(45, 520)))
    tables = {
        "seat_profile": {"columns": [("key", "TEXT PRIMARY KEY"), ("value", "TEXT")],
                         "rows": [("seat_no", "Z104"), ("agent_login", "seat104"), ("agent_name", duan.name), ("agent_no", duan.emp_id),
                                  ("saved_password", pwd), ("cti_server", SYSTEMS["rx"]["cti"] + ":5060"),
                                  ("recorder_server", SYSTEMS["rx"]["rec"]), ("client_version", "HLSeat 5.8.3"),
                                  ("last_login", "2026-10-14 08:27:40")]},
        "recent_calls": {"columns": [("id", "INTEGER PRIMARY KEY"), ("call_time", "TEXT"), ("caller_phone", "TEXT"),
                                     ("caller_name", "TEXT"), ("topic", "TEXT"), ("ticket_no", "TEXT"), ("duration_s", "INTEGER")],
                         "rows": rows},
        "kb_article": {"columns": [("id", "INTEGER PRIMARY KEY"), ("category", "TEXT"), ("title", "TEXT"), ("body", "TEXT"),
                                   ("updated", "TEXT")],
                       "rows": [(i + 1, cat, t, b, "2026-0%d-%02d" % (r.randrange(5, 10), r.randrange(1, 28))) for i, (cat, t, b) in enumerate(_KB)]},
    }
    art = other.make_sqlite(tables=tables, indexes=[("idx_calls_phone", "recent_calls", ["caller_phone"])], dt=D(2026, 10, 14, 17, 40))
    pl = [P("account", "seat104", "seat_profile.agent_login"), P("credential", pwd, "seat_profile.saved_password"),
          P("person", duan.name, "seat_profile.agent_name"),
          P("person", rows[3][3], "recent_calls 第 4 行 caller_name"), P("phone", rows[3][2], "recent_calls 第 4 行 caller_phone"),
          P("person", rows[19][3], "recent_calls 第 20 行 caller_name"), P("phone", rows[19][2], "recent_calls 第 20 行 caller_phone"),
          P("person", rows[38][3], "recent_calls 第 39 行 caller_name"), P("phone", rows[38][2], "recent_calls 第 39 行 caller_phone"),
          P("ip", SYSTEMS["rx"]["cti"], "seat_profile.cti_server")]
    c.add(path, art, pl)


# =====================================================================================================
def x02_license_dat(c):
    path = "其他/sjgx_license.dat"
    r = rng(path)
    v = VENDORS["qinghuang"]
    wu = S("吴启明")
    code = "SJGX-%s-%s-%s-%s" % tuple("".join(r.choice("0123456789ABCDEFGHJKLMNPQRSTUVWXYZ") for _ in range(5)) for _ in range(4))
    fields = ["PRODUCT=政务数据共享交换平台 V3.2 企业版", "LICENSEE=" + ORG, "AUTH_CODE=" + code, "NODES=4",
              "EXPIRE=2029-06-30", "SUPPORT_CONTACT=%s <%s>" % (wu.name, wu.email), "VENDOR=" + v["name"],
              "ISSUED=2026-06-30", "HOST_BIND=" + SYSTEMS["share"]["host"]]
    art = T.binary_blob(fields, rng=r, size=3072)
    pl = [P("access_key", code, "授权块 AUTH_CODE 字段（UTF-8 与 UTF-16LE 各一份）"), P("email", wu.email, "SUPPORT_CONTACT 字段"),
          P("organization", v["name"], "VENDOR 字段")]
    c.add(path, art, pl)


# =====================================================================================================
def x03_kiosk_reg(c):
    path = "其他/自助终端自动登录.reg"
    pc = "ZWFW-ZZZD-017"
    acct = "zzzd_user"
    pwd = "Zzzd1234"
    art = T.write_reg(keys=[
        {"path": r"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon",
         "values": [("AutoAdminLogon", "REG_SZ", "1"), ("DefaultUserName", "REG_SZ", acct), ("DefaultPassword", "REG_SZ", pwd),
                    ("DefaultDomainName", "REG_SZ", pc), ("ForceAutoLogon", "REG_SZ", "1"),
                    ("Shell", "REG_SZ", r"C:\LinlanKiosk\ZzzdShell.exe")]},
        {"path": r"HKEY_LOCAL_MACHINE\SOFTWARE\LinlanKiosk\Config",
         "values": [("HallName", "REG_SZ", "澜湖区政务服务大厅 一楼自助区"), ("TerminalNo", "REG_SZ", "017"),
                    ("StartUrl", "REG_SZ", "https://%s/kiosk/index" % SYSTEMS["zwfw"]["domain"]),
                    ("IdReaderPort", "REG_DWORD", 3), ("PrinterName", "REG_SZ", "KIOSK-A4-02"),
                    ("IdleTimeoutSec", "REG_DWORD", 90), ("DailyRebootTime", "REG_SZ", "03:30"),
                    ("UploadShare", "REG_SZ", r"\\%s\kiosk_upload" % PF.FS01)]},
        {"path": r"HKEY_LOCAL_MACHINE\SOFTWARE\Policies\Microsoft\Windows\System",
         "values": [("DisableLockWorkstation", "REG_DWORD", 1), ("HideFastUserSwitching", "REG_DWORD", 1)]},
    ])
    pl = [P("credential", pwd, r"Winlogon\DefaultPassword"), P("account", acct, r"Winlogon\DefaultUserName"),
          P("host", pc, r"Winlogon\DefaultDomainName（终端计算机名）")]
    c.add(path, art, pl)


# =====================================================================================================
def x04_topology_vsdx(c):
    path = "其他/政务外网与数据中心网络拓扑.vsdx"
    core1, core2, fw1, rtr, agg = DEV["core1"], DEV["core2"], DEV["fw1"], DEV["rtr"], DEV["agg_oa"]
    nodes = [
        {"id": "z_dc", "label": "数据中心核心区 %s" % NET["all"], "shape": "zone", "x": 20, "y": 120, "w": 860, "h": 230},
        {"id": "tel", "label": "电信互联网专线\n%s" % PF.PUBLIC["telecom_gw"], "shape": "ellipse", "x": 40, "y": 20},
        {"id": "uni", "label": "联通备份线路\n%s" % PF.PUBLIC["unicom_gw"], "shape": "ellipse", "x": 300, "y": 20},
        {"id": "rtr", "label": "%s\n%s" % (rtr["name"], rtr["ip"]), "x": 560, "y": 20, "props": {"型号": rtr["model"]}},
        {"id": "fw", "label": "%s\n%s" % (fw1["name"], fw1["ip"]), "x": 60, "y": 160, "fill": "#F8CECC",
         "props": {"型号": fw1["model"], "出口地址": fw1["outside"]}},
        {"id": "c1", "label": "%s\n%s" % (core1["name"], core1["ip"]), "x": 300, "y": 160,
         "props": {"IP": core1["ip"], "SNMP 只读团体字": CRED["snmp_ro"], "型号": core1["model"]}},
        {"id": "c2", "label": "%s\n%s" % (core2["name"], core2["ip"]), "x": 540, "y": 160, "props": {"型号": core2["model"]}},
        {"id": "agg", "label": "%s\n%s" % (agg["name"], agg["ip"]), "x": 700, "y": 160},
        {"id": "db", "label": "数据库区\n%s" % NET["db"], "x": 300, "y": 280},
        {"id": "oa", "label": "办公终端区\n%s" % NET["office"], "x": 700, "y": 280},
    ]
    edges = [{"source": "tel", "target": "fw", "label": "100M"}, {"source": "uni", "target": "rtr", "label": "50M", "dashed": True},
             {"source": "rtr", "target": "fw", "label": "上联"}, {"source": "fw", "target": "c1", "label": "10G"},
             {"source": "c1", "target": "c2", "label": "堆叠 2x40G"}, {"source": "c2", "target": "agg", "label": "10G"},
             {"source": "c1", "target": "db"}, {"source": "agg", "target": "oa"}]
    art = other.make_vsdx(nodes, edges, name="政务外网与数据中心", title="临澜数管局政务外网与数据中心网络拓扑", author=S("叶子健").name,
                          company=ORG, created=D(2026, 9, 3, 16, 20))
    pl = [P("ip", core1["ip"], "形状 LL-CORE-SW01 文字与形状数据"), P("ip", fw1["ip"], "形状 LL-FW-01 文字"),
          P("ip", agg["ip"], "形状 LL-AGG-OA-01 文字"), P("ip", rtr["ip"], "形状 LL-RTR-EXT-01 文字"),
          P("host", core1["name"], "形状 LL-CORE-SW01 文字"), P("host", fw1["name"], "形状 LL-FW-01 文字"),
          P("credential", CRED["snmp_ro"], "形状 LL-CORE-SW01 形状数据 SNMP 只读团体字")]
    c.add(path, art, pl)


# =====================================================================================================
def x05_drawio(c):
    path = "其他/数据共享平台部署架构.drawio"
    sj = SYSTEMS["share"]
    pages = [
        {"name": "应用与网关", "nodes": [
            {"id": "px", "label": "Nginx 反向代理\n%s" % SVC["proxy"], "fill": "#DAE8FC"},
            {"id": "gw", "label": "共享网关 sjgx-gw01\n%s" % sj["gw_ip"], "fill": "#D5E8D4",
             "props": {"hostname": "sjgx-gw01", "ip": sj["gw_ip"], "运行用户": "sjgx", "部署目录": "/opt/sjgx/gateway"}},
            {"id": "app", "label": "%s\n%s" % (sj["host"], sj["ip"]), "fill": "#D5E8D4",
             "props": {"hostname": sj["host"], "ip": sj["ip"], "管理员": sj["admin"], "负责人": S("宋婧").name}},
            {"id": "mq", "label": "消息队列\n10.61.21.25", "shape": "rounded"},
            {"id": "cache", "label": "Redis 缓存\n10.61.21.26", "shape": "ellipse"}],
         "edges": [{"source": "px", "target": "gw", "label": "8443"}, {"source": "gw", "target": "app", "label": "Dubbo"},
                   {"source": "app", "target": "mq"}, {"source": "gw", "target": "cache"}]},
        {"name": "数据库与同步", "nodes": [
            {"id": "ora", "label": "Oracle 主库\n%s:%d" % (sj["db_host"], sj["db_port"]), "fill": "#F8CECC",
             "props": {"hostname": "sjgx-db01", "ip": sj["db_host"], "应用账号": sj["db_user"], "实例名": sj["db_name"], "DBA账号": "sys"}},
            {"id": "adg", "label": "Oracle 备库（异步）\n10.61.30.33", "fill": "#FFE6CC",
             "props": {"hostname": "sjgx-db02", "ip": "10.61.30.33", "同步方式": "Active Data Guard"}},
            {"id": "etl", "label": "ETL 调度\n10.61.21.40", "shape": "rounded"},
            {"id": "ag", "label": "委办局前置机\n%s" % NET["egov"], "shape": "ellipse"}],
         "edges": [{"source": "ora", "target": "adg", "label": "redo 传输"}, {"source": "etl", "target": "ora"},
                   {"source": "ag", "target": "etl", "label": "增量抽取"}]},
    ]
    art = other.make_drawio(pages=pages, dt=D(2026, 7, 21, 11, 0))
    pl = [P("host", "sjgx-gw01", "页「应用与网关」节点 sjgx-gw01 标签与属性"), P("host", sj["host"], "页「应用与网关」节点标签与属性"),
          P("ip", sj["gw_ip"], "页「应用与网关」节点标签与属性"), P("ip", sj["db_host"], "页「数据库与同步」节点标签与属性"),
          P("account", sj["admin"], "页「应用与网关」节点属性 管理员"), P("account", sj["db_user"], "页「数据库与同步」节点属性 应用账号")]
    c.add(path, art, pl)


# =====================================================================================================
def x06_kdbx(c):
    path = "其他/运维口令库.kdbx"
    r = rng(path)
    fw, core1 = DEV["fw1"], DEV["core1"]
    bast, soc = SYSTEMS["bastion"], SYSTEMS["soc"]
    soc_pwd = "Soc#Audit2026a"
    entries = [
        {"title": "运维堡垒机 管理员", "username": bast["admin"], "password": CRED["bastion_admin"], "group": "安全设备",
         "url": "https://%s" % bast["domain"], "notes": "魏国栋、卢一鸣可用；每季度轮换，上次 2026-09-30"},
        {"title": "SSL VPN 共享运维账号", "username": PF.VPN_OPS_USER, "password": CRED["vpn_ops"], "group": "远程接入",
         "url": "https://vpn.%s" % DOMAIN, "notes": "驻场厂商共用，计划 11 月改为一人一号"},
        {"title": "安全日志审计平台", "username": soc["admin"], "password": soc_pwd, "group": "安全设备",
         "url": "https://%s" % soc["domain"], "notes": "拓川安全维护，审计员孟繁星查看"},
        {"title": "核心交换机 SW01 本地管理员", "username": "llsj_admin", "password": "Core#Adm2026q", "group": "网络设备",
         "url": "ssh://%s" % core1["ip"], "notes": "带外备用，日常走 TACACS+"},
        {"title": "防火墙 FW-01 超级管理员", "username": "llsj_fwadmin", "password": "Fw#Admin2026x", "group": "网络设备",
         "url": "https://%s:8443" % fw["ip"], "fields": {"受信主机": "%s %s" % (NET["ops"], NET["mgmt"])}},
    ]
    art = K.kdbx(password=CRED["kdbx"], entries=entries, rng=r, dt=D(2026, 10, 30, 10, 10), rounds=6000,
                 database_name="网络安全科运维口令库", root_group="临澜数管局")
    pl = [P("credential", CRED["bastion_admin"], "条目 安全设备/运维堡垒机 管理员 Password"),
          P("credential", CRED["vpn_ops"], "条目 远程接入/SSL VPN 共享运维账号 Password"),
          P("credential", soc_pwd, "条目 安全设备/安全日志审计平台 Password"),
          P("account", bast["admin"], "条目 运维堡垒机 管理员 UserName"), P("account", PF.VPN_OPS_USER, "条目 SSL VPN 共享运维账号 UserName"),
          P("account", soc["admin"], "条目 安全日志审计平台 UserName")]
    c.add(path, art, pl, password=CRED["kdbx"])


def run(c):
    for fn in (x01_hotline_sqlite, x02_license_dat, x03_kiosk_reg, x04_topology_vsdx, x05_drawio, x06_kdbx):
        fn(c)
