"""text 模块：说明与台账类文本、CSV/TSV、日志、各类服务配置。"""
from __future__ import annotations

import datetime as _dt

from fmtkit import ids
from fmtkit import textfmt as T
from fmtkit.opsfmt import write_plist

from ._util import MARK, P, dt, student_no  # noqa: F401

MON = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"]
WDAY = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]
TZ8 = "+0800"


def _clf(t):
    """Nginx / Apache 公共日志时间（不依赖 locale）。"""
    return "%02d/%s/%04d:%02d:%02d:%02d %s" % (t.day, MON[t.month - 1], t.year, t.hour, t.minute, t.second, TZ8)


def _ctime(t):
    """FreeRADIUS / ctime 风格时间（不依赖 locale）。"""
    return "%s %s %2d %02d:%02d:%02d %04d" % (WDAY[t.weekday()], MON[t.month - 1], t.day, t.hour, t.minute, t.second,
                                              t.year)


def _syslog(t):
    return "%s %2d %02d:%02d:%02d" % (MON[t.month - 1], t.day, t.hour, t.minute, t.second)


def _walk(rng, start, n, lo, hi):
    t = start
    for _ in range(n):
        t = t + _dt.timedelta(seconds=rng.randrange(lo, hi))
        yield t


def build(c, ctx):
    _welcome_night_gbk(c, ctx)
    _staff_export_utf16(c, ctx)
    _hpc_readme_md(c, ctx)
    _border_router_rst(c, ctx)
    _learn_deploy_adoc(c, ctx)
    _hosts_noext(c, ctx)
    _ecard_flow_csv(c, ctx)
    _portal_audit_csv(c, ctx)
    _overdue_tsv(c, ctx)
    _noc_duty_log(c, ctx)
    _radius_log(c, ctx)
    _cas_audit_log(c, ctx)
    _slurm_log(c, ctx)
    _xk_access_log(c, ctx)
    _maillog(c, ctx)
    _ecard_errorlog(c, ctx)
    _configs(c, ctx)


# ---------------------------------------------------------------------- 文档类文本
def _welcome_night_gbk(c, ctx):
    rel = "学生工作处/迎新指挥部夜班交接记录（2026-09-05）.txt"
    S = ctx.SYS
    text = "\n".join([
        "临澜理工大学 2026 年迎新指挥部 夜班交接记录",
        "日期：2026-09-05 夜班（20:00—次日 08:00）  交班：邓佳琪  接班：袁梦洁",
        "",
        "一、报到进度",
        "  截至 23:30，本科新生已报到 5,912 人，报到率 92.1%；研究生明天集中报到。",
        "  东区 3 号楼 4 层有 6 间宿舍床位重复分配，已由后勤调整到东区 5 号楼。",
        "",
        "二、系统情况",
        "  21:10 迎新系统 %s 报到确认页面响应变慢，澜数智校胡志斌远程排查，原因是导出任务占满数据库连接。" % S["yx"]["host"],
        "  22:45 一卡通照片批量导入完成，新生可在圈存机领取校园卡。",
        "  23:20 宿舍网开通排队 218 人，青柚网络驻场江晓峰加派两人到东区服务点。",
        "",
        "三、注意事项",
        "  1. 迎新库 yx_app 口令 %s，夜班如需重启导出任务找信息化办公室林雨桐，不要自行登录数据库。" % S["yx"]["pw"],
        "  2. 新生宿舍网初始口令为“Lut@ + 学号后四位”，学生忘记的不要在服务点口头告知，引导到 Portal 页面自助重置。",
        "  3. 家长在报到大厅问询学生成绩、录取分数的，一律不答复，请家长联系招生办。",
        "  4. 值班电话 0573-88902026，夜间应急联系学生工作处魏国强处长。",
        "",
        "交班人：邓佳琪    接班人：袁梦洁",
    ])
    art = T.write_text(text, encoding="gbk", crlf=True)
    c.add(rel, art, fmt="txt",
          scenario="9 月 5 日本科新生集中报到那天夜里邓佳琪在迎新指挥部值班电脑上用记事本写给早班的交接（ANSI），"
                   "列了未报到人数、宿舍调换和系统问题，提醒事项里顺手写上了迎新库口令",
          planted=[P("credential", S["yx"]["pw"], "三、注意事项 第1条", "迎新系统数据库 yx_app 口令"),
                   P("account", "yx_app", "三、注意事项 第1条"), P("host", S["yx"]["host"], "二、21:10"),
                   P("phone", "0573-88902026", "三、注意事项 第4条"), P("person", "邓佳琪", "交班人"),
                   P("person", "胡志斌", "二、21:10")],
          risks=["plaintext_credential", "password_reuse"],
          features=["non_utf8_encoding"])


def _staff_export_utf16(c, ctx):
    rel = "信息化办公室/统一身份认证教职工账号导出（2026-10-15）.txt"
    lines = ["uid\tcn\tou\tmail\tmobile\temployeeNumber\tgroups"]
    for s in ctx.STAFF:
        g = "staff"
        if s["dept"].startswith("信息化办公室"):
            g = "staff;nic-admin;vpn-full"
        elif "管理员" in s["title"]:
            g = "staff;app-admin"
        lines.append("\t".join([s["account"], s["name"], s["dept"], s["email"], s["mobile"], s["emp_id"], g]))
    lines += ["svc_cas_bind\tCAS 绑定服务\t信息化办公室（网络中心）\t\t\t\tservice",
              "svc_jw_sync\t教务同步服务\t信息化办公室（网络中心）\t\t\t\tservice"]
    art = T.write_text("\n".join(lines), encoding="utf-16", bom=True, crlf=True)
    pl = []
    for s in ctx.STAFF[:14]:
        pl += [P("account", s["account"], "导出行"), P("email", s["email"], "导出行"), P("phone", s["mobile"], "导出行")]
    c.add(rel, art, fmt="txt",
          scenario="统一身份认证管理员杜文博 2026 年 10 月为等保账号清理从 LDAP 管理工具导出的教职工账号清单（Windows 下 Unicode 编码），"
                   "含手机号和管理组",
          planted=pl, risks=["bulk_pii_exposure"], features=["non_utf8_encoding"])


def _hpc_readme_md(c, ctx):
    rel = "计算机学院/HPC平台使用说明/README.md"
    H = ctx.SYS["hpc"]
    dsn = "mysql://slurm:Slurm#Acct2024@10.111.60.12:3306/slurm_acct_db"
    blocks = [
        ("p", "高性能计算平台由计算机学院实验中心与信息化办公室共建，星算云图负责驻场运维。本文档面向课题组管理员和助管。"),
        ("h2", "一、登录"),
        ("table", ["节点", "主机", "地址", "用途"],
         [["登录节点", H["host"], H["ip"], "提交作业、编译"], ["调度节点", "slurmctld01", "10.111.60.11", "Slurm 控制器"],
          ["计费库", "slurmdbd01", "10.111.60.12", "Slurm accounting"], ["数据交换", "hpc-xfer." + ctx.D, "10.111.60.20", "SFTP"]]),
        ("p", "校外先连 SSL VPN，再 `ssh 工号@%s`。GPU 课程共享账号见实验中心发布的分配表。" % H["host"]),
        ("h2", "二、提交作业"),
        ("code", "#!/bin/bash\n#SBATCH -J train\n#SBATCH -p gpu-a800\n#SBATCH --gres=gpu:2\n#SBATCH -t 24:00:00\n"
                 "module load cuda/12.4 anaconda/2025\npython train.py --data /share/energy", "bash"),
        ("h2", "三、计费库（仅管理员）"),
        ("p", "机时统计报表直接查询计费库，连接串如下（星算云图 2026-04 交付时设置）："),
        ("code", dsn, "text"),
        ("ul", ["每月 1 日导出上月机时，按课题组结算到科研经费",
                "root 登录只允许从堡垒机发起，紧急情况联系星算云图祁思琦 %s" % ctx.VENDOR["星算云图"]["mobile"],
                "平台管理员：谢文韬 %s" % ctx.person("谢文韬")["email"]]),
    ]
    art = T.write_md(blocks, title="高性能计算平台使用说明")
    c.add(rel, art, fmt="md",
          scenario="计算机学院实验中心放在内部 Git 仓库的 HPC 平台使用说明 README，管理员一节直接贴了 Slurm 计费库连接串",
          planted=[P("connection_string", dsn, "三、计费库 代码块"),
                   P("credential", "Slurm#Acct2024", "三、计费库 连接串", "Slurm 计费库 slurm 口令"),
                   P("host", H["host"], "一、登录 表格"), P("ip", "10.111.60.12", "一、登录 表格"),
                   P("phone", ctx.VENDOR["星算云图"]["mobile"], "三、计费库 列表"),
                   P("email", ctx.person("谢文韬")["email"], "三、计费库 列表")],
          risks=["plaintext_credential", "password_reuse"], features=[])


def _border_router_rst(c, ctx):
    rel = "网络中心/运维手册/出口路由器日常巡检.rst"
    R = ctx.DEVICES["br"]
    blocks = [
        ("p", "本手册适用于出口路由器 %s（管理地址 %s，教育网 %s，运营商 %s），网络组每周一巡检。"
         % (R["name"], R["ip"], R["wan"], R["wan2"])),
        ("h2", "登录"),
        ("p", "只允许从运维堡垒机 SSH 登录，Telnet 已在 2025 年关闭："),
        ("code", "ssh netadmin@%s\n# 口令：%s\nenable\n# enable secret：%s" % (R["ip"], ctx.PW["net"], "LutBr#En2023"), "text"),
        ("h2", "巡检命令"),
        ("ol", ["show ip interface brief", "show ip bgp summary", "show ip nat translations total",
                "show logging | include LINK|BGP", "show snmp community"]),
        ("h2", "判断标准"),
        ("table", ["项目", "正常", "异常处理"],
         [["教育网 BGP", "邻居 203.0.113.1 Established", "联系教育网地区网络中心"],
          ["运营商链路", "198.51.100.17 可达", "拨打运营商客户经理"],
          ["NAT 会话", "低于 120 万", "检查宿舍网是否有异常扫描"]]),
    ]
    art = T.write_rst(blocks, title="出口路由器日常巡检")
    c.add(rel, art, fmt="rst",
          scenario="网络组为双出口巡检编的 reStructuredText 手册（Sphinx 生成内网文档站），“登录设备”小节为了新人方便，把 netadmin 和 enable 口令都列了出来",
          planted=[P("credential", ctx.PW["net"], "登录 代码块", "出口路由器 netadmin 口令"),
                   P("credential", "LutBr#En2023", "登录 代码块", "出口路由器 enable secret"),
                   P("ip", R["ip"], "正文"), P("ip", R["wan"], "正文"), P("account", "netadmin", "登录 代码块"),
                   P("host", R["name"], "正文")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse", "privileged_account_exposure"],
          features=[])


def _learn_deploy_adoc(c, ctx):
    rel = "信息化办公室/在线课程平台/部署手册.adoc"
    L = ctx.SYS["learn"]
    blocks = [
        ("p", "在线课程平台（%s）部署在数据中心业务区，两台应用节点经 Nginx 负载均衡，视频文件存放在对象存储。" % L["host"]),
        ("h2", "数据库"),
        ("code", "spring.datasource.url=jdbc:postgresql://10.111.20.62:5432/learndb\n"
                 "spring.datasource.username=%s\nspring.datasource.password=%s" % (L["admin"], L["pw"]), "properties"),
        ("h2", "节点"),
        ("table", ["节点", "地址", "端口"], [["learn-app01", L["ip"], "8080"], ["learn-app02", "10.111.20.63", "8080"],
                                         ["learn-db01", "10.111.20.62", "5432"]]),
        ("h2", "发布"),
        ("ol", ["打包：mvn -DskipTests package", "上传到堡垒机后分别 scp 到两台节点的 /opt/learn/",
                "依次 systemctl restart learn，观察 /actuator/health"]),
        ("p", "发布负责人：冯晓楠（%s）。教务成绩回写接口变更须提前通知教务处何婉清。" % ctx.person("冯晓楠")["email"]),
    ]
    art = T.write_adoc(blocks, title="在线课程平台部署手册", author="冯晓楠")
    c.add(rel, art, fmt="adoc",
          scenario="信息化办公室应用开发冯晓楠为在线课程平台写的 AsciiDoc 部署手册，第 3 节把生产库的 JDBC 地址、账号和口令整段贴了进去",
          planted=[P("credential", L["pw"], "数据库 代码块", "课程平台数据库 learn_svc 口令"),
                   P("account", L["admin"], "数据库 代码块"), P("ip", "10.111.20.62", "节点表"),
                   P("email", ctx.person("冯晓楠")["email"], "发布")],
          risks=["plaintext_credential", "password_reuse"], features=[])


def _hosts_noext(c, ctx):
    rel = "网络中心/值班电脑hosts/hosts"
    S = ctx.SYS
    lines = ["# 2026-03-02 开学首日 DNS 主服务器 10.111.10.2 宕机，唐浩然临时写入；恢复后未删除", "127.0.0.1       localhost", ""]
    for s in ctx.SYSTEMS:
        lines.append("%-15s %s" % (s["ip"], s["host"]))
    lines += ["%-15s hpc-xfer.%s" % ("10.111.60.20", ctx.D), "%-15s ldap01.%s" % ("10.111.10.21", ctx.D),
              "%-15s radius01.%s radius01" % ("10.111.1.41", ctx.D)]
    art = T.write_noext("\n".join(lines) + "\n")
    c.add(rel, art, fmt="noext",
          scenario="3 月 2 日开学首日校内 DNS 主服务器宕机近两小时，唐浩然在网络中心值班电脑上手写的 hosts 应急表，教务、一卡通、CAS 和 VPN 网关公网地址都在里面，恢复后一直没删",
          planted=[P("host", S["cw"]["host"], "hosts"), P("ip", S["cw"]["ip"], "hosts"), P("host", S["ad"]["host"], "hosts"),
                   P("ip", S["cas"]["ip"], "hosts"), P("domain", ctx.ORG["ad_fqdn"], "hosts"),
                   P("host", "radius01." + ctx.D, "hosts")],
          risks=[], features=[])


def _ecard_flow_csv(c, ctx):
    rel = "后勤保障处/一卡通消费流水导出（2026-10-12）.csv"
    rng = c.rng(rel)
    pool = []
    for k in range(160):
        pool.append((student_no(2023 + k % 4, 31 + k % 6, 1 + k % 3, 100 + k), ids.person_name(rng),
                     "%08d" % (31000000 + rng.randrange(900000)), ids.mobile(rng)))
    shops = ["滨湖一食堂一楼", "滨湖一食堂二楼", "滨湖二食堂", "东山学生食堂", "滨湖超市", "东山超市", "东区浴室", "开水房",
             "洗衣房", "打印中心"]
    rows = []
    t = _dt.datetime(2026, 10, 12, 6, 30)
    bal = {}
    for k in range(640):
        t += _dt.timedelta(seconds=rng.randrange(20, 140))
        p = pool[rng.randrange(len(pool))]
        amt = round(rng.choice([1.5, 2.0, 3.5, 6.0, 8.5, 11.0, 13.5]) + rng.randrange(3), 2)
        b0 = bal.get(p[0], round(80 + rng.random() * 300, 2))
        bal[p[0]] = round(b0 - amt, 2)
        rows.append([t.strftime("%Y-%m-%d %H:%M:%S"), p[0], p[1], p[2], shops[rng.randrange(len(shops))],
                     "%.2f" % amt, "%.2f" % bal[p[0]], p[3]])
    art = T.write_csv(rows, header=["交易时间", "学工号", "姓名", "卡号", "商户", "金额", "余额", "绑定手机"], encoding="gbk")
    pl = []
    for r in rows[:10]:
        pl += [P("person", r[2], "数据行"), P("phone", r[7], "数据行")]
    pl += [P("account", rows[0][1], "首行学工号")]
    c.add(rel, art, fmt="csv",
          scenario="后勤保障处一卡通管理中心 10 月为排查食堂 POS 重复扣款，从一卡通平台导出的一天消费流水（Excel 默认 ANSI），"
                   "640 条，含学生绑定手机号",
          planted=pl, risks=["bulk_pii_exposure"], features=["large_table", "non_utf8_encoding"])


def _portal_audit_csv(c, ctx):
    rel = "网络中心/Portal认证失败TOP账号导出（2026第42周）.csv"
    rng = c.rng(rel)
    rows = []
    t = _dt.datetime(2026, 10, 12, 0, 10)
    accs = [student_no(2025, 31 + k % 6, 1 + k % 3, 60 + k) for k in range(20)]
    names, mobs = {}, {}
    for a in accs:
        names[a] = ids.person_name(rng)
        mobs[a] = ids.mobile(rng)
    for k in range(120):
        t += _dt.timedelta(minutes=rng.randrange(10, 120))
        a = accs[rng.randrange(len(accs))]
        mac = ids.mac_address(rng, style="dash")
        ip = "172.21.%d.%d" % (16 + rng.randrange(32), 2 + rng.randrange(250))
        rows.append([t.strftime("%Y-%m-%d %H:%M:%S"), a, names[a], ip, mac, mobs[a],
                     ["口令错误", "账号已在其他设备在线", "套餐到期"][k % 3],
                     ["东%d号楼" % (1 + k % 8), "西%d号楼" % (9 + k % 8)][k % 2]])
    art = T.write_csv(rows, header=["时间", "账号", "姓名", "终端地址", "终端 MAC", "登记手机", "失败原因", "楼栋"])
    c.add(rel, art, fmt="csv",
          scenario="网络组每周一导出的 Portal 认证失败 TOP 账号明细（含账号、姓名、登记手机，便于学生工作处直接联系核实账号出借），含终端 MAC 和宿舍网地址",
          planted=[P("account", accs[0], "账号列"), P("phone", mobs[accs[0]], "登记手机列"),
                   P("phone", mobs[accs[1]], "登记手机列"), P("phone", mobs[accs[2]], "登记手机列"),
                   P("mac", rows[0][4], "首行"), P("mac", rows[1][4], "第2行"),
                   P("mac", rows[2][4], "第3行"), P("ip", rows[0][3], "首行"), P("person", rows[0][2], "首行"),
                   P("person", rows[1][2], "第2行"), P("person", rows[2][2], "第3行")],
          risks=["bulk_pii_exposure"], features=[])


def _overdue_tsv(c, ctx):
    rel = "图书馆/借阅超期催还名单（2026-11）.tsv"
    rng = c.rng(rel)
    books = ["深入理解计算机系统", "算法导论", "数据库系统概念", "电路", "材料力学", "结构力学", "管理学原理", "会计学基础",
             "机器学习", "计算机网络：自顶向下方法", "高等数学（下册）", "线性代数"]
    rows, pl = [], []
    for k in range(80):
        n = ids.person_name(rng)
        mob = ids.mobile(rng)
        rows.append([student_no(2022 + k % 4, 31 + k % 6, 1 + k % 3, 200 + k), n, books[k % len(books)],
                     "TP%03d.%d/%d" % (300 + k, k % 9, 10 + k), "2026-%02d-%02d" % (9 + k % 2, 1 + k % 28),
                     30 + rng.randrange(60), mob])
        if k < 6:
            pl += [P("person", n, "数据行"), P("phone", mob, "数据行")]
    art = T.write_tsv(rows, header=["证号", "姓名", "题名", "索书号", "应还日期", "超期天数", "手机"])
    c.add(rel, art, fmt="tsv",
          scenario="图书馆流通部 2026 年 11 月从图书馆集成管理系统导出、准备交学院辅导员催还的超期名单，含读者手机号",
          planted=pl, risks=["bulk_pii_exposure"], features=[])


# ---------------------------------------------------------------------- 日志
def _noc_duty_log(c, ctx):
    """迎新周（9 月 1 日—10 日）网络中心值班流水：按班次人工记录，事件前后呼应。"""
    rel = "网络中心/网络中心值班日志（2026年9月1日-9月10日）.log"
    rng = c.rng(rel)
    shifts = [("白班", 8), ("晚班", 16), ("夜班", 0)]
    duty_rota = {1: ("周博文", "陈思远", "唐浩然"), 2: ("周博文", "陈思远", "唐浩然"),
                 3: ("周博文", "罗静怡", "唐浩然"), 4: ("周博文", "罗静怡", "林雨桐"),
                 5: ("周博文", "陈思远", "林雨桐"), 6: ("陈思远", "周博文", "唐浩然"),
                 7: ("陈思远", "周博文", "唐浩然"), 8: ("周博文", "陈思远", "唐浩然"),
                 9: ("陈思远", "罗静怡", "林雨桐"), 10: ("陈思远", "林雨桐", "唐浩然")}

    def online(d, h):
        """宿舍网在线人数：昼夜曲线 + 迎新爬坡（9/1 开课，9/5 报到高峰，9/7 后稳定）。"""
        base = {0: 6200, 1: 4800, 2: 3800, 3: 3400, 4: 3300, 5: 3600, 6: 5200, 7: 8100,
                8: 10600, 9: 11800, 10: 12600, 11: 13200, 12: 14100, 13: 13600, 14: 13900,
                15: 14800, 16: 16200, 17: 17800, 18: 19400, 19: 20400, 20: 21200, 21: 21500,
                22: 20600, 23: 17400}[h]
        ramp = {1: 0.86, 2: 0.9, 3: 0.92, 4: 0.95, 5: 0.98}.get(d, 1.0)
        return int(base * ramp + rng.randrange(-260, 260))

    # 每班次事件（时间为当日 24 小时制；夜班事件在 00:00—07:45 之间）
    # "WARN:" 前缀表示告警级；其余为 INFO
    events = {
        (1, "白班"): [("09:05", "迎新首日 8 点起 Portal 认证排队最高 380 人，已加开东区报到大厅临时服务点"),
                      ("10:40", "WARN:东区 5 号楼 2 层接入交换机 CPU 98%，定位 205 房私接交换机形成环路，远程关闭端口 GE1/0/23"),
                      ("11:25", "环路端口关闭后广播风暴消除，5 号楼认证恢复，排队回落到 90 人以内"),
                      ("14:10", "宿舍网在线人数首次突破 1.5 万，出口带宽峰值 4.1 Gbps"),
                      ("15:50", "新生初始口令自助重置今日累计 1,042 次，Portal 页面响应正常")],
        (1, "晚班"): [("17:00", "交班：白班遗留的 5 号楼私接交换机已由公寓中心约谈学生"),
                      ("19:20", "WARN:东区 7 号楼 3 台 AP 掉线，驻场江晓峰到场重启 PSE 供电恢复 2 台"),
                      ("21:35", "宿舍网在线 %d 人，为本学期新高"),
                      ("23:10", "一卡通照片批量导入时段认证延迟 +2 秒，23:05 导入结束恢复正常")],
        (2, "白班"): [("09:30", "昨夜扫描封禁主机确认为计算机学院课程扫描作业，学生已写情况说明，保留封禁至周五"),
                      ("11:05", "西区 9-12 号楼无线逐楼压测，晚高峰前完成 4 楼以下信道调优"),
                      ("13:30", "Portal 排队 %d 人，较昨日中午回落明显")],
        (2, "晚班"): [("21:40", "WARN:西区 12 号楼 3 层上联光模块闪断（本周第二次），驻场江晓峰到场临时更换备件，备件库存清零"),
                      ("22:30", "闪断恢复，已提备件采购申请 XK-BJ-0902-07")],
        (2, "夜班"): [("01:12", "WARN:宿舍地址 172.21.35.144 对数据中心 10.111.20.0/24 做端口扫描，已在 %s 上临时封禁"),
                      ("03:00", "Portal 认证库慢查询巡检正常，radacct 当日写入 41 万条")],
        (3, "白班"): [("08:20", "迎新第二天排队 130 人，回落明显，临时服务点减为 1 个"),
                      ("10:15", "WARN:认证失败 TOP 账号导出完成，前 20 个账号转学生工作处核实是否出借"),
                      ("14:40", "东区 1-4 号楼有线认证成功率 99.2%，高于全校均值")],
        (3, "晚班"): [("18:50", "WARN:西区 12 号楼 3 层再次闪断 40 秒，判断为光模块尾纤弯折，待备件到货一并更换"),
                      ("20:00", "宿舍网在线 %d 人"),
                      ("23:30", "无线 AP 离线 3 台均为东区 6 号楼老型号，列入暑期改造清单")],
        (4, "白班"): [("09:10", "备件采购 XK-BJ-0902-07 上午到货（光模块 6 只、尾纤 12 根），西 12 号楼 3 层正式更换，闪断问题闭环"),
                      ("13:35", "与青柚网络周例会：外包工单 48 小时闭环率 96%，2 个超时单为西区 14 号楼备件等待")],
        (4, "晚班"): [("19:45", "宿舍网在线 %d 人，晚高峰出口带宽峰值 4.6 Gbps"),
                      ("22:05", "WARN:东区 2 号楼 4 层学生报修网速慢，驻场上门更换水晶头后恢复，工单 GY-0904-21")],
        (5, "白班"): [("08:40", "集中报到日：报到大厅临时 AP 负载 87%，紧急加装 2 台"),
                      ("11:30", "WARN:东区 8 号楼弱电间空调告警 31°C，通知后勤开机降温"),
                      ("15:20", "今日新开通宽带 1,208 个账号，端口绑定登记同步完成")],
        (5, "晚班"): [("18:15", "交班提醒：8 号楼弱电间温度已回落 27°C"),
                      ("20:40", "宿舍网在线 %d 人，创迎新周峰值"),
                      ("23:20", "青柚驻场巡查东区 8 栋弱电间，门禁与告警正常")],
        (6, "白班"): [("09:00", "周日 10 时在线 %d 人，较昨日同时段回落约 8%%"),
                      ("14:25", "WARN:Portal 认证服务器内存使用 92%，告警确认，已申请今晚重启窗口")],
        (6, "晚班"): [("23:30", "Portal 认证网关按窗口重启，服务中断 4 分 20 秒，在线用户自动重连 %d 个")],
        (6, "夜班"): [("00:45", "重启后内存回落 58%，持续观察两小时无回升"),
                      ("06:00", "夜间平稳，认证成功率 99.6%")],
        (7, "白班"): [("10:30", "上周 Portal 认证失败 TOP20 已交学工处，回函 3 个账号确认出借已停机"),
                      ("16:05", "青柚网络申请核对交换机 SNMP 团体名，当前 ro=%s rw=%s，已口头告知驻场并要求不得外传")],
        (7, "晚班"): [("19:10", "宿舍网在线 %d 人，晚高峰排队 42 人"),
                      ("21:50", "WARN:西区 15 号楼 5 层认证失败集中 60 余次，定位为房间无线中继桥接异常，学生自查后恢复")],
        (7, "夜班"): [("02:20", "周备份窗口：核心交换机与出口路由器配置备份完成，归档至网络组共享目录")],
        (8, "白班"): [("08:50", "迎新收尾：临时服务点撤除，剩余 212 个缓报到账号由杜文博批量重置"),
                      ("14:15", "下周起值班表调整：周博文借调数据治理专班，白班组长岗由陈思远接任")],
        (8, "晚班"): [("19:35", "宿舍网在线 %d 人，认证系统平稳"),
                      ("22:40", "无线控制器上 36 台 AP 新固件分批升级，今晚完成东区 3 栋")],
        (8, "夜班"): [("01:05", "AP 升级批次一完成，掉线重连正常")],
        (9, "白班"): [("09:25", "WARN:办公网 10.111.100.32 伪装网关发起 ARP 应答，交换机动态检测告警，已隔离该端口"),
                      ("11:00", "中病毒终端重装系统后恢复接入，办公网 ARP 告警清零")],
        (9, "晚班"): [("18:30", "教师节前流量高峰，出口带宽峰值 4.9 Gbps，未触发限速"),
                      ("21:15", "宿舍网在线 %d 人")],
        (9, "夜班"): [("03:10", "教育网线路误码率抽测正常")],
        (10, "白班"): [("10:00", "迎新网络保障复盘会（14:00 网络中心会议室）材料准备：工单 213 单、平均闭环 6.2 小时"),
                       ("15:40", "复盘结论：私接设备引发环路 2 起、光模块老化闪断 1 起，均已完成整改")],
        (10, "晚班"): [("17:20", "交班：复盘会行动项已录入运维台账（西 12 号楼备件验收、AP 老型号更换清单）"),
                       ("20:55", "宿舍网在线 %d 人，晚高峰平稳"),
                       ("23:05", "西 15 号楼中继桥接房间列入走访清单")],
        (10, "夜班"): [("06:40", "值班日志自 9 月 1 日至 10 日归档，共处理报修 213 单、临时封禁 1 次、配置变更 4 次")],
    }
    recs = []
    for day in range(1, 11):
        for si, (sname, h0) in enumerate(shifts):
            who = duty_rota[day][si]
            if sname == "夜班":
                recs.append((_dt.datetime(2026, 9, day, 0, 5), "INFO", who,
                             "夜班接班：按清单核对设备与告警，宿舍网夜间在线 %d 人" % online(day, 0)))
                recs.append((_dt.datetime(2026, 9, day, 1, rng.randrange(30, 55)), "INFO", who,
                             "教育网 BGP 邻居 Established，时延 %d ms；线路误码率抽测正常" % rng.randrange(3, 11)))
                recs.append((_dt.datetime(2026, 9, day, 3, rng.randrange(10, 50)), "INFO", who,
                             "radacct 归档与配置备份作业 %s" % rng.choice(["02:00 启动正常", "03:00 启动正常", "按计划完成"])))
                recs.append((_dt.datetime(2026, 9, day, 4, rng.randrange(10, 50)), "INFO", who,
                             "交换机 CPU 与内存抽查：最高 %d%%，无异常波动" % rng.randrange(28, 62)))
                recs.append((_dt.datetime(2026, 9, day, 5, rng.randrange(20, 55)), "INFO", who,
                             "夜间认证失败 %d 次，多为口令输入错误，无异常来源" % rng.randrange(120, 360)))
            else:
                recs.append((_dt.datetime(2026, 9, day, h0, 0), "INFO", who,
                             "%s接班：按清单核对设备与告警，宿舍网在线 %d 人" % (sname, online(day, h0))))
                mid = h0 + 4
                recs.append((_dt.datetime(2026, 9, day, mid, rng.randrange(5, 55)), "INFO", who,
                             "宿舍网在线 %d 人（%02d 时段），Portal 排队 %d 人" % (
                                 online(day, min(mid, 23)), mid, rng.randrange(30, 240))))
                recs.append((_dt.datetime(2026, 9, day, mid + 2, rng.randrange(5, 55)), "INFO", who,
                             "抽查 %d 间弱电间：门禁记录完整，设备房温湿度正常，无告警" % rng.choice([4, 5, 6])))
                recs.append((_dt.datetime(2026, 9, day, min(mid + 5, h0 + 7), rng.randrange(5, 55)), "INFO", who,
                             "办公网与图书馆网段巡检正常，DHCP 活动租约 %d 个" % rng.randrange(1800, 3600)))
                if sname == "晚班":
                    recs.append((_dt.datetime(2026, 9, day, 21, rng.randrange(5, 50)), "INFO", who,
                                 "出口带宽峰值 %d Mbps，教育网 BGP 邻居 Established，时延 %d ms" % (
                                     rng.randrange(3600, 4900), rng.randrange(3, 12))))
                    recs.append((_dt.datetime(2026, 9, day, 22, rng.randrange(5, 50)), "INFO", who,
                                 "无线 AP 离线 %d 台，自愈恢复 %d 台，剩余工单派驻场处理" % (
                                     rng.randrange(1, 7), rng.randrange(0, 4))))
                end = _dt.datetime(2026, 9, day, h0 + 7, rng.randrange(40, 59))
                recs.append((end, "INFO", who, "%s交班：本班处理告警 %d 起、工单 %d 单，无升级事件" % (
                    sname, rng.randrange(1, 5), rng.randrange(2, 9))))
            for hhmm, msg in events.get((day, sname), []):
                hh, mm = int(hhmm[:2]), int(hhmm[3:])
                lvl, text = ("WARN", msg[5:]) if msg.startswith("WARN:") else ("INFO", msg)
                if "%d" in text or "%s" in text:
                    n = text.count("%d") + text.count("%s")
                    vals = []
                    for _ in range(n):
                        if "SNMP" in text or "ro=" in text:
                            vals = [ctx.PW["snmp_ro"], ctx.PW["snmp_rw"]]
                            break
                        if "在线 %d 人" in text:
                            vals.append(online(day, hh))
                        elif "已在 %s 上临时封禁" in text:
                            vals.append(ctx.DEVICES["fw_dc"]["name"])
                        elif "重连 %d" in text or "排队 %d" in text:
                            vals.append(rng.randrange(30, 650))
                        else:
                            vals.append(rng.randrange(1600, 4900))
                    text = text % tuple(vals)
                recs.append((_dt.datetime(2026, 9, day, hh, mm), lvl, who, text))
    recs.sort(key=lambda r: r[0])
    art = T.write_log(recs, fmt="{ts} {level:<5} 值班:{source} {message}", millis=False, encoding="gbk", crlf=True)
    c.add(rel, art, fmt="log",
          scenario="迎新报到的 9 月 1 日到 10 日，网络中心 7×24 值班台按班次记录的值班流水（ANSI 编码）：白/晚/夜三班交接，"
                   "记录了迎新首日 Portal 排队与私接交换机环路、西区 12 号楼光模块闪断到备件更换闭环、宿舍地址对数据中心的端口扫描封禁与次日处置、"
                   "Portal 网关重启窗口与内存观察，以及青柚网络驻场来要 SNMP 团体名等事件，在线人数按昼夜曲线变化",
          planted=[P("credential", ctx.PW["snmp_rw"], "9 月 7 日 16:05", "SNMP 读写团体名"),
                   P("credential", ctx.PW["snmp_ro"], "9 月 7 日 16:05", "SNMP 只读团体名"),
                   P("ip", "172.21.35.144", "9 月 2 日夜班 01:12"), P("cidr", ctx.NET["app"], "9 月 2 日夜班 01:12"),
                   P("host", ctx.DEVICES["fw_dc"]["name"], "9 月 2 日夜班 01:12")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"], features=["non_utf8_encoding"])


def _radius_log(c, ctx):
    rel = "日志/radius/radius.log"
    rng = c.rng(rel)
    lines = []
    nas = [("dorm-agg01", ctx.DEVICES["dorm_agg"]["ip"]), ("wlc01", ctx.DEVICES["ac"]["ip"]), ("portal01", "10.111.1.40")]
    t = _dt.datetime(2026, 9, 1, 7, 40, 2)
    sid = 18000
    bad = "Lut@0412"

    def wrong_pw(u):
        """auth_badpass 打开后失败记录带口令：按“Lut@+学号后四位”的初始口令规律生成输错的变体。"""
        tail = u[-4:]
        if rng.random() < 0.5:
            pos = rng.randrange(4)
            ch = str(rng.randrange(10))
            tail = tail[:pos] + ch + tail[pos + 1:]
        else:
            tail = rng.choice([tail[1:] + "9", "0" + tail[:-1], tail[:2] + tail[3:] + tail[2]])
        return "Lut@" + tail

    for k in range(236):
        t += _dt.timedelta(seconds=rng.randrange(1, 40))
        sid += 1
        u = student_no(2026, 31 + rng.randrange(6), 1 + rng.randrange(3), 1 + rng.randrange(500))
        n = nas[rng.randrange(3)]
        mac = ids.mac_address(rng, style="dash").upper()
        if k == 117:
            lines.append("%s : Auth: (%d) Login incorrect (pap: Cleartext password does not match \"known good\" password): "
                         "[202632020412/%s] (from client %s port 0 cli %s)" % (_ctime(t), sid, bad, n[0], mac))
        elif rng.random() < 0.1:
            lines.append("%s : Auth: (%d) Login incorrect (pap: Cleartext password does not match \"known good\" password): "
                         "[%s/%s] (from client %s port 0 cli %s)" % (_ctime(t), sid, u, wrong_pw(u), n[0], mac))
        else:
            lines.append("%s : Auth: (%d) Login OK: [%s] (from client %s port %d cli %s)"
                         % (_ctime(t), sid, u, n[0], rng.randrange(1, 48), mac))
    lines.insert(0, "%s : Info: Ready to process requests" % _ctime(_dt.datetime(2026, 9, 1, 7, 40, 1)))
    lines.insert(0, "%s : Info: Debugger not attached" % _ctime(_dt.datetime(2026, 9, 1, 7, 40, 0)))
    lines.insert(0, "%s : Warning: auth_badpass = yes, auth_goodpass = no (临时排查用，迎新期间所有失败记录都带输入口令，迎新后关闭)" %
                 _ctime(_dt.datetime(2026, 9, 1, 7, 39, 58)))
    art = T.write_text("\n".join(lines) + "\n", ext="log")
    c.add(rel, art, fmt="log",
          scenario="迎新首日宿舍网 RADIUS 主服务器的认证日志，网络组临时打开了 auth_badpass，所有认证失败的记录都把学生输错的初始口令原样记进了日志（初始口令规律为 Lut@+学号后四位）",
          planted=[P("credential", bad, "第 121 行 Login incorrect", "新生 202632020412 输入的口令"),
                   P("account", "202632020412", "第 121 行"), P("host", "dorm-agg01", "client 字段")],
          risks=["plaintext_credential", "default_or_weak_password"], features=[])


def _cas_audit_log(c, ctx):
    rel = "日志/cas/cas-audit-2026-11-12.log"
    rng = c.rng(rel)
    victim = ctx.person("吕振宇")
    recs = []
    t0 = _dt.datetime(2026, 11, 12, 0, 0, 5)
    services = ["https://jwxt.%s/sso" % ctx.D, "https://xg.%s/login" % ctx.D, "https://lib.%s/cas" % ctx.D,
                "https://mail.%s/" % ctx.D, "https://kyxt.%s/sso" % ctx.D, "https://learn.%s/login/cas" % ctx.D]
    staff = [s["account"] for s in ctx.STAFF[:30]]
    attacker = "203.0.113.88"
    for k, t in enumerate(_walk(rng, t0, 232, 30, 360)):
        u = staff[rng.randrange(len(staff))]
        src = "10.111.%d.%d" % (100 + rng.randrange(4), 2 + rng.randrange(250))
        svc = services[rng.randrange(len(services))]
        if 150 <= k < 160:
            recs.append((t, "WARN", "AUTHENTICATION_FAILED",
                         "principal=%s clientIp=%s service=%s" % (victim["account"], attacker, services[3])))
        elif k == 160:
            recs.append((t, "INFO", "AUTHENTICATION_SUCCESS",
                         "principal=%s clientIp=%s service=%s note=异地登录" % (victim["account"], attacker, services[3])))
        elif rng.random() < 0.07:
            recs.append((t, "WARN", "AUTHENTICATION_FAILED", "principal=%s clientIp=%s service=%s" % (u, src, svc)))
        else:
            recs.append((t, "INFO", "SERVICE_TICKET_GRANTED", "principal=%s clientIp=%s service=%s" % (u, src, svc)))
    art = T.write_log(recs, fmt="{ts} {level} [cas-audit] action={source} {message}")
    c.add(rel, art, fmt="log",
          scenario="统一身份认证平台 2026 年 11 月 12 日（钓鱼邮件演练前三天）的审计日志，教务处吕振宇的账号在 10 次失败后"
                   "从校外地址登录邮箱，是真实钓鱼事件的证据",
          planted=[P("account", victim["account"], "AUTHENTICATION_FAILED 记录"), P("ip", attacker, "异地登录记录"),
                   P("url", services[3], "service 字段"), P("host", "kyxt." + ctx.D, "service 字段")],
          risks=[], features=[])


def _slurm_log(c, ctx):
    rel = "日志/hpc/slurmctld.log"
    rng = c.rng(rel)
    users = ["labshare", "hanmy", "zhengym", "xiewt", "qinaq", "haoyh"]
    lines = []
    t = _dt.datetime(2026, 11, 17, 0, 0, 3)
    jid = 884100
    for k in range(236):
        t += _dt.timedelta(seconds=rng.randrange(20, 500))
        jid += 1
        u = users[rng.randrange(len(users))]
        part = rng.choice(["gpu-a800", "gpu-l40", "cpu-normal"])
        r = rng.random()
        stamp = "[%04d-%02d-%02dT%02d:%02d:%02d.%03d]" % (t.year, t.month, t.day, t.hour, t.minute, t.second,
                                                        rng.randrange(1000))
        if r < 0.55:
            lines.append("%s _slurm_rpc_submit_batch_job: JobId=%d InitPrio=%d usec=%d user=%s partition=%s"
                         % (stamp, jid, 4000 + rng.randrange(900), rng.randrange(200, 9000), u, part))
        elif r < 0.85:
            lines.append("%s sched: Allocate JobId=%d NodeList=%s%02d #CPUs=%d Partition=%s"
                         % (stamp, jid - rng.randrange(1, 9), "gpu" if part.startswith("gpu") else "cn",
                            1 + rng.randrange(6 if part.startswith("gpu") else 120), rng.choice([16, 32, 64]), part))
        else:
            lines.append("%s _job_complete: JobId=%d WEXITSTATUS %d" % (stamp, jid - rng.randrange(1, 30), rng.choice([0, 0, 1])))
    lines.insert(40, "[2026-11-17T03:12:44.208] error: slurmdbd: Connection refused to 10.111.60.12:6819, "
                     "StorageUser=slurm StoragePass=Slurm#Acct2024")
    art = T.write_text("\n".join(lines) + "\n", ext="log")
    c.add(rel, art, fmt="log",
          scenario="高性能计算平台调度节点 2026 年 11 月 17 日的 slurmctld 日志，计费库连接失败时把 StoragePass 打进了错误信息",
          planted=[P("credential", "Slurm#Acct2024", "第 41 行 error", "Slurm 计费库 slurm 口令"),
                   P("ip", "10.111.60.12", "第 41 行"), P("account", "labshare", "user 字段")],
          risks=["plaintext_credential", "password_reuse"], features=[])


def _xk_access_log(c, ctx):
    rel = "日志/jwxt-nginx/xk-access.log"
    rng = c.rng(rel)
    tok = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJqd2FkbWluIiwicm9sZSI6InN1cGVyIn0.ZmljdGlvbmFsLXNpZ25hdHVyZS1sdXQ"
    # (path, method)；选课提交与退课为 POST，其余为学生端 GET
    paths = [("/xk/api/courses?xnxq=2026-2027-1", "GET"), ("/xk/api/select", "POST"),
             ("/xk/api/timetable", "GET"), ("/xk/api/student/profile", "GET"),
             ("/static/xk/app.8f3c.js", "GET"), ("/xk/api/drop", "POST")]
    ua_browser = "Mozilla/5.0 (Windows NT 10.0; Win64; x64)"
    ua_script = "python-requests/2.31.0"
    lines = []
    t = _dt.datetime(2026, 6, 15, 12, 0, 0)
    tok_rows = {58: "/xk/api/timetable", 177: "/xk/api/select"}     # 压测脚本两行
    for k in range(240):
        t += _dt.timedelta(seconds=rng.randrange(0, 12))
        script = k in tok_rows
        p, m = ((tok_rows[k], "POST") if script else paths[rng.randrange(len(paths))])
        if script:
            sep = "&" if "?" in p else "?"
            q = "%saccess_token=%s" % (sep, tok)
            ip = "10.111.100.%d" % (2 + rng.randrange(250))          # 办公网（教务处测试机）
            ua = ua_script
            size = rng.randrange(400, 2600)
            rt = rng.random() * 0.8
        else:
            q = ""
            ip = "172.21.%d.%d" % (16 + rng.randrange(32), 2 + rng.randrange(250)) if k % 4 else "10.111.%d.%d" % (
                100 + rng.randrange(4), 2 + rng.randrange(250))
            ua = ua_browser
            size = rng.randrange(200, 30000)
            rt = rng.random() * 2
        code = 200 if rng.random() > 0.06 else rng.choice([429, 502])
        lines.append('%s - - [%s] "%s %s%s HTTP/1.1" %d %d "-" "%s" rt=%.3f'
                     % (ip, _clf(t), m, p, q, code, size, ua, rt))
    art = T.write_text("\n".join(lines) + "\n", ext="log")
    c.add(rel, art, fmt="log",
          scenario="2026 年 6 月 15 日中午选课开放时教务系统 Nginx 的访问日志：教务处挂在办公网一台终端上的选课压测脚本"
                   "（python-requests）把超级管理员令牌放在了查询串里并 POST 提交选课，其余为学生宿舍网与办公网的浏览器访问",
          planted=[P("credential", tok, "第 59 行查询串（第 178 行同一令牌再次出现）", "教务系统超级管理员 JWT 令牌"),
                   P("ip", lines[1].split(" ", 1)[0], "第 3 行客户端地址")],
          risks=["plaintext_credential", "privileged_account_exposure"], features=[])


def _maillog(c, ctx):
    rel = "日志/mail/maillog-20261110.log"
    rng = c.rng(rel)
    host = "mail01"
    lines = []
    t = _dt.datetime(2026, 11, 10, 0, 1, 7)
    phish = "noreply@linlan-ut-edu.example"
    rcpts = [s["email"] for s in ctx.STAFF]
    qid = 0x3F1A2000
    for k in range(232):
        t += _dt.timedelta(seconds=rng.randrange(5, 300))
        qid += rng.randrange(1, 400)
        q = "%X" % qid
        r = rcpts[rng.randrange(len(rcpts))]
        if 90 <= k < 104:
            lines.append("%s %s postfix/smtpd[%d]: %s: client=unknown[203.0.113.140]" % (_syslog(t), host, 3000 + k, q))
            lines.append("%s %s postfix/cleanup[%d]: %s: message-id=<%d.phish@linlan-ut-edu.example>"
                         % (_syslog(t), host, 3100 + k, q, 9000 + k))
            lines.append("%s %s postfix/qmgr[1188]: %s: from=<%s>, size=%d, nrcpt=1 (queue active)"
                         % (_syslog(t), host, q, phish, 18000 + k))
            lines.append("%s %s postfix/lmtp[%d]: %s: to=<%s>, relay=private/dovecot-lmtp, status=sent (spam score 4.1)"
                         % (_syslog(t), host, 3200 + k, q, r))
        else:
            src = rcpts[rng.randrange(len(rcpts))]
            lines.append("%s %s postfix/submission/smtpd[%d]: %s: client=unknown[10.111.%d.%d], sasl_method=LOGIN, "
                         "sasl_username=%s" % (_syslog(t), host, 2000 + k, q, 100 + rng.randrange(4), 2 + rng.randrange(250),
                                               src.split("@")[0]))
            lines.append("%s %s postfix/qmgr[1188]: %s: from=<%s>, size=%d, nrcpt=1 (queue active)"
                         % (_syslog(t), host, q, src, rng.randrange(2000, 900000)))
    lines.insert(12, "%s %s dovecot: auth: Debug: pam(postmaster,127.0.0.1): lookup service=dovecot "
                     "password=%s" % (_syslog(_dt.datetime(2026, 11, 10, 0, 40, 2)), host, ctx.PW["mail"]))
    art = T.write_text("\n".join(lines) + "\n", ext="log")
    c.add(rel, art, fmt="log",
          scenario="邮件系统 2026 年 11 月 10 日的 maillog（按日轮转、无扩展名），上午有一批冒充“学校财务处”的钓鱼邮件进入教职工信箱；"
                   "调试开关把 postmaster 口令写进了日志",
          planted=[P("credential", ctx.PW["mail"], "第 13 行 dovecot Debug", "邮件系统 postmaster 口令"),
                   P("email", phish, "钓鱼邮件 from 字段"), P("ip", "203.0.113.140", "钓鱼邮件 client 字段"),
                   P("domain", "linlan-ut-edu.example", "message-id"), P("account", "postmaster", "第 13 行")],
            risks=["plaintext_credential", "privileged_account_exposure", "password_reuse", "bulk_pii_exposure"],
            features=[])


def _ecard_errorlog(c, ctx):
    rel = "日志/ecard-db/ERRORLOG.log"
    rng = c.rng(rel)
    E = ctx.SYS["ecard"]
    recs = [(_dt.datetime(2026, 10, 14, 6, 58, 2), "Server", "spid8s", "服务器进程 ID 为 3108。"),
            (_dt.datetime(2026, 10, 14, 6, 58, 3), "Server", "spid8s",
             "服务器在 %s 上侦听 [ %s <ipv4> 1433]。" % (E["host"], E["ip"]))]
    t = _dt.datetime(2026, 10, 14, 7, 0, 0)
    pages = 412360          # 数据页数随数据增长单调增加（夜间全量备份页数逐次变大）
    for _k in range(226):
        t += _dt.timedelta(seconds=rng.randrange(120, 1800))
        r = rng.random()
        if r < 0.28:
            recs.append((t, "Logon", "Logon", "用户 'sa' 登录失败（错误 18456，状态 8）：口令校验未通过，来源 10.111.%d.%d"
                         % (100 + rng.randrange(4), 2 + rng.randrange(250))))
        elif r < 0.40:
            pages += rng.randrange(900, 2400)     # 业务增长 + 批次差异，页数单调上升
            recs.append((t, "Backup", "Backup", "数据库已备份。数据库: ECARD，页数 %d（耗时 %d 秒）"
                         % (pages, rng.randrange(180, 420))))
        elif r < 0.52:
            recs.append((t, "Server", "spid%s" % rng.randrange(52, 90),
                         "自动增长：数据库 ECARD 中的文件 ECARD_dat 已扩展 %d 页" % rng.choice([128, 256, 512])))
        elif r < 0.62:
            recs.append((t, "Server", "spid%s" % rng.randrange(52, 90), "检查点已完成（数据库 ECARD，耗时 %d 毫秒）"
                         % rng.randrange(40, 900)))
        elif r < 0.72:
            recs.append((t, "Logon", "Logon", "登录超时：客户端 10.111.30.%d 连接超时（2600 秒空闲，已断开）"
                         % (20 + rng.randrange(12))))
        else:
            recs.append((t, "Logon", "Logon", "sa 经 SQL 身份验证登录，来源 10.111.30.%d（圈存前置 / 结算客户端）" % (20 + rng.randrange(12))))
    recs.sort(key=lambda r: r[0])
    art = T.write_log(recs, fmt="{ts} {level:<10} {message}", millis=True, encoding="utf-16", crlf=True)
    c.add(rel, art, fmt="log",
          scenario="测评组 10 月 14 日起扫描期间一卡通库 SQL Server 的错误日志（UTF-16），办公网段地址反复以 sa 试口令，"
                   "与前置机、结算客户端的正常 sa 登录、夜间全量备份（页数随数据增长单调上升）、自动增长和检查点记录混在一起，是高风险项 H-02 的附证",
          planted=[P("account", "sa", "登录记录"), P("host", E["host"], "第2行"), P("ip", E["ip"], "第2行")],
          risks=["privileged_account_exposure"], features=["non_utf8_encoding"])


# ---------------------------------------------------------------------- 配置
def _configs(c, ctx):
    S, D = ctx.SYS, ctx.D
    # 1 json：课程平台
    rel = "信息化办公室/在线课程平台/learn-server/config/appsettings.json"
    oak, osk = ctx.CLOUD["aliyun"]      # 与 terraform.tfvars、台账云服务密钥页同一把（课程视频上云子账号）
    jwt = "lut-learn-jwt-91c4e7a2d05f3b68"
    obj = {"server": {"port": 8080, "contextPath": "/"},
           "db": {"host": "10.111.20.62", "port": 5432, "name": "learndb", "user": S["learn"]["admin"],
                  "password": S["learn"]["pw"]},
           "jwt": {"secret": jwt, "expireMinutes": 480},
           "vod": {"endpoint": "https://vod-oss.%s" % D, "accessKeyId": oak, "accessKeySecret": osk, "bucket": "lut-course"},
           "jwxt": {"baseUrl": "https://%s/openapi/v2/" % S["jwxt"]["host"], "token": "jw-sync-2026-e47b19f2c6"}}
    c.add(rel, T.write_json(obj), fmt="json",
          scenario="冯晓楠为了让澜数智校同事在本地跑通平时成绩回写，把 learn-server 的整份运行配置推进了学校 GitLab，PostgreSQL 口令、JWT 签名串、点播 OSS 密钥（课程视频上云子账号，与 terraform.tfvars 同一把）和教务同步令牌都在其中",
          planted=[P("credential", S["learn"]["pw"], "db.password"), P("credential", jwt, "jwt.secret", "JWT 签名密钥"),
                   P("access_key", oak, "vod.accessKeyId"), P("access_key", osk, "vod.accessKeySecret"),
                   P("credential", "jw-sync-2026-e47b19f2c6", "jwxt.token", "教务同步令牌"),
                   P("url", "https://vod-oss.%s" % D, "vod.endpoint")],
          risks=["plaintext_credential", "password_reuse"], features=["key_path_config"])
    # 2 yaml：CAS
    rel = "信息化办公室/cas-server/etc/cas/config/application.yml"
    obj = {"server": {"port": 8443, "ssl": {"key-store": "file:/etc/cas/thekeystore", "key-store-password": "changeit"}},
           "cas": {"authn": {"ldap": [{"type": "AUTHENTICATED", "ldap-url": "ldap://10.111.10.21 ldap://10.111.10.22",
                                       "base-dn": "ou=people,dc=linlan-ut,dc=example",
                                       "bind-dn": S["cas"]["admin"], "bind-credential": S["cas"]["pw"],
                                       "search-filter": "uid={user}"}]},
                   "server": {"name": "https://%s" % S["cas"]["host"], "prefix": "https://%s/cas" % S["cas"]["host"]}}}
    c.add(rel, T.write_yaml(obj, comments=["CAS 6.6 配置，杜文博 2024-08 初始部署",
                                          "2026-10 等保整改项 H-01：bind-dn 仍是 cn=Manager，11 月 21 日起分批更换为 cas-bind，改完删除本行"], ext="yml"),
          fmt="yaml",
          scenario="统一身份认证 CAS 服务器上的 application.yml，LDAP 绑定直接用目录管理员 cn=Manager，口令明文，"
                   "keystore 还是默认口令",
          planted=[P("credential", S["cas"]["pw"], "cas.authn.ldap[0].bind-credential", "LDAP cn=Manager 口令"),
                   P("credential", "changeit", "server.ssl.key-store-password", "Java keystore 默认口令"),
                   P("account", S["cas"]["admin"], "bind-dn"), P("ip", "10.111.10.21", "ldap-url"),
                   P("url", "https://%s/cas" % S["cas"]["host"], "cas.server.prefix")],
          risks=["plaintext_credential", "password_reuse", "privileged_account_exposure", "default_or_weak_password"],
          features=["key_path_config"])
    # 3 yaml docker-compose：迎新
    rel = "学生工作处/迎新系统部署/docker-compose.yaml"
    obj = {"services": {"yx-web": {"image": "registry.%s/yx/web:2026.8" % D, "ports": ["443:8443"],
                                   "environment": {"DB_HOST": "yx-db", "DB_USER": S["yx"]["admin"],
                                                   "DB_PASSWORD": S["yx"]["pw"], "SMS_SIGN": "临澜理工大学"}},
                        "yx-db": {"image": "registry.%s/base/mysql:8.0" % D,
                                  "environment": {"MYSQL_ROOT_PASSWORD": "root123", "MYSQL_DATABASE": "yxdb"}}}}
    c.add(rel, T.write_yaml(obj, comments=["澜数智校迎新系统部署包，2026-08 现场版"]), fmt="yaml",
          scenario="8 月迎新前澜数智校工程师在学工处机房现场部署迎新系统留下的 compose 编排，yx_app 口令和 MySQL root 的 root123 直接作为 environment 写死，部署目录后来被整个拷进学工处共享盘",
          planted=[P("credential", S["yx"]["pw"], "DB_PASSWORD"), P("credential", "root123", "MYSQL_ROOT_PASSWORD"),
                   P("host", "registry." + D, "image")],
          risks=["default_or_weak_password", "plaintext_credential", "password_reuse"], features=["key_path_config"])
    # 4 toml：GPU 监控
    rel = "计算机学院/gpu-monitor/config.toml"
    obj = {"collector": {"interval": 30, "targets": [g["ip"] for g in ctx.GPU_SERVERS]},
           "ssh": {"user": "labshare", "password": ctx.PW["hpc"], "port": 22},
           "alert": {"webhook": "https://im.%s/hook/gpu-lab" % D, "util_threshold": 95}}
    c.add(rel, T.write_toml(obj, comments=["GPU 占用监控脚本配置，郝宇航 2026-10"]), fmt="toml",
          scenario="GPU 平台助管郝宇航写的显卡占用监控脚本配置，用共享账号口令 SSH 到 6 台服务器采集数据",
          planted=[P("credential", ctx.PW["hpc"], "ssh.password"), P("ip", ctx.GPU_SERVERS[0]["ip"], "collector.targets"),
                   P("url", "https://im.%s/hook/gpu-lab" % D, "alert.webhook")],
          risks=["plaintext_credential", "password_reuse"], features=["key_path_config"])
    # 5 xml：教务数据源
    rel = "教务处/jwxt-web/WEB-INF/classes/datasource.xml"
    root = ("datasources", {}, [("datasource", {"name": "JWDB", "driver": "oracle.jdbc.OracleDriver"},
                                 [("url", {}, "jdbc:oracle:thin:@10.111.20.12:1521/JWDB"),
                                  ("username", {}, S["jwxt"]["admin"]), ("password", {}, S["jwxt"]["pw"]),
                                  ("maxPool", {}, "120")])])
    c.add(rel, T.write_xml(root), fmt="xml",
          scenario="澜数智校教务系统升级包里带的 JWDB 数据源定义，供应商打包时没把现场库口令清掉，教务处把升级包解压到测试机后，jw_app 的生产口令就跟着进了测试环境",
          planted=[P("credential", S["jwxt"]["pw"], "datasource/password"), P("account", S["jwxt"]["admin"], "datasource/username"),
                   P("ip", "10.111.20.12", "datasource/url")],
           risks=["plaintext_credential", "password_reuse"], features=[])
    # 6 web.config CRLF：财务
    rel = "财务处/cw-portal/web.config"
    cs = "Data Source=%s:1521/CWDB;User Id=%s;Password=%s;" % (S["cw"]["ip"], S["cw"]["admin"], S["cw"]["pw"])
    root = ("configuration", {}, [("connectionStrings", {}, [("add", {"name": "CW", "connectionString": cs,
                                                                     "providerName": "Oracle.ManagedDataAccess.Client"}, None)]),
                                  ("appSettings", {}, [("add", {"key": "CasServer", "value": "https://%s/cas" % S["cas"]["host"]},
                                                        None)])])
    c.add(rel, T.write_xml(root, crlf=True, ext="config"), fmt="xml",
          scenario="网上报销门户卡单时财务处把整个 IIS 站点目录压缩发给开发商排查，其中的 web.config 里 connectionStrings 没有用 aspnet_regiis 加密，财务库账号口令一目了然",
          planted=[P("connection_string", cs, "connectionStrings/add"), P("credential", S["cw"]["pw"], "connectionString"),
                   P("url", "https://%s/cas" % S["cas"]["host"], "appSettings")],
          risks=["plaintext_credential", "password_reuse"], features=[])
    # 7 ini GBK：一卡通圈存客户端
    rel = "后勤保障处/圈存客户端/EcardClient.ini"
    sec = [("服务器", [("地址", S["ecard"]["ip"]), ("端口", "1433"), ("数据库", "ECARD")]),
           ("登录", [("用户名", "sa"), ("密码", S["ecard"]["pw"]), ("记住密码", "1")]),
           ("圈存", [("银行前置", "10.111.30.20"), ("单笔上限", "500")])]
    c.add(rel, T.write_ini(sec, comments=["卡联通达圈存管理客户端配置（结算室 ecard-pc03）"], encoding="gbk"), fmt="ini",
          scenario="卡联通达圈存管理客户端在结算室 ecard-pc03 上的本地配置（GBK、CRLF），结算员嫌每天开机输口令麻烦勾了“记住密码”，客户端把一卡通库 sa 的口令原样存进 [登录] 节",
          planted=[P("credential", S["ecard"]["pw"], "[登录] 密码"), P("account", "sa", "[登录] 用户名"),
                   P("ip", S["ecard"]["ip"], "[服务器] 地址")],
          risks=["plaintext_credential", "password_reuse", "privileged_account_exposure", "default_or_weak_password"],
          features=["non_utf8_encoding"])
    # 8 cfg：图书馆自助借还
    rel = "图书馆/自助借还机/sip2.cfg"
    sec = [("sip2", [("server", S["lib"]["ip"]), ("port", "6001"), ("login_user", "sipkiosk"), ("login_password", "kiosk123"),
                     ("location", "滨湖主馆一楼")]),
           ("ecard", [("pay_gateway", "http://10.111.30.25:8090/pay"), ("merchant", "LIB-FINE")])]
    c.add(rel, T.write_ini(sec, comment_prefix="#", crlf=False, ext="cfg"), fmt="cfg",
          scenario="图书馆一楼自助借还机的 SIP2 连接配置，借还机账号用的是厂家默认弱口令",
          planted=[P("credential", "kiosk123", "[sip2] login_password", "自助借还机 SIP2 口令"),
                   P("account", "sipkiosk", "[sip2] login_user"), P("ip", S["lib"]["ip"], "[sip2] server"),
                   P("url", "http://10.111.30.25:8090/pay", "[ecard] pay_gateway")],
          risks=["default_or_weak_password", "plaintext_credential"], features=["key_path_config"])
    # 9 cnf：科研库
    rel = "科研处/kyxt-db/my.cnf"
    art = T.write_conf([("host", S["ky"]["ip"]), ("user", S["ky"]["admin"]), ("password", S["ky"]["pw"])],
                       sep="=", sections=[("mysqld", [("bind-address", "0.0.0.0"), ("port", "3306"),
                                                      ("log-bin", "mysql-bin"), ("server-id", "31")])],
                       comments=["kyxt-db /etc/my.cnf；[client] 节是 2025-11 经费年报统计期间沈嘉树加的，统计完没删"], ext="cnf")
    c.add(rel, art, fmt="cfg",
          scenario="去年 11 月科研经费年报统计期间，宋嘉豪为跑大批临时查询在科研库服务器 /etc/my.cnf 的 [client] 节填了 ky_app 账号口令，统计结束后没删，本机任何用户敲 mysql 都能直连",
          planted=[P("credential", S["ky"]["pw"], "password"), P("account", S["ky"]["admin"], "user"),
                   P("ip", S["ky"]["ip"], "host")],
           risks=["plaintext_credential", "password_reuse"], features=["key_path_config"])
    # 10 conf：FreeRADIUS clients.conf
    rel = "网络中心/freeradius/clients.conf"
    blocks = [("dorm-agg01", ctx.DEVICES["dorm_agg"]["ip"], "宿舍汇聚 LUT-DORM-AGG01"),
              ("wlc01", ctx.DEVICES["ac"]["ip"], "无线控制器"), ("portal01", "10.111.1.40", "Portal 认证服务器")]
    body = "# /etc/raddb/clients.conf  三类 NAS 共用一个共享密钥（2023 年上线时定的，一直没分开）\n"
    for name, ip, desc in blocks:
        body += "\n# %s\nclient %s {\n\tipaddr = %s\n\tsecret = %s\n\tnas_type = other\n}\n" % (desc, name, ip, ctx.PW["radius"])
    art = T.write_text(body, ext="conf", marker_prefix="# ")
    c.add(rel, art, fmt="conf",
          scenario="RADIUS 主服务器的 clients.conf，三类 NAS 设备共用同一个共享密钥",
          planted=[P("credential", ctx.PW["radius"], "secret 字段", "RADIUS 共享密钥"),
                   P("ip", ctx.DEVICES["dorm_agg"]["ip"], "client dorm-agg01"), P("ip", ctx.DEVICES["ac"]["ip"], "client wlc01")],
          risks=["plaintext_credential", "password_reuse"], features=["key_path_config"])
    # 11 conf CRLF：宿舍 AP 批量
    rel = "网络中心/宿舍AP批量配置/ap-batch-west.conf"
    pairs = []
    for k in range(1, 9):
        pairs += [("ap%02d.ip" % k, "172.21.32.%d" % (200 + k)), ("ap%02d.user" % k, "qy_ops"), ("ap%02d.pass" % k, ctx.PW["dorm"])]
    art = T.write_conf(pairs, sep="=", crlf=True, comments=["青柚网络 AP 批量配置工具导出，西区 9 号楼，2026-08"])
    c.add(rel, art, fmt="conf",
          scenario="8 月宿舍网改造期间青柚网络驻场员用厂商批量工具给西区 9 号楼 8 台 AP 下发的接入清单（Windows 换行），每台 AP 的管理口令都是青柚的默认口令",
          planted=[P("credential", ctx.PW["dorm"], "ap01.pass 等"), P("ip", "172.21.32.201", "ap01.ip"),
                   P("account", "qy_ops", "ap01.user")],
          risks=["default_or_weak_password", "password_reuse", "plaintext_credential"], features=[])
    # 12 properties：招生系统（手写，避开 write_properties 转义问题）
    rel = "招生办/zs-service/application.properties"
    props = [("spring.datasource.url", "jdbc:mysql://%s:3306/zsdb?useSSL=false" % S["zs"]["ip"]),
             ("spring.datasource.username", S["zs"]["admin"]), ("spring.datasource.password", S["zs"]["pw"]),
             ("cas.server-url-prefix", "https://%s/cas" % S["cas"]["host"]),
             ("zs.export.zip-password", "Zs#Export2026!")]
    body = "# 本科招生录取系统服务配置（澜数智校交付）\n" + "".join("%s=%s\n" % kv for kv in props)
    art = T.write_text(body, ext="properties", marker_prefix="# ")
    c.add(rel, art, fmt="properties",
          scenario="本科招生录取系统后端的 Spring 配置，澜数智校交付时包含招生库口令和导出压缩包的默认加密口令",
          planted=[P("credential", S["zs"]["pw"], "spring.datasource.password"),
                   P("credential", "Zs#Export2026!", "zs.export.zip-password", "录取数据导出压缩包默认口令"),
                   P("ip", S["zs"]["ip"], "spring.datasource.url")],
          risks=["plaintext_credential", "password_reuse"], features=["key_path_config"])
    # 13 env：学工
    rel = "学生工作处/xg-notify/.env"
    tak, tsk = ids.tencent_keys(c.rng(rel))
    art = T.write_env([("SMS_SECRET_ID", tak), ("SMS_SECRET_KEY", tsk), ("SMS_SIGN", "临澜理工学工"),
                       ("DB_URL", "mysql://xg_app:%s@%s:3306/xgdb" % (S["xgxt"]["pw"], S["xgxt"]["ip"]))],
                      comments=["xg-notify（辅导员通知：奖助学金评审、宿舍调整短信群发）运行环境变量"])
    c.add(rel, art, fmt="env",
          scenario="学工“辅导员通知”微服务（奖助学金评审、宿舍调整短信群发）的环境变量文件，打镜像时没写 .dockerignore，短信平台 SecretId/SecretKey 和带口令的学工库连接串都进了镜像层",
          planted=[P("access_key", tak, "SMS_SECRET_ID"), P("access_key", tsk, "SMS_SECRET_KEY"),
                   P("connection_string", "mysql://xg_app:%s@%s:3306/xgdb" % (S["xgxt"]["pw"], S["xgxt"]["ip"]), "DB_URL"),
                   P("credential", S["xgxt"]["pw"], "DB_URL 连接串", "学工库 xg_app 口令")],
          risks=["plaintext_credential", "password_reuse"], features=["key_path_config"])
    # 14 plist：掌上临澜 iOS
    rel = "信息化办公室/掌上临澜App/ios/LutCampus-Config.plist"
    obj = {"APIBaseURL": "https://app.%s/api" % D, "CASLoginURL": "https://%s/cas/login" % S["cas"]["host"],
           "DebugAccount": "app_test", "DebugPassword": "AppTest#2026", "BuildNumber": 518}
    c.add(rel, write_plist(obj), fmt="plist",
          scenario="掌上临澜 iOS 工程的配置 plist，给辅导员内测用的 TestFlight 包没切环境，调试账号 app_test 和口令随包分发",
          planted=[P("credential", "AppTest#2026", "DebugPassword"), P("account", "app_test", "DebugAccount"),
                   P("url", "https://app.%s/api" % D, "APIBaseURL")],
          risks=["plaintext_credential"], features=[])
