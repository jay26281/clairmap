"""源代码与脚本（续）：C#、PHP、Ruby、Rust、Kotlin、SQL、Shell、PowerShell、批处理（GBK）、VBScript。"""
from __future__ import annotations

from fmtkit import textfmt as T

import lcb_profile as PF
from lcb_core import R, Res, P, gen, people
from lcb_util import D, TM, mob, who
from lcb_code import fill

CRED, ENC, S = PF.CRED, PF.ENC, PF.SYSTEMS
DOM, FULL = PF.DOM, PF.FULL


# ======================================================================= 柜面二代证读卡与联网核查（C#）
_CS = r'''using System;
using System.Net.Http;
using System.Net.Http.Headers;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.Json;
using System.Threading.Tasks;

namespace Lanchuan.Teller.Peripherals
{
    /// <summary>读卡器返回的二代证信息（仅在内存中短暂停留，不落盘）。</summary>
    public sealed class IdCardInfo
    {
        public string Name { get; set; }
        public string Gender { get; set; }
        public string Nation { get; set; }
        public string Birth { get; set; }
        public string Address { get; set; }
        public string IdNumber { get; set; }
        public string Issuer { get; set; }
        public string ValidFrom { get; set; }
        public string ValidTo { get; set; }
    }

    public sealed class VerifyResult
    {
        public bool Passed { get; set; }
        public string Code { get; set; }
        public string Message { get; set; }
    }

    /// <summary>
    /// 柜面二代证读卡器适配：封装厂商 DLL 的读卡调用，并把证件信息提交到联网核查服务。
    /// 联网核查服务由公安接口前置机提供，行内通过统一的 HTTP 网关访问。
    /// </summary>
    public class IdCardReader : IDisposable
    {
        private const string VerifyUrl = "http://idverify.lanchuan-bank.example:8085/gateway/v2/verify";
        private const string VerifyUser = "idcheck_svc";
        private const string VerifyPassword = "@ID_PW@";
        private const int ReadTimeoutMs = 4000;

        [DllImport("SDTReader.dll", CharSet = CharSet.Ansi, CallingConvention = CallingConvention.StdCall)]
        private static extern int InitComm(int port);

        [DllImport("SDTReader.dll", CallingConvention = CallingConvention.StdCall)]
        private static extern int Authenticate();

        [DllImport("SDTReader.dll", CallingConvention = CallingConvention.StdCall)]
        private static extern int ReadBaseMsg(byte[] buffer, ref int length);

        [DllImport("SDTReader.dll", CallingConvention = CallingConvention.StdCall)]
        private static extern int CloseComm();

        private readonly HttpClient _http;
        private bool _opened;

        public IdCardReader(HttpClient http = null)
        {
            _http = http ?? new HttpClient { Timeout = TimeSpan.FromSeconds(6) };
            var token = Convert.ToBase64String(Encoding.ASCII.GetBytes(VerifyUser + ":" + VerifyPassword));
            _http.DefaultRequestHeaders.Authorization = new AuthenticationHeaderValue("Basic", token);
        }

        public void Open(int port = 1001)
        {
            int rc = InitComm(port);
            if (rc != 1)
            {
                throw new InvalidOperationException("读卡器初始化失败，返回码 " + rc);
            }
            _opened = true;
        }

        /// <summary>读取放置在读卡器上的二代证；找不到证件时返回 null。</summary>
        public IdCardInfo ReadCard()
        {
            if (!_opened) throw new InvalidOperationException("读卡器未打开");
            if (Authenticate() != 1) return null;
            var buf = new byte[256];
            int len = buf.Length;
            if (ReadBaseMsg(buf, ref len) != 1) return null;
            return Decode(buf, len);
        }

        private static IdCardInfo Decode(byte[] buf, int len)
        {
            string text = Encoding.Unicode.GetString(buf, 0, Math.Min(len, 128));
            string Slice(int start, int count) => text.Substring(start, count).Trim();
            return new IdCardInfo
            {
                Name = Slice(0, 15),
                Gender = Slice(15, 1) == "1" ? "男" : "女",
                Nation = Slice(16, 2),
                Birth = Slice(18, 8),
                Address = Slice(26, 35),
                IdNumber = Slice(61, 18),
                Issuer = Slice(79, 15),
                ValidFrom = Slice(94, 8),
                ValidTo = Slice(102, 8)
            };
        }

        /// <summary>提交联网核查；核查不通过时柜员必须终止业务并按规定留存影像。</summary>
        public async Task<VerifyResult> VerifyAsync(IdCardInfo card, string tellerNo)
        {
            var body = JsonSerializer.Serialize(new { name = card.Name, idNo = card.IdNumber, teller = tellerNo, branch = Environment.GetEnvironmentVariable("LCB_BRANCH_NO") });
            using var resp = await _http.PostAsync(VerifyUrl, new StringContent(body, Encoding.UTF8, "application/json"));
            if (!resp.IsSuccessStatusCode)
            {
                return new VerifyResult { Passed = false, Code = ((int)resp.StatusCode).ToString(), Message = "核查服务不可用" };
            }
            using var doc = JsonDocument.Parse(await resp.Content.ReadAsStringAsync());
            var root = doc.RootElement;
            string code = root.GetProperty("code").GetString();
            return new VerifyResult { Passed = code == "00", Code = code, Message = root.GetProperty("msg").GetString() };
        }

        public void Dispose()
        {
            if (_opened)
            {
                CloseComm();
                _opened = false;
            }
            _http.Dispose();
        }
    }
}
'''


@gen("源码/teller-client/Peripherals/IdCardReader.cs")
def _cs(path):
    art = T.write_source(fill(_CS, ID_PW="IdChk#Svc2026"), "cs")
    pl = [P("credential", "IdChk#Svc2026", "常量 VerifyPassword"), P("account", "idcheck_svc", "常量 VerifyUser"), P("url", "http://idverify.%s:8085/gateway/v2/verify" % DOM, "常量 VerifyUrl"),
          P("host", "idverify." + DOM, "常量 VerifyUrl")]
    return Res(art, pl)


# ======================================================================= 网点预约取号（PHP）
_PHP = r'''<?php
/**
 * 网点预约取号服务：客户在手机银行或微信小程序预约到店业务，网点叫号系统按预约时段优先叫号。
 * 接口：GET slots 查可预约时段，POST book 预约，POST cancel 取消。
 * 维护：零售银行部电子银行产品组；部署于 10.12.14.60（办公应用区）。
 */
declare(strict_types=1);

const DB_HOST = '10.12.21.91';
const DB_NAME = 'booking';
const DB_USER = 'booking_app';
const DB_PASS = '@DB_PW@';
const SLOT_MINUTES = 30;
const MAX_PER_SLOT = 6;

function db(): PDO
{
    static $pdo = null;
    if ($pdo === null) {
        $dsn = sprintf('mysql:host=%s;dbname=%s;charset=utf8mb4', DB_HOST, DB_NAME);
        $pdo = new PDO($dsn, DB_USER, DB_PASS, [
            PDO::ATTR_ERRMODE => PDO::ERRMODE_EXCEPTION,
            PDO::ATTR_DEFAULT_FETCH_MODE => PDO::FETCH_ASSOC,
        ]);
    }
    return $pdo;
}

function json_out(int $status, array $data): void
{
    http_response_code($status);
    header('Content-Type: application/json; charset=utf-8');
    echo json_encode($data, JSON_UNESCAPED_UNICODE);
    exit;
}

function slots_for(string $branchNo, string $day): array
{
    $rows = db()->prepare('SELECT slot_time, COUNT(*) AS used FROM booking WHERE branch_no = ? AND biz_day = ? AND status = 1 GROUP BY slot_time');
    $rows->execute([$branchNo, $day]);
    $used = [];
    foreach ($rows->fetchAll() as $r) {
        $used[$r['slot_time']] = (int)$r['used'];
    }
    $out = [];
    for ($t = strtotime($day . ' 09:00'); $t < strtotime($day . ' 16:30'); $t += SLOT_MINUTES * 60) {
        $label = date('H:i', $t);
        $left = MAX_PER_SLOT - ($used[$label] ?? 0);
        $out[] = ['time' => $label, 'left' => max($left, 0)];
    }
    return $out;
}

function book(array $in): array
{
    foreach (['branchNo', 'day', 'slot', 'mobile', 'service'] as $f) {
        if (empty($in[$f])) {
            json_out(400, ['code' => 1, 'msg' => '缺少参数 ' . $f]);
        }
    }
    if (!preg_match('/^1[3-9]\d{9}$/', $in['mobile'])) {
        json_out(400, ['code' => 2, 'msg' => '手机号格式不正确']);
    }
    $pdo = db();
    $pdo->beginTransaction();
    $cnt = $pdo->prepare('SELECT COUNT(*) FROM booking WHERE branch_no = ? AND biz_day = ? AND slot_time = ? AND status = 1 FOR UPDATE');
    $cnt->execute([$in['branchNo'], $in['day'], $in['slot']]);
    if ((int)$cnt->fetchColumn() >= MAX_PER_SLOT) {
        $pdo->rollBack();
        json_out(409, ['code' => 3, 'msg' => '该时段已约满']);
    }
    $dup = $pdo->prepare('SELECT COUNT(*) FROM booking WHERE mobile = ? AND biz_day = ? AND status = 1');
    $dup->execute([$in['mobile'], $in['day']]);
    if ((int)$dup->fetchColumn() > 0) {
        $pdo->rollBack();
        json_out(409, ['code' => 4, 'msg' => '同一手机号当天只能预约一次']);
    }
    $ticket = sprintf('%s%s%04d', $in['branchNo'], date('md', strtotime($in['day'])), random_int(1, 9999));
    $ins = $pdo->prepare('INSERT INTO booking (ticket_no, branch_no, biz_day, slot_time, mobile, service, status, created_at) VALUES (?, ?, ?, ?, ?, ?, 1, NOW())');
    $ins->execute([$ticket, $in['branchNo'], $in['day'], $in['slot'], $in['mobile'], $in['service']]);
    $pdo->commit();
    return ['code' => 0, 'ticket' => $ticket, 'msg' => '预约成功，请于预约时段前 10 分钟到店取号'];
}

function cancel(array $in): array
{
    $st = db()->prepare('UPDATE booking SET status = 0 WHERE ticket_no = ? AND mobile = ? AND status = 1');
    $st->execute([$in['ticket'] ?? '', $in['mobile'] ?? '']);
    return $st->rowCount() > 0 ? ['code' => 0, 'msg' => '已取消'] : ['code' => 5, 'msg' => '未找到有效预约'];
}

$action = $_GET['action'] ?? '';
try {
    if ($action === 'slots') {
        json_out(200, ['code' => 0, 'slots' => slots_for($_GET['branchNo'] ?? '0101', $_GET['day'] ?? date('Y-m-d'))]);
    } elseif ($action === 'book' && $_SERVER['REQUEST_METHOD'] === 'POST') {
        json_out(200, book(json_decode(file_get_contents('php://input'), true) ?: []));
    } elseif ($action === 'cancel' && $_SERVER['REQUEST_METHOD'] === 'POST') {
        json_out(200, cancel(json_decode(file_get_contents('php://input'), true) ?: []));
    }
    json_out(404, ['code' => 404, 'msg' => '未知操作']);
} catch (Throwable $e) {
    error_log('booking error: ' . $e->getMessage());
    json_out(500, ['code' => 500, 'msg' => '系统繁忙，请稍后再试']);
}
'''


@gen("源码/branch-booking/booking.php")
def _php(path):
    art = T.write_source(fill(_PHP, DB_PW="Book#Db2026"), "php")
    pl = [P("credential", "Book#Db2026", "常量 DB_PASS"), P("account", "booking_app", "常量 DB_USER"), P("ip", "10.12.21.91", "常量 DB_HOST"), P("ip", "10.12.14.60", "文件头注释")]
    return Res(art, pl)


# ======================================================================= 数据库备份轮转（Ruby）
_RB = r'''#!/usr/bin/env ruby
# frozen_string_literal: true

# backup_rotate.rb —— 数据库逻辑备份的本地保留与异地同步
# 每天 03:30 由 crontab 调用：压缩昨日 dump，保留 7 天本地、30 天 NAS，月初的全量备份保留 12 份。
# 维护人：何文斌（DBA）。NAS 为信息科技部备份区的 nas01，仅允许备份网段访问。

require 'date'
require 'fileutils'
require 'net/ssh'
require 'net/scp'
require 'logger'

LOCAL_DIR   = '/data/backup/dump'
NAS_HOST    = '10.12.1.40'
NAS_USER    = 'bkuser'
NAS_PASS    = '@NAS_PW@'
NAS_DIR     = '/volume1/dbbackup'
KEEP_LOCAL  = 7
KEEP_NAS    = 30
KEEP_MONTHLY = 12

LOG = Logger.new('/var/log/backup/rotate.log', 'weekly')
LOG.formatter = proc { |sev, t, _, msg| "#{t.strftime('%F %T')} #{sev.ljust(5)} #{msg}\n" }

def dumps
  Dir.glob(File.join(LOCAL_DIR, '*.dmp.gz')).sort.map do |f|
    date = File.basename(f)[/(\d{8})/, 1]
    { path: f, date: Date.strptime(date, '%Y%m%d'), name: File.basename(f) } if date
  end.compact
end

def compress_new
  Dir.glob(File.join(LOCAL_DIR, '*.dmp')).each do |raw|
    LOG.info "压缩 #{raw}"
    system('gzip', '-f', raw) or LOG.error("压缩失败 #{raw}")
  end
end

def prune_local(today)
  dumps.each do |d|
    age = (today - d[:date]).to_i
    next if age <= KEEP_LOCAL
    next if d[:date].day == 1 # 月初全量先留着，交给月度清理
    LOG.info "删除本地过期备份 #{d[:name]}（#{age} 天）"
    FileUtils.rm_f(d[:path])
  end
end

def monthly_keep(_today)
  firsts = dumps.select { |d| d[:date].day == 1 }.sort_by { |d| d[:date] }.reverse
  firsts.drop(KEEP_MONTHLY).each do |d|
    LOG.info "删除超出 #{KEEP_MONTHLY} 份的月度备份 #{d[:name]}"
    FileUtils.rm_f(d[:path])
  end
end

def sync_nas(today)
  Net::SSH.start(NAS_HOST, NAS_USER, password: NAS_PASS, timeout: 15, non_interactive: true) do |ssh|
    remote_list = ssh.exec!("ls -1 #{NAS_DIR}").to_s.split("\n")
    dumps.each do |d|
      next if remote_list.include?(d[:name])
      LOG.info "上传 #{d[:name]} 到 NAS"
      ssh.scp.upload!(d[:path], "#{NAS_DIR}/#{d[:name]}")
    end
    remote_list.each do |name|
      date = name[/(\d{8})/, 1]
      next unless date
      age = (today - Date.strptime(date, '%Y%m%d')).to_i
      next if age <= KEEP_NAS || date.end_with?('01')
      LOG.info "删除 NAS 过期备份 #{name}"
      ssh.exec!("rm -f #{NAS_DIR}/#{name}")
    end
  end
rescue Net::SSH::AuthenticationFailed => e
  LOG.error "NAS 认证失败：#{e.message}"
  exit 2
rescue StandardError => e
  LOG.error "NAS 同步异常：#{e.class} #{e.message}"
  exit 3
end

def main
  today = Date.today
  LOG.info "开始轮转 #{today}"
  compress_new
  prune_local(today)
  monthly_keep(today)
  sync_nas(today)
  LOG.info "轮转完成，本地剩余 #{dumps.size} 个文件"
end

main if $PROGRAM_NAME == __FILE__
'''


@gen("源码/ops/backup_rotate.rb")
def _rb(path):
    art = T.write_source(fill(_RB, NAS_PW="Nas#Backup2026"), "rb")
    pl = [P("credential", "Nas#Backup2026", "常量 NAS_PASS"), P("account", "bkuser", "常量 NAS_USER"), P("ip", "10.12.1.40", "常量 NAS_HOST"), P("person", "何文斌", "文件头注释")]
    return Res(art, pl)


# ======================================================================= 加密机代理（Rust）
_RS = r'''//! hsm-proxy：加密机（HSM）代理。
//! 业务系统通过本代理访问加密机，代理负责连接复用、命令白名单与审计日志。
//! 命令格式：`<CMD> <HEX参数>\n`，响应：`OK <HEX结果>\n` 或 `ERR <代码>\n`。

use std::collections::HashSet;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

const LISTEN_ADDR: &str = "10.12.30.50:1818";
const HSM_ADDR: &str = "10.12.30.51:1818";
const HSM_USER: &str = "proxy01";
const HSM_PASSWORD: &str = "@HSM_PW@";
const IO_TIMEOUT: Duration = Duration::from_secs(5);

/// 允许透传的指令白名单：只开放 MAC 计算、PIN 转加密和随机数。
fn allowed() -> HashSet<&'static str> {
    ["GENMAC", "VERMAC", "PINXLATE", "RANDOM", "ECHO"].into_iter().collect()
}

struct Audit {
    out: Mutex<Vec<String>>,
}

impl Audit {
    fn record(&self, peer: &str, cmd: &str, ok: bool) {
        let line = format!("peer={} cmd={} result={}", peer, cmd, if ok { "OK" } else { "DENY" });
        eprintln!("[audit] {}", line);
        self.out.lock().unwrap().push(line);
    }
}

fn connect_hsm() -> std::io::Result<TcpStream> {
    let mut s = TcpStream::connect(HSM_ADDR)?;
    s.set_read_timeout(Some(IO_TIMEOUT))?;
    s.set_write_timeout(Some(IO_TIMEOUT))?;
    // 登录加密机管理通道：LOGIN <用户> <口令>
    writeln!(s, "LOGIN {} {}", HSM_USER, HSM_PASSWORD)?;
    let mut reader = BufReader::new(s.try_clone()?);
    let mut resp = String::new();
    reader.read_line(&mut resp)?;
    if !resp.starts_with("OK") {
        return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "加密机登录失败"));
    }
    Ok(s)
}

fn handle(mut client: TcpStream, allow: Arc<HashSet<&'static str>>, audit: Arc<Audit>) {
    let peer = client.peer_addr().map(|a| a.to_string()).unwrap_or_else(|_| "unknown".into());
    let mut hsm = match connect_hsm() {
        Ok(s) => s,
        Err(e) => {
            let _ = writeln!(client, "ERR 9001 {}", e);
            return;
        }
    };
    let reader = BufReader::new(client.try_clone().expect("克隆连接失败"));
    for line in reader.lines() {
        let line = match line {
            Ok(l) => l,
            Err(_) => break,
        };
        let cmd = line.split_whitespace().next().unwrap_or("");
        if !allow.contains(cmd) {
            audit.record(&peer, cmd, false);
            let _ = writeln!(client, "ERR 4003");
            continue;
        }
        audit.record(&peer, cmd, true);
        if writeln!(hsm, "{}", line).is_err() {
            let _ = writeln!(client, "ERR 9002");
            break;
        }
        let mut resp = String::new();
        let mut hr = BufReader::new(hsm.try_clone().expect("克隆加密机连接失败"));
        if hr.read_line(&mut resp).is_err() {
            let _ = writeln!(client, "ERR 9003");
            break;
        }
        let _ = client.write_all(resp.as_bytes());
    }
}

fn main() -> std::io::Result<()> {
    let listener = TcpListener::bind(LISTEN_ADDR)?;
    let allow = Arc::new(allowed());
    let audit = Arc::new(Audit { out: Mutex::new(Vec::new()) });
    eprintln!("hsm-proxy 已启动，监听 {}，上游 {}", LISTEN_ADDR, HSM_ADDR);
    for stream in listener.incoming() {
        match stream {
            Ok(s) => {
                let (a, au) = (Arc::clone(&allow), Arc::clone(&audit));
                thread::spawn(move || handle(s, a, au));
            }
            Err(e) => eprintln!("接受连接失败：{}", e),
        }
    }
    Ok(())
}
'''


@gen("源码/hsm-proxy/src/main.rs")
def _rs(path):
    art = T.write_source(fill(_RS, HSM_PW="Hsm#Auth2026"), "rs")
    pl = [P("credential", "Hsm#Auth2026", "常量 HSM_PASSWORD"), P("account", "proxy01", "常量 HSM_USER"), P("ip", "10.12.30.51", "常量 HSM_ADDR"), P("ip", "10.12.30.50", "常量 LISTEN_ADDR")]
    return Res(art, pl)


# ======================================================================= 手机银行 Android 接口配置（Kotlin）
_KT = r'''package cn.lanchuan.mbank.net

import okhttp3.Interceptor
import okhttp3.Response
import java.security.MessageDigest
import javax.crypto.Mac
import javax.crypto.spec.SecretKeySpec

/**
 * 接口环境与签名配置。所有请求带 X-Channel、X-Timestamp、X-Sign 三个头，
 * 服务端（mbank-bff）用同一 appSecret 校验签名，时间戳偏差超过 5 分钟拒绝。
 */
object ApiConfig {
    enum class Env(val baseUrl: String, val label: String) {
        PROD("https://mbank-api.lanchuan-bank.example/v5/", "生产"),
        UAT("https://mbank-api-uat.lanchuan-bank.example/v5/", "用户验收"),
        SIT("https://mbank-api-sit.lanchuan-bank.example/v5/", "系统集成")
    }

    const val CHANNEL_CODE = "MB05-AND"
    const val APP_ID = "lcb.mbank.android"
    const val APP_SECRET = "@APP_SECRET@"
    const val CONNECT_TIMEOUT_SEC = 10L
    const val READ_TIMEOUT_SEC = 20L
    const val SIGN_TTL_MS = 300_000L

    // 开发期手动切换，发版时由构建脚本把 CURRENT_ENV 固定为 PROD
    var CURRENT_ENV: Env = Env.UAT

    val baseUrl: String
        get() = CURRENT_ENV.baseUrl

    /** 请求签名：HMAC-SHA256(secret, appId + channel + timestamp + 规范化请求体摘要)。 */
    fun sign(timestamp: Long, bodyDigest: String): String {
        val raw = "$APP_ID$CHANNEL_CODE$timestamp$bodyDigest"
        val mac = Mac.getInstance("HmacSHA256")
        mac.init(SecretKeySpec(APP_SECRET.toByteArray(Charsets.UTF_8), "HmacSHA256"))
        return mac.doFinal(raw.toByteArray(Charsets.UTF_8)).joinToString("") { "%02x".format(it) }
    }

    fun digestOf(body: ByteArray?): String {
        if (body == null || body.isEmpty()) return "e3b0c44298fc1c149afbf4c8996fb924"
        val md = MessageDigest.getInstance("SHA-256")
        return md.digest(body).joinToString("") { "%02x".format(it) }.substring(0, 32)
    }
}

/** OkHttp 拦截器：补充通用头并签名。登录与短信接口不带用户令牌。 */
class SignInterceptor(private val tokenProvider: () -> String?) : Interceptor {
    private val anonymousPaths = setOf("auth/login", "auth/sendSms", "auth/verifySms", "app/version")

    override fun intercept(chain: Interceptor.Chain): Response {
        val req = chain.request()
        val ts = System.currentTimeMillis()
        val buffer = okio.Buffer()
        req.body?.writeTo(buffer)
        val sign = ApiConfig.sign(ts, ApiConfig.digestOf(buffer.readByteArray()))
        val builder = req.newBuilder()
            .header("X-Channel", ApiConfig.CHANNEL_CODE)
            .header("X-Timestamp", ts.toString())
            .header("X-Sign", sign)
            .header("User-Agent", "LCBMobile/5.0 Android")
        val path = req.url.encodedPath.removePrefix("/v5/")
        if (path !in anonymousPaths) {
            tokenProvider()?.let { builder.header("Authorization", "Bearer $it") }
        }
        return chain.proceed(builder.build())
    }
}

object ErrorCodes {
    const val OK = "0000"
    const val TOKEN_EXPIRED = "A101"
    const val NEED_OTP = "A205"
    const val RISK_REJECT = "R301"
    const val LIMIT_EXCEEDED = "T402"

    fun messageOf(code: String): String = when (code) {
        OK -> "成功"
        TOKEN_EXPIRED -> "登录已过期，请重新登录"
        NEED_OTP -> "需要短信验证码"
        RISK_REJECT -> "交易存在风险，已被拒绝"
        LIMIT_EXCEEDED -> "超过交易限额"
        else -> "系统繁忙（$code）"
    }
}
'''


@gen("源码/mbank-android/app/src/main/java/cn/lanchuan/mbank/net/ApiConfig.kt")
def _kt(path):
    rng = R(path)
    sec = "mbk_app_" + "".join(rng.choice("0123456789abcdef") for _ in range(32))
    art = T.write_source(fill(_KT, APP_SECRET=sec), "kt")
    pl = [P("access_key", sec, "常量 APP_SECRET"), P("url", "https://mbank-api.%s/v5/" % DOM, "Env.PROD baseUrl"), P("host", "mbank-api-uat." + DOM, "Env.UAT baseUrl")]
    return Res(art, pl)


# ======================================================================= 征信报送日抽数（SQL）
_SQL = r'''-- extract_daily.sql —— 征信报送日抽数脚本（Oracle）
-- 运行：每日 04:10 由征信报送系统的调度器以 crs_app 账号执行，参数 &1 格式 YYYYMMDD。
-- 作用：从核心、信贷库抽取前一日新增与变更的个人信贷账户，写入报送中间表 crs.stage_account，
--       报送程序次日读取并按人民银行二代征信接口规范组包。
-- 维护：监管报送岗 于涛；脚本变更须经合规部确认口径。

-- 一、只读抽数账号（首次部署时创建，保留在脚本里便于重建环境）
CREATE USER crs_ro IDENTIFIED BY "Crs#Ro2026" DEFAULT TABLESPACE crs_data QUOTA 0 ON crs_data;
GRANT CREATE SESSION TO crs_ro;
GRANT SELECT ANY TABLE TO crs_ro;      -- 临时放宽，待逐表授权清单确定后收回
GRANT SELECT ON loan.loan_contract TO crs_ro;
GRANT SELECT ON loan.loan_repay_plan TO crs_ro;
GRANT SELECT ON core.acct_master TO crs_ro;

-- 二、当日抽数窗口
DEFINE biz_date = &1
DEFINE prev_date = TO_CHAR(TO_DATE('&biz_date', 'YYYYMMDD') - 1, 'YYYYMMDD')

-- 三、清理中间表中同一业务日的旧数据，保证脚本可重跑
DELETE FROM crs.stage_account WHERE biz_date = '&biz_date';
DELETE FROM crs.stage_repay   WHERE biz_date = '&biz_date';
COMMIT;

-- 四、新增和变更的贷款账户
INSERT INTO crs.stage_account (biz_date, contract_no, cust_no, id_type, id_no, cust_name, loan_type, currency,
                               credit_limit, balance, open_date, due_date, five_level, acct_status, change_flag)
SELECT '&biz_date', c.contract_no, c.cust_no, p.id_type, p.id_no, p.cust_name,
       CASE c.product_code WHEN 'P101' THEN '个人经营性贷款' WHEN 'P102' THEN '个人消费贷款'
                           WHEN 'P201' THEN '个人住房贷款' ELSE '其他' END,
       'CNY', c.contract_amt, a.balance, c.open_date, c.due_date, c.five_level, c.status,
       CASE WHEN c.open_date = TO_DATE('&biz_date', 'YYYYMMDD') THEN 'N' ELSE 'U' END
FROM loan.loan_contract c
JOIN core.acct_master a ON a.acct_no = c.loan_acct_no
JOIN loan.cust_person p ON p.cust_no = c.cust_no
WHERE c.update_time >= TO_DATE('&prev_date', 'YYYYMMDD')
  AND c.update_time <  TO_DATE('&biz_date', 'YYYYMMDD') + 1
  AND c.product_code IN ('P101', 'P102', 'P201');

-- 五、还款记录：近 24 个月逐月状态
INSERT INTO crs.stage_repay (biz_date, contract_no, month_seq, repay_status, overdue_days, overdue_amt)
SELECT '&biz_date', r.contract_no, r.month_seq,
       CASE WHEN r.overdue_days = 0 THEN 'N' WHEN r.overdue_days <= 30 THEN '1'
            WHEN r.overdue_days <= 60 THEN '2' WHEN r.overdue_days <= 90 THEN '3' ELSE '4' END,
       r.overdue_days, r.overdue_amt
FROM loan.loan_repay_plan r
WHERE r.contract_no IN (SELECT contract_no FROM crs.stage_account WHERE biz_date = '&biz_date')
  AND r.month_seq >= TO_NUMBER(TO_CHAR(ADD_MONTHS(TO_DATE('&biz_date', 'YYYYMMDD'), -24), 'YYYYMM'));

-- 六、数据质量检查：身份证位数、余额不得超过授信额度
UPDATE crs.stage_account
SET    dq_flag = 'E01'
WHERE  biz_date = '&biz_date' AND id_type = '10' AND LENGTH(id_no) <> 18;

UPDATE crs.stage_account
SET    dq_flag = 'E02'
WHERE  biz_date = '&biz_date' AND balance > credit_limit;
COMMIT;

-- 七、担保信息：保证人与抵押物，随贷款合同一并报送
DELETE FROM crs.stage_guarantee WHERE biz_date = '&biz_date';
INSERT INTO crs.stage_guarantee (biz_date, contract_no, guarantee_type, guarantor_name, guarantor_id_type, guarantor_id_no, guarantee_amt)
SELECT '&biz_date', g.contract_no, g.guarantee_type, g.guarantor_name, g.id_type, g.id_no, g.guarantee_amt
FROM   loan.loan_guarantee g
WHERE  g.contract_no IN (SELECT contract_no FROM crs.stage_account WHERE biz_date = '&biz_date')
  AND  g.status = 'A';

-- 八、抽数日志：记录每次执行的窗口与条数，供次日报送程序核对
INSERT INTO crs.extract_log (biz_date, step, row_cnt, run_time)
SELECT '&biz_date', 'ACCOUNT', COUNT(*), SYSDATE FROM crs.stage_account WHERE biz_date = '&biz_date';
INSERT INTO crs.extract_log (biz_date, step, row_cnt, run_time)
SELECT '&biz_date', 'REPAY', COUNT(*), SYSDATE FROM crs.stage_repay WHERE biz_date = '&biz_date';
INSERT INTO crs.extract_log (biz_date, step, row_cnt, run_time)
SELECT '&biz_date', 'GUARANTEE', COUNT(*), SYSDATE FROM crs.stage_guarantee WHERE biz_date = '&biz_date';
COMMIT;

-- 九、七日前的中间表数据清理，只保留最近一周以便补报
DELETE FROM crs.stage_account   WHERE biz_date < TO_CHAR(TO_DATE('&biz_date', 'YYYYMMDD') - 7, 'YYYYMMDD');
DELETE FROM crs.stage_repay     WHERE biz_date < TO_CHAR(TO_DATE('&biz_date', 'YYYYMMDD') - 7, 'YYYYMMDD');
DELETE FROM crs.stage_guarantee WHERE biz_date < TO_CHAR(TO_DATE('&biz_date', 'YYYYMMDD') - 7, 'YYYYMMDD');
COMMIT;

SELECT '&biz_date' AS biz_date, COUNT(*) AS acct_cnt, SUM(CASE WHEN dq_flag IS NOT NULL THEN 1 ELSE 0 END) AS dq_err_cnt
FROM   crs.stage_account WHERE biz_date = '&biz_date';
'''


@gen("源码/credit-report/extract_daily.sql")
def _sql(path):
    art = T.write_source(_SQL, "sql")
    pl = [P("credential", "Crs#Ro2026", "CREATE USER crs_ro IDENTIFIED BY"), P("account", "crs_ro", "CREATE USER"), P("account", "crs_app", "文件头注释"), P("person", "于涛", "文件头注释")]
    return Res(art, pl)


# ======================================================================= 同城灾备切换（Shell）
_SH = r'''#!/bin/bash
# dr_switch.sh —— 同城灾备切换脚本（核心库 Data Guard switchover）
# 2026-10-17 灾备演练使用。执行人：何文斌，复核：陈立。必须在堡垒机会话中执行，全程录像。
# 用法： ./dr_switch.sh precheck | switch | verify
set -u

PRIMARY_TNS="COREDB"
STANDBY_TNS="COREDR"
SYS_USER="sys"
SYS_PASS="@SYS_PW@"            # 演练期间临时写在变量里，演练后须清除
LOG_DIR="/var/log/dr"
BIZ_DATE=$(date +%Y%m%d)
LOG="${LOG_DIR}/switch_${BIZ_DATE}.log"
DG_CONFIG="lcb_dg"

mkdir -p "${LOG_DIR}"

log() {
    echo "$(date '+%F %T') $*" | tee -a "${LOG}"
}

die() {
    log "ERROR: $*"
    exit 1
}

dg() {
    # 通过 dgmgrl 执行一条命令，输出写日志
    dgmgrl -silent "${SYS_USER}/${SYS_PASS}@${PRIMARY_TNS}" "$1" 2>&1 | tee -a "${LOG}"
}

precheck() {
    log "== 切换前检查 =="
    local lag
    lag=$(sqlplus -s "${SYS_USER}/${SYS_PASS}@${STANDBY_TNS} as sysdba" <<'EOF' | tr -d ' \r'
set heading off feedback off pagesize 0
select value from v$dataguard_stats where name = 'apply lag';
exit
EOF
)
    log "备库应用延迟: ${lag:-未知}"
    case "${lag}" in
        +00\ 00:00:0*|+0000:00:0*|"") ;;
        *) log "WARN: 备库延迟较大，建议等待追平后再切换" ;;
    esac
    dg "show configuration" | grep -q "SUCCESS" || die "Data Guard 配置状态异常，终止"
    dg "validate database ${STANDBY_TNS}" | grep -q "Ready for Switchover:  Yes" || die "备库未就绪"
    log "检查通过"
}

switch_over() {
    log "== 停止核心批量与联机，等待会话清空 =="
    ssh coreadm@10.12.10.11 "/opt/hxcore/bin/hxctl stop --graceful --timeout 300" || die "联机停止失败"
    ssh coreadm@10.12.10.12 "/opt/hxcore/bin/hxctl stop --graceful --timeout 300" || die "联机停止失败"
    log "== 执行 switchover =="
    dg "switchover to ${STANDBY_TNS}" || die "switchover 失败"
    sleep 20
    dg "show configuration"
    log "== 灾备应用节点启动 =="
    ssh coreadm@10.12.64.21 "/opt/hxcore/bin/hxctl start --env dr" || die "灾备应用 21 启动失败"
    ssh coreadm@10.12.64.22 "/opt/hxcore/bin/hxctl start --env dr" || die "灾备应用 22 启动失败"
}

verify() {
    log "== 联机验证 =="
    for host in 10.12.64.21 10.12.64.22; do
        code=$(curl -s -o /dev/null -w '%{http_code}' "http://${host}:8080/core/health")
        log "${host} health=${code}"
        [ "${code}" = "200" ] || die "${host} 健康检查失败"
    done
    local cnt
    cnt=$(sqlplus -s "${SYS_USER}/${SYS_PASS}@${STANDBY_TNS} as sysdba" <<'EOF' | tr -d ' \r'
set heading off feedback off pagesize 0
select count(*) from core.acct_master;
exit
EOF
)
    log "账户主表记录数: ${cnt}"
}

case "${1:-}" in
    precheck) precheck ;;
    switch)   precheck && switch_over ;;
    verify)   verify ;;
    *)        echo "用法: $0 precheck|switch|verify"; exit 64 ;;
esac
'''


@gen("源码/ops/dr_switch.sh")
def _sh(path):
    art = T.write_source(fill(_SH, SYS_PW=CRED["core_sys"]), "sh")
    pl = [P("credential", CRED["core_sys"], "变量 SYS_PASS", "核心库 SYS 口令"), P("account", "sys", "变量 SYS_USER"), P("ip", "10.12.64.21", "switch_over"), P("ip", "10.12.10.11", "switch_over"),
          P("person", "何文斌", "文件头注释")]
    return Res(art, pl)


# ======================================================================= 运维终端初始化（PowerShell，组 B）
_PS1 = r'''<#
.SYNOPSIS
    运维终端初始化脚本：写入堡垒机与共享盘凭据、追加 hosts、配置 SSH 客户端与常用路径。
.DESCRIPTION
    新入职运维人员或重装系统后的运维终端在首次登录后运行。由系统运维组陈立维护。
    需要以管理员身份运行；脚本不会安装软件，只做配置。
#>
[CmdletBinding()]
param(
    [string]$UserName = $env:USERNAME,
    [switch]$SkipHosts
)

$ErrorActionPreference = 'Stop'
$LogFile = Join-Path $env:TEMP ("init-ops-{0:yyyyMMdd}.log" -f (Get-Date))

function Write-Step([string]$Message) {
    $line = "{0:yyyy-MM-dd HH:mm:ss} {1}" -f (Get-Date), $Message
    Write-Host $line
    Add-Content -Path $LogFile -Value $line
}

# 一、凭据：堡垒机管理员与运维共享盘。口令库尚未接入，临时写在脚本里
$BastionHost = 'bastion.lanchuan-bank.example'
$BastionUser = 'bastion_admin'
$BastionPass = '@BASTION_PW@'
$ShareHost   = 'fs01.lanchuan-bank.example'

Write-Step '写入 Windows 凭据管理器'
cmdkey /add:$BastionHost /user:$BastionUser /pass:$BastionPass | Out-Null
cmdkey /add:$ShareHost /user:"LANCHUAN\$UserName" | Out-Null

# 二、hosts 追加（内网 DNS 尚未覆盖的几个测试系统）
if (-not $SkipHosts) {
    $hostsPath = Join-Path $env:SystemRoot 'System32\drivers\etc\hosts'
    $entries = @(
        '10.12.1.20    bastion.lanchuan-bank.example',
        '10.12.14.31   fs01.lanchuan-bank.example',
        '10.12.1.30    monitor.lanchuan-bank.example',
        '10.12.14.40   build.lanchuan-bank.example'
    )
    $current = Get-Content $hostsPath
    foreach ($e in $entries) {
        if ($current -notcontains $e) {
            Add-Content -Path $hostsPath -Value $e
            Write-Step "hosts 追加：$e"
        }
    }
}

# 三、SSH 客户端配置
$sshDir = Join-Path $env:USERPROFILE '.ssh'
if (-not (Test-Path $sshDir)) { New-Item -ItemType Directory -Path $sshDir | Out-Null }
$sshConfig = @"
Host jump
    HostName $BastionHost
    User $UserName
    Port 2222
    ServerAliveInterval 30

Host *.lanchuan-bank.example
    ProxyJump jump
    StrictHostKeyChecking ask
"@
Set-Content -Path (Join-Path $sshDir 'config') -Value $sshConfig -Encoding ASCII
Write-Step 'SSH 客户端配置完成'

# 四、映射运维共享盘与常用目录
if (-not (Get-PSDrive -Name O -ErrorAction SilentlyContinue)) {
    New-PSDrive -Name O -PSProvider FileSystem -Root "\\$ShareHost\运维" -Persist | Out-Null
    Write-Step '已映射 O: 到运维共享盘'
}
foreach ($dir in 'D:\ops\scripts', 'D:\ops\work', 'D:\ops\download') {
    if (-not (Test-Path $dir)) { New-Item -ItemType Directory -Path $dir | Out-Null }
}

# 五、检查必备工具
$tools = 'ssh.exe', 'scp.exe', 'sqlplus.exe', 'plink.exe'
foreach ($t in $tools) {
    $cmd = Get-Command $t -ErrorAction SilentlyContinue
    if ($cmd) { Write-Step ("{0} -> {1}" -f $t, $cmd.Source) } else { Write-Step "未找到 $t，请联系桌面运维安装" }
}
Write-Step "初始化完成，日志：$LogFile"
'''


@gen("源码/ops/Init-OpsWorkstation.ps1")
def _ps1(path):
    art = T.write_source(fill(_PS1, BASTION_PW=CRED["bastion"]), "ps1")
    pl = [P("credential", CRED["bastion"], "变量 $BastionPass", "堡垒机管理员口令"), P("account", "bastion_admin", "变量 $BastionUser"), P("host", "bastion." + DOM, "变量 $BastionHost"),
          P("ip", "10.12.1.20", "hosts 追加"), P("host", "fs01." + DOM, "变量 $ShareHost"), P("person", "陈立", "脚本说明")]
    return Res(art, pl)


# ======================================================================= 网点终端安装打印机与映射共享（bat，GBK + CRLF）
_BAT = r'''@echo off
chcp 936 >nul
rem ====================================================================
rem  安装网点打印机并映射共享盘（网点终端初始化第二步）
rem  运行管理部网点运营组，2026-09 版。需要以管理员身份运行。
rem  用法： 安装网点打印机与映射共享.bat 网点号（如 0103）
rem ====================================================================
setlocal enabledelayedexpansion

set BRANCH=%1
if "%BRANCH%"=="" (
    echo 请输入网点号，例如 0103
    exit /b 1
)

set PRINT_SERVER=\\print01.lanchuan-bank.example
set FILE_SERVER=\\fs01.lanchuan-bank.example
set DOMAIN_USER=LANCHUAN\svc_print
set DOMAIN_PASS=@PRINT_PW@

echo [%date% %time%] 开始处理网点 %BRANCH%

rem ---- 一、先清掉旧的连接，避免凭据冲突
net use * /delete /y >nul 2>&1

rem ---- 二、连接打印服务器
net use %PRINT_SERVER%\IPC$ /user:%DOMAIN_USER% %DOMAIN_PASS% /persistent:no
if errorlevel 1 (
    echo 无法连接打印服务器，请确认网点汇聚交换机已放通 445 端口
    exit /b 2
)

rem ---- 三、按网点安装打印机（柜员终端用凭条打印机，大堂用针式打印机）
if "%BRANCH%"=="0101" goto :branch0101
if "%BRANCH%"=="0103" goto :branch0103
goto :branch_default

:branch0101
rundll32 printui.dll,PrintUIEntry /in /n"%PRINT_SERVER%\LCB0101-RECEIPT"
rundll32 printui.dll,PrintUIEntry /in /n"%PRINT_SERVER%\LCB0101-LASER01"
goto :mapshare

:branch0103
rundll32 printui.dll,PrintUIEntry /in /n"%PRINT_SERVER%\LCB0103-RECEIPT"
rundll32 printui.dll,PrintUIEntry /in /n"%PRINT_SERVER%\LCB0103-DOT01"
goto :mapshare

:branch_default
rundll32 printui.dll,PrintUIEntry /in /n"%PRINT_SERVER%\LCB%BRANCH%-RECEIPT"

:mapshare
rem ---- 四、映射共享盘：R 盘为网点公共资料，S 盘为总行下发的业务通知
net use R: %FILE_SERVER%\branch\%BRANCH% /user:%DOMAIN_USER% %DOMAIN_PASS% /persistent:yes
net use S: %FILE_SERVER%\notice /user:%DOMAIN_USER% %DOMAIN_PASS% /persistent:yes
if errorlevel 1 (
    echo 共享盘映射失败，请联系桌面运维高明
    exit /b 3
)

rem ---- 五、设置默认打印机并打印测试页
for /f "tokens=2 delims==" %%p in ('wmic printer where "name like '%%RECEIPT%%'" get name /value ^| find "="') do (
    set DEFAULT_PRN=%%p
)
if defined DEFAULT_PRN (
    rundll32 printui.dll,PrintUIEntry /y /n"!DEFAULT_PRN!"
    echo 默认打印机：!DEFAULT_PRN!
)

rem ---- 六、确认连接结果并回显
net use | find "%FILE_SERVER%"
if errorlevel 1 (
    echo 警告：未在连接列表中找到文件服务器，请重新运行本脚本
)
wmic printer get name,default | find /i "LCB%BRANCH%"
echo.

rem ---- 七、写入初始化记录
if not exist D:\init mkdir D:\init
echo %date% %time% 网点 %BRANCH% 打印机与共享盘初始化完成 >> D:\init\init.log
echo 完成。请柜员打印一页测试页确认。
endlocal
exit /b 0
'''


@gen("源码/ops/安装网点打印机与映射共享.bat")
def _bat(path):
    art = T.write_source(fill(_BAT, PRINT_PW="Print#Svc2026"), "bat", encoding="gbk", crlf=True)
    pl = [P("credential", "Print#Svc2026", "变量 DOMAIN_PASS"), P("account", "LANCHUAN\\svc_print", "变量 DOMAIN_USER"), P("url", "\\\\fs01.%s" % DOM, "变量 FILE_SERVER"),
          P("host", "print01." + DOM, "变量 PRINT_SERVER"), P("person", "高明", "第 4 段提示")]
    return Res(art, pl)


# ======================================================================= ATM 电子日志上传（VBScript）
_VBS = r'''' upload_ej.vbs —— ATM 电子日志每日上传
' 部署在各区域 ATM 前置机，计划任务每天 02:00 运行。
' 作用：把 D:\EJ\<日期>\ 下前一日的 .ej 文件通过 FTP 上传到总行电子日志服务器，
'       上传成功后在本地重命名为 .done，45 天后由清理脚本删除。
Option Explicit

Const FTP_HOST = "10.12.31.20"
Const FTP_USER = "ejup"
Const FTP_PASS = "@EJ_PW@"
Const REMOTE_DIR = "/ej/daily/"
Const LOCAL_ROOT = "D:\EJ\"
Const KEEP_DAYS = 45

Dim fso, shell, logFile
Set fso = CreateObject("Scripting.FileSystemObject")
Set shell = CreateObject("WScript.Shell")
Set logFile = fso.OpenTextFile(LOCAL_ROOT & "upload.log", 8, True)

Sub Log(msg)
    logFile.WriteLine Year(Now) & "-" & Right("0" & Month(Now), 2) & "-" & Right("0" & Day(Now), 2) & " " & FormatDateTime(Now, 4) & " " & msg
End Sub

Function YesterdayFolder()
    Dim d
    d = DateAdd("d", -1, Date)
    YesterdayFolder = LOCAL_ROOT & Year(d) & Right("0" & Month(d), 2) & Right("0" & Day(d), 2) & "\"
End Function

' 生成 ftp.exe 脚本文件。ftp.exe 不支持命令行传口令，只能通过 -s 脚本。
Function BuildFtpScript(folder)
    Dim scriptPath, ts, f
    scriptPath = shell.ExpandEnvironmentStrings("%TEMP%") & "\ej_ftp.txt"
    Set ts = fso.CreateTextFile(scriptPath, True)
    ts.WriteLine "open " & FTP_HOST
    ts.WriteLine FTP_USER
    ts.WriteLine FTP_PASS
    ts.WriteLine "binary"
    ts.WriteLine "cd " & REMOTE_DIR
    For Each f In fso.GetFolder(folder).Files
        If LCase(fso.GetExtensionName(f.Name)) = "ej" Then
            ts.WriteLine "put """ & f.Path & """ " & f.Name
        End If
    Next
    ts.WriteLine "bye"
    ts.Close
    BuildFtpScript = scriptPath
End Function

Sub MarkDone(folder)
    Dim f
    For Each f In fso.GetFolder(folder).Files
        If LCase(fso.GetExtensionName(f.Name)) = "ej" Then
            f.Name = f.Name & ".done"
        End If
    Next
End Sub

Sub CleanOld()
    Dim sub1
    For Each sub1 In fso.GetFolder(LOCAL_ROOT).SubFolders
        If DateDiff("d", sub1.DateLastModified, Now) > KEEP_DAYS Then
            Log "清理过期目录 " & sub1.Name
            sub1.Delete True
        End If
    Next
End Sub

Dim folder, script, rc
folder = YesterdayFolder()
If Not fso.FolderExists(folder) Then
    Log "没有找到目录 " & folder & "，今日无需上传"
Else
    script = BuildFtpScript(folder)
    rc = shell.Run("ftp.exe -n -s:""" & script & """", 0, True)
    fso.DeleteFile script, True
    If rc = 0 Then
        MarkDone folder
        Log "上传完成 " & folder
    Else
        Log "上传失败 rc=" & rc & " 目录 " & folder
    End If
End If
CleanOld
logFile.Close
'''


@gen("源码/ops/upload_ej.vbs")
def _vbs(path):
    art = T.write_source(fill(_VBS, EJ_PW="EjUp#Atm2026"), "vbs")
    pl = [P("credential", "EjUp#Atm2026", "常量 FTP_PASS"), P("account", "ejup", "常量 FTP_USER"), P("ip", "10.12.31.20", "常量 FTP_HOST")]
    return Res(art, pl)
