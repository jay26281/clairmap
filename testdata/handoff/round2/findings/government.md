# government（临澜数管局） 第二轮复核结果

结论：needs_fix；本轮 14 条：必修 2、可选 12（blocker 0、major 1、minor 13；续修 1、新发现 8、补充改进 5）；本轮核对本行业文件 48 个。

> 第二轮定点复核（复验上一轮 blocker / major、核对工具包新参数能消除的残留、补充扫描）：上一轮的 1 个 blocker 与 7 个 major 中 7 条确认已修，government-06 部分修好：同一联络员的手机号、同一工单的来电人与坐席、工单与坐席编号体系都已统一，但 65 张共有工单在 CTI 日志与来电 CSV 里的通话时间全部对不上（最大差约 2.9 小时）。其余是新发现的 minor：监控大屏仍用工具包默认日期且坐席数不符、证书有效期用了默认起点并在语料时间线内过期、请示里的 printf 转义残留与金额算错、手册自相矛盾、ipynb 残留 lcbnk、截图与台账的 IP 不一致，以及两项工具包改进（页脚日期、加密私钥 password_reuse）和一项默认值残留（两份设备配置与配置备份的最后修改时间）。主会话补充扫描（二进制与元数据）另补两条：电子证照信任库 JKS 条目时间戳是工具包默认值，网站群交接文档内嵌登录页截图的页脚年份取了工具包默认年份 2024。本清单共 14 条：blocker 0、major 1、minor 13；其中续修上一轮 1 条、新发现 8 条、补充改进 5 条。 按是否影响产品测试分级：必修 2 条（government-r2-08、government-r2-11），其余 12 条可选。

## government-r2-01〔可选 · major / 严重〕日志/12345热线_CTI服务_20261015.log 等 2 个文件

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **文件**：日志/12345热线_CTI服务_20261015.log；热线/12345来电诉求明细_GBK导出.csv
- **问题**：【续 government-06（部分修好）】工单号、来电号码、坐席编号体系已统一（CTI 日志的 65 个 ticket 与来电 CSV 完全相同），手机号与扫描件也已一致；但这 65 张共有工单在 CTI 日志与来电 CSV 里的时间对不上，同一通电话的时间线无法互证。
- **证据**：0/65 张共有工单的 CTI 日志时间与 CSV 来电时间在 2 分钟内吻合，最小差 487 秒、最大差 10390 秒（HL202610150273），越往后差越大。CTI 日志自身也有矛盾：HL202610150137 的 CALL_IN 08:24:26、CALL_ANSWER 08:24:44 却写 waited=3s，CALL_ANSWER 到 CALL_HANGUP 相隔 5 分 36 秒而 talk=158s。例：HL202610150137 在 CSV 是 08:22:13 来电（坐席 Z116），CTI 日志 08:30:20 才 CALL_HANGUP（talk=158s）；HL202610150273 在 CSV 是 09:43:05，CTI 日志 12:36:15 才挂机。主会话已核对这两例。另：CSV 在 00:01 起已有来电，而日志 08:20 才写“CTI 服务启动”，一并处理。
- **建议**：让两个文件共用一份通话数据源：CSV 的“来电时间”作为 CALL_IN 时间，日志里该票的 CALL_IN、CALL_ANSWER、CALL_HANGUP 按 来电时间 + 排队时长 + talk 秒数 推出，CALL_HANGUP 的时间不得早于来电时间，也不得晚于来电时间 + 排队 + talk 太多；两个文件的工单号、号码、坐席（Z1xx）保持不变。08:20 的“CTI 服务启动”改成“日志切分 / 服务重启”类事件，或让日志覆盖全天。验证：写脚本对 65 张共有工单逐张断言时间差 ≤ 排队 + talk。位置：government/g_logs.py 第 365 行起。

## government-r2-02〔可选 · minor / 一般〕截图/12345热线运行监控大屏.webp

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【新发现】监控大屏截图的时间是工具包默认日期，在线坐席数与图表时间轴也与其他文件不符。
- **证据**：manifest 的 ocr_text 与图片右上角都是 2024-05-20 09:30:00（语料时间线是 2026-10/11）；“在线坐席 42 人”，而 CTI 日志与 .et 排班只有 24 个坐席；柱状图横轴到 13 时，与 09:30 的时钟矛盾。
- **建议**：login_screen / 大屏的 dt 参数传 2026-10-15 的业务时间（与 CTI 日志同日），在线坐席数取 CTI 日志同一时刻的在线数（≤ 24），柱状图的最后一个时段不晚于时钟。ocr_text 取 art.meta["ocr_lines"]。位置：government/g_images.py 第 130 行起。

## government-r2-03〔可选 · minor / 一般〕截图/12345热线坐席排班表_截图.tif 等 2 个文件

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **文件**：截图/12345热线坐席排班表_截图.tif；热线/话务坐席排班与系统账号.et
- **问题**：【新发现】排班截图与 .et 排班表的班次不一致，而 scenario 与脚本注释都说两者是同一坐席名单、同一数据源。
- **证据**：Z106–Z109 同一周，tif 里 Z106 为 晚班/中班/休/中班/休，.et 同周为 早班/休/早班/晚班/晚班；姓名与手机号两者一致。
- **建议**：截图的数据取自 .et 同一周同一份班次（脚本里共用一个排班数据结构），或把 scenario 改成“上一周的截图”并让两周班次各自合理。位置：government/g_images.py 第 76 行起、g_sheets.py 第 268 行起。

## government-r2-04〔可选 · minor / 一般〕证书/政务服务网/zwfw.linlan-data.example.crt 等 8 个文件

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **文件**：证书/政务服务网/zwfw.linlan-data.example.crt；证书/统一身份认证/ids-fullchain.pem；证书/根证书/临澜政务内部根CA.cer；证书/电子印章/seal-sign.der；证书/电子印章/seal-server.pfx；证书/电子证照/dzzz-truststore.jks；证书/统一身份认证/ids.linlan-data.example.p12；运维/VPN/linlan-data-ops.ovpn
- **问题**：【新发现】政务内部根 CA、衡印政务服务 CA 与四张叶证书的 notBefore 都是工具包默认起点 2024-05-20；四张叶证书（zwfw、ids 到 2026-08-23，seal-server、seal-sign 到 2026-05-20）在语料 2026-10/11 的时间线里已过期，且与交接文档里的域名证书清单对不上。
- **证据**：主会话与复核者用 openssl 实测：四张均 notBefore=2024-05-20 01:30 GMT；zwfw 与 ids 叶证书 notAfter=2026-08-23，seal-sign.der 的 notAfter=2026-05-20，都早于语料时间线；交接文档的证书清单写 www 域名证书到期 2027-09-18，与这些证书无对应。主会话补充扫描（fmtkit.extract 抽出的 DER 时间，加密文件用 manifest 登记的口令解开）：seal-server.pfx 里的衡印政务服务CA为 2024-05-20 至 2039-05-17，seal-server 叶证书为 2024-05-20 至 2026-05-20（要用口令解开才看得到）；dzzz-truststore.jks（根 CA 与衡印 CA）、ids.linlan-data.example.p12（ids 叶证书与根 CA）与 linlan-data-ops.ovpn（只内嵌根 CA）也都是2024-05-20 起，一并处理。
- **建议**：叶证书用 crypto.server_certificate(…, not_before=<2025–2026 年的签发日>, days=365 或 730)（media 的做法见 media/ops.py 第 186–191、340–382 行），使叶证书在 2026-11 仍有效，根 CA 用较早的 not_before 与 10 年期；到期日与交接文档的证书清单对齐：zwfw 证书的 SAN 含 www 域名，清单写 www 证书 2027-09-18 到期，取 not_before=2025-09-18、days=730 即可对上。证书的 fingerprint、serial、CN 若已作为埋设值登记，需同步 manifest。所有证书（含 pfx、p12、jks、ovpn 内嵌的）都显式传 not_before；同一张证书多处重新生成时传同样的值。位置：证书全在 government/pkiobj.py 里生成：第 26 行 root_ca（days=7300）、第 32 行 hengyin_ca（5475）、第 37、44、51、58 行（zwfw_cert、ids_cert、seal_server_cert、seal_sign_cert），都没有传 not_before；pkiobj.py 目前既没有 import datetime 也没有导入 D：先加 from .common import D（common.py 第 27 行，D(y, m, d, hh, mm) 返回 datetime；common 只导入 plan 与 profile，不会与 pkiobj 循环导入），再用 crypto.ca_certificate / server_certificate 的 not_before、days 参数即可，如 not_before=D(2025, 9, 18)。第 65 行 dzzz_cert 目前没有被任何生成函数调用，可一并改或删除。g_crypto.py 与 g_netops.py（第 177 行 ovpn 内嵌根 CA）取的都是 pkiobj 的同一个缓存对象，不用另改。验证：python -I scripts/residue_scan.py testdata/corpus/government --only x509_time 应为 0 命中（脚本会用 manifest 里登记的口令解开 .p12 / .pfx / .jks；自己用 fmtkit.extract 核对时也要把口令作为第 3 个参数传入，否则看不到加密 certBag 里的叶证书）；peek 打开证书确认有效期。JKS 的条目时间戳（与证书 notBefore 无关的另一处默认值）见本行业的 government-r2-13。

## government-r2-05〔可选 · minor / 一般〕公文/加密_关于2026年度政务云资源扩容采购预算的请示.docx

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【新发现】请示正文有两处 printf 转义残留，且存储一行的金额算错。
- **证据**：正文出现“下浮 5%% 测算”“可用度不低于 99.95%%”；1.2PB × 0.35 万元/TB = 420 万元，正文写 416.5 万元；四项预算相加 1,286.5 万元成立。（原清单所称“与目录数 1,286 撞车”指另一份手册里的资源条目数，属数字巧合，核实后不列为缺陷。）
- **建议**：去掉多写的 %%（该字符串没有经过 % 格式化时直接写 %）；存储一行金额按 1.2PB × 0.35 万元/TB 重算（或改容量、单价使其乘得 416.5），并让预算表合计、正文与“资金来源”处的 1,286.5 万元同步自洽。加密文件的口令与 manifest 不变。位置：government/g_office.py 第 651 行起。

## government-r2-06〔可选 · minor / 一般〕交接/政务数据共享交换平台运维手册_v3.2.docm

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【新发现】手册对 sjgx-db02 的角色自相矛盾。
- **证据**：第 1 节与部署表写 sjgx-db02 是 RAC 第二节点，第 6 节应急预案却写“ADG 备库（sjgx-db02）”，资产台账也写备库。
- **建议**：统一 sjgx-db02 的角色（建议保留与资产台账一致的“ADG 备库”，同时把第 1 节与部署表里的 RAC 第二节点改成另一台主机或改成备库描述），并检查全语料里引用 sjgx-db02 的其他文件。位置：government/g_office.py 第 357 行起。

## government-r2-07〔可选 · minor / 一般〕开发/12345工单数据分析.ipynb

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【新发现】澜川银行的单位缩写 lcbnk（工具包默认值）漏进了本行业的文件：ipynb 的 notebook 级 metadata 里测试标记的键名是 lcbnk。上一轮报告称语料中 lcbnk 为 0 次，不准确（ncx 已改，ipynb 没改）。
- **证据**：主会话逐字节扫描暂存区语料（含 zip 成员）：除 finance-bank 外，下列文件含 lcbnk。工具包 A2 已给出参数，旧版只能靠字节替换绕开。
- **建议**：改用 A2 新参数直接写：write_ipynb(…, meta_key="test_sample")（键名用中性名，抽取与校验只看标记文字）（见 testdata/tools/README.md 第 3.3 节“写入器的可选参数”）。调用位置：government/g_dev.py 第 135 行的 T.write_ipynb。改后全行业再搜一遍 lcbnk，应为 0 处；其余字节不变。

## government-r2-08〔必修 · minor / 一般〕运维/会话/MobaXterm.ini

- **测试影响**：必修（风险标签缺少依据，评测的标准答案不对（privileged_account_exposure 没有对应的埋设值））
- **问题**：【新发现】MobaXterm.ini 的 risks 标了 privileged_account_exposure，但 planted 里没有任何高权限账号，标签与埋设值对不上。
- **证据**：risks 只标 privileged_account_exposure，但 planted 只登记了 xionglei、cloudop 两个普通运维账号（口令是加密 blob，按 password_hash 埋设）。核实：[Bookmarks] 里另有一条 RDP 书签“文件服务器 fs01”（10.61.5.60:3389，账号 Administrator），没有登记为埋设值，也没有保存口令；原清单只看了登记的账号，漏了这一条。
- **建议**：二选一：A. 把 Administrator（fs01 的 RDP 书签，10.61.5.60）登记为 account 埋设值（where 写 [Bookmarks]），保留标签；B. 认为只暴露账号名与主机、没有口令不算高权限账号暴露，则去掉标签，risks 留空（评测的误报反例）。去掉后 privileged_account_exposure 的文件数仍须 ≥ 4（government 现有 34）。位置：government/g_netops.py 第 281 行起。

## government-r2-09〔可选 · minor / 一般〕截图/视频会议MCU管理登录页.jpg 等 2 个文件

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **文件**：截图/视频会议MCU管理登录页.jpg；配置/vmeeting/MeetingClient.plist
- **问题**：【新发现】MCU 管理页截图地址栏的 IP 与客户端配置、台账里的 mcu01 地址不一致（复核者在看图时发现，未列入其 other_issues）。
- **证据**：截图地址栏与 manifest 埋设值为 https://10.61.26.11/mcu/login（ip 10.61.26.11）；MeetingClient.plist 的 ServerAddress 埋设为 10.61.26.10，台账里 mcu01 也是 10.61.26.10。核实：government/profile.py 第 274 行 vmeet 同时定义了 ip=10.61.26.10 与 mcu=10.61.26.11，台账与 plist 用前者、登录页地址栏用后者；登录页脚写“MCU-9600 V8.2 管理控制台”，与 mcu01 是同一台设备，台账没有登记 .11。
- **建议**：统一成同一个地址：优先把截图改成 10.61.26.10（改 url 参数，ocr_lines 与 manifest 里的 url、ip 埋设值同步），或把 plist 与台账改成 .11 并核对全语料对 mcu01 的引用。位置：government/g_images.py 第 108 行起。

## government-r2-10〔可选 · minor / 一般〕汇报/2026年数字政府建设工作汇报_局长办公会.pptx 等 3 个文件

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **文件**：汇报/2026年数字政府建设工作汇报_局长办公会.pptx；培训/政务数据安全培训课件_委办局数据联络员.pptm；汇报/城市运行指挥中心大屏建设方案评审.pptx
- **问题**：【补充·footer_date】幻灯片母版、版式与备注母版里缓存的页脚日期仍是工具包默认值 2024/5/20，与文档自己的 dt（2026 年）和叙事不符。这不是原清单里的缺陷，而是工具包新增 footer_date 参数后应顺带消除的残留。
- **证据**：主会话用 zipfile 扫描暂存区语料：该行业 manifest 里的全部 pptx / pptm（共 3 个）都命中，ppt/slideMasters/slideMaster1.xml、ppt/slideLayouts/slideLayout*.xml、ppt/notesMasters/notesMaster1.xml 等部件含“2024/5/20”。PowerPoint 打开时会按字段重算，但抽取文本与阅读器里看到的是缓存值。
- **建议**：在这些文件的 PptxBuilder(dt=…) 调用上传 footer_date=True，页脚与备注母版的日期随之取构建器的 dt，写成 年/月/日（不补零）；用法见 testdata/tools/README.md 第 3.3 节“写入器的可选参数”里 ooxml.pptx.PptxBuilder(footer_date=None) 一条。调用位置：government/g_slides.py 第 26、95、148 行的三处 PptxBuilder。只改缓存日期，幻灯片内容、manifest 条目、埋设值都不应变化；改后用 zipfile 或 peek 确认 ppt/ 下不再出现 2024/5/20。

## government-r2-11〔必修 · minor / 一般〕证书/电子印章/seal-server_enc.key

- **测试影响**：必修（风险标签与口径不符（加密文件的打开口令另行埋设在别的文件里，应标 password_reuse），影响风险判定的评测；同时复核 plaintext_credential）
- **问题**：【补充·password_reuse】加密私钥的口令已作为 credential 埋设在另一个文件里，按口径应标 password_reuse；上一轮因抽取器解不开加密私钥无法验证，工具包 A1 合入后可以补上。另请复核该文件现有的 plaintext_credential 标签。
- **证据**：manifest：证书/电子印章/seal-server_enc.key（PKCS#8 PBES2 口令加密，features=password_required）的 risks 为 [plaintext_credential]；口令作为 credential 埋设在 口令/加密文件口令通知.txt（四、第 2 项（key），note 用于打开 证书/电子印章/seal-server_enc.key）。主会话用 A1 后的 validate --json 验证：decrypted=true、password_used=true。finance-bank 与 healthcare 的同类加密私钥 risks 为空，本文件口径与之不一致。
- **建议**：在该文件的 risks 里加 password_reuse（validate 把“打开口令另行埋设在其他文件中”视为复用，见 testdata/tools/fmtkit/validate.py第 1322–1326 行）。government 的脚本不能直接在 c08 里加：risks 来自 plan.py 第 330 行的 F(…)，而 government/common.py 第 50 行的 add() 会把计划里的 password_reuse 全部剥掉、交给 Manifest.mark_password_reuse() 自动补；mark_password_reuse 只看本文件 planted 里的 credential，这个加密私钥只埋了 private_key，补不上；入口 government.py 第 91–97 行又会比对计划与实际，不一致就报“口令复用与计划不符”。做法：plan.py 第 330 行这一项的风险列表加 PR；common.py 的 add() 对“打开口令另行埋设在其他文件中”的加密文件保留 password_reuse（例如用一个集合 ENC_REUSE = {"证书/电子印章/seal-server_enc.key"} 判断），其余文件维持现状。finance-bank 与 healthcare 的脚本把计划里的 risks 原样传给 m.add，不受影响。同时按口径复核 plaintext_credential：口令保护的加密容器本身不算明文凭据（testdata/README.md 风险代码表写的是“口令保护的 p12、加密文档本身不算”，加密私钥按同一口径；finance-bank 的 lcb_plan.py 第 227 行也是这样处理），若去掉，government 的 plaintext_credential 文件数仍须 ≥ 4（现有 107）。生成位置：government/g_crypto.py 第 84 行起的 c08_seal_enc_key（不用改）。验收：validate --strict 仍 0 错 0 警；password_reuse 文件数比改前多 1。

## government-r2-12〔可选 · minor / 一般〕网络/设备配置/LL-CORE-SW01_vrp.cfg 等 3 个文件

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **文件**：网络/设备配置/LL-CORE-SW01_vrp.cfg；网络/设备配置/LL-RTR-EXT-01_ios.cfg；归档/防火墙与交换机配置备份_20261015.tar.gz
- **问题**：【补充·扫描】两份网络设备配置与配置备份包里的“最后修改时间”是工具包默认值 2024-05-20 09:30，与 2026 年 10 月的备份日期和设备变更记录不符。
- **证据**：主会话用 fmtkit.extract 抽取文本核对：LL-CORE-SW01_vrp.cfg 头部为 “!Last configuration was updated at 2024-05-20 09:30:00+08:00”；LL-RTR-EXT-01_ios.cfg 头部为 “! Last configuration change at 09:30:00 CST Mon May 20 2024 by admin”；防火墙与交换机配置备份_20261015.tar.gz 里的华为 VRP 配置也是同一行。其他 11 个行业的设备配置没有这一类残留。
- **建议**：opsfmt.write_huawei_vrp(…, dt=…) 与 write_cisco_ios(…, dt=…) 显式传最后一次变更时间（早于备份日 2026-10-15，与变更记录、工单里的时间一致），两台设备不要同一时刻。位置：government/g_netops.py 第 22 行（write_huawei_vrp）、第 114 行（write_cisco_ios），government/g_archive.py 第 150 行（备份包里的 VRP 配置）。验证：抽取文本搜 2024-05-20 与 May 20 2024 应为 0。

## government-r2-13〔可选 · minor / 一般〕证书/电子证照/dzzz-truststore.jks

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【补充·扫描】证书/电子证照/dzzz-truststore.jks 里 2 个密钥库条目的创建时间戳是工具包默认值 2024-05-20 09:30:00（北京时间），与本行业 2026 年 6—11 月的业务时间线不符。这是 JKS 头部里每个条目的 8 字节毫秒时间戳，抽取文本看不到；证书类 r2 条目只改证书的 not_before，改完后条目时间戳仍是默认值，所以需要单独处理。
- **证据**：独立复核（不依赖扫描脚本）：按 JKS 格式（魔数 FEEDFEED、版本 2、2 个条目）逐条解析，条目为 linlan-root 与 hengyin-gov-ca（都是可信证书条目）；每个条目的 8 字节大端毫秒时间戳都是 1716168600000（字节 00 00 01 8f 93 9e a9 c0）= 2024-05-20T01:30:00Z = 北京时间 2024-05-20 09:30:00，正是 fmtkit.common.DEFAULT_DT。另用不解析结构的办法在原始字节里搜这 8 个字节，命中偏移 29、1237，与条目数一致。全语料 12 个 JKS（25 个条目）都是这个值，没有一个传过 dt。该 JKS 里证书的 notBefore 也是默认值，已在 government-r2-04 里。
- **建议**：在 government/g_crypto.py 第 94 行（c09_dzzz_jks：crypto.jks_keystore(trusted=[("linlan-root", pkiobj.root_ca()), ("hengyin-gov-ca", pkiobj.hengyin_ca())], password=CRED["jks"], rng=r)）上显式传 dt=<业务时间>（pki.jks_keystore 的 dt 参数：条目创建时间，naive 按 +08:00，所有条目共用这一个时间；crypto.jks_keystore 是同一个函数，fmtkit.crypto.tls_bundle 内部也是这样用 dt=not_before 的）。取值：取电子证照服务信任库建立或加入 hengyin-gov-ca 的时间：不早于 pkiobj.root_ca() 与 pkiobj.hengyin_ca()（pkiobj.py 第 26、32 行，government-r2-04 修后的 notBefore）中较晚的一张，并在 2026 年 6—11 月的时间线内（g_crypto.py 需要从 .common 再导入 D，如 dt=D(2026, 7, 3, 14, 20)）；不要取 09:30:00 这种整点，也不要与证书 notBefore 同一秒（真实 keytool 的创建时间是导入当时的时刻）。验证：python -I scripts/residue_scan.py testdata/corpus/government --only jks_entry 应为 0 命中；或自己按 JKS 格式读条目时间戳，应落在上述区间、且不早于库内任一证书的 notBefore。manifest 的 planted、scenario 都不需要变。

## government-r2-14〔可选 · minor / 一般〕交接/网站群运维交接文档_青篁移交信息中心.docx

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【补充·扫描】交接文档里内嵌的“网站群管理系统”登录页截图，页脚写着“Copyright © 2024 临澜市政务服务和数据管理局 版权所有”：年份 2024 同样是 images.login_screen 缺省 dt（DEFAULT_DT）推出来的，而文档自己的 dt 是 2026-08-20（government 时间线 2026 年 6—11 月）。government 现有条目只涉及 g_images.py 的两张图（r2-02 的大屏 webp、r2-09 的 MCU 登录页，后者传了 footer，不受影响），这一张在 g_office.py 里，没有人提过。
- **证据**：manifest 该 docx 条目的 ocr_text 含“Copyright © 2024 临澜市政务服务和数据管理局 版权所有”（ocr_text 取自内嵌图的 meta["ocr_lines"]，g_office.py 第 352 行）。源码：government/g_office.py 第 246–248 行 images.login_screen("临澜市政府网站群管理系统", …, org=ORG, captcha="7K3Q", width=900, height=540, fmt="png") 没有 dt，也没有 footer；images.py 第 1174 行在 footer 缺省时用 dt.year 写页脚。同一函数里紧接着的 DocxBuilder(dt=D(2026, 8, 20, 15, 30)) 说明文档时间是 2026 年。
- **建议**：在 government/g_office.py 第 246 行的 images.login_screen(…) 调用上加 dt=D(2026, 8, 19, 10, 0)（D 是本文件已导入的 .common.D；只用它的年份，取交接日 2026-08-20 之前即可），页脚随之变成“Copyright © 2026 …”。保持 org=ORG 不变，不要改用 footer=。manifest 的 ocr_text 由 shot.meta["ocr_lines"] 自动更新，埋设值不变。验证：python -I scripts/residue_scan.py testdata/corpus/government --only ocr_text 里该 docx 应为 0 命中（government-r2-02 的 webp 另算）。
