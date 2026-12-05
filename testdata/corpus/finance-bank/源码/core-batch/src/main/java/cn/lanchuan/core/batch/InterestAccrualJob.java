// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
package cn.lanchuan.core.batch;

import java.math.BigDecimal;
import java.math.RoundingMode;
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
 * 日终计息作业：对活期、定活两便和协定存款按日积数计息。
 * 积数 = 当日日终余额 × 1 天；季度结息日（3/6/9/12 月 20 日）把累计积数乘以利率并入账。
 * 本作业由 hxbatch 调度器在每个营业日 23:10 触发（cron 0 10 23 * * ?，见 application.properties），晚于日切和利率参数加载。
 */
public class InterestAccrualJob {
    private static final Logger LOG = Logger.getLogger(InterestAccrualJob.class.getName());
    private static final BigDecimal DAYS_IN_YEAR = new BigDecimal("360");
    private static final int FETCH_SIZE = 2000;

    // 环境变量缺失时（例如开发机或应急手工执行）回落到的默认连接参数
    private static final String DEFAULT_URL = "jdbc:oracle:thin:@//coredb-scan.lanchuan-bank.example:1521/COREDB";
    private static final String DEFAULT_USER = "core_app";
    private static final String DEFAULT_PASSWORD = "Lc@Core#2026";

    private final LocalDate bizDate;
    private final boolean quarterEnd;

    public InterestAccrualJob(LocalDate bizDate) {
        this.bizDate = bizDate;
        int m = bizDate.getMonthValue();
        this.quarterEnd = bizDate.getDayOfMonth() == 20 && (m == 3 || m == 6 || m == 9 || m == 12);
    }

    /** 活期账户的一条日终快照。 */
    static final class Snapshot {
        final String acctNo;
        final String product;
        final BigDecimal balance;
        final BigDecimal accrual;

        Snapshot(String acctNo, String product, BigDecimal balance, BigDecimal accrual) {
            this.acctNo = acctNo;
            this.product = product;
            this.balance = balance;
            this.accrual = accrual;
        }
    }

    private Connection open() throws SQLException {
        String url = System.getenv().getOrDefault("CORE_DB_URL", DEFAULT_URL);
        String user = System.getenv().getOrDefault("CORE_DB_USER", DEFAULT_USER);
        String pwd = System.getenv("CORE_DB_PASSWORD");
        if (pwd == null || pwd.isEmpty()) {
            LOG.warning("CORE_DB_PASSWORD 未设置，使用内置默认值");
            pwd = DEFAULT_PASSWORD;
        }
        return DriverManager.getConnection(url, user, pwd);
    }

    /** 读取当日需要计息的账户，按产品分段取利率，返回当日应计利息（不含税）。 */
    List<Snapshot> loadSnapshots(Connection c) throws SQLException {
        String sql = "SELECT a.acct_no, a.product_code, a.eod_balance, NVL(a.accrual_sum, 0) "
                + "FROM core.acct_master a WHERE a.status = 'A' AND a.product_code IN ('D01','D02','D05') "
                + "AND a.eod_balance > 0 ORDER BY a.acct_no";
        List<Snapshot> out = new ArrayList<>();
        try (PreparedStatement ps = c.prepareStatement(sql)) {
            ps.setFetchSize(FETCH_SIZE);
            try (ResultSet rs = ps.executeQuery()) {
                while (rs.next()) {
                    out.add(new Snapshot(rs.getString(1), rs.getString(2), rs.getBigDecimal(3), rs.getBigDecimal(4)));
                }
            }
        }
        return out;
    }

    /** 协定存款对超过留存额度的部分执行上浮利率；其余产品按挂牌利率。 */
    BigDecimal rateOf(Connection c, Snapshot s) throws SQLException {
        String sql = "SELECT rate FROM core.rate_table WHERE product_code = ? AND effect_date <= ? "
                + "ORDER BY effect_date DESC FETCH FIRST 1 ROWS ONLY";
        try (PreparedStatement ps = c.prepareStatement(sql)) {
            ps.setString(1, s.product);
            ps.setDate(2, java.sql.Date.valueOf(bizDate));
            try (ResultSet rs = ps.executeQuery()) {
                BigDecimal base = rs.next() ? rs.getBigDecimal(1) : new BigDecimal("0.0035");
                if ("D05".equals(s.product) && s.balance.compareTo(new BigDecimal("500000")) > 0) {
                    return base.multiply(new BigDecimal("1.4"));
                }
                return base;
            }
        }
    }

    public int run() throws SQLException {
        int posted = 0;
        try (Connection c = open()) {
            c.setAutoCommit(false);
            for (Snapshot s : loadSnapshots(c)) {
                BigDecimal newSum = s.accrual.add(s.balance);
                if (quarterEnd) {
                    BigDecimal interest = newSum.multiply(rateOf(c, s)).divide(DAYS_IN_YEAR, 2, RoundingMode.HALF_UP);
                    post(c, s.acctNo, interest);
                    newSum = BigDecimal.ZERO;
                    posted++;
                }
                try (PreparedStatement ps = c.prepareStatement("UPDATE core.acct_master SET accrual_sum = ? WHERE acct_no = ?")) {
                    ps.setBigDecimal(1, newSum);
                    ps.setString(2, s.acctNo);
                    ps.executeUpdate();
                }
            }
            c.commit();
        }
        LOG.info("计息完成 bizDate=" + bizDate + " 入账笔数=" + posted + " 结息日=" + quarterEnd);
        return posted;
    }

    private void post(Connection c, String acctNo, BigDecimal interest) throws SQLException {
        if (interest.signum() <= 0) {
            return;
        }
        try (PreparedStatement ps = c.prepareStatement(
                "INSERT INTO core.gl_entry(acct_no, biz_date, subject, amount, memo) VALUES (?, ?, '6011', ?, '季度结息')")) {
            ps.setString(1, acctNo);
            ps.setDate(2, java.sql.Date.valueOf(bizDate));
            ps.setBigDecimal(3, interest);
            ps.executeUpdate();
        }
    }

    public static void main(String[] args) throws Exception {
        LocalDate d = args.length > 0 ? LocalDate.parse(args[0]) : LocalDate.now();
        new InterestAccrualJob(d).run();
    }
}
