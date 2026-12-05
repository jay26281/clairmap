# internet（互联网）测试语料报告

生成脚本：`testdata/generators/internet.py`（单位画像与主流程）+ `testdata/generators/internet/`（_util 与 office、sheets、pdfimg、text、code、ops、mailarc 七个模块）+ 共享工具 `testdata/generators/_lib/`（未改动）。内容按 README 第 6 节 internet 画像单独编写，围绕 K8s 与容器、CI/CD、配置中心、用户中心与风控、推荐与数仓、云账号与对象存储、灰度发布、On-call 展开。本报告为修复轮报告：在 duet 底稿基础上更新全部数字与命令输出，并新增「修复记录」与「验收结果」两节。

全部内容虚构。单位、人员、合作方、系统名均为编造；域名只用 `*.example`，公网地址只用 192.0.2.0/24、198.51.100.0/24、203.0.113.0/24 与 2001:db8::/48，AWS 密钥只用官方 EXAMPLE 值。

## 0. 单位画像摘要

- 单位：芃屿网络科技有限公司（芃屿科技），本地生活电商与内容社区 App「屿集」的运营方。域名 `pengyu-tech.example`，AD 域 `PENGYU` / `corp.pengyu-tech.example`。生产 K8s 集群 prod-ly1 托管在栈桥云临屿一号机房。
- 部门 9 个：平台研发部、SRE 运维部、安全部、数据部、产品部、客服部、法务部、行政部、风控与支付部。
- 人员 46 名。姓名、拼音账号、部门和岗位是手写的，工号、手机、邮箱、身份证号按固定种子生成；工号按入职批次乱序发放、分机按工位段散布（修复轮调整，不再是等差数列）。
- 业务系统 17 个：用户中心、支付网关、订单服务（16 分库）、推荐服务（Milvus 向量库）、配置中心 pyconf、对象存储（S3 兼容）、日志平台（ES）、监控告警（Prometheus + Grafana）、CI/CD、容器平台（Kubernetes）、数据仓库（ClickHouse + Hive）、App 网关、镜像仓库 Harbor、运维堡垒机、统一认证（SSO / LDAP）、客服工单系统（Windows IIS + SQL Server KefuTicket，修复轮由 MySQL 改正）、风控引擎。
- 网络：10.81.0.0/16 按用途分段（基础设施 .10、交易虚机 .20、推荐与风控 .30、存储 .40、日志监控 .50、K8s 节点 .60、数仓 .70、办公网 .100/22、客服坐席区 .104/24、VPN 池 .200）；容器网段 172.20.0.0/16（Pod /17、Service /20）；IDC 出口 203.0.113.16/28，CDN 与第三方回调 198.51.100.0/26，IPv6 2001:db8:81::/48。网络设备 4 台：Cisco 风格 PY-BR-RT01、FortiGate 风格 PY-FW-IDC01、华为风格 PY-CORE-SW01、H3C 风格 PY-OA-SW03。
- 外部单位 6 家（虚构）：栈桥云（IDC 托管）、羽信通讯（短信通道）、汇岚支付（支付通道与清结算）、衡安信息（渗透测试）、知微客服（外包坐席）、律衡律所（个人信息保护法律顾问）。
- 时间线：2026 年 4—11 月。5 月 12 日 K8s 1.30 升级；6 月 18 日大促；8 月 17 日白帽 l0ng 经 SRC 报告对象存储公开桶 py-app-public（7-29 起公开 19 天、8-14 凌晨被下载、8-17 08:26 改私有）；9 月配置中心迁移、9 月 30 日 SRE 口令库上线；10 月 15 日支付网关 P1 故障（412 笔重复回调，集中 10-15～10-17）；10 月屿集 6.8 灰度；11 月 11 日双十一值守。
- 共用口令：画像里定义了 20 组（LDAP 初始口令、历史 root、Harbor 默认、Redis、外包 VPN、坐席统一口令、网络设备、数仓、MinIO、配置中心等）。生成后统计出 21 个跨 ≥3 种格式的口令复用组。

## 1. 数量统计

文件 149 个，埋设值 1123 个（duet 底稿为 1048 个，修复轮随内容补强增加 75 个）。

### 按格式（format，105 种）

| format | 文件数 | format | 文件数 | format | 文件数 |
|---|---:|---|---:|---|---:|
| log | 6 | rst | 1 | ncx | 1 |
| eml | 6 | adoc | 1 | crt | 1 |
| docx | 5 | tsv | 1 | cer | 1 |
| xlsx | 5 | json | 1 | pem | 1 |
| pdf | 5 | toml | 1 | key_pem | 1 |
| png | 4 | ini | 1 | p12 | 1 |
| yaml | 4 | properties | 1 | der | 1 |
| netdev | 4 | env | 1 | pfx | 1 |
| zip | 4 | plist | 1 | jks | 1 |
| jpg | 3 | java | 1 | key_openssh | 1 |
| xml | 3 | py | 1 | ssh_pub | 1 |
| pptx | 2 | ts | 1 | ppk | 1 |
| txt | 2 | tsx | 1 | known_hosts | 1 |
| noext | 2 | go | 1 | authorized_keys | 1 |
| csv | 2 | c | 1 | ipynb | 1 |
| cfg | 2 | cs | 1 | har | 1 |
| conf | 2 | php | 1 | postman | 1 |
| docm | 1 | rb | 1 | openapi | 1 |
| pptm | 1 | rs | 1 | tf | 1 |
| doc | 1 | kt | 1 | tfvars | 1 |
| rtf | 1 | sql | 1 | tfstate | 1 |
| odt | 1 | sh | 1 | reg | 1 |
| odp | 1 | ps1 | 1 | kdbx | 1 |
| ofd | 1 | bat | 1 | sqlite | 1 |
| xlsm | 1 | vbs | 1 | binary | 1 |
| xls | 1 | rdp | 1 | html | 1 |
| et | 1 | ovpn | 1 | mht | 1 |
| ods | 1 | wireguard | 1 | msg | 1 |
| vsdx | 1 | ssh_config | 1 | 7z | 1 |
| drawio | 1 | tnsnames | 1 | rar | 1 |
| bmp | 1 | odbc_ini | 1 | tar | 1 |
| tif | 1 | xsh | 1 | tgz | 1 |
| gif | 1 | securecrt | 1 | gz | 1 |
| webp | 1 | mobaxterm | 1 | bz2 | 1 |
| md | 1 | finalshell | 1 | xz | 1 |

### 埋设值按实体类型（22 种全部覆盖）

| 实体类型 | 个数 | 实体类型 | 个数 |
|---|---:|---|---:|
| person | 199 | phone | 176 |
| credential | 167 | account | 107 |
| ip | 93 | email | 67 |
| id_card | 59 | host | 58 |
| url | 35 | password_hash | 26 |
| department | 21 | bank_card | 21 |
| business_system | 18 | organization | 15 |
| cidr | 13 | access_key | 11 |
| domain | 9 | connection_string | 8 |
| mac | 6 | uscc | 5 |
| certificate | 5 | private_key | 4 |

### 7 种风险（声明该风险的文件数，7 种全部非 0）

| 风险 | 说明 | 文件数 |
|---|---|---:|
| plaintext_credential | 明文凭据暴露 | 104 |
| password_reuse | 口令复用 | 75 |
| privileged_account_exposure | 高权限账号暴露 | 52 |
| default_or_weak_password | 默认 / 弱口令 | 31 |
| bulk_pii_exposure | 大量个人信息暴露 | 19 |
| external_reference_honeytoken | 外链 / 蜜标 | 11 |
| sensitive_hidden_content | 隐藏内容含敏感信息 | 10 |

### 28 个特征（声明该特征的文件数，28 个全部覆盖）

| 特征 | 说明 | 文件数 | 特征 | 说明 | 文件数 |
|---|---|---:|---|---|---:|
| doc_properties | 文档属性含信息 | 29 | non_utf8_encoding | GBK / GB18030 / UTF-16 编码 | 12 |
| key_path_config | 配置键路径含敏感键 | 9 | unc_path | UNC 路径 | 8 |
| password_required | 需要密码才能打开 | 8 | merged_cells | 合并单元格 | 6 |
| comment | 批注 | 4 | speaker_notes | 演讲者备注 | 4 |
| attachment | 邮件附件 | 4 | embedded_image_ocr | 内嵌图片含文字 | 3 |
| macro_flag | 宏工程存在 | 3 | revision | 修订痕迹 | 2 |
| hidden_text | 隐藏文字 | 2 | hidden_slide | 隐藏幻灯片 | 2 |
| large_table | 大表格（≥ 500 行） | 2 | hidden_column | 隐藏列 | 2 |
| hidden_sheet | 隐藏工作表 | 2 | pdf_uri_action | PDF 链接动作 | 2 |
| external_image | 外链图片 | 2 | external_template | 远程模板引用 | 1 |
| multi_row_header | 多行表头 | 1 | very_hidden_sheet | 深度隐藏工作表 | 1 |
| hidden_row | 隐藏行 | 1 | pdf_launch_action | PDF 启动动作 | 1 |
| image_only_pdf | 无文本层的 PDF 页 | 1 | nested_archive | 压缩包嵌套 | 1 |
| gbk_filename | 压缩包内 GBK 文件名 | 1 | extension_mismatch | 扩展名与实际格式不符 | 1 |

### gaps（工具包不支持、未生成的附录 B 条目）

- xlsb：BIFF12 二进制工作簿：没有可用的写入器，自行实现后也无法用 Excel 验证
- ppt：PowerPoint 97 二进制记录树无生成工具，自行实现无法用 PowerPoint 验证
- wps：WPS 文字二进制格式没有公开规范，也没有 WPS 可供验证
- dps：WPS 演示二进制格式与 ppt 同构，同样无法生成
- evtx：EVTX 为分块 + BinXML 模板的二进制格式，带 CRC；没有写入工具，且不允许导出本机真实日志
- mdb：Jet / ACE 格式未公开，没有写入工具

## 2. 验收结果（需求 §7 第 1–6 项，accept.py 于 2026-11-30 在 Windows 10 / Python 3.12.10 实跑）

命令：`python -I work\accept.py bundle tmp\accept\internet internet`（未用任何宽松参数）。日志在 `tmp\accept\internet\`。

| 检查 | 结果 |
|---|---|
| ① 生成（PYTHONHASHSEED=1） | 退出码 0；末行「数量与篇幅下限：全部满足」；files=149，planted=1123，reuse_groups=21 |
| ② validate --strict | `汇总：文件 149 个（3522.6 KB），埋设值 1123 个：已核验 1123（其中依据 ocr_text 82）；错误 0，警告 0。通过`。与基线 `baseline/validate-internet.txt`（33 个错误，全是 risk 类）对比：33 → 0 |
| ③ 确定性（PYTHONHASHSEED=1 vs 2） | `共 150 个文件，不一致 0 个。两次生成一致` |
| ④ winpath_check | `路径检查：文件与目录 318 个，压缩包成员 25 个，问题 0 个。通过` |
| ⑤ coverage | 本行业行 `\| internet \| 149 \| 1123 \| 6 \| 3283.2 \| 100 \| 7 \|`；「支持但未覆盖」为 0；「没有任何文件触发的结构（0）」：无；risks=104,75,52,31,19,10,11 全部非 0 |
| ⑥ windows_check（原样） | `合计 55 项：失败 2，跳过 3`（见下表；2 个失败均为本机环境性失败） |
| ⑥b windows_check（wc_run.py 恢复临时目录 ACL） | `合计 55 项：失败 1，跳过 3；excluded environment failures (Edge): 1；other failures: 0` |
| 最终 | `RESULT internet: ALL PASS` |

⑥ 原样运行的汇总表：

```text
检查               通过     失败     跳过
7z                0      0      1
tar               6      0      1
openssl           0      0      1
sshkeygen         5      1      0
certutil          6      0      0
opc              15      0      0
gdi              10      0      0
edge              0      1      0
pdf               5      0      0
jet               2      0      0
richedit          1      0      0
合计 55 项：失败 2，跳过 3
```

⑥b（判定用）汇总表：

```text
检查               通过     失败     跳过
7z                0      0      1
tar               6      0      1
openssl           0      0      1
sshkeygen         6      0      0
certutil          6      0      0
opc              15      0      0
gdi              10      0      0
edge              0      1      0
pdf               5      0      0
jet               2      0      0
richedit          1      0      0
合计 55 项：失败 1，跳过 3
```

跳过项（3 个）与环境性失败说明：
- 跳过 7z：本机未安装 7-Zip；跳过 `tar -xf etcd快照与恢复脚本-20260512.7z`：系统自带 bsdtar 不带 liblzma，解不了 LZMA/LZMA2 的 7z（由 7-Zip 检查覆盖，但本机没有 7-Zip）——即 7z 压缩包在本机没有交叉验证；跳过 openssl：本机未安装 openssl，证书在Windows 上由 certutil（6 项通过）核验。
- ⑥ 里 sshkeygen 的 1 个失败（`ssh-keygen -y … bad permissions`）是 Python 3.12 tempfile 目录带 OWNER RIGHTS ACE、Win32-OpenSSH 拒绝的环境问题；⑥b 经 `wc_run.py` 恢复 ACL 后 sshkeygen 6 项全部通过。
- Edge 对 `截图/双十一零点实时交易大盘.webp` 的解码在本机无法运行（本机 Edge 无头模式对任何页面都不输出，连空白页一样），⑥ 与 ⑥b 各剩这 1 个失败，属环境原因，需要我方在正常 Windows 桌面环境复验；除此之外 ⑥b 失败为 0。tar、ssh-keygen、certutil、.NET（opc）、GDI+（gdi）、Windows.Data.Pdf（pdf）、Jet、RichEdit 在本机全部可用且失败 0。

### 第 9 项抽查（本机人工抽查 14 个文件，六类齐全）

| 文件 | 类别 | 方式与结论 |
|---|---|---|
| SRE/backup-host/etc/my.cnf | 配置 | peek：`[client]` 节 host/port/user/password 齐全（internet-01） |
| 平台研发部/ucenter/deploy/helm/values-prod.yaml | 配置 | peek：env 五个键齐全，tag 2026.08.21-b94d7e2（internet-12） |
| 客服部/坐席工具/SoftPhone/AgentClient.ini | 配置（GBK） | 脚本核：ZW1137 分机 6336、6336@Kf（internet-13） |
| 安全部/漏洞跟踪台账（SRC与内部发现）.xlsx | xlsx | peek：42 行手写业务漏洞（0301 优惠券老后台 8080、0318 SRC 公开桶、0321 order_id 越权…），隐藏行 46-49 对应（internet-04） |
| 风控与支付部/汇岚支付通道对账差异明细（2026年10月）.xlsx | xlsx | 解析：重复回调 10-15/16/17/18 = 26/14/6/2 笔，金额不一致行差额=两边之差（internet-08） |
| 法务部/对象存储公开桶事件法律意见书（加密）.docx | docx（加密） | peek（口令 Lh#Opinion-0819 解密）：事实与邮件/台账一致 + 12 行实名抽样表（internet-03/09） |
| 架构/容器平台K8s 1.30升级方案（v2.3）.docx | docx | core.xml modified=2026-04-23T09:40Z（=17:40+08），不早于批注（internet-12） |
| SRE/手册/大促期间紧急回滚操作指引.pdf | pdf | peek：附表 12 行命名空间/负责人与画像一致，kefu-ticket 已换 data-sync-job（internet-05） |
| 安全部/屿集App后台等保三级测评报告（摘要）.pdf | pdf | peek：层面分布骨架、无「（虚构）」、H-01=ucenter-db01（10.81.40.11）（internet-20/跨行业 shared） |
| 客服部/扫描件/用户账号注销申请书（扫描件）.pdf | 扫描 pdf | peek：scenario 与 ocr 均为打印体、受理坐席 kf0063（internet-13/18） |
| 截图/作战室白板照片（双十一值守）.jpg | 图片 | Read 看图：手写板书、四种笔色、板面噪点与倾斜、下缘笔槽（internet-18） |
| 扫描件/知微客服新坐席保密承诺书签字页（扫描）.jpg | 图片 | Read 看图：11 行名单页 + 知微圆形章、纸纹噪点（internet-09/18） |
| 扫描件/栈桥云机房进出登记表（2026年11月）.tif | 图片 | ocr_text 14 行登记（证件/手机/工牌混排、陪同蒯文博、当周门禁密码）（internet-18）；GDI 解码在 windows_check 10 项通过 |
| 邮件/安全部/Fw SRC-2026-0817 对象存储桶匿名可列目录.eml | 邮件 | peek：佟一帆 8-17 08:26 转发，原件 l0ng 01:12、py-app-public、user_profile_20260812.csv、MinIO root 提示（internet-03） |
另以脚本核验：CI 构建日志（200 行、177 种毫秒、xunit 1 失败白名单）、kube-apiserver 审计日志（/apis/apps/v1 路径、微秒时间戳）、四个业务日志（毫秒/UA/回调 IP 段/waiters/工单号递增）、2019 交付 zip（5 文件）、etcd 7z（restore.sh/README/校验）、harbor 三层嵌套 zip（sync%Img#Sync2026、6.6.x 镜像）、HAR（headers/timings/JWT）、证书链（叶证书 2026-03-11→2027-04-13）、ncx/ipynb（无 lcbnk 遗留）。全部抽查未见占位文字与重复段落；正文中的「TEST SAMPLE - FICTIONAL DATA」为要求的测试标记。

## 3. 修复记录

### 3.1 findings 逐条（blocker 2、major 7、minor 12，共 21 条；全部「已修」，无「不改」）

| id | severity | 处理 | 改了什么（脚本文件与函数） | 怎么验证的 |
|---|---|---|---|---|
| internet-01 | blocker | 已修 | `text.py` `_configs`：my.cnf 三个键移入 `[client]` 节（sections=[client, mysqldump]） | peek 看到 `[client]` 节四行；key_path_config 可用 |
| internet-02 | blocker | 已修 | 21 个误标文件去 external_reference_honeytoken：hosts/Dockerfile/kubeconfig/sip-trunk（text.py）、tnsnames/6 个证书/known_hosts（ops.py，证书 risks=[] 或 password_reuse）、Fw SRC eml/rar（mailarc.py）、rtf（office.py）、漏洞台账/vsdx（sheets.py）、java/ts/go/rb（code.py）；保留 9 个真有外链特征文件的标签 | validate 0 错 0 警；risk_audit 无 external 旗标；external 文件数 31→11 |
| internet-03 | major | 已修 | 统一公开桶事实（桶 py-app-public、白帽 l0ng、SRC-2026-0817、8-17 08:26 改私有、窗口 7-29～8-17 共 19 天、8-14 凌晨下载 192.0.2.77/.81、uc_app@ucenter-db02 导出）：`office.py` `_legal_opinion_encrypted`（重写一、三、五节+附表）、`pdfimg.py` `_src_bounty/_chat_sre/_term_bastion_dump`、`office.py` `_data_grading_odt` 隐藏备注、`office.py` `_oncall_handover`、`code.py` dw_user_daily_sync.py 归档桶注释 | peek 解密意见书与 Fw SRC eml 对表：日期/桶名/编号/昵称一致 |
| internet-04 | major | 已修 | `sheets.py` `_vuln_tracker`：42 行逐条手写（编号/资产/责任人/时间线真实，含与衡安 H-01/M-02/M-03 并轨行），4 行隐藏 POC 行对应 0318/0325/0341/0345；`pdfimg.py` `_src_bounty` 编号 318+k*3 对齐台账、昵称 l0ng | peek 台账主表与隐藏行；奖金 PDF 编号 318/321/324… |
| internet-05 | major | 已修 | `pdfimg.py` `_rollback_guide`：附表 12 行按画像手写（命名空间对应 pool-trade/user/rec，负责人=SYSTEMS owner，kefu-ticket 换成 data-sync-job(prod-infra) 宁思远） | peek 第 2 页表格逐行核对 |
| internet-06 | major | 已修 | `text.py` `_build_agent_log`：按阶段重写（git 检出、NuGet 逐包 restore、msbuild 逐项目、xunit 42 用例含 1 个白名单失败、signtool、WiX 逐文件 harvest、msiexec 冒烟、artifactory 上传），毫秒随机 | 脚本核：200 行、毫秒 177 种取值、各阶段关键词齐备 |
| internet-07 | major | 已修 | `text.py` `_k8s_audit_log`：6 个主体按角色写（SA 只碰本 namespace、prometheus 只读、实习生 403 带 message）、正确的 /apis/apps/v1 路径、真实 UA、微秒随机；泄露记录改 RequestResponse + last-applied-configuration 注解含 stringData | peek 日志行；路径/UA/message 逐条核对 |
| internet-08 | major | 已修 | `sheets.py` `_recon_diff`：重复回调 48 笔样本集中 10-15～10-18（26/14/6/2），金额不一致行 ours≠theirs 且差额=ours-theirs，长/短款零星，表头备注说明 412 笔全量 | 解析 xlsx：类型×日期分布与差额等式全部核对通过 |
| internet-09 | major | 已修 | 双管齐下：意见书附 12 行实名抽样表、成本 xlsm 预算负责人扩到 11 个手机、oncall_rota.rb 11 人、灰度 et 6 联系人、sqlite 12 用户、机房 tif 14 行、承诺书 11 行名单（bulk 保留且为真）；OFD 通知、汇岚协议、汇岚 msg、培训 pptm 去掉 bulk 标签（内容天然不足 10 人份，标注本身错）；对账 xlsx 重写后含 60+ 个 Luhn 银行卡号，bulk 保留成立 | bulk 文件数 24→19；validate 0 错；risk_audit 无 bulk 旗标 |
| internet-10 | minor | 已修 | `sheets.py` `_secret_ledger`：批注 F11→F12（数据仓库行）并同步 planted where；17+17 行上次轮换改乱序真实日期；表尾补「迁移动作」两行（Vault 计划），scenario 同步 | unzip comments1.xml 看到挂 F12 的 default 账号批注 |
| internet-11 | minor | 已修 | `internet.py` `_build_staff`（工号池乱序、分机非线性，8806299 固定卢景行）；`text.py` `_signup_csv_gbk`（加权渠道/日期/状态）；`sheets.py` `_realname_sample`（渠道-设备联动、加权复核人） | SSO 导出工号乱序（PY20568/21061/21322…）实测；validate 通过 |
| internet-12 | minor | 已修 | `office.py` K8s docx dt→4-23 17:40、配置规范 dt→9-05 16:30、审批单 dt→10-14 18:40 且「放宽到 52 小时」改「按 52 小时从严掌握」；`text.py` values tag→2026.08.21-b94d7e2 | unzip core.xml 核三份 modified；docm 正文 10-14 17:55 < modified |
| internet-13 | minor | 已修 | `internet.py` 画像 kefu 改 SQL Server KefuTicket（与 Web.config/odbc.ini/cs 一致）；`text.py` ini 分机 6336/6336@Kf；`pdfimg.py` 注销申请书受理坐席改 kf0063；夜班交接改「重启应用池+切 KF-APP02」 | peek ini/pdf；画像与 Web.config 连接串一致 |
| internet-14 | minor | 已修 | `text.py` sip-trunk.conf 补 `[yuxin-trunk]` 节头，planted where 改 `[yuxin-trunk] secret` | 代码与生成文件核对；key_path_config 生效 |
| internet-15 | minor | 已修 | `ops.py`：ncx 生成后字节替换 lcbnk→luo.shiyu（不改 tools）；ipynb 元数据键改中性名 `py_notebook_meta` | 逐字节 grep 语料：ncx 无 lcbnk 有 luo.shiyu；ipynb 键已换 |
| internet-16 | minor | 已修 | `mailarc.py` sync.sh 口令写法 `sync%%`→`sync%`（smbclient user%password）；镜像版本 order-service:6.8.2 等→6.6.x（与「618 前」场景一致） | 解三层 zip 看 sync.sh 与 images.txt |
| internet-17 | minor | 已修 | `mailarc.py`：2019 zip 补部署手册/接口说明/网络拓扑（共 5 个文件）；etcd 7z 补 restore.sh/README/校验示例，升级窗口改 00:00-04:00 与方案一致；`ops.py` HAR 扩到 8 条请求带 headers/timings（含 401+refresh 链路）；值守须知 html 与 ODT 扩写 | peek 两个压缩包与 HAR |
| internet-18 | minor | 已修 | `pdfimg.py`：注销申请书 scenario 改「打印填写并签字，扫描件为打印体」；承诺书改「承诺人名单页（盖章），签名在原件」+11 行；机房登记表扩到 14 行；白板照片改自绘 Scene（每行偏移/深浅、整体旋转、噪点、边框笔槽），scenario 注明手机拍摄 | Read 看白板/承诺书两张图；tif 看 ocr_text；pdf peek |
| internet-19 | minor | 已修 | `text.py` 四个日志：paygw 毫秒随机+waiters 先升后降；access 6 种 UA、回调行只出 198.51.100.64/29 且 UA=HuilanNotify；login-risk 毫秒随机；kefu 工单号递增 | 脚本核：毫秒 207/214 种取值、UA 6 种、回调 IP 段核对、工单号非递减 |
| internet-20 | minor | 已修 | `pdfimg.py` 等保摘要按等保 2.0 重写：层面分布表、计算环境层面集中高风险、云上资产与容器专项节、中风险按层面编号 N-01～N-12；删正文「（虚构）」；H-01 资产改 ucenter-db01.pengyu-tech.example（10.81.40.11） | peek 与 energy 版逐节对比（见 3.3） |
| internet-21 | minor | 已修 | `text.py` kubeconfig JWT 签名段改 256 字节随机 base64url；`ops.py` 证书有效期分层：根 CA 2024-05-20+3650 天、api 叶 2026-03-12+398、kefu 2026-10-11+398、legacy-admin 2019-05-16+730（已过期，与 2019 外包系统相符） | peek 证书链 notBefore/notAfter 解码；kubeconfig JWT 签名段 342 字符 |

### 3.2 findings 之外顺带修的问题与风险标签复查

风险标签按 testdata/README.md 口径对全部 149 个文件复查（`python -I work\risk_audit.py bundle internet`），两轮结果：`B>`/`B<`/`X>`/`X<`/`P>`/`P<`（声明与内容不符）全部为 0。
- external_reference_honeytoken：31 → 11。去 21 个误标（internet-02，证书/hosts/known_hosts/代码 URL/日志域名类）；保留的 11 个都声明并真有 5 种外链特征之一（external_template/external_image/unc_path/pdf_uri_action/pdf_launch_action）。
- bulk_pii_exposure：24 → 19。去 5 个标注本身错的（OFD、汇岚协议、msg、培训 pptm 及意见书原有少量联系人的写法改为补真实内容）；意见书/成本 xlsm/承诺书/机房 tif 等改为真的含 ≥10 人份；对账 xlsx 重写后含 60+ 个 Luhn 银行卡号故保留。
- privileged_account_exposure：63 → 52。上一棒去掉证书、普通应用账号类 7 个；本轮再去 4 个（my.cnf 的 bak_ucenter 备份账号、SSO 导出的 svc-ldap-bind/svc-kefu-sync 服务账号、VPN 审计 csv 无凭据普通账号、kube 审计日志的 order_rw 应用账号），保留的 52 个均落到 root/admin/elastic/minio-root/sysadmin/netops-RW/画像 SYSTEMS 管理账号或集群级 SA 令牌上。
- risk_audit 机器判不了的 `H?`/`W?`/`G?` 共 25 条（全部是 privileged_account_exposure），逐个人工判断：去 4 留 21。保留的代表性理由：.docker/config.json 的 base64 解码为 admin:Harbor12345；internal-tools.conf 的 basic auth 头解码为 elastic:Es-elastic#2025（超级用户）；kubeconfig 为 kube-system:oncall 长期 SA 令牌（集群凭据）；values-prod.yaml 的 uc_app 为画像 SYSTEMS[ucenter].admin；odt 批注披露 ClickHouse default 空口令账号。
- `T`（埋设值类型与取值形状）5 条，逐个判断为保留：PY-BR-RT01 三条 Cisco type 7 密文（真实算法，审计器不识别该形状）；ucenter-db01-root.xsh 的 Xshell 密文（真实算法）；rec-gpu-node07.json 的 FinalShell 密文（工具包虚构密文，real=False，报告第 4 节注明）。
- risks 留空的文件（反例）不再强凑标签，如证书 pem/cer/der、tnsnames.ora、VPN 审计 csv 等；7 种风险每种 ≥4 个文件的下限由 `_lib/quota.py` 在生成时校验通过。

### 3.2.1 改过路径的文件

- 无。所有文件路径保持稳定（internet-04 的 finding 标题路径 `漏洞跟踪台账（SRE与内部发现）.xlsx` 在复核时已更正为实际路径 `安全部/漏洞跟踪台账（SRC与内部发现）.xlsx`，未发生路径改动）。

### 3.3 跨行业相似项（review/cross-industry-evidence.json → internet，4 条全处理）

| 本行业文件 | 对照 | 判断 | 处理 |
|---|---|---|---|
| 安全部/屿集App后台等保三级测评报告（摘要）.pdf | energy 安全防护/2025年度电力监控系统等保测评报告（摘要）.pdf（shared，同一句「高风险问题 N 项…」） | 照抄换名（骨架与措辞高度一致） | 已重写（internet-20）：改层面分布表 + 按层面编号的中风险 + 云上资产与容器专项节，删「（虚构）」，H-01 资产改 ucenter-db01（10.81.40.11）；与 energy 版（符合性说明 + 汉字数字四列表 + 六节骨架）逐节对比已不同句式 |
| 客服部/远程桌面/KF-APP01工单服务器.rdp | securities 远程运维/RDP/投行底稿服务器.rdp（0.76） | 同一写入器（write_rdp）的标准 Windows .rdp 键列表，仅 full address/username/gateway/DPAPI blob 不同 | 同格式自然相似，不改；两边均已打开对照 |
| 风控与支付部/加密机/hsm-01_config_backup.bin | energy 备份/RTU配置备份/cj-rtu01_cfg.dat（0.71） | 同一 binary_blob 写入器；internet 版字符串区已含 hsm-01/hsm_admin/KEY-CEREMONY=2026-01-15/OPERATOR=che.yutong 等本行业字段 | 工具产物自然相似 + 上一棒已差异化，复核确认，不改 |
| 证书/api-gateway/api.pengyu-tech-fullchain.pem | energy 证书/vpn/vpn-fullchain.pem（0.67） | 同一 cert_chain_pem 写入器的 PEM 结构；internet 版为 Pengyu Internal Root CA G2 + api 域名，叶证书 13 个月有效期 | 同格式自然相似，不改；两边均已打开对照 |

### 3.4 工具包缺陷与绕开

1. **opsfmt 的 WIN_USER_DEFAULT='lcbnk' 露出**（internet-15）：Navicat ncx 的 `SettingsSavePath="C:\Users\lcbnk\..."` 与 ipynb 元数据默认键来自工具包默认 Windows 用户名，与芃屿员工（PENGYU\luo.shiyu）不符。绕开（不改 tools）：`ops.py` 在 ncx 写出后做字节替换 `lcbnk→luo.shiyu`；ipynb 的 planted 键改用中性名 `py_notebook_meta`。建议工具包给 `write_ncx`/`write_notebook` 增加 `win_user` 参数（默认仍为 lcbnk）：
```diff
--- a/fmtkit/opsfmt.py
+++ b/fmtkit/opsfmt.py
@@ def write_ncx(..., win_user: str = WIN_USER_DEFAULT) -> Artifact
-    ... f"C:\\Users\\{WIN_USER_DEFAULT}\\Documents\\Navicat..."
+    ... f"C:\\Users\\{win_user}\\Documents\\Navicat..."
```
2. 上一轮为绕开两处校验误报做的微调（xlsx 通讯录邮箱列提前、办公网交换机管理接口 /24）——工具包本轮已修复表格分隔与点分掩码误报（需求 §3.2），这两处写法无碍内容，未回退。
3. 上一轮报告的 4.2/4.3 两个缺陷（xlsx 平铺抽取无分隔、非 /24 掩码误报）在工具包 1.4.x 已修复，本轮 validate 0 警告印证。

## 4. 没做到的地方与不满意的样本

- Edge 对 webp 的解码在本机无法运行（本机 Edge 无头模式对任何页面不输出），`截图/双十一零点实时交易大盘.webp` 的 Edge 交叉解码未验证，需要在正常 Windows 桌面复验。
- 本机没有 7-Zip 与 openssl：etcd 7z 压缩包没有解压交叉验证（bsdtar 无 liblzma，7-Zip 检查跳过）；openssl 证书解析跳过（Windows 侧由 certutil 6 项通过覆盖）。
- ⑥ 原样运行中 ssh-keygen 的 `bad permissions` 失败为 Python 3.12 tempfile ACL 环境问题，⑥b 已通过；非语料问题。
- 华为 VRP、H3C Comware、FinalShell 的口令密文是工具包生成的格式正确的虚构密文（meta 中 real=False），真实算法解不开；Cisco type 5/7/9、FortiOS ENC、SecureCRT V2、Navicat、Xshell 为真实算法。
- 附录 B 中 xlsb、ppt、wps、dps、evtx、mdb 6 项工具包不支持，由 Corpus 登记为 gaps，未生成。
- 没有用 Office、WPS、Outlook、KeePass、Navicat 等真实软件打开验证文件；可读性只靠 fmtkit 抽取、validate 核验与人工看图。
- 7z 用纯 Python 的 `seven_zip_py`（不加密）；rar 只有存储方式；加密压缩包只有 ZipCrypto zip 一种，按要求不调用外部程序。
- `risk_audit.py` 的 `W?`/`H?` 在本轮输出中未单列（全部落在 `G?` 的 privileged 判断里），已按 G? 逐条处理。

## 附：文件计划与场景清单

（按 manifest 顺序；场景文本与 manifest 逐字一致，修复轮改过场景的文件以此为准）

| # | 路径 | format | 场景 |
|---:|---|---|---|
| 1 | 架构/容器平台K8s 1.30升级方案（v2.3）.docx | docx | SRE 容器平台负责人凌峰 2026 年 4 月为 prod-ly1 集群升级写的方案评审稿，部门负责人卢景行审阅时改了 etcd 地址，并在批注里留下了没删的引导令牌和 Harbor 默认口令 |
| 2 | 值班交接/SRE On-call交接说明（第45周 宁思远→滕书豪）.docx | docx | SRE 工程师宁思远 2026 年 11 月 2 日（双十一前一周）交班给滕书豪时写的 On-call 交接说明，日志平台超级用户口令写成了隐藏文字，正文贴了订单服务 CrashLoop 的排查截图 |
| 3 | 安全部/生产数据库临时访问审批单-DBA-20261012.docm | docm | SRE 数据库管理员骆诗雨 10 月 12 日为风控分析师阮清扬开通 ucenter 只读从库临时账号时填写的带宏审批单，开通信息栏里写了临时库账号的初始口令 |
| 4 | 法务部/对象存储公开桶事件法律意见书（加密）.docx | docx | 外部律所律衡 8 月 19 日就对象存储公开桶事件出具、法务总监柏文清要求加密后才在管理层内部流转的法律意见书，附表列了 12 名已确认被下载对象的实名用户 |
| 5 | 平台研发部/文档/配置中心接入规范V2.1.docx | docx | 架构师谭一鸣编写、用户中心负责人米可欣 9 月 5 日以修订模式轮换令牌的 pyconf 接入规范，修订痕迹里同时保留了新旧两个跨应用只读令牌，发给了全部服务负责人 |
| 6 | 安全部/2026年第三季度渗透测试报告（衡安信息）.docx | docx | 安全众测合作方衡安信息 10 月 9 日提交、安全部韶华归档的第三季度渗透测试报告，列出了高危问题涉及的资产与弱口令 |
| 7 | 汇报材料/2026双十一大促保障方案.pptx | pptx | SRE 负责人卢景行 11 月 1 日在大促动员会上讲的技术保障方案，演讲者备注和一页隐藏的网络侧备忘里写了 Grafana、Harbor 与边界设备口令 |
| 8 | 汇报材料/支付网关10·15 P1故障复盘.pptx | pptx | 支付网关开发车雨桐 10 月 17 日故障复盘会使用的幻灯片，时间线页备注里记下了手工验证时用的 Redis 口令 |
| 9 | 培训/新员工研发环境上手指南（宏版）.pptm | pptm | 行政部人事专员裴蕾 7 月为新员工入职培训做的带宏演示文稿，备注里写了测试环境数据库的统一口令 |
| 10 | 档案/2019年IDC机柜托管设备与账号移交清单.doc | doc | 2019 年 IDC 首批机柜托管时栈桥云移交、行政部档案柜保存至今的 Word 97 清单，2026 年清理老虚机时被翻出，root 与 IPMI 口令都还是交付时的值 |
| 11 | 法务部/短信通道服务合同（羽信通讯2026年度）.rtf | rtf | 法务部合同管理隋静怡 2026 年 1 月从合同系统导出的短信通道合同 RTF，接入条款里写着联调用的接口密钥，乙方收款账号也在正文 |
| 12 | 数据部/数据分级分类与脱敏规范（征求意见稿）.odt | odt | 数仓工程师仲博文 9 月用 LibreOffice 起草的数据分级与脱敏规范，数据安全专员易欣妍在数仓访问一节批注里写出了共用分析账号的口令，隐藏备注记录了公开桶事件两份泄露导出的真实路径 |
| 13 | 安全部/安全意识培训-钓鱼邮件与社工.odp | odp | 安全运营工程师佟一帆 10 月为第四季度全员安全意识培训做的 ODP 课件，备注记了访客 Wi-Fi 口令，一页演练结果设为隐藏 |
| 14 | 行政部/关于开展个人信息保护合规自查的通知.ofd | ofd | 行政部 9 月 1 日以公司文件形式下发、各部门从 OA 公文模块下载的 OFD 版个人信息保护合规自查通知 |
| 15 | 风控与支付部/实名认证复核抽样（2026年8月 520人）.xlsx | xlsx | 风控策略阮清扬 8 月 6 日从用户中心导出 520 名新注册实名用户做人工复核的抽样表，绑卡号所在列被隐藏，复核后由分析师寇语嫣补了规则统计 |
| 16 | SRE/台账/生产环境账号与密钥台账（2026Q3）.xlsx | xlsx | SRE 负责人卢景行维护、DBA 骆诗雨 9 月 30 日季度复核的生产账号与密钥过渡台账，口令在隐藏表，三家云厂商的访问密钥在深度隐藏表，表尾列出年底迁入 Vault 的两步计划 |
| 17 | 安全部/漏洞跟踪台账（SRC与内部发现）.xlsx | xlsx | 安全部应用安全韶华汇总 SRC 白帽、衡安渗透、红队演练与内部扫描、代码审计共 42 个漏洞的跟踪台账，POC 验证时用到的口令和公开桶地址留在隐藏行 |
| 18 | 风控与支付部/汇岚支付通道对账差异明细（2026年10月）.xlsx | xlsx | 支付对账专员佘晨光 11 月 3 日整理的 10 月汇岚支付通道对账差异：10·15—10·17 重复回调 412 笔（表内列 48 笔样本），其余为全月零星差异；结算账号列隐藏后发给了资金结算 |
| 19 | SRE/成本/2026年10月云资源与IDC成本分摊.xlsm | xlsm | SRE 实习生褚星河 11 月 6 日按部门分摊 10 月云资源与 IDC 成本的带宏工作簿，宏负责标红超预算部门，由卢景行审核后提交行政部 |
| 20 | 行政部/芃屿科技员工通讯录（2026年10月版）.xlsx | xlsx | 行政部人事专员裴蕾 10 月 8 日国庆后更新、发到全员群的 46 人通讯录，带办公域账号列，末行链接到行政共享盘的工牌照片目录 |
| 21 | 客服部/知微客服外包坐席账号分配表（双十一扩容）.xls | xls | 客服部工单系统管理员卜子健 10 月 30 日为双十一扩容的 40 名知微客服外包坐席批量开账号后，用老版 Excel 格式发给外包方的分配表，初始口令全部相同 |
| 22 | 产品部/屿集App 6.8灰度发布排期表.et | et | 增长产品经理禹晓萱用 WPS 表格排的屿集 App 6.8 分阶段灰度计划，10 月 15 日因支付故障暂停了一次，表尾附了研发与产品联系人手机号 |
| 23 | SRE/机房/栈桥云临屿一号机房资产清单.ods | ods | SRE 工程师滕书豪 11 月 5 日去机房接收备件时顺带用 LibreOffice 盘点的 B 列 36 台服务器资产清单，表尾备注写了新机柜的带外管理口令 |
| 24 | 架构/网络拓扑/生产网络与K8s集群拓扑（2026Q3）.vsdx | vsdx | SRE 网络工程师聂远 8 月底公开桶事件复盘后重画的生产网络与 K8s 集群拓扑，核心交换机形状数据里填了 SNMP 写团体名 |
| 25 | 架构/微服务调用链与App网关路由.drawio | drawio | 架构师谭一鸣 9 月为配置中心迁移梳理的下单与推荐两条调用链（draw.io 两页），风控引擎节点属性里顺手记了运维账号口令 |
| 26 | 法务部/汇岚支付通道服务协议2026（加密）.pdf | pdf | 法务部合同管理隋静怡 1 月签署归档的汇岚支付年度通道协议电子版，因含商户密钥和结算账户而加密存放 |
| 27 | 安全部/屿集App后台等保三级测评报告（摘要）.pdf | pdf | 安全部负责人阎子墨 6 月底从测评机构正式报告中整理给管理层的等保三级测评摘要，按等保 2.0 层面统计问题分布，并单列云上资产与容器平台专项发现 |
| 28 | SRE/手册/大促期间紧急回滚操作指引.pdf | pdf | CI/CD 工程师鄢家豪 11 月 3 日为双十一值守写的紧急回滚 Runbook PDF，Launch 链接直接运行共享盘里的回滚脚本并引用值班 kubeconfig |
| 29 | 客服部/扫描件/用户账号注销申请书（扫描件）.pdf | pdf | 客服质检戚婉婷 9 月 22 日复核后扫描归档的一份用户账号注销申请书（用户在坐席协助下打印填写并签字，扫描件为打印体），第二页是外包坐席的处理记录 |
| 30 | 安全部/SRC白帽奖金发放明细（2026年第三季度）.pdf | pdf | 安全运营佟一帆 10 月 10 日整理、交行政部代发的第三季度 SRC 白帽奖金明细，含 9 名白帽的实名、身份证与收款卡号 |
| 31 | 截图/kubectl解码支付网关数据库Secret.png | png | 支付网关开发车雨桐 10·15 故障当晚在堡垒机上解码数据库 Secret 排查连接数时截的终端窗口，后来贴进了复盘文档草稿 |
| 32 | 截图/SRE值班群聊天记录（文件口令）.jpg | jpg | 8 月 19 日公开桶事件应急群里法务和 SRE 的聊天截图，法务总监柏文清和合同管理隋静怡在群里直接发了两个加密文件的打开口令 |
| 33 | 截图/配置中心prod命名空间order-service配置项.bmp | bmp | 订单服务开发覃宇航 9 月迁移配置时漏勾“加密存储”，架构组在配置中心界面截图提醒他，图中订单库口令明文显示 |
| 34 | 扫描件/栈桥云机房进出登记表（2026年11月）.tif | tif | 栈桥云机房前台每月寄回给 SRE 的纸质进出登记表扫描件（11 月，13 条进出记录，同一人多次进出分别登记证件号与手机号），登记了进入机房人员的身份证号、手机号和当周门禁临时密码 |
| 35 | 截图/Grafana作战室大屏登录页（明文口令）.gif | gif | SRE 宁思远 11 月 10 日晚给作战室投屏电脑配置大屏时截的 Grafana 登录页，口令框被切换成了明文显示 |
| 36 | 截图/双十一零点实时交易大盘.webp | webp | 产品部庞若溪 11 月 11 日零点三分在作战室拍下发到管理层群的实时交易大盘截图，日志面板角落带着 ES 地址和写入账号 |
| 37 | 截图/堡垒机会话-用户中心库导出手机号.png | png | 安全部事后调查公开桶事件时从堡垒机录像里截出的 8 月 10 日会话画面：数据部临时导出新用户手机号并上传到py-app-public 桶，命令行带着用户中心库口令 |
| 38 | 截图/作战室白板照片（双十一值守）.jpg | jpg | 客服部葛晓岚 11 月 12 日值守结束后用手机拍下发到部门群的作战室白板照片（有拍摄角度与噪点），白板上写着堡垒机应急账号和 VPN 备用账号口令 |
| 39 | 截图/支付对账后台重复扣款退款列表.png | png | 资金结算连若曦 10 月 16 日在对账后台批量审核 10·15 故障重复扣款退款时截给客服主管的列表，含用户手机号和退款卡号 |
| 40 | 扫描件/知微客服新坐席保密承诺书签字页（扫描）.jpg | jpg | 客服主管麦嘉琪 11 月 2 日收到知微客服回传的保密承诺书扫描件（承诺人名单页，外包方盖章；承诺人签名在原件留存），名单页登记了 11 名双十一新增坐席的身份证号 |
| 41 | 截图/告警群-支付网关回调超时（10·15）.png | png | 10 月 15 日支付网关 P1 故障时 SRE 告警群的截图，被复盘会引用，支付网关开发在群里说出了 Redis 口令 |
| 42 | 客服部/交接/双十一夜班交接记录（11-11 客服作战室）.txt | txt | 客服主管麦嘉琪双十一夜班结束时在作战室电脑上用记事本写的交接记录（ANSI 编码），写进了工单系统超级管理员口令和新坐席初始口令 |
| 43 | SSO/LDAP全员账号导出（迁移核对用）.txt | txt | 安全部佟一帆 9 月为 SSO 迁移核对账号，在 Windows 上用 PowerShell 导出 LDAP 全员与系统账号（Out-File 默认 UTF-16），系统账号的描述字段里写着口令 |
| 44 | 平台研发部/order-service/README.md | md | 订单服务仓库根目录的 README，覃宇航 9 月迁移配置中心时在表格里写了“即将失效”的生产旧口令，至今仍有效 |
| 45 | SRE/文档/日志平台接入手册.rst | rst | SRE 宁思远维护的日志平台接入手册（Sphinx 文档），虚机 Filebeat 配置示例直接用了 elastic 超级用户口令 |
| 46 | 平台研发部/app-gateway/docs/部署手册.adoc | adoc | 架构师谭一鸣写的 App 网关（APISIX）部署手册 AsciiDoc，Admin API 示例里是安装默认的 admin key，还写了 Dashboard 运维账号口令 |
| 47 | SRE/jump/etc/hosts | noext | 容器平台负责人凌峰 5 月 K8s 升级前为防 DNS 故障在堡垒机 /etc/hosts 里写的兜底解析，列全了生产核心系统和数据库主机 |
| 48 | 平台研发部/pay-gateway/Dockerfile | noext | 支付网关开发车雨桐 10·15 故障后为快速回滚临时把通道参数写进 Dockerfile 的版本，通道客户端证书口令以 ENV 形式进了镜像层 |
| 49 | 产品部/运营导出/国庆拉新活动注册用户明细.csv | csv | 增长产品经理禹晓萱 10 月 9 日从运营后台导出、用 Excel 另存为 ANSI CSV 发给数据部核对奖励的国庆拉新注册明细（560 人），含完整手机号 |
| 50 | 安全部/VPN登录审计导出（2026年10月）.csv | csv | 安全运营佟一帆从 SSL VPN 设备导出的 10 月登录审计，用来核查渗透测试结束后衡安测试账号是否仍在使用 |
| 51 | 数据部/推荐模型/用户特征样本（dws_user_profile 抽样）.tsv | tsv | 算法工程师荀立 7 月从数仓抽 240 名用户的画像特征给推荐模型做离线评估的样本，文件头注释里留着带口令的 ClickHouse 连接串 |
| 52 | 客服部/日志/kefu-ticket-ops-20261111.log | log | 客服工单系统（Windows 服务器上的 .NET 程序）11 月 11 日写的坐席操作日志（ANSI 编码），管理员重置口令时把新口令也记进了日志 |
| 53 | 日志/app-gateway/access-20261015-2040.log | log | App 网关 10 月 15 日 20:40 起的访问日志切片，被支付网关故障复盘引用；汇岚支付重放回调时把内部访问令牌放在了查询串里 |
| 54 | 日志/pay-gateway/pay-gateway-2026-10-15.log | log | 10·15 故障期间支付网关 Pod 的应用日志，21:05 重启时临时把日志级别调成 DEBUG，Redis 口令被打印了出来 |
| 55 | 日志/k8s/kube-apiserver-audit-20261029.log | log | 容器平台组 10 月 29 日为排查实习生账号越权，从 kube-apiserver 审计日志里截的一天记录；当天 14:22 实习生经堡垒机用 group 提权读取了 order-db Secret，该请求因命中全 Secret 审计策略以 RequestResponse 级别完整落盘 |
| 56 | CI/build-win01/agent-pipeline-kefu-desktop-20261103.log | log | CI 的 Windows 构建机 build-win01 在 11 月 3 日打包客服桌面端时的流水线日志（PowerShell 重定向，UTF-16），签名步骤把代码签名证书口令带进了命令行 |
| 57 | 日志/ucenter/login-risk-20260912.log | log | 用户中心登录风控日志 9 月 12 日凌晨的一段，记录了来自 4 个地址的撞库，测试团队留下的 debug 开关让自动化测试账号的口令被记录 |
| 58 | CI/runner-03/.docker/config.json | json | CI/CD 工程师鄢家豪在 GitLab runner-03 上用 admin 执行 docker login 后留下的 ~/.docker/config.json，凭据以 base64 明文保存 |
| 59 | 平台研发部/ucenter/deploy/helm/values-prod.yaml | yaml | 用户中心负责人米可欣在配置中心迁移前提交的生产 Helm values，数据库口令、JWT 签名密钥和短信接口密钥都在 env 里 |
| 60 | 数据部/本地开发/superset-compose/docker-compose.yml | yaml | BI 开发巫晴在自己电脑上搭 Superset 联调报表时写的 docker-compose，直接连生产数仓并沿用默认管理员口令 |
| 61 | SRE/kubeconfig/prod-ly1-oncall.yaml | yaml | 鄢家豪为双十一值守放到 SRE 共享盘的 prod-ly1 值班 kubeconfig，用长期有效的服务账号令牌并关闭了证书校验 |
| 62 | 平台研发部/pay-gateway/.gitlab-ci.yml | yaml | 支付网关仓库的 .gitlab-ci.yml，10·15 后紧急修复时为了省事把镜像仓库 admin 口令和部署令牌写进了 variables |
| 63 | 平台研发部/rec-online/config/rec.toml | toml | 推荐工程开发鲍逸飞维护的推荐在线服务 TOML 配置，向量库与 Redis 口令以明文写在仓库里 |
| 64 | 遗留系统/coupon-admin/WEB-INF/applicationContext-datasource.xml | xml | 2019 年上线、2025 年停用但没下线的旧版优惠券运营后台的 Spring 数据源配置，直接用 MySQL root 和机房统一 root 口令 |
| 65 | 客服部/kefu-ticket/Web.config | xml | 客服工单系统（IIS 上的 ASP.NET 程序）的 Web.config，卜子健部署时没有加密 connectionStrings 节，附件目录指向行政 NAS 的共享 |
| 66 | 客服部/坐席工具/SoftPhone/AgentClient.ini | ini | 外包坐席电脑 KF-PC-037 上软电话客户端的配置文件（GBK），分机密码按“分机号@Kf”规则设置并开了自动登录 |
| 67 | SRE/haproxy/haproxy.cfg | cfg | 机房 SLB 后面那组 HAProxy 的配置，统计页开启了管理功能，登录口令是 admin:haproxy@123 这种默认格式 |
| 68 | SRE/backup-host/etc/my.cnf | cfg | DBA 骆诗雨在备份机上配置的 my.cnf，为让夜间备份脚本免输口令在 client 节写了用户中心备份账号口令 |
| 69 | SRE/nginx/conf.d/internal-tools.conf | conf | SRE 宁思远搭的内部工具统一入口 nginx 配置，为让 Kibana 免登录把 elastic 超级用户凭据做成 basic auth 头透传 |
| 70 | 客服部/呼叫中心/sip-trunk.conf | conf | 客服部工单系统管理员卜子健在 Windows 电脑上编辑后上传到呼叫中心服务器的 SIP 中继配置（CRLF），含中继口令 |
| 71 | 平台研发部/risk-engine/src/main/resources/application-prod.properties | properties | 风控策略阮清扬 9 月提交的风控引擎生产 properties，规则库口令、特征 Redis 口令和设备指纹服务密钥都写在里面 |
| 72 | 平台研发部/pay-gateway/deploy/prod/.env | env | 支付网关部署目录 deploy/prod 下的 .env，10·15 之后为了把通道对账单归档到海外对象存储加入了访问密钥 |
| 73 | 平台研发部/yuji-ios/Yuji/Config/Debug-Config.plist | plist | iOS 开发岑嘉懿的屿集 App 调试配置 plist，自动化测试账号口令被打进了 6.8 的 TestFlight 包 |
| 74 | 平台研发部/ucenter/src/main/java/com/pengyu/ucenter/sms/SmsSender.java | java | 用户中心后端负责人米可欣写的短信验证码发送类，配置中心不可用时的兜底常量就是合同联调用的羽信接口密钥 |
| 75 | 数据部/airflow/dags/scripts/dw_user_daily_sync.py | py | 数仓工程师仲博文维护的每日用户同步脚本，从用户中心从库抽数写 ClickHouse 并用 MinIO 根账号归档快照 |
| 76 | 平台研发部/yuji-h5/src/utils/http.ts | ts | 前端负责人邝浩然团队的 H5 HTTP 封装，为了少一次请求把网关签名用的 appSecret 写死在前端代码里 |
| 77 | 平台研发部/ops-admin/src/pages/refund/RefundReview.tsx | tsx | 前端邝浩然 10 月 16 日为重复扣款批量退款赶出来的运营后台审核页，SSO 不稳时回退用的后台服务令牌写在了组件里 |
| 78 | 平台研发部/pay-gateway/channel/huilan/client.go | go | 支付网关开发车雨桐写的汇岚支付通道 Go 客户端，代码里留着沙箱商户密钥和与 Dockerfile 相同的客户端证书口令 |
| 79 | 平台研发部/nginx-modules/ngx_http_py_sign_module.c | c | 架构师谭一鸣给网关前置 nginx 写的签名校验 C 模块，三个客户端的 HMAC 密钥以静态数组编译进了模块 |
| 80 | 客服部/kefu-ticket/src/TicketSync/RefundSyncJob.cs | cs | 客服工单系统管理员卜子健 10·15 后写的退款结果同步 Windows 服务，连接串和支付网关内部令牌硬编码在类常量里 |
| 81 | 遗留系统/coupon-admin/api/index.php | php | 2019 年外包开发、2025 年停用但没下线的旧优惠券后台 PHP 入口，数据库 root 口令和后台 admin/admin123 都写成了常量 |
| 82 | SRE/scripts/oncall_rota.rb | rb | SRE 滕书豪写的 On-call 轮值 Ruby 脚本，轮值名单含 SRE 五人与各核心链路接口研发、安全接口人共 11 人，每周把值班人和手机号推到告警群，IM 机器人令牌写在 webhook 地址里 |
| 83 | SRE/log-shipper/src/main.rs | rs | SRE 宁思远替换 Filebeat 的 Rust 日志采集试点程序，暂时用 Kafka 超级账号 kafka-admin 的 SCRAM 口令写死在常量里 |
| 84 | 平台研发部/yuji-android/app/src/main/java/com/pengyu/yuji/config/ApiConfig.kt | kt | Android 开发苗苗维护的屿集网络配置 Kotlin 对象，网关签名密钥和 QA 自动化账号口令都在源码里，6.7.2 正式包没能用混淆规则剔除 |
| 85 | 平台研发部/ucenter/db/ucenter_init.sql | sql | 用户中心负责人米可欣 3 月重建 staging 时整理的 ucenter 初始化 SQL，建账号语句里写着应用、从库、备份三个账号的口令 |
| 86 | SRE/backup-host/scripts/backup_ucenter_db.sh | sh | DBA 骆诗雨部署在备份机上的用户中心每日备份脚本，备份账号口令和 MinIO 根账号密钥都写在变量里 |
| 87 | 行政部/IT支持/scripts/New-HireAccounts.ps1 | ps1 | IT 桌面支持桂晨曦每批新员工入职前运行的 PowerShell 开户脚本，统一初始口令、LDAP 根口令和邮箱接口密钥都在变量里 |
| 88 | 客服部/坐席工具/坐席电脑初始化.bat | bat | 客服部卜子健给双十一新增外包坐席电脑写的初始化批处理（GBK），用客服同步服务账号映射共享盘，口令写在变量里 |
| 89 | 客服部/坐席工具/工单自动登录.vbs | vbs | 卜子健为双十一减少坐席登录排队写的工单系统自动登录 VBScript（GBK），所有坐席共用的初始口令写在脚本里 |
| 90 | 网络设备/IDC边界/PY-BR-RT01_show-run.txt | netdev | SRE 网络工程师聂远在 10·15 故障次日凌晨备份的 IDC 边界路由器运行配置，含 type 5/7/9 口令、TACACS 密钥、public 只读团体名和与拓扑图相同的读写团体名 |
| 91 | 网络设备/核心/PY-CORE-SW01_current-configuration.cfg | netdev | 公开桶事件后聂远为复盘网络访问路径导出的核心交换机 display current-configuration，本地账号与团体名都以 cipher 形式保存 |
| 92 | 网络设备/办公网/PY-OA-SW03.cfg | netdev | 行政部 IT 桂晨曦为排查客服区掉线从办公网接入交换机导出的配置，admin 还是出厂口令，netops 以 simple 明文保存 |
| 93 | 网络设备/IDC边界/PY-FW-IDC01_backup.conf | netdev | 10·15 支付回调超时排障时，聂远怀疑去汇岚的隧道在抖，从 PY-FW-IDC01 上整份 show 下来留底；隧道 PSK、栈桥云 NOC 远程管理员和对接 SSO 的绑定口令都在里面，后两者是 FortiOS 可逆 ENC 串 |
| 94 | 客服部/远程桌面/KF-APP01工单服务器.rdp | rdp | 工单系统管理员卜子健桌面上保存了口令的 KF-APP01 远程桌面连接，经 RD 网关登录 |
| 95 | 归档/外包交付/知微客服驻场VPN.ovpn | ovpn | 安全部发给知微客服驻场主管的 OpenVPN 配置，内联证书并以明文写入共用账号口令 |
| 96 | SRE/wireguard/sre-home-wg0.conf | wireguard | 容器平台负责人凌峰自己搭的居家值班 WireGuard 隧道配置，绕过 SSL VPN 直连 IDC 和 Pod 网段 |
| 97 | SRE/ssh/ning.siyuan-laptop/config | ssh_config | SRE 宁思远笔记本上的 SSH 客户端配置，经堡垒机跳转到 K8s master、用户中心主库和日志热节点 |
| 98 | 风控与支付部/遗留结算系统/tnsnames.ora | tnsnames | 资金结算连若曦电脑上的 Oracle 客户端 tnsnames.ora，连接 2019 年外包交付、尚未下线的清结算库 |
| 99 | 数据部/BI报表服务器/odbc.ini | odbc_ini | BI 开发巫晴在报表服务器上配置的 ODBC 数据源，数仓共用分析账号和客服库只读账号口令明文保存 |
| 100 | SRE/Xshell/Sessions/ucenter-db01-root.xsh | xsh | 公开桶事件当晚骆诗雨为直连 ucenter-db01 拉 binlog 临时建的 Xshell 7 会话，勾了记住口令，存下的是 2019 年那批虚机的 root 口令 |
| 101 | SRE/SecureCRT/Sessions/k8s-master-1.ini | securecrt | 容器平台负责人凌峰 SecureCRT 里保存口令的 K8s master-1 root 会话，5 月升级时创建 |
| 102 | SRE/MobaXterm/SRE生产会话.mxtsessions | mobaxterm | 网络工程师聂远导出的 MobaXterm 会话书签，覆盖堡垒机、客服服务器和两台交换机（办公网交换机仍用 Telnet） |
| 103 | 平台研发部/FinalShell/conn/rec-gpu-node07.json | finalshell | 推荐工程开发鲍逸飞 FinalShell 里保存的 GPU 推理节点 root 连接，8 月排查风扇告警时建 |
| 104 | SRE/Navicat/生产数据库连接（骆诗雨导出）.ncx | ncx | DBA 骆诗雨换电脑时从 Navicat 导出的生产库连接（SettingsSavePath 为她的域账号目录），含用户中心、支付、风控三个库和经堡垒机的 SSH 隧道口令 |
| 105 | 证书/ca/Pengyu-Internal-Root-CA.crt | crt | 安全部 2024 年自建的内部根 CA 证书（PEM，有效期 10 年），办公电脑与 K8s 节点都预置信任 |
| 106 | 证书/ca/Pengyu-Internal-Root-CA.cer | cer | 同一根 CA 的 DER 版本，给客服坐席 Windows 电脑用 certutil 导入 |
| 107 | 证书/api-gateway/api.pengyu-tech-fullchain.pem | pem | App 网关对内 mTLS 用的证书链（服务器证书 2026-03 签发，有效期约 13 个月 + 内部根 CA），HAProxy 与 APISIX 共用 |
| 108 | 证书/api-gateway/api.pengyu-tech.key | key_pem | 凌峰用内部 CA 给 api 域名签 mTLS 证书时 openssl genrsa 出的私钥，没加 -aes256；HAProxy 和 APISIX 都要挂这张证书，就一直和链文件并排放着 |
| 109 | 证书/api-gateway/api.pengyu-tech.p12 | p12 | App 网关证书与私钥的 PKCS#12 打包，给 SLB 管理界面导入 |
| 110 | 证书/kefu/kefu.pengyu-tech.der | der | 客服工单系统 HTTPS 证书（DER，10 月切 HTTPS 时签发），提交给知微客服做坐席电脑白名单 |
| 111 | 证书/kefu/kefu-iis.pfx | pfx | 卜子健 10 月把工单系统从 HTTP 切到 HTTPS 时在 IIS 管理器里导入的 PFX；导出时勾了“包括证书路径”，所以内部根 CA 也被打了进去，而且这一部分没有加密 |
| 112 | 证书/legacy-admin/keystore.jks | jks | 优惠券运营老后台是 2019 年外包写的 Spring MVC 系统，keytool 生成密钥库时一路回车，口令停在 changeit；证书是 2019 年 5 月签的两枚有效期证书（早已过期），平台研发部一直没排期迁移 |
| 113 | 遗留系统/coupon-admin/tomcat/conf/server.xml | xml | 衡安复测渗透问题 H-02 时向平台研发部要的优惠券老后台 Tomcat 主配置原件：8080 未强制跳转，8443 那一段的 keystorePass 属性直接是 changeit |
| 114 | SRE/ssh/keys/id_ed25519_py | key_openssh | SRE 宁思远登录堡垒机用的 ed25519 私钥，未设口令，跟 ssh_config 放在同一个备份目录 |
| 115 | SRE/ssh/keys/id_ed25519_py.pub | ssh_pub | 宁思远贴到堡垒机“个人公钥”页的 ed25519 公钥文件，注释 ning.siyuan@jump 让审计一眼对上了同目录的私钥 |
| 116 | 安全部/渗透测试/衡安交付/hengan-pt01.ppk | ppk | 衡安信息测试人员第三季度渗透测试交还的 PuTTY 私钥，对应公钥仍留在一台跳板机的 authorized_keys 里 |
| 117 | SRE/ssh/known_hosts | known_hosts | 宁思远 MacBook 里的 ~/.ssh/known_hosts，主机名虽是 \|1\| 哈希，但只有三条，把 10.81.0.0/16 和 *.pengyu-tech.example 常用名枚举一遍就能对出堡垒机、用户中心库和日志节点 |
| 118 | SRE/ssh/jump-test01_authorized_keys | authorized_keys | 测试跳板机 jump-test01 root 的 authorized_keys，渗透测试结束一个多月后衡安的公钥还没清理 |
| 119 | 数据部/推荐模型/召回模型离线评估.ipynb | ipynb | 算法工程师荀立 7 月做召回模型离线评估的 Jupyter 笔记本，连接 Milvus 与数仓的口令都在第一个单元格 |
| 120 | 平台研发部/ops-admin/调试/运营后台登录抓包（2026-10-16）.har | har | 前端邝浩然 10 月 16 日排查运营后台 SSO 偶发 401 时让资金结算连若曦导出的浏览器 HAR，请求体里有她的登录口令和返回令牌 |
| 121 | 平台研发部/pyconf/调试/pyconf管理接口.postman_collection.json | postman | 架构师谭一鸣配置中心迁移联调用的 Postman 集合，集合变量保存了 pyconf 生产管理员口令，认证用的是新跨应用令牌 |
| 122 | 平台研发部/risk-engine/docs/openapi.yaml | openapi | 风控策略阮清扬维护的风控引擎 OpenAPI 文档，示例请求里直接用了生产 API Key 和规则运维账号口令 |
| 123 | 平台研发部/crash-archive/main.tf | tf | 移动端崩溃日志归档的 Terraform 主文件（腾讯云），PostgreSQL 实例 root 口令直接写在资源块里 |
| 124 | 平台研发部/crash-archive/terraform.tfvars | tfvars | 同一目录下的 terraform.tfvars，保存腾讯云 SecretId / SecretKey，曾被误提交到代码库 |
| 125 | 平台研发部/crash-archive/terraform.tfstate | tfstate | 苗苗本地跑完崩溃归档的 Terraform 后没配远端 backend，state 跟着代码目录进了 Git，PostgreSQL 实例的 root_password 在 attributes 里一字不差 |
| 126 | 客服部/坐席工具/KF-PC自动登录域账号.reg | reg | IT 桌面支持桂晨曦给客服区公共电脑做的注册表导入文件，开机自动登录域里的坐席共享账号 |
| 127 | SRE/口令库/SRE生产口令库.kdbx | kdbx | SRE 共享盘上的 KeePass 口令库，9 月底台账复核后由卢景行建立，集中保存堡垒机、域管理员、Jenkins、MinIO 和网络设备口令 |
| 128 | 平台研发部/yuji-android/测试机导出/yuji_local_cache.db | sqlite | 测试开发莘雅从一台共用测试机上导出的屿集 App 本地 SQLite 缓存，里面混着 12 个真实用户登录过的令牌、手机号和收货地址 |
| 129 | 风控与支付部/加密机/hsm-01_config_backup.bin | binary | 支付网关加密机管理软件导出的二进制配置备份，管理员口令以字符串形式留在文件里 |
| 130 | SRE/作战室/双十一值守须知（内网门户存档）.html | html | SRE 运维部发布在内网门户的双十一值守须知页面存档，页面里嵌有外链跟踪像素（蜜标） |
| 131 | 安全部/wiki存档/生产访问申请流程（wiki另存）.mht | mht | 知微客服驻场主管用 IE 另存的芃屿 wiki 页面，生产访问流程说明里写了外包 VPN 统一初始口令 |
| 132 | 邮件/SRE/2026-09-30 SRE生产口令库上线（主口令见正文）.eml | eml | SRE 负责人卢景行 9 月 30 日群发给本组的 KeePass 上线通知，正文直接写了口令库主口令和共享盘路径 |
| 133 | 邮件/客服部/知微新坐席开通资料（附件已加密）.eml | eml | 客服主管麦嘉琪 11 月 1 日把外包新坐席开通资料加密后发给知微客服驻场经理 |
| 134 | 邮件/客服部/Re 坐席资料压缩包口令.eml | eml | 麦嘉琪对着坐席开通邮件点了“回复”补发解压码，收件人还是景春燕，又顺手抄送了知微排班组的公共邮箱，加密等于没起作用 |
| 135 | 邮件/安全部/Fw SRC-2026-0817 对象存储桶匿名可列目录.eml | eml | 安全运营佟一帆 8 月 17 日早上把白帽的公开桶报告原件转给安全部负责人、DBA 和法务总监 |
| 136 | 邮件/安全部/【安全提醒】双十一前钓鱼演练结果通报.eml | eml | 韶华 11 月 4 日用营销邮件模板群发的钓鱼演练通报，模板自带打开统计像素；为了“警示”，正文把仿冒页面上收集到的员工真实口令列成了排行 |
| 137 | 邮件/风控与支付部/汇岚支付10月结算差异确认.msg | msg | 汇岚清结算部缪志远 11 月 3 日就 10·15 重复扣款发来的差异确认函，佘晨光从 Outlook 拖到对账目录存成 msg，正文里有对方备付金结算户和税号 |
| 138 | 邮件/数据部/数仓周报（第45周）.eml | eml | 数仓工程师仲博文用 Foxmail 发的 GBK 编码周报，附件里有 ClickHouse 节点地址和共用分析账号 |
| 139 | 归档/外包交付/知微客服坐席资料与账号（加密）.zip | zip | 客服部共享盘留档的外包坐席开通资料加密包，含 40 名坐席身份证号、手机号和统一初始口令 |
| 140 | 归档/镜像同步/harbor离线同步工具包.zip | zip | CI/CD 工程师鄢家豪 618 前给 IDC 准备的镜像离线同步工具（三层嵌套 zip，6.6 版本镜像），脚本里写着 Harbor 与 SMB 口令 |
| 141 | 归档/历史资料/2019清结算系统外包交付资料.zip | zip | 资金结算组翻出来的 2019 年清结算系统外包交付资料包（账号移交清单、部署说明、部署手册、接口说明、网络拓扑，GBK 文件名），账号移交清单里的口令一直没改 |
| 142 | 归档/K8s升级/etcd快照与恢复脚本-20260512.7z | 7z | 容器平台负责人凌峰 5 月 K8s 升级时打包留存的 etcd 快照备份与恢复脚本（backup.sh / restore.sh / 校验与说明），backup.sh 注释里留着升级窗口的节点加入令牌 |
| 143 | 归档/第三方SDK/羽信短信SDK-v3.4.1.rar | rar | 羽信通讯 7 月发来的短信 SDK 升级包（RAR），示例配置里直接填了芃屿的生产 API Key |
| 144 | 归档/配置中心迁移/pyconf-prod-snapshot-0912.tar | tar | 架构师谭一鸣 9 月 12 日配置中心迁移前导出的 prod 命名空间快照（tar），用户中心数据库口令是明文 |
| 145 | 归档/网关配置/apigw-nginx-20261020.tgz | tgz | 10·15 故障复盘后 SRE 滕书豪打包的 App 网关 nginx 配置（tgz），内部接口转发头里写死了令牌 |
| 146 | 归档/风控/risk_blacklist_20261101.sql.gz | gz | 风控策略阮清扬双十一前导出给 BI 做画像的黑名单 SQL（gz），带用户手机号和身份证号 |
| 147 | 归档/用户中心/ucenter_sms_code_dump.sql.bz2 | bz2 | DBA 骆诗雨排查验证码表慢查询时导出的片段（bz2），带用户手机号 |
| 148 | 归档/日志/sslvpn-auth-202610.log.xz | xz | PY-VPN01 开了调试级认证日志排查 10·15 凌晨外包账号登不上的问题，忘了关，10 月归档里有一行把 zw-vendor02 提交的口令字段整段写进了日志 |
| 149 | 归档/传输/APM探针部署说明.txt | zip | 开源 APM 探针要装到支付网关和用户中心那几台虚机上，企业 IM 拦 zip，滕书豪把包后缀改成 .txt 发给宁思远，agent.config 里有采集端认证令牌 |