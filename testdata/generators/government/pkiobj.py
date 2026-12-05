"""证书与密钥对象（每个文件一个确定种子，模块内缓存；g_netops 与 g_crypto 共用同一套，保证链与密钥一致）。"""
from __future__ import annotations

import random
from functools import lru_cache

from fmtkit import crypto
from fmtkit.crypto import make_name

from . import profile as PF
from .profile import DOMAIN, ORG, SYSTEMS, VENDORS

ROOT_CN = "临澜政务内部根CA"
ROOT_MAIL = "ca-admin@" + DOMAIN
HY_CN = "衡印数字认证政务服务CA"
HY_MAIL = "ops@" + VENDORS["hengyin"]["domain"]


def _r(tag: str) -> random.Random:
    return random.Random("government/pki/" + tag)


@lru_cache(maxsize=None)
def root_ca():
    sub = make_name(ROOT_CN, o=ORG, ou="电子政务处", email=ROOT_MAIL)
    return crypto.ca_certificate(_r("root"), subject=sub, days=7300)


@lru_cache(maxsize=None)
def hengyin_ca():
    sub = make_name(HY_CN, o=VENDORS["hengyin"]["name"], ou="政务CA运营部", email=HY_MAIL)
    return crypto.ca_certificate(_r("hengyin"), subject=sub, days=5475)


@lru_cache(maxsize=None)
def zwfw_cert():
    return crypto.server_certificate(
        root_ca(), _r("zwfw"), cn=SYSTEMS["zwfw"]["domain"], o=ORG, ou="政务服务处",
        san=[SYSTEMS["zwfw"]["domain"], "www." + DOMAIN, "api." + DOMAIN, PF.PUBLIC["zwfw"]], days=825)


@lru_cache(maxsize=None)
def ids_cert():
    return crypto.server_certificate(
        root_ca(), _r("ids"), cn=SYSTEMS["ids"]["domain"], o=ORG, ou="电子政务处",
        san=[SYSTEMS["ids"]["domain"], "sso." + DOMAIN], days=825)


@lru_cache(maxsize=None)
def seal_server_cert():
    return crypto.server_certificate(
        hengyin_ca(), _r("seal-server"), cn=SYSTEMS["seal"]["domain"], o=ORG, ou="信息中心",
        san=[SYSTEMS["seal"]["domain"], "signsvr.seal." + DOMAIN], days=730)


@lru_cache(maxsize=None)
def seal_sign_cert():
    return crypto.server_certificate(
        hengyin_ca(), _r("seal-sign"), cn="signsvr.seal." + DOMAIN, o=ORG, ou="信息中心",
        san=["signsvr.seal." + DOMAIN], days=730)


@lru_cache(maxsize=None)
def dzzz_cert():
    return crypto.server_certificate(
        root_ca(), _r("dzzz"), cn=SYSTEMS["dzzz"]["domain"], o=ORG, ou="电子政务处",
        san=[SYSTEMS["dzzz"]["domain"]], days=825)


@lru_cache(maxsize=None)
def bastion_key():
    return crypto.gen_ed25519_key(_r("bastion-ed25519"))


@lru_cache(maxsize=None)
def backup_rsa():
    return crypto.gen_rsa_key(_r("backup-rsa"), bits=2048)


@lru_cache(maxsize=None)
def vendor_key():
    return crypto.gen_ed25519_key(_r("qinghuang-ed25519"))


@lru_cache(maxsize=None)
def host_keys():
    return {h: crypto.gen_ed25519_key(_r("hostkey/" + h)) for h in
            ("sjgx-db01." + DOMAIN, "zwfw-app01." + DOMAIN, "cms-web01." + DOMAIN, "bastion01." + DOMAIN)}
