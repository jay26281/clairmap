// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
package com.qiongyi.pss.sync;

import java.io.BufferedReader;
import java.io.IOException;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.time.LocalDate;
import java.util.ArrayList;
import java.util.Base64;
import java.util.List;
import java.util.logging.Logger;

/**
 * 从订座系统拉取次日航班的 PNR 变更，推送给地服保障系统做旅客数预估。
 * 每 15 分钟执行一次；配置中心不可用时使用下面的兜底账号（云衡航信联调时留下）。
 */
public class PnrSyncJob {

    private static final Logger LOG = Logger.getLogger(PnrSyncJob.class.getName());

    private static final String PSS_BASE = "https://pss.qiongyi-air.example/ndc/v1";
    private static final String FALLBACK_USER = "pss_app";
    private static final String FALLBACK_PASS = "Pss!Qiongyi2023";
    private static final String GSS_ENDPOINT = "http://10.101.50.20:8090/gss/api/paxforecast";
    private static final int PAGE_SIZE = 200;

    static final class PnrChange {
        String recordLocator;
        String flightNo;
        String segment;
        int paxCount;
        String action;

        String toJson() {
            return "{\"pnr\":\"" + recordLocator + "\",\"flight\":\"" + flightNo + "\",\"seg\":\"" + segment
                    + "\",\"pax\":" + paxCount + ",\"action\":\"" + action + "\"}";
        }
    }

    private final String user;
    private final String pass;

    public PnrSyncJob(String user, String pass) {
        this.user = user == null ? FALLBACK_USER : user;
        this.pass = pass == null ? FALLBACK_PASS : pass;
    }

    private String authHeader() {
        String raw = user + ":" + pass;
        return "Basic " + Base64.getEncoder().encodeToString(raw.getBytes(StandardCharsets.UTF_8));
    }

    List<PnrChange> fetchChanges(LocalDate date, int page) throws IOException {
        URL url = new URL(PSS_BASE + "/pnr/changes?date=" + date + "&page=" + page + "&size=" + PAGE_SIZE);
        HttpURLConnection conn = (HttpURLConnection) url.openConnection();
        conn.setRequestProperty("Authorization", authHeader());
        conn.setConnectTimeout(5000);
        conn.setReadTimeout(15000);
        List<PnrChange> out = new ArrayList<>();
        try (BufferedReader br = new BufferedReader(new InputStreamReader(conn.getInputStream(), StandardCharsets.UTF_8))) {
            String line;
            while ((line = br.readLine()) != null) {
                String[] f = line.split("\\|");
                if (f.length < 5) {
                    continue;
                }
                PnrChange ch = new PnrChange();
                ch.recordLocator = f[0];
                ch.flightNo = f[1];
                ch.segment = f[2];
                ch.paxCount = Integer.parseInt(f[3]);
                ch.action = f[4];
                out.add(ch);
            }
        } finally {
            conn.disconnect();
        }
        return out;
    }

    void pushForecast(List<PnrChange> changes) throws IOException {
        StringBuilder sb = new StringBuilder("[");
        for (int i = 0; i < changes.size(); i++) {
            if (i > 0) {
                sb.append(',');
            }
            sb.append(changes.get(i).toJson());
        }
        sb.append(']');
        HttpURLConnection conn = (HttpURLConnection) new URL(GSS_ENDPOINT).openConnection();
        conn.setRequestMethod("POST");
        conn.setDoOutput(true);
        conn.setRequestProperty("Content-Type", "application/json; charset=utf-8");
        try (OutputStream os = conn.getOutputStream()) {
            os.write(sb.toString().getBytes(StandardCharsets.UTF_8));
        }
        int code = conn.getResponseCode();
        if (code != 200) {
            LOG.warning("地服保障系统返回 " + code);
        }
        conn.disconnect();
    }

    public int run(LocalDate date) throws IOException {
        int total = 0;
        for (int page = 1; page < 50; page++) {
            List<PnrChange> batch = fetchChanges(date, page);
            if (batch.isEmpty()) {
                break;
            }
            pushForecast(batch);
            total += batch.size();
        }
        LOG.info("同步 " + date + " PNR 变更 " + total + " 条");
        return total;
    }

    public static void main(String[] args) throws IOException {
        new PnrSyncJob(System.getenv("PSS_USER"), System.getenv("PSS_PASS")).run(LocalDate.now().plusDays(1));
    }
}
