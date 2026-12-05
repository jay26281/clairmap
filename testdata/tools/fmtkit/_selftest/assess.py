"""安全评估资料自测样本：渗透测试报告 docx、等保整改清单 xlsx。

背景为虚构单位"澜川商业银行"，测试方为虚构的"岩澄安全技术有限公司"。问题编号写作 LCB-VUL-2024-序号（虚构单位缩写加报告年份），
漏洞编号用真实格式的 CVE / CNVD（公开漏洞编号可以用真实值，D28），备案证明编号与软著登记号取真实格式；攻击工具与威胁组织只用公开
技术名词与虚构代号 APT-TEST-0001。表格里主机与端口分在两个单元格、问题编号与问题描述分在两个单元格，这些复合值用 parts 登记。
"""
from __future__ import annotations

import random

from .. import ids
from ..conventions import TEST_MARKER_LINE
from ..ooxml.docx import DocxBuilder
from ..ooxml.xlsx import XlsxBuilder
from . import _nt
from ._nt import ABBR, DOM, ORG, P, PV

TESTER = "岩澄安全技术有限公司"


def _pentest(mb, rng: random.Random) -> None:
    www, mapi, oa, db, rd, fs = "203.0.113.10", "203.0.113.11", "10.12.5.40", "10.12.5.21", "10.12.5.33", "10.12.5.60"
    z_inet, z_dmz = ids.network_zone(rng, "互联网接入区"), ids.network_zone(rng, "DMZ 区")
    z_ops = ids.network_zone(rng, "运维管理区")
    app, oa_name = ids.Val("澜川掌银", None, "N"), ids.Val("澜川银行信用卡", None, "N")
    oa_appid, mini_appid = ids.wechat_appid(rng), ids.wechat_appid(rng)
    mini = ids.mini_program_name(rng, platform="wechat")
    sys_core, sys_oa, sys_mbank = (ids.Val(x, None, "N") for x in ("核心业务系统", "OA 协同办公系统", "手机银行服务端"))
    t1, t2, t3, t4, t5 = ("核心业务系统账户查询接口存在 SQL 注入", "OA 系统 Tomcat 管理后台使用默认口令", "应用暴露 Actuator 端点泄露配置",
                          "Web 目录泄露 Git 仓库", "文件服务器共享目录允许匿名访问")
    api = "/%s-core/api/v1/acct/query" % ABBR.lower()          # 与 acct_no 参数对应的账户查询接口
    cve, cnvd = ids.cve(rng), ids.cnvd(rng)
    shell = "/usr/local/tomcat/webapps/ROOT/shell.jsp"
    shell_hash = ids.file_hash("%s:webshell:1" % _nt.INDUSTRY)
    tool, actor = ids.attack_tool("冰蝎"), ids.threat_actor(rng)
    oa_pw = ids.strong_password(rng, 14)
    conn = "jdbc:mysql://%s:3306/lc_oa?user=oa_app&password=%s" % (db, oa_pw)
    repo = ids.code_repo("git.%s" % DOM, "core", "acct-service", "https")
    share = ids.file_share(fs, "finance$")
    ssid1, ssid2 = ids.ssid(rng, suffix="Guest"), ids.ssid(rng, suffix="Office")
    psk = ids.strong_password(rng, 12)
    ad, grp = ids.ad_dns_name(), ids.user_group("Domain Admins", "ad:corp.%s" % DOM)
    p1, p2 = ids.person_name(rng), ids.person_name(rng)
    b = DocxBuilder(author=p1)
    b.title("澜川银行核心业务系统渗透测试报告")
    b.paragraph([TEST_MARKER_LINE])
    b.paragraph("委托单位：%s；测试单位：%s；测试时间：2024-05-13 至 2024-05-17；项目负责人：%s，测试工程师：%s。" % (ORG, TESTER, p1, p2))
    b.heading("一、测试范围", 1)
    b.table([["系统", "访问入口", "服务器", "所属区域"],
             [str(sys_core), "https://www.%s/" % DOM, www, str(z_inet)],
             [str(sys_oa), "http://oa.%s:8080/" % DOM, oa, str(z_dmz)],
             [str(sys_mbank), "https://mapi.%s/" % DOM, mapi, str(z_dmz)],
             ["手机银行 App", "%s（Android / iOS 客户端 5.8.2）" % app, "—", "—"],
             ["信用卡微信公众号", "%s（服务号），AppID %s" % (oa_name, oa_appid), "—", "—"],
             ["信用卡小程序", "%s，AppID %s" % (mini, mini_appid), "—", "—"]])
    b.heading("二、开放端口与服务", 1)
    b.table([["主机", "端口/协议", "服务", "产品与版本"],
             [www, "443/tcp", "https", "nginx 1.18.0"], [oa, "8080/tcp", "http", "Apache Tomcat 8.5.31"],
             [db, "3306/tcp", "mysql", "MySQL 5.7.42"], [rd, "6379/tcp", "redis", "Redis key-value store 6.2.13"]])
    b.heading("三、问题汇总", 1)
    rows = [["编号", "问题", "风险等级", "位置", "状态"]]
    issues = [(1, t1, "高", api, "未修复"), (2, t2, "高", "/manager/html", "已修复"), (3, t3, "中", "/actuator/env", "未修复"),
              (4, t4, "中", "/.git/config", "未修复"), (5, t5, "中", str(share), "未修复")]
    for n, t, lv, loc, st in issues:
        rows.append([ids.issue_id(ABBR, n), t, lv, loc, st])
    b.table(rows)
    b.heading("四、问题详情", 1)
    b.heading("%s %s" % (ids.issue_id(ABBR, 1), t1), 2)
    b.paragraph("对接口 POST https://www.%s%s 的 acct_no 参数注入单引号，响应返回数据库错误；后端数据库为 MySQL 5.7.42（%s:3306）。"
                % (DOM, api, db))
    b.heading("%s %s" % (ids.issue_id(ABBR, 2), t2), 2)
    b.paragraph("使用默认账号 tomcat / tomcat 登录 http://oa.%s:8080/manager/html 成功，部署 WAR 包后获得 WebShell，"
                "落地文件 %s（SHA-256 %s）。测试使用工具%s，攻击链参考威胁组织 %s 的公开手法。Tomcat 8.5.31 另有 %s 与 %s 两项已披露问题。"
                % (DOM, shell, shell_hash, tool, actor, cve, cnvd))
    b.heading("%s %s" % (ids.issue_id(ABBR, 3), t3), 2)
    b.paragraph("访问 http://oa.%s:8080/actuator/env 可读取数据源配置：%s。" % (DOM, conn))
    b.heading("%s %s" % (ids.issue_id(ABBR, 4), t4), 2)
    b.paragraph("访问 https://www.%s/.git/config 返回仓库配置，其中 remote 地址为 %s。" % (DOM, repo))
    b.heading("%s %s" % (ids.issue_id(ABBR, 5), t5), 2)
    b.paragraph("匿名会话可读取共享 %s，内含财务月报与账户清单。" % share)
    b.heading("五、其他测试结论", 1)
    b.paragraph("无线网络 %s 使用 WPA2-PSK，预共享口令 %s 与现场张贴的口令相同；员工网络 %s 的接入点可被伪造。"
                "取得域内一台终端后，利用域用户列表枚举到 %s 成员，目录域 %s 存在被接管风险。" % (ssid1, psk, ssid2, grp, ad))
    b.properties(title="澜川银行核心业务系统渗透测试报告", author=p1, last_modified_by=p2, company=TESTER)
    pl = [P("organization", ORG, "文首：委托单位", fictional_grade="N"), P("organization", TESTER, "文首：测试单位", fictional_grade="N"),
          P("person", p1, "文首：项目负责人"), P("person", p2, "文首：测试工程师"),
          PV("business_system", sys_core, "一、测试范围 第 2 行"), PV("business_system", sys_oa, "一、测试范围 第 3 行"),
          PV("business_system", sys_mbank, "一、测试范围 第 4 行"),
          PV("network_zone", z_inet, "一、测试范围 第 2 行 所属区域", attributes={"tier": "internet"}),
          PV("network_zone", z_dmz, "一、测试范围 第 3 行 所属区域", attributes={"tier": "dmz"}),
          PV("mobile_app", app, "一、测试范围 第 5 行", attributes={"platform": "android", "version": "5.8.2"}),
          PV("official_account", oa_name, "一、测试范围 第 6 行", attributes={"platform": "wechat", "account_type": "service"}),
          PV("app_id", oa_appid, "一、测试范围 第 6 行", attributes={"id_kind": "appid"}),
          PV("mini_program", mini, "一、测试范围 第 7 行", attributes={"platform": "wechat", "mp_kind": "mini_program"}),
          PV("app_id", mini_appid, "一、测试范围 第 7 行", attributes={"id_kind": "appid"}),
          P("url", "https://www.%s/" % DOM, "一、测试范围 第 2 行", fictional_grade="A", attributes={"url_kind": "web"}),
          P("url", "http://oa.%s:8080/" % DOM, "一、测试范围 第 3 行", fictional_grade="A", attributes={"url_kind": "web"}),
          P("url", "https://mapi.%s/" % DOM, "一、测试范围 第 4 行", fictional_grade="A", attributes={"url_kind": "api_base"}),
          P("ip", www, "一、测试范围 第 2 行", fictional_grade="A"), P("ip", oa, "一、测试范围 第 3 行", fictional_grade="A"),
          PV("service", ids.service(www, 443), "二、开放端口与服务 第 2 行（主机与端口在两个单元格）", parts=[www, "443/tcp"],
             attributes={"service_name": "https", "state": "open"}),
          PV("service", ids.service(oa, 8080), "二、开放端口与服务 第 3 行", parts=[oa, "8080/tcp"],
             attributes={"service_name": "http", "state": "open"}),
          PV("service", ids.service(db, 3306), "二、开放端口与服务 第 4 行", parts=[db, "3306/tcp"],
             attributes={"service_name": "mysql", "state": "open", "role": "db"}),
          PV("service", ids.service(rd, 6379), "二、开放端口与服务 第 5 行", parts=[rd, "6379/tcp"],
             attributes={"service_name": "redis", "state": "open", "role": "db"}),
          PV("product", ids.product("nginx", "1.18.0"), "二、开放端口与服务 第 2 行"),
          PV("product", ids.product("Apache Tomcat", "8.5.31"), "二、开放端口与服务 第 3 行"),
          PV("product", ids.product("MySQL", "5.7.42"), "二、开放端口与服务 第 4 行"),
          PV("product", ids.product("Redis key-value store", "6.2.13"), "二、开放端口与服务 第 5 行")]
    for n, t, lv, loc, st in issues:
        pl.append(PV("reported_issue", ids.reported_issue(ABBR, n, t), "三、问题汇总 第 %d 行（编号与问题在两个单元格）" % (n + 1),
                     parts=[ids.issue_id(ABBR, n), t],
                     attributes={"kind": "finding", "severity": {"高": "high", "中": "medium"}[lv],
                                 "status": "fixed" if st == "已修复" else "open", "source_report": "渗透测试报告 V1.0"}))
    pl += [PV("web_path", ids.web_path("www.%s" % DOM, api), "三、问题汇总 LCB-VUL-2024-001 位置列", attributes={"kind": "api", "methods": "POST"}),
           PV("web_path", ids.web_path("oa.%s" % DOM, "/manager/html", 8080), "三、问题汇总 LCB-VUL-2024-002 位置列",
              attributes={"kind": "admin"}),
           PV("web_path", ids.web_path("oa.%s" % DOM, "/actuator/env", 8080), "三、问题汇总 LCB-VUL-2024-003 位置列",
              attributes={"kind": "debug"}),
           PV("web_path", ids.web_path("www.%s" % DOM, "/.git/config"), "三、问题汇总 LCB-VUL-2024-004 位置列",
              attributes={"kind": "static"}),
           P("url", "https://www.%s%s" % (DOM, api), "四、问题详情 001 段落", fictional_grade="A", attributes={"url_kind": "api_base"}),
           PV("file_share", share, "三、问题汇总 005 位置列与 005 详情", attributes={"protocol": "smb", "anonymous": True}),
           PV("file_path", ids.file_path(oa, shell), "四、问题详情 002 段落（落地文件，主机见前文 URL）", attributes={"kind": "webshell"}),
           PV("file_hash", shell_hash, "四、问题详情 002 段落 SHA-256", attributes={"sample": "webshell"}),
           PV("threat_entity", tool, "四、问题详情 002 段落", attributes={"kind": "attack_tool"}),
           PV("threat_entity", actor, "四、问题详情 002 段落", attributes={"kind": "threat_actor"}),
           PV("vulnerability", cve, "四、问题详情 002 段落"), PV("vulnerability", cnvd, "四、问题详情 002 段落"),
           P("account", "tomcat", "四、问题详情 002 段落（默认账号）", normalized="tomcat@%s:8080/tcp" % oa, fictional_grade="A",
             attributes={"account_kind": "application", "default": True}),
           P("credential", "tomcat", "四、问题详情 002 段落（默认口令）", fictional_grade="A",
             attributes={"credential_kind": "default_password"}),
           P("connection_string", conn, "四、问题详情 003 段落", fictional_grade="A"),
           P("credential", oa_pw, "四、问题详情 003 段落 连接串中的口令", "与连接串同为一处出现", fictional_grade="A",
             attributes={"credential_kind": "password"}),
           P("account", "oa_app", "四、问题详情 003 段落 连接串中的用户", normalized="oa_app@%s:3306/tcp" % db,
             fictional_grade="A", attributes={"account_kind": "database"}),
           P("database", "lc_oa", "四、问题详情 003 段落 连接串中的库名", fictional_grade="N"),
           PV("code_repo", repo, "四、问题详情 004 段落 remote 地址"),
           PV("wifi", ssid1, "五、其他测试结论", attributes={"security": "WPA2-PSK", "purpose": "guest"}),
           PV("wifi", ssid2, "五、其他测试结论", attributes={"purpose": "office"}),
           P("credential", psk, "五、其他测试结论 预共享口令", fictional_grade="A", attributes={"credential_kind": "psk"}),
           PV("user_group", grp, "五、其他测试结论（Domain Admins 成员）"),
           PV("ad_domain", ad, "五、其他测试结论", attributes={"kind": "ad_domain"})]
    mb.add("assess/渗透测试报告_核心业务系统_V1.0.docx", b.build(), format="docx",
           scenario="渗透测试报告：测试范围、开放端口、问题汇总与详情，覆盖默认口令、WebShell、配置泄露、Git 泄露、匿名共享、无线与域",
           features=["doc_properties", "unc_path"], planted=pl,
           risks=["plaintext_credential", "default_or_weak_password", "privileged_account_exposure"])


def _dengbao_xlsx(mb, rng: random.Random) -> None:
    items = [
        ("网络区域", ids.network_zone(rng, "互联网接入区"), "边界防护（安全区域边界）", "边界防火墙存在 any 到 any 的放行策略", "高", "收敛访问控制策略", "网络运维部"),
        ("业务系统", ids.Val("核心业务系统", None, "N"), "身份鉴别（安全计算环境）", "管理员账号未启用双因素认证", "高", "接入统一认证并启用 OTP", "信息科技部"),
        ("网络区域", ids.network_zone(rng, "DMZ 区"), "入侵防范（安全区域边界）", "未部署入侵防御设备", "中", "新增 IPS 并启用阻断", "信息安全部"),
        ("网络区域", ids.network_zone(rng, "运维管理区"), "网络架构（安全通信网络）", "运维终端可直接访问生产数据库", "中", "经堡垒机统一接入", "网络运维部"),
        ("机房", ids.Val("澜川银行同城灾备中心", None, "N"), "物理访问控制（安全物理环境）", "机房出入口未部署电子门禁", "中", "加装门禁与监控", "信息科技部"),
        ("数据库", ids.Val("lc_core", None, "N"), "数据保密性（安全计算环境）", "客户证件号字段明文存储", "高", "字段加密或脱敏存储", "信息科技部"),
        ("设备", ids.product("玄武防火墙", "NF6000", oss=False, display="玄武防火墙 NF6000"), "恶意代码防范（安全区域边界）",
         "特征库超过 90 天未升级", "低", "纳入季度升级计划", "网络运维部"),
        ("业务系统", ids.Val("手机银行服务端", None, "N"), "数据完整性（安全计算环境）", "关键交易报文缺少签名校验", "中", "增加报文签名与验签", "信息科技部")]
    owners = [ids.person_name(rng) for _ in range(4)]
    rows = [["问题编号", "对象类型", "对象", "测评项", "不符合情况", "风险等级", "整改措施", "责任部门", "责任人", "计划完成", "状态"]]
    types = {"网络区域": "network_zone", "业务系统": "business_system", "机房": "facility", "数据库": "database", "设备": "product"}
    pl = []
    depts: dict = {}
    for i, (kind, obj, item, desc, lv, fix, dept) in enumerate(items):
        n = 11 + i
        owner = owners[i % len(owners)]
        rows.append([ids.issue_id(ABBR, n), kind, str(obj), item, desc, lv, fix, dept, owner, "2024-06-%02d" % (10 + 2 * i), "整改中"])
        r = i + 2
        pl.append(PV(types[kind], obj, "「整改项」C%d" % r, attributes={"environment": "prod"} if kind == "业务系统" else {}))
        pl.append(PV("reported_issue", ids.reported_issue(ABBR, n, desc), "「整改项」A%d 与 E%d（问题编号与描述在两个单元格）" % (r, r),
                     parts=[ids.issue_id(ABBR, n), desc],
                     attributes={"kind": "finding", "severity": {"高": "high", "中": "medium", "低": "low"}[lv], "status": "open",
                                 "compliance_ref": item}))
        if dept not in depts:
            depts[dept] = True
            pl.append(P("department", dept, "「整改项」H%d" % r, fictional_grade="A"))
    for o in owners:
        pl.append(P("person", o, "「整改项」责任人列"))
    rows.append([TEST_MARKER_LINE])
    sys_rows = [["系统名称", "保护等级", "备案证明编号", "软件著作权登记号", "备案日期", "测评机构"]]
    mlps = [ids.mlps_number(rng) for _ in range(3)]
    sc = [ids.softcopyright_number(rng) for _ in range(2)]
    for i, name in enumerate(("核心业务系统", "手机银行服务端", "OA 协同办公系统")):
        sys_rows.append([name, "第三级" if i < 2 else "第二级", str(mlps[i]), str(sc[i]) if i < 2 else "", "2023-11-0%d" % (2 + i), TESTER])
        pl.append(PV("filing_number", mlps[i], "「备案信息」C%d" % (i + 2), attributes={"filing_kind": "mlps"}))
        if i < 2:
            pl.append(PV("filing_number", sc[i], "「备案信息」D%d" % (i + 2), attributes={"filing_kind": "softcopyright"}))
    pl.append(P("organization", TESTER, "「备案信息」测评机构列", fictional_grade="N"))
    sys_rows.append([TEST_MARKER_LINE])
    da = [ids.Val(x, None, "N") for x in ids.DATA_ASSETS] + [ids.Val("lc_core.t_acct_info", None, "N")]
    asset_rows = [["数据资产", "所属系统", "数据分类", "数据级别", "记录数"]]
    for i, d in enumerate(da):
        asset_rows.append([str(d), ["核心业务系统", "核心业务系统", "信贷系统", "理财系统", "核心业务系统"][i], "客户信息" if i != 1 else "交易信息",
                           "重要" if i != 3 else "一般", 1200000 * (i + 1)])
        pl.append(PV("data_asset", d, "「数据资产」A%d" % (i + 2), attributes={"data_level": "重要" if i != 3 else "一般"}))
    asset_rows.append([TEST_MARKER_LINE])
    b = XlsxBuilder()
    b.add_sheet("整改项", rows, col_widths=[20, 10, 24, 20, 34, 8, 24, 12, 8, 12, 8], freeze="A2")
    b.add_sheet("备案信息", sys_rows, col_widths=[18, 10, 22, 22, 12, 22])
    b.add_sheet("数据资产", asset_rows, col_widths=[28, 16, 12, 10, 12])
    b.properties(title="等保整改清单 2024", creator="信息安全部", company=ORG, description=TEST_MARKER_LINE)
    mb.add("assess/等保整改清单_2024.xlsx", b.build(), format="xlsx",
           scenario="等保测评后的整改清单：问题编号与描述分列，对象涵盖网络区域、业务系统、机房、数据库与安全设备，另含备案编号与数据资产两张表",
           features=["doc_properties"], planted=pl, risks=[])


def run(mb, rng: random.Random) -> None:
    """生成 assess/ 下的样本并登记 manifest。"""
    _pentest(mb, rng)
    _dengbao_xlsx(mb, rng)
