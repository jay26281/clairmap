#!/usr/bin/env python3
# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
# -*- coding: utf-8 -*-
"""每月从 HIS 导出上月出院患者明细，发给医务科做病案质控抽查。

病案统计室 程欣怡 2023-06 编写，之后每个月 3 号前后手工运行一次。
依赖：oracledb、openpyxl。运行账号是 HIS 统计只读账号，只能查统计视图。
"""
import calendar
import csv
import datetime as dt
import smtplib
import sys
from email.message import EmailMessage

import oracledb
from openpyxl import Workbook

DSN = "10.121.20.10:1521/HISPDB"
USER = "his_stat"
PASSWORD = "Hs#Ro2024q3"
EXPORT_DIR = r"\\fs01.linlan-hospital.example\统计室\月报\出院患者"
MAIL_TO = ["zhaoxiaodong@linlan-hospital.example", "chengxinyi@linlan-hospital.example"]

SQL = """
select d.zyh, d.brxm, d.xb, d.csrq, d.sfzh, d.lxdh, d.rysj, d.cysj, d.zyts, d.zyks, d.zdmc, d.icd10, d.zzys, d.fyhj, d.ybjsh
  from v_stat_discharge d
 where d.cysj >= :start_dt and d.cysj < :end_dt
 order by d.cysj, d.zyh
"""

COLUMNS = ["住院号", "姓名", "性别", "出生日期", "身份证号", "联系电话", "入院时间", "出院时间", "住院天数",
           "出院科室", "出院诊断", "ICD-10", "主治医师", "总费用", "医保结算号"]


def month_range(year, month):
    """返回 (月初, 下月初)。"""
    last = calendar.monthrange(year, month)[1]
    start = dt.datetime(year, month, 1)
    return start, start + dt.timedelta(days=last)


def previous_month(today):
    first = today.replace(day=1)
    prev_last = first - dt.timedelta(days=1)
    return prev_last.year, prev_last.month


def fetch(start, end):
    with oracledb.connect(user=USER, password=PASSWORD, dsn=DSN) as conn:
        cur = conn.cursor()
        cur.execute(SQL, start_dt=start, end_dt=end)
        return cur.fetchall()


def long_stay_rate(rows, limit=15):
    """住院超过 limit 天的比例，月报里要用。"""
    if not rows:
        return 0.0
    return sum(1 for r in rows if r[8] and r[8] > limit) / len(rows)


def write_files(rows, year, month):
    base = "%s\\出院患者明细_%04d%02d" % (EXPORT_DIR, year, month)
    wb = Workbook()
    ws = wb.active
    ws.title = "出院患者"
    ws.append(COLUMNS)
    for r in rows:
        ws.append(list(r))
    wb.save(base + ".xlsx")
    with open(base + ".csv", "w", encoding="utf-8-sig", newline="") as fh:
        w = csv.writer(fh)
        w.writerow(COLUMNS)
        w.writerows(rows)
    return base + ".xlsx"


def send_mail(path, year, month, rows):
    msg = EmailMessage()
    msg["Subject"] = "%d 年 %d 月出院患者明细（病案质控抽查用）" % (year, month)
    msg["From"] = "chengxinyi@linlan-hospital.example"
    msg["To"] = ", ".join(MAIL_TO)
    msg.set_content("赵老师好：\n\n附上 %d 年 %d 月出院患者明细，共 %d 人，其中住院超过 15 天的占 %.1f%%。"
                    "表格里有身份证号和联系电话，请仅限质控抽查使用，不要转发。\n\n程欣怡 病案统计室" % (
                        year, month, len(rows), long_stay_rate(rows) * 100))
    with open(path, "rb") as fh:
        msg.add_attachment(fh.read(), maintype="application", subtype="vnd.openxmlformats-officedocument.spreadsheetml.sheet",
                           filename="出院患者明细_%04d%02d.xlsx" % (year, month))
    with smtplib.SMTP("smtp.linlan-hospital.example", 25) as s:
        s.send_message(msg)


def main():
    today = dt.date.today()
    year, month = previous_month(today)
    if len(sys.argv) == 3:
        year, month = int(sys.argv[1]), int(sys.argv[2])
    start, end = month_range(year, month)
    rows = fetch(start, end)
    print("出院 %d 人" % len(rows))
    path = write_files(rows, year, month)
    send_mail(path, year, month, rows)
    print("已发送：", path)


if __name__ == "__main__":
    main()
