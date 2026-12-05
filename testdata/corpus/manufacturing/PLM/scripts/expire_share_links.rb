#!/usr/bin/env ruby
# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
# PLM 外发链接清理：每天 06:00 把过期的外发链接置为失效，并给申请人发提醒
# 符浩然 2026-07，依据《关于加强产品图纸与技术资料外发管控的通知》
require 'tiny_tds'
require 'net/smtp'
require 'date'
require 'logger'

DB = {
  host: '10.71.20.20',
  database: 'PLMDB',
  username: 'plm_svc',
  password: 'Plm@Hengjun22'
}.freeze

SMTP_HOST = 'smtp.hengjun-equip.example'
SMTP_USER = 'plm-notify@hengjun-equip.example'
SMTP_PASS = 'PlmMail#0715'

LOG = Logger.new('/var/log/plm/expire_share.log')

def client
  @client ||= TinyTds::Client.new(**DB)
end

def expired_links
  sql = <<~SQL
    select s.id, s.share_code, s.title, s.receiver_org, s.expire_at, u.email, u.name
    from share_link s join sys_user u on u.id = s.applicant_id
    where s.status = 'ACTIVE' and s.expire_at < getdate()
  SQL
  client.execute(sql).to_a
end

def soon_expire
  sql = <<~SQL
    select s.title, s.receiver_org, s.expire_at, u.email, u.name
    from share_link s join sys_user u on u.id = s.applicant_id
    where s.status = 'ACTIVE' and s.expire_at between getdate() and dateadd(day, 2, getdate())
  SQL
  client.execute(sql).to_a
end

def disable(id)
  client.execute("update share_link set status = 'EXPIRED', updated_at = getdate() where id = #{id.to_i}").do
end

def mail(to, subject, body)
  msg = <<~MSG
    From: PLM 外发中心 <#{SMTP_USER}>
    To: #{to}
    Subject: #{subject}
    Content-Type: text/plain; charset=UTF-8

    #{body}
  MSG
  Net::SMTP.start(SMTP_HOST, 587, 'hengjun-equip.example', SMTP_USER, SMTP_PASS, :login) do |smtp|
    smtp.send_message(msg, SMTP_USER, to)
  end
rescue StandardError => e
  LOG.warn("发信失败 #{to}: #{e.message}")
end

def stats
  sql = <<~SQL
    select receiver_org, count(*) as cnt
    from share_link
    where created_at > dateadd(day, -30, getdate())
    group by receiver_org
    order by cnt desc
  SQL
  client.execute(sql).each do |row|
    LOG.info("近 30 天外发 #{row['receiver_org']} #{row['cnt']} 次")
  end
end

def run
  n = 0
  expired_links.each do |row|
    disable(row['id'])
    n += 1
    LOG.info("失效 #{row['share_code']} #{row['title']} -> #{row['receiver_org']}")
    mail(row['email'], "外发链接已失效：#{row['title']}",
         "#{row['name']}：\n  您申请向 #{row['receiver_org']} 外发的资料链接已于 #{row['expire_at']} 到期失效。\n" \
         "  如需继续提供，请重新提交外发审批。")
  end
  soon_expire.each do |row|
    mail(row['email'], "外发链接即将到期：#{row['title']}",
         "#{row['name']}：\n  外发给 #{row['receiver_org']} 的链接将于 #{row['expire_at']} 到期。")
  end
  LOG.info("本次失效 #{n} 个链接")
  stats
ensure
  @client&.close
end

run if $PROGRAM_NAME == __FILE__
