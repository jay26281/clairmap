# 测试数据交接包：第二轮修复 + 新实体类型补充（2026-11-30）

本包**取代**之前单独发出的 `testdata-entity-bundle.zip`：那份包里的补充需求已更新后放进本包，旧包不要再用。

本包是**一个任务，分两段做，最后一次交付**（2026-11-30 起两段合并，不再分两次交付、两次验收）：

1. **第一段：第二轮修复**。读 `testdata-fix-round2.md`，处理 `round2/findings/` 里 12 个行业共 121 条 findings：其中**必修 24 条**（影响解析或评测，必须修），其余 97 条可选（只影响真实感，可以不修）。起点是本包的 `testdata/generators/` 与 `reference/corpus/`。这一段自己验收通过后（该文件第 6 节），把修好后的 `testdata/corpus/` 复制一份，作为第二段的基线。
2. **第二段：新实体类型补充**。读 `testdata-entity-addendum.md`，在第一段修好后的语料上**只做加法**。
3. **一次交付** `testdata-entity-result.zip`（格式见 `testdata-entity-addendum.md` 第 12 节）：两段改动后的生成脚本，以及两段各自的报告（第一段在上一轮行业报告末尾追加两节，见 `testdata-fix-round2.md` 第 7 节；第二段写 `testdata/reports/entity/`）。我方用 `scripts/accept_round2.py` 一次验收两段。

两段共用本包的工具包 `testdata/tools/`，不要修改；遇到工具包缺陷，在脚本里绕开并在报告里写明。所有命令在本包解开后的根目录运行（与 `testdata/` 同级），跑 fmtkit 的命令先 `cd testdata/tools`。

| 路径 | 内容 | 段 |
|---|---|---|
| `testdata-fix-round2.md` | 第二轮修复需求 | 一 |
| `testdata-fix-requirements.md` | 第一轮修复需求（第二轮沿用其中第 4、6、7、9 节） | 一 |
| `review-rubric.md` | 复核细则与 major / minor 分级口径 | 一 |
| `round2/findings/<行业>.json`、`.md` | 第二轮清单 | 一 |
| `review/findings/` | 第一轮的 findings（`【续 xxx】` 的原条目；12 个 json，其中 9 个行业另有 .md） | 一 |
| `testdata/generators/` | 第一轮验收通过的 12 个行业生成脚本与 `_lib/`，第一段的起点 | 一、二 |
| `testdata/reports/` | 第一轮的行业报告、`fix-summary.md`、我方复验记录 `verification-2026-11-30.md` | 一 |
| `reference/corpus/<行业>/` | 我方在 Windows 上用本包的工具包与脚本生成、已复验的语料（第一段的基线；只读参考，不要交回） | 一 |
| `testdata-entity-addendum.md` | 新实体类型补充需求 | 二 |
| `docs/` | 实体本体 `ontology.md`、中间表示 `ir.md`、ADR-0030 / 0031、需求清单（打包时的最新版，附录 B 是格式清单） | 二 |
| `testdata/tools/` | fmtkit 工具包（README、源码、自测） | 一、二 |
| `testdata/README.md` | 虚构数据规则、manifest 格式、风险口径、62 个实体类型 | 一、二 |
| `scripts/` | `peek.py`、`hash_corpus.py`、`corpus_diff.py`、`xindustry.py`、`check_findings.py`、`residue_scan.py`（工具包默认值残留扫描，只作参考）与 `residue_selftest.py`、`accept_round2.py`（我方验收脚本，两段一起验，交付前可自查） | 一、二 |
