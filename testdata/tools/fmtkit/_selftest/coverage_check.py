"""行业画像覆盖检查的自测：python -m fmtkit._selftest.coverage_check [-v] [--no-samples]

被测对象是 fmtkit.coverage 的 --profile（profile_required、profile_collect、三种渲染与命令行退出码）：
  - profile_required：12 个行业画像各自的应覆盖类型与下限与 conventions.PROFILE_ENTITY_TYPES / ENTITY_PHASE 一致
    （先 22 个核心类型，再是画像内新类型，M1 在前；核心与 M1 默认 3、M2 默认 1、M3+ 不要求），下限可调；
  - 用合成的 manifest 逐条验证：全部达标；核心类型 2 个报缺口、3 个通过；M1 类型 2 个报缺口、3 个通过；M2 类型 0 个报缺口、
    1 个通过；M3+ 类型不要求（画像外与 M3+ 的埋设只列在 extra_types）；默认只数个数，同一个值重复埋设只作提示，
    --min-distinct 2 时同一个值重复埋设不算覆盖；没有画像的行业只检查核心类型；
    个别 manifest 读不出来时 ok 为 False、退出码为 2；
  - 命令行：达标退出 0、有缺口退出 1、目录不存在或没有行业目录退出 2；--markdown / --json / --csv / --all / --out / --min-* 的输出；
  - 集成：自测里的六个新类型样例模块（surface、mobileapp、cloudops、assess、assets、negative）生成的语料满足 finance-bank
    画像里全部新类型的下限（这些样例是补充任务的模板）；--no-samples 跳过这一项。
有任何失败时退出码为 1。合成的埋设值只是占位字符串，不经过 validate。
"""
from __future__ import annotations

import io
import json
import shutil
import sys
import tempfile
from contextlib import redirect_stdout
from pathlib import Path
from typing import Dict, List, Optional

from fmtkit import coverage as C
from fmtkit.conventions import (ALL_ENTITY_TYPES, CONV, CORE_ENTITY_TYPES, ENTITY_PHASE, INDUSTRIES,
                                PROFILE_ENTITY_TYPES)


def _write_manifest(root: Path, industry: str, counts: Dict[str, int], same_value: Optional[set] = None,
                    dir_name: Optional[str] = None) -> Path:
    """在 root/<目录> 下写一个合成 manifest：每个类型 counts[类型] 条埋设值，分摊到几个文件里。

    same_value 里的类型所有条目用同一个值（测不同值规则）；其余每条都是不同的值。
    """
    same_value = same_value or set()
    d = root / (dir_name or industry)
    d.mkdir(parents=True, exist_ok=True)
    files: List[dict] = []
    n = 0
    for t, c in counts.items():
        for k in range(c):
            rel = "f%02d.txt" % (k % 3 + (n % 5) * 3)
            ent = next((f for f in files if f["path"] == rel), None)
            if ent is None:
                ent = {"path": rel, "format": "txt", "scenario": "合成", "features": [], "planted": [], "risks": []}
                files.append(ent)
            ent["planted"].append({"type": t, "value": "%s-same" % t if t in same_value else "%s-%d" % (t, k),
                                   "where": "合成"})
        n += 1
    (d / CONV["manifest_name"]).write_text(json.dumps({"industry": industry, "files": files}, ensure_ascii=False),
                                          encoding="utf-8")
    return d


def _meets(industry: str, minima: Optional[dict] = None) -> Dict[str, int]:
    """恰好满足某行业画像下限的合成计数（核心类型每类下限、画像内新类型按阶段）。"""
    return {r["type"]: r["min"] for r in C.profile_required(industry, minima) if r["min"] > 0}


def _row(res: dict, industry: str, etype: str) -> dict:
    ind = next(i for i in res["industries"] if i["industry"] == industry)
    return next(r for r in ind["rows"] if r["type"] == etype)


def _cli(argv: List[str]):
    buf = io.StringIO()
    err = io.StringIO()
    old = sys.stderr
    sys.stderr = err
    try:
        with redirect_stdout(buf):
            code = C.main(argv)
    finally:
        sys.stderr = old
    return code, buf.getvalue(), err.getvalue()


def _check_required(ok) -> None:
    for ind in INDUSTRIES:
        rows = C.profile_required(ind)
        core = [r for r in rows if r["group"] == "core"]
        new = [r for r in rows if r["group"] != "core"]
        ok([r["type"] for r in core] == list(CORE_ENTITY_TYPES) and all(r["min"] == 3 for r in core),
            "%s：前 22 行是核心类型，下限 3" % ind)
        prof = PROFILE_ENTITY_TYPES[ind]
        want = {t for t in prof if t not in CORE_ENTITY_TYPES}
        ok({r["type"] for r in new} == want, "%s：画像内新类型一个不多一个不少（%d 个）" % (ind, len(want)))
        ok(len({r["type"] for r in rows}) == len(rows), "%s：类型不重复" % ind)
        ok(all(r["group"] == ENTITY_PHASE[r["type"]] for r in new), "%s：新类型的组就是 ENTITY_PHASE 的阶段" % ind)
        ok(all(r["min"] == {"M1": 3, "M2": 1, "M3+": 0}[r["group"]] for r in new), "%s：下限 M1=3、M2=1、M3+=0" % ind)
        order = [{"M1": 0, "M2": 1, "M3+": 2}[r["group"]] for r in new]
        ok(order == sorted(order), "%s：新类型按 M1、M2、M3+ 排列" % ind)
        pos = [ALL_ENTITY_TYPES.index(r["type"]) for r in new if r["group"] == "M1"]
        ok(pos == sorted(pos), "%s：同阶段按 ontology.md 2.2 的顺序" % ind)
    ok(all(r["min"] == 3 for r in C.profile_required("energy", {"M2": 5}) if r["group"] in ("core", "M1")) and
       all(r["min"] == 5 for r in C.profile_required("energy", {"M2": 5}) if r["group"] == "M2"), "minima 可以调整下限")
    core_only = C.profile_required("no-such-industry")
    ok([r["type"] for r in core_only] == list(CORE_ENTITY_TYPES), "没有画像的行业只有 22 个核心类型")
    ok(set(C.PROFILE_MIN) == {"core", "M1", "M2", "M3+"} and C.PROFILE_MIN["M3+"] == 0, "PROFILE_MIN 的键与默认值")


def _check_collect(ok, tmp: Path) -> None:
    ind = "finance-bank"
    full = _meets(ind)
    # 1. 恰好达标
    root = tmp / "c1"
    _write_manifest(root, ind, full)
    res = C.profile_collect(root)
    ok(res["ok"] and res["gap_type_total"] == 0 and res["gap_value_total"] == 0, "恰好满足下限：达标")
    ok(res["industries"][0]["has_profile"] and not res["industries"][0]["extra_types"], "达标：有画像，没有画像外的新类型")
    row = _row(res, ind, "service")
    ok(row["count"] == 3 and row["distinct"] == 3 and row["files"] >= 1 and row["shortfall"] == 0 and row["ok"],
       "达标行的 count / distinct / files / shortfall / ok")
    # 2. 核心类型 2 个：缺 1
    c = dict(full)
    c["person"] = 2
    root = tmp / "c2"
    _write_manifest(root, ind, c)
    res = C.profile_collect(root)
    r = _row(res, ind, "person")
    ok(not res["ok"] and r["shortfall"] == 1 and not r["ok"], "核心类型只有 2 个：缺口 1")
    g = res["industries"][0]["gap_types"]
    ok(g == {"core": 1, "M1": 0, "M2": 0, "M3+": 0} and res["gap_value_total"] == 1, "缺口按组统计：核心 1，其余 0")
    # 3. M1 类型：2 个缺口，3 个通过
    c = dict(full)
    c["web_path"] = 2
    res = C.profile_collect(_write_manifest(tmp / "c3", ind, c).parent)
    ok(_row(res, ind, "web_path")["shortfall"] == 1 and res["industries"][0]["gap_types"]["M1"] == 1, "M1 类型只有 2 个：缺口 1")
    c["web_path"] = 3
    res = C.profile_collect(_write_manifest(tmp / "c3b", ind, c).parent)
    ok(res["ok"], "M1 类型 3 个：通过")
    # 4. M1 类型整类缺失：缺 3
    c = dict(full)
    del c["app_id"]
    res = C.profile_collect(_write_manifest(tmp / "c4", ind, c).parent)
    ok(_row(res, ind, "app_id")["shortfall"] == 3 and res["gap_value_total"] == 3, "M1 类型一个都没有：缺口 3")
    # 5. M2 类型：0 个缺口，1 个通过，多余的不限
    c = dict(full)
    del c["database"]
    res = C.profile_collect(_write_manifest(tmp / "c5", ind, c).parent)
    r = _row(res, ind, "database")
    ok(r["shortfall"] == 1 and r["min"] == 1 and res["industries"][0]["gap_types"]["M2"] == 1, "M2 类型一个都没有：缺口 1")
    c["database"] = 1
    res = C.profile_collect(_write_manifest(tmp / "c5b", ind, c).parent)
    ok(res["ok"], "M2 类型 1 个：通过")
    # 6. M3+ 与画像外的类型不要求，但列在 extra_types
    c = dict(full)
    c["asn"] = 2
    c["wifi"] = 1
    c["remote_access_id"] = 4        # finance-bank 画像里没有
    res = C.profile_collect(_write_manifest(tmp / "c6", ind, c).parent)
    ok(res["ok"], "画像外与 M3+ 的类型不要求")
    ok(res["industries"][0]["extra_types"] == {"asn": 2, "wifi": 1, "remote_access_id": 4},
       "画像外已埋设的类型列在 extra_types：%s" % res["industries"][0]["extra_types"])
    ok(all(r["type"] != "asn" for r in res["industries"][0]["rows"]), "M3+ 类型不在 finance-bank 的应覆盖行里")
    # 7. 同一个值重复埋设：默认只提示，--min-distinct 2 时不算覆盖
    c = dict(full)
    c["service"] = 5
    root = _write_manifest(tmp / "c7", ind, c, same_value={"service"}).parent
    res = C.profile_collect(root)
    r = _row(res, ind, "service")
    ok(res["ok"] and r["count"] == 5 and r["distinct"] == 1 and r["ok"], "默认只数个数：5 条同一个值的 service 算达标")
    ok(res["industries"][0]["single_value_types"] == ["service"], "埋设值全是同一个值的类型列在 single_value_types：%s"
       % res["industries"][0]["single_value_types"])
    ok("提示：这些类型的埋设值全是同一个值：service" in C.render_profile_text(res), "文本报告里有提示")
    res = C.profile_collect(root, None, 2)
    r = _row(res, ind, "service")
    ok(not res["ok"] and r["shortfall"] == 1 and not r["ok"] and res["industries"][0]["gap_types"]["M1"] == 1,
       "min_distinct=2：5 条但都是同一个值的 M1 类型缺 1 个不同的值")
    c = dict(full)
    c["person"] = 4
    res = C.profile_collect(_write_manifest(tmp / "c7b", ind, c, same_value={"person"}).parent, None, 2)
    ok(_row(res, ind, "person")["shortfall"] == 1, "min_distinct=2：核心类型同样要求 2 个不同的值")
    c = dict(full)
    c["database"] = 3
    res = C.profile_collect(_write_manifest(tmp / "c7c", ind, c, same_value={"database"}).parent, None, 2)
    ok(_row(res, ind, "database")["ok"] and "database" not in res["industries"][0]["single_value_types"],
       "min_distinct=2：下限为 1 的 M2 类型不要求不同值，也不提示")
    res = C.profile_collect(root, None, 3)
    ok(_row(res, ind, "service")["shortfall"] == 2, "min_distinct=3：同一个值的 service 缺 2 个不同的值")
    # 8. 没有画像的行业：只检查核心类型
    root = tmp / "c8"
    _write_manifest(root, "no-such-industry", {t: 3 for t in CORE_ENTITY_TYPES}, dir_name="x")
    res = C.profile_collect(root)
    i = res["industries"][0]
    ok(not i["has_profile"] and i["ok"] and len(i["rows"]) == 22, "没有画像的行业：只有 22 个核心行，核心达标即通过")
    ok("没有行业画像" in C.render_profile_text(res), "没有画像的行业在报告里注明")
    # 9. 目录里同一个行业名出现两次：用目录名区分，画像仍按行业名取
    root = tmp / "c9"
    _write_manifest(root, ind, full, dir_name="finance-bank")
    _write_manifest(root, ind, full, dir_name="finance-bank-rerun")
    res = C.profile_collect(root)
    ok([i["industry"] for i in res["industries"]] == ["finance-bank", "finance-bank-rerun"]
       and all(i["profile_industry"] == ind and i["ok"] for i in res["industries"]), "同名行业目录：按目录名区分，仍用该行业的画像")
    # 10. 个别 manifest 读不出来
    root = tmp / "c10"
    _write_manifest(root, ind, full)
    bad = root / "energy"
    bad.mkdir()
    (bad / CONV["manifest_name"]).write_text("{坏的 json", encoding="utf-8")
    res = C.profile_collect(root)
    ok(not res["ok"] and len(res["errors"]) == 1 and len(res["industries"]) == 1, "有 manifest 读不出来：ok 为 False 并列出错误")
    # 11. 画像不串行业：manufacturing 没有 App 类型
    prof_m = {r["type"] for r in C.profile_required("manufacturing")}
    ok("mobile_app" not in prof_m and "service" in prof_m, "manufacturing 的画像里没有 mobile_app，有 service")


def _check_cli(ok, tmp: Path) -> None:
    ind = "finance-bank"
    good = tmp / "cli-good"
    _write_manifest(good, ind, _meets(ind))
    code, out, _ = _cli([str(good), "--profile"])
    ok(code == 0 and "结果：达标" in out and "全部达标" in out, "达标：退出码 0，输出“结果：达标”")
    c = _meets(ind)
    del c["service"]
    c["web_path"] = 1
    badroot = tmp / "cli-bad"
    _write_manifest(badroot, ind, c)
    code, out, _ = _cli([str(badroot), "--profile"])
    ok(code == 1 and "未达标" in out and "service" in out and "web_path" in out, "有缺口：退出码 1，缺口表里有 service 与 web_path")
    ok("还需 5 个埋设值" in out, "缺口表的合计：service 3 + web_path 2 = 5（%s）" % [l for l in out.splitlines() if "还需" in l][:1])
    ok("domain" not in out and "person" not in out, "默认只列缺口，不列已达标的核心类型")
    code, out, _ = _cli([str(badroot), "--profile", "--all"])
    ok(code == 1 and "domain" in out and "达标" in out and "缺口" in out, "--all 列出全部类型与状态")
    code, out, _ = _cli([str(badroot), "--profile", "--markdown"])
    ok(code == 1 and "# 行业画像覆盖检查" in out and "| `service` | M1 | 3 | 0 | 0 | 0 | 3 |" in out
       and "| `web_path` | M1 | 3 | 1 | 1 | 1 | 2 |" in out, "--markdown：汇总与明细表")
    code, out, _ = _cli([str(badroot), "--profile", "--json"])
    data = json.loads(out)
    ok(code == 1 and data["ok"] is False and data["gap_value_total"] == 5 and data["min"]["M1"] == 3
       and data["industries"][0]["gap_types"]["M1"] == 2, "--json：可解析，字段正确")
    code, out, _ = _cli([str(badroot), "--profile", "--csv"])
    lines = [l for l in out.splitlines() if l]
    ok(code == 1 and lines[0].startswith("industry,type,group,phase,min,count") and len(lines) == 1 + len(
        C.profile_required(ind)), "--csv：每个应覆盖类型一行（%d 行）" % (len(lines) - 1))
    outfile = tmp / "out.md"
    code, out, _ = _cli([str(badroot), "--profile", "--markdown", "--out", str(outfile)])
    ok(code == 1 and outfile.is_file() and "行业画像覆盖检查" in outfile.read_text(encoding="utf-8") and not out.strip(),
       "--out：写文件、不打印")
    code, out, _ = _cli([str(badroot), "--profile", "--min-m1", "1"])
    ok(code == 1 and "还需 1 个埋设值" in out and "web_path" not in out, "--min-m1 1：web_path 达标，只剩 service 缺 1 个")
    code, out, _ = _cli([str(badroot), "--profile", "--min-m1", "0"])
    ok(code == 0, "--min-m1 0：M1 类型不再要求，达标")
    dup = tmp / "cli-dup"
    c = _meets(ind)
    c["app_id"] = 4
    _write_manifest(dup, ind, c, same_value={"app_id"})
    code, out, _ = _cli([str(dup), "--profile"])
    ok(code == 0 and "提示：这些类型的埋设值全是同一个值：app_id" in out, "默认：同一个值的 app_id 达标，只有提示")
    code, out, _ = _cli([str(dup), "--profile", "--min-distinct", "2"])
    ok(code == 1 and "app_id" in out and "至少 2 个不同的值" in out, "--min-distinct 2：同一个值的 app_id 不再达标")
    code, out, _ = _cli([str(good), "--profile", "--min-core", "4"])
    ok(code == 1 and "核心 22 类每类 ≥ 4" in out, "--min-core 4：下限提高后恰好满足的语料不再达标")
    code, out, err = _cli([str(tmp / "不存在"), "--profile"])
    ok(code == 2 and "目录不存在" in err, "目录不存在：退出码 2")
    empty = tmp / "empty"
    empty.mkdir()
    code, out, err = _cli([str(empty), "--profile"])
    ok(code == 2 and "没有找到" in err, "没有行业目录：退出码 2")
    broken = tmp / "cli-broken"
    _write_manifest(broken, ind, _meets(ind))
    (broken / "energy").mkdir()
    (broken / "energy" / CONV["manifest_name"]).write_text("not json", encoding="utf-8")
    code, out, _ = _cli([str(broken), "--profile"])
    ok(code == 2 and "manifest 无法读取" in out, "只有 manifest 读不出来、没有缺口：退出码 2")
    # 单个行业目录也能传
    code, out, _ = _cli([str(good / ind), "--profile"])
    ok(code == 0, "直接传单个行业目录")
    # 不带 --profile 时行为不变：仍然是覆盖矩阵，退出码 0
    code, out, _ = _cli([str(badroot)])
    ok(code == 0 and "行业 × 附录 B 格式" in out and "行业画像覆盖检查" not in out, "不带 --profile：仍是附录 B 覆盖矩阵")


def _check_samples(ok, tmp: Path, verbose: bool) -> None:
    """六个新样例模块生成的语料满足 finance-bank 画像里全部新类型的下限。"""
    from fmtkit import selftest as S
    from . import _nt
    out = tmp / "gen" / S.SAFE_NAME
    S._clean(out)                                          # noqa: SLF001
    root = out / "corpus" / S.INDUSTRY
    res = S.generate(root, list(_nt.NEW_MODULES))
    ok(all(r["ok"] for r in res.values()), "六个新样例模块生成成功 %s" % {m: r["error"] for m, r in res.items() if not r["ok"]})
    pres = C.profile_collect(root)
    ind = pres["industries"][0]
    new_gaps = [r for r in ind["rows"] if r["group"] != "core" and not r["ok"]]
    ok(ind["profile_industry"] == "finance-bank" and not new_gaps,
       "自测样例满足 finance-bank 画像的全部新类型下限：缺口 %s" % [(r["type"], r["count"], r["min"]) for r in new_gaps])
    if verbose:
        for r in ind["rows"]:
            if r["group"] != "core":
                print("  %-18s %-3s 下限 %d 现有 %2d 个 / %d 个文件" % (r["type"], r["group"], r["min"], r["count"], r["files"]))
        core_gaps = [r["type"] for r in ind["rows"] if r["group"] == "core" and not r["ok"]]
        print("  六个样例模块未覆盖的核心类型（行业语料另行覆盖）：%s" % (core_gaps or "无"))


def _run(verbose: bool, samples: bool) -> int:
    fails: List[str] = []
    passed = 0

    def ok(cond: bool, what: str) -> None:
        nonlocal passed
        if cond:
            passed += 1
        else:
            fails.append(what)
            print("FAIL " + what)

    tmp = Path(tempfile.mkdtemp(prefix="fmtkit-coverage-"))
    try:
        _check_required(ok)
        _check_collect(ok, tmp)
        _check_cli(ok, tmp)
        if samples:
            _check_samples(ok, tmp, verbose)
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    print()
    print("coverage_check：%d 项通过，%d 项失败 → %s" % (passed, len(fails), "全部通过" if not fails else "有失败"))
    return 1 if fails else 0


def main(argv=None) -> int:
    argv = list(sys.argv[1:] if argv is None else argv)
    try:
        sys.stdout.reconfigure(encoding="utf-8")  # type: ignore[attr-defined]
    except Exception:  # noqa: BLE001
        pass
    return _run("-v" in argv, "--no-samples" not in argv)


if __name__ == "__main__":
    sys.exit(main())
