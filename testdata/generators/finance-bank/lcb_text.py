"""纯文本类文件：口令登记 txt、运维手册 md / rst / adoc、hosts 与 shadow 副本、弱口令扫描 tsv、注册用户 csv。

每个函数对应 lcb_plan.PLAN 中的一个路径；内容只引用 lcb_profile 的画像，正文逐文件独立撰写。
"""
from __future__ import annotations

import random

from fmtkit import textfmt as T

import lcb_profile as PF
from lcb_core import R, Res, P, gen, people
from lcb_util import D, TM, contact, mail_of, mob, pad, who

CRED, ENC = PF.CRED, PF.ENC


# ---------------------------------------------------------------- 口令分发登记（GBK + CRLF，组 B）
@gen("信息科技部/运维/口令分发登记_2026年10月.txt")
def _pwd_register(path):
    shi = contact("BR", 1)
    chen, xu = who("陈立"), who("许嘉宁")
    text = f"""澜川银行 信息科技部 系统运维组
运维口令分发登记（2026 年 10 月）

登记人：陈立（工号 {chen['emp']}，分机 {chen['ext']}）    登记日期：2026-10-19（灾备演练结束后补记）
说明：10 月 17 日夜间同城灾备切换演练期间，运维口令库、厂商私钥和堡垒机管理员口令都是在群里和口头临时流转的，
今天补一份登记留底。按林海涛副总的安排，10 月 23 日前随岗位调整把这几项移交给许嘉宁（核心系统管理员）。

一、运维口令库（KeePass）
  文件位置：共享盘“信息科技部/运维/运维口令库.kdbx”，库内是各系统 root、sys、应用账号的清单。
  主口令：{ENC['kdbx']}
  知悉人：陈立、许嘉宁；何文斌当晚口头告知过一次，没有留存。
  备注：主口令还没有拆分保管，年底前请周振华总经理决定是否改为双人分持。

二、博睿融通工程师的 SSH 私钥
  私钥文件：keys/id_rsa_vendor_enc（RSA 2048，带口令保护）
  私钥口令：{ENC['ssh']}
  使用人：史佳（{PF.PARTNERS['BR']['short']}，支付前置系统工程师，手机 {shi['mobile']}）
  用途：10 月 17 日 02:10 登录支付前置主机 10.12.30.11 给通道组件打补丁，补丁完成后私钥一直留在运维终端。
  待办：演练复盘会上提出要换成一次性证书，暂未落实。

三、运维堡垒机管理员
  地址：https://bastion.lanchuan-bank.example/ （内网 10.12.1.20）
  管理员账号：bastion_admin
  当前口令：{CRED['bastion']}
  10 月 8 日给罗晨开通堡垒机权限（按 9 月底岗位调整分工，负责云平台与中间件资源组）时用过这个口令，
  演练当晚何文斌、宋子轩也临时用它登录过，口令轮换计划在 2027 年 1 月，到时同步更新口令库。

四、移交确认
  移交人：陈立        接收人：许嘉宁        见证：冯晓东（信息安全主管）
  三项均已口头确认，纸面签字待 10 月 23 日补签。
"""
    art = T.write_text(text, encoding="gbk", crlf=True)
    pl = [P("credential", ENC["kdbx"], "第一节 主口令", "用于打开 信息科技部/运维/运维口令库.kdbx"),
          P("credential", ENC["ssh"], "第二节 私钥口令", "用于打开 keys/id_rsa_vendor_enc"),
          P("credential", CRED["bastion"], "第三节 当前口令"),
          P("account", "bastion_admin", "第三节 管理员账号"),
          P("ip", "10.12.1.20", "第三节 地址"), P("ip", "10.12.30.11", "第二节 用途"),
          P("host", "bastion." + PF.DOM, "第三节 地址"),
          P("phone", shi["mobile"], "第二节 使用人"),
          P("organization", PF.PARTNERS["BR"]["short"], "第二节 使用人"),
          P("department", "信息科技部", "标题"), P("business_system", "运维堡垒机", "第三节")]
    return Res(art, pl + people(["陈立", "许嘉宁", "史佳", "罗晨", "何文斌", "宋子轩", "冯晓东", "林海涛"], "正文"))


# ---------------------------------------------------------------- 生产环境运维手册（Markdown，组 B）
@gen("信息科技部/运维/生产环境运维手册.md")
def _ops_md(path):
    hx, pay, ebank = PF.SYSTEMS["CORE"], PF.SYSTEMS["PAYFE"], PF.SYSTEMS["EBANK"]
    blocks = [
        ("h2", "1. 适用范围"),
        "本手册面向信息科技部系统运维组、数据库组以及获准驻场的厂商工程师，描述澜川银行生产环境的访问路径、账号约定、"
        "证书与密钥保管、日终批处理节奏和应急联系人。2026-11-02 从运维组 Wiki 导出为 Markdown 留存，页面编号 OPS-0017。",
        ("h2", "2. 访问路径"),
        "所有生产主机一律经运维堡垒机跳转，不允许从办公网直连。堡垒机地址 https://bastion.lanchuan-bank.example/ ，"
        "内网地址 10.12.1.20。",
        ("table", ["环境", "入口", "说明"],
         [["核心业务区 10.12.10.0/24", "堡垒机 → coreapp01", "新一代核心账务系统应用节点，root 禁止直登"],
          ["Oracle 数据库区 10.12.20.0/24", "堡垒机 → sqlplus", "核心库 RAC 两节点，SCAN 域名 coredb-scan.lanchuan-bank.example"],
          ["支付清算前置区 10.12.30.0/24", "堡垒机 → payfe01/02", "大小额与网联通道，改动须经运行管理部杨帆确认"],
          ["互联网 DMZ 10.12.50.0/24", "堡垒机 → ebank-web01", "个人网银与手机银行接入层，每周二 22:00 例行发布"]]),
        ("h2", "3. 堡垒机管理员"),
        "堡垒机管理员账号 `bastion_admin`，当前口令 " + CRED["bastion"] + "，由系统运维组组长陈立保管，每季度轮换一次，"
        "下次轮换计划在 2027 年 1 月。新同事开通账号后请自行修改，不要沿用管理员口令。",
        ("code", "ssh -p 2222 chenli@bastion.lanchuan-bank.example\n# 登录后选择资产：coreapp01 / payfe01 / ebank-web01\n"
                 "# 会话全程录像，保存 180 天", "bash"),
        ("h2", "4. 证书与密钥"),
        ("ul", ["个人网银服务器证书包 certs/ebank_server.p12，导入口令 " + ENC["p12"] +
                "；支付前置连接网联的客户端证书 certs/payfe_client.pfx 沿用同一个口令。",
                "支付前置报文签名私钥 keys/payfe_sign_enc.pem（PKCS#8 加密），解密口令 " + ENC["key_payfe"] + "。",
                "证书到期前 30 天由韩雪在证书台账里发起更换，更换后三天内完成 Nginx 与前置机的滚动重载。"]),
        ("h2", "5. 日终批处理节奏"),
        ("table", ["时间", "任务", "负责人", "前置条件"],
         [["22:30", "核心系统日切", "许嘉宁", "柜面系统停止营业，业务笔数核对一致"],
          ["23:10", "批量计息与利息结转", "许嘉宁", "日切成功，归档日志已切换"],
          ["00:40", "总账与明细账核对", "谭秀英", "计划财务部确认科目余额"],
          ["01:30", "征信与监管数据抽取", "于涛", "批量计息完成"],
          ["03:00", "数据仓库 ETL 入库", "孙梓涵", "核心系统备份完成"]]),
        ("h2", "6. 应急联系人"),
        ("table", ["姓名", "岗位", "手机"],
         [[n, who(n)["title"], mob(n)] for n in ("林海涛", "陈立", "许嘉宁", "何文斌", "杨帆")]),
        ("h2", "7. 常用命令备忘"),
        ("code", "srvctl status database -d COREDB\nsrvctl status scan_listener\nlsnrctl status LISTENER_SCAN1\n"
                 "crsctl check cluster -all", "bash"),
        "以上命令只在 oracle 用户下执行，生产库不接受带口令的命令行参数，需要登录时用 `sqlplus / as sysdba` 方式。",
    ]
    art = T.write_md(blocks, title="生产环境运维手册（OPS-0017）")
    pl = [P("credential", CRED["bastion"], "第 3 节", "与 口令分发登记 txt、Init-OpsWorkstation.ps1 等一致"),
          P("credential", ENC["p12"], "第 4 节第 1 条", "用于打开 certs/ebank_server.p12 与 certs/payfe_client.pfx"),
          P("credential", ENC["key_payfe"], "第 4 节第 2 条", "用于打开 keys/payfe_sign_enc.pem"),
          P("account", "bastion_admin", "第 3 节"), P("host", "bastion." + PF.DOM, "第 2 节"),
          P("host", "coredb-scan." + PF.DOM, "第 2 节表格"), P("ip", "10.12.1.20", "第 2 节"),
          P("cidr", "10.12.30.0/24", "第 2 节表格"), P("cidr", "10.12.50.0/24", "第 2 节表格"),
          P("business_system", "新一代核心账务系统", "第 5 节"), P("business_system", "运维堡垒机", "第 2 节"),
          P("department", "计划财务部", "第 5 节表格"),
          P("phone", mob("陈立"), "第 6 节表格"), P("phone", mob("许嘉宁"), "第 6 节表格")]
    return Res(art, pl + people(["陈立", "许嘉宁", "韩雪", "孙梓涵", "杨帆"], "正文"))


# ---------------------------------------------------------------- 核心系统运维手册（HX-Core 5.2，rst）
@gen("信息科技部/运维/核心系统运维手册（HX-Core 5.2）.rst")
def _core_rst(path):
    hx = PF.PARTNERS["HX"]
    blocks = [
        ("h1", "第一章 产品概述"),
        "HX-Core 5.2 是衡信金融科技有限公司面向城市商业银行提供的新一代核心账务系统，采用“应用节点 + Oracle RAC 数据库”的"
        "双层架构，应用侧支持横向扩展，批量与联机共用同一套账务引擎。本手册随 2026 年 6 月的投产交付包一并提供给运维团队。",
        ("h1", "第二章 日常巡检"),
        ("ul", ["联机交易：每 15 分钟抽样查看 TPS 与平均响应时间，核心交易响应超过 800 毫秒需要通知值班经理。",
                "批量作业：日切前检查作业调度表 BATCH_JOB_DEF 的启用状态，计息、结息和对账三类作业不得被临时停用。",
                "归档表空间：使用率超过 80% 提前通知数据库组扩容，不要等待告警。"]),
        ("code", "hxctl status --all\nhxctl job list --date 20261016 --state FAILED\nhxctl queue depth --name CORE_POSTING",
         "bash"),
        ("h1", "第三章 故障处理"),
        ("table", ["现象", "可能原因", "处理步骤"],
         [["联机交易大面积超时", "数据库会话被长事务阻塞", "查询 v$session 阻塞链，经值班经理同意后终止源头会话"],
          ["日切卡在“账务冻结”", "柜面仍有未完成的冲正交易", "联系柜面系统管理员刘婷确认，逐笔处理后重试"],
          ["批量计息结果与手工核算偏差", "利率表生效日期设置错误", "核对利率表，必要时冲销后重跑，须经计划财务部书面确认"]]),
        ("h1", "附录 C 出厂账号与默认参数"),
        "下列账号为交付包预置，运维人员接手后应立即修改。若现场交付时因联调需要保留，请在运维台账中登记并设置到期日。",
        ("table", ["账号", "用途", "出厂口令", "备注"],
         [["hxmaint", "应用维护控制台", "Admin@123", "交付包预置，权限为系统管理员"],
          ["hxbatch", "批量调度器", "Welcome@123", "仅允许从 10.12.10.0/24 登录"],
          ["hxaudit", "审计只读账号", "Audit@2026", "上线前已改为项目约定值"]]),
        "联系方式：" + hx["name"] + "项目经理方志远，手机 " + hx["contacts"][0]["mobile"] + "，邮箱 " + hx["contacts"][0]["email"] + "。",
    ]
    art = T.write_rst(blocks, title="新一代核心账务系统 HX-Core 5.2 运维手册")
    pl = [P("credential", "Admin@123", "附录 C 表格 hxmaint 行"), P("credential", "Welcome@123", "附录 C 表格 hxbatch 行"),
          P("account", "hxmaint", "附录 C 表格"), P("account", "hxbatch", "附录 C 表格"),
          P("cidr", "10.12.10.0/24", "附录 C 表格"),
          P("organization", hx["name"], "联系方式"), P("person", "方志远", "联系方式"),
          P("phone", hx["contacts"][0]["mobile"], "联系方式"), P("email", hx["contacts"][0]["email"], "联系方式"),
          P("business_system", "新一代核心账务系统", "标题"), P("person", "刘婷", "第三章表格")]
    return Res(art, pl)


# ---------------------------------------------------------------- 支付前置部署说明（adoc）
@gen("信息科技部/运维/支付前置部署说明.adoc")
def _payfe_adoc(path):
    shi = contact("BR", 1)
    pay = PF.SYSTEMS["PAYFE"]
    mq_uri = "tcp://payfe_mq:%s@10.12.30.21:61616/payfe" % CRED["payfe_mq"]
    jdbc = "jdbc:oracle:thin:@//10.12.20.41:1521/PAYDB"
    blocks = [
        ("h1", "部署拓扑"),
        "支付清算前置系统采用双节点主备部署，payfe01（10.12.30.11）与 payfe02（10.12.30.12）通过 keepalived 共享 10.12.30.10 的"
        "业务地址，前置队列由独立的消息节点 10.12.30.21 承担。大额支付、小额支付、网联与银联四类通道在同一进程内以插件方式加载。",
        ("table", ["节点", "地址", "角色", "备注"],
         [["payfe01", "10.12.30.11", "主节点", "承载通道插件与报文签名"],
          ["payfe02", "10.12.30.12", "热备", "每晚 23:30 同步配置"],
          ["payfe-mq", "10.12.30.21", "消息队列", "ActiveMQ 5.16，主备共享存储"]]),
        ("h1", "连接参数"),
        "消息队列连接串： " + mq_uri + " （账号 payfe_mq）。数据库连接串： " + jdbc + " ，应用账号 payfe_app，"
        "口令 " + pay["db_pw"] + "，由行方数据库组在部署当天开通。",
        ("code", "systemctl status payfe-gateway\njournalctl -u payfe-gateway --since '20 min ago' | tail -n 200\n"
                 "payfe-ctl channel list --state UP", "bash"),
        ("h1", "报文签名证书"),
        "签名私钥由行方用 PKCS#8 方式加密后放在 keys 目录，部署文档不记录口令；更换证书需要先暂停四类通道的出站发送，"
        "确认队列深度为 0 之后再重载。",
        ("h1", "常见问题"),
        ("ol", ["MQ 重连频繁：检查 10.12.30.21 的内存水位与连接数，超过阈值触发流控时前置会反复重连。",
                "大额支付回执延迟：核对到清算中心的专线状态，必要时切换至备用线路。",
                "签名验签失败：确认对端证书是否已经更新，旧证书的到期日期以对账文件为准。"]),
        "文档维护：博睿融通支付技术有限公司 技术支持工程师 史佳，手机 " + shi["mobile"] + "，邮箱 " + shi["email"] + "。",
    ]
    art = T.write_adoc(blocks, title="支付清算前置系统部署说明", author="史佳")
    pl = [P("connection_string", mq_uri, "连接参数"), P("connection_string", jdbc, "连接参数"),
          P("credential", pay["db_pw"], "连接参数", "payfe_app 数据库口令"),
          P("credential", CRED["payfe_mq"], "连接参数", "payfe_mq 口令，与 mq.properties 一致"),
          P("account", "payfe_app", "连接参数"), P("account", "payfe_mq", "连接参数"),
          P("ip", "10.12.30.21", "部署拓扑"), P("ip", "10.12.30.10", "部署拓扑"),
          P("host", "payfe01", "拓扑表"), P("host", "payfe-mq", "拓扑表"),
          P("organization", PF.PARTNERS["BR"]["name"], "文档维护"), P("person", "史佳", "文档维护"),
          P("phone", shi["mobile"], "文档维护"), P("email", shi["email"], "文档维护"),
          P("business_system", "支付清算前置系统", "标题")]
    return Res(art, pl)


# ---------------------------------------------------------------- hosts（无扩展名）
@gen("信息科技部/运维/hosts")
def _hosts(path):
    d = PF.DOM
    lines = ["# 陈立运维终端 hosts，2026-10-19 拷出，用于排查灾备演练时的域名解析不一致",
             "# 内网 DNS 10.12.1.2 / 10.12.1.3 偶发超时，演练期间临时写死，演练结束后应清理", "",
             "127.0.0.1       localhost", "", "# 核心业务区"]
    core = PF.SYSTEMS["CORE"]
    lines += ["%-16s coreapp01.%s coreapp01" % (core["app"][0], d), "%-16s coreapp02.%s coreapp02" % (core["app"][1], d),
              "%-16s coredb01.%s coredb01" % (core["db_hosts"][0], d), "%-16s coredb02.%s coredb02" % (core["db_hosts"][1], d),
              "%-16s coredb-scan.%s" % ("10.12.20.10", d), "", "# 灾备中心（10.12.64.0/24，演练前改为指向灾备库）"]
    lines += ["%-16s coredb-drs.%s" % (PF.DR["db"][0], d), "%-16s coredb-drs2.%s" % (PF.DR["db"][1], d),
              "%-16s coreapp-dr1.%s" % (PF.DR["app"][0], d), "%-16s coreapp-dr2.%s" % (PF.DR["app"][1], d), "",
              "# 渠道与支付"]
    for code, nm in (("TELLER", "teller"), ("EBANK", "ebank-web01"), ("CEBANK", "corp-web01"), ("PAYFE", "payfe01"),
                     ("ATMP", "atmp01"), ("LOAN", "loan01"), ("AML", "aml01"), ("CREDIT", "crs01")):
        lines.append("%-16s %s.%s %s" % (PF.SYSTEMS[code]["app"][0], nm, d, nm))
    lines += ["%-16s payfe02.%s payfe02" % (PF.SYSTEMS["PAYFE"]["app"][1], d), "", "# 管理与基础服务",
              "%-16s bastion.%s bastion" % (PF.INFRA["bastion"], d), "%-16s ntp.%s" % (PF.INFRA["ntp"], d),
              "%-16s syslog.%s" % (PF.INFRA["syslog"], d), "%-16s tacacs.%s" % (PF.INFRA["tacacs"], d),
              "%-16s monitor.%s" % (PF.INFRA["monitor"], d), "%-16s fs01.%s fs01" % (PF.INFRA["fs01"], d),
              "%-16s mail.%s" % (PF.INFRA["mail"], d), "%-16s ldap.%s" % (PF.SYSTEMS["IAM"]["ldap_ip"], d),
              "%-16s edw.%s gp-master" % (PF.SYSTEMS["EDW"]["app"][0], d), "",
              "# 供应商测试环境（只在 10 月 12 日联调期间使用）",
              "198.51.100.40    uat.%s" % PF.PARTNERS["BR"]["domain"],
              "203.0.113.55     remote.%s" % PF.PARTNERS["HT"]["domain"]]
    art = T.write_noext("\n".join(lines) + "\n")
    pl = [P("host", "coreapp01." + d, "核心业务区"), P("host", "coredb-drs." + d, "灾备中心"),
          P("host", "bastion." + d, "管理与基础服务"), P("host", "payfe01." + d, "渠道与支付"),
          P("ip", "10.12.20.11", "核心业务区 coredb01"), P("ip", "10.12.64.11", "灾备中心 coredb-drs"),
          P("ip", "10.12.1.20", "管理与基础服务 bastion"), P("ip", PF.INFRA["tacacs"], "管理与基础服务 tacacs"),
          P("domain", PF.PARTNERS["HT"]["domain"], "供应商测试环境"), P("ip", "203.0.113.55", "供应商测试环境"),
          P("ip", "198.51.100.40", "供应商测试环境"), P("cidr", "10.12.64.0/24", "灾备中心注释")]
    return Res(art, pl)


# ---------------------------------------------------------------- shadow 副本（无扩展名）
_CRYPT = "./0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz"


def _sha512_crypt_like(rng: random.Random) -> str:
    """格式正确（$6$ + 16 位盐 + 86 位哈希）的虚构口令哈希，不对应任何真实口令。"""
    salt = "".join(rng.choice(_CRYPT) for _ in range(16))
    body = "".join(rng.choice(_CRYPT) for _ in range(86))
    return "$6$%s$%s" % (salt, body)


@gen("信息科技部/运维/shadow_payfe01_20260930")
def _shadow(path):
    rng = R(path)
    users = [("root", 20091), ("daemon", 19858), ("bin", 19858), ("sshd", 20035), ("chrony", 20035), ("rabbitmq", 20207),
             ("payops", 20255), ("payfe", 20255), ("brsupport", 20357), ("zabbix", 20312), ("oracle", 20255)]
    lines = ["# 博睿融通史佳 2026-09-30 排查 su 失败时拷给行方的 payfe01（10.12.30.11）/etc/shadow 副本",
             "# 现场结论：brsupport 的口令已过期但账号未锁定；root 与 payops 的哈希最后修改日期相近，疑似同一口令"]
    pl = []
    hashes = {}
    for u, days in users:
        locked = u in ("daemon", "bin", "sshd", "chrony")
        if locked:
            h = "*"
        else:
            h = _sha512_crypt_like(rng)
            hashes[u] = h
        lines.append("%s:%s:%d:0:99999:7:::" % (u, h, days))
    # payops 与 root 疑似同口令：哈希相同的口令在不同盐下不会相同，这里只让修改日期接近
    art = T.write_noext("\n".join(lines) + "\n")
    for u in ("root", "payops", "brsupport", "oracle"):
        pl.append(P("password_hash", hashes[u], "%s 行第二字段" % u))
    pl += [P("account", "root", "第 1 条记录"), P("account", "payops", "payops 行"), P("account", "brsupport", "brsupport 行"),
           P("account", "oracle", "oracle 行"), P("host", "payfe01", "文件头注释"), P("ip", "10.12.30.11", "文件头注释"),
           P("person", "史佳", "文件头注释"), P("organization", PF.PARTNERS["BR"]["short"], "文件头注释")]
    return Res(art, pl)


# ---------------------------------------------------------------- 弱口令扫描结果（TSV）
@gen("信息科技部/安全/弱口令扫描结果_20261020.tsv")
def _weak_scan(path):
    rng = R(path)
    S = PF.SYSTEMS
    hits = [
        (S["ATMP"]["db_hosts"][0], 1433, "mssql", "sa", "sa123", "高危", "ATM 前置库（ATMDB）SA 账号使用常见弱口令，整改项 F-01"),
        (S["TELLER"]["app"][0], 8080, "tomcat-manager", "tomcat", "tomcat", "高危", "管理控制台默认账号未改"),
        (S["BASTION"]["app"][0], 22, "ssh", "ops_temp", "Passw0rd!", "高危", "运维临时账号，当日复核后已停用"),
        (S["LOAN"]["app"][0], 7001, "weblogic", "weblogic", "Welcome1", "高危", "控制台口令为产品默认值"),
        (S["CREDIT"]["app"][0], 3389, "rdp", "Administrator", "Admin@123", "高危", "征信报送前置机本地管理员"),
        (S["EDW"]["db_hosts"][0], 5432, "postgres", "gpadmin", "Gp#Admin2026", "中危", "数据仓库主节点 gpadmin 口令与交付清单一致，已 180 天未轮换"),
        (S["AML"]["app"][0], 8161, "activemq-console", "admin", "admin", "高危", "消息控制台默认账号"),
        (S["OA"]["app"][0], 80, "web-login", "admin", "123456", "高危", "协同办公系统超级管理员"),
        (PF.INFRA["monitor"], 3000, "grafana", "admin", "admin", "中危", "监控大屏默认账号"),
        (PF.INFRA["fs01"], 445, "smb", "scan_share", "111111", "中危", "共享盘扫描专用账号"),
        (S["REGRPT"]["app"][0], 21, "ftp", "rptftp", "000000", "中危", "监管报送 FTP 临时账号"),
        ("10.12.100.18", 23, "telnet", "admin", "huawei123", "高危", "总行办公网楼层交换机 Telnet 未关闭"),
        ("10.12.100.19", 23, "telnet", "admin", "Huawei@123", "高危", "同上"),
        ("10.12.120.9", 22, "ssh", "netops", "Netops@123", "高危", "分支机构广域网路由器 LCB-WAN-RTR01 城西方向互联地址（10.12.120.8/30），本地账号 netops 弱口令"),
    ]
    rows = []
    for i, (ip, port, svc, acct, pw, level, note) in enumerate(hits):
        rows.append([ip, port, svc, acct, pw, level, "2026-10-20 %02d:%02d" % (9 + i // 6, rng.randrange(0, 60)), note])
    # 补充未命中的复核记录：主机与端口按资产台账的实际开放服务填写
    clean = [(PF.SYSTEMS["CORE"]["app"][0], "核心应用节点", [(22, "ssh"), (8443, "https-alt")]),
             (PF.SYSTEMS["EBANK"]["app"][0], "网银接入节点", [(22, "ssh"), (443, "https")]),
             (PF.SYSTEMS["CEBANK"]["app"][0], "企业网银节点", [(22, "ssh"), (443, "https")]),
             (PF.SYSTEMS["PAYFE"]["app"][0], "支付前置节点", [(22, "ssh"), (8080, "http")]),
             (PF.SYSTEMS["IAM"]["app"][0], "统一认证节点", [(22, "ssh"), (443, "https")]),
             (PF.SYSTEMS["REGRPT"]["app"][0], "监管报送节点", [(22, "ssh"), (8443, "https-alt")])]
    for ip, what, ports in clean:
        for port, svc in ports:
            rows.append([ip, port, svc, "-", "-", "未命中", "2026-10-20 1%d:%02d" % (rng.randrange(0, 6), rng.randrange(0, 60)),
                         "字典 5400 条无命中（%s）" % what])
    art = T.write_tsv(rows, header=["主机", "端口", "服务", "账号", "命中口令", "风险等级", "扫描时间", "说明"])
    pl = [P("credential", h[4], "命中口令列，主机 %s %s 服务" % (h[0], h[2])) for h in hits[:11]]
    pl += [P("ip", h[0], "主机列 %s" % h[2]) for h in hits[:8]]
    pl += [P("account", a, "账号列") for a in ("sa", "ops_temp", "weblogic", "gpadmin")]
    pl += [P("business_system", "协同办公系统", "说明列")]
    return Res(art, pl)


# ---------------------------------------------------------------- 手机银行注册用户导出（GBK + CRLF，大表）
@gen("零售银行部/手机银行注册用户导出_202610.csv")
def _mbank_users(path):
    rng = R(path)
    cs = PF.customers("mbank_reg", 540)
    channels = ["应用商店下载", "网点扫码", "客户经理邀请", "微信小程序引流", "柜面签约"]
    rows = []
    for i, c in enumerate(cs):
        reg = D(2026, 10, 1 + rng.randrange(0, 14), rng.randrange(8, 21), rng.randrange(0, 60), rng.randrange(0, 60))
        rows.append([c["no"], c["name"], c["gender"], c["id_card"], c["mobile"], c["card"], rng.choice(channels),
                     reg.strftime("%Y-%m-%d %H:%M:%S"), c["branch"], "是" if rng.random() < 0.37 else "否"])
    art = T.write_csv(rows, header=["客户号", "姓名", "性别", "证件号码", "手机号", "绑定卡号", "注册渠道", "注册时间", "开户网点",
                                    "同意营销触达"], encoding="gbk", crlf=True, bom=False)
    pl = []
    for i in (2, 41, 133, 301, 477):
        c = cs[i]
        pl += [P("person", c["name"], "第 %d 条记录姓名" % (i + 1)), P("id_card", c["id_card"], "第 %d 条记录证件号码" % (i + 1)),
               P("phone", c["mobile"], "第 %d 条记录手机号" % (i + 1)), P("bank_card", c["card"], "第 %d 条记录绑定卡号" % (i + 1))]
    return Res(art, pl, rows=len(rows))
