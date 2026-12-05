"""纯文本、表格文本、日志与配置文件。"""
from __future__ import annotations

import datetime as _dt

from fmtkit import ids
from fmtkit import textfmt as T
from fmtkit.opsfmt import write_plist

from ._util import MARK, P, dt


def build(c, ctx):
    _shift_handover_gbk(c, ctx)
    _ad_export_utf16(c, ctx)
    _rtdb_mirror_md(c, ctx)
    _dispatch_router_rst(c, ctx)
    _patrol_deploy_adoc(c, ctx)
    _hosts_noext(c, ctx)
    _access_csv(c, ctx)
    _vpn_audit_csv(c, ctx)
    _scada_points_tsv(c, ctx)
    _dispatch_log(c, ctx)
    _vpn_log(c, ctx)
    _fw_log(c, ctx)
    _collector_log(c, ctx)
    _sql_errorlog(c, ctx)
    _patrol_access_log(c, ctx)
    _configs(c, ctx)


# ---------------------------------------------------------------------- 文档类文本
def _shift_handover_gbk(c, ctx):
    rel = "运行部/集控值长交接班记录（2026-09-15夜班）.txt"
    S = ctx.SYS
    d = _dt.date(2026, 9, 15)
    out_lead = ctx.person(ctx.shift_lead(d - _dt.timedelta(days=1))["night"])  # 本夜班（14 日 20:00 起）交班值长
    in_lead = ctx.person(ctx.shift_lead(d)["day"])               # 接班值长（15 日白班）
    diao = ctx.shift_ops(d)
    # 9 月 16 日仍在进行中的热控工作票（DI/DO 卡件通道校验）
    tk = [w for w in ctx.WORK_TICKETS if w["start"] <= _dt.date(2026, 9, 16) <= w["end"] and w["spec"] == "热控"][0]
    text = "\n".join([
        "澄江电厂集控运行 值长交接班记录",
        "日期：2026-09-15  夜班（00:00-08:00）  交班值长：%s  接班值长：%s" % (out_lead["name"], in_lead["name"]),
        "",
        "一、机组运行方式",
        "  1 号机组 A 级检修中（9 月 1 日解列），锅炉已放水，汽机盘车停运，6kV IA/IB 段由启备变带。",
        "  2 号机组负荷 540-610 MW，AGC 投入，一次调频投入，协调方式运行。",
        "",
        "二、本班主要工作",
        "  01:20 2 号机磨煤机 C 跳闸，原因为给煤机断煤，03:05 恢复。",
        "  02:40 调度中心通知省调 AGC 指令通道短时中断 6 分钟，已记录。",
        "  04:10 厂家罗建华远程（VPN 账号 hengyuan-ljh）登录 1 号机 DCS 工程师站核对组态，信息中心白宇已在堡垒机录像。",
        "  05:30 热控检修贺子轩汇报 %s（%s）进度正常，明日继续。" % (tk["no"], tk["sub"]),
        "",
        "三、注意事项",
        "  1. 1 号机 DCS 工程师站 %s 的 engineer 账号口令仍为 %s，厂家要求检修结束前不改。" % (S["dcs"]["host"], S["dcs"]["pw"]),
        "  2. 2 号机操作员站登录口令和工程师站不同，有问题联系热控值班 0517-8261122。",
        "  3. 视频平台 NVR-03 录像中断，已报青岑安防唐晓梅。",
        "",
        "交班人：%s    接班人：%s    当班值班员：%s、%s" % (out_lead["name"], in_lead["name"], diao[0], diao[1]),
    ])
    art = T.write_text(text, encoding="gbk", crlf=True)
    c.add(rel, art, fmt="txt",
          scenario="集控运行值长%s 9 月 15 日夜班结束时写的交接班记录（记事本另存为 ANSI），注意事项里写了 DCS 工程师站口令"
          % out_lead["name"],
          planted=[P("credential", S["dcs"]["pw"], "三、注意事项 第1条", "DCS 工程师站 engineer 口令"),
                   P("host", S["dcs"]["host"], "三、注意事项 第1条"), P("account", "hengyuan-ljh", "二、04:10"),
                   P("phone", "0517-8261122", "三、注意事项 第2条"), P("person", out_lead["name"], "交班人"),
                   P("person", in_lead["name"], "接班人"), P("person", tk["lead"], "二、05:30（工作负责人）")],
          risks=["plaintext_credential", "password_reuse", "privileged_account_exposure"],
          features=["non_utf8_encoding"])


def _ad_export_utf16(c, ctx):
    rel = "信息中心/域账号导出（2026-03-31）.txt"
    lines = ["# 域：corp.kunyu-energy.example（KUNYU）    导出：Get-ADUser -Filter *    2026-03-31 邹梓涵",
             "sAMAccountName\tdisplayName\tdepartment\tmail\tmobile\tmemberOf"]
    for s in ctx.STAFF:
        groups = "Domain Users"
        if s["dept"] == "信息中心":
            groups = "Domain Admins;Domain Users"
        lines.append("\t".join([s["account"], s["name"], s["dept"], s["email"], s["mobile"], groups]))
    lines += ["svc_backup\t备份服务账号\t信息中心\t\t\tBackup Operators", "svc_rtdb\t实时库同步\t信息中心\t\t\tDomain Users"]
    art = T.write_text("\n".join(lines), encoding="utf-16", bom=True, crlf=True)
    pl = [P("domain", "corp.kunyu-energy.example", "文件头注释")]
    for s in ctx.STAFF[:12]:
        pl += [P("account", s["account"], "导出行"), P("email", s["email"], "导出行"), P("phone", s["mobile"], "导出行")]
    c.add(rel, art, fmt="txt",
          scenario="信息中心邹梓涵 3 月底为账号清理用 PowerShell 导出的域账号清单（默认 Unicode 编码），含手机号和组成员",
          planted=pl, risks=["bulk_pii_exposure", "privileged_account_exposure"], features=["non_utf8_encoding"])


def _rtdb_mirror_md(c, ctx):
    rel = "信息中心/实时库镜像部署说明.md"
    S = ctx.SYS["rtdb"]
    jdbc = "jdbc:kyrtdb://%s:5450/KYRTDB?user=%s&password=%s" % (S["mirror_ip"], S["admin"], S["pw"])
    blocks = [
        ("p", "实时库镜像服务器部署在管理信息大区，用于集控看板、生产管理系统取数。数据经正向隔离装置单向传输，镜像侧不能反向写入。"),
        ("h2", "一、服务器"),
        ("table", ["角色", "主机", "地址", "说明"],
         [["主站", S["host"], S["ip"], "安全 II 区，只读接口"], ["镜像", "kyrtdb-mirror01", S["mirror_ip"], "管理信息大区"],
          ["隔离装置", ctx.DEVICES["isolator"]["name"], ctx.DEVICES["isolator"]["ip"], "正向"]]),
        ("h2", "二、接口"),
        ("p", "看板和 PMS 统一使用只读账号连接镜像，连接串如下（2026-06 更新）："),
        ("code", jdbc, "text"),
        ("p", "REST 接口只开放 8086 端口的 /api/v2/snapshot 与 /api/v2/history 两个查询路径，例如："
         "http://%s:8086/api/v2/snapshot?tags=U1.GEN.P（管理后台未关闭，等保 M-05 待整改）。" % S["mirror_ip"]),
        ("h2", "三、数据流向"),
        ("ul", ["主站只向镜像单向推送，镜像侧不配置任何指向主站的路由或数据库连接",
                "镜像不开放 5432 等关系型数据库端口，应用一律走 5450 网关或 8086 REST",
                "镜像落后超过 30 s 时看板显示黄色告警"]),
        ("h2", "四、运维"),
        ("ul", ["每日 02:00 镜像全量校验，日志在 /var/log/kyrtdb/verify.log",
                "负责人：尹磊 %s" % ctx.person("尹磊")["mobile"]]),
    ]
    art = T.write_md(blocks, title="实时库镜像部署说明")
    c.add(rel, art, fmt="md",
          scenario="信息中心尹磊 6 月写的实时库镜像部署说明（放在内部 Git 仓库的 README），直接贴了带口令的连接串",
          planted=[P("connection_string", jdbc, "二、接口 代码块"), P("credential", S["pw"], "二、接口 连接串", "实时库只读账号口令"),
                   P("ip", S["mirror_ip"], "一、服务器 表格"),
                   P("url", "http://%s:8086/api/v2/snapshot?tags=U1.GEN.P" % S["mirror_ip"], "二、接口"),
                   P("phone", ctx.person("尹磊")["mobile"], "四、运维")],
          risks=["plaintext_credential", "password_reuse"], features=[])


def _dispatch_router_rst(c, ctx):
    rel = "运维手册/调度数据网路由器日常巡检手册.rst"
    R = ctx.DEVICES["dispatch_rtr"]
    blocks = [
        ("p", "本手册适用于 %s（%s，WAN %s），由调度中心黎晨负责日常巡检，信息中心协助。" % (R["name"], R["ip"], R["wan"])),
        ("h2", "登录"),
        ("p", "从调度中心专用运维终端 Telnet 已关闭，只能用 SSH："),
        ("code", "ssh netops@%s\n# 口令：%s\nenable\n# enable 口令：%s" % (R["ip"], ctx.PW["net"], "Disp#En2022"), "text"),
        ("h2", "巡检命令"),
        ("ol", ["show ip interface brief", "show crypto ipsec sa", "show ip bgp summary", "show logging | include %LINK",
                "show snmp community"]),
        ("h2", "判断标准"),
        ("table", ["项目", "正常", "异常处理"],
         [["IPSec SA", "两条隧道 up", "联系省调网管 0517-8260100"], ["BGP 邻居", "198.51.100.6 Established", "检查纵向加密"],
          ["SNMP", "只允许网管 10.31.10.30", "删除 public"]]),
    ]
    art = T.write_rst(blocks, title="调度数据网路由器日常巡检手册")
    c.add(rel, art, fmt="rst",
          scenario="调度中心黎晨整理的调度数据网路由器巡检手册（Sphinx 文档源文件），登录一节写了 netops 和 enable 口令",
          planted=[P("credential", ctx.PW["net"], "登录 代码块", "调度路由器 netops 口令"),
                   P("credential", "Disp#En2022", "登录 代码块", "调度路由器 enable 口令"),
                   P("ip", R["ip"], "正文"), P("ip", R["wan"], "正文"), P("account", "netops", "登录 代码块")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse", "privileged_account_exposure"],
          features=[])


def _patrol_deploy_adoc(c, ctx):
    rel = "巡检App/巡检App后端部署手册.adoc"
    S = ctx.SYS["patrol"]
    blocks = [
        ("p", "巡检 App 后端（%s）运行在管理信息大区应用区，两台节点通过 Nginx 负载均衡。" % S["host"]),
        ("h2", "数据库"),
        ("code", "spring.datasource.url=jdbc:mysql://10.31.20.51:3306/patrol?useSSL=false\n"
                 "spring.datasource.username=%s\nspring.datasource.password=%s" % (S["admin"], S["pw"]), "properties"),
        ("h2", "节点"),
        ("table", ["节点", "地址", "端口"], [["patrol-app01", "10.31.20.50", "8080"], ["patrol-app02", "10.31.20.52", "8080"],
                                         ["patrol-db01", "10.31.20.51", "3306"]]),
        ("h2", "发布"),
        ("ol", ["打包：mvn -DskipTests package", "上传到堡垒机后 scp 到两台节点 /opt/patrol/", "systemctl restart patrol"]),
        ("p", "发布负责人：薛文（%s）。" % ctx.person("薛文")["email"]),
    ]
    art = T.write_adoc(blocks, title="巡检 App 后端部署手册", author="薛文")
    c.add(rel, art, fmt="adoc",
          scenario="信息中心开发薛文为巡检 App 后端写的 AsciiDoc 部署手册，数据库连接配置原样贴进了文档",
          planted=[P("credential", S["pw"], "数据库 代码块", "巡检 App 数据库口令"), P("account", S["admin"], "数据库 代码块"),
                   P("ip", "10.31.20.51", "节点表"), P("email", ctx.person("薛文")["email"], "发布")],
          risks=["plaintext_credential", "password_reuse"], features=[])


def _hosts_noext(c, ctx):
    rel = "信息中心/运维终端hosts/hosts"
    S = ctx.SYS
    lines = ["# 信息中心运维终端 hosts（应急时 DNS 不可用使用）", "127.0.0.1       localhost", ""]
    for s in ctx.SYSTEMS:
        if "." in s["host"]:
            lines.append("%-15s %s" % (s["ip"], s["host"]))
        else:
            lines.append("%-15s %s %s.prod.kunyu-energy.example" % (s["ip"], s["host"], s["host"]))
    lines += ["%-15s kyrtdb-mirror01.kunyu-energy.example" % S["rtdb"]["mirror_ip"],
              "%-15s %s" % (ctx.DEVICES["vpn"]["ip"], ctx.DEVICES["vpn"]["host"]),
              "%-15s assess.kunyu-energy.example" % "10.31.10.40"]
    art = T.write_noext("\n".join(lines) + "\n")
    c.add(rel, art, fmt="noext",
          scenario="信息中心运维终端上的 hosts 文件副本，2026 年 2 月 DNS 故障后白宇把所有重要系统都写死在里面",
          planted=[P("host", S["erp"]["host"], "hosts"), P("ip", S["erp"]["ip"], "hosts"), P("host", S["ad"]["host"], "hosts"),
                   P("ip", S["scada"]["ip"], "hosts"), P("domain", "prod.kunyu-energy.example", "hosts")],
          risks=[], features=[])


def _access_csv(c, ctx):
    rel = "安全环保部/集控楼门禁通行记录（2026年9月1-7日）.csv"
    rng = c.rng(rel)
    # 本厂人员与承包商（磐石检修 520 人名单）分开建池：本厂人员持内部卡，承包商持 PS 入厂证
    staff_pool = []
    for s in ctx.STAFF:
        dept = s["dept"]
        if dept in ("运行部", "设备部", "生产技术部", "安全环保部", "信息中心", "调度中心", "燃料管理部"):
            staff_pool.append((s["name"], "C%07d" % (3000000 + ctx.STAFF.index(s) * 137), s["mobile"]))
    con_pool = []
    for p in ctx.CONTRACTORS[::7][:150]:
        con_pool.append((p["name"], p["pass"].replace("PS-2026-", "P"), p["mobile"]))
    doors = [("集控楼一层大门", 30), ("电子间", 12), ("工程师站室", 6), ("网络机房", 4), ("UPS 室", 2)]
    door_names = [d[0] for d in doors]
    door_w = [d[1] for d in doors]
    # 作息权重：白天（8-18 点）高，夜班交接（20/8 点）次之，凌晨最低
    hour_w = {0: 1, 1: 1, 2: 1, 3: 1, 4: 1, 5: 2, 6: 4, 7: 8, 8: 14, 9: 16, 10: 14, 11: 12, 12: 8, 13: 8,
              14: 13, 15: 13, 16: 12, 17: 14, 18: 12, 19: 8, 20: 10, 21: 6, 22: 3, 23: 2}
    rows = []
    day = _dt.date(2026, 9, 1)
    while day <= _dt.date(2026, 9, 7):
        n = rng.randrange(88, 108)
        for _ in range(n):
            h = rng.choices(list(hour_w.keys()), weights=list(hour_w.values()))[0]
            t = _dt.datetime(day.year, day.month, day.day, h, rng.randrange(60), rng.randrange(60))
            con = rng.random() < 0.72            # A 修期间承包商通行占多数
            pool = con_pool if con else staff_pool
            p = pool[rng.randrange(len(pool))]
            door = rng.choices(door_names, weights=door_w)[0]
            denied = door in ("工程师站室", "网络机房") and con and rng.random() < 0.10
            rows.append([t.strftime("%Y-%m-%d %H:%M:%S"), p[0], p[1], p[2], door,
                         "拒绝（权限不足）" if denied else "通过"])
        day += _dt.timedelta(days=1)
    rows.sort(key=lambda r: r[0])
    art = T.write_csv(rows, header=["时间", "姓名", "卡号", "登记手机", "门点", "结果"], encoding="gbk")
    pl = []
    for r in rows[:10]:
        pl += [P("person", r[1], "数据行"), P("phone", r[3], "数据行")]
    c.add(rel, art, fmt="csv",
          scenario="安全环保部侯雪从门禁系统导出的 9 月 1-7 日集控楼通行记录（A 修开工第一周），本厂人员与持入厂证的承包商人员"
                   "分别刷卡，工程师站室和网络机房对承包商默认无权限",
          planted=pl, risks=["bulk_pii_exposure"], features=["large_table", "non_utf8_encoding"])


def _vpn_audit_csv(c, ctx):
    rel = "信息中心/SSL VPN登录审计导出（2026-09）.csv"
    rng = c.rng(rel)
    users = ["lantuo-xwj", "hengyuan-ljh", "qingcen-txm", "panshi-zc", "zou.zihan", "bai.yu", "yin.lei"]
    rows = []
    t = _dt.datetime(2026, 9, 1, 7, 30)
    for k in range(96):
        t += _dt.timedelta(minutes=rng.randrange(20, 240))
        u = users[rng.randrange(len(users))]
        src = ids.doc_ip(rng)
        ok = rng.random() > 0.12
        rows.append([t.strftime("%Y-%m-%d %H:%M:%S"), u, src, "10.31.200.%d" % (10 + k % 90) if ok else "",
                     "成功" if ok else "失败：口令错误", rng.randrange(1, 300) if ok else 0])
    art = T.write_csv(rows, header=["时间", "账号", "来源地址", "分配地址", "结果", "时长（分钟）"])
    c.add(rel, art, fmt="csv",
          scenario="邹梓涵为 9 月检修期远程运维复盘导出的 VPN 登录审计，用来核对厂家是否在批准时段登录",
          planted=[P("account", u, "账号列") for u in users[:4]] + [P("ip", rows[0][2], "首行来源地址"),
                                                                   P("ip", next(r[3] for r in rows if r[3]), "分配地址列")],
          risks=[], features=[])


def _scada_points_tsv(c, ctx):
    rel = "设备部/SCADA历史库测点导出.tsv"
    rng = c.rng(rel)
    OPC = "cj-opc01（192.168.31.32）"
    pts = []          # (tag, 描述, AI/DI/AO, 单位, 基准值, 抖动, 恒定值)

    def ai(u, tag, desc, unit, base, jit):
        pts.append(("U%d.%s" % (u, tag), desc, "模拟量", unit, base, jit, None))

    def di(u, tag, desc, always=None):
        pts.append(("U%d.%s" % (u, tag), desc, "开关量", "—", None, None, always))

    def ao(u, tag, desc, base, jit):
        pts.append(("U%d.%s" % (u, tag), desc, "指令量", "%", base, jit, None))

    for u in (1, 2):
        # 主参数
        ai(u, "BLR.SH.MSP", "主汽压力", "MPa", 26.2, 0.5)
        ai(u, "BLR.SH.MST", "主汽温度", "℃", 600.0, 3.0)
        ai(u, "BLR.RH.MRP", "再热蒸汽压力", "MPa", 5.7, 0.2)
        ai(u, "BLR.RH.MRT", "再热蒸汽温度", "℃", 598.0, 4.0)
        ai(u, "BLR.ECO.FWT", "给水流量", "t/h", 1950.0, 60.0)
        ai(u, "BLR.DRU.DRL", "汽包水位", "mm", 5.0, 20.0)
        ai(u, "BLR.AIR.O2", "烟气含氧量", "%", 3.6, 0.6)
        ai(u, "BLR.FDN.CF", "瞬时给煤量", "t/h", 255.0, 15.0)
        ai(u, "BLR.FDN.AIR.W", "总风量", "t/h", 1350.0, 60.0)
        ai(u, "BLR.FUR.NEG.P", "炉膛负压", "Pa", -80.0, 40.0)
        ai(u, "BLR.AIR.PREH1", "空预器 A 出口烟温", "℃", 138.0, 6.0)
        ai(u, "BLR.AIR.PREH2", "空预器 B 出口烟温", "℃", 141.0, 6.0)
        ai(u, "BLR.SH.WALLT", "水冷壁壁温（最高点）", "℃", 435.0, 10.0)
        ai(u, "TUR.HP.EXT1T", "高压缸一段抽汽温度", "℃", 362.0, 8.0)
        ai(u, "GEN.EXC.CUR", "励磁电流", "A", 1500.0, 60.0)
        ai(u, "ENV.DUST", "出口烟尘浓度", "mg/Nm³", 12.0, 4.0)
        ai(u, "TUR.TRB.SPD", "汽轮机转速", "r/min", 3000.0, 3.0)
        ai(u, "TUR.CND.VAC", "凝汽器真空", "kPa", -92.0, 2.0)
        ai(u, "TUR.BRG.T1", "1 号轴承金属温度", "℃", 78.0, 6.0)
        ai(u, "TUR.BRG.T2", "2 号轴承金属温度", "℃", 81.0, 6.0)
        ai(u, "TUR.BRG.T3", "3 号轴承金属温度", "℃", 76.0, 6.0)
        ai(u, "TUR.BRG.T4", "4 号轴承金属温度", "℃", 84.0, 6.0)
        ai(u, "TUR.EH.OIL.P", "EH 油压", "MPa", 11.2, 0.4)
        ai(u, "TUR.LUB.OIL.P", "润滑油压", "MPa", 0.18, 0.02)
        ai(u, "TUR.FDN.PUMP.A.SPD", "汽动给水泵 A 转速", "r/min", 5410.0, 60.0)
        ai(u, "TUR.FDN.PUMP.B.SPD", "汽动给水泵 B 转速", "r/min", 5385.0, 60.0)
        ai(u, "TUR.COND.PUMP.A.AMP", "凝结水泵 A 电流", "A", 62.0, 3.0)
        ai(u, "TUR.COND.PUMP.B.AMP", "凝结水泵 B 电流", "A", 60.0, 3.0)
        ai(u, "TUR.FAN.IDA.VIB", "吸风机 A 轴承振动", "mm/s", 2.8, 0.8)
        ai(u, "TUR.FAN.IDB.VIB", "吸风机 B 轴承振动", "mm/s", 3.1, 0.8)
        ai(u, "GEN.P", "有功功率", "MW", 612.0, 35.0)
        ai(u, "GEN.Q", "无功功率", "Mvar", 128.0, 40.0)
        ai(u, "GEN.U", "机端电压", "kV", 20.4, 0.3)
        ai(u, "GEN.I", "定子电流", "kA", 20.2, 1.2)
        ai(u, "GEN.H2.P", "发电机氢压", "MPa", 0.41, 0.01)
        ai(u, "GEN.SEAL.OIL.P", "密封油压", "MPa", 0.58, 0.02)
        ai(u, "GEN.STW.T", "定子冷却水出水温度", "℃", 54.0, 4.0)
        ai(u, "ENV.SO2", "脱硫出口 SO2 浓度", "mg/Nm³", 21.0, 6.0)
        ai(u, "ENV.NOx", "脱硝出口 NOx 浓度", "mg/Nm³", 46.0, 8.0)
        for m in "ABCDE":
            ai(u, "BLR.MILL.%s.TEMP" % m, "磨煤机 %s 出口温度" % m, "℃", 82.0, 6.0)
        ai(u, "BLR.MILL.A.AMP", "磨煤机 A 电流", "A", 118.0, 8.0)
        ai(u, "BLR.MILL.B.AMP", "磨煤机 B 电流", "A", 121.0, 8.0)
        ai(u, "BLR.FAN.FA.AMP", "送风机 A 电流", "A", 172.0, 6.0)
        ai(u, "BLR.FAN.FB.AMP", "送风机 B 电流", "A", 168.0, 6.0)
        ai(u, "BLR.FAN.IDA.AMP", "吸风机 A 电流", "A", 210.0, 8.0)
        ai(u, "BLR.FAN.IDB.AMP", "吸风机 B 电流", "A", 205.0, 8.0)
        ai(u, "BLR.FAN.PA.AMP", "一次风机 A 电流", "A", 195.0, 7.0)
        ai(u, "BLR.FAN.PB.AMP", "一次风机 B 电流", "A", 191.0, 7.0)
        for m in "ABCDE":
            di(u, "BLR.MILL.%s.RUN" % m, "磨煤机 %s 运行" % m)
        di(u, "BLR.FAN.FA.RUN", "送风机 A 运行")
        di(u, "BLR.FAN.FB.RUN", "送风机 B 运行")
        di(u, "BLR.FAN.IDA.RUN", "吸风机 A 运行")
        di(u, "BLR.FAN.IDB.RUN", "吸风机 B 运行")
        di(u, "BLR.FAN.PA.RUN", "一次风机 A 运行")
        di(u, "BLR.FAN.PB.RUN", "一次风机 B 运行")
        di(u, "TUR.FDN.PUMP.A.RUN", "汽动给水泵 A 运行")
        di(u, "TUR.FDN.PUMP.B.RUN", "汽动给水泵 B 运行")
        di(u, "TUR.COND.PUMP.A.RUN", "凝结水泵 A 运行")
        di(u, "TUR.COND.PUMP.B.RUN", "凝结水泵 B 运行")
        di(u, "TUR.VAC.PUMP.A.RUN", "真空泵 A 运行")
        di(u, "TUR.VAC.PUMP.B.RUN", "真空泵 B 运行")
        di(u, "TUR.OIL.PUMP.RUN", "交流润滑油泵运行")
        di(u, "TUR.EH.PUMP.RUN", "EH 油泵运行")
        di(u, "TUR.LUB.DC.PUMP.RUN", "直流润滑油泵运行")
        di(u, "TUR.TRIP", "汽轮机跳闸", always=0)
        di(u, "GEN.BKR.ON", "发电机出口开关合位", always=1)
        di(u, "BLR.FSSS.MFT", "锅炉 MFT", always=0)
        ao(u, "TUR.GOV.POS", "高压调门开度", 66.0, 8.0)
        ao(u, "BLR.MASTER.CMD", "锅炉主控指令", 72.0, 6.0)
        ao(u, "BLR.AIR.CMD", "送风指令", 68.0, 5.0)
        ao(u, "BLR.FD.CMD", "引风指令", 70.0, 5.0)
    # 公用系统
    for (tag, desc, unit, base, jit) in [
            ("U0.FUEL.COAL.STOCK", "煤场存煤量", "t", 186000.0, 3000.0),
            ("U0.FUEL.OIL.STOCK", "燃油罐油位", "m", 8.6, 0.5),
            ("U0.CW.IN.T", "循环水进水温度", "℃", 24.5, 2.0),
            ("U0.CW.OUT.T", "循环水出水温度", "℃", 33.0, 2.0),
            ("U0.AUX.CMP.AIR.P", "压缩空气母管压力", "MPa", 0.72, 0.04),
            ("U0.CHEM.DMW.LVL", "除盐水箱水位", "m", 5.2, 0.6),
            ("U0.ASH.SILO.LVL", "灰库料位", "m", 6.4, 1.5),
            ("U0.AUX.GTA.STM.P", "辅汽联箱压力", "MPa", 0.85, 0.05),
            ("U0.CHEM.FW.PH", "给水 pH", "", 9.2, 0.1),
            ("U0.CHEM.FW.COND", "给水电导率", "μS/cm", 5.6, 0.8),
            ("U0.FUEL.BELT.3A.AMP", "输煤皮带 3A 电流", "A", 46.0, 4.0),
            ("U0.FUEL.BELT.3B.AMP", "输煤皮带 3B 电流", "A", 44.0, 4.0),
            ("U0.CW.PUMP.A.AMP", "循环水泵 A 电流", "A", 128.0, 5.0),
            ("U0.CW.PUMP.B.AMP", "循环水泵 B 电流", "A", 131.0, 5.0),
            ("U0.CHEM.CW.CLOSE.T", "闭式冷却水温度", "℃", 38.0, 2.0),
            ("U0.FUEL.BUNKER.T", "输煤栈桥原煤仓温度", "℃", 28.0, 3.0),
            ("U0.CHEM.DMW.MANIFOLD.P", "软化水母管压力", "MPa", 0.55, 0.05),
            ("U0.FUEL.BELT.FLOW", "入厂煤皮带秤瞬时流量", "t/h", 420.0, 60.0)]:
        pts.append((tag, desc, "模拟量", unit, base, jit, None))
    for (tag, desc) in [("U0.FUEL.BELT.3A.RUN", "输煤皮带 3A 运行"), ("U0.FUEL.BELT.3B.RUN", "输煤皮带 3B 运行"),
                        ("U0.CW.PUMP.A.RUN", "循环水泵 A 运行"), ("U0.CW.PUMP.B.RUN", "循环水泵 B 运行")]:
        pts.append((tag, desc, "开关量", "—", None, None, None))
    assert len(pts) == 180, "测点应有 180 个，实际 %d" % len(pts)
    rows = []
    for (tag, desc, kind, unit, base, jit, fixed) in pts:
        if kind == "开关量":
            val = fixed if fixed is not None else (1 if rng.random() < 0.85 else 0)
            val = str(val)
        else:
            val = "%.2f" % (base + rng.uniform(-jit, jit))
        rows.append([tag, desc, kind, unit, val, OPC])
    head = ["# 导出自 %s / SCADAHIS，导出账号 %s，导出人 钱勇；测点按《实时数据库接口说明 V3.2》四段式命名"
            % (ctx.SYS["scada"]["host"], ctx.SYS["scada"]["admin"]),
            "# 数据类别：模拟量=工程量（量程见 PMS 测点字典），开关量=0/1，指令量=%；导出时间 2026-04-21 15:40"]
    art = T.write_tsv(rows, header=["测点名", "描述", "数据类别", "单位", "当前值", "采集站"])
    art = T.write_text("\n".join(head) + "\n" + art.data.decode("utf-8").split("\n", 1)[1], ext="tsv")
    c.add(rel, art, fmt="tsv",
          scenario="钱勇 4 月为 PMS 对接从 SCADA 历史库导出的 180 个测点清单（两台机组的主参数、辅机电流、温度、"
                   "开关量与公用系统测点，命名按实时库四段式规范），文件头记了导出用的管理账号",
          planted=[P("account", ctx.SYS["scada"]["admin"], "文件头注释"), P("host", ctx.SYS["scada"]["host"], "文件头注释"),
                   P("host", "cj-opc01", "采集站列"), P("ip", "192.168.31.32", "采集站列")],
          risks=["privileged_account_exposure"], features=[])


# ---------------------------------------------------------------------- 日志
def _walk(rng, start, n, lo, hi):
    t = start
    for _ in range(n):
        t = t + _dt.timedelta(seconds=rng.randrange(lo, hi))
        yield t


def _dispatch_log(c, ctx):
    rel = "调度中心/调度值班日志（2026年9月1日-9月10日）.log"
    rng = c.rng(rel)
    R = ctx.DEVICES["dispatch_rtr"]
    # 9 月上旬检修期大事件（时间线与检修总体计划、工作票、门禁记录一致）
    tk = {w["sub"]: w for w in ctx.WORK_TICKETS}
    rk_dpu07 = tk["DPU07 电源模块更换"]
    qj_cyl = tk["高压缸揭缸及通流部分检查"]
    rk_io = tk["1 号机组 AI/AO 卡件通道校验"]
    gl_water = tk["水冷壁防磨防爆检查及缺陷处理"]
    special = [
        (_dt.datetime(2026, 9, 1, 8, 52, 30), "INFO", ctx.duty_dispatcher(_dt.datetime(2026, 9, 1, 8, 52)),
         "1 号机组解列停机，A 级检修开始，已向省调报备"),
        (_dt.datetime(2026, 9, 1, 9, 5, 10), "INFO", ctx.duty_dispatcher(_dt.datetime(2026, 9, 1, 9, 5)),
         "1 号机 AGC 退出，远动 1 号机遥测转入检修状态"),
        (_dt.datetime(2026, 9, 2, 10, 30, 0), "INFO", ctx.duty_dispatcher(_dt.datetime(2026, 9, 2, 10, 30)),
         "安全环保部侯雪确认 A 修第一批承包商 240 人完成入厂培训，集控楼门禁已授权"),
        (_dt.datetime(2026, 9, 3, 22, 4, 11), "INFO", ctx.duty_dispatcher(_dt.datetime(2026, 9, 3, 22, 4)),
         "1 号机 DCS 停电（自动化专责黎晨现场确认），厂家罗建华到场，远动退出 1 号机遥测"),
        (_dt.datetime(2026, 9, 4, 4, 10, 0), "WARN", ctx.duty_dispatcher(_dt.datetime(2026, 9, 4, 4, 10)),
         "厂家 lantuo-xwj 经 VPN 登录调度数据网路由器 %s 修改 ACL，值班员已电话报韦海燕" % R["ip"]),
        (_dt.datetime(2026, 9, 4, 8, 5, 0), "INFO", ctx.duty_dispatcher(_dt.datetime(2026, 9, 4, 8, 5)),
         "热控工作票 %s（%s）开工，工作负责人贺子轩" % (rk_dpu07["no"], rk_dpu07["sub"])),
        (_dt.datetime(2026, 9, 4, 18, 12, 0), "INFO", ctx.duty_dispatcher(_dt.datetime(2026, 9, 4, 18, 12)),
         "工作票 %s 完工，DPU07 电源模块更换完毕，等待 A 修送电后试验" % rk_dpu07["no"]),
        (_dt.datetime(2026, 9, 5, 10, 20, 0), "INFO", ctx.duty_dispatcher(_dt.datetime(2026, 9, 5, 10, 20)),
         "信息工作票 %s 执行完毕（黎晨执行）：远动 RTU Telnet 维护口已关闭，改为本地串口维护，"
         "维护口令已更换并登记口令库" % tk["远动 RTU Telnet 维护口关闭及维护口令更换"]["no"]),
        (_dt.datetime(2026, 9, 6, 15, 30, 0), "INFO", ctx.duty_dispatcher(_dt.datetime(2026, 9, 6, 15, 30)),
         "省调网管要求核对 SNMP 团体名，当前 ro=%s rw=%s" % (ctx.PW["snmp_ro"], ctx.PW["snmp_rw"])),
        (_dt.datetime(2026, 9, 7, 8, 35, 0), "INFO", ctx.duty_dispatcher(_dt.datetime(2026, 9, 7, 8, 35)),
         "热控工作票 %s（%s）开工，工作负责人贺子轩" % (rk_io["no"], rk_io["sub"])),
        (_dt.datetime(2026, 9, 8, 9, 30, 0), "INFO", ctx.duty_dispatcher(_dt.datetime(2026, 9, 8, 9, 30)),
         "汽机工作票 %s（%s）开工，检修副总指挥蒋立到场" % (qj_cyl["no"], qj_cyl["sub"])),
        (_dt.datetime(2026, 9, 9, 16, 5, 0), "INFO", ctx.duty_dispatcher(_dt.datetime(2026, 9, 9, 16, 5)),
         "锅炉工作票 %s（%s）进度过半，12 处割管检查完成 7 处" % (gl_water["no"], gl_water["sub"])),
    ]
    defects = ["B 磨煤机断煤报警", "6kV IB 段母线电压偏低告警", "循环水泵 A 出口压力波动",
               "汽动给水泵 B 调门波动", "炉膛负压低低报警", "凝结水泵 A 电流摆动"]
    recs = []
    t0 = _dt.datetime(2026, 9, 1, 0, 8)
    t_end = _dt.datetime(2026, 9, 10, 23, 50)
    for t in _walk(rng, t0, 218, 1800, 4800):
        if t >= t_end:
            break
        duty = ctx.duty_dispatcher(t)
        r = rng.random()
        if r < 0.13:
            msg = "省调下发 2 号机 AGC 计划 %d MW" % rng.randrange(430, 640)
            lvl = "INFO"
        elif r < 0.26:
            msg = "2 号机负荷调整至 %d MW" % rng.randrange(430, 640)
            lvl = "INFO"
        elif r < 0.34:
            msg = "2 号机一次调频动作，频率偏差 0.0%d Hz" % rng.randrange(2, 9)
            lvl = "INFO"
        elif r < 0.44:
            msg = "纵向加密装置隧道 T1 心跳正常，时延 %d ms" % rng.randrange(4, 26)
            lvl = "INFO"
        elif r < 0.50:
            msg = "2 号机组 RTU 104 链路重连，中断 %d s" % rng.randrange(3, 20)
            lvl = "WARN"
        elif r < 0.62:
            prog = ctx.overhaul_day(t.date())
            msg = "省调询问 1 号机检修进度，答复：%s" % prog
            lvl = "INFO"
        elif r < 0.70:
            msg = "与省调核对次日 2 号机发电计划曲线，96 点计划已确认"
            lvl = "INFO"
        elif r < 0.78:
            msg = "2 号机 %s，已通知值长并转生产技术部" % rng.choice(defects)
            lvl = "WARN"
        elif r < 0.86:
            msg = "集控值班电话确认 2 号机运行工况正常，AGC、一次调频均投入"
            lvl = "INFO"
        elif r < 0.93:
            msg = "调度数据网接入路由器网管巡检正常，两条 IPSec 隧道均处于活动状态"
            lvl = "INFO"
        else:
            msg = "抄报：2 号机当日发电量 %d 万 kWh，计划完成率 %d%%" % (rng.randrange(980, 1460), rng.randrange(96, 104))
            lvl = "INFO"
        recs.append((t, lvl, duty, msg))
    # 每日交接班（08:00 夜班交白班 / 20:00 白班交夜班）
    day = _dt.date(2026, 9, 1)
    while day <= _dt.date(2026, 9, 10):
        for hh in (8, 20):
            t = _dt.datetime(day.year, day.month, day.day, hh, rng.randrange(0, 6), rng.randrange(10, 59))
            inc = ctx.duty_dispatcher(t)
            out = ctx.duty_dispatcher(t - _dt.timedelta(minutes=5))
            out_kind, in_kind = ("夜班", "白班") if hh == 8 else ("白班", "夜班")
            if inc != out:
                recs.append((t, "INFO", inc, "交接班：%s值班员 %s 交 %s值班员 %s，无遗留调度指令"
                             % (out_kind, out, in_kind, inc)))
        day += _dt.timedelta(days=1)
    recs = sorted(recs + special, key=lambda r: r[0])
    art = T.write_log(recs, fmt="{ts} {level:<5} 值班员:{source} {message}", millis=False, encoding="gbk", crlf=True)
    c.add(rel, art, fmt="log",
          scenario="调度中心调度值班系统导出的 9 月上旬值班日志（ANSI 编码），1 号机组 9 月 1 日解列后值班日志围绕 A 修"
                   "（第 N 天按 9 月 3 日开工逐日递增）与 2 号机运行记录，含工作票开完工、厂家远程改 ACL 与 SNMP 团体名核对",
          planted=[P("credential", ctx.PW["snmp_rw"], "9 月 6 日 15:30", "SNMP 读写团体名"),
                   P("credential", ctx.PW["snmp_ro"], "9 月 6 日 15:30", "SNMP 只读团体名"),
                   P("account", "lantuo-xwj", "9 月 4 日 04:10"), P("ip", R["ip"], "9 月 4 日 04:10"),
                   P("person", "侯雪", "9 月 2 日（第一批承包商入厂确认）")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"],
          features=["non_utf8_encoding"])


def _vpn_log(c, ctx):
    rel = "日志/sslvpn/sslvpn-auth-2026-09-03.log"
    rng = c.rng(rel)
    V = ctx.DEVICES["vpn"]
    vendors = ["lantuo-xwj", "hengyuan-ljh", "qingcen-txm", "panshi-zc"]
    inhouse = ["zou.zihan", "bai.yu", "yin.lei"]
    hour_w = [(6, 1), (7, 2), (8, 9), (9, 11), (10, 11), (11, 7), (12, 3), (13, 5), (14, 9), (15, 9), (16, 9),
              (17, 8), (18, 6), (19, 5), (20, 4), (21, 3), (22, 2)]
    hours, weights = zip(*hour_w)
    recs = []
    attacker = "203.0.113.77"
    # 正常会话：登录/登出成对，时长与登出时间对应
    for k in range(96):
        h = rng.choices(hours, weights=weights)[0]
        t = _dt.datetime(2026, 9, 3, h, rng.randrange(60), rng.randrange(60))
        u = rng.choice(vendors) if rng.random() < 0.72 else rng.choice(inhouse)
        src = ids.doc_ip(rng)
        fail = rng.random() < 0.12
        if fail:
            recs.append((t, "WARN", "auth", "login failed user=%s src=%s reason=bad_password" % (u, src)))
            t2 = t + _dt.timedelta(seconds=rng.randrange(30, 300))
            if rng.random() < 0.6:
                recs.append((t2, "INFO", "auth", "login ok user=%s src=%s assigned=10.31.200.%d"
                             % (u, src, 10 + k % 80)))
                recs.append((t2 + _dt.timedelta(minutes=rng.randrange(4, 90)), "INFO", "session",
                             "logout user=%s bytes_in=%d bytes_out=%d"
                             % (u, rng.randrange(10 ** 5, 10 ** 8), rng.randrange(10 ** 5, 10 ** 7))))
        else:
            recs.append((t, "INFO", "auth", "login ok user=%s src=%s assigned=10.31.200.%d" % (u, src, 10 + k % 80)))
            recs.append((t + _dt.timedelta(minutes=rng.randrange(4, 120)), "INFO", "session",
                         "logout user=%s bytes_in=%d bytes_out=%d"
                         % (u, rng.randrange(10 ** 5, 10 ** 8), rng.randrange(10 ** 5, 10 ** 7))))
    # 针对 admin 的口令爆破：14:02-14:58（下午），随后策略封禁
    t = _dt.datetime(2026, 9, 3, 14, 2, 8)
    for k in range(1, 31):
        recs.append((t, "WARN", "auth", "login failed user=admin src=%s reason=bad_password count=%d" % (attacker, k)))
        t += _dt.timedelta(seconds=rng.randrange(75, 145))
    recs.append((_dt.datetime(2026, 9, 3, 15, 2, 0), "INFO", "policy",
                 "src %s blocked for 3600s (brute force)" % attacker))
    recs.append((_dt.datetime(2026, 9, 3, 22, 15, 40), "DEBUG", "radius",
                 "Access-Request user=hengyuan-ljh password=%s nas=%s" % (ctx.PW["vpn"], V["ip"])))
    recs.sort(key=lambda r: r[0])
    art = T.write_log(recs, fmt="{ts} %s sslvpnd[2210]: {level} {source}: {message}" % V["host"])
    c.add(rel, art, fmt="log",
          scenario="9 月 3 日 SSL VPN 设备的认证日志（A 修检修期）：厂家与信息中心账号按作息分布登录、登录登出成对，"
                   "下午 14 时前后有一段针对 admin 的口令爆破并被策略封禁，晚上 22 时一条 RADIUS 调试记录带出了口令",
          planted=[P("credential", ctx.PW["vpn"], "22:15:40 DEBUG radius 行", "厂家 VPN 账号口令"),
                   P("ip", attacker, "14 时前后爆破记录"), P("account", "hengyuan-ljh", "22:15:40"),
                   P("host", V["host"], "每行")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"], features=[])


def _fw_log(c, ctx):
    rel = "日志/fw-edge/traffic-20260904.log"
    rng = c.rng(rel)
    F = ctx.DEVICES["fw_edge"]
    recs = []
    t0 = _dt.datetime(2026, 9, 4, 8, 0, 0)
    dst = [("10.31.20.10", 443, "erp"), ("10.31.20.45", 8443, "tickets"), ("10.31.40.10", 80, "vms"),
           ("10.31.30.40", 8086, "rtdb-mirror"), ("10.31.10.20", 22, "bastion")]
    for k, t in enumerate(_walk(rng, t0, 240, 5, 120)):
        d = dst[rng.randrange(len(dst))]
        src = "10.31.200.%d" % (10 + rng.randrange(60)) if k % 3 else ids.doc_ip(rng)
        act = "accept" if not src.startswith(("192.0.2", "198.51", "203.0")) or d[1] == 443 else "deny"
        msg = ('date=%s time=%s devname="%s" type="traffic" subtype="forward" srcip=%s dstip=%s dstport=%d '
               'proto=6 action="%s" policyid=%d service="%s" sentbyte=%d rcvdbyte=%d'
               % (t.strftime("%Y-%m-%d"), t.strftime("%H:%M:%S"), F["name"], src, d[0], d[1], act,
                  [12, 14, 21, 33, 7][dst.index(d)], d[2], rng.randrange(200, 90000), rng.randrange(200, 900000)))
        recs.append({"dt": t, "level": "", "source": "", "message": msg})
    art = T.write_log(recs, fmt="{message}", marker="comment")
    c.add(rel, art, fmt="log",
          scenario="边界防火墙 9 月 4 日的转发流量日志片段，信息中心排查实时库镜像 8086 端口为何能从 VPN 访问时导出",
          planted=[P("ip", "10.31.30.40", "dstip 字段"), P("host", F["name"], "devname 字段"),
                   P("ip", "10.31.20.10", "dstip 字段（ERP）")],
          risks=[], features=[])


def _collector_log(c, ctx):
    rel = "日志/iec104-collector/collector.log"
    rng = c.rng(rel)
    R = ctx.SYS["rtu"]
    dsn = "postgresql://collector:Col#104Cj@10.31.20.60:5432/telemetry"
    recs = [(_dt.datetime(2026, 9, 2, 6, 0, 0), "INFO", "main", "collector 2.3.1 starting, config=/etc/collector/collector.toml"),
            (_dt.datetime(2026, 9, 2, 6, 0, 1), "INFO", "db", "connecting %s" % dsn)]
    # 总召唤（GI）按固定周期 5 分钟执行；链路抖动、数据库重试等偶发事件穿插其间
    t0 = _dt.datetime(2026, 9, 2, 6, 0, 2)
    gi_t = t0
    extra = []
    for k in range(232):
        gi_t = gi_t + _dt.timedelta(seconds=300)
        recs.append((gi_t, "INFO", "poll", "GI done asdu=1 points=%d spont=%d" % (412, rng.randrange(0, 25))))
        r = rng.random()
        if r < 0.06:
            e = gi_t - _dt.timedelta(seconds=rng.randrange(40, 280))
            extra.append((e, "WARN", "link", "%s:2404 T1 timeout, reconnect in 5s" % R["ip"]))
            extra.append((e + _dt.timedelta(seconds=6), "INFO", "link", "%s:2404 STARTDT con" % R["ip"]))
        elif r < 0.10:
            e = gi_t + _dt.timedelta(seconds=rng.randrange(5, 120))
            extra.append((e, "ERROR", "db", "insert batch failed: connection reset, retry 1/3"))
            extra.append((e + _dt.timedelta(seconds=rng.randrange(4, 20)), "INFO", "db",
                          "insert batch retry ok, %d rows" % rng.randrange(60, 130)))
        elif r < 0.12:
            e = gi_t + _dt.timedelta(seconds=rng.randrange(5, 200))
            extra.append((e, "INFO", "poll", "spont changes: U2.BLR.MILL.C.RUN, U2.GEN.P"))
    recs.extend(extra)
    recs.sort(key=lambda r: r[0])
    art = T.write_log(recs, fmt="{ts} [{level}] {source}: {message}")
    c.add(rel, art, fmt="log",
          scenario="管理信息大区遥测采集程序 9 月 2 日起的运行日志，总召唤按 5 分钟固定周期执行，"
                   "链路超时与数据库重试穿插其间；启动时把数据库连接串完整打印了出来",
          planted=[P("connection_string", dsn, "第2行"), P("credential", "Col#104Cj", "第2行 连接串", "遥测库 collector 口令"),
                   P("ip", R["ip"], "link 记录")],
          risks=["plaintext_credential"], features=[])


def _sql_errorlog(c, ctx):
    rel = "日志/scada-his/ERRORLOG.log"
    rng = c.rng(rel)
    S = ctx.SYS["scada"]
    recs = [(_dt.datetime(2026, 3, 9, 7, 58, 2), "Server", "spid8s", "服务器进程 ID 为 2216。"),
            (_dt.datetime(2026, 3, 9, 7, 58, 2), "Server", "spid8s", "系统制造商: 'HY-IPC'，系统型号: 'IPC-610L'。"),
            (_dt.datetime(2026, 3, 9, 7, 58, 3), "Server", "spid8s", "服务器在 %s 上侦听 [ 192.168.31.30 <ipv4> 1433]。" % S["host"])]
    t0 = _dt.datetime(2026, 3, 9, 8, 0, 0)
    for k, t in enumerate(_walk(rng, t0, 228, 120, 2400)):
        r = rng.random()
        if r < 0.35:
            recs.append((t, "Logon", "Logon", "用户 'sa' 登录失败。原因: 密码与所提供的登录名不匹配。 [客户端: 192.168.31.%d]"
                         % (41 + rng.randrange(4))))
        elif r < 0.5:
            recs.append((t, "spid%ds" % (50 + rng.randrange(40)), "Backup", "数据库已备份。数据库: SCADAHIS，创建日期(时间): 2025/11/20"))
        else:
            recs.append((t, "Logon", "Logon", "用户 '%s' 登录成功。连接: 非信任。 [客户端: 192.168.31.%d]"
                         % (S["admin"], 41 + rng.randrange(4))))
    recs.sort(key=lambda r: r[0])
    art = T.write_log(recs, fmt="{ts} {level:<10} {message}", millis=True, encoding="utf-16", crlf=True)
    c.add(rel, art, fmt="log",
          scenario="SCADA 历史服务器数据库引擎 3 月的 ERRORLOG（UTF-16），操作员站不断用 sa 尝试登录，等保 H-02 的证据",
          planted=[P("account", S["admin"], "登录成功记录"), P("account", "sa", "登录失败记录"),
                   P("host", S["host"], "第3行"), P("ip", "192.168.31.30", "第3行")],
          risks=["privileged_account_exposure"], features=["non_utf8_encoding"])


def _patrol_access_log(c, ctx):
    rel = "日志/patrol-nginx/access.log"
    rng = c.rng(rel)
    tok = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJwYXRyb2xfYWRtaW4ifQ.c2lnbmF0dXJlLWZpY3Rpb25hbA"
    paths = ["/api/v1/tasks/today", "/api/v1/points/upload", "/api/v1/user/profile", "/api/v1/defects", "/static/app.js"]
    lines = []
    t0 = _dt.datetime(2026, 9, 8, 7, 0, 0, tzinfo=_dt.timezone(_dt.timedelta(hours=8)))
    for k, t in enumerate(_walk(rng, t0, 240, 2, 90)):
        p = paths[rng.randrange(len(paths))]
        q = ("?token=%s" % tok) if k in (37, 151) else ""
        lines.append('10.31.%d.%d - - [%s] "GET %s%s HTTP/1.1" %d %d "-" "KyPatrol/3.4.2 (Android 13)"'
                     % (100 + rng.randrange(3), rng.randrange(2, 250), t.strftime("%d/%b/%Y:%H:%M:%S %z"), p, q,
                        200 if rng.random() > 0.05 else 401, rng.randrange(120, 9000)))
    art = T.write_text("\n".join(lines), ext="log")
    c.add(rel, art, fmt="log",
          scenario="巡检 App 后端 Nginx 9 月 8 日早班的访问日志，旧版本 App 把管理员令牌放在 URL 查询串里",
          planted=[P("credential", tok, "第 38 行查询串", "巡检后台管理员 JWT 令牌"), P("ip", lines[0].split(" ", 1)[0], "首行客户端地址")],
          risks=["plaintext_credential"], features=[])


# ---------------------------------------------------------------------- 配置
def _configs(c, ctx):
    S = ctx.SYS
    # 1 json
    rel = "巡检App/patrol-server/config/appsettings.json"
    jwt = "kY-patrol-jwt-6f1d2c9a7e3b4580aa17"
    ak, sk = ids.aws_example_keys()
    obj = {"server": {"port": 8080, "contextPath": "/api"},
           "db": {"host": "10.31.20.51", "port": 3306, "name": "patrol", "user": S["patrol"]["admin"],
                  "password": S["patrol"]["pw"]},
           "jwt": {"secret": jwt, "expireMinutes": 720},
           "push": {"endpoint": "https://push.kunyu-energy.example/v1", "accessKeyId": ak, "accessKeySecret": sk},
           "pms": {"baseUrl": "https://%s/openapi" % S["pms"]["host"], "appId": "patrol"}}
    c.add(rel, T.write_json(obj), fmt="json",
          scenario="巡检 App 后端的 appsettings.json，开发薛文提交到内部 Git 时把数据库口令、JWT 密钥和推送密钥一起提交了",
          planted=[P("credential", S["patrol"]["pw"], "db.password"), P("credential", jwt, "jwt.secret", "JWT 签名密钥"),
                   P("access_key", ak, "push.accessKeyId"), P("access_key", sk, "push.accessKeySecret"),
                   P("url", "https://push.kunyu-energy.example/v1", "push.endpoint")],
          risks=["plaintext_credential", "password_reuse"], features=["key_path_config"])
    # 2 yaml (.yml)
    rel = "实时库镜像/rtdb-mirror/application.yml"
    obj = {"mirror": {"mode": "receive", "ingest": {"bind": "%s:2049" % S["rtdb"]["mirror_ip"],
                                                    "allow_source": ctx.DEVICES["isolator"]["peer"],
                                                    "protocol": "isolator-push",
                                                    "comment": "只接收正向隔离装置外网侧单向推送的数据帧，其余来源一律拒绝"},
                      "listen": {"host": S["rtdb"]["mirror_ip"], "port": 5450},
                      "rest": {"port": 8086, "admin_user": "rtadmin", "admin_password": "RtAdm!n2023"}},
           "reader": {"user": S["rtdb"]["admin"], "password": S["rtdb"]["pw"]},
           "verify": {"cron": "0 2 * * *", "log": "/var/log/kyrtdb/verify.log"}}
    c.add(rel, T.write_yaml(obj, comments=["实时库镜像服务配置，尹磊 2026-06；镜像只收隔离装置推送，不回连主站"], ext="yml"), fmt="yaml",
          scenario="实时库镜像服务的 application.yml，镜像以 receive 模式只接收隔离装置推送、不配置任何指向主站的连接，"
                   "REST 管理口令和只读账号口令都是明文",
          planted=[P("credential", "RtAdm!n2023", "mirror.rest.admin_password", "镜像 REST 管理口令"),
                   P("credential", S["rtdb"]["pw"], "reader.password"),
                   P("ip", ctx.DEVICES["isolator"]["peer"], "mirror.ingest.allow_source（隔离装置外网侧）"),
                   P("account", "rtadmin", "mirror.rest.admin_user")],
          risks=["plaintext_credential", "password_reuse", "privileged_account_exposure"], features=["key_path_config"])
    # 3 yaml docker-compose
    rel = "视频平台/vms-deploy/docker-compose.yaml"
    obj = {"services": {"vms-web": {"image": "registry.kunyu-energy.example/vms/web:5.2.0", "ports": ["80:8080"],
                                    "environment": {"NVR_DEFAULT_USER": "admin", "NVR_DEFAULT_PASSWORD": ctx.PW["nvr"],
                                                    "DB_URL": "jdbc:postgresql://vms-db:5432/vms"}},
                        "vms-db": {"image": "registry.kunyu-energy.example/base/pg:14",
                                   "environment": {"POSTGRES_PASSWORD": "Vms#Db2024"}}}}
    c.add(rel, T.write_yaml(obj, comments=["青岑安防部署包，现场改过 NVR 默认口令变量"]), fmt="yaml",
          scenario="青岑安防交付的视频平台部署 compose 文件，NVR 出厂口令和数据库口令写在环境变量里",
          planted=[P("credential", ctx.PW["nvr"], "NVR_DEFAULT_PASSWORD"), P("credential", "Vms#Db2024", "POSTGRES_PASSWORD"),
                   P("host", "registry.kunyu-energy.example", "image")],
          risks=["default_or_weak_password", "plaintext_credential", "password_reuse"], features=["key_path_config"])
    # 4 toml
    rel = "数据采集/iec104-collector/collector.toml"
    obj = {"link": {"host": S["rtu"]["ip"], "port": 2404, "common_address": 1, "t1": 15, "t3": 20},
           "database": {"dsn": "postgresql://collector:Col#104Cj@10.31.20.60:5432/telemetry"},
           "maintenance": {"telnet_user": S["rtu"]["admin"], "telnet_password": S["rtu"]["pw"]}}
    c.add(rel, T.write_toml(obj, comments=["遥测采集程序配置，2026-09 黎晨"]), fmt="toml",
          scenario="遥测采集程序的 TOML 配置，除了库连接串，还保存了远动 RTU 的 Telnet 维护口令",
          planted=[P("connection_string", "postgresql://collector:Col#104Cj@10.31.20.60:5432/telemetry", "database.dsn"),
                   P("credential", S["rtu"]["pw"], "maintenance.telnet_password"), P("ip", S["rtu"]["ip"], "link.host")],
          risks=["plaintext_credential", "password_reuse"], features=["key_path_config"])
    # 5 xml
    rel = "两票系统/tickets-web/WEB-INF/classes/datasource.xml"
    root = ("datasources", {}, [("datasource", {"name": "ticketdb", "driver": "org.postgresql.Driver"},
                                  [("url", {}, "jdbc:postgresql://10.31.20.46:5432/ticketdb"),
                                   ("username", {}, S["ticket"]["admin"]), ("password", {}, S["ticket"]["pw"]),
                                   ("maxPool", {}, "30")])])
    c.add(rel, T.write_xml(root), fmt="xml",
          scenario="安全生产两票系统 Web 应用里的数据源 XML，部署包里的口令和生产环境一致",
          planted=[P("credential", S["ticket"]["pw"], "datasource/password"), P("account", S["ticket"]["admin"], "datasource/username"),
                   P("ip", "10.31.20.46", "datasource/url")],
          risks=["plaintext_credential", "privileged_account_exposure"], features=[])
    # 6 xml .config CRLF
    rel = "ERP/erp-portal/web.config"
    cs = "Data Source=%s:1521/ERPPRD;User Id=%s;Password=%s;" % (S["erp"]["ip"], S["erp"]["admin"], S["erp"]["pw"])
    root = ("configuration", {}, [("connectionStrings", {}, [("add", {"name": "ERP", "connectionString": cs,
                                                                     "providerName": "Oracle.ManagedDataAccess.Client"}, None)]),
                                  ("appSettings", {}, [("add", {"key": "SsoServer", "value": "https://sso.kunyu-energy.example"},
                                                        None)])])
    c.add(rel, T.write_xml(root, crlf=True, ext="config"), fmt="xml",
          scenario="ERP 门户站点的 web.config，财务部报障时 IIS 站点目录被整个拷给厂家，连接串未加密",
          planted=[P("connection_string", cs, "connectionStrings/add"), P("credential", S["erp"]["pw"], "connectionString"),
                   P("url", "https://sso.kunyu-energy.example", "appSettings")],
          risks=["plaintext_credential", "password_reuse"], features=[])
    # 7 ini GBK
    rel = "SCADA/工程师站/HisClient.ini"
    sec = [("服务器", [("地址", S["scada"]["ip"]), ("端口", "1433"), ("数据库", "SCADAHIS")]),
           ("登录", [("用户名", S["scada"]["admin"]), ("密码", S["scada"]["pw"]), ("记住密码", "1")]),
           ("显示", [("刷新周期", "5"), ("曲线保留天数", "30")])]
    c.add(rel, T.write_ini(sec, comments=["历史曲线客户端配置（工程师站 cj-scada-es01）"], encoding="gbk"), fmt="ini",
          scenario="SCADA 工程师站历史曲线客户端的 INI（GBK、CRLF），勾选了记住密码，口令以明文写在登录节",
          planted=[P("credential", S["scada"]["pw"], "[登录] 密码"), P("account", S["scada"]["admin"], "[登录] 用户名"),
                   P("ip", S["scada"]["ip"], "[服务器] 地址")],
          risks=["plaintext_credential", "password_reuse", "privileged_account_exposure"],
          features=["non_utf8_encoding"])
    # 8 cfg
    rel = "防病毒/cj-av01/update.cfg"
    sec = [("upstream", [("url", "http://10.31.10.35/avupdate/"), ("user", "avsync"), ("password", "avsync123")]),
           ("clients", [("range", ctx.NET["prod"]), ("push_hour", "03")])]
    c.add(rel, T.write_ini(sec, comment_prefix="#", crlf=False, ext="cfg"), fmt="cfg",
          scenario="安全 I 区防病毒服务器的病毒库同步配置，上游同步账号用的是弱口令",
          planted=[P("credential", "avsync123", "[upstream] password"), P("cidr", ctx.NET["prod"], "[clients] range"),
                   P("url", "http://10.31.10.35/avupdate/", "[upstream] url")],
          risks=["default_or_weak_password", "plaintext_credential"], features=["key_path_config"])
    # 9 cfg .cnf
    rel = "燃料管理/fuel-db/my.cnf"
    art = T.write_conf([("host", S["fuel"]["ip"]), ("user", S["fuel"]["admin"]), ("password", S["fuel"]["pw"])],
                       sep="=", sections=[("mysqld", [("bind-address", "0.0.0.0"), ("port", "3306"),
                                                      ("log-bin", "mysql-bin"), ("server-id", "32")])],
                       comments=["燃料库服务器 /etc/my.cnf，[client] 节方便运维免密登录"], ext="cnf")
    c.add(rel, art, fmt="cfg",
          scenario="燃料管理系统数据库服务器上的 my.cnf，为了免输口令在 client 节写了管理员账号口令",
          planted=[P("credential", S["fuel"]["pw"], "password"), P("account", S["fuel"]["admin"], "user"),
                   P("ip", S["fuel"]["ip"], "host")],
          risks=["plaintext_credential", "password_reuse", "privileged_account_exposure"], features=["key_path_config"])
    # 10 conf
    rel = "信息中心/syslog/rsyslog-forward.conf"
    art = T.write_conf([("*.*", "@@10.31.10.113:514"), ("local7.*", "@@logaudit.kunyu-energy.example:6514"),
                        ("$ActionQueueFileName", "fwdRule1"), ("$ActionQueueType", "LinkedList")], sep=" ",
                       comments=["网络设备与服务器日志转发到日志审计（段鹏 2026-04）"])
    c.add(rel, art, fmt="conf",
          scenario="信息中心日志汇聚服务器的 rsyslog 转发配置，段鹏 4 月为等保整改接入日志审计时写",
          planted=[P("ip", "10.31.10.113", "*.* 转发"), P("host", "logaudit.kunyu-energy.example", "local7 转发")],
          risks=[], features=[])
    # 11 properties
    rel = "生产管理系统/pms-service/application.properties"
    # 工具包问题：write_properties 会把值里的 ! 转义成 \!，而抽取端不反转义，口令无法核验；这里手写（值内 ! 无需转义）
    props = [("spring.datasource.url", "jdbc:oracle:thin:@%s:1521/PMSDB" % S["pms"]["ip"]),
             ("spring.datasource.username", S["pms"]["admin"]), ("spring.datasource.password", S["pms"]["pw"]),
             ("rtdb.mirror.url", "http://%s:8086/api/v2/" % S["rtdb"]["mirror_ip"]),
             ("rtdb.mirror.user", S["rtdb"]["admin"]), ("rtdb.mirror.password", S["rtdb"]["pw"])]
    body = "# 生产管理系统服务配置（澜拓电力交付）\n" + "".join("%s=%s\n" % kv for kv in props)
    art = T.write_text(body, ext="properties", marker_prefix="# ")
    c.add(rel, art, fmt="properties",
          scenario="生产管理系统后端的 Spring 配置，澜拓电力交付时包含 PMS 数据库和实时库镜像两套口令",
          planted=[P("credential", S["pms"]["pw"], "spring.datasource.password"),
                   P("credential", S["rtdb"]["pw"], "rtdb.mirror.password"), P("ip", S["pms"]["ip"], "spring.datasource.url")],
          risks=["plaintext_credential", "password_reuse"], features=["key_path_config"])
    # 12 env
    rel = "巡检App/patrol-push/.env"
    oak, osk = ids.aliyun_keys(c.rng(rel))
    art = T.write_env([("PUSH_GATEWAY", "https://push.kunyu-energy.example/v1"),
                       ("PUSH_CALLBACK", "https://patrol.kunyu-energy.example/api/push/ack"),
                       ("PUSH_CHANNEL", "sms"), ("SMS_ACCESS_KEY_ID", oak), ("SMS_ACCESS_KEY_SECRET", osk),
                       ("SMS_SIGN", "坤舆能源"), ("SMS_TEMPLATE_OFFLINE", "SMS_4812"),
                       ("REDIS_URL", "redis://:Redis#Patrol9@10.31.20.53:6379/2"),
                       ("LOG_LEVEL", "info"), ("OFFLINE_RETRY_MAX", "5")],
                      comments=["巡检推送服务环境变量（薛文 2026-08 整理）"])
    c.add(rel, art, fmt="env",
          scenario="巡检推送服务的 .env，包含推送网关与回调地址、短信通道密钥、Redis 口令和日志级别等运行参数，被打进了 Docker 镜像",
          planted=[P("access_key", oak, "SMS_ACCESS_KEY_ID"), P("access_key", osk, "SMS_ACCESS_KEY_SECRET"),
                   P("url", "https://push.kunyu-energy.example/v1", "PUSH_GATEWAY"),
                   P("url", "https://patrol.kunyu-energy.example/api/push/ack", "PUSH_CALLBACK"),
                   P("connection_string", "redis://:Redis#Patrol9@10.31.20.53:6379/2", "REDIS_URL")],
          risks=["plaintext_credential"], features=["key_path_config"])
    # 13 conf CRLF：NVR 批量配置（厂家工具导出）
    rel = "视频平台/NVR批量配置/nvr-batch.conf"
    pairs = []
    for k in range(1, 7):
        pairs += [("nvr%02d.ip" % k, "10.31.40.%d" % (20 + k)), ("nvr%02d.user" % k, "admin"),
                  ("nvr%02d.pass" % k, ctx.PW["nvr"])]
    art = T.write_conf(pairs, sep="=", crlf=True, comments=["青岑安防批量配置工具导出，2026-05"])
    c.add(rel, art, fmt="conf",
          scenario="青岑安防维保人员 5 月用批量配置工具导出的 6 台 NVR 连接清单（Windows 工具，CRLF），全部是出厂口令",
          planted=[P("credential", ctx.PW["nvr"], "nvr01.pass 等"), P("ip", "10.31.40.21", "nvr01.ip")],
          risks=["default_or_weak_password", "password_reuse", "plaintext_credential"], features=[])
    # plist
    rel = "巡检App/ios/KyPatrol-Config.plist"
    obj = {"APIBaseURL": "https://%s/api" % S["patrol"]["host"], "DebugAccount": "patrol_test",
           "DebugPassword": "Test#Patrol01", "PushAppKey": "kypatrol-ios-2b7e9c", "BuildNumber": 342}
    c.add(rel, write_plist(obj), fmt="plist",
          scenario="巡检 App iOS 工程里的配置 plist，测试包把调试账号口令留在了里面",
          planted=[P("credential", "Test#Patrol01", "DebugPassword"), P("account", "patrol_test", "DebugAccount"),
                   P("url", "https://%s/api" % S["patrol"]["host"], "APIBaseURL")],
          risks=["plaintext_credential"], features=[])
