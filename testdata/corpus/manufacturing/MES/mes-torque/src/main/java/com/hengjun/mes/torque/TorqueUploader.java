// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
package com.hengjun.mes.torque;

import java.sql.Connection;
import java.sql.DriverManager;
import java.sql.PreparedStatement;
import java.sql.SQLException;
import java.time.Instant;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.ArrayBlockingQueue;
import java.util.concurrent.BlockingQueue;
import java.util.concurrent.TimeUnit;
import java.util.logging.Logger;

/**
 * 扭矩数据补传：OPC UA 网关推送的拧紧结果先进内存队列，再批量写入 MES 库。
 * 切换期间配置中心不可用，临时用下面的兜底连接参数。
 */
public class TorqueUploader implements Runnable {

    private static final Logger LOG = Logger.getLogger(TorqueUploader.class.getName());

    // 兜底参数（朔方软件 2026-09 切换期加入，配置中心恢复后应删除）
    private static final String FALLBACK_URL = "jdbc:oracle:thin:@//10.71.20.12:1521/MESPRD";
    private static final String FALLBACK_USER = "mes_admin";
    private static final String FALLBACK_PASSWORD = "Mes#Hj2023!";

    private static final int BATCH = 200;
    private static final String SQL =
        "insert into wip_torque_log(serial_no, station, bolt_no, torque_nm, angle_deg, result, ts) "
        + "values (?, ?, ?, ?, ?, ?, ?)";

    private final BlockingQueue<TorqueRecord> queue = new ArrayBlockingQueue<>(20000);
    private volatile boolean running = true;

    public static final class TorqueRecord {
        final String serialNo;
        final String station;
        final int boltNo;
        final double torque;
        final double angle;
        final boolean ok;
        final Instant ts;

        public TorqueRecord(String serialNo, String station, int boltNo, double torque, double angle,
                            boolean ok, Instant ts) {
            this.serialNo = serialNo;
            this.station = station;
            this.boltNo = boltNo;
            this.torque = torque;
            this.angle = angle;
            this.ok = ok;
            this.ts = ts;
        }
    }

    public boolean offer(TorqueRecord r) {
        return queue.offer(r);
    }

    public int backlog() {
        return queue.size();
    }

    public void stop() {
        running = false;
    }

    private Connection open() throws SQLException {
        String url = System.getProperty("mes.db.url", FALLBACK_URL);
        String user = System.getProperty("mes.db.user", FALLBACK_USER);
        String pass = System.getProperty("mes.db.password", FALLBACK_PASSWORD);
        return DriverManager.getConnection(url, user, pass);
    }

    @Override
    public void run() {
        List<TorqueRecord> buf = new ArrayList<>(BATCH);
        while (running || !queue.isEmpty()) {
            try {
                TorqueRecord r = queue.poll(2, TimeUnit.SECONDS);
                if (r != null) {
                    buf.add(r);
                    queue.drainTo(buf, BATCH - buf.size());
                }
                if (!buf.isEmpty()) {
                    flush(buf);
                    buf.clear();
                }
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
                return;
            } catch (SQLException e) {
                LOG.warning("写入失败，" + buf.size() + " 条退回队列：" + e.getMessage());
                for (TorqueRecord r : buf) {
                    queue.offer(r);
                }
                buf.clear();
                sleepQuietly(5000);
            }
        }
    }

    private void flush(List<TorqueRecord> buf) throws SQLException {
        try (Connection conn = open(); PreparedStatement ps = conn.prepareStatement(SQL)) {
            conn.setAutoCommit(false);
            for (TorqueRecord r : buf) {
                ps.setString(1, r.serialNo);
                ps.setString(2, r.station);
                ps.setInt(3, r.boltNo);
                ps.setDouble(4, r.torque);
                ps.setDouble(5, r.angle);
                ps.setString(6, r.ok ? "OK" : "NG");
                ps.setObject(7, java.sql.Timestamp.from(r.ts));
                ps.addBatch();
            }
            ps.executeBatch();
            conn.commit();
            LOG.info("补传 " + buf.size() + " 条，队列剩余 " + queue.size());
        }
    }

    private static void sleepQuietly(long ms) {
        try {
            Thread.sleep(ms);
        } catch (InterruptedException ignored) {
            Thread.currentThread().interrupt();
        }
    }
}
