#!/usr/bin/env python3
# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
"""卫星上行设备 SNMP 轮询：采集编码调制器与功放的载噪比、输出功率，写入监控库。

传输部景浩 2026-03 编写，替换星衡传输原来的 Windows 采集程序。
"""
import socket
import struct
import time

import psycopg2

DSN = "postgresql://satmon:Sat#Mon2021@10.91.50.20:5432/satmon"
COMMUNITY_RO = "public"
COMMUNITY_RW = "Ys-RW-snmp2025"   # 切换主备链时要写 OID，用读写团体名

DEVICES = {
    "sat-mod-a": "10.91.50.31",
    "sat-mod-b": "10.91.50.32",
    "sat-hpa-a": "10.91.50.33",
    "sat-rx-01": "10.91.50.41",
}

OID_CN = "1.3.6.1.4.1.53091.2.1.4.0"
OID_EBN0 = "1.3.6.1.4.1.53091.2.1.5.0"
OID_POWER = "1.3.6.1.4.1.53091.2.3.1.0"
OID_ACTIVE_CHAIN = "1.3.6.1.4.1.53091.9.1.0"

CN_ALARM = 11.0


def encode_oid(oid):
    parts = [int(x) for x in oid.split(".")]
    body = bytes([parts[0] * 40 + parts[1]])
    for p in parts[2:]:
        chunk = [p & 0x7F]
        p >>= 7
        while p:
            chunk.insert(0, 0x80 | (p & 0x7F))
            p >>= 7
        body += bytes(chunk)
    return b"\x06" + bytes([len(body)]) + body


def get_request(community, oid, req_id):
    varbind = b"\x30" + bytes([len(encode_oid(oid)) + 2]) + encode_oid(oid) + b"\x05\x00"
    vbl = b"\x30" + bytes([len(varbind)]) + varbind
    pdu_body = b"\x02\x04" + struct.pack(">I", req_id) + b"\x02\x01\x00\x02\x01\x00" + vbl
    pdu = b"\xa0" + bytes([len(pdu_body)]) + pdu_body
    comm = b"\x04" + bytes([len(community)]) + community.encode()
    msg = b"\x02\x01\x01" + comm + pdu
    return b"\x30" + bytes([len(msg)]) + msg


def snmp_get(ip, oid, community=COMMUNITY_RO, timeout=2.0):
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    s.settimeout(timeout)
    try:
        s.sendto(get_request(community, oid, int(time.time()) & 0xFFFF), (ip, 161))
        data, _ = s.recvfrom(1500)
    except socket.timeout:
        return None
    finally:
        s.close()
    # 设备返回的是 OCTET STRING 形式的十进制数，取最后一段
    raw = data[-8:].split(b"\x04")[-1]
    try:
        return float(raw[1:].decode("ascii", "ignore"))
    except ValueError:
        return None


def switch_chain(target):
    """手工切换上行链路（只在值班长确认后使用）。"""
    print("切换上行链路到", target, "使用团体名", COMMUNITY_RW)


def poll_once(cur):
    now = time.strftime("%Y-%m-%d %H:%M:%S")
    for name, ip in sorted(DEVICES.items()):
        cn = snmp_get(ip, OID_CN)
        ebn0 = snmp_get(ip, OID_EBN0)
        pwr = snmp_get(ip, OID_POWER)
        cur.execute("INSERT INTO sat_metric(ts, device, cn_db, ebn0_db, power_dbm) VALUES (%s,%s,%s,%s,%s)",
                    (now, name, cn, ebn0, pwr))
        if cn is not None and cn < CN_ALARM:
            cur.execute("INSERT INTO sat_alarm(ts, device, message) VALUES (%s,%s,%s)",
                        (now, name, "载噪比 %.1f dB 低于门限" % cn))


def main():
    conn = psycopg2.connect(DSN)
    conn.autocommit = True
    cur = conn.cursor()
    while True:
        try:
            poll_once(cur)
        except Exception as exc:  # 采集失败不退出，等下一轮
            print("poll failed:", exc)
        time.sleep(30)


if __name__ == "__main__":
    main()
