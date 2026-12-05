"""九域通信（telecom）测试语料生成脚本。

运行：python testdata/generators/telecom.py      （从任何目录运行结果相同）
输出：testdata/corpus/telecom/ 下的全部文件与 manifest.json

本文件是单位画像：九域通信股份有限公司沧澜分公司（省级运营商分公司）的组织、人员、业务系统、网络、
外部合作方与共用口令。各类文件的生成代码按类别放在 testdata/generators/telecom/ 包里
（office、sheets、pdfimg、text、code、ops、mailarc），全部引用这里的画像，
同一主机、账号、口令在不同文件里保持一致。所有内容均为虚构。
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

INDUSTRY = "telecom"

# ======================================================================================== 单位画像
ORG = {
    "full": "九域通信股份有限公司",
    "short": "九域通信",
    "en": "Jiuyu Telecom Co., Ltd.",
    "domain": "jiuyu-telecom.example",
    "branch": "九域通信股份有限公司沧澜分公司",      # 省级分公司（固网、移动、IDC 全业务）
    "branch_short": "沧澜分公司",
    "addr": "沧澜市高新区信通路 66 号通信枢纽楼",
    "ad_domain": "JIUYU",
    "ad_fqdn": "corp.jiuyu-telecom.example",
    "asn": 64512,                                # 城域网 BGP 自治域（私有 ASN）
    "hotline": "10019",                          # 虚构客服热线
}
D = ORG["domain"]
MGMT = "mgmt." + D                               # 管理网内部域

DEPARTMENTS = [
    {"name": "网络运维中心", "code": "WYZX", "head": "杜国梁"},
    {"name": "IT 支撑中心", "code": "ITZC", "head": "沈立群"},
    {"name": "政企事业部", "code": "ZQSY", "head": "范志伟"},
    {"name": "客户服务中心", "code": "KFZX", "head": "尚美玲"},
    {"name": "网络安全部", "code": "WLAQ", "head": "鲁海涛"},
    {"name": "IDC 事业部", "code": "IDC", "head": "袁振华"},
    {"name": "市场部", "code": "SCB", "head": "蒲雪晴"},
    {"name": "综合部", "code": "ZHB", "head": "柏淑珍"},
    {"name": "无线网络优化中心", "code": "WXYH", "head": "霍振东"},
]

_STAFF = [
    ("杜国梁", "du.guoliang", "网络运维中心", "主任"),
    ("卫宸浩", "wei.chenhao", "网络运维中心", "核心网维护工程师"),
    ("苏婉清", "su.wanqing", "网络运维中心", "IP 承载网工程师"),
    ("程子昂", "cheng.ziang", "网络运维中心", "宽带接入工程师"),
    ("潘振宇", "pan.zhenyu", "网络运维中心", "OMC 网管管理员"),
    ("冯雅琴", "feng.yaqin", "网络运维中心", "网管值班长"),
    ("蔡明轩", "cai.mingxuan", "网络运维中心", "网管值班员"),
    ("魏一鸣", "wei.yiming", "网络运维中心", "DNS 工程师"),
    ("沈立群", "shen.liqun", "IT 支撑中心", "主任"),
    ("费俊岭", "fei.junling", "IT 支撑中心", "计费数据库管理员"),
    ("许佳宁", "xu.jianing", "IT 支撑中心", "CRM 应用工程师"),
    ("曹文博", "cao.wenbo", "IT 支撑中心", "AAA 平台管理员"),
    ("柯砚青", "ke.yanqing", "IT 支撑中心", "短信网关工程师"),
    ("陆欣妍", "lu.xinyan", "IT 支撑中心", "营业厅应用开发"),
    ("韩旭", "han.xu", "IT 支撑中心", "系统管理员"),
    ("彭晓峰", "peng.xiaofeng", "IT 支撑中心", "ITSM 管理员"),
    ("范志伟", "fan.zhiwei", "政企事业部", "总经理"),
    ("戚丽娜", "qi.lina", "政企事业部", "大客户经理"),
    ("齐浩然", "qi.haoran", "政企事业部", "专线售前工程师"),
    ("邓秋月", "deng.qiuyue", "政企事业部", "项目经理"),
    ("尚美玲", "shang.meiling", "客户服务中心", "主任"),
    ("柳青", "liu.qing", "客户服务中心", "投诉处理专员"),
    ("阮佳怡", "ruan.jiayi", "客户服务中心", "高新营业厅店长"),
    ("金晨曦", "jin.chenxi", "客户服务中心", "营业员"),
    ("温晓光", "wen.xiaoguang", "客户服务中心", "实名制稽核专员"),
    ("鲁海涛", "lu.haitao", "网络安全部", "部长"),
    ("祁梦瑶", "qi.mengyao", "网络安全部", "安全运营工程师"),
    ("关志强", "guan.zhiqiang", "网络安全部", "漏洞管理工程师"),
    ("庞宇", "pang.yu", "网络安全部", "等保合规专员"),
    ("葛天宇", "ge.tianyu", "网络安全部", "信令安全分析师"),
    ("袁振华", "yuan.zhenhua", "IDC 事业部", "总经理"),
    ("欧阳晨", "ouyang.chen", "IDC 事业部", "机房运维主管"),
    ("骆嘉伟", "luo.jiawei", "IDC 事业部", "机房值班工程师"),
    ("景小雨", "jing.xiaoyu", "IDC 事业部", "资源管理专员"),
    ("狄飞", "di.fei", "IDC 事业部", "CDN 运维工程师"),
    ("蒲雪晴", "pu.xueqing", "市场部", "部长"),
    ("窦志刚", "dou.zhigang", "市场部", "套餐产品经理"),
    ("车怡然", "che.yiran", "市场部", "渠道经理"),
    ("柏淑珍", "bai.shuzhen", "综合部", "部长"),
    ("冉静姝", "ran.jingshu", "综合部", "人事专员"),
    ("季文涛", "ji.wentao", "综合部", "行政后勤主管"),
    ("廉雨檬", "lian.yumeng", "综合部", "档案管理员"),
    ("储建平", "chu.jianping", "综合部", "财务主管"),
    ("霍振东", "huo.zhendong", "无线网络优化中心", "主任"),
    ("卓雅", "zhuo.ya", "无线网络优化中心", "无线优化工程师"),
    ("邢立", "xing.li", "无线网络优化中心", "基站代维管理"),
]


def _build_staff():
    rng = random.Random("%s/portrait/staff" % INDUSTRY)
    out = []
    for i, (name, acct, dept, title) in enumerate(_STAFF):
        out.append({"name": name, "account": acct, "dept": dept, "title": title,
                    "emp_id": "JY%06d" % (310452 + i * 29), "mobile": ids.mobile(rng),
                    "email": "%s@%s" % (acct, D), "id_card": ids.id_card(rng),
                    "ext": "0739-%d" % (86120100 + i * 7)})
    return out


STAFF = _build_staff()
BY_NAME = {s["name"]: s for s in STAFF}


def person(name: str) -> dict:
    return BY_NAME[name]


# ------------------------------------------------------------------ 营业员表
# 全分公司营业厅营业员 / 店长的统一名单（工号—姓名—厅店）。所有文件（CRM 导出、稽核抽样、
# 违规通报、入网协议、抓包）里的营业员工号都从这张表取，保证一个工号只对应一个人、一个厅店。
_HALL_SPECS = [
    # (厅店, 渠道类型, 厅店代码, 店长数, 营业员数)
    ("高新区信通路营业厅", "自有厅", "GX01", 1, 6),
    ("老城区解放路营业厅", "自有厅", "LG02", 1, 6),
    ("开发区科创营业厅", "自有厅", "KH03", 1, 5),
    ("滨湖新城营业厅", "自有厅", "BH04", 1, 5),
    ("城东万达营业厅", "合作厅", "DW05", 1, 5),
    ("沧澜大学校园营业厅", "校园厅", "DX06", 1, 4),
    ("火车站便民营业厅", "合作厅", "CZ07", 1, 4),
    ("临江县城营业厅", "自有厅", "LJ08", 1, 5),
    ("青川镇授权代理点", "代理商", "QC09", 1, 3),
    ("南湾工业园代理点", "代理商", "NW10", 1, 3),
]
_OP_NAMED = {("高新区信通路营业厅", "店长"): "阮佳怡",          # 入网协议扫描件、补换卡登记、抓包里出现
             ("老城区解放路营业厅", "营业员"): "金晨曦"}        # 补换卡登记表登记人


def _build_operators():
    rng = random.Random("%s/portrait/operators" % INDUSTRY)
    seen = set(s["name"] for s in STAFF) | set(_OP_NAMED.values())
    out, idx = [], 0
    specs = _HALL_SPECS + [("高新区信通路营业厅", "自有厅", "GX01", 0, 6)]   # 9 月新入职 6 人（域账号 yy2156 起）
    for hall, channel, code, n_chief, n_clerk in specs:
        for role, n in (("店长", n_chief), ("营业员", n_clerk)):
            for _ in range(n):
                key = (hall, role)
                if key in _OP_NAMED:
                    name = _OP_NAMED.pop(key)
                    s = BY_NAME.get(name)
                    mobile, id_card = (s["mobile"], s["id_card"]) if s else (ids.mobile(rng), ids.id_card(rng))
                else:
                    name = ids.person_name(rng)
                    while name in seen:
                        name = ids.person_name(rng)
                    seen.add(name)
                    mobile, id_card = ids.mobile(rng), ids.id_card(rng)
                out.append({"op_id": "YY%04d" % (2100 + idx), "login": "yy%04d" % (2100 + idx), "name": name,
                            "hall": hall, "hall_code": code, "channel": channel, "role": role,
                            "mobile": mobile, "id_card": id_card})
                idx += 1
    return out


OPERATORS = _build_operators()
BY_OP_ID = {o["op_id"]: o for o in OPERATORS}


def op_by_id(op_id: str) -> dict:
    return BY_OP_ID[op_id]


def op_of_hall(hall: str, role: str) -> dict:
    for o in OPERATORS:
        if o["hall"] == hall and o["role"] == role:
            return o
    raise KeyError((hall, role))


# 营业厅 App 自建对象存储（头像与实名照片中转桶），ak/sk 全行业只用这一对
_ak, _sk = ids.huawei_keys(random.Random("%s/portrait/objstore" % INDUSTRY))
OBJSTORE = {"endpoint": "https://obj." + D, "bucket": "jy-hall-avatar", "ak": _ak, "sk": _sk}


# 网络
NET = {
    "office": "10.131.0.0/16",          # IT 支撑网（办公、业务支撑系统）
    "server": "10.131.10.0/24",         # 基础服务（AD、堡垒机、DNS、日志）
    "boss": "10.131.20.0/24",           # BOSS / CRM / 实名制 / ITSM 应用与数据库
    "aaa": "10.131.30.0/24",            # AAA / RADIUS
    "sms": "10.131.40.0/24",            # 短信网关
    "idc": "10.131.50.0/24",            # IDC 资源管理与机房动环
    "cdn": "10.131.60.0/24",            # CDN 调度与回源
    "hall": "10.131.70.0/23",           # 营业厅终端
    "desktop": "10.131.100.0/22",
    "vpn_pool": "10.131.200.0/24",
    "mgmt": "172.22.0.0/16",            # 网元管理网（DCN）
    "loopback": "172.22.0.0/24",        # 设备管理地址 / Loopback
    "omc": "172.22.10.0/24",            # OMC 网管
    "core5g": "172.22.20.0/24",         # 5GC 网元 OAM
    "signal": "172.22.30.0/24",         # 信令监测探针与采集
    "bras_pool": "198.51.100.0/24",     # 宽带用户公网地址池（文档段）
    "idc_public": "203.0.113.64/26",    # IDC 客户公网段（文档段）
    "uplink": "203.0.113.0/30",         # 骨干上联互联
    "v6": "2001:db8:131::/48",
}

DEVICES = {
    "cr": {"name": "CL-CR-01", "ip": "172.22.0.1", "wan": "203.0.113.2", "peer": "203.0.113.1", "peer_as": 64500,
           "style": "cisco"},
    "bras": {"name": "CL-GX-BRAS-01", "ip": "172.22.0.11", "style": "huawei"},
    "agg": {"name": "CL-GX-AGG-SW01", "ip": "172.22.0.21", "style": "h3c"},
    "olt": {"name": "CL-GX-OLT-03", "ip": "172.22.0.33", "style": "huawei"},
    "idc_fw": {"name": "CL-IDC-FW01", "ip": "172.22.0.41", "wan": "203.0.113.66", "style": "fortigate"},
    "vpn": {"name": "CL-SSLVPN", "host": "vpn." + D, "ip": "203.0.113.10"},
    "tacacs": {"name": "tacacs01", "ip": "172.22.0.50"},
}

# 共用口令（多处出现，用来构造口令复用）
PW = {
    "boss": "Jy#Boss2023",          # BOSS 计费库应用账号 bill_app
    "crm": "Crm!Jy2024",            # CRM 应用库
    "radius": "Jy-Rad!Sec2022",     # BRAS ↔ RADIUS 共享密钥
    "radius_db": "RadDb#Jy88",      # RADIUS 后端 MySQL radius 账号
    "tacacs": "Tac+Jy@2021",        # 网络设备 TACACS+ 共享密钥
    "snmp_ro": "public",            # SNMP 默认只读团体名（弱）
    "snmp_rw": "Jy-NMS-rw2024",     # SNMP 读写团体名
    "net": "Jiuyu@123",             # 网络设备本地账号（弱，单位简称 + 123）
    "omc": "Omc@2024",              # OMC 网管客户端账号（弱）
    "vpn": "JyVpn@2025",            # SSL VPN 统一初始口令（弱）
    "ad": "Jy-AD#Adm!u7w",          # 域管理员（2026 年 6 月等保整改时更换）
    "sms": "Smgw#Sp2024",           # 短信网关 SMPP 账号
    "idc": "Idc!Jy2025rm",          # IDC 资源管理系统
    "itsm": "Itsm#Jy2024",          # ITSM 数据库
    "rnv": "Rnv@Jy#2023",           # 实名制核验平台数据库
    "sig": "Sig#Mon2022",           # 信令监测 ClickHouse
    "nf": "Nf#Core5g!21",           # 5GC 网元 OAM 管理员
    "hall": "Hall@2026",            # 营业厅终端本地管理员（弱）
    "bastion": "Bst#Jy2025!q",      # 堡垒机 sysadmin
}

SYSTEMS = [
    {"key": "billing", "name": "BOSS 计费系统", "host": "billing." + D, "ip": "10.131.20.11", "zone": "IT 支撑网",
     "db": "Oracle BILLDB", "admin": "bill_app", "pw": PW["boss"], "vendor": "翰云软件"},
    {"key": "crm", "name": "BOSS CRM 营业系统", "host": "crm." + D, "ip": "10.131.20.21", "zone": "IT 支撑网",
     "db": "Oracle CRMDB", "admin": "crm_app", "pw": PW["crm"], "vendor": "翰云软件"},
    {"key": "omc", "name": "无线与传输网管（OMC）", "host": "omc." + MGMT, "ip": "172.22.10.15", "zone": "管理网",
     "db": "OMC 性能库（PostgreSQL）", "admin": "omcadmin", "pw": PW["omc"], "vendor": "澄峰网络"},
    {"key": "5gc", "name": "5G 核心网网元管理（AMF/SMF/UPF）", "host": "5gc-oam." + MGMT, "ip": "172.22.20.10",
     "zone": "管理网", "db": "—", "admin": "nfadmin", "pw": PW["nf"], "vendor": "澄峰网络"},
    {"key": "dns", "name": "城域网 DNS 递归解析", "host": "dns01." + D, "ip": "10.131.10.53", "zone": "IT 支撑网",
     "db": "BIND 9 递归集群 ×4", "admin": "dnsops", "pw": "Dns#Ops2023", "vendor": "—"},
    {"key": "aaa", "name": "AAA / RADIUS 认证计费平台", "host": "aaa01." + D, "ip": "10.131.30.10", "zone": "IT 支撑网",
     "db": "MySQL radius", "admin": "radius", "pw": PW["radius_db"], "vendor": "—"},
    {"key": "sms", "name": "短信网关（SMGW）", "host": "smgw." + D, "ip": "10.131.40.20", "zone": "IT 支撑网",
     "db": "MySQL smgw", "admin": "smgw_admin", "pw": PW["sms"], "vendor": "星迅短信（SP 接入）"},
    {"key": "idc", "name": "IDC 资源管理系统", "host": "idcrm." + D, "ip": "10.131.50.12", "zone": "IT 支撑网",
     "db": "PostgreSQL idcdb", "admin": "idc_admin", "pw": PW["idc"], "vendor": "—"},
    {"key": "cdn", "name": "CDN 调度与管理平台", "host": "cdn-mgr." + D, "ip": "10.131.60.10", "zone": "IT 支撑网",
     "db": "Redis + MySQL cdnmgr", "admin": "cdnops", "pw": "Cdn#Ops2025", "vendor": "—"},
    {"key": "itsm", "name": "ITSM 工单系统", "host": "itsm." + D, "ip": "10.131.20.40", "zone": "IT 支撑网",
     "db": "MySQL itsmdb", "admin": "itsm_app", "pw": PW["itsm"], "vendor": "—"},
    {"key": "rnv", "name": "实名制核验平台", "host": "rnv." + D, "ip": "10.131.20.50", "zone": "IT 支撑网",
     "db": "Oracle RNVDB", "admin": "rnv_app", "pw": PW["rnv"], "vendor": "翰云软件"},
    {"key": "tms", "name": "营业厅终端管理系统", "host": "tms." + D, "ip": "10.131.70.10", "zone": "营业厅网",
     "db": "SQL Server TMSDB", "admin": "tms_sa", "pw": "Tms#Sa2022", "vendor": "—"},
    {"key": "sig", "name": "信令监测系统", "host": "sigmon." + MGMT, "ip": "172.22.30.20", "zone": "管理网",
     "db": "ClickHouse sigdb", "admin": "sig_reader", "pw": PW["sig"], "vendor": "澄峰网络"},
    {"key": "ad", "name": "统一身份认证（AD 域）", "host": "dc01." + ORG["ad_fqdn"], "ip": "10.131.10.10",
     "zone": "IT 支撑网", "db": "—", "admin": "JIUYU\\Administrator", "pw": PW["ad"], "vendor": "—"},
    {"key": "bastion", "name": "运维堡垒机", "host": "bastion." + D, "ip": "10.131.10.20", "zone": "IT 支撑网",
     "db": "—", "admin": "sysadmin", "pw": PW["bastion"], "vendor": "—"},
]
SYS = {s["key"]: s for s in SYSTEMS}

VENDORS = [
    {"name": "澄峰网络设备有限公司", "short": "澄峰网络", "domain": "chengfeng-net.example",
     "role": "BRAS、OLT、5GC 网元与 OMC 供货及维保", "contact": "邵启明", "mobile": "13817405562"},
    {"name": "翰云软件科技有限公司", "short": "翰云软件", "domain": "hanyun-soft.example",
     "role": "BOSS 计费、CRM、实名制核验平台开发与驻场维护", "contact": "黎书航", "mobile": "13626718843"},
    {"name": "星迅短信服务有限公司", "short": "星迅短信", "domain": "xingxun-sms.example",
     "role": "行业短信 SP，经 SMPP 接入短信网关", "contact": "吕晓彤", "mobile": "15921086637"},
    {"name": "恒睿信安科技有限公司", "short": "恒睿信安", "domain": "hengrui-infosec.example",
     "role": "等保测评与护网值守", "contact": "孟凡宇", "mobile": "18651220379"},
    {"name": "北枢云计算有限公司", "short": "北枢云", "domain": "beishu-cloud.example",
     "uscc": "9133010648DJB6BE0A",
     "role": "IDC 机柜托管客户、政企专线客户", "contact": "严卓", "mobile": "13770931148"},
    {"name": "远拓通信工程有限公司", "short": "远拓工程", "domain": "yuantuo-eng.example",
     "role": "光缆线路与基站代维", "contact": "单志国", "mobile": "13505162280"},
]
VENDOR = {v["short"]: v for v in VENDORS}

# 时间线：2026 年 3 月—11 月；10 月 17 日夜间高新区 BRAS 扩容割接，7 月城域网 DNS 故障，8 月护网行动
T0 = _dt.datetime(2026, 3, 2, 9, 0)


def main() -> int:
    from _lib.corpus import Corpus
    from telecom import office, sheets, pdfimg, text, code, ops, mailarc
    c = Corpus(INDUSTRY, __file__)
    ctx = sys.modules[__name__]
    for mod in (office, sheets, pdfimg, text, code, ops, mailarc):
        mod.build(c, ctx)
    return c.finish()


if __name__ == "__main__":
    sys.exit(main())
