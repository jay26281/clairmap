# telecom（九域通信） 第二轮复核结果

结论：needs_fix；本轮 11 条：必修 3、可选 8（blocker 0、major 1、minor 10；续修 0、新发现 5、补充改进 6）；本轮核对本行业文件 33 个。

> 第二轮定点复核（复验上一轮 blocker / major、核对工具包新参数能消除的残留、补充扫描）：上一轮的 2 个 blocker 与 7 个 major 全部确认已修，没有需要续修的 major。本轮只有 minor：HAR 抓包的计时字段（wait=-5.0、ssl 大于 connect，工具包 A5 已提供 timings 参数）、便签照片文字溢出且测试标记糊掉、BRAS 地址池利用率与在线用户数不相关、实名登记抽样的姓名与身份证性别位不耦合、openapi 示例里的占位值“张三”“示例”，以及 lcbnk、缓存库时间戳、页脚日期、证书签发时间等工具包默认值。主会话补充扫描（二进制与元数据）另补两条：known_hosts 第 4 条哈希主机漏登记（major，与 internet、manufacturing 同一缺陷），JKS 条目时间戳是工具包默认值。本清单共 11 条：blocker 0、major 1、minor 10；其中续修上一轮 0 条、新发现 5 条、补充改进 6 条。 按是否影响产品测试分级：必修 3 条（telecom-r2-01、telecom-r2-02、telecom-r2-10），其余 8 条可选。

## telecom-r2-01〔必修 · minor / 一般〕开发调试/CRM营业登录抓包（2026-09-03）.har

- **测试影响**：必修（格式不合规范，严格的解析器会报错（HAR 的 wait 为负、ssl 大于 connect））
- **问题**：【新发现】（telecom-07 的残留）HAR 的计时字段不合规范：favicon.ico 的 timings.wait 为负值，各条目 ssl 计时大于 connect。是脚本事后 patch JSON 时补的数值，严格的 HAR 解析器会报错。
- **证据**：favicon.ico 条目 timings.wait=-5.0（HAR 规范只允许 ≥ 0 或 -1）；多个条目 connect=3、ssl=26（HAR 里 ssl 含在 connect 内，应有 connect ≥ ssl）。
- **建议**：改用工具包 A5 新增的参数，不再对 JSON 事后 patch：write_har(…, timings={…}, page_timings={…})（键限 blocked/dns/connect/ssl/send/wait/receive；没给 wait 时 wait = time 减去其余非负各段之和，使 time 与各段之和一致；见 testdata/tools/README.md 第 3.3 节“写入器的可选参数”）。要求：每个条目 wait ≥ 0 或 -1，connect ≥ ssl（有 ssl 的条目 connect 取含 ssl 的总握手时间），time 与各段之和一致；登录 POST 的 28 秒与已修好的 17 个请求、客户 崔志/15354321303 保持不变。位置：telecom/ops.py 第 529 行起。

## telecom-r2-02〔必修 · minor / 一般〕截图/网管值班台便签照片.jpg

- **测试影响**：必修（图片上实际能读出的文字与 ocr_text 不一致，影响 OCR 评测）
- **问题**：【新发现】便签照片最后一行文字溢出便签下沿，测试标记被噪点覆盖，几乎不可辨。
- **证据**：复核者放大裁剪后确认：“堡垒机…q”一行的字尾越过便签下沿，右下角的测试标记被纸纹噪点糊成几乎不可辨。
- **建议**：缩小字号或增加便签高度，保证所有文字落在便签内；测试标记放在不被噪点覆盖的位置（便签外的空白边缘）并保证放大后可读；ocr_text 取 art.meta["ocr_lines"]，埋设值（omcadmin、feng.yaqin、netops 等）仍在图上可见。位置：telecom/pdfimg.py 第 393 行起。

## telecom-r2-03〔可选 · minor / 一般〕网络运维中心/OMC告警处理值班日志（2026年10月上旬）.log

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【新发现】（telecom-08 的残留）BRAS“地址池利用率”与在线用户数不相关。
- **证据**：10-01 02:10 用户 25218→41.4%，05:30 用户 22316→46.0%；20:05 用户 40087→76.4%，23:40 用户 39886→84.6%，用户数下降而利用率上升。
- **建议**：地址池利用率 = 在线用户数 / 地址池容量，同一容量下由用户数算出（多个池则分池计算），不再各自随机；容量与方案里的数字一致。位置：telecom/text.py 第 267 行起。

## telecom-r2-04〔可选 · minor / 一般〕实名制/2026年9月新入网用户实名登记稽核抽样.xlsx

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【新发现】客户姓名与身份证性别位互不相关；该表没有性别列，可见度低于 healthcare/education，但同属随机取名未耦合性别。
- **证据**：姓名含明显性别字的 357 人中 167 人（约 47%）与身份证性别位相反，如 何子艳、姚峰轩、尹涵玲、石红梓。
- **建议**：根因：工具包 fmtkit/ids.py 的 person_name(rng) 从同一个字池里随机取名（GIVEN 池男女混放），脚本再按身份证第 17 位定性别，两者互不相关。工具包已新增 ids.person_name(rng, sex=…)（testdata/tools/README.md 第 3.3 节“取值函数的可选参数”）：先定性别，再用 ids.person_name(rng, sex=性别) 取名，身份证用 ids.id_card(rng, birth=…, male=(性别 == "男"))；不要在行业脚本里另造字池；身份证第 17 位与性别列保持一致（现有已一致）；已作为 person 埋设值固定下来的姓名与证件号不变。位置：telecom/sheets.py 第 34 行起。该表的身份证号、手机号等埋设值若已固定则不变，只调整姓名取字；其他引用同一客户的文件（营业厅登记表、CRM 抓包里的“崔志”等已固定值）不变。

## telecom-r2-05〔可选 · minor / 一般〕实名制/接口文档/rnv-openapi.yaml

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【新发现】接口文档的请求示例里仍有占位值。
- **证据**：请求示例中有 name: 张三、idNo: 示例。testdata/generators/README.md 第 3 条禁止“示例文本”之类占位文字。
- **建议**：示例改成符合本单位语境的虚构姓名与格式有效的虚构证件号（可复用语料里已有的虚构客户，或用 ids 生成并不登记为埋设值）；全文件再搜占位词（示例、xxx、张三、李四）确认无残留。位置：telecom/ops.py 第 647 行起。

## telecom-r2-06〔可选 · minor / 一般〕远程运维/Navicat/AAA与ITSM数据库连接.ncx 等 2 个文件

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **文件**：远程运维/Navicat/AAA与ITSM数据库连接.ncx；数据分析/9月异常话务与信令关联分析.ipynb
- **问题**：【补充·扫描】澜川银行的单位缩写 lcbnk（工具包默认值）漏进了本行业的文件：Navicat .ncx 的 SettingsSavePath 写成 C:\Users\lcbnk\Documents\Navicat\…；ipynb 的 notebook 级 metadata 里测试标记的键名是 lcbnk。
- **证据**：主会话逐字节扫描暂存区语料（含 zip 成员）：除 finance-bank 外，下列文件含 lcbnk。工具包 A2 已给出参数，旧版只能靠字节替换绕开。
- **建议**：改用 A2 新参数直接写：write_navicat_ncx(…, win_user=<本单位运维人员的 Windows 用户名>)；write_ipynb(…, meta_key="test_sample")（键名用中性名，抽取与校验只看标记文字）（见 testdata/tools/README.md 第 3.3 节“写入器的可选参数”）。调用位置：telecom/ops.py 第 369 行的 write_navicat_ncx、第 515 行的 write_ipynb。改后全行业再搜一遍 lcbnk，应为 0 处；其余字节不变。

## telecom-r2-07〔可选 · minor / 一般〕营业厅App/客户端缓存/jyhall_cache.db

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【补充·扫描】缓存库里 test_sample_marker.generated_at 仍是工具包默认值 2024-05-20 09:30:00，与 2026 年的场景和库内记录的时间不符。
- **证据**：test_sample_marker 表（make_sqlite 的 marker 表）的 generated_at 列为 2024-05-20 09:30:00；主会话用 sqlite3 读取暂存区语料核对。同一语料里 government 的 hotline sqlite 已传 dt，不受影响。
- **建议**：给 sqlitefmt.make_sqlite(…) 传 dt=<该缓存库的业务时间>（标记表的生成时间取 dt，默认 DEFAULT_DT；见 testdata/tools/fmtkit/sqlitefmt.py 的参数说明），取值不早于库内最近一条记录的时间。调用位置：telecom/ops.py 第 758 行的 sqlitefmt.make_sqlite(tables={…})。其余表内容与埋设值不变；sqlite 文件字节本就允许跨平台不同，以内容为准验证。

## telecom-r2-08〔可选 · minor / 一般〕汇报材料/2026年上半年网络运行质量分析.pptx 等 3 个文件

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **文件**：汇报材料/2026年上半年网络运行质量分析.pptx；汇报材料/5G核心网UPF下沉高新区IDC方案（评审稿）.pptx；IDC事业部/高新区IDC三期扩容项目启动会（宏版·自动计时）.pptm
- **问题**：【补充·footer_date】幻灯片母版、版式与备注母版里缓存的页脚日期仍是工具包默认值 2024/5/20，与文档自己的 dt（2026 年）和叙事不符。这不是原清单里的缺陷，而是工具包新增 footer_date 参数后应顺带消除的残留。
- **证据**：主会话用 zipfile 扫描暂存区语料：该行业 manifest 里的全部 pptx / pptm（共 3 个）都命中，ppt/slideMasters/slideMaster1.xml、ppt/slideLayouts/slideLayout*.xml、ppt/notesMasters/notesMaster1.xml 等部件含“2024/5/20”。PowerPoint 打开时会按字段重算，但抽取文本与阅读器里看到的是缓存值。
- **建议**：在这些文件的 PptxBuilder(dt=…) 调用上传 footer_date=True，页脚与备注母版的日期随之取构建器的 dt，写成 年/月/日（不补零）；用法见 testdata/tools/README.md 第 3.3 节“写入器的可选参数”里 ooxml.pptx.PptxBuilder(footer_date=None) 一条。调用位置：telecom/office.py 第 532、587、636 行的三处 PptxBuilder。只改缓存日期，幻灯片内容、manifest 条目、埋设值都不应变化；改后用 zipfile 或 peek 确认 ppt/ 下不再出现 2024/5/20。

## telecom-r2-09〔可选 · minor / 一般〕证书/ca/九域通信内部根CA.crt 等 9 个文件

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **文件**：证书/ca/九域通信内部根CA.crt；证书/ca/九域通信内部根CA.cer；证书/sslvpn/sslvpn-fullchain.pem；证书/sslvpn/sslvpn-gateway.p12；证书/selfcare/selfcare.der；证书/tms/tms-portal-iis.pfx；证书/rnv/rnv-tomcat.jks；远程运维/VPN/澄峰网络远程技术支持.ovpn；证书/证书导入口令登记（网络安全部）.txt
- **问题**：【补充·扫描】本行业的证书都用了工具包默认签发时间：根 CA 与各张叶证书的 notBefore 都是 2024-05-20 09:30（工具包 DEFAULT_DT），有效期都是默认的 3650 天（到 2034-05-18）。根 CA 与叶证书同一秒签发，叶证书 10 年期也不像真实的服务器证书；media 的证书已在 media/ops.py 里显式传 not_before（第 184–191、340–382 行），government 见 government-r2-04，本行业未改。
- **证据**：主会话用 fmtkit.extract 抽出各文件里证书的 DER 时间核对（UTCTime 240520013000Z 即北京时间 2024-05-20 09:30，是工具包 DEFAULT_DT；340518013000Z 是默认 3650 天的到期日）。这 8 个文件里出现的证书时间只有 240520013000Z 与 340518013000Z 两个，没有任何业务时间。
- **建议**：签发时间按业务时间线显式传：根 CA 用较早的 not_before（telecom/ops.py 第 66 行，全行业共用这一处；根 CA 的 scenario 写“网络安全部 3 月用离线机签发”，所以取 2021–2023 年的某个 3 月，如 2023-03-14 10:20）与 10–20 年期；叶证书各用自己的签发日（2025–2026 年，早于它在日志、交接文档、配置里第一次出现的时间）与 365 或 730 天，使其在语料时间线内有效（场景本来就是“证书过期”的除外），同一 CA 签发的叶证书 notBefore 不早于 CA。写法见 media/ops.py 第 184–191 行（ca_certificate(…, not_before=_dt.datetime(2025, 3, 5, 10, 0, 0), days=1825)）与 crypto.server_certificate / client_certificate 的 not_before、days 参数。同一张根 CA 若在多处用同一个种子重新生成（ovpn、jks、p12、fullchain 内嵌），每处都要传同样的 not_before 与 days，否则同一张 CA 会出现两个版本。证书的指纹、序列号、CN 若登记为埋设值，同步 manifest。验证：python -I scripts/residue_scan.py testdata/corpus/telecom --only x509_time 应为 0 命中（脚本会用 manifest 里登记的口令解开 .p12 / .pfx / .jks；自己用 fmtkit.extract 核对时也要把口令作为第 3 个参数传入，否则看不到加密 certBag 里的叶证书）；peek 打开证书确认有效期。位置：telecom/ops.py 第 66 行（根 CA）、第 397、412、419、429 行（叶证书），第 248 行（ovpn 的客户端证书）。与登记表对齐：证书/证书导入口令登记（网络安全部）.txt（关志强 2026-07-30 登记，ops.py 第 451–456 行生成，到期月份是字面量）写着 sslvpn-gateway.p12“到期 2027-07”、tms-portal-iis.pfx“到期 2027-03”，而它的场景是“关志强 7 月底续签 SSL VPN 和终端门户证书后随手记”，即两张叶证书都是 2026 年 7 月底前续签的。所以两张都取 2026 年 7 月中下旬（早于登记日 07-30）签发、365 天，到期都在 2027-07，并把登记表第 2 条的“到期 2027-03”改成“到期 2027-07”（ops.py 第 454 行；这个日期没有作为埋设值登记，不用动 manifest，corpus_diff 里这个 txt 的变化写进偏离说明）。JKS 条目时间戳见 telecom-r2-11。

## telecom-r2-10〔必修 · major / 严重〕运维密钥/noc-laptop/known_hosts

- **测试影响**：必修（标注不完整：文件里的哈希主机条目没有登记为埋设值，评测时会把正确识别算成多报）
- **问题**：【补充·扫描】known_hosts 有 4 条哈希主机条目，manifest 只登记了 3 条；第 4 条（|1|/9VdjQlyHB…）未登记，也没有“明文为”的 note。与 internet-r2-02、manufacturing-r2-01（以及上一轮的 media-11）是同一缺陷：生成代码只登记了 a.meta["hosts"] 的一部分，而第 1 组条目含主机名与 IP 两个主机，实际条目比登记的多。generators/README.md 第 3 节第 7 条要求哈希主机条目在 planted 里写明文，上一轮按此把漏登记判为 major。
- **证据**：主会话逐行用 HMAC-SHA1（盐取自 |1|<salt>|<hash>）验证：已登记的 3 条明文与 note 一致；第 4 条 |1|/9VdjQlyHB… 的明文是 sigmon.mgmt.jiuyu-telecom.example。全语料只有 media 的 known_hosts 是全部登记的，government 的哈希条目也全部登记（另有 2 行明文 IP）。
- **建议**：登记全部哈希主机：第 4 条明文为 sigmon.mgmt.jiuyu-telecom.example，每条 P("host", <哈希串>, "哈希主机字段第 N 条", "明文为 <主机>")（主机带端口的写成 [主机]:端口，与 known_hosts 里哈希前的写法一致）。位置：telecom/ops.py 第 487 行（去掉 a.meta["hosts"][:3] 的切片）。此条 manifest 新增 1 个 host 埋设值，属预期变化，corpus_diff 的偏离说明里写明。验证：fmtkit.validate 不核对 known_hosts 的 note，也发现不了漏登记；按“明文为 <主机>”核验哈希条目的是 python -m fmtkit._selftest.windows_check 的 sshkeygen 项（本机要有 ssh-keygen，对每个已登记的 |1| 条目用 ssh-keygen -F 查找）。所以在脚本里断言“登记的 |1| host 埋设值条数 == known_hosts 文件里 |1| 开头的行数”，再跑 validate --strict 仍 0 错 0 警，windows_check 的 sshkeygen 项该文件每条都通过。

## telecom-r2-11〔可选 · minor / 一般〕证书/rnv/rnv-tomcat.jks

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【补充·扫描】证书/rnv/rnv-tomcat.jks 里 2 个密钥库条目的创建时间戳是工具包默认值 2024-05-20 09:30:00（北京时间），与本行业 2026 年的业务时间线不符。这是 JKS 头部里每个条目的 8 字节毫秒时间戳，抽取文本看不到；证书类 r2 条目只改证书的 not_before，改完后条目时间戳仍是默认值，所以需要单独处理。
- **证据**：独立复核（不依赖扫描脚本）：按 JKS 格式（魔数 FEEDFEED、版本 2、2 个条目）逐条解析，条目为 rnv（私钥条目）与 jiuyu-root（可信证书条目）；每个条目的 8 字节大端毫秒时间戳都是 1716168600000（字节 00 00 01 8f 93 9e a9 c0）= 2024-05-20T01:30:00Z = 北京时间 2024-05-20 09:30:00，正是 fmtkit.common.DEFAULT_DT。另用不解析结构的办法在原始字节里搜这 8 个字节，命中偏移 21、3672，与条目数一致。全语料 12 个 JKS（25 个条目）都是这个值，没有一个传过 dt。该 JKS 里证书的 notBefore 也是默认值，已在 telecom-r2-09 里。
- **建议**：在 telecom/ops.py 第 430–431 行（crypto.jks_keystore(private=[("rnv", rsrv, [rsrv, ca])], trusted=[("jiuyu-root", ca)], password=JKS_PW, rng=r)）上显式传 dt=<业务时间>（pki.jks_keystore 的 dt 参数：条目创建时间，naive 按 +08:00，所有条目共用这一个时间；crypto.jks_keystore 是同一个函数，fmtkit.crypto.tls_bundle 内部也是这样用 dt=not_before 的）。取值：取叶证书 rsrv（ops.py 第 429 行）修后 not_before 的当天或之后几天的非整点时刻；场景写“翰云软件部署实名制核验平台时生成、验收后再没动过”，所以 dt 不要晚于该平台验收上线的日期（先在本行业文档里核对 rnv 的上线时间）；不要取 09:30:00 这种整点，也不要与证书 notBefore 同一秒（真实 keytool 的创建时间是导入当时的时刻）。不得早于根 CA（ops.py 第 66 行）修后的 notBefore。验证：python -I scripts/residue_scan.py testdata/corpus/telecom --only jks_entry 应为 0 命中；或自己按 JKS 格式读条目时间戳，应落在上述区间、且不早于库内任一证书的 notBefore。manifest 的 planted、scenario 都不需要变。
