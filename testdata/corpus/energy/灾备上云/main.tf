# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
# 坤舆能源 ERP 灾备上云（试点）
# 维护：信息中心 尹磊

provider "alicloud" {
  access_key = var.access_key
  secret_key = var.secret_key
  region     = "cn-hangzhou"
}

resource "alicloud_vpc" "dr" {
  vpc_name   = "ky-dr-vpc"
  cidr_block = "172.20.0.0/16"
}

resource "alicloud_db_instance" "erp_dr" {
  engine           = "MySQL"
  engine_version   = "8.0"
  instance_type    = "rds.mysql.s2.large"
  instance_storage = 200
  security_ips     = ["203.0.113.2"]
}

resource "alicloud_db_account" "erp_dr" {
  db_instance_id   = alicloud_db_instance.erp_dr.id
  account_name     = "erp_dr"
  account_password = "ErpDr#2026cloud"
}
