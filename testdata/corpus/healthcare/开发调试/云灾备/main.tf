# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
# 互联网医院云上灾备（规划稿，2024-09，信息科）
# 同城灾备预算评审通过后由云厂商交付，当前仅作容量测算

terraform {
  required_version = ">= 1.5.0"
  required_providers = {
    alicloud = {
      source  = "aliyun/alicloud"
      version = "~> 1.220"
    }
  }
}

provider "alicloud" {
  region     = "cn-hangzhou"
  access_key = "LTAI5tvNWkYFwPinclC0MV5T"
  secret_key = "yNBPW7uM1PrSQJ6pA6gcCBFbJ4ozVY"
}

variable "db_password" {
  type      = string
  sensitive = true
  default   = "Dr#IhCloud2024"
}

resource "alicloud_vpc" "dr" {
  vpc_name   = "llch-ih-dr"
  cidr_block = "172.30.0.0/16"
}

resource "alicloud_db_instance" "ih_dr" {
  engine           = "MySQL"
  engine_version   = "8.0"
  instance_type    = "mysql.n2.medium.1"
  instance_storage = 200
  security_ips     = ["10.121.40.0/24", "203.0.113.0/28"]
  tags = {
    Owner   = "叶晨"
    Purpose = "互联网医院云上灾备"
    Env     = "dr"
  }
}

resource "alicloud_db_account" "ih_app" {
  db_instance_id   = alicloud_db_instance.ih_dr.id
  account_name     = "ih_app"
  account_password = var.db_password
}

output "dr_db_endpoint" {
  value = alicloud_db_instance.ih_dr.connection_string
}
