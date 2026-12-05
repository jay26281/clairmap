"""衡钧智能装备（manufacturing）测试语料生成脚本。

运行：python testdata/generators/manufacturing.py      （从任何目录运行结果相同）
输出：testdata/corpus/manufacturing/ 下的全部文件与 manifest.json

本文件顶部是单位画像：组织、人员、业务系统（MES、ERP、PLM、WMS、QMS、SRM、产线 SCADA 与 PLC、OPC UA 数采网关、
设备联网平台、机器视觉、能源管理、工业防火墙……）、网络、外部合作方、共用口令与时间线。各类文件的生成代码按类别放在
testdata/generators/manufacturing/ 包里（office、sheets、pdfimg、text、code、ops、mailarc），全部引用这里的画像，
同一主机、账号、口令在不同文件里保持一致。所有单位、人员、产品、系统均为虚构。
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

INDUSTRY = "manufacturing"

# ======================================================================================== 单位画像
ORG = {
    "full": "衡钧智能装备股份有限公司",
    "short": "衡钧装备",
    "en": "Hengjun Intelligent Equipment Co., Ltd.",
    "domain": "hengjun-equip.example",
    "base": "衡钧装备溧川总装基地",              # 主要生产基地：立式 / 卧式加工中心总装、机加、钣金喷涂
    "addr": "溧川市高新区精工路 166 号",
    "ad_domain": "HENGJUN",
    "ad_fqdn": "corp.hengjun-equip.example",
    "products": "HJ-VMC 系列立式加工中心、HJ-HMC 系列卧式加工中心、HJ-FMS 柔性制造单元",
}
D = ORG["domain"]

DEPARTMENTS = [
    {"name": "智能制造部", "code": "ZNZZ", "head": "祝明远"},
    {"name": "信息管理部", "code": "XXGL", "head": "卓文彬"},
    {"name": "工艺部", "code": "GY", "head": "葛建平"},
    {"name": "质量部", "code": "ZL", "head": "施美玲"},
    {"name": "采购部", "code": "CG", "head": "甄海涛"},
    {"name": "装配车间", "code": "ZPCJ", "head": "栾德胜"},
    {"name": "设备动力部", "code": "SBDL", "head": "季长青"},
    {"name": "研发中心", "code": "YFZX", "head": "宓立辰"},
    {"name": "机加车间", "code": "JJCJ", "head": "戚永强"},
    {"name": "财务部", "code": "CW", "head": "晏琳"},
    {"name": "人力行政部", "code": "RLXZ", "head": "毕文静"},
]

_STAFF = [
    ("祝明远", "zhu.mingyuan", "智能制造部", "部长"),
    ("闫晓峰", "yan.xiaofeng", "智能制造部", "MES 项目经理"),
    ("柏雨桐", "bai.yutong", "智能制造部", "数字化工程师"),
    ("牛振宇", "niu.zhenyu", "智能制造部", "OEE 分析工程师"),
    ("卓文彬", "zhuo.wenbin", "信息管理部", "部长"),
    ("甘立群", "gan.liqun", "信息管理部", "网络工程师"),
    ("涂小川", "tu.xiaochuan", "信息管理部", "系统管理员"),
    ("宁佳慧", "ning.jiahui", "信息管理部", "数据库管理员"),
    ("符浩然", "fu.haoran", "信息管理部", "应用开发工程师"),
    ("谭思远", "tan.siyuan", "信息管理部", "工控安全工程师"),
    ("储晓雯", "chu.xiaowen", "信息管理部", "桌面运维工程师"),
    ("葛建平", "ge.jianping", "工艺部", "部长"),
    ("翟志超", "zhai.zhichao", "工艺部", "装配工艺师"),
    ("隋丽娜", "sui.lina", "工艺部", "机加工艺师"),
    ("冉启航", "ran.qihang", "工艺部", "工艺 BOM 专员"),
    ("施美玲", "shi.meiling", "质量部", "部长"),
    ("庞国庆", "pang.guoqing", "质量部", "质量工程师"),
    ("苗欣妍", "miao.xinyan", "质量部", "计量与三坐标工程师"),
    ("鲍文杰", "bao.wenjie", "质量部", "来料检验员"),
    ("甄海涛", "zhen.haitao", "采购部", "部长"),
    ("霍玉婷", "huo.yuting", "采购部", "采购主管"),
    ("管思敏", "guan.simin", "采购部", "供应商质量工程师"),
    ("濮凯", "pu.kai", "采购部", "采购员"),
    ("栾德胜", "luan.desheng", "装配车间", "主任"),
    ("申国栋", "shen.guodong", "装配车间", "L1 立加线班长"),
    ("包志刚", "bao.zhigang", "装配车间", "L2 卧加线班长"),
    ("嵇春燕", "ji.chunyan", "装配车间", "整机调试技师"),
    ("尚伟", "shang.wei", "装配车间", "装配钳工"),
    ("仇乐", "qiu.le", "装配车间", "电气装调工"),
    ("季长青", "ji.changqing", "设备动力部", "部长"),
    ("阮俊杰", "ruan.junjie", "设备动力部", "电气工程师（PLC）"),
    ("应雪峰", "ying.xuefeng", "设备动力部", "设备维修工程师"),
    ("桑红霞", "sang.hongxia", "设备动力部", "备件管理员"),
    ("宓立辰", "mi.lichen", "研发中心", "主任"),
    ("欧阳清", "ouyang.qing", "研发中心", "结构设计工程师"),
    ("司马远航", "sima.yuanhang", "研发中心", "电气设计工程师"),
    ("伏晓东", "fu.xiaodong", "研发中心", "数控软件工程师"),
    ("戚永强", "qi.yongqiang", "机加车间", "主任"),
    ("闵晓刚", "min.xiaogang", "机加车间", "数控程序员"),
    ("晏琳", "yan.lin", "财务部", "部长"),
    ("洪雅芝", "hong.yazhi", "财务部", "成本会计"),
    ("郜敏", "gao.min", "财务部", "出纳"),
    ("毕文静", "bi.wenjing", "人力行政部", "部长"),
    ("寇丹", "kou.dan", "人力行政部", "人事专员"),
    ("寿立伟", "shou.liwei", "人力行政部", "行政主管"),
]


def _build_staff():
    rng = random.Random("%s/portrait/staff" % INDUSTRY)
    out = []
    for i, (name, acct, dept, title) in enumerate(_STAFF):
        out.append({"name": name, "account": acct, "dept": dept, "title": title,
                    "emp_id": "HJ%05d" % (20517 + i * 29), "mobile": ids.mobile(rng),
                    "email": "%s@%s" % (acct, D), "id_card": ids.id_card(rng),
                    "ext": "0519-8371%04d" % (2100 + i * 11)})
    return out


STAFF = _build_staff()
BY_NAME = {s["name"]: s for s in STAFF}


def person(name: str) -> dict:
    return BY_NAME[name]


# 网络：办公网 10.71.0.0/16，产线网 192.168.71.0/24（经工业防火墙与数采网关隔离）
NET = {
    "office": "10.71.0.0/16",
    "server": "10.71.10.0/24",          # 数据中心服务器（AD、堡垒机、文件服务器）
    "app": "10.71.20.0/24",             # 业务应用（MES、ERP、PLM、WMS、QMS）
    "iiot": "10.71.30.0/24",            # 数采与设备联网（OPC UA 网关办公侧、设备联网平台、能源管理）
    "dmz": "10.71.50.0/24",             # SRM 供应商门户等对外服务
    "desktop": "10.71.100.0/24",
    "wifi": "10.71.160.0/24",           # 车间无线（PDA、点检平板），与汇聚交换机 Vlanif160 的 /24 一致
    "vpn_pool": "10.71.200.0/24",
    "line": "192.168.71.0/24",          # 产线网
    "line_core": "192.168.71.0/27",     # 产线核心、SCADA、OPC UA 网关产线侧
    "l1": "192.168.71.32/27",           # L1 立式加工中心装配线 PLC / HMI
    "l2": "192.168.71.64/27",           # L2 卧式加工中心装配线：PLC .65、报工终端 .66-.77、拧紧轴 .90、HMI .81-.88
    "dnc": "192.168.71.96/27",          # 机加车间 DNC 与数控机床（JJ-CNC01 起依次 .101-.123）
    "vision": "192.168.71.128/27",      # 机器视觉与在线测量
    "otmgmt": "192.168.71.224/27",      # 工控运维区（工程师站、防火墙内侧）
    "internet": "203.0.113.16/28",      # 互联网出口
}

DEVICES = {
    "core": {"name": "HJ-CORE-SW01", "ip": "10.71.0.1", "style": "h3c"},
    "agg": {"name": "HJ-PLANT-AGG01", "ip": "10.71.30.1", "style": "huawei"},       # 车间汇聚（数采区）
    "line_sw": {"name": "HJ-LINE-SW01", "ip": "192.168.71.1", "style": "cisco"},    # 产线环网主交换机
    "fw_edge": {"name": "HJ-FW-EDGE01", "ip": "10.71.0.254", "wan": "203.0.113.18", "style": "fortigate"},
    "icsfw": {"name": "HJ-ICSFW-01", "ip": "192.168.71.254", "peer": "10.71.30.254"},  # 工业防火墙
    "vpn": {"name": "HJ-SSLVPN", "host": "vpn." + D, "ip": "203.0.113.21"},
}

PW = {
    "mes": "Mes#Hj2023!",           # MES 数据库与应用管理员
    "plm": "Plm@Hengjun22",         # PLM 数据库 / 文件库服务账号
    "opcua": "OpcUa#Line71",        # OPC UA 网关 collector 账号
    "eng": "HjLine#Eng2020",        # 产线工程师站 / SCADA 本地管理员
    "vpn": "Hengjun@2025",          # 远程维保 VPN（弱：单位拼音 + 年份）
    "net": "Hj@123456",             # 网络设备本地账号（弱）
    "ad": "Hj-AD#Root!2024",        # 域管理员
    "erp": "Erp#Hj2021db",          # ERP 数据库
    "wms": "Wms!Store88",           # WMS 数据库
    "srm": "Srm#Portal2026",        # SRM 门户运维账号
    "srm_init": "Hj123456",         # 供应商初始口令（弱）
    "iot": "Iot#Oee2025",           # 设备联网平台
    "qms": "Qms#Trace2024",         # QMS 质量追溯库
    "vision": "admin888",           # 视觉工位软件出厂口令（弱）
    "hmi": "Hmi2020",               # HMI 工程师级口令（弱）
    "ems": "Ems@Power2023",         # 能源管理系统
    "snmp_ro": "public",
    "snmp_rw": "Hj-SnmpRw#71",
}

SYSTEMS = [
    {"key": "mes", "name": "MES 制造执行系统", "host": "mes." + D, "ip": "10.71.20.11", "zone": "办公网应用区",
     "db": "Oracle MESPRD", "admin": "mes_admin", "pw": PW["mes"], "vendor": "朔方软件", "db_ip": "10.71.20.12"},
    {"key": "erp", "name": "ERP 系统", "host": "erp." + D, "ip": "10.71.20.10", "zone": "办公网应用区",
     "db": "Oracle ERPPRD", "admin": "erp_dba", "pw": PW["erp"], "vendor": "—"},
    {"key": "plm", "name": "PLM 产品数据管理系统", "host": "plm." + D, "ip": "10.71.20.20", "zone": "办公网应用区",
     "db": "SQL Server PLMDB", "admin": "plm_svc", "pw": PW["plm"], "vendor": "—"},
    {"key": "wms", "name": "WMS 仓储管理系统", "host": "wms." + D, "ip": "10.71.20.30", "zone": "办公网应用区",
     "db": "MySQL wmsdb", "admin": "wms_app", "pw": PW["wms"], "vendor": "—"},
    {"key": "qms", "name": "QMS 质量管理与追溯系统", "host": "qms." + D, "ip": "10.71.20.35", "zone": "办公网应用区",
     "db": "PostgreSQL qmsdb", "admin": "qms_admin", "pw": PW["qms"], "vendor": "—"},
    {"key": "srm", "name": "SRM 供应商协同门户", "host": "srm." + D, "ip": "10.71.50.20", "zone": "DMZ",
     "db": "MySQL srmdb", "admin": "srm_ops", "pw": PW["srm"], "vendor": "—", "wan": "203.0.113.20"},
    {"key": "scada", "name": "产线 SCADA 监控系统", "host": "hj-scada01", "ip": "192.168.71.20", "zone": "产线网核心区",
     "db": "SQL Server LINEHIS", "admin": "scada_eng", "pw": PW["eng"], "vendor": "璟拓自动化"},
    {"key": "plc", "name": "L1 立加装配线主控 PLC", "host": "L1-MAIN-PLC", "ip": "192.168.71.33", "zone": "产线网 L1",
     "db": "PLC 工程（项目口令保护）", "admin": "Engineer", "pw": "L1plc#2020", "vendor": "璟拓自动化"},
    {"key": "opcua", "name": "OPC UA 数采网关", "host": "hj-opcua-gw01", "ip": "192.168.71.10", "zone": "产线网 / 数采区",
     "db": "—", "admin": "collector", "pw": PW["opcua"], "vendor": "—", "office_ip": "10.71.30.10"},
    {"key": "iot", "name": "设备联网与 OEE 平台", "host": "iot." + D, "ip": "10.71.30.20", "zone": "数采区",
     "db": "MySQL iotdb + 时序库", "admin": "iot_admin", "pw": PW["iot"], "vendor": "—"},
    {"key": "vision", "name": "机器视觉检测工位（ST03 主轴箱孔位）", "host": "hj-vis-st03", "ip": "192.168.71.131",
     "zone": "产线网 视觉区", "db": "本地 SQLite", "admin": "admin", "pw": PW["vision"], "vendor": "澈视智能"},
    {"key": "ems", "name": "能源管理系统", "host": "ems." + D, "ip": "10.71.30.40", "zone": "数采区",
     "db": "PostgreSQL emsdb", "admin": "ems_admin", "pw": PW["ems"], "vendor": "—"},
    {"key": "icsfw", "name": "工业防火墙", "host": "HJ-ICSFW-01", "ip": "192.168.71.254", "zone": "产线网 / 数采区边界",
     "db": "—", "admin": "secadmin", "pw": "IcsFw#Hj2022", "vendor": "—"},
    {"key": "dnc", "name": "机加车间 DNC 程序管理", "host": "hj-dnc01", "ip": "192.168.71.97", "zone": "产线网 机加",
     "db": "文件库 + Access 台账", "admin": "dncadmin", "pw": "Dnc#Cnc2018", "vendor": "栎川数控"},
    {"key": "ad", "name": "统一身份认证（AD 域）", "host": "ad01." + ORG["ad_fqdn"], "ip": "10.71.10.10", "zone": "数据中心",
     "db": "—", "admin": "HENGJUN\\Administrator", "pw": PW["ad"], "vendor": "—"},
    {"key": "bastion", "name": "运维堡垒机", "host": "bastion." + D, "ip": "10.71.10.20", "zone": "数据中心",
     "db": "—", "admin": "opsadmin", "pw": "Bst#Hj2025!ops", "vendor": "—"},
]
SYS = {s["key"]: s for s in SYSTEMS}

# 外部单位：USCC / 开户行 / 收款账号 / SRM 账号在画像里固定一份，所有文件统一引用（finding manufacturing-02）。
VENDORS = [
    {"name": "璟拓自动化工程有限公司", "short": "璟拓自动化", "domain": "jingtuo-auto.example",
     "role": "装配线 PLC / HMI / SCADA 集成与年度维保", "contact": "邬建中", "mobile": "13962170458",
     "uscc": "91500103BD0T6M6801", "bank": "中国银行溧川高新区支行", "account": "6217003118362032535"},
    {"name": "澈视智能科技有限公司", "short": "澈视智能", "domain": "cheshi-vision.example",
     "role": "机器视觉检测工位供货与调试", "contact": "蓝倩", "mobile": "15050871236",
     "uscc": None, "bank": "招商银行溧川分行营业部", "account": None},
    {"name": "栎川数控系统有限公司", "short": "栎川数控", "domain": "lichuan-cnc.example",
     "role": "数控系统与 DNC 软件", "contact": "柯明亮", "mobile": "13815269903",
     "uscc": None, "bank": "工商银行溧川城东支行", "account": None},
    {"name": "朔方软件技术有限公司", "short": "朔方软件", "domain": "shuofang-soft.example",
     "role": "MES 实施与二次开发", "contact": "钭晓光", "mobile": "18761230875",
     "uscc": None, "bank": "建设银行溧川新城支行", "account": None},
    {"name": "岱衡精密铸造有限公司", "short": "岱衡精密", "domain": "daiheng-casting.example",
     "role": "床身、立柱、滑座、工作台等大件铸件供应（SRM 用户）", "contact": "娄国华", "mobile": "13706129184",
     "uscc": "91370202LYLP8LKP06", "bank": "农业银行溧川城北支行", "account": "6227004587463199955", "srm": "S10200"},
    {"name": "鸿屹传动部件有限公司", "short": "鸿屹传动", "domain": "hongyi-drive.example",
     "role": "滚珠丝杠、直线导轨与主轴单元供应（SRM 用户）", "contact": "郏丽君", "mobile": "15862314077",
     "uscc": "91440305U2XMLT616K", "bank": "农业银行常州武进支行", "account": "6228485820445016583", "srm": "S10203"},
]


def _fill_vendors():
    rng = random.Random("%s/portrait/vendors" % INDUSTRY)
    for v in VENDORS:
        if v["uscc"] is None:
            v["uscc"] = ids.uscc(rng)
        if v["account"] is None:
            v["account"] = ids.bank_card(rng, "622588" if v["short"] == "澈视智能" else "621226")


_fill_vendors()
VENDOR = {v["short"]: v for v in VENDORS}

# SRM 门户供应商账号段：S10200 起按 3 递增（岱衡 S10200、鸿屹 S10203、溧川恒钣金 S10206，与 SRM 台账一致）。
SRM_ACCT0 = 10200

# 各系统口令的最近一次修改时间（finding manufacturing-15：按叙事手工指定，不做机械循环）。
PW_CHANGED = {
    "mes": "2026-09",      # 切换期临时口令（交接班记录：次日统一改）
    "erp": "2021-03",
    "plm": "2022-11",
    "wms": "2024-09",
    "qms": "2024-06",
    "srm": "2026-01",
    "scada": "2020-09",    # 2020 年竣工移交后未改
    "plc": "2020-09",      # L1plc#2020，随线交付至今未改
    "opcua": "2026-05",    # 5 月 8 日随网关证书更换
    "iot": "2026-07",      # 半年汇报：本季度（Q3）改为 Iot#Oee2025
    "vision": "出厂默认",  # admin888，验收前未改
    "ems": "2023-08",
    "icsfw": "2022-06",    # IcsFw#Hj2022，2022 年上线设置后未改
    "dnc": "2018-03",      # Dnc#Cnc2018，2018 年验收时设置
    "ad": "2026-09",       # 台账批注：9 月已更换
    "bastion": "2025-06",
}

# 文件内容的时间线：2026 年 2 月—11 月。
#  4 月 L1 线 PLC 程序升级；6 月工控安全专项检查；9 月 L2 卧加线 MES V4.2 切换；10 月 HJ-VMC850 五轴机型量产导入。
T0 = _dt.datetime(2026, 2, 2, 8, 30)


def main() -> int:
    from _lib.corpus import Corpus
    from manufacturing import office, sheets, pdfimg, text, code, ops, mailarc
    c = Corpus(INDUSTRY, __file__)
    ctx = sys.modules[__name__]
    for mod in (office, sheets, pdfimg, text, code, ops, mailarc):
        mod.build(c, ctx)
    return c.finish()


if __name__ == "__main__":
    sys.exit(main())
