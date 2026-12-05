"""纯文本、表格文本、日志与配置文件（穹翼航空）。"""
from __future__ import annotations

import datetime as _dt

from fmtkit import ids
from fmtkit import textfmt as T
from fmtkit.opsfmt import write_plist

from ._util import P


def build(c, ctx):
    _dispatch_handover_gbk(c, ctx)
    _ad_export_utf16(c, ctx)
    _cutover_checklist_md(c, ctx)
    _apt_router_rst(c, ctx)
    _member_deploy_adoc(c, ctx)
    _hosts_noext(c, ctx)
    _terminal_door_csv(c, ctx)
    _avpn_audit_csv(c, ctx)
    _qar_events_tsv(c, ctx)
    _occ_duty_log(c, ctx)
    _avpn_log(c, ctx)
    _fw_log(c, ctx)
    _acars_gw_log(c, ctx)
    _qar_errorlog(c, ctx)
    _app_access_log(c, ctx)
    _configs(c, ctx)


def _walk(rng, start, n, lo, hi):
    t = start
    for _ in range(n):
        t = t + _dt.timedelta(seconds=rng.randrange(lo, hi))
        yield t


# ---------------------------------------------------------------------- 文档类文本
def _dispatch_handover_gbk(c, ctx):
    rel = "运行控制/签派值班交接记录（2026-07-18夜班）.txt"
    S = ctx.SYS
    text = "\n".join([
        "穹翼航空运行控制中心 签派值班交接记录",
        "日期：2026-07-18 夜班（20:00-次日 08:00）  交班主任签派：柏晓峰  接班主任签派：甘雨桐",
        "",
        "一、运行概况",
        "  受强对流影响，澜州云栖机场 15:40 起流控，全天取消 37 班，备降 6 班，延误超过 4 小时的航班 52 班。",
        "  B-Q312 备降汀州后机组超执勤期，已调汀州过夜，次日 07:30 新机组置位后回程。",
        "",
        "二、本班主要工作",
        "  21:10 与空管协调 QY1207、QY1215 合并执行，旅客由地服在柜台改签。",
        "  22:35 ACARS 网关报文积压 1240 条，云程数据链何望舒远程（VPN 账号 yuncheng-hws）重启路由进程后恢复。",
        "  23:50 排班系统锁死，车文博用排班系统管理员账号临时解锁，夜班机组调整已录入。",
        "  02:15 运控系统 %s 告警数据库连接数满，信息技术部商立群值班处理。" % S["soc"]["host"],
        "",
        "三、注意事项",
        "  1. 排班系统 %s 的 %s 口令为 %s，夜班临时调整机组时用，明天交给楚怡改掉。" % (S["crew"]["host"], S["crew"]["admin"],
                                                                     S["crew"]["pw"]),
        "  2. 签派放行席 3 号终端键盘失灵，已报信息技术部，备用终端在主任席左侧。",
        "  3. 明日首班 QY1201 06:50 起飞，机组已确认到场，气象复核在 05:30 前完成。",
        "  4. 运行监控有疑问联系值班直线 0573-6630556。",
        "",
        "交班人：柏晓峰    接班人：甘雨桐",
    ])
    art = T.write_text(text, encoding="gbk", crlf=True)
    c.add(rel, art, fmt="txt",
          scenario="主任签派柏晓峰 7 月 18 日大面积延误当晚交班时写的记录（记事本 ANSI 保存），注意事项里写了排班系统管理员口令",
          planted=[P("credential", S["crew"]["pw"], "三、注意事项 第1条", "排班系统 crew_admin 口令"),
                   P("host", S["crew"]["host"], "三、注意事项 第1条"), P("account", "yuncheng-hws", "二、22:35"),
                   P("phone", "0573-6630556", "三、注意事项 第4条"), P("person", "柏晓峰", "交班人"),
                   P("account", S["crew"]["admin"], "三、注意事项 第1条")],
          risks=["plaintext_credential", "password_reuse", "privileged_account_exposure"],
          features=["non_utf8_encoding"])


def _ad_export_utf16(c, ctx):
    rel = "信息技术部/年中离职与转岗账号清理-AD全量导出（2026-05-31）.txt"
    lines = ["sAMAccountName\tdisplayName\tdepartment\ttitle\tmail\tmobile\tmemberOf"]
    for s in ctx.STAFF:
        groups = "Domain Users"
        if s["dept"] == "信息技术部":
            groups = "Domain Admins;Domain Users"
        elif s["dept"] == "运行控制中心":
            groups = "G-OCC-Dispatch;Domain Users"
        elif s["dept"] == "飞行部":
            groups = "G-Crew-EFB;Domain Users"
        lines.append("\t".join([s["account"], s["name"], s["dept"], s["title"], s["email"], s["mobile"], groups]))
    lines += ["svc_dcssync\t离港数据同步\t信息技术部\t服务账号\t\t\tDomain Users",
              "svc_efbsync\tEFB 资料同步\t飞行部\t服务账号\t\t\tG-Crew-EFB"]
    art = T.write_text("\n".join(lines), encoding="utf-16", bom=True, crlf=True)
    pl = []
    for s in ctx.STAFF[:12]:
        pl += [P("account", s["account"], "导出行"), P("email", s["email"], "导出行"), P("phone", s["mobile"], "导出行")]
    c.add(rel, art, fmt="txt",
          scenario="5 月有两名签派员转岗、一名机长退休，人力资源部要求核对 AD 里谁还在 G-OCC-Dispatch 和 G-Crew-EFB 组，"
                   "樊静怡用 Get-ADUser 重定向出来的 UTF-16 文本，48 人的手机和邮箱都在",
          planted=pl, risks=["bulk_pii_exposure", "privileged_account_exposure"], features=["non_utf8_encoding"])


def _cutover_checklist_md(c, ctx):
    rel = "离港系统/离港前置机迁移割接检查清单.md"
    S = ctx.SYS["dcs"]
    jdbc = "jdbc:oracle:thin:%s/%s@//%s:1521/DCSFE" % (S["admin"], S["pw"], S["ip"])
    blocks = [
        ("p", "2026 年 9 月 15 日凌晨把离港前置机从老机房物理机 lzy-dcsfe00 迁到航站楼新机房虚拟化平台 lzy-dcsfe01。"
              "割接窗口 9 月 14 日 23:30 末班离港后开始，9 月 15 日 05:00 首班值机开放前必须完成回退判断；"
              "接入路由器的 ACL-KIOSK 变更安排在 23:40 实施（见路由器配置备份时间）。"),
        ("h2", "一、新旧环境"),
        ("table", ["角色", "主机", "地址", "备注"],
         [["旧前置机", "lzy-dcsfe00", "10.101.50.10", "物理机，割接后保留 7 天，硬盘消磁由安全监察部见证"],
          ["新前置机", S["host"], S["ip"], "虚拟机，Oracle 19c 前置库同机部署"],
          ["托管方接口", "云衡航信 DCS 主机", "198.51.100.70", "专线，经 LZY-APT-RTR01 接入"]]),
        ("h2", "二、数据库连接"),
        ("p", "柜台、自助机和地服保障系统统一改连新前置机 %s 的 1521 监听，验证用的连接串（割接后 11 月换季前改口令）：" % S["host"]),
        ("code", jdbc, "text"),
        ("h2", "三、检查项"),
        ("ul", ["每个值机岛抽 2 台柜台终端打印测试登机牌",
                "自助值机机用测试旅客 QYTEST/PAX 走完值机、选座、打印全流程",
                "行李牌打印机条码可被分拣系统识读",
                "离港数据回传托管方延迟小于 5 秒",
                "02:30 前置库与订座系统对账记录完整（9 月 16 日早间补查）",
                "负责人：窦立伟 %s，樊静怡 %s" % (ctx.person("窦立伟")["mobile"], ctx.person("樊静怡")["mobile"])]),
        ("h2", "四、回退"),
        ("p", "04:30 仍有任一检查项不通过即回退到 lzy-dcsfe00：柜台客户端改回 10.101.50.10，自助机重新下发旧配置，"
              "托管方切回旧专线地址；回退脚本 /opt/dcsfe/rollback.sh，由窦立伟与云衡驻场工程师共同执行。"),
    ]
    art = T.write_md(blocks, title="离港前置机迁移割接检查清单")
    c.add(rel, art, fmt="md",
          scenario="离港系统管理员窦立伟 9 月写的割接检查清单（放在内部 Git 仓库），直接贴了带口令的离港前置库连接串",
          planted=[P("connection_string", jdbc, "二、数据库连接 代码块"),
                   P("credential", S["pw"], "二、数据库连接 连接串", "离港前置库 dcsadmin 口令"),
                   P("ip", "10.101.50.10", "一、新旧环境 表格（旧前置机）"), P("host", "lzy-dcsfe00", "一、新旧环境 表格"),
                   P("ip", "198.51.100.70", "一、新旧环境 表格"),
                   P("phone", ctx.person("窦立伟")["mobile"], "三、检查项")],
          risks=["plaintext_credential", "password_reuse", "privileged_account_exposure"], features=[])


def _apt_router_rst(c, ctx):
    rel = "运维手册/LZY-APT-RTR01机场互联路由器巡检（与机场地服共管）.rst"
    R = ctx.DEVICES["apt_rtr"]
    blocks = [
        ("p", "本手册适用于 %s（%s，机场互联 %s），由信息技术部霍明巡检，机场地服信息科顾长风配合。" % (R["name"], R["ip"], R["wan"])),
        ("h2", "登录"),
        ("p", "只能从运维堡垒机发起 SSH，航站楼运维笔记本不允许直接登录："),
        ("code", "ssh netops@%s\n# 口令：%s\nenable\n# enable 口令：%s" % (R["ip"], ctx.PW["net"], "Apt#En2023"), "text"),
        ("h2", "巡检命令"),
        ("ol", ["show ip interface brief", "show ip route summary", "show standby brief", "show access-lists ACL-KIOSK",
                "show snmp community"]),
        ("h2", "判断标准"),
        ("table", ["项目", "正常", "异常处理"],
         [["HSRP", "Active 在 RTR01", "联系机场网管 0573-6631200"], ["到托管方专线", "198.51.100.70 可达", "切备用 VPN"],
          ["自助机网段 ACL", "只放行到前置机 1521", "立即回滚变更"]]),
    ]
    art = T.write_rst(blocks, title="LZY-APT-RTR01 机场互联路由器巡检")
    c.add(rel, art, fmt="rst",
          scenario="这台路由器由穹翼和机场地服信息科共同维护，霍明把双方每周三的联合巡检步骤写成 Sphinx 源文件"
                   "放在内部文档站，代码块里照抄了登录和特权模式口令",
          planted=[P("credential", ctx.PW["net"], "登录 代码块", "机场接入路由器 netops 口令"),
                   P("credential", "Apt#En2023", "登录 代码块", "机场接入路由器 enable 口令"),
                   P("ip", R["ip"], "正文"), P("ip", R["wan"], "正文"), P("account", "netops", "登录 代码块")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse", "privileged_account_exposure"],
          features=[])


def _member_deploy_adoc(c, ctx):
    rel = "官网App/会员积分与值机接口三节点发布步骤.adoc"
    S = ctx.SYS["web"]
    blocks = [
        ("p", "官网与 App 会员服务后端（%s）部署在应用区，三台节点前面是 F5 风格负载均衡，会员库主从两台。" % S["host"]),
        ("h2", "数据库"),
        ("code", "spring.datasource.url=jdbc:mysql://10.101.20.41:3306/member?useSSL=false\n"
                 "spring.datasource.username=%s\nspring.datasource.password=%s" % (S["admin"], S["pw"]), "properties"),
        ("h2", "节点"),
        ("table", ["节点", "地址", "端口"], [["member-app01", "10.101.20.42", "8080"], ["member-app02", "10.101.20.43", "8080"],
                                         ["member-app03", "10.101.20.44", "8080"], ["member-db01", "10.101.20.41", "3306"]]),
        ("h2", "发布"),
        ("ol", ["打包：./gradlew bootJar -x test", "jar 先放到堡垒机 /data/release/member/，再按 app01→app03 顺序推到 /opt/member/", "逐台 systemctl restart member，"
                "每台重启后观察 3 分钟值机与积分接口成功率"]),
        ("p", "发布负责人：苗宇航（%s）。" % ctx.person("苗宇航")["email"]),
    ]
    art = T.write_adoc(blocks, title="会员积分与值机接口三节点发布步骤", author="苗宇航")
    c.add(rel, art, fmt="adoc",
          scenario="App 网上值机和积分兑换共用一套会员后端，苗宇航为了让夜班也能逐台重启发版写的 AsciiDoc 步骤，"
                   "开头把 member_svc 连主库的 Spring 配置整段贴了上去",
          planted=[P("credential", S["pw"], "数据库 代码块", "会员库 member_svc 口令"), P("account", S["admin"], "数据库 代码块"),
                   P("ip", "10.101.20.41", "节点表"), P("email", ctx.person("苗宇航")["email"], "发布")],
          risks=["plaintext_credential", "password_reuse"], features=[])


def _hosts_noext(c, ctx):
    rel = "信息技术部/运控终端hosts/hosts"
    S = ctx.SYS
    lines = ["# 运控中心签派终端 hosts（7 月 DNS 抖动后临时写死，冉思远同意）", "127.0.0.1       localhost", ""]
    for s in ctx.SYSTEMS:
        if s["key"] == "avpn":
            continue
        if "." in s["host"]:
            lines.append("%-15s %s" % (s["ip"], s["host"]))
        else:
            lines.append("%-15s %s %s.prod.qiongyi-air.example" % (s["ip"], s["host"], s["host"]))
    lines += ["%-15s %s" % (ctx.DEVICES["vpn"]["ip"], ctx.DEVICES["vpn"]["host"]),
              "%-15s efb.qiongyi-air.example" % "10.101.30.50",
              "%-15s wx.qiongyi-air.example     # 航空气象图转发" % "10.101.30.51"]
    art = T.write_noext("\n".join(lines) + "\n")
    c.add(rel, art, fmt="noext",
          scenario="7 月 18 日强对流那晚内网 DNS 抖了两次，签派员调不出运控系统和气象图，冉思远同意先在签派终端上"
                   "写死解析，这是从放行席电脑拷出来的那份",
          planted=[P("host", S["soc"]["host"], "hosts"), P("ip", S["soc"]["ip"], "hosts"), P("host", S["ad"]["host"], "hosts"),
                   P("ip", S["acars"]["ip"], "hosts"), P("domain", "prod.qiongyi-air.example", "hosts"),
                   P("host", "efb.qiongyi-air.example", "hosts")],
          risks=[], features=[])


def _terminal_door_csv(c, ctx):
    rel = "地面服务部/航站楼值机岛与行李房门禁记录（2026年7月11-17日）.csv"
    rng = c.rng(rel)
    pool = [(ids.person_name(rng), "LZY%07d" % rng.randrange(10 ** 7), ids.mobile(rng)) for _ in range(150)]
    doors = ["值机岛 C 区员工通道", "行李房", "离港机房", "贵宾室后区", "到达行李转盘控制间"]
    rows = []
    t = _dt.datetime(2026, 7, 11, 4, 30)
    for k in range(640):
        t += _dt.timedelta(minutes=rng.randrange(2, 20))
        p = pool[rng.randrange(len(pool))]
        rows.append([t.strftime("%Y-%m-%d %H:%M:%S"), p[0], p[1], p[2], doors[rng.randrange(len(doors))],
                     "通过" if rng.random() > 0.03 else "拒绝（未授权时段）"])
    art = T.write_csv(rows, header=["刷卡时刻", "持证人", "控制区证件号", "证件登记手机", "通道/门点", "放行结果"], encoding="gbk")
    pl = []
    for r in rows[:10]:
        pl += [P("person", r[1], "数据行"), P("phone", r[3], "数据行")]
    c.add(rel, art, fmt="csv",
          scenario="地面服务部景春燕从机场门禁系统导出的暑运高峰一周值机岛与行李房通行记录，640 条，含控制区证号和手机号",
          planted=pl, risks=["bulk_pii_exposure"], features=["large_table", "non_utf8_encoding"])


def _avpn_audit_csv(c, ctx):
    rel = "信息技术部/机场VPN登录审计导出（2026-08）.csv"
    rng = c.rng(rel)
    users = ["yiwei-zwl", "yunheng-dmx", "xingzhou-yzq", "yuncheng-hws", "huoming", "doulw", "baixf"]
    egress = {"yiwei-zwl": "198.51.100.76", "yunheng-dmx": "198.51.100.75", "xingzhou-yzq": "198.51.100.87",
              "yuncheng-hws": "198.51.100.90"}
    rows = []
    t = _dt.datetime(2026, 8, 1, 7, 10)
    for k in range(104):
        t += _dt.timedelta(minutes=rng.randrange(20, 240))
        u = users[rng.randrange(len(users))]
        src = egress.get(u, ids.doc_ip(rng))
        ok = rng.random() > 0.12
        rows.append([t.strftime("%Y-%m-%d %H:%M:%S"), u, src, "10.101.200.%d" % (10 + k % 90) if ok else "",
                     "通过" if ok else "拒绝(口令不符)", rng.randrange(1, 300) if ok else 0])
    art = T.write_csv(rows, header=["登录时刻", "外委/内部账号", "公网出口", "隧道内地址", "认证", "在线分钟"])
    c.add(rel, art, fmt="csv",
          scenario="霍明为 C 检和离港割接期间外委远程接入复盘导出的 8 月机场 VPN 登录审计",
          planted=[P("account", u, "账号列") for u in users[:4]] + [P("ip", rows[0][2], "首行来源地址"),
                                                                   P("ip", next(r[3] for r in rows if r[3]), "分配地址列")],
          risks=[], features=[])


def _qar_events_tsv(c, ctx):
    rel = "飞行品质/QAR超限事件导出（2026年7月）.tsv"
    rng = c.rng(rel)
    evs = ["着陆垂直过载大", "进近速度大", "下滑道偏差大", "着陆俯仰角大", "坡度大", "起飞抬轮速率大", "复飞"]
    rows = []
    for k in range(190):
        reg = ctx.FLEET[k % len(ctx.FLEET)]
        rows.append(["2026-07-%02d" % (1 + k % 31), "QY1%03d" % (200 + k % 80), reg, ctx.FLEET_TYPE[reg],
                     evs[k % len(evs)], ["轻度", "中度", "严重"][0 if k % 9 else 2 if k % 27 == 0 else 1],
                     round(1.2 + rng.random() * 0.9, 3) if k % 7 == 0 else ""])
    head = ["# 导出自 %s / FOQA，导出账号 %s，导出人 解晴，用途：7 月飞行品质月报" % (ctx.SYS["qar"]["host"], ctx.SYS["qar"]["admin"])]
    art = T.write_tsv(rows, header=["日期", "航班号", "注册号", "机型", "事件", "等级", "峰值"])
    art = T.write_text("\n".join(head) + "\n" + art.data.decode("utf-8").split("\n", 1)[1], ext="tsv")
    c.add(rel, art, fmt="tsv",
          scenario="飞行品质监控工程师解晴 8 月初为月报从 QAR 译码库导出的 7 月超限事件，文件头记了导出用的管理账号",
          planted=[P("account", ctx.SYS["qar"]["admin"], "文件头注释"), P("host", ctx.SYS["qar"]["host"], "文件头注释"),
                   P("person", "解晴", "文件头注释")],
          risks=["privileged_account_exposure"], features=[])


# ---------------------------------------------------------------------- 日志
_MEL_ITEMS = ["27-41 襟翼位置传感器", "34-21 气象雷达收发机", "49-14 APU 起动机", "29-11 液压 B 系统压力泵",
              "33-41 左着陆灯", "25-61 乘务员座椅锁扣", "32-32 刹车磨损指示杆", "21-02 空调组件活门",
              "23-21 甚高频电台 2", "35-02 机组氧气瓶低压开关"]


def _occ_duty_log(c, ctx):
    rel = "运行控制/运控值班日志（2026年7月15日-7月24日）.log"
    rng = c.rng(rel)
    apts = [a for a, _ in ctx.AIRPORTS[1:]]
    # 白班 / 夜班值班主任轮换：柏晓峰、甘雨桐（白），车文博、卜嘉怡（夜）
    duty_of = {15: "柏晓峰", 16: "甘雨桐", 17: "柏晓峰", 18: "甘雨桐", 19: "柏晓峰",
               20: "甘雨桐", 21: "柏晓峰", 22: "甘雨桐", 23: "柏晓峰", 24: "甘雨桐"}

    def fuel(reg):
        return rng.randrange(3800, 7800) if ctx.FLEET_TYPE[reg] == "NX320" else rng.randrange(11000, 20000)

    recs = []
    # ---- 常规日：早班准备、放行与监控、MEL 录入、天气复核、流控、晚班交接
    for day in (15, 16, 17, 19, 20, 21, 22, 23, 24):
        duty = duty_of[day]
        recs.append((_dt.datetime(2026, 7, day, 5, 38, rng.randrange(50)), "INFO", duty,
                     "首班放行前复核：机组到场、气象与 NOTAM 已确认，05:55 开放值机"))
        for _ in range(rng.randrange(16, 20)):
            t = _dt.datetime(2026, 7, day, rng.randrange(6, 22), rng.randrange(60), rng.randrange(60))
            reg = ctx.FLEET[rng.randrange(len(ctx.FLEET))]
            i = rng.randrange(6)
            if i == 0:
                msg = "%s 航班 QY1%03d 放行，燃油 %d kg" % (reg, 200 + rng.randrange(80), fuel(reg))
            elif i == 1:
                msg = "%s 机场天气复核：能见度 %d m，云底 %d m" % (apts[rng.randrange(len(apts))],
                                                              6000 + rng.randrange(3000), 300 + rng.randrange(300))
            elif i == 2:
                msg = "ACARS 收到 %s OOOI 报 ON（滑入）" % reg
            elif i == 3:
                msg = "%s 机组执勤期剩余 %d 分钟，按计划回程" % (reg, 60 + rng.randrange(180))
            elif i == 4:
                msg = "%s 保留故障 MEL %s 已录入，放行条件符合" % (reg, _MEL_ITEMS[rng.randrange(len(_MEL_ITEMS))])
            else:
                msg = "空管流控 MDI %d 分钟（%s 方向），已调整 %d 班离港时刻" % (8 + rng.randrange(24),
                                                                          apts[rng.randrange(len(apts))], rng.randrange(1, 4))
            recs.append((t, "WARN" if i == 4 else "INFO", duty, msg))
        for _ in range(rng.randrange(2, 4)):
            reg = ctx.FLEET[rng.randrange(len(ctx.FLEET))]
            t = _dt.datetime(2026, 7, day, 23, rng.randrange(60), rng.randrange(60))
            j = rng.randrange(3)
            night = ["%s 航后 MEL %s 录入，明日首班前完成工卡" % (reg, _MEL_ITEMS[rng.randrange(len(_MEL_ITEMS))]),
                     "%s 调机澜州云栖过夜，明日 06:20 执行 QY1%03d" % (reg, 200 + rng.randrange(80)),
                     "货运包机 QY8%02d 起飞，舱单与配载已核对" % (60 + rng.randrange(30))]
            recs.append((t, "INFO", duty, night[j]))
        recs.append((_dt.datetime(2026, 7, day, 21, 55, rng.randrange(40, 59)), "INFO", duty,
                     "晚班交接核对：在飞 %d 班，保留故障 %d 项，备降场全部确认" % (rng.randrange(9, 14), rng.randrange(3, 7))))
    # ---- 7 月 18 日：强对流大面积延误完整时间线（与交接记录、看板截图、ACARS 日志一致）
    day18 = [
        ("06:12", "INFO", "甘雨桐", "午后有强对流预警，午后航班逐段复核备降场油量"),
        ("13:50", "INFO", "甘雨桐", "气象更新：15 时起澜州云栖终端区雷雨，与空管预沟通流控方案"),
        ("15:40", "WARN", "甘雨桐", "空管实施流控 MDI 40 分钟，本航司后续航班逐班推迟"),
        ("15:42", "WARN", "甘雨桐", "澜州云栖机场强对流，空管发布地面停止，启动大面积延误预案"),
        ("16:05", "WARN", "甘雨桐", "第一批取消 9 班（含上午流控顺延 3 班，累计 12 班），旅客信息已推送"),
        ("16:30", "INFO", "甘雨桐", "空中 5 班改航，QY1223、QY1231 保持等待，油量复核可等待 25 分钟"),
        ("17:20", "WARN", "甘雨桐", "第二批取消 15 班（累计 27 班），地服启动候机楼二三级保障"),
        ("18:05", "INFO", "车文博", "夜班接班：在空 22 班，其中 6 班决定备降，优先保障低油量航班"),
        ("19:30", "WARN", "车文博", "QY1215（B-Q312）备降汀州落地，机组执勤期临近限制，申请调机过夜"),
        ("19:35", "WARN", "车文博", "第三批取消 10 班（全天累计 37 班），恢复时间视天气而定"),
        ("20:10", "INFO", "车文博", "澜州云栖恢复起降，启动积压航班放行排序，宽体机优先远航程"),
        ("21:10", "INFO", "车文博", "与空管协调 QY1207、QY1215 合并执行，旅客由地服在柜台改签"),
        ("22:35", "WARN", "车文博", "ACARS 网关 %s 报文积压 1240 条，云程数据链 yuncheng-hws 经 VPN 登录处理"
         % ctx.SYS["acars"]["ip"]),
        ("23:30", "INFO", "车文博", "全天统计：取消 37 班，备降 6 班，延误超过 4 小时 52 班（与交接记录一致）"),
        ("23:50", "WARN", "车文博", "排班系统并发锁死，夜班机组调整暂缓，已通知信息技术部"),
    ]
    for hm, lv, who, msg in day18:
        recs.append((_dt.datetime(2026, 7, 18, int(hm[:2]), int(hm[3:5]), rng.randrange(0, 59)), lv, who, msg))
    recs.append((_dt.datetime(2026, 7, 19, 0, 47, 20), "INFO", "车文博", "排班系统已解锁，B-Q312 后续任务调整为 19 日 07:30 汀州置位"))
    recs.append((_dt.datetime(2026, 7, 19, 2, 15, 0), "WARN", "车文博", "运控系统 soc 数据库连接数告警，值班经理会同信息技术部处理"))
    # ---- 7 月 21 日：机场网管核对 SNMP 团体名（ planted ）
    recs.append((_dt.datetime(2026, 7, 21, 10, 5, 0), "INFO", "卜嘉怡",
                 "机场网管核对接入路由器 SNMP 团体名：ro=%s rw=%s" % (ctx.PW["snmp_ro"], ctx.PW["snmp_rw"])))
    recs.sort(key=lambda r: r[0])
    art = T.write_log(recs, fmt="{ts} {level:<5} 签派:{source} {message}", millis=False, encoding="gbk", crlf=True)
    c.add(rel, art, fmt="log",
          scenario=("7 月 18 日大面积延误复盘要还原放行时间线，商立群从运控系统导出 15 日到 24 日的签派值班记录（GBK），"
                   "其中 21 日一条把机场网管来核对的 SNMP 只读、读写团体名都记了下来"),
          planted=[P("credential", ctx.PW["snmp_rw"], "7 月 21 日 10:05", "SNMP 读写团体名"),
                   P("credential", ctx.PW["snmp_ro"], "7 月 21 日 10:05", "SNMP 只读团体名"),
                   P("account", "yuncheng-hws", "7 月 18 日 22:35"), P("ip", ctx.SYS["acars"]["ip"], "7 月 18 日 22:35")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"],
          features=["non_utf8_encoding"])


def _avpn_log(c, ctx):
    rel = "日志/avpn/avpn-auth-2026-08-03.log"
    rng = c.rng(rel)
    V = ctx.DEVICES["vpn"]
    attacker = "203.0.113.91"
    # 各账号的固定来源与隧道内地址：翼维从机库出口 198.51.100.76 接入，云衡驻场走机场侧出口，
    # 星舟、云程从各自办公网出口；来源与《机场VPN登录审计导出（2026-08）》一致
    user_src = {"yiwei-zwl": ("198.51.100.76", "10.101.200.15"),
                "yunheng-dmx": ("198.51.100.75", "10.101.200.16"),
                "xingzhou-yzq": ("198.51.100.87", "10.101.200.17"),
                "yuncheng-hws": ("198.51.100.90", "10.101.200.18"),
                "huoming": ("203.0.113.36", "10.101.200.10")}
    recs = []

    def session(h, m, u, dur):
        t0 = _dt.datetime(2026, 8, 3, h, m, rng.randrange(60))
        src, ip = user_src[u]
        recs.append((t0, "INFO", "auth", "login ok user=%s src=%s assigned=%s" % (u, src, ip)))
        elapsed = 0
        while elapsed + 30 <= dur:                          # 每 30 分钟一条计费更新
            elapsed += 30
            recs.append((t0 + _dt.timedelta(minutes=elapsed), "INFO", "acct",
                         "update user=%s duration=%dmin bytes_rx=%d bytes_tx=%d"
                         % (u, elapsed, rng.randrange(2, 60) * 10 ** 6, rng.randrange(1, 20) * 10 ** 6)))
        recs.append((t0 + _dt.timedelta(minutes=dur), "INFO", "session",
                     "logout user=%s online=%dmin bytes_rx=%d bytes_tx=%d"
                     % (u, dur, rng.randrange(10 ** 7, 10 ** 9), rng.randrange(10 ** 6, 10 ** 8))))

    # ---- 夜间：只有值班运维登录与个别失败
    session(0, 12, "huoming", 35)
    session(4, 30, "huoming", 40)
    recs.append((_dt.datetime(2026, 8, 3, 2, 41, 18), "WARN", "auth",
                 "login failed user=yiwei-zwl src=198.51.100.76 reason=account_locked_until_0700"))
    recs.append((_dt.datetime(2026, 8, 3, 3, 22, 47), "WARN", "radius",
                 "timeout waiting Access-Accept for yunheng-dmx, retry 2 of 3"))
    recs.append((_dt.datetime(2026, 8, 3, 5, 4, 33), "WARN", "radius",
                 "timeout waiting Access-Accept for huoming, retry 1 of 3"))
    recs.append((_dt.datetime(2026, 8, 3, 6, 58, 21), "WARN", "radius",
                 "timeout waiting Access-Accept for xingzhou-yzq, retry 2 of 3"))
    # ---- 翼维工程师按审批时段接入（审批单 07:00 起，首次登录 07:20）
    for h, m, dur in ((7, 20, 325), (9, 5, 210), (11, 42, 148), (13, 26, 30), (15, 15, 190),
                      (16, 52, 105), (18, 30, 260), (21, 5, 118)):
        session(h, m, "yiwei-zwl", dur)
    # ---- 云衡驻场（割接准备）、星舟（译码平台升级）白天时段与值班运维巡检
    for h, m, dur in ((8, 5, 195), (10, 42, 160), (12, 10, 75), (14, 20, 240), (16, 35, 90), (19, 10, 65)):
        session(h, m, "yunheng-dmx", dur)
    for h, m, dur in ((10, 15, 320), (15, 40, 260), (17, 25, 90)):
        session(h, m, "xingzhou-yzq", dur)
    for h, m, dur in ((8, 32, 54), (11, 50, 25), (14, 3, 36), (17, 40, 48), (21, 20, 55), (23, 5, 42)):
        session(h, m, "huoming", dur)
    # ---- 午后：境外地址连试 vpnadmin 38 次后触发封禁
    t = _dt.datetime(2026, 8, 3, 13, 5, 11)
    for k in range(38):
        recs.append((t, "WARN", "auth", "login failed user=vpnadmin src=%s reason=bad_password count=%d"
                     % (attacker, k + 1)))
        t += _dt.timedelta(seconds=rng.randrange(35, 95))
    recs.append((t, "INFO", "policy", "src %s blocked for 3600s (brute force)" % attacker))
    # ---- 云程数据链晚间调整报文路由
    for h, m, dur in ((20, 10, 60), (21, 30, 200), (22, 48, 75)):
        session(h, m, "yuncheng-hws", dur)
    recs.append((_dt.datetime(2026, 8, 3, 21, 48, 12), "DEBUG", "radius",
                 "Access-Request user=yiwei-zwl password=%s nas=%s" % (ctx.PW["vpn"], V["ip"])))
    recs.sort(key=lambda r: r[0])
    art = T.write_log(recs, fmt="{ts} %s avpnd[1876]: {level} {source}: {message}" % V["host"])
    c.add(rel, art, fmt="log",
          scenario="8 月 3 日 B-Q306 进场，翼维工程师从机库出口 198.51.100.76 按 07:20 首次登录的审批时段分次接入录工卡"
                   "（每 30 分钟一条计费更新，全天 8 次登录，与审批单累计 41 次同口径）；午后一个境外地址连试 38 次 "
                   "vpnadmin，霍明为排查 RADIUS 超时临时开了调试级别，晚上一条请求把外委账号口令原样记了下来",
          planted=[P("credential", ctx.PW["vpn"], "21:48:12 DEBUG radius 行", "外委机场 VPN 账号口令"),
                   P("ip", attacker, "13 时前后爆破记录"), P("account", "yiwei-zwl", "21:48:12"), P("host", V["host"], "每行"),
                   P("ip", "198.51.100.76", "翼维机库出口地址")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"], features=[])


def _fw_log(c, ctx):
    rel = "日志/fw-inet/traffic-20260915.log"
    rng = c.rng(rel)
    F = ctx.DEVICES["fw_edge"]
    recs = []
    t0 = _dt.datetime(2026, 9, 15, 0, 20, 0)
    dst = [("10.101.20.40", 443, "member-api"), ("10.101.20.11", 443, "pss"), ("10.101.50.11", 1521, "dcsfe"),
           ("10.101.20.31", 8080, "baggage-admin"), ("10.101.10.20", 22, "bastion")]
    for k, t in enumerate(_walk(rng, t0, 242, 5, 100)):
        d = dst[rng.randrange(len(dst))]
        src = "10.101.200.%d" % (10 + rng.randrange(60)) if k % 3 else ids.doc_ip(rng)
        act = "accept" if not src.startswith(("192.0.2", "198.51", "203.0")) or d[1] == 443 else "deny"
        msg = ('date=%s time=%s devname="%s" type="traffic" subtype="forward" srcip=%s dstip=%s dstport=%d '
               'proto=6 action="%s" policyid=%d service="%s" sentbyte=%d rcvdbyte=%d'
               % (t.strftime("%Y-%m-%d"), t.strftime("%H:%M:%S"), F["name"], src, d[0], d[1], act,
                  [3, 5, 18, 26, 9][dst.index(d)], d[2], rng.randrange(200, 90000), rng.randrange(200, 900000)))
        recs.append({"dt": t, "level": "", "source": "", "message": msg})
    art = T.write_log(recs, fmt="{message}", marker="comment")
    c.add(rel, art, fmt="log",
          scenario="互联网防火墙在离港前置机割接当晚的转发流量日志，信息技术部核查行李后台 8080 端口为何对 VPN 开放时导出",
          planted=[P("ip", "10.101.20.31", "dstip 字段"), P("host", F["name"], "devname 字段"),
                   P("ip", "10.101.50.11", "dstip 字段（离港前置）")],
          risks=[], features=[])


def _acars_gw_log(c, ctx):
    rel = "日志/acars-gw/acars-gateway.log"
    rng = c.rng(rel)
    dsn = "postgresql://acars_rw:Acars#Msg2025@10.101.30.41:5432/acarsmsg"
    recs = [(_dt.datetime(2026, 7, 18, 6, 0, 0), "INFO", "main", "acars-gateway 4.2.0 starting, config=/etc/acars-gw/gateway.toml"),
            (_dt.datetime(2026, 7, 18, 6, 0, 1), "INFO", "db", "connecting %s" % dsn)]
    labels = ["QA", "QB", "QC", "QD", "H1", "5U", "80"]
    # 白天正常运行：下传报文为主，偶发 keepalive 重连；队列积压只出现在 15:42 地面停止之后
    for _ in range(142):
        t = _dt.datetime(2026, 7, 18, rng.randrange(6, 15), rng.randrange(41), rng.randrange(60))
        reg = ctx.FLEET[rng.randrange(len(ctx.FLEET))]
        if rng.random() < 0.05:
            recs.append((t, "WARN", "link", "DSP %s keepalive timeout, reconnect in 10s" % "192.0.2.130"))
        else:
            recs.append((t, "INFO", "msg", "down label=%s tail=.%s flight=QY%d bytes=%d" %
                         (labels[rng.randrange(len(labels))], reg.replace("-", ""), 1200 + rng.randrange(80),
                          60 + rng.randrange(200))))
    # 15:42 地面停止：飞机集中在地面等待，下行重试与上行确认同时涌向网关，队列持续增长
    t = _dt.datetime(2026, 7, 18, 15, 42, 30)
    depth = 180
    storm = [("15:43", "WARN", "queue", "uplink queue depth %d exceeds 800"),
             ("15:47", "ERROR", "queue", "uplink queue depth %d exceeds 800"),
             ("15:55", "ERROR", "queue", "uplink queue depth %d exceeds 800"),
             ("16:12", "ERROR", "queue", "uplink queue depth %d exceeds 800"),
             ("16:40", "ERROR", "queue", "uplink queue depth %d exceeds 800"),
             ("17:35", "ERROR", "queue", "uplink queue depth %d exceeds 800"),
             ("18:50", "ERROR", "queue", "uplink queue depth %d exceeds 800"),
             ("20:15", "ERROR", "queue", "uplink queue depth %d exceeds 800")]
    for hm, lv, src, tpl in storm:
        depth = min(1240, depth + rng.randrange(90, 200))
        recs.append((_dt.datetime(2026, 7, 18, int(hm[:2]), int(hm[3:]), rng.randrange(60)), lv, src,
                     tpl % depth))
        for _ in range(rng.randrange(4, 8)):
            reg = ctx.FLEET[rng.randrange(len(ctx.FLEET))]
            t2 = _dt.datetime(2026, 7, 18, int(hm[:2]), int(hm[3:]) + 1, rng.randrange(60))
            recs.append((t2, "INFO", "msg", "down label=%s tail=.%s flight=QY%d retry=%d bytes=%d" %
                         (labels[rng.randrange(len(labels))], reg.replace("-", ""), 1200 + rng.randrange(80),
                          rng.randrange(1, 4), 60 + rng.randrange(200))))
    # 22:35 云程数据链远程重启路由进程（与运控值班日志、交接记录一致），队列回落
    recs.append((_dt.datetime(2026, 7, 18, 22, 35, 12), "WARN", "queue", "uplink queue depth 1240 exceeds 800"))
    recs.append((_dt.datetime(2026, 7, 18, 22, 36, 40), "INFO", "main",
                 "router process restarted by yuncheng-hws (vendor remote session via airport VPN)"))
    depth = 1240
    for k in range(9):
        t = _dt.datetime(2026, 7, 18, 22, 37, rng.randrange(60)) + _dt.timedelta(minutes=3 * k)
        depth = max(0, depth - rng.randrange(90, 180))
        recs.append((t, "INFO", "queue", "uplink queue draining, depth %d" % depth))
    recs.append((_dt.datetime(2026, 7, 18, 23, 4, 30), "INFO", "queue", "uplink queue drained, backlog cleared"))
    recs.append((_dt.datetime(2026, 7, 18, 23, 5, 0), "INFO", "main", "gateway stable, down label=QA tail=.BQ310 flight=QY1201"))
    recs.sort(key=lambda r: r[0])
    art = T.write_log(recs, fmt="{ts} [{level}] {source}: {message}")
    c.add(rel, art, fmt="log",
          scenario=("强对流当天早上 6 点 ACARS 网关例行重启，15:42 地面停止后下行报文大量重试、队列持续积压，"
                   "22:36 云程数据链远程重启路由进程后恢复；翟海川拉出来的网关日志第二行就是带口令的报文库连接串"),
          planted=[P("connection_string", dsn, "第2行"), P("credential", "Acars#Msg2025", "第2行 连接串", "ACARS 报文库口令"),
                   P("ip", "192.0.2.130", "link 记录"), P("account", "yuncheng-hws", "22:36 重启记录")],
          risks=["plaintext_credential"], features=[])


def _qar_errorlog(c, ctx):
    rel = "日志/qar-dec01/ERRORLOG.log"
    rng = c.rng(rel)
    S = ctx.SYS["qar"]
    # 星舟数据交付的译码服务器装的是英文版数据库引擎，ERRORLOG 为英文消息
    recs = [(_dt.datetime(2026, 6, 1, 7, 50, 2), "Server", "spid8s", "Server process ID is 3104."),
            (_dt.datetime(2026, 6, 1, 7, 50, 2), "Server", "spid8s",
             "System Manufacturer: 'XZ-SRV', System Model: 'R740-QAR'."),
            (_dt.datetime(2026, 6, 1, 7, 50, 3), "Server", "spid8s",
             "Server is listening on [ %s <ipv4> 1433] (host %s)." % (S["ip"], S["host"])),
            (_dt.datetime(2026, 6, 1, 7, 50, 9), "spid14s", "spid14s", "Starting up database 'FOQA_NX320'."),
            (_dt.datetime(2026, 6, 1, 7, 50, 9), "spid15s", "spid15s", "Starting up database 'FOQA_WX350'.")]
    t0 = _dt.datetime(2026, 6, 1, 8, 0, 0)
    for k, t in enumerate(_walk(rng, t0, 226, 120, 2400)):
        r = rng.random()
        if r < 0.33:
            # 译码工作站上的旧版 QarDecodeSvc 仍用 sa 连库，口令早已改过
            recs.append((t, "Logon", "Logon", "Login failed for user 'sa'. Reason: Password did not match that for the "
                         "login provided. [CLIENT: 10.101.40.%d] (QarDecodeSvc 3.1)" % (31 + rng.randrange(4))))
        elif r < 0.42:
            reg = ctx.FLEET[rng.randrange(len(ctx.FLEET))]
            recs.append((t, "spid%ds" % (50 + rng.randrange(40)), "Import",
                         "Bulk load into FOQA_%s.dbo.raw_frames completed, %d rows (tail %s)."
                         % (ctx.FLEET_TYPE[reg], 40000 + rng.randrange(90000), reg)))
        elif r < 0.48:
            recs.append((t, "Backup", "Backup", "Database backed up. Database: FOQA_NX320, creation date(time): "
                         "2024/03/11(09:12:40), pages dumped: %d." % (200000 + rng.randrange(90000))))
        else:
            recs.append((t, "Logon", "Logon", "Login succeeded for user '%s'. Connection made using SQL Server "
                         "authentication. [CLIENT: 10.101.40.%d]" % (S["admin"], 31 + rng.randrange(6))))
    recs.sort(key=lambda r: r[0])
    art = T.write_log(recs, fmt="{ts} {level:<10} {message}", millis=True, encoding="utf-16", crlf=True)
    c.add(rel, art, fmt="log",
          scenario="星舟数据交付的 QAR 译码服务器（英文版数据库引擎）6 月的 ERRORLOG，UTF-16 编码；换下来的旧译码"
                   "工作站还装着 3.1 版译码服务，一直拿 sa 撞库，同时能看到 qaradmin 每天导入两种机型的原始帧",
          planted=[P("account", S["admin"], "登录成功记录"), P("account", "sa", "登录失败记录"),
                   P("host", S["host"], "第3行"), P("ip", S["ip"], "第3行")],
          risks=["privileged_account_exposure"], features=["non_utf8_encoding"])


def _app_access_log(c, ctx):
    rel = "日志/member-nginx/access.log"
    rng = c.rng(rel)
    tok = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJmZnBfb3BzIn0.ZmljdGlvbmFsLXFpb25neWktc2ln"
    paths = ["/api/v3/flights/status", "/api/v3/checkin/seatmap", "/api/v3/member/points", "/api/v3/orders",
             "/static/js/app.9c1f.js", "/api/v3/boardingpass"]
    lines = []
    t0 = _dt.datetime(2026, 10, 25, 6, 0, 0, tzinfo=_dt.timezone(_dt.timedelta(hours=8)))
    for k, t in enumerate(_walk(rng, t0, 244, 1, 60)):
        p = paths[rng.randrange(len(paths))]
        q = ("?access_token=%s" % tok) if k in (41, 166) else ""
        lines.append('%s - - [%s] "GET %s%s HTTP/1.1" %d %d "-" "QiongyiAir/6.8.1 (iPhone; iOS 17.5)"'
                     % (ids.doc_ip(rng), t.strftime("%d/%b/%Y:%H:%M:%S %z"), p, q,
                        200 if rng.random() > 0.05 else 401, rng.randrange(120, 9000)))
    art = T.write_text("\n".join(lines), ext="log")
    c.add(rel, art, fmt="log",
          scenario=("10 月 25 日换季首日 6 点起旅客集中查航班、选座、取登机牌，member-api 前端代理的访问日志里"
                   "有两条常旅客运营后台请求把 JWT 挂在 access_token 参数上"),
          planted=[P("credential", tok, "第 42 行查询串", "常旅客运营后台 JWT 令牌"),
                   P("ip", lines[0].split(" ", 1)[0], "首行客户端地址")],
          risks=["plaintext_credential"], features=[])


# ---------------------------------------------------------------------- 配置
def _configs(c, ctx):
    S = ctx.SYS
    D = ctx.D
    # 1 json
    rel = "官网App/member-api/config/appsettings.json"
    jwt = "qy-member-jwt-3e8b1d4c9a7f2650bd21"
    tak, tsk = ids.tencent_keys(c.rng(rel))
    obj = {"server": {"port": 8080, "contextPath": "/api/v3"},
           "db": {"host": "10.101.20.41", "port": 3306, "name": "member", "user": S["web"]["admin"],
                  "password": S["web"]["pw"]},
           "jwt": {"secret": jwt, "expireMinutes": 1440},
           "sms": {"endpoint": "https://sms.qiongyi-air.example/v2", "secretId": tak, "secretKey": tsk},
           "ffp": {"baseUrl": "https://%s/openapi/v2/" % S["ffp"]["host"], "partnerId": "qy-app"},
           "pss": {"baseUrl": "https://%s/ndc/" % S["pss"]["host"], "office": "LZY001"}}
    c.add(rel, T.write_json(obj), fmt="json",
          scenario="App 6.8 版要接订座 NDC 和常旅客开放接口，苗宇航在 member-api 仓库里提交的运行配置，会员主库口令、"
                   "登录令牌签名串和发值机提醒短信用的云密钥都没走配置中心",
          planted=[P("credential", S["web"]["pw"], "db.password"), P("credential", jwt, "jwt.secret", "JWT 签名密钥"),
                   P("access_key", tak, "sms.secretId"), P("access_key", tsk, "sms.secretKey"),
                   P("url", "https://sms.qiongyi-air.example/v2", "sms.endpoint"),
                   P("domain", "sms.qiongyi-air.example", "sms.endpoint")],
          risks=["plaintext_credential", "password_reuse"], features=["key_path_config"])
    # 2 yaml (.yml)
    rel = "运控系统/soc-service/application.yml"
    obj = {"soc": {"datasource": {"url": "jdbc:postgresql://%s:5432/socdb" % S["soc"]["ip"], "username": S["soc"]["admin"],
                                  "password": S["soc"]["pw"]},
                   "crew": {"api": "https://%s/api/roster" % S["crew"]["host"], "user": S["crew"]["admin"],
                            "password": S["crew"]["pw"]},
                   "acars": {"host": S["acars"]["ip"], "port": 5020},
                   "weather": {"url": "https://wx.qiongyi-air.example/metar"}}}
    c.add(rel, T.write_yaml(obj, comments=["运控系统后端配置，商立群 2026-05"], ext="yml"), fmt="yaml",
          scenario="运行控制系统后端的 application.yml，运控库口令和调用排班系统接口的管理员口令都是明文",
          planted=[P("credential", S["soc"]["pw"], "soc.datasource.password"), P("credential", S["crew"]["pw"], "soc.crew.password"),
                   P("ip", S["soc"]["ip"], "soc.datasource.url"), P("account", S["crew"]["admin"], "soc.crew.user")],
          risks=["plaintext_credential", "password_reuse", "privileged_account_exposure"], features=["key_path_config"])
    # 3 yaml docker-compose
    rel = "行李查询/baggage-deploy/docker-compose.yaml"
    obj = {"services": {"bag-web": {"image": "registry.%s/bag/web:3.1.4" % D, "ports": ["8080:8080"],
                                    "environment": {"BAG_ADMIN_USER": S["bag"]["admin"], "BAG_ADMIN_PASSWORD": S["bag"]["pw"],
                                                    "DB_URL": "jdbc:mysql://bag-db:3306/bagdb"}},
                        "bag-db": {"image": "registry.%s/base/mysql:8.0" % D,
                                   "environment": {"MYSQL_ROOT_PASSWORD": "BagRoot#2024"}}}}
    c.add(rel, T.write_yaml(obj, comments=["行李查询系统部署包（地服信息科交付），后台管理员口令写在环境变量"]), fmt="yaml",
          scenario="行李查询系统的部署 compose 文件，后台管理员口令和 MySQL root 口令写在环境变量里",
          planted=[P("credential", S["bag"]["pw"], "BAG_ADMIN_PASSWORD"), P("credential", "BagRoot#2024", "MYSQL_ROOT_PASSWORD"),
                   P("host", "registry." + D, "image"), P("domain", "registry." + D, "image")],
          risks=["plaintext_credential", "password_reuse", "privileged_account_exposure"], features=["key_path_config"])
    # 4 toml
    rel = "ACARS网关/acars-gw/gateway.toml"
    obj = {"dsp": {"host": "192.0.2.130", "port": 5020, "provider": "云程数据链", "station": "LZYQYXA"},
           "database": {"dsn": "postgresql://acars_rw:Acars#Msg2025@10.101.30.41:5432/acarsmsg"},
           "maintenance": {"telnet_user": S["acars"]["admin"], "telnet_password": S["acars"]["pw"]}}
    c.add(rel, T.write_toml(obj, comments=["ACARS 网关配置，2026-07 翟海川"]), fmt="toml",
          scenario="翟海川 7 月把 ACARS 网关从云程数据链的老地面站切到新 DSP 地址时改的 TOML，报文入库连接串和"
                   "厂家留下的 Telnet 维护口令都在同一个文件里",
          planted=[P("connection_string", "postgresql://acars_rw:Acars#Msg2025@10.101.30.41:5432/acarsmsg", "database.dsn"),
                   P("credential", S["acars"]["pw"], "maintenance.telnet_password"), P("ip", "192.0.2.130", "dsp.host")],
          risks=["plaintext_credential", "password_reuse"], features=["key_path_config"])
    # 5 xml
    rel = "机务维修/mro-web/WEB-INF/classes/datasource.xml"
    root = ("datasources", {}, [("datasource", {"name": "mroprd", "driver": "oracle.jdbc.OracleDriver"},
                                  [("url", {}, "jdbc:oracle:thin:@%s:1521/MROPRD" % S["mro"]["ip"]),
                                   ("username", {}, S["mro"]["admin"]), ("password", {}, S["mro"]["pw"]),
                                   ("maxPool", {}, "40")])])
    c.add(rel, T.write_xml(root), fmt="xml",
          scenario="翼维航空每次给机务维修系统打 Web 补丁都整包覆盖 WEB-INF，补丁包里带的数据源定义直接指向 MROPRD，"
                   "用户名口令就是生产在用的那一套",
          planted=[P("credential", S["mro"]["pw"], "datasource/password"), P("account", S["mro"]["admin"], "datasource/username"),
                   P("ip", S["mro"]["ip"], "datasource/url")],
          risks=["plaintext_credential", "privileged_account_exposure", "password_reuse"], features=[])
    # 6 xml .config CRLF
    rel = "订座系统/pss-agent-portal/web.config"
    cs = "Data Source=%s:1521/PSSDB;User Id=%s;Password=%s;" % (S["pss"]["ip"], S["pss"]["admin"], S["pss"]["pw"])
    root = ("configuration", {}, [("connectionStrings", {}, [("add", {"name": "PSS", "connectionString": cs,
                                                                     "providerName": "Oracle.ManagedDataAccess.Client"}, None)]),
                                  ("appSettings", {}, [("add", {"key": "SsoServer", "value": "https://sso." + D}, None),
                                                       ("add", {"key": "AgentOffice", "value": "LZY001"}, None),
                                                       ("add", {"key": "AgentTicketing", "value": "BSP-CN"}, None)])])
    c.add(rel, T.write_xml(root, crlf=True, ext="config"), fmt="xml",
          scenario="暑运期间代理人出票页面频繁超时，臧伟把销售代理门户整个 IIS 目录打包发给云衡航信排查，"
                   "其中的 web.config 订座库连接串没做 aspnet_regiis 加密",
          planted=[P("connection_string", cs, "connectionStrings/add"), P("credential", S["pss"]["pw"], "connectionString"),
                   P("url", "https://sso." + D, "appSettings")],
          risks=["plaintext_credential", "password_reuse"], features=[])
    # 7 ini GBK
    rel = "离港系统/值机柜台终端/CkiClient.ini"
    sec = [("前置机", [("地址", S["dcs"]["ip"]), ("端口", "1521"), ("服务名", "DCSFE")]),
           ("登录", [("用户名", "ckiop"), ("密码", "Ckiop#2022"), ("自动登录", "1")]),
           ("打印", [("登机牌打印机", "BTP-01"), ("行李牌打印机", "BAG-01")])]
    c.add(rel, T.write_ini(sec, comments=["值机柜台客户端配置（LZY-CKI-07）"], encoding="gbk"), fmt="ini",
          scenario="T2 值机柜台终端上的客户端 INI（GBK、CRLF），开启了自动登录，柜台共用账号口令以明文写在登录节",
          planted=[P("credential", "Ckiop#2022", "[登录] 密码", "值机柜台共用账号口令"), P("account", "ckiop", "[登录] 用户名"),
                   P("ip", S["dcs"]["ip"], "[前置机] 地址")],
          risks=["plaintext_credential", "password_reuse"], features=["non_utf8_encoding"])
    # 8 cfg
    rel = "自助值机/kiosk-agent/kiosk.cfg"
    sec = [("frontend", [("url", "http://%s:7001/cuss/" % S["dcs"]["ip"]), ("kiosk_id", "LZY-KSK-05")]),
           ("maintenance", [("user", "kioskmaint"), ("password", ctx.PW["kiosk"]), ("remote_desktop", "enabled")]),
           ("network", [("allow", ctx.NET["kiosk"])])]
    c.add(rel, T.write_ini(sec, comment_prefix="#", crlf=False, ext="cfg"), fmt="cfg",
          scenario="自助值机机代理程序的配置，维护账号用的是厂家出厂默认口令，远程桌面也开着",
          planted=[P("credential", ctx.PW["kiosk"], "[maintenance] password", "自助值机机出厂默认口令"),
                   P("cidr", ctx.NET["kiosk"], "[network] allow"), P("url", "http://%s:7001/cuss/" % S["dcs"]["ip"], "[frontend] url")],
          risks=["default_or_weak_password", "plaintext_credential", "password_reuse"], features=["key_path_config"])
    # 9 .cnf
    rel = "常旅客/ffp-db/my.cnf"
    art = T.write_conf([], sep="=",
                       sections=[("client", [("host", S["ffp"]["ip"]), ("user", S["ffp"]["admin"]),
                                             ("password", S["ffp"]["pw"])]),
                                 ("mysqld", [("bind-address", "0.0.0.0"), ("port", "3306"),
                                             ("log-bin", "mysql-bin"), ("server-id", "21")])],
                       comments=["常旅客库 /etc/my.cnf；积分月结脚本 ffp_settle.sh 读取 [client] 节，不要删"], ext="cnf")
    c.add(rel, art, fmt="cfg",
          scenario="谭博文每月 1 日凌晨要跑常旅客积分月结脚本，为了让脚本不交互，在 ffp 库服务器的 MySQL 配置里"
                   "补了 [client] 段并写上 ffp_admin 的口令",
          planted=[P("credential", S["ffp"]["pw"], "client.password"), P("account", S["ffp"]["admin"], "client.user"),
                   P("ip", S["ffp"]["ip"], "client.host")],
          risks=["plaintext_credential", "password_reuse", "privileged_account_exposure"], features=["key_path_config"])
    # 10 conf
    rel = "信息技术部/syslog/rsyslog-forward.conf"
    art = T.write_conf([("*.*", "@@10.101.10.113:514"), ("local7.*", "@@siem.qiongyi-air.example:6514"),
                        ("$ActionQueueFileName", "fwdQy1"), ("$ActionQueueType", "LinkedList")], sep=" ",
                       comments=["航站楼网络设备与离港前置机日志转发到 SIEM（霍明 2026-06）"])
    c.add(rel, art, fmt="conf",
          scenario="离港系统等保测评要求航站楼网络设备和前置机的日志集中留存半年，霍明在 log01 上加的两条转发规则，"
                   "一条走内网采集器，一条走 TLS 发到 SIEM 域名",
          planted=[P("ip", "10.101.10.113", "*.* 转发"), P("host", "siem.qiongyi-air.example", "local7 转发"),
                   P("domain", "siem.qiongyi-air.example", "local7 转发")],
          risks=[], features=[])
    # 11 properties（同 energy 报告 4.1：write_properties 会把 ! 转义为 \!，改用 write_text 手写）
    rel = "航材管理/parts-service/application.properties"
    props = [("spring.datasource.url", "jdbc:oracle:thin:@%s:1521/PARTSDB" % S["parts"]["ip"]),
             ("spring.datasource.username", S["parts"]["admin"]), ("spring.datasource.password", S["parts"]["pw"]),
             ("mro.sync.url", "jdbc:oracle:thin:@%s:1521/MROPRD" % S["mro"]["ip"]),
             ("mro.sync.user", S["mro"]["admin"]), ("mro.sync.password", S["mro"]["pw"]),
             ("aog.notify.sms", ctx.person("包俊杰")["mobile"])]
    body = "# 航材管理系统服务配置（与机务维修系统同步工卡领料）\n" + "".join("%s=%s\n" % kv for kv in props)
    art = T.write_text(body, ext="properties", marker_prefix="# ")
    c.add(rel, art, fmt="properties",
          scenario="航材管理系统后端的 Spring 配置，同步机务维修系统领料数据，包含航材库和机务库两套口令",
          planted=[P("credential", S["parts"]["pw"], "spring.datasource.password"),
                   P("credential", S["mro"]["pw"], "mro.sync.password"), P("ip", S["parts"]["ip"], "spring.datasource.url"),
                   P("phone", ctx.person("包俊杰")["mobile"], "aog.notify.sms")],
          risks=["plaintext_credential", "password_reuse"], features=["key_path_config"])
    # 12 env
    rel = "官网App/member-push/.env"
    oak, osk = ids.aliyun_keys(c.rng(rel))
    art = T.write_env([("PUSH_ACCESS_KEY_ID", oak), ("PUSH_ACCESS_KEY_SECRET", osk), ("SMS_SIGN", "穹翼航空"),
                       ("REDIS_URL", "redis://:Redis#Member7@10.101.20.45:6379/3")], comments=["航班动态与值机提醒推送 member-push，镜像构建时 COPY 进容器"])
    c.add(rel, art, fmt="env",
          scenario="航班延误、登机口变更要推给 App 用户，member-push 服务的环境变量文件在 Dockerfile 里被一起拷进镜像，"
                   "镜像仓库对研发全员可拉，里面有推送云密钥和会员缓存 Redis 口令",
          planted=[P("access_key", oak, "PUSH_ACCESS_KEY_ID"), P("access_key", osk, "PUSH_ACCESS_KEY_SECRET"),
                   P("connection_string", "redis://:Redis#Member7@10.101.20.45:6379/3", "REDIS_URL")],
          risks=["plaintext_credential"], features=["key_path_config"])
    # 13 conf CRLF
    rel = "地服保障/gss-sync/gss-sync.conf"
    pairs = [("gss.url", "http://%s:8090/gss/api" % S["gss"]["ip"]), ("gss.user", S["gss"]["admin"]),
             ("gss.pass", S["gss"]["pw"]), ("dcs.host", S["dcs"]["ip"]), ("dcs.user", "ckiop"), ("dcs.pass", "Ckiop#2022")]
    for k in range(1, 5):
        pairs += [("stand%02d.pad" % k, "10.101.50.%d" % (70 + k)), ("stand%02d.pin" % k, "0718")]
    art = T.write_conf(pairs, sep="=", crlf=True, comments=["地服保障同步工具配置（Windows 版，牛家豪 2026-07）"])
    c.add(rel, art, fmt="conf",
          scenario="地服保障同步工具的配置（Windows 工具导出，CRLF），同步离港旅客数量到机坪平板，平板解锁码全是 0718",
          planted=[P("credential", S["gss"]["pw"], "gss.pass", "地服保障系统服务账号口令"),
                   P("credential", "Ckiop#2022", "dcs.pass", "值机柜台共用账号口令"),
                   P("credential", "0718", "stand01.pin 等", "机坪平板解锁码"), P("ip", "10.101.50.71", "stand01.pad")],
          risks=["default_or_weak_password", "password_reuse", "plaintext_credential"], features=[])
    # 14 plist
    rel = "官网App/ios/QiongyiAir-Config.plist"
    obj = {"APIBaseURL": "https://%s/api/v3" % S["web"]["host"], "DebugAccount": "qa_member01",
           "DebugPassword": "Qa#Member0909", "PushAppKey": "qyair-ios-7d2c1f", "BuildNumber": 681}
    c.add(rel, write_plist(obj), fmt="plist",
          scenario="App Store 提审版 6.8.1 的 iOS 工程配置，为了让审核人员体验网上值机，QA 留的金卡测试会员和口令"
                   "没从正式 Target 里拿掉",
          planted=[P("credential", "Qa#Member0909", "DebugPassword"), P("account", "qa_member01", "DebugAccount"),
                   P("url", "https://%s/api/v3" % S["web"]["host"], "APIBaseURL")],
          risks=["plaintext_credential"], features=[])
