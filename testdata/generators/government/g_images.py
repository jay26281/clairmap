"""图片类：终端 / 聊天 / 表格 / 登录页 / 监控大屏 / 便签 / 拓扑草图截图与纸质材料扫描件（Windows 上用 GDI+ 渲染，中文正常显示）。"""
from __future__ import annotations

import datetime as dt
import random

from fmtkit import ids, images
from fmtkit.conventions import TEST_MARKER

from . import profile as PF
from .common import MARK, D, P, citizen, hotline_scan_ticket, rng, seat_roster, vpn_table
from .profile import AG, CRED, DOMAIN, ORG, S, SVC, SYSTEMS, VENDORS

OLD_SYS = "Sjgx#Sys2025!"          # 共享平台 Oracle SYS 的旧口令（2026-10 夜间排查时仍在使用）
WIN_LOCAL = "Win#Local2026q"       # 政务云 Windows 虚拟机本地管理员口令


# =====================================================================================================
def i01_bastion_terminal(c):
    path = "截图/堡垒机_共享平台数据库主机终端.png"
    sj = SYSTEMS["share"]
    art = images.terminal_screenshot([
        ("[fangzd@bastion01 ~]$ ", "ssh -p 2222 fangzd@sjgx-db01", ["Last login: Thu Oct 15 22:41:07 2026 from 10.61.5.10",
                                                                       "Kylin Linux Advanced Server V10 (Sword)"]),
        ("[fangzd@sjgx-db01 ~]$ ", "sqlplus sys/%s@%s:1521/SJGX as sysdba" % (OLD_SYS, sj["db_host"]),
         ["SQL*Plus: Release 19.0.0.0.0 - Production on Thu Oct 15 22:42:31 2026",
          "Connected to: Oracle Database 19c Enterprise Edition Release 19.0.0.0.0"]),
        ("SQL> ", "select sql_id, elapsed_time/1000000 sec, executions from v$sqlarea order by 2 desc fetch first 3 rows only;",
         ["SQL_ID            SEC  EXECUTIONS", "-------------  ------  ----------", "7qk3m0x9ad2uf   412.86        1830",
          "b4ncz81fr6t5h   267.30        9215", "0hpw2yv8c3s1d    98.14       41022"]),
        ("SQL> ", None, None)], theme="linux", title="fangzd@sjgx-db01: ~", width=1280, size=14)
    pl = [P("credential", OLD_SYS, "终端第 2 条命令（sqlplus 连接）"), P("account", "sys", "终端第 2 条命令"),
          P("ip", sj["db_host"], "终端第 2 条命令"), P("host", "sjgx-db01", "终端第 1 条命令与提示符")]
    c.add(path, art, pl)


# =====================================================================================================
def i02_ops_chat(c):
    path = "截图/运维群聊天记录_共享平台数据库口令.png"
    sj = SYSTEMS["share"]
    msgs = [("贾晓峰", "2026-10-15 21:03", "方老师，晚上慢查询的事情我这边先看了应用日志，是批量接口在抢连接池", False),
            ("方振东", "2026-10-15 21:05", "我登数据库看一下，你把连接串里的库地址再确认下，是 %s 对吧" % sj["db_host"], True),
            ("贾晓峰", "2026-10-15 21:06", "对的，应用账号 %s 的口令你有吗，我这边配置文件被覆盖了" % sj["db_user"], False),
            ("方振东", "2026-10-15 21:08", CRED["share_db"], True),
            ("方振东", "2026-10-15 21:08", "就是这个，别发到别的群。另外上午质检名单那个压缩包的解压密码是 %s" % CRED["zip_rx"], True),
            ("贾晓峰", "2026-10-15 21:10", "收到，我先改测试环境，生产的明早走变更", False)]
    art = images.chat_screenshot(msgs, title="信息中心运维群（12）", width=860, size=15, show_self_nick=True)
    pl = [P("credential", CRED["share_db"], "第 4 条消息"), P("credential", CRED["zip_rx"], "第 5 条消息", "用于打开 归档/加密_12345热线录音质检抽样名单.zip"),
          P("person", "方振东", "昵称"), P("person", "贾晓峰", "昵称"), P("ip", sj["db_host"], "第 2 条消息")]
    c.add(path, art, pl)


# =====================================================================================================
def i03_vpn_excel_shot(c):
    path = "截图/VPN账号分配表_截图.jpg"
    # 与源表 网络/VPN账号分配表_2026Q4.xlsx 同一数据源（common.vpn_table），列序与源表一致
    data, _ = vpn_table()
    rows = [["序号", "使用人", "所属单位", "VPN 账号", "初始口令", "手机号", "到期日"]]
    users = data[:4]  # 贾晓峰、吴启明、彭博、史晨
    for x in users:
        rows.append([x["no"], x["name"], x["org"], x["acct"], x["pwd"], x["mobile"], x["expire"].isoformat()])
    art = images.table_screenshot(rows, title=None, fmt="jpg", style="excel", filename="VPN账号分配表_2026Q4.xlsx",
                                  sheet_name="2026Q4分配")
    pl = [P("account", users[0]["acct"], "表格第 2 行"), P("account", users[1]["acct"], "表格第 3 行"),
          P("account", users[2]["acct"], "表格第 4 行"),
          P("credential", users[0]["pwd"], "表格第 2 行 初始口令"), P("credential", users[2]["pwd"], "表格第 4 行 初始口令"),
          P("person", users[0]["name"], "表格第 2 行"), P("person", users[1]["name"], "表格第 3 行"),
          P("person", users[2]["name"], "表格第 4 行"),
          P("phone", users[0]["mobile"], "表格第 2 行"), P("phone", users[1]["mobile"], "表格第 3 行"),
          P("phone", users[2]["mobile"], "表格第 4 行")]
    c.add(path, art, pl)


# =====================================================================================================
def i04_seat_roster_shot(c):
    path = "截图/12345热线坐席排班表_截图.tif"
    r = rng(path)
    roster = seat_roster()
    rows = [["工号", "姓名", "手机", "周一", "周二", "周三", "周四", "周五"]]
    for st in roster[5:9]:  # Z106—Z109：与排班表 et、坐席账号隐藏表同一数据源
        rows.append([st["seat"], st["name"], st["mobile"]] + [r.choice(["早班", "中班", "晚班", "休"]) for _ in range(5)])
    art = images.table_screenshot(rows, title="12345 热线中心 11 月第 1 周值班安排（对外包现场群）", fmt="tif", style="web", size=15)
    pl = []
    for st in roster[5:9]:
        pl += [P("person", st["name"], "表格 姓名列"), P("phone", st["mobile"], "表格 手机列")]
    c.add(path, art, pl)


# =====================================================================================================
def i05_win_console(c):
    path = "截图/政务云Windows虚拟机控制台.gif"
    art = images.terminal_screenshot([
        ("C:\\Users\\Administrator>", "hostname", ["GOV-APP-WIN03"]),
        ("C:\\Users\\Administrator>", "ipconfig | findstr IPv4", ["   IPv4 Address. . . . . . . . . . . : 10.61.12.77"]),
        ("C:\\Users\\Administrator>", "net use Z: \\\\10.61.5.60\\deploy /user:Administrator %s" % WIN_LOCAL,
         ["The command completed successfully."]),
        ("C:\\Users\\Administrator>", "type D:\\app\\config\\app.properties",
         ["server.port=8443", "spring.datasource.url=jdbc:mysql://10.61.30.23:3306/cmp", "spring.datasource.username=cmp_app"]),
        ("C:\\Users\\Administrator>", None, None)], theme="cmd", title="管理员: C:\\Windows\\system32\\cmd.exe - 栖云政务云 VNC 控制台",
        width=1000, size=14, fmt="gif")
    pl = [P("credential", WIN_LOCAL, "第 3 条命令（net use）"), P("account", "Administrator", "命令提示符与 net use 参数"),
          P("ip", "10.61.12.77", "第 2 条命令输出"), P("host", "GOV-APP-WIN03", "第 1 条命令输出")]
    c.add(path, art, pl)


# =====================================================================================================
def i06_mcu_login(c):
    path = "截图/视频会议MCU管理登录页.jpg"
    vm = SYSTEMS["vmeet"]
    url = "https://%s/mcu/login" % vm["mcu"]
    art = images.login_screen("视频会议 MCU 管理平台", vm["admin"], CRED["mcu_default"], password_masked=False, url=url,
                              subtitle="Multipoint Control Unit", org=VENDORS["yingchuan"]["name"], footer="MCU-9600 V8.2 管理控制台",
                              width=1000, height=620, fmt="jpg")
    pl = [P("account", vm["admin"], "登录框用户名"), P("credential", CRED["mcu_default"], "登录框口令（明文显示）"),
          P("url", url, "浏览器地址栏"), P("ip", vm["mcu"], "浏览器地址栏")]
    c.add(path, art, pl)


# =====================================================================================================
def i07_sticky_note(c):
    path = "截图/显示器便签_数据库口令.bmp"
    art = images.render_text(["12345 机房值班电脑便签", "", "热线库  10.61.30.51", "账号  sa", "口令  %s" % CRED["rx_sa"], "",
                              "（换班时别忘了锁屏）"], "bmp", width=520, size=22, bg=(255, 244, 150), fg=(30, 30, 140), padding=22)
    pl = [P("credential", CRED["rx_sa"], "便签第 5 行"), P("account", "sa", "便签第 4 行"), P("ip", SYSTEMS["rx"]["db_host"], "便签第 3 行")]
    c.add(path, art, pl)


# =====================================================================================================
def i08_hotline_screen(c):
    path = "截图/12345热线运行监控大屏.webp"
    cs = [citizen(rng(path + str(k))) for k in range(3)]
    panels = [{"title": "当前排队来电", "value": "17", "unit": "通", "status": "warn", "series": [4, 6, 9, 12, 15, 17], "kind": "line"},
              {"title": "在线坐席", "value": "42", "unit": "人", "status": "ok", "series": [38, 40, 41, 42, 42, 42], "kind": "bar",
               "labels": ["8时", "9时", "10时", "11时", "12时", "13时"]},
              {"title": "今日受理量", "value": "3,126", "unit": "件", "status": "ok", "series": [200, 520, 880, 1290, 1980, 3126]},
              {"title": "重点来电（重复来电 3 次以上）", "value": "3", "unit": "人", "status": "crit",
               "note": ["%s  %s  电梯停运" % (cs[0]["name"], cs[0]["phone"]), "%s  %s  噪声扰民" % (cs[1]["name"], cs[1]["phone"]),
                        "%s  %s  社保补贴" % (cs[2]["name"], cs[2]["phone"])]},
              {"title": "录音服务器", "value": "正常", "unit": "", "status": "ok", "note": "10.61.24.30  磁盘 61%"}]
    art = images.dashboard_screenshot("临澜市 12345 政务服务便民热线　运行监控", panels, fmt="webp", width=1280, subtitle="数据每 30 秒刷新",
                                      panel_height=250)
    pl = []
    for cz in cs:
        pl += [P("person", cz["name"], "重点来电面板"), P("phone", cz["phone"], "重点来电面板")]
    pl.append(P("ip", "10.61.24.30", "录音服务器面板"))
    c.add(path, art, pl)


# =====================================================================================================
def i09_topology_sketch(c):
    path = "截图/网络拓扑草图_互联网区与数据中心.png"
    sc = images.Scene(1040, 640, bg=(250, 250, 244))
    ink, blue, red = (40, 40, 40), (30, 70, 160), (190, 30, 30)

    def box(x, y, w, h, lines, color=ink):
        sc.rrect(x, y, w, h, 10, fill=(255, 255, 255), outline=color, width=2)
        for k, ln in enumerate(lines):
            sc.text(x + 10, y + 8 + k * 24, ln, size=16, color=color, h=22)
            sc.ocr(ln)

    sc.text(20, 12, "互联网区与数据中心网络草图（2026-10 叶子健）", size=20, bold=True, color=blue, h=28)
    sc.ocr("互联网区与数据中心网络草图（2026-10 叶子健）")
    box(40, 70, 230, 76, ["电信出口 203.0.113.2", "联通出口 198.51.100.2"], red)
    box(380, 70, 260, 76, ["边界防火墙 LL-FW-01", "管理地址 10.61.1.11"])
    box(750, 70, 260, 76, ["DMZ 10.61.60.0/24", "反向代理 proxy-www01"])
    box(380, 230, 260, 76, ["核心交换机 LL-CORE-SW01", "管理地址 10.61.1.1"])
    box(40, 230, 260, 76, ["出口路由器 LL-RTR-EXT-01", "上联 198.51.100.2"])
    box(40, 420, 300, 100, ["业务应用区 10.61.20.0/22", "zwfw-app01 / sjgx-app01", "rx-app01"])
    box(420, 420, 260, 100, ["数据库区 10.61.30.0/24", "sjgx-db01 10.61.30.31"])
    box(760, 420, 250, 100, ["运维管理区 10.61.5.0/24", "堡垒机 bastion01"])
    for (x1, y1, x2, y2) in [(270, 108, 380, 108), (640, 108, 750, 108), (510, 146, 510, 230), (300, 268, 380, 268),
                             (450, 306, 190, 420), (510, 306, 540, 420), (580, 306, 880, 420)]:
        sc.line(x1, y1, x2, y2, ink, 2)
    sc.text(20, 560, "SNMP 只读团体字（全网统一）：%s，核心与边界设备均启用" % CRED["snmp_ro"], size=17, color=red, h=24)
    sc.ocr("SNMP 只读团体字（全网统一）：%s，核心与边界设备均启用" % CRED["snmp_ro"])
    sc.text(20, 600, TEST_MARKER, size=11, color=(150, 150, 150), h=16)
    sc.ocr(TEST_MARKER)
    art = images.render_scene(sc, fmt="png")
    pl = [P("ip", "203.0.113.2", "左上方框"), P("ip", "10.61.1.11", "边界防火墙方框"), P("ip", "10.61.1.1", "核心交换机方框"),
          P("ip", "198.51.100.2", "联通出口方框"), P("host", "LL-FW-01", "边界防火墙方框"), P("host", "LL-CORE-SW01", "核心交换机方框"),
          P("host", "sjgx-db01", "数据库区方框"), P("cidr", "10.61.60.0/24", "DMZ 方框"), P("cidr", "10.61.30.0/24", "数据库区方框"),
          P("credential", CRED["snmp_ro"], "底部红字")]
    c.add(path, art, pl)


# =====================================================================================================
def i10_workorder_scan(c):
    path = "扫描件/12345热线工单处理单_签批扫描件.jpg"
    r = rng(path)
    cs = [citizen(r) for _ in range(2)]
    xue = S("薛红英")
    # 与来电明细 CSV、CTI 日志同一工单数据源（common.hotline_day）：取存档的那件电梯故障工单
    tk = hotline_scan_ticket()
    cz0 = dict(name=tk["name"], phone=tk["phone"], id_card=None, addr=None)
    # 来电人在 CSV 之外补充证件号与住址（纸质单登记项），用该工单自己的种子保证可复现
    cz0["id_card"] = ids.id_card(random.Random("government/共享/工单处理单/" + tk["no"]),
                                 region=PF.REGION, birth=dt.date(1957, 4, 12))
    cz0["addr"] = citizen(random.Random("government/共享/工单处理单/" + tk["no"] + "/addr"))["addr"]
    lines = ["工单编号：%s　　受理时间：%s" % (tk["no"], tk["t"].strftime("%Y-%m-%d %H:%M")),
             "来电人：%s　　联系电话：%s" % (cz0["name"], cz0["phone"]),
             "身份证号：%s" % cz0["id_card"], "家庭住址：%s" % cz0["addr"],
             "诉求内容：%s。" % tk["summary"],
             "转办单位：%s　　办理时限：3 个工作日" % tk["unit"],
             "受理坐席：%s　　来源：%s" % (tk["seat"], tk["source"]),
             "同时联系人：%s　%s" % (cs[0]["name"], cs[0]["phone"]), "邻居反映人：%s　%s" % (cs[1]["name"], cs[1]["phone"]),
             "中心主任批示：同意转办，请承办单位 3 日内反馈处理结果，热线中心跟踪督办。　%s　10 月 15 日" % xue.name]
    art = images.scanned_document(lines, r, title="12345 热线工单处理单", seal="12345热线中心", fmt="jpg", width=1000, size=19,
                                  footer="存档编号：RX-2026-10-0237")
    pl = [P("person", cz0["name"], "来电人"), P("phone", cz0["phone"], "联系电话"), P("id_card", cz0["id_card"], "身份证号"),
          P("person", cs[0]["name"], "同时联系人"), P("phone", cs[0]["phone"], "同时联系人"),
          P("person", cs[1]["name"], "邻居反映人"), P("phone", cs[1]["phone"], "邻居反映人")]
    c.add(path, art, pl)


# =====================================================================================================
def i11_share_request_scan(c):
    path = "扫描件/委办局数据共享申请表_盖章扫描件.png"
    r = rng(path)
    ag = AG["rsj"]
    tech_name, tech_phone = PF.AG_TECH["rsj"]  # 技术联系人与 GBK 申请材料压缩包共用画像里的同一手机号
    lines = ["申请单位：%s（盖章）" % ag.name, "统一社会信用代码：%s" % ag.uscc, "申请事项：城乡居民养老保险待遇资格认证数据共享",
             "申请接口：自然人基础信息核验（LLGX-GAJ-001）、社保参保状态查询", "前置机地址：%s（政务外网）" % ag.ip,
             "业务联系人：%s　%s" % (ag.contact, ag.contact_mobile), "技术联系人：%s　%s" % (tech_name, tech_phone),
             "数据安全保护措施：前置机部署在政务外网安全区，不连接互联网；调用账号由专人管理，每季度更换密钥。",
             "单位意见：同意申请。　　负责人签字：何慧　2026 年 9 月 18 日",
             "数管局审核意见：同意，接口调用额度按每日 5 万次开通。　　宋婧　2026 年 9 月 21 日"]
    art = images.scanned_document(lines, r, title="政务数据共享申请表", seal=ag.name, fmt="png", width=1000, size=19,
                                  footer="编号：SJGX-2026-0143")
    pl = [P("organization", ag.name, "申请单位栏盖章"), P("uscc", ag.uscc, "统一社会信用代码栏"), P("ip", ag.ip, "前置机地址栏"),
          P("person", ag.contact, "业务联系人"), P("phone", ag.contact_mobile, "业务联系人"),
          P("person", tech_name, "技术联系人"), P("phone", tech_phone, "技术联系人")]
    c.add(path, art, pl)


def run(c):
    i01_bastion_terminal(c)
    i02_ops_chat(c)
    i03_vpn_excel_shot(c)
    i04_seat_roster_shot(c)
    i05_win_console(c)
    i06_mcu_login(c)
    i07_sticky_note(c)
    i08_hotline_screen(c)
    i09_topology_sketch(c)
    i10_workorder_scan(c)
    i11_share_request_scan(c)
