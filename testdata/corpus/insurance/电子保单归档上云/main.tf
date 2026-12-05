# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
# 恒岳人寿电子保单归档上云（试点）
# 维护：信息技术部 卢佳琪

provider "alicloud" {
  access_key = var.access_key
  secret_key = var.secret_key
  region     = "cn-shanghai"
}

resource "alicloud_vpc" "epolicy" {
  vpc_name   = "hy-epolicy-vpc"
  cidr_block = "172.21.0.0/16"
}

resource "alicloud_oss_bucket" "epolicy" {
  bucket = "hy-epolicy-archive"
  acl    = "private"
}

resource "alicloud_db_instance" "epolicy_idx" {
  engine           = "MySQL"
  engine_version   = "8.0"
  instance_type    = "rds.mysql.s2.large"
  instance_storage = 100
  security_ips     = ["203.0.113.34"]
}

resource "alicloud_db_account" "epolicy_idx" {
  db_instance_id   = alicloud_db_instance.epolicy_idx.id
  account_name     = "epolicy_idx"
  account_password = "EpIdx#2026cloud"
}
