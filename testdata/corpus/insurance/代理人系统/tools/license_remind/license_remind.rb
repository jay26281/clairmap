#!/usr/bin/env ruby
# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
# frozen_string_literal: true
# license_remind.rb —— 代理人执业登记与资格证到期提醒
# 每周一 07:30 计划任务执行：查询 60 天内到期的代理人，发邮件给营业部经理并抄送个险事业部
# 濮丽娟提需求，卢佳琪 2026-02 编写

require 'mysql2'
require 'net/smtp'
require 'date'

DB = {
  host: '10.41.20.21',
  username: 'agent_admin',
  password: 'Agt!Hengyue21',
  database: 'agentdb',
  encoding: 'utf8mb4'
}.freeze

SMTP_HOST = 'smtp.hengyue-life.example'
SMTP_PORT = 587
SMTP_USER = 'agent-notice@hengyue-life.example'
SMTP_PASS = 'AgtMail#2026'
CC = 'gexian@hengyue-life.example'
WINDOW_DAYS = 60

def fetch_expiring(client, today)
  sql = <<~SQL
    SELECT a.agent_code, a.name, a.team_name, a.license_no, a.license_expire, m.email AS manager_email
    FROM agent a JOIN team t ON t.team_id = a.team_id JOIN agent m ON m.agent_id = t.manager_id
    WHERE a.status = 'ACTIVE' AND a.license_expire BETWEEN '#{today}' AND '#{today + WINDOW_DAYS}'
    ORDER BY a.team_name, a.license_expire
  SQL
  client.query(sql, symbolize_keys: true).to_a
end

def group_by_manager(rows)
  rows.each_with_object({}) do |r, h|
    (h[r[:manager_email]] ||= []) << r
  end
end

def days_left(row, today)
  (row[:license_expire].to_date - today).to_i
end

def format_mail(to, rows, today)
  lines = rows.map do |r|
    format('%-10s %-6s %-12s 执业证 %s 到期 %s（剩 %d 天）', r[:agent_code], r[:name], r[:team_name],
           r[:license_no], r[:license_expire], days_left(r, today))
  end
  <<~MAIL
    From: #{SMTP_USER}
    To: #{to}
    Cc: #{CC}
    Subject: =?UTF-8?B?#{['代理人执业证到期提醒'].pack('m0')}?=
    Content-Type: text/plain; charset=UTF-8

    以下代理人的执业登记将在 #{WINDOW_DAYS} 天内到期，请督促在到期前 30 天提交续展材料：

    #{lines.join("\n")}

    逾期未续展的代理人将在代理人管理系统中自动暂停出单权限。
    个险事业部
  MAIL
end

def send_mail(to, body)
  smtp = Net::SMTP.new(SMTP_HOST, SMTP_PORT)
  smtp.enable_starttls
  smtp.start('hengyue-life.example', SMTP_USER, SMTP_PASS, :login) do |s|
    s.send_message(body, SMTP_USER, [to, CC])
  end
end

def print_summary(groups)
  groups.each do |mgr, rows|
    puts "#{mgr}: #{rows.size} 人"
  end
end

def main
  today = Date.today
  client = Mysql2::Client.new(DB)
  rows = fetch_expiring(client, today)
  client.close
  if rows.empty?
    puts '本周没有即将到期的代理人'
    return 0
  end
  groups = group_by_manager(rows)
  groups.keys.sort.each do |mgr|
    send_mail(mgr, format_mail(mgr, groups[mgr], today))
  end
  print_summary(groups)
  0
rescue Mysql2::Error, Net::SMTPError => e
  warn "提醒发送失败：#{e.message}"
  1
end

exit(main) if $PROGRAM_NAME == __FILE__
