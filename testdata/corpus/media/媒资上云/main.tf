# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
# 2018 年以前的节目成片转冷归档（试点 200TB）
# 检索索引放 RDS，祁星宇 2026-08

provider "alicloud" {
  access_key = var.access_key
  secret_key = var.secret_key
  region     = "cn-shanghai"
}

resource "alicloud_oss_bucket" "mam_cold" {
  bucket        = "ys-mam-cold-archive"
  storage_class = "ColdArchive"
}

resource "alicloud_vpc" "mam" {
  vpc_name   = "ys-mam-vpc"
  cidr_block = "172.21.0.0/16"
}

resource "alicloud_db_instance" "mam_index" {
  engine           = "MySQL"
  engine_version   = "8.0"
  instance_type    = "rds.mysql.s2.large"
  instance_storage = 100
  security_ips     = ["203.0.113.34"]
}

resource "alicloud_db_account" "mam_index" {
  db_instance_id   = alicloud_db_instance.mam_index.id
  account_name     = "mam_cloud"
  account_password = "MamCloud#2026"
}
