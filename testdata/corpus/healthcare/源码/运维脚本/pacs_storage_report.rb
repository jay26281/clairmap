#!/usr/bin/env ruby
# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
# encoding: utf-8
#
# 每周一 07:30 由 cron 调用，统计上周 PACS 影像存储增长，按设备类型汇总后邮件通报。
# 罗文 2023-11，影像量增长比预想快，用这个脚本提前看趋势，决定什么时候扩容。
require 'pg'
require 'net/smtp'
require 'date'

DB = {
  host: '10.121.20.41', port: 5432, dbname: 'pacsdb',
  user: 'pacs_app', password: 'Pacs@Db2023'
}.freeze

SMTP_HOST = 'smtp.linlan-hospital.example'
SMTP_USER = 'pacs-report@linlan-hospital.example'
SMTP_PASS = 'Pacs#Rpt2023'
TO = ['luowen@linlan-hospital.example', 'liuyang@linlan-hospital.example'].freeze

CAPACITY_TB = 48.0

def week_range(today = Date.today)
  monday = today - ((today.wday + 6) % 7)
  [monday - 7, monday]
end

def usage_by_modality(conn, from, to)
  sql = <<~SQL
    select modality, count(*) as studies, coalesce(sum(storage_bytes), 0) as bytes
      from study
     where study_date >= $1 and study_date < $2
     group by modality
     order by bytes desc
  SQL
  conn.exec_params(sql, [from.to_s, to.to_s]).map do |row|
    { modality: row['modality'], studies: row['studies'].to_i, gb: row['bytes'].to_f / (1024**3) }
  end
end

def total_used_tb(conn)
  r = conn.exec('select coalesce(sum(storage_bytes), 0) as b from study').first
  r['b'].to_f / (1024**4)
end

def format_report(rows, used_tb, from, to)
  lines = []
  lines << "PACS 影像存储周报（#{from} 至 #{to - 1}）"
  lines << ''
  lines << format('%-8s %8s %12s', '设备类型', '检查数', '新增(GB)')
  rows.each { |r| lines << format('%-8s %8d %12.1f', r[:modality], r[:studies], r[:gb]) }
  total_gb = rows.sum { |r| r[:gb] }
  lines << ''
  lines << format('合计新增 %.1f GB，累计占用 %.2f TB / %.0f TB（%.1f%%）', total_gb, used_tb, CAPACITY_TB, used_tb / CAPACITY_TB * 100)
  weeks_left = total_gb > 0 ? ((CAPACITY_TB * 0.9 - used_tb) * 1024 / total_gb) : 999
  lines << format('按近期增速估算，约 %.0f 周后达到 90%% 严重阈值。', weeks_left)
  lines.join("\n")
end

def send_mail(body)
  msg = <<~MAIL
    From: PACS 周报 <#{SMTP_USER}>
    To: #{TO.join(', ')}
    Subject: =?UTF-8?B?#{['PACS 影像存储周报'].pack('m0')}?=
    Content-Type: text/plain; charset=UTF-8

    #{body}
  MAIL
  Net::SMTP.start(SMTP_HOST, 25, 'linlan-hospital.example', SMTP_USER, SMTP_PASS, :login) do |smtp|
    smtp.send_message(msg, SMTP_USER, TO)
  end
end

# 告警级别：按累计占用比例分三档，80% 提示扩容立项，90% 要求本周内完成扩容
def alert_level(used_tb)
  pct = used_tb / CAPACITY_TB * 100
  return 'critical' if pct >= 90
  return 'warning' if pct >= 80
  'normal'
end

# 各设备类型新增量占比，便于看是哪类设备在拉高增长
def modality_share(rows)
  total = rows.sum { |r| r[:gb] }
  return [] if total.zero?
  rows.map { |r| format('  %-8s %5.1f%%', r[:modality], r[:gb] / total * 100) }
end

# 单类设备一周新增超过 600 GB 时，多半是设备重复推送或 MR 序列配置过大
def growth_warning(rows)
  big = rows.select { |r| r[:gb] > 600 }
  return nil if big.empty?
  "以下设备类型本周新增超过 600 GB：#{big.map { |r| r[:modality] }.join(', ')}，请核对是否存在重复推送。"
end

# 本周没有任何检查入库时通常是 DICOM 接收服务异常，单独提示
def silent_modalities(rows, expected = %w[CT MR DR US])
  seen = rows.map { |r| r[:modality] }
  expected - seen
end

conn = PG.connect(DB)
from, to = week_range
rows = usage_by_modality(conn, from, to)
used = total_used_tb(conn)
report = format_report(rows, used, from, to)
report += "\n\n存储告警级别：#{alert_level(used)}"
report += "\n设备类型新增占比：\n" + modality_share(rows).join("\n")
tip = growth_warning(rows)
report += "\n" + tip if tip
quiet = silent_modalities(rows)
report += "\n本周无检查入库的设备类型：#{quiet.join(', ')}，请确认 DICOM 接收服务。" unless quiet.empty?
puts report
send_mail(report)
conn.close
