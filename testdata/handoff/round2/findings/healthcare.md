# healthcare（临澜市中心医院） 第二轮复核结果

结论：needs_fix；本轮 9 条：必修 2、可选 7（blocker 0、major 2、minor 7；续修 1、新发现 3、补充改进 5）；本轮核对本行业文件 43 个。

> 第二轮定点复核（复验上一轮 blocker / major、核对工具包新参数能消除的残留、补充扫描）：上一轮的 3 个 blocker 与 10 个 major 中 11 条确认已修，healthcare-09（医保自查报告）部分修好：违规类型的 6 类轮转已消除，但重写引入了“72%%”排版错误，且“涉及金额最大的 18 份占 29%”的数字仍不自洽。healthcare-11 的截图与 xlsx 同构，只剩列字母不对应的小瑕疵。其余是出院导出表的住院费用与临床常识不符、HL7 日志 PV1 字段被截断，以及两项工具包改进（页脚日期、加密 OpenSSH 私钥补 password_reuse）。主会话补充扫描（二进制与元数据）另补三条：运维 known_hosts 的 7 条哈希主机只登记了 3 条（major），集成平台信任库 JKS 条目时间戳是工具包默认值，厂商远程维护 ovpn 内嵌的是虚构 PEM 块。本清单共 9 条：blocker 0、major 2、minor 7；其中续修上一轮 1 条、新发现 3 条、补充改进 5 条。 按是否影响产品测试分级：必修 2 条（healthcare-r2-06、healthcare-r2-07），其余 7 条可选。

## healthcare-r2-01〔可选 · major / 严重〕报告/2024年第三季度医保基金使用自查报告.pdf

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【续 healthcare-09（部分修好）】违规类型已按比例随机分布（重复收费 10、超限定支付 4、分解住院 1、串换 1、超标准 2 等，不再 6 类轮转），但重写新引入两个问题：① 正文出现“72%%”排版错误；② “涉及金额最大的 18 份占 29%”与表内数据、总额不自洽。
- **证据**：① PDF 第二节正文“……三类合计 37 份、涉及金额约 28 万元，占全部违规金额的 72%%。”，抽取文本即为 72%%；healthcare/g_pdf.py 第 276 行前后该句是普通字符串，没有经过 % 格式化，却写了 %%（第三节的那句经 % 格式化，写 %d%% 是对的）。主会话已用 peek 核对。② 第三节“下表节选住院违规中涉及金额最大的 18 份（合计 112002.26 元，占全部违规金额的 29%）”，但表内金额未按大小排序，且含 1636.33、1819.38 等较小金额；按报告自己的总额 38.4 万，其余 28 份均值约 9.7 千元，高于所谓“最大 18 份”的均值约 6.2 千元，前后矛盾。
- **建议**：① 该句改成单个 %，并核对 28 万 / 38.4 万 ≈ 72.9%，建议写“约 73%”。② 二选一（写明选了哪种）：A. 把“涉及金额最大的 18 份”改成“节选 18 份”，不再称最大，保持合计与占比；B. 让表里真的是金额最大的 18 份（按金额降序），并重算合计与占比，使其余 28 份的均值低于这 18 份。无论哪种，46 份合计 38.4 万、三类 37 份约 28 万、表内 18 份合计三者必须同时成立，在脚本里用断言校验。违规类型分布与姓名、身份证号、结算号等埋设值不变。位置：healthcare/g_pdf.py 第 267 行起（f5）。

## healthcare-r2-02〔可选 · minor / 一般〕截图/出院患者信息导出Excel截图.tif

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【新发现】（healthcare-11 的残留）Excel 截图的列字母与真实 xlsx 的可见列不对应，仍有轻微的“截图与文件不同构”。
- **证据**：真实 xlsx（数据导出/2024年10月出院患者信息导出.xlsx）的 G 列（身份证）隐藏，H 列是联系电话、I 列是家庭住址，都有数据；截图却显示 A–F 之后紧跟空的 G、H、I 列。表头与前 9 行数据与 xlsx 一致（上轮已修）。
- **建议**：让截图的列字母与 xlsx 一一对应：隐藏的 G 列在截图里不显示且字母跳过（A–F 之后接 H、I），H、I 列显示真实的联系电话与家庭住址（来自同一数据源）；或不隐藏 G 列。位置：healthcare/g_images.py 第 115 行起的 images.table_screenshot(…, style="excel", …)。ocr_text 取 art.meta["ocr_lines"]。

## healthcare-r2-03〔可选 · minor / 一般〕数据导出/2024年10月出院患者信息导出.xlsx

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【新发现】住院总费用按科室大类随机，与临床常识不符；不影响结构性验收。
- **证据**：单胎顺产的中位数约 4.4 万元（p10 约 2.1 万、p90 约 6.5 万）、前列腺增生 / 肾结石中位约 4 万元；顺产的住院总费用通常是数千到一万元级。
- **建议**：按诊断或手术类型给量级与住院天数相关的费用（顺产数千到 1 万多，剖宫产 1–2 万，前列腺增生、肾结石 1–3 万，重症与手术类更高）。该表费用与对账单、ipynb 引用同一份数据（上轮已统一），改数据源让三处同时变化，改后核对三处仍一致。位置：healthcare/g_sheet.py 的 x2()（第 90 行起，plan.py 登记为 X2）。

## healthcare-r2-04〔可选 · minor / 一般〕日志/集成平台/hl7-mllp-gateway_2024-10-16.log

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【新发现】HL7 报文的 PV1 位置字段被截成 4 个字，像是生成时的切片痕迹。
- **证据**：PV1 位置字段写成“呼吸与危^03^”，科室全称写在后面的字段，病区被截断。
- **建议**：PV1-3（当前位置）按 HL7 的 科室^病区^房间^床 写完整，例如“呼吸与危重症医学科^03^…”，去掉对科室名的字数截断；全日志里同类字段一并检查。位置：healthcare/g_logs.py（plan.py 第 268 行登记为 L3）。

## healthcare-r2-05〔可选 · minor / 一般〕培训/2024年信息科年度工作汇报.pptx 等 3 个文件

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **文件**：培训/2024年信息科年度工作汇报.pptx；培训/PACS影像系统运维培训.pptx；培训/互联网医院二期项目启动会.pptm
- **问题**：【补充·footer_date】幻灯片母版、版式与备注母版里缓存的页脚日期仍是工具包默认值 2024/5/20，与文档自己的 dt（2024 年 9–12 月）和叙事不符。这不是原清单里的缺陷，而是工具包新增 footer_date 参数后应顺带消除的残留。
- **证据**：主会话用 zipfile 扫描暂存区语料：该行业 manifest 里的全部 pptx / pptm（共 3 个）都命中，ppt/slideMasters/slideMaster1.xml、ppt/slideLayouts/slideLayout*.xml、ppt/notesMasters/notesMaster1.xml 等部件含“2024/5/20”。PowerPoint 打开时会按字段重算，但抽取文本与阅读器里看到的是缓存值。
- **建议**：在这些文件的 PptxBuilder(dt=…) 调用上传 footer_date=True，页脚与备注母版的日期随之取构建器的 dt，写成 年/月/日（不补零）；用法见 testdata/tools/README.md 第 3.3 节“写入器的可选参数”里 ooxml.pptx.PptxBuilder(footer_date=None) 一条。调用位置：healthcare/g_slides.py 第 33、113、196 行的三处 PX.PptxBuilder(dt=when)。只改缓存日期，幻灯片内容、manifest 条目、埋设值都不应变化；改后用 zipfile 或 peek 确认 ppt/ 下不再出现 2024/5/20。

## healthcare-r2-06〔必修 · minor / 一般〕密钥证书/运维/id_ed25519_bastion

- **测试影响**：必修（风险标签与口径不符（加密文件的打开口令另行埋设在别的文件里，应标 password_reuse），影响风险判定的评测）
- **问题**：【补充·password_reuse】加密 OpenSSH 私钥的口令已作为 credential 埋设在另一个文件里，按口径应标 password_reuse；上一轮因抽取器解不开加密私钥，只能 risks 留空，工具包 A1 合入后可以补上。
- **证据**：manifest：密钥证书/运维/id_ed25519_bastion（OpenSSH 加密，bcrypt_pbkdf，features=password_required）的 risks 为空；口令作为 credential 埋设在 运维交接/集成平台运维手册.md（第 5 节，note 用于打开 密钥证书/运维/id_ed25519_bastion）。主会话用 A1 后的 validate --json 验证：decrypted=true、password_used=true。口径见 testdata/reports/fix-summary.md 第 9 节第 5 条。
- **建议**：在该文件的 risks 里加 password_reuse（validate 把“打开口令另行埋设在其他文件中”视为复用）。private_key 埋设值与口令 note 不变；注意口令 note 必须保持“用于打开 密钥证书/运维/id_ed25519_bastion”的写法，validate 会据此优先试它，否则一个加密 OpenSSH 私钥要把全部 credential 逐个试完（每个约 30 秒）。password_reuse 的文件数相应加 1（healthcare 现 72）。

## healthcare-r2-07〔必修 · major / 严重〕密钥证书/运维/known_hosts

- **测试影响**：必修（标注不完整：文件里的哈希主机条目没有登记为埋设值，评测时会把正确识别算成多报）
- **问题**：【补充·扫描】known_hosts 有 7 条哈希主机条目，manifest 只登记了 3 条；第 4 条（|1|XFlFVgHqCm…）、第 5 条（|1|tR2Z/vGYMR…）、第 6 条（|1|lZsW1BJDOw…）、第 7 条（|1|ONd4Mx6Ica…）未登记，也没有“明文为”的 note。与 internet-r2-02、manufacturing-r2-01（以及上一轮的 media-11）是同一缺陷：生成代码只登记了 a.meta["hosts"] 的一部分，而第 1 组条目含主机名与 IP 两个主机，实际条目比登记的多。generators/README.md 第 3 节第 7 条要求哈希主机条目在 planted 里写明文，上一轮按此把漏登记判为 major。
- **证据**：主会话逐行用 HMAC-SHA1（盐取自 |1|<salt>|<hash>）验证：已登记的 3 条明文与 note 一致；第 4 条 |1|XFlFVgHqCm… 的明文是 10.121.20.11；第 5 条 |1|tR2Z/vGYMR… 的明文是 pacs.linlan-hospital.example；第 6 条 |1|lZsW1BJDOw… 的明文是 10.121.10.41；第 7 条 |1|ONd4Mx6Ica… 的明文是 10.121.20.12。全语料只有 media 的 known_hosts 是全部登记的，government 的哈希条目也全部登记（另有 2 行明文 IP）。
- **建议**：登记全部哈希主机：第 4 条明文为 10.121.20.11、第 5 条明文为 pacs.linlan-hospital.example、第 6 条明文为 10.121.10.41、第 7 条明文为 10.121.20.12，每条 P("host", <哈希串>, "哈希主机字段第 N 条", "明文为 <主机>")（主机带端口的写成 [主机]:端口，与 known_hosts 里哈希前的写法一致）。位置：healthcare/g_crypto.py 第 134 行（for h in hosts[:3] 改成遍历全部 7 个主机；已登记的 3 条 where 只写了“哈希主机字段”，可一并写成“哈希主机字段第 N 条”）。此条 manifest 新增 4 个 host 埋设值，属预期变化，corpus_diff 的偏离说明里写明。验证：fmtkit.validate 不核对 known_hosts 的 note，也发现不了漏登记；按“明文为 <主机>”核验哈希条目的是 python -m fmtkit._selftest.windows_check 的 sshkeygen 项（本机要有 ssh-keygen，对每个已登记的 |1| 条目用 ssh-keygen -F 查找）。所以在脚本里断言“登记的 |1| host 埋设值条数 == known_hosts 文件里 |1| 开头的行数”，再跑 validate --strict 仍 0 错 0 警，windows_check 的 sshkeygen 项该文件每条都通过。

## healthcare-r2-08〔可选 · minor / 一般〕密钥证书/集成平台/truststore.jks

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【补充·扫描】密钥证书/集成平台/truststore.jks 里 2 个密钥库条目的创建时间戳是工具包默认值 2024-05-20 09:30:00（北京时间），与本行业 2024 年下半年的业务时间线不符。这是 JKS 头部里每个条目的 8 字节毫秒时间戳，抽取文本看不到；证书类 r2 条目只改证书的 not_before，改完后条目时间戳仍是默认值，所以需要单独处理。
- **证据**：独立复核（不依赖扫描脚本）：按 JKS 格式（魔数 FEEDFEED、版本 2、2 个条目）逐条解析，条目为 llch-root-ca 与 linlan-ybj-root（都是可信证书条目）；每个条目的 8 字节大端毫秒时间戳都是 1716168600000（字节 00 00 01 8f 93 9e a9 c0）= 2024-05-20T01:30:00Z = 北京时间 2024-05-20 09:30:00，正是 fmtkit.common.DEFAULT_DT。另用不解析结构的办法在原始字节里搜这 8 个字节，命中偏移 30、1197，与条目数一致。全语料 12 个 JKS（25 个条目）都是这个值，没有一个传过 dt。该 JKS 里证书的 notBefore 已按业务时间传（本行业没有证书类 r2 条目），只有条目时间戳是默认值。
- **建议**：在 healthcare/g_crypto.py 第 107 行（k8：pki.jks_keystore(trusted=[("llch-root-ca", _ca()), ("linlan-ybj-root", ybca)], password=PF.PW_JKS, rng=rng)）上显式传 dt=<业务时间>（pki.jks_keystore 的 dt 参数：条目创建时间，naive 按 +08:00，所有条目共用这一个时间；crypto.jks_keystore 是同一个函数，fmtkit.crypto.tls_bundle 内部也是这样用 dt=not_before 的）。取值：取 2022-03-08（llch-root-ca，g_crypto.py 第 20 行 T0）之后、集成平台交付期内的非整点时刻：平台由数维集成 2023 年交付（运维交接/集成平台运维手册.md），esb-server.pfx 叶证书 2023-08-21 14:00 签发，且日期为 2024-08-26 的这份手册第 4 节已写到 truststore.jks，所以不能晚于 2024-08-26；如 dt=dt.datetime(2023, 8, 22, 10, 40)（本文件里 dt 是 datetime 模块别名；2024-09-12 晚于手册，不要用）；不要取 09:30:00 这种整点，也不要与证书 notBefore 同一秒（真实 keytool 的创建时间是导入当时的时刻）。healthcare 没有证书类 r2 条目，这是该行业唯一的证书默认值残留。2024-05-20 虽然落在 2024 年内，但时刻恰是默认的 09:30:00，而这个信任库里的两张根 CA 分别是 2022-03-08 与 2020-06-01 签发（已按业务时间传），没有理由在 2024-05-20 09:30:00 整导入。验证：python -I scripts/residue_scan.py testdata/corpus/healthcare --only jks_entry 应为 0 命中；或自己按 JKS 格式读条目时间戳，应落在上述区间、且不早于库内任一证书的 notBefore。manifest 的 planted、scenario 都不需要变。

## healthcare-r2-09〔可选 · minor / 一般〕远程运维/云衡厂商远程维护.ovpn

- **测试影响**：可选（只影响真实感（时间、数字关系、叙事一致、默认值残留等），不影响解析、抽取与评测；可以不修）
- **问题**：【补充·扫描】这份 ovpn 里的 <ca>、<cert> 两个 PEM 块是工具包生成的虚构块：opsfmt.write_ovpn 在 ca / cert / key 为 None 时用 fake_pem 填充（opsfmt.write_ovpn 与 fake_pem 的函数说明、testdata/tools/docs/textfmt.md 第 182 行都写明“非合法 DER”），base64 解出来是随机字节，证书解析器读不了。与上一轮 insurance-23、finance-bank-13 的 ovpn 同类：securities、energy、insurance、finance-bank 已改成内联真实 PEM，本行业这一份漏了。
- **证据**：主会话与元数据复核者分别解码：<ca> 860 字节、<cert> 900 字节，首字节分别是 4d d4、76 97，DER 应以 30 82 开头；同行业 证书/ 下的证书都能正常解析。healthcare/g_ops.py 第 181 行 T.write_ovpn(…, key=False, …) 没有传 ca、cert（key=False 所以没有 <key>）。
- **建议**：场景是用户名口令认证（D 组），只内联 CA：ca=<本院内部根 CA 的 PEM>（g_crypto.py 第 25–29 行 _ca() 的同一个对象：g_ops.py 要加 from .g_crypto import _ca，取 _ca().data.decode("utf-8")；g_crypto 不导入 g_ops，不会循环导入），cert=""（空串不写该块），key=False 保持不变。写法见 energy/ops.py 第 221–240 行（用与 证书/ca 下根 CA 相同的种子与参数重新生成同一张 CA，确认指纹相同）。验证：python -I scripts/residue_scan.py testdata/corpus/healthcare --only fake_pem 应为 0 命中；peek 能解析出 ovpn 内嵌的证书。
