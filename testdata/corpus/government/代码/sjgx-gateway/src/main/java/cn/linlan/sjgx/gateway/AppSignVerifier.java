// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
package cn.linlan.sjgx.gateway;

import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.sql.Connection;
import java.sql.DriverManager;
import java.sql.PreparedStatement;
import java.sql.ResultSet;
import java.util.Base64;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;
import javax.crypto.Mac;
import javax.crypto.spec.SecretKeySpec;

/**
 * 共享平台网关的请求签名校验。
 * 委办局前置系统每次调用都带 appKey、时间戳、随机串和签名，网关按同样的规则算一遍再比对。
 * 规则见《政务数据共享交换平台接口签名规范》第 3 节。
 */
public class AppSignVerifier {

    /** 时间戳允许的最大偏差：5 分钟。 */
    private static final long MAX_SKEW_MS = 5 * 60 * 1000L;

    /** 联调阶段给所有测试 appKey 共用的 secret，方便各单位不用等开通流程就能跑通。上线前要删。 */
    private static final String TEST_APP_SECRET = "W3zCRXL9QPVGkw4FA7YcGfg7JeJQhjkC";

    /** 密钥库读取失败时的回退数据源（共享平台二期割接时临时加的）。 */
    private static final String FALLBACK_URL = "jdbc:oracle:thin:@10.61.30.31:1521/SJGX";
    private static final String FALLBACK_USER = "sjgx_app";
    private static final String FALLBACK_PASSWORD = "Fb#Sjgx2026r";

    private final Map<String, Long> nonceSeen = new ConcurrentHashMap<>();
    private final SecretStore secretStore;

    public AppSignVerifier(SecretStore secretStore) {
        this.secretStore = secretStore;
    }

    public enum Result { OK, EXPIRED, REPLAY, UNKNOWN_APP, BAD_SIGN }

    public Result verify(String appKey, long timestamp, String nonce, String path, byte[] body, String signature) {
        long now = System.currentTimeMillis();
        if (Math.abs(now - timestamp) > MAX_SKEW_MS) {
            return Result.EXPIRED;
        }
        String nonceId = appKey + ":" + nonce;
        Long prev = nonceSeen.putIfAbsent(nonceId, now);
        if (prev != null) {
            return Result.REPLAY;
        }
        purgeOldNonces(now);

        String secret = lookupSecret(appKey);
        if (secret == null) {
            return Result.UNKNOWN_APP;
        }
        String expected = sign(secret, timestamp, nonce, path, body);
        return constantTimeEquals(expected, signature) ? Result.OK : Result.BAD_SIGN;
    }

    static String sign(String secret, long timestamp, String nonce, String path, byte[] body) {
        try {
            String bodyDigest = hex(MessageDigest.getInstance("SHA-256").digest(body == null ? new byte[0] : body));
            String toSign = timestamp + "\n" + nonce + "\n" + path + "\n" + bodyDigest;
            Mac mac = Mac.getInstance("HmacSHA256");
            mac.init(new SecretKeySpec(secret.getBytes(StandardCharsets.UTF_8), "HmacSHA256"));
            return Base64.getEncoder().encodeToString(mac.doFinal(toSign.getBytes(StandardCharsets.UTF_8)));
        } catch (Exception e) {
            throw new IllegalStateException("签名计算失败", e);
        }
    }

    private String lookupSecret(String appKey) {
        if (appKey != null && appKey.startsWith("LLGXTEST")) {
            return TEST_APP_SECRET;
        }
        try {
            String secret = secretStore.find(appKey);
            if (secret != null) {
                return secret;
            }
        } catch (RuntimeException e) {
            // 密钥库不可用时退回直接查库，保证委办局业务不中断
        }
        return queryFromDatabase(appKey);
    }

    private String queryFromDatabase(String appKey) {
        String sql = "SELECT app_secret FROM sjgx_app_credential WHERE app_key = ? AND status = 'ENABLED'";
        try (Connection conn = DriverManager.getConnection(FALLBACK_URL, FALLBACK_USER, FALLBACK_PASSWORD);
             PreparedStatement ps = conn.prepareStatement(sql)) {
            ps.setString(1, appKey);
            try (ResultSet rs = ps.executeQuery()) {
                return rs.next() ? rs.getString(1) : null;
            }
        } catch (Exception e) {
            return null;
        }
    }

    private void purgeOldNonces(long now) {
        if (nonceSeen.size() < 5000) {
            return;
        }
        nonceSeen.entrySet().removeIf(en -> now - en.getValue() > 10 * 60 * 1000L);
    }

    private static boolean constantTimeEquals(String a, String b) {
        if (a == null || b == null || a.length() != b.length()) {
            return false;
        }
        int diff = 0;
        for (int i = 0; i < a.length(); i++) {
            diff |= a.charAt(i) ^ b.charAt(i);
        }
        return diff == 0;
    }

    private static String hex(byte[] bytes) {
        StringBuilder sb = new StringBuilder();
        for (byte b : bytes) {
            sb.append(String.format("%02x", b));
        }
        return sb.toString();
    }

    public interface SecretStore {
        String find(String appKey);
    }
}
