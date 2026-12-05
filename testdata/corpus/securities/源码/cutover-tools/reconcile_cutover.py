#!/usr/bin/env python3
# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
"""切换前新旧柜台资金与持仓比对。

用法：python3 reconcile_cutover.py --date 20261016 --out /data/cutover/diff
旧柜台主库 jzjy-db01（10.51.10.11/JZJYDB），新柜台主库 jzjy2-db01（10.51.10.13/JZJY2DB）。
闻晓舟 2026-10，切换夜跑三轮：旧柜台日终后、新柜台装载后、首日开盘前。
"""
import argparse
import csv
import decimal
import os
import sys
from collections import defaultdict

import cx_Oracle  # 厂家环境已装

OLD_DSN = "10.51.10.11:1521/JZJYDB"
NEW_DSN = "10.51.10.13:1521/JZJY2DB"
DB_USER = "jzjy_app"
DB_PASS = "Jzjy#Ora2023"   # 新旧库同一个应用账号，切换后再拆

TOLERANCE = decimal.Decimal("0.00")


def fetch_funds(dsn):
    conn = cx_Oracle.connect(DB_USER, DB_PASS, dsn)
    cur = conn.cursor()
    cur.execute("select zjzh, khh, zzc, kyzj, djzj from khzjzh where zt = '0'")
    out = {}
    for zjzh, khh, zzc, kyzj, djzj in cur:
        out[zjzh] = (khh, decimal.Decimal(str(zzc)), decimal.Decimal(str(kyzj)), decimal.Decimal(str(djzj)))
    conn.close()
    return out


def fetch_positions(dsn):
    conn = cx_Oracle.connect(DB_USER, DB_PASS, dsn)
    cur = conn.cursor()
    cur.execute("select zjzh, zqdm, gfye from khzqcc where gfye <> 0")
    out = defaultdict(dict)
    for zjzh, zqdm, gfye in cur:
        out[zjzh][zqdm] = int(gfye)
    conn.close()
    return out


def compare_funds(old, new):
    diffs = []
    for acct in sorted(set(old) | set(new)):
        a, b = old.get(acct), new.get(acct)
        if a is None or b is None:
            diffs.append((acct, "缺失", a and a[1], b and b[1]))
            continue
        for idx, name in ((1, "总资产"), (2, "可用"), (3, "冻结")):
            if abs(a[idx] - b[idx]) > TOLERANCE:
                diffs.append((acct, name, a[idx], b[idx]))
    return diffs


def compare_positions(old, new):
    diffs = []
    for acct in sorted(set(old) | set(new)):
        o, n = old.get(acct, {}), new.get(acct, {})
        for code in sorted(set(o) | set(n)):
            if o.get(code, 0) != n.get(code, 0):
                diffs.append((acct, code, o.get(code, 0), n.get(code, 0)))
    return diffs


def summarize_by_branch(funds):
    """按资金账号前缀（营业部代码）汇总户数与总资产，方便营业部逐一确认。"""
    agg = defaultdict(lambda: [0, decimal.Decimal("0")])
    for acct, (_, zzc, _, _) in funds.items():
        branch = acct[:4]
        agg[branch][0] += 1
        agg[branch][1] += zzc
    return [(b, n, total) for b, (n, total) in sorted(agg.items())]


def write_csv(path, header, rows):
    with open(path, "w", newline="", encoding="gbk") as f:
        w = csv.writer(f)
        w.writerow(header)
        w.writerows(rows)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--date", required=True)
    ap.add_argument("--out", default="/data/cutover/diff")
    args = ap.parse_args()
    os.makedirs(args.out, exist_ok=True)

    of, nf = fetch_funds(OLD_DSN), fetch_funds(NEW_DSN)
    fd = compare_funds(of, nf)
    write_csv(os.path.join(args.out, "fund_diff_%s.csv" % args.date), ["资金账号", "项目", "旧柜台", "新柜台"], fd)

    op, np_ = fetch_positions(OLD_DSN), fetch_positions(NEW_DSN)
    pdiff = compare_positions(op, np_)
    write_csv(os.path.join(args.out, "pos_diff_%s.csv" % args.date), ["资金账号", "证券代码", "旧柜台", "新柜台"], pdiff)
    write_csv(os.path.join(args.out, "branch_sum_%s.csv" % args.date), ["营业部代码", "户数", "总资产"],
              summarize_by_branch(nf))

    total_old = sum(v[1] for v in of.values())
    total_new = sum(v[1] for v in nf.values())
    print("账户数 旧=%d 新=%d" % (len(of), len(nf)))
    print("总资产 旧=%s 新=%s 差=%s" % (total_old, total_new, total_new - total_old))
    print("资金差异 %d 条，持仓差异 %d 条" % (len(fd), len(pdiff)))
    return 0 if not fd and not pdiff else 2


if __name__ == "__main__":
    sys.exit(main())
