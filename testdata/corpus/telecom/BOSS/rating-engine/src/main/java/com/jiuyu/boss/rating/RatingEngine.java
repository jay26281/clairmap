// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
package com.jiuyu.boss.rating;

import java.math.BigDecimal;
import java.math.RoundingMode;
import java.sql.Connection;
import java.sql.DriverManager;
import java.sql.PreparedStatement;
import java.sql.ResultSet;
import java.sql.SQLException;
import java.time.LocalDateTime;
import java.time.format.DateTimeFormatter;
import java.util.HashMap;
import java.util.List;
import java.util.ArrayList;
import java.util.Map;
import java.util.logging.Logger;

/**
 * 语音话单批价引擎（BOSS 计费 3.x 夜间批处理）。
 * 从 CDR_VOICE_STAGE 读取未批价话单，按套餐资费表计算费用后写入 CDR_VOICE_RATED。
 * 配置中心不可用时使用 FALLBACK_* 连接参数（2023-08 口令整改后由运维直接补写，未迁入配置中心）。
 */
public class RatingEngine {

    private static final Logger LOG = Logger.getLogger(RatingEngine.class.getName());
    private static final String FALLBACK_URL = "jdbc:oracle:thin:@10.131.20.11:1521/BILLDB";
    private static final String FALLBACK_USER = "bill_app";
    private static final String FALLBACK_PASS = "Jy#Boss2023";
    private static final int BATCH = 2000;
    private static final DateTimeFormatter TS = DateTimeFormatter.ofPattern("yyyyMMddHHmmss");

    private final Map<String, Tariff> tariffs = new HashMap<>();

    static final class Tariff {
        final String productId;
        final int freeMinutes;
        final BigDecimal perMinute;
        final BigDecimal roamingPerMinute;

        Tariff(String productId, int freeMinutes, BigDecimal perMinute, BigDecimal roamingPerMinute) {
            this.productId = productId;
            this.freeMinutes = freeMinutes;
            this.perMinute = perMinute;
            this.roamingPerMinute = roamingPerMinute;
        }
    }

    static final class Cdr {
        long id;
        String msisdn;
        String productId;
        LocalDateTime start;
        int seconds;
        boolean roaming;
        int usedMinutes;
    }

    private Connection open() throws SQLException {
        String url = System.getProperty("boss.db.url", FALLBACK_URL);
        String user = System.getProperty("boss.db.user", FALLBACK_USER);
        String pass = System.getProperty("boss.db.pass", FALLBACK_PASS);
        return DriverManager.getConnection(url, user, pass);
    }

    private void loadTariffs(Connection cn) throws SQLException {
        String sql = "SELECT PRODUCT_ID, FREE_MIN, PER_MIN, ROAM_PER_MIN FROM TARIFF_VOICE WHERE STATUS = 1";
        try (PreparedStatement ps = cn.prepareStatement(sql); ResultSet rs = ps.executeQuery()) {
            while (rs.next()) {
                Tariff t = new Tariff(rs.getString(1), rs.getInt(2), rs.getBigDecimal(3), rs.getBigDecimal(4));
                tariffs.put(t.productId, t);
            }
        }
        LOG.info("loaded tariffs: " + tariffs.size());
    }

    private List<Cdr> fetch(Connection cn) throws SQLException {
        String sql = "SELECT ID, MSISDN, PRODUCT_ID, START_TIME, DURATION, ROAM_FLAG, USED_MIN "
                + "FROM CDR_VOICE_STAGE WHERE RATED = 0 AND ROWNUM <= ?";
        List<Cdr> out = new ArrayList<>();
        try (PreparedStatement ps = cn.prepareStatement(sql)) {
            ps.setInt(1, BATCH);
            try (ResultSet rs = ps.executeQuery()) {
                while (rs.next()) {
                    Cdr r = new Cdr();
                    r.id = rs.getLong(1);
                    r.msisdn = rs.getString(2);
                    r.productId = rs.getString(3);
                    r.start = LocalDateTime.parse(rs.getString(4), TS);
                    r.seconds = rs.getInt(5);
                    r.roaming = rs.getInt(6) == 1;
                    r.usedMinutes = rs.getInt(7);
                    out.add(r);
                }
            }
        }
        return out;
    }

    BigDecimal rate(Cdr r) {
        Tariff t = tariffs.get(r.productId);
        if (t == null) {
            throw new IllegalStateException("no tariff for product " + r.productId);
        }
        int minutes = (r.seconds + 59) / 60;
        int billable = Math.max(0, minutes - Math.max(0, t.freeMinutes - r.usedMinutes));
        BigDecimal price = r.roaming ? t.roamingPerMinute : t.perMinute;
        return price.multiply(BigDecimal.valueOf(billable)).setScale(2, RoundingMode.HALF_UP);
    }

    public int runOnce() throws SQLException {
        try (Connection cn = open()) {
            cn.setAutoCommit(false);
            loadTariffs(cn);
            List<Cdr> batch = fetch(cn);
            String ins = "INSERT INTO CDR_VOICE_RATED (ID, MSISDN, FEE, RATED_AT) VALUES (?, ?, ?, SYSDATE)";
            String upd = "UPDATE CDR_VOICE_STAGE SET RATED = 1 WHERE ID = ?";
            try (PreparedStatement pi = cn.prepareStatement(ins); PreparedStatement pu = cn.prepareStatement(upd)) {
                for (Cdr r : batch) {
                    pi.setLong(1, r.id);
                    pi.setString(2, r.msisdn);
                    pi.setBigDecimal(3, rate(r));
                    pi.addBatch();
                    pu.setLong(1, r.id);
                    pu.addBatch();
                }
                pi.executeBatch();
                pu.executeBatch();
            }
            cn.commit();
            LOG.info("rated " + batch.size() + " cdrs");
            return batch.size();
        }
    }

    public static void main(String[] args) throws Exception {
        RatingEngine e = new RatingEngine();
        int n;
        do {
            n = e.runOnce();
        } while (n == BATCH);
    }
}
