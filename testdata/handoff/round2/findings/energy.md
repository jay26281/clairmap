# energy（坤舆能源） 第二轮复核结果

结论：needs_fix；本轮 6 条：必修 2、可选 4（blocker 0、major 1、minor 5；续修 1、新发现 2、补充改进 3）；本轮核对本行业文件 31 个。

> 第二轮定点复核（复验上一轮 blocker / major、核对工具包新参数能消除的残留、补充扫描）：上一轮的 1 个 blocker 与 10 个 major 全部已修，只有 energy-14（minor）部分修好：2025 年度总结 pptx 的母版与版式日期已改，备注母版仍是 2024/5/20。复核时只有四条细节：这三份 pptx/pptm 的页脚日期改用工具包新参数 footer_date；值班周报 eml 的附件 charset 重复（工具包 A3 已修，重新生成即可）；巡检缓存库的标记时间是默认值；内部根 CA 与两张叶证书（ovpn 客户端证书、pms 叶证书）的签发时间是工具包默认值。主会话补充扫描（二进制与元数据）另补两条：known_hosts 第 4 条哈希主机漏登记（major，与 internet、manufacturing 同一缺陷），JKS 条目时间戳是工具包默认值。本清单共 6 条：blocker 0、major 1、minor 5；其中续修上一轮 1 条、新发现 2 条、补充改进 3 条。 按是否影响产品测试分级：必修 2 条（energy-r2-02、energy-r2-05），其余 4 条可选。

## energy-r2-01〔可选 · minor / 一般〕汇报材料/2025年度网络安全工作总结与2026年计划.pptx 等 3 个文件

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **文件**：汇报材料/2025年度网络安全工作总结与2026年计划.pptx；汇报材料/调度数据网接入改造方案（评审稿）.pptx；检修管理/A级检修启动会（宏版·自动计时）.pptm
- **问题**：【续 energy-14（部分修好，minor）】三份 pptx/pptm 的母版、版式、备注母版里缓存的日期仍是工具包默认值 2024/5/20。energy-14 要求改的母版日期，上轮只改了 2025 年度总结 pptx 的 slideMaster 与 4 个 slideLayout（已是 2025/12/31），备注母版仍是 2024/5/20；另两个文件根本没处理。这是工具包新参数 footer_date 出现之前只能用字节替换处理的残留。
- **证据**：复核者：2025年度网络安全工作总结与2026年计划.pptx 的 slideMaster 与 4 个 slideLayout 日期已是 2025/12/31，ppt/notesMasters/notesMaster1.xml 仍是 2024/5/20。主会话 zipfile 扫描：另两个文件（调度数据网接入改造方案（评审稿）.pptx、A级检修启动会（宏版·自动计时）.pptm）的 slideMaster、slideLayout*.xml、notesMaster 等 6 个部件都含 2024/5/20。
- **建议**：在这些文件的 PptxBuilder(dt=…) 调用上传 footer_date=True，页脚与备注母版的日期随之取构建器的 dt，写成 年/月/日（不补零）；用法见 testdata/tools/README.md 第 3.3 节“写入器的可选参数”里 ooxml.pptx.PptxBuilder(footer_date=None) 一条。调用位置：energy/office.py 第 741、803、842 行的三处 PptxBuilder；第 781 行 with_data(art, pptx_master_date(art.data, "2025/12/31")) 是现有的字节替换绕开写法。2025 年度总结那份已有字节替换绕开写法（energy/_util.py 的 pptx_master_date），它只改了母版与版式，漏了 ppt/notesMasters/notesMaster1.xml；改用 footer_date 后删除该绕开写法（旧值 2025/12/31 要保留的话传 footer_date="2025/12/31"，字符串会同时写入页脚与备注母版）。只改缓存日期，幻灯片内容、manifest 条目、埋设值都不应变化；改后用 zipfile 或 peek 确认 ppt/ 下不再出现 2024/5/20。

## energy-r2-02〔必修 · minor / 一般〕邮件/调度中心/调度值班周报（第37周）.eml

- **测试影响**：必修（邮件头的 charset 重复会干扰 MIME 解析；工具包 A3 已修，用新工具包重新生成即可，脚本不用改）
- **问题**：【新发现】值班周报邮件的文本附件头里 charset 参数重复且冲突（securities-17 的同类问题 securities 已修，本行业未修）。
- **证据**：附件 Content-Type 为 text/plain; charset=gbk; charset="utf-8"。
- **建议**：A3 已修：附件 content_type 已含 charset= 时不再追加第二个 charset 参数（testdata/tools/README.md 第 3.3 节“写入器的可选参数”里 mail.eml 一条）。用新工具包重新生成即可；确认附件 Content-Type 只剩一个 charset，且与附件字节的实际编码一致（GBK 字节声明 gbk）。若脚本里为绕开此缺陷改过调用方式，改回直接写法。位置：energy/mailarc.py 第 171 行的 M.eml(…)。

## energy-r2-03〔可选 · minor / 一般〕巡检App/客户端缓存/patrol_cache.db

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【新发现】缓存库里 test_sample_marker.generated_at 仍是工具包默认值 2024-05-20 09:30:00，与 2026 年的场景和库内记录的时间不符。
- **证据**：test_sample_marker 表（make_sqlite 的 marker 表）的 generated_at 列为 2024-05-20 09:30:00；主会话用 sqlite3 读取暂存区语料核对。同一语料里 government 的 hotline sqlite 已传 dt，不受影响。
- **建议**：给 sqlitefmt.make_sqlite(…) 传 dt=<该缓存库的业务时间>（标记表的生成时间取 dt，默认 DEFAULT_DT；见 testdata/tools/fmtkit/sqlitefmt.py 的参数说明），取值不早于库内最近一条记录的时间。调用位置：energy/ops.py 第 678 行的 sqlitefmt.make_sqlite(tables={…})。其余表内容与埋设值不变；sqlite 文件字节本就允许跨平台不同，以内容为准验证。

## energy-r2-04〔可选 · minor / 一般〕证书/ca/坤舆能源内部根CA.crt 等 7 个文件

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **文件**：证书/ca/坤舆能源内部根CA.crt；证书/ca/坤舆能源内部根CA.cer；证书/vpn/vpn-fullchain.pem；证书/vpn/vpn-portal.p12；证书/erp/erp-iis.pfx；证书/pms/keystore.jks；远程运维/VPN/坤舆能源远程运维.ovpn
- **问题**：【补充·扫描】内部根 CA 与两张叶证书（ovpn 里许文杰的客户端证书、pms 的 Tomcat 叶证书）用的是工具包默认签发时间：notBefore 2024-05-20 09:30（工具包 DEFAULT_DT）、默认 3650 天；只有 erp（2026-03-10 起）与 vpn（2026-08-20 起）两张叶证书已按业务时间签发。根 CA 在 2024 年签发本身说得通，但这是工具包默认值，按本轮第 5 节“本轮另加四条”的第 2 条要显式传。
- **证据**：主会话用 fmtkit.extract 抽出各文件里证书的 DER 时间核对（UTCTime 240520013000Z 即北京时间 2024-05-20 09:30，是工具包 DEFAULT_DT；340518013000Z 是默认 3650 天的到期日）。这 7 个文件里的根 CA 都是 240520013000Z 至 340518013000Z；远程运维/VPN/坤舆能源远程运维.ovpn 内嵌的客户端证书（xu.wenjie@lantuo-power.example）与 证书/pms/keystore.jks 里的叶证书（CN=pms.kunyu-energy.example，用 manifest 登记的口令解开才看得到）也是这两个时间；erp 与 vpn 叶证书是 260310010000Z、260820010000Z 起，不受影响（文档复核者补充）。
- **建议**：签发时间按业务时间线显式传：根 CA 用较早的 not_before（如 2021–2023 年的某一天）与 10–20 年期；叶证书各用自己的签发日（2025–2026 年，早于它在日志、交接文档、配置里第一次出现的时间）与 365 或 730 天，使其在语料时间线内有效（场景本来就是“证书过期”的除外），同一 CA 签发的叶证书 notBefore 不早于 CA。写法见 media/ops.py 第 184–191 行（ca_certificate(…, not_before=_dt.datetime(2025, 3, 5, 10, 0, 0), days=1825)）与 crypto.server_certificate / client_certificate 的 not_before、days 参数。同一张根 CA 若在多处用同一个种子重新生成（ovpn、jks、p12、fullchain 内嵌），每处都要传同样的 not_before 与 days，否则同一张 CA 会出现两个版本。证书的指纹、序列号、CN 若登记为埋设值，同步 manifest。验证：python -I scripts/residue_scan.py testdata/corpus/energy --only x509_time 应为 0 命中（脚本会用 manifest 里登记的口令解开 .p12 / .pfx / .jks；自己用 fmtkit.extract 核对时也要把口令作为第 3 个参数传入，否则看不到加密 certBag 里的叶证书）；peek 打开证书确认有效期。本行业要改四处：energy/ops.py 第 377 行（根 CA）与第 224 行（ovpn 内嵌的同一张根 CA）传同样的 not_before 与 days，且早于叶证书的 2026-03-10；第 229 行 ovpn 的客户端证书传 not_before（2026 年，早于这份 ovpn 发给澜拓电力的时间）与 days；第 421 行 pms 叶证书传 not_before（2025–2026 年）与 days，不得早于新的根 CA。JKS 的条目时间戳（与证书 notBefore 无关的另一处默认值）见本行业的 energy-r2-06。

## energy-r2-05〔必修 · major / 严重〕运维密钥/bastion/known_hosts

- **测试影响**：必修（标注不完整：文件里的哈希主机条目没有登记为埋设值，评测时会把正确识别算成多报）
- **问题**：【补充·扫描】known_hosts 有 4 条哈希主机条目，manifest 只登记了 3 条；第 4 条（|1|DkQiagfU+n…）未登记，也没有“明文为”的 note。与 internet-r2-02、manufacturing-r2-01（以及上一轮的 media-11）是同一缺陷：生成代码只登记了 a.meta["hosts"] 的一部分，而第 1 组条目含主机名与 IP 两个主机，实际条目比登记的多。generators/README.md 第 3 节第 7 条要求哈希主机条目在 planted 里写明文，上一轮按此把漏登记判为 major。
- **证据**：主会话逐行用 HMAC-SHA1（盐取自 |1|<salt>|<hash>）验证：已登记的 3 条明文与 note 一致；第 4 条 |1|DkQiagfU+n… 的明文是 patrol.kunyu-energy.example。全语料只有 media 的 known_hosts 是全部登记的，government 的哈希条目也全部登记（另有 2 行明文 IP）。
- **建议**：登记全部哈希主机：第 4 条明文为 patrol.kunyu-energy.example，每条 P("host", <哈希串>, "哈希主机字段第 N 条", "明文为 <主机>")（主机带端口的写成 [主机]:端口，与 known_hosts 里哈希前的写法一致）。位置：energy/ops.py 第 482 行（去掉 a.meta["hosts"][:3] 的切片）。此条 manifest 新增 1 个 host 埋设值，属预期变化，corpus_diff 的偏离说明里写明。验证：fmtkit.validate 不核对 known_hosts 的 note，也发现不了漏登记；按“明文为 <主机>”核验哈希条目的是 python -m fmtkit._selftest.windows_check 的 sshkeygen 项（本机要有 ssh-keygen，对每个已登记的 |1| 条目用 ssh-keygen -F 查找）。所以在脚本里断言“登记的 |1| host 埋设值条数 == known_hosts 文件里 |1| 开头的行数”，再跑 validate --strict 仍 0 错 0 警，windows_check 的 sshkeygen 项该文件每条都通过。

## energy-r2-06〔可选 · minor / 一般〕证书/pms/keystore.jks

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【补充·扫描】证书/pms/keystore.jks 里 2 个密钥库条目的创建时间戳是工具包默认值 2024-05-20 09:30:00（北京时间），与本行业 2026 年的业务时间线不符。这是 JKS 头部里每个条目的 8 字节毫秒时间戳，抽取文本看不到；证书类 r2 条目只改证书的 not_before，改完后条目时间戳仍是默认值，所以需要单独处理。
- **证据**：独立复核（不依赖扫描脚本）：按 JKS 格式（魔数 FEEDFEED、版本 2、2 个条目）逐条解析，条目为 tomcat（私钥条目）与 kunyu-root（可信证书条目）；每个条目的 8 字节大端毫秒时间戳都是 1716168600000（字节 00 00 01 8f 93 9e a9 c0）= 2024-05-20T01:30:00Z = 北京时间 2024-05-20 09:30:00，正是 fmtkit.common.DEFAULT_DT。另用不解析结构的办法在原始字节里搜这 8 个字节，命中偏移 24、3645，与条目数一致。全语料 12 个 JKS（25 个条目）都是这个值，没有一个传过 dt。该 JKS 里证书的 notBefore 也是默认值，已在 energy-r2-04 里。
- **建议**：在 energy/ops.py 第 422–423 行（crypto.jks_keystore(private=[("tomcat", psrv, [psrv, ca])], trusted=[("kunyu-root", ca)], password=JKS_PW, rng=r)）上显式传 dt=<业务时间>（pki.jks_keystore 的 dt 参数：条目创建时间，naive 按 +08:00，所有条目共用这一个时间；crypto.jks_keystore 是同一个函数，fmtkit.crypto.tls_bundle 内部也是这样用 dt=not_before 的）。取值：取叶证书 psrv（ops.py 第 421 行）修后 not_before 的当天或之后几天的非整点时刻（场景只说生产管理系统 Tomcat 的密钥库，没有更早的年份）；不要取 09:30:00 这种整点，也不要与证书 notBefore 同一秒（真实 keytool 的创建时间是导入当时的时刻）。不得早于根 CA（ops.py 第 377 行）修后的 notBefore。验证：python -I scripts/residue_scan.py testdata/corpus/energy --only jks_entry 应为 0 命中；或自己按 JKS 格式读条目时间戳，应落在上述区间、且不早于库内任一证书的 notBefore。manifest 的 planted、scenario 都不需要变。
