"""各生成模块共用的小工具：画像取值、时间、测试标记、日志时间线。只做取值与拼装，不含任何文件正文。"""
from __future__ import annotations

import datetime as dt

from fmtkit.conventions import TEST_MARKER, TEST_MARKER_LINE

import lcb_profile as PF

TM = TEST_MARKER_LINE
TM_EN = TEST_MARKER
DOM = PF.DOM


def who(name: str) -> dict:
    return PF.P[name]


def mob(name: str) -> str:
    return PF.P[name]["mobile"]


def mail_of(name: str) -> str:
    return PF.P[name]["email"]


def emp(name: str) -> str:
    return PF.P[name]["emp"]


def sysd(code: str) -> dict:
    return PF.SYSTEMS[code]


def partner(code: str) -> dict:
    return PF.PARTNERS[code]


def contact(code: str, i: int = 0) -> dict:
    return PF.PARTNERS[code]["contacts"][i]


def D(y, m, d, hh=9, mi=0, ss=0) -> dt.datetime:
    return dt.datetime(y, m, d, hh, mi, ss)


def fmt_dt(t: dt.datetime, f: str = "%Y-%m-%d %H:%M:%S") -> str:
    return t.strftime(f)


def host_of(code: str, i: int = 0) -> str:
    return PF.SYSTEMS[code]["app"][i]


def cn_date(t: dt.datetime) -> str:
    return "%d 年 %d 月 %d 日" % (t.year, t.month, t.day)


def pad(s, n: int) -> str:
    """按显示宽度（中文占 2）右补空格，用于对齐文本表格。"""
    w = sum(2 if ord(c) > 0x2E7F else 1 for c in str(s))
    return str(s) + " " * max(0, n - w)


def timeline(rng, start: dt.datetime, n: int, lo: int = 1, hi: int = 40):
    """从 start 起生成 n 个递增时间点（间隔 lo..hi 秒），确定性。"""
    t, out = start, []
    for _ in range(n):
        t = t + dt.timedelta(seconds=rng.randrange(lo, hi + 1), milliseconds=rng.randrange(0, 1000))
        out.append(t)
    return out


def dr_session_cmds():
    """堡垒机会话 BR-20261017-0033（何文斌 @ coredb01，10-17 演练）的命令清单：(h, m, s, 命令文本)。
    堡垒机审计日志与会话回放导出（bastion_session_hewenbin_20261017.log.bz2）共用这一份，保证两边一致。"""
    cred = PF.CRED
    scan = PF.SYSTEMS["CORE"]["db_scan"]
    return [
        (21, 41, 44, "id"),
        (21, 43, 10, "sqlplus sys/%s@//%s:1521/COREDB as sysdba" % (cred["core_sys"], scan)),
        (21, 43, 58, "select name, open_mode, database_role from v$database;"),
        (21, 44, 31, "alter system archive log current;"),
        (21, 45, 12, "dgmgrl sys/%s@COREDB 'show configuration'" % cred["core_sys"]),
        (21, 47, 5, "dgmgrl sys/%s@COREDB 'validate database COREDR'" % cred["core_sys"]),
        (21, 58, 20, "tail -n 40 /u01/app/oracle/diag/rdbms/coredb/COREDB/trace/alert_COREDB.log"),
        (22, 5, 0, "dgmgrl sys/%s@COREDB 'switchover to COREDR'" % cred["core_sys"]),
        (22, 11, 30, "dgmgrl sys/%s@COREDR 'show configuration'" % cred["core_sys"]),
        (22, 12, 48, "sqlplus -s core_app/%s@//%s:1521/COREDB <<< 'select count(*) from core.acct_master;'" % (cred["core_app"], scan)),
    ]


def reset_tellers():
    """10 月柜员口令重置涉及的 34 名柜员（画像 TELLERS 的子集）：清河、临江两家支行 10 月未开展重置，
    其余六家网点人数 6/7/6/6/5/5，分布不均匀。重置记录 xlsx、表格截图、重置通知 msg、用户表导出共用这份名单。"""
    return [t for t in PF.TELLERS if t["branch_no"] not in ("0107", "0108")][:-1]


def reset_reason(i: int) -> str:
    """按行号给不重复感明显的重置原因（确定性，供表格与截图保持一致）。"""
    return ["口令遗忘", "连续输错锁定", "岗位调整", "新员工开通", "系统升级后重置"][(i * 3 + i // 4) % 5]


def reset_date(i: int):
    """按行号确定 10 月重置日期（确定性，供表格与截图保持一致）。"""
    import datetime as _dt
    return _dt.date(2026, 10, 3 + (i * 7 + i // 5) % 25)
