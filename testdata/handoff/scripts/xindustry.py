"""Cross-industry duplication scan over generated corpora.

1. Sentences: extract each file's text with fmtkit.extract, split into sentences, keep those with >= 12 CJK chars,
   normalise (drop digits, latin letters, org names / short names, punctuation and spaces) and report normalised
   sentences that occur in more than one industry.
2. Scenarios: difflib ratio of manifest scenarios between industries (after removing org names); report pairs > 0.6.
Usage (from the unpacked bundle root, i.e. next to testdata/):
    python -I scripts/xindustry.py testdata/tools testdata/corpus <ind1,ind2,...> <out.json>
Prints the top hits; the full lists go to <out.json> ("shared_sentences", "similar_scenarios").
"""
import collections
import difflib
import json
import pathlib
import re
import sys

try:
    sys.stdout.reconfigure(encoding="utf-8")
except Exception:  # noqa: BLE001 - 旧版本或非文本流
    pass

if len(sys.argv) != 5:
    sys.exit(__doc__)
tools, corpus_root = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2])
inds = sys.argv[3].split(",")
out = pathlib.Path(sys.argv[4])
sys.path.insert(0, str(tools))
from fmtkit import conventions as C, extract as X  # noqa: E402

CJK = re.compile(r"[一-鿿]")
SPLIT = re.compile(r"[。！？；\n\r]|(?<=[，、])\s")
names = set()
for ind in inds:
    o = C.INDUSTRIES[ind]
    names |= {o["full_name"], o["short_name"]}


def norm(s: str) -> str:
    for n in sorted(names, key=len, reverse=True):
        s = s.replace(n, "")
    s = re.sub(r"[0-9A-Za-z_\-./:@#%+=*&\\|]+", "", s)
    return re.sub(r"[\s，、：:；;（）()《》“”\"'\[\]【】·…—-]+", "", s)


sent_where = collections.defaultdict(set)
scen = {}
garbage = re.compile(r"(.)\1{5,}")          # runs like 瀀瀀瀀瀀 from binary scans are not prose


def prose(s: str) -> bool:
    """Real Chinese prose: >= 95% of its CJK chars are in GB2312 (binary misreads hit rare characters)."""
    cjk = CJK.findall(s)
    ok = 0
    for ch in cjk:
        try:
            ch.encode("gb2312")
            ok += 1
        except UnicodeEncodeError:
            pass
    return cjk and ok >= 0.95 * len(cjk)
for ind in inds:
    root = corpus_root / ind
    m = json.loads((root / "manifest.json").read_text(encoding="utf-8"))
    for e in m["files"]:
        scen[(ind, e["path"])] = norm(e.get("scenario", ""))
        p = root / e["path"]
        try:
            ex = X.extract(p.read_bytes(), e["path"])
        except Exception:  # noqa: BLE001
            continue
        seen = set()
        for t in ex.texts:
            for s in SPLIT.split(t):
                if len(CJK.findall(s)) < 12 or garbage.search(s) or not prose(s):
                    continue
                k = norm(s)
                if len(k) >= 10 and k not in seen:
                    seen.add(k)
                    sent_where[k].add((ind, e["path"], s.strip()[:80]))
dups = []
for k, where in sent_where.items():
    ind_set = {w[0] for w in where}
    if len(ind_set) > 1:
        dups.append({"industries": sorted(ind_set), "n": len(where), "example": sorted(where)[:4]})
dups.sort(key=lambda d: (-len(d["industries"]), -d["n"]))
by_ind = collections.defaultdict(list)
for (ind, path), s in scen.items():
    by_ind[ind].append((path, s))
pairs = []
for i, a in enumerate(inds):
    for b in inds[i + 1:]:
        for pa, sa in by_ind[a]:
            for pb, sb in by_ind[b]:
                if sa and sb and abs(len(sa) - len(sb)) < 40:
                    r = difflib.SequenceMatcher(None, sa, sb).ratio()
                    if r > 0.6:
                        pairs.append({"a": "%s/%s" % (a, pa), "b": "%s/%s" % (b, pb), "ratio": round(r, 2)})
pairs.sort(key=lambda d: -d["ratio"])
out.write_text(json.dumps({"shared_sentences": dups, "similar_scenarios": pairs}, ensure_ascii=False, indent=1),
               encoding="utf-8")
print("normalised CJK sentences: %d; shared across industries: %d; scenario pairs > 0.6: %d"
      % (len(sent_where), len(dups), len(pairs)))
for d in dups[:25]:
    print("  [%s] x%d  %s" % (",".join(d["industries"]), d["n"], " || ".join("%s:%s" % (w[0], w[2]) for w in d["example"][:2])))
for p in pairs[:15]:
    print("  scenario %.2f  %s  <->  %s" % (p["ratio"], p["a"], p["b"]))
