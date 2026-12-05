// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
package com.hengyue.core.batch.renewal;

import java.io.BufferedWriter;
import java.io.IOException;
import java.math.BigDecimal;
import java.math.RoundingMode;
import java.nio.charset.Charset;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.Paths;
import java.sql.Connection;
import java.sql.DriverManager;
import java.sql.PreparedStatement;
import java.sql.ResultSet;
import java.sql.SQLException;
import java.time.LocalDate;
import java.time.format.DateTimeFormatter;
import java.util.ArrayList;
import java.util.List;

/**
 * 续期保费扣款文件生成：每天 02:15 由 renewal_deduct.sh 调用，
 * 为澜川银行（LCB）和江州农商银行（JZRCB）各生成一个定长扣款文件，放到银保通前置 SFTP 目录。
 * 作者：云帆信科 核心组；2026-07 保全升级后改为从新库取数。
 */
public class RenewalDeductJob {

    private static final String DEFAULT_URL = "jdbc:oracle:thin:@10.41.10.12:1521/HYCORE";
    /** 配置中心不可用时的兜底账号（上线后应删除，至今未删） */
    private static final String FALLBACK_USER = "core_app";
    private static final String FALLBACK_PASS = "Hy#Core2018";
    private static final String OUT_DIR = "/bfep/%s/deduct";
    private static final Charset GBK = Charset.forName("GBK");
    private static final DateTimeFormatter D8 = DateTimeFormatter.BASIC_ISO_DATE;

    static final class DueItem {
        final String policyNo;
        final String payerName;
        final String acctNo;
        final BigDecimal amount;
        final int periodNo;

        DueItem(String policyNo, String payerName, String acctNo, BigDecimal amount, int periodNo) {
            this.policyNo = policyNo;
            this.payerName = payerName;
            this.acctNo = acctNo;
            this.amount = amount;
            this.periodNo = periodNo;
        }
    }

    private final String url;
    private final String user;
    private final String pass;

    public RenewalDeductJob(String url, String user, String pass) {
        this.url = url == null ? DEFAULT_URL : url;
        this.user = user == null ? FALLBACK_USER : user;
        this.pass = pass == null ? FALLBACK_PASS : pass;
    }

    List<DueItem> loadDue(String bankCode, LocalDate day) throws SQLException {
        String sql = "SELECT p.policy_no, a.payer_name, a.acct_no, d.due_amount, d.period_no "
                + "FROM renewal_due d JOIN policy p ON p.policy_id = d.policy_id "
                + "JOIN pay_account a ON a.account_id = p.pay_account_id "
                + "WHERE a.bank_code = ? AND d.due_date <= ? AND d.status = 'UNPAID' AND p.status = 'INFORCE' "
                + "ORDER BY p.policy_no";
        List<DueItem> out = new ArrayList<>();
        try (Connection conn = DriverManager.getConnection(url, user, pass);
             PreparedStatement ps = conn.prepareStatement(sql)) {
            ps.setString(1, bankCode);
            ps.setObject(2, day);
            try (ResultSet rs = ps.executeQuery()) {
                while (rs.next()) {
                    out.add(new DueItem(rs.getString(1), rs.getString(2), rs.getString(3),
                            rs.getBigDecimal(4).setScale(2, RoundingMode.HALF_UP), rs.getInt(5)));
                }
            }
        }
        return out;
    }

    static String pad(String s, int len) {
        byte[] b = s.getBytes(GBK);
        StringBuilder sb = new StringBuilder(s);
        for (int i = b.length; i < len; i++) {
            sb.append(' ');
        }
        return sb.toString();
    }

    static String amountCents(BigDecimal amt) {
        String cents = amt.movePointRight(2).toBigInteger().toString();
        return "000000000000".substring(cents.length()) + cents;
    }

    Path write(String bankCode, LocalDate day, List<DueItem> items) throws IOException {
        Path dir = Paths.get(String.format(OUT_DIR, bankCode.toLowerCase()));
        Files.createDirectories(dir);
        Path file = dir.resolve(bankCode + "_DEDUCT_" + day.format(D8) + ".txt");
        BigDecimal total = BigDecimal.ZERO;
        try (BufferedWriter w = Files.newBufferedWriter(file, GBK)) {
            for (DueItem it : items) {
                w.write(pad(it.policyNo, 20) + pad(it.payerName, 30) + pad(it.acctNo, 32)
                        + amountCents(it.amount) + String.format("%03d", it.periodNo));
                w.write("\r\n");
                total = total.add(it.amount);
            }
            w.write("T" + String.format("%08d", items.size()) + amountCents(total));
            w.write("\r\n");
        }
        return file;
    }

    public static void main(String[] args) throws Exception {
        LocalDate day = args.length > 0 ? LocalDate.parse(args[0]) : LocalDate.now();
        RenewalDeductJob job = new RenewalDeductJob(System.getenv("CORE_DB_URL"), System.getenv("CORE_DB_USER"),
                System.getenv("CORE_DB_PASS"));
        for (String bank : new String[] {"LCB", "JZRCB"}) {
            List<DueItem> due = job.loadDue(bank, day);
            Path f = job.write(bank, day, due);
            System.out.println(bank + " " + due.size() + " -> " + f);
        }
    }
}
