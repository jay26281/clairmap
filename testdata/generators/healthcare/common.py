"""生成器公共部分：登记表、上下文（Manifest 包装）、每文件独立种子、常用小工具。"""
from __future__ import annotations

import random
from typing import Callable, Dict, Optional

from fmtkit.conventions import TEST_MARKER, TEST_MARKER_LINE  # noqa: F401  （供各生成模块使用）
from fmtkit.manifest import Manifest, planted as P  # noqa: F401

from .plan import BY_KEY

REG: Dict[str, Callable] = {}


def gen(key: str):
    """登记一个文件的生成函数（key 对应 plan.PLAN 中的一项）。"""
    def deco(fn):
        assert key in BY_KEY, "计划中没有 %s" % key
        assert key not in REG, "重复登记 %s" % key
        REG[key] = fn
        return fn
    return deco


class Ctx:
    def __init__(self, root):
        self.root = root
        self.m = Manifest("healthcare", root=root)
        self.done: Dict[str, dict] = {}
        self.passwords: Dict[str, str] = {}     # 加密文件 → 打开口令（只用于登记时核对，不进 manifest）

    @staticmethod
    def rng(key: str) -> random.Random:
        """一个文件一个种子：random.Random("healthcare/<相对路径>")。"""
        return random.Random("healthcare/" + BY_KEY[key].path)

    @staticmethod
    def path(key: str) -> str:
        return BY_KEY[key].path

    def add(self, key: str, content, planted, *, ocr_text=None, password: Optional[str] = None) -> dict:
        f = BY_KEY[key]
        e = self.m.add(f.path, content, format=f.fmt, scenario=f.scenario, features=list(f.features),
                       risks=list(f.risks), planted=list(planted), ocr_text=ocr_text, check=True, password=password)
        self.done[key] = e
        if password is not None:
            self.passwords[f.path] = password
        return e


def lines_of(*blocks) -> str:
    """把多段文本（字符串或字符串列表）拼成以 \\n 分隔的正文。"""
    out = []
    for b in blocks:
        if isinstance(b, (list, tuple)):
            out.extend(str(x) for x in b)
        else:
            out.append(str(b))
    return "\n".join(out)


def mask_id(idc: str) -> str:
    return idc[:6] + "********" + idc[-4:]


def mask_phone(m: str) -> str:
    return m[:3] + "****" + m[-4:]


def opens(path: str) -> str:
    """口令载体的 note：写明这个口令用于打开哪个文件。"""
    return "用于打开 " + path


# ---------------------------------------------------------------- 门诊患者（虚构）
CLINICS = [("心血管内科门诊", "蒋立", 24), ("心血管内科门诊", "魏子涵", 18), ("消化内科门诊", "窦明哲", 20),
           ("呼吸与危重症医学科门诊", "秦朗", 19), ("内分泌科门诊", "柳一鸣", 22), ("神经内科门诊", "严书航", 17),
           ("普外科门诊", "孟川", 16), ("骨科门诊", "章致远", 21), ("泌尿外科门诊", "殷子墨", 14),
           ("妇科门诊", "苗思琪", 23), ("眼科门诊", "管晓薇", 15), ("耳鼻咽喉科门诊", "戚海", 13),
           ("皮肤科门诊", "施雨桐", 12), ("发热门诊", "温婉清", 9)]
FEES = {"普通号": 12.0, "副主任医师": 25.0, "主任医师": 40.0, "专家门诊": 60.0}

# 性别化取名池：先定性别、再按性别取名（病历/医保/体检等业务要求姓名与性别相称）
_MALE_GIVEN = "伟强军刚勇涛鹏龙杰峰斌波磊浩亮国辉健建志胜成雄宏宇宁彪楠栋旭昊泽明晨阳超俊立文海东晓子轩然"
_FEMALE_GIVEN = "芳娟秀梅雪娜燕丽玲婷淑敏霞兰英琴艳珍洁静雯瑶璐茜妍婵蓉芬惠珠莉莲菊萍红玉思琪梓涵欣怡婉清"


def person_name(rng, sex: str) -> str:
    """按性别取虚构中文姓名（姓氏沿用 fmtkit 的姓氏池）。"""
    from fmtkit import ids
    given = _MALE_GIVEN if sex == "男" else _FEMALE_GIVEN
    n = rng.choice((1, 2, 2))
    return rng.choice(ids.SURNAMES) + "".join(rng.choice(given) for _ in range(n))


def outpatients(rng, n, day):
    """生成 n 条门诊挂号记录（患者虚构）：先定性别、按性别取名，年龄与出生日期自洽（实岁）。"""
    import datetime as dt
    from fmtkit import ids
    rows = []
    for i in range(n):
        sex = rng.choice(["男", "女"])
        age = rng.choice([rng.randint(3, 17), rng.randint(18, 45), rng.randint(30, 70), rng.randint(55, 88)])
        birth = dt.date(day.year - age, rng.randint(1, 12), rng.randint(1, 28))
        # 按实岁登记年龄（生日未过时实岁比按年差小 1，保持身份证/处方/表格一致）
        age = day.year - birth.year - ((day.month, day.day) < (birth.month, birth.day))
        clinic, doc, _ = rng.choice(CLINICS)
        t = dt.datetime(day.year, day.month, day.day, 7, 40) + dt.timedelta(minutes=rng.randint(0, 560))
        rank = rng.choice(["普通号", "普通号", "副主任医师", "副主任医师", "主任医师", "专家门诊"])
        rows.append(dict(
            time=t, name=person_name(rng, sex), sex=sex, age=age, id_card=ids.id_card(rng, birth=birth, male=(sex == "男")),
            mobile=ids.mobile(rng), clinic=clinic, doctor=doc, rank=rank, fee=FEES[rank],
            insurance=rng.choice(["职工医保", "居民医保", "职工医保", "自费", "异地医保"]),
            outpatient_no="MZ%s%04d" % (day.strftime("%Y%m%d"), 0)))
    rows.sort(key=lambda r: r["time"])
    for k, r in enumerate(rows, 1):
        r["outpatient_no"] = "MZ%s%04d" % (day.strftime("%Y%m%d"), k + 600)
        r["reg_no"] = "GH%s%06d" % (day.strftime("%y%m%d"), 41000 + k * 3)
    return rows


# ---------------------------------------------------------------- 员工的工资卡号与身份证号（按工号固定，跨文件一致）
def staff_card(p) -> str:
    """员工工资卡号（临澜农商银行，Luhn 有效）：同一员工在绩效方案与工资明细里一致。"""
    from fmtkit import ids
    return ids.bank_card(random.Random("healthcare/staff-card/" + p.eid), bin_prefix="621799", length=19)


def staff_idcard(p) -> str:
    import datetime as dt
    from fmtkit import ids
    r = random.Random("healthcare/staff-id/" + p.eid)
    birth = dt.date(r.randint(1965, 1999), r.randint(1, 12), r.randint(1, 28))
    return ids.id_card(r, birth=birth, male=r.choice([True, False]))


def sms_keys():
    """互联网医院短信网关的 AppKey / AppSecret（.env、开通邮件、评审纪要共用同一组）。"""
    r = random.Random("healthcare/sms-gateway")
    key = "".join(r.choice("0123456789abcdef") for _ in range(20))
    sec = "".join(r.choice("0123456789abcdef") for _ in range(32))
    return key, sec
