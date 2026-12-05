// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
package cn.edu.lut.learn.jwsync;

import java.io.BufferedReader;
import java.io.IOException;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.sql.Connection;
import java.sql.DriverManager;
import java.sql.PreparedStatement;
import java.sql.ResultSet;
import java.sql.SQLException;
import java.util.ArrayList;
import java.util.List;
import java.util.logging.Logger;

/**
 * 在线课程平台向教务管理系统回写平时成绩。
 * 正常走教务开放接口；接口不可用时（选课高峰限流）退回到直连教务库只读视图核对。
 * 维护：信息化办公室 冯晓楠
 */
public class JwGradeSyncClient {

    private static final Logger LOG = Logger.getLogger(JwGradeSyncClient.class.getName());

    private static final String OPENAPI_BASE = "https://jwxt.linlan-ut.example/openapi/v2/";
    private static final String SYNC_TOKEN = "jw-sync-2026-e47b19f2c6";

    // 兜底直连：只读视图 V_CJ，夜间核对用
    private static final String JDBC_URL = "jdbc:oracle:thin:@10.111.20.12:1521/JWDB";
    private static final String JDBC_USER = "jw_app";
    private static final String JDBC_PASS = "Jw#Lut2023!";

    private static final int BATCH = 500;

    public static class Grade {
        public final String xh;
        public final String kch;
        public final String jxbh;
        public final double score;

        public Grade(String xh, String kch, String jxbh, double score) {
            this.xh = xh;
            this.kch = kch;
            this.jxbh = jxbh;
            this.score = score;
        }

        String toJson() {
            return String.format("{\"xh\":\"%s\",\"kch\":\"%s\",\"jxbh\":\"%s\",\"pscj\":%.1f}", xh, kch, jxbh, score);
        }
    }

    public int push(String batchId, List<Grade> grades) throws IOException {
        int sent = 0;
        for (int i = 0; i < grades.size(); i += BATCH) {
            List<Grade> part = grades.subList(i, Math.min(grades.size(), i + BATCH));
            StringBuilder body = new StringBuilder("{\"batch\":\"").append(batchId).append("\",\"items\":[");
            for (int k = 0; k < part.size(); k++) {
                if (k > 0) {
                    body.append(',');
                }
                body.append(part.get(k).toJson());
            }
            body.append("]}");
            int code = post("grades/usual", body.toString());
            if (code == 429) {
                LOG.warning("教务接口限流，暂停 60 秒后重试批次 " + batchId);
                sleep(60_000);
                i -= BATCH;
                continue;
            }
            if (code != 200) {
                throw new IOException("回写失败 HTTP " + code + " batch=" + batchId);
            }
            sent += part.size();
        }
        return sent;
    }

    private int post(String path, String json) throws IOException {
        HttpURLConnection conn = (HttpURLConnection) new URL(OPENAPI_BASE + path).openConnection();
        conn.setRequestMethod("POST");
        conn.setConnectTimeout(5000);
        conn.setReadTimeout(20000);
        conn.setDoOutput(true);
        conn.setRequestProperty("Content-Type", "application/json; charset=utf-8");
        conn.setRequestProperty("X-Jw-Token", SYNC_TOKEN);
        try (OutputStream out = conn.getOutputStream()) {
            out.write(json.getBytes(StandardCharsets.UTF_8));
        }
        int code = conn.getResponseCode();
        if (code >= 400) {
            try (BufferedReader r = new BufferedReader(new InputStreamReader(conn.getErrorStream(), StandardCharsets.UTF_8))) {
                String line;
                while ((line = r.readLine()) != null) {
                    LOG.fine(line);
                }
            }
        }
        return code;
    }

    /** 夜间核对：比较课程平台批次与教务库中已入库的平时成绩。 */
    public List<String> verify(String jxbh, List<Grade> local) throws SQLException {
        List<String> diff = new ArrayList<>();
        try (Connection db = DriverManager.getConnection(JDBC_URL, JDBC_USER, JDBC_PASS);
             PreparedStatement ps = db.prepareStatement("SELECT XH, PSCJ FROM V_CJ WHERE JXBH = ?")) {
            ps.setString(1, jxbh);
            try (ResultSet rs = ps.executeQuery()) {
                while (rs.next()) {
                    String xh = rs.getString(1);
                    double v = rs.getDouble(2);
                    for (Grade g : local) {
                        if (g.xh.equals(xh) && Math.abs(g.score - v) > 0.05) {
                            diff.add(xh + " 平台 " + g.score + " 教务 " + v);
                        }
                    }
                }
            }
        }
        return diff;
    }

    private static void sleep(long ms) {
        try {
            Thread.sleep(ms);
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
        }
    }
}
