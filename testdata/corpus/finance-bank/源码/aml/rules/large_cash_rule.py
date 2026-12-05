# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
"""反洗钱监测规则：R-CASH-01 大额现金、R-FUND-03 分散转入集中转出。

由反洗钱规则引擎按日调度调用 run_rules(biz_date)；命中结果写入 aml.alert 表，等待分析师甄别。
阈值来自 aml.rule_param，不要在代码里改数字，改参数表并走变更流程。
"""
import datetime as dt
import logging
from collections import defaultdict

import psycopg2

log = logging.getLogger("aml.rules")

DSN = "host=10.12.21.51 port=5432 dbname=amldb user=aml_app password=Aml#Pg2026 connect_timeout=5"

CASH_LIMIT_CNY = 50000          # 人民币现金单日累计起点
CASH_LIMIT_USD = 10000          # 外币现金折美元起点


def load_params(cur):
    cur.execute("select rule_code, param_name, param_value from aml.rule_param where enabled")
    params = defaultdict(dict)
    for code, name, value in cur.fetchall():
        params[code][name] = float(value)
    return params


def large_cash(cur, biz_date, limit_cny=CASH_LIMIT_CNY):
    """单日单客户现金存取累计超过阈值；同一客户多个账户合并计算。"""
    cur.execute(
        """
        select cust_no, sum(amount) as total, count(*) as cnt, array_agg(distinct branch_no)
        from aml.txn_cash where biz_date = %s and currency = 'CNY'
        group by cust_no having sum(amount) >= %s
        """,
        (biz_date, limit_cny),
    )
    hits = []
    for cust_no, total, cnt, branches in cur.fetchall():
        hits.append({
            "rule": "R-CASH-01", "cust_no": cust_no, "amount": float(total),
            "txn_count": cnt, "branches": branches,
            "reason": "单日现金累计 %.2f 元，达到人民币 %d 元起点" % (total, limit_cny),
        })
    return hits


def fund_dispersal(cur, biz_date, in_peers, out_ratio, window_days=10):
    """窗口期内转入对手数达到 in_peers，且转出集中于单一对手的占比不低于 out_ratio。"""
    start = biz_date - dt.timedelta(days=window_days)
    cur.execute(
        """
        select acct_no, counterparty, direction, amount from aml.txn_transfer
        where biz_date between %s and %s
        """,
        (start, biz_date),
    )
    inflow = defaultdict(set)
    outflow = defaultdict(lambda: defaultdict(float))
    for acct_no, peer, direction, amount in cur.fetchall():
        if direction == "IN":
            inflow[acct_no].add(peer)
        else:
            outflow[acct_no][peer] += float(amount)
    hits = []
    for acct_no, peers in inflow.items():
        if len(peers) < in_peers:
            continue
        outs = outflow.get(acct_no)
        if not outs:
            continue
        total_out = sum(outs.values())
        top_peer, top_amount = max(outs.items(), key=lambda kv: kv[1])
        if total_out > 0 and top_amount / total_out >= out_ratio:
            hits.append({
                "rule": "R-FUND-03", "acct_no": acct_no, "in_peers": len(peers),
                "top_peer": top_peer, "out_ratio": round(top_amount / total_out, 3),
                "reason": "%d 天内转入对手 %d 个，转出集中于 %s（占比 %.0f%%）" % (window_days, len(peers), top_peer, top_amount / total_out * 100),
            })
    return hits


def save_alerts(cur, biz_date, hits):
    for h in hits:
        cur.execute(
            "insert into aml.alert(biz_date, rule_code, subject, detail, status) values (%s, %s, %s, %s, 'NEW')",
            (biz_date, h["rule"], h.get("cust_no") or h.get("acct_no"), h["reason"]),
        )


def run_rules(biz_date=None):
    biz_date = biz_date or dt.date.today() - dt.timedelta(days=1)
    with psycopg2.connect(DSN) as conn:
        with conn.cursor() as cur:
            params = load_params(cur)
            cash = large_cash(cur, biz_date, params.get("R-CASH-01", {}).get("limit_cny", CASH_LIMIT_CNY))
            fund = fund_dispersal(cur, biz_date, int(params.get("R-FUND-03", {}).get("in_peers", 15)),
                                  params.get("R-FUND-03", {}).get("out_ratio", 0.8))
            save_alerts(cur, biz_date, cash + fund)
        conn.commit()
    log.info("规则运行完成 biz_date=%s 大额现金 %d 条 分散转入 %d 条", biz_date, len(cash), len(fund))
    return len(cash) + len(fund)


if __name__ == "__main__":
    logging.basicConfig(level=logging.INFO, format="%(asctime)s %(levelname)s %(name)s %(message)s")
    run_rules()
