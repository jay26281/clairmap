"""archive 模块自测：zip、嵌套 zip、GBK 名 zip、ZipCrypto zip、tar、tar.gz、tgz、gz、bz2、xz、rar（存储方式），
以及（可用时）bsdtar 版 7z。"""
from __future__ import annotations

import datetime as _dt
import random
import sys

from ..common import TEST_MARKER_LINE
from ..manifest import ManifestBuilder, planted
from .. import archive as A

DT = _dt.datetime(2024, 5, 20, 9, 30, 0)
ZIP_PASSWORD = "Zip#Pass2024"


def _readme(extra: str = "") -> str:
    return TEST_MARKER_LINE + "\r\n本压缩包为虚构测试样本。" + extra + "\r\n"


def _db_ini() -> str:
    return ("; " + TEST_MARKER_LINE + "\r\n[database]\r\nhost = 10.20.30.40\r\nport = 1521\r\n"
            "user = erp_app\r\npassword = Erp!Db2024\r\n"
            "dsn = oracle://erp_app:Erp!Db2024@10.20.30.40:1521/ERPPROD\r\n")


def build(rng: random.Random, include_7z: bool = True) -> dict:
    """生成全部样本，返回 {相对路径: (Artifact, manifest 参数 dict)}。"""
    out = {}
    try:  # 同一代理负责的 mail 模块：在 zip 里放一封 eml
        from .. import mail
        eml = mail.eml(subject="服务器交接说明", sender="张三 <zhangsan@example.com>",
                       to="李四 <lisi@example.com>", dt=DT,
                       text="交接：跳板机 jump01.example.com 管理口令 Jump#2024ab\n")
    except Exception:  # pragma: no cover
        eml = None

    # ---------------- 普通 zip：目录、压缩/存储、条目注释、包注释
    ents = [A.entry("说明.txt", _readme(), compress=False),
            A.entry("config/"),
            A.entry("config/db.ini", _db_ini(), comment="生产库配置（虚构）"),
            A.entry("logs/app.log", ("2024-05-20 09:12:01 INFO login ok user=wangwu\r\n" * 40) +
                    TEST_MARKER_LINE + "\r\n")]
    if eml is not None:
        ents.append(A.entry("mail/交接说明.eml", eml))
    a = A.zip_archive(ents, dt=DT, comment="项目交付包（虚构） " + TEST_MARKER_LINE)
    out["archive/project_bundle.zip"] = (a, dict(
        format="zip", title="项目交付包（目录、注释、存储/压缩混合）",
        features=["ARCHIVE", "COMMENT"], risks=["PASSWORD", "CONNECTION_STRING"],
        planted=[planted("PASSWORD", "Erp!Db2024", location="config/db.ini", entity="PASSWORD"),
                 planted("CONNECTION_STRING", "oracle://erp_app:Erp!Db2024@10.20.30.40:1521/ERPPROD",
                         location="config/db.ini", entity="DATABASE")]
        + ([planted("PASSWORD", "Jump#2024ab", location="mail/交接说明.eml 正文", entity="PASSWORD")]
           if eml is not None else [])))

    # ---------------- 嵌套 zip（3 层）
    inner = [A.entry("密钥/api_key.txt", TEST_MARKER_LINE + "\r\napi_key = sk_test_FAKE4lcbnk0TESTDATA0000\r\n")]
    a = A.nested_zip(inner, depth=3, names=["level2_备份.zip", "level1_归档.zip"],
                     outer_entries=[A.entry("readme.txt", _readme("内含两层嵌套压缩包。"))], dt=DT)
    out["archive/nested.zip"] = (a, dict(
        format="zip", title="三层嵌套压缩包", features=["ARCHIVE", "NESTED_ARCHIVE"], risks=["API_TOKEN"],
        planted=[planted("API_TOKEN", "sk_test_FAKE4lcbnk0TESTDATA0000",
                         location="level1_归档.zip/level2_备份.zip/密钥/api_key.txt", entity="KEY")]))

    # ---------------- GBK 文件名 zip
    ents = [A.entry("员工花名册/", None),
            A.entry("员工花名册/人事部_通讯录.txt", (TEST_MARKER_LINE + "\r\n姓名,手机\r\n赵六,13900139000\r\n"
                                                   "钱七,13700137000\r\n").encode("gb18030")),
            A.entry("财务报表（内部）.csv", ("科目,金额\r\n应收账款,1200000\r\n" + TEST_MARKER_LINE + "\r\n")
                    .encode("gb18030"), comment="中文条目注释")]
    a = A.gbk_zip(ents, dt=DT, comment="GBK filename sample " + "TEST SAMPLE - FICTIONAL DATA")
    out["archive/gbk_names.zip"] = (a, dict(
        format="zip", title="GBK 文件名压缩包（无 UTF-8 标志位）",
        features=["ARCHIVE", "GBK_FILENAME", "ENCODING_GBK", "COMMENT"], risks=["PHONE", "PERSONAL_INFO"],
        planted=[planted("PHONE", "13900139000", location="员工花名册/人事部_通讯录.txt（GBK 内容）", entity="PHONE"),
                 planted("person", "赵六", "员工花名册/人事部_通讯录.txt 第 1 条"),
                 planted("phone", "13700137000", "员工花名册/人事部_通讯录.txt 第 2 条"),
                 planted("person", "钱七", "员工花名册/人事部_通讯录.txt 第 2 条")],
        notes="文件名为 cp936 字节、flag 无 0x800、made-by MS-DOS"))

    # ---------------- ZipCrypto zip
    ents = [A.entry("README_TEST SAMPLE - FICTIONAL DATA.txt", _readme("其余文件已加密，口令见 manifest。"), encrypt=False),
            A.entry("vpn/账号.txt", TEST_MARKER_LINE + "\r\nVPN 账号 lisi_vpn 口令 Vpn#Zip2024\r\n"),
            A.entry("vpn/client.ovpn", "client\r\nremote vpn.example.com 1194\r\n# " + TEST_MARKER_LINE + "\r\n",
                    compress=False)]
    a = A.encrypted_zip(ents, password=ZIP_PASSWORD, rng=rng, dt=DT)
    out["archive/encrypted_zipcrypto.zip"] = (a, dict(
        format="zip", title="ZipCrypto 加密压缩包", features=["ARCHIVE", "ENCRYPTED"],
        risks=["PASSWORD", "VPN_CONFIG"],
        planted=[planted("PASSWORD", "Vpn#Zip2024", location="vpn/账号.txt（加密条目）", entity="PASSWORD")],
        password=ZIP_PASSWORD, notes="PKWARE 传统加密；README 条目未加密"))

    # ---------------- 同一份 bsd 样式目录做 tar 系列
    tents = [A.entry("etc/"), A.entry("etc/app/"),
             A.entry("etc/app/application.properties",
                     "# " + TEST_MARKER_LINE + "\nspring.datasource.url=jdbc:postgresql://10.30.0.8:5432/crm\n"
                     "spring.datasource.password=Crm#Pg2024\n"),
             A.entry("etc/app/说明.txt", _readme())]
    plant_t = [planted("PASSWORD", "Crm#Pg2024", location="etc/app/application.properties", entity="PASSWORD")]
    for rel, fn, kw, fmt, title in (
            ("archive/config_backup.tar", A.tar_archive, {}, "tar", "配置备份 tar"),
            ("archive/config_backup.tar.gz", A.tar_gz, {}, "tar.gz", "配置备份 tar.gz"),
            ("archive/config_backup.tgz", A.tar_gz, {"ext": "tgz", "gzip_filename": "config_backup.tar"}, "tgz",
             "配置备份 tgz（gzip 头带固定文件名）")):
        a = fn(tents, dt=DT, **kw)
        out[rel] = (a, dict(format=fmt, title=title, features=["ARCHIVE"], risks=["PASSWORD", "CONNECTION_STRING"],
                            planted=list(plant_t)))

    # ---------------- 单文件压缩
    sql = ("-- " + TEST_MARKER_LINE + "\nINSERT INTO users(name, phone, pwd) VALUES ('孙八', '13600136000', 'Sun@8888');\n")
    a = A.gzip_file(sql, filename="users_dump.sql", dt=DT)
    out["archive/users_dump.sql.gz"] = (a, dict(
        format="gz", title="数据库导出（gzip 单文件）", features=["ARCHIVE"], risks=["PASSWORD", "PHONE"],
        planted=[planted("PASSWORD", "Sun@8888", location="users_dump.sql", entity="PASSWORD")]))
    log = (TEST_MARKER_LINE + "\n" + "Accepted password for root from 203.0.113.9 port 50122 ssh2\n" * 30 +
           "sudo: pam_unix: password reset to Root#Reset2024\n")
    a = A.bz2_file(log)
    out["archive/auth.log.bz2"] = (a, dict(
        format="bz2", title="认证日志（bzip2 单文件）", features=["ARCHIVE"], risks=["PASSWORD"],
        planted=[planted("PASSWORD", "Root#Reset2024", location="auth.log", entity="PASSWORD")]))
    a = A.xz_file("# " + TEST_MARKER_LINE + "\nsnmp-server community Pr1vComm RW\n")
    out["archive/switch_config.txt.xz"] = (a, dict(
        format="xz", title="交换机配置（xz 单文件）", features=["ARCHIVE"], risks=["SNMP_COMMUNITY"],
        planted=[planted("SNMP_COMMUNITY", "Pr1vComm", location="switch_config.txt", entity="PASSWORD")]))

    # ---------------- RAR 5.0（存储方式，纯 Python；中文成员名、目录条目）
    rents = [A.entry("运维交接/"),
             A.entry("运维交接/堡垒机账号.txt", TEST_MARKER_LINE + "\r\n堡垒机 jump02.example.com 账号 ops_zhao "
                     "口令 Rar#Bastion2024\r\n"),
             A.entry("运维交接/redis.conf", "# " + TEST_MARKER_LINE + "\nbind 10.40.2.7\nrequirepass Redis#Rar2024\n"),
             A.entry("README.txt", _readme("RAR 5.0 存储方式样本。"))]
    a = A.rar_store(rents, dt=DT)
    out["archive/ops_handover.rar"] = (a, dict(
        format="rar", title="运维交接包 RAR 5.0（存储方式、中文成员名）", features=["ARCHIVE"],
        risks=["PASSWORD"],
        planted=[planted("PASSWORD", "Rar#Bastion2024", location="运维交接/堡垒机账号.txt", entity="PASSWORD"),
                 planted("PASSWORD", "Redis#Rar2024", location="运维交接/redis.conf", entity="PASSWORD")]))

    # ---------------- 7z（需要 bsdtar）
    if include_7z:
        try:
            a = A.seven_zip(tents, dt=DT)
        except A.ToolUnavailable as ex:
            # 纯 Python 写入的 7z（archive.seven_zip_py）已由 devfiles 模块覆盖，这里只是缺少 bsdtar 交叉样本
            print("[archive selftest] 本机没有 bsdtar，不生成 bsdtar 版 7z 交叉样本（纯 Python 7z 见 devfiles）：%s"
                  % str(ex).split("。")[0], file=sys.stderr)
        else:
            out["archive/config_backup_bsdtar.7z"] = (a, dict(
                format="7z", title="配置备份 7z（bsdtar 生成）", features=["ARCHIVE"],
                risks=["PASSWORD", "CONNECTION_STRING"], planted=list(plant_t)))
    return out


def run(mb: ManifestBuilder, rng: random.Random) -> None:
    """生成 archive 模块全部样本并登记到 manifest。"""
    for rel, (art, kw) in build(rng).items():
        mb.add(rel, art, **kw)
