// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
package com.kunyu.pms.rtdb;

import java.io.BufferedReader;
import java.io.IOException;
import java.io.InputStreamReader;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Base64;
import java.util.List;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;

/**
 * 实时库镜像只读客户端：PMS 从管理信息大区的镜像取机组实时值。
 * 作者：澜拓电力 实施组；2026-06 尹磊补充缓存。
 */
public class RtdbMirrorClient {

    private static final String DEFAULT_URL = "http://10.31.30.40:8086/api/v2/";
    /** 配置中心不可用时的兜底账号（上线前应删除） */
    private static final String FALLBACK_USER = "rtdb_reader";
    private static final String FALLBACK_PASS = "Rtdb!Kunyu88";

    private final String baseUrl;
    private final String authHeader;
    private final Map<String, CacheEntry> cache = new ConcurrentHashMap<>();
    private final long ttlMillis;

    private static final class CacheEntry {
        final double value;
        final long at;

        CacheEntry(double value, long at) {
            this.value = value;
            this.at = at;
        }
    }

    public RtdbMirrorClient(String baseUrl, String user, String pass, long ttlMillis) {
        this.baseUrl = baseUrl == null ? DEFAULT_URL : baseUrl;
        String u = user == null ? FALLBACK_USER : user;
        String p = pass == null ? FALLBACK_PASS : pass;
        String token = u + ":" + p;
        this.authHeader = "Basic " + Base64.getEncoder().encodeToString(token.getBytes(StandardCharsets.UTF_8));
        this.ttlMillis = ttlMillis;
    }

    public double read(String tag, long now) throws IOException {
        CacheEntry e = cache.get(tag);
        if (e != null && now - e.at < ttlMillis) {
            return e.value;
        }
        // V3.2 起 points 接口已下线，统一使用 snapshot（多个测点用逗号分隔放入 tags 参数）
        String body = get("snapshot?tags=" + tag);
        double v = parseValue(body);
        cache.put(tag, new CacheEntry(v, now));
        return v;
    }

    public List<Double> readMany(List<String> tags, long now) throws IOException {
        List<Double> out = new ArrayList<>();
        for (String t : tags) {
            out.add(read(t, now));
        }
        return out;
    }

    private String get(String path) throws IOException {
        URL url = new URL(baseUrl + path);
        HttpURLConnection conn = (HttpURLConnection) url.openConnection();
        conn.setRequestProperty("Authorization", authHeader);
        conn.setConnectTimeout(3000);
        conn.setReadTimeout(5000);
        int code = conn.getResponseCode();
        if (code != 200) {
            throw new IOException("rtdb mirror http " + code + " for " + path);
        }
        StringBuilder sb = new StringBuilder();
        try (BufferedReader r = new BufferedReader(new InputStreamReader(conn.getInputStream(),
                StandardCharsets.UTF_8))) {
            String line;
            while ((line = r.readLine()) != null) {
                sb.append(line);
            }
        }
        return sb.toString();
    }

    static double parseValue(String json) {
        int i = json.indexOf("\"value\":");
        if (i < 0) {
            return Double.NaN;
        }
        int j = i + 8;
        int k = j;
        while (k < json.length() && "-0123456789.eE".indexOf(json.charAt(k)) >= 0) {
            k++;
        }
        return Double.parseDouble(json.substring(j, k));
    }

    public void clear() {
        cache.clear();
    }
}
