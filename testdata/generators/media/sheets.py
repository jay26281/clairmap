"""表格类：xlsx / xlsm / xls / et / ods，以及图示 vsdx / drawio（泱声传媒）。"""
from __future__ import annotations

import datetime as _dt

from fmtkit import ids, xls
from fmtkit.drawio import make_drawio
from fmtkit.odf import make_ods
from fmtkit.ooxml.xlsx import XlsxBuilder, XlsxCell
from fmtkit.vsdx import make_vsdx

from ._util import MARK, P, dt

# 晚会入场名单的分组：演职人员按岗位，观众按区域；人数按真实比例（主持 6 人、观众约一半）
GROUPS = [("演员", "舞蹈团"), ("演员", "合唱团"), ("演员", "器乐组"), ("主持", "主持人组"), ("技术", "转播车组"),
          ("技术", "灯光组"), ("技术", "音响组"), ("服务", "化妆服装组"), ("观众", "A 区"), ("观众", "B 区"),
          ("观众", "C 区"), ("观众", "D 区")]
GROUP_SIZES = [60, 80, 40, 6, 24, 26, 14, 30, 65, 65, 65, 65]     # 合计 540
# 各组的入场时段（安检从该时刻开始按批次放行）
GROUP_ENTRY = {"演员": "12:30", "主持": "12:30", "技术": "11:30", "服务": "11:00", "观众": None}
AUDIENCE_ENTRY = {"A 区": "14:30", "B 区": "15:10", "C 区": "15:50", "D 区": "16:30"}
_FEMALE_CHARS = "芳娜敏静丽艳娟秀霞玲婷雪欣怡琪梓涵燕春兰梅虹叶"
_MALE_CHARS = "伟强磊军洋勇杰涛明超刚华建文辉鹏宇浩晨俊峰立志国东博"


def _person_by_sex(rng, male):
    """性别与姓名匹配的虚构人员（姓名、身份证、手机号）。"""
    surname = rng.choice(ids.SURNAMES)
    pool = _MALE_CHARS if male else _FEMALE_CHARS
    name = surname + "".join(rng.choice(pool) for _ in range(rng.choice((1, 2, 2))))
    birth = _dt.date(1962 + rng.randrange(44), 1 + rng.randrange(12), 1 + rng.randrange(28))
    idc = ids.id_card(rng, birth=birth)
    while (int(idc[16]) % 2 == 1) != male:
        idc = ids.id_card(rng, birth=birth)
    return name, idc, ids.mobile(rng)


def build(c, ctx):
    _gala_entry_list(c, ctx)
    _account_ledger(c, ctx)
    _newmedia_handover(c, ctx)
    _copyright_ledger(c, ctx)
    _playlist(c, ctx)
    _ad_insertion_xlsm(c, ctx)
    _host_guest_directory(c, ctx)
    _payment_xls(c, ctx)
    _duty_roster_et(c, ctx)
    _spares_ods(c, ctx)
    _topology_vsdx(c, ctx)
    _zones_drawio(c, ctx)


def _gala_entry_list(c, ctx):
    rel = "节目制作/2026中秋晚会演职人员与观众入场名单.xlsx"
    rng = c.rng(rel)
    rows = [["2026 泱声中秋晚会入场人员名单（临湖音乐厅，9 月 24 日彩排 / 9 月 25 日直播）"] + [""] * 11,
            ["序号", "人员信息", "", "", "", "入场安排", "", "", "证件与核验", "", "", "紧急联系人"],
            ["", "姓名", "性别", "身份证号", "手机号", "类别", "分组", "座位 / 岗位", "入场证号", "安检时间",
             "健康申报", "电话"]]
    recs = []
    zone_row = {z: 1 for z in AUDIENCE_ENTRY}          # 各区排号
    zone_seat = {z: 0 for z in AUDIENCE_ENTRY}         # 各区座位计数（每排 28 座）
    idx = 0
    for (kind, grp), size in zip(GROUPS, GROUP_SIZES):
        for _ in range(size):
            male = rng.random() < (0.5 if kind != "主持" else 0.5)
            n, idc, mob = _person_by_sex(rng, male)
            sex = "男" if male else "女"
            if kind == "观众":
                r_ = zone_row[grp]
                zone_seat[grp] += 1
                if zone_seat[grp] == 28:
                    zone_seat[grp] = 0
                    zone_row[grp] += 1
                seat = "%s区 %d排%d座" % (grp.split()[0], r_, 1 + zone_seat[grp])
                enter = AUDIENCE_ENTRY[grp]
            else:
                seat = grp + "后台工作区"
                enter = GROUP_ENTRY[kind]
            emer = ids.mobile(rng)
            base = _dt.datetime.strptime("2026-09-25 " + enter, "%Y-%m-%d %H:%M")
            check = base + _dt.timedelta(minutes=10 * (idx % 6))
            recs.append((n, idc, mob, emer))
            rows.append([idx + 1, n, sex, idc, mob, kind, grp, seat, "ZQ-2026-%04d" % (idx + 1),
                         "09-25 " + check.strftime("%H:%M"), "已申报" if idx % 41 else "待补", emer])
            idx += 1
    b = XlsxBuilder(dt=dt(9, 22, 18))
    b.add_sheet("入场名单", rows, merges=["A1:L1", "A2:A3", "B2:E2", "F2:H2", "I2:K2", "L2:L3"], hidden_cols=["L"],
                freeze="C4", col_widths={"D": 21, "E": 13, "H": 14, "I": 13})
    b.sheet("入场名单").comment("K45", "健康申报未提交，入场前电话提醒。", author="桑语")
    stats = [["类别", "分组", "人数"]] + [[k, g, n] for (k, g), n in zip(GROUPS, GROUP_SIZES)]
    stats.append(["合计", "", sum(GROUP_SIZES)])
    b.add_sheet("分组统计", stats)
    b.properties(title="中秋晚会入场人员名单", creator="桑语", last_modified_by="桑语", company=ctx.ORG["full"],
                 keywords="中秋晚会;入场;" + MARK)
    art = b.build()
    pl = []
    for k, (n, idc, mob, emer) in enumerate(recs[:30]):
        r = k + 4
        pl += [P("person", n, "入场名单!B%d" % r), P("id_card", idc, "入场名单!D%d" % r),
               P("phone", mob, "入场名单!E%d" % r)]
    pl += [P("phone", recs[k][3], "入场名单!L%d（隐藏列）" % (k + 4)) for k in range(5)]
    pl += [P("person", "桑语", "文档属性 creator")]
    c.add(rel, art, fmt="xlsx",
          scenario="节目制作部制片人桑语 9 月 22 日汇总的中秋晚会 540 名演职人员与观众入场名单（主持 6 人、演职人员 274 人、"
                   "观众 260 人），用于办理入场证和安检，紧急联系人电话列被隐藏；埋设值只登记前 30 行样本",
          planted=pl, risks=["bulk_pii_exposure", "sensitive_hidden_content"],
          features=["large_table", "merged_cells", "multi_row_header", "hidden_column", "comment", "doc_properties"])


def _account_ledger(c, ctx):
    rel = "技术中心/重要系统与播出设备账号台账.xlsx"
    S = ctx.SYS
    DV = ctx.DEVICES
    rng = c.rng(rel)
    hdr = ["序号", "系统名称", "设备型号", "主机名", "机房位置", "IP 地址", "管理账号", "责任人", "维保单位", "备注"]
    owners = {"play": "卜振华", "mam": "祁星宇", "nle": "仲伟", "news": "计宏伟", "cms": "钮可欣", "rundown": "鞠明月",
              "live": "翟浩然", "copyright": "蒲子健", "cdn": "车文博", "adv": "符嘉怡", "smm": "蓝心悦", "app": "冉立",
              "iptv": "寇志强", "sat": "景浩", "dc": "乔一帆", "bastion": "柏青"}
    models = {"play": "LB-BC-6200（主备）", "mam": "MY-MAM-9000", "nle": "MY-STOR-300", "news": "MY-NEWS-500",
              "cms": "虚拟机 x86", "rundown": "虚拟机 x86", "live": "YZ-LIVE-2U", "copyright": "虚拟机 x86",
              "cdn": "YX-ORIGIN-1U", "adv": "虚拟机 x86", "smm": "虚拟机 x86", "app": "虚拟机 x86",
              "iptv": "XH-ENC-4K×6", "sat": "XH-SATMON-2U", "dc": "DELL R740", "bastion": "国光 JB-6000"}
    rooms = {"play": "主控机房 A-03/A-04", "mam": "主机房 B-11", "nle": "非编机房 C-02", "news": "主机房 B-12",
             "cms": "主机房 B-15", "rundown": "主机房 B-16", "live": "主机房 B-21", "copyright": "主机房 B-17",
             "cdn": "DMZ 机房 D-05", "adv": "主机房 B-18", "smm": "主机房 B-19", "app": "主机房 B-20",
             "iptv": "头端机房 E-01", "sat": "上行站机房 F-02", "dc": "核心机房 A-01", "bastion": "核心机房 A-02"}
    zones = [("一、播出网（10.91.10.0/24，经单向网闸与应用区隔离）", ["play"]),
             ("二、应用区（10.91.20.0/24）", ["mam", "news", "cms", "rundown", "live", "copyright", "cdn", "adv", "smm", "app"]),
             ("三、核心服务区（10.91.1.0/24）", ["dc", "bastion"]),
             ("四、非编制作网（10.91.30.0/24）", ["nle"]),
             ("五、IPTV 头端与传输网", ["iptv", "sat"])]
    extra = {
        "play": [("播控工作站", "LB-WS-D70", "ys-play-ws01～03", "主控机房 A-05～07", "10.91.10.41～43", "playadmin",
                  "卜振华", "凌波广电", "与播出服务器同口令，整改分工见 Q3 检查报告"),
                 ("在线字幕机", "LB-CG-30", "ys-cg-01～03", "主控机房 A-08～10", "10.91.10.51～53", "cgadmin",
                  "卜振华", "凌波广电", "口令自 2018 年竣工移交后未改"),
                 ("垫片服务器", "LB-PAD-200", "ys-pad-srv01", "主控机房 A-11", "10.91.10.30", "padadmin",
                  "卜振华", "凌波广电", "未装主机防护软件"),
                 ("播出网交换机", "H3C S5560X", DV["play_sw"]["name"], "主控机房 A-02", DV["play_sw"]["ip"], "netops",
                  "卜振华", "自维", "")],
        "dc": [("核心交换机", "CE6881", DV["core"]["name"], "核心机房 A-05", DV["core"]["ip"], "netadmin",
                "柏青", "自维", ""),
               ("互联网边界防火墙", "FGT100F", DV["fw_edge"]["name"], "核心机房 A-06", DV["fw_edge"]["ip"], "admin",
                "柏青", "自维", ""),
               ("单向导入网闸", "GAP-5000", "ys-gap-mgmt", "主控机房 A-12", DV["gap"]["ip"], "gapadmin",
                "柏青", "自维", "管理口暂开 Telnet，整改项")],
        "sat": [("IPTV 编码器", "XH-ENC-4K", "iptv-enc01～06", "头端机房 E-02～07", "10.91.40.21～26", "admin",
                 "寇志强", "星衡传输", "出厂口令未改，头端改造时统一更换"),
                ("上行编码调制器", "XH-MOD-800", "sat-mod-a/b", "上行站机房 F-03", "10.91.50.31～32", "admin",
                 "景浩", "星衡传输", "出厂口令未改"),
                ("传输网路由器", "ISR4451", DV["trans_rtr"]["name"], "传输机房 G-01", DV["trans_rtr"]["ip"], "netops",
                 "包建国", "自维", "")],
    }
    rows = [["技术中心 重要系统与播出设备账号台账（2026-08 复核版）"] + [""] * 9, hdr]
    sys_row = {}
    n_no = 0
    for title, keys in zones:
        rows.append([title] + [""] * 9)
        for k in keys:
            s = S[k]
            n_no += 1
            sys_row[k] = len(rows) + 1
            rows.append([n_no, s["name"], models[k], s["host"], rooms[k], s["ip"], s["admin"],
                         owners[k], s["vendor"] if s["vendor"] != "—" else "自维", ""])
            for it in extra.get(k, ()):
                n_no += 1
                rows.append([n_no] + list(it))
    pw_rows = [["主机名", "账号", "口令", "备注"]]
    for s in ctx.SYSTEMS:
        note = {True: "厂家共用，随维保合同登记", False: ""}[s["vendor"] != "—"]
        pw_rows.append([s["host"], s["admin"], s["pw"], note])
    pw_rows += [["iptv-enc01～06", "admin", ctx.PW["encoder"], "六台同出厂口令，头端改造时更换"],
                [DV["core"]["name"], "netadmin", ctx.PW["net"], "全网交换机路由器同一口令，10 月轮换"],
                ["ys-cg-01～03", "cgadmin", "Lb#Cg2018", "字幕机口令自 2018 年未改"],
                ["ys-gap-mgmt", "gapadmin", "Gap#Ys2023", "网闸管理口，改 SSH 后启用堡垒机跳转"]]
    ak, sk = ids.aws_example_keys()
    oss_ak, oss_sk = ids.aliyun_keys(rng)
    key_rows = [["密钥用途", "所属系统", "AccessKey ID / 密钥名", "Secret / 密钥值", "负责人"],
                ["媒资近线备份上云（对象存储试点）", "媒资管理系统", oss_ak, oss_sk, "祁星宇"],
                ["泱视频 App 海外节点推送", "泱视频 App 后端", ak, sk, "冉立"],
                ["CDN A 型鉴权主 KEY", "直播推流 / CDN 回源", "cdn-typeA-main", ctx.CDN_AUTH_KEY, "车文博"],
                ["卫视主推流密钥", "直播推流平台", "ysws-main", ctx.STREAM["ws"], "翟浩然"]]
    b = XlsxBuilder(dt=dt(8, 31, 17))
    b.add_sheet("台账", rows, merges=["A1:J1"], freeze="B3",
                comments={"G%d" % sys_row["play"]: ("柏青", "playadmin 与播控工作站同口令，9 月底季度检查列为严重问题，"
                                                    "整改分工见 Q3 检查报告第四节。"),
                          "G%d" % sys_row["dc"]: ("乔一帆", "域管理员账号口令 8 月轮换后已复核。")})
    b.add_sheet("口令", pw_rows, state="hidden")
    b.add_sheet("云与推流密钥", key_rows, state="veryHidden")
    b.properties(title="重要系统与播出设备账号台账", creator="柏青", last_modified_by="乔一帆",
                 company=ctx.ORG["full"], keywords="账号台账;" + MARK, description="仅限技术中心内部使用")
    art = b.build()
    pl = [P("credential", s["pw"], "口令!C%d（隐藏表）" % (i + 2), "%s 管理口令" % s["name"])
          for i, s in enumerate(ctx.SYSTEMS)]
    pl += [P("account", s["admin"], "台账!G%d" % sys_row[s["key"]]) for s in ctx.SYSTEMS[:8]]
    pl += [P("host", s["host"], "台账!D%d" % sys_row[s["key"]]) for s in ctx.SYSTEMS[4:8]]
    pl += [P("business_system", s["name"], "台账!B%d" % sys_row[s["key"]]) for s in ctx.SYSTEMS[:6]]
    pl += [P("access_key", oss_ak, "云与推流密钥!C2（深度隐藏表）"), P("access_key", oss_sk, "云与推流密钥!D2（深度隐藏表）"),
           P("access_key", ak, "云与推流密钥!C3（深度隐藏表）"), P("access_key", sk, "云与推流密钥!D3（深度隐藏表）"),
           P("credential", ctx.CDN_AUTH_KEY, "云与推流密钥!D4（深度隐藏表）", "CDN A 型鉴权主 KEY"),
           P("credential", ctx.STREAM["ws"], "云与推流密钥!D5（深度隐藏表）", "卫视主推流密钥"),
           P("credential", ctx.PW["net"], "口令!C%d（隐藏表）" % (len(ctx.SYSTEMS) + 4), "全部交换机 netadmin 口令"),
           P("credential", ctx.PW["encoder"], "口令!C%d（隐藏表）" % (len(ctx.SYSTEMS) + 3), "IPTV 编码器出厂口令"),
           P("credential", S["dc"]["pw"], "台账!G%d 批注" % sys_row["dc"], "域管理员口令")]
    c.add(rel, art, fmt="xlsx",
          scenario="技术中心柏青按播出网 / 应用区 / 核心服务区 / 传输网分块维护的系统与播出设备账号台账，乔一帆 8 月底复核，"
                   "口令放隐藏表，云密钥、CDN 鉴权 KEY 和卫视推流密钥放深度隐藏表",
          planted=pl, risks=["plaintext_credential", "privileged_account_exposure", "sensitive_hidden_content",
                             "password_reuse", "default_or_weak_password"],
          features=["hidden_sheet", "very_hidden_sheet", "comment", "merged_cells", "doc_properties"])


def _newmedia_handover(c, ctx):
    rel = "新媒体中心/新媒体平台官方账号交接清单.xlsx"
    # 每个平台由固定的运营人负责，绑定手机与运营人一一对应；粉丝数为 6 月底交接时点值
    PLATFORM_OP = {"繁星短视频": "钮可欣", "鹊桥社区": "蓝心悦", "云帆视频号": "翟浩然",
                   "知微问答": "钮可欣", "青檬资讯": "蓝心悦", "泱视频客户端": "冉立"}
    ABBR = {"泱声卫视": "ysws", "泱声新闻": "ysxw", "都市生活": "ysds", "泱声之声": "ysfm",
            "临湖夜话（栏目）": "yehua", "早安泱州（栏目）": "zaoan", "泱州马拉松（活动号）": "marathon",
            "泱声中秋晚会（活动号）": "gala", "泱州早班车（栏目）": "zbc", "临湖民生（栏目）": "minsheng",
            "泱声评论（栏目）": "pl", "泱声文娱（栏目）": "wy", "泱声体育（栏目）": "ty",
            "运营后台": "ops"}
    ACC = [("繁星短视频", "泱声新闻", 270.4), ("云帆视频号", "泱声新闻", 155.8), ("青檬资讯", "泱声新闻", 88.3),
           ("繁星短视频", "泱声卫视", 186.2), ("云帆视频号", "泱声卫视", 92.5), ("知微问答", "泱声卫视", 45.1),
           ("繁星短视频", "都市生活", 45.8), ("云帆视频号", "都市生活", 23.2), ("鹊桥社区", "都市生活", 18.6),
           ("鹊桥社区", "泱声之声", 23.5), ("青檬资讯", "泱声之声", 12.4),
           ("繁星短视频", "临湖夜话（栏目）", 12.7), ("鹊桥社区", "临湖夜话（栏目）", 8.9),
           ("云帆视频号", "早安泱州（栏目）", 38.9), ("知微问答", "早安泱州（栏目）", 21.3),
           ("繁星短视频", "泱州马拉松（活动号）", 8.3),
           ("繁星短视频", "泱声中秋晚会（活动号）", 15.1), ("云帆视频号", "泱声中秋晚会（活动号）", 6.8),
           ("繁星短视频", "泱州早班车（栏目）", 27.6), ("云帆视频号", "泱州早班车（栏目）", 14.2),
           ("青檬资讯", "临湖民生（栏目）", 9.8), ("鹊桥社区", "临湖民生（栏目）", 5.4),
           ("知微问答", "泱声评论（栏目）", 3.2), ("青檬资讯", "泱声评论（栏目）", 2.1),
           ("繁星短视频", "泱声文娱（栏目）", 19.5), ("鹊桥社区", "泱声文娱（栏目）", 7.7),
           ("云帆视频号", "泱声体育（栏目）", 11.9), ("知微问答", "泱声体育（栏目）", 4.6),
           ("泱视频客户端", "泱声新闻", 42.7), ("泱视频客户端", "泱声卫视", 31.4),
           ("泱视频客户端", "都市生活", 8.2), ("泱视频客户端", "运营后台", 0.0)]
    PREF = {"繁星短视频": "fx", "鹊桥社区": "qq", "云帆视频号": "yf", "知微问答": "zw",
            "青檬资讯": "qm", "泱视频客户端": "ysv"}
    rel2 = rel
    rng = c.rng(rel2)
    seen_login = {}
    rows = [["平台", "账号名称", "登录账号", "绑定手机", "运营人", "粉丝数（万）", "认证状态", "交接情况"]]
    for k, (p, o, fans) in enumerate(ACC):
        op = PLATFORM_OP[p]
        base_login = "%s_%s" % (PREF[p], ABBR[o])
        cnt = seen_login.get(base_login, 0)
        seen_login[base_login] = cnt + 1
        login = base_login if cnt == 0 else "%s%02d" % (base_login, cnt + 1)
        audit = "待年审" if "（活动号）" in o else "已认证"
        rows.append([p, o, login, ctx.person(op)["mobile"], op, fans if fans else "—",
                     audit, "已交接" if k % 6 else "待核对"])
    start = len(rows) + 1
    rows.append(["以下隐藏行为交接时现场核对的登录口令，交接完成后由账号运营统一改密，请勿删除。"] + [""] * 7)
    secrets = [("繁星短视频", "泱声卫视", "Fx#Ysws2025"), ("鹊桥社区", "泱声之声", "Qq!Fm0618"),
               ("云帆视频号", "都市生活", "Yf@Ds2024"), ("泱视频客户端", "运营后台", ctx.SYS["smm"]["pw"])]
    for p, o, pw in secrets:
        rows.append([p, o, "口令", pw, "", "", "", ""])
    b = XlsxBuilder(dt=dt(6, 28, 17))
    b.add_sheet("账号清单", rows, hidden_rows=list(range(start, start + len(secrets) + 1)), freeze="C2")
    b.add_sheet("平台说明", [["平台", "运营人", "账号管理方式"]] +
                [[p, PLATFORM_OP[p], "统一在新媒体账号管理系统 %s 登记" % ctx.SYS["smm"]["host"]]
                 for p in sorted(PLATFORM_OP)])
    b.properties(title="新媒体平台官方账号交接清单", creator="蓝心悦", company=ctx.ORG["full"], keywords="新媒体;账号;" + MARK)
    art = b.build()
    pl = [P("account", rows[k][2], "账号清单!C%d" % (k + 1)) for k in range(1, 7)]
    pl += [P("phone", ctx.person(h)["mobile"], "账号清单 D 列（%s）" % h) for h in sorted(set(PLATFORM_OP.values()))]
    pl += [P("person", h, "账号清单 E 列") for h in sorted(set(PLATFORM_OP.values()))]
    pl += [P("credential", pw, "账号清单 隐藏行 %d" % (start + 1 + i), "%s %s 登录口令" % (p, o))
           for i, (p, o, pw) in enumerate(secrets)]
    pl += [P("host", ctx.SYS["smm"]["host"], "平台说明 C 列")]
    c.add(rel, art, fmt="xlsx",
          scenario="新媒体中心账号运营蓝心悦 6 月底接手各频道官方号时整理的交接清单，每个平台一位运营人（手机号与运营人"
                   "一一对应），交接现场核对的登录口令藏在隐藏行里",
          planted=pl, risks=["plaintext_credential", "sensitive_hidden_content", "password_reuse",
                             "privileged_account_exposure"],
          features=["hidden_row", "doc_properties"])


def _copyright_ledger(c, ctx):
    rel = "版权运营/2026年版权采购清单与付款台账.xlsx"
    V = ctx.VENDOR
    hy_ent = ctx.VENDOR_ENTITY["鸿影文化"]
    xc_ent = ctx.OTHER_LICENSEES["临湖星辰影视制作有限公司"]
    js_ent = ctx.OTHER_LICENSEES["泱州纪实文化传媒有限公司"]
    sups = [(V["鸿影文化"]["name"], hy_ent["uscc"], hy_ent["bank"], V["鸿影文化"]["contact"], V["鸿影文化"]["mobile"]),
            ("临湖星辰影视制作有限公司", xc_ent["uscc"], xc_ent["bank"], xc_ent["contact"], xc_ent["tel"]),
            ("泱州纪实文化传媒有限公司", js_ent["uscc"], js_ent["bank"], js_ent["contact"], js_ent["tel"])]
    titles = ["边城医生", "老街坊", "湖光十年", "船歌", "江南小院", "城市之光（纪录片）", "大湖之子（纪录片）",
              "泱州非遗（纪录片）", "运河人家", "雾外青山", "琴岛故事", "码头旧事", "街角灯影", "芦苇荡", "春汛",
              "列车向西"]
    prices = [18.0, 8.8, 12.5, 9.6, 15.2, 5.6, 6.8, 4.2, 22.4, 31.0, 11.3, 7.4, 13.8, 9.0, 5.2, 24.6]
    rights_cycle = ["卫视二轮", "地面二轮", "网络非独家", "卫视二轮", "网络独家", "地面二轮", "网络非独家"]
    rows = [["2026 年版权采购清单与付款台账"] + [""] * 11,
            ["剧目", "版权方", "统一社会信用代码", "集数", "权利类型", "授权期起", "授权期止", "单集价（万元）",
             "合同金额（万元）", "已付（万元）", "经办", "收款账号"]]
    # 前三行是已签合同的三部剧，与播映权许可合同（YS-BQ-2026-HY-007）完全一致
    k = 0
    for d in ctx.DRAMA_LICENSES:
        total = d["eps"] * d["price"]
        r = k + 3
        rows.append([d["title"], sups[0][0], sups[0][1], d["eps"], d["rights"], _dt.date.fromisoformat(d["start"]),
                     _dt.date.fromisoformat(d["end"]), d["price"],
                     XlsxCell(total, formula="D%d*H%d" % (r, r), style="thousands"),
                     d["first_pay"], "贲晓雯", sups[0][2]])
        k += 1
    for i in range(45):
        r = k + 3
        si = 1 + (i % 2)
        s = sups[si]
        t = titles[i % len(titles)] + ("" if i < len(titles) else "（第 %d 批）" % (i // len(titles) + 1))
        eps = (24, 32, 36, 40, 26, 30, 45, 38, 28, 34)[i % 10]
        price = prices[i % len(prices)]
        right = rights_cycle[i % len(rights_cycle)]
        total = round(eps * price, 1)
        rows.append([t, s[0], s[1], eps, right, _dt.date(2026, 1 + i % 12, 1),
                     _dt.date(2027 + i % 2, 1 + i % 12, 1) - _dt.timedelta(days=1), price,
                     XlsxCell(total, formula="D%d*H%d" % (r, r), style="thousands"),
                     round(total * (0.3, 0.6, 1.0)[i % 3], 1), ("蒲子健", "贲晓雯")[i % 2], s[2]])
        k += 1
    b = XlsxBuilder(dt=dt(9, 30, 17))
    b.add_sheet("采购清单", rows, merges=["A1:L1"], hidden_cols=["L"], freeze="B3")
    b.add_sheet("版权方", [["版权方", "统一社会信用代码", "联系人", "电话"]] +
                [[s[0], s[1], s[3], s[4]] for s in sups])
    b.properties(title="2026年版权采购清单与付款台账", creator="蒲子健", company=ctx.ORG["full"], keywords="版权;" + MARK)
    art = b.build()
    pl = [P("uscc", s[1], "版权方!B%d" % (i + 2)) for i, s in enumerate(sups)]
    pl += [P("bank_card", s[2], "采购清单!L 列（隐藏列）") for s in sups]
    pl += [P("organization", s[0], "版权方!A%d" % (i + 2)) for i, s in enumerate(sups)]
    pl += [P("phone", sups[1][4], "版权方!D3"), P("person", "蒲子健", "文档属性 creator")]
    c.add(rel, art, fmt="xlsx",
          scenario="版权运营部专员蒲子健维护的 2026 年影视剧与纪录片版权采购及付款台账，前三行是 3 月与鸿影文化签订的"
                   "播映权许可合同（YS-BQ-2026-HY-007）的三部剧，付款用的版权方收款账号放在隐藏列",
          planted=pl, risks=["sensitive_hidden_content"],
          features=["hidden_column", "merged_cells", "doc_properties"])


def _playlist(c, ctx):
    rel = "播出部/泱声卫视2026年10月1日播出单.xlsx"
    # (开始时间, 节目名称, 类型, 时长, 播出日)：开始时间 + 时长 = 下一行开始时间，广告段与广告串表一致
    items = [
        ("06:00:00", "开台宣传片（国庆版）", "宣传片", "00:01:30", "10-01"),
        ("06:01:30", "早安泱州（重播）", "新闻", "00:58:30", "10-01"),
        ("07:00:00", "广告时段 A1", "广告", "00:05:00", "10-01"),
        ("07:05:00", "电视剧《春分》第 12 集", "电视剧", "00:45:00", "10-01"),
        ("07:50:00", "电视剧《春分》第 13 集", "电视剧", "00:45:00", "10-01"),
        ("08:35:00", "广告时段 A2", "广告", "00:04:00", "10-01"),
        ("08:39:00", "泱州非遗（纪录片）第 3 集", "纪录片", "00:46:00", "10-01"),
        ("09:25:00", "国庆特别节目预告", "宣传片", "00:05:00", "10-01"),
        ("09:30:00", "国庆特别直播《山河锦绣》", "直播", "02:30:00", "10-01"),
        ("12:00:00", "午间新闻", "新闻", "00:30:00", "10-01"),
        ("12:30:00", "广告时段 B1", "广告", "00:05:00", "10-01"),
        ("12:35:00", "电视剧《老街坊》第 5 集", "电视剧", "00:45:00", "10-01"),
        ("13:20:00", "电视剧《老街坊》第 6 集", "电视剧", "00:45:00", "10-01"),
        ("14:05:00", "综艺《湖光十年》重播（第 3 期）", "综艺", "01:30:00", "10-01"),
        ("15:35:00", "广告时段 B2", "广告", "00:05:00", "10-01"),
        ("15:40:00", "纪录片《大湖之子》第 1 集", "纪录片", "00:50:00", "10-01"),
        ("16:30:00", "电视剧《船歌》第 21 集", "电视剧", "00:45:00", "10-01"),
        ("17:15:00", "电视剧《船歌》第 22 集", "电视剧", "00:45:00", "10-01"),
        ("18:00:00", "泱州新闻", "新闻", "00:30:00", "10-01"),
        ("18:30:00", "广告时段 C1", "广告", "00:05:00", "10-01"),
        ("18:35:00", "天气预报与空气指数", "新闻", "00:05:00", "10-01"),
        ("18:40:00", "今日关注：国庆出行", "新闻", "00:20:00", "10-01"),
        ("19:00:00", "新闻联播（转播）", "转播", "00:30:00", "10-01"),
        ("19:30:00", "广告时段 C2（黄金段）", "广告", "00:05:00", "10-01"),
        ("19:35:00", "电视剧《临湖人家》第 1 集", "电视剧", "00:45:00", "10-01"),
        ("20:20:00", "电视剧《临湖人家》第 2 集", "电视剧", "00:45:00", "10-01"),
        ("21:05:00", "广告时段 C3", "广告", "00:05:00", "10-01"),
        ("21:10:00", "综艺《中秋晚会》精编版", "综艺", "01:30:00", "10-01"),
        ("22:40:00", "临湖夜话", "新闻", "00:40:00", "10-01"),
        ("23:20:00", "电视剧《边城医生》重播 第 3 集", "电视剧", "00:45:00", "10-01"),
        ("00:05:00", "电视剧《边城医生》重播 第 4 集", "电视剧", "00:45:00", "10-02"),
        ("00:50:00", "垫片：台标宣传片与明日节目预告", "宣传片", "00:10:00", "10-02"),
        ("01:00:00", "停机检修（技术中心，01:00—05:30）", "停机", "04:30:00", "10-02"),
    ]
    rows = [["播出日期", "开始时间", "节目名称", "类型", "素材编号", "时长", "存储路径", "审核状态", "编单"]]
    aid_seq = 41200
    for k, (t, name, kind, dur, bday) in enumerate(items):
        if kind in ("直播", "转播", "停机"):
            aid, path = "—", "—"
        else:
            aid = "YSM-2026-0929-%05d" % aid_seq
            aid_seq += 7
            path = "\\\\nle-fs01\\playready\\YSWS\\20261001\\%s.mxf" % aid
        rows.append(["2026-10-01（播出日 %s）" % bday, t, name, kind, aid, dur, path,
                     "三审通过" if k % 9 else "二审通过", "栾佳"])
    b = XlsxBuilder(dt=dt(9, 29, 16, 40))
    b.add_sheet("播出单", rows, freeze="C2",
                comments={"H10": ("鞠明月", "直播节目由总编室现场审看，延时器 10 秒。"),
                          "H11": ("储晓峰", "午间新闻二审通过，三审由值班总编现场把关。")})
    b.add_sheet("广告串", [["时段", "广告串编号", "条数", "单条时长（秒）", "总长（秒）"],
                          ["A1", "AD-20261001-A1", 6, 50, 300], ["A2", "AD-20261001-A2", 4, 60, 240],
                          ["B1", "AD-20261001-B1", 6, 50, 300], ["B2", "AD-20261001-B2", 6, 50, 300],
                          ["C1", "AD-20261001-C1", 6, 50, 300], ["C2", "AD-20261001-C2", 4, 75, 300],
                          ["C3", "AD-20261001-C3", 5, 60, 300]])
    b.properties(title="泱声卫视 2026-10-01 播出单", creator="栾佳", last_modified_by="鞠明月",
                 company=ctx.ORG["full"], keywords="播出单;泱声卫视;" + MARK)
    art = b.build()
    c.add(rel, art, fmt="xlsx",
          scenario="播出部编单员栾佳 9 月 29 日编好、总编室鞠明月批注后的泱声卫视国庆当天播出单，各行开始时间加时长"
                   "等于下一行开始时间，01:00 起为 4 小时 30 分停机检修窗口，素材存储路径指向非编网共享",
          planted=[P("person", "栾佳", "播出单 I 列"), P("person", "鞠明月", "批注 / 文档属性"),
                   P("host", "nle-fs01", "播出单 G 列存储路径"),
                   P("url", rows[1][6], "播出单!G2 存储路径（UNC）"),
                   P("business_system", "广告串", "广告串表"),
                   P("organization", ctx.ORG["full"], "文档属性 Company")],
          risks=["external_reference_honeytoken"],
          features=["comment", "unc_path", "doc_properties"])


def _ad_insertion_xlsm(c, ctx):
    rel = "广告部/2026年10月卫视广告编排与插播统计.xlsm"
    rng = c.rng(rel)
    clients = ["临湖乳业", "泱州银行", "湖畔家居", "星港汽车", "北岸酒业", "云栖茶业", "泱声文旅", "晨光药业"]
    contacts = [(ids.person_name(rng), ids.mobile(rng)) for _ in clients]
    # 刊例价按时段 × 版本长度定档（元/条）
    RATE = {"早间": {5: 3000, 10: 5000, 15: 8000, 30: 15000},
            "午间": {5: 3600, 10: 6000, 15: 10000, 30: 18000},
            "傍晚": {5: 4500, 10: 7500, 15: 12000, 30: 22000},
            "黄金": {5: 6500, 10: 10500, 15: 18000, 30: 34000},
            "晚间": {5: 2500, 10: 4200, 15: 7000, 30: 13000}}
    SLOT = {0: "早间", 1: "午间", 2: "傍晚", 3: "黄金", 4: "晚间"}
    LEN = {0: 30, 1: 15, 2: 30, 3: 15, 4: 10, 5: 30}
    rows = [["广告串编号", "播出日期", "时段", "客户", "版本", "长度（秒）", "计划条数", "实播条数", "刊例价（元/条）",
             "金额（元）", "客户联系人", "联系电话"]]
    k = 0
    missed = []
    for day in range(1, 31):                      # 每天同一条广告串里 1—3 个客户，同日相邻
        n = 1 + (day * 5 + 2) % 3
        for j in range(n):
            k += 1
            slot = SLOT[(day + j) % 5]
            sec = LEN[(day + j) % 6]
            cli = clients[(day * 3 + j) % len(clients)]
            plan = 1 + (day + j) % 3
            real = plan - 1 if (day, j) in ((7, 0), (14, 1), (23, 0)) else plan     # 三天各有一次漏播
            if real != plan:
                missed.append((day, cli))
            rate = RATE[slot][sec]
            r = k + 1
            rows.append(["AD-2026%02d%02d-%s%d" % (10, day, slot[0], j + 1), "2026-10-%02d" % day, slot, cli,
                         "%d 秒版" % sec, sec, plan, real, rate,
                         XlsxCell(rate * real, formula="H%d*I%d" % (r, r), style="thousands"),
                         contacts[(day * 3 + j) % len(clients)][0], contacts[(day * 3 + j) % len(clients)][1]])
    b = XlsxBuilder(dt=dt(10, 31, 17))
    b.add_sheet("插播统计", rows, freeze="A2")
    b.add_sheet("漏播补播", [["日期", "客户", "漏播条数", "处理"]] +
                [[m, c_, 1, "次日同时段补播 1 条，已与客户书面确认"] for m, c_ in missed])
    b.define_name("漏播率", "插播统计!$N$1", comment="实播 / 计划")
    b.properties(title="10月卫视广告编排与插播统计", creator="符嘉怡", company=ctx.ORG["full"],
                 keywords="广告;插播;" + MARK)
    vba = ("Attribute VB_Name = \"Module1\"\n"
           "' 统计漏播条数（虚构测试宏）\n"
           "Sub CountMissed()\n"
           "    Dim ws As Worksheet: Set ws = Worksheets(\"插播统计\")\n"
           "    ws.Range(\"N1\").Value = Application.WorksheetFunction.Sum(ws.Range(\"G2:G\" & ws.UsedRange.Rows.Count)) - _\n"
           "        Application.WorksheetFunction.Sum(ws.Range(\"H2:H\" & ws.UsedRange.Rows.Count))\n"
           "End Sub\n")
    art = b.build(macro=True, vba_module_code=vba)
    c.add(rel, art, fmt="xlsm",
          scenario="广告部符嘉怡 10 月底核对卫视广告实际插播情况、计算漏播补播金额的带宏工作簿，金额列带公式缓存值，"
                   "10 月 7 / 14 / 23 日各有一次漏播并安排次日补播",
          planted=[P("organization", cl, "插播统计 D 列") for cl in clients[:4]] +
                  [P("person", "符嘉怡", "文档属性 creator")] +
                  [P("phone", contacts[i][1], "插播统计 L 列") for i in range(4)] +
                  [P("person", contacts[i][0], "插播统计 K 列") for i in range(4)],
          risks=["bulk_pii_exposure"], features=["macro_flag", "doc_properties"])


def _host_guest_directory(c, ctx):
    rel = "行政部/主持人与嘉宾通讯录（2026年下半年）.xlsx"
    rng = c.rng(rel)
    rows = [["类别", "姓名", "所属栏目 / 单位", "手机", "邮箱", "常驻城市", "备注"]]
    pl = []
    hosts = [("主持人", "早安泱州"), ("主持人", "泱州新闻"), ("主持人", "临湖夜话"), ("主持人", "湖光十年"),
             ("主持人", "泱声之声 早高峰"), ("主持人", "中秋晚会")]
    for i in range(34):
        n = ids.person_name(rng)
        mob = ids.mobile(rng)
        if i < len(hosts):
            kind, org = hosts[i]
            mail = "host%02d@%s" % (i + 1, ctx.D)
        else:
            kind = "嘉宾"
            org = rng.choice(["泱州大学新闻学院", "临湖市非遗保护中心", "泱州交响乐团", "湖畔律师事务所", "泱州气象台",
                              "泱州马拉松组委会", "临湖美术馆"])
            mail = "guest%02d@guest.example.com" % i
        rows.append([kind, n, org, mob, mail, rng.choice(["泱州", "临湖", "省城"]), "可直播连线" if i % 3 else ""])
        if i < 14:
            pl += [P("person", n, "通讯录!B%d" % (i + 2)), P("phone", mob, "通讯录!D%d" % (i + 2)),
                   P("email", mail, "通讯录!E%d" % (i + 2))]
    for s in ctx.STAFF:
        if s["dept"] in ("节目制作部", "新闻中心"):
            rows.append(["工作人员", s["name"], s["dept"], s["mobile"], s["email"], "泱州", s["title"]])
    links = {"E%d" % (i + 2): ("mailto:" + rows[i + 1][4], "发邮件") for i in range(6)}
    share = "\\\\fs01.corp.yangsheng-media.example\\行政部\\嘉宾证件照\\"
    links["A%d" % (len(rows) + 2)] = (share, "嘉宾证件照目录")
    rows += [[""], ["嘉宾证件照（行政部共享）"]]
    b = XlsxBuilder(dt=dt(7, 3, 9))
    b.add_sheet("通讯录", rows, hyperlinks=links, freeze="C2")
    b.add_sheet("部门", [["部门", "代码", "负责人"]] + [[d["name"], d["code"], d["head"]] for d in ctx.DEPARTMENTS])
    b.properties(title="主持人与嘉宾通讯录", creator="时雨", company=ctx.ORG["full"], keywords="通讯录;嘉宾;" + MARK)
    art = b.build()
    pl += [P("department", d["name"], "部门!A%d" % (i + 2)) for i, d in enumerate(ctx.DEPARTMENTS)]
    pl += [P("url", share, "通讯录 末行超链接（UNC）")]
    c.add(rel, art, fmt="xlsx",
          scenario="行政部人事专员时雨 7 月更新、发给节目制作部和新闻中心的主持人与嘉宾通讯录，末行链接到嘉宾证件照共享目录",
          planted=pl, risks=["bulk_pii_exposure", "external_reference_honeytoken"],
          features=["unc_path", "doc_properties"])


def _payment_xls(c, ctx):
    rel = "财务/2025年度播出与传输设备采购付款明细.xls"
    rng = c.rng(rel)
    vend = [(ctx.VENDOR[k]["name"], ctx.VENDOR_ENTITY[k]["uscc"], ctx.VENDOR_ENTITY[k]["bank"])
            for k in ("凌波广电", "星衡传输", "墨渊软件")]
    rows = [["付款日期", "供应商", "信用代码", "供应商账号", "合同编号", "付款事由", "本次付款（元）", "制单"]]
    items = ["播出服务器维保", "字幕机升级", "IPTV 编码器", "上行功放维修", "传输监控软件授权", "媒资磁带", "非编工作站",
             "网闸维保", "切换台板卡", "监看墙显示单元"]
    for k in range(32):
        v = vend[k % 3]
        rows.append(["2025-%02d-%02d" % (1 + k // 3, 6 + (k % 3) * 8), v[0], v[1], v[2],
                     "YS-JS-2025-%03d" % (31 + k), items[k % len(items)], 18000 + rng.randrange(420000), "沙玲"])
    art = xls.xls_workbook(sheets=[{"name": "付款明细", "rows": rows, "bold_rows": [0], "col_widths": {1: 30, 3: 24}}],
                           title="2025年度播出与传输设备付款明细", author="沙玲", company=ctx.ORG["full"], dt=dt(1, 20, 10))
    pl = [P("uscc", v[1], "付款明细 C 列") for v in vend] + [P("bank_card", v[2], "付款明细 D 列") for v in vend]
    pl += [P("organization", v[0], "付款明细 B 列") for v in vend] + [P("person", "沙玲", "制单列")]
    c.add(rel, art, fmt="xls",
          scenario="年度审计组 1 月抽查播出与传输设备采购，沙玲从财务系统导出凌波、星衡、墨渊三家 2025 年的付款流水；财务系统只能导出 Excel 97 格式，表里有三家的信用代码和收款账号",
          planted=pl, risks=[], features=["doc_properties"])


def _duty_roster_et(c, ctx):
    rel = "播出部/2026年10月播出值班排班表.et"
    names = ["杜一鸣", "隋雨晴", "苗晨阳", "卜振华", "周岚"]
    rows = [["日期", "白班值机", "夜班值机", "技术值班", "带班领导"]]
    for d in range(1, 32):
        rows.append(["2026-10-%02d" % d, names[d % 3], names[(d + 1) % 3], "卜振华" if d % 2 else "乔一帆",
                     "周岚" if d <= 8 else names[3 + d % 2]])
    rows.append([""])
    rows.append(["主控机房：0739-6638002    集团值班：0739-6638001"])
    for n in names:
        p = ctx.person(n)
        rows.append([n, p["title"], p["mobile"]])
    art = xls.et_workbook(sheets=[{"name": "10月排班", "rows": rows, "bold_rows": [0]}], title="播出值班排班表",
                          author="隋雨晴", company=ctx.ORG["full"], dt=dt(9, 24, 15))
    pl = [P("phone", ctx.person(n)["mobile"], "10月排班 联系方式区") for n in names]
    pl += [P("person", n, "10月排班") for n in names[:3]] + [P("phone", "0739-6638002", "主控机房电话行")]
    c.add(rel, art, fmt="et",
          scenario="隋雨晴 9 月 24 日排好的 10 月播出值班表（WPS 表格 .et），国庆七天带班领导固定为周岚，表下面列着五个人的手机号，方便半夜换班时互相找人",
          planted=pl, risks=[], features=["doc_properties"])


def _spares_ods(c, ctx):
    rel = "传输部/卫星与IPTV备件库存（LibreOffice导出）.ods"
    rng = c.rng(rel)
    parts = ["上行功放模块", "编码调制器电源", "LNB 高频头", "波导馈线", "IPTV 编码板卡", "ASI 接口卡", "光模块 10G",
             "UPS 电池组", "频谱仪探头", "卫星接收机", "复用器风扇", "IP 网关"]
    rows = [["卫星与 IPTV 备件库存", "", "", "", "", ""], ["物料编码", "名称", "型号", "库存", "安全库存", "库位"]]
    for k in range(34):
        p = parts[k % len(parts)]
        rows.append(["CS-%05d" % (52000 + k * 9), p, "XH-%s-%02d" % ("PQRSTUVW"[k % 8], k), rng.randrange(0, 20),
                     2 + k % 4, "T%02d-%d" % (k % 10 + 1, k % 3 + 1)])
    rows.append(["说明：上行站机房门禁密码 9 月已改为 286419，备用钥匙在传输部包建国处。", "", "", "", "", ""])
    sheets = [{"name": "库存", "rows": rows, "merges": [(0, 0, 0, 5)]},
              {"name": "出库记录", "rows": [["日期", "物料编码", "数量", "领用人"],
                                         ["2026-09-18", "CS-52000", 1, "景浩"], ["2026-09-21", "CS-52036", 2, "寇志强"]],
               "hidden": True}]
    art = make_ods(sheets, title="卫星与IPTV备件库存", author="牧云", created=dt(9, 23, 16))
    c.add(rel, art, fmt="ods",
          scenario="牧云国庆前到上行站库房实盘后用 LibreOffice 更新的卫星与 IPTV 备件表，表尾顺手写了 9 月新改的上行站机房门禁密码，出库记录那页设成了隐藏",
          planted=[P("credential", "286419", "库存 表尾说明", "上行站机房门禁密码"),
                   P("person", "包建国", "库存 表尾说明"), P("person", "寇志强", "出库记录（隐藏表）")],
          risks=["plaintext_credential", "default_or_weak_password", "sensitive_hidden_content"],
          features=["merged_cells", "hidden_sheet", "doc_properties"])


def _topology_nodes(ctx):
    DV, S, N = ctx.DEVICES, ctx.SYS, ctx.NET
    nodes = [
        {"id": "inet", "label": "互联网出口\n%s" % N["internet"], "shape": "ellipse"},
        {"id": "fw", "label": "%s\n%s / %s" % (DV["fw_edge"]["name"], DV["fw_edge"]["ip"], DV["fw_edge"]["wan"]),
         "props": {"管理账号": "admin", "型号": "FGT100F"}},
        {"id": "push", "label": "推流入口\n%s" % DV["push"]["host"], "props": {"公网地址": DV["push"]["ip"]}},
        {"id": "core", "label": "%s\n%s" % (DV["core"]["name"], DV["core"]["ip"]), "props": {"SNMP": ctx.PW["snmp_rw"]}},
        {"id": "app", "label": "应用区\n%s" % N["app"], "shape": "zone"},
        {"id": "mam", "label": "媒资管理系统\n%s" % S["mam"]["ip"]},
        {"id": "gap", "label": "%s\n%s ↔ %s" % (DV["gap"]["name"], DV["gap"]["peer"], DV["gap"]["ip"])},
        {"id": "playsw", "label": "%s\n%s" % (DV["play_sw"]["name"], DV["play_sw"]["ip"])},
        {"id": "play", "label": "%s\n%s" % (S["play"]["host"], S["play"]["ip"])},
        {"id": "iptv", "label": "%s\n%s" % (S["iptv"]["host"], S["iptv"]["ip"])},
        {"id": "rtr", "label": "%s\n%s → 泱州有线" % (DV["trans_rtr"]["name"], DV["trans_rtr"]["wan"])},
    ]
    edges = [("inet", "fw"), ("fw", "push"), ("fw", "core"), ("core", "app"), ("core", "mam"), ("mam", "gap"),
             ("gap", "playsw"), ("playsw", "play"), ("core", "iptv"), ("iptv", "rtr")]
    return nodes, [{"source": a, "target": b, "arrow": a == "gap" or a == "mam"} for a, b in edges]


def _topology_vsdx(c, ctx):
    rel = "网络拓扑/泱声传媒播出与制作网络拓扑（2026版）.vsdx"
    nodes, edges = _topology_nodes(ctx)
    art = make_vsdx(nodes, edges, name="全网拓扑", title="泱声传媒播出与制作网络拓扑", author="柏青",
                    company=ctx.ORG["full"], created=dt(7, 8, 11))
    DV = ctx.DEVICES
    c.add(rel, art, fmt="vsdx",
          scenario="柏青 7 月 8 日把 6 月播控割接后的网络重新画进 Visio 交给等保测评机构，核心交换机那个形状的数据字段里记着 SNMP 写团体名，测评机构拿到的是同一个文件",
          planted=[P("credential", ctx.PW["snmp_rw"], "核心交换机形状数据 SNMP", "SNMP 读写团体名"),
                   P("ip", DV["fw_edge"]["wan"], "防火墙形状"), P("host", DV["push"]["host"], "推流入口形状"),
                   P("ip", DV["core"]["ip"], "核心交换机形状"), P("cidr", ctx.NET["internet"], "互联网出口形状"),
                   P("host", DV["core"]["name"], "核心交换机形状")],
          risks=["plaintext_credential"], features=["doc_properties"])


def _zones_drawio(c, ctx):
    rel = "网络拓扑/播出安全域划分示意.drawio"
    S, N = ctx.SYS, ctx.NET
    pages = [
        {"name": "安全域", "nodes": [
            {"id": "z1", "label": "播出网\n%s" % N["play"], "shape": "zone"},
            {"id": "z2", "label": "应用区\n%s" % N["app"], "shape": "zone"},
            {"id": "z3", "label": "非编制作网\n%s" % N["nle"], "shape": "zone"},
            {"id": "gap", "label": "单向导入网闸\n%s" % ctx.DEVICES["gap"]["ip"], "props": {"策略": "仅 MXF 文件摆渡"}},
            {"id": "nle", "label": "非编共享存储\n%s" % S["nle"]["ip"],
             "props": {"管理账号": S["nle"]["admin"], "管理口令": S["nle"]["pw"]}},
            {"id": "cg", "label": "字幕机\n10.91.10.51"}],
         "edges": [{"source": "z3", "target": "z2"}, {"source": "z2", "target": "gap", "arrow": True},
                   {"source": "gap", "target": "z1", "arrow": True}, {"source": "nle", "target": "z3", "dashed": True},
                   {"source": "cg", "target": "z1", "dashed": True}]},
        {"name": "信号输出", "nodes": [
            {"id": "sat", "label": "卫星上行\n%s" % S["sat"]["ip"]},
            {"id": "iptv", "label": "IPTV 组播\n%s" % N["mcast"]},
            {"id": "cdn", "label": "CDN 回源\n%s" % ctx.DEVICES["origin"]["host"], "shape": "ellipse"}],
         "edges": [{"source": "sat", "target": "iptv", "label": "同源信号"},
                   {"source": "iptv", "target": "cdn", "label": "转码后推流"}]},
    ]
    art = make_drawio(pages=pages, dt=dt(3, 20, 14))
    c.add(rel, art, fmt="drawio",
          scenario="技术中心柏青为等保整改画的播出安全域与信号输出示意图（draw.io 双页），非编存储节点属性里留了管理口令",
          planted=[P("credential", S["nle"]["pw"], "安全域页 非编共享存储节点属性", "非编共享存储管理口令"),
                   P("account", S["nle"]["admin"], "非编共享存储节点属性"),
                   P("cidr", N["play"], "安全域页"), P("ip", "10.91.10.51", "字幕机节点"),
                   P("host", ctx.DEVICES["origin"]["host"], "信号输出页")],
          risks=["plaintext_credential", "privileged_account_exposure"], features=[])
