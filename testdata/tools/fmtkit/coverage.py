"""覆盖矩阵：python -m fmtkit.coverage <corpus 目录> [--markdown | --json | --csv] [--out 文件] [--only-covered]

读取 corpus 目录下各行业子目录（含 manifest.json 的子目录）的 manifest，输出：
  1. 行业 × 附录 B 格式 的覆盖矩阵（单元格 = 该行业该格式的文件数）
  2. 每个行业的文件数、埋设值数、体积、gaps 数
  3. 风险类型覆盖（行业 × 风险代码，单元格 = 声明该风险的文件数）
  4. 附录 B 中尚未被任何行业覆盖的格式、无法映射到附录 B 的条目

格式映射：每个 manifest 条目的 format 先规范化（appendix_b.canonical），再按 appendix_b.item_of_format
映射到附录 B 的条目（Item.key）；格式代码不认识时按扩展名（appendix_b.formats_for_ext）补救。
也可以直接传入单个行业目录（自身含 manifest.json）。

行业画像覆盖检查：python -m fmtkit.coverage <corpus 目录或行业目录> --profile [--markdown | --json | --csv] [--all] [--out 文件]
  按 conventions.PROFILE_ENTITY_TYPES（行业画像应覆盖的新类型）与 conventions.ENTITY_PHASE（类型落地阶段）检查
  manifest 里 planted 的实体类型覆盖，输出缺口表，有缺口时退出码为 1（目录或 manifest 读不出来为 2）：
    - 22 个核心类型（CORE_ENTITY_TYPES）每类 ≥ 3 个埋设值（与 testdata/generators/README.md 第 2 节一致）；
    - 画像内的 M1 类型每类 ≥ 3 个，M2 类型每类 ≥ 1 个；M3+ 类型只列出、不要求；
    - 默认只数个数；表里另给"不同值"一列，埋设值全是同一个值的类型会在末尾提示。加 --min-distinct 2 则把
      "至少 2 个不同的值"也当作硬条件（同一个值重复埋设不算覆盖）。
  下限可用 --min-core / --min-m1 / --min-m2 调整。画像外的新类型不要求、不设上限。
  行业取 manifest 的 industry（缺省取目录名）；没有画像的行业只检查核心类型，并在报告里注明。
"""
from __future__ import annotations

import argparse
import csv
import io
import json
import sys
from pathlib import Path
from typing import Dict, List, Optional

from . import appendix_b as AB
from .conventions import (ALL_ENTITY_TYPES, CONV, CORE_ENTITY_TYPES, ENTITY_PHASE, PROFILE_ENTITY_TYPES)

__all__ = ["collect", "render_text", "render_markdown", "render_csv", "main", "IR_STRUCTURES",
           "PROFILE_MIN", "MIN_DISTINCT", "profile_required", "profile_collect", "render_profile_text",
           "render_profile_markdown", "render_profile_csv"]

# 行业画像覆盖的默认下限：核心类型、画像内的 M1 类型、画像内的 M2 类型各自的最少埋设值个数；M3+ 不要求。
PROFILE_MIN = {"core": 3, "M1": 3, "M2": 1, "M3+": 0}
# 默认不要求不同值（1 = 只数个数）；--min-distinct 2 起，下限 ≥ 2 的类型至少要有这么多个不同的值，避免把同一个值登记几次来凑数。
MIN_DISTINCT = 1
_PHASE_ORDER = {"M1": 0, "M2": 1, "M3+": 2}
_GROUP_LABEL = {"core": "核心", "M1": "M1 新类型", "M2": "M2 新类型", "M3+": "M3+ 新类型"}

# docs/specs/ir.md 第 3、4、8、10 节的结构 → 能触发它的 manifest 特征代码（或附录 B 条目，写作 "@条目"）。
# 一个行业的测试文件只要有一个文件带其中任一代码，就算"触发了"该结构。
IR_STRUCTURES = (
    ("§3 comment 批注块", ("comment",)),
    ("§3 revision 修订块（inserted / deleted）", ("revision",)),
    ("§3 notes 演讲者备注", ("speaker_notes",)),
    ("§3 metadata 文档属性", ("doc_properties",)),
    ("§3 table_cell row_span / col_span（合并单元格）", ("merged_cells",)),
    ("§3 多行表头", ("multi_row_header",)),
    ("§3 hidden：隐藏 / 深度隐藏工作表", ("hidden_sheet", "very_hidden_sheet")),
    ("§3 hidden：隐藏行 / 列", ("hidden_row", "hidden_column")),
    ("§3 hidden：隐藏幻灯片", ("hidden_slide",)),
    ("§3 hidden：隐藏文字", ("hidden_text",)),
    ("§3 image + text_line（origin=ocr）", ("embedded_image_ocr", "@png", "@jpg", "@bmp", "@gif", "@tif", "@webp")),
    ("§3 key_value 完整键路径", ("key_path_config",)),
    ("§3 code 代码块", ("@java", "@py", "@js/ts", "@go", "@c/cpp/h", "@sql", "@sh", "@ps1")),
    ("§4 line_start / line_end（日志行）", ("@log",)),
    ("§4 member（压缩包成员 / 附件名）", ("nested_archive", "attachment", "@zip", "@7z", "@tar")),
    ("§8 no_text_layer / ocr_applied", ("image_only_pdf",)),
    ("§8 password_required", ("password_required",)),
    ("§8 unparsed_format（只识别不解析）", ("@kdbx", "@encrypted")),
    ("§8 truncated（大表格，触发限额）", ("large_table",)),
    ("§2 format：扩展名与实际格式不符", ("extension_mismatch",)),
    ("§2 children：嵌套压缩包 / 邮件附件", ("nested_archive", "attachment")),
    ("§2 external_refs：远程模板", ("external_template",)),
    ("§2 external_refs：外链图片", ("external_image",)),
    ("§2 external_refs：UNC 路径", ("unc_path",)),
    ("§2 external_refs：PDF URI / Launch 动作", ("pdf_uri_action", "pdf_launch_action")),
    ("§7 编码：GBK / GB18030 / UTF-16", ("non_utf8_encoding",)),
    ("§10 压缩包 GBK 文件名", ("gbk_filename",)),
    ("§10 宏工程（docm / xlsm / pptm / odt）", ("macro_flag",)),
)


def _industry_dirs(root: Path) -> List[Path]:
    mn = CONV["manifest_name"]
    if (root / mn).is_file():
        return [root]
    return sorted([p for p in root.iterdir() if p.is_dir() and (p / mn).is_file()], key=lambda p: p.name)


def collect(root) -> dict:
    """汇总 corpus 目录。返回 dict（可直接 json.dumps）。"""
    root = Path(root)
    inds = []
    matrix: Dict[str, Dict[str, int]] = {}
    risk_m: Dict[str, Dict[str, int]] = {}
    ir_m: Dict[str, Dict[str, int]] = {}
    unmapped = []
    errors = []
    seen_names = set()
    for d in _industry_dirs(root):
        try:
            man = json.loads((d / CONV["manifest_name"]).read_text(encoding="utf-8-sig"))
        except Exception as e:  # noqa: BLE001
            errors.append({"industry": d.name, "error": "manifest 无法读取：%s" % e})
            continue
        name = str(man.get("industry") or d.name)
        if name in seen_names:  # 两个目录声明同一行业名（例如 selftest 与 selftest-rerun）：改用目录名区分
            name = d.name if d.name not in seen_names else "%s(%s)" % (name, d.name)
        seen_names.add(name)
        files = man.get("files") if isinstance(man.get("files"), list) else []
        row: Dict[str, int] = {}
        rrow: Dict[str, int] = {}
        planted = 0
        size = 0
        feats: Dict[str, int] = {}
        ptypes: Dict[str, int] = {}
        gaps = man.get("gaps") if isinstance(man.get("gaps"), list) else []
        for e in files:
            if not isinstance(e, dict):
                continue
            path = str(e.get("path", ""))
            fmt = str(e.get("format", ""))
            it = AB.item_of_format(AB.canonical(fmt))
            if it is None:
                cands = AB.formats_for_ext(path)
                it = AB.item_of_format(cands[0]) if cands else None
            if it is None:
                unmapped.append({"industry": name, "path": path, "format": fmt})
                code = "?"
            else:
                code = it.key
            row[code] = row.get(code, 0) + 1
            if "password_required" in (e.get("features") or []) and code != "encrypted":
                row["encrypted"] = row.get("encrypted", 0) + 1   # 附录 B"加密文件"由 password_required 覆盖
            fp = d / path
            try:
                size += fp.stat().st_size
            except OSError:
                pass
            for f in e.get("features") or []:
                feats[f] = feats.get(f, 0) + 1
            for p in e.get("planted") or []:
                if not isinstance(p, dict):
                    continue
                planted += 1
                t = str(p.get("type", "?"))
                ptypes[t] = ptypes.get(t, 0) + 1
            for r in e.get("risks") or []:
                rrow[r] = rrow.get(r, 0) + 1
        matrix[name] = row
        ir_row = {}
        for label, codes in IR_STRUCTURES:
            n = sum(1 for e in files if isinstance(e, dict) and any(
                (c[1:] in _keys_of(e)) if c.startswith("@") else (c in (e.get("features") or [])) for c in codes))
            ir_row[label] = n
        ir_m[name] = ir_row
        risk_m[name] = rrow
        inds.append({"industry": name, "dir": d.name, "files": len(files), "planted": planted,
                     "planted_unverified": 0, "bytes": size, "gaps": len(gaps),
                     "planted_types": ptypes,
                     "formats": len([c for c in row if c != "?"]),
                     "risk_types": len([r for r, n in rrow.items() if n]),
                     "features": feats})
    covered = {c for row in matrix.values() for c in row}
    missing = [it.key for it in AB.ITEMS if it.key not in covered and it.support != AB.UNSUPPORTED]
    unsupported = [it.key for it in AB.ITEMS if it.support == AB.UNSUPPORTED]
    return {"root": str(root), "industries": inds, "matrix": matrix, "risk_matrix": risk_m, "ir_matrix": ir_m,
            "formats": [{"code": it.key, "name": it.label, "category": it.category, "support": it.support,
                         "category_name": it.category} for it in AB.ITEMS],
            "unsupported_formats": unsupported,
            "risk_codes": list(CONV["risk_codes"]),
            "uncovered_formats": missing, "unmapped": unmapped, "errors": errors}


def _keys_of(e: dict) -> set:
    """条目对应的附录 B 条目 key（含 password_required → encrypted）。"""
    it = AB.item_of_format(AB.canonical(str(e.get("format", ""))))
    ks = {it.key} if it else set()
    if "password_required" in (e.get("features") or []):
        ks.add("encrypted")
    return ks


def _ir_lines(res: dict, names: List[str], md: bool) -> List[str]:
    out = []
    labels = [l for l, _ in IR_STRUCTURES]
    if md:
        out += ["## ir.md 结构触发（带对应特征 / 格式的文件数）", "",
                "| 结构 | " + " | ".join(names) + " |", "|---|" + "---:|" * len(names)]
        for l in labels:
            out.append("| %s | %s |" % (l, " | ".join(str(res["ir_matrix"][n].get(l, 0)) or "·" for n in names)))
    else:
        out.append("ir.md 结构触发（带对应特征 / 格式的文件数，0 表示没有文件触发）：")
        w = max(_w(l) for l in labels)
        for l in labels:
            out.append("  " + _pad(l, w + 2) + "".join(_pad(str(res["ir_matrix"][n].get(l, 0)), 8, True) for n in names))
    miss = [l for l in labels if not any(res["ir_matrix"][n].get(l, 0) for n in names)]
    out.append("")
    out.append(("**没有任何文件触发的结构（%d）**：%s" if md else "没有任何文件触发的结构（%d）：%s")
               % (len(miss), "、".join(miss) or "无"))
    out.append("")
    return out


def _cols(res: dict, only_covered: bool) -> List[dict]:
    covered = {c for row in res["matrix"].values() for c in row}
    cols = [f for f in res["formats"] if not only_covered or f["code"] in covered]
    if "?" in covered:
        cols.append({"code": "?", "name": "未映射", "category": "?", "category_name": "未映射"})
    return cols


def render_markdown(res: dict, only_covered: bool = False) -> str:
    out = []
    names = [i["industry"] for i in res["industries"]]
    out.append("# 测试数据覆盖情况")
    out.append("")
    out.append("## 行业汇总")
    out.append("")
    out.append("| 行业 | 文件数 | 埋设值 | gaps | 体积 (KB) | 覆盖条目数 | 覆盖风险类型数 |")
    out.append("|---|---:|---:|---:|---:|---:|---:|")
    tot = [0, 0, 0, 0]
    for i in res["industries"]:
        out.append("| %s | %d | %d | %d | %.1f | %d | %d |" % (i["industry"], i["files"], i["planted"], i["gaps"],
                                                            i["bytes"] / 1024, i["formats"], i["risk_types"]))
        tot[0] += i["files"]
        tot[1] += i["planted"]
        tot[2] += i["gaps"]
        tot[3] += i["bytes"]
    out.append("| **合计** | %d | %d | %d | %.1f | %d | — |" % (tot[0], tot[1], tot[2], tot[3] / 1024,
                                                             len({c for r in res["matrix"].values() for c in r if c != "?"})))
    out.append("")
    out.append("## 行业 × 附录 B 格式")
    out.append("")
    cols = _cols(res, only_covered)
    cats: Dict[str, List[dict]] = {}
    for c in cols:
        cats.setdefault(c["category_name"], []).append(c)
    out.append("| 类别 | 格式 | " + " | ".join(names) + " | 合计 |")
    out.append("|---|---|" + "---:|" * (len(names) + 1))
    for cat, cs in cats.items():
        for c in cs:
            vals = [res["matrix"].get(n, {}).get(c["code"], 0) for n in names]
            out.append("| %s | %s (%s) | %s | %d |" % (cat, c["code"], c["name"],
                                                       " | ".join(str(v) if v else "·" for v in vals), sum(vals)))
    out.append("")
    out.append("## 风险类型覆盖（声明该风险的文件数）")
    out.append("")
    out.append("| 风险代码 | 说明 | " + " | ".join(names) + " | 合计 |")
    out.append("|---|---|" + "---:|" * (len(names) + 1))
    for r in res["risk_codes"]:
        vals = [res["risk_matrix"].get(n, {}).get(r, 0) for n in names]
        out.append("| %s | %s | %s | %d |" % (r, CONV["risk_codes"].get(r, ""), " | ".join(str(v) if v else "·" for v in vals), sum(vals)))
    out.append("")
    out += _ir_lines(res, names, True)
    if res["uncovered_formats"]:
        out.append("**fmtkit 支持但尚未覆盖的附录 B 条目（%d）**：%s" % (len(res["uncovered_formats"]), "、".join(res["uncovered_formats"])))
        out.append("")
    if res.get("unsupported_formats"):
        out.append("**fmtkit 不支持（应登记在 gaps）的附录 B 条目（%d）**：%s" % (len(res["unsupported_formats"]), "、".join(res["unsupported_formats"])))
        out.append("")
    if res["unmapped"]:
        out.append("**无法映射到附录 B 的条目（%d）**：" % len(res["unmapped"]))
        for u in res["unmapped"]:
            out.append("- %s / %s（format=%s）" % (u["industry"], u["path"], u["format"]))
        out.append("")
    for e in res["errors"]:
        out.append("- 错误：%s：%s" % (e["industry"], e["error"]))
    return "\n".join(out)


def _w(s: str) -> int:
    import unicodedata
    return sum(2 if unicodedata.east_asian_width(ch) in "WF" else 1 for ch in s)


def _pad(s: str, n: int, right=False) -> str:
    sp = " " * max(0, n - _w(s))
    return sp + s if right else s + sp


def render_text(res: dict, only_covered: bool = False) -> str:
    out = []
    names = [i["industry"] for i in res["industries"]]
    out.append("行业汇总：")
    hdr = ["行业", "文件数", "埋设值", "gaps", "KB", "条目数", "风险类型数"]
    rows = [[i["industry"], str(i["files"]), str(i["planted"]), str(i["gaps"]),
             "%.1f" % (i["bytes"] / 1024), str(i["formats"]), str(i["risk_types"])] for i in res["industries"]]
    ws = [max(_w(x) for x in col) for col in zip(hdr, *rows)]
    out.append("  " + "  ".join(_pad(h, w) for h, w in zip(hdr, ws)))
    for r in rows:
        out.append("  " + "  ".join(_pad(x, w, j > 0) for j, (x, w) in enumerate(zip(r, ws))))
    out.append("")
    out.append("行业 × 附录 B 格式（文件数，· 表示 0）：")
    cols = _cols(res, only_covered)
    nw = max([_w(n) for n in names] + [4])
    cw = max(_w(c["code"]) for c in cols) if cols else 4
    catw = max([_w(c["category_name"]) for c in cols] + [4]) + 2
    out.append("  " + _pad("类别", catw) + _pad("格式", cw + 2) + "".join(_pad(n, nw + 2, True) for n in names) + _pad("合计", 8, True))
    last = None
    for c in cols:
        vals = [res["matrix"].get(n, {}).get(c["code"], 0) for n in names]
        cat = c["category_name"] if c["category_name"] != last else ""
        last = c["category_name"]
        out.append("  " + _pad(cat, catw) + _pad(c["code"], cw + 2) + "".join(_pad(str(v) if v else "·", nw + 2, True) for v in vals)
                   + _pad(str(sum(vals)), 8, True))
    out.append("")
    out.append("风险类型覆盖（声明该风险的文件数）：")
    rw = max(_w(r) for r in res["risk_codes"])
    out.append("  " + _pad("风险代码", rw + 2) + "".join(_pad(n, nw + 2, True) for n in names) + _pad("合计", 8, True))
    for r in res["risk_codes"]:
        vals = [res["risk_matrix"].get(n, {}).get(r, 0) for n in names]
        out.append("  " + _pad(r, rw + 2) + "".join(_pad(str(v) if v else "·", nw + 2, True) for v in vals) + _pad(str(sum(vals)), 8, True))
    out.append("")
    out += _ir_lines(res, names, False)
    out.append("fmtkit 支持但尚未覆盖的附录 B 条目（%d）：%s" % (len(res["uncovered_formats"]), ", ".join(res["uncovered_formats"]) or "无"))
    out.append("fmtkit 不支持的附录 B 条目（%d）：%s" % (len(res["unsupported_formats"]), ", ".join(res["unsupported_formats"]) or "无"))
    if res["unmapped"]:
        out.append("无法映射到附录 B 的条目（%d）：" % len(res["unmapped"]))
        for u in res["unmapped"]:
            out.append("  - %s / %s（format=%s）" % (u["industry"], u["path"], u["format"]))
    for e in res["errors"]:
        out.append("错误：%s：%s" % (e["industry"], e["error"]))
    return "\n".join(out)


def render_csv(res: dict, only_covered: bool = False) -> str:
    buf = io.StringIO()
    w = csv.writer(buf)
    names = [i["industry"] for i in res["industries"]]
    w.writerow(["section", "category", "code", "name"] + names + ["total"])
    for c in _cols(res, only_covered):
        vals = [res["matrix"].get(n, {}).get(c["code"], 0) for n in names]
        w.writerow(["format", c["category_name"], c["code"], c["name"]] + vals + [sum(vals)])
    for r in res["risk_codes"]:
        vals = [res["risk_matrix"].get(n, {}).get(r, 0) for n in names]
        w.writerow(["risk", "", r, CONV["risk_codes"].get(r, "")] + vals + [sum(vals)])
    for key, label in (("files", "文件数"), ("planted", "埋设值"), ("gaps", "gaps"), ("bytes", "字节")):
        vals = [i[key] for i in res["industries"]]
        w.writerow(["industry", "", key, label] + vals + [sum(vals)])
    return buf.getvalue()


# ---------------------------------------------------------------------------
# 行业画像覆盖检查（--profile）
# ---------------------------------------------------------------------------

def profile_required(industry: str, minima: Optional[dict] = None) -> List[dict]:
    """某行业应覆盖的实体类型与下限：先是 22 个核心类型，再是画像内的新类型（先按阶段，再按 ontology.md 2.2 的顺序）。

    每项 {"type", "group", "phase", "min"}：group 为 "core"、"M1"、"M2"、"M3+"，min 是最少埋设值个数（M3+ 默认 0，只列出）。
    """
    mn = dict(PROFILE_MIN)
    mn.update(minima or {})
    rows = [{"type": t, "group": "core", "phase": ENTITY_PHASE.get(t, "M1"), "min": mn["core"]}
            for t in CORE_ENTITY_TYPES]
    prof = PROFILE_ENTITY_TYPES.get(industry)
    if prof:
        pos = {t: i for i, t in enumerate(ALL_ENTITY_TYPES)}
        new = sorted((t for t in dict.fromkeys(prof) if t not in CORE_ENTITY_TYPES),
                     key=lambda t: (_PHASE_ORDER.get(ENTITY_PHASE.get(t, "M3+"), 2), pos.get(t, len(pos))))
        for t in new:
            ph = ENTITY_PHASE.get(t, "M3+")
            rows.append({"type": t, "group": ph, "phase": ph, "min": mn.get(ph, 0)})
    return rows


def profile_collect(root, minima: Optional[dict] = None, min_distinct: int = MIN_DISTINCT) -> dict:
    """按行业画像统计 corpus 目录（或单个行业目录）的实体类型覆盖。返回 dict（可直接 json.dumps）。

    每个行业：rows（每个应覆盖类型一行：count 埋设值个数、files 文件数、distinct 不同的值个数、shortfall 还需新增的个数、ok）、
    gap_types（未达标的类型个数，按组）、gap_values（还需新增的埋设值总数）、extra_types（画像外已埋设的新类型）、
    single_value_types（达标但埋设值全是同一个值的类型，只作提示）、ok。min_distinct ≥ 2 时，不同值个数不足也算缺口。
    """
    root = Path(root)
    mn = dict(PROFILE_MIN)
    mn.update(minima or {})
    inds, errors, seen_names = [], [], set()
    for d in _industry_dirs(root):
        try:
            man = json.loads((d / CONV["manifest_name"]).read_text(encoding="utf-8-sig"))
        except Exception as e:  # noqa: BLE001
            errors.append({"industry": d.name, "error": "manifest 无法读取：%s" % e})
            continue
        name = str(man.get("industry") or d.name)
        label = name
        if name in seen_names:                      # 两个目录声明同一行业名：改用目录名区分，画像仍按行业名取
            label = d.name if d.name not in seen_names else "%s(%s)" % (name, d.name)
        seen_names.add(label)
        files = man.get("files") if isinstance(man.get("files"), list) else []
        count: Dict[str, int] = {}
        in_files: Dict[str, set] = {}
        values: Dict[str, set] = {}
        for e in files:
            if not isinstance(e, dict):
                continue
            path = str(e.get("path", ""))
            for p in e.get("planted") or []:
                if not isinstance(p, dict):
                    continue
                t = str(p.get("type", "?"))
                count[t] = count.get(t, 0) + 1
                in_files.setdefault(t, set()).add(path)
                values.setdefault(t, set()).add(str(p.get("value", "")))
        rows = []
        gap_types = {"core": 0, "M1": 0, "M2": 0, "M3+": 0}
        gap_values = 0
        for r in profile_required(name, mn):
            t = r["type"]
            c, dv = count.get(t, 0), len(values.get(t, ()))
            short = max(r["min"] - c, min(r["min"], min_distinct) - dv, 0) if r["min"] > 0 else 0
            rows.append(dict(r, count=c, files=len(in_files.get(t, ())), distinct=dv, shortfall=short, ok=short == 0))
            if short:
                gap_types[r["group"]] += 1
                gap_values += short
        required = {r["type"] for r in rows}
        extra = {t: count[t] for t in ALL_ENTITY_TYPES if t in count and t not in required}
        single = [r["type"] for r in rows if r["ok"] and r["min"] >= 2 and r["count"] >= 2 and r["distinct"] == 1]
        inds.append({"industry": label, "profile_industry": name, "dir": d.name, "has_profile": name in PROFILE_ENTITY_TYPES,
                     "files": len(files), "planted": sum(count.values()), "rows": rows, "gap_types": gap_types,
                     "gap_values": gap_values, "extra_types": extra, "single_value_types": single,
                     "ok": all(r["ok"] for r in rows)})
    return {"root": str(root), "min": mn, "min_distinct": min_distinct, "industries": inds, "errors": errors,
            "gap_type_total": sum(sum(i["gap_types"].values()) for i in inds),
            "gap_value_total": sum(i["gap_values"] for i in inds),
            "ok": bool(inds) and not errors and all(i["ok"] for i in inds)}


def _standard_line(res: dict) -> str:
    mn = res["min"]
    s = "核心 22 类每类 ≥ %d；画像内 M1 类型每类 ≥ %d；画像内 M2 类型每类 ≥ %d；M3+ 类型只列出、不要求" % (mn["core"], mn["M1"], mn["M2"])
    if res["min_distinct"] >= 2:
        s += "；每类至少 %d 个不同的值（下限不足 %d 的类型按下限）" % (res["min_distinct"], res["min_distinct"])
    return s


def _profile_note(res: dict) -> List[str]:
    no = [i["industry"] for i in res["industries"] if not i["has_profile"]]
    return (["没有行业画像的行业（只检查核心类型）：%s" % "、".join(no)] if no else [])


def _profile_summary(res: dict) -> List[List[str]]:
    rows = []
    for i in res["industries"]:
        g = i["gap_types"]
        nprof = sum(1 for r in i["rows"] if r["group"] != "core")
        rows.append([i["industry"], str(i["files"]), str(i["planted"]), str(nprof), str(g["core"]), str(g["M1"]),
                     str(g["M2"]), str(i["gap_values"]), "达标" if i["ok"] else "未达标"])
    return rows


def _detail_rows(i: dict, show_all: bool) -> List[List[str]]:
    out = []
    for r in i["rows"]:
        if not show_all and r["ok"]:
            continue
        row = [r["type"], r["group"] if r["group"] != "core" else "核心", str(r["min"]), str(r["count"]),
               str(r["files"]), str(r["distinct"]), str(r["shortfall"])]
        if show_all:
            row.append("达标" if r["ok"] else "缺口")
        out.append(row)
    return out


_SUMMARY_HEAD = ["行业", "文件数", "埋设值", "画像新类型", "核心缺口", "M1 缺口", "M2 缺口", "还需埋设", "结果"]
_DETAIL_HEAD = ["类型", "组", "下限", "现有", "文件数", "不同值", "还需"]


def render_profile_text(res: dict, show_all: bool = False) -> str:
    out = ["行业画像覆盖检查：%s" % res["root"], "标准：" + _standard_line(res)]
    out += _profile_note(res)
    out += ["", "汇总（缺口 = 未达标的类型个数；还需埋设 = 为达标还要新增的埋设值个数）："]
    head = _SUMMARY_HEAD
    rows = _profile_summary(res)
    tot = ["合计", str(sum(i["files"] for i in res["industries"])), str(sum(i["planted"] for i in res["industries"])), "",
           str(sum(i["gap_types"]["core"] for i in res["industries"])),
           str(sum(i["gap_types"]["M1"] for i in res["industries"])),
           str(sum(i["gap_types"]["M2"] for i in res["industries"])), str(res["gap_value_total"]),
           "达标" if res["ok"] else "未达标"]
    ws = [max(_w(x) for x in col) for col in zip(head, *rows, tot)]
    out.append("  " + "  ".join(_pad(h, w, 0 < j < len(head) - 1) for j, (h, w) in enumerate(zip(head, ws))))
    for r in rows + [tot]:
        out.append("  " + "  ".join(_pad(x, w, 0 < j < len(head) - 1) for j, (x, w) in enumerate(zip(r, ws))))
    for i in res["industries"]:
        det = _detail_rows(i, show_all)
        out.append("")
        g = sum(i["gap_types"].values())
        if not det:
            out.append("[%s] 全部达标" % i["industry"])
        else:
            out.append("[%s] %s" % (i["industry"], ("缺口 %d 类，还需 %d 个埋设值" % (g, i["gap_values"])) if g else "全部达标（列出全部）"))
            dh = _DETAIL_HEAD + (["状态"] if show_all else [])
            dw = [max(_w(x) for x in col) for col in zip(dh, *det)]
            out.append("  " + "  ".join(_pad(h, w, 0 < j < 7) for j, (h, w) in enumerate(zip(dh, dw))))
            for r in det:
                out.append("  " + "  ".join(_pad(x, w, 0 < j < 7) for j, (x, w) in enumerate(zip(r, dw))))
        if i["extra_types"]:
            out.append("  画像外已埋设（不要求）：" + "、".join("%s %d" % kv for kv in i["extra_types"].items()))
        if i["single_value_types"]:
            out.append("  提示：这些类型的埋设值全是同一个值：" + "、".join(i["single_value_types"]))
    for e in res["errors"]:
        out.append("错误：%s：%s" % (e["industry"], e["error"]))
    out.append("")
    out.append("结果：%s（缺口 %d 类，还需 %d 个埋设值）" % ("达标" if res["ok"] else "未达标", res["gap_type_total"], res["gap_value_total"]))
    return "\n".join(x.rstrip() for x in out)


def render_profile_markdown(res: dict, show_all: bool = False) -> str:
    out = ["# 行业画像覆盖检查", "", "- 目录：`%s`" % res["root"], "- 标准：" + _standard_line(res) + "。"]
    out += ["- " + n for n in _profile_note(res)]
    out += ["", "## 汇总", "", "缺口是未达标的类型个数；还需埋设是为达标还要新增的埋设值个数。", "",
            "| " + " | ".join(_SUMMARY_HEAD) + " |", "|---|" + "---:|" * (len(_SUMMARY_HEAD) - 2) + "---|"]
    for r in _profile_summary(res):
        out.append("| " + " | ".join(r) + " |")
    out.append("| **合计** | %d | %d | | %d | %d | %d | %d | %s |" % (
        sum(i["files"] for i in res["industries"]), sum(i["planted"] for i in res["industries"]),
        sum(i["gap_types"]["core"] for i in res["industries"]), sum(i["gap_types"]["M1"] for i in res["industries"]),
        sum(i["gap_types"]["M2"] for i in res["industries"]), res["gap_value_total"], "达标" if res["ok"] else "未达标"))
    out += ["", "## 缺口明细" if not show_all else "## 逐类型明细", ""]
    for i in res["industries"]:
        det = _detail_rows(i, show_all)
        g = sum(i["gap_types"].values())
        out.append("### %s" % i["industry"])
        out.append("")
        out.append(("缺口 %d 类，还需 %d 个埋设值。" % (g, i["gap_values"])) if g else "全部达标。")
        if det:
            out.append("")
            dh = _DETAIL_HEAD + (["状态"] if show_all else [])
            out.append("| " + " | ".join(dh) + " |")
            out.append("|---|---|" + "---:|" * 5 + ("---|" if show_all else ""))
            for r in det:
                out.append("| " + " | ".join(("`%s`" % x) if j == 0 else x for j, x in enumerate(r)) + " |")
        if i["extra_types"]:
            out += ["", "画像外已埋设（不要求）：" + "、".join("`%s` %d" % kv for kv in i["extra_types"].items())]
        if i["single_value_types"]:
            out += ["", "提示：这些类型的埋设值全是同一个值：" + "、".join("`%s`" % t for t in i["single_value_types"])]
        out.append("")
    for e in res["errors"]:
        out.append("- 错误：%s：%s" % (e["industry"], e["error"]))
    return "\n".join(out)


def render_profile_csv(res: dict) -> str:
    buf = io.StringIO()
    w = csv.writer(buf)
    w.writerow(["industry", "type", "group", "phase", "min", "count", "files", "distinct", "shortfall", "ok"])
    for i in res["industries"]:
        for r in i["rows"]:
            w.writerow([i["industry"], r["type"], r["group"], r["phase"], r["min"], r["count"], r["files"],
                        r["distinct"], r["shortfall"], "yes" if r["ok"] else "no"])
    return buf.getvalue()


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(prog="python -m fmtkit.coverage", description="行业 × 附录 B 格式覆盖矩阵；--profile 为行业画像的实体类型覆盖检查")
    ap.add_argument("corpus", help="corpus 目录（其下每个含 manifest.json 的子目录是一个行业），或单个行业目录")
    g = ap.add_mutually_exclusive_group()
    g.add_argument("--markdown", action="store_true", help="输出 Markdown 表格")
    g.add_argument("--json", action="store_true", help="输出 JSON")
    g.add_argument("--csv", action="store_true", help="输出 CSV")
    ap.add_argument("--only-covered", action="store_true", help="矩阵只列出至少被一个行业覆盖的格式")
    ap.add_argument("--out", help="写入文件而不是标准输出")
    ap.add_argument("--profile", action="store_true",
                    help="行业画像覆盖检查：核心 22 类、画像内 M1 / M2 新类型的埋设值个数，输出缺口表，有缺口时退出码为 1")
    ap.add_argument("--all", action="store_true", help="--profile 时列出每个应覆盖类型（默认只列缺口）")
    ap.add_argument("--min-core", type=int, default=PROFILE_MIN["core"], help="--profile：核心类型每类下限（默认 %(default)s）")
    ap.add_argument("--min-m1", type=int, default=PROFILE_MIN["M1"], help="--profile：画像内 M1 类型每类下限（默认 %(default)s）")
    ap.add_argument("--min-m2", type=int, default=PROFILE_MIN["M2"], help="--profile：画像内 M2 类型每类下限（默认 %(default)s）")
    ap.add_argument("--min-distinct", type=int, default=MIN_DISTINCT,
                    help="--profile：每类至少几个不同的值（默认 %(default)s，即只数个数；2 起，同一个值重复埋设不算覆盖）")
    a = ap.parse_args(argv)
    try:
        sys.stdout.reconfigure(encoding="utf-8")  # type: ignore[attr-defined]
    except Exception:  # noqa: BLE001
        pass
    root = Path(a.corpus)
    if not root.is_dir():
        print("目录不存在：%s" % root, file=sys.stderr)
        return 2
    if a.profile:
        pres = profile_collect(root, {"core": a.min_core, "M1": a.min_m1, "M2": a.min_m2}, a.min_distinct)
        if not pres["industries"]:
            print("在 %s 下没有找到含 %s 的行业目录" % (root, CONV["manifest_name"]), file=sys.stderr)
            return 2
        if a.json:
            s = json.dumps(pres, ensure_ascii=False, indent=2)
        elif a.markdown:
            s = render_profile_markdown(pres, a.all)
        elif a.csv:
            s = render_profile_csv(pres)
        else:
            s = render_profile_text(pres, a.all)
        if a.out:
            Path(a.out).write_text(s if s.endswith("\n") else s + "\n", encoding="utf-8-sig" if a.csv else "utf-8")
        else:
            print(s)
        return 0 if pres["ok"] else (2 if pres["errors"] and not any(not i["ok"] for i in pres["industries"]) else 1)
    res = collect(root)
    if not res["industries"]:
        print("在 %s 下没有找到含 %s 的行业目录" % (root, CONV["manifest_name"]), file=sys.stderr)
        return 2
    if a.json:
        s = json.dumps(res, ensure_ascii=False, indent=2)
    elif a.markdown:
        s = render_markdown(res, a.only_covered)
    elif a.csv:
        s = render_csv(res, a.only_covered)
    else:
        s = render_text(res, a.only_covered)
    if a.out:
        Path(a.out).write_text(s if s.endswith("\n") else s + "\n", encoding="utf-8-sig" if a.csv else "utf-8")
    else:
        print(s)
    return 0


if __name__ == "__main__":
    sys.exit(main())
