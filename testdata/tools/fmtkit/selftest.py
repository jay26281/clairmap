"""全模块自测：python -m fmtkit.selftest [--out DIR] [--only 模块,...] [--no-determinism] [--json]

流程：
1. 清空输出目录（安全检查：目录名必须是 fmtkit-selftest），按 testdata/ 的布局创建
   out/corpus/finance-bank/（虚构单位：澜川商业银行）与 out/generators/finance-bank.py（生成脚本占位，
   供 validate 检查 manifest.generator）。
2. 用 random.Random(固定种子) 依次导入 fmtkit._selftest 下除 *_check 外的每个模块并调用 run(mb, rng)；
   某模块导入失败或抛异常记为失败但继续其他模块。
3. 把支持矩阵中"不支持"的格式登记到 gaps，写 manifest，函数调用 validate.validate_dir 严格校验
   （含覆盖要求：支持矩阵中每个已支持格式至少一个文件、主要格式多个场景）。
4. 确定性检查：同一种子再生成到 out/"selftest-rerun"，逐文件比较 sha256；
   7z、依赖 PowerShell / 外部工具的产物允许不一致（列出但不算失败）。
5. validate 通过、没有模块失败、确定性检查无意外差异时退出 0。
"""
from __future__ import annotations

import argparse
import hashlib
import importlib
import json
import pkgutil
import random
import shutil
import sys
import tempfile
import time
import traceback
from pathlib import Path
from typing import Dict, List, Optional

from .manifest import ManifestBuilder

SEED = 20240520
INDUSTRY = "finance-bank"
GENERATOR_STUB = '''"""finance-bank 行业生成脚本（fmtkit 自测占位）。

本文件由 python -m fmtkit.selftest 写出，仅用于让 manifest.generator 指向一个存在的脚本。
重新生成自测样本：python -m fmtkit.selftest --out <目录>/fmtkit-selftest
"""
import sys

from fmtkit.selftest import main

if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
'''
WIN_DEFAULT = r"C:\Users\llm\AppData\Local\Temp\claude\deb09a7c0b6969d2\a23d4f3f-5ffe-4d56-a2fe-efd5cca20b06\scratchpad\fmtkit-selftest"
SAFE_NAME = "fmtkit-selftest"
# 允许不确定的产物：依赖外部工具（tar.exe/bsdtar、PowerShell GDI+、openssl、ssh-keygen）或本身含随机盐的格式。
# rar 由纯 Python 的 archive.rar_store 写出，必须确定，不在此列。
NONDETERMINISTIC_OK_EXT = (".7z",)


def default_out() -> Path:
    w = Path(WIN_DEFAULT)
    try:
        if sys.platform.startswith("win") and w.parent.is_dir():
            return w
    except OSError:
        pass
    return Path(tempfile.gettempdir()) / SAFE_NAME


def _clean(out: Path) -> None:
    if out.name != SAFE_NAME:
        raise SystemExit("拒绝清空 %s：输出目录名必须是 %s" % (out, SAFE_NAME))
    if out.exists():
        shutil.rmtree(out)
    out.mkdir(parents=True)


def list_modules() -> List[str]:
    from . import _selftest
    names = []
    for m in pkgutil.iter_modules(_selftest.__path__):
        if m.name.startswith("_") or m.name.endswith("_check"):
            continue
        names.append(m.name)
    return sorted(names)


def generate(root: Path, modules: List[str], seed: int = SEED) -> Dict[str, dict]:
    """在 root 下生成全部自测样本并写 manifest；返回 {模块: {files, ok, error, seconds}}。"""
    mb = ManifestBuilder(root, industry=INDUSTRY)
    gen = root.parent.parent / "generators" / ("%s.py" % INDUSTRY)
    gen.parent.mkdir(parents=True, exist_ok=True)
    gen.write_text(GENERATOR_STUB, encoding="utf-8")
    res: Dict[str, dict] = {}
    for name in modules:
        rng = random.Random("%d:%s" % (seed, name))
        before = len(mb.doc["files"])
        t0 = time.time()
        r = {"files": 0, "ok": True, "error": None}
        try:
            mod = importlib.import_module("fmtkit._selftest." + name)
            fn = getattr(mod, "run", None)
            if fn is None:
                raise AttributeError("模块没有 run(mb, rng)")
            fn(mb, rng)
        except Exception as e:  # noqa: BLE001
            r["ok"] = False
            r["error"] = "%s: %s" % (type(e).__name__, e)
            r["traceback"] = traceback.format_exc()
        r["files"] = len(mb.doc["files"]) - before
        r["paths"] = [e["path"] for e in mb.doc["files"][before:]]
        r["seconds"] = round(time.time() - t0, 2)
        res[name] = r
    if mb.passwords:
        _password_notice(mb)
    mb.mark_password_reuse()
    mb.gaps_from_matrix()
    mb.write()
    return res


def _password_notice(mb) -> None:
    """把各模块加密样本的打开口令写进一份"口令通知"文本，作为 credential 埋设。

    README 要求加密文件的口令作为 credential 埋设在语料的某个文件中（validate 用全部 credential
    埋设值作候选口令解密）；这也是常见的真实场景：加密附件与口令分开发送，但口令明文存放。
    """
    from . import textfmt as T
    from .manifest import planted
    by_pw: Dict[str, List[str]] = {}
    for p, pw in mb.passwords.items():
        by_pw.setdefault(pw, []).append(p)
    lines = ["澜川银行信息科技部 加密文件口令通知（请阅后删除）", ""]
    pl = []
    for i, (pw, paths) in enumerate(sorted(by_pw.items(), key=lambda x: x[1][0]), 1):
        names = "、".join(p.rsplit("/", 1)[-1] for p in sorted(paths))
        lines.append("%d. %s 的打开口令：%s" % (i, names, pw))
        pl.append(planted("credential", pw, "第 %d 条" % i, "用于打开 %s" % "、".join(sorted(paths)[:4])))
    lines += ["", "如口令失效请联系值班运维。"]
    mb.add("notice/加密文件口令通知.txt", T.write_text("\n".join(lines)), format="txt",
           scenario="运维群转发的加密文件口令通知，口令与加密文件分开发送但以明文保存",
           planted=pl, risks=["plaintext_credential"])


def _hashes(root: Path) -> Dict[str, str]:
    out = {}
    for p in sorted(root.rglob("*")):
        if p.is_file():
            out[p.relative_to(root).as_posix()] = hashlib.sha256(p.read_bytes()).hexdigest()
    return out


def _external_tool_paths(root: Path) -> set:
    """manifest 中标注依赖外部工具的条目（notes / meta 含 PowerShell、tar.exe、openssl、ssh-keygen、external）。"""
    s = set()
    try:
        man = json.loads((root / "manifest.json").read_text(encoding="utf-8"))
    except Exception:  # noqa: BLE001
        return s
    for e in man.get("files", []):
        blob = json.dumps({k: v for k, v in e.items() if k not in ("planted", "title")}, ensure_ascii=False).lower()
        if any(k in blob for k in ("powershell", "tar.exe", "bsdtar", "openssl", "ssh-keygen", "external_tool", "nondeterministic")):
            s.add(e.get("path"))
    return s


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(prog="python -m fmtkit.selftest", description="运行全部格式模块自测并 validate")
    ap.add_argument("--out", help="输出目录（目录名必须是 %s；默认 %s）" % (SAFE_NAME, default_out()))
    ap.add_argument("--only", help="只运行这些模块（逗号分隔）")
    ap.add_argument("--no-determinism", action="store_true", help="跳过二次生成的确定性检查")
    ap.add_argument("--skip-unavailable", action="store_true", help="validate 时把缺外部工具的无法核验降级为警告")
    ap.add_argument("--allow-incomplete", action="store_true", help="覆盖要求不足只报警告（只跑部分模块时自动启用）")
    ap.add_argument("--verbose", action="store_true", help="打印模块异常的完整 traceback 与全部警告")
    a = ap.parse_args(argv)
    try:
        sys.stdout.reconfigure(encoding="utf-8")  # type: ignore[attr-defined]
    except Exception:  # noqa: BLE001
        pass
    out = Path(a.out) if a.out else default_out()
    _clean(out)
    mods = list_modules()
    if a.only:
        want = [m.strip() for m in a.only.split(",") if m.strip()]
        unknown = [m for m in want if m not in mods]
        if unknown:
            print("未知模块：%s（可用：%s）" % (", ".join(unknown), ", ".join(mods)))
            return 2
        mods = want
    print("输出目录：%s" % out)
    print("模块：%s" % ", ".join(mods))
    root = out / "corpus" / INDUSTRY
    res = generate(root, mods)
    from .validate import validate_dir
    rep = validate_dir(root, skip_unavailable=a.skip_unavailable, allow_incomplete=a.allow_incomplete or bool(a.only))
    # 每个模块的问题数
    _module_of = {f: m for m in mods for f in res[m].get("paths", [])}
    per_mod_err: Dict[str, int] = {m: 0 for m in mods}
    per_mod_warn: Dict[str, int] = {m: 0 for m in mods}
    for p in rep.problems:
        m = _module_of.get(p.path, p.path.split("/", 1)[0] if p.path else "")
        if m in per_mod_err:
            if p.severity == "error":
                per_mod_err[m] += 1
            else:
                per_mod_warn[m] += 1
    print()
    print("%-14s %6s %8s %6s %6s  %s" % ("模块", "文件数", "耗时(s)", "错误", "警告", "状态"))
    for m in mods:
        r = res[m]
        st = "生成失败：" + r["error"] if not r["ok"] else ("通过" if per_mod_err[m] == 0 else "validate 未通过")
        print("%-16s %6d %8.2f %6d %6d  %s" % (m, r["files"], r["seconds"], per_mod_err[m], per_mod_warn[m], st))
        if not r["ok"] and a.verbose:
            print(r.get("traceback", ""))
    print()
    print("validate 结果：")
    if a.verbose:
        print(rep.render())
    else:
        for p in rep.errors:
            print(p.line())
        s = rep.summary()
        print("汇总：文件 %d 个，埋设值 %d：已核验 %d（ocr_text %d）；错误 %d，警告 %d。" % (
            s["files"], s["planted_total"], s["planted_verified"], s["planted_verified_by_ocr_text"],
            s["errors"], s["warnings"]))
    det_bad: List[str] = []
    det_ok_diff: List[str] = []
    if not a.no_determinism:
        root2 = out / "rerun" / "corpus" / INDUSTRY
        generate(root2, mods)
        h1, h2 = _hashes(root), _hashes(root2)
        ext_paths = _external_tool_paths(root)
        for k in sorted(set(h1) | set(h2)):
            if h1.get(k) != h2.get(k):
                if k.lower().endswith(NONDETERMINISTIC_OK_EXT) or k in ext_paths:
                    det_ok_diff.append(k)
                else:
                    det_bad.append(k)
        print()
        print("确定性检查：%d 个文件，两次生成不一致 %d 个（其中允许的外部工具/7z 产物 %d 个）" % (
            len(h1), len(det_bad) + len(det_ok_diff), len(det_ok_diff)))
        for k in det_ok_diff:
            print("  [允许] %s" % k)
        for k in det_bad:
            print("  [不一致] %s" % k)
    failed = [m for m in mods if not res[m]["ok"]]
    ok = rep.ok and not failed and not det_bad
    print()
    print("自测%s：模块失败 %d 个%s，validate %s，确定性%s。" % (
        "通过" if ok else "未通过", len(failed), "（%s）" % ", ".join(failed) if failed else "",
        "通过" if rep.ok else "未通过（%d 个错误）" % len(rep.errors),
        "跳过" if a.no_determinism else ("通过" if not det_bad else "未通过（%d 个文件）" % len(det_bad))))
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
