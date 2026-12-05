# telecom（九域通信） 复核结果

结论：needs_fix；抽查 96 个文件；blocker 2、major 7、minor 19。

> telecom 语料整体质量高：业务主线（BRAS 割接、RADIUS 共享密钥、DNS 随机前缀攻击、护网、实名制稽核）连贯，docx、pdf、邮件、配置、网络设备配置、证书（openssl 能解析、known_hosts 哈希核对通过）都像真实资料，口令复用链条和隐藏结构（vanish、hidden sheet、hidden row、隐藏幻灯片、批注/修订）与标注一致，身份证/Luhn/USCC 校验全部通过，行业内没有成段复用的文字。需要修的集中在四类：一是风险标签过度标注，external_reference_honeytoken 被贴在 hosts、known_hosts、tnsnames、证书等没有任何外链或蜜标的文件上，bulk_pii_exposure 贴在只有 3 个姓名的 xlsm 上，会让评测的标准答案出错；二是工号、客户、短信网关账号等画像漂移，同一个 YY2137 在多个文件里对应不同的人和厅店，crm_operator 导出直接把 46 名内部员工当营业员；三是少数文件偏向模板或敷衍，包括反诈宣传月 html 照抄 energy、2018 年移交清单与其他行业同骨架、HAR 抓包单薄且与场景矛盾、OMC 值班日志只有 6 种句式；四是出现了真实厂商名（神思、华视、华为云）。自动扫描的 4 条里，html 判定为照抄换名，两条 odbc.ini 和 backup_billdb.sh 判定为同一种文件的自然相似，仅建议微调。

## telecom-01〔blocker / 阻断〕testdata/corpus/telecom/网络运维中心/运维终端hosts/hosts

- **问题**：风险 external_reference_honeytoken（外链/蜜标）被标在没有任何外链、远程模板、跟踪像素或蜜标的文件上，标准答案与文件内容不符。同类误标还有：运维密钥/noc-laptop/known_hosts、IT支撑中心/Oracle客户端/tnsnames.ora、证书/sslvpn/sslvpn-fullchain.pem、证书/sslvpn/sslvpn-gateway.p12、证书/selfcare/selfcare.der、证书/tms/tms-portal-iis.pfx、营业厅App/hallapp-server/config/appsettings.json、营业厅终端/HallIdReader/RnvClient.cs（共 9 个文件）。
- **证据**：hosts 只有“10.131.20.11 billing.jiuyu-telecom.example”这类内网解析行，planted 只有内网 host/ip/domain；known_hosts 是 5 行哈希主机；tnsnames.ora 只有 10.131.20.x 的 ADDRESS；openssl 查看 selfcare.der 和 fullchain.pem 只有 CN/SAN，没有 CRL/AIA 扩展；appsettings.json 与 RnvClient.cs 里的 URL 是内网 https://rnv.jiuyu-telecom.example/rnv/v2。
- **建议**：从这 9 个文件的 risks 里删掉 external_reference_honeytoken。本行业真正含外链或蜜标的文件已有至少 6 个（割接方案 docx 的远程模板、通讯录 xlsx 的 UNC 超链接、等保 pdf 的 URI、镜像指引 pdf 的 Launch、反诈 html 与 10 月通报 eml 的 canary 像素），满足每种风险至少 4 个文件的下限。

## telecom-02〔blocker / 阻断〕testdata/corpus/telecom/无线网络优化中心/2026年9月基站退服统计（宏）.xlsm

- **问题**：bulk_pii_exposure（大量个人信息暴露）标在没有个人信息的文件上。表里只有 3 名代维人员姓名，没有证件号、手机号。其他只含 3–5 个姓名或手机号的文件也被同样标注，标准不一。
- **证据**：表头“站名 | gNodeB ID | 区县 | 退服时间 | 恢复时间 | 时长（分钟） | 原因 | 代维人员 | 是否超时”；planted 仅 person×3（单志国、邢立、卓雅）+ organization×1。同类过度标注：应急预案/2026沧澜城市马拉松通信保障预案.odt（4 个联系人手机号）、公文/关于开展涉诈号卡专项治理工作的通知.ofd（3 人）、扫描件/基站代维故障处理回执（CL-LJ-014）.tif（2 人）、邮件/无线网络优化中心/远拓工程三季度基站代维费结算确认.msg、IDC事业部/高新区IDC三期扩容项目启动会….pptm（5 人联系表）、政企事业部/专线开通/北枢云二期专线开通资料（加密）.zip。
- **建议**：删除 xlsm 的 bulk_pii_exposure（或在表里真正加入成批的用户信息）。其余 3–5 人联系表的文件改为不标，统一用阈值（如 ≥ 20 条个人记录）。本行业已有稽核抽样、CRM 营业员导出、ITSM 截图等满足下限。

## telecom-03〔major / 严重〕testdata/corpus/telecom/综合部/内网门户/反诈宣传月活动通知.html

- **问题**：照抄 energy 的网络安全宣传周通知，只换了名词；insurance 的同类通知也是同一句式。属于“照抄换名”，不是同一种格式的自然相似。正文只有 4 句，没有活动安排、奖励、考核口径等电信行业的具体内容。
- **证据**：telecom：“答题入口在内网门户首页，账号为本人域账号。综合部联系人：简宁，座机 0739-86120373。” energy：“答题入口在内网门户首页，账号为本人域账号。信息中心联系人：白宇，分机 0517-8261130。” 两份都有“请组织员工参加线上答题”和同构的 canary 1×1 图片 + t.js 脚本；grep“答题入口在内网门户首页”命中 energy、insurance、telecom 三个行业。
- **建议**：重写为电信分公司真实的反诈宣传月通知：活动时间表、各营业厅进校园/进社区任务、仿冒“九域通信客服”钓鱼短信样例与处置、答题奖励与考核口径。蜜标 canary 元素保留，但文字不再沿用其他行业的句式。

## telecom-04〔major / 严重〕testdata/corpus/telecom/档案/2018年BOSS计费系统割接验收资料移交清单.doc

- **问题**：与 insurance、energy、civil-aviation 的同类 .doc 共用同一个六段骨架和多处同一句式，只替换了行业名词，属于模板换名。内容只有约 500 字，没有割接验收资料该有的验收结论、比对结果、回退预案等。
- **证据**：telecom：“二、软件介质：安装介质光盘 3 张、……存放于档案室第 5 排第 1 柜。三、账号移交：……厂家建议割接稳定后由用户自行修改口令。……五、培训记录：……共 9 人次……六、遗留问题：……移交人：黎书航（…）接收人：宋嘉豪 档案管理员：甘露”。insurance（2018年核心业务系统上线移交清单.doc）：“二、介质：安装介质光盘 3 张，……存放于档案室第 5 排第 1 柜。三、账号移交：……厂家建议上线稳定后由用户自行修改口令。……五、培训记录：……六、遗留问题：……移交人：…接收人：…档案管理员：…”。energy、civil-aviation 的 .doc 为同一骨架。
- **建议**：按电信割接的真实资料重写：割接验收报告、话单批价比对结果、回退预案、割接窗口与签字页，去掉与其他行业相同的固定句式和“档案室第 5 排第 1 柜”。

## telecom-05〔major / 严重〕testdata/corpus/telecom/邮件/客户服务中心/【通报】10月实名制稽核违规情况.eml

- **问题**：营业员工号 YY2137 在多个文件里对应不同的人和厅店，同一实体无法对应到唯一的人，会污染图谱和口令/账号关联评测。
- **证据**：本邮件：“高新营业厅 YY2137 钱明 人证不符未拦截”；客户入网服务协议扫描件：“受理营业员：阮佳怡 工号 YY2137”（高新区信通路营业厅）；crm_operator-20261001.sql.gz：“('YY2137','tan.siyuan','谭思远',…,'GX01')”；实名制稽核抽样 xlsx 第 335 行：YY2137 在“老城区解放路营业厅”；CRM营业员工号导出（2026-09-30）.txt 中根本没有 YY2137；阮佳怡在 sql 里是 YY2167，补换卡登记表里是老城区解放路厅主管。邮件中的“临港营业厅”“东湖营业厅”也不在其他文件的 8 个厅店名单里。
- **建议**：建立一张统一的营业员表（工号—姓名—厅店），所有文件从中取值：YY2137 只对应一个人，邮件里的厅店名改成名单里已有的厅店，阮佳怡的厅店在扫描件、补换卡登记表、人员画像中保持一致。

## telecom-06〔major / 严重〕testdata/corpus/telecom/IT支撑中心/数据库导出/crm_operator-20261001.sql.gz

- **问题**：所谓“CRM 营业员与操作员表”实际上是把人员画像里 46 名内部员工逐个转成操作员，op_id 按 YY2101+3n 递增、厅店按 GX01/LG02/DH03 轮转。网络运维中心主任、财务主管、档案管理员都成了营业厅操作员，不真实；它与 9 月 30 日营业员导出（YY2100+3n、各厅店营业员）是两套互相冲突的体系。
- **证据**：“('YY2101','du.guoliang','杜国梁','18138493069','GX01',…)”（网络运维中心主任）、“('YY2224','gan.lu','甘露',…,'DH03')”（档案管理员）、“chu.jianping 储建平”（财务主管）；而 CRM营业员工号导出 txt 里是 YY2100 程艳强（高新区信通路营业厅厅主管）、YY2103 钱雪……，与 sql 中的人没有交集。员工通讯录 xlsx 题为“沧澜分公司员工通讯录”却只有这 46 人，也与 214 万用户、412 台营业终端的规模不符。
- **建议**：生成真实的 CRM 操作员表：营业员、店长占绝大多数，后台管理员只有 IT 支撑中心少数几人，工号与营业员导出同号段；通讯录标题改为“骨干人员通讯录”，或补入营业厅人员。

## telecom-07〔major / 严重〕testdata/corpus/telecom/开发调试/CRM营业登录抓包（2026-09-03）.har

- **问题**：HAR 与场景矛盾且内容单薄，含占位性数据。场景是“CRM 登录要转半分钟”，抓包里登录只花 120 ms；全文只有 2 个请求，没有页面静态资源和其他接口。
- **证据**：场景“9 月 3 日高新营业厅反映 CRM 登录要转半分钟”；entries[0] 的 "time": 120.0、"wait": 117.0；pageTimings 的 onContentLoad/onLoad 均为 -1，dns/connect/ssl 均为 -1；第二个请求 msisdn=13312345678，响应 {"code":0,"name":"示例客户","level":"银卡"}（“示例”类占位用语、顺子号码）。
- **建议**：重做一份像样的抓包：登录页 HTML、JS/CSS、字典接口、客户查询等 15 个以上请求，登录请求的 wait 约 28000 ms，真实感的客户姓名和号码，补全 dns/connect/ssl 计时。

## telecom-08〔major / 严重〕testdata/corpus/telecom/网络运维中心/OMC告警处理值班日志（2026年10月上旬）.log

- **问题**：值班日志 239 行只有 6 种句式，靠随机数字填充，频度和数值不合常理，不像真实的 OMC 告警处理记录。
- **证据**：句式计数：“传输环 N 号节点单纤中断，业务已倒换”48 次（10 月 1—9 日，平均每天 5 次以上）、“BRAS 在线用户 N 户，正常”44 次、“CL-GX-OLT-N PON 口 N 光功率低，已派单远拓工程”43 次、“基站 CL-LJ-N 市电停电告警”39 次、“NGC AMF 注册成功率”34 次、“DNS 递归查询量”28 次，另有 2 条敏感行。BRAS 在线用户凌晨 03:28 为 38576、05:44 为 40567，晚高峰 19:50 为 38601，没有昼夜规律。
- **建议**：按真实告警处理日志改写：告警编号、级别、网元、告警名称、处理动作、清除时间、工单号；事件频度合理，在线用户有昼夜波动，不同事件的描述不重复。保留 10-05 15:20（SNMP 团体名）和 10-08 02:40（omcadmin 解锁）两条埋设行。

## telecom-09〔major / 严重〕testdata/corpus/telecom/营业厅终端/软件分发/二代证读卡器驱动升级包V4.1.zip

- **问题**：出现真实厂商和真实设备型号，违反“第三方一律虚构”的规则。
- **证据**：内层 zip 的 适配型号.txt：“神思 SS628-100”“华视 CVR-100UC”，均为真实的二代证读卡器厂商与型号。
- **建议**：改成虚构品牌和型号，如“恒瑞读卡 HR-100”“辰安 CA-628”。

## telecom-10〔minor / 一般〕testdata/corpus/telecom/营业厅App/android/app/src/main/java/com/jiuyu/hall/config/ApiConfig.kt

- **问题**：代码注释里写了真实云厂商产品名“华为云 OBS”，与“不写真实厂商名”的规则不符；同一个 App 的后端 appsettings.json 又用的是腾讯云 COS，两处头像桶方案不一致。
- **证据**：“// 头像与实名照片上传（华为云 OBS 中转桶）”，OBS_ENDPOINT = "https://obs.cn-south-1.myhuaweicloud.example"；appsettings.json 里是 "cos": {"bucket": "jy-hall-avatar", "secretId": "AKID…"}。
- **建议**：改为“对象存储（OBS 风格）”之类不带真实厂商名的说法，并统一头像桶用哪一家。

## telecom-11〔minor / 一般〕testdata/corpus/telecom/汇报材料/2026年上半年网络运行质量分析.pptx

- **问题**：第 3 页看板截图的时间戳是 2024-05-20，与页脚“数据截至 6 月 30 日”的 2026 年上半年汇报矛盾；这是图片模板的默认时间（其他 8 个行业的同类看板也是同一时间戳）。另外第 2 页讲稿说“DNS 那次…下面第 4 页单独讲”，实际第 4 页是账号表，DNS 复盘在第 5 页。
- **证据**：manifest ocr_text 含“2024-05-20 09:30:00”，图上右上角确实显示该时间；讲稿原文“下面第 4 页单独讲”，第 4 页标题为“三、重点网元账号情况”。
- **建议**：调用看板截图时传入 2026-06-30 的时间，修正讲稿页码。

## telecom-12〔minor / 一般〕testdata/corpus/telecom/割接方案/2026年10月高新区BRAS扩容割接实施方案（V3）.docx

- **问题**：方案内部及与其他文件的人物、地址有对不上的地方：被修订的地址与所说的冲突设备对不上；曹文博按交接说明已借调、不再做变更，却是割接方案会签人和第 4 步执行人；第 1 步执行人与交接班记录矛盾。
- **证据**：“三层接口地址由原方案的 172.22.0.29 调整为 172.22.0.25/30（原地址与 OLT-05 管理口冲突）”，但表里 OLT-05 是 172.22.0.35；交接说明写“2026 年 5 月起借调……所有变更由接收人执行”，而割接方案批注（10 月 10 日）和第 4 步“程子昂、曹文博”仍由曹文博参与，radius.log 场景还写“曹文博为排查拨测失败临时开了调试”；第 1 步执行人“蔡明轩 00:30”，而交接班记录写 10 月 17 日夜班是冯雅琴，蔡明轩 08:30 才接班。
- **建议**：把冲突地址改成与 OLT 同段的设备地址（如 .35 对应 OLT-05，旧地址改为与其冲突的某个已用地址）；10 月割接中的 AAA 侧人员改为韩旭，或在交接说明里把借调改为 10 月以前结束；统一第 1 步执行人。

## telecom-13〔minor / 一般〕testdata/corpus/telecom/IT支撑中心/网元与支撑系统账号台账（2026年6月复核）.xlsx

- **问题**：台账里有与其他文件冲突或自相矛盾的内容：CL-LG-OLT-01 的地址与 CL-GX-OLT-04 重复；批注称域管理员口令“6 月已更换”，换后的口令仍带 2021。
- **证据**：账号清单：“CL-LG-OLT-01 172.22.0.34”；割接方案和 SNMP 采集配置表截图中 CL-GX-OLT-04 都是 172.22.0.34；G15 批注“域管理员口令 6 月已更换：Jy-AD#Adm!2021”，而画像里 Jy-AD#Adm!2021 是 2021 年的口令，口令表里仍是同一值。
- **建议**：给 CL-LG-OLT-01 换成未占用的地址（如 172.22.0.38）；批注里的新口令换成不含 2021 的新值，口令表同步。

## telecom-14〔minor / 一般〕testdata/corpus/telecom/政企专线/政企互联网专线客户清单（含托收账号）.xlsx

- **问题**：同一客户（北枢云）在不同文件里信用代码、联系人、地址段不一致；专线客户地址段又落在宽带用户地址池内。
- **证据**：本表：“北枢云计算有限公司 | 91430104E2AY7U1R6K | 雷明 | … | 203.0.113.96/29”；机柜租赁合同 pdf：USCC 913301064UA67GQ937，联系人严卓，203.0.113.96/28；开通审批单 docm：严卓、203.0.113.96/28；本表 203.0.113.104/29 又分给了医院，与 /28 重叠。本表还把 198.51.100.16/29 … 198.51.100.216/29 分给专线客户，而 BRAS 配置的宽带池是 gateway 198.51.100.1/24、section 198.51.100.2–254。CL-CR-01 配置的 BGP 邻居“203.0.113.93 … BEISHU-CLOUD-10G”，审批单却写 203.0.113.93 是本端、对端为 .94，且对接设备是 CL-IDC-FW01。
- **建议**：统一北枢云的 USCC、联系人（严卓）和 203.0.113.96/28；专线客户地址改用 IDC 客户段 203.0.113.64/26 内的未占用段，不要占用宽带池；CL-CR-01 的 BGP 邻居改为 203.0.113.94 或把对接设备改成一致。

## telecom-15〔minor / 一般〕testdata/corpus/telecom/IT支撑中心/配置备份/smgw01-etc-20261020.tar

- **问题**：短信网关相关文件的账号、接入号、运行平台互相矛盾。
- **证据**：smgw.conf：“[sp.xingxun] system_id = xx_sp_0091 … src_addr = 1069013108”；SP 接入协议 rtf：账号 sp_xingxun、接入号 1069013188；SP 开通清单 pdf：sp_xingxun2、1069013189、流速 100 条/秒；smpp-server.log 场景写“Windows 版网关，UTF-16”，而这里 /etc 是 Linux，FinalShell 会话也是 root SSH 到 smgw01；短信网关管理后台登录页截图脚注写“技术支持：星迅短信”，但星迅短信是接入的 SP 客户，不是网关厂商。
- **建议**：统一 system_id（sp_xingxun）与接入号 1069013188；日志场景去掉“Windows 版”或改配置；登录页脚注换成真正的网关厂商（如翰云软件或虚构的网关厂商）。

## telecom-16〔minor / 一般〕testdata/corpus/telecom/BOSS/rating-engine/src/main/java/com/jiuyu/boss/rating/RatingEngine.java

- **问题**：BOSS 计费库口令的时间线自相矛盾：口令里带 2023，却被说成 2018 年割接后一直没改。
- **证据**：代码注释“2018 年割接时翰云软件留下，至今未删”，FALLBACK_PASS="Jy#Boss2023"；等保 pdf H-03“计费库应用账号自 2018 年割接后未改口令”；2018 年移交清单 doc（文档属性 2018）里写“初始口令 Jy#Boss2023”，其 scenario 又说“2023 年改口令后有人直接在这份清单上改了账号栏”；planted 的 note 却写“割接后未改”。2017 年 zip 里是 Jy#Boss2017。
- **建议**：统一故事：口令 2023 年已改，则等保 H-03 改为“2023 年修改后沿用旧规则”；note 与代码注释同步改成“2023 年更换后写入”，不要再说 2018 年未改。

## telecom-17〔minor / 一般〕testdata/corpus/telecom/IDC事业部/IDC机柜上架单汇总（2026Q3）.xlsx

- **问题**：隐藏行的记录与主表对不上；主表是按固定轮转填出来的，客户、设备类型、U 位、机房排、施工人都在重复循环。
- **证据**：隐藏行 47：“星河游戏 D02 柜 GPU 服务器带外口令 Xh@Idc2026”，而主表 SJ-2026Q3-006 的 D02 柜 GPU 服务器是北枢云计算有限公司，星河游戏的是 D01 柜 1U 计算节点；44 行客户按“北枢云→星河→医保→澜湾→九域 CDN”轮转，设备类型六种循环，每行一个机柜 C01/D01/E01/F01 顺序递增。
- **建议**：隐藏行改成与主表某一行对上（如星河游戏 D01 柜）；主表按客户聚集（同一客户多台同机柜相邻）、不同客户机柜数不同，增加例外行（退回、换件）。

## telecom-18〔minor / 一般〕testdata/corpus/telecom/实名制/2026年9月新入网用户实名登记稽核抽样.xlsx

- **问题**：批注与单元格数值矛盾；530 行是机械轮转（每个厅店恰好 53 条，工号每行 +7，日期 20 天循环）；工号与厅店对应关系与其他文件冲突。
- **证据**：K12 批注“该证在网号码已超 5 张，代理点工号已暂停受理”，而第 12 行 J12（该证在网号码数）为 3；按厅店汇总 10 个厅店抽样数都是 53，存疑数只有两个代理点非 0（25、23）；工号 YY2100、YY2107、YY2114… 步长 7，YY2137 出现在老城区解放路营业厅（见 10 月通报 eml 的冲突）。
- **建议**：批注改成与 J12 一致的描述，或把 J12 改为 6；各厅店抽样数、存疑数带自然波动；工号取自统一营业员表。

## telecom-19〔minor / 一般〕testdata/corpus/telecom/营业厅/营业厅受理终端系统镜像安装指引（2026版）.pdf

- **问题**：正文总数与附表对不上。
- **证据**：第 1 页“适用范围：自有营业厅与校园厅的受理终端……共 412 台”，第 2 页附表 8 个厅店台式机 6+7+8+9+10+6+7+8=61、Pad 2+3+4+2+3+4+2+3=23，合计 84 台；CRM 营业员导出和 AD 截图（388 个营业厅账号）又是另一个规模。
- **建议**：附表补全各厅店台数使合计为 412，或把正文改为 84 台；与 AD 营业厅账号数、营业员导出规模协调。

## telecom-20〔minor / 一般〕testdata/corpus/telecom/远程运维/VPN/澄峰网络远程技术支持.ovpn

- **问题**：内嵌的 <ca>、<cert>、<key> 是随机字节而非合法 PEM，openssl 或扫描器解析会失败；不符合“证书现场生成”的要求。
- **证据**：<ca> 的 base64 解码后以 ffd0e0c8 开头（正常 DER 证书应以 30 82 开头），<cert> 以 53cdff5e 开头，<key> 的 “-----BEGIN PRIVATE KEY-----” 内容解码后 1218 字节随机数据；manifest 只标了 OpenVPN Static key。
- **建议**：用现场生成的 CA、客户端证书和 PKCS#8 私钥填充，或不放这三段。

## telecom-21〔minor / 一般〕testdata/corpus/telecom/邮件/网络安全部/2026-08-28 护网复盘整改：运维口令统一入库.eml

- **问题**：措辞与时间线不一致：邮件日期是 8 月 28 日（护网 8 月 3–21 日已结束），却写“护网前统一更换”；称呼“各位主任”，收件人里却有系统管理员和工程师。
- **证据**：“打开口令：JyKeePass#2026sec（请勿转发，护网前统一更换）”；To 含韩旭（系统管理员）、祁梦瑶（安全运营工程师）。
- **建议**：改为“下一次护网前统一更换”，称呼改成“各位同事”或把收件人限定为主任。

## telecom-22〔minor / 一般〕testdata/corpus/telecom/日志/freeradius/radius.log

- **问题**：日志里的 NAS 客户端名与 clients.conf 不一致；FreeRADIUS 调试日志不会打印后端数据库口令，这一行显得生硬；认证量与场景给出的日均 210 万次差距过大。
- **证据**：日志“from client bras-11 / bras-12 / bras-13”，clients.conf 中是 bras-gx / bras-kf / bras-lc；末行“Debug: rlm_sql (sql): Executing select from radcheck, server 10.131.30.15 user radius password RadDb#Jy88”；晚高峰 2.5 小时约 240 行，约每分钟 1–2 次认证。
- **建议**：客户端名统一为 clients.conf 的 shortname；把数据库口令放进 sql 模块连接失败的 Error 行（如 Couldn't connect to MySQL，带连接串）这类真实会泄露的位置；日志注明为抽样。

## telecom-23〔minor / 一般〕testdata/corpus/telecom/BOSS/crm-service/application.properties

- **问题**：多个配置文件只有埋设项本身，没有其他配置噪声，像是按“口令清单”写的。
- **证据**：application.properties 共 6 行（datasource url/username/password + rnv endpoint/app-key/app-secret）；sms-notify/.env 6 行；sig-collector/application.yml 约 20 行且并非 Spring 配置（场景写“Spring 配置”）；appsettings.json 混用 .NET 命名与 Spring 式 contextPath。
- **建议**：补入服务端口、日志、连接池、线程池、功能开关等真实配置项，让敏感值嵌在业务配置里；sig-collector 配置改成与场景一致的风格。

## telecom-24〔minor / 一般〕testdata/corpus/telecom/IDC事业部/高新区IDC三期扩容项目启动会（宏版·自动计时）.pptm

- **问题**：内容偏薄：6 页每页只有 3–5 个短句，没有项目计划、风险、预算等；页脚日期字段显示 2024/5/20（工具包默认日期）；宏代码里的“虚构测试宏”注释和未使用的变量显得生硬。同类偏薄的还有应急预案 odt（正文约 600 字）和 SP 开通清单 pdf 第 2 页（把第 1 页账号再复述一遍）。xlsm 的宏把结果写入 K2，而该表只有 A–I 列。
- **证据**：幻灯片文字“项目目标：新增机柜 320 个，单柜 8kW / 12 月 31 日前具备交付条件 / PUE 设计值不高于 1.35”；footer“2024/5/20‹#›”；宏“' 放映时显示距交付剩余天数（虚构测试宏）… d = DateDiff("d", Date, DateSerial(2026, 12, 31))”未使用 d；xlsm 宏“ws.Range("K2").Value = …CountIf(ws.Range("I2:I41"), "超时")”。
- **建议**：补充工期里程碑、机电方案、风险与应对、预算页；日期字段改为 2026-09-07；宏注释去掉“虚构测试宏”，宏结果写在表内有意义的位置。

## telecom-25〔minor / 一般〕testdata/corpus/telecom/截图/网管值班台便签照片.jpg

- **问题**：图片真实感偏弱：所谓“照片”是平整的黄色矩形配印刷体文字，没有透视、纹理和手写；BRAS/sqlplus 终端截图是 macOS 风格窗口但标题写 SecureCRT；ITSM 工单截图 8 行问题都是“网页打不开 / 已关闭”，楼号 3→10 递增、工单号步长 37；补换卡登记表与入网协议扫描件有 70% 以上是空白。
- **证据**：便签文字“omcadmin / Omc@2024”“fengyq / JyVpn@2025”（VPN 账号 fengyq 也不符合画像里 feng.yaqin 的命名）；ITSM 行“TS2026714120 … 高新区云谷小区 3 栋 … 网页打不开 已关闭”“TS2026714157 … 云谷小区 4 栋 …”；sqlplus 截图窗口左上角为红黄绿圆点，标题“oracle@billing-db01 - 计费库”。
- **建议**：便签加纸张底纹、轻微旋转和手写体；终端截图按所标软件换窗口风格；ITSM 行的问题、地址、状态带差异；扫描件加入表格线或更多条目。

## telecom-26〔minor / 一般〕testdata/corpus/telecom/邮件/客户服务中心/【通报】10月实名制稽核违规情况.eml

- **问题**：正文明文写了营业厅终端初始口令，但 risks 没有 plaintext_credential（等保 pdf 里默认团体名 public 同理只标了弱口令）。
- **证据**：正文“多个营业厅终端仍使用初始口令 Hall@2026”；manifest risks 为 external_reference_honeytoken、default_or_weak_password、password_reuse。
- **建议**：补上 plaintext_credential。

## telecom-27〔minor / 一般〕testdata/corpus/telecom/IT支撑中心/ODBC/odbc.ini

- **问题**：自动扫描的 odbc.ini 相似：属于模板化的小配置文件，但头注释和口令命名公式完全一致，建议微调；不构成整文件照抄。
- **证据**：telecom：“; 报表服务器 rpt01 的 ODBC 数据源 … Driver = MySQL ODBC 8.0 Unicode Driver … UID = itsm_report PWD = ItsmRpt#2024”；energy：同一行注释、同一驱动、“UID = fuel_report PWD = FuelRpt#2024”；securities 的 “SdxRpt#2025” 同一公式；只有库名、地址、数据源不同。
- **建议**：换掉头注释，加入 DSN 参数（Charset、SSL、超时）和本行业特有的数据源（如 CDR 归档只读库、OMC 性能库），口令命名不再使用“<系统>Rpt#年份”的公式。

## telecom-28〔minor / 一般〕testdata/corpus/telecom/BOSS/billing-db/scripts/backup_billdb.sh

- **问题**：自动扫描的 backup_billdb.sh：骨架是 expdp 备份脚本的常规写法，业务细节（sshpass rsync、sqlplus 校验话单数、ITSM 通知）是本行业的，判定为自然相似；但文件头作者标记与 education 的 backup_jwdb.sh 完全一致，人员画像也有串用。
- **证据**：telecom：“# 宋嘉豪 2025-12；口令先写在脚本里……”；education：“# 宋嘉豪 2025-12；选课周（第 1、16 周）改为 03:30 执行”；两者都有 check_space 中 df -P 与 awk 'NR==2 {print $4}'、KEEP_DAYS=10、find -mtime +KEEP_DAYS -print -delete；telecom 画像中 6 个姓名（宋嘉豪、卢俊杰、谭思远、喻婷、简宁、甘露）也出现在其他行业 manifest。
- **建议**：把文件头改成不同的作者/日期写法（如换成另一名 DBA 和不同月份），人员画像与其他行业去重。
