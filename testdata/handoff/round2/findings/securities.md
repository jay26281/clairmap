# securities（澄观证券） 第二轮复核结果

结论：needs_fix；本轮 9 条：必修 1、可选 8（blocker 0、major 2、minor 7；续修 1、新发现 2、补充改进 6）；本轮核对本行业文件 55 个。

> 第二轮定点复核（复验上一轮 blocker / major、核对工具包新参数能消除的残留、补充扫描）：上一轮的 1 个 blocker 与 11 个 major 中 11 条已修，securities-10 部分修好：异常交易预警 csv 已按交易日、时间升序、有效证券代码重写，但 520 条里 499 条挤在 2026-09-30 一天，是修复引入的新的不真实分布（需按 21 个交易日重新分布）。另有清算核对表与同日批处理日志的数字、耗时对不上，以及缓存库时间戳、pptx 页脚日期、lcbnk、证书签发时间几项工具包默认值残留。主会话补充扫描（二进制与元数据）另补两条：known_hosts 第 4 条哈希主机漏登记（major，与 internet、manufacturing 同一缺陷），JKS 条目时间戳是工具包默认值。本清单共 9 条：blocker 0、major 2、minor 7；其中续修上一轮 1 条、新发现 2 条、补充改进 6 条。 按是否影响产品测试分级：必修 1 条（securities-r2-09），其余 8 条可选。

## securities-r2-01〔可选 · major / 严重〕合规法务/异常交易监控预警明细（2026年9月）.csv

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【续 securities-10（部分修好）；复核者另列一条同文件的新发现 major】异常交易预警明细已不再有周末、证券代码有效、按时间升序，但日期分布是修复引入的新问题：520 条预警里 499 条挤在 2026-09-30 一天，其余 14 个日期合计只有 21 条。一份月度监控导出不可能如此集中；时间戳疑似生成时溢出后被截到月末。
- **证据**：GBK 文件，520 行数据。按预警时间统计只有 15 个日期：2026-09-30 一天 499 条（09:01:04–14:58:59 连续排布），其余 09-01、03、04、07、08、09、10、11、17、21、22、23、24、29 共 21 条（每天 1–3 条）。主会话已用脚本复核。上轮要求的“只用交易日、按时间排序、证券代码用有效号段”已满足，90 个客户重复出现。
- **建议**：按 2026 年 9 月的 21 个交易日（9 月 25 日中秋休市，复核者也指出 9/25 缺席）重新分布预警时间：日均约 25 条，有工作日波动、开盘与尾盘时段偏多，周末与休市日不出现；预警类型、营业部带真实分布；保持升序与证券代码有效号段（600/601/603 等真实板块号段）。手机号、证件号、客户号等埋设值不变。生成位置：securities/text.py 第 179 行起；先查时间戳的累加或取模逻辑为何溢出到月末，再修根因，不要只截断。改后在报告修复记录里贴出按日期的计数分布。

## securities-r2-02〔可选 · minor / 一般〕清算托管/日终清算核对（2026年9月）.xlsm 等 2 个文件

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **文件**：清算托管/日终清算核对（2026年9月）.xlsm；日志/qs-app01/日终清算批处理（2026-09-24）.log
- **问题**：【新发现】清算核对表里 9 月 24 日的成交笔数与清算耗时，与同日清算批处理日志对不上。
- **证据**：xlsm 里 9/24（序列值 46289）成交笔数 3,608,360、清算耗时 210 分钟；同日批处理日志读取成交回报 1,842,317 笔，且 15:40:11 至 17:28:13 只运行约 108 分钟。
- **建议**：统一数字：核对表的 9/24 成交笔数取日志里的回报笔数（或日志改成与表一致，二者口径要写清：是否含撤单），耗时与日志的起止时间一致；其余交易日的数字保持量级一致。位置：securities/sheets.py 第 277 行起、text.py 第 374 行起。

## securities-r2-03〔可选 · minor / 一般〕信息技术部/交易运维值班交接记录（2026-10-18凌晨）.txt

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【补充·扫描】交接记录里有 printf 转义残留“%%”（主会话全语料扫描时发现，复核者未提）。
- **证据**：第 3 项“堡垒机录像磁盘使用率 91%%，周一扩容。”，抽取文本即为 91%%。
- **建议**：改成单个 %：securities/text.py 第 49 行的字符串没有经过 % 格式化，却写了 %%。改后全行业搜“%%”（排除 MobaXterm 会话文件里合法的 %%、RTF 与代码的花括号）确认无其他残留。

## securities-r2-04〔可选 · minor / 一般〕掌上澄观App/客户端缓存/cgsec_app.db

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【新发现】缓存库里 test_sample_marker.generated_at 仍是工具包默认值 2024-05-20 09:30:00，与 2026 年的场景和库内记录的时间不符。
- **证据**：test_sample_marker 表（make_sqlite 的 marker 表）的 generated_at 列为 2024-05-20 09:30:00；主会话用 sqlite3 读取暂存区语料核对。同一语料里 government 的 hotline sqlite 已传 dt，不受影响。
- **建议**：给 sqlitefmt.make_sqlite(…) 传 dt=<该缓存库的业务时间>（标记表的生成时间取 dt，默认 DEFAULT_DT；见 testdata/tools/fmtkit/sqlitefmt.py 的参数说明），取值不早于库内最近一条记录的时间。调用位置：securities/ops.py 第 596 行的 sqlitefmt.make_sqlite(tables={…})。其余表内容与埋设值不变；sqlite 文件字节本就允许跨平台不同，以内容为准验证。

## securities-r2-05〔可选 · minor / 一般〕汇报材料/2026年信息技术工作中期汇报.pptx 等 3 个文件

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **文件**：汇报材料/2026年信息技术工作中期汇报.pptx；机构业务/量化交易服务方案（客户路演版）.pptx；交易系统/切换周末指挥部看板（宏版·倒计时）.pptm
- **问题**：【补充·footer_date】幻灯片母版、版式与备注母版里缓存的页脚日期仍是工具包默认值 2024/5/20，与文档自己的 dt（2026 年）和叙事不符。这不是原清单里的缺陷，而是工具包新增 footer_date 参数后应顺带消除的残留。
- **证据**：主会话用 zipfile 扫描暂存区语料：该行业 manifest 里的全部 pptx / pptm（共 3 个）都命中，ppt/slideMasters/slideMaster1.xml、ppt/slideLayouts/slideLayout*.xml、ppt/notesMasters/notesMaster1.xml 等部件含“2024/5/20”。PowerPoint 打开时会按字段重算，但抽取文本与阅读器里看到的是缓存值。
- **建议**：在这些文件的 PptxBuilder(dt=…) 调用上传 footer_date=True，页脚与备注母版的日期随之取构建器的 dt，写成 年/月/日（不补零）；用法见 testdata/tools/README.md 第 3.3 节“写入器的可选参数”里 ooxml.pptx.PptxBuilder(footer_date=None) 一条。调用位置：securities/office.py 第 546、602、640 行的三处 PptxBuilder。只改缓存日期，幻灯片内容、manifest 条目、埋设值都不应变化；改后用 zipfile 或 peek 确认 ppt/ 下不再出现 2024/5/20。

## securities-r2-06〔可选 · minor / 一般〕数据分析/两融客户维持担保比例分布分析.ipynb

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【补充·扫描】澜川银行的单位缩写 lcbnk（工具包默认值）漏进了本行业的文件：ipynb 的 notebook 级 metadata 里测试标记的键名是 lcbnk。
- **证据**：主会话逐字节扫描暂存区语料（含 zip 成员）：除 finance-bank 外，下列文件含 lcbnk。工具包 A2 已给出参数，旧版只能靠字节替换绕开。
- **建议**：改用 A2 新参数直接写：write_ipynb(…, meta_key="test_sample")（键名用中性名，抽取与校验只看标记文字）（见 testdata/tools/README.md 第 3.3 节“写入器的可选参数”）。调用位置：securities/ops.py 第 425 行的 write_ipynb。改后全行业再搜一遍 lcbnk，应为 0 处；其余字节不变。

## securities-r2-08〔可选 · minor / 一般〕证书/ca/澄观证券内部根CA.crt 等 9 个文件

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **文件**：证书/ca/澄观证券内部根CA.crt；证书/ca/澄观证券内部根CA.cer；证书/报盘/bp-gw01-fullchain.pem；证书/报盘/bp-gw01-exchange.p12；证书/app/api.chengguan-sec.der；证书/app/api-chengguan-iis.pfx；证书/投顾/tougu-keystore.jks；远程运维/VPN/恒朔金融驻场运维.ovpn；证书/证书导入口令登记（勿外传）.txt
- **问题**：【补充·扫描】本行业的证书都用了工具包默认签发时间：根 CA 与各张叶证书的 notBefore 都是 2024-05-20 09:30（工具包 DEFAULT_DT），有效期都是默认的 3650 天（到 2034-05-18）。根 CA 与叶证书同一秒签发，叶证书 10 年期也不像真实的服务器证书；media 的证书已在 media/ops.py 里显式传 not_before（第 184–191、340–382 行），government 见 government-r2-04，本行业未改。
- **证据**：主会话用 fmtkit.extract 抽出各文件里证书的 DER 时间核对（UTCTime 240520013000Z 即北京时间 2024-05-20 09:30，是工具包 DEFAULT_DT；340518013000Z 是默认 3650 天的到期日）。这 8 个文件里出现的证书时间只有 240520013000Z 与 340518013000Z 两个，没有任何业务时间。
- **建议**：签发时间按业务时间线显式传：根 CA 用较早的 not_before（如 2021–2023 年的某一天）与 10–20 年期；叶证书各用自己的签发日（2025–2026 年，早于它在日志、交接文档、配置里第一次出现的时间）与 365 或 730 天，使其在语料时间线内有效（场景本来就是“证书过期”的除外），同一 CA 签发的叶证书 notBefore 不早于 CA。写法见 media/ops.py 第 184–191 行（ca_certificate(…, not_before=_dt.datetime(2025, 3, 5, 10, 0, 0), days=1825)）与 crypto.server_certificate / client_certificate 的 not_before、days 参数；securities/ops.py 没有 import datetime（_util.dt(月, 日, …) 固定 2026 年），写 2025 年及更早的时间要在文件头加 import datetime as _dt。同一张根 CA 若在多处用同一个种子重新生成（ovpn、jks、p12、fullchain 内嵌），每处都要传同样的 not_before 与 days，否则同一张 CA 会出现两个版本。证书的指纹、序列号、CN 若登记为埋设值，同步 manifest。验证：python -I scripts/residue_scan.py testdata/corpus/securities --only x509_time 应为 0 命中（脚本会用 manifest 里登记的口令解开 .p12 / .pfx / .jks；自己用 fmtkit.extract 核对时也要把口令作为第 3 个参数传入，否则看不到加密 certBag 里的叶证书）；peek 打开证书确认有效期。位置：securities/ops.py 第 298 行（根 CA）、第 310、326、340 行（叶证书），第 154、158 行（ovpn 内嵌的根 CA 与客户端证书）。与年检台账对齐：证书/证书导入口令登记（勿外传）.txt（庞朗 2026-09-22 更新，ops.py 第 362 行生成）写着 bp-gw01-exchange.p12 到期 2027-11、api-chengguan-iis.pfx 2027-05、tougu-keystore.jks 2027-03：这三张叶证书的 not_before 与 days 要使 notAfter 落在这三个月（bp-gw01-exchange.p12 的 2027-11 只有 2025 年 11 月签发、730 天才对得上；365 天要 2026-11 才签，晚于台账日期 2026-09-22），且 not_before 早于台账日期，不能与台账矛盾，必要时改台账。JKS 条目时间戳见 securities-r2-10。

## securities-r2-09〔必修 · major / 严重〕运维密钥/dba-闻晓舟/known_hosts

- **测试影响**：必修（标注不完整：文件里的哈希主机条目没有登记为埋设值，评测时会把正确识别算成多报）
- **问题**：【补充·扫描】known_hosts 有 4 条哈希主机条目，manifest 只登记了 3 条；第 4 条（|1|6DYO/t7kIf…）未登记，也没有“明文为”的 note。与 internet-r2-02、manufacturing-r2-01（以及上一轮的 media-11）是同一缺陷：生成代码只登记了 a.meta["hosts"] 的一部分，而第 1 组条目含主机名与 IP 两个主机，实际条目比登记的多。generators/README.md 第 3 节第 7 条要求哈希主机条目在 planted 里写明文，上一轮按此把漏登记判为 major。
- **证据**：主会话逐行用 HMAC-SHA1（盐取自 |1|<salt>|<hash>）验证：已登记的 3 条明文与 note 一致；第 4 条 |1|6DYO/t7kIf… 的明文是 qs-app01。全语料只有 media 的 known_hosts 是全部登记的，government 的哈希条目也全部登记（另有 2 行明文 IP）。
- **建议**：登记全部哈希主机：第 4 条明文为 qs-app01，每条 P("host", <哈希串>, "哈希主机字段第 N 条", "明文为 <主机>")（主机带端口的写成 [主机]:端口，与 known_hosts 里哈希前的写法一致）。位置：securities/ops.py 第 401 行（去掉 a.meta["hosts"][:3] 的切片）。此条 manifest 新增 1 个 host 埋设值，属预期变化，corpus_diff 的偏离说明里写明。验证：fmtkit.validate 不核对 known_hosts 的 note，也发现不了漏登记；按“明文为 <主机>”核验哈希条目的是 python -m fmtkit._selftest.windows_check 的 sshkeygen 项（本机要有 ssh-keygen，对每个已登记的 |1| 条目用 ssh-keygen -F 查找）。所以在脚本里断言“登记的 |1| host 埋设值条数 == known_hosts 文件里 |1| 开头的行数”，再跑 validate --strict 仍 0 错 0 警，windows_check 的 sshkeygen 项该文件每条都通过。

## securities-r2-10〔可选 · minor / 一般〕证书/投顾/tougu-keystore.jks

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【补充·扫描】证书/投顾/tougu-keystore.jks 里 2 个密钥库条目的创建时间戳是工具包默认值 2024-05-20 09:30:00（北京时间），与本行业 2026 年的业务时间线不符。这是 JKS 头部里每个条目的 8 字节毫秒时间戳，抽取文本看不到；证书类 r2 条目只改证书的 not_before，改完后条目时间戳仍是默认值，所以需要单独处理。
- **证据**：独立复核（不依赖扫描脚本）：按 JKS 格式（魔数 FEEDFEED、版本 2、2 个条目）逐条解析，条目为 tougu（私钥条目）与 cgsec-root（可信证书条目）；每个条目的 8 字节大端毫秒时间戳都是 1716168600000（字节 00 00 01 8f 93 9e a9 c0）= 2024-05-20T01:30:00Z = 北京时间 2024-05-20 09:30:00，正是 fmtkit.common.DEFAULT_DT。另用不解析结构的办法在原始字节里搜这 8 个字节，命中偏移 23、3723，与条目数一致。全语料 12 个 JKS（25 个条目）都是这个值，没有一个传过 dt。该 JKS 里证书的 notBefore 也是默认值，已在 securities-r2-08 里。
- **建议**：在 securities/ops.py 第 341–342 行（crypto.jks_keystore(private=[("tougu", tsrv, [tsrv, ca])], trusted=[("cgsec-root", ca)], password=JKS_PW, rng=r)）上显式传 dt=<业务时间>（pki.jks_keystore 的 dt 参数：条目创建时间，naive 按 +08:00，所有条目共用这一个时间；crypto.jks_keystore 是同一个函数，fmtkit.crypto.tls_bundle 内部也是这样用 dt=not_before 的）。取值：取叶证书 tsrv（ops.py 第 340 行）修后 not_before 的当天或之后几天的非整点时刻（场景：鸣栈信息部署投顾平台接入层时生成）；不要取 09:30:00 这种整点，也不要与证书 notBefore 同一秒（真实 keytool 的创建时间是导入当时的时刻）。不得早于根 CA（ops.py 第 298 行）修后的 notBefore。验证：python -I scripts/residue_scan.py testdata/corpus/securities --only jks_entry 应为 0 命中；或自己按 JKS 格式读条目时间戳，应落在上述区间、且不早于库内任一证书的 notBefore。manifest 的 planted、scenario 都不需要变。
