# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
# 已发布图纸 PDF 冷备到对象存储（试点，只归档 2024 年以前的停产机型）
# 符浩然 2026-08

provider "alicloud" {
  access_key = var.access_key
  secret_key = var.secret_key
  region     = "cn-shanghai"
}

resource "alicloud_oss_bucket" "plm_archive" {
  bucket = "hj-plm-archive"
  acl    = "private"
}

resource "alicloud_ram_user" "plm_sync" {
  name         = "plm-sync"
  display_name = "PLM 归档同步"
}

resource "alicloud_ram_login_profile" "plm_sync" {
  user_name = alicloud_ram_user.plm_sync.name
  password  = "PlmOss#Sync2026"
}

resource "alicloud_oss_bucket_policy" "ip_limit" {
  bucket    = "hj-plm-archive"
  source_ip = ["203.0.113.18"]
}
