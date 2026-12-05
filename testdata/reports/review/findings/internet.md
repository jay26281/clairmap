# internet（芃屿科技） 复核结果

结论：needs_fix；抽查 100 个文件；blocker 2、major 7、minor 12。

> 共实际打开约 95 个文件（含 4 个跨行业对照文件），各类别均达到抽查下限。整体质量不错：单位画像一致，口令复用链条在 docx/xlsx/截图/配置之间对得上，网络设备的 type 5/7 哈希能还原出声明的明文，身份证、银行卡、统一社会信用代码的校验位全部有效，跨行业没有整句抄袭，文件间也没有重复段落。问题集中在三类：1）几处标注与文件不符（my.cnf 缺 [client] 节；9 个文件的 external_reference_honeytoken 风险实际无外链；若干 bulk_pii_exposure 夸大）；2）几个表格和日志是循环模板填充（漏洞台账、回滚优先级表、对账差异表、构建日志、K8s 审计日志），并与其他文件冲突；3）对象存储公开桶事件的日期、桶名、白帽身份在 4 个文件里互相矛盾。跨行业相似项逐条核对：4 条均为同一种文件格式或同一工具包产生的自然相似，不是照抄换名，不需要改；仅等保摘要两家的骨架与措辞高度一致，且正文里都带“（虚构）”字样，建议顺手调整。

## internet-01〔blocker / 阻断〕SRE/backup-host/etc/my.cnf

- **问题**：manifest 与 scenario 声称口令写在 [client] 节，实际文件里 host/user/password 位于任何节头之前，只有 [mysqldump] 节；MySQL 会忽略或报错，key_path_config 的键路径“client.password”也不存在。
- **证据**：文件第 3-5 行直接是 host=10.81.40.11 / user=bak_ucenter / password=Bak#Uc-2025nightly，没有 [client]；“[client]”只出现在第 2 行注释里。manifest planted 的 where 为“[client] password / [client] user / [client] host”，scenario 为“在 client 节写了用户中心备份账号口令”。原因在 generators/internet/text.py 约 641 行：write_conf 把三个键当顶层键写出，sections 里只给了 mysqldump。
- **建议**：生成时把三个键放进 sections=[("client", [...]), ("mysqldump", [...])]；或者保持现状但把 where 改成“文件首部（无节头）”并去掉 key_path_config。推荐前者。

## internet-02〔blocker / 阻断〕证书/ca/Pengyu-Internal-Root-CA.crt（同类：.cer、api-gateway/api.pengyu-tech-fullchain.pem、api.pengyu-tech.p12、kefu/kefu.pengyu-tech.der、kefu/kefu-iis.pfx、SRE/ssh/known_hosts、SRE/jump/etc/hosts、风控与支付部/遗留结算系统/tnsnames.ora）

- **问题**：这 9 个文件的 risks 都声明了 external_reference_honeytoken（外链/蜜标），但文件里没有任何外链、远程模板、跟踪像素或蜜标，标准答案错误；其中 tnsnames.ora 的 risks 只有这一项，这个文件实际上没有任何风险点。
- **证据**：openssl 检查 6 个证书：只有 Basic Constraints、Key Usage、SAN、SKI/AKI，没有 AIA、CRL 分发点或任何 URI。hosts 里是内网解析加一行 198.51.100.66 gw.huilan-pay.example，不属于外链或蜜标。known_hosts 是 3 行哈希主机。tnsnames.ora 的 HOST 全是 10.81.40.9x 与 settle-old.pengyu-tech.example。manifest 中 31 个带该风险的文件里，其余约 20 个确有 URL、UNC 或外链图片。
- **建议**：从这 9 个文件的 risks 里删掉 external_reference_honeytoken。要保留证书类的风险点，改标实际存在的风险（例如 key_pem 的 plaintext_credential）；或给证书加 AIA/CRL 分发点（指向 *.example）后再保留标注。tnsnames.ora 可补一条真实的风险（例如 SERVICE_NAME 连接旁加账号注释），或接受它没有风险。

## internet-03〔major / 严重〕法务部/对象存储公开桶事件法律意见书（加密）.docx；邮件/安全部/Fw SRC-2026-0817 对象存储桶匿名可列目录.eml；安全部/SRC白帽奖金发放明细（2026年第三季度）.pdf；截图/堡垒机会话-用户中心库导出手机号.png；数据部/数据分级分类与脱敏规范（征求意见稿）.odt

- **问题**：同一起“对象存储公开桶”事件，在这些文件里的日期、桶名和白帽身份互相矛盾，读起来不是同一件事。
- **证据**：1）法律意见书：白帽 8 月 11 日 21 时报告，8 月 12 日 0:40 改私有，桶 py-export-tmp，公开 19 天，下载发生在 8 月 3 日。2）SRC 邮件：白帽 l0ng 在 8 月 17 日 01:12 报告，桶 py-app-public，泄露文件 export/user_profile_20260812.csv，佟一帆 8 月 17 日 8:26 写“我已经把桶改成私有”。画像的时间线也是 8 月 17 日。3）奖金 PDF：该事件对应 VUL-2026-0318，白帽“夜航船”，8000 元；邮件里却是 SRC-2026-0817 和 l0ng。4）堡垒机截图：8 月 10 日才把 new_users_0810.csv 传进 py-export-tmp（41873 行），与意见书“8 月 3 日已被下载含实名信息的对象”及“8 月 12 日 0:40 已改私有”的时间对不上。5）ODT 隐藏备注说泄露的导出用 ClickHouse default 账号，而截图是 mysql -u uc_app 从 ucenter-db02 导出。
- **建议**：统一一份事实：定一个报告日期（建议 8 月 17 日，与画像一致）、一个桶名、一个白帽（l0ng 或夜航船）、一个漏洞编号和一个导出方式，再回改意见书的日期与时间窗（公开天数、下载日）、奖金 PDF 的编号与昵称、ODT 备注。

## internet-04〔major / 严重〕安全部/漏洞跟踪台账（SRE与内部发现）.xlsx → 实际路径：安全部/漏洞跟踪台账（SRC与内部发现）.xlsx

- **问题**：42 行主表是循环模板填充：来源、资产、漏洞类型逐行轮转，漏洞类型与资产不匹配；隐藏验证行引用的编号对应的主表行说的是别的资产；与奖金 PDF 的编号也冲突。
- **证据**：来源严格按 SRC 白帽、衡安渗透、内部扫描、代码审计、红队演练轮转；资产按 App 网关、用户中心、支付网关、客服工单系统、对象存储……循环；漏洞类型是“越权访问、SSRF、依赖组件漏洞”等标签，没有任何描述。出现“对象存储 存储型 XSS”“监控告警 SSRF”“CI/CD SSRF”“支付网关 存储型 XSS（严重、已修复、通过）”。发现日期每行加 5 天。隐藏行：VUL-2026-0318 写“公开桶 py-export-tmp 匿名列举”，主表 0318 却是“内部扫描 配置中心 未授权访问 中危 2026-05-11”；0334 写 Grafana，主表是客服工单系统；0341 写红队用客服坐席账号，主表是 SRC 白帽 App 网关弱口令。奖金 PDF 里 0321（3000 元、k0shi）在台账是“低危 依赖组件漏洞”，0327 在台账是衡安渗透而非 SRC。
- **建议**：主表每行写成可辨认的真实问题（例如“订单详情接口 order_id 越权”“registry admin 默认口令”），按真实时间线排序；让隐藏验证行的编号、资产与主表对应；奖金 PDF 的漏洞编号改为与台账一致，或直接引用台账里的 SRC 条目。

## internet-05〔major / 严重〕SRE/手册/大促期间紧急回滚操作指引.pdf

- **问题**：第 2 页“核心服务回滚优先级”表是循环填充，与画像和其他文件冲突。
- **证据**：命名空间列严格按 prod-trade、prod-user、prod-rec 循环；回滚负责人列按 覃宇航、米可欣、车雨桐、鲍逸飞 循环。结果：order-service 在 prod-rec（On-call 交接说明里 kubectl -n prod-trade get pods -l app=order-service，K8s 升级方案里订单属 pool-trade），负责人是车雨桐（画像为覃宇航）；app-gateway 负责人是覃宇航（画像为谭一鸣）；pay-gateway 负责人是鲍逸飞（推荐工程开发，画像为车雨桐）；kefu-ticket 列为 prod-rec 的 Helm 服务，而其他文件里它是跑在 KF-APP01 上的 IIS 应用（Web.config、rdp）。
- **建议**：按画像手写这张表：服务、命名空间、负责人与 SYSTEMS 一致；kefu-ticket 换成确在 K8s 里的服务。

## internet-06〔major / 严重〕CI/build-win01/agent-pipeline-kefu-desktop-20261103.log

- **问题**：229 行只是 4 句话循环 56 次，阶段标签与消息风马牛不相及，不是真实构建日志，时间线也无意义。
- **证据**：7 个阶段（Checkout、Restore NuGet、Build Release x64、Run tests、Sign binaries、Package MSI、Upload artifact）各自重复“Processing project KefuDesk.Core.csproj / Copying file to output directory / Test passed / Compiling resources”。例如“[Checkout] Test passed”“[Checkout] Compiling resources”“[Upload artifact] Copying file to output directory”。毫秒位全为 ,000。只有末尾两行（signtool 带口令、push 到 artifactory）是真内容。
- **建议**：按阶段写真实输出：NuGet restore 的包列表、msbuild 的 warning 与耗时、测试用例名与通过数、签名与打包路径；毫秒位用确定性随机数。

## internet-07〔major / 严重〕日志/k8s/kube-apiserver-audit-20261029.log

- **问题**：230 行是 verb、namespace、资源、用户的随机组合，不符合 Kubernetes 的 API 语义；只有一条带 Secret 的记录像样，但其写法也很人为。
- **证据**：“update /api/v1/namespaces/prod-rec/deployments”（deployments 在 /apis/apps/v1 下，不在 /api/v1）；system:serviceaccount:prod-trade:order-service 对 prod-user 的 configmaps 做 patch；prometheus 的 SA 对 deployments 做 update；argocd 控制器 update logging 命名空间的 events。所有 requestReceivedTimestamp 都是 .000000Z。唯一的 RequestResponse 记录里 Secret 的 metadata.annotations 写了 "note":"plain=Ord#Shard16-2025"，真实 Secret 不会有这种注解。
- **建议**：用真实审计事件模板：objectRef、userAgent、auditAnnotations、正确的 /apis/apps/v1 路径、与角色相符的主体；插入的敏感记录改成 last-applied-configuration 注解或 stringData 之类现实中会出现口令的位置；时间戳带随机毫秒。

## internet-08〔major / 严重〕风控与支付部/汇岚支付通道对账差异明细（2026年10月）.xlsx

- **问题**：“金额不一致”行的两边金额相等但差额非零；明细是按 4 种类型循环、每天一行，与 scenario（10·15 重复回调集中在中旬）及汇岚邮件（10 月 15 日差异 412 笔）矛盾。
- **证据**：“金额不一致”行：1384/1384/差额 20、63/63/1、88/88/15、981/981/4。差异类型严格按 长款、短款、金额不一致、重复回调 循环；结算主体和处理人也循环；交易日每行 +1 天（46296、46297……）。“重复回调”每 4 行出现一次，分散在整个月，10·15 当天并没有集中。msg 里的汇总 csv 写 10 月 15 日差异 412 笔。
- **建议**：金额不一致行让我方金额与通道金额不同，差额等于二者之差；让 10 月 15 日附近集中大量“重复回调”行（至少 30-60 行，说明其余省略在备注里）；其他日期的差异零星分布。

## internet-09〔major / 严重〕法务部/对象存储公开桶事件法律意见书（加密）.docx；行政部/关于开展个人信息保护合规自查的通知.ofd；法务部/汇岚支付通道服务协议2026（加密）.pdf；邮件/风控与支付部/汇岚支付10月结算差异确认.msg；SRE/成本/2026年10月云资源与IDC成本分摊.xlsm

- **问题**：这 5 个文件的 risks 声明了 bulk_pii_exposure（大量个人信息暴露），但文件里只有少量员工、商务联系人或公司对公账户，没有成批个人信息。
- **证据**：法律意见书：只有 2 个电话和 1 个邮箱，没有任何用户 PII 值（只在叙述里提到约 4.2 万人）；OFD 通知：3 位检查组员工的电话；汇岚协议：3 个联系人电话和 1 个公司结算账号；.msg：对方公司 1 个备付金账号与 1 个电话；xlsm：3 个人名和 3 个电话。对照真正的 bulk 文件，抽样表有 30 个身份证，奖金 PDF 有 5 个身份证加银行卡。
- **建议**：去掉这 5 个文件的 bulk_pii_exposure；或在文件里真的放入成批个人信息（例如把意见书附表做成 37 个对象的导出清单片段）。

## internet-10〔minor / 一般〕SRE/台账/生产环境账号与密钥台账（2026Q3）.xlsx

- **问题**：批注挂错行，且 18-34 行是机械填充。
- **证据**：批注 F11（骆诗雨：“ClickHouse 还有个 default 账号没删，口令为空，只绑在 10.81.70.0/24”）挂在“容器平台（Kubernetes）”行；ClickHouse 对应的“数据仓库”在第 12 行。manifest 的 where 写“系统清单!F11 批注”，位置字面相符但语义对不上。18-34 行（Kafka×3、Redis×3、ES 热节点×4、ClickHouse 分片×4、etcd×3）的“上次轮换”按日历逐行 +1 天（09-10、09-11 ……09-26）；前 17 行的轮换日期也是按月日同时递增（04-03、05-04、06-05……）。scenario 里“计划年底迁入 Vault”在表内没有任何体现。
- **建议**：批注改挂 F12（数据仓库行）并同步 manifest 的 where；轮换日期改为不规则的真实日期；表里补一行“迁移 Vault 计划”或从 scenario 删掉该描述。

## internet-11〔minor / 一般〕产品部/运营导出/国庆拉新活动注册用户明细.csv；风控与支付部/实名认证复核抽样（2026年8月 520人）.xlsx；行政部/芃屿科技员工通讯录（2026年10月版）.xlsx

- **问题**：大表是严格的取模分布，太整齐，真实导出不会这样。
- **证据**：国庆 CSV：560 行，每天恰好 80 行，每个渠道恰好 112 行，已发券与风控拦截恰好 420:140（3:1）。实名认证抽样：复核人 阮清扬/寇语嫣/麦嘉琪 轮流（174/173/173）；渠道循环；117/520 行（22%）设备型号与渠道矛盾（iPhone 来自华为应用市场/小米应用商店，Android 机型来自 App Store）。通讯录：工号公差 29、分机公差 11，且工号按部门排序递增。
- **建议**：用加权随机替代取模；渠道与设备型号做联动（App Store 只配 iPhone）；通讯录工号按入职时间乱序。

## internet-12〔minor / 一般〕架构/容器平台K8s 1.30升级方案（v2.3）.docx；平台研发部/文档/配置中心接入规范V2.1.docx；安全部/生产数据库临时访问审批单-DBA-20261012.docm；平台研发部/ucenter/deploy/helm/values-prod.yaml

- **问题**：文档元数据或内容里的时间线自相矛盾。
- **证据**：K8s 方案：core.xml 的 modified=2026-04-20，但修订时间 04-22、批注时间 04-23。配置中心规范：modified=2026-09-02，修订时间为 09-05T15:00。审批单 docm：modified=2026-10-12T02:15Z，正文却已有 10-13、10-14 的执行记录与 DROP USER；且“只读访问有效期不超过 72 小时”与“安全部意见：放宽到 52 小时”冲突（52<72 不是放宽）。helm values-prod.yaml 注释“配置中心迁移批次一之前的版本”（批次一为 9 月 1-4 日），image tag 却是 2026.11.04-3f1c2a。
- **建议**：让 modified/lastModified 不早于最后一条修订、批注或正文日期；审批单把“放宽”改为实际更长的时段或去掉；values 的 tag 改成 9 月以前的日期。

## internet-13〔minor / 一般〕客服部/坐席工具/SoftPhone/AgentClient.ini；客服部/扫描件/用户账号注销申请书（扫描件）.pdf；客服部/kefu-ticket/Web.config

- **问题**：同一客服系统在几个文件里的细节对不上。
- **证据**：AgentClient.ini 写工号 ZW1137、分机 6337，坐席分配表里 ZW1137 的分机是 6336（6337 是 ZW1138）。注销申请书（9 月 21 日）受理坐席 kf0122，而 kf0122 属于 10 月 30 日为双十一扩容新开的 kf0101-kf0140，开通日期是 11 月上旬。Web.config 用 System.Data.SqlClient 连 SQL Server，画像与台账里客服工单系统是 MySQL kefu。夜班交接记录写“SRE 扩了两个实例”，但工单系统是 Windows IIS 单机应用。
- **建议**：AgentClient.ini 的分机改 6336，或表里改成 6337；注销申请书换成 kf00xx 的老坐席；Web.config 改为 MySqlClient 连接串，或把画像改成 SQL Server；交接记录改成“重启应用池/加了一台应用服务器”。

## internet-14〔minor / 一般〕客服部/呼叫中心/sip-trunk.conf

- **问题**：同 my.cnf 一类的问题：Asterisk sip.conf 的 peer 配置缺节头。
- **证据**：文件第 3 行直接是 type=peer、host=sip.yuxin-sms.example、username、secret，没有 [yuxin-trunk] 之类的节头；manifest 声明 key_path_config。
- **建议**：补 [yuxin-trunk] 节头，where 写成“[yuxin-trunk] secret”。

## internet-15〔minor / 一般〕SRE/Navicat/生产数据库连接（骆诗雨导出）.ncx；数据部/推荐模型/召回模型离线评估.ipynb

- **问题**：工具包默认值露出来，像是别处遗留的名字，不贴合芃屿的员工账号。
- **证据**：Navicat 导出里 SettingsSavePath="C:\Users\lcbnk\Documents\Navicat\MySQL\Servers\ucenter-主库"；ipynb 的 metadata 里有键 "lcbnk"。lcbnk 来自 testdata/tools/fmtkit/opsfmt.py 的 WIN_USER_DEFAULT。骆诗雨的域账号是 PENGYU\luo.shiyu。
- **建议**：在生成脚本里覆盖 win_user 为 luo.shiyu（ncx 路径用 C:\Users\luo.shiyu\...）；ipynb 的 metadata 键换成中性名。不要改 tools，在行业脚本里绕开即可。

## internet-16〔minor / 一般〕归档/镜像同步/harbor离线同步工具包.zip

- **问题**：sync.sh 里 smbclient 口令写法是错的（%%），解析出来的口令不是 Img#Sync2026；时间线也有疑点。
- **证据**：sync.sh 第 4 行：smbclient //10.81.40.60/images -U sync%%Img#Sync2026 -c 'prompt; mput *.tgz'。smbclient 的格式是 user%password，%% 会让口令变成 %Img#Sync2026。生成器 mailarc.py 第 200 行是字面的 %%。scenario 说“618 前”，images.txt 里却是 order-service:6.8.2（App 6.8 是 10 月才灰度）。
- **建议**：改成 sync%Img#Sync2026；镜像版本改成 6.6.x 或把 scenario 改成 10 月。

## internet-17〔minor / 一般〕归档/历史资料/2019清结算系统外包交付资料.zip；归档/K8s升级/etcd快照与恢复脚本-20260512.7z；平台研发部/ops-admin/调试/运营后台登录抓包（2026-10-16）.har；SRE/作战室/双十一值守须知（内网门户存档）.html；数据部/数据分级分类与脱敏规范（征求意见稿）.odt

- **问题**：内容偏单薄，与文件名或 scenario 的“资料包”“快照与恢复脚本”不相称。
- **证据**：“2019 清结算系统外包交付资料”只有 3 行的账号移交清单 CSV 和 1 行的部署说明；“etcd 快照与恢复脚本”只有 3 行 backup.sh 和 1 行升级窗口.txt，没有恢复脚本也没有快照，且升级窗口写 01:00-04:00，K8s 方案写 00:00-04:00；HAR 只有 2 条请求，两条 time 都是 120.0，无 headers 与 timings；值守须知 HTML 只有 4 段；ODT 规范正文约 600 字。
- **建议**：补成合理体量：交付资料里加部署手册、接口说明、网络拓扑；7z 里加 restore.sh 与校验文件；HAR 至少 8-10 条请求并带真实头与耗时；窗口时间与方案对齐。

## internet-18〔minor / 一般〕客服部/扫描件/用户账号注销申请书（扫描件）.pdf；扫描件/知微客服新坐席保密承诺书签字页（扫描）.jpg；截图/作战室白板照片（双十一值守）.jpg；扫描件/栈桥云机房进出登记表（2026年11月）.tif

- **问题**：图片形态与 scenario 描述不符。
- **证据**：注销申请书 scenario 说“用户手写”，图上是打印体，没有手写或手写签名；保密承诺书“签字页”只有打印的名单，没有签字；“白板照片”是平白底上的蓝色打印字，没有白板的透视、反光与笔迹；机房登记表整页只有 3 行记录，其余空白。三张扫描件共用同一套底纹与字体。
- **建议**：scenario 改成“打印件扫描”，或叠加手写字体、签名图章；白板图加噪点、倾斜与笔迹字体；登记表加表格线与更多行。

## internet-19〔minor / 一般〕日志/pay-gateway/pay-gateway-2026-10-15.log；日志/app-gateway/access-20261015-2040.log；日志/ucenter/login-risk-20260912.log；客服部/日志/kefu-ticket-ops-20261111.log

- **问题**：日志模板化明显，毫秒位恒为 000，行内容单一。
- **证据**：pay-gateway 234 行只有 5 种模板，waiters 在 95-795 之间随机跳动；所有时间戳毫秒都是 ,000。app-gateway 只有 1 个 UA（Yuji/6.7.2 Android 14），并有 35 行 POST /api/v3/pay/notify/huilan 用手机 UA 从客户端 IP 发来（支付回调应来自汇岚地址、UA 为 HuilanNotify）。kefu-ticket 日志 231 行 9 种模板，工单号是随机 6 位数。
- **建议**：毫秒位随机；加入 iOS、H5 的 UA 与更多接口；回调行只出现在汇岚地址段；waiters 随时间单调上升后下降；工单号按序列递增。

## internet-20〔minor / 一般〕安全部/屿集App后台等保三级测评报告（摘要）.pdf；energy/安全防护/2025年度电力监控系统等保测评报告（摘要）.pdf

- **问题**：跨行业对比：两份等保摘要的骨架和句式相同，且正文里写了“（虚构）”；internet 这份的 H-01 把应用域名与数据库 IP 配错。
- **证据**：两份都是“测评对象…定级第三级。…综合得分 xx 分，结论‘基本符合’。高风险问题 N 项、中风险 M 项、低风险 K 项”，随后“二、高风险问题”四列表（编号/问题/涉及资产/整改要求）、“三、中风险问题（节选）”M-01…、“四、整改/复测安排”加报告全文链接，均为 2 页。问题条目、主体与数字全不相同，所以是同一种文档的自然相似，不是照抄换名。但 internet 这份正文有“临屿市网络安全等级测评中心（虚构）”，真实报告不会写“虚构”（测试标记已在页脚）。另外 H-01 写“ucenter.pengyu-tech.example（10.81.40.11）”，应用 ucenter 的 IP 是 10.81.20.11，10.81.40.11 是 ucenter-db01。
- **建议**：删去正文里的“（虚构）”；H-01 资产改为 ucenter-db01.pengyu-tech.example（10.81.40.11）；中风险条目与措辞再做一些行业化改写。

## internet-21〔minor / 一般〕SRE/kubeconfig/prod-ly1-oncall.yaml；证书/ca、证书/api-gateway、证书/kefu、证书/legacy-admin 下的证书

- **问题**：两处小的真实感瑕疵。
- **证据**：kubeconfig 的 JWT 第三段是 c2lnbmF0dXJl，解码就是字面的 “signature”；正常 SA token 的签名是 256 字节随机值。所有证书（根 CA、api 网关、kefu、legacy-admin）的有效期都是 2024-05-20 到 2034-05-18，叶子证书的有效期与根 CA 完全相同，且给 2019 年外包的老后台签的证书也是 2024 年签发。
- **建议**：JWT 签名换成 342 字符随机 base64url；叶子证书有效期改成 1-2 年且 notBefore 各异。
