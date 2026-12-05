"""单位画像：临澜市中心医院（虚构的三级甲等综合医院）。

全部文件都引用这里的组织架构、人员、业务系统、网络、外部合作方与口令，
因此同一台主机、同一个账号、同一个口令在不同文件里保持一致（口令复用是真的复用）。
人员、患者、厂商、证件号、口令全部虚构；域名只用 *.example，公网地址只用文档地址段。
"""
from __future__ import annotations

import datetime as _dt
import random
from dataclasses import dataclass, field
from typing import List

from fmtkit import ids

from .common import person_name

# ---------------------------------------------------------------- 单位
IND = "healthcare"
ORG_FULL = "临澜市中心医院"
ORG_SHORT = "临澜中心医院"
ORG_EN = "Linlan Central Hospital"
DOMAIN = "linlan-hospital.example"
NET = "10.121.0.0/16"
ADDRESS = "临澜市江湾区健康路188号"
POSTCODE = "369099"
SWITCHBOARD = "0659-86120000"
ORG_USCC = ids.uscc(random.Random("healthcare/uscc"))      # 与 Manifest 自动生成的 organization.uscc 相同
LEVEL = "三级甲等综合医院"
BEDS = 1860
YB_ORG_CODE = "H33990100217"                               # 医保定点医疗机构编码（虚构）
AD_DOMAIN = "corp." + DOMAIN                               # Windows 域
AD_NETBIOS = "LLCH"

# ---------------------------------------------------------------- 组织架构（≥ 8 个部门）
DEPARTMENTS = {
    "信息科": "门诊综合楼 6 楼，负责 HIS / EMR / LIS / PACS 等系统建设运维、网络安全与数据统计，分机 8021",
    "医务科": "行政楼 3 楼，负责医疗质量、病历质控、医师执业注册与危急值管理，分机 8105",
    "药剂科": "门诊楼 1 楼，负责门急诊与住院药房、静配中心、处方点评，分机 8203",
    "检验科": "医技楼 2 楼，负责临床检验、LIS 与检验仪器接口，分机 8302",
    "放射科": "医技楼 1 楼，负责 CT / MR / DR 检查、RIS 与 PACS 影像，分机 8401",
    "财务科": "行政楼 2 楼，负责收费、HRP、工资与绩效核算，分机 8502",
    "医保办": "门诊楼 1 楼东侧，负责医保结算、医保前置机与基金使用监管，分机 8606",
    "护理部": "行政楼 4 楼，负责护理质量、护士站与移动护理，分机 8701",
    "设备科": "后勤楼 2 楼，负责医疗设备采购、维保与联网，分机 8808",
    "院感科": "行政楼 4 楼，负责医院感染监测与院感监测系统，分机 8712",
    "体检中心": "健康管理大楼 1-3 楼，负责健康体检与体检系统，分机 8903",
    "心血管内科": "住院部 A 区 10 楼（住院部十病区），分机 6101",
    "急诊科": "急诊楼 1 楼，分机 6120",
    "麻醉科": "手术部 3 楼，负责手术麻醉系统，分机 6188",
    "院长办公室": "行政楼 5 楼，负责公文、会议与对外联络，分机 8001",
    "保卫科": "后勤楼 1 楼，负责安防与视频监控，分机 8010",
}


@dataclass
class Person:
    name: str
    py: str
    dept: str
    title: str
    eid: str
    mobile: str = ""

    @property
    def email(self) -> str:
        return "%s@%s" % (self.py, DOMAIN)


_STAFF = [
    # 信息科
    ("周建华", "zhoujianhua", "信息科", "信息科科长", "H10231"),
    ("沈立", "shenli", "信息科", "信息科副科长（网络安全负责人）", "H10377"),
    ("何俊峰", "hejunfeng", "信息科", "系统运维工程师（HIS / 数据库）", "H11052"),
    ("陈思琪", "chensiqi", "信息科", "网络工程师", "H11208"),
    ("林浩", "linhao", "信息科", "运维工程师（值班组长）", "H11346"),
    ("唐雪", "tangxue", "信息科", "数据库管理员", "H11419"),
    ("宋子轩", "songzixuan", "信息科", "集成平台工程师（HL7 / FHIR）", "H11577"),
    ("许婷", "xuting", "信息科", "信息安全专员", "H11634"),
    ("韩鹏", "hanpeng", "信息科", "桌面运维工程师", "H11702"),
    ("叶晨", "yechen", "信息科", "开发工程师（互联网医院）", "H11815"),
    ("罗文", "luowen", "信息科", "PACS 系统管理员", "H11890"),
    ("程欣怡", "chengxinyi", "信息科", "数据统计分析师（病案统计室）", "H11936"),
    # 医务科
    ("吴志国", "wuzhiguo", "医务科", "医务科科长", "H20118"),
    ("赵晓东", "zhaoxiaodong", "医务科", "医务科干事", "H20265"),
    ("孙静", "sunjing", "医务科", "病案室主任", "H20341"),
    # 药剂科
    ("郑红梅", "zhenghongmei", "药剂科", "药剂科主任", "H30107"),
    ("冯磊", "fenglei", "药剂科", "门诊药房组长", "H30288"),
    ("曹丽", "caoli", "药剂科", "临床药师", "H30356"),
    # 检验科
    ("邓春兰", "dengchunlan", "检验科", "检验科主任", "H40112"),
    ("彭宇", "pengyu", "检验科", "检验技师（LIS 管理员）", "H40274"),
    ("曾敏", "zengmin", "检验科", "检验技师", "H40390"),
    # 放射科
    ("王海燕", "wanghaiyan", "放射科", "放射科主任", "H50105"),
    ("刘洋", "liuyang", "放射科", "放射技师（RIS 管理员）", "H50233"),
    ("黄俊", "huangjun", "放射科", "影像诊断医师", "H50318"),
    # 财务科
    ("钱芳", "qianfang", "财务科", "财务科科长", "H60109"),
    ("杨涛", "yangtao", "财务科", "收费处组长", "H60247"),
    ("蔡玲", "cailing", "财务科", "会计（HRP 与薪酬）", "H60329"),
    # 医保办
    ("袁明", "yuanming", "医保办", "医保办主任", "H70114"),
    ("潘晓", "panxiao", "医保办", "医保结算专员", "H70258"),
    ("姜婷婷", "jiangtingting", "医保办", "医保审核员", "H70302"),
    # 护理部
    ("范秀英", "fanxiuying", "护理部", "护理部主任", "H80101"),
    ("段玉兰", "duanyulan", "心血管内科", "住院部十病区护士长", "H80266"),
    ("邹欣", "zouxin", "急诊科", "急诊科护士", "H80412"),
    ("石娜", "shina", "心血管内科", "住院部十病区护士", "H80457"),
    # 设备科 / 院感 / 体检
    ("贺立新", "helixin", "设备科", "设备科科长", "H90133"),
    ("毛伟", "maowei", "设备科", "医学工程师", "H90271"),
    ("邵雪梅", "shaoxuemei", "院感科", "院感科主任", "H91108"),
    ("薛晨阳", "xuechenyang", "体检中心", "体检中心主任", "H92115"),
    ("龚秀", "gongxiu", "体检中心", "体检中心前台主管", "H92233"),
    # 临床
    ("蒋立", "jiangli", "心血管内科", "心血管内科主任医师", "H93102"),
    ("魏子涵", "weizihan", "心血管内科", "住院医师", "H93287"),
    ("卢建文", "lujianwen", "急诊科", "急诊科主任", "H94106"),
    ("谭晓雪", "tanxiaoxue", "麻醉科", "麻醉科主治医师", "H95211"),
    # 行政
    ("陆海", "luhai", "院长办公室", "院长办公室主任", "H96101"),
    ("夏怡", "xiayi", "院长办公室", "院办秘书", "H96227"),
    ("侯刚", "hougang", "保卫科", "保卫科科长", "H97105"),
]


def _build_staff() -> List[Person]:
    r = random.Random("healthcare/profile/staff")
    out = []
    for n, py, d, t, e in _STAFF:
        out.append(Person(n, py, d, t, e, ids.mobile(r)))
    return out


STAFF: List[Person] = _build_staff()
BY_NAME = {p.name: p for p in STAFF}


def person(name: str) -> Person:
    return BY_NAME[name]


# ---------------------------------------------------------------- 外部合作方（≥ 4 家，全部虚构）
@dataclass
class Vendor:
    key: str
    name: str
    short: str
    domain: str
    role: str
    contact: str
    contact_py: str
    uscc: str = ""
    phone: str = ""
    bank: str = ""
    account: str = ""

    @property
    def email(self) -> str:
        return "%s@%s" % (self.contact_py, self.domain)


def _build_vendors() -> dict:
    r = random.Random("healthcare/profile/vendors")
    vs = [
        Vendor("yunheng", "云衡医疗软件有限公司", "云衡医疗", "yunheng-med.example", "HIS / EMR 开发与驻场运维",
               "方磊", "fanglei"),
        Vendor("yiying", "翊影医疗科技有限公司", "翊影科技", "yiying-tech.example", "PACS / RIS 软件与影像网关",
               "戴文斌", "daiwenbin"),
        Vendor("ruijian", "睿检信息技术有限公司", "睿检信息", "ruijian-it.example", "LIS 与检验仪器接口",
               "孔祥瑞", "kongxiangrui"),
        Vendor("ancheng", "安澄网络安全测评有限公司", "安澄测评", "ancheng-sec.example", "网络安全等级保护测评",
               "莫子健", "mozijian"),
        Vendor("shuwei", "数维集成科技有限公司", "数维集成", "shuwei-int.example", "集成平台（HL7 / FHIR）",
               "向东", "xiangdong"),
        Vendor("kangqiao", "康桥医疗设备有限公司", "康桥医疗", "kangqiao-med.example", "CT / DR 设备供货与维保",
               "汤小鹏", "tangxiaopeng"),
    ]
    out = {}
    for v in vs:
        v.uscc = ids.uscc(r)
        v.phone = ids.mobile(r)
        v.bank = "临澜农商银行%s支行" % r.choice(["江湾", "北塘", "滨海", "高新"])
        v.account = ids.bank_card(r, bin_prefix="621799", length=19)
        out[v.key] = v
    return out


VENDORS = _build_vendors()

# ---------------------------------------------------------------- 口令（全部虚构）
# 复用组：同一个值有意出现在多种格式的多个文件里
PW_HIS_APP = "Llch@His2024"        # A 组：HIS 应用账号 his_app 连接 HIS 库
PW_PACS_ADMIN = "Pacs#2023adm"     # B 组：PACS 管理后台 pacsadmin / 影像网关
PW_NURSE = "Hsz@123456"            # C 组：住院部护士站共享账号（弱口令）
PW_VENDOR_VPN = "Yh@Vpn0721!"      # D 组：云衡厂商远程维护 VPN 账号 yh_maint
PW_LIS_SA = "Lis@2022"             # E 组：LIS 数据库 sa（弱口令）
PW_ORCL_SYSTEM = "Orcl#Sys2019"    # HIS Oracle SYSTEM
PW_EMR_SA = "Emr$Sa2021!"
PW_AD_ADMIN = "Llch!Ad2023#"       # 域管理员 LLCH\\administrator
PW_BASTION_ROOT = "Bst#Root2024!"
PW_YBQZ = "Ybqz#2024Mig"           # 医保前置机 ybqz 操作系统账号
PW_IH_DB = "Ih#MySql2024"          # 互联网医院 MySQL ih_app
PW_IH_REDIS = "Ih@Redis7788"
PW_ESB_DB = "Esb#Plat2023"
PW_KIOSK = "Kiosk@2022"            # 自助机本地自动登录（弱口令）
PW_TJ_DB = "Tj$Exam2022"
PW_HRP = "Hrp@Cw2024"
PW_YGJC = "Ygjc@123"               # 院感监测系统 admin（弱口令）
PW_SNMP_RO = "llch_ro_2019"
PW_SWITCH_ADMIN = "Sw@Factory2024"  # 接入交换机出厂默认口令未改（弱口令；虚构，不指向真实厂商）

# 加密文件的打开口令：只写在"口令载体"文件里（作为 credential 埋设），不写进 manifest
PW_ZIP_BAZK = "Bazk#20241016"      # 病案质控抽查材料 zip → 信息科运维群聊天截图
PW_DOCX_JX = "Cw@Jx2024Q4"         # 第四季度绩效分配方案 docx → 财务科口令邮件
PW_PDF_GZ = "Gz#2024Oct!"          # 10 月工资明细 pdf → 财务科口令邮件
PW_XLSX_ZY = "Yw#Zyxx1101"         # 医务人员执业注册信息表 xlsx → 医务科口令 txt
PW_P12_YB = "Yb#Cert2024"          # 医保前置客户端证书 p12 → 医保接口说明 adoc
PW_PFX_ESB = "Esb@Pfx2025"         # 集成平台服务端证书 pfx → 集成平台运维手册 md
PW_JKS = "changeit"                # 集成平台 Java 信任库（默认口令）→ HIS application.properties
PW_KDBX = "Xxk#Vault@2024"         # 信息科运维口令库 kdbx → HIS 运维交接说明 docx 批注
PW_SSH_KEY = "Bastion#Key24"       # 堡垒机运维私钥 → 集成平台运维手册 md
PW_MOBA = "Moba@Llch2024"          # MobaXterm 主密码 → 运维值班日志


# ---------------------------------------------------------------- 业务系统（≥ 12 个）
@dataclass
class System:
    key: str
    name: str
    short: str
    host: str
    ips: List[str]
    db_type: str
    db_ip: str
    db_port: int
    db_name: str
    db_user: str
    db_pw: str
    admin: str
    admin_pw: str
    vendor: str
    owner: str

    @property
    def domain(self) -> str:
        return self.host + "." + DOMAIN


SYSTEMS = {s.key: s for s in [
    System("his", "医院信息系统", "HIS", "his", ["10.121.10.11", "10.121.10.12"], "Oracle 19c RAC", "10.121.20.10",
           1521, "HISPDB", "his_app", PW_HIS_APP, "his_admin", "His#Adm2023", "yunheng", "何俊峰"),
    System("emr", "电子病历系统", "EMR", "emr", ["10.121.10.21"], "SQL Server 2019", "10.121.20.21", 1433, "EMRDB",
           "sa", PW_EMR_SA, "emr_admin", "Emr@Adm2022", "yunheng", "何俊峰"),
    System("lis", "实验室信息系统", "LIS", "lis", ["10.121.10.31"], "SQL Server 2016", "10.121.20.31", 1433, "LISDB",
           "sa", PW_LIS_SA, "lisadmin", "Lis#Web2023", "ruijian", "彭宇"),
    System("pacs", "影像归档和通信系统", "PACS", "pacs", ["10.121.10.41"], "PostgreSQL 13", "10.121.20.41", 5432,
           "pacsdb", "pacs_app", "Pacs@Db2023", "pacsadmin", PW_PACS_ADMIN, "yiying", "罗文"),
    System("ris", "放射信息系统", "RIS", "ris", ["10.121.10.42"], "MySQL 8.0", "10.121.20.42", 3306, "risdb",
           "ris_app", "Ris#App2023", "risadmin", "Ris@Adm2023", "yiying", "刘洋"),
    System("aims", "手术麻醉临床信息系统", "手麻系统", "aims", ["10.121.10.51"], "SQL Server 2019", "10.121.20.51",
           1433, "AIMSDB", "aims_app", "Aims#2023", "aimsadmin", "Aims@Adm24", "yunheng", "谭晓雪"),
    System("hrp", "医院资源规划系统", "HRP", "hrp", ["10.121.10.61"], "Oracle 19c", "10.121.20.61", 1521, "HRPDB",
           "hrp_app", PW_HRP, "hrpadmin", "Hrp#Adm2024", "yunheng", "蔡玲"),
    System("ybqz", "医保结算前置系统", "医保前置", "ybqz", ["10.121.30.11", "10.121.30.12"], "MySQL 5.7",
           "10.121.30.15", 3306, "ybqz", "ybqz_app", "YbqzDb#2023", "ybqz", PW_YBQZ, "yunheng", "潘晓"),
    System("ih", "互联网医院", "互联网医院", "ih", ["10.121.40.11", "10.121.40.12"], "MySQL 8.0", "10.121.40.21", 3306,
           "ih_prod", "ih_app", PW_IH_DB, "ih_ops", "IhOps@2024", "yunheng", "叶晨"),
    System("esb", "医院信息集成平台", "集成平台", "esb", ["10.121.10.71"], "MySQL 8.0", "10.121.20.71", 3306,
           "esb_log", "esb_app", PW_ESB_DB, "esbadmin", "Esb@Adm2023", "shuwei", "宋子轩"),
    System("tj", "健康体检管理系统", "体检系统", "tj", ["10.121.10.81"], "SQL Server 2016", "10.121.20.81", 1433,
           "TJDB", "tj_app", PW_TJ_DB, "tjadmin", "Tj@Adm2023", "yunheng", "薛晨阳"),
    System("ygjc", "医院感染实时监测系统", "院感监测系统", "ygjc", ["10.121.10.91"], "MySQL 5.7", "10.121.20.91", 3306,
           "ygjc", "ygjc_app", "Ygjc#Db2022", "admin", PW_YGJC, "shuwei", "邵雪梅"),
    System("nurse", "移动护理系统", "移动护理", "mnis", ["10.121.10.95"], "SQL Server 2019", "10.121.20.21", 1433,
           "MNISDB", "mnis_app", "Mnis#2023", "mnisadmin", "Mnis@Adm23", "yunheng", "范秀英"),
    System("bastion", "运维堡垒机", "堡垒机", "bastion", ["10.121.1.20"], "内置", "10.121.1.20", 0, "", "", "",
           "root", PW_BASTION_ROOT, "", "沈立"),
    System("sso", "统一身份认证平台", "统一认证", "sso", ["10.121.1.30"], "LDAP（AD）", "10.121.1.10", 389,
           "dc=corp,dc=linlan-hospital,dc=example", "svc_sso", "SsoBind#2023", "administrator", PW_AD_ADMIN, "", "沈立"),
]}

# ---------------------------------------------------------------- 网络
SEGMENTS = {
    "基础服务区": "10.121.1.0/24",       # AD、DNS、NTP、统一认证、堡垒机、监控
    "应用服务器区": "10.121.10.0/24",
    "数据库区": "10.121.20.0/24",
    "外联前置区": "10.121.30.0/24",       # 医保前置、银行前置、区域平台前置
    "互联网医院DMZ": "10.121.40.0/24",
    "影像设备区": "10.121.50.0/24",       # CT / MR / DR / 超声等 DICOM 设备
    "门诊办公终端": "10.121.60.0/23",
    "住院护士站": "10.121.64.0/22",
    "检验仪器区": "10.121.80.0/24",
    "无线与移动护理": "10.121.90.0/24",
    "安防视频": "10.121.100.0/24",
    "网络设备管理": "10.121.254.0/24",
}
YB_PRIVATE_NET = "172.26.8.0/24"          # 医保专网（运营商专线）
YB_CENTER_IP = "172.26.8.10"              # 临澜市医保结算平台前置地址（专网内）
INTERNET_CT = "203.0.113.0/28"            # 互联网出口 1（电信）
INTERNET_CU = "198.51.100.32/28"          # 互联网出口 2（联通）
VPN_PUBLIC_IP = "203.0.113.10"
IH_PUBLIC_IP = "203.0.113.11"
VPN_HOST = "vpn." + DOMAIN
FS_HOST = "fs01." + DOMAIN
DEVICES = {
    "core1": ("LLCH-CORE-SW01", "华为 VRP 风格核心交换机 LL-CE-8800", "10.121.254.1", "信息中心机房 A 列 03 柜"),
    "core2": ("LLCH-CORE-SW02", "华为 VRP 风格核心交换机 LL-CE-8800", "10.121.254.2", "信息中心机房 B 列 03 柜"),
    "fw": ("LLCH-FW-01", "FortiGate 风格边界防火墙 LL-FG-6000", "10.121.254.5", "信息中心机房 A 列 01 柜"),
    "ybrt": ("LLCH-RT-YB01", "Cisco IOS 风格医保专线路由器 LL-RT-4300", "10.121.254.10", "信息中心机房 A 列 02 柜"),
    "acc10": ("LLCH-ACC-ZY10", "H3C Comware 风格接入交换机 LL-S5300", "10.121.254.110", "住院部 A 区 10 楼弱电间"),
}

# 放射科 DICOM 设备（AE Title、地址、MAC 地址）
MODALITIES = [
    ("LLCH_CT01", "CT", "64 排螺旋 CT（1 号机）", "10.121.50.11", "02:5e:12:a0:3c:11"),
    ("LLCH_CT02JZ", "CT", "128 排螺旋 CT（急诊 2 号机）", "10.121.50.12", "02:5e:12:a0:3c:12"),
    ("LLCH_MR01", "MR", "3.0T 磁共振", "10.121.50.21", "02:5e:12:a0:3d:21"),
    ("LLCH_DR01MZ", "DR", "数字化 X 线摄影（门诊）", "10.121.50.31", "02:5e:12:a0:3e:31"),
    ("LLCH_DR02ICU", "DR", "床旁移动 DR（ICU）", "10.121.50.32", "02:5e:12:a0:3e:32"),
    ("LLCH_US03XN", "US", "心脏彩超（心内科）", "10.121.50.43", "02:5e:12:a0:3f:43"),
]
PACS_AE = "LLCH_PACS"
PACS_AE_PORT = 11112
RIS_AE = "LLCH_RIS_MWL"

# ---------------------------------------------------------------- 时间
def d(y, m, dd, hh=9, mi=0, ss=0) -> _dt.datetime:
    return _dt.datetime(y, m, dd, hh, mi, ss)


# ---------------------------------------------------------------- 患者（全部虚构）
DIAGNOSES = [
    # ICD-10, 诊断, 科室, 年龄下限, 年龄上限, 性别限定（None / "男" / "女"）
    ("I10.x00", "原发性高血压 3 级（很高危）", "心血管内科", 45, 88, None),
    ("I25.103", "冠状动脉粥样硬化性心脏病", "心血管内科", 48, 86, None),
    ("I21.401", "急性非 ST 段抬高型心肌梗死", "心血管内科", 45, 85, None),
    ("I48.x01", "阵发性心房颤动", "心血管内科", 55, 90, None),
    ("I50.900", "慢性心力衰竭急性加重", "心血管内科", 60, 92, None),
    ("I63.900", "脑梗死", "神经内科", 50, 90, None),
    ("J18.900", "社区获得性肺炎", "呼吸与危重症医学科", 18, 90, None),
    ("J44.100", "慢性阻塞性肺疾病急性加重", "呼吸与危重症医学科", 55, 90, None),
    ("E11.900", "2 型糖尿病", "内分泌科", 35, 85, None),
    ("K35.800", "急性阑尾炎", "普外科", 12, 65, None),
    ("K80.100", "胆囊结石伴慢性胆囊炎", "普外科", 30, 78, None),
    ("N20.000", "肾结石", "泌尿外科", 25, 72, None),
    ("N40.x00", "前列腺增生", "泌尿外科", 58, 90, "男"),
    ("S72.001", "股骨颈骨折", "骨科", 62, 95, None),
    ("M17.900", "双膝骨性关节炎", "骨科", 50, 85, None),
    ("C34.900", "右肺上叶恶性肿瘤", "肿瘤科", 50, 85, None),
    ("C16.900", "胃恶性肿瘤", "肿瘤科", 45, 85, None),
    ("O80.000", "单胎顺产", "妇产科", 21, 40, "女"),
    ("D25.900", "子宫平滑肌瘤", "妇产科", 30, 55, "女"),
    ("K29.500", "慢性萎缩性胃炎", "消化内科", 40, 80, None),
]
STREETS = ["江湾区望潮路", "江湾区健康路", "北塘区盐仓街", "北塘区运河东路", "滨海新区港城大道", "高新区科创路",
           "临溪县城关镇解放路", "临溪县白沙镇", "澄湖区湖滨南路", "澄湖区桂花巷"]
INSURANCE = ["职工医保", "居民医保", "职工医保", "职工医保", "居民医保", "自费", "异地医保"]


@dataclass
class Patient:
    name: str
    sex: str
    birth: _dt.date
    id_card: str
    mobile: str
    address: str
    inpatient_no: str
    record_no: str
    dept: str
    icd: str
    diagnosis: str
    admit: _dt.date
    discharge: _dt.date
    insurance: str
    doctor: str
    extra: dict = field(default_factory=dict)

    def age(self, at: _dt.date) -> int:
        return at.year - self.birth.year - ((at.month, at.day) < (self.birth.month, self.birth.day))


DOCTORS = {"心血管内科": ["蒋立", "魏子涵", "顾承泽"], "神经内科": ["严书航", "白若溪"],
           "呼吸与危重症医学科": ["秦朗", "温婉清"], "内分泌科": ["柳一鸣"], "普外科": ["孟川", "华嘉禾"],
           "泌尿外科": ["殷子墨"], "骨科": ["章致远", "符晓峰"], "肿瘤科": ["岳青"], "妇产科": ["苗思琪", "简宁"],
           "消化内科": ["窦明哲"]}


def make_patients(rng: random.Random, n: int, month_start: _dt.date, days: int = 30, seq0: int = 1) -> List[Patient]:
    """生成 n 名出院患者（虚构）；诊断与年龄、性别相匹配，姓名按性别取名，住院号与病案号连续。"""
    out = []
    for i in range(n):
        icd, dx, dept, a0, a1, sexlim = rng.choice(DIAGNOSES)
        sex = sexlim or rng.choice(["男", "女"])
        age = rng.randint(a0, a1)
        admit = month_start + _dt.timedelta(days=rng.randrange(0, days))
        los = rng.randint(2, 16) if icd[0] not in "C" else rng.randint(7, 25)
        disc = admit + _dt.timedelta(days=los)
        birth = _dt.date(admit.year - age, rng.randint(1, 12), rng.randint(1, 28))
        name = person_name(rng, sex)
        idc = ids.id_card(rng, birth=birth, male=(sex == "男"))
        out.append(Patient(
            name=name, sex=sex, birth=birth, id_card=idc, mobile=ids.mobile(rng),
            address="临澜市%s%d号" % (rng.choice(STREETS), rng.randint(1, 399)),
            inpatient_no="ZY%s%04d" % (admit.strftime("%Y%m%d"), (seq0 + i) % 10000),
            record_no="%010d" % (100236000 + seq0 * 7 + i * 13),
            dept=dept, icd=icd, diagnosis=dx, admit=admit, discharge=disc, insurance=rng.choice(INSURANCE),
            doctor=rng.choice(DOCTORS[dept])))
    return out


# ---------------------------------------------------------------- 患者主池（各文件按需取用，同一患者在不同文件里保持一致）
def _build_pool() -> List[Patient]:
    r = random.Random("healthcare/profile/patients")
    return make_patients(r, 1500, _dt.date(2024, 9, 18), days=40, seq0=101)


PATIENTS: List[Patient] = _build_pool()


def _ensure_anchor() -> None:
    """保证住院号 ZY202410150213（F1 检验报告单，文件名含该号）在池中存在：
    取一名 10-15 入院的男性慢阻肺患者，把其住院号对齐为 ZY202410150213（其余字段本就与入院日自洽）。"""
    no = "ZY202410150213"
    if any(p.inpatient_no == no for p in PATIENTS):
        return
    cands = [p for p in PATIENTS if p.admit == _dt.date(2024, 10, 15) and p.sex == "男"]
    for want in ("呼吸与危重症医学科", None):
        for p in cands:
            if want is None or p.dept == want:
                p.inpatient_no = no
                return
    raise ValueError("患者池中没有 2024-10-15 入院的男性患者，无法对齐检验报告单住院号")


_ensure_anchor()
OCT_OUT: List[Patient] = [p for p in PATIENTS if p.discharge.year == 2024 and p.discharge.month == 10]


def pick(pred, n: int = 1, pool=None) -> List[Patient]:
    """按条件从患者池里取前 n 名（顺序固定）。"""
    out = [p for p in (pool or PATIENTS) if pred(p)]
    if len(out) < n:
        raise ValueError("患者池里满足条件的不足 %d 人" % n)
    return out[:n]


# ---------------------------------------------------------------- 患者费用与结算拆分（跨文件一致：同一住院号同一总费用）
def patient_fee(p: Patient) -> float:
    """住院总费用（元）：同一患者在导出表、医保对账单、费用分析里一致。"""
    r = random.Random("healthcare/fee/" + p.inpatient_no)
    days = (p.discharge - p.admit).days
    return round(days * r.uniform(1100, 3400)
                 + (r.uniform(3000, 42000) if p.dept in ("骨科", "普外科", "妇产科", "泌尿外科") else r.uniform(300, 4000)), 2)


def patient_pay(p: Patient) -> dict:
    """按险种拆分费用：医疗总费用 = 统筹基金支付 + 个人账户支付 + 个人现金支付，个人自付 = 个账 + 现金。"""
    r = random.Random("healthcare/pay/" + p.inpatient_no)
    total = patient_fee(p)
    if p.insurance == "自费":
        cash = round(total * r.uniform(0.94, 1.0), 2)
        return dict(total=total, pool=0.0, acct=0.0, cash=cash, selfpay=cash)
    rate = r.uniform(0.16, 0.38) if p.insurance == "职工医保" else r.uniform(0.30, 0.50)
    selfpay = round(total * rate, 2)
    pool = round(total - selfpay, 2)
    acct = round(min(selfpay, r.uniform(0, 240)), 2) if p.insurance == "职工医保" else 0.0
    cash = round(selfpay - acct, 2)
    return dict(total=total, pool=pool, acct=acct, cash=cash, selfpay=selfpay)


# ---------------------------------------------------------------- 岗位系数表（绩效与工资跨文件一致：科长 > 副科长 > 科主任/高级 > 组长 > 一般）
def pay_grade(title: str):
    """按岗位职级返回（岗位工资, 薪级工资, 月绩效基数）。"""
    if "副科长" in title or "副主任" in title:
        return (4700, 2880, 7600)
    if "科长" in title:
        return (5300, 3120, 8800)
    if "护士长" in title:
        return (4400, 2640, 6800)
    if "主任医师" in title:
        return (4900, 3020, 8000)
    if "主治医师" in title:
        return (3900, 2410, 6200)
    if "住院医师" in title:
        return (3100, 1950, 4600)
    if "主任" in title:
        return (5100, 3080, 8400)
    if "组长" in title:
        return (3900, 2350, 5800)
    return (3200, 1950, 4800)


def perf_of(p: Person) -> dict:
    """某员工的岗位工资 / 薪级工资 / 月绩效基数 / 季度基础绩效 / 季度奖励绩效（按工号固定，跨文件一致）。"""
    r = random.Random("healthcare/perf/" + p.eid)
    post, grade, base = pay_grade(p.title)
    return dict(post=post, grade=grade + r.choice((-90, -60, 0, 60, 90)),
                monthly=base + r.choice((-240, -120, 0, 120, 240)))


def quarter_perf(p: Person) -> dict:
    """季度绩效明细（绩效分配方案用）：基础绩效 = 月绩效基数 ± 浮动，奖励绩效按工作量浮动。"""
    r = random.Random("healthcare/perfq/" + p.eid)
    m = perf_of(p)["monthly"]
    return dict(basic=m + r.choice((-180, -90, 0, 90, 180)), reward=int(m * r.uniform(0.18, 0.36)))


# ---------------------------------------------------------------- 住院部病区与护士站（共享账号、终端）
@dataclass
class Ward:
    no: int
    name: str
    dept: str
    floor: str
    account: str
    ips: List[str]
    macs: List[str]
    active: bool = True


def _build_wards() -> List[Ward]:
    spec = [(1, "普外科", "A 区 3 楼"), (2, "骨科", "A 区 4 楼"), (3, "泌尿外科", "A 区 5 楼"),
            (4, "神经内科", "A 区 6 楼"), (5, "呼吸与危重症医学科", "A 区 7 楼"), (6, "消化内科", "A 区 8 楼"),
            (7, "内分泌科", "A 区 9 楼"), (10, "心血管内科", "A 区 10 楼"), (8, "肿瘤科", "B 区 3 楼"),
            (9, "妇产科", "B 区 4 楼"), (11, "耳鼻喉科", "B 区 5 楼"), (12, "重症医学科", "B 区 6 楼")]
    out = []
    for no, dept, floor in spec:
        base = 64 + (no - 1) // 4
        ips = ["10.121.%d.%d" % (base, 11 + 10 * ((no - 1) % 4) + k) for k in range(3)]
        macs = ["00:50:56:a1:%02x:%02x" % (no, k + 1) for k in range(3)]
        out.append(Ward(no, "住院部%s病区" % "零一二三四五六七八九十"[no] if no <= 10 else
                        "住院部%s病区" % ("十一" if no == 11 else "十二"), dept, floor, "hsz_zy%02d" % no, ips, macs,
                        active=(no != 11)))
    out.sort(key=lambda w: w.no)
    return out


WARDS: List[Ward] = _build_wards()


def ward(no: int) -> Ward:
    return WARDS[no - 1]


# ---------------------------------------------------------------- 追加的账号与口令（多个文件共用，全部虚构）
HIS_STAT_USER, PW_HIS_STAT = "his_stat", "Hs#Ro2024q3"          # HIS 统计只读账号（病案统计室脚本、Notebook、SQL 补丁）
HIS_CW_USER, PW_HIS_CW = "his_cw", "Cw#Rec2022"                  # HIS 财务只读账号（收费处日结对账宏）
RIS_RO_USER, PW_RIS_RO = "ris_ro", "Ris#Ro2024"                  # RIS 只读账号（互联网医院读取检查预约）
LIS_REPL_USER, PW_LIS_REPL = "repl_lis", "Repl#Lis2023"          # LIS 报告归档库复制账号
EMR_SVC_USER, PW_EMR_SVC = "svc_emr", "Svc#Emr2022"              # EMR Web 服务运行用的域账号
IH_TEST_DOC, PW_IH_TEST_DOC = "doc_test01", "Doc@Test2024"       # 互联网医院测试医生账号
IH_PREPROD_USER, PW_IH_PREPROD = "ih_pre", "IhPre#2024"          # 互联网医院预发布环境账号
PW_PACS_DB = "Pacs@Db2023"                                       # PACS PostgreSQL 应用账号
PW_BASTION_USER = "Ops#Jump2024"                                 # 堡垒机普通运维账号 ops_linhao
YG_VIEW_HIS = ("ygjc_his", "Yg#HisView22")                       # 院感监测系统读取 HIS 视图的账号
YG_VIEW_LIS = ("ygjc_lis", "Yg#LisView22")
VENDOR_VPN_USER = "yh_maint"                                     # 云衡医疗远程维护 VPN 账号（口令 PW_VENDOR_VPN）
KQ_VPN_USER = "kq_service"                                       # 康桥医疗设备远程维护账号
PW_KQ_VPN = "Kq@Vpn0911!"
SNMP_RO = "llch_ro_2019"
SNMP_RW = "llch_rw_2019"
