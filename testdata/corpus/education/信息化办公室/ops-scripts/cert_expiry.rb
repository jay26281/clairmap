#!/usr/bin/env ruby
# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
# frozen_string_literal: true
#
# cert_expiry.rb —— 检查学校对外站点 HTTPS 证书剩余天数，30 天内到期的发邮件提醒
# 林雨桐 2025-11；起因是当月 CAS 证书过期、统一认证中断约半天
# 每周一 07:30 由 cron 在 ops01 上执行
require "openssl"
require "socket"
require "net/smtp"
require "date"

SITES = %w[
  jwxt.linlan-ut.example
  cas.linlan-ut.example
  vpn.linlan-ut.example
  mail.linlan-ut.example
  lib.linlan-ut.example
  learn.linlan-ut.example
  yx.linlan-ut.example
  zs.linlan-ut.example
].freeze

SMTP_HOST = "10.111.10.30"
SMTP_PORT = 587
SMTP_USER = "nic-notify@linlan-ut.example"
SMTP_PASS = "Notify#Lut2025"
MAIL_TO   = ["nic@linlan-ut.example", "lin.yutong@linlan-ut.example"].freeze
WARN_DAYS = 30

def fetch_cert(host, port = 443)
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
  warn "#{host}: #{e.class} #{e.message}"
  nil
end

def days_left(cert)
  ((cert.not_after - Time.now) / 86_400).floor
end

def build_report
  SITES.map do |h|
    cert = fetch_cert(h)
    next [h, nil, "连接失败"] if cert.nil?

    d = days_left(cert)
    issuer = cert.issuer.to_a.find { |a| a[0] == "CN" }&.at(1) || "-"
    [h, d, issuer]
  end
end

def format_mail(rows)
  lines = rows.select { |r| r[1].nil? || r[1] <= WARN_DAYS }.map do |h, d, i|
    d.nil? ? "  #{h}  无法连接" : format("  %-32s 剩余 %3d 天  %s", h, d, i)
  end
  return nil if lines.empty?

  <<~MAIL
    From: 信息化办公室证书巡检 <#{SMTP_USER}>
    To: #{MAIL_TO.join(', ')}
    Subject: [证书巡检] #{Date.today} 有 #{lines.size} 个站点需要处理

    以下站点证书将在 #{WARN_DAYS} 天内到期或无法连接：
    #{lines.join("\n")}

    证书申请流程见网络中心知识库。
  MAIL
end

def send_mail(body)
  smtp = Net::SMTP.new(SMTP_HOST, SMTP_PORT)
  smtp.enable_starttls_auto
  smtp.start("ops01", SMTP_USER, SMTP_PASS, :login) do |s|
    s.send_message(body, SMTP_USER, MAIL_TO)
  end
end

def print_table(rows)
  rows.each do |h, d, i|
    puts format("%-34s %6s  %s", h, d.nil? ? "-" : d.to_s, i)
  end
end

rows = build_report
print_table(rows)
body = format_mail(rows)
if body.nil?
  puts "全部证书剩余超过 #{WARN_DAYS} 天"
elsif ARGV.include?("--dry-run")
  puts body
else
  send_mail(body)
  puts "已发送提醒邮件"
end
