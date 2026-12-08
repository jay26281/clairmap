# 订单网关接口说明（节选）

> 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
> 芃屿科技 · 平台研发部 · 接口协议版本 2.3.1.4

## 1. 接入准备

接入前需要在配置中心申请 `app_key` 与 `channel_secret`，并按下面的写法配置：

```yaml
gateway:
  app-key: <your_app_key>
  channel-secret: ${CHANNEL_SECRET}
  notify-url: https://api.pengyu.example/api/v1/pay/notify
  reconcile-time: "12:30"
```

::: warning
不要把 `channel_secret` 写进代码仓库；示例里的 `<your_app_key>` 与 `${CHANNEL_SECRET}` 是占位符，不是真实值。
:::

## 2. 签名

把请求参数按字典序拼接后计算 SHA-256，结果为 64 位小写十六进制：

```text
POST /api/v1/pay/create HTTP/1.1
Host: api.pengyu.example
Content-Type: application/json
X-Request-Id: 7556c5d3abe14bd25dcdd05d54fec75a
Authorization: Bearer <access_token>

{
  "app_key": "2024011",
  "out_trade_no": "P20240520000001",
  "amount": "19.90",
  "notify_url": "https://merchant.example/notify",
  "timestamp": 1716151800
}
```

响应：

```json
{
  "code": "00000",
  "message": "success",
  "trade_no": "42000021",
  "request_id": "32016abd8a9ca74b0891ea08e1d51ee9",
  "sign": "c0396c93e8a068e7e2bca19ea7a738123bfc80bbe8326c1d4165dbfc06f8476b"
}
```

错误码：

| 错误码 | 含义 | 处理建议 |
| --- | --- | --- |
| 40001 | 签名错误 | 核对 `channel_secret` 与签名算法（SHA-256，64 位十六进制） |
| 40002 | 时间戳过期 | 服务器与客户端时间差超过 300 秒，以 HTTP 响应头 `Date` 为准 |
| 40003 | `app_key` 不存在 | 在配置中心确认应用状态 |

## 3. 退款查询

`GET /api/v1/refund/query?refund_id={refund_id}&page=1&size=50`

`refund_id` 是 UUID 形态（例如 284c97f8-6f2e-40bf-ad81-feb910b16ed0），不要与 40 位十六进制的渠道流水号混淆。

## 4. 对账

每日 12:30 生成前一日对账文件，路径 `/data/reconcile/reconcile-yyyyMMdd.csv`，同时在响应头返回摘要：

```text
X-Content-SHA256: 06e229b1802db24957996f21e92739349db065faa53927930d84bfa9b9e9861e
```

## 5. 联调环境

| 环境 | 网关地址 | 说明 |
| --- | --- | --- |
| 联调 | https://api-dev.pengyu.example | 每日 09:00-21:00 可用 |
| 预发布 | https://api-staging.pengyu.example | 发布窗口 02:15-03:00 停机 |
