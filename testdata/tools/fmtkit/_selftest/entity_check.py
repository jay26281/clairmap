"""62 个实体类型的取值检查自测：python -m fmtkit._selftest.entity_check [-v]

对 conventions.ALL_ENTITY_TYPES 的每个类型给出至少 2 个应通过的值（并核对 validate 算出的来源级别 fictional_grade）
与至少 1 个应拒绝的值；确实无法构造反例的类型（登记为「无额外检查」）单独说明原因。

D28（ADR-0031）之后的口径：号码类与标识类只核对格式有效性，所以按真实格式与真实号段生成的值（C 级，可能与真实值重合）、
官方示例值（A 级）与仍然带标记的值（B 级）都应通过；格式无效、校验位错、非保留主机、真实应用深链、真实品牌名一律拒绝。
级别含义：A 标准保留值 / 官方示例值 / 现场生成的值；B 结构上无法核发的值；C 真实格式；N 虚构名称。另外核对：

- validate.ENTITY_CHECKS 登记表与 ALL_ENTITY_TYPES 完全一致，没有登记的类型一律拒绝（默认拒绝）；
- URL 深链（真实应用 scheme 拒绝、虚构单位拼音加 app 放行、标准协议不受限）与保留域名后缀；
- ENTITY_PHASE、M1_NEW_TYPES、PROFILE_ENTITY_TYPES 与 ALL_ENTITY_TYPES 自洽；
- 仓库 schemas/ontology.entity.v1.schema.json 里 EntityType 的取值集合与 ALL_ENTITY_TYPES 一致
  （文件不存在时提示并跳过，便于压缩包中单独使用；clairmap-contracts 的顺序由 `cargo xtask ontology` 检查）。

有任何失败时退出码为 1。本文件的埋设值全部虚构，校验位、指纹等现场计算。
"""
from __future__ import annotations

import base64
import hashlib
import json
import random
import struct
import sys
from pathlib import Path
from typing import Dict, List, Optional, Tuple

from fmtkit import ids
from fmtkit import validate as V
from fmtkit.conventions import (ALL_ENTITY_TYPES, CORE_ENTITY_TYPES, CONV, ENTITY_PHASE, ENTITY_TYPES,
                                INDUSTRIES, M1_NEW_TYPES, NAMESPACE_PREFIXES, PROFILE_ENTITY_TYPES)

Good = Tuple[str, Optional[str], str]      # (value, normalized, 期望的 fictional_grade)
Bad = Tuple[str, Optional[str]]            # (value, normalized)


# ---------------------------------------------------------------------------
# 现场计算的值
# ---------------------------------------------------------------------------

def _luhn(body: str) -> str:
    return body + ids.luhn_digit(body)


def _fingerprint(seed: str) -> str:
    return "SHA256:" + base64.b64encode(hashlib.sha256(seed.encode()).digest()).decode().rstrip("=")


def _ssh_line(comment: str, bad_type: bool = False) -> str:
    t = b"ssh-ed25519"
    blob = struct.pack(">I", len(t)) + (b"ssh-rsa" if bad_type else t) + struct.pack(">I", 32) + bytes(range(32))
    return "ssh-ed25519 %s %s" % (base64.b64encode(blob).decode(), comment)


def _uscc_with_region(region: str) -> str:
    for i in range(1000):
        org8 = "7E57CA%02d" % (i % 100) if i < 100 else "7E57%04d" % i
        org = org8 + ids._org_check(org8)                      # noqa: SLF001
        if org[-1] in ids.USCC_CHARS:
            body = "91" + region + org
            return body + ids.uscc_check_digit(body)
    raise RuntimeError("无法构造 USCC")


def _iban(country: str, bban: str) -> str:
    t = bban + country + "00"
    n = int("".join(str(int(c, 36)) for c in t))
    return "%s%02d%s" % (country, 98 - n % 97, bban)


_ICCID = _luhn("8999901234567890123")                           # 20 位，89999 开头
_IMEI = _luhn("00123456000000")
_ID99 = "99010119900101002"
_ID99 = _ID99 + ids.id_check_digit(_ID99)
_ID99_MINOR = "99010120150315123"
_ID99_MINOR = _ID99_MINOR + ids.id_check_digit(_ID99_MINOR)
_ID_LEGACY = ids.id_card(random.Random("entity_check/id_card"))
_ID_BAD = "110101199001011234"
_CARD_LEGACY = ids.bank_card(random.Random("entity_check/bank_card"))
_USCC_B = _uscc_with_region("000000")
_USCC_LEGACY = ids.uscc(random.Random("entity_check/uscc"))
_HASH_OK = hashlib.sha256(b"clairmap-testdata:finance-bank:0001").hexdigest()
_MD5_OK = hashlib.md5(b"clairmap-testdata:finance-bank:0002").hexdigest()
_FP = _fingerprint("entity_check/key1")
_SHA256_CERT = hashlib.sha256(b"entity_check/cert").hexdigest()
_IBAN = _iban("XX", "LCBK0000123456789012")
_IBAN_DE = _iban("DE", "370400440532013001")                    # 真实国家码 + 正确长度 + 有效校验位
_IBAN_DE_SHORT = _iban("DE", "3704004405320130")                # mod-97 有效但长度不是 22
_IBAN_ZZ = _iban("ZZ", "123456789012")                          # mod-97 有效但国家码不在 IBAN 国家表里
_ICCID_REAL = _luhn("8986011234567890123")                      # 8986 开头（中国）、Luhn 有效的 20 位
_ORG8 = "12345678"
_ORG_OK = ids._org_check(_ORG8)                                 # noqa: SLF001
_ORG_BAD = "0" if _ORG_OK != "0" else "1"
_TOKEN = hashlib.sha256(b"entity_check/webhook").hexdigest()


# ---------------------------------------------------------------------------
# 用例：类型 → (good, bad)；good 的第三项是期望级别
# ---------------------------------------------------------------------------

CASES: Dict[str, Tuple[List[Good], List[Bad]]] = {
    # ---- 网络与 Web 资产
    "ip": ([("203.0.113.5", None, "A"), ("10.12.0.1", None, "A"), ("2001:db8::1", None, "A")],
           [("8.8.8.8", None), ("2001:4860:4860::8888", None)]),
    "cidr": ([("10.12.0.0/16", None, "A"), ("203.0.113.0/24", None, "A"), ("10.12.5.10-10.12.5.50", None, "A")],
             [("1.1.1.0/24", None), ("10.12.5.10-8.8.8.8", None)]),
    "domain": ([("www.lanchuan-bank.example", None, "A"), ("oa.corp.internal", None, "A"),
                ("nas.home.arpa", None, "A"), ("printer.local", None, "A"), ("api.pengyu-tech.test", None, "A")],
               [("weixin.qq.com", None), ("example.com.cn", None), ("corp.internal.com", None)]),
    "url": ([("https://oa.lanchuan-bank.example/login", None, "A"), ("http://192.0.2.10:8080/", None, "A"),
             ("rtsp://192.0.2.30:554/ch1", None, "A"), ("https://mp.weixin.example/s/7e57a1b2c3", None, "A"),
             ("https://api.pengyu-tech.internal/v1/ping", None, "A"), ("pengyuapp://order/detail?id=1024", None, "N"),
             ("lanchuanapp://card/open", None, "N"), ("\\\\fs01.lanchuan-bank.example\\share", None, "A")],
            [("weixin://dl/business/?t=7e57a1b2c3", None), ("alipays://platformapi/startapp?appId=2099000012345678", None),
             ("mqq://card/show_pslcard?uin=10000000123", None), ("sinaweibo://userinfo", None),
             ("dingtalk://dingtalkclient/page/link", None), ("snssdk1128://aweme/detail/1", None),
             ("taobao://item.taobao.com/item.htm", None), ("myapp://x", None), ("https://mp.weixin.qq.com/s/abc", None),
             ("http://8.8.8.8/x", None)]),
    "mac": ([("00:00:5e:00:53:2a", None, "A"), ("02:42:ac:11:00:02", None, "A"), ("00:1b:21:3c:4d:5e", None, "C")],
            [("zz:00:5e:00:53:2a", None)]),
    "service": ([("192.0.2.10:443/tcp", None, "A"), ("[2001:db8::10]:3389/tcp", None, "A"),
                 ("mail.lanchuan-bank.example:25/tcp", None, "A"), ("198.51.100.7:161/udp", None, "A"),
                 ("192.0.2.10", "192.0.2.10:8443/tcp", "A")],
                [("8.8.8.8:53/udp", None), ("192.0.2.10", None), ("192.0.2.10:70000/tcp", None),
                 ("192.0.2.10:22/icmp", None)]),
    "web_path": ([("oa.lanchuan-bank.example#/admin/login.jsp", None, "A"), ("192.0.2.10:8080#/actuator/env", None, "A"),
                  ("?doc:doc_7e57#/lcb-core/api/v1/acct/query", None, "A"), ("/admin/login.jsp", None, "A")],
                 [("https://oa.lanchuan-bank.example/admin", None), ("www.baidu.com#/index", None), ("admin/login", None)]),
    "asn": ([("AS64500", None, "A"), ("AS65537", None, "A"), ("AS64512", None, "A"), ("AS4134", None, "C"),
             ("AS131072", None, "C")],
            [("AS65535", None), ("AS23456", None), ("AS65552", None), ("AS0", None), ("hello", None)]),
    "wifi": ([("LanchuanBank-Guest", None, "N"), ("KunyuEnergy-Prod", None, "N")],
             [("CMCC-Free", None), ("Huawei-Lanchuan", None)]),
    "network_zone": ([("互联网接入区", None, "A"), ("DMZ 区", None, "A"), ("生产控制大区 I", None, "A")],
                     [("办公区 8.8.8.0", None)]),
    # ---- 移动与互联网应用
    "mobile_app": ([("澜川掌银", None, "N"), ("屿集 App 5.8.2", None, "N"), ("掌上临澜 iOS 客户端", None, "N")],
                   [("微信读书", None), ("腾讯会议临澜版", None)]),
    "mini_program": ([("澜川银行信用卡中心（微信小程序）", None, "N"), ("屿集商城（抖音小程序）", None, "N")],
                     [("设备巡检", None), ("工商银行信用卡（微信小程序）", None)]),
    "official_account": ([("微信公众号「芃屿科技服务号」", None, "N"), ("订阅号「临澜理工招生」", None, "N")],
                         [("央视新闻", None), ("华为官方号", None)]),
    "app_id": ([("wx3a1b2c4d5e6f7081", "wechat:wx3a1b2c4d5e6f7081", "C"), ("wx3a1b2c4d5e6f7081", None, "C"),
                ("ww3a1b2c4d5e6f7081", "wecom:ww3a1b2c4d5e6f7081", "C"),
                ("cli_a5e0c4b6c3f8d00e", "feishu:cli_a5e0c4b6c3f8d00e", "C"),
                ("ABCDE12345", "apple_team:ABCDE12345", "C"),
                ("2021001163654321", "alipay:2021001163654321", "C"), ("gh_0123456789ab", None, "C"),
                ("__UNI__1A2B3C4", "dcloud:__UNI__1A2B3C4", "C"), ("wxpay_mch:1900000109", None, "C"),
                ("alipay_pid:2088102123456789", None, "C"), ("unionpay_mch:898123456789012", None, "C"),
                ("qq:101234567", None, "C"), ("dingtalk:dingoa8c3b2a1d4e5f6a7b8", None, "C"),
                ("__biz=MzI3NDcxNjE5Mg==", "wechat:__biz=MzI3NDcxNjE5Mg==", "C"),
                ("com.lanchuan.mbank", "android:com.lanchuan.mbank", "C"), ("com.lanchuan.mbank", "ios:com.lanchuan.mbank", "C"),
                ("com.example.app", "android:com.example.app", "A"), ("wxd930ea5d5a258f4f", "wechat:wxd930ea5d5a258f4f", "A"),
                # 已带标记的值格式有效，继续接受（B 级或 C 级）
                ("wx7e57a1b2c3d4e5f6", "wechat:wx7e57a1b2c3d4e5f6", "C"),
                ("ww7e57a1b2c3d4e5f6", "wecom:ww7e57a1b2c3d4e5f6", "C"),
                ("cli_a7e57a1b2c3d4e5f", "feishu:cli_a7e57a1b2c3d4e5f", "C"),
                ("7E57A1B2C3", "apple_team:7E57A1B2C3", "C"), ("7E57A1B2C3", None, "C"),
                ("2099000012345678", "alipay:2099000012345678", "B"),
                ("example.pengyu.yuji", "android:example.pengyu.yuji", "B"), ("example.lut.campus", "ios:example.lut.campus", "B"),
                ("example.lanchuan.mbank", None, "B"),
                ("__biz=MzA3ZmljdGlvbmFs", "wechat:__biz=MzA3ZmljdGlvbmFs", "B"),
                ("dingtalk:dingab7e57c3d4e5f6a7b8", None, "C")],
               [("wxZZ0123456789abcd", None), ("wechat:wx0123", None), ("dcloud:__UNI__XYZ", None),
                ("com.tencent.mm", None), ("android:example.tencent.app", None), ("android:cn.com.icbc.mobilebank", None),
                ("android:com.alipay.android.app", None), ("android:app", None), ("ios:com.1bad.app", None),
                ("alipay:2099123", None), ("alipay:2013001234567890", None), ("wxpay_mch:123", None), ("qq:12", None),
                ("umeng:abc", None), ("weird:xyz", None), ("__biz=!!!", "wechat:__biz=!!!")]),
    "chat_group": ([("qq:123456789", None, "C"), ("789012345", None, "C"), ("wechat:21345678901@chatroom", None, "C"),
                    ("feishu:oc_7e57a1b2c3d4e5f60718293a4b5c6d7e", None, "A"), ("芃屿运维值班群", None, "N"),
                    ("dingtalk:cidrUmer/BH3M1XS0DRdJuP==", None, "C"), ("wecom:wrOgQhDgAAMYQiS5ol9G7gK9JVAAAA", None, "C"),
                    ("telegram:@devops_team", None, "C"), ("telegram:@lanchuan_ops", None, "N"),
                    # 已带标记的值继续接受
                    ("qq:700123456789", None, "B"), ("700123456789", None, "B"), ("wechat:00051234567@chatroom", None, "B"),
                    ("dingtalk:cid7e57a1b2c3d4e5f6a7b8==", None, "C")],
                   [("qq:1234", None), ("wechat:12345@chatroom", None), ("运维值班群", None), ("telegram:@a", None),
                    ("dingtalk:ab", None)]),
    # ---- 主机、设备与场所
    "host": ([("DB-PRD-01", None, "N"), ("web01.lanchuan-bank.example", None, "N"), ("核心交换机 SW-CORE-01", None, "N")],
             [("www.baidu.com", None), ("8.8.8.8", None)]),
    "device_serial": ([("serial:CN7A1B2C3D4E", None, "C"), ("serial:SN123456789", None, "C"), ("service_tag:5Z8K3N2", None, "C"),
                       ("gb28181_id:34020000001320000001", None, "C"), ("asset_tag:LC-ZC-2025-01874", None, "N"),
                       ("smbios_uuid:4C4C4544-0042-3510-8051-B5C04F333231", None, "A"),
                       ("terminal_id:ATM-LC-000123", None, "N"),
                       # 已带标记的值继续接受
                       ("serial:ZHTEST2603A7K1", None, "B"), ("gb28181_id:00000000001320000001", None, "B")],
                      [("serial:SN12", None), ("serial:bad serial!", None), ("gb28181_id:99020000001320000001", None),
                       ("gb28181_id:1234", None), ("smbios_uuid:00000000-0000-0000-0000-000000000000", None),
                       ("plainword", None)]),
    "remote_access_id": ([("teamviewer:123456789", None, "C"), ("sunlogin:187654321", None, "C"),
                          ("todesk:187 654 321", None, "C"), ("anydesk:1234567890", None, "C"),
                          # 已带标记的值继续接受
                          ("sunlogin:000123456", None, "B"), ("todesk:000123456", None, "B"), ("anydesk:0001234567", None, "B")],
                         [("sunlogin:12ab", None), ("todesk:1234567", None), ("foo:123456789", None)]),
    "mobile_device_id": ([("imei:490154203237518", None, "C"), ("imsi:460001234567890", None, "C"),
                          ("iccid:" + _ICCID_REAL, None, "C"), ("meid:A0000001234567", None, "C"),
                          ("meid:AF0123450ABCDEC", None, "C"),            # 3GPP2 文档的 MEID 示例，第 15 位校验位 C
                          ("490154203237518", None, "C"), ("idfa:7e57a1b2-c3d4-4e5f-8a6b-0c1d2e3f4a5b", None, "A"),
                          ("oaid:7e57a1b2c3d44e5f8a6b0c1d2e3f4a5b", None, "A"),
                          ("android_id:7e57a1b2c3d4e5f6", None, "C"),
                          # 已带标记的值继续接受
                          ("imei:" + _IMEI, None, "B"), ("imsi:001010123456789", None, "B"), ("iccid:" + _ICCID, None, "B"),
                          ("meid:00" + "7e57a1b2c3d4"[:12], None, "B")],
                         [("imei:490154203237519", None), ("imei:1234", None), ("imsi:999011234567890", None),
                          ("imsi:46000", None), ("iccid:" + _ICCID[:-1] + ("0" if _ICCID[-1] != "0" else "1"), None),
                          ("meid:5E000000123456", None), ("meid:AF0123450ABCDE0", None),
                          ("idfa:00000000-0000-0000-0000-000000000000", None),
                          ("android_id:xyz", None)]),
    "facility": ([("临澜一号数据中心", None, "N"), ("B 区 3 号机房 A03 机柜 U12", None, "N"), ("同城灾备中心", None, "N")],
                 [("机房 IP 8.8.8.8", None)]),
    # ---- 系统与软件
    "business_system": ([("核心业务系统", None, "N"), ("OA 协同办公系统", None, "N")], []),
    "product": ([("apache tomcat@8.5.31", None, "A"), ("pkg:maven/org.apache.logging.log4j/log4j-core@2.14.1", None, "A"),
                 ("玄武防火墙 NF6000", None, "N"), ("禹山数据库 YS8", None, "N")],
                [("达梦数据库 DM8", None), ("深信服 AC", None), ("pkg:", None)]),
    "database": ([("lc_core", None, "N"), ("hr_demo", None, "N"), ("ORCL", None, "N")],
                 [("达梦业务库", None)]),
    "file_share": ([("smb://fs01.lanchuan-bank.example/finance$", None, "A"), ("nfs://10.12.0.61/data/export", None, "A"),
                    ("\\\\fs01.lanchuan-bank.example\\share", None, "A")],
                   [("smb://files.contoso.com/share", None), ("http://fs01.lanchuan-bank.example/finance", None)]),
    "file_path": ([("10.12.0.21:/var/www/html/oa/", None, "A"), ("D:/wwwroot/portal/upload", None, "A"),
                   ("?doc:doc_7e57#/etc/shadow", None, "A")],
                  [("8.8.8.8:/etc/passwd", None), ("\\\\fs.vendor.com\\share", None)]),
    "code_repo": ([("git.lanchuan-bank.example/core/acct-service", None, "A"),
                   ("https://git.pengyu-tech.example/platform/gateway.git", None, "A"),
                   ("git@git.pengyu-tech.example:platform/gateway.git", None, "A")],
                  [("github.com/torvalds/linux", None), ("https://gitee.com/x/y.git", None)]),
    "container_image": ([("registry.pengyu-tech.example/platform/gateway:1.4.2", None, "A"),
                         ("docker.io/library/nginx:1.25", None, "A"), ("nginx:1.25", None, "A"),
                         ("registry.pengyu-tech.example/app@sha256:" + _HASH_OK, None, "A")],
                        [("ghcr.io/org/app:1", None), ("someuser/app:latest", None)]),
    "file_hash": ([("sha256:" + _HASH_OK, None, "A"), ("md5:" + _MD5_OK, None, "A"), (_MD5_OK, None, "A"),
                   ("md5:d41d8cd98f00b204e9800998ecf8427e", None, "A"),            # 空文件、EICAR 等公开的标准值
                   ("md5:44d88612fea8a8f36de82e1278abb02f", None, "A")],
                  [("sha256:abc", None), ("md5:" + "a" * 32, None), ("sha256:" + "0" * 64, None)]),
    "data_asset": ([("客户基本信息（数据集）", None, "N"), ("lc_core.t_acct_info", None, "N")],
                   [("华为云用户数据", None)]),
    # ---- 云与基础设施
    "cloud_account": ([("aws:account:123456789012", None, "A"), ("123456789012", "aws:account:111122223333", "A"),
                       ("aws:account:987654321098", None, "C"), ("aliyun:account:1234567890123456", None, "C"),
                       ("tencent:account:100000123456", None, "C"),
                       ("azure:subscription:2f6a1b4c-9d3e-4a7b-8c1d-5e0f6a7b8c9d", None, "A"),
                       ("huawei:domain:7e57a1b2c3d4e5f60718293a4b5c6d7e", None, "C"),
                       # 已带标记的值继续接受
                       ("azure:subscription:00000000-0000-4000-8000-000000000001", None, "A"),
                       ("aliyun:account:9999000012345678", None, "B"), ("tencent:account:1000000000001", None, "B")],
                      [("aws:account:12345", None), ("aliyun:account:123456", None), ("tencent:account:1234", None),
                       ("azure:subscription:not-a-guid", None), ("nowhere", None)]),
    "cloud_resource": ([("aws:instance:i-1234567890abcdef0", None, "A"), ("aliyun:ecs:i-bp1abcdef12345", None, "C"),
                        ("arn:aws:ec2:us-east-1:987654321098:instance/i-0", None, "C"),
                        ("arn:aws:ec2:us-east-1:123456789012:instance/i-1234567890abcdef0", None, "A"),
                        ("tencent:instance:ins-8x2k3n9a", None, "C"),
                        ("aws:lambda:fictional-lanchuan-sync", None, "N"),
                        # 已带标记的值继续接受
                        ("aliyun:security_group:sg-bp1a7e57ca1b0001", None, "C")],
                       [("arn:aws:ec2:us-east-1:12345:instance/i-0", None), ("aws:ec2:i-123", None),
                        ("aws:iam_role:AdminRole", None), ("aliyun:vpc:vpc-", None)]),
    "object_bucket": ([("aws-s3:fictional-lanchuan-core-backup", None, "A"), ("aliyun-oss:lanchuan-core-backup", None, "N"),
                       ("minio:storage.lanchuan-bank.example/lc-core-backup", None, "A"),
                       ("s3://fictional-pengyu-logs/2026/", None, "A"),
                       ("aliyun-oss:fictional-x.oss-cn-hangzhou.aliyuncs.com.example", None, "A")],
                      [("aws-s3:backup", None), ("aliyun-oss:fictional-x.oss-cn-hangzhou.aliyuncs.com", None)]),
    "k8s_cluster": ([("prod-k8s", None, "N"), ("https://10.12.8.10:6443", None, "N")],
                    [("https://api.k8s.real-cloud.com:6443", None)]),
    # ---- 身份与权限
    "account": ([("admin", None, "A"), ("root", None, "A"), ("admin", "admin@10.12.0.1", "A"),
                 ("sa", "sa@10.12.0.31:1433/tcp", "A"), ("wy.ops", "wy.ops@ad:lanchuan", "A"),
                 ("app_test", "app_test@app:ios:example.lut.campus", "A"), ("admin", "admin@mp.weixin.example", "A"),
                 ("root", "?doc:doc_7e57#root@db01", "A")],
                [("admin", "admin@mp.weixin.qq.com"), ("tester", "tester@app:android:com.tencent.mm"),
                 ("root", "root@8.8.8.8:22/tcp")]),
    "user_group": ([("wheel", "wheel@10.12.0.21", "A"), ("domain admins", "domain admins@ad:lanchuan", "A"),
                    ("lc-ops-readonly", None, "A")],
                   [("wheel", "wheel@8.8.8.8")]),
    "ad_domain": ([("corp.lanchuan-bank.example", None, "A"), ("CORP", None, "N"), ("WORKGROUP", None, "N"),
                   ("DC=corp,DC=lanchuan-bank,DC=example", None, "A")],
                  [("corp.microsoft.com", None), ("DC=corp,DC=contoso,DC=com", None)]),
    # ---- 凭据与密钥
    "credential": ([("Lc#Core2026", None, "A"), ("admin123", None, "A")], []),
    "private_key": ([("-----BEGIN PRIVATE KEY-----", None, "A"), ("KEY", _FP, "A")],
                    [("KEY", "SHA256:short"), ("KEY", "spki:zz")]),
    "public_key": ([(_FP, None, "A"), ("md5:0123456789abcdef0123456789abcdef", None, "A"),
                    (_ssh_line("wy.ops@lc-ops-01"), None, "A"), (_ssh_line("test@lanchuan-bank.example"), None, "A"),
                    ("-----BEGIN PUBLIC KEY-----", None, "A")],
                   [("SHA256:short", None), (_ssh_line("x", bad_type=True), None), (_ssh_line("bob@gmail.com"), None),
                    ("ssh-ed25519 AAAA", None)]),
    "access_key": ([("AKIAIOSFODNN7EXAMPLE", None, "A"), ("LTAI5tFictional7e57a1b2", None, "A")],
                   [("AKIAABCDEFGHIJKLMNOP", None)]),
    "connection_string": ([("jdbc:mysql://10.12.3.5:3306/core_db?user=app&password=x1y2z3", None, "A"),
                           ("mongodb://app:x1y2z3@10.12.0.70:27017/lc_core", None, "A")], []),
    "password_hash": ([("31d6cfe0d16ae931b73c59d7e0c089c0", None, "A"), ("$6$rounds=5000$saltsalt$abc", None, "A")], []),
    "certificate": ([("sha256:" + _SHA256_CERT, None, "A"), ("CERT", "sha256:" + _SHA256_CERT, "A"), ("CN=gw.pengyu-tech.example", None, "A")],
                    [("CERT", "sha256:zz"), ("CERT", "md5:0123")]),
    "webhook": ([("https://qyapi.weixin.example/cgi-bin/webhook/send?key=7e57a1b2-c3d4-4e5f-8a6b-0c1d2e3f4a5b", None, "A"),
                 ("https://oapi.dingtalk.example/robot/send?access_token=" + _TOKEN, None, "A"),
                 ("https://open.feishu.example/open-apis/bot/v2/hook/7e57a1b2-c3d4-4e5f-8a6b-0c1d2e3f4a5b", None, "A")],
                [("https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=7e57a1b2-c3d4-4e5f-8a6b-0c1d2e3f4a5b", None),
                 ("https://oapi.dingtalk.example/robot/send", None), ("ftp://qyapi.weixin.example/x?key=" + _TOKEN, None)]),
    # ---- 组织与人员
    "person": ([("蒋立", None, "N"), ("魏子涵", None, "N")], []),
    "organization": ([("澜川商业银行股份有限公司", None, "N"), ("泽恒网络科技有限公司", None, "N"), ("澜川银行临澜分行", None, "N")],
                     [("中国工商银行股份有限公司", None), ("腾讯科技（深圳）有限公司", None)]),
    "department": ([("信息科技部", None, "A"), ("运维中心·基础设施组", None, "A")], []),
    "uscc": ([(_USCC_B, None, "B"), (_USCC_LEGACY, None, "C")],
             [(_USCC_B[:-1] + ("0" if _USCC_B[-1] != "0" else "1"), None), ("123", None)]),
    # ---- 个人身份信息
    "phone": ([("+1 202 555 0123", None, "A"), ("07700 900123", None, "A"), ("021-80000000", None, "C"),
               ("13800138000", None, "C"), ("95588", None, "C")],
              [("12345", None), ("+86 加 11 位的手机号", None)]),
    "email": ([("zhangsan@lanchuan-bank.example", None, "A"), ("noreply@pengyu-tech.example", None, "A"),
               ("ops@example.com", None, "A")],
              [("a@gmail.com", None)]),
    "id_card": ([(_ID99, None, "B"), (_ID99_MINOR, None, "B"), (_ID_LEGACY, None, "C")],
                [(_ID_BAD, None), ("12345", None)]),
    "id_document": ([("passport:UTO:L898902C3", None, "A"), ("passport:CHN:E12345678", None, "C"), ("L898902C3", None, "C"),
                     ("hkm_permit:H12345678", None, "C"), ("tw_permit:12345678", None, "C"),
                     ("service_card:军:20123456", None, "C"),
                     # 已带标记的值继续接受
                     ("hkm_permit:H00000000", None, "B"), ("service_card:军:00000000", None, "B"),
                     ("passport:CHN:E00000000", None, "B")],
                    [("passport:CHN:E12", None), ("passport:CH:E12345678", None), ("foo:00000000", None),
                     ("hkm_permit:12", None), ("tw_permit:1234", None)]),
    "social_account": ([("qq:12345678", None, "C"), ("12345678", None, "C"), ("bilibili:12345678", None, "C"),
                        ("wechat:zhangsan1980", None, "C"), ("wxid_ab12cd34ef56gh", None, "C"),
                        ("douyin:lanchuan_demo01", None, "N"), ("weibo:pengyu_demo", None, "N"),
                        ("weibo:demo_user_2026", None, "C"),
                        # 已带标记的值继续接受
                        ("qq:10000000123", None, "B"), ("10000000123", None, "B"),
                        ("wechat:wxid_7e57a1b2c3d4e", None, "C")],
                       [("qq:1234", None), ("qq:123456789012", None), ("wechat:a", None), ("weibo:腾讯官方", None),
                        ("weibo:tencent_ops", None)]),
    "member_no": ([("employee#LC003217", None, "A"), ("patient#MZ202603010601", None, "A"),
                   ("policy#LCBX-2099-000123", None, "A"), ("student#2026010199", None, "A"),
                   ("social_security#A12345678", None, "C"), ("housing_fund#123456789012", None, "C"),
                   ("police_no#123456", None, "C"), ("social_security#" + _ID_LEGACY, None, "C"),
                   # 已带标记的值继续接受
                   ("social_security#000000000", None, "B"), ("customer#" + _ID99, None, "B")],
                  [("social_security#12", None), ("housing_fund#12 34", None), ("unknown#123", None), ("employee#", None)]),
    "vehicle_id": ([("plate:沪A12345", None, "C"), ("plate:粤BD12345", None, "C"), ("京A12345D", None, "C"),
                    ("plate:浙A9K3N2", None, "C"), ("vin:1HGCM82633A004352", None, "C"),
                    # 已带标记的值继续接受
                    ("plate:沪A00000", None, "B"), ("plate:沪AD00000", None, "B"), ("沪A00000F", None, "B"),
                    ("vin:0ZZ123453TA000001", None, "B")],
                   [("plate:沪A0000警", None), ("plate:沪I12345", None), ("plate:美A12345", None),
                    ("vin:0ZZ123453TA000002", None), ("vin:1HGCM82633Z004352", None), ("vin:ABC", None)]),
    "address": ([("临澜市澜川区示范路9999号12栋2单元301室", None, "N"), ("临澜市澜川区示范路9999号", None, "N")],
                [("北京市海淀区中关村大街1号", None), ("临澜市澜川区示范路12号", None)]),
    # ---- 金融
    "bank_card": ([("4111111111111111", None, "A"), ("5555555555554444", None, "A"), ("0123456789012347", None, "B"),
                   (_CARD_LEGACY, None, "C")],
                  [("4111111111111112", None), ("1234", None)]),
    "financial_account": ([("iban:" + _IBAN, None, "A"), ("iban:DE89370400440532013000", None, "A"),
                           ("iban:" + _IBAN_DE, None, "C"), ("bank:6222021234567890123", None, "C"),
                           ("sec_holder:SSE:A123456789", None, "C"), ("sec_holder:0123456789", None, "C"),
                           ("sec_fund:澄观证券:1000123456", None, "N"),
                           ("crypto:evm:0x1320d9fe3d3370af662c0de582a68467dfe92091", None, "A"),
                           # 已带标记的值继续接受
                           ("bank:9900123456789012345", None, "B"), ("sec_holder:SSE:A000000000", None, "B")],
                          [("iban:DE89370400440532013001", None), ("iban:" + _IBAN_DE_SHORT, None), ("iban:" + _IBAN_ZZ, None),
                           ("bank:12345", None), ("sec_holder:SSE:A12345", None), ("sec_fund:某某证券:1000123456", None),
                           ("crypto:evm:0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045", None)]),
    # ---- 漏洞、事件与合规
    "vulnerability": ([("CVE-2021-44228", None, "C"), ("CNVD-2021-67830", None, "C"), ("CNNVD-202112-1234", None, "C"),
                       ("MS17-010", None, "C"), ("RHSA-2021:5137", None, "C"), ("USN-5189-1", None, "C"),
                       ("GHSA-jfh8-c2jp-5v3q", None, "C"),
                       # 已带标记的值继续接受
                       ("CVE-2099-12345", None, "B"), ("CNVD-2099-12345", None, "B"), ("CNNVD-209901-123", None, "B"),
                       ("ZH-SA-2026-001", None, "B")],
                      [("CVE-1850-1234", None), ("CVE-2031-1234", None), ("CNVD-2001-123", None),
                       ("CNNVD-202113-123", None), ("MS-SA-2026-001", None), ("HELLO-2021-1", None)]),
    "reported_issue": ([("登录接口存在 SQL 注入（渗透报告 3.2 节）", None, "N"), ("三级系统缺少日志审计（等保不符合项）", None, "N"),
                        ("存在 CVE-2021-44228 漏洞", None, "N"), ("LCB-VUL-2023-001 越权访问", None, "N"),
                        ("LCB-VUL-2024-012 核心系统存在弱口令", None, "N"),
                        # 已带标记的值继续接受
                        ("LCB-VUL-2099-001 核心系统存在弱口令", None, "B")],
                       [("存在 CVE-2031-1234 漏洞", None), ("LCB-VUL-1899-001 越权访问", None),
                        ("XYZ-VUL-2023-001 越权访问", None), ("腾讯云存在越权访问", None)]),
    "threat_entity": ([("threat_actor:APT-TEST-0001", None, "N"), ("attack_tool:冰蝎", None, "N"),
                       ("malware_family:示例勒索家族", None, "N")],
                      [("threat_actor:APT28", None), ("threat_actor:APT41", None), ("海莲花", None)]),
    "filing_number": ([("icp:沪ICP备12345678号", None, "C"), ("icp:京ICP备2020038297号-1", None, "C"),
                       ("icp:沪ICP证030173号", None, "C"), ("沪ICP备2021012345号-2", None, "C"),
                       ("psb:沪公网安备31010412345678号", None, "C"), ("softcopyright:2021SR0123456", None, "C"),
                       ("mlps:31010412345-22001", None, "C"), ("telecom_license:B2-20190123", None, "C"),
                       ("org_code:%s-%s" % (_ORG8, _ORG_OK), None, "C"), ("biz_reg_no:310000000123456", None, "C"),
                       ("crypto_product:GM002012345678", None, "C"),
                       # 已带标记的值继续接受
                       ("icp:沪ICP备2099000012号-1", None, "B"), ("icp:沪ICP备00000012号", None, "B"),
                       ("psb:沪公网安备00000000000012号", None, "B"), ("telecom_license:B2-00000012", None, "B"),
                       ("softcopyright:2099SR0123456", None, "B"), ("mlps:00000000000-00001", None, "B"),
                       ("沪ICP备2099000012号-1", None, "B")],
                      [("icp:ICP备12345678号", None), ("icp:沪ICP备99345678号", None), ("icp:沪ICP备2030012345号", None),
                       ("psb:沪公网安备44010412345678号", None), ("psb:沪公网安备3101041234567号", None),
                       ("softcopyright:2031SR0123456", None), ("telecom_license:B2-19990123", None), ("mlps:123456", None),
                       ("org_code:%s-%s" % (_ORG8, _ORG_BAD), None), ("biz_reg_no:12345", None), ("foo:12345", None)]),
}

# 登记为「无额外检查」的类型：旧语料没有对它们做过检查，要保持旧结果不变，因此无法构造会被拒绝的反例
NO_EXTRA_REASON = {
    "business_system": "名称虚构，无结构可校验；旧语料 199 个值保持不变",
    "credential": "口令、令牌是随机虚构值，无结构可校验；旧语料 1811 个值保持不变",
    "connection_string": "连接串里的主机由 url / host 类埋设值另行检查；旧语料保持不变",
    "password_hash": "口令哈希是现场计算的摘要，无保留段可校验；旧语料保持不变",
    "person": "姓名取自虚构姓名池，无结构可校验；旧语料 1969 个值保持不变",
    "department": "通用部门名无实指，必须挂靠虚构单位；旧语料保持不变",
}


# ---------------------------------------------------------------------------
# 运行
# ---------------------------------------------------------------------------

def _run(verbose: bool) -> int:
    fails: List[str] = []
    passed = 0

    def ok(cond: bool, what: str) -> None:
        nonlocal passed
        if cond:
            passed += 1
        else:
            fails.append(what)
            print("FAIL " + what)

    # 1. 登记表与类型清单
    ok(V.registry_problem() is None, "登记表与 ALL_ENTITY_TYPES 一致：%s" % V.registry_problem())
    ok(len(ALL_ENTITY_TYPES) == 62 and len(set(ALL_ENTITY_TYPES)) == 62, "ALL_ENTITY_TYPES 是 62 个不重复的类型")
    ok(set(CASES) == set(ALL_ENTITY_TYPES), "用例覆盖全部类型：缺 %s，多 %s" % (
        sorted(set(ALL_ENTITY_TYPES) - set(CASES)), sorted(set(CASES) - set(ALL_ENTITY_TYPES))))
    ok(set(NO_EXTRA_REASON) == set(V.NO_EXTRA_CHECK_TYPES), "「无额外检查」类型与说明一致：%s vs %s" % (
        sorted(V.NO_EXTRA_CHECK_TYPES), sorted(NO_EXTRA_REASON)))
    ok(tuple(ENTITY_TYPES) == tuple(CORE_ENTITY_TYPES) and len(CORE_ENTITY_TYPES) == 22
       and set(CORE_ENTITY_TYPES) <= set(ALL_ENTITY_TYPES), "ENTITY_TYPES 仍是原有 22 个核心类型")
    ok(list(CONV["entity_types"]) == list(ALL_ENTITY_TYPES), "CONV['entity_types'] 是 ALL_ENTITY_TYPES")
    p, g = V.check_entity("alien_type", "x")
    ok(p is not None and g == "", "没有登记的类型一律拒绝（默认拒绝）")

    # 2. 逐类型的通过与拒绝
    for t in ALL_ENTITY_TYPES:
        good, bad = CASES.get(t, ([], []))
        ok(len(good) >= 2, "%s：至少 2 个应通过的值（实际 %d）" % (t, len(good)))
        if t in NO_EXTRA_REASON:
            ok(not bad, "%s：登记为无额外检查，不应有反例" % t)
        else:
            ok(len(bad) >= 1, "%s：至少 1 个应拒绝的值（实际 %d）" % (t, len(bad)))
        for value, norm, grade in good:
            prob, got = V.check_entity(t, value, norm)
            ok(prob is None and got == grade, "%s 应通过且级别 %s：%r%s → %s" % (
                t, grade, value[:60], (" / normalized=%r" % norm) if norm else "", prob or got))
            if verbose and prob is None:
                print("  通过 %-18s %-3s %r" % (t, got, value[:70]))
        for value, norm in bad:
            prob, got = V.check_entity(t, value, norm)
            ok(prob is not None and got == "", "%s 应拒绝：%r%s" % (t, value[:60], (" / normalized=%r" % norm) if norm else ""))
            if verbose and prob:
                print("  拒绝 %-18s %r | %s" % (t, value[:50], prob[:70]))

    # 3. 深链 scheme 与保留后缀
    for sch in ("weixin", "wechat", "alipays", "alipay", "mqq", "mqqapi", "mqqwpa", "sinaweibo", "weibo", "dingtalk",
                "feishu", "lark", "snssdk1128", "taobao", "tbopen", "openapp.jdmobile", "imeituan", "baiduboxapp", "kwai",
                "xhsdiscover", "bilibili", "douyin"):
        prob, _g = V.check_entity("url", "%s://dl/open?x=1" % sch)
        ok(prob is not None, "真实应用深链 %s:// 必须拒绝" % sch)
    for sch in ("http", "https", "ftp", "ftps", "sftp", "ssh", "git", "rtsp", "rtmp", "rtmps", "srt", "ldap", "ldaps", "smb",
                "nfs", "mysql", "postgresql", "mongodb", "redis", "amqp", "wss", "opc.tcp"):
        prob, _g = V.check_entity("url", "%s://192.0.2.10:1234/x" % sch)
        ok(prob is None, "标准协议 %s:// 不受 scheme 限制：%s" % (sch, prob))
    for u in ("jdbc:mysql://10.12.3.5:3306/core_db", "file:///\\\\fs01.lanchuan-bank.example\\share\\a.xlsx",
              "mailto:ops@lanchuan-bank.example", "tel:+8657188888888"):
        prob, _g = V.check_entity("url", u)
        ok(prob is None, "标准协议 URL 放行：%s → %s" % (u, prob))
    for u in ("jdbc:mysql://db.vendor.com:3306/x", "mailto:a@gmail.com"):
        prob, _g = V.check_entity("url", u)
        ok(prob is not None, "标准协议但主机不是保留域名，仍拒绝：%s" % u)
    for ind, o in INDUSTRIES.items():
        pin = o["domain"].split(".")[0].split("-")[0]
        prob, g = V.check_entity("url", "%sapp://home?x=1" % pin)
        ok(prob is None and g == "N", "%s 的深链 %sapp:// 放行（N 级）：%s" % (ind, pin, prob))
    for suf in ("example", "example.com", "example.net", "example.org", "test", "invalid", "localhost", "internal",
                "local", "home.arpa"):
        ok(ids.domain_allowed("a.b." + suf) and ids.domain_allowed(suf) and ids.domain_allowed("*." + suf),
           "保留后缀 .%s 被 domain_allowed 接受" % suf)
        ok(V.check_entity("domain", "svc." + suf)[0] is None and V.check_entity("url", "https://svc.%s/x" % suf)[0] is None,
           "保留后缀 .%s 在 domain 与 url 检查中放行" % suf)
    for d in ("svc.internal.com", "svc.local.net", "home.arpa.cn", "evil-example.com", "internal.evil.cn"):
        ok(not ids.domain_allowed(d), "非保留域名 %s 拒绝" % d)

    # 4. 分级声明（fictional_grade）与 normalized 的取用
    prob, g = V.check_entity("app_id", "wx7e57a1b2c3d4e5f6", "wechat:wx7e57a1b2c3d4e5f6")
    ok(prob is None and g == "C", "app_id 带 normalized：按规范值检查，级别 C")
    prob, _g = V.check_entity("app_id", "wx7e57a1b2c3d4e5f6", "wechat:wxZZ0123456789abcd")
    ok(prob is not None, "app_id 带 normalized 时以规范值为准（value 合规也不能掩盖规范值不合规）")
    prob, g = V.check_entity("app_id", "wxd930ea5d5a258f4f")
    ok(prob is None and g == "A", "官方文档示例 AppID 通过，级别 A（官方示例值）")
    # D28：真实格式的值与带标记的值并存，校验位错、格式无效仍拒绝
    for t, real, marked in (("mobile_device_id", "imei:490154203237518", "imei:" + _IMEI),
                            ("vulnerability", "CVE-2021-44228", "CVE-2099-12345"),
                            ("vehicle_id", "vin:1HGCM82633A004352", "vin:0ZZ123453TA000001"),
                            ("id_card", _ID_LEGACY, _ID99), ("uscc", _USCC_LEGACY, _USCC_B)):
        (p1, g1), (p2, g2) = V.check_entity(t, real), V.check_entity(t, marked)
        ok(p1 is None and p2 is None and g1 == "C" and g2 in ("B", "C"),
           "%s：真实格式（C）与带标记的值（B）都通过：%s %s / %s %s" % (t, p1, g1, p2, g2))
    prob, _g = V.check_entity("service", "192.0.2.10", "192.0.2.10:443/tcp")
    ok(prob is None, "service：value 只是主机，规范值给出完整的 主机:端口/协议")

    # 5. 阶段、画像
    ok(set(ENTITY_PHASE) == set(ALL_ENTITY_TYPES) and set(ENTITY_PHASE.values()) == {"M1", "M2", "M3+"},
       "ENTITY_PHASE 覆盖全部类型，取值为 M1 / M2 / M3+")
    ok(all(ENTITY_PHASE[t] == "M1" for t in CORE_ENTITY_TYPES), "22 个核心类型都是 M1")
    ok(len(M1_NEW_TYPES) == 9 and all(ENTITY_PHASE[t] == "M1" and t not in CORE_ENTITY_TYPES for t in M1_NEW_TYPES)
       and sum(1 for t in ALL_ENTITY_TYPES if ENTITY_PHASE[t] == "M1") == 31, "M1_NEW_TYPES 是 9 个 M1 新类型（M1 共 31 个）")
    ok(set(PROFILE_ENTITY_TYPES) == set(INDUSTRIES), "PROFILE_ENTITY_TYPES 的键是 12 个行业目录名")
    for ind, ts in PROFILE_ENTITY_TYPES.items():
        ok(len(ts) == len(set(ts)) and set(ts) <= set(ALL_ENTITY_TYPES) - set(CORE_ENTITY_TYPES)
           and all(ENTITY_PHASE[t] != "M3+" for t in ts), "%s 的画像类型都是新类型、无重复、不含 M3+" % ind)
    ok(set(NAMESPACE_PREFIXES) <= set(ALL_ENTITY_TYPES), "NAMESPACE_PREFIXES 的键都是实体类型")

    # 5b. 取值函数的可选参数：ids.person_name(rng, sex=)
    def _old_person_name(r: random.Random) -> str:      # 加 sex 参数之前的写法，默认输出必须与它逐字相同
        n = r.choice((1, 2, 2))
        return r.choice(ids.SURNAMES) + "".join(r.choice(ids.GIVEN) for _ in range(n))

    same = True
    for seed in range(300):
        r1, r2 = random.Random(seed), random.Random(seed)
        a = [ids.person_name(r1) for _ in range(5)]
        b = [_old_person_name(r2) for _ in range(5)]
        same = same and a == b and r1.random() == r2.random()
    ok(same, "person_name 不传 sex 时与旧写法逐字相同，之后的随机序列也相同（300 个种子）")
    male, female, neutral = set(ids.GIVEN_MALE), set(ids.GIVEN_FEMALE), set(ids.GIVEN_NEUTRAL)
    ok(not (male & female) and not (male & neutral) and not (female & neutral), "男、女、中性三个字池两两无交集")
    for sex, pool, other in (("男", male, female), ("女", female, male)):
        r = random.Random("entity_check/person_name/" + sex)
        names = [ids.person_name(r, sex=sex) for _ in range(1000)]
        bad = [x for x in names if x[-1] not in pool or any(ch in other for ch in x[1:])]
        ok(not bad, "person_name(sex=%r)：名的末字取本性别字池、不含异性字池的字（1000 个，问题 %s）" % (sex, bad[:3]))
    for alias, want in (("M", "男"), ("m", "男"), (" male ", "男"), ("MALE", "男"), ("F", "女"), ("female", "女"), (" 女 ", "女")):
        ok(ids.person_name(random.Random(7), sex=alias) == ids.person_name(random.Random(7), sex=want),
           "person_name 的 sex=%r 等同于 %r（不区分大小写、去掉两端空白）" % (alias, want))
    for badsex in ("x", "未知", 1, ""):
        try:
            ids.person_name(random.Random(1), sex=badsex)
            raised = False
        except ValueError:
            raised = True
        ok(raised, "person_name 的 sex=%r 不认识时抛 ValueError，不回退成默认" % (badsex,))

    # 6. 与仓库 schema 比对
    schema = Path(__file__).resolve().parents[4] / "schemas" / "ontology.entity.v1.schema.json"
    if not schema.is_file():
        print("SKIP schema 比对：%s 不存在（压缩包中单独使用时正常）" % schema)
    else:
        try:
            et = json.loads(schema.read_text(encoding="utf-8"))["$defs"]["EntityType"]
            vals = list(et.get("enum") or []) or [x["const"] for x in (et.get("oneOf") or et.get("anyOf") or []) if "const" in x]
        except (KeyError, ValueError, TypeError) as e:
            vals = []
            print("FAIL 无法读取 schema 的 EntityType：%s" % e)
            fails.append("schema 读取失败")
        miss, extra = sorted(set(ALL_ENTITY_TYPES) - set(vals)), sorted(set(vals) - set(ALL_ENTITY_TYPES))
        ok(not miss and not extra and len(vals) == len(set(vals)),
           "schemas/ontology.entity.v1.schema.json 的 EntityType 与 ALL_ENTITY_TYPES 一致（schema %d 个；缺 %s；多 %s）"
           % (len(vals), miss, extra))
        if verbose:
            print("  schema EntityType %d 个" % len(vals))

    print()
    print("entity_check：62 个类型，%d 项通过，%d 项失败 → %s" % (passed, len(fails), "全部通过" if not fails else "有失败"))
    return 1 if fails else 0


def main(argv=None) -> int:
    argv = list(sys.argv[1:] if argv is None else argv)
    try:
        sys.stdout.reconfigure(encoding="utf-8")  # type: ignore[attr-defined]
    except Exception:  # noqa: BLE001
        pass
    return _run("-v" in argv or "--verbose" in argv)


if __name__ == "__main__":
    sys.exit(main())
