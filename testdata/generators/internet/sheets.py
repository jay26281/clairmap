"""表格类：xlsx / xlsm / xls / et / ods，以及图示 vsdx / drawio（芃屿科技）。"""
from __future__ import annotations

import datetime as _dt

from fmtkit import ids, xls
from fmtkit.drawio import make_drawio
from fmtkit.odf import make_ods
from fmtkit.ooxml.xlsx import XlsxBuilder, XlsxCell
from fmtkit.vsdx import make_vsdx

from ._util import MARK, P, P12_PATH, P12_PW, PFX_PATH, PFX_PW, dt

CHANNELS = ["App Store", "华为应用市场", "小米应用商店", "微信小程序", "H5 落地页", "OPPO 软件商店", "vivo 应用商店"]
# 渠道与设备型号联动：iOS 渠道只出 iPhone/iPad，安卓商店只出对应品牌机型
CHANNEL_DEVICES = {
    "App Store": ["iPhone 15", "iPhone 13", "iPad Air"],
    "华为应用市场": ["Mate 60", "nova 12"],
    "小米应用商店": ["Redmi K70", "Xiaomi 14"],
    "微信小程序": ["iPhone 15", "iPhone 13", "Mate 60", "Redmi K70", "Reno 11", "X100"],
    "H5 落地页": ["iPhone 15", "iPhone 13", "Mate 60", "nova 12", "Redmi K70", "Xiaomi 14"],
    "OPPO 软件商店": ["Reno 11"],
    "vivo 应用商店": ["X100"],
}
CHANNEL_W = [18, 21, 14, 23, 12, 7, 5]
RULES = ["R-017 新设备 24h 内高额下单", "R-022 同 IP 多账号注册", "R-031 收货地址聚集", "R-040 实名与绑卡不一致",
         "R-052 短时间多次修改手机号", "R-063 模拟器特征"]
# end


def build(c, ctx):
    _realname_sample(c, ctx)
    _secret_ledger(c, ctx)
    _vuln_tracker(c, ctx)
    _recon_diff(c, ctx)
    _cloud_cost_xlsm(c, ctx)
    _directory(c, ctx)
    _seat_accounts_xls(c, ctx)
    _gray_release_et(c, ctx)
    _idc_assets_ods(c, ctx)
    _topology_vsdx(c, ctx)
    _callchain_drawio(c, ctx)


def _realname_sample(c, ctx):
    rel = "风控与支付部/实名认证复核抽样（2026年8月 520人）.xlsx"
    rng = c.rng(rel)
    rows = [["屿集 App 实名认证复核抽样（风控策略组 · 2026-08）"] + [""] * 12,
            ["序号", "用户信息", "", "", "", "账户信息", "", "", "风控信息", "", "", "复核", "绑卡"],
            ["", "user_id", "姓名", "身份证号", "手机号", "注册时间", "注册渠道", "设备型号", "风险分", "命中规则",
             "处置", "复核人", "银行卡号"]]
    seen, recs = set(), []
    while len(recs) < 520:
        n = ids.person_name(rng)
        if n in seen:
            continue
        seen.add(n)
        birth = _dt.date(1972 + rng.randrange(34), 1 + rng.randrange(12), 1 + rng.randrange(28))
        recs.append((n, ids.id_card(rng, birth=birth), ids.mobile(rng), ids.bank_card(rng, "622202")))
    for i, (n, idc, mob, card) in enumerate(recs):
        score = 35 + rng.randrange(65)
        rule = rng.choice(RULES) if score > 70 else "—"
        act = "冻结提现" if score > 90 else ("人工外呼" if score > 70 else "放行")
        reg = _dt.datetime(2026, 7, 1 + i % 31, rng.randrange(24), rng.randrange(60))
        ch = rng.choices(CHANNELS, weights=CHANNEL_W)[0]
        rows.append([i + 1, "U%010d" % (3100000000 + i * 7919), n, idc, mob, reg, ch,
                     rng.choice(CHANNEL_DEVICES[ch]), score, rule, act,
                     rng.choices(["阮清扬", "寇语嫣", "麦嘉琪"], weights=[9, 9, 2])[0], card])
    b = XlsxBuilder(dt=dt(8, 6, 19))
    b.add_sheet("抽样明细", rows, merges=["A1:M1", "A2:A3", "B2:E2", "F2:H2", "I2:K2"], hidden_cols=["M"],
                freeze="C4", col_widths={"D": 21, "E": 13, "F": 17, "J": 26, "M": 21})
    b.sheet("抽样明细").comment("I12", "这个号 3 天注册了 11 个设备，已经提给警方协查名单。", author="阮清扬")
    stat = [["命中规则", "人数"]] + [[r, sum(1 for x in rows[3:] if x[9] == r)] for r in RULES]
    b.add_sheet("规则统计", stat)
    b.properties(title="实名认证复核抽样 2026-08", creator="阮清扬", last_modified_by="寇语嫣",
                 company=ctx.ORG["full"], keywords="实名;风控;抽样;" + MARK)
    pl = []
    for k, (n, idc, mob, card) in enumerate(recs[:30]):
        r = k + 4
        pl += [P("person", n, "抽样明细!C%d" % r), P("id_card", idc, "抽样明细!D%d" % r),
               P("phone", mob, "抽样明细!E%d" % r)]
    pl += [P("bank_card", recs[k][3], "抽样明细!M%d（隐藏列）" % (k + 4)) for k in range(6)]
    pl += [P("person", "麦嘉琪", "复核人列")]
    c.add(rel, b.build(), fmt="xlsx",
          scenario="风控策略阮清扬 8 月 6 日从用户中心导出 520 名新注册实名用户做人工复核的抽样表，绑卡号所在列被隐藏，"
                   "复核后由分析师寇语嫣补了规则统计",
          planted=pl, risks=["bulk_pii_exposure", "sensitive_hidden_content"],
          features=["large_table", "merged_cells", "multi_row_header", "hidden_column", "comment", "doc_properties"])


def _secret_ledger(c, ctx):
    rel = "SRE/台账/生产环境账号与密钥台账（2026Q3）.xlsx"
    rng = c.rng(rel)
    S = ctx.SYSTEMS
    rows = [["序号", "系统", "入口", "IP", "存储 / 中间件", "管理账号", "负责人", "所属部门", "上次轮换"]]
    rot_day = sorted(rng.sample(range(40, 265), len(S)))      # 17 个系统：不规则的上次轮换日期（9 月 30 日复核前）
    for i, s in enumerate(S):
        o = ctx.person(s["owner"])
        d = _dt.date(2026, 1, 1) + _dt.timedelta(days=rot_day[i])
        rows.append([i + 1, s["name"], s["host"], s["ip"], s["db"], s["admin"], o["name"], o["dept"],
                     d.strftime("%Y-%m-%d")])
    mids = [("Kafka 交易集群", "kafka-trade-%d.%s" % (k, ctx.D), "10.81.40.%d" % (60 + k), "Kafka 3.7", "kafka-admin",
             "宁思远") for k in range(1, 4)] + \
           [("Redis 缓存集群", "redis-c%d.%s" % (k, ctx.D), "10.81.40.%d" % (70 + k), "Redis 7.2", "default", "车雨桐")
            for k in range(1, 4)] + \
           [("ES 热节点", "es-hot-%02d.%s" % (k, ctx.D), "10.81.50.%d" % (30 + k), "Elasticsearch 8", "elastic", "宁思远")
            for k in range(1, 5)] + \
           [("ClickHouse 分片", "ck-%02d.%s" % (k, ctx.D), "10.81.70.%d" % (20 + k), "ClickHouse 24", "dw_analyst", "仲博文")
            for k in range(1, 5)] + \
           [("etcd 成员", "etcd-%d.%s" % (k, ctx.D), m, "etcd 3.5", "（证书）", "凌峰")
            for k, m in enumerate(ctx.K8S["masters"], 1)]
    mid_day = sorted(rng.sample(range(246, 271), len(mids)))   # 8 月底～9 月下旬之间散布
    for j, m in enumerate(mids):
        o = ctx.person(m[5])
        d = _dt.date(2026, 1, 1) + _dt.timedelta(days=mid_day[j])
        rows.append([len(rows)] + list(m[:5]) + [o["name"], o["dept"], d.strftime("%Y-%m-%d")])
    rows += [[""], ["迁移动作", "范围", "计划完成", "负责人"],
             ["生产账号口令迁入 Vault", "口令表全部条目（本表下部隐藏表）", "2026-12-31 前", "卢景行"],
             ["云厂商 AccessKey 迁入 Vault + 动态注入", "云密钥表 3 组 AK/SK", "2027-01-31 前", "宁思远"]]
    pw = [["入口", "账号", "口令", "备注"]]
    for s in S:
        pw.append([s["host"], s["admin"], s["pw"], "证书认证，不适用" if s["key"] == "k8s" else ""])
    pw += [[ctx.DEVICES["core"]["name"], "netops", ctx.PW["net"], "全部网络设备本地账号相同"],
           ["*.prod 主机", "root", ctx.PW["root"], "2019 年批次物理机，未纳入堡垒机改密"],
           [P12_PATH, "—", P12_PW, "API 网关证书 PKCS#12 口令"],
           [PFX_PATH, "—", PFX_PW, "客服 IIS 证书导入口令"]]
    ak, sk = ids.aws_example_keys()
    ali_ak, ali_sk = ids.aliyun_keys(rng)
    tc_id, tc_key = ids.tencent_keys(rng)
    keys = [["用途", "AccessKey ID / SecretId", "Secret", "负责人"],
            ["海外 CDN 回源日志拉取（AWS）", ak, sk, "宁思远"],
            ["短信与语音验证码备份通道（阿里云）", ali_ak, ali_sk, "米可欣"],
            ["App 崩溃日志对象存储（腾讯云）", tc_id, tc_key, "苗苗"],
            ["对象存储 MinIO 根账号", S[5]["admin"], ctx.PW["minio"], "凌峰"]]
    b = XlsxBuilder(dt=dt(9, 30, 18))
    # F12 = 数据仓库行（第 12 行）；ClickHouse 的 default 账号批注挂在这一行
    b.add_sheet("系统清单", rows, freeze="C2",
                comments={"F12": ("骆诗雨", "ClickHouse 还有个 default 账号没删，口令为空，只绑在 10.81.70.0/24。"),
                          "F16": ("阎子墨", "LDAP 根口令 9 月没轮换，原因是 SSO 迁移延期，改期到 12 月。")})
    b.add_sheet("口令", pw, state="hidden")
    b.add_sheet("云密钥", keys, state="veryHidden")
    b.properties(title="生产环境账号与密钥台账 2026Q3", creator="卢景行", last_modified_by="骆诗雨",
                 company=ctx.ORG["full"], keywords="账号;密钥;台账;" + MARK, description="SRE 内部，迁移 Vault 前的过渡台账")
    pl = [P("credential", s["pw"], "口令!C%d（隐藏表）" % (i + 2), "%s %s 口令" % (s["name"], s["admin"]))
          for i, s in enumerate(S) if s["key"] != "k8s"]
    pl += [P("account", s["admin"], "系统清单!F%d" % (i + 2)) for i, s in enumerate(S[:9])]
    pl += [P("business_system", s["name"], "系统清单!B%d" % (i + 2)) for i, s in enumerate(S[:8])]
    pl += [P("ip", s["ip"], "系统清单!D%d" % (i + 2)) for i, s in enumerate(S[9:14], 9)]
    n = len(S) + 2
    pl += [P("credential", ctx.PW["net"], "口令!C%d（隐藏表）" % n, "网络设备 netops 本地口令"),
           P("credential", ctx.PW["root"], "口令!C%d（隐藏表）" % (n + 1), "2019 年批次物理机 root 口令"),
           P("credential", P12_PW, "口令!C%d（隐藏表）" % (n + 2), "用于打开 " + P12_PATH),
           P("credential", PFX_PW, "口令!C%d（隐藏表）" % (n + 3), "用于打开 " + PFX_PATH),
           P("access_key", ak, "云密钥!B2（深度隐藏表）"), P("access_key", sk, "云密钥!C2（深度隐藏表）"),
           P("access_key", ali_ak, "云密钥!B3（深度隐藏表）"), P("access_key", ali_sk, "云密钥!C3（深度隐藏表）"),
           P("access_key", tc_id, "云密钥!B4（深度隐藏表）"), P("access_key", tc_key, "云密钥!C4（深度隐藏表）"),
           P("account", "default", "系统清单!F12 批注"), P("cidr", "10.81.70.0/24", "系统清单!F12 批注"),
           P("person", "卢景行", "系统清单 迁移计划区")]
    c.add(rel, b.build(), fmt="xlsx",
          scenario="SRE 负责人卢景行维护、DBA 骆诗雨 9 月 30 日季度复核的生产账号与密钥过渡台账，口令在隐藏表，"
                   "三家云厂商的访问密钥在深度隐藏表，表尾列出年底迁入 Vault 的两步计划",
          planted=pl, risks=["plaintext_credential", "privileged_account_exposure", "sensitive_hidden_content",
                             "password_reuse", "default_or_weak_password"],
          features=["hidden_sheet", "very_hidden_sheet", "comment", "doc_properties"])


def _vuln_tracker(c, ctx):
    rel = "安全部/漏洞跟踪台账（SRC与内部发现）.xlsx"
    S = ctx.SYS
    # 42 行逐条手写：编号、来源、资产、地址、问题描述、等级、发现日期、责任人、状态、复测
    main = [
        ("VUL-2026-0301", "内部扫描", "优惠券老后台", "203.0.113.25:8080", "HTTP 端口未强制跳转 HTTPS，明文会话可被旁路观察", "低危", "2026-04-01", "邝浩然", "待排期", "（随 H-02 一并下线）"),
        ("VUL-2026-0303", "内部扫描", "数据仓库", "10.81.70.21", "ads 层样例导出任务含未脱敏手机号", "中危", "2026-04-24", "仲博文", "已修复", "通过"),
        ("VUL-2026-0304", "代码审计", "用户中心", "git.pengyu-tech.example/ucenter", "ucenter_init.sql 中 staging 账号复用生产口令", "中危", "2026-05-20", "米可欣", "已修复", "通过"),
        ("VUL-2026-0306", "内部扫描", "办公网接入交换机 PY-OA-SW03", "10.81.100.1", "admin 账号仍为出厂口令 admin", "高危", "2026-06-01", "桂晨曦", "已修复（06-10）", "通过"),
        ("VUL-2026-0307", "内部扫描", "内部工具入口", "tools.pengyu-tech.example", "Kibana 免登录用 basic auth 透传 elastic 超级账号", "中危", "2026-06-03", "宁思远", "已修复（09-15 接 SSO）", "通过"),
        ("VUL-2026-0309", "内部扫描", "用户中心", "helm values 仓库", "JWT 签名密钥明文写在 values-prod.yaml", "中危", "2026-07-01", "米可欣", "已修复（09-02 迁 pyconf）", "通过"),
        ("VUL-2026-0311", "代码审计", "推荐服务 / 支付网关", "rec-online、pay-gateway 仓库", "rec.toml 与 deploy/prod/.env 中 Redis 口令明文入库", "中危", "2026-07-15", "鲍逸飞", "修复中（迁 pyconf）", "（10 月批次）"),
        ("VUL-2026-0312", "内部扫描", "移动端崩溃归档", "crash-archive 代码目录", "terraform.tfstate 中 PostgreSQL root 口令未加密入库", "中危", "2026-08-03", "苗苗", "修复中（backend 迁对象存储 + Vault）", "—"),
        ("VUL-2026-0313", "内部扫描", "机房 SLB", "10.81.20.5:8404", "HAProxy 统计页 admin:haproxy@123 弱口令且开启管理功能", "中危", "2026-08-03", "滕书豪", "已修复（08-10）", "通过"),
        ("VUL-2026-0315", "内部扫描", "备份机 bak01", "—", "root 沿用 2019 年批次旧口令，未纳入堡垒机改密", "中危", "2026-08-10", "骆诗雨", "修复中（随 Vault 迁移轮换）", "—"),
        ("VUL-2026-0316", "内部扫描", "BI 报表服务器 bi01", "10.81.100.61", "odbc.ini 明文保存数仓共用分析账号口令", "中危", "2026-08-14", "巫晴", "修复中（改个人账号 + Vault）", "—"),
        ("VUL-2026-0318", "SRC 白帽", "对象存储", "oss.pengyu-tech.example/py-app-public", "桶策略误配为匿名可列举，含用户资料导出文件（8·17 公开桶事件）", "严重", "2026-08-17", "骆诗雨", "已修复（08-17 改私有）", "通过（08-20）"),
        ("VUL-2026-0319", "内部扫描", "数据仓库", "10.81.70.10", "ClickHouse default 账号口令为空且绑定业务网段", "高危", "2026-08-19", "仲博文", "修复中（回收账号并改密）", "—"),
        ("VUL-2026-0320", "内部扫描", "对象存储", "oss.pengyu-tech.example", "全量桶策略扫描：py-static 等 2 个桶过宽（与衡安 M-02 并轨）", "中危", "2026-08-21", "骆诗雨", "修复中", "—"),
        ("VUL-2026-0321", "SRC 白帽", "订单服务", "api.pengyu-tech.example", "订单详情接口 order_id 水平越权，可读取他人收货信息", "高危", "2026-08-24", "覃宇航", "已修复（09-26）", "通过（衡安复测）"),
        ("VUL-2026-0322", "代码审计", "用户中心", "ucenter 仓库", "SmsSender 兜底常量留存羽信联调接口密钥", "中危", "2026-09-05", "米可欣", "已修复（09-20 迁 pyconf）", "通过"),
        ("VUL-2026-0323", "代码审计", "风控引擎", "risk-engine 仓库", "application-prod.properties 中设备指纹服务密钥入库", "中危", "2026-09-05", "阮清扬", "修复中（迁 pyconf）", "—"),
        ("VUL-2026-0324", "SRC 白帽", "运营后台", "ops.pengyu-tech.example", "商家结算导出接口无频控，可全量拉取", "中危", "2026-08-27", "邝浩然", "修复中", "—"),
        ("VUL-2026-0325", "红队演练", "监控告警", "grafana.pengyu-tech.example", "admin 口令沿用 2024 年值，登录后可导出数据源", "中危", "2026-09-08", "滕书豪", "已修复（09-30 随口令库轮换）", "通过"),
        ("VUL-2026-0326", "红队演练", "SSL VPN", "vpn.pengyu-tech.example", "离职外包 zw-vendor01 账号未回收仍可登录", "中危", "2026-09-08", "佟一帆", "已修复（10-11 停用遗留 zw- 账号）", "通过"),
        ("VUL-2026-0327", "SRC 白帽", "屿集 Android", "App 6.7.2 内嵌 WebView", "WebView 未限制加载外部页面", "低危", "2026-08-30", "苗苗", "已修复（随 6.8 发布）", "通过"),
        ("VUL-2026-0328", "代码审计", "客服工单系统", "KF-APP01", "Web.config connectionStrings 明文未加密", "中危", "2026-09-10", "卜子健", "修复中（10 月底前加密）", "—"),
        ("VUL-2026-0329", "代码审计", "备份机 bak01", "—", "my.cnf [client] 节明文备份口令", "中危", "2026-09-11", "骆诗雨", "修复中（改 mysql_config_editor）", "—"),
        ("VUL-2026-0330", "SRC 白帽", "用户中心", "api.pengyu-tech.example", "验证码发送未按号码维度限频，可被刷量", "低危", "2026-09-02", "米可欣", "已修复（09-18）", "通过"),
        ("VUL-2026-0331", "红队演练", "作战室管理", "17 层作战室", "白板照片含应急口令被传到部门群（管理类问题）", "低危", "2026-09-09", "宁思远", "已整改（改用可擦除代号板）", "—"),
        ("VUL-2026-0332", "内部扫描", "客服坐席区", "10.81.104.0/24", "坐席电脑 .reg 自动登录共享域账号，口令明文", "中危", "2026-09-12", "桂晨曦", "修复中", "—"),
        ("VUL-2026-0333", "SRC 白帽", "官网招聘站", "careers.pengyu-tech.example", "搜索参数反射型 XSS（无用户会话）", "低危", "2026-09-05", "邝浩然", "已修复", "通过"),
        ("VUL-2026-0334", "代码审计", "统一认证", "LDAP 导出脚本", "全员账号导出把绑定账号口令写进 description 字段", "中危", "2026-09-16", "佟一帆", "修复中", "—"),
        ("VUL-2026-0335", "内部扫描", "统一认证", "sso.pengyu-tech.example", "LDAP 根口令长期未轮换（随 SSO 迁移改期到 12 月）", "中危", "2026-09-17", "佟一帆", "修复中", "—"),
        ("VUL-2026-0336", "SRC 白帽", "客服工单系统", "kefu.pengyu-tech.example", "附件下载接口未校验坐席所属组，可跨组下载身份证照片", "高危", "2026-09-15", "卜子健", "修复中（与衡安 M-03 并轨）", "—"),
        ("VUL-2026-0338", "内部扫描", "客服工单系统", "坐席账号分配表", "40 个外包坐席统一初始口令且明文列在表内", "高危", "2026-09-24", "卜子健", "修复中（与 0341 并轨）", "—"),
        ("VUL-2026-0339", "SRC 白帽", "支付网关", "paygw notify 接口", "回调缺少幂等校验，重放可重复入账", "中危", "2026-09-20", "车雨桐", "修复中（11 月版本）", "—"),
        ("VUL-2026-0340", "代码审计", "日志采集试点", "log-shipper 仓库", "Kafka 超级账号 SCRAM 口令写死在常量", "中危", "2026-09-26", "宁思远", "修复中（等 ACL 拆分后换专用账号）", "—"),
        ("VUL-2026-0341", "红队演练", "客服工单系统", "kefu.pengyu-tech.example", "外包坐席统一初始口令未强制修改，红队用 kf0137 演示跨组下载附件", "高危", "2026-09-09", "卜子健", "修复中（11-05 扩容批次启用首次登录强制改密）", "—"),
        ("VUL-2026-0342", "SRC 白帽", "官网", "www 帮助中心", "响应头缺 CSP", "低危", "2026-09-25", "邝浩然", "待排期", "（随官网改版）"),
        ("VUL-2026-0343", "衡安渗透", "订单服务", "api.pengyu-tech.example", "Q3 渗透 H-01：订单详情接口越权（与 0321 并轨，复测确认修复）", "高危", "2026-10-09", "覃宇航", "已修复", "通过（09-26）"),
        ("VUL-2026-0344", "衡安渗透", "旧版运营后台", "203.0.113.25:8080", "Q3 渗透 H-02：登录页无验证码，admin/admin123 弱口令可导出商家结算", "高危", "2026-10-09", "邝浩然", "已下线（10-12 边界删除映射）", "待复测"),
        ("VUL-2026-0345", "衡安渗透", "镜像仓库", "registry.pengyu-tech.example", "Q3 渗透 H-03：admin 仍为安装默认口令，可拉取全部私有镜像", "高危", "2026-10-09", "鄢家豪", "已修复（10-13 改口令并停用界面登录）", "待复测"),
        ("VUL-2026-0346", "衡安渗透", "监控告警", "grafana.pengyu-tech.example", "Q3 渗透 M-01：匿名查看开启，可浏览交易大盘", "中危", "2026-10-09", "滕书豪", "已修复（10-14）", "待复测"),
        ("VUL-2026-0347", "衡安渗透", "对象存储", "oss.pengyu-tech.example/py-static", "Q3 渗透 M-02：静态资源桶允许匿名列举（与 0320 并轨）", "中危", "2026-10-09", "骆诗雨", "修复中", "—"),
        ("VUL-2026-0348", "衡安渗透", "客服工单系统", "kefu.pengyu-tech.example", "Q3 渗透 M-03：附件下载未校验坐席所属组（与 0336 并轨）", "中危", "2026-10-09", "卜子健", "修复中", "—"),
        ("VUL-2026-0349", "衡安渗透", "统一认证", "sso.pengyu-tech.example", "Q3 渗透 L-01：登录失败提示可区分账号是否存在", "低危", "2026-10-09", "佟一帆", "待排期", "—"),
        ("VUL-2026-0350", "内部扫描", "支付网关", "pay-gateway 仓库", ".gitlab-ci.yml variables 明文写入镜像仓库 admin 口令（10·15 后引入）", "高危", "2026-10-16", "车雨桐", "修复中（挪 CI/CD Settings）", "—"),
    ]
    rows = [["编号", "来源", "资产", "地址", "漏洞描述", "等级", "发现日期", "责任人", "状态", "复测"]]
    rows += [list(r) for r in main]
    rows.append(["以下行为验证记录（POC 摘要），复测通过并归档后删除。"] + [""] * 9)
    poc = [("VUL-2026-0318", "公开桶复测：08-17 前匿名列举 https://oss.%s/py-app-public/?list-type=2 返回导出文件 Key 列表；改私有后返回 AccessDenied" % ctx.D),
           ("VUL-2026-0325", "监控验证：admin / %s 可登录并导出数据源，读到一个 ES 只读账号（09-30 轮换后失效）" % ctx.PW["grafana"]),
           ("VUL-2026-0341", "红队演示：坐席 kf0137 / %s 登录工单系统越权下载其他组附件（11-05 扩容批次起强制改密）" % ctx.PW["kefu"]),
           ("VUL-2026-0345", "镜像仓库验证：admin / %s 可登录并拉取 trade/pay-gateway 镜像（10-13 改口令后失效）" % ctx.PW["harbor"])]
    start = len(rows) + 1
    for vid, note in poc:
        rows.append([vid, "验证记录", note] + [""] * 7)
    b = XlsxBuilder(dt=dt(10, 20, 17))
    b.add_sheet("漏洞台账", rows, hidden_rows=list(range(start, start + len(poc))), freeze="B2",
                col_widths={"C": 18, "D": 34, "E": 44})
    b.add_sheet("等级定义", [["等级", "修复期限"], ["严重", "24 小时"], ["高危", "3 个工作日"], ["中危", "15 个工作日"],
                         ["低危", "随版本"]])
    b.properties(title="漏洞跟踪台账", creator="韶华", last_modified_by="佟一帆", company=ctx.ORG["full"],
                 keywords="漏洞;SRC;" + MARK)
    host_list = [S["appgw"]["host"], S["oss"]["host"], S["kefu"]["host"], S["registry"]["host"],
                 S["mon"]["host"], S["sso"]["host"]]
    pl = [P("host", h, "漏洞台账 地址列") for h in host_list]
    pl += [P("ip", "203.0.113.25", "漏洞台账 0301/0344 行"), P("ip", "10.81.70.10", "漏洞台账 0319 行"),
           P("credential", ctx.PW["grafana"], "漏洞台账 隐藏行 %d" % (start + 1), "监控 Grafana admin 口令（已轮换）"),
           P("credential", ctx.PW["kefu"], "漏洞台账 隐藏行 %d" % (start + 2), "客服坐席初始口令"),
           P("account", "kf0137", "漏洞台账 隐藏行 %d" % (start + 2)),
           P("credential", ctx.PW["harbor"], "漏洞台账 隐藏行 %d" % (start + 3), "镜像仓库 admin 默认口令（10-13 改）"),
           P("url", "https://oss.%s/py-app-public/?list-type=2" % ctx.D, "漏洞台账 隐藏行 %d" % start)]
    pl += [P("person", n, "漏洞台账 责任人列") for n in ("覃宇航", "米可欣", "骆诗雨", "卜子健", "滕书豪")]
    c.add(rel, b.build(), fmt="xlsx",
          scenario="安全部应用安全韶华汇总 SRC 白帽、衡安渗透、红队演练与内部扫描、代码审计共 42 个漏洞的跟踪台账，"
                   "POC 验证时用到的口令和公开桶地址留在隐藏行",
          planted=pl, risks=["plaintext_credential", "default_or_weak_password", "sensitive_hidden_content",
                             "password_reuse"],
          features=["hidden_row", "doc_properties"])


def _recon_diff(c, ctx):
    rel = "风控与支付部/汇岚支付通道对账差异明细（2026年10月）.xlsx"
    rng = c.rng(rel)
    V = ctx.VENDOR["汇岚支付"]
    merchants = [("临屿屿集商贸有限公司", ids.uscc(rng), ids.bank_card(rng, "621700")),
                 ("临屿栖物生活服务有限公司", ids.uscc(rng), ids.bank_card(rng, "622848")),
                 ("芃屿数字营销（临屿）有限公司", ids.uscc(rng), ids.bank_card(rng, "621226"))]
    rows = [["汇岚支付通道 2026 年 10 月对账差异明细"] + [""] * 9,
            ["交易日", "我方订单号", "通道流水号", "差异类型", "我方金额", "通道金额", "差额", "结算主体", "处理人", "结算账号"]]
    # 10·15—10·17 重复回调集中（共 412 笔，此处列 48 笔通道侧标记样本），其余类型零星分布
    plan = ([("重复回调", _dt.date(2026, 10, 15))] * 26 + [("重复回调", _dt.date(2026, 10, 16))] * 14 +
            [("重复回调", _dt.date(2026, 10, 17))] * 6 + [("重复回调", _dt.date(2026, 10, 18))] * 2)
    plan += [("金额不一致", _dt.date(2026, 10, d)) for d in (3, 7, 9, 12, 21, 24, 27, 29)]
    plan += [("长款（通道有我方无）", _dt.date(2026, 10, d)) for d in (5, 13, 20, 26)]
    plan += [("短款（我方有通道无）", _dt.date(2026, 10, d)) for d in (8, 14, 19, 23, 28, 30)]
    rows.append(["备注：10 月 15—17 日重复回调共 412 笔（与汇岚 11-03 差异函一致），本表仅列通道侧标记的 48 笔样本；"
                 "其余类型为全月零星差异。"] + [""] * 9)
    for kind, d in plan:
        m = merchants[rng.randrange(3)]
        base = 19 + rng.randrange(4800)
        if kind == "重复回调":
            ours, theirs, diff = 0, base, base          # 通道侧重复入账
        elif kind == "金额不一致":
            theirs = base
            ours = base + rng.choice((-1, 1)) * rng.randrange(1, 29)
            diff = ours - theirs                        # 差额 = 我方 - 通道
        elif kind.startswith("长款"):
            ours, theirs, diff = 0, base, base
        else:
            ours, theirs, diff = base, 0, -base
        handler = "佘晨光" if rng.random() < 0.7 else "连若曦"
        rows.append([d, "PO%s%08d" % (d.strftime("%y%m%d"), rng.randrange(10 ** 8)),
                     "HL%016d" % rng.randrange(10 ** 16), kind,
                     XlsxCell(ours, style="thousands"),
                     XlsxCell(theirs, style="thousands"), diff, m[0], handler, m[2]])
    b = XlsxBuilder(dt=dt(11, 3, 16))
    b.add_sheet("差异明细", rows, merges=["A1:J1", "A3:J3"], hidden_cols=["J"], freeze="C4")
    b.add_sheet("结算主体", [["结算主体", "统一社会信用代码", "结算账号"]] + [list(m) for m in merchants] +
                [[""], ["通道对接人", V["contact"], V["mobile"]]])
    b.properties(title="汇岚支付对账差异 2026-10", creator="佘晨光", company=ctx.ORG["full"], keywords="对账;支付;" + MARK)
    pl = [P("uscc", m[1], "结算主体!B%d" % (i + 2)) for i, m in enumerate(merchants)]
    pl += [P("bank_card", m[2], "差异明细!J 列（隐藏列） / 结算主体!C%d" % (i + 2)) for i, m in enumerate(merchants)]
    pl += [P("organization", m[0], "结算主体!A%d" % (i + 2)) for i, m in enumerate(merchants)]
    pl += [P("person", V["contact"], "结算主体 通道对接人"), P("phone", V["mobile"], "结算主体 通道对接人"),
           P("person", "佘晨光", "处理人列")]
    c.add(rel, b.build(), fmt="xlsx",
          scenario="支付对账专员佘晨光 11 月 3 日整理的 10 月汇岚支付通道对账差异：10·15—10·17 重复回调 412 笔"
                   "（表内列 48 笔样本），其余为全月零星差异；结算账号列隐藏后发给了资金结算",
          planted=pl, risks=["sensitive_hidden_content", "bulk_pii_exposure"],
          features=["hidden_column", "merged_cells", "doc_properties"])


def _cloud_cost_xlsm(c, ctx):
    rel = "SRE/成本/2026年10月云资源与IDC成本分摊.xlsm"
    rng = c.rng(rel)
    items = [("prod-ly1 计算节点", "台·月"), ("GPU 推理节点", "卡·月"), ("对象存储标准型", "TB·月"),
             ("对象存储低频", "TB·月"), ("CDN 流量", "TB"), ("IDC 机柜", "柜·月"), ("专线带宽", "Mbps·月"),
             ("日志平台存储", "TB·月"), ("ClickHouse 集群", "节点·月"), ("Redis 集群", "GB·月")]
    depts = [d["name"] for d in ctx.DEPARTMENTS]      # 9 个部门全量分摊
    rows = [["成本项", "单位", "用量", "单价（元）", "金额（元）", "分摊部门", "分摊比例", "分摊金额（元）"]]
    for k in range(40):
        it = items[k % len(items)]
        r = k + 2
        rows.append([it[0], it[1], 10 + rng.randrange(300), round(80 + rng.random() * 2400, 2),
                     XlsxCell(None, formula="C%d*D%d" % (r, r), style="thousands"), depts[k % 5],
                     round(0.1 + (k % 5) * 0.15, 2), XlsxCell(None, formula="E%d*G%d" % (r, r), style="thousands")])
    b = XlsxBuilder(dt=dt(11, 6, 11))
    b.add_sheet("成本明细", rows, freeze="A2")
    budget_leads = [(d["name"], d["head"]) for d in ctx.DEPARTMENTS] + \
                   [("财务对接（行政部）", "牛佳慧"), ("财务复核（行政部）", "毕梓萌")]
    b.add_sheet("预算负责人", [["部门", "负责人", "手机"]] +
                [[dn, h, ctx.person(h)["mobile"]] for dn, h in budget_leads])
    b.add_sheet("汇总", [["部门", "分摊金额（元）"]] + [[d, XlsxCell(None, formula='SUMIF(成本明细!F:F,"%s",成本明细!H:H)'
                                                                      % d, style="thousands")] for d in depts])
    b.define_name("汇率_USD", "汇总!$D$1", comment="AWS 账单按 7.12 折算")
    b.properties(title="云资源与IDC成本分摊 2026-10", creator="褚星河", last_modified_by="卢景行",
                 company=ctx.ORG["full"], keywords="FinOps;成本;" + MARK)
    vba = ("Attribute VB_Name = \"CostSplit\"\n"
           "' 刷新各部门分摊金额并标红超预算部门（虚构测试宏）\n"
           "Sub RefreshSplit()\n"
           "    Dim ws As Worksheet: Set ws = Worksheets(\"汇总\")\n"
           "    Dim i As Integer\n"
           "    For i = 2 To 10\n"
           "        If ws.Cells(i, 2).Value > 800000 Then ws.Cells(i, 2).Font.Color = vbRed\n"
           "    Next i\n"
           "End Sub\n")
    c.add(rel, b.build(macro=True, vba_module_code=vba), fmt="xlsm",
          scenario="SRE 实习生褚星河 11 月 6 日按部门分摊 10 月云资源与 IDC 成本的带宏工作簿，宏负责标红超预算部门，"
                   "由卢景行审核后提交行政部",
          planted=[P("department", d, "成本明细 F 列") for d in depts] + [P("person", "褚星河", "文档属性 creator")] +
                  [P("phone", ctx.person(h)["mobile"], "预算负责人 C 列") for _, h in budget_leads] +
                  [P("person", h, "预算负责人 B 列") for _, h in budget_leads[:6]],
          risks=["bulk_pii_exposure"], features=["macro_flag", "doc_properties"])


def _directory(c, ctx):
    rel = "行政部/芃屿科技员工通讯录（2026年10月版）.xlsx"
    # 邮箱列后面紧跟分机列：工具包把工作表 XML 文本不加分隔地拼在一起，邮箱后若紧跟字母开头的单元格，
    # 会被虚构数据扫描误判成“pengyu-tech.exampleXXX”这样的非保留域名（见 notes/internet-toolkit-issues.md）
    rows = [["工号", "姓名", "部门", "职务", "手机", "办公域账号", "邮箱", "分机"]]
    for s in ctx.STAFF:
        rows.append([s["emp_id"], s["name"], s["dept"], s["title"], s["mobile"],
                     "%s\\%s" % (ctx.ORG["ad_domain"], s["account"]), s["email"], s["ext"]])
    unc = "\\\\nas01.corp.%s\\行政\\工牌照片\\2026\\" % ctx.D
    links = {"G%d" % (i + 2): ("mailto:" + s["email"], s["email"]) for i, s in enumerate(ctx.STAFF[:8])}
    rows += [[""], ["工牌照片（行政共享盘）"]]
    links["A%d" % len(rows)] = (unc, "工牌照片（行政共享盘）")
    b = XlsxBuilder(dt=dt(10, 8, 10))
    b.add_sheet("全员", rows, hyperlinks=links, freeze="C2", col_widths={"G": 30, "H": 24})
    b.add_sheet("部门负责人", [["部门", "编码", "负责人"]] + [[d["name"], d["code"], d["head"]] for d in ctx.DEPARTMENTS])
    b.properties(title="员工通讯录 2026-10", creator="裴蕾", company=ctx.ORG["full"], keywords="通讯录;" + MARK)
    pl = []
    for i, s in enumerate(ctx.STAFF[:24]):
        r = i + 2
        pl += [P("person", s["name"], "全员!B%d" % r), P("phone", s["mobile"], "全员!E%d" % r),
               P("email", s["email"], "全员!G%d" % r)]
    pl += [P("account", "%s\\%s" % (ctx.ORG["ad_domain"], s["account"]), "全员 F 列") for s in ctx.STAFF[:4]]
    pl += [P("department", d["name"], "部门负责人!A%d" % (i + 2)) for i, d in enumerate(ctx.DEPARTMENTS)]
    pl += [P("url", unc, "全员 末行超链接（UNC）")]
    c.add(rel, b.build(), fmt="xlsx",
          scenario="行政部人事专员裴蕾 10 月 8 日国庆后更新、发到全员群的 46 人通讯录，带办公域账号列，"
                   "末行链接到行政共享盘的工牌照片目录",
          planted=pl, risks=["bulk_pii_exposure", "external_reference_honeytoken"],
          features=["unc_path", "doc_properties"])


def _seat_accounts_xls(c, ctx):
    rel = "客服部/知微客服外包坐席账号分配表（双十一扩容）.xls"
    rng = c.rng(rel)
    V = ctx.VENDOR["知微客服"]
    rows = [["坐席工号", "姓名", "班组", "手机号", "工单系统账号", "初始口令", "软电话分机", "开通日期"]]
    names = []
    for k in range(40):
        n = ids.person_name(rng)
        names.append(n)
        rows.append(["ZW%04d" % (1101 + k), n, ["售前一组", "售前二组", "售后一组", "售后二组", "支付专线"][k % 5],
                     ids.mobile(rng), "kf%04d" % (101 + k), ctx.PW["kefu"], "6%03d" % (300 + k), "2026-11-0%d" % (1 + k % 5)])
    rows += [[""], ["外包方驻场负责人：%s %s" % (V["contact"], V["mobile"])],
             ["开通人：卜子健（工单系统管理员）；首次登录强制改密功能因单点登录未接入暂未生效。"]]
    art = xls.xls_workbook(sheets=[{"name": "坐席账号", "rows": rows, "bold_rows": [0], "col_widths": {3: 14, 5: 14}}],
                           title="知微客服坐席账号分配表", author="卜子健", company=ctx.ORG["full"], dt=dt(10, 30, 17))
    pl = [P("credential", ctx.PW["kefu"], "坐席账号 F 列", "外包坐席统一初始口令"),
          P("account", "kf0101", "坐席账号!E2"), P("account", "kf0137", "坐席账号!E38")]
    pl += [P("person", n, "坐席账号 B 列") for n in names[:8]] + [P("phone", V["mobile"], "表尾"),
                                                                P("person", V["contact"], "表尾")]
    c.add(rel, art, fmt="xls",
          scenario="客服部工单系统管理员卜子健 10 月 30 日为双十一扩容的 40 名知微客服外包坐席批量开账号后，"
                   "用老版 Excel 格式发给外包方的分配表，初始口令全部相同",
          planted=pl, risks=["plaintext_credential", "default_or_weak_password", "bulk_pii_exposure", "password_reuse"],
          features=["doc_properties"])


def _gray_release_et(c, ctx):
    rel = "产品部/屿集App 6.8灰度发布排期表.et"
    rows = [["日期", "平台", "灰度比例", "灰度人群", "开关键", "研发负责人", "产品负责人", "回滚条件"]]
    stages = [("10-09", "Android", "1%", "内部员工 + 白名单", "gray.app68.home_feed"),
              ("10-11", "Android", "5%", "华为、小米渠道新用户", "gray.app68.home_feed"),
              ("10-13", "iOS", "1%", "TestFlight 用户", "gray.app68.home_feed"),
              ("10-15", "全平台", "暂停", "支付网关故障，冻结发布", "—"),
              ("10-18", "Android", "20%", "全部渠道", "gray.app68.checkout_v2"),
              ("10-20", "iOS", "20%", "全部用户", "gray.app68.checkout_v2"),
              ("10-23", "全平台", "50%", "全部用户", "gray.app68.checkout_v2"),
              ("10-27", "全平台", "100%", "全部用户", "—")]
    for d, plat, pct, crowd, key in stages:
        rows.append(["2026-" + d, plat, pct, crowd, key, "苗苗" if plat == "Android" else "岑嘉懿", "禹晓萱",
                     "崩溃率 > 0.3% 或下单转化下降 > 2%"])
    rows += [[""], ["配置中心生产命名空间开关由 %s 操作；发布相关联系人电话见下（含 SRE 与客服值班）："
                    % ctx.SYS["conf"]["admin"]]]
    contacts = ("苗苗", "岑嘉懿", "禹晓萱", "司马辰", "卢景行", "麦嘉琪")
    for n in contacts:
        p = ctx.person(n)
        rows.append([n, p["title"], p["mobile"], p["email"]])
    art = xls.et_workbook(sheets=[{"name": "灰度排期", "rows": rows, "bold_rows": [0]}], title="App6.8灰度发布排期",
                          author="禹晓萱", company=ctx.ORG["full"], dt=dt(10, 8, 15))
    pl = [P("phone", ctx.person(n)["mobile"], "灰度排期 联系人区") for n in contacts]
    pl += [P("email", ctx.person(n)["email"], "灰度排期 联系人区") for n in contacts]
    pl += [P("account", ctx.SYS["conf"]["admin"], "灰度排期 表尾")]
    c.add(rel, art, fmt="et",
          scenario="增长产品经理禹晓萱用 WPS 表格排的屿集 App 6.8 分阶段灰度计划，10 月 15 日因支付故障暂停了一次，"
                   "表尾附了研发与产品联系人手机号",
          planted=pl, risks=["bulk_pii_exposure"], features=["doc_properties"])


def _idc_assets_ods(c, ctx):
    rel = "SRE/机房/栈桥云临屿一号机房资产清单.ods"
    rng = c.rng(rel)
    roles = ["K8s 工作节点", "K8s master", "MySQL 主库", "MySQL 从库", "Redis", "ClickHouse", "ES 热节点", "MinIO",
             "GPU 推理", "堡垒机"]
    rows = [["栈桥云临屿一号机房 B 列资产清单", "", "", "", "", "", ""],
            ["资产编号", "机柜 / U 位", "用途", "主机名", "管理 IP", "带外 MAC", "SN"]]
    macs = []
    for k in range(36):
        mac = ids.mac_address(rng, style="colon")
        macs.append(mac)
        role = roles[k % len(roles)]
        rows.append(["PY-SRV-%04d" % (1201 + k), "B%02d / U%02d" % (7 + k // 12, 2 + (k % 12) * 3), role,
                     "ly1-%s-%02d" % (["node", "master", "mysql", "mysql", "redis", "ck", "es", "minio", "gpu", "jump"]
                                      [k % 10], k // 10 + 1),
                     "10.81.250.%d" % (11 + k), mac, "SN%010d" % rng.randrange(10 ** 10)])
    rows.append(["备注：带外管理统一账号 ADMIN，B07—B09 机柜的旧服务器仍是出厂口令，新到货的 B10 机柜已改为 "
                 "Ipmi#Ly1-2026（栈桥云计算有限公司现场交接，滕书豪 11-05 签收）。", "", "", "", "", "", ""])
    sheets = [{"name": "资产", "rows": rows, "merges": [(0, 0, 0, 6)]},
              {"name": "进出记录", "rows": [["日期", "人员", "事由"], ["2026-08-14", "凌峰", "更换 GPU 节点风扇"],
                                         ["2026-11-05", "宁思远", "接收备件"]], "hidden": True}]
    art = make_ods(sheets, title="机房资产清单", author="滕书豪", created=dt(11, 5, 15))
    c.add(rel, art, fmt="ods",
          scenario="SRE 工程师滕书豪 11 月 5 日去机房接收备件时顺带用 LibreOffice 盘点的 B 列 36 台服务器资产清单，"
                   "表尾备注写了新机柜的带外管理口令",
          planted=[P("credential", "Ipmi#Ly1-2026", "资产 表尾备注", "B10 机柜带外管理口令"),
                   P("account", "ADMIN", "资产 表尾备注"),
                   P("mac", macs[0], "资产!F3"), P("mac", macs[1], "资产!F4"), P("mac", macs[2], "资产!F5"),
                   P("ip", "10.81.250.11", "资产!E3"), P("host", "ly1-mysql-01", "资产 D 列"),
                   P("person", "凌峰", "进出记录（隐藏表）"), P("organization", "栈桥云计算有限公司", "资产 表尾备注")],
          risks=["plaintext_credential", "privileged_account_exposure", "sensitive_hidden_content"],
          features=["merged_cells", "hidden_sheet", "doc_properties"])


def _topology_vsdx(c, ctx):
    rel = "架构/网络拓扑/生产网络与K8s集群拓扑（2026Q3）.vsdx"
    D, N, K = ctx.DEVICES, ctx.NET, ctx.K8S
    nodes = [
        {"id": "inet", "label": "互联网 / CDN\n%s" % N["cdn"], "shape": "ellipse"},
        {"id": "br", "label": "%s\n%s" % (D["border"]["name"], D["border"]["wan"]), "props": {"厂商": "Cisco"}},
        {"id": "fw", "label": "%s\n%s / %s" % (D["fw"]["name"], D["fw"]["ip"], D["fw"]["wan"]),
         "props": {"管理账号": "admin", "HA": "主备"}},
        {"id": "slb", "label": "%s\nVIP %s" % (D["slb"]["name"], D["slb"]["vip"])},
        {"id": "core", "label": "%s\n%s" % (D["core"]["name"], D["core"]["ip"]), "props": {"SNMP 写": ctx.PW["snmp_rw"]}},
        {"id": "k8s", "label": "%s\nPod %s / Svc %s" % (K["cluster"], N["pod"], N["service"]), "shape": "zone"},
        {"id": "api", "label": "kube-apiserver\n%s" % K["api"]},
        {"id": "db", "label": "存储区\n%s" % N["storage"], "shape": "zone"},
        {"id": "bd", "label": "大数据区\n%s" % N["bigdata"], "shape": "zone"},
        {"id": "vpn", "label": "%s\n%s" % (D["vpn"]["name"], D["vpn"]["host"])},
        {"id": "oa", "label": "办公网\n%s" % N["office"], "shape": "zone"},
    ]
    edges = [("inet", "br"), ("br", "fw"), ("fw", "slb"), ("fw", "vpn"), ("slb", "k8s"), ("fw", "core"),
             ("core", "k8s"), ("core", "db"), ("core", "bd"), ("k8s", "api"), ("core", "oa")]
    art = make_vsdx(nodes, [{"source": a, "target": b, "arrow": True} for a, b in edges], name="生产拓扑",
                    title="生产网络与K8s集群拓扑", author="聂远", company=ctx.ORG["full"], created=dt(8, 28, 10))
    c.add(rel, art, fmt="vsdx",
          scenario="SRE 网络工程师聂远 8 月底公开桶事件复盘后重画的生产网络与 K8s 集群拓扑，核心交换机形状数据里"
                   "填了 SNMP 写团体名",
          planted=[P("credential", ctx.PW["snmp_rw"], "核心交换机形状数据", "SNMP 写团体名"),
                   P("ip", D["fw"]["wan"], "防火墙形状"), P("ip", D["slb"]["vip"], "SLB 形状"),
                   P("host", D["vpn"]["host"], "VPN 形状"), P("cidr", N["cdn"], "互联网形状"),
                   P("cidr", N["bigdata"], "大数据区形状"), P("url", K["api"], "apiserver 形状")],
          risks=["plaintext_credential", "password_reuse"], features=["doc_properties"])


def _callchain_drawio(c, ctx):
    rel = "架构/微服务调用链与App网关路由.drawio"
    S = ctx.SYS
    pages = [
        {"name": "下单链路", "nodes": [
            {"id": "app", "label": "屿集 App", "shape": "ellipse"},
            {"id": "gw", "label": "App 网关\n%s" % S["appgw"]["host"]},
            {"id": "uc", "label": "用户中心\n%s" % S["ucenter"]["host"]},
            {"id": "ord", "label": "订单服务\n%s" % S["order"]["host"]},
            {"id": "pay", "label": "支付网关\n%s" % S["pay"]["host"]},
            {"id": "risk", "label": "风控引擎\n%s" % S["risk"]["host"],
             "props": {"运维账号": S["risk"]["admin"], "口令": S["risk"]["pw"]}},
            {"id": "hl", "label": "汇岚支付\ngw.%s" % ctx.VENDOR["汇岚支付"]["domain"], "shape": "ellipse"}],
         "edges": [{"source": "app", "target": "gw", "arrow": True}, {"source": "gw", "target": "uc", "label": "鉴权"},
                   {"source": "gw", "target": "ord", "arrow": True}, {"source": "ord", "target": "risk", "label": "下单风控"},
                   {"source": "ord", "target": "pay", "arrow": True},
                   {"source": "pay", "target": "hl", "arrow": True, "dashed": True, "label": "回调"}]},
        {"name": "推荐链路", "nodes": [
            {"id": "rec", "label": "推荐服务\n%s" % S["rec"]["host"]},
            {"id": "mil", "label": "Milvus 向量库\n10.81.30.18:19530"},
            {"id": "dw", "label": "数据仓库\n%s" % S["dw"]["host"]}],
         "edges": [{"source": "rec", "target": "mil", "label": "召回"},
                   {"source": "dw", "target": "rec", "dashed": True, "label": "T+1 特征"}]},
    ]
    art = make_drawio(pages=pages, dt=dt(9, 18, 14))
    c.add(rel, art, fmt="drawio",
          scenario="架构师谭一鸣 9 月为配置中心迁移梳理的下单与推荐两条调用链（draw.io 两页），风控引擎节点属性里"
                   "顺手记了运维账号口令",
          planted=[P("credential", S["risk"]["pw"], "下单链路页 风控引擎节点属性", "风控引擎 risk_ops 口令"),
                   P("account", S["risk"]["admin"], "风控引擎节点属性"), P("host", S["pay"]["host"], "支付网关节点"),
                   P("host", "gw." + ctx.VENDOR["汇岚支付"]["domain"], "汇岚支付节点"),
                   P("ip", "10.81.30.18", "推荐链路页 Milvus 节点"), P("business_system", S["rec"]["name"], "推荐链路页")],
          risks=["plaintext_credential", "privileged_account_exposure"], features=[])
