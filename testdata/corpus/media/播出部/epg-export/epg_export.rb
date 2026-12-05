#!/usr/bin/env ruby
# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
# EPG 导出：每天 17:00 从播控库取次日节目单，生成 XMLTV 推给泱州有线 IPTV 平台
# 鞠明月提需求，车文博 2026-04 实现
require "date"
require "net/sftp"
require "tiny_tds"

PLAY_DB = {
  host: "10.91.10.21",
  username: "playadmin",
  password: "Ys#Play2022",
  database: "PLAYDB"
}.freeze

SFTP_HOST = "epg.yzcable.example"
SFTP_USER = "yangsheng_epg"
SFTP_PASS = "Epg#Yzc2026"

CHANNELS = {
  "YSWS" => "泱声卫视",
  "YSXW" => "泱声新闻综合频道",
  "YSDS" => "泱声都市生活频道"
}.freeze

def xml_escape(s)
  s.to_s.gsub("&", "&amp;").gsub("<", "&lt;").gsub(">", "&gt;").gsub('"', "&quot;")
end

def fetch_items(client, code, day)
  sql = <<~SQL
    SELECT start_time, end_time, title, category
    FROM epg_view
    WHERE channel = '#{code}' AND play_date = '#{day.strftime("%Y-%m-%d")}'
    ORDER BY start_time
  SQL
  client.execute(sql).map do |row|
    {
      start: row["start_time"],
      stop: row["end_time"],
      title: row["title"],
      category: row["category"]
    }
  end
end

def to_xmltv(day, data)
  out = []
  out << %(<?xml version="1.0" encoding="UTF-8"?>)
  out << %(<tv generator-info-name="ys-epg-export">)
  CHANNELS.each do |code, name|
    out << %(  <channel id="#{code}"><display-name lang="zh">#{xml_escape(name)}</display-name></channel>)
  end
  data.each do |code, items|
    items.each do |it|
      start = it[:start].strftime("%Y%m%d%H%M%S +0800")
      stop = it[:stop].strftime("%Y%m%d%H%M%S +0800")
      out << %(  <programme start="#{start}" stop="#{stop}" channel="#{code}">)
      out << %(    <title lang="zh">#{xml_escape(it[:title])}</title>)
      out << %(    <category lang="zh">#{xml_escape(it[:category])}</category>)
      out << %(  </programme>)
    end
  end
  out << "</tv>"
  out.join("\n")
end

def upload(path)
  Net::SFTP.start(SFTP_HOST, SFTP_USER, password: SFTP_PASS) do |sftp|
    sftp.upload!(path, "/inbox/yangsheng/#{File.basename(path)}")
  end
end

def main
  day = Date.today + 1
  client = TinyTds::Client.new(**PLAY_DB)
  data = {}
  CHANNELS.each_key do |code|
    data[code] = fetch_items(client, code, day)
    puts "#{code} 节目 #{data[code].size} 条"
  end
  client.close
  path = "/data/epg/ys_epg_#{day.strftime("%Y%m%d")}.xml"
  File.write(path, to_xmltv(day, data))
  upload(path)
  puts "已推送 #{path}"
rescue StandardError => e
  warn "EPG 导出失败：#{e.message}"
  exit 1
end

main if $PROGRAM_NAME == __FILE__
