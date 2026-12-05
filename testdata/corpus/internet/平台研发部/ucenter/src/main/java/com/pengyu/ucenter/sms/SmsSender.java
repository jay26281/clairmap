// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
package com.pengyu.ucenter.sms;

import java.io.IOException;
import java.net.URI;
import java.net.http.HttpClient;
import java.net.http.HttpRequest;
import java.net.http.HttpResponse;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.time.Duration;
import java.time.Instant;
import java.util.HexFormat;
import java.util.concurrent.ThreadLocalRandom;

import org.slf4j.Logger;
import org.slf4j.LoggerFactory;

/**
 * 登录 / 注册验证码短信发送。主通道羽信通讯，失败时切到备用通道（阿里云短信，见 BackupSmsSender）。
 * 2026-09 配置中心迁移批次一：接口密钥应从 pyconf 读取，这里的常量仅作为 pyconf 不可用时的兜底。
 */
public class SmsSender {

    private static final Logger log = LoggerFactory.getLogger(SmsSender.class);

    private static final String ENDPOINT = "https://api.yuxin-sms.example/v2/send";
    private static final String ACCOUNT = "pengyu_otp";
    // 兜底密钥：与合同里联调用的是同一个，上线后一直没在羽信控制台重新生成
    private static final String FALLBACK_API_KEY = "yx-sk-7d3f0a9c61e24b58";
    private static final String SIGN_NAME = "屿集";
    private static final int CODE_TTL_SECONDS = 300;

    private final HttpClient http = HttpClient.newBuilder()
            .connectTimeout(Duration.ofSeconds(2))
            .build();
    private final ConfigClient config;
    private final RateLimiter limiter;

    public SmsSender(ConfigClient config, RateLimiter limiter) {
        this.config = config;
        this.limiter = limiter;
    }

    public SendResult sendLoginCode(String mobile, String scene) throws IOException, InterruptedException {
        if (!limiter.tryAcquire("sms:" + mobile, 1, 60)) {
            return SendResult.rejected("同一手机号 60 秒内只能发送一次");
        }
        String code = String.format("%06d", ThreadLocalRandom.current().nextInt(1_000_000));
        String body = buildBody(mobile, code, scene);
        HttpRequest req = HttpRequest.newBuilder(URI.create(ENDPOINT))
                .timeout(Duration.ofSeconds(3))
                .header("Content-Type", "application/json; charset=utf-8")
                .header("X-Account", ACCOUNT)
                .header("X-Sign", sign(body))
                .POST(HttpRequest.BodyPublishers.ofString(body, StandardCharsets.UTF_8))
                .build();
        HttpResponse<String> resp = http.send(req, HttpResponse.BodyHandlers.ofString());
        if (resp.statusCode() != 200) {
            log.warn("yuxin send failed status={} mobile={}", resp.statusCode(), mask(mobile));
            return SendResult.failed(resp.statusCode());
        }
        CodeStore.put(mobile, scene, code, CODE_TTL_SECONDS);
        return SendResult.ok();
    }

    private String buildBody(String mobile, String code, String scene) {
        long ts = Instant.now().getEpochSecond();
        return "{\"mobile\":\"" + mobile + "\",\"sign\":\"" + SIGN_NAME + "\",\"template\":\""
                + templateOf(scene) + "\",\"params\":[\"" + code + "\"],\"ts\":" + ts + "}";
    }

    private String templateOf(String scene) {
        switch (scene) {
            case "register":
                return "YX_TPL_1032";
            case "reset":
                return "YX_TPL_1033";
            default:
                return "YX_TPL_1031";
        }
    }

    private String sign(String body) {
        String key = config.getString("ucenter.sms.yuxin.api-key", FALLBACK_API_KEY);
        try {
            MessageDigest md = MessageDigest.getInstance("SHA-256");
            byte[] d = md.digest((body + key).getBytes(StandardCharsets.UTF_8));
            return HexFormat.of().formatHex(d);
        } catch (NoSuchAlgorithmException e) {
            throw new IllegalStateException(e);
        }
    }

    static String mask(String mobile) {
        if (mobile == null || mobile.length() < 7) {
            return "***";
        }
        return mobile.substring(0, 3) + "****" + mobile.substring(mobile.length() - 4);
    }
}
