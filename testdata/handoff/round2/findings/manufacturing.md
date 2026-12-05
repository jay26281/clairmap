# manufacturing（衡钧装备） 第二轮复核结果

结论：needs_fix；本轮 7 条：必修 3、可选 4（blocker 0、major 1、minor 6；续修 0、新发现 4、补充改进 3）；本轮核对本行业文件 45 个。

> 第二轮定点复核（复验上一轮 blocker / major、核对工具包新参数能消除的残留、补充扫描）：上一轮的 1 个 blocker 与 7 个 major 全部确认已修，minor 抽验也已修。本轮新发现一条 major：运维密钥/tan.siyuan/known_hosts 的第 4 条哈希主机漏登记（与 media-11、internet 同一缺陷）。其余为 minor：MES 过站日志仍有工位次序与“首台”表述的小矛盾、HMI 便签照片的测试标记画出纸外、真实银行名，以及缓存库时间戳与页脚日期。主会话补充扫描（二进制与元数据）另补一条：MES 门户 JKS 条目时间戳是工具包默认值。本清单共 7 条：blocker 0、major 1、minor 6；其中续修上一轮 0 条、新发现 4 条、补充改进 3 条。 按是否影响产品测试分级：必修 3 条（manufacturing-r2-01、manufacturing-r2-03、manufacturing-r2-04），其余 4 条可选。

## manufacturing-r2-01〔必修 · major / 严重〕运维密钥/tan.siyuan/known_hosts

- **测试影响**：必修（标注不完整：文件里的哈希主机条目没有登记为埋设值，评测时会把正确识别算成多报）
- **问题**：【新发现】known_hosts 有 4 条哈希主机条目，manifest 只登记了 3 条；第 4 条未登记也没有“明文为”的 note（与 media-11 同类缺陷，media 已修，本行业未修）。
- **证据**：文件里 4 行 |1|…哈希，planted 只有 3 条 host。主会话用 HMAC-SHA1 验证第 4 条 |1|UZkvWoPW… 的明文是 iot.hengjun-equip.example。原因：第一个条目写了 bastion 的主机名与 IP 两个 hosts，各生成一行，而脚本取 a.meta["hosts"][:3] 只登记前 3 条。
- **建议**：去掉 [:3] 切片，登记全部 4 条，第 4 条 note 写“明文为 iot.hengjun-equip.example”；scenario 里“条目只覆盖堡垒机、数采网关和设备联网平台几台”的描述与 4 条核对一致。位置：manufacturing/ops.py 第 436–445 行。此条 manifest 新增 1 个 host 埋设值，属预期变化。

## manufacturing-r2-02〔可选 · minor / 一般〕MES/logs/station-report-20260920.log

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【新发现】（manufacturing-04 的残留）MES 过站日志仍有工位次序与“首台”表述的小矛盾。
- **证据**：H500-26077 在 02:04 过 ST09、02:15 就“整机下线”，而 ST06/ST07/ST08 才在 02:31/03:05/03:34 过站；H500-26073 在 09:36 已“回退测试完成”，ST06–ST09 仍在 09:43–10:14 过站；H500-26077 同时被称为“试生产 3”和“试生产第 1 台”；毫秒位恒为 ,000；ST07 扫码枪 IP 写成 192.168.71.69（与 ST04 相同）。
- **建议**：每台整机的过站次序按工艺路线单调（ST01→…→ST11），下线事件晚于最后一个工位；“试生产第 N 台”的编号全日志唯一一致；毫秒位随机；ST07 的 IP 取工位表里的真实地址。位置：manufacturing/text.py 第 288 行起。

## manufacturing-r2-03〔必修 · minor / 一般〕截图/L2线HMI屏边便签照片.jpg

- **测试影响**：必修（图片上实际能读出的文字与 ocr_text 不一致，影响 OCR 评测）
- **问题**：【新发现】便签照片里的测试标记文字越过纸条右缘，后半段落在深色背景上几乎不可读。
- **证据**：标记“【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA”越过便签右缘，“- FICTIONAL DATA”在深棕背景上不可读（复核者裁剪放大确认）。
- **建议**：标记放在便签内或照片边缘的空白处，保证放大后可读且不被背景吞掉；ocr_text 取 art.meta["ocr_lines"]。位置：manufacturing/pdfimg.py 第 374 行起。

## manufacturing-r2-04〔必修 · minor / 一般〕采购部/SRM供应商门户账号与付款信息（2026年度）.xlsx 等 2 个文件

- **测试影响**：必修（违反虚构规则（testdata/README.md 第 1 条：不得出现真实单位、平台、节目名））
- **文件**：采购部/SRM供应商门户账号与付款信息（2026年度）.xlsx；邮件/采购部/鸿屹传动9月对账确认.msg
- **问题**：【新发现】修复阶段固定的开户行用了真实银行名“农业银行”。
- **证据**：主会话扫描：“农业银行”共 5 处（SRM xlsx 4 处、msg 1 处），如“农业银行溧川城北支行”“农业银行常州武进支行”。testdata/README.md 第 1 条：不得把真实单位写成客户、供应商或受害方。
- **建议**：开户行改成虚构行名（可用本语料已有的虚构银行，或另起虚构名称），xlsx 与 msg 的收款账号、开户行保持一致；账号的埋设值（bank_card / 对公账号）不变。位置：manufacturing.py 第 224、227 行（外部单位 profile 里的 bank 字段），改这里即可同步到 xlsx 与 msg。

## manufacturing-r2-06〔可选 · minor / 一般〕设备动力部/点检平板返修/hj_inspect_cache.db

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【补充·扫描】缓存库里 test_sample_marker.generated_at 仍是工具包默认值 2024-05-20 09:30:00，与 2026 年的场景和库内记录的时间不符。
- **证据**：test_sample_marker 表（make_sqlite 的 marker 表）的 generated_at 列为 2024-05-20 09:30:00；主会话用 sqlite3 读取暂存区语料核对。同一语料里 government 的 hotline sqlite 已传 dt，不受影响。
- **建议**：给 sqlitefmt.make_sqlite(…) 传 dt=<该缓存库的业务时间>（标记表的生成时间取 dt，默认 DEFAULT_DT；见 testdata/tools/fmtkit/sqlitefmt.py 的参数说明），取值不早于库内最近一条记录的时间。调用位置：manufacturing/ops.py 第 637 行的 sqlitefmt.make_sqlite(tables={…})。其余表内容与埋设值不变；sqlite 文件字节本就允许跨平台不同，以内容为准验证。

## manufacturing-r2-07〔可选 · minor / 一般〕汇报材料/2026年上半年智能制造推进汇报.pptx 等 3 个文件

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **文件**：汇报材料/2026年上半年智能制造推进汇报.pptx；质量部/HJ-VMC系列主轴异响质量问题8D报告.pptx；装配车间/L2卧加线MES V4.2切换启动会（宏版）.pptm
- **问题**：【补充·footer_date】幻灯片母版、版式与备注母版里缓存的页脚日期仍是工具包默认值 2024/5/20，与文档自己的 dt（2026 年）和叙事不符。这不是原清单里的缺陷，而是工具包新增 footer_date 参数后应顺带消除的残留。
- **证据**：主会话用 zipfile 扫描暂存区语料：该行业 manifest 里的全部 pptx / pptm（共 3 个）都命中，ppt/slideMasters/slideMaster1.xml、ppt/slideLayouts/slideLayout*.xml、ppt/notesMasters/notesMaster1.xml 等部件含“2024/5/20”。PowerPoint 打开时会按字段重算，但抽取文本与阅读器里看到的是缓存值。
- **建议**：在这些文件的 PptxBuilder(dt=…) 调用上传 footer_date=True，页脚与备注母版的日期随之取构建器的 dt，写成 年/月/日（不补零）；用法见 testdata/tools/README.md 第 3.3 节“写入器的可选参数”里 ooxml.pptx.PptxBuilder(footer_date=None) 一条。调用位置：manufacturing/office.py 第 507、562、600 行的三处 PptxBuilder。只改缓存日期，幻灯片内容、manifest 条目、埋设值都不应变化；改后用 zipfile 或 peek 确认 ppt/ 下不再出现 2024/5/20。

## manufacturing-r2-08〔可选 · minor / 一般〕证书/mes/mes-tomcat.jks

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【补充·扫描】证书/mes/mes-tomcat.jks 里 2 个密钥库条目的创建时间戳是工具包默认值 2024-05-20 09:30:00（北京时间），与本行业 2026 年的业务时间线不符。这是 JKS 头部里每个条目的 8 字节毫秒时间戳，抽取文本看不到；证书类 r2 条目只改证书的 not_before，改完后条目时间戳仍是默认值，所以需要单独处理。
- **证据**：独立复核（不依赖扫描脚本）：按 JKS 格式（魔数 FEEDFEED、版本 2、2 个条目）逐条解析，条目为 mes-tomcat（私钥条目）与 hj-ot-root（可信证书条目）；每个条目的 8 字节大端毫秒时间戳都是 1716168600000（字节 00 00 01 8f 93 9e a9 c0）= 2024-05-20T01:30:00Z = 北京时间 2024-05-20 09:30:00，正是 fmtkit.common.DEFAULT_DT。另用不解析结构的办法在原始字节里搜这 8 个字节，命中偏移 28、3696，与条目数一致。全语料 12 个 JKS（25 个条目）都是这个值，没有一个传过 dt。该 JKS 里证书的 notBefore 已按业务时间传（本行业没有证书类 r2 条目），只有条目时间戳是默认值。
- **建议**：在 manufacturing/ops.py 第 375–376 行（crypto.jks_keystore(private=[("mes-tomcat", msrv, [msrv, ca])], trusted=[("hj-ot-root", ca)], password=refs.JKS_PW, rng=r)）上显式传 dt=<业务时间>（pki.jks_keystore 的 dt 参数：条目创建时间，naive 按 +08:00，所有条目共用这一个时间；crypto.jks_keystore 是同一个函数，fmtkit.crypto.tls_bundle 内部也是这样用 dt=not_before 的）。取值：叶证书 msrv 的 not_before 是 2026-08-20 11:00（ops.py 第 373–374 行），但证书/7月证书续期交接（给涂小川）.txt（7 月写的）第 3 条已经列出 mes-tomcat.jks，8 月 20 日才创建的密钥库不该出现在 7 月的便条里。要自洽就把 msrv 的 not_before 也提前到 7 月上旬（第 374 行改成 _dt.datetime(2026, 7, 6, 11, 0)，days=730 不变；没有别的文件引用 2026-08-20），dt 取同一天稍晚的非整点时刻，如 dt=_dt.datetime(2026, 7, 6, 11, 40)（朔方软件交付 MES V4.2 时生成并导入）；不要取 09:30:00 这种整点，也不要与证书 notBefore 同一秒（真实 keytool 的创建时间是导入当时的时刻）。manufacturing 的证书都已传 not_before（根 CA hj-ot-root 是 2023 年），所以证书 r2 条目没有覆盖，只有这个条目时间戳漏传。验证：python -I scripts/residue_scan.py testdata/corpus/manufacturing --only jks_entry 应为 0 命中；或自己按 JKS 格式读条目时间戳，应落在上述区间、且不早于库内任一证书的 notBefore。manifest 的 planted、scenario 都不需要变。
