# media（广电传媒）测试语料报告

生成脚本：`testdata/generators/media.py`（单位画像：组织、部门、45 名人员、16 个业务系统、网络与设备、外部单位、共用口令、推流密钥）+ `testdata/generators/media/`（`_util` 公共小工具，以及 office、sheets、pdfimg、text、code、ops、mailarc 七个模块）+ 共享工具 `testdata/generators/_lib/`（未改动）。

全部内容虚构。单位、人员、厂商、频道、节目、剧目和系统名均为编造；域名只用 `*.example`，公网地址只用 192.0.2.0/24、198.51.100.0/24、203.0.113.0/24，内网用 10.91.0.0/16，组播用 239.91.0.0/16，AWS 密钥只用官方 EXAMPLE 值。每个文件带“测试样本·虚拟数据”标记。

## 0. 单位画像摘要

- 单位：泱声广电传媒集团有限公司（泱声传媒），域名 `yangsheng-media.example`，AD 域 `corp.yangsheng-media.example`（NetBIOS `YANGSHENG`）。自办频道频率：泱声卫视、泱声新闻综合频道、泱声都市生活频道、泱声之声 FM98.6；融媒体客户端“泱视频”。
- 部门 10 个：技术中心、播出部、新闻中心、新媒体中心、总编室、广告部、节目制作部、传输部、版权运营部、行政部。
- 人员 45 名（姓名、拼音账号、部门、岗位、工号 YS 开头、手机、邮箱、身份证号、分机，按固定种子生成）。
- 业务系统 16 个：播出控制系统（硬盘播出，主备）、媒资管理系统、非编网共享存储、新闻采编系统、融媒体发布平台、新闻节目串联单系统、直播推流平台、版权管理系统、CDN 回源、广告编排系统、新媒体账号管理系统、泱视频 App 后端、IPTV 头端、卫星传输监控平台、AD 域、运维堡垒机。
- 网络：10.91.0.0/16，分核心服务区 10.91.1.0/24、播出网 10.91.10.0/24（经单向导入网闸与应用区隔离）、应用区 10.91.20.0/24、非编网 10.91.30.0/24、IPTV 头端 10.91.40.0/24、传输网 10.91.50.0/24、VPN 地址池 10.91.200.0/24；互联网出口 203.0.113.32/28，有线运营商对接 198.51.100.40/29，IPTV 组播 239.91.0.0/16。网络设备 4 台：核心交换（华为风格）、互联网边界防火墙（FortiGate 风格）、播出网交换（H3C 风格）、传输网路由器（Cisco 风格）。
- 外部合作方 7 家（虚构）：凌波广电（播控）、墨渊软件（媒资、非编、采编）、星衡传输（卫星与 IPTV 头端）、云栈视讯（推流与 CDN）、鸿影文化（版权方）、晨曦广告（广告代理）、泱州有线（IPTV 合作运营商）。
- 时间线：2026 年 3 月到 11 月。6 月替换播控主备服务器；9 月 20 日马拉松外场直播；9 月 25 日中秋晚会直播；10 月 1—7 日国庆安全播出保障期；11 月安全播出检查。
- 共用口令：播控、媒资、直播推流、网络设备、VPN、发布平台、IPTV 头端、卫星监控、串联单、采编、非编、App 后端、广告编排、CDN 鉴权、编码器出厂口令、SNMP 只读/读写等，在不同格式的文件里重复出现。按 manifest 统计，跨 ≥3 种格式的口令复用组共 20 个。推流密钥 4 条，CDN A 型鉴权 KEY 1 条。
- 加密文件与打开口令所在文件：版权谈判 docx、版权许可合同 pdf → 晚会技术保障群聊天截图（OCR 文本登记）；加密 zip → 回复邮件中另发的口令；p12、pfx → 证书口令登记文本；jks → Tomcat server.xml；kdbx → 运维口令库启用通知邮件。

## 1. 数量统计

文件 149 个，埋设值 987 个。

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
| phone | 146 | id_card | 35 |
| bank_card | 14 | uscc | 8 |
| account | 119 | credential | 160 |
| private_key | 4 | access_key | 13 |
| connection_string | 9 | password_hash | 32 |
| certificate | 5 | mac | 4 |
| cidr | 9 | host | 56 |
| business_system | 15 | person | 132 |
| organization | 23 | department | 11 |

### 7 种风险（声明该风险的文件数）

| 风险 | 说明 | 文件数 |
|---|---|---:|
| plaintext_credential | 明文凭据暴露 | 96 |
| password_reuse | 口令复用 | 69 |
| privileged_account_exposure | 高权限账号暴露 | 58 |
| default_or_weak_password | 默认 / 弱口令 | 35 |
| bulk_pii_exposure | 大量个人信息暴露 | 23 |
| sensitive_hidden_content | 隐藏内容含敏感信息 | 10 |
| external_reference_honeytoken | 外链 / 蜜标 | 26 |

### 28 个特征（声明该特征的文件数）

| 特征 | 说明 | 文件数 | 特征 | 说明 | 文件数 |
|---|---|---:|---|---|---:|
| hidden_sheet | 隐藏工作表 | 2 | very_hidden_sheet | 深度隐藏工作表 | 1 |
| hidden_row | 隐藏行 | 1 | hidden_column | 隐藏列 | 2 |
| hidden_slide | 隐藏幻灯片 | 2 | hidden_text | 隐藏文字 | 2 |
| comment | 批注 | 5 | revision | 修订痕迹 | 2 |
| speaker_notes | 演讲者备注 | 4 | doc_properties | 文档属性含信息 | 29 |
| macro_flag | 宏工程存在 | 3 | merged_cells | 合并单元格 | 6 |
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

## 2. 第 6.1 节验收命令的实际输出摘要

以下命令都在本环境（Linux）实际运行，都没有使用宽松参数。

| 检查 | 命令 | 结果 |
|---|---|---|
| 生成 | `python3 testdata/generators/media.py` | 退出码 0：`media：149 个文件，manifest 已写入 /home/user/duet/testdata/corpus/media/manifest.json`；末行 `数量与篇幅下限：全部满足`。配额行：files=149、docx=6、xlsx=7、xlsx_large=1、pptx=3、pdf=5、images=12、configs=14、logs=6、code=16、code_langs=15、mail=7、archives=11、netdev=4、netdev_vendors=4、opsconn=6、keys=13、devtools=7、remote=5、planted=987、reuse_groups=20、gbk=6、utf16=5、crlf=20、total_bytes=2972321；截图种类 terminal 4、chat 1、table 2、scan 2 |
| validate | `python3 -m fmtkit.validate ../corpus/media --strict` | 退出码 0：`汇总：文件 149 个（2902.7 KB），埋设值 987 个：已核验 987（其中依据 ocr_text 68）；错误 0，警告 0。通过` |
| coverage | `python3 -m fmtkit.coverage ../corpus/media --markdown` | 本行业一行：`\| media \| 149 \| 987 \| 6 \| 2687.7 \| 100 \| 7 \|`；7 种风险全部非 0；`没有任何文件触发的结构（0）：无`；`fmtkit 不支持（应登记在 gaps）的附录 B 条目（6）：xlsb、ppt、wps、dps、evtx、mdb` |
| windows_check | `python3 -m fmtkit._selftest.windows_check ../corpus/media` | 退出码 0，`合计 18 项：失败 0，跳过 10`（见下表） |
| 确定性 | PYTHONHASHSEED=1 与 =2 各生成一次，`find … -print0 \| sort -z \| xargs -0 sha256sum` 后 diff | diff 为空，150 个文件（含 manifest.json）哈希完全一致 |
| winpath_check | `python3 -m fmtkit._selftest.winpath_check ../corpus/media` | 退出码 0：`路径检查：文件与目录 296 个，压缩包成员 18 个，问题 0 个。通过` |
| 跨行业相似度 | `python3 /mnt/project-files/duet-industries/notes/xcheck.py media`（在 testdata 下） | `media 3`：剩下 3 条都是返工说明列出的例外——doc 和 xlsm 里 OLE/VBA 二进制结构被解成汉字的乱码行各 1 条，bmp 截图里工具包自动画的 Excel 菜单栏文字 1 条；场景相似度超过 0.7 的条目为 0 |
| 工具包未改动 | `sha256sum -c --quiet /home/user/tools.sha256`（在 testdata/tools 下） | 无不一致输出，工具包未改动 |

windows_check 汇总表（Linux 上只有 openssl 能运行；其余 10 项因缺少 Windows 工具跳过，**这 10 项未验证**）：

```text
检查               通过     失败     跳过
7z                0      0      1
tar               0      0      1
openssl           8      0      0
sshkeygen         0      0      1
certutil          0      0      1
opc               0      0      1
gdi               0      0      1
edge              0      0      1
pdf               0      0      1
jet               0      0      1
richedit          0      0      1
合计 18 项：失败 0，跳过 10
```

未验证的 10 项：7-Zip、bsdtar、ssh-keygen、certutil、.NET Package.Open、System.Drawing、Edge 解码 webp、Windows.Data.Pdf、Jet OLEDB、RichEdit。

抽查 11 个文件（返工后重跑，选的是改写过的文件）：播出部门户测试通知 html、厂家远程维护须知 mht、三封 eml（口令库启用通知、冒充云栈视讯的提醒邮件、国庆前传输链路检查摘录）、传输网路由器巡检 rst、泱视频后端 adoc、证书口令备忘 txt、广告代理合同 rtf、媒资接口说明 docx、融媒体技术平台汇报 pptx。用 `fmtkit.extract` 读出正文，内容与场景一致，没有占位文字；媒资接口说明 docx 没有重复段落。另对全部 149 个文件做了两项全量扫描：需求列出的 6 个占位词命中 0；跨文件重复的中文长句 0 条。

## 3. 没做到的地方与不满意的样本

- 初稿有 64 条场景/正文与先完成行业（主要是 energy）过于相似：文件计划基本照 energy 逐个对应，场景句式和部分正文（门户通知、厂家接入说明、口令库邮件、巡检手册、部署手册、证书口令记录、CSV 表头、合同结尾、补丁说明等）只换了单位和系统名。已按广电业务逐条改写场景，并重写了这些文件里自己写的正文、注释和表头；顺带把相似度在 0.6—0.7 之间、同样照搬句式的 30 余条场景也改了。改写后 xcheck 只剩 3 条工具包结构数据的例外。不过文件清单本身（哪些格式、各放什么类型的凭据）仍与 energy 大体一一对应，这一点没有推倒重来。
- windows_check 中的 10 项在 Linux 上跳过，没有交叉验证（见上），需要在 Windows 上复验（第 6.2 节）。图片里的中文只能靠 OCR 文本登记，没有人工看图。
- 附录 B 中 xlsb、ppt、wps、dps、evtx、mdb 6 项工具包不支持，已按 gaps 登记，没有生成。
- 代码文件 16 个，按语言计是 15 种（code_langs=15）：`_lib/quota.py` 的 LANG_OF 把 ts 与 vue 都归为 js/ts。已满足下限（6），只是语言数比文件数少 1。
- 华为、H3C 风格设备配置和 FinalShell 中的口令密文，是工具包生成的“格式正确的虚构密文”，不能用真实算法解开。存储为哈希或不可逆密文的网络设备口令，不计入弱口令风险，所以防火墙和核心交换的配置没有声明 default_or_weak_password。
- 加密压缩包只有 ZipCrypto zip 一种。7z 用纯 Python 写入，不加密；rar 只有存储方式。
- KeePass 库和泱视频 App 的 SQLite 缓存体量偏小（条目和表都只有几个）。
- nginx 指令语法不被工具包当作“配置键路径”，所以 CDN 回源 origin.conf 虽然有鉴权 KEY，但没有声明 key_path_config 特征。
- docx 的“正文 ≥1500 字”和代码的“≥80 行非空行”都已达标。其中 ts、php、kt、sh、ps1、bat、vbs 这 7 个代码文件的初稿不到 80 行，后来补写了实际逻辑（重试、日志、参数校验、结果汇总等），不是靠空行或注释凑数。
- 协作事故：编写过程中，我运行了共享 scratchpad 里的 partial.py，没注意到它已被别的子 agent 改成生成 manufacturing，结果把 `testdata/corpus/manufacturing/` 清空成只剩 manifest.json。我没有动它（不在我的范围）。后来再看，该目录已重新生成（147 个文件加 manifest.json），但我没有核对内容。详见 `/mnt/project-files/duet-industries/notes/media-issues.md` 第 2 条。

## 4. 绕开的工具包缺陷

### 4.1 properties 转义

同 energy 报告 4.1。media 的 `广告编排系统/ads-sync/application.properties` 用 `T.write_text(body, ext="properties", marker_prefix="# ")` 手写，值不转义。

### 4.2 PdfBuilder.wrap：keep 子串比整行还宽时被静默按字符折断

- 现象：`paragraph()` 和 `table()` 的 `keep` 参数文档写的是“不允许折断……埋设值放这里可保证抽取时连续”，但 `wrap()` 遇到单个单元比整行可用宽度还宽时，会走“按字符硬折”分支，keep 子串也被折断，既不报错也不告警。直到 `Manifest.add(check=True)` 才报“埋设值找不到”，看不出是排版原因。表格单元格窄，长 URL、长主机名最容易触发；11pt 正文里一条约 100 字符的 RTMP 推流地址也会触发（9pt 不会）。
- 最小复现（原工具包）：

  ```python
  from fmtkit.pdf import PdfBuilder; from fmtkit import extract as X
  u = "rtmp://push.live.yangsheng-media.example/live/marathon-cam01?auth_key=1790000000-0-0-0a1b2c3d4e5f"
  b = PdfBuilder(); b.table([["机位", "推流地址"], ["1", u]], col_widths=[60, 200], size=10, keep=[u])
  a = b.build(); print(u in "\n".join(X.extract(a.data, "a.pdf").texts))   # False
  ```

- 绕开：版权许可合同里的版权系统主机名、马拉松分配表里的推流地址，都不放进表格单元格，改放正文段落，并用 9–10pt 字号。
- 建议修改：放不下时立即报错，让调用方当场知道。我在工具包副本上打补丁后，上面的复现会抛出 ValueError，放得下的 keep 不受影响。在补丁版上运行 `python3 -m fmtkit.selftest`，结果为“自测通过：模块失败 0 个，validate 通过，确定性通过”。也可以改成 `warnings.warn` 后照旧折断。

```diff
--- a/fmtkit/pdf.py
+++ b/fmtkit/pdf.py
@@ -791,6 +791,8 @@
                 cur_w += tw
                 continue
             # 单个单元比整行还宽：按字符硬折
+            if t in keep:
+                raise ValueError("keep 子串 %r 宽 %.1fpt，超过可用行宽 %.1fpt，无法保持连续" % (t, tw, avail))
             for ch in t:
                 cw = text_width(ch, size, font)
                 if cur and cur_w + cw > avail + 0.01:
```

### 4.3 使用中遇到、但不算缺陷的情况（供参考）

- `images` 写 TIFF 默认不压缩，860 像素宽的扫描件超过单文件 2 MB 上限。`扫描件/国庆特别直播节目播出审批单.tif` 生成时临时 `set_tiff_compression("lzw")`，用完恢复（同 energy 报告 4.2）。
- 文本核验按字面匹配。Rust 里 `Ipv4Addr::new(239, 91, 1, 1)` 这种非点分写法匹配不到，所以在源码里加了一行含点分地址的注释（源码作者写注释说明组播地址，符合场景）。
- `ids.looks_weak` 会把“字母 + @ + 2–8 位数字”的口令判为弱口令。网络设备共用口令最初是 `Yangsheng@123`，但长度超过 12，不被判弱，validate 因此报警告，后来改为 `Ysmedia@123`。

## 附：文件计划与场景清单

| # | 路径 | format | 场景 |
|---:|---|---|---|
| 1 | CDN回源/nginx/conf.d/origin.conf | conf | CDN 回源服务器的 nginx 站点配置，A 型鉴权主 KEY 直接写在 auth_typeA_secret 指令里 |
| 2 | IPTV头端/编码器批量配置/encoder-batch.conf | conf | 寇志强 7 月扩容 IPTV 头端时用星衡给的 Windows 批量工具导出的编码器清单（CRLF），6 台每台一组 ip、mac、user、pass，口令都还是出厂的 |
| 3 | 串联单系统/db/init_rundowndb.sql | sql | 国庆特别直播要改三审流程，车文博 9 月 28 日从串联单生产库拉数据给测试库做的初始化脚本，编辑记者的口令哈希是不加盐 MD5，sys_config 里还插了发信口令和通稿接口令牌 |
| 4 | 串联单系统/rundown-web/WEB-INF/classes/datasource.xml | xml | 串联单 Web 包解开后 WEB-INF/classes 下的数据源 XML，测试环境和生产用的是同一个包，所以 password 节点就是生产串联单库口令 |
| 5 | 传输部/卫星与IPTV备件库存（LibreOffice导出）.ods | ods | 牧云国庆前到上行站库房实盘后用 LibreOffice 更新的卫星与 IPTV 备件表，表尾顺手写了 9 月新改的上行站机房门禁密码，出库记录那页设成了隐藏 |
| 6 | 公文/关于做好2026年国庆期间安全播出工作的通知.ofd | ofd | 国庆前一周集团办公室发文布置安全播出保障，播出部从公文系统下载了 OFD 版通知转给值机班组，第三条留了总编室值班邮箱 |
| 7 | 卫星传输监控/satmon-poller/poller.cfg | cfg | 卫星传输监控平台轮询程序的配置，SNMP 读写团体名和平台 Web 口令都在里面 |
| 8 | 卫星传输监控/satmon-poller/sat_snmp_poller.py | py | 传输部景浩写的卫星上行设备 SNMP 采集脚本，监控库连接串和 SNMP 读写团体名都写在源码里 |
| 9 | 合同/2026年度卫视广告代理合同（晨曦广告）.rtf | rtf | 年初给晨曦广告开素材上传账号时，符嘉怡要对照合同条款，就从合同管理系统导出了这份卫视年度代理合同的 RTF，第三条把上传账号的初始口令 123456 写进了合同正文 |
| 10 | 培训/新媒体编辑账号安全培训.odp | odp | 新媒体中心账号运营蓝心悦 2026 年 6 月为新入职编辑准备的账号安全培训 ODP 课件，备注里记了编辑部公用电脑口令 |
| 11 | 备份/IPTV编码器配置备份/iptv-enc01_cfg.bin | binary | 寇志强扩容前从 1 号 IPTV 编码器网页“备份配置”下载的 .bin，用 strings 就能看到组播地址和头端 iptvadmin 的口令 |
| 12 | 媒资上云/main.tf | tf | 祁星宇 8 月把 2018 年以前的节目成片转到云上冷归档做试点，main.tf 里另建了一个放检索索引的 RDS，account_password 写成了字面值 |
| 13 | 媒资上云/terraform.tfstate | tfstate | 试点第 4 次 apply 后的状态文件，RDS 连接地址和标了 sensitive 的索引库口令在 JSON 里都是原文 |
| 14 | 媒资上云/terraform.tfvars | tfvars | 祁星宇本机跑 apply 用的变量文件，整个 媒资上云 目录后来被原样拷到技术中心共享盘，冷归档子账号的 AccessKey 对也跟着过去了 |
| 15 | 媒资管理/MamClient/MamClient.exe.config | xml | 非编工作站上墨渊媒资客户端的 exe.config，等保 H-03 所说的口令写在非编客户端配置里就是这个文件 |
| 16 | 媒资管理/mam-archiver/src/main/java/com/yangsheng/mam/archive/NearlineArchiver.java | java | 墨渊软件交付、媒资管理员祁星宇改过的近线归档定时任务 Java 源码，数据库口令写成了常量 |
| 17 | 媒资管理/scripts/mam_weekly_backup.sh | sh | DBA 庞晓楠放在媒资库服务器 cron 里的周备份脚本，expdp 用的媒资应用账号口令直接写在变量里 |
| 18 | 媒资管理/媒资管理系统对外接口说明V2.4.docx | docx | 5 月媒资库迁移后，车文博在祁星宇的接口说明上开着修订把只读口令改成新的就直接发给了采编、串联单和发布平台的开发方，删除线下的旧口令和插入的新口令都还在文档里 |
| 19 | 媒资管理/媒资编目导出（2026年9月入库）.tsv | tsv | 媒资管理员祁星宇 10 月初为版权运营部核对 9 月入库素材导出的编目清单，文件头记了导出用的媒资应用账号 |
| 20 | 安全播出/2026年国庆期间安全播出保障方案与应急预案.docx | docx | 播出部播控工程师卜振华 2026 年 9 月起草、技术中心主任宁致远修订的国庆安全播出保障方案送审稿，审阅批注里写了播控服务器管理员口令 |
| 21 | 广告编排系统/AdSync/AdSyncService.cs | cs | 晨曦广告驻场开发交付的广告串同步服务 C# 源码，广告库连接串和播控导入接口口令写成了常量 |
| 22 | 广告编排系统/ads-sync/application.properties | properties | 广告编排系统向播控系统推送广告串的同步服务 Spring 配置，同时带着广告库和播控两套口令 |
| 23 | 广告部/2026年10月卫视广告编排与插播统计.xlsm | xlsm | 广告部符嘉怡 10 月底核对卫视广告实际插播情况、计算漏播补播金额的带宏工作簿 |
| 24 | 应急预案/卫星上行中断应急切换预案.odt | odt | 传输部卫星上行值班员景浩 2026 年 3 月春分日凌前用 LibreOffice 修订的上行中断切换预案，自己在编码调制器一段加批注提醒出厂口令没改 |
| 25 | 开发调试/融媒体发布平台登录抓包（2026-08-21）.har | har | 8 月 21 日早班编辑反映发布平台登录要等十几秒，车文博借编辑喻婷的账号复现后导出的 HAR，没脱敏就附进了问题工单，登录请求体和返回的 JWT 都在 |
| 26 | 归档/传输/外场推流机批量配置说明.txt | zip | 翟浩然 9 月 22 日发给外场技术组的推流笔记本配置脚本，邮件网关拦 zip，就把包改名成 .txt；Set-PushProfile.ps1 里写着 svc_livenb 口令和晚会推流地址 |
| 27 | 归档/厂家交付/凌波播控V6.2.1补丁交付包.rar | rar | 国庆第一天出现主备播出列表同步延迟，凌波广电 10 月 2 日晚交付的 6.2.1 补丁包（RAR，仅存储），升级说明里给了只在升级窗口启用的维保账号和口令 |
| 28 | 归档/历史资料/2018年硬盘播出系统竣工资料.zip | zip | 档案室 3 月整理旧光盘时拷出来的 2018 年硬盘播出竣工资料，当年在 Windows XP 上打包，文件名是 GBK；移交账号里字幕机 cgadmin 的口令到现在还能登录 |
| 29 | 归档/播出网补丁/2026Q3播出工作站离线补丁包.zip | zip | 乔一帆 8 月做的播出工作站三季度补丁包，外层说明写着经网闸摆渡到备播服务器再装，套了三层 zip，最里面 install.bat 的 net use 后面跟着 playadmin 的口令 |
| 30 | 归档/数据库/adsdb-config-20260815.sql.bz2 | bz2 | 符嘉怡 8 月 15 日把晨曦广告素材改成 FTP 投递后留的参数更新脚本（bz2 压缩），sys_param 的 UPDATE 语句里就是投递口令 |
| 31 | 归档/数据库/cmsdb_users-20260901.sql.gz | gz | 9 月发布平台改版前，车文博把 cms_user 表导出压缩后交给改版外包做账号迁移测试，45 名编辑记者的手机号原样在里面，pwd_md5 列是不加盐 MD5 |
| 32 | 归档/日志/playout-logs-202609.7z | 7z | 黑场事故调查时打包的播控客户端 9 月日志（7z），其中一条 ODBC 重试日志带出了 sa 口令 |
| 33 | 归档/日志/sslvpn-auth-20260925.log.xz | xz | 9 月 25 日晚会当天的 SSL VPN 认证日志按天压成 xz 归档；10:15 云栈视讯工程师误输了 2025 年的旧口令，网关把这个错误口令原样记进 reason 字段 |
| 34 | 归档/晚会资料/2026中秋晚会联合制作人员资料（加密）.zip | zip | 桑语留在节目制作部共享盘的那份联合制作人员资料，和邮件附件用的同一个口令，csv 里是鸿影文化随行伴舞、乐手、摄像等 30 人的身份证号和手机号 |
| 35 | 归档/配置备份/iptv-encoder-proxy-conf.tgz | tgz | 头端改造前为了让值机员从一个地址进 6 台编码器网页而临时搭的 nginx 反代，寇志强 7 月 11 日打包备份，proxy_set_header 里写死了出厂账号的 Basic 头 |
| 36 | 归档/配置备份/live01-etc-20260926.tar | tar | 中秋晚会次日直播推流平台服务器 /etc 的夜间备份 tar，生产配置里有调度库口令和 CDN 鉴权 KEY |
| 37 | 总编室/编排工位/自动登录串联单.vbs | vbs | 总编室三个编排工位共用一个串联单账号，有人写了开机自动打开浏览器并填表登录的 VBS（ANSI），公共账号的口令写在常量 LOGIN_PASS 里 |
| 38 | 截图/CDN回源鉴权排查截图.png | png | 开发车文博 9 月排查泱视频直播回源 403 时截的终端，md5sum 命令里直接拼进了 CDN A 型鉴权主 KEY |
| 39 | 截图/IPTV组播频道表截图.bmp | bmp | IPTV 工程师寇志强 7 月给泱州有线核对组播频道时截的表格，最后一行写了头端管理地址和口令 |
| 40 | 截图/中秋晚会技术保障群聊天记录.jpg | jpg | 9 月 19 日晚中秋晚会技术保障群的截图：版权运营部贲晓雯、蒲子健把谈判方案和播映权合同的打开口令直接发在了 41 人的群里 |
| 41 | 截图/中秋晚会直播推流监控大屏.webp | webp | 新媒体中心 9 月 25 日晚会直播中截的推流监控大屏，用于事后复盘，面板角落显示了晚会推流密钥和平台运维账号 |
| 42 | 截图/主控机房监视器便签照片.jpg | jpg | 11 月安全播出检查时在主控机房监视器边框上拍到的便签照片，写着播控、字幕机和串联单系统的账号口令 |
| 43 | 截图/卫星传输监控平台登录页（记住密码）.gif | gif | 5 月 19 日凌晨卫星监控页面打不开，景浩截了登录页发给星衡传输报障，截图里浏览器自动填好的口令被点成了明文 |
| 44 | 截图/外场推流机测试推流截图.png | png | 直播运营翟浩然 9 月 24 日中秋晚会彩排时在外场推流笔记本上用彩条测试推流的截图，命令里是晚会正式推流地址 |
| 45 | 截图/媒资库数据泵导出截图.png | png | DBA 庞晓楠 8 月 15 日凌晨在媒资库服务器做全量逻辑导出时截的终端，expdp 命令行里是媒资应用账号和口令 |
| 46 | 截图/播控数据库播出列表核对截图.png | png | 播控工程师卜振华 9 月 27 日黑场事故后在播出工作站上核对主备播出列表时截的命令行，sqlcmd 带着 playadmin 口令 |
| 47 | 截图/晚会劳务费发放列表截图.png | png | 财务会计沙玲 10 月初发给节目制作部核对中秋晚会劳务费时截的发放列表，含演职人员收款账号 |
| 48 | 扫描件/国庆特别直播节目播出审批单.tif | tif | 总编室 9 月 28 日签批国庆当天特别直播节目的三审审批单，扫描成 TIFF 归档，票面有制片人和导演手机号 |
| 49 | 扫描件/晚会外请演员与嘉宾证件登记（扫描）.jpg | jpg | 节目制作部桑语 9 月 23 日为外请演员和嘉宾订酒店、办入场证时手写登记后扫描的表格，含身份证号 |
| 50 | 技术中心/2025年度播出系统等级保护测评报告（摘要）.pdf | pdf | 测评机构的正式报告有两百多页，柏青 1 月只摘了播出系统的高风险项发给播出部和传输部整改，每一项都写着涉及的主机地址和现场测出的出厂口令 |
| 51 | 技术中心/2026年第三季度播出网主机安全检查报告.docx | docx | 技术中心网络安全主管柏青在国庆保障前对播出网 23 台主机做季度安全检查后，10 月 12 日出具的检查报告 |
| 52 | 技术中心/ODBC/odbc.ini | odbc_ini | 总编室的卫星链路可用率月报和版权运营部的播映成本分摊表都在 rpt01 上跑，两个 DSN 的 PWD 行直接填了数据库口令 |
| 53 | 技术中心/Oracle客户端/tnsnames.ora | tnsnames | 媒资编目和新闻采编工位装 Oracle 客户端时一起拷的 tnsnames.ora，新闻库做了双节点负载均衡，下线的媒资 11g 旧库别名还没删 |
| 54 | 技术中心/SSL VPN登录审计导出（2026-09）.csv | csv | 柏青要确认凌波、云栈、星衡、墨渊四家 9 月的远程维护是不是都落在卫视停机检修时段，从 SSL VPN 导出了当月登录明细，认证失败的记录也保留了 |
| 55 | 技术中心/loudmon/src/main.rs | rs | 技术中心闵慧写的频道响度监测 Rust 程序，告警机器人令牌直接写在常量里 |
| 56 | 技术中心/scripts/Reset-NewsInterns.ps1 | ps1 | 系统管理员乔一帆给新闻中心实习记者批量开通域账号和采编账号的 PowerShell 脚本，统一初始口令和采编管理员口令都写在脚本里 |
| 57 | 技术中心/syslog/rsyslog-forward.conf | conf | 柏青 3 月把播出网交换机、网闸和应用区服务器的日志先汇到 log01、再转安全运营平台时写的规则，local6 单独走 6514 发往 soc 域名 |
| 58 | 技术中心/值班终端hosts/hosts | noext | 技术值班室终端在 2 月内网 DNS 迁移时解析失败过一晚，乔一帆随后把各业务系统、VPN 和推流入口全写进 hosts，还给播出网主机加了 bc 子域别名，迁移完也没删 |
| 59 | 技术中心/域账号导出（2026-11-02）.txt | txt | 乔一帆 11 月 2 日准备安全播出检查材料时用 PowerShell 导出的全量域账号（默认 Unicode 输出），用来核对 Domain Admins 和播出运维组里到底有谁 |
| 60 | 技术中心/运维口令库/技术中心运维口令库.kdbx | kdbx | 7 月起取代 Excel 台账的 KeePass 库，按“域与堡垒机 / 播出网 / 直播与CDN”分组，网闸管理口和 CDN A 型鉴权 KEY 也收了进来 |
| 61 | 技术中心/重要系统与播出设备账号台账.xlsx | xlsx | 技术中心柏青维护、乔一帆 8 月底复核的系统与播出设备账号台账，口令放在隐藏表，云密钥、CDN 鉴权 KEY 和卫视推流密钥放在深度隐藏表 |
| 62 | 播出部/2026年10月播出值班排班表.et | et | 隋雨晴 9 月 24 日排好的 10 月播出值班表（WPS 表格 .et），国庆七天带班领导固定为周岚，表下面列着五个人的手机号，方便半夜换班时互相找人 |
| 63 | 播出部/9·27泱声卫视黑场4秒播出事故调查记录（扫描件）.pdf | pdf | 播出部 9 月 28 日扫描归档的卫视黑场 4 秒事故调查记录单，技术值班在备注栏手写了播控服务器管理员口令 |
| 64 | 播出部/epg-export/epg_export.rb | rb | 开发车文博写的 EPG 导出 Ruby 脚本，播控库口令和泱州有线 EPG 投递 SFTP 口令都写在脚本里 |
| 65 | 播出部/主控机房值机交接班记录（2026-10-01夜班）.txt | txt | 主控机房值机员苗晨阳国庆当晚夜班结束时用记事本写的交接班记录（ANSI 编码），注意事项里写了网闸管理口令 |
| 66 | 播出部/内网门户/国庆保障期值机上岗测试通知.html | html | 播出部在门户发的国庆保障期值机上岗测试通知，柏青另存成 HTML 准备转给新来的上行站值机员，门户统计用的外链跟踪像素（蜜标）也一起存了下来 |
| 67 | 播出部/字幕机工具/gpi_trigger.c | c | 字幕机向播控服务器发 GPI 触发的 C 小工具源码，2018 年凌波工程师写的共享密钥至今没换 |
| 68 | 播出部/播出值机日志（2026年10月1日-10月7日）.log | log | 国庆七天主控机房三班值机员在值机系统里记的播出事件导出（ANSI），10 月 2 日凌晨记了凌波厂家远程登录播控，10 月 4 日传输部来核对时值机员把两个团体名原样记了下来 |
| 69 | 播出部/播出工作站自动登录.reg | reg | 6 月播控替换后播出工作站 ws02 重启要人守着输口令，凌波广电工程师留下这个 .reg 双击导入，Winlogon 下写死了 playadmin 和口令 |
| 70 | 播出部/播控客户端/PlayClient.ini | ini | 播出工作站 ws02 上凌波客户端的 PlayClient.ini（GBK、CRLF）；值机员嫌每次交接都要重新输口令，勾了记住密码，[登录] 节的密码就以明文落了盘 |
| 71 | 播出部/播控机房值机交接说明（杜一鸣→苗晨阳）.docx | docx | 中秋晚会技术组 7 月从主控机房借走值机员杜一鸣，他留给苗晨阳的交接说明里，怕口令被路过的人看到就设成了隐藏文字，还贴了一张查播控主备状态的命令行截图 |
| 72 | 播出部/泱声卫视2026年10月1日播出单.xlsx | xlsx | 播出部编单员栾佳 9 月 29 日编好、总编室鞠明月批注后的泱声卫视国庆当天播出单，素材存储路径指向非编网共享 |
| 73 | 数据分析/国庆期间泱视频收视分析.ipynb | ipynb | 骆子墨 10 月 8 日写国庆收视复盘时用的笔记本，按频道汇总泱视频七天观看时长，pymysql.connect 里直接填了统计库口令 |
| 74 | 新媒体中心/新媒体平台官方账号交接清单.xlsx | xlsx | 新媒体中心账号运营蓝心悦 6 月底接手各频道官方号时整理的交接清单，交接现场核对的登录口令藏在隐藏行里 |
| 75 | 新闻采编/news-gateway/gateway.toml | toml | 新闻采编系统接收记者回传稿件的网关配置，除了采编库连接串，还存了通稿库的拉取账号口令 |
| 76 | 日志/app-api-nginx/access.log | log | 国庆当天 9:20 起泱视频直播高峰的后端 nginx 访问日志，绝大多数是客户端拉直播间和节目单，中间夹着两次旧版运营后台用 access_token 查询串调接口的请求 |
| 77 | 日志/cdn-origin/origin_auth.log | log | CDN 回源服务器 9 月 18 日排查 403 时临时开启的鉴权调试日志，初始化时把 A 型鉴权主 KEY 打印出来 |
| 78 | 日志/live-push/push-edge-20260925.log | log | 中秋晚会当晚推流入口边缘节点的运行日志，晚会流开始推送时整条推流地址连同鉴权参数被记录下来 |
| 79 | 日志/playout/PlayoutService.log | log | 播控主服务器 9 月 27 日晚的播控服务日志（UTF-16），黑场事故调查时由凌波广电导出，记录了主备切换失败 |
| 80 | 日志/satmon/snmp-poller.log | log | 卫星传输监控平台 SNMP 轮询程序国庆前一天起的运行日志，启动时把监控库连接串完整打印出来 |
| 81 | 档案/2018年字幕机与硬盘播出系统竣工资料移交单.doc | doc | 柏青三季度检查播出网时到档案室借出的 2018 年硬盘播出与字幕机竣工移交单（Word 97 .doc），凌波广电当年手填的字幕机出厂口令，和现在机器上的一样 |
| 82 | 汇报材料/2026年融媒体技术平台建设进展汇报.pptx | pptx | 宁致远 8 月在集团年中会上讲融媒体技术平台进展用的幻灯片，讲到“账号现状”时备注里念出了发布平台和转播车编码器口令，末尾一页只给分管领导看的隐藏页备注里还有交换机本地口令 |
| 83 | 汇报材料/IPTV头端扩容改造方案（评审稿）.pptx | pptx | 传输部 IPTV 工程师寇志强 2026 年 4 月为 IPTV 头端 4K 扩容准备的方案评审幻灯片 |
| 84 | 泱视频App/android/app/src/main/java/com/yangsheng/ysvideo/config/AppConfig.kt | kt | 为了过应用商店审核，泱视频安卓 5.8 在 Kotlin 配置对象里加了固定验证码的演示手机号，同一个文件里还有对象存储的密钥对，都进了正式包 |
| 85 | 泱视频App/ios/YSVideo-Debug.plist | plist | 泱视频 iOS 5812 构建把 Debug 配置误打进了 TestFlight 包，这个 plist 里有调试账号口令和一条都市频道的测试推流地址 |
| 86 | 泱视频App/ysv-admin/src/views/account/BindCmsAccount.vue | vue | 泱视频运营后台的发布平台账号绑定页 Vue 组件，培训用演示账号口令写在组件常量里且被打进了正式包 |
| 87 | 泱视频App/ysv-api/config/application-prod.yml | yaml | 冉立 8 月整理的泱视频后端生产配置，没接配置中心，数据库、Redis、短信 secretKey 和 CDN 鉴权 KEY 都直接写在 yml 里 |
| 88 | 泱视频App/ysv-h5/src/api/request.ts | ts | 泱视频 H5 端的请求封装 TypeScript 源码，接口签名用的 APP_SECRET 直接写在前端代码里 |
| 89 | 泱视频App/客户端缓存/ysvideo_cache.db | sqlite | 新闻中心那台公用测试手机上导出的泱视频缓存库，国庆期间几名记者轮流登录发稿，user 表留下了每人的手机号和未过期令牌 |
| 90 | 泱视频App/接口文档/openapi.yaml | openapi | 冉立随 5.8.1 版发给外包测试团队的接口文档，/admin/login 的 example 填的是线上运营账号 ysv_ops 的真实口令 |
| 91 | 泱视频App/泱视频App后端部署手册.adoc | adoc | 泱视频后端 8 月从单机扩成双节点后，冉立补写给夜间值班开发看的 AsciiDoc 重启说明，为了复制就能用，把生产库的 datasource 三行原样贴了进去 |
| 92 | 版权管理系统/crdb/my.cnf | cfg | 版权运营部每天要从 crdb 导出授权到期清单，乔一帆为了让 cron 里的 mysqldump 不停下来等口令，在 /etc/my.cnf 的 [client] 节写死了库管理员口令，[mysqld] 还监听在 0.0.0.0 |
| 93 | 版权运营/2026年版权采购清单与付款台账.xlsx | xlsx | 版权运营部专员蒲子健维护的 2026 年影视剧与纪录片版权采购及付款台账，付款用的版权方收款账号放在隐藏列 |
| 94 | 版权运营/2027年度影视剧版权采购谈判方案（加密）.docx | docx | 版权运营部专员蒲子健 2026 年 10 月编写的 2027 年度影视剧采购谈判方案，写有各剧目价格底线，按部门要求加了 Word 打开口令后发给谈判小组 |
| 95 | 版权运营/鸿影文化2026年电视剧播映权许可合同（加密）.pdf | pdf | 版权运营部主任贲晓雯 3 月中旬与鸿影文化签订的三部电视剧播映权许可合同，加密后通过邮件发给财务和总编室 |
| 96 | 直播保障/中秋晚会外场直播推流开通审批单.docm | docm | 新媒体中心直播运营翟浩然 9 月 14 日为中秋晚会外场直播申请推流地址时填写的带宏审批单，开通栏里写了推流密钥、推流平台运维口令和驻场工程师 VPN 初始口令 |
| 97 | 直播保障/泱州马拉松外场直播推流地址分配表.pdf | pdf | 新媒体中心直播运营翟浩然 9 月 17 日给马拉松外场各机位发的推流地址分配表，地址里带着鉴权参数和推流密钥 |
| 98 | 直播保障/直播推流平台运维手册.md | md | 直播运营翟浩然在内部 Git 仓库里维护的推流平台运维手册，贴了卫视常驻推流地址和调度库连接串 |
| 99 | 直播推流平台/live-ops-tool/config.json | json | 直播运营自己写的推流巡检小工具配置，里面有平台运维口令和两个频道的常驻推流地址 |
| 100 | 直播推流平台/pushcheck/main.go | go | 直播运营翟浩然写的常驻推流巡检程序 Go 源码，推流平台运维口令和两个频道的推流密钥都在源码里 |
| 101 | 直播推流平台/接口调试/直播平台接口.postman_collection.json | postman | 8 月为马拉松外场直播间联调新建直播间接口时，翟浩然和云栈视讯共用的 Postman 集合，指向生产环境，运维口令放在集合变量 ops_pass，bearer 令牌写在集合 auth |
| 102 | 网络拓扑/播出安全域划分示意.drawio | drawio | 技术中心柏青为等保整改画的播出安全域与信号输出示意图（draw.io 双页），非编存储节点属性里留了管理口令 |
| 103 | 网络拓扑/泱声传媒播出与制作网络拓扑（2026版）.vsdx | vsdx | 柏青 7 月 8 日把 6 月播控割接后的网络重新画进 Visio 交给等保测评机构，核心交换机那个形状的数据字段里记着 SNMP 写团体名，测评机构拿到的是同一个文件 |
| 104 | 网络设备/互联网边界/YS-FW-EDGE01_full-config.conf | netdev | 8 月为云栈视讯回源专线开通 TO-YUNZHAN-CDN 隧道后，柏青导出的 FortiOS 整机备份，phase1 的 psk 和给 SSL VPN 认证用的 svc_fwldap 绑定账号都在文件里 |
| 105 | 网络设备/传输网/YS-TRANS-RTR01_running-config.cfg | netdev | 9 月 30 日夜里组播出口切到泱州有线备用链路前，传输部包建国执行 show running-config 存档的配置，星衡驻场账号是可逆的 type 7，SNMP 只读团体名仍为 public |
| 106 | 网络设备/播出网/YS-PLAY-SW01.cfg | netdev | 播出网 Vlan11 监看口丢包，凌波广电工程师 6 月替换播控服务器前把交换机配置拷给技术中心分析，local-user netops 一行是 simple 方式的明文口令 |
| 107 | 网络设备/核心交换/YS-CORE-SW01_display-current.cfg | netdev | 非编网和 IPTV 头端网关都挂在核心交换机上，柏青 8 月 26 日给季度检查取证时整段复制的 display current-configuration，SNMP 写团体名只靠 ACL 2000 限制 |
| 108 | 节目制作/2026中秋晚会演职人员与观众入场名单.xlsx | xlsx | 节目制作部制片人桑语 9 月 22 日汇总的中秋晚会 540 名演职人员与观众入场名单，用于办理入场证和安检，紧急联系人电话列被隐藏 |
| 109 | 节目制作/中秋晚会制作统筹会（宏版倒计时）.pptm | pptm | 节目制作部主任阚海涛 8 月 18 日中秋晚会第一次制作统筹会使用的带倒计时宏的演示文稿 |
| 110 | 节目制作/非编工作站/映射素材共享盘.bat | bat | 非编机房 24 台剪辑工作站开机都要挂素材盘，墨渊软件写的映射批处理（ANSI）直接用非编存储的管理账号去 net use，口令放在 set PASS 里 |
| 111 | 融媒体发布平台/cms-worker/.env | env | 融媒体发布平台稿件发布 worker 的 .env，发布库连接串和对象存储密钥被一起打进了容器镜像 |
| 112 | 融媒体发布平台/oldcms/upload_attach.php | php | 2019 年外包开发的旧新闻网站附件上传 PHP 脚本，FTP 弱口令和数据库口令都用 define 写死 |
| 113 | 行政部/主持人与嘉宾通讯录（2026年下半年）.xlsx | xlsx | 行政部人事专员时雨 7 月更新、发给节目制作部和新闻中心的主持人与嘉宾通讯录，末行链接到嘉宾证件照共享目录 |
| 114 | 行政部/广电中心门禁通行记录（2026年9月20-26日）.csv | csv | 保卫科要查晚会期间演播厅有没有闲杂人员进出，行政部 9 月 27 日导出了马拉松直播到中秋晚会这一周的刷卡记录，640 条，临时证登记的是个人手机号 |
| 115 | 证书/ca/泱声传媒内部根CA.cer | cer | IPTV 编码器和多画面监看器的网页管理界面只收二进制证书，所以从根证书另转了一份 .cer |
| 116 | 证书/ca/泱声传媒内部根CA.crt | crt | 技术中心签发推流入口、发布平台和媒资 Web 证书用的内部根证书，非编工作站和播出网监看电脑因为不在域里，都是对着这份 PEM 手工导入 |
| 117 | 证书/cms/cms-iis.pfx | pfx | 发布平台后台是 Windows 上的 IIS，5 月换证时导出的 PFX，服务器证书和私钥那一包加了口令，根证书那份 certBag 没加密 |
| 118 | 证书/cms/cms.yangsheng-media.der | der | 等保测评要核对发布平台的证书有效期和签发者，柏青从服务器导出的 DER 文件 |
| 119 | 证书/live/push-live-fullchain.pem | pem | 中秋晚会前一周推流入口证书到期，云栈视讯续签后让技术中心核对的 fullchain，RTMPS 握手时下发的就是这条链 |
| 120 | 证书/live/push-live.key | key_pem | push.live 续签时导出的 RSA 私钥，导出向导里没勾加密，跟 fullchain 一起躺在 证书/live 下 |
| 121 | 证书/live/push-live.p12 | p12 | 晚会备用推流节点要同一张证书，乔一帆把证书和私钥打成 p12 交给云栈视讯导入，打开口令另外登记 |
| 122 | 证书/mam/mam-keystore.jks | jks | 墨渊软件给媒资 Web 端配 HTTPS 时用 keytool 生成的 JKS，库口令一路回车用了 changeit |
| 123 | 证书/mam/server.xml | xml | 媒资 Web 端 Tomcat conf 下的 server.xml，柏青巡检时拷出来，8443 Connector 的 keystorePass 属性就是 JKS 的打开口令 |
| 124 | 证书/证书导入口令登记（勿外传）.txt | txt | 乔一帆 9 月 10 日换完推流证书后用记事本给自己记的备忘，写着 p12 交给谁、pfx 哪次导出，以及两个包的打开口令 |
| 125 | 财务/2025年度播出与传输设备采购付款明细.xls | xls | 年度审计组 1 月抽查播出与传输设备采购，沙玲从财务系统导出凌波、星衡、墨渊三家 2025 年的付款流水；财务系统只能导出 Excel 97 格式，表里有三家的信用代码和收款账号 |
| 126 | 运维密钥/bastion/id_ed25519 | key_openssh | 3 月堡垒机改成密钥登录时乔一帆用 ssh-keygen 生成的 ed25519 私钥，passphrase 留空，放进了技术中心共享的 运维密钥 目录 |
| 127 | 运维密钥/bastion/id_ed25519.pub | ssh_pub | 乔一帆那把密钥的 .pub，末尾注释 qiao.yifan@bastion 一眼能看出账号和堡垒机域名 |
| 128 | 运维密钥/bastion/known_hosts | known_hosts | 乔一帆笔记本 known_hosts 的拷贝，三条分别对应 2222 端口的堡垒机、媒资库和回源服务器；主机名虽已哈希，把 10.91 网段逐个算一遍就能对上 |
| 129 | 运维密钥/bastion/ssh_config | ssh_config | 乔一帆的 ~/.ssh/config，origin 一项为了临时看回源状态页关掉了主机密钥校验并转发 18080 端口，其余主机都经堡垒机 ProxyJump |
| 130 | 运维密钥/live/authorized_keys | authorized_keys | live01 上 /root/.ssh/authorized_keys，第一条是只允许从堡垒机来的运维公钥，第二条是云栈视讯晚会驻场时加的 yunzhan-psq，到 11 月还在 |
| 131 | 运维密钥/厂家/yunzhan-psq.ppk | ppk | 云栈视讯驻场工程师为了中秋晚会期间能从自己笔记本登 live01，把 PuTTY 的 ppk 私钥文件直接交给了技术中心备份 |
| 132 | 运维手册/传输网路由器日常巡检手册.rst | rst | 包建国为国庆重保期把出口路由器巡检改成两小时一次时写的 Sphinx 手册源文件，给新来的传输监控员照着做，登录一节把 netops 和 enable 口令写进了代码块 |
| 133 | 运维手册/播出工作站离线补丁与字库更新指引.pdf | pdf | 播出工作站不能上网，乔一帆 8 月写了这份离线补丁和字幕字库更新指引，PDF 里的 Launch 链接一点就会运行文件服务器共享上的脚本 |
| 134 | 远程运维/FinalShell/conn/泱视频App后端.json | finalshell | 冉立 5 月 20 日上线泱视频 5.8 时在 FinalShell 里建的 app-api01 连接，root 口令以 FinalShell 的可逆加密存在 conn 目录 |
| 135 | 远程运维/MobaXterm/泱声传媒运维会话.mxtsessions | mobaxterm | 柏青换电脑时导出的 MobaXterm 书签，上行站调制器还只能 Telnet 登录，播控和 IPTV 头端的管理账号名都记在会话里 |
| 136 | 远程运维/Navicat/直播与发布平台数据库连接.ncx | ncx | 庞晓楠给新来的 DBA 交接时导出的 Navicat 连接，直播调度库要先经堡垒机 SSH 隧道，串联单库直连，三组口令都按 Navicat 方式加密保存 |
| 137 | 远程运维/RDP/播控主服务器.rdp | rdp | 卜振华国庆在家备班时用的播控主服务器 .rdp 快捷方式，从办公电脑拷到 U 盘带回家，勾了“记住凭据”，走 rdgw 网关进播出网 |
| 138 | 远程运维/SecureCRT/Sessions/新闻采编库服务器.ini | securecrt | 庞晓楠每周二凌晨做采编库维护用的 SecureCRT 会话，oracle 账号口令以 Password V2 形式保存，会话说明里还写着维护窗口 |
| 139 | 远程运维/VPN/泱声传媒厂家远程维护.ovpn | ovpn | 6 月播控替换项目开工时技术中心用邮件发给凌波广电 lingbo-wqm 的 OpenVPN 配置，<auth-user-pass> 里直接写了账号和共用口令，项目结束后没回收 |
| 140 | 远程运维/WireGuard/异地灾备播出中心.conf | wireguard | 祁星宇为近线库每晚向异地灾备播出中心推送当日成片搭的 wg0 隧道，[Interface] 的 PrivateKey 和 peer 的 PresharedKey 都没有另放 |
| 141 | 远程运维/Xshell/CDN回源-root.xsh | xsh | 车文博 9 月查中秋晚会回源 502 时新建的 Xshell 会话，root 口令按 Xshell 6 的格式加密存在 .xsh 里，整个会话目录同步在个人网盘 |
| 142 | 远程运维/厂家远程维护须知（网页存档）.mht | mht | 星衡传输工程师 6 月第一次远程接入前，用 IE“另存为单个文件”保存的技术中心门户页《厂家远程维护须知》，第三段写着新开厂家账号统一的首次登录口令 |
| 143 | 邮件/传输部/国庆前传输链路检查摘录（9月28日-30日）.eml | eml | 景浩 10 月 2 日用 Foxmail 给包建国补发的国庆前三天链路检查摘录，正文和附件都是 GBK，附件记了出口路由器名称和卫星监控服务器地址 |
| 144 | 邮件/广告部/晨曦广告9月代理结算确认.msg | msg | 晨曦广告 10 月 9 日发来的 9 月代理费结算邮件，姬红另存成 msg 放进结算档案，正文列着对方收款账号和信用代码，附件是按客户拆分的播出条数 |
| 145 | 邮件/技术中心/2026-07-06 技术中心运维口令库启用通知.eml | eml | 6 月播控替换时现场翻了三份 Excel 才找到口令，宁致远 7 月 6 日给技术中心五个人发的口令库启用邮件，为了大家当天能打开，把主口令和 UNC 路径都写在了正文里 |
| 146 | 邮件/技术中心/【晚会期间提醒】冒充云栈视讯的邮件与弱口令扫描结果.eml | eml | 柏青 9 月 21 日用集团邮件群发平台发的 HTML 提醒，平台自动插了统计打开率的外链像素（蜜标），正文为了说明“简称+年份”写法，直接举了两条扫描到的在用口令 |
| 147 | 邮件/新媒体中心/Fw 直播保障VPN账号延期申请.eml | eml | 国庆七天网络直播还要云栈视讯保障，对方 9 月 26 日来信要把 yunzhan-psq 延到 10 月 10 日，翟浩然把原信整封作为附件转给骆子墨审批，原信里写着开通时的口令 |
| 148 | 邮件/节目制作部/Re 中秋晚会人员资料压缩包口令.eml | eml | 十一分钟后桑语在同一封邮件下回复补发口令，收件人没变，却多抄送了鸿影文化制片部的公共邮箱，还顺口说共享盘留档那份也是同一个口令 |
| 149 | 邮件/节目制作部/中秋晚会联合制作人员资料（附件加密）.eml | eml | 桑语 9 月 18 日把鸿影文化随行演职人员的资料发回对方核对，好去音乐厅办入场证和保险，附件 zip 用 ZipCrypto 加了密，正文说口令另发 |
