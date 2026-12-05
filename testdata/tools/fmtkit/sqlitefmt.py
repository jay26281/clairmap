"""SQLite 3 数据库文件写入器（只用标准库 sqlite3）。

生成方式：在临时文件里按固定顺序建表、插入，提交后 VACUUM，关闭连接再把文件读回 bytes，
最后删除临时文件。同一台机器（同一 SQLite 库版本）上相同输入两次生成的字节完全一致。

跨 SQLite 版本的字节差异（见 docs/other.md）：
- 文件头偏移 96 的 SQLITE_VERSION_NUMBER（写入该文件的库版本，例如 3045001）随版本变化；
- 偏移 24 的 file change counter 与偏移 92 的 version-valid-for 取决于该版本 VACUUM 时的写事务次数；
- B 树页内的单元布局、空闲空间位置理论上也可能随版本的实现细节变化。
normalize_header=True 时把前两类头字段改成固定值（见 make_sqlite 说明），
只能消除头字段差异，不能保证不同版本的页内容完全一致。
"""
from __future__ import annotations

import datetime as _dt
import os
import sqlite3
import struct
import tempfile
from typing import Any, Iterable, Optional, Sequence

from .common import Artifact, DEFAULT_DT, TEST_MARKER, TEST_MARKER_LINE, iso_local, save

__all__ = ["make_sqlite", "sqlite_header_info", "MARKER_TABLE"]

MARKER_TABLE = "test_sample_marker"


def _quote_ident(name: str) -> str:
    return '"' + str(name).replace('"', '""') + '"'


def _norm_columns(cols: Sequence) -> list:
    out = []
    for c in cols:
        if isinstance(c, str):
            out.append((c, ""))
        else:
            c = tuple(c)
            out.append((str(c[0]), str(c[1]) if len(c) > 1 and c[1] is not None else ""))
    return out


def _adapt(v: Any) -> Any:
    if isinstance(v, _dt.datetime):
        return iso_local(v).replace("T", " ")
    if isinstance(v, _dt.date):
        return v.isoformat()
    if isinstance(v, bytearray):
        return bytes(v)
    return v


def sqlite_header_info(data: bytes) -> dict:
    """解析 SQLite 文件头（前 100 字节）里与确定性相关的字段。

    参数：data —— 数据库文件字节。
    返回：dict(page_size, change_counter, page_count, version_valid_for, sqlite_version_number,
          schema_cookie, schema_format, text_encoding, user_version, application_id)。
    """
    if data[:16] != b"SQLite format 3\x00":
        raise ValueError("不是 SQLite 3 文件")
    ps = struct.unpack(">H", data[16:18])[0]
    if ps == 1:
        ps = 65536
    return {
        "page_size": ps,
        "change_counter": struct.unpack(">I", data[24:28])[0],
        "page_count": struct.unpack(">I", data[28:32])[0],
        "schema_cookie": struct.unpack(">I", data[40:44])[0],
        "schema_format": struct.unpack(">I", data[44:48])[0],
        "text_encoding": struct.unpack(">I", data[56:60])[0],
        "user_version": struct.unpack(">i", data[60:64])[0],
        "application_id": struct.unpack(">i", data[68:72])[0],
        "version_valid_for": struct.unpack(">I", data[92:96])[0],
        "sqlite_version_number": struct.unpack(">I", data[96:100])[0],
    }


def make_sqlite(tables: dict, *, page_size: int = 4096, indexes: Iterable = (),
                extra_sql: Iterable[str] = (), marker: bool = True,
                marker_note: str = "", user_version: int = 0, application_id: int = 0,
                normalize_header: bool = False, normalized_version_number: int = 3045001,
                include_dump: bool = True, dt: Optional[_dt.datetime] = None,
                path=None) -> Artifact:
    """生成一个内容确定的 SQLite 3 数据库文件。

    参数：
      tables       {表名: {"columns": [(列名, 类型声明), ...] 或 ["列名", ...],
                           "rows": [行, ...]}}，按 dict 的插入顺序建表和插入。
                   行可以是 tuple/list（按列顺序）或 dict（按列名，缺失列为 NULL）。
                   单元格值支持 None/int/float/str/bytes（BLOB）/bool；datetime 存为
                   "YYYY-MM-DD HH:MM:SS" 文本、date 存为 "YYYY-MM-DD" 文本。
                   也可以给 "sql": "CREATE TABLE ..." 完全自定义建表语句（此时 columns
                   仍用于 INSERT 的列名列表）。
      page_size    页大小（512~65536 的 2 的幂），写在 PRAGMA page_size 并在 VACUUM 前生效。
      indexes      [(索引名, 表名, [列名, ...]) 或 (索引名, 表名, [列...], unique: bool)]，插入后创建。
      extra_sql    额外 SQL 语句列表（如 CREATE VIEW / CREATE TRIGGER），按顺序在最后执行。
      marker       True 时额外建一张 test_sample_marker 表写入测试标记 TEST_MARKER_LINE。
      marker_note  标记表 note 列的附加说明。
      user_version / application_id  写入文件头的 PRAGMA user_version / application_id。
      normalize_header  True 时把文件头 file change counter（偏移 24）与 version-valid-for（偏移 92）
                   都改成 1、SQLITE_VERSION_NUMBER（偏移 96）改成 normalized_version_number，
                   以减少跨 SQLite 版本的头部差异。两者保持相等，因此头部的“数据库页数”仍被视为有效。
                   默认 False（保留库写出的真实值）。
      include_dump True 时在 meta["sql_dump"] 给出 iterdump() 导出的 SQL 文本。
      dt           标记表里记录的生成时间（默认 DEFAULT_DT）；SQLite 文件头本身不含时间。
      path         给出时同时写盘。

    返回：Artifact(ext="sqlite")，texts 含表名、列名、所有非 NULL 单元格值的文本形式（BLOB 除外）
          以及标记；meta 含 sqlite_version、page_size、page_count、header、tables、sql_dump。
    """
    if page_size < 512 or page_size > 65536 or page_size & (page_size - 1):
        raise ValueError("page_size 必须是 512~65536 之间的 2 的幂")
    dt = dt or DEFAULT_DT
    texts: list = []

    def addt(s):
        s = str(s)
        if s and s not in texts:
            texts.append(s)

    fd, tmp = tempfile.mkstemp(prefix="fmtkit_", suffix=".sqlite")
    os.close(fd)
    os.unlink(tmp)  # 让 sqlite 自己新建空文件，page_size 才能在建库前生效
    try:
        con = sqlite3.connect(tmp, isolation_level=None)
        try:
            cur = con.cursor()
            cur.execute("PRAGMA page_size=%d" % page_size)
            cur.execute("PRAGMA journal_mode=DELETE")
            cur.execute("PRAGMA auto_vacuum=NONE")
            cur.execute("PRAGMA encoding='UTF-8'")
            if user_version:
                cur.execute("PRAGMA user_version=%d" % int(user_version))
            if application_id:
                cur.execute("PRAGMA application_id=%d" % int(application_id))
            cur.execute("BEGIN")
            all_tables = list(tables.items())
            if marker:
                all_tables.append((MARKER_TABLE, {
                    "columns": [("id", "INTEGER PRIMARY KEY"), ("marker", "TEXT NOT NULL"),
                                ("note", "TEXT"), ("generated_at", "TEXT")],
                    "rows": [(1, TEST_MARKER_LINE, marker_note or ("fmtkit 生成的虚构数据 " + TEST_MARKER),
                              iso_local(dt).replace("T", " "))],
                }))
            table_meta = []
            for tname, spec in all_tables:
                cols = _norm_columns(spec.get("columns") or [])
                sql = spec.get("sql")
                if not sql:
                    if not cols:
                        raise ValueError("表 %s 没有列定义" % tname)
                    sql = "CREATE TABLE %s (%s)" % (_quote_ident(tname), ", ".join(
                        (_quote_ident(c) + (" " + t if t else "")) for c, t in cols))
                cur.execute(sql)
                addt(tname)
                for c, _t in cols:
                    addt(c)
                rows = list(spec.get("rows") or [])
                if rows:
                    names = [c for c, _t in cols]
                    ins = "INSERT INTO %s (%s) VALUES (%s)" % (
                        _quote_ident(tname), ", ".join(_quote_ident(c) for c in names),
                        ", ".join("?" * len(names)))
                    for r in rows:
                        if isinstance(r, dict):
                            vals = [_adapt(r.get(c)) for c in names]
                        else:
                            vals = [_adapt(v) for v in r]
                            if len(vals) != len(names):
                                raise ValueError("表 %s 的行列数 %d 与列数 %d 不符" % (tname, len(vals), len(names)))
                        cur.execute(ins, vals)
                        for v in vals:
                            if v is None or isinstance(v, bytes):
                                continue
                            addt(v)
                table_meta.append({"name": tname, "columns": [c for c, _t in cols], "rows": len(rows)})
            for ix in indexes:
                ix = tuple(ix)
                iname, itable, icols = ix[0], ix[1], ix[2]
                uniq = len(ix) > 3 and ix[3]
                cur.execute("CREATE %sINDEX %s ON %s (%s)" % (
                    "UNIQUE " if uniq else "", _quote_ident(iname), _quote_ident(itable),
                    ", ".join(_quote_ident(c) for c in icols)))
            for s in extra_sql:
                cur.execute(s)
            cur.execute("COMMIT")
            cur.execute("VACUUM")
            dump = "\n".join(con.iterdump()) if include_dump else None
        finally:
            con.close()
        with open(tmp, "rb") as f:
            data = f.read()
    finally:
        for suffix in ("", "-journal", "-wal", "-shm"):
            try:
                os.unlink(tmp + suffix)
            except OSError:
                pass

    if normalize_header:
        b = bytearray(data)
        struct.pack_into(">I", b, 24, 1)
        struct.pack_into(">I", b, 92, 1)
        struct.pack_into(">I", b, 96, int(normalized_version_number))
        data = bytes(b)

    hdr = sqlite_header_info(data)
    meta = {"sqlite_version": sqlite3.sqlite_version, "page_size": hdr["page_size"],
            "page_count": hdr["page_count"], "header": hdr, "tables": table_meta,
            "normalized_header": bool(normalize_header)}
    if dump is not None:
        meta["sql_dump"] = dump
    art = Artifact(data=data, texts=texts, ext="sqlite", meta=meta)
    save(art, path)
    return art
