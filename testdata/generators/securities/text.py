"""纯文本、表格文本、日志与配置：交接记录、域账号导出、部署说明、hosts、预警明细、各系统日志与配置。"""
from __future__ import annotations

import datetime as _dt

from fmtkit import ids
from fmtkit import textfmt as T
from fmtkit.opsfmt import write_plist

from ._util import MARK, P, dt, walk


def build(c, ctx):
    _handover_gbk(c, ctx)
    _ad_export_utf16(c, ctx)
    _mcast_md(c, ctx)
    _bp_rst(c, ctx)
    _qapi_adoc(c, ctx)
    _hosts_noext(c, ctx)
    _abnormal_csv(c, ctx)
    _vpn_csv(c, ctx)
    _nac_tsv(c, ctx)
    _jzjy_log(c, ctx)
    _bp_log(c, ctx)
    _hq_log(c, ctx)
    _clear_log_gbk(c, ctx)
    _qapi_access_log(c, ctx)
    _app_log_utf16(c, ctx)
    _configs(c, ctx)


# ---------------------------------------------------------------------- 文档类文本
def _handover_gbk(c, ctx):
    rel = "信息技术部/交易运维值班交接记录（2026-10-18凌晨）.txt"
    S = ctx.SYS
    text = "\n".join([
        "澄观证券 信息技术部 交易运维值班交接记录",
        "日期：2026-10-18  切换夜（00:00-08:00）  交班：闻晓舟  接班：岳峻",
        "",
        "一、切换进度",
        "  00:40 旧柜台日终清算完成，资金与证券余额导出文件已校验 MD5。",
        "  02:15 新柜台数据装载完成，客户资金账户 1286543 户，与旧库一致。",
        "  03:30 报盘网关切换到新柜台委托队列，东港所仿真报单 12 笔全部确认。",
        "  05:10 行情网关重启后 L1/L2 组播订阅恢复，两融盯市进程已接收快照。",
        "",
        "二、遗留事项",
        "  1. 新柜台批处理仍用旧应用账号 %s，口令 %s，恒朔金融说上线一周后再拆分。" % (S["jzjy"]["admin"], S["jzjy"]["pw"]),
        "  2. 鹭洲银行存管前置 %s 两次超时，已电话通知银行值班。" % ctx.BANKS[1]["front"],
        "  3. 堡垒机录像磁盘使用率 91%%，周一扩容。",
        "  4. 营业部柜台终端自动登录脚本里的口令还没改，由司马蕾跟进。",
        "",
        "三、联系方式",
        "  恒朔金融现场：%s %s" % (ctx.VENDOR["恒朔金融"]["contact"], ctx.VENDOR["恒朔金融"]["mobile"]),
        "  信息技术部值班手机：%s" % ctx.person("岳峻")["mobile"],
        "",
        "交班人：闻晓舟    接班人：岳峻",
    ])
    art = T.write_text(text, encoding="gbk", crlf=True)
    c.add(rel, art, fmt="txt",
          scenario="DBA 闻晓舟 10 月 18 日切换夜交班时用记事本写的值班交接记录（ANSI 编码），遗留事项里写了集中交易应用账号口令",
          planted=[P("credential", S["jzjy"]["pw"], "二、遗留事项 第1条", "集中交易库 jzjy_app 口令"),
                   P("account", S["jzjy"]["admin"], "二、遗留事项 第1条"), P("ip", ctx.BANKS[1]["front"], "二、遗留事项 第2条"),
                   P("phone", ctx.VENDOR["恒朔金融"]["mobile"], "三、联系方式"), P("person", "闻晓舟", "第2行"),
                   P("phone", ctx.person("岳峻")["mobile"], "三、联系方式")],
          risks=["plaintext_credential", "password_reuse"], features=["non_utf8_encoding"])


def _ad_export_utf16(c, ctx):
    rel = "信息技术部/AD域账号导出（csvde）.txt"
    lines = ["DN,sAMAccountName,displayName,department,mail,telephoneNumber,mobile,description"]
    pl = []
    for k, s in enumerate(ctx.STAFF):
        lines.append('"CN=%s,OU=%s,OU=Users,DC=corp,DC=chengguan-sec,DC=example",%s,%s,%s,%s,%s,%s,%s'
                     % (s["name"], s["dept"], s["account"], s["name"], s["dept"], s["email"], s["ext"], s["mobile"],
                        "初始口令 %s 未改" % ctx.PW["vpn"] if k in (7, 19, 33) else ""))
        if k < 6:
            pl += [P("person", s["name"], "第%d行" % (k + 2)), P("email", s["email"], "第%d行" % (k + 2)),
                   P("account", s["account"], "第%d行" % (k + 2)), P("phone", s["mobile"], "第%d行" % (k + 2))]
    lines.append('"CN=svc_jgbs,OU=Service,DC=corp,DC=chengguan-sec,DC=example",svc_jgbs,监管报送服务账号,信息技术部,,,,'
                 '服务账号口令 %s' % ctx.PW["report"])
    art = T.write_text("\n".join(lines), encoding="utf-16", bom=True, crlf=True)
    c.add(rel, art, fmt="txt",
          scenario="系统管理员滕浩然 9 月为账号清理用 csvde 导出的 AD 全员账号（UTF-16），描述字段里有几人写着未改的初始口令",
          planted=pl + [P("credential", ctx.PW["vpn"], "description 字段", "AD / VPN 统一初始口令"),
                        P("credential", ctx.PW["report"], "svc_jgbs 行", "监管报送服务账号口令"),
                        P("account", "svc_jgbs", "末行"), P("department", "信息技术部", "department 字段"),
                        P("department", "清算托管部", "department 字段"), P("domain", "chengguan-sec.example", "mail 字段域名")],
          risks=["bulk_pii_exposure", "default_or_weak_password", "password_reuse", "plaintext_credential"],
          features=["non_utf8_encoding"])


def _mcast_md(c, ctx):
    rel = "行情系统/docs/行情订阅端接入说明.md"
    S = ctx.SYS["hq"]
    blocks = [("p", "本文说明风控、两融盯市、投顾、App 后端与量化网关如何订阅行情网关的组播行情。" + MARK),
              ("h2", "组播通道"),
              ("table", ["通道", "组播地址", "端口", "说明"], [[m["ch"], m["group"], str(m["port"]), m["desc"]] for m in ctx.MCAST]),
              ("h2", "订阅端配置"),
              ("ol", ["订阅端网卡必须在行情区 %s，并加入对应组播组；跨网段订阅需在核心交换机开启 PIM-SM。" % ctx.NET["quote"],
                      "快照补发走 TCP 回补接口 %s:7600，账号 %s。" % (S["ip"], S["admin"]),
                      "L2 逐笔数据只允许量化网关和风控订阅，App 后端只能订阅 L1。"]),
              ("code", "[feed]\nupstream=tcp://10.51.60.31:7500\nupstream_user=%s\nupstream_pass=%s\n"
                       "[mcast]\niface=ens2f0\ngroups=239.51.1.11,239.51.1.21,239.51.2.11\n" % (S["admin"], S["pw"]), "ini"),
              ("h2", "常见问题"),
              ("ul", ["收不到 L2：检查 IGMP 版本是否为 v3，以及交换机 IGMP Snooping 表项。",
                      "快照延时超过 3 秒：确认订阅端没有开启 irqbalance 抢占行情网卡中断。"])]
    art = T.write_md(blocks, title="行情订阅端接入说明")
    c.add(rel, art, fmt="md",
          scenario="行情组聂一鸣写在内部 Git 仓库里的行情订阅端接入说明，示例配置块直接贴了上游订阅口令",
          planted=[P("credential", S["pw"], "示例配置块 upstream_pass", "行情网关上游口令"), P("account", S["admin"], "示例配置块"),
                   P("cidr", ctx.NET["quote"], "订阅端配置 第1条"), P("ip", "10.51.60.31", "示例配置块")],
          risks=["plaintext_credential", "password_reuse"], features=[])


def _bp_rst(c, ctx):
    rel = "报盘网关/docs/报盘网关日常巡检手册.rst"
    S = ctx.SYS["bp"]
    blocks = [("p", "本手册用于报盘网关与托管机房报盘机的盘前、盘中、盘后巡检。" + MARK),
              ("h2", "盘前（8:30 前）"),
              ("ol", ["登录 %s（%s）确认交易单元 0D0217、0D0218、NW3301、NW3302 均为已登录状态。" % (S["host"], S["ip"]),
                      "检查报盘机与交易所网关的心跳，超过 30 秒无心跳需切换到备用链路。",
                      "确认委托流水库磁盘空间大于 30%。"]),
              ("h2", "盘中"),
              ("ul", ["关注委托确认时延 P99，超过 5 ms 在指挥群通报。", "废单率超过 0.5% 时排查报盘参数。"]),
              ("h2", "命令速查"),
              ("code", "ssh %s@%s\nbpctl status --all\nbpctl relogin --unit 0D0218 --password '%s'\n"
                       % (S["admin"], S["ip"], S["pw"]), "bash"),
              ("table", ["检查项", "命令", "期望"], [["交易单元状态", "bpctl status --all", "LOGGED_IN"],
                                                 ["队列积压", "bpctl queue", "pending < 100"]])]
    art = T.write_rst(blocks, title="报盘网关日常巡检手册")
    c.add(rel, art, fmt="rst",
          scenario="报盘工程师庞朗维护的 reStructuredText 巡检手册，命令速查里的重新登录命令带着管理口令",
          planted=[P("credential", S["pw"], "命令速查 bpctl relogin", "报盘网关管理口令"), P("account", S["admin"], "命令速查"),
                   P("ip", S["ip"], "盘前第1条")],
          risks=["plaintext_credential", "password_reuse", "privileged_account_exposure"], features=[])


def _qapi_adoc(c, ctx):
    rel = "量化网关/docs/量化交易接入API网关部署手册.adoc"
    S = ctx.SYS["qapi"]
    blocks = [("p", "本手册面向量化网关运维人员，描述网关在应用区的部署、客户白名单维护和限速参数。" + MARK),
              ("h2", "部署拓扑"),
              ("p", "网关对外地址 %s:9443，经互联网防火墙 %s 映射；内部连接集中交易委托队列与行情网关组播。"
               % (S["host"], ctx.DEVICES["fw"]["wan"])),
              ("h2", "数据库"),
              ("code", "export QAPI_DB_URL='postgresql://%s:%s@10.51.40.52:5432/qapi'\n./qapi-gw --config /etc/qapi/gw.toml\n"
               % (S["admin"], S["pw"]), "bash"),
              ("h2", "客户白名单"),
              ("table", ["客户", "资金账号", "出口地址"], [[cl["short"], cl["fund_acct"], "、".join(cl["egress"])]
                                                        for cl in ctx.QUANT_CLIENTS]),
              ("h2", "限速"),
              ("ul", ["单客户申报速率上限按程序化交易报告登记值的 80% 设置。", "撤单率超过 60% 自动触发人工复核。"])]
    art = T.write_adoc(blocks, title="量化交易接入 API 网关部署手册", author="晏子豪")
    c.add(rel, art, fmt="adoc",
          scenario="量化接入开发晏子豪的 AsciiDoc 部署手册，数据库连接串示例里写着运维账号口令，附量化客户白名单",
          planted=[P("connection_string", "postgresql://%s:%s@10.51.40.52:5432/qapi" % (S["admin"], S["pw"]), "数据库 代码块"),
                   P("credential", S["pw"], "数据库 代码块"), P("host", S["host"], "部署拓扑"),
                   P("ip", ctx.DEVICES["fw"]["wan"], "部署拓扑"), P("organization", "澄泉量化", "客户白名单表")],
          risks=["plaintext_credential", "password_reuse"], features=[])


def _hosts_noext(c, ctx):
    rel = "运维跳板机/etc/hosts"
    lines = ["# 运维跳板机 hosts（切换期间临时添加，切换后未清理）", "127.0.0.1   localhost"]
    for s in ctx.SYSTEMS:
        if "." not in s["host"]:
            lines.append("%-14s %s %s.%s" % (s["ip"], s["host"], s["host"], ctx.D))
    lines += ["10.51.80.11    jzjy-db01-dr", "10.51.60.11    bp-dg01", "10.51.60.13    bp-dg03",
              "192.0.2.140    lcb-front    # 澜川商业银行存管前置", "198.51.100.70  dgse-gw       # 东港所交易网关"]
    art = T.write_noext("\n".join(lines) + "\n")
    c.add(rel, art, fmt="noext",
          scenario="运维跳板机上的 hosts 文件，切换期间为了直连而加了交易核心区、托管机房和存管银行前置的解析",
          planted=[P("host", "jzjy-db01-dr", "第 hosts 行"), P("ip", "10.51.80.11", "jzjy-db01-dr 行"),
                   P("ip", "198.51.100.70", "dgse-gw 行"), P("domain", ctx.D, "主机全名后缀")],
          risks=[], features=[])


def _abnormal_csv(c, ctx):
    rel = "合规法务/异常交易监控预警明细（2026年9月）.csv"
    rng = c.rng(rel)
    # 2026 年 9 月的 21 个交易日（周末与 9 月 25 日中秋休市无预警），按时间排序
    days = []
    d = _dt.date(2026, 9, 1)
    while d.month == 9:
        if d.weekday() < 5 and d != _dt.date(2026, 9, 25):
            days.append(d)
        d += _dt.timedelta(days=1)
    kinds = ["虚假申报", "拉抬打压", "维持涨跌停", "频繁撤单", "自买自卖", "对倒成交"]
    kind_w = [0.30, 0.22, 0.05, 0.28, 0.06, 0.09]     # 频繁撤单、虚假申报占大头，符合程序化交易监控分布
    status_by_kind = {"虚假申报": ["已电话提示", "已书面警示", "待处理"], "拉抬打压": ["已书面警示", "限制交易", "待处理"],
                      "维持涨跌停": ["已书面警示", "限制交易"], "频繁撤单": ["已电话提示", "待处理", "已书面警示"],
                      "自买自卖": ["限制交易", "已书面警示"], "对倒成交": ["限制交易", "待处理"]}
    # 客户池：约 90 名活跃客户，可疑客户会重复出现（一个客户多次触发预警）
    custs = []
    seen = set()
    while len(custs) < 90:
        n, idc, m = ids.person_name(rng), ids.id_card(rng), ids.mobile(rng)
        if n in seen:
            continue
        seen.add(n)
        custs.append(("C%09d" % (610100000 + rng.randrange(900000)), n, idc, m))
    secs = ["%06d" % code for code in
            ([600000 + rng.randrange(940) for _ in range(60)] + [601000 + rng.randrange(880) for _ in range(40)] +
             [603000 + rng.randrange(660) for _ in range(50)])]
    rows = []
    for k in range(520):
        day = days[min(len(days) - 1, int(520 * (k / 520.0) * (0.75 + 0.5 * rng.random())))]
        ts = "%02d:%02d:%02d" % (rng.choice([9, 9, 10, 10, 11, 13, 13, 14, 14, 14]), rng.randrange(60), rng.randrange(60))
        cust = custs[rng.randrange(len(custs))]
        kind = rng.choices(kinds, weights=kind_w)[0]
        br = ctx.BRANCHES[int(rng.random() * rng.random() * len(ctx.BRANCHES))]     # 头部营业部占比更高
        rows.append([day.isoformat() + " " + ts, cust[0], cust[1], cust[2], cust[3], rng.choice(secs), kind, br,
                     rng.choice(status_by_kind[kind])])
    rows.sort(key=lambda r: r[0])
    art = T.write_csv(rows, header=["预警时间", "客户号", "姓名", "证件号码", "手机", "证券代码", "预警类型", "营业部", "处理状态"],
                      encoding="gbk")
    pl = []
    for k, cust in enumerate(custs[:8]):
        pl += [P("person", cust[1], "第%d行起" % (k + 2)), P("id_card", cust[2], "第%d行起" % (k + 2)),
               P("phone", cust[3], "第%d行起" % (k + 2))]
    c.add(rel, art, fmt="csv",
          scenario="合规法务部从异常交易监控系统导出的 9 月预警明细（GBK，仅交易日、按时间排序），520 条预警附客户证件号和"
                   "手机号，同一客户的多次预警会重复出现，发给营业部核实",
          planted=pl, risks=["bulk_pii_exposure"], features=["large_table", "non_utf8_encoding"])


BRANCH = ["观澜路", "滨湖新区", "临江大道", "东港金融港", "南湾中山路", "鹭洲西湖路"]


def _vpn_csv(c, ctx):
    rel = "信息技术部/SSL VPN登录审计导出（2026年10月）.csv"
    rng = c.rng(rel)
    users = [(s["account"], s["dept"], "口令+短信") for s in ctx.STAFF[:12]] + [
        ("hs-wuhd", "恒朔金融（柜台实施）", "静态口令"), ("ly-quezian", "澜岳网络（行情网关）", "静态口令"),
        ("mz-guilf", "鸣栈信息（投顾平台）", "静态口令")]
    zones = {"hs-wuhd": "交易核心区-经堡垒机", "ly-quezian": "行情区-经堡垒机", "mz-guilf": "应用区-投顾"}
    rows = []
    for k, t in enumerate(walk(rng, _dt.datetime(2026, 10, 12, 7, 0), 140, 300, 4000)):
        a, unit, how = users[rng.randrange(len(users))]
        ok = rng.random() > 0.08
        rows.append([t.strftime("%Y-%m-%d %H:%M:%S"), a, unit, ids.doc_ip(rng), "10.51.200.%d" % (10 + k % 200), how,
                     "通过" if ok else "拒绝（口令不符）", str(rng.randrange(3, 400)) if ok else "0",
                     zones.get(a, "办公应用") if ok else "-"])
    art = T.write_csv(rows, header=["登录时间", "VPN用户", "所属单位", "公网源IP", "隧道IP", "认证方式", "认证结果",
                                    "在线时长(分)", "访问资源组"])
    c.add(rel, art, fmt="csv",
          scenario="信息安全岗裘佳宁为切换复盘拉取的 VPN 审计：要证明三家厂家账号只在 10 月 17 日夜间变更窗口内连入交易核心区",
          planted=[P("account", "hs-wuhd", "VPN用户列"), P("account", "ly-quezian", "VPN用户列"),
                   P("ip", "10.51.200.10", "隧道IP列")],
          risks=[], features=[])


def _nac_tsv(c, ctx):
    rel = "信息技术部/营业部柜台终端准入MAC清单.tsv"
    rng = c.rng(rel)
    head = ["# 营业部柜台终端准入清单（交换机端口绑定用，准入服务器 nac.%s）" % ctx.D, "# " + MARK]
    rows = []
    macs = []
    for k in range(64):
        mac = ids.mac_address(rng, style="dash")
        if k < 4:
            macs.append(mac)
        rows.append([BRANCH[k % len(BRANCH)] + "营业部", "GT-%s-%02d" % ("ABCDEF"[k % 6], 1 + k // 6),
                     "10.51.%d.%d" % (100 + k % 4, 20 + k), mac, "柜台" if k % 3 else "理财经理"])
    art = T.write_tsv(rows, header=["营业部", "终端编号", "IP", "MAC", "用途"])
    art = T.write_text("\n".join(head) + "\n" + art.data.decode("utf-8").split("\n", 1)[1], ext="tsv")
    c.add(rel, art, fmt="tsv",
          scenario="桌面运维卞宇航整理的营业部柜台终端准入清单，交换机按 MAC 绑定端口，切换前统一刷新",
          planted=[P("mac", m, "MAC 列") for m in macs] + [P("ip", "10.51.100.20", "IP 列"),
                                                       P("host", "nac.%s" % ctx.D, "文件头注释")],
          risks=[], features=[])


# ---------------------------------------------------------------------- 日志
def _jzjy_log(c, ctx):
    rel = "日志/jzjy/order-svc-2026-10-19.log"
    rng = c.rng(rel)
    recs = []
    # 集合竞价 09:15-09:20 可申报可撤单；09:20-09:25 只申报不撤单；09:25 集合竞价撮合，09:30 起连续撮合
    d0 = _dt.datetime(2026, 10, 19)
    phases = [(d0 + _dt.timedelta(hours=9, minutes=15), d0 + _dt.timedelta(hours=9, minutes=20), ("NEW", "CANCEL")),
              (d0 + _dt.timedelta(hours=9, minutes=20), d0 + _dt.timedelta(hours=9, minutes=25), ("NEW",)),
              (d0 + _dt.timedelta(hours=9, minutes=25), d0 + _dt.timedelta(hours=9, minutes=30), ("NEW",)),
              (d0 + _dt.timedelta(hours=9, minutes=30), d0 + _dt.timedelta(hours=10, minutes=30),
               ("NEW", "NEW", "NEW", "CANCEL", "FILL")),
              (d0 + _dt.timedelta(hours=10, minutes=30), d0 + _dt.timedelta(hours=11, minutes=25),
               ("NEW", "NEW", "CANCEL", "FILL"))]
    secs = [("600137", 12.35), ("600519", 1418.00), ("000858", 132.60), ("601318", 55.80),
            ("600036", 36.20), ("002594", 88.15), ("600276", 41.66), ("300750", 268.40)]
    px_of = {code: px for code, px in secs}
    while len(recs) < 236:
        lo, hi, acts = phases[rng.randrange(len(phases))]
        t = lo + _dt.timedelta(seconds=rng.randrange(int((hi - lo).total_seconds())),
                               milliseconds=rng.randrange(1000))
        code, base = secs[rng.randrange(len(secs))]
        act = rng.choice(acts)
        px_of[code] = round(base * rng.uniform(0.985, 1.015), 2)
        px = px_of[code]
        fund = "3105%08d" % rng.randrange(10023417, 11080000)
        msg = "order %s fund=%s sec=%s side=%s qty=%d px=%.2f unit=%s" % (
            act, fund, code, rng.choice(["B", "S"]), 100 * rng.randrange(1, 60), px,
            rng.choice(["0D0217", "0D0218"]))
        recs.append((t, "INFO", "OrderRouter", msg))
    recs = sorted(recs, key=lambda r: r[0])
    special = [(_dt.datetime(2026, 10, 19, 9, 25, 3, 118000), "ERROR", "DbPool",
                "connect failed url=jdbc:oracle:thin:%s/%s@10.51.10.11:1521/JZJYDB retry=1"
                % (ctx.SYS["jzjy"]["admin"], ctx.SYS["jzjy"]["pw"])),
               (_dt.datetime(2026, 10, 19, 9, 26, 40, 402000), "INFO", "DbPool", "pool recovered active=64 idle=16")]
    recs = sorted(recs + special, key=lambda r: r[0])
    art = T.write_log(recs, fmt="{ts} {level:<5} [{source}] {message}", millis=True)
    c.add(rel, art, fmt="log",
          scenario="新柜台首个交易日早盘委托服务日志（集合竞价只申报、9:20-9:25 不可撤单、9:25 起才有成交回报），"
                   "集合竞价撮合阶段连接池报错把带口令的连接串打进了日志",
          planted=[P("connection_string", "jdbc:oracle:thin:%s/%s@10.51.10.11:1521/JZJYDB" %
                     (ctx.SYS["jzjy"]["admin"], ctx.SYS["jzjy"]["pw"]), "09:25:03 ERROR"),
                   P("credential", ctx.SYS["jzjy"]["pw"], "09:25:03 ERROR"), P("ip", "10.51.10.11", "09:25:03 ERROR")],
          risks=["plaintext_credential", "password_reuse"], features=[])


def _bp_log(c, ctx):
    rel = "日志/bp-gw01/bpgw-2026-10-17.log"
    rng = c.rng(rel)
    recs = []
    t0 = _dt.datetime(2026, 10, 17, 20, 0, 0)
    units = ["0D0217", "0D0218", "NW3301", "NW3302"]
    for k, t in enumerate(walk(rng, t0, 232, 20, 200)):
        u = units[rng.randrange(4)]
        m = rng.choice(["heartbeat ok rtt=%dus" % rng.randrange(80, 900), "sim order ack seq=%d" % (1000 + k),
                        "queue depth=%d" % rng.randrange(0, 80), "link B standby check ok"])
        recs.append((t, "INFO", u, m))
    special = [(_dt.datetime(2026, 10, 17, 22, 41, 7), "WARN", "NW3301",
                "login rejected: certificate chain verify failed (unit cert not issued by internal root CA, "
                "exp 2026-12-05)"),
               (_dt.datetime(2026, 10, 17, 22, 43, 51), "INFO", "NW3301",
                "import unit cert bp-nw01_2026.p12 from fs01 share, chain ok"),
               (_dt.datetime(2026, 10, 17, 22, 48, 30), "INFO", "admin",
                "relogin by %s from 10.51.50.20 password=%s" % (ctx.SYS["bp"]["admin"], ctx.SYS["bp"]["pw"]))]
    recs = sorted(recs + special, key=lambda r: r[0])
    art = T.write_log(recs, fmt="{ts} bpgw[3311] {level} unit={source} {message}")
    c.add(rel, art, fmt="log",
          scenario="报盘网关切换夜的运行日志，NW3301 因证书链不是内部根 CA 签发被拒（证书本身 2026-12-05 才到期），"
                   "重新导入证书包后人工重登，调试开关让口令落进了日志",
          planted=[P("credential", ctx.SYS["bp"]["pw"], "22:48:30 relogin"), P("account", ctx.SYS["bp"]["admin"], "22:48:30"),
                   P("ip", "10.51.50.20", "22:48:30")],
          risks=["plaintext_credential", "password_reuse", "privileged_account_exposure"], features=[])


def _hq_log(c, ctx):
    rel = "日志/hq-gw01/mcast-feed.log"
    rng = c.rng(rel)
    recs = []
    t0 = _dt.datetime(2026, 9, 9, 9, 10, 0)
    seq_of = {m["ch"]: 100000 + i * 7000 for i, m in enumerate(ctx.MCAST)}   # 每个通道独立序号
    for k, t in enumerate(walk(rng, t0, 240, 10, 70)):
        m = ctx.MCAST[rng.randrange(len(ctx.MCAST))]
        step = rng.randrange(1, 40)
        seq_of[m["ch"]] += step
        gap = 0 if rng.random() > 0.04 else rng.randrange(1, 40)
        recs.append((t, "WARN" if gap else "INFO", m["ch"],
                     "group=%s:%d seq=%d gap=%d lat_us=%d" % (m["group"], m["port"], seq_of[m["ch"]], gap,
                                                              rng.randrange(40, 600))))
    recs.append((_dt.datetime(2026, 9, 9, 9, 12, 30), "INFO", "SUB",
                 "subscriber registered host=margin-mon01.%s group=239.51.1.11 l2=false" % ctx.D))
    recs = sorted(recs, key=lambda r: r[0])
    art = T.write_log(recs, fmt="{ts} [{level}] {source}: {message}")
    c.add(rel, art, fmt="log",
          scenario="行情网关 9 月 9 日早盘的组播发布日志（各通道序号独立递增，L2 逐笔通道偶发跳号用于定位丢包）",
          planted=[P("ip", "239.51.2.11", "L2-DG-TICK 行"), P("ip", "239.51.1.11", "L1-DG 行"), P("ip", "239.51.3.1", "IDX 行"),
                   P("host", "margin-mon01.%s" % ctx.D, "09:12:30 订阅登记")],
          risks=[], features=[])


def _clear_log_gbk(c, ctx):
    rel = "日志/qs-app01/日终清算批处理（2026-09-24）.log"
    rng = c.rng(rel)
    # 各步骤的业务量不同：成交回报按笔、账户更新按户、期权指派按合约行
    steps = [("读取登记结算机构成交回报文件", 1842317, "%s 笔"), ("股票交收计算", 1286543, "%s 户"),
             ("资金交收计算", 1286543, "%s 户"), ("两融负债计息", 48117, "%s 户"),
             ("期权行权指派", 3106, "%s 张"), ("存管对账文件生成", 1286543, "%s 条"),
             ("客户资金余额更新", 1286543, "%s 户"), ("费用计提", 96402, "%s 笔"),
             ("监管报送数据抽取", 1286543, "%s 条")]
    recs = []
    t0 = _dt.datetime(2026, 9, 24, 15, 40, 0)
    times = list(walk(rng, t0, 236, 6, 50))
    times.sort()
    per = [max(6, 236 // len(steps) + rng.randrange(-6, 7)) for _ in steps]
    per[0] += 236 - sum(per)
    for (st, total, unit), n_lines in zip(steps, per):
        suffix = unit.replace("%s", "")
        for j in range(n_lines):
            done = int(total * (j + 1) / float(n_lines))
            recs.append((times.pop(0), "INFO", "清算批", "%s 处理 %d/%d%s" % (st, done, total, suffix)))
    special = [(_dt.datetime(2026, 9, 24, 16, 52, 0), "ERROR", "清算批", "存管对账文件 FTP 上传失败 user=%s pass=%s host=%s"
                % (ctx.SYS["clear"]["admin"], ctx.SYS["clear"]["pw"], ctx.BANKS[0]["front"])),
               (_dt.datetime(2026, 9, 24, 16, 54, 12), "INFO", "清算批", "FTP 重试成功，对账文件已推送澜川银行前置")]
    recs = sorted(recs + special, key=lambda r: r[0])
    art = T.write_log(recs, fmt="{ts} {level:<5} {source} {message}", encoding="gbk", crlf=True)
    c.add(rel, art, fmt="log",
          scenario="清算系统 9 月 24 日日终批处理日志（Windows 批处理机，GBK、CRLF），对账文件上传失败重试后成功，"
                   "失败时打印了 FTP 账号口令",
          planted=[P("credential", ctx.SYS["clear"]["pw"], "16:52:00 ERROR", "清算批处理 FTP 口令"),
                   P("account", ctx.SYS["clear"]["admin"], "16:52:00 ERROR"), P("ip", ctx.BANKS[0]["front"], "16:52:00 ERROR")],
          risks=["plaintext_credential", "password_reuse"], features=["non_utf8_encoding"])


def _qapi_access_log(c, ctx):
    rel = "日志/qapi/access.log"
    rng = c.rng(rel)
    tok = "cgq_tok_" + "".join(rng.choice("0123456789abcdefghijklmnopqrstuvwxyz") for _ in range(32))
    paths = ["/v1/order", "/v1/order/cancel", "/v1/position", "/v1/asset", "/v1/md/snapshot"]
    cli_pool = sorted({ip for cl in ctx.QUANT_CLIENTS for ip in cl["egress"]} |
                      {"203.0.113.%d" % (48 + i) for i in (0, 5, 11, 17, 23, 29)})
    lines = []
    t0 = _dt.datetime(2026, 10, 21, 9, 29, 0, tzinfo=_dt.timezone(_dt.timedelta(hours=8)))
    for k, t in enumerate(walk(rng, t0, 240, 1, 40)):
        p = paths[rng.randrange(len(paths))]
        q = ("?access_token=%s" % tok) if k in (12, 133) else ""
        cli = "203.0.113.45" if k in (12, 133) else cli_pool[rng.randrange(len(cli_pool))]
        lines.append('%s - - [%s] "POST %s%s HTTP/1.1" %d %d %.3f "cgquant-sdk/2.1.0"'
                     % (cli, t.strftime("%d/%b/%Y:%H:%M:%S %z"), p, q,
                        200 if rng.random() > 0.03 else 429, rng.randrange(80, 2400), rng.uniform(0.001, 0.02)))
    art = T.write_text("\n".join(lines), ext="log")
    c.add(rel, art, fmt="log",
          scenario="量化网关 Nginx 10 月 21 日开盘后的访问日志，客户端地址为各量化客户托管出口，"
                   "某客户旧版 SDK 把访问令牌放在查询串里",
          planted=[P("credential", tok, "第 13 行查询串", "量化客户访问令牌"), P("ip", "203.0.113.45", "客户端地址")],
          risks=["plaintext_credential"], features=[])


def _app_log_utf16(c, ctx):
    rel = "日志/app-api/AppGateway-20261020.log"
    rng = c.rng(rel)
    recs = []
    t0 = _dt.datetime(2026, 10, 20, 8, 30, 0)
    apis = ["/user/login", "/quote/snapshot", "/trade/entrust", "/bank/transfer", "/advisor/push"]
    for k, t in enumerate(walk(rng, t0, 230, 2, 120)):
        a = apis[rng.randrange(len(apis))]
        recs.append((t, "Information", "AppGateway", "%s uid=%d cost=%dms" % (a, 70000000 + rng.randrange(900000),
                                                                           rng.randrange(4, 900))))
    special = [(_dt.datetime(2026, 10, 20, 9, 2, 11), "Error", "RedisCache",
                "StackExchange.Redis connect failed: 10.51.40.42:6379,password=%s,ssl=False" % ctx.PW["app"])]
    recs = sorted(recs + special, key=lambda r: r[0])
    art = T.write_log(recs, fmt="{ts} {level:<12} {source} {message}", millis=True, encoding="utf-16", crlf=True)
    c.add(rel, art, fmt="log",
          scenario="掌上澄观 App 网关（.NET 服务）10 月 20 日日志，UTF-16 编码，Redis 连接失败时把连接字符串连同口令记了下来",
          planted=[P("credential", ctx.PW["app"], "09:02:11 Error", "App 后端 Redis 口令"), P("ip", "10.51.40.42", "09:02:11")],
          risks=["plaintext_credential", "password_reuse"], features=["non_utf8_encoding"])


# ---------------------------------------------------------------------- 配置
def _configs(c, ctx):
    S = ctx.SYS
    D = ctx.D
    # 1 json：App 后端
    rel = "掌上澄观App/app-api/appsettings.Production.json"
    ak, sk = ids.aliyun_keys(c.rng(rel))
    obj = {"ConnectionStrings": {"AppDb": "Server=10.51.40.43;Database=appdb;Uid=%s;Pwd=%s;" % (S["app"]["admin"], S["app"]["pw"]),
                                 "Redis": "10.51.40.42:6379,password=%s" % ctx.PW["app"]},
           "Sms": {"AccessKeyId": ak, "AccessKeySecret": sk, "SignName": "澄观证券"},
           "Quote": {"Snapshot": "http://10.51.20.11:7600", "Channel": "L1-DG"},
           "Jwt": {"Issuer": "https://api.%s" % D, "ExpireMinutes": 30}}
    c.add(rel, T.write_json(obj), fmt="json",
          scenario="鸣栈信息交付的 App 后端生产配置 appsettings.Production.json，数据库、Redis 与短信密钥全是明文",
          planted=[P("connection_string", obj["ConnectionStrings"]["AppDb"], "ConnectionStrings.AppDb"),
                   P("credential", ctx.PW["app"], "ConnectionStrings.Redis"), P("access_key", ak, "Sms.AccessKeyId"),
                   P("access_key", sk, "Sms.AccessKeySecret"), P("url", "https://api.%s" % D, "Jwt.Issuer")],
          risks=["plaintext_credential", "password_reuse"], features=["key_path_config"])
    # 2 yml：两融盯市
    rel = "两融风控/margin-monitor/application.yml"
    obj = {"spring": {"datasource": {"url": "jdbc:oracle:thin:@10.51.10.21:1521/RZRQDB", "username": S["rzrq"]["admin"],
                                     "password": S["rzrq"]["pw"]}},
           "quote": {"mcast": {"group": "239.51.1.11", "port": 5261, "iface": "ens3f1"}},
           "alert": {"maintain_ratio": {"warn": 1.5, "call": 1.35, "close": 1.3}, "sms_gateway": "https://sms.%s/send" % D}}
    c.add(rel, T.write_yaml(obj, comments=["两融盯市服务配置，饶思齐确认阈值 2026-07"], ext="yml"), fmt="yaml",
          scenario="两融盯市服务的 Spring 配置，阈值由风控确认，数据源口令写成明文",
          planted=[P("credential", S["rzrq"]["pw"], "spring.datasource.password"), P("account", S["rzrq"]["admin"], "username"),
                   P("ip", "239.51.1.11", "quote.mcast.group")],
          risks=["plaintext_credential", "password_reuse", "privileged_account_exposure"], features=["key_path_config"])
    # 3 compose
    rel = "投顾平台/tougu-deploy/docker-compose.yaml"
    obj = {"services": {"tougu-web": {"image": "registry.%s/tougu/web:3.8.1" % D, "ports": ["443:8443"],
                                      "environment": {"DB_HOST": "10.51.40.32", "DB_USER": S["tg"]["admin"],
                                                      "DB_PASSWORD": S["tg"]["pw"], "KEYSTORE_PASS": "changeit"}},
                        "tougu-redis": {"image": "registry.%s/base/redis:7" % D, "command": "redis-server --requirepass Redis123"}}}
    c.add(rel, T.write_yaml(obj, comments=["鸣栈信息投顾平台部署包"]), fmt="yaml",
          scenario="投顾平台的 docker-compose 部署文件，数据库口令、keystore 默认口令和 Redis 弱口令都在命令行与环境变量里",
          planted=[P("credential", S["tg"]["pw"], "DB_PASSWORD"), P("credential", "Redis123", "redis command", "投顾 Redis 口令"),
                   P("credential", "changeit", "KEYSTORE_PASS", "用于打开 证书/投顾/tougu-keystore.jks"),
                   P("host", "registry.%s" % D, "image")],
          risks=["default_or_weak_password", "plaintext_credential", "password_reuse"], features=["key_path_config"])
    # 4 toml：量化网关
    rel = "量化网关/qapi-gw/gw.toml"
    obj = {"listen": {"addr": "0.0.0.0:9443", "tls_cert": "/etc/qapi/tls/qapi.crt", "tls_key": "/etc/qapi/tls/qapi.key"},
           "order_queue": {"host": "10.51.10.12", "port": 9100, "user": "qapi_mq", "password": "Mq#Qapi2026"},
           "db": {"dsn": "postgresql://%s:%s@10.51.40.52:5432/qapi" % (S["qapi"]["admin"], S["qapi"]["pw"])},
           "limits": {"default_rps": 50, "max_cancel_ratio": 0.6}}
    c.add(rel, T.write_toml(obj, comments=["量化网关配置，晏子豪 2026-09"]), fmt="toml",
          scenario="量化网关的 TOML 配置，委托队列账号口令和数据库连接串都是明文，TLS 私钥路径也写在里面",
          planted=[P("credential", "Mq#Qapi2026", "order_queue.password", "委托队列 qapi_mq 口令"),
                   P("connection_string", obj["db"]["dsn"], "db.dsn"), P("account", "qapi_mq", "order_queue.user")],
          risks=["plaintext_credential"], features=["key_path_config"])
    # 5 xml：监管报送数据源
    rel = "监管报送/jgbs-etl/conf/datasource.xml"
    root = ("datasources", {}, [("datasource", {"name": "jzjyhis", "driver": "oracle.jdbc.OracleDriver"},
                                  [("url", {}, "jdbc:oracle:thin:@//10.51.10.11:1521/JZJYHIS"),
                                   ("username", {}, S["report"]["admin"]), ("password", {}, S["report"]["pw"])]),
                                 ("datasource", {"name": "jgbs", "driver": "oracle.jdbc.OracleDriver"},
                                  [("url", {}, "jdbc:oracle:thin:@//10.51.40.62:1521/JGBS"),
                                   ("username", {}, S["report"]["admin"]), ("password", {}, S["report"]["pw"])])])
    c.add(rel, T.write_xml(root), fmt="xml",
          scenario="鹭汀数据实施的监管报送 ETL 数据源配置，历史库与报送库共用同一个 ETL 账号口令",
          planted=[P("credential", S["report"]["pw"], "datasource/password"), P("account", S["report"]["admin"], "datasource/username"),
                   P("ip", "10.51.40.62", "jgbs url")],
          risks=["plaintext_credential", "password_reuse"], features=[])
    # 6 web.config CRLF：投行底稿
    rel = "投行底稿/ibwp-web/web.config"
    cs = "Data Source=10.51.40.82;Initial Catalog=IBWP;User ID=%s;Password=%s;" % (S["dg"]["admin"], S["dg"]["pw"])
    root = ("configuration", {}, [("connectionStrings", {}, [("add", {"name": "IBWP", "connectionString": cs,
                                                                     "providerName": "System.Data.SqlClient"}, None)]),
                                  ("appSettings", {}, [("add", {"key": "FileStore",
                                                                "value": "\\\\fs01.corp.chengguan-sec.example\\ibwp$\\"}, None)])])
    c.add(rel, T.write_xml(root, crlf=True, ext="config"), fmt="xml",
          scenario="投行底稿管理系统 IIS 站点的 web.config，用 sa 级账号 ibwp_sa 连接 SQL Server，底稿文件放在隐藏共享",
          planted=[P("connection_string", cs, "connectionStrings/add"), P("credential", S["dg"]["pw"], "connectionString"),
                   P("account", S["dg"]["admin"], "connectionString User ID"),
                   P("url", "\\\\fs01.corp.chengguan-sec.example\\ibwp$\\", "appSettings FileStore")],
          risks=["plaintext_credential", "password_reuse", "privileged_account_exposure", "external_reference_honeytoken"],
          features=["unc_path"])
    # 7 ini GBK：柜台终端
    rel = "营业部/柜台终端/GuiTai.ini"
    sec = [("服务器", [("主站", "10.51.10.12:7001"), ("备站", "10.51.80.12:7001")]),
           ("登录", [("柜员号", "guitai"), ("密码", "Gt123456"), ("自动登录", "1")]),
           ("打印", [("凭证打印机", "OKI-5860"), ("份数", "2")])]
    c.add(rel, T.write_ini(sec, comments=["营业部柜台交易终端配置（旧柜台客户端）"], encoding="gbk"), fmt="ini",
          scenario="营业部柜台交易客户端的 GuiTai.ini（GBK），柜员共用账号开着自动登录，口令是简单数字组合",
          planted=[P("credential", "Gt123456", "[登录] 密码"), P("account", "guitai", "[登录] 柜员号"),
                   P("ip", "10.51.80.12", "[服务器] 备站")],
          risks=["default_or_weak_password", "plaintext_credential", "password_reuse"], features=["non_utf8_encoding"])
    # 8 cfg：存管前置
    rel = "三方存管/cg-front/bank_link.cfg"
    sec = [("lcb", [("host", ctx.BANKS[0]["front"]), ("port", "9010"), ("teller", S["cg"]["admin"]),
                    ("password", S["cg"]["pw"])]),
           ("lzb", [("host", ctx.BANKS[1]["front"]), ("port", "7002"), ("teller", S["cg"]["admin"]),
                    ("password", S["cg"]["pw"])])]
    c.add(rel, T.write_ini(sec, comment_prefix="#", crlf=False, ext="cfg"), fmt="cfg",
          scenario="三方存管前置机连接两家存管银行的链路配置，两家银行用同一套前置柜员口令",
          planted=[P("credential", S["cg"]["pw"], "[lcb] password"), P("ip", ctx.BANKS[0]["front"], "[lcb] host"),
                   P("account", S["cg"]["admin"], "[lcb] teller")],
          risks=["plaintext_credential", "password_reuse"], features=["key_path_config"])
    # 9 my.cnf：报盘流水库
    rel = "报盘网关/bp-db/my.cnf"
    art = T.write_conf([], sep="=",
                       sections=[("client", [("host", "10.51.30.12"), ("user", "bp_dba"), ("password", "BpDba#Mysql24")]),
                                 ("mysqld", [("bind-address", "10.51.30.12"), ("port", "3306"), ("binlog_format", "ROW"),
                                             ("server-id", "3012")])],
                       comments=["报盘流水库 /etc/my.cnf，client 节给巡检脚本免密用"], ext="cnf")
    c.add(rel, art, fmt="cfg",
          scenario="报盘流水库 MySQL 的 my.cnf，为巡检脚本免输口令在 client 节写了 DBA 账号口令",
          planted=[P("credential", "BpDba#Mysql24", "[client] password"), P("account", "bp_dba", "[client] user"),
                   P("ip", "10.51.30.12", "[client] host")],
          risks=["plaintext_credential", "privileged_account_exposure"], features=["key_path_config"])
    # 10 conf：chrony / 时钟
    rel = "交易系统/ntp/chrony.conf"
    art = T.write_conf([("server", "10.51.50.5 iburst prefer"), ("server", "10.51.50.6 iburst"),
                        ("server", "ntp1.%s iburst" % D), ("allow", ctx.NET["core"]), ("allow", ctx.NET["offer"]),
                        ("makestep", "0.1 3")], sep=" ", comments=["交易核心区与报盘区时钟同步，监管要求偏差小于 1 毫秒"])
    c.add(rel, art, fmt="conf",
          scenario="交易核心区服务器的 chrony 时钟同步配置，报盘时间戳偏差监管要求严格，由沈若溪统一下发",
          planted=[P("ip", "10.51.50.5", "server"), P("host", "ntp1.%s" % D, "server"), P("cidr", ctx.NET["offer"], "allow")],
          risks=[], features=[])
    # 11 properties：OTC
    rel = "OTC柜台/otc-service/application.properties"
    props = [("spring.datasource.url", "jdbc:postgresql://10.51.40.22:5432/otcdb"),
             ("spring.datasource.username", S["otc"]["admin"]), ("spring.datasource.password", S["otc"]["pw"]),
             ("otc.ta.endpoint", "https://ta.hengshuo-fintech.example/api/v2"), ("otc.ta.appsecret", "ta-otc-9c41e7d2b8a35f06")]
    body = "# OTC 柜台服务配置（鸣栈信息交付）\n" + "".join("%s=%s\n" % kv for kv in props)
    art = T.write_text(body, ext="properties", marker_prefix="# ")
    c.add(rel, art, fmt="properties",
          scenario="OTC 柜台服务的 Spring properties，鸣栈信息交付时连 TA 系统的应用密钥一起写进了配置",
          planted=[P("credential", S["otc"]["pw"], "spring.datasource.password"),
                   P("credential", "ta-otc-9c41e7d2b8a35f06", "otc.ta.appsecret", "TA 接口应用密钥"),
                   P("url", "https://ta.hengshuo-fintech.example/api/v2", "otc.ta.endpoint")],
          risks=["plaintext_credential", "password_reuse"], features=["key_path_config"])
    # 12 env：适当性系统
    rel = "适当性管理/sdx-api/.env"
    tak, tsk = ids.tencent_keys(c.rng(rel))
    art = T.write_env([("SDX_DB_URL", "mysql://%s:%s@10.51.40.72:3306/sdx" % (S["sdx"]["admin"], S["sdx"]["pw"])),
                       ("OCR_SECRET_ID", tak), ("OCR_SECRET_KEY", tsk), ("ORG_NAME", "澄观证券")],
                      comments=["适当性系统 API 环境变量，证件 OCR 走云服务"])
    c.add(rel, art, fmt="env",
          scenario="客户适当性管理系统 API 的 .env，开户证件 OCR 云服务密钥和库口令都在里面",
          planted=[P("connection_string", "mysql://%s:%s@10.51.40.72:3306/sdx" % (S["sdx"]["admin"], S["sdx"]["pw"]), "SDX_DB_URL"),
                   P("access_key", tak, "OCR_SECRET_ID"), P("access_key", tsk, "OCR_SECRET_KEY")],
          risks=["plaintext_credential"], features=["key_path_config"])
    # 13 conf CRLF：IPMI 批量
    rel = "托管机房/IPMI批量巡检/ipmi-hosts.conf"
    pairs = []
    for k in range(1, 7):
        pairs += [("kvm%02d.ip" % k, "10.51.60.%d" % (200 + k)), ("kvm%02d.user" % k, "admin"), ("kvm%02d.pass" % k, ctx.PW["kvm"])]
    art = T.write_conf(pairs, sep="=", crlf=True, comments=["东港托管机房 IPMI 巡检工具导出，2026-03"])
    c.add(rel, art, fmt="conf",
          scenario="庞朗用 Windows 版 IPMI 巡检工具导出的托管机房 6 台服务器带外管理清单（CRLF），全部是出厂口令",
          planted=[P("credential", ctx.PW["kvm"], "kvm01.pass 等"), P("ip", "10.51.60.201", "kvm01.ip")],
          risks=["default_or_weak_password", "password_reuse", "plaintext_credential"], features=[])
    # plist
    rel = "掌上澄观App/ios/CgSecConfig.plist"
    obj = {"APIBaseURL": "https://api.%s" % D, "UATAccount": "uat_app01", "UATPassword": "Uat#App0920",
           "QuoteWS": "wss://hq.%s/ws" % D, "BuildNumber": 518}
    c.add(rel, write_plist(obj), fmt="plist",
          scenario="掌上澄观 iOS 端 518 号构建的配置字典，行情 WebSocket 指向生产，却还带着营业部演示用的 UAT 资金账号和口令",
          planted=[P("credential", "Uat#App0920", "UATPassword"), P("account", "uat_app01", "UATAccount"),
                   P("url", "wss://hq.%s/ws" % D, "QuoteWS")],
          risks=["plaintext_credential", "password_reuse"], features=[])
