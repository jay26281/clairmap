"""纯文本、表格文本、日志与配置文件（泱声传媒）。"""
from __future__ import annotations

import datetime as _dt
import hashlib

from fmtkit import ids
from fmtkit import textfmt as T
from fmtkit.opsfmt import write_plist

from ._util import MARK, P, dt, push_url  # noqa: F401

TZ8 = _dt.timezone(_dt.timedelta(hours=8))


def build(c, ctx):
    _handover_gbk(c, ctx)
    _ad_export_utf16(c, ctx)
    _live_ops_md(c, ctx)
    _trans_router_rst(c, ctx)
    _app_deploy_adoc(c, ctx)
    _hosts_noext(c, ctx)
    _door_csv(c, ctx)
    _vpn_audit_csv(c, ctx)
    _mam_catalog_tsv(c, ctx)
    _duty_log_gbk(c, ctx)
    _push_log(c, ctx)
    _origin_auth_log(c, ctx)
    _satmon_log(c, ctx)
    _playout_service_utf16(c, ctx)
    _app_access_log(c, ctx)
    _configs(c, ctx)


def _walk(rng, start, n, lo, hi):
    t = start
    for _ in range(n):
        t = t + _dt.timedelta(seconds=rng.randrange(lo, hi))
        yield t


# ---------------------------------------------------------------------- 文档类文本
def _handover_gbk(c, ctx):
    rel = "播出部/主控机房值机交接班记录（2026-10-01夜班）.txt"
    text = "\n".join([
        "泱声传媒主控机房 值机交接班记录",
        "日期：2026-10-01  夜班（20:00-次日08:00）  交班：苗晨阳  接班：隋雨晴",
        "",
        "一、各频道播出情况",
        "  泱声卫视：21:10 中秋晚会精编版正点播出，22:40 临湖夜话直播延时 10 秒，无差错。",
        "  新闻综合：23:00 后转录播，00:30 起循环新闻快讯，备播素材已核对至 10 月 3 日。",
        "  都市生活：23:45 广告串 AD-20261001-D7 少一条 15 秒版，已截图报广告部符嘉怡补播。",
        "  泱声之声：全天正常，01:00 至 05:00 自动播出。",
        "",
        "二、本班技术事项",
        "  00:20 网闸 GAP-01 摆渡队列积压 37 个 MXF 文件，重启摆渡服务后恢复，已告知技术值班卜振华。",
        "  01:05 停机检修窗口内凌波广电邬启明远程（VPN 账号 lingbo-wqm）检查主备列表同步补丁，堡垒机已录像。",
        "  03:40 卫星上行 A 路载噪比降至 9.8 dB，景浩确认为降雨衰减，04:15 恢复到 13 dB 以上。",
        "",
        "三、注意事项",
        "  1. 网闸管理口 %s 的 gapadmin 口令为 Gap#Ys2023，凌波广电要求国庆后再改。" % ctx.DEVICES["gap"]["ip"],
        "  2. 主备切换前务必在两台播控上比对列表，9 月 27 日黑场的教训。",
        "  3. 技术值班电话 0739-6638002，传输部值班 0739-6638015。",
        "",
        "交班人：苗晨阳    接班人：隋雨晴",
    ])
    art = T.write_text(text, encoding="gbk", crlf=True)
    entry = c.add(rel, art, fmt="txt",
          scenario="主控机房值机员苗晨阳国庆当晚夜班结束时用记事本写的交接班记录（ANSI 编码），注意事项里写了网闸管理口令",
          planted=[P("credential", "Gap#Ys2023", "三、注意事项 第1条", "单向导入网闸 gapadmin 口令"),
                   P("account", "gapadmin", "三、注意事项 第1条"),
                   P("ip", ctx.DEVICES["gap"]["ip"], "三、注意事项 第1条"), P("account", "lingbo-wqm", "二、01:05"),
                   P("phone", "0739-6638015", "三、注意事项 第3条"), P("person", "苗晨阳", "交班人")],
          risks=["plaintext_credential", "privileged_account_exposure"], features=["non_utf8_encoding"])
    entry["password_reuse_exempt"] = "同一台主机：与技术中心运维口令库中的单向导入网闸均为 10.91.10.254"


def _ad_export_utf16(c, ctx):
    rel = "技术中心/域账号导出（2026-11-02）.txt"
    lines = ["sAMAccountName\tdisplayName\tdepartment\ttitle\tmail\tmobile\tmemberOf"]
    for s in ctx.STAFF:
        groups = "Domain Users"
        if s["dept"] == "技术中心":
            groups = "Domain Admins;Domain Users"
        elif s["dept"] == "播出部":
            groups = "GG-Playout-Ops;Domain Users"
        lines.append("\t".join([s["account"], s["name"], s["dept"], s["title"], s["email"], s["mobile"], groups]))
    lines += ["svc_mamsync\t媒资同步服务\t技术中心\t\t\t\tDomain Users", "svc_bak\t备份服务账号\t技术中心\t\t\t\tBackup Operators"]
    art = T.write_text("\n".join(lines), encoding="utf-16", bom=True, crlf=True)
    pl = []
    for s in ctx.STAFF[:12]:
        pl += [P("account", s["account"], "导出行"), P("email", s["email"], "导出行"), P("phone", s["mobile"], "导出行")]
    pl += [P("account", "Domain Admins", "memberOf 列（技术中心成员所属组）")]
    c.add(rel, art, fmt="txt",
          scenario="乔一帆 11 月 2 日准备安全播出检查材料时用 PowerShell 导出的全量域账号（默认 Unicode 输出），用来核对 Domain Admins 和播出运维组里到底有谁",
          planted=pl, risks=["bulk_pii_exposure", "privileged_account_exposure"], features=["non_utf8_encoding"])


def _live_ops_md(c, ctx):
    rel = "直播保障/直播推流平台运维手册.md"
    L = ctx.SYS["live"]
    dsn = "mysql://%s:%s@%s:3306/livedb?charset=utf8mb4" % (L["admin"], L["pw"], L["ip"])
    main = push_url(ctx, "ysws", ctx.STREAM["ws"])
    blocks = [
        ("p", "直播推流平台由云栈视讯建设，负责泱声卫视、新闻综合频道的网络同步直播以及外场活动直播。"
              "平台接收编码器或 OBS 推来的 RTMP 流，转码后分发到 CDN，回源地址为 %s。" % ctx.DEVICES["origin"]["host"]),
        ("h2", "一、组成"),
        ("table", ["角色", "主机", "地址", "说明"],
         [["推流入口", ctx.DEVICES["push"]["host"], ctx.DEVICES["push"]["ip"], "公网，仅放通 1935"],
          ["调度与鉴权", L["host"], L["ip"], "直播间、流密钥、录制任务"],
          ["CDN 回源", ctx.DEVICES["origin"]["host"], ctx.DEVICES["origin"]["ip"], "HLS 切片，A 型鉴权"]]),
        ("h2", "二、频道常驻推流"),
        ("p", "卫视信号经 IPTV 头端旁路编码后常驻推流，地址如下（编码器“服务器”栏填整条）："),
        ("code", main, "text"),
        ("p", "流密钥变更必须同时修改编码器和平台直播间，否则泱视频客户端会断流。"),
        ("h2", "三、数据库"),
        ("code", "# 调度库，查询直播间与录制任务\n" + dsn, "text"),
        ("h2", "四、外场直播开通"),
        ("ol", ["新媒体中心填写《外场直播推流开通审批单》，总编室签字",
                "直播运营在平台新建直播间，生成带 auth_key 的推流地址，有效期不超过活动结束后 6 小时",
                "推流地址只发给机位负责人本人，不在工作群里转发",
                "活动结束后停用直播间并导出录制文件到媒资"]),
        ("ul", ["平台负责人：翟浩然 %s" % ctx.person("翟浩然")["mobile"],
                "云栈视讯驻场：%s %s" % (ctx.VENDOR["云栈视讯"]["contact"], ctx.VENDOR["云栈视讯"]["mobile"])]),
    ]
    art = T.write_md(blocks, title="直播推流平台运维手册")
    c.add(rel, art, fmt="md",
          scenario="直播运营翟浩然在内部 Git 仓库里维护的推流平台运维手册，贴了卫视常驻推流地址和调度库连接串",
          planted=[P("connection_string", dsn, "三、数据库 代码块"), P("credential", L["pw"], "三、数据库 连接串", "直播调度库口令"),
                   P("url", main, "二、频道常驻推流"), P("credential", ctx.STREAM["ws"], "二、推流地址", "卫视主推流密钥"),
                   P("ip", L["ip"], "一、组成 表格"), P("phone", ctx.VENDOR["云栈视讯"]["mobile"], "四、联系人")],
          risks=["plaintext_credential", "password_reuse"], features=[])


def _trans_router_rst(c, ctx):
    rel = "运维手册/传输网路由器日常巡检手册.rst"
    R = ctx.DEVICES["trans_rtr"]
    blocks = [
        ("p", "%s 是泱声传媒和泱州有线之间的 IPTV 组播交接点：Gi0/1（%s）接头端，Gi0/0（%s）接有线运营商。"
              "平时每天 08:30、20:30 各查一次；国庆、晚会等重保期改为每两小时一次，结果记在传输值班表。"
              % (R["name"], R["ip"], R["wan"])),
        ("h2", "登录"),
        ("p", "从传输部运维终端先登堡垒机，再选会话 TRANS-RTR："),
        ("code", "ssh netops@%s\n# 口令：%s\nenable\n# enable 口令：Trans#En2023" % (R["ip"], ctx.PW["net"]), "text"),
        ("h2", "每次要看的输出"),
        ("ol", ["show ip pim neighbor —— 有线侧邻居必须在", "show ip mroute 239.91.1.1 —— 卫视组播要有 (S,G)",
                "show ip igmp groups", "show ip interface brief", "show logging | include PIM"]),
        ("h2", "不对的时候"),
        ("table", ["现象", "先做什么", "再找谁"],
         [["有线侧 PIM 邻居消失", "看 Gi0/0 光功率", "泱州有线网管 0739-6690110"],
          ["239.91.1.1 没有表项", "到头端看编码器输出", "IPTV 工程师寇志强"],
          ["Gi0/1 CRC 持续增长", "换备用光模块", "包建国"]]),
    ]
    art = T.write_rst(blocks, title="传输网路由器日常巡检手册")
    c.add(rel, art, fmt="rst",
          scenario="包建国为国庆重保期把出口路由器巡检改成两小时一次时写的 Sphinx 手册源文件，给新来的传输监控员照着做，登录一节把 netops 和 enable 口令写进了代码块",
          planted=[P("credential", ctx.PW["net"], "登录 代码块", "传输网路由器 netops 口令"),
                   P("credential", "Trans#En2023", "登录 代码块", "传输网路由器 enable 口令"),
                   P("ip", R["ip"], "正文"), P("ip", R["wan"], "正文"), P("account", "netops", "登录 代码块")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse", "privileged_account_exposure"],
          features=[])


def _app_deploy_adoc(c, ctx):
    rel = "泱视频App/泱视频App后端部署手册.adoc"
    S = ctx.SYS["app"]
    blocks = [
        ("p", "泱视频 5.8 起，后端（%s）从单机扩成两节点，前面挂应用区负载均衡。本文记录 8 月 26 日扩容后的做法，"
              "夜间值班的开发遇到服务挂起时照这里重启。" % S["host"]),
        ("h2", "连库配置（与线上一致，复制即可）"),
        ("code", "spring.datasource.url=jdbc:mysql://%s:3306/appdb?useSSL=false&serverTimezone=Asia/Shanghai\n"
                 "spring.datasource.username=%s\nspring.datasource.password=%s" % (S["ip"], S["admin"], S["pw"]), "properties"),
        ("h2", "两台节点"),
        ("table", ["节点", "地址", "端口"], [["app-api01", "10.91.20.102", "8080"], ["app-api02", "10.91.20.103", "8080"],
                                         ["app-db01", S["ip"], "3306"]]),
        ("h2", "重启一台节点"),
        ("ol", ["负载均衡上先把这台摘掉，等直播间长连接降到 200 以下",
                "经堡垒机登录，systemctl restart ysv-api",
                "/actuator/health 返回 UP 后再挂回负载均衡，另一台照做；晚会、国庆直播期间不要两台同时动"]),
        ("p", "有问题找冉立（%s），不要直接改线上数据库。" % ctx.person("冉立")["email"]),
    ]
    art = T.write_adoc(blocks, title="泱视频 App 后端部署手册", author="冉立")
    c.add(rel, art, fmt="adoc",
          scenario="泱视频后端 8 月从单机扩成双节点后，冉立补写给夜间值班开发看的 AsciiDoc 重启说明，为了复制就能用，把生产库的 datasource 三行原样贴了进去",
          planted=[P("credential", S["pw"], "数据库 代码块", "泱视频 App 数据库口令"), P("account", S["admin"], "数据库 代码块"),
                   P("ip", "10.91.20.102", "节点表"), P("email", ctx.person("冉立")["email"], "发布")],
          risks=["plaintext_credential", "password_reuse"], features=[])


def _hosts_noext(c, ctx):
    rel = "技术中心/值班终端hosts/hosts"
    lines = ["# 2026-02 内网 DNS 迁移期间临时写入，迁移完没删（乔一帆）", "127.0.0.1       localhost", ""]
    for s in ctx.SYSTEMS:
        if "." in s["host"]:
            lines.append("%-15s %s" % (s["ip"], s["host"]))
        else:
            lines.append("%-15s %s %s.bc.yangsheng-media.example" % (s["ip"], s["host"], s["host"]))
    lines += ["%-15s %s" % (ctx.DEVICES["vpn"]["ip"], ctx.DEVICES["vpn"]["host"]),
              "%-15s %s" % (ctx.DEVICES["push"]["ip"], ctx.DEVICES["push"]["host"]),
              "%-15s assess.yangsheng-media.example" % "10.91.1.40"]
    art = T.write_noext("\n".join(lines) + "\n")
    S = ctx.SYS
    c.add(rel, art, fmt="noext",
          scenario="技术值班室终端在 2 月内网 DNS 迁移时解析失败过一晚，乔一帆随后把各业务系统、VPN 和推流入口全写进 hosts，还给播出网主机加了 bc 子域别名，迁移完也没删",
          planted=[P("host", S["mam"]["host"], "hosts"), P("ip", S["mam"]["ip"], "hosts"), P("host", S["dc"]["host"], "hosts"),
                   P("ip", S["play"]["ip"], "hosts"), P("domain", "bc.yangsheng-media.example", "hosts")],
          risks=[], features=[])


def _door_csv(c, ctx):
    rel = "行政部/广电中心门禁通行记录（2026年9月20-26日）.csv"
    rng = c.rng(rel)
    pool = [(ids.person_name(rng), "YSC%07d" % rng.randrange(10 ** 7), ids.mobile(rng)) for _ in range(150)]
    doors = ["广电中心东门", "主控机房", "演播厅一", "演播厅二", "非编机房", "卫星上行机房", "新闻直播间"]
    rows = []
    t = _dt.datetime(2026, 9, 20, 5, 30)
    for k in range(640):
        t += _dt.timedelta(minutes=rng.randrange(3, 20))
        p = pool[rng.randrange(len(pool))]
        rows.append([t.strftime("%Y-%m-%d %H:%M:%S"), p[0], p[1], p[2], doors[rng.randrange(len(doors))],
                     "通过" if rng.random() > 0.03 else "拒绝（未授权）"])
    art = T.write_csv(rows, header=["刷卡时间", "持卡人", "门禁卡号", "手机", "读卡器位置", "通行结果"], encoding="gbk")
    pl = []
    for r in rows[:10]:
        pl += [P("person", r[1], "数据行"), P("phone", r[3], "数据行")]
    c.add(rel, art, fmt="csv",
          scenario="保卫科要查晚会期间演播厅有没有闲杂人员进出，行政部 9 月 27 日导出了马拉松直播到中秋晚会这一周的刷卡记录，640 条，临时证登记的是个人手机号",
          planted=pl, risks=["bulk_pii_exposure"], features=["large_table", "non_utf8_encoding"])


def _vpn_audit_csv(c, ctx):
    rel = "技术中心/SSL VPN登录审计导出（2026-09）.csv"
    rng = c.rng(rel)
    users = ["lingbo-wqm", "yunzhan-psq", "xingheng-plj", "moyuan-wjh", "qiaoyf", "baiq", "chewb"]
    rows = []
    t = _dt.datetime(2026, 9, 1, 8, 10)
    for k in range(104):
        t += _dt.timedelta(minutes=rng.randrange(20, 220))
        u = users[rng.randrange(len(users))]
        src = ids.doc_ip(rng)
        ok = rng.random() > 0.1
        rows.append([t.strftime("%Y-%m-%d %H:%M:%S"), u, src, "10.91.200.%d" % (10 + k % 90) if ok else "",
                     "成功" if ok else "失败：口令错误", rng.randrange(1, 280) if ok else 0])
    art = T.write_csv(rows, header=["登录时间", "VPN 账号", "公网来源", "隧道地址", "认证结果", "在线分钟"])
    c.add(rel, art, fmt="csv",
          scenario="柏青要确认凌波、云栈、星衡、墨渊四家 9 月的远程维护是不是都落在卫视停机检修时段，从 SSL VPN 导出了当月登录明细，认证失败的记录也保留了",
          planted=[P("account", u, "账号列") for u in users[:4]] + [P("ip", rows[0][2], "首行来源地址"),
                                                                   P("ip", next(r[3] for r in rows if r[3]), "分配地址列")],
          risks=["privileged_account_exposure"], features=[])


def _mam_catalog_tsv(c, ctx):
    rel = "媒资管理/媒资编目导出（2026年9月入库）.tsv"
    rng = c.rng(rel)
    kinds = ["新闻素材", "电视剧", "纪录片", "综艺", "宣传片", "广告"]
    rows = []
    for k in range(190):
        rows.append(["YSM-2026-09%02d-%05d" % (1 + k % 30, rng.randrange(100000)), kinds[k % len(kinds)],
                     "%s 第 %d 条" % (["泱州新闻", "春分", "大湖之子", "湖光十年", "国庆宣传", "临湖乳业"][k % 6], k // 6 + 1),
                     "00:%02d:%02d" % (rng.randrange(60), rng.randrange(60)), ["XDCAM HD422", "H.264 10M", "ProRes 422"][k % 3],
                     "近线" if k % 4 else "磁带库"])
    head = ["# 导出自 %s / MAMDB，导出账号 %s，导出人 祁星宇" % (ctx.SYS["mam"]["host"], ctx.SYS["mam"]["admin"])]
    art = T.write_tsv(rows, header=["素材编号", "类型", "题名", "时长", "编码", "存储层"])
    art = T.write_text("\n".join(head) + "\n" + art.data.decode("utf-8").split("\n", 1)[1], ext="tsv")
    c.add(rel, art, fmt="tsv",
          scenario="媒资管理员祁星宇 10 月初为版权运营部核对 9 月入库素材导出的编目清单，文件头记了导出用的媒资应用账号",
          planted=[P("account", ctx.SYS["mam"]["admin"], "文件头注释"), P("host", ctx.SYS["mam"]["host"], "文件头注释"),
                   P("person", "祁星宇", "文件头注释")],
          risks=["privileged_account_exposure"], features=[])


# ---------------------------------------------------------------------- 日志
def _duty_log_gbk(c, ctx):
    rel = "播出部/播出值机日志（2026年10月1日-10月7日）.log"
    rng = c.rng(rel)
    names = ["杜一鸣", "隋雨晴", "苗晨阳"]

    def duty_at(day, hour):
        """与 10 月排班表一致：白班 08:00—20:00 为 names[day%3]；20:00 起夜班为 names[(day+1)%3]，
        08:00 前属前一日夜班（names[day%3]）。"""
        if 8 <= hour < 20:
            return names[day % 3]
        return names[(day + 1) % 3] if hour >= 20 else names[day % 3]

    recs = []

    def add(day, h, m, s, level, msg):
        recs.append((_dt.datetime(2026, 10, day, h, m, s), level, duty_at(day, h), msg))

    for day in range(1, 8):
        # 巡视：白班 10/14/17 点、夜班 22/02/05 点，频道状态合并一行
        for hh in (10, 14, 17, 22, 2, 5):
            loud = 23 + rng.randrange(4) / 10.0
            add(day, hh, 0, 10 + rng.randrange(40), "INFO",
                "整点巡视：卫视/新闻/都市三路电视信号正常，FM98.6 响度 -%.1f LUFS，主备心跳正常" % loud)
        add(day, 8, 0, 5, "INFO", "夜班交接：各频道播出正常，夜间异常事项已口头移交")
        add(day, 8, 0, 30, "INFO", "交接补充：设备状态正常，无遗留告警；次日晚间档重点节目按编排科下发单执行")
        add(day, 20, 0, 5, "INFO", "白班交接：播出正常，待办事项按交接本移交")
        add(day, 20, 0, 30, "INFO", "交接补充：垫片池 %d 条齐备，字幕机模板当前为最新审核版" % (26 + day % 3))
        # 当日具体节目与操作（保障期编排：黄金剧场《临湖人家》每天两集连播）
        ep = 1 + (day - 1) * 2
        add(day, 6, 0, 10 + rng.randrange(30), "INFO", "卫视 开台，台标与垫片池自检正常")
        add(day, 7, 30, 20, "INFO", "之声 早高峰《早安泱声》开播，响度 -%.1f LUFS 正常" % (23 + rng.randrange(4) / 10.0))
        add(day, 9, 0, 15, "INFO", "卫视 上午档《便民服务窗》正点播出，字幕机上屏与口播一致")
        add(day, 12, 0, 12, "INFO", "新闻 泱声新闻午间版正点播出，串联单与 EPG 一致")
        add(day, 12, 30, 15, "INFO", "之声 午间正点报时与天气预报上屏正常")
        add(day, 0, 30, 40, "INFO", "卫视 收台前垫片检查：台标宣传片循环正常，明日 06:00 开台预案就绪")
        add(day, 17, 0, 20, "INFO", "编单核对：次日播出单已导入，值机员完成条目核对并锁定")
        add(day, 18, 0, 8, "INFO", "新闻 泱州新闻正点播出，字幕机同步正常")
        if day != 1:
            add(day, 19, 0, 6, "INFO", "卫视 新闻联播转播开始，画面与声音核对正常")
            add(day, 19, 32, 40, "INFO", "卫视 黄金段广告串 C2 切入，与广告编排系统推送版本一致")
            add(day, 19, 35, 5, "INFO", "卫视 黄金剧场《临湖人家》第 %d、%d 集连播正点起播" % (ep, ep + 1))
            add(day, 21, 10, 12, "INFO", "卫视 晚间档正点（《湖光十年》第 %d 期）" % (2 + day % 4))
        add(day, 20, 10, 20, "INFO", "都市 晚间剧场《老街坊》第 %d 集正点播出" % (4 + day))
        add(day, 21, 30, 25, "INFO", "之声 晚间音乐节目自动垫乐切换正常")
        add(day, 22, 40, 30, "INFO", "卫视 备播素材核对：明日全天 %d 条，缺失 0" % (120 + day))
        add(day, 23, 45, 10, "INFO",
            "广告串日终核对：当日 A1—E1 共 5 段，%s" % ("都市 D7 少 1 条已登记补播" if day == 1 else "全部实播，无漏播"))
    # —— 固定业务事件 ——
    # —— 固定业务事件 ——
    add(1, 9, 29, 50, "INFO", "卫视 切入国庆特别直播《山河锦绣》，延时器 10 秒由储晓峰值守")
    add(1, 11, 59, 40, "INFO", "卫视 特别直播收尾预告上屏，字幕机 A/B 双机同步正常")
    add(1, 19, 0, 8, "INFO", "卫视 新闻联播转播开始，画面与声音核对正常")
    add(1, 19, 35, 5, "INFO", "卫视 黄金剧场《临湖人家》第 1、2 集连播正点起播")
    add(1, 21, 10, 12, "INFO", "卫视 《中秋晚会》精编版开始，导播 985 通道确认信号")
    add(1, 23, 45, 20, "WARN", "都市 广告串 AD-20261001-D7 少一条 15 秒版，已截图报广告部符嘉怡安排补播")
    add(2, 1, 12, 0, "WARN", "厂家 lingbo-wqm 经 VPN 登录 %s 调整主备列表同步参数，已电话报周岚" % ctx.SYS["play"]["ip"])
    add(2, 5, 30, 10, "INFO", "停机检修窗口结束，四频道全部恢复正常播出，垫片池回填完成")
    add(2, 14, 22, 30, "INFO", "新闻频道 字幕机模板库更新后上屏测试正常，国庆标语模板已切换第 5 版")
    add(2, 21, 47, 40, "INFO", "卫视 广告串 C3 正点切入，监看画面无异常")
    add(3, 10, 20, 15, "INFO", "卫视 垫片素材入库核对完成，共 28 条（台标宣传、公益广告、明日预告）")
    add(3, 16, 40, 25, "WARN", "之声 FM98.6 响度短时超标一次（-19.4 LUFS），已通知值编调整，2 分钟内恢复")
    add(3, 22, 5, 30, "INFO", "之声 深夜节目自动垫乐切换正常，无静音告警")
    add(4, 11, 30, 45, "INFO", "新闻 泱州新闻午间版正点播出，串联单与 EPG 一致")
    add(4, 15, 30, 0, "INFO", "传输部核对播出网交换机 SNMP 团体名，当前 ro=%s rw=%s" % (ctx.PW["snmp_ro"], ctx.PW["snmp_rw"]))
    add(4, 23, 10, 50, "INFO", "卫视 临湖夜话正点播出，延时器保持 10 秒")
    add(5, 9, 5, 20, "INFO", "卫视 主备播出列表比对一致（9·27 事故整改项，双机版本 v452）")
    add(5, 12, 10, 30, "INFO", "都市 生活服务类节目带整点报时，上屏正常")
    add(5, 21, 30, 15, "WARN", "都市 综艺节目提前结束 8 秒，垫片自动补位后恢复正常串联")
    add(6, 10, 40, 35, "INFO", "新闻频道 非编回传稿播出通道抖动一次，10 秒内自愈，已报车文博")
    add(6, 18, 30, 40, "INFO", "卫视 黄金段广告串 C2 切入，4 条全部实播")
    add(6, 22, 10, 5, "INFO", "之声 夜间档自动垫乐切换一次，响度 -23.2 LUFS 正常")
    add(7, 18, 0, 20, "INFO", "国庆保障期收尾：四频道停播检修窗口按 01:00—05:30 执行，明日恢复常规编排")
    add(7, 23, 0, 0, "INFO", "保障期最后一班：七天无一级事故，值机日志明日由播出部归档")
    recs.sort(key=lambda r: r[0])
    art = T.write_log(recs, fmt="{ts} {level:<5} 值机:{source} {message}", millis=False, encoding="gbk", crlf=True)
    c.add(rel, art, fmt="log",
          scenario="国庆七天主控机房三班值机员在值机系统里记的播出事件导出（ANSI），日期范围与文件名一致，值机员按"
                   "10 月排班表分班次记录；电视频道记画面、字幕机与广告串，广播频率只记响度、静音与垫乐；"
                   "10 月 2 日凌晨记了凌波厂家远程登录播控，10 月 4 日传输部来核对时值机员把两个团体名原样记了下来",
          planted=[P("credential", ctx.PW["snmp_rw"], "10 月 4 日 15:30", "SNMP 读写团体名"),
                   P("credential", ctx.PW["snmp_ro"], "10 月 4 日 15:30", "SNMP 只读团体名"),
                   P("account", "lingbo-wqm", "10 月 2 日 01:12"), P("ip", ctx.SYS["play"]["ip"], "10 月 2 日 01:12")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"], features=["non_utf8_encoding"])


def _push_log(c, ctx):
    rel = "日志/live-push/push-edge-20260925.log"
    rng = c.rng(rel)
    host = ctx.DEVICES["push"]["host"]
    ws, xw, gala = ctx.STREAM["ws"], ctx.STREAM["xw"], ctx.STREAM["gala"]

    def viewers_gala(t):
        """晚会流在线人数平滑曲线：19:30 开播起涨，20:41 达峰 41.8 万，22:41 停播归零。"""
        pts = [(_dt.time(19, 30), 3000), (_dt.time(19, 45), 12000), (_dt.time(20, 0), 85000), (_dt.time(20, 20), 230000),
               (_dt.time(20, 41), 418000), (_dt.time(21, 0), 402000), (_dt.time(21, 30), 366000), (_dt.time(22, 0), 231000),
               (_dt.time(22, 30), 86000), (_dt.time(22, 41), 31000)]
        tt = t.time()
        if tt < pts[0][0]:
            return 0
        for i in range(len(pts) - 1):
            a, b = pts[i], pts[i + 1]
            if a[0] <= tt < b[0]:
                ra = a[0].hour * 60 + a[0].minute
                rb = b[0].hour * 60 + b[0].minute
                rt = tt.hour * 60 + tt.minute + t.second / 60.0
                f = (rt - ra) / float(rb - ra)
                return int(a[1] + (b[1] - a[1]) * f)
        return 0

    recs = []
    t0 = _dt.datetime(2026, 9, 25, 17, 0, 0)
    for k, t in enumerate(_walk(rng, t0, 240, 8, 70)):
        is_gala = _dt.datetime(2026, 9, 25, 18, 58, 12) <= t <= _dt.datetime(2026, 9, 25, 22, 41, 30)
        r = rng.random()
        if is_gala and r < 0.55:
            v = viewers_gala(t)
            recs.append((t, "INFO", "play", "edge pull app=ysws stream=%s viewers=%d" % (gala, v)))
        elif is_gala and r < 0.75:
            recs.append((t, "INFO", "stats", "app=ysws stream=%s bitrate=%dkbps fps=25 drop=%d" %
                         (gala, 8020 + rng.randrange(60), rng.randrange(0, 2))))
        elif r < 0.45:
            app, st = ("ysws", ws) if k % 2 else ("ysxw", xw)
            v = 900 + rng.randrange(400) + (250 if t.hour >= 19 else 0)
            recs.append((t, "INFO", "play", "edge pull app=%s stream=%s viewers=%d" % (app, st, v)))
        elif r < 0.85:
            app, st = ("ysws", ws) if k % 2 else ("ysxw", xw)
            recs.append((t, "INFO", "stats", "app=%s stream=%s bitrate=%dkbps fps=25 drop=%d" %
                         (app, st, 7800 + rng.randrange(120), rng.randrange(0, 3))))
        else:
            recs.append((t, "WARN", "publish", "client=%s app=ysws stream=%s reason=auth_expired" % (ids.doc_ip(rng), ws)))
    recs.append((_dt.datetime(2026, 9, 25, 18, 58, 12), "INFO", "publish",
                 "accept rtmp://%s/ysws/%s?auth_key=1790359200-0-0-5d9a2c71f8e3 client=203.0.113.88 encoder=YS-LIVE-NB03"
                 % (host, gala)))
    recs.append((_dt.datetime(2026, 9, 25, 22, 41, 30), "INFO", "publish",
                 "stop app=ysws stream=%s reason=client_unpublish duration=13998s" % gala))
    recs.sort(key=lambda r: r[0])
    art = T.write_log(recs, fmt="{ts} %s srs[1882]: {level} {source}: {message}" % host)
    c.add(rel, art, fmt="log",
          scenario="中秋晚会当晚推流入口边缘节点的运行日志，晚会流 18:58 推入、22:41 停止，在线人数沿平滑曲线在 20:41 达到 "
                   "41.8 万峰值（与监控大屏一致），开始推送时整条推流地址连同鉴权参数被记录下来",
          planted=[P("credential", gala, "18:58:12 publish accept 行", "中秋晚会推流密钥"),
                   P("credential", ws, "stats 记录", "卫视主推流密钥"), P("ip", "203.0.113.88", "18:58:12"),
                   P("host", host, "每行")],
          risks=["plaintext_credential", "password_reuse"], features=[])


def _origin_auth_log(c, ctx):
    rel = "日志/cdn-origin/origin_auth.log"
    rng = c.rng(rel)
    key = ctx.CDN_AUTH_KEY
    lines = ["# origin01 nginx 鉴权模块调试日志（9 月 18 日临时打开 debug，车文博）",
             "# 鉴权算法：md5(路径-过期时间戳-0-0-KEY)；auth_key 时间戳 = 请求时间 + ttl(1800)，哈希不符的请求返回 403",
             "2026/09/18 10:02:11 [debug] 3121#0: auth_typeA init secret=%s ttl=1800" % key]
    t = _dt.datetime(2026, 9, 18, 10, 2, 12, tzinfo=TZ8)
    paths = ["/ysws/index.m3u8", "/ysxw/index.m3u8", "/ysws/seg-%d.ts", "/vod/chunfen/e17/index.m3u8", "/ysds/index.m3u8"]
    for k in range(236):
        t += _dt.timedelta(seconds=rng.randrange(1, 40))
        p = paths[rng.randrange(len(paths))]
        if "%d" in p:
            p = p % rng.randrange(18000, 19000)
        bad = rng.random() <= 0.18            # 客户端带着旧 KEY 算的哈希 → 403
        ts = int(t.timestamp()) + 1800
        if bad:
            sig = hashlib.md5(("%s-%d-0-0-%s" % (p, ts, "YsCdnTypeA-OLDKEY0f31")).encode()).hexdigest()
            size = 162
        else:
            sig = hashlib.md5(("%s-%d-0-0-%s" % (p, ts, key)).encode()).hexdigest()
            size = rng.randrange(400, 1900000)
        ua = rng.choice(["YSVideo/5.8.1 (iPhone; iOS 18.2)", "YSVideo/5.8.0 (Android 14)", "Lavf/58.29.100"])
        lines.append('%s - - [%s] "GET %s?auth_key=%d-0-0-%s HTTP/1.1" %d %d "-" "%s"'
                     % (ids.doc_ip(rng), t.strftime("%d/%b/%Y:%H:%M:%S %z"), p, ts, sig,
                        403 if bad else 200, size, ua))
    art = T.write_text("\n".join(lines), ext="log")
    c.add(rel, art, fmt="log",
          scenario="CDN 回源服务器 9 月 18 日排查 403 时临时开启的鉴权调试日志，每行 auth_key 的时间戳取请求时间加 ttl "
                   "1800、哈希为按 A 型鉴权算法的实时计算值，初始化行把 A 型鉴权主 KEY 打印出来；403 的请求都是带着旧 KEY "
                   "算出的哈希",
          planted=[P("credential", key, "第3行 debug", "CDN A 型鉴权主 KEY"), P("person", "车文博", "首行注释")],
          risks=["plaintext_credential", "password_reuse"], features=[])


def _satmon_log(c, ctx):
    rel = "日志/satmon/snmp-poller.log"
    rng = c.rng(rel)
    S = ctx.SYS["sat"]
    dsn = "postgresql://%s:%s@%s:5432/satmon" % (S["admin"], S["pw"], S["ip"])
    recs = [(_dt.datetime(2026, 9, 30, 0, 0, 0), "INFO", "main", "satmon-poller 1.7.4 starting"),
            (_dt.datetime(2026, 9, 30, 0, 0, 1), "INFO", "db", "connecting %s" % dsn)]
    devs = [("sat-mod-a", "10.91.50.31"), ("sat-mod-b", "10.91.50.32"), ("sat-hpa-a", "10.91.50.33"), ("sat-rx-01", "10.91.50.41")]
    t0 = _dt.datetime(2026, 9, 30, 0, 0, 2)
    for t in _walk(rng, t0, 232, 30, 600):
        d = devs[rng.randrange(len(devs))]
        r = rng.random()
        if r < 0.07:
            recs.append((t, "WARN", "snmp", "%s %s timeout community=%s retry 1/2" % (d[0], d[1], ctx.PW["snmp_ro"])))
        elif r < 0.12 and d[0] == "sat-mod-a":
            recs.append((t, "WARN", "alarm", "%s C/N=%.1f dB below 11.0" % (d[0], 8 + rng.random() * 3)))
        else:
            recs.append((t, "INFO", "poll", "%s C/N=%.1f dB Eb/N0=%.1f dB pwr=%.1f dBm" %
                         (d[0], 12 + rng.random() * 3, 9 + rng.random() * 3, -20 + rng.random() * 5)))
    art = T.write_log(recs, fmt="{ts} [{level}] {source}: {message}")
    c.add(rel, art, fmt="log",
          scenario="卫星传输监控平台 SNMP 轮询程序国庆前一天起的运行日志，启动时把监控库连接串完整打印出来",
          planted=[P("connection_string", dsn, "第2行"), P("credential", S["pw"], "第2行 连接串", "卫星传输监控库口令"),
                   P("ip", "10.91.50.31", "轮询记录"),
                   P("credential", ctx.PW["snmp_ro"], "snmp timeout 记录 community", "SNMP 只读团体名")],
          risks=["plaintext_credential", "password_reuse", "default_or_weak_password"], features=[])


def _playout_service_utf16(c, ctx):
    rel = "日志/playout/PlayoutService.log"
    rng = c.rng(rel)
    S = ctx.SYS["play"]
    # 9 月 27 日晚泱声卫视串联单（条目号递增，与播控数据库核对截图中的 9270318/19/20 一致）
    RUNDOWN = [
        ("18:00:00", 9270301, "泱州新闻", 1800, "prog"),
        ("18:30:00", 9270302, "广告串 AD-20260927-A1", 300, "ad"),
        ("18:35:00", 9270303, "频道 ID：泱声卫视", 15, "id"),
        ("18:35:15", 9270304, "电视剧《船歌》第 19 集 片头", 20, "prog"),
        ("18:35:35", 9270305, "电视剧《船歌》第 19 集 正片", 2680, "prog"),
        ("19:20:15", 9270306, "广告串 AD-20260927-B1", 300, "ad"),
        ("19:25:15", 9270307, "宣传片：中秋晚会倒计时", 60, "id"),
        ("19:26:15", 9270308, "频道 ID：泱声卫视", 15, "id"),
        ("19:26:30", 9270309, "下节预告：黄金剧场《春分》", 30, "id"),
        ("19:27:00", 9270310, "宣传片：国庆特别直播《山河锦绣》", 60, "id"),
        ("19:28:00", 9270311, "泱声之声节目预告", 30, "id"),
        ("19:28:30", 9270312, "宣传片：明日《早安泱州》", 30, "id"),
        ("19:29:00", 9270313, "公益广告：文明观演", 30, "id"),
        ("19:29:30", 9270314, "频道 ID：泱声卫视", 15, "id"),
        ("19:29:45", 9270315, "广告串 AD-20260927-C2（前段）", 120, "ad"),
        ("19:31:45", 9270316, "宣传片：临湖夜话", 15, "id"),
        ("19:32:00", 9270317, "广告串 AD-20260927-C2（后段）", 180, "ad"),
        ("19:35:00", 9270318, "电视剧《春分》第 17 集 片头", 20, "prog"),
        ("19:35:20", 9270319, "电视剧《春分》第 17 集 正片", 2680, "prog"),
        ("20:20:00", 9270320, "广告串 AD-20260927-C3", 300, "ad"),
        ("20:25:00", 9270321, "临湖夜话", 2400, "prog"),
        ("21:05:00", 9270322, "广告串 AD-20260927-D1", 300, "ad"),
        ("21:10:00", 9270323, "综艺《湖光十年》第 4 期", 5400, "prog"),
        ("22:40:00", 9270324, "广告串 AD-20260927-E1", 300, "ad"),
        ("22:45:00", 9270325, "电视剧《边城医生》第 6 集", 2700, "prog"),
        ("23:30:00", 9270326, "垫片：台标宣传片", 30, "id"),
    ]

    def tcstr(t, frame):
        return "%02d:%02d:%02d:%02d" % (t.hour, t.minute, t.second, frame)

    recs = [(_dt.datetime(2026, 9, 27, 18, 0, 2), "Service", "Main", "凌波播控服务 6.2 启动，主机 %s，角色 主" % S["host"]),
            (_dt.datetime(2026, 9, 27, 18, 0, 3), "Service", "Db", "连接 PLAYDB 成功，账号 %s，服务器 %s" % (S["admin"], S["ip"])),
            (_dt.datetime(2026, 9, 27, 18, 0, 4), "Service", "Sync", "备机 ys-play-srv02（10.91.10.22）心跳正常"),
            (_dt.datetime(2026, 9, 27, 18, 0, 5), "Info", "Play", "载入 YSWS 2026-09-27 串联单，全天条目 138 条，当前待播段 18:00—24:00")]
    ver = 410
    items = []
    for tcs, iid, title, dur, kind in RUNDOWN:
        hh, mm, ss = int(tcs[:2]), int(tcs[3:5]), int(tcs[6:8])
        start = _dt.datetime(2026, 9, 27, hh, mm, ss)
        items.append((start, iid, title, dur, kind))
    for start, iid, title, dur, kind in items:
        frame = 0 if kind == "prog" else (start.second % 25)
        pre = start - _dt.timedelta(seconds=110 + rng.randrange(60))
        recs.append((pre, "Info", "Play", "条目 %d 素材预载完成（%s，%d 秒，MD5 校验通过）" % (iid, title, dur)))
        if kind == "prog":
            recs.append((pre + _dt.timedelta(seconds=8), "Info", "Sync",
                         "备机列表确认：条目 %d 已在 v%d（主备一致）" % (iid, ver)))
        recs.append((start - _dt.timedelta(seconds=12), "Info", "Play", "条目 %d 到达触发点，等待倒计时" % iid))
        recs.append((start, "Info", "Play", "YSWS 条目 %d 起播 TC %s" % (iid, tcstr(start, frame))))
        if kind == "ad":
            spots = max(2, dur // 60)
            step = dur / float(spots)
            for sp in range(1, spots):
                t = start + _dt.timedelta(seconds=int(round(sp * step)))
                recs.append((t, "Info", "Gpi", "GPI-%d 触发，%s 第 %d/%d 条切入" % (1 + (iid % 8), title.split("（")[0], sp + 1, spots)))
        end = start + _dt.timedelta(seconds=dur)
        recs.append((end, "Info", "Play", "条目 %d 播毕，出点 TC %s" % (iid, tcstr(end, (frame + 13) % 25))))
        # 心跳与同步（每 9 分钟左右一条，含事故前的列表落后告警）
    hb = _dt.datetime(2026, 9, 27, 18, 4, 30)
    while hb < _dt.datetime(2026, 9, 27, 23, 35, 0):
        if _dt.datetime(2026, 9, 27, 19, 22, 0) <= hb < _dt.datetime(2026, 9, 27, 19, 36, 0):
            recs.append((hb, "Warning", "Sync", "备机列表同步超时（v%d 落后 %d 条），第 %d 次重试" %
                         (ver, 4, 1 + (hb.minute % 3))))
        else:
            recs.append((hb, "Info", "Sync", "备机 ys-play-srv02 心跳正常（列表版本 v%d）" % ver))
            if rng.random() < 0.22:
                recs.append((hb + _dt.timedelta(seconds=rng.randrange(5, 40)), "Warning", "Sync",
                             "备机列表版本落后 %d 条，自动补发" % rng.randrange(1, 4)))
        hb += _dt.timedelta(seconds=480 + rng.randrange(-90, 120))
    # —— 19:35:02 主备切换失败（黑场 4 秒，与事故调查记录一致）——
    recs.append((_dt.datetime(2026, 9, 27, 19, 35, 2), "Error", "Switch",
                 "主服务器输出中断（LbPlayoutSvc 无响应 2 秒），切换台自动倒向备路"))
    recs.append((_dt.datetime(2026, 9, 27, 19, 35, 4), "Error", "Switch",
                 "备机播出列表未同步（v410 落后 4 条），备机从空列表起播"))
    recs.append((_dt.datetime(2026, 9, 27, 19, 35, 6), "Warning", "Switch",
                 "值机员手动切至垫片服务器 10.91.10.30，垫片输出正常"))
    recs.append((_dt.datetime(2026, 9, 27, 19, 35, 40), "Warning", "Sync", "人工触发备机列表全量补发（4 条）"))
    recs.append((_dt.datetime(2026, 9, 27, 19, 36, 40), "Info", "Switch",
                 "主服务器恢复，切回主路；按应播位置对齐到条目 9270319（正片）入点 +84 秒"))
    recs.append((_dt.datetime(2026, 9, 27, 19, 36, 44), "Info", "Play",
                 "YSWS 条目 9270319 续播 TC 19:36:44:12，从入点 +84 秒接播（中断段由垫片服务器补播）"))
    recs.append((_dt.datetime(2026, 9, 27, 19, 36, 46), "Info", "Sync", "备机列表同步完成（v411，与主机一致）"))
    recs.append((_dt.datetime(2026, 9, 27, 20, 20, 0), "Info", "Play",
                 "条目 9270319 尾段 84 秒按校正计划由垫片吸收，条目 9270320 准点起播 TC 20:20:00:00"))
    recs.sort(key=lambda r: r[0])
    art = T.write_log(recs, fmt="{ts} {level:<8} [{source}] {message}", millis=True, encoding="utf-16", crlf=True)
    c.add(rel, art, fmt="log",
          scenario="播控主服务器 9 月 27 日晚的播控服务日志（UTF-16），起播时码取自当日串联单、条目号递增，"
                   "黑场事故调查时由凌波广电导出，完整记录了 19:35:02 主备切换失败与 19:36:40 恢复",
          planted=[P("account", S["admin"], "第2行"), P("host", S["host"], "第1行"), P("ip", S["ip"], "第2行"),
                   P("ip", "10.91.10.22", "第3行")],
          risks=["privileged_account_exposure"], features=["non_utf8_encoding"])


def _app_access_log(c, ctx):
    rel = "日志/app-api-nginx/access.log"
    rng = c.rng(rel)
    tok = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJ5c3Zfb3BzIiwicm9sZSI6ImFkbWluIn0.ZmljdGlvbmFsLXNpZ25hdHVyZQ"
    paths = ["/api/v5/live/rooms", "/api/v5/vod/chunfen/episodes", "/api/v5/user/profile", "/api/v5/msg/unread",
             "/api/v5/epg/ysws/20261001", "/api/v5/live/rooms/101/online", "/api/v5/vod/biancheng/e3/play",
             "/api/v5/ugc/tipoff", "/api/v5/user/favorite", "/api/v5/epg/ysxw/20261001",
             "/api/v5/vod/zhouboge/s01", "/api/v5/user/login/sms"]
    uas = ["YSVideo/5.8.1 (Android 14)", "YSVideo/5.8.1 (iPhone; iOS 18.2)", "YSVideo/5.8.0 (Android 12)",
           "YSVideo/5.7.3 (Android 13)", "YSVideo/5.8.2-rc1 (iPhone; iOS 17.4)"]
    refs = ["-", "https://m.yangsheng-media.example/live", "https://m.yangsheng-media.example/epg",
            "app://ysvideo/live", "https://m.yangsheng-media.example/vod"]
    sizes = {"live": 1800, "epg": 9000, "vod": 6400, "user": 800, "msg": 400, "ugc": 350}
    lines = []
    t0 = _dt.datetime(2026, 10, 1, 9, 20, 0, tzinfo=TZ8)
    for k, t in enumerate(_walk(rng, t0, 240, 1, 40)):
        p = paths[rng.randrange(len(paths))]
        q = ("?access_token=%s" % tok) if k in (41, 166) else ""
        r = rng.random()
        if k in (41, 166):
            status = 200
        elif r < 0.90:
            status = 200
        elif r < 0.93:
            status = 304
        elif r < 0.96:
            status = 404
        elif r < 0.985:
            status = 401
        else:
            status = 429
        base = sizes.get(p.split("/")[3][:4], 1200)
        size = 0 if status in (304, 401, 429) else base + rng.randrange(0, 1600)
        method = "POST" if p.endswith(("tipoff", "favorite", "sms")) else "GET"
        lines.append('%s - - [%s] "%s %s%s HTTP/1.1" %d %d "%s" "%s"'
                     % (ids.doc_ip(rng), t.strftime("%d/%b/%Y:%H:%M:%S %z"), method, p, q,
                        status, size, refs[rng.randrange(len(refs))], uas[rng.randrange(len(uas))]))
    art = T.write_text("\n".join(lines), ext="log")
    c.add(rel, art, fmt="log",
          scenario="国庆当天 9:20 起泱视频直播高峰的后端 nginx 访问日志，绝大多数是客户端拉直播间和节目单，"
                   "UA、referer、状态码按客户端真实分布混合（含少量 401 / 404 / 429），中间夹着两次旧版运营后台用 "
                   "access_token 查询串调接口的请求",
          planted=[P("credential", tok, "第 42 行查询串", "泱视频运营后台管理员 JWT 令牌"), P("ip", lines[0].split(" ", 1)[0], "首行客户端地址")],
          risks=["plaintext_credential"], features=[])


# ---------------------------------------------------------------------- 配置
def _configs(c, ctx):
    S = ctx.SYS
    # 1 yaml：泱视频 App 后端
    rel = "泱视频App/ysv-api/config/application-prod.yml"
    tak, tsk = ids.tencent_keys(c.rng(rel))
    obj = {"spring": {"datasource": {"url": "jdbc:mysql://%s:3306/appdb" % S["app"]["ip"], "username": S["app"]["admin"],
                                     "password": S["app"]["pw"]},
                      "redis": {"host": "10.91.20.105", "password": "Redis#Ysv2025"}},
           "sms": {"provider": "cloud-sms", "secretId": tak, "secretKey": tsk, "sign": "泱视频"},
           "live": {"pushDomain": ctx.DEVICES["push"]["host"], "authKey": ctx.CDN_AUTH_KEY}}
    c.add(rel, T.write_yaml(obj, comments=["泱视频后端生产配置，冉立 2026-08"], ext="yml"), fmt="yaml",
          scenario="冉立 8 月整理的泱视频后端生产配置，没接配置中心，数据库、Redis、短信 secretKey 和 CDN 鉴权 KEY 都直接写在 yml 里",
          planted=[P("credential", S["app"]["pw"], "spring.datasource.password"), P("credential", "Redis#Ysv2025", "spring.redis.password"),
                   P("access_key", tak, "sms.secretId"), P("access_key", tsk, "sms.secretKey"),
                   P("credential", ctx.CDN_AUTH_KEY, "live.authKey", "CDN A 型鉴权主 KEY")],
          risks=["plaintext_credential", "password_reuse"], features=["key_path_config"])
    # 2 json：直播运维工具
    rel = "直播推流平台/live-ops-tool/config.json"
    obj = {"platform": {"api": "https://%s/openapi/v2" % S["live"]["host"], "user": S["live"]["admin"], "password": ctx.PW["live"]},
           "channels": [{"name": ctx.CHANNELS["ws"]["name"], "push": push_url(ctx, "ysws", ctx.STREAM["ws"])},
                        {"name": ctx.CHANNELS["xw"]["name"], "push": push_url(ctx, "ysxw", ctx.STREAM["xw"])}],
           "notify": {"webhook": "https://im.yangsheng-media.example/hook/live-alarm"}}
    c.add(rel, T.write_json(obj), fmt="json",
          scenario="直播运营自己写的推流巡检小工具配置，里面有平台运维口令和两个频道的常驻推流地址",
          planted=[P("credential", ctx.PW["live"], "platform.password", "直播推流平台运维口令"),
                   P("account", S["live"]["admin"], "platform.user"),
                   P("credential", ctx.STREAM["xw"], "channels[1].push", "新闻综合频道推流密钥"),
                   P("url", "https://im.yangsheng-media.example/hook/live-alarm", "notify.webhook")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"],
          features=["key_path_config"])
    # 3 conf：nginx 回源
    rel = "CDN回源/nginx/conf.d/origin.conf"
    body = "\n".join([
        "# 泱视频直播回源（云栈视讯交付，车文博维护）",
        "server {",
        "    listen 443 ssl;",
        "    server_name %s;" % ctx.DEVICES["origin"]["host"],
        "    ssl_certificate     /etc/nginx/cert/origin.pem;",
        "    ssl_certificate_key /etc/nginx/cert/origin.key;",
        "    auth_typeA on;",
        "    auth_typeA_secret %s;" % ctx.CDN_AUTH_KEY,
        "    auth_typeA_ttl 1800;",
        "    location /ysws/ { proxy_pass http://10.91.20.72:8080/hls/ysws/; }",
        "    location /ysxw/ { proxy_pass http://10.91.20.72:8080/hls/ysxw/; }",
        "    location /vod/  { alias /data/vod/; }",
        "}",
    ]) + "\n"
    c.add(rel, T.write_text(body, ext="conf", marker_prefix="# "), fmt="conf",
          scenario="CDN 回源服务器的 nginx 站点配置，A 型鉴权主 KEY 直接写在 auth_typeA_secret 指令里",
          planted=[P("credential", ctx.CDN_AUTH_KEY, "auth_typeA_secret", "CDN A 型鉴权主 KEY"),
                   P("ip", "10.91.20.72", "proxy_pass"), P("host", ctx.DEVICES["origin"]["host"], "server_name")],
          risks=["plaintext_credential", "password_reuse"], features=[])
    # 4 xml .config CRLF：媒资客户端
    rel = "媒资管理/MamClient/MamClient.exe.config"
    cs = "Data Source=%s:1521/MAMDB;User Id=%s;Password=%s;" % (S["mam"]["ip"], S["mam"]["admin"], S["mam"]["pw"])
    root = ("configuration", {}, [("connectionStrings", {}, [("add", {"name": "MAM", "connectionString": cs,
                                                                     "providerName": "Oracle.ManagedDataAccess.Client"}, None)]),
                                  ("appSettings", {}, [("add", {"key": "NearlineShare", "value": r"\\nle-fs01\nearline"}, None),
                                                       ("add", {"key": "ApiBase", "value": "https://%s/api/v3/" % S["mam"]["host"]},
                                                        None)])])
    c.add(rel, T.write_xml(root, crlf=True, ext="config"), fmt="xml",
          scenario="非编工作站上墨渊媒资客户端的 exe.config，等保 H-03 所说的口令写在非编客户端配置里就是这个文件",
          planted=[P("connection_string", cs, "connectionStrings/add"), P("credential", S["mam"]["pw"], "connectionString"),
                   P("url", "https://%s/api/v3/" % S["mam"]["host"], "appSettings ApiBase")],
          risks=["plaintext_credential", "password_reuse", "external_reference_honeytoken"], features=["unc_path"])
    # 5 ini GBK：播控客户端
    rel = "播出部/播控客户端/PlayClient.ini"
    sec = [("服务器", [("主服务器", S["play"]["ip"]), ("备服务器", "10.91.10.22"), ("数据库", "PLAYDB")]),
           ("登录", [("用户名", S["play"]["admin"]), ("密码", S["play"]["pw"]), ("记住密码", "1")]),
           ("频道", [("默认频道", "YSWS"), ("列表预载小时", "48")])]
    c.add(rel, T.write_ini(sec, comments=["凌波播控客户端配置（播出工作站 ys-play-ws02）"], encoding="gbk"), fmt="ini",
          scenario="播出工作站 ws02 上凌波客户端的 PlayClient.ini（GBK、CRLF）；值机员嫌每次交接都要重新输口令，勾了记住密码，[登录] 节的密码就以明文落了盘",
          planted=[P("credential", S["play"]["pw"], "[登录] 密码"), P("account", S["play"]["admin"], "[登录] 用户名"),
                   P("ip", S["play"]["ip"], "[服务器] 主服务器")],
          risks=["plaintext_credential", "password_reuse", "privileged_account_exposure"], features=["non_utf8_encoding"])
    # 6 toml：新闻采编网关
    rel = "新闻采编/news-gateway/gateway.toml"
    dsn = "oracle://%s:%s@%s:1521/NEWSDB" % (S["news"]["admin"], ctx.PW["news"], S["news"]["ip"])
    obj = {"server": {"listen": "0.0.0.0:9100", "upload_dir": "/data/news/inbox"},
           "database": {"dsn": dsn},
           "wire": {"provider": "省台通稿库", "user": "ysnews_wire", "password": "Wire#Ys0731"}}
    c.add(rel, T.write_toml(obj, comments=["新闻采编网关：接收记者回传与通稿，2026-05 墨渊软件"]), fmt="toml",
          scenario="新闻采编系统接收记者回传稿件的网关配置，除了采编库连接串，还存了通稿库的拉取账号口令",
          planted=[P("connection_string", dsn, "database.dsn"), P("credential", ctx.PW["news"], "database.dsn", "新闻采编库口令"),
                   P("credential", "Wire#Ys0731", "wire.password", "通稿库拉取口令"), P("account", "ysnews_wire", "wire.user")],
          risks=["plaintext_credential", "password_reuse"], features=["key_path_config"])
    # 7 xml：串联单
    rel = "串联单系统/rundown-web/WEB-INF/classes/datasource.xml"
    root = ("datasources", {}, [("datasource", {"name": "rundowndb", "driver": "org.postgresql.Driver"},
                                  [("url", {}, "jdbc:postgresql://%s:5432/rundowndb" % S["rundown"]["ip"]),
                                   ("username", {}, S["rundown"]["admin"]), ("password", {}, ctx.PW["rundown"]),
                                   ("maxPool", {}, "40")])])
    c.add(rel, T.write_xml(root), fmt="xml",
          scenario="串联单 Web 包解开后 WEB-INF/classes 下的数据源 XML，测试环境和生产用的是同一个包，所以 password 节点就是生产串联单库口令",
          planted=[P("credential", ctx.PW["rundown"], "datasource/password"), P("account", S["rundown"]["admin"], "datasource/username"),
                   P("ip", S["rundown"]["ip"], "datasource/url")],
          risks=["plaintext_credential", "privileged_account_exposure", "password_reuse"], features=[])
    # 8 cfg：卫星监控轮询
    rel = "卫星传输监控/satmon-poller/poller.cfg"
    sec = [("snmp", [("version", "2c"), ("community", ctx.PW["snmp_ro"]), ("write_community", ctx.PW["snmp_rw"])]),
           ("targets", [("mod_a", "10.91.50.31"), ("mod_b", "10.91.50.32"), ("hpa_a", "10.91.50.33")]),
           ("web", [("user", "satmon"), ("password", S["sat"]["pw"])])]
    c.add(rel, T.write_ini(sec, comment_prefix="#", crlf=False, ext="cfg"), fmt="cfg",
          scenario="卫星传输监控平台轮询程序的配置，SNMP 读写团体名和平台 Web 口令都在里面",
          planted=[P("credential", ctx.PW["snmp_rw"], "[snmp] write_community"), P("credential", ctx.PW["snmp_ro"], "[snmp] community"),
                   P("credential", S["sat"]["pw"], "[web] password"), P("ip", "10.91.50.33", "[targets] hpa_a")],
          risks=["default_or_weak_password", "plaintext_credential", "password_reuse"], features=["key_path_config"])
    # 9 properties：广告编排同步
    rel = "广告编排系统/ads-sync/application.properties"
    props = [("ads.datasource.url", "jdbc:sqlserver://%s:1433;databaseName=ADSDB" % S["adv"]["ip"]),
             ("ads.datasource.username", S["adv"]["admin"]), ("ads.datasource.password", S["adv"]["pw"]),
             ("playout.api.url", "http://%s:8090/playlist/import" % S["play"]["ip"]),
             ("playout.api.user", S["play"]["admin"]), ("playout.api.password", S["play"]["pw"])]
    body = "# 广告编排系统 → 播控 广告串同步服务配置\n" + "".join("%s=%s\n" % kv for kv in props)
    c.add(rel, T.write_text(body, ext="properties", marker_prefix="# "), fmt="properties",
          scenario="广告编排系统向播控系统推送广告串的同步服务 Spring 配置，同时带着广告库和播控两套口令",
          planted=[P("credential", S["adv"]["pw"], "ads.datasource.password"), P("credential", S["play"]["pw"], "playout.api.password"),
                   P("ip", S["adv"]["ip"], "ads.datasource.url")],
          risks=["plaintext_credential", "password_reuse"], features=["key_path_config"])
    # 10 env：融媒体发布平台
    rel = "融媒体发布平台/cms-worker/.env"
    oak, osk = ids.aliyun_keys(c.rng(rel))
    art = T.write_env([("CMS_DB_URL", "mysql://%s:%s@%s:3306/cmsdb" % (S["cms"]["admin"], ctx.PW["cms"], S["cms"]["ip"])),
                       ("OSS_ACCESS_KEY_ID", oak), ("OSS_ACCESS_KEY_SECRET", osk), ("OSS_BUCKET", "ys-cms-media"),
                       ("PUBLISH_SITE", "https://news.yangsheng-media.example")], comments=["稿件发布与图片转存 worker"])
    c.add(rel, art, fmt="env",
          scenario="融媒体发布平台稿件发布 worker 的 .env，发布库连接串和对象存储密钥被一起打进了容器镜像",
          planted=[P("connection_string", "mysql://%s:%s@%s:3306/cmsdb" % (S["cms"]["admin"], ctx.PW["cms"], S["cms"]["ip"]),
                     "CMS_DB_URL"),
                   P("access_key", oak, "OSS_ACCESS_KEY_ID"), P("access_key", osk, "OSS_ACCESS_KEY_SECRET"),
                   P("credential", ctx.PW["cms"], "CMS_DB_URL", "融媒体发布平台库口令")],
          risks=["plaintext_credential", "password_reuse"], features=["key_path_config"])
    # 11 conf CRLF：IPTV 编码器批量
    rel = "IPTV头端/编码器批量配置/encoder-batch.conf"
    pairs = []
    mrng = c.rng(rel)
    # 星衡编码器出厂 MAC：厂商 OUI 风格前缀（3C:71:A0），末 3 字节按序号生成
    macs = ["3C:71:A0:%02X:%02X:%02X" % (0x11, 0x40, k) for k in range(0x21, 0x27)]
    _ = mrng
    for k in range(1, 7):
        pairs += [("enc%02d.ip" % k, "10.91.40.%d" % (20 + k)), ("enc%02d.mac" % k, macs[k - 1]),
                  ("enc%02d.user" % k, "admin"), ("enc%02d.pass" % k, ctx.PW["encoder"])]
    art = T.write_conf(pairs, sep="=", crlf=True, comments=["星衡传输批量配置工具导出（2026-07，寇志强）"])
    c.add(rel, art, fmt="conf",
          scenario="寇志强 7 月扩容 IPTV 头端时用星衡给的 Windows 批量工具导出的编码器清单（CRLF），6 台每台一组 ip、mac、user、pass，口令都还是出厂的",
          planted=[P("credential", ctx.PW["encoder"], "enc01.pass 等", "IPTV 编码器出厂口令"), P("ip", "10.91.40.21", "enc01.ip")] +
                  [P("mac", m, "enc%02d.mac" % (i + 1)) for i, m in enumerate(macs[:4])],
          risks=["default_or_weak_password", "password_reuse", "plaintext_credential"], features=[])
    # 12 cnf：版权管理库
    rel = "版权管理系统/crdb/my.cnf"
    art = T.write_conf([("host", S["copyright"]["ip"]), ("user", S["copyright"]["admin"]), ("password", S["copyright"]["pw"])],
                       sep="=", sections=[("mysqld", [("bind-address", "0.0.0.0"), ("port", "3306"),
                                                      ("log-bin", "mysql-bin"), ("server-id", "61")])],
                       comments=["crdb 到期清单导出脚本用，[client] 免交互（乔一帆 2026-04）"], ext="cnf")
    c.add(rel, art, fmt="cfg",
          scenario="版权运营部每天要从 crdb 导出授权到期清单，乔一帆为了让 cron 里的 mysqldump 不停下来等口令，在 /etc/my.cnf 的 [client] 节写死了库管理员口令，[mysqld] 还监听在 0.0.0.0",
          planted=[P("credential", S["copyright"]["pw"], "password"), P("account", S["copyright"]["admin"], "user"),
                   P("ip", S["copyright"]["ip"], "host")],
          risks=["plaintext_credential", "password_reuse", "privileged_account_exposure"], features=["key_path_config"])
    # 13 conf：rsyslog
    rel = "技术中心/syslog/rsyslog-forward.conf"
    art = T.write_conf([("*.*", "@@10.91.1.60:514"), ("local6.*", "@@soc.yangsheng-media.example:6514"),
                        ("$ActionQueueFileName", "ysFwd"), ("$ActionQueueType", "LinkedList")], sep=" ",
                       comments=["播出网与应用区设备日志转发到安全运营平台（柏青 2026-03）"])
    c.add(rel, art, fmt="conf",
          scenario="柏青 3 月把播出网交换机、网闸和应用区服务器的日志先汇到 log01、再转安全运营平台时写的规则，local6 单独走 6514 发往 soc 域名",
          planted=[P("ip", "10.91.1.60", "*.* 转发"), P("host", "soc.yangsheng-media.example", "local6 转发")],
          risks=[], features=[])
    # 14 plist：泱视频 iOS
    rel = "泱视频App/ios/YSVideo-Debug.plist"
    obj = {"APIBaseURL": "https://%s/api/v5" % S["app"]["host"], "DebugAccount": "ysv_tester",
           "DebugPassword": "Ysv#Test0901", "LivePushTestURL": push_url(ctx, "ysds", ctx.STREAM["ws"].replace("ysws", "ysds")),
           "BuildNumber": 5812}
    c.add(rel, write_plist(obj), fmt="plist",
          scenario="泱视频 iOS 5812 构建把 Debug 配置误打进了 TestFlight 包，这个 plist 里有调试账号口令和一条都市频道的测试推流地址",
          planted=[P("credential", "Ysv#Test0901", "DebugPassword"), P("account", "ysv_tester", "DebugAccount"),
                   P("url", "https://%s/api/v5" % S["app"]["host"], "APIBaseURL")],
          risks=["plaintext_credential"], features=[])
