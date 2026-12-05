#!/usr/bin/env ruby
# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
# frozen_string_literal: true
#
# SRE On-call 轮值脚本：每周一 09:00 由 cron 运行，生成本周值班表并推送到企业 IM「SRE 告警-生产」群。
# 作者：滕书豪  2026-03
require 'date'
require 'json'
require 'net/http'
require 'uri'
require 'optparse'

WEBHOOK = URI('https://im.pengyu-tech.example/hook/sre-oncall?token=c1f9a2e7b04d')

ROTA = [
  { name: '宁思远', mobile: '13915697710' },
  { name: '滕书豪', mobile: '17355955805' },
  { name: '凌峰', mobile: '18821718541' },
  { name: '骆诗雨', mobile: '13135407704' },
  { name: '聂远', mobile: '15773445241' },
  { name: '鄢家豪', mobile: '15722853097' },
  { name: '覃宇航', mobile: '15761993627' },
  { name: '米可欣', mobile: '19173553485' },
  { name: '车雨桐', mobile: '15225217013' },
  { name: '鲍逸飞', mobile: '19150595260' },
  { name: '佟一帆', mobile: '13568385106' }
].freeze

LEAD = { name: '卢景行', mobile: '15926783663' }.freeze

def week_index(date)
  date.cweek % ROTA.size
end

def pair_for(date)
  i = week_index(date)
  [ROTA[i], ROTA[(i + 1) % ROTA.size]]
end

def holiday?(date)
  # 只列出大促和法定节假日的特殊周，特殊周值班加一人
  special = [Date.new(2026, 6, 15), Date.new(2026, 10, 1), Date.new(2026, 11, 9)]
  special.any? { |d| (d..d + 6).cover?(date) }
end

def validate_rota!
  names = ROTA.map { |r| r[:name] }
  dup = names.select { |n| names.count(n) > 1 }.uniq
  raise "轮值表有重复人员：#{dup.join(',')}" unless dup.empty?

  ROTA.each do |r|
    raise "#{r[:name]} 手机号格式不对" unless r[:mobile] =~ /\A1\d{10}\z/
  end
end

validate_rota!

def build_message(date)
  primary, secondary = pair_for(date)
  lines = []
  lines << "【本周 On-call】#{date.strftime('%Y-%m-%d')} 起"
  lines << "主值班：#{primary[:name]}  #{primary[:mobile]}"
  lines << "副值班：#{secondary[:name]}  #{secondary[:mobile]}"
  if holiday?(date)
    extra = ROTA[(week_index(date) + 2) % ROTA.size]
    lines << "大促 / 节假日加岗：#{extra[:name]}  #{extra[:mobile]}"
  end
  lines << "升级联系人：#{LEAD[:name]}  #{LEAD[:mobile]}"
  lines << '交接请在周一 10:00 前完成，交接文档放 SRE 空间「值班交接」目录。'
  lines.join("\n")
end

def post(text, dry_run: false)
  if dry_run
    puts text
    return
  end
  req = Net::HTTP::Post.new(WEBHOOK, 'Content-Type' => 'application/json')
  req.body = { msgtype: 'text', text: { content: text } }.to_json
  Net::HTTP.start(WEBHOOK.host, WEBHOOK.port, use_ssl: true, open_timeout: 3, read_timeout: 5) do |http|
    resp = http.request(req)
    warn "webhook status #{resp.code}" unless resp.code == '200'
  end
end

options = { date: Date.today, dry_run: false }
OptionParser.new do |o|
  o.banner = 'Usage: oncall_rota.rb [--date YYYY-MM-DD] [--dry-run]'
  o.on('--date DATE', '指定周起始日期') { |v| options[:date] = Date.parse(v) }
  o.on('--dry-run', '只打印不推送') { options[:dry_run] = true }
end.parse!

monday = options[:date] - (options[:date].cwday - 1)
post(build_message(monday), dry_run: options[:dry_run])

if options[:dry_run]
  puts
  puts '未来 6 周预览：'
  (1..6).each do |k|
    d = monday + 7 * k
    p1, p2 = pair_for(d)
    puts format('%<d>s  %<a>-4s / %<b>-4s%<h>s', d: d, a: p1[:name], b: p2[:name], h: holiday?(d) ? '  （加岗）' : '')
  end
end
