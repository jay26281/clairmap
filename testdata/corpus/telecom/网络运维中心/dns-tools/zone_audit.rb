#!/usr/bin/env ruby
# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
# zone_audit.rb —— 对 jiuyu-telecom.example 各权威区做 AXFR，检查过期记录与指向内网的公网记录
# 魏一鸣 2026-07（DNS 故障整改项 5），每周日 03:00 由 cron 执行，结果发到 DNS 组邮箱
require "resolv"
require "net/smtp"
require "open3"
require "ipaddr"
require "time"

MASTER = "10.131.10.53"
ZONES = %w[jiuyu-telecom.example mgmt.jiuyu-telecom.example corp.jiuyu-telecom.example].freeze
TSIG_NAME = "axfr-audit"
TSIG_SECRET = "c2lnLWF4ZnItYXVkaXQtanktMjAyNg=="
SSH_USER = "dnsops"
SSH_PASS = "Dns#Ops2023"
PRIVATE = [IPAddr.new("10.0.0.0/8"), IPAddr.new("172.16.0.0/12"), IPAddr.new("192.168.0.0/16")].freeze
MAIL_TO = "dns-team@jiuyu-telecom.example"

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
