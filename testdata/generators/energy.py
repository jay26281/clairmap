"""坤舆能源集团（energy）测试语料生成脚本。

运行：python testdata/generators/energy.py      （从任何目录运行结果相同）
输出：testdata/corpus/energy/ 下的全部文件与 manifest.json

本文件顶部是单位画像（组织、人员、业务系统、网络、外部合作方、共用口令、检修时间线、基线检查真值、
燃料结算口径、承包商名册），各类文件的生成代码按类别放在 testdata/generators/energy/ 包里
（office、sheets、pdfimg、text、code、ops、mailarc），全部引用这里的画像：同一台主机、同一个账号、
同一串口令、同一家合作方、同一条时间线在不同文件里保持一致。所有内容均为虚构。
"""
from __future__ import annotations

import datetime as _dt
import random
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "tools"))
sys.path.insert(0, str(HERE))

from fmtkit import ids  # noqa: E402

INDUSTRY = "energy"

# 虚构的澄江市行政区划代码：本地单位与本地人员的统一社会信用代码 / 身份证前 6 位
REGION = "320602"


def _seeded(*tags) -> random.Random:
    """画像用的固定种子：random.Random("energy/portrait/<tags>")。"""
    return random.Random("/".join((INDUSTRY, "portrait") + tuple(tags)))


# ======================================================================================== 单位画像
ORG = {
    "full": "坤舆能源集团有限公司",
    "short": "坤舆能源",
    "en": "Kunyu Energy Group Co., Ltd.",
    "domain": "kunyu-energy.example",
    "plant": "坤舆能源澄江发电有限公司",          # 下属火电厂（2×660MW 超超临界燃煤机组）
    "plant_short": "澄江电厂",
    "plant_en": "Kunyu Energy Chengjiang Power Generation Co., Ltd.",
    "addr": "澄江市临港工业园滨江大道 88 号",
    "ad_domain": "KUNYU",                        # Windows 域（NetBIOS）
    "ad_fqdn": "corp.kunyu-energy.example",
    # 集团与电厂是两个法人，各有自己的统一社会信用代码。集团代码与 manifest 的 organization.uscc 相同
    # （fmtkit.manifest.Manifest 用种子 "energy/uscc" 生成），电厂代码在这里固定一份。
    "group_uscc": ids.uscc(random.Random("%s/uscc" % INDUSTRY)),
    "plant_uscc": ids.uscc(_seeded("plant-uscc"), REGION),
}
D = ORG["domain"]

DEPARTMENTS = [
    {"name": "生产技术部", "code": "SCJS", "head": "邵立新"},
    {"name": "调度中心", "code": "DDZX", "head": "韦海燕"},
    {"name": "信息中心", "code": "XXZX", "head": "梁建文"},
    {"name": "安全环保部", "code": "AQHB", "head": "钟晓东"},
    {"name": "燃料管理部", "code": "RLGL", "head": "田志国"},
    {"name": "设备部", "code": "SBB", "head": "龚春兰"},
    {"name": "财务部", "code": "CWB", "head": "姚静"},
    {"name": "综合管理部", "code": "ZHGL", "head": "汤明"},
    {"name": "运行部", "code": "YXB", "head": "蒋立"},
]
_DEPT_ORDER = [d["name"] for d in DEPARTMENTS]

# 固定的值班电话 / 业务电话（不在员工分机号段 0517-8261000 + 13n 内）
LINES = {
    "信息中心值班": "0517-8261143",
    "热控值班": "0517-8261122",
    "调度台": "0517-8261190",
    "调度台直线": "0517-8261191",
    "省调网管": "0517-8260100",
    "信息中心补丁支持": "0517-8261066",
}

# 姓名、拼音账号、部门、岗位（工号、手机号、邮箱、身份证号、分机由下面按固定种子补齐）
# 前 42 人为 2026 年 3 月以前在职；其后为 2026 年新增的人员。
_STAFF = [
    ("邵立新", "shao.lixin", "生产技术部", "部长"),
    ("贺子轩", "he.zixuan", "生产技术部", "热控专工"),
    ("顾思琪", "gu.siqi", "生产技术部", "电气专工"),
    ("莫俊峰", "mo.junfeng", "生产技术部", "继电保护专工"),
    ("韦海燕", "wei.haiyan", "调度中心", "主任"),
    ("覃浩", "qin.hao", "调度中心", "值长"),
    ("龙欣怡", "long.xinyi", "调度中心", "调度员"),
    ("孔德华", "kong.dehua", "调度中心", "调度员"),
    ("黎晨", "li.chen", "调度中心", "自动化专责"),
    ("梁建文", "liang.jianwen", "信息中心", "主任"),
    ("白宇", "bai.yu", "信息中心", "网络安全专责"),
    ("邹梓涵", "zou.zihan", "信息中心", "系统管理员"),
    ("尹磊", "yin.lei", "信息中心", "数据库管理员"),
    ("薛文", "xue.wen", "信息中心", "应用开发工程师"),
    ("段鹏", "duan.peng", "信息中心", "工控安全工程师"),
    ("雷婷", "lei.ting", "信息中心", "桌面运维"),
    ("钟晓东", "zhong.xiaodong", "安全环保部", "部长"),
    ("侯雪", "hou.xue", "安全环保部", "安监专责"),
    ("史强", "shi.qiang", "安全环保部", "环保专责"),
    ("陶红梅", "tao.hongmei", "安全环保部", "两票管理员"),
    ("田志国", "tian.zhiguo", "燃料管理部", "部长"),
    ("付秀霞", "fu.xiuxia", "燃料管理部", "采购主管"),
    ("方俊", "fang.jun", "燃料管理部", "入厂验收员"),
    ("熊娜", "xiong.na", "燃料管理部", "煤质化验员"),
    ("龚春兰", "gong.chunlan", "设备部", "部长"),
    ("江涛", "jiang.tao", "设备部", "锅炉点检"),
    ("秦立", "qin.li", "设备部", "汽机点检"),
    ("邱桂英", "qiu.guiying", "设备部", "检修计划专责"),
    ("姚静", "yao.jing", "财务部", "部长"),
    ("戴敏", "dai.min", "财务部", "会计"),
    ("莫芳", "mo.fang", "财务部", "出纳"),
    ("汤明", "tang.ming", "综合管理部", "部长"),
    ("向娟", "xiang.juan", "综合管理部", "人事专员"),
    ("武超", "wu.chao", "综合管理部", "后勤主管"),
    ("严玲", "yan.ling", "综合管理部", "档案管理员"),
    ("蒋立", "jiang.li", "运行部", "部长"),
    ("钱勇", "qian.yong", "运行部", "集控值班员"),
    ("万军", "wan.jun", "运行部", "集控值班员"),
    ("郝杰", "hao.jie", "运行部", "巡检员"),
    ("毛刚", "mao.gang", "运行部", "巡检员"),
    ("龚宇轩", "gong.yuxuan", "运行部", "化学值班员"),
    ("邵欣然", "shao.xinran", "信息中心", "视频监控运维"),
    # ---- 以下为 2026 年新增（轮值名单与新入职人员） ----
    ("路明远", "lu.mingyuan", "调度中心", "调度员"),
    # 运行部集控五个值的值长（五值轮值：白班 → 夜班 → 休息三天）
    ("柏文斌", "bai.wenbin", "运行部", "值长"),
    ("卢国庆", "lu.guoqing", "运行部", "值长"),
    ("康志强", "kang.zhiqiang", "运行部", "值长"),
    ("米春生", "mi.chunsheng", "运行部", "值长"),
    ("乔卫东", "qiao.weidong", "运行部", "值长"),
    ("苗泽宇", "miao.zeyu", "运行部", "集控值班员"),
    ("樊晓东", "fan.xiaodong", "运行部", "集控值班员"),
    # 2026 年 3 月 16 日入职的新员工（域账号批量创建）
    ("郑云翔", "zheng.yunxiang", "设备部", "锅炉点检员"),
    ("沈嘉琪", "shen.jiaqi", "信息中心", "桌面运维"),
    ("廖俊豪", "liao.junhao", "燃料管理部", "入厂验收员"),
    ("崔思远", "cui.siyuan", "运行部", "巡检员"),
    ("金雨桐", "jin.yutong", "综合管理部", "人事专员"),
]
_NEW_HIRE_DATE = _dt.date(2026, 3, 16)


def _build_staff():
    rng = _seeded("staff")
    out = []
    for i, (name, acct, dept, title) in enumerate(_STAFF):
        out.append({"name": name, "account": acct, "dept": dept, "title": title,
                    "emp_id": "KY%05d" % (10213 + i * 37), "mobile": ids.mobile(rng),
                    "email": "%s@%s" % (acct, D), "id_card": ids.id_card(rng),
                    "ext": "0517-%d" % (8261000 + i * 13),
                    "hired": _NEW_HIRE_DATE if i >= len(_STAFF) - 5 else None})
    return out


STAFF = _build_staff()
BY_NAME = {s["name"]: s for s in STAFF}
NEW_HIRE_ACCOUNTS = [s["account"] for s in STAFF if s["hired"] is not None]


def person(name: str) -> dict:
    return BY_NAME[name]


def staff_of(dept: str) -> list:
    """某部门的全部员工（按画像顺序）。"""
    return [s for s in STAFF if s["dept"] == dept]


def staff_sorted() -> list:
    """按部门顺序排列的员工名单（通讯录用）。"""
    return sorted(STAFF, key=lambda s: (_DEPT_ORDER.index(s["dept"]), STAFF.index(s)))


# ---------------------------------------------------------------- 值班轮值
# 调度中心（与省调联系）：白班 08:00-20:00，夜班 20:00-次日 08:00，四人轮转（白班 → 夜班 → 休息两天）
_DISPATCH_ROSTER = ["覃浩", "龙欣怡", "孔德华", "路明远"]
DISPATCH_HEAD = "韦海燕"


def dispatch_duty(d: _dt.date) -> dict:
    """调度中心某天的白班 / 夜班 / 备班值班员。"""
    i = d.toordinal() % 4
    return {"day": _DISPATCH_ROSTER[i], "night": _DISPATCH_ROSTER[(i - 1) % 4],
            "spare": _DISPATCH_ROSTER[(i + 1) % 4]}


def duty_dispatcher(t: _dt.datetime) -> str:
    """t 时刻在岗的调度值班员（白班 08:00-20:00，其余为夜班）。"""
    d = t.date()
    if 8 <= t.hour < 20:
        return dispatch_duty(d)["day"]
    return dispatch_duty(d if t.hour >= 20 else d - _dt.timedelta(days=1))["night"]


# 运行部集控：五个值的值长轮值（白班 → 夜班 → 休息三天），值班员配合值长当班
_SHIFT_LEADS = ["柏文斌", "卢国庆", "康志强", "米春生", "乔卫东"]
_SHIFT_OPS = ["钱勇", "万军", "苗泽宇", "樊晓东"]
SHIFT_MEMBERS = _SHIFT_LEADS + _SHIFT_OPS


def shift_lead(d: _dt.date) -> dict:
    """运行部集控某天的白班值长 / 夜班值长（夜班从当日 20:00 到次日 08:00）。"""
    j = (d.toordinal() + 2) % 5
    return {"day": _SHIFT_LEADS[j], "night": _SHIFT_LEADS[(j - 1) % 5]}


def shift_ops(d: _dt.date) -> list:
    """与白班值长搭班的集控值班员（两名）。"""
    j = (d.toordinal() + 1) % 4
    return [_SHIFT_OPS[j], _SHIFT_OPS[(j + 1) % 4]]


# ---------------------------------------------------------------- 网络
NET = {
    "office": "10.31.0.0/16",
    "server": "10.31.10.0/24",          # 管理信息大区 数据中心服务器
    "app": "10.31.20.0/24",             # 管理信息大区 应用
    "mirror": "10.31.30.0/24",          # 管理信息大区 生产数据镜像（III 区）
    "video": "10.31.40.0/24",
    "desktop": "10.31.100.0/22",
    "vpn_pool": "10.31.200.0/24",
    "dr": "10.31.250.0/24",             # 到集团灾备中心的隧道地址
    "prod": "192.168.31.0/24",          # 生产控制大区
    "zone1": "192.168.31.0/25",         # 安全 I 区（DCS、SCADA、RTU）
    "zone2": "192.168.31.128/25",       # 安全 II 区（电能量、实时库主站）
    "internet": "203.0.113.0/28",       # 互联网出口
    "dispatch": "198.51.100.0/29",      # 调度数据网接入（省调侧）
}

# 核心网络设备（地址全厂唯一，见 BASELINE_HOSTS 的主机地址表）
DEVICES = {
    "core": {"name": "KY-CORE-SW01", "ip": "10.31.0.1", "style": "huawei"},
    "fw_edge": {"name": "KY-FW-EDGE01", "ip": "10.31.0.254", "wan": "203.0.113.2", "style": "fortigate"},
    "prod_sw": {"name": "CJ-PROD-SW01", "ip": "192.168.31.1", "ip2": "192.168.31.130", "style": "h3c"},
    "dispatch_rtr": {"name": "CJ-DISP-RTR01", "ip": "192.168.31.126", "wan": "198.51.100.2", "style": "cisco"},
    "fw_zone12": {"name": "CJ-FW-ZONE12", "ip": "192.168.31.125", "peer": "192.168.31.129"},   # I / II 区防火墙
    "isolator": {"name": "正向隔离装置 GLZ-01", "ip": "192.168.31.254", "peer": "10.31.30.254",
                 "old_ip": "192.168.31.250"},
    "vpn": {"name": "KY-SSLVPN", "host": "vpn." + D, "ip": "203.0.113.10"},
    "ups": {"name": "cj-ups01", "ip": "192.168.31.170"},        # UPS 管理卡（安全 II 区）
    "tacacs": {"name": "cj-tacacs01", "ip": "192.168.31.160"},  # TACACS 认证服务器（安全 II 区）
    "ntp": {"name": "cj-gps01", "ip": "192.168.31.110"},        # 时钟同步装置，兼作 NTP 源
}

# ---------------------------------------------------------------- 共用口令
# 每个账号只有一串口令；轮换过的用 _old 保留旧值，各文件按自己的日期取对应的那一串。
PW = {
    "scada": "Ky#Scada2021",        # SCADA 历史服务器 / 工程师站本地管理员 scadaadmin（2021 年调试移交后未改）
    "scada_op": "ScadaOs#660",      # SCADA 操作员站 operator（自动登录）
    "dcs": "Dcs#Unit1-2019",        # DCS 工程师站 engineer（2019 年 8 月改造移交时设定，之后未改）
    "dcs_op": "operator",           # DCS 操作员站 operator（出厂默认：口令与用户名相同，自动登录）
    "rtdb": "Rtdb!Kunyu88",         # 实时数据库镜像只读接口账号（2026-04-25 更换）
    "rtdb_old": "Rtdb@2019reader",  # 实时库只读账号旧口令（已作废）
    "vpn": "KyVpn@2024",            # 远程运维 VPN（弱，单位简称+年份）
    "net": "Kunyu@123",             # 网络设备本地账号 netops / netadmin（弱，默认模式）
    "enable": "Disp#En2022",        # 调度数据网接入路由器 enable 口令（调度中心保管）
    "ad": "Ky-AD#Adm!2026",         # 域管理员现值（2026-03-18 轮换）
    "ad_old": "Ky-AD#Adm!2025",     # 域管理员旧值（2025-12 轮换，2026-03-18 停用）
    "erp": "Erp!Kunyu2022",         # ERP 数据库应用账号
    "fuel": "Fuel#Ky2024",          # 燃料管理系统
    "pms": "Pms@2023ky",            # 生产管理系统数据库
    "ticket": "Tkt#Lp2025",         # 两票系统
    "nvr": "admin123",              # 视频监控 NVR 默认口令（弱）
    "patrol": "Patrol$App2025",     # 巡检 App 后端
    "snmp_ro": "public",            # SNMP 默认只读团体名
    "snmp_rw": "Ky-RW-snmp2024",
    "maint": "Lt#Maint2023",        # 澜拓电力系统级维保账号 lantuo-maint（SCADA、调度数据网路由器）
}

SYSTEMS = [
    {"key": "dcs", "name": "1 号机组 DCS 工程师站", "host": "cj-dcs-es01", "ip": "192.168.31.21", "zone": "安全 I 区",
     "db": "DCS 组态库（本地）", "admin": "engineer", "pw": PW["dcs"], "vendor": "衡远自控",
     "op_user": "operator", "op_pw": PW["dcs_op"]},
    {"key": "scada", "name": "集控 SCADA 系统", "host": "cj-scada-srv01", "ip": "192.168.31.30", "zone": "安全 I 区",
     "db": "SQL Server SCADAHIS", "admin": "scadaadmin", "pw": PW["scada"], "vendor": "澜拓电力",
     "op_user": "operator", "op_pw": PW["scada_op"]},
    {"key": "dispatch", "name": "调度数据网接入", "host": "cj-disp-rtr01", "ip": "192.168.31.126", "zone": "安全 I 区",
     "db": "—", "admin": "netops", "pw": PW["net"], "vendor": "—"},
    {"key": "secprot", "name": "电力监控系统安全防护（横向隔离、纵向加密）", "host": "cj-vem01", "ip": "192.168.31.124",
     "zone": "安全 I 区（调度数据网边界）", "db": "—", "admin": "secadmin", "pw": "Vem#Cj2023!", "vendor": "澜拓电力"},
    {"key": "pms", "name": "生产管理系统", "host": "pms." + D, "ip": "10.31.20.15", "zone": "管理信息大区",
     "db": "Oracle PMSDB", "admin": "pms_app", "pw": PW["pms"], "vendor": "澜拓电力"},
    {"key": "fuel", "name": "燃料管理系统", "host": "fuel." + D, "ip": "10.31.20.32", "zone": "管理信息大区",
     "db": "MySQL fueldb", "admin": "fuel_admin", "pw": PW["fuel"], "vendor": "澜拓电力（接口）"},
    {"key": "erp", "name": "ERP 系统", "host": "erp." + D, "ip": "10.31.20.10", "zone": "管理信息大区",
     "db": "Oracle ERPPRD", "admin": "erp_sys", "pw": PW["erp"], "vendor": "—"},
    {"key": "rtu", "name": "远动 RTU 装置", "host": "cj-rtu01", "ip": "192.168.31.60", "zone": "安全 I 区",
     "db": "—", "admin": "maint", "pw": "Rtu104#Cj", "vendor": "衡远自控"},
    {"key": "rtdb", "name": "实时数据库", "host": "cj-rtdb01", "ip": "192.168.31.140", "zone": "安全 II 区",
     "db": "RTDB 主站 :5450", "admin": "rtdb_reader", "pw": PW["rtdb"], "vendor": "澜拓电力",
     "mirror_host": "kyrtdb-mirror01", "mirror_ip": "10.31.30.40", "mirror_port": 5450, "rest_port": 8086},
    {"key": "ticket", "name": "安全生产两票系统", "host": "tickets." + D, "ip": "10.31.20.45", "zone": "管理信息大区",
     "db": "PostgreSQL ticketdb", "admin": "ticket_admin", "pw": PW["ticket"], "vendor": "—"},
    {"key": "patrol", "name": "巡检 App 后端", "host": "patrol." + D, "ip": "10.31.20.50", "zone": "管理信息大区",
     "db": "MySQL patrol", "admin": "patrol_svc", "pw": PW["patrol"], "vendor": "—"},
    {"key": "vms", "name": "视频监控平台", "host": "vms." + D, "ip": "10.31.40.10", "zone": "管理信息大区",
     "db": "NVR ×6", "admin": "admin", "pw": PW["nvr"], "vendor": "青岑安防"},
    {"key": "ad", "name": "统一身份认证（AD 域）", "host": "ad01." + ORG["ad_fqdn"], "ip": "10.31.10.10",
     "zone": "管理信息大区", "db": "—", "admin": "KUNYU\\Administrator", "pw": PW["ad"], "vendor": "—"},
    {"key": "bastion", "name": "运维堡垒机", "host": "bastion." + D, "ip": "10.31.10.20", "zone": "管理信息大区",
     "db": "—", "admin": "sysadmin", "pw": "Bst#Ky2024!x", "vendor": "—"},
]
SYS = {s["key"]: s for s in SYSTEMS}

# ---------------------------------------------------------------- 外部合作方
# 每家单位固定一份：统一社会信用代码、对公收款账号、开户行、联系人、厂家人员及其 VPN 账号（<简称小写>-<姓名首字母>）
_PARTNER_DEFS = [
    ("衡远自控技术有限公司", "衡远自控", "hengyuan-auto.example", "DCS 与 RTU 供货及维保",
     "罗建华", "13905170012", "luo.jianhua", "澄江市高新区支行", "621700", "hengyuan-",
     [("罗建华", "luo.jianhua", "hengyuan-ljh"), ("高志成", "gao.zhicheng", "hengyuan-gzc"),
      ("于海波", "yu.haibo", "hengyuan-yhb")]),
    ("澜拓电力信息科技有限公司", "澜拓电力", "lantuo-power.example", "SCADA、实时数据库、安全防护设备集成",
     "许文杰", "13770552388", "xu.wenjie", "澄江市科技路支行", "622202", "lantuo-",
     [("许文杰", "xu.wenjie", "lantuo-xwj"), ("邓思远", "deng.siyuan", "lantuo-dsy"),
      ("蒋一鸣", "jiang.yiming", "lantuo-jym")]),
    ("青岑安防工程有限公司", "青岑安防", "qingcen-sec.example", "视频监控平台建设与维保",
     "唐晓梅", "15851720931", "tang.xiaomei", "澄江市滨江支行", "622202", "qingcen-",
     [("唐晓梅", "tang.xiaomei", "qingcen-txm"), ("汤志鑫", "tang.zhixin", "qingcen-tzx")]),
    ("北辰燃料贸易有限公司", "北辰燃料", "beichen-fuel.example", "电煤供应",
     "冯国栋", "18652093317", "feng.guodong", "澄江市城东支行", "621700", "",
     [("冯国栋", "feng.guodong", "")]),
    ("磐石检修工程有限公司", "磐石检修", "panshi-overhaul.example", "机组 A 级检修承包商",
     "曾春", "13151726650", "zeng.chun", "澄江市开发区支行", "621226", "panshi-",
     [("曾春", "zeng.chun", "panshi-zc"), ("邹德海", "zou.dehai", "panshi-zdh"),
      ("白晓东", "bai.xiaodong", "panshi-bxd")]),
    ("澄江港务煤炭运销有限公司", "澄江港务", "chengjiang-port.example", "电煤供应（海轮转运）",
     "孟凡", None, "meng.fan", "澄江市港务支行", "622848", "",
     [("孟凡", "meng.fan", "")]),
    ("临港晋源能源有限公司", "临港晋源", "lingang-jinyuan.example", "电煤供应（铁路直达）",
     "韩丽", None, "han.li", "澄江市滨江西路支行", "621226", "",
     [("韩丽", "han.li", "")]),
]
_PARTNER_LANDLINE = {"澄江港务": "0517-82559031", "临港晋源": "0517-83107726"}


def _build_partners():
    rng = _seeded("partners")
    out = []
    for (name, short, domain, role, contact, mobile, mail, branch, binp, vpn_prefix, people) in _PARTNER_DEFS:
        p = {"name": name, "short": short, "domain": domain, "role": role, "contact": contact,
             "mobile": mobile or ids.mobile(rng), "email": "%s@%s" % (mail, domain),
             "uscc": ids.uscc(rng, REGION), "bank": ids.bank_card(rng, binp), "branch": branch,
             "vpn_prefix": vpn_prefix, "landline": _PARTNER_LANDLINE.get(short, ""), "staff": []}
        for (nm, acct, vpn) in people:
            p["staff"].append({
                "name": nm, "account": acct, "vpn": vpn, "email": "%s@%s" % (acct, domain),
                "mobile": mobile if nm == contact else ids.mobile(rng),
                "id_card": ids.id_card(rng, region=REGION,
                                       birth=_dt.date(1976 + rng.randrange(24), 1 + rng.randrange(12), 1 + rng.randrange(28)))})
        out.append(p)
    return out


PARTNERS = _build_partners()
VENDOR = {p["short"]: p for p in PARTNERS}                  # 保留旧名：各模块用 ctx.VENDOR["北辰燃料"] 取合作方
COAL_SUPPLIERS = [p for p in PARTNERS if p["short"] in ("北辰燃料", "澄江港务", "临港晋源")]
# A 级检修期间开通远程运维 VPN 的厂家人员（账号, 姓名, 单位简称, 手机）
VPN_USERS = [(s["vpn"], s["name"], p["short"], s["mobile"]) for p in PARTNERS for s in p["staff"] if s["vpn"]]
VPN_EXPIRY = "2026-10-31"          # 检修专用 VPN 账号统一到期日


def vpn_user(name: str) -> dict:
    """按姓名查厂家人员。"""
    for p in PARTNERS:
        for s in p["staff"]:
            if s["name"] == name:
                s = dict(s)
                s["org"] = p["short"]
                return s
    raise KeyError(name)


# ---------------------------------------------------------------- 时间线：1 号机组 A 级检修
OVERHAUL = {
    "unit": "1 号机组",
    "shutdown": _dt.date(2026, 9, 1),        # 解列停机
    "start": _dt.date(2026, 9, 3),           # 开工
    "dcs_off": _dt.datetime(2026, 9, 3, 22, 0),   # DCS 停电（厂家到场）
    "cylinder": _dt.date(2026, 9, 8),        # 揭缸
    "dcs_power_done": _dt.date(2026, 9, 26),  # DCS 电源更换完成
    "cold_accept": _dt.date(2026, 10, 12),   # 冷态验收
    "done": _dt.date(2026, 10, 18),          # 全部项目完成
    "grid": _dt.date(2026, 10, 20),          # 并网
    "days": 50,
    "budget_wan": 4860, "outsource_wan": 2310, "spares_wan": 1720, "test_wan": 380,
}


def overhaul_day(d: _dt.date) -> str:
    """某天 1 号机组 A 修的进度说法（值班日志、周报统一从这里取）。"""
    o = OVERHAUL
    if d < o["shutdown"]:
        return "A 修尚未开始"
    if d < o["start"]:
        return "已解列停机，尚未开工"
    return "A 修第 %d 天" % ((d - o["start"]).days + 1)


# 检修工作票（工时统计表、纸质工作票扫描件、交接班记录共用同一份）
# (专业, 项目, 子项, 工作负责人, 票号序号起点, 开工日, 工期天数, 计划工时, 外包)
_TICKET_PREFIX = {"锅炉": "GL1", "汽机": "QJ1", "电气": "DQ1", "热控": "RK1", "信息": "XX1"}
_TICKET_BASE = {"锅炉": 1, "汽机": 11, "电气": 31, "热控": 21, "信息": 41}
# 工作票签发人按专业取（签发人与工作负责人不得为同一人）；许可人为开工当日运行部白班值长
_TICKET_SIGNER = {"热控": "邵立新", "电气": "莫俊峰", "汽机": "邵立新", "锅炉": "邵立新", "信息": "梁建文"}


def ticket_signer(spec: str) -> str:
    return _TICKET_SIGNER[spec]


def _build_work_tickets():
    rng = _seeded("tickets")
    defs = [
        ("热控", "DCS 控制器电源模块更换", "DPU07 电源模块更换", "贺子轩", _dt.date(2026, 9, 4), 1, 32, "否"),
        ("热控", "DCS 控制器电源模块更换", "DPU01～DPU06、DPU08～DPU18 电源模块更换", "贺子轩", _dt.date(2026, 9, 8), 11, 176, "否"),
        ("热控", "DCS 控制器电源模块更换", "控制器电源回路绝缘检查及冗余切换试验", "贺子轩", _dt.date(2026, 9, 21), 4, 48, "是"),
        ("热控", "I/O 卡件通道校验", "1 号机组 AI/AO 卡件通道校验", "贺子轩", _dt.date(2026, 9, 7), 12, 192, "是"),
        ("热控", "I/O 卡件通道校验", "1 号机组 DI/DO 卡件通道校验", "贺子轩", _dt.date(2026, 9, 14), 10, 160, "是"),
        ("热控", "I/O 卡件通道校验", "机柜接线紧固与端子排查", "贺子轩", _dt.date(2026, 9, 18), 6, 96, "是"),
        ("热控", "SOE 时钟对时检查", "SOE 通道事件顺序记录核对", "贺子轩", _dt.date(2026, 9, 22), 2, 24, "否"),
        ("热控", "SOE 时钟对时检查", "DCS 与 GPS 时钟同步装置对时试验", "贺子轩", _dt.date(2026, 9, 23), 2, 16, "否"),
        ("电气", "发电机抽转子检查", "发电机抽转子及绕组检查", "顾思琪", _dt.date(2026, 9, 6), 14, 420, "是"),
        ("电气", "发电机抽转子检查", "转子护环及槽楔检查", "顾思琪", _dt.date(2026, 9, 16), 5, 120, "是"),
        ("电气", "主变压器例行试验", "1 号主变例行试验及套管检查", "顾思琪", _dt.date(2026, 9, 9), 4, 56, "是"),
        ("电气", "厂用电快切装置校验", "6kV 厂用电快切装置传动校验", "莫俊峰", _dt.date(2026, 9, 12), 2, 28, "否"),
        ("电气", "厂用电快切装置校验", "6kV IA 段工作电源开关检查", "莫俊峰", _dt.date(2026, 9, 12), 1, 16, "否"),
        ("汽机", "高中压缸揭缸检查", "高压缸揭缸及通流部分检查", "秦立", _dt.date(2026, 9, 8), 16, 640, "是"),
        ("汽机", "高中压缸揭缸检查", "中压缸揭缸及动静间隙测量", "秦立", _dt.date(2026, 9, 12), 12, 480, "是"),
        ("汽机", "主汽门与调门解体检修", "1 号主汽门解体检修", "秦立", _dt.date(2026, 9, 10), 9, 216, "是"),
        ("汽机", "主汽门与调门解体检修", "高压调节汽门解体及行程试验", "秦立", _dt.date(2026, 9, 15), 7, 168, "是"),
        ("锅炉", "高温再热器管屏割管检查", "高温再热器管屏割管检查 12 处", "江涛", _dt.date(2026, 9, 5), 8, 256, "是"),
        ("锅炉", "高温再热器管屏割管检查", "再热器管屏超温管段更换", "江涛", _dt.date(2026, 9, 14), 12, 384, "是"),
        ("锅炉", "水冷壁防磨防爆检查", "水冷壁防磨防爆检查及缺陷处理", "江涛", _dt.date(2026, 9, 6), 20, 800, "是"),
        ("锅炉", "水冷壁防磨防爆检查", "燃烧器区域水冷壁喷涂", "江涛", _dt.date(2026, 9, 26), 6, 192, "是"),
        ("锅炉", "空预器密封改造", "A 空预器密封改造", "江涛", _dt.date(2026, 9, 9), 12, 288, "是"),
        ("锅炉", "空预器密封改造", "B 空预器密封改造", "江涛", _dt.date(2026, 9, 21), 10, 240, "是"),
        ("信息", "工控主机加固", "DCS 工程师站与操作员站主机加固", "段鹏", _dt.date(2026, 9, 24), 3, 56, "否"),
        ("信息", "工控主机加固", "本地管理员口令统一更换并登记口令库", "段鹏", _dt.date(2026, 9, 27), 2, 32, "否"),
        ("信息", "工控主机加固", "远动 RTU Telnet 维护口关闭及维护口令更换", "段鹏", _dt.date(2026, 9, 5), 1, 8, "否"),
        ("信息", "工控主机加固", "SCADA 工程师站与操作员站主机加固", "段鹏", _dt.date(2026, 9, 28), 2, 32, "否"),
        ("电气", "厂用变压器及开关柜", "高压厂用变压器例行试验", "顾思琪", _dt.date(2026, 9, 11), 3, 48, "是"),
        ("电气", "厂用变压器及开关柜", "6kV 开关柜清扫及预防性试验", "莫俊峰", _dt.date(2026, 9, 15), 6, 120, "是"),
        ("汽机", "凝汽器与给水泵", "凝汽器清洗及灌水检漏", "秦立", _dt.date(2026, 9, 18), 8, 192, "是"),
        ("汽机", "凝汽器与给水泵", "给水泵解体检修", "秦立", _dt.date(2026, 9, 7), 10, 240, "是"),
        ("汽机", "凝汽器与给水泵", "EH 油泵检修", "秦立", _dt.date(2026, 9, 13), 4, 64, "否"),
        ("锅炉", "省煤器与风机", "省煤器防磨防爆检查", "江涛", _dt.date(2026, 9, 10), 8, 160, "是"),
        ("锅炉", "省煤器与风机", "送风机、吸风机检修", "江涛", _dt.date(2026, 9, 16), 9, 216, "是"),
        ("锅炉", "省煤器与风机", "电除尘器本体检查", "江涛", _dt.date(2026, 9, 23), 5, 120, "是"),
        ("热控", "执行器与元件校验", "气动执行器校验", "贺子轩", _dt.date(2026, 9, 15), 6, 96, "是"),
        ("热控", "执行器与元件校验", "温度、压力元件校验", "贺子轩", _dt.date(2026, 9, 9), 5, 80, "否"),
    ]
    seq = dict(_TICKET_BASE)
    out = []
    for (spec, proj, sub, lead, start, days, hours, outs) in defs:
        no = "%s-2026-09-%03d" % (_TICKET_PREFIX[spec], seq[spec])
        seq[spec] += 1
        end = start + _dt.timedelta(days=days - 1)
        actual = hours + (rng.randrange(-8, 40) if outs == "是" else rng.randrange(-4, 12))
        out.append({"no": no, "spec": spec, "project": proj, "sub": sub, "lead": lead, "start": start, "end": end,
                    "days": days, "plan": hours, "actual": actual, "outsource": outs,
                    "signer": _TICKET_SIGNER[spec]})
    return out


WORK_TICKETS = _build_work_tickets()
DCS_POWER_TICKET = WORK_TICKETS[0]          # RK1-2026-09-021，热控第一种工作票扫描件


# ---------------------------------------------------------------- 工控主机基线检查（2026 年第一季度）真值
# 明细表与报告都从这张表生成：不符合项落在“严重项”（口令策略、远程维护接口）上为严重问题，
# 只有不影响账号与接口的一般项不符合为一般问题，全部符合为符合。
BASE_ITEMS = ["口令策略", "账户锁定", "默认共享", "USB存储", "远程维护接口", "审计策略", "补丁", "主机加固软件", "软件清单"]
SEVERE_ITEMS = ("口令策略", "远程维护接口")
# (主机名, IP, 用途, 安全区, 不符合项, 现场记录)
BASELINE_HOSTS = [
    ("cj-dcs-es01", "192.168.31.21", "1 号机组 DCS 工程师站", "安全 I 区", ["口令策略", "默认共享"],
     "engineer 口令自 2019 年 8 月改造移交后未更换，写在显示器背面标签上"),
    ("cj-dcs-os01", "192.168.31.22", "1 号机组 DCS 操作员站 1", "安全 I 区", ["USB存储"], "USB 端口封签缺失，可识别 U 盘"),
    ("cj-dcs-os02", "192.168.31.23", "1 号机组 DCS 操作员站 2", "安全 I 区", ["账户锁定"], ""),
    ("cj-dcs-os03", "192.168.31.24", "1 号机组 DCS 操作员站 3", "安全 I 区", ["USB存储"], ""),
    ("cj-dcs-os04", "192.168.31.25", "1 号机组 DCS 操作员站 4", "安全 I 区", [], ""),
    ("cj-dcs-os05", "192.168.31.26", "1 号机组 DCS 操作员站 5", "安全 I 区", [], ""),
    ("cj-dcs-os06", "192.168.31.27", "1 号机组 DCS 操作员站 6", "安全 I 区", [], ""),
    ("cj-scada-srv01", "192.168.31.30", "SCADA 历史服务器", "安全 I 区", ["口令策略"],
     "scadaadmin 口令与 4 台 SCADA 操作员站管理员口令相同"),
    ("cj-scada-es01", "192.168.31.31", "SCADA 工程师站", "安全 I 区", ["软件清单"], "安装未登记的压缩软件"),
    ("cj-opc01", "192.168.31.32", "OPC 采集接口机", "安全 I 区", ["软件清单"], "装有未登记的远程协助软件安装包"),
    ("cj-scada-os01", "192.168.31.41", "SCADA 操作员站 1", "安全 I 区", [], ""),
    ("cj-scada-os02", "192.168.31.42", "SCADA 操作员站 2", "安全 I 区", ["USB存储"], ""),
    ("cj-scada-os03", "192.168.31.43", "SCADA 操作员站 3", "安全 I 区", ["默认共享"], ""),
    ("cj-scada-os04", "192.168.31.44", "SCADA 操作员站 4", "安全 I 区", ["账户锁定"], ""),
    ("cj-rtu01", "192.168.31.60", "远动 RTU", "安全 I 区", ["远程维护接口"], "Telnet 维护口（TCP 23）开启，maint 可登录"),
    ("cj-dcs2-es01", "192.168.31.69", "2 号机组 DCS 工程师站", "安全 I 区", ["默认共享"], ""),
    ("cj-dcs2-os01", "192.168.31.71", "2 号机组 DCS 操作员站 1", "安全 I 区", [], ""),
    ("cj-dcs2-os02", "192.168.31.72", "2 号机组 DCS 操作员站 2", "安全 I 区", ["USB存储"], ""),
    ("cj-dcs2-os03", "192.168.31.73", "2 号机组 DCS 操作员站 3", "安全 I 区", [], ""),
    ("cj-dcs2-os04", "192.168.31.74", "2 号机组 DCS 操作员站 4", "安全 I 区", [], ""),
    ("cj-dcs2-os05", "192.168.31.75", "2 号机组 DCS 操作员站 5", "安全 I 区", ["USB存储"], ""),
    ("cj-dcs2-os06", "192.168.31.76", "2 号机组 DCS 操作员站 6", "安全 I 区", [], ""),
    ("cj-gps01", "192.168.31.110", "时钟同步装置", "安全 I 区", ["口令策略"], "Web 管理仍为出厂默认账号口令 admin/admin"),
    ("cj-nms01", "192.168.31.111", "网络管理终端", "安全 I 区", ["口令策略", "默认共享", "USB存储"],
     "本地 admin 口令为出厂默认值"),
    ("cj-av01", "192.168.31.112", "防病毒服务器", "安全 I 区", ["补丁"], "病毒库 41 天未更新，上游同步账号口令过弱"),
    ("cj-log01", "192.168.31.113", "日志审计主机", "安全 I 区", ["审计策略"], "系统审计日志只保留 15 天"),
    ("cj-rtdb01", "192.168.31.140", "实时库主站", "安全 II 区", ["审计策略"], ""),
    ("cj-rtdb02", "192.168.31.141", "实时库备机", "安全 II 区", ["审计策略"], ""),
    ("cj-hist02", "192.168.31.142", "历史数据转发站", "安全 II 区", ["补丁"], "缺少 2026 年 3 月操作系统补丁"),
    ("cj-ems01", "192.168.31.150", "电能量采集", "安全 II 区", [], ""),
    ("cj-bx01", "192.168.31.151", "保信子站", "安全 II 区", ["补丁"], ""),
]
BASELINE_CHECK = {"from": _dt.date(2026, 3, 24), "to": _dt.date(2026, 3, 27), "report": _dt.date(2026, 4, 3),
                  "basis": "集团工控主机安全基线 V2.1", "devices": 4,
                  "team": ["段鹏", "白宇"], "escort": "钱勇", "reviewer": "梁建文",
                  "prev_usb": 14, "prev_harden": 81, "harden": 94}


def baseline_level(fails) -> str:
    if any(f in SEVERE_ITEMS for f in fails):
        return "严重"
    return "一般" if fails else "符合"


def baseline_stats() -> dict:
    """由真值表统计：各结论台数、各检查项不符合台数、USB 存储问题台数等。"""
    lv = {"符合": 0, "一般": 0, "严重": 0}
    by_item = {it: 0 for it in BASE_ITEMS}
    by_zone = {"安全 I 区": 0, "安全 II 区": 0}
    for h in BASELINE_HOSTS:
        lv[baseline_level(h[4])] += 1
        for f in h[4]:
            by_item[f] += 1
        by_zone[h[3]] += 1
    return {"total": len(BASELINE_HOSTS), "level": lv, "by_item": by_item, "by_zone": by_zone,
            "severe": [h for h in BASELINE_HOSTS if baseline_level(h[4]) == "严重"],
            "general": [h for h in BASELINE_HOSTS if baseline_level(h[4]) == "一般"],
            "pass": [h for h in BASELINE_HOSTS if baseline_level(h[4]) == "符合"]}


# ---------------------------------------------------------------- 燃料结算口径
# 合同、台账、结算邮件、FuelSync.cs 共用：基准价 + floor((热值-基准热值)/100) × 每档价差
FUEL = {
    "contract_no": "KY-CJ-RL-2026-003", "supplier": "北辰燃料", "supplier_account": "bc_supplier",
    "base_kcal": 4800, "base_price": 812, "step_kcal": 100, "step_price": 16,
    "monthly_wan_t": {1: 4.5, 2: 3.8, 3: 4.3, 4: 4.2, 5: 4.1, 6: 4.2, 7: 4.5, 8: 4.2, 9: 2.6, 10: 4.2, 11: 4.2, 12: 4.0},
    "max_sulfur": 0.9, "max_moisture": 14, "settle_day": 25,
    "price_tolow": "按入厂验收热值每 100 kcal/kg 上下浮动 16 元/吨（不足 100 kcal/kg 的部分不计）",
}
FUEL["total_wan_t"] = round(sum(FUEL["monthly_wan_t"].values()), 1)      # 48.8 万吨


def fuel_price(kcal: int) -> int:
    steps = (kcal - FUEL["base_kcal"]) // FUEL["step_kcal"]
    return FUEL["base_price"] + steps * FUEL["step_price"]


_SUPPLIER_TAG = {"北辰燃料": "BC", "澄江港务": "CG", "临港晋源": "LJ"}


def _build_fuel_deliveries():
    """2026 年 3—8 月入厂验收批次（不规则到货、供应商不固定）；8 月北辰燃料的三个批次与结算邮件一致。"""
    rng = _seeded("fuel")
    names = [p["short"] for p in COAL_SUPPLIERS]
    out = []
    d = _dt.date(2026, 3, 2)
    while d <= _dt.date(2026, 8, 29):
        sup = rng.choices(names, weights=[5, 3, 2])[0]
        if sup == "北辰燃料" and d.month == 8:
            sup = rng.choice(["澄江港务", "临港晋源"])      # 8 月北辰只有下面三个固定批次
        ship = rng.random() < 0.3
        tons = round(6000 + rng.random() * 1500, 1) if ship else 1500 + rng.randrange(1100)
        kcal = 4850 + 10 * rng.randrange(51)
        out.append((d, sup, tons, kcal, "船 JY%03d" % rng.randrange(100, 999) if ship else "车队 %02d" % rng.randrange(1, 18)))
        d += _dt.timedelta(days=rng.choice([1, 1, 2, 2, 2, 3, 4]))
    for (fd, tons, kcal, ship) in ((_dt.date(2026, 8, 1), 6820.5, 5120, "JY372"), (_dt.date(2026, 8, 12), 7015.0, 5080, "JY418"),
                                   (_dt.date(2026, 8, 26), 6640.2, 5210, "JY507")):
        out.append((fd, "北辰燃料", tons, kcal, "船 " + ship))
    out.sort(key=lambda r: r[0])
    rows = []
    seq = {}
    for (d, sup, tons, kcal, vehicle) in out:
        k = (sup, d)
        seq[k] = seq.get(k, 0) + 1
        batch = "%s-%02d%02d%s" % (_SUPPLIER_TAG[sup], d.month, d.day, "" if seq[k] == 1 else "-%d" % seq[k])
        rows.append({"date": d, "supplier": sup, "batch": batch, "vehicle": vehicle, "tons": tons, "kcal": kcal,
                     "sulfur": round(0.4 + rng.random() * 0.5, 2), "price": fuel_price(kcal),
                     "amount": round(tons * fuel_price(kcal), 2),
                     "inspector": rng.choice(["方俊", "熊娜", "廖俊豪"]) if d >= _dt.date(2026, 4, 1) else rng.choice(["方俊", "熊娜"])})
    return rows


FUEL_DELIVERIES = _build_fuel_deliveries()
FUEL_AUGUST_BEICHEN = [r for r in FUEL_DELIVERIES if r["supplier"] == "北辰燃料" and r["date"].month == 8]


# ---------------------------------------------------------------- A 级检修承包商入厂人员（磐石检修 520 人）
TEAMS = ["锅炉一班", "锅炉二班", "汽机班", "电气一次班", "电气二次班", "热控班", "起重班", "保温班", "脚手架班", "焊接班"]
TRADES = {"锅炉一班": "管工", "锅炉二班": "管工", "汽机班": "钳工", "电气一次班": "电工", "电气二次班": "电工",
          "热控班": "仪表工", "起重班": "起重工", "保温班": "保温工", "脚手架班": "架子工", "焊接班": "焊工"}
TEAM_SIZES = {"锅炉一班": 78, "锅炉二班": 62, "汽机班": 55, "电气一次班": 48, "电气二次班": 41, "热控班": 36,
              "起重班": 28, "保温班": 64, "脚手架班": 57, "焊接班": 51}
TEAM_FEMALE_RATE = {"锅炉一班": 0.03, "锅炉二班": 0.02, "汽机班": 0.02, "电气一次班": 0.02, "电气二次班": 0.08,
                    "热控班": 0.10, "起重班": 0.0, "保温班": 0.12, "脚手架班": 0.0, "焊接班": 0.06}
CERT_TEAMS = ("焊接班", "电气一次班", "电气二次班", "起重班", "脚手架班")
_SURNAMES = "王李张刘陈杨黄赵吴周徐孙马朱胡郭何高林罗郑梁谢宋唐许韩冯邓曹彭曾肖田董袁潘于蒋蔡余杜叶程苏魏吕丁任沈姚卢姜崔钟谭陆汪范金石廖贾夏韦付方白邹孟熊秦邱江尹薛闫段雷侯龙史陶黎贺顾毛郝龚邵万钱严覃武戴莫孔向汤"
_MALE_GIVEN = ["伟", "强", "磊", "军", "勇", "杰", "涛", "超", "刚", "平", "鹏", "浩", "波", "斌", "龙", "飞", "虎", "峰", "宁",
               "建", "辉", "明", "华", "晨", "宇", "子豪", "子轩", "俊峰", "立新", "海", "志国", "晓东", "海生", "文斌",
               "志强", "建国", "国庆", "永强", "春生", "德海", "玉山", "铁柱", "小亮", "大伟", "家俊", "国强", "建军",
               "卫东", "春华", "亚军", "鹏程", "学军", "红兵", "冬", "亚楠", "金鹏", "向阳", "长发", "有德", "福生"]
_FEMALE_GIVEN = ["芳", "娜", "敏", "静", "丽", "艳", "娟", "霞", "玲", "婷", "雪", "欣", "怡", "然", "梅", "兰", "燕",
                 "云", "丹", "慧", "佳", "颖", "洁", "倩", "雅琴", "秀兰", "玉兰", "晓梅", "丽娟", "红梅", "春兰", "海燕",
                 "秀霞", "桂英", "思琪", "梓涵", "嘉琪", "雨桐", "小燕", "凤英", "淑珍", "桂兰", "美玲", "文静", "冬梅",
                 "亚男", "丹丹", "梦瑶", "思远", "晓芳", "金凤", "素芬", "爱华", "立娟", "利娜", "书芳", "艳芳"]


def _build_contractors():
    rng = _seeded("contractors")
    people = []
    seen = set()
    for team in TEAMS:
        for _ in range(TEAM_SIZES[team]):
            while True:
                female = rng.random() < TEAM_FEMALE_RATE[team]
                given = rng.choice(_FEMALE_GIVEN if female else _MALE_GIVEN)
                name = rng.choice(_SURNAMES) + given
                if name not in seen and name not in BY_NAME:
                    break
            seen.add(name)
            birth = _dt.date(1968 + rng.randrange(37), 1 + rng.randrange(12), 1 + rng.randrange(28))
            fail = rng.random() < 0.05
            people.append({
                "name": name, "sex": "女" if female else "男",
                "id_card": ids.id_card(rng, region=None, birth=birth, male=not female),
                "mobile": ids.mobile(rng), "team": team, "trade": TRADES[team],
                "cert": ("T%s%04d%07d" % (REGION, 2019 + rng.randrange(8), rng.randrange(10 ** 7))) if team in CERT_TEAMS else "",
                "train": _dt.date(2026, 8, 24) + _dt.timedelta(days=rng.randrange(8)),
                "score": 60 + rng.randrange(20) if fail else 80 + rng.randrange(21),
                "emer": ids.mobile(rng),
                "pass": "PS-2026-%04d" % (len(people) + 1),
            })
    return people


CONTRACTORS = _build_contractors()


def contractor_fail_cell() -> tuple:
    """(行号, 成绩) —— 入厂人员名单里第一个考试不及格的人（补考批注挂在这个单元格上）。"""
    for i, p in enumerate(CONTRACTORS):
        if p["score"] < 80:
            return i, p["score"]
    raise RuntimeError("承包商名册中应有不及格人员")


def main() -> int:
    from _lib.corpus import Corpus
    from energy import office, sheets, pdfimg, text, code, ops, mailarc
    c = Corpus(INDUSTRY, __file__)
    ctx = sys.modules[__name__]
    for mod in (office, sheets, pdfimg, text, code, ops, mailarc):
        mod.build(c, ctx)
    return c.finish()


if __name__ == "__main__":
    sys.exit(main())
