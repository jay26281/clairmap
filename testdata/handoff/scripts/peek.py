"""查看一个语料文件：manifest 条目，以及 fmtkit 独立抽取器从文件里抽出的全部文本（复核与修复时使用）。

用法（在压缩包解开后的根目录，即与 testdata/ 同级的目录运行）：

    python -I scripts/peek.py <行业> "<相对行业目录的路径>" [口令或 -] [最多字符数] [--ref]

--ref  读 reference/corpus/<行业>/（Windows 上生成的参考语料）而不是 testdata/corpus/<行业>/
"""
import json
import pathlib
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "testdata" / "tools"))
try:
    sys.stdout.reconfigure(encoding="utf-8")
except Exception:  # noqa: BLE001
    pass
from fmtkit import extract as X  # noqa: E402

args = [a for a in sys.argv[1:] if a != "--ref"]
use_ref = "--ref" in sys.argv[1:]
if len(args) < 2:
    sys.exit(__doc__)
ind, rel = args[0], args[1].replace("\\", "/")
pw = args[2] if len(args) > 2 and args[2] != "-" else None
limit = int(args[3]) if len(args) > 3 else 8000
root = (ROOT / "reference" / "corpus" / ind) if use_ref else (ROOT / "testdata" / "corpus" / ind)
man = json.loads((root / "manifest.json").read_text(encoding="utf-8"))
entry = next((e for e in man["files"] if e["path"] == rel), None)
print("== %s" % (root / rel))
print("== manifest entry")
print(json.dumps(entry, ensure_ascii=False, indent=1) if entry else "（manifest 里没有这个路径）")
data = (root / rel).read_bytes()
ex = X.extract(data, rel, pw)
print("== extract: kind=%s encrypted=%s decrypted=%s issues=%s unverifiable=%s" % (
    ex.kind, ex.encrypted, ex.decrypted, ex.issues[:3], ex.unverifiable[:3]))
seen, out = set(), []
for t in ex.texts:
    t = t.strip()
    if t and t not in seen:
        seen.add(t)
        out.append(t)
text = "\n---\n".join(out)
print(text[:limit])
if len(text) > limit:
    print("…（共 %d 字符，已截断；加第 4 个参数放宽）" % len(text))
