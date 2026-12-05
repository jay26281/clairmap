"""澜川商业银行（虚构）单位画像：组织架构、人员、业务系统、网络、外部合作方、共享口令。

全部文件都引用这里的同一份数据：同一主机、账号、口令在不同文件里保持一致（口令复用也是真的复用）。
人员、单位、号码、口令全部虚构；域名只用 lanchuan-bank.example 及合作方 *.example；
内网 10.12.0.0/16，公网只用 192.0.2.0/24、198.51.100.0/24、203.0.113.0/24。
"""
from __future__ import annotations

import datetime as dt
import random

from fmtkit import ids
from fmtkit.conventions import INDUSTRIES

IND = "finance-bank"
_O = INDUSTRIES[IND]
FULL, SHORT, EN, DOM = _O["full_name"], _O["short_name"], _O["english_name"], _O["domain"]
USCC = ids.uscc(random.Random("%s/uscc" % IND))          # 与 Manifest 自动生成的 organization.uscc 相同
USCC_REGION = USCC[2:8]                                  # 本行统一社会信用代码的行政区划段，行内企业客户沿用同一虚构登记地
CITY = "澜川市"
HQ_ADDR = "澜川市滨江区望潮路 88 号澜川银行大厦"
HOTLINE = "95388"                                        # 虚构客服热线（95 开头服务号）
SWIFT = "LCCBCNBJ"                                       # 虚构
CNAPS_BANK_NO = "313581000017"                           # 虚构的大额支付行号


def d(y, m, day, hh=9, mm=0, ss=0):
    return dt.datetime(y, m, day, hh, mm, ss)


# ---------------------------------------------------------------- 组织架构（10 个部门）
DEPTS = [
    ("IT", "信息科技部", "系统运维、网络与安全、应用开发、数据管理"),
    ("OPS", "运行管理部", "柜面运营、支付清算、ATM 与自助设备管理"),
    ("RISK", "风险管理部", "信用风险、操作风险、授信审批"),
    ("CMP", "合规部", "合规审查、反洗钱、监管报送"),
    ("RTL", "零售银行部", "个人存贷款、电子银行、财富管理"),
    ("CORP", "公司银行部", "对公存贷款、企业网银、现金管理"),
    ("AUD", "审计部", "内部审计、信息科技审计"),
    ("GO", "办公室", "公文、档案、行政与对外联络"),
    ("FIN", "计划财务部", "财务核算、经营分析"),
    ("SEC", "安全保卫部", "安防监控、守押与加钞管理"),
]
DEPT_NAME = {c: n for c, n, _ in DEPTS}

# ---------------------------------------------------------------- 人员（44 名）
_PEOPLE = [
    # 姓名, 拼音, 部门代码, 岗位
    ("周振华", "zhouzhenhua", "IT", "信息科技部总经理"),
    ("林海涛", "linhaitao", "IT", "信息科技部副总经理（分管运维）"),
    ("陈立", "chenli", "IT", "系统运维组组长"),
    ("许嘉宁", "xujianing", "IT", "核心系统管理员"),
    ("何文斌", "hewenbin", "IT", "数据库管理员"),
    ("唐悦", "tangyue", "IT", "网络工程师"),
    ("宋子轩", "songzixuan", "IT", "网络工程师"),
    ("冯晓东", "fengxiaodong", "IT", "信息安全主管"),
    ("韩雪", "hanxue", "IT", "安全工程师"),
    ("赵俊峰", "zhaojunfeng", "IT", "渠道开发组组长"),
    ("吴思琪", "wusiqi", "IT", "移动开发工程师"),
    ("郑浩", "zhenghao", "IT", "后端开发工程师"),
    ("孙梓涵", "sunzihan", "IT", "数据仓库工程师"),
    ("蒋鹏", "jiangpeng", "IT", "支付系统管理员"),
    ("高明", "gaoming", "IT", "桌面运维工程师"),
    ("罗晨", "luochen", "IT", "中间件与云平台工程师"),
    ("黄建文", "huangjianwen", "OPS", "运行管理部总经理"),
    ("刘婷", "liuting", "OPS", "柜面业务主管"),
    ("杨帆", "yangfan", "OPS", "清算中心主管"),
    ("谢玲", "xieling", "OPS", "ATM 管理员"),
    ("马超", "machao", "OPS", "网点运营专员"),
    ("曹立新", "caolixin", "RISK", "风险管理部总经理"),
    ("彭雨晴", "pengyuqing", "RISK", "信用风险经理"),
    ("邓凯", "dengkai", "RISK", "操作风险经理"),
    ("曾海燕", "zenghaiyan", "CMP", "合规部总经理"),
    ("袁志国", "yuanzhiguo", "CMP", "反洗钱岗"),
    ("潘欣怡", "panxinyi", "CMP", "反洗钱分析师"),
    ("于涛", "yutao", "CMP", "监管报送岗"),
    ("蔡静", "caijing", "RTL", "零售银行部总经理"),
    ("钟磊", "zhonglei", "RTL", "个人信贷经理"),
    ("程丽", "chengli", "RTL", "电子银行产品经理"),
    ("苏婷婷", "sutingting", "RTL", "理财经理"),
    ("魏强", "weiqiang", "CORP", "公司银行部总经理"),
    ("吕娜", "lvna", "CORP", "对公客户经理"),
    ("丁伟", "dingwei", "CORP", "企业网银产品经理"),
    ("任国庆", "renguoqing", "AUD", "审计部总经理"),
    ("沈敏", "shenmin", "AUD", "信息科技审计师"),
    ("姚红梅", "yaohongmei", "GO", "办公室主任"),
    ("卢婷", "luting", "GO", "文秘"),
    ("姜宇", "jiangyu", "GO", "档案管理员"),
    ("崔建华", "cuijianhua", "FIN", "计划财务部总经理"),
    ("谭秀英", "tanxiuying", "FIN", "会计主管"),
    ("陆刚", "lugang", "SEC", "安全保卫部主管"),
    ("汪洋", "wangyang", "SEC", "加钞押运调度员"),
]


def _build_people():
    rng = random.Random("%s/profile/people" % IND)
    out, no = [], 10213
    for name, py, dept, title in _PEOPLE:
        no += rng.randrange(3, 37)
        out.append(dict(name=name, py=py, dept=dept, dept_name=DEPT_NAME[dept], title=title,
                        emp="LC%05d" % no, mobile=ids.mobile(rng), email="%s@%s" % (py, DOM),
                        ext="8%03d" % rng.randrange(100, 999)))
    return out


PEOPLE = _build_people()
P = {p["name"]: p for p in PEOPLE}


def person(name):
    return P[name]


# ---------------------------------------------------------------- 分支机构
BRANCHES = [
    ("0101", "澜川分行营业部", "滨江区望潮路 88 号"), ("0102", "城东支行", "东湖区解放东路 216 号"),
    ("0103", "城西支行", "西陵区文汇路 45 号"), ("0104", "高新区支行", "高新区创业大道 1688 号"),
    ("0105", "滨江支行", "滨江区江滨北路 9 号"), ("0106", "港区支行", "港区海港大道 302 号"),
    ("0107", "清河支行", "清河县人民路 77 号"), ("0108", "临江支行", "临江镇沿江路 15 号"),
]
BRANCH_NAME = dict((b[0], b[1]) for b in BRANCHES)

# ---------------------------------------------------------------- 姓名池（全部虚构组合）：先定性别、再从对应性别的名字池取名，与证件性别位一致
_SURNAMES = ["王", "李", "张", "刘", "陈", "杨", "黄", "赵", "吴", "周", "徐", "孙", "马", "朱", "胡", "郭", "何",
             "林", "罗", "郑", "梁", "谢", "宋", "唐", "许", "韩", "冯", "邓", "曹", "彭", "曾", "肖", "田", "董",
             "袁", "潘", "于", "蒋", "蔡", "余", "杜", "叶", "程", "苏", "魏", "吕", "丁", "任", "沈", "姚", "卢",
             "姜", "崔", "钟", "谭", "陆", "汪", "范", "金", "石", "廖", "贾", "夏", "傅", "方", "邹", "熊", "白"]
_MALE_GIVEN1 = ["浩", "宇", "伟", "磊", "洋", "勇", "明", "超", "涛", "鹏", "华", "峰", "辉", "晨", "阳", "凯",
                "正", "康", "健", "刚", "平", "辉", "军", "亮", "强", "斌", "杰", "良"]
_MALE_GIVEN2 = ["俊杰", "子轩", "志强", "建军", "博文", "天佑", "梓豪", "浩然", "志远", "德海", "国栋", "文博",
                "一鸣", "思远", "家旺", "立诚", "永康", "嘉树", "景行", "泽宇"]
_FEMALE_GIVEN1 = ["婷", "雪", "丽", "娟", "芳", "燕", "敏", "静", "慧", "颖", "彤", "琳", "娜", "洁", "霞", "蕾",
                  "薇", "晗", "玥", "冉"]
_FEMALE_GIVEN2 = ["雅静", "欣怡", "梦琪", "丽华", "晓红", "玉兰", "思琪", "梦洁", "雪晴", "佳琪", "语嫣", "海燕",
                  "丽娜", "春梅", "丹丹", "倩云", "秋霞", "玉婷", "书兰", "诗涵"]


def cn_name(rng: random.Random, male: bool) -> str:
    """按性别取一个虚构中文姓名（先定性别再取名，与证件性别位保持一致）。"""
    if male:
        given = rng.choice(_MALE_GIVEN1) if rng.random() < 0.45 else rng.choice(_MALE_GIVEN2)
    else:
        given = rng.choice(_FEMALE_GIVEN1) if rng.random() < 0.45 else rng.choice(_FEMALE_GIVEN2)
    return rng.choice(_SURNAMES) + given


# ---------------------------------------------------------------- 柜员名单（唯一事实来源：重置记录 / 截图 / 邮件附件 / 用户表导出 / 终端缓存都从这里取人）
# 柜员号 = "T" + 网点两位代号（branch_no 后两位）+ 三位流水，如 T02001 属城东支行（0102）。
_TELLER_PER_BRANCH = {"0101": 6, "0102": 7, "0103": 6, "0104": 6, "0105": 5, "0106": 5, "0107": 5, "0108": 4}


def _build_tellers():
    rng = random.Random("%s/profile/tellers" % IND)
    out, used = [], set()
    for bno, bname, _addr in BRANCHES:
        code = bno[2:]
        for i in range(1, _TELLER_PER_BRANCH[bno] + 1):
            male = rng.random() < 0.4
            nm = cn_name(rng, male)
            while nm in used:
                nm = cn_name(rng, rng.random() < 0.4)
            used.add(nm)
            out.append(dict(no="T%s%03d" % (code, i), name=nm, gender="男" if male else "女",
                            branch_no=bno, branch=bname, mobile=ids.mobile(rng)))
    return out


TELLERS = _build_tellers()
TELLER_DEFAULT_PW = "Lc123456"           # 与 CRED["teller_default"] 相同，供需要字面量的模块引用


# ---------------------------------------------------------------- ATM 终端 → 网点固定映射（58 台，不规则分布；台账 / 截图 / 大屏都从这里取值）
# (起始终端号, 结束终端号, 网点代号)；终端号 LCB-ATM1001 起连续编号。
_ATM_RANGES = [
    (1001, 1001, "0101"), (1002, 1004, "0102"), (1005, 1008, "0101"), (1009, 1013, "0102"),
    (1014, 1016, "0103"), (1017, 1019, "0104"), (1020, 1021, "0105"), (1022, 1025, "0106"),
    (1026, 1029, "0107"), (1030, 1032, "0108"), (1033, 1036, "0103"), (1037, 1040, "0107"),
    (1041, 1045, "0105"), (1046, 1050, "0101"), (1051, 1054, "0102"), (1055, 1058, "0104"),
]


def _build_atms():
    out = {}
    for lo, hi, bno in _ATM_RANGES:
        for no in range(lo, hi + 1):
            n = no - 1001
            addr = 10 + n * 4                              # 终端 IP 落在 10.12.32.0/23（ATM 终端接入网段）
            out[no] = dict(no=no, tid="LCB-ATM%d" % no, branch_no=bno, branch=BRANCH_NAME[bno],
                           ip="10.12.%d.%d" % (32 + addr // 256, addr % 256))
    return out


ATMS = _build_atms()
ATM_COUNT = len(ATMS)


def atm(no: int) -> dict:
    return ATMS[no]


def atm_ip(no: int) -> str:
    return ATMS[no]["ip"]

# ---------------------------------------------------------------- 业务系统（14 个）
SYSTEMS = {
    "CORE": dict(name="新一代核心账务系统", domain="core." + DOM, app=["10.12.10.11", "10.12.10.12"],
                 db="Oracle 19c RAC", db_hosts=["10.12.20.11", "10.12.20.12"], db_scan="coredb-scan." + DOM,
                 db_name="COREDB", port=1521, db_user="core_app", admin="coreadm", vendor="HX", owner="许嘉宁"),
    "TELLER": dict(name="柜面系统", domain="teller." + DOM, app=["10.12.10.31"], db="Oracle 19c",
                   db_hosts=["10.12.20.21"], db_name="TLRDB", port=1521, db_user="tlr_app", db_pw="Tlr#App2026",
                   admin="tlradmin", owner="刘婷"),
    "EBANK": dict(name="个人网银与手机银行", domain="ebank." + DOM, mbank="mbank-api." + DOM,
                  app=["10.12.50.21", "10.12.50.22"], public="203.0.113.21", db="MySQL 8.0",
                  db_hosts=["10.12.21.31"], db_name="ebankdb", port=3306, db_user="ebank_app",
                  db_pw="Eb@nkApp2026", admin="ebank_ops", owner="程丽"),
    "CEBANK": dict(name="企业网银", domain="corp." + DOM, app=["10.12.50.41"], public="203.0.113.22",
                   db="MySQL 8.0", db_hosts=["10.12.21.41"], db_name="cebankdb", port=3306, db_user="cebank_app",
                   db_pw="Ceb#App2026", admin="cebank_ops", owner="丁伟"),
    "LOAN": dict(name="信贷管理系统", domain="loan." + DOM, app=["10.12.11.21"], db="Oracle 19c",
                 db_hosts=["10.12.20.31"], db_name="LOANDB", port=1521, db_user="loan_app", db_pw="Loan#App2026",
                 admin="loanadm", owner="彭雨晴"),
    "AML": dict(name="反洗钱监测系统", domain="aml." + DOM, app=["10.12.11.41"], db="PostgreSQL 14",
                db_hosts=["10.12.21.51"], db_name="amldb", port=5432, db_user="aml_app", db_pw="Aml#Pg2026",
                admin="aml_admin", owner="袁志国"),
    "PAYFE": dict(name="支付清算前置系统", domain="payfe." + DOM, app=["10.12.30.11", "10.12.30.12"],
                  db="Oracle 19c", db_hosts=["10.12.20.41"], db_name="PAYDB", port=1521, db_user="payfe_app",
                  db_pw="PayFe#Db2026", admin="payops", owner="蒋鹏", vendor="BR"),
    "ATMP": dict(name="ATM 前置与监控系统", domain="atmp." + DOM, app=["10.12.31.11"], db="SQL Server 2019",
                 db_hosts=["10.12.21.71"], db_name="ATMDB", port=1433, db_user="atmp_app", db_pw="AtmpDb#2026",
                 admin="atmadmin", owner="谢玲", vendor="HT"),
    "CREDIT": dict(name="征信报送系统", domain="credit." + DOM, app=["10.12.11.61"], db="Oracle 19c",
                   db_hosts=["10.12.20.51"], db_name="CRSDB", port=1521, db_user="crs_app", db_pw="Crs#Rpt2026",
                   admin="crs_admin", owner="于涛"),
    "IAM": dict(name="统一身份认证平台", domain="sso." + DOM, app=["10.12.12.11"], ldap="ldap." + DOM,
                ldap_ip="10.12.12.15", db="MySQL 8.0", db_hosts=["10.12.21.81"], db_name="iamdb", port=3306,
                db_user="iam_app", db_pw="Iam#Sso2026", admin="iam_admin", owner="冯晓东",
                bind_dn="cn=svc_sso,ou=svc,dc=lanchuan-bank,dc=example", bind_pw="Ldap#Bind2026"),
    "EDW": dict(name="数据仓库", domain="edw." + DOM, app=["10.12.13.21"], db="Greenplum 6",
                db_hosts=["10.12.22.11"], db_name="edw", port=5432, db_user="etl_user", db_pw="Edw#Etl2026",
                admin="gpadmin", owner="孙梓涵", vendor="YQ"),
    "BASTION": dict(name="运维堡垒机", domain="bastion." + DOM, app=["10.12.1.20"], admin="bastion_admin",
                    owner="陈立"),
    "REGRPT": dict(name="监管报送平台", domain="regrpt." + DOM, app=["10.12.11.81"], db="Oracle 19c",
                   db_hosts=["10.12.20.61"], db_name="RPTDB", port=1521, db_user="rpt_app", db_pw="Rpt#East2026",
                   admin="rpt_admin", owner="于涛"),
    "OA": dict(name="协同办公系统", domain="oa." + DOM, app=["10.12.14.11"], owner="姚红梅"),
}


def sysname(code):
    return SYSTEMS[code]["name"]


# ---------------------------------------------------------------- 网络
NET_CIDR = "10.12.0.0/16"
SEGMENTS = [
    ("10.12.0.0/24", "网络设备管理网"), ("10.12.1.0/24", "运维管理区"), ("10.12.10.0/24", "核心业务区"),
    ("10.12.11.0/24", "管理类业务区"), ("10.12.12.0/24", "认证服务区"), ("10.12.13.0/24", "数据分析区"),
    ("10.12.14.0/24", "办公应用区"), ("10.12.20.0/24", "Oracle 数据库区"), ("10.12.21.0/24", "开源数据库区"),
    ("10.12.22.0/24", "数据仓库存储区"), ("10.12.30.0/24", "支付清算前置区"), ("10.12.31.0/24", "ATM 前置区"),
    ("10.12.32.0/23", "ATM 终端接入网段"),
    ("10.12.50.0/24", "互联网 DMZ"), ("10.12.64.0/24", "同城灾备中心"), ("10.12.100.0/24", "总行办公网"),
    ("10.12.120.0/24", "分支机构互联"), ("10.12.240.0/24", "SSL VPN 地址池"),
    ("10.12.241.0/24", "厂商 WireGuard 运维地址池"),
]
DEVICES = {
    "LCB-CORE-SW01": dict(vendor="华为", model="CE6881-48S6CQ", ip="10.12.0.1", role="数据中心核心交换机（主）",
                          loc="总行 A 栋 3F 主机房 R07"),
    "LCB-CORE-SW02": dict(vendor="华为", model="CE6881-48S6CQ", ip="10.12.0.2", role="数据中心核心交换机（备）",
                          loc="总行 A 栋 3F 主机房 R08"),
    "LCB-DC-AGG01": dict(vendor="H3C", model="S6850-56HF", ip="10.12.0.11", role="服务器区汇聚交换机",
                         loc="总行 A 栋 3F 主机房 R11"),
    "LCB-FW-DMZ01": dict(vendor="FortiGate", model="FG-600E", ip="10.12.0.21", role="互联网 DMZ 防火墙",
                         loc="总行 A 栋 3F 主机房 R02"),
    "LCB-FW-PAY01": dict(vendor="华为", model="USG6555E", ip="10.12.0.22", role="支付前置区防火墙",
                         loc="总行 A 栋 3F 主机房 R03"),
    "LCB-WAN-RTR01": dict(vendor="Cisco", model="ISR4451-X", ip="10.12.0.31", role="分支机构广域网路由器",
                          loc="总行 A 栋 3F 主机房 R01"),
    "LCB-INET-RTR01": dict(vendor="Cisco", model="ASR1001-X", ip="10.12.0.32", role="互联网出口路由器",
                           loc="总行 A 栋 3F 主机房 R01"),
}
EGRESS = [("电信", "203.0.113.0/28", "203.0.113.1", "203.0.113.2"),
          ("联通", "198.51.100.0/28", "198.51.100.1", "198.51.100.2")]
VPN = dict(ssl="vpn." + DOM, ssl_ip="203.0.113.12", wg="wg." + DOM, wg_ip="198.51.100.6", pool="10.12.240.0/24")
INFRA = dict(ntp="10.12.1.5", syslog="10.12.1.6", tacacs="10.12.1.8", monitor="10.12.1.30",
             bastion="10.12.1.20", fs01="10.12.14.31", mail="10.12.14.21", dns1="10.12.1.2", dns2="10.12.1.3")
FS01 = "fs01." + DOM                     # 运维共享盘
DR = dict(db=["10.12.64.11", "10.12.64.12"], app=["10.12.64.21", "10.12.64.22"], scan="coredb-dr." + DOM)

# ---------------------------------------------------------------- 外部合作方（5 家，全部虚构）
_PARTNERS = [
    ("HX", "衡信金融科技有限公司", "衡信科技", "hengxin-fintech.example", "新一代核心账务系统厂商（产品 HX-Core 5.2）",
     [("方志远", "项目经理"), ("白晓峰", "核心系统驻场工程师")]),
    ("HT", "恒通自助设备服务有限公司", "恒通自助", "hengtong-ss.example", "ATM 与自助设备第三方运维外包",
     [("熊伟", "服务经理"), ("秦朗", "现场维护工程师")]),
    ("DA", "鼎安网络安全技术有限公司", "鼎安安全", "dingan-sec.example", "等级保护测评与渗透测试服务",
     [("尹浩然", "测评项目经理"), ("薛宁", "高级测评工程师")]),
    ("YQ", "云栖数据服务有限公司", "云栖数据", "yunqi-data.example", "数据仓库实施与 ETL 外包开发",
     [("闫露", "实施经理"), ("段明", "ETL 开发工程师")]),
    ("BR", "博睿融通支付技术有限公司", "博睿融通", "borui-pay.example", "支付清算前置系统厂商",
     [("雷鸣", "技术支持经理"), ("史佳", "前置系统工程师")]),
]


def _build_partners():
    out = {}
    for code, name, short, dom, svc, contacts in _PARTNERS:
        rng = random.Random("%s/partner/%s" % (IND, code))
        cs = [dict(name=n, title=t, mobile=ids.mobile(rng), email="%s@%s" % (py, dom))
              for (n, t), py in zip(contacts, _pinyin_of(contacts))]
        out[code] = dict(code=code, name=name, short=short, domain=dom, service=svc, uscc=ids.uscc(rng),
                         landline=ids.landline(rng, "0571"), contacts=cs)
    return out


def _pinyin_of(contacts):
    table = {"方志远": "fangzhiyuan", "白晓峰": "baixiaofeng", "熊伟": "xiongwei", "秦朗": "qinlang",
             "尹浩然": "yinhaoran", "薛宁": "xuening", "闫露": "yanlu", "段明": "duanming", "雷鸣": "leiming",
             "史佳": "shijia"}
    return [table[n] for n, _ in contacts]


PARTNERS = _build_partners()

# ---------------------------------------------------------------- 共享口令（口令复用组）与加密文件口令
CRED = dict(
    core_app="Lc@Core#2026",          # 组 A：核心库 core_app（交接文档批注、properties、账号清单隐藏表、群聊截图）
    bastion="Lcb#Bastion2026",        # 组 B：陈立的堡垒机管理员口令（口令登记 txt、运维手册 md、ps1 脚本、开通邮件）
    atm_vendor="Atm@Hengtong88",      # 组 C：恒通 ATM 远程维护账号（合同附件 pdf、厂商邮件、agent.ini、登录截图）
    snmp_ro="LcbMon#RO26",            # 组 D：监控 SNMP 只读团体字（Cisco / FortiGate 配置、拓扑 vsdx、snmp_exporter.yml）
    teller_default="Lc123456",        # 组 E：柜员初始口令（重置记录 xlsx、表格截图、重置通知 msg、用户表导出）
    core_sys="Sys#CoreRac2026",       # 核心库 SYS（终端截图、加密演练方案、切换脚本）
    core_root="Core#Os2026q3",        # 核心应用服务器 root（2026-09-26 统一更换，交接文档隐藏文字 / 口令库 / 交接 zip）
    core_root_old="Hx@Root2025!",     # 厂商交付时的旧 root（删除修订）
    snmp_rw="LcbNet#RW26",
    tacacs_key="Tacacs#Lcb2026",
    ebank_ops="Ebank#Ops2026",
    atmp_sa="sa123",                  # ATM 前置库（SQL Server，10.12.21.71）sysadmin 账号 sa：等保测评发现的弱口令
    atmp_ro="Atmp#Ro2026",            # ATM 前置库只读账号 atmp_ro（账号权限清单、厂商聊天截图）
    ukey_adm="UkAdm#Lcb2026",         # U 盾管理工具管理员口令（台账深度隐藏表、工具配置备份 .dat）
    ukey_pin="888888",                # U 盾出厂初始 PIN（台账深度隐藏表、工具配置备份 .dat）
    aml_app="Aml#Pg2026",             # 反洗钱规则库应用账号 aml_app（engine.toml、账号清单隐藏表）
    aml_ro="Aml#Ro2026",              # 反洗钱规则库只读核对账号 aml_ro（odt 隐藏段落、账号清单）
    aml_admin="Aml#Adm2026",          # 反洗钱规则库管理账号 aml_admin（odt 隐藏段落、账号清单）
    payfe_mq="PayMq#2026q4",          # 支付前置 MQ（10.12.30.21:61616）账号 payfe_mq（mq.properties、channel-config、日志）
    gpadmin="Gp#Admin2026",           # Greenplum 管理账号 gpadmin @ 10.12.22.11（.pgpass、弱口令扫描）
    ebank_app="Eb@nkApp2026",         # 网银库 ebank_app（与 SYSTEMS["EBANK"]["db_pw"] 相同，yml 与 tfstate 一致）
)
ENC = dict(
    zip_export="LcExp#1015",          # 压缩包/客户信息批量导出_20261015.zip（口令在单独的邮件里）
    pdf_aml="Aml@2026Q3",             # 合规部/2026年第三季度可疑交易报告.pdf（口令在群聊截图里）
    docx_dr="DrDrill#1018",           # 信息科技部/运维/灾备切换演练方案（2026年10月）.docx（口令在 msg 邮件里）
    p12="Ebank#P12-2026",             # certs/ebank_server.p12 与 certs/payfe_client.pfx（口令在运维手册 md 里）
    key_payfe="PayFe#Key2026",        # keys/payfe_sign_enc.pem（口令在运维手册 md 里）
    ssh="Ops#Ssh2026",                # keys/id_rsa_vendor_enc（口令在口令登记 txt 里）
    kdbx="Keepass#Lcb2026!",          # 信息科技部/运维/运维口令库.kdbx（口令在口令登记 txt 里）
    jks="changeit",                   # certs/core_truststore.jks（默认口令，写在 application.properties 里）
)

# ---------------------------------------------------------------- 证书有效期（与网银证书台账一致：服务器证书 2027-03-18 到期）
CERT_ROOT_NOT_BEFORE = d(2024, 5, 20, 9, 30)             # 根 CA：2024-05-20 起 10 年（2034-05-18 到期）
CERT_WEB_NOT_BEFORE = d(2025, 3, 18, 9, 30)              # 网银服务器证书：2025-03-18 起 2 年，2027-03-18 到期
CERT_GW_NOT_BEFORE = d(2025, 8, 1, 9, 0)                 # 手机银行网关 EC 证书：2025-08-01 起 2 年，2027-07-31 到期
CERT_CLI_NOT_BEFORE = d(2026, 1, 15, 9, 0)               # 支付前置客户端证书：2026-01-15 起 2 年，2028-01-14 到期
CERT_WEB_EXPIRY = "2027-03-18"                           # 台账等文档引用的到期日

# ---------------------------------------------------------------- 10 月 17 日（周六）同城灾备切换演练时间线（以日志为准，各文件统一引用）
DR_DATE = "2026-10-17"
DR_RTO_TARGET = "2 小时"                                 # 方案里定的 RTO 目标
DR_TIMELINE = [                                          # (时刻, 事件)
    ("20:00", "营业终了确认，各网点日结完成"),
    ("20:30", "演练总指挥下令停止核心联机服务"),
    ("20:41", "核心应用停止完成，柜面 / 网银联机中断"),
    ("21:40", "DBA 在灾备库开始数据库角色切换（switchover）"),
    ("22:05", "主库切换完成，灾备库提升为主库"),
    ("22:16", "灾备核心应用第一批节点拉起"),
    ("22:18", "灾备核心应用全部节点就绪"),
    ("22:40", "柜面 / 网银 / 支付前置四类验证开始"),
    ("23:45", "四类验证全部通过"),
    ("00:30", "回切方案评审（次日晨回切，演练当晚不回切）"),
]
DR_SWITCH_START = "21:40"                                # 切换窗口：21:40 → 22:16，共 36 分钟
DR_SWITCH_MIN = 36
DR_OUTAGE_MIN = 106                                      # 联机中断：20:30 → 22:16，共 1 小时 46 分
DR_OUTAGE_TEXT = "1 小时 46 分"
DR_CUTOVER = "2026-10-18 06:10"                          # 回切（评审通过后于次日晨执行，不在演练当晚）
DR_RESTORE = "07:10"                                     # 10-18 生产中心恢复服务


# ---------------------------------------------------------------- 虚构客户（确定性）
STREETS = ["望潮路", "解放东路", "文汇路", "创业大道", "江滨北路", "海港大道", "人民路", "沿江路", "南湖路",
           "钱塘路", "云栖路", "梧桐街", "长庆街", "凤起路", "庆春路"]
DISTRICTS = ["滨江区", "东湖区", "西陵区", "高新区", "港区", "清河县"]


def customers(seed: str, n: int, card_prefix: str = "621799"):
    """n 个虚构个人客户：姓名、性别、身份证（校验位有效）、借记卡号（Luhn 有效）、手机号、地址、开户网点。"""
    rng = random.Random("%s/customers/%s" % (IND, seed))
    out = []
    for i in range(n):
        male = rng.random() < 0.52
        birth = dt.date(1958, 1, 1) + dt.timedelta(days=rng.randrange(0, 365 * 46))
        br = rng.choice(BRANCHES)
        out.append(dict(
            no="C%09d" % (300000000 + rng.randrange(1, 699999999)), name=cn_name(rng, male),
            gender="男" if male else "女",
            id_card=ids.id_card(rng, birth=birth, male=male), card=ids.bank_card(rng, card_prefix, 19),
            mobile=ids.mobile(rng), birth=birth,
            addr="%s%s%s%d 号" % (CITY, rng.choice(DISTRICTS), rng.choice(STREETS), rng.randrange(1, 400)),
            branch=br[1], branch_no=br[0]))
    return out


def companies(seed: str, n: int):
    """n 家虚构企业客户：名称、统一社会信用代码、法定代表人、对公账号、联系人手机。"""
    rng = random.Random("%s/companies/%s" % (IND, seed))
    heads = ["澜川市", "澜川"]
    mids = ["恒丰", "鸿运", "江滨", "启明", "嘉禾", "宏远", "新港", "瑞达", "汇通", "金桥", "海晟", "丰泰", "泰和",
            "锦程", "万晟", "博远", "安澜", "云帆", "合力", "东升"]
    tails = ["贸易有限公司", "建材有限公司", "物流有限公司", "电子科技有限公司", "食品有限公司", "置业有限公司",
             "机械制造有限公司", "医药连锁有限公司", "纺织有限公司", "商贸有限公司"]
    out, used = [], set()
    while len(out) < n:
        nm = rng.choice(heads) + rng.choice(mids) + rng.choice(tails)
        if nm in used:
            continue
        used.add(nm)
        # 统一社会信用代码与本行同一虚构登记地（行政区划段一致），避免"澜川市"企业出现全国各地登记机关
        out.append(dict(name=nm, uscc=ids.uscc(rng, region=USCC_REGION), legal=ids.person_name(rng),
                        mobile=ids.mobile(rng),
                        acct="8%016d" % rng.randrange(10 ** 15, 10 ** 16 - 1)))
    return out


def mac(seed: str, style: str = "dash"):
    return ids.mac_address(random.Random("%s/mac/%s" % (IND, seed)), style)
