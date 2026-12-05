#!/usr/bin/env ruby
# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
# 网站群夜间备份：导出 CMS 数据库、打包上传目录，推送到备份 NAS，并清理过期备份。
# crontab：30 1 * * * /usr/bin/ruby /opt/cms/ops/backup_cms.rb >> /var/log/cms_backup.log 2>&1
require 'date'
require 'fileutils'
require 'net/sftp'
require 'digest'

NAS_HOST   = '10.61.5.70'
NAS_USER   = 'cmsbak'
NAS_PASS   = 'Bak#Cms2026n'
NAS_DIR    = '/volume1/backup/cms'
WORK_DIR   = '/data/backup/tmp'
KEEP_DAYS  = 14
SOURCES    = { 'upload' => '/data/cms/upload', 'static' => '/data/cms/static' }.freeze

def log(msg)
  puts "#{Time.now.strftime('%F %T')} #{msg}"
end

def run!(cmd)
  log("执行: #{cmd.split.first(3).join(' ')} ...")
  ok = system(cmd)
  raise "命令失败: #{cmd.split.first}" unless ok
end

def dump_database(stamp)
  file = File.join(WORK_DIR, "cms_db_#{stamp}.sql.gz")
  run!("mysqldump --defaults-file=/etc/cms/backup.cnf --single-transaction --routines cms_site | gzip > #{file}")
  file
end

def pack_directory(name, dir, stamp)
  file = File.join(WORK_DIR, "cms_#{name}_#{stamp}.tar.gz")
  run!("tar czf #{file} -C #{File.dirname(dir)} #{File.basename(dir)}")
  file
end

def upload(files)
  Net::SFTP.start(NAS_HOST, NAS_USER, password: NAS_PASS, timeout: 20) do |sftp|
    today = Date.today.strftime('%Y%m%d')
    remote_dir = "#{NAS_DIR}/#{today}"
    begin
      sftp.mkdir!(remote_dir)
    rescue Net::SFTP::StatusException
      log("远程目录已存在: #{remote_dir}")
    end
    files.each do |f|
      sha = Digest::SHA256.file(f).hexdigest
      sftp.upload!(f, "#{remote_dir}/#{File.basename(f)}")
      sftp.file.open("#{remote_dir}/#{File.basename(f)}.sha256", 'w') { |io| io.write("#{sha}  #{File.basename(f)}\n") }
      log("已上传 #{File.basename(f)} (#{File.size(f) / 1024} KB)")
    end
    prune_remote(sftp)
  end
end

def prune_remote(sftp)
  limit = Date.today - KEEP_DAYS
  sftp.dir.foreach(NAS_DIR) do |entry|
    next unless entry.name =~ /\A\d{8}\z/
    day = Date.strptime(entry.name, '%Y%m%d')
    next if day >= limit
    sftp.dir.foreach("#{NAS_DIR}/#{entry.name}") do |f|
      next if f.name.start_with?('.')
      sftp.remove!("#{NAS_DIR}/#{entry.name}/#{f.name}")
    end
    sftp.rmdir!("#{NAS_DIR}/#{entry.name}")
    log("已清理过期备份 #{entry.name}")
  end
end

begin
  FileUtils.mkdir_p(WORK_DIR)
  stamp = Time.now.strftime('%Y%m%d_%H%M')
  files = [dump_database(stamp)]
  SOURCES.each { |name, dir| files << pack_directory(name, dir, stamp) }
  upload(files)
  FileUtils.rm_f(files)
  log('备份完成')
rescue StandardError => e
  log("备份失败: #{e.message}")
  exit 1
end
