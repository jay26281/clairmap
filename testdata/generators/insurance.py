"""恒岳人寿（insurance）测试语料生成脚本。

运行：python testdata/generators/insurance.py      （从任何目录运行结果相同）
输出：testdata/corpus/insurance/ 下的全部文件与 manifest.json

本文件顶部是单位画像（组织、人员、业务系统、网络、外部合作方、共用口令、时间线），各类文件的生成代码按类别放在
testdata/generators/insurance/ 包里（office、sheets、pdfimg、text、code、ops、mailarc），全部引用这里的画像，
同一主机、账号、口令在不同文件里保持一致。所有单位、人员、保单、客户均为虚构。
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

INDUSTRY = "insurance"

# ======================================================================================== 单位画像
ORG = {
    "full": "恒岳人寿保险股份有限公司",
    "short": "恒岳人寿",
    "en": "Hengyue Life Insurance Co., Ltd.",
    "domain": "hengyue-life.example",
    "addr": "江州市滨湖新区金融大道 66 号恒岳金融中心",
    "branch": "恒岳人寿江州分公司",                 # 主要分公司（个险、银保渠道集中在这里）
    "ad_domain": "HENGYUE",
    "ad_fqdn": "corp.hengyue-life.example",
    "hotline": "400-860-7766",                     # 客服热线（虚构）
}
D = ORG["domain"]

DEPARTMENTS = [
    {"name": "信息技术部", "code": "XXJS", "head": "宋景川"},
    {"name": "运营中心", "code": "YYZX", "head": "鲁海鹰"},
    {"name": "理赔部", "code": "LPB", "head": "骆振东"},
    {"name": "个险事业部", "code": "GXSY", "head": "邬建平"},
    {"name": "银保部", "code": "YBB", "head": "管思远"},
    {"name": "电销中心", "code": "DXZX", "head": "郜婷"},
    {"name": "精算部", "code": "JSB", "head": "籍文涛"},
    {"name": "合规与风控部", "code": "HGFK", "head": "欧阳娜"},
    {"name": "客户服务中心", "code": "KFZX", "head": "鄢立春"},
    {"name": "财务部", "code": "CWB", "head": "季红霞"},
]

# 姓名、账号、部门、岗位（工号、手机号、邮箱、身份证由下面按固定种子补齐）
_STAFF = [
    ("宋景川", "song.jingchuan", "信息技术部", "部长"),
    ("程立航", "cheng.lihang", "信息技术部", "系统架构师"),
    ("夏婉清", "xia.wanqing", "信息技术部", "核心系统运维工程师"),
    ("秦朗", "qin.lang", "信息技术部", "数据库管理员"),
    ("戚文博", "qi.wenbo", "信息技术部", "网络安全工程师"),
    ("卢佳琪", "lu.jiaqi", "信息技术部", "核心系统开发"),
    ("万子豪", "wan.zihao", "信息技术部", "运维工程师"),
    ("杭晓蕾", "hang.xiaolei", "信息技术部", "桌面运维"),
    ("闵浩然", "min.haoran", "信息技术部", "移动开发工程师"),
    ("鲁海鹰", "lu.haiying", "运营中心", "总经理"),
    ("苗婧", "miao.jing", "运营中心", "保全主管"),
    ("温雅", "wen.ya", "运营中心", "新契约专员"),
    ("尚青", "shang.qing", "运营中心", "核保师"),
    ("柏志强", "bai.zhiqiang", "运营中心", "单证管理员"),
    ("骆振东", "luo.zhendong", "理赔部", "经理"),
    ("谭沐阳", "tan.muyang", "理赔部", "理赔调查员"),
    ("甘小雨", "gan.xiaoyu", "理赔部", "理赔审核员"),
    ("符晓", "fu.xiao", "理赔部", "影像录入员"),
    ("祁峰", "qi.feng", "理赔部", "核赔师"),
    ("邬建平", "wu.jianping", "个险事业部", "总经理"),
    ("濮丽娟", "pu.lijuan", "个险事业部", "渠道支持专员"),
    ("薄云飞", "bo.yunfei", "个险事业部", "营业部经理"),
    ("车晓燕", "che.xiaoyan", "个险事业部", "佣金核算专员"),
    ("管思远", "guan.siyuan", "银保部", "总经理"),
    ("储佳怡", "chu.jiayi", "银保部", "银保渠道经理"),
    ("蓝天佑", "lan.tianyou", "银保部", "银保通运维支持"),
    ("郜婷", "gao.ting", "电销中心", "总监"),
    ("栾宇", "luan.yu", "电销中心", "质检主管"),
    ("宫月", "gong.yue", "电销中心", "坐席班长"),
    ("阙敏", "que.min", "电销中心", "坐席"),
    ("籍文涛", "ji.wentao", "精算部", "总精算师"),
    ("冷雪", "leng.xue", "精算部", "精算分析师"),
    ("訾凯", "zi.kai", "精算部", "偿付能力专员"),
    ("欧阳娜", "ouyang.na", "合规与风控部", "部长"),
    ("尹川", "yin.chuan", "合规与风控部", "反洗钱专员"),
    ("晏子健", "yan.zijian", "合规与风控部", "信息安全合规专员"),
    ("简宁", "jian.ning", "合规与风控部", "反欺诈分析师"),
    ("鄢立春", "yan.lichun", "客户服务中心", "主任"),
    ("包晓萌", "bao.xiaomeng", "客户服务中心", "客服主管"),
    ("农家豪", "nong.jiahao", "客户服务中心", "工单专员"),
    ("季红霞", "ji.hongxia", "财务部", "部长"),
    ("萧敏", "xiao.min", "财务部", "佣金出纳"),
    ("应超", "ying.chao", "财务部", "会计"),
]


def _build_staff():
    rng = random.Random("%s/portrait/staff" % INDUSTRY)
    out = []
    for i, (name, acct, dept, title) in enumerate(_STAFF):
        out.append({"name": name, "account": acct, "dept": dept, "title": title,
                    "emp_id": "HY%06d" % (201507 + i * 53), "mobile": ids.mobile(rng),
                    "email": "%s@%s" % (acct, D), "id_card": ids.id_card(rng),
                    "ext": "0573-%d" % (88216000 + i * 17)})
    return out


STAFF = _build_staff()
BY_NAME = {s["name"]: s for s in STAFF}


def person(name: str) -> dict:
    return BY_NAME[name]


# 网络
NET = {
    "office": "10.41.0.0/16",
    "core": "10.41.10.0/24",           # 核心业务区：核心、影像、核心库
    "app": "10.41.20.0/24",            # 渠道应用区：代理人、展业 App、电销、客服、短信、再保
    "fep": "10.41.30.0/24",            # 外联前置区：银保通前置、医疗直连前置、监管报送前置
    "data": "10.41.40.0/24",           # 数据区：数据中台、精算、反欺诈、反洗钱
    "mgmt": "10.41.50.0/24",           # 运维管理区：AD、堡垒机、日志
    "callcenter": "10.41.60.0/23",     # 电销与客服坐席
    "desktop": "10.41.100.0/22",
    "branch": "10.41.128.0/18",        # 各分公司
    "vpn_pool": "10.41.200.0/24",
    "internet": "203.0.113.32/28",     # 互联网出口
    "bank_line": "198.51.100.64/27",   # 合作银行专线（银保通）
    "hospital": "192.0.2.64/27",       # 医院直连专线对端
}

DEVICES = {
    "core_sw": {"name": "HY-DC-CORE01", "ip": "10.41.0.1", "style": "huawei"},
    "fw_inet": {"name": "HY-FW-INET01", "ip": "10.41.0.254", "wan": "203.0.113.34", "style": "fortigate"},
    "ext_rtr": {"name": "HY-EXT-RTR01", "ip": "10.41.30.1", "wan": "198.51.100.66", "style": "cisco"},
    "cc_sw": {"name": "HY-CC-SW01", "ip": "10.41.60.1", "style": "h3c"},
    "vpn": {"name": "HY-SSLVPN", "host": "vpn." + D, "ip": "203.0.113.40"},
}

# 共用口令（多处出现，用来构造口令复用）。
# 口令里的年份必须与时间线相符：core 是 2018 年 10 月核心系统上线时写入移交清单、至今未改的口令；
# bank 是银保通前置 2017 年一期上线时给每家银行渠道配的同一个初始口令（厂商初始值，2026 年新接入的江州农商银行仍在用）；
# ad 是域管理员口令，每年 12 月轮换一次，2025 年 12 月换成现值（下一年 12 月再换）。
PW = {
    "core": "Hy#Core2018",          # 核心业务系统 Oracle 应用账号 core_app（2018 年上线至今未改）
    "sys": "HyOra#Sys2018",         # 核心库 SYS 口令（2018 年上线时的初始值，外包驻场也知道）
    "bank": "BankFep@2017",         # 银保通前置与银行侧对接账号的初始口令（2017 年起每家银行渠道相同）
    "vpn": "Hengyue@2025",          # 远程办公与外包 VPN 统一初始口令（弱：简称+年份）
    "net": "Hy@123456",             # 网络设备本地账号（弱）
    "ad": "Hy-AD#Adm!2026",         # 域管理员（2025 年 12 月轮换）
    "agent": "Agt!Hengyue21",       # 代理人管理系统数据库
    "image": "Img#Claim22",         # 理赔影像系统
    "med": "Med#Link2026",          # 医疗理赔直连前置
    "sms": "Sms#Hy2025",            # 短信平台
    "tsr": "Tsr@Call2024",          # 电销系统
    "dmp": "Dmp#Hive2025",          # 数据中台 ETL 账号
    "nas": "admin888",              # 影像 NAS 出厂口令（弱）
    "seat": "Hy@2026",              # 坐席终端统一初始口令（弱）
    "snmp_ro": "public",
    "snmp_rw": "Hy-RW-snmp2025",
}

# 核心库 HYCORE 的地址时间线（各文件统一口径，不要各自写死）：
#   2018-10 上线至 2026-07-18：主库 hy-core-db02（10.41.10.13），Data Guard 备库 hy-core-db01（10.41.10.12，只读）；
#   2026-07-18 保全模块升级当晚做库切换：hy-core-db01（10.41.10.12）升为主库，hy-core-db02（10.41.10.13）
#   降为只读旧库供数据中台补抽 6 月以前数据，2026 年 9 月底下线。
CORE_DB_OLD_IP = "10.41.10.13"

SYSTEMS = [
    # core：ip 是应用服务器地址；db_ip / db_host 是 2026-07-18 切换后的主库，db_old_ip / db_old_host 是切换前的主库（见 CORE_DB_OLD_IP 上方说明）
    {"key": "core", "name": "核心业务系统（承保、保全、理赔）", "host": "core." + D, "ip": "10.41.10.11", "zone": "核心业务区",
     "db": "Oracle HYCORE", "admin": "core_app", "pw": PW["core"], "vendor": "云帆信科",
     "db_ip": "10.41.10.12", "db_host": "hy-core-db01", "db_old_ip": CORE_DB_OLD_IP, "db_old_host": "hy-core-db02"},
    {"key": "image", "name": "理赔影像系统", "host": "image." + D, "ip": "10.41.10.31", "zone": "核心业务区",
     "db": "MySQL imagedb + NAS", "admin": "img_admin", "pw": PW["image"], "vendor": "云帆信科"},
    {"key": "agent", "name": "代理人管理系统（含佣金）", "host": "agent." + D, "ip": "10.41.20.21", "zone": "渠道应用区",
     "db": "MySQL agentdb", "admin": "agent_admin", "pw": PW["agent"], "vendor": "云帆信科"},
    {"key": "zhanye", "name": "个险渠道系统（恒岳展业 App 后端）", "host": "zhanye." + D, "ip": "10.41.20.25",
     "zone": "渠道应用区", "db": "MySQL zhanye", "admin": "zy_svc", "pw": "Zy#App2025", "vendor": "—"},
    {"key": "bank", "name": "银保通前置", "host": "hy-bfep01", "ip": "10.41.30.21", "zone": "外联前置区",
     "db": "Oracle BFEPDB", "admin": "bfep", "pw": PW["bank"], "vendor": "—"},
    {"key": "tsr", "name": "电销系统", "host": "tsr." + D, "ip": "10.41.20.41", "zone": "渠道应用区",
     "db": "MySQL tsrdb", "admin": "tsr_admin", "pw": PW["tsr"], "vendor": "声远智能"},
    {"key": "reins", "name": "再保系统", "host": "reins." + D, "ip": "10.41.20.61", "zone": "渠道应用区",
     "db": "SQL Server REINSDB", "admin": "reins_app", "pw": "Reins#2023", "vendor": "—"},
    {"key": "actuary", "name": "精算平台", "host": "actuary." + D, "ip": "10.41.40.21", "zone": "数据区",
     "db": "PostgreSQL actdb", "admin": "act_admin", "pw": "Act#Hy2022", "vendor": "—"},
    {"key": "cs", "name": "客服系统", "host": "cs." + D, "ip": "10.41.20.51", "zone": "渠道应用区",
     "db": "MySQL csdb", "admin": "cs_admin", "pw": "Cs@Hy2026", "vendor": "—"},
    {"key": "afp", "name": "反欺诈平台", "host": "afp." + D, "ip": "10.41.40.31", "zone": "数据区",
     "db": "图数据库 + ES", "admin": "afp_admin", "pw": "Afp#Graph2025", "vendor": "—"},
    {"key": "med", "name": "医疗理赔直连前置", "host": "med-gw." + D, "ip": "10.41.30.31", "zone": "外联前置区",
     "db": "PostgreSQL meddb", "admin": "med_link", "pw": PW["med"], "vendor": "博衍医疗"},
    {"key": "sms", "name": "短信平台", "host": "sms." + D, "ip": "10.41.20.71", "zone": "渠道应用区",
     "db": "MySQL smsdb + Redis", "admin": "sms_admin", "pw": PW["sms"], "vendor": "讯达通信"},
    {"key": "dmp", "name": "数据中台", "host": "dmp." + D, "ip": "10.41.40.11", "zone": "数据区",
     "db": "Hive / ClickHouse", "admin": "dmp_etl", "pw": PW["dmp"], "vendor": "—"},
    {"key": "aml", "name": "反洗钱监测系统", "host": "aml." + D, "ip": "10.41.40.41", "zone": "数据区",
     "db": "Oracle AMLDB", "admin": "aml_app", "pw": "Aml#Hy2024", "vendor": "—"},
    {"key": "solv", "name": "偿付能力报送平台", "host": "solv." + D, "ip": "10.41.30.41", "zone": "外联前置区",
     "db": "PostgreSQL solvdb", "admin": "solv_rpt", "pw": "C-Ross#2025", "vendor": "—"},
    {"key": "ad", "name": "统一身份认证（AD 域）", "host": "ad01." + ORG["ad_fqdn"], "ip": "10.41.50.10",
     "zone": "运维管理区", "db": "—", "admin": "HENGYUE\\Administrator", "pw": PW["ad"], "vendor": "—"},
    {"key": "bastion", "name": "运维堡垒机", "host": "bastion." + D, "ip": "10.41.50.20", "zone": "运维管理区",
     "db": "—", "admin": "sysadmin", "pw": "Bst#Hy2025!q", "vendor": "—"},
]
SYS = {s["key"]: s for s in SYSTEMS}

VENDORS = [
    {"name": "云帆信科软件有限公司", "short": "云帆信科", "domain": "yunfan-soft.example",
     "role": "核心业务系统、理赔影像、代理人系统外包开发与驻场运维", "contact": "柯明远", "mobile": "13958261147"},
    {"name": "博衍医疗数据服务有限公司", "short": "博衍医疗", "domain": "boyan-med.example",
     "role": "医院直连理赔接口集成与运维", "contact": "樊雨桐", "mobile": "15067330928"},
    {"name": "讯达通信科技有限公司", "short": "讯达通信", "domain": "xunda-tel.example", "role": "短信通道与语音验证码",
     "contact": "郝启明", "mobile": "13867502219"},
    {"name": "声远智能科技有限公司", "short": "声远智能", "domain": "shengyuan-ai.example",
     "role": "电销外呼平台与录音质检", "contact": "庞若曦", "mobile": "18768120473"},
    {"name": "泰衡再保险股份有限公司", "short": "泰衡再保", "domain": "taiheng-re.example", "role": "寿险与重疾险再保分出",
     "contact": "边晨光", "mobile": "13601759382"},
]
VENDOR = {v["short"]: v for v in VENDORS}


def _build_vendor_accounts():
    """每家外部单位固定一个统一社会信用代码和一个对公收款账号，各文件（付款明细、合同、账单）只引用，不各自生成。"""
    rng = random.Random("%s/portrait/vendor-accounts" % INDUSTRY)
    for v in VENDORS:
        v["uscc"] = ids.uscc(rng)
        v["account"] = ids.bank_card(rng, "622588")        # 对公收款账号（江州市分支机构）


_build_vendor_accounts()

# 合作机构（同样虚构；澜川银行与临澜市中心医院取自 testdata/README.md 的虚构单位表）
PARTNERS = {
    "lcbank": {"name": "澜川商业银行股份有限公司", "short": "澜川银行", "domain": "lanchuan-bank.example",
               "code": "LCB", "peer": "198.51.100.70"},
    "jzrcb": {"name": "江州农村商业银行股份有限公司", "short": "江州农商银行", "domain": "jzrcb.example",
              "code": "JZRCB", "peer": "198.51.100.74"},
    "hospital": {"name": "临澜市中心医院", "short": "临澜中心医院", "domain": "linlan-hospital.example",
                 "peer": "192.0.2.70"},
}

# 产品（虚构）
PRODUCTS = [
    ("HY-WL01", "恒岳福满堂终身寿险（分红型）"),
    ("HY-CI03", "恒岳安康重大疾病保险"),
    ("HY-MD05", "恒岳无忧百万医疗保险"),
    ("HY-AN02", "恒岳金悦年金保险"),
    ("HY-TL07", "恒岳守护定期寿险"),
    ("HY-AC09", "恒岳畅行意外伤害保险"),
    ("HY-UL04", "恒岳鑫享两全保险（万能型）"),
]

# ---------------------------------------------------------------- 共享名册
# 下面三份名册按固定种子在画像里生成一次，佣金核算表 / 发放明细截图 / 新契约清单 / 代理人表导出 / 建库脚本 /
# 驻场登记表 / VPN 清单 / 冲刺启动会课件都只引用，保证同一工号、姓名、手机号在各文件里是同一个人。
TEAMS = ["滨湖一部", "滨湖二部", "江北营业部", "临澜营业部", "城东营业部", "城西营业部"]


def unique_name(rng, taken):
    while True:
        nm = ids.person_name(rng)
        if nm not in taken:
            return nm


def _new_mobile(rng, used):
    while True:
        mob = ids.mobile(rng)
        if mob not in used:
            used.add(mob)
            return mob


def policy_no(year: int, month: int, serial: int) -> str:
    """保单号统一 15 位：8806 + 年份后两位 + 月份两位 + 7 位流水。各文件一律用这个函数，不要各自拼。"""
    return "8806%02d%02d%07d" % (year % 100, month, serial)


def _build_agents():
    """代理人名册（46 人）：工号、姓名、营业部、职级、证件、工资卡与 8 月佣金各分项。"""
    rng = random.Random("%s/portrait/agents" % INDUSTRY)
    taken, used_mob = set(BY_NAME), set()
    out = []
    while len(out) < 46:
        nm = unique_name(rng, taken)
        taken.add(nm)
        k = len(out)
        birth = _dt.date(1975 + rng.randrange(28), 1 + rng.randrange(12), 1 + rng.randrange(28))
        fyp = 6000 + rng.randrange(0, 240) * 500
        fyc = round(fyp * [0.30, 0.25, 0.35][k % 3], 2)
        ren = round(rng.randrange(0, 80) * 37.5, 2)
        mgr = 0 if k % 5 else 1800 + rng.randrange(0, 30) * 100
        tax = round((fyc + ren + mgr) * 0.06, 2)
        out.append({"code": "A%07d" % (3310000 + k * 37), "name": nm, "team": TEAMS[k % len(TEAMS)],
                    "grade": "业务员" if k % 5 else ("经理" if k % 10 == 0 else "主任"),
                    "id_card": ids.id_card(rng, birth=birth), "mobile": _new_mobile(rng, used_mob),
                    "bank_card": ids.bank_card(rng, "621226"),
                    "fyp": fyp, "fyc": fyc, "ren": ren, "mgr": mgr, "tax": tax,
                    "net": round(fyc + ren + mgr - tax, 2),
                    "license_no": "0201%014d" % (rng.randrange(10 ** 13, 10 ** 14)),
                    "license_expire": "2027-%02d-%02d" % (1 + k % 12, 1 + k % 28)})
    return out


AGENTS = _build_agents()


def _build_onsite():
    """外包驻场人员（2026 年 7 月在册 12 人，其中云帆信科 9 人）。厂商联系人的手机号取 VENDORS，其余独立生成。"""
    rng = random.Random("%s/portrait/onsite" % INDUSTRY)
    contact_mob = {v["contact"]: v["mobile"] for v in VENDORS}
    taken = set(BY_NAME) | {a["name"] for a in AGENTS} | set(contact_mob)
    used_mob = set(contact_mob.values()) | {s["mobile"] for s in STAFF} | {a["mobile"] for a in AGENTS}
    seed = [("柯明远", "云帆信科", "yf-kemy", "驻场负责人"), ("沈一鸣", "云帆信科", "", "核心系统运维"),
            ("樊雨桐", "博衍医疗", "by-fanyt", "医院直连实施"), ("庞若曦", "声远智能", "sy-pangrx", "外呼平台工程师"),
            ("郝启明", "讯达通信", "xd-haoqm", "短信通道支持")]
    seed += [("", "云帆信科", "", role) for role in
             ("保全模块开发", "核心系统开发", "代理人系统开发", "影像系统运维", "展业App开发", "数据迁移", "测试")]
    out = []
    for name, vendor, vpn, role in seed:
        if not name:
            name = unique_name(rng, taken)
            taken.add(name)
        out.append({"name": name, "vendor": vendor, "vpn": vpn, "role": role,
                    "mobile": contact_mob[name] if name in contact_mob else _new_mobile(rng, used_mob),
                    "id_card": ids.id_card(rng)})
    return out


ONSITE = _build_onsite()


def _build_agency_contacts():
    """各营业部负责人与内勤（12 人），个险四季度冲刺启动会课件联系人页用；滨湖一部经理就是画像里的薄云飞。"""
    rng = random.Random("%s/portrait/agency" % INDUSTRY)
    taken = set(BY_NAME) | {a["name"] for a in AGENTS} | {o["name"] for o in ONSITE}
    used_mob = {s["mobile"] for s in STAFF} | {a["mobile"] for a in AGENTS} | {o["mobile"] for o in ONSITE}
    out = []
    for t in TEAMS:
        for role in ("营业部经理", "内勤"):
            if (t, role) == (TEAMS[0], "营业部经理"):
                nm, mob = "薄云飞", BY_NAME["薄云飞"]["mobile"]
            else:
                nm = unique_name(rng, taken)
                taken.add(nm)
                mob = _new_mobile(rng, used_mob)
            out.append({"name": nm, "team": t, "title": role, "mobile": mob})
    return out


AGENCY_CONTACTS = _build_agency_contacts()

# 文件内容的时间线：2026 年 3 月—11 月。6 月 5 日医院直连上线，7 月 18 日晚核心系统保全模块升级并做核心库切换
# （主库由 10.41.10.13 切到 10.41.10.12），8 月江州农商银行银保通接入（8-10 起联调，8-24 投产），
# 9 月年度信息安全检查，10 月第三季度偿付能力报送与电销质检，11 月再保账单与客户信息保护宣传月。
# 历史节点：2017 年 3 月银保通一期上线（澜川银行），2018 年 10 月新一代核心业务系统上线。
T0 = _dt.datetime(2026, 3, 2, 9, 0)


def main() -> int:
    from _lib.corpus import Corpus
    from insurance import office, sheets, pdfimg, text, code, ops, mailarc
    c = Corpus(INDUSTRY, __file__)
    ctx = sys.modules[__name__]
    for mod in (office, sheets, pdfimg, text, code, ops, mailarc):
        mod.build(c, ctx)
    return c.finish()


if __name__ == "__main__":
    sys.exit(main())
