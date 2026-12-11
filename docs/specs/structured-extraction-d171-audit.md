# D171 旧近邻口令命中的逐条复核

评测使用生产功能组合的 worker 与全部行业虚构语料。表内每行是一条改前由 `cred.password-near-cn` 产出且对上标注的提及。序号取自 `--diagnostics`，从 1 起按文件有效标注排列。源块序号与字节偏移定位改前证据。改后复用全文件的现有计分语义，因此结构承接可以出现在同文件的另一个证据位置。

严格层保留 5 条结构承接和 0 条规则承接，73 条丢失、0 条部分丢失。合计涉及 72 个不再命中的埋入项。

| 资料（相对行业语料根） | 埋入项序号及标注位置 | 旧提及位置 | 严格层结果 |
| --- | --- | --- | --- |
| civil-aviation/机场VPN/外委单位机场VPN接入说明（网页存档）.mht | 1 正文第 2 段 | paragraph #7，字节 46 | 丢失 |
| civil-aviation/汇报材料/2026年1月工作会-信息安全回顾与换季整改安排.pptx | 1 第 4 页演讲者备注 | notes #59，字节 58 | 丢失 |
| civil-aviation/汇报材料/2026年1月工作会-信息安全回顾与换季整改安排.pptx | 3 第 7 页（隐藏）演讲者备注 | notes #74，字节 67 | 丢失 |
| civil-aviation/运行控制/签派放行与航班运行控制手册（2026版）.docx | 1 批注（祁振华，3 月 17 日） | comment #69，字节 73 | 丢失 |
| education/信息化办公室/2026年网络安全工作汇报（校领导班子会）.pptx | 3 第 4 页演讲者备注 | notes #41，字节 58 | 丢失 |
| education/信息化办公室/2026年网络安全工作汇报（校领导班子会）.pptx | 2 第 7 页（隐藏）演讲者备注 | notes #56，字节 41 | 丢失 |
| education/信息化办公室/2026年网络安全等级保护测评整改方案.docx | 1 批注（程立恒，10 月 29 日） | comment #69，字节 27 | 丢失 |
| education/信息化办公室/idm-scripts/provision_freshmen.py | 2 LEGACY_INITIAL 常量 | code #0，字节 831 | 丢失 |
| education/教务处/教务系统成绩接口与数据交换规范V2.1.docx | 3 第 5 节插入修订 | paragraph #62，字节 71 | 丢失 |
| education/教务处/教务系统成绩接口与数据交换规范V2.1.docx | 3 第 5 节插入修订 | revision #63，字节 7 | 丢失 |
| education/网络中心/外包运维接入说明（网页存档）.mht | 1 正文第 2 段 | paragraph #7，字节 64 | 丢失 |
| education/网络中心/校园网认证系统交接说明（周博文→陈思远）.docx | 1 第 3 节隐藏文字 | paragraph #53，字节 19 | 丢失 |
| education/网络中心/运维手册/出口路由器日常巡检.rst | 2 登录 代码块 | paragraph #6，字节 83 | 丢失 |
| education/运维手册/SSL VPN客户端安装与校外访问指南（教职工版）.pdf | 5 第1页 二、登录 | text_line #32，字节 82 | 丢失 |
| education/邮件/信息化办公室/【网络安全宣传周】统一身份认证口令自查与钓鱼演练预告.eml | 2 正文第 2 段 | paragraph #10，字节 63 | 丢失 |
| energy/信息中心/重要信息系统及工控设备账号台账.xlsx | 13 口令!C14（隐藏表） / 41 系统清单!G14 批注 | comment #377，字节 50 | 结构承接（cred.config-password） |
| energy/安全防护/电力监控系统安全防护总体方案（2026版）.docx | 1 第三节批注（梁建文，3 月 19 日） | comment #97，字节 53 | 丢失 |
| energy/汇报材料/2025年度网络安全工作总结与2026年计划.pptx | 2 第 4 页演讲者备注 | notes #59，字节 149 | 丢失 |
| energy/汇报材料/2025年度网络安全工作总结与2026年计划.pptx | 3 第 7 页（隐藏）演讲者备注 | notes #74，字节 51 | 丢失 |
| energy/运行部/集控值长交接班记录（2026-09-15夜班）.txt | 1 三、注意事项 第1条 | paragraph #3，字节 95 | 丢失 |
| energy/远程运维/厂家远程运维接入说明（网页存档）.mht | 1 正文第 2 段 | paragraph #7，字节 34 | 丢失 |
| energy/邮件/信息中心/Fw 远程维保VPN账号续期申请.eml | 1 内层邮件正文 | （容器成员 #0）paragraph #7，字节 110 | 丢失 |
| energy/邮件/综合管理/【网络安全周】请完成账号安全自查.eml | 2 正文弱口令示例 | paragraph #10，字节 24 | 丢失 |
| finance-bank/信息科技部/运维/核心系统运维手册（HX-Core 5.2）.rst | 1 附录 C 表格 〔值〕 行 | paragraph #14，字节 113 | 丢失 |
| finance-bank/压缩包/teller_user_dump_20261016.sql.gz | 1 SQL 注释行 | （容器成员 #0）code #0，字节 433 | 丢失 |
| finance-bank/压缩包/数据库配置备份_20261016.7z | 1 dbpass.txt 第 2 行 | （容器成员 #3）paragraph #0，字节 85 | 丢失 |
| finance-bank/压缩包/数据库配置备份_20261016.7z | 2 dbpass.txt 第 3 行 | （容器成员 #3）paragraph #0，字节 116 | 丢失 |
| finance-bank/运行管理部/柜员默认口令重置记录_2026年10月.xlsx | 1 初始口令列（每行）与第 38 行说明 | table_cell #336，字节 40 | 丢失 |
| finance-bank/邮件/灾备演练方案及打开口令.msg | 1 正文第 1 段 | paragraph #7，字节 207 | 丢失 |
| government/交接/政务数据共享交换平台运维手册_v3.2.docm | 1 第 3 节正文（〔值〕 当前口令） | paragraph #62，字节 200 | 丢失 |
| government/制度/统一身份认证平台账号管理规定（试行）.doc | 1 第四条 | paragraph #17，字节 52 | 丢失 |
| government/口令/加密文件口令通知.txt | 2 二、数据共享类 | paragraph #4，字节 105 | 丢失 |
| government/政务云/政务云资源申请表_2026年第三批.xlsm | 1 「第三批申请」J5 备注列与批注 | table_cell #56，字节 48 | 丢失 |
| government/等保/2026年等级保护测评报告_一网通办平台.pdf | 1 三、主要问题表 Y-03 行 | text_line #49，字节 0 | 丢失 |
| government/资产/信息中心服务器与数据库资产台账.xlsx | 21 B4 批注 | comment #434，字节 42 | 丢失 |
| healthcare/制度与方案/2024年网络安全等级保护测评整改方案.docx | 5 附注批注（沈立） | comment #93，字节 68 | 丢失 |
| healthcare/制度与方案/医保结算前置机迁移实施方案.docx | 1 第四节隐藏文字；第二节表格“系统账号”行 | paragraph #64，字节 72 | 丢失 |
| healthcare/源码/HIS/patch_20241016_create_readonly_user.sql | 1 创建账号语句 identified by | code #0，字节 1200 | 丢失 |
| healthcare/运维交接/信息科HIS与数据库运维交接说明_2024-10.docx | 5 第六节第 3 条隐藏文字 | paragraph #89，字节 50 | 丢失 |
| healthcare/邮件/转发：PACS存储扩容及管理员口令变更.eml | 1 转发嵌套邮件正文第 2 段 | （容器成员 #0）paragraph #8，字节 161 | 丢失 |
| insurance/信息技术部/2026年度信息安全检查方案与整改报告.docx | 1 批注（秦朗，9 月 10 日） | comment #95，字节 56 | 丢失 |
| insurance/信息技术部/汇报材料/2025年度信息科技工作总结与2026年规划.pptx | 2 第 4 页演讲者备注 | notes #59，字节 125 | 丢失 |
| insurance/信息技术部/重要业务系统账号台账（2026版）.xlsx | 16 口令!C17（隐藏表） | comment #347，字节 51 | 结构承接（cred.config-password） |
| insurance/远程运维/外包远程运维接入说明（网页存档）.mht | 1 正文第 2 段 | paragraph #7，字节 108 | 丢失 |
| insurance/邮件/信息技术部/Fw 医疗直连前置接口账号续期申请.eml | 1 内层邮件正文 | （容器成员 #0）paragraph #7，字节 146 | 丢失 |
| insurance/邮件/合规与风控部/【年度检查】请于9月12日前完成个人账号安全自查.eml | 2 正文第 3 段 | paragraph #10，字节 75 | 丢失 |
| internet/SRE/机房/栈桥云临屿一号机房资产清单.ods | 1 资产 表尾备注 | table_cell #273，字节 127 | 丢失 |
| internet/培训/新员工研发环境上手指南（宏版）.pptm | 1 第 4 页演讲者备注 | notes #41，字节 58 | 丢失 |
| internet/安全部/wiki存档/生产访问申请流程（wiki另存）.mht | 1 正文第 2 段 | paragraph #7，字节 80 | 丢失 |
| internet/安全部/漏洞跟踪台账（SRC与内部发现）.xlsx | 12 漏洞台账 隐藏行 49 | table_cell #466，字节 29 | 丢失 |
| internet/客服部/交接/双十一夜班交接记录（11-11 客服作战室）.txt | 2 二、第 2 条 | paragraph #2，字节 269 | 丢失 |
| internet/平台研发部/pay-gateway/channel/huilan/client.go | 1 sandboxMchKey 常量 | code #0，字节 567 | 丢失 |
| internet/汇报材料/2026双十一大促保障方案.pptx | 2 第 4 页演讲者备注 | notes #59，字节 128 | 丢失 |
| internet/汇报材料/2026双十一大促保障方案.pptx | 3 第 7 页（隐藏）演讲者备注 | notes #73，字节 72 | 丢失 |
| internet/邮件/安全部/【安全提醒】双十一前钓鱼演练结果通报.eml | 2 正文第 2 段 | paragraph #9，字节 37 | 丢失 |
| manufacturing/信息管理部/生产与业务系统账号台账（2026Q3）.xlsx | 15 当前口令!C16（隐藏表） | comment #367，字节 48 | 结构承接（cred.config-password） |
| manufacturing/汇报材料/2026年上半年智能制造推进汇报.pptx | 2 第 4 页演讲者备注 | notes #58，字节 146 | 丢失 |
| manufacturing/装配车间/L2卧加线交接班记录（2026-09-20夜班）.txt | 1 二、遗留问题 第3条 | paragraph #2，字节 272 | 丢失 |
| manufacturing/采购部/供应商门户操作指南（网页存档）.mht | 1 正文第 2 段 | paragraph #7，字节 61 | 丢失 |
| media/安全播出/2026年国庆期间安全播出保障方案与应急预案.docx | 1 批注（宁致远，9 月 9 日） | comment #70，字节 63 | 丢失 |
| media/汇报材料/2026年融媒体技术平台建设进展汇报.pptx | 3 第 7 页（隐藏）演讲者备注 | notes #75，字节 76 | 丢失 |
| media/邮件/技术中心/【晚会期间提醒】冒充云栈视讯的邮件与弱口令扫描结果.eml | 2 正文第二条 | paragraph #9，字节 97 | 丢失 |
| media/邮件/新媒体中心/Fw 直播保障VPN账号延期申请.eml | 1 内层邮件正文 | （容器成员 #0）paragraph #7，字节 168 | 丢失 |
| securities/交易系统/新一代集中交易系统上线切换方案（V2.3）.docx | 1 批注（程立衡，8 月 27 日） | comment #74，字节 41 | 丢失 |
| securities/信息技术部/交易系统账号权限台账.xlsx | 15 特权口令!C16（隐藏表） | comment #347，字节 47 | 结构承接（cred.config-password） |
| securities/应急演练/2026年6月同城灾备切换演练评估摘要.pdf | 1 第1页 发现的问题 3 | text_line #41，字节 75 | 丢失 |
| securities/归档/历史资料/2014年集中交易系统投产资料.zip | 1 投产资料/账号移交清单.txt | （容器成员 #0）paragraph #0，字节 85 | 丢失 |
| securities/档案/2014年集中交易系统投产验收移交清单.doc | 2 第五条 2019 年补记 | paragraph #23，字节 67 | 丢失 |
| securities/档案/2014年集中交易系统投产验收移交清单.doc | 3 第五条 2023 年补记 | paragraph #24，字节 85 | 丢失 |
| securities/汇报材料/2026年信息技术工作中期汇报.pptx | 2 第 4 页演讲者备注 | notes #59，字节 163 | 丢失 |
| securities/远程运维/厂家切换支持接入说明（网页存档）.mht | 1 第二节 远程接入 | paragraph #9，字节 146 | 丢失 |
| securities/邮件/信息技术部/Fw 新柜台切换支持账号延期申请.eml | 1 内层邮件正文 | （容器成员 #0）paragraph #7，字节 290 | 丢失 |
| telecom/IT支撑中心/网元与支撑系统账号台账（2026年6月复核）.xlsx | 14 口令!C15（隐藏表） / 20 账号清单!G15 批注 | comment #357，字节 44 | 结构承接（cred.config-password） |
| telecom/归档/历史资料/2017年BOSS三期割接移交资料.zip | 1 割接资料/账号移交清单.txt | （容器成员 #0）paragraph #0，字节 109 | 丢失 |
| telecom/归档/历史资料/2017年BOSS三期割接移交资料.zip | 2 账号移交清单.txt | （容器成员 #0）paragraph #0，字节 223 | 丢失 |
| telecom/归档/历史资料/2017年BOSS三期割接移交资料.zip | 3 账号移交清单.txt | （容器成员 #0）paragraph #0，字节 260 | 丢失 |
| telecom/营业厅/营业厅受理终端系统镜像安装指引（2026版）.pdf | 4 第1页 二、安装 | text_line #36，字节 57 | 丢失 |
| telecom/邮件/网络运维中心/Fw OMC远程维保账号延期及5GC升级窗口申请.eml | 1 内层邮件正文第 1 条 | （容器成员 #0）paragraph #7，字节 115 | 丢失 |
