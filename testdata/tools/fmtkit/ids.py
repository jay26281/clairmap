"""格式有效的测试标识（D28 之后按真实格式与真实号段取值，README 第 4 条）与虚构数据规则的校验函数。

生成函数都接收 random.Random，结果确定：
    id_card(rng, region=None, birth=None, male=None)   18 位身份证号（区划码、出生日期、校验位有效）
    bank_card(rng, bin_prefix="622848", length=19)     银行卡号（Luhn 有效）
    uscc(rng, region=None)                             统一社会信用代码（GB 32100 校验位有效，内含 GB 11714 组织机构代码校验位）
    mobile(rng)、landline(rng, area="0571")             手机号（真实号段）、固定电话
    mac_address(rng, style="colon"|"dash"|"cisco")     本地管理位置 1 的 MAC（不会与真实厂商 OUI 冲突）
    ip_in(rng, "10.12.0.0/16")、doc_ip(rng)             指定网段 / 文档地址段内的地址
    person_name(rng)                                   虚构中文姓名
    weak_password(rng)、strong_password(rng)           弱口令（来自 WEAK_PASSWORDS）/ 随机强口令
    aws_example_keys()                                 AWS 官方示例 AK / SK（README 规定只能用这两个值）
    aliyun_keys(rng)、tencent_keys(rng)、huawei_keys(rng)  其他云的 AK / SK（随机，格式正确）

新实体类型（ontology.md 2.2 的 40 个新类型）的取值生成，见本文件末尾"新实体类型"一节：
    返回 Val（str 的子类）：文本原样就是 planted 的 value，另带 .normalized（期望规范值）与 .grade（A / B / C / N），
    用 planted(type, v, where, **v.kw()) 登记；validate 重新计算级别，与 v.grade 不一致即报错。
    D28（ADR-0031）：号码类与标识类默认按真实格式与真实号段取值（级别 C，可能与真实值重合，这是允许的）；
    原来的测试标记形态（7e57、2099、TAC 00、MCC 001、000 前导、99 区划段……）保留为可选参数 marked=True
    或 *_b / *_2099 后缀的函数（级别 B 或 C），登记在 MARKED_SAMPLERS；名称一律虚构，可访问目标只用保留范围。
    M1：service、web_path、mobile_app_name、mini_program_name、official_account_name、app_package、wechat_appid、
        wecom_corpid、feishu_app_id、apple_team_id、alipay_appid、biz_id、gh_original_id、dcloud_appid、wxpay_mch、
        alipay_pid、unionpay_mch、qq_connect_appid、sdk_key、icp_number、psb_number、telecom_license、
        softcopyright_number、mlps_number、ssh_public_line、ssh_fingerprint、qq_number、wechat_id、social_handle
    M2：network_zone、qq_group、wechat_room、feishu_chat、dingtalk_chat、chat_group_name、device_serial 系列、
        remote_access_id、imei / imsi / iccid / meid / android_id / advertising_id / udid、product、database_name、
        file_share、code_repo、aws_account、aliyun_account、tencent_account、azure_subscription、aws_instance_id、
        aliyun_resource_id、object_bucket、user_group、ad_domain、webhook、passport_uto、passport_cn、hkm_permit、
        tw_permit、employee_no / member_no、bank_account、iban_xx、iban_real、evm_address、cve、cnvd、cnnvd
        （cve_2099、cnvd_2099、cnnvd_2099 是标记形态）、reported_issue
    M3+：asn、asn_public、ssid、facility、file_path、container_image、file_hash、data_asset、k8s_cluster、
        plate_number、vin、address、threat_actor、attack_tool
    旧类型的标记写法：id_card_b（区划段 99）、bank_card_b（MII 0）、uscc_b（区划段 000000）；旧类型的默认写法不变。
    SAMPLERS 登记每个新类型的默认生成函数，MARKED_SAMPLERS 登记标记形态（供 _selftest.newtypes_check 逐个核对）。

校验函数（validate 使用）：
    id_card_ok、luhn_ok、uscc_ok、mobile_ok、phone_ok、mac_ok、
    ip_allowed、cidr_allowed、domain_allowed、email_allowed、url_allowed、access_key_ok
"""
from __future__ import annotations

import datetime as _dt
import ipaddress
import random
import re
import string
from typing import Optional, Tuple
from urllib.parse import urlsplit

from .conventions import AWS_EXAMPLE_ACCESS_KEY, AWS_EXAMPLE_SECRET_KEY, CONV, PROVINCE_CODES

# ---------------------------------------------------------------- 身份证

ID_WEIGHTS = (7, 9, 10, 5, 8, 4, 2, 1, 6, 3, 7, 9, 10, 5, 8, 4, 2)
ID_CHECK = "10X98765432"
# 常见县级行政区划代码（格式有效即可；不对应任何具体个人）
REGIONS = ("110101", "110105", "310101", "310115", "320106", "330106", "330110", "340104", "350203",
           "370202", "420106", "430104", "440106", "440305", "500103", "510107", "610113", "120101")


# 省级简称 → 该省几个真实的县级区划码（各省会与大城市的市辖区；格式有效、合理即可，不对应任何具体个人或单位）
PROVINCE_REGIONS = {
    "京": ("110101", "110105", "110108"), "津": ("120101", "120104"), "冀": ("130102", "130302"),
    "晋": ("140105", "140302"), "蒙": ("150102", "150202"), "辽": ("210102", "210202"), "吉": ("220102", "220202"),
    "黑": ("230102", "230602"), "沪": ("310101", "310104", "310115"), "苏": ("320106", "320508"),
    "浙": ("330102", "330106", "330110"), "皖": ("340104", "340202"), "闽": ("350102", "350203"),
    "赣": ("360102", "360402"), "鲁": ("370102", "370202"), "豫": ("410102", "410202"), "鄂": ("420106", "420111"),
    "湘": ("430104", "430202"), "粤": ("440106", "440305"), "桂": ("450103", "450302"), "琼": ("460105", "460202"),
    "渝": ("500103", "500105"), "川": ("510104", "510107"), "贵": ("520102", "520302"), "云": ("530102", "530302"),
    "藏": ("540102",), "陕": ("610103", "610113"), "甘": ("620102", "620302"), "青": ("630102",),
    "宁": ("640104",), "新": ("650102", "650202"),
}
PROVINCE_ABBR = "".join(PROVINCE_CODES)           # 31 个省级简称


def region_ok(code: str) -> bool:
    """6 位区划码：首位非 0，前两位是 GB/T 2260 的省级代码（含台港澳 71、81、82）。只查格式，不核对是否真有这个县。"""
    return bool(re.fullmatch(r"[1-9]\d{5}", code or "")) and (code[:2] in PROVINCE_CODES.values()
                                                             or code[:2] in ("71", "81", "82"))


def id_check_digit(body17: str) -> str:
    return ID_CHECK[sum(int(c) * w for c, w in zip(body17, ID_WEIGHTS)) % 11]


def id_card(rng: random.Random, region: Optional[str] = None, birth: Optional[_dt.date] = None,
            male: Optional[bool] = None) -> str:
    region = region or rng.choice(REGIONS)
    if birth is None:
        birth = _dt.date(1965, 1, 1) + _dt.timedelta(days=rng.randrange(0, 365 * 38))
    seq = rng.randrange(0, 100)
    sex = rng.randrange(0, 10)
    if male is not None:
        sex = (sex | 1) if male else (sex & ~1)
    body = "%s%s%02d%d" % (region, birth.strftime("%Y%m%d"), seq, sex % 10)
    return body + id_check_digit(body)


def id_card_ok(s: str) -> bool:
    if not re.fullmatch(r"\d{17}[\dX]", s or ""):
        return False
    try:
        d = _dt.date(int(s[6:10]), int(s[10:12]), int(s[12:14]))
    except ValueError:
        return False
    if not (1900 <= d.year <= 2026):
        return False
    if not re.fullmatch(r"[1-9]\d{5}", s[:6]):
        return False
    return id_check_digit(s[:17]) == s[17]


# ---------------------------------------------------------------- 银行卡（Luhn）

def luhn_digit(body: str) -> str:
    total = 0
    for i, c in enumerate(reversed(body)):
        d = int(c)
        if i % 2 == 0:
            d *= 2
            if d > 9:
                d -= 9
        total += d
    return str((10 - total % 10) % 10)


def bank_card(rng: random.Random, bin_prefix: str = "622848", length: int = 19) -> str:
    body = bin_prefix + "".join(str(rng.randrange(10)) for _ in range(length - len(bin_prefix) - 1))
    return body + luhn_digit(body)


def luhn_ok(s: str) -> bool:
    s = (s or "").replace(" ", "").replace("-", "")
    return bool(re.fullmatch(r"\d{12,19}", s)) and luhn_digit(s[:-1]) == s[-1]


def meid_check_digit(hex14: str) -> str:
    """MEID 的第 15 位校验位（3GPP2 C.S0072 的十六进制 Luhn：自右向左隔位加倍，加倍后大于 15 的减 15，再按模 16 补足）。"""
    total = 0
    for i, c in enumerate(reversed(hex14)):
        d = int(c, 16)
        if i % 2 == 0:
            d *= 2
            if d > 15:
                d -= 15
        total += d
    return "%X" % ((16 - total % 16) % 16)


# ---------------------------------------------------------------- 统一社会信用代码（GB 32100-2015）

USCC_CHARS = "0123456789ABCDEFGHJKLMNPQRTUWXY"
USCC_WEIGHTS = (1, 3, 9, 27, 19, 26, 16, 17, 20, 29, 25, 13, 8, 24, 10, 30, 28)
ORG_WEIGHTS = (3, 7, 9, 10, 5, 8, 4, 2)


def _org_check(body8: str) -> str:
    """GB 11714 组织机构代码校验位。"""
    def v(c):
        return int(c) if c.isdigit() else ord(c) - 55
    r = 11 - sum(v(c) * w for c, w in zip(body8, ORG_WEIGHTS)) % 11
    return "X" if r == 10 else "0" if r == 11 else str(r)


def uscc_check_digit(body17: str) -> str:
    r = 31 - sum(USCC_CHARS.index(c) * w for c, w in zip(body17, USCC_WEIGHTS)) % 31
    return USCC_CHARS[0 if r == 31 else r]


def uscc(rng: random.Random, region: Optional[str] = None) -> str:
    region = region or rng.choice(REGIONS)
    org8 = "".join(rng.choice("0123456789ABCDEFGHJKLMNPQRTUWXY") for _ in range(8))
    org = org8 + _org_check(org8)
    if org[-1] not in USCC_CHARS:          # 'X' 不在统一代码字符集中：重抽
        return uscc(rng, region)
    body = "91" + region + org
    return body + uscc_check_digit(body)


def uscc_ok(s: str) -> bool:
    if not s or len(s) != 18 or any(c not in USCC_CHARS for c in s):
        return False
    return uscc_check_digit(s[:17]) == s[17]


# ---------------------------------------------------------------- 电话

MOBILE_PREFIXES = ("130", "131", "132", "133", "135", "136", "137", "138", "139", "150", "151", "152", "153",
                   "155", "156", "157", "158", "159", "166", "173", "177", "178", "180", "181", "182", "183",
                   "185", "186", "187", "188", "189", "191", "198", "199")


def mobile(rng: random.Random) -> str:
    return rng.choice(MOBILE_PREFIXES) + "".join(str(rng.randrange(10)) for _ in range(8))


def landline(rng: random.Random, area: str = "0571") -> str:
    n = 8
    return "%s-%d%s" % (area, rng.randrange(2, 9), "".join(str(rng.randrange(10)) for _ in range(n - 1)))


def mobile_ok(s: str) -> bool:
    s = re.sub(r"^(\+86|0086)[- ]?", "", (s or "").replace(" ", "").replace("-", ""))
    return bool(re.fullmatch(r"1[3-9]\d{9}", s)) and s[:3] in MOBILE_PREFIXES + ("134", "145", "147",
                                                                                  "170", "171", "175", "176",
                                                                                  "184", "195", "196", "197")


def phone_ok(s: str) -> bool:
    """手机号或固定电话（区号-号码[-分机]），也接受 400 / 95xxx 服务号码。"""
    if mobile_ok(s):
        return True
    t = (s or "").strip()
    return bool(re.fullmatch(r"(\+86[- ]?)?0\d{2,3}-?\d{7,8}(-\d{1,6})?", t) or
                re.fullmatch(r"400-?\d{3}-?\d{4}|95\d{3,4}", t))


# ---------------------------------------------------------------- MAC

def mac_address(rng: random.Random, style: str = "colon") -> str:
    b = [rng.randrange(256) for _ in range(6)]
    b[0] = (b[0] | 0x02) & 0xFE            # 本地管理、单播
    h = "".join("%02x" % x for x in b)
    if style == "cisco":
        return "%s.%s.%s" % (h[0:4], h[4:8], h[8:12])
    sep = "-" if style == "dash" else ":"
    out = sep.join(h[i:i + 2] for i in range(0, 12, 2))
    return out.upper() if style == "dash" else out


def mac_ok(s: str) -> bool:
    return bool(re.fullmatch(r"[0-9A-Fa-f]{2}([:-])(?:[0-9A-Fa-f]{2}\1){4}[0-9A-Fa-f]{2}", s or "") or
                re.fullmatch(r"[0-9A-Fa-f]{4}\.[0-9A-Fa-f]{4}\.[0-9A-Fa-f]{4}", s or ""))


# ---------------------------------------------------------------- 地址与域名

def _nets(key):
    return [ipaddress.ip_network(x) for x in CONV.get(key, [])]


def ip_allowed(s: str) -> bool:
    """IP 是否在允许范围：内网、文档段（公网只能用文档段）、回环等特殊段。"""
    try:
        a = ipaddress.ip_address((s or "").strip("[]"))
    except ValueError:
        return False
    if a.version == 4:
        nets = _nets("documentation_ipv4") + _nets("allowed_private_ipv4") + _nets("allowed_special_ipv4")
    else:
        nets = _nets("documentation_ipv6") + _nets("allowed_special_ipv6")
    return any(a in n for n in nets)


def cidr_allowed(s: str) -> bool:
    try:
        n = ipaddress.ip_network(s, strict=False)
    except ValueError:
        return False
    if n.prefixlen == 0:
        return True                          # 0.0.0.0/0（默认路由）
    pool = (_nets("documentation_ipv4") + _nets("allowed_private_ipv4") + _nets("allowed_special_ipv4")
            if n.version == 4 else _nets("documentation_ipv6") + _nets("allowed_special_ipv6"))
    return any(n.subnet_of(p) for p in pool if p.version == n.version)


def domain_allowed(d: str) -> bool:
    d = (d or "").strip().rstrip(".").lower()
    if d.startswith("*."):
        d = d[2:]
    if not d or not re.fullmatch(r"[a-z0-9_.-]+", d):
        return False
    for suf in CONV["reserved_domain_suffixes"]:
        if d == suf or d.endswith("." + suf):
            return True
    return d == "localhost"


def email_allowed(e: str) -> bool:
    m = re.fullmatch(r"[^@\s]+@([^@\s]+)", (e or "").strip())
    return bool(m) and domain_allowed(m.group(1))


def host_allowed(h: str) -> bool:
    """URL / UNC 中的主机部分：保留域名、允许的 IP，或不含点的单标签内网主机名。"""
    h = (h or "").strip()
    m = re.fullmatch(r"\[([^\]]+)\](?::\d+)?", h)          # [host]:port（known_hosts、IPv6 URL）
    if m:
        h = m.group(1)
    elif h.count(":") == 1:                                  # host:port
        h = h.split(":", 1)[0]
    if ip_allowed(h):
        return True
    if domain_allowed(h):
        return True
    return bool(re.fullmatch(r"[A-Za-z0-9_-]+", h))


def url_allowed(u: str) -> bool:
    u = (u or "").strip()
    if u.startswith("\\\\"):
        host = u[2:].split("\\", 1)[0]
        return host_allowed(host)
    try:
        sp = urlsplit(u)
    except ValueError:
        return False
    if sp.scheme in ("file",) and sp.netloc in ("",):
        rest = u.split("://", 1)[-1].lstrip("/\\")
        return host_allowed(rest.split("/", 1)[0].split("\\", 1)[0])
    if sp.scheme in ("mailto",):
        return email_allowed(sp.path)
    if not sp.hostname:
        return True                           # 相对路径
    return host_allowed(sp.hostname)


# ---------------------------------------------------------------- 口令与密钥

WEAK_PASSWORDS = ("123456", "12345678", "admin", "admin123", "Admin@123", "admin@123", "password", "P@ssw0rd",
                  "Passw0rd!", "root", "root123", "123qwe", "qwe123", "1qaz2wsx", "1qaz@WSX", "Aa123456",
                  "abc123", "000000", "888888", "111111", "test123", "Huawei@123", "huawei123", "cisco", "public",
                  "private", "changeme", "oracle", "sa123", "Welcome1", "Welcome@123", "Sys@1234")
DEFAULT_PASSWORDS = ("admin", "admin123", "Admin@123", "root", "cisco", "public", "private", "Huawei@123",
                     "changeme", "oracle", "manager", "tomcat", "nacos", "minioadmin", "123456")


def weak_password(rng: random.Random) -> str:
    return rng.choice(WEAK_PASSWORDS)


def looks_weak(pw: str) -> bool:
    if pw in WEAK_PASSWORDS or pw in DEFAULT_PASSWORDS or pw.lower() in {p.lower() for p in WEAK_PASSWORDS}:
        return True
    if len(pw) < 8:
        return True
    if re.fullmatch(r"[A-Za-z]+@?\d{2,8}[!@#]?", pw) and len(pw) <= 12:
        return True                           # 单位简称 + 年份 / 123 一类模式口令
    return bool(re.fullmatch(r"(.)\1+|\d+|[a-z]+", pw))


def strong_password(rng: random.Random, length: int = 14) -> str:
    pools = (string.ascii_uppercase, string.ascii_lowercase, string.digits, "#@%&*!_-")
    chars = [rng.choice(p) for p in pools]
    allc = "".join(pools)
    chars += [rng.choice(allc) for _ in range(length - len(chars))]
    rng.shuffle(chars)
    return "".join(chars)


def aws_example_keys() -> Tuple[str, str]:
    return AWS_EXAMPLE_ACCESS_KEY, AWS_EXAMPLE_SECRET_KEY


def _alnum(rng, n, alphabet=string.ascii_letters + string.digits):
    return "".join(rng.choice(alphabet) for _ in range(n))


def aliyun_keys(rng: random.Random) -> Tuple[str, str]:
    return "LTAI5t" + _alnum(rng, 18), _alnum(rng, 30)


def tencent_keys(rng: random.Random) -> Tuple[str, str]:
    return "AKID" + _alnum(rng, 32), _alnum(rng, 32)


def huawei_keys(rng: random.Random) -> Tuple[str, str]:
    return _alnum(rng, 20, string.ascii_uppercase + string.digits), _alnum(rng, 40)


def access_key_ok(v: str) -> Tuple[bool, str]:
    """AWS 形式的密钥必须是官方示例值；其他值不做限制。返回 (是否合规, 原因)。"""
    v = (v or "").strip()
    if re.fullmatch(r"(AKIA|ASIA)[A-Z0-9]{16}", v) and v != AWS_EXAMPLE_ACCESS_KEY:
        return False, "AWS Access Key 只能用官方示例值 %s" % AWS_EXAMPLE_ACCESS_KEY
    if re.fullmatch(r"[A-Za-z0-9/+]{40}", v) and "EXAMPLE" in v and v != AWS_EXAMPLE_SECRET_KEY:
        return False, "AWS Secret Key 只能用官方示例值"
    return True, ""


# ---------------------------------------------------------------- 姓名与 IP

SURNAMES = "王李张刘陈杨黄赵吴周徐孙马朱胡郭何高林罗郑梁谢宋唐许韩冯邓曹彭曾肖田董袁潘于蒋蔡余杜叶程苏魏吕丁任沈姚卢姜崔钟谭陆汪范金石廖贾夏韦付方白邹孟熊秦邱江尹薛闫段雷侯龙史陶黎贺顾毛郝龚邵万钱严覃武戴莫孔向汤"
GIVEN = "伟芳娜敏静丽强磊军洋勇艳杰娟涛明超秀霞平刚桂英华建文辉玲婷雪鹏宇浩晨欣怡然子轩思琪梓涵俊峰立新海燕志国晓东红梅春兰"
# 按性别取名的字池（person_name 的 sex 参数）：名的最后一个字取偏男或偏女的常用字，两字名的第一个字可再取中性字。
GIVEN_MALE = "伟强磊军洋勇杰涛明超刚建辉鹏宇浩轩俊峰志国东海立斌波亮成龙"
GIVEN_FEMALE = "芳娜敏静丽艳娟秀霞桂英玲婷雪怡琪燕红梅兰欣春萍琴洁雯瑶莉"
GIVEN_NEUTRAL = "平华文晨子思梓新晓"
_SEX_POOLS = {"男": GIVEN_MALE, "m": GIVEN_MALE, "male": GIVEN_MALE,
              "女": GIVEN_FEMALE, "f": GIVEN_FEMALE, "female": GIVEN_FEMALE}


def person_name(rng: random.Random, sex=None) -> str:
    """虚构中文姓名：姓取 SURNAMES，名 1–2 个字。

    sex  None（默认）：名从 GIVEN 里取，男女用字混放；输出与随机序列都与加参数之前逐字相同。
         "男" / "M" / "male" 或 "女" / "F" / "female"：名的最后一个字取 GIVEN_MALE / GIVEN_FEMALE，
         两字名的第一个字取同一性别的字或 GIVEN_NEUTRAL。名单里有性别列或身份证号时，先定性别再取名
         （身份证用 id_card(rng, birth=…, male=…)），姓名才与性别相称。
    """
    n = rng.choice((1, 2, 2))
    if sex is None:
        return rng.choice(SURNAMES) + "".join(rng.choice(GIVEN) for _ in range(n))
    pool = _SEX_POOLS.get(str(sex).strip().lower())
    if pool is None:
        raise ValueError("person_name 的 sex 只接受 男 / 女 / M / F / male / female，收到 %r" % (sex,))
    surname = rng.choice(SURNAMES)
    head = "".join(rng.choice(pool + GIVEN_NEUTRAL) for _ in range(n - 1))
    return surname + head + rng.choice(pool)


def ip_in(rng: random.Random, cidr: str) -> str:
    net = ipaddress.ip_network(cidr, strict=False)
    if net.num_addresses <= 2:
        return str(net.network_address)
    return str(net.network_address + rng.randrange(1, net.num_addresses - 1))


def doc_ip(rng: random.Random) -> str:
    return ip_in(rng, rng.choice(CONV["documentation_ipv4"]))


# ===========================================================================
# 新实体类型的取值生成（docs/specs/ontology.md 2.2 的 40 个新类型，来源分级见 2.5；D28：默认按真实格式取值）
# ===========================================================================
#
# 约定：
# - 生成函数返回 Val（str 的子类）：文本原样就是 planted 的 value；规范值与文本不同时放在 .normalized，
#   生成函数声称的 fictional_grade 放在 .grade。登记写法：planted(类型, v, where, **v.kw())，
#   validate 重新计算级别，声明与计算不一致是错误，所以这里的 .grade 是对 validate 检查器的独立核对。
# - 所有随机性来自调用方传入的 random.Random，结果确定；名称一律虚构；可访问目标只用保留范围：主机只用保留域名、
#   文档地址段与私网段，平台主机用 <平台标签>.example，自定义 scheme 用虚构单位拼音加 app。
# - 号码类与标识类（含 gh_、__UNI__、商户号、QQ 互联 AppID）默认按真实格式与真实号段取值（级别 C，可能与真实值重合，这是允许的）；
#   原来的测试标记形态用 marked=True 或 *_b / *_2099 函数取得，登记在 MARKED_SAMPLERS。
# - 值的"形状"以 validate.ENTITY_CHECKS 为准（只核对格式有效性），各函数注释写明格式与可选的标记形态。

import base64 as _b64
import hashlib as _hashlib
import uuid as _uuid
from typing import Callable, Dict, List


class Val(str):
    """生成函数的返回值：本身是 planted 的 value（文本原样），另带规范值与来源级别。

    normalized  期望规范值；与文本相同时为 None（不必写进 manifest）
    grade       声称的 fictional_grade（A / B / C / N）
    """

    normalized: Optional[str]
    grade: str

    def __new__(cls, text, normalized: Optional[str] = None, grade: str = ""):
        v = super().__new__(cls, text)
        v.normalized = None if normalized is None or normalized == str(text) else normalized
        v.grade = grade
        return v

    def kw(self) -> dict:
        """planted() 的可选关键字：normalized 与 fictional_grade（只含有值的项）。"""
        d: dict = {}
        if self.normalized:
            d["normalized"] = self.normalized
        if self.grade:
            d["fictional_grade"] = self.grade
        return d


def _hexs(rng: random.Random, n: int) -> str:
    return "".join(rng.choice("0123456789abcdef") for _ in range(n))


hexstr = _hexs            # 公开别名：n 位随机小写十六进制


def _digs(rng: random.Random, n: int, lead_nonzero: bool = False) -> str:
    s = "".join(str(rng.randrange(10)) for _ in range(n))
    if lead_nonzero and s[0] == "0":
        s = str(rng.randrange(1, 10)) + s[1:]
    return s


def _lower_alnum(rng: random.Random, n: int) -> str:
    return "".join(rng.choice("0123456789abcdefghijklmnopqrstuvwxyz") for _ in range(n))


def _upper_alnum(rng: random.Random, n: int) -> str:
    return "".join(rng.choice("0123456789ABCDEFGHJKLMNPQRSTUVWXYZ") for _ in range(n))


def _uuid4(rng: random.Random, prefix: str = "", upper: bool = False) -> str:
    """v4 UUID；prefix（≤ 8 位十六进制）嵌进最前面，版本位与变体位保持有效。"""
    s = str(_uuid.UUID(int=rng.getrandbits(128), version=4))
    if prefix:
        s = prefix + s[len(prefix):]
    return s.upper() if upper else s


uuid_v4 = _uuid4          # 公开别名：随机 v4 UUID 字符串


def unit_info(industry: str = "finance-bank") -> dict:
    """虚构单位的各种写法：pinyin（英文名首词小写）、abbr（英文名实词首字母，包名次段与问题编号前缀）、
    short（简称）、prefix2（简称前两字，品牌词的前缀）、domain、full。"""
    from .conventions import unit_abbreviations
    o = CONV["industries"][industry]
    abbr = sorted(unit_abbreviations({"industries": {industry: o}}))
    return {"pinyin": o["english_name"].split()[0].lower(), "abbr": abbr[0] if abbr else o["domain"][:3],
            "short": o["short_name"], "prefix2": o["short_name"][:2], "domain": o["domain"], "full": o["full_name"]}


# ---------------------------------------------------------------- M1：端口服务与网站目录

# 端口 → (nmap 服务名, 产品, 版本)；产品为空表示只给服务名（nmap -sV 没有识别出产品时的样子）
SERVICE_CATALOG: Dict[int, tuple] = {
    21: ("ftp", "vsftpd", "3.0.3"), 22: ("ssh", "OpenSSH", "8.9p1"), 25: ("smtp", "Postfix smtpd", ""),
    80: ("http", "nginx", "1.18.0"), 443: ("ssl/http", "nginx", "1.18.0"), 445: ("microsoft-ds", "", ""),
    1521: ("oracle-tns", "Oracle TNS listener", ""), 3306: ("mysql", "MySQL", "5.7.42"), 3389: ("ms-wbt-server", "", ""),
    5432: ("postgresql", "PostgreSQL DB", "13.14"), 6379: ("redis", "Redis key-value store", "6.2.13"),
    8080: ("http-proxy", "Apache Tomcat", "8.5.31"), 8443: ("ssl/https-alt", "nginx", "1.18.0"),
    9200: ("http", "Elasticsearch REST API", "7.17.9"), 27017: ("mongodb", "MongoDB", "4.4.18"),
}


def service(host: str, port: int, proto: str = "tcp") -> Val:
    """端口服务：规范值 `<host>:<port>/<proto>`（主机须是保留域名、文档地址或私网地址）。A 级。"""
    h = "[%s]" % host if ":" in host and not host.startswith("[") else host
    text = "%s:%d/%s" % (h, int(port), proto)
    return Val(text, text, "A")


def site_key(host: str, port: Optional[int] = None) -> str:
    """站点键：host_key，端口不是 80 或 443 时加 :端口（ontology.md 2.6）。"""
    h = host.lower().rstrip(".")
    return h if port in (None, 80, 443) else "%s:%d" % (h, int(port))


def normalize_path(p: str) -> str:
    """normalize_path() 的简化版：去查询串、片段与 ;jsessionid 一类矩阵参数，合并重复 /，解析 . 与 ..，去末尾 /（根除外）。"""
    p = p.split("#", 1)[0].split("?", 1)[0]
    p = re.sub(r";[^/]*", "", p)
    out: List[str] = []
    for seg in p.split("/"):
        if seg in ("", "."):
            continue
        if seg == "..":
            if out:
                out.pop()
            continue
        out.append(seg)
    return "/" + "/".join(out)


def web_path(site: str, path: str, port: Optional[int] = None) -> Val:
    """网站目录：文本是路径（也可带查询串），规范值 `<site_key>#<path>`。A 级。"""
    return Val(path, "%s#%s" % (site_key(site, port), normalize_path(path)), "A")


# 通用框架与中间件路径（公开知识，可直接使用）
GENERIC_WEB_PATHS = ("/actuator/env", "/actuator/heapdump", "/druid/index.html", "/swagger-ui.html", "/v2/api-docs",
                     "/manager/html", "/admin/login.jsp", "/phpmyadmin/", "/.git/config", "/WEB-INF/web.xml",
                     "/nacos/", "/jenkins/script", "/solr/admin/", "/console/login/LoginForm.jsp",
                     "/ueditor/index.html", "/backup.zip", "/web.config.bak")
_BIZ_SEGS = (("core", "acct", "query"), ("card", "limit", "adjust"), ("loan", "apply", "submit"),
             ("pay", "order", "create"), ("risk", "rule", "list"), ("cust", "info", "detail"),
             ("report", "export", "download"), ("teller", "txn", "reverse"))


def biz_path(rng: random.Random, abbr: str = "lcb") -> str:
    """业务接口路径，模块名带虚构单位缩写前缀：/lcb-core/api/v1/acct/query。"""
    mod, res, act = rng.choice(_BIZ_SEGS)
    return "/%s-%s/api/v%d/%s/%s" % (abbr, mod, rng.choice((1, 2)), res, act)


# ---------------------------------------------------------------- M1：APP、小程序、公众号与应用标识

_APP_WORDS = ("掌银", "掌上服务", "管家", "惠生活", "财富", "e 站", "会员", "出行")
_MINI_WORDS = ("信用卡中心", "服务大厅", "预约挂号", "会员中心", "积分商城", "缴费", "网点预约")
_OA_WORDS = ("信用卡", "财富", "惠生活", "客户服务", "金融课堂", "招聘")
_PLATFORM_SUFFIX = {"wechat": "（微信小程序）", "alipay": "（支付宝小程序）", "douyin": "（抖音小程序）",
                    "wecom": "（企业微信自建应用）"}


def mobile_app_name(rng: random.Random, industry: str = "finance-bank", suffix: str = "") -> Val:
    """APP 名称：虚构单位简称前两字加业务词（澜川掌银），N 级。suffix 如 " App 5.8.2"。"""
    return Val(unit_info(industry)["prefix2"] + rng.choice(_APP_WORDS) + suffix, None, "N")


def mini_program_name(rng: random.Random, industry: str = "finance-bank", platform: Optional[str] = None) -> Val:
    """小程序名称：简称加业务词；platform 给出时带平台后缀（（微信小程序））。N 级。"""
    return Val(unit_info(industry)["short"] + rng.choice(_MINI_WORDS) + _PLATFORM_SUFFIX.get(platform or "", ""),
               None, "N")


def official_account_name(rng: random.Random, industry: str = "finance-bank", quote: bool = False,
                          kind: str = "") -> Val:
    """公众号名称：简称加业务词；quote=True 写成「…」，kind 如 "服务号"、"订阅号" 作前缀说明。N 级。"""
    name = unit_info(industry)["short"] + rng.choice(_OA_WORDS)
    return Val(("%s「%s」" % (kind, name)) if quote else name, None, "N")


def app_package(rng: random.Random, industry: str = "finance-bank", app: Optional[str] = None,
                platform: str = "android", marked: bool = False) -> Val:
    """Android 包名 / iOS Bundle ID：反向域名 com.<单位拼音>.<应用>（真实格式，组织段是虚构单位，C 级）。
    marked=True 取标记形态 example.<单位拼音>.<应用>（首段 example 是保留的顶级域，B 级）。"""
    app = app or rng.choice(("mbank", "wallet", "card", "pay", "teller", "ops"))
    pinyin = unit_info(industry)["pinyin"]
    pkg = ("example.%s.%s" if marked else "com.%s.%s") % (pinyin, app)
    return Val(pkg, "%s:%s" % (platform, pkg), "B" if marked else "C")


def wechat_appid(rng: random.Random, marked: bool = False) -> Val:
    """微信系 AppID：wx + 16 位小写十六进制（真实格式，C 级）。marked=True 取 wx7e57 + 12 位（同为 C 级）。"""
    s = ("wx7e57" + _hexs(rng, 12)) if marked else "wx" + _hexs(rng, 16)
    return Val(s, "wechat:" + s, "C")


def wecom_corpid(rng: random.Random, marked: bool = False) -> Val:
    s = ("ww7e57" + _hexs(rng, 12)) if marked else "ww" + _hexs(rng, 16)
    return Val(s, "wecom:" + s, "C")


def feishu_app_id(rng: random.Random, marked: bool = False) -> Val:
    s = ("cli_a7e57" + _lower_alnum(rng, 11)) if marked else "cli_a" + _hexs(rng, 15)
    return Val(s, "feishu:" + s, "C")


def apple_team_id(rng: random.Random, marked: bool = False) -> Val:
    """Apple Team ID：10 位大写字母数字（C 级）；marked=True 取 7E57 + 6 位。"""
    s = ("7E57" + _upper_alnum(rng, 6)) if marked else _upper_alnum(rng, 10)
    return Val(s, "apple_team:" + s, "C")


def alipay_appid(rng: random.Random, marked: bool = False) -> Val:
    """支付宝 AppID：16 位数字，2014–2021 年份开头（真实格式，C 级）。marked=True 取 2099 开头（2099 结构上不可能，B 级）。"""
    s = ("2099" if marked else "20%d" % rng.randrange(14, 22)) + _digs(rng, 12)
    return Val(s, "alipay:" + s, "B" if marked else "C")


def biz_id(rng: random.Random, marked: bool = False) -> Val:
    """公众号 __biz：10 位数字的 base64（真实 __biz 解码为纯数字，C 级）。文本写成 __biz=<值>。
    marked=True 取解码为 7e57… 非数字串的形态（B 级）。"""
    raw = ("7e57" + _hexs(rng, 8)) if marked else str(rng.randrange(2000000000, 4000000000))
    s = "__biz=" + _b64.b64encode(raw.encode()).decode()
    return Val(s, "wechat:" + s, "B" if marked else "C")


def gh_original_id(rng: random.Random) -> Val:
    """公众号 / 小程序原始 ID：gh_ + 12 位小写十六进制（真实格式，C 级）。"""
    s = "gh_" + _hexs(rng, 12)
    return Val(s, "wechat:" + s, "C")


def dcloud_appid(rng: random.Random) -> Val:
    """DCloud（uni-app）应用标识：__UNI__ + 7 位大写十六进制（真实格式，C 级）。"""
    s = "__UNI__" + _hexs(rng, 7).upper()
    return Val(s, "dcloud:" + s, "C")


def wxpay_mch(rng: random.Random) -> Val:
    """微信支付商户号 / 服务商号：10 位数字（真实格式，C 级）。"""
    s = str(rng.randrange(1, 10)) + _digs(rng, 9)
    return Val(s, "wxpay_mch:" + s, "C")


def alipay_pid(rng: random.Random) -> Val:
    """支付宝合作伙伴 PID：2088 + 12 位数字（真实格式，C 级）。"""
    s = "2088" + _digs(rng, 12)
    return Val(s, "alipay_pid:" + s, "C")


def unionpay_mch(rng: random.Random) -> Val:
    """银联商户号：15 位数字（真实格式，C 级）。"""
    s = "898" + _digs(rng, 12)
    return Val(s, "unionpay_mch:" + s, "C")


def qq_connect_appid(rng: random.Random) -> Val:
    """QQ 互联 AppID：10 开头的 9 位数字（真实格式，C 级）。"""
    s = "10" + _digs(rng, 7)
    return Val(s, "qq:" + s, "C")


_SDK_KEYLEN = {"umeng": 24, "jpush": 24, "getui": 20, "amap": 32, "baidumap": 32}


def sdk_key(rng: random.Random, vendor: str = "umeng", marked: bool = False) -> Val:
    """第三方 SDK 的应用标识（友盟、极光、个推、高德、百度地图）：定长随机十六进制（C 级）；marked=True 嵌入 7e57 前缀。"""
    s = ("7e57" if marked else "") + _hexs(rng, _SDK_KEYLEN[vendor] - (4 if marked else 0))
    return Val(s, "%s:%s" % (vendor, s), "C")


def app_secret(rng: random.Random) -> str:
    """开放平台 AppSecret / Token：32 位随机小写十六进制（credential_kind=app_secret）。"""
    return _hexs(rng, 32)


def encoding_aes_key(rng: random.Random) -> str:
    """微信消息加解密密钥 EncodingAESKey：43 位字母数字（credential_kind=encoding_aes_key）。"""
    return "".join(rng.choice(string.ascii_letters + string.digits) for _ in range(43))


# ---------------------------------------------------------------- M1：备案与许可编号

def icp_number(rng: random.Random, province: Optional[str] = None, suffix: Optional[int] = 1, kind: str = "备",
               marked: bool = False) -> Val:
    """ICP 备案号：<省份简称>ICP备 + 10 位数字（4 位年份 + 6 位序号，真实格式，C 级），suffix 为 "-1" 一类的网站序号。
    kind="证" 取经营性 ICP 许可证（ICP证 + 6 位）。marked=True 取 2099 年份（备案始于 2005 年，2099 结构上不可能，B 级）。"""
    prov = province or rng.choice(PROVINCE_ABBR)
    if kind == "证":
        text = "%sICP证%s号" % (prov, _digs(rng, 6, True))
        return Val(text, "icp:" + text, "C")
    year = "2099" if marked else str(rng.randrange(2012, 2026))
    text = "%sICP%s%s%s号%s" % (prov, kind, year, _digs(rng, 6), "-%d" % suffix if suffix else "")
    return Val(text, "icp:" + text, "B" if marked else "C")


def psb_number(rng: random.Random, province: Optional[str] = None, marked: bool = False) -> Val:
    """公安联网备案号：<省份简称>公网安备 + 6 位真实区划码（省份与区划一致）+ 8 位数字 + 号（C 级）。
    marked=True 取区划码 000000（GB/T 2260 无此码，B 级）。"""
    prov = province or rng.choice(PROVINCE_ABBR)
    region = "000000" if marked else rng.choice(PROVINCE_REGIONS[prov])
    text = "%s公网安备%s%s号" % (prov, region, _digs(rng, 8))
    return Val(text, "psb:" + text, "B" if marked else "C")


def telecom_license(rng: random.Random, cls: str = "B2", marked: bool = False) -> Val:
    """电信业务经营许可证编号：<类别>-<4 位年份><4 位序号>（真实格式，C 级）。marked=True 取 000 开头的 8 位序号（B 级）。"""
    if marked:
        text = "%s-000%s" % (cls, _digs(rng, 5))
    else:
        text = "%s-%d%04d" % (cls, rng.randrange(2009, 2026), rng.randrange(1, 10000))
    return Val(text, "telecom_license:" + text, "B" if marked else "C")


def softcopyright_number(rng: random.Random, marked: bool = False) -> Val:
    """软件著作权登记号：<4 位年份>SR + 7 位数字（真实格式，C 级）。marked=True 取 2099 年份（B 级）。"""
    text = "%sSR%s" % ("2099" if marked else str(rng.randrange(2018, 2026)), _digs(rng, 7))
    return Val(text, "softcopyright:" + text, "B" if marked else "C")


def mlps_number(rng: random.Random, marked: bool = False) -> Val:
    """网络安全等级保护备案证明编号：11 位（6 位真实区划码 + 5 位）+ - + 5 位（2 位年份 + 3 位序号），C 级。
    marked=True 取 0000 开头的 11 位（B 级）。"""
    if marked:
        text = "0000%s-%s" % (_digs(rng, 7), _digs(rng, 5))
    else:
        region = rng.choice(PROVINCE_REGIONS[rng.choice(PROVINCE_ABBR)])
        text = "%s%s-%02d%s" % (region, _digs(rng, 5), rng.randrange(15, 26), _digs(rng, 3))
    return Val(text, "mlps:" + text, "B" if marked else "C")


# ---------------------------------------------------------------- M1：公钥与社交账号

def ssh_fingerprint(key, hash: str = "sha256") -> Val:
    """OpenSSH 指纹 SHA256:<base64 无填充>（key 为 pubkey 的密钥对象或私钥 Artifact）。A 级。"""
    from .sshkeys import ssh_fingerprint as _fp
    return Val(_fp(key, hash), None, "A")


def ssh_public_line(key, comment: Optional[str] = None) -> Val:
    """authorized_keys / .pub 的一行（不含选项）：<type> <base64> [comment]；规范值是 SHA256 指纹。A 级。
    comment 的主机部分只能是保留域名或内网单标签主机名（wy.ops@lc-ops-01、test@lanchuan-bank.example）。"""
    from .sshkeys import _as_key, _pub_line, ssh_fingerprint as _fp
    k = _as_key(key)
    return Val(_pub_line(k, comment), _fp(k), "A")


def qq_number(rng: random.Random, marked: bool = False) -> Val:
    """QQ 号：9–10 位数字、不超过 4294967295（QQ 号是 32 位无符号整数，真实格式，C 级）。
    marked=True 取 11 位且大于 4294967295 的数字（历史上不会分配，B 级）。"""
    n = _digs(rng, 11, lead_nonzero=True) if marked else str(rng.randrange(100000000, 4294967296))
    return Val(n, "qq:" + n, "B" if marked else "C")


def wechat_id(rng: random.Random, marked: bool = False) -> Val:
    """微信号：wxid_ + 13 位小写字母数字（真实格式，C 级）；marked=True 取 wxid_7e57 + 6 位。"""
    s = ("wxid_7e57" + _lower_alnum(rng, 6)) if marked else "wxid_" + _lower_alnum(rng, 13)
    return Val(s, "wechat:" + s, "C")


_HANDLE_WORDS = ("card", "ops", "service", "wealth", "life", "hr", "news")


def social_handle(rng: random.Random, platform: str = "weibo", industry: str = "finance-bank") -> Val:
    """微博 / 抖音 / 小红书 / B 站句柄：虚构单位拼音_业务词NN（N 级，须带单位标记）。"""
    h = "%s_%s%02d" % (unit_info(industry)["pinyin"], rng.choice(_HANDLE_WORDS), rng.randrange(1, 99))
    return Val(h, "%s:%s" % (platform, h), "N")


# ---------------------------------------------------------------- M2：网络区域、群聊

NETWORK_ZONES = ("互联网接入区", "DMZ 区", "核心生产区", "办公网络区", "运维管理区", "安全管理区", "数据库区",
                 "测试开发区", "外联专线区", "生产控制大区 I")


def network_zone(rng: random.Random, name: Optional[str] = None) -> Val:
    """网络区域 / 安全域：区域名是通用概念，可直接使用（A 级）。"""
    return Val(name or rng.choice(NETWORK_ZONES), None, "A")


def qq_group(rng: random.Random, marked: bool = False) -> Val:
    """QQ 群号：9–10 位数字（真实格式，C 级）。marked=True 取 12 位（现有群号最多 10 位，12 位结构上未分配，B 级）。"""
    n = _digs(rng, 12 if marked else rng.choice((9, 10)), lead_nonzero=True)
    return Val(n, "qq:" + n, "B" if marked else "C")


def wechat_room(rng: random.Random, marked: bool = False) -> Val:
    """微信群房间号：10–11 位数字 + @chatroom（真实格式，C 级）；marked=True 取 000 开头的 11 位（B 级，待核对）。"""
    s = ("000%s" % _digs(rng, 8) if marked else _digs(rng, rng.choice((10, 11)), lead_nonzero=True)) + "@chatroom"
    return Val(s, "wechat:" + s, "B" if marked else "C")


def feishu_chat(rng: random.Random) -> Val:
    s = "oc_" + _hexs(rng, 32)
    return Val(s, "feishu:" + s, "A")


def dingtalk_chat(rng: random.Random, marked: bool = False) -> Val:
    """钉钉 chatid：cid + 22 位 base64 字符 + ==（真实格式，C 级）；marked=True 取 cid7e57 + 18 位。"""
    pool = string.ascii_letters + string.digits
    body = ("7e57" + "".join(rng.choice(pool) for _ in range(18))) if marked else \
        "".join(rng.choice(pool + "+/") for _ in range(22))
    s = "cid" + body + "=="
    return Val(s, "dingtalk:" + s, "C")


_GROUP_WORDS = ("运维值班群", "应急响应群", "发布通知群", "安全巡检群", "项目交付群")


def chat_group_name(rng: random.Random, industry: str = "finance-bank") -> Val:
    """群名：虚构单位简称前两字加业务词（N 级）。"""
    return Val(unit_info(industry)["prefix2"] + rng.choice(_GROUP_WORDS), None, "N")


# ---------------------------------------------------------------- M2：设备与终端标识

def device_serial(rng: random.Random, industry: str = "finance-bank", marked: bool = False) -> Val:
    """设备序列号：真实服务器与终端的序列号形态（<前缀 CN / SG / 2102 / NC> + 8 位大写字母数字，C 级）。
    marked=True 取虚构品牌前缀 + 固定段 TEST + 年月 + 4 位随机（B 级）。"""
    if marked:
        s = "%sTEST%02d%02d%s" % (unit_info(industry)["abbr"].upper(), rng.randrange(20, 27), rng.randrange(1, 13),
                                  _upper_alnum(rng, 4))
    else:
        while True:
            s = rng.choice(("CN", "SG", "2102", "NC")) + _upper_alnum(rng, 8)
            if "TEST" not in s:
                break
    return Val(s, "serial:" + s, "B" if marked else "C")


def asset_tag(rng: random.Random, industry: str = "finance-bank", year: int = 2025) -> Val:
    """资产编号：<单位缩写>-ZC-<年份>-<序号>（N 级）。"""
    s = "%s-ZC-%d-%05d" % (unit_info(industry)["abbr"].upper(), year, rng.randrange(1, 99999))
    return Val(s, "asset_tag:" + s, "N")


def terminal_id(rng: random.Random, industry: str = "finance-bank", kind: str = "ATM") -> Val:
    """ATM / POS 终端号：<类型>-<单位缩写>-<6 位序号>（N 级）。"""
    s = "%s-%s-%06d" % (kind, unit_info(industry)["abbr"].upper(), rng.randrange(1, 999999))
    return Val(s, "terminal_id:" + s, "N")


def smbios_uuid(rng: random.Random) -> Val:
    s = _uuid4(rng, upper=True)
    return Val(s, "smbios_uuid:" + s, "A")


def gb28181_id(rng: random.Random, marked: bool = False) -> Val:
    """GB 28181 设备编码：20 位 = 6 位真实区划码 + 基层 00 + 行业 00 + 类型 132（网络摄像机）+ 网络标识 + 6 位序号（C 级）。
    marked=True 取区划段 000000 起的未分配形态（B 级，待核对）。"""
    if marked:
        s = "0000000000132" + _digs(rng, 7)
    else:
        s = "%s0000132%d%s" % (rng.choice(PROVINCE_REGIONS[rng.choice(PROVINCE_ABBR)]), rng.randrange(0, 10), _digs(rng, 6))
    return Val(s, "gb28181_id:" + s, "B" if marked else "C")


_REMOTE_LEN = {"sunlogin": 9, "todesk": 9, "teamviewer": 10, "anydesk": 9, "rustdesk": 9}


def remote_access_id(rng: random.Random, tool: str = "sunlogin", spaced: bool = False, marked: bool = False) -> Val:
    """远程控制设备标识：定长数字串（真实格式，C 级；首位非 0）。marked=True 取 000 开头的数字串（B 级）。
    spaced=True 时文本按三位一组写（123 456 789），规范值去空格。"""
    n = ("000" + _digs(rng, _REMOTE_LEN[tool] - 3)) if marked else _digs(rng, _REMOTE_LEN[tool], lead_nonzero=True)
    text = " ".join(n[i:i + 3] for i in range(0, len(n), 3)) if spaced else n
    return Val(text, "%s:%s" % (tool, n), "B" if marked else "C")


_IMEI_RBI = ("01", "35", "35", "45", "49", "52", "86", "86", "99")        # GSMA 汇报机构标识：真实 TAC 的前两位
_IMSI_MNC = ("00", "01", "02", "06", "07", "09", "11")                    # MCC 460（中国）下的 MNC


def imei(rng: random.Random, marked: bool = False) -> Val:
    """IMEI：8 位 TAC（前两位是真实的汇报机构标识）+ 6 位序号 + Luhn 校验位（真实格式，C 级）。
    marked=True 取 TAC 00 开头（GSMA 为测试设备预留，B 级）。"""
    body = ("00" if marked else rng.choice(_IMEI_RBI)) + _digs(rng, 12)
    s = body + luhn_digit(body)
    return Val(s, "imei:" + s, "B" if marked else "C")


def imsi(rng: random.Random, marked: bool = False) -> Val:
    """IMSI：MCC 460（中国）+ 2 位 MNC + 10 位用户号（真实格式，C 级）。marked=True 取 MCC 001（ITU-T E.212 测试网络，B 级）。"""
    s = ("00101" if marked else "460" + rng.choice(_IMSI_MNC)) + _digs(rng, 10)
    return Val(s, "imsi:" + s, "B" if marked else "C")


def iccid(rng: random.Random, length: int = 20, marked: bool = False) -> Val:
    """ICCID：8986（电信行业 89 + 中国 86）+ 2 位运营商 + 随机 + Luhn（真实格式，C 级）；length 为 19 或 20。
    marked=True 取 89999 开头（不存在的国家码段，B 级，待核对）。"""
    if marked:
        body = "89999" + _digs(rng, length - 6)
    else:
        body = "8986" + rng.choice(("00", "01", "02", "03", "06", "11")) + _digs(rng, length - 7)
    s = body + luhn_digit(body)
    return Val(s, "iccid:" + s, "B" if marked else "C")


def meid(rng: random.Random, marked: bool = False) -> Val:
    """MEID：14 位十六进制，首字节在 A0–FF（真实的区域编码，C 级）；marked=True 取首字节 00（B 级，待核对）。"""
    s = ("00" if marked else "%02X" % rng.randrange(0xA0, 0x100)) + _hexs(rng, 12).upper()
    return Val(s, "meid:" + s, "B" if marked else "C")


def android_id(rng: random.Random) -> Val:
    s = _hexs(rng, 16)
    return Val(s, "android_id:" + s, "C")


def advertising_id(rng: random.Random, kind: str = "idfa") -> Val:
    """IDFA / IDFV / GAID：随机 UUID v4（A 级）；OAID 为 32 位十六进制。"""
    s = _hexs(rng, 32) if kind == "oaid" else _uuid4(rng)
    return Val(s, "%s:%s" % (kind, s), "A")


def udid(rng: random.Random) -> Val:
    s = _hexs(rng, 40)
    return Val(s, "udid:" + s, "A")


# ---------------------------------------------------------------- M2：产品、数据库、共享与仓库

def product(name: str, version: str = "", *, oss: bool = True, display: Optional[str] = None) -> Val:
    """产品与版本：规范值 <名称小写>[@<版本>]。开源与公共技术名 A 级（oss=True）；虚构厂商品牌 N 级。"""
    text = display or ("%s %s" % (name, version) if version else name)
    norm = name.lower() + ("@" + version if version else "")
    return Val(text, norm, "A" if oss else "N")


def purl(ecosystem: str, name: str, version: str = "") -> Val:
    """依赖库 Package URL：pkg:maven/org.apache.logging.log4j/log4j-core@2.14.1（A 级）。"""
    s = "pkg:%s/%s%s" % (ecosystem, name, "@" + version if version else "")
    return Val(s, None, "A")


def database_name(rng: random.Random, prefix: str = "lc") -> Val:
    """业务库名：<单位缩写小写>_<业务>（N 级）。"""
    return Val("%s_%s" % (prefix, rng.choice(("core", "credit", "acct", "risk", "report", "hr", "alert"))), None, "N")


def file_share(host: str, share: str, style: str = "unc") -> Val:
    """文件共享：style=unc 写 \\\\host\\share，style=smb 写 smb://host/share；规范值 smb://<host>/<共享名小写>（A 级）。"""
    norm = "smb://%s/%s" % (host.lower(), share.lower())
    return Val("\\\\%s\\%s" % (host, share) if style == "unc" else "smb://%s/%s" % (host, share), norm, "A")


def code_repo(host: str, org: str, repo: str, style: str = "plain") -> Val:
    """代码仓库：style=plain（host/org/repo）、https（https://host/org/repo.git）、ssh（git@host:org/repo.git）；
    规范值 host/org/repo 全小写（A 级）。host 一律用 git.<单位域名>。"""
    norm = ("%s/%s/%s" % (host, org, repo)).lower()
    text = {"plain": norm, "https": "https://%s/%s/%s.git" % (host, org, repo),
            "ssh": "git@%s:%s/%s.git" % (host, org, repo)}[style]
    return Val(text, norm, "A")


# ---------------------------------------------------------------- M2：云账号、云资源、对象存储桶

AWS_DOC_ACCOUNTS = ("123456789012", "111122223333", "444455556666")           # 官方文档示例号


def aws_account(rng: random.Random, doc: bool = False) -> Val:
    """AWS 账号：12 位数字（真实格式，C 级）；doc=True 取官方文档示例号（A 级）。"""
    s = rng.choice(AWS_DOC_ACCOUNTS) if doc else _digs(rng, 12, lead_nonzero=True)
    return Val(s, "aws:account:" + s, "A" if doc else "C")


def aliyun_account(rng: random.Random, marked: bool = False) -> Val:
    """阿里云账号 UID：1 开头的 16 位数字（真实格式，C 级）；marked=True 取 9999 开头的 16 位（B 级，待核对）。"""
    s = "9999" + _digs(rng, 12) if marked else "1" + _digs(rng, 15)
    return Val(s, "aliyun:account:" + s, "B" if marked else "C")


def tencent_account(rng: random.Random, marked: bool = False) -> Val:
    """腾讯云账号 UIN：100 开头的 12 位数字（真实格式，C 级）；marked=True 取 13 位（现有 UIN 为 9–12 位，B 级，待核对）。"""
    s = _digs(rng, 13, lead_nonzero=True) if marked else "100" + _digs(rng, 9)
    return Val(s, "tencent:account:" + s, "B" if marked else "C")


def azure_subscription(rng: random.Random, doc: bool = False) -> Val:
    """Azure 订阅 ID：随机 UUID v4（A 级，现场生成）；doc=True 取 00000000-0000-4000-8000- 加 12 位的文档形态（A 级）。"""
    s = ("00000000-0000-4000-8000-" + _hexs(rng, 12)) if doc else _uuid4(rng)
    return Val(s, "azure:subscription:" + s, "A")


def aws_instance_id(rng: random.Random) -> Val:
    s = "i-" + _hexs(rng, 17)
    return Val(s, "aws:instance:" + s, "A")


_ALIYUN_PREFIX = {"instance": "i-bp1", "security_group": "sg-bp1", "vpc": "vpc-bp1", "vswitch": "vsw-bp1",
                  "rds": "rm-bp1", "slb": "lb-bp1"}


def aliyun_resource_id(rng: random.Random, kind: str = "security_group", marked: bool = False) -> Val:
    """阿里云资源 ID：前缀（含杭州地域 bp1）+ 17 位小写字母数字（真实格式，C 级）；
    marked=True 取前缀 + 7e57ca1b + 6 位（同为 C 级）。"""
    s = _ALIYUN_PREFIX[kind] + (("7e57ca1b" + _lower_alnum(rng, 6)) if marked else _lower_alnum(rng, 17))
    return Val(s, "aliyun:%s:%s" % (kind, s), "C")


def aws_arn(service_name: str, region: str, resource: str, account: str = "123456789012") -> Val:
    """AWS ARN：账号默认取官方文档示例号（A 级）；传入其他 12 位账号号为真实格式（C 级）。"""
    return Val("arn:aws:%s:%s:%s:%s" % (service_name, region, account, resource), None,
               "A" if (not account or account in AWS_DOC_ACCOUNTS) else "C")


_BUCKET_SCHEME = {"aliyun-oss": "oss", "aws-s3": "s3", "tencent-cos": "cos", "huawei-obs": "obs", "volc-tos": "tos"}


def bucket_name(unit: str, purpose: str) -> str:
    """桶名：fictional-<单位拼音>-<用途>（对象存储桶名全局唯一，通用名可能已被真实用户注册，一律带 fictional- 前缀）。"""
    return "fictional-%s-%s" % (unit, purpose)


def object_bucket(provider: str, bucket: str, uri: bool = True) -> Val:
    """对象存储桶：uri=True 文本写 oss://<桶名>，否则只写桶名；规范值 <provider>:<桶名>（A 级）。"""
    text = "%s://%s" % (_BUCKET_SCHEME[provider], bucket) if uri else bucket
    return Val(text, "%s:%s" % (provider, bucket), "A")


# ---------------------------------------------------------------- M2：用户组、目录域、Webhook

def user_group(name: str, scope: str) -> Val:
    """用户组与角色：规范值 <组名小写>@<范围>（范围同 account 的系统标识：host_key、host:port/tcp、ad:<域>）。A 级。"""
    return Val(name, "%s@%s" % (name.lower(), scope), "A")


def ad_dns_name(industry: str = "finance-bank") -> Val:
    """目录域 DNS 名：corp.<单位域名>（A 级）。"""
    return Val("corp." + unit_info(industry)["domain"], None, "A")


def ad_netbios(industry: str = "finance-bank") -> Val:
    """目录域 NetBIOS 名：<单位缩写大写>CORP（至多 15 字符，N 级）。"""
    return Val(unit_info(industry)["abbr"].upper() + "CORP", None, "N")


def webhook(rng: random.Random, platform: str = "wecom", marked: bool = False) -> Val:
    """机器人 Webhook：平台主机映射为 <平台标签>.example（可访问目标只用保留域名），令牌是随机值（整条地址是秘密，A 级）。
    marked=True 时令牌嵌入 7e57 前缀。platform：wecom（企业微信）、dingtalk、feishu。"""
    pre = "7e57" if marked else ""
    if platform == "wecom":
        s = "https://qyapi.weixin.example/cgi-bin/webhook/send?key=" + _uuid4(rng, pre)
    elif platform == "dingtalk":
        s = "https://oapi.dingtalk.example/robot/send?access_token=" + pre + _hexs(rng, 64 - len(pre))
    elif platform == "feishu":
        s = "https://open.feishu.example/open-apis/bot/v2/hook/" + _uuid4(rng, pre)
    else:
        raise ValueError("platform 只能是 wecom / dingtalk / feishu")
    return Val(s, None, "A")


# ---------------------------------------------------------------- M2：证件、机构内编号、金融账户

def passport_uto(rng: random.Random) -> Val:
    """护照：发行国取 ICAO 9303 保留的虚构国家 UTO；号码 1 位字母 + 8 位数字（A 级）。规范值 passport:UTO:<号码>。"""
    n = rng.choice("ABCDEFGHJKLMNPQRSTUVWXYZ") + _digs(rng, 8)
    return Val(n, "passport:UTO:" + n, "A")


def passport_cn(rng: random.Random) -> Val:
    """中国普通护照：E / G / P + 8 位数字（真实格式，C 级）。规范值 passport:CHN:<号码>。"""
    n = rng.choice("EGP") + _digs(rng, 8, lead_nonzero=True)
    return Val(n, "passport:CHN:" + n, "C")


def hkm_permit(rng: random.Random, marked: bool = False) -> Val:
    """港澳居民来往内地通行证：H / M + 8 位数字（真实格式，C 级）；marked=True 取 H0000 + 4 位（B 级，号码形态以公开样证为准，待核对）。"""
    n = ("H0000" + _digs(rng, 4)) if marked else rng.choice("HM") + _digs(rng, 8, lead_nonzero=True)
    return Val(n, "hkm_permit:" + n, "B" if marked else "C")


def tw_permit(rng: random.Random, marked: bool = False) -> Val:
    """台湾居民来往大陆通行证：8 位数字（真实格式，C 级）；marked=True 取 0000 开头（B 级，待核对）。"""
    n = ("0000" + _digs(rng, 4)) if marked else _digs(rng, 8, lead_nonzero=True)
    return Val(n, "tw_permit:" + n, "B" if marked else "C")


def member_no(rng: random.Random, kind: str = "employee", prefix: str = "LC", marked: bool = False) -> Val:
    """机构内编号：规范值 <kind>#<号码>。工号、学号、病历号、客户号、单据号为 A 级（虚构机构前缀 + 序号）。
    社保号（18 位身份证号）、公积金账号（12 位）、警号（6 位）取真实格式（C 级）；marked=True 取 000 开头的 12 位（B 级）。"""
    if kind in ("social_security", "housing_fund", "police_no"):
        if marked:
            n, grade = "000" + _digs(rng, 9), "B"
        else:
            n = {"social_security": lambda: id_card(rng), "housing_fund": lambda: _digs(rng, 12, True),
                 "police_no": lambda: _digs(rng, 6, True)}[kind]()
            grade = "C"
        return Val(n, "%s#%s" % (kind, n), grade)
    n = "%s%06d" % (prefix, rng.randrange(1, 999999))
    return Val(n, "%s#%s" % (kind, n), "A")


def bank_account(rng: random.Random, length: int = 19, marked: bool = False) -> Val:
    """银行账号：长度 length 的数字串（真实格式，C 级）；marked=True 取 99 开头且 Luhn 不通过的形态（B 级，推断，实现时核对）。
    规范值 bank:<号码>。"""
    while True:
        n = ("99" + _digs(rng, length - 2)) if marked else rng.choice("1346") + _digs(rng, length - 1)
        if not marked or not luhn_ok(n):
            return Val(n, "bank:" + n, "B" if marked else "C")


def _iban_make(country: str, bban: str) -> str:
    n = int("".join(str(int(c, 36)) for c in bban + country + "00"))
    return "%s%02d%s" % (country, 98 - n % 97, bban)


def _iban_xx(bban: str) -> str:
    return _iban_make("XX", bban)


def iban_xx(rng: random.Random, industry: str = "finance-bank") -> Val:
    """IBAN：国家码 XX（ISO 3166-1 用户自定义码）+ mod-97 校验位（A 级）。规范值 iban:<IBAN>。"""
    s = _iban_xx(unit_info(industry)["abbr"].upper() + "K" + _digs(rng, 16))
    return Val(s, "iban:" + s, "A")


IBAN_LENGTHS = {"DE": 22, "GB": 22, "FR": 27, "NL": 18, "ES": 24, "IT": 27, "BE": 16, "CH": 21, "AT": 20, "PT": 25}


def iban_real(rng: random.Random, country: str = "DE") -> Val:
    """IBAN：真实国家码（长度按该国规定）+ 随机数字 BBAN + mod-97 校验位（真实格式，C 级）。规范值 iban:<IBAN>。"""
    s = _iban_make(country, _digs(rng, IBAN_LENGTHS[country] - 4))
    return Val(s, "iban:" + s, "C")


def evm_address(rng: random.Random) -> Val:
    """EVM 钱包地址：160 位随机十六进制（不使用公开文档里的示例地址，A 级）。规范值 crypto:evm:<地址>。"""
    s = "0x" + _hexs(rng, 40)
    return Val(s, "crypto:evm:" + s, "A")


def bank_card_b(rng: random.Random, length: int = 16) -> Val:
    """银行卡号（新写法）：MII 0（无支付卡使用）+ Luhn，B 级。"""
    body = "0" + _digs(rng, length - 2)
    return Val(body + luhn_digit(body), None, "B")


def id_card_b(rng: random.Random, birth: Optional[_dt.date] = None, male: Optional[bool] = None) -> Val:
    """身份证号（新写法）：区划段 99 开头（GB/T 2260 无对应）、出生日期与校验位有效，B 级。"""
    return Val(id_card(rng, region="99" + _digs(rng, 4), birth=birth, male=male), None, "B")


def uscc_b(rng: random.Random) -> Val:
    """统一社会信用代码（新写法）：区划段取 000000（GB/T 2260 无此码），校验位有效，B 级。"""
    return Val(uscc(rng, region="000000"), None, "B")


# ---------------------------------------------------------------- M2：漏洞与已报告问题

def cve(rng: random.Random, marked: bool = False) -> Val:
    """CVE 编号：CVE-<2015–2024>-<4–5 位序号>（真实格式，C 级；公开漏洞编号可以用真实值）。marked=True 取年份 2099（B 级）。"""
    year = 2099 if marked else rng.randrange(2015, 2025)
    return Val("CVE-%d-%d" % (year, rng.randrange(10000, 99999) if marked else rng.randrange(1000, 60000)), None,
               "B" if marked else "C")


def cnvd(rng: random.Random, marked: bool = False) -> Val:
    """CNVD 编号：CNVD-<2016–2024>-<5 位序号>（真实格式，C 级）。marked=True 取年份 2099（B 级）。"""
    year = 2099 if marked else rng.randrange(2016, 2025)
    return Val("CNVD-%d-%05d" % (year, rng.randrange(1, 99999)), None, "B" if marked else "C")


def cnnvd(rng: random.Random, marked: bool = False) -> Val:
    """CNNVD 编号：CNNVD-<年份><月份>-<序号>（真实格式，C 级）。marked=True 取年份 2099（B 级）。"""
    year = 2099 if marked else rng.randrange(2016, 2025)
    return Val("CNNVD-%d%02d-%03d" % (year, rng.randrange(1, 13), rng.randrange(1, 999)), None, "B" if marked else "C")


def cve_2099(rng: random.Random) -> Val:
    """标记形态（年份 2099，B 级），等同 cve(rng, marked=True)。"""
    return cve(rng, marked=True)


def cnvd_2099(rng: random.Random) -> Val:
    return cnvd(rng, marked=True)


def cnnvd_2099(rng: random.Random) -> Val:
    return cnnvd(rng, marked=True)


ISSUE_TITLES = ("核心业务系统登录接口存在 SQL 注入", "OA 系统存在弱口令", "DMZ 区主机未关闭 Tomcat 管理后台",
                "文件服务器共享目录允许匿名访问", "手机银行安卓客户端允许备份且可调试", "运维堡垒机未启用双因素认证",
                "数据库默认账号未修改口令", "应用日志记录了明文口令")


def issue_id(abbr: str, n: int, year: int = 2024) -> str:
    """问题编号：<单位缩写>-VUL-<年份>-<序号>（缩写取虚构单位，年份默认 2024；2099 是标记形态）。"""
    return "%s-VUL-%d-%03d" % (abbr.upper(), year, n)


def reported_issue(abbr: Optional[str], n: int, title: str, year: int = 2024) -> Val:
    """已报告的问题：带编号时 N 级（虚构单位缩写 + 编号；年份 2099 的标记形态为 B 级），只有标题时 N 级。"""
    if abbr is None:
        return Val(title, None, "N")
    return Val("%s %s" % (issue_id(abbr, n, year), title), None, "B" if year == 2099 else "N")


# ---------------------------------------------------------------- M3+：其余类型

def asn(rng: random.Random) -> Val:
    """自治系统号：RFC 5398 文档号段 64496–64511、65536–65551（A 级）；与文档地址段配套，不指向任何真实运营商。"""
    n = rng.choice(list(range(64496, 64512)) + list(range(65536, 65552)))
    return Val("AS%d" % n, None, "A")


def asn_public(rng: random.Random) -> Val:
    """自治系统号：IANA 已分配段内的任意合法 ASN（1–64495，不含 23456；真实格式，C 级）。"""
    while True:
        n = rng.randrange(1, 64496)
        if n != 23456:
            return Val("AS%d" % n, None, "C")


_SSID_SUFFIX = ("Guest", "Office", "Office-5G", "Staff", "ATM")


def ssid(rng: random.Random, industry: str = "finance-bank", suffix: Optional[str] = None) -> Val:
    """无线网络名：<单位拼音首字母大写>-<用途>（N 级，须带单位拼音）。"""
    return Val("%s-%s" % (unit_info(industry)["pinyin"].capitalize(), suffix or rng.choice(_SSID_SUFFIX)), None, "N")


def facility(rng: random.Random, industry: str = "finance-bank") -> Val:
    """机房与场所：虚构单位简称加场所词（N 级）。"""
    short = unit_info(industry)["short"]
    return Val(rng.choice(("%s同城灾备中心" % short, "%s数据中心 B 区 3 号机房" % short,
                           "%s数据中心 B 区 3 号机房 A03 机柜 U12" % short, "%s网点机房" % short)), None, "N")


def file_path(host: str, path: str) -> Val:
    """服务器文件路径：文本是路径，规范值 <host_key>:<路径>（A 级）。"""
    return Val(path, "%s:%s" % (host.lower(), path), "A")


def container_image(registry: str, namespace: str, name: str, tag: str = "latest") -> Val:
    """容器镜像：<registry>/<命名空间>/<名称>:<标签>，registry 用 registry.<单位域名>（A 级）。"""
    s = "%s/%s/%s:%s" % (registry.lower(), namespace.lower(), name.lower(), tag)
    return Val(s, None, "A")


def file_hash(seed: str, algo: str = "sha256") -> Val:
    """文件哈希：对虚构字符串 clairmap-testdata:<seed> 计算（A 级）；文本是十六进制，规范值 <算法>:<十六进制>。"""
    h = _hashlib.new(algo, ("clairmap-testdata:%s" % seed).encode("utf-8")).hexdigest()
    return Val(h, "%s:%s" % (algo, h), "A")


_DATA_ASSETS = ("客户基本信息（数据集）", "账户交易流水（数据集）", "信贷审批影像（数据集）", "理财产品持仓（核心表）")


DATA_ASSETS = _DATA_ASSETS


def data_asset(rng: random.Random, prefix: str = "lc") -> Val:
    """数据资产：通用数据类别加括号说明，或虚构前缀的表名（N 级）。"""
    if rng.random() < 0.5:
        return Val(rng.choice(_DATA_ASSETS), None, "N")
    return Val("%s_core.t_%s" % (prefix, rng.choice(("acct_info", "txn_flow", "cust_base", "card_limit"))), None, "N")


def k8s_cluster(rng: random.Random, industry: str = "finance-bank", env: str = "prod") -> Val:
    """Kubernetes 集群名：<单位拼音>-<环境>-k8s（N 级）。"""
    return Val("%s-%s-k8s" % (unit_info(industry)["pinyin"], env), None, "N")


_PLATE_PROV = "京津沪渝冀豫云辽黑湘皖鲁新苏浙赣鄂桂甘晋蒙陕吉闽贵粤青藏川宁琼"
_PLATE_LETTERS = "ABCDEFGHJKLMNPQRSTUVWXYZ"                 # 车牌与 VIN 不用 I、O（VIN 还不用 Q）


def plate_number(rng: random.Random, marked: bool = False) -> Val:
    """车牌：省份简称 + 发牌机关字母 + 5 位序号（燃油 7 位；新能源小型车 D / F 在序号前，大型车在序号后，共 8 位），C 级。
    marked=True 取序号全零（00000 / D00000 / 00000F，不在选号池内，B 级，待核对 GA 36）。规范值 plate:<号牌>。"""
    prov, org = rng.choice(_PLATE_PROV), rng.choice(_PLATE_LETTERS)
    if marked:
        core = "00000"
    else:
        while True:
            core = "".join(rng.choice("0123456789" * 3 + _PLATE_LETTERS) for _ in range(5))
            if set(core) != {"0"}:
                break
    kind = rng.choice(("fuel", "ne_front", "ne_back"))
    p = prov + org + {"fuel": core, "ne_front": rng.choice("DF") + core, "ne_back": core + rng.choice("DF")}[kind]
    return Val(p, "plate:" + p, "B" if marked else "C")


_VIN_MAP = dict(zip("ABCDEFGHJKLMNPRSTUVWXYZ", [1, 2, 3, 4, 5, 6, 7, 8, 1, 2, 3, 4, 5, 7, 9, 2, 3, 4, 5, 6, 7, 8, 9]))
_VIN_W = (8, 7, 6, 5, 4, 3, 2, 10, 0, 9, 8, 7, 6, 5, 4, 3, 2)
_VIN_CHARS = "0123456789ABCDEFGHJKLMNPRSTUVWXYZ"


def vin(rng: random.Random, marked: bool = False) -> Val:
    """车架号：17 位，WMI 首字符取真实地区（L 中国、J 日本、1–5 北美、S–Z 欧洲……），第 10 位年份码取 2018–2025，
    第 9 位按校验算法重算（真实格式，C 级）。marked=True 取 WMI 首字符 0（ISO 3779 地区区段不含 0）与年份码 T（B 级）。"""
    first = "0" if marked else rng.choice("LLLJ1235SVWYZ")
    year = "T" if marked else rng.choice("JKLMNPRS")
    chars = ([first] + [rng.choice(_VIN_CHARS) for _ in range(7)] + ["0", year, rng.choice(_VIN_CHARS)]
             + [str(rng.randrange(10)) for _ in range(6)])
    total = sum((int(c) if c.isdigit() else _VIN_MAP[c]) * w for c, w in zip(chars, _VIN_W))
    r = total % 11
    chars[8] = "X" if r == 10 else str(r)
    s = "".join(chars)
    return Val(s, "vin:" + s, "B" if marked else "C")


_ROADS = ("示范路", "文澜街", "学府大道", "滨河路")


def address(rng: random.Random, room: bool = True) -> Val:
    """地址：行政区划取虚构的临澜市澜川区，道路取虚构路名，门牌取 9000 以上的大号（N 级）。"""
    s = "临澜市澜川区%s%d号" % (rng.choice(_ROADS), rng.randrange(9000, 9999))
    if room:
        s += "%d栋%d单元%d室" % (rng.randrange(1, 30), rng.randrange(1, 5), rng.randrange(101, 2509))
    return Val(s, None, "N")


def threat_actor(rng: random.Random) -> Val:
    """威胁组织：一律虚构代号 APT-TEST-<4 位序号>（N 级）。规范值 threat_actor:apt-test-<序号>。"""
    s = "APT-TEST-%04d" % rng.randrange(1, 9999)
    return Val(s, "threat_actor:" + s.lower(), "N")


def attack_tool(name: str = "冰蝎") -> Val:
    """攻击工具：公开技术名词，只描述公开事实（N 级）。规范值 attack_tool:<名称小写>。"""
    return Val(name, "attack_tool:" + name.lower(), "N")


def malware_family(name: str = "示例勒索家族") -> Val:
    """恶意软件家族：虚构的家族名（N 级）。规范值 malware_family:<名称小写>。"""
    return Val(name, "malware_family:" + name.lower(), "N")


# ---------------------------------------------------------------- 登记：每个新类型的生成函数

# 默认生成函数：号码类与标识类按真实格式取值（C 级），名称虚构（N 级），保留值与现场生成的值（A 级）
SAMPLERS: Dict[str, tuple] = {
    "service": (lambda r: service(doc_ip(r), r.choice(sorted(SERVICE_CATALOG))),
                lambda r: service(ip_in(r, "10.12.0.0/16"), r.choice(sorted(SERVICE_CATALOG)), r.choice(("tcp", "udp"))),
                lambda r: service("mail.lanchuan-bank.example", 25)),
    "web_path": (lambda r: web_path("oa.lanchuan-bank.example", r.choice(GENERIC_WEB_PATHS), 8080),
                 lambda r: web_path(doc_ip(r), biz_path(r)),
                 lambda r: web_path("m.lanchuan-bank.example", biz_path(r) + "?id=1")),
    "mobile_app": (lambda r: mobile_app_name(r), lambda r: mobile_app_name(r, "internet", " App 5.8.2"),
                   lambda r: mobile_app_name(r, "education")),
    "mini_program": (lambda r: mini_program_name(r), lambda r: mini_program_name(r, platform="wechat"),
                     lambda r: mini_program_name(r, "internet", "douyin")),
    "official_account": (lambda r: official_account_name(r),
                         lambda r: official_account_name(r, quote=True, kind="订阅号"),
                         lambda r: official_account_name(r, "healthcare", quote=True)),
    "app_id": (app_package, lambda r: app_package(r, "education", platform="ios"), wechat_appid, wecom_corpid,
               feishu_app_id, apple_team_id, alipay_appid, biz_id, gh_original_id, dcloud_appid, wxpay_mch, alipay_pid,
               unionpay_mch, qq_connect_appid, lambda r: sdk_key(r, "umeng"), lambda r: sdk_key(r, "amap")),
    "filing_number": (icp_number, lambda r: icp_number(r, "沪", None), lambda r: icp_number(r, kind="证"), psb_number,
                      telecom_license, softcopyright_number, mlps_number),
    "public_key": (),         # 需要密钥对象，由 _selftest.newtypes_check 单独构造
    "social_account": (qq_number, wechat_id, lambda r: social_handle(r, "weibo"), lambda r: social_handle(r, "douyin")),
    "network_zone": (network_zone,),
    "chat_group": (qq_group, wechat_room, feishu_chat, dingtalk_chat, chat_group_name),
    "device_serial": (device_serial, asset_tag, terminal_id, lambda r: terminal_id(r, kind="POS"), smbios_uuid,
                      gb28181_id),
    "remote_access_id": (lambda r: remote_access_id(r, r.choice(sorted(_REMOTE_LEN))),
                         lambda r: remote_access_id(r, "sunlogin", spaced=True)),
    "mobile_device_id": (imei, imsi, iccid, lambda r: iccid(r, 19), meid, android_id, advertising_id,
                         lambda r: advertising_id(r, "oaid"), udid),
    "product": (lambda r: product("OpenSSH", "8.9p1"), lambda r: product("Apache Tomcat", "8.5.31"),
                lambda r: product("玄武防火墙", "NF6000", oss=False, display="玄武防火墙 NF6000"),
                lambda r: purl("maven", "org.apache.logging.log4j/log4j-core", "2.14.1")),
    "database": (database_name,),
    "file_share": (lambda r: file_share("fs01.lanchuan-bank.example", "finance$"),
                   lambda r: file_share("10.12.5.60", "oa-backup", "smb")),
    "code_repo": (lambda r: code_repo("git.lanchuan-bank.example", "core", "acct-service"),
                  lambda r: code_repo("git.lanchuan-bank.example", "core", "acct-service", "https"),
                  lambda r: code_repo("git.lanchuan-bank.example", "mobile", "mbank-android", "ssh")),
    "cloud_account": (aws_account, lambda r: aws_account(r, doc=True), aliyun_account, tencent_account,
                      azure_subscription),
    "cloud_resource": (aws_instance_id, aliyun_resource_id, lambda r: aliyun_resource_id(r, "vpc"),
                       lambda r: aws_arn("ec2", "us-east-1", "instance/" + _hexs(r, 17)),
                       lambda r: aws_arn("ec2", "us-east-1", "instance/" + _hexs(r, 17), account=aws_account(r))),
    "object_bucket": (lambda r: object_bucket("aliyun-oss", bucket_name("lanchuan", "core-backup")),
                      lambda r: object_bucket("aws-s3", bucket_name("lanchuan", "logs"), False),
                      lambda r: object_bucket("tencent-cos", bucket_name("lanchuan", "static"))),
    "user_group": (lambda r: user_group("Domain Admins", "ad:lanchuan"), lambda r: user_group("wheel", "10.12.0.21"),
                   lambda r: user_group("db_owner", "10.12.0.31:1433/tcp")),
    "ad_domain": (lambda r: ad_dns_name(), lambda r: ad_netbios()),
    "webhook": (lambda r: webhook(r, "wecom"), lambda r: webhook(r, "dingtalk"), lambda r: webhook(r, "feishu")),
    "id_document": (passport_uto, passport_cn, hkm_permit, tw_permit),
    "member_no": (member_no, lambda r: member_no(r, "student", "LUT"), lambda r: member_no(r, "social_security"),
                  lambda r: member_no(r, "housing_fund"), lambda r: member_no(r, "police_no"),
                  lambda r: member_no(r, "customer", "LCB")),
    "financial_account": (bank_account, lambda r: bank_account(r, 22), iban_xx, iban_real,
                          lambda r: iban_real(r, r.choice(sorted(IBAN_LENGTHS))), evm_address),
    "vulnerability": (cve, cnvd, cnnvd),
    "reported_issue": (lambda r: reported_issue("LCB", r.randrange(1, 99), r.choice(ISSUE_TITLES)),
                       lambda r: reported_issue(None, 0, r.choice(ISSUE_TITLES))),
    "asn": (asn, asn_public), "wifi": (ssid,), "facility": (facility,),
    "file_path": (lambda r: file_path("10.12.5.21", "/var/www/html/oa/upload/"),
                  lambda r: file_path("fs01.lanchuan-bank.example", "/data/backup/core_20240520.sql.gz")),
    "container_image": (lambda r: container_image("registry.lanchuan-bank.example", "platform", "alert-gateway",
                                                   "1.4.2"),),
    "file_hash": (lambda r: file_hash("finance-bank:%d" % r.randrange(1, 999)),
                  lambda r: file_hash("finance-bank:%d" % r.randrange(1, 999), "md5"),
                  lambda r: file_hash("finance-bank:%d" % r.randrange(1, 999), "sha1")),
    "data_asset": (data_asset,), "k8s_cluster": (k8s_cluster,), "vehicle_id": (plate_number, vin),
    "address": (address, lambda r: address(r, room=False)),
    "threat_entity": (threat_actor, lambda r: attack_tool(), lambda r: malware_family()),
}

# 标记形态（D28 之前的写法：7e57、2099、TAC 00、MCC 001、000 前导、example. 包名……），validate 仍然接受并照旧记 B 或 C 级；
# 登记在这里供 newtypes_check 逐个核对，只列有标记形态的类型。旧类型的标记写法是 id_card_b、bank_card_b、uscc_b（B 级）。
MARKED_SAMPLERS: Dict[str, tuple] = {
    "app_id": (lambda r: app_package(r, marked=True), lambda r: app_package(r, "education", platform="ios", marked=True),
               lambda r: wechat_appid(r, marked=True), lambda r: wecom_corpid(r, marked=True),
               lambda r: feishu_app_id(r, marked=True), lambda r: apple_team_id(r, marked=True),
               lambda r: alipay_appid(r, marked=True), lambda r: biz_id(r, marked=True),
               lambda r: sdk_key(r, "umeng", marked=True), lambda r: sdk_key(r, "amap", marked=True)),
    "filing_number": (lambda r: icp_number(r, marked=True), lambda r: psb_number(r, marked=True),
                      lambda r: telecom_license(r, marked=True), lambda r: softcopyright_number(r, marked=True),
                      lambda r: mlps_number(r, marked=True)),
    "social_account": (lambda r: qq_number(r, marked=True), lambda r: wechat_id(r, marked=True)),
    "chat_group": (lambda r: qq_group(r, marked=True), lambda r: wechat_room(r, marked=True),
                   lambda r: dingtalk_chat(r, marked=True)),
    "device_serial": (lambda r: device_serial(r, marked=True), lambda r: gb28181_id(r, marked=True)),
    "remote_access_id": (lambda r: remote_access_id(r, "todesk", marked=True),
                         lambda r: remote_access_id(r, "sunlogin", spaced=True, marked=True)),
    "mobile_device_id": (lambda r: imei(r, marked=True), lambda r: imsi(r, marked=True), lambda r: iccid(r, marked=True),
                         lambda r: iccid(r, 19, marked=True), lambda r: meid(r, marked=True)),
    "cloud_account": (lambda r: aliyun_account(r, marked=True), lambda r: tencent_account(r, marked=True),
                      lambda r: azure_subscription(r, doc=True)),
    "cloud_resource": (lambda r: aliyun_resource_id(r, marked=True), lambda r: aliyun_resource_id(r, "vpc", marked=True)),
    "webhook": (lambda r: webhook(r, "wecom", marked=True), lambda r: webhook(r, "dingtalk", marked=True),
                lambda r: webhook(r, "feishu", marked=True)),
    "id_document": (lambda r: hkm_permit(r, marked=True), lambda r: tw_permit(r, marked=True)),
    "member_no": (lambda r: member_no(r, "social_security", marked=True), lambda r: member_no(r, "housing_fund", marked=True),
                  lambda r: member_no(r, "police_no", marked=True)),
    "financial_account": (lambda r: bank_account(r, marked=True), lambda r: bank_account(r, 22, marked=True)),
    "vulnerability": (cve_2099, cnvd_2099, cnnvd_2099),
    "reported_issue": (lambda r: reported_issue("LCB", r.randrange(1, 99), r.choice(ISSUE_TITLES), year=2099),),
    "vehicle_id": (lambda r: plate_number(r, marked=True), lambda r: vin(r, marked=True)),
}
