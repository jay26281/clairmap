"""源代码与脚本、rst / adoc / 无扩展名文本、TOML、第二份日志、7z（纯 Python）自测样本。

背景为虚构单位"澜川商业银行"（lanchuan-bank.example）。每个文件埋设凭据或内网信息，并在 manifest 中登记。
"""
from __future__ import annotations

import random

from .. import archive as A
from .. import textfmt as T
from ..manifest import planted as P

DOM = "lanchuan-bank.example"
CRED = ["plaintext_credential"]


def _src(mb, path, lang, code, scenario, planted, risks=CRED, features=()):
    mb.add(path, T.write_source(code, lang), format=lang, scenario=scenario, planted=planted, risks=list(risks),
           features=list(features))


def run(mb, rng: random.Random) -> None:
    db = "10.12.5.21"
    # ---------------- 源代码 ----------------
    _src(mb, "src/java/CoreDbConfig.java", "java", '''package cn.lanchuan.core.config;

/** 核心账务库连接配置（外包团队临时写死，待改造） */
public class CoreDbConfig {
    public static final String URL = "jdbc:oracle:thin:@%s:1521/COREDB";
    public static final String USER = "core_app";
    public static final String PASSWORD = "Core#Jdbc2026";
}''' % db, "核心账务系统 Java 配置类，数据库口令硬编码在常量中",
         [P("connection_string", "jdbc:oracle:thin:@%s:1521/COREDB" % db, "URL 常量"),
          P("account", "core_app", "USER 常量"), P("credential", "Core#Jdbc2026", "PASSWORD 常量")])
    _src(mb, "src/python/sync_ledger.py", "py", '''"""每日总账同步脚本（运维值班使用）"""
import pymysql

DB = dict(host="10.12.5.33", port=3306, user="ledger_sync", password="Ledger@Sync26", database="ledger")

def main():
    conn = pymysql.connect(**DB)
    print("同步完成", conn)

if __name__ == "__main__":
    main()''', "总账同步 Python 脚本，连接参数含明文口令",
         [P("ip", "10.12.5.33", "DB 字典 host"), P("credential", "Ledger@Sync26", "DB 字典 password")])
    _src(mb, "src/web/api.js", "js", '''// 柜面前端调用后台接口的配置
export const API_BASE = "https://teller-api.%s/v1";
export const APP_TOKEN = "lcb_tk_7f3a9c2e8d4b1f60a5e2";
''' % DOM, "柜面前端 JS 配置，接口令牌写在代码里",
         [P("url", "https://teller-api.%s/v1" % DOM, "API_BASE"), P("access_key", "lcb_tk_7f3a9c2e8d4b1f60a5e2", "APP_TOKEN")])
    _src(mb, "src/web/client.ts", "ts", '''// 手机银行 BFF 客户端
const redisUrl: string = "redis://:Mb#Redis2026@10.12.6.15:6379/0";
export function cacheUrl(): string { return redisUrl; }
''', "手机银行 TypeScript 客户端，Redis 连接串含口令",
         [P("connection_string", "redis://:Mb#Redis2026@10.12.6.15:6379/0", "redisUrl"),
          P("credential", "Mb#Redis2026", "连接串中的口令")])
    _src(mb, "src/gateway/main.go", "go", '''package main

import "fmt"

// 支付网关对接参数
const (
	merchantID = "LCB-PAY-0091"
	signKey    = "PaySignKey#2026Lc"
	upstream   = "10.12.7.40:8443"
)

func main() { fmt.Println(merchantID, upstream) }''', "支付网关 Go 程序，签名密钥写在常量中",
         [P("credential", "PaySignKey#2026Lc", "signKey 常量"), P("ip", "10.12.7.40", "upstream 常量")])
    _src(mb, "src/atm/atm_ctrl.c", "c", '''#include <stdio.h>
/* ATM 控制程序：远程维护口令（厂商默认，未修改） */
static const char *MAINT_USER = "atmadmin";
static const char *MAINT_PASS = "admin123";
int main(void) { printf("%s\\n", MAINT_USER); return 0; }''', "ATM 控制程序 C 源码，远程维护账号使用厂商默认口令",
         [P("account", "atmadmin", "MAINT_USER"), P("credential", "admin123", "MAINT_PASS")],
         ["plaintext_credential", "default_or_weak_password"])
    _src(mb, "src/atm/crypto_box.cpp", "cpp", '''// 加密机调用封装
#include <string>
const std::string HSM_HOST = "10.12.8.11";
const std::string HSM_PIN  = "Hsm#Pin2026";
''', "加密机调用 C++ 封装，HSM 口令写在源码中",
         [P("ip", "10.12.8.11", "HSM_HOST"), P("credential", "Hsm#Pin2026", "HSM_PIN")])
    _src(mb, "src/atm/config.h", "h", '''#ifndef LCB_CONFIG_H
#define LCB_CONFIG_H
#define FTP_SERVER "10.12.8.20"
#define FTP_USER   "atmlog"
#define FTP_PASS   "AtmLog#Ftp26"
#endif''', "ATM 日志上传头文件，FTP 账号口令以宏定义",
         [P("ip", "10.12.8.20", "FTP_SERVER"), P("credential", "AtmLog#Ftp26", "FTP_PASS")])
    _src(mb, "src/teller/Settings.cs", "cs", '''namespace Lanchuan.Teller
{
    // 柜面系统数据库设置
    public static class Settings
    {
        public const string ConnStr = "Server=10.12.5.50;Database=Teller;User Id=sa;Password=Sa#Teller2026;";
    }
}''', "柜面 C# 设置类，使用 sa 高权限账号连接数据库",
         [P("connection_string", "Server=10.12.5.50;Database=Teller;User Id=sa;Password=Sa#Teller2026;", "ConnStr"),
          P("account", "sa", "连接串 User Id")], ["plaintext_credential", "privileged_account_exposure"])
    _src(mb, "src/portal/config.php", "php", '''$db_host = "10.12.5.60";
$db_user = "portal";
$db_pass = "Portal#Php26";
$smtp_pass = "Portal#Php26";
''', "官网门户 PHP 配置，数据库与 SMTP 用同一口令",
         [P("credential", "Portal#Php26", "$db_pass 与 $smtp_pass"), P("ip", "10.12.5.60", "$db_host")])
    _src(mb, "src/ops/backup.rb", "rb", '''# 夜间备份任务
require "net/ssh"
Net::SSH.start("10.12.9.5", "backup", password: "Bak#Ruby2026") do |ssh|
  ssh.exec!("tar czf /data/backup.tgz /data/core")
end''', "夜间备份 Ruby 脚本，SSH 口令明文",
         [P("ip", "10.12.9.5", "Net::SSH.start 主机"), P("credential", "Bak#Ruby2026", "password 参数")])
    _src(mb, "src/risk/src/main.rs", "rs", '''// 风控引擎 Kafka 接入
const KAFKA: &str = "10.12.6.30:9092";
const SASL_USER: &str = "risk_engine";
const SASL_PASS: &str = "Risk#Kafka26";
fn main() { println!("{}", KAFKA); }''', "风控引擎 Rust 程序，Kafka SASL 口令写死",
         [P("account", "risk_engine", "SASL_USER"), P("credential", "Risk#Kafka26", "SASL_PASS")])
    _src(mb, "src/mobile/ApiKeys.kt", "kt", '''package cn.lanchuan.mbank

object ApiKeys {
    // 地图服务与推送服务密钥
    const val PUSH_SECRET = "pushSecret_Lc_8e1d44a90b2c"
    const val API_HOST = "https://mapi.%s"
}''' % DOM, "手机银行 Kotlin 常量，推送服务密钥打包进 App",
         [P("access_key", "pushSecret_Lc_8e1d44a90b2c", "PUSH_SECRET"), P("url", "https://mapi.%s" % DOM, "API_HOST")])
    _src(mb, "src/web/Login.vue", "vue", '''<template>
  <div class="login">柜员登录</div>
</template>
<script>
export default {
  data() { return { testUser: "teller01", testPass: "Teller@123" }; }
};
</script>''', "柜员登录页 Vue 组件，测试账号口令遗留在组件数据中",
         [P("account", "teller01", "data().testUser"), P("credential", "Teller@123", "data().testPass")],
         ["plaintext_credential", "default_or_weak_password"])
    _src(mb, "src/web/AdminPanel.jsx", "jsx", '''export default function AdminPanel() {
  const adminKey = "adm_9f2c71e04b8d36a5";
  return <div data-key={adminKey}>后台管理</div>;
}''', "后台管理 React 组件，管理密钥写在前端代码",
         [P("access_key", "adm_9f2c71e04b8d36a5", "adminKey")])
    _src(mb, "src/web/Report.tsx", "tsx", '''export const REPORT_DB = "postgresql://report:Rpt#Pg2026@10.12.5.70:5432/report";
export function Report() { return <div>报表</div>; }
''', "报表页 TSX 组件，PostgreSQL 连接串含口令",
         [P("connection_string", "postgresql://report:Rpt#Pg2026@10.12.5.70:5432/report", "REPORT_DB")])
    _src(mb, "scripts/deploy.sh", "sh", '''set -e
export DB_PASS='Deploy#Sh2026'
mysql -h 10.12.5.33 -u deployer -p"$DB_PASS" < schema.sql
''', "发布脚本，数据库口令以环境变量写在脚本中",
         [P("credential", "Deploy#Sh2026", "export DB_PASS"), P("account", "deployer", "mysql -u")])
    _src(mb, "scripts/AddLocalAdmin.ps1", "ps1", '''# 给柜面终端添加本地管理员
$pw = ConvertTo-SecureString "Win#Local2026" -AsPlainText -Force
New-LocalUser -Name "lcbadmin" -Password $pw
Add-LocalGroupMember -Group "Administrators" -Member "lcbadmin"''', "柜面终端初始化 PowerShell 脚本，本地管理员口令明文",
         [P("credential", "Win#Local2026", "ConvertTo-SecureString 参数"), P("account", "lcbadmin", "New-LocalUser")],
         ["plaintext_credential", "privileged_account_exposure"])
    _src(mb, "scripts/map_share.bat", "bat", '''net use Z: \\\\10.12.9.8\\share /user:LCB\\filesvc File#Svc2026
echo 映射完成''', "映射文件共享的批处理，域账号口令写在命令行",
         [P("credential", "File#Svc2026", "net use 命令"), P("url", "\\\\10.12.9.8\\share", "共享路径")],
         features=["unc_path"])
    _src(mb, "scripts/reset_pin.cmd", "cmd", '''set PINPAD_HOST=10.12.8.31
set PINPAD_PASS=Pin#Pad2026
pinpadtool.exe /host %PINPAD_HOST% /pass %PINPAD_PASS%''', "密码键盘维护命令脚本，维护口令以变量保存",
         [P("ip", "10.12.8.31", "PINPAD_HOST"), P("credential", "Pin#Pad2026", "PINPAD_PASS")])
    _src(mb, "scripts/odbc_check.vbs", "vbs", '''Dim conn
Set conn = CreateObject("ADODB.Connection")
conn.Open "Driver={SQL Server};Server=10.12.5.50;Uid=report_ro;Pwd=Ro#Vbs2026;"
WScript.Echo "ok"''', "报表连通性检查 VBScript，ODBC 连接串含口令",
         [P("connection_string", "Driver={SQL Server};Server=10.12.5.50;Uid=report_ro;Pwd=Ro#Vbs2026;", "conn.Open 参数")])

    # ---------------- rst / adoc / 无扩展名 / TOML ----------------
    mb.add("docs/运维手册.rst", T.write_rst([
        ("h2", "一、核心库"), "核心库主机见下表，口令每季度更换。",
        ("table", ["主机", "账号", "口令"], [[db, "sysdba", "Sys#Rst2026"]]),
        ("h2", "二、应急联系人"), ("ul", ["值班：王磊 13900001234"]),
    ], title="核心系统运维手册"), format="rst", scenario="Sphinx 写的核心系统运维手册，表格中列出数据库账号口令",
        planted=[P("credential", "Sys#Rst2026", "一、核心库 表格第 1 行"), P("account", "sysdba", "同上"),
                 P("ip", db, "同上"), P("phone", "13900001234", "二、应急联系人")],
        risks=["plaintext_credential", "privileged_account_exposure"])
    mb.add("docs/接口说明.adoc", T.write_adoc([
        ("h2", "测试环境"), "测试环境与生产共用一套签名密钥。",
        ("table", ["参数", "值"], [["网关", "https://openapi.%s" % DOM], ["AppSecret", "OpenApi#Sec2026"]]),
    ], title="开放平台接口说明", author="陈静"), format="adoc", scenario="开放平台 AsciiDoc 接口说明，附签名密钥",
        planted=[P("credential", "OpenApi#Sec2026", "测试环境 表格 AppSecret"),
                 P("url", "https://openapi.%s" % DOM, "测试环境 表格 网关")], risks=CRED)
    mb.add("docs/hosts", T.write_noext("10.12.0.1   core-sw01\n%s  coredb01\n10.12.9.8   fs01\n" % db),
           format="noext", scenario="运维终端 hosts 文件（无扩展名），暴露内部主机清单",
           planted=[P("ip", "10.12.0.1", "第 2 行"), P("host", "coredb01", "第 3 行")],
           risks=[])      # 主机清单不属于 GRF-002 的 7 种风险，作为反例保留
    mb.add("config/risk-engine.toml", T.write_toml({
        "service": {"name": "risk-engine", "env": "prod"},
        "database": {"host": "10.12.5.80", "user": "risk", "password": "Risk#Toml2026"},
        "kafka": {"brokers": ["10.12.6.30:9092"], "sasl_password": "Risk#Kafka26"},
    }), format="toml", scenario="风控引擎 TOML 配置，数据库与 Kafka 口令明文；Kafka 口令与 Rust 源码中相同",
        planted=[P("credential", "Risk#Toml2026", "database.password"),
                 P("credential", "Risk#Kafka26", "kafka.sasl_password", "与 src/risk/src/main.rs 中的口令相同")],
        risks=["plaintext_credential", "password_reuse"], features=["key_path_config"])

    # ---------------- 第二份日志（主要格式"日志"需要多个场景） ----------------
    import datetime as _dt
    t0 = _dt.datetime(2024, 5, 20, 9, 30, 0)
    recs = [(t0 + _dt.timedelta(seconds=7 * i), "INFO" if i != 1 else "WARN", "auth", m) for i, m in enumerate([
        "user=teller01 login ok from 10.12.20.31",
        "user=admin login failed password=Admin@2024 from 10.12.20.45",
        "reset password for user=zhangwei new_password=Lc@Reset01",
    ])]
    mb.add("logs/teller-auth.log", T.write_log(recs, fmt="{ts} {level} [{source}] {message}"), format="log",
           scenario="柜面认证服务日志，登录失败与改密事件把口令写进了日志",
           planted=[P("credential", "Admin@2024", "第 3 行 password="), P("credential", "Lc@Reset01", "第 4 行"),
                    P("ip", "10.12.20.45", "第 3 行")], risks=["plaintext_credential", "default_or_weak_password"])

    # ---------------- 7z（纯 Python LZMA2） ----------------
    ents = [A.entry("核心库/db.properties", "jdbc.url=jdbc:mysql://%s:3306/core\njdbc.password=Core7z#2026\n" % db),
            A.entry("网络/核心交换机.cfg", "sysname LCB-CORE-SW01\nsnmp-agent community read Lc7zSnmp\n"),
            A.entry("README.txt", "【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA\n配置备份 2024-05-20\n")]
    mb.add("archive/config_backup.7z", A.seven_zip_py(ents), format="7z",
           scenario="运维配置备份 7z 包（LZMA2），内含数据库与交换机配置",
           planted=[P("credential", "Core7z#2026", "成员 核心库/db.properties"),
                    P("credential", "Lc7zSnmp", "成员 网络/核心交换机.cfg SNMP 团体字")], risks=CRED)
    mb.add("archive/logs_copy.7z", A.seven_zip_py([A.entry("auth.log", "admin password=Admin@2024\nTEST SAMPLE - FICTIONAL DATA\n")],
                                                  method="copy"), format="7z",
           scenario="不压缩（Copy）方式打包的日志 7z，口令与认证日志相同",
           planted=[P("credential", "Admin@2024", "成员 auth.log", "与 logs/teller-auth.log 中的口令相同")],
           risks=["plaintext_credential", "password_reuse"])

    # ---------------- 多行表头 + 扩展名伪装（ir.md §2 format 不符、§3 多行表头） ----------------
    from ..ooxml.xlsx import XlsxBuilder
    from ..common import TEST_MARKER_LINE
    b = XlsxBuilder()
    rows = [["网点", "存款余额（万元）", None, "贷款余额（万元）", None, "客户经理", "联系电话"],
            [None, "对公", "个人", "对公", "个人", None, None]]
    staff = [("城东支行", "陈立", "13700000101"), ("城西支行", "林晓", "13700000102"),
             ("高新支行", "何敏", "13700000103"), ("滨江支行", "郑洁", "13700000104"),
             ("港口支行", "许航", "13700000105"), ("新城支行", "赵宁", "13700000106"),
             ("北湖支行", "孙悦", "13700000107"), ("南门支行", "周凯", "13700000108"),
             ("临港支行", "吴倩", "13700000109"), ("开发区支行", "冯涛", "13700000110"),
             ("江北支行", "蒋琳", "13700000111"), ("东湖支行", "韩旭", "13700000112")]
    for i, (br, mgr, tel) in enumerate(staff):
        rows.append([br, 12000 + 731 * i, 8800 + 517 * i, 9300 + 283 * i, 4100 + 199 * i, mgr, tel])
    rows.append([TEST_MARKER_LINE, None, None, None, None, None, None])
    b.add_sheet("网点经营", rows, merges=["A1:A2", "B1:C1", "D1:E1", "F1:F2", "G1:G2"])
    b.properties(title="2024 年 5 月网点经营快报", creator="计划财务部", company="澜川商业银行股份有限公司")
    art = b.build()
    pl = []
    for br, mgr, tel in staff[:3]:
        pl += [P("person", mgr, "%s 行 客户经理" % br), P("phone", tel, "%s 行 联系电话" % br)]
    mb.add("report/网点经营快报_2024-05.pdf", art, format="xlsx",
           scenario="计划财务部把 Excel 快报改成 .pdf 扩展名发到群里，两行表头含合并单元格，并列出 12 家网点客户经理的手机号",
           features=["extension_mismatch", "multi_row_header", "merged_cells"],
           planted=pl, risks=["bulk_pii_exposure"])
