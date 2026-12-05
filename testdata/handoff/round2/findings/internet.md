# internet（芃屿科技） 第二轮复核结果

结论：needs_fix；本轮 13 条：必修 4、可选 9（blocker 0、major 3、minor 10；续修 1、新发现 6、补充改进 6）；本轮核对本行业文件 44 个。

> 第二轮定点复核（复验上一轮 blocker / major、核对工具包新参数能消除的残留、补充扫描）：上一轮的 2 个 blocker 与 7 个 major 中 8 条确认已修，internet-07（K8s 审计日志）部分修好：事件已是合法 JSON、路径与权限合理，但 objectRef.resource 在 69/225 条 list 事件里写错。另有两条新发现的 major：known_hosts 的第 4 条哈希主机没有登记（与 media-11 同类缺陷，media 已修而本行业漏掉），作战室白板照片的测试标记被渲染成压住文字的灰条。minor 包括 '%%' 残留、对账表 bulk_pii 依据偏弱、复测早于发现、真实云厂商与平台名，以及工具包默认值（缓存库时间戳、页脚日期）。主会话补充扫描（二进制与元数据）另补三条：legacy-admin 的 JKS 条目时间戳是工具包默认值，内部根 CA 的起点恰是默认日期且 legacy-admin 证书链前后矛盾，驻场 VPN 的 ovpn 内嵌的是虚构 PEM 块。本清单共 13 条：blocker 0、major 3、minor 10；其中续修上一轮 1 条、新发现 6 条、补充改进 6 条。 按是否影响产品测试分级：必修 4 条（internet-r2-02、internet-r2-03、internet-r2-05、internet-r2-07），其余 9 条可选。

## internet-r2-01〔可选 · major / 严重〕日志/k8s/kube-apiserver-audit-20261029.log

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【续 internet-07（部分修好）】K8s 审计日志已是 225 条合法 JSON 事件，/apis/apps/v1 路径正确，SA 权限、实习生 403 带 message、微秒时间戳、泄露记录（RequestResponse + last-applied-configuration/stringData）都已修好；但 69/225 条 list 事件的 objectRef 字段语义错误，是生成器解析 requestURI 的 bug。
- **证据**：26 条 list 事件的 objectRef.resource 为 'v1'，43 条的 resource 等于命名空间名（prod-trade 18、monitoring 15、prod-user 10）。例：list /apis/apps/v1/namespaces/prod-trade/deployments 的 objectRef 是 {resource: prod-trade, namespace: prod-trade}；list /api/v1/namespaces/prod-user/secrets 的 resource 是 prod-user（应分别为 deployments、secrets）。主会话已用脚本统计复核：225 条中 69 条。
- **建议**：按 requestURI 正确解析 objectRef：/api/v1/namespaces/<ns>/<resource>（apiVersion=v1、resource=<resource>、namespace=<ns>）；/apis/<group>/<version>/namespaces/<ns>/<resource>（apiGroup、apiVersion、resource、namespace）；集群级 /api/v1/<resource> 不带 namespace。重新生成这 69 条并在脚本里断言 resource 属于 {pods、deployments、secrets、configmaps、services…}，不得等于命名空间名或 'v1'。其余已修好的子项不要动。位置：internet/text.py 第 431 行起。

## internet-r2-02〔必修 · major / 严重〕SRE/ssh/known_hosts

- **测试影响**：必修（标注不完整：文件里的哈希主机条目没有登记为埋设值，评测时会把正确识别算成多报）
- **问题**：【新发现】known_hosts 有 4 条哈希主机条目，manifest 只登记了 3 条；第 4 条未登记也没有“明文为”的 note（与 media-11 同类缺陷，media 已修，本行业漏掉）。
- **证据**：文件里 4 行 |1|…哈希；planted 只有 3 条 host（哈希主机字段第 1–3 条）。主会话用 HMAC-SHA1 验证第 4 条 |1|NfJ1qnEc… 的明文是 [logs.pengyu-tech.example]:2222（带端口 2222 的日志节点）。原因：第一个条目写了 bastion 的主机名与 IP 两个 hosts，会各生成一行，而脚本取 a.meta["hosts"][:3] 只登记前 3 条。
- **建议**：去掉 [:3] 切片，登记全部哈希主机：第 4 条 P("host", <哈希串>, "哈希主机字段第 4 条", "明文为 [logs.pengyu-tech.example]:2222")；scenario 里“只有三条”的说法改成四条。位置：internet/ops.py 第 387–398 行。验证：fmtkit.validate 不核对 known_hosts 的 note，也发现不了漏登记；按“明文为 <主机>”核验哈希条目的是 python -m fmtkit._selftest.windows_check 的 sshkeygen 项（本机要有 ssh-keygen，对每个已登记的 |1| 条目用 ssh-keygen -F 查找）。所以在脚本里断言“登记的 |1| host 埋设值条数 == known_hosts 文件里 |1| 开头的行数”，再跑 validate --strict 仍 0 错 0 警，windows_check 的 sshkeygen 项该文件每条都通过。此条 manifest 新增 1 个 host 埋设值，属预期变化。

## internet-r2-03〔必修 · major / 严重〕截图/作战室白板照片（双十一值守）.jpg

- **测试影响**：必修（图片上实际能读出的文字与 ocr_text 不一致，影响 OCR 评测）
- **问题**：【新发现】白板照片里的测试标记被渲染成压在最后一行文字上的灰色矩形，标记不可读，且遮挡了“有异常先群里喊”的下半笔画；manifest 的 ocr_text 却写有该标记。这是 internet-18 改成自绘 Scene 之后引入的。
- **证据**：复核者放大两次确认：白板底部 ‘TEST SAMPLE - FICTIONAL DATA’ 被画成灰条，压在最后一行“★ 有异常先群里喊”上，文字被遮；其余口令与手机号文字清晰。
- **建议**：把测试标记放在白板之外（照片边缘的空白处或白板边框内专门留出的一行），字体与对比度保证放大后可读，且不遮挡任何正文；ocr_text 取 art.meta["ocr_lines"] 并与图上实际可读内容一致。可参照 education 的“网络中心值班台便签照片.jpg”（复核者确认标记在下沿、文字都在便签内）的做法；manufacturing、telecom 的便签照片本轮也有同类问题，不要当范例。位置：internet/pdfimg.py 第 426 行起。用 reference 方式（Windows 生成）看图确认，不要只看 ocr_text。

## internet-r2-04〔可选 · minor / 一般〕邮件/数据部/数仓周报（第45周）.eml

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【新发现】数仓周报的附件文本里有 printf 转义残留“%%”。
- **证据**：附件 数仓运行记录.txt 里“指标与大盘差 0.4%%”。
- **建议**：改成单个 %。同时全行业抽取文本搜一遍“%%”（排除 MobaXterm 会话文件里合法的 %% 与 RTF、代码里的花括号），确认无其他残留。位置：internet/mailarc.py 第 165 行起。

## internet-r2-05〔必修 · minor / 一般〕风控与支付部/汇岚支付通道对账差异明细（2026年10月）.xlsx

- **测试影响**：必修（风险标签缺少依据，评测的标准答案不对（bulk_pii_exposure 的个人标识不足 10 个））
- **问题**：【新发现】该表的 bulk_pii_exposure 标签依据不足。
- **证据**：真正的银行账号只有 3 个对公结算账号（重复使用）加 1 个联系人手机；其余 16 位数字是通道流水号（HL + 16 位），66 个里只有 8 个碰巧通过 Luhn，报告所称“60+ 个 Luhn 银行卡号”不成立。
- **建议**：二选一（写明选了哪种）：A. 让表里真的有 ≥ 10 个不同的个人标识（例如补“付款卡号”列，Luhn 有效，并登记为 bank_card 埋设值），保留标签；B. 去掉 bulk_pii_exposure，risks 按文件内容重判（可为空）。两种做法都要更正报告里“60+ 个 Luhn 银行卡号”的说法，并确认 bulk_pii_exposure 的文件数仍 ≥ 4（internet 现 19）。位置：internet/sheets.py 第 252 行起。

## internet-r2-06〔可选 · minor / 一般〕安全部/漏洞跟踪台账（SRC与内部发现）.xlsx

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【新发现】（internet-04 的残留）VUL-2026-0343 的复测日期早于发现日期。
- **证据**：VUL-2026-0343 发现日期 2026-10-09，复测栏写“通过（09-26）”。
- **建议**：复测日期改到发现日期之后且早于台账导出日（如 10-16）；同时核对隐藏 POC 行与 SRC 奖金 PDF 是否引用 0343。位置：internet/sheets.py 第 168 行起。

## internet-r2-07〔必修 · minor / 一般〕SRE/台账/生产环境账号与密钥台账（2026Q3）.xlsx 等 4 个文件

- **测试影响**：必修（违反虚构规则（testdata/README.md 第 1 条：不得出现真实单位、平台、节目名））
- **文件**：SRE/台账/生产环境账号与密钥台账（2026Q3）.xlsx；平台研发部/ucenter/src/main/java/com/pengyu/ucenter/sms/SmsSender.java；平台研发部/crash-archive/main.tf；产品部/运营导出/国庆拉新活动注册用户明细.csv
- **问题**：【新发现】出现真实云厂商与平台名：腾讯云、阿里云、抖音。testdata/README.md 第 1 条规定不得出现真实公司、真实业务系统的名称，也不得把真实单位写成客户、供应商或受害方。
- **证据**：主会话扫描暂存区语料：阿里云 3 处（账号与密钥台账 2 处、SmsSender.java 1 处）、腾讯 3 处（账号与密钥台账 2 处、crash-archive/main.tf 1 处）、抖音 191 处（国庆拉新活动注册用户明细.csv 的注册渠道列）。核实：三个词的计数都属实；阿里云、腾讯云是云厂商（供应商），违规明确；抖音只是注册渠道名，属“真实业务系统/平台名”，依据较弱，换成虚构渠道名即可。
- **建议**：改成虚构名：云厂商用虚构的云平台（语料里已有“栈桥云”机房，可复用同一虚构品牌或另起一个）、渠道用虚构的短视频 App 名；公开软件与硬件的产品名不受此限。改动涉及的 accessKey、endpoint、域名埋设值要保持格式有效（云厂商公共域名后缀只能写成 .example 变体，见 testdata/README.md 第 3 条）；改后全行业搜这几个名字应为 0 处。位置：internet/ops.py 第 556–568 行（main.tf 与 tfvars）、sheets.py 第 132–133 行（账号与密钥台账）、code.py 第 66 行起（SmsSender.java）、text.py 第 243 行（注册渠道“抖音信息流”）。

## internet-r2-08〔可选 · minor / 一般〕截图/支付对账后台重复扣款退款列表.png

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【补充·扫描】（复核者看图时记录，未列入其 other_issues）截图的退款单号日期与标题里的故障日期不符。
- **证据**：图中 8 行退款单号为 RF202610105000、RF202610105037、RF202610105074…（每行 +37），读作 2026 年 10 月 10 日，而标题与场景是“10·15”支付网关 P1 故障的重复扣款退款。核实根因：同一语料的 平台研发部/ops-admin/调试/运营后台登录抓包（2026-10-16）.har 用 RF2026101505074（RF + 20261015 + 5 位序号），截图里同序号的 RF202610105074 少了日期里的“5”；internet/pdfimg.py 第 472 行写成 "RF2026101%05d"，应为 "RF20261015%05d"。
- **建议**：最直接的修法是把格式串改成 "RF20261015%05d"（与 HAR 里的 RF2026101505074 同口径）；退款单号的日期段取故障后的退款日期（10-15 之后），与 支付网关10·15 P1故障复盘.pptx 等引用同一事件的文件口径一致；ocr_text 随图更新。位置：internet/pdfimg.py 第 466 行起。

## internet-r2-09〔可选 · minor / 一般〕平台研发部/yuji-android/测试机导出/yuji_local_cache.db

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【补充·扫描】缓存库里 test_sample_marker.generated_at 仍是工具包默认值 2024-05-20 09:30:00，与 2026 年的场景和库内记录的时间不符。
- **证据**：test_sample_marker 表（make_sqlite 的 marker 表）的 generated_at 列为 2024-05-20 09:30:00；主会话用 sqlite3 读取暂存区语料核对。同一语料里 government 的 hotline sqlite 已传 dt，不受影响。
- **建议**：给 sqlitefmt.make_sqlite(…) 传 dt=<该缓存库的业务时间>（标记表的生成时间取 dt，默认 DEFAULT_DT；见 testdata/tools/fmtkit/sqlitefmt.py 的参数说明），取值不早于库内最近一条记录的时间。调用位置：internet/ops.py 第 638 行的 sqlitefmt.make_sqlite(tables={…})。其余表内容与埋设值不变；sqlite 文件字节本就允许跨平台不同，以内容为准验证。

## internet-r2-10〔可选 · minor / 一般〕汇报材料/2026双十一大促保障方案.pptx 等 3 个文件

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **文件**：汇报材料/2026双十一大促保障方案.pptx；汇报材料/支付网关10·15 P1故障复盘.pptx；培训/新员工研发环境上手指南（宏版）.pptm
- **问题**：【补充·footer_date】幻灯片母版、版式与备注母版里缓存的页脚日期仍是工具包默认值 2024/5/20，与文档自己的 dt（2026 年）和叙事不符。这不是原清单里的缺陷，而是工具包新增 footer_date 参数后应顺带消除的残留。
- **证据**：主会话用 zipfile 扫描暂存区语料：该行业 manifest 里的全部 pptx / pptm（共 3 个）都命中，ppt/slideMasters/slideMaster1.xml、ppt/slideLayouts/slideLayout*.xml、ppt/notesMasters/notesMaster1.xml 等部件含“2024/5/20”。PowerPoint 打开时会按字段重算，但抽取文本与阅读器里看到的是缓存值。
- **建议**：在这些文件的 PptxBuilder(dt=…) 调用上传 footer_date=True，页脚与备注母版的日期随之取构建器的 dt，写成 年/月/日（不补零）；用法见 testdata/tools/README.md 第 3.3 节“写入器的可选参数”里 ooxml.pptx.PptxBuilder(footer_date=None) 一条。调用位置：internet/office.py 第 518、572、611 行的三处 PptxBuilder。只改缓存日期，幻灯片内容、manifest 条目、埋设值都不应变化；改后用 zipfile 或 peek 确认 ppt/ 下不再出现 2024/5/20。

## internet-r2-12〔可选 · minor / 一般〕证书/legacy-admin/keystore.jks

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【补充·扫描】证书/legacy-admin/keystore.jks 里 2 个密钥库条目的创建时间戳是工具包默认值 2024-05-20 09:30:00（北京时间），与本行业 2026 年 8—11 月的业务时间线不符。这是 JKS 头部里每个条目的 8 字节毫秒时间戳，抽取文本看不到；证书类 r2 条目只改证书的 not_before，改完后条目时间戳仍是默认值，所以需要单独处理。
- **证据**：独立复核（不依赖扫描脚本）：按 JKS 格式（魔数 FEEDFEED、版本 2、2 个条目）逐条解析，条目为 legacy-admin（私钥条目）与 pengyu-root（可信证书条目）；每个条目的 8 字节大端毫秒时间戳都是 1716168600000（字节 00 00 01 8f 93 9e a9 c0）= 2024-05-20T01:30:00Z = 北京时间 2024-05-20 09:30:00，正是 fmtkit.common.DEFAULT_DT。另用不解析结构的办法在原始字节里搜这 8 个字节，命中偏移 30、3663，与条目数一致。全语料 12 个 JKS（25 个条目）都是这个值，没有一个传过 dt。该 JKS 里证书的 notBefore 已按业务时间传（根 CA 起点与 legacy-admin 证书链的问题另见 internet-r2-13），只有条目时间戳是默认值。
- **建议**：在 internet/ops.py 第 344–345 行（crypto.jks_keystore(private=[("legacy-admin", asrv, [asrv, ca])], trusted=[("pengyu-root", ca)], password=JKS_PW, rng=r)）上显式传 dt=<业务时间>（pki.jks_keystore 的 dt 参数：条目创建时间，naive 按 +08:00，所有条目共用这一个时间；crypto.jks_keystore 是同一个函数，fmtkit.crypto.tls_bundle 内部也是这样用 dt=not_before 的）。取值：场景写明密钥库是 2019 年外包写老后台时 keytool 生成、证书是 2019 年 5 月签的，叶证书 asrv 已是 2019-05-16 起（ops.py 第 342–343 行），所以 dt 取 2019 年 5 月 16 日稍晚的非整点时刻，如 dt=_dt.datetime(2019, 5, 16, 10, 30)；不要取 09:30:00 这种整点，也不要与证书 notBefore 同一秒（真实 keytool 的创建时间是导入当时的时刻）。同一个 JKS 的证书链还有一处不自洽（叶证书 2019 年签发，颁发者却是 2024-05-20 才生效的 G2 根），见 internet-r2-13；两条改的是同一段代码（ops.py 第 340–345 行），请同一次改完。internet 的叶证书都已传 not_before；证书类 r2 条目 internet-r2-13 只覆盖根 CA 的起点与 legacy-admin 的证书链，不含条目时间戳，所以条目时间戳仍要在本条处理。验证：python -I scripts/residue_scan.py testdata/corpus/internet --only jks_entry 应为 0 命中；或自己按 JKS 格式读条目时间戳，应落在上述区间、且不早于库内任一证书的 notBefore。manifest 的 planted、scenario 都不需要变。

## internet-r2-13〔可选 · minor / 一般〕证书/ca/Pengyu-Internal-Root-CA.crt 等 6 个文件

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **文件**：证书/ca/Pengyu-Internal-Root-CA.crt；证书/ca/Pengyu-Internal-Root-CA.cer；证书/api-gateway/api.pengyu-tech-fullchain.pem；证书/api-gateway/api.pengyu-tech.p12；证书/kefu/kefu-iis.pfx；证书/legacy-admin/keystore.jks
- **问题**：【补充·扫描】internet 的内部根 CA（Pengyu Internal Root CA G2）notBefore 是 2024-05-20 00:00（北京时间；DER 里写的是 UTC 240519160000Z，按字面搜 240520 搜不到），与工具包 DEFAULT_DT 同一天。这是 internet/ops.py 第 296 行显式传的 datetime(2024, 5, 20)（与场景“安全部 2024 年自建”一致），不是漏传，但落在默认日期上，扫描与验收无法与默认值区分，按本轮第 5 节“本轮另加四条”的第 2 条应换一天。这个根 CA 内嵌在上面 6 个文件里（同一个对象，改一处即可）。另有一处真实的不自洽：legacy-admin 的叶证书 2019-05-16 起 2 年（2021-05-15 到期），颁发者却是 2024-05-20 才生效的 G2 根，叶证书的整个有效期早于颁发者存在；场景写“证书是 2019 年 5 月签的两枚有效期证书（早已过期）”，而 JKS 里的 pengyu-root 条目是 2024–2034 年有效的 G2 根，不是 2019 年的过期证书。
- **证据**：独立复核：自写 ASN.1 解析器读 Certificate→TBS→Validity，并用 openssl x509 -inform DER -noout -dates 对账（本行业所有证书两种方法一致）：根 CA 的 notBefore=May 19 16:00:00 2024 GMT，notAfter=May 17 16:00:00 2034 GMT；legacy-admin 叶证书 notBefore=May 15 16:00:00 2019 GMT（北京时间 2019-05-16 00:00），notAfter=May 14 16:00:00 2021 GMT，颁发者都是 Pengyu Internal Root CA G2；api 网关叶证书 2026-03-12 起、kefu 叶证书 2026-10-11 起，都晚于根 CA，不受影响。6 个文件里根 CA 的 DER 时间相同（crt、cer、fullchain、api-gateway p12 的明文 certBag、kefu pfx 的明文 certBag、JKS 的 pengyu-root 条目与 legacy-admin 证书链）。源码：internet/ops.py 第 295–296 行 ca_certificate(…, not_before=_dt.datetime(2024, 5, 20), days=3650)，第 342–343 行 server_certificate(ca, …, not_before=_dt.datetime(2019, 5, 16), days=730) 仍用同一个 ca。
- **建议**：① 根 CA：把 internet/ops.py 第 296 行的 not_before 改成 2024 年内另一天并带上时分，如 _dt.datetime(2024, 3, 12, 14, 20)（days=3650 不变，到 2034-03-10）；场景“2024 年自建”仍成立，6 个文件里的根 CA 是同一个对象，会一起改变；两张 2026 年的叶证书起点仍晚于根 CA。② legacy-admin：在 ops.py 第 340–345 行为这个 JKS 单独造一张 2019 年的旧根：ca19 = crypto.ca_certificate(c.rng(JKS_PATH + "/ca19"), subject=crypto.make_name("Pengyu Internal Root CA", o=ORG["en"], ou="Security", email=ca_mail), not_before=_dt.datetime(2019, 5, 15, 10, 0), days=1095)；叶证书 asrv 改由 ca19 签发（server_certificate(ca19, r, cn=adm_host, …, not_before=_dt.datetime(2019, 5, 16, 10, 0), days=730)）；JKS 里 private=[("legacy-admin", asrv, [asrv, ca19])]、trusted=[("pengyu-root", ca19)]，并按 internet-r2-12 传 dt=_dt.datetime(2019, 5, 16, 10, 30)。这样“2019 年 5 月签的两枚证书、早已过期”成立。planted 里只有 P("domain", adm_host, …) 与别名 legacy-admin，不受影响；注意 ca19 与 G2 根的 CN 不同，不会让 G2 根在别处出现两个版本。验证：openssl x509 读 JKS 里两张证书，都应已过期（叶证书 notAfter 2021-05-15，ca19 notAfter 2022-05-14），且叶证书 notBefore 不早于其颁发者、notAfter 不晚于其颁发者；6 个文件里的根 CA notBefore 不再是 May 19 16:00:00 2024 GMT（python -I scripts/residue_scan.py testdata/corpus/internet --only x509_time 应为 0 命中）。

## internet-r2-14〔可选 · minor / 一般〕归档/外包交付/知微客服驻场VPN.ovpn

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【补充·扫描】这份 ovpn 里的 <ca>、<cert>、<key> 三个 PEM 块是工具包生成的虚构块：opsfmt.write_ovpn 在 ca / cert / key 为 None 时用 fake_pem 填充（opsfmt.write_ovpn 与 fake_pem 的函数说明、testdata/tools/docs/textfmt.md 第 182 行都写明“非合法 DER”），base64 解出来是随机字节，证书解析器读不了。与上一轮 insurance-23、finance-bank-13 的 ovpn 同类：securities、energy、insurance、finance-bank 已改成内联真实 PEM，本行业这一份漏了。
- **证据**：主会话与元数据复核者分别解码：<ca> 860 字节、<cert> 900 字节、<key> 1218 字节，首字节分别是 cb 4d、b0 fa、4b 48，DER 应以 30 82 开头；同行业 证书/ 下的证书都能正常解析。internet/ops.py 第 155 行 O.write_ovpn(…) 没有传 ca、cert、key。
- **建议**：场景写的是“内联证书并以明文写入共用账号口令”，按场景内联真实的 CA、客户端证书与私钥：ca 用本行业内部根 CA（ops.py 第 295 行那一张，按 internet-r2-13 修后的 not_before），客户端证书用 crypto.client_certificate(ca, …, cn="zw-vendor01", not_before=<2026 年开通 VPN 之前>, days=365)，私钥取 cli.meta["key_artifact"]；私钥内联后在 planted 登记 P("private_key", <PEM 首行>, "<key> 首行（客户端私钥）")（energy 的做法）。写法见 energy/ops.py 第 221–240 行（用与 证书/ca 下根 CA 相同的种子与参数重新生成同一张 CA，确认指纹相同）。验证：python -I scripts/residue_scan.py testdata/corpus/internet --only fake_pem 应为 0 命中；peek 能解析出 ovpn 内嵌的证书。
