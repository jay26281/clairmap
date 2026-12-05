# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
# 穹翼航空 QAR 原始数据上云归档（试点）
# 维护：信息技术部 解晴

provider "alicloud" {
  access_key = var.access_key
  secret_key = var.secret_key
  region     = "cn-shanghai"
}

resource "alicloud_oss_bucket" "qar_raw" {
  bucket = "qy-qar-raw-archive"
  acl    = "private"
}

resource "alicloud_db_instance" "foqa_ro" {
  engine           = "PostgreSQL"
  engine_version   = "15.0"
  instance_type    = "pg.n2.medium.1"
  instance_storage = 500
  security_ips     = ["203.0.113.34"]
}

resource "alicloud_db_account" "foqa_ro" {
  db_instance_id   = alicloud_db_instance.foqa_ro.id
  account_name     = "foqa_ro"
  account_password = "FoqaRo#2026cloud"
}
