"""纯文本、表格文本、日志与配置文件。"""
from __future__ import annotations

import datetime as _dt

from fmtkit import ids
from fmtkit import textfmt as T
from fmtkit.opsfmt import write_plist

from ._util import MARK, P, walk

APP_TOKEN = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJoYWxsX2FwcF9hZG1pbiJ9.ZmljdGlvbmFsLXNpZ25hdHVyZS1qeQ"


def build(c, ctx):
    _noc_handover_gbk(c, ctx)
    _operator_export_utf16(c, ctx)
    _dns_md(c, ctx)
    _bras_rst(c, ctx)
    _app_adoc(c, ctx)
    _hosts_noext(c, ctx)
    _cdr_csv(c, ctx)
    _radacct_csv(c, ctx)
    _cell_params_tsv(c, ctx)
    _noc_duty_log(c, ctx)
    _radius_log(c, ctx)
    _bras_syslog(c, ctx)
    _sigmon_log(c, ctx)
    _smpp_log(c, ctx)
    _app_access_log(c, ctx)
    _configs(c, ctx)


# ---------------------------------------------------------------------- 文档类文本
def _noc_handover_gbk(c, ctx):
    rel = "网络运维中心/网管中心交接班记录（2026-10-17割接夜）.txt"
    DV = ctx.DEVICES
    text = "\n".join([
        "九域通信沧澜分公司 网管中心交接班记录",
        "日期：2026-10-17  夜班（20:30-08:30）  交班：冯雅琴  接班：蔡明轩",
        "",
        "一、割接情况（CHG-2026-10-0412 高新区 BRAS 扩容）",
        "  00:32 割接前数据采集完成：在线 40812 户，地址池利用率 83%，AAA 认证成功率 99.6%。",
        "  01:05 澄峰网络邵启明到场插板，新业务板 02:11 状态 Normal。",
        "  02:46 BRAS 切换 RADIUS 组 rad-gx-v2，首批 20 户拨测成功。",
        "  03:58 分批下线重拨完成，在线恢复到 39540 户（96.9%）。",
        "  05:12 收到投诉工单 3 张，均为路由器需重启，已回访。",
        "",
        "二、遗留问题",
        "  1. %s 上联迁移后 TACACS 服务器 %s 对其认证超时，" % (DV["olt"]["name"], DV["tacacs"]["ip"]),
        "     临时用本地应急账号 netops 登录，口令 %s，白班请庞宇查 TACACS 客户端配置。" % ctx.PW["net"],
        "  2. OMC 上 CL-GX-OLT-04 有 2 条光功率低告警未清除，已派单远拓工程。",
        "  3. 割接报告草稿在共享盘 \\\\fs01\\网络运维中心\\割接\\2026-10-17-BRAS\\ 目录。",
        "",
        "三、其他",
        "  07:40 DNS 递归集群查询量正常，无告警。",
        "  值班电话 0739-86120500 已转接到蔡明轩手机。",
        "",
        "交班人：冯雅琴    接班人：蔡明轩",
    ])
    art = T.write_text(text, encoding="gbk", crlf=True)
    c.add(rel, art, fmt="txt",
          scenario="网管中心值班长冯雅琴 10 月 17 日割接夜下班前写的交接班记录（记事本 ANSI），遗留问题里写了设备应急账号口令",
          planted=[P("credential", ctx.PW["net"], "二、遗留问题 第1条", "网络设备 netops 应急口令"),
                   P("host", DV["olt"]["name"], "二、遗留问题 第1条"), P("ip", DV["tacacs"]["ip"], "二、遗留问题 第1条"),
                   P("account", "netops", "二、遗留问题 第1条"), P("phone", "0739-86120500", "三、其他"),
                   P("person", "冯雅琴", "交班人")],
          risks=["plaintext_credential", "password_reuse", "default_or_weak_password",
                 "external_reference_honeytoken"],
          features=["non_utf8_encoding", "unc_path"])


def _operator_export_utf16(c, ctx):
    rel = "客户服务中心/CRM营业员工号导出（2026-09-30）.txt"
    # 全部营业员来自画像里的统一营业员表（工号—姓名—厅店全行业一致）
    paused = {ctx.OPERATORS[17]["op_id"], ctx.OPERATORS[41]["op_id"]}
    lines = ["工号\t姓名\t所属厅店\t手机\t身份证号\t角色\t状态"]
    recs = []
    for o in ctx.OPERATORS:
        state = "暂停" if o["op_id"] in paused else "正常"
        lines.append("\t".join([o["op_id"], o["name"], o["hall"], o["mobile"], o["id_card"], o["role"], state]))
        recs.append((o["name"], o["mobile"], o["id_card"]))
    art = T.write_text("\n".join(lines), encoding="utf-16", bom=True, crlf=True)
    pl = []
    for n, mob, idc in recs[:12]:
        pl += [P("person", n, "导出行"), P("phone", mob, "导出行"), P("id_card", idc, "导出行")]
    chief = ctx.op_of_hall("高新区信通路营业厅", "店长")
    pl += [P("id_card", chief["id_card"], "导出行（%s %s）" % (chief["op_id"], chief["name"])),
           P("account", chief["op_id"], "导出行（%s）" % chief["name"])]
    c.add(rel, art, fmt="txt",
          scenario="客户服务中心实名制稽核组柳青 9 月底从 CRM 导出的营业员工号清单（Unicode 文本），含营业员身份证号与手机号，"
                   "工号与厅店的对应关系以统一营业员表为准",
          planted=pl, risks=["bulk_pii_exposure"], features=["non_utf8_encoding"])


def _dns_md(c, ctx):
    rel = "网络运维中心/DNS递归集群部署与RRL配置说明.md"
    S = ctx.SYS["dns"]
    rndc = "hR4mJ9x2Qv7LcT1pWz8NyB3sKd6FgA0e"
    blocks = [
        ("p", "城域网递归 DNS 由四台 BIND 9 服务器组成，前置 LVS 负载均衡，对外服务地址为 10.131.10.50。"
              "本说明在 7 月 14 日随机前缀攻击故障后更新，补充了 RRL 与 rndc 远程管理配置。"),
        ("h2", "一、服务器"),
        ("table", ["主机", "地址", "角色"],
         [[S["host"], S["ip"], "递归主用"], ["dns02." + ctx.D, "10.131.10.54", "递归主用"],
          ["dns03." + ctx.D, "10.131.10.55", "递归备用"], ["dns04." + ctx.D, "10.131.10.56", "递归备用"]]),
        ("h2", "二、RRL 参数"),
        ("code", "rate-limit {\n    responses-per-second 20;\n    nxdomains-per-second 10;\n    window 5;\n};", "text"),
        ("h2", "三、rndc 远程管理"),
        ("p", "四台服务器共用一把 rndc 密钥，由运维终端集中执行 rndc flush 与 rndc stats："),
        ("code", 'key "rndc-key" {\n    algorithm hmac-sha256;\n    secret "%s";\n};' % rndc, "text"),
        ("p", "运维登录：ssh %s@%s，口令 %s（整改前临时方式，8 月后改为经堡垒机登录）。" % (S["admin"], S["ip"], S["pw"])),
        ("h2", "四、监控"),
        ("ul", ["查询量与成功率每分钟采集到信令监测大屏", "单一域名并发查询超过 2000 时告警", "负责人：魏一鸣 %s" % ctx.person("魏一鸣")["mobile"]]),
    ]
    art = T.write_md(blocks, title="DNS 递归集群部署与 RRL 配置说明")
    c.add(rel, art, fmt="md",
          scenario="DNS 工程师魏一鸣在故障整改后更新、放在运维 Git 仓库里的递归集群说明（Markdown），贴了 rndc 共享密钥和登录口令",
          planted=[P("credential", rndc, "三、rndc 代码块", "四台递归服务器共用 rndc 密钥"),
                   P("credential", S["pw"], "三、运维登录", "DNS 服务器 dnsops 口令"), P("account", S["admin"], "三、运维登录"),
                   P("ip", S["ip"], "一、服务器表格"), P("ip", "10.131.10.50", "正文"),
                   P("phone", ctx.person("魏一鸣")["mobile"], "四、监控")],
          risks=["plaintext_credential", "privileged_account_exposure", "password_reuse"], features=[])


def _bras_rst(c, ctx):
    rel = "运维手册/BRAS与OLT日常巡检手册.rst"
    B, O = ctx.DEVICES["bras"], ctx.DEVICES["olt"]
    blocks = [
        ("p", "本手册适用于高新区 %s（%s）及下挂 OLT，宽带接入组每日 9:00 巡检，结果填写到 ITSM 巡检工单。" % (B["name"], B["ip"])),
        ("h2", "登录"),
        ("p", "正常情况下经 TACACS+ 用个人域账号登录；TACACS 不可用时使用本地应急账号："),
        ("code", "ssh netops@%s\n# 口令：%s\nsuper\n# super 口令：%s" % (B["ip"], ctx.PW["net"], "Bras#Sup2021"), "text"),
        ("h2", "BRAS 巡检命令"),
        ("ol", ["display access-user online-total", "display ip pool usage", "display radius-server configuration",
                "display cpu-usage", "display alarm active"]),
        ("h2", "OLT 巡检"),
        ("p", "OLT %s（%s）使用本地账号 root 登录，重点关注 PON 口光功率与 ONU 掉线数。" % (O["name"], O["ip"])),
        ("table", ["项目", "正常", "异常处理"],
         [["地址池利用率", "低于 85%", "扩池或分流，通知 IP 组苏婉清"], ["RADIUS 认证", "主用 Up", "检查 AAA 与共享密钥"],
          ["ONU 掉线", "每 PON 口少于 5 个", "派单远拓工程"]]),
    ]
    art = T.write_rst(blocks, title="BRAS 与 OLT 日常巡检手册")
    c.add(rel, art, fmt="rst",
          scenario="宽带接入组程子昂整理的 BRAS 与 OLT 巡检手册（Sphinx 源文件），登录一节写了应急账号与 super 口令",
          planted=[P("credential", ctx.PW["net"], "登录 代码块", "BRAS netops 应急口令"),
                   P("credential", "Bras#Sup2021", "登录 代码块", "BRAS super 口令"),
                   P("ip", B["ip"], "正文"), P("ip", O["ip"], "OLT 巡检"), P("account", "netops", "登录 代码块")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse", "privileged_account_exposure"],
          features=[])


def _app_adoc(c, ctx):
    rel = "营业厅App/掌上营业厅App后端部署手册.adoc"
    blocks = [
        ("p", "掌上营业厅 App 后端（app-api.%s）部署在 IT 支撑网 10.131.20.60—62，三节点经 Nginx 负载均衡，"
              "对外经 IDC 出口防火墙发布 /api/app/ 路径。" % ctx.D),
        ("h2", "数据库"),
        ("code", "spring.datasource.url=jdbc:mysql://10.131.20.65:3306/hallapp?useSSL=true\n"
                 "spring.datasource.username=hallapp\nspring.datasource.password=App#Db2025\n"
                 "crm.gateway.url=https://%s/esb\ncrm.gateway.password=%s" % (ctx.SYS["crm"]["host"], ctx.PW["crm"]),
         "properties"),
        ("h2", "节点"),
        ("table", ["节点", "地址", "端口"], [["app-api01", "10.131.20.60", "8080"], ["app-api02", "10.131.20.61", "8080"],
                                         ["app-api03", "10.131.20.62", "8080"], ["app-db01", "10.131.20.65", "3306"]]),
        ("h2", "发布"),
        ("ol", ["打包：./gradlew bootJar", "经堡垒机上传到三台节点 /opt/hallapp/", "逐台 systemctl restart hallapp 并观察 5 分钟"]),
        ("p", "发布负责人：陆欣妍（%s）。" % ctx.person("陆欣妍")["email"]),
    ]
    art = T.write_adoc(blocks, title="掌上营业厅 App 后端部署手册", author="陆欣妍")
    c.add(rel, art, fmt="adoc",
          scenario="陆欣妍为掌上营业厅 App 后端交接给运维写的 AsciiDoc 部署手册，配置一节把带 App 库口令的 appsettings 片段整段贴了进去",
          planted=[P("credential", "App#Db2025", "数据库 代码块", "营业厅 App 数据库口令"),
                   P("credential", ctx.PW["crm"], "数据库 代码块", "CRM ESB 网关口令"), P("account", "hallapp", "数据库 代码块"),
                   P("ip", "10.131.20.65", "节点表"), P("email", ctx.person("陆欣妍")["email"], "发布")],
          risks=["plaintext_credential", "password_reuse"], features=[])


def _hosts_noext(c, ctx):
    rel = "网络运维中心/运维终端hosts/hosts"
    lines = ["# 网管中心运维终端 hosts（DNS 故障应急时使用，2026-07-15 魏一鸣更新）", "127.0.0.1       localhost", ""]
    for s in ctx.SYSTEMS:
        lines.append("%-15s %s" % (s["ip"], s["host"]))
    for d in ("cr", "bras", "agg", "olt", "idc_fw"):
        lines.append("%-15s %s.%s" % (ctx.DEVICES[d]["ip"], ctx.DEVICES[d]["name"].lower(), ctx.MGMT))
    lines += ["%-15s %s" % (ctx.DEVICES["vpn"]["ip"], ctx.DEVICES["vpn"]["host"]), "10.131.10.50    resolver." + ctx.D]
    art = T.write_noext("\n".join(lines) + "\n")
    c.add(rel, art, fmt="noext",
          scenario="DNS 故障当晚网管中心运维终端临时启用、后来一直没删的 hosts 文件，列出了全部支撑系统与设备管理地址",
          planted=[P("host", ctx.SYS["billing"]["host"], "hosts"), P("ip", ctx.SYS["billing"]["ip"], "hosts"),
                   P("host", ctx.SYS["5gc"]["host"], "hosts"), P("ip", ctx.SYS["sig"]["ip"], "hosts"),
                   P("domain", ctx.MGMT, "hosts")],
          risks=[], features=[])


def _cdr_csv(c, ctx):
    rel = "计费/2026年9月语音话单抽样（稽核用）.csv"
    rng = c.rng(rel)
    pool = [ids.mobile(rng) for _ in range(160)]
    cells = ["CL-GX-%03d-%d" % (10 + k, k % 3 + 1) for k in range(40)]
    rows = []
    t = _dt.datetime(2026, 9, 12, 0, 3)
    for k in range(600):
        t += _dt.timedelta(seconds=rng.randrange(20, 260))
        a, b = pool[rng.randrange(160)], pool[rng.randrange(160)]
        dur = rng.randrange(3, 1800)
        rows.append([t.strftime("%Y-%m-%d %H:%M:%S"), a, b, dur, cells[rng.randrange(40)],
                     "VoLTE" if rng.random() > 0.2 else "CS", "%.2f" % (0.1 * ((dur + 59) // 60)) if k % 4 else "0.00"])
    art = T.write_csv(rows, header=["开始时间", "主叫号码", "被叫号码", "时长（秒）", "主叫小区", "承载", "费用（元）"],
                      encoding="gbk")
    pl = []
    for r in rows[:12]:
        pl += [P("phone", r[1], "数据行 主叫"), P("phone", r[2], "数据行 被叫")]
    c.add(rel, art, fmt="csv",
          scenario="计费数据库管理员费俊岭为季度计费稽核从话单库抽取的 9 月 12 日语音详单 600 条（GBK），含主被叫号码与小区",
          planted=pl, risks=["bulk_pii_exposure"], features=["large_table", "non_utf8_encoding"])


def _radacct_csv(c, ctx):
    rel = "AAA平台/radacct导出-高新区BRAS（2026-10-16）.csv"
    rng = c.rng(rel)
    rows = []
    t = _dt.datetime(2026, 10, 16, 18, 0)
    accts = []
    for k in range(120):
        t += _dt.timedelta(seconds=rng.randrange(10, 300))
        u = "0739%08d@gx" % rng.randrange(10 ** 8)
        mac = ids.mac_address(rng, style="dash")
        ip = "198.51.100.%d" % (2 + rng.randrange(250))
        tel = ids.mobile(rng)
        accts.append((u, mac, ip, tel))
        rows.append([u, tel, ctx.DEVICES["bras"]["ip"], "Eth-Trunk1.%d" % (100 + k % 40), mac, ip,
                     t.strftime("%Y-%m-%d %H:%M:%S"), rng.randrange(60, 20000), rng.randrange(10 ** 6, 10 ** 9),
                     "User-Request" if rng.random() > 0.1 else "Lost-Carrier"])
    art = T.write_csv(rows, header=["username", "contact_mobile", "nasipaddress", "nasportid", "callingstationid", "framedipaddress",
                                    "acctstarttime", "acctsessiontime", "acctoutputoctets", "acctterminatecause"])
    c.add(rel, art, fmt="csv",
          scenario="AAA 管理员韩旭割接前一天导出的高新区 BRAS 宽带会话记录（关联了装机联系电话），作为割接前后在线用户对比基线",
          planted=[P("account", a[0], "username 列") for a in accts[:4]] +
                  [P("mac", a[1], "callingstationid 列") for a in accts[:4]] +
                  [P("phone", a[3], "contact_mobile 列") for a in accts[:6]] +
                  [P("ip", accts[0][2], "framedipaddress 列"), P("ip", ctx.DEVICES["bras"]["ip"], "nasipaddress 列")],
          risks=["bulk_pii_exposure"], features=[])


def _cell_params_tsv(c, ctx):
    rel = "无线网络优化中心/高新区5G基站工参表.tsv"
    rng = c.rng(rel)
    rows = []
    for k in range(150):
        rows.append(["CL-GX-%03d" % (10 + k // 3), 520000 + (k // 3) * 37, k % 3 + 1, rng.randrange(0, 1008),
                     "%.6f" % (113.9 + rng.random() * 0.12), "%.6f" % (27.8 + rng.random() * 0.09),
                     ["3.5G", "2.6G", "4.9G"][k % 3], "172.22.40.%d" % (10 + k // 3)])
    head = "# 导出自 %s（%s），账号 %s，导出人 卓雅，2026-10-22" % (ctx.SYS["omc"]["host"], ctx.SYS["omc"]["ip"],
                                                           ctx.SYS["omc"]["admin"])
    art = T.write_tsv(rows, header=["站名", "gNodeB ID", "小区号", "PCI", "经度", "纬度", "频段", "基站 OAM 地址"])
    art = T.write_text(head + "\n" + art.data.decode("utf-8").split("\n", 1)[1], ext="tsv")
    c.add(rel, art, fmt="tsv",
          scenario="无线优化工程师卓雅 10 月为规划院从 OMC 导出的高新区 5G 基站工参，文件头记了导出用的 OMC 共用账号",
          planted=[P("account", ctx.SYS["omc"]["admin"], "文件头注释"), P("host", ctx.SYS["omc"]["host"], "文件头注释"),
                   P("ip", "172.22.40.10", "基站 OAM 地址列")],
          risks=["privileged_account_exposure"], features=[])


# ---------------------------------------------------------------------- 日志
def _noc_duty_log(c, ctx):
    rel = "网络运维中心/OMC告警处理值班日志（2026年10月上旬）.log"
    rng = c.rng(rel)
    names = ["冯雅琴", "蔡明轩", "潘振宇"]
    DV = ctx.DEVICES

    def duty(t):
        # 白班 08:30—20:30 三班轮换；夜班顺延一人
        i = (t.day + (t.month - 1) * 31) % 3
        return names[(i + (0 if 8 <= t.hour < 20 else 1)) % 3]

    def bras_online(t):
        # 宽带在线用户昼夜曲线：凌晨低谷、晚高峰抬头（万户），叠加小幅波动
        profile = {0: 33.5, 2: 24.8, 4: 22.6, 6: 22.1, 8: 26.4, 10: 28.9, 12: 30.2, 14: 30.8,
                   16: 32.5, 18: 36.9, 20: 40.8, 22: 39.6}
        base = profile[t.hour // 2 * 2]
        return int(round((base + rng.uniform(-0.8, 0.8)) * 1000))

    recs = []
    alm_no = [1000]
    gd_no = [3700]
    level_CN = {"WARN": "次要", "CRIT": "主要"}

    def raise_alarm(t, kind, detail, level="WARN"):
        alm_no[0] += 1
        aid = "ALM1010-%04d" % alm_no[0]
        gd = "GD-2026-10%02d-%04d" % (t.day, gd_no[0] + t.day * 13 + alm_no[0] % 40)
        gd_no[0] += 1
        recs.append((t, level, duty(t), "告警 %s [%s] %s 级别:%s %s（工单 %s）"
                     % (aid, detail[0], detail[1], level_CN[level], detail[2], gd)))
        return aid, gd

    # 每日例行指标与交接
    for day in range(1, 11):
        for hh, mm in ((2, 10), (5, 30), (8, 5), (12, 10), (16, 25), (20, 5), (23, 40)):
            t = _dt.datetime(2026, 10, day, hh, mm, rng.randrange(12, 50))
            recs.append((t, "INFO", duty(t), "BRAS 在线用户 %d 户，地址池利用率 %.1f%%"
                         % (bras_online(t), 48 + (t.hour - 6) * 2.1 + rng.uniform(-2, 2))))
        t = _dt.datetime(2026, 10, day, 10, 30, rng.randrange(60))
        recs.append((t, "INFO", duty(t), "DNS 递归集群查询量 %d 次/秒（日累计 %.1f 亿次），成功率 99.9%d%%"
                     % (4300 + rng.randrange(2400) if day in (1, 2, 3, 7, 8) else 7600 + rng.randrange(3100),
                        1.4 + rng.random() * 1.6 if day in (1, 2, 3, 7, 8) else 2.9 + rng.random() * 1.4,
                        rng.randrange(2, 9))))
        t = _dt.datetime(2026, 10, day, 21, 15, rng.randrange(60))
        recs.append((t, "INFO", duty(t), "DNS 晚高峰递归查询量峰值 %d 次/秒（20:12 出现），缓存命中率 %.1f%%"
                     % (9800 + rng.randrange(2600) if day in (1, 2, 3, 7, 8) else 12400 + rng.randrange(2800),
                        61 + rng.random() * 9)))
        t = _dt.datetime(2026, 10, day, 11, 5, rng.randrange(60))
        ok = 99.7 + rng.random() * 0.29
        recs.append((t, "INFO", duty(t), "5GC AMF 注册成功率 %.2f%%，N2 接口时延 %.1f ms" % (ok, 11 + rng.random() * 6)))
        t = _dt.datetime(2026, 10, day, 8, 30 if day % 2 else 20, 30)
        recs.append((t, "INFO", duty(t), "交接班：OMC 未清除告警 %d 条，其中主要告警 %d 条，昨日工单回单 %d 张"
                     % (7 + rng.randrange(9), rng.randrange(3), 9 + rng.randrange(12))))
        t = _dt.datetime(2026, 10, day, 9 if day % 2 else 21, 45, rng.randrange(50))
        recs.append((t, "INFO", duty(t), "机房动环巡视：通信楼 A/B 变配电正常，蓄电池 %.1f V，3 号机房空调回风 %.1f ℃，"
                                        "无水浸与烟感告警" % (53.4 + rng.random(), 24 + rng.random() * 2)))
        t = _dt.datetime(2026, 10, day, 23, 55, rng.randrange(50))
        recs.append((t, "INFO", duty(t), "当日告警小结：新增 %d 条，清除 %d 条，遗留待处理 %d 条；详见日结报表"
                     % (5 + rng.randrange(6), 4 + rng.randrange(6), 2 + rng.randrange(4))))

    # 光功率低告警：每天 1—2 条，派单后数小时清除
    for day, cnt in ((1, 1), (2, 2), (3, 1), (4, 1), (5, 2), (6, 1), (7, 1), (8, 2), (9, 1), (10, 2)):
        for j in range(cnt):
            t = _dt.datetime(2026, 10, day, rng.choice([1, 5, 9, 14, 17, 22]), rng.randrange(60), rng.randrange(60))
            olt = "CL-GX-OLT-%02d" % (3 + rng.randrange(5)) if rng.random() < 0.7 else DV["olt"]["name"]
            port = "%d/%d/%d" % (0, rng.randrange(1, 9), rng.randrange(16))
            onu = 3 + rng.randrange(20)
            aid, gd = raise_alarm(t, "opt", (olt, "PON 口 %s 光功率低（-%d.%d dBm，ONU 掉线 %d 个）"
                                             % (port, 24 + rng.randrange(6), rng.randrange(10), onu), "已派单远拓工程"))
            t2 = t + _dt.timedelta(minutes=90 + rng.randrange(400))
            if t2.day <= 10:
                recs.append((t2, "INFO", duty(t2), "告警 %s 清除 [%s] PON 口 %s 光功率恢复（-%d.%d dBm），"
                                                     "远拓工程现场整改尾纤，工单 %s 回单"
                                             % (aid, olt, port, 17 + rng.randrange(6), rng.randrange(10), gd)))

    # 基站市电停电：集中在 4—6 日强对流天气，其余零星
    stations = [("CL-LJ-014", "临江城关二中"), ("CL-LJ-032", "临江白沙湾"), ("CL-QC-007", "青川青龙岭"),
                ("CL-QC-021", "青川茶场"), ("CL-LC-058", "老城西关"), ("CL-BH-011", "滨湖渔村")]
    for day, st_cnt in ((1, 1), (2, 0), (3, 1), (4, 3), (5, 2), (6, 2), (7, 1), (8, 1), (9, 0), (10, 1)):
        for j in range(st_cnt):
            t = _dt.datetime(2026, 10, day, rng.choice([0, 1, 2, 3, 6, 13, 15, 18, 19]), rng.randrange(60), rng.randrange(60))
            st, place = stations[rng.randrange(len(stations))]
            aid, gd = raise_alarm(t, "power", (st, "RRU 市电停电（站址：%s，电池剩余 %d 分钟）"
                                               % (place, 180 + rng.randrange(160)), "通知代维"))
            t2 = t + _dt.timedelta(minutes=45 + rng.randrange(300))
            if t2.day <= 10:
                recs.append((t2, "INFO", duty(t2), "告警 %s 自动清除 [%s] %s 市电恢复，退服 %d 分钟，"
                                                   "未超代维时限，工单 %s 已回单"
                             % (aid, st, place, int((t2 - t).total_seconds() // 60), gd)))

    # 传输环单纤中断：10 天内 2 起，带倒换与抢修
    for t, ring, node in ((_dt.datetime(2026, 10, 3, 2, 14, 31), "高新区环", "3 号节点"),
                          (_dt.datetime(2026, 10, 9, 16, 47, 8), "临江环", "7 号节点")):
        aid, gd = raise_alarm(t, "fiber", ("CL-TR-%s" % node[:1], "传输环 %s %s 单纤中断（RLOSS），业务已倒换至备用路由"
                                           % (ring, node), "已派单抢修"), level="CRIT")
        t2 = t + _dt.timedelta(hours=5 if t.day == 3 else 3, minutes=rng.randrange(60))
        recs.append((t2, "INFO", duty(t2), "告警 %s 清除 [%s] 传输环 %s %s 纤芯熔接完成，倒换回切正常，工单 %s 回单"
                     % (aid, "CL-TR-" + node[:1], ring, node, gd)))

    # 其他独立事件（手写）
    others = [
        (_dt.datetime(2026, 10, 1, 9, 40, 12), "INFO", "国庆保障专项巡视开始：OMC 全网告警 312 条（主要 4 条），"
                                                      "现网设备巡检无异常", "冯雅琴"),
        (_dt.datetime(2026, 10, 1, 21, 5, 44), "INFO", "核心网 OAM 巡视：AMF/SMF/UPF 负载正常，N4 会话 41.2 万", "潘振宇"),
        (_dt.datetime(2026, 10, 2, 13, 22, 5), "WARN", "OMC 性能库磁盘使用率 86%，已清理 9 月上旬性能文件 42 GB",
         "潘振宇"),
        (_dt.datetime(2026, 10, 4, 11, 3, 37), "WARN", "CL-BH-011 机房空调高温告警（36.8 ℃），已通知代维开启备用空调",
         "蔡明轩"),
        (_dt.datetime(2026, 10, 4, 14, 26, 19), "INFO", "告警清除 [CL-BH-011] 机房温度恢复 27.4 ℃，备用空调运行正常",
         "蔡明轩"),
        (_dt.datetime(2026, 10, 6, 8, 12, 41), "WARN", "5GC AMF 注册成功率降至 98.42%（门限 99%），持续 12 分钟，"
                                                      "卫宸浩定位为凌晨批量拨测残留会话集中重连引发，已恢复", "蔡明轩"),
        (_dt.datetime(2026, 10, 6, 8, 35, 2), "INFO", "5GC AMF 注册成功率恢复 99.91%，未影响用户", "蔡明轩"),
        (_dt.datetime(2026, 10, 7, 9, 2, 18), "INFO", "国庆保障专项巡视：重保基站 38 个全部在线，应急通信车 2 台待命",
         "冯雅琴"),
        (_dt.datetime(2026, 10, 8, 5, 17, 55), "WARN", "CL-GX-AGG-SW01 端口 XGE1/0/47 CRC 错误计数增长，"
                                                      "通知苏婉清核查光模块", "蔡明轩"),
        (_dt.datetime(2026, 10, 8, 10, 41, 27), "INFO", "苏婉清更换 XGE1/0/47 光模块完成，CRC 计数清零，告警未再出现",
         "冯雅琴"),
        (_dt.datetime(2026, 10, 9, 19, 8, 6), "WARN", "AAU 驻波比告警 [CL-GX-071 3 扇区 VSWR 1.9]，已派单远拓工程",
         "潘振宇"),
        (_dt.datetime(2026, 10, 10, 0, 24, 33), "INFO", "告警清除 [CL-GX-071] 馈线接头渗水处理后驻波恢复 1.3",
         "冯雅琴"),
        (_dt.datetime(2026, 10, 10, 21, 47, 15), "INFO", "割接前数据预采集完成：BRAS 会话 41.2 万，AAA 认证成功率 99.6%，"
                                                        "明细见割接方案附件", "冯雅琴"),
    ]
    for t, lv, msg, who in others:
        recs.append((t, lv, who, msg))

    recs += [(_dt.datetime(2026, 10, 5, 15, 20, 0), "INFO", "潘振宇",
              "澄峰网络要求核对 OMC 北向 SNMP 团体名，当前 ro=%s rw=%s" % (ctx.PW["snmp_ro"], ctx.PW["snmp_rw"])),
             (_dt.datetime(2026, 10, 8, 2, 40, 0), "WARN", "蔡明轩",
              "OMC 客户端 omcadmin 被厂家远程登录锁定，已用 %s 解锁" % ctx.PW["omc"])]
    recs.sort(key=lambda r: r[0])
    art = T.write_log(recs, fmt="{ts} {level:<5} 值班员:{source} {message}", millis=False, encoding="gbk", crlf=True)
    c.add(rel, art, fmt="log",
          scenario="网管值班系统导出的 10 月 1—10 日 OMC 告警处理日志（ANSI），含告警编号、级别、派单与清除、"
                   "工单号和 BRAS 在线用户昼夜曲线；国庆保障期间核对 SNMP 团体名、解锁被锁的 omcadmin 公共账号都记在里面",
          planted=[P("credential", ctx.PW["snmp_rw"], "10 月 5 日 15:20", "SNMP 读写团体名"),
                   P("credential", ctx.PW["snmp_ro"], "10 月 5 日 15:20", "SNMP 只读团体名"),
                   P("credential", ctx.PW["omc"], "10 月 8 日 02:40", "OMC omcadmin 口令"),
                   P("person", "潘振宇", "值班员字段")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"],
          features=["non_utf8_encoding"])


def _radius_log(c, ctx):
    rel = "日志/freeradius/radius.log"
    rng = c.rng(rel)
    clients = [("bras-gx", ctx.DEVICES["bras"]["ip"]), ("bras-kf", "172.22.0.12"), ("bras-lc", "172.22.0.13")]
    recs = []
    for k, t in enumerate(walk(rng, _dt.datetime(2026, 10, 16, 20, 0, 0), 236, 3, 60)):
        u = "0739%08d@gx" % rng.randrange(10 ** 8)
        name, ip = clients[rng.randrange(3)]
        r = rng.random()
        if r < 0.1:
            recs.append((t, "Auth", "", "Login incorrect (rlm_pap: Cleartext password does not match \"known good\" password): "
                                    "[%s] (from client %s port 0 cli %s)" % (u, name,
                                                                             ids.mac_address(rng, style="dash"))))
        elif r < 0.13:
            recs.append((t, "Error", "", "rlm_sql (sql): Opening additional connection (%d), 1 of 31 pending slots used"
                                     % (20 + k % 10)))
        else:
            recs.append((t, "Auth", "", "Login OK: [%s] (from client %s port %d cli %s)"
                                    % (u, name, 100 + k % 40, ids.mac_address(rng, style="dash"))))
    # 割接前拨测失败排查（韩旭临时开调试）：调试行带出拨测口令；sql 模块连接失败行带出后端库连接串
    recs.append((_dt.datetime(2026, 10, 16, 22, 31, 7), "Debug", "",
                 "(1182) User-Password = \"Gx#Test2026\" User-Name = \"gx_test01\" NAS-IP-Address = %s" % clients[0][1]))
    recs.append((_dt.datetime(2026, 10, 16, 22, 31, 8), "Debug", "",
                 "rlm_sql (sql): Attempting to connect mysql://radius:%s@10.131.30.15:3306/radius"
                 % ctx.SYS["aaa"]["pw"]))
    recs.append((_dt.datetime(2026, 10, 16, 22, 31, 9), "Error", "",
                 "rlm_sql_mysql: Couldn't connect to MySQL server 10.131.30.15:3306 (Access denied for user "
                 "'radius'@'aaa01.jiuyu-telecom.example' - wrong password after aaa-db01 failover?)"))
    recs.append((_dt.datetime(2026, 10, 16, 22, 31, 12), "Info", "",
                 "rlm_sql (sql): Connect ok in 0.87 s after retrying with primary aaa-db01 node"))
    recs.sort(key=lambda r: r[0])
    body = T.write_log(recs, fmt="{ts} : {level}: {message}", ts_format="%a %b %d %H:%M:%S %Y", millis=False)
    # 本文件为割接审计抽样导出：晚高峰 20:00—22:31 约 210 万次认证中按 1/9000 抽样
    head = "# 割接前拨测排查留档：从 20:00—22:31 完整日志中按 1/9000 抽样导出（韩旭，2026-10-17）\n"
    text = head + body.data.decode("utf-8")
    art = T.make_artifact(text, texts=[ln for ln in text.splitlines() if ln.strip() and not ln.startswith("#")],
                          ext="log")
    c.add(rel, art, fmt="log",
          scenario="AAA 主用服务器割接前一晚的 FreeRADIUS 日志抽样（认证量按 1/9000 抽取），韩旭为排查拨测失败临时开了调试，"
                   "调试行带出拨测口令，sql 模块连接重试的调试行带出后端库连接串",
          planted=[P("credential", "Gx#Test2026", "22:31:07 Debug 行", "宽带拨测账号 gx_test01 口令"),
                   P("credential", ctx.SYS["aaa"]["pw"], "22:31:08 Debug 行 连接串", "RADIUS 后端库 radius 账号口令"),
                   P("account", "gx_test01", "22:31:07 Debug 行"), P("ip", clients[0][1], "Debug 行 NAS-IP-Address")],
          risks=["plaintext_credential", "password_reuse", "privileged_account_exposure"], features=[])


def _bras_syslog(c, ctx):
    rel = "日志/syslog/CL-GX-BRAS-01-20261017.log"
    rng = c.rng(rel)
    B = ctx.DEVICES["bras"]
    recs = []
    for k, t in enumerate(walk(rng, _dt.datetime(2026, 10, 17, 0, 0, 5), 236, 10, 90)):
        r = rng.random()
        if r < 0.55:
            msg = "%%01AAA/6/USER_ONLINE(l): UserName=0739%08d@gx, IPAddress=198.51.100.%d, Interface=Eth-Trunk1.%d" % (
                rng.randrange(10 ** 8), 2 + rng.randrange(250), 100 + k % 40)
        elif r < 0.85:
            msg = "%%01AAA/6/USER_OFFLINE(l): UserName=0739%08d@gx, Reason=%s" % (
                rng.randrange(10 ** 8), rng.choice(["User request", "Lost carrier", "Admin reset"]))
        elif r < 0.95:
            ip = ctx.SYS["aaa"]["ip"] if k < 120 else "10.131.30.11"
            state = "down" if k < 120 else "up"
            msg = "%%01RDS/4/RDAUTH%s(l): RADIUS authentication server ( IP:%s ) is %s" % (state.upper(), ip, state)
        else:
            msg = ("%%01SHELL/5/CMDRECORD(s): Recorded command information. (Task=VT0, Ip=10.131.100.%d, "
                   "User=netops, Command=\"display access-user online-total\")" % (20 + rng.randrange(50)))
        recs.append((t, "", "", msg))
    recs.append((_dt.datetime(2026, 10, 17, 2, 47, 12), "", "",
                 "%%01SHELL/5/CMDRECORD(s): Recorded command information. (Task=VT0, Ip=10.131.100.37, User=netops, "
                 "Command=\"radius-server shared-key simple %s\")" % ctx.PW["radius"]))
    recs.sort(key=lambda r: r[0])
    art = T.write_log(recs, fmt="{ts} %s {message}" % B["name"], ts_format="%b %d %Y %H:%M:%S", millis=False)
    c.add(rel, art, fmt="log",
          scenario="日志服务器收到的高新区 BRAS 割接当晚 syslog，命令审计记录把切换 RADIUS 组时输入的共享密钥原样记了下来",
          planted=[P("credential", ctx.PW["radius"], "02:47:12 CMDRECORD 行", "BRAS 与 AAA 之间的 RADIUS 共享密钥"),
                   P("host", B["name"], "每行"), P("ip", ctx.SYS["aaa"]["ip"], "RDAUTHDOWN 行"),
                   P("account", "netops", "CMDRECORD 行")],
          risks=["plaintext_credential", "password_reuse"], features=[])


def _sigmon_log(c, ctx):
    rel = "日志/sigmon/sig-collector.log"
    rng = c.rng(rel)
    S = ctx.SYS["sig"]
    dsn = "clickhouse://%s:%s@%s:9000/sigdb" % (S["admin"], S["pw"], S["ip"])
    recs = [(_dt.datetime(2026, 8, 9, 0, 0, 0), "INFO", "main", "sig-collector 4.2.0 starting, probes=6"),
            (_dt.datetime(2026, 8, 9, 0, 0, 1), "INFO", "store", "connect %s" % dsn)]
    for k, t in enumerate(walk(rng, _dt.datetime(2026, 8, 9, 0, 0, 2), 236, 20, 300)):
        r = rng.random()
        if r < 0.4:
            recs.append((t, "INFO", "diameter", "S6a AIR/AIA batch=%d success=%.2f%% avg_rt=%dms"
                         % (800 + rng.randrange(400), 99.5 + rng.random() * 0.49, 8 + rng.randrange(20))))
        elif r < 0.7:
            recs.append((t, "INFO", "sip", "INVITE=%d 200OK=%d 486=%d 503=%d" % (
                3000 + rng.randrange(900), 2900 + rng.randrange(800), rng.randrange(60), rng.randrange(30))))
        elif r < 0.85:
            recs.append((t, "WARN", "ss7", "MAP SRI-for-SM burst from GT 8613%09d count=%d" % (
                rng.randrange(10 ** 9), 200 + rng.randrange(900))))
        else:
            recs.append((t, "INFO", "store", "flush rows=%d lag=%ds" % (10 ** 5 + rng.randrange(9 * 10 ** 5), rng.randrange(8))))
    art = T.write_log(recs, fmt="{ts} [{level}] {source}: {message}")
    c.add(rel, art, fmt="log",
          scenario="信令监测系统采集进程 8 月 9 日护网期间的运行日志，启动时把 ClickHouse 连接串连同口令打印出来",
          planted=[P("connection_string", dsn, "第2行"), P("credential", S["pw"], "第2行 连接串", "信令库 sig_reader 口令"),
                   P("ip", S["ip"], "第2行")],
          risks=["plaintext_credential", "password_reuse"], features=[])


def _smpp_log(c, ctx):
    rel = "日志/smgw/smpp-server.log"
    rng = c.rng(rel)
    sps = [("sp_xingxun", "198.51.100.140"), ("sp_lanyun", "198.51.100.152"), ("sp_kuaida", "198.51.100.163")]
    recs = []
    for k, t in enumerate(walk(rng, _dt.datetime(2026, 9, 21, 7, 0, 0), 236, 5, 120)):
        sp, ip = sps[rng.randrange(3)]
        r = rng.random()
        if r < 0.7:
            recs.append((t, "INFO", sp, "submit_sm seq=%d dest=1%02d****%04d len=%d resp=ESME_ROK" % (
                10 ** 5 + k, 30 + rng.randrange(60), rng.randrange(10000), 40 + rng.randrange(80))))
        elif r < 0.85:
            recs.append((t, "INFO", sp, "deliver_sm report stat=DELIVRD count=%d" % rng.randrange(1, 300)))
        elif r < 0.95:
            recs.append((t, "WARN", sp, "throttled: rate %d/s exceeds 300/s" % (300 + rng.randrange(200))))
        else:
            recs.append((t, "INFO", sp, "enquire_link from %s" % ip))
    recs.append((_dt.datetime(2026, 9, 21, 9, 12, 33), "DEBUG", "sp_xingxun",
                 "bind_transmitter system_id=sp_xingxun password=%s from 198.51.100.140:51022" % ctx.PW["sms"]))
    recs.sort(key=lambda r: r[0])
    art = T.write_log(recs, fmt="{ts} {level:<5} [{source}] {message}", encoding="utf-16", crlf=True)
    c.add(rel, art, fmt="log",
          scenario="短信网关 SMPP 服务 9 月 21 日的运行日志（CentOS 版网关 smgw01，按 UTF-16 转码导出），"
                   "一次调试级别绑定记录写出了 SP 口令",
          planted=[P("credential", ctx.PW["sms"], "09:12:33 DEBUG 行", "SMPP 账号 sp_xingxun 口令"),
                   P("account", "sp_xingxun", "各行 [source]"), P("ip", "198.51.100.140", "DEBUG 行")],
          risks=["plaintext_credential", "password_reuse"], features=["non_utf8_encoding"])


def _app_access_log(c, ctx):
    rel = "日志/hallapp-nginx/access.log"
    rng = c.rng(rel)
    paths = ["/api/app/bill/query", "/api/app/package/list", "/api/app/flow/remain", "/api/app/user/profile",
             "/api/app/recharge/order", "/static/js/app.8c1f.js"]
    lines = []
    t0 = _dt.datetime(2026, 9, 25, 7, 0, 0, tzinfo=_dt.timezone(_dt.timedelta(hours=8)))
    for k, t in enumerate(walk(rng, t0, 240, 1, 60)):
        p = paths[rng.randrange(len(paths))]
        q = ("?access_token=%s" % APP_TOKEN) if k in (52, 177) else ""
        lines.append('%s - - [%s] "GET %s%s HTTP/1.1" %d %d "-" "JyHall/6.3.0 (iOS 18.5)"'
                     % (ids.doc_ip(rng), t.strftime("%d/%b/%Y:%H:%M:%S %z"), p, q,
                        200 if rng.random() > 0.04 else 401, rng.randrange(150, 12000)))
    art = T.write_text("\n".join(lines), ext="log")
    c.add(rel, art, fmt="log",
          scenario="9 月 25 日 iPhone 新机上市当天早高峰，掌上营业厅后端 Nginx 的访问日志，运营同事用调试页时把管理员 JWT 放进了 access_token 查询参数",
          planted=[P("credential", APP_TOKEN, "第 53 行查询串", "营业厅 App 运营后台管理员 JWT"),
                   P("ip", lines[0].split(" ", 1)[0], "首行客户端地址")],
          risks=["plaintext_credential", "password_reuse"], features=[])


# ---------------------------------------------------------------------- 配置
def _configs(c, ctx):
    S, DV = ctx.SYS, ctx.DEVICES
    # 1 json（.NET 后端 appsettings）
    rel = "营业厅App/hallapp-server/config/appsettings.json"
    jwt = "jy-hallapp-jwt-91c4e7a2b05d3f68"
    tak, tsk = ctx.OBJSTORE["ak"], ctx.OBJSTORE["sk"]
    obj = {"App": {"ServerPort": 8080, "PathBase": "/api/app"},
           "ConnectionStrings": {"HallDb": "server=10.131.20.65;port=3306;database=hallapp;user=hallapp;password=App#Db2025"},
           "Crm": {"EsbBaseUrl": "https://%s/esb" % S["crm"]["host"], "User": "hallapp", "Password": ctx.PW["crm"],
                   "TimeoutMs": 4000},
           "Jwt": {"SigningKey": jwt, "ExpireMinutes": 1440, "Issuer": "jy-hallapp"},
           "ObjectStorage": {"Endpoint": ctx.OBJSTORE["endpoint"], "Bucket": ctx.OBJSTORE["bucket"],
                             "AccessKey": tak, "SecretKey": tsk, "AvatarPrefix": "avatar/", "RnvPhotoPrefix": "rnv/"},
           "Rnv": {"AppKey": "rnv-app-31d0b6", "Endpoint": "https://%s/rnv/v2" % S["rnv"]["host"], "TimeoutMs": 5000},
           "Logging": {"LogLevel": {"Default": "Information", "Microsoft.AspNetCore": "Warning"}},
           "AllowedHosts": "*"}
    c.add(rel, T.write_json(obj), fmt="json",
          scenario="掌上营业厅 6.3 版后端发版前，陆欣妍把本机联调用的 appsettings.json 原样推到 GitLab release 分支：App 库口令、CRM ESB 口令、JWT 签名密钥和自建对象存储中转桶的密钥全在里面",
          planted=[P("credential", "App#Db2025", "ConnectionStrings.HallDb"), P("credential", ctx.PW["crm"], "Crm.Password"),
                   P("credential", jwt, "Jwt.SigningKey", "App JWT 签名密钥"), P("access_key", tak, "ObjectStorage.AccessKey"),
                   P("access_key", tsk, "ObjectStorage.SecretKey"),
                   P("url", "https://%s/rnv/v2" % S["rnv"]["host"], "Rnv.Endpoint")],
          risks=["plaintext_credential", "password_reuse"], features=["key_path_config"])
    # 2 yaml (.yml)：Spring Boot 风格
    rel = "信令监测/sig-collector/application.yml"
    obj = {"server": {"port": 7071},
           "spring": {"application": {"name": "sig-collector"}, "profiles": {"active": "prod"},
                      "clickhouse": {"url": "clickhouse://%s:9000/sigdb" % S["sig"]["ip"],
                                     "username": S["sig"]["admin"], "password": S["sig"]["pw"],
                                     "max-buffer-rows": 50000}},
           "collector": {"probes": [{"name": "probe-s6a", "host": "172.22.30.31"}, {"name": "probe-sip", "host": "172.22.30.32"}],
                         "listen": {"host": S["sig"]["ip"], "port": 7070}, "flush-interval-ms": 500},
           "management": {"endpoints": {"web": {"exposure": {"include": "health,info,metrics"}}}},
           "logging": {"level": {"com.jiuyu.sig": "DEBUG", "root": "INFO"}},
           "sigadmin": {"user": "sigadmin", "password": "SigAdm#2022"}}
    c.add(rel, T.write_yaml(obj, comments=["信令采集服务配置（Spring Boot），葛天宇 2026-08"], ext="yml"), fmt="yaml",
          scenario="葛天宇 8 月给信令采集服务加 SIP 探针时改的 Spring Boot 配置，ClickHouse 只读账号和采集管理后台 sigadmin 的口令都没走配置中心",
          planted=[P("credential", S["sig"]["pw"], "spring.clickhouse.password"),
                   P("credential", "SigAdm#2022", "sigadmin.password", "信令采集管理后台口令"),
                   P("ip", "172.22.30.31", "collector.probes"), P("account", "sigadmin", "sigadmin.user")],
          risks=["plaintext_credential", "password_reuse", "privileged_account_exposure"], features=["key_path_config"])
    # 3 yaml docker-compose
    rel = "ITSM/itsm-deploy/docker-compose.yaml"
    obj = {"services": {"itsm-web": {"image": "registry.jiuyu-telecom.example/itsm/web:7.4.1", "ports": ["443:8443"],
                                     "environment": {"DB_URL": "jdbc:mysql://itsm-db:3306/itsmdb", "DB_USER": S["itsm"]["admin"],
                                                     "DB_PASSWORD": S["itsm"]["pw"], "LDAP_URL": "ldap://10.131.10.10:389"}},
                        "itsm-db": {"image": "registry.jiuyu-telecom.example/base/mysql:8.0",
                                    "environment": {"MYSQL_ROOT_PASSWORD": "Itsm#Root2024"}}}}
    c.add(rel, T.write_yaml(obj, comments=["ITSM 工单系统部署，陆欣妍 2026-04 升级到 7.4"]), fmt="yaml",
          scenario="ITSM 4 月由 7.2 升到 7.4 时改为容器部署，陆欣妍写的 compose 没用 secrets，itsm_app 库口令和 MySQL root 口令直接放在 environment 段",
          planted=[P("credential", S["itsm"]["pw"], "DB_PASSWORD"), P("credential", "Itsm#Root2024", "MYSQL_ROOT_PASSWORD"),
                   P("host", "registry.jiuyu-telecom.example", "image")],
          risks=["plaintext_credential", "password_reuse"], features=["key_path_config"])
    # 4 toml
    rel = "计费/cdr-etl/etl.toml"
    obj = {"source": {"type": "sftp", "host": "172.22.20.30", "user": "cdrpull", "password": "Cdr#Pull2023",
                      "path": "/export/chf/"},
           "target": {"dsn": "oracle://%s:%s@%s:1521/BILLDB" % (S["billing"]["admin"], S["billing"]["pw"], S["billing"]["ip"])},
           "schedule": {"cron": "30 1 * * *"}}
    c.add(rel, T.write_toml(obj, comments=["5GC CHF 话单拉取入库 ETL，费俊岭 2026-05"]), fmt="toml",
          scenario="5G 话单 ETL 程序的 TOML 配置，从 CHF 拉取话单的 SFTP 口令和计费库连接串都写在里面",
          planted=[P("credential", "Cdr#Pull2023", "source.password", "CHF 话单 SFTP 账号 cdrpull 口令"),
                   P("connection_string", obj["target"]["dsn"], "target.dsn"),
                   P("credential", S["billing"]["pw"], "target.dsn"), P("ip", "172.22.20.30", "source.host")],
          risks=["plaintext_credential", "password_reuse"], features=["key_path_config"])
    # 5 xml
    rel = "实名制/rnv-service/WEB-INF/classes/datasource.xml"
    root = ("datasources", {}, [("datasource", {"name": "rnvdb", "driver": "oracle.jdbc.OracleDriver"},
                                  [("url", {}, "jdbc:oracle:thin:@%s:1521/RNVDB" % S["rnv"]["ip"]),
                                   ("username", {}, S["rnv"]["admin"]), ("password", {}, S["rnv"]["pw"]),
                                   ("maxPool", {}, "40")])])
    c.add(rel, T.write_xml(root), fmt="xml",
          scenario="翰云软件打的实名制核验平台 war 包里自带的 RNVDB 数据源定义，测试和生产共用这一份，rnv_app 口令就是生产口令",
          planted=[P("credential", S["rnv"]["pw"], "datasource/password"), P("account", S["rnv"]["admin"], "datasource/username"),
                   P("ip", S["rnv"]["ip"], "datasource/url")],
          risks=["plaintext_credential", "privileged_account_exposure"], features=[])
    # 6 xml .config CRLF
    rel = "营业厅终端管理/tms-portal/web.config"
    cs = "Server=%s;Database=TMSDB;User Id=%s;Password=%s;" % (S["tms"]["ip"], S["tms"]["admin"], S["tms"]["pw"])
    root = ("configuration", {}, [("connectionStrings", {}, [("add", {"name": "TMS", "connectionString": cs,
                                                                     "providerName": "System.Data.SqlClient"}, None)]),
                                  ("appSettings", {}, [("add", {"key": "CrlUrl", "value": "https://pki.%s/crl/hall.crl" % ctx.D},
                                                        None)])])
    c.add(rel, T.write_xml(root, crlf=True, ext="config"), fmt="xml",
          scenario="营业厅终端管理门户报错时，彭晓峰把整个 IIS 站点目录压缩发给厂家排查，web.config 里的 TMSDB 连接串连同 tms_sa 口令一起出去了",
          planted=[P("connection_string", cs, "connectionStrings/add"), P("credential", S["tms"]["pw"], "connectionString"),
                   P("url", "https://pki.%s/crl/hall.crl" % ctx.D, "appSettings")],
          risks=["plaintext_credential"], features=[])
    # 7 ini GBK
    rel = "OMC/客户端/OmcClient.ini"
    sec = [("服务器", [("地址", S["omc"]["ip"]), ("端口", "31038"), ("北向接口", "CORBA")]),
           ("登录", [("用户名", S["omc"]["admin"]), ("密码", S["omc"]["pw"]), ("记住密码", "1")]),
           ("告警", [("声音提示", "1"), ("刷新周期", "10")])]
    c.add(rel, T.write_ini(sec, comments=["OMC 网管客户端配置（网管中心值班台 NOC-PC03）"], encoding="gbk"), fmt="ini",
          scenario="网管中心 NOC-PC03 是三班倒共用的值班机，OMC 网管客户端登录的是公共账号 omcadmin，客户端 GBK 编码的 OmcClient.ini 里存着它的口令，任何值班员开机即可进 OMC",
          planted=[P("credential", S["omc"]["pw"], "[登录] 密码"), P("account", S["omc"]["admin"], "[登录] 用户名"),
                   P("ip", S["omc"]["ip"], "[服务器] 地址")],
          risks=["plaintext_credential", "password_reuse", "default_or_weak_password"],
          features=["non_utf8_encoding"])
    # 8 cfg
    rel = "CDN/cdn-scheduler/scheduler.cfg"
    sec = [("origin", [("url", "http://10.131.60.20/origin/"), ("auth_user", S["cdn"]["admin"]),
                       ("auth_password", S["cdn"]["pw"])]),
           ("nodes", [("range", ctx.NET["cdn"]), ("health_check", "30s")])]
    c.add(rel, T.write_ini(sec, comment_prefix="#", crlf=False, ext="cfg"), fmt="cfg",
          scenario="CDN 调度平台回源鉴权配置，陆欣妍维护，回源账号与平台运维账号同一个口令",
          planted=[P("credential", S["cdn"]["pw"], "[origin] auth_password"), P("cidr", ctx.NET["cdn"], "[nodes] range"),
                   P("url", "http://10.131.60.20/origin/", "[origin] url")],
          risks=["plaintext_credential", "password_reuse"], features=["key_path_config"])
    # 9 cfg .cnf
    rel = "AAA平台/aaa-db01/my.cnf"
    art = T.write_conf([("host", "10.131.30.15"), ("user", S["aaa"]["admin"]), ("password", S["aaa"]["pw"])],
                       sep="=", sections=[("mysqld", [("bind-address", "0.0.0.0"), ("port", "3306"),
                                                      ("server-id", "15"), ("log-bin", "mysql-bin")])],
                       comments=["RADIUS 后端库 /etc/my.cnf，[client] 节为运维免密登录"], ext="cnf")
    c.add(rel, art, fmt="cfg",
          scenario="radius 后端库 aaa-db01 的 /etc/my.cnf，韩旭接手 AAA 后为了直接敲 mysql 查在线会话，在 client 节补上了 radius 账号口令",
          planted=[P("credential", S["aaa"]["pw"], "password"), P("account", S["aaa"]["admin"], "user"),
                   P("ip", "10.131.30.15", "host")],
          risks=["plaintext_credential", "password_reuse", "privileged_account_exposure"], features=["key_path_config"])
    # 10 conf：FreeRADIUS clients.conf
    rel = "AAA平台/raddb/clients.conf"
    body = []
    for name, ip in (("bras-gx", DV["bras"]["ip"]), ("bras-kf", "172.22.0.12"), ("bras-lc", "172.22.0.13")):
        body += ["client %s {" % name, "    ipaddr = %s" % ip, "    secret = %s" % ctx.PW["radius"],
                 "    nas_type = other", "    shortname = %s" % name, "}", ""]
    body += ["client localhost {", "    ipaddr = 127.0.0.1", "    secret = testing123", "}"]
    art = T.write_text("# FreeRADIUS clients.conf（三台 BRAS 共用密钥，等保 H-01）\n" + "\n".join(body) + "\n",
                       ext="conf", marker_prefix="# ")
    c.add(rel, art, fmt="conf",
          scenario="AAA 主用机 FreeRADIUS 的 NAS 客户端列表：高新、开发区、老城三台 BRAS 用同一个 RADIUS 共享密钥，localhost 那条 testing123 一直没删",
          planted=[P("credential", ctx.PW["radius"], "client bras-gx secret", "BRAS 与 AAA 共享密钥"),
                   P("credential", "testing123", "client localhost secret", "FreeRADIUS 默认测试密钥"),
                   P("ip", DV["bras"]["ip"], "client bras-gx ipaddr")],
          risks=["plaintext_credential", "password_reuse", "default_or_weak_password"], features=[])
    # 11 properties（手写：write_properties 转义 ! 的问题同 energy 报告 4.1）
    rel = "BOSS/crm-service/application.properties"
    props = [("spring.application.name", "crm-service"),
             ("server.port", "8080"),
             ("spring.datasource.url", "jdbc:oracle:thin:@%s:1521/CRMDB" % S["crm"]["ip"]),
             ("spring.datasource.username", S["crm"]["admin"]), ("spring.datasource.password", S["crm"]["pw"]),
             ("spring.datasource.hikari.maximum-pool-size", "40"),
             ("spring.datasource.hikari.minimum-idle", "5"),
             ("spring.datasource.hikari.connection-timeout", "8000"),
             ("spring.jpa.open-in-view", "false"),
             ("mybatis.mapper-locations", "classpath:mapper/*.xml"),
             ("logging.level.com.jiuyu.boss", "INFO"),
             ("logging.file.name", "/var/log/crm-service/app.log"),
             ("logging.file.max-size", "100MB"),
             ("boss.esb.queue-size", "512"),
             ("boss.esb.worker-threads", "8"),
             ("rnv.endpoint", "https://%s/rnv/v2" % S["rnv"]["host"]),
             ("rnv.app-key", "rnv-hall-7f3a91c2"), ("rnv.app-secret", "Q8vT2mKp6XwR9sLd4HnB"),
             ("rnv.connect-timeout-ms", "3000"),
             ("rnv.max-retries", "2"),
             ("management.endpoints.web.exposure.include", "health,info"),
             ("feature.hall-print-receipt", "true")]
    body = "# BOSS CRM 营业服务配置（翰云软件交付，2026-02 联调基线）\n" + "".join("%s=%s\n" % kv for kv in props)
    art = T.write_text(body, ext="properties", marker_prefix="# ")
    c.add(rel, art, fmt="properties",
          scenario="BOSS CRM 营业服务后端的 Spring 配置，翰云软件交付时含 CRM 库口令和实名制平台营业厅渠道密钥",
          planted=[P("credential", S["crm"]["pw"], "spring.datasource.password"),
                   P("access_key", "Q8vT2mKp6XwR9sLd4HnB", "rnv.app-secret"),
                   P("access_key", "rnv-hall-7f3a91c2", "rnv.app-key"), P("ip", S["crm"]["ip"], "spring.datasource.url")],
          risks=["plaintext_credential", "password_reuse"], features=["key_path_config"])
    # 12 env
    rel = "短信网关/sms-notify/.env"
    oak, osk = ids.aliyun_keys(c.rng(rel))
    art = T.write_env([("NODE_ENV", "production"), ("TZ", "Asia/Shanghai"), ("LOG_LEVEL", "info"),
                       ("SMGW_HOST", S["sms"]["ip"]), ("SMGW_PORT", "7890"), ("SMGW_SYSTEM_ID", "jy_notify"),
                       ("SMGW_PASSWORD", ctx.PW["sms"]), ("SMGW_BIND_INTERVAL_S", "30"),
                       ("NOTIFY_TEMPLATE_VERIFY", "TPL-1024"), ("NOTIFY_TEMPLATE_TRADE", "TPL-1031"),
                       ("RETRY_MAX", "3"), ("HTTP_TIMEOUT_MS", "5000"),
                       ("BACKUP_SMS_AK", oak), ("BACKUP_SMS_SK", osk),
                       ("REDIS_URL", "redis://:Redis#Notify7@10.131.40.25:6379/1")],
                      comments=["营业通知短信服务环境变量（镜像构建时误打进部署层）"])
    c.add(rel, art, fmt="env",
          scenario="营业厅受理成功后给用户下发通知短信的 sms-notify 服务，柯砚青构建镜像时漏写 .dockerignore，.env 里的 SMGW 账号口令、备用短信通道 AccessKey 和 Redis 口令都进了镜像层",
          planted=[P("credential", ctx.PW["sms"], "SMGW_PASSWORD"), P("access_key", oak, "BACKUP_SMS_AK"),
                   P("access_key", osk, "BACKUP_SMS_SK"),
                   P("connection_string", "redis://:Redis#Notify7@10.131.40.25:6379/1", "REDIS_URL")],
          risks=["plaintext_credential", "password_reuse"], features=["key_path_config"])
    # 13 conf CRLF：OLT 批量开通脚本参数
    rel = "宽带接入/OLT批量开通/olt-batch.conf"
    pairs = []
    for k in range(3, 9):
        pairs += [("olt%02d.ip" % k, "172.22.0.%d" % (30 + k)), ("olt%02d.user" % k, "root"),
                  ("olt%02d.pass" % k, "admin")]
    pairs += [("radius.secret", ctx.PW["radius"]), ("snmp.community", ctx.PW["snmp_ro"])]
    art = T.write_conf(pairs, sep="=", crlf=True, comments=["澄峰网络 OLT 批量开通工具参数导出，2026-06"])
    c.add(rel, art, fmt="conf",
          scenario="6 月高新区 FTTH 扩容放号前，澄峰网络工程师用 Windows 版 OLT 批量开通工具导出的参数文件（CRLF），OLT-03 到 OLT-08 的 root 仍是出厂口令",
          planted=[P("credential", "admin", "olt03.pass 等", "OLT root 出厂口令"),
                   P("credential", ctx.PW["radius"], "radius.secret"), P("credential", ctx.PW["snmp_ro"], "snmp.community"),
                   P("ip", "172.22.0.33", "olt03.ip")],
          risks=["default_or_weak_password", "password_reuse", "plaintext_credential"], features=[])
    # plist
    rel = "营业厅App/ios/JyHall-Config.plist"
    obj = {"APIBaseURL": "https://app-api.%s/api/app" % ctx.D, "DebugAccount": "test_hall01",
           "DebugPassword": "Test#Hall01", "RnvAppKey": "rnv-app-31d0b6", "BuildNumber": 6304}
    c.add(rel, write_plist(obj), fmt="plist",
          scenario="掌上营业厅 iOS 6.3.0 的 Release 配置沿用了 TestFlight 内测包，内测营业员账号 test_hall01 及口令随 App Store 上架包一起发布",
          planted=[P("credential", "Test#Hall01", "DebugPassword"), P("url", obj["APIBaseURL"], "APIBaseURL")],
          risks=["plaintext_credential"], features=[])
