"""kdbx 模块自测：生成一个 KeePass KDBX 3.1 口令库。"""
from __future__ import annotations

import datetime as _dt
import random

from ..manifest import ManifestBuilder, planted
from .. import kdbx as K

DT = _dt.datetime(2024, 5, 20, 9, 30, 0)
MASTER = "Keepass#Master2024"
ENTRIES = [
    {"title": "OA 办公系统", "username": "zhangsan", "password": "Oa@Zs2024!", "url": "https://oa.example.com",
     "notes": "张三的 OA 账号（虚构）"},
    {"title": "核心交换机 SSH", "username": "admin", "password": "Sw!tch#Core01", "url": "ssh://10.0.0.1",
     "group": "网络设备", "notes": "机房 A 核心交换机", "fields": {"管理网段": "10.0.0.0/24"}},
    {"title": "生产数据库", "username": "sa", "password": "Db$Prod2024", "group": "数据库",
     "url": "mssql://db01.corp.example.com:1433", "protected": {"恢复码": "RC-7788-9911"}},
    {"title": "云平台 API", "username": "AKIAIOSFODNN7EXAMPLE", "password": "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
     "group": "网络设备", "tags": "cloud;api"},
]


def build(rng: random.Random) -> dict:
    """生成样本，返回 {相对路径: (Artifact, manifest 参数 dict)}。"""
    a = K.kdbx(password=MASTER, entries=ENTRIES, rng=rng, dt=DT, rounds=6000,
               database_name="运维口令库（虚构）", root_group="运维")
    return {"kdbx/ops_vault.kdbx": (a, dict(
        format="kdbx", title="KeePass 运维口令库（KDBX 3.1）",
        features=["ENCRYPTED", "CREDENTIAL_STORE"], risks=["PASSWORD", "API_TOKEN"],
        planted=[planted("PASSWORD", "Oa@Zs2024!", location="条目 OA 办公系统 / Password（Salsa20 保护）",
                         entity="PASSWORD"),
                 planted("PASSWORD", "Sw!tch#Core01", location="网络设备/核心交换机 SSH / Password", entity="PASSWORD"),
                 planted("PASSWORD", "Db$Prod2024", location="数据库/生产数据库 / Password", entity="PASSWORD"),
                 planted("API_TOKEN", "AKIAIOSFODNN7EXAMPLE", location="网络设备/云平台 API / UserName",
                         entity="KEY")],
        password=MASTER, notes="AES-256-CBC + AES-KDF(6000 轮) + gzip + Salsa20；用 fmtkit.kdbx.read_kdbx 解密核验"))}


def run(mb: ManifestBuilder, rng: random.Random) -> None:
    """生成 kdbx 样本并登记到 manifest。"""
    for rel, (art, kw) in build(rng).items():
        mb.add(rel, art, **kw)
