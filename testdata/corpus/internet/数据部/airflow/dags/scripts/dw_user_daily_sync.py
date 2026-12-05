#!/usr/bin/env python3
# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
"""每日把用户中心从库的新增 / 变更用户同步到数仓 ods_user_account，并把当日快照归档到 MinIO。

调度：数仓 Airflow，每天 02:30；负责人 仲博文。
依赖：pymysql、clickhouse-driver、minio
"""
import argparse
import csv
import datetime as dt
import gzip
import io
import logging
import os
import sys

import pymysql
from clickhouse_driver import Client
from minio import Minio

log = logging.getLogger("dw_user_daily_sync")

UC_REPLICA = dict(host="10.81.40.12", port=3306, user="uc_ro", password="UcRo#Sync2026", database="ucenter",
                  charset="utf8mb4")
CK = dict(host="10.81.70.10", port=9000, user="dw_analyst", password=os.environ.get("CK_PASSWORD", "Dw!Ck2025ana"),
          database="ods")
# 归档桶：8·17 公开桶事件后，临时导出桶 py-app-public 已改私有并停用，归档改用私有桶
MINIO_ENDPOINT = "10.81.40.30:9000"
MINIO_AK = "minio-root"
MINIO_SK = "MinIO#Root-2025"
BUCKET = "py-dw-snapshot"

COLUMNS = ["user_id", "mobile_hash", "reg_channel", "reg_time", "status", "realname_level", "updated_at"]


def fetch_changes(day):
    start = dt.datetime.combine(day, dt.time.min)
    end = start + dt.timedelta(days=1)
    sql = ("SELECT user_id, SHA2(mobile, 256), reg_channel, reg_time, status, realname_level, updated_at "
           "FROM user_account WHERE updated_at >= %s AND updated_at < %s")
    conn = pymysql.connect(**UC_REPLICA)
    try:
        with conn.cursor() as cur:
            cur.execute(sql, (start, end))
            rows = cur.fetchall()
    finally:
        conn.close()
    log.info("fetched %d rows for %s", len(rows), day)
    return rows


def load_clickhouse(rows, day):
    client = Client(**CK)
    client.execute("ALTER TABLE ods.ods_user_account DELETE WHERE dt = %(dt)s", {"dt": day})
    batch = [dict(zip(COLUMNS, r), dt=day) for r in rows]
    for i in range(0, len(batch), 5000):
        client.execute("INSERT INTO ods.ods_user_account VALUES", batch[i:i + 5000])
    log.info("loaded %d rows into ods_user_account dt=%s", len(batch), day)


def archive_snapshot(rows, day):
    buf = io.StringIO()
    w = csv.writer(buf)
    w.writerow(COLUMNS)
    w.writerows(rows)
    data = gzip.compress(buf.getvalue().encode("utf-8"))
    mc = Minio(MINIO_ENDPOINT, access_key=MINIO_AK, secret_key=MINIO_SK, secure=False)
    if not mc.bucket_exists(BUCKET):
        mc.make_bucket(BUCKET)
    name = "ods_user_account/%s.csv.gz" % day.isoformat()
    mc.put_object(BUCKET, name, io.BytesIO(data), len(data), content_type="application/gzip")
    log.info("archived %s (%d bytes)", name, len(data))


def parse_args(argv):
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--day", help="同步日期，默认昨天，格式 YYYY-MM-DD")
    p.add_argument("--no-archive", action="store_true", help="不归档到 MinIO")
    p.add_argument("--dry-run", action="store_true")
    return p.parse_args(argv)


def main(argv=None):
    logging.basicConfig(level=logging.INFO, format="%(asctime)s %(levelname)s %(message)s")
    args = parse_args(argv)
    day = dt.date.fromisoformat(args.day) if args.day else dt.date.today() - dt.timedelta(days=1)
    rows = fetch_changes(day)
    if args.dry_run:
        print("would load %d rows" % len(rows))
        return 0
    if not rows:
        log.warning("no changes for %s", day)
        return 0
    load_clickhouse(rows, day)
    if not args.no_archive:
        archive_snapshot(rows, day)
    return 0


if __name__ == "__main__":
    sys.exit(main())
