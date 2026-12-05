# insurance（恒岳人寿） 第二轮复核结果

结论：needs_fix；本轮 10 条：必修 2、可选 8（blocker 0、major 1、minor 9；续修 0、新发现 5、补充改进 5）；本轮核对本行业文件 38 个。

> 第二轮定点复核（复验上一轮 blocker / major、核对工具包新参数能消除的残留、补充扫描）：上一轮的 2 个 blocker 与 5 个 major、其余 minor 全部确认已修，没有需要续修的 major。本轮是细节级残留：日终批处理日志收尾校验的数字与前面步骤合计不符、现金流字段导出表的日期自相矛盾、域账号导出的 employeeID 是等差序列、电销质检周报 eml 的 charset 重复；另外是工具包默认值漏进内容（缓存库时间戳、pptx 页脚日期、lcbnk 缩写、证书签发时间）。主会话补充扫描（二进制与元数据）另补两条：known_hosts 第 4 条哈希主机漏登记（major，与 internet、manufacturing 同一缺陷），JKS 条目时间戳是工具包默认值；证书签发时间一条补上了口令登记表里照默认证书写的到期日。本清单共 10 条：blocker 0、major 1、minor 9；其中续修上一轮 0 条、新发现 5 条、补充改进 5 条。 按是否影响产品测试分级：必修 2 条（insurance-r2-03、insurance-r2-10），其余 8 条可选。

## insurance-r2-01〔可选 · minor / 一般〕日志/core-batch/eod_20260718.log

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【新发现】日终批处理日志收尾的 CHK 校验数字与前面各步骤的合计不符（insurance-05 的残留）。
- **证据**：收尾“CHK 日终校验：有效保单 1805867 张、当日批单 48213 笔、应收 2080 笔…与账务一致”，但前面步骤累计：保全批单生效共 18934 笔、续期应收生成共 20163 笔；“影像索引 9158 条”对影像索引同步步骤的 13373 笔。
- **建议**：收尾校验的数字由前面各步骤的累计值生成（保全批单 18934、续期应收 20163、影像索引 13373 或改步骤数字使两处一致），不再手写；“有效保单”总量可保留但要与同日其他文件的口径一致。位置：insurance/text.py 第 352 行起。

## insurance-r2-02〔可选 · minor / 一般〕精算部/保单级现金流数据字段导出.tsv

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【新发现】（insurance-04 的残留）现金流字段导出的表头日期与样例值自相矛盾。
- **证据**：表头写“导出 2026-04-10”“评估日 2026-06-30”，导出日期早于评估日；样例行 issue_date=2026-09-01 晚于评估日，却已累计缴费 prem_paid=39300（3 期）、paid_to_date=2027-09-01、cash_value=28762.35。
- **建议**：统一时间：导出日期晚于评估日（如评估日 2026-06-30、导出 2026-07-10）；样例保单的 issue_date 取评估日之前，prem_paid、paid_to_date、cash_value 由 issue_date、缴费频次和评估日推出，三者互相一致。位置：insurance/text.py 第 268 行起。

## insurance-r2-03〔必修 · minor / 一般〕邮件/电销中心/电销质检周报（第42周）.eml

- **测试影响**：必修（邮件头的 charset 重复会干扰 MIME 解析；工具包 A3 已修，用新工具包重新生成即可，脚本不用改）
- **问题**：【新发现】质检周报邮件的 CSV 附件头里 charset 参数重复且冲突（与 energy 同一缺陷）。
- **证据**：CSV 附件 Content-Type 为 text/csv; charset=gbk; charset="utf-8"。
- **建议**：A3 已修：附件 content_type 已含 charset= 时不再追加第二个 charset 参数（testdata/tools/README.md 第 3.3 节“写入器的可选参数”里 mail.eml 一条）。用新工具包重新生成即可；确认附件 Content-Type 只剩一个 charset，且与附件字节的实际编码一致（GBK 字节声明 gbk）。若脚本里为绕开此缺陷改过调用方式，改回直接写法。位置：insurance/mailarc.py 第 170 行的 M.eml(…)。

## insurance-r2-04〔可选 · minor / 一般〕信息技术部/域账号导出（2026-04-30）.txt

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【新发现】域账号导出里 employeeID 是严格等差序列，一眼可见是生成的。
- **证据**：employeeID 每行 +53：HY201507、HY201560、HY201613、HY201666 … HY202037。
- **建议**：工号按入职年份分段、同一年内顺序不等距（有离职造成的空号），部门与工号前段大致对应；保持 manifest 里已埋设的账号、手机号、邮箱不变。位置：insurance/text.py 第 69 行起。

## insurance-r2-05〔可选 · minor / 一般〕展业App/客户端缓存/zhanye_cache.db

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【新发现】缓存库里 test_sample_marker.generated_at 仍是工具包默认值 2024-05-20 09:30:00，与 2026 年的场景和库内记录的时间不符。
- **证据**：test_sample_marker 表（make_sqlite 的 marker 表）的 generated_at 列为 2024-05-20 09:30:00；主会话用 sqlite3 读取暂存区语料核对。同一语料里 government 的 hotline sqlite 已传 dt，不受影响。
- **建议**：给 sqlitefmt.make_sqlite(…) 传 dt=<该缓存库的业务时间>（标记表的生成时间取 dt，默认 DEFAULT_DT；见 testdata/tools/fmtkit/sqlitefmt.py 的参数说明），取值不早于库内最近一条记录的时间。调用位置：insurance/ops.py 第 619 行的 sqlitefmt.make_sqlite(tables={…})。其余表内容与埋设值不变；sqlite 文件字节本就允许跨平台不同，以内容为准验证。

## insurance-r2-06〔可选 · minor / 一般〕信息技术部/汇报材料/2025年度信息科技工作总结与2026年规划.pptx 等 3 个文件

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **文件**：信息技术部/汇报材料/2025年度信息科技工作总结与2026年规划.pptx；电销中心/2026年三季度电销质检报告.pptx；个险事业部/2026年四季度个险冲刺启动会（宏版·倒计时）.pptm
- **问题**：【补充·footer_date】幻灯片母版、版式与备注母版里缓存的页脚日期仍是工具包默认值 2024/5/20，与文档自己的 dt（2026 年）和叙事不符。这不是原清单里的缺陷，而是工具包新增 footer_date 参数后应顺带消除的残留。
- **证据**：主会话用 zipfile 扫描暂存区语料：该行业 manifest 里的全部 pptx / pptm（共 3 个）都命中，ppt/slideMasters/slideMaster1.xml、ppt/slideLayouts/slideLayout*.xml、ppt/notesMasters/notesMaster1.xml 等部件含“2024/5/20”。PowerPoint 打开时会按字段重算，但抽取文本与阅读器里看到的是缓存值。
- **建议**：在这些文件的 PptxBuilder(dt=…) 调用上传 footer_date=True，页脚与备注母版的日期随之取构建器的 dt，写成 年/月/日（不补零）；用法见 testdata/tools/README.md 第 3.3 节“写入器的可选参数”里 ooxml.pptx.PptxBuilder(footer_date=None) 一条。调用位置：insurance/office.py 第 552、608、655 行的三处 PptxBuilder。只改缓存日期，幻灯片内容、manifest 条目、埋设值都不应变化；改后用 zipfile 或 peek 确认 ppt/ 下不再出现 2024/5/20。

## insurance-r2-07〔可选 · minor / 一般〕远程运维/Navicat/代理人与电销数据库连接.ncx 等 2 个文件

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **文件**：远程运维/Navicat/代理人与电销数据库连接.ncx；精算部/经验分析/2026年退保率经验分析.ipynb
- **问题**：【补充·扫描】澜川银行的单位缩写 lcbnk（工具包默认值）漏进了本行业的文件：Navicat .ncx 的 SettingsSavePath 写成 C:\Users\lcbnk\Documents\Navicat\…；ipynb 的 notebook 级 metadata 里测试标记的键名是 lcbnk。
- **证据**：主会话逐字节扫描暂存区语料（含 zip 成员）：除 finance-bank 外，下列文件含 lcbnk。工具包 A2 已给出参数，旧版只能靠字节替换绕开。
- **建议**：改用 A2 新参数直接写：write_navicat_ncx(…, win_user=<本单位运维人员的 Windows 用户名>)；write_ipynb(…, meta_key="test_sample")（键名用中性名，抽取与校验只看标记文字）（见 testdata/tools/README.md 第 3.3 节“写入器的可选参数”）。调用位置：insurance/ops.py 第 295 行的 write_navicat_ncx、第 447 行的 write_ipynb。改后全行业再搜一遍 lcbnk，应为 0 处；其余字节不变。

## insurance-r2-09〔可选 · minor / 一般〕证书/ca/恒岳人寿内部根CA.crt 等 9 个文件

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **文件**：证书/ca/恒岳人寿内部根CA.crt；证书/ca/恒岳人寿内部根CA.cer；证书/med-gw/med-gw-fullchain.pem；证书/med-gw/med-gw.hengyue-life.p12；证书/core-portal/portal.hengyue-life.der；证书/core-portal/core-portal-iis.pfx；证书/reins/keystore.jks；远程运维/VPN/恒岳人寿外包远程运维.ovpn；证书/证书导入口令（勿外传）.txt
- **问题**：【补充·扫描】本行业的证书都用了工具包默认签发时间：根 CA 与各张叶证书的 notBefore 都是 2024-05-20 09:30（工具包 DEFAULT_DT），有效期都是默认的 3650 天（到 2034-05-18）。根 CA 与叶证书同一秒签发，叶证书 10 年期也不像真实的服务器证书；media 的证书已在 media/ops.py 里显式传 not_before（第 184–191、340–382 行），government 见 government-r2-04，本行业未改。
- **证据**：主会话用 fmtkit.extract 抽出各文件里证书的 DER 时间核对（UTCTime 240520013000Z 即北京时间 2024-05-20 09:30，是工具包 DEFAULT_DT；340518013000Z 是默认 3650 天的到期日）。这 8 个文件里出现的证书时间只有 240520013000Z 与 340518013000Z 两个，没有任何业务时间。
- **建议**：签发时间按业务时间线显式传：根 CA 用较早的 not_before（如 2021–2023 年的某一天）与 10–20 年期；叶证书各用自己的签发日（2025–2026 年，早于它在日志、交接文档、配置里第一次出现的时间）与 365 或 730 天，使其在语料时间线内有效（场景本来就是“证书过期”的除外），同一 CA 签发的叶证书 notBefore 不早于 CA。写法见 media/ops.py 第 184–191 行（ca_certificate(…, not_before=_dt.datetime(2025, 3, 5, 10, 0, 0), days=1825)）与 crypto.server_certificate / client_certificate 的 not_before、days 参数；insurance/ops.py 没有 import datetime（_util.dt(月, 日, …) 固定 2026 年），写 2025 年及更早的时间要在文件头加 import datetime as _dt。同一张根 CA 若在多处用同一个种子重新生成（ovpn、jks、p12、fullchain 内嵌），每处都要传同样的 not_before 与 days，否则同一张 CA 会出现两个版本。证书的指纹、序列号、CN 若登记为埋设值，同步 manifest。验证：python -I scripts/residue_scan.py testdata/corpus/insurance --only x509_time 应为 0 命中（脚本会用 manifest 里登记的口令解开 .p12 / .pfx / .jks；自己用 fmtkit.extract 核对时也要把口令作为第 3 个参数传入，否则看不到加密 certBag 里的叶证书）；peek 打开证书确认有效期。位置：insurance/ops.py 第 314 行（根 CA）、第 327、344、358 行（叶证书），第 174 行（ovpn 内嵌的同一张根 CA）。登记表：证书/证书导入口令（勿外传）.txt（程立航 2026-06-03 登记，insurance/ops.py 第 380 行生成）现在写着 med-gw p12 与 core-portal pfx“有效期至 2034-05-18”。这两处日期不是手写的：insurance/ops.py 第 340、354、382–385 行用 srv、esrv 的 meta["not_after"] 格式化出来，证书的 not_before 与 days 改好后文字自动跟着变，不需要手工同步（上一轮 insurance-23 就是这样改的）；只要保证这两张叶证书的 not_before 早于登记日 2026-06-03。这两处日期没有作为埋设值登记，不用动 manifest；corpus_diff 里这个 txt 的变化写进偏离说明。JKS 的条目时间戳（与证书 notBefore 无关的另一处默认值）见本行业的 insurance-r2-11。

## insurance-r2-10〔必修 · major / 严重〕运维密钥/bastion/known_hosts

- **测试影响**：必修（标注不完整：文件里的哈希主机条目没有登记为埋设值，评测时会把正确识别算成多报）
- **问题**：【补充·扫描】known_hosts 有 4 条哈希主机条目，manifest 只登记了 3 条；第 4 条（|1|dQSdTL8iCX…）未登记，也没有“明文为”的 note。与 internet-r2-02、manufacturing-r2-01（以及上一轮的 media-11）是同一缺陷：生成代码只登记了 a.meta["hosts"] 的一部分，而第 1 组条目含主机名与 IP 两个主机，实际条目比登记的多。generators/README.md 第 3 节第 7 条要求哈希主机条目在 planted 里写明文，上一轮按此把漏登记判为 major。
- **证据**：主会话逐行用 HMAC-SHA1（盐取自 |1|<salt>|<hash>）验证：已登记的 3 条明文与 note 一致；第 4 条 |1|dQSdTL8iCX… 的明文是 zhanye.hengyue-life.example。全语料只有 media 的 known_hosts 是全部登记的，government 的哈希条目也全部登记（另有 2 行明文 IP）。
- **建议**：登记全部哈希主机：第 4 条明文为 zhanye.hengyue-life.example，每条 P("host", <哈希串>, "哈希主机字段第 N 条", "明文为 <主机>")（主机带端口的写成 [主机]:端口，与 known_hosts 里哈希前的写法一致）。位置：insurance/ops.py 第 420 行（去掉 a.meta["hosts"][:3] 的切片）。此条 manifest 新增 1 个 host 埋设值，属预期变化，corpus_diff 的偏离说明里写明。验证：fmtkit.validate 不核对 known_hosts 的 note，也发现不了漏登记；按“明文为 <主机>”核验哈希条目的是 python -m fmtkit._selftest.windows_check 的 sshkeygen 项（本机要有 ssh-keygen，对每个已登记的 |1| 条目用 ssh-keygen -F 查找）。所以在脚本里断言“登记的 |1| host 埋设值条数 == known_hosts 文件里 |1| 开头的行数”，再跑 validate --strict 仍 0 错 0 警，windows_check 的 sshkeygen 项该文件每条都通过。

## insurance-r2-11〔可选 · minor / 一般〕证书/reins/keystore.jks

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【补充·扫描】证书/reins/keystore.jks 里 2 个密钥库条目的创建时间戳是工具包默认值 2024-05-20 09:30:00（北京时间），与本行业 2026 年的业务时间线不符。这是 JKS 头部里每个条目的 8 字节毫秒时间戳，抽取文本看不到；证书类 r2 条目只改证书的 not_before，改完后条目时间戳仍是默认值，所以需要单独处理。
- **证据**：独立复核（不依赖扫描脚本）：按 JKS 格式（魔数 FEEDFEED、版本 2、2 个条目）逐条解析，条目为 tomcat（私钥条目）与 hengyue-root（可信证书条目）；每个条目的 8 字节大端毫秒时间戳都是 1716168600000（字节 00 00 01 8f 93 9e a9 c0）= 2024-05-20T01:30:00Z = 北京时间 2024-05-20 09:30:00，正是 fmtkit.common.DEFAULT_DT。另用不解析结构的办法在原始字节里搜这 8 个字节，命中偏移 24、3680，与条目数一致。全语料 12 个 JKS（25 个条目）都是这个值，没有一个传过 dt。该 JKS 里证书的 notBefore 也是默认值，已在 insurance-r2-09 里。
- **建议**：在 insurance/ops.py 第 359–360 行（crypto.jks_keystore(private=[("tomcat", psrv, [psrv, ca])], trusted=[("hengyue-root", ca)], password=JKS_PW, rng=r)）上显式传 dt=<业务时间>（pki.jks_keystore 的 dt 参数：条目创建时间，naive 按 +08:00，所有条目共用这一个时间；crypto.jks_keystore 是同一个函数，fmtkit.crypto.tls_bundle 内部也是这样用 dt=not_before 的）。取值：取叶证书 psrv（ops.py 第 358 行）修后 not_before 的当天或之后几天的非整点时刻（场景：云帆为泰衡再保数据交换部署再保系统 HTTPS 时生成）；不要取 09:30:00 这种整点，也不要与证书 notBefore 同一秒（真实 keytool 的创建时间是导入当时的时刻）。不得早于根 CA（ops.py 第 314 行）修后的 notBefore。验证：python -I scripts/residue_scan.py testdata/corpus/insurance --only jks_entry 应为 0 命中；或自己按 JKS 格式读条目时间戳，应落在上述区间、且不早于库内任一证书的 notBefore。manifest 的 planted、scenario 都不需要变。
