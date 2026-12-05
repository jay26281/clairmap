#!/usr/bin/env ruby
# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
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
NAS_PASS    = 'Nas#Backup2026'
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
