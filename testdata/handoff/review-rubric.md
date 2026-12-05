# 测试语料复核细则

9 个 duet 行业的复核（结果在 `review/findings/<行业>.json`）就是按这份细则做的。
本轮由你对 `finance-bank`、`government`、`healthcare` 三个本地行业做同样的复核，**先复核、后修改**：先把复核结果写成 findings 文件，再按第 4 节动手修。

## 1. 复核对象

| 行业 | 虚构单位与业务 |
|---|---|
| finance-bank | 澜川商业银行（城商行：核心账务、柜面、网银、信贷、反洗钱、支付清算、ATM） |
| government | 临澜市政务服务和数据管理局（一网通办、数据共享交换、电子证照、12345 热线、政务云、公文） |
| healthcare | 临澜市中心医院（HIS、EMR、LIS、PACS、医保前置、互联网医院；病历与检验内容要有基本的医学合理性） |

每个行业的材料：

- 语料：先运行 `python testdata/generators/<行业>.py` 重新生成 `testdata/corpus/<行业>/`。
  压缩包里的 `reference/corpus/<行业>/` 是在 Windows 上生成的同一批语料，图片里的中文是真实字形。在 Linux 上生成时，图片中文会画成方块，看图请用这份参考语料。
- 生成脚本：`testdata/generators/<行业>.py` 和 `testdata/generators/<行业>/`。
- 作者报告：`testdata/reports/<行业>.md`。
- 自动扫描到的跨行业相似项：`review/cross-industry-evidence.json` 里该行业的 `shared`（相同句子）和 `similar`（相似场景）。

这些语料都已在 Windows 上通过了机器检查：validate --strict 0 错误、两次生成逐字节一致、windows_check 失败 0、winpath_check 0 问题、coverage 100 项 / 7 种风险。
不过它们是按**旧版**风险规则通过的。按现行规则，government 的 p12 用了 `external_reference_honeytoken`，会报错（见需求文档第 3 节）。
复核要找的是机器查不出来的问题：内容是否真实，标注是否准确，有没有走捷径。

判断标准：

- `testdata/generators/README.md` 第 3 节（内容要求）；
- `testdata/README.md`：manifest 字段含义、22 个实体类型、28 个特征代码，以及 7 个风险代码和它们的"判定口径"。

风险标签按以下口径判断：

- `external_reference_honeytoken`：只用于打开时会访问外部的文件，即含远程模板、外链图片、UNC 路径、PDF URI 或启动动作、跟踪像素的文件。只出现主机名、域名或 URL 文本的不算。
- `bulk_pii_exposure`：只用于含至少 10 人份个人标识（手机号、身份证号、银行卡号、邮箱）的文件。人员名单类大表格也可以：声明 `large_table`，并埋设 ≥ 3 个个人信息值。
- `plaintext_credential`：文件里能直接读到凭据。口令保护的 p12 和加密文档本身不算。
- 不涉及 7 种风险的文件，`risks` 可以为空。不得为凑数贴不相符的标签。

## 2. 怎么看文件

- 任意文件：

  ```bash
  python -I scripts/peek.py <行业> "<相对路径>" [口令或 -] [最多字符数]
  ```

  会打印该文件的 manifest 条目，以及工具包独立抽取器从文件里抽出的全部文本。Office、PDF、邮件、压缩包成员都能看。
  加密文件要把口令作为第 3 个参数。口令在另一个文件里，对应 planted 的 note 写着"用于打开 <路径>"。
  加 `--ref` 会改为读 `reference/corpus/`。
- 图片：先用 peek 看 manifest 和 `ocr_text`，再直接打开 `reference/corpus/<行业>/` 下的图片，确认中文正常、埋设值在图上看得见。
- 文本类文件也可以直接打开。文件清单在 manifest.json 的 `files` 里。

## 3. 抽查范围与检查项

每个行业**至少抽查 60 个文件**。各类最少数量：

| 类别 | 最少 |
|---|---|
| docx / docm | 3 |
| xlsx / xlsm | 3 |
| pptx | 1 |
| pdf | 3 |
| 图片（要看图） | 5 |
| 邮件 eml / msg | 3 |
| 结构化配置 | 4 |
| 日志 | 2 |
| 源代码 | 3 |
| 网络设备配置 | 1 |
| 运维连接配置 | 2 |
| 密钥证书 | 1 |
| 开发工具导出 | 1 |
| 远程工具会话 | 1 |
| 压缩包（看成员内容） | 2 |

9 个 duet 行业每个抽查了 87 到 102 个文件。优先挑 scenario 复杂、特征多的文件。

逐个文件检查以下五项：

1. **真实感**：
   - 像不像这家单位真实会产生的资料？
   - 行业术语、业务流程、时间线、人名与部门是否合理？
   - 有没有空泛套话、占位文字、前后矛盾？
   - 日志和表格是不是少数几种句式循环加随机数凑出来的？
2. **标注准确**：
   - 每个 planted 值在文件（或图片）里确实存在，`where` 描述的位置对得上。
   - `type` 用对了：口令用 credential，哈希用 password_hash，host / ip / domain / url 区分清楚，人名用 person，单位用 organization 等。
   - `features` 声明的结构真实存在：hidden_text 真是隐藏文字，comment 真是批注，revision 真是修订，multi_row_header 真是多行表头。
   - `risks` 符合第 1 节的口径：password_reuse 的口令确实也出现在别的文件里。
3. **一致性**：
   - 同一单位、人员、主机、账号、口令在不同文件里一致。同一家公司不能有多个统一社会信用代码或收款账号。
   - 人员岗位与通讯录一致。
   - 时间线前后一致。
4. **走捷径**：
   - 同一行业内是否复用同一段文字或同一模板？
   - 是否像是把别的行业（`testdata/corpus/` 或 `reference/corpus/` 下其他目录）的文件换了名字？
5. **跨行业相似项**：`review/cross-industry-evidence.json` 里列出的每一条都要打开两边对比，判断是"同一种文件格式自然相似"还是"照抄换名"。

## 4. 输出：findings 文件

每个行业写一个 `review/findings/<行业>.json`（UTF-8），结构与 9 个 duet 行业的 findings 相同，另加 `id`：

```json
{
  "industry": "healthcare（临澜市中心医院）",
  "sampled": ["实际打开看过的文件路径", "..."],
  "verdict": "pass 或 needs_fix",
  "summary": "总体评价，中文 3 到 6 句",
  "findings": [
    {
      "id": "healthcare-01",
      "severity": "blocker | major | minor",
      "file": "相对行业目录的路径（多个文件用 ；分隔）",
      "issue": "问题",
      "evidence": "引用原文或指出具体位置",
      "fix": "修改建议"
    }
  ]
}
```

severity 的含义：

| severity | 含义 |
|---|---|
| blocker | 标注与文件不符（评测的标准答案错了）或文件损坏 |
| major | 明显不真实、占位文字、照抄换名、同一段文字多处复用、实体前后矛盾 |
| minor | 小瑕疵 |

要求：

- 每条 finding 写清文件路径、问题、证据和修改建议。
- 没有问题就如实写没有，不要凑数；有问题也不要放过。
- `python -I scripts/check_findings.py review/findings/<行业>.json` 用来检查结构，并核对 `sampled` 与 `file` 里的路径都在 manifest 中。
- findings 文件写完后**不再修改**：修复情况记在该行业报告的"修复记录"一节，不改 findings。
