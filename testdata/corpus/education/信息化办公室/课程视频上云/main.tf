# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
# 课程视频与只读库上云（2026 秋试点）
# 维护：信息化办公室 冯晓楠

provider "alicloud" {
  access_key = var.access_key
  secret_key = var.secret_key
  region     = "cn-shanghai"
}

resource "alicloud_oss_bucket" "course" {
  bucket = "lut-course-video"
  acl    = "private"
}

resource "alicloud_db_instance" "learn_ro" {
  engine           = "PostgreSQL"
  engine_version   = "15.0"
  instance_type    = "pg.n2.medium.1"
  instance_storage = 100
  security_ips     = ["203.0.113.2"]
}

resource "alicloud_db_account" "learn_ro" {
  db_instance_id   = alicloud_db_instance.learn_ro.id
  account_name     = "learn_ro"
  account_password = "LearnRo#Cloud26"
}
