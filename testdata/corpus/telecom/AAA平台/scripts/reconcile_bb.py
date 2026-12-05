# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
"""宽带话单核对：比较 AAA radacct 会话与 BOSS 宽带计费话单，输出差异清单。

每周一由 AAA 平台管理员运行，差异超过 0.1% 时把清单发给计费组。
用法：python3 reconcile_bb.py 2026-09-01 2026-09-30
"""
import csv
import datetime as dt
import sys
from collections import defaultdict

import pymysql
import oracledb

RADIUS_DB = {
    "host": "10.131.30.15",
    "user": "radius",
    "password": "RadDb#Jy88",
    "database": "radius",
    "charset": "utf8mb4",
}
BOSS_DSN = "10.131.20.11:1521/BILLDB"
BOSS_USER = "bill_app"
BOSS_PASS = "Jy#Boss2023"
THRESHOLD = 0.001


def day_range(a, b):
    d = a
    while d <= b:
        yield d
        d += dt.timedelta(days=1)


def radacct_sessions(day):
    sql = ("SELECT nasipaddress, COUNT(*), SUM(acctsessiontime) FROM radacct "
           "WHERE acctstarttime >= %s AND acctstarttime < %s GROUP BY nasipaddress")
    out = {}
    conn = pymysql.connect(**RADIUS_DB)
    try:
        with conn.cursor() as cur:
            cur.execute(sql, (day, day + dt.timedelta(days=1)))
            for nas, cnt, secs in cur.fetchall():
                out[nas] = (int(cnt), int(secs or 0))
    finally:
        conn.close()
    return out


def boss_sessions(day):
    sql = ("SELECT NAS_IP, COUNT(*), SUM(DURATION) FROM CDR_BB_%s "
           "WHERE START_DATE = :d GROUP BY NAS_IP" % day.strftime("%Y%m"))
    out = {}
    with oracledb.connect(user=BOSS_USER, password=BOSS_PASS, dsn=BOSS_DSN) as conn:
        cur = conn.cursor()
        cur.execute(sql, d=day)
        for nas, cnt, secs in cur:
            out[nas] = (int(cnt), int(secs or 0))
    return out


def compare(day):
    a = radacct_sessions(day)
    b = boss_sessions(day)
    rows = []
    for nas in sorted(set(a) | set(b)):
        ca, sa = a.get(nas, (0, 0))
        cb, sb = b.get(nas, (0, 0))
        if ca == 0 and cb == 0:
            continue
        ratio = abs(ca - cb) / max(ca, cb)
        rows.append([day.isoformat(), nas, ca, cb, sa, sb, "%.4f" % ratio, "差异" if ratio > THRESHOLD else ""])
    return rows


def main(argv):
    start = dt.date.fromisoformat(argv[1])
    end = dt.date.fromisoformat(argv[2])
    total = defaultdict(int)
    out_rows = []
    for d in day_range(start, end):
        rows = compare(d)
        out_rows.extend(rows)
        for r in rows:
            total["radacct"] += r[2]
            total["boss"] += r[3]
    name = "reconcile_%s_%s.csv" % (start.strftime("%Y%m%d"), end.strftime("%Y%m%d"))
    with open(name, "w", newline="", encoding="utf-8-sig") as f:
        w = csv.writer(f)
        w.writerow(["日期", "NAS", "radacct 会话", "BOSS 话单", "radacct 时长", "BOSS 时长", "差异率", "标记"])
        w.writerows(out_rows)
    diff = abs(total["radacct"] - total["boss"]) / max(1, total["radacct"])
    print("radacct=%d boss=%d diff=%.4f%%" % (total["radacct"], total["boss"], diff * 100))
    return 1 if diff > THRESHOLD else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
