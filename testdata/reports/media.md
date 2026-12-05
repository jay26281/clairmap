# media（泱声广电传媒）测试语料报告（修复轮）

生成脚本：`testdata/generators/media.py`（单位画像：组织、部门、49 名人员、16 个业务系统、网络与设备、外部单位实体、共用口令、推流密钥、2026 年版权合同数据）+ `testdata/generators/media/`（`_util` 公共小工具，以及 office、sheets、pdfimg、text、code、ops、mailarc 七个模块）+ 共享工具 `testdata/generators/_lib/`（未改动）。

全部内容虚构。单位、人员、厂商、频道、节目、剧目和系统名均为编造；域名只用 `*.example`，公网地址只用 192.0.2.0/24、198.51.100.0/24、203.0.113.0/24，内网用 10.91.0.0/16，组播用 239.91.0.0/16，AWS 密钥只用官方 EXAMPLE 值。每个文件带“测试样本·虚拟数据”标记。

本轮为 findings 修复轮（`review/findings/media.json`：blocker 0、major 12、minor 8，共 20 条，全部处理完毕），并按新风险口径复查了全部 149 个文件的 risks/features 标注。基线 `baseline/validate-media.txt` 的 32 个错误（全是 risk 类）已清零。

## 0. 单位画像摘要

- 单位：泱声广电传媒集团有限公司（泱声传媒），域名 `yangsheng-media.example`，AD 域 `corp.yangsheng-media.example`（NetBIOS `YANGSHENG`）。自办频道频率：泱声卫视、泱声新闻综合频道、泱声都市生活频道、泱声之声 FM98.6；融媒体客户端“泱视频”。
- 部门 10 个：技术中心、播出部、新闻中心、新媒体中心、总编室、广告部、节目制作部、传输部、版权运营部、行政部。
- 人员 49 名（姓名、拼音账号、部门、岗位、工号 YS 开头、手机、邮箱、身份证号、分机，按固定种子生成；修复轮新增转播车摄像师、外场推流工程师、直播技术导播、航拍飞手 4 个外场岗位，用于马拉松推流分配表）。
- 业务系统 16 个：播出控制系统（硬盘播出，主备）、媒资管理系统、非编网共享存储、新闻采编系统、融媒体发布平台、新闻节目串联单系统、直播推流平台、版权管理系统、CDN 回源、广告编排系统、新媒体账号管理系统、泱视频 App 后端、IPTV 头端、卫星传输监控平台、AD 域、运维堡垒机。
- 网络：10.91.0.0/16，分核心服务区 10.91.1.0/24、播出网 10.91.10.0/24（经单向导入网闸与应用区隔离）、应用区 10.91.20.0/24、非编网 10.91.30.0/24、IPTV 头端 10.91.40.0/24、传输网 10.91.50.0/24、VPN 地址池 10.91.200.0/24；互联网出口 203.0.113.32/28，有线运营商对接 198.51.100.40/29，IPTV 组播 239.91.0.0/16。网络设备 4 台：核心交换（华为风格）、互联网边界防火墙（FortiGate 风格）、播出网交换（H3C 风格）、传输网路由器（Cisco 风格）。
- 外部合作方 7 家（虚构）：凌波广电（播控）、墨渊软件（媒资、非编、采编）、星衡传输（卫星与 IPTV 头端）、云栈视讯（推流与 CDN）、鸿影文化（版权方）、晨曦广告（广告代理）、泱州有线（IPTV 合作运营商）。修复轮起每家厂商的统一社会信用代码与收款账号在画像 `VENDOR_ENTITY` 中固定一份，各文件引用（财务付款明细、广告代理合同、版权合同、版权台账、结算邮件一致）；另在 `OTHER_LICENSEES` 固定两家版权权利方。
- 时间线：2026 年 3 月到 11 月。播控系统 2022-06-18 上线（本地管理员口令 Ys#Play2022 即当时设置，2018—2022 年旧口令为 Play@2018）；2026-06-18 仅做主备服务器硬件割接（口令沿用）；9 月 20 日马拉松外场直播；9 月 25 日中秋晚会直播；10 月 1—7 日国庆安全播出保障期；11 月安全播出检查。
- 2026 年版权合同（`DRAMA_LICENSES`）：鸿影文化《临湖人家》40 集（卫视首轮+网络非独家，68 万/集，2026-10-01 至 2028-09-30）、《长河以北》36 集（卫视首轮，52 万/集，2026-07-01 至 2028-06-30）、《春分》32 集（卫视首轮，45 万/集，2026-04-01 至 2028-03-31），合计 6032 万元；合同 PDF、采购台账、聊天截图三处引用同一份数据。
- 共用口令：播控、媒资、直播推流、网络设备、VPN、发布平台、IPTV 头端、卫星监控、串联单、采编、非编、App 后端、广告编排、CDN 鉴权、编码器出厂口令、SNMP 只读/读写等，在不同格式的文件里重复出现。跨 ≥3 种格式的口令复用组共 20 个。推流密钥 4 条，CDN A 型鉴权 KEY 1 条。
- 加密文件与打开口令所在文件：版权谈判 docx、版权许可合同 pdf → 晚会技术保障群聊天截图（OCR 文本登记）；加密 zip → 回复邮件中另发的口令；p12、pfx → 证书口令登记文本；jks → Tomcat server.xml；kdbx → 运维口令库启用通知邮件。

## 1. 数量统计

文件 149 个，埋设值 1119 个。

### 按格式（format）

| format | 文件数 | format | 文件数 | format | 文件数 |
|---|---:|---|---:|---|---:|
| eml | 6 | log | 6 | xlsx | 6 |
| docx | 5 | pdf | 5 | png | 5 |
| netdev | 4 | zip | 4 | conf | 3 |
| jpg | 3 | txt | 3 | xml | 3 |
| cfg | 2 | csv | 2 | pptx | 2 |
| 7z | 1 | adoc | 1 | authorized_keys | 1 |
| bat | 1 | binary | 1 | bmp | 1 |
| bz2 | 1 | c | 1 | cer | 1 |
| crt | 1 | cs | 1 | der | 1 |
| doc | 1 | docm | 1 | drawio | 1 |
| env | 1 | et | 1 | finalshell | 1 |
| gif | 1 | go | 1 | gz | 1 |
| har | 1 | html | 1 | ini | 1 |
| ipynb | 1 | java | 1 | jks | 1 |
| json | 1 | kdbx | 1 | key_openssh | 1 |
| key_pem | 1 | known_hosts | 1 | kt | 1 |
| md | 1 | mht | 1 | mobaxterm | 1 |
| msg | 1 | ncx | 1 | noext | 1 |
| odbc_ini | 1 | odp | 1 | ods | 1 |
| odt | 1 | ofd | 1 | openapi | 1 |
| ovpn | 1 | p12 | 1 | pem | 1 |
| pfx | 1 | php | 1 | plist | 1 |
| postman | 1 | ppk | 1 | pptm | 1 |
| properties | 1 | ps1 | 1 | py | 1 |
| rar | 1 | rb | 1 | rdp | 1 |
| reg | 1 | rs | 1 | rst | 1 |
| rtf | 1 | securecrt | 1 | sh | 1 |
| sql | 1 | sqlite | 1 | ssh_config | 1 |
| ssh_pub | 1 | tar | 1 | tf | 1 |
| tfstate | 1 | tfvars | 1 | tgz | 1 |
| tif | 1 | tnsnames | 1 | toml | 1 |
| ts | 1 | tsv | 1 | vbs | 1 |
| vsdx | 1 | vue | 1 | webp | 1 |
| wireguard | 1 | xls | 1 | xlsm | 1 |
| xsh | 1 | xz | 1 | yaml | 1 |

### 埋设值按实体类型

| 实体类型 | 个数 | 实体类型 | 个数 |
|---|---:|---|---:|
| ip | 105 | domain | 6 |
| url | 36 | email | 45 |
| phone | 183 | id_card | 72 |
| bank_card | 15 | uscc | 8 |
| account | 122 | credential | 161 |
| private_key | 4 | access_key | 13 |
| connection_string | 9 | password_hash | 32 |
| certificate | 7 | mac | 4 |
| cidr | 9 | host | 57 |
| business_system | 15 | person | 182 |
| organization | 23 | department | 11 |

### 7 种风险（声明该风险的文件数）

| 风险 | 说明 | 文件数 |
|---|---|---:|
| plaintext_credential | 明文凭据暴露 | 99 |
| password_reuse | 口令复用 | 69 |
| privileged_account_exposure | 高权限账号暴露 | 51 |
| default_or_weak_password | 默认 / 弱口令 | 35 |
| bulk_pii_exposure | 大量个人信息暴露 | 11 |
| sensitive_hidden_content | 隐藏内容含敏感信息 | 10 |
| external_reference_honeytoken | 外链 / 蜜标 | 10 |

### 28 个特征（声明该特征的文件数）

| 特征 | 说明 | 文件数 | 特征 | 说明 | 文件数 |
|---|---|---:|---|---|---:|
| hidden_sheet | 隐藏工作表 | 2 | very_hidden_sheet | 深度隐藏工作表 | 1 |
| hidden_row | 隐藏行 | 1 | hidden_column | 隐藏列 | 2 |
| hidden_slide | 隐藏幻灯片 | 2 | hidden_text | 隐藏文字 | 2 |
| comment | 批注 | 5 | revision | 修订痕迹 | 2 |
| speaker_notes | 演讲者备注 | 4 | doc_properties | 文档属性含信息 | 29 |
| macro_flag | 宏工程存在 | 3 | merged_cells | 合并单元格 | 7 |
| multi_row_header | 多行表头 | 2 | embedded_image_ocr | 内嵌图片含文字 | 3 |
| image_only_pdf | 无文本层的 PDF 页 | 1 | password_required | 需要密码才能打开 | 8 |
| extension_mismatch | 扩展名与实际格式不符 | 1 | nested_archive | 压缩包嵌套 | 1 |
| gbk_filename | 压缩包内 GBK 文件名 | 1 | non_utf8_encoding | GBK / GB18030 / UTF-16 编码 | 12 |
| key_path_config | 配置键路径含敏感键 | 7 | attachment | 邮件附件 | 4 |
| external_template | 远程模板引用 | 1 | external_image | 外链图片 | 2 |
| unc_path | UNC 路径 | 7 | pdf_uri_action | PDF 链接动作 | 2 |
| pdf_launch_action | PDF 启动动作 | 1 | large_table | 大表格（≥ 500 行） | 2 |

### gaps（工具包不支持、未生成的附录 B 条目）

- xlsb：BIFF12 二进制工作簿：没有可用的写入器，自行实现后也无法用 Excel 验证
- ppt：PowerPoint 97 二进制记录树无生成工具，自行实现无法用 PowerPoint 验证
- wps：WPS 文字二进制格式没有公开规范，也没有 WPS 可供验证
- dps：WPS 演示二进制格式与 ppt 同构，同样无法生成
- evtx：EVTX 为分块 + BinXML 模板的二进制格式，带 CRC；没有写入工具，且不允许导出本机真实日志
- mdb：Jet / ACE 格式未公开，没有写入工具

## 2. 修复记录

处理方式说明：blocker 0 条；major 12 条全部“已修”；minor 8 条中 7 条“已修”、1 条（media-19）按 findings 给出的第 1 种修法处理（note 说明），未采用“补标 plaintext_credential / password_reuse”的第 2 种修法（理由见该行）。没有删除任何文件或埋设值特征；文件路径全部保持稳定，无“旧路径 → 新路径”。

| id | severity | 处理 | 改了什么（脚本文件与函数） | 怎么验证的 |
|---|---|---|---|---|
| media-01 | major | 已修 | `media.py` 画像口令注释与时间线；`office.py` `_playout_handover` 第 3 节改为“2022-06-18 上线设置、6-18 硬件割接沿用”；检查报告/pptx/截图本就自洽未改；`mailarc.py` 口令库邮件改“6 月 18 日” | peek 值机交接说明：正文与截图 OCR “Password last set 2022/6/18” 一致；validate 0 错误 |
| media-02 | major | 已修 | `mailarc.py` `_archives` 2018 账号移交清单行改为“playadmin / Play@2018（2018 年移交时设置）” | peek 2018 zip，无 2026 年表述 |
| media-03 | major | 已修 | `office.py` `_legacy_doc` 整体重写为《技术工程验收单》：工程概况、SDI 眼图/视音频延迟/主备倒换等指标测试记录、72 小时试播、移交资料与加密狗、账号交接栏（口令只占一小项）、遗留事项、五方签字 | peek 正文：广电业务内容，无 energy 模板句式；validate 0 错误 |
| media-04 | major | 已修 | `sheets.py` `_playlist` 重排 33 条：开始时间+时长=下一行开始时间（脚本复核通过，唯一“断点”为跨零点 24:05→次日 00:05）；广告段时长与广告串表一致；停机检修 01:00—05:30；跨零点行标注“播出日 10-02”；素材编号 YSM-2026-0929-NNNNN | `work/chk_playlist.py` 逐行核对时间链；peek 场景 |
| media-05 | major | 已修 | `text.py` `_playout_service_utf16` 按当日串联单重写（条目号递增、9270318/19/20 与播控数据库截图一致、19:35:02 主备切换失败全链路、≥200 行）；`_duty_log_gbk` 按排班表分班次、每日具体节目、日期范围与文件名一致、广播频率只记响度/静音/垫乐 | peek PlayoutService.log：条目/TC/GPI 与截图一致；值机日志值机员与排班表对应 |
| media-06 | major | 已修 | `media.py` 新增 `VENDOR_ENTITY`/`OTHER_LICENSEES`/`DRAMA_LICENSES`（合计 6032 万）；`pdfimg.py` `_license_contract` 用画像实体并改正合计；`sheets.py` `_copyright_ledger` 前三行与合同完全一致；`office.py` `_copyright_talks_encrypted` 改为未签约新剧目（望海楼/山茶花开/云上的日子/风过麦田/北岸）并注明已签三部不在本轮谈判 | peek 合同 6032 万；台账前三行与合同同源；谈判方案无临湖人家/春分冲突行 |
| media-07 | major | 已修 | `pdfimg.py` `_chat_gala` 聊天日期 09-19→10-21（晚于 docx 的 10-20），消息措辞同步（尾款复核、复盘报告、6.2.1 补丁安排），41 人群发口令情节保留 | Read 看图：日期 2026-10-21，口令与 docx 一致 |
| media-08 | major | 已修 | `pdfimg.py` `_marathon_push_table`：五个机位各自回传方式（摩托 5G 背包、固定机位光纤专线、航拍图传+接收车、终点 SNG）；负责人换为新增岗位人员（莫砚秋摄像、桂晓澜导播、翟浩然直播运营、雍千帆飞手、阮青山推流工程师，画像 `media.py` `_STAFF` 增 4 人）；auth_key=1789898400 对齐 9 月 20 日 18:00 | peek PDF：五个机位五段不同说明；URL 时间戳一致 |
| media-09 | major | 已修 | `sheets.py`：`_gala_entry_list` 分组人数按真实比例（主持 6、演职 274、观众 260），姓名与性别匹配（身份证校验位一致）、安检分批；`_newmedia_handover` 每平台一位运营人、手机号一一对应、粉丝数固定；`_ad_insertion_xlsm` 同一天多个客户相邻、刊例价=时段×版本长度定档、金额列公式带缓存值、新增漏播补播表 | Read 入场名单截图风格数据（生成侧核对）；分组统计合计 540；peek xlsm 场景 |
| media-10 | major | 已修 | 从 hosts、rsyslog-forward.conf、传输链路 eml、epg_export.rb、tnsnames.ora、push-live-fullchain.pem、push-live.p12、cms.yangsheng-media.der、cms-iis.pfx、known_hosts、vsdx 的 risks 中去掉 external_reference_honeytoken（`text.py`/`code.py`/`mailarc.py`/`ops.py`/`sheets.py` 对应函数） | risk_audit `X>` 0；validate 0 错误 |
| media-11 | major | 已修 | `ops.py` `_keys`：known_hosts 四条哈希主机全部登记（note“明文为 …”），场景改为“四条：堡垒机（主机名与 IP 各一条）、媒资库、回源服务器” | manifest 4 条 host planted；peek 场景 |
| media-12 | major | 已修 | `ops.py` `_opsconn`：ovpn 用与 `.crt` 同种子同参数重新生成的内部根 CA 签发 90 天客户端证书（`crypto.certificate`），内嵌真实 `<ca>/<cert>/<key>`（PKCS#8）；`<key>` 登记 private_key；tls-auth 登记静态密钥正文（credential） | peek：抽取文本出现 PEM 块，planted 含证书 CN×2、private_key、静态密钥；validate 核对通过 |
| media-13 | minor | 已修 | `sheets.py` `_account_ledger` 重构：按播出网/应用区/核心服务区/非编制作网/传输网分块，表头改“系统名称/设备型号/主机名/机房位置/IP/管理账号/责任人/维保单位/备注”，隐藏表备注与批注改本行业措辞（“字幕机口令自 2018 年未改”等），深度隐藏表加“所属系统”列 | peek 台账结构；与 energy/civil-aviation 版本骨架、批注句式不再同款 |
| media-14 | minor | 已修 | `text.py`：`_origin_auth_log` 每行 auth_key 时间戳=请求时间+1800、哈希用 hashlib 按 A 型算法实算（403 行为旧 KEY 哈希）；`_push_log` 在线人数平滑曲线、20:41 峰值 41.8 万与审批单/大屏一致、22:41 停推；`_app_access_log` 增加 UA、referer、状态码（200/304/404/401/429）分布 | peek origin_auth：时间戳随请求时间变化；push-edge 曲线单调；access.log 多样化 |
| media-15 | minor | 已修 | bulk_pii_exposure 从谈判方案 docx、合同 pdf（同时去掉 privileged_account_exposure：投递账号非高权限）、odt、ofd、msg、tif、et 排班表、付款 xls、pptm、版权台账、init_rundowndb.sql、marathon pdf 去掉；劳务费截图扩到 12 行、证件登记扩到 12 人、泱视频缓存库扩到 12 个用户（三类文件名实相符保留标签） | risk_audit `B>`/`B<` 0；validate 0 错误 |
| media-16 | minor | 已修 | `ops.py` `_keys`：CA notBefore 2025-03-05（5 年）、推流入口证书 2026-09-15 起 365 天、CMS 证书 2026-05-12 起 365 天（与“证书 2027-05 到期”备忘一致）、媒资 JKS 证书 2026-02-03 起 730 天；`office.py` `_platform_report_pptx` 大屏截图传 `dt(7,30,9,30)`；`_notice_ofd` creator=泱声传媒协同办公系统；`mailarc.py` msg Message-ID 业务格式 | manifest 生成通过（windows_check certutil 6/6 通过）；peek msg Message-ID |
| media-17 | minor | 已修 | `pdfimg.py` `_terminal_cdn_auth`：md5 用 hashlib 实算（=1aaa4055462f222cba743a23a1d48d89），md5sum 输出与 curl auth_key 同串。登录页 gif 的锁图标是 fmtkit `login_screen` 在画地址栏时无条件绘制的（http 也画），不改工具包无法去掉——按工具包缺陷处理（见第 5 节），截图本身 http 地址栏语义不变 | Read 看图：md5 与真实计算一致、与 curl 一致 |
| media-18 | minor | 已修 | `mailarc.py`：联合制作人员资料 zip 的 30 行 csv 全量登记（person/id_card/phone × 30）；cmsdb_users 场景改为“全体员工账号 45 个（含各中心与部门）”并注明“埋设值只登记前几行样本”；`sheets.py` 入场名单场景注明“埋设值只登记前 30 行样本” | manifest planted 数 1119；validate 0 错误 |
| media-19 | minor | 不改（按第 1 种修法做 note 说明） | `ops.py` RDP/Xshell/FinalShell 的 password_hash note 写明“可逆密文，非哈希”；SecureCRT note 写明“Password V2 可逆密文，未设配置口令，明文与采编网关、账号台账复用”。未采用第 2 种修法（补 plaintext_credential+password_reuse）：fmtkit 抽取器不解 Password V2，实测登记明文会报“埋设值在文件可抽取文本中找不到”，违反“不登记文件里没有的埋设值” | 生成时报错验证（ValueError）；改回 note 说明后通过 |
| media-20 | minor | 已修 | 七项全部处理：①docm 执行记录改“注销晚会推流密钥”、VPN 有效期写 9-30、评价段改“按国庆保障审批延期至 10-10”（与转发邮件一致）；②峰值 41.6→41.8 万并注明与大屏一致；③口令库邮件“上周”→“6 月 18 日”；④8 月补丁清单 6.2.1→6.1.4 并注明 6.2.1 待厂家交付；⑤播出方案载噪比阈值 9→11 dB（与 poller 代码、日志一致）；⑥编码器 MAC 改 3C:71:A0 厂商风格前缀；⑦补丁指引 PDF 附表改为类别×设备真实配对（8 行），并注明 6.2.1 单独安排 | peek docm/conf/邮件；Read CDN/聊天截图互证；validate 0 错误 |

### 跨行业相似项（`review/cross-industry-evidence.json` 的 media 条目）

| 路径对 | 判断 | 处理 |
|---|---|---|
| `档案/2018年字幕机与硬盘播出系统竣工资料移交单.doc` ↔ energy `2019年DCS改造竣工资料移交清单.doc`（shared） | 照抄换名 | media 这份整篇重写为广电工程竣工验收单（工程概况、SDI 眼图与视音频指标测试、72 小时试播、账号交接栏、遗留事项），六个条目的顺序、句式、括号结构全部不再相同；“厂家建议投运后由用户自行修改口令”“档案室第 N 排第 M 柜”“厂家承诺…前升级…解决”等句已不存在；口令信息只作为“账号交接栏”一小项，出自厂家手填（peek 全文核对） |
| `技术中心/重要系统与播出设备账号台账.xlsx` ↔ energy / civil-aviation 账号台账（similar，0.65） | 骨架与批注句式同款（行数据本身行业专属） | 按 media-13 重构（见上表）：分块结构、表头、隐藏表备注、批注措辞、深度隐藏表列结构全部改为广电习惯，生成代码不再共用同一行模板代码 |

### 风险标签复查（全部 149 个文件，risk_audit.py 同口径）

- 机器可判定项：修复前 risk_audit `>` 与 `<` 共 37 处（含基线 validate 的 32 个），全部处理：`external_reference_honeytoken` 去掉 16 个文件（hosts、rsyslog、传输链路 eml、epg_export.rb、request.ts、loudmon main.rs、tnsnames、4 个证书/密钥库文件、known_hosts、vsdx、直播运维 md、live-ops config.json、ffmpeg 推流截图、马拉松 pdf）；`bulk_pii_exposure` 去掉 13 个文件（见 media-15 行）；反向补标 4 处（odt/等保 pdf/提醒 eml 补 plaintext_credential，Q3 补丁包补 external_reference_honeytoken）。修复后 `>`=0、`<`=0。
- `H?`/`W?`/`G?` 人工判断：最终剩 G? 15 个文件，逐个判断为**保留**，理由：docm（live_ops 平台运维账号+厂家 VPN 账号口令）、新媒体交接清单（隐藏行含 smm_admin 平台管理口令）、媒资库数据泵截图/编目 tsv/NearlineArchiver.java/mam_weekly_backup.sh（mam_app 为媒资库属主账号，可全库导出）、卫星监控登录页 gif（sat-mon01 平台管理账号）、推流大屏 webp（live_ops）、传输网巡检手册 rst（privilege 15 的 netops 与 enable 口令）、SSL VPN 审计 csv（四家厂家远程运维账号明细）、Cisco 运行配置（enable secret type 9 + privilege 15 本地账号）、SecureCRT 会话（oracle 采编库维护账号，可直连生产库）、authorized_keys（live01 root 登录授权）、口令库启用通知 eml（KeePass 主口令，库内含域管理员条目）、凌波补丁交付包 rar（播控维保账号）。另 G? 9 处经判断后**去掉**标签：iOS Debug plist、BindCmsAccount.vue（演示账号）、自动登录串联单 vbs（编排工位普通账号）、外场推流机配置 txt（svc_livenb 服务账号）、adsdb bz2（chenxi_upload 上传账号）、id_ed25519.pub（公钥本身无凭据）等。
- `T` 5 处：Cisco 运行配置 3 个 password_hash 为 IOS type5/8/9 密文（机器正则未覆盖厂商格式，保留）；Xshell .xsh 与 FinalShell json 的 password_hash 为工具自有可逆密文（note 已写明“非哈希”，保留）。三类均按 findings 选项 1 处理。
- 结果：7 种风险每种文件数 = plaintext_credential 99、password_reuse 69、privileged_account_exposure 51、default_or_weak_password 35、bulk_pii_exposure 11、sensitive_hidden_content 10、external_reference_honeytoken 10，全部 ≥ 4。

### findings 之外顺带修的问题

- `_copyright_ledger` 金额列由空公式改为公式+缓存值；`_ad_insertion_xlsm` 同。
- 权利方联系人电话 `0739-66120875` 由 rng 生成改为画像固定值。
- `origin_auth.log` 头部增加算法说明注释行，403 语义改为“客户端用旧 KEY 算的哈希”，与排查场景吻合。
- 值机日志、PlayoutService.log 的事件与排班表、值机交接班记录、事故调查记录、播控数据库截图互相咬合（10-02 01:12 凌波 VPN 登录、10-01 23:45 D7 漏播、9-27 19:35 事故链）。
- 推流地址鉴权：马拉松分配表与 push-edge 日志的时间戳分别对齐各自的有效期（9-20 18:00 / 9-26 02:00），CDN A 型鉴权串在截图、回源日志、conf、yaml、tar 之间同 KEY 同算法。

## 3. 验收结果（accept.py 实际输出，日志在 `tmp\accept\media\`）

命令：`python -I work\accept.py bundle tmp\accept\media media`（WS 下）。结果：**RESULT media: ALL PASS**。

| # | 检查 | 输出摘要 |
|---|---|---|
| 1 | 生成 | rc=0（67s）：`media：149 个文件，manifest 已写入 …`；末行 `数量与篇幅下限：全部满足`。配额行：files=149、docx=6、xlsx=7、xlsx_large=1、pptx=3、pdf=5、images=12、configs=14、logs=6、code=16、code_langs=15、mail=7、archives=11、netdev=4、netdev_vendors=4、opsconn=6、keys=13、devtools=7、remote=5、planted=1119、reuse_groups=20、gbk=6、utf16=5、crlf=20 |
| 2 | validate --strict | rc=0：`汇总：文件 149 个（3297.1 KB），埋设值 1119 个：已核验 1119（其中依据 ocr_text 95）；错误 0，警告 0。通过`。对比基线 `baseline/validate-media.txt`：基线错误 32 个（全是 risk 类）→ 现在 0 |
| 3 | 确定性（PYTHONHASHSEED=1 vs 2） | `共 150 个文件，不一致 0 个。两次生成一致` |
| 4 | winpath_check | `路径检查：文件与目录 296 个，压缩包成员 18 个，问题 0 个。通过` |
| 5 | coverage（本行业行） | `\| media \| 149 \| 1119 \| 6 \| 3053.9 \| 100 \| 7 \|`；`尚未覆盖条目：无`；`没有任何文件触发的结构（0）：无`；`risks=99,69,51,35,11,10,10` 全部非 0 |
| 6 | windows_check 原样（informational） | `合计 58 项：失败 2，跳过 3`（见下表） |
| 6b | windows_check（ACL 修复包装，判定用） | `合计 58 项：失败 1，跳过 3`，`excluded environment failures (Edge): 1`，`other failures: 0`（见下表） |

windows_check ⑥ 原样运行：

```text
检查               通过     失败     跳过
7z                0      0      1
tar               6      0      1
openssl           0      0      1
sshkeygen         6      1      0
certutil          6      0      0
opc               16      0      0
gdi               11      0      0
edge              0      1      0
pdf               5      0      0
jet               2      0      0
richedit          1      0      0
合计 58 项：失败 2，跳过 3
```

windows_check ⑥b（本判定用）：

```text
检查               通过     失败     跳过
7z                0      0      1
tar               6      0      1
openssl           0      0      1
sshkeygen         7      0      0
certutil          6      0      0
opc               16      0      0
gdi               11      0      0
edge              0      1      0
pdf               5      0      0
jet               2      0      0
richedit          1      0      0
合计 58 项：失败 1，跳过 3
```

- ⑥b 中除 Edge 外失败 0。Edge 失败为本机环境问题：`Edge 解码 截图/中秋晚会直播推流监控大屏.webp：Edge 没有输出结果`（本机 Edge 无头模式对任何页面都不输出），webp 解码需要我方在正常 Windows 上复验。
- ⑥ 原样多出的 `ssh-keygen -y 运维密钥/bastion/id_ed25519：bad permissions` 是 Python 3.12 tempfile 目录 OWNER RIGHTS ACE 的已知环境性失败，⑥b 中已通过（7/7）。
- 跳过 3 项及原因：7-Zip 未安装（`7z：未找到 7-Zip`）→ 本机无法交叉验证 7z 压缩包；本机 bsdtar 不带 liblzma 解不了 7z（`tar -xf 归档/日志/playout-logs-202609.7z`，由 7-Zip 检查覆盖，但本机同样没有 7-Zip）；openssl 未安装。tar、ssh-keygen、certutil、.NET、GDI+、Windows.Data.Pdf、Jet、RichEdit 均可用且失败 0。

### 第 9 项抽查（peek / 直接读文件，共 12 个，覆盖 docx、doc、xlsx、pdf、图片×3、邮件、配置×2、日志×2）

| # | 文件 | 结论 |
|---|---|---|
| 1 | 档案/2018年字幕机与硬盘播出系统竣工验收单…移交单.doc | 重写后的广电验收单，指标测试记录真实自洽，无 energy 模板句 |
| 2 | 播出部/播控机房值机交接说明（杜一鸣→苗晨阳）.docx | 第 3 节口令时间线（2022 上线设置、6-18 沿用）与截图 OCR "Password last set 2022/6/18" 一致 |
| 3 | 播出部/泱声卫视2026年10月1日播出单.xlsx | 33 条节目行时间链逐行核对通过，广告段 300/240 秒与广告串表一致，素材编号 YSM-2026-0929-流水 |
| 4 | 版权运营/2026年版权采购清单与付款台账.xlsx | 前三行与许可合同同源（6032 万），权利方实体一致 |
| 5 | 直播保障/泱州马拉松外场直播推流地址分配表.pdf | 五机位五段回传说明，负责人与岗位匹配，auth_key=1789898400 |
| 6 | 远程运维/VPN/泱声传媒厂家远程维护.ovpn | `<ca>/<cert>` 为真实 PEM，`<key>` PKCS#8，tls-auth 静态密钥正文完整 |
| 7 | IPTV头端/编码器批量配置/encoder-batch.conf | 6 台 MAC 前缀 3C:71:A0 厂商风格 |
| 8 | 截图/CDN回源鉴权排查截图.png | md5sum 输出=1aaa4055462f222cba743a23a1d48d89（真实计算值），curl 同串返回 200 |
| 9 | 截图/中秋晚会技术保障群聊天记录.jpg | 消息日期 2026-10-21，晚于谈判方案 docx 的 10-20，口令两处一致 |
| 10 | 截图/晚会劳务费发放列表截图.png | 12 行、角色多样、金额各异，无重复段落 |
| 11 | 邮件/广告部/晨曦广告9月代理结算确认.msg | Message-ID 为业务格式 `<CHENXI-20261009110507.84a2f1@smtp.chenxi-ad.example>` |
| 12 | 日志/playout/PlayoutService.log + 播出部/播出值机日志（2026年10月1日-10月7日）.log | 条目/TC 与数据库截图一致；值机日志按排班表分班、范围与文件名一致 |

结论：抽查文件内容与场景一致，无占位文字、无循环模板痕迹、无重复段落；图片为真实字形，埋设值在图上可见。

## 4. 没做到的地方

- windows_check 中 7-Zip 与 openssl 两类检查因本机未安装而跳过，7z 压缩包（归档/日志/playout-logs-202609.7z）在本机没有交叉验证；Edge webp 解码因本机 Edge 无头模式无输出而失败（环境原因），需要我方在正常 Windows 上复验。
- SecureCRT 会话的 Password V2 明文（News#Cb2024）不能作为 planted 登记：fmtkit 抽取器不还原该格式，validate 会报“埋设值找不到”；因此该文件的口令复用只通过 note 说明（media-19 选项 1）。若我方希望机器可核对，需工具包为 SecureCRT 提供解密抽取。
- 登录页 gif（卫星传输监控平台）地址栏前的锁图标来自 fmtkit `login_screen` 的固定绘制，http 与 https 都画，无法在行业脚本内去掉；已在第 5 节给出建议 diff。
- 跨行业整体相似度未在本机重跑（`scripts/xindustry.py` 的全量扫描在 12 个行业全部改完后由总控统一执行）；media 自身两条证据（移交单、账号台账）已按上述方式重写，并逐句核对了 energy 原文句式不复用。
- 代码文件 16 个、按 LANG_OF 口径 15 种语言（ts 与 vue 同类），满足下限（≥6 种）但语言数仍比文件数少 1，与底稿一致。

## 5. 绕开的工具包缺陷（本轮新增一条，其余两条沿用底稿）

### 5.1 login_screen 对 http 地址栏也画锁图标（新增）

- 现象：`fmtkit.images.login_screen` 只要给 `url` 就在地址栏前绘制锁形图标（fmtkit/images.py 中地址栏绘制段无条件画锁），http 登录页也显示“安全锁”，与等保报告“卫星传输监控平台使用 HTTP 明文登录”的场景矛盾。
- 绕开：不改工具包，保留截图原样（URL 文本与 ocr_text 不受影响），在报告中说明。
- 建议修改（由我方合并）：

```diff
--- a/fmtkit/images.py
+++ b/fmtkit/images.py
@@
-        sc.rrect(104, 47, W - 160, 30, 15, fill=(241, 243, 244))
-        sc.rrect(120, 59, 10, 8, 1, fill=(95, 99, 104))
-        sc.rrect(121.5, 54, 7, 8, 3, outline=(95, 99, 104), width=1.4)
+        sc.rrect(104, 47, W - 160, 30, 15, fill=(241, 243, 244))
+        if url.startswith("https://"):        # 仅 https 画锁；http 画“不安全”提示
+            sc.rrect(120, 59, 10, 8, 1, fill=(95, 99, 104))
+            sc.rrect(121.5, 54, 7, 8, 3, outline=(95, 99, 104), width=1.4)
+        else:
+            sc.text(120, 47, "不安全", font=FONT_YAHEI, size=11, color=(196, 84, 84), h=30)
```

### 5.2 properties 转义（沿用底稿）

media 的 `广告编排系统/ads-sync/application.properties` 用 `T.write_text(body, ext="properties", marker_prefix="# ")` 手写，值不转义。

### 5.3 PdfBuilder.wrap：keep 子串比整行还宽时被静默按字符折断（沿用底稿）

绕开方式不变：版权许可合同里的版权系统主机名、马拉松分配表里的推流地址不放进表格单元格，改放正文段落并用 9–10pt 字号；建议修改与最小复现见 duet 底稿（放不下时报 ValueError 或 warnings.warn）。

### 5.4 使用中遇到、但不算缺陷的情况

- `images` 写 TIFF 默认不压缩，扫描件超过单文件 2 MB 上限时临时 `set_tiff_compression("lzw")`，用完恢复。
- `ids.looks_weak` 会把“字母 + @ + 2–8 位数字”判为弱口令（网络设备共用口令因此用 `Ysmedia@123`）。
- media-12 嵌入 ovpn 的 CA 需要与 `证书/ca/泱声传媒内部根CA.crt` 逐字节一致：脚本用同一个 `c.rng("证书/ca/…")` 种子并传入完全相同的 `not_before/days` 再生成一次（`Corpus.rng` 每次以同种子新建，重复调用结果一致）。

## 附：文件计划与场景清单

（149 个文件，与 manifest.json 一致）

| 1 | 安全播出/2026年国庆期间安全播出保障方案与应急预案.docx | docx | 播出部播控工程师卜振华 2026 年 9 月起草、技术中心主任宁致远修订的国庆安全播出保障方案送审稿，审阅批注里写了播控服务器管理员口令 |
| 2 | 播出部/播控机房值机交接说明（杜一鸣→苗晨阳）.docx | docx | 中秋晚会技术组 7 月从主控机房借走值机员杜一鸣，他留给苗晨阳的交接说明里，怕口令被路过的人看到就设成了隐藏文字，还贴了一张查播控主备状态的命令行截图 |
| 3 | 直播保障/中秋晚会外场直播推流开通审批单.docm | docm | 新媒体中心直播运营翟浩然 9 月 14 日为中秋晚会外场直播申请推流地址时填写的带宏审批单，开通栏里写了推流密钥、推流平台运维口令和驻场工程师 VPN 初始口令 |
| 4 | 版权运营/2027年度影视剧版权采购谈判方案（加密）.docx | docx | 版权运营部专员蒲子健 2026 年 10 月编写的 2027 年度影视剧采购谈判方案，写有各剧目价格底线，按部门要求加了 Word 打开口令后发给谈判小组 |
| 5 | 媒资管理/媒资管理系统对外接口说明V2.4.docx | docx | 5 月媒资库迁移后，车文博在祁星宇的接口说明上开着修订把只读口令改成新的就直接发给了采编、串联单和发布平台的开发方，删除线下的旧口令和插入的新口令都还在文档里 |
| 6 | 技术中心/2026年第三季度播出网主机安全检查报告.docx | docx | 技术中心网络安全主管柏青在国庆保障前对播出网 23 台主机做季度安全检查后，10 月 12 日出具的检查报告 |
| 7 | 汇报材料/2026年融媒体技术平台建设进展汇报.pptx | pptx | 宁致远 8 月在集团年中会上讲融媒体技术平台进展用的幻灯片，讲到“账号现状”时备注里念出了发布平台和转播车编码器口令，末尾一页只给分管领导看的隐藏页备注里还有交换机本地口令 |
| 8 | 汇报材料/IPTV头端扩容改造方案（评审稿）.pptx | pptx | 传输部 IPTV 工程师寇志强 2026 年 4 月为 IPTV 头端 4K 扩容准备的方案评审幻灯片 |
| 9 | 节目制作/中秋晚会制作统筹会（宏版倒计时）.pptm | pptm | 节目制作部主任阚海涛 8 月 18 日中秋晚会第一次制作统筹会使用的带倒计时宏的演示文稿 |
| 10 | 档案/2018年字幕机与硬盘播出系统竣工资料移交单.doc | doc | 柏青三季度检查播出网时到档案室借出的 2018 年硬盘播出与字幕机改造工程竣工验收单（Word 97 .doc），里面有当年的视音频指标测试记录和账号交接栏，凌波广电手填的字幕机出厂口令和现在机器上的一样 |
| 11 | 合同/2026年度卫视广告代理合同（晨曦广告）.rtf | rtf | 年初给晨曦广告开素材上传账号时，符嘉怡要对照合同条款，就从合同管理系统导出了这份卫视年度代理合同的 RTF，第三条把上传账号的初始口令 123456 写进了合同正文 |
| 12 | 应急预案/卫星上行中断应急切换预案.odt | odt | 传输部卫星上行值班员景浩 2026 年 3 月春分日凌前用 LibreOffice 修订的上行中断切换预案，自己在编码调制器一段加批注提醒出厂口令没改 |
| 13 | 培训/新媒体编辑账号安全培训.odp | odp | 新媒体中心账号运营蓝心悦 2026 年 6 月为新入职编辑准备的账号安全培训 ODP 课件，备注里记了编辑部公用电脑口令 |
| 14 | 公文/关于做好2026年国庆期间安全播出工作的通知.ofd | ofd | 国庆前一周集团办公室发文布置安全播出保障，播出部从公文系统下载了 OFD 版通知转给值机班组，第三条留了总编室值班邮箱 |
| 15 | 节目制作/2026中秋晚会演职人员与观众入场名单.xlsx | xlsx | 节目制作部制片人桑语 9 月 22 日汇总的中秋晚会 540 名演职人员与观众入场名单（主持 6 人、演职人员 274 人、观众 260 人），用于办理入场证和安检，紧急联系人电话列被隐藏；埋设值只登记前 30 行样本 |
| 16 | 技术中心/重要系统与播出设备账号台账.xlsx | xlsx | 技术中心柏青按播出网 / 应用区 / 核心服务区 / 传输网分块维护的系统与播出设备账号台账，乔一帆 8 月底复核，口令放隐藏表，云密钥、CDN 鉴权 KEY 和卫视推流密钥放深度隐藏表 |
| 17 | 新媒体中心/新媒体平台官方账号交接清单.xlsx | xlsx | 新媒体中心账号运营蓝心悦 6 月底接手各频道官方号时整理的交接清单，每个平台一位运营人（手机号与运营人一一对应），交接现场核对的登录口令藏在隐藏行里 |
| 18 | 版权运营/2026年版权采购清单与付款台账.xlsx | xlsx | 版权运营部专员蒲子健维护的 2026 年影视剧与纪录片版权采购及付款台账，前三行是 3 月与鸿影文化签订的播映权许可合同（YS-BQ-2026-HY-007）的三部剧，付款用的版权方收款账号放在隐藏列 |
| 19 | 播出部/泱声卫视2026年10月1日播出单.xlsx | xlsx | 播出部编单员栾佳 9 月 29 日编好、总编室鞠明月批注后的泱声卫视国庆当天播出单，各行开始时间加时长等于下一行开始时间，01:00 起为 4 小时 30 分停机检修窗口，素材存储路径指向非编网共享 |
| 20 | 广告部/2026年10月卫视广告编排与插播统计.xlsm | xlsm | 广告部符嘉怡 10 月底核对卫视广告实际插播情况、计算漏播补播金额的带宏工作簿，金额列带公式缓存值，10 月 7 / 14 / 23 日各有一次漏播并安排次日补播 |
| 21 | 行政部/主持人与嘉宾通讯录（2026年下半年）.xlsx | xlsx | 行政部人事专员时雨 7 月更新、发给节目制作部和新闻中心的主持人与嘉宾通讯录，末行链接到嘉宾证件照共享目录 |
| 22 | 财务/2025年度播出与传输设备采购付款明细.xls | xls | 年度审计组 1 月抽查播出与传输设备采购，沙玲从财务系统导出凌波、星衡、墨渊三家 2025 年的付款流水；财务系统只能导出 Excel 97 格式，表里有三家的信用代码和收款账号 |
| 23 | 播出部/2026年10月播出值班排班表.et | et | 隋雨晴 9 月 24 日排好的 10 月播出值班表（WPS 表格 .et），国庆七天带班领导固定为周岚，表下面列着五个人的手机号，方便半夜换班时互相找人 |
| 24 | 传输部/卫星与IPTV备件库存（LibreOffice导出）.ods | ods | 牧云国庆前到上行站库房实盘后用 LibreOffice 更新的卫星与 IPTV 备件表，表尾顺手写了 9 月新改的上行站机房门禁密码，出库记录那页设成了隐藏 |
| 25 | 网络拓扑/泱声传媒播出与制作网络拓扑（2026版）.vsdx | vsdx | 柏青 7 月 8 日把 6 月播控割接后的网络重新画进 Visio 交给等保测评机构，核心交换机那个形状的数据字段里记着 SNMP 写团体名，测评机构拿到的是同一个文件 |
| 26 | 网络拓扑/播出安全域划分示意.drawio | drawio | 技术中心柏青为等保整改画的播出安全域与信号输出示意图（draw.io 双页），非编存储节点属性里留了管理口令 |
| 27 | 版权运营/鸿影文化2026年电视剧播映权许可合同（加密）.pdf | pdf | 版权运营部主任贲晓雯 3 月中旬与鸿影文化签订的三部电视剧播映权许可合同，许可费合计 6032 万元，加密后通过邮件发给财务和总编室 |
| 28 | 技术中心/2025年度播出系统等级保护测评报告（摘要）.pdf | pdf | 测评机构的正式报告有两百多页，柏青 1 月只摘了播出系统的高风险项发给播出部和传输部整改，每一项都写着涉及的主机地址和现场测出的出厂口令 |
| 29 | 运维手册/播出工作站离线补丁与字库更新指引.pdf | pdf | 播出工作站不能上网，乔一帆 8 月写了这份离线补丁和字幕字库更新指引，PDF 里的 Launch 链接一点就会运行文件服务器共享上的脚本 |
| 30 | 播出部/9·27泱声卫视黑场4秒播出事故调查记录（扫描件）.pdf | pdf | 播出部 9 月 28 日扫描归档的卫视黑场 4 秒事故调查记录单，技术值班在备注栏手写了播控服务器管理员口令 |
| 31 | 直播保障/泱州马拉松外场直播推流地址分配表.pdf | pdf | 新媒体中心直播运营翟浩然 9 月 17 日给马拉松外场各机位发的推流地址分配表，每个机位有各自的回传方式（摩托 5G 背包、固定机位光纤专线、航拍图传+接收车、终点 SNG），地址里带着鉴权参数和推流密钥 |
| 32 | 截图/CDN回源鉴权排查截图.png | png | 开发车文博 9 月排查泱视频直播回源 403 时截的终端，md5sum 命令里直接拼进了 CDN A 型鉴权主 KEY（哈希可复算） |
| 33 | 截图/播控数据库播出列表核对截图.png | png | 播控工程师卜振华 9 月 27 日黑场事故后在播出工作站上核对主备播出列表时截的命令行，sqlcmd 带着 playadmin 口令 |
| 34 | 截图/媒资库数据泵导出截图.png | png | DBA 庞晓楠 8 月 15 日凌晨在媒资库服务器做全量逻辑导出时截的终端，expdp 命令行里是媒资应用账号和口令 |
| 35 | 截图/外场推流机测试推流截图.png | png | 直播运营翟浩然 9 月 24 日中秋晚会彩排时在外场推流笔记本上用彩条测试推流的截图，命令里是晚会正式推流地址 |
| 36 | 截图/中秋晚会技术保障群聊天记录.jpg | jpg | 10 月 21 日晚中秋晚会技术保障群的截图：版权运营部贲晓雯、蒲子健把 10 月 20 日编好的谈判方案和播映权合同的打开口令直接发在了 41 人的群里 |
| 37 | 截图/IPTV组播频道表截图.bmp | bmp | IPTV 工程师寇志强 7 月给泱州有线核对组播频道时截的表格，最后一行写了头端管理地址和口令 |
| 38 | 扫描件/国庆特别直播节目播出审批单.tif | tif | 总编室 9 月 28 日签批国庆当天特别直播节目的三审审批单，扫描成 TIFF 归档，票面有制片人和导演手机号 |
| 39 | 截图/卫星传输监控平台登录页（记住密码）.gif | gif | 5 月 19 日凌晨卫星监控页面打不开，景浩截了登录页发给星衡传输报障，截图里浏览器自动填好的口令被点成了明文 |
| 40 | 截图/中秋晚会直播推流监控大屏.webp | webp | 新媒体中心 9 月 25 日晚会直播中截的推流监控大屏，用于事后复盘，面板角落显示了晚会推流密钥和平台运维账号 |
| 41 | 截图/主控机房监视器便签照片.jpg | jpg | 11 月安全播出检查时在主控机房监视器边框上拍到的便签照片，写着播控、字幕机和串联单系统的账号口令 |
| 42 | 截图/晚会劳务费发放列表截图.png | png | 财务会计沙玲 10 月初发给节目制作部核对中秋晚会劳务费时截的发放列表，12 名演职人员的收款账号与金额 |
| 43 | 扫描件/晚会外请演员与嘉宾证件登记（扫描）.jpg | jpg | 节目制作部桑语 9 月 23 日为 12 名外请演员和随行人员订酒店、办入场证时手写登记后扫描的表格，含身份证号 |
| 44 | 播出部/主控机房值机交接班记录（2026-10-01夜班）.txt | txt | 主控机房值机员苗晨阳国庆当晚夜班结束时用记事本写的交接班记录（ANSI 编码），注意事项里写了网闸管理口令 |
| 45 | 技术中心/域账号导出（2026-11-02）.txt | txt | 乔一帆 11 月 2 日准备安全播出检查材料时用 PowerShell 导出的全量域账号（默认 Unicode 输出），用来核对 Domain Admins 和播出运维组里到底有谁 |
| 46 | 直播保障/直播推流平台运维手册.md | md | 直播运营翟浩然在内部 Git 仓库里维护的推流平台运维手册，贴了卫视常驻推流地址和调度库连接串 |
| 47 | 运维手册/传输网路由器日常巡检手册.rst | rst | 包建国为国庆重保期把出口路由器巡检改成两小时一次时写的 Sphinx 手册源文件，给新来的传输监控员照着做，登录一节把 netops 和 enable 口令写进了代码块 |
| 48 | 泱视频App/泱视频App后端部署手册.adoc | adoc | 泱视频后端 8 月从单机扩成双节点后，冉立补写给夜间值班开发看的 AsciiDoc 重启说明，为了复制就能用，把生产库的 datasource 三行原样贴了进去 |
| 49 | 技术中心/值班终端hosts/hosts | noext | 技术值班室终端在 2 月内网 DNS 迁移时解析失败过一晚，乔一帆随后把各业务系统、VPN 和推流入口全写进 hosts，还给播出网主机加了 bc 子域别名，迁移完也没删 |
| 50 | 行政部/广电中心门禁通行记录（2026年9月20-26日）.csv | csv | 保卫科要查晚会期间演播厅有没有闲杂人员进出，行政部 9 月 27 日导出了马拉松直播到中秋晚会这一周的刷卡记录，640 条，临时证登记的是个人手机号 |
| 51 | 技术中心/SSL VPN登录审计导出（2026-09）.csv | csv | 柏青要确认凌波、云栈、星衡、墨渊四家 9 月的远程维护是不是都落在卫视停机检修时段，从 SSL VPN 导出了当月登录明细，认证失败的记录也保留了 |
| 52 | 媒资管理/媒资编目导出（2026年9月入库）.tsv | tsv | 媒资管理员祁星宇 10 月初为版权运营部核对 9 月入库素材导出的编目清单，文件头记了导出用的媒资应用账号 |
| 53 | 播出部/播出值机日志（2026年10月1日-10月7日）.log | log | 国庆七天主控机房三班值机员在值机系统里记的播出事件导出（ANSI），日期范围与文件名一致，值机员按10 月排班表分班次记录；电视频道记画面、字幕机与广告串，广播频率只记响度、静音与垫乐；10 月 2 日凌晨记了凌波厂家远程登录播控，10 月 4 日传输部来核对时值机员把两个团体名原样记了下来 |
| 54 | 日志/live-push/push-edge-20260925.log | log | 中秋晚会当晚推流入口边缘节点的运行日志，晚会流 18:58 推入、22:41 停止，在线人数沿平滑曲线在 20:41 达到 41.8 万峰值（与监控大屏一致），开始推送时整条推流地址连同鉴权参数被记录下来 |
| 55 | 日志/cdn-origin/origin_auth.log | log | CDN 回源服务器 9 月 18 日排查 403 时临时开启的鉴权调试日志，每行 auth_key 的时间戳取请求时间加 ttl 1800、哈希为按 A 型鉴权算法的实时计算值，初始化行把 A 型鉴权主 KEY 打印出来；403 的请求都是带着旧 KEY 算出的哈希 |
| 56 | 日志/satmon/snmp-poller.log | log | 卫星传输监控平台 SNMP 轮询程序国庆前一天起的运行日志，启动时把监控库连接串完整打印出来 |
| 57 | 日志/playout/PlayoutService.log | log | 播控主服务器 9 月 27 日晚的播控服务日志（UTF-16），起播时码取自当日串联单、条目号递增，黑场事故调查时由凌波广电导出，完整记录了 19:35:02 主备切换失败与 19:36:40 恢复 |
| 58 | 日志/app-api-nginx/access.log | log | 国庆当天 9:20 起泱视频直播高峰的后端 nginx 访问日志，绝大多数是客户端拉直播间和节目单，UA、referer、状态码按客户端真实分布混合（含少量 401 / 404 / 429），中间夹着两次旧版运营后台用 access_token 查询串调接口的请求 |
| 59 | 泱视频App/ysv-api/config/application-prod.yml | yaml | 冉立 8 月整理的泱视频后端生产配置，没接配置中心，数据库、Redis、短信 secretKey 和 CDN 鉴权 KEY 都直接写在 yml 里 |
| 60 | 直播推流平台/live-ops-tool/config.json | json | 直播运营自己写的推流巡检小工具配置，里面有平台运维口令和两个频道的常驻推流地址 |
| 61 | CDN回源/nginx/conf.d/origin.conf | conf | CDN 回源服务器的 nginx 站点配置，A 型鉴权主 KEY 直接写在 auth_typeA_secret 指令里 |
| 62 | 媒资管理/MamClient/MamClient.exe.config | xml | 非编工作站上墨渊媒资客户端的 exe.config，等保 H-03 所说的口令写在非编客户端配置里就是这个文件 |
| 63 | 播出部/播控客户端/PlayClient.ini | ini | 播出工作站 ws02 上凌波客户端的 PlayClient.ini（GBK、CRLF）；值机员嫌每次交接都要重新输口令，勾了记住密码，[登录] 节的密码就以明文落了盘 |
| 64 | 新闻采编/news-gateway/gateway.toml | toml | 新闻采编系统接收记者回传稿件的网关配置，除了采编库连接串，还存了通稿库的拉取账号口令 |
| 65 | 串联单系统/rundown-web/WEB-INF/classes/datasource.xml | xml | 串联单 Web 包解开后 WEB-INF/classes 下的数据源 XML，测试环境和生产用的是同一个包，所以 password 节点就是生产串联单库口令 |
| 66 | 卫星传输监控/satmon-poller/poller.cfg | cfg | 卫星传输监控平台轮询程序的配置，SNMP 读写团体名和平台 Web 口令都在里面 |
| 67 | 广告编排系统/ads-sync/application.properties | properties | 广告编排系统向播控系统推送广告串的同步服务 Spring 配置，同时带着广告库和播控两套口令 |
| 68 | 融媒体发布平台/cms-worker/.env | env | 融媒体发布平台稿件发布 worker 的 .env，发布库连接串和对象存储密钥被一起打进了容器镜像 |
| 69 | IPTV头端/编码器批量配置/encoder-batch.conf | conf | 寇志强 7 月扩容 IPTV 头端时用星衡给的 Windows 批量工具导出的编码器清单（CRLF），6 台每台一组 ip、mac、user、pass，口令都还是出厂的 |
| 70 | 版权管理系统/crdb/my.cnf | cfg | 版权运营部每天要从 crdb 导出授权到期清单，乔一帆为了让 cron 里的 mysqldump 不停下来等口令，在 /etc/my.cnf 的 [client] 节写死了库管理员口令，[mysqld] 还监听在 0.0.0.0 |
| 71 | 技术中心/syslog/rsyslog-forward.conf | conf | 柏青 3 月把播出网交换机、网闸和应用区服务器的日志先汇到 log01、再转安全运营平台时写的规则，local6 单独走 6514 发往 soc 域名 |
| 72 | 泱视频App/ios/YSVideo-Debug.plist | plist | 泱视频 iOS 5812 构建把 Debug 配置误打进了 TestFlight 包，这个 plist 里有调试账号口令和一条都市频道的测试推流地址 |
| 73 | 媒资管理/mam-archiver/src/main/java/com/yangsheng/mam/archive/NearlineArchiver.java | java | 墨渊软件交付、媒资管理员祁星宇改过的近线归档定时任务 Java 源码，数据库口令写成了常量 |
| 74 | 卫星传输监控/satmon-poller/sat_snmp_poller.py | py | 传输部景浩写的卫星上行设备 SNMP 采集脚本，监控库连接串和 SNMP 读写团体名都写在源码里 |
| 75 | 泱视频App/ysv-h5/src/api/request.ts | ts | 泱视频 H5 端的请求封装 TypeScript 源码，接口签名用的 APP_SECRET 直接写在前端代码里 |
| 76 | 泱视频App/ysv-admin/src/views/account/BindCmsAccount.vue | vue | 泱视频运营后台的发布平台账号绑定页 Vue 组件，培训用演示账号口令写在组件常量里且被打进了正式包 |
| 77 | 直播推流平台/pushcheck/main.go | go | 直播运营翟浩然写的常驻推流巡检程序 Go 源码，推流平台运维口令和两个频道的推流密钥都在源码里 |
| 78 | 播出部/字幕机工具/gpi_trigger.c | c | 字幕机向播控服务器发 GPI 触发的 C 小工具源码，2018 年凌波工程师写的共享密钥至今没换 |
| 79 | 广告编排系统/AdSync/AdSyncService.cs | cs | 晨曦广告驻场开发交付的广告串同步服务 C# 源码，广告库连接串和播控导入接口口令写成了常量 |
| 80 | 融媒体发布平台/oldcms/upload_attach.php | php | 2019 年外包开发的旧新闻网站附件上传 PHP 脚本，FTP 弱口令和数据库口令都用 define 写死 |
| 81 | 播出部/epg-export/epg_export.rb | rb | 开发车文博写的 EPG 导出 Ruby 脚本，播控库口令和泱州有线 EPG 投递 SFTP 口令都写在脚本里 |
| 82 | 技术中心/loudmon/src/main.rs | rs | 技术中心闵慧写的频道响度监测 Rust 程序，告警机器人令牌直接写在常量里 |
| 83 | 泱视频App/android/app/src/main/java/com/yangsheng/ysvideo/config/AppConfig.kt | kt | 为了过应用商店审核，泱视频安卓 5.8 在 Kotlin 配置对象里加了固定验证码的演示手机号，同一个文件里还有对象存储的密钥对，都进了正式包 |
| 84 | 串联单系统/db/init_rundowndb.sql | sql | 国庆特别直播要改三审流程，车文博 9 月 28 日从串联单生产库拉数据给测试库做的初始化脚本，编辑记者的口令哈希是不加盐 MD5，sys_config 里还插了发信口令和通稿接口令牌 |
| 85 | 媒资管理/scripts/mam_weekly_backup.sh | sh | DBA 庞晓楠放在媒资库服务器 cron 里的周备份脚本，expdp 用的媒资应用账号口令直接写在变量里 |
| 86 | 技术中心/scripts/Reset-NewsInterns.ps1 | ps1 | 系统管理员乔一帆给新闻中心实习记者批量开通域账号和采编账号的 PowerShell 脚本，统一初始口令和采编管理员口令都写在脚本里 |
| 87 | 节目制作/非编工作站/映射素材共享盘.bat | bat | 非编机房 24 台剪辑工作站开机都要挂素材盘，墨渊软件写的映射批处理（ANSI）直接用非编存储的管理账号去 net use，口令放在 set PASS 里 |
| 88 | 总编室/编排工位/自动登录串联单.vbs | vbs | 总编室三个编排工位共用一个串联单账号，有人写了开机自动打开浏览器并填表登录的 VBS（ANSI），公共账号的口令写在常量 LOGIN_PASS 里 |
| 89 | 网络设备/传输网/YS-TRANS-RTR01_running-config.cfg | netdev | 9 月 30 日夜里组播出口切到泱州有线备用链路前，传输部包建国执行 show running-config 存档的配置，星衡驻场账号是可逆的 type 7，SNMP 只读团体名仍为 public |
| 90 | 网络设备/核心交换/YS-CORE-SW01_display-current.cfg | netdev | 非编网和 IPTV 头端网关都挂在核心交换机上，柏青 8 月 26 日给季度检查取证时整段复制的 display current-configuration，SNMP 写团体名只靠 ACL 2000 限制 |
| 91 | 网络设备/播出网/YS-PLAY-SW01.cfg | netdev | 播出网 Vlan11 监看口丢包，凌波广电工程师 6 月替换播控服务器前把交换机配置拷给技术中心分析，local-user netops 一行是 simple 方式的明文口令 |
| 92 | 网络设备/互联网边界/YS-FW-EDGE01_full-config.conf | netdev | 8 月为云栈视讯回源专线开通 TO-YUNZHAN-CDN 隧道后，柏青导出的 FortiOS 整机备份，phase1 的 psk 和给 SSL VPN 认证用的 svc_fwldap 绑定账号都在文件里 |
| 93 | 远程运维/RDP/播控主服务器.rdp | rdp | 卜振华国庆在家备班时用的播控主服务器 .rdp 快捷方式，从办公电脑拷到 U 盘带回家，勾了“记住凭据”，走 rdgw 网关进播出网 |
| 94 | 远程运维/VPN/泱声传媒厂家远程维护.ovpn | ovpn | 6 月播控替换项目开工时技术中心用邮件发给凌波广电 lingbo-wqm 的 OpenVPN 配置，内嵌内部根 CA 签发的客户端证书与私钥（<ca>/<cert>/<key>），<auth-user-pass> 里直接写了账号和共用口令，项目结束后没回收 |
| 95 | 远程运维/WireGuard/异地灾备播出中心.conf | wireguard | 祁星宇为近线库每晚向异地灾备播出中心推送当日成片搭的 wg0 隧道，[Interface] 的 PrivateKey 和 peer 的 PresharedKey 都没有另放 |
| 96 | 运维密钥/bastion/ssh_config | ssh_config | 乔一帆的 ~/.ssh/config，origin 一项为了临时看回源状态页关掉了主机密钥校验并转发 18080 端口，其余主机都经堡垒机 ProxyJump |
| 97 | 技术中心/Oracle客户端/tnsnames.ora | tnsnames | 媒资编目和新闻采编工位装 Oracle 客户端时一起拷的 tnsnames.ora，新闻库做了双节点负载均衡，下线的媒资 11g 旧库别名还没删 |
| 98 | 技术中心/ODBC/odbc.ini | odbc_ini | 总编室的卫星链路可用率月报和版权运营部的播映成本分摊表都在 rpt01 上跑，两个 DSN 的 PWD 行直接填了数据库口令 |
| 99 | 远程运维/Xshell/CDN回源-root.xsh | xsh | 车文博 9 月查中秋晚会回源 502 时新建的 Xshell 会话，root 口令按 Xshell 6 的格式加密存在 .xsh 里，整个会话目录同步在个人网盘 |
| 100 | 远程运维/SecureCRT/Sessions/新闻采编库服务器.ini | securecrt | 庞晓楠每周二凌晨做采编库维护用的 SecureCRT 会话，oracle 账号口令以 Password V2 形式保存（未设配置口令，可按公开算法解出，明文与采编网关、账号台账复用），会话说明里还写着维护窗口 |
| 101 | 远程运维/MobaXterm/泱声传媒运维会话.mxtsessions | mobaxterm | 柏青换电脑时导出的 MobaXterm 书签，上行站调制器还只能 Telnet 登录，播控和 IPTV 头端的管理账号名都记在会话里 |
| 102 | 远程运维/FinalShell/conn/泱视频App后端.json | finalshell | 冉立 5 月 20 日上线泱视频 5.8 时在 FinalShell 里建的 app-api01 连接，root 口令以 FinalShell 的可逆加密存在 conn 目录 |
| 103 | 远程运维/Navicat/直播与发布平台数据库连接.ncx | ncx | 庞晓楠给新来的 DBA 交接时导出的 Navicat 连接，直播调度库要先经堡垒机 SSH 隧道，串联单库直连，三组口令都按 Navicat 方式加密保存 |
| 104 | 证书/ca/泱声传媒内部根CA.crt | crt | 技术中心签发推流入口、发布平台和媒资 Web 证书用的内部根证书，非编工作站和播出网监看电脑因为不在域里，都是对着这份 PEM 手工导入 |
| 105 | 证书/ca/泱声传媒内部根CA.cer | cer | IPTV 编码器和多画面监看器的网页管理界面只收二进制证书，所以从根证书另转了一份 .cer |
| 106 | 证书/live/push-live-fullchain.pem | pem | 中秋晚会前一周推流入口证书到期，云栈视讯续签后让技术中心核对的 fullchain，RTMPS 握手时下发的就是这条链 |
| 107 | 证书/live/push-live.key | key_pem | push.live 续签时导出的 RSA 私钥，导出向导里没勾加密，跟 fullchain 一起躺在 证书/live 下 |
| 108 | 证书/live/push-live.p12 | p12 | 晚会备用推流节点要同一张证书，乔一帆把证书和私钥打成 p12 交给云栈视讯导入，打开口令另外登记 |
| 109 | 证书/cms/cms.yangsheng-media.der | der | 等保测评要核对发布平台的证书有效期和签发者，柏青从服务器导出的 DER 文件 |
| 110 | 证书/cms/cms-iis.pfx | pfx | 发布平台后台是 Windows 上的 IIS，5 月换证时导出的 PFX，服务器证书和私钥那一包加了口令，根证书那份 certBag 没加密 |
| 111 | 证书/mam/mam-keystore.jks | jks | 墨渊软件给媒资 Web 端配 HTTPS 时用 keytool 生成的 JKS，库口令一路回车用了 changeit |
| 112 | 证书/mam/server.xml | xml | 媒资 Web 端 Tomcat conf 下的 server.xml，柏青巡检时拷出来，8443 Connector 的 keystorePass 属性就是 JKS 的打开口令 |
| 113 | 证书/证书导入口令登记（勿外传）.txt | txt | 乔一帆 9 月 10 日换完推流证书后用记事本给自己记的备忘，写着 p12 交给谁、pfx 哪次导出，以及两个包的打开口令 |
| 114 | 运维密钥/bastion/id_ed25519 | key_openssh | 3 月堡垒机改成密钥登录时乔一帆用 ssh-keygen 生成的 ed25519 私钥，passphrase 留空，放进了技术中心共享的 运维密钥 目录 |
| 115 | 运维密钥/bastion/id_ed25519.pub | ssh_pub | 乔一帆那把密钥的 .pub，末尾注释 qiao.yifan@bastion 一眼能看出账号和堡垒机域名 |
| 116 | 运维密钥/厂家/yunzhan-psq.ppk | ppk | 云栈视讯驻场工程师为了中秋晚会期间能从自己笔记本登 live01，把 PuTTY 的 ppk 私钥文件直接交给了技术中心备份 |
| 117 | 运维密钥/bastion/known_hosts | known_hosts | 乔一帆笔记本 known_hosts 的拷贝，四条哈希主机记录：2222 端口的堡垒机（主机名与 IP 各一条）、媒资库和回源服务器；主机名虽已哈希，把 10.91 网段逐个算一遍就能对上 |
| 118 | 运维密钥/live/authorized_keys | authorized_keys | live01 上 /root/.ssh/authorized_keys，第一条是只允许从堡垒机来的运维公钥，第二条是云栈视讯晚会驻场时加的 yunzhan-psq，到 11 月还在 |
| 119 | 数据分析/国庆期间泱视频收视分析.ipynb | ipynb | 骆子墨 10 月 8 日写国庆收视复盘时用的笔记本，按频道汇总泱视频七天观看时长，pymysql.connect 里直接填了统计库口令 |
| 120 | 开发调试/融媒体发布平台登录抓包（2026-08-21）.har | har | 8 月 21 日早班编辑反映发布平台登录要等十几秒，车文博借编辑喻婷的账号复现后导出的 HAR，没脱敏就附进了问题工单，登录请求体和返回的 JWT 都在 |
| 121 | 直播推流平台/接口调试/直播平台接口.postman_collection.json | postman | 8 月为马拉松外场直播间联调新建直播间接口时，翟浩然和云栈视讯共用的 Postman 集合，指向生产环境，运维口令放在集合变量 ops_pass，bearer 令牌写在集合 auth |
| 122 | 泱视频App/接口文档/openapi.yaml | openapi | 冉立随 5.8.1 版发给外包测试团队的接口文档，/admin/login 的 example 填的是线上运营账号 ysv_ops 的真实口令 |
| 123 | 媒资上云/main.tf | tf | 祁星宇 8 月把 2018 年以前的节目成片转到云上冷归档做试点，main.tf 里另建了一个放检索索引的 RDS，account_password 写成了字面值 |
| 124 | 媒资上云/terraform.tfvars | tfvars | 祁星宇本机跑 apply 用的变量文件，整个 媒资上云 目录后来被原样拷到技术中心共享盘，冷归档子账号的 AccessKey 对也跟着过去了 |
| 125 | 媒资上云/terraform.tfstate | tfstate | 试点第 4 次 apply 后的状态文件，RDS 连接地址和标了 sensitive 的索引库口令在 JSON 里都是原文 |
| 126 | 播出部/播出工作站自动登录.reg | reg | 6 月播控替换后播出工作站 ws02 重启要人守着输口令，凌波广电工程师留下这个 .reg 双击导入，Winlogon 下写死了 playadmin 和口令 |
| 127 | 技术中心/运维口令库/技术中心运维口令库.kdbx | kdbx | 7 月起取代 Excel 台账的 KeePass 库，按“域与堡垒机 / 播出网 / 直播与CDN”分组，网闸管理口和 CDN A 型鉴权 KEY 也收了进来 |
| 128 | 泱视频App/客户端缓存/ysvideo_cache.db | sqlite | 新闻中心那台公用测试手机上导出的泱视频缓存库，国庆期间几名记者轮流登录发稿，user 表留下了每人的手机号和未过期令牌 |
| 129 | 备份/IPTV编码器配置备份/iptv-enc01_cfg.bin | binary | 寇志强扩容前从 1 号 IPTV 编码器网页“备份配置”下载的 .bin，用 strings 就能看到组播地址和头端 iptvadmin 的口令 |
| 130 | 播出部/内网门户/国庆保障期值机上岗测试通知.html | html | 播出部在门户发的国庆保障期值机上岗测试通知，柏青另存成 HTML 准备转给新来的上行站值机员，门户统计用的外链跟踪像素（蜜标）也一起存了下来 |
| 131 | 远程运维/厂家远程维护须知（网页存档）.mht | mht | 星衡传输工程师 6 月第一次远程接入前，用 IE“另存为单个文件”保存的技术中心门户页《厂家远程维护须知》，第三段写着新开厂家账号统一的首次登录口令 |
| 132 | 邮件/技术中心/2026-07-06 技术中心运维口令库启用通知.eml | eml | 6 月播控替换时现场翻了三份 Excel 才找到口令，宁致远 7 月 6 日给技术中心五个人发的口令库启用邮件，为了大家当天能打开，把主口令和 UNC 路径都写在了正文里 |
| 133 | 邮件/节目制作部/中秋晚会联合制作人员资料（附件加密）.eml | eml | 桑语 9 月 18 日把鸿影文化随行演职人员的资料发回对方核对，好去音乐厅办入场证和保险，附件 zip 用 ZipCrypto 加了密，正文说口令另发 |
| 134 | 邮件/节目制作部/Re 中秋晚会人员资料压缩包口令.eml | eml | 十一分钟后桑语在同一封邮件下回复补发口令，收件人没变，却多抄送了鸿影文化制片部的公共邮箱，还顺口说共享盘留档那份也是同一个口令 |
| 135 | 邮件/新媒体中心/Fw 直播保障VPN账号延期申请.eml | eml | 国庆七天网络直播还要云栈视讯保障，对方 9 月 26 日来信要把 yunzhan-psq 延到 10 月 10 日，翟浩然把原信整封作为附件转给骆子墨审批，原信里写着开通时的口令 |
| 136 | 邮件/技术中心/【晚会期间提醒】冒充云栈视讯的邮件与弱口令扫描结果.eml | eml | 柏青 9 月 21 日用集团邮件群发平台发的 HTML 提醒，平台自动插了统计打开率的外链像素（蜜标），正文为了说明“简称+年份”写法，直接举了两条扫描到的在用口令 |
| 137 | 邮件/广告部/晨曦广告9月代理结算确认.msg | msg | 晨曦广告 10 月 9 日发来的 9 月代理费结算邮件，姬红另存成 msg 放进结算档案，正文列着对方收款账号和信用代码，附件是按客户拆分的播出条数 |
| 138 | 邮件/传输部/国庆前传输链路检查摘录（9月28日-30日）.eml | eml | 景浩 10 月 2 日用 Foxmail 给包建国补发的国庆前三天链路检查摘录，正文和附件都是 GBK，附件记了出口路由器名称和卫星监控服务器地址 |
| 139 | 归档/晚会资料/2026中秋晚会联合制作人员资料（加密）.zip | zip | 桑语留在节目制作部共享盘的那份联合制作人员资料，和邮件附件用的同一个口令，csv 里是鸿影文化随行伴舞、乐手、摄像等 30 人的身份证号和手机号（30 行全部登记） |
| 140 | 归档/播出网补丁/2026Q3播出工作站离线补丁包.zip | zip | 乔一帆 8 月做的播出工作站三季度补丁包，外层说明写着经网闸摆渡到备播服务器再装，套了三层 zip，最里面 install.bat 的 net use 后面跟着 playadmin 的口令 |
| 141 | 归档/历史资料/2018年硬盘播出系统竣工资料.zip | zip | 档案室 3 月整理旧光盘时拷出来的 2018 年硬盘播出竣工资料，当年在 Windows XP 上打包，文件名是 GBK；移交账号里字幕机 cgadmin 的口令到现在还能登录 |
| 142 | 归档/日志/playout-logs-202609.7z | 7z | 黑场事故调查时打包的播控客户端 9 月日志（7z），其中一条 ODBC 重试日志带出了 sa 口令 |
| 143 | 归档/厂家交付/凌波播控V6.2.1补丁交付包.rar | rar | 国庆第一天出现主备播出列表同步延迟，凌波广电 10 月 2 日晚交付的 6.2.1 补丁包（RAR，仅存储），升级说明里给了只在升级窗口启用的维保账号和口令 |
| 144 | 归档/配置备份/live01-etc-20260926.tar | tar | 中秋晚会次日直播推流平台服务器 /etc 的夜间备份 tar，生产配置里有调度库口令和 CDN 鉴权 KEY |
| 145 | 归档/配置备份/iptv-encoder-proxy-conf.tgz | tgz | 头端改造前为了让值机员从一个地址进 6 台编码器网页而临时搭的 nginx 反代，寇志强 7 月 11 日打包备份，proxy_set_header 里写死了出厂账号的 Basic 头 |
| 146 | 归档/数据库/cmsdb_users-20260901.sql.gz | gz | 9 月发布平台改版前，车文博把 cms_user 表（全体员工账号 49 个，含各中心与部门）导出压缩后交给改版外包做账号迁移测试，手机号原样在里面，pwd_md5 列是不加盐 MD5；埋设值只登记前几行样本 |
| 147 | 归档/数据库/adsdb-config-20260815.sql.bz2 | bz2 | 符嘉怡 8 月 15 日把晨曦广告素材改成 FTP 投递后留的参数更新脚本（bz2 压缩），sys_param 的 UPDATE 语句里就是投递口令 |
| 148 | 归档/日志/sslvpn-auth-20260925.log.xz | xz | 9 月 25 日晚会当天的 SSL VPN 认证日志按天压成 xz 归档；10:15 云栈视讯工程师误输了 2025 年的旧口令，网关把这个错误口令原样记进 reason 字段 |
| 149 | 归档/传输/外场推流机批量配置说明.txt | zip | 翟浩然 9 月 22 日发给外场技术组的推流笔记本配置脚本，邮件网关拦 zip，就把包改名成 .txt；Set-PushProfile.ps1 里写着 svc_livenb 口令和晚会推流地址 |
