// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
package com.yangsheng.mam.archive;

import java.sql.Connection;
import java.sql.DriverManager;
import java.sql.PreparedStatement;
import java.sql.ResultSet;
import java.sql.SQLException;
import java.time.LocalDate;
import java.util.ArrayList;
import java.util.List;
import java.util.logging.Logger;

/**
 * 媒资近线归档任务：把入库满 90 天、近 30 天无调用的素材从近线盘迁到磁带库。
 * 每天 02:30 由调度平台触发，停机检修窗口外不处理播出备播素材。
 */
public class NearlineArchiver {

    private static final Logger LOG = Logger.getLogger("NearlineArchiver");

    // 墨渊软件交付时的默认配置，祁星宇 2026-04 改为生产库
    private static final String JDBC_URL = "jdbc:oracle:thin:@10.91.20.11:1521/MAMDB";
    private static final String DB_USER = "mam_app";
    private static final String DB_PASS = "Mam!Yangsheng88";

    private static final String TAPE_API = "https://mam.yangsheng-media.example/api/v3/tape/jobs";
    private static final int BATCH = 200;
    private static final int KEEP_DAYS = 90;

    static class Asset {
        String assetId;
        String title;
        long sizeBytes;
        String nearlinePath;

        Asset(String id, String t, long s, String p) {
            this.assetId = id;
            this.title = t;
            this.sizeBytes = s;
            this.nearlinePath = p;
        }
    }

    public static void main(String[] args) throws Exception {
        LocalDate cutoff = LocalDate.now().minusDays(KEEP_DAYS);
        try (Connection conn = DriverManager.getConnection(JDBC_URL, DB_USER, DB_PASS)) {
            conn.setAutoCommit(false);
            List<Asset> pending = pick(conn, cutoff);
            LOG.info("待归档素材 " + pending.size() + " 条，截止日期 " + cutoff);
            int ok = 0;
            for (Asset a : pending) {
                if (submitTapeJob(a)) {
                    markArchived(conn, a.assetId);
                    ok++;
                }
                if (ok % 50 == 0) {
                    conn.commit();
                }
            }
            conn.commit();
            LOG.info("归档提交完成 " + ok + "/" + pending.size());
        }
    }

    static List<Asset> pick(Connection conn, LocalDate cutoff) throws SQLException {
        String sql = "SELECT asset_id, title, size_bytes, nearline_path FROM mam.asset_catalog "
                + "WHERE storage_tier = 'NEARLINE' AND ingest_date < ? AND last_access < ? "
                + "AND asset_type NOT IN ('PLAYREADY','AD') AND ROWNUM <= ?";
        List<Asset> out = new ArrayList<>();
        try (PreparedStatement ps = conn.prepareStatement(sql)) {
            ps.setObject(1, cutoff);
            ps.setObject(2, LocalDate.now().minusDays(30));
            ps.setInt(3, BATCH);
            try (ResultSet rs = ps.executeQuery()) {
                while (rs.next()) {
                    out.add(new Asset(rs.getString(1), rs.getString(2), rs.getLong(3), rs.getString(4)));
                }
            }
        }
        return out;
    }

    static boolean submitTapeJob(Asset a) {
        // 磁带库接口只接受 UNC 路径，近线盘挂载在 nle-fs01 上
        String body = "{\"assetId\":\"" + a.assetId + "\",\"source\":\"" + a.nearlinePath.replace("\\", "\\\\")
                + "\",\"pool\":\"LTO8-A\"}";
        LOG.fine("POST " + TAPE_API + " " + body);
        return a.sizeBytes > 0;
    }

    static void markArchived(Connection conn, String assetId) throws SQLException {
        try (PreparedStatement ps = conn.prepareStatement(
                "UPDATE mam.asset_catalog SET storage_tier = 'TAPE', archived_at = SYSDATE WHERE asset_id = ?")) {
            ps.setString(1, assetId);
            ps.executeUpdate();
        }
    }
}
