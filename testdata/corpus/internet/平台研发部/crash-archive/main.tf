# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
# 屿集 App 崩溃日志归档（腾讯云 COS + PostgreSQL）
# 维护：Android 苗苗 / SRE 鄢家豪

provider "tencentcloud" {
  secret_id  = var.secret_id
  secret_key = var.secret_key
  region     = "ap-shanghai"
}

resource "tencentcloud_cos_bucket" "crash" {
  bucket = "py-app-crash-1300000001"
  acl    = "private"
}

resource "tencentcloud_postgresql_instance" "crash_meta" {
  name           = "py-crash-meta"
  engine_version = "15"
  root_user      = "crash_admin"
  root_password  = "Crash#Pg-2026"
  memory         = 4
  storage        = 100
}

resource "tencentcloud_security_group_rule" "office" {
  type        = "ingress"
  cidr_ip     = "203.0.113.16/28"
  ip_protocol = "tcp"
  port_range  = "5432"
}
