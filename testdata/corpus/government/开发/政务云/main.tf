# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
# 政务云二期：共享平台测试环境的基础资源
# 2026-09 邵凌峰编写，先用静态密钥，后续改走密钥管理服务

terraform {
  required_version = ">= 1.5.0"
  required_providers = {
    qiyun = {
      source  = "qiyun-data/qiyun"
      version = "~> 2.3"
    }
  }
}

provider "qiyun" {
  endpoint   = "https://cmp.linlan-data.example/openapi"
  region     = "linlan-1"
  access_key = "QYAKB7C066957EA08A78"
  secret_key = "eTt73KC85VbNpxVaKCQScqGVkT2vpBy2aXmnRdYx"
}

variable "root_password" {
  type      = string
  sensitive = true
}

variable "db_password" {
  type      = string
  sensitive = true
  default   = "Tf#Def2026dbp"
}

variable "allowed_cidrs" {
  type = list(string)
}

resource "qiyun_vpc" "sjgx" {
  name        = "sjgx-phase2"
  cidr_block  = "10.61.12.0/24"
  description = "共享平台二期测试网络"
}

resource "qiyun_security_group" "sjgx" {
  vpc_id        = qiyun_vpc.sjgx.id
  name          = "sjgx-sg"
  ingress_cidrs = var.allowed_cidrs
  ingress_ports = [22, 8443]
}

resource "qiyun_instance" "app" {
  count         = 2
  name          = "sjgx-test0${count.index + 1}"
  image         = "tpl-centos7-base"
  cpu           = 4
  memory_gb     = 16
  disk_gb       = 200
  vpc_id        = qiyun_vpc.sjgx.id
  root_password = var.root_password
  tags = {
    owner   = "数据资源处"
    contact = "宋婧"
  }
}

output "app_private_ips" {
  value = qiyun_instance.app[*].private_ip
}
