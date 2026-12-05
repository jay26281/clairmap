"""开发工具导出：HAR、Postman 集合、OpenAPI、Jupyter Notebook、Terraform（.tf / .tfvars / .tfstate）。"""
from __future__ import annotations

import json

from fmtkit import textfmt as T

from . import profile as PF
from .common import D, P, citizen, rng
from .profile import AG, CRED, DOMAIN, NET, S, SVC, SYSTEMS, VENDORS


def _hex(r, n):
    return "".join(r.choice("0123456789abcdef") for _ in range(n))


def _tok(r, n):
    return "".join(r.choice("ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnpqrstuvwxyz23456789") for _ in range(n))


# =====================================================================================================
def d01_har(c):
    path = "开发/电子证照接口联调.har"
    r = rng(path)
    dz = SYSTEMS["dzzz"]
    base = "https://%s/license-api/v3" % dz["domain"]
    ouyang = S("欧阳俊")
    dev_pwd = "Oy#DzzzDev26"
    ak = "LLZZ" + _hex(r, 14).upper()
    holders = [citizen(r, "330110") for _ in range(3)]
    verify_body = json.dumps({"code": "0000", "message": "核验通过", "data": [
        {"licenseNo": "LL330110-%07d" % r.randrange(1, 9999999), "type": "居民身份证明", "holderName": h["name"], "holderIdCard": h["id_card"],
         "status": "VALID", "issuer": "临澜市公安局"} for h in holders]}, ensure_ascii=False)
    token = "eyJhbGciOiJIUzI1NiJ9." + _tok(r, 36) + "." + _tok(r, 22)
    art = T.write_har(entries=[
        {"method": "POST", "url": base.replace("/license-api/v3", "") + "/sso/token",
         "request_headers": {"Content-Type": "application/json", "User-Agent": "Mozilla/5.0 (Windows NT 10.0; Win64; x64) Chrome/118.0"},
         "request_body": json.dumps({"username": ouyang.acct, "password": dev_pwd, "client": "dzzz-devtools"}, ensure_ascii=False),
         "status": 200, "response_headers": {"Content-Type": "application/json", "Set-Cookie": "DZZZSESSION=%s; Path=/; HttpOnly" % _hex(r, 24)},
         "response_body": json.dumps({"code": "0000", "token": token, "expiresIn": 7200}), "server_ip": dz["ip"]},
        {"method": "GET", "url": base + "/licenses/catalog?issuer=gaj&page=1",
         "request_headers": {"X-App-Key": ak, "Authorization": "Bearer " + token, "Accept": "application/json"},
         "status": 200, "response_headers": {"Content-Type": "application/json"},
         "response_body": json.dumps({"code": "0000", "total": 14, "items": [{"typeCode": "ID-CERT", "name": "居民身份证明"}, {"typeCode": "BIZ-LIC", "name": "营业执照"}]}, ensure_ascii=False),
         "server_ip": dz["ip"]},
        {"method": "POST", "url": base + "/licenses/verify",
         "request_headers": {"X-App-Key": ak, "Authorization": "Bearer " + token, "Content-Type": "application/json"},
         "request_body": json.dumps({"scene": "SZ-DEBUG-01", "batch": True, "licenseNos": ["LL330110-0000231", "LL330110-0000232", "LL330110-0000233"]}),
         "status": 200, "response_headers": {"Content-Type": "application/json"}, "response_body": verify_body, "server_ip": dz["ip"]},
    ], page_title="电子证照库联调", dt=D(2026, 8, 6, 15, 12))
    pl = [P("credential", dev_pwd, "entries[0].request.postData 登录请求体 password"), P("access_key", ak, "entries[1] 请求头 X-App-Key"),
          P("url", base + "/licenses/verify", "entries[2].request.url")]
    for h in holders:
        pl += [P("person", h["name"], "entries[2].response 持证人姓名"), P("id_card", h["id_card"], "entries[2].response 持证人证件号")]
    c.add(path, art, pl)


# =====================================================================================================
def d02_postman(c):
    path = "开发/政务数据共享平台接口.postman_collection.json"
    r = rng(path)
    gw = SYSTEMS["share"]["gw_domain"]
    ag = AG["rsj"]
    adm_pwd = "Gwadm#Sjgx2026v"
    art = T.write_postman_collection(
        name="政务数据共享交换平台联调集合", description="数据共享科发给委办局开发人员的联调用集合，变量里是测试环境凭证，联调完成后回收。",
        auth={"type": "noauth"},
        variables={"base_url": "https://%s/gateway/v2" % gw, "app_key": ag.app_key, "app_secret": ag.app_secret,
                   "gw_admin_user": "sjgx_gwadmin", "gw_admin_password": adm_pwd},
        requests=[
            {"name": "目录查询", "method": "POST", "url": "{{base_url}}/query",
             "headers": {"Content-Type": "application/json", "X-App-Key": "{{app_key}}", "X-Timestamp": "{{$timestamp}}"},
             "body": {"catalogCode": "RSJ-SB-0012", "pageNo": 1, "pageSize": 20}},
            {"name": "订阅状态", "method": "GET", "url": "{{base_url}}/subscribe/status?appKey={{app_key}}", "headers": {"X-App-Key": "{{app_key}}"}},
            {"name": "网关管理", "items": [
                {"name": "限流参数查看", "method": "GET", "url": "https://%s:8443/admin/rate-limit" % SYSTEMS["share"]["gw_ip"],
                 "auth": {"type": "basic", "username": "{{gw_admin_user}}", "password": "{{gw_admin_password}}"}},
                {"name": "吊销应用密钥", "method": "POST", "url": "https://%s:8443/admin/app/revoke" % SYSTEMS["share"]["gw_ip"],
                 "headers": {"Content-Type": "application/json"}, "body": {"appKey": "{{app_key}}", "reason": "联调结束回收"}}]},
        ], rng=r)
    pl = [P("access_key", ag.app_key, "集合变量 app_key"), P("access_key", ag.app_secret, "集合变量 app_secret"),
          P("credential", adm_pwd, "集合变量 gw_admin_password"), P("account", "sjgx_gwadmin", "集合变量 gw_admin_user"),
          P("url", "https://%s/gateway/v2" % gw, "集合变量 base_url"), P("url", "https://%s:8443/admin/rate-limit" % SYSTEMS["share"]["gw_ip"], "请求 限流参数查看")]
    c.add(path, art, pl)


# =====================================================================================================
def d03_openapi(c):
    path = "开发/电子证照开放接口_openapi.yaml"
    r = rng(path)
    dz = SYSTEMS["dzzz"]
    holders = [citizen(r, "330110") for _ in range(3)]
    ak, sk = "LLZZ" + _hex(r, 14).upper(), _tok(r, 36)
    base = "https://%s/license-api/v3" % dz["domain"]
    oa = dict(
        title="电子证照库开放接口", version="3.1.0", servers=[base],
        description="临澜市电子证照库对政务应用开放的证照查询、核验与亮证接口。示例中的密钥为联调环境测试值。",
        security_schemes={"appKey": {"type": "apiKey", "in": "header", "name": "X-App-Key"},
                          "bearerAuth": {"type": "http", "scheme": "bearer", "bearerFormat": "JWT"}},
        global_security=["appKey"],
        endpoints=[
            {"path": "/auth/token", "method": "post", "summary": "换取访问令牌", "tags": ["认证"], "security": [],
             "request_example": {"appKey": ak, "appSecret": sk, "scene": "SZ-DEBUG-01"},
             "responses": {"200": {"description": "成功", "example": {"code": "0000", "token": "eyJhbGciOiJIUzI1NiJ9.ZXhhbXBsZQ.sig", "expiresIn": 7200}}}},
            {"path": "/licenses/{licenseNo}", "method": "get", "summary": "按证照编号查询证照摘要", "tags": ["证照"],
             "parameters": [{"name": "licenseNo", "in": "path", "type": "string", "example": "LL330110-0001024"},
                            {"name": "X-App-Key", "in": "header", "example": ak}],
             "responses": {"200": {"description": "证照摘要", "example": {
                 "licenseNo": "LL330110-0001024", "type": "居民身份证明", "holderName": holders[0]["name"], "holderIdCard": holders[0]["id_card"],
                 "status": "VALID", "validTo": "2031-06-30"}},
                 "404": {"description": "证照不存在", "example": {"code": "L4040", "message": "证照不存在"}}}},
            {"path": "/licenses/verify", "method": "post", "summary": "批量核验", "tags": ["证照"],
             "request_example": {"scene": "SZ-DEBUG-01", "items": [
                 {"holderName": holders[1]["name"], "holderIdCard": holders[1]["id_card"], "typeCode": "ID-CERT"},
                 {"holderName": holders[2]["name"], "holderIdCard": holders[2]["id_card"], "typeCode": "ID-CERT"}]},
             "responses": {"200": {"description": "核验结果", "example": {"code": "0000", "passed": 2, "failed": 0}}}},
        ])
    art = T.write_openapi(fmt="yaml", **oa)
    pl = [P("access_key", ak, "/auth/token requestBody example.appKey"), P("access_key", sk, "/auth/token requestBody example.appSecret"),
          P("url", base, "servers[0].url")]
    for h in holders:
        pl += [P("person", h["name"], "示例中的持证人姓名"), P("id_card", h["id_card"], "示例中的持证人证件号")]
    c.add(path, art, pl)


# =====================================================================================================
def d04_ipynb(c):
    path = "开发/12345工单数据分析.ipynb"
    r = rng(path)
    rx = SYSTEMS["rx"]
    ro_pwd = "HotRo#Ana2026"
    conn = "mssql+pymssql://rx_readonly:%s@%s:%d/%s" % (ro_pwd, rx["db_host"], rx["db_port"], rx["db_name"])
    cits = [citizen(r, "330110") for _ in range(3)]
    sample = "\n".join("%s  %s  %s" % (ct["name"], ct["phone"], t) for ct, t in zip(cits, ("噪音扰民投诉", "占道经营投诉", "养老金咨询")))
    art = T.write_ipynb(cells=[
        {"type": "markdown", "source": "# 12345 热线工单热点分析（2026 年三季度）\n热线中心与数据资源处联合分析，目的是找出投诉集中的街道和时段，供年底考核使用。\n数据来自热线库只读账号，只取脱敏后的字段。"},
        {"type": "code", "execution_count": 1,
         "source": "import pandas as pd\nfrom sqlalchemy import create_engine\n\n# 只读账号，运维说不要提交到仓库，先放这里跑通\nengine = create_engine(\"%s\")" % conn,
         "outputs": []},
        {"type": "code", "execution_count": 2,
         "source": "sql = \"\"\"\nSELECT ticket_no, caller_name, caller_phone, category, street, created_at\nFROM dbo.hl_ticket\nWHERE created_at >= '2026-07-01' AND created_at < '2026-10-01'\n\"\"\"\ndf = pd.read_sql(sql, engine)\nprint(len(df))",
         "outputs": [{"type": "stream", "name": "stdout", "text": "128406\n"}]},
        {"type": "code", "execution_count": 3, "source": "df.sample(3)[['caller_name','caller_phone','category']].to_string(index=False)",
         "outputs": [{"type": "execute_result", "data": {"text/plain": sample}}]},
        {"type": "code", "execution_count": 4,
         "source": "top = df.groupby('category').size().sort_values(ascending=False).head(5)\ntop",
         "outputs": [{"type": "execute_result", "data": {"text/plain": "category\n噪音扰民投诉    18432\n占道经营投诉    15207\n物业服务纠纷    11893\n路灯报修        9740\n养老金咨询      8115\ndtype: int64"}}]},
        {"type": "markdown", "source": "初步结论：噪音类投诉集中在 21:00 至 23:30，澜湖区与望江区占比超过一半；下一步结合网格员派单时效做回归。"},
    ])
    pl = [P("credential", ro_pwd, "cell 2 源码 create_engine 连接串"), P("connection_string", "mssql+pymssql://rx_readonly:%s@%s:%d/%s" % (ro_pwd, rx["db_host"], rx["db_port"], rx["db_name"]), "cell 2 源码")]
    for ct in cits:
        pl += [P("person", ct["name"], "cell 4 输出样例"), P("phone", ct["phone"], "cell 4 输出样例")]
    c.add(path, art, pl)


# =====================================================================================================
def d05_main_tf(c):
    path = "开发/政务云/main.tf"
    r = rng(path)
    H, E = T.HclBlock, T.HclExpr
    ak, sk = "QYAK" + _hex(r, 16).upper(), _tok(r, 40)
    blocks = [
        H("terraform", body={"required_version": ">= 1.5.0", "required_providers": {"qiyun": {"source": "qiyun-data/qiyun", "version": "~> 2.3"}}}),
        H("provider", "qiyun", body={"endpoint": "https://cmp.%s/openapi" % DOMAIN, "region": "linlan-1", "access_key": ak, "secret_key": sk}),
        H("variable", "root_password", body={"type": E("string"), "sensitive": True}),
        H("variable", "db_password", body={"type": E("string"), "sensitive": True, "default": "Tf#Def2026dbp"}),
        H("variable", "allowed_cidrs", body={"type": E("list(string)")}),
        H("resource", "qiyun_vpc", "sjgx", body={"name": "sjgx-phase2", "cidr_block": "10.61.12.0/24", "description": "共享平台二期测试网络"}),
        H("resource", "qiyun_security_group", "sjgx", body={
            "vpc_id": E("qiyun_vpc.sjgx.id"), "name": "sjgx-sg",
            "ingress_cidrs": E("var.allowed_cidrs"), "ingress_ports": [22, 8443]}),
        H("resource", "qiyun_instance", "app", body={
            "count": 2, "name": E('"sjgx-test0${count.index + 1}"'), "image": "tpl-centos7-base", "cpu": 4, "memory_gb": 16,
            "disk_gb": 200, "vpc_id": E("qiyun_vpc.sjgx.id"), "root_password": E("var.root_password"),
            "tags": {"owner": "数据资源处", "contact": "宋婧"}}),
        H("output", "app_private_ips", body={"value": E("qiyun_instance.app[*].private_ip")}),
    ]
    art = T.write_terraform(blocks=blocks, comments=["政务云二期：共享平台测试环境的基础资源", "2026-09 邵凌峰编写，先用静态密钥，后续改走密钥管理服务"])
    pl = [P("access_key", ak, "provider qiyun access_key"), P("access_key", sk, "provider qiyun secret_key"),
          P("cidr", "10.61.12.0/24", "resource qiyun_vpc.sjgx cidr_block"), P("credential", "Tf#Def2026dbp", "variable db_password default"),
          P("url", "https://cmp.%s/openapi" % DOMAIN, "provider qiyun endpoint")]
    c.add(path, art, pl)


def d06_tfvars(c):
    path = "开发/政务云/terraform.tfvars"
    art = T.write_tfvars({"root_password": CRED["cloud_root"], "db_password": "Tfv#Sjgx2026db", "allowed_cidrs": ["10.61.5.0/24", "10.61.40.0/22"],
                          "instance_count": 2, "environment": "test"},
                         comments=["共享平台二期测试环境变量（邵凌峰），生产环境另有一份"])
    pl = [P("credential", CRED["cloud_root"], "root_password"), P("credential", "Tfv#Sjgx2026db", "db_password"),
          P("cidr", "10.61.40.0/22", "allowed_cidrs")]
    c.add(path, art, pl)


def d07_tfstate(c):
    path = "开发/政务云/terraform.tfstate"
    r = rng(path)
    ak = "QYAK" + _hex(r, 16).upper()
    art = T.write_tfstate(resources=[
        {"type": "qiyun_db_account", "name": "sjgx_app", "provider": 'provider["registry.terraform.io/qiyun-data/qiyun"]',
         "attributes": {"id": "rds-sjgx02:sjgx_test", "account_name": "sjgx_test", "account_password": "Tfs#SjgxTest26",
                        "db_instance_id": "rds-sjgx02", "host": "10.61.12.41"},
         "sensitive": ["account_password"], "dependencies": ["qiyun_db_instance.sjgx"]},
        {"type": "qiyun_api_key", "name": "ci", "provider": 'provider["registry.terraform.io/qiyun-data/qiyun"]',
         "attributes": {"id": ak, "owner": "ci-deployer", "secret": _tok(r, 40), "status": "Active"}, "sensitive": ["secret"]}],
        outputs={"app_private_ips": ["10.61.12.31", "10.61.12.32"], "db_endpoint": "rds-sjgx02.cloud.%s" % DOMAIN},
        serial=11, rng=r)
    pl = [P("credential", "Tfs#SjgxTest26", "qiyun_db_account.sjgx_app account_password"), P("account", "sjgx_test", "qiyun_db_account.sjgx_app account_name"),
          P("ip", "10.61.12.41", "qiyun_db_account.sjgx_app host"), P("access_key", ak, "qiyun_api_key.ci id")]
    c.add(path, art, pl)


def run(c):
    for fn in (d01_har, d02_postman, d03_openapi, d04_ipynb, d05_main_tf, d06_tfvars, d07_tfstate):
        fn(c)
