"""纯文本、文档类文本、表格文本、日志与结构化配置（芃屿科技）。"""
from __future__ import annotations

import base64
import datetime as _dt
import json

from fmtkit import ids
from fmtkit import textfmt as T
from fmtkit.opsfmt import write_plist

from ._util import MARK, P, dt


def build(c, ctx):
    _d11_night_handover_gbk(c, ctx)
    _ldap_export_utf16(c, ctx)
    _order_readme_md(c, ctx)
    _logging_onboard_rst(c, ctx)
    _gateway_deploy_adoc(c, ctx)
    _jump_hosts_noext(c, ctx)
    _paygw_dockerfile(c, ctx)
    _signup_csv_gbk(c, ctx)
    _vpn_audit_csv(c, ctx)
    _rec_feature_tsv(c, ctx)
    _kefu_ops_log(c, ctx)
    _gateway_access_log(c, ctx)
    _paygw_incident_log(c, ctx)
    _k8s_audit_log(c, ctx)
    _build_agent_log(c, ctx)
    _login_risk_log(c, ctx)
    _configs(c, ctx)


def _walk(rng, start, n, lo, hi):
    t = start
    for _ in range(n):
        t = t + _dt.timedelta(seconds=rng.randrange(lo, hi))
        yield t


# ---------------------------------------------------------------------- 文档类文本
def _d11_night_handover_gbk(c, ctx):
    rel = "客服部/交接/双十一夜班交接记录（11-11 客服作战室）.txt"
    K = ctx.SYS["kefu"]
    lines = [
        "双十一客服夜班交接记录    2026-11-11 08:00",
        "交班：麦嘉琪（客服主管）    接班：戚婉婷（质检）    " + MARK,
        "",
        "一、夜间数据",
        "  进线 18,642 通，在线咨询 52,307 条，平均接起时长 14 秒，最高排队 211 人（00:20 前后）。",
        "  支付相关咨询占 27%，主要是“已扣款订单显示待支付”，01:10 后随支付回调恢复明显下降。",
        "",
        "二、系统情况",
        "  1. 工单系统 %s 在 00:05—00:18 响应慢，SRE 宁思远重启了应用池，又把备用机 KF-APP02 切进负载后恢复。" % K["host"],
        "  2. 夜里给知微新坐席临时开了 6 个账号 kf0141—kf0146，初始口令沿用 %s，白班请让他们改掉。" % ctx.PW["kefu"],
        "  3. 工单系统超级管理员 %s 的口令 %s，卜子健出差，夜里我用它解过两次锁，白班请提醒他改。" % (K["admin"], K["pw"]),
        "  4. 软电话客户端在 3 台坐席电脑上掉线，已重装，配置文件放在桌面“坐席工具”目录。",
        "",
        "三、需要白班跟进",
        "  - 重复扣款退款 37 单待资金结算连若曦复核，用户已承诺 24 小时内到账。",
        "  - 一位用户称收到冒充客服的诈骗电话，对方能说出订单号和收货地址，已转安全部佟一帆。",
        "  - 外包坐席 ZW1137 在聊天里给用户发了完整手机号，质检已截图，请按违规流程处理。",
        "",
        "交班人：麦嘉琪  %s" % ctx.person("麦嘉琪")["mobile"],
    ]
    art = T.write_text("\n".join(lines), encoding="gbk", crlf=True)
    c.add(rel, art, fmt="txt",
          scenario="客服主管麦嘉琪双十一夜班结束时在作战室电脑上用记事本写的交接记录（ANSI 编码），"
                   "写进了工单系统超级管理员口令和新坐席初始口令",
          planted=[P("credential", K["pw"], "二、第 3 条", "客服工单系统 kefu_admin 口令"),
                   P("credential", ctx.PW["kefu"], "二、第 2 条", "外包坐席初始口令"),
                   P("account", K["admin"], "二、第 3 条"), P("account", "kf0141", "二、第 2 条"),
                   P("host", K["host"], "二、第 1 条"), P("phone", ctx.person("麦嘉琪")["mobile"], "末行"),
                   P("person", "连若曦", "三")],
          risks=["plaintext_credential", "privileged_account_exposure", "default_or_weak_password", "password_reuse"],
          features=["non_utf8_encoding"])


def _ldap_export_utf16(c, ctx):
    rel = "SSO/LDAP全员账号导出（迁移核对用）.txt"
    lines = ['"uid","cn","ou","mail","mobile","employeeNumber","description"']
    for s in ctx.STAFF:
        lines.append('"%s","%s","%s","%s","%s","%s","%s"' % (s["account"], s["name"], s["dept"], s["email"],
                                                              s["mobile"], s["emp_id"], s["title"]))
    bind_pw = "Bind#Svc-ldap22"
    lines.append('"svc-ldap-bind","LDAP 绑定服务账号","系统账号","","","","绑定口令 %s，Jenkins、Grafana、Harbor 共用"'
                 % bind_pw)
    lines.append('"svc-kefu-sync","客服同步服务账号","系统账号","","","","初始口令 %s 未改"' % ctx.PW["ldap_init"])
    art = T.write_text("\n".join(lines), encoding="utf-16", bom=True, crlf=True)
    pl = [P("credential", bind_pw, "svc-ldap-bind 行 description", "LDAP 绑定服务账号口令"),
          P("credential", ctx.PW["ldap_init"], "svc-kefu-sync 行 description", "LDAP 账号统一初始口令"),
          P("account", "svc-ldap-bind", "倒数第二行")]
    for s in ctx.STAFF[:12]:
        pl += [P("person", s["name"], "%s 行" % s["account"]), P("email", s["email"], "%s 行" % s["account"]),
               P("phone", s["mobile"], "%s 行" % s["account"])]
    c.add(rel, art, fmt="txt",
          scenario="安全部佟一帆 9 月为 SSO 迁移核对账号，在 Windows 上用 PowerShell 导出 LDAP 全员与系统账号"
                   "（Out-File 默认 UTF-16），系统账号的描述字段里写着口令",
          planted=pl, risks=["bulk_pii_exposure", "plaintext_credential", "password_reuse"],
          features=["non_utf8_encoding"])


def _order_readme_md(c, ctx):
    rel = "平台研发部/order-service/README.md"
    O = ctx.SYS["order"]
    blocks = [
        ("p", "订单服务（order-service）负责下单、订单状态机与超时关单，部署在 prod-trade 命名空间，"
              "按 user_id 分 16 个库。负责人覃宇航。"),
        ("h2", "本地运行"),
        ("code", "docker compose -f deploy/local/compose.yml up -d mysql redis\n"
                 "export SPRING_PROFILES_ACTIVE=local\n./gradlew bootRun", "bash"),
        ("h2", "环境与数据库"),
        ("table", ["环境", "地址", "账号", "说明"],
         [["local", "127.0.0.1:3306", "root", "口令 local123，本地容器"],
          ["staging", "10.81.40.131:3306", "order_rw", "口令见配置中心 staging"],
          ["prod", "10.81.40.31—46:3306", O["admin"], "口令已迁配置中心；旧口令 %s 9 月 12 日后失效" % O["pw"]]]),
        ("h2", "常见问题"),
        ("ul", ["启动时报 Access denied：多半是配置中心令牌过期，向架构组申请新的应用令牌。",
                "超时关单任务只在 order-job 部署中运行，不要在本地开启 order.job.enabled。",
                "大促前压测请使用 x-py-stress=1 头，压测数据会写入影子库 order_shadow_*。"]),
        ("h2", "联系"),
        ("p", "覃宇航 %s，值班群“订单服务-生产”。" % ctx.person("覃宇航")["email"]),
    ]
    art = T.write_md(blocks, title="order-service")
    c.add(rel, art, fmt="md",
          scenario="订单服务仓库根目录的 README，覃宇航 9 月迁移配置中心时在表格里写了“即将失效”的生产旧口令，至今仍有效",
          planted=[P("credential", O["pw"], "环境与数据库表 prod 行", "订单分库 order_rw 口令"),
                   P("credential", "local123", "环境与数据库表 local 行", "本地容器 root 口令"),
                   P("account", "root", "环境与数据库表 local 行", "本地容器管理员账号"),
                   P("account", O["admin"], "表格 prod 行"), P("ip", "10.81.40.131", "表格 staging 行"),
                   P("email", ctx.person("覃宇航")["email"], "联系")],
          risks=["plaintext_credential", "password_reuse", "default_or_weak_password", "privileged_account_exposure"], features=[])


def _logging_onboard_rst(c, ctx):
    rel = "SRE/文档/日志平台接入手册.rst"
    L = ctx.SYS["log"]
    blocks = [
        ("p", "本文说明业务服务如何把日志接入日志平台（Elasticsearch + Kibana），适用于 K8s 内服务与少量虚机服务。"),
        ("h2", "接入方式"),
        ("ol", ["K8s 服务：标准输出 JSON 日志，由 DaemonSet 形式的 Filebeat 采集，按 namespace 建索引。",
                "虚机服务：在主机上安装 Filebeat，使用下文配置片段。",
                "审计类日志（登录、支付、导出）单独写 audit-* 索引，保留 365 天。"]),
        ("h2", "虚机 Filebeat 配置片段"),
        ("code", "output.elasticsearch:\n  hosts: [\"https://%s:9200\"]\n  username: \"%s\"\n  password: \"%s\"\n"
                 "  ssl.verification_mode: none" % (L["ip"], L["admin"], L["pw"]), "yaml"),
        ("p", "上面用的是超级用户，仅供首次联调。联调完成后请到 Kibana 为服务单独创建 writer 角色账号。"),
        ("h2", "索引与保留"),
        ("table", ["索引", "热数据", "冷数据", "负责人"],
         [["app-*", "7 天", "120 天", "宁思远"], ["audit-*", "30 天", "365 天", "佟一帆"], ["k8s-*", "3 天", "30 天", "凌峰"]]),
    ]
    art = T.write_rst(blocks, title="日志平台接入手册")
    c.add(rel, art, fmt="rst",
          scenario="SRE 宁思远维护的日志平台接入手册（Sphinx 文档），虚机 Filebeat 配置示例直接用了 elastic 超级用户口令",
          planted=[P("credential", L["pw"], "虚机 Filebeat 配置片段 password", "日志平台 elastic 超级用户口令"),
                   P("account", L["admin"], "配置片段 username"), P("url", "https://%s:9200" % L["ip"], "配置片段 hosts")],
          risks=["plaintext_credential", "password_reuse", "privileged_account_exposure"], features=[])


def _gateway_deploy_adoc(c, ctx):
    rel = "平台研发部/app-gateway/docs/部署手册.adoc"
    G = ctx.SYS["appgw"]
    admin_key = "edd1c9f0-3433-5f13-6f87-ad84b625c8f1"
    blocks = [
        ("p", "App 网关基于 APISIX，承接屿集 App 全部 /api 流量，前面是机房 SLB，后面是 K8s 内各服务的 Service。"),
        ("h2", "部署拓扑"),
        ("ul", ["生产 72 个实例，分布在 pool-user 节点池，etcd 与 K8s 控制面共用。",
                "Admin API 只监听 9180 端口，原则上只允许堡垒机访问。",
                "插件配置由配置中心下发，路由变更走 GitOps 仓库 app-gateway-routes。"]),
        ("h2", "Admin API"),
        ("code", "curl http://%s:9180/apisix/admin/routes -H 'X-API-KEY: %s'" % (G["ip"], admin_key), "bash"),
        ("p", "注意：上面的 admin key 是安装默认值，等保测评已经提了，计划 12 月随 APISIX 升级一起替换。"
              "网关运维账号 %s / %s 用于 Dashboard 登录。" % (G["admin"], G["pw"])),
        ("h2", "发布"),
        ("ol", ["在 GitOps 仓库提交路由变更并通过评审。", "ArgoCD 同步到 staging，冒烟通过后再同步 prod。",
                "生产同步后观察 10 分钟网关 5xx 与 P99。"]),
    ]
    art = T.write_adoc(blocks, title="App 网关部署手册", author="谭一鸣")
    c.add(rel, art, fmt="adoc",
          scenario="架构师谭一鸣写的 App 网关（APISIX）部署手册 AsciiDoc，Admin API 示例里是安装默认的 admin key，"
                   "还写了 Dashboard 运维账号口令",
          planted=[P("credential", admin_key, "Admin API 代码块", "APISIX 默认 admin key"),
                   P("credential", G["pw"], "Admin API 说明段", "App 网关 Dashboard gw-ops 口令"),
                   P("account", G["admin"], "Admin API 说明段"), P("ip", G["ip"], "Admin API 代码块")],
          risks=["plaintext_credential", "privileged_account_exposure"], features=[])


def _jump_hosts_noext(c, ctx):
    rel = "SRE/jump/etc/hosts"
    S = ctx.SYS
    lines = ["127.0.0.1   localhost", "::1         localhost ip6-localhost", "",
             "# 堡垒机本地解析，DNS 故障时兜底（凌峰 2026-05 K8s 升级前加）"]
    for k in ("ucenter", "pay", "conf", "oss", "log", "mon", "ci", "k8s", "dw", "registry", "sso", "kefu", "risk"):
        lines.append("%-14s%s" % (S[k]["ip"], S[k]["host"]))
    for i, m in enumerate(ctx.K8S["masters"], 1):
        lines.append("%-14smaster-%d.%s" % (m, i, ctx.D))
    lines += ["10.81.40.11   ucenter-db01.%s" % ctx.D, "10.81.40.21   pay-db01.%s" % ctx.D,
              "# 汇岚支付专线", "198.51.100.66  gw.%s" % ctx.VENDOR["汇岚支付"]["domain"]]
    art = T.write_noext("\n".join(lines) + "\n")
    c.add(rel, art, fmt="noext",
          scenario="容器平台负责人凌峰 5 月 K8s 升级前为防 DNS 故障在堡垒机 /etc/hosts 里写的兜底解析，"
                   "列全了生产核心系统和数据库主机",
          planted=[P("host", S[k]["host"], "hosts") for k in ("ucenter", "pay", "sso", "dw")] +
                  [P("ip", "198.51.100.66", "汇岚支付专线行"), P("host", "ucenter-db01." + ctx.D, "hosts"),
                   P("ip", ctx.K8S["masters"][1], "master-2 行")],
          risks=[], features=[])


def _paygw_dockerfile(c, ctx):
    rel = "平台研发部/pay-gateway/Dockerfile"
    reg = ctx.SYS["registry"]["host"]
    body = "\n".join([
        "FROM %s/base/eclipse-temurin:21-jre" % reg,
        "LABEL maintainer=\"che.yutong@%s\" service=\"pay-gateway\"" % ctx.D,
        "WORKDIR /app",
        "COPY build/libs/pay-gateway.jar /app/app.jar",
        "COPY deploy/certs/huilan-client.p12 /app/certs/",
        "# 临时：10·15 之后为了快速回滚把通道参数写死，配置中心迁移完成后删掉",
        "ENV HUILAN_GW=https://gw.%s/v3" % ctx.VENDOR["汇岚支付"]["domain"],
        "ENV HUILAN_MCH_ID=896002137781",
        "ENV HUILAN_P12_PASS=Hl#Client-p12",
        "ENV REDIS_HOST=10.81.40.71 REDIS_PORT=6379",
        "ENV JAVA_OPTS=\"-Xms2g -Xmx2g -XX:+UseZGC\"",
        "EXPOSE 8080 9404",
        "USER 10001",
        "ENTRYPOINT [\"sh\", \"-c\", \"java $JAVA_OPTS -jar /app/app.jar\"]",
    ]) + "\n"
    art = T.write_noext(body)
    c.add(rel, art, fmt="noext",
          scenario="支付网关开发车雨桐 10·15 故障后为快速回滚临时把通道参数写进 Dockerfile 的版本，"
                   "通道客户端证书口令以 ENV 形式进了镜像层",
          planted=[P("credential", "Hl#Client-p12", "ENV HUILAN_P12_PASS", "汇岚支付客户端证书口令"),
                   P("url", "https://gw.%s/v3" % ctx.VENDOR["汇岚支付"]["domain"], "ENV HUILAN_GW"),
                   P("host", reg, "FROM"), P("email", "che.yutong@" + ctx.D, "LABEL")],
          risks=["plaintext_credential"], features=[])


# ---------------------------------------------------------------------- 表格文本
def _signup_csv_gbk(c, ctx):
    rel = "产品部/运营导出/国庆拉新活动注册用户明细.csv"
    rng = c.rng(rel)
    rows, recs = [], []
    channels = ["老带新", "抖音信息流", "地铁广告二维码", "应用商店搜索", "小程序分享"]
    # 渠道与注册日按投放节奏加权，日期分布与奖励状态不再均匀
    ch_w = [22, 34, 16, 17, 11]
    day_w = [96, 88, 62, 45, 58, 51, 42]
    state_w = ["已发券"] * 7 + ["风控拦截"] * 3
    for k in range(560):
        n, mob = ids.person_name(rng), ids.mobile(rng)
        inv = "PYX%06d" % rng.randrange(10 ** 6)
        day = rng.choices(range(1, 8), weights=day_w)[0]
        t = _dt.datetime(2026, 10, day, rng.randrange(24), rng.randrange(60), rng.randrange(60))
        ip = "10.81.%d.%d" % (100 + rng.randrange(4), 2 + rng.randrange(250)) if rng.random() < 0.015 else ids.doc_ip(rng)
        rows.append([t.strftime("%Y-%m-%d %H:%M:%S"), "U%010d" % (3200000000 + k * 613), n, mob,
                     rng.choices(channels, weights=ch_w)[0], inv, ip, rng.choice(state_w)])
        recs.append((n, mob))
    art = T.write_csv(rows, header=["注册时间", "user_id", "昵称", "手机号", "渠道", "邀请码", "注册 IP", "奖励状态"],
                      encoding="gbk")
    pl = []
    for k, (n, mob) in enumerate(recs[:25]):
        pl += [P("person", n, "第 %d 行" % (k + 2)), P("phone", mob, "第 %d 行" % (k + 2))]
    c.add(rel, art, fmt="csv",
          scenario="增长产品经理禹晓萱 10 月 9 日从运营后台导出、用 Excel 另存为 ANSI CSV 发给数据部核对奖励的"
                   "国庆拉新注册明细（560 人），含完整手机号",
          planted=pl, risks=["bulk_pii_exposure"], features=["large_table", "non_utf8_encoding"])


def _vpn_audit_csv(c, ctx):
    rel = "安全部/VPN登录审计导出（2026年10月）.csv"
    rng = c.rng(rel)
    users = [s["account"] for s in ctx.STAFF[:18]] + ["zw-vendor01", "hengan-pt01", "zhanqiao-ops"]
    rows = []
    auth = ["SSO+TOTP", "SSO+TOTP", "SSO+TOTP", "客户端证书"]
    term = ["macOS 15 / 客户端 5.2", "Windows 11 / 客户端 5.2", "iOS 18 / 移动版", "Windows 10 / 客户端 4.9"]
    for k in range(260):
        u = users[rng.randrange(len(users))]
        t = _dt.datetime(2026, 10, 1 + k % 31, rng.randrange(24), rng.randrange(60))
        ok = rng.random() > 0.08
        rows.append([t.strftime("%Y-%m-%d %H:%M"), u, auth[k % 4] if not u.startswith(("zw-", "hengan", "zhanqiao")) else "本地账号",
                     ids.doc_ip(rng), "10.81.200.%d" % (10 + k % 200) if ok else "-", term[k % 4],
                     "放行" if ok else "TOTP 不匹配" if k % 2 else "LDAP 口令错误", rng.randrange(3, 480) if ok else 0])
    rows.append(["2026-10-29 03:14", "hengan-pt01", "本地账号", "198.51.100.40", "10.81.200.250", "Kali / openconnect 9.12",
                 "放行", 211])
    art = T.write_csv(rows, header=["登录时间", "SSO账号", "认证方式", "客户端公网IP", "隧道内地址", "终端与客户端版本",
                                    "网关判定", "在线分钟"])
    c.add(rel, art, fmt="csv",
          scenario="安全运营佟一帆从 SSL VPN 设备导出的 10 月登录审计，用来核查渗透测试结束后衡安测试账号是否仍在使用",
          planted=[P("account", "hengan-pt01", "末行"), P("ip", "198.51.100.40", "末行"), P("account", "zhanqiao-ops", "账号列"),
                   P("ip", "10.81.200.250", "末行")],
          risks=[], features=[])


def _rec_feature_tsv(c, ctx):
    rel = "数据部/推荐模型/用户特征样本（dws_user_profile 抽样）.tsv"
    rng = c.rng(rel)
    head = ["# " + MARK, "# 来源：clickhouse://%s:%s@%s:9000/dws（荀立 2026-07 抽样 240 行）"
            % (ctx.SYS["dw"]["admin"], ctx.SYS["dw"]["pw"], ctx.SYS["dw"]["ip"])]
    rows = []
    macs = []
    for k in range(240):
        mac = ids.mac_address(rng, style="colon")
        macs.append(mac)
        rows.append(["U%010d" % (3000000000 + k * 4421), mac, ["临屿", "杭州", "宁波", "苏州", "上海"][k % 5],
                     rng.randrange(18, 60), round(rng.random() * 3000, 2), rng.randrange(0, 40),
                     "|".join(sorted(rng.sample(["数码", "母婴", "生鲜", "美妆", "家居", "图书", "运动"], 3)))])
    tsv = T.write_tsv(rows, header=["user_id", "device_mac", "city", "age", "gmv_90d", "click_7d", "top_cats"])
    art = T.write_text("\n".join(head) + "\n" + tsv.data.decode("utf-8").split("\n", 1)[1], ext="tsv")
    c.add(rel, art, fmt="tsv",
          scenario="算法工程师荀立 7 月从数仓抽 240 名用户的画像特征给推荐模型做离线评估的样本，"
                   "文件头注释里留着带口令的 ClickHouse 连接串",
          planted=[P("connection_string", "clickhouse://%s:%s@%s:9000/dws" % (ctx.SYS["dw"]["admin"], ctx.SYS["dw"]["pw"],
                                                                           ctx.SYS["dw"]["ip"]), "文件头注释"),
                   P("mac", macs[0], "第 1 行 device_mac"), P("mac", macs[1], "第 2 行 device_mac"),
                   P("mac", macs[2], "第 3 行 device_mac")],
          risks=["plaintext_credential"], features=[])


# ---------------------------------------------------------------------- 日志
def _kefu_ops_log(c, ctx):
    rel = "客服部/日志/kefu-ticket-ops-20261111.log"
    rng = c.rng(rel)
    seats = ["kf%04d" % k for k in range(101, 147)]
    acts = ["查看工单 KF-20261111-%06d", "回复用户 工单 KF-20261111-%06d", "转派支付专线 KF-20261111-%06d",
            "下载附件 身份证照片 KF-20261111-%06d", "关闭工单 KF-20261111-%06d", "发起外呼 工单 KF-20261111-%06d"]
    recs = []
    tno = 310022 + rng.randrange(60)          # 工单号按序递增（当天流水）
    for t in _walk(rng, _dt.datetime(2026, 11, 11, 0, 0, 2), 228, 20, 200):
        i = rng.randrange(len(acts))
        tno += rng.randrange(1, 5)
        recs.append((t, "WARN" if i == 3 else "INFO", seats[rng.randrange(len(seats))], acts[i] % tno))
    recs += [(_dt.datetime(2026, 11, 11, 1, 22, 40), "WARN", "kefu_admin", "解锁坐席 kf0137（连续 5 次口令错误）"),
             (_dt.datetime(2026, 11, 11, 1, 23, 5), "INFO", "kefu_admin",
              "重置坐席 kf0137 口令为 %s" % ctx.PW["kefu"]),
             (_dt.datetime(2026, 11, 11, 3, 40, 12), "WARN", "kf0122", "批量导出 工单 186 张（含用户手机号），来源 10.81.104.37")]
    recs.sort(key=lambda r: r[0])
    art = T.write_log(recs, fmt="{ts} {level:<5} 操作员:{source} {message}", millis=False, encoding="gbk", crlf=True)
    c.add(rel, art, fmt="log",
          scenario="客服工单系统（Windows 服务器上的 .NET 程序）11 月 11 日写的坐席操作日志（ANSI 编码），"
                   "管理员重置口令时把新口令也记进了日志",
          planted=[P("credential", ctx.PW["kefu"], "01:23:05 行", "坐席重置口令"), P("account", "kf0137", "01:22:40 行"),
                   P("account", "kefu_admin", "01:22:40 行"), P("ip", "10.81.104.37", "03:40:12 行")],
          risks=["plaintext_credential", "password_reuse", "default_or_weak_password", "privileged_account_exposure"],
          features=["non_utf8_encoding"])


def _gateway_access_log(c, ctx):
    rel = "日志/app-gateway/access-20261015-2040.log"
    rng = c.rng(rel)
    paths = ["/api/v3/home/feed", "/api/v3/order/create", "/api/v3/order/detail", "/api/v3/user/profile",
             "/api/v3/rec/list", "/api/v3/coupon/claim"]
    uas = ["Yuji/6.7.2 (Android 14; MI 13)", "Yuji/6.7.2 (Android 13; Redmi K60)",
           "Yuji/6.7.1 (iOS 18.1; iPhone 15,1)", "Yuji/6.7.1 (iOS 17.6; iPhone 14,7)",
           "YujiH5/3.2 (MicroMessenger/8.0.49)", "Yuji/6.7.2 (Android 14; PGT-AN10)"]
    lines = []
    t = _dt.datetime(2026, 10, 15, 20, 40, 0)
    # 支付回调只来自汇岚专线地址段（198.51.100.64/29），UA 为 HuilanNotify
    for k in range(236):
        t = t + _dt.timedelta(milliseconds=rng.randrange(80, 2400))
        if rng.random() < 0.12:
            st = 504 if rng.random() < 0.45 else (200 if rng.random() < 0.7 else 500)
            lines.append('198.51.100.%d - - [%s +0800] "POST /api/v3/pay/notify/huilan HTTP/1.1" %d %d "-" '
                         '"HuilanNotify/2.3" rt=%.3f upstream=172.20.3.%d:8080'
                         % (64 + rng.randrange(6), t.strftime("%d/%b/%Y:%H:%M:%S"), st,
                            rng.randrange(40, 220), rng.random() * (3.2 if st != 200 else 0.4),
                            rng.randrange(1, 40)))
            continue
        p = paths[rng.randrange(len(paths))]
        ua = uas[rng.randrange(len(uas))]
        st = 200 if rng.random() > 0.08 else 401
        lines.append('%s - - [%s +0800] "POST %s HTTP/1.1" %d %d "-" "%s" rt=%.3f upstream=172.20.%d.%d:8080'
                     % (ids.doc_ip(rng), t.strftime("%d/%b/%Y:%H:%M:%S"), p, st, rng.randrange(80, 9000), ua,
                        rng.random() * 0.3, rng.randrange(1, 60), rng.randrange(2, 250)))
    tok = "pyat_3f8c1e0b9d27a64c51e8"
    lines.insert(118, '198.51.100.66 - - [15/Oct/2026:20:47:31 +0800] "GET /api/v3/pay/notify/huilan/replay?'
                      'access_token=%s&mch=896002137781 HTTP/1.1" 200 41 "-" "HuilanNotify/2.3" rt=0.012' % tok)
    art = T.write_text("\n".join(lines) + "\n", ext="log", marker_prefix="# ")
    c.add(rel, art, fmt="log",
          scenario="App 网关 10 月 15 日 20:40 起的访问日志切片，被支付网关故障复盘引用；汇岚支付重放回调时"
                   "把内部访问令牌放在了查询串里",
          planted=[P("credential", tok, "20:47:31 行 access_token", "支付回调重放接口访问令牌"),
                   P("ip", "198.51.100.66", "20:47:31 行"), P("account", "896002137781", "20:47:31 行 mch（商户号）")],
          risks=["plaintext_credential"], features=[])


def _paygw_incident_log(c, ctx):
    rel = "日志/pay-gateway/pay-gateway-2026-10-15.log"
    rng = c.rng(rel)
    recs = []
    # 等待线程数随连接池耗尽过程爬升，21:05 扩容后回落
    def curve(k, n):
        p = k / max(1, n - 1)
        if p < 0.24:
            return 2 + int(p * 260)
        if p < 0.62:
            return 60 + int((p - 0.24) * 1500)
        return int(640 * (1.0 - (p - 0.62) / 0.38)) + rng.randrange(6, 40)
    total = 232
    for k, t0 in enumerate(_walk(rng, _dt.datetime(2026, 10, 15, 20, 30, 0), total, 1, 20)):
        t = t0 + _dt.timedelta(milliseconds=rng.randrange(1000))
        if t < _dt.datetime(2026, 10, 15, 20, 41):
            recs.append((t, "INFO", "c.p.pay.notify.HuilanNotifyHandler",
                         "notify ok order=PO261015%08d cost=%dms" % (rng.randrange(10 ** 8), rng.randrange(40, 300))))
        elif t < _dt.datetime(2026, 10, 15, 21, 5):
            if rng.random() < 0.68:
                recs.append((t, "ERROR", "c.p.pay.notify.HuilanNotifyHandler",
                             "notify failed order=PO261015%08d: Could not get a resource from the pool (wait=%dms)"
                             % (rng.randrange(10 ** 8), rng.randrange(800, 5000))))
            else:
                recs.append((t, "WARN", "o.s.d.r.c.RedisConnectionFactory",
                             "pool active=200 idle=0 waiters=%d" % curve(k, total)))
        else:
            recs.append((t, "INFO", "c.p.pay.notify.HuilanNotifyHandler",
                         "notify ok order=PO261015%08d cost=%dms" % (rng.randrange(10 ** 8), rng.randrange(40, 300))))
    recs.append((_dt.datetime(2026, 10, 15, 21, 5, 12) + _dt.timedelta(milliseconds=318), "DEBUG",
                 "c.p.pay.config.RedisConfig",
                 "init redis pool host=10.81.40.71 port=6379 password=%s maxTotal=600" % ctx.PW["redis"]))
    recs.append((_dt.datetime(2026, 10, 15, 21, 5, 14) + _dt.timedelta(milliseconds=742), "ERROR",
                 "c.p.pay.config.SecretLoader",
                 "pyconf token expired, fallback to env PAY_DB_URL=jdbc:mysql://10.81.40.21:3306/paydb"))
    recs.sort(key=lambda r: r[0])
    art = T.write_log(recs, fmt="{ts} {level:<5} [pay-gateway-6c9f7d8b44-q2wzt] {source} - {message}", millis=True)
    c.add(rel, art, fmt="log",
          scenario="10·15 故障期间支付网关 Pod 的应用日志，21:05 重启时临时把日志级别调成 DEBUG，Redis 口令被打印了出来",
          planted=[P("credential", ctx.PW["redis"], "21:05:12 DEBUG 行", "生产 Redis requirepass"),
                   P("connection_string", "jdbc:mysql://10.81.40.21:3306/paydb", "21:05:14 行"),
                   P("ip", "10.81.40.71", "21:05:12 行")],
          risks=["plaintext_credential", "password_reuse"], features=[])


def _k8s_audit_log(c, ctx):
    rel = "日志/k8s/kube-apiserver-audit-20261029.log"
    rng = c.rng(rel)
    # 每个主体只做与其角色相符的操作；deployments 走 /apis/apps/v1，lease 走 coordination.k8s.io
    S = [
        ("system:serviceaccount:prod-trade:order-service", "10.81.60.31", "order-service/v2.3.1 spring-boot-kube", [
            ("get", "/api/v1/namespaces/prod-trade/configmaps/order-config", 200),
            ("list", "/api/v1/namespaces/prod-trade/pods", 200),
            ("get", "/apis/apps/v1/namespaces/prod-trade/deployments/order-service", 200),
            ("patch", "/apis/apps/v1/namespaces/prod-trade/deployments/order-service", 200),
            ("get", "/api/v1/namespaces/prod-trade/secrets/order-db", 403),
            ("get", "/apis/coordination.k8s.io/v1/namespaces/prod-trade/leases/order-job-leader", 200),
        ]),
        ("system:serviceaccount:prod-user:ucenter", "10.81.60.44", "ucenter-api/v1.24.2", [
            ("get", "/api/v1/namespaces/prod-user/configmaps/ucenter-config", 200),
            ("list", "/api/v1/namespaces/prod-user/secrets", 200),
            ("get", "/apis/apps/v1/namespaces/prod-user/deployments/ucenter-api", 200),
        ]),
        ("system:serviceaccount:monitoring:prometheus", "10.81.60.51", "prometheus-config-reloader/0.75", [
            ("list", "/api/v1/namespaces/monitoring/pods", 200),
            ("get", "/api/v1/nodes/10.81.60.31", 200),
            ("list", "/api/v1/endpoints", 200),
            ("list", "/apis/apps/v1/deployments", 403),
        ]),
        ("system:serviceaccount:argocd:argocd-application-controller", "10.81.60.22", "argocd-server/v2.11.3", [
            ("get", "/apis/argoproj.io/v1alpha1/namespaces/argocd/applications/order-service", 200),
            ("patch", "/apis/argoproj.io/v1alpha1/namespaces/argocd/applications/order-service", 200),
            ("list", "/apis/apps/v1/namespaces/prod-trade/deployments", 200),
        ]),
        ("ling.feng", "10.81.100.32", "kubectl/v1.30.4 (windows/amd64) kubernetes/9f4ba9d", [
            ("get", "/apis/apps/v1/namespaces/prod-trade/deployments/order-service", 200),
            ("get", "/apis/apps/v1/namespaces/prod-rec/statefulsets/rec-online", 200),
        ]),
        ("chu.xinghe", "10.81.100.57", "kubectl/v1.30.4 (linux/amd64) kubernetes/9f4ba9d", [
            ("list", "/api/v1/namespaces/prod-trade/pods", 403),
            ("get", "/apis/apps/v1/namespaces/prod-user/deployments/ucenter-api", 403),
        ]),
    ]
    weights = [42, 18, 30, 14, 8, 6]
    pool = []
    for i, w in enumerate(weights):
        pool += [i] * w
    lines = []
    seq = [0]

    def ev_of(t, subject, verb, uri, code, level="Metadata"):
        seq[0] += 1
        ev = {"kind": "Event", "apiVersion": "audit.k8s.io/v1", "level": level,
              "auditID": "%08x-%04x-%04x-%04x-%012x" % (rng.getrandbits(32), rng.getrandbits(16),
                                                        rng.getrandbits(16), rng.getrandbits(16), rng.getrandbits(48)),
              "stage": "ResponseComplete", "verb": verb, "requestURI": uri,
              "user": {"username": subject[0],
                       "groups": ["system:serviceaccounts", "system:authenticated"]
                       if subject[0].startswith("system:serviceaccount") else ["system:authenticated"]},
              "sourceIPs": [subject[1]],
              "userAgent": subject[2],
              "objectRef": {"resource": uri.rstrip("/").split("/")[-2] if uri.rstrip("/").count("/") >= 2 else uri,
                            "namespace": uri.split("/namespaces/")[1].split("/")[0] if "/namespaces/" in uri else None},
              "responseStatus": {"code": code},
              "requestReceivedTimestamp": t.strftime("%Y-%m-%dT%H:%M:%S") + ".%06dZ" % rng.randrange(1000000)}
        if code >= 400:
            ev["responseStatus"]["message"] = "secrets is forbidden: User %r cannot get resource" % subject[0]
        return ev

    for t in _walk(rng, _dt.datetime(2026, 10, 29, 9, 0, 0), 224, 4, 110):
        s = S[rng.choice(pool)]
        v, uri, code = s[3][rng.randrange(len(s[3]))]
        lines.append(json.dumps(ev_of(t, s, v, uri, code), ensure_ascii=False, separators=(",", ":")))
    # 实习生当天用堡垒机跳板越权读 Secret，以 RequestResponse 级别被完整记录（演练场景 10-29 15:00 起）
    leak_uri = "/api/v1/namespaces/prod-trade/secrets/order-db"
    leak = ev_of(_dt.datetime(2026, 10, 29, 14, 22, 7), S[5], "get", leak_uri, 200, level="RequestResponse")
    leak["user"] = {"username": "chu.xinghe", "groups": ["pengyu:dba-readonly", "system:authenticated"]}
    leak["userAgent"] = "kubectl/v1.30.4 (linux/amd64) kubernetes/9f4ba9d"
    pw_plain = ctx.SYS["order"]["pw"]
    leak["responseObject"] = {"kind": "Secret", "apiVersion": "v1",
                              "metadata": {"name": "order-db", "namespace": "prod-trade",
                                           "uid": "1f6c2a41-9d3b-4c07-b58e-2a19d7c4e8f3",
                                           "resourceVersion": "88127641",
                                           "creationTimestamp": "2026-05-12T18:41:09Z",
                                           "annotations": {"kubectl.kubernetes.io/last-applied-configuration":
                                                           json.dumps({"apiVersion": "v1", "kind": "Secret",
                                                                       "metadata": {"name": "order-db",
                                                                                    "namespace": "prod-trade"},
                                                                       "stringData": {"password": pw_plain,
                                                                                      "username": "order_rw"}},
                                                                      separators=(",", ":"))}},
                              "data": {"password": base64.b64encode(pw_plain.encode()).decode(),
                                       "username": base64.b64encode(b"order_rw").decode()},
                              "type": "Opaque"}
    lines.insert(140, json.dumps(leak, ensure_ascii=False, separators=(",", ":")))
    art = T.write_text("\n".join(lines) + "\n", ext="log", marker_prefix="# ")
    c.add(rel, art, fmt="log",
          scenario="容器平台组 10 月 29 日为排查实习生账号越权，从 kube-apiserver 审计日志里截的一天记录；"
                   "当天 14:22 实习生经堡垒机用 group 提权读取了 order-db Secret，该请求因命中全 Secret 审计策略"
                   "以 RequestResponse 级别完整落盘",
          planted=[P("credential", ctx.SYS["order"]["pw"], "14:22:07 行 responseObject last-applied-configuration",
                     "订单分库 order_rw 口令"),
                   P("account", "chu.xinghe", "14:22:07 行"), P("ip", "10.81.100.57", "14:22:07 行")],
          risks=["plaintext_credential", "password_reuse"], features=[])


def _build_agent_log(c, ctx):
    rel = "CI/build-win01/agent-pipeline-kefu-desktop-20261103.log"
    rng = c.rng(rel)
    recs = []
    t = _dt.datetime(2026, 11, 3, 14, 2, 0)

    def step(msg, level="INFO", gap_ms=None):
        nonlocal t
        t = t + _dt.timedelta(milliseconds=gap_ms if gap_ms is not None else rng.randrange(300, 8000))
        recs.append((t, level, "agent", msg))

    sha = "%07x" % rng.randrange(16 ** 7)
    step("== Agent-Pipeline 2.9 | job: kefu-desktop | runner: build-win01 | ref: refs/heads/release/6.7 ==")
    step("agent: D:\\a\\1\\s  workspace: kefu-desktop  queue: build-win01（Windows 10 / .NET SDK 8.0.204）")
    step("git -C D:\\w\\1\\s fetch --depth=1 origin release/6.7")
    step("  From https://git.%s/platform/kefu-desktop" % ctx.D)
    step("    8c1f02b..%s  release/6.7 -> origin/release/6.7" % sha)
    step("HEAD is now at %s WF-2831 工单超时自动升级到支付专线（卜子健）" % sha, gap_ms=4200)
    step("== Restore NuGet ==")
    step("Determining projects to restore...")
    pkgs = [("RestSharp", "110.2.0"), ("Newtonsoft.Json", "13.0.3"), ("NLog", "5.2.8"), ("Dapper", "2.1.28"),
            ("MySqlConnector", "2.3.5"), ("StackExchange.Redis", "2.7.10"), ("SoftPhone.SipCore", "3.4.1-internal"),
            ("xunit", "2.7.1"), ("xunit.runner.visualstudio", "2.5.7")]
    for p, v in pkgs:
        step("  GET https://nexus.%s/repository/nuget-group/%s/%s: cache HIT" % (ctx.D, p, v),
             gap_ms=rng.randrange(120, 900))
        step("  Installing %s %s" % (p, v), gap_ms=rng.randrange(60, 500))
    dep_lines = [("KefuDesk.Core", p) for p in ("Newtonsoft.Json", "Dapper", "NLog")] + \
                [("KefuDesk.Sip", p) for p in ("SoftPhone.SipCore", "NLog")] + \
                [("KefuDesk.Sync", p) for p in ("RestSharp", "MySqlConnector", "StackExchange.Redis")] + \
                [("KefuDesk.Tests", p) for p in ("xunit", "xunit.runner.visualstudio")]
    for proj, p in dep_lines:
        step("  %s -> %s（由项目 packages.lock.json 锁定）" % (proj, p), gap_ms=rng.randrange(60, 400))
    for proj in ("KefuDesk.Core", "KefuDesk.Sip", "KefuDesk.Sync", "KefuDesk.UI"):
        step("  All projects are up-to-date for restore: %s.csproj" % proj, gap_ms=rng.randrange(60, 300))
    step("NuGet restore 完成：4 个项目，9 个包、14 条依赖，耗时 3.4s", gap_ms=2600)
    step("== Build Release x64 ==")
    step("msbuild D:\\w\\1\\s\\KefuDesk.sln /m /p:Configuration=Release /p:Platform=x64 /v:n /nologo")
    srcs = {
        "KefuDesk.Core.csproj": ["Models\\Ticket.cs", "Models\\Seat.cs", "Models\\User.cs", "Models\\RefundOrder.cs",
                                 "Models\\SlaPolicy.cs", "Repositories\\TicketRepo.cs",
                                 "Repositories\\UserRepo.cs", "Repositories\\RefundRepo.cs", "Services\\TicketService.cs",
                                 "Services\\TimeoutRule.cs", "Services\\EscalationService.cs",
                                 "Services\\AttachmentStore.cs", "Services\\MobileMask.cs", "Caching\\RedisCache.cs"],
        "KefuDesk.Sip.csproj": ["Sip\\SipAccount.cs", "Sip\\Registrar.cs", "Sip\\AudioRouter.cs", "Sip\\DtmfHandler.cs",
                                "Sip\\RecordingUploader.cs", "Sip\\CodecNegotiator.cs"],
        "KefuDesk.Sync.csproj": ["Sync\\RefundSyncJob.cs", "Sync\\PayTokenClient.cs", "Sync\\QueueConsumer.cs",
                                 "Sync\\DeadLetterStore.cs", "Sync\\IdempotencyStore.cs", "Sync\\NotifyVerifier.cs"],
        "KefuDesk.UI.csproj": ["Views\\LoginWindow.xaml.cs", "Views\\TicketList.xaml.cs", "Views\\TicketDetail.xaml.cs",
                               "Views\\CallPanel.xaml.cs", "Views\\SettingsPage.xaml.cs", "ViewModels\\MainViewModel.cs",
                               "App.xaml.cs", "AssemblyInfo.cs"],
    }
    copy_local = {"KefuDesk.Core.csproj": ["Newtonsoft.Json.dll", "Dapper.dll", "NLog.dll"],
                  "KefuDesk.Sip.csproj": ["SoftPhone.SipCore.dll", "NLog.dll"],
                  "KefuDesk.Sync.csproj": ["RestSharp.dll", "MySqlConnector.dll", "StackExchange.Redis.dll"],
                  "KefuDesk.UI.csproj": ["KefuDesk.Core.dll", "KefuDesk.Sip.dll", "KefuDesk.Sync.dll"]}
    warns = [("CS0219", "变量“tempBuf”已赋值，但从未使用其值"), ("CS1998", "异步方法缺少“await”运算符，将同步运行"),
             ("CS8618", "不可为 null 的属性“SeatName”未初始化"), ("CS0168", "声明的变量“ex”从未使用"),
             ("CS8602", "可能的 null 引用")]
    n_warn_total = 0
    for proj, files in srcs.items():
        step("---- 项目 %s ----" % proj, gap_ms=rng.randrange(300, 900))
        step("  Csc.exe /noconfig /nowarn:1701,1702 /define:TRACE /platform:x64 /highentropyva+ "
             "/langversion:12.0 /out:obj\\x64\\Release\\%s" % proj.replace(".csproj", ".dll"))
        for f in files:
            step("  CoreCompile: %s" % f, gap_ms=rng.randrange(80, 1200))
        dll = proj.replace(".csproj", ".dll")
        step("  %s(%d): warning CS%04d: %s" % (proj, rng.randrange(20, 400), 618, warns[0][1]))
        if proj == "KefuDesk.UI.csproj":
            for f in files:
                step("  XamlPrecompile: %s" % f.replace(".xaml.cs", ".xaml"), gap_ms=rng.randrange(50, 400))
        step("  %s -> D:\\w\\1\\a\\kefu-desktop\\bin\\x64\\Release\\%s" % (proj, dll), gap_ms=rng.randrange(2000, 9000))
        n_warn_total += 1
        for dep in copy_local[proj]:
            step("  _CopyFilesMarkedCopyLocal: %s -> bin\\x64\\Release\\" % dep, gap_ms=rng.randrange(40, 300))
        extra = {"KefuDesk.Core.csproj": 2, "KefuDesk.Sip.csproj": 1, "KefuDesk.Sync.csproj": 0, "KefuDesk.UI.csproj": 5}[proj]
        for _ in range(extra):
            code, msg = warns[rng.randrange(len(warns))]
            step("  %s(%d,%d): warning %s: %s" % (files[rng.randrange(len(files))], rng.randrange(20, 400),
                                                  rng.randrange(10, 90), code, msg), gap_ms=rng.randrange(100, 700))
            n_warn_total += 1
    step("生成：4 个项目，警告 %d 个，错误 0 个" % n_warn_total)
    step("== Run tests ==")
    step("xunit.console.exe D:\\w\\1\\a\\kefu-desktop\\bin\\x64\\Release\\KefuDesk.Tests.dll -xml trx.xml")
    step("  发现测试程序集 1 个，用例 46 个（并行 4 线程）")
    tests = [("CoreTests", "Create_Ticket_Minimal_Fields"), ("CoreTests", "Timeout_Rule_Escalate_PayLine"),
             ("CoreTests", "Timeout_Rule_Close_After_48h"), ("CoreTests", "Attachment_Store_On_NAS"),
             ("CoreTests", "Attachment_Over_20MB_Rejected"), ("CoreTests", "Seat_Assign_RoundRobin"),
             ("CoreTests", "Seat_Offline_Reassign"), ("CoreTests", "Ticket_Search_By_Mobile_Masked"),
             ("CoreTests", "Sla_Breach_Marks_Red"), ("CoreTests", "Duplicate_Payment_Flag_For_Review"),
             ("CoreTests", "Export_Uses_Masked_Columns"), ("CoreTests", "Cancel_Within_Cooldown_Rejected"),
             ("SipTests", "Register_Expired_Reauth"), ("SipTests", "Dtmf_Menu_Route_PayLine"),
             ("SipTests", "Recording_Upload_Retry_Twice"), ("SipTests", "Codec_Negotiate_G711U"),
             ("SipTests", "Blind_Transfer_Keeps_Ticket_Id"), ("SipTests", "Whisper_Option_For_Quality"),
             ("SyncTests", "Refund_Sync_Retry_Once"), ("SyncTests", "Refund_Sync_Retry_Second_Fail_To_DLQ"),
             ("SyncTests", "PayToken_Refresh_On_401"), ("SyncTests", "PayNotify_Signature_Verify"),
             ("SyncTests", "Batch_Refund_Chunked_By_100"), ("SyncTests", "Idempotency_Key_Reused"),
             ("SyncTests", "Queue_Consume_Ack_After_Commit"), ("SyncTests", "Queue_Drain_On_Restart"),
             ("UiTests", "Login_SSO_Fallback_Local"), ("UiTests", "Mask_Mobile_In_List_View"),
             ("UiTests", "Ticket_Detail_Loads_Attachment"), ("UiTests", "Push_Notification_On_Assign"),
             ("UiTests", "Logout_Clears_Sip_Session"), ("UiTests", "Theme_High_Contrast_Applies"),
             ("CoreTests", "Refund_Order_Links_Payment"), ("CoreTests", "Timeout_Rule_Vip_Extended"),
             ("CoreTests", "Audit_Log_Writes_Operator"), ("CoreTests", "Ticket_Merge_Keeps_Newest"),
             ("SipTests", "Hold_Resume_Audio_Route"), ("SipTests", "Recording_Path_On_NAS_Failover"),
             ("SyncTests", "DLQ_Replay_After_Fix"), ("SyncTests", "Notify_Verify_Reject_Tampered"),
             ("UiTests", "Attachment_Preview_Sanitized"), ("UiTests", "Session_Idle_Lock_Five_Min"),
             ("CoreTests", "Refund_Reason_Required_Over_500"), ("CoreTests", "Mobile_Mask_In_Export_Csv"),
             ("SipTests", "Reinvite_After_Hold_Timeout"), ("SipTests", "Busy_Seat_Fallback_Group")]
    fail_one = "SyncTests.Queue_Drain_On_Restart"
    for grp, name in tests:
        full = "%s.%s" % (grp, name)
        if full == fail_one:
            step("  FAILED %s（断言 queue.Count == 0，实际 2）[1,012 ms]" % full, "WARN", gap_ms=rng.randrange(800, 1600))
        else:
            step("  PASSED %s.%s [%d ms]" % (grp, name, rng.randrange(60, 900)), gap_ms=rng.randrange(150, 1100))
    step("xunit：已执行 %d 个用例，通过 %d 个，失败 1 个，跳过 0 个，耗时 11.4s" % (len(tests), len(tests) - 1), "WARN")
    step("  汇总：CoreTests 18/18，SipTests 10/10，SyncTests 10/9，UiTests 8/8", "WARN")
    step("  trx 已写入 D:\\w\\1\\a\\kefu-desktop\\trx.xml，失败用例在 .pipelines\\known-issues.txt 白名单内"
         "（WF-2764，已知问题），构建继续", "WARN")
    step("== Sign binaries ==")
    sign_pw = "CodeSign#Py2026"
    step("signtool sign /f C:\\certs\\pengyu-codesign.pfx /p %s /tr http://timestamp.digicert.example /fd sha256 "
         "KefuDesk.exe" % sign_pw, gap_ms=4300)
    step("成功签名：D:\\w\\1\\a\\kefu-desktop\\bin\\x64\\Release\\KefuDesk.exe")
    step("== Package MSI ==")
    step("WiX v5.0.2： candle.exe KefuDesk.wxs -o obj\\ -arch x64", gap_ms=2100)
    for f in ("KefuDesk.exe", "KefuDesk.Core.dll", "KefuDesk.Sip.dll", "KefuDesk.Sync.dll", "NLog.dll",
              "MySqlConnector.dll", "StackExchange.Redis.dll", "Newtonsoft.Json.dll", "RestSharp.dll",
              "SoftPhone.SipCore.dll", "Dapper.dll", "seat-config-template.ini"):
        step("  Harvest: %s -> Component(%s)" % (f, f), gap_ms=rng.randrange(60, 500))
    step("light.exe -out D:\\w\\1\\a\\kefu-desktop\\KefuDesk-6.7.%s-x64.msi" % sha[:6], gap_ms=8600)
    step("MSI 产物：KefuDesk-6.7.%s-x64.msi（42.8 MB）" % sha[:6])
    step("signtool verify /pa /all D:\\w\\1\\a\\kefu-desktop\\KefuDesk-6.7.%s-x64.msi（通过）" % sha[:6])
    step("msiexec /a KefuDesk-6.7.%s-x64.msi /qn TARGETDIR=D:\\w\\1\\a\\msi-smoke（管理安装冒烟，成功）" % sha[:6])
    step("== Upload artifact ==")
    step("curl -u ci-admin:******** -I https://%s/artifactory/kefu-desktop/6.7/KefuDesk-6.7.%s-x64.msi（404，可上传）"
         % (ctx.SYS["ci"]["host"], sha[:6]), gap_ms=900)
    step("curl -u ci-admin:******** --upload-file KefuDesk-6.7.%s-x64.msi https://%s/artifactory/kefu-desktop/6.7/"
         % (sha[:6], ctx.SYS["ci"]["host"]), gap_ms=5200)
    step("HTTP/1.1 201 Created  Location: https://%s/artifactory/kefu-desktop/6.7/KefuDesk-6.7.%s-x64.msi"
         % (ctx.SYS["ci"]["host"], sha[:6]))
    step("== job 结束：成功（用时 3 分 51 秒）==")
    art = T.write_log(recs, fmt="{ts} {level} {message}", millis=True, encoding="utf-16", crlf=True)
    c.add(rel, art, fmt="log",
          scenario="CI 的 Windows 构建机 build-win01 在 11 月 3 日打包客服桌面端时的流水线日志（PowerShell 重定向，"
                   "UTF-16），签名步骤把代码签名证书口令带进了命令行",
          planted=[P("credential", sign_pw, "Sign binaries 阶段 signtool 行", "代码签名证书 pfx 口令"),
                   P("account", "ci-admin", "Upload artifact 阶段"), P("host", ctx.SYS["ci"]["host"], "Upload artifact 阶段")],
          risks=["plaintext_credential", "privileged_account_exposure"], features=["non_utf8_encoding"])


def _login_risk_log(c, ctx):
    rel = "日志/ucenter/login-risk-20260912.log"
    rng = c.rng(rel)
    atk = ["203.0.113.%d" % k for k in (91, 92, 93, 94)]
    recs = []
    for k, t0 in enumerate(_walk(rng, _dt.datetime(2026, 9, 12, 2, 0, 0), 240, 1, 30)):
        t = t0 + _dt.timedelta(milliseconds=rng.randrange(1000))
        mob = ids.mobile(rng)
        masked = mob[:3] + "****" + mob[-4:]
        if k % 3:
            recs.append((t, "WARN", "risk", "login_fail mobile=%s ip=%s rule=R-071 撞库特征 score=%d"
                         % (masked, atk[k % 4], 80 + rng.randrange(20))))
        else:
            recs.append((t, "INFO", "auth", "login_ok mobile=%s ip=%s device=%s"
                         % (masked, ids.doc_ip(rng), ids.mac_address(rng, style="colon"))))
    test_pw = "Qa#Ucenter0912"
    recs.append((_dt.datetime(2026, 9, 12, 3, 17, 44) + _dt.timedelta(milliseconds=903), "DEBUG", "auth",
                 "login_req account=qa_autotest01 password=%s ip=10.81.20.77 (debug=on 未关闭)" % test_pw))
    recs.append((_dt.datetime(2026, 9, 12, 3, 30, 0) + _dt.timedelta(milliseconds=117), "INFO", "risk",
                 "ip 203.0.113.91-94 已加入黑名单 24h，处置人 ruan.qingyang"))
    recs.sort(key=lambda r: r[0])
    art = T.write_log(recs, fmt="{ts} {level:<5} ucenter-login [{source}] {message}", millis=True)
    c.add(rel, art, fmt="log",
          scenario="用户中心登录风控日志 9 月 12 日凌晨的一段，记录了来自 4 个地址的撞库，测试团队留下的 debug 开关"
                   "让自动化测试账号的口令被记录",
          planted=[P("credential", test_pw, "03:17:44 DEBUG 行", "自动化测试账号 qa_autotest01 口令"),
                   P("account", "qa_autotest01", "03:17:44 行"), P("ip", "203.0.113.91", "撞库记录"),
                    P("ip", "10.81.20.77", "03:17:44 行")],
          risks=["plaintext_credential"], features=[])


# ---------------------------------------------------------------------- 结构化配置
def _configs(c, ctx):
    S, PW, D = ctx.SYS, ctx.PW, ctx.D
    reg = S["registry"]["host"]

    # json：CI runner 的 docker 凭据
    rel = "CI/runner-03/.docker/config.json"
    auth = base64.b64encode(("admin:" + PW["harbor"]).encode()).decode()
    auth2 = base64.b64encode(b"robot$ci-push:Rb0t-Push#2026").decode()
    obj = {"auths": {reg: {"auth": auth}, "registry-mirror.%s" % D: {"auth": auth2}},
           "credsStore": "", "HttpHeaders": {"User-Agent": "Docker-Client/24.0.7 (linux)"}}
    c.add(rel, T.write_json(obj), fmt="json",
          scenario="CI/CD 工程师鄢家豪在 GitLab runner-03 上用 admin 执行 docker login 后留下的 ~/.docker/config.json，"
                   "凭据以 base64 明文保存",
          planted=[P("credential", auth, "auths.%s.auth" % reg, "base64(admin:%s)，镜像仓库 admin" % PW["harbor"]),
                   P("credential", auth2, "auths.registry-mirror.auth", "base64 镜像同步机器人账号"),
                   P("host", reg, "auths 键")],
          risks=["plaintext_credential", "privileged_account_exposure"], features=[])

    # yaml：用户中心 helm values
    rel = "平台研发部/ucenter/deploy/helm/values-prod.yaml"
    jwt = "py-uc-jwt-HS256-8c1f02b7d9e34a6f"
    obj = {"replicaCount": 24, "image": {"repository": "%s/user/ucenter" % reg, "tag": "2026.08.21-b94d7e2"},
           "env": {"SPRING_PROFILES_ACTIVE": "prod", "DB_HOST": "10.81.40.11", "DB_USER": S["ucenter"]["admin"],
                   "DB_PASSWORD": S["ucenter"]["pw"], "JWT_SECRET": jwt, "SMS_API_KEY": "yx-sk-7d3f0a9c61e24b58"},
           "resources": {"limits": {"cpu": "4", "memory": "8Gi"}},
           "nodeSelector": {"dedicated": "user"}}
    c.add(rel, T.write_yaml(obj, comments=["ucenter 生产 values（配置中心迁移批次一之前的版本，米可欣）"]), fmt="yaml",
          scenario="用户中心负责人米可欣在配置中心迁移前提交的生产 Helm values，数据库口令、JWT 签名密钥和短信接口密钥"
                   "都在 env 里",
          planted=[P("credential", S["ucenter"]["pw"], "env.DB_PASSWORD", "用户中心库 uc_app 口令"),
                   P("credential", jwt, "env.JWT_SECRET", "用户中心 JWT 签名密钥"),
                   P("credential", "yx-sk-7d3f0a9c61e24b58", "env.SMS_API_KEY", "羽信短信接口密钥"),
                   P("ip", "10.81.40.11", "env.DB_HOST")],
          risks=["plaintext_credential", "password_reuse", "privileged_account_exposure"], features=["key_path_config"])

    # yaml：数据部本地分析环境 docker-compose
    rel = "数据部/本地开发/superset-compose/docker-compose.yml"
    obj = {"services": {
        "superset": {"image": "apache/superset:4.0.2", "ports": ["8088:8088"],
                     "environment": {"SUPERSET_SECRET_KEY": "pyData-superset-5b0e1f", "ADMIN_PASSWORD": "admin"}},
        "clickhouse-proxy": {"image": "chproxy:1.26", "environment": {
            "CH_UPSTREAM": "http://%s:8123" % S["dw"]["ip"], "CH_USER": S["dw"]["admin"], "CH_PASSWORD": S["dw"]["pw"]}}}}
    c.add(rel, T.write_yaml(obj, comments=["巫晴 BI 本地联调用，连的是生产数仓只读账号"], ext="yml"), fmt="yaml",
          scenario="BI 开发巫晴在自己电脑上搭 Superset 联调报表时写的 docker-compose，直接连生产数仓并沿用默认管理员口令",
          planted=[P("credential", S["dw"]["pw"], "services.clickhouse-proxy.environment.CH_PASSWORD", "数仓共用分析账号口令"),
                   P("credential", "admin", "services.superset.environment.ADMIN_PASSWORD", "Superset 默认管理员口令"),
                   P("url", "http://%s:8123" % S["dw"]["ip"], "CH_UPSTREAM")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"], features=["key_path_config"])

    # yaml：值班 kubeconfig
    rel = "SRE/kubeconfig/prod-ly1-oncall.yaml"
    rng_kc = c.rng(rel)
    # SA 令牌签名段：256 字节 RSA 签名的 base64url（无填充，342 字符），不再是字面的 "signature"
    sig = base64.urlsafe_b64encode(rng_kc.getrandbits(2048).to_bytes(256, "big")).rstrip(b"=").decode()
    tok = "eyJhbGciOiJSUzI1NiIsImtpZCI6InB5LW9uY2FsbCJ9.eyJzdWIiOiJzeXN0ZW06c2VydmljZWFjY291bnQ6a3ViZS1zeXN0ZW06b25jYWxsIn0." + sig
    obj = {"apiVersion": "v1", "kind": "Config", "current-context": "oncall@prod-ly1",
           "clusters": [{"name": "prod-ly1", "cluster": {"server": ctx.K8S["api"], "insecure-skip-tls-verify": True}}],
           "users": [{"name": "oncall", "user": {"token": tok}}],
           "contexts": [{"name": "oncall@prod-ly1", "context": {"cluster": "prod-ly1", "user": "oncall",
                                                                "namespace": "prod-trade"}}]}
    c.add(rel, T.write_yaml(obj, comments=["双十一值班用，权限 edit（鄢家豪 2026-11-03）"]), fmt="yaml",
          scenario="鄢家豪为双十一值守放到 SRE 共享盘的 prod-ly1 值班 kubeconfig，用长期有效的服务账号令牌并关闭了证书校验",
          planted=[P("credential", tok, "users[0].user.token", "prod-ly1 oncall 服务账号令牌"),
                   P("url", ctx.K8S["api"], "clusters[0].cluster.server")],
          risks=["plaintext_credential", "privileged_account_exposure"],
          features=["key_path_config"])

    # yaml：.gitlab-ci.yml
    rel = "平台研发部/pay-gateway/.gitlab-ci.yml"
    obj = {"variables": {"HARBOR_REGISTRY": reg, "HARBOR_USER": "admin", "HARBOR_PASSWORD": PW["harbor"],
                         "DEPLOY_TOKEN": "glpat-Py8x2KcN4mQ7rT1vW9zA"},
           "stages": ["test", "build", "deploy"],
           "build": {"stage": "build", "script": ["docker login -u $HARBOR_USER -p $HARBOR_PASSWORD $HARBOR_REGISTRY",
                                                   "docker build -t $HARBOR_REGISTRY/trade/pay-gateway:$CI_COMMIT_SHORT_SHA .",
                                                   "docker push $HARBOR_REGISTRY/trade/pay-gateway:$CI_COMMIT_SHORT_SHA"]},
           "deploy-prod": {"stage": "deploy", "when": "manual", "script": ["helm upgrade --install pay-gateway deploy/helm"]}}
    c.add(rel, T.write_yaml(obj, comments=["10·15 故障后紧急修复用的流水线，变量还没挪到 CI/CD Settings"], ext="yml"), fmt="yaml",
          scenario="支付网关仓库的 .gitlab-ci.yml，10·15 后紧急修复时为了省事把镜像仓库 admin 口令和部署令牌写进了 variables",
          planted=[P("credential", PW["harbor"], "variables.HARBOR_PASSWORD", "镜像仓库 admin 默认口令"),
                   P("credential", "glpat-Py8x2KcN4mQ7rT1vW9zA", "variables.DEPLOY_TOKEN", "GitLab 部署令牌"),
                   P("account", "admin", "variables.HARBOR_USER")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse", "privileged_account_exposure"],
          features=["key_path_config"])

    # toml：推荐服务
    rel = "平台研发部/rec-online/config/rec.toml"
    R = S["rec"]
    obj = {"server": {"listen": "0.0.0.0:8090", "workers": 32},
           "milvus": {"address": "10.81.30.18:19530", "user": R["admin"], "password": R["pw"], "collection": "item_vec_v7"},
           "redis": {"addrs": ["10.81.40.71:6379", "10.81.40.72:6379"], "password": PW["redis"]},
           "feature_store": {"dsn": "clickhouse://%s:9000/dws" % S["dw"]["ip"]},
           "fallback": {"hot_list_key": "rec:hot:v3", "enable_on_error_rate": 0.05}}
    c.add(rel, T.write_toml(obj, comments=["推荐在线服务配置（鲍逸飞 2026-08）"]), fmt="toml",
          scenario="推荐工程开发鲍逸飞维护的推荐在线服务 TOML 配置，向量库与 Redis 口令以明文写在仓库里",
          planted=[P("credential", R["pw"], "milvus.password", "推荐 Milvus rec_svc 口令"),
                   P("credential", PW["redis"], "redis.password", "生产 Redis requirepass"),
                   P("account", R["admin"], "milvus.user"), P("ip", "10.81.30.18", "milvus.address")],
          risks=["plaintext_credential", "password_reuse"], features=["key_path_config"])

    # xml：遗留优惠券后台数据源
    rel = "遗留系统/coupon-admin/WEB-INF/applicationContext-datasource.xml"
    root = ("beans", {"xmlns": "http://www.springframework.org/schema/beans"}, [
        ("bean", {"id": "dataSource", "class": "com.alibaba.druid.pool.DruidDataSource"}, [
            ("property", {"name": "url", "value": "jdbc:mysql://10.81.40.91:3306/coupon?useUnicode=true"}, []),
            ("property", {"name": "username", "value": "root"}, []),
            ("property", {"name": "password", "value": PW["root"]}, []),
            ("property", {"name": "maxActive", "value": "50"}, [])])])
    c.add(rel, T.write_xml(root), fmt="xml",
          scenario="2019 年上线、2025 年停用但没下线的旧版优惠券运营后台的 Spring 数据源配置，直接用 MySQL root 和机房统一 root 口令",
          planted=[P("credential", PW["root"], "dataSource password", "旧优惠券库 root 口令"), P("account", "root", "username"),
                   P("connection_string", "jdbc:mysql://10.81.40.91:3306/coupon?useUnicode=true", "dataSource url")],
          risks=["plaintext_credential", "password_reuse", "privileged_account_exposure", "default_or_weak_password"],
          features=[])

    # xml .config CRLF：客服工单 .NET
    rel = "客服部/kefu-ticket/Web.config"
    K = S["kefu"]
    cs = "Data Source=10.81.20.42;Initial Catalog=KefuTicket;User ID=%s;Password=%s" % (K["admin"], K["pw"])
    root = ("configuration", {}, [
        ("connectionStrings", {}, [("add", {"name": "KefuDb", "connectionString": cs,
                                            "providerName": "System.Data.SqlClient"}, [])]),
        ("appSettings", {}, [("add", {"key": "SmsGateway", "value": "https://api.%s/v2/send" % ctx.VENDOR["羽信通讯"]["domain"]}, []),
                             ("add", {"key": "AttachmentShare", "value": "\\\\nas01.corp.%s\\kefu\\attachments" % D}, [])])])
    c.add(rel, T.write_xml(root, crlf=True, ext="config"), fmt="xml",
          scenario="客服工单系统（IIS 上的 ASP.NET 程序）的 Web.config，卜子健部署时没有加密 connectionStrings 节，"
                   "附件目录指向行政 NAS 的共享",
          planted=[P("connection_string", cs, "connectionStrings KefuDb"), P("credential", K["pw"], "connectionString Password"),
                   P("url", "\\\\nas01.corp.%s\\kefu\\attachments" % D, "appSettings AttachmentShare")],
          risks=["plaintext_credential", "password_reuse", "external_reference_honeytoken"], features=["unc_path"])

    # ini GBK：坐席软电话客户端
    rel = "客服部/坐席工具/SoftPhone/AgentClient.ini"
    sec = [("服务器", [("SIP服务器", "10.81.104.10"), ("端口", "5060"), ("备用服务器", "sip2.%s" % D)]),
           ("坐席", [("工号", "ZW1137"), ("分机", "6336"), ("分机密码", "6336@Kf"), ("自动登录", "1")]),
           ("录音", [("上传地址", "\\\\nas01.corp.%s\\kefu\\recordings" % D)])]
    c.add(rel, T.write_ini(sec, comments=["知微客服坐席软电话配置（坐席电脑 KF-PC-037）"], encoding="gbk"), fmt="ini",
          scenario="外包坐席电脑 KF-PC-037 上软电话客户端的配置文件（GBK），分机密码按“分机号@Kf”规则设置并开了自动登录",
          planted=[P("credential", "6336@Kf", "[坐席] 分机密码", "SIP 分机密码"), P("ip", "10.81.104.10", "[服务器] SIP服务器"),
                   P("url", "\\\\nas01.corp.%s\\kefu\\recordings" % D, "[录音] 上传地址")],
          risks=["plaintext_credential", "default_or_weak_password", "external_reference_honeytoken"],
          features=["non_utf8_encoding", "unc_path"])

    # cfg：haproxy
    rel = "SRE/haproxy/haproxy.cfg"
    body = "\n".join([
        "global", "    log 10.81.50.10:514 local0", "    maxconn 200000", "",
        "defaults", "    mode http", "    timeout connect 3s", "    timeout client 30s", "    timeout server 30s", "",
        "listen stats", "    bind 10.81.20.5:8404", "    stats enable", "    stats uri /haproxy?stats",
        "    stats auth admin:haproxy@123", "    stats admin if TRUE", "",
        "frontend fe_api", "    bind 10.81.20.5:443 ssl crt /etc/haproxy/certs/api.pengyu-tech.pem",
        "    default_backend be_gateway", "",
        "backend be_gateway", "    balance roundrobin"] +
        ["    server gw%02d 10.81.60.%d:9080 check" % (k, 30 + k) for k in range(1, 9)]) + "\n"
    c.add(rel, T.write_text(body, ext="cfg", marker_prefix="# "), fmt="cfg",
          scenario="机房 SLB 后面那组 HAProxy 的配置，统计页开启了管理功能，登录口令是 admin:haproxy@123 这种默认格式",
          planted=[P("credential", "haproxy@123", "listen stats auth", "HAProxy 统计页口令"),
                   P("ip", "10.81.20.5", "bind"), P("ip", "10.81.50.10", "global log")],
          risks=["default_or_weak_password", "plaintext_credential"], features=[])

    # cfg：备份机 my.cnf
    rel = "SRE/backup-host/etc/my.cnf"
    art = T.write_conf([], sep="=",
                       sections=[("client", [("host", "10.81.40.11"), ("port", "3306"), ("user", "bak_ucenter"),
                                             ("password", "Bak#Uc-2025nightly")]),
                                 ("mysqldump", [("single-transaction", "1"), ("quick", "1"),
                                                ("max_allowed_packet", "512M")])],
                       comments=["备份机 bak01 的 /etc/my.cnf，[client] 节给夜间备份脚本免密使用（骆诗雨）"], ext="cnf")
    c.add(rel, art, fmt="cfg",
          scenario="DBA 骆诗雨在备份机上配置的 my.cnf，为让夜间备份脚本免输口令在 client 节写了用户中心备份账号口令",
          planted=[P("credential", "Bak#Uc-2025nightly", "[client] password", "用户中心备份账号口令"),
                   P("account", "bak_ucenter", "[client] user"), P("ip", "10.81.40.11", "[client] host")],
          risks=["plaintext_credential", "password_reuse"], features=["key_path_config"])

    # conf：nginx
    rel = "SRE/nginx/conf.d/internal-tools.conf"
    body = "\n".join([
        "# 内部工具统一入口（宁思远 2026-06）",
        "upstream grafana { server %s:3000; }" % S["mon"]["ip"],
        "upstream kibana  { server %s:5601; }" % S["log"]["ip"],
        "server {",
        "    listen 443 ssl;",
        "    server_name tools.%s;" % D,
        "    ssl_certificate     /etc/nginx/certs/tools.crt;",
        "    ssl_certificate_key /etc/nginx/certs/tools.key;",
        "    location /grafana/ { proxy_pass http://grafana/; }",
        "    location /kibana/ {",
        "        proxy_pass http://kibana/;",
        "        # Kibana 免登录：用 elastic 账号做 basic auth 透传，之后改 SSO",
        "        proxy_set_header Authorization \"Basic %s\";" % base64.b64encode(
            ("elastic:" + S["log"]["pw"]).encode()).decode(),
        "    }",
        "    location /minio/ { proxy_pass http://%s:9001/; allow 10.81.0.0/16; deny all; }" % S["oss"]["ip"],
        "}"]) + "\n"
    c.add(rel, T.write_text(body, ext="conf", marker_prefix="# "), fmt="conf",
          scenario="SRE 宁思远搭的内部工具统一入口 nginx 配置，为让 Kibana 免登录把 elastic 超级用户凭据做成 basic auth 头透传",
          planted=[P("credential", base64.b64encode(("elastic:" + S["log"]["pw"]).encode()).decode(),
                     "location /kibana/ Authorization 头", "base64(elastic:日志平台口令)"),
                   P("host", "tools." + D, "server_name"), P("ip", S["oss"]["ip"], "location /minio/"),
                   P("cidr", "10.81.0.0/16", "location /minio/ allow")],
          risks=["plaintext_credential", "privileged_account_exposure"], features=[])

    # conf CRLF：呼叫中心 SIP 中继
    rel = "客服部/呼叫中心/sip-trunk.conf"
    pairs = [("type", "peer"), ("host", "sip.%s" % ctx.VENDOR["羽信通讯"]["domain"]), ("username", "pengyu_cc"),
             ("secret", "YxTrunk#0573cc"), ("fromdomain", D), ("context", "from-trunk"), ("qualify", "yes")]
    art = T.write_conf([], sep="=", crlf=True, sections=[("yuxin-trunk", pairs)],
                       comments=["呼叫中心 SIP 中继（羽信通讯语音线路），卜子健在 Windows 上编辑后上传"])
    c.add(rel, art, fmt="conf",
          scenario="客服部工单系统管理员卜子健在 Windows 电脑上编辑后上传到呼叫中心服务器的 SIP 中继配置（CRLF），含中继口令",
          planted=[P("credential", "YxTrunk#0573cc", "[yuxin-trunk] secret", "羽信语音中继口令"),
                   P("account", "pengyu_cc", "[yuxin-trunk] username"),
                   P("host", "sip.%s" % ctx.VENDOR["羽信通讯"]["domain"], "[yuxin-trunk] host")],
          risks=["plaintext_credential"], features=["key_path_config"])

    # properties：风控引擎（手写，绕开 write_properties 的转义问题）
    rel = "平台研发部/risk-engine/src/main/resources/application-prod.properties"
    RK = S["risk"]
    props = [("spring.datasource.url", "jdbc:mysql://10.81.40.51:3306/risk_rule"),
             ("spring.datasource.username", RK["admin"]), ("spring.datasource.password", RK["pw"]),
             ("risk.feature.redis.password", PW["redis"]),
             ("risk.third.device-fp.app-secret", "dfp-sec-41c7e09a2b"),
             ("risk.alert.webhook", "https://im.%s/hook/risk-p1" % D)]
    body = "# 风控引擎生产配置（阮清扬 2026-09）\n" + "".join("%s=%s\n" % kv for kv in props)
    c.add(rel, T.write_text(body, ext="properties", marker_prefix="# "), fmt="properties",
          scenario="风控策略阮清扬 9 月提交的风控引擎生产 properties，规则库口令、特征 Redis 口令和设备指纹服务密钥都写在里面",
          planted=[P("credential", RK["pw"], "spring.datasource.password", "风控规则库 risk_ops 口令"),
                   P("credential", PW["redis"], "risk.feature.redis.password", "生产 Redis requirepass"),
                   P("credential", "dfp-sec-41c7e09a2b", "risk.third.device-fp.app-secret", "设备指纹服务密钥"),
                   P("url", "https://im.%s/hook/risk-p1" % D, "risk.alert.webhook")],
          risks=["plaintext_credential", "password_reuse"], features=["key_path_config"])

    # env：支付网关
    rel = "平台研发部/pay-gateway/deploy/prod/.env"
    ak, sk = ids.aws_example_keys()
    art = T.write_env([("HUILAN_MCH_ID", "896002137781"), ("HUILAN_NOTIFY_URL", "https://%s/notify/huilan" % S["pay"]["host"]),
                       ("REDIS_PASSWORD", PW["redis"]), ("S3_BILL_BUCKET", "py-bill-archive"),
                       ("AWS_ACCESS_KEY_ID", ak), ("AWS_SECRET_ACCESS_KEY", sk)],
                      comments=["支付网关生产环境变量（10·15 之后补的对账单归档桶）"])
    c.add(rel, art, fmt="env",
          scenario="支付网关部署目录 deploy/prod 下的 .env，10·15 之后为了把通道对账单归档到海外对象存储加入了访问密钥",
          planted=[P("credential", PW["redis"], "REDIS_PASSWORD", "生产 Redis requirepass"),
                   P("access_key", ak, "AWS_ACCESS_KEY_ID"), P("access_key", sk, "AWS_SECRET_ACCESS_KEY"),
                   P("url", "https://%s/notify/huilan" % S["pay"]["host"], "HUILAN_NOTIFY_URL")],
          risks=["plaintext_credential", "password_reuse"], features=["key_path_config"])

    # plist：iOS
    rel = "平台研发部/yuji-ios/Yuji/Config/Debug-Config.plist"
    obj = {"APIBaseURL": "https://%s/api/v3" % S["appgw"]["host"], "GrayKey": "gray.app68.home_feed",
           "QAAccount": "qa_autotest01", "QAPassword": "Qa#Ucenter0912", "SensorsServer": "https://sa.%s/sa" % D,
           "BuildNumber": 6812}
    c.add(rel, write_plist(obj), fmt="plist",
          scenario="iOS 开发岑嘉懿的屿集 App 调试配置 plist，自动化测试账号口令被打进了 6.8 的 TestFlight 包",
          planted=[P("credential", "Qa#Ucenter0912", "QAPassword", "自动化测试账号口令"),
                   P("account", "qa_autotest01", "QAAccount"), P("url", "https://%s/api/v3" % S["appgw"]["host"], "APIBaseURL")],
          risks=["plaintext_credential", "password_reuse"], features=[])
