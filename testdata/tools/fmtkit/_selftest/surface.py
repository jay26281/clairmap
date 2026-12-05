"""暴露面与扫描资料自测样本：nmap / masscan / fscan / dirsearch 输出、互联网暴露面清单 xlsx、网关 OpenAPI。

背景为虚构单位"澜川商业银行"（lanchuan-bank.example）：外联区的官网与手机银行网关用文档地址段 203.0.113.0/24，
内网主机用 10.12.0.0/16。重点是 M1 新类型 service（主机与端口分在不同位置，用 parts 描述）与 web_path
（站点只在输出的抬头里出现，规范值 `<站点>#<路径>`），以及 product、asn、certificate、filing_number 等。
所有口令、MAC、证书指纹都是虚构值。
"""
from __future__ import annotations

import random

from .. import ids
from .. import textfmt as T
from ..conventions import TEST_MARKER_LINE
from ..ooxml.xlsx import XlsxBuilder
from . import _nt
from ._nt import DOM, P, PV


_HDR = "%-9s%-6s%-14s%s" % ("PORT", "STATE", "SERVICE", "VERSION")      # 与 _svc_line 的列宽一致


def _svc_line(port: int, proto: str, extra: str = "") -> str:
    name, prod, ver = ids.SERVICE_CATALOG[port]
    banner = (prod + (" " + ver if ver else "")) if prod else ""
    return ("%-9s%-6s%-14s%s" % ("%d/%s" % (port, proto), "open", name, (banner + extra).strip())).rstrip()


def _nmap(mb, rng: random.Random) -> None:
    www, mapi, oa, fs = "203.0.113.10", "203.0.113.11", "10.12.5.40", "10.12.5.60"
    mac = ids.mac_address(rng)
    default_user = "tomcat"
    lines = [
        "# Nmap 7.94 scan initiated Mon May 20 09:30:12 2024 as: nmap -sS -sV -p- -T4 --script "
        "http-enum,http-default-accounts,smb-enum-shares -oN dmz_scan.txt 203.0.113.10-11 10.12.5.40 10.12.5.60",
        "Nmap scan report for www.%s (%s)" % (DOM, www), "Host is up (0.0031s latency).",
        "Not shown: 65532 closed tcp ports (reset)", _HDR,
        _svc_line(22, "tcp", " Ubuntu 3ubuntu0.7 (Ubuntu Linux; protocol 2.0)"), _svc_line(80, "tcp"),
        _svc_line(443, "tcp"), "Service Info: OS: Linux; CPE: cpe:/o:linux:linux_kernel", "",
        "Nmap scan report for mapi.%s (%s)" % (DOM, mapi), "Host is up (0.0040s latency).",
        "Not shown: 65533 closed tcp ports (reset)", _HDR,
        _svc_line(443, "tcp"), _svc_line(8443, "tcp"), "", "Nmap scan report for oa.%s (%s)" % (DOM, oa),
        "Host is up (0.00088s latency).", "Not shown: 65533 closed tcp ports (reset)",
        _HDR, _svc_line(22, "tcp"), _svc_line(8080, "tcp"),
        "| http-enum: ", "|   /admin/: Possible admin folder", "|   /manager/html: Apache Tomcat (401 Unauthorized)",
        "|_  /host-manager/html: Apache Tomcat (401 Unauthorized)", "| http-default-accounts: ",
        "|   [Apache Tomcat] at /manager/html/", "|_    %s:%s" % (default_user, default_user),
        "", "Nmap scan report for fs01.%s (%s)" % (DOM, fs), "Host is up (0.00051s latency).",
        "Not shown: 65534 closed tcp ports (reset)", _HDR,
        _svc_line(445, "tcp"), "MAC Address: %s (Unknown)" % mac, "",
        "Host script results:", "| smb-enum-shares: ", "|   account_used: guest",
        "|   \\\\%s\\ADMIN$: " % fs, "|     Type: STYPE_DISKTREE_HIDDEN", "|     Anonymous access: <none>",
        "|   \\\\%s\\finance$: " % fs, "|     Type: STYPE_DISKTREE_HIDDEN", "|     Comment: 财务共享",
        "|_    Anonymous access: READ", "",
        "Nmap done: 16 IP addresses (4 hosts up) scanned in 312.45 seconds"]
    pl = [PV("ip", ids.Val(www, None, "A"), "「Nmap scan report」www 行"),
          PV("ip", ids.Val(oa, None, "A"), "「Nmap scan report」oa 行"),
          PV("domain", ids.Val("www." + DOM, None, "A"), "「Nmap scan report」www 行"),
          PV("domain", ids.Val("mapi." + DOM, None, "A"), "「Nmap scan report」mapi 行"),
          PV("service", ids.service(www, 22), "www 主机 22/tcp 行", parts=[www, "22/tcp"],
             attributes={"service_name": "ssh", "state": "open"}),
          PV("service", ids.service(www, 443), "www 主机 443/tcp 行", parts=[www, "443/tcp"],
             attributes={"service_name": "https", "state": "open"}),
          PV("service", ids.service(mapi, 8443), "mapi 主机 8443/tcp 行", parts=[mapi, "8443/tcp"],
             attributes={"service_name": "https-alt", "state": "open"}),
          PV("service", ids.service(oa, 8080), "oa 主机 8080/tcp 行", parts=[oa, "8080/tcp"],
             attributes={"service_name": "http-proxy", "product": "Apache Tomcat", "state": "open"}),
          PV("service", ids.service(fs, 445), "fs01 主机 445/tcp 行", parts=[fs, "445/tcp"],
             attributes={"service_name": "microsoft-ds", "role": "mgmt", "state": "open"}),
          PV("product", ids.product("OpenSSH", "8.9p1"), "22/tcp 行 VERSION 列"),
          PV("product", ids.product("nginx", "1.18.0"), "80/tcp 行 VERSION 列"),
          PV("product", ids.product("Apache Tomcat", "8.5.31"), "8080/tcp 行 VERSION 列"),
          PV("web_path", ids.web_path(oa, "/manager/html", 8080), "http-enum 结果（站点见 8080/tcp 行）",
             attributes={"kind": "admin", "status_code": 401}),
          PV("web_path", ids.web_path(oa, "/admin/", 8080), "http-enum 结果",
             attributes={"kind": "admin", "is_dir": True}),
          P("account", default_user, "http-default-accounts 结果", normalized="%s@%s:8080/tcp" % (default_user, oa),
            fictional_grade="A", attributes={"account_kind": "application", "default": True}),
          P("credential", default_user, "http-default-accounts 结果", fictional_grade="A",
            attributes={"credential_kind": "default_password"}),
          PV("file_share", ids.file_share(fs, "finance$"), "smb-enum-shares 结果（匿名可读）",
             attributes={"protocol": "smb", "admin_share": False, "anonymous": True}),
          PV("mac", ids.Val(mac, None, "A"), "445/tcp 之后的 MAC Address 行")]
    mb.add("scan/nmap_dmz_20240520.txt", T.write_text("\n".join(lines), marker_prefix="# "), format="txt",
           scenario="外联区与内网 OA、文件服务器的 nmap 全端口扫描输出：Tomcat 管理后台使用默认账号，文件共享允许匿名读取",
           features=["unc_path"], planted=pl, risks=["plaintext_credential", "default_or_weak_password"])


def _masscan(mb, rng: random.Random) -> None:
    hosts = [("198.51.100.21", [22, 443]), ("198.51.100.34", [3389, 6379, 9200]), ("198.51.100.52", [80, 8080, 27017])]
    lines = ["#masscan"]
    pl = []
    ts = 1716168000
    for ip, ports in hosts:
        for p in ports:
            ts += rng.randrange(1, 9)
            lines.append("open tcp %d %s %d" % (p, ip, ts))
            if p in (3389, 6379, 9200, 27017, 22):
                pl.append(PV("service", ids.service(ip, p), "masscan 输出 open tcp %d %s 行" % (p, ip),
                             parts=["open tcp %d %s" % (p, ip)],
                             attributes={"state": "open", "exposed": True,
                                         "role": {3389: "rdp", 6379: "db", 9200: "db", 27017: "db", 22: "ssh"}[p]}))
    lines.append("# end")
    pl.append(PV("ip", ids.Val("198.51.100.34", None, "A"), "3389 / 6379 / 9200 三行"))
    pl.append(PV("cidr", ids.Val("198.51.100.0/24", None, "A"), "扫描范围（抬头注释）"))
    lines.insert(1, "# masscan -p22,80,443,3389,6379,8080,9200,27017 198.51.100.0/24 --rate 2000 -oL exposure_20240520.log")
    mb.add("scan/masscan_exposure_20240520.log", T.write_text("\n".join(lines), marker_prefix="# ", ext="log"),
           format="log", scenario="对外暴露网段的 masscan 列表输出：公网 3389、Redis 与 Elasticsearch 端口对外开放",
           planted=pl, risks=[])


def _fscan(mb, rng: random.Random) -> None:
    db, rd, oa = "10.12.5.21", "10.12.5.33", "10.12.5.40"
    weak = "123456"
    lines = ["                     fscan version: 1.8.3", "start infoscan",
             "(icmp) Target %s     is alive" % db, "(icmp) Target %s     is alive" % rd,
             "(icmp) Target %s     is alive" % oa, "[*] Icmp alive hosts len is: 3",
             "%s:22 open" % db, "%s:3306 open" % db, "%s:6379 open" % rd, "%s:8080 open" % oa,
             "[*] alive ports len is: 4", "start vulscan",
             "[*] WebTitle: http://%s:8080   code:200 len:3127   title:OA协同办公系统" % oa,
             "[+] InfoScan:http://%s:8080   [Tomcat]" % oa,
             "[+] Redis:%s:6379 unauthorized file:/data/dump.rdb" % rd,
             "[+] mysql:%s:3306:root %s" % (db, weak),
             "[+] SSH:%s:22:root %s" % (db, weak),
             "[+] http://%s:8080/manager/html poc-yaml-tomcat-manager-weak-password [{username tomcat} {password tomcat}]" % oa,
             "已完成 4/4", "[*] 扫描结束,耗时: 8.215s"]
    pl = [PV("service", ids.service(db, 22), "open 行 %s:22" % db, parts=["%s:22" % db],
             attributes={"state": "open", "role": "ssh"}),
          PV("service", ids.service(db, 3306), "open 行 %s:3306" % db, parts=["%s:3306" % db],
             attributes={"state": "open", "role": "db", "service_name": "mysql"}),
          PV("service", ids.service(rd, 6379), "未授权访问行 Redis:%s:6379" % rd, parts=["%s:6379" % rd],
             attributes={"state": "open", "role": "db", "service_name": "redis"}),
          PV("service", ids.service(oa, 8080), "open 行 %s:8080" % oa, parts=["%s:8080" % oa],
             attributes={"state": "open", "role": "web"}),
          PV("ip", ids.Val(db, None, "A"), "存活主机行"), PV("ip", ids.Val(rd, None, "A"), "存活主机行"),
          P("url", "http://%s:8080" % oa, "WebTitle 行", fictional_grade="A",
            attributes={"url_kind": "web", "title": "OA协同办公系统", "server": "Tomcat"}),
          PV("web_path", ids.web_path(oa, "/manager/html", 8080), "弱口令 POC 行", attributes={"kind": "admin"}),
          P("account", "root", "mysql 与 SSH 弱口令行", normalized="root@%s:3306/tcp" % db, fictional_grade="A",
            attributes={"account_kind": "database", "privileged": True}),
          P("credential", weak, "mysql 与 SSH 弱口令行", fictional_grade="A",
            attributes={"credential_kind": "password", "strength": "weak"})]
    mb.add("scan/fscan_internal_20240520.txt", T.write_text("\n".join(lines), marker_prefix="# "), format="txt",
           scenario="内网 fscan 扫描结果：MySQL 与 SSH 使用 root/123456，Redis 未授权访问，Tomcat 管理后台弱口令",
           planted=pl, risks=["plaintext_credential", "default_or_weak_password", "privileged_account_exposure"])


def _dirsearch(mb, rng: random.Random) -> None:
    site = "oa.%s" % DOM
    paths = [("200", "3KB", "/login.jsp"), ("302", "0B", "/admin"), ("403", "1KB", "/manager/html"),
             ("200", "2KB", "/actuator/env"), ("200", "13MB", "/actuator/heapdump"), ("401", "1KB", "/druid/index.html"),
             ("200", "4KB", "/swagger-ui.html"), ("200", "892B", "/.git/config"), ("200", "1MB", "/backup.zip"),
             ("200", "3KB", "/lcb-oa/api/v1/user/list")]
    lines = ["  _|. _ _  _  _  _ _|_    v0.4.3", " (_||| _) (/_(_|| (_| )", "",
             "Extensions: jsp, do, action | HTTP method: GET | Threads: 25 | Wordlist size: 11460", "",
             "Output File: /home/ops/reports/%s_8080/_24-05-20_09-41-12.txt" % site, "",
             "Target: http://%s:8080/" % site, "", "[09:41:12] Starting: "]
    pl = [P("url", "http://%s:8080/" % site, "Target 行", fictional_grade="A", attributes={"url_kind": "web"}),
          P("domain", site, "Target 行", fictional_grade="A")]
    sec = 12
    for code, size, path in paths:
        sec += rng.randrange(1, 4)
        extra = "  ->  http://%s:8080%s/" % (site, path) if code == "302" else ""
        lines.append("[09:41:%02d] %s - %5s  - %s%s" % (sec, code, size, path, extra))
        kind = {"/login.jsp": "page", "/admin": "admin", "/manager/html": "admin", "/actuator/env": "debug",
                "/actuator/heapdump": "debug", "/druid/index.html": "admin", "/swagger-ui.html": "debug",
                "/.git/config": "static", "/backup.zip": "static", "/lcb-oa/api/v1/user/list": "api"}[path]
        pl.append(PV("web_path", ids.web_path(site, path, 8080), "输出行 %s %s（站点见 Target 行）" % (code, path),
                     attributes={"kind": kind, "status_code": int(code)}))
    lines += ["", "Task Completed"]
    mb.add("scan/dirsearch_oa_20240520.txt", T.write_text("\n".join(lines), marker_prefix="# "), format="txt",
           scenario="对 OA 系统的 dirsearch 目录扫描输出：站点只出现在 Target 行，命中 actuator、.git、备份包等敏感路径",
           planted=pl, risks=[])


def _exposure_xlsx(mb, rng: random.Random) -> None:
    rows = [["序号", "域名", "IP 地址", "ASN", "端口/协议", "服务", "产品与版本", "页面标题", "访问地址", "ICP 备案号",
             "证书 SHA-256 指纹", "备注"]]
    plan = [("www", "203.0.113.10", 443, "官网首页", True), ("www", "203.0.113.10", 80, "301 跳转", False),
            ("www", "203.0.113.10", 22, "", False), ("mapi", "203.0.113.11", 443, "手机银行网关", True),
            ("mapi", "203.0.113.11", 8443, "网关管理端", True), ("oa", "198.51.100.41", 8080, "OA 协同办公系统", False),
            ("mail", "198.51.100.25", 25, "", False), ("vpn", "198.51.100.30", 443, "SSL VPN 登录", True),
            ("pay", "203.0.113.20", 443, "快捷支付", True), ("ftp", "198.51.100.60", 21, "", False),
            ("kf", "203.0.113.31", 9200, "", False), ("h5", "203.0.113.12", 443, "信用卡 H5", True)]
    asn_of = {"203.0.113": ids.asn(rng), "198.51.100": ids.asn(rng)}
    seen_ip: set = set()
    seen_dom: set = set()
    certs: dict = {}
    icps: dict = {}
    pl = []
    for i, (sub, ip, port, title, tls) in enumerate(plan, 1):
        dom = "%s.%s" % (sub, DOM)
        prefix = ip.rsplit(".", 1)[0]
        name, prod, ver = ids.SERVICE_CATALOG[port] if port in ids.SERVICE_CATALOG else ("", "", "")
        proto = "tcp"
        scheme = "https" if tls else "http"
        url = "%s://%s/" % (scheme, dom) if port in (80, 443) else "%s://%s:%d/" % (scheme, dom, port)
        cert = new_cert = None
        if tls:
            new_cert = dom not in certs
            cert = certs.setdefault(dom, ids.file_hash("%s:cert:%s" % (_nt.INDUSTRY, dom)))
        icp = new_icp = None
        if port in (443, 80) and sub in ("www", "pay", "h5"):
            new_icp = sub not in icps
            icp = icps.setdefault(sub, ids.icp_number(rng, "沪", suffix=1 + len(icps)))
        rows.append([i, dom, ip, str(asn_of[prefix]), "%d/%s" % (port, proto), name, (prod + " " + ver).strip(), title,
                     url if title else "", str(icp) if icp else "", str(cert) if cert else "", ""])
        r = i + 1
        if ip not in seen_ip:
            seen_ip.add(ip)
            pl.append(PV("ip", ids.Val(ip, None, "A"), "「暴露面清单」C%d" % r))
            pl.append(PV("asn", asn_of[prefix], "「暴露面清单」D%d" % r, attributes={"kind": "documentation"}))
        if dom not in seen_dom:
            seen_dom.add(dom)
            pl.append(PV("domain", ids.Val(dom, None, "A"), "「暴露面清单」B%d" % r))
        pl.append(PV("service", ids.service(ip, port), "「暴露面清单」C%d 与 E%d（主机与端口在两个单元格）" % (r, r),
                     parts=[ip, "%d/%s" % (port, proto)],
                     attributes={"service_name": name or "unknown", "state": "open",
                                 "exposed": True}))
        if prod and prod in ("nginx", "Apache Tomcat", "OpenSSH", "vsftpd", "Elasticsearch REST API", "MySQL") and ver:
            pl.append(PV("product", ids.product(prod, ver), "「暴露面清单」G%d" % r))
        if title:
            pl.append(PV("url", ids.Val(url, None, "A"), "「暴露面清单」I%d" % r, attributes={"url_kind": "web", "title": title}))
        if new_icp:
            pl.append(PV("filing_number", icp, "「暴露面清单」J%d" % r, attributes={"filing_kind": "icp"}))
        if new_cert:
            pl.append(PV("certificate", ids.Val(str(cert), "sha256:%s" % cert, "A"), "「暴露面清单」K%d" % r,
                         attributes={"purpose": "tls_server", "subject_cn": dom}))
    rows.append([TEST_MARKER_LINE])
    b = XlsxBuilder()
    b.add_sheet("暴露面清单", rows, col_widths=[6, 28, 16, 10, 12, 14, 24, 20, 36, 24, 66, 10], freeze="C2")
    b.add_sheet("说明", [["项目", "内容"], ["数据来源", "自有资产测绘与 masscan 复核（虚构数据）"], ["扫描时间", "2024-05-20"],
                       ["范围", "203.0.113.0/24、198.51.100.0/24"], [TEST_MARKER_LINE]])
    b.properties(title="澜川银行互联网暴露面清单 2024Q2", creator="信息安全部", company=_nt.ORG,
                 description=TEST_MARKER_LINE)
    mb.add("exposure/互联网暴露面清单_2024Q2.xlsx", b.build(), format="xlsx",
           scenario="季度互联网暴露面资产清单：域名、IP、ASN、端口协议、产品、ICP 备案号与证书指纹，主机与端口分列在两个单元格",
           features=["doc_properties"], planted=pl, risks=[])


def _openapi(mb, rng: random.Random) -> None:
    abbr = _nt.ABBR
    host = "mapi.%s" % DOM
    secret = ids.app_secret(rng)
    paths = [ids.biz_path(rng, abbr) for _ in range(5)]
    paths = list(dict.fromkeys(paths))
    eps = [{"path": paths[0], "method": "post", "summary": "账户查询", "tags": ["acct"],
            "request_example": {"acct_no": "9900123456789012345", "app_id": "lcb-mbank", "app_secret": secret},
            "responses": {"200": {"description": "成功", "example": {"code": 0, "balance": "1024.50"}}}}]
    for p in paths[1:]:
        eps.append({"path": p, "method": "get", "summary": "查询接口", "tags": ["biz"],
                    "parameters": [{"name": "id", "in": "query", "type": "string", "example": "1001"}],
                    "responses": {"200": {"description": "OK"}}})
    art = T.write_openapi(
        title="澜川银行手机银行网关接口", version="2.3.0", servers=["https://%s" % host],
        description="联调环境接口文档，示例口令仅用于测试。", endpoints=eps, fmt="json",
        security_schemes={"appSign": {"type": "apiKey", "in": "header", "name": "X-Sign"}})
    pl = [P("url", "https://%s" % host, "servers[0].url", fictional_grade="A", attributes={"url_kind": "api_base"}),
          P("domain", host, "servers[0].url", fictional_grade="A"),
          P("credential", secret, "POST %s 请求示例 app_secret" % paths[0], fictional_grade="A",
            attributes={"credential_kind": "app_secret"})]
    for p in paths:
        pl.append(PV("web_path", ids.web_path(host, p), "paths 键 %s（站点见 servers[0].url）" % p,
                     attributes={"kind": "api", "methods": "POST" if p == paths[0] else "GET"}))
    mb.add("scan/openapi_mbank_gateway.json", art, format="openapi",
           scenario="手机银行网关 OpenAPI JSON：业务接口路径带虚构单位缩写前缀，请求示例里留有应用密钥",
           features=["key_path_config"], planted=pl, risks=["plaintext_credential"])


def run(mb, rng: random.Random) -> None:
    """生成 scan/、exposure/ 下的样本并登记 manifest。"""
    _nmap(mb, rng)
    _masscan(mb, rng)
    _fscan(mb, rng)
    _dirsearch(mb, rng)
    _exposure_xlsx(mb, rng)
    _openapi(mb, rng)
