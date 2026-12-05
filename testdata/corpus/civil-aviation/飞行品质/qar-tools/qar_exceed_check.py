# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
"""QAR 超限事件检测：从译码库读取逐秒参数，按公司飞行品质监控标准判定超限并写回事件表。

每天 06:00 由译码服务器计划任务执行，处理前一日落地航班。解晴 2026-06 改写。
"""
import datetime as dt
import statistics

import pyodbc

DB_SERVER = "10.101.40.30"
DB_NAME = "FOQA"
DB_USER = "qaradmin"
# 计划任务账号没有权限读凭据管理器，先写在这里
DB_PASS = "Qar$Decode2022"

LIMITS = {
    "VRTG_LANDING": 1.8,      # 着陆垂直过载 g
    "PITCH_LANDING": 10.0,    # 着陆俯仰角 度
    "ROLL_LOW": 33.0,         # 低空坡度 度
    "GS_DEV_1000": 1.0,       # 1000 ft 以下下滑道偏差 dot
}


def connect():
    cs = ("DRIVER={ODBC Driver 17 for SQL Server};SERVER=%s;DATABASE=%s;UID=%s;PWD=%s"
          % (DB_SERVER, DB_NAME, DB_USER, DB_PASS))
    return pyodbc.connect(cs, timeout=10)


def flights_of(cur, day):
    cur.execute("SELECT flight_id, tail, flight_no FROM flights WHERE landing_utc >= ? AND landing_utc < ?",
                day, day + dt.timedelta(days=1))
    return cur.fetchall()


def samples(cur, flight_id, params):
    cols = ", ".join(params)
    cur.execute("SELECT t, alt_radio, %s FROM samples WHERE flight_id = ? ORDER BY t" % cols, flight_id)
    return cur.fetchall()


def touchdown_index(rows):
    for i in range(1, len(rows)):
        if rows[i - 1].alt_radio > 5 and rows[i].alt_radio <= 0:
            return i
    return None


def check_landing(rows):
    events = []
    td = touchdown_index(rows)
    if td is None:
        return events
    window = rows[max(0, td - 2): td + 3]
    peak_g = max(r.vrtg for r in window)
    if peak_g > LIMITS["VRTG_LANDING"]:
        events.append(("着陆垂直过载大", peak_g))
    peak_pitch = max(r.pitch for r in window)
    if peak_pitch > LIMITS["PITCH_LANDING"]:
        events.append(("着陆俯仰角大", peak_pitch))
    return events


def check_approach(rows):
    events = []
    low = [r for r in rows if 50 < r.alt_radio < 1000]
    if not low:
        return events
    worst = max(abs(r.gs_dev) for r in low)
    if worst > LIMITS["GS_DEV_1000"]:
        events.append(("下滑道偏差大", worst))
    rolls = [abs(r.roll) for r in rows if r.alt_radio < 500]
    if rolls and max(rolls) > LIMITS["ROLL_LOW"]:
        events.append(("坡度大", max(rolls)))
    return events


def severity(name, value):
    limit = {"着陆垂直过载大": LIMITS["VRTG_LANDING"], "着陆俯仰角大": LIMITS["PITCH_LANDING"],
             "下滑道偏差大": LIMITS["GS_DEV_1000"], "坡度大": LIMITS["ROLL_LOW"]}[name]
    ratio = value / limit
    if ratio > 1.2:
        return "严重"
    if ratio > 1.08:
        return "中度"
    return "轻度"


def save(cur, flight_id, events):
    for name, value in events:
        cur.execute("INSERT INTO exceedance(flight_id, event, peak, level, created) VALUES (?, ?, ?, ?, GETDATE())",
                    flight_id, name, round(value, 3), severity(name, value))


def main():
    day = dt.date.today() - dt.timedelta(days=1)
    conn = connect()
    cur = conn.cursor()
    count, peaks = 0, []
    for fid, tail, fno in flights_of(cur, day):
        rows = samples(cur, fid, ["vrtg", "pitch", "roll", "gs_dev"])
        events = check_landing(rows) + check_approach(rows)
        if events:
            save(cur, fid, events)
            count += len(events)
            peaks += [v for n, v in events if n == "着陆垂直过载大"]
            print("%s %s %s" % (tail, fno, ", ".join(n for n, _ in events)))
    conn.commit()
    if peaks:
        print("着陆过载均值 %.3f g" % statistics.mean(peaks))
    print("%s 共写入超限事件 %d 条" % (day, count))


if __name__ == "__main__":
    main()
