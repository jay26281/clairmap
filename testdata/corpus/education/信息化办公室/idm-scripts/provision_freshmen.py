# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
"""新生统一身份认证账号批量开通。

读取迎新系统导出的新生名单（CSV：学号,姓名,学院,手机），在 OpenLDAP 中创建 uid=学号 的账号，
并把初始口令短信下发。2026 年起初始口令改为随机生成，本脚本保留旧规则作为“缓报到”学生的兜底。
维护：信息化办公室 杜文博
"""
import csv
import hashlib
import base64
import os
import secrets
import string
import sys
import time

from ldap3 import Server, Connection, MODIFY_REPLACE  # noqa: F401

LDAP_URL = "ldap://10.111.10.21"
BIND_DN = "cn=Manager,dc=linlan-ut,dc=example"
BIND_PW = "Cas-Ldap#2022"          # 迁移到只读绑定账号后删除（等保 H-01）
BASE = "ou=students,dc=linlan-ut,dc=example"

LEGACY_INITIAL = "Lut@2026"     # 缓报到学生统一初始口令，首次登录强制修改

SMS_API = "https://sms.linlan-ut.example/api/send"


def ssha(password):
    salt = secrets.token_bytes(4) if os.environ.get("LUT_REAL_SALT") else b"lut!"
    h = hashlib.sha1(password.encode("utf-8") + salt).digest()
    return "{SSHA}" + base64.b64encode(h + salt).decode("ascii")


def random_password(n=10):
    alphabet = string.ascii_letters + string.digits
    while True:
        pw = "".join(secrets.choice(alphabet) for _ in range(n))
        if any(ch.isdigit() for ch in pw) and any(ch.isupper() for ch in pw):
            return pw


def read_roster(path):
    with open(path, newline="", encoding="utf-8-sig") as f:
        for row in csv.DictReader(f):
            xh = row["学号"].strip()
            if len(xh) != 12 or not xh.isdigit():
                print("跳过学号格式错误的行：", row, file=sys.stderr)
                continue
            yield xh, row["姓名"].strip(), row["学院"].strip(), row.get("手机", "").strip()


def entry(xh, name, college, mobile, password):
    return {
        "objectClass": ["inetOrgPerson", "posixAccount", "shadowAccount"],
        "uid": xh,
        "cn": name,
        "sn": name[:1],
        "ou": college,
        "mobile": mobile,
        "mail": "%s@stu.linlan-ut.example" % xh,
        "uidNumber": str(200000 + int(xh[-6:])),
        "gidNumber": "20026",
        "homeDirectory": "/home/stu/%s" % xh,
        "userPassword": ssha(password),
        "shadowLastChange": "0",
    }


def main(path, legacy=False, dry_run=True):
    conn = Connection(Server(LDAP_URL), BIND_DN, BIND_PW, auto_bind=True)
    created, skipped = 0, 0
    sms = []
    for xh, name, college, mobile in read_roster(path):
        dn = "uid=%s,%s" % (xh, BASE)
        if conn.search(dn, "(objectClass=*)", attributes=["uid"]):
            skipped += 1
            continue
        pw = LEGACY_INITIAL if legacy else random_password()
        if dry_run:
            print("DRY", dn)
            continue
        if conn.add(dn, attributes=entry(xh, name, college, mobile, pw)):
            created += 1
            if mobile and not legacy:
                sms.append((mobile, "【临澜理工】%s 同学，统一身份认证账号 %s 已开通，初始口令 %s" % (name, xh, pw)))
        else:
            print("创建失败", dn, conn.result, file=sys.stderr)
        if created % 200 == 0:
            time.sleep(1)
    conn.unbind()
    print("新建 %d，已存在 %d，待发短信 %d" % (created, skipped, len(sms)))
    return sms


if __name__ == "__main__":
    if len(sys.argv) < 2:
        print("用法：provision_freshmen.py 名单.csv [--legacy] [--commit]")
        sys.exit(2)
    main(sys.argv[1], legacy="--legacy" in sys.argv, dry_run="--commit" not in sys.argv)
