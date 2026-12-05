"""芃屿网络科技（internet）测试语料生成脚本。

运行：python testdata/generators/internet.py      （从任何目录运行结果相同）
输出：testdata/corpus/internet/ 下的全部文件与 manifest.json

本文件顶部是单位画像（组织、人员、业务系统、网络、K8s 集群、外部合作方、共用口令、时间线），
各类文件的生成代码按类别放在 testdata/generators/internet/ 包里（office、sheets、pdfimg、text、code、ops、mailarc），
全部引用这里的画像，同一主机、账号、口令在不同文件里保持一致。所有单位、人员、产品与凭据均为虚构。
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

INDUSTRY = "internet"

# ======================================================================================== 单位画像
ORG = {
    "full": "芃屿网络科技有限公司",
    "short": "芃屿科技",
    "en": "Pengyu Network Technology Co., Ltd.",
    "domain": "pengyu-tech.example",
    "app": "屿集",                                   # 主营产品：本地生活电商与内容社区 App
    "app_en": "Yuji",
    "addr": "临屿市未来科技城云栖路 66 号屿集大厦",
    "idc": "栈桥云临屿一号机房",                        # 托管 IDC
    "cluster": "prod-ly1",                          # 生产 K8s 集群
    "ad_domain": "PENGYU",
    "ad_fqdn": "corp.pengyu-tech.example",
}
D = ORG["domain"]

DEPARTMENTS = [
    {"name": "平台研发部", "code": "PTYF", "head": "祁明哲"},
    {"name": "SRE 运维部", "code": "SRE", "head": "卢景行"},
    {"name": "安全部", "code": "SEC", "head": "阎子墨"},
    {"name": "数据部", "code": "DATA", "head": "温书瑶"},
    {"name": "产品部", "code": "PROD", "head": "庞若溪"},
    {"name": "客服部", "code": "KF", "head": "葛晓岚"},
    {"name": "法务部", "code": "LEGAL", "head": "柏文清"},
    {"name": "行政部", "code": "ADMIN", "head": "牛佳慧"},
    {"name": "风控与支付部", "code": "RISK", "head": "官乐天"},
]

# 姓名、账号、部门、岗位（工号、手机号、邮箱由下面按固定种子补齐）
_STAFF = [
    ("祁明哲", "qi.mingzhe", "平台研发部", "部门负责人"),
    ("谭一鸣", "tan.yiming", "平台研发部", "架构师"),
    ("米可欣", "mi.kexin", "平台研发部", "用户中心后端负责人"),
    ("覃宇航", "qin.yuhang", "平台研发部", "订单服务开发"),
    ("车雨桐", "che.yutong", "平台研发部", "支付网关开发"),
    ("邝浩然", "kuang.haoran", "平台研发部", "前端负责人"),
    ("苗苗", "miao.miao", "平台研发部", "Android 开发"),
    ("岑嘉懿", "cen.jiayi", "平台研发部", "iOS 开发"),
    ("鲍逸飞", "bao.yifei", "平台研发部", "推荐工程开发"),
    ("卢景行", "lu.jingxing", "SRE 运维部", "部门负责人"),
    ("凌峰", "ling.feng", "SRE 运维部", "容器平台负责人"),
    ("宁思远", "ning.siyuan", "SRE 运维部", "SRE 工程师"),
    ("滕书豪", "teng.shuhao", "SRE 运维部", "SRE 工程师"),
    ("骆诗雨", "luo.shiyu", "SRE 运维部", "数据库管理员"),
    ("聂远", "nie.yuan", "SRE 运维部", "网络工程师"),
    ("鄢家豪", "yan.jiahao", "SRE 运维部", "CI/CD 工程师"),
    ("阎子墨", "yan.zimo", "安全部", "部门负责人"),
    ("韶华", "shao.hua", "安全部", "应用安全工程师"),
    ("佟一帆", "tong.yifan", "安全部", "安全运营工程师"),
    ("易欣妍", "yi.xinyan", "安全部", "数据安全专员"),
    ("温书瑶", "wen.shuyao", "数据部", "部门负责人"),
    ("仲博文", "zhong.bowen", "数据部", "数仓工程师"),
    ("寇语嫣", "kou.yuyan", "数据部", "数据分析师"),
    ("荀立", "xun.li", "数据部", "算法工程师"),
    ("庞若溪", "pang.ruoxi", "产品部", "部门负责人"),
    ("司马辰", "sima.chen", "产品部", "高级产品经理"),
    ("禹晓萱", "yu.xiaoxuan", "产品部", "增长产品经理"),
    ("葛晓岚", "ge.xiaolan", "客服部", "部门负责人"),
    ("麦嘉琪", "mai.jiaqi", "客服部", "客服主管"),
    ("戚婉婷", "qi.wanting", "客服部", "质检专员"),
    ("卜子健", "bu.zijian", "客服部", "工单系统管理员"),
    ("柏文清", "bai.wenqing", "法务部", "法务总监"),
    ("郜敏", "gao.min", "法务部", "合规法务"),
    ("隋静怡", "sui.jingyi", "法务部", "合同管理"),
    ("牛佳慧", "niu.jiahui", "行政部", "部门负责人"),
    ("桂晨曦", "gui.chenxi", "行政部", "IT 桌面支持"),
    ("裴蕾", "pei.lei", "行政部", "人事专员"),
    ("毕梓萌", "bi.zimeng", "行政部", "行政采购"),
    ("官乐天", "guan.letian", "风控与支付部", "部门负责人"),
    ("阮清扬", "ruan.qingyang", "风控与支付部", "风控策略分析师"),
    ("佘晨光", "she.chenguang", "风控与支付部", "支付对账专员"),
    ("连若曦", "lian.ruoxi", "风控与支付部", "资金结算"),
    ("褚星河", "chu.xinghe", "SRE 运维部", "SRE 实习生"),
    ("巫晴", "wu.qing", "数据部", "BI 开发"),
    ("莘雅", "shen.ya", "平台研发部", "测试开发"),
    ("訾鹏", "zi.peng", "安全部", "红队工程师"),
]


def _build_staff():
    rng = random.Random("%s/portrait/staff" % INDUSTRY)
    # 工号按入职批次发放、与部门排序无关；分机按工位段散布，都不是等差数列。
    emp_pool = ["PY%05d" % (20481 + 29 * k) for k in range(len(_STAFF))]
    rng.shuffle(emp_pool)
    ext_taken = set()
    exts = []
    for _ in _STAFF:
        while True:
            n = 8806200 + rng.randrange(401) * 3 + rng.randrange(3)
            if n not in ext_taken and n != 8806299:      # 8806299 留给卢景行（作战室分机）
                ext_taken.add(n)
                exts.append(n)
                break
    exts[9] = 8806299          # 卢景行（SRE 负责人）分机即作战室分机，多处引用
    out = []
    for i, (name, acct, dept, title) in enumerate(_STAFF):
        out.append({"name": name, "account": acct, "dept": dept, "title": title,
                    "emp_id": emp_pool[i], "mobile": ids.mobile(rng),
                    "email": "%s@%s" % (acct, D), "id_card": ids.id_card(rng),
                    "ext": "0573-%d" % exts[i]})
    return out


STAFF = _build_staff()
BY_NAME = {s["name"]: s for s in STAFF}


def person(name: str) -> dict:
    return BY_NAME[name]


# 网络：IDC 机房（10.81.0.0/16 统一规划）+ 办公区 + 容器网段
NET = {
    "corp": "10.81.0.0/16",
    "infra": "10.81.10.0/24",        # 基础设施：SSO、堡垒机、CI/CD、镜像仓库、配置中心
    "svc": "10.81.20.0/24",          # 核心交易服务（虚机部署部分）
    "algo": "10.81.30.0/24",         # 推荐与风控
    "storage": "10.81.40.0/24",      # 对象存储、MySQL、Redis
    "obs": "10.81.50.0/24",          # 日志平台、监控告警
    "k8s_node": "10.81.60.0/24",     # K8s 节点
    "bigdata": "10.81.70.0/24",      # 数据仓库
    "office": "10.81.100.0/22",      # 办公网
    "kefu": "10.81.104.0/24",        # 客服坐席区（含外包坐席）
    "vpn_pool": "10.81.200.0/24",
    "pod": "172.20.0.0/17",          # 容器 Pod 网段（容器网段 172.20.0.0/16 的前半段）
    "service": "172.20.128.0/20",    # K8s Service 网段
    "container": "172.20.0.0/16",
    "idc_wan": "203.0.113.16/28",    # IDC 互联网出口
    "cdn": "198.51.100.0/26",        # CDN 回源与第三方回调地址
    "v6": "2001:db8:81::/48",
}

DEVICES = {
    "border": {"name": "PY-BR-RT01", "ip": "10.81.0.253", "wan": "203.0.113.17", "style": "cisco"},
    "fw": {"name": "PY-FW-IDC01", "ip": "10.81.0.254", "wan": "203.0.113.18", "style": "fortigate"},
    "core": {"name": "PY-CORE-SW01", "ip": "10.81.0.1", "style": "huawei"},
    "office_sw": {"name": "PY-OA-SW03", "ip": "10.81.100.1", "style": "h3c"},
    "vpn": {"name": "PY-VPN01", "host": "vpn." + D, "ip": "203.0.113.21"},
    "slb": {"name": "PY-SLB01", "vip": "203.0.113.20", "ip": "10.81.20.5"},
}

# 共用口令（多处出现，用来构造口令复用）
PW = {
    "ldap_init": "Pengyu@2026",       # SSO / LDAP 新员工初始口令（弱，单位简称+年份）
    "uc_db": "Uc#Mysql-2024!",        # 用户中心 MySQL 应用账号
    "pay_db": "Pay#Gw2026$prod",      # 支付网关数据库
    "redis": "Rds!py2023cache",       # 生产 Redis 集群 requirepass
    "harbor": "Harbor12345",          # 镜像仓库 admin（安装默认值未改，弱）
    "jenkins": "Jk#Py2025ci",         # CI 管理员
    "es": "Es-elastic#2025",          # 日志平台 elastic 超级用户
    "grafana": "Graf@na2024",         # 监控 Grafana admin
    "vpn": "PyVpn@2026",              # 外包 / 驻场 VPN 统一初始口令（弱）
    "root": "Pengyu@123",             # 历史虚机 root 口令（弱）
    "dw": "Dw!Ck2025ana",             # 数据仓库 ClickHouse 分析账号
    "bastion": "Jump#Py2026!x",       # 堡垒机 sysadmin
    "minio": "MinIO#Root-2025",       # 对象存储 root
    "kefu": "Kefu@123456",            # 客服系统外包坐席统一口令（弱）
    "net": "PyNet@2022",              # 网络设备本地账号（弱）
    "snmp_ro": "public",
    "snmp_rw": "Py-RW-snmp2025",
    "conf": "Cfg#Center2026",         # 配置中心 prod 命名空间管理口令
    "rec": "Rec#Milvus77",            # 推荐向量库
    "ad": "Py-AD#Adm!2024",           # 办公域管理员
}

SYSTEMS = [
    {"key": "ucenter", "name": "用户中心", "host": "ucenter." + D, "ip": "10.81.20.11", "db": "MySQL ucenter（ucenter-db01 10.81.40.11）",
     "admin": "uc_app", "pw": PW["uc_db"], "owner": "米可欣"},
    {"key": "pay", "name": "支付网关", "host": "paygw." + D, "ip": "10.81.20.21", "db": "MySQL paydb（pay-db01 10.81.40.21）",
     "admin": "pay_svc", "pw": PW["pay_db"], "owner": "车雨桐"},
    {"key": "order", "name": "订单服务", "host": "order-svc.prod.svc." + D, "ip": "172.20.3.41", "db": "MySQL order_00～15 分库",
     "admin": "order_rw", "pw": "Ord#Shard16-2025", "owner": "覃宇航"},
    {"key": "rec", "name": "推荐服务", "host": "rec." + D, "ip": "10.81.30.15", "db": "向量库 rec-milvus 10.81.30.18",
     "admin": "rec_svc", "pw": PW["rec"], "owner": "鲍逸飞"},
    {"key": "conf", "name": "配置中心", "host": "pyconf." + D, "ip": "10.81.10.40", "db": "MySQL pyconf",
     "admin": "conf_admin", "pw": PW["conf"], "owner": "谭一鸣"},
    {"key": "oss", "name": "对象存储", "host": "oss." + D, "ip": "10.81.40.30", "db": "S3 兼容对象存储（4 节点纠删码）",
     "admin": "minio-root", "pw": PW["minio"], "owner": "骆诗雨"},
    {"key": "log", "name": "日志平台", "host": "logs." + D, "ip": "10.81.50.10", "db": "Elasticsearch 集群（6 节点）",
     "admin": "elastic", "pw": PW["es"], "owner": "宁思远"},
    {"key": "mon", "name": "监控告警", "host": "grafana." + D, "ip": "10.81.50.20", "db": "Prometheus + Alertmanager",
     "admin": "admin", "pw": PW["grafana"], "owner": "滕书豪"},
    {"key": "ci", "name": "CI/CD", "host": "ci." + D, "ip": "10.81.10.30", "db": "代码托管 git.%s + 流水线" % D,
     "admin": "ci-admin", "pw": PW["jenkins"], "owner": "鄢家豪"},
    {"key": "k8s", "name": "容器平台（Kubernetes）", "host": "k8s-api." + D, "ip": "10.81.60.10", "db": "etcd ×3（10.81.60.11～13）",
     "admin": "kubernetes-admin", "pw": "（证书认证）", "owner": "凌峰"},
    {"key": "dw", "name": "数据仓库", "host": "dw." + D, "ip": "10.81.70.10", "db": "ClickHouse + Hive",
     "admin": "dw_analyst", "pw": PW["dw"], "owner": "仲博文"},
    {"key": "appgw", "name": "App 网关", "host": "api." + D, "ip": "10.81.20.5", "db": "Redis 限流集群",
     "admin": "gw-ops", "pw": "Gw#Ops-2025", "owner": "谭一鸣"},
    {"key": "registry", "name": "镜像仓库", "host": "registry." + D, "ip": "10.81.10.35", "db": "PostgreSQL harbor",
     "admin": "admin", "pw": PW["harbor"], "owner": "鄢家豪"},
    {"key": "bastion", "name": "运维堡垒机", "host": "jump." + D, "ip": "10.81.10.20", "db": "—",
     "admin": "sysadmin", "pw": PW["bastion"], "owner": "宁思远"},
    {"key": "sso", "name": "统一认证（SSO / LDAP）", "host": "sso." + D, "ip": "10.81.10.10", "db": "LDAP dc=pengyu-tech,dc=example",
     "admin": "cn=admin", "pw": "Ldap#Root-2023", "owner": "佟一帆"},
    {"key": "kefu", "name": "客服工单系统", "host": "kefu." + D, "ip": "10.81.20.41", "db": "SQL Server KefuTicket（kefu-db01 10.81.20.42）",
     "admin": "kefu_admin", "pw": "KfAdm#2025q", "owner": "卜子健"},
    {"key": "risk", "name": "风控引擎", "host": "risk." + D, "ip": "10.81.30.25", "db": "Redis 画像 + 规则库",
     "admin": "risk_ops", "pw": "Risk#Eng2026", "owner": "阮清扬"},
]
SYS = {s["key"]: s for s in SYSTEMS}

VENDORS = [
    {"name": "栈桥云计算有限公司", "short": "栈桥云", "domain": "zhanqiao-cloud.example", "role": "IDC 机柜托管与云主机",
     "contact": "蒯文博", "mobile": "13958120731"},
    {"name": "羽信通讯科技有限公司", "short": "羽信通讯", "domain": "yuxin-sms.example", "role": "短信验证码与营销短信通道",
     "contact": "欧阳婧", "mobile": "13606718842"},
    {"name": "汇岚支付服务有限公司", "short": "汇岚支付", "domain": "huilan-pay.example", "role": "第三方支付通道与清结算",
     "contact": "缪志远", "mobile": "18857103365"},
    {"name": "衡安信息安全技术有限公司", "short": "衡安信息", "domain": "hengan-sec.example", "role": "渗透测试与安全众测",
     "contact": "符雪", "mobile": "15168309927"},
    {"name": "知微客服外包服务有限公司", "short": "知微客服", "domain": "zhiwei-bpo.example", "role": "外包客服坐席（120 席）",
     "contact": "景春燕", "mobile": "13867452208"},
    {"name": "律衡律师事务所", "short": "律衡律所", "domain": "lvheng-law.example", "role": "个人信息保护与数据合规常年法律顾问",
     "contact": "黎书言", "mobile": "13575620419"},
]
VENDOR = {v["short"]: v for v in VENDORS}

# K8s 生产集群
K8S = {
    "cluster": ORG["cluster"],
    "api": "https://k8s-api.%s:6443" % D,
    "masters": ["10.81.60.11", "10.81.60.12", "10.81.60.13"],
    "namespaces": ["prod-trade", "prod-user", "prod-rec", "prod-infra", "monitoring", "logging"],
}

# 时间线：2026 年 4 月—11 月。5 月 K8s 升级；6 月 18 日大促；8 月对象存储公开桶事件（白帽经 SRC 报告）；
# 9 月配置中心迁移；10 月 15 日支付网关 P1 故障；10 月 App 6.8 灰度；11 月 11 日大促值守。
T0 = _dt.datetime(2026, 4, 1, 9, 0)


def main() -> int:
    from _lib.corpus import Corpus
    from internet import office, sheets, pdfimg, text, code, ops, mailarc
    c = Corpus(INDUSTRY, __file__)
    ctx = sys.modules[__name__]
    for mod in (office, sheets, pdfimg, text, code, ops, mailarc):
        mod.build(c, ctx)
    return c.finish()


if __name__ == "__main__":
    sys.exit(main())
