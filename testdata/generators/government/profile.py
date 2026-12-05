"""单位画像：临澜市政务服务和数据管理局（临澜数管局）。

所有文件都引用这里的组织架构、人员、业务系统、网络、外部合作方与共享凭据，
保证同一主机、账号、口令在不同文件里一致（口令复用是真的复用）。全部为虚构数据。
"""
from __future__ import annotations

import datetime as dt
import random
import string

from fmtkit import ids
from fmtkit.conventions import INDUSTRIES

IND = "government"
_O = INDUSTRIES[IND]
ORG = _O["full_name"]                 # 临澜市政务服务和数据管理局
ORG_SHORT = _O["short_name"]          # 临澜数管局
ORG_EN = _O["english_name"]
DOMAIN = _O["domain"]                 # linlan-data.example
CITY = "临澜市"
CITY_GOV = "临澜市人民政府"
ADDRESS = "临澜市澜湖区政通路 88 号市民服务中心 B 座"
POSTCODE = "981100"                   # 邮编取未启用的 9 开头段（全国邮政编码未分配 9xxxxx，虚构城市使用）
AREA = "026"                          # 026 为全国长途区号表中未分配的号码，用作虚构城市临澜市的区号
SWITCHBOARD = "026-86012000"
REGION = "330110"                     # 本单位统一社会信用代码与本地户籍身份证使用的区划码


def _agency_uscc(rng: random.Random, region: str) -> str:
    """机关法人统一社会信用代码：登记管理部门 1（机构编制）+ 类别 1（机关），校验位有效。"""
    while True:
        org8 = "".join(rng.choice("0123456789") for _ in range(8))
        org = org8 + ids._org_check(org8)
        if org[-1] in ids.USCC_CHARS:
            body = "11" + region + org
            return body + ids.uscc_check_digit(body)


ORG_USCC = _agency_uscc(random.Random("government/profile/uscc"), REGION)

# ---------------------------------------------------------------- 组织架构（11 个部门）
DEPTS = [
    ("局领导", "局长、副局长"),
    ("办公室", "文电、机要、会务、公文交换"),
    ("政策法规处", "政务数据地方立法、规范性文件合法性审核"),
    ("政务服务处", "一网通办、政务服务大厅窗口管理、事项标准化"),
    ("数据资源处", "政务数据目录、共享交换、数据开放、数据治理"),
    ("电子政务处", "政务云、网站群、统一身份认证、电子证照库"),
    ("网络安全科", "等级保护、安全运维、日志审计、应急响应"),
    ("12345热线中心", "12345 政务服务便民热线受理、派单、督办"),
    ("信息中心", "机房与网络运维、数据库、视频会议、城市运行指挥中心技术保障"),
    ("人事处", "干部人事、教育培训"),
    ("计划财务处", "预算、采购、合同、资产"),
]
DEPT_NAMES = [d for d, _ in DEPTS]

# ---------------------------------------------------------------- 人员（45 名）
# (姓名, 拼音账号, 部门, 岗位, 工号)
_STAFF = [
    ("周振华", "zhouzhenhua", "局领导", "局长", "LS0001"),
    ("沈立群", "shenliqun", "局领导", "副局长（分管数据资源、电子政务）", "LS0002"),
    ("韩雪梅", "hanxuemei", "局领导", "副局长（分管政务服务、12345 热线）", "LS0003"),
    ("顾明远", "gumingyuan", "办公室", "主任", "LS0101"),
    ("陶婉清", "taowanqing", "办公室", "文秘科科长", "LS0102"),
    ("罗佳音", "luojiayin", "办公室", "机要收发员（公文交换系统）", "LS0103"),
    ("钱志刚", "qianzhigang", "办公室", "综合保障科科员", "LS0104"),
    ("林书言", "linshuyan", "政策法规处", "处长", "LS0201"),
    ("柯雨桐", "keyutong", "政策法规处", "法制审核员", "LS0202"),
    ("苏建平", "sujianping", "政务服务处", "处长", "LS0301"),
    ("何晓岚", "hexiaolan", "政务服务处", "一网通办运营主管", "LS0302"),
    ("杜文涛", "duwentao", "政务服务处", "窗口管理科科长", "LS0303"),
    ("蒋慧敏", "jianghuimin", "政务服务处", "事项标准化专员", "LS0304"),
    ("许航", "xuhang", "数据资源处", "处长", "LS0401"),
    ("宋婧", "songjing", "数据资源处", "数据共享科科长", "LS0402"),
    ("梁子豪", "liangzihao", "数据资源处", "数据开放专员", "LS0403"),
    ("唐若琳", "tangruolin", "数据资源处", "数据目录管理员", "LS0404"),
    ("董凯文", "dongkaiwen", "数据资源处", "数据治理工程师", "LS0405"),
    ("曹振宇", "caozhenyu", "电子政务处", "处长", "LS0501"),
    ("邵凌峰", "shaolingfeng", "电子政务处", "政务云管理员", "LS0502"),
    ("范思远", "fansiyuan", "电子政务处", "网站群管理员", "LS0503"),
    ("汪晨曦", "wangchenxi", "电子政务处", "统一身份认证平台管理员", "LS0504"),
    ("秦海波", "qinhaibo", "电子政务处", "电子证照库管理员", "LS0505"),
    ("魏国栋", "weiguodong", "网络安全科", "科长", "LS0601"),
    ("卢一鸣", "luyiming", "网络安全科", "安全运维工程师", "LS0602"),
    ("姚佳琪", "yaojiaqi", "网络安全科", "等级保护专员", "LS0603"),
    ("孟繁星", "mengfanxing", "网络安全科", "安全审计员", "LS0604"),
    ("薛红英", "xuehongying", "12345热线中心", "主任", "LS0701"),
    ("冯小燕", "fengxiaoyan", "12345热线中心", "话务班长", "LS0702"),
    ("贺丽娟", "helijuan", "12345热线中心", "工单督办员", "LS0703"),
    ("段雨婷", "duanyuting", "12345热线中心", "话务员", "LS0704"),
    ("黎建业", "lijianye", "12345热线中心", "热线系统管理员", "LS0705"),
    ("陈启航", "chenqihang", "信息中心", "主任", "LS0801"),
    ("高远", "gaoyuan", "信息中心", "机房运维组组长", "LS0802"),
    ("叶子健", "yezijian", "信息中心", "网络工程师", "LS0803"),
    ("方振东", "fangzhendong", "信息中心", "数据库管理员", "LS0804"),
    ("熊磊", "xionglei", "信息中心", "系统运维工程师", "LS0805"),
    ("白雅静", "baiyajing", "信息中心", "视频会议保障工程师", "LS0806"),
    ("邹浩然", "zouhaoran", "信息中心", "城市运行指挥中心值班工程师", "LS0807"),
    ("江涛", "jiangtao", "信息中心", "电子印章系统管理员", "LS0808"),
    ("孔令仪", "konglingyi", "人事处", "处长", "LS0901"),
    ("吕萌", "lvmeng", "人事处", "人事专员", "LS0902"),
    ("钟秀琴", "zhongxiuqin", "计划财务处", "处长", "LS1001"),
    ("尹丹", "yindan", "计划财务处", "会计", "LS1002"),
    ("万俊杰", "wanjunjie", "计划财务处", "采购与合同管理员", "LS1003"),
]


class Person:
    def __init__(self, name, acct, dept, title, emp_id, org=ORG, domain=DOMAIN):
        self.name, self.acct, self.dept, self.title, self.emp_id, self.org = name, acct, dept, title, emp_id, org
        r = random.Random("government/profile/person/" + acct)
        self.mobile = ids.mobile(r)
        self.email = "%s@%s" % (acct, domain)
        self.ext = "%s-8601%04d" % (AREA, 2000 + int(emp_id[2:]) % 8000) if emp_id.startswith("LS") else ""
        self.birth = dt.date(1968, 1, 1) + dt.timedelta(days=r.randrange(0, 365 * 30))
        self.id_card = ids.id_card(r, region=REGION if r.random() < 0.6 else r.choice(ids.REGIONS), birth=self.birth)

    def __repr__(self):
        return "Person(%s)" % self.name


STAFF = [Person(*s) for s in _STAFF]
BY_NAME = {p.name: p for p in STAFF}


def S(name: str) -> Person:
    return BY_NAME[name]


def staff_of(dept: str):
    return [p for p in STAFF if p.dept == dept]


# ---------------------------------------------------------------- 外部合作方（6 家虚构厂商）
def _corp_uscc(key: str, region: str) -> str:
    return ids.uscc(random.Random("government/profile/vendor/" + key), region)


VENDORS = {
    "qinghuang": dict(name="青篁信息技术有限公司", short="青篁信息", domain="qinghuang-it.example",
                      uscc=_corp_uscc("qinghuang", "330106"),
                      scope="一网通办政务服务平台、政务数据共享交换平台、网站群的承建与运维"),
    "qiyun": dict(name="栖云数据科技有限公司", short="栖云数据", domain="qiyun-cloud.example",
                  uscc=_corp_uscc("qiyun", "320106"), scope="临澜市政务云（一期、二期）运营服务"),
    "tuochuan": dict(name="拓川网络安全技术有限公司", short="拓川安全", domain="tuochuan-sec.example",
                     uscc=_corp_uscc("tuochuan", "310115"), scope="网络安全等级保护测评、渗透测试、应急响应"),
    "shenghui": dict(name="声汇通信服务有限公司", short="声汇通信", domain="shenghui-tel.example",
                     uscc=_corp_uscc("shenghui", "340104"), scope="12345 热线话务外包与 CTI 呼叫中心系统维护"),
    "hengyin": dict(name="衡印数字认证有限公司", short="衡印认证", domain="hengyin-ca.example",
                    uscc=_corp_uscc("hengyin", "110105"), scope="电子印章系统、政务 CA 与签章服务器"),
    "yingchuan": dict(name="映川视讯科技有限公司", short="映川视讯", domain="yingchuan-av.example",
                      uscc=_corp_uscc("yingchuan", "440305"), scope="全市视频会议系统（MCU、终端）维保"),
}
_VSTAFF = [
    ("吴启明", "wuqiming", "qinghuang", "项目经理"),
    ("贾晓峰", "jiaxiaofeng", "qinghuang", "驻场运维工程师"),
    ("欧阳俊", "ouyangjun", "qinghuang", "开发工程师"),
    ("邓佳怡", "dengjiayi", "qiyun", "客户经理"),
    ("彭博", "pengbo", "qiyun", "云平台运维工程师"),
    ("夏文斌", "xiawenbin", "tuochuan", "高级测评师"),
    ("侯思琪", "housiqi", "tuochuan", "测评项目负责人"),
    ("雷宏", "leihong", "shenghui", "热线外包现场经理"),
    ("史晨", "shichen", "shenghui", "CTI 工程师"),
    ("蔡明哲", "caimingzhe", "hengyin", "签章系统工程师"),
    ("袁野", "yuanye", "yingchuan", "视频会议工程师"),
]
VSTAFF = [Person(n, a, VENDORS[v]["name"], t, "", org=VENDORS[v]["name"], domain=VENDORS[v]["domain"])
          for n, a, v, t in _VSTAFF]
for _p, (_n, _a, _v, _t) in zip(VSTAFF, _VSTAFF):
    _p.vendor = _v
    BY_NAME[_p.name] = _p

# ---------------------------------------------------------------- 委办局（数据共享对接单位，虚构）
_AGENCIES = [
    ("gaj", "临澜市公安局", "李振宁", "330110"),
    ("rsj", "临澜市人力资源和社会保障局", "何慧", "330110"),
    ("scjgj", "临澜市市场监督管理局", "赵立军", "330110"),
    ("wjw", "临澜市卫生健康委员会", "孙婷婷", "330110"),
    ("zrzyj", "临澜市自然资源和规划局", "钱峰", "330110"),
    ("zjj", "临澜市住房和城乡建设局", "周宁", "330110"),
    ("mzj", "临澜市民政局", "吴倩", "330110"),
    ("ybj", "临澜市医疗保障局", "郑凯", "330110"),
    ("jyj", "临澜市教育局", "王磊", "330110"),
    ("bdc", "临澜市不动产登记中心", "刘洋", "330110"),
]


class Agency:
    def __init__(self, code, name, contact, region):
        r = random.Random("government/profile/agency/" + code)
        self.code, self.name, self.contact = code, name, contact
        self.uscc = _agency_uscc(r, region)
        self.contact_mobile = ids.mobile(r)
        self.app_key = "LLGX%s%s" % (code.upper(), "".join(r.choice("0123456789ABCDEF") for _ in range(12)))
        self.app_secret = "".join(r.choice(string.ascii_letters + string.digits) for _ in range(32))
        self.ip = "10.61.%d.%d" % (r.choice((180, 181, 182)), r.randrange(10, 240))   # 委办局前置机（经政务外网 NAT）

    def __repr__(self):
        return "Agency(%s)" % self.name


AGENCIES = [Agency(*a) for a in _AGENCIES]
AG = {a.code: a for a in AGENCIES}
AG_DOMAIN = "linlan-gov.example"      # 委办局统一使用市级政务域名 <code>.linlan-gov.example（虚构）


def ag_domain(code: str) -> str:
    """委办局域名唯一写法：rsj.linlan-gov.example 等。"""
    return "%s.%s" % (code, AG_DOMAIN)


# 委办局技术联系人（画像固定一份，压缩包申请材料、盖章申请表扫描件共用同一手机号）
AG_TECH = {
    "rsj": ("何建兵", ids.mobile(random.Random("government/profile/agency-tech/rsj"))),
    "ybj": ("徐国强", ids.mobile(random.Random("government/profile/agency-tech/ybj"))),
    "scjgj": ("范丽敏", ids.mobile(random.Random("government/profile/agency-tech/scjgj"))),
}

# 共享平台联调测试密钥（rst 接口规范示例与会议纪要批注共用同一对，与各单位生产 appKey 严格区分）
GW_TEST_APPKEY = "LLGXTESTA6855AB8BB9E"
GW_TEST_SECRET = "wkZfDsBMq3Vh7NzK9pXw2RtY6cJ5eL8s"

# ---------------------------------------------------------------- 全局业务真值（各文件引用同一组数字）
TRUTH = {
    "share_depts": 46,          # 接入共享平台的市级部门数（等保检查通知、纪要、请示、汇报一致）
    "districts": 7,             # 接入的区县数
    "catalog_total": 1286,      # 全市累计编目政务数据资源数（纪要、运维手册一致）
    "api_total": 412,           # 共享平台发布接口数
    "calls_jan_may_wan": 2317,  # 2026 年 1—5 月接口调用（万次）
    "calls_day_avg_wan": 15.3,  # 1—5 月日均调用（万次）
    "calls_month_avg_wan": 463, # 月均接口调用（万次）
    "cloud_depts": 46,          # 政务云承载的市级部门数（请示、汇报一致）
    "cloud_systems": 213,       # 政务云承载的业务系统数
    "cloud_phase1": 2021,       # 政务云一期建成年份
    "cloud_phase2": 2024,       # 政务云二期扩容年份
    "hotline_aug_calls_wan": "18.6",   # 8 月接听来电总量（万个，例会口径）
    "hotline_aug_cases_wan": "9.1",    # 8 月登记受理群众诉求（万件，例会口径；来电 → 登记受理 → 派单三层口径）
    "hotline_aug_orders_wan": "4.2",   # 8 月派发工单（万件，例会口径）
    "hotline_aug_connect": 96.3,       # 8 月接通率
    "hotline_aug_ontime": 97.6,        # 8 月工单按期办结率
    "hotline_aug_satisfy": 95.4,       # 8 月群众满意率
    "hotline_sep_cases": 92517,        # 9 月受理量（件，月报口径）
    "hotline_oct_cases": 96284,        # 10 月登记受理群众诉求（件，月报口径）
    "hotline_oct_calls_wan": "19.4",   # 10 月接听来电总量（万个，月报口径）
    "hotline_ontime": 97.8,            # 10 月工单按时办结率
    "hotline_satisfy": 93.4,           # 10 月群众满意率
    "hotline_repeat": 6.2,             # 10 月重复来电占比
    "hotline_seats": 24,               # 坐席数 Z101—Z124
}

# ---------------------------------------------------------------- 业务系统（16 个）
SYSTEMS = {
    "zwfw": dict(name="一网通办政务服务平台", host="zwfw-app01", domain="zwfw." + DOMAIN, ip="10.61.20.11",
                 ip2="10.61.20.12", db="MySQL 8.0", db_host="10.61.30.21", db_port=3306, db_name="zwfw_prod",
                 db_user="zwfw_app", db_pwd="Zwfw#Db2026m", admin="zwfw_admin", owner="何晓岚", vendor="qinghuang"),
    "share": dict(name="政务数据共享交换平台", host="sjgx-app01", domain="share." + DOMAIN, ip="10.61.21.15",
                  gw_ip="10.61.21.20", gw_domain="api." + DOMAIN, db="Oracle 19c", db_host="10.61.30.31", db_port=1521,
                  db_name="SJGX", db_user="sjgx_app", admin="sjgx_admin", owner="宋婧", vendor="qinghuang"),
    "dzzz": dict(name="电子证照库", host="dzzz-app01", domain="dzzz." + DOMAIN, ip="10.61.22.10", db="PostgreSQL 14",
                 db_host="10.61.30.41", db_port=5432, db_name="license_db", db_user="dzzz_app", db_pwd="Dzzz@Pg2026",
                 admin="dzzz_admin", owner="秦海波", vendor="qinghuang"),
    "ids": dict(name="统一身份认证平台", host="ids-app01", domain="ids." + DOMAIN, ip="10.61.23.10", ldap="10.61.23.15",
                db="MySQL 8.0", db_host="10.61.30.22", db_port=3306, db_name="uias", db_user="uias_app",
                db_pwd="Uias#My2026", admin="ids_admin", owner="汪晨曦", vendor="qinghuang"),
    "rx": dict(name="12345热线系统", host="rx-app01", domain="rx12345." + DOMAIN, ip="10.61.24.10", cti="10.61.24.20",
               rec="10.61.24.30", db="SQL Server 2019", db_host="10.61.30.51", db_port=1433, db_name="HotlineDB",
               db_user="rx_app", db_pwd="Rx#Mssql2026", admin="rx_admin", owner="黎建业", vendor="shenghui"),
    "cloud": dict(name="政务云管理平台", host="cmp-mgr01", domain="cloud." + DOMAIN, ip="10.61.10.5", db="MySQL 8.0",
                  db_host="10.61.30.23", db_port=3306, db_name="cmp", admin="cloudadmin", owner="邵凌峰", vendor="qiyun"),
    "gwjh": dict(name="公文交换系统", host="gwjh-app01", domain="gwjh." + DOMAIN, ip="10.61.25.10", db="Oracle 19c",
                 db_host="10.61.30.32", db_port=1521, db_name="GWDB", db_user="gw_app", db_pwd="Gwjh@Ora2026",
                 admin="gw_admin", owner="罗佳音", vendor="qinghuang"),
    "vmeet": dict(name="视频会议系统", host="mcu01", domain="meeting." + DOMAIN, ip="10.61.26.10", mcu="10.61.26.11",
                  admin="mcuadmin", owner="白雅静", vendor="yingchuan"),
    "cms": dict(name="网站群管理系统", host="cms-web01", domain="cms." + DOMAIN, portal="www." + DOMAIN,
                ip="10.61.27.10", ip2="10.61.27.11", db="MySQL 5.7", db_host="10.61.30.24", db_port=3306,
                db_name="cms_site", db_user="cms_app", db_pwd="Cms#Site2026", admin="cms_admin", owner="范思远",
                vendor="qinghuang"),
    "open": dict(name="数据开放平台", host="opendata-app01", domain="data." + DOMAIN, ip="10.61.28.10",
                 db="PostgreSQL 14", db_host="10.61.30.42", db_port=5432, db_name="opendata", db_user="od_app",
                 db_pwd="Od#Pg2026x", admin="od_admin", owner="梁子豪", vendor="qinghuang"),
    "ioc": dict(name="城市运行指挥中心（IOC）", host="ioc-app01", domain="ioc." + DOMAIN, ip="10.61.29.10",
                redis="10.61.29.20", kafka="10.61.29.21", db="MySQL 8.0", db_host="10.61.30.25", db_port=3306,
                db_name="ioc", admin="ioc_admin", owner="邹浩然", vendor="qinghuang"),
    "seal": dict(name="电子印章系统", host="seal-app01", domain="seal." + DOMAIN, ip="10.61.25.30", hsm="10.61.25.31",
                 db="MySQL 8.0", db_host="10.61.30.26", db_port=3306, db_name="seal_db", admin="seal_admin",
                 owner="江涛", vendor="hengyin"),
    "oa": dict(name="协同办公系统（OA）", host="oa-app01", domain="oa." + DOMAIN, ip="10.61.25.50", admin="oaadmin",
               owner="顾明远", vendor="qinghuang"),
    "bastion": dict(name="运维堡垒机", host="bastion01", domain="bastion." + DOMAIN, ip="10.61.5.10", admin="admin",
                    owner="卢一鸣", vendor=None),
    "soc": dict(name="安全日志审计平台", host="soc01", domain="soc." + DOMAIN, ip="10.61.5.30", admin="socadmin",
                owner="孟繁星", vendor="tuochuan"),
    "mail": dict(name="邮件系统", host="mail01", domain="mail." + DOMAIN, ip="10.61.5.20", admin="postmaster",
                 owner="熊磊", vendor=None),
}


def SYS(k: str) -> dict:
    return SYSTEMS[k]


# ---------------------------------------------------------------- 网络
NET = {
    "all": "10.61.0.0/16",
    "mgmt": "10.61.1.0/24",        # 网络设备带内管理
    "ops": "10.61.5.0/24",         # 运维管理区（堡垒机、审计、AD、NTP、DNS）
    "cloud": "10.61.10.0/24",      # 政务云管理网
    "app_zwfw": "10.61.20.0/24", "app_share": "10.61.21.0/24", "app_dzzz": "10.61.22.0/24",
    "app_ids": "10.61.23.0/24", "app_rx": "10.61.24.0/24", "app_oa": "10.61.25.0/24", "video": "10.61.26.0/24",
    "app_cms": "10.61.27.0/24", "app_open": "10.61.28.0/24", "app_ioc": "10.61.29.0/24",
    "db": "10.61.30.0/24",         # 数据库区
    "office": "10.61.40.0/22",     # 机关办公终端
    "seat": "10.61.50.0/24",       # 12345 坐席
    "dmz": "10.61.60.0/24",        # 互联网 DMZ（反向代理、VPN 服务端）
    "vpn_pool": "10.61.100.0/24",  # SSL VPN 地址池
    "egov": "10.61.180.0/22",      # 委办局前置机（政务外网 NAT 映射段）
    "wg_police": "10.61.250.0/30",  # 与市公安局数据专线（WireGuard）
}
DEV = {
    "core1": dict(name="LL-CORE-SW01", ip="10.61.1.1", style="华为 VRP", model="CE12808"),
    "core2": dict(name="LL-CORE-SW02", ip="10.61.1.2", style="华为 VRP", model="CE12808"),
    "fw1": dict(name="LL-FW-01", ip="10.61.1.11", style="FortiGate", model="FG-1800F", outside="203.0.113.2"),
    "fw2": dict(name="LL-FW-02", ip="10.61.1.12", style="FortiGate", model="FG-1800F"),
    "agg_oa": dict(name="LL-AGG-OA-01", ip="10.61.1.21", style="H3C Comware 7", model="S7506X"),
    "rtr": dict(name="LL-RTR-EXT-01", ip="10.61.1.31", style="Cisco IOS", model="ISR4451", uplink="198.51.100.2"),
    "acc_rx": dict(name="LL-ACC-RX-01", ip="10.61.1.41", style="H3C Comware 5", model="S5560"),
}
SVC = {"ntp": "10.61.5.1", "dns1": "10.61.5.2", "dns2": "10.61.5.3", "syslog": "10.61.5.30", "tacacs": "10.61.5.40",
       "dc01": "10.61.5.50", "fs01": "10.61.5.60", "nas": "10.61.5.70", "ovpn": "10.61.60.20", "proxy": "10.61.60.10"}
FS01 = "fs01." + DOMAIN
PUBLIC = {"telecom_net": "203.0.113.0/28", "telecom_gw": "203.0.113.1", "fw_out": "203.0.113.2",
          "www": "203.0.113.10", "zwfw": "203.0.113.11", "api": "203.0.113.12", "data": "203.0.113.13",
          "vpn": "203.0.113.20", "mail": "203.0.113.25", "unicom_net": "198.51.100.0/29",
          "unicom_gw": "198.51.100.1", "rtr_up": "198.51.100.2", "police_wg": "198.51.100.6"}

# ---------------------------------------------------------------- 共享凭据（口令复用组与加密文件口令）
CRED = {
    # 复用组 A：共享平台 Oracle 应用账号 sjgx_app
    "share_db": "Sjgx@Ora2026!",
    # 复用组 B：运维共享 VPN 账号 ops_shared
    "vpn_ops": "Llsj#Vpn0618",
    # 复用组 C：政务云虚拟机模板 root 口令
    "cloud_root": "YunPing@2026#",
    # 复用组 D：统一身份认证平台新账号初始口令（统一初始口令，12 位但属"单位简称+年份"弱模式，首次登录强制修改）
    "init_pwd": "Linlan@2026!",
    # 加密文件的打开口令（写在口令通知、邮件、IM 截图里）
    "zip_rx": "Rx2026#Zjmd",
    "pdf_gxpz": "Gxpz@1021#",
    "docx_budget": "Ysqs#2026Q4",
    "kdbx": "Llsj!Vault#2026",
    "p12_ids": "Ids@P12#2026",
    "pfx_seal": "Seal#Pfx2026",
    "jks": "changeit",
    # 其他
    "share_admin": "SjgxAdm#2026",
    "cms_admin": "Cms@Admin2025",
    "rx_sa": "Sa#Hotline2026",
    "seal_pin": "Hsm#Pin738251",
    "mcu_default": "123456",
    "ioc_redis": "Ioc#Redis2026",
    "snmp_ro": "Llsj-RO-2026",
    "snmp_rw": "Llsj-RW-Core9",
    "bastion_admin": "Bastion@Llsj26",
    # 城市运行指挥中心采集器：Kafka SASL 口令（与 Redis 口令一起出现在源码、TOML 与 redis.conf 里）
    "ioc_kafka": "Kfk#Ioc2026s",
    # 12345 坐席系统统一初始口令（12 位、统一发放、首次登录强制修改）
    "seat_init": "Hotline@2026",
}

VPN_OPS_USER = "ops_shared"
