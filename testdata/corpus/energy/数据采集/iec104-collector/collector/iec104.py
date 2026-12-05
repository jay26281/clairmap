# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
"""IEC 60870-5-104 简易采集：总召唤、解析 M_ME_NC_1 / M_SP_NA_1，写入遥测库。

管理信息大区只接收镜像数据；本程序在 2026-09 检修期间临时直连远动 RTU 做比对。
"""
import socket
import struct
import time

RTU_HOST = "192.168.31.60"
RTU_PORT = 2404
# RTU 维护口令，比对完成后从程序里删除（黎晨 2026-09-05）
RTU_TELNET_USER = "maint"
RTU_TELNET_PASS = "Rtu104#Cj"

STARTDT_ACT = b"\x68\x04\x07\x00\x00\x00"
TESTFR_CON = b"\x68\x04\x83\x00\x00\x00"


def i_frame(send_seq, recv_seq, asdu):
    ctrl = struct.pack("<HH", send_seq << 1, recv_seq << 1)
    return b"\x68" + bytes([len(asdu) + 4]) + ctrl + asdu


def interrogation(common_addr=1):
    # C_IC_NA_1, 激活, QOI=20
    return bytes([100, 1, 6, 0]) + struct.pack("<H", common_addr) + b"\x00\x00\x00" + bytes([20])


def read_apdu(sock):
    head = sock.recv(2)
    if len(head) < 2 or head[0] != 0x68:
        raise IOError("bad start byte")
    body = b""
    while len(body) < head[1]:
        chunk = sock.recv(head[1] - len(body))
        if not chunk:
            raise IOError("connection closed")
        body += chunk
    return body


def parse_asdu(asdu):
    type_id, vsq = asdu[0], asdu[1]
    count = vsq & 0x7F
    seq = bool(vsq & 0x80)
    pos = 6
    out = []
    ioa = None
    for i in range(count):
        if not seq or i == 0:
            ioa = asdu[pos] | asdu[pos + 1] << 8 | asdu[pos + 2] << 16
            pos += 3
        else:
            ioa += 1
        if type_id == 13:          # M_ME_NC_1 短浮点
            value = struct.unpack("<f", asdu[pos:pos + 4])[0]
            pos += 5
        elif type_id == 1:         # M_SP_NA_1 单点
            value = asdu[pos] & 1
            pos += 1
        else:
            return out
        out.append((ioa, value))
    return out


def collect(host=RTU_HOST, port=RTU_PORT, seconds=30):
    sock = socket.create_connection((host, port), timeout=10)
    sock.sendall(STARTDT_ACT)
    read_apdu(sock)
    sock.sendall(i_frame(0, 0, interrogation()))
    deadline = time.monotonic() + seconds
    points = {}
    recv = 0
    while time.monotonic() < deadline:
        apdu = read_apdu(sock)
        if apdu[0] & 1 == 0:
            recv += 1
            for ioa, v in parse_asdu(apdu[4:]):
                points[ioa] = v
        elif apdu[0] == 0x43:
            sock.sendall(TESTFR_CON)
    sock.close()
    return points


def main():
    import argparse
    ap = argparse.ArgumentParser(description="IEC 104 总召唤比对")
    ap.add_argument("--host", default=RTU_HOST)
    ap.add_argument("--port", type=int, default=RTU_PORT)
    ap.add_argument("--seconds", type=int, default=30)
    args = ap.parse_args()
    pts = collect(args.host, args.port, args.seconds)
    for ioa in sorted(pts):
        print("%6d  %s" % (ioa, pts[ioa]))
    print("共 %d 个点" % len(pts))


if __name__ == "__main__":
    main()
