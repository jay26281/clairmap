"""检查复核结果文件 review/findings/<行业>.json 的结构，并核对其中的路径确实在该行业的 manifest 里。

用法（在压缩包解开后的根目录运行）：

    python -I scripts/check_findings.py review/findings/<行业>.json [--corpus testdata/corpus/<行业>]

默认从文件名推出行业，到 testdata/corpus/<行业>/manifest.json 核对路径（先运行生成脚本）。有问题时退出码为 1。
"""
import argparse
import collections
import json
import pathlib
import re
import sys

try:
    sys.stdout.reconfigure(encoding="utf-8")
except Exception:  # noqa: BLE001 - 旧版本或非文本流
    pass

SEV = ("blocker", "major", "minor")
FIELDS = ("id", "severity", "file", "issue", "evidence", "fix")


def main() -> int:
    ap = argparse.ArgumentParser(description="检查 findings 文件")
    ap.add_argument("findings")
    ap.add_argument("--corpus", default=None)
    a = ap.parse_args()
    fp = pathlib.Path(a.findings)
    ind = fp.stem
    root = pathlib.Path(__file__).resolve().parent.parent
    corpus = pathlib.Path(a.corpus) if a.corpus else root / "testdata" / "corpus" / ind
    probs = []
    try:
        d = json.loads(fp.read_text(encoding="utf-8"))
    except Exception as e:  # noqa: BLE001
        print("读不了 %s：%s" % (fp, e))
        return 1
    for k in ("industry", "sampled", "verdict", "summary", "findings"):
        if k not in d:
            probs.append("缺少顶层字段 %s" % k)
    if d.get("verdict") not in ("pass", "needs_fix"):
        probs.append("verdict 只能是 pass / needs_fix")
    if not str(d.get("industry", "")).startswith(ind):
        probs.append("industry 应以行业代码 %s 开头" % ind)
    paths = set()
    mf = corpus / "manifest.json"
    if mf.is_file():
        paths = {e["path"] for e in json.loads(mf.read_text(encoding="utf-8")).get("files", [])}
    else:
        probs.append("找不到 %s（先运行生成脚本，或用 --corpus 指定）" % mf)
    warns = []
    prefix = "testdata/corpus/%s/" % ind
    others = ("energy", "insurance", "securities", "manufacturing", "internet", "media", "civil-aviation", "education",
              "telecom", "finance-bank", "government", "healthcare")

    by_len = sorted(paths, key=len, reverse=True)
    skip = ("（", "(", "testdata/", "generators/", "duet/", "reports/", "review/", "scripts/")

    def match(s: str):
        """s 以哪个 manifest 路径开头（允许路径后面跟括号说明，文件名本身也可能含全角括号）。"""
        s = s.strip()
        if s.startswith(prefix):
            s = s[len(prefix):]
        return next((p for p in by_len if s.startswith(p)), None)

    def candidates(text: str):
        """从 file 字段里切出候选路径：按 ；/; 分段，去掉 testdata/corpus/<行业>/ 前缀。"""
        for piece in re.split(r"[；;]\s*", text):
            piece = piece.strip()
            if piece.startswith(prefix):
                piece = piece[len(prefix):]
            if piece:
                yield piece

    sampled = [str(s) for s in (d.get("sampled") or [])]
    own = set()
    for s in sampled:
        m = match(s)
        if m:
            own.add(m)
        elif s.startswith(skip) or s.split("/", 1)[0] in others:
            continue                       # 说明、对照用的其他行业文件或脚本：不计数，也不算错
        elif paths:
            probs.append("sampled 里的 %s 不在 manifest 中（对照别的行业的文件请写成 <行业>/<路径>）" % s)
    if len(own) < 60:
        probs.append("sampled 里本行业的文件只有 %d 个，至少 60 个" % len(own))
    ids = collections.Counter()
    sev = collections.Counter()
    for i, f in enumerate(d.get("findings") or []):
        for k in FIELDS:
            if not str(f.get(k, "")).strip():
                probs.append("第 %d 条 finding 缺少 %s" % (i + 1, k))
        ids[f.get("id")] += 1
        if f.get("severity") not in SEV:
            probs.append("第 %d 条 severity 不合法：%r" % (i + 1, f.get("severity")))
        sev[f.get("severity")] += 1
        if not re.fullmatch(re.escape(ind) + r"-\d{2,3}", str(f.get("id", ""))):
            probs.append("第 %d 条 id 应写成 %s-01 这样：%r" % (i + 1, ind, f.get("id")))
        cands = list(candidates(str(f.get("file", ""))))
        hit = [c for c in cands if match(c)]
        meta = [c for c in cands if c.startswith(("manifest", "全行业", "多个文件") + skip)]
        if paths and not hit and not meta:
            probs.append("第 %d 条 file 里没有一个能在 manifest 中找到的路径：%s" % (i + 1, f.get("file")))
        for c in cands:
            if paths and not match(c) and c not in meta and c.split("/", 1)[0] not in others:
                warns.append("第 %d 条 file 中的 %s 不在 manifest 中（如是说明文字可忽略）" % (i + 1, c))
    for k, n in ids.items():
        if n > 1:
            probs.append("id %s 重复 %d 次" % (k, n))
    for p in probs:
        print("问题：" + p)
    for w in warns:
        print("提示：" + w)
    print("%s：抽查本行业文件 %d 个；blocker %d、major %d、minor %d；问题 %d 个，提示 %d 个。%s" % (
        fp.name, len(own), sev["blocker"], sev["major"], sev["minor"], len(probs), len(warns),
        "通过" if not probs else "有问题"))
    return 1 if probs else 0


if __name__ == "__main__":
    sys.exit(main())
