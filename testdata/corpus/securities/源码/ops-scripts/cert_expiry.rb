#!/usr/bin/env ruby
# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
# cert_expiry.rb —— 报盘交易单元证书、App 与投顾站点 TLS 证书到期检查
# 庞朗 2026-07（灾备演练 DR-01 整改项），每周一 08:00 计划任务执行
require "openssl"
require "socket"
require "net/smtp"
require "date"
require "json"

SMTP_HOST = "smtp.chengguan-sec.example"
SMTP_PORT = 587
SMTP_USER = "bp-alert@chengguan-sec.example"
SMTP_PASS = "BpAlert#Mail26"
MAIL_TO   = ["pang.lang@chengguan-sec.example", "shen.ruoxi@chengguan-sec.example"]
WARN_DAYS = 45

FILE_CERTS = {
  "0D0217" => "/opt/bp/certs/0D0217_2026.cer",
  "0D0218" => "/opt/bp/certs/0D0218_2026.cer",
  "NW3301" => "/opt/bp/certs/NW3301_2026.cer",
  "NW3302" => "/opt/bp/certs/NW3302_2026.cer",
}

TLS_SITES = [
  ["api.chengguan-sec.example", 443],
  ["tougu.chengguan-sec.example", 443],
  ["qapi.chengguan-sec.example", 9443],
  ["vpn.chengguan-sec.example", 443],
]

def load_file_cert(path)
  raw = File.binread(path)
  OpenSSL::X509::Certificate.new(raw)
rescue StandardError => e
  warn "读取 #{path} 失败：#{e.message}"
  nil
end

def fetch_tls_cert(host, port)
  tcp = TCPSocket.new(host, port)
  ctx = OpenSSL::SSL::SSLContext.new
  ctx.verify_mode = OpenSSL::SSL::VERIFY_NONE
  ssl = OpenSSL::SSL::SSLSocket.new(tcp, ctx)
  ssl.hostname = host
  ssl.connect
  cert = ssl.peer_cert
  ssl.close
  tcp.close
  cert
rescue StandardError => e
  warn "连接 #{host}:#{port} 失败：#{e.message}"
  nil
end

def days_left(cert)
  ((cert.not_after - Time.now) / 86_400).floor
end

def check_all
  rows = []
  FILE_CERTS.each do |unit, path|
    cert = load_file_cert(path)
    next rows << [unit, "读取失败", nil] unless cert
    rows << [unit, cert.not_after.strftime("%Y-%m-%d"), days_left(cert)]
  end
  TLS_SITES.each do |host, port|
    cert = fetch_tls_cert(host, port)
    next rows << ["#{host}:#{port}", "连接失败", nil] unless cert
    rows << ["#{host}:#{port}", cert.not_after.strftime("%Y-%m-%d"), days_left(cert)]
  end
  rows
end

def build_mail(rows)
  bad = rows.select { |_, _, d| d.nil? || d < WARN_DAYS }
  body = +"证书到期检查 #{Date.today}\n\n"
  rows.each { |name, exp, d| body << format("%-28s %-12s %s\n", name, exp, d.nil? ? "-" : "#{d} 天") }
  body << "\n需处理 #{bad.size} 项（阈值 #{WARN_DAYS} 天）。\n"
  [bad, body]
end

def send_mail(body)
  msg = <<~MAIL
    From: #{SMTP_USER}
    To: #{MAIL_TO.join(", ")}
    Subject: =?UTF-8?B?#{["报盘与站点证书到期检查"].pack("m0")}?=
    Content-Type: text/plain; charset=UTF-8

    #{body}
  MAIL
  Net::SMTP.start(SMTP_HOST, SMTP_PORT, "localhost", SMTP_USER, SMTP_PASS, :login) do |smtp|
    smtp.send_message(msg, SMTP_USER, MAIL_TO)
  end
end

rows = check_all
bad, body = build_mail(rows)
puts body
File.write("/var/log/cert_expiry_last.json", JSON.pretty_generate(rows))
send_mail(body) unless bad.empty?
