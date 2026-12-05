"""云与运维配置自测样本：kubeconfig、Terraform 状态、docker-compose、告警机器人配置、bastion 的 sshd 日志与 authorized_keys。

背景为虚构单位"澜川商业银行"。云账号用 AWS 官方文档示例号与真实格式的阿里云 UID（1 开头的 16 位，D28：可能与真实 UID 重合，
这是允许的），云资源用官方示例形态或真实格式的随机 ID，对象存储桶名按名称处理、一律带 fictional- 前缀，机器人 Webhook 的平台主机
映射为 <平台标签>.example（可访问目标只用保留范围）；SSH 密钥、证书与令牌都是现场生成的随机值。
"""
from __future__ import annotations

import base64
import datetime as _dt
import hashlib
import json
import random

from .. import crypto, ids
from .. import textfmt as T
from ..pki import pem_decode, pem_encode
from . import _nt
from ._nt import DOM, P, PV


def _b64(b: bytes) -> str:
    return base64.b64encode(b).decode("ascii")


def _jwt(rng: random.Random, sa: str) -> str:
    def seg(o) -> str:
        return base64.urlsafe_b64encode(json.dumps(o, separators=(",", ":")).encode()).decode().rstrip("=")
    head = {"alg": "RS256", "kid": ids.hexstr(rng, 16)}
    body = {"iss": "kubernetes/serviceaccount", "kubernetes.io/serviceaccount/namespace": "ops",
            "kubernetes.io/serviceaccount/service-account.name": sa, "sub": "system:serviceaccount:ops:%s" % sa}
    sig = base64.urlsafe_b64encode(bytes(rng.randrange(256) for _ in range(32))).decode().rstrip("=")
    return "%s.%s.%s" % (seg(head), seg(body), sig)


def _kubeconfig(mb, rng: random.Random) -> None:
    ca = crypto.ca_certificate(rng, key_type="ec", cn="kubernetes", o=_nt.ORG)
    cli = crypto.server_certificate(ca, rng, cn="kubernetes-admin", san=[], o="system:masters", client_auth=True)
    ca_pem = pem_encode("CERTIFICATE", ca.meta["der"])
    cert_pem = pem_encode("CERTIFICATE", cli.meta["der"])
    key_pem = pem_encode("EC PRIVATE KEY", pem_decode(cli.meta["key_artifact"].data)[0][2])
    ca_b64, cert_b64, key_b64 = _b64(ca_pem.encode()), _b64(cert_pem.encode()), _b64(key_pem.encode())
    cluster = ids.k8s_cluster(rng)
    api = "10.12.8.10:6443"
    server = "https://%s" % api
    jwt = _jwt(rng, "ops-readonly")
    kube = {"apiVersion": "v1", "kind": "Config",
            "clusters": [{"name": str(cluster), "cluster": {"server": server, "certificate-authority-data": ca_b64}}],
            "contexts": [{"name": "kubernetes-admin@%s" % cluster,
                          "context": {"cluster": str(cluster), "user": "kubernetes-admin"}}],
            "current-context": "kubernetes-admin@%s" % cluster,
            "users": [{"name": "kubernetes-admin", "user": {"client-certificate-data": cert_b64, "client-key-data": key_b64}},
                      {"name": "ops-readonly", "user": {"token": jwt}}]}
    art = T.write_yaml(kube, comments=["生产集群管理员 kubeconfig（证书主体 CN=kubernetes-admin, O=system:masters）"])
    scope = "%s/tcp" % api
    pl = [PV("k8s_cluster", cluster, "clusters[0].name", attributes={"distribution": "kubernetes", "environment": "prod"}),
          P("url", server, "clusters[0].cluster.server", fictional_grade="A", attributes={"url_kind": "api_base"}),
          P("account", "kubernetes-admin", "users[0].name（上下文 contexts[0]）", normalized="kubernetes-admin@" + scope,
            fictional_grade="A", attributes={"account_kind": "service", "privileged": True}),
          P("user_group", "system:masters", "文件头注释：客户端证书主体的 O 字段", normalized="system:masters@" + scope,
            fictional_grade="A"),
          P("private_key", key_b64, "users[0].user.client-key-data", normalized=ids.ssh_fingerprint(cli.meta["key"]),
            fictional_grade="A", note="base64 解码得到 SEC1 EC 私钥 PEM"),
          P("certificate", cert_b64, "users[0].user.client-certificate-data",
            normalized="sha256:" + hashlib.sha256(cli.meta["der"]).hexdigest(), fictional_grade="A",
            attributes={"purpose": "client_auth", "subject_cn": "kubernetes-admin"}),
          P("certificate", ca_b64, "clusters[0].cluster.certificate-authority-data",
            normalized="sha256:" + hashlib.sha256(ca.meta["der"]).hexdigest(), fictional_grade="A",
            attributes={"purpose": "ca"}),
          P("credential", jwt, "users[1].user.token", fictional_grade="A", attributes={"credential_kind": "jwt"})]
    mb.add("cloud/kubeconfig", art, format="yaml",
           scenario="运维人员保存的生产 Kubernetes 集群 kubeconfig：system:masters 管理员证书与私钥内嵌，另有只读服务账号 JWT",
           planted=pl, risks=["plaintext_credential", "privileged_account_exposure"], features=["key_path_config"])


def _tfstate(mb, rng: random.Random) -> None:
    acct = ids.Val("123456789012", "aws:account:123456789012", "A")
    ali = ids.aliyun_account(rng)
    inst = ids.aws_instance_id(rng)
    bucket, oss = ids.bucket_name("lanchuan", "core-backup"), ids.bucket_name("lanchuan", "logs")
    sg, vpc, rds = (ids.aliyun_resource_id(rng, "security_group"), ids.aliyun_resource_id(rng, "vpc"),
                    ids.aliyun_resource_id(rng, "rds"))
    arn_user = ids.aws_arn("iam", "", "user/terraform-ci")
    arn_bucket = ids.Val("arn:aws:s3:::%s" % bucket, None, "A")
    rds_host = "%s.mysql.rds.aliyuncs.com.example" % rds
    db_pw = ids.strong_password(rng, 16)
    ak, sk = ids.aws_example_keys()
    art = T.write_tfstate(resources=[
        {"mode": "data", "type": "aws_caller_identity", "name": "current", "provider": "aws",
         "attributes": {"account_id": str(acct), "arn": str(arn_user), "id": str(acct), "user_id": "AIDAIOSFODNN7EXAMPLE"}},
        {"mode": "data", "type": "alicloud_account", "name": "current", "provider": "alicloud",
         "attributes": {"id": str(ali)}},
        {"type": "aws_instance", "name": "web01", "provider": "aws",
         "attributes": {"id": str(inst), "ami": "ami-0abcdef1234567890", "instance_type": "t3.large",
                        "private_ip": "10.12.8.21", "tags": {"Name": "lc-prod-web01"}}},
        {"type": "aws_s3_bucket", "name": "backup", "provider": "aws",
         "attributes": {"id": bucket, "bucket": bucket, "arn": str(arn_bucket), "acl": "public-read"}},
        {"type": "aws_iam_access_key", "name": "ci", "provider": "aws", "sensitive": ["secret"],
         "attributes": {"id": ak, "user": "ci-bot", "secret": sk, "status": "Active"}},
        {"type": "alicloud_security_group", "name": "web", "provider": "alicloud",
         "attributes": {"id": str(sg), "vpc_id": str(vpc), "name": "lc-web-sg"}},
        {"type": "alicloud_db_instance", "name": "core", "provider": "alicloud", "sensitive": ["account_password"],
         "attributes": {"id": str(rds), "connection_string": rds_host, "port": "3306", "account_name": "core_app",
                        "account_password": db_pw}},
        {"type": "alicloud_oss_bucket", "name": "logs", "provider": "alicloud",
         "attributes": {"id": oss, "bucket": oss, "acl": "private"}}],
        outputs={"account_id": str(acct), "rds_endpoint": rds_host}, serial=12, rng=rng)
    pl = [PV("cloud_account", acct, "data.aws_caller_identity.current.account_id", attributes={"alias": "prod"}),
          PV("cloud_account", ali, "data.alicloud_account.current.id"),
          PV("cloud_resource", inst, "aws_instance.web01 的 id", attributes={"region": "us-east-1"}),
          PV("cloud_resource", arn_user, "data.aws_caller_identity.current.arn"),
          PV("cloud_resource", arn_bucket, "aws_s3_bucket.backup.arn"),
          PV("cloud_resource", sg, "alicloud_security_group.web 的 id"),
          PV("cloud_resource", vpc, "alicloud_security_group.web 的 vpc_id"),
          PV("cloud_resource", rds, "alicloud_db_instance.core 的 id"),
          PV("object_bucket", ids.object_bucket("aws-s3", bucket, False), "aws_s3_bucket.backup 的 bucket",
             attributes={"acl": "public-read", "public_read": True}),
          PV("object_bucket", ids.object_bucket("aliyun-oss", oss, False), "alicloud_oss_bucket.logs 的 bucket",
             attributes={"acl": "private"}),
          P("domain", rds_host, "alicloud_db_instance.core 的 connection_string", fictional_grade="A"),
          P("ip", "10.12.8.21", "aws_instance.web01 的 private_ip", fictional_grade="A"),
          P("access_key", ak, "aws_iam_access_key.ci 的 id", fictional_grade="A", attributes={"provider": "aws", "key_kind": "ak_id"}),
          P("access_key", sk, "aws_iam_access_key.ci 的 secret", fictional_grade="A", attributes={"provider": "aws"}),
          P("credential", db_pw, "alicloud_db_instance.core 的 account_password", fictional_grade="A",
            attributes={"credential_kind": "password"})]
    mb.add("cloud/prod-infra.tfstate", art, format="tfstate",
           scenario="生产环境 Terraform 状态文件：AWS 与阿里云资源 ID、公开读的对象存储桶、IAM 访问密钥与 RDS 账号口令明文",
           planted=pl, risks=["plaintext_credential"], features=["key_path_config"])


def _ssh(mb, rng: random.Random) -> None:
    ed1, ed2, ec = crypto.gen_ed25519_key(rng), crypto.gen_ed25519_key(rng), crypto.gen_ec_key(rng)
    c1, c2, c3 = "wy.ops@lc-ops-01", "deploy@lc-ci-01", "backup@lc-nas-01"
    art = crypto.authorized_keys([
        {"key": ed1, "comment": c1, "options": ['from="10.12.30.0/24"', "no-port-forwarding"]},
        {"key": ed2, "comment": c2, "options": 'command="/usr/local/bin/deploy.sh",no-pty'},
        {"key": ec, "comment": c3}])
    pl = [PV("public_key", ids.ssh_public_line(ed1, c1), "第 1 条（运维账号，限 10.12.30.0/24 登录）", attributes={"algo": "ed25519", "usage": "authorized"}),
          PV("public_key", ids.ssh_public_line(ed2, c2), "第 2 条（发布账号，强制命令）", attributes={"algo": "ed25519", "usage": "authorized"}),
          PV("public_key", ids.ssh_public_line(ec, c3), "第 3 条（备份账号）", attributes={"algo": "ecdsa", "usage": "authorized"}),
          P("cidr", "10.12.30.0/24", "第 1 条的 from= 选项", fictional_grade="A")]
    mb.add("ops/ssh/authorized_keys", art, format="authorized_keys",
           scenario="堡垒机上 root 账号的 authorized_keys：三把 SSH 公钥带来源网段与强制命令限制，公钥本身不是秘密",
           planted=pl, risks=[])
    recs = [
        {"dt": "2024-05-20 09:12:03", "host": "bastion01", "pid": 2411,
         "message": "Accepted publickey for root from 10.12.30.5 port 51234 ssh2: ED25519 %s" % ids.ssh_fingerprint(ed1)},
        {"dt": "2024-05-20 09:14:40", "host": "bastion01", "pid": 2455,
         "message": "Accepted publickey for deploy from 10.12.30.7 port 51988 ssh2: ED25519 %s" % ids.ssh_fingerprint(ed2)},
        {"dt": "2024-05-20 09:20:11", "host": "bastion01", "pid": 2490,
         "message": "Failed password for invalid user admin from 198.51.100.77 port 40922 ssh2"},
        {"dt": "2024-05-20 09:31:12", "host": "bastion01", "pid": 2531,
         "message": "Accepted publickey for backup from 10.12.9.12 port 45110 ssh2: ECDSA %s" % ids.ssh_fingerprint(ec)},
        {"dt": "2024-05-20 09:31:12", "host": "bastion01", "pid": 2531,
         "message": "pam_unix(sshd:session): session opened for user root by (uid=0)"}]
    for r in recs:
        r["dt"] = _dt.datetime.strptime(r["dt"], "%Y-%m-%d %H:%M:%S")
    art = T.write_log(recs, fmt="{ts} {host} sshd[{pid}]: {message}", ts_format="%b %d %H:%M:%S", millis=False)
    pl = [PV("public_key", ids.ssh_fingerprint(ed1), "第 1 条 Accepted publickey 行（root）", attributes={"algo": "ed25519"}),
          PV("public_key", ids.ssh_fingerprint(ed2), "第 2 条 Accepted publickey 行（deploy）", attributes={"algo": "ed25519"}),
          PV("public_key", ids.ssh_fingerprint(ec), "第 4 条 Accepted publickey 行（backup）", attributes={"algo": "ecdsa"}),
          P("account", "root", "第 1 条 Accepted publickey for root", normalized="root@bastion01", fictional_grade="A",
            attributes={"account_kind": "ssh", "privileged": True}),
          P("ip", "10.12.30.5", "第 1 条", fictional_grade="A"),
          P("ip", "198.51.100.77", "第 3 条（失败的口令登录，来源为外部地址）", fictional_grade="A", attributes={"party": "attacker"}),
          P("host", "bastion01", "每行的主机名字段", fictional_grade="N")]
    mb.add("logs/bastion-sshd.log", art, format="log",
           scenario="堡垒机 sshd 的 auth 日志片段：root 与发布账号用公钥登录并记录了公钥指纹，另有来自外部地址的暴力破解尝试",
           planted=pl, risks=["privileged_account_exposure"])


def _compose(mb, rng: random.Random) -> None:
    img = ids.container_image("registry.%s" % DOM, "platform", "alert-gateway", "1.4.2")
    mysql = ids.Val("mysql:8.0", "docker.io/library/mysql:8.0", "A")
    hook = ids.webhook(rng, "wecom")
    pw1, pw2 = ids.strong_password(rng, 14), ids.strong_password(rng, 14)
    db = "10.12.8.30:3306"
    compose = {"version": "3.8", "services": {
        "alert-gateway": {"image": str(img), "restart": "always", "ports": ["8443:8443"],
                          "environment": {"DB_HOST": db, "DB_NAME": "lc_alert", "DB_USER": "alert_app",
                                          "DB_PASSWORD": pw1, "WECOM_WEBHOOK": str(hook)}},
        "mysql": {"image": str(mysql), "restart": "always",
                  "environment": {"MYSQL_ROOT_PASSWORD": pw2, "MYSQL_DATABASE": "lc_alert"},
                  "volumes": ["./data:/var/lib/mysql"]}}}
    art = T.write_yaml(compose, comments=["告警网关与数据库的编排文件"])
    pl = [PV("container_image", img, "services.alert-gateway.image", attributes={"user": "root"}),
          PV("container_image", mysql, "services.mysql.image"),
          PV("service", ids.service("10.12.8.30", 3306), "DB_HOST 环境变量", parts=[db],
             attributes={"service_name": "mysql", "role": "db"}),
          P("database", "lc_alert", "DB_NAME 与 MYSQL_DATABASE", fictional_grade="N"),
          P("account", "alert_app", "DB_USER", normalized="alert_app@10.12.8.30:3306/tcp", fictional_grade="A",
            attributes={"account_kind": "database"}),
          P("credential", pw1, "DB_PASSWORD", fictional_grade="A", attributes={"credential_kind": "password"}),
          P("credential", pw2, "MYSQL_ROOT_PASSWORD", fictional_grade="A", attributes={"credential_kind": "password"}),
          PV("webhook", hook, "WECOM_WEBHOOK", attributes={"platform": "wecom"})]
    mb.add("cloud/docker-compose.yaml", art, format="yaml",
           scenario="告警网关的 docker-compose：镜像来自内部仓库，数据库 root 口令与机器人 Webhook 写在环境变量里",
           planted=pl, risks=["plaintext_credential", "privileged_account_exposure"], features=["key_path_config"])


def _bridge(mb, rng: random.Random) -> None:
    h1, h2, h3 = (ids.webhook(rng, p) for p in ("wecom", "dingtalk", "feishu"))
    sign = "SEC" + ids.hexstr(rng, 64)
    g1, g2, g3 = ids.Val("澜川运维值班群", None, "N"), ids.Val("澜川应急响应群", None, "N"), ids.Val("澜川发布通知群", None, "N")
    fchat = ids.feishu_chat(rng)
    cfg = {"listen": ":8060", "smtp": {"host": "10.12.9.25:25", "from": "alert@%s" % DOM},
           "targets": {"ops-wecom": {"type": "wecom", "url": str(h1), "chat_name": str(g1)},
                       "oncall-dingtalk": {"type": "dingtalk", "url": str(h2), "secret": sign, "chat_name": str(g2)},
                       "release-feishu": {"type": "feishu", "url": str(h3), "chat_id": str(fchat), "chat_name": str(g3)}}}
    art = T.write_yaml(cfg, comments=["告警桥接服务：Prometheus Alertmanager 的 webhook 转发到各 IM 群"])
    pl = [PV("webhook", h1, "targets.ops-wecom.url", attributes={"platform": "wecom"}),
          PV("webhook", h2, "targets.oncall-dingtalk.url", attributes={"platform": "dingtalk"}),
          PV("webhook", h3, "targets.release-feishu.url", attributes={"platform": "feishu"}),
          P("credential", sign, "targets.oncall-dingtalk.secret（加签密钥）", fictional_grade="A",
            attributes={"credential_kind": "webhook_secret"}),
          PV("chat_group", g1, "targets.ops-wecom.chat_name", attributes={"platform": "wecom"}),
          PV("chat_group", g2, "targets.oncall-dingtalk.chat_name", attributes={"platform": "dingtalk"}),
          PV("chat_group", g3, "targets.release-feishu.chat_name", attributes={"platform": "feishu"}),
          PV("chat_group", fchat, "targets.release-feishu.chat_id", attributes={"platform": "feishu"}),
          PV("service", ids.service("10.12.9.25", 25), "smtp.host", parts=["10.12.9.25:25"],
             attributes={"service_name": "smtp", "role": "mgmt"}),
          P("email", "alert@%s" % DOM, "smtp.from", fictional_grade="A")]
    mb.add("cloud/alert-bridge.yaml", art, format="yaml",
           scenario="告警桥接服务配置：企业微信、钉钉、飞书三个机器人的 Webhook 与加签密钥，附各自对应的值班群",
           planted=pl, risks=["plaintext_credential"], features=["key_path_config"])


def run(mb, rng: random.Random) -> None:
    """生成 cloud/、ops/、logs/ 下的样本并登记 manifest。"""
    _kubeconfig(mb, rng)
    _tfstate(mb, rng)
    _ssh(mb, rng)
    _compose(mb, rng)
    _bridge(mb, rng)
