#!/usr/bin/env ruby
# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
# cert_check.rb —— 检查对外服务证书到期时间，30 天内到期发邮件提醒信息中心。
require 'openssl'
require 'socket'
require 'net/smtp'
require 'date'

TARGETS = [
  ['vpn.kunyu-energy.example', 443],
  ['erp.kunyu-energy.example', 443],
  ['patrol.kunyu-energy.example', 443],
  ['assess.kunyu-energy.example', 443],
  ['bastion.kunyu-energy.example', 443],
].freeze

SMTP_HOST = 'mail.kunyu-energy.example'
SMTP_PORT = 587
SMTP_USER = 'certbot@kunyu-energy.example'
SMTP_PASS = 'CertBot#Mail2025'
MAIL_TO = ['bai.yu@kunyu-energy.example', 'zou.zihan@kunyu-energy.example'].freeze
WARN_DAYS = 30

def fetch_cert(host, port)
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
  warn "#{host}: #{e.message}"
  nil
end

def days_left(cert)
  ((cert.not_after - Time.now) / 86_400).floor
end

def build_report
  rows = []
  TARGETS.each do |host, port|
    cert = fetch_cert(host, port)
    if cert.nil?
      rows << [host, '无法连接', nil]
      next
    end
    rows << [host, cert.not_after.strftime('%Y-%m-%d'), days_left(cert)]
  end
  rows
end

def format_mail(rows)
  lines = rows.map do |host, until_date, left|
    left.nil? ? "#{host}  #{until_date}" : format('%-32s %s  剩余 %d 天', host, until_date, left)
  end
  <<~MAIL
    From: #{SMTP_USER}
    To: #{MAIL_TO.join(', ')}
    Subject: =?UTF-8?B?#{['证书到期提醒'].pack('m0')}?=
    Content-Type: text/plain; charset=UTF-8

    以下证书将在 #{WARN_DAYS} 天内到期：

    #{lines.join("\n")}
  MAIL
end

def send_mail(body)
  smtp = Net::SMTP.new(SMTP_HOST, SMTP_PORT)
  smtp.enable_starttls
  smtp.start('kunyu-energy.example', SMTP_USER, SMTP_PASS, :login) do |s|
    s.send_message(body, SMTP_USER, MAIL_TO)
  end
end

def print_table(rows)
  rows.each do |host, until_date, left|
    status = left.nil? ? '失败' : (left <= WARN_DAYS ? '即将到期' : '正常')
    puts format('%-32s %-12s %s', host, until_date, status)
  end
end

rows = build_report
print_table(rows) if ARGV.include?('--verbose')
soon = rows.select { |_, _, left| left.nil? || left <= WARN_DAYS }
if soon.empty?
  puts '没有即将到期的证书'
  exit 0
end
puts format_mail(soon)
send_mail(format_mail(soon)) unless ARGV.include?('--dry-run')
