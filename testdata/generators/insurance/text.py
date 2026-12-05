"""纯文本、表格文本、日志与配置文件。"""
from __future__ import annotations

import datetime as _dt

from fmtkit import ids
from fmtkit import textfmt as T
from fmtkit.opsfmt import write_plist

from ._util import MARK, P, dt  # noqa: F401


def build(c, ctx):
    _claim_duty_gbk(c, ctx)
    _ad_export_utf16(c, ctx)
    _dmp_extract_md(c, ctx)
    _ext_router_rst(c, ctx)
    _zhanye_deploy_adoc(c, ctx)
    _hosts_noext(c, ctx)
    _outbound_list_csv(c, ctx)
    _vpn_audit_csv(c, ctx)
    _cashflow_fields_tsv(c, ctx)
    _eod_batch_log(c, ctx)
    _vpn_log(c, ctx)
    _fw_log(c, ctx)
    _bfep_trade_log(c, ctx)
    _reins_errorlog(c, ctx)
    _zhanye_access_log(c, ctx)
    _configs(c, ctx)


# ---------------------------------------------------------------------- 文档类文本
def _claim_duty_gbk(c, ctx):
    rel = "理赔部/理赔值班交接记录（2026-10-08夜班）.txt"
    M, I_ = ctx.SYS["med"], ctx.SYS["image"]
    text = "\n".join([
        "恒岳人寿理赔部 值班交接记录",
        "日期：2026-10-08 夜班（18:00-次日 08:30）  交班：甘小雨  接班：祁峰",
        "",
        "一、案件情况",
        "  国庆节后首个工作日报案量 612 件，其中医疗直连推送 188 件，已自动预立案 171 件，17 件因未匹配保单待人工核对。",
        "  重疾案件 CL2026100800233 被保险人投保 63 天即确诊，系统已转谭沐阳调查，调查函明天上午发出。",
        "  身故案件 CL2026100700091 受益人对受益比例有异议，客服工单 CS261004412 已转理赔部，明日 10 点电话沟通。",
        "",
        "二、系统情况",
        "  21:40 医疗直连前置 %s 推送延迟约 4 分钟，博衍医疗樊雨桐远程查看后恢复，原因为医院集成平台重启。" % M["host"],
        "  22:15 理赔影像系统批量上传卡顿，夏婉清登录影像库排查，临时用的是 %s 账号，口令 %s（她说节后统一改）。"
        % (I_["admin"], I_["pw"]),
        "  23:30 核心日终批处理开始，理赔模块 00:40 完成。",
        "",
        "三、注意事项",
        "  1. 直连案件预立案后 24 小时内必须完成初审，超时会在监控大屏变红。",
        "  2. 医院纸质材料抽查本周轮到符晓，样本 30 件，清单在理赔部共享目录。",
        "  3. 夜间理赔咨询转接电话 0573-88216388。",
        "",
        "交班人：甘小雨    接班人：祁峰",
    ])
    art = T.write_text(text, encoding="gbk", crlf=True)
    c.add(rel, art, fmt="txt",
          scenario="理赔部理赔审核员甘小雨 10 月 8 日国庆后首个夜班结束时写的交接记录（记事本另存为 ANSI），记了影像库排查用的口令",
          planted=[P("credential", I_["pw"], "二、系统情况 22:15", "理赔影像库 img_admin 口令"),
                   P("account", I_["admin"], "二、系统情况 22:15"), P("host", M["host"], "二、系统情况 21:40"),
                   P("phone", "0573-88216388", "三、注意事项 第3条"), P("person", "甘小雨", "交班人"),
                   P("person", "祁峰", "接班人")],
          risks=["plaintext_credential", "privileged_account_exposure"], features=["non_utf8_encoding"])


def _ad_export_utf16(c, ctx):
    rel = "信息技术部/域账号导出（2026-04-30）.txt"
    lines = ["sAMAccountName\tdisplayName\tdepartment\tmail\tmobile\temployeeID\tmemberOf"]
    for s in ctx.STAFF:
        groups = "Domain Users"
        if s["dept"] == "信息技术部":
            groups = "Domain Admins;Domain Users"
        elif s["dept"] == "电销中心":
            groups = "Domain Users;GG-TSR-Seats"
        lines.append("\t".join([s["account"], s["name"], s["dept"], s["email"], s["mobile"], s["emp_id"], groups]))
    lines += ["svc_backup\t备份服务账号\t信息技术部\t\t\t\tBackup Operators",
              "svc_dmp_etl\t数据中台抽数\t信息技术部\t\t\t\tDomain Users;GG-HYCORE-Read"]
    art = T.write_text("\n".join(lines), encoding="utf-16", bom=True, crlf=True)
    pl = []
    for s in ctx.STAFF[:12]:
        pl += [P("account", s["account"], "导出行"), P("email", s["email"], "导出行"), P("phone", s["mobile"], "导出行")]
    # 信息技术部 9 个账号都在 Domain Admins 组里：这就是高权限账号暴露的依据
    pl += [P("account", "Domain Admins", "memberOf 列（信息技术部账号）", "域管理员组"),
           P("account", "svc_backup", "导出行（备份服务账号，Backup Operators）"), P("person", "宋景川", "导出行 displayName")]
    c.add(rel, art, fmt="txt",
          scenario="4 月底离职账号清理前，杭晓蕾用 Export-Csv 默认的 Unicode 编码导出的 AD 用户清单，字段含手机号、工号和所属组，"
                   "信息技术部 9 个账号都带 Domain Admins 成员身份",
          planted=pl, risks=["bulk_pii_exposure", "privileged_account_exposure"], features=["non_utf8_encoding"])


def _dmp_extract_md(c, ctx):
    rel = "数据中台/核心库抽数作业部署说明.md"
    S, Dm = ctx.SYS["core"], ctx.SYS["dmp"]
    jdbc = "jdbc:oracle:thin:%s/%s@%s:1521/HYCORE" % (S["admin"], S["pw"], S["db_ip"])
    blocks = [
        ("p", "数据中台每日 01:30 从核心业务系统库 HYCORE 抽取保单、保全、理赔、收付费四个主题的增量数据，落地到 Hive ODS 层，"
              "供精算平台、反洗钱监测和反欺诈平台使用。抽数作业运行在 %s（%s）。" % (Dm["host"], Dm["ip"])),
        ("h2", "一、数据源"),
        ("table", ["数据源", "地址", "账号", "说明"],
         [["核心库 HYCORE", "%s:1521" % S["db_ip"], S["admin"], "7 月 18 日切换后的主库（%s）" % S["db_host"]],
          ["核心旧库（只读）", "%s:1521" % S["db_old_ip"], S["admin"], "切换前主库 %s，补抽 6 月前数据，9 月底下线" % S["db_old_host"]],
          ["代理人库 agentdb", "%s:3306" % ctx.SYS["agent"]["ip"], ctx.SYS["agent"]["admin"], "佣金与职级"]]),
        ("h2", "二、连接配置"),
        ("p", "DataX 任务统一使用下面的连接串（2026-07-18 库切换后更新，与核心批处理共用账号）："),
        ("code", jdbc, "text"),
        ("h2", "三、脱敏规则"),
        ("ul", ["证件号码保留前 6 位与后 4 位，中间用 * 替代",
                "手机号保留前 3 位与后 4 位", "银行卡号只保留后 4 位",
                "健康告知与理赔诊断字段只进入 ODS 加密分区，DWD 层不落地"]),
        ("h2", "四、运维"),
        ("ul", ["抽数失败时 DataX 会发邮件到 dmp-alert@%s" % ctx.D,
                "Hive ODS 分区保留 400 天", "负责人：秦朗 %s" % ctx.person("秦朗")["mobile"]]),
    ]
    art = T.write_md(blocks, title="核心库抽数作业部署说明")
    c.add(rel, art, fmt="md",
          scenario="数据库管理员秦朗 7 月保全升级后更新的数据中台抽数作业 README（内部 Git 仓库），直接贴了带口令的核心库连接串",
          planted=[P("connection_string", jdbc, "二、连接配置 代码块"),
                   P("credential", S["pw"], "二、连接配置 连接串", "核心库 core_app 口令"),
                   P("ip", S["db_ip"], "一、数据源 表格"), P("ip", S["db_old_ip"], "一、数据源 表格（旧库）"),
                   P("host", S["db_host"], "一、数据源 表格"), P("host", S["db_old_host"], "一、数据源 表格"),
                   P("email", "dmp-alert@" + ctx.D, "四、运维"), P("phone", ctx.person("秦朗")["mobile"], "四、运维"),
                   P("host", Dm["host"], "正文"), P("account", S["admin"], "二、连接配置")],
          risks=["plaintext_credential", "privileged_account_exposure"], features=[])


def _ext_router_rst(c, ctx):
    rel = "信息技术部/运维手册/外联路由器日常巡检手册.rst"
    R = ctx.DEVICES["ext_rtr"]
    B = ctx.PARTNERS
    blocks = [
        ("p", "本手册适用于外联前置区的外联路由器 %s（%s，银行专线侧 %s），由网络安全工程师戚文博负责日常巡检，"
              "银保部蓝天佑在银行侧故障时配合。" % (R["name"], R["ip"], R["wan"])),
        ("h2", "登录"),
        ("p", "从运维堡垒机发起 SSH，Telnet 已关闭："),
        ("code", "ssh netops@%s\n# 口令：%s\nenable\n# enable 口令：%s" % (R["ip"], ctx.PW["net"], "Ext#En2023"), "text"),
        ("h2", "巡检命令"),
        ("ol", ["show ip interface brief", "show ip bgp summary", "show ip route 198.51.100.64 255.255.255.224 longer",
                "show logging | include LINEPROTO", "show snmp community"]),
        ("h2", "判断标准"),
        ("table", ["项目", "正常", "异常处理"],
         [["澜川银行专线", "%s 可达，时延小于 8 ms" % B["lcbank"]["peer"], "联系银行网络中心并通知银保部"],
          ["江州农商银行专线", "%s 可达" % B["jzrcb"]["peer"], "8 月新接入，故障先查双线路切换"],
          ["医院专线", "%s 可达" % B["hospital"]["peer"], "联系博衍医疗"],
          ["SNMP", "只允许网管 10.41.50.30", "删除 public"]]),
    ]
    art = T.write_rst(blocks, title="外联路由器日常巡检手册")
    c.add(rel, art, fmt="rst",
          scenario="外联路由器巡检手册的 Sphinx 源文件，戚文博把登录步骤写得很细，netops 本地账号口令和 enable 口令都在里面",
          planted=[P("credential", ctx.PW["net"], "登录 代码块", "外联路由器 netops 口令"),
                   P("credential", "Ext#En2023", "登录 代码块", "外联路由器 enable 口令"),
                   P("ip", R["ip"], "正文"), P("ip", R["wan"], "正文"), P("account", "netops", "登录 代码块"),
                   P("ip", B["jzrcb"]["peer"], "判断标准表")],
          risks=["plaintext_credential", "default_or_weak_password", "privileged_account_exposure"], features=[])


def _zhanye_deploy_adoc(c, ctx):
    rel = "展业App/展业App后端部署手册.adoc"
    S = ctx.SYS["zhanye"]
    cfg = ("spring:\n  datasource:\n    url: jdbc:mysql://10.41.20.27:3306/zhanye?useSSL=false&serverTimezone=Asia/Shanghai\n"
           "    username: %s\n    password: %s\n"
           "zhanye:\n  core-api: http://%s:7001/hycore/api/proposal\n  face-verify-timeout-ms: 8000\n"
           % (S["admin"], S["pw"], ctx.SYS["core"]["ip"]))
    blocks = [
        ("p", "恒岳展业 App 后端（%s）承接代理人移动展业的三条链路：电子投保单录入与试算、投保人人脸核身、"
              "投保单提交到核心业务系统核保。两台应用节点挂在渠道应用区的 Nginx 后面，库在 zy-db01。"
         % S["host"]),
        ("h2", "外部依赖"),
        ("table", ["依赖", "地址或说明", "超时"],
         [["核心系统投保接口", "%s:7001/hycore/api/proposal" % ctx.SYS["core"]["ip"], "15 秒"],
          ["人脸核身服务", "公有云接口，密钥见 appsettings 与配置中心", "8 秒"],
          ["投保影像上传", "理赔影像系统新契约目录", "30 秒"]]),
        ("h2", "生产配置（application-prod.yml 摘录）"),
        ("code", cfg, "yaml"),
        ("h2", "节点"),
        ("table", ["节点", "地址", "用途"], [["zy-app01", "10.41.20.25", "应用（灰度先发）"],
                                         ["zy-app02", "10.41.20.26", "应用"], ["zy-db01", "10.41.20.27", "MySQL 主库"]]),
        ("h2", "灰度发布"),
        ("ol", ["在发布工单里写明本次涉及的险种（如重疾险投保页改版），经个险事业部渠道支持确认后再排期",
                "Nginx upstream 中先把 zy-app01 标为 down，替换 jar 并启动，用测试代理人工号走一遍投保试算与人脸核身",
                "zy-app01 恢复流量观察 30 分钟，投保单提交成功率不低于前一日同时段，再按同样步骤发 zy-app02",
                "回滚：保留上一版 jar 于 /opt/zhanye/release/prev，替换后重启即可，数据库变更脚本须附回滚语句"]),
        ("p", "每月最后三个自然日和开门红冲刺期是出单高峰，任何发布顺延。发布负责人：闵浩然（%s），云帆驻场配合。"
         % ctx.person("闵浩然")["email"]),
    ]
    art = T.write_adoc(blocks, title="恒岳展业 App 后端部署手册", author="闵浩然")
    c.add(rel, art, fmt="adoc",
          scenario="闵浩然写给云帆驻场的展业后端发布手册，交代投保、人脸核身、核保三条链路和灰度步骤，生产 yml 连同库口令原样摘录在里面",
          planted=[P("credential", S["pw"], "生产配置 代码块", "展业 App 数据库口令"), P("account", S["admin"], "生产配置 代码块"),
                   P("ip", "10.41.20.27", "节点表"), P("ip", ctx.SYS["core"]["ip"], "外部依赖表"),
                   P("email", ctx.person("闵浩然")["email"], "末段")],
          risks=["plaintext_credential", "privileged_account_exposure"], features=[])


def _hosts_noext(c, ctx):
    rel = "信息技术部/运维终端hosts/hosts"
    S = ctx.SYS
    lines = ["# 信息技术部运维终端 hosts（DNS 故障时应急使用）", "127.0.0.1       localhost", ""]
    for s in ctx.SYSTEMS:
        if "." in s["host"]:
            lines.append("%-15s %s" % (s["ip"], s["host"]))
        else:
            lines.append("%-15s %s %s.dc.hengyue-life.example" % (s["ip"], s["host"], s["host"]))
    lines += ["%-15s %s.dc.hengyue-life.example" % (S["core"]["db_ip"], S["core"]["db_host"]),
              "%-15s %s.dc.hengyue-life.example" % (S["core"]["db_old_ip"], S["core"]["db_old_host"]),
              "%-15s %s" % (ctx.DEVICES["vpn"]["ip"], ctx.DEVICES["vpn"]["host"]),
              "%-15s hy-rec01.corp.hengyue-life.example" % "10.41.60.20"]
    art = T.write_noext("\n".join(lines) + "\n")
    c.add(rel, art, fmt="noext",
          scenario="3 月内网 DNS 宕机时，万子豪为恢复柜面访问在运维终端 hosts 里手工绑定了核心、影像、银保通等系统地址，事后没有撤回",
          planted=[P("host", S["core"]["host"], "hosts"), P("ip", S["core"]["ip"], "hosts"), P("host", S["ad"]["host"], "hosts"),
                   P("ip", S["bank"]["ip"], "hosts"), P("domain", "dc.hengyue-life.example", "hosts"),
                   P("host", S["core"]["db_host"] + ".dc.hengyue-life.example", "hosts"),
                   P("ip", S["core"]["db_old_ip"], "hosts（当时的主库）")],
          # hosts 文件只是本机的名称解析表，没有任何会在打开时访问外部的引用
          risks=[], features=[])


def _outbound_list_csv(c, ctx):
    rel = "电销中心/2026年11月外呼名单（数据中台出数）.csv"
    rng = c.rng(rel)
    tags = ["存量客户-保单满期", "存量客户-医疗险续保", "银保客户-年金加保", "官网留资", "活动留资"]
    rows = []
    for k in range(620):
        nm = ids.person_name(rng)
        mob = ids.mobile(rng)
        age = 25 + rng.randrange(36)
        rows.append(["TSR2611%05d" % k, nm, mob, "男" if k % 2 else "女", age, tags[k % len(tags)],
                     ctx.PRODUCTS[(k * 3) % len(ctx.PRODUCTS)][1], "tsr%04d" % (1001 + k % 60)])
    art = T.write_csv(rows, header=["名单编号", "客户姓名", "手机号", "性别", "年龄", "名单来源", "推荐产品", "分配坐席"],
                      encoding="gbk")
    pl = []
    for r in rows[:12]:
        pl += [P("person", r[1], "数据行"), P("phone", r[2], "数据行")]
    c.add(rel, art, fmt="csv",
          scenario="电销中心坐席班长阙敏 10 月底从数据中台取出、准备导入声远智能外呼平台的 11 月外呼名单（Excel 另存为 CSV，GBK）",
          planted=pl, risks=["bulk_pii_exposure"], features=["large_table", "non_utf8_encoding"])


def _vpn_audit_csv(c, ctx):
    rel = "信息技术部/SSL VPN登录审计导出（2026-07）.csv"
    rng = c.rng(rel)
    users = ["yf-kemy", "yf-ops01", "by-fanyt", "sy-pangrx", "xd-haoqm", "qi.wenbo", "xia.wanqing"]
    macs = {u: ids.mac_address(rng) for u in users}
    rows = []
    t = _dt.datetime(2026, 7, 1, 7, 30)
    for k in range(96):
        t += _dt.timedelta(minutes=rng.randrange(20, 240))
        u = users[rng.randrange(len(users))]
        src = ids.doc_ip(rng)
        ok = rng.random() > 0.12
        rows.append([t.strftime("%Y-%m-%d %H:%M:%S"), u, src, "10.41.200.%d" % (10 + k % 90) if ok else "",
                     macs[u], "成功" if ok else "失败：口令错误", rng.randrange(1, 300) if ok else 0])
    art = T.write_csv(rows, header=["时间", "账号", "来源地址", "分配地址", "终端 MAC", "结果", "时长（分钟）"])
    c.add(rel, art, fmt="csv",
          scenario="戚文博为 7 月保全升级期间外包远程运维复盘导出的 VPN 登录审计，用来核对云帆驻场是否共用账号",
          planted=[P("account", u, "账号列") for u in users[:4]] + [P("ip", rows[0][2], "首行来源地址"),
                                                                   P("ip", next(r[3] for r in rows if r[3]), "分配地址列")] +
                  [P("mac", macs[u], "终端 MAC 列（%s）" % u) for u in users[:4]],
          # 账号列里是外包人员的 VPN 账号和两名员工的个人账号，没有管理员账号
          risks=[], features=[])


def _cashflow_fields_tsv(c, ctx):
    """精算平台保单级现金流字段字典：30 个保单级基础字段 + 10 个现金流 / 概率项目 × 预测期 t=0..14，共 180 个字段。
    类型、精度、单位、样例值与字段含义一致；适用范围按险种 / 责任给出；预测期字段名带 _tNN 后缀。"""
    rel = "精算部/保单级现金流数据字段导出.tsv"
    rng = c.rng(rel)
    header = ["字段名", "说明", "类型", "单位", "样例值", "取数口径", "适用范围"]
    base = [
        ("policy_no", "保单号", "VARCHAR2(20)", "", ctx.policy_no(2026, 9, 131), "t_policy.policy_no", "全部险种"),
        ("product_code", "险种代码", "VARCHAR2(8)", "", "HY-WL01", "t_product.product_code", "全部险种"),
        ("plan_code", "责任代码", "VARCHAR2(8)", "", "D01", "t_plan.plan_code", "全部险种"),
        ("issue_date", "生效日", "DATE", "", "2026-09-01", "t_policy.issue_date", "全部险种"),
        ("policy_status", "保单状态", "VARCHAR2(12)", "", "INFORCE", "t_policy.status", "全部险种"),
        ("channel_code", "销售渠道", "VARCHAR2(8)", "", "AGT", "t_policy.channel_code（AGT 个险 / BAN 银保 / TEL 电销）", "全部险种"),
        ("pay_freq", "缴费频率", "CHAR(1)", "", "A", "t_pay.pay_freq（A 年 / H 半年 / Q 季 / M 月）", "全部险种"),
        ("pay_years", "缴费年期", "NUMBER(3)", "年", "20", "t_pay.pay_years（趸交为 1）", "全部险种"),
        ("assured_age", "投保年龄", "NUMBER(3)", "周岁", "35", "t_policy.assured_age", "全部险种"),
        ("insured_gender", "被保险人性别", "CHAR(1)", "", "M", "t_policy.insured_gender", "全部险种"),
        ("occupation_class", "职业等级", "NUMBER(1)", "类", "2", "t_policy.occupation_class", "意外险、医疗险"),
        ("sum_assured", "基本保额", "NUMBER(18,2)", "元", "300000.00", "t_plan.sum_assured", "寿险、重疾、意外"),
        ("annual_prem", "年缴保费", "NUMBER(16,2)", "元", "13100.00", "t_pay.annual_prem", "全部险种"),
        ("modal_prem", "每期保费", "NUMBER(16,2)", "元", "13100.00", "t_pay.modal_prem", "全部险种"),
        ("prem_paid", "累计已缴保费", "NUMBER(18,2)", "元", "39300.00", "t_pay.prem_paid", "全部险种"),
        ("paid_to_date", "已缴至日期", "DATE", "", "2027-09-01", "t_pay.paid_to_date", "长期险"),
        ("loan_balance", "保单借款余额", "NUMBER(18,2)", "元", "0.00", "t_loan.balance", "具有现金价值的险种"),
        ("cash_value", "评估日现价", "NUMBER(18,2)", "元", "28762.35", "t_sv.cash_value", "长期寿险、重疾"),
        ("account_value", "万能账户价值", "NUMBER(18,2)", "元", "51230.88", "t_ul.account_value", "万能型"),
        ("dividend_accrued", "累计红利", "NUMBER(18,2)", "元", "1240.56", "t_div.accrued", "分红型"),
        ("waiting_flag", "是否仍在等待期", "CHAR(1)", "", "N", "t_policy.waiting_flag", "重疾、医疗"),
        ("smoker_flag", "是否吸烟", "CHAR(1)", "", "N", "t_policy.smoker_flag", "寿险、重疾"),
        ("uwh_result", "核保结论", "VARCHAR2(8)", "", "STD", "t_uw.result（STD 标准体 / SUB 次标体）", "全部险种"),
        ("reins_flag", "是否分保", "CHAR(1)", "", "Y", "t_reins.flag", "全部险种"),
        ("reins_share", "成数分保比例", "NUMBER(7,6)", "", "0.300000", "t_reins.quota_share", "分保保单"),
        ("grp_cdai", "CDAI 分组代码", "VARCHAR2(16)", "", "D01-M-35-20", "t_model.grp_cdai", "全部险种"),
        ("grp_lapse", "退保率分组代码", "VARCHAR2(16)", "", "L03-AGT-20", "t_model.grp_lapse", "长期险"),
        ("grp_mort", "死亡率分组代码", "VARCHAR2(16)", "", "Q03-M-N", "t_model.grp_mort", "寿险、重疾"),
        ("attained_age", "评估日到达年龄", "NUMBER(3)", "周岁", "35", "计算列：assured_age + 评估日所在保单年度 − 1", "全部险种"),
        ("proj_years", "剩余预测年数", "NUMBER(3)", "年", "56", "计算列：满期年龄 90 − 到达年龄", "长期险"),
    ]
    # 预测期项目：(字段前缀, 说明, 类型, 单位, 第 t 年样例值的生成函数, 适用范围)
    series = [
        ("prob_inforce", "有效保单概率（年初仍在保）", "NUMBER(10,8)", "", lambda t: round(0.9821 * 0.958 ** t, 8), "全部险种"),
        ("lapse_rate", "退保率假设", "NUMBER(8,6)", "", lambda t: round(0.035 if t < 5 else max(0.012, 0.035 - 0.004 * (t - 4)), 6),
         "长期险"),
        ("qx", "死亡率（经验 / 行业加权）", "NUMBER(10,8)", "", lambda t: round(0.00121 * 1.082 ** t, 8), "寿险、重疾"),
        ("ci_incid", "重疾发生率", "NUMBER(10,8)", "", lambda t: round(0.00184 * 1.090 ** t, 8), "重疾"),
        ("cf_prem", "保费收入", "NUMBER(18,2)", "元", lambda t: 13100.00 if t < 20 else 0.0, "缴费期内"),
        ("cf_commission", "佣金及手续费支出", "NUMBER(18,2)", "元", lambda t: 3930.00 if t == 0 else (655.00 if t < 9 else 0.0),
         "缴费期内"),
        ("cf_maint", "维持费用", "NUMBER(18,2)", "元", lambda t: 262.00, "全部险种"),
        ("cf_claim", "保险金给付", "NUMBER(18,2)", "元", lambda t: round(312.45 * 1.078 ** t, 2), "寿险、重疾、意外、医疗"),
        ("cf_surrender", "退保给付", "NUMBER(18,2)", "元", lambda t: round(846.10 * 0.928 ** t, 2), "长期险"),
        ("cf_survival", "生存金 / 满期金", "NUMBER(18,2)", "元", lambda t: 0.00, "年金、两全（终身寿样例为 0）"),
    ]
    rows = [list(r) for r in base]
    for prefix, desc, typ, unit, sample, scope in series:
        for t in range(15):
            rows.append(["%s_t%02d" % (prefix, t), "%s（第 %d 年，t=%d）" % (desc, t + 1, t), typ, unit,
                         ("%.2f" % sample(t)) if typ == "NUMBER(18,2)" else str(sample(t)),
                         "f_cashflow.%s_t%02d" % (prefix, t), scope])
    assert len(rows) == 180, len(rows)
    head = ["# 导出自 %s / actdb，导出账号 %s，导出人 冷雪，2026-04-10" % (ctx.SYS["actuary"]["host"], ctx.SYS["actuary"]["admin"]),
            "# 用途：偿二代二期保单级现金流模型输入（评估日 2026-06-30，预测期 t=0..14，t=0 为评估日后第一个保单年度）；共 180 个字段"]
    art = T.write_tsv(rows, header=header)
    art = T.write_text("\n".join(head) + "\n" + art.data.decode("utf-8").split("\n", 1)[1], ext="tsv")
    c.add(rel, art, fmt="tsv",
          scenario="精算分析师冷雪 4 月为偿二代模型升级从精算平台导出的 180 个保单级现金流字段清单（30 个基础字段 + 10 个项目 × 15 年预测期），"
                   "文件头记了导出账号",
          planted=[P("account", ctx.SYS["actuary"]["admin"], "文件头注释", "精算平台导出账号（只有账号名）"),
                   P("host", ctx.SYS["actuary"]["host"], "文件头注释"),
                   P("person", "冷雪", "文件头注释")],
          # 只有字段字典和文件头里的导出账号名，没有口令、没有客户数据
          risks=[], features=[])


# ---------------------------------------------------------------------- 日志
def _walk(rng, start, n, lo, hi):
    t = start
    for _ in range(n):
        t = t + _dt.timedelta(seconds=rng.randrange(lo, hi))
        yield t


def _eod_batch_log(c, ctx):
    """核心日终批处理日志（2026-07-18 晚，保全模块升级当晚）。
    按真实作业顺序写：切日 → 保全批单生效 → 保单状态迁移 → 续期应收生成 → 收付费对账 → 日终记账 → 试算平衡 →
    保全对账文件 → 影像索引同步 → 记账汇总与财务接口 → 报送抽数 → 报表刷新 → 数据库备份 → 清理 → 日终校验。
    每个步骤内的“累计”等于本步骤已处理数之和；告警按步骤各自的业务异常写。"""
    rel = "日志/core-batch/eod_20260718.log"
    rng = c.rng(rel)
    S = ctx.SYS["core"]
    recs = []

    def at(h, m, s):
        return _dt.datetime(2026, 7, 18 if h >= 23 else 19, h, m, s)

    def pno():
        return ctx.policy_no(rng.randrange(2020, 2027), 1 + rng.randrange(12), 1000 + rng.randrange(98000))

    def job(start, minutes, source, label, chunks, warns, lo=120, hi=900):
        """一个作业：chunks 段处理记录（累计为本步骤已处理数之和）+ 业务告警，时间在 start 起 minutes 分钟内随机推进。"""
        t, total = start, 0
        span = int(minutes * 60)
        stamps = sorted(rng.randrange(span) for _ in range(chunks + len(warns)))
        wi = 0
        for i, sec in enumerate(stamps):
            t = start + _dt.timedelta(seconds=sec)
            if wi < len(warns) and i % 7 == 3:
                recs.append((t, "WARN", source, warns[wi]()))
                wi += 1
                continue
            n = rng.randrange(lo, hi)
            total += n
            recs.append((t, "INFO", "STEP", "%s：已处理 %d 笔，累计 %d 笔" % (label, n, total)))
        recs.append((t + _dt.timedelta(seconds=rng.randrange(2, 9)), "INFO", source, "%s：步骤完成，共 %d 笔，耗时 %d 秒"
                     % (label, total, int((t - start).total_seconds()))))
        return t

    recs.append((at(23, 30, 0), "INFO", "EOD", "日终批处理开始，批次 EOD20260718，节点 hy-core-batch01，版本 V7.3（保全模块升级后首个日终）"))
    recs.append((at(23, 30, 1), "DEBUG", "DB", "数据源 url=jdbc:oracle:thin:@%s:1521/HYCORE user=%s password=%s" % (S["db_ip"], S["admin"], S["pw"])))
    recs.append((at(23, 30, 3), "INFO", "EOD", "交易日切日：账务日期 2026-07-18 → 2026-07-19，日终窗口 23:30—02:00"))
    recs.append((at(23, 30, 5), "INFO", "CHK", "前置检查通过：在途批单 %d 笔，未对账收付费流水 %d 笔，影像队列空闲" % (417, 96)))
    t = job(at(23, 30, 10), 11, "POS", "保全批单生效", 38, [
        lambda: "POS 保全批单生效：保单 %s 减额交清批单重复，已跳过（升级前已知的遗留问题，补丁计划 8 月 6 日上线）" % pno(),
        lambda: "POS 保全批单生效：保单 %s 退保金额与现价表不一致，转运营中心人工复核" % pno(),
        lambda: "POS 保全批单生效：批单 %s 受理时间晚于日终切日，顺延至下一交易日" % ("PE202607%05d" % rng.randrange(10000, 99999)),
    ])
    t = job(t + _dt.timedelta(seconds=20), 8, "POLICY", "保单状态迁移", 30, [
        lambda: "POLICY 保单状态迁移：保单 %s 宽限期满 60 天，状态 失效，生成失效通知书" % pno(),
        lambda: "POLICY 保单状态迁移：保单 %s 复效申请未补缴利息，暂不恢复有效" % pno(),
    ])
    t = job(t + _dt.timedelta(seconds=15), 11, "RENEWAL", "续期应收生成", 36, [
        lambda: "RENEWAL 续期应收生成：保单 %s 扣款账户状态异常（E37 已销户），标记转催收" % pno(),
        lambda: "RENEWAL 续期应收生成：保单 %s 应缴日 2026-10-01 为节假日，顺延至 10 月 8 日" % pno(),
        lambda: "RENEWAL 续期应收生成：保单 %s 缴费方式与银行代码不匹配，跳过并通知运营中心" % pno(),
    ])
    recs.append((t + _dt.timedelta(seconds=12), "INFO", "RENEWAL", "续期应收生成：应缴明细已写入 renewal_due，澜川银行渠道 %d 笔、合计 %.2f 元；"
                 "扣款文件由 02:15 的 renewal_deduct 作业生成并经银保通前置送出" % (1863, 20341200.5)))
    t = job(t + _dt.timedelta(seconds=30), 6, "RECON", "收付费流水对账", 22, [
        lambda: "RECON 收付费流水对账：渠道 LCB 流水 %s 金额差异 0.01 元（尾差），已登记差异台账" % ("LCB20260718%05d" % rng.randrange(10000, 99999)),
        lambda: "RECON 收付费流水对账：柜面流水 %s 核心有、银行无，转运营中心核查" % ("TR20260718%05d" % rng.randrange(10000, 99999)),
    ])
    t = job(t + _dt.timedelta(seconds=25), 14, "GL", "日终记账", 40, [
        lambda: "GL 日终记账：ORA-00060 deadlock detected while waiting for resource，自动重试第 %d 次，成功" % (1 + rng.randrange(3)),
        lambda: "GL 日终记账：保单 %s 保费科目与批单科目方向相反，已记入待处理队列" % pno(),
    ])
    recs.append((t + _dt.timedelta(seconds=8), "INFO", "GL", "试算平衡：借方合计 %.2f，贷方合计 %.2f，差额 0.00，通过"
                 % (8763120455.18, 8763120455.18)))
    t = job(t + _dt.timedelta(seconds=40), 9, "RECON", "保全对账文件生成", 18, [
        lambda: "RECON 保全对账文件生成：营业部 滨湖二部 上传批单数 %d 与核心 %d 不一致，已写入差异明细" % (
            rng.randrange(80, 200), rng.randrange(80, 200)),
    ])
    t = job(t + _dt.timedelta(seconds=20), 16, "IMG", "影像索引同步", 26, [
        lambda: "IMG 影像索引同步：案件 %s 影像文件缺失（影像系统无对应 PDF），待补扫" % ("CL2026%07d" % rng.randrange(1000000, 9999999)),
        lambda: "IMG 影像索引同步：保单 %s 新契约影像 %d 页，OCR 结果为空，跳过索引" % (pno(), rng.randrange(2, 20)),
    ])
    # 00:58 影像索引同步完成后到 01:52 结束之间：记账汇总、财务与报送接口、报表刷新、数据库备份、清理、日终校验
    t = job(t + _dt.timedelta(seconds=30), 5, "GL", "日终记账汇总（科目余额表）", 12, [], lo=40, hi=220)
    recs.append((t + _dt.timedelta(seconds=6), "INFO", "GL", "生成财务接口文件 FI_GL_20260719.dat，%d 条科目余额记录，已放入 /bfep/finance/out/" % 3182))
    t = job(t + _dt.timedelta(seconds=60), 8, "DMP", "报送数据抽取（ODS 增量）", 16, [
        lambda: "DMP 报送数据抽取：表 t_claim_med 分区 %s 抽取 %d 行，耗时 %d 秒" % (
            "202607%d" % rng.randrange(10, 19), rng.randrange(20000, 90000), rng.randrange(20, 90)),
    ], lo=5, hi=40)
    recs.append((t + _dt.timedelta(seconds=10), "INFO", "DMP", "抽数完成：Hive ODS 分区 dt=2026-07-18 共 %d 张表，通知精算平台与反洗钱系统可取数" % 274))
    t = job(t + _dt.timedelta(seconds=45), 6, "RPT", "监管与内部报表刷新", 14, [], lo=8, hi=60)
    bk0 = t + _dt.timedelta(seconds=30)
    recs.append((bk0, "INFO", "BAK", "RMAN 增量备份开始：级别 1，目标 /recovery/HYCORE，保留 14 天"))
    recs.append((bk0 + _dt.timedelta(seconds=212), "INFO", "BAK", "备份通道 ORA_DISK_1：已完成 1 个备份集，%d MB，耗时 %d 秒"
                 % (6184, 212)))
    recs.append((bk0 + _dt.timedelta(seconds=1478), "INFO", "BAK", "归档日志备份：日志序列 %d—%d，%d 个备份集" % (
        rng.randrange(9000, 9900), rng.randrange(9901, 10500), rng.randrange(20, 60))))
    recs.append((bk0 + _dt.timedelta(seconds=1502), "INFO", "BAK", "RMAN 增量备份完成，总计 %d MB，耗时 25 分 2 秒" % 7310))
    recs.append((bk0 + _dt.timedelta(seconds=1535), "INFO", "BAK", "清理过期备份：删除 7 月 4 日备份集 %d 个，回收 %d MB" % (rng.randrange(3, 9), rng.randrange(5000, 9000))))
    t = bk0 + _dt.timedelta(seconds=1600)
    recs.append((t, "INFO", "EOD", "清理临时表：TMP_EOD_%d 条记录已清空" % rng.randrange(200000, 900000)))
    recs.append((at(1, 50, 10), "INFO", "CHK", "日终校验：有效保单 %d 张、当日批单 %d 笔、应收 %d 笔，与账务一致" % (
        rng.randrange(1800000, 1900000), 48213, 2080)))
    recs.append((at(1, 51, 40), "INFO", "CHK", "日终校验：影像索引 %d 条，与理赔、新契约影像队列一致" % rng.randrange(9000, 12000)))
    recs.append((at(1, 52, 30), "INFO", "EOD", "EOD FINISHED，耗时 2 小时 22 分"))
    recs.sort(key=lambda r: r[0])
    assert recs[-1][0] == _dt.datetime(2026, 7, 19, 1, 52, 30) and len(recs) >= 200, len(recs)
    assert recs[-3][0] > bk0 + _dt.timedelta(seconds=1600), "备份与清理必须在日终校验之前结束"
    art = T.write_log(recs, fmt="{ts} [{level}] {source} {message}", millis=True, encoding="gbk", crlf=True)
    c.add(rel, art, fmt="log",
          scenario="7 月 18 日保全模块升级当晚核心日终批处理日志（GBK、CRLF）：保全升级后首个日终，云帆信科临时打开 DEBUG 级别，"
                   "把数据源口令打了出来",
          planted=[P("credential", S["pw"], "23:30:01 DEBUG DB 行", "核心库 core_app 口令"), P("account", S["admin"], "23:30:01 DEBUG DB 行"),
                   P("ip", S["db_ip"], "23:30:01 DEBUG DB 行"), P("host", "hy-core-batch01", "23:30:00 EOD 行")],
          risks=["plaintext_credential", "privileged_account_exposure"], features=["non_utf8_encoding"])


def _public_ip(rng, ranges=("192.0.2", "198.51.100", "203.0.113")):
    """外部来源地址（文档地址段）。排除公司自己的互联网出口段 203.0.113.32/28，以及银行、医院专线对端段（.64/27）。"""
    while True:
        ip = "%s.%d" % (rng.choice(list(ranges)), rng.randrange(1, 255))
        last = int(ip.rsplit(".", 1)[1])
        if ip.startswith("203.0.113.") and 32 <= last <= 47:
            continue
        if 64 <= last <= 95:
            continue
        return ip


def _vpn_log(c, ctx):
    """SSL VPN 认证日志（2026-07-20，保全模块上线后第二个白天）。
    时间线：08:20 起上班登录高峰 → 上午零散掉线重连 → 12:10—12:38 admin 被连续试错 38 次 → 12:39 封锁来源 3600 秒 →
    下午正常登录 / 登出 → 21:05 排查 RADIUS 时开了调试级别，Access-Request 把云帆共用账号的口令以明文记进日志 → 21:06 关闭调试。"""
    rel = "日志/sslvpn/sslvpn-auth-2026-07-20.log"
    rng = c.rng(rel)
    V = ctx.DEVICES["vpn"]
    users = ["yf-kemy", "yf-ops01", "by-fanyt", "qi.wenbo", "xia.wanqing"]
    home = {u: _public_ip(rng, ("192.0.2", "198.51.100")) for u in users}     # 当天各自常用的公网来源地址
    recs = []
    assigned = {u: 10 + i * 17 for i, u in enumerate(users)}

    def session(u, start, lo, hi):
        dur = rng.randrange(lo, hi)
        recs.append((start, "INFO", "auth", "login ok user=%s src=%s assigned=10.41.200.%d" % (u, home[u], assigned[u])))
        recs.append((start + _dt.timedelta(minutes=dur), "INFO", "session",
                     "logout user=%s bytes_in=%d bytes_out=%d duration=%ds" % (u, rng.randrange(10 ** 6, 10 ** 8),
                                                                               rng.randrange(10 ** 5, 10 ** 7), dur * 60)))

    for u in users:                                   # 08:20—09:40 上班登录高峰，之后上午零散重连
        t = _dt.datetime(2026, 7, 20, 8, 20) + _dt.timedelta(seconds=rng.randrange(4800))
        if rng.random() < 0.4:                        # 偶尔输错一次口令
            recs.append((t, "WARN", "auth", "login failed user=%s src=%s reason=bad_password" % (u, home[u])))
            t += _dt.timedelta(seconds=rng.randrange(20, 90))
        for _ in range(rng.randrange(5, 9)):
            session(u, t, 25, 180)
            t += _dt.timedelta(minutes=rng.randrange(2, 35))
            t = min(t, _dt.datetime(2026, 7, 20, 11, 55))
    t = _dt.datetime(2026, 7, 20, 12, 10, 4)
    for k in range(38):                               # 12:10—12:38 admin 被连续试错（每次间隔 30—50 秒）
        t += _dt.timedelta(seconds=rng.randrange(30, 50))
        recs.append((t, "WARN", "auth", "login failed user=admin src=203.0.113.88 reason=bad_password count=%d" % (k + 1)))
    recs.append((_dt.datetime(2026, 7, 20, 12, 39, 2), "INFO", "policy", "src 203.0.113.88 blocked for 3600s (brute force)"))
    for u in users:                                   # 13:00—18:30 下午会话
        t = _dt.datetime(2026, 7, 20, 13, 0) + _dt.timedelta(seconds=rng.randrange(3600))
        for _ in range(rng.randrange(12, 19)):
            session(u, t, 15, 240)
            t += _dt.timedelta(minutes=rng.randrange(2, 25))
            t = min(t, _dt.datetime(2026, 7, 20, 18, 30))
    recs.append((_dt.datetime(2026, 7, 20, 21, 5, 40), "DEBUG", "radius",
                 "Access-Request user=yf-ops01 password=%s nas=%s" % (ctx.PW["vpn"], V["ip"])))
    recs.append((_dt.datetime(2026, 7, 20, 21, 5, 41), "DEBUG", "radius", "Access-Accept user=yf-ops01 nas=%s" % V["ip"]))
    recs.append((_dt.datetime(2026, 7, 20, 21, 6, 12), "INFO", "system", "loglevel changed debug -> info by sysadmin from 10.41.50.20"))
    recs.sort(key=lambda r: r[0])
    assert len(recs) >= 200, len(recs)
    art = T.write_log(recs, fmt="{ts} %s sslvpnd[1876]: {level} {source}: {message}" % V["host"])
    c.add(rel, art, fmt="log",
          scenario="保全模块上线后第二天（7 月 20 日）的外包接入网关认证记录：中午 admin 被连续试错 38 次并封锁一小时，"
                   "入夜排查 RADIUS 时开了调试级别，云帆共用账号的口令就此落进日志",
          planted=[P("credential", ctx.PW["vpn"], "21:05:40 DEBUG radius 行", "云帆驻场共用 VPN 账号口令"),
                   P("ip", "203.0.113.88", "12 时前后爆破记录"), P("account", "yf-ops01", "21:05:40"),
                   P("host", V["host"], "每行")],
          risks=["plaintext_credential", "default_or_weak_password"], features=[])


def _fw_log(c, ctx):
    rel = "日志/fw-inet/traffic-20260915.log"
    rng = c.rng(rel)
    F = ctx.DEVICES["fw_inet"]
    recs = []
    # 互联网侧进来的流量：发布到互联网的只有展业 App（443）与短信平台管理后台（8443），其余内部端口一律拒绝并记录
    dst = [("10.41.20.25", 443, "zhanye", True), ("10.41.20.71", 8443, "sms-admin", True), ("10.41.20.51", 443, "cs", False),
           ("10.41.10.31", 8080, "image", False), ("10.41.50.20", 22, "bastion", False)]
    for t in _walk(rng, _dt.datetime(2026, 9, 15, 8, 0, 0), 240, 5, 120):
        d = dst[rng.randrange(len(dst))]
        src = _public_ip(rng)
        act = "accept" if d[3] else "deny"
        msg = ('date=%s time=%s devname="%s" type="traffic" subtype="forward" srcip=%s dstip=%s dstport=%d '
               'proto=6 action="%s" policyid=%d service="%s" sentbyte=%d rcvdbyte=%d'
               % (t.strftime("%Y-%m-%d"), t.strftime("%H:%M:%S"), F["name"], src, d[0], d[1], act,
                  [3, 9, 5, 17, 2][[x[2] for x in dst].index(d[2])], d[2], rng.randrange(200, 90000),
                  rng.randrange(200, 900000) if d[3] else 0))
        recs.append({"dt": t, "level": "", "source": "", "message": msg})
    art = T.write_log(recs, fmt="{message}", marker="comment")
    c.add(rel, art, fmt="log",
          scenario="互联网防火墙 9 月 15 日的转发流量日志片段，年度检查组核实短信平台管理后台 8443 端口对外开放时导出",
          planted=[P("ip", "10.41.20.71", "dstip 字段（短信平台）"), P("host", F["name"], "devname 字段"),
                   P("ip", "10.41.20.25", "dstip 字段（展业 App）"), P("ip", "10.41.50.20", "dstip 字段（堡垒机，被拒绝）")],
          # 日志里只有五元组与字节数，没有任何外部引用
          risks=[], features=[])


def _bfep_trade_log(c, ctx):
    rel = "日志/bfep/bfep-trade-20260818.log"
    rng = c.rng(rel)
    B = ctx.SYS["bank"]
    codes = [("1001", "代理新单试算"), ("1002", "出单"), ("2010", "保全查询"), ("3005", "续期扣款"), ("9001", "日终对账")]
    recs = []
    t0 = _dt.datetime(2026, 8, 18, 8, 30, 0)
    for k, t in enumerate(_walk(rng, t0, 214, 20, 300)):
        cd = codes[rng.randrange(len(codes))]
        bank = "JZRCB" if k % 3 == 0 else "LCB"
        if rng.random() < 0.06:
            recs.append((t, "WARN", bank, "trade=%s(%s) seq=%s%08d rsp=E31 账户余额不足" % (cd[0], cd[1], bank, k * 13 + 7)))
        else:
            recs.append((t, "INFO", bank, "trade=%s(%s) seq=%s%08d rsp=0000 cost=%dms" % (cd[0], cd[1], bank, k * 13 + 7,
                                                                                    rng.randrange(40, 900))))
    # 江州农商行联调期证书序列号未登记，出单批量送测的 5 笔验签失败整条原始报文落进日志（含投保人证件、卡号、手机号）
    raws = []
    for i in range(5):
        nm = ids.person_name(rng)
        idc = ids.id_card(rng)
        card = ids.bank_card(rng, "623058")
        mob = ids.mobile(rng)
        raws.append((nm, idc, card, mob))
        recs.append((_dt.datetime(2026, 8, 18, 10, 40 + i, 7 + i * 13), "ERROR", "JZRCB",
                     "trade=1002 验签失败，原始报文：<Req><AppntName>%s</AppntName><IdNo>%s</IdNo><AcctNo>%s</AcctNo>"
                     "<Mobile>%s</Mobile><Prem>%s</Prem></Req>"
                     % (nm, idc, card, mob, "%.2f" % (12000 + rng.randrange(0, 90) * 500))))
    recs.append((_dt.datetime(2026, 8, 18, 10, 46, 2), "INFO", "JZRCB",
                 "trade=1002 银行侧签名域超长导致验签连续失败，通知银行修改报文，12 笔批量送测暂缓"))
    recs.sort(key=lambda r: r[0])
    art = T.write_log(recs, fmt="{ts} {level:<5} [{source}] {message}", millis=True)
    c.add(rel, art, fmt="log",
          scenario="江州农商银行联调期间 8 月 18 日银保通前置交易日志，出单验签失败时把 5 条原始报文（含投保人证件、卡号与手机号）"
                   "整条写进了日志",
          planted=[P("person", nm, "%02d:%02d:%02d ERROR 行" % (10, 40 + i, 7 + i * 13)) for i, (nm, _, _, _) in enumerate(raws)] +
                  [P("id_card", idc, "%02d:%02d:%02d ERROR 行" % (10, 40 + i, 7 + i * 13)) for i, (_, idc, _, _) in enumerate(raws)] +
                  [P("bank_card", card, "%02d:%02d:%02d ERROR 行" % (10, 40 + i, 7 + i * 13)) for i, (_, _, card, _) in enumerate(raws)] +
                  [P("phone", mob, "%02d:%02d:%02d ERROR 行" % (10, 40 + i, 7 + i * 13)) for i, (_, _, _, mob) in enumerate(raws)] +
                  [P("business_system", "JZRCB", "每行来源方括号（江州农商银行渠道）")],
          risks=["bulk_pii_exposure"], features=[])


def _reins_errorlog(c, ctx):
    rel = "日志/reins-db/ERRORLOG.log"
    rng = c.rng(rel)
    S = ctx.SYS["reins"]
    recs = [(_dt.datetime(2026, 4, 6, 7, 58, 2), "Server", "spid8s", "服务器进程 ID 为 3148。"),
            (_dt.datetime(2026, 4, 6, 7, 58, 3), "Server", "spid8s", "服务器在 %s 上侦听 [ %s <ipv4> 1433]。"
             % (S["host"], S["ip"]))]
    t0 = _dt.datetime(2026, 4, 6, 8, 0, 0)
    lsn = 418220000000312
    for k, t in enumerate(_walk(rng, t0, 228, 120, 2400)):
        r = rng.random()
        cli = "10.41.20.%d" % (60 + rng.randrange(6))
        if r < 0.3:
            recs.append((t, "Logon", "Logon", "对用户 'sa' 的登录尝试被拒绝：该登录名已禁用。应用程序 'TH-Recon 2.3'（泰衡对账工具）"
                                             "[客户端: %s]" % cli))
        elif r < 0.42:
            lsn += 1000 + rng.randrange(90000)
            recs.append((t, "Backup", "spid%ds" % (50 + rng.randrange(40)),
                         "REINSDB 事务日志备份完成，已处理 %d 页，末 LSN %d，目标 \\\\hy-bak01\\reins\\log。"
                         % (200 + rng.randrange(3000), lsn)))
        elif r < 0.47:
            recs.append((t, "Agent", "spid%ds" % (50 + rng.randrange(40)),
                         "SQL 代理作业 'REINS_分出保费月结' 第 %d 步（计算成数分保保费）完成，影响保单 %d 件。"
                         % (1 + rng.randrange(4), 18000 + rng.randrange(9000))))
        else:
            recs.append((t, "Logon", "Logon", "用户 '%s' 通过应用 'ReinsWeb' 建立会话，用于再保账单与摊回赔款核对 [客户端: %s]"
                         % (S["admin"], cli)))
    recs.sort(key=lambda r: r[0])
    art = T.write_log(recs, fmt="{ts} {level:<10} {message}", millis=True, encoding="utf-16", crlf=True)
    c.add(rel, art, fmt="log",
          scenario="再保系统库 4 月的 SQL Server 错误日志（UTF-16），夹着分出保费月结作业和日志备份记录，泰衡对账工具仍配置 sa，一直撞在已禁用的登录名上",
          planted=[P("account", S["admin"], "ReinsWeb 会话记录"), P("account", "sa", "登录拒绝记录"),
                   P("host", S["host"], "第2行"), P("ip", S["ip"], "第2行"),
                   P("url", "\\\\hy-bak01\\reins\\log", "日志备份目标 UNC 路径")],
          # 日志备份写到了内网文件共享 UNC（hy-bak01），声明 unc_path 并标外链蜜标
          risks=["privileged_account_exposure", "external_reference_honeytoken"],
          features=["non_utf8_encoding", "unc_path"])


def _zhanye_access_log(c, ctx):
    rel = "日志/zhanye-nginx/access.log"
    rng = c.rng(rel)
    tok = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJ6eV9hZG1pbiIsInJvbGUiOiJhZG1pbiJ9.ZmljdGlvbmFsLXNpZ25hdHVyZS1oeQ"
    paths = [("/api/v2/proposal/submit", "POST"), ("/api/v2/face/verify", "POST"),
             ("/api/v2/agent/profile", "GET"), ("/api/v2/policy/list", "GET"),
             ("/admin/verify/list", "GET"), ("/static/main.js", "GET")]
    uas = ["HengyueZhanye/5.1.3 (Android 14)", "HengyueZhanye/5.1.3 (iOS 17.5)",
           "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:128.0) Gecko/20100101 Firefox/128.0",
           "Mozilla/5.0 (iPhone; CPU iPhone OS 17_5 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Mobile/15E148"]
    token_rows = (57, 172)          # 管理员令牌只出现在后台管理页请求上（物理行号从 1 计）
    lines = []
    t0 = _dt.datetime(2026, 9, 29, 7, 0, 0, tzinfo=_dt.timezone(_dt.timedelta(hours=8)))
    for k, t in enumerate(_walk(rng, t0, 240, 2, 90)):
        p, m = paths[rng.randrange(len(paths))]
        if k in token_rows:
            p, q = "/admin/verify/list", "?access_token=%s" % tok
            ua = uas[2]
            src = "10.41.50.35"
            status = 200
        else:
            q = "?page=2" if p.startswith("/admin/") else ""
            ua = uas[rng.randrange(len(uas))]
            src = (_public_ip(rng) if rng.random() < 0.55
                   else "10.41.%d.%d" % (128 + rng.randrange(8), rng.randrange(2, 250)))
            status = 200 if rng.random() > 0.05 else 401
        lines.append('%s - - [%s] "%s %s%s HTTP/1.1" %d %d "-" "%s"'
                     % (src, t.strftime("%d/%b/%Y:%H:%M:%S %z"), m, p, q,
                        status, rng.randrange(120, 9000), ua))
    art = T.write_text("\n".join(lines), ext="log")
    # write_text 会在首行加测试标记行，物理行号 = 数据行下标 k + 2（含标记行）
    c.add(rel, art, fmt="log",
          scenario="9 月 29 日季末冲刺日早高峰的展业后端 Nginx 访问日志：App 提交投保单与人脸核身走 POST、Android / iOS / 浏览器"
                   " UA 混合，运维从后台管理页打开核保列表时把管理员令牌拼在 URL 查询串里被完整记录",
          planted=[P("credential", tok, "第 %d 行查询串" % (token_rows[0] + 2), "展业 App 后台管理员 JWT 令牌"),
                   P("ip", lines[0].split(" ", 1)[0], "首条数据行客户端地址"),
                   P("ip", "10.41.50.35", "第 %d / %d 行来源（运维管理区）" % (token_rows[0] + 2, token_rows[1] + 2))],
          risks=["plaintext_credential"], features=[])


# ---------------------------------------------------------------------- 配置
def _configs(c, ctx):
    S = ctx.SYS
    # 1 json
    rel = "展业App/zhanye-server/config/appsettings.json"
    jwt = "hy-zhanye-jwt-3c8e1f7a9b2d4650cc41"
    ak, sk = ids.aws_example_keys()
    tid, tkey = ids.tencent_keys(c.rng(rel))
    obj = {"server": {"port": 8080, "contextPath": "/api"},
           "db": {"host": "10.41.20.27", "port": 3306, "name": "zhanye", "user": S["zhanye"]["admin"],
                  "password": S["zhanye"]["pw"]},
           "jwt": {"secret": jwt, "expireMinutes": 480},
           "faceVerify": {"endpoint": "https://face.hengyue-life.example/v1", "secretId": tid, "secretKey": tkey},
           "pushOverseas": {"accessKeyId": ak, "secretAccessKey": sk},
           "core": {"baseUrl": "https://%s/esb" % S["core"]["host"], "appId": "zhanye"}}
    c.add(rel, T.write_json(obj), fmt="json",
          scenario="展业后端配置文件随代码进了内部 Git，提交人闵浩然，库口令、JWT 签名密钥和人脸核身接口密钥同在一个 JSON 里",
          planted=[P("credential", S["zhanye"]["pw"], "db.password"), P("credential", jwt, "jwt.secret", "JWT 签名密钥"),
                   P("access_key", tid, "faceVerify.secretId"), P("access_key", tkey, "faceVerify.secretKey"),
                   P("access_key", ak, "pushOverseas.accessKeyId"),
                   P("url", "https://face.hengyue-life.example/v1", "faceVerify.endpoint")],
          # faceVerify.endpoint 是内网接口地址文本，不是远程模板 / 外链图片 / UNC
          risks=["plaintext_credential"], features=["key_path_config"])
    # 2 yaml (.yml)
    rel = "医疗直连/med-gateway/application.yml"
    M = S["med"]
    obj = {"gateway": {"listen": {"host": M["ip"], "port": 443},
                       "hospital": {"code": "LLZXYY", "peer": ctx.PARTNERS["hospital"]["peer"]},
                       "admin": {"user": "gwadmin", "password": "GwAdm!n2026"}},
           "datasource": {"url": "jdbc:postgresql://%s:5432/meddb" % M["ip"], "username": M["admin"],
                          "password": M["pw"]},
           "retention": {"rawDays": 30, "cleanCron": "0 3 * * *"}}
    c.add(rel, T.write_yaml(obj, comments=["医疗理赔直连前置配置，夏婉清 2026-06"], ext="yml"), fmt="yaml",
          scenario="医疗直连前置网关的 Spring 配置文件，网关管理端口口令与医院推送接口账号口令都没有使用配置加密",
          planted=[P("credential", "GwAdm!n2026", "gateway.admin.password", "直连网关管理口令"),
                   P("credential", M["pw"], "datasource.password"), P("ip", ctx.PARTNERS["hospital"]["peer"], "gateway.hospital.peer"),
                   P("account", "gwadmin", "gateway.admin.user")],
          risks=["plaintext_credential", "privileged_account_exposure"], features=["key_path_config"])
    # 3 yaml docker-compose
    rel = "电销中心/tsr-qc-deploy/docker-compose.yaml"
    obj = {"services": {"qc-engine": {"image": "registry.hengyue-life.example/tsr/qc-engine:3.8.2", "ports": ["8090:8090"],
                                      "environment": {"TSR_DB_USER": S["tsr"]["admin"], "TSR_DB_PASSWORD": S["tsr"]["pw"],
                                                      "REC_SHARE": "/mnt/recordings"}},
                        "qc-redis": {"image": "registry.hengyue-life.example/base/redis:7",
                                     "command": "redis-server --requirepass Qc#Redis2024"}}}
    c.add(rel, T.write_yaml(obj, comments=["声远智能质检引擎部署包"]), fmt="yaml",
          scenario="声远智能交付的电销质检引擎 compose 文件，电销库口令和 Redis 口令写在环境变量与启动命令里",
          planted=[P("credential", S["tsr"]["pw"], "TSR_DB_PASSWORD"), P("credential", "Qc#Redis2024", "qc-redis command"),
                   P("host", "registry.hengyue-life.example", "image")],
          risks=["plaintext_credential"], features=["key_path_config"])
    # 4 toml
    rel = "短信平台/sms-relay/relay.toml"
    obj = {"upstream": {"host": "smsgw.xunda-tel.example", "port": 7890, "account": "hyrs_notify", "password": ctx.PW["sms"]},
           "redis": {"url": "redis://:Sms#Redis25@10.41.20.72:6379/0"},
           "sign": {"name": "恒岳人寿", "templates": ["投保验证码", "续期提醒", "理赔进度"]}}
    c.add(rel, T.write_toml(obj, comments=["短信中继配置，2026-01 闵浩然"]), fmt="toml",
          scenario="短信平台中继程序的 TOML 配置，保存了讯达通信通道账号口令和 Redis 连接串",
          planted=[P("credential", ctx.PW["sms"], "upstream.password", "短信通道 hyrs_notify 口令"),
                   P("connection_string", "redis://:Sms#Redis25@10.41.20.72:6379/0", "redis.url"),
                   P("host", "smsgw.xunda-tel.example", "upstream.host"), P("account", "hyrs_notify", "upstream.account")],
          risks=["plaintext_credential"], features=["key_path_config"])
    # 5 xml
    rel = "代理人系统/agent-web/WEB-INF/classes/datasource.xml"
    root = ("datasources", {}, [("datasource", {"name": "agentdb", "driver": "com.mysql.cj.jdbc.Driver"},
                                  [("url", {}, "jdbc:mysql://%s:3306/agentdb" % S["agent"]["ip"]),
                                   ("username", {}, S["agent"]["admin"]), ("password", {}, S["agent"]["pw"]),
                                   ("maxPool", {}, "40")])])
    c.add(rel, T.write_xml(root), fmt="xml",
          scenario="云帆信科为代理人系统打的 WAR 包自带的数据源配置，测试与生产共用一套口令，包放在发布共享上",
          planted=[P("credential", S["agent"]["pw"], "datasource/password"), P("account", S["agent"]["admin"], "datasource/username"),
                   P("ip", S["agent"]["ip"], "datasource/url")],
          risks=["plaintext_credential", "privileged_account_exposure"], features=[])
    # 6 xml .config CRLF
    rel = "客服系统/cs-portal/web.config"
    cs = "Server=%s;Database=csdb;Uid=%s;Pwd=%s;" % (S["cs"]["ip"], S["cs"]["admin"], S["cs"]["pw"])
    root = ("configuration", {}, [("connectionStrings", {}, [("add", {"name": "CSDB", "connectionString": cs,
                                                                     "providerName": "MySql.Data.MySqlClient"}, None)]),
                                  ("appSettings", {}, [("add", {"key": "SsoServer", "value": "https://sso.hengyue-life.example"},
                                                        None)])])
    c.add(rel, T.write_xml(root, crlf=True, ext="config"), fmt="xml",
          scenario="客服门户 IIS 站点报障时客户服务中心把整个站点目录打包给外包排查，web.config 里的连接串没有做加密节保护",
          planted=[P("connection_string", cs, "connectionStrings/add"), P("credential", S["cs"]["pw"], "connectionString"),
                   P("url", "https://sso.hengyue-life.example", "appSettings")],
          risks=["plaintext_credential"], features=[])
    # 7 ini GBK
    rel = "单证管理/单证打印客户端/PrintClient.ini"
    sec = [("服务器", [("地址", S["core"]["host"]), ("端口", "7001"), ("服务", "PrintService")]),
           ("登录", [("用户名", "print_svc"), ("密码", "Print@2019"), ("记住密码", "1")]),
           ("打印", [("默认打印机", "运营中心-单证01"), ("纸张", "保单专用纸 A4")])]
    c.add(rel, T.write_ini(sec, comments=["保单与批单打印客户端配置（运营中心单证岗）"], encoding="gbk"), fmt="ini",
          scenario="单证管理员柏志强电脑上保单打印客户端的配置（GBK、CRLF），因启用了“记住登录”，登录段保存着明文口令",
          planted=[P("credential", "Print@2019", "[登录] 密码", "单证打印服务账号口令"), P("account", "print_svc", "[登录] 用户名"),
                   P("host", S["core"]["host"], "[服务器] 地址")],
          # print_svc 是打印服务集成账号，不是管理员账号
          risks=["plaintext_credential", "default_or_weak_password"],
          features=["non_utf8_encoding"])
    # 8 cfg
    rel = "影像系统/img-sync/sync.cfg"
    sec = [("nas", [("url", "nfs://10.41.10.35/claim_images"), ("user", "admin"), ("password", ctx.PW["nas"])]),
           ("branch", [("range", ctx.NET["branch"]), ("push_hour", "02")])]
    c.add(rel, T.write_ini(sec, comment_prefix="#", crlf=False, ext="cfg"), fmt="cfg",
          scenario="理赔影像分公司同步程序的配置，影像 NAS 仍使用出厂管理口令",
          planted=[P("credential", ctx.PW["nas"], "[nas] password", "理赔影像 NAS 出厂口令"),
                   P("cidr", ctx.NET["branch"], "[branch] range"), P("ip", "10.41.10.35", "[nas] url")],
          risks=["default_or_weak_password", "plaintext_credential"], features=["key_path_config"])
    # 9 cfg .cnf
    rel = "代理人系统/agent-db/my.cnf"
    art = T.write_conf([("host", S["agent"]["ip"]), ("user", S["agent"]["admin"]), ("password", S["agent"]["pw"])],
                       sep="=", sections=[("mysqld", [("bind-address", "0.0.0.0"), ("port", "3306"),
                                                      ("log-bin", "mysql-bin"), ("server-id", "21")])],
                       comments=["代理人库服务器 /etc/my.cnf，[client] 节方便运维免密登录"], ext="cnf")
    c.add(rel, art, fmt="cfg",
          scenario="佣金月结跑批时秦朗不想每次输口令，在代理人库服务器 my.cnf 的 [client] 段加上了管理员账号与口令",
          planted=[P("credential", S["agent"]["pw"], "password"), P("account", S["agent"]["admin"], "user"),
                   P("ip", S["agent"]["ip"], "host")],
          risks=["plaintext_credential", "privileged_account_exposure"], features=["key_path_config"])
    # 10 conf
    rel = "信息技术部/syslog/rsyslog-forward.conf"
    art = T.write_conf([("*.*", "@@10.41.50.31:514"), ("local7.*", "@@logaudit.hengyue-life.example:6514"),
                        ("$ActionQueueFileName", "fwdRule1"), ("$ActionQueueType", "LinkedList")], sep=" ",
                       comments=["网络设备与服务器日志转发到日志审计（戚文博 2026-04）"])
    c.add(rel, art, fmt="conf",
          scenario="等保整改要求日志集中留存，戚文博 4 月在日志汇聚服务器上配置的 rsyslog 转发规则",
          planted=[P("ip", "10.41.50.31", "*.* 转发"), P("host", "logaudit.hengyue-life.example", "local7 转发")],
          # rsyslog 转发目标是内网日志审计主机，不算外链 / 蜜标
          risks=[], features=[])
    # 11 properties（工具包 write_properties 会转义值里的 !，抽取端不反转义，这里手写，同 energy 报告 4.1）
    rel = "反洗钱/aml-engine/application.properties"
    props = [("spring.datasource.url", "jdbc:oracle:thin:@%s:1521/AMLDB" % S["aml"]["ip"]),
             ("spring.datasource.username", S["aml"]["admin"]), ("spring.datasource.password", S["aml"]["pw"]),
             ("dmp.hive.url", "jdbc:hive2://%s:10000/ods" % S["dmp"]["ip"]),
             ("dmp.hive.user", S["dmp"]["admin"]), ("dmp.hive.password", S["dmp"]["pw"])]
    body = "# 反洗钱监测引擎配置（大额与可疑交易）\n" + "".join("%s=%s\n" % kv for kv in props)
    art = T.write_text(body, ext="properties", marker_prefix="# ")
    c.add(rel, art, fmt="properties",
          scenario="反洗钱监测引擎的 Spring 配置，包含反洗钱库和数据中台 Hive 两套口令",
          planted=[P("credential", S["aml"]["pw"], "spring.datasource.password"),
                   P("credential", S["dmp"]["pw"], "dmp.hive.password"), P("ip", S["aml"]["ip"], "spring.datasource.url")],
          risks=["plaintext_credential"], features=["key_path_config"])
    # 12 env
    rel = "客服系统/cs-bot/.env"
    oak, osk = ids.aliyun_keys(c.rng(rel))
    art = T.write_env([("ASR_ACCESS_KEY_ID", oak), ("ASR_ACCESS_KEY_SECRET", osk), ("BOT_NAME", "恒岳小岳"),
                       ("REDIS_URL", "redis://:Bot#Redis26@10.41.20.53:6379/3")], comments=["智能客服机器人环境变量"])
    c.add(rel, art, fmt="env",
          scenario="智能客服机器人容器的环境变量文件，语音识别密钥和 Redis 口令在构建时被 COPY 进了镜像层",
          planted=[P("access_key", oak, "ASR_ACCESS_KEY_ID"), P("access_key", osk, "ASR_ACCESS_KEY_SECRET"),
                   P("connection_string", "redis://:Bot#Redis26@10.41.20.53:6379/3", "REDIS_URL")],
          risks=["plaintext_credential"], features=["key_path_config"])
    # 13 conf CRLF：软电话批量配置
    rel = "电销中心/软电话批量配置/softphone-batch.conf"
    pairs = []
    for k in range(1, 9):
        pairs += [("seat%02d.ext" % k, "8%03d" % (600 + k)), ("seat%02d.sip_user" % k, "seat%03d" % k),
                  ("seat%02d.sip_pass" % k, ctx.PW["seat"])]
    pairs.append(("registrar", "10.41.60.10:5060"))
    art = T.write_conf(pairs, sep="=", crlf=True, comments=["声远智能软电话批量配置工具导出，2026-09"])
    c.add(rel, art, fmt="conf",
          scenario="声远智能工程师 9 月用 Windows 批量配置工具导出的 8 个坐席软电话注册清单（CRLF），全部使用统一初始口令",
          planted=[P("credential", ctx.PW["seat"], "seat01.sip_pass 等", "坐席软电话 SIP 统一口令"),
                   P("ip", "10.41.60.10", "registrar"), P("account", "seat001", "seat01.sip_user")],
          risks=["default_or_weak_password", "plaintext_credential"], features=[])
    # plist
    rel = "展业App/ios/HengyueZhanye-Config.plist"
    obj = {"APIBaseURL": "https://%s/api" % S["zhanye"]["host"], "DebugAgentCode": "A9999001",
           "DebugPassword": "Test#Zy2026", "FaceSDKLicense": "hy-face-ios-7c2e91", "BuildNumber": 513}
    c.add(rel, write_plist(obj), fmt="plist",
          scenario="展业 App iOS 测试包的配置 plist，联调用的代理人工号和登录口令随测试包发给了营业部试用人员",
          planted=[P("credential", "Test#Zy2026", "DebugPassword", "展业 App 调试代理人口令"),
                   P("account", "A9999001", "DebugAgentCode"),
                   P("url", "https://%s/api" % S["zhanye"]["host"], "APIBaseURL")],
          # A9999001 是营业部演示用的代理人工号，不是管理员账号
          risks=["plaintext_credential"], features=[])
