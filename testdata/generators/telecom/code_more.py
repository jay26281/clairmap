"""源代码与脚本（下半部分：Ruby、Rust、Kotlin、SQL、Shell、PowerShell、批处理、VBS）。"""
from __future__ import annotations

import hashlib

from fmtkit import ids
from fmtkit import textfmt as T

from ._util import P
from .code import add, fill


def build(c, ctx):
    S = ctx.SYS
    _rb(c, ctx, S)
    _rs(c, ctx, S)
    _kt(c, ctx, S)
    _sql(c, ctx, S)
    _sh(c, ctx, S)
    _ps1(c, ctx, S)
    _bat(c, ctx, S)
    _vbs(c, ctx, S)


# ---------------------------------------------------------------------- Ruby：权威区文件审计
RB = r'''#!/usr/bin/env ruby
# zone_audit.rb —— 对 jiuyu-telecom.example 各权威区做 AXFR，检查过期记录与指向内网的公网记录
# 魏一鸣 2026-07（DNS 故障整改项 5），每周日 03:00 由 cron 执行，结果发到 DNS 组邮箱
require "resolv"
require "net/smtp"
require "open3"
require "ipaddr"
require "time"

MASTER = "@@DNSIP@@"
ZONES = %w[@@DOMAIN@@ mgmt.@@DOMAIN@@ corp.@@DOMAIN@@].freeze
TSIG_NAME = "axfr-audit"
TSIG_SECRET = "@@TSIG@@"
SSH_USER = "@@DNSUSER@@"
SSH_PASS = "@@DNSPASS@@"
PRIVATE = [IPAddr.new("10.0.0.0/8"), IPAddr.new("172.16.0.0/12"), IPAddr.new("192.168.0.0/16")].freeze
MAIL_TO = "dns-team@@@DOMAIN@@"

Record = Struct.new(:name, :ttl, :type, :data)

def axfr(zone)
  cmd = ["dig", "@#{MASTER}", zone, "AXFR", "-y", "hmac-sha256:#{TSIG_NAME}:#{TSIG_SECRET}", "+nocmd", "+nostats"]
  out, err, st = Open3.capture3(*cmd)
  raise "AXFR #{zone} failed: #{err}" unless st.success?
  out.lines.reject { |l| l.start_with?(";") || l.strip.empty? }.map do |l|
    f = l.split(/\s+/, 5)
    Record.new(f[0], f[1].to_i, f[3], f[4].to_s.strip)
  end
end

def private_ip?(s)
  ip = IPAddr.new(s)
  PRIVATE.any? { |n| n.include?(ip) }
rescue IPAddr::InvalidAddressError
  false
end

def check_zone(zone, records)
  issues = []
  records.each do |r|
    case r.type
    when "A"
      if zone == ZONES[0] && private_ip?(r.data)
        issues << "#{r.name} 公网区指向内网地址 #{r.data}"
      end
      issues << "#{r.name} TTL 过短 #{r.ttl}" if r.ttl < 60
    when "CNAME"
      issues << "#{r.name} CNAME 指向外部 #{r.data}" unless r.data.end_with?("#{ZONES[0]}.")
    when "TXT"
      issues << "#{r.name} TXT 含疑似口令" if r.data =~ /pass|pwd|secret/i
    end
  end
  issues
end

def stale_hosts(records)
  names = records.select { |r| r.type == "A" }.map(&:name)
  names.select { |n| n =~ /test|tmp|old|bak/ }
end

def reload_on_master
  cmd = "sshpass -p '#{SSH_PASS}' ssh -o StrictHostKeyChecking=no #{SSH_USER}@#{MASTER} 'sudo rndc reload'"
  system(cmd)
end

def mail(body)
  msg = <<~MAIL
    From: zone-audit@#{ZONES[0]}
    To: #{MAIL_TO}
    Subject: [DNS] 权威区周审计 #{Time.now.strftime('%F')}
    Content-Type: text/plain; charset=UTF-8

    #{body}
  MAIL
  Net::SMTP.start("mail.#{ZONES[0]}", 25) { |s| s.send_message(msg, "zone-audit@#{ZONES[0]}", MAIL_TO) }
end

report = []
ZONES.each do |z|
  recs = axfr(z)
  report << "== #{z}（#{recs.size} 条）"
  check_zone(z, recs).each { |i| report << "  - #{i}" }
  stale = stale_hosts(recs)
  report << "  疑似废弃主机：#{stale.join(', ')}" unless stale.empty?
end
reload_on_master if ARGV.include?("--reload")
total = report.count { |l| l.start_with?("  - ") }
report << ""
report << "共发现问题 #{total} 项；本报告由 zone_audit.rb 自动生成，问题请在 ITSM 提 DNS 变更单处理。"
puts report
mail(report.join("\n")) if ARGV.include?("--mail")
'''


def _rb(c, ctx, S):
    rel = "网络运维中心/dns-tools/zone_audit.rb"
    D = S["dns"]
    tsig = "c2lnLWF4ZnItYXVkaXQtanktMjAyNg=="
    code = fill(RB, DNSIP=D["ip"], DOMAIN=ctx.D, TSIG=tsig, DNSUSER=D["admin"], DNSPASS=D["pw"])
    add(c, rel, "rb", code, "DNS 工程师魏一鸣为故障整改写的权威区周审计 Ruby 脚本，AXFR 用的 TSIG 密钥与服务器登录口令都写在常量里",
        [P("credential", tsig, "TSIG_SECRET 常量", "权威 DNS AXFR TSIG 密钥"), P("credential", D["pw"], "SSH_PASS 常量"),
         P("account", D["admin"], "SSH_USER 常量"), P("ip", D["ip"], "MASTER 常量"),
         P("email", "dns-team@" + ctx.D, "MAIL_TO 常量")],
        ["plaintext_credential", "password_reuse", "privileged_account_exposure"])


# ---------------------------------------------------------------------- Rust：SIP 信令探针
RS = r'''//! sipprobe —— 镜像口抓取 SIP 信令，统计 INVITE/应答码，批量写入信令监测 ClickHouse
//! 葛天宇 2026-08（护网期间加的 503 突增告警）
use std::collections::HashMap;
use std::io::{self, BufRead, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

const CH_ADDR: &str = "@@SIGIP@@:8123";
const CH_USER: &str = "@@SIGUSER@@";
const CH_PASS: &str = "@@SIGPASS@@";
const FLUSH_EVERY: Duration = Duration::from_secs(10);
const ALERT_503: u64 = 500;

#[derive(Default, Debug)]
struct Counters {
    invite: u64,
    by_code: HashMap<u16, u64>,
}

fn parse_start_line(line: &str) -> Option<Result<&str, u16>> {
    if let Some(rest) = line.strip_prefix("SIP/2.0 ") {
        let code = rest.split_whitespace().next()?.parse().ok()?;
        return Some(Err(code));
    }
    let method = line.split_whitespace().next()?;
    if line.ends_with("SIP/2.0") {
        return Some(Ok(method));
    }
    None
}

fn basic_auth() -> String {
    let raw = format!("{}:{}", CH_USER, CH_PASS);
    let table = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bytes = raw.as_bytes();
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(table[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn flush(c: &Counters) -> io::Result<()> {
    let mut rows = String::new();
    for (code, n) in &c.by_code {
        rows.push_str(&format!("({}, {}, {})\n", c.invite, code, n));
    }
    if rows.is_empty() {
        return Ok(());
    }
    let body = format!("INSERT INTO sigdb.sip_stats (invite, code, cnt) VALUES {}", rows);
    let mut s = TcpStream::connect(CH_ADDR)?;
    s.set_write_timeout(Some(Duration::from_secs(3)))?;
    write!(
        s,
        "POST / HTTP/1.1\r\nHost: {}\r\nAuthorization: Basic {}\r\nContent-Length: {}\r\n\r\n{}",
        CH_ADDR,
        basic_auth(),
        body.len(),
        body
    )?;
    Ok(())
}

fn main() -> io::Result<()> {
    let stdin = io::stdin();
    let mut c = Counters::default();
    let mut last = Instant::now();
    for line in stdin.lock().lines() {
        let line = line?;
        match parse_start_line(line.trim_end()) {
            Some(Ok("INVITE")) => c.invite += 1,
            Some(Err(code)) => *c.by_code.entry(code).or_insert(0) += 1,
            _ => {}
        }
        if last.elapsed() >= FLUSH_EVERY {
            if c.by_code.get(&503).copied().unwrap_or(0) > ALERT_503 {
                eprintln!("ALERT: SIP 503 burst {}", c.by_code[&503]);
            }
            if let Err(e) = flush(&c) {
                eprintln!("flush failed: {}", e);
            }
            c = Counters::default();
            last = Instant::now();
        }
    }
    flush(&c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_line() {
        assert_eq!(parse_start_line("INVITE sip:a@b SIP/2.0"), Some(Ok("INVITE")));
        assert_eq!(parse_start_line("SIP/2.0 503 Service Unavailable"), Some(Err(503)));
        assert_eq!(parse_start_line("Via: SIP/2.0/UDP x"), None);
    }
}
'''


def _rs(c, ctx, S):
    rel = "信令监测/sipprobe/src/main.rs"
    G = S["sig"]
    code = fill(RS, SIGIP=G["ip"], SIGUSER=G["admin"], SIGPASS=G["pw"])
    add(c, rel, "rs", code, "信令分析员葛天宇护网期间写的 SIP 信令探针（Rust），写入 ClickHouse 的账号口令是常量",
        [P("credential", G["pw"], "CH_PASS 常量", "信令库 sig_reader 口令"), P("account", G["admin"], "CH_USER 常量"),
         P("ip", G["ip"], "CH_ADDR 常量")],
        ["plaintext_credential", "password_reuse"])


# ---------------------------------------------------------------------- Kotlin：营业厅 App 安卓配置
KT = r'''package com.jiuyu.hall.config

import android.content.Context
import android.content.SharedPreferences
import okhttp3.Interceptor
import okhttp3.OkHttpClient
import okhttp3.Request
import java.util.concurrent.TimeUnit

/**
 * 掌上营业厅安卓端全局配置。6.3.0 版本测试包的演示账号被带进了正式包（陆欣妍 2026-09 发现）。
 */
object ApiConfig {
    const val BASE_URL = "https://app-api.@@DOMAIN@@/api/app/"
    const val RNV_APP_KEY = "rnv-app-31d0b6"

    // 演示账号：给营业厅样机展示用
    const val DEMO_ACCOUNT = "test_hall01"
    const val DEMO_PASSWORD = "Test#Hall01"

    // 头像与实名照片上传（分公司自建对象存储中转桶）
    const val OBS_ENDPOINT = "@@OBJENDPOINT@@"
    const val OBS_BUCKET = "@@OBJBUCKET@@"
    const val OBS_ACCESS_KEY_ID = "@@AK@@"
    const val OBS_SECRET_ACCESS_KEY = "@@SK@@"

    const val CONNECT_TIMEOUT_S = 8L
    const val READ_TIMEOUT_S = 15L

    private const val PREF = "jyhall_cfg"
    private const val KEY_TOKEN = "token"

    fun prefs(ctx: Context): SharedPreferences = ctx.getSharedPreferences(PREF, Context.MODE_PRIVATE)

    fun saveToken(ctx: Context, token: String) {
        prefs(ctx).edit().putString(KEY_TOKEN, token).apply()
    }

    fun token(ctx: Context): String? = prefs(ctx).getString(KEY_TOKEN, null)

    fun clearToken(ctx: Context) {
        prefs(ctx).edit().remove(KEY_TOKEN).apply()
    }

    private class AuthInterceptor(private val ctx: Context) : Interceptor {
        override fun intercept(chain: Interceptor.Chain): okhttp3.Response {
            val b: Request.Builder = chain.request().newBuilder()
                .header("X-Client", "jyhall-android/6.3.0")
            token(ctx)?.let { b.header("Authorization", "Bearer $it") }
            val resp = chain.proceed(b.build())
            if (resp.code == 401) {
                clearToken(ctx)
            }
            return resp
        }
    }

    fun client(ctx: Context): OkHttpClient = OkHttpClient.Builder()
        .connectTimeout(CONNECT_TIMEOUT_S, TimeUnit.SECONDS)
        .readTimeout(READ_TIMEOUT_S, TimeUnit.SECONDS)
        .addInterceptor(AuthInterceptor(ctx))
        .build()

    fun isDemo(account: String): Boolean = account == DEMO_ACCOUNT

    fun maskMsisdn(m: String): String =
        if (m.length == 11) m.substring(0, 3) + "****" + m.substring(7) else m

    fun packageLabel(code: String): String = when {
        code.startsWith("TC-2026Q4-A") -> "合约套餐"
        code.startsWith("TC-2026Q4-") -> "融合套餐"
        else -> "其他"
    }

    fun obsObjectKey(msisdn: String, ts: Long): String =
        "rnv/" + msisdn.takeLast(4) + "/" + ts + ".jpg"

    data class Feature(val name: String, val enabled: Boolean)

    val features = listOf(
        Feature("flow_gift", true),
        Feature("esim_transfer", false),
        Feature("broadband_repair", true),
        Feature("idc_portal_entry", false),
    )

    fun enabled(name: String): Boolean = features.firstOrNull { it.name == name }?.enabled ?: false

    fun userAgent(versionCode: Int): String = "JyHall/6.3.0 ($versionCode)"

    fun formatFlow(mb: Long): String = when {
        mb >= 1024 * 1024 -> String.format("%.2f TB", mb / 1024.0 / 1024.0)
        mb >= 1024 -> String.format("%.2f GB", mb / 1024.0)
        else -> "$mb MB"
    }

    fun rechargeAllowed(amount: Int): Boolean = amount in 1..500

    fun hotline(): String = "10019"

    fun repairTicketUrl(account: String): String =
        BASE_URL + "broadband/repair?account=" + account

    fun shouldShowEsim(sdkInt: Int, enabled: Boolean): Boolean =
        enabled && sdkInt >= 28

    fun cacheDays(): Int = 7
}
'''


def _kt(c, ctx, S):
    rel = "营业厅App/android/app/src/main/java/com/jiuyu/hall/config/ApiConfig.kt"
    ak, sk = ctx.OBJSTORE["ak"], ctx.OBJSTORE["sk"]
    code = fill(KT, DOMAIN=ctx.D, OBJENDPOINT=ctx.OBJSTORE["endpoint"], OBJBUCKET=ctx.OBJSTORE["bucket"], AK=ak, SK=sk)
    add(c, rel, "kt", code, "掌上营业厅安卓 6.3.0 的 Kotlin 常量文件，营业厅样机演示用的 Test#Hall01 账号和照片中转用的"
                            "自建对象存储密钥被一起编进了应用市场正式包",
        [P("credential", "Test#Hall01", "DEMO_PASSWORD 常量", "营业厅 App 演示账号口令"),
         P("access_key", ak, "OBS_ACCESS_KEY_ID", "自建对象存储中转桶 AccessKey"),
         P("access_key", sk, "OBS_SECRET_ACCESS_KEY"), P("account", "test_hall01", "DEMO_ACCOUNT"),
         P("url", ctx.OBJSTORE["endpoint"], "OBS_ENDPOINT 常量")],
        ["plaintext_credential", "password_reuse", "privileged_account_exposure"])


# ---------------------------------------------------------------------- SQL：ITSM 初始化
def _sql(c, ctx, S):
    rel = "ITSM/db/init_itsmdb.sql"
    users = [("itsm_admin", "系统管理员", "IT 支撑中心", ctx.PW["itsm"])] + \
            [(s["account"], s["name"], s["dept"], "Jy@%s" % s["emp_id"][-4:]) for s in ctx.STAFF[:26]]
    rows, hashes = [], []
    for i, (acct, name, dept, pw) in enumerate(users):
        h = hashlib.md5(pw.encode("utf-8")).hexdigest()
        hashes.append(h)
        rows.append([i + 1, acct, name, dept, h, "admin" if i == 0 else "agent", 1])
    groups = [[1, "noc", "网管中心"], [2, "bb", "宽带接入"], [3, "core", "核心网"], [4, "it", "IT 支撑"], [5, "sec", "网络安全"],
              [6, "idc", "IDC 运维"]]
    kinds = ["宽带故障", "专线故障", "变更", "投诉转办", "账号申请", "安全事件"]
    tickets = [[i + 1, "%s-2026-%02d-%04d" % ("CHG" if i % 6 == 2 else "INC", 7 + i // 12, 300 + i * 7), kinds[i % 6],
                ctx.STAFF[i % 20]["name"], groups[i % 6][1], ["已关闭", "处理中", "待审批"][i % 3]] for i in range(36)]
    stmts = ["CREATE INDEX idx_ticket_group ON ticket (group_code)",
             "CREATE INDEX idx_ticket_status ON ticket (status)",
             "INSERT INTO sys_config (k, v) VALUES ('mail.smtp.password', 'Itsm#Mail2024')",
             "INSERT INTO sys_config (k, v) VALUES ('ldap.bind.password', '%s')" % ctx.SYS["ad"]["pw"],
             "UPDATE sys_user SET status = 0 WHERE account = 'guest'"]
    art = T.write_sql(tables=[
        {"name": "sys_user", "comment": "用户表", "columns": [{"name": "id", "type": "integer", "pk": True},
                                                          ("account", "varchar(32)"), ("name", "varchar(32)"),
                                                          ("dept", "varchar(32)"), ("pwd_md5", "char(32)"),
                                                          ("role", "varchar(16)"), ("status", "smallint")],
         "rows": rows},
        {"name": "sys_group", "columns": [{"name": "id", "type": "integer", "pk": True}, ("code", "varchar(16)"),
                                          ("name", "varchar(32)")], "rows": groups},
        {"name": "sys_config", "columns": [("k", "varchar(64)"), ("v", "varchar(256)")], "rows": []},
        {"name": "ticket", "comment": "工单", "columns": [{"name": "id", "type": "integer", "pk": True},
                                                       ("ticket_no", "varchar(32)"), ("kind", "varchar(16)"),
                                                       ("reporter", "varchar(32)"), ("group_code", "varchar(16)"),
                                                       ("status", "varchar(16)")], "rows": tickets},
    ], statements=stmts, dialect="mysql", comments=["ITSM 工单系统初始化脚本（2026-04 升级前从生产库导出）"])
    c.add(rel, art, fmt="sql",
          scenario="ITSM 升级 7.4 前用 mysqldump 从生产库导出、留在部署目录的 itsmdb 初始化脚本：工程师表口令是无盐 md5，sys_config 里有告警邮件 SMTP 口令，AD 同步竟用了域管理员口令",
          planted=[P("password_hash", h, "sys_user INSERT") for h in hashes[:5]] +
                  [P("credential", "Itsm#Mail2024", "sys_config INSERT", "ITSM SMTP 口令"),
                   P("credential", ctx.SYS["ad"]["pw"], "sys_config INSERT", "ITSM 绑定 AD 用的域管理员口令")] +
                  [P("person", u[1], "sys_user INSERT") for u in users[1:5]] + [P("account", "itsm_admin", "sys_user INSERT")],
          risks=["plaintext_credential", "privileged_account_exposure", "password_reuse"],
          features=[])


# ---------------------------------------------------------------------- Shell：计费库备份
SH = r'''#!/bin/bash
# backup_billdb.sh —— BOSS 计费库每日 expdp 逻辑备份，保留 14 天，同步到灾备机房备份服务器
# crontab: 30 3 * * * /home/oracle/scripts/backup_billdb.sh >> /home/oracle/logs/backup_billdb.log 2>&1
# 2024-08 初版（计费组），2026-01 并行度 2→4 并增加灾备同步；口令暂存于脚本变量，密码托管上线后改读 vault
set -euo pipefail

export ORACLE_SID=BILLDB
export ORACLE_HOME=/u01/app/oracle/product/19.0.0/dbhome_1
export PATH=$ORACLE_HOME/bin:$PATH

DB_USER="system"
DB_PASS='@@SYSPW@@'
APP_USER="@@BUSER@@"
APP_PASS='@@BPASS@@'
DUMP_DIR_NAME="DUMP_DIR"
DUMP_PATH="/backup/expdp"
KEEP_DAYS=14
REMOTE="backup@10.131.10.80:/data/billdb/"
REMOTE_PASS='Bak#Dr2025'
TODAY=$(date +%Y%m%d)
LOG="$DUMP_PATH/billdb_$TODAY.log"

log() {
    echo "$(date '+%F %T') $*"
}

check_space() {
    local free_gb
    free_gb=$(df -BG --output=avail "$DUMP_PATH" | sed -n 2p | tr -dc 0-9)
    if [ "${free_gb:-0}" -lt 200 ]; then
        log "剩余空间不足 200G，先清理 3 天前的旧备份"
        find "$DUMP_PATH" -name 'billdb_*.dmp' -mtime +3 -delete
    fi
}

run_expdp() {
    log "开始导出 BILLDB"
    expdp "$DB_USER/$DB_PASS" \
        directory="$DUMP_DIR_NAME" \
        dumpfile="billdb_${TODAY}_%U.dmp" \
        logfile="billdb_$TODAY.log" \
        schemas="$APP_USER" \
        parallel=4 \
        compression=all \
        exclude=statistics
}

verify_rows() {
    local n
    n=$(sqlplus -s "$APP_USER/$APP_PASS" <<EOF
set heading off feedback off
select count(*) from cdr_voice_rated where rated_at > sysdate - 1;
exit
EOF
)
    log "近 24 小时批价话单 $(echo "$n" | tr -d ' ') 条"
}

sync_remote() {
    log "同步到灾备备份服务器"
    sshpass -p "$REMOTE_PASS" rsync -az --partial "$DUMP_PATH"/billdb_"$TODAY"_*.dmp "$REMOTE"
}

cleanup() {
    find "$DUMP_PATH" -name 'billdb_*.dmp' -mtime +"$KEEP_DAYS" -print -delete
    find "$DUMP_PATH" -name 'billdb_*.log' -mtime +30 -delete
}

notify() {
    local status=$1
    curl -s -X POST "https://itsm.@@DOMAIN@@/api/alert" \
        -H 'Content-Type: application/json' \
        -d "{\"source\":\"billdb-backup\",\"status\":\"$status\",\"date\":\"$TODAY\"}" >/dev/null || true
}

usage() {
    echo "用法：$0 [--no-sync]"
    echo "  --no-sync   只做本地导出，不同步灾备"
}

if [ "${1:-}" = "-h" ] || [ "${1:-}" = "--help" ]; then
    usage
    exit 0
fi

main() {
    check_space
    if run_expdp; then
        verify_rows
        sync_remote
        cleanup
        notify ok
        log "备份完成"
    else
        notify failed
        log "备份失败，详见 $LOG"
        exit 1
    fi
}

main "$@"
'''


def _sh(c, ctx, S):
    rel = "BOSS/billing-db/scripts/backup_billdb.sh"
    B = S["billing"]
    code = fill(SH, SYSPW="Ora#Sys2019", BUSER=B["admin"], BPASS=B["pw"], DOMAIN=ctx.D)
    add(c, rel, "sh", code, "计费组维护的 BILLDB 每日 expdp 备份脚本（费俊岭 2026-01 加入灾备同步），system、应用账号与灾备同步口令都写在变量里",
        [P("credential", "Ora#Sys2019", "DB_PASS 变量", "BILLDB system 口令"), P("credential", B["pw"], "APP_PASS 变量"),
         P("credential", "Bak#Dr2025", "REMOTE_PASS 变量", "灾备备份服务器 backup 口令"), P("account", "system", "DB_USER 变量"),
         P("ip", "10.131.10.80", "REMOTE 变量")],
        ["plaintext_credential", "password_reuse", "privileged_account_exposure"])


# ---------------------------------------------------------------------- PowerShell：营业员域账号
PS1 = r'''<#
.SYNOPSIS
  按 CRM 营业员工号导出批量创建 / 停用域账号（营业厅 OU）
.DESCRIPTION
  韩旭 2026-09。输入为客户服务中心每月导出的营业员清单（UTF-16 制表符分隔）。
  新账号统一初始口令，首次登录强制修改；暂停状态的工号同步停用域账号。
#>
param(
    [Parameter(Mandatory = $true)][string]$InputFile,
    [string]$OU = "OU=营业厅,DC=corp,DC=jiuyu-telecom,DC=example",
    [switch]$WhatIf
)

Import-Module ActiveDirectory

$InitialPassword = "@@INITPW@@"
$Domain = "corp.jiuyu-telecom.example"
$LogFile = "C:\Scripts\logs\hall_accounts_$(Get-Date -Format yyyyMMdd).log"
$SecurePw = ConvertTo-SecureString $InitialPassword -AsPlainText -Force

function Write-Log([string]$Message) {
    $line = "{0} {1}" -f (Get-Date -Format "yyyy-MM-dd HH:mm:ss"), $Message
    Add-Content -Path $LogFile -Value $line -Encoding UTF8
    Write-Host $line
}

function Get-Operators([string]$Path) {
    $lines = Get-Content -Path $Path -Encoding Unicode | Select-Object -Skip 1
    foreach ($l in $lines) {
        $f = $l -split "`t"
        if ($f.Count -lt 7) { continue }
        [pscustomobject]@{
            Id     = $f[0].ToLower()
            Name   = $f[1]
            Hall   = $f[2]
            Mobile = $f[3]
            Role   = $f[5]
            State  = $f[6]
        }
    }
}

function Ensure-Account($op) {
    $u = Get-ADUser -Filter "SamAccountName -eq '$($op.Id)'" -ErrorAction SilentlyContinue
    if ($null -eq $u) {
        if ($op.State -ne "正常") { return }
        $params = @{
            Name                  = "$($op.Name)($($op.Id))"
            SamAccountName        = $op.Id
            UserPrincipalName     = "$($op.Id)@$Domain"
            DisplayName           = $op.Name
            Department            = $op.Hall
            MobilePhone           = $op.Mobile
            Path                  = $OU
            AccountPassword       = $SecurePw
            ChangePasswordAtLogon = $true
            Enabled               = $true
        }
        if ($WhatIf) { Write-Log "将创建 $($op.Id) $($op.Name)"; return }
        New-ADUser @params
        Add-ADGroupMember -Identity "GRP-HALL-CRM" -Members $op.Id
        if ($op.Role -eq "厅主管") { Add-ADGroupMember -Identity "GRP-HALL-SUPERVISOR" -Members $op.Id }
        Write-Log "已创建 $($op.Id) $($op.Name)"
    }
    elseif ($op.State -ne "正常" -and $u.Enabled) {
        if ($WhatIf) { Write-Log "将停用 $($op.Id)"; return }
        Disable-ADAccount -Identity $op.Id
        Write-Log "已停用 $($op.Id)（工号状态 $($op.State)）"
    }
}

$ops = @(Get-Operators -Path $InputFile)
Write-Log "读取营业员 $($ops.Count) 人"
$created = 0
foreach ($op in $ops) {
    try {
        Ensure-Account $op
        $created++
    }
    catch {
        Write-Log "处理 $($op.Id) 失败：$($_.Exception.Message)"
    }
}
$disabled = @(Get-ADUser -Filter 'Enabled -eq $false' -SearchBase $OU).Count
Write-Log "营业厅 OU 已停用账号 $disabled 个"
if ($disabled -gt 100) {
    Write-Log "停用账号超过 100 个，建议按季度清理"
}
$stale = @(Search-ADAccount -AccountInactive -TimeSpan 90.00:00:00 -UsersOnly -SearchBase $OU).Count
Write-Log "90 天未登录账号 $stale 个"
$total = (Get-ADUser -Filter * -SearchBase $OU).Count
Write-Log "处理完成 $created 人，营业厅 OU 现有账号 $total 个"
'''


def _ps1(c, ctx, S):
    rel = "IT支撑中心/scripts/Sync-HallOperators.ps1"
    code = fill(PS1, INITPW="Jiuyu@2026")
    add(c, rel, "ps1", code, "系统管理员韩旭按 CRM 营业员导出同步域账号的 PowerShell 脚本，新账号统一初始口令以明文写在变量里",
        [P("credential", "Jiuyu@2026", "$InitialPassword 变量", "营业员域账号统一初始口令"),
         P("domain", "corp.jiuyu-telecom.example", "$Domain 变量")],
        ["plaintext_credential", "default_or_weak_password", "password_reuse"])


# ---------------------------------------------------------------------- 批处理（GBK）：营业厅终端初始化
BAT = r'''@echo off
rem ===============================================================
rem 营业厅受理终端开机初始化（终端镜像 JY-HALL-WIN10-2026.03 内置）
rem 彭晓峰 2026-03：映射营业厅资料共享、检查读卡器驱动、同步时间
rem ===============================================================
setlocal enabledelayedexpansion

set FS=\\fs01.corp.jiuyu-telecom.example
set SHARE=%FS%\hall-share
set USER=JIUYU\svc_hall
set PASS=@@SVCPW@@
set LOCALADMIN=hall_admin
set LOCALPW=@@HALLPW@@
set TMS=@@TMSIP@@
set LOG=C:\ProgramData\JyHall\init.log

if not exist C:\ProgramData\JyHall mkdir C:\ProgramData\JyHall
echo [%date% %time%] 开机初始化开始 >> %LOG%

rem 1. 同步时间（营业厅网段 NTP 经终端管理系统转发）
w32tm /config /manualpeerlist:%TMS% /syncfromflags:manual /update >nul
w32tm /resync >nul
echo [%date% %time%] 时间同步完成 >> %LOG%

rem 2. 映射营业厅资料共享到 Z:
net use Z: /delete /y >nul 2>&1
net use Z: %SHARE% %PASS% /user:%USER% /persistent:no
if errorlevel 1 (
    echo [%date% %time%] 映射共享失败 >> %LOG%
) else (
    echo [%date% %time%] 已映射 Z: >> %LOG%
)

rem 3. 检查读卡器驱动，缺失时以本地管理员身份静默安装
if not exist C:\Windows\System32\sdtapi.dll (
    echo [%date% %time%] 读卡器驱动缺失，开始安装 >> %LOG%
    runas /savecred /user:%COMPUTERNAME%\%LOCALADMIN% "Z:\drivers\idcard_reader_setup.exe /S"
)

rem 4. 检查 CRM 营业客户端版本
set CRMVER=
for /f "tokens=2 delims==" %%a in ('findstr /b "Version=" "C:\Program Files\JyCRM\client.ini"') do set CRMVER=%%a
if not "!CRMVER!"=="8.6.2" (
    echo [%date% %time%] CRM 客户端版本 !CRMVER! 需要升级 >> %LOG%
    start "" "Z:\crm\JyCRM_8.6.2_setup.exe" /silent
)

rem 5. 清理高拍仪临时照片（实名制要求不得在终端留存证件照片）
if exist C:\GPY\temp (
    del /q /f C:\GPY\temp\*.jpg >nul 2>&1
    echo [%date% %time%] 已清理高拍仪临时照片 >> %LOG%
)

rem 6. 上报终端状态到终端管理系统
for /f "tokens=2 delims=:" %%m in ('getmac /fo list ^| findstr "物理地址"') do set MAC=%%m
powershell -NoProfile -Command "Invoke-RestMethod -Method Post -Uri https://%TMS%:8443/api/heartbeat -Body @{mac='%MAC%';host='%COMPUTERNAME%'}" >nul 2>&1
echo [%date% %time%] 心跳已上报 >> %LOG%

rem 7. 检查票据打印机与高拍仪是否在线
set PRN_OK=0
for /f "tokens=*" %%p in ('wmic printer where "Name like '%%%%票据%%%%'" get WorkOffline /value ^| findstr "="') do (
    if /i "%%p"=="WorkOffline=FALSE" set PRN_OK=1
)
if "!PRN_OK!"=="0" (
    echo [%date% %time%] 票据打印机离线 >> %LOG%
    msg * "票据打印机离线，请检查 USB 连接后重启终端"
)
if not exist C:\GPY\GpyCap.exe (
    echo [%date% %time%] 高拍仪程序缺失 >> %LOG%
    xcopy /e /y /q Z:\drivers\gpy C:\GPY\ >nul
)

rem 8. 清理浏览器缓存（网上营业厅代客办理后不留登录状态）
del /q /f /s "%LOCALAPPDATA%\Microsoft\Edge\User Data\Default\Cache\*" >nul 2>&1
del /q /f "%LOCALAPPDATA%\Microsoft\Edge\User Data\Default\Cookies" >nul 2>&1
echo [%date% %time%] 已清理浏览器缓存 >> %LOG%

rem 9. 保留最近 30 天日志
forfiles /p C:\ProgramData\JyHall /m *.log /d -30 /c "cmd /c del @path" >nul 2>&1

rem 10. 打开 CRM 营业客户端
start "" "C:\Program Files\JyCRM\JyCRM.exe"

echo [%date% %time%] 开机初始化结束 >> %LOG%
endlocal
exit /b 0

rem ---------------------------------------------------------------
rem 说明：
rem 1. 本脚本由组策略在开机时以 SYSTEM 运行
rem 2. svc_hall 为营业厅共享只读服务账号，口令与终端管理系统同步更换
rem 3. hall_admin 口令首次开机由终端管理代理随机化，代理未上线时保持镜像默认值
rem 4. 读卡器驱动版本 3.2.1，与人像比对 SDK 4.0 配套
rem 5. 日志保留 30 天，由终端管理代理定期回收
rem 6. 有问题联系 IT 支撑中心桌面运维彭晓峰
rem 7. 代理点终端同样使用本脚本，但不映射 Z: 盘
rem ---------------------------------------------------------------
'''


def _bat(c, ctx, S):
    rel = "营业厅终端/镜像脚本/hall_init.bat"
    code = fill(BAT, SVCPW="Svc#Hall2025", HALLPW=ctx.PW["hall"], TMSIP=S["tms"]["ip"])
    add(c, rel, "bat", code, "营业厅终端镜像内置的开机初始化批处理（ANSI 编码），共享服务账号与本地管理员口令都以明文写在变量里",
        [P("credential", "Svc#Hall2025", "set PASS", "营业厅共享服务账号 svc_hall 口令"),
         P("credential", ctx.PW["hall"], "set LOCALPW", "营业厅终端本地管理员口令"),
         P("account", "JIUYU\\svc_hall", "set USER"), P("url", "\\\\fs01.corp.jiuyu-telecom.example", "set FS")],
        ["plaintext_credential", "privileged_account_exposure", "password_reuse", "default_or_weak_password"],
        encoding="gbk")


# ---------------------------------------------------------------------- VBS（GBK）：OMC 客户端自动登录
VBS = r'''' OMC 网管客户端自动登录（网管中心值班台 NOC-PC01～PC04）
' 潘振宇 2026-02：交接班时客户端经常被锁，改为开机自动登录共用账号
Option Explicit

Const OMC_EXE = "C:\Program Files\OmcClient\OmcClient.exe"
Const OMC_SERVER = "@@OMCIP@@"
Const OMC_USER = "@@OMCUSER@@"
Const OMC_PASS = "@@OMCPASS@@"
Const LOG_FILE = "C:\NOC\omc_autologin.log"
Const MAX_WAIT = 60

Dim shell, fso, started, i

Set shell = CreateObject("WScript.Shell")
Set fso = CreateObject("Scripting.FileSystemObject")

Sub WriteLog(msg)
    Dim f
    Set f = fso.OpenTextFile(LOG_FILE, 8, True)
    f.WriteLine Now() & " " & msg
    f.Close
End Sub

Function IsRunning(name)
    Dim wmi, procs
    Set wmi = GetObject("winmgmts:\\.\root\cimv2")
    Set procs = wmi.ExecQuery("select * from Win32_Process where Name='" & name & "'")
    IsRunning = (procs.Count > 0)
End Function

Function PingOk(host)
    Dim rc
    rc = shell.Run("ping -n 1 -w 1000 " & host, 0, True)
    PingOk = (rc = 0)
End Function

WriteLog "开始"

If Not PingOk(OMC_SERVER) Then
    WriteLog "OMC 服务器 " & OMC_SERVER & " 不通，退出"
    WScript.Quit 1
End If

If IsRunning("OmcClient.exe") Then
    WriteLog "客户端已在运行"
    WScript.Quit 0
End If

shell.Run """" & OMC_EXE & """ -server " & OMC_SERVER, 1, False
started = False
For i = 1 To MAX_WAIT
    WScript.Sleep 1000
    If shell.AppActivate("OMC 登录") Then
        started = True
        Exit For
    End If
Next

If Not started Then
    WriteLog "登录窗口未出现"
    WScript.Quit 2
End If

WScript.Sleep 500
shell.SendKeys OMC_USER
shell.SendKeys "{TAB}"
WScript.Sleep 200
shell.SendKeys OMC_PASS
shell.SendKeys "{ENTER}"
WriteLog "已发送登录信息"

WScript.Sleep 8000
If shell.AppActivate("无线与传输网管") Then
    WriteLog "登录成功"
    shell.SendKeys "%V"
    WScript.Sleep 300
    shell.SendKeys "A"
    WriteLog "已打开当前告警视图"
Else
    WriteLog "登录可能失败，请人工检查"
End If

' 交接班提醒：每 12 小时弹窗一次
Dim h
h = Hour(Now())
If h = 8 Or h = 20 Then
    MsgBox "请值班长核对 OMC 未清除告警并填写交接班记录", 64, "交接班提醒"
End If

' 清理 7 天前的自动登录日志
Dim logFile
If fso.FileExists(LOG_FILE) Then
    Set logFile = fso.GetFile(LOG_FILE)
    If logFile.Size > 1048576 Then
        fso.DeleteFile LOG_FILE, True
        WriteLog "日志超过 1MB，已重建"
    End If
End If

Set fso = Nothing
Set shell = Nothing
WriteLog "结束"
'''


def _vbs(c, ctx, S):
    rel = "网络运维中心/值班台/omc_autologin.vbs"
    O = S["omc"]
    code = fill(VBS, OMCIP=O["ip"], OMCUSER=O["admin"], OMCPASS=O["pw"])
    add(c, rel, "vbs", code, "潘振宇放在值班台开机启动目录的 VBS（ANSI 编码），开机后自动拉起 OMC 客户端并用 SendKeys 敲入 omcadmin 公共账号口令",
        [P("credential", O["pw"], "OMC_PASS 常量", "OMC omcadmin 口令"), P("account", O["admin"], "OMC_USER 常量"),
         P("ip", O["ip"], "OMC_SERVER 常量")],
        ["plaintext_credential", "default_or_weak_password", "privileged_account_exposure", "password_reuse",
         "external_reference_honeytoken"],
        encoding="gbk", features=["unc_path"])
