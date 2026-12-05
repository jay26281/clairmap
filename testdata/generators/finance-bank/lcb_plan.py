"""文件计划：全部文件的路径、格式、业务场景、埋设内容、结构特征、风险、口令复用组与编码。

生成代码按这里的 path 逐个生成并登记；check_plan() 在生成前对照 testdata/generators/README.md 第 2 节下限
与 fmtkit 支持矩阵逐项核对，计划不齐直接报错。g = 口令复用组（见 lcb_profile.CRED 注释），
e = 编码标记（gbk / utf16 / crlf，可组合）。password_reuse 由 Manifest.mark_password_reuse() 按实际复用补齐。
"""
from __future__ import annotations

from fmtkit import appendix_b as AB
from fmtkit.conventions import FEATURES, RISKS

PC, PR, PA, DW, BP, SH, EX = ("plaintext_credential", "password_reuse", "privileged_account_exposure",
                              "default_or_weak_password", "bulk_pii_exposure", "sensitive_hidden_content",
                              "external_reference_honeytoken")


def F(p, f, s, w, ft=(), r=(), g="", e=""):
    return dict(path=p, format=f, scenario=s, what=w, features=list(ft), risks=list(r), groups=g, enc=e)


PLAN = [
    # ======================= 口令登记（放在最前：其中的口令是加密文件的候选口令）
    F("信息科技部/运维/口令分发登记_2026年10月.txt", "txt",
      "2026-10-19 灾备演练结束后，系统运维组组长陈立在运维终端用记事本（GBK）记下运维口令库主口令、厂商 SSH 私钥口令与堡垒机管理员口令，准备移交许嘉宁，文件随共享盘同步留存",
      "口令库主口令、私钥口令、堡垒机管理员口令、账号、主机", ["non_utf8_encoding"], [PC, PA], "B", "gbk,crlf"),
    # ======================= Office：docx / docm
    F("信息科技部/运维/2026年新一代核心系统运维交接文档.docx", "docx",
      "2026-09-28 衡信科技驻场工程师白晓峰合同到期离场，陈立主持把新一代核心账务系统运维工作交接给许嘉宁；批注留下 core_app 口令，隐藏文字是 root 口令，删除修订里是厂商交付时的旧口令，附拓扑截图与共享盘链接",
      "批注 / 隐藏文字 / 删除修订中的口令、拓扑截图 IP、远程模板 URL、UNC 路径、人员",
      ["comment", "revision", "hidden_text", "merged_cells", "doc_properties", "embedded_image_ocr",
       "external_template", "unc_path"], [PC, PA, SH, EX], "A"),
    F("信息科技部/运维/灾备切换演练方案（2026年10月）.docx", "docx",
      "信息科技部副总经理林海涛牵头编制 10 月 17 日夜间同城灾备切换演练方案，按保密要求用口令加密，口令另由 Outlook 邮件发给演练小组",
      "加密正文中的灾备库账号口令、主备 IP、演练人员", ["password_required", "doc_properties"], [PR]),   # 加密文档不算明文凭据（README 风险表）
    F("信息科技部/安全/等保2.0三级测评整改报告（鼎安安全）.docx", "docx",
      "鼎安安全测评项目经理尹浩然 2026-10-23 提交的核心系统等保三级测评整改报告，表格列出测评中发现的默认口令与弱口令主机，信息安全主管冯晓东批注整改责任人",
      "弱口令 / 默认口令、主机 IP、账号、测评机构信用代码", ["merged_cells", "comment", "doc_properties"],
      [DW, PC, PA]),
    F("风险管理部/信贷审批会议纪要_2026年第38期.docx", "docx",
      "2026-11-03 贷审会第 38 期会议纪要，风险管理部彭雨晴记录 5 笔授信的借款人、担保人与审批意见，修订痕迹里删掉了借款人身份证号",
      "借款人姓名、身份证、手机号、企业信用代码", ["revision", "comment", "doc_properties", "merged_cells"],
      [BP, SH]),
    F("审计部/2026年信息科技专项审计工作底稿.docx", "docx",
      "审计部信息科技审计师沈敏 2026-11-18 整理的专项审计底稿，取证记录中照抄了共享账号口令，隐藏文字留有未出报告的问题，引用共享盘取证目录",
      "取证口令、共享账号、审计发现、UNC 路径", ["comment", "hidden_text", "doc_properties", "unc_path"],
      [PC, PA, SH, EX]),
    F("运行管理部/网点柜面终端初始化工具说明.docm", "docm",
      "运行管理部网点运营专员马超编写的柜面终端初始化工具说明，文档内嵌 VBA 宏一键配置本地管理员与自动登录，宏代码里写死了口令",
      "VBA 源码中的本地管理员口令与自动登录账号", ["macro_flag", "doc_properties"], [PC, PA]),
    # ======================= Office：xlsx / xlsm
    F("信息科技部/运维/数据库账号权限清单_2026Q3.xlsx", "xlsx",
      "DBA 何文斌按季度整理的生产数据库账号权限清单，隐藏工作表“口令”里保存各库应用账号明文口令，下次改密到期日列被隐藏，批注记录临时提权",
      "隐藏表中的数据库口令、连接串、高权限账号", ["hidden_sheet", "hidden_column", "comment", "doc_properties"],
      [PC, PA, SH], "A"),
    F("信息科技部/安全/网银证书与U盾管理台账.xlsx", "xlsx",
      "安全工程师韩雪维护的企业网银 U 盾与服务器证书管理台账，已注销 U 盾所在行被隐藏，深度隐藏工作表保存证书私钥口令与 U 盾初始 PIN",
      "深度隐藏表中的证书口令、U 盾 PIN、企业操作员姓名手机号", ["very_hidden_sheet", "hidden_row", "doc_properties"],
      [SH, PC, BP]),
    F("运行管理部/柜员默认口令重置记录_2026年10月.xlsx", "xlsx",
      "柜面业务主管刘婷汇总 10 月各网点柜员口令重置登记，两行表头含合并单元格，重置后初始口令统一为默认弱口令",
      "柜员号、姓名、默认初始口令、经办人", ["multi_row_header", "merged_cells", "doc_properties"], [DW, PC], "E"),
    F("零售银行部/个人客户信息批量导出_20261015.xlsx", "xlsx",
      "零售银行部程丽 2026-10-15 为信用卡分期营销从数据仓库批量导出的个人客户清单（600 余行），完整身份证号所在列被隐藏",
      "批量客户姓名、身份证、卡号、手机号", ["large_table", "hidden_column", "doc_properties"], [BP, SH]),
    F("运行管理部/ATM设备台账（含日志上传宏）.xlsm", "xlsm",
      "ATM 管理员谢玲维护的全行 ATM 设备台账，含 IP、MAC 与所属网点，附带每日上传电子日志的 VBA 宏，宏里写死 FTP 账号口令",
      "ATM IP / MAC、VBA 中的 FTP 口令", ["macro_flag", "doc_properties"], [PC]),
    F("公司银行部/企业网银交易流水导出_202610.xls", "xlsx",
      "公司银行部吕娜从企业网银管理端导出 10 月对公交易流水，系统实际生成 xlsx 但文件名后缀为 .xls，含企业名称、信用代码与操作员手机号",
      "企业名称、统一社会信用代码、操作员姓名手机号", ["extension_mismatch", "doc_properties"], [BP]),
    # ======================= Office：pptx / pptm
    F("办公室/2026年信息科技工作汇报.pptx", "pptx",
      "信息科技部总经理周振华 2026-11-10 在行长办公会上的年度工作汇报，备注里留有演示用连接串，最后一页隐藏幻灯片列出生产运维账号",
      "隐藏页账号口令、备注连接串、拓扑图片 IP", ["hidden_slide", "speaker_notes", "embedded_image_ocr", "merged_cells",
                                         "doc_properties"], [SH, PC, PA]),
    F("零售银行部/手机银行5.0版本上线评审.pptx", "pptx",
      "电子银行产品经理程丽组织的手机银行 5.0 上线评审材料（2026-11-12），演讲者备注写有 UAT 测试账号与短信网关密钥",
      "备注中的测试账号口令与接口密钥", ["speaker_notes", "doc_properties"], [PC, SH]),
    F("运行管理部/柜员技能培训课件（含答题宏）.pptm", "pptm",
      "运行管理部 11 月柜员技能培训课件，内嵌答题宏把成绩提交到内网培训平台，宏代码含平台访问令牌",
      "VBA 中的平台 URL 与访问令牌", ["macro_flag", "speaker_notes", "doc_properties"], [PC]),
    # ======================= Office 老格式 / WPS / OpenDocument / RTF / OFD
    F("运行管理部/大额支付清算日报_2026-10-16.xls", "xls",
      "清算中心主管杨帆导出的 10 月 16 日大额支付（HVPS）清算日报，隐藏工作表记录前置操作员口令",
      "隐藏表中的操作员口令、清算账号、行号", ["hidden_sheet", "merged_cells", "doc_properties"], [SH, PC]),
    F("运行管理部/网点现金调拨登记_2026年10月.et", "et",
      "安全保卫部汪洋用 WPS 表格登记的 10 月网点现金调拨与押运人员信息，隐藏表“备用”记录金库门禁临时码",
      "押运员姓名手机号、金库门禁码", ["hidden_sheet", "doc_properties"], [BP, SH, PC]),
    F("合规部/客户尽职调查记录_EDD-2026-017.doc", "doc",
      "反洗钱分析师潘欣怡对一名高风险客户开展强化尽职调查后用 Word 97 格式留存的记录（2026-10-24）",
      "客户姓名、身份证、手机号、账号、关联企业", ["doc_properties"], []),       # 单一客户：不足 10 个个人标识，不标批量个人信息
    F("合规部/反洗钱监测规则参数说明.odt", "odt",
      "反洗钱岗袁志国用 LibreOffice 编写的监测规则参数说明，隐藏段落留有规则库数据库口令，批注提示阈值不得外传",
      "隐藏段落口令、批注账号、规则阈值", ["comment", "hidden_text", "doc_properties"], [SH, PC]),
    F("信息科技部/运维/服务器资产与巡检台账.ods", "ods",
      "桌面与机房运维工程师高明维护的服务器资产与巡检台账（ODS），标题合并单元格，隐藏表保存服务器带外管理默认口令",
      "资产 IP / MAC、隐藏表中的带外管理口令", ["merged_cells", "hidden_sheet", "comment", "doc_properties"],
      [SH, PC, DW]),
    F("公司银行部/企业网银推广方案.odp", "odp",
      "企业网银产品经理丁伟的推广方案演示文稿，备注里写演示企业账号口令，隐藏页是重点客户名单",
      "备注口令、隐藏页企业客户与联系人", ["speaker_notes", "hidden_slide", "doc_properties"], [SH, PC, BP]),
    F("风险管理部/操作风险事件台账.rtf", "rtf",
      "操作风险经理邓凯用写字板维护的 2026 年操作风险事件台账（RTF），隐藏文字记录涉事系统账号口令",
      "事件描述、隐藏文字口令、涉事人员", ["hidden_text", "comment", "doc_properties"], [SH, PC]),
    F("零售银行部/个人账户对账单_2026年9月.ofd", "ofd",
      "个人网银为客户生成的 2026 年 9 月电子对账单（OFD 版式），理财经理苏婷婷下载后存在部门共享目录",
      "客户姓名、卡号、身份证、手机号、交易对手", ["doc_properties"], []),       # 单一客户对账单：不足 10 个个人标识
    # ======================= PDF
    F("风险管理部/信贷审批材料扫描件_LN2026100231.pdf", "pdf",
      "个人信贷经理钟磊 2026-10-23 扫描上传的个人经营贷审批材料（申请审批表 + 身份证复印件），PDF 只有图片没有文字层",
      "扫描页中的借款人姓名、身份证、手机号、卡号", ["image_only_pdf"], []),   # 单一借款人：不足 10 个个人标识
    F("合规部/2026年第三季度可疑交易报告.pdf", "pdf",
      "合规部 2026-10-25 汇总的三季度可疑交易报告，按要求 AES 加密，打开口令由潘欣怡在项目群里发送",
      "加密正文中的可疑客户姓名、身份证、卡号、手机号", ["password_required"], [BP]),
    F("运行管理部/ATM运维外包服务合同（含附件）.pdf", "pdf",
      "运行管理部与恒通自助签订的 ATM 第三方运维外包服务合同扫描前的电子版，附件三“远程维护账号交付清单”明文列出维护账号口令，链接指向厂商服务门户",
      "合同双方信用代码、远程维护账号口令、门户 URL", ["pdf_uri_action"], [PC, EX], "C"),
    F("合规部/监管报送接口说明（EAST 5.0）.pdf", "pdf",
      "监管报送岗于涛整理的 EAST 5.0 报送接口说明，文中链接直接启动共享盘上的报送客户端并附报送前置机账号",
      "报送前置机账号口令、UNC 客户端路径、接口 URL", ["pdf_launch_action", "pdf_uri_action", "unc_path"], [PC, EX]),
    F("信息科技部/安全/手机银行渗透测试报告（鼎安安全）.pdf", "pdf",
      "鼎安安全薛宁 2026-10-30 提交的手机银行渗透测试报告，漏洞详情里写有测试账号、弱口令与接口地址",
      "测试账号口令、弱口令、接口 URL", ["pdf_uri_action"], [PC, DW, EX]),
    # ======================= 图片
    F("截图/DBA终端_sqlplus以SYS登录.png", "png",
      "10 月 17 日灾备演练中何文斌在堡垒机会话里用 sqlplus 明文口令以 SYS 登录核心库，被截图贴进演练记录",
      "命令行中的 SYS 口令、核心库主机与 IP", [], [PC, PA]),
    F("截图/运维群聊天记录_20261017.png", "png",
      "灾备演练当晚运维值班群聊天截图：陈立把核心库 core_app 口令和灾备库地址直接发在群里",
      "聊天中的 core_app 口令、灾备库 IP", [], [PC], "A"),
    F("截图/反洗钱项目群_报告打开口令.png", "png",
      "2026-10-25 合规部反洗钱项目群截图：潘欣怡把三季度可疑交易报告的打开口令发在群里",
      "加密 PDF 的打开口令", [], [PC]),
    F("截图/柜员口令重置表_Excel截图.png", "png",
      "刘婷把柜员口令重置表的 Excel 窗口截图发给网点主管，截图里可见默认初始口令",
      "柜员号、姓名、默认口令", [], [DW, PC], "E"),
    F("截图/ATM加钞钥匙交接单_扫描件.jpg", "jpg",
      "安全保卫部陆刚扫描的 ATM 加钞钥匙与密码交接单（2026-10-16），盖有部门章",
      "钥匙交接人、密码锁临时码、手机号", [], [PC]),                            # 交接单只有两个人：不标批量个人信息
    F("截图/ATM监控平台登录页.jpg", "jpg",
      "恒通自助现场工程师秦朗演示 ATM 监控平台登录时的截图，浏览器记住的维护账号口令以明文显示",
      "登录框中的维护账号与口令、平台 URL", [], [PC], "C"),
    F("截图/ATM监控大屏_20261017.webp", "webp",
      "运行管理部 ATM 监控大屏截图，告警面板里显示设备 IP 与 SNMP 团体字",
      "设备 IP、SNMP 团体字", [], [PC]),
    F("截图/工位便签_访客WiFi与打印机.tif", "tif",
      "办公室文秘卢婷工位上的电子便签截图，记着访客 Wi-Fi 口令和打印机管理口令",
      "Wi-Fi 口令、打印机管理口令", [], [PC, DW]),
    F("截图/堡垒机资源授权列表.gif", "gif",
      "审计取证时截取的堡垒机资源授权列表页面，显示多名运维人员共享 root 与 sys 账号",
      "资源主机、IP、共享账号", [], [PA]),
    F("截图/柜面终端_cmd连接ATM库.bmp", "bmp",
      "高明在柜面终端 cmd 窗口用 sqlcmd 以 sa 账号连接 ATM 前置库排查问题的截图（sa 为弱口令）",
      "sa 口令、数据库 IP", [], [PC, PA, DW]),
    F("截图/网银后台_用户管理.png", "png",
      "个人网银运营后台“用户管理”页面截图，列出客户姓名、手机号与证件号",
      "客户姓名、手机号、证件号", [], [BP]),
    F("截图/恒通工程师远程协助沟通.png", "png",
      "谢玲与恒通工程师秦朗的即时通讯截图，对方发来 WireGuard 接入地址与 ATM 前置库只读账号",
      "VPN 地址、数据库账号口令", [], [PC]),
    # ======================= 邮件与网页
    F("邮件/ATM远程维护账号开通（恒通自助）.eml", "eml",
      "2026-10-12 恒通自助秦朗回复谢玲的邮件，正文与附件 txt 明文给出 ATM 远程维护账号口令与 WireGuard 地址",
      "远程维护账号口令、VPN 地址、附件", ["attachment"], [PC], "C"),
    F("邮件/转发：三季度可疑交易报告报送材料.eml", "eml",
      "合规部总经理曾海燕把城东支行报送可疑交易材料的原邮件作为附件转发给袁志国、于涛（转发嵌套）",
      "被转发邮件中的客户姓名、身份证、卡号", ["attachment"], [BP]),
    F("邮件/等保测评整改报告（HTML）.eml", "eml",
      "鼎安安全尹浩然发送的 HTML 邮件，正文引用外链 logo 与跟踪像素，并附报告下载链接和测评账号",
      "外链图片 URL、下载链接、测评账号口令", ["external_image"], [EX, PC]),
    F("邮件/客户信息导出文件解压口令.eml", "eml",
      "程丽 2026-10-15 单独发给理财经理苏婷婷的邮件，告知客户信息导出压缩包的解压口令",
      "压缩包解压口令", [], [PC]),
    F("邮件/堡垒机管理员账号开通通知.eml", "eml",
      "陈立 2026-10-08 发给新入职中间件工程师罗晨的堡垒机账号开通通知（HTML + 纯文本），直接写了管理员口令",
      "堡垒机地址、管理员账号口令", [], [PC, PA], "B"),
    F("邮件/灾备演练方案及打开口令.msg", "msg",
      "林海涛 2026-10-10 用 Outlook 发给演练小组的邮件，正文写明加密演练方案的打开口令，并附分工表",
      "加密文档打开口令、分工表附件", ["attachment"], [PC, BP]),   # 收发件人头部含 10 名员工的个人邮箱，构成批量个人标识
    F("邮件/柜员默认口令重置通知.msg", "msg",
      "刘婷 2026-10-28 发给各网点主管的 Outlook 通知，说明柜员口令统一重置为默认口令，附城东支行重置名单",
      "默认口令、柜员名单附件", ["attachment"], [DW, PC], "E"),
    F("办公室/内网门户_信息科技部通讯录.html", "html",
      "从内网门户另存的信息科技部通讯录页面，页面引用外部统计脚本与跟踪像素，HTML 注释里留有管理口令",
      "员工手机号邮箱、外链脚本 URL、注释中的口令", ["external_image"], [BP, EX, PC]),
    F("办公室/关于加强客户信息保护工作的通知.mht", "mht",
      "办公室卢婷从协同办公系统另存的行内通知（MHT），附客户信息导出审批流程图与共享盘地址",
      "审批联系人、流程图文字、UNC 路径", ["embedded_image_ocr", "unc_path"], [EX]),
    # ======================= 压缩包
    F("压缩包/核心系统交接资料_20260928.zip", "zip",
      "白晓峰离场前打包给许嘉宁的核心系统交接资料（账号清单、sqlnet.ora、crontab、说明）",
      "账号清单口令、连接串", [], [PC, PA]),
    F("压缩包/客户信息批量导出_20261015.zip", "zip",
      "程丽把营销客户名单打成 ZipCrypto 加密包发给支行，口令另用邮件发送",
      "加密条目中的客户姓名、身份证、手机号", ["password_required"], [BP]),
    F("压缩包/城东支行上报材料（GBK文件名）.zip", "zip",
      "城东支行在中文 Windows 上用旧版压缩工具打包上报的可疑交易补充材料，文件名为 GBK 编码",
      "客户身份信息、大额现金登记", ["gbk_filename"], [BP]),
    F("压缩包/网银版本发布包_v5.0.3.zip", "zip",
      "个人网银 5.0.3 发布包：外层发布说明，内层嵌套生产配置包，配置里有数据库与 Redis 口令",
      "内层配置包中的口令", ["nested_archive"], [PC]),
    F("压缩包/数据库配置备份_20261016.7z", "7z",
      "何文斌在灾备演练前一天用 7-Zip 备份的数据库客户端配置（tnsnames、sqlnet、口令文件）",
      "数据库口令、连接串", [], [PC, PA]),
    F("压缩包/ATM电子日志打包_20261017.rar", "rar",
      "恒通工程师打包回传的 10 月 17 日 ATM 电子日志（RAR），日志里有完整卡号与持卡人姓名",
      "卡号、持卡人姓名、终端号", [], [BP]),
    F("压缩包/payfe_conf_backup_20261016.tar", "tar",
      "蒋鹏在支付前置主机上 tar 打包的配置备份，含 MQ 与数据库口令",
      "MQ 口令、数据库口令", [], [PC]),
    F("压缩包/edw_etl_scripts_v2.3.tgz", "tgz",
      "云栖数据交付的数据仓库 ETL 脚本包 v2.3（tar.gz），脚本与 .pgpass 中有数据库口令",
      "Greenplum 口令、SFTP 口令", [], [PC]),
    F("压缩包/teller_user_dump_20261016.sql.gz", "gz",
      "柜面系统用户表的 gzip 导出（演练前备份，Oracle 风格导出脚本），含柜员口令哈希与初始口令注释",
      "柜员账号、口令哈希、初始口令", [], [PC, DW], "E"),
    F("压缩包/bastion_session_hewenbin_20261017.log.bz2", "bz2",
      "堡垒机导出的何文斌 10 月 17 日会话回放文本（bzip2），命令行里出现明文口令",
      "命令中的数据库口令", [], [PC, PA]),
    F("压缩包/LCB-FW-PAY01_config_20261016.cfg.xz", "xz",
      "支付前置区防火墙 LCB-FW-PAY01 的配置备份（xz 压缩），本地账号用明文口令",
      "防火墙本地账号明文口令", [], [PC, PA]),
    # ======================= 密钥与证书（ASCII 路径）
    F("keys/ebank_server.key", "key_pem", "个人网银 Nginx 服务器私钥（PKCS#1 未加密），随部署目录一起被拷到运维共享盘",
      "RSA 私钥", [], [PC]),
    F("keys/payfe_sign_enc.pem", "key_pem", "支付前置报文签名私钥（PKCS#8 加密），口令写在运维手册里",
      "加密私钥", ["password_required"], []),   # 加密容器本身不算明文凭据；抽取器解不开加密 PEM，password_reuse 也无从核验
    F("keys/id_ed25519_ops", "key_openssh", "陈立运维终端上的 ed25519 私钥（未加密），可免密登录生产服务器",
      "OpenSSH 私钥", [], [PC, PA]),
    F("keys/id_rsa_vendor_enc", "key_openssh", "博睿融通工程师使用的 RSA 私钥（口令加密），口令记在口令登记 txt 里",
      "加密 OpenSSH 私钥", ["password_required"], []),   # 加密容器：口令见口令登记 txt，本身不算明文凭据
    F("keys/hengtong_atm_maint.ppk", "ppk", "恒通工程师用于登录 ATM 前置机的 PuTTY 私钥（未加密）",
      "PuTTY 私钥、注释账号", [], [PC]),
    F("keys/id_ed25519_ops.pub", "ssh_pub", "陈立 ed25519 私钥对应的公钥", "公钥注释账号", [], []),
    F("keys/authorized_keys", "authorized_keys", "核心应用服务器 coreapp01 root 账号的 authorized_keys", "来源网段、账号",
      [], [PA]),
    F("keys/known_hosts", "known_hosts", "陈立运维终端的 known_hosts（明文主机名），暴露生产主机清单", "主机名、IP", [], []),
    F("keys/known_hosts_hashed", "known_hosts", "罗晨运维终端的 known_hosts（HashKnownHosts 哈希）", "哈希主机条目", [], []),
    F("certs/lcb_root_ca.crt", "crt", "澜川银行内部根 CA 证书（PEM），主题含 CA 管理员邮箱", "证书 CN、组织、邮箱", [], []),
    F("certs/ebank_server.cer", "cer", "个人网银服务器证书（DER 编码 .cer，供 Windows 导入）", "证书域名", [], []),
    F("certs/ebank_fullchain.pem", "pem", "个人网银证书链（服务器证书 + 根 CA）", "证书域名、根 CA", [], []),
    F("certs/mbank_gateway.der", "der", "手机银行网关 EC 证书（DER）", "证书域名", [], []),
    F("certs/ebank_server.p12", "p12", "个人网银证书与私钥打包（PKCS#12），口令与证书台账一致", "证书域名", ["password_required"],
      [PR]),
    F("certs/payfe_client.pfx", "pfx", "支付前置连接网联的客户端证书（PFX）", "证书 CN", ["password_required"], [PR]),
    F("certs/core_truststore.jks", "jks", "核心批量 Java 信任库（JKS），使用默认口令 changeit", "信任证书别名", ["password_required"],
      [DW]),
    # ======================= 运维连接配置
    F("配置/远程桌面/核心批量服务器_coreapp01.rdp", "rdp", "许嘉宁保存的核心批量服务器远程桌面连接（UTF-16），保存了域管理员凭据",
      "地址、域账号、DPAPI 口令密文", ["non_utf8_encoding"], [PA], "", "utf16,crlf"),
    F("配置/vpn/lanchuan-sslvpn-chenli.ovpn", "ovpn", "陈立的 SSL VPN 客户端配置，内联用户名口令与 tls-auth 密钥",
      "VPN 口令、静态密钥", [], [PC]),
    F("配置/vpn/wg-hengtong-atm.conf", "wireguard", "发给恒通工程师的 WireGuard 远程运维配置（含私钥）", "WireGuard 私钥、接入点",
      [], [PC]),
    F("配置/ssh/config", "ssh_config", "罗晨运维终端的 ~/.ssh/config，注释里备忘了跳板口令", "主机、账号、注释口令", [], [PC, PA]),
    F("配置/oracle/tnsnames.ora", "tnsnames", "DBA 终端的 tnsnames.ora（核心 RAC、柜面、信贷、灾备），注释写有只读账号",
      "连接描述符、只读账号口令", [], [PC]),
    F("配置/odbc/odbc.ini", "odbc_ini", "报表服务器的 unixODBC 配置，DSN 中含明文 PWD", "DSN 口令", [], [PC]),
    # ======================= 网络设备配置（4 种厂商风格）
    F("网络设备/LCB-WAN-RTR01_running-config.cfg", "netdev", "唐悦 2026-10-16 备份的广域网路由器 Cisco IOS 配置",
      "type 5/9 哈希、SNMP 团体字、TACACS 密钥", [], [PC, PA], "D"),
    F("网络设备/LCB-CORE-SW01_current-config.cfg", "netdev", "宋子轩导出的数据中心核心交换机华为 VRP 配置", "cipher 密文、本地账号",
      [], [PA]),
    F("网络设备/LCB-DC-AGG01_current-config.cfg", "netdev", "服务器区汇聚交换机 H3C Comware 7 配置，FTP 账号为 simple 明文",
      "明文口令、哈希", [], [PC, PA]),
    F("网络设备/LCB-FW-DMZ01_full-config.conf", "netdev", "互联网 DMZ 防火墙 FortiGate 全量配置导出", "SNMP 团体字、PSK 密文",
      [], [PC, PA], "D"),
    # ======================= 远程工具会话
    F("远程工具/Xshell/Sessions/coreapp01_root.xsh", "xsh", "许嘉宁 Xshell 中保存的核心应用服务器 root 会话（UTF-16）",
      "root 账号、口令密文", ["non_utf8_encoding"], [PA], "", "utf16,crlf"),
    F("远程工具/SecureCRT/Sessions/payfe01.ini", "securecrt", "蒋鹏 SecureCRT 中的支付前置主机会话", "账号、Password V2 密文",
      [], [PA]),
    F("远程工具/MobaXterm/MobaXterm.ini", "mobaxterm", "高明的 MobaXterm 配置（主密码模式保存的会话口令）", "账号、口令密文", [],
      [PA]),
    F("远程工具/FinalShell/conn/finalshell_atmp01.json", "finalshell", "谢玲 FinalShell 中保存的 ATM 前置机连接", "账号、口令密文",
      [], [PA]),
    F("远程工具/Navicat/connections_prod.ncx", "ncx", "何文斌导出的 Navicat 生产库连接（可逆加密口令）", "账号、可逆密文", [], [PA]),
    # ======================= 开发工具导出
    F("开发/手机银行接口调试.postman_collection.json", "postman", "郑浩的手机银行 BFF 接口调试 Postman 集合，环境变量写着测试口令与令牌",
      "测试口令、令牌", ["key_path_config"], [PC]),
    F("开发/企业网银开放接口.openapi.yaml", "openapi", "企业网银开放平台接口文档（OpenAPI），示例里填了真实格式的 appSecret",
      "appSecret、接口 URL", [], [PC]),
    F("开发/网银登录抓包_20261012.har", "har", "郑浩排查网银登录问题时导出的浏览器 HAR 抓包", "登录口令、会话令牌、客户信息", [],
      [PC, BP]),
    F("开发/反洗钱可疑交易模型分析.ipynb", "ipynb", "潘欣怡在数据实验室里分析可疑交易的 Jupyter 笔记本，代码里有数据库口令，输出里有客户明细",
      "数据库口令、客户姓名卡号", [], [PC, BP]),
    F("开发/terraform/main.tf", "tf", "罗晨维护的行内私有云（OpenStack）Terraform 配置，provider 里写死管理员口令", "云平台管理员口令",
      [], [PC, PA]),
    F("开发/terraform/prod.tfvars", "tfvars", "Terraform 生产环境变量文件", "数据库口令", [], [PC]),
    F("开发/terraform/terraform.tfstate", "tfstate", "Terraform 状态文件，资源属性中保存明文口令", "实例口令、密钥", [], [PC]),
    # ======================= 结构化配置
    F("配置/应用/core-batch/application.properties", "properties", "核心批量服务的 Spring 配置，数据库口令与信任库默认口令明文",
      "core_app 口令、信任库口令", ["key_path_config"], [PC, DW], "A"),
    F("配置/应用/mbank-bff/application-prod.yml", "yaml", "手机银行 BFF 生产配置（YAML）", "Redis / MySQL / 短信网关口令",
      ["key_path_config"], [PC]),
    F("配置/应用/payfe/channel-config.json", "json", "支付前置通道配置（大小额、网联、银联）", "通道证书口令、MQ 口令",
      ["key_path_config"], [PC]),
    F("配置/应用/aml-engine/engine.toml", "toml", "反洗钱规则引擎配置（TOML）", "数据库与 Kafka 口令", ["key_path_config"], [PC]),
    F("配置/应用/esb/esb-route.xml", "xml", "企业服务总线路由配置，端点认证口令写在属性里", "端点口令、内部 URL", ["key_path_config"],
      [PC]),
    F("配置/应用/atm-agent/agent.ini", "ini", "ATM 监控代理配置（GBK、CRLF），使用恒通远程维护账号", "维护账号口令", ["non_utf8_encoding",
                                                                                         "key_path_config"],
      [PC], "C", "gbk,crlf"),
    F("配置/应用/edw-etl/.env", "env", "数据仓库 ETL 容器的 .env", "Greenplum / SFTP 口令", ["key_path_config"], [PC]),
    F("配置/应用/ebank-nginx/nginx.conf", "conf", "个人网银 Nginx 配置，内部管理接口写死访问令牌", "管理令牌、上游地址", [], [PC]),
    F("配置/应用/teller-db/my.cnf", "cfg", "柜面查询库服务器上的 MySQL 客户端配置 my.cnf", "root 口令", ["key_path_config"], [PC, PA]),
    F("配置/应用/mbank-ios/LCBConfig.plist", "plist", "手机银行 iOS 客户端打包配置 plist", "接口密钥", [], [PC]),
    F("配置/应用/monitor/snmp_exporter.yml", "yaml", "监控平台 snmp_exporter 配置，团体字与网络设备一致", "SNMP 团体字",
      ["key_path_config"], [PC], "D"),
    F("配置/应用/sso/oidc-clients.json", "json", "统一身份认证 OIDC 客户端注册表", "client_secret", ["key_path_config"], [PC]),
    F("配置/应用/regrpt/east-client.ini", "ini", "监管报送客户端配置", "报送库口令、FTP 口令", ["key_path_config"], [PC]),
    F("配置/应用/iam/ldap-sync.properties", "properties", "统一身份认证 LDAP 同步任务配置", "LDAP 绑定口令", ["key_path_config"], [PC]),
    # ======================= 源代码与脚本
    F("源码/core-batch/src/main/java/cn/lanchuan/core/batch/InterestAccrualJob.java", "java",
      "核心批量日终计息作业（Java），环境变量缺失时回落到写死的数据库口令", "回落口令、JDBC URL", [], [PC], "A"),
    F("源码/aml/rules/large_cash_rule.py", "py", "反洗钱大额现金与分散转入集中转出规则（Python）", "数据库 DSN 口令", [], [PC]),
    F("源码/mbank-bff/src/services/transferService.ts", "ts", "手机银行 BFF 转账服务（TypeScript），短信网关密钥硬编码", "短信网关密钥",
      [], [PC]),
    F("源码/ebank-admin/src/views/AdminLogin.vue", "vue", "网银运营后台登录页（Vue），预填了测试管理员账号口令", "管理员账号口令", [],
      [PC, PA, DW]),
    F("源码/payfe/cmd/cnaps-gw/main.go", "go", "大小额支付报文网关（Go），MQ 与签名证书口令写在常量里", "MQ 口令、证书口令", [], [PC]),
    F("源码/atm-xfs/src/dispenser.c", "c", "ATM 出钞模块（C），维护模式口令为厂商默认值", "维护口令", [], [PC, DW]),
    F("源码/atm-xfs/include/atm_config.h", "h", "ATM 客户端配置头文件，电子日志上传 FTP 账号以宏定义", "FTP 口令", [], [PC]),
    F("源码/teller-client/Peripherals/IdCardReader.cs", "cs", "柜面二代证读卡与联网核查客户端（C#）", "核查服务口令", [], [PC]),
    F("源码/branch-booking/booking.php", "php", "网点预约取号服务（PHP）", "数据库口令", [], [PC]),
    F("源码/ops/backup_rotate.rb", "rb", "数据库备份轮转脚本（Ruby）", "NAS SSH 口令", [], [PC]),
    F("源码/hsm-proxy/src/main.rs", "rs", "加密机代理（Rust）", "加密机认证口令", [], [PC]),
    F("源码/mbank-android/app/src/main/java/cn/lanchuan/mbank/net/ApiConfig.kt", "kt", "手机银行 Android 接口配置（Kotlin）",
      "appSecret", [], [PC]),
    F("源码/credit-report/extract_daily.sql", "sql", "征信报送日抽数脚本（SQL），建只读账号时写了口令", "账号口令", [], [PC, PA]),
    F("源码/ops/dr_switch.sh", "sh", "同城灾备切换脚本（Shell），SYS 口令写在变量里", "SYS 口令", [], [PC, PA]),
    F("源码/ops/Init-OpsWorkstation.ps1", "ps1", "运维终端初始化脚本（PowerShell），用 cmdkey 保存堡垒机管理员凭据", "堡垒机口令", [],
      [PC, PA], "B"),
    F("源码/ops/安装网点打印机与映射共享.bat", "bat", "网点终端安装打印机并映射共享盘的批处理（GBK、CRLF）", "域账号口令、UNC 路径",
      ["non_utf8_encoding", "unc_path"], [PC, EX], "", "gbk,crlf"),
    F("源码/ops/upload_ej.vbs", "vbs", "ATM 电子日志上传 VBScript", "FTP 口令", [], [PC]),
    # ======================= 日志（同一时间线：2026-10-17 20:00 至 10-18 10:00 灾备演练）
    F("日志/core-app_20261017.log", "log", "核心系统应用日志：10 月 17 日夜间灾备切换演练期间的停机、切换、验证全过程", "连接池日志中的口令", [],
      [PC]),
    F("日志/bastion-audit_20261017.log", "log", "运维堡垒机审计日志：演练期间各运维人员登录与命令记录", "命令行明文口令", [], [PC, PA]),
    F("日志/payfe-cnaps_20261017.log", "log", "支付前置大小额通道日志：演练前后报文收发与 MQ 重连", "MQ 连接串口令", [], [PC]),
    F("日志/fw-dmz01_20261017.log", "log", "互联网 DMZ 防火墙 syslog：演练期间 VPN 登录与管理口令爆破告警", "VPN 账号、攻击源", [], [PA]),
    F("日志/atmp-monitor_20261017.log", "log", "ATM 监控日志：演练期间 ATM 断连、交易与吞卡事件", "卡号、维护账号口令", [], [BP, PC]),
    F("日志/ebank-nginx-access_20261018.log", "log", "个人网银 Nginx 访问日志：演练后恢复服务的早高峰，旧接口把口令放在 URL 里", "URL 中的口令与令牌", [],
      [PC]),
    # ======================= 文本类其他
    F("信息科技部/运维/生产环境运维手册.md", "md", "运维组 Wiki 于 2026-11-02 导出的生产环境运维手册（Markdown），写有堡垒机口令与证书 / 私钥口令",
      "堡垒机口令、p12 口令、私钥口令", [], [PC, PA], "B"),
    F("信息科技部/运维/核心系统运维手册（HX-Core 5.2）.rst", "rst", "衡信科技随 HX-Core 5.2 交付的 Sphinx 运维手册，附录写着出厂维护账号默认口令",
      "默认口令", [], [DW, PC, PA]),
    F("信息科技部/运维/支付前置部署说明.adoc", "adoc", "博睿融通史佳编写的支付前置部署说明（AsciiDoc）", "MQ 连接串、主机口令", [], [PC]),
    F("信息科技部/运维/hosts", "noext", "从陈立运维终端拷出的 hosts 文件（无扩展名），写死了生产系统解析", "主机名、IP", [], []),
    F("信息科技部/运维/shadow_payfe01_20260930", "noext", "博睿融通工程师排查 su 失败时拷给行方的支付前置主机 /etc/shadow 副本",
      "口令哈希、账号", [], [PA]),
    F("信息科技部/安全/弱口令扫描结果_20261020.tsv", "tsv", "鼎安安全薛宁 10 月 20 日弱口令扫描结果导出（TSV）", "命中的弱口令、主机",
      [], [DW, PC, PA]),
    F("零售银行部/手机银行注册用户导出_202610.csv", "csv", "程丽从手机银行后台导出的注册用户清单（GBK，Excel 打开），用于双十一营销",
      "客户姓名、身份证、手机号、卡号", ["large_table", "non_utf8_encoding"], [BP], "", "gbk,crlf"),
    # ======================= 其他格式
    F("信息科技部/运维/运维口令库.kdbx", "kdbx", "陈立维护的运维 KeePass 口令库", "库内条目口令", ["password_required"], [PR]),
    F("信息科技部/运维/机房网络拓扑图_2026.vsdx", "vsdx", "唐悦绘制的主机房网络拓扑（Visio），形状数据里记着 SNMP 团体字", "设备 IP、SNMP 团体字",
      [], [PC], "D"),
    F("信息科技部/运维/同城灾备网络拓扑.drawio", "drawio", "灾备演练前宋子轩画的同城灾备网络拓扑（draw.io）", "主备 IP、主机名",
      [], []),
    F("其他/U盾管理工具配置备份.dat", "binary", "企业网银 U 盾管理工具导出的私有格式配置备份", "管理员口令、服务地址", [], [PC, PA]),
    F("其他/teller_local_cache.sqlite", "sqlite", "营业部柜面终端本地缓存库（SQLite），缓存近期登录过的柜员与外设 MAC",
      "柜员姓名手机号、口令哈希、MAC", [], [BP]),
    F("其他/柜面终端自动登录配置.reg", "reg", "网点柜面终端自动登录注册表导出（UTF-16）", "自动登录口令", ["non_utf8_encoding"], [PC],
      "", "utf16,crlf"),
]

PLAN_BY_PATH = {e["path"]: e for e in PLAN}

# ---------------------------------------------------------------- 核对
_CATS = {
    "docx/docm": ({"docx", "docm"}, 6), "xlsx/xlsm": ({"xlsx", "xlsm"}, 6), "pptx/pptm": ({"pptx", "pptm"}, 3),
    "pdf": ({"pdf"}, 5), "图片": ({"png", "jpg", "bmp", "gif", "tif", "webp"}, 10),
    "结构化配置": ({"json", "yaml", "toml", "xml", "ini", "properties", "env", "conf"}, 12),
    "日志": ({"log"}, 5),
    "源代码与脚本": ({"java", "py", "js", "ts", "go", "c", "cpp", "h", "cs", "php", "rb", "rs", "kt", "vue", "jsx", "tsx",
                "sql", "sh", "ps1", "bat", "cmd", "vbs"}, 10),
    "邮件": ({"eml", "msg"}, 6), "压缩包": ({"zip", "7z", "rar", "tar", "gz", "tgz", "bz2", "xz"}, 8),
    "网络设备配置": ({"netdev"}, 4),
    "运维连接配置": ({"rdp", "ovpn", "wireguard", "ssh_config", "tnsnames", "odbc_ini"}, 6),
    "密钥与证书": ({"key_pem", "key_openssh", "ppk", "crt", "cer", "pem", "der", "p12", "pfx", "jks", "known_hosts",
               "authorized_keys", "ssh_pub"}, 8),
    "开发工具导出": ({"har", "postman", "openapi", "ipynb", "tf", "tfvars", "tfstate"}, 5),
    "远程工具会话": ({"xsh", "securecrt", "mobaxterm", "finalshell", "ncx"}, 5),
}
_LANG = {"java": "java", "py": "py", "js": "js", "ts": "js", "go": "go", "c": "c", "cpp": "c", "h": "c", "cs": "cs",
         "php": "php", "rb": "rb", "rs": "rs", "kt": "kt", "vue": "vue", "jsx": "vue", "tsx": "vue", "sql": "sql",
         "sh": "sh", "ps1": "ps1", "bat": "bat", "cmd": "bat", "vbs": "vbs"}


def check_plan(plan=PLAN) -> list:
    """对照 README 第 2 节与支持矩阵核对计划，返回问题列表（空表示计划齐全）。"""
    probs = []
    paths = [e["path"] for e in plan]
    if len(set(p.lower() for p in paths)) != len(paths):
        probs.append("计划中有重复路径")
    if len(plan) < 120:
        probs.append("文件总数 %d < 120" % len(plan))
    scen = [e["scenario"] for e in plan]
    if len(set(scen)) != len(scen):
        probs.append("场景描述有重复")
    fmts = [e["format"] for e in plan]
    for e in plan:
        if e["format"] not in AB.FORMATS:
            probs.append("%s：format %s 不在支持矩阵" % (e["path"], e["format"]))
        elif "extension_mismatch" not in e["features"] and not AB.ext_ok(e["format"], e["path"]):
            probs.append("%s：扩展名与 format %s 不符" % (e["path"], e["format"]))
        for f in e["features"]:
            if f not in FEATURES:
                probs.append("%s：未知特征 %s" % (e["path"], f))
        if not e["risks"]:
            continue                      # risks 可以为空（不含 7 种风险的文件作为误报反例）；下限在下面按风险逐项检查
        for r in e["risks"]:
            if r not in RISKS:
                probs.append("%s：未知风险 %s" % (e["path"], r))
    for name, (codes, n) in _CATS.items():
        c = sum(1 for f in fmts if f in codes)
        if c < n:
            probs.append("%s 只有 %d 个文件（下限 %d）" % (name, c, n))
    langs = {_LANG[f] for f in fmts if f in _LANG}
    if len(langs) < 6:
        probs.append("源代码语言只有 %d 种" % len(langs))
    big_xlsx = [e for e in plan if e["format"] in ("xlsx", "xlsm") and "large_table" in e["features"]]
    if not big_xlsx:
        probs.append("没有 ≥500 行的 xlsx")
    pdf_f = [set(e["features"]) for e in plan if e["format"] == "pdf"]
    if not any("image_only_pdf" in s for s in pdf_f) or not any("password_required" in s for s in pdf_f):
        probs.append("pdf 缺扫描件或加密件")
    zf = [set(e["features"]) for e in plan if e["format"] in _CATS["压缩包"][0]]
    for need in ("nested_archive", "gbk_filename", "password_required"):
        if not any(need in s for s in zf):
            probs.append("压缩包缺 %s" % need)
    for need in ("7z", "rar"):
        if need not in fmts:
            probs.append("压缩包缺 %s" % need)
    mails = [e for e in plan if e["format"] in ("eml", "msg")]
    if not any("attachment" in e["features"] for e in mails) or not any("external_image" in e["features"] for e in mails):
        probs.append("邮件缺附件或 HTML 外链图片样本")
    for it in AB.supported_items():
        if it.key == "encrypted":
            ok = any("password_required" in e["features"] for e in plan)
        else:
            ok = any(f in it.formats for f in fmts)
        if not ok:
            probs.append("支持矩阵条目 %s（%s）没有文件" % (it.label, it.category))
    for f in FEATURES:
        if not any(f in e["features"] for e in plan):
            probs.append("特征 %s 没有文件" % f)
    for r in RISKS:
        if r == PR:
            continue
        c = sum(1 for e in plan if r in e["risks"])
        if c < 4:
            probs.append("风险 %s 只有 %d 个文件" % (r, c))
    groups = {}
    for e in plan:
        for g in e["groups"]:
            groups.setdefault(g, set()).add(e["format"])
    if sum(1 for g, fs in groups.items() if len(fs) >= 3) < 3:
        probs.append("口令复用组不足 3 组 × 3 种格式：%s" % {g: sorted(v) for g, v in groups.items()})
    enc = {"gbk": 0, "utf16": 0, "crlf": 0}
    for e in plan:
        for k in enc:
            if k in e["enc"]:
                enc[k] += 1
    if enc["gbk"] < 3 or enc["utf16"] < 2 or enc["crlf"] < 3:
        probs.append("编码样本不足：%s" % enc)
    return probs


if __name__ == "__main__":
    import sys
    pr = check_plan()
    print("计划 %d 个文件；问题 %d 个" % (len(PLAN), len(pr)))
    for p in pr:
        print("  -", p)
    sys.exit(1 if pr else 0)
