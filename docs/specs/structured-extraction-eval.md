# 结构上下文抽取评测记录

评测对象为 12 个行业的 1,767 份虚构资料。Linux 静态 musl worker 使用生产功能组合，规则集启用 484 条规则，指纹为 `41e23f459738ec78`。抽取了 1,856 个文档（含容器成员）。需要口令 46、无解析器 38、跳过图片 171，归因时仍保留相应的标注。全套命中 7,309 / 13,774（召回 53.1%），提及 93,311 条，其中 12,102 条对上任一埋入项（标注精确率 13.0%）。与提交中的基线四项计数一致。

复跑命令为 `cargo xtask eval-extract --worker <生产形态 worker> --check --no-ocr --types --diagnostics <报告文件>`。JSONL 每个文件一条，`planted` 按有效标注顺序给出序号、`where`、命中标志和原值在 IR 中的一个位置线索。位置注记复述同文件已知埋入秘密或账号时省略其值。`mentions` 给凭据、账号提及的规则、块位置及是否对上标注。报告用于定因，以既有按文件、按类型和按值计分为准。

## 按标注位置归类

每个有效埋入项只归一类。优先用标注位置区分图像、明确批注和属性，再按值格位置区分表格、表单和正文。表格有单元格、A1/列标记、名册等证据。有表头组包含可从生成器或常规列标题确认的表格、CSV/TSV 与显式 UTF-16 导出列。多行组用 `multi_row_header`、生成器及对应表区确认，表尾及其他工作表单独判断。无表头组包含逐行定列的 `hosts` 记录，不含从批注、正文或未识别表头的表格猜出的条目。表单只计有相邻标注槽位的表格/版面，例如审批表和检验报告单的患者信息栏，开通说明里用段落赋值的仍归正文。

配置按解析格式与键路径深度归类，深路径/别名有层级、节、下标或明确的非通用字段形态，如下划线键。XML/plist 先于普通键值归类，JSON 数组对象按容器格式和数组下标线索识别。代码、日志、容器成员按位置及实际块类判断。其他类包括属性、格式特殊项、无法细分的位置。分类用 manifest 与 IR 结构进行启发式近似。IR 第一处原值可能是复现位置，位置说明不明确时不能当成证据。表头未定的桶和下表“IR 有原值”的列用于区分有多少条值得验证结构路径。

| 位置 | 埋入 | 漏检 | IR 有原值的漏检 | 漏检类型与条数 |
| --- | ---: | ---: | ---: | --- |
| 表格有表头 | 3072 | 1638 | 1450 | person 625、credential 282、account 258、host 96、business_system 81、organization 81、department 75、phone 56、id_card 51、access_key 14、url 11、bank_card 4、connection_string 2、certificate 1、uscc 1 |
| 表格无表头 | 44 | 30 | 30 | host 23、domain 7 |
| 表格多行表头 | 847 | 289 | 289 | person 253、host 9、business_system 8、organization 8、account 7、credential 2、department 2 |
| 表格表头未定 | 1052 | 639 | 361 | person 265、phone 123、account 68、host 56、organization 38、credential 22、bank_card 14、business_system 14、id_card 12、department 10、email 8、access_key 4、ip 3、cidr 1、domain 1 |
| 表单 | 20 | 9 | 8 | organization 3、person 3、account 1、department 1、host 1 |
| 键值深路径/别名 | 1196 | 195 | 195 | account 92、host 42、credential 41、person 6、access_key 3、business_system 3、organization 3、url 2、connection_string 1、domain 1、email 1 |
| 键值其他 | 540 | 115 | 89 | account 39、credential 30、password_hash 18、business_system 8、host 8、certificate 5、organization 4、person 2、url 1 |
| XML/plist | 235 | 65 | 65 | account 32、credential 15、host 12、department 2、url 2、connection_string 1、organization 1 |
| JSON数组对象 | 171 | 65 | 65 | account 24、credential 20、person 11、host 5、access_key 4、department 1 |
| 批注备注 | 313 | 142 | 90 | credential 51、person 38、account 19、host 12、business_system 5、organization 5、connection_string 3、department 3、ip 3、cidr 2、access_key 1 |
| 正文 | 3297 | 1477 | 1027 | person 311、host 283、account 215、credential 156、organization 103、url 102、phone 69、business_system 62、department 59、bank_card 29、ip 21、email 18、uscc 15、id_card 12、access_key 10、certificate 3、domain 3、cidr 2、mac 2、connection_string 1、password_hash 1 |
| 代码 | 1264 | 395 | 395 | account 140、person 122、credential 67、host 30、url 17、department 6、access_key 5、organization 3、certificate 2、business_system 1、connection_string 1、private_key 1 |
| OCR | 1073 | 1048 | 2 | person 280、phone 180、credential 134、account 112、id_card 102、ip 100、host 48、bank_card 40、organization 20、url 15、department 6、cidr 3、uscc 3、connection_string 2、domain 2、business_system 1 |
| 其他/不明 | 650 | 358 | 133 | person 96、credential 73、certificate 69、account 30、department 20、business_system 18、organization 18、host 12、ip 8、domain 4、phone 4、cidr 3、bank_card 1、id_card 1、url 1 |
| 合计 | 13774 | 6465 | 4199 | — |

表格四组共 2,596 条漏检，占 40.2%。其中 2,130 条的原值已在某个 IR 块里。表单与表格合看，306 条口令、334 条账号漏检。XML/plist 的 65 条单列为 XML 22、XML 配置 6、NCX 10、plist 27。65 条都找到了原值。plist 缺少字典键关联，通用 XML 还可能缺适用规则、受路径约束或未识别业务键对。图像一组的 1,048 条漏检来自独立图像 962 条、文档内扫描页或内嵌图 86 条。另有 25 条图像位置标注按全文件值命中，应在位置级评测引入后核实实际命中证据。

## 各行业漏检分布

| 行业 | 表格/表单 | 配置/标记 | 正文/批注/代码 | OCR | 其他 | 合计 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| civil-aviation | 211 | 30 | 125 | 82 | 20 | 468 |
| education | 237 | 33 | 137 | 95 | 23 | 525 |
| energy | 310 | 30 | 151 | 87 | 33 | 611 |
| finance-bank | 158 | 52 | 344 | 85 | 42 | 681 |
| government | 138 | 37 | 167 | 82 | 36 | 460 |
| healthcare | 163 | 44 | 229 | 84 | 61 | 581 |
| insurance | 266 | 33 | 142 | 120 | 25 | 586 |
| internet | 226 | 40 | 163 | 82 | 21 | 532 |
| manufacturing | 218 | 34 | 143 | 99 | 31 | 525 |
| media | 284 | 38 | 132 | 95 | 25 | 574 |
| securities | 171 | 33 | 160 | 54 | 19 | 437 |
| telecom | 223 | 36 | 121 | 83 | 22 | 485 |

## 凭据与账号误报排查

这里用“未对上标注的提及”估算各桶待复核的误报。语料没有完整的负例标注，未标的真实值和重复值可能进入统计。批注与备注按 IR 的 `comment` 或 `notes` 识别，正文含段落、文本行和日志，归桶依据是提及的实际块。斜线后是该类型在该结构下的提及总数。

| 位置 | credential 未对上 / 提及 | account 未对上 / 提及 |
| --- | ---: | ---: |
| 表格有表头 | 22 / 34 | 3 / 14 |
| 表格无表头 | — | — |
| 表格多行表头 | 0 / 1 | — |
| 表格表头未定 | 8 / 16 | 4 / 5 |
| 表单 | — | — |
| 键值深路径/别名 | 28 / 342 | 113 / 240 |
| 键值其他 | 14 / 69 | 1 / 16 |
| XML/plist | 7 / 64 | 5 / 32 |
| JSON数组对象 | 5 / 78 | 9 / 11 |
| 批注备注 | 12 / 66 | 3 / 19 |
| 正文 | 322 / 852 | 464 / 830 |
| 代码 | 58 / 300 | 26 / 87 |
| OCR | — | — |
| 其他/不明 | 1 / 2 | 1 / 1 |
| 合计 | 477 / 1824 | 629 / 1255 |

`cred.password-near-cn` 共 359 条提及，78 条对上标注，281 条待复核，占 credential 未对上的 58.9%。其中正文 221、批注与备注 8、代码 32、表格 20。它要求 100 字节窗口内有“密码”或“口令”，捕获同时含字母和数字的 ASCII 串，未要求赋值语法。航司台账 F2 批注里“随 19c 迁移一并评估改口令”在 `comment` 块触发该规则。规则排除表针对带点版本号和编码，覆盖不到这种版本写法。台账还有一条未标注凭据提及，由 `cred.password-cn-space` 在另一条批注中触发。将近邻规则移出严格层前要追查 78 条对上标注的提及是否已有其他规则支持。

账号待复核主要来自 `sys.account-label` 306 条、`sys.account-session-log` 134 条和 `sys.account-key` 79 条，三条合占 82.5%。这几类分别应检查正文标签后的词、会话日志的主体和配置键对应的账号语义。单独噪声集没有 credential 误报，有 account 误报 2 条，说明干净噪声集与嵌入实际语境的行业资料需要同时覆盖。

## 同记录关系估算

现有 manifest 无关系标注。核对 9 份含隐藏口令页的台账生成器，选明确按系统清单构造 `[主机或入口, 账号, 口令, …]` 且口令有确切单元格标注的记录，排除证书口令、共享设备集合、团体名和无口令项。按行业为航司 15、教育 16、能源 14、保险 17、互联网 16、制造 16、传媒 16、证券 16、电信 15 条，共 141 条。对照诊断中的同一父表和格号，这 9 个表中均没有账号提及。就这些已核样本而言，约缺 141 条 `has_account` 行证据和 141 条 `uses_credential` 行证据。这里计原始记录的证据，未按实体 ID 去重、未对数据库图谱全量测量。配置、表单和其余台账还没有等价完整标注。

航司台账 15 条主系统记录的口令都在隐藏表 C2–C16，规则命中 0/15。全文件的 9 条账号标注也都未命中，标注的云访问密钥只命中 2/4。隐藏口令页本身没有账号提及。表尾另外的批量设备和复用口令应在关系评测中另标，避免拿多个主机别名冒充一台设备。

数字只用于 [EC-1 至 EC-4 设计草案](../design/EC-structured-extraction.md)的派工与复验，按结构的正式基线须有位置和负例标注后建立。
