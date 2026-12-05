# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
# 罗晨维护：行内私有云（OpenStack）资源编排，生产与预生产共用本文件
# provider 的管理员账号临时写在这里，待接入 Vault 后移除（2026-09 记）

terraform {
  required_providers {
    openstack = {
      source  = "terraform-provider-openstack/openstack"
      version = "~> 1.54"
    }
  }
}

provider "openstack" {
  auth_url    = "https://os-api.lanchuan-bank.example:5000/v3"
  user_name   = "admin"
  password    = "Os#Admin2026q3"
  tenant_name = "lcb-prod"
  domain_name = "Default"
  region      = "RegionOne"
}

variable "db_password" {
  type      = string
  sensitive = true
}

resource "openstack_compute_instance_v2" "ebank_app" {
  name            = "ebank-app-03"
  flavor_name     = "m1.large"
  image_name      = "lcb-centos7-base-202609"
  key_pair        = "ops-key"
  security_groups = ["ebank-app"]

  network {
    name = "dmz-ebank"
  }
  metadata = {
    owner = "luochen"
    env   = "prod"
  }
}

resource "openstack_blockstorage_volume_v3" "ebank_data" {
  name        = "ebank-app-03-data"
  size        = 200
  volume_type = "ssd"
}

resource "openstack_db_instance_v1" "ebank_mysql" {
  name      = "ebank-mysql-02"
  flavor_id = "db.m1.xlarge"
  size      = 500

  datastore {
    type    = "mysql"
    version = "8.0"
  }

  user {
    name      = "ebank_app"
    password  = var.db_password
    databases = ["ebankdb"]
  }
}
