# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
"""传统寿险净保费准备金试算：按换算函数计算终身寿险与定期寿险的期末净保费准备金。

精算部冷雪 2026-04 用于与精算平台结果比对；正式口径以精算平台为准。
"""
import csv
import sys

import psycopg2

ACTDB_DSN = "host=10.41.40.21 port=5432 dbname=actdb user=act_admin password=Act#Hy2022"
INTEREST = 0.025          # 评估利率
MAX_AGE = 105


def load_qx(conn, table="CL2013_M"):
    """从精算平台读取生命表 qx。"""
    cur = conn.cursor()
    cur.execute("SELECT age, qx FROM mortality_table WHERE table_code = %s ORDER BY age", (table,))
    qx = {age: float(q) for age, q in cur.fetchall()}
    cur.close()
    return qx


def commutation(qx, i=INTEREST):
    """返回 Dx, Nx, Cx, Mx 四个换算函数表。"""
    v = 1.0 / (1.0 + i)
    lx = {0: 1_000_000.0}
    for x in range(0, MAX_AGE):
        lx[x + 1] = lx[x] * (1.0 - qx.get(x, 1.0))
    dx = {x: lx[x] * qx.get(x, 1.0) for x in range(MAX_AGE + 1)}
    Dx = {x: lx[x] * v ** x for x in range(MAX_AGE + 1)}
    Cx = {x: dx[x] * v ** (x + 1) for x in range(MAX_AGE + 1)}
    Nx, Mx = {}, {}
    n_acc, m_acc = 0.0, 0.0
    for x in range(MAX_AGE, -1, -1):
        n_acc += Dx[x]
        m_acc += Cx[x]
        Nx[x] = n_acc
        Mx[x] = m_acc
    return Dx, Nx, Cx, Mx


def annuity_due(Nx, Dx, x, n):
    """n 年期期初生存年金现值。"""
    end = min(x + n, MAX_AGE + 1)
    return (Nx[x] - Nx.get(end, 0.0)) / Dx[x]


def term_insurance(Mx, Dx, x, n):
    end = min(x + n, MAX_AGE + 1)
    return (Mx[x] - Mx.get(end, 0.0)) / Dx[x]


def net_premium(tables, x, n_cover, n_pay):
    Dx, Nx, Cx, Mx = tables
    return term_insurance(Mx, Dx, x, n_cover) / annuity_due(Nx, Dx, x, n_pay)


def reserve(tables, x, t, n_cover, n_pay, sum_assured):
    """第 t 年末每份保额的前瞻法净保费准备金。"""
    Dx, Nx, Cx, Mx = tables
    p = net_premium(tables, x, n_cover, n_pay)
    a = x + t
    ins = term_insurance(Mx, Dx, a, n_cover - t)
    ann = annuity_due(Nx, Dx, a, max(n_pay - t, 0)) if t < n_pay else 0.0
    return sum_assured * (ins - p * ann)


def run(policy_csv, out_csv):
    conn = psycopg2.connect(ACTDB_DSN)
    tables = commutation(load_qx(conn))
    conn.close()
    with open(policy_csv, newline="", encoding="utf-8") as fin, open(out_csv, "w", newline="", encoding="utf-8") as fout:
        r = csv.DictReader(fin)
        w = csv.writer(fout)
        w.writerow(["policy_no", "product", "issue_age", "duration", "reserve"])
        for row in r:
            x = int(row["issue_age"])
            t = int(row["duration"])
            n_cover = MAX_AGE - x if row["product"] == "HY-WL01" else int(row["cover_years"])
            n_pay = int(row["pay_years"])
            sa = float(row["sum_assured"])
            v = reserve(tables, x, t, n_cover, n_pay, sa)
            w.writerow([row["policy_no"], row["product"], x, t, "%.2f" % max(v, 0.0)])


def summarize(out_csv):
    """按险种汇总准备金，便于与精算平台的险种级结果核对。"""
    totals = {}
    counts = {}
    with open(out_csv, newline="", encoding="utf-8") as f:
        for row in csv.DictReader(f):
            p = row["product"]
            totals[p] = totals.get(p, 0.0) + float(row["reserve"])
            counts[p] = counts.get(p, 0) + 1
    for p in sorted(totals):
        print("%-8s 件数 %6d  准备金合计 %16.2f" % (p, counts[p], totals[p]))
    return totals


def main(argv):
    if len(argv) != 3:
        print("用法: python reserve_check.py 保单样本.csv 输出.csv")
        return 2
    run(argv[1], argv[2])
    summarize(argv[2])
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
