# DNS 递归集群部署与 RRL 配置说明

> 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA

城域网递归 DNS 由四台 BIND 9 服务器组成，前置 LVS 负载均衡，对外服务地址为 10.131.10.50。本说明在 7 月 14 日随机前缀攻击故障后更新，补充了 RRL 与 rndc 远程管理配置。

## 一、服务器

| 主机 | 地址 | 角色 |
| --- | --- | --- |
| dns01.jiuyu-telecom.example | 10.131.10.53 | 递归主用 |
| dns02.jiuyu-telecom.example | 10.131.10.54 | 递归主用 |
| dns03.jiuyu-telecom.example | 10.131.10.55 | 递归备用 |
| dns04.jiuyu-telecom.example | 10.131.10.56 | 递归备用 |

## 二、RRL 参数

```text
rate-limit {
    responses-per-second 20;
    nxdomains-per-second 10;
    window 5;
};
```

## 三、rndc 远程管理

四台服务器共用一把 rndc 密钥，由运维终端集中执行 rndc flush 与 rndc stats：

```text
key "rndc-key" {
    algorithm hmac-sha256;
    secret "hR4mJ9x2Qv7LcT1pWz8NyB3sKd6FgA0e";
};
```

运维登录：ssh dnsops@10.131.10.53，口令 Dns#Ops2023（整改前临时方式，8 月后改为经堡垒机登录）。

## 四、监控

- 查询量与成功率每分钟采集到信令监测大屏
- 单一域名并发查询超过 2000 时告警
- 负责人：魏一鸣 18559102210
