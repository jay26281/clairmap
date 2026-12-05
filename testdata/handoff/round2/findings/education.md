# education（临澜理工） 第二轮复核结果

结论：needs_fix；本轮 11 条：必修 1、可选 10（blocker 0、major 3、minor 8；续修 1、新发现 3、补充改进 7）；本轮核对本行业文件 40 个。

> 第二轮定点复核（复验上一轮 blocker / major、核对工具包新参数能消除的残留、补充扫描）：上一轮的 1 个 blocker 与 4 个 major 中 4 条已修，education-04（网络中心值班日志）部分修好：日志已重写，有班次、事件链与昼夜曲线，但按“周期性统计行不占大半”的口径仍偏模板（重复模板句占 73%，且无故障单号），借调人员的日期与值班表也对不上。本轮暴露了一条新的 major：宿舍按性别分楼后，新生名单姓名与性别随机错配（约 47%）。minor 有缓报到扫描件与名单对不上、助学金出生年份偏宽，以及 lcbnk、缓存库时间戳、页脚日期、证书签发时间等工具包默认值。主会话补充扫描（二进制与元数据）另补三条：known_hosts 第 4 条哈希主机漏登记（major），JKS 条目时间戳是工具包默认值，驻场 VPN 的 ovpn 内嵌的是虚构 PEM 块。本清单共 11 条：blocker 0、major 3、minor 8；其中续修上一轮 1 条、新发现 3 条、补充改进 7 条。 按是否影响产品测试分级：必修 1 条（education-r2-10），其余 10 条可选。

## education-r2-01〔可选 · major / 严重〕网络中心/网络中心值班日志（2026年9月1日-9月10日）.log

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【续 education-04（部分修好）】值班日志（GB18030，229 行）已重写：9/1–9/10 共 10 天与文件名一致，白/晚/夜三班交接，在线人数昼夜曲线，“私接交换机环路—关端口—恢复—约谈”事件前后呼应；ecard ERRORLOG 的备份页数也已单调增长。但按 testdata-fix-requirements.md 第 6 节第 4 条（周期性统计行不能占日志的大半）仍偏模板，借调人员的日期与值班表也有矛盾。
- **证据**：按句式归一后，重复 ≥ 5 次的模板句占 167/228 行（73%），事件类唯一行约 56 行（25%）；事件行里只有备件采购申请号 XK-BJ-0902-07，没有故障单号（这只是建议补，不算缺陷）；9/8 14:15 那行写“下周起值班表调整：周博文借调”，即 9/14 起，核实无误；9/8 记录周博文借调并与交接说明（9/14 起）吻合，但 9/9–9/10 的值班记录里已经没有周博文，而他的借调自 9/14 才开始。
- **建议**：① 把周期性统计行（在线人数、BGP 心跳、AP 离线、Portal 排队、出口带宽等）降到不超过日志的一半：减少重复频次或改为每班一条汇总，并把空出的篇幅换成真实事件（掉线—派单—处理—恢复、变更窗口、巡检发现、值班交接问答、与工单系统的往来），事件行可带故障单号（建议项，非必须；若加，编号口径要与同日其他文件一致）。② 周博文：9/9–9/13 的值班记录仍应有他（或把借调起始日改到 9/8 之后并同步 网络中心/校园网认证系统交接说明（周博文→陈思远）.docx 与其他引用借调日期的文件）。③ 保持文件名日期范围、昼夜曲线与已修好的事件链不变。位置：education/text.py 第 304 行起。验证：脚本里统计模板句占比并写进修复记录。

## education-r2-02〔可选 · major / 严重〕学生工作处/2026级本科新生报到名单（含宿舍分配）.xlsx

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【新发现】本轮把宿舍按性别分楼之后，姓名与性别互不相关的问题暴露出来（与 healthcare-04 同类，education 上轮 findings 未列，也未修）。
- **证据**：对 540 人里姓名含明显性别字的 392 人核对（按偏男、偏女两套常用字判定），约 185 人（47%）与性别列相反；名单里身份证第 17 位与性别列、宿舍楼栋性别全部一致，错配只在姓名：女生楼里有 朱涛刚（西15号楼）、徐宇杰（东8号楼）、冯国文（东7号楼）等男性化姓名，男生楼里有 徐怡子（西10号楼）、秦玲静（西14号楼）、曾平艳（东6号楼）等女性化姓名。
- **建议**：根因：工具包 fmtkit/ids.py 的 person_name(rng) 从同一个字池里随机取名（GIVEN 池男女混放），脚本再按身份证第 17 位定性别，两者互不相关。工具包已新增 ids.person_name(rng, sex=…)（testdata/tools/README.md 第 3.3 节“取值函数的可选参数”）：先定性别，再用 ids.person_name(rng, sex=性别) 取名，身份证用 ids.id_card(rng, birth=…, male=(性别 == "男"))；不要在行业脚本里另造字池；身份证第 17 位与性别列保持一致（现有已一致）；已作为 person 埋设值固定下来的姓名与证件号不变。位置：education/sheets.py 第 41 行起生成新生名单处。改动后宿舍按性别分楼、同屋同性别的上轮成果必须保持；与该名单有关联的其他文件（缓报到扫描件、助学金名单等）的姓名若引用同一数据源，需一并核对。

## education-r2-03〔可选 · minor / 一般〕扫描件/缓报到新生身份证复印件汇总（学工办）.jpg

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【新发现】复印件汇总里的 12 名缓报到新生，在报到名单 xlsx 里都不存在。
- **证据**：汇总图里 12 名学生（学号 202631010007…、身份证 610113200701027917 等）在 学生工作处/2026级本科新生报到名单（含宿舍分配）.xlsx 中查不到；名单里 11 名“未报到”的学生是另外的人，名单应报到数 540 即全体。另有学号冲突：汇总图第 09 行 王新新 的学号 202631010015，在报到名单里属于 尹晓雪（身份证 62010220080815197X），同一学号对应两个人。
- **建议**：二选一：A. 汇总图里的 12 人取自报到名单里状态为“未报到/缓报到”的学生（学号、身份证、姓名一致）；B. 名单里增加这 12 人（并保持应报到数、宿舍分配的口径）。图上的埋设值与 manifest 同步，ocr_text 取 art.meta["ocr_lines"]。位置：education/pdfimg.py 第 498 行起。

## education-r2-04〔可选 · minor / 一般〕学生工作处/资助中心/2026年秋季国家助学金发放名单（加密）.zip

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【新发现】（education-02 的残留）发放名单里个别学生出生年份与年级对不上，年龄分布偏宽。
- **证据**：成员 CSV 中 3 名 2023 级学生出生于 2007 年（入学仅 16 岁），2025 级有 2004 年生（21 岁入学）。核实：成员 CSV 共 36 名学生，2023/2024/2025 三个年级与出生年 2004–2007 的 12 种组合各恰好 3 人，是机械轮转，年龄与年级没有业务对应。
- **建议**：按年级取出生年份：本科新生多数 2005–2008 年生入学（18 岁上下），个别复读或提前入学可以有，但同年级不应出现 16 岁与 21 岁并存；改后核对该 zip 的口令 note“用于打开 …”与 manifest 不变。位置：education/mailarc.py 第 18 行起（ENC_ZIP）。

## education-r2-06〔可选 · minor / 一般〕招生办/数据分析/2026年各省录取分数分析.ipynb

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【补充·扫描】澜川银行的单位缩写 lcbnk（工具包默认值）漏进了本行业的文件：ipynb 的 notebook 级 metadata 里测试标记的键名是 lcbnk。
- **证据**：主会话逐字节扫描暂存区语料（含 zip 成员）：除 finance-bank 外，下列文件含 lcbnk。工具包 A2 已给出参数，旧版只能靠字节替换绕开。
- **建议**：改用 A2 新参数直接写：write_ipynb(…, meta_key="test_sample")（键名用中性名，抽取与校验只看标记文字）（见 testdata/tools/README.md 第 3.3 节“写入器的可选参数”）。调用位置：education/ops.py 第 475 行的 write_ipynb。改后全行业再搜一遍 lcbnk，应为 0 处；其余字节不变。

## education-r2-07〔可选 · minor / 一般〕信息化办公室/掌上临澜App/客户端缓存/lut_campus.db

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【补充·扫描】缓存库里 test_sample_marker.generated_at 仍是工具包默认值 2024-05-20 09:30:00，与 2026 年的场景和库内记录的时间不符。
- **证据**：test_sample_marker 表（make_sqlite 的 marker 表）的 generated_at 列为 2024-05-20 09:30:00；主会话用 sqlite3 读取暂存区语料核对。同一语料里 government 的 hotline sqlite 已传 dt，不受影响。
- **建议**：给 sqlitefmt.make_sqlite(…) 传 dt=<该缓存库的业务时间>（标记表的生成时间取 dt，默认 DEFAULT_DT；见 testdata/tools/fmtkit/sqlitefmt.py 的参数说明），取值不早于库内最近一条记录的时间。调用位置：education/ops.py 第 646 行的 sqlitefmt.make_sqlite(tables={…})。其余表内容与埋设值不变；sqlite 文件字节本就允许跨平台不同，以内容为准验证。

## education-r2-08〔可选 · minor / 一般〕信息化办公室/2026年网络安全工作汇报（校领导班子会）.pptx 等 3 个文件

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **文件**：信息化办公室/2026年网络安全工作汇报（校领导班子会）.pptx；网络中心/宿舍区网络改造方案（评审稿）.pptx；图书馆/2026级新生入馆教育（自动轮播）.pptm
- **问题**：【补充·footer_date】幻灯片母版、版式与备注母版里缓存的页脚日期仍是工具包默认值 2024/5/20，与文档自己的 dt（2026 年）和叙事不符。这不是原清单里的缺陷，而是工具包新增 footer_date 参数后应顺带消除的残留。
- **证据**：主会话用 zipfile 扫描暂存区语料：该行业 manifest 里的全部 pptx / pptm（共 3 个）都命中，ppt/slideMasters/slideMaster1.xml、ppt/slideLayouts/slideLayout*.xml、ppt/notesMasters/notesMaster1.xml 等部件含“2024/5/20”。PowerPoint 打开时会按字段重算，但抽取文本与阅读器里看到的是缓存值。
- **建议**：在这些文件的 PptxBuilder(dt=…) 调用上传 footer_date=True，页脚与备注母版的日期随之取构建器的 dt，写成 年/月/日（不补零）；用法见 testdata/tools/README.md 第 3.3 节“写入器的可选参数”里 ooxml.pptx.PptxBuilder(footer_date=None) 一条。调用位置：education/office.py 第 603、655、694 行的三处 PptxBuilder。只改缓存日期，幻灯片内容、manifest 条目、埋设值都不应变化；改后用 zipfile 或 peek 确认 ppt/ 下不再出现 2024/5/20。

## education-r2-09〔可选 · minor / 一般〕证书/ca/临澜理工大学内部根CA.crt 等 7 个文件

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **文件**：证书/ca/临澜理工大学内部根CA.crt；证书/ca/临澜理工大学内部根CA.cer；证书/vpn/sslvpn-fullchain.pem；证书/vpn/sslvpn-gateway.p12；证书/cw/cw.linlan-ut.der；证书/cw/cw-portal-iis.pfx；证书/cas/thekeystore.jks
- **问题**：【补充·扫描】本行业的证书都用了工具包默认签发时间：根 CA 与各张叶证书的 notBefore 都是 2024-05-20 09:30（工具包 DEFAULT_DT），有效期都是默认的 3650 天（到 2034-05-18）。根 CA 与叶证书同一秒签发，叶证书 10 年期也不像真实的服务器证书；media 的证书已在 media/ops.py 里显式传 not_before（第 184–191、340–382 行），government 见 government-r2-04，本行业未改。
- **证据**：主会话用 fmtkit.extract 抽出各文件里证书的 DER 时间核对（UTCTime 240520013000Z 即北京时间 2024-05-20 09:30，是工具包 DEFAULT_DT；340518013000Z 是默认 3650 天的到期日）。这 7 个文件里出现的证书时间只有 240520013000Z 与 340518013000Z 两个，没有任何业务时间。
- **建议**：签发时间按业务时间线显式传：根 CA 用较早的 not_before（如 2021–2023 年的某一天；本行业的例外见下）与 10–20 年期；叶证书各用自己的签发日（2025–2026 年，早于它在日志、交接文档、配置里第一次出现的时间）与 365 或 730 天，使其在语料时间线内有效（场景本来就是“证书过期”的除外），同一 CA 签发的叶证书 notBefore 不早于 CA。写法见 media/ops.py 第 184–191 行（ca_certificate(…, not_before=_dt.datetime(2025, 3, 5, 10, 0, 0), days=1825)）与 crypto.server_certificate / client_certificate 的 not_before、days 参数。同一张根 CA 若在多处用同一个种子重新生成（ovpn、jks、p12、fullchain 内嵌），每处都要传同样的 not_before 与 days，否则同一张 CA 会出现两个版本。证书的指纹、序列号、CN 若登记为埋设值，同步 manifest。验证：python -I scripts/residue_scan.py testdata/corpus/education --only x509_time 应为 0 命中（脚本会用 manifest 里登记的口令解开 .p12 / .pfx / .jks；自己用 fmtkit.extract 核对时也要把口令作为第 3 个参数传入，否则看不到加密 certBag 里的叶证书）；peek 打开证书确认有效期。位置：education/ops.py 第 352 行（根 CA）、第 364、379、392 行（叶证书）。本行业的具体取值：① 根 CA（第 352 行）的场景写的是“网络中心 2024 年 5 月为校内 HTTPS 站点自签的根证书”（第 355–357 行），所以取 2024 年 5 月的另一天并带时分（不要 05-20 这一天，如 2024-05-13 14:20），days=7300，不适用上面“2021–2023 年”的建议；各叶证书都晚于它。② CAS 的叶证书 psrv（第 392 行）：信息化办公室/ops-scripts/cert_expiry.rb 的头注释与场景写着 2025 年 11 月 CAS 证书过期、统一认证中断约半天，之后是在同一个 thekeystore 里续签的（证书导入口令登记表写它“还是部署时的 changeit”；JKS 的场景按 education-r2-11 一并改正），所以 psrv 取 2025 年 11 月中旬续签当天（如 2025-11-18 10:20）、730 天，在语料时间线里有效；不要取成仍然过期的旧证书，否则与“中断约半天”矛盾。③ VPN 网关证书：sslvpn-gateway.p12 的场景写“去年 VPN 设备主板故障换机时重新申请证书”，签发日取 2025 年。education/_util.py 的 dt(月, 日, 时, 分, 秒, year=…) 带 year 参数，写 2024、2025 年的时间可用 dt(…, year=2025)，或在文件头加 import datetime as _dt。本行业的口令登记表没有写到期日，不用对齐。JKS 条目时间戳见 education-r2-11。

## education-r2-10〔必修 · major / 严重〕运维密钥/网络组笔记本/known_hosts

- **测试影响**：必修（标注不完整：文件里的哈希主机条目没有登记为埋设值，评测时会把正确识别算成多报）
- **问题**：【补充·扫描】known_hosts 有 4 条哈希主机条目，manifest 只登记了 3 条；第 4 条（|1|wd459/eCtY…）未登记，也没有“明文为”的 note。与 internet-r2-02、manufacturing-r2-01（以及上一轮的 media-11）是同一缺陷：生成代码只登记了 a.meta["hosts"] 的一部分，而第 1 组条目含主机名与 IP 两个主机，实际条目比登记的多。generators/README.md 第 3 节第 7 条要求哈希主机条目在 planted 里写明文，上一轮按此把漏登记判为 major。
- **证据**：主会话逐行用 HMAC-SHA1（盐取自 |1|<salt>|<hash>）验证：已登记的 3 条明文与 note 一致；第 4 条 |1|wd459/eCtY… 的明文是 hpc.linlan-ut.example。全语料只有 media 的 known_hosts 是全部登记的，government 的哈希条目也全部登记（另有 2 行明文 IP）。
- **建议**：登记全部哈希主机：第 4 条明文为 hpc.linlan-ut.example，每条 P("host", <哈希串>, "哈希主机字段第 N 条", "明文为 <主机>")（主机带端口的写成 [主机]:端口，与 known_hosts 里哈希前的写法一致）。位置：education/ops.py 第 449 行（去掉 a.meta["hosts"][:3] 的切片）。场景写的是“三条记录对应堡垒机 2222 端口、RADIUS 主机和 HPC 登录节点”，改成四条（前两条是同一台堡垒机的主机名与 IP）。此条 manifest 新增 1 个 host 埋设值，属预期变化，corpus_diff 的偏离说明里写明。验证：fmtkit.validate 不核对 known_hosts 的 note，也发现不了漏登记；按“明文为 <主机>”核验哈希条目的是 python -m fmtkit._selftest.windows_check 的 sshkeygen 项（本机要有 ssh-keygen，对每个已登记的 |1| 条目用 ssh-keygen -F 查找）。所以在脚本里断言“登记的 |1| host 埋设值条数 == known_hosts 文件里 |1| 开头的行数”，再跑 validate --strict 仍 0 错 0 警，windows_check 的 sshkeygen 项该文件每条都通过。

## education-r2-11〔可选 · minor / 一般〕证书/cas/thekeystore.jks

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【补充·扫描】证书/cas/thekeystore.jks 里 2 个密钥库条目的创建时间戳是工具包默认值 2024-05-20 09:30:00（北京时间），与本行业 2026 年（9 月起）的业务时间线不符。这是 JKS 头部里每个条目的 8 字节毫秒时间戳，抽取文本看不到；证书类 r2 条目只改证书的 not_before，改完后条目时间戳仍是默认值，所以需要单独处理。
- **证据**：独立复核（不依赖扫描脚本）：按 JKS 格式（魔数 FEEDFEED、版本 2、2 个条目）逐条解析，条目为 cas（私钥条目）与 lut-root（可信证书条目）；每个条目的 8 字节大端毫秒时间戳都是 1716168600000（字节 00 00 01 8f 93 9e a9 c0）= 2024-05-20T01:30:00Z = 北京时间 2024-05-20 09:30:00，正是 fmtkit.common.DEFAULT_DT。另用不解析结构的办法在原始字节里搜这 8 个字节，命中偏移 21、3692，与条目数一致。全语料 12 个 JKS（25 个条目）都是这个值，没有一个传过 dt。该 JKS 里证书的 notBefore 也是默认值，已在 education-r2-09 里。
- **建议**：在 education/ops.py 第 393–394 行（crypto.jks_keystore(private=[("cas", psrv, [psrv, ca])], trusted=[("lut-root", ca)], password=JKS_PW, rng=r)）上显式传 dt=<业务时间>（pki.jks_keystore 的 dt 参数：条目创建时间，naive 按 +08:00，所有条目共用这一个时间；crypto.jks_keystore 是同一个函数，fmtkit.crypto.tls_bundle 内部也是这样用 dt=not_before 的）。取值：信息化办公室/ops-scripts/cert_expiry.rb 的头注释与场景写着 2025 年 11 月 CAS 证书过期、统一认证中断约半天，随后在同一个 thekeystore 里续签（文件名与 changeit 口令都没换），所以条目时间取续签当天、晚于新叶证书 notBefore 的非整点时刻，与 education-r2-09 的 psrv 取值配套（如 psrv 2025-11-18 10:20 起，dt=dt(11, 18, 10, 45, year=2025)；education/_util.py 的 dt 带 year 参数）；不要取 09:30:00 这种整点，也不要与证书 notBefore 同一秒（真实 keytool 的创建时间是导入当时的时刻）。叶证书 psrv（ops.py 第 392 行）与根 CA（ops.py 第 352 行）的 notBefore 不得晚于 dt，它们的取值见 education-r2-09（根 CA 2024 年 5 月，psrv 2025 年 11 月续签、730 天）。验证：python -I scripts/residue_scan.py testdata/corpus/education --only jks_entry 应为 0 命中；或自己按 JKS 格式读条目时间戳，应是你取的续签时刻（按上面的例子就是北京时间 2025-11-18 10:45）、且不早于库内任一证书的 notBefore。manifest 的 planted 不变；JKS 的 scenario 要改：它现在写“CAS 5.3 部署时照官方文档生成……杜文博 2022 年接手统一认证后一直没换”，与 信息化办公室/cas-server/etc/cas/config/application.yml 的头注释“CAS 6.6 配置，杜文博 2024-08 初始部署”矛盾（版本与部署时间都对不上）。改成与 application.yml 和上面的续签一致，如“CAS 6.6 于 2024 年 8 月部署时照官方文档生成、沿用 thekeystore 文件名与 changeit 口令的 Java 密钥库，2025 年 11 月证书过期后在同一个库里续签，口令一直没换”（education/ops.py 第 396 行的 scenario=…；只是 manifest 文字，corpus_diff 会把它列为 manifest 条目变化，写进偏离说明）。

## education-r2-12〔可选 · minor / 一般〕远程运维/VPN/星算云图驻场运维.ovpn

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【补充·扫描】这份 ovpn 里的 <ca>、<cert>、<key> 三个 PEM 块是工具包生成的虚构块：opsfmt.write_ovpn 在 ca / cert / key 为 None 时用 fake_pem 填充（opsfmt.write_ovpn 与 fake_pem 的函数说明、testdata/tools/docs/textfmt.md 第 182 行都写明“非合法 DER”），base64 解出来是随机字节，证书解析器读不了。与上一轮 insurance-23、finance-bank-13 的 ovpn 同类：securities、energy、insurance、finance-bank 已改成内联真实 PEM，本行业这一份漏了。
- **证据**：主会话与元数据复核者分别解码：<ca> 860 字节、<cert> 900 字节、<key> 1218 字节，首字节分别是 84 6b、61 6a、b7 13，DER 应以 30 82 开头；同行业 证书/ 下的证书都能正常解析。education/ops.py 第 217 行 O.write_ovpn(…) 没有传 ca、cert、key。场景只说“CA 与 tls-auth 内联”、用户名口令认证，却还带了客户端证书与私钥块。
- **建议**：按场景只内联 CA：ca=<本校内部根 CA 的 PEM>（与 证书/ca/临澜理工大学内部根CA.crt 同一张，按 education-r2-09 修后的 not_before、days），cert=""、key=""（空串不写该块，government/g_netops.py 第 177 行就是这样只写 CA）。若改成证书认证，就用 crypto.client_certificate(ca, …, not_before=…, days=…) 生成真证书并内联私钥，在 planted 登记私钥 PEM 首行，并改场景。写法见 energy/ops.py 第 221–240 行（用与 证书/ca 下根 CA 相同的种子与参数重新生成同一张 CA，确认指纹相同）。验证：python -I scripts/residue_scan.py testdata/corpus/education --only fake_pem 应为 0 命中；peek 能解析出 ovpn 内嵌的证书。
