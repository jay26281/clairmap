# EC-1 至 EC-4 从资料结构抽取字段和记录

- 状态　提议
- 日期　2026-12-11
- 临时决策　EC-1、EC-2、EC-3、EC-4
- 相关需求　PRS-001、PRS-002、PRS-004、EXT-006、EXT-008、EXT-012、GRF-001、LLM-006、PLG-004、ARC-012

## 背景

航司台账“运维口令”页的每格只有自己的文本。程序能定位隐藏工作表、单元格和同行单元，却缺少“这个值属于主机名、账号还是口令字段”的证据。另一个方向上，批注“随 19c 迁移一并评估改口令”只有口令一词和一个版本号，正文规则却把两者当成了字段和值。量化和逐层证据见[结构上下文评测](../specs/structured-extraction-eval.md)。

| 层次 | 现有行为与缺口 |
| --- | --- |
| IR 与表格解析 | `ir.rs` 的 `TableCell` 有行、列、跨度，父块是表。工作簿按工作表出表，CSV/TSV 逐格出块，DOCX/PPTX/HTML 也出表与格。HTML 的 `th` 与 `td` 都落成 `TableCell`，表头标记未随格带出。Word 表格与表单都可有坐标，但坐标不能证明某格是标签。通用 Markdown 路径按文本与代码块拆分，管线表的语法目前没成为表格结构。 |
| IR 与配置解析 | JSON 在对象和数组的解析栈里本来就知道对象实例和数组索引，产出时扁平为叶 `KeyValue`，索引只留在可显示的路径中。YAML/TOML 同样把层级写进路径，INI 等把节名和键拼接，重复节、重复对象或路径转义不能靠字符串前缀恢复为原实例。XML 元素正文和属性已有叶键值，元素序号与属性前缀也进了路径。通用 XML 不知道 `name/value` 元素或成对兄弟节点的业务语义。XML plist 目前走普通 XML 事件流，`key` 与随后有类型的值分别产出，`key` 的文本没有成为值的标签。 |
| 规则会话 | `matching.rs` 的 `keys` 对最后一段，`key_pattern` 对整条路径，两者都给时都要过。末段已能匹配的深路径只要规则没额外限制就能命中。漏检还包括索引、属性标记、别名和规则的路径约束。表格没有可供键值匹配的键。会话 `session.rs` 已用父表与行号分出连续行单元，用来限制若干近邻逻辑。这没有把表头或行字段角色交给键值规则。 |
| 实体与图谱 | `draft.rs` 可从近邻给账号取作用域，也可把裸端口和地址组合为 `service`。普通账号作用域决定规范值，无法表达是哪条记录、哪个字段支持关联。现有 `bind_siblings` 只看同会话单元、同父块、同键路径前缀再对末段。图谱 `sibling_edges` 还要求经仲裁保留的父链接，再由固定角色发布 service → account、account → credential 及站点 → 路径。表格行具备物理边界，缺少角色与可追溯的绑定证据。 |
| 模型辅助 | D110、D117 依靠表头映射加分或带出允许的软实体，`column.rs` 的 `soft_type` 只放行固定的软类型。秘密和账号当前没有走整列产出，已有提及的列加减分也无法补上一条从未产生的候选。 |

字段语义有两个独立条件。标签回答“这个值是什么”，记录回答“这个值和谁属于同一实例”。当前路径、坐标、近邻分组都只表达其中的一部分，且没有一种能从解析一直传给规则、仲裁和图谱的证据。这个缺口同时解释表头、表单、XML/plist 键值和跨格关系。规则词表、格式未解析、OCR 跳过和类型校验也会影响召回，应从结构归因中单列。

## EC-1　IR 保留字段标签与记录范围

采用[结构上下文规范草案](../specs/structured-extraction.md)。把来源明确的结构线索传到 IR，再由版本化的确定性识别器建立字段标签和记录实例。允许值有标签却无记录、或有记录却无已知标签。标签只标注值所在的真实区间，并保留标签的位置或路径，预览、提及区间和原文按原方式工作。

推荐分批保留源事实。工作表、CSV 与 Office 表格先用当前 IR 做严格、可重跑的推断，遇显式表头、HTML/Markdown 结构和配置实例边界时随解析输出补上源标记。线上的旧 IR 在缺元数据时仍可抽取，可确定的坐标结构可通过重抽使用，旧解析已经丢掉的语法只有重解析才能恢复。给新旧组合加严格正反向协议测试后再部署。

备选方案是把整行或键路径拼成伪文本，再让原规则匹配。短期接入容易，但命中坐标会指向拼接串，布局歧义无法表达，图谱也要重新猜记录。相邻文字还会被当作口令赋值。

## EC-2　同一字段匹配器接住表头、表单和键值

让现有键值匹配器在字段标签标识的真实值区间运行。命中同一规则、同一类型和同一证据时去重。格式命中仍可独立运行。对模糊标签、正文和无唯一记录的内容保持独立的门控。正文口令的普遍窗口近邻规则降到放宽层候选，严格层保留赋值、成对格式和明确披露语法。记录作用域用来绑定、绝不被拼成正文触发词。

建议把“宽窗口但没有赋值语法”的口令从严格层移走，保留可选放宽候选并按真实正反例复测。仅追加版本号排除表会少漏掉一些叙述写法，但下一个产品名、工单号或日期仍可命中。直接删掉候选路径会让表达不规范的真实口令失去复查入口。

## EC-3　按可信记录内的唯一角色推导关系

用经仲裁的字段证据替代仅凭同级字符串前缀的分组假设。先支持有明确角色的目标、账号、凭据与端口，沿用现有关系证据、候选状态、边的归属及撤回事务。保留旧 `bind_siblings` 的语义和父链接，让现有规则包继续工作，逐步把同组匹配的证据接入同一投影。多个竞争角色、目标与端口不一致、缺证据或越过实例边界时跳过对应边。

`has_account` 目前允许 Host、Service 等为起点，IP、Domain、URL 不在契约中。建议由协调方排入本体独占项，仅扩展这三个起点。同一资料明确列出的登录 URL、域名或 IP 应能直接作证据。备选是只接受已有 Host 或能确定推出 Service 的记录。可以先交付，但只给地址或登录 URL 的台账会少边。使用现有实体类型与规范值，不为地址造 Host，不用大片 URL 文本推导账号作用域。端口按既有 `service` 与 `has_service` 处理。

## EC-4　未识别表头的模型建议

建议先验收确定性路径。后续可让模型建议未知标签的类型，程序按确认过的列范围检查值，禁止模型创建、改写或回传值。账号建议可在能力准入复测达标后自动产生来源为模型的候选，初始置信度 0.40。有确定性规则时按现有仲裁。对仅由模型标成口令的列，形状、占位和类型校验只能排掉明显反例，证明不了某值是口令。建议以 0.40 提供列级待确认建议，用户确认后逐格发布候选，保留模型来源与确认记录。确认前不进入需要秘密实体的风险或关系推导。永久模板沿用 D117 的显式保存，模板只存映射。确定性证据已独立成立的值可照常发布。

协调方可选择维持当前仅加分策略，代价是行业简称或自定义字段持续漏检。也可选择核对通过即自动发布账号、口令候选，初始 0.40，按列撤销。省人工但一处误映射可能成批产出秘密和风险，应先按行业留出集验证整列精确率、误发布率与撤销成本。0.40 是与现行模型基础值对齐的排序起点，不能解释成概率。出机边界沿用 D110、D117 和现有闸门。回填在程序内完成，只用已准入输入的表头，原值样例须有单独已批准的模型路径。

## 实施顺序

| 段 | 边界与拟改文件 | 测试与性能 |
| --- | --- | --- |
| 1 表格与表单 | `contracts/src/ir.rs` 的可选结构和 Schema 由接口 PR 先落。初期在 `rules/src/engine/session.rs`、`matching.rs` 做坐标识别及字段匹配，`core/modules/extract/run.rs` 与离线评测共用入口。在 worker 协议获排期后补 `kinds/text/{table,html,plain}.rs`、`kinds/container/{workbook,docx,pptx}` 的显式线索。 | `prs_001_structured_labels_keep_value_locators`、`ext_006_header_and_assignment_share_validation`、`ext_008_comment_does_not_trigger_password_near`、`ext_012_multirow_and_ambiguous_header_candidates`。覆盖空格、合并、标题行、隐藏表、备注、转置、表单、有无 OCR、候选上限。表头只扫描限量前缀，逐格索引命中。 |
| 2 键路径、JSON、XML、plist | 在 `worker/kinds/text/config/{common,json,yaml,toml,ini,properties,xml}.rs` 传递结构边界，经 `contracts/src/worker.rs` 与 `core/infra/sandbox/validate.rs` 严格校验。`core/modules/parse` 压测旧代次与新代次读写。二进制 plist 若无解析器另排进度。 | `prs_001_records_isolate_array_elements_and_duplicate_sections`、`prs_005_xml_external_entities_are_never_resolved`、`ext_006_plist_key_and_xml_attr_label_value`、`ext_012_path_literals_and_indices_keep_ambiguity`、`sbx_006_structure_refs_are_bounded_and_versioned`。解析栈内增量记录，按边界释放，计入 IR 限额。 |
| 3 关系和发布 | `rules/src/engine/{draft,arbitration}.rs`、`core/modules/extract` 的提交层与 `core/modules/graph/{derive,store}` 持久化和消费经仲裁的证据。若选 EC-3 直接起点，协调方分配 `contracts/src/ontology.rs`、本体文档与 Schema。| `ext_012_record_support_survives_reextract_and_manual_lock`、`grf_001_unique_roles_link_without_crossing_records`、`grf_001_records_do_not_mean_open_port`。重复记录、近邻歧义、人工拒绝、撤回、超预算、重新解析一并验收。按记录建索引，线性分组加现有去重。 |
| 4 模型建议 | 仅 EC-4 定稿后。`core/modules/extract/column.rs` 和已有表头映射的提及提交接口，复用审核、撤回和模板。 | `llm_006_unknown_header_suggestions_follow_review_state`，能力档和行业留出集按列复测。每个待映射表头一次调用，逐格检查在本地线性完成。 |

全程用相同语料比较召回、精确率、吞吐和峰值缓冲。第一段验收主路径包含航司台账的隐藏页。规则语义变化当段用生产 worker 重写并审查基线，按[评测与回归草案](../specs/structured-extraction.md#评测与回归)执行。
