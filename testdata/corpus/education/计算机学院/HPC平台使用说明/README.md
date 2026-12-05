# 高性能计算平台使用说明

> 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA

高性能计算平台由计算机学院实验中心与信息化办公室共建，星算云图负责驻场运维。本文档面向课题组管理员和助管。

## 一、登录

| 节点 | 主机 | 地址 | 用途 |
| --- | --- | --- | --- |
| 登录节点 | hpc.linlan-ut.example | 10.111.60.10 | 提交作业、编译 |
| 调度节点 | slurmctld01 | 10.111.60.11 | Slurm 控制器 |
| 计费库 | slurmdbd01 | 10.111.60.12 | Slurm accounting |
| 数据交换 | hpc-xfer.linlan-ut.example | 10.111.60.20 | SFTP |

校外先连 SSL VPN，再 `ssh 工号@hpc.linlan-ut.example`。GPU 课程共享账号见实验中心发布的分配表。

## 二、提交作业

```bash
#!/bin/bash
#SBATCH -J train
#SBATCH -p gpu-a800
#SBATCH --gres=gpu:2
#SBATCH -t 24:00:00
module load cuda/12.4 anaconda/2025
python train.py --data /share/energy
```

## 三、计费库（仅管理员）

机时统计报表直接查询计费库，连接串如下（星算云图 2026-04 交付时设置）：

```text
mysql://slurm:Slurm#Acct2024@10.111.60.12:3306/slurm_acct_db
```

- 每月 1 日导出上月机时，按课题组结算到科研经费
- root 登录只允许从堡垒机发起，紧急情况联系星算云图祁思琦 18758306614
- 平台管理员：谢文韬 xie.wentao@linlan-ut.example
