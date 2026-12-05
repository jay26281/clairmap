"""Corpus：一个行业语料目录的生成上下文（与业务内容无关）。

用法（行业脚本顶部）：

    import sys
    from pathlib import Path
    HERE = Path(__file__).resolve().parent
    sys.path.insert(0, str(HERE.parent / "tools"))
    sys.path.insert(0, str(HERE))
    from _lib.corpus import Corpus

    c = Corpus("energy", __file__)          # 清空并重建 testdata/corpus/energy/
    rng = c.rng("docs/方案.docx")            # random.Random("energy/docs/方案.docx")
    c.add("docs/方案.docx", art, fmt="docx", scenario="……", planted=[...], risks=[...], features=[...])
    sys.exit(c.finish())                     # 口令复用标记、gaps、manifest、数量下限检查

约束（testdata/generators/README.md 第 1 节、需求第 3 节）：
- 输出目录基于 __file__，删除前核对路径以 testdata/corpus/<行业> 结尾；
- 一个文件一个种子 random.Random("<行业>/<相对路径>")；
- 文件路径对 Windows 合法（字符、保留名、结尾空格/点、大小写重名、长度 ≤ 120）；
- add 一律 check=True；场景描述在同一行业内不得重复；
- 加密文件的口令必须作为 credential 埋设在另一个文件里，note 写“用于打开 <路径>”。
"""
from __future__ import annotations

import random
import shutil
import sys
from pathlib import Path
from typing import Dict, Iterable, List, Optional, Sequence

_BAD_CHARS = set('<>:"\\|?*')
_RESERVED = ({"CON", "PRN", "AUX", "NUL"} | {"COM%d" % i for i in range(1, 10)}
             | {"LPT%d" % i for i in range(1, 10)})
MAX_REL_LEN = 120


def winpath_problems(rel: str) -> List[str]:
    """返回相对路径在 Windows 上不合法的原因列表（空列表表示合法）。"""
    out = []
    if len(rel) > MAX_REL_LEN:
        out.append("路径长度 %d > %d" % (len(rel), MAX_REL_LEN))
    for part in rel.split("/"):
        if not part:
            out.append("空路径段")
            continue
        bad = sorted({ch for ch in part if ch in _BAD_CHARS or ord(ch) < 32})
        if bad:
            out.append("%r 含非法字符 %r" % (part, "".join(bad)))
        if part.endswith((" ", ".")):
            out.append("%r 以空格或点结尾" % part)
        if part.split(".")[0].upper() in _RESERVED:
            out.append("%r 是 Windows 保留名" % part)
    return out


class Corpus:
    def __init__(self, industry: str, script_file: str):
        here = Path(script_file).resolve().parent              # testdata/generators
        self.industry = industry
        self.testdata = here.parent
        self.tools = self.testdata / "tools"
        if str(self.tools) not in sys.path:
            sys.path.insert(0, str(self.tools))
        from fmtkit.manifest import Manifest                      # noqa: E402（需先加 sys.path）
        self.root = (self.testdata / "corpus" / industry).resolve()
        tail = self.root.parts[-3:]
        if tail != ("testdata", "corpus", industry):
            raise SystemExit("拒绝清空 %s：路径不以 testdata/corpus/%s 结尾" % (self.root, industry))
        if self.root.exists():
            shutil.rmtree(str(self.root))
        self.root.mkdir(parents=True)
        self.man = Manifest(industry, root=self.root)
        self.tags: Dict[str, set] = {}
        self.passwords: Dict[str, str] = {}
        self._scenarios: Dict[str, str] = {}
        self._lower_paths: Dict[str, str] = {}

    # ------------------------------------------------------------------ 种子
    def rng(self, rel: str) -> random.Random:
        """一个文件一个种子：random.Random("<行业>/<相对路径>")。"""
        return random.Random("%s/%s" % (self.industry, rel))

    # ------------------------------------------------------------------ 登记
    def add(self, rel: str, art, *, fmt: str, scenario: str, planted: Sequence[dict] = (),
            risks: Iterable[str] = (), features: Iterable[str] = (), password: Optional[str] = None,
            ocr_text: Optional[Sequence[str]] = None, tags: Iterable[str] = ()) -> dict:
        probs = winpath_problems(rel)
        if probs:
            raise ValueError("%s：Windows 路径不合法：%s" % (rel, "；".join(probs)))
        low = rel.lower()
        if low in self._lower_paths:
            raise ValueError("%s 与 %s 只差大小写（或重复）" % (rel, self._lower_paths[low]))
        self._lower_paths[low] = rel
        sc = scenario.strip()
        if len(sc) < 12:
            raise ValueError("%s：scenario 太短，写清楚谁、为什么、什么时候" % rel)
        if sc in self._scenarios:
            raise ValueError("%s 的场景与 %s 重复" % (rel, self._scenarios[sc]))
        self._scenarios[sc] = rel
        e = self.man.add(rel, art, format=fmt, scenario=sc, features=list(features), planted=list(planted),
                         risks=list(risks), ocr_text=list(ocr_text) if ocr_text else None, check=True,
                         password=password)
        self.tags[rel] = set(tags)
        if password is not None:
            self.passwords[rel] = password
        return e

    # ------------------------------------------------------------------ 收尾
    def _check_password_notes(self) -> List[str]:
        """每个加密文件的口令都要作为 credential 埋设在另一个文件里，note 含“用于打开 <路径>”。"""
        bad = []
        files = self.man.files
        for rel in sorted(self.passwords):
            pw = self.passwords[rel]
            ok = False
            for e in files:
                if e["path"] == rel:
                    continue
                for p in e["planted"]:
                    if p.get("type") == "credential" and p.get("value") == pw and \
                            ("用于打开 " + rel) in (p.get("note") or ""):
                        ok = True
            if not ok:
                bad.append("%s 的口令没有以 credential（note“用于打开 %s”）埋设在其他文件里" % (rel, rel))
        return bad

    def finish(self, quota: bool = True) -> int:
        """补 password_reuse、登记 gaps、写 manifest，并按 README 第 2、3 节检查下限。返回退出码。"""
        self.man.mark_password_reuse()
        self.man.gaps_from_matrix()
        self.man.write()
        problems = self._check_password_notes()
        if quota:
            from . import quota as Q
            res = Q.check(self.root, self.tags, self.passwords)
            print(Q.render(res))
            problems += res["failures"]
        print("%s：%d 个文件，manifest 已写入 %s" % (self.industry, len(self.man.files), self.root / "manifest.json"))
        if problems:
            print("未满足的要求 %d 项：" % len(problems))
            for p in problems:
                print("  - " + p)
            return 1
        print("数量与篇幅下限：全部满足")
        return 0
