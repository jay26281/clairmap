"""生成脚本公共部分：每文件种子、埋设值记录、登记（scenario / features / risks 取自 PLAN）。"""
from __future__ import annotations

import datetime as dt
import random

from fmtkit import ids
from fmtkit.conventions import TEST_MARKER, TEST_MARKER_LINE
from fmtkit.manifest import Manifest, planted as _planted

from . import profile as PF
from .plan import PLAN

MARK = TEST_MARKER_LINE
MARK_EN = TEST_MARKER


def rng(path: str) -> random.Random:
    """一个文件一个种子：random.Random("government/<相对路径>")。"""
    return random.Random("government/" + path)


def P(t: str, v: str, where: str, note: str = None) -> dict:
    return _planted(t, v, where, note)


def D(y, m, d, hh=9, mm=0, ss=0) -> dt.datetime:
    return dt.datetime(y, m, d, hh, mm, ss)


class Corpus:
    """登记器：路径必须在 PLAN 里；登记时一律 check=True（独立抽取器当场核对埋设值）。"""

    def __init__(self, root):
        self.root = root
        self.m = Manifest(PF.IND, uscc=PF.ORG_USCC, root=root)
        self.plan = {p.path: p for p in PLAN}
        self.done = []

    def add(self, path: str, art, planted, *, ocr_text=None, password=None):
        p = self.plan[path]
        if path in self.done:
            raise ValueError("重复登记：%s" % path)
        seen, pl = set(), []
        for x in planted:
            k = (x["type"], x["value"], x["where"])
            if k not in seen:
                seen.add(k)
                pl.append(x)
        risks = [r for r in p.risks if r != "password_reuse"]
        self.m.add(path, art, format=p.fmt, scenario=p.scenario, features=list(p.features), risks=risks,
                   planted=pl, ocr_text=ocr_text, check=True, password=password)
        self.done.append(path)
        return path


def org_people(n_rng: random.Random, k: int):
    """从职工中按种子挑 k 人（不重复）。"""
    return n_rng.sample(PF.STAFF, k)


# ---------------------------------------------------------------- 虚构群众（办件、工单、来电）
_SUR = ("王李张刘陈杨黄赵吴周徐孙马朱胡郭何高林罗郑梁谢宋唐许韩冯邓曹彭曾肖田董袁潘于蒋蔡余杜叶程苏魏吕丁任沈"
        "姚卢姜崔钟谭陆汪范金石廖贾夏韦付方白邹孟熊秦邱江尹薛闫段雷侯龙史陶黎贺顾毛郝龚邵万钱严覃武戴莫孔向汤")
_GIV = ("伟芳娜敏静丽强磊军洋勇艳杰娟涛明超秀霞平刚桂英华建文辉玲婷雪鹏宇浩晨欣怡然子轩思琪梓涵俊峰立新海燕志国"
        "晓东红梅春兰嘉豪雨萱一诺子墨宏伟淑珍美玲德明玉珍秀兰国庆永强")
_ROADS = ("澜湖路", "政通路", "望江东路", "青禾街", "临澜大道", "桂溪路", "南门街", "滨河北路", "文星路", "梅林路",
          "新华街", "钟楼巷", "长塘路", "云栖街", "工业大道")
_AREAS = ("澜湖区", "望江区", "青禾区", "临澜经济技术开发区", "桂溪县", "南屏县")
_COMMUNITY = ("锦绣花园", "澜湖人家", "望江名邸", "青禾新村", "桂溪家园", "滨河小区", "文星苑", "梅林公寓",
              "钟楼新村", "长塘雅居", "云栖里", "新华坊")


def citizen(r: random.Random, region=None) -> dict:
    from fmtkit import ids
    name = r.choice(_SUR) + "".join(r.choice(_GIV) for _ in range(r.choice((1, 2, 2))))
    birth = dt.date(1950, 1, 1) + dt.timedelta(days=r.randrange(0, 365 * 55))
    reg = region or (PF.REGION if r.random() < 0.7 else r.choice(ids.REGIONS))
    return dict(name=name, id_card=ids.id_card(r, region=reg, birth=birth), phone=ids.mobile(r),
                addr="%s%s%d号%s%d幢%d室" % (r.choice(_AREAS), r.choice(_ROADS), r.randrange(1, 400),
                                          r.choice(_COMMUNITY), r.randrange(1, 30), r.randrange(101, 2602)))


def citizens(r: random.Random, n: int) -> list:
    out, names = [], set()
    while len(out) < n:
        c = citizen(r)
        if c["name"] in names and r.random() < 0.8:
            continue
        names.add(c["name"])
        out.append(c)
    return out


# ---------------------------------------------------------------- 12345 热线共享数据源
# （类别, 承办单位, 摘要模板）。模板中 {小区} {路} {天} {栋} 由生成器按要素填充，保证同一类别下有多种真实表述。
HL_TOPICS = [
    ("住房与物业", "住房和城乡建设局", [
        "{小区}{栋}号楼电梯故障停运{天}天，高楼层老人下楼困难，物业只贴了通知未维修",
        "{小区}楼道照明损坏近两个月无人更换，夜间上下楼存在安全隐患",
        "{小区}地下车库渗水到负二层，物业排查后未给出处理方案",
        "{小区}屋顶防水层老化漏水，顶楼住户墙面发霉，申请动用维修资金被拖延",
        "{小区}物业在公共区域加装收费充电桩，业主质疑未征得业主大会同意",
        "{小区}{栋}号楼电梯困人故障本月第三次发生，要求彻查维保记录",
        "{小区}老旧小区加装电梯补贴政策咨询，希望告知申请条件和材料",
        "{小区}物业服务合同到期未续签，垃圾清运和绿化养护已停摆一周",
        "{小区}{栋}号楼外墙脱落砸坏车辆，物业与施工单位互相推诿",
        "{小区}水泵房夜间噪音扰民，低楼层住户无法正常休息",
    ]),
    ("市政设施与环卫", "城市管理局", [
        "{路}人行道砖块松动翘起，行人容易被绊倒，多次反映未维修",
        "{小区}北门生活垃圾清运不及时，垃圾桶满溢已有{天}天",
        "{路}路段路灯连续{天}晚不亮，晚归市民担心安全",
        "{路}与青禾街交叉口道路坑洼积水，电动车骑行者摔过两次",
        "{小区}门口井盖破损异响，重型车辆经过时震动明显",
        "{路}行道树树枝过低刮蹭公交车，要求修剪",
        "{路}夜市收摊后油污垃圾遍地，次日早上影响通行",
        "{路}公交站台顶棚破损，下雨天乘客无处避雨",
    ]),
    ("社会保障", "人力资源和社会保障局", [
        "咨询灵活就业人员社保补贴申领条件，多次电话咨询口径不一致",
        "养老金发放账户变更后本月待遇未到账，请求核实",
        "工伤认定申请提交三周无进展，单位迟迟不配合提供材料",
        "失业保险金申领被系统退回，提示参保时间不符，请求人工复核",
        "社保关系从外省转移接续，进度查询显示受理中已超两个月",
        "职称评定材料递交窗口后查询不到受理记录",
    ]),
    ("医疗保障", "医疗保障局", [
        "异地就医备案后住院报销比例与预期不符，希望解释政策口径",
        "医保个人账户一次性支取业务办理材料被退回，未告知缺少哪项",
        "门诊慢特病待遇认定申请两个月未出结果",
        "药店刷医保卡购买常用药被告知目录调整不能报销，质疑告知不到位",
    ]),
    ("交通出行", "公安局交通管理支队", [
        "{路}早高峰红绿灯配时过长，路口拥堵严重，建议优化信号方案",
        "{小区}消防通道被私家车长期占用，多次投诉仍未见整治",
        "{路}路段夜间大货车鸣笛扰民且超速行驶",
        "{路}学校门口上学时段缺少交警疏导，人车混行存在安全隐患",
        "{路}路段标线模糊，公交车专用道辨识不清导致误行",
    ]),
    ("教育", "教育局", [
        "{小区}学区划分与本小区规划不符，希望公布划片依据",
        "某培训机构预收费后关门，要求协助退费并核查资质",
        "咨询学籍证明开具流程，转了三个部门无人受理",
        "{小区}对应小学课后服务结束时间过早，双职工家庭接送困难",
    ]),
    ("环境保护", "生态环境局", [
        "{路}在建工地夜间十点后仍进行混凝土浇筑，噪声扰民持续一周",
        "{小区}楼下餐饮店油烟直排，窗户无法打开",
        "{路}河道散发异味，怀疑上游有污水排入",
        "{路}渣土车夜间运输撒漏，路面扬尘严重",
    ]),
    ("市场监管", "市场监督管理局", [
        "{路}农贸市场熟食摊位无卫生防护罩，要求核查经营资质",
        "{小区}门口便利店销售过期食品，商家拒绝处理",
        "咨询食品经营许可证新办材料，线上申报三次均被退回",
        "{路}餐饮店未公示从业人员健康证",
    ]),
    ("供水供气", "城市管理局", [
        "{小区}夜间停水未提前通知，片区停水超过六小时",
        "{小区}水压不足，高层住户早晚高峰无法正常用水",
        "燃气入户安检预约排期已到月底，家中长期无人无法配合",
        "{小区}水费账单金额异常，较上月翻倍，请求核查表具",
    ]),
    ("公共安全", "公安局", [
        "{小区}流浪犬聚集，多次发生扑倒儿童事件，请求收容处置",
        "{小区}宠物犬夜间吠叫扰民，物业调解无效",
        "{路}路段路灯昏暗路段多次发生电动车剐蹭逃逸",
    ]),
    ("民政救助", "民政局", [
        "咨询低保金申领条件，家庭成员收入认定口径不清楚",
        "临时救助金申请已提交一个月无答复，家庭生活困难",
        "{小区}老人行动不便，咨询上门办理老年优待证的服务渠道",
    ]),
]
# 夜间（22:00—06:00）来电只保留夜里仍会真实打进来的诉求模板（按关键词从 HL_TOPICS 过滤）
_HL_NIGHT_KEYS = ("电梯困人", "电梯", "夜间施工噪声", "停水", "流浪犬", "宠物犬夜间吠叫", "噪声")


def hl_night_pool():
    """夜间诉求模板池：[(类别, 承办单位, 模板), ...]。"""
    out = []
    for cat0, unit0, tpl0 in HL_TOPICS:
        for t0 in tpl0:
            if any(k in t0 for k in _HL_NIGHT_KEYS):
                out.append((cat0, unit0, t0))
    return out

HL_SOURCES = ("电话来电", "电话来电", "电话来电", "电话来电", "微信小程序转入", "市长信箱转入", "网格员上报")
HL_STATUS = ("已转办", "已转办", "已转办", "办理中", "已办结", "待分办", "已答复")

_seat_cache = None


def seat_roster():
    """12345 坐席名单（Z101—Z124）：排班表、坐席账号、来电明细、CTI 日志、截图共用同一数据源。"""
    global _seat_cache
    if _seat_cache is None:
        r = random.Random("government/共享/坐席名单")
        out = []
        used = set()
        for i in range(1, 25):
            if i == 4:
                nm, ph = "段雨婷", PF.S("段雨婷").mobile
            elif i == 5:
                nm, ph = "黎建业", PF.S("黎建业").mobile
            else:
                nm = citizen(r)["name"]
                while nm in used:
                    nm = citizen(r)["name"]
                ph = ids.mobile(r) if i <= 10 else ""
            used.add(nm)
            out.append(dict(idx=i, seat="Z%03d" % (i + 100), login="seat%03d" % (i + 100), name=nm, mobile=ph))
        _seat_cache = out
    return _seat_cache


_hl_day_cache = None
_hl_scan = None


def hotline_scan_ticket():
    """存档纸质工单处理单对应的那件工单（与 hotline_day 同一数据源、同一编号）。"""
    hotline_day()
    return _hl_scan


def hotline_day():
    """2026-10-15 全天 560 条来电工单记录。来电明细 CSV、CTI 日志、工单处理单扫描件共用同一数据源。

    时间分布：8:30—12:00、14:00—18:00 为话务高峰，午间与夜间低谷；夜间仅保留电梯、噪声、停水等真实夜间诉求。
    工单编号按受理时间顺序生成并允许断号；日间电梯故障/困人工单之一作为纸质处理单存档件（hotline_scan_ticket 取同一件）。
    """
    global _hl_day_cache, _hl_scan
    if _hl_day_cache is None:
        r = random.Random("government/共享/12345热线_20261015")
        roster = seat_roster()
        # 全天 1440 分钟的话务权重
        wts = []
        for m in range(1440):
            if 510 <= m < 720 or 840 <= m < 1080:
                w = 10          # 8:30-12:00、14:00-18:00 高峰
            elif 440 <= m < 510 or 1080 <= m < 1200:
                w = 5           # 早 7:20-8:30、晚 18:00-20:00 次高峰
            elif 720 <= m < 840:
                w = 3           # 午间
            elif 1200 <= m < 1320:
                w = 2
            else:
                w = 1           # 深夜与凌晨
            wts.append(w)
        cs = citizens(r, 560)
        # 夜间候选：只保留夜里仍会真实打进来的诉求（电梯、噪声、停水、流浪犬等）
        night_pool = hl_night_pool()
        recs = []
        for k in range(560):
            minute = r.choices(range(1440), weights=wts)[0]
            sec = r.randrange(60)
            t = dt.datetime(2026, 10, 15, 0, 0) + dt.timedelta(minutes=minute, seconds=sec)
            night = minute >= 22 * 60 or minute < 6 * 60
            if night:
                cat, unit, text0 = r.choice(night_pool)
            else:
                cat_name = r.choices([x[0] for x in HL_TOPICS],
                                     weights=[8, 7, 6, 5, 6, 5, 5, 4, 5, 3, 3])[0]
                cat, unit, tpl = next(x for x in HL_TOPICS if x[0] == cat_name)
                text0 = r.choice(tpl)
            text = text0
            text = (text.replace("{小区}", r.choice(_COMMUNITY)).replace("{路}", r.choice(_ROADS))
                        .replace("{天}", str(r.randrange(2, 15))).replace("{栋}", str(r.randrange(1, 18))))
            seat = roster[r.randrange(24)]
            status = r.choices(HL_STATUS, weights=[30, 30, 30, 12, 10, 10, 8])[0]
            recs.append(dict(t=t, name=cs[k]["name"], phone=cs[k]["phone"], cat=cat, summary=text,
                             seat=seat["seat"], seat_login=seat["login"], seat_name=seat["name"],
                             unit=unit, status=status, source=r.choices(HL_SOURCES, weights=[70, 10, 8, 6, 3, 2, 1])[0],
                             night=night))
        recs.sort(key=lambda x: (x["t"], x["name"]))
        # 存档纸质工单处理单选一件日间电梯故障/困人工单（与 CSV、CTI 日志同一数据源，编号取自然顺序号）
        scan_rec = None
        for x in recs:
            if (not x["night"]) and x["cat"] == "住房与物业" and ("电梯故障" in x["summary"] or "电梯困人" in x["summary"]):
                scan_rec = x
                break
        if scan_rec is None:  # 保险：把第一条日间住房与物业工单的摘要换成电梯故障
            for x in recs:
                if (not x["night"]) and x["cat"] == "住房与物业":
                    x["summary"] = "{小区}{栋}号楼电梯故障停运{天}天，高楼层老人下楼困难，物业只贴了通知未维修".format(
                        小区=r.choice(_COMMUNITY), 栋=r.randrange(1, 18), 天=r.randrange(3, 12))
                    scan_rec = x
                    break
        n = 0
        for x in recs:  # 编号按受理时间顺序生成，允许断号
            n += r.randrange(1, 4)
            x["no"] = "HL20261015%04d" % n
        scan_rec["unit"] = "住房和城乡建设局"
        scan_rec["status"] = "已转办"
        scan_rec["source"] = "电话来电"
        _hl_scan = scan_rec
        _hl_day_cache = recs
    return _hl_day_cache


# ---------------------------------------------------------------- VPN 账号分配表（源表数据，表格截图共用）
VPN_DEPT_NET = {"信息中心": "10.61.5.0/24；10.61.30.0/24", "网络安全科": "10.61.5.0/24",
                "电子政务处": "10.61.10.0/24；10.61.20.0/22", "数据资源处": "10.61.21.0/24；10.61.28.0/24",
                "12345热线中心": "10.61.24.0/24", "办公室": "10.61.25.0/24", "政务服务处": "10.61.20.0/24",
                "政策法规处": "10.61.25.0/24"}
VPN_VENDOR_NET = {"qinghuang": "10.61.20.0/22", "qiyun": "10.61.10.0/24", "shenghui": "10.61.24.0/24",
                  "yingchuan": "10.61.26.0/24", "tuochuan": "10.61.5.0/24", "hengyin": "10.61.25.0/24"}

_vpn_cache = None


def vpn_table():
    """SSL VPN 账号分配表全部行（厂商 11 行 + 职工 24 行 + 运维共享 1 行），xlsx 源表与截图共用。"""
    global _vpn_cache
    if _vpn_cache is None:
        r = random.Random("government/共享/vpn分配表")
        people = [("贾晓峰", "jiaxiaofeng", "qinghuang"), ("吴启明", "wuqiming", "qinghuang"), ("彭博", "pengbo", "qiyun"),
                  ("史晨", "shichen", "shenghui"), ("袁野", "yuanye", "yingchuan"), ("夏文斌", "xiawenbin", "tuochuan"),
                  ("欧阳俊", "ouyangjun", "qinghuang"), ("蔡明哲", "caimingzhe", "hengyin"), ("邓佳怡", "dengjiayi", "qiyun"),
                  ("侯思琪", "housiqi", "tuochuan"), ("雷宏", "leihong", "shenghui")]
        rows, macs = [], {}
        for i, (nm, acct, v) in enumerate(people):
            p = PF.S(nm)
            pwd = ids.strong_password(r, 12) if i % 3 else "Vpn@%d" % (2026 + i)
            rows.append(dict(no=i + 1, name=nm, org=PF.VENDORS[v]["name"], acct="vpn_" + acct, pwd=pwd,
                             mobile=p.mobile, net=VPN_VENDOR_NET[v], expire=dt.date(2026, 12, 31),
                             approver=PF.S("魏国栋").name, note="驻场" if i % 2 else "远程"))
            macs[nm] = ids.mac_address(r)
        staff = [x for x in PF.STAFF if x.dept in VPN_DEPT_NET and x.emp_id != "LS0001"][:24]
        for p in staff:
            rows.append(dict(no=len(rows) + 1, name=p.name, org=PF.ORG, acct="vpn_" + p.acct,
                             pwd=ids.strong_password(r, 12), mobile=p.mobile, net=VPN_DEPT_NET[p.dept],
                             expire=dt.date(2026, 12, 31), approver="魏国栋",
                             note=r.choice(["居家办公", "出差", "值班应急", "居家办公"])))
        rows.append(dict(no=len(rows) + 1, name="（运维共享）", org="多家驻场单位", acct=PF.VPN_OPS_USER,
                         pwd=PF.CRED["vpn_ops"], mobile="", net=PF.NET["ops"] + "；" + PF.NET["db"],
                         expire=dt.date(2027, 6, 30), approver=PF.S("陈启航").name, note="夜间应急共用，禁止外传",
                         hidden=True))
        _vpn_cache = (rows, macs)
    return _vpn_cache


# ---------------------------------------------------------------- 大厅与服务点窗口负责人名单
_leader_cache = None


def hall_leaders():
    """一网通办各大厅与街道（乡镇）便民服务点窗口负责人名单（36 人，虚构）。"""
    global _leader_cache
    if _leader_cache is None:
        r = random.Random("government/共享/大厅窗口负责人")
        fixed = ("魏秀兰", "戴志强", "彭雅君", "秦海涛")
        out = [(n, ids.mobile(r)) for n in fixed]
        out += [(c["name"], ids.mobile(r)) for c in citizens(random.Random("government/共享/大厅窗口负责人/名单"), 32)]
        _leader_cache = out
    return _leader_cache


# ---------------------------------------------------------------- 政务数据共享目录（34 条，接口编码唯一来源）
CATALOG_RES = [
    ("自然人基础信息", 18, "gaj", "有条件共享", "实时"), ("法人基础信息", 22, "scjgj", "无条件共享", "实时"),
    ("居民户籍信息核验", 9, "gaj", "有条件共享", "实时"), ("社保参保状态", 14, "rsj", "有条件共享", "每日"),
    ("职工养老金发放", 11, "rsj", "有条件共享", "每月"), ("医保参保与结算", 16, "ybj", "有条件共享", "每日"),
    ("电子健康档案摘要", 25, "wjw", "有条件共享", "每周"), ("出生医学证明", 12, "wjw", "有条件共享", "每日"),
    ("不动产权属登记", 31, "bdc", "有条件共享", "实时"), ("规划许可信息", 13, "zrzyj", "无条件共享", "每周"),
    ("建设工程施工许可", 15, "zjj", "无条件共享", "每日"), ("最低生活保障对象", 10, "mzj", "有条件共享", "每月"),
    ("婚姻登记信息", 17, "mzj", "有条件共享", "每日"), ("学籍学历信息", 19, "jyj", "有条件共享", "每学期"),
    ("个体工商户登记", 20, "scjgj", "无条件共享", "实时"), ("食品经营许可", 14, "scjgj", "无条件共享", "每日"),
    ("机动车登记信息", 21, "gaj", "有条件共享", "每日"), ("居住证信息", 15, "gaj", "有条件共享", "实时"),
    ("企业年报公示信息", 12, "scjgj", "无条件共享", "每年"), ("行政处罚信息", 14, "scjgj", "无条件共享", "每日"),
    ("工伤保险参保", 10, "rsj", "有条件共享", "每日"), ("职称评定信息", 13, "rsj", "无条件共享", "每季"),
    ("预防接种记录", 18, "wjw", "有条件共享", "每日"), ("医师执业注册", 16, "wjw", "无条件共享", "每周"),
    ("医疗机构执业许可", 11, "wjw", "无条件共享", "每月"), ("国有建设用地使用权", 24, "zrzyj", "有条件共享", "每周"),
    ("房屋所有权登记", 27, "bdc", "有条件共享", "实时"), ("抵押登记信息", 14, "bdc", "有条件共享", "每日"),
    ("住房公积金缴存", 12, "zjj", "有条件共享", "每日"), ("社会组织登记", 15, "mzj", "无条件共享", "每周"),
    ("殡葬服务信息", 8, "mzj", "有条件共享", "每月"), ("医保药品目录", 9, "ybj", "无条件共享", "每季"),
    ("职业教育学籍", 13, "jyj", "有条件共享", "每学期"), ("民办学校办学许可", 11, "jyj", "无条件共享", "每年"),
]


def catalog_code(idx: int) -> str:
    """共享目录接口编码：LLGX-提供单位代码-三位流水号（与共享目录清单一致）。"""
    name, n, ag, typ, freq = CATALOG_RES[idx]
    return "LLGX-%s-%03d" % (ag.upper(), idx + 1)
