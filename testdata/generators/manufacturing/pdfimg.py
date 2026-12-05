"""PDF（加密 / URI / Launch / 扫描件 / 横向表格）与图片（终端、聊天、表格、扫描、登录页、看板、便签）。"""
from __future__ import annotations

from fmtkit import ids
from fmtkit import images as I
from fmtkit.pdf import PdfBuilder

from . import refs
from ._util import MARK, P, dt


def build(c, ctx):
    _cast_contract(c, ctx)
    _assessment_summary(c, ctx)
    _dnc_guide(c, ctx)
    _first_article_scan(c, ctx)
    _remote_account_list(c, ctx)
    _terminal_plm(c, ctx)
    _chat_npi(c, ctx)
    _table_plc_vars(c, ctx)
    _scan_spindle_order(c, ctx)
    _login_vision(c, ctx)
    _dashboard_oee(c, ctx)
    _terminal_bastion_wms(c, ctx)
    _sticky_hmi(c, ctx)
    _table_wms_diff(c, ctx)
    _scan_vendor_ids(c, ctx)
    _terminal_ad_line(c, ctx)


# ---------------------------------------------------------------------------------------------- PDF
def _cast_contract(c, ctx):
    rel = refs.CAST_PDF
    rng = c.rng(rel)
    V = ctx.VENDOR["岱衡精密"]
    uscc_b, card = V["uscc"], V["account"]
    hy = ctx.person("霍玉婷")
    b = PdfBuilder()
    b.info(title="2026年度铸件采购框架合同", author=hy["name"], subject="铸件采购", keywords="框架合同;铸件;" + MARK,
           created=dt(1, 23, 15), Company=ctx.ORG["full"])
    b.heading("2026 年度铸件采购框架合同", 1)
    b.paragraph("合同编号：HJ-CG-2026-KJ-001")
    b.paragraph("甲方（需方）：%s，统一社会信用代码 %s，地址 %s。" % (ctx.ORG["full"], c.man.doc["organization"]["uscc"],
                                                   ctx.ORG["addr"]))
    b.paragraph("乙方（供方）：%s，统一社会信用代码 %s。" % (V["name"], uscc_b))
    b.heading("第一条 供货范围", 2)
    b.paragraph("乙方按甲方 PLM 发布的图纸与技术条件，供应 HJ-VMC、HJ-HMC 系列加工中心的床身、立柱、滑座、工作台等灰铸铁件，"
                "材质 HT300，铸件须经两次时效处理。新机型 HJ-VMC850 的三大件于 2026 年 6 月开模，10 月起批量供货。")
    b.table([["铸件", "适用机型", "年度预计量（件）", "单价（元/吨）"],
             ["床身", "HJ-VMC650 / 850", "260", "11,800"],
             ["立柱", "HJ-VMC650 / 850", "260", "12,300"],
             ["滑座", "HJ-VMC650 / 850", "260", "12,600"],
             ["床身（卧式）", "HJ-HMC500", "90", "12,100"],
             ["工作台", "HJ-HMC500", "90", "13,200"]], col_widths=[90, 120, 110, 110])
    b.heading("第二条 质量要求", 2)
    b.paragraph("铸件不得有影响强度和外观的砂眼、气孔、裂纹，导轨面硬度 HB190～240。每批随货提供材质报告、硬度检测记录和时效"
                "曲线，资料上传甲方 SRM 门户。首件须经甲方三坐标检测合格后方可批量浇铸。")
    b.page()
    b.heading("第三条 价格与结算", 2)
    b.paragraph("单价以每吨计，生铁价格月度波动超过 5%% 时双方协商调整。甲方收货检验合格后次月 20 日前付款，汇入乙方账户：户名 %s，"
                "开户行 溧川市城北支行，账号 %s。" % (V["name"], card))
    b.heading("第四条 技术资料保密", 2)
    b.paragraph("甲方通过 PLM 外发中心向乙方提供的图纸、三维模型属于甲方商业秘密，乙方仅可用于本合同产品的生产，不得复制给模具外协厂"
                "以外的任何第三方。合同终止后 30 日内乙方应删除全部电子资料并书面确认。")
    b.heading("第五条 联系人", 2)
    b.table([["", "姓名", "手机", "邮箱"],
             ["甲方", hy["name"], hy["mobile"], hy["email"]],
             ["乙方", V["contact"], V["mobile"], "lou.guohua@" + V["domain"]]], col_widths=[50, 80, 120, 200])
    b.paragraph("本合同有效期自 2026 年 1 月 1 日至 2026 年 12 月 31 日，一式四份，双方各执两份。")
    art = b.build(user_password=refs.CAST_PDF_PW, owner_password="Hj-Owner#Cast26", encryption="aes128",
                  permissions=["print"])
    c.add(rel, art, fmt="pdf", password=refs.CAST_PDF_PW,
          scenario="采购主管霍玉婷 1 月与岱衡精密签订的 2026 年度铸件采购框架合同电子版，含铸件单价，按公司要求加密后发给供应商",
          planted=[P("uscc", uscc_b, "第1页 乙方信息"), P("bank_card", card, "第2页 第三条"),
                   P("organization", V["name"], "第1页 乙方"), P("person", V["contact"], "第2页 联系人表"),
                   P("phone", V["mobile"], "第2页 联系人表"), P("phone", hy["mobile"], "第2页 联系人表"),
                   P("email", hy["email"], "第2页 联系人表")],
          risks=[], features=["password_required", "doc_properties"])


def _assessment_summary(c, ctx):
    rel = "信息管理部/2025年度信息系统等保测评报告摘要（MES、PLM、SRM）.pdf"
    S = ctx.SYS
    b = PdfBuilder()
    b.info(title="2025年度信息系统等级保护测评报告摘要", author="卓文彬", keywords="等保测评;" + MARK, created=dt(2, 9, 10))
    b.heading("2025 年度信息系统等级保护测评报告摘要", 1)
    b.paragraph("测评对象：MES 制造执行系统、PLM 产品数据管理系统、SRM 供应商协同门户，三者均定为第二级。测评时间 2025 年 12 月 "
                "1 日至 12 月 12 日，测评机构为溧川市网络安全测评中心。")
    b.heading("一、测评结论", 2)
    b.paragraph("MES 得分 81.2 分，PLM 得分 76.4 分，SRM 得分 72.9 分，结论均为“基本符合”。SRM 门户面向互联网开放，是本次扣分"
                "最多的系统。")
    b.heading("二、高风险问题", 2)
    b.table([["编号", "问题", "涉及资产", "整改要求"],
             ["G-01", "SRM 门户供应商账号使用统一初始口令，近一半账号从未修改", "%s（%s）" % (S["srm"]["host"], S["srm"]["wan"]),
              "强制首次登录修改"],
             ["G-02", "PLM 数据库服务账号同时用于文件库和备份，口令写在备份脚本中", "%s（%s）" % (S["plm"]["host"], S["plm"]["ip"]),
              "拆分账号，脚本改读凭据库"],
             ["G-03", "视觉检测工位软件仍使用出厂口令 %s" % S["vision"]["pw"], "%s（%s）" % (S["vision"]["host"],
                                                                         S["vision"]["ip"]), "验收前修改"],
             ["G-04", "MES 报工终端以共享账号自动登录", "L2-ST01～ST12", "按工位分配账号"]],
            col_widths=[40, 200, 130, 100], size=9)
    b.page()
    b.heading("三、中风险问题（节选）", 2)
    mids = ["SRM 门户登录页未启用验证码", "PLM 外发链接默认有效期 30 天过长", "MES 应用服务器开放 JMX 远程端口",
            "数采网关管理页面可从办公网直接访问", "堡垒机录像只保存 30 天", "工业防火墙策略处于学习模式",
            "供应商远程维保账号与人员未一一对应", "WMS 数据库备份文件未加密"]
    for k, m in enumerate(mids, 1):
        b.paragraph("Z-%02d  %s" % (k, m), size=10)
    b.heading("四、整改跟踪", 2)
    b.paragraph("整改由信息管理部谭思远（%s）统一跟踪，完成后向测评中心申请复测，测评报告全文见：" % ctx.person("谭思远")["email"])
    url = "https://assess.hengjun-equip.example/djcp/2025/HJ-MES-PLM-SRM"
    b.link(text=url, uri=url)
    art = b.build()
    c.add(rel, art, fmt="pdf",
          scenario="信息管理部部长卓文彬 2 月从测评机构报告整理的 MES、PLM、SRM 等保测评摘要，高风险表写出了视觉工位出厂口令",
          planted=[P("host", S["srm"]["host"], "第1页 G-01"), P("ip", S["srm"]["wan"], "第1页 G-01"),
                   P("host", S["plm"]["host"], "第1页 G-02"), P("ip", S["plm"]["ip"], "第1页 G-02"),
                   P("credential", S["vision"]["pw"], "第1页 G-03", "视觉检测软件出厂口令"),
                   P("url", url, "第2页 末尾链接"), P("email", ctx.person("谭思远")["email"], "第2页 四"),
                   P("person", "谭思远", "第2页 四")],
          risks=["plaintext_credential", "default_or_weak_password", "external_reference_honeytoken", "password_reuse"],
          features=["pdf_uri_action", "doc_properties"])


def _dnc_guide(c, ctx):
    rel = "机加车间/DNC程序传输与机床工控机病毒查杀操作指引.pdf"
    fq = ctx.ORG["ad_fqdn"]
    tool = r"\\fs01.%s\soft\dnc\LcDncSend_v3.2\send_batch.bat" % fq
    av = r"\\fs01.%s\soft\av\usb_scan_offline.exe" % fq
    D = ctx.SYS["dnc"]
    b = PdfBuilder()
    b.info(title="DNC程序传输与机床工控机病毒查杀操作指引", author="闵晓刚", keywords="DNC;病毒查杀;" + MARK,
           created=dt(7, 14, 15))
    b.heading("DNC 程序传输与机床工控机病毒查杀操作指引（2026 年 7 月）", 1)
    b.paragraph("适用范围：机加车间 23 台数控机床及 DNC 服务器 %s（%s）。本指引由数控程序员闵晓刚编写，戚永强审核。"
                % (D["host"], D["ip"]))
    b.heading("一、程序传输", 2)
    for k, s in enumerate(["加工程序在 CAM 工作站后处理后，先上传到 PLM 工艺文件库并走审签，未审签的程序不得下发。",
                           "在 DNC 服务器上按机床编号选择目标目录，传输工具会自动校验程序头里的机床型号。",
                           "大于 2 MB 的五轴程序使用 DNC 在线加工方式，不要整段下载到机床内存。"], 1):
        b.paragraph("%d. %s" % (k, s))
    b.paragraph("批量下发工具（双击运行，需在 DNC 服务器上打开本 PDF）：")
    b.launch(text=tool, path=tool, params="/machines:JJ-CNC01-23")
    b.paragraph("若工具提示登录，使用 %s 账号，口令向机加车间值班电话 0519-83712580 索取。" % D["admin"])
    b.heading("二、U 盘与病毒查杀", 2)
    b.paragraph("机床工控机原则上禁止插 U 盘。确需从外部拷入程序的，先在车间专用查杀电脑上运行离线查杀程序：")
    b.launch(text=av, path=av)
    b.paragraph("查杀日志自动保存到共享目录，信息管理部每周抽查。数控系统补丁兼容性请参考栎川数控知识库：")
    u = "https://kb.lichuan-cnc.example/dnc/compat-2026"
    b.link(text=u, uri=u)
    b.page()
    b.heading("附：机床与程序目录对应表", 2)
    b.table([["机床", "地址", "程序目录", "数控系统"]] +
            [["JJ-CNC%02d" % k, "192.168.71.%d" % (100 + k), "D:\\DNC\\JJ-CNC%02d" % k,
              "栎川 LC-8%d0" % (k % 3 + 2)] for k in range(1, 19)], col_widths=[70, 100, 140, 100])
    art = b.build()
    c.add(rel, art, fmt="pdf",
          scenario="机加车间数控程序员闵晓刚 7 月编写的 DNC 程序传输与病毒查杀指引 PDF，Launch 链接直接指向文件服务器上的批处理"
                   "和查杀程序",
          planted=[P("url", tool, "第1页 一、程序传输（Launch 动作）"), P("url", av, "第1页 二（Launch 动作）"),
                   P("url", u, "第1页 二 知识库链接"), P("ip", D["ip"], "第1页 适用范围"),
                   P("host", D["host"], "第1页 适用范围"), P("account", D["admin"], "第1页 一"),
                   P("phone", "0519-83712580", "第1页 一"), P("ip", "192.168.71.105", "第2页 对应表")],
          risks=["external_reference_honeytoken", "privileged_account_exposure"],
          features=["pdf_launch_action", "pdf_uri_action", "unc_path", "doc_properties"])


def _first_article_scan(c, ctx):
    rel = "质量部/HJ-VMC850首台整机首件检验记录（扫描件）.pdf"
    rng = c.rng(rel)
    lines = ["衡钧智能装备 整机首件检验记录", "编号：SJ-2026-1020-01    机型：HJ-VMC850    出厂编号：V850-26001", "",
             "检验项目：几何精度、定位精度、RTCP 精度、空运转",
             "X 轴定位精度 0.006 mm   合格", "Y 轴定位精度 0.005 mm   合格", "Z 轴定位精度 0.007 mm   合格",
             "A/C 轴 RTCP 球杆仪检测 0.011 mm   合格", "",
             "数控系统参数备份到 U 盘，系统维护口令 Lcnc@850（栎川默认）",
             "检验员：苗欣妍  手机 %s" % ctx.person("苗欣妍")["mobile"],
             "调试技师：嵇春燕  手机 %s" % ctx.person("嵇春燕")["mobile"]]
    scan = I.scanned_document(lines, rng, fmt="jpeg", title=None, seal="衡钧装备质量部")
    lines2 = ["整机首件检验记录（续）", "编号：SJ-2026-1020-01", "",
              "72 小时空运转：10 月 20 日 08:00 至 10 月 23 日 08:00，无报警",
              "试切件：叶轮 1 件、箱体 1 件，三坐标检测合格", "",
              "结论：首件合格，同意转入批量装配",
              "质量部审核：庞国庆    装配车间：申国栋    日期：2026-10-23"]
    scan2 = I.scanned_document(lines2, rng, fmt="jpeg", title=None)
    b = PdfBuilder(footer=False)
    b.info(title="HJ-VMC850首台整机首件检验记录（扫描件）", author="扫描仪 HJ-SCN-05", keywords="首件检验;扫描件;" + MARK,
           created=dt(10, 23, 16))
    b.image_page(scan.data, ocr_text=scan.meta["ocr_lines"])
    b.image_page(scan2.data, ocr_text=scan2.meta["ocr_lines"])
    art = b.build()
    c.add(rel, art, fmt="pdf", ocr_text=list(scan.meta["ocr_lines"]) + list(scan2.meta["ocr_lines"]),
          scenario="质量部 10 月 23 日扫描归档的 HJ-VMC850 首台整机首件检验纸质记录，检验员手写了数控系统维护口令",
          planted=[P("credential", "Lcnc@850", "扫描图片 第1页", "栎川数控系统维护口令（默认）"),
                   P("person", "苗欣妍", "扫描图片"), P("person", "嵇春燕", "扫描图片"), P("person", "庞国庆", "扫描图片"),
                   P("phone", ctx.person("苗欣妍")["mobile"], "扫描图片"),
                   P("phone", ctx.person("嵇春燕")["mobile"], "扫描图片")],
          risks=["plaintext_credential", "default_or_weak_password"],
          features=["image_only_pdf", "embedded_image_ocr", "doc_properties"], tags=["image:scan"])


def _remote_account_list(c, ctx):
    rel = "信息管理部/集成商远程维保VPN账号开通清单（2026年9月）.pdf"
    V = ctx.VENDOR
    b = PdfBuilder(landscape=True)
    b.info(title="集成商远程维保VPN账号开通清单", author="涂小川", keywords="VPN;远程维保;" + MARK, created=dt(9, 11, 16))
    b.heading("集成商远程维保 VPN 账号开通清单（L2 线 MES 切换专用，有效期至 2026-10-31）", 1)
    acc = [("jt_wujz", V["璟拓自动化"]["contact"], "璟拓自动化", V["璟拓自动化"]["mobile"], "192.168.71.20, 192.168.71.230"),
           ("sf_toux", V["朔方软件"]["contact"], "朔方软件", V["朔方软件"]["mobile"], "10.71.20.11-14"),
           ("cs_lanq", V["澈视智能"]["contact"], "澈视智能", V["澈视智能"]["mobile"], "192.168.71.131"),
           ("lc_keml", V["栎川数控"]["contact"], "栎川数控", V["栎川数控"]["mobile"], "192.168.71.96/27")]
    rows = [["VPN 账号", "初始口令", "姓名", "单位", "手机", "堡垒机授权范围"]]
    for a in acc:
        rows.append([a[0], ctx.PW["vpn"], a[1], a[2], a[3], a[4]])
    b.table(rows, col_widths=[90, 90, 60, 90, 100, 200], size=10)
    b.paragraph("说明：VPN 地址 %s（%s），登录后只能访问堡垒机 %s，所有操作经堡垒机录像。初始口令全部相同，首次登录不强制修改。"
                % (ctx.DEVICES["vpn"]["host"], ctx.DEVICES["vpn"]["ip"], ctx.SYS["bastion"]["host"]))
    b.paragraph("开通人：信息管理部 涂小川    审批：卓文彬")
    b.page()
    b.heading("授权范围说明", 2)
    for a in acc:
        b.paragraph("%s：%s，用于%s。" % (a[0], a[4], V[a[2]]["role"]))
    art = b.build()
    pl = [P("credential", ctx.PW["vpn"], "第1页 表格 初始口令列", "集成商远程维保 VPN 统一初始口令")]
    pl += [P("account", a[0], "第1页 表格") for a in acc] + [P("phone", a[3], "第1页 表格") for a in acc]
    pl += [P("person", a[1], "第1页 表格") for a in acc[:3]] + [P("cidr", "192.168.71.96/27", "第1页 表格"),
                                                                 P("host", ctx.DEVICES["vpn"]["host"], "第1页 说明"),
                                                                 P("host", ctx.SYS["bastion"]["host"], "第1页 说明")]
    c.add(rel, art, fmt="pdf",
          scenario="信息管理部涂小川 9 月 11 日为 L2 线 MES 切换给 4 家集成商开通远程维保 VPN 后导出的清单，账号统一初始口令",
          planted=pl, risks=["plaintext_credential", "default_or_weak_password", "password_reuse"],
          features=["doc_properties"])


# ---------------------------------------------------------------------------------------------- 图片
def _img(c, rel, art, fmt, scenario, planted, risks, kind=None, features=()):
    c.add(rel, art, fmt=fmt, scenario=scenario, planted=planted, risks=risks, features=list(features),
          tags=["image:" + kind] if kind else [])


def _terminal_plm(c, ctx):
    rel = "截图/PLM文件库服务账号连接排查.png"
    S = ctx.SYS["plm"]
    art = I.terminal_screenshot([
        ("PS C:\\Users\\fu.haoran>", "Test-NetConnection %s -Port 1433" % S["ip"],
         ["ComputerName     : %s" % S["ip"], "RemotePort       : 1433", "TcpTestSucceeded : True"]),
        ("PS C:\\Users\\fu.haoran>", "sqlcmd -S %s -U %s -P %s -d PLMDB -Q \"select count(*) from pdm_document\""
         % (S["ip"], S["admin"], S["pw"]), ["-----------", "     862417", "", "(1 行受影响)"]),
        ("PS C:\\Users\\fu.haoran>", "dir \\\\%s\\vault$ | find \"个文件\"" % S["host"], ["       18342 个文件 412,883,104,512 字节"]),
    ], title="Windows PowerShell - HJ-IT-PC017", theme="windows")
    _img(c, rel, art, "png",
         "信息管理部符浩然 8 月排查 PLM 检入变慢时截的命令行窗口，sqlcmd 参数里带着 PLM 服务账号口令",
         [P("credential", S["pw"], "截图 sqlcmd 命令行", "PLM 数据库服务账号 plm_svc 口令"),
          P("account", S["admin"], "截图"), P("ip", S["ip"], "截图"), P("host", S["host"], "截图 dir 命令")],
         ["plaintext_credential", "privileged_account_exposure", "password_reuse"], "terminal")


def _chat_npi(c, ctx):
    rel = "截图/HJ-VMC850导入小组群聊天记录.jpg"
    V = ctx.VENDOR["岱衡精密"]
    msgs = [("宓立辰", "2026-09-18 16:40", "量产导入方案发小组邮箱了，Word 打开口令 %s" % refs.NPI_DOCX_PW, False),
            ("翟志超", None, "收到，ST08A 工位节拍我周五前补上", False),
            ("霍玉婷", "2026-09-18 17:02", "岱衡的铸件框架合同 PDF 也在附件里，口令 %s，只给导入小组看" % refs.CAST_PDF_PW,
             False),
            ("申国栋", None, "首台下线定 10 月 20 日？装配车间要提前借人", False),
            ("霍玉婷", "2026-09-18 17:10", "床身首件 10 月 9 日到，岱衡娄工 %s" % V["mobile"], False),
            ("庞国庆", None, "首件检验计划我今晚发，三坐标程序苗欣妍在编", True)]
    art = I.chat_screenshot(msgs, title="HJ-VMC850 量产导入小组（9）", fmt="jpg")
    _img(c, rel, art, "jpg",
         "研发中心宓立辰和采购部霍玉婷 9 月 18 日在导入小组群里直接发了两个加密文件的打开口令，被组员截图转发",
         [P("credential", refs.NPI_DOCX_PW, "截图 第1条消息", "用于打开 " + refs.NPI_DOCX),
          P("credential", refs.CAST_PDF_PW, "截图 第3条消息", "用于打开 " + refs.CAST_PDF),
          P("phone", V["mobile"], "截图 第5条消息"), P("person", "宓立辰", "截图 昵称"), P("person", "霍玉婷", "截图 昵称")],
         ["plaintext_credential"], "chat")


def _table_plc_vars(c, ctx):
    rel = "截图/L1主控PLC变量表截图.bmp"
    S = ctx.SYS["plc"]
    rows = [["序号", "变量名", "地址", "类型", "注释"]]
    vs = [("ST01_Ready", "DB10.DBX0.0", "Bool", "上料工位就绪"), ("ST03_VisionOK", "DB10.DBX2.1", "Bool", "视觉检测合格"),
          ("ST03_VisionNG", "DB10.DBX2.2", "Bool", "视觉检测不合格"), ("ST05_TorqueDone", "DB10.DBX4.0", "Bool", "拧紧完成"),
          ("ST08A_TableClamp", "DB12.DBX0.3", "Bool", "转台夹紧到位"), ("Line_CycleTime", "DB20.DBD0", "Real", "线体节拍"),
          ("Line_OutCount", "DB20.DBD4", "DInt", "下线计数"), ("MES_SerialNo", "DB30.DBB0", "String[24]", "整机序列号"),
          ("Safety_DoorOK", "DB40.DBX0.0", "Bool", "安全门闭合"), ("Andon_Call", "DB40.DBX1.0", "Bool", "安灯呼叫")]
    for k, v in enumerate(vs):
        rows.append([k + 1] + list(v))
    rows.append(["", "", "", "", "项目口令 %s（%s %s）" % (S["pw"], S["host"], S["ip"])])
    art = I.table_screenshot(rows, title="PLC 编程软件 - 变量表 DB10/DB20", style="excel", filename="L1-MAIN-PLC.xlsx",
                             sheet_name="变量表", fmt="bmp", size=12)
    _img(c, rel, art, "bmp",
         "设备动力部阮俊杰 4 月 L1 线 PLC 升级后给 MES 项目组核对信号地址时截的变量表，末行备注写着项目口令",
         [P("credential", S["pw"], "截图 末行", "L1 主控 PLC 项目口令"), P("ip", S["ip"], "截图 末行"),
          P("host", S["host"], "截图 末行")],
         ["plaintext_credential", "password_reuse"], "table")


def _scan_spindle_order(c, ctx):
    rel = "扫描件/HJ-VMC650主轴单元更换维修工单.tif"
    rng = c.rng(rel)
    lines = ["衡钧装备 售后维修工单", "编号：SH-2026-0408-02", "",
             "客户：溧川瑞丰模具有限公司    机型：HJ-VMC650    出厂编号：V650-26021",
             "故障现象：主轴 8000 rpm 以上异响", "处理：更换主轴单元，重新做跑合与动平衡",
             "上门人员：应雪峰  电话 %s" % ctx.person("应雪峰")["mobile"],
             "质量跟踪：庞国庆  电话 %s" % ctx.person("庞国庆")["mobile"],
             "供应商代表：鸿屹传动 郏丽君  电话 %s" % ctx.VENDOR["鸿屹传动"]["mobile"], "",
             "客户机床远程诊断账号 lc_service（栎川远程诊断，客户签字同意开通）",
             "客户签字：__________    日期：2026 年 4 月 9 日"]
    I.set_tiff_compression("lzw")  # 无压缩 TIFF 会超过单文件 2 MB 上限
    try:
        art = I.scanned_document(lines, rng, fmt="tif", seal="衡钧装备售后服务部", footer="第 1 页 共 1 页", width=860)
    finally:
        I.set_tiff_compression("none")
    _img(c, rel, art, "tif",
         "售后服务 4 月为客户更换 HJ-VMC650 主轴单元（鸿屹传动供货）的纸质维修工单，扫描成 TIFF 归档到 8D 资料，票面有三人的手机号",
         [P("person", "应雪峰", "扫描件"), P("person", "郏丽君", "扫描件"),
          P("phone", ctx.person("应雪峰")["mobile"], "扫描件"), P("phone", ctx.person("庞国庆")["mobile"], "扫描件"),
          P("phone", ctx.VENDOR["鸿屹传动"]["mobile"], "扫描件"), P("account", "lc_service", "扫描件")],
         [], "scan")


def _login_vision(c, ctx):
    rel = "截图/ST03视觉检测软件登录页.gif"
    S = ctx.SYS["vision"]
    V = ctx.VENDOR["澈视智能"]
    art = I.login_screen("澈视 VisionMaster 检测平台", S["admin"], S["pw"], password_masked=False,
                         url="https://%s:8080/login" % S["ip"], fmt="gif", org=ctx.ORG["full"],
                         footer="技术支持：%s %s" % (V["contact"], V["mobile"]), dt=dt(6, 10, 14))
    _img(c, rel, art, "gif",
         "质量部苗欣妍 6 月专项检查时截的视觉检测软件登录页（设备自带自签证书，https 访问），浏览器自动填充了出厂口令并切换成明文显示",
         [P("credential", S["pw"], "截图 口令框（明文）", "视觉检测软件 admin 出厂口令"), P("ip", S["ip"], "截图 地址栏"),
          P("url", "https://%s:8080/login" % S["ip"], "截图 地址栏"), P("phone", V["mobile"], "截图 页脚")],
         ["default_or_weak_password", "plaintext_credential", "password_reuse"], None)


def _dashboard_oee(c, ctx):
    rel = "截图/设备联网平台车间OEE看板.webp"
    S = ctx.SYS
    panels = [{"title": "机加车间 OEE", "value": 68.2, "unit": "%", "series": [64, 66, 69, 70, 68], "status": "ok"},
              {"title": "L1 立加线节拍", "value": 41.5, "unit": "min/台", "series": [44, 43, 42, 41, 41.5]},
              {"title": "L2 卧加线节拍", "value": 66.0, "unit": "min/台", "series": [70, 69, 67, 66], "status": "warn"},
              {"title": "空压站能耗", "value": 1836, "unit": "kWh", "kind": "bar", "series": [1702, 1790, 1836]},
              {"title": "数采网关状态", "value": "在线", "status": "ok",
               "note": ["%s → %s" % (S["opcua"]["ip"], S["opcua"]["office_ip"]), "采集账号 %s" % S["opcua"]["admin"]]},
              {"title": "扭矩补传队列", "value": 318, "unit": "条", "status": "warn"}]
    art = I.dashboard_screenshot("溧川总装基地 设备联网与 OEE 看板", panels, fmt="webp",
                                 subtitle="%s · 车间大屏" % S["iot"]["host"], dt=dt(10, 15, 9, 40))
    _img(c, rel, art, "webp",
         "智能制造部牛振宇 10 月发到经营例会群的车间大屏看板截图，数采网关面板标出了双网卡地址和采集账号",
         [P("ip", S["opcua"]["ip"], "截图 数采网关面板"), P("ip", S["opcua"]["office_ip"], "截图 数采网关面板"),
          P("account", S["opcua"]["admin"], "截图 数采网关面板"), P("host", S["iot"]["host"], "截图 副标题")],
         [], None)


def _terminal_bastion_wms(c, ctx):
    rel = "截图/堡垒机会话-WMS库手工备份.png"
    W = ctx.SYS["wms"]
    art = I.terminal_screenshot([
        ("[opsadmin@bastion ~]$", "ssh %s@%s" % (W["admin"], W["ip"]), ["Last login: Tue Aug 18 21:03:44 2026 from 10.71.10.20"]),
        ("[wms_app@hj-wms-db01 ~]$", "mysqldump -h 127.0.0.1 -u %s -p'%s' --single-transaction wmsdb | gzip > "
         "/data/bak/wmsdb_0818.sql.gz" % (W["admin"], W["pw"]),
         ["mysqldump: [Warning] Using a password on the command line interface can be insecure."]),
        ("[wms_app@hj-wms-db01 ~]$", "ls -lh /data/bak | tail -2",
         ["-rw-r--r-- 1 wms_app wms_app 612M Aug 17 01:30 wmsdb_0817.sql.gz",
          "-rw-r--r-- 1 wms_app wms_app 618M Aug 18 21:06 wmsdb_0818.sql.gz"]),
    ], title="%s - 会话 #8826" % ctx.SYS["bastion"]["host"], theme="linux")
    _img(c, rel, art, "png",
         "8 月 18 日 WMS 盘点前，数据库管理员宁佳慧在堡垒机会话里手工备份 WMS 库时的截图，命令行带着数据库口令",
         [P("credential", W["pw"], "截图 mysqldump 命令行", "WMS 数据库 wms_app 口令"), P("account", W["admin"], "截图"),
          P("ip", W["ip"], "截图"), P("host", ctx.SYS["bastion"]["host"], "截图 标题栏")],
         ["plaintext_credential", "privileged_account_exposure", "password_reuse"], "terminal")


def _sticky_hmi(c, ctx):
    rel = "截图/L2线HMI屏边便签照片.jpg"
    S = ctx.SYS
    lines = ["L2-HMI 工程师级  Engineer / %s" % ctx.PW["hmi"], "", "环网交换机 %s" % ctx.DEVICES["line_sw"]["ip"],
             "admin / %s" % ctx.PW["net"], "", "工程师站 HJ-ES-L1", "%s / %s" % (S["scada"]["admin"], S["scada"]["pw"])]
    # 用 Scene 拼一张“手机随手拍”的便签照片：控制柜桌面 + 便签纸投影 + 纸胶带 + 轻微倾斜 + 噪点。
    W, H = 960, 620
    desk = (98, 90, 80)
    sc = I.Scene(W, H, desk)
    sc.noise(7, 9000, 68, 122)
    nx, ny, nw, nh = 120, 78, 640, 430
    sc.rect(nx + 16, ny + 18, nw, nh, (24, 20, 16, 110))            # 便签投影
    sc.rect(nx, ny, nw, nh, (252, 238, 150))                        # 便签纸
    sc.rect(nx + nw // 2 - 72, ny - 14, 144, 36, (214, 218, 226, 190))  # 纸胶带
    y = ny + 66
    for ln in lines:
        if ln:
            sc.text(nx + 34, y, ln, font=I.FONT_YAHEI, size=25, color=(30, 46, 122), h=38, w=nw - 58)
            sc.ocr(ln)
        y += 50
    sc.text(nx + nw - 236, ny + nh - 44, MARK, font=I.FONT_YAHEI, size=15, color=(150, 70, 40), h=24, w=218)
    sc.ocr(MARK)
    sc.rotate(-2.4, desk)
    sc.noise(11, 6000, 84, 148)                                     # 相机噪点
    art = I.render_scene(sc, fmt="jpg", quality=88)
    _img(c, rel, art, "jpg",
         "工控安全专项检查组 6 月在 L2 线线头总控 HMI 屏边拍到的便签照片，写着 HMI、环网交换机和工程师站口令",
         [P("credential", ctx.PW["hmi"], "便签 第1行", "L2 线 HMI 工程师级口令"),
          P("credential", ctx.PW["net"], "便签 第4行", "产线环网交换机 admin 口令"),
          P("credential", S["scada"]["pw"], "便签 第7行", "工程师站 / SCADA 本地管理员口令"),
          P("ip", ctx.DEVICES["line_sw"]["ip"], "便签 第3行"), P("account", S["scada"]["admin"], "便签 第7行")],
         ["plaintext_credential", "privileged_account_exposure", "password_reuse", "default_or_weak_password"], None)


def _table_wms_diff(c, ctx):
    rel = "截图/WMS入库差异清单截图.png"
    rng = c.rng(rel)
    rows = [["入库单", "物料", "供应商", "送货人", "送货人手机", "差异"]]
    pl = []
    # 物料与供应商品类一致（finding manufacturing-19）：岱衡=铸件、鸿屹=丝杠/导轨/主轴、溧川恒钣金=钣金/电缆桥架
    mats = [("床身铸件", "岱衡精密"), ("立柱铸件", "岱衡精密"), ("主轴箱体铸件", "岱衡精密"),
            ("滑座铸件", "岱衡精密"), ("滚珠丝杠 X", "鸿屹传动"), ("直线导轨 Y", "鸿屹传动"),
            ("电主轴单元", "鸿屹传动"), ("直线导轨 Z", "鸿屹传动"),
            ("钣金外罩", "溧川恒钣金"), ("电缆桥架", "溧川恒钣金"), ("控制柜钣金门", "溧川恒钣金"),
            ("线槽盖板", "溧川恒钣金")]
    for k, (mat, sup) in enumerate(mats):
        n = ids.person_name(rng)
        mob = ids.mobile(rng)
        rows.append(["RK2026%05d" % (8800 + k * 13), mat, sup, n, mob,
                     "少 %d 件" % (1 + k % 3) if k % 2 else "条码不符"])
        pl += [P("person", n, "截图 第%d行" % (k + 2)), P("phone", mob, "截图 第%d行" % (k + 2))]
    art = I.table_screenshot(rows, title="WMS · 收货差异待处理", style="web", fmt="png", footer="共 12 条  当前用户：濮凯")
    _img(c, rel, art, "png", "采购员濮凯 8 月发给仓库说明收货差异时截的 WMS 页面，12 行送货人姓名和手机号全部标注",
         pl, ["bulk_pii_exposure"], "table")


def _scan_vendor_ids(c, ctx):
    rel = "扫描件/集成商驻场调试人员身份证登记（扫描）.jpg"
    rng = c.rng(rel)
    lines = ["衡钧装备 外来驻场人员登记表（2026 年 9 月 L2 线切换）", ""]
    pl = []
    roster = []
    for v, extra in (("璟拓自动化", 2), ("朔方软件", 2), ("澈视智能", 1), ("栎川数控", 1)):
        V = ctx.VENDOR[v]
        roster.append((V["contact"], v, V["mobile"]))
        for _ in range(extra):
            roster.append((ids.person_name(rng), v, ids.mobile(rng)))
    for k, (name, v, mob) in enumerate(roster):
        idc = ids.id_card(rng)
        lines += ["%d. %s  %s  身份证 %s" % (k + 1, name, v, idc), "   手机 %s" % mob]
        pl += [P("person", name, "扫描件"), P("id_card", idc, "扫描件"), P("phone", mob, "扫描件")]
    lines += ["", "登记人：寿立伟    门禁卡有效期至 2026-10-31"]
    art = I.scanned_document(lines, rng, fmt="jpeg", seal="衡钧装备人力行政部", size=19)
    _img(c, rel, art, "jpg", "人力行政部寿立伟 9 月为 10 名集成商驻场工程师办理门禁卡时手写登记后扫描的表格，"
         "10 人身份证号与手机号全部标注",
         pl, ["bulk_pii_exposure"], "scan")


def _terminal_ad_line(c, ctx):
    rel = "截图/域控PowerShell批量创建产线报工账号.png"
    art = I.terminal_screenshot([
        ("PS C:\\Windows\\system32>", "$pw = ConvertTo-SecureString 'Hjline@2026' -AsPlainText -Force", []),
        ("PS C:\\Windows\\system32>", "1..12 | % { New-ADUser -Name ('l2-st{0:D2}' -f $_) -AccountPassword $pw "
         "-UserPrincipalName ('l2-st{0:D2}@corp.hengjun-equip.example' -f $_) -Enabled $true -PassThru }",
         ["Name : l2-st01   UserPrincipalName : l2-st01@corp.hengjun-equip.example", "..."]),
        ("PS C:\\Windows\\system32>", "Get-ADUser -Filter 'Name -like \"l2-st*\"' | Measure-Object",
         ["", "Count    : 12", "Average  :", "Sum      :"]),
    ], title="管理员: Windows PowerShell - ad01", theme="windows")
    _img(c, rel, art, "png",
         "信息管理部涂小川 9 月为 L2 线 12 个报工终端批量建域账号时截的 PowerShell 窗口，统一初始口令写在命令里",
         [P("credential", "Hjline@2026", "截图 第1条命令", "L2 线报工终端域账号统一初始口令"),
          P("account", "l2-st01", "截图 第2条命令输出"), P("domain", "corp.hengjun-equip.example", "截图 UPN 后缀")],
         ["plaintext_credential", "default_or_weak_password"], "terminal")
