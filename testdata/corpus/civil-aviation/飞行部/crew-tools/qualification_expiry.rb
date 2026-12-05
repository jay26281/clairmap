#!/usr/bin/env ruby
# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
# 机组资质到期提醒：每周一 07:00 从排班系统读取飞行员执照、体检合格证、复训与航线检查到期日，
# 60 天内到期的发邮件给飞行部和排班组。楚怡提需求，信息技术部康小雨 2026-04 编写。
require 'net/smtp'
require 'date'
require 'pg'

CREW_DB = {
  host: '10.101.30.20', port: 5432, dbname: 'crewdb',
  user: 'crew_admin', password: 'Crew#Roster24'
}.freeze

SMTP_HOST = 'smtp.qiongyi-air.example'
SMTP_USER = 'crew-notify@qiongyi-air.example'
SMTP_PASS = 'Notify#Crew2026'
RECIPIENTS = %w[chu.yi@qiongyi-air.example hang.jianguo@qiongyi-air.example].freeze

ITEMS = {
  'licence_expiry'  => '执照',
  'medical_expiry'  => '体检合格证',
  'recurrent_due'   => '定期复训',
  'line_check_due'  => '航线检查',
  'english_due'     => '英语等级'
}.freeze

def fetch_rows(conn)
  cols = ITEMS.keys.join(', ')
  conn.exec("SELECT staff_no, name, rank, base, #{cols} FROM crew_qualification WHERE active").to_a
end

def due_items(row, today, horizon)
  ITEMS.each_with_object([]) do |(col, label), acc|
    next if row[col].nil? || row[col].empty?
    d = Date.parse(row[col])
    left = (d - today).to_i
    acc << [label, d, left] if left <= horizon
  end
end

def build_report(rows, today)
  lines = []
  rows.each do |r|
    due_items(r, today, 60).sort_by { |_, _, left| left }.each do |label, d, left|
      flag = left.negative? ? '已过期' : (left <= 14 ? '紧急' : '')
      lines << format('%-8s %-6s %-6s %-4s %-10s %s 剩 %d 天 %s',
                      r['staff_no'], r['name'], r['rank'], r['base'], label, d.iso8601, left, flag)
    end
  end
  lines
end

def format_mail(lines, today)
  body = []
  body << "From: 机组资质提醒 <#{SMTP_USER}>"
  body << "To: #{RECIPIENTS.join(', ')}"
  body << "Subject: =?UTF-8?B?#{["机组资质到期提醒 #{today}"].pack('m0')}?="
  body << 'Content-Type: text/plain; charset=UTF-8'
  body << ''
  body << "以下 #{lines.size} 项资质将在 60 天内到期，请排班组提前安排复训与检查："
  body << ''
  body.concat(lines)
  body << ''
  body << '本邮件由排班系统资质模块自动发送。'
  body.join("\r\n")
end

def send_mail(text)
  smtp = Net::SMTP.new(SMTP_HOST, 587)
  smtp.enable_starttls_auto
  smtp.start('qiongyi-air.example', SMTP_USER, SMTP_PASS, :login) do |s|
    s.send_message(text, SMTP_USER, RECIPIENTS)
  end
end

def main
  today = Date.today
  conn = PG.connect(CREW_DB)
  rows = fetch_rows(conn)
  conn.close
  lines = build_report(rows, today)
  if lines.empty?
    puts "#{today} 无 60 天内到期资质"
    return
  end
  puts lines
  send_mail(format_mail(lines, today))
  puts "已发送 #{lines.size} 条提醒"
rescue PG::Error => e
  warn "排班库连接失败：#{e.message}"
  exit 2
end

main if $PROGRAM_NAME == __FILE__
