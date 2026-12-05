"""比较"补充任务前后"的行业语料：已有文件逐字节不变、已有标注逐字段不变，只多出预期的新增。

补充任务（testdata-entity-addendum.md）要求在已验收的语料上只做加法。动手前把 testdata/corpus/<行业> 整个目录复制一份
（例如 baseline/<行业>），改完重新生成后用本脚本比较。

用法（在压缩包解开后的根目录，即与 testdata/ 同级的目录运行；只用标准库）：

    python -I scripts/corpus_diff.py <补充前的行业目录> <补充后的行业目录> [--allow <相对路径> ...] [--json <输出.json>]

输出：
  - 错误：补充前有、补充后没有的文件；路径相同但字节不同的文件；已有文件在 manifest 里的条目有任何变化
    （包括埋设值、风险、特征的增减）；manifest 顶层的 industry、organization、generator、gaps 变化；
  - 新增：新增的文件（路径、格式、体积）、新增文件与新增埋设值按实体类型的统计、新增文件里没带风险的反例个数；
  - --allow：把某个已有文件的变化记为"已说明"（例如新文件复用了旧文件的口令，使旧文件被补上 password_reuse）。
    被允许的变化仍然列出，不算错误；必须在交付报告的"偏离说明"里逐条写明原因。
有错误时退出码为 1，两个目录读不出来为 2。
"""
import argparse
import collections
import hashlib
import json
import pathlib
import sys

try:
    sys.stdout.reconfigure(encoding="utf-8")
except Exception:  # noqa: BLE001 - 旧版本或非文本流
    pass

MANIFEST = "manifest.json"
TOP_KEYS = ("industry", "organization", "generator", "gaps")


def _listing(root: pathlib.Path) -> dict:
    out = {}
    for p in sorted(root.rglob("*")):
        if p.is_file() and p.relative_to(root).as_posix() != MANIFEST:
            out[p.relative_to(root).as_posix()] = (hashlib.sha256(p.read_bytes()).hexdigest(), p.stat().st_size)
    return out


def _load(root: pathlib.Path) -> dict:
    return json.loads((root / MANIFEST).read_text(encoding="utf-8-sig"))


def _canon(x) -> str:
    return json.dumps(x, ensure_ascii=False, sort_keys=True)


def _entry_diff(a: dict, b: dict) -> list:
    """两个 manifest 条目的差异，每项一句话。"""
    out = []
    for k in sorted(set(a) | set(b)):
        if _canon(a.get(k)) == _canon(b.get(k)):
            continue
        if k == "planted":
            pa = collections.Counter(_canon(x) for x in a.get("planted") or [])
            pb = collections.Counter(_canon(x) for x in b.get("planted") or [])
            gone, new = pa - pb, pb - pa
            out.append("planted：删除 %d 条、新增 %d 条" % (sum(gone.values()), sum(new.values())))
        elif k in ("risks", "features"):
            sa, sb = set(a.get(k) or []), set(b.get(k) or [])
            if sa == sb:
                out.append("%s：内容相同，但顺序或重复项变了" % k)
            else:
                out.append("%s：去掉 %s，加上 %s" % (k, sorted(sa - sb) or "无", sorted(sb - sa) or "无"))
        else:
            out.append("%s 变了" % k)
    return out


def main() -> int:
    ap = argparse.ArgumentParser(description="比较补充任务前后的行业语料")
    ap.add_argument("before", help="补充前的行业目录（含 manifest.json）")
    ap.add_argument("after", help="补充后的行业目录（含 manifest.json）")
    ap.add_argument("--allow", action="append", default=[], metavar="相对路径", help="已说明的已有文件变化，可重复")
    ap.add_argument("--json", default=None, metavar="输出.json", help="把结果写成 JSON")
    a = ap.parse_args()
    b_dir, a_dir = pathlib.Path(a.before), pathlib.Path(a.after)
    try:
        b_man, a_man = _load(b_dir), _load(a_dir)
    except (OSError, ValueError) as e:
        print("读不出 manifest：%s" % e, file=sys.stderr)
        return 2
    allow = {x.replace("\\", "/") for x in a.allow}
    b_files, a_files = _listing(b_dir), _listing(a_dir)
    errors, allowed = [], []

    def problem(path: str, msg: str) -> None:
        (allowed if path in allow else errors).append("%s：%s" % (path, msg))

    for k in TOP_KEYS:
        if _canon(b_man.get(k)) != _canon(a_man.get(k)):
            errors.append("manifest 顶层 %s 变了" % k)
    for p in sorted(b_files):
        if p not in a_files:
            problem(p, "补充前有、补充后没有（不得删除已有文件）")
        elif b_files[p][0] != a_files[p][0]:
            problem(p, "字节变了（已有文件必须逐字节不变）")
    b_ent = {e["path"]: e for e in b_man.get("files", []) if isinstance(e, dict)}
    a_ent = {e["path"]: e for e in a_man.get("files", []) if isinstance(e, dict)}
    for p in sorted(b_ent):
        if p not in a_ent:
            problem(p, "manifest 里的条目被删除")
        else:
            for d in _entry_diff(b_ent[p], a_ent[p]):
                problem(p, "manifest 条目变了：" + d)
    added = sorted(p for p in a_files if p not in b_files)
    added_ent = sorted(p for p in a_ent if p not in b_ent)
    for p in added:
        if p not in a_ent:
            errors.append("%s：新增文件没有登记到 manifest" % p)
    for p in added_ent:
        if p not in a_files:
            errors.append("%s：manifest 登记了新增文件，目录里没有这个文件" % p)

    by_type = collections.Counter()
    type_files = collections.defaultdict(set)
    grades = collections.Counter()
    no_risk = 0
    for p in added_ent:
        e = a_ent[p]
        if not e.get("risks"):
            no_risk += 1
        for x in e.get("planted") or []:
            t = str(x.get("type"))
            by_type[t] += 1
            type_files[t].add(p)
            grades[x.get("fictional_grade") or "未写"] += 1
    size = sum(a_files[p][1] for p in added)
    print("补充前 %d 个文件 / 补充后 %d 个文件；新增 %d 个文件（%.1f KB），manifest 新增 %d 条" % (
        len(b_files), len(a_files), len(added), size / 1024, len(added_ent)))
    print("新增文件里没带风险标签的（含反例）：%d 个" % no_risk)
    if added:
        print("\n新增文件：")
        for p in added:
            e = a_ent.get(p, {})
            print("  %-70s %-10s %8.1f KB  埋设 %d 个 风险 %s" % (
                p, e.get("format", "?"), a_files[p][1] / 1024, len(e.get("planted") or []), ",".join(e.get("risks") or []) or "无"))
    if by_type:
        print("\n新增埋设值按实体类型（个 / 文件数）：")
        for t, n in sorted(by_type.items(), key=lambda kv: (-kv[1], kv[0])):
            print("  %-20s %4d / %d" % (t, n, len(type_files[t])))
        print("  fictional_grade 分布：%s" % dict(sorted(grades.items())))
    if allowed:
        print("\n已说明的已有文件变化（%d 条，需在报告的偏离说明里写明原因）：" % len(allowed))
        for m in allowed:
            print("  - " + m)
    if errors:
        print("\n错误（%d 条）：" % len(errors))
        for m in errors[:200]:
            print("  - " + m)
        if len(errors) > 200:
            print("  ……另有 %d 条" % (len(errors) - 200))
    print("\n结果：%s" % (("只有预期的新增" + ("（另有 %d 处已说明的变化）" % len(allowed) if allowed else ""))
                       if not errors else "有 %d 处不符合“只做加法”" % len(errors)))
    if a.json:
        pathlib.Path(a.json).write_text(json.dumps({
            "before_files": len(b_files), "after_files": len(a_files), "added_files": added,
            "added_planted_by_type": dict(by_type), "added_files_without_risks": no_risk,
            "allowed": allowed, "errors": errors}, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    return 1 if errors else 0


if __name__ == "__main__":
    sys.exit(main())
