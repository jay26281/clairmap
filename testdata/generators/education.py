"""临澜理工大学（education）测试语料生成脚本。

运行：python testdata/generators/education.py      （在仓库任意目录下执行，输出都一样）
输出：testdata/corpus/education/ 下的全部文件与 manifest.json

本文件顶部是单位画像（组织机构、教职工、业务系统、校园网与宿舍网、外部合作单位、共用口令、时间线），
各类文件的生成代码按类别放在 testdata/generators/education/ 包里（office、sheets、pdfimg、text、code、ops、mailarc），
全部引用这里的画像，同一主机、账号、口令在不同文件里保持一致。所有单位、人员、系统、号码均为虚构。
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

INDUSTRY = "education"

# ======================================================================================== 单位画像
ORG = {
    "full": "临澜理工大学",
    "short": "临澜理工",
    "en": "Linlan University of Technology",
    "domain": "linlan-ut.example",
    "campus": "滨湖校区",
    "campus2": "东山校区",
    "addr": "临澜市高新区科学大道 1 号",
    "ad_domain": "LUT",
    "ad_fqdn": "ad.linlan-ut.example",
    "nic": "信息化办公室（网络中心）",
}
D = ORG["domain"]

DEPARTMENTS = [
    {"name": "信息化办公室（网络中心）", "code": "XXB", "head": "程立恒"},
    {"name": "教务处", "code": "JWC", "head": "许建国"},
    {"name": "学生工作处", "code": "XGC", "head": "魏国强"},
    {"name": "财务处", "code": "CWC", "head": "蔡永明"},
    {"name": "招生办公室", "code": "ZSB", "head": "任志远"},
    {"name": "图书馆", "code": "TSG", "head": "姜书瑶"},
    {"name": "科研处", "code": "KYC", "head": "傅正平"},
    {"name": "计算机学院", "code": "JSJ", "head": "郑一鸣"},
    {"name": "后勤保障处（一卡通管理中心）", "code": "HQC", "head": "孟庆华"},
]

# 姓名、账号、部门、岗位（工号、手机号、邮箱、身份证号、分机由下面按固定种子补齐）
_STAFF = [
    ("程立恒", "cheng.liheng", "信息化办公室（网络中心）", "主任"),
    ("周博文", "zhou.bowen", "信息化办公室（网络中心）", "网络组组长"),
    ("陈思远", "chen.siyuan", "信息化办公室（网络中心）", "网络工程师"),
    ("林雨桐", "lin.yutong", "信息化办公室（网络中心）", "系统管理员"),
    ("沈嘉树", "shen.jiashu", "信息化办公室（网络中心）", "数据库管理员"),
    ("罗静怡", "luo.jingyi", "信息化办公室（网络中心）", "网络安全专员"),
    ("杜文博", "du.wenbo", "信息化办公室（网络中心）", "统一身份认证管理员"),
    ("冯晓楠", "feng.xiaonan", "信息化办公室（网络中心）", "应用开发工程师"),
    ("唐浩然", "tang.haoran", "信息化办公室（网络中心）", "机房与桌面运维"),
    ("许建国", "xu.jianguo", "教务处", "处长"),
    ("何婉清", "he.wanqing", "教务处", "教务系统管理员"),
    ("吕振宇", "lv.zhenyu", "教务处", "考务科科员"),
    ("曹雅琴", "cao.yaqin", "教务处", "学籍科科长"),
    ("金诗雨", "jin.shiyu", "教务处", "排课科科员"),
    ("魏国强", "wei.guoqiang", "学生工作处", "处长"),
    ("潘晓雯", "pan.xiaowen", "学生工作处", "资助中心主任"),
    ("范子涵", "fan.zihan", "学生工作处", "辅导员（计算机学院）"),
    ("邓佳琪", "deng.jiaqi", "学生工作处", "学工系统管理员"),
    ("袁梦洁", "yuan.mengjie", "学生工作处", "辅导员（经济管理学院）"),
    ("白若曦", "bai.ruoxi", "学生工作处", "公寓管理中心主管"),
    ("蔡永明", "cai.yongming", "财务处", "处长"),
    ("薛丽华", "xue.lihua", "财务处", "会计"),
    ("丁晨曦", "ding.chenxi", "财务处", "出纳"),
    ("余海峰", "yu.haifeng", "财务处", "收费科科长"),
    ("任志远", "ren.zhiyuan", "招生办公室", "主任"),
    ("苏雨萱", "su.yuxuan", "招生办公室", "录取科科长"),
    ("卢俊杰", "lu.junjie", "招生办公室", "招生系统管理员"),
    ("姜书瑶", "jiang.shuyao", "图书馆", "馆长"),
    ("贾明轩", "jia.mingxuan", "图书馆", "系统部主任"),
    ("夏若彤", "xia.ruotong", "图书馆", "采访编目馆员"),
    ("汪子墨", "wang.zimo", "图书馆", "读者服务馆员"),
    ("傅正平", "fu.zhengping", "科研处", "处长"),
    ("彭诗涵", "peng.shihan", "科研处", "项目管理科科长"),
    ("钟毅", "zhong.yi", "科研处", "经费管理科科员"),
    ("郑一鸣", "zheng.yiming", "计算机学院", "院长"),
    ("柳志刚", "liu.zhigang", "计算机学院", "副院长"),
    ("谢文韬", "xie.wentao", "计算机学院", "实验中心主任"),
    ("韩沐阳", "han.muyang", "计算机学院", "教授（智能计算实验室）"),
    ("石昊天", "shi.haotian", "计算机学院", "实验员"),
    ("秦安琪", "qin.anqi", "计算机学院", "讲师（网络空间安全系）"),
    ("郝宇航", "hao.yuhang", "计算机学院", "博士研究生（GPU 平台助管）"),
    ("孟庆华", "meng.qinghua", "后勤保障处（一卡通管理中心）", "一卡通中心主任"),
    ("黄晓丽", "huang.xiaoli", "后勤保障处（一卡通管理中心）", "结算员"),
    ("万鹏程", "wan.pengcheng", "后勤保障处（一卡通管理中心）", "宿舍管理科科员"),
]


def _build_staff():
    rng = random.Random("%s/portrait/staff" % INDUSTRY)
    out = []
    for i, (name, acct, dept, title) in enumerate(_STAFF):
        out.append({"name": name, "account": acct, "dept": dept, "title": title,
                    "emp_id": "T%d%04d" % (2005 + (i * 7) % 19, 1031 + i * 53), "mobile": ids.mobile(rng),
                    "email": "%s@%s" % (acct, D), "id_card": ids.id_card(rng),
                    "ext": "0573-8890%04d" % (1200 + i * 17)})
    return out


STAFF = _build_staff()
BY_NAME = {s["name"]: s for s in STAFF}


def person(name: str) -> dict:
    return BY_NAME[name]


# ---------------------------------------------------------------------------------------- 网络
NET = {
    "campus": "10.111.0.0/16",
    "netmgmt": "10.111.1.0/24",       # 网络设备管理
    "infra": "10.111.10.0/24",        # 基础服务（CAS、LDAP、DNS、邮件、堡垒机）
    "app": "10.111.20.0/24",          # 业务系统（教务、学工、科研、财务、招生、课程平台）
    "ecard": "10.111.30.0/24",        # 一卡通专网（前置、圈存、POS 汇聚）
    "lib": "10.111.40.0/24",          # 图书馆
    "lab": "10.111.50.0/24",          # 公共机房与考试机房
    "hpc": "10.111.60.0/22",          # 高性能计算平台（管理、计算、存储）
    "gpu": "10.111.61.0/24",          # 计算机学院 GPU 服务器
    "office": "10.111.100.0/22",      # 办公网
    "vpn_pool": "10.111.200.0/24",    # VPN 地址池
    "dorm": "172.21.0.0/16",          # 学生宿舍
    "dorm_east": "172.21.16.0/20",    # 东区宿舍（1-8 号楼）
    "dorm_west": "172.21.32.0/20",    # 西区宿舍（9-16 号楼）
    "cernet": "203.0.113.0/28",       # 教育网出口
    "isp": "198.51.100.16/29",        # 运营商出口
}

DEVICES = {
    "core": {"name": "LUT-CORE-SW01", "ip": "10.111.1.1", "style": "huawei"},
    "br": {"name": "LUT-BR-01", "ip": "10.111.1.2", "wan": "203.0.113.2", "wan2": "198.51.100.18", "style": "cisco"},
    "dorm_agg": {"name": "LUT-DORM-AGG01", "ip": "10.111.1.20", "gw": "172.21.16.1", "style": "h3c"},
    "fw_dc": {"name": "LUT-FW-DC01", "ip": "10.111.1.254", "style": "fortigate"},
    "vpn": {"name": "LUT-SSLVPN", "host": "vpn." + D, "ip": "203.0.113.10"},
    "ac": {"name": "LUT-WLC01", "ip": "10.111.1.30"},
}

# 共用口令（多处出现，构造口令复用）
PW = {
    "jw": "Jw#Lut2023!",            # 教务系统数据库应用账号 jw_app
    "jw_admin": "JwAdm@2024",       # 教务系统 Web 超级管理员（弱，模式口令）
    "cas": "Cas-Ldap#2022",         # 统一身份认证 LDAP 管理员 cn=Manager
    "radius": "Rad1us#Lut",         # RADIUS 共享密钥（宿舍 BRAS / AC / Portal）
    "net": "Lut@123456",            # 网络设备本地账号 netadmin（弱）
    "hpc": "Hpc#Gpu2025",           # 计算机学院 GPU 服务器共享账号 labshare
    "ecard": "Ecard@2021",          # 一卡通数据库 sa（弱，模式口令）
    "vpn": "LutVpn@2025",           # 外包与合作单位 VPN 初始口令（弱）
    "dorm": "qingyou123",           # 宿舍网外包运维默认口令（弱）
    "xg": "Xg!Lut2024",             # 学工系统数据库
    "lib": "Lib#Pg2023",            # 图书馆系统数据库
    "zs": "Zs@Lut2026",             # 招生系统数据库（弱，模式口令）
    "ky": "Ky#Res2025",             # 科研管理系统数据库
    "cw": "Cw#Fin2022!",            # 财务系统数据库
    "mail": "Mail#Adm2024",         # 邮件系统管理员
    "ad": "Lut-AD#Adm2021",         # 域管理员
    "bastion": "Bst#Lut2025!x",     # 运维堡垒机 sysadmin
    "learn": "Learn$Api2025",       # 课程平台服务账号
    "snmp_ro": "public",            # SNMP 默认只读团体名（弱）
    "snmp_rw": "Lut-RW-snmp24",
}

# 云服务密钥（各模块引用同一份，避免“同一用途多把密钥”）
CLOUD = {
    # 课程视频点播（信息化办公室课程视频上云子账号）：tfvars / appsettings.json / 台账三处同一把
    "aliyun": ids.aliyun_keys(random.Random("%s/profile/aliyun" % INDUSTRY)),
    # 迎新短信与语音通知（学工处）：.env / 台账两处同一把
    "tencent": ids.tencent_keys(random.Random("%s/profile/tencent" % INDUSTRY)),
}

SYSTEMS = [
    {"key": "jwxt", "name": "教务管理系统", "host": "jwxt." + D, "ip": "10.111.20.11", "zone": "业务区",
     "db": "Oracle JWDB", "admin": "jw_app", "pw": PW["jw"], "vendor": "澜数智校"},
    {"key": "xgxt", "name": "学生工作管理系统", "host": "xg." + D, "ip": "10.111.20.21", "zone": "业务区",
     "db": "MySQL xgdb", "admin": "xg_app", "pw": PW["xg"], "vendor": "澜数智校"},
    {"key": "ecard", "name": "校园一卡通系统", "host": "ecard." + D, "ip": "10.111.30.10", "zone": "一卡通专网",
     "db": "SQL Server ECARD", "admin": "sa", "pw": PW["ecard"], "vendor": "卡联通达"},
    {"key": "cas", "name": "统一身份认证平台", "host": "cas." + D, "ip": "10.111.10.20", "zone": "基础服务区",
     "db": "OpenLDAP dc=linlan-ut,dc=example", "admin": "cn=Manager,dc=linlan-ut,dc=example", "pw": PW["cas"],
     "vendor": "—"},
    {"key": "portal", "name": "校园网认证系统（Portal / RADIUS）", "host": "portal." + D, "ip": "10.111.1.40",
     "zone": "网络管理区", "db": "MySQL radius", "admin": "radius", "pw": PW["radius"], "vendor": "青柚网络"},
    {"key": "vpn", "name": "SSL VPN", "host": "vpn." + D, "ip": "203.0.113.10", "zone": "互联网出口",
     "db": "—", "admin": "vpnadmin", "pw": "SslVpn#Lut2024", "vendor": "—"},
    {"key": "lib", "name": "图书馆集成管理系统", "host": "lib." + D, "ip": "10.111.40.10", "zone": "图书馆",
     "db": "PostgreSQL libdb", "admin": "lib_app", "pw": PW["lib"], "vendor": "—"},
    {"key": "ky", "name": "科研管理系统", "host": "kyxt." + D, "ip": "10.111.20.31", "zone": "业务区",
     "db": "MySQL kydb", "admin": "ky_app", "pw": PW["ky"], "vendor": "澜数智校"},
    {"key": "cw", "name": "财务综合信息系统", "host": "cw." + D, "ip": "10.111.20.41", "zone": "业务区",
     "db": "Oracle CWDB", "admin": "cw_app", "pw": PW["cw"], "vendor": "—"},
    {"key": "zs", "name": "本科招生录取系统", "host": "zs." + D, "ip": "10.111.20.51", "zone": "业务区",
     "db": "MySQL zsdb", "admin": "zs_app", "pw": PW["zs"], "vendor": "澜数智校"},
    {"key": "mail", "name": "邮件系统", "host": "mail." + D, "ip": "10.111.10.30", "zone": "基础服务区",
     "db": "—", "admin": "postmaster", "pw": PW["mail"], "vendor": "—"},
    {"key": "hpc", "name": "高性能计算平台", "host": "hpc." + D, "ip": "10.111.60.10", "zone": "高性能计算区",
     "db": "Slurm accounting（MariaDB）", "admin": "root", "pw": "Hpc#Root2024!", "vendor": "星算云图"},
    {"key": "learn", "name": "在线课程平台", "host": "learn." + D, "ip": "10.111.20.61", "zone": "业务区",
     "db": "PostgreSQL learndb", "admin": "learn_svc", "pw": PW["learn"], "vendor": "—"},
    {"key": "yx", "name": "迎新系统", "host": "yx." + D, "ip": "10.111.20.71", "zone": "业务区",
     "db": "MySQL yxdb", "admin": "yx_app", "pw": "Yx#Welcome26", "vendor": "澜数智校"},
    {"key": "ad", "name": "教职工 AD 域", "host": "dc01." + ORG["ad_fqdn"], "ip": "10.111.10.11", "zone": "基础服务区",
     "db": "—", "admin": "LUT\\Administrator", "pw": PW["ad"], "vendor": "—"},
    {"key": "bastion", "name": "运维堡垒机", "host": "bastion." + D, "ip": "10.111.10.5", "zone": "基础服务区",
     "db": "—", "admin": "sysadmin", "pw": PW["bastion"], "vendor": "—"},
]
SYS = {s["key"]: s for s in SYSTEMS}

# GPU 服务器（计算机学院智能计算实验室，共享账号 labshare）
GPU_SERVERS = [{"host": "gpu%02d.cs.%s" % (k, D), "ip": "10.111.61.%d" % (10 + k), "gpus": "8×A800" if k < 3 else "4×L40"}
               for k in range(1, 7)]

VENDORS = [
    {"name": "澜数智校科技有限公司", "short": "澜数智校", "domain": "lanshu-edu.example",
     "role": "教务、学工、科研、招生与迎新系统开发维保", "contact": "胡志斌", "mobile": "13957310422"},
    {"name": "卡联通达信息技术有限公司", "short": "卡联通达", "domain": "kalian-card.example",
     "role": "校园一卡通系统与 POS 终端维保", "contact": "邵春雷", "mobile": "15867321905"},
    {"name": "星算云图科技有限公司", "short": "星算云图", "domain": "xingsuan-hpc.example",
     "role": "高性能计算平台集成与驻场运维", "contact": "祁思琦", "mobile": "18758306614"},
    {"name": "青柚网络工程有限公司", "short": "青柚网络", "domain": "qingyou-net.example",
     "role": "学生宿舍网络运维外包", "contact": "江晓峰", "mobile": "13665731278"},
    {"name": "墨衡信息安全测评中心有限公司", "short": "墨衡测评", "domain": "moheng-test.example",
     "role": "网络安全等级保护测评", "contact": "欧阳凯", "mobile": "13706581139"},
    {"name": "澜江农村商业银行股份有限公司", "short": "澜江农商行", "domain": "lanjiang-rcb.example",
     "role": "校园卡联名借记卡与圈存代收", "contact": "方敏", "mobile": "15988312460"},
]
VENDOR = {v["short"]: v for v in VENDORS}

# 时间线：2026 年 3 月春季学期开学 → 6 月毕业离校 → 7 月招生录取 → 9 月迎新（宿舍网开通）
#        → 10 月等保测评 → 11 月网络安全宣传周与钓鱼邮件演练
T0 = _dt.datetime(2026, 3, 2, 8, 30)


def main() -> int:
    from _lib.corpus import Corpus
    from education import office, sheets, pdfimg, text, code, ops, mailarc
    c = Corpus(INDUSTRY, __file__)
    ctx = sys.modules[__name__]
    for mod in (office, sheets, pdfimg, text, code, ops, mailarc):
        mod.build(c, ctx)
    return c.finish()


if __name__ == "__main__":
    sys.exit(main())
