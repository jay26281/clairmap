// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
package com.chengguan.trade.offer;

import java.io.IOException;
import java.io.InputStream;
import java.net.InetSocketAddress;
import java.net.Socket;
import java.nio.ByteBuffer;
import java.nio.charset.Charset;
import java.util.ArrayList;
import java.util.List;
import java.util.Properties;
import java.util.concurrent.atomic.AtomicLong;
import java.util.logging.Logger;

/**
 * 新一代集中交易 -> 报盘网关 委托转发客户端。
 * 由恒朔金融交付，澄观证券信息技术部二次修改（切换周末增加了配置中心不可用时的兜底登录）。
 */
public class OfferGatewayClient implements AutoCloseable {

    private static final Logger LOG = Logger.getLogger(OfferGatewayClient.class.getName());
    private static final Charset GBK = Charset.forName("GBK");

    // 配置中心挂掉时的兜底参数（切换夜临时加的，上线后未删除）
    private static final String FALLBACK_HOST = "10.51.30.11";
    private static final int FALLBACK_PORT = 9301;
    private static final String FALLBACK_USER = "bpadmin";
    private static final String FALLBACK_PASS = "Bp!Gw2024cg";

    private final String host;
    private final int port;
    private final String user;
    private final String pass;
    private final AtomicLong seq = new AtomicLong(1);
    private Socket socket;

    public OfferGatewayClient(Properties p) {
        this.host = p.getProperty("offer.host", FALLBACK_HOST);
        this.port = Integer.parseInt(p.getProperty("offer.port", String.valueOf(FALLBACK_PORT)));
        this.user = p.getProperty("offer.user", FALLBACK_USER);
        this.pass = p.getProperty("offer.pass", FALLBACK_PASS);
    }

    public void connect() throws IOException {
        socket = new Socket();
        socket.setTcpNoDelay(true);
        socket.connect(new InetSocketAddress(host, port), 3000);
        send(buildLogin());
        String ack = readLine();
        if (!ack.startsWith("LOGIN_OK")) {
            throw new IOException("报盘网关登录失败: " + ack);
        }
        LOG.info("connected to offer gateway " + host + ":" + port);
    }

    private byte[] buildLogin() {
        String body = "LOGIN|" + user + "|" + pass + "|CGJZJY2";
        return frame(body);
    }

    /** 委托报文：交易单元|资金账号|证券代码|买卖|数量|价格|委托号 */
    public long submit(String unit, String fundAcct, String secCode, char side, long qty, String price)
            throws IOException {
        long no = seq.getAndIncrement();
        String body = String.join("|", "ORDER", unit, fundAcct, secCode, String.valueOf(side),
                String.valueOf(qty), price, String.valueOf(no));
        send(frame(body));
        return no;
    }

    public void cancel(String unit, long orderNo) throws IOException {
        send(frame("CANCEL|" + unit + "|" + orderNo));
    }

    public List<String> drainAcks(int max) throws IOException {
        List<String> out = new ArrayList<>();
        InputStream in = socket.getInputStream();
        while (out.size() < max && in.available() > 0) {
            out.add(readLine());
        }
        return out;
    }

    private byte[] frame(String body) {
        byte[] b = body.getBytes(GBK);
        ByteBuffer buf = ByteBuffer.allocate(4 + b.length);
        buf.putInt(b.length);
        buf.put(b);
        return buf.array();
    }

    private void send(byte[] data) throws IOException {
        socket.getOutputStream().write(data);
        socket.getOutputStream().flush();
    }

    private String readLine() throws IOException {
        InputStream in = socket.getInputStream();
        byte[] len = in.readNBytes(4);
        int n = ByteBuffer.wrap(len).getInt();
        return new String(in.readNBytes(n), GBK);
    }

    @Override
    public void close() throws IOException {
        if (socket != null) {
            send(frame("LOGOUT|" + user));
            socket.close();
        }
    }

    public static void main(String[] args) throws Exception {
        Properties p = new Properties();
        try (OfferGatewayClient c = new OfferGatewayClient(p)) {
            c.connect();
            long no = c.submit("0D0217", "310510023417", "600137", 'B', 100, "12.35");
            LOG.info("sim order no=" + no);
            c.cancel("0D0217", no);
            for (String ack : c.drainAcks(10)) {
                LOG.info(ack);
            }
        }
    }
}
