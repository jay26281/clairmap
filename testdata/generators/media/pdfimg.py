"""PDF 与图片：版权许可合同（加密）、等保测评摘要、补丁指引、播出事故调查扫描件、推流地址分配表，以及各类截图（泱声传媒）。"""
from __future__ import annotations

import hashlib

from fmtkit import ids
from fmtkit import images as I
from fmtkit.pdf import PdfBuilder

from ._util import MARK, P, dt, push_url
from .office import TALKS_DOCX, TALKS_DOCX_PW

LICENSE_PDF = "版权运营/鸿影文化2026年电视剧播映权许可合同（加密）.pdf"
LICENSE_PDF_PW = "Hy#Lic2026-ht"


def build(c, ctx):
    _license_contract(c, ctx)
    _assessment_summary(c, ctx)
    _patch_guide(c, ctx)
    _incident_scan(c, ctx)
    _marathon_push_table(c, ctx)
    _terminal_cdn_auth(c, ctx)
    _terminal_playdb(c, ctx)
    _terminal_mam_export(c, ctx)
    _terminal_ffmpeg(c, ctx)
    _chat_gala(c, ctx)
    _table_iptv_mcast(c, ctx)
    _scan_approval_tif(c, ctx)
    _login_satmon(c, ctx)
    _dashboard_live(c, ctx)
    _sticky_master_control(c, ctx)
    _table_host_fee(c, ctx)
    _scan_guest_ids(c, ctx)


# ---------------------------------------------------------------------- PDF
def _license_contract(c, ctx):
    V = ctx.VENDOR["鸿影文化"]
    ent = ctx.VENDOR_ENTITY["鸿影文化"]
    uscc_b, card = ent["uscc"], ent["bank"]
    b = PdfBuilder()
    b.info(title="电视剧播映权许可合同（鸿影文化）", author="贲晓雯", subject="版权许可", keywords="版权;播映权;" + MARK,
           created=dt(3, 16, 15), Company=ctx.ORG["full"])
    b.heading("电视剧播映权许可合同", 1)
    b.paragraph("合同编号：YS-BQ-2026-HY-007")
    b.paragraph("许可方（甲方）：%s，统一社会信用代码 %s。" % (V["name"], uscc_b))
    b.paragraph("被许可方（乙方）：%s，统一社会信用代码 %s，地址 %s。" % (ctx.ORG["full"], c.man.doc["organization"]["uscc"],
                                                       ctx.ORG["addr"]))
    b.heading("第一条 授权节目与权利范围", 2)
    b.paragraph("甲方将其依法享有著作权的电视剧《临湖人家》（40 集）、《长河以北》（36 集）、《春分》（32 集）在中国大陆地区的"
                "卫视首轮播映权许可乙方在泱声卫视使用，《临湖人家》同时许可乙方在泱视频客户端进行非独家点播，"
                "点播仅限登录用户、限中国大陆 IP，且不得开放下载缓存。")
    b.table([["剧目", "集数", "权利类型", "授权期", "单集价（万元）"],
             ["临湖人家", "40", "卫视首轮 + 网络非独家", "2026-10-01 至 2028-09-30", "68"],
             ["长河以北", "36", "卫视首轮", "2026-07-01 至 2028-06-30", "52"],
             ["春分", "32", "卫视首轮", "2026-04-01 至 2028-03-31", "45"]], col_widths=[70, 40, 130, 140, 80])
    b.heading("第二条 播出安排与首播限制", 2)
    b.paragraph("乙方应于授权期开始后六个月内安排黄金时段首播，每晚不超过两集；首轮播出完毕前，乙方不得将节目授权给第三方，"
                "亦不得在泱视频客户端提前上线未播剧集。节目播出时须保留片头片尾的出品方署名。")
    b.heading("第三条 许可费与支付", 2)
    b.paragraph("三部剧单集许可费合计 6032 万元（含税，40×68 + 36×52 + 32×45），分三期支付：签约后 15 个工作日内付 30%%，"
                "首播开始后付 40%%，首轮播完后付 30%%。"
                "汇入甲方账户：开户行 %s，户名 %s，账号 %s。" % (ent["bank_name"], V["name"], card))
    b.page()
    b.heading("第四条 播出母带交付", 2)
    b.paragraph("甲方以 XDCAM HD422 50Mbps MXF 文件形式交付播出母带，通过乙方版权管理系统（%s）的外部投递通道上传，"
                "上传完成后由乙方媒资管理员校验技审报告。" % ctx.SYS["copyright"]["host"])
    b.paragraph("甲方投递账号 hongying_upload，初始口令由乙方版权运营部另行通知，投递通道开放时间为 2026 年 3 月 20 日。")
    b.heading("第五条 联系人", 2)
    b.table([["", "姓名", "手机", "邮箱"],
             ["甲方", V["contact"], V["mobile"], "wen.shuyao@" + V["domain"]],
             ["乙方", "贲晓雯", ctx.person("贲晓雯")["mobile"], ctx.person("贲晓雯")["email"]]], col_widths=[50, 80, 120, 200])
    b.paragraph("本合同经双方法定代表人或授权代表签字并加盖合同专用章后生效，一式四份，双方各执两份。")
    art = b.build(user_password=LICENSE_PDF_PW, owner_password="Ys-Owner#Hy2026", encryption="aes128",
                  permissions=["print"])
    c.add(LICENSE_PDF, art, fmt="pdf", password=LICENSE_PDF_PW,
          scenario="版权运营部主任贲晓雯 3 月中旬与鸿影文化签订的三部电视剧播映权许可合同，许可费合计 6032 万元，"
                   "加密后通过邮件发给财务和总编室",
          planted=[P("uscc", uscc_b, "第1页 许可方"), P("bank_card", card, "第1页 第三条"),
                   P("organization", V["name"], "第1页 许可方"), P("person", V["contact"], "第2页 联系人表"),
                   P("phone", V["mobile"], "第2页 联系人表"), P("phone", ctx.person("贲晓雯")["mobile"], "第2页 联系人表"),
                   P("email", "wen.shuyao@" + V["domain"], "第2页 联系人表"),
                   P("account", "hongying_upload", "第2页 第四条"), P("host", ctx.SYS["copyright"]["host"], "第2页 第四条")],
          risks=[], features=["password_required", "doc_properties"])


def _assessment_summary(c, ctx):
    rel = "技术中心/2025年度播出系统等级保护测评报告（摘要）.pdf"
    S = ctx.SYS
    b = PdfBuilder()
    b.info(title="2025年度播出系统等级保护测评报告（摘要）", author="柏青", keywords="等保;播出系统;" + MARK,
           created=dt(1, 14, 10))
    b.heading("2025 年度播出系统与融媒体平台等级保护测评报告（摘要）", 1)
    b.paragraph("测评对象：泱声卫视播出控制系统、媒资管理系统、融媒体发布平台、泱视频 App 后端，播出控制系统定级为第三级，"
                "其余为第二级。现场测评于 2025 年 12 月 1 日至 12 月 12 日进行，测评机构为省广播电视网络安全测评中心（虚构）。")
    b.heading("一、总体结论", 2)
    b.paragraph("播出控制系统得分 76.2 分，结论为“基本符合”；融媒体发布平台 81.5 分。高风险问题 4 项、中风险 12 项。")
    b.heading("二、高风险问题", 2)
    hi = [["编号", "问题", "涉及资产", "整改要求"],
          ["H-01", "播控主备服务器与 3 台播出工作站使用同一本地管理员口令", "%s（%s）" % (S["play"]["host"], S["play"]["ip"]),
           "6 月播控服务器替换时分账号"],
          ["H-02", "IPTV 编码器 Web 管理保持出厂口令 %s，且从办公网可达" % ctx.PW["encoder"],
           "%s 下挂 6 台编码器" % S["iptv"]["host"], "修改口令并限制管理源地址"],
          ["H-03", "媒资库 Oracle 应用账号可从非编网直连，口令写在非编客户端配置文件里", "%s（%s）" % (S["mam"]["host"], S["mam"]["ip"]),
           "非编经媒资接口访问"],
          ["H-04", "融媒体发布平台后台对互联网开放，无登录失败锁定", S["cms"]["ip"], "限源 + 双因素"]]
    b.table(hi, col_widths=[40, 190, 130, 110], size=9)
    b.paragraph("H-04 所指后台即 %s/admin，测评期间从互联网可直接打开登录页。" % S["cms"]["host"])
    b.page()
    b.heading("三、中风险问题（节选）", 2)
    mids = ["单向导入网闸摆渡策略允许 zip 压缩包，未限定为 MXF 素材", "卫星传输监控平台使用 HTTP 明文登录",
            "直播推流地址长期不更换，推流密钥写在外场工作群", "CDN 回源鉴权 KEY 两年未轮换", "播出网交换机 SNMP 使用 public 团体名",
            "串联单系统未对审稿操作留存日志", "广告编排系统与播控系统同步接口无签名", "新媒体官方账号多人共用登录口令",
            "非编工作站 USB 存储未禁用", "域控审计策略未记录登录失败", "播出单打印文件未做水印", "备播素材盘未加密"]
    for k, m in enumerate(mids, 1):
        b.paragraph("M-%02d  %s" % (k, m), size=10)
    b.heading("四、复测安排", 2)
    b.paragraph("整改完成后由技术中心网络安全主管柏青（%s）汇总复测申请。测评报告全文和整改台账在测评门户：" % ctx.person("柏青")["email"])
    url = "https://assess.yangsheng-media.example/report/2025/YS-DJCP-1201"
    b.link(text=url, uri=url)
    art = b.build()
    c.add(rel, art, fmt="pdf",
          scenario="测评机构的正式报告有两百多页，柏青 1 月只摘了播出系统的高风险项发给播出部和传输部整改，每一项都写着涉及的主机地址和现场测出的出厂口令",
          planted=[P("host", S["play"]["host"], "第1页 高风险表 H-01"), P("ip", S["play"]["ip"], "第1页 高风险表 H-01"),
                   P("credential", ctx.PW["encoder"], "第1页 高风险表 H-02", "IPTV 编码器出厂口令"),
                   P("host", S["iptv"]["host"], "第1页 高风险表 H-02"), P("ip", S["mam"]["ip"], "第1页 高风险表 H-03"),
                   P("host", S["cms"]["host"], "第1页 高风险表 H-04"), P("url", url, "第2页 末尾链接"),
                   P("email", ctx.person("柏青")["email"], "第2页 四"), P("person", "柏青", "第2页 四")],
          risks=["default_or_weak_password", "external_reference_honeytoken", "plaintext_credential", "password_reuse"],
          features=["pdf_uri_action", "doc_properties"])


def _patch_guide(c, ctx):
    rel = "运维手册/播出工作站离线补丁与字库更新指引.pdf"
    share = r"\\fs01.corp.yangsheng-media.example\soft\playout\2026Q3\ws_patch_offline.cmd"
    font = r"\\fs01.corp.yangsheng-media.example\soft\cg-fonts\ys_cg_fontpack_2026.exe"
    b = PdfBuilder()
    b.info(title="播出工作站离线补丁与字库更新指引", author="乔一帆", keywords="补丁;字库;播出网;" + MARK, created=dt(8, 12, 14))
    b.heading("播出工作站离线补丁与字幕机字库更新指引（2026 年 8 月）", 1)
    b.paragraph("适用范围：播出网内的播控工作站、字幕机、监看多画面服务器。播出网与应用区之间只有单向导入网闸，"
                "补丁和字库包都要先在技术中心中转机上查杀，再经网闸摆渡。")
    b.heading("一、准备", 2)
    steps = ["避开直播和重要节目时段，向总编室报备，原则上安排在每天 01:00 至 05:30 停机检修窗口。",
             "从技术中心软件共享拷贝补丁包，在中转机 ys-av01（10.91.20.250）上完成查杀并记录 MD5。",
             "通过网闸摆渡到播出网备播服务器，摆渡记录在网闸日志中保留 180 天。",
             "同一时间只处理一台工作站，主备两套播控不得同时升级。"]
    for k, s in enumerate(steps, 1):
        b.paragraph("%d. %s" % (k, s))
    b.heading("二、执行", 2)
    b.paragraph("在中转机上打开本 PDF，点击下面的链接即可运行离线补丁脚本：")
    b.launch(text=share, path=share, params="/quiet /norestart")
    b.paragraph("字幕机字库包（含 2026 年国庆、中秋晚会新增字体）：")
    b.launch(text=font, path=font)
    b.paragraph("脚本以本地管理员 playadmin 身份运行，若弹出口令框，请打主控机房电话 0739-6638002 找技术值班。")
    b.heading("三、回退", 2)
    b.paragraph("补丁安装后若播控客户端无法连接播出数据库，立即卸载补丁并切换到备播控，事后在值机日志补记。兼容性说明见：")
    u = "https://wiki.yangsheng-media.example/playout/patch-compat-2026q3"
    b.link(text=u, uri=u)
    b.page()
    b.heading("附：本季度补丁与字库清单", 2)
    patch_rows = [["编号", "类别", "适用设备", "版本", "说明"],
                  ["YS-P-2026-001", "操作系统", "播控工作站（ws01—ws03）", "2026-08 月度累积", "凌波确认不影响播出服务"],
                  ["YS-P-2026-002", "操作系统", "字幕机（ys-cg-01—03）", "2026-08 月度累积", "停机窗口内逐台安装"],
                  ["YS-P-2026-003", "播控客户端", "播控工作站", "6.1.4（当前版本）", "6.2.1 待厂家交付后另行通知"],
                  ["YS-P-2026-004", "显卡驱动", "多画面服务器", "适配当前 6.1.4", "仅多画面监看工作站"],
                  ["YS-P-2026-005", "字库", "字幕机", "2026 国庆字库包", "含晚会新增字体"],
                  ["YS-P-2026-006", "字库", "播出包装机", "2026 国庆字库包", "与字幕机同包"],
                  ["YS-P-2026-007", "操作系统", "垫片服务器", "2026-08 月度累积", "安装后验证垫片自动轮播"],
                  ["YS-P-2026-008", "显卡驱动", "字幕机", "厂家定制版", "解决滚动字幕半帧撕裂（遗留项）"]]
    b.table(patch_rows, col_widths=[100, 80, 150, 110, 150], size=9)
    b.paragraph("以上补丁均在 01:00—05:30 停机检修窗口安装；播控客户端升级包（6.2.1）须等凌波广电 10 月交付后"
                "按《凌波播控 V6.2.1 补丁交付包》升级说明单独安排，不并入本季度包。", size=10)
    art = b.build()
    c.add(rel, art, fmt="pdf",
          scenario="播出工作站不能上网，乔一帆 8 月写了这份离线补丁和字幕字库更新指引，PDF 里的 Launch 链接一点就会运行文件服务器共享上的脚本",
          planted=[P("url", share, "第1页 二、执行（Launch 动作）"), P("url", font, "第1页 Launch 动作"),
                   P("url", u, "第1页 三、回退"), P("ip", "10.91.20.250", "第1页 一、准备"),
                   P("account", "playadmin", "第1页 二、执行"), P("phone", "0739-6638002", "第1页 二、执行")],
          risks=["external_reference_honeytoken", "privileged_account_exposure"],
          features=["pdf_launch_action", "pdf_uri_action", "unc_path", "doc_properties"])


def _incident_scan(c, ctx):
    rel = "播出部/9·27泱声卫视黑场4秒播出事故调查记录（扫描件）.pdf"
    rng = c.rng(rel)
    lines = ["泱声传媒播出事故（差错）调查记录单", "编号：YS-BCSG-2026-0927-01", "",
             "频道：泱声卫视    时间：2026 年 9 月 27 日 19:35:02 至 19:35:06",
             "现象：电视剧《春分》片头前出现黑场 4 秒，伴音中断",
             "当班值机：杜一鸣    技术值班：卜振华    带班：周岚", "",
             "初步原因：播控主服务器与 ys-play-srv02 主备切换时",
             "备机播出列表未同步，备机从空列表起播，2 秒后人工切回",
             "", "处置：19:35:06 手动切至垫片，19:36:40 恢复正常播出",
             "备注：卜振华登录播控服务器排查，账号 playadmin 口令 %s" % ctx.PW["play"],
             "杜一鸣  手机 %s" % ctx.person("杜一鸣")["mobile"]]
    scan = I.scanned_document(lines, rng, fmt="jpeg", title=None, seal="泱声传媒播出部")
    lines2 = ["播出事故调查记录单（续）", "编号：YS-BCSG-2026-0927-01", "",
              "整改措施：",
              "1. 凌波广电 10 月 3 日前修复主备列表同步程序",
              "2. 国庆期间每次切换前人工核对备机列表",
              "3. 值机交接时增加主备列表比对项", "",
              "责任认定：技术原因，三级播出差错，不扣考核分",
              "调查人签名：周岚    技术中心：宁致远",
              "厂家确认：邬启明  电话 %s" % ctx.VENDOR["凌波广电"]["mobile"]]
    scan2 = I.scanned_document(lines2, rng, fmt="jpeg", title=None)
    b = PdfBuilder(footer=False)
    b.info(title="9·27播出事故调查记录（扫描件）", author="扫描仪 YS-SCN-03", keywords="播出事故;扫描件;" + MARK,
           created=dt(9, 28, 11))
    b.image_page(scan.data, ocr_text=scan.meta["ocr_lines"])
    b.image_page(scan2.data, ocr_text=scan2.meta["ocr_lines"])
    art = b.build()
    c.add(rel, art, fmt="pdf", ocr_text=list(scan.meta["ocr_lines"]) + list(scan2.meta["ocr_lines"]),
          scenario="播出部 9 月 28 日扫描归档的卫视黑场 4 秒事故调查记录单，技术值班在备注栏手写了播控服务器管理员口令",
          planted=[P("credential", ctx.PW["play"], "扫描图片 第1页 备注行", "播控服务器 playadmin 口令"),
                   P("account", "playadmin", "扫描图片 第1页 备注行"),
                   P("person", "杜一鸣", "扫描图片"), P("person", "卜振华", "扫描图片"), P("person", "邬启明", "扫描图片 第2页"),
                   P("phone", ctx.person("杜一鸣")["mobile"], "扫描图片"),
                   P("phone", ctx.VENDOR["凌波广电"]["mobile"], "扫描图片 第2页")],
          risks=["plaintext_credential", "password_reuse", "privileged_account_exposure"],
          features=["image_only_pdf", "embedded_image_ocr", "doc_properties"], tags=["image:scan"])


def _marathon_push_table(c, ctx):
    rel = "直播保障/泱州马拉松外场直播推流地址分配表.pdf"
    b = PdfBuilder(landscape=True)
    b.info(title="泱州马拉松外场直播推流地址分配表", author="翟浩然", keywords="马拉松;推流;" + MARK, created=dt(9, 17, 18))
    b.heading("2026 泱州马拉松外场直播推流地址分配（9 月 20 日 06:30—12:00）", 1)
    auth = "1789898400-0-0-b6e1d40c7a52"      # 有效期至北京时间 2026-09-20 18:00
    rows = [["机位", "位置", "流名称后缀", "负责人", "岗位", "手机"]]
    urls = []
    seats = [("1 号摩托机位", "领跑团", "m1", "莫砚秋"), ("2 号摩托机位", "女子组", "m2", "桂晓澜"),
             ("3 号固定机位", "临湖大桥", "f3", "翟浩然"), ("航拍", "湖滨段", "uav", "雍千帆"),
             ("终点机位", "体育中心", "end", "阮青山")]
    pl = []
    for name, pos, sfx, who in seats:
        p = ctx.person(who)
        u = push_url(ctx, "ysws", "%s-%s" % (ctx.STREAM["marathon"], sfx), auth=auth)
        rows.append([name, pos, "-" + sfx, who, p["title"], p["mobile"]])
        urls.append((name, u))
        pl.append(P("url", u, "第1页 推流地址 %s" % name))
        pl.append(P("phone", p["mobile"], "第1页 表格 %s" % name))
    b.table(rows, col_widths=[95, 80, 100, 70, 100, 110], size=10)
    b.paragraph("各机位推流地址（OBS / 编码器“服务器”栏整条粘贴）：", size=10)
    for name, u in urls:
        b.paragraph(name, size=9)
        b.paragraph(u, size=9)
    b.paragraph("备用推流：直播推流平台 %s，外场账号 live_field，口令 %s（9 月 21 日起停用）。" %
                (ctx.SYS["live"]["host"], ctx.PW["live"]))
    b.paragraph("推流入口 %s（%s）。总导播：桂晓澜，外场技术总负责：翟浩然。" %
                (ctx.DEVICES["push"]["host"], ctx.DEVICES["push"]["ip"]))
    b.page()
    b.heading("导播车与回传说明", 2)
    b.paragraph("1 号摩托机位（领跑团）：摄像莫砚秋随头车拍摄，画面经车载 5G 背包主链路回传导播车，"
                "背包故障时先切沿线 2 号机位背包的热备聚合链路，再考虑卫星车。")
    b.paragraph("2 号摩托机位（女子组）：导播桂晓澜随车盯画面，5G 双卡背包回传；进入高楼遮挡段时自动切到"
                "沿线预置的 5G CPE 中继节点。")
    b.paragraph("3 号固定机位（临湖大桥）：翟浩然负责，机位信号走赛道沿线预敷光纤专线直连导播车，"
                "专线中断时改用备用 5G 背包。")
    b.paragraph("航拍（湖滨段）：飞手雍千帆负责，无人机图传信号由湖滨接收车接收后经光纤送上导播车；"
                "风速超限停飞时由 3 号固定机位补位湖滨段画面。")
    b.paragraph("终点机位（体育中心）：阮青山负责，现场信号经卫星车 SNG-02 回传主控，同时本地录制一份备份。")
    b.paragraph("流名称统一为 %s 加机位后缀，鉴权参数有效期到 9 月 20 日 18:00（北京时间）。" % ctx.STREAM["marathon"])
    art = b.build()
    pl += [P("credential", ctx.PW["live"], "第1页 备用推流说明", "直播推流平台 live_field 口令"),
           P("account", "live_field", "第1页 备用推流说明"), P("credential", ctx.STREAM["marathon"], "第2页 说明", "马拉松推流密钥前缀"),
           P("host", ctx.DEVICES["push"]["host"], "第1页 说明"), P("ip", ctx.DEVICES["push"]["ip"], "第1页 说明")]
    c.add(rel, art, fmt="pdf",
          scenario="新媒体中心直播运营翟浩然 9 月 17 日给马拉松外场各机位发的推流地址分配表，每个机位有各自的回传方式"
                   "（摩托 5G 背包、固定机位光纤专线、航拍图传+接收车、终点 SNG），地址里带着鉴权参数和推流密钥",
          planted=pl, risks=["plaintext_credential", "default_or_weak_password", "password_reuse"],
          features=["doc_properties"])


# ---------------------------------------------------------------------- 图片
def _img(c, rel, art, fmt, scenario, planted, risks, kind=None, features=()):
    c.add(rel, art, fmt=fmt, scenario=scenario, planted=planted, risks=risks, features=list(features),
          tags=["image:" + kind] if kind else [])


def _terminal_cdn_auth(c, ctx):
    rel = "截图/CDN回源鉴权排查截图.png"
    O = ctx.SYS["cdn"]
    key = ctx.CDN_AUTH_KEY
    # 鉴权串与哈希真实可复算：md5("/ysws/index.m3u8-1790200000-0-0-" + KEY)
    auth_plain = "/ysws/index.m3u8-1790200000-0-0-%s" % key
    md5 = hashlib.md5(auth_plain.encode("utf-8")).hexdigest()
    art = I.terminal_screenshot([
        ("[cdn_ops@origin01 ~]$", "echo -n '%s' | md5sum" % auth_plain, ["%s  -" % md5]),
        ("[cdn_ops@origin01 ~]$", "curl -sI 'https://%s/ysws/index.m3u8?auth_key=1790200000-0-0-%s'"
         % (ctx.DEVICES["origin"]["host"], md5), ["HTTP/1.1 200 OK", "Content-Type: application/vnd.apple.mpegurl",
                                                  "X-Cache: MISS from origin01"]),
        ("[cdn_ops@origin01 ~]$", "grep -c 'auth failed' /var/log/nginx/origin_auth.log", ["1274"]),
    ], title="cdn_ops@origin01: ~ (%s)" % O["ip"], theme="linux")
    _img(c, rel, art, "png",
         "开发车文博 9 月排查泱视频直播回源 403 时截的终端，md5sum 命令里直接拼进了 CDN A 型鉴权主 KEY（哈希可复算）",
         [P("credential", key, "截图 第1条命令", "CDN A 型鉴权主 KEY"), P("host", ctx.DEVICES["origin"]["host"], "截图 curl 命令"),
          P("ip", O["ip"], "截图 标题栏")],
         ["plaintext_credential", "password_reuse"], "terminal")


def _terminal_playdb(c, ctx):
    rel = "截图/播控数据库播出列表核对截图.png"
    S = ctx.SYS["play"]
    art = I.terminal_screenshot([
        ("C:\\Users\\buzh>", "sqlcmd -S %s -U %s -P %s -d PLAYDB -Q \"select top 3 item_id,title,start_tc from playlist "
         "where channel='YSWS' and play_date='2026-09-27'\"" % (S["ip"], S["admin"], S["pw"]),
         ["item_id     title                    start_tc", "----------- ------------------------ -----------",
          "    9270318 春分 第17集 片头           19:35:00:00", "    9270319 春分 第17集                19:35:20:00",
          "    9270320 广告串 AD-20260927-C3      20:20:00:00", "", "(3 行受影响)"]),
        ("C:\\Users\\buzh>", "ping -n 1 ys-play-srv02", ["来自 10.91.10.22 的回复: 字节=32 时间<1ms TTL=128"]),
    ], title="管理员: 命令提示符 - ys-play-ws02", theme="windows")
    _img(c, rel, art, "png",
         "播控工程师卜振华 9 月 27 日黑场事故后在播出工作站上核对主备播出列表时截的命令行，sqlcmd 带着 playadmin 口令",
         [P("credential", S["pw"], "截图 sqlcmd 命令行", "播控数据库 playadmin 口令"), P("account", S["admin"], "截图"),
          P("ip", S["ip"], "截图"), P("ip", "10.91.10.22", "截图 ping 输出")],
         ["plaintext_credential", "privileged_account_exposure", "password_reuse"], "terminal")


def _terminal_mam_export(c, ctx):
    rel = "截图/媒资库数据泵导出截图.png"
    M = ctx.SYS["mam"]
    art = I.terminal_screenshot([
        ("[oracle@mam-db01 ~]$", "expdp %s/%s@%s:1521/MAMDB schemas=MAM directory=DP_DIR dumpfile=mam_%%U.dmp "
         "parallel=4 logfile=mam_exp_0815.log" % (M["admin"], M["pw"], M["ip"]),
         ["Export: Release 19c Enterprise Edition - Production on 星期六 8月 15 02:10:44 2026",
          "Starting \"MAM_APP\".\"SYS_EXPORT_SCHEMA_01\"", ". . exported \"MAM\".\"ASSET_CATALOG\"   12.8 GB 4417382 rows",
          ". . exported \"MAM\".\"ASSET_KEYFRAME\"   3.1 GB 22810556 rows"]),
        ("[oracle@mam-db01 ~]$", "du -sh /u02/dpdump", ["16G\t/u02/dpdump"]),
    ], title="oracle@mam-db01 — 堡垒机会话 #7710", theme="linux")
    _img(c, rel, art, "png",
         "DBA 庞晓楠 8 月 15 日凌晨在媒资库服务器做全量逻辑导出时截的终端，expdp 命令行里是媒资应用账号和口令",
         [P("credential", M["pw"], "截图 expdp 命令行", "媒资库 mam_app 口令"), P("account", M["admin"], "截图"),
          P("ip", M["ip"], "截图")],
         ["plaintext_credential", "privileged_account_exposure", "password_reuse"], "terminal")


def _terminal_ffmpeg(c, ctx):
    rel = "截图/外场推流机测试推流截图.png"
    u = push_url(ctx, "ysws", ctx.STREAM["gala"])
    art = I.terminal_screenshot([
        ("PS D:\\obs\\bin>", ".\\ffmpeg.exe -re -i D:\\test\\bars_1080i50.mxf -c:v libx264 -b:v 8M -c:a aac -f flv \"%s\"" % u,
         ["Input #0, mxf, from 'D:\\test\\bars_1080i50.mxf':", "  Duration: 00:10:00.00, bitrate: 52304 kb/s",
          "Output #0, flv, to '%s':" % u, "frame= 1500 fps= 25 q=23.0 size=   59012kB time=00:01:00.00 bitrate=8057.2kbits/s"]),
    ], title="Windows PowerShell - 中秋晚会外场推流机 YS-LIVE-NB03", theme="windows")
    _img(c, rel, art, "png",
         "直播运营翟浩然 9 月 24 日中秋晚会彩排时在外场推流笔记本上用彩条测试推流的截图，命令里是晚会正式推流地址",
         [P("url", u, "截图 ffmpeg 命令"), P("credential", ctx.STREAM["gala"], "截图 推流地址", "中秋晚会推流密钥"),
          P("host", ctx.DEVICES["push"]["host"], "截图 推流地址")],
         ["plaintext_credential"], "terminal")


def _chat_gala(c, ctx):
    rel = "截图/中秋晚会技术保障群聊天记录.jpg"
    msgs = [("贲晓雯", "2026-10-21 20:11", "2027 年版权谈判方案加密发邮箱了，打开口令 %s，只给总编室和财务" % TALKS_DOCX_PW, False),
            ("申卫东", None, "收到，明天碰一下首轮谈判的议程", False),
            ("蒲子健", "2026-10-21 20:26", "鸿影三部剧的合同 PDF 口令 %s，财务复核尾款要用" % LICENSE_PDF_PW, False),
            ("翟浩然", None, "晚会直播复盘报告我周五前发群里", False),
            ("卜振华", "2026-10-21 20:40", "凌波邬工 %s 28 号上午来装播控 6.2.1 补丁，主控有人盯" % ctx.VENDOR["凌波广电"]["mobile"], False),
            ("桑语", None, "晚会劳务费都发完了，台账已归档", True)]
    art = I.chat_screenshot(msgs, title="中秋晚会技术保障群（41）", fmt="jpg")
    _img(c, rel, art, "jpg",
         "10 月 21 日晚中秋晚会技术保障群的截图：版权运营部贲晓雯、蒲子健把 10 月 20 日编好的谈判方案和播映权合同的"
         "打开口令直接发在了 41 人的群里",
         [P("credential", TALKS_DOCX_PW, "截图 第1条消息", "用于打开 " + TALKS_DOCX),
          P("credential", LICENSE_PDF_PW, "截图 第3条消息", "用于打开 " + LICENSE_PDF),
          P("phone", ctx.VENDOR["凌波广电"]["mobile"], "截图 第5条消息"), P("person", "贲晓雯", "截图 昵称"),
          P("person", "蒲子健", "截图 昵称")],
         ["plaintext_credential"], "chat")


def _table_iptv_mcast(c, ctx):
    rel = "截图/IPTV组播频道表截图.bmp"
    S = ctx.SYS["iptv"]
    rows = [["序号", "频道", "组播地址", "端口", "码率", "编码器"]]
    chans = [ctx.CHANNELS[k] for k in ("ws", "xw", "ds")]
    for k, ch in enumerate(chans):
        rows.append([k + 1, ch["name"] + " 高清", ch["mcast"], 5000 + ch["sid"], "8 Mbps", "iptv-enc%02d" % (k + 1)])
        rows.append([k + 4, ch["name"] + " 标清", "239.91.11.%d" % (k + 1), 5100 + ch["sid"], "2.5 Mbps", "iptv-enc%02d" % (k + 4)])
    rows.append(["", "", "头端 %s  iptvadmin / %s" % (S["ip"], S["pw"]), "", "", ""])
    art = I.table_screenshot(rows, title="IPTV 头端管理 - 组播输出", style="excel", filename="iptv-mcast-2026.xlsx",
                             sheet_name="组播表", fmt="bmp", size=12)
    _img(c, rel, art, "bmp",
         "IPTV 工程师寇志强 7 月给泱州有线核对组播频道时截的表格，最后一行写了头端管理地址和口令",
         [P("credential", S["pw"], "截图 末行", "IPTV 头端 iptvadmin 口令"), P("ip", S["ip"], "截图 末行"),
          P("ip", ctx.CHANNELS["ws"]["mcast"], "截图 第2行")],
         ["plaintext_credential", "password_reuse"], "table")


def _scan_approval_tif(c, ctx):
    rel = "扫描件/国庆特别直播节目播出审批单.tif"
    rng = c.rng(rel)
    lines = ["泱声传媒节目播出审批单", "编号：ZBS-SP-2026-1001-02", "",
             "节目名称：国庆特别直播《山河锦绣》    频道：泱声卫视",
             "播出时间：2026 年 10 月 1 日 09:30 至 12:00（直播，延时 10 秒）",
             "制片人：桑语  电话 %s" % ctx.person("桑语")["mobile"],
             "导演：樊静怡  电话 %s" % ctx.person("樊静怡")["mobile"], "",
             "一审（栏目）：桑语    二审（部门）：阚海涛    三审（总编室）：申卫东",
             "审片员意见：嘉宾连线环节须预录备播版，延时器由储晓峰值守",
             "技术保障：主控 %s，备路卫星车 SNG-02" % ctx.SYS["play"]["host"], "",
             "总编室签章：鞠明月    日期：2026 年 9 月 28 日"]
    I.set_tiff_compression("lzw")  # 无压缩 TIFF 超过单文件上限
    try:
        art = I.scanned_document(lines, rng, fmt="tif", seal="泱声传媒总编室", footer="第 1 页 共 1 页", width=860)
    finally:
        I.set_tiff_compression("none")
    _img(c, rel, art, "tif",
         "总编室 9 月 28 日签批国庆当天特别直播节目的三审审批单，扫描成 TIFF 归档，票面有制片人和导演手机号",
         [P("person", "桑语", "扫描件"), P("person", "樊静怡", "扫描件"), P("person", "储晓峰", "扫描件"),
          P("phone", ctx.person("桑语")["mobile"], "扫描件"), P("phone", ctx.person("樊静怡")["mobile"], "扫描件"),
          P("host", ctx.SYS["play"]["host"], "扫描件 技术保障")],
         [], "scan")


def _login_satmon(c, ctx):
    rel = "截图/卫星传输监控平台登录页（记住密码）.gif"
    S = ctx.SYS["sat"]
    art = I.login_screen("星衡卫星传输监控系统", S["admin"], S["pw"], password_masked=False,
                         url="http://%s/satmon/login" % S["ip"], fmt="gif", org=ctx.ORG["full"],
                         footer="技术支持：%s %s" % (ctx.VENDOR["星衡传输"]["contact"], ctx.VENDOR["星衡传输"]["mobile"]),
                         dt=dt(5, 19, 2))
    _img(c, rel, art, "gif",
         "5 月 19 日凌晨卫星监控页面打不开，景浩截了登录页发给星衡传输报障，截图里浏览器自动填好的口令被点成了明文",
         [P("credential", S["pw"], "截图 口令框（明文显示）", "卫星传输监控平台口令"), P("ip", S["ip"], "截图 地址栏"),
          P("url", "http://%s/satmon/login" % S["ip"], "截图 地址栏"), P("phone", ctx.VENDOR["星衡传输"]["mobile"], "截图 页脚")],
         ["plaintext_credential", "password_reuse", "privileged_account_exposure"], None)


def _dashboard_live(c, ctx):
    rel = "截图/中秋晚会直播推流监控大屏.webp"
    L = ctx.SYS["live"]
    panels = [{"title": "主推流码率", "value": 8.02, "unit": "Mbps", "series": [7.9, 8.0, 8.1, 8.0, 8.02], "status": "ok"},
              {"title": "备推流码率", "value": 7.96, "unit": "Mbps", "series": [7.8, 7.9, 8.0, 7.96]},
              {"title": "泱视频在线人数", "value": "41.8", "unit": "万", "series": [12, 25, 33, 40, 41.8], "kind": "bar"},
              {"title": "CDN 回源带宽", "value": 3.4, "unit": "Gbps", "series": [1.2, 2.6, 3.1, 3.4]},
              {"title": "推流鉴权", "value": "正常", "unit": "", "status": "ok",
               "note": ["入口 %s" % ctx.DEVICES["push"]["host"], "流 %s" % ctx.STREAM["gala"]]},
              {"title": "延时器", "value": 10, "unit": "s", "status": "warn",
               "note": ["平台 %s 运维账号 %s" % (L["ip"], L["admin"])]}]
    art = I.dashboard_screenshot("泱声中秋晚会直播保障大屏", panels, fmt="webp", subtitle="直播推流平台 · 实时",
                                 dt=dt(9, 25, 20, 41))
    _img(c, rel, art, "webp",
         "新媒体中心 9 月 25 日晚会直播中截的推流监控大屏，用于事后复盘，面板角落显示了晚会推流密钥和平台运维账号",
         [P("credential", ctx.STREAM["gala"], "截图 推流鉴权面板", "中秋晚会推流密钥"), P("ip", L["ip"], "截图 延时器面板"),
          P("account", L["admin"], "截图 延时器面板"), P("host", ctx.DEVICES["push"]["host"], "截图 推流鉴权面板")],
         ["plaintext_credential", "privileged_account_exposure"], None)


def _sticky_master_control(c, ctx):
    rel = "截图/主控机房监视器便签照片.jpg"
    lines = ["播控工作站  playadmin", "口令 %s" % ctx.PW["play"], "",
             "字幕机 ys-cg-01～03  cgadmin / Lb#Cg2018", "",
             "网闸管理口  %s" % ctx.DEVICES["gap"]["ip"], "串联单 rd_admin  %s" % ctx.PW["rundown"]]
    art = I.render_text(lines, fmt="jpg", size=26, fg=(25, 40, 110), bg=(255, 236, 140), width=640)
    _img(c, rel, art, "jpg",
         "11 月安全播出检查时在主控机房监视器边框上拍到的便签照片，写着播控、字幕机和串联单系统的账号口令",
         [P("credential", ctx.PW["play"], "便签 第2行", "播控工作站 playadmin 口令"),
          P("credential", "Lb#Cg2018", "便签 第4行", "字幕机 cgadmin 口令"),
          P("credential", ctx.PW["rundown"], "便签 第7行", "串联单系统 rd_admin 口令"),
          P("account", "cgadmin", "便签 第4行"), P("ip", ctx.DEVICES["gap"]["ip"], "便签 第6行")],
         ["plaintext_credential", "privileged_account_exposure", "password_reuse"], None)


def _table_host_fee(c, ctx):
    rel = "截图/晚会劳务费发放列表截图.png"
    rng = c.rng(rel)
    rows = [["单号", "收款人", "角色", "开户行", "账号", "金额（元）"]]
    pl = []
    roles = ["主持人", "伴舞领队", "合唱指挥", "乐手", "特邀嘉宾", "化妆师", "灯光助理", "场务", "导播助理",
             "音响师", "字幕员", "场记"]
    for k in range(12):
        n = ids.person_name(rng)
        card = ids.bank_card(rng, "622848")
        rows.append(["LW2026%05d" % (925 + k * 13), n, roles[k], "湖滨支行" if k % 2 else "广电路支行", card,
                     "%d.00" % (800 + rng.randrange(12000))])
        if k < 6:
            pl += [P("person", n, "截图 第%d行" % (k + 2)), P("bank_card", card, "截图 第%d行" % (k + 2))]
    art = I.table_screenshot(rows, title="财务共享平台 · 晚会劳务费批量发放", style="web", fmt="png",
                             footer="共 12 条  经办：沙玲")
    _img(c, rel, art, "png", "财务会计沙玲 10 月初发给节目制作部核对中秋晚会劳务费时截的发放列表，12 名演职人员的收款账号与金额",
         pl, ["bulk_pii_exposure"], "table")


def _scan_guest_ids(c, ctx):
    rel = "扫描件/晚会外请演员与嘉宾证件登记（扫描）.jpg"
    rng = c.rng(rel)
    lines = ["2026 泱声中秋晚会外请人员证件登记", ""]
    pl = []
    roles = ["独唱演员", "特邀嘉宾", "乐队领队", "舞蹈编导", "伴舞", "伴舞", "合唱", "合唱", "乐手", "乐手",
             "化妆师", "主持人"]
    for k, role in enumerate(roles):
        n = ids.person_name(rng)
        idc = ids.id_card(rng)
        mob = ids.mobile(rng)
        lines += ["%d. %s  %s  身份证 %s" % (k + 1, n, role, idc), "   手机 %s  入住 临湖宾馆" % mob]
        pl += [P("person", n, "扫描件"), P("id_card", idc, "扫描件"), P("phone", mob, "扫描件")]
    lines += ["", "登记人：桑语    9 月 23 日"]
    art = I.scanned_document(lines, rng, fmt="jpeg", seal="泱声传媒节目制作部", size=19)
    _img(c, rel, art, "jpg", "节目制作部桑语 9 月 23 日为 12 名外请演员和随行人员订酒店、办入场证时手写登记后扫描的表格，含身份证号",
         pl, ["bulk_pii_exposure"], "scan")
