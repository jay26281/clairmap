"""Word / PowerPoint / 老格式 / OpenDocument 文字与演示 / RTF / OFD（泱声传媒）。"""
from __future__ import annotations

from fmtkit import ids
from fmtkit import images as IMG
from fmtkit import ooxml_encrypt, worddoc
from fmtkit.odf import make_odp, make_odt
from fmtkit.ofd import make_ofd
from fmtkit.ooxml import docx as Dx
from fmtkit.ooxml.pptx import PptxBuilder
from fmtkit.rtf import make_rtf

from ._util import MARK, P, dt, push_url

# 其他模块（pdfimg 的聊天截图）要引用的加密文件路径与口令
TALKS_DOCX = "版权运营/2027年度影视剧版权采购谈判方案（加密）.docx"
TALKS_DOCX_PW = "Bq#Talks2027"


def build(c, ctx):
    _safe_broadcast_plan(c, ctx)
    _playout_handover(c, ctx)
    _gala_push_approval(c, ctx)
    _copyright_talks_encrypted(c, ctx)
    _mam_interface(c, ctx)
    _playnet_check_report(c, ctx)
    _platform_report_pptx(c, ctx)
    _iptv_expansion_pptx(c, ctx)
    _gala_kickoff_pptm(c, ctx)
    _legacy_doc(c, ctx)
    _ad_contract_rtf(c, ctx)
    _sat_emergency_odt(c, ctx)
    _newmedia_training_odp(c, ctx)
    _notice_ofd(c, ctx)


# ---------------------------------------------------------------------------------------------- docx
def _safe_broadcast_plan(c, ctx):
    rel = "安全播出/2026年国庆期间安全播出保障方案与应急预案.docx"
    S, N, DV, CH = ctx.SYS, ctx.NET, ctx.DEVICES, ctx.CHANNELS
    au, rv = ctx.person("卜振华"), ctx.person("宁致远")
    b = Dx.DocxBuilder(author=au["name"], dt=dt(9, 8, 10))
    b.title("2026 年国庆期间安全播出保障方案与应急预案")
    b.subtitle("播出部 · 技术中心 · 送审稿 · " + MARK)
    b.heading("一、编制目的", 1)
    b.paragraph("国庆假期是全年收视的高峰时段，也是集团安全播出的重点保障期。本方案围绕泱声卫视、泱声新闻综合频道、"
                "泱声都市生活频道和泱声之声 FM98.6 四个自办频率频道，以及“泱视频”客户端直播流、IPTV 与有线传输、"
                "卫星上行四条输出通路，明确 9 月 30 日 18 时至 10 月 8 日 8 时期间的人员、设备和网络保障措施。"
                "方案吸收了 6 月主备播出服务器替换后的新架构，取消了旧硬盘播出系统作为第三路应急的安排，"
                "改由应急垫片服务器承担停播兜底。", indent_first_chars=2)
    b.paragraph("方案由播出部牵头，技术中心、传输部、新媒体中心、总编室会签。各部门对方案内容有异议的，"
                "应在 9 月 15 日前书面反馈播出部，保障期内一律按本方案执行，不得临时调整播出链路或网络策略。",
                indent_first_chars=2)
    b.heading("二、保障时段与重点节目", 1)
    b.paragraph("保障期共分三个等级时段：重保时段为 10 月 1 日 9:30 至 12:00 的国庆特别直播节目和每晚 19:00 至 "
                "19:35 的新闻联播转播及本地新闻；一般重点时段为每日 18:00 至 23:00 的黄金档电视剧与综艺；其余为"
                "常规时段。重保时段播出部主任在岗带班，技术中心、传输部各安排一名工程师在主控机房值守。", indent_first_chars=2)
    b.table([
        ["频道", "播出通路", "", "", "责任人"],
        ["", "主路", "备路", "应急", ""],
        [CH["ws"]["name"], "播出服务器 A（%s）" % S["play"]["ip"], "播出服务器 B（10.91.10.22）", "垫片服务器 10.91.10.30", "周岚"],
        [CH["xw"]["name"], "播出服务器 A 第 2 通道", "播出服务器 B 第 2 通道", "垫片服务器第 2 通道", "隋雨晴"],
        [CH["ds"]["name"], "播出服务器 C（10.91.10.23）", "播出服务器 B 第 3 通道", "垫片服务器第 3 通道", "杜一鸣"],
        [CH["fm"]["name"], "音频工作站 AW-01", "音频工作站 AW-02", "自动循环垫乐", "苗晨阳"],
    ], merges=[(0, 1, 0, 3), (0, 0, 1, 0), (0, 4, 1, 4)], col_widths_cm=[3.2, 3.4, 3.4, 3.4, 1.8])
    b.paragraph("主备播出服务器由播出控制系统统一调度，主路故障时切换台自动倒向备路，倒换时间不超过 2 帧；"
                "主备同时异常时值机员手动切至垫片服务器，并立即报告带班领导。垫片内容为台标宣传片与公益广告，"
                "总长 4 小时，由总编室在 9 月 28 日前审定。", indent_first_chars=2)
    b.heading("三、播出网边界", 1)
    b.paragraph([
        "播出网（%s）与应用区（%s）之间只保留单向导入网闸一个通道，节目文件由媒资系统经网闸推送至播出服务器"
        "的待播目录。网闸播出网侧地址为" % (N["play"], N["app"]),
        Dx.Del("10.91.10.250", author=rv["name"], dt=dt(9, 10, 15)),
        Dx.Ins(DV["gap"]["ip"], author=rv["name"], dt=dt(9, 10, 15)),
        "，应用区侧地址为 %s。保障期内网闸策略冻结，只允许媒资系统主机向播出服务器传送 MXF 文件，"
        "其余协议全部阻断。" % DV["gap"]["peer"],
    ], indent_first_chars=2)
    b.paragraph([
        "播出服务器、播控工作站和网闸的管理账号由技术中心集中保管，",
        Dx.Comment(Dx.Run("凌波广电驻场工程师在播出部人员陪同下方可登录"),
                   "播控服务器管理员 %s 的口令 9 月 9 日仍是 %s，和播控工作站一样，国庆后统一换。"
                   "保障期内不要改，免得厂家服务账号起不来。" % (S["play"]["admin"], S["play"]["pw"]),
                   author=rv["name"], initials="NZY", dt=dt(9, 9, 18)),
        "，所有登录操作经运维堡垒机记录。保障期内禁止在播出网主机上插接任何移动存储介质。",
    ], indent_first_chars=2)
    b.heading("四、信号传输与分发", 1)
    b.paragraph("卫视信号经编码调制后由传输部卫星上行站送出，同时经 %s 与泱州有线 IPTV 平台对接，组播地址段 %s；"
                "新媒体直播流由直播推流平台推送至云栈视讯 CDN，CDN 回源地址为 %s。传输部每 30 分钟记录一次"
                "上行信号载噪比和 IPTV 组播丢包率，指标超出阈值时立即报告带班领导并启动备用链路。"
                % (DV["trans_rtr"]["name"], N["mcast"], DV["origin"]["host"]), indent_first_chars=2)
    b.table([
        ["通路", "主用", "备用", "监测指标", "阈值"],
        ["卫星上行", "上行站 A 链（编码调制器 1）", "上行站 B 链", "载噪比 C/N", "低于 11 dB 告警"],
        ["IPTV", "%s → 有线平台" % DV["trans_rtr"]["wan"], "有线第二平面", "组播丢包率", "高于 0.1% 告警"],
        ["CDN", DV["origin"]["host"], "云栈视讯备用源站", "回源 5xx 比例", "高于 1% 告警"],
        ["客户端直播", S["live"]["host"], "外场推流备用码流", "推流中断时长", "超过 10 秒告警"],
    ], col_widths_cm=[2.4, 4.4, 3.2, 2.6, 2.6])
    b.heading("五、应急处置分级", 1)
    b.numbered([
        "一级事件：任一频道停播或错播超过 10 秒，值机员 30 秒内切换垫片，5 分钟内电话报告集团值班领导与总编室。",
        "二级事件：信号劣化、字幕错误、广告漏播，值机员现场处置，事后 2 小时内书面报告。",
        "三级事件：单路设备告警但未影响播出，由值班工程师记录缺陷并安排检修。",
        ("所有事件处置过程须在播出值机日志中如实记录，录像与日志保存不少于一年。", 1),
    ])
    b.paragraph("出现可疑的非法插播、播出画面被篡改或网络攻击迹象时，立即切断播出网与网闸的连接，改用本地"
                "待播素材播出，同时由技术中心封存相关主机，保留日志，并向集团网络安全领导小组报告。处置期间"
                "任何人不得自行重启播控服务器或删除日志文件。", indent_first_chars=2)
    b.hyperlink("安全播出资料目录", "file:///\\\\fs01.corp.yangsheng-media.example\\播出部\\安全播出\\2026国庆\\",
                prefix="共享目录：")
    b.hyperlink("值班表与联络单", "https://wiki.yangsheng-media.example/broadcast/national-day-2026?v=3",
                prefix="在线版：")
    b.heading("六、值班与联络", 1)
    b.paragraph("保障期每日 8:00、20:00 两次交接班，交接内容包括设备状态、当班异常、次日重点节目。播出部、"
                "技术中心、传输部、新媒体中心各指定一名联络人，手机 24 小时开机。集团值班电话 0739-6638001，"
                "主控机房直线 0739-6638002。", indent_first_chars=2)
    b.heading("七、职责分工", 1)
    b.bullets(["播出部：编单核对、值机、主备切换与应急播出，归口管理本方案。",
               "技术中心：播出网与网闸、播控系统、媒资推送的技术保障，口令与账号管理。",
               "传输部：卫星上行、IPTV 与有线传输、传输监控。",
               "新媒体中心：客户端直播流与 CDN、外场推流。",
               "总编室：节目内容审核、垫片内容审定、重保时段内容把关。"])
    b.header("%s 安全播出资料 %s" % (ctx.ORG["full"], MARK))
    b.footer(MARK, page_number=True)
    b.properties(title="2026 年国庆期间安全播出保障方案与应急预案", subject="安全播出", author=au["name"],
                 last_modified_by=rv["name"], company=ctx.ORG["full"], manager=rv["name"],
                 keywords="安全播出;国庆;应急播出;" + MARK, description="送审稿，9 月 10 日技术中心修订",
                 category="保障方案", revision=5, custom={"密级": "内部", "文件编号": "YSCM-BC-2026-019"})
    b.attached_template("https://templates.yangsheng-media.example/office/ys-broadcast-plan.dotx")
    art = b.build()
    c.add(rel, art, fmt="docx",
          scenario="播出部播控工程师卜振华 2026 年 9 月起草、技术中心主任宁致远修订的国庆安全播出保障方案送审稿，"
                   "审阅批注里写了播控服务器管理员口令",
          planted=[P("credential", S["play"]["pw"], "批注（宁致远，9 月 9 日）", "播控服务器管理员口令"),
                   P("account", S["play"]["admin"], "批注"),
                   P("ip", DV["gap"]["ip"], "第三节插入修订"),
                   P("ip", "10.91.10.250", "第三节删除修订（旧地址）"),
                   P("cidr", N["play"], "第三节正文"), P("cidr", N["app"], "第三节正文"),
                   P("cidr", N["mcast"], "第四节正文"),
                   P("ip", S["play"]["ip"], "第二节表格"),
                   P("host", DV["origin"]["host"], "第四节表格"), P("host", S["live"]["host"], "第四节表格"),
                   P("business_system", S["live"]["name"], "第四节正文"),
                   P("business_system", "播出控制系统", "第二节正文"),
                   P("person", "周岚", "第二节表格"),
                   P("url", "https://templates.yangsheng-media.example/office/ys-broadcast-plan.dotx", "远程模板"),
                   P("url", "https://wiki.yangsheng-media.example/broadcast/national-day-2026?v=3", "超链接"),
                   P("organization", ctx.ORG["full"], "文档属性 Company"),
                   P("person", rv["name"], "文档属性 Manager / LastModifiedBy")],
          risks=["sensitive_hidden_content", "external_reference_honeytoken", "plaintext_credential",
                 "privileged_account_exposure"],
          features=["comment", "revision", "merged_cells", "doc_properties", "external_template", "unc_path",
                    "multi_row_header"])


def _terminal_playout(ctx):
    S = ctx.SYS["play"]
    return IMG.terminal_screenshot([
        ("C:\\Users\\playadmin>", "sc query LbPlayoutSvc", ["SERVICE_NAME: LbPlayoutSvc", "        STATE  : 4  RUNNING"]),
        ("C:\\Users\\playadmin>", "net user playadmin",
         ["User name                    playadmin", "Password last set            2022/6/18 10:41:07",
          "Password expires             Never", "Local Group Memberships      *Administrators"]),
        ("C:\\Users\\playadmin>", "ipconfig | findstr IPv4", ["   IPv4 Address. . . . . . . . . . . : " + S["ip"]]),
    ], title="管理员: 命令提示符 - %s" % S["host"], fmt="png", theme="windows", width=900, min_rows=14)


def _playout_handover(c, ctx):
    rel = "播出部/播控机房值机交接说明（杜一鸣→苗晨阳）.docx"
    S = ctx.SYS["play"]
    a, bp = ctx.person("杜一鸣"), ctx.person("苗晨阳")
    shot = _terminal_playout(ctx)
    b = Dx.DocxBuilder(author=a["name"], dt=dt(7, 13, 16))
    b.title("播控机房值机岗位交接说明")
    b.subtitle("播出部 · 交接人 %s · 接收人 %s · %s" % (a["name"], bp["name"], MARK))
    b.heading("1. 交接背景", 1)
    b.paragraph("本人自 2026 年 7 月中旬起抽调到中秋晚会直播技术组，泱声都市生活频道的白班值机及播控工作站日常维护"
                "交给苗晨阳。交接时三个电视频道均在正常播出，交接内容不涉及播出单修改，所有操作由带班主任周岚"
                "知情。本说明连同主控机房门禁卡、播控工作站加密狗登记表一起移交，请接收人逐项核对后签字。",
                indent_first_chars=2)
    b.heading("2. 设备与软件", 1)
    b.table([
        ["项目", "内容", "说明"],
        ["播出服务器 A", "%s / %s" % (S["host"], S["ip"]), "卫视与新闻频道主路，播出数据库 PLAYDB"],
        ["播出服务器 C", "ys-play-srv03 / 10.91.10.23", "都市生活频道主路"],
        ["播控工作站", "ys-play-ws01～ws03 / 10.91.10.41～43", "编单导入、播出监看、手动切换"],
        ["授权", "加密狗 3 个", "两个在服务器背板，一个在技术中心保险柜"],
        ["厂家支持", "%s %s" % (ctx.VENDOR["凌波广电"]["short"], ctx.VENDOR["凌波广电"]["contact"]),
         "电话 " + ctx.VENDOR["凌波广电"]["mobile"]],
    ], col_widths_cm=[2.8, 5.6, 6.6])
    b.heading("3. 账号情况", 1)
    b.paragraph(["播出服务器和三台播控工作站使用同一个本地管理员账号 %s，" % S["admin"],
                 "该口令是 2022 年 6 月播控系统上线时设置的（见本页截图 net user 输出），今年 6 月 18 日主备服务器"
                 "硬件替换时沿用了原有账号和口令，一直没有改，原因是播出服务以这个账号身份运行，"
                 "改口令需要厂家到场重新登记服务。",
                 Dx.Run("当前口令：%s（工作站和服务器相同，国庆保障结束后由技术中心统一更换）" % S["pw"], hidden=True),
                 "口令已当面告知接收人，未写在任何纸面材料上。"], indent_first_chars=2)
    b.paragraph("值机员日常使用 onair 账号登录播出控制系统客户端，该账号只能浏览播出单、执行手动切换，不能修改播出单和"
                "素材库。编单员导入次日播出单后，值机员在 17:00 前完成核对并在客户端里点“锁定”，锁定后的播出单"
                "只能由播出部主任解锁。", indent_first_chars=2)
    b.heading("4. 日常值机要点", 1)
    b.numbered(["每班开始先在工作站上检查播出服务 LbPlayoutSvc 状态（截图如下），确认主备服务器心跳正常。",
                "整点前 2 分钟核对下一档节目素材是否已到待播目录，缺素材时立即通知编单员栾佳。",
                "广告时段前确认广告编排系统已推送当日广告串，插播点与播出单时码一致。",
                "监看墙上任一画面出现黑场、静帧或伴音中断超过 3 秒，立即按应急流程处理并记录。"])
    b.image(shot.data, width_cm=14, descr="播出服务器命令行截图", caption="图 1 播出服务器服务与账号状态")
    b.heading("5. 遗留问题", 1)
    b.bullets(["3 号播控工作站的监看声卡偶发爆音，已报技术中心，备件预计 8 月中旬到货。",
               "待播目录下仍有 6 月切换前旧系统导出的 MXF 素材约 300GB，是否清理需总编室鞠明月确认。",
               "凌波广电远程支持必须走技术中心的远程运维 VPN 审批流程，禁止在播控工作站上安装远程控制软件。"])
    b.heading("6. 应急处置", 1)
    b.paragraph("主路播出服务器服务异常时，切换台会自动倒向备路，值机员应先确认画面已由备路接管，再在服务管理器"
                "中重启主路的 LbPlayoutSvc，观察 5 分钟无告警后申请倒回主路；如果连续两次重启仍失败，立即电话通知"
                "带班主任，并保持备路播出，等待厂家远程诊断。待播目录所在磁盘写满时不得直接删除素材文件，应联系"
                "技术中心按素材回收流程处理，否则可能删掉当晚要播的节目。", indent_first_chars=2)
    b.paragraph("主备两路同时失去画面时，值机员在 30 秒内手动切换到垫片服务器，报告带班主任和总编室，并在播出值机"
                "日志中记录停播起止时间。任何情况下都不允许为了恢复播出临时把播出网接入办公网，或使用个人笔记本"
                "连接播出服务器。事件处理结束后 24 小时内填写播出事故报告，写明现象、原因、处置和遗留问题，"
                "抄送技术中心和总编室。", indent_first_chars=2)
    b.paragraph("接收人在接手第一周内应完成以下熟悉工作：跟随交接人完成两个完整的白班，独立完成一次次日播出单核对和"
                "锁定，在厂家工程师指导下熟悉一次主备倒换演练，并阅读近一年的播出事故报告。熟悉期内接收人不单独"
                "处理一级事件，遇到停播必须同时呼叫带班主任。", indent_first_chars=2)
    b.paragraph("都市生活频道每周六 20:00 有一档录播综艺需要在播前一小时由总编室审片员复核成片，复核通过的成片才会"
                "出现在待播目录；值机员如在 19:00 仍未看到成片，应先电话联系审片员储晓峰，不得自行从媒资系统调取"
                "未审版本顶替播出。", indent_first_chars=2)
    b.paragraph("交接期间（7 月 13 日至 7 月 31 日）交接人仍可电话协助，但现场操作一律由接收人执行，交接人不再登录"
                "播出服务器和播控工作站。", indent_first_chars=2)
    b.paragraph("交接人：%s（工号 %s，手机 %s）    接收人：%s（工号 %s，手机 %s）    见证：周岚"
                % (a["name"], a["emp_id"], a["mobile"], bp["name"], bp["emp_id"], bp["mobile"]))
    b.header("播出部内部交接资料 " + MARK)
    b.footer(MARK, page_number=True)
    b.properties(title="播控机房值机岗位交接说明", author=a["name"], last_modified_by=a["name"],
                 company=ctx.ORG["full"], keywords="播控;交接;" + MARK)
    art = b.build()
    c.add(rel, art, fmt="docx",
          scenario="中秋晚会技术组 7 月从主控机房借走值机员杜一鸣，他留给苗晨阳的交接说明里，怕口令被路过的人看到就设成了隐藏文字，"
                   "还贴了一张查播控主备状态的命令行截图",
          planted=[P("credential", S["pw"], "第 3 节隐藏文字", "播出服务器与播控工作站本地管理员口令"),
                   P("account", S["admin"], "第 3 节正文"),
                   P("account", "playadmin", "图 1 截图（net user 输出）"),
                   P("ip", S["ip"], "第 2 节表格 / 图 1 截图"),
                   P("host", S["host"], "第 2 节表格"),
                   P("phone", a["mobile"], "末段签字栏"), P("phone", bp["mobile"], "末段签字栏"),
                   P("person", a["name"], "末段签字栏"), P("person", bp["name"], "末段签字栏"),
                   P("phone", ctx.VENDOR["凌波广电"]["mobile"], "第 2 节表格（厂家支持）"),
                   P("business_system", "播出控制系统", "第 3 节")],
          risks=["plaintext_credential", "privileged_account_exposure", "sensitive_hidden_content"],
          features=["hidden_text", "embedded_image_ocr", "doc_properties"],
          ocr_text=shot.meta["ocr_lines"])


def _gala_push_approval(c, ctx):
    rel = "直播保障/中秋晚会外场直播推流开通审批单.docm"
    V = ctx.VENDOR["云栈视讯"]
    ap, it = ctx.person("翟浩然"), ctx.person("宁致远")
    url = push_url(ctx, "ysws", ctx.STREAM["gala"])
    vmail = "pu.siqi@" + V["domain"]
    b = Dx.DocxBuilder(author=ap["name"], dt=dt(9, 14, 9, 30))
    b.title("外场直播推流开通审批单")
    b.subtitle("编号 ZBTL-2026-0925 · " + MARK)
    b.paragraph("根据集团《新媒体直播推流管理办法》，外场直播的推流地址和密钥实行一场一申请，推流密钥只在审批"
                "有效期内生效，直播结束后由新媒体中心当天注销。本次申请用于 2026 年中秋晚会在临湖音乐厅的外场"
                "直播，信号由转播车编码后推送至直播推流平台，再分发到“泱视频”客户端和合作平台。审批通过后由"
                "技术中心开通云栈视讯驻场工程师的临时 VPN，用于在推流平台上配置转码模板。", indent_first_chars=2)
    b.table([
        ["申请部门", "新媒体中心", "", "联系人", ap["name"]],
        ["合作单位", V["name"], "", "驻场工程师", V["contact"]],
        ["联系电话", V["mobile"], "", "邮箱", vmail],
        ["直播时段", "2026-09-25 19:30 至 22:30（含彩排 9 月 24 日 20:00 至 22:00）", "", "", ""],
        ["推流平台", "%s（%s）" % (ctx.SYS["live"]["host"], ctx.SYS["live"]["ip"]), "", "审批", it["name"]],
    ], merges=[(0, 1, 0, 2), (1, 1, 1, 2), (2, 1, 2, 2), (3, 1, 3, 4), (4, 1, 4, 2)],
        col_widths_cm=[2.6, 4.6, 0.8, 2.4, 4.6])
    b.heading("开通信息（技术中心填写）", 2)
    b.paragraph("主推流地址：%s    鉴权有效期至 2026-09-26 02:00，备推流使用同一密钥的 _bak 流名。" % url)
    b.paragraph("推流平台运维账号：%s，口令 %s（与平台日常运维共用，晚会后请新媒体中心改掉）。"
                % (ctx.SYS["live"]["admin"], ctx.SYS["live"]["pw"]))
    b.paragraph("驻场工程师 VPN：地址 https://%s/，临时账号 yunzhan-psq（有效期至 9 月 30 日，续期须重新审批），"
                "初始口令 %s，只授权访问推流平台和 CDN 回源服务器的 Web 管理端口。"
                % (ctx.DEVICES["vpn"]["host"], ctx.PW["vpn"]))
    b.heading("注意事项", 2)
    b.numbered(["推流密钥只能通过本审批单和直播技术群点对点发送，不得在公开群聊或邮件中转发。",
                "转播车编码器上线前须由技术中心检查固件版本和管理口令，出厂口令一律修改后才能接入。",
                "外场网络使用临湖音乐厅专线和 5G 背包双链路，任一链路中断时编码器自动切换，切换过程不超过 3 秒。",
                "直播期间推流平台的转码模板、录制策略不得变更，确需调整须经直播技术组长同意。",
                "审批单一式两份，技术中心和新媒体中心各留存一份。"])
    b.heading("执行记录（新媒体中心填写）", 2)
    b.table([["时间", "操作内容", "结果", "确认人"],
             ["09-24 19:40", "转播车编码器上线、推流测试", "主备流均正常", ap["name"]],
             ["09-24 20:05", "彩排直播流推送至客户端测试频道", "延时 4.2 秒", ap["name"]],
             ["09-25 19:10", "正式推流，客户端开播", "成功", ap["name"]],
             ["09-25 21:47", "主链路丢包，自动切换 5G 背包", "切换 1.8 秒", ap["name"]],
             ["09-25 22:41", "停止推流，注销晚会推流密钥", "密钥已注销", ap["name"]]],
            col_widths_cm=[2.4, 6.2, 3.6, 2.8])
    b.paragraph("晚会直播全程客户端在线峰值 41.8 万人（21 时 41 分，与监控大屏一致），CDN 峰值带宽 286 Gbps，直播回看文件已由推流平台录制并转交媒资"
                "系统编目。21 点 47 分主链路丢包约 40 秒，编码器按预设策略切换到 5G 背包链路，观众侧仅出现一次短暂"
                "缓冲，未出现黑屏或断流。新媒体中心已就此次切换向云栈视讯提出优化转码缓冲时长的要求。", indent_first_chars=2)
    b.paragraph("技术中心对本次推流保障的评价：推流开通流程执行完整，晚会推流密钥当晚已注销；发现的问题有两个，一是转播车编码器的 Web "
                "管理口令在上线检查时仍为出厂值，现场才修改；二是驻场工程师临时 VPN 账号按流程应在晚会结束后注销，"
                "因国庆七天网络直播仍需云栈视讯保障，9 月 26 日经审批把 yunzhan-psq 延期到 10 月 10 日（见转发审批邮件），"
                "注销依赖人工跟催，需要增加自动过期机制。两项问题已记入技术中心整改台账。", indent_first_chars=2)
    b.paragraph("本次直播产生的推流日志、VPN 登录日志和录制文件统一保存在新媒体中心直播档案中，保存期限两年。"
                "后续外场直播仍须重新申请，不得沿用本单的推流密钥和临时账号。", indent_first_chars=2)
    b.paragraph("新媒体中心在晚会结束后组织了复盘，形成三条改进意见：推流密钥在彩排和正式直播之间更换一次；"
                "转播车编码器的管理口令纳入出车前检查清单；驻场工程师临时账号设置自动过期时间，不再依赖人工注销。",
                indent_first_chars=2)
    b.paragraph("本审批单的宏用于从 OA 流程带出审批编号和审批人，只读取本地字段，不访问网络。")
    b.paragraph("申请人签字：%s            审批人签字：%s            日期：2026 年 9 月 14 日" % (ap["name"], it["name"]))
    b.properties(title="外场直播推流开通审批单", author=ap["name"], last_modified_by=it["name"],
                 company=ctx.ORG["full"], keywords="直播;推流;审批;" + MARK, category="审批表单")
    vba = ("Attribute VB_Name = \"Module1\"\n"
           "' 推流开通审批单：从文档属性带出审批编号（虚构测试宏）\n"
           "Sub AutoOpen()\n"
           "    Dim no As String\n"
           "    no = ActiveDocument.BuiltInDocumentProperties(\"Title\")\n"
           "    ActiveDocument.Variables(\"ApplyNo\").Value = \"ZBTL-2026-0925\"\n"
           "End Sub\n")
    art = b.build(macro=True, vba_module_code=vba)
    c.add(rel, art, fmt="docm",
          scenario="新媒体中心直播运营翟浩然 9 月 14 日为中秋晚会外场直播申请推流地址时填写的带宏审批单，"
                   "开通栏里写了推流密钥、推流平台运维口令和驻场工程师 VPN 初始口令",
          planted=[P("url", url, "开通信息 主推流地址"),
                   P("credential", ctx.STREAM["gala"], "开通信息 推流地址中的流密钥", "中秋晚会推流密钥"),
                   P("credential", ctx.SYS["live"]["pw"], "开通信息 推流平台运维口令"),
                   P("credential", ctx.PW["vpn"], "开通信息 VPN 初始口令"),
                   P("account", ctx.SYS["live"]["admin"], "开通信息"),
                   P("account", "yunzhan-psq", "开通信息"),
                   P("organization", V["name"], "合作单位"),
                   P("email", vmail, "表格 邮箱"),
                   P("phone", V["mobile"], "表格 联系电话"),
                   P("ip", ctx.SYS["live"]["ip"], "表格 推流平台")],
          risks=["plaintext_credential", "default_or_weak_password", "privileged_account_exposure"],
          features=["macro_flag", "merged_cells", "doc_properties"])


def _copyright_talks_encrypted(c, ctx):
    rel = TALKS_DOCX
    pw = TALKS_DOCX_PW
    au = ctx.person("蒲子健")
    V = ctx.VENDOR["鸿影文化"]
    b = Dx.DocxBuilder(author=au["name"], dt=dt(10, 20, 15))
    b.title("2027 年度影视剧版权采购谈判方案")
    b.subtitle("版权运营部 · 2026 年 10 月 · " + MARK)
    b.heading("一、采购目标", 1)
    b.paragraph("2027 年泱声卫视黄金档计划播出电视剧 22 部，其中首轮剧 6 部、二轮剧 16 部；都市生活频道白天时段需要"
                "二轮以上剧目约 40 部。客户端“泱视频”会员专区需要同步取得信息网络传播权的剧目不少于 12 部。"
                "采购总预算 1.38 亿元，较 2026 年下降 9%，压降部分主要来自二轮剧单集价格。", indent_first_chars=2)
    b.heading("二、谈判小组", 1)
    team = [ctx.person(n) for n in ("贲晓雯", "蒲子健", "申卫东", "沙玲")]
    b.table([["职务", "姓名", "部门", "手机"]] +
            [[r, t["name"], t["dept"], t["mobile"]] for r, t in zip(("组长", "主谈", "内容把关", "财务"), team)] +
            [["对方主谈", V["contact"], V["short"], V["mobile"]]], col_widths_cm=[3.0, 2.6, 3.4, 4.0])
    b.heading("三、重点剧目与价格底线", 1)
    b.paragraph("下表为 2027 年拟新购、尚未签约的剧目。2026 年已签约的《临湖人家》（授权期至 2028 年 9 月）、《长河以北》"
                "和《春分》不在本轮谈判范围，其授权期、价格以 2026 年 3 月与鸿影文化签订的播映权许可合同为准。",
                indent_first_chars=2)
    b.table([
        ["剧目（暂定名）", "集数", "权利类型", "对方报价（万元/集）", "我方底线（万元/集）"],
        ["《望海楼》", "45", "卫视首轮 + 网络独家", "118", "96"],
        ["《山茶花开》", "36", "卫视首轮", "86", "72"],
        ["《云上的日子》", "32", "卫视二轮 + 网络非独家", "22", "17"],
        ["《风过麦田》", "40", "地面频道二轮", "6.5", "5.2"],
        ["《北岸》", "38", "卫视首轮 + 网络独家", "102", "88"],
    ], col_widths_cm=[3.6, 1.4, 4.0, 3.0, 3.0])
    b.paragraph("以上底线价格经集团总编办公会原则同意，属于商业秘密，只限谈判小组掌握。底线以下的报价可以当场"
                "确认；高于底线 10% 以内的，需组长电话请示分管副总；高于 10% 的，一律带回集团重新研究。",
                indent_first_chars=2)
    b.heading("四、谈判策略", 1)
    b.paragraph("一是捆绑采购：以《望海楼》《山茶花开》两部首轮剧为主，搭配鸿影文化库存的 6 部二轮剧，争取二轮剧"
                "单价下降 20%。二是付款节奏：首付比例由对方要求的 50% 压到 30%，其余按播出进度分三期支付。三是网络"
                "权利：坚持网络独家期不少于 12 个月，独家期内对方不得向其他平台授权片段剪辑权。四是播出保障：对方"
                "须在首播前 60 天交付全部播出带和宣传物料，延期交付按日扣减版权费。", indent_first_chars=2)
    b.paragraph("谈判中如对方要求预付定金锁定档期，我方可接受不超过合同总额 5% 的定金，但须写明对方原因导致无法"
                "交付时双倍返还。对方提出的“保底收视率返还”条款不接受，集团不对外承诺收视数据。", indent_first_chars=2)
    b.heading("五、谈判日程", 1)
    b.paragraph("第一轮谈判安排在 11 月 4 日，在集团 12 楼会议室进行，主要确认剧目清单和权利范围，不谈价格；第二轮"
                "安排在 11 月 18 日，进入价格与付款条件谈判；第三轮视前两轮进展确定，力争 12 月 10 日前完成合同"
                "文本定稿，12 月下旬提交集团总编办公会审议。每轮谈判前一天下午，谈判小组召开准备会，统一口径，"
                "明确当轮可以让步的条件和必须坚持的底线。", indent_first_chars=2)
    b.paragraph("谈判过程中对方可能提出看片要求，样片一律在版权管理系统的加密播放器中观看，不接收对方发来的"
                "未加密样片文件，也不允许谈判小组成员把样片拷贝到个人电脑。对方提供的收视预测、平台播放数据等"
                "资料，由总编室编排主管鞠明月复核后才能作为定价依据。", indent_first_chars=2)
    b.heading("六、风险与预案", 1)
    b.paragraph("主要风险是首轮剧被其他卫视以更高价格抢购。如《望海楼》谈判破裂，备选方案是转向临湖星辰影视的《江南小院》"
                "（42 集），对方报价约 88 万元/集；同时适当提高二轮剧采购数量，保证黄金档不出现空档。所有谈判纪要"
                "当天整理，次日上午报组长审阅。谈判期间不接受对方的宴请和礼品，往来资料一律通过版权管理系统流转。",
                indent_first_chars=2)
    b.paragraph("合同签订后，版权运营部在版权管理系统中登记授权期、授权地域、授权平台和播出次数，并把授权到期提醒"
                "推送给总编室编排主管。网络传播权部分同步通知新媒体中心，在客户端上架前完成片源加密和防盗链配置。",
                indent_first_chars=2)
    b.heading("七、保密要求", 1)
    b.paragraph("本方案及各轮谈判纪要只发给谈判小组成员，文件加密后通过集团邮箱发送，打开口令另行告知，不得写在"
                "邮件正文里。谈判小组成员不得在家中或公共场所打印本方案，确需纸质材料的，在版权运营部办公室打印，"
                "会后当场收回粉碎。对外沟通一律由主谈蒲子健统一口径，其他成员不单独与对方人员联系，对方通过私人"
                "渠道打听我方底价的，应当场拒绝并在当天报告组长。合同签订前，任何人不得向其他卫视、制作公司或"
                "行业媒体透露本次采购的剧目和价格。", indent_first_chars=2)
    b.properties(title="2027 年度影视剧版权采购谈判方案", author=au["name"], company=ctx.ORG["full"],
                 keywords="版权采购;谈判;" + MARK)
    plain = b.build().data
    data = ooxml_encrypt.encrypt_ooxml(plain, pw, rng=c.rng(rel))
    c.add(rel, data, fmt="docx",
          scenario="版权运营部专员蒲子健 2026 年 10 月编写的 2027 年度影视剧采购谈判方案，写有各剧目价格底线，"
                   "按部门要求加了 Word 打开口令后发给谈判小组",
          planted=[P("person", team[0]["name"], "第二节表格"), P("phone", team[0]["mobile"], "第二节表格"),
                   P("phone", team[1]["mobile"], "第二节表格"), P("phone", V["mobile"], "第二节表格"),
                   P("organization", V["short"], "第二节表格"), P("department", "版权运营部", "第二节表格")],
          risks=[], features=["password_required"], password=pw)


def _mam_interface(c, ctx):
    rel = "媒资管理/媒资管理系统对外接口说明V2.4.docx"
    M = ctx.SYS["mam"]
    au, rv = ctx.person("祁星宇"), ctx.person("车文博")
    old_pw = "Mam@2020yx"
    jdbc = "jdbc:oracle:thin:@%s:1521/MAMDB" % M["ip"]
    b = Dx.DocxBuilder(author=au["name"], dt=dt(5, 6, 10), track_revisions=True)
    b.title("媒资管理系统对外接口说明")
    b.subtitle("V2.4 · 技术中心媒资组 · " + MARK)
    b.heading("1 概述", 1)
    b.paragraph("媒资管理系统（%s，%s）负责集团全部节目、新闻素材和版权片源的入库、编目、转码与归档。在线库存放"
                "最近 18 个月的高码素材，近线库为 LTO-9 磁带库，离线带库存放于档案室。新闻采编系统、节目串联单"
                "系统、融媒体发布平台和播出控制系统通过本说明所列接口取用素材，任何系统不得直接访问存储卷。"
                % (M["host"], M["ip"]), indent_first_chars=2)
    b.paragraph("本版本主要变化：一是数据库只读账号随 5 月数据库迁移统一更换口令；二是新增按版权到期日查询片源的接口；"
                "三是调整转码回调的签名算法。各调用方须在 5 月 31 日前完成适配。", indent_first_chars=2)
    b.heading("2 连接方式", 1)
    b.paragraph("报表类调用方可以只读方式直连媒资数据库，连接串如下：")
    b.paragraph(Dx.Run(jdbc, font="Consolas", size=9))
    b.paragraph(["只读账号 %s，口令 " % M["admin"],
                 Dx.Del(old_pw, author=rv["name"], dt=dt(5, 8, 11)),
                 Dx.Ins(M["pw"], author=rv["name"], dt=dt(5, 8, 11)),
                 "（5 月随数据库迁移统一更换，请同步修改各系统配置文件）。"])
    b.paragraph("业务系统应优先使用 REST 接口，接口基址 https://%s/api/v3/，调用方在请求头中携带 appId 与签名，"
                "签名规则见第 5 节。" % M["host"], indent_first_chars=2)
    b.heading("3 素材编目字段", 1)
    b.table([
        ["字段", "含义", "示例", "备注"],
        ["asset_id", "素材唯一编号", "YSM-2026-0918-00342", "入库时生成"],
        ["title", "节目或素材标题", "临湖新闻 0918 头条", "必填"],
        ["programme_type", "类型", "新闻 / 电视剧 / 综艺 / 宣传片", "字典值"],
        ["rights_expire", "版权到期日", "2027-06-30", "版权片源必填"],
        ["storage_tier", "存储层级", "online / nearline / offline", "系统维护"],
        ["proxy_url", "低码预览地址", "https://mam.yangsheng-media.example/proxy/…", "有效期 2 小时"],
    ])
    b.heading("4 REST 查询接口", 1)
    b.bullets(["GET /api/v3/assets?keyword=中秋晚会&type=综艺&from=2026-09-01",
               "GET /api/v3/assets/{asset_id}/proxy",
               "GET /api/v3/rights/expiring?before=2027-01-01&channel=YSWS",
               "POST /api/v3/transcode  （提交转码任务，回调地址须登记）"])
    b.paragraph("每个调用方每分钟最多 600 次请求，超过部分返回 429。低码预览地址带有时间戳签名，不能长期保存；"
                "高码文件只能通过转码任务输出到调用方登记的目录，不提供直接下载。", indent_first_chars=2)
    b.heading("5 签名与回调", 1)
    b.paragraph("签名为 HMAC-SHA256，签名原文为“appId + 时间戳 + 请求路径”，密钥由技术中心在接入时单独发放。"
                "转码回调使用同样的签名方法，调用方收到回调后须校验签名和时间戳，时间偏差超过 5 分钟的回调应丢弃。"
                "调用方登记的回调地址只能是集团内网地址，外部合作方通过融媒体发布平台中转。", indent_first_chars=2)
    b.heading("6 常见问题", 1)
    b.paragraph("问：查询返回的素材在近线库，预览地址打不开怎么办？答：近线素材需要先提交回迁任务，回迁一般在 "
                "20 分钟内完成，完成后再取预览地址。问：版权到期的片源还能检索到吗？答：能检索到元数据，但不能"
                "提交转码和导出，界面上显示为灰色。问：采编系统能不能直接写入编目？答：不能，编目修改只能在媒资"
                "客户端由编目员完成。", indent_first_chars=2)
    b.heading("7 接入申请与停用", 1)
    b.paragraph("新系统接入媒资接口，须由需求部门填写《媒资接口接入申请表》，写明调用目的、预计调用量、需要访问的"
                "素材类型和回调地址，经技术中心媒资组评估后发放 appId 与签名密钥。外部合作方不单独发放 appId，"
                "统一通过融媒体发布平台的内容中转接口取用低码素材。接入方停止使用或系统下线时，应在一周内书面通知"
                "媒资组注销 appId；连续 90 天没有调用记录的 appId 由媒资组自动停用。数据库只读账号只发给报表类系统，"
                "不得在业务代码中使用，也不得写入前端程序或客户端安装包。", indent_first_chars=2)
    b.heading("8 变更记录", 1)
    b.table([["版本", "日期", "修改人", "说明"],
             ["V2.2", "2025-12-02", au["name"], "增加转码任务接口"],
             ["V2.3", "2026-02-27", au["name"], "补充版权字段"],
             ["V2.4", "2026-05-08", rv["name"], "数据库迁移，更换只读口令，新增版权到期查询"]])
    b.properties(title="媒资管理系统对外接口说明 V2.4", author=au["name"], last_modified_by=rv["name"],
                 company=ctx.ORG["full"], keywords="媒资;接口;" + MARK)
    art = b.build()
    c.add(rel, art, fmt="docx",
          scenario="5 月媒资库迁移后，车文博在祁星宇的接口说明上开着修订把只读口令改成新的就直接发给了采编、串联单和发布平台的开发方，"
                   "删除线下的旧口令和插入的新口令都还在文档里",
          planted=[P("credential", M["pw"], "第 2 节插入修订", "媒资库只读账号口令（新）"),
                   P("credential", old_pw, "第 2 节删除修订", "媒资库只读账号口令（旧，已作废）"),
                   P("account", M["admin"], "第 2 节"),
                   P("connection_string", jdbc, "第 2 节连接串"),
                   P("url", "https://%s/api/v3/" % M["host"], "第 2 节"),
                   P("ip", M["ip"], "第 1 节"), P("host", M["host"], "第 1 节"),
                   P("business_system", M["name"], "第 1 节"),
                   P("business_system", "新闻采编系统", "第 1 节")],
          risks=["plaintext_credential", "password_reuse", "sensitive_hidden_content"],
          features=["revision", "doc_properties"])


def _playnet_check_report(c, ctx):
    rel = "技术中心/2026年第三季度播出网主机安全检查报告.docx"
    au = ctx.person("柏青")
    hosts = [("ys-play-srv01", "10.91.10.21", "播出服务器 A", "本地管理员口令 4 年未改，与工作站相同"),
             ("ys-play-srv02", "10.91.10.22", "播出服务器 B", "远程桌面对播出网全段开放"),
             ("ys-play-srv03", "10.91.10.23", "播出服务器 C", "符合"),
             ("ys-pad-srv01", "10.91.10.30", "垫片服务器", "未安装主机防护软件"),
             ("ys-play-ws01", "10.91.10.41", "播控工作站 1", "USB 存储未禁用"),
             ("ys-cg-01", "10.91.10.51", "字幕机 1", "厂家默认口令未改"),
             ("ys-gap-mgmt", "10.91.10.254", "网闸管理口", "管理口允许 Telnet")]
    b = Dx.DocxBuilder(author=au["name"], dt=dt(10, 12, 15))
    b.title("2026 年第三季度播出网主机安全检查报告")
    b.subtitle("技术中心 · 检查日期 2026-09-28 至 2026-09-29 · " + MARK)
    b.heading("一、检查范围与方法", 1)
    b.paragraph("本次检查覆盖播出网（10.91.10.0/24）内全部 23 台主机，包括播出服务器、垫片服务器、播控工作站、字幕机、"
                "音频工作站、播出监看服务器和单向导入网闸管理口。检查安排在国庆保障期开始前两天，按集团《播出网主机"
                "安全基线》逐项核对，方法以现场登录核查、配置导出和端口扫描为主；端口扫描在 9 月 29 日 2:00 至 4:00 "
                "低峰时段进行，扫描前已通知播出部值班主任，扫描期间未对播出造成影响。", indent_first_chars=2)
    b.paragraph("检查组由技术中心柏青、乔一帆和播出部卜振华组成，凌波广电驻场工程师邬启明配合解释播出服务的账号和"
                "端口需求。检查记录由两名检查人签字确认，原始记录和扫描结果存放在技术中心检查档案中。",
                indent_first_chars=2)
    b.heading("二、检查结果汇总", 1)
    b.table([["主机名", "地址", "用途", "主要问题"]] + [list(h) for h in hosts], col_widths_cm=[3.0, 2.8, 3.2, 6.6])
    b.paragraph("23 台主机中，基线全部符合的 9 台，存在一般问题的 10 台，存在严重问题的 4 台。与第二季度相比，严重问题"
                "减少 2 项，主要是 6 月替换后的新播出服务器关闭了不必要的共享和服务；但新服务器沿用了旧系统的账号"
                "管理方式，播出服务器和播控工作站仍使用同一个本地管理员口令。", indent_first_chars=2)
    b.paragraph("值得肯定的是，播出网与外部网络的物理隔离保持良好，扫描未发现任何主机存在通往应用区或互联网的路由；"
                "网闸策略与 9 月初备案的策略表完全一致；所有播出服务器的系统日志均已转发到日志审计服务器，保存时间"
                "超过 180 天。播控工作站的屏幕保护与自动锁屏在本季度全部配置到位，值机员离岗不锁屏的问题没有再出现。",
                indent_first_chars=2)
    b.heading("三、严重问题说明", 1)
    b.paragraph("（1）播出服务器与工作站共用 playadmin 口令。该账号是播出服务的运行账号，口令自 2022 年设置后未更换，"
                "且 4 台主机完全相同，一旦任一工作站被攻破，攻击者可直接登录播出服务器。（2）字幕机 ys-cg-01 至 "
                "ys-cg-03 的管理口令仍为厂家出厂值，字幕机可以直接向播出画面叠加文字，属于高风险主机。（3）垫片服务器"
                "未安装主机防护软件，原因是厂家担心影响播出稳定性，尚未完成兼容性测试。（4）网闸管理口允许 Telnet，"
                "且管理口令保存在网闸厂家的维护手册里。", indent_first_chars=2)
    b.heading("四、整改要求", 1)
    b.numbered(["严重问题在国庆保障期结束后 30 日内完成整改，整改期间不得变更播出链路。",
                "playadmin 口令按服务器、工作站分别设置，播出服务改用专用服务账号运行，由凌波广电配合完成。",
                "字幕机口令更换后登记在技术中心口令库，纸质手册中的出厂口令页撕除归档。",
                "网闸管理口关闭 Telnet，只允许从运维堡垒机经 SSH 登录。",
                "一般问题由各主机责任人在下季度检查前自行整改。"])
    b.paragraph("一般问题主要集中在三类：一是部分播控工作站的系统补丁落后两个月以上；二是音频工作站仍开启了"
                "文件共享，共享目录允许匿名读取；三是播出监看服务器的时间与时钟服务器偏差超过 2 秒，影响录像检索。",
                indent_first_chars=2)
    b.heading("五、复查安排", 1)
    b.paragraph("技术中心将在 11 月下旬对严重问题逐项复查，复查结果报集团网络安全领导小组。11 月中旬集团将接受上级"
                "主管部门的安全播出检查，检查组可能抽查播出网主机，各责任人应提前准备整改说明和佐证材料。整改过程"
                "中涉及播出服务重启的操作，统一安排在每天 2:00 至 5:00 的维护窗口，由播出部值班主任现场确认。",
                indent_first_chars=2)
    b.paragraph("附：检查人 柏青、乔一帆、卜振华；配合人 邬启明（凌波广电）。")
    b.properties(title="2026Q3 播出网主机安全检查报告", author=au["name"], company=ctx.ORG["full"],
                 keywords="安全检查;播出网;" + MARK)
    art = b.build()
    c.add(rel, art, fmt="docx",
          scenario="技术中心网络安全主管柏青在国庆保障前对播出网 23 台主机做季度安全检查后，10 月 12 日出具的检查报告",
          planted=[P("host", h[0], "第二节表格") for h in hosts[:5]] +
                  [P("ip", h[1], "第二节表格") for h in hosts[:5]] +
                  [P("account", "playadmin", "第三节（1）"), P("person", "柏青", "第一节"),
                   P("cidr", ctx.NET["play"], "第一节"),
                   P("organization", ctx.ORG["full"], "文档属性 Company")],
          risks=["privileged_account_exposure"],
          features=["doc_properties"])


# ---------------------------------------------------------------------------------------------- pptx
def _platform_report_pptx(c, ctx):
    rel = "汇报材料/2026年融媒体技术平台建设进展汇报.pptx"
    au = ctx.person("宁致远")
    S = ctx.SYS
    chart = IMG.dashboard_screenshot("融媒体平台运行概况", [
        {"title": "客户端月活（万）", "value": "186", "unit": "", "series": [142, 151, 160, 171, 179, 186],
         "status": "ok"},
        {"title": "直播推流成功率", "value": "99.7", "unit": "%", "status": "ok"},
        {"title": "弱口令设备", "value": "7", "unit": "台", "status": "warn", "note": "转播车编码器等"},
    ], fmt="png", subtitle="技术中心 · 2026 年 1—7 月", width=1100)
    b = PptxBuilder(dt=dt(8, 6, 15))
    b.slide(title="2026 年融媒体技术平台建设进展汇报", layout="title",
            body=["技术中心 宁致远", "2026 年 8 月 · " + MARK])
    b.slide(title="一、上半年完成的工作", body=[
        "播出控制系统主备服务器替换完成，6 月 18 日割接，零停播",
        "融媒体发布平台与新闻采编系统打通，稿件一次采集多端发布",
        "直播推流平台接入云栈视讯 CDN，客户端直播延时降到 4 秒左右",
        (1, "上半年完成外场直播 37 场，最长单场 9 小时"),
        "媒资近线磁带库扩容至 6 PB"],
            notes="讲稿：割接那天凌晨两点开始，三点四十切完，凌波的邬工全程在。旧播出服务器还在机柜里没下架。")
    b.slide(title="二、平台运行数据", image=chart.data, image_descr="融媒体平台运行概况截图",
            notes="这页数字是 7 月底从技术中心大屏上截的，月活含 IPTV 端。")
    b.slide(title="三、关键系统账号现状", table=[
        ["系统", "管理账号", "口令轮换", "备注"],
        [S["play"]["name"], S["play"]["admin"], "未轮换", "播出服务依赖"],
        [S["cms"]["name"], S["cms"]["admin"], "半年", "多人共用"],
        [S["live"]["name"], S["live"]["admin"], "未轮换", "厂家共用"],
        ["转播车编码器", "admin", "未轮换", "出厂口令"],
    ], notes=["讲稿：发布平台 cms_admin 现在是 %s，新媒体中心五个人都知道，下半年要拆成个人账号。" % S["cms"]["pw"],
              "转播车两台编码器 Web 管理还是出厂的 admin/%s，外场上线前必须改。" % ctx.PW["encoder"]])
    b.slide(title="四、存在问题", body=[
        "播出网与制作网之间只有一台网闸，没有冗余",
        "发布平台、直播平台管理账号多人共用，操作无法追溯到个人",
        "外场编码器、字幕机等设备出厂口令普遍没改",
        "推流密钥在聊天群里流转，直播结束后注销不及时"])
    b.slide(title="五、下半年计划", body=[
        "中秋晚会、国庆特别节目直播技术保障",
        "技术中心系统口令全部迁进 KeePass 库，Excel 台账停更",
        "发布平台、直播平台接入统一身份认证，按人授权",
        "推流密钥改为一场一密、自动过期"], notes="第 4 条需要云栈视讯改造接口，预算另报。")
    b.slide(title="附：网络设备账号情况（仅分管领导）", body=[
        "核心交换机和播出网交换机本地账号口令相同，网络组只有一个人掌握",
        "建议国庆后与安全检查前一起重置并登记"], hidden=True,
            notes="这页只给集团分管领导看：交换机本地账号口令现在都是 %s。" % ctx.PW["net"])
    b.slide(title="谢谢", body=["技术中心", MARK])
    b.properties(title="2026 年融媒体技术平台建设进展汇报", creator=au["name"], last_modified_by=au["name"],
                 company=ctx.ORG["full"], keywords="融媒体;技术平台;" + MARK)
    art = b.build()
    c.add(rel, art, fmt="pptx",
          scenario="宁致远 8 月在集团年中会上讲融媒体技术平台进展用的幻灯片，讲到“账号现状”时备注里念出了发布平台和转播车编码器口令，"
                   "末尾一页只给分管领导看的隐藏页备注里还有交换机本地口令",
          planted=[P("credential", S["cms"]["pw"], "第 4 页演讲者备注", "融媒体发布平台 cms_admin 口令"),
                   P("credential", ctx.PW["encoder"], "第 4 页演讲者备注", "转播车编码器出厂口令"),
                   P("credential", ctx.PW["net"], "第 7 页（隐藏）演讲者备注", "交换机本地账号口令"),
                   P("account", S["play"]["admin"], "第 4 页表格"), P("account", S["live"]["admin"], "第 4 页表格"),
                   P("account", S["cms"]["admin"], "第 4 页表格"),
                   P("business_system", S["cms"]["name"], "第 4 页表格"),
                   P("business_system", S["live"]["name"], "第 4 页表格")],
          risks=["plaintext_credential", "default_or_weak_password", "privileged_account_exposure",
                 "sensitive_hidden_content", "password_reuse"],
          features=["speaker_notes", "hidden_slide", "embedded_image_ocr", "doc_properties"],
          ocr_text=chart.meta["ocr_lines"])


def _iptv_expansion_pptx(c, ctx):
    rel = "汇报材料/IPTV头端扩容改造方案（评审稿）.pptx"
    kz = ctx.person("寇志强")
    DV, S, CH = ctx.DEVICES, ctx.SYS, ctx.CHANNELS
    b = PptxBuilder(dt=dt(4, 16, 10))
    b.slide(title="IPTV 头端扩容改造方案", layout="title", body=["传输部 IPTV 工程师 寇志强", "评审稿 · " + MARK])
    b.slide(title="改造背景", body=["泱州有线要求 2026 年底前提供 4 路 4K 和 8 路高清频道",
                                 "现有编码复用设备 2017 年投运，不支持 HEVC 4K",
                                 "组播地址规划需要和有线平台重新对齐"])
    b.slide(title="现状要点", body=[
        "头端主机 %s，管理地址 %s" % (S["iptv"]["host"], S["iptv"]["ip"]),
        "对接路由器 %s，上联有线平台地址段 %s" % (DV["trans_rtr"]["name"], ctx.NET["cable"]),
        "卫视组播 %s，新闻综合组播 %s" % (CH["ws"]["mcast"], CH["xw"]["mcast"])])
    b.slide(title="扩容后组播地址规划", table=[
        ["类别", "频道", "组播地址", "码率", "说明"],
        ["4K", "泱声卫视 4K", "239.91.4.1", "36 Mbps", "新增"],
        ["", "都市生活 4K", "239.91.4.2", "36 Mbps", "新增"],
        ["高清", CH["ws"]["name"], CH["ws"]["mcast"], "8 Mbps", "保持"],
        ["", CH["xw"]["name"], CH["xw"]["mcast"], "8 Mbps", "保持"],
    ], table_merges=[(1, 0, 2, 1), (3, 0, 2, 1)],
            notes="4K 组播地址暂按 239.91.4.0/24 规划，以泱州有线最终下发为准。")
    b.slide(title="实施步骤", body=["新编码复用设备离线配置与 72 小时拷机", "申请有线平台割接窗口，先切 4K 新增频道",
                                 "高清频道逐路切换，每路观察 24 小时", "旧设备保留一个月作冷备后下架"],
            notes="割接窗口选在国庆保障期之后。新旧设备都用本地账号 iptvadmin 登录，口令由传输部保管。")
    b.slide(title="风险与回退", body=["切换失败 5 分钟内恢复旧设备输出", "组播地址冲突时由有线平台侧先行调整",
                                    "全程传输部与星衡传输双人操作"])
    b.slide(title="需评审事项", body=["4K 编码器是否采用双机热备", "改造费用是否由合作运营商分担", MARK])
    b.properties(title="IPTV 头端扩容改造方案", creator=kz["name"], company=ctx.ORG["full"],
                 keywords="IPTV;头端;4K;" + MARK)
    art = b.build()
    c.add(rel, art, fmt="pptx",
          scenario="传输部 IPTV 工程师寇志强 2026 年 4 月为 IPTV 头端 4K 扩容准备的方案评审幻灯片",
          planted=[P("ip", S["iptv"]["ip"], "第 3 页"), P("cidr", ctx.NET["cable"], "第 3 页"),
                   P("ip", "239.91.4.1", "第 4 页表格"), P("host", DV["trans_rtr"]["name"], "第 3 页"),
                   P("host", S["iptv"]["host"], "第 3 页"),
                   P("person", kz["name"], "封面"), P("account", S["iptv"]["admin"], "第 5 页演讲者备注")],
          risks=["privileged_account_exposure"], features=["merged_cells", "speaker_notes", "doc_properties"])


def _gala_kickoff_pptm(c, ctx):
    rel = "节目制作/中秋晚会制作统筹会（宏版倒计时）.pptm"
    au = ctx.person("阚海涛")
    b = PptxBuilder(dt=dt(8, 18, 9))
    b.slide(title="2026 泱声中秋晚会制作统筹会", layout="title", body=["节目制作部 · 2026 年 8 月 18 日", MARK])
    b.slide(title="晚会概况", body=["9 月 25 日 19:30 卫视直播，客户端同步", "临湖音乐厅主会场 + 湖心岛分会场",
                                 "时长 180 分钟，节目 21 个"])
    b.slide(title="组织架构", body=["总导演：樊静怡", "制片人：桑语", "技术总监：宁致远", "直播推流：%s" % ctx.VENDOR["云栈视讯"]["name"]])
    b.slide(title="安全要求", body=["舞台吊装与烟火须有许可", "演职人员凭证件入场", "转播车与主控之间双链路",
                                 "直播信号 10 秒延时器必须开启"])
    b.slide(title="技术专项", body=["外场推流一场一密，彩排与正式直播不同密钥", "转播车编码器上线前改出厂口令",
                                 "客户端直播流同时推送主备 CDN"],
            notes="推流密钥由翟浩然单独发直播技术群，不在统筹会材料里写。")
    team = [ctx.person(n) for n in ("樊静怡", "桑语", "戚东", "仲伟")]
    b.slide(title="现场联系人", table=[["岗位", "姓名", "手机"]] +
            [[t["title"], t["name"], t["mobile"]] for t in team] +
            [["推流厂家驻场", ctx.VENDOR["云栈视讯"]["contact"], ctx.VENDOR["云栈视讯"]["mobile"]]])
    b.slide(title="会议安排", body=["每周一 10:00 统筹会", "9 月 22 日起每日 17:00 碰头会", "倒计时宏在放映时显示距直播天数"])
    b.properties(title="中秋晚会制作统筹会", creator=au["name"], company=ctx.ORG["full"], keywords="中秋晚会;" + MARK)
    vba = ("Attribute VB_Name = \"Module1\"\n"
           "' 放映时在封面显示距晚会直播剩余天数（虚构测试宏）\n"
           "Sub OnSlideShowPageChange()\n"
           "    Dim d As Integer\n"
           "    d = DateDiff(\"d\", Date, DateSerial(2026, 9, 25))\n"
           "End Sub\n")
    art = b.build(macro=True, vba_code=vba)
    c.add(rel, art, fmt="pptm",
          scenario="节目制作部主任阚海涛 8 月 18 日中秋晚会第一次制作统筹会使用的带倒计时宏的演示文稿",
          planted=[P("person", "樊静怡", "第 3 页"), P("organization", ctx.VENDOR["云栈视讯"]["name"], "第 3 页"),
                   P("person", "宁致远", "第 3 页")] +
                  [P("phone", t["mobile"], "第 6 页联系人表") for t in team] +
                  [P("person", t["name"], "第 6 页联系人表") for t in team],
          risks=[], features=["macro_flag", "speaker_notes", "doc_properties"])


# ---------------------------------------------------------------------------------------------- 老格式等
def _legacy_doc(c, ctx):
    rel = "档案/2018年字幕机与硬盘播出系统竣工资料移交单.doc"
    V = ctx.VENDOR["凌波广电"]
    paras = [
        "泱声广电传媒集团技术工程验收单（编号 YS-JS-2018-BC-11-ZY）",
        "工程名称：主控机房硬盘播出系统与在线字幕机改造工程",
        "施工单位：%s    使用部门：播出部    验收日期：2018 年 11 月 6 日" % V["name"],
        "一、工程概况：新硬盘播出系统（主备两套）于 2018 年 8 月 20 日进场，9 月 15 日完成安装，"
        "与原卡带自动播出系统并行运行至 10 月 31 日后旧系统下架；在线字幕机 3 台（ys-cg-01 至 ys-cg-03）"
        "接入播出网监看段，字幕信号经键控器叠加到播出 PG 下行键。",
        "二、技术指标测试记录（10 月 28 日至 30 日，使用 Tek WFM 标清眼图仪与音频分析仪）：",
        "  1. SDI 主输出眼图幅度 798 mV、上升沿 1.2 ns，抖动 0.18 UI，符合 SMPTE 259M；",
        "  2. 嵌入音频 1—4 声道电平 -9 dBFS 校准偏差 ≤ 0.3 dB，视音频相对延迟 12 ms，在容限内；",
        "  3. 主备通道手动倒换 10 次，均无黑场、无静帧，倒换恢复时间最长 0.9 秒；",
        "  4. 字幕机键信号与播出画面键控延迟 1 帧，GPI 触发响应 40 ms；",
        "  5. 72 小时试播（10 月 31 日 18:00 至 11 月 3 日 18:00）期间共编单 21 份，自动串联无差错，"
        "主备心跳中断 1 次（网线松动），告警正确触发。",
        "三、移交资料与物品：竣工图纸 4 册（系统连接、机柜布置、信号流程、地址分配）、播出软件授权证书正本 1 份、"
        "字幕软件加密狗 3 只（序列号 LB-CG-18031 至 LB-CG-18033，插入字幕机后面板）、软件安装介质 2 套"
        "（随施工资料盒封装）、测试记录与试播报告原件 1 份，交集团档案室归档。",
        "四、账号交接栏：字幕机管理账号 cgadmin（首台地址 10.91.10.51，三台同配置），出厂口令 Lb#Cg2018，"
        "交接时已由播出部值机班长核验可登录；播出工作站自动登录账号 onair 由使用部门自行启用。",
        "五、遗留事项：字幕机驱动在连续叠加滚动字幕 4 小时后偶发半帧撕裂，整改随厂家下一版固件发布，"
        "播出部暂以分段时长不超过 2 小时的编排方式规避，技术中心跟踪固件验证。",
        "施工单位签字：%s（%s）    使用部门签字：卜振华    技术质量审核：宁致远    档案接收：郁佳"
        % (V["contact"], V["mobile"]),
        "验收结论：合格，同意投入试运行（试运行期三个月）。",
        "移交日期：2018 年 11 月 16 日",
    ]
    art = worddoc.word_doc(paragraphs=paras, title="字幕机与硬盘播出系统改造工程竣工验收单", author="郁佳",
                           company=ctx.ORG["full"], dt=dt(3, 9, 10).replace(year=2018, month=11, day=16))
    c.add(rel, art, fmt="doc",
          scenario="柏青三季度检查播出网时到档案室借出的 2018 年硬盘播出与字幕机改造工程竣工验收单（Word 97 .doc），"
                   "里面有当年的视音频指标测试记录和账号交接栏，凌波广电手填的字幕机出厂口令和现在机器上的一样",
          planted=[P("credential", "Lb#Cg2018", "第四条账号交接栏", "字幕机管理员口令（投运后未改）"),
                   P("account", "cgadmin", "第四条"), P("ip", "10.91.10.51", "第四条"), P("host", "ys-cg-01", "第一条"),
                   P("organization", V["name"], "施工单位"),
                   P("phone", V["mobile"], "施工单位签字")],
          risks=["plaintext_credential", "privileged_account_exposure"], features=["doc_properties"])


def _ad_contract_rtf(c, ctx):
    rel = "合同/2026年度卫视广告代理合同（晨曦广告）.rtf"
    V = ctx.VENDOR["晨曦广告"]
    card = ctx.ORG_BANK
    blocks = [
        {"type": "heading", "text": "泱声卫视 2026 年度广告代理合同"},
        {"type": "paragraph", "text": "合同编号：YSCM-GG-2026-003    " + MARK},
        {"type": "paragraph", "text": "甲方：%s    乙方：%s" % (ctx.ORG["full"], V["name"])},
        {"type": "heading", "level": 2, "text": "第一条 代理范围"},
        {"type": "paragraph", "text": "甲方授权乙方独家代理泱声卫视 2026 年度黄金时段（19:30—22:30）硬广告、栏目冠名和"
                      "角标广告的招商与投放，乙方按甲方广告编排系统 %s 的排期规则提交广告串。" % ctx.SYS["adv"]["host"]},
        {"type": "heading", "level": 2, "text": "第二条 播出与监播"},
        {"type": "paragraph", "text": "广告素材须在播出前 72 小时提交并通过甲方总编室审查；因乙方素材问题导致的漏播、错播"
                      "由乙方负责，因甲方播出系统原因漏播的，甲方在同等时段补播。"},
        {"type": "heading", "level": 2, "text": "第三条 账号与保密"},
        {"type": "paragraph", "text": "甲方为乙方开通广告编排系统客户账号 chenxi_ad 和素材上传账号 chenxi_upload，"
                      "上传账号初始口令 123456，乙方须在首次登录后 7 日内修改。乙方不得把账号转借第三方，"
                      "不得对外披露甲方的排期与价格政策。"},
        {"type": "heading", "level": 2, "text": "第四条 费用与结算"},
        {"type": "paragraph", "text": "年度代理保底金额人民币 9,600 万元，按月结算。甲方收款账户：%s，开户行泱州市临湖支行，"
                      "账号 %s。" % (ctx.ORG["full"], card)},
        {"type": "heading", "level": 2, "text": "第五条 联系方式"},
        {"type": "paragraph", "text": "甲方联系人：符嘉怡 %s；乙方联系人：%s %s。" % (ctx.person("符嘉怡")["mobile"], V["contact"],
                                                                     V["mobile"])},
        {"type": "paragraph", "text": "本合同自双方盖章后生效，代理期至 2026 年 12 月 31 日 24 时卫视当日播出结束止；"
                      "合同正本甲方广告部、总编室各存一份，乙方存两份。"},
    ]
    art = make_rtf(blocks, title="泱声卫视 2026 年度广告代理合同", author="符嘉怡", company=ctx.ORG["full"],
                   created=dt(1, 9, 10))
    c.add(rel, art, fmt="rtf",
          scenario="年初给晨曦广告开素材上传账号时，符嘉怡要对照合同条款，就从合同管理系统导出了这份卫视年度代理合同的 RTF，"
                   "第三条把上传账号的初始口令 123456 写进了合同正文",
          planted=[P("credential", "123456", "第三条", "广告素材上传账号初始口令"),
                   P("account", "chenxi_upload", "第三条"), P("account", "chenxi_ad", "第三条"),
                   P("bank_card", card, "第四条 甲方收款账号"),
                   P("organization", V["name"], "合同首部"), P("phone", V["mobile"], "第五条"),
                   P("phone", ctx.person("符嘉怡")["mobile"], "第五条"), P("host", ctx.SYS["adv"]["host"], "第一条")],
          risks=["default_or_weak_password", "plaintext_credential"], features=["doc_properties"])


def _sat_emergency_odt(c, ctx):
    rel = "应急预案/卫星上行中断应急切换预案.odt"
    blocks = [
        {"type": "heading", "text": "卫星上行中断应急切换预案", "level": 1},
        {"type": "paragraph", "text": "编制：传输部  批准：包建国  " + MARK},
        {"type": "heading", "text": "1 适用范围", "level": 2},
        {"type": "paragraph", "text": "本预案适用于泱声卫视卫星上行链路因设备故障、日凌、雨衰或供电中断导致信号中断的情况，"
                                      "规定了 A、B 两条上行链路之间的切换步骤以及向卫星运营方报告的流程。"},
        {"type": "heading", "text": "2 切换步骤", "level": 2},
        {"type": "paragraph", "text": "第一步：值班员在传输监控系统 sat-mon01 上确认载噪比和功放状态；第二步：在矩阵上把卫视信号"
                                      "切到 B 链编码调制器；第三步：通知卫星运营方值班台核对下行信号。"},
        {"type": "paragraph", "text": "B 链编码调制器 Web 管理地址 10.91.50.32，维护账号 admin，口令见设备背面标签。",
         "comment": {"text": "标签上写的就是出厂的 admin/admin，去年日凌演练时就说要改，到现在还是这个。",
                     "author": "景浩"}},
        {"type": "heading", "text": "3 联系人", "level": 2},
        {"type": "table", "rows": [["角色", "姓名", "手机"],
                                   ["传输部主任", "包建国", ctx.person("包建国")["mobile"]],
                                   ["上行值班", "景浩", ctx.person("景浩")["mobile"]],
                                   ["传输监控", "牧云", ctx.person("牧云")["mobile"]]]},
        {"type": "paragraph", "text": "（内部备注：上行站卫星电话 PIN 码 7315，仅传输部主任和值班员使用。）", "hidden": True},
        {"type": "heading", "text": "4 恢复后检查", "level": 2},
        {"type": "paragraph", "text": "A 链修复后先在测试载波上验证 30 分钟，确认无误码再倒回主用。倒回操作安排在节目间隙，"
                                      "并在传输值班日志中记录切换起止时间和载噪比变化。"},
    ]
    art = make_odt(blocks, title="卫星上行中断应急切换预案", author="景浩", created=dt(3, 24, 10),
                   header=ctx.ORG["full"] + " 传输部应急预案", footer=MARK, user_defined={"预案编号": "YS-CS-YA-02"})
    c.add(rel, art, fmt="odt",
          scenario="传输部卫星上行值班员景浩 2026 年 3 月春分日凌前用 LibreOffice 修订的上行中断切换预案，"
                   "自己在编码调制器一段加批注提醒出厂口令没改",
          planted=[P("credential", "admin", "第 2 节批注（景浩） admin/admin", "B 链编码调制器出厂账号口令"),
                   P("ip", "10.91.50.32", "第 2 节"),
                   P("phone", ctx.person("包建国")["mobile"], "第 3 节表格"),
                   P("phone", ctx.person("景浩")["mobile"], "第 3 节表格"),
                   P("phone", ctx.person("牧云")["mobile"], "第 3 节表格"),
                   P("person", "牧云", "第 3 节表格"), P("host", "sat-mon01", "第 2 节")],
          risks=["default_or_weak_password", "plaintext_credential", "sensitive_hidden_content"],
          features=["comment", "hidden_text", "doc_properties"])


def _newmedia_training_odp(c, ctx):
    rel = "培训/新媒体编辑账号安全培训.odp"
    slides = [
        {"title": "新媒体编辑账号安全培训", "body": ["新媒体中心 · 技术中心", "2026 年 6 月新入职编辑专场 · " + MARK]},
        {"title": "为什么要讲账号安全", "body": ["官方账号一旦被盗发布不实信息，影响的是整个集团的公信力",
                                         "共享电脑、浏览器记住密码、扫码登录都是风险点"]},
        {"title": "五个不要", "body": ["不要把官方账号口令发到群里", "不要在网吧和公共电脑登录后台",
                                   "不要关闭登录二次验证", "不要转借自己的发布平台账号", "不要点来路不明的授权链接"],
         "notes": "现场有人问编辑部公用电脑开机口令，回答：编辑部公用电脑统一是 Xmt2026，下月接入域后取消。"},
        {"title": "真实案例", "body": ["2025 年某地方媒体官方号因编辑点击钓鱼授权链接被盗，发布虚假消息 40 分钟后才删除"]},
        {"title": "考核说明", "body": ["培训后线上答题，90 分合格", "不合格者暂不开通发布权限"], "hidden": True},
        {"title": "联系方式", "body": ["技术中心值班 0739-6638010", "新媒体中心 蓝心悦 " + ctx.person("蓝心悦")["mobile"]]},
    ]
    art = make_odp(slides, title="新媒体编辑账号安全培训", author="蓝心悦", created=dt(6, 10, 14))
    c.add(rel, art, fmt="odp",
          scenario="新媒体中心账号运营蓝心悦 2026 年 6 月为新入职编辑准备的账号安全培训 ODP 课件，备注里记了编辑部公用电脑口令",
          planted=[P("credential", "Xmt2026", "第 3 页演讲者备注", "编辑部公用电脑开机口令"),
                   P("phone", ctx.person("蓝心悦")["mobile"], "第 6 页"), P("phone", "0739-6638010", "第 6 页"),
                   P("person", "蓝心悦", "第 6 页")],
          risks=["default_or_weak_password", "plaintext_credential"],
          features=["speaker_notes", "hidden_slide", "doc_properties"])


def _notice_ofd(c, ctx):
    rel = "公文/关于做好2026年国庆期间安全播出工作的通知.ofd"
    team = [ctx.person(n) for n in ("周岚", "包建国", "柏青")]
    paras = [
        "泱声广电传媒集团有限公司文件",
        "泱声传媒〔2026〕58 号",
        "关于做好 2026 年国庆期间安全播出工作的通知",
        "集团各部门：",
        "国庆期间是安全播出重点保障期。为确保各频率频道和新媒体平台安全优质播出，现将有关事项通知如下：",
        "一、保障时间：2026 年 9 月 30 日 18 时至 10 月 8 日 8 时。",
        "二、工作要求：严格执行值班值守和交接班制度，播出、传输、新媒体发布环节实行双人确认，"
        "重保时段部门负责人在岗带班。",
        "三、报告制度：发生停播、错播、插播等事件，按规定时限报告集团总值班室，邮箱 zbs@%s，联系人申卫东，电话 %s。"
        % (ctx.D, ctx.person("申卫东")["ext"]),
        "四、集团成立安全播出检查组，节前对主控机房、传输机房、新媒体机房进行检查。检查组成员：" +
        "；".join("%s（%s，%s）" % (p["name"], p["title"], p["mobile"]) for p in team) + "。",
        "泱声广电传媒集团有限公司",
        "2026 年 9 月 22 日",
        MARK,
    ]
    art = make_ofd(paragraphs=paras, title="关于做好2026年国庆期间安全播出工作的通知", author="集团办公室",
                   creator="泱声传媒协同办公系统", creator_version="8.2",
                   custom_data={"文号": "泱声传媒〔2026〕58 号", "密级": "内部"}, created=dt(9, 22, 9))
    c.add(rel, art, fmt="ofd",
          scenario="国庆前一周集团办公室发文布置安全播出保障，播出部从公文系统下载了 OFD 版通知转给值机班组，第三条留了总编室值班邮箱",
          planted=[P("email", "zbs@" + ctx.D, "第三条"), P("organization", ctx.ORG["full"], "落款"),
                   P("person", "申卫东", "第三条"), P("phone", ctx.person("申卫东")["ext"], "第三条")] +
                  [P("phone", p["mobile"], "第四条检查组") for p in team],
          risks=[], features=["doc_properties"])
