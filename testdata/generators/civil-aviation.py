"""穹翼航空（civil-aviation）测试语料生成脚本。

运行：python testdata/generators/civil-aviation.py      （从任何目录运行结果相同）
输出：testdata/corpus/civil-aviation/ 下的全部文件与 manifest.json

本文件顶部是单位画像（组织、人员、业务系统、网络、机队、航点、外部合作方、共用口令），各类文件的生成代码
按类别放在 testdata/generators/civil-aviation/ 目录里（office、sheets、pdfimg、text、code、ops、mailarc）。
目录名含连字符不能直接 import，这里用 importlib 把它登记为包 civil_aviation 再导入。
全部内容为虚构：航点、机场、机型、注册号、航班号、人员、合作单位都是编出来的。
"""
from __future__ import annotations

import datetime as _dt
import importlib.util
import random
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "tools"))
sys.path.insert(0, str(HERE))

from fmtkit import ids  # noqa: E402

INDUSTRY = "civil-aviation"
PKG_DIR = HERE / "civil-aviation"
PKG_NAME = "civil_aviation"

# ======================================================================================== 单位画像
ORG = {
    "full": "穹翼航空股份有限公司",
    "short": "穹翼航空",
    "en": "Qiongyi Airlines Co., Ltd.",
    "domain": "qiongyi-air.example",
    "code2": "QY",                        # 虚构的航空公司二字代码
    "code3": "QYA",                       # 虚构的三字代码 / 呼号 QIONGYI
    "callsign": "QIONGYI",
    "hub": "澜州云栖国际机场",            # 主运营基地（虚构）
    "hub_code": "LZY",
    "addr": "澜州市云栖区航港大道 1 号穹翼航空运行基地",
    "ad_domain": "QIONGYI",
    "ad_fqdn": "corp.qiongyi-air.example",
}
D = ORG["domain"]

DEPARTMENTS = [
    {"name": "运行控制中心", "code": "YKZX", "head": "祁振华"},
    {"name": "机务工程部", "code": "JWGC", "head": "鲁国强"},
    {"name": "信息技术部", "code": "XXJS", "head": "冉思远"},
    {"name": "市场销售部", "code": "SCXS", "head": "宁可欣"},
    {"name": "地面服务部", "code": "DMFW", "head": "景春燕"},
    {"name": "安全监察部", "code": "AQJC", "head": "管振东"},
    {"name": "飞行部", "code": "FXB", "head": "杭建国"},
    {"name": "客舱服务部", "code": "KCFW", "head": "习美玲"},
    {"name": "货运部", "code": "HYB", "head": "鞠海涛"},
    {"name": "财务部", "code": "CWB", "head": "戚淑芬"},
    {"name": "综合管理部", "code": "ZHGL", "head": "涂晓光"},
]

_STAFF = [
    ("祁振华", "qi.zhenhua", "运行控制中心", "主任"),
    ("柏晓峰", "bai.xiaofeng", "运行控制中心", "签派员"),
    ("甘雨桐", "gan.yutong", "运行控制中心", "签派员"),
    ("车文博", "che.wenbo", "运行控制中心", "签派员"),
    ("卜嘉怡", "bu.jiayi", "运行控制中心", "航行情报员"),
    ("翟海川", "zhai.haichuan", "运行控制中心", "运行监控席"),
    ("商立群", "shang.liqun", "运行控制中心", "值班经理"),
    ("鲁国强", "lu.guoqiang", "机务工程部", "部长"),
    ("包俊杰", "bao.junjie", "机务工程部", "维修控制员"),
    ("阎振宇", "yan.zhenyu", "机务工程部", "航线放行人员"),
    ("喻婷婷", "yu.tingting", "机务工程部", "工程技术员"),
    ("裴志刚", "pei.zhigang", "机务工程部", "结构修理工程师"),
    ("舒雅", "shu.ya", "机务工程部", "航材计划员"),
    ("冉思远", "ran.siyuan", "信息技术部", "部长"),
    ("霍明", "huo.ming", "信息技术部", "网络安全工程师"),
    ("樊静怡", "fan.jingyi", "信息技术部", "系统管理员"),
    ("谭博文", "tan.bowen", "信息技术部", "数据库管理员"),
    ("苗宇航", "miao.yuhang", "信息技术部", "应用开发工程师"),
    ("康小雨", "kang.xiaoyu", "信息技术部", "桌面运维"),
    ("窦立伟", "dou.liwei", "信息技术部", "离港系统工程师"),
    ("解晴", "xie.qing", "信息技术部", "QAR 数据工程师"),
    ("宁可欣", "ning.kexin", "市场销售部", "部长"),
    ("简宏", "jian.hong", "市场销售部", "收益管理专员"),
    ("符雪莹", "fu.xueying", "市场销售部", "常旅客运营主管"),
    ("臧伟", "zang.wei", "市场销售部", "销售代理管理"),
    ("景春燕", "jing.chunyan", "地面服务部", "部长"),
    ("牛家豪", "niu.jiahao", "地面服务部", "值机主管"),
    ("迟丽娜", "chi.lina", "地面服务部", "行李查询员"),
    ("仇文斌", "qiu.wenbin", "地面服务部", "配载员"),
    ("邬敏", "wu.min", "地面服务部", "特殊旅客服务"),
    ("管振东", "guan.zhendong", "安全监察部", "部长"),
    ("栾欣", "luan.xin", "安全监察部", "安全监察员"),
    ("申立", "shen.li", "安全监察部", "质量审核员"),
    ("杭建国", "hang.jianguo", "飞行部", "部长（总飞行师）"),
    ("晏子豪", "yan.zihao", "飞行部", "机长"),
    ("沈慕白", "shen.mubai", "飞行部", "副驾驶"),
    ("蓝天佑", "lan.tianyou", "飞行部", "机长"),
    ("楚怡", "chu.yi", "飞行部", "机组排班员"),
    ("习美玲", "xi.meiling", "客舱服务部", "部长"),
    ("尚可", "shang.ke", "客舱服务部", "乘务长"),
    ("郁欢", "yu.huan", "客舱服务部", "乘务员"),
    ("鞠海涛", "ju.haitao", "货运部", "部长"),
    ("茅丽", "mao.li", "货运部", "货运配载员"),
    ("戚淑芬", "qi.shufen", "财务部", "部长"),
    ("冷佳", "leng.jia", "财务部", "会计"),
    ("巫娜", "wu.na", "财务部", "出纳"),
    ("涂晓光", "tu.xiaoguang", "综合管理部", "部长"),
    ("骆玉", "luo.yu", "综合管理部", "档案管理员"),
]


def _build_staff():
    rng = random.Random("%s/portrait/staff" % INDUSTRY)
    out = []
    for i, (name, acct, dept, title) in enumerate(_STAFF):
        out.append({"name": name, "account": acct, "dept": dept, "title": title,
                    "emp_id": "QY%06d" % (208031 + i * 53), "mobile": ids.mobile(rng),
                    "email": "%s@%s" % (acct, D), "id_card": ids.id_card(rng),
                    "ext": "0573-%d" % (6630100 + i * 17)})
    return out


STAFF = _build_staff()
BY_NAME = {s["name"]: s for s in STAFF}


def person(name: str) -> dict:
    return BY_NAME[name]


# 网络
NET = {
    "office": "10.101.0.0/16",
    "core": "10.101.0.0/24",
    "server": "10.101.10.0/24",          # 总部数据中心服务器
    "app": "10.101.20.0/24",             # 订座、常旅客、官网 App 等应用
    "soc": "10.101.30.0/24",             # 运控中心（签派、排班、ACARS）
    "mro": "10.101.40.0/24",             # 机务机库区（维修系统、航材、QAR 译码）
    "airport": "10.101.50.0/24",         # 机场接入区（离港前置、值机终端、地服）
    "kiosk": "10.101.52.0/24",           # 自助值机机与行李托运机
    "desktop": "10.101.100.0/22",
    "vpn_pool": "10.101.200.0/24",
    "internet": "203.0.113.32/28",       # 互联网出口
    "airport_wan": "198.51.100.64/28",   # 与机场集团网络互联
    "acars_wan": "192.0.2.128/27",       # 地空数据链服务商接入
}

DEVICES = {
    "core": {"name": "QY-HQ-CORE01", "ip": "10.101.0.1", "style": "huawei"},
    "fw_edge": {"name": "QY-FW-INET01", "ip": "10.101.0.254", "wan": "203.0.113.34", "style": "fortigate"},
    "apt_rtr": {"name": "LZY-APT-RTR01", "ip": "10.101.50.1", "wan": "198.51.100.66", "style": "cisco"},
    "hangar_sw": {"name": "LZY-HGR-SW01", "ip": "10.101.40.1", "style": "h3c"},
    "vpn": {"name": "QY-AVPN", "host": "avpn." + D, "ip": "203.0.113.40"},
}

# 共用口令（多处出现，用来构造口令复用）
PW = {
    "dcs": "Qy#Dcs2022",            # 离港前置机 / 前置库管理员
    "soc": "Soc#Ops2023",           # 运行控制系统应用账号
    "vpn": "QyVpn@2024",            # 机场 VPN 外委账号统一初始口令（弱：简称 + 年份）
    "net": "Qiongyi@123",           # 网络设备本地账号（弱）
    "ad": "Qy-AD#Vn7kR2m",          # 域管理员（2025 年 11 月更换，口令文本不带年份）
    "mro": "Mro!Qiongyi88",         # 机务维修系统数据库应用账号
    "ffp": "Ffp@2025qy",            # 常旅客数据库
    "crew": "Crew#Roster24",        # 机组排班系统
    "qar": "Qar$Decode2022",        # QAR 译码平台
    "pss": "Pss!Qiongyi2023",       # 订座与电子客票接口
    "kiosk": "kiosk123",            # 自助值机机维护口令（厂家默认，弱）
    "member": "Member$App2025",     # 官网与 App 后端
    "snmp_ro": "public",
    "snmp_rw": "Qy-RW-snmp2024",
}

SYSTEMS = [
    {"key": "dcs", "name": "离港系统接口（离港前置）", "host": "lzy-dcsfe01", "ip": "10.101.50.11", "zone": "机场接入区",
     "db": "Oracle DCSFE", "admin": "dcsadmin", "pw": PW["dcs"], "vendor": "云衡航信"},
    {"key": "pss", "name": "订座与电子客票系统", "host": "pss." + D, "ip": "10.101.20.11", "zone": "应用区",
     "db": "Oracle PSSDB", "admin": "pss_app", "pw": PW["pss"], "vendor": "云衡航信"},
    {"key": "soc", "name": "运行控制系统", "host": "soc." + D, "ip": "10.101.30.10", "zone": "运控区",
     "db": "PostgreSQL socdb", "admin": "soc_admin", "pw": PW["soc"], "vendor": "—"},
    {"key": "mro", "name": "机务维修系统", "host": "mro." + D, "ip": "10.101.40.10", "zone": "机务区",
     "db": "Oracle MROPRD", "admin": "mro_app", "pw": PW["mro"], "vendor": "翼维航空"},
    {"key": "qar", "name": "飞行品质监控（QAR 译码）", "host": "qar-dec01", "ip": "10.101.40.30", "zone": "机务区",
     "db": "SQL Server FOQA", "admin": "qaradmin", "pw": PW["qar"], "vendor": "星舟数据"},
    {"key": "ffp", "name": "常旅客系统", "host": "ffp." + D, "ip": "10.101.20.21", "zone": "应用区",
     "db": "MySQL ffpdb", "admin": "ffp_admin", "pw": PW["ffp"], "vendor": "—"},
    {"key": "bag", "name": "行李查询系统", "host": "baggage." + D, "ip": "10.101.20.31", "zone": "应用区",
     "db": "MySQL bagdb", "admin": "bag_admin", "pw": "Bag#Trace2024", "vendor": "云衡航信"},
    {"key": "crew", "name": "机组排班系统", "host": "crew." + D, "ip": "10.101.30.20", "zone": "运控区",
     "db": "PostgreSQL crewdb", "admin": "crew_admin", "pw": PW["crew"], "vendor": "—"},
    {"key": "gss", "name": "地服保障系统", "host": "gss." + D, "ip": "10.101.50.20", "zone": "机场接入区",
     "db": "MySQL gssdb", "admin": "gss_svc", "pw": "Gss@Ramp2025", "vendor": "云栖机场地服"},
    {"key": "parts", "name": "航材管理系统", "host": "parts." + D, "ip": "10.101.40.20", "zone": "机务区",
     "db": "Oracle PARTSDB", "admin": "parts_admin", "pw": "Parts#Qy2024", "vendor": "衡宇航材（接口）"},
    {"key": "avpn", "name": "机场 VPN 接入", "host": "avpn." + D, "ip": "203.0.113.40", "zone": "互联网边界",
     "db": "—", "admin": "vpnadmin", "pw": "AvpnAdm#2023", "vendor": "—"},
    {"key": "web", "name": "官网与 App 后端", "host": "api." + D, "ip": "10.101.20.40", "zone": "应用区",
     "db": "MySQL member", "admin": "member_svc", "pw": PW["member"], "vendor": "—"},
    {"key": "acars", "name": "ACARS 地空数据链网关", "host": "acars-gw01", "ip": "10.101.30.40", "zone": "运控区",
     "db": "—", "admin": "acarsop", "pw": "Acars#Gw2021", "vendor": "云程数据链"},
    {"key": "ad", "name": "统一身份认证（AD 域）", "host": "ad01." + ORG["ad_fqdn"], "ip": "10.101.10.10",
     "zone": "数据中心", "db": "—", "admin": "QIONGYI\\Administrator", "pw": PW["ad"], "vendor": "—"},
    {"key": "bastion", "name": "运维堡垒机", "host": "bastion." + D, "ip": "10.101.10.20", "zone": "数据中心",
     "db": "—", "admin": "sysadmin", "pw": "Jump#Qy2025!z", "vendor": "—"},
]
SYS = {s["key"]: s for s in SYSTEMS}

VENDORS = [
    {"name": "云衡航空信息服务有限公司", "short": "云衡航信", "domain": "yunheng-ais.example",
     "role": "订座、电子客票与离港系统托管及接口", "contact": "戴明轩", "mobile": "13816620417"},
    {"name": "翼维航空技术有限公司", "short": "翼维航空", "domain": "yiwei-aero.example",
     "role": "定检外委维修与机务维修系统实施", "contact": "卓文亮", "mobile": "13958821306"},
    {"name": "衡宇航材供应链有限公司", "short": "衡宇航材", "domain": "hengyu-parts.example",
     "role": "航材寄售、送修与 AOG 保障", "contact": "范秋实", "mobile": "15067330928"},
    {"name": "星舟数据科技有限公司", "short": "星舟数据", "domain": "xingzhou-data.example",
     "role": "QAR 数据译码与飞行品质分析", "contact": "叶知秋", "mobile": "18758312054"},
    {"name": "澜州云栖国际机场地面服务有限公司", "short": "云栖机场地服", "domain": "lzy-airport.example",
     "role": "机场地面代理、离港柜台与机场网络互联", "contact": "顾长风", "mobile": "13665719043"},
    {"name": "云程地空数据链有限公司", "short": "云程数据链", "domain": "yuncheng-datalink.example",
     "role": "ACARS 地空数据链与报文服务", "contact": "何望舒", "mobile": "17706825513"},
]
VENDOR = {v["short"]: v for v in VENDORS}

# 机队与航点（全部虚构）
FLEET = (["B-Q3%02d" % k for k in range(1, 25)] +            # 24 架窄体 NX320
         ["B-Q5%02d" % k for k in range(1, 7)])              # 6 架宽体 WX350
FLEET_TYPE = {r: ("NX320" if r.startswith("B-Q3") else "WX350") for r in FLEET}
AIRPORTS = [
    ("LZY", "澜州云栖"), ("CWU", "苍梧"), ("TZX", "汀州"), ("LYX", "鹭屿"), ("QXC", "栖霞川"),
    ("YLG", "云陵"), ("BMN", "北溟"), ("WJG", "望江"), ("JCH", "霁川"), ("HSE", "寒山"),
]
APT = dict(AIRPORTS)

# 文件内容的时间线：2026 年 3 月—11 月。7 月暑运与 7 月 18 日强对流大面积延误；8 月 B-Q306 在翼维航空做 C 检；
# 9 月 15 日离港前置机迁移割接；10 月 25 日冬春航季换季。
T0 = _dt.datetime(2026, 3, 2, 8, 0)


def _load_pkg():
    if PKG_NAME in sys.modules:
        return sys.modules[PKG_NAME]
    spec = importlib.util.spec_from_file_location(PKG_NAME, str(PKG_DIR / "__init__.py"),
                                                  submodule_search_locations=[str(PKG_DIR)])
    mod = importlib.util.module_from_spec(spec)
    sys.modules[PKG_NAME] = mod
    spec.loader.exec_module(mod)
    return mod


def main() -> int:
    from _lib.corpus import Corpus
    _load_pkg()
    import importlib
    names = ("office", "sheets", "pdfimg", "text", "code", "ops", "mailarc")
    mods = [importlib.import_module("%s.%s" % (PKG_NAME, n)) for n in names]
    c = Corpus(INDUSTRY, __file__)
    ctx = sys.modules[__name__]
    for mod in mods:
        mod.build(c, ctx)
    return c.finish()


if __name__ == "__main__":
    sys.exit(main())
