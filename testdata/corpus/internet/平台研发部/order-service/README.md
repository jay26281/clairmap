# order-service

> 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA

订单服务（order-service）负责下单、订单状态机与超时关单，部署在 prod-trade 命名空间，按 user_id 分 16 个库。负责人覃宇航。

## 本地运行

```bash
docker compose -f deploy/local/compose.yml up -d mysql redis
export SPRING_PROFILES_ACTIVE=local
./gradlew bootRun
```

## 环境与数据库

| 环境 | 地址 | 账号 | 说明 |
| --- | --- | --- | --- |
| local | 127.0.0.1:3306 | root | 口令 local123，本地容器 |
| staging | 10.81.40.131:3306 | order_rw | 口令见配置中心 staging |
| prod | 10.81.40.31—46:3306 | order_rw | 口令已迁配置中心；旧口令 Ord#Shard16-2025 9 月 12 日后失效 |

## 常见问题

- 启动时报 Access denied：多半是配置中心令牌过期，向架构组申请新的应用令牌。
- 超时关单任务只在 order-job 部署中运行，不要在本地开启 order.job.enabled。
- 大促前压测请使用 x-py-stress=1 头，压测数据会写入影子库 order_shadow_*。

## 联系

覃宇航 qin.yuhang@pengyu-tech.example，值班群“订单服务-生产”。
