# civil-aviation（穹翼航空） 第二轮复核结果

结论：needs_fix；本轮 11 条：必修 1、可选 10（blocker 0、major 3、minor 8；续修 1、新发现 4、补充改进 6）；本轮核对本行业文件 41 个。

> 第二轮定点复核（复验上一轮 blocker / major、核对工具包新参数能消除的残留、补充扫描）：上一轮的 1 个 blocker 与 6 个 major 中 6 条已修，civil-aviation-06 部分修好：人群构成、扫描件对应都已修，但批注仍挂在秦娟海行（M7）而不是邱东峰行（M4），脚本偏移 3 行。另有一条新发现的 major：旅客名单的姓名与性别随机错配（约 53%），与 healthcare-04 同类，本行业上轮未提也未修。minor 有 2025 年报告引用割接后的新机、安全检查报告数字不符、QAR 译码日志航班与机号随机配对，以及 lcbnk、缓存库时间戳、页脚日期、证书签发时间等工具包默认值残留。主会话补充扫描（二进制与元数据）另补两条：known_hosts 第 4 条哈希主机漏登记（major，与 internet、manufacturing 同一缺陷），JKS 条目时间戳是工具包默认值。本清单共 11 条：blocker 0、major 3、minor 8；其中续修上一轮 1 条、新发现 4 条、补充改进 6 条。 按是否影响产品测试分级：必修 1 条（civil-aviation-r2-11），其余 10 条可选。

## civil-aviation-r2-01〔可选 · major / 严重〕市场销售部/2026年7月暑运包机旅客名单汇总.xlsx

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【续 civil-aviation-06（部分修好）】人群构成与扫描件对应已修（620 人年龄 8–60，无陪儿童只剩邱东峰、邓建、潘桂然 3 人，邱东峰的证件号、座位 03A、送机人与扫描件 tif 一致），但“无陪儿童已与旅行社确认送机人与接机人信息”的批注仍挂错行：它锚在秦娟海（无特殊服务）那一行，不在邱东峰那一行。上轮报告所称“批注挂到邱东峰行”不成立。
- **证据**：xl/comments1.xml 的 ref="M7"、xl/drawings/vmlDrawing1.vml 的 Row=6，对应第 7 行：序号 4 秦娟海（M 列为空）；邱东峰是第 4 行（序号 1，M4=“UMNR 无陪儿童”）。主会话已解包核对。根因：civil-aviation/sheets.py 第 120 行 umnr_row = 4 + rows.index(umnr_rows[0])，rows 已含 3 行表头，Excel 行号应为 1 + index，偏移了 3 行。
- **建议**：改成 umnr_row = 1 + rows.index(umnr_rows[0])（或直接用邱东峰所在行号），重新生成后核对批注 ref 与 VML 的 Row 都落在邱东峰那行；批注作者、文字不变。验证：解包 comments1.xml，断言 ref 所在行的 M 列值为“UMNR 无陪儿童”。manifest 的 features 仍含 comment。

## civil-aviation-r2-02〔可选 · major / 严重〕市场销售部/2026年7月暑运包机旅客名单汇总.xlsx

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【新发现】旅客姓名与性别列互不相关（与 healthcare-04 同类，本行业上轮 findings 未提，也未修）。
- **证据**：对 620 行里姓名含明显性别字的 439 人核对（按偏男、偏女两套常用字判定；核实复算），232 人（约 53%）与性别列、身份证性别位相反，如 范明娜 男、韩新丽 男、钱雪玲 男、黄华强 女、秦杰新 女。主会话核对了前几行：秦娟海 男、秦杰新 女。根因见 civil-aviation/sheets.py 的 new_pax()：先调用 ids.person_name(rng) 取名，性别再由身份证第 17 位另行推出。
- **建议**：根因：工具包 fmtkit/ids.py 的 person_name(rng) 从同一个字池里随机取名（GIVEN 池男女混放），脚本再按身份证第 17 位定性别，两者互不相关。工具包已新增 ids.person_name(rng, sex=…)（testdata/tools/README.md 第 3.3 节“取值函数的可选参数”）：先定性别，再用 ids.person_name(rng, sex=性别) 取名，身份证用 ids.id_card(rng, birth=…, male=(性别 == "男"))；不要在行业脚本里另造字池；身份证第 17 位与性别列保持一致（现有已一致）；已作为 person 埋设值固定下来的姓名与证件号不变。位置：civil-aviation/sheets.py 的 new_pax()。注意改动会让该文件之后的随机序列整体变化，未固定的手机号、座位、票号随之变化，属预期；固定的 UMNR 三人（邱东峰、邓建、潘桂然）与其他 planted 值必须保持不变。同一份数据源的下游（统计表、扫描件 tif 的姓名）核对一致。

## civil-aviation-r2-03〔可选 · minor / 一般〕安全监察/2025年度旅客服务信息系统等保测评报告（摘要）.pdf

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【新发现】2025 年 12 月测评、2026-01-23 生成的报告，把高风险资产写成 lzy-dcsfe01（10.101.50.11），而该机是 2026-09-15 割接后才存在的新机（此前为 lzy-dcsfe00），属时间线错位。
- **证据**：manifest 该文件 planted：host lzy-dcsfe01、ip 10.101.50.11（第1页 高风险表 H-01）。civil-aviation-05 的复验结论：lzy-dcsfe00=10.101.50.10 是割接前的现网机，lzy-dcsfe01=10.101.50.11 是割接后的现网机。
- **建议**：报告里 H-01 的主机与 IP 改成 lzy-dcsfe00 / 10.101.50.10，manifest 的两个埋设值同步；全语料再核对：2026-09-15 之前的文件不得出现 lzy-dcsfe01 / 10.101.50.11。位置：civil-aviation/pdfimg.py 第 81 行起。

## civil-aviation-r2-04〔可选 · minor / 一般〕安全监察/2026年第三季度信息系统安全检查报告.docx

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【新发现】检查报告的总体数字与覆盖表对不上，自助机的抽查与整改数字互相不顺。
- **证据**：总体结果写“覆盖 64 台服务器与终端”，覆盖表合计 2 台前置 + 36 台柜台终端 + 8 + 14 + 16 = 76 台；自助机“抽查 6/18 台”（表格）与“抽查 6 台中 5 台”（说明）以及“已从全量 18 台下降到 11 台完成整改”的表述互相不顺。
- **建议**：总数由覆盖表各行求和生成，不再手写；自助机的抽查数、问题数、整改数统一成一套口径（例如抽查 6 台、5 台有问题；整改按全量 18 台中的 N 台完成，三个数字相互推得出）。位置：civil-aviation/office.py 第 448 行起。

## civil-aviation-r2-05〔可选 · minor / 一般〕归档/日志/qar-decoder-logs-202607.7z

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【新发现】QAR 译码日志里航班与机号随机配对，不符合航班运行。
- **证据**：同一天 QY1231 先后对应 B-Q310（02:25）与 B-Q306（22:56）；B-Q306 在 7/2 22:56 与 23:28 相隔 32 分钟各落地一次。
- **建议**：按机号排航班序列：同一机号一天内的航班首尾相接（前一段落地时间 + 过站时间 ≤ 下一段起飞），同一航班号当天只对应一个机号；同一机号两次落地的间隔不小于最短航段时长。位置：civil-aviation/mailarc.py 第 333 行起。

## civil-aviation-r2-06〔可选 · minor / 一般〕地服保障/机坪平板缓存/gss_pad_cache.db

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【补充·扫描】缓存库里 test_sample_marker.generated_at 仍是工具包默认值 2024-05-20 09:30:00，与 2026 年的场景和库内记录的时间不符。
- **证据**：test_sample_marker 表（make_sqlite 的 marker 表）的 generated_at 列为 2024-05-20 09:30:00；主会话用 sqlite3 读取暂存区语料核对。同一语料里 government 的 hotline sqlite 已传 dt，不受影响。
- **建议**：给 sqlitefmt.make_sqlite(…) 传 dt=<该缓存库的业务时间>（标记表的生成时间取 dt，默认 DEFAULT_DT；见 testdata/tools/fmtkit/sqlitefmt.py 的参数说明），取值不早于库内最近一条记录的时间。调用位置：civil-aviation/ops.py 第 656 行的 sqlitefmt.make_sqlite(tables={…})。其余表内容与埋设值不变；sqlite 文件字节本就允许跨平台不同，以内容为准验证。

## civil-aviation-r2-07〔可选 · minor / 一般〕远程运维/Navicat/常旅客与地服保障数据库连接.ncx 等 2 个文件

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **文件**：远程运维/Navicat/常旅客与地服保障数据库连接.ncx；飞行品质/分析笔记/NX320着陆过载分布分析.ipynb
- **问题**：【补充·扫描】澜川银行的单位缩写 lcbnk（工具包默认值）漏进了本行业的文件：Navicat .ncx 的 SettingsSavePath 写成 C:\Users\lcbnk\Documents\Navicat\…；ipynb 的 notebook 级 metadata 里测试标记的键名是 lcbnk。
- **证据**：主会话逐字节扫描暂存区语料（含 zip 成员）：除 finance-bank 外，下列文件含 lcbnk。工具包 A2 已给出参数，旧版只能靠字节替换绕开。
- **建议**：改用 A2 新参数直接写：write_navicat_ncx(…, win_user=<本单位运维人员的 Windows 用户名>)；write_ipynb(…, meta_key="test_sample")（键名用中性名，抽取与校验只看标记文字）（见 testdata/tools/README.md 第 3.3 节“写入器的可选参数”）。调用位置：civil-aviation/ops.py 第 335 行的 write_navicat_ncx、第 487 行的 write_ipynb。改后全行业再搜一遍 lcbnk，应为 0 处；其余字节不变。

## civil-aviation-r2-09〔可选 · minor / 一般〕汇报材料/2026年1月工作会-信息安全回顾与换季整改安排.pptx 等 3 个文件

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **文件**：汇报材料/2026年1月工作会-信息安全回顾与换季整改安排.pptx；汇报材料/离港前置机迁移割接方案（评审稿）.pptx；运行控制/暑运运行保障动员会（宏版·倒计时）.pptm
- **问题**：【补充·footer_date】幻灯片母版、版式与备注母版里缓存的页脚日期仍是工具包默认值 2024/5/20，与文档自己的 dt（2026 年）和叙事不符。这不是原清单里的缺陷，而是工具包新增 footer_date 参数后应顺带消除的残留。
- **证据**：主会话用 zipfile 扫描暂存区语料：该行业 manifest 里的全部 pptx / pptm（共 3 个）都命中，ppt/slideMasters/slideMaster1.xml、ppt/slideLayouts/slideLayout*.xml、ppt/notesMasters/notesMaster1.xml 等部件含“2024/5/20”。PowerPoint 打开时会按字段重算，但抽取文本与阅读器里看到的是缓存值。
- **建议**：在这些文件的 PptxBuilder(dt=…) 调用上传 footer_date=True，页脚与备注母版的日期随之取构建器的 dt，写成 年/月/日（不补零）；用法见 testdata/tools/README.md 第 3.3 节“写入器的可选参数”里 ooxml.pptx.PptxBuilder(footer_date=None) 一条。调用位置：civil-aviation/office.py 第 542、600、641 行的三处 PptxBuilder。只改缓存日期，幻灯片内容、manifest 条目、埋设值都不应变化；改后用 zipfile 或 peek 确认 ppt/ 下不再出现 2024/5/20。

## civil-aviation-r2-10〔可选 · minor / 一般〕证书/ca/穹翼航空内部根CA.crt 等 9 个文件

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **文件**：证书/ca/穹翼航空内部根CA.crt；证书/ca/穹翼航空内部根CA.cer；证书/avpn/avpn-fullchain.pem；证书/avpn/avpn-gateway.p12；证书/member-api/api.qiongyi-air.der；证书/pss-agent/agent-portal-iis.pfx；证书/mro/tomcat-keystore.jks；机场VPN/客户端配置/翼维航空-机场VPN.ovpn；证书/证书导入口令登记（勿外传）.txt
- **问题**：【补充·扫描】本行业的证书都用了工具包默认签发时间：根 CA 与各张叶证书的 notBefore 都是 2024-05-20 09:30（工具包 DEFAULT_DT），有效期都是默认的 3650 天（到 2034-05-18）。根 CA 与叶证书同一秒签发，叶证书 10 年期也不像真实的服务器证书；media 的证书已在 media/ops.py 里显式传 not_before（第 184–191、340–382 行），government 见 government-r2-04，本行业未改。
- **证据**：主会话用 fmtkit.extract 抽出各文件里证书的 DER 时间核对（UTCTime 240520013000Z 即北京时间 2024-05-20 09:30，是工具包 DEFAULT_DT；340518013000Z 是默认 3650 天的到期日）。这 8 个文件里出现的证书时间只有 240520013000Z 与 340518013000Z 两个，没有任何业务时间。
- **建议**：签发时间按业务时间线显式传：根 CA 用较早的 not_before（如 2021–2023 年的某一天；本行业的例外见下）与 10–20 年期；叶证书各用自己的签发日（2025–2026 年，早于它在日志、交接文档、配置里第一次出现的时间）与 365 或 730 天，使其在语料时间线内有效（场景本来就是“证书过期”的除外），同一 CA 签发的叶证书 notBefore 不早于 CA。写法见 media/ops.py 第 184–191 行（ca_certificate(…, not_before=_dt.datetime(2025, 3, 5, 10, 0, 0), days=1825)）与 crypto.server_certificate / client_certificate 的 not_before、days 参数。同一张根 CA 若在多处用同一个种子重新生成（ovpn、jks、p12、fullchain 内嵌），每处都要传同样的 not_before 与 days，否则同一张 CA 会出现两个版本。证书的指纹、序列号、CN 若登记为埋设值，同步 manifest。验证：python -I scripts/residue_scan.py testdata/corpus/civil-aviation --only x509_time 应为 0 命中（脚本会用 manifest 里登记的口令解开 .p12 / .pfx / .jks；自己用 fmtkit.extract 核对时也要把口令作为第 3 个参数传入，否则看不到加密 certBag 里的叶证书）；peek 打开证书确认有效期。位置：civil-aviation/ops.py 第 38 行（根 CA）、第 365、381、388、398 行（叶证书）；ovpn（第 207 行）用的是 _root_ca() 缓存的同一个对象，改第 38 行它就跟着变，不需要另改。该文件目前没有 import datetime（_util.dt(月, 日, …) 固定 2026 年），写 2025 年及更早的 not_before 前要在文件头加 import datetime as _dt。两处例外与约束：① 证书/证书导入口令登记（勿外传）.txt（霍明 2026-09-16 登记，ops.py 第 422 行生成）写着 avpn-gateway.p12“到期 2027-09”、agent-portal-iis.pfx“到期 2027-04”：这两张叶证书的 not_before 与 days 要使 notAfter 落在这两个月（如 avpn 网关 2025 年 9 月上旬签发、730 天（avpn-fullchain.pem 的 scenario 写“去年 9 月换过证书”，即 2025 年 9 月；agent-portal-iis.pfx 的 scenario 是“4 月换证书”，取 2026 年 4 月、365 天，到期 2027-04）），且 not_before 早于登记日，不能与登记表矛盾，必要时改登记表；② 证书/mro/tomcat-keystore.jks 的场景是“2018 年翼维上线时生成”，其中的 mro-tomcat 叶证书（第 398 行）要用 2018 年的签发日，因此全行业共用的根 CA（第 38 行）的 not_before 要早于 2018 年 9 月（如 2017 年，20 年期），不适用上面“2021–2023 年”的建议；mro-tomcat 叶证书的 days 也不适用上面的 365 或 730 天（2018 年 9 月签发的 730 天证书 2020 年 9 月就到期，而这个密钥库“一直没动”、server.xml 的 8443 连接器仍在用它，与场景矛盾），取 3650（到 2028 年，2026 年仍有效；与 civil-aviation-r2-12 的“days 取 1095 或更长”一致），notAfter 不晚于根 CA；其余叶证书仍按 2025–2026 年。JKS 条目时间戳见 civil-aviation-r2-12。

## civil-aviation-r2-11〔必修 · major / 严重〕运维密钥/bastion/known_hosts

- **测试影响**：必修（标注不完整：文件里的哈希主机条目没有登记为埋设值，评测时会把正确识别算成多报）
- **问题**：【补充·扫描】known_hosts 有 4 条哈希主机条目，manifest 只登记了 3 条；第 4 条（|1|m0Oxjh1aUY…）未登记，也没有“明文为”的 note。与 internet-r2-02、manufacturing-r2-01（以及上一轮的 media-11）是同一缺陷：生成代码只登记了 a.meta["hosts"] 的一部分，而第 1 组条目含主机名与 IP 两个主机，实际条目比登记的多。generators/README.md 第 3 节第 7 条要求哈希主机条目在 planted 里写明文，上一轮按此把漏登记判为 major。
- **证据**：主会话逐行用 HMAC-SHA1（盐取自 |1|<salt>|<hash>）验证：已登记的 3 条明文与 note 一致；第 4 条 |1|m0Oxjh1aUY… 的明文是 crew.qiongyi-air.example。全语料只有 media 的 known_hosts 是全部登记的，government 的哈希条目也全部登记（另有 2 行明文 IP）。
- **建议**：登记全部哈希主机：第 4 条明文为 crew.qiongyi-air.example，每条 P("host", <哈希串>, "哈希主机字段第 N 条", "明文为 <主机>")（主机带端口的写成 [主机]:端口，与 known_hosts 里哈希前的写法一致）。位置：civil-aviation/ops.py 第 459 行（去掉 a.meta["hosts"][:3] 的切片）。此条 manifest 新增 1 个 host 埋设值，属预期变化，corpus_diff 的偏离说明里写明。验证：fmtkit.validate 不核对 known_hosts 的 note，也发现不了漏登记；按“明文为 <主机>”核验哈希条目的是 python -m fmtkit._selftest.windows_check 的 sshkeygen 项（本机要有 ssh-keygen，对每个已登记的 |1| 条目用 ssh-keygen -F 查找）。所以在脚本里断言“登记的 |1| host 埋设值条数 == known_hosts 文件里 |1| 开头的行数”，再跑 validate --strict 仍 0 错 0 警，windows_check 的 sshkeygen 项该文件每条都通过。

## civil-aviation-r2-12〔可选 · minor / 一般〕证书/mro/tomcat-keystore.jks

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【补充·扫描】证书/mro/tomcat-keystore.jks 里 2 个密钥库条目的创建时间戳是工具包默认值 2024-05-20 09:30:00（北京时间），与本行业 2026 年（7—10 月）的业务时间线不符。这是 JKS 头部里每个条目的 8 字节毫秒时间戳，抽取文本看不到；证书类 r2 条目只改证书的 not_before，改完后条目时间戳仍是默认值，所以需要单独处理。
- **证据**：独立复核（不依赖扫描脚本）：按 JKS 格式（魔数 FEEDFEED、版本 2、2 个条目）逐条解析，条目为 mro-tomcat（私钥条目）与 qiongyi-root（可信证书条目）；每个条目的 8 字节大端毫秒时间戳都是 1716168600000（字节 00 00 01 8f 93 9e a9 c0）= 2024-05-20T01:30:00Z = 北京时间 2024-05-20 09:30:00，正是 fmtkit.common.DEFAULT_DT。另用不解析结构的办法在原始字节里搜这 8 个字节，命中偏移 28、3644，与条目数一致。全语料 12 个 JKS（25 个条目）都是这个值，没有一个传过 dt。该 JKS 里证书的 notBefore 也是默认值，已在 civil-aviation-r2-10 里。
- **建议**：在 civil-aviation/ops.py 第 399–400 行（crypto.jks_keystore(private=[("mro-tomcat", msrv, [msrv, ca])], trusted=[("qiongyi-root", ca)], password=JKS_PW, rng=r)）上显式传 dt=<业务时间>（pki.jks_keystore 的 dt 参数：条目创建时间，naive 按 +08:00，所有条目共用这一个时间；crypto.jks_keystore 是同一个函数，fmtkit.crypto.tls_bundle 内部也是这样用 dt=not_before 的）。取值：本 JKS 的场景写明“2018 年翼维上线时生成”，同行业 档案/2018年机务维修系统上线验收资料移交清单.doc 的属性时间是 2018-09-28，所以 dt 应落在 2018 年，取一个非整点时刻，如 dt=_dt.datetime(2018, 9, 25, 14, 20)（civil-aviation/ops.py 目前没有 import datetime as _dt，_util.dt(月, 日, …) 又固定是 2026 年，需要在文件头加 import datetime as _dt，否则 NameError）；不要取 09:30:00 这种整点，也不要与证书 notBefore 同一秒（真实 keytool 的创建时间是导入当时的时刻）。这个 JKS 里的叶证书 mro-tomcat（ops.py 第 398 行）与根 CA（ops.py 第 38 行）的 notBefore 必须不晚于 dt 才自洽。civil-aviation-r2-10 建议叶证书一律用 2025–2026 年，对这一个 JKS 不适用，与场景冲突：请 r2-10 的修复者对 mro-tomcat 单独用 2018 年的 not_before（如 2018-09-25 前后，days 取 1095 或更长，到 2026 年是否已过期随场景），根 CA 取 2017–2018 年更早的 not_before（其余叶证书仍按 r2-10 用 2025–2026 年）。验证：python -I scripts/residue_scan.py testdata/corpus/civil-aviation --only jks_entry 应为 0 命中；或自己按 JKS 格式读条目时间戳，应落在上述区间、且不早于库内任一证书的 notBefore。manifest 的 planted、scenario 都不需要变。
