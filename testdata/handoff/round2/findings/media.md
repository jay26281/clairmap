# media（泱声传媒） 第二轮复核结果

结论：needs_fix；本轮 8 条：必修 1、可选 7（blocker 0、major 0、minor 8；续修 2、新发现 3、补充改进 3）；本轮核对本行业文件 41 个。

> 第二轮定点复核（复验上一轮 blocker / major、核对工具包新参数能消除的残留、补充扫描）：上一轮的 12 个 major 全部确认已修，没有需要续修的 major；media-16（minor）未修成：融媒体汇报 pptx 的内嵌大屏图仍显示工具包默认日期 2024-05-20，且上轮修复记录称已传 dt、脚本里其实没有。另有 media-12 的残留（客户端证书在 VPN 登录日志之前已过期）、Navicat 与 ipynb 里残留 lcbnk、值机员班次矛盾、真实节目名，以及缓存库时间戳与页脚日期。主会话补充扫描（二进制与元数据）另补一条：媒资 Web 端 JKS 条目时间戳是工具包默认值。本清单共 8 条：blocker 0、major 0、minor 8；其中续修上一轮 2 条、新发现 3 条、补充改进 3 条。 按是否影响产品测试分级：必修 1 条（media-r2-05），其余 7 条可选。

## media-r2-01〔可选 · minor / 一般〕汇报材料/2026年融媒体技术平台建设进展汇报.pptx

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【续 media-16（未修）】pptx 第 3 页内嵌的大屏截图右上角仍是工具包默认时间 2024-05-20 09:30:00，与图的副标题“2026 年 1—7 月”和备注“7 月底从大屏上截的”矛盾。上轮修复记录称“大屏截图传 dt(7,30,9,30)”，脚本里其实没有这个参数。
- **证据**：ppt/media/image1.png 看图：右上为 2024-05-20 09:30:00；manifest 该文件的 ocr_text 同样含“2024-05-20 09:30:00”。media/office.py 第 556 行起的 IMG.dashboard_screenshot("融媒体平台运行概况", […], fmt="png", subtitle=…, width=1100) 调用没有 dt 参数（dashboard_screenshot 的 dt 默认 DEFAULT_DT）。主会话已核对脚本与 manifest。
- **建议**：给该 dashboard_screenshot 调用传 dt=2026-07-30 09:30（与备注一致），ocr_text 随之更新为新时间；pptx 的 manifest 条目 ocr_text 取 art.meta["ocr_lines"] 的最新值。修复记录里按实际改动写，不要沿用上轮的说法。同文件的页脚日期另见本行业的 footer_date 条目，可同次修改。

## media-r2-02〔可选 · minor / 一般〕远程运维/VPN/泱声传媒厂家远程维护.ovpn 等 3 个文件

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **文件**：远程运维/VPN/泱声传媒厂家远程维护.ovpn；播出部/播出值机日志（2026年10月1日-10月7日）.log；播出部/主控机房值机交接班记录（2026-10-01夜班）.txt
- **问题**：【续 media-12（残留）】ovpn 里内嵌的客户端证书有效期是 2026-06-10 至 2026-09-08，而 10 月初的值机文件仍记录凌波的 lingbo-wqm 账号经 VPN 登录，证书在登录时已过期。
- **证据**：复核者：ovpn 的 <ca>/<cert>/<key> 经 openssl 可解析、签发链与私钥正确（上轮已修）；<cert> CN=lingbo-wqm 的有效期为 2026-06-10~09-08（media/ops.py 第 189–191 行：not_before=dt(6, 10, 9), days=90）。主会话核对：技术中心/SSL VPN登录审计导出（2026-09）.csv 的 lingbo-wqm 登录止于 09-08，与有效期一致；但 播出值机日志 2026-10-02 01:12 记“厂家 lingbo-wqm 经 VPN 登录 10.91.10.21”，主控机房值机交接班记录（2026-10-01夜班）01:05 记“凌波广电邬启明远程（VPN 账号 lingbo-wqm）”，都晚于证书到期。
- **建议**：二选一：把客户端证书的 days 改成 365（有效期覆盖 10 月之后），ovpn、证书相关的埋设值（序列号、指纹、CN，若登记过）同步；或把 10 月初两个文件里的 VPN 登录改成通过堡垒机或其他账号，并在 VPN 审计里体现证书过期后的拒绝记录。改后用 openssl 核对 ovpn 内嵌 <cert> 的 notAfter 晚于所有引用该账号的日志时间。

## media-r2-03〔可选 · minor / 一般〕远程运维/Navicat/直播与发布平台数据库连接.ncx 等 2 个文件

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **文件**：远程运维/Navicat/直播与发布平台数据库连接.ncx；数据分析/国庆期间泱视频收视分析.ipynb
- **问题**：【新发现】澜川银行的单位缩写 lcbnk（工具包默认值）漏进了本行业的文件：Navicat .ncx 的 SettingsSavePath 写成 C:\Users\lcbnk\Documents\Navicat\…；ipynb 的 notebook 级 metadata 里测试标记的键名是 lcbnk。其他行业已替换而 media 未处理。
- **证据**：主会话逐字节扫描暂存区语料（含 zip 成员）：除 finance-bank 外，下列文件含 lcbnk。工具包 A2 已给出参数，旧版只能靠字节替换绕开。
- **建议**：改用 A2 新参数直接写：write_navicat_ncx(…, win_user=<本单位运维人员的 Windows 用户名>)；write_ipynb(…, meta_key="test_sample")（键名用中性名，抽取与校验只看标记文字）（见 testdata/tools/README.md 第 3.3 节“写入器的可选参数”）。调用位置：media/ops.py 第 319 行的 write_navicat_ncx、第 466 行的 write_ipynb。改后全行业再搜一遍 lcbnk，应为 0 处；其余字节不变。

## media-r2-04〔可选 · minor / 一般〕播出部/播出值机日志（2026年10月1日-10月7日）.log

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【新发现】（media-05 的残留）同一值机员的班次与交接逻辑自相矛盾。
- **证据**：值机员隋雨晴从 00:30 到 19:35 连续记录，并在 08:00 记“夜班交接”，随后到 20:00 才换苗晨阳。
- **建议**：按班次写：夜班（如 00:00–08:00）由一人记录，08:00 交接给白班，白班到 20:00 再交晚班，记录人随班次变化；交接事件与记录人一致。位置：media/text.py 第 273 行起。

## media-r2-05〔必修 · minor / 一般〕播出部/泱声卫视2026年10月1日播出单.xlsx 等 3 个文件

- **测试影响**：必修（违反虚构规则（testdata/README.md 第 1 条：不得出现真实单位、平台、节目名））
- **文件**：播出部/泱声卫视2026年10月1日播出单.xlsx；播出部/播出值机日志（2026年10月1日-10月7日）.log；安全播出/2026年国庆期间安全播出保障方案与应急预案.docx
- **问题**：【新发现】使用了真实节目名《新闻联播》，违反“不得出现真实业务名称”的倾向（testdata/README.md 第 1 条）。
- **证据**：主会话扫描暂存区语料：“新闻联播”共 11 处（保障方案 docx 2 处、播出单 xlsx 2 处、值机日志 7 处）。
- **建议**：改成虚构的栏目名（如“泱声晚间新闻”），三个文件同步；播出单与值机日志里相关时段、条目号保持不变。位置：media/sheets.py 第 365 行、text.py 第 310、323 行、office.py 第 56 行。

## media-r2-06〔可选 · minor / 一般〕泱视频App/客户端缓存/ysvideo_cache.db

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【补充·扫描】缓存库里 test_sample_marker.generated_at 仍是工具包默认值 2024-05-20 09:30:00，与 2026 年的场景和库内记录的时间不符。
- **证据**：test_sample_marker 表（make_sqlite 的 marker 表）的 generated_at 列为 2024-05-20 09:30:00；主会话用 sqlite3 读取暂存区语料核对。同一语料里 government 的 hotline sqlite 已传 dt，不受影响。
- **建议**：给 sqlitefmt.make_sqlite(…) 传 dt=<该缓存库的业务时间>（标记表的生成时间取 dt，默认 DEFAULT_DT；见 testdata/tools/fmtkit/sqlitefmt.py 的参数说明），取值不早于库内最近一条记录的时间。调用位置：media/ops.py 第 631 行的 sqlitefmt.make_sqlite(tables={…})。其余表内容与埋设值不变；sqlite 文件字节本就允许跨平台不同，以内容为准验证。

## media-r2-07〔可选 · minor / 一般〕汇报材料/2026年融媒体技术平台建设进展汇报.pptx 等 3 个文件

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **文件**：汇报材料/2026年融媒体技术平台建设进展汇报.pptx；汇报材料/IPTV头端扩容改造方案（评审稿）.pptx；节目制作/中秋晚会制作统筹会（宏版倒计时）.pptm
- **问题**：【补充·footer_date】幻灯片母版、版式与备注母版里缓存的页脚日期仍是工具包默认值 2024/5/20，与文档自己的 dt（2026 年）和叙事不符。这不是原清单里的缺陷，而是工具包新增 footer_date 参数后应顺带消除的残留。
- **证据**：主会话用 zipfile 扫描暂存区语料：该行业 manifest 里的全部 pptx / pptm（共 3 个）都命中，ppt/slideMasters/slideMaster1.xml、ppt/slideLayouts/slideLayout*.xml、ppt/notesMasters/notesMaster1.xml 等部件含“2024/5/20”。PowerPoint 打开时会按字段重算，但抽取文本与阅读器里看到的是缓存值。
- **建议**：在这些文件的 PptxBuilder(dt=…) 调用上传 footer_date=True，页脚与备注母版的日期随之取构建器的 dt，写成 年/月/日（不补零）；用法见 testdata/tools/README.md 第 3.3 节“写入器的可选参数”里 ooxml.pptx.PptxBuilder(footer_date=None) 一条。调用位置：media/office.py 第 562、620、658 行的三处 PptxBuilder。只改缓存日期，幻灯片内容、manifest 条目、埋设值都不应变化；改后用 zipfile 或 peek 确认 ppt/ 下不再出现 2024/5/20。

## media-r2-08〔可选 · minor / 一般〕证书/mam/mam-keystore.jks

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【补充·扫描】证书/mam/mam-keystore.jks 里 2 个密钥库条目的创建时间戳是工具包默认值 2024-05-20 09:30:00（北京时间），与本行业 2026 年的业务时间线不符。这是 JKS 头部里每个条目的 8 字节毫秒时间戳，抽取文本看不到；证书类 r2 条目只改证书的 not_before，改完后条目时间戳仍是默认值，所以需要单独处理。
- **证据**：独立复核（不依赖扫描脚本）：按 JKS 格式（魔数 FEEDFEED、版本 2、2 个条目）逐条解析，条目为 mam-web（私钥条目）与 ys-root（可信证书条目）；每个条目的 8 字节大端毫秒时间戳都是 1716168600000（字节 00 00 01 8f 93 9e a9 c0）= 2024-05-20T01:30:00Z = 北京时间 2024-05-20 09:30:00，正是 fmtkit.common.DEFAULT_DT。另用不解析结构的办法在原始字节里搜这 8 个字节，命中偏移 25、3763，与条目数一致。全语料 12 个 JKS（25 个条目）都是这个值，没有一个传过 dt。该 JKS 里证书的 notBefore 已按业务时间传（本行业没有证书类 r2 条目），只有条目时间戳是默认值。
- **建议**：在 media/ops.py 第 383–384 行（crypto.jks_keystore(private=[("mam-web", msrv, [msrv, ca])], trusted=[("ys-root", ca)], password=JKS_PW, rng=r)）上显式传 dt=<业务时间>（pki.jks_keystore 的 dt 参数：条目创建时间，naive 按 +08:00，所有条目共用这一个时间；crypto.jks_keystore 是同一个函数，fmtkit.crypto.tls_bundle 内部也是这样用 dt=not_before 的）。取值：叶证书 msrv 的 not_before 是 dt(2, 3, 10)（ops.py 第 381–382 行，media/_util.py 的 dt(月, 日, 时, 分) 即 2026-02-03 10:00），dt 取同一天稍晚的非整点时刻，如 dt=dt(2, 3, 11, 20)；不要取 09:30:00 这种整点，也不要与证书 notBefore 同一秒（真实 keytool 的创建时间是导入当时的时刻）。media 的证书都已传 not_before（media-16 已修，根 CA ys-root 是 2025 年），所以证书 r2 条目没有覆盖，只有这个条目时间戳漏传。验证：python -I scripts/residue_scan.py testdata/corpus/media --only jks_entry 应为 0 命中；或自己按 JKS 格式读条目时间戳，应落在上述区间、且不早于库内任一证书的 notBefore。manifest 的 planted、scenario 都不需要变。
