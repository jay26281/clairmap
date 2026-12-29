# 测试数据

按行业生成的**虚构**测试资料，用于解析、抽取与风险规则的评测（ARC-012、PRS-003、EXT-006、GRF-002）。每个文件都附带标注（manifest），写明其中埋设的敏感信息与风险，作为评测的标准答案。

## 目录

```text
testdata/
├─ README.md                 本文件：所有生成任务共同遵守的约定
├─ tools/fmtkit/             格式工具包：只用 Python 标准库与本机工具生成各种格式
├─ tools/README.md           工具包用法与格式支持矩阵
├─ tools/pubeval/            公开语料的转换脚本（数据不入库；见该目录的 README）
├─ generators/README.md      行业生成任务的数量下限、内容要求、验收命令与行业画像
├─ generators/<行业>.py      各行业的生成脚本（固定随机种子，可重复生成）
├─ eval/extract-baseline.json 抽取评测的基线：只有类型、计数与比率（`cargo xtask eval-extract --check` 用）
├─ eval/noise/               抽取评测的噪声集：fmtkit 三个误报反例文件的副本与纯噪声集（每个行业一个目录，含 manifest.json）
└─ corpus/<行业>/            生成的测试文件
   └─ manifest.json          标注：每个文件的场景、特征、埋设的敏感值与风险
```

行业目录名：`finance-bank`、`energy`、`insurance`、`securities`、`government`、`manufacturing`、`internet`、`media`、`civil-aviation`、`education`、`healthcare`、`telecom`。

## 虚构数据规则（必须遵守）

1. **只用虚构的单位与人员**。单位名称用本文件末尾指定的虚构名称；人名、部门、系统名均为虚构；不得出现真实公司、真实人物、真实业务系统的名称。公开软件与硬件的产品名和版本、公开漏洞编号可以用真实值，但不得把真实单位写成客户、供应商或受害方。
2. **每个文件都带测试标记**：在格式允许的位置写入"【测试样本·虚拟数据】"或 `TEST SAMPLE - FICTIONAL DATA`，如页脚、文档属性、注释行、表格末行、图片角落。
3. **域名与地址只用保留范围**：
   - 域名：`*.example`、`example.com / .net / .org`、`*.test`、`*.invalid`（RFC 2606 / 6761）。内网域名与 AD 域名另可用内网保留后缀 `*.internal`、`*.local`、`*.home.arpa`（以及 `*.test`）。
   - 公网 IP：只用文档地址段 `192.0.2.0/24`、`198.51.100.0/24`、`203.0.113.0/24` 与 `2001:db8::/32`；内网 IP 用 `10.0.0.0/8`、`172.16.0.0/12`、`192.168.0.0/16`。
   - 外链、远程模板、UNC 路径都指向上述保留域名或地址，确保永远不会解析到真实服务器。
   - 平台主机映射为 `<平台标签>.example`，如 `mp.weixin.example`、`qyapi.weixin.example`、`oapi.dingtalk.example`、`open.feishu.example`，不写真实平台主机；公共平台域名（`weixin.qq.com` 等）只出现在规则包样例与反例集里，不得作为资产埋设值。
   - 禁止真实应用深链 scheme：`weixin://`、`alipays://`、`mqq://`、`sinaweibo://`、`dingtalk://`、`feishu://`、`snssdk…://`、`taobao://` 等会在设备上唤起真实应用，埋设值（validate 一律拒绝）与正文（validate 警告）都不得出现。自定义深链用虚构单位拼音加 app，如 `lanchuanapp://`、`pengyuapp://`（拼音取自本文末的虚构单位表，`fmtkit.conventions.unit_pinyins()` 派生）；标准协议（http、ftp、ssh、jdbc、smb、rtsp、ldap……）不受此限，主机部分仍须是保留域名或地址。
   - 云厂商公共域名后缀（`aliyuncs.com`、`myqcloud.com`、`amazonaws.com` 等）下的桶名与实例域名是可注册的真实资源，只能写成 `.example` 变体（如 `<桶名>.oss-cn-hangzhou.aliyuncs.com.example`）或 URI / ARN 形式（`oss://…`、`arn:aws:…`）。
4. **号码类取值按真实格式与真实号段生成，校验位有效，可能与真实号码重合，这是允许的（D28，ADR-0031）；测试数据只在开发与评测环境使用，不随产品发布**，也不作为公开样例（需要公开展示时，另选只含保留值与示例值的文件）。身份证号的地区码、出生日期与校验位有效；银行卡号用真实 BIN 并通过 Luhn 校验；手机号用真实号段；统一社会信用代码校验位有效。
   - **新类型同样按真实格式取值**：AppID 与包名、开放平台标识、备案号、漏洞编号、IMEI / IMSI / ICCID、设备序列号、远程控制码、QQ 号与微信号、证件号、账户号、车牌与 VIN、ASN、哈希与指纹等。validate 对这些值只核对格式有效性：长度、字符集、校验位、日期与年份的合理范围、号段格式（如备案号带省份简称与合理年份、公安备案号带真实区划码、IMSI 的 MCC 是真实国家码、IBAN 国家码与长度对应、包名是反向域名且组织段不是已知真实品牌），不要求任何人为标记段。逐类型的规则以 `docs/specs/ontology.md` 2.5 与 `fmtkit.validate.ENTITY_CHECKS` 为准，validate 对 62 个类型逐一检查，没有登记检查器的类型一律拒绝。
   - **来源级别**由 validate 逐值计算，**只作记录，不设门槛**（见下方 manifest 一节的 `fictional_grade`）：**A** 标准或规范保留的值、官方示例值、现场生成的值（文档地址段、`*.example`、RFC 7042 MAC 段、AWS 官方示例值、RFC 5398 文档 ASN、卡组织公开测试卡号、现场生成的密钥与证书）；**B** 结构上无法核发的值；**C** 按真实格式与真实号段随机生成、可能与真实值重合（身份证号、手机号、银行卡号、统一社会信用代码、AppID 与包名、QQ 号、备案号、IMEI 等）；**N** 虚构名称（APP、小程序、公众号、SSID、群名等带虚构单位的拼音或简称，组织、产品、数据库、地址等不与内置真实名黑名单冲突）。
   - **已带标记的值继续接受**：原来为保证不碰撞而用的标记段——年份 2099、`7e57` 标记、IMEI 的 TAC 00、IMSI 的 MCC 001、银行卡 MII 0、身份证区划段 99、`000` 前导的远程控制码与群房间号、`example.<单位拼音>.<应用>` 包名等——格式同样有效，validate 照旧通过并记 B 级（十六进制类的 `7e57` 标记记 C 级）；生成器默认不再产出它们，保留为可选参数 `marked=True` 或 `_b` / `_2099` 后缀的函数（`fmtkit.ids.MARKED_SAMPLERS`）。
   - **仍然保留的约束与号码是否重合无关**：名称一律虚构（第 1 条）；可访问目标只用保留范围、不用真实应用深链（第 3 条）；凭据用官方示例值或现场生成（第 5 条）。官方文档里的示例值（AWS 示例密钥、卡组织测试卡号、微信文档示例 AppID 等）可以用，记 A 级。
   - **旧语料与 D28**：现有 12 个行业语料里的 id_card、phone、bank_card、uscc 本来就是真实区划与号段加随机值、校验位有效的写法（C 级）；D28 决定不收紧，也不重新生成，validate 照旧接受，不产生警告。
5. **凭据全部虚构**：口令、令牌、连接串为随机虚构值。AWS 访问密钥一律使用官方示例值 `AKIAIOSFODNN7EXAMPLE` / `wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY`；其他云厂商的 AK/SK 用格式正确的随机值。私钥、证书一律现场生成，不得复制任何已有密钥。
6. **贴合业务**：内容要像该行业真实单位会产生的资料（制度、台账、配置、日志、报表、邮件、截图……），不得用 lorem ipsum、"测试测试"、"xxx"等占位文字，不同文件之间不得复制粘贴同一段内容。
7. **埋设要有意图**：每个文件都要埋设若干敏感信息，大多数文件刻意制造 GRF-002 的风险场景（明文凭据、口令复用、高权限账号、默认 / 弱口令、批量个人信息、隐藏内容含敏感信息、外链 / 蜜标），全部写进 manifest。风险标签必须与文件内容相符（判定口径见下方风险代码表）；不含这 7 种风险的文件 `risks` 留空，作为评测误报的反例，不得为凑数贴不相符的标签。
8. **可重复**：生成脚本固定随机种子；重复运行得到相同内容（时间戳也要固定）。
9. **体积**：单个文件不超过 2 MB，单个行业目录合计不超过 15 MB。

## manifest.json 格式

```json
{
  "industry": "finance-bank",
  "organization": {
    "full_name": "澜川商业银行股份有限公司",
    "short_name": "澜川银行",
    "english_name": "Lanchuan Commercial Bank Co., Ltd.",
    "uscc": "（虚构、校验位有效的 18 位代码）"
  },
  "generator": "testdata/generators/finance-bank.py",
  "files": [
    {
      "path": "office/2026年核心系统运维交接文档.docx",
      "appendix_b": "Office 新格式",
      "format": "docx",
      "scenario": "核心系统运维外包交接文档，含账号口令表与网络拓扑截图",
      "features": ["comment", "revision", "embedded_image_ocr", "doc_properties"],
      "planted": [
        {
          "type": "credential",
          "value": "Lc#Core2026",
          "where": "第 2 节表格第 3 行",
          "note": "与 vpn/lanchuan-vpn.ovpn 中的口令相同（口令复用）"
        },
        {
          "type": "service",
          "value": "192.0.2.20:8443/tcp",
          "where": "第 4 节端口表第 2 行（主机与端口在两个单元格）",
          "normalized": "192.0.2.20:8443/tcp",
          "parts": ["192.0.2.20", "8443/tcp"],
          "attributes": { "state": "open" },
          "fictional_grade": "A"
        }
      ],
      "risks": ["plaintext_credential", "password_reuse"],
      "ocr_text": ["核心交换机 10.12.0.1", "管理口令：Lc#Core2026"]
    }
  ],
  "gaps": [
    { "format": "xlsb", "reason": "BIFF12 二进制工作簿没有可用的写入器" }
  ]
}
```

- `path`：相对 `corpus/<行业>/` 的路径，可用中文文件名。
- `appendix_b`：对应需求清单附录 B 的类别名称，原样书写。
- `features`：取下表中的代码，可多个。
- `planted[].type`：取 docs/specs/ontology.md 2.2 的 62 个实体类型之一，代码清单同 `fmtkit.conventions.ALL_ENTITY_TYPES`（`cargo xtask ontology` 检查它与 `clairmap-contracts` 的 `EntityType` 一致）。原有 22 个核心类型是 `ip`、`domain`、`url`、`email`、`phone`、`id_card`、`bank_card`、`uscc`、`account`、`credential`、`private_key`、`access_key`、`connection_string`、`password_hash`、`certificate`、`mac`、`cidr`、`host`、`business_system`、`person`、`organization`、`department`（`fmtkit.conventions.CORE_ENTITY_TYPES`）；其余 40 个是新类型（端口服务 `service`、网站目录 `web_path`、APP `mobile_app`、小程序 `mini_program`、公众号 `official_account`、应用标识 `app_id`……）。不在清单里的类型一律报错；清单里的类型都必须有检查器（默认拒绝）。
- `planted[].value`：与文件中出现的文本**完全一致**（OCR 图片中的值同样写原文）。
- `planted[].attributes`：可选。轻量键值，值为字符串、数字或布尔，如 `{"credential_kind": "app_secret"}`、`{"platform": "android"}`，供评测核对类型细分；validate 只检查类型。
- `planted[].fictional_grade`：可选。由检查器计算、只作记录，不设门槛（D28）；写了就必须与计算值一致，不一致算错误，不能虚报。取值 `A` / `B` / `C` / `N`：**A** 标准或规范保留的值、官方示例值、现场生成的值；**B** 结构上无法核发的值（如年份 2099 的备案号、TAC 00 的 IMEI；允许，不要求）；**C** 按真实格式与真实号段生成、可能与真实值重合（身份证号、手机号、银行卡号、统一社会信用代码、AppID 与包名、QQ 号、IMEI 等）；**N** 虚构名称（带虚构单位标记的 APP、小程序、公众号、群名等）。
- `planted[].normalized`：可选。期望规范值。命名空间型规范值（`wechat:wx…`、`android:com.pengyu.yuji`、`qq:…`、`imei:…`、`sha256:…`）与由两个单元格拼成的 `service` 规范值（`192.0.2.20:8443/tcp`）不一定原样出现在文本里；给出时 validate 对规范值做命名空间与格式检查，没有就对 `value` 检查。命名空间前缀见 ontology.md 2.6。
- `planted[].parts`：可选。复合值的各段原文（如表格里分在两个单元格的主机与端口）。validate 逐段核对都在文件文本（或 `ocr_text`）里，此时不再要求 `value` 原样出现。
- `risks`：取下表中的风险代码。
- `password_reuse_exempt`：可选的字符串理由。仅用于明确标注同一台主机的口令，不参与自动 `password_reuse` 标注。
- `ocr_text`：文件中图片（含图片型 PDF 页、文档内嵌截图）上绘制的全部文字，逐行列出，作为 OCR 评测的标准答案；没有图片时省略。
- `gaps`：本行业没能生成的附录 B 格式及原因。

| 特征代码 | 含义 | 特征代码 | 含义 |
|---|---|---|---|
| `hidden_sheet` | 隐藏工作表 | `very_hidden_sheet` | 深度隐藏工作表 |
| `hidden_row` / `hidden_column` | 隐藏行 / 列 | `hidden_slide` | 隐藏幻灯片 |
| `hidden_text` | 隐藏文字 | `comment` | 批注 |
| `revision` | 修订痕迹 | `speaker_notes` | 演讲者备注 |
| `doc_properties` | 文档属性含信息 | `macro_flag` | 宏工程存在 |
| `merged_cells` | 合并单元格 | `multi_row_header` | 多行表头 |
| `embedded_image_ocr` | 内嵌图片含文字 | `image_only_pdf` | 无文本层的 PDF 页 |
| `password_required` | 需要密码才能打开 | `extension_mismatch` | 扩展名与实际格式不符 |
| `nested_archive` | 压缩包嵌套 | `gbk_filename` | 压缩包内 GBK 文件名 |
| `non_utf8_encoding` | GBK / GB18030 / UTF-16 编码 | `key_path_config` | 配置键路径含敏感键 |
| `attachment` | 邮件附件 | `external_template` | 远程模板引用 |
| `external_image` | 外链图片 | `unc_path` | UNC 路径 |
| `pdf_uri_action` / `pdf_launch_action` | PDF 链接 / 启动动作 | `large_table` | 大表格（≥ 500 行） |

| 风险代码 | GRF-002 风险 | 判定口径（validate 按此核对） |
|---|---|---|
| `plaintext_credential` | 明文凭据暴露 | 文件里能直接读到口令、私钥、访问密钥、带口令的连接串或带令牌的机器人 Webhook 地址，并作为 credential / private_key / access_key / connection_string / webhook 埋设；口令保护的 p12、加密文档本身不算 |
| `password_reuse` | 口令复用 | 同一口令作为埋设值出现在 ≥ 2 个文件（`Manifest.mark_password_reuse()` 自动补）；同一台主机的不算 |
| `privileged_account_exposure` | 高权限账号暴露 | 暴露 root、Administrator、sa、sys、DBA、域管理员等高权限账号（及其凭据） |
| `default_or_weak_password` | 默认 / 弱口令 | 口令是厂商默认值或弱口令（admin/admin123、123456、与用户名相同等） |
| `bulk_pii_exposure` | 大量个人信息暴露 | 文件里至少 10 个不同的个人标识（手机号、身份证号、银行卡号、邮箱）；人员名单类大表格可声明 `large_table` 并埋设 ≥ 3 个个人信息值 |
| `sensitive_hidden_content` | 隐藏内容含敏感信息 | 敏感值位于隐藏工作表 / 行 / 列 / 幻灯片 / 文字、批注、修订、备注或文档属性中，并声明对应特征 |
| `external_reference_honeytoken` | 外链 / 蜜标 | 文件含打开时会访问外部的引用：远程模板、外链图片或跟踪像素、UNC 路径、PDF URI / 启动动作（声明对应特征）；只有主机名、域名或 URL 文本不算 |

## 覆盖要求

每个行业都要尽可能覆盖附录 B 的全部格式：凡 `tools/README.md` 支持矩阵中标为"支持"的格式，每个行业至少各生成一个文件，主要格式（docx、xlsx、pptx、pdf、图片、配置、日志、邮件、压缩包）各生成多个不同场景的文件。工具包无法生成的格式，在该行业 manifest 的 `gaps` 字段中列出，并注明原因。

**实体类型的覆盖**：22 个核心类型（`fmtkit.conventions.CORE_ENTITY_TYPES`）每个行业目录至少 3 个埋设值，要求不变。新增的 40 个类型不套用这一条：M1 新类型（`service`、`web_path`、`mobile_app`、`mini_program`、`official_account`、`app_id`、`filing_number`、`public_key`、`social_account`）与 M2 类型按行业画像覆盖（`fmtkit.conventions.PROFILE_ENTITY_TYPES` 列出每个行业应覆盖的新类型），M1 新类型在画像相关的行业每类至少 3 个；M3+ 类型只要求规则单元样例，不要求行业语料覆盖。新类型的行业覆盖由补充需求提出，**补齐前不计入验收**（validate 不据画像报错，只检查已埋设的值是否合规）。

## 校验

在 `testdata/tools` 目录下运行：

```bash
python -m fmtkit.validate ../corpus/<行业> --strict          # 格式完整性 + manifest 校验（交付标准：退出码 0）
python -m fmtkit.coverage ../corpus                          # 各行业 × 附录 B 格式的覆盖矩阵
python -m fmtkit._selftest.entity_check                      # 62 个实体类型的取值检查自测（每类 ≥ 2 个通过、≥ 1 个拒绝，核对来源级别）
python -m fmtkit._selftest.newtypes_check                    # 新类型生成器（默认真实格式与标记形态）与 6 个场景样例的检查
python -m fmtkit._selftest.windows_check ../corpus/<行业>    # 用本机工具交叉验证：7-Zip、openssl、ssh-keygen、certutil、.NET、GDI+、Edge、Windows.Data.Pdf、Jet、RichEdit
```

## 解析评测

`cargo xtask eval-parse --worker <clairmap-worker 路径> [--corpus <目录>] [--out <文件>] [--max-files <N>]` 用构建好的 worker 逐个解析 `corpus/` 里的文件，按格式汇总成功 / partial / failed / unsupported、块数与编码核对结果（ADR-0035 D58；PRS-003、PRS-012 的登记依据）。

**期望不另设文件**：`manifest.json` 的既有标注就是期望，规则固定如下，评测报告里的“观察”与“标注不符”都按它算：

- `files[].features` 含 `non_utf8_encoding` 的文件在被解析（`done.status = ok`）时，`ir-head.format.encoding` 必须不是 UTF-8（`gb18030` / `utf-16le` / `utf-16be` 之一）；改派（本切片没有该族解析器）或字符串兜底时无法核对，单列“观察”；
- `files[].features` 含 `extension_mismatch` 的文件在被解析时，`ir-head.format.extension_mismatch` 必须为真；改派时无法核对，单列“观察”；
- `files[].format` 是文本 / 配置 / 表格格式（本切片能解析的族）却被改派给别的魔数族：算“标注不符”。

标注错了的**资料不改**（项目约定：资料够测试用即可），只进报告；报告里还有“带质量标记的文件”（`partial_failure`、`unparsed_format`、`truncated` 逐个列出）与最慢的 5 个文件，用于 PRS-007 与性能的登记。报告本身不落库、不随产品发布，可用上面的命令随时重跑。

## 抽取评测

`cargo xtask eval-extract --worker <clairmap-worker 路径> [--no-ocr] [--types] [--out <文件>]` 用构建好的 worker 解析 `corpus/` 里的文件，再用内置规则包抽取，按 `manifest.json` 的 `planted[]` 核对：召回是某个埋入值被同类型的提及命中，精确率是某类型的提及里能对上任一埋入值的比例（语料里没有标注的真实值会拉低它，只作参考）；`--no-ocr` 跳过图片、PDF 不做 OCR（CI 用）。

- 噪声集：`eval/noise/` 下每个行业目录一份 `manifest.json`（`kind = noise`，照语料的格式，每个文件另加 `noise_note` 说明针对的误报类别）。`finance-bank/negative/` 是 fmtkit 的 `negative` 模块生成的三个误报反例文件的副本（Java 包名与 import、版本号、`12:30` 一类时间、git 提交号、UUID、形似域名的文件名等）；`internet/`、`telecom/` 是纯噪声集（EXT-008：构建与部署日志、源码与配置、运维周报、发布说明、MIB 清单、会议纪要、git log、目录清单、带日期的报表等）。文件里没有标注为埋入值的提及都是误报，`planted[]` 只放应当被命中的真值（多数文件为空），用来核对降噪不过头；评测时对得上埋入值、带 `example` 标记（示例值与占位符）和 `scope = platform_owned`（平台自有域名）的提及不算误报，按类型报每 10 KB 文本的误报数：秘密类型应为 0，其余不超过 1。只跑噪声集：`cargo xtask eval-extract --corpus testdata/eval/noise --no-ocr --types`。
- 新类型样本：`extract-samples/<行业>/` 是给本体在 M1 新增的类型（service、web_path、app_id、mini_program、official_account、social_account、mobile_app、public_key、filing_number）补的样本，目前有 `finance-bank/`（44 个文件、621 个埋设值，格式照 `corpus/`：每个文件在 `manifest.json` 的 `files[]` 里登记 `path`、`format`、`scenario`、`planted[]`，`planted[].type` 用本体的类型代码）与 `m1-apk/`（一个带 v1 自签证书的虚构 APK，埋了 mobile_app、app_id、certificate 与内置域名，供 PRS-014 的端到端用例读取）。目录里不放 README 与生成脚本（评测会把它当成文件遍历），生成方式写在 manifest 的 `generator` 字段里。只跑这一个目录：`cargo xtask eval-extract --corpus testdata/extract-samples --types --no-ocr`。它是样本目录而不是 `corpus/` 的一部分：`corpus/` 的 12 个行业只覆盖 22 个核心类型，`eval-extract --check` 的基线也只统计 `corpus/`。新类型的样本数还不到计入门槛的程度（九个类型的埋设值都不到 50 个，最多的 service 是 47 个；person、account、host、organization、business_system、department、certificate 七个类型只有带确定性线索的规则，召回很低），**何时计入评测门槛待用户定**（EXT-006 的验收、ADR-0039 D100 第 2 点）；在那之前评测报告里把它们单列，不进基线。
- 回归：`--check` 与 `eval/extract-baseline.json` 比较，合计召回或精确率下降超过 1 个百分点、埋入数 ≥ 30 的类型召回下降超过 3 个百分点即失败（`cargo xtask ci` 跑这一步）；基线只有类型、计数与比率，没有值。改了内置规则包之后，用生产形态的 worker 跑 `cargo xtask eval-extract --no-ocr --write-baseline --worker <…>` 重写基线并提交。建议门槛（召回 ≥ 90%、精确率 ≥ 80%，ADR-0039 D100，待用户定）不达标只在报告里标注。
- 公开语料：中文 PII 基准、开源秘密扫描器的规则样例与真实系统日志都不进仓库。`tools/pubeval/` 只放转换脚本与说明，转换结果写到工作树的 `target/pubeval/`；含语料值的排查输出（`--dump-misses`、`--dump-mentions`）也只能写到 `target/`。评测数字记在 ADR-0039 的实现回写里。

## 虚构单位名称

| 行业目录 | 公司全称 | 简称 | 英文名称 |
|---|---|---|---|
| finance-bank | 澜川商业银行股份有限公司 | 澜川银行 | Lanchuan Commercial Bank Co., Ltd. |
| energy | 坤舆能源集团有限公司 | 坤舆能源 | Kunyu Energy Group Co., Ltd. |
| insurance | 恒岳人寿保险股份有限公司 | 恒岳人寿 | Hengyue Life Insurance Co., Ltd. |
| securities | 澄观证券股份有限公司 | 澄观证券 | Chengguan Securities Co., Ltd. |
| government | 临澜市政务服务和数据管理局 | 临澜数管局 | Linlan Municipal Bureau of Government Services and Data Management |
| manufacturing | 衡钧智能装备股份有限公司 | 衡钧装备 | Hengjun Intelligent Equipment Co., Ltd. |
| internet | 芃屿网络科技有限公司 | 芃屿科技 | Pengyu Network Technology Co., Ltd. |
| media | 泱声广电传媒集团有限公司 | 泱声传媒 | Yangsheng Broadcasting & Media Group Co., Ltd. |
| civil-aviation | 穹翼航空股份有限公司 | 穹翼航空 | Qiongyi Airlines Co., Ltd. |
| education | 临澜理工大学 | 临澜理工 | Linlan University of Technology |
| healthcare | 临澜市中心医院 | 临澜中心医院 | Linlan Central Hospital |
| telecom | 九域通信股份有限公司 | 九域通信 | Jiuyu Telecom Co., Ltd. |

域名统一为 `<简称拼音>.example`，如 `lanchuan-bank.example`；同一行业内保持一致。
