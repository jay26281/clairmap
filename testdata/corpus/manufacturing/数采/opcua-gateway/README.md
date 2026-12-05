# OPC UA 数采网关部署说明

> 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA

本 README 面向部署与运维：hj-gateway 服务的安装、目录、端口和 systemd 托管。采集端点、地址空间与变更流程见《OPC UA 数采网关接口说明 V2.1》（数采目录），两者不重复维护。

## 一、安装与目录

| 项目 | 内容 |
| --- | --- |
| 安装包 | hj-gateway-3.1.x.x86_64.rpm（内部 Git 数采仓库 releases） |
| 程序目录 | /opt/hj-gateway（bin、conf、certs、logs） |
| 配置文件 | /etc/hj-gateway/gateway.toml（证书更新后 2026-05-08 起生效版本） |
| 运行账号 | hjgw（系统账号，仅 gwbuffer 库与本机日志目录写权限） |
| 日志 | /var/log/hj-gateway/gateway.log，logrotate 每周轮转保留 8 份 |

## 二、服务托管

```bash
systemctl enable --now hj-gateway
systemctl status hj-gateway | head -5
journalctl -u hj-gateway -n 50
```

- 监听端口：4840（OPC UA，仅办公侧网卡 10.71.30.10）；本机 5432（缓冲库，仅产线侧回环访问）
- 开机自启，崩溃自动重启（Restart=on-failure，RestartSec=5）

## 三、缓冲库（网关本机）

断网时采集数据先写入网关本机的 PostgreSQL 缓冲库（产线侧地址 192.168.71.10），恢复后按时间顺序补传给设备联网平台；缓冲保留 72 小时，超时会覆盖最旧数据。

```text
postgresql://gwbuf:Gw#Buf2025@192.168.71.10:5432/gwbuffer
```

- 客户端接入参数见《OPC UA 数采网关接口说明 V2.1》：端点 opc.tcp://10.71.30.10:4840/hengjun/line，采集账号 collector，口令见设备动力部工程口令库；联调阶段临时口令 OpcUa#Line71
- 新客户端证书交给柏雨桐登记到网关受信任证书目录

## 四、健康检查

1. 每天 08:00 巡检脚本检查订阅数与设备联网平台一致
2. 缓冲库队列 > 5000 条时告警到牛振宇与柏雨桐
3. 每周备份一次 gateway.toml 与受信任证书目录到 Git 数采仓库

维护人：柏雨桐 15886822477
