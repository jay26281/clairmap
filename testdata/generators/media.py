"""泱声广电传媒集团（media）测试语料生成脚本。

运行：python testdata/generators/media.py      （从任何目录运行结果相同）
输出：testdata/corpus/media/ 下的全部文件与 manifest.json

本文件顶部是单位画像（组织、频道、人员、业务系统、网络、外部合作方、共用口令、时间线），各类文件的生成代码
按类别放在 testdata/generators/media/ 包里（office、sheets、pdfimg、text、code、ops、mailarc），全部引用
这里的画像，同一主机、账号、口令、推流地址在不同文件里保持一致。所有单位、人员、频道、产品均为虚构。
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

INDUSTRY = "media"

# ======================================================================================== 单位画像
ORG = {
    "full": "泱声广电传媒集团有限公司",
    "short": "泱声传媒",
    "en": "Yangsheng Broadcasting & Media Group Co., Ltd.",
    "domain": "yangsheng-media.example",
    "addr": "泱州市临湖新区广电路 1 号泱声广电中心",
    "ad_domain": "YANGSHENG",
    "ad_fqdn": "corp.yangsheng-media.example",
}
D = ORG["domain"]

# 自办频道与产品（均为虚构）
CHANNELS = {
    "ws": {"name": "泱声卫视", "code": "YSWS", "sid": 101, "mcast": "239.91.1.1", "push_app": "ysws"},
    "xw": {"name": "泱声新闻综合频道", "code": "YSXW", "sid": 102, "mcast": "239.91.1.2", "push_app": "ysxw"},
    "ds": {"name": "泱声都市生活频道", "code": "YSDS", "sid": 103, "mcast": "239.91.1.3", "push_app": "ysds"},
    "fm": {"name": "泱声之声 FM98.6", "code": "YSFM", "sid": 201, "mcast": "239.91.2.1", "push_app": "ysfm"},
}
APP_NAME = "泱视频"          # 融媒体客户端

DEPARTMENTS = [
    {"name": "技术中心", "code": "JSZX", "head": "宁致远"},
    {"name": "播出部", "code": "BCB", "head": "周岚"},
    {"name": "新闻中心", "code": "XWZX", "head": "方若溪"},
    {"name": "新媒体中心", "code": "XMT", "head": "骆子墨"},
    {"name": "总编室", "code": "ZBS", "head": "申卫东"},
    {"name": "广告部", "code": "GGB", "head": "姬红"},
    {"name": "节目制作部", "code": "JMZZ", "head": "阚海涛"},
    {"name": "传输部", "code": "CSB", "head": "包建国"},
    {"name": "版权运营部", "code": "BQYY", "head": "贲晓雯"},
    {"name": "行政部", "code": "XZB", "head": "臧丽华"},
]

# 姓名、账号、部门、岗位（工号、手机号、邮箱、身份证号由下面按固定种子补齐）
_STAFF = [
    ("宁致远", "ning.zhiyuan", "技术中心", "主任"),
    ("柏青", "bai.qing", "技术中心", "网络安全主管"),
    ("乔一帆", "qiao.yifan", "技术中心", "系统管理员"),
    ("庞晓楠", "pang.xiaonan", "技术中心", "数据库管理员"),
    ("车文博", "che.wenbo", "技术中心", "应用开发工程师"),
    ("闵慧", "min.hui", "技术中心", "桌面运维"),
    ("祁星宇", "qi.xingyu", "技术中心", "媒资系统管理员"),
    ("周岚", "zhou.lan", "播出部", "主任"),
    ("杜一鸣", "du.yiming", "播出部", "播出值机员"),
    ("隋雨晴", "sui.yuqing", "播出部", "播出值机员"),
    ("卜振华", "bu.zhenhua", "播出部", "播控工程师"),
    ("栾佳", "luan.jia", "播出部", "编单员"),
    ("苗晨阳", "miao.chenyang", "播出部", "播出值机员"),
    ("方若溪", "fang.ruoxi", "新闻中心", "主任"),
    ("晏鹏飞", "yan.pengfei", "新闻中心", "记者"),
    ("喻婷", "yu.ting", "新闻中心", "编辑"),
    ("计宏伟", "ji.hongwei", "新闻中心", "审稿编辑"),
    ("甄小满", "zhen.xiaoman", "新闻中心", "出镜记者"),
    ("骆子墨", "luo.zimo", "新媒体中心", "主任"),
    ("钮可欣", "niu.kexin", "新媒体中心", "新媒体编辑"),
    ("翟浩然", "zhai.haoran", "新媒体中心", "直播运营"),
    ("蓝心悦", "lan.xinyue", "新媒体中心", "账号运营"),
    ("冉立", "ran.li", "新媒体中心", "客户端产品经理"),
    ("申卫东", "shen.weidong", "总编室", "主任"),
    ("鞠明月", "ju.mingyue", "总编室", "编排主管"),
    ("储晓峰", "chu.xiaofeng", "总编室", "审片员"),
    ("姬红", "ji.hong", "广告部", "主任"),
    ("符嘉怡", "fu.jiayi", "广告部", "广告编排"),
    ("糜凯", "mi.kai", "广告部", "客户经理"),
    ("阚海涛", "kan.haitao", "节目制作部", "主任"),
    ("桑语", "sang.yu", "节目制作部", "制片人"),
    ("樊静怡", "fan.jingyi", "节目制作部", "导演"),
    ("仲伟", "zhong.wei", "节目制作部", "后期剪辑"),
    ("戚东", "qi.dong", "节目制作部", "灯光师"),
    ("包建国", "bao.jianguo", "传输部", "主任"),
    ("景浩", "jing.hao", "传输部", "卫星上行值班员"),
    ("寇志强", "kou.zhiqiang", "传输部", "IPTV 工程师"),
    ("牧云", "mu.yun", "传输部", "传输监控员"),
    ("贲晓雯", "ben.xiaowen", "版权运营部", "主任"),
    ("蒲子健", "pu.zijian", "版权运营部", "版权专员"),
    ("臧丽华", "zang.lihua", "行政部", "主任"),
    ("时雨", "shi.yu", "行政部", "人事专员"),
    ("富强", "fu.qiang", "行政部", "后勤主管"),
    ("郁佳", "yu.jia", "行政部", "档案管理员"),
    ("沙玲", "sha.ling", "行政部", "财务会计"),
    ("莫砚秋", "mo.yanqiu", "节目制作部", "转播车摄像师"),
    ("阮青山", "ruan.qingshan", "新媒体中心", "外场推流工程师"),
    ("桂晓澜", "gui.xiaolan", "新媒体中心", "直播技术导播"),
    ("雍千帆", "yong.qianfan", "节目制作部", "航拍飞手"),
]


def _build_staff():
    rng = random.Random("%s/portrait/staff" % INDUSTRY)
    out = []
    for i, (name, acct, dept, title) in enumerate(_STAFF):
        out.append({"name": name, "account": acct, "dept": dept, "title": title,
                    "emp_id": "YS%05d" % (20417 + i * 29), "mobile": ids.mobile(rng),
                    "email": "%s@%s" % (acct, D), "id_card": ids.id_card(rng),
                    "ext": "0739-%d" % (6638000 + i * 11)})
    return out


STAFF = _build_staff()
BY_NAME = {s["name"]: s for s in STAFF}


def person(name: str) -> dict:
    return BY_NAME[name]


# 网络
NET = {
    "office": "10.91.0.0/16",
    "core": "10.91.1.0/24",            # 核心服务区（域控、堡垒机、日志）
    "play": "10.91.10.0/24",           # 播出网（安全播出区，与制作网经单向网闸）
    "app": "10.91.20.0/24",            # 应用区（媒资、采编、发布、直播、广告、版权）
    "nle": "10.91.30.0/24",            # 非编制作网
    "iptv": "10.91.40.0/24",           # IPTV 头端
    "trans": "10.91.50.0/24",          # 传输与卫星监控
    "desktop": "10.91.100.0/22",
    "vpn_pool": "10.91.200.0/24",
    "internet": "203.0.113.32/28",     # 互联网出口
    "cable": "198.51.100.40/29",       # 与泱州有线 IPTV 平台的对接链路
    "mcast": "239.91.0.0/16",          # IPTV 组播
}

DEVICES = {
    "core": {"name": "YS-CORE-SW01", "ip": "10.91.1.1", "style": "huawei"},
    "fw_edge": {"name": "YS-FW-EDGE01", "ip": "10.91.1.254", "wan": "203.0.113.34", "style": "fortigate"},
    "play_sw": {"name": "YS-PLAY-SW01", "ip": "10.91.10.1", "style": "h3c"},
    "trans_rtr": {"name": "YS-TRANS-RTR01", "ip": "10.91.50.1", "wan": "198.51.100.42", "style": "cisco"},
    "gap": {"name": "单向导入网闸 GAP-01", "ip": "10.91.10.254", "peer": "10.91.20.254"},
    "vpn": {"name": "YS-SSLVPN", "host": "vpn." + D, "ip": "203.0.113.40"},
    "push": {"host": "push.live." + D, "ip": "203.0.113.45"},          # 直播推流入口（公网）
    "origin": {"host": "origin." + D, "ip": "10.91.20.71", "wan": "203.0.113.46"},
}

# 共用口令（多处出现，用来构造口令复用）
PW = {
    "play": "Ys#Play2022",          # 播控服务器 / 播出工作站本地管理员（2022-06-18 播控上线时设置，2026-06-18 主备割接沿用；再之前的旧口令为 Play@2018，见 2018 年竣工资料）
    "mam": "Mam!Yangsheng88",       # 媒资库应用账号
    "live": "YsLive@2025",          # 直播推流平台运维账号（弱：简称+年份）
    "net": "Ysmedia@123",           # 网络设备本地账号（弱）
    "dc": "Ys-AD#Adm!2021",         # 域管理员
    "cms": "Cms#Rmt2023",           # 融媒体发布平台
    "iptv": "Iptv#Head2020",        # IPTV 头端编码复用设备
    "sat": "Sat#Mon2021",           # 卫星传输监控平台
    "vpn": "YsVpn@2026",            # 远程运维 VPN（弱）
    "encoder": "admin",             # 编码器 / 卫星接收机 Web 出厂口令（默认）
    "rundown": "Rd#News2024",       # 节目串联单系统
    "news": "News#Cb2024",          # 新闻采编系统
    "snmp_ro": "public",
    "snmp_rw": "Ys-RW-snmp2025",
}

# 直播推流密钥（推流地址 = rtmp://push.live.<D>/<app>/<stream>?auth_key=...）
STREAM = {
    "ws": "ysws-main-7c41e9a2d05b",
    "xw": "ysxw-main-3f8d1b6c92e4",
    "marathon": "ys-marathon-0920-b6e17d4a",
    "gala": "ys-gala-0925-5d9a2c71f8e3",
}
CDN_AUTH_KEY = "YsCdnTypeA-9e4b71c2f06d"      # CDN A 型鉴权主 KEY（回源与播放鉴权共用）

SYSTEMS = [
    {"key": "play", "name": "播出控制系统（主备播出服务器）", "host": "ys-play-srv01", "ip": "10.91.10.21",
     "zone": "播出网", "db": "SQL Server PLAYDB", "admin": "playadmin", "pw": PW["play"], "vendor": "凌波广电"},
    {"key": "mam", "name": "媒资管理系统", "host": "mam." + D, "ip": "10.91.20.11", "zone": "应用区",
     "db": "Oracle MAMDB", "admin": "mam_app", "pw": PW["mam"], "vendor": "墨渊软件"},
    {"key": "nle", "name": "非编网共享存储", "host": "nle-fs01", "ip": "10.91.30.10", "zone": "非编制作网",
     "db": "NAS 共享 /media", "admin": "nleadmin", "pw": "Nle@Ys2019", "vendor": "墨渊软件"},
    {"key": "news", "name": "新闻采编系统", "host": "news." + D, "ip": "10.91.20.21", "zone": "应用区",
     "db": "Oracle NEWSDB", "admin": "news_app", "pw": PW["news"], "vendor": "墨渊软件"},
    {"key": "cms", "name": "融媒体发布平台", "host": "cms." + D, "ip": "10.91.20.31", "zone": "应用区",
     "db": "MySQL cmsdb", "admin": "cms_admin", "pw": PW["cms"], "vendor": "—"},
    {"key": "rundown", "name": "节目串联单系统", "host": "rundown." + D, "ip": "10.91.20.41", "zone": "应用区",
     "db": "PostgreSQL rundowndb", "admin": "rd_admin", "pw": PW["rundown"], "vendor": "—"},
    {"key": "live", "name": "直播推流平台", "host": "live." + D, "ip": "10.91.20.51", "zone": "应用区",
     "db": "MySQL livedb", "admin": "live_ops", "pw": PW["live"], "vendor": "云栈视讯"},
    {"key": "copyright", "name": "版权管理系统", "host": "copyright." + D, "ip": "10.91.20.61", "zone": "应用区",
     "db": "MySQL crdb", "admin": "cr_admin", "pw": "Cr#Ys2022x", "vendor": "—"},
    {"key": "cdn", "name": "CDN 回源服务", "host": "origin." + D, "ip": "10.91.20.71", "zone": "应用区（DMZ 映射）",
     "db": "—", "admin": "cdn_ops", "pw": "Cdn#Origin24", "vendor": "云栈视讯"},
    {"key": "adv", "name": "广告编排系统", "host": "adsched." + D, "ip": "10.91.20.81", "zone": "应用区",
     "db": "SQL Server ADSDB", "admin": "ads_admin", "pw": "Adv#Sched2023", "vendor": "—"},
    {"key": "smm", "name": "新媒体账号管理系统", "host": "social." + D, "ip": "10.91.20.91", "zone": "应用区",
     "db": "MongoDB smm", "admin": "smm_admin", "pw": "Smm!Ys2025", "vendor": "—"},
    {"key": "app", "name": "融媒体客户端后端（泱视频 App）", "host": "api.app." + D, "ip": "10.91.20.101",
     "zone": "应用区", "db": "MySQL appdb", "admin": "app_svc", "pw": "App$Ysv2025", "vendor": "—"},
    {"key": "iptv", "name": "IPTV 头端（编码复用）", "host": "iptv-head01", "ip": "10.91.40.10", "zone": "IPTV 头端",
     "db": "—", "admin": "iptvadmin", "pw": PW["iptv"], "vendor": "星衡传输"},
    {"key": "sat", "name": "卫星传输监控系统", "host": "sat-mon01", "ip": "10.91.50.20", "zone": "传输网",
     "db": "PostgreSQL satmon", "admin": "satmon", "pw": PW["sat"], "vendor": "星衡传输"},
    {"key": "dc", "name": "统一身份认证（AD 域）", "host": "ad01." + ORG["ad_fqdn"], "ip": "10.91.1.10",
     "zone": "核心服务区", "db": "—", "admin": "YANGSHENG\\Administrator", "pw": PW["dc"], "vendor": "—"},
    {"key": "bastion", "name": "运维堡垒机", "host": "bastion." + D, "ip": "10.91.1.20", "zone": "核心服务区",
     "db": "—", "admin": "sysadmin", "pw": "Bst#Ys2025!q", "vendor": "—"},
]
SYS = {s["key"]: s for s in SYSTEMS}

VENDORS = [
    {"name": "凌波广电系统有限公司", "short": "凌波广电", "domain": "lingbo-bcs.example",
     "role": "播出控制系统与硬盘播出服务器供货及维保", "contact": "邬启明", "mobile": "13907391148"},
    {"name": "墨渊媒资软件有限公司", "short": "墨渊软件", "domain": "moyuan-soft.example",
     "role": "媒资管理系统、非编网与新闻采编系统", "contact": "伍嘉禾", "mobile": "13574125530"},
    {"name": "星衡传输技术有限公司", "short": "星衡传输", "domain": "xingheng-tx.example",
     "role": "卫星上行、传输监控与 IPTV 头端集成", "contact": "裴立军", "mobile": "15873906627"},
    {"name": "云栈视讯科技有限公司", "short": "云栈视讯", "domain": "yunzhan-video.example",
     "role": "直播推流云服务与 CDN 分发", "contact": "濮思琪", "mobile": "18673902215"},
    {"name": "鸿影文化传播有限公司", "short": "鸿影文化", "domain": "hongying-film.example",
     "role": "电视剧与纪录片版权方（发行）", "contact": "温书瑶", "mobile": "13817265093"},
    {"name": "晨曦广告有限公司", "short": "晨曦广告", "domain": "chenxi-ad.example",
     "role": "卫视频道广告总代理", "contact": "解宏亮", "mobile": "13687391042"},
    {"name": "泱州有线网络有限公司", "short": "泱州有线", "domain": "yzcable.example",
     "role": "IPTV 与有线电视传输合作运营商", "contact": "龙海波", "mobile": "13973902816"},
]
VENDOR = {v["short"]: v for v in VENDORS}

# 外部单位的统一社会信用代码与收款账号：全行业只此一份，各文件引用（实体一致性）
# 泱声传媒自己的收款账号（合同、结算里作为甲方 / 付款方出现）
ORG_BANK = "6214830577018716682"
VENDOR_ENTITY = {
    "凌波广电": {"uscc": "911101018DTFBWDQ51", "bank": "6228485415494195238", "bank_name": "泱州市广电路支行"},
    "墨渊软件": {"uscc": "913201065ET877240F", "bank": "6228488760932514491", "bank_name": "泱州市湖滨支行"},
    "星衡传输": {"uscc": "911101012QP0HLTG01", "bank": "6228480359830889101", "bank_name": "泱州市临湖支行"},
    "云栈视讯": {"uscc": "91110101521KBKGR1C", "bank": "6228489515235355607", "bank_name": "泱州市广电路支行"},
    "鸿影文化": {"uscc": "91320106868NBXHD02", "bank": "6228483171994288963", "bank_name": "泱州市湖滨支行"},
    "晨曦广告": {"uscc": "91510107W4DFAJEA2G", "bank": "6228482193017131559", "bank_name": "泱州市广电路支行"},
    "泱州有线": {"uscc": "91430104L750AXXB2F", "bank": "6228483090655531612", "bank_name": "泱州市临湖支行"},
}

# 2026 年已签版权合同的三部剧（合同 PDF、采购台账、谈判方案三处引用同一份数据，金额单位：万元）
DRAMA_LICENSES = [
    {"title": "临湖人家", "eps": 40, "licensor": "鸿影文化", "rights": "卫视首轮 + 网络非独家",
     "start": "2026-10-01", "end": "2028-09-30", "price": 68.0, "first_pay": 816.0},
    {"title": "长河以北", "eps": 36, "licensor": "鸿影文化", "rights": "卫视首轮",
     "start": "2026-07-01", "end": "2028-06-30", "price": 52.0, "first_pay": 561.6},
    {"title": "春分", "eps": 32, "licensor": "鸿影文化", "rights": "卫视首轮",
     "start": "2026-04-01", "end": "2028-03-31", "price": 45.0, "first_pay": 432.0},
]
DRAMA_TOTAL = sum(d["eps"] * d["price"] for d in DRAMA_LICENSES)   # = 6032（万元）

# 版权采购的其他两家权利方（不是系统维保厂商，只在版权台账 / 谈判中出现）
OTHER_LICENSEES = {
    "临湖星辰影视制作有限公司": {"uscc": "91440106Y6F2X1MR2W", "bank": "6228487834516763278",
                          "bank_name": "临湖市滨湖支行", "contact": "梁思远", "tel": "0739-66120875"},
    "泱州纪实文化传媒有限公司": {"uscc": "913201061GHU4BGM8Y", "bank": "6228487927453101260",
                          "bank_name": "泱州市广电路支行", "contact": "褚晴", "tel": "0739-66341902"},
}

# 文件内容的时间线：2026 年 3 月—11 月。2022-06-18 播控系统上线（口令 Ys#Play2022 即当时设置）；
# 2026-06-18 播控主备服务器硬件割接（口令沿用）；9 月 20 日泱州国际马拉松外场直播；
# 9 月 25 日中秋晚会直播；10 月 1 日—7 日国庆安全播出保障期；11 月接受安全播出检查。
T0 = _dt.datetime(2026, 3, 2, 9, 0)


def main() -> int:
    from _lib.corpus import Corpus
    from media import office, sheets, pdfimg, text, code, ops, mailarc
    c = Corpus(INDUSTRY, __file__)
    ctx = sys.modules[__name__]
    for mod in (office, sheets, pdfimg, text, code, ops, mailarc):
        mod.build(c, ctx)
    return c.finish()


if __name__ == "__main__":
    sys.exit(main())
