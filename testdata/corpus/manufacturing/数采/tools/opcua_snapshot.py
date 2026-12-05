#!/usr/bin/env python3
# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
"""L1 线 OPC UA 节点快照：读取全部工位节点当前值，写成 CSV，给 MES 信号映射核对用。

柏雨桐 2026-04，L1 线 PLC 程序升级后变量地址有偏移，用这个脚本对比升级前后的值。
"""
import argparse
import csv
import datetime as dt
import sys

from opcua import Client, ua  # 网关厂家提供的 python-opcua 1.x

ENDPOINT = "opc.tcp://10.71.30.10:4840/hengjun/line"
USERNAME = "collector"
PASSWORD = "OpcUa#Line71"
CERT = "/opt/hj-tools/certs/snapshot-client.der"
KEY = "/opt/hj-tools/certs/snapshot-client.pem"

STATIONS = ["ST01", "ST02", "ST03", "ST04", "ST05", "ST06", "ST07", "ST08A"]
SIGNALS = ["CycleTime", "State", "PartCount", "AlarmCode"]


def connect():
    cli = Client(ENDPOINT, timeout=10)
    cli.set_user(USERNAME)
    cli.set_password(PASSWORD)
    cli.set_security_string("Basic256Sha256,SignAndEncrypt,%s,%s" % (CERT, KEY))
    cli.connect()
    return cli


def node_ids(line):
    for st in STATIONS:
        for sig in SIGNALS:
            yield "ns=2;s=%s.%s.PLC.%s" % (line, st, sig)


def read_all(cli, ids_):
    out = []
    for nid in ids_:
        try:
            node = cli.get_node(nid)
            val = node.get_value()
            status = "Good"
        except ua.UaStatusCodeError as e:
            val = ""
            status = str(e)
        out.append((nid, val, status))
    return out


def write_csv(rows, path):
    with open(path, "w", newline="", encoding="utf-8-sig") as f:
        w = csv.writer(f)
        w.writerow(["NodeId", "Value", "Status", "ReadAt"])
        now = dt.datetime.now().strftime("%Y-%m-%d %H:%M:%S")
        for nid, val, status in rows:
            w.writerow([nid, val, status, now])


def compare(old_path, rows):
    old = {}
    with open(old_path, encoding="utf-8-sig") as f:
        for r in csv.DictReader(f):
            old[r["NodeId"]] = r["Value"]
    diff = 0
    for nid, val, _ in rows:
        if nid in old and str(val) != old[nid]:
            print("变化 %-40s %s -> %s" % (nid, old[nid], val))
            diff += 1
    return diff


def summary(rows):
    by_station = {}
    for nid, _val, status in rows:
        st = nid.split(".")[1]
        ok, total = by_station.get(st, (0, 0))
        by_station[st] = (ok + (1 if status == "Good" else 0), total + 1)
    for st in sorted(by_station):
        ok, total = by_station[st]
        print("%-6s %2d/%2d" % (st, ok, total))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--line", default="L1")
    ap.add_argument("--out", default="snapshot.csv")
    ap.add_argument("--compare")
    args = ap.parse_args()
    cli = connect()
    try:
        rows = read_all(cli, list(node_ids(args.line)))
    finally:
        cli.disconnect()
    write_csv(rows, args.out)
    bad = [r for r in rows if r[2] != "Good"]
    print("共 %d 个节点，读取失败 %d 个" % (len(rows), len(bad)))
    summary(rows)
    if args.compare:
        n = compare(args.compare, rows)
        print("与 %s 相比有 %d 个节点变化" % (args.compare, n))
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
