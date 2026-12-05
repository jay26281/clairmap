# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
"""电子证照增量同步脚本：把电子证照库里当天新增、变更的证照摘要推送到政务数据共享交换平台。

用法：python sync_license_to_share.py [--since 2026-10-01T00:00:00] [--dry-run]
由 crontab 每天 02:20 调用；失败后重试三次，仍失败就写 /data/dzzz/sync/failed/ 等人工处理。
作者：秦海波（电子证照库管理员）  2026-07
"""
import argparse
import base64
import hashlib
import hmac
import json
import os
import time
import uuid

import psycopg2
import requests

DB_DSN = "postgresql://dzzz_app@10.61.30.41:5432/license_db"
DB_PASSWORD = "Dzzz@Pg2026"
GATEWAY = "https://api.linlan-data.example/gateway/v2"
APP_KEY = "LLGXZZK31DAF6D76D5A"
APP_SECRET = "wZv2KFpEaziuwbyqEshscJS3YbAEXpyS"
CHECKPOINT = "/data/dzzz/sync/checkpoint.json"
BATCH = 200
FIELDS = ("license_no", "type_code", "holder_hash", "issue_org", "status", "valid_to", "updated_at")


def load_checkpoint(cli_since):
    if cli_since:
        return cli_since
    if os.path.exists(CHECKPOINT):
        with open(CHECKPOINT, encoding="utf-8") as f:
            return json.load(f)["last_updated_at"]
    return "1970-01-01T00:00:00"


def save_checkpoint(ts):
    os.makedirs(os.path.dirname(CHECKPOINT), exist_ok=True)
    with open(CHECKPOINT, "w", encoding="utf-8") as f:
        json.dump({"last_updated_at": ts, "saved_at": time.strftime("%Y-%m-%dT%H:%M:%S")}, f)


def fetch_changes(conn, since):
    sql = """
        SELECT license_no, type_code, encode(sha256(holder_id_no::bytea), 'hex') AS holder_hash,
               issue_org, status, to_char(valid_to, 'YYYY-MM-DD'), to_char(updated_at, 'YYYY-MM-DD"T"HH24:MI:SS')
          FROM license_main
         WHERE updated_at > %s AND status IN ('VALID', 'REVOKED', 'EXPIRED')
         ORDER BY updated_at
    """
    with conn.cursor(name="license_cursor") as cur:
        cur.itersize = BATCH
        cur.execute(sql, (since,))
        for row in cur:
            yield dict(zip(FIELDS, row))


def sign(path, body, timestamp, nonce):
    digest = hashlib.sha256(body).hexdigest()
    to_sign = "\n".join([str(timestamp), nonce, path, digest])
    mac = hmac.new(APP_SECRET.encode("utf-8"), to_sign.encode("utf-8"), hashlib.sha256).digest()
    return base64.b64encode(mac).decode("ascii")


def push(batch):
    path = "/gateway/v2/data/fetch"
    body = json.dumps({"catalogCode": "ZZK-LICENSE-SUMMARY", "mode": "upsert", "records": batch}, ensure_ascii=False).encode("utf-8")
    ts = int(time.time() * 1000)
    nonce = uuid.uuid4().hex[:16]
    headers = {"Content-Type": "application/json", "X-App-Key": APP_KEY, "X-Timestamp": str(ts),
               "X-Nonce": nonce, "X-Signature": sign(path, body, ts, nonce)}
    for attempt in range(1, 4):
        resp = requests.post(GATEWAY + "/data/fetch", data=body, headers=headers, timeout=20)
        if resp.status_code == 200 and resp.json().get("code") == "0000":
            return True
        time.sleep(attempt * 3)
    return False


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--since")
    ap.add_argument("--dry-run", action="store_true")
    args = ap.parse_args()

    since = load_checkpoint(args.since)
    conn = psycopg2.connect(DB_DSN, password=DB_PASSWORD)
    batch, total, last = [], 0, since
    for rec in fetch_changes(conn, since):
        batch.append(rec)
        last = rec["updated_at"]
        if len(batch) >= BATCH:
            if not args.dry_run and not push(batch):
                raise SystemExit("推送失败，停在 %s" % last)
            total += len(batch)
            batch = []
    if batch:
        if not args.dry_run and not push(batch):
            raise SystemExit("推送失败，停在 %s" % last)
        total += len(batch)
    if not args.dry_run:
        save_checkpoint(last)
    print("同步完成：%d 条，截止 %s" % (total, last))


if __name__ == "__main__":
    main()
