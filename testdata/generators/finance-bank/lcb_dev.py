"""开发与运维工具导出、杂项：Postman / OpenAPI / HAR / Jupyter / Terraform 三件套，U 盾工具二进制备份、柜面本地 SQLite 缓存、自动登录 .reg，Visio 与 draw.io 拓扑。"""
from __future__ import annotations

import base64
import hashlib
import json

from fmtkit import crypto, ids, opsfmt as O, other, textfmt as T

import lcb_profile as PF
from lcb_core import R, Res, P, gen, people
from lcb_util import D, TM, mob, reset_tellers, who

CRED, ENC, S = PF.CRED, PF.ENC, PF.SYSTEMS
DOM, FULL = PF.DOM, PF.FULL
HclBlock, HclExpr = O.HclBlock, O.HclExpr


def _jwt(sub: str, role: str, seed: str) -> str:
    b64 = lambda b: base64.urlsafe_b64encode(b).rstrip(b"=").decode()
    head = b64(json.dumps({"alg": "HS256", "typ": "JWT"}, separators=(",", ":")).encode())
    body = b64(json.dumps({"sub": sub, "role": role, "iss": "mbank-api." + DOM, "iat": 1760500000, "exp": 1760503600}, separators=(",", ":")).encode())
    sig = b64(hashlib.sha256((head + "." + body + seed).encode()).digest())
    return "%s.%s.%s" % (head, body, sig)


# ======================================================================= Postman：手机银行 BFF 接口调试
@gen("开发/手机银行接口调试.postman_collection.json")
def _postman(path):
    tok = _jwt("uat_user01", "customer", "postman")
    adm = "mbk_admin_" + hashlib.sha256(b"postman-admin").hexdigest()[:24]
    art = O.write_postman_collection(
        name="手机银行 BFF 接口调试（UAT）", description="郑浩调试手机银行 5.0 BFF 接口用，环境为 UAT；登录后把 access_token 回填到集合变量。",
        auth={"type": "bearer", "token": "{{access_token}}"},
        variables={"base_url": "https://mbank-api.%s" % DOM, "test_user": "uat_user01", "test_password": "Uat#Mbank2026", "access_token": tok, "admin_key": adm},
        requests=[{"name": "认证", "items": [
            {"name": "密码登录", "method": "POST", "url": "{{base_url}}/v5/auth/login", "headers": {"Content-Type": "application/json", "X-Channel": "MB05-AND"},
             "body": {"loginName": "{{test_user}}", "password": "{{test_password}}", "deviceId": "uat-android-0017"}},
            {"name": "短信验证码校验", "method": "POST", "url": "{{base_url}}/v5/auth/verifySms", "body": {"mobile": "13800010017", "code": "000000"}}]},
                  {"name": "账户", "items": [
                      {"name": "余额查询", "method": "GET", "url": "{{base_url}}/v5/account/queryBalance?acctNo=6217990000000017"},
                      {"name": "近 30 天明细", "method": "GET", "url": "{{base_url}}/v5/account/txnList?acctNo=6217990000000017&days=30"}]},
                  {"name": "转账", "items": [
                      {"name": "转账试算", "method": "POST", "url": "{{base_url}}/v5/transfer/precheck", "body": {"from": "6217990000000017", "to": "6217990000000025", "amount": "120.00"}},
                      {"name": "管理端：限额调整", "method": "POST", "url": "{{base_url}}/admin/v1/limit/adjust", "headers": {"X-Admin-Key": "{{admin_key}}"},
                       "body": {"userNo": "U00017", "dailyLimit": 50000}}]}])
    pl = [P("credential", "Uat#Mbank2026", "variable test_password"), P("credential", tok, "variable access_token"), P("credential", adm, "variable admin_key"),
          P("account", "uat_user01", "variable test_user"), P("host", "mbank-api." + DOM, "variable base_url"), P("business_system", "手机银行", "集合名")]
    return Res(art, pl)


# ======================================================================= OpenAPI：企业网银开放平台
@gen("开发/企业网银开放接口.openapi.yaml")
def _openapi(path):
    rng = R(path)
    secret = "".join(rng.choice("ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnpqrstuvwxyz23456789") for _ in range(40))
    art = O.write_openapi(
        title="澜川银行企业网银开放平台接口", version="2.3.0", servers=[{"url": "https://open.%s/v2" % DOM, "description": "生产环境"}, {"url": "https://open-sit.%s/v2" % DOM, "description": "联调环境"}],
        description="面向对公客户 ERP 的银企直连接口：认证、余额与明细查询、批量付款、电子回单。由公司银行部企业网银产品经理丁伟维护，客户接入前须完成对公客户端证书登记。",
        security_schemes={"bearerAuth": {"type": "http", "scheme": "bearer"}}, global_security=["bearerAuth"],
        endpoints=[
            {"path": "/auth/token", "method": "post", "summary": "换取访问令牌", "tags": ["认证"], "operation_id": "issueToken",
             "request_example": {"appId": "LCB-ENT-20260317", "appSecret": secret, "grantType": "client_credentials"},
             "responses": {"200": {"description": "令牌签发成功", "example": {"accessToken": "eyJhbGciOiJIUzI1NiJ9.entdemo", "expiresIn": 3600}}}, "security": []},
            {"path": "/accounts/{acctNo}/balance", "method": "get", "summary": "对公账户余额查询", "tags": ["账户"], "operation_id": "queryBalance",
             "parameters": [{"name": "acctNo", "in": "path", "required": True, "type": "string", "example": "8100000000000012"}],
             "responses": {"200": {"description": "返回账户可用余额", "example": {"acctNo": "8100000000000012", "balance": "1823400.50", "currency": "CNY"}}}},
            {"path": "/payments/batch", "method": "post", "summary": "批量付款申请", "tags": ["付款"], "operation_id": "submitBatch",
             "request_example": {"batchNo": "PB20261020001", "callbackUrl": "https://erp-notify.partner-trade.example/lcb/payment", "items": [{"payeeAcct": "8100000000000020", "amount": "5800.00"}]},
             "responses": {"202": {"description": "已受理，处理结果通过回调通知", "example": {"batchNo": "PB20261020001", "status": "ACCEPTED"}}}},
            {"path": "/receipts/{receiptId}", "method": "get", "summary": "电子回单下载", "tags": ["回单"], "operation_id": "getReceipt",
             "parameters": [{"name": "receiptId", "in": "path", "required": True, "type": "string", "example": "RC202610200145"}],
             "responses": {"200": {"description": "回单文件下载地址", "example": {"url": "https://open.%s/v2/files/RC202610200145.pdf" % DOM}}}}],
        fmt="yaml")
    pl = [P("credential", secret, "POST /auth/token 请求示例 appSecret"), P("url", "https://open.%s/v2" % DOM, "servers[0].url"), P("url", "https://erp-notify.partner-trade.example/lcb/payment", "批量付款 callbackUrl 示例"),
          P("host", "open-sit." + DOM, "servers[1].url"), P("business_system", "企业网银", "info.title"), P("person", "丁伟", "info.description")]
    return Res(art, pl)


# ======================================================================= HAR：网银登录抓包
@gen("开发/网银登录抓包_20261012.har")
def _har(path):
    cs = PF.customers("har_login", 3)
    payees = PF.customers("har_payees", 11)
    cu = cs[0]
    sess = "EBSESSION=" + hashlib.sha256(b"har-session").hexdigest()[:32]
    pw = "Wang@" + cu["birth"].strftime("%Y%m%d")
    art = O.write_har(page_title="个人网银登录", entries=[
        {"method": "GET", "url": "https://ebank.%s/login" % DOM, "status": 200, "status_text": "OK", "response_mime": "text/html", "response_body": "<html><title>个人网银登录</title></html>", "server_ip": "203.0.113.21"},
        {"method": "POST", "url": "https://ebank.%s/api/v3/login" % DOM, "request_headers": {"Content-Type": "application/json"},
         "request_body": json.dumps({"loginName": cu["mobile"], "password": pw, "captcha": "7G4K"}, ensure_ascii=False), "request_mime": "application/json",
         "status": 200, "status_text": "OK", "response_mime": "application/json",
         "response_body": json.dumps({"code": 0, "token": "t_" + hashlib.sha256(b"har-token").hexdigest()[:32], "sessionId": sess.split("=")[1]}), "cookies": [{"name": "EBSESSION", "value": sess.split("=")[1]}], "server_ip": "203.0.113.21"},
        {"method": "GET", "url": "https://ebank.%s/api/v3/customer/profile" % DOM, "request_headers": {"Cookie": sess}, "status": 200, "status_text": "OK", "response_mime": "application/json",
         "response_body": json.dumps({"customerNo": cu["no"], "name": cu["name"], "idNo": cu["id_card"], "mobile": cu["mobile"], "cards": [cu["card"]], "branch": cu["branch"]}, ensure_ascii=False), "server_ip": "203.0.113.21"},
        {"method": "GET", "url": "https://ebank.%s/api/v3/transfer/payees" % DOM, "request_headers": {"Cookie": sess}, "status": 200, "status_text": "OK", "response_mime": "application/json",
         "response_body": json.dumps({"code": 0, "payees": [{"name": p["name"], "cardNo": p["card"], "bank": "本行"} for p in payees]}, ensure_ascii=False), "server_ip": "203.0.113.21"}],
        dt=D(2026, 10, 12, 15, 21))
    pl = [P("credential", pw, "第 2 个请求 postData.password"), P("credential", sess.split("=")[1], "Cookie EBSESSION"), P("phone", cu["mobile"], "第 2 个请求 loginName"),
          P("id_card", cu["id_card"], "第 3 个响应"),
          P("bank_card", cu["card"], "第 3 个响应"), P("person", cu["name"], "第 3 个响应"), P("host", "ebank." + DOM, "请求 URL")]
    for p in payees[:4]:
        pl += [P("person", p["name"], "第 4 个响应 收款人列表"), P("bank_card", p["card"], "第 4 个响应 收款人列表")]
    return Res(art, pl)


# ======================================================================= Jupyter：反洗钱可疑交易模型
@gen("开发/反洗钱可疑交易模型分析.ipynb")
def _ipynb(path):
    aml = S["AML"]
    seen, cs = set(), []
    for c in PF.customers("nb_aml", 24):
        if c["name"] in seen:
            continue
        seen.add(c["name"])
        cs.append(c)
        if len(cs) >= 12:
            break
    dsn = "postgresql+psycopg2://%s:%s@%s:5432/%s" % (aml["db_user"], aml["db_pw"], aml["db_hosts"][0], aml["db_name"])
    table = "   cust_name        card_no                 mobile       in_cnt  out_cnt  score\n" + "\n".join(
        "%2d  %-8s  %s  %s  %6d  %7d  %.2f" % (i, c["name"], c["card"], c["mobile"], 27 - (i * 2) % 21, 2 + i % 9, round(0.93 - i * 0.011, 2)) for i, c in enumerate(cs))
    art = O.write_ipynb(cells=[
        {"type": "markdown", "source": "# 分散转入集中转出：客户行为聚类（潘欣怡，2026-10-21）\n目的：为 R-FUND-03 规则阈值复核提供依据，数据来自反洗钱库最近 90 天的账户流水汇总。"},
        {"type": "code", "execution_count": 1, "source": "import pandas as pd\nfrom sqlalchemy import create_engine\n\nengine = create_engine(\"%s\")\nsql = \"\"\"\nselect cust_name, card_no, mobile, in_cnt, out_cnt, score\nfrom aml.v_fund_pattern_90d where score > 0.8 order by score desc\n\"\"\"\ndf = pd.read_sql(sql, engine)\nprint(len(df), \"条命中\")" % dsn,
         "outputs": [{"type": "stream", "name": "stdout", "text": "412 条命中\n"}]},
        {"type": "code", "execution_count": 2, "source": "df.head(12)", "outputs": [{"type": "execute_result", "data": {"text/plain": table}}]},
        {"type": "markdown", "source": "前 12 名客户的转入对手数均超过 15，与现行阈值（10 天内 ≥ 15 个对手、转出占比 ≥ 80%）基本吻合。下一步按开户时长分层，看新开户客户是否需要更低的阈值。"},
        {"type": "code", "execution_count": 3, "source": "df['ratio'] = df.out_cnt / df.in_cnt.clip(lower=1)\ndf.groupby(pd.cut(df.score, [0.8, 0.9, 1.0])).ratio.describe()",
         "outputs": [{"type": "execute_result", "data": {"text/plain": "              count      mean       std\nscore                                    \n(0.8, 0.9]      301  0.071200  0.0410\n(0.9, 1.0]      111  0.048300  0.0292"}}]}])
    pl = [P("connection_string", dsn, "第 1 个代码单元"), P("credential", aml["db_pw"], "第 1 个代码单元 连接串"), P("account", aml["db_user"], "第 1 个代码单元 连接串"), P("ip", aml["db_hosts"][0], "第 1 个代码单元"),
          P("person", "潘欣怡", "标题单元")]
    for i in (0, 1, 5, 9):
        pl += [P("person", cs[i]["name"], "输出 [2] 第 %d 行" % (i + 1)), P("bank_card", cs[i]["card"], "输出 [2] 第 %d 行" % (i + 1)),
               P("phone", cs[i]["mobile"], "输出 [2] 第 %d 行" % (i + 1))]
    return Res(art, pl)


# ======================================================================= Terraform：私有云（OpenStack）
@gen("开发/terraform/main.tf")
def _tf_main(path):
    admin_pw = "Os#Admin2026q3"
    art = O.write_terraform(comments=["罗晨维护：行内私有云（OpenStack）资源编排，生产与预生产共用本文件", "provider 的管理员账号临时写在这里，待接入 Vault 后移除（2026-09 记）"], blocks=[
        HclBlock("terraform", body={"required_providers": HclBlock("required_providers", body={"openstack": {"source": "terraform-provider-openstack/openstack", "version": "~> 1.54"}})}),
        HclBlock("provider", "openstack", body={"auth_url": "https://os-api.%s:5000/v3" % DOM, "user_name": "admin", "password": admin_pw, "tenant_name": "lcb-prod", "domain_name": "Default", "region": "RegionOne"}),
        HclBlock("variable", "db_password", body={"type": HclExpr("string"), "sensitive": True}),
        HclBlock("resource", "openstack_compute_instance_v2", "ebank_app", body={"name": "ebank-app-03", "flavor_name": "m1.large", "image_name": "lcb-centos7-base-202609", "key_pair": "ops-key",
                                                                               "security_groups": ["ebank-app"], "network": HclBlock("network", body={"name": "dmz-ebank"}),
                                                                               "metadata": {"owner": "luochen", "env": "prod"}}),
        HclBlock("resource", "openstack_blockstorage_volume_v3", "ebank_data", body={"name": "ebank-app-03-data", "size": 200, "volume_type": "ssd"}),
        HclBlock("resource", "openstack_db_instance_v1", "ebank_mysql", body={"name": "ebank-mysql-02", "flavor_id": "db.m1.xlarge", "size": 500, "datastore": HclBlock("datastore", body={"type": "mysql", "version": "8.0"}),
                                                                           "user": HclBlock("user", body={"name": "ebank_app", "password": HclExpr("var.db_password"), "databases": ["ebankdb"]})})])
    pl = [P("credential", admin_pw, "provider openstack password"), P("account", "admin", "provider openstack user_name"), P("url", "https://os-api.%s:5000/v3" % DOM, "provider openstack auth_url"),
          P("host", "os-api." + DOM, "auth_url"), P("account", "ebank_app", "resource openstack_db_instance_v1 user"), P("person", "罗晨", "头部注释")]
    return Res(art, pl)


@gen("开发/terraform/prod.tfvars")
def _tfvars(path):
    art = O.write_tfvars({"db_password": CRED["ebank_app"], "redis_auth": "Redis#Ebank2026", "dns_zone": DOM, "app_instance_count": 4, "allowed_cidrs": ["10.12.1.0/24", "10.12.100.0/24"],
                          "monitor_endpoint": "http://%s:9090" % PF.INFRA["monitor"]}, comments=["生产环境变量（prod）", "db_password 与 ebankdb 的 ebank_app 账号一致（application-prod.yml 同值）"])
    pl = [P("credential", CRED["ebank_app"], "db_password", "与 application-prod.yml 一致"), P("credential", "Redis#Ebank2026", "redis_auth"), P("cidr", "10.12.1.0/24", "allowed_cidrs"), P("ip", PF.INFRA["monitor"], "monitor_endpoint"),
          P("domain", DOM, "dns_zone")]
    return Res(art, pl)


@gen("开发/terraform/terraform.tfstate")
def _tfstate(path):
    rng = R(path)
    ec2_ak = "".join(rng.choice("0123456789abcdef") for _ in range(32))
    ec2_sk = "".join(rng.choice("0123456789abcdef") for _ in range(32))
    art = O.write_tfstate(resources=[
        {"type": "openstack_compute_instance_v2", "name": "ebank_app", "provider": "openstack", "attributes": {"id": "7c1e0b4a-3d62-4f0e-9a41-0d1f5c8e2a11", "name": "ebank-app-03", "access_ip_v4": "10.12.50.23",
                                                                                                             "admin_pass": "Inst#Root2026q3", "flavor_name": "m1.large", "key_pair": "ops-key"}, "sensitive": ["admin_pass"]},
        {"type": "openstack_identity_ec2_credential_v3", "name": "backup", "provider": "openstack", "attributes": {"user_id": "5d0c9e12a7b34f6e8c1b2a3d4e5f6a7b", "access": ec2_ak, "secret": ec2_sk, "project_id": "lcb-prod"}, "sensitive": ["secret"]},
        {"type": "openstack_db_instance_v1", "name": "ebank_mysql", "provider": "openstack", "attributes": {"id": "b21f03d7-8a55-4d6e-b3c2-5a0e9d41c7f2", "name": "ebank-mysql-02", "user": [{"name": "ebank_app", "password": CRED["ebank_app"]}]}}],
        outputs={"ebank_app_ip": "10.12.50.23", "db_endpoint": {"value": "10.12.21.32:3306", "sensitive": False}}, rng=rng)
    pl = [P("credential", "Inst#Root2026q3", "resources[0] attributes.admin_pass"), P("credential", CRED["ebank_app"], "resources[2] attributes.user.password", "与 application-prod.yml / prod.tfvars 一致"),
          P("access_key", ec2_ak, "resources[1] attributes.access"), P("access_key", ec2_sk, "resources[1] attributes.secret"),
          P("ip", "10.12.50.23", "resources[0] attributes.access_ip_v4"), P("ip", "10.12.21.32", "outputs.db_endpoint"), P("account", "ebank_app", "resources[2] attributes.user")]
    return Res(art, pl)


# ======================================================================= 杂项：U 盾工具备份、柜面 SQLite、自动登录 .reg
@gen("其他/U盾管理工具配置备份.dat")
def _ukey_dat(path):
    rng = R(path)
    art = T.binary_blob(["UKeyMgr.Server=https://ukey-mgr.%s:8443/api" % DOM, "UKeyMgr.AdminUser=ukey_admin", "UKeyMgr.AdminPwd=" + CRED["ukey_adm"], "UKeyMgr.DbHost=10.12.21.41",
                         "UKeyMgr.InitPin=" + CRED["ukey_pin"], "Branch=0101;Operator=丁伟"], rng=rng, size=6144)
    pl = [P("credential", CRED["ukey_adm"], "字符串 UKeyMgr.AdminPwd", "与 U 盾台账深度隐藏表一致"), P("account", "ukey_admin", "字符串 UKeyMgr.AdminUser"),
          P("url", "https://ukey-mgr.%s:8443/api" % DOM, "字符串 UKeyMgr.Server"),
          P("ip", "10.12.21.41", "字符串 UKeyMgr.DbHost"), P("credential", CRED["ukey_pin"], "字符串 UKeyMgr.InitPin", "U 盾出厂初始 PIN，与台账一致")]
    return Res(art, pl)


@gen("其他/teller_local_cache.sqlite")
def _teller_sqlite(path):
    rng = R(path)
    cached = reset_tellers()[:10]               # 营业部柜面终端缓存：近期登录过的 10 名柜员（营业部 6 + 城东 4），与画像名单一致
    trows, plant = [], []
    for i, t in enumerate(cached):
        pw = CRED["teller_default"] if i in (1, 4) else "Tlr@%04d" % rng.randrange(1000, 9999)
        h = hashlib.sha256((pw + "lcbsalt").encode()).hexdigest()
        trows.append((t["no"], t["name"], t["mobile"], h, "2026-10-%02d 08:%02d:00" % (10 + i, 10 + i * 3)))
        if i in (1, 4):
            plant.append(h)
    macs = [PF.mac("tlrdev-%d" % i, "dash") for i in range(5)]
    perip = [("身份证读卡器", macs[0], "10.12.100.101"), ("密码键盘", macs[1], "10.12.100.101"), ("凭条打印机", macs[2], "10.12.100.102"), ("高拍仪", macs[3], "10.12.100.103"), ("柜员终端网卡", macs[4], "10.12.100.101")]
    art = other.make_sqlite({
        "teller_user": {"columns": [("teller_no", "TEXT PRIMARY KEY"), ("teller_name", "TEXT"), ("mobile", "TEXT"), ("pwd_hash", "TEXT"), ("last_login", "TEXT")], "rows": trows},
        "peripheral": {"columns": [("device", "TEXT"), ("mac", "TEXT"), ("host_ip", "TEXT")], "rows": perip},
        "sys_config": {"columns": [("key", "TEXT PRIMARY KEY"), ("value", "TEXT")], "rows": [("server_url", "http://teller.%s/api" % DOM), ("branch_no", "0101"), ("offline_mode", "1"), ("cache_ttl_hours", "12")]}},
        dt=D(2026, 10, 18, 9, 0))
    pl = [P("person", cached[1]["name"], "teller_user 第 2 行"), P("phone", cached[1]["mobile"], "teller_user 第 2 行"), P("password_hash", plant[0], "teller_user 第 2 行 pwd_hash"),
          P("person", cached[4]["name"], "teller_user 第 5 行"), P("phone", cached[4]["mobile"], "teller_user 第 5 行"), P("password_hash", plant[1], "teller_user 第 5 行 pwd_hash"),
          P("account", cached[1]["no"], "teller_user 第 2 行 teller_no"), P("account", cached[4]["no"], "teller_user 第 5 行 teller_no"),
          P("mac", macs[0], "peripheral 第 1 行"), P("mac", macs[4], "peripheral 第 5 行"), P("ip", "10.12.100.101", "peripheral")]
    return Res(art, pl)


@gen("其他/柜面终端自动登录配置.reg")
def _reg(path):
    art = O.write_reg(keys=[
        {"path": "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Winlogon",
         "values": {"AutoAdminLogon": "1", "DefaultUserName": "tlrauto", "DefaultPassword": "Tlr@Auto2026", "DefaultDomainName": "LANCHUAN", "ForceAutoLogon": "1"}},
        {"path": "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Run", "values": {"LcbTellerClient": "cmd /c start TellerClient.exe /auto"}},
        {"path": "HKEY_LOCAL_MACHINE\\SOFTWARE\\Lanchuan\\Teller", "values": {"ServerUrl": "http://teller.%s/api" % DOM, "BranchNo": "0104", "PeripheralPort": 6071}}])
    pl = [P("credential", "Tlr@Auto2026", "Winlogon DefaultPassword", "与初始化工具宏中的自动登录口令一致"), P("account", "tlrauto", "Winlogon DefaultUserName"),
          P("url", "http://teller.%s/api" % DOM, "Lanchuan\\Teller ServerUrl")]
    return Res(art, pl)


# ======================================================================= Visio / draw.io 拓扑
@gen("信息科技部/运维/机房网络拓扑图_2026.vsdx")
def _vsdx(path):
    d = PF.DEVICES
    nodes = [{"id": "zone", "label": "总行 A 栋 3F 主机房", "shape": "zone", "x": 20, "y": 20, "w": 820, "h": 330},
             {"id": "isp", "label": "电信 / 联通出口\n203.0.113.1  198.51.100.1", "shape": "ellipse", "x": 60, "y": 400},
             {"id": "rtr", "label": "LCB-INET-RTR01\n10.12.0.32", "x": 60, "y": 240, "props": {"IP": "10.12.0.32", "型号": d["LCB-INET-RTR01"]["model"]}},
             {"id": "fw", "label": "LCB-FW-DMZ01\n10.12.0.21", "x": 60, "y": 90, "fill": "#F8CECC", "props": {"IP": "10.12.0.21", "SNMP": CRED["snmp_ro"], "型号": d["LCB-FW-DMZ01"]["model"]}},
             {"id": "c1", "label": "LCB-CORE-SW01\n10.12.0.1", "x": 330, "y": 90, "props": {"IP": "10.12.0.1", "SNMP": CRED["snmp_ro"], "型号": d["LCB-CORE-SW01"]["model"]}},
             {"id": "c2", "label": "LCB-CORE-SW02\n10.12.0.2", "x": 330, "y": 240, "props": {"IP": "10.12.0.2", "型号": d["LCB-CORE-SW02"]["model"]}},
             {"id": "agg", "label": "LCB-DC-AGG01\n10.12.0.11", "x": 600, "y": 90, "props": {"IP": "10.12.0.11"}},
             {"id": "pay", "label": "LCB-FW-PAY01\n10.12.0.22", "x": 600, "y": 240, "fill": "#F8CECC", "props": {"IP": "10.12.0.22"}}]
    edges = [{"source": "isp", "target": "rtr", "label": "200M 双线"}, {"source": "rtr", "target": "fw"}, {"source": "fw", "target": "c1", "label": "10G"},
             {"source": "c1", "target": "c2", "label": "peer-link 2x40G"}, {"source": "c1", "target": "agg", "label": "10G"}, {"source": "c2", "target": "pay", "label": "10G", "dashed": True}]
    art = other.make_vsdx(nodes, edges, name="主机房", title="机房网络拓扑图 2026", author="唐悦", last_modified_by="宋子轩", company=FULL, subject="网络拓扑",
                          created=D(2026, 3, 9, 10, 0), modified=D(2026, 10, 20, 17, 30))
    pl = [P("credential", CRED["snmp_ro"], "形状 LCB-FW-DMZ01 / LCB-CORE-SW01 形状数据 SNMP", "监控 SNMP 只读团体字"), P("ip", "10.12.0.1", "形状 LCB-CORE-SW01"), P("ip", "10.12.0.21", "形状 LCB-FW-DMZ01"),
          P("ip", "10.12.0.32", "形状 LCB-INET-RTR01"), P("host", "LCB-CORE-SW02", "形状 LCB-CORE-SW02"), P("person", "唐悦", "文档属性")]
    return Res(art, pl)


@gen("信息科技部/运维/同城灾备网络拓扑.drawio")
def _drawio(path):
    pages = [
        {"name": "主中心", "nodes": [
            {"id": "p_sw", "label": "LCB-CORE-SW01\n10.12.0.1", "fill": "#DAE8FC"},
            {"id": "p_rac1", "label": "coredb01\n10.12.20.11", "props": {"hostname": "coredb01." + DOM, "ip": "10.12.20.11", "角色": "RAC 节点一"}},
            {"id": "p_rac2", "label": "coredb02\n10.12.20.12", "props": {"hostname": "coredb02." + DOM, "ip": "10.12.20.12", "角色": "RAC 节点二"}},
            {"id": "p_app", "label": "coreapp01 / 02\n10.12.10.11 / 12"}],
         "edges": [{"source": "p_sw", "target": "p_rac1"}, {"source": "p_sw", "target": "p_rac2"}, {"source": "p_sw", "target": "p_app"}]},
        {"name": "灾备中心", "nodes": [
            {"id": "d_sw", "label": "DR-SW01\n10.12.64.1", "fill": "#FFE6CC"},
            {"id": "d_db1", "label": "coredb-drs\n10.12.64.11", "props": {"hostname": "coredb-drs." + DOM, "ip": "10.12.64.11", "角色": "Data Guard 物理备库"}},
            {"id": "d_db2", "label": "coredb-drs2\n10.12.64.12", "props": {"hostname": "coredb-drs2." + DOM, "ip": "10.12.64.12", "角色": "备库二（演练期间只读）"}},
            {"id": "d_app1", "label": "coreapp-dr1\n10.12.64.21"}, {"id": "d_app2", "label": "coreapp-dr2\n10.12.64.22"}],
         "edges": [{"source": "d_sw", "target": "d_db1"}, {"source": "d_sw", "target": "d_db2"}, {"source": "d_sw", "target": "d_app1"}, {"source": "d_sw", "target": "d_app2"}]},
        {"name": "专线", "nodes": [{"id": "l1", "label": "同城专线 A（电信）\n203.0.113.9 ↔ 203.0.113.10"}, {"id": "l2", "label": "同城专线 B（联通）\n198.51.100.9 ↔ 198.51.100.10"}], "edges": []}]
    art = other.make_drawio(pages=pages, host="lcb-ops-wiki", agent="lcbdraw/2.1", dt=D(2026, 10, 15, 21, 40))
    pl = [P("host", "coredb01." + DOM, "页“主中心”节点属性"), P("host", "coredb-drs." + DOM, "页“灾备中心”节点属性"), P("ip", "10.12.64.11", "页“灾备中心”节点"), P("ip", "10.12.64.22", "页“灾备中心”节点"),
          P("ip", "10.12.20.11", "页“主中心”节点"), P("ip", "203.0.113.9", "页“专线”节点"), P("ip", "198.51.100.10", "页“专线”节点")]
    return Res(art, pl)
