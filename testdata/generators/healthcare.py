#!/usr/bin/env python3
"""临澜市中心医院（healthcare）测试语料生成脚本。

    python testdata/generators/healthcare.py            # 清空并重建 testdata/corpus/healthcare/ 与 manifest.json
    python testdata/generators/healthcare.py --only D1,X2   # 开发调试：只生成指定 key（跳过数量自检）

单位画像见 healthcare/profile.py，文件计划见 healthcare/plan.py，各格式的生成代码见 healthcare/g_*.py。
只用 Python 标准库与 testdata/tools/fmtkit；每个文件一个种子 random.Random("healthcare/<相对路径>")，
时间全部写死，两次运行逐字节一致。慢运算缓存（fmtkit.keycache）放在系统临时目录。
"""
from __future__ import annotations

import os
import shutil
import sys
import tempfile
import time
from pathlib import Path

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
TOOLS = HERE.parent / "tools"
CORPUS = HERE.parent / "corpus" / "healthcare"
for p in (str(TOOLS), str(HERE)):
    if p not in sys.path:
        sys.path.insert(0, p)
os.environ.setdefault("FMTKIT_CACHE", str(Path(tempfile.gettempdir()) / "fmtkit-cache-healthcare"))


def main(argv=None) -> int:
    argv = list(sys.argv[1:] if argv is None else argv)
    only = None
    if "--only" in argv:
        only = set(argv[argv.index("--only") + 1].split(","))
    try:
        sys.stdout.reconfigure(encoding="utf-8")  # type: ignore[attr-defined]
    except Exception:  # noqa: BLE001
        pass

    from healthcare import checks, common, plan
    from healthcare import (g_text, g_config, g_logs, g_source, g_office, g_slides, g_sheet, g_legacy, g_pdf, g_images,  # noqa: F401
                            g_mail, g_archive, g_ops, g_crypto)

    # 每次运行先清空并重建行业目录（删除前核对路径）
    if CORPUS.exists():
        if not CORPUS.resolve().as_posix().endswith("testdata/corpus/healthcare"):
            raise SystemExit("拒绝删除：%s 不是 testdata/corpus/healthcare" % CORPUS)
        shutil.rmtree(CORPUS)
    CORPUS.mkdir(parents=True)

    c = common.Ctx(CORPUS)
    missing = [f.key for f in plan.PLAN if f.key not in common.REG]
    if missing and only is None:
        raise SystemExit("以下计划项没有生成函数：%s" % ", ".join(missing))
    t0 = time.time()
    for f in plan.PLAN:
        if only is not None and f.key not in only:
            continue
        if f.key not in common.REG:
            continue
        t = time.time()
        common.REG[f.key](c)
        if f.key not in c.done:
            raise SystemExit("%s（%s）的生成函数没有登记文件" % (f.key, f.path))
        dt = time.time() - t
        if dt > 5:
            print("  [%5.1fs] %s" % (dt, f.path))
    changed = c.m.mark_password_reuse()
    c.m.gaps_from_matrix()
    c.m.write()
    print("生成 %d 个文件，用时 %.1f 秒；mark_password_reuse 补充 %d 个文件。" % (len(c.done), time.time() - t0,
                                                                         len(changed)))
    if changed:
        print("  补 password_reuse：" + "、".join(changed))
    if only is None:
        ok = checks.selfcheck(c, CORPUS)
        if not ok:
            return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())
