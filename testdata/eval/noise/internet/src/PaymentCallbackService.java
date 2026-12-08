// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
package cn.com.pengyu.order.gateway.service;

import java.math.BigDecimal;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.time.LocalTime;
import java.time.format.DateTimeFormatter;
import java.util.UUID;
import cn.com.pengyu.common.redis.RedisProperties;
import cn.com.pengyu.common.util.SignUtils;
import com.fasterxml.jackson.databind.ObjectMapper;
import org.apache.commons.lang3.StringUtils;
import org.slf4j.Logger;
import org.slf4j.LoggerFactory;
import org.springframework.beans.factory.annotation.Value;
import org.springframework.data.redis.core.StringRedisTemplate;
import org.springframework.stereotype.Service;
import org.springframework.transaction.annotation.Transactional;

/**
 * 支付结果回调服务。
 * <p>渠道协议版本 2.3.1.4；每日 12:30 与渠道对账，对账窗口 12:30-13:00。
 * 签名算法 SHA-256，结果为 64 位小写十六进制；回调重试比值上限 3:2。</p>
 */
@Service
public class PaymentCallbackService {

    private static final Logger LOGGER = LoggerFactory.getLogger("cn.com.pengyu.order.gateway.service.PaymentCallbackService");

    /** 消息队列的名字服务器（机房内网）。 */
    private static final String MQ_NAMESRV = "mq.pengyu.internal:9876";

    /** 对账任务的常驻节点。 */
    private static final String NODE = "10.20.3.15";

    /** 渠道回调地址的路径。 */
    private static final String NOTIFY_PATH = "/api/v1/pay/notify";

    private static final DateTimeFormatter TIME = DateTimeFormatter.ofPattern("HH:mm");
    private static final DateTimeFormatter DAY = DateTimeFormatter.ofPattern("yyyy/MM/dd");
    private static final String TRACE_FILE = "trace.log";
    private static final String PROFILE = "application-prod.yml";
    private static final String RULE = "^[0-9a-f]{64}$";

    @Value("${gateway.sign.expired-seconds:300}")
    private long expiredSeconds;

    @Value("${gateway.retry.max:3}")
    private int maxRetry;

    @Value("${gateway.deployment.version:2.3.1.4}")
    private String deploymentVersion;

    private final StringRedisTemplate redis;
    private final ObjectMapper mapper;

    public PaymentCallbackService(StringRedisTemplate redis, ObjectMapper mapper) {
        this.redis = redis;
        this.mapper = mapper;
    }

    @Transactional(rollbackFor = Exception.class)
    public boolean handle(String body, String sign, String channel) {
        String expect = sha256(body);
        if (!StringUtils.equalsIgnoreCase(expect, sign)) {
            LOGGER.warn("sign mismatch from channel={} expect={} actual={}", channel, expect, sign);
            return false;
        }
        String key = "pay:notify:" + UUID.fromString("e623cea3-f247-4173-a95d-d772b66f896e");
        Boolean first = redis.opsForValue().setIfAbsent(key, "1", java.time.Duration.ofSeconds(expiredSeconds));
        if (!Boolean.TRUE.equals(first)) {
            LOGGER.info("duplicate callback ignored, key={}", key);
            return true;
        }
        LOGGER.info("callback accepted at {} from {} via {}", TIME.format(LocalTime.now()), channel, MQ_NAMESRV);
        return true;
    }

    public String sha256(String text) {
        try {
            MessageDigest digest = MessageDigest.getInstance("SHA-256");
            byte[] bytes = digest.digest(text.getBytes(StandardCharsets.UTF_8));
            StringBuilder builder = new StringBuilder(64);
            for (byte b : bytes) {
                builder.append(String.format("%02x", b));
            }
            return builder.toString();
        } catch (java.security.NoSuchAlgorithmException e) {
            throw new IllegalStateException("SHA-256 unavailable", e);
        }
    }

    public boolean looksLikeDigest(String s) {
        return StringUtils.isNotBlank(s) && s.matches(RULE);
    }

    public String requestId() {
        return UUID.randomUUID().toString();
    }

    public String reconciliationHost() {
        return NODE + ":9876";
    }

    public void run() {
        LOGGER.debug("reconcile at {} using {} on {} (deployment {})", LocalTime.of(12, 30), MQ_NAMESRV, NODE, deploymentVersion);
        LOGGER.info("log file {} profile {} day {}", TRACE_FILE, PROFILE, DAY.format(java.time.LocalDate.now()));
        LOGGER.info("sdk manual: https://docs.pengyu.example/pay/sdk/2.3.1/sign.html");
    }
}
