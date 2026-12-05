"""资产与人员台账自测样本：设备资产台账（ATM、移动 POS、摄像机、服务器）、员工信息登记表、对公客户开户信息表，均为 xlsx。

背景为虚构单位"澜川商业银行"。设备品牌用虚构品牌（磐石、视盾、玄武），资产编号带 -ZC-；序列号、IMEI（真实的汇报机构标识加 Luhn）、
ICCID（8986 开头）、国标设备编码（真实区划码）、员工身份证号、对公账号、统一社会信用代码与手机号都按真实格式与真实号段生成，校验位有效，
可能与真实号码重合，这是允许的（D28，C 级）。每隔几行保留一个"结构上无法核发"的标记写法（身份证区划段 99、统一社会信用代码区划段
000000、银行卡 MII 0，B 级），验证带标记的值仍被接受。
"""
from __future__ import annotations

import random

from .. import ids
from ..conventions import TEST_MARKER_LINE
from ..ooxml.xlsx import XlsxBuilder
from . import _nt
from ._nt import ABBR, DOM, ORG, P, PV


def _device_ledger(mb, rng: random.Random) -> None:
    kinds = ["atm", "atm", "atm", "pos", "pos", "cam", "cam", "srv", "srv"]
    sites = ["城东支行", "城西支行", "高新支行", "滨江支行", "港口支行", "新城支行", "北湖支行", "南门支行", "临港支行"]
    models = {"atm": ("ATM 取款机", "磐石ATM PS-2000"), "pos": ("移动 POS", "磐石POS M300"),
              "cam": ("网点摄像机", "视盾IPC V5"), "srv": ("服务器", "玄武服务器 X7")}
    rows = [["资产编号", "序列号", "设备类型", "型号", "IP 地址", "MAC 地址", "所在位置", "终端号 / 设备编码",
             "远程维护 ID", "远程维护密码", "IMEI", "SIM 卡 ICCID", "管理员"]]
    pl = []
    seen_model: set = set()
    admins = [ids.person_name(rng) for _ in range(3)]
    for i, kind in enumerate(kinds):
        r = i + 2
        tag, serial = ids.asset_tag(rng), ids.device_serial(rng)
        tname, model = models[kind]
        ip = "10.12.%d.%d" % (20 + {"atm": 0, "pos": 1, "cam": 2, "srv": 3}[kind], 10 + i)
        mac = ids.mac_address(rng)
        loc = ids.Val("澜川银行%s网点机房" % sites[i] if kind != "srv" else "澜川银行同城灾备中心", None, "N")
        code = remote = pw = imei = iccid = "—"
        cv = None
        if kind == "atm":
            cv = ids.terminal_id(rng, kind="ATM")
            remote_v = ids.remote_access_id(rng, "sunlogin", spaced=True)
            pw_v = ids.strong_password(rng, 10)
        elif kind == "pos":
            cv = ids.terminal_id(rng, kind="POS")
            imei_v, iccid_v = ids.imei(rng), ids.iccid(rng)
        elif kind == "cam":
            cv = ids.gb28181_id(rng)
        else:
            cv = ids.smbios_uuid(rng)
            remote_v = ids.remote_access_id(rng, "todesk", spaced=True)
            pw_v = ids.strong_password(rng, 10)
        code = str(cv)
        if kind in ("atm", "srv"):
            remote, pw = str(remote_v), pw_v
        if kind == "pos":
            imei, iccid = str(imei_v), str(iccid_v)
        admin = admins[i % 3]
        rows.append([str(tag), str(serial), tname, model, ip, mac, str(loc), code, remote, pw, imei, iccid, admin])
        pl += [PV("device_serial", tag, "「台账」A%d" % r, attributes={"kind": "asset_tag"}),
               PV("device_serial", serial, "「台账」B%d" % r, attributes={"kind": "serial"}),
               PV("device_serial", cv, "「台账」H%d" % r, attributes={"kind": cv.normalized.split(":")[0]}),
               P("ip", ip, "「台账」E%d" % r, fictional_grade="A"), P("mac", mac, "「台账」F%d" % r, fictional_grade="A"),
               PV("facility", loc, "「台账」G%d" % r, attributes={"facility_kind": "machine_room"})]
        if model not in seen_model:
            seen_model.add(model)
            pl.append(PV("product", ids.product(model, oss=False), "「台账」D%d" % r, attributes={"product_kind": "terminal"}))
        if kind in ("atm", "srv"):
            pl.append(PV("remote_access_id", remote_v, "「台账」I%d" % r, attributes={"state": "维护用"}))
            pl.append(P("credential", pw_v, "「台账」J%d 远程维护密码" % r, fictional_grade="A",
                        attributes={"credential_kind": "password"}))
        if kind == "pos":
            pl.append(PV("mobile_device_id", imei_v, "「台账」K%d" % r, attributes={"kind": "imei"}))
            pl.append(PV("mobile_device_id", iccid_v, "「台账」L%d" % r, attributes={"kind": "iccid"}))
    for a in admins:
        pl.append(P("person", a, "「台账」管理员列"))
    rows.append([TEST_MARKER_LINE])
    b = XlsxBuilder()
    b.add_sheet("设备台账", rows, col_widths=[22, 20, 12, 18, 14, 18, 28, 36, 16, 14, 18, 24, 8], freeze="C2")
    b.properties(title="网点终端与服务器设备资产台账", creator="信息科技部", company=ORG, description=TEST_MARKER_LINE)
    mb.add("assets/设备资产台账_网点终端.xlsx", b.build(), format="xlsx",
           scenario="网点 ATM、移动 POS、摄像机与服务器的设备资产台账：资产编号、序列号、终端号、远程维护 ID 与密码、IMEI 与 SIM 卡号",
           features=["doc_properties"], planted=pl, risks=["plaintext_credential"])


def _staff_xlsx(mb, rng: random.Random) -> None:
    n = 12
    names: list = []
    while len(names) < n:
        nm = ids.person_name(rng)
        if nm not in names:
            names.append(nm)
    rows = [["工号", "姓名", "手机号", "身份证号", "邮箱", "微信号", "QQ", "通行证 / 护照", "通信地址"]]
    pl = []
    for i, nm in enumerate(names):
        r = i + 2
        no = ids.member_no(rng, "employee", "LC")
        ph = ids.mobile(rng)
        idc = ids.id_card_b(rng) if i % 3 == 2 else ids.Val(ids.id_card(rng), None, "C")
        em = "%s@%s" % (str(no).lower(), DOM)
        wx = ids.wechat_id(rng) if i < 4 else None
        qq = ids.qq_number(rng) if i < 4 else None
        doc = (ids.hkm_permit(rng) if i < 2 else ids.passport_uto(rng)) if i < 4 else None
        addr = ids.address(rng) if i < 4 else None
        rows.append([str(no), nm, ph, str(idc), em, str(wx) if wx else "", str(qq) if qq else "",
                     ("%s" % doc) if doc else "", str(addr) if addr else ""])
        if i < 6:
            pl += [PV("member_no", no, "「员工信息」A%d" % r, attributes={"kind": "employee", "issuer": "澜川银行"}),
                   P("person", nm, "「员工信息」B%d" % r), P("phone", ph, "「员工信息」C%d" % r, fictional_grade="C"),
                   PV("id_card", idc, "「员工信息」D%d" % r), P("email", em, "「员工信息」E%d" % r, fictional_grade="A")]
        if i < 4:
            pl += [PV("social_account", wx, "「员工信息」F%d" % r, attributes={"id_kind": "wxid"}),
                   PV("social_account", qq, "「员工信息」G%d" % r, attributes={"id_kind": "uin"}),
                   PV("id_document", doc, "「员工信息」H%d" % r,
                      attributes={"kind": "hkm_permit" if i < 2 else "passport"}),
                   PV("address", addr, "「员工信息」I%d" % r, attributes={"granularity": "room"})]
    rows.append([TEST_MARKER_LINE])
    cars = [["车牌号", "车架号", "使用部门", "使用人"]]
    for i in range(3):
        plate, vin = ids.plate_number(rng), ids.vin(rng)
        cars.append([str(plate), str(vin), ["办公室", "保卫部", "运营部"][i], names[i]])
        pl.append(PV("vehicle_id", plate, "「公务车辆」A%d" % (i + 2), attributes={"vehicle_kind": "fuel" if len(str(plate)) == 7 else "new_energy"}))
        if i < 2:
            pl.append(PV("vehicle_id", vin, "「公务车辆」B%d" % (i + 2)))
    cars.append([TEST_MARKER_LINE])
    b = XlsxBuilder()
    b.add_sheet("员工信息", rows, col_widths=[12, 8, 14, 20, 30, 20, 14, 14, 36], freeze="C2")
    b.add_sheet("公务车辆", cars, col_widths=[12, 22, 12, 8])
    b.properties(title="员工信息登记表 2024", creator="人力资源部", company=ORG, description=TEST_MARKER_LINE)
    mb.add("assets/员工信息登记表_2024.xlsx", b.build(), format="xlsx",
           scenario="人力资源部的员工信息登记表：工号、手机号、身份证号、邮箱、微信与 QQ、通行证与护照、通信地址，另附公务车辆表",
           features=["doc_properties"], planted=pl, risks=["bulk_pii_exposure"])


def _corporate_xlsx(mb, rng: random.Random) -> None:
    orgs = ["泽恒网络科技有限公司", "云岫物流有限公司", "霁川新能源科技有限公司", "澄溪医疗器械有限公司", "朗序数据服务有限公司", "栖岩文化传媒有限公司"]
    rows = [["客户名称", "统一社会信用代码", "客户号", "开户行", "结算账号", "账户类型", "对公结算卡号", "联系人", "联系电话",
             "跨境收款账号（IBAN）"]]
    pl = []
    for i, o in enumerate(orgs):
        r = i + 2
        us = ids.uscc_b(rng) if i % 3 == 2 else ids.Val(ids.uscc(rng), None, "C")
        cn, acct = ids.member_no(rng, "customer", "LCB"), ids.bank_account(rng, 19 + (i % 2) * 3)
        card = (ids.bank_card_b(rng, 16) if i == 3 else ids.Val(ids.bank_card(rng, "622202", 16), None, "C")) if i < 4 else None
        ct, ph = ids.person_name(rng), ids.mobile(rng)
        iban = ids.iban_xx(rng) if i in (1, 4) else None
        rows.append([o, str(us), str(cn), "澜川商业银行股份有限公司临澜分行", str(acct), "基本户" if i % 2 == 0 else "一般户",
                     str(card) if card else "", ct, ph, str(iban) if iban else ""])
        pl += [P("organization", o, "「对公客户」A%d" % r, fictional_grade="N"), PV("uscc", us, "「对公客户」B%d" % r),
               PV("member_no", cn, "「对公客户」C%d" % r, attributes={"kind": "customer", "issuer": "澜川银行"}),
               PV("financial_account", acct, "「对公客户」E%d" % r, attributes={"kind": "bank"}),
               P("person", ct, "「对公客户」H%d" % r)]
        if card:
            pl.append(PV("bank_card", card, "「对公客户」G%d" % r))
        if i < 3:
            pl.append(P("phone", ph, "「对公客户」I%d" % r, fictional_grade="C"))
        if iban:
            pl.append(PV("financial_account", iban, "「对公客户」J%d" % r, attributes={"kind": "iban"}))
    pl.append(P("organization", "澜川商业银行股份有限公司临澜分行", "「对公客户」D 列开户行", fictional_grade="N"))
    rows.append([TEST_MARKER_LINE])
    b = XlsxBuilder()
    b.add_sheet("对公客户", rows, col_widths=[28, 22, 14, 30, 26, 8, 20, 8, 14, 32], freeze="B2")
    b.properties(title="对公客户开户信息 2024Q2", creator="公司业务部", company=ORG, description=TEST_MARKER_LINE)
    mb.add("assets/对公客户开户信息_2024Q2.xlsx", b.build(), format="xlsx",
           scenario="公司业务部的对公客户开户信息表：统一社会信用代码、客户号、结算账号、对公结算卡号与跨境收款 IBAN",
           features=["doc_properties"], planted=pl, risks=[])


def run(mb, rng: random.Random) -> None:
    """生成 assets/ 下的样本并登记 manifest。"""
    _device_ledger(mb, rng)
    _staff_xlsx(mb, rng)
    _corporate_xlsx(mb, rng)
