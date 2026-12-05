"""纯文本、表格文本、日志与配置文件。"""
from __future__ import annotations

import datetime as _dt

from fmtkit import ids
from fmtkit import textfmt as T
from fmtkit.opsfmt import write_plist

from ._util import P, walk


def build(c, ctx):
    _handover_gbk(c, ctx)
    _ad_export_utf16(c, ctx)
    _gateway_md(c, ctx)
    _line_switch_rst(c, ctx)
    _iot_adoc(c, ctx)
    _hosts_noext(c, ctx)
    _gate_csv(c, ctx)
    _vpn_audit_csv(c, ctx)
    _opcua_nodes_tsv(c, ctx)
    _mes_log(c, ctx)
    _vpn_log(c, ctx)
    _icsfw_log(c, ctx)
    _gateway_log(c, ctx)
    _plm_errorlog(c, ctx)
    _srm_access_log(c, ctx)
    _configs(c, ctx)


# 缓冲库在数采网关本机（产线侧地址 192.168.71.10）：办公网断开时采集数据仍先落本机缓冲库（finding manufacturing-21）。
GW_DSN = "postgresql://gwbuf:Gw#Buf2025@192.168.71.10:5432/gwbuffer"


# ---------------------------------------------------------------------------------------------- 文档类文本
def _handover_gbk(c, ctx):
    rel = "装配车间/L2卧加线交接班记录（2026-09-20夜班）.txt"
    M = ctx.SYS["mes"]
    text = "\n".join([
        "衡钧装备 装配车间 L2 卧式加工中心装配线 交接班记录",
        "日期：2026-09-20  夜班（20:00-08:00）  交班：包志刚  接班：申国栋（借调）",
        "",
        "一、MES V4.2 切换进度",
        "  20:30 朔方软件钭晓光（VPN 账号 sf_toux）在应用节点重新部署过站服务，信息管理部涂小川在堡垒机看录像。",
        "  22:10 ST05、ST09 两个工位完工信号重复上报，阮俊杰在工程师站改了信号映射，23:40 恢复。",
        "  02:15 试生产第 1 台 HJ-HMC500 下线，序列号 H500-26077，扭矩、扫码、过站三类记录都已进 MES。",
        "",
        "二、遗留问题",
        "  1. 扭矩补传队列积压 1260 条，早班开班前要重启扭矩采集服务。",
        "  2. ST11 报工终端客户端版本仍是旧版，登录不上，临时用 ST10 代报。",
        "  3. 宁佳慧交代：数据库 %s 账号切换期临时口令 %s 明天上午统一改，夜班不要动。" % (M["admin"], M["pw"]),
        "",
        "三、安全",
        "  ST08 工位安全门联锁 03:20 报警一次，检查为门磁松动，已紧固。",
        "  车间调度电话 0519-83712456，切换指挥部值班 闫晓峰 %s。" % ctx.person("闫晓峰")["mobile"],
        "",
        "交班人：包志刚    接班人：申国栋",
    ])
    art = T.write_text(text, encoding="gbk", crlf=True)
    c.add(rel, art, fmt="txt",
          scenario="L2 线班长包志刚 9 月 20 日 MES 切换夜班结束时用记事本写的交接班记录（ANSI 编码），遗留问题里抄了数据库临时口令",
          planted=[P("credential", M["pw"], "二、遗留问题 第3条", "MES 数据库临时口令"),
                   P("account", M["admin"], "二、遗留问题 第3条"), P("account", "sf_toux", "一、20:30"),
                   P("phone", ctx.person("闫晓峰")["mobile"], "三、安全"), P("person", "包志刚", "交班人"),
                   P("person", "钭晓光", "一、20:30")],
          risks=["plaintext_credential", "password_reuse", "privileged_account_exposure"],
          features=["non_utf8_encoding"])


def _ad_export_utf16(c, ctx):
    rel = "信息管理部/域账号与组成员导出（2026-09-30）.txt"
    lines = ["SamAccountName\tName\tDepartment\tEmailAddress\tMobilePhone\tEmployeeID\tMemberOf"]
    for s in ctx.STAFF:
        groups = "Domain Users"
        if s["dept"] == "信息管理部":
            groups = "Domain Admins;Domain Users" if s["title"] in ("部长", "系统管理员") else "IT-Ops;Domain Users"
        elif s["dept"] == "设备动力部":
            groups = "OT-Engineers;Domain Users"
        lines.append("\t".join([s["account"], s["name"], s["dept"], s["email"], s["mobile"], s["emp_id"], groups]))
    lines += ["svc_plmbak\tPLM 备份服务\t信息管理部\t\t\t\tBackup Operators",
              "svc_mesif\tMES 接口服务\t智能制造部\t\t\t\tDomain Users"]
    lines += ["l2-st%02d\tL2 报工终端 %02d\t装配车间\t\t\t\t产线终端" % (k, k) for k in range(1, 13)]
    art = T.write_text("\n".join(lines), encoding="utf-16", bom=True, crlf=True)
    pl = []
    for s in ctx.STAFF[:12]:
        pl += [P("account", s["account"], "导出行"), P("email", s["email"], "导出行"), P("phone", s["mobile"], "导出行")]
    pl += [P("account", "svc_plmbak", "服务账号行")]
    c.add(rel, art, fmt="txt",
          scenario="信息管理部涂小川 9 月底季度账号清理时用 PowerShell 导出的域账号与组成员清单（UTF-16），含手机号和工号",
          planted=pl, risks=["bulk_pii_exposure", "privileged_account_exposure"], features=["non_utf8_encoding"])


def _gateway_md(c, ctx):
    rel = "数采/opcua-gateway/README.md"
    G = ctx.SYS["opcua"]
    blocks = [
        ("p", "本 README 面向部署与运维：hj-gateway 服务的安装、目录、端口和 systemd 托管。采集端点、地址空间与变更流程见"
              "《OPC UA 数采网关接口说明 V2.1》（数采目录），两者不重复维护。"),
        ("h2", "一、安装与目录"),
        ("table", ["项目", "内容"],
         [["安装包", "hj-gateway-3.1.x.x86_64.rpm（内部 Git 数采仓库 releases）"],
          ["程序目录", "/opt/hj-gateway（bin、conf、certs、logs）"],
          ["配置文件", "/etc/hj-gateway/gateway.toml（证书更新后 2026-05-08 起生效版本）"],
          ["运行账号", "hjgw（系统账号，仅 gwbuffer 库与本机日志目录写权限）"],
          ["日志", "/var/log/hj-gateway/gateway.log，logrotate 每周轮转保留 8 份"]]),
        ("h2", "二、服务托管"),
        ("code", "systemctl enable --now hj-gateway\nsystemctl status hj-gateway | head -5\n"
                 "journalctl -u hj-gateway -n 50", "bash"),
        ("ul", ["监听端口：4840（OPC UA，仅办公侧网卡 %s）；本机 5432（缓冲库，仅产线侧回环访问）" % G["office_ip"],
                "开机自启，崩溃自动重启（Restart=on-failure，RestartSec=5）"]),
        ("h2", "三、缓冲库（网关本机）"),
        ("p", "断网时采集数据先写入网关本机的 PostgreSQL 缓冲库（产线侧地址 %s），恢复后按时间顺序补传给设备联网平台；"
              "缓冲保留 72 小时，超时会覆盖最旧数据。" % G["ip"]),
        ("code", GW_DSN, "text"),
        ("ul", ["客户端接入参数见《OPC UA 数采网关接口说明 V2.1》：端点 opc.tcp://%s:4840/hengjun/line，"
                "采集账号 %s，口令见设备动力部工程口令库；联调阶段临时口令 %s" % (G["office_ip"], G["admin"], G["pw"]),
                "新客户端证书交给柏雨桐登记到网关受信任证书目录"]),
        ("h2", "四、健康检查"),
        ("ol", ["每天 08:00 巡检脚本检查订阅数与设备联网平台一致", "缓冲库队列 > 5000 条时告警到牛振宇与柏雨桐",
                "每周备份一次 gateway.toml 与受信任证书目录到 Git 数采仓库"]),
        ("p", "维护人：柏雨桐 %s" % ctx.person("柏雨桐")["mobile"]),
    ]
    art = T.write_md(blocks, title="OPC UA 数采网关部署说明")
    c.add(rel, art, fmt="md",
          scenario="智能制造部柏雨桐放在内部 Git 仓库里的数采网关部署 README（安装、服务托管、本机缓冲库与健康检查），"
                   "贴了缓冲库连接串和联调口令",
          planted=[P("connection_string", GW_DSN, "三、缓冲库 代码块"),
                   P("credential", "Gw#Buf2025", "三、缓冲库 连接串", "网关缓冲库 gwbuf 口令"),
                   P("credential", G["pw"], "三、缓冲库 段落", "OPC UA collector 联调口令"),
                   P("ip", G["ip"], "三、缓冲库 段落"), P("ip", G["office_ip"], "二、服务托管"),
                   P("phone", ctx.person("柏雨桐")["mobile"], "维护人")],
          risks=["plaintext_credential", "password_reuse"], features=[])


def _line_switch_rst(c, ctx):
    rel = "运维手册/产线环网交换机巡检手册.rst"
    L = ctx.DEVICES["line_sw"]
    blocks = [
        ("p", "本手册适用于产线环网主交换机 %s（%s）及 L1、L2 线 9 台工位接入交换机，由设备动力部阮俊杰负责月度巡检，"
              "信息管理部甘立群协助。" % (L["name"], L["ip"])),
        ("h2", "登录"),
        ("code", "ssh admin@%s\n# 本地兜底口令：%s（集成商设置，全部环网交换机相同）" % (L["ip"], ctx.PW["net"]), "bash"),
        ("h2", "巡检项"),
        ("ol", ["show interfaces status：确认 Gi1/0/1-2 环网端口均为 connected",
                "show spanning-tree summary：环网保护状态正常，无频繁拓扑变化",
                "show logging | include DOWN：查看本月端口抖动记录",
                "show snmp community：只读团体名 %s，读写团体名 %s" % (ctx.PW["snmp_ro"], ctx.PW["snmp_rw"])]),
        ("h2", "注意"),
        ("ul", ["生产时段禁止修改 VLAN 和端口配置", "L2 线车间无线临时路由已在 6 月专项检查后删除，不得恢复",
                "巡检记录上传设备联网平台工单"]),
    ]
    art = T.write_rst(blocks, title="产线环网交换机巡检手册")
    c.add(rel, art, fmt="rst",
          scenario="设备动力部阮俊杰写的产线环网交换机月度巡检手册（Sphinx 文档），登录示例里留了全部交换机共用的本地口令",
          planted=[P("credential", ctx.PW["net"], "登录 代码块", "环网交换机本地兜底口令"),
                   P("credential", ctx.PW["snmp_rw"], "巡检项 第4条", "SNMP 读写团体名"),
                   P("credential", ctx.PW["snmp_ro"], "巡检项 第4条", "SNMP 只读团体名"),
                   P("ip", L["ip"], "正文 / 登录"), P("host", L["name"], "正文")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"], features=[])


def _iot_adoc(c, ctx):
    rel = "设备联网平台/docs/部署手册.adoc"
    S = ctx.SYS["iot"]
    blocks = [
        ("p", "设备联网与 OEE 平台（%s，%s）由智能制造部自建，后端为 Java 服务，时序数据存储在 TDengine，业务数据在 MySQL。"
              % (S["host"], S["ip"])),
        ("h2", "节点"),
        ("table", ["角色", "地址", "端口"], [["应用", S["ip"], "8080"], ["MySQL iotdb", "10.71.30.21", "3306"],
                                         ["时序库", "10.71.30.22", "6041"]]),
        ("h2", "初始化"),
        ("code", "mysql -h 10.71.30.21 -u iot_admin -p'%s' iotdb < sql/init_v2.4.sql\n"
                 "curl -u root:taosdata http://10.71.30.22:6041/rest/sql -d 'create database if not exists oee'"
         % S["pw"], "bash"),
        ("p", "时序库仍使用安装默认的 root 口令，计划 11 月随版本升级修改。"),
        ("h2", "发布"),
        ("ul", ["发布前通知各车间看板值班", "发布后检查 OPC UA 订阅数与网关一致", "负责人：牛振宇 %s" % ctx.person("牛振宇")["email"]]),
    ]
    art = T.write_adoc(blocks, title="设备联网平台部署手册", author="牛振宇")
    c.add(rel, art, fmt="adoc",
          scenario="智能制造部牛振宇维护的设备联网平台部署手册（AsciiDoc），初始化命令里写着 MySQL 管理员口令和时序库默认口令",
          planted=[P("credential", S["pw"], "初始化 代码块 mysql 命令", "设备联网平台 iot_admin 口令"),
                   P("credential", "taosdata", "初始化 代码块 curl 命令", "时序库 root 默认口令"),
                   P("account", "iot_admin", "初始化"), P("ip", "10.71.30.21", "节点表"),
                   P("email", ctx.person("牛振宇")["email"], "发布")],
          risks=["plaintext_credential", "password_reuse", "default_or_weak_password"], features=[])


def _hosts_noext(c, ctx):
    rel = "信息管理部/运维终端hosts/hosts"
    lines = ["# 信息管理部运维终端 hosts（切换窗口防止 DNS 解析异常）", "127.0.0.1       localhost", ""]
    for s in ctx.SYSTEMS:
        if "." in s["host"]:
            lines.append("%-15s %s" % (s["ip"], s["host"]))
        else:
            lines.append("%-15s %s %s.ot.hengjun-equip.example" % (s["ip"], s["host"], s["host"].lower()))
    lines += ["%-15s %s" % (ctx.DEVICES["vpn"]["ip"], ctx.DEVICES["vpn"]["host"]),
              "%-15s hj-mes-db01.hengjun-equip.example" % ctx.SYS["mes"]["db_ip"],
              "%-15s fs01.%s" % ("10.71.10.30", ctx.ORG["ad_fqdn"])]
    art = T.write_noext("\n".join(lines) + "\n")
    c.add(rel, art, fmt="noext",
          scenario="信息管理部运维终端上的 hosts 副本，涂小川在 9 月 MES 切换前把所有业务系统和产线主机都写死在里面",
          planted=[P("host", ctx.SYS["erp"]["host"], "hosts"), P("ip", ctx.SYS["erp"]["ip"], "hosts"),
                   P("host", ctx.SYS["ad"]["host"], "hosts"), P("ip", ctx.SYS["scada"]["ip"], "hosts"),
                   P("domain", "ot.hengjun-equip.example", "hosts")],
          risks=[], features=[])


def _gate_csv(c, ctx):
    rel = "人力行政部/总装车间门禁通行记录（2026年10月12-18日）.csv"
    rng = c.rng(rel)
    pool = [(ids.person_name(rng), "HJC%07d" % rng.randrange(10 ** 7), ids.mobile(rng)) for _ in range(150)]
    doors = ["总装车间东门", "L1 线电气柜间", "L2 线电气柜间", "工控运维室", "机加车间 DNC 机房"]
    rows = []
    t = _dt.datetime(2026, 10, 12, 6, 30)
    for k in range(640):
        t += _dt.timedelta(minutes=rng.randrange(2, 20))
        p = pool[rng.randrange(len(pool))]
        rows.append([t.strftime("%Y-%m-%d %H:%M:%S"), p[0], p[1], p[2], doors[rng.randrange(len(doors))],
                     "通过" if rng.random() > 0.04 else "拒绝（无权限）"])
    art = T.write_csv(rows, header=["刷卡时间", "姓名", "卡号", "登记手机", "门点", "结果"], encoding="gbk")
    pl = []
    for r in rows[:10]:
        pl += [P("person", r[1], "数据行", "仅标注前 10 行（共 640 行，其余行同格式）"),
               P("phone", r[3], "数据行", "仅标注前 10 行（共 640 行）")]
    c.add(rel, art, fmt="csv",
          scenario="人力行政部寿立伟从门禁系统导出的 HJ-VMC850 首台下线前一周总装车间通行记录，640 条，GBK 编码",
          planted=pl, risks=["bulk_pii_exposure"], features=["large_table", "non_utf8_encoding"])


def _vpn_audit_csv(c, ctx):
    rel = "信息管理部/SSL VPN登录审计（2026年9月）.csv"
    rng = c.rng(rel)
    users = ["jt_wujz", "sf_toux", "cs_lanq", "lc_keml", "tu.xiaochuan", "tan.siyuan", "yan.xiaofeng"]
    # 每个账号的来源 / 分配地址全程固定（与 9 月 19 日 VPN 认证日志一致）
    fixed = {"jt_wujz": ("198.51.100.66", "10.71.200.21"), "sf_toux": ("198.51.100.94", "10.71.200.22"),
             "cs_lanq": ("198.51.100.132", "10.71.200.23"), "lc_keml": ("198.51.100.57", "10.71.200.24"),
             "tu.xiaochuan": ("10.71.100.34", "10.71.200.40"), "tan.siyuan": ("10.71.100.37", "10.71.200.44"),
             "yan.xiaofeng": ("10.71.100.51", "10.71.200.41")}
    rows = []
    t = _dt.datetime(2026, 9, 1, 7, 10)
    for k in range(102):
        t += _dt.timedelta(minutes=rng.randrange(20, 260))
        u = users[rng.randrange(len(users))]
        src, vip = fixed[u]
        ok = rng.random() > 0.1
        rows.append([t.strftime("%Y-%m-%d %H:%M:%S"), u, src, vip if ok else "",
                     "成功" if ok else "失败：口令错误", rng.randrange(1, 400) if ok else 0])
    art = T.write_csv(rows, header=["登录时间", "账号", "来源地址", "分配地址", "结果", "在线（分钟）"])
    c.add(rel, art, fmt="csv",
          scenario="涂小川为 L2 线切换复盘导出的 9 月 VPN 登录审计，每个集成商与内部账号的来源 / 分配地址全程固定，"
                   "用来核对集成商是否只在切换窗口内登录",
          planted=[P("account", u, "账号列") for u in users[:4]] +
                  [P("ip", "198.51.100.66", "jt_wujz 来源地址"), P("ip", "10.71.200.21", "分配地址列")],
          risks=[], features=[])


def _opcua_nodes_tsv(c, ctx):
    rel = "数采/OPC UA节点导出（L1线）.tsv"
    rng = c.rng(rel)
    sigs = [("CycleTime", "节拍", "s"), ("State", "状态", ""), ("FinalTorque", "终拧扭矩", "N·m"),
            ("PartCount", "完工计数", "件"), ("AlarmCode", "报警代码", "")]
    rows = []
    for k in range(190):
        st = "ST%02d" % (1 + k % 9) if k % 9 != 7 else "ST08A"
        s = sigs[k % len(sigs)]
        rows.append(["ns=2;s=L1.%s.PLC.%s_%d" % (st, s[0], k), "L1 线 %s %s" % (st, s[1]), s[2],
                     round(rng.random() * 300, 2), "192.168.71.%d" % (33 + k % 8)])
    G = ctx.SYS["opcua"]
    head = ["# 导出自 %s（%s），导出账号 %s，导出人 柏雨桐" % (G["host"], G["office_ip"], G["admin"])]
    art = T.write_tsv(rows, header=["NodeId", "描述", "单位", "当前值", "来源 PLC"])
    art = T.write_text("\n".join(head) + "\n" + art.data.decode("utf-8").split("\n", 1)[1], ext="tsv")
    c.add(rel, art, fmt="tsv",
          scenario="柏雨桐 5 月为 MES V4.2 扭矩采集对接从数采网关导出的 L1 线 190 个节点，文件头记了导出账号",
          planted=[P("account", G["admin"], "文件头注释"), P("host", G["host"], "文件头注释"),
                   P("ip", "192.168.71.33", "来源 PLC 列")],
          risks=[], features=[])


# ---------------------------------------------------------------------------------------------- 日志
# L2 线工位 → 报工终端（192.168.71.66 起依次分配，ST05 拧紧轴控制器 192.168.71.90）
_L2_STATIONS = ["ST01", "ST02", "ST03", "ST04", "ST05", "ST06", "ST07", "ST08", "ST09"]
_L2_TERMINAL_IP0 = 66


def _mes_log(c, ctx):
    rel = "MES/logs/station-report-20260920.log"
    rng = c.rng(rel)
    M = ctx.SYS["mes"]
    jdbc = "jdbc:oracle:thin:@//%s:1521/MESPRD" % M["db_ip"]
    recs = []

    def add(t, lv, src, msg):
        recs.append((t, lv, src, msg))

    # —— 08:02 首次部署启动 ——
    add(_dt.datetime(2026, 9, 20, 8, 2, 11), "INFO", "main",
        "过站服务 mes-station 4.2.0 启动（L2 线切换部署，操作员 闫晓峰），配置 /opt/mes/conf")
    add(_dt.datetime(2026, 9, 20, 8, 2, 12), "DEBUG", "数据源",
        "初始化连接池 url=%s user=%s password=%s maxActive=40" % (jdbc, M["admin"], M["pw"]))
    add(_dt.datetime(2026, 9, 20, 8, 2, 14), "INFO", "数据源", "Oracle MESPRD 连接成功，连接池 8/40")
    add(_dt.datetime(2026, 9, 20, 8, 2, 20), "INFO", "main",
        "数据库脚本版本 4.2.0.0918 校验通过（表 wip_station_log / wip_torque_log / trace_keypart）")
    add(_dt.datetime(2026, 9, 20, 8, 2, 33), "INFO", "plm", "关键件条码规则同步完成：主轴单元、刀库、转台、数控系统 4 类 87 条")
    add(_dt.datetime(2026, 9, 20, 8, 2, 41), "INFO", "erp", "ERP 生产订单同步：L2 线 36 个在制工单全部冻结（停线期）")
    add(_dt.datetime(2026, 9, 20, 8, 3, 5), "INFO", "wip", "在制品冻结检查：38 台在制全部位于 ST06 之前，与切换方案一致")
    add(_dt.datetime(2026, 9, 20, 8, 3, 30), "INFO", "wip", "V3.6 基线比对任务启动：导出 9 月 18 日前过站记录 63411 条")
    add(_dt.datetime(2026, 9, 20, 8, 6, 12), "INFO", "wip", "V3.6 基线比对完成：差异 0 条")
    for k in range(12):     # 12 台报工终端注册
        add(_dt.datetime(2026, 9, 20, 8, 7, 2 + k * 3), "INFO", "ST%02d" % (k + 1),
            "报工终端注册 addr=192.168.71.%d client=4.2.0" % (_L2_TERMINAL_IP0 + k))
    add(_dt.datetime(2026, 9, 20, 8, 7, 41), "WARN", "ST11",
        "报工终端 192.168.71.76 客户端版本 3.6.2 低于最低要求 4.2.0，暂列离线（升级包待推送）")
    add(_dt.datetime(2026, 9, 20, 8, 7, 43), "INFO", "ST05", "拧紧轴控制器注册 addr=192.168.71.90 通道 4 把枪")

    # —— 上午：回退测试单 H500-26073 按工位顺序过站（各一次）——
    t = _dt.datetime(2026, 9, 20, 8, 52, 0)
    for i, st in enumerate(_L2_STATIONS):
        t = t + _dt.timedelta(minutes=4 + rng.randrange(2, 9))
        op = "l2-st10（代报）" if st == "ST11" else "l2-st%02d" % (i + 1)
        add(t, "INFO", st, "过站成功 工单 MO2609M014 序列号 H500-26073 操作员 %s 类型 回退测试" % op)
    add(_dt.datetime(2026, 9, 20, 9, 36, 5), "INFO", "ST09", "H500-26073 回退测试完成，V4.2 与 V3.6 过站记录一致")
    for hh, mm in ((9, 40), (10, 42), (11, 43)):
        add(_dt.datetime(2026, 9, 20, hh, mm, 0), "INFO", "erp", "ERP 订单状态巡检：冻结 36 / 解冻 0 / 新增 0")
    add(_dt.datetime(2026, 9, 20, 10, 3, 18), "WARN", "ST03", "关键件条码 SPU-088341 与 PLM 规则不符（前缀应为 ZJ），重扫后通过")
    add(_dt.datetime(2026, 9, 20, 11, 12, 44), "INFO", "queue",
        "扭矩补传队列监控：积压 1260 条（V3.6 遗留），等待切换窗口后统一补传")

    # —— 11:35 起：试生产 1 H500-26074 ——
    add(_dt.datetime(2026, 9, 20, 11, 32, 8), "INFO", "main", "试生产工单 MO2609T002 下发，序列号 H500-26074（试生产 1）")
    t = _dt.datetime(2026, 9, 20, 11, 35, 0)
    for i, st in enumerate(_L2_STATIONS):
        t = t + _dt.timedelta(minutes=22 + rng.randrange(4, 20))
        op = "l2-st10（代报）" if st == "ST11" else "l2-st%02d" % (i + 1)
        add(t, "INFO", st, "过站成功 工单 MO2609T002 序列号 H500-26074 操作员 %s" % op)
        if st == "ST05":
            add(t + _dt.timedelta(seconds=4), "INFO", "ST05", "扭矩结果 4/4 合格 终拧 82.5 N·m 序列号 H500-26074")
    add(_dt.datetime(2026, 9, 20, 15, 46, 30), "INFO", "ST09", "H500-26074 整机调试完工，报验单 SJ-2026-0920-02 生成")
    for hh, mm, q in ((12, 5, 1260), (13, 5, 1268), (14, 5, 1301), (15, 5, 1334), (16, 5, 1360)):
        add(_dt.datetime(2026, 9, 20, hh, mm, 0), "WARN", "queue", "扭矩补传队列积压 %d 条，超过阈值 1000，观察中" % q)

    # —— 16:02 起：试生产 2 H500-26075（推进至 ST06 后被重新部署打断）——
    add(_dt.datetime(2026, 9, 20, 16, 2, 21), "INFO", "main", "试生产工单 MO2609T003 下发，序列号 H500-26075（试生产 2）")
    t = _dt.datetime(2026, 9, 20, 16, 5, 0)
    for i, st in enumerate(_L2_STATIONS[:6]):
        t = t + _dt.timedelta(minutes=24 + rng.randrange(3, 12))
        add(t, "INFO", st, "过站成功 工单 MO2609T003 序列号 H500-26075 操作员 l2-st%02d" % (i + 1))

    # —— 20:28-20:35 重新部署过站服务（交接班记录：钭晓光 20:30）——
    add(_dt.datetime(2026, 9, 20, 20, 28, 40), "INFO", "main",
        "朔方软件 钭晓光（账号 sf_toux，经堡垒机）申请重新部署过站服务，工单 GW-20260920-017")
    add(_dt.datetime(2026, 9, 20, 20, 30, 0), "INFO", "main", "mes-station 4.2.0 停止，连接池排空 3 秒")
    add(_dt.datetime(2026, 9, 20, 20, 31, 12), "DEBUG", "数据源",
        "重新部署连接池 url=%s user=%s password=%s maxActive=40" % (jdbc, M["admin"], M["pw"]))
    add(_dt.datetime(2026, 9, 20, 20, 33, 26), "INFO", "main",
        "mes-station 4.2.1 启动（ST05/ST09 完工信号去重热修复），配置 /opt/mes/conf")
    for k in range(12):
        add(_dt.datetime(2026, 9, 20, 20, 34, 2 + k * 2), "INFO", "ST%02d" % (k + 1),
            "报工终端重新注册 addr=192.168.71.%d" % (_L2_TERMINAL_IP0 + k))
    add(_dt.datetime(2026, 9, 20, 20, 35, 30), "INFO", "ST05", "拧紧轴控制器重连 addr=192.168.71.90")

    # —— 21:02-22:06：H500-26075 恢复 ST07-ST09 ——
    t = _dt.datetime(2026, 9, 20, 21, 2, 0)
    for i, st in enumerate(_L2_STATIONS[6:]):
        t = t + _dt.timedelta(minutes=18 + rng.randrange(2, 8))
        add(t, "INFO", st, "过站成功 工单 MO2609T003 序列号 H500-26075 操作员 l2-st%02d" % (i + 7))
    add(_dt.datetime(2026, 9, 20, 22, 5, 55), "INFO", "ST09", "H500-26075 整机调试完工，报验单 SJ-2026-0920-03 生成")

    # —— 22:10 ST05/ST09 完工信号重复（交接班记录），23:40 恢复 ——
    add(_dt.datetime(2026, 9, 20, 22, 10, 7), "ERROR", "ST05",
        "完工信号重复上报 signal=SIG-ST05-2141 工单 MO2609T003 序列号 H500-26075，第 2 次已拒绝")
    add(_dt.datetime(2026, 9, 20, 22, 10, 9), "ERROR", "ST09",
        "完工信号重复上报 signal=SIG-ST09-2142 工单 MO2609T003 序列号 H500-26075，第 2 次已拒绝")
    add(_dt.datetime(2026, 9, 20, 22, 10, 30), "WARN", "main",
        "ST05、ST09 完工信号 10 分钟内各出现 2 次重复，疑似信号地址偏移，通知设备动力部")
    add(_dt.datetime(2026, 9, 20, 22, 12, 0), "INFO", "main", "过站去重窗口临时调整为 300 秒（原 30 秒），操作员 涂小川")
    add(_dt.datetime(2026, 9, 20, 22, 31, 15), "INFO", "plc",
        "阮俊杰在 L2 工程师站核对 ST05/ST09 完工信号变量表（DB10.DBX4.0 / DB10.DBX8.2）")
    add(_dt.datetime(2026, 9, 20, 23, 2, 47), "INFO", "main",
        "过站服务信号映射配置更新：ST05 偏移 +2、ST09 偏移 +1（配置版本 4.2.1-r2）")
    add(_dt.datetime(2026, 9, 20, 23, 40, 3), "INFO", "main", "信号映射修正生效，ST05 / ST09 过站恢复正常，去重窗口恢复 30 秒")
    add(_dt.datetime(2026, 9, 20, 23, 41, 10), "INFO", "ST05", "完工信号自检通过 signal=SIG-ST05-2149")
    add(_dt.datetime(2026, 9, 20, 23, 41, 13), "INFO", "ST09", "完工信号自检通过 signal=SIG-ST09-2149")

    # —— 23:45 起：试生产 3 H500-26077（交接班：次日 02:15 第 1 台下线）——
    add(_dt.datetime(2026, 9, 20, 23, 45, 0), "INFO", "main",
        "试生产工单 MO2609T004 下发，序列号 H500-26077（试生产 3，首台计划下线）")
    t = _dt.datetime(2026, 9, 20, 23, 47, 0)
    for i, st in enumerate(_L2_STATIONS[:8]):
        t = t + _dt.timedelta(minutes=21 + rng.randrange(3, 14))
        add(t, "INFO", st, "过站成功 工单 MO2609T004 序列号 H500-26077 操作员 l2-st%02d" % (i + 1))
        if st == "ST05":
            add(t + _dt.timedelta(seconds=3), "INFO", "ST05", "扭矩结果 4/4 合格 终拧 83.1 N·m 序列号 H500-26077")

    # —— 9/21 凌晨：ST11 离线告警、H500-26077 下线 ——
    add(_dt.datetime(2026, 9, 21, 0, 20, 33), "WARN", "ST11",
        "报工终端 192.168.71.76 心跳中断（客户端 3.6.2 与服务端握手失败），工位转离线")
    add(_dt.datetime(2026, 9, 21, 0, 21, 2), "WARN", "ST11", "账号 l2-st11 登录失败：客户端版本校验不通过（要求 4.2.0）")
    add(_dt.datetime(2026, 9, 21, 0, 21, 20), "INFO", "main", "值班长包志刚确认：ST11 工位报工暂由 ST10 代报，升级包白班推送")
    add(_dt.datetime(2026, 9, 21, 2, 4, 5), "INFO", "ST09", "过站成功 工单 MO2609T004 序列号 H500-26077 操作员 l2-st09")
    add(_dt.datetime(2026, 9, 21, 2, 15, 40), "INFO", "ST11",
        "终检报工 工单 MO2609T004 序列号 H500-26077 操作员 l2-st10（代报）整机判定 合格")
    add(_dt.datetime(2026, 9, 21, 2, 15, 44), "INFO", "ST09",
        "H500-26077 整机下线，追溯链完整（扭矩 4/4、扫码 6/6、过站 9/9），试生产第 1 台")

    # —— 9/21 早班：H500-26078 推进到 ST05，扭矩队列与日结 ——
    add(_dt.datetime(2026, 9, 21, 3, 5, 0), "INFO", "main", "试生产工单 MO2609T005 下发，序列号 H500-26078（试生产 4）")
    t = _dt.datetime(2026, 9, 21, 3, 10, 0)
    for i, st in enumerate(_L2_STATIONS[:5]):
        t = t + _dt.timedelta(minutes=19 + rng.randrange(3, 10))
        add(t, "INFO", st, "过站成功 工单 MO2609T005 序列号 H500-26078 操作员 l2-st%02d" % (i + 1))
    for hh, mm, q in ((4, 5, 1372), (5, 5, 1389), (6, 5, 1402), (7, 5, 1421)):
        add(_dt.datetime(2026, 9, 21, hh, mm, 0), "WARN", "queue", "扭矩补传队列积压 %d 条，等待白班重启扭矩采集服务" % q)
    add(_dt.datetime(2026, 9, 21, 6, 40, 0), "INFO", "erp",
        "ERP 订单状态巡检：冻结 34 / 解冻 2（MO2609T002 / T003）/ 新增 2（MO2609T004 / T005）")
    add(_dt.datetime(2026, 9, 21, 7, 58, 20), "INFO", "main",
        "夜班日结：过站成功 38 条、完工信号重复拒绝 2 条、条码告警 1 条、终端离线 1 台，无未闭环 ERROR")
    # —— 全天心跳、扫码枪重连、迁移校验、安灯转发等运营事件 ——
    add(_dt.datetime(2026, 9, 20, 8, 40, 0), "INFO", "main", "心跳巡检开始：在线终端 11/12（ST11 离线），OPC UA 订阅 6 个")
    add(_dt.datetime(2026, 9, 20, 9, 5, 12), "INFO", "wip", "V3.6 历史数据迁移校验批次 1/3：wip_station_log 21000 条校验通过")
    add(_dt.datetime(2026, 9, 20, 9, 12, 33), "WARN", "ST02", "扫码枪读码超时 1 次（条码膜皱），重读成功")
    add(_dt.datetime(2026, 9, 20, 9, 24, 47), "INFO", "andon", "安灯转发：ST03 呼叫 类型=缺料 处理 6 分钟")
    hb = _dt.datetime(2026, 9, 20, 9, 41, 0)
    for k in range(58):
        hb = hb + _dt.timedelta(minutes=20 + rng.randrange(0, 14))
        online = 11 if hb < _dt.datetime(2026, 9, 21, 0, 20) else 10
        add(hb, "INFO", "main", "心跳 在线终端 %d/12 订阅 6 个 队列积压 %d 条"
            % (online, 1260 + 6 * k + rng.randrange(0, 12)))
    add(_dt.datetime(2026, 9, 20, 10, 8, 21), "INFO", "wip", "V3.6 历史数据迁移校验批次 2/3：wip_torque_log 15400 条校验通过")
    add(_dt.datetime(2026, 9, 20, 10, 44, 5), "WARN", "ST07", "扫码枪 192.168.71.69 重连 1 次（交换机端口抖动）")
    add(_dt.datetime(2026, 9, 20, 11, 20, 9), "INFO", "andon", "安灯转发：ST05 呼叫 类型=待料 处理 3 分钟")
    add(_dt.datetime(2026, 9, 20, 11, 55, 41), "INFO", "wip", "V3.6 历史数据迁移校验批次 3/3：trace_keypart 8600 条校验通过")
    add(_dt.datetime(2026, 9, 20, 13, 15, 2), "INFO", "plm", "PLM 物料主数据增量同步：本日 0 条变更")
    add(_dt.datetime(2026, 9, 20, 13, 47, 39), "WARN", "ST06", "扫码枪读码超时 1 次（强光干扰），重读成功")
    add(_dt.datetime(2026, 9, 20, 14, 33, 18), "INFO", "andon", "安灯转发：ST08 呼叫 类型=设备 处理 11 分钟（跑合台对刀异常）")
    add(_dt.datetime(2026, 9, 20, 15, 58, 26), "INFO", "qms", "QMS 追溯接口连通性自检通过（qms.hengjun-equip.example:8443）")
    add(_dt.datetime(2026, 9, 20, 17, 6, 44), "WARN", "ST04", "扫码枪读码超时 1 次，重读成功")
    add(_dt.datetime(2026, 9, 20, 17, 52, 31), "INFO", "andon", "安灯转发：ST02 呼叫 类型=质量 处理 9 分钟（铸件磕碰伤判退）")
    add(_dt.datetime(2026, 9, 20, 18, 40, 7), "INFO", "main", "白班交接检查：当班过站 12 条，全部成功；参数改动 0")
    add(_dt.datetime(2026, 9, 20, 19, 21, 55), "INFO", "qms", "QMS 追溯链抽检：H500-26073 关键件 4/4 可追溯")
    add(_dt.datetime(2026, 9, 20, 21, 8, 36), "WARN", "ST08", "跑合工位振动监测超限告警 1 次（30 秒后回落），已记录")
    add(_dt.datetime(2026, 9, 20, 21, 44, 12), "INFO", "main", "重部署后核对：V3.6 与 V4.2 过站记录条数一致（63411）")
    add(_dt.datetime(2026, 9, 20, 22, 40, 26), "INFO", "plc", "ST05 信号映射灰度验证：模拟完工信号 1 次，去重窗口生效")
    add(_dt.datetime(2026, 9, 20, 23, 6, 18), "INFO", "plc", "ST09 信号映射灰度验证：模拟完工信号 1 次，去重窗口生效")
    add(_dt.datetime(2026, 9, 21, 0, 34, 40), "INFO", "andon", "安灯转发：ST03 呼叫 类型=缺料 处理 4 分钟")
    add(_dt.datetime(2026, 9, 21, 1, 12, 52), "WARN", "ST06", "扫码枪读码超时 1 次，重读成功")
    add(_dt.datetime(2026, 9, 21, 2, 46, 15), "INFO", "andon", "安灯转发：ST07 呼叫 类型=设备 处理 15 分钟（主轴测温探头更换）")
    add(_dt.datetime(2026, 9, 21, 3, 52, 8), "INFO", "main", "ST11 升级包推送排定 09:00（客户端 4.2.0，经工业防火墙白名单通道）")
    add(_dt.datetime(2026, 9, 21, 5, 24, 33), "INFO", "qms", "QMS 追溯链抽检：H500-26074 关键件 4/4 可追溯")
    add(_dt.datetime(2026, 9, 21, 6, 58, 47), "INFO", "andon", "安灯转发：ST09 呼叫 类型=待检 处理 5 分钟")

    recs.sort(key=lambda r: r[0])
    art = T.write_log(recs, fmt="{ts} {level:<5} [{source}] {message}", millis=True, encoding="gbk", crlf=True)
    c.add(rel, art, fmt="log",
          scenario="L2 卧加线 9 月 20 日 MES V4.2 停线切换日的过站报工服务日志（GBK、CRLF）：部署、回退测试与 4 台试生产"
                   "按工位顺序各过站一次，20:30 重新部署、22:10 ST05/ST09 完工信号重复 23:40 恢复、ST11 终端离线由 ST10 "
                   "代报、次日 02:15 首台 H500-26077 下线，启动与重新部署时 DEBUG 级别把数据源口令打印了出来",
          planted=[P("credential", M["pw"], "08:02:12 与 20:31:12 DEBUG 数据源", "MES 数据库 mes_admin 临时口令"),
                   P("connection_string", jdbc, "08:02:12 DEBUG"), P("account", M["admin"], "08:02:12 DEBUG"),
                   P("account", "l2-st03", "过站记录"), P("account", "l2-st10", "ST11 代报过站记录")],
          risks=["plaintext_credential", "password_reuse"],
          features=["non_utf8_encoding"])


def _vpn_log(c, ctx):
    rel = "日志/sslvpn/sslvpn-auth-2026-09-19.log"
    rng = c.rng(rel)
    V = ctx.DEVICES["vpn"]
    # 集成商与内部账号：来源地址与分配地址按账号固定（切换作业窗口内登录 / 退出）。
    users = {
        "jt_wujz": ("198.51.100.66", "10.71.200.21", "璟拓自动化"),      # 璟拓 邬建中
        "sf_toux": ("198.51.100.94", "10.71.200.22", "朔方软件"),        # 朔方 钭晓光
        "cs_lanq": ("198.51.100.132", "10.71.200.23", "澈视智能"),       # 澈视 蓝倩
        "lc_keml": ("198.51.100.57", "10.71.200.24", "栎川数控"),        # 栎川 柯明亮
        "tu.xiaochuan": ("10.71.100.34", "10.71.200.40", "信息管理部"),
        "yan.xiaofeng": ("10.71.100.51", "10.71.200.41", "智能制造部"),
        "gan.liqun": ("10.71.100.28", "10.71.200.42", "信息管理部"),
        "chu.xiaowen": ("10.71.100.62", "10.71.200.43", "信息管理部"),
    }
    windows = [
        ("yan.xiaofeng", 8, 0, 8, 12), ("yan.xiaofeng", 17, 30, 17, 50),
        ("jt_wujz", 6, 50, 11, 32), ("jt_wujz", 12, 15, 20, 26), ("jt_wujz", 20, 31, 21, 58), ("jt_wujz", 23, 40, 23, 59),
        ("sf_toux", 7, 5, 12, 2), ("sf_toux", 13, 0, 19, 58), ("sf_toux", 20, 5, 23, 59),
        ("cs_lanq", 13, 20, 15, 10), ("lc_keml", 16, 40, 17, 35),
        ("tu.xiaochuan", 6, 30, 6, 55), ("tu.xiaochuan", 8, 3, 8, 26), ("tu.xiaochuan", 11, 5, 11, 25),
        ("tu.xiaochuan", 14, 2, 14, 30), ("tu.xiaochuan", 16, 20, 16, 45), ("tu.xiaochuan", 20, 28, 21, 10),
        ("tu.xiaochuan", 22, 15, 22, 40),
        ("gan.liqun", 7, 40, 8, 45), ("gan.liqun", 19, 10, 19, 40),
        ("chu.xiaowen", 9, 5, 9, 20), ("chu.xiaowen", 15, 30, 15, 55),
    ]
    recs = []

    def add(t, lv, msg, src="auth"):
        recs.append((t, lv, src, msg))

    for u, h0, m0, h1, m1 in windows:
        src, vip, _org = users[u]
        t0 = _dt.datetime(2026, 9, 19, h0, m0, rng.randrange(4, 40))
        t1 = _dt.datetime(2026, 9, 19, h1, m1, rng.randrange(4, 55))
        add(t0, "INFO", "user=%s src=%s result=ok reason=ldap_bind vip=%s" % (u, src, vip))
        add(t0 + _dt.timedelta(seconds=3), "INFO",
            "user=%s vip=%s route push 10.71.10.0/24 10.71.20.0/24 192.168.71.0/24" % (u, vip))
        add(t0 + _dt.timedelta(seconds=5), "INFO",
            "user=%s vip=%s policy match OT-VPN-POL01 targets=bastion,mes-app,iot01" % (u, vip))
        add(t1, "INFO", "user=%s vip=%s closed reason=user_request rx=%d tx=%d"
            % (u, vip, rng.randrange(2 * 10 ** 7, 9 * 10 ** 8), rng.randrange(10 ** 6, 4 * 10 ** 7)))
    # 两次口令输错（集成商本地口令本同步前的旧口令），无爆破行为
    add(_dt.datetime(2026, 9, 19, 6, 47, 21), "WARN", "user=jt_wujz src=198.51.100.66 result=fail reason=invalid_credential")
    add(_dt.datetime(2026, 9, 19, 6, 48, 2), "WARN", "user=jt_wujz src=198.51.100.66 result=fail reason=invalid_credential")
    add(_dt.datetime(2026, 9, 19, 6, 49, 30), "INFO", "user=jt_wujz src=198.51.100.66 result=ok reason=ldap_bind "
                                                     "vip=10.71.200.21")
    add(_dt.datetime(2026, 9, 19, 7, 5, 40), "WARN", "user=sf_toux src=198.51.100.94 result=fail reason=invalid_credential")
    add(_dt.datetime(2026, 9, 19, 20, 31, 6), "DEBUG", "radius debug enabled by tu.xiaochuan（过站服务重部署窗口）"
                                                       " user=jt_wujz password=%s src=198.51.100.66 vip=10.71.200.21"
                                                       % ctx.PW["vpn"])
    add(_dt.datetime(2026, 9, 19, 20, 36, 40), "INFO", "radius debug disabled by tu.xiaochuan")
    add(_dt.datetime(2026, 9, 19, 23, 59, 58), "NOTICE", "maintenance window start：切换结束统一回收集成商会话")
    # 在线隧道每 16-26 分钟一条流量统计；整点汇总；LDAP 状态每约 1 小时一条
    active = []
    for u, h0, m0, h1, m1 in windows:
        active.append((u, _dt.datetime(2026, 9, 19, h0, m0), _dt.datetime(2026, 9, 19, h1, m1)))
    t = _dt.datetime(2026, 9, 19, 6, 55, 0)
    end = _dt.datetime(2026, 9, 20, 0, 0, 0)
    while t < end:
        on = [(u, vip) for u, a, b in active if a <= t < b for vip in [users[u][1]]]
        for u, vip in on:
            src = users[u][0]
            add(t, "INFO", "user=%s src=%s vip=%s rx=%d tx=%d sessions=2"
                % (u, src, vip, rng.randrange(2 * 10 ** 6, 4 * 10 ** 8), rng.randrange(10 ** 5, 2 * 10 ** 7)))
        if t.minute < 12:
            add(t, "INFO", "ldap ad01.corp.hengjun-equip.example(%s) reachable latency=%dms bind=ok"
                % (ctx.SYS["ad"]["ip"], rng.randrange(2, 9)), src="ldap")
        t = t + _dt.timedelta(minutes=rng.randrange(16, 27))
    for hh in range(7, 24):
        add(_dt.datetime(2026, 9, 19, hh, 0, 6), "INFO",
            "hour tunnel summary active=%d rx_total=%d tx_total=%d fail_last_hour=0"
            % (1 + hh % 3, rng.randrange(4 * 10 ** 8, 2 * 10 ** 9), rng.randrange(2 * 10 ** 7, 3 * 10 ** 8)),
            src="summary")
    add(_dt.datetime(2026, 9, 19, 23, 58, 12), "INFO", "nightly config backup to 10.71.10.41 ok", src="config")
    recs.sort(key=lambda r: r[0])
    art = T.write_log(recs, fmt="{ts} %s vpnd: {level} {source}: {message}" % V["host"])
    c.add(rel, art, fmt="log",
          scenario="9 月 19 日 L2 线停线切换首日的 SSL VPN 认证日志：四家集成商与内部值班账号按作业窗口登录、来源地址与"
                   "分配地址全程稳定，20:31 过站服务重新部署窗口里网关开了 RADIUS 调试，把璟拓维保账号口令记进了日志",
          planted=[P("credential", ctx.PW["vpn"], "20:31:06 DEBUG radius 行", "集成商 VPN 账号口令（jt_wujz）"),
                   P("account", "jt_wujz", "20:31:06 DEBUG"), P("account", "sf_toux", "登录记录"),
                   P("host", V["host"], "每行"), P("ip", "198.51.100.66", "jt_wujz 来源地址"),
                   P("ip", ctx.SYS["ad"]["ip"], "ldap 状态行")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"], features=[])


def _icsfw_log(c, ctx):
    rel = "日志/icsfw/HJ-ICSFW-01-alert-20260612.log"
    rng = c.rng(rel)
    F = ctx.DEVICES["icsfw"]
    # 数采网关对产线侧只读（接口说明第 5 节）：网关只发 READ_VAR；WRITE_VAR / SETUP_COMM 只来自
    # 产线 SCADA、工程师站与集成商调试机；车间无线与办公桌面处于学习模式，只记录不拦截。
    srcs = [("10.71.30.10", "OPC UA 网关", "read"), ("192.168.71.20", "产线 SCADA", "write"),
            ("192.168.71.230", "L1 工程师站", "write"), ("192.168.71.233", "集成商调试机", "write"),
            ("10.71.160.%d", "车间无线", "learn"), ("10.71.100.%d", "办公桌面", "learn")]
    dsts = [("192.168.71.33", 102, "S7COMM"), ("192.168.71.65", 102, "S7COMM"), ("192.168.71.97", 21, "FTP"),
            ("192.168.71.131", 8080, "HTTP"), ("192.168.71.20", 1433, "TDS"), ("192.168.71.90", 502, "MODBUS")]
    recs = []
    t0 = _dt.datetime(2026, 6, 12, 8, 0, 0)
    for k, t in enumerate(walk(rng, t0, 238, 10, 240)):
        si = rng.randrange(len(srcs))
        s = srcs[si][0] % rng.randrange(2, 250) if "%" in srcs[si][0] else srcs[si][0]
        d = dsts[rng.randrange(len(dsts))]
        if srcs[si][2] == "read":
            func = "READ_VAR" if d[2] == "S7COMM" else d[2]
        elif srcs[si][2] == "write":
            func = rng.choice(["WRITE_VAR", "SETUP_COMM", "READ_VAR"]) if d[2] == "S7COMM" else d[2]
        else:
            func = rng.choice(["READ_VAR", "WRITE_VAR"]) if d[2] == "S7COMM" else d[2]
        mode = "learn" if srcs[si][2] == "learn" else "alert"
        rule = "LEARN-%03d" % (k % 40) if srcs[si][2] == "learn" else "OT-BASE-%03d" % (7 + k % 9)
        msg = ("dev=%s mode=%s src=%s(%s) dst=%s:%d proto=%s func=%s rule=%s action=permit"
               % (F["name"], mode, s, srcs[si][1], d[0], d[1], d[2], func, rule))
        recs.append({"dt": t, "level": "", "source": "", "message": msg})
    art = T.write_log(recs, fmt="{ts} {message}", marker="comment")
    c.add(rel, art, fmt="log",
          scenario="工控安全专项检查第 5 天从工业防火墙导出的告警日志：数采网关对产线只发 READ_VAR，S7 写操作只来自产线 "
                   "SCADA、工程师站与集成商调试机，学习模式下车间无线和办公桌面的访问全部放行并记录",
          planted=[P("host", F["name"], "dev 字段"), P("ip", "192.168.71.33", "dst 字段（L1 主控 PLC）"),
                   P("ip", "10.71.30.10", "src 字段（数采网关，READ_VAR）"), P("ip", "192.168.71.97", "dst 字段（DNC）")],
          risks=[], features=[])


def _gateway_log(c, ctx):
    rel = "日志/opcua-gateway/gateway.log"
    rng = c.rng(rel)
    G = ctx.SYS["opcua"]
    recs = [(_dt.datetime(2026, 5, 8, 21, 0, 0), "INFO", "main", "hj-gateway 3.1.4 starting, certificate renewed"),
            (_dt.datetime(2026, 5, 8, 21, 0, 1), "INFO", "buffer", "open %s" % GW_DSN)]
    t0 = _dt.datetime(2026, 5, 8, 21, 0, 5)
    plcs = ["192.168.71.%d" % (33 + k) for k in range(8)]
    for k, t in enumerate(walk(rng, t0, 234, 30, 1200)):
        r = rng.random()
        p = plcs[rng.randrange(len(plcs))]
        if r < 0.07:
            recs.append((t, "WARN", "s7", "%s:102 read timeout, retry" % p))
            recs.append((t + _dt.timedelta(seconds=4), "INFO", "s7", "%s:102 reconnected" % p))
        elif r < 0.11:
            recs.append((t, "ERROR", "uasrv", "session rejected user=%s reason=BadIdentityTokenRejected client=10.71.20.13"
                         % G["admin"]))
        else:
            recs.append((t, "INFO", "uasrv", "publish ok subscriptions=%d items=%d queue=%d"
                         % (6 + rng.randrange(3), 9800 + rng.randrange(400), rng.randrange(0, 50))))
    art = T.write_log(recs, fmt="{ts} [{level}] {source}: {message}")
    c.add(rel, art, fmt="log",
          scenario="数采网关 5 月 8 日更换证书和口令后的运行日志，启动时把缓冲库连接串完整打印了出来",
          planted=[P("connection_string", GW_DSN, "第2行"),
                   P("credential", "Gw#Buf2025", "第2行 连接串", "网关缓冲库 gwbuf 口令"),
                   P("ip", "192.168.71.35", "s7 记录"), P("account", G["admin"], "uasrv 记录")],
          risks=["plaintext_credential", "password_reuse"], features=[])


def _plm_errorlog(c, ctx):
    rel = "日志/plm-db/ERRORLOG.log"
    rng = c.rng(rel)
    S = ctx.SYS["plm"]
    recs = [(_dt.datetime(2026, 8, 3, 6, 12, 40), "Server", "spid9s", "Server process ID is 3108."),
            (_dt.datetime(2026, 8, 3, 6, 12, 40), "Server", "spid9s", "Authentication mode is MIXED."),
            (_dt.datetime(2026, 8, 3, 6, 12, 41), "Server", "spid9s",
             "Server is listening on [ %s <ipv4> 1433] (hj-plm-db01)." % S["ip"])]
    t0 = _dt.datetime(2026, 8, 3, 6, 20, 0)
    for k, t in enumerate(walk(rng, t0, 226, 120, 2600)):
        r = rng.random()
        if r < 0.3:
            recs.append((t, "Logon", "Logon", "Login failed for user 'sa'. Reason: Password did not match that for the "
                         "login provided. [CLIENT: 10.71.100.%d]" % (20 + rng.randrange(60))))
        elif r < 0.42:
            recs.append((t, "Backup", "Backup", "Database backed up. Database: PLMDB, pages dumped: %d, "
                         "dump device: '\\\\fs01\\plmbak$\\PLMDB_%s.bak'" % (rng.randrange(900000, 990000), t.strftime("%m%d"))))
        elif r < 0.47:
            recs.append((t, "spid%ds" % (50 + rng.randrange(30)), "Error", "Transaction (Process ID %d) was deadlocked on "
                         "lock resources with another process (object PDM_DOC_VERSION, check-in of drawing HJ850-0%d)."
                         % (60 + rng.randrange(40), 1 + rng.randrange(3))))
        else:
            recs.append((t, "Logon", "Logon", "Login succeeded for user '%s'. Connection made using SQL Server "
                         "authentication. [CLIENT: 10.71.20.%d]" % (S["admin"], 20 + rng.randrange(4))))
    recs.sort(key=lambda r: r[0])
    art = T.write_log(recs, fmt="{ts} {level:<10} {message}", millis=True, encoding="utf-16", crlf=True)
    c.add(rel, art, fmt="log",
          scenario="PLM 数据库服务器 8 月的 ERRORLOG（UTF-16），桌面网段不断尝试 sa 登录，plm_svc 同时用于应用和备份",
          planted=[P("account", S["admin"], "登录成功记录"), P("account", "sa", "登录失败记录"),
                   P("host", "hj-plm-db01", "第3行"), P("ip", S["ip"], "第3行")],
          risks=["privileged_account_exposure", "external_reference_honeytoken"],
          features=["non_utf8_encoding", "unc_path"])


def _srm_access_log(c, ctx):
    rel = "日志/srm-nginx/access.log"
    rng = c.rng(rel)
    paths = ["/portal/home", "/api/v2/asn/list", "/api/v2/invoice/upload", "/api/v2/drawing/notice", "/static/js/app.js"]
    lines = []
    t0 = _dt.datetime(2026, 3, 16, 8, 0, 0, tzinfo=_dt.timezone(_dt.timedelta(hours=8)))
    for k, t in enumerate(walk(rng, t0, 240, 3, 100)):
        if k in (44, 171):
            # S10215 / S10284：SRM 台账账号段 S10200 起按 3 递增（与 SRM xlsx、供应商对账一致）
            req = "GET /api/v1/login?account=S%05d&pwd=%s HTTP/1.1" % (ctx.SRM_ACCT0 + 15 * (k == 44) + 84 * (k == 171),
                                                           ctx.PW["srm_init"])
        else:
            req = "GET %s HTTP/1.1" % paths[rng.randrange(len(paths))]
        lines.append('%s - - [%s] "%s" %d %d "-" "Mozilla/5.0 (Windows NT 10.0; Win64; x64)"'
                     % (ids.doc_ip(rng), t.strftime("%d/%b/%Y:%H:%M:%S %z"), req,
                        200 if rng.random() > 0.06 else 401, rng.randrange(150, 12000)))
    art = T.write_text("\n".join(lines), ext="log")
    c.add(rel, art, fmt="log",
          scenario="SRM 门户 Nginx 3 月 16 日上午的访问日志，旧版供应商登录接口用 GET 传口令，初始口令留在了查询串里",
          planted=[P("credential", ctx.PW["srm_init"], "第 45 / 172 行查询串", "SRM 供应商初始口令"),
                   P("account", "S10215", "第 45 行查询串"), P("account", "S10284", "第 172 行查询串"),
                   P("ip", lines[0].split(" ", 1)[0], "首行客户端地址")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"], features=[])


# ---------------------------------------------------------------------------------------------- 配置
def _configs(c, ctx):
    S = ctx.SYS
    # 1 json
    rel = "SRM/srm-api/config/production.json"
    jwt = "hj-srm-jwt-3c8e41f07b2d9a65"
    ak, sk = ids.aws_example_keys()
    obj = {"server": {"port": 9000, "trustProxy": True},
           "mysql": {"host": "10.71.50.21", "port": 3306, "database": "srmdb", "user": S["srm"]["admin"],
                     "password": S["srm"]["pw"]},
           "auth": {"jwtSecret": jwt, "supplierInitPassword": ctx.PW["srm_init"], "forceChangeOnFirstLogin": False},
           "mail": {"overseasRelay": "https://mailrelay.hengjun-equip.example/v1", "accessKeyId": ak, "secretAccessKey": sk},
           "plm": {"drawingNotify": "https://%s/api/share/notify" % S["plm"]["host"]}}
    c.add(rel, T.write_json(obj), fmt="json",
          scenario="SRM 门户后端的生产配置 production.json，符浩然提交到内部 Git 时带上了数据库口令、JWT 密钥和海外邮件中继密钥",
          planted=[P("credential", S["srm"]["pw"], "mysql.password"), P("credential", jwt, "auth.jwtSecret", "JWT 签名密钥"),
                   P("credential", ctx.PW["srm_init"], "auth.supplierInitPassword", "SRM 供应商初始口令"),
                   P("access_key", ak, "mail.accessKeyId"), P("access_key", sk, "mail.secretAccessKey"),
                   P("url", "https://mailrelay.hengjun-equip.example/v1", "mail.overseasRelay")],
          risks=["plaintext_credential", "password_reuse", "default_or_weak_password"],
          features=["key_path_config"])
    # 2 yml
    rel = "MES/mes-station/application.yml"
    obj = {"spring": {"datasource": {"url": "jdbc:oracle:thin:@//%s:1521/MESPRD" % S["mes"]["db_ip"],
                                     "username": S["mes"]["admin"], "password": S["mes"]["pw"]}},
           "opcua": {"endpoint": "opc.tcp://%s:4840/hengjun/line" % S["opcua"]["office_ip"],
                     "user": S["opcua"]["admin"], "password": S["opcua"]["pw"]},
           "station": {"line": "L2", "duplicate-window-seconds": 30}}
    c.add(rel, T.write_yaml(obj, comments=["MES V4.2 过站服务配置（朔方软件交付，2026-09 切换版）"], ext="yml"), fmt="yaml",
          scenario="MES V4.2 过站服务的 application.yml，数据库口令和 OPC UA 采集账号口令都是明文",
          planted=[P("credential", S["mes"]["pw"], "spring.datasource.password"),
                   P("credential", S["opcua"]["pw"], "opcua.password"), P("ip", S["mes"]["db_ip"], "spring.datasource.url"),
                   P("account", S["opcua"]["admin"], "opcua.user")],
          risks=["plaintext_credential", "password_reuse", "privileged_account_exposure"], features=["key_path_config"])
    # 3 compose yaml
    rel = "视觉/vision-uploader/docker-compose.yaml"
    obj = {"services": {"uploader": {"image": "registry.hengjun-equip.example/vision/uploader:1.6.2",
                                     "environment": {"VISION_HOST": S["vision"]["ip"], "VISION_USER": S["vision"]["admin"],
                                                     "VISION_PASSWORD": S["vision"]["pw"],
                                                     "QMS_API": "https://%s/api/inspection" % S["qms"]["host"]}},
                        "minio": {"image": "registry.hengjun-equip.example/base/minio:2024",
                                  "environment": {"MINIO_ROOT_USER": "visionimg", "MINIO_ROOT_PASSWORD": "VisImg#2025"}}}}
    c.add(rel, T.write_yaml(obj, comments=["澈视智能交付的检测图片上传服务，部署在质量部服务器"]), fmt="yaml",
          scenario="澈视智能交付的检测图片上传服务 compose 文件，视觉软件出厂口令和对象存储口令写在环境变量里",
          planted=[P("credential", S["vision"]["pw"], "VISION_PASSWORD"), P("credential", "VisImg#2025", "MINIO_ROOT_PASSWORD"),
                   P("host", "registry.hengjun-equip.example", "image")],
          risks=["default_or_weak_password", "plaintext_credential", "password_reuse"], features=["key_path_config"])
    # 4 toml
    rel = "数采/opcua-gateway/gateway.toml"
    obj = {"uaserver": {"bind": S["opcua"]["office_ip"], "port": 4840, "security": "Basic256Sha256"},
           "buffer": {"dsn": GW_DSN, "retain_hours": 72},
           "users": {"collector_password": S["opcua"]["pw"]},
           "s7": {"targets": ["192.168.71.%d" % (33 + k) for k in range(8)], "rack": 0, "slot": 1}}
    c.add(rel, T.write_toml(obj, comments=["数采网关配置，2026-05-08 证书更新后，柏雨桐"]), fmt="toml",
          scenario="数采网关的 TOML 配置，用户表直接用明文保存 OPC UA 采集账号口令，缓冲库连接串也在里面",
          planted=[P("connection_string", GW_DSN, "buffer.dsn"), P("credential", S["opcua"]["pw"], "users.collector_password"),
                   P("ip", S["opcua"]["office_ip"], "uaserver.bind")],
          risks=["plaintext_credential", "password_reuse"], features=["key_path_config"])
    # 5 xml
    rel = "QMS/qms-web/WEB-INF/classes/datasource.xml"
    root = ("datasources", {}, [("datasource", {"name": "qmsdb", "driver": "org.postgresql.Driver"},
                                  [("url", {}, "jdbc:postgresql://10.71.20.36:5432/qmsdb"),
                                   ("username", {}, S["qms"]["admin"]), ("password", {}, S["qms"]["pw"]),
                                   ("maxPool", {}, "24")])])
    c.add(rel, T.write_xml(root), fmt="xml",
          scenario="QMS 质量追溯系统 Web 应用里的数据源 XML，测试包和生产包共用同一套口令",
          planted=[P("credential", S["qms"]["pw"], "datasource/password"),
                   P("account", S["qms"]["admin"], "datasource/username"), P("ip", "10.71.20.36", "datasource/url")],
          risks=["plaintext_credential", "privileged_account_exposure"], features=[])
    # 6 xml .config CRLF
    rel = "PLM/plm-web/web.config"
    cs = "Server=%s,1433;Database=PLMDB;User Id=%s;Password=%s;" % (S["plm"]["ip"], S["plm"]["admin"], S["plm"]["pw"])
    share = "https://plm.hengjun-equip.example/share/ext/"
    root = ("configuration", {}, [
        ("connectionStrings", {}, [
            ("add", {"name": "PlmVault", "connectionString": cs, "providerName": "System.Data.SqlClient"}, None),
            ("add", {"name": "PlmAudit", "connectionString": "Server=%s,1433;Database=PLMAUDIT;Integrated Security=SSPI;"
                     % S["plm"]["ip"], "providerName": "System.Data.SqlClient"}, None)]),
        ("appSettings", {}, [
            ("add", {"key": "Vault.FileStore", "value": "\\\\hj-plm-fs01\\vault$\\released"}, None),
            ("add", {"key": "ExtShare.BaseUrl", "value": share}, None),
            ("add", {"key": "ExtShare.DefaultExpireDays", "value": "14"}, None),
            ("add", {"key": "ExtShare.Watermark", "value": "衡钧装备受控图纸 仅限{supplier}用于{purpose}"}, None),
            ("add", {"key": "Cad.ViewerLicense", "value": "27000@10.71.20.25"}, None)]),
        ("system.net", {}, [("mailSettings", {}, [("smtp", {"from": "plm-share@hengjun-equip.example"}, [
            ("network", {"host": "smtp.hengjun-equip.example", "port": "25", "userName": "plm-share",
                         "password": "PlmMail#0715"}, None)])])]),
        ("system.web", {}, [("compilation", {"debug": "true", "targetFramework": "4.8"}, None),
                            ("customErrors", {"mode": "Off"}, None)])])
    c.add(rel, T.write_xml(root, crlf=True, ext="config"), fmt="xml", features=["unc_path"],
          scenario="9 月外发链接改成默认 14 天过期时，符浩然从 PLM 生产站点拷到自己电脑上调试的 web.config："
                   "debug 打开、customErrors 关闭，图纸库连接串和外发通知邮箱口令都是明文",
          planted=[P("connection_string", cs, "connectionStrings/add PlmVault"),
                   P("credential", S["plm"]["pw"], "PlmVault connectionString"),
                   P("credential", "PlmMail#0715", "system.net/mailSettings/smtp/network password", "外发通知邮箱口令"),
                   P("url", share, "appSettings ExtShare.BaseUrl"), P("host", "hj-plm-fs01", "Vault.FileStore")],
          risks=["plaintext_credential", "password_reuse", "external_reference_honeytoken"])
    # 7 ini GBK
    rel = "机加车间/hj-dnc01/LcDnc.ini"
    sec = [("服务器", [("地址", S["dnc"]["ip"]), ("程序根目录", "D:\\DNC"), ("共享名", "DNCPRG")]),
           ("登录", [("用户名", S["dnc"]["admin"]), ("密码", S["dnc"]["pw"]), ("自动登录", "1")]),
           ("机床", [("数量", "23"), ("FTP 用户", "cnc"), ("FTP 密码", "cnc")])]
    c.add(rel, T.write_ini(sec, comments=["栎川 DNC 客户端配置（机加车间 DNC 服务器）"], encoding="gbk"), fmt="ini",
          scenario="机加车间 DNC 服务器上栎川 DNC 客户端的 INI（GBK、CRLF），开启了自动登录，口令和机床 FTP 口令都是明文",
          planted=[P("credential", S["dnc"]["pw"], "[登录] 密码"), P("credential", "cnc", "[机床] FTP 密码", "机床 FTP 出厂口令"),
                   P("account", S["dnc"]["admin"], "[登录] 用户名"), P("ip", S["dnc"]["ip"], "[服务器] 地址")],
          risks=["plaintext_credential", "default_or_weak_password", "privileged_account_exposure", "password_reuse"],
          features=["non_utf8_encoding"])
    # 8 cfg
    rel = "能源管理/ems-collector/meter.cfg"
    sec = [("ems", [("api", "https://%s/api/v1/meter" % S["ems"]["host"]), ("user", S["ems"]["admin"]),
                    ("password", S["ems"]["pw"])]),
           ("modbus", [("gateway", "192.168.71.12"), ("poll_seconds", "15"), ("meters", "空压站 1-4,喷涂线,总进线")])]
    c.add(rel, T.write_ini(sec, comment_prefix="#", crlf=False, ext="cfg"), fmt="cfg",
          scenario="能源管理系统电表采集程序的配置，应雪峰为接入空压站电表时修改，上报接口口令为明文",
          planted=[P("credential", S["ems"]["pw"], "[ems] password"), P("account", S["ems"]["admin"], "[ems] user"),
                   P("ip", "192.168.71.12", "[modbus] gateway")],
          risks=["plaintext_credential", "privileged_account_exposure"], features=["key_path_config"])
    # 9 cfg .cnf
    rel = "WMS/wms-db/my.cnf"
    art = T.write_conf([("host", S["wms"]["ip"]), ("user", S["wms"]["admin"]), ("password", S["wms"]["pw"])],
                       sep="=", sections=[("mysqld", [("bind-address", "0.0.0.0"), ("port", "3306"),
                                                      ("innodb_buffer_pool_size", "8G"), ("server-id", "71")])],
                       comments=["WMS 数据库服务器 /etc/my.cnf，[client] 节免输口令"], ext="cnf")
    c.add(rel, art, fmt="cfg",
          scenario="WMS 数据库服务器上的 my.cnf，宁佳慧为方便手工备份在 client 节写了应用账号口令",
          planted=[P("credential", S["wms"]["pw"], "password"), P("account", S["wms"]["admin"], "user"),
                   P("ip", S["wms"]["ip"], "host")],
          risks=["plaintext_credential", "password_reuse", "privileged_account_exposure"], features=["key_path_config"])
    # 10 conf：OT 日志汇聚转发（产线网三台源 → 日志审计 / 内网 SOC，本地缓冲队列）
    rel = "信息管理部/syslog/rsyslog-ot.conf"
    art = T.write_conf(
        [("$ModLoad", "imtcp"), ("$InputTCPServerRun", "514"), ("$ModLoad", "imuxsock"),
         ("$SystemLogRateLimitInterval", "0"),
         ("$template", 'OTFwd,"%TIMESTAMP:::date-rfc3339% %HOSTNAME% %app-name% %msg%\\n"'),
         ("if $fromhost-ip == '%s' then" % ctx.DEVICES["icsfw"]["peer"], "@@10.71.10.41:6514"), ("&", "stop"),
         ("if $fromhost-ip == '%s' then" % ctx.SYS["opcua"]["ip"], "@@10.71.10.41:6514"), ("&", "stop"),
         ("if $fromhost-ip == '%s' then" % ctx.SYS["scada"]["ip"], "@@10.71.10.41:6514"), ("&", "stop"),
         ("local6.*", "@@soc.hengjun-equip.example:6514"),
         ("$WorkDirectory", "/var/lib/rsyslog"), ("$ActionQueueFileName", "otfwd"),
         ("$ActionQueueType", "LinkedList"), ("$ActionQueueMaxDiskSpace", "2g"),
         ("$ActionResumeRetryCount", "-1")],
        sep=" ",
        comments=["OT 日志汇聚转发（工业防火墙 / 数采网关 / 产线 SCADA → 日志审计 10.71.10.41，告警类转内网 SOC）",
                  "谭思远 2026-07 专项检查整改时加入队列参数，审计服务器离线时本地缓冲 2GB"])
    c.add(rel, art, fmt="conf",
          scenario="信息管理部日志汇聚服务器的 rsyslog 配置，谭思远 7 月为专项检查整改把工业防火墙、数采网关和产线 "
                   "SCADA 的日志转发到日志审计，告警类另转内网 SOC，带本地缓冲队列",
          planted=[P("ip", "10.71.10.41", "转发目标"), P("host", "soc.hengjun-equip.example", "local6 转发"),
                   P("ip", ctx.DEVICES["icsfw"]["peer"], "来源过滤"), P("ip", ctx.SYS["opcua"]["ip"], "来源过滤"),
                   P("ip", ctx.SYS["scada"]["ip"], "来源过滤")],
          risks=[], features=[])
    # 11 properties（手写，见 reports/manufacturing.md 第 4 节）
    rel = "ERP/erp-interface/application.properties"
    props = [("erp.datasource.url", "jdbc:oracle:thin:@%s:1521/ERPPRD" % S["erp"]["ip"]),
             ("erp.datasource.username", S["erp"]["admin"]), ("erp.datasource.password", S["erp"]["pw"]),
             ("mes.api.base", "https://%s/api/v4/" % S["mes"]["host"]),
             ("mes.api.user", "svc_mesif"), ("mes.api.password", "MesIf!Erp2026")]
    body = "# ERP-MES 生产订单接口配置（信息管理部维护）\n" + "".join("%s=%s\n" % kv for kv in props)
    art = T.write_text(body, ext="properties", marker_prefix="# ")
    c.add(rel, art, fmt="properties",
          scenario="ERP 与 MES 生产订单接口服务的 Spring 配置，ERP 数据库口令和 MES 接口服务账号口令都是明文",
          planted=[P("credential", S["erp"]["pw"], "erp.datasource.password"),
                   P("credential", "MesIf!Erp2026", "mes.api.password", "MES 接口服务账号口令"),
                   P("ip", S["erp"]["ip"], "erp.datasource.url"), P("account", "svc_mesif", "mes.api.user")],
          risks=["plaintext_credential", "password_reuse"], features=["key_path_config"])
    # 12 env：SRM 供应商通知服务（送货预约 / 对账提醒短信、MQ 队列、PLM 图纸通知回调）
    rel = "SRM/srm-notify/.env"
    oak, osk = ids.aliyun_keys(c.rng(rel))
    mq = "amqp://srm_notify:Notify#Srm71@10.71.50.24:5672/srm"
    redis = "redis://:Redis#Srm71@10.71.50.22:6379/1"
    art = T.write_env(
        [("SRM_ENV", "prod"), ("SMS_ACCESS_KEY_ID", oak), ("SMS_ACCESS_KEY_SECRET", osk),
         ("SMS_SIGN", "衡钧装备"), ("ASN_SMS_TEMPLATE_ID", "SMS-4602109385"),
         ("INVOICE_REMIND_TEMPLATE_ID", "SMS-4602109386"), ("DRAWING_NOTICE_TEMPLATE_ID", "SMS-4602109387"),
         ("MQ_BROKER_URL", mq), ("MQ_QUEUE", "srm.notify.outbound"), ("MQ_CONCURRENCY", "4"),
         ("PLM_CALLBACK_URL", "https://plm.hengjun-equip.example/api/share/notify"),
         ("REDIS_URL", redis)],
        comments=["SRM 供应商通知服务环境变量（送货预约、对账提醒、图纸通知，2026-03 部署）",
                  "已从 docker-compose 迁到 K8s Secret 管理，本文件是过渡期备份，迁移完删除"])
    c.add(rel, art, fmt="env",
          scenario="SRM 供应商通知服务的 .env 过渡期备份：送货预约、对账提醒、图纸通知三类短信模板 ID、MQ 队列口令和 "
                   "Redis 口令都在里面，随构建日志被打进了镜像层",
          planted=[P("access_key", oak, "SMS_ACCESS_KEY_ID"), P("access_key", osk, "SMS_ACCESS_KEY_SECRET"),
                   P("connection_string", mq, "MQ_BROKER_URL", "MQ 账号 srm_notify 口令 Notify#Srm71"),
                   P("connection_string", redis, "REDIS_URL"),
                   P("url", "https://plm.hengjun-equip.example/api/share/notify", "PLM_CALLBACK_URL")],
          risks=["plaintext_credential"], features=["key_path_config"])
    # 13 conf CRLF：机床编号与 2018 验收资料、DNC 指引一致（JJ-CNC 编号），共用 2018 年验收 FTP 账号
    rel = "机加车间/机床FTP批量配置/cnc-ftp.conf"
    machines = [("JJ-CNC01", 101, "LC-9M"), ("JJ-CNC02", 102, "LC-9M"), ("JJ-CNC03", 103, "LC-9M"),
                ("JJ-CNC11", 111, "LC-9H"), ("JJ-CNC12", 112, "LC-9H"),
                ("JJ-CNC21", 121, "LC-5X"), ("JJ-CNC22", 122, "LC-5X")]
    secs = {}
    for name, host, ctrl in machines:
        secs[name] = [("address", "192.168.71.%d" % host), ("controller", ctrl),
                      ("ftp_user", "cncftp"), ("ftp_pass", "Cnc@2018"),
                      ("program_dir", "/NC/PROG" if ctrl != "LC-5X" else "/NC/5AXIS"),
                      ("drip_feed", "on" if ctrl == "LC-5X" else "off")]
    art = T.write_conf([("transfer_mode", "binary"), ("retry", "3")], sep="=", crlf=True, sections=secs,
                       comments=["机加车间机床传输参数（10 月新到 2 台五轴机床后，用栎川 DNC 配置工具重新导出）",
                                 "以上 7 台仍用 2018 年验收设置的共用 FTP 账号 cncftp（其余 16 台已改一机一码），"
                                 "专项检查要求年内全部整改"])
    c.add(rel, art, fmt="conf",
          scenario="10 月机加车间到了两台五轴样机，闵晓刚在 DNC 配置工具里加完机床后导出的传输参数（CRLF），"
                   "7 台在册机床的 FTP 仍是 2018 年验收时的共用账号",
          planted=[P("credential", "Cnc@2018", "各机床 ftp_pass", "2018 年验收设置的机床共用 FTP 口令"),
                   P("account", "cncftp", "各机床 ftp_user"), P("ip", "192.168.71.121", "[JJ-CNC21] address"),
                   P("ip", "192.168.71.101", "[JJ-CNC01] address")],
          risks=["default_or_weak_password", "password_reuse", "plaintext_credential"])
    # plist
    rel = "点检App/ios/HjInspect-Config.plist"
    obj = {"CFBundleShortVersionString": "0.9.3",
           "Inspect": {"RouteSyncEndpoint": "https://%s/api/inspect/routes" % S["iot"]["host"],
                       "NfcTagPrefix": "HJ-EQ-", "OfflineDays": 3,
                       "PhotoUpload": {"Bucket": "hj-inspect-photo", "MaxKB": 800}},
           "TestFlight": {"Tester": "inspect_test", "TesterPassword": "Insp#Test2026",
                          "Note": "空压站 2 号机、L1-ST05 拧紧轴 NFC 标签试点"},
           "Analytics": {"Enabled": False}}
    c.add(rel, write_plist(obj), fmt="plist",
          scenario="应雪峰找外包开发的点检 App 在空压站和 L1 拧紧轴试点 NFC 标签点检，"
                   "发 TestFlight 版时把测试账号口令写进了 Info 配置字典",
          planted=[P("credential", "Insp#Test2026", "TestFlight/TesterPassword"), P("account", "inspect_test", "TestFlight/Tester"),
                   P("url", "https://%s/api/inspect/routes" % S["iot"]["host"], "Inspect/RouteSyncEndpoint")],
          risks=["plaintext_credential"])
