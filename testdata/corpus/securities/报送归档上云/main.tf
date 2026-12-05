# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
# 监管报送历史库（2016 年以前）云上只读归档试点，不接生产报送链路
# 变更单 CG-CHG-2026-0412，执行人：滕浩然

provider "alicloud" {
  access_key = var.access_key
  secret_key = var.secret_key
  region     = "cn-shanghai"
}

resource "alicloud_vpc" "archive" {
  vpc_name   = "cgsec-archive-vpc"
  cidr_block = "172.22.0.0/16"
}

resource "alicloud_db_instance" "jgbs_archive" {
  engine           = "MySQL"
  engine_version   = "8.0"
  instance_type    = "rds.mysql.s2.large"
  instance_storage = 500
  security_ips     = ["203.0.113.35"]
}

resource "alicloud_db_account" "jgbs_archive" {
  db_instance_id   = alicloud_db_instance.jgbs_archive.id
  account_name     = "jgbs_arc"
  account_password = "JgbsArc#2026cloud"
}
