"""澄观证券（securities）测试语料生成脚本。

运行：python testdata/generators/securities.py      （从任何目录运行结果相同）
输出：testdata/corpus/securities/ 下的全部文件与 manifest.json

本文件顶部是单位画像（组织、人员、业务系统、网络、外部单位、共用口令、时间线），各类文件的生成代码按类别放在
testdata/generators/securities/ 包里（office、sheets、pdfimg、text、code、ops、mailarc），全部引用这里的画像，
同一主机、账号、口令在不同文件里保持一致。所有单位、人员、产品、系统名均为虚构。

业务主线（2026 年）：
- 新一代集中交易系统（恒朔金融科技 HS-T5 柜台）于 10 月 17—18 日周末上线切换，9 月完成两轮全网测试；
- 6 月 13 日开展交易系统同城灾备切换应急演练；
- 量化客户经 API 网关接入（程序化交易报告、API Key 发放）；
- 两融风控参数调整、客户适当性复核、投行项目底稿归档、监管报送接口改造。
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

INDUSTRY = "securities"

# ======================================================================================== 单位画像
ORG = {
    "full": "澄观证券股份有限公司",
    "short": "澄观证券",
    "en": "Chengguan Securities Co., Ltd.",
    "domain": "chengguan-sec.example",
    "addr": "澄州市滨湖新区观澜路 168 号澄观金融大厦",
    "ad_domain": "CGSEC",
    "ad_fqdn": "corp.chengguan-sec.example",
    "idc_main": "鹭湾主数据中心（澄州）",
    "idc_dr": "临江同城灾备中心",
    "colo": "东港交易所主机托管机房",
    "branch": "澄州观澜路证券营业部",
}
D = ORG["domain"]

# 虚构的交易场所与登记结算机构（只在本语料中使用）
VENUES = {
    "dg": {"name": "东港证券交易所", "short": "东港所", "code": "DGSE"},
    "nw": {"name": "南湾证券交易所", "short": "南湾所", "code": "NWSE"},
    "csd": {"name": "华衡证券登记结算有限公司", "short": "华衡登记结算"},
}

DEPARTMENTS = [
    {"name": "信息技术部", "code": "XXJS", "head": "程立衡"},
    {"name": "运营管理部", "code": "YYGL", "head": "苏婉清"},
    {"name": "经纪业务总部", "code": "JJYW", "head": "包振宇"},
    {"name": "合规法务部", "code": "HGFW", "head": "温若岚"},
    {"name": "风险管理部", "code": "FXGL", "head": "蔡承志"},
    {"name": "机构业务部", "code": "JGYW", "head": "董思远"},
    {"name": "财富管理部", "code": "CFGL", "head": "柏雨桐"},
    {"name": "办公室", "code": "BGS", "head": "季明哲"},
    {"name": "投资银行总部", "code": "TZYH", "head": "卢景川"},
    {"name": "清算托管部", "code": "QSTG", "head": "冉嘉禾"},
]

# 姓名、拼音账号、部门、岗位（工号、手机号、邮箱、身份证号、分机由下面按固定种子补齐）
_STAFF = [
    ("程立衡", "cheng.liheng", "信息技术部", "总经理"),
    ("岳峻", "yue.jun", "信息技术部", "交易系统运维主管"),
    ("闻晓舟", "wen.xiaozhou", "信息技术部", "集中交易 DBA"),
    ("聂一鸣", "nie.yiming", "信息技术部", "行情系统工程师"),
    ("沈若溪", "shen.ruoxi", "信息技术部", "网络工程师"),
    ("庞朗", "pang.lang", "信息技术部", "报盘与托管机房运维"),
    ("裘佳宁", "qiu.jianing", "信息技术部", "信息安全工程师"),
    ("尚文博", "shang.wenbo", "信息技术部", "App 后端开发"),
    ("晏子豪", "yan.zihao", "信息技术部", "量化接入开发"),
    ("司马蕾", "sima.lei", "信息技术部", "桌面与终端运维"),
    ("滕浩然", "teng.haoran", "信息技术部", "系统管理员"),
    ("苏婉清", "su.wanqing", "运营管理部", "总经理"),
    ("骆川", "luo.chuan", "运营管理部", "集中运营主管"),
    ("冷静怡", "leng.jingyi", "运营管理部", "账户业务专员"),
    ("祁海", "qi.hai", "运营管理部", "三方存管专员"),
    ("包振宇", "bao.zhenyu", "经纪业务总部", "总经理"),
    ("甘露", "gan.lu", "经纪业务总部", "营业部负责人"),
    ("魏博文", "wei.bowen", "经纪业务总部", "客户经理"),
    ("鲍欣妍", "bao.xinyan", "经纪业务总部", "客户经理"),
    ("温若岚", "wen.ruolan", "合规法务部", "合规总监"),
    ("郜子墨", "gao.zimo", "合规法务部", "反洗钱专员"),
    ("井佳", "jing.jia", "合规法务部", "适当性管理专员"),
    ("蔡承志", "cai.chengzhi", "风险管理部", "首席风险官"),
    ("饶思齐", "rao.siqi", "风险管理部", "两融风控岗"),
    ("关一帆", "guan.yifan", "风险管理部", "市场风险分析师"),
    ("董思远", "dong.siyuan", "机构业务部", "总经理"),
    ("韶华", "shao.hua", "机构业务部", "量化客户服务经理"),
    ("申屠岩", "shentu.yan", "机构业务部", "PB 业务经理"),
    ("柏雨桐", "bai.yutong", "财富管理部", "总经理"),
    ("夏侯晴", "xiahou.qing", "财富管理部", "投资顾问"),
    ("钟离安", "zhongli.an", "财富管理部", "投顾平台产品经理"),
    ("季明哲", "ji.mingzhe", "办公室", "主任"),
    ("言欢", "yan.huan", "办公室", "行政专员"),
    ("尉迟峰", "yuchi.feng", "办公室", "档案管理员"),
    ("卢景川", "lu.jingchuan", "投资银行总部", "董事总经理"),
    ("宓晨曦", "mi.chenxi", "投资银行总部", "保荐代表人"),
    ("仲孙航", "zhongsun.hang", "投资银行总部", "项目经理"),
    ("冉嘉禾", "ran.jiahe", "清算托管部", "总经理"),
    ("谷雨", "gu.yu", "清算托管部", "清算岗"),
    ("车明远", "che.mingyuan", "清算托管部", "托管运营岗"),
    ("巫梓萱", "wu.zixuan", "清算托管部", "估值核算岗"),
    ("卞宇航", "bian.yuhang", "信息技术部", "测试经理"),
    ("房雪松", "fang.xuesong", "风险管理部", "信息安全合规岗"),
    ("荀悦", "xun.yue", "经纪业务总部", "柜台业务主管"),
]


def _build_staff():
    rng = random.Random("%s/portrait/staff" % INDUSTRY)
    out = []
    for i, (name, acct, dept, title) in enumerate(_STAFF):
        out.append({"name": name, "account": acct, "dept": dept, "title": title,
                    "emp_id": "CG%06d" % (200417 + i * 53), "mobile": ids.mobile(rng),
                    "email": "%s@%s" % (acct, D), "id_card": ids.id_card(rng),
                    "ext": "0573-%d" % (66180200 + i * 7)})
    return out


STAFF = _build_staff()
BY_NAME = {s["name"]: s for s in STAFF}


def person(name: str) -> dict:
    return BY_NAME[name]


# 网络
NET = {
    "office": "10.51.0.0/16",
    "core": "10.51.10.0/24",            # 交易核心区（集中交易、两融、期权、清算数据库）
    "quote": "10.51.20.0/24",           # 行情区
    "offer": "10.51.30.0/24",           # 报盘区（交易所报盘网关、存管前置）
    "app": "10.51.40.0/24",             # 互联网应用区 DMZ 后端（App、投顾、API 网关）
    "mgmt": "10.51.50.0/24",            # 运维管理区（堡垒机、AD、监控）
    "colo": "10.51.60.0/24",            # 东港交易所主机托管机房
    "dr": "10.51.80.0/24",              # 临江同城灾备
    "desktop": "10.51.100.0/22",
    "vpn_pool": "10.51.200.0/24",
    "mcast": "239.51.0.0/16",           # 行情组播
    "mcast_l1": "239.51.1.0/24",        # Level-1 快照
    "mcast_l2": "239.51.2.0/24",        # Level-2 逐笔
    "internet": "203.0.113.32/28",      # 互联网出口
    "exch_line": "198.51.100.64/27",    # 交易所专线
    "bank_line": "192.0.2.128/27",      # 存管银行专线
}

DEVICES = {
    "core": {"name": "CG-CORE-SW01", "ip": "10.51.0.1", "style": "huawei"},
    "colo_sw": {"name": "CG-COLO-LL01", "ip": "10.51.60.1", "style": "cisco"},
    "exr": {"name": "CG-EXR-RT01", "ip": "10.51.30.254", "wan": "198.51.100.66", "style": "h3c"},
    "fw": {"name": "CG-FW-INET01", "ip": "10.51.40.254", "wan": "203.0.113.34", "style": "fortigate"},
    "vpn": {"name": "CG-SSLVPN", "host": "vpn." + D, "ip": "203.0.113.38"},
}

# 共用口令（多处出现，构造口令复用）
PW = {
    "jzjy": "Jzjy#Ora2023",          # 集中交易 Oracle 应用账号
    "bp": "Bp!Gw2024cg",             # 报盘网关管理口令
    "vpn": "Cgzq@2024",              # SSL VPN 初始口令（弱：简称+年份）
    "net": "Cgsec@123",              # 网络设备本地账号（弱）
    "ad": "Cg-AD#Root!2021",         # 域管理员
    "hq": "Hq#Mcast2022",            # 行情网关
    "rzrq": "Rzrq#Risk88",           # 两融风控库
    "clear": "Qs#Clear2025",         # 清算系统
    "report": "Jgbs!2024cg",         # 监管报送平台
    "app": "App#Redis2026",          # App 后端 Redis / 缓存
    "kvm": "admin123",               # 托管机房 KVM / IPMI 默认口令（弱）
    "snmp_ro": "public",
    "snmp_rw": "Cg-RW-snmp24",
    "tg": "Tg@Advisor25",            # 投顾平台
    "cg": "Cg3fcg#Bank9",            # 三方存管前置
    "otc": "Otc#Gui2025",            # OTC 柜台
}

SYSTEMS = [
    {"key": "jzjy", "name": "集中交易系统", "host": "jzjy-db01", "ip": "10.51.10.11", "zone": "交易核心区",
     "db": "Oracle JZJYDB", "admin": "jzjy_app", "pw": PW["jzjy"], "vendor": "恒朔金融"},
    {"key": "rzrq", "name": "融资融券系统", "host": "rzrq-db01", "ip": "10.51.10.21", "zone": "交易核心区",
     "db": "Oracle RZRQDB", "admin": "rzrq_risk", "pw": PW["rzrq"], "vendor": "恒朔金融"},
    {"key": "opt", "name": "期权交易系统", "host": "opt-app01", "ip": "10.51.10.31", "zone": "交易核心区",
     "db": "Oracle OPTDB", "admin": "opt_admin", "pw": "Opt#Gui2024!", "vendor": "恒朔金融"},
    {"key": "hq", "name": "行情系统", "host": "hq-gw01", "ip": "10.51.20.11", "zone": "行情区",
     "db": "行情快照库 Redis", "admin": "hqadmin", "pw": PW["hq"], "vendor": "澜岳网络"},
    {"key": "bp", "name": "报盘网关", "host": "bp-gw01", "ip": "10.51.30.11", "zone": "报盘区",
     "db": "报盘流水库 MySQL", "admin": "bpadmin", "pw": PW["bp"], "vendor": "恒朔金融"},
    {"key": "otc", "name": "OTC 柜台系统", "host": "otc." + D, "ip": "10.51.40.21", "zone": "应用区",
     "db": "PostgreSQL otcdb", "admin": "otc_admin", "pw": PW["otc"], "vendor": "鸣栈信息"},
    {"key": "tg", "name": "投顾平台", "host": "tougu." + D, "ip": "10.51.40.31", "zone": "应用区",
     "db": "MySQL tougu", "admin": "tg_app", "pw": PW["tg"], "vendor": "鸣栈信息"},
    {"key": "app", "name": "掌上澄观 App 后端", "host": "api." + D, "ip": "10.51.40.41", "zone": "应用区",
     "db": "MySQL appdb / Redis", "admin": "app_svc", "pw": PW["app"], "vendor": "鸣栈信息"},
    {"key": "qapi", "name": "量化交易接入 API 网关", "host": "qapi." + D, "ip": "10.51.40.51", "zone": "应用区",
     "db": "PostgreSQL qapi", "admin": "qapi_ops", "pw": "Qapi#Gw2026x", "vendor": "—"},
    {"key": "clear", "name": "清算系统", "host": "qs-app01", "ip": "10.51.10.41", "zone": "交易核心区",
     "db": "Oracle QSDB", "admin": "qs_batch", "pw": PW["clear"], "vendor": "恒朔金融"},
    {"key": "report", "name": "监管报送平台", "host": "jgbs." + D, "ip": "10.51.40.61", "zone": "应用区",
     "db": "Oracle JGBS", "admin": "jgbs_etl", "pw": PW["report"], "vendor": "鹭汀数据"},
    {"key": "cg", "name": "客户资金存管接口（三方存管前置）", "host": "cg-front01", "ip": "10.51.30.21", "zone": "报盘区",
     "db": "存管流水库 Oracle", "admin": "cgfront", "pw": PW["cg"], "vendor": "恒朔金融"},
    {"key": "sdx", "name": "客户适当性管理系统", "host": "sdx." + D, "ip": "10.51.40.71", "zone": "应用区",
     "db": "MySQL sdx", "admin": "sdx_admin", "pw": "Sdx#Kyc2025", "vendor": "鹭汀数据"},
    {"key": "dg", "name": "投行底稿管理系统", "host": "ibwp." + D, "ip": "10.51.40.81", "zone": "应用区",
     "db": "SQL Server IBWP", "admin": "ibwp_sa", "pw": "Ibwp#Dg2024", "vendor": "—"},
    {"key": "ad", "name": "统一身份认证（AD 域）", "host": "dc01." + ORG["ad_fqdn"], "ip": "10.51.50.10",
     "zone": "运维管理区", "db": "—", "admin": "CGSEC\\Administrator", "pw": PW["ad"], "vendor": "—"},
    {"key": "bastion", "name": "运维堡垒机", "host": "bastion." + D, "ip": "10.51.50.20", "zone": "运维管理区",
     "db": "—", "admin": "bastion_root", "pw": "Bst#Cg2025!q", "vendor": "—"},
]
SYS = {s["key"]: s for s in SYSTEMS}

VENDORS = [
    {"name": "恒朔金融科技股份有限公司", "short": "恒朔金融", "domain": "hengshuo-fintech.example",
     "role": "集中交易、融资融券、期权、清算与存管前置柜台软件", "contact": "邬宏达", "mobile": "13816620417"},
    {"name": "澜岳网络技术有限公司", "short": "澜岳网络", "domain": "lanyue-net.example",
     "role": "行情系统、低延时交换网络与托管机房布线", "contact": "阙子安", "mobile": "13957310286"},
    {"name": "鹭汀数据服务有限公司", "short": "鹭汀数据", "domain": "luting-data.example",
     "role": "监管报送平台与适当性管理系统实施", "contact": "缪佩珊", "mobile": "15067392214"},
    {"name": "鸣栈信息科技有限公司", "short": "鸣栈信息", "domain": "mingzhan-it.example",
     "role": "掌上澄观 App、投顾平台、OTC 柜台外包开发", "contact": "桂林峰", "mobile": "18758130962"},
    {"name": "东港数据中心服务有限公司", "short": "东港数据中心", "domain": "donggang-idc.example",
     "role": "交易所主机托管机房运营", "contact": "濮阳霖", "mobile": "13305736618"},
]
VENDOR = {v["short"]: v for v in VENDORS}

# 东港数据中心的唯一收款账户与开户行（合同与结算邮件共用同一份，securities-14）
_vrng = random.Random("%s/portrait/vendor-bank" % INDUSTRY)
VENDOR["东港数据中心"]["bank_acct"] = ids.bank_card(_vrng, "621485")
VENDOR["东港数据中心"]["bank_branch"] = "东港市金融港支行"

# 量化 / 机构客户（虚构）。资金账号、出口 IP、联系人、手机、证件、信用代码、开通日期、限速与策略
# 全部在这里固定一份，各文件只引用，保证互相一致（securities-03/04）。
QUANT_CLIENTS = [
    {"name": "澄泉量化投资管理有限公司", "short": "澄泉量化", "contact": "柯明澈",
     "fund_acct": "880100023417",          # 第二个量化账户（2026-09-08 开通）
     "fund_acct_first": "880100019834",    # 首个账户（2025-11-24 开通，出口仍为 203.0.113.41）
     "egress": ["203.0.113.45", "203.0.113.46"], "egress_old": "203.0.113.41",
     "opened": "2026-09-08", "rps": 200, "strategy": "股票多因子日内 T0 + 可转债套利"},
    {"name": "北冥私募基金管理有限公司", "short": "北冥私募", "contact": "满庭芳",
     "fund_acct": "880100031952", "egress": ["203.0.113.42"], "opened": "2026-01-15",
     "rps": 180, "strategy": "日内回转"},
    {"name": "衡石资产管理有限公司", "short": "衡石资产", "contact": "左丘野",
     "fund_acct": "880100047706", "egress": ["203.0.113.43"], "opened": "2026-03-06",
     "rps": 120, "strategy": "指数增强"},
    {"name": "砚池投资合伙企业（有限合伙）", "short": "砚池投资", "contact": "穆清和",
     "fund_acct": "880100052281", "egress": ["203.0.113.44"], "opened": "2026-04-22",
     "rps": 60, "strategy": "可转债套利"},
]


def _build_quant_clients():
    rng = random.Random("%s/portrait/quant" % INDUSTRY)
    fixed_mobile = {"柯明澈": "13661725093", "满庭芳": "18270526149", "左丘野": "15154850357", "穆清和": "17775968160"}
    for cl in QUANT_CLIENTS:
        cl["mobile"] = fixed_mobile[cl["contact"]]
        cl["id_card"] = ids.id_card(rng)
        cl["uscc"] = ids.uscc(rng)


_build_quant_clients()

# 新一代集中交易系统（HS-T5 柜台）主库：与旧柜台 jzjy-db01（10.51.10.11）不同主机（securities-08）
NEWCORE = {"name": "新一代集中交易系统", "host": "jzjy2-db01", "ip": "10.51.10.13", "db": "JZJY2DB",
           "vendor": "恒朔金融"}

# 全部 23 家营业部（与合规自查报告、新柜台 sys_branch 表一致，securities-16）
BRANCHES = ["观澜路", "滨湖新区", "临江大道", "东港金融港", "南湾中山路", "鹭洲西湖路", "澄州高新区", "临江开发区",
            "观澜支江路", "滨湖大道", "鹭湾新城", "东港保税区", "南湾大学城", "澄州站前", "临江政务区", "观澜湖畔",
            "滨湖科创园", "鹭洲金融城", "东港自贸区", "南湾滨海", "澄州古城", "临江智造城", "观澜汽车城"]

# 存管银行（虚构）
BANKS = [
    {"name": "澜川商业银行", "code": "LCB", "front": "192.0.2.140"},
    {"name": "鹭洲银行", "code": "LZB", "front": "192.0.2.150"},
]

# 行情组播通道
MCAST = [
    {"ch": "L1-DG", "group": "239.51.1.11", "port": 5261, "desc": "东港所 Level-1 快照"},
    {"ch": "L1-NW", "group": "239.51.1.21", "port": 5262, "desc": "南湾所 Level-1 快照"},
    {"ch": "L2-DG-TICK", "group": "239.51.2.11", "port": 6261, "desc": "东港所 Level-2 逐笔成交"},
    {"ch": "L2-NW-TICK", "group": "239.51.2.21", "port": 6262, "desc": "南湾所 Level-2 逐笔委托"},
    {"ch": "IDX", "group": "239.51.3.1", "port": 7001, "desc": "指数行情"},
]

# 时间线：2026 年 2 月—11 月；新一代集中交易系统 10 月 17—18 日上线切换
T0 = _dt.datetime(2026, 2, 2, 9, 0)
CUTOVER = _dt.date(2026, 10, 17)


def main() -> int:
    from _lib.corpus import Corpus
    from securities import office, sheets, pdfimg, text, code, ops, mailarc
    c = Corpus(INDUSTRY, __file__)
    ctx = sys.modules[__name__]
    for mod in (office, sheets, pdfimg, text, code, ops, mailarc):
        mod.build(c, ctx)
    return c.finish()


if __name__ == "__main__":
    sys.exit(main())
