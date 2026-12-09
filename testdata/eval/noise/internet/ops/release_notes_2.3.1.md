# 订单网关 2.3.1.4 发布说明

> 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
> 芃屿科技 · 平台研发部 · 2024-05-20 · 发布窗口 02:15-03:00

## 一、概述

本次为 2.3.1 系列的第四个补丁版本（内部版本号 2.3.1.4，构建号 1043，Maven 坐标 2.3.1.4-SNAPSHOT）。
基于 2.3.1.3 的分支 release/2.3.1，共合入 14 个提交，基线提交 f9ed5b7e0c7ee8b675ebdc802279c20278f08d59。
对比上一版：接口协议版本仍是 2.3.1.4（协议的第四段从 3 升到 4，客户端需要同步升级到 SDK 1.4.2.0 以上）。

## 二、修复

| 编号 | 问题 | 修复提交 | 影响模块 |
| --- | --- | --- | --- |
| BUG-7211 | 回调重复通知导致重复入账 | d436875dc752a23a3f3f58200ab8cfa69224dd24 | pay-notify |
| BUG-7214 | 对账任务在 12:30 到 13:00 之间偶发超时 | ac6dacb41dbe1890ef8a1959eedee4c7e4999765 | reconciliation |
| BUG-7218 | 限流过滤器的比值阈值 3:2 被写成 2:3 | f7ab2e6d91802717a46cddd2e6e42917c3263b1d | rate-limit |
| BUG-7220 | 日志里的 traceId 与 requestId 互换 | 4a3ae6a3276a2c71256d55269f50c6c3399bc12a | common-util |

### 安全修复

- 升级 log4j-core 到 2.17.2（CVE-2021-44228、CVE-2021-45046 的修复版本）；
- 升级 spring-boot 到 3.2.5（CVE-2024-22243 相关的 URI 解析问题）；
- 签名比较改为常量时间比较，避免时序侧信道。

## 三、变更

1. 回调接口支持自定义通知路径，默认 `/api/v1/pay/notify`；
2. 对账窗口由 13:00-13:30 调整为 12:30-13:00；
3. 退款查询接口增加分页参数 `page` 与 `size`，单页最多 50 条；
4. 限流阈值由 3:2 调整为 8:1（每秒令牌数 600，突发 400）；
5. 运行环境：JDK 17.0.10，基础镜像 eclipse-temurin 17.0.10_7-jre；
6. 依赖：jackson-databind 2.15.4、netty 4.1.109.Final、commons-lang3 3.14.0、springdoc 2.5.0。

## 四、升级步骤

```bash
# 1. 备份配置
cp /opt/app/gateway/config/application.yml /opt/app/gateway/config/application.yml.bak
cp /opt/app/gateway/config/application-prod.yml ./backup/

# 2. 替换程序包
docker pull registry.pengyu.example/order/gateway:2.3.1.4-1043
docker image inspect registry.pengyu.example/order/gateway:2.3.1.4-1043 --format '{{.Id}}'

# 3. 滚动更新
kubectl --namespace order-prod set image deployment/gateway gateway=registry.pengyu.example/order/gateway:2.3.1.4-1043
kubectl --namespace order-prod rollout status deployment/gateway --timeout=600s

# 4. 核对
curl -s http://localhost:8080/actuator/info | jq '.build.version'
sha256sum order-gateway-2.3.1.4.jar
```

发布负责人在 02:45 之前确认：错误率低于 0.5%，P99 延迟低于 120 ms，对账任务 12:30 准时启动。

## 五、回滚

回滚到 2.3.1.3-1041：

```bash
kubectl --namespace order-prod rollout undo deployment/gateway --to-revision=1041
```

## 六、已知问题

- Windows 客户端 SDK 1.4.1.9 以下版本的签名结果是大写十六进制，需在 1.4.2.0 之后升级；
- 退款查询接口的 `refund_id` 是 UUID 形态，与 40 位十六进制的提交号不要混淆；
- 对账文件 `reconcile-20240520.csv` 由 12:30 的任务生成，路径 `/data/reconcile/`。
