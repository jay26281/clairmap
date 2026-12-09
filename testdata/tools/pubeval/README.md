# pubeval：公开语料的转换与评测

把**仓库外**的五类公开语料转换成 `cargo xtask eval-extract` 能读的语料目录，用来对内置规则包做独立评测：

1. `pii-bench-zh`：中文 PII 检测基准（正式文体 5,000 条 + 口语聊天 3,000 条，逐条带字符级实体标注）；
2. Kingfisher、Nosey Parker 两套开源秘密扫描器的规则 YAML（每条规则可带 `examples` 与 `negative_examples`）；
3. Loghub 的真实系统日志（只作阴性集：不应命中秘密类型与中国 PII 类型）；
4. ai4privacy openpii 的中文子集（26,272 条合成文本，字符级标注；从英文语料机器翻译而来，见下面的限制）；
5. Samsung CredData（开源项目里疑似凭据的行，人工标注 T / F / X；凭据值已由官方脚本混淆）。

**数据本身不在仓库里**。本目录只放转换脚本与说明；输出一律写到工作树的 `target/pubeval/` 下（`target/` 不进仓库）。

## 来源、许可与文件名

| 语料 | 来源 | 许可 | 本机缓存目录里的文件 | SHA-256 |
|---|---|---|---|---|
| PII Bench ZH | https://huggingface.co/datasets/wan9yu/pii-bench-zh | Apache-2.0（完全合成） | `pii-bench-zh/pii_bench_zh.jsonl` | `bcaa54909fd69c6737b8e442c4d740ce1bf5b95b7d4af70b2f2692010e1ff7a5` |
| | | | `pii-bench-zh/pii_bench_zh_chat.jsonl` | `4ddacd78dfac49b723032de5e1c29c432a44049245e03a8ea960c86bbf3b765c` |
| Kingfisher 规则 | https://github.com/mongodb/kingfisher | Apache-2.0 | `rule-samples/kingfisher/crates/kingfisher-rules/{data,generated/rules}/*.yml`（7 个文件；按“相对路径 + 文件 SHA-256”排序后再取 SHA-256 的树摘要） | `0c39ed0193dfbb7d223d97795f59fb83fba46ae6040c733ea8d36d24dde18ad5` |
| Nosey Parker 规则 | https://github.com/praetorian-inc/noseyparker | Apache-2.0 | `rule-samples/noseyparker/crates/noseyparker/data/default/builtin/rules/*.yml`（87 个文件；树摘要同上） | `529e46f0fc96d411adeb1ced178fdcafe8fa0ffb7435e06a4c6d1515293553d7` |
| openpii 中文子集 | https://huggingface.co/datasets/ai4privacy/openpii-1.5m（`zh.jsonl`） | CC-BY-4.0（合成数据） | `openpii-zh/zh.jsonl` | `3eb918f54c2af3c1db9ea3de3469745a764da6873739a5a3da4e8177f38c1437` |
| Samsung CredData | https://github.com/Samsung/CredData（提交 79d882f；用仓库里的 `download_data.py` 生成，**不要在存放不可信数据的目录之外运行它**） | 数据集框架 Apache-2.0；各文件沿用原项目的许可（目录里的 `LICENSE`） | `creddata/LICENSE` | `3ddf9be5c28fe27dad143a5dc76eea25222ad1dd68934a047064e56ed2fa40c5` |
| | | | `creddata/README.md` | `2b2d04c61dc8f35be2ae04031f0f07032ccae9735a1edbc081dbd7939231f905` |
| | | | `creddata/meta/*.csv`（337 个文件；树摘要） | `d2492d2d6c3d8bdb7e1a00e4c4b0830c4279e25daca0ad7343959ebfb9430777` |
| | | | `creddata/data/`（11,565 个文件；树摘要） | `8ae15c0c036645de942e51c62484f7e1036a70a96d5fd723498ac7c20c03caf2` |
| Loghub | https://github.com/logpai/loghub | **仅限研究与学术用途** | `loghub/SSH.tar.gz` | `296610a35773f58b7c295e5407fc5ccdf48beb3c544fc14a6309addf904a2712` |
| | | | `loghub/Linux.tar.gz` | `7e1f820d8d45ae086032e515d9ce8d079a102a9b37dcff5b41a8e60b1f857820` |
| | | | `loghub/Apache.tar.gz` | `f2cb5014453c8a0f71596838e1639a2131ff6d360839ad280409f621a6cac452` |
| | | | `loghub/OpenStack.tar.gz` | `87c98c5ed03262e05cdb7a6f3717033df76d88fda0f7d2db23bd9fa4200f1879` |
| | | | `loghub/Hadoop.zip` | `79e63c6521e90ae164754a29d13e04e0c6c5e782490a7fe1e2b124f4f5737ced` |

- 树摘要：每个文件按（相对路径, 文件 SHA-256）排序，逐个把“相对路径、空字符、SHA-256、换行”接起来，再取 SHA-256。
- 公开语料的数据一律**不入库**，只提交转换脚本；评测在本机跑，输出留在 `target/pubeval/`。
- CredData 的文件是从公开仓库抓来的源代码，凭据值已混淆但其余内容原样：**当不可信数据对待**，只当文本读，
  不执行其中任何脚本；Python 一律用 `-I`。
- Loghub 含真实 IP 与主机名：**只在本机使用**。不要提交、不要贴进报告、不要把输出目录复制到别处。
- 脚本里没有本机路径：缓存目录用 `--input` 传入。

## 运行

转换脚本只用 Python 标准库与已装的 PyYAML。读外部数据时用 `-I`（隔离模式），输出到工作树的 `target/pubeval/`：

```sh
# 自测（不需要外部数据，几秒）
python3 -I testdata/tools/pubeval/selftest.py

# 1) pii-bench-zh：生成四个语料目录（正式 / 聊天 × dev / holdout）
python3 -I testdata/tools/pubeval/pii_bench.py \
  --input <本机缓存目录>/pii-bench-zh --out target/pubeval

# 2) 规则样例：四个语料目录（两个来源 × dev / holdout）
python3 -I testdata/tools/pubeval/rule_samples.py \
  --input <本机缓存目录>/rule-samples --out target/pubeval

# 3) Loghub：五个阴性语料目录；超过 4 MiB 的日志在换行处切分
python3 -I testdata/tools/pubeval/loghub.py \
  --input <本机缓存目录>/loghub --out target/pubeval

# 4) openpii 中文子集：dev / holdout 两个语料目录；打印各标签里符合大陆格式的比例
python3 -I testdata/tools/pubeval/openpii_zh.py \
  --input <本机缓存目录>/openpii-zh --out target/pubeval

# 5) CredData：dev / holdout 两个语料目录；超过 4 MiB 的文件不收
python3 -I testdata/tools/pubeval/creddata.py \
  --input <本机缓存目录>/creddata --out target/pubeval
```

评测（worker 用生产形态的静态 musl 可执行文件）：

```sh
cargo xtask eval-extract --corpus target/pubeval/<语料目录> --no-ocr --types \
  --worker target/x86_64-unknown-linux-musl/release/clairmap-worker \
  --out target/pubeval/<语料目录>.md
```

排查误报用 `--dump-mentions <文件>`（可加 `--dump-types credential,phone,…` 只写这些类型）：每条提及的类型、规则、所在文件、
块种类、原文与文本片段。它和 `--dump-misses` 一样含语料里的值，只能写到 `target/` 下；**只在 dev 语料上看**明细，
holdout 只看汇总数字。

## 转换规则

### pii-bench-zh（`pii_bench.py`）

- **固定分半**：`sha256(样本 id)` 最后一个字节为偶数 → `dev`，奇数 → `holdout`。四个输出目录互为独立语料：
  `pii-bench-zh-formal-{dev,holdout}`、`pii-bench-zh-chat-{dev,holdout}`。
- **拼文件**：每 50 条样本一个 `.txt`：正式文体一条一段（空行分隔），聊天一条一行，让引擎看到正常大小的文档。
- **类型映射**：`phone → phone`、`id_number → id_card`、`bank_card → bank_card`、`email → email`、`person → person`；
  `address → address`、`passport → id_document`、`license_plate → vehicle_id` 列入 manifest 的 `unscored_types`
  （本阶段不抽取：命中不算对得上、也不算误报，埋入不计入召回分母）。
- **银行卡号与 Luhn**：数据集 README 说银行卡号“校验位有效”，实际 1,366 个里只有 140 个通过 Luhn（约 10%，与随机一致）。
  转换时逐个校验：通过的照常进 `planted[]` 计分；不通过的记进 manifest 顶层的 `unscored_values`
  （`{文件: [{type, value}]}`，`eval-extract` 只在“不计分”一节计数，对得上的提及也不算误报）。
  四个语料目录分别是：正式 dev 42 计分 / 410 不计分，正式 holdout 38 / 372，聊天 dev 25 / 207，聊天 holdout 35 / 237。
- manifest 的 `planted[]` 只记类型与原文，不写样本 id。

### 规则样例（`rule_samples.py`）

- **固定分半**：`sha256(规则 id)` 最后一个字节为偶数 → `dev`，奇数 → `holdout`；分半对正例与反例都生效。
- **正例**：`positive/<清洗后的规则 id>.txt`，同一规则的样例之间空一行。
  - 期望值取对方正则的捕获组（组号从 1 起）：多组时取“秘密值”所在组（`SECRET_GROUP` 表，未登记时取最后一个非空组）；
    JWT 只捕获第一段时扩到完整的点分令牌。
  - 无法编译或取不出捕获组时，退而写“宽松期望”（manifest 的 `loose` 字段）：该类型任一提及只要原文是该样例行的一部分
    就算命中（`eval-extract` 按“宽松命中”单独计数）。当前这批数据全部能编译、都能取到捕获组，宽松期望为 0 条。
- **反例**：`negative/<清洗后的规则 id>.txt`，manifest 的 `planted` 为空；那里的任何秘密类型提及都算误报。
  对方规则的“反例”只保证**这条规则**不该命中，可能是另一条规则的正例；转换时把“整行是别的规则的正例、或包含一条
  较长正例”的行剔除，避免把跨规则正例算成我们的误报。
- **类型映射**：按 `docs/specs/ontology.md` 判断；本阶段没有规则、也不打算在本阶段抽取的类型
  （`app_id`、`object_bucket`、`cloud_resource`、`webhook`、`public_key`、`cloud_account`、`account`）列入 `unscored_types`，
  其余映射到 `access_key`、`credential`、`private_key`、`connection_string`、`password_hash`、`domain`。
- 文件名里的 `/` 等字符替换为 `_`；极端情况下追加规则 id 的哈希前 8 位避免重名。

### Loghub（`loghub.py`）

- 安全解包：只接受普通文件，拒绝绝对路径、`..` 与符号链接；成员名统一分隔符并只保留安全字符。
- 每个日志文件按原样放入 `loghub-<名字>/<名字>/`；超过 `--limit-mib`（缺省 4 MiB）的在换行处切分，每份不超过上限。
- manifest 的 `files` 为空：所有提及都是误报（`eval-extract` 的“阴性集”一节按类型给提及数与每 10 KB 提及数）。

### openpii 中文子集（`openpii_zh.py`）

- **固定分半**：`sha256(uid)` 最后一个字节为偶数 → `dev`，奇数 → `holdout`。每 50 条样本一个 `.txt`，一条一段。
  两个语料目录：`openpii-zh-dev`（13,175 条）、`openpii-zh-holdout`（13,097 条）。
- **区间核对**：`start` / `end` 是字符下标，转换时逐个核对 `source_text[start:end] == value`，对不上就停下（错误里只有行号与标签）。
- **类型映射**（表在脚本的 `LABEL_MAP` 里，逐项有理由）：计分的是 `phone`、`id_card`、`bank_card`、`email`、`ip`、`url`、`credential`；
  `person`（姓与名分开标注，规则抽完整姓名）、`address`、`organization`、`id_document`、`member_no`、`account`、
  `financial_account` 映射到本体类型并列入 `unscored_types`；日期、年龄、称谓、邮编等本体里没有对应类型的标签不埋。
- **大陆格式**：子集是机器翻译的合成数据，不符合大陆格式的值记进 `unscored_values`，不计分。合计（dev 与 holdout 相加）的比例：
  - 手机号 10,565 个里只有 **206 个（1.9%）** 是大陆写法（去掉空格与横线后是 `1[3-9]` 开头 11 位或 `0` 开头 10–12 位，
    分组是大陆的分组）。其余绝大多数是英文语料里的号码：`1[3-9]` 开头的 11 位数字里也多用点、括号分隔或按 3-3-4、3-4-4 分组。
  - 身份证号 7,023 个里 **0 个**是大陆格式：全部是 10 个字母（驾照号一类的值被标成了身份证）。
  - 银行卡号 5,645 个里 **577 个（10.2%）** 满足 Luhn（与 pii-bench-zh 一样，其余是随机数字）。
  - 邮箱 13,360 个里 **2,520 个（18.9%）** 本地部分是 ASCII：其余的本地部分被机器翻译翻成了汉字（EAI 写法，现实的中文资料里几乎没有）。
  - IPv4 只有 2 个、网址 16 个、口令 3 个，样本太少，数字不作结论。
  所以 openpii 上能看的只有邮箱、银行卡与一小部分座机号；手机号（大陆手机）与身份证在这个子集上没有可用的样本。

### CredData（`creddata.py`）

- **按仓库固定分半**：`sha256(RepoName)` 最后一个字节为偶数 → `dev`，奇数 → `holdout`，同一仓库不跨两边。
  337 个仓库里 dev 157 个、holdout 180 个，文件数因此不均：dev 4,574 个、holdout 6,456 个有标注的文件。
- **只收有标注的文件**（至少一行 T / F / X），原样复制、保留扩展名，按“仓库 + 文件 ID”找文件（目录结构已被数据集打乱，`FilePath` 不可靠）。
  超过 4 MiB 的 62 个文件不收（里面有 2,798 行标注，约占 4%）。
- **埋入值**：`GroundTruth = T` 且 `ValueStart` / `ValueEnd` 是区间、类别能映射的行，值按区间从该行取（字符下标，右端不含）。
  多行的值只有私钥类埋第一行（`-----BEGIN …` 头行；评测对私钥按“提及原文包含埋入值”判）。
  1,003 行 T 没有区间、124 行的区间不是整数、77 行是多行的非私钥（JWK、同处多个凭据），这些 T 行没有埋入值，但仍算已标阳性的行。
- **类别映射**（脚本的 `CATEGORY_MAP`，逐项有理由）：口令、令牌、密钥、授权头、JWT 等 → `credential`；云 AK ID 与第三方 API Key →
  `access_key`；PEM / PuTTY / NKEY 私钥 → `private_key`；JWK → `public_key`；微信 App ID → `app_id`；S3 桶 → `object_bucket`；
  Firebase 域名 → `domain`。随机数、盐、PASERK、成对或多行的凭据映射不到本体（`UNMAPPED`），不埋。
  `Category` 按 `:` 拆开后取第一个成分作为 `planted[].label`，评测按它报召回。
- **按行的标注**（manifest 顶层的 `labeled_lines`）：T 行进 `true`，F 行进 `false`，X 行进 `unknown`；同一行既有 T 又有 F / X 时按 T 算。
  CredData 自己说明**没标注的行不保证是阴性**，所以精确率只按提及落在哪类行上算：落在 F 行的是误报，落在 T 行而没对上埋入值的不算误报、
  也不算对上，落在 X 行与未标注行上的只计数。有按行标注的文件不进阴性集。
- 数据集的 README 把 F 与 X 都算作 False；这里把 X（测试值、示例、占位符）单列，不把落在它上面的提及算误报——
  内置规则的示例值标记就是为这类值准备的。

## 评测口径与已知问题

- `eval-extract` 的扩展由本轨道加在 `xtask/src/eval_extract.rs`：
  - manifest 顶层的 `unscored_types`：不计分类型只统计、不参与召回与精确率；
  - manifest 顶层的 `unscored_values`：不计分的单个埋入值（不满足 Luhn 的银行卡号），埋入不计入召回分母，
    与它对得上的提及不计入精确率；
  - 阴性集：manifest 没有埋入值的文件，按类型给提及数与每 10 KB 提及数（不计分类型不算误报）；
  - manifest 顶层的 `loose`：宽松期望，单独计数；
  - manifest 顶层的 `labeled_lines`：按行的标注（CredData）。没对上埋入值的提及按所在的行归类：落在 `false` 行上的是误报，
    落在 `true` 行上的进精确率的分母（按行口径算对上），落在 `unknown` 与未标注行上的只计数；报告另有一节给两种口径的精确率；
  - manifest 里 `planted[].label`：埋入值的标注类别，给了时报“按标注类别”的召回。
  缺省行为不变：`testdata/corpus` 上没有这些字段、也没有阴性文件时，报告与 `--check` 结果与以前一致。
- 内置规则的 `luhn` 校验不放宽：pii-bench-zh 里不满足 Luhn 的银行卡号因此不计分（见上），
  满足 Luhn 的那 140 个才参与召回。
- 身份证号的分组写法（6-8-4 或 6-4-4-4，分隔符是单个空格或横线）由 `id.id-card-18-grouped` 识别，
  `canonical_id_card` 去掉数字之间的 ASCII 空格与横线后再校验；别的分隔符（点、下划线、全角横线）仍然不算。
- 规则样例是 `.txt`：worker 的文本种类只产出 `paragraph` 块，键值匹配器（`KeyValue`）只对配置类文档产出的
  `key_value` 块生效，因此 `cred.config-*` 这类规则在规则样例上不会触发；同理，少数依赖键值块的服务样例计入漏检。
- 阴性集里的“误报”包含对方规则反例中真实形态的秘密（它们只是不是该规则的正例），数量不宜当作精确率绝对值看。
