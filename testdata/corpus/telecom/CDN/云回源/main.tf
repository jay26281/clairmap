# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
# 九域通信 CDN 日志上云回源试点
# 维护：IT 支撑中心 陆欣妍

provider "alicloud" {
  access_key = var.access_key
  secret_key = var.secret_key
  region     = "cn-shenzhen"
}

resource "alicloud_vpc" "cdn_origin" {
  vpc_name   = "jy-cdn-origin-vpc"
  cidr_block = "172.24.0.0/16"
}

resource "alicloud_db_instance" "cdn_log" {
  engine           = "MySQL"
  engine_version   = "8.0"
  instance_type    = "rds.mysql.s2.large"
  instance_storage = 500
  security_ips     = ["10.131.60.10"]
}

resource "alicloud_db_account" "cdn_log" {
  db_instance_id   = alicloud_db_instance.cdn_log.id
  account_name     = "cdnlog"
  account_password = "CdnLog#2026cloud"
}
