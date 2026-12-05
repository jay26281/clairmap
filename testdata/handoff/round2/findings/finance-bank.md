# finance-bank（澜川银行） 第二轮复核结果

结论：needs_fix；本轮 12 条：必修 2、可选 10（blocker 0、major 1、minor 11；续修 1、新发现 5、补充改进 6）；本轮核对本行业文件 63 个。

> 第二轮定点复核（复验上一轮 blocker / major、核对工具包新参数能消除的残留、补充扫描）：上一轮的 3 个 blocker 与 6 个 major 已修，finance-bank-10（几张表的固定轮转与随机配对）部分修好：企业网银流水、柜员重置表、ATM 台账、巡检台账 ods 均已改成不规则分布，唯独 GBK 上报材料 zip 里的大额现金登记还有一笔金额落在说明区间之外，且修复记录称“逐笔核对”不实。其余是日志与截图里的细节矛盾（BEPS 通道时间、报文序号、归档命令条数、柜员缓存库、ATM 在线率），以及两项工具包改进（pptx 页脚日期、两把加密私钥补 password_reuse）和一项默认值残留（两家合作方根 CA 与 VPN 客户端证书没传签发时间，本行根 CA 的业务常量恰与工具包默认时间相同）。主会话补充扫描（二进制与元数据）另补三条：罗晨终端的哈希 known_hosts 只登记了 6 条中的 3 条（major），核心信任库 JKS 条目时间戳是工具包默认值，ATM 监控平台登录页截图的页脚年份取了工具包默认年份 2024。本清单共 12 条：blocker 0、major 1、minor 11；其中续修上一轮 1 条、新发现 5 条、补充改进 6 条。 按是否影响产品测试分级：必修 2 条（finance-bank-r2-08、finance-bank-r2-10），其余 10 条可选。

## finance-bank-r2-01〔可选 · minor / 一般〕压缩包/城东支行上报材料（GBK文件名）.zip

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【续 finance-bank-10（部分修好）】GBK 上报材料 zip 里的『大额现金登记.csv』仍有一笔金额落在说明文字的区间之外；而上轮修复记录写“金额逐笔核对在区间内”，与事实不符。（核实后由 major 降为 minor：只有一格、差 100 元，与说明口径“4.5 万元至 4.9 万元”相差很小；但修复记录“逐笔核对”的说法不实，仍须更正。）finance-bank-10 的其余子项（企业网银流水、柜员重置表、ATM 台账、巡检台账 ods）复核者确认已修。
- **证据**：zip 内 补充材料/大额现金登记.csv 共 8 笔，第 7 笔：2026-09-26,程晗,…,现金存入,44900,T02003；同包 补充材料/客户身份信息.txt 说明“4.5 万元至 4.9 万元”，44900 低于下限 45000。其余 7 笔（45100、45600、46800、47250、47650、48450、48900）均在区间内。主会话已用脚本核对。
- **建议**：把 44900 改成 45000–49000 之间的数（如 46300），金额序列保持不规则；同时核对 客户身份信息.txt 里“单日累计接近或超过 5 万元”的说法与该客户（程晗）各笔的关系仍成立。生成位置：finance-bank/lcb_archive.py 第 77–78 行附近构造 zip 成员处。修复记录里更正“逐笔核对”的说法，并写明这次的核对办法（建议在脚本里对 8 笔金额做 45000 ≤ 金额 ≤ 49000 的断言）。

## finance-bank-r2-02〔可选 · minor / 一般〕配置/应用/payfe/channel-config.json 等 2 个文件

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **文件**：配置/应用/payfe/channel-config.json；日志/payfe-cnaps_20261017.log
- **问题**：【新发现】支付前置 BEPS 通道的时间在配置与日志之间矛盾：与 finance-bank-08 同类的通道时间矛盾，从 HVPS 换成了 BEPS。
- **证据**：channel-config.json 里 BEPS 通道 cutoff 为 17:00；payfe-cnaps_20261017.log 在周六 07:13 到 23:xx 持续出现 type=beps.121 / beps.81 报文，20:43 还写“BEPS 通道维持与清算平台的会话”。
- **建议**：二选一：① 把 channel-config 里 BEPS 的运行时段改成与日志一致（如周六不关闭、7x24）；② 日志里 17:00 之后 BEPS 只保留“通道已关闭 / 会话保持”类记录，不再出现 beps.121 业务报文。改后把 channel-config 里其他通道（HVPS 已写周六关闭说明）一并核对，口径统一。位置：finance-bank/lcb_conf.py 第 96 行起、lcb_logs.py 第 382 行起。

## finance-bank-r2-03〔可选 · minor / 一般〕日志/payfe-cnaps_20261017.log

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【新发现】支付前置日志的报文序号 msgId 不随时间单调，且时间段有断档。
- **证据**：07:13 起 msgId 为 LCB20261017000195…000339；20:00 重新从 000001 开始；22:29 又从 105 跳回 57；07:13–09:xx 的记录块与 20:00 之后的记录块之间没有任何记录。
- **建议**：同一天内 msgId 按时间只增不减；若 20:00 前置服务重启而序号重置，需在日志里写明“服务重启 / 序号归零”的事件并让之后单调递增，22:29 的回退要消除；09:xx 到 20:00 之间补若干真实业务记录，或在日志头说明本文件为节选。位置：finance-bank/lcb_logs.py 第 382 行起。

## finance-bank-r2-04〔可选 · minor / 一般〕日志/bastion-audit_20261017.log

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【新发现】堡垒机审计日志里“录像归档”行写的操作命令条数，与同一日志里该会话的实际命令行对不上；另有一个跨日会话编号沿用了前一天的日期。
- **证据**：BR-20261017-0032 归档行写“操作命令 11 条”，日志里实际 2 条；BR-20261017-0033 写 7 条，实际 10 条；BR-20261017-0034 写 4 条，实际 3 条。10-18 07:48 的会话编号仍是 BR-20261017-0050。
- **建议**：归档行的命令条数在生成时按该会话实际写出的命令行数统计，不再手填；10-18 开始的会话用 BR-20261018-… 编号，若会话确实跨零点，在日志里写明开始于 10-17 夜间。改后 0033 号会话与会话回放 bz2 的命令（上轮已逐条对齐）保持一致。位置：finance-bank/lcb_logs.py 第 223 行起。

## finance-bank-r2-05〔可选 · minor / 一般〕其他/teller_local_cache.sqlite

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【新发现】柜员本地缓存库的 last_login 是等差序列，晚于文件自己的生成时间，且分支机构编号与柜员所属网点对不上。
- **证据**：teller_user.last_login 每行 +1 天 +3 分钟（2026-10-10 08:10、10-11 08:13 … 10-19 08:37）；T02004 的 10-19 晚于 test_sample_marker.generated_at（2026-10-18）；sys_config.branch_no=0101（营业部），而 10 名柜员里 4 名是城东支行的 T02xxx。
- **建议**：last_login 按各柜员的班次手写不规则时间（同一天不同时分，有人多日未登录），全部不晚于 generated_at（或把 dt 改晚）；缓存库只缓存本网点的柜员：要么 branch_no 改成城东支行网点号并让 10 人都属该网点，要么去掉 T02xxx 柜员。位置：finance-bank/lcb_dev.py 第 195 行起的 _teller_sqlite。

## finance-bank-r2-06〔可选 · minor / 一般〕截图/ATM监控大屏_20261017.webp

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【新发现】ATM 监控大屏的在线率与离线台数、终端总数不自洽。
- **证据**：大屏写“ATM 在线率 97.4%，离线 3 台”，终端总数 58 台，3/58 离线对应在线率应为 94.8%；同日 core-app 日志 20:10 写“58 台在线 56 台”。
- **建议**：在线率按 (总数 − 离线)/总数 计算，并与日志对齐（例如 20:35 离线 3 台、在线率 94.8%，并在 20:10 到 20:35 之间有 1 台再次离线的记录，或直接把大屏离线数改成 2、在线率 96.6%）。ocr_text 取 art.meta["ocr_lines"]，随图同步。位置：finance-bank/lcb_pdfimg.py 第 328 行起。

## finance-bank-r2-07〔可选 · minor / 一般〕办公室/2026年信息科技工作汇报.pptx 等 3 个文件

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **文件**：办公室/2026年信息科技工作汇报.pptx；零售银行部/手机银行5.0版本上线评审.pptx；运行管理部/柜员技能培训课件（含答题宏）.pptm
- **问题**：【补充·footer_date】幻灯片母版、版式与备注母版里缓存的页脚日期仍是工具包默认值 2024/5/20，与文档自己的 dt（2026 年）和叙事不符。这不是原清单里的缺陷，而是工具包新增 footer_date 参数后应顺带消除的残留。
- **证据**：主会话用 zipfile 扫描暂存区语料：该行业 manifest 里的全部 pptx / pptm（共 3 个）都命中，ppt/slideMasters/slideMaster1.xml、ppt/slideLayouts/slideLayout*.xml、ppt/notesMasters/notesMaster1.xml 等部件含“2024/5/20”。PowerPoint 打开时会按字段重算，但抽取文本与阅读器里看到的是缓存值。
- **建议**：在这些文件的 PptxBuilder(dt=…) 调用上传 footer_date=True，页脚与备注母版的日期随之取构建器的 dt，写成 年/月/日（不补零）；用法见 testdata/tools/README.md 第 3.3 节“写入器的可选参数”里 ooxml.pptx.PptxBuilder(footer_date=None) 一条。调用位置：finance-bank/lcb_slides.py 第 27、76、150 行的三处 PptxBuilder。只改缓存日期，幻灯片内容、manifest 条目、埋设值都不应变化；改后用 zipfile 或 peek 确认 ppt/ 下不再出现 2024/5/20。

## finance-bank-r2-08〔必修 · minor / 一般〕keys/payfe_sign_enc.pem 等 2 个文件

- **测试影响**：必修（风险标签与口径不符（加密文件的打开口令另行埋设在别的文件里，应标 password_reuse），影响风险判定的评测）
- **文件**：keys/payfe_sign_enc.pem；keys/id_rsa_vendor_enc
- **问题**：【补充·password_reuse】两把加密私钥的口令已作为 credential 埋设在别的文件里，按口径这两个文件应标 password_reuse；上一轮因抽取器解不开加密私钥，只能 risks 留空。工具包 A1 合入后已能核验，可以补上。
- **证据**：manifest：keys/payfe_sign_enc.pem（PKCS#8 加密，features=password_required）与 keys/id_rsa_vendor_enc（OpenSSH 加密，bcrypt）的 risks 都是空数组。它们的口令分别作为 credential 埋设在 信息科技部/运维/生产环境运维手册.md（第 4 节第 2 条，note 用于打开 keys/payfe_sign_enc.pem）和 信息科技部/运维/口令分发登记_2026年10月.txt（第二节，note 用于打开 keys/id_rsa_vendor_enc）。主会话用 A1 后的 validate --json 验证：两文件 decrypted=true、password_used=true。口径见 testdata/reports/fix-summary.md 第 9 节第 5 条。
- **建议**：在这两个文件的 risks 里加 password_reuse（validate 对加密文件“打开口令另行埋设在其他文件中”视为复用，见 testdata/tools/fmtkit/validate.py 的“口令复用”段）。生成位置：finance-bank/lcb_keys.py 的 @gen("keys/payfe_sign_enc.pem") 与 @gen("keys/id_rsa_vendor_enc")，risks 登记在 lcb_plan.py 对应的 F(…) 行。private_key 埋设值与口令 note 不变。validate --strict 必须仍是 0 错 0 警；OpenSSH 私钥的口令核验冷缓存约 30 秒，属正常。password_reuse 的文件数相应加 2。

## finance-bank-r2-09〔可选 · minor / 一般〕certs/lcb_root_ca.crt 等 6 个文件

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **文件**：certs/lcb_root_ca.crt；certs/ebank_fullchain.pem；certs/ebank_server.p12；certs/payfe_client.pfx；certs/core_truststore.jks；配置/vpn/lanchuan-sslvpn-chenli.ovpn
- **问题**：【补充·扫描】几张证书的签发时间落在工具包默认值上（notBefore 2024-05-20 09:30）：truststore 里的衡信金融科技根CA、博睿融通支付根CA 与 VPN 配置里 chenli 的客户端证书没有传 not_before（默认 3650 天）；本行根 CA 虽然显式传了 PF.CERT_ROOT_NOT_BEFORE，但这个业务常量恰好写成 2024-05-20 09:30，与工具包 DEFAULT_DT 分秒不差，DER 同为 240520013000Z，扫描与验收无法与漏传区分。网银、手机银行网关与支付前置的证书已按业务时间签发。
- **证据**：主会话用 fmtkit.extract 抽出各文件里证书的 DER 时间核对（UTCTime 240520013000Z 即北京时间 2024-05-20 09:30，是工具包 DEFAULT_DT；340518013000Z 是默认 3650 天的到期日）。core_truststore.jks 里 3 张 CA 都是 240520013000Z 至 340518013000Z；lanchuan-sslvpn-chenli.ovpn 里的 CA 与客户端证书也只有这两个时间；ebank_server、mbank_gateway、payfe_client 叶证书是 2025–2026 年签发，不受影响。源码：lcb_keys.py 第 33–34 行 ca_certificate(…, not_before=PF.CERT_ROOT_NOT_BEFORE, days=3650)，lcb_profile.py 第 362 行 CERT_ROOT_NOT_BEFORE = d(2024, 5, 20, 9, 30)（注释“根 CA：2024-05-20 起 10 年”）；第 42、43 行与 lcb_ops.py 第 49 行没有 not_before（元数据审计与文档复核者分别指出）。语料里没有别的文件写到根 CA 的 2024-05-20 或 2034-05-18。
- **建议**：签发时间按业务时间线显式传：根 CA 用较早的 not_before（如 2021–2023 年的某一天）与 10–20 年期；叶证书各用自己的签发日（2025–2026 年，早于它在日志、交接文档、配置里第一次出现的时间）与 365 或 730 天，使其在语料时间线内有效（场景本来就是“证书过期”的除外），同一 CA 签发的叶证书 notBefore 不早于 CA。写法见 media/ops.py 第 184–191 行（ca_certificate(…, not_before=_dt.datetime(2025, 3, 5, 10, 0, 0), days=1825)）与 crypto.server_certificate / client_certificate 的 not_before、days 参数。同一张根 CA 若在多处用同一个种子重新生成（ovpn、jks、p12、fullchain 内嵌），每处都要传同样的 not_before 与 days，否则同一张 CA 会出现两个版本。证书的指纹、序列号、CN 若登记为埋设值，同步 manifest。验证：python -I scripts/residue_scan.py testdata/corpus/finance-bank --only x509_time 应为 0 命中（脚本会用 manifest 里登记的口令解开 .p12 / .pfx / .jks；自己用 fmtkit.extract 核对时也要把口令作为第 3 个参数传入，否则看不到加密 certBag 里的叶证书）；peek 打开证书确认有效期。位置：本行根 CA 改 finance-bank/lcb_profile.py 第 362 行的常量（换成另一个业务日期，如 2021–2023 年的某一天带时分；同时改该行注释与 lcb_keys.py 第 27–28 行文档字符串里的“根 CA 2024-05-20 起 10 年”；网银、网关、支付前置叶证书的日期常量不变，它们都晚于新根 CA），第 33–34 行不用改；lcb_keys.py 第 42、43 行（两家合作方根 CA，传各自更早的 not_before 与 10–20 年期）；finance-bank/lcb_ops.py 第 49 行（chenli 的 VPN 客户端证书，签发日晚于新根 CA，并与 VPN 账号开通、运维手册里的时间一致）。JKS 的条目时间戳（与证书 notBefore 无关的另一处默认值）见本行业的 finance-bank-r2-11。

## finance-bank-r2-10〔必修 · major / 严重〕keys/known_hosts_hashed

- **测试影响**：必修（标注不完整：文件里的哈希主机条目没有登记为埋设值，评测时会把正确识别算成多报）
- **问题**：【补充·扫描】known_hosts 有 6 条哈希主机条目，manifest 只登记了 3 条；第 2 条（|1|0eHIbeVavO…）、第 3 条（|1|MMyRZwYN3p…）、第 5 条（|1|Mn0WrjBtDU…）未登记，也没有“明文为”的 note。与 internet-r2-02、manufacturing-r2-01（以及上一轮的 media-11）是同一缺陷：生成代码 lcb_keys.py 的 _known_hashed 只对 for i in (0, 3, 5) 三项登记了 planted，而 6 个主机各是一个独立条目（每个条目只含一个主机，没有主机名加 IP 的两主机条目），实际条目比登记的多。generators/README.md 第 3 节第 7 条要求哈希主机条目在 planted 里写明文，上一轮按此把漏登记判为 major。
- **证据**：主会话逐行用 HMAC-SHA1（盐取自 |1|<salt>|<hash>）验证：已登记的 3 条明文与 note 一致；第 2 条 |1|0eHIbeVavO… 的明文是 payfe02.lanchuan-bank.example；第 3 条 |1|MMyRZwYN3p… 的明文是 esb01.lanchuan-bank.example；第 5 条 |1|Mn0WrjBtDU… 的明文是 loandb01.lanchuan-bank.example。全语料只有 media 的 known_hosts 是全部登记的，government 的哈希条目也全部登记（另有 2 行明文 IP）。
- **建议**：登记全部哈希主机：第 2 条明文为 payfe02.lanchuan-bank.example、第 3 条明文为 esb01.lanchuan-bank.example、第 5 条明文为 loandb01.lanchuan-bank.example，每条 P("host", <哈希串>, "第 N 条哈希主机字段", "明文为 <主机>")（沿用该文件现有的 where 写法 "第 %d 条哈希主机字段"）（主机带端口的写成 [主机]:端口，与 known_hosts 里哈希前的写法一致）。位置：finance-bank/lcb_keys.py 第 147 行（for i in (0, 3, 5) 改成遍历全部 6 条）。此条 manifest 新增 3 个 host 埋设值，属预期变化，corpus_diff 的偏离说明里写明。验证：fmtkit.validate 不核对 known_hosts 的 note，也发现不了漏登记；按“明文为 <主机>”核验哈希条目的是 python -m fmtkit._selftest.windows_check 的 sshkeygen 项（本机要有 ssh-keygen，对每个已登记的 |1| 条目用 ssh-keygen -F 查找）。所以在脚本里断言“登记的 |1| host 埋设值条数 == known_hosts 文件里 |1| 开头的行数”，再跑 validate --strict 仍 0 错 0 警，windows_check 的 sshkeygen 项该文件每条都通过。

## finance-bank-r2-11〔可选 · minor / 一般〕certs/core_truststore.jks

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【补充·扫描】certs/core_truststore.jks 里 3 个密钥库条目的创建时间戳是工具包默认值 2024-05-20 09:30:00（北京时间），与本行业 2026 年 8—12 月的业务时间线不符。这是 JKS 头部里每个条目的 8 字节毫秒时间戳，抽取文本看不到；证书类 r2 条目只改证书的 not_before，改完后条目时间戳仍是默认值，所以需要单独处理。
- **证据**：独立复核（不依赖扫描脚本）：按 JKS 格式（魔数 FEEDFEED、版本 2、3 个条目）逐条解析，条目为 lcb-root-ca、hengxin-root-ca、borui-root-ca（都是可信证书条目）；每个条目的 8 字节大端毫秒时间戳都是 1716168600000（字节 00 00 01 8f 93 9e a9 c0）= 2024-05-20T01:30:00Z = 北京时间 2024-05-20 09:30:00，正是 fmtkit.common.DEFAULT_DT。另用不解析结构的办法在原始字节里搜这 8 个字节，命中偏移 29、1258、2303，与条目数一致。全语料 12 个 JKS（25 个条目）都是这个值，没有一个传过 dt。该 JKS 里证书的 notBefore 也是默认值，已在 finance-bank-r2-09 里。
- **建议**：在 finance-bank/lcb_keys.py 第 201 行（_core_jks：crypto.jks_keystore(trusted=[("lcb-root-ca", pki["ca"]), ("hengxin-root-ca", pki["hx"]), ("borui-root-ca", pki["br"])], password=ENC["jks"], rng=rng)）上显式传 dt=<业务时间>（pki.jks_keystore 的 dt 参数：条目创建时间，naive 按 +08:00，所有条目共用这一个时间；crypto.jks_keystore 是同一个函数，fmtkit.crypto.tls_bundle 内部也是这样用 dt=not_before 的）。取值：取 2026 年内、不早于三家根 CA（lcb_keys.py 第 33、42、43 行，r2-09 修后的 notBefore）中最晚一张、且早于该 truststore 在 application.properties 等配置里第一次出现的时间的非整点时刻（lcb_util.D(...) 或 datetime 均可）；不要取 09:30:00 这种整点，也不要与证书 notBefore 同一秒（真实 keytool 的创建时间是导入当时的时刻）。这是三个都由同一个调用创建的 trustedCertEntry，条目时间戳只有一个 dt。验证：python -I scripts/residue_scan.py testdata/corpus/finance-bank --only jks_entry 应为 0 命中；或自己按 JKS 格式读条目时间戳，应落在上述区间、且不早于库内任一证书的 notBefore。manifest 的 planted、scenario 都不需要变。

## finance-bank-r2-12〔可选 · minor / 一般〕截图/ATM监控平台登录页.jpg

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【补充·扫描】ATM 监控平台登录页截图页脚写着“Copyright © 2024 恒通自助设备服务有限公司 版权所有”：年份 2024 是 images.login_screen 在没传 dt 也没传 footer 时，用工具包默认日期（DEFAULT_DT=2024-05-20）的年份推出来的，与本行业 2026 年 8—12 月的业务时间线不符（同行业的 ATM监控大屏_20261017.webp 已传 dt=2026-10-17）。年份只画在像素里，元数据与抽取文本都看不到，只有 manifest 的 ocr_text 和看图能发现。
- **证据**：manifest 的 ocr_text 含“Copyright © 2024 恒通自助设备服务有限公司 版权所有”；用 Read 看图，右下角页脚确是这一行（下面还有 TEST SAMPLE - FICTIONAL DATA）。源码：images.py 第 1174 行，footer 缺省时页脚为 'Copyright © %d %s 版权所有' % (dt.year, org)，dt 缺省取 DEFAULT_DT；finance-bank/lcb_pdfimg.py 第 321 行的调用既没有 dt 也没有 footer。对 12 个行业全部 34 处 login_screen / dashboard_screenshot 调用做 AST 审计，没传 dt 又没传 footer（或大屏没传 dt）的只有 5 处，这是其中之一（另 4 处：government g_office.py:246 与 g_images.py:140、healthcare g_slides.py:110、media office.py:556）。
- **建议**：在 finance-bank/lcb_pdfimg.py 第 321 行的 images.login_screen(…) 调用上加 dt=D(2026, 10, 12, 15, 30)（D 来自 lcb_util；取 2026 年内、早于“ATM远程维护账号开通（恒通自助）.eml”（Received 为 2026-10-12 16:48）的时刻即可，login_screen 只用 dt 的年份），页脚随之变成“Copyright © 2026 …”，其余像素与埋设值不变。不要改用 footer=，否则页脚里的单位名会消失，而 planted 里有 P("organization", ht["name"], "页脚")。manifest 的 ocr_text 由 _img() 取 art.meta["ocr_lines"]（lcb_pdfimg.py 第 239 行），会自动更新。验证：python -I scripts/residue_scan.py testdata/corpus/finance-bank --only ocr_text 在该文件应为 0 命中；peek 或看图确认页脚年份是 2026。
