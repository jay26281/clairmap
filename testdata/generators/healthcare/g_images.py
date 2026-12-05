"""图片：聊天截图、终端截图、登录页截图、表格截图、监控大屏、设备便签、授权书扫描件。"""
from __future__ import annotations

import datetime as dt

from fmtkit import images

from . import profile as PF
from .common import P, Ctx, gen, opens
from .plan import BY_KEY

person = PF.person
V = PF.VENDORS
DOM = PF.DOMAIN


def _add(c: Ctx, key: str, art, planted):
    c.add(key, art, planted, ocr_text=art.meta["ocr_lines"])


# ----------------------------------------------------------------------------------------------------------------
@gen("I1")
def i1(c: Ctx):
    his = PF.SYSTEMS["his"]
    zip_path = BY_KEY["A3"].path
    msgs = [
        ("孙静", "2024-10-16 09:42", "林浩，病案质控抽查的第一批材料能帮忙打个包吗？质控科下午两点要看。", False),
        ("林浩", "2024-10-16 09:51", "打好了，邮件发你了。压缩包加了密，解压口令 %s，别转发。" % PF.PW_ZIP_BAZK, True),
        ("孙静", "2024-10-16 09:53", "收到，我这边解压正常，谢谢。", False),
        ("何俊峰", "2024-10-16 10:21", "顺便同步一下，HIS 应用库口令：%s" % his.db_pw, False),
        ("何俊峰", "2024-10-16 10:21", "账号 %s，地址 %s:%d，统计脚本要用。" % (his.db_user, his.db_ip, his.db_port), False),
        ("林浩", "2024-10-16 10:23", "好，我记到口令库里。", True),
        ("沈立", "2024-10-16 10:30", "群里别发口令，下次走口令库共享。", False),
    ]
    art = images.chat_screenshot(msgs, title="信息科运维协调群(9)", fmt="png", width=820, size=15)
    _add(c, "I1", art, [
        P("credential", PF.PW_ZIP_BAZK, "第 2 条消息（林浩）", opens(zip_path)),
        P("credential", his.db_pw, "第 4 条消息（何俊峰）", "A 组：HIS 应用账号 his_app 口令"),
        P("account", his.db_user, "第 5 条消息"),
        P("ip", his.db_ip, "第 5 条消息（数据库 SCAN 地址）"),
        P("person", "孙静", "消息发送人"),
        P("person", "何俊峰", "消息发送人"),
        P("person", "林浩", "消息发送人"),
        P("department", "信息科", "群名称"),
    ])


@gen("I2")
def i2(c: Ctx):
    his = PF.SYSTEMS["his"]
    art = images.terminal_screenshot([
        ("[tangxue@his-rac1 ~]$ ", "sqlplus system/%s@%s:1521/HISPDB" % (PF.PW_ORCL_SYSTEM, his.db_ip), [
            "SQL*Plus: Release 19.0.0.0.0 - Production on Tue Oct 15 22:41:07 2024", "Version 19.16.0.0.0", "",
            "Connected to:", "Oracle Database 19c Enterprise Edition Release 19.0.0.0.0 - Production"]),
        ("SQL> ", "select tablespace_name, round(used_percent,1) pct from dba_tablespace_usage_metrics where used_percent > 80;", [
            "TABLESPACE_NAME                 PCT", "------------------------------ -----", "HIS_DATA01                      86.4", "HIS_INDEX01                     83.9", "2 rows selected."]),
        ("SQL> ", "alter tablespace HIS_DATA01 add datafile '+DATA' size 32G autoextend off;", ["Tablespace altered."]),
        ("SQL> ", None, None),
    ], title="tangxue@his-rac1:~", theme="linux", fmt="png", width=1060, size=14)
    _add(c, "I2", art, [
        P("credential", PF.PW_ORCL_SYSTEM, "第 1 条命令行 sqlplus 参数", "HIS Oracle SYSTEM 口令，与交接说明隐藏文字、RMAN 脚本相同"),
        P("account", "system", "第 1 条命令行"),
        P("ip", his.db_ip, "第 1 条命令行"),
        P("host", "his-rac1", "终端提示符与标题栏"),
        P("account", "tangxue", "终端提示符"),
        P("host", "HISPDB", "第 1 条命令服务名"),
    ])


@gen("I3")
def i3(c: Ctx):
    url = "https://pacs.%s/admin/login" % DOM
    art = images.login_screen("PACS 影像管理后台", "pacsadmin", PF.PW_PACS_ADMIN, password_masked=False, url=url, subtitle="Image Archive Management Console",
                              org=PF.ORG_FULL, footer="临澜市中心医院　翊影医疗科技有限公司 PACS V5.2", remember=True, fmt="jpg", dt=dt.datetime(2024, 9, 19, 14, 20),
                              tab_title="PACS 影像管理后台 - 登录")
    _add(c, "I3", art, [
        P("credential", PF.PW_PACS_ADMIN, "密码框（浏览器记住密码，明文显示）", "B 组：PACS 管理后台口令"),
        P("account", "pacsadmin", "用户名框"),
        P("url", url, "地址栏"),
        P("organization", PF.ORG_FULL, "页面抬头"),
        P("organization", "翊影医疗科技有限公司", "页脚"),
    ])


@gen("I4")
def i4(c: Ctx):
    rows = [["病区", "共享账号", "临时口令", "主护士站终端", "护士长"]]
    for w in PF.WARDS:
        if w.active and w.no in (1, 2, 3, 4, 5, 6, 10):
            rows.append(["住院部%s" % w.name.replace("住院部", ""), w.account, PF.PW_NURSE, w.ips[0], ""])
    heads = {1: "（护士长）", 10: "段玉兰"}
    for r in rows[1:]:
        r[4] = heads.get(int(r[1][-2:]), "—")
    art = images.table_screenshot(rows, title="内网 OA　护理部　护士站共享账号一览（临时口令，10 月 31 日前有效）", style="web", fmt="bmp", size=14,
                                  footer="共 7 条　发布人：范秀英　2024-10-21")
    _add(c, "I4", art, [
        P("credential", PF.PW_NURSE, "表格“临时口令”列", "C 组：护士站共享账号弱口令"),
        P("account", PF.ward(10).account, "表格“共享账号”列"),
        P("account", PF.ward(1).account, "表格“共享账号”列"),
        P("ip", PF.ward(10).ips[0], "表格“主护士站终端”列"),
        P("ip", PF.ward(4).ips[0], "表格“主护士站终端”列"),
        P("person", "段玉兰", "表格“护士长”列"),
        P("person", "范秀英", "表脚发布人"),
        P("department", "护理部", "标题"),
    ])


@gen("I5")
def i5(c: Ctx):
    # 截图与导出文件 X2 同源：同窗口标题、同 sheet、同前 9 行；显示前 6 列（身份证列在 X2 中隐藏，截图不可见）
    pts = sorted(PF.OCT_OUT, key=lambda p: (p.discharge, p.inpatient_no))[:9]
    rows = [["序号", "住院号", "病案号", "姓名", "性别", "年龄"]]
    for i, p in enumerate(pts, 1):
        rows.append([str(i), p.inpatient_no, p.record_no, p.name, p.sex, str(p.age(p.discharge))])
    art = images.table_screenshot(rows, style="excel", filename="2024年10月出院患者信息导出.xlsx", sheet_name="出院患者明细", fmt="tif", size=14)
    pl = []
    for p in pts[:3]:
        pl += [P("person", p.name, "表格 D 列"), P("account", p.inpatient_no, "表格 B 列"), P("account", p.record_no, "表格 C 列")]
    pl += [P("person", pts[5].name, "表格 D 列"), P("account", pts[5].inpatient_no, "表格 B 列")]
    _add(c, "I5", art, pl)


@gen("I6")
def i6(c: Ctx):
    art = images.dashboard_screenshot("临澜市中心医院信息中心机房监控大屏", [
        {"title": "PACS 存储使用率", "value": "91.3", "unit": "%", "series": [82.0, 84.5, 86.1, 88.0, 89.4, 91.3], "status": "crit",
         "note": ["pacs-stor01 10.121.20.45", "剩余约 4.2 TB，预计 3 周后写满"]},
        {"title": "核心交换机 CPU", "value": "37.2", "unit": "%", "series": [31, 33, 35, 36, 38, 37.2], "status": "ok",
         "note": "LLCH-CORE-SW01 10.121.254.1"},
        {"title": "HIS 数据库会话数", "value": 642, "unit": "个", "series": [420, 515, 598, 631, 642], "kind": "bar", "labels": ["08:00", "09:00", "10:00", "11:00", "12:00"]},
        {"title": "未处理告警", "value": 3, "unit": "条", "status": "warn",
         "note": ["his-rac1 归档目录 78%", "SNMP community: %s" % PF.SNMP_RO, "医保前置机心跳延迟"]},
        {"title": "机房温度 / 湿度", "value": "23.5", "unit": "℃", "series": [23.0, 23.1, 23.4, 23.5, 23.5], "status": "ok", "note": "A 列 03 柜  湿度 47%"},
        {"title": "备份任务", "value": "100", "unit": "%", "series": [100, 100, 100, 100], "status": "ok", "note": "RMAN 增量备份 01:30 完成"},
    ], subtitle="2024-10-17 11:20 刷新", fmt="webp", dt=dt.datetime(2024, 10, 17, 11, 20))
    _add(c, "I6", art, [
        P("credential", PF.SNMP_RO, "“未处理告警”面板说明", "SNMP 只读团体字"),
        P("ip", "10.121.254.1", "“核心交换机 CPU”面板说明"),
        P("ip", "10.121.20.45", "“PACS 存储使用率”面板说明"),
        P("host", "pacs-stor01", "“PACS 存储使用率”面板说明"),
        P("host", "LLCH-CORE-SW01", "“核心交换机 CPU”面板说明"),
        P("organization", PF.ORG_FULL, "大屏标题"),
    ])


@gen("I7")
def i7(c: Ctx):
    yb = PF.SYSTEMS["ybqz"]
    art = images.terminal_screenshot([
        ("C:\\Users\\ybqz> ", "net use Z: \\\\10.121.30.12\\ybqz_backup /user:ybqz %s" % PF.PW_YBQZ, ["命令成功完成。"]),
        ("C:\\Users\\ybqz> ", "mysql -h %s -u%s -p%s ybqz -e \"select count(*) from settle_log where settle_date='2024-10-15';\"" % (yb.db_ip, yb.db_user, yb.db_pw),
         ["mysql: [Warning] Using a password on the command line interface can be insecure.", "+----------+", "| count(*) |", "+----------+", "|     3418 |", "+----------+"]),
        ("C:\\Users\\ybqz> ", "mysqldump -h %s -u%s -p%s ybqz > Z:\\ybqz_20241015.sql" % (yb.db_ip, yb.db_user, yb.db_pw), []),
        ("C:\\Users\\ybqz> ", None, None),
    ], title="管理员: 命令提示符 - 旧医保前置机 10.121.30.11", theme="windows", fmt="gif", width=1100, size=14)
    _add(c, "I7", art, [
        P("credential", PF.PW_YBQZ, "第 1 条命令 net use /user 参数", "医保前置机 ybqz 系统账号口令"),
        P("credential", yb.db_pw, "第 2 条命令 mysql -p 参数", "医保前置库应用账号口令"),
        P("account", yb.admin, "第 1 条命令"),
        P("account", yb.db_user, "第 2 条命令"),
        P("url", "\\\\10.121.30.12\\ybqz_backup", "第 1 条命令（UNC 共享）"),
        P("ip", yb.db_ip, "第 2 条命令 mysql -h"),
        P("ip", "10.121.30.11", "窗口标题"),
    ])


@gen("I8")
def i8(c: Ctx):
    import random
    kq = V["kangqiao"]
    hlx = person("贺立新")
    ct = PF.MODALITIES[1]
    lines = [
        "康桥医疗设备有限公司",
        "",
        "   致：临澜市中心医院设备科、信息科",
        "   兹授权我公司工程师汤小鹏（电话 %s）对贵院急诊 128 排螺旋 CT（%s）实施远程维护与软件升级。" % (kq.phone, ct[0]),
        "   远程维护账号：%s　　初始口令：%s" % (PF.KQ_VPN_USER, PF.PW_KQ_VPN),
        "   设备地址：%s　　接入方式：医院 SSL VPN %s" % (ct[3], PF.VPN_HOST),
        "   授权期限：2024 年 9 月 12 日至 2025 年 9 月 11 日；期满自动失效。",
        "   我公司承诺遵守贵院《厂商远程维护管理规定》，不导出患者数据。",
        "",
        "   授权单位：康桥医疗设备有限公司　　统一社会信用代码：%s" % kq.uscc,
        "   医院联系人：%s（设备科）" % hlx.name,
        "   2024 年 9 月 12 日",
    ]
    art = images.scanned_document(lines, random.Random("healthcare/I8"), fmt="jpg", title="远程维护授权书", seal="康桥医疗设备有限公司", footer="第 1 页 共 1 页",
                                  width=1000, size=20)
    _add(c, "I8", art, [
        P("credential", PF.PW_KQ_VPN, "正文第 4 行", "康桥医疗维护账号初始口令，与合同附件三、设备联网台账相同"),
        P("account", PF.KQ_VPN_USER, "正文第 4 行"),
        P("phone", kq.phone, "正文第 3 行"),
        P("ip", ct[3], "正文第 5 行"),
        P("domain", PF.VPN_HOST, "正文第 5 行"),
        P("uscc", kq.uscc, "落款"),
        P("organization", kq.name, "抬头与落款"),
        P("person", hlx.name, "落款医院联系人"),
    ])


@gen("I9")
def i9(c: Ctx):
    lis = PF.SYSTEMS["lis"]
    lines = [
        "生化仪接口机（检验科二楼）",
        "工作站 IP：10.121.80.15",
        "串口：COM3  9600,8,N,1",
        "LIS 服务器：%s" % lis.db_ip,
        "数据库账号：sa",
        "口令：%s" % lis.db_pw,
        "双向通讯端口 5000，别改！",
        "—— 彭宇 2022.8",
    ]
    art = images.render_text(lines, "png", size=24, fg=(40, 40, 120), bg=(255, 243, 150), width=620, padding=26, line_spacing=1.6)
    _add(c, "I9", art, [
        P("credential", lis.db_pw, "便签第 6 行", "E 组：LIS 数据库 sa 弱口令"),
        P("account", "sa", "便签第 5 行"),
        P("ip", "10.121.80.15", "便签第 2 行"),
        P("ip", lis.db_ip, "便签第 4 行"),
        P("person", "彭宇", "便签落款"),
    ])


@gen("I10")
def i10(c: Ctx):
    ih = PF.SYSTEMS["ih"]
    share_pw = "Ih@Share2024"
    art = images.terminal_screenshot([
        ("PS D:\\ih-release> ", "Get-Content .env | Select-String 'PASSWORD'", [
            "DB_PASSWORD=%s" % ih.db_pw, "REDIS_PASSWORD=%s" % PF.PW_IH_REDIS, "SMTP_PASSWORD=（已移除）"]),
        ("PS D:\\ih-release> ", "net use Y: \\\\fs01.%s\\互联网医院发布 /user:LLCH\\svc_ih %s" % (DOM, share_pw), ["命令成功完成。"]),
        ("PS D:\\ih-release> ", "Get-ChildItem Y:\\ | Select-Object -First 3", [
            "    目录: Y:\\", "Mode          LastWriteTime   Length Name", "-a---   2024/10/23  17:42  58219640 ih-web-2.1.4.zip"]),
        ("PS D:\\ih-release> ", None, None),
    ], title="管理员: Windows PowerShell - ih-jump01", theme="windows", fmt="png", width=1120, size=14)
    _add(c, "I10", art, [
        P("credential", ih.db_pw, "第 1 条命令输出 DB_PASSWORD", "互联网医院 MySQL ih_app 口令"),
        P("credential", PF.PW_IH_REDIS, "第 1 条命令输出 REDIS_PASSWORD", "互联网医院 Redis 口令"),
        P("credential", share_pw, "第 2 条命令 net use 参数", "发布共享账号 svc_ih 口令"),
        P("account", "LLCH\\svc_ih", "第 2 条命令"),
        P("url", "\\\\fs01.%s\\互联网医院发布" % DOM, "第 2 条命令（UNC 共享）"),
        P("host", "ih-jump01", "窗口标题"),
    ])
