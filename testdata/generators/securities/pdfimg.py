"""PDF 与图片：三方存管协议（加密）、演练评估摘要、报盘证书更新指引、尽调访谈扫描件、程序化交易报告登记表，
以及终端、聊天、表格、扫描件、登录页、监控大屏等截图。"""
from __future__ import annotations

import datetime as _dt

from fmtkit import ids
from fmtkit import images as I
from fmtkit.pdf import PdfBuilder

from ._util import BANK_PDF, BANK_PDF_PW, DRILL_DOCX, DRILL_DOCX_PW, MARK, P, dt


def build(c, ctx):
    _bank_agreement(c, ctx)
    _drill_summary(c, ctx)
    _cert_guide(c, ctx)
    _dd_interview_scan(c, ctx)
    _algo_register(c, ctx)
    _term_jzjy_sqlplus(c, ctx)
    _term_mcast(c, ctx)
    _chat_cutover(c, ctx)
    _chat_quant(c, ctx)
    _table_bp_units(c, ctx)
    _table_web_margin(c, ctx)
    _scan_tif_open(c, ctx)
    _scan_jpg_kvm(c, ctx)
    _login_otc(c, ctx)
    _dashboard_trade(c, ctx)
    _sticky_bastion(c, ctx)


# ---------------------------------------------------------------------- PDF
def _bank_agreement(c, ctx):
    rng = c.rng(BANK_PDF)
    bank = ctx.BANKS[0]
    bank_uscc = ids.uscc(rng)
    settle = ids.bank_card(rng, "622848")
    own_uscc = c.man.doc["organization"]["uscc"]
    pc = ctx.person("祁海")
    bc_name = "伍嘉言"
    bc_mob = ids.mobile(rng)
    b = PdfBuilder()
    b.info(title="客户交易结算资金第三方存管业务合作协议", author="冉嘉禾", subject="三方存管", keywords="三方存管;协议;" + MARK,
           created=dt(3, 18, 15), Company=ctx.ORG["full"])
    b.heading("客户交易结算资金第三方存管业务合作协议", 1)
    b.paragraph("协议编号：CGZQ-CG-LCB-2026-01")
    b.paragraph("甲方（证券公司）：%s，统一社会信用代码 %s，住所 %s。" % (ctx.ORG["full"], own_uscc, ctx.ORG["addr"]))
    b.paragraph("乙方（存管银行）：%s股份有限公司，统一社会信用代码 %s，联系人 %s，手机 %s。"
                % (bank["name"], bank_uscc, bc_name, bc_mob))
    b.heading("第一条 存管范围", 2)
    b.paragraph("甲方经纪业务客户的交易结算资金由乙方实行第三方存管。客户在乙方开立的个人结算账户与甲方资金账号一一对应，"
                "银证转账在每个交易日 9:00 至 16:00 进行，期权与两融客户的资金账号同样纳入存管范围。")
    b.heading("第二条 技术接口", 2)
    b.table([["项目", "甲方", "乙方"],
             ["前置机", "%s（%s）" % (ctx.SYS["cg"]["host"], ctx.SYS["cg"]["ip"]), "%s 存管前置 %s" % (bank["name"], bank["front"])],
             ["专线", "存管银行专线 %s" % ctx.NET["bank_line"], "双运营商 MSTP 2M ×2"],
             ["报文", "银证通 V3 定长报文，GBK 编码", "同左"],
             ["对账", "日终 17:30 前推送明细对账文件", "次日 8:00 前回传差错文件"]], col_widths=[80, 200, 200])
    b.paragraph("接口联调期间，乙方存管前置使用的甲方前置机登录账号为 %s，口令由甲方信息技术部另行书面提供。"
                % ctx.SYS["cg"]["admin"])
    b.page()
    b.heading("第三条 资金划转与清算", 2)
    b.paragraph("甲方在乙方开立存管汇总账户和自有资金专用账户，日终清算后通过汇总账户与登记结算机构完成交收。"
                "甲方存管汇总账户账号 %s，开户行 %s澄州滨湖支行。" % (settle, bank["name"]))
    b.heading("第四条 应急与保密", 2)
    b.paragraph("任一方前置机故障时，双方按《银证转账应急处置预案》切换到临江同城灾备前置；"
                "双方对在合作中知悉的客户身份信息、账户信息负有保密义务，协议终止后仍持续有效。")
    b.heading("第五条 联系人", 2)
    b.table([["", "姓名", "部门", "手机", "邮箱"],
             ["甲方", pc["name"], pc["dept"], pc["mobile"], pc["email"]],
             ["乙方", bc_name, "托管与存管业务部", bc_mob, "wu.jiayan@lcb-bank.example"]], col_widths=[40, 60, 100, 100, 180])
    art = b.build(user_password=BANK_PDF_PW, owner_password="CgOwner#Lcb2026", encryption="aes128", permissions=["print"])
    c.add(BANK_PDF, art, fmt="pdf", password=BANK_PDF_PW,
          scenario="清算托管部 3 月与澜川商业银行续签的三方存管业务合作协议电子版，按外发要求设置了打开口令",
          planted=[P("uscc", bank_uscc, "第1页 乙方信息"), P("uscc", own_uscc, "第1页 甲方信息"),
                   P("bank_card", settle, "第2页 第三条"), P("organization", bank["name"], "第1页 乙方"),
                   P("person", bc_name, "第2页 联系人表"), P("phone", bc_mob, "第2页 联系人表"),
                   P("email", "wu.jiayan@lcb-bank.example", "第2页 联系人表"), P("email", pc["email"], "第2页 联系人表"),
                   P("ip", bank["front"], "第1页 第二条"), P("cidr", ctx.NET["bank_line"], "第1页 第二条"),
                   P("account", ctx.SYS["cg"]["admin"], "第1页 第二条"), P("department", pc["dept"], "第2页 联系人表")],
          risks=[], features=["password_required", "doc_properties"])


def _drill_summary(c, ctx):
    rel = "应急演练/2026年6月同城灾备切换演练评估摘要.pdf"
    S = ctx.SYS
    b = PdfBuilder()
    b.info(title="同城灾备切换演练评估摘要", author="司马蕾", keywords="灾备;演练;" + MARK, created=dt(6, 20, 16),
           Company=ctx.ORG["full"])
    b.heading("2026 年 6 月 13 日同城灾备切换演练评估摘要", 1)
    b.paragraph("演练范围：集中交易、融资融券、报盘网关、行情系统、三方存管前置五个系统由鹭湾主数据中心切换至临江同城灾备中心"
                "（%s），并在灾备环境完成一轮全业务模拟交易后回切。" % ctx.NET["dr"])
    b.table([["指标", "目标", "实际", "结论"],
             ["集中交易 RTO（首笔委托成交回报）", "≤ 60 分钟", "41 分钟", "达标"],
             ["集中交易 RPO", "0", "0（Data Guard 最大保护模式）", "达标"],
             ["灾备库激活（Data Guard 角色切换）", "≤ 15 分钟", "7 分钟", "达标"],
             ["灾备报盘网关交易单元绑定", "≤ 30 分钟", "19 分钟", "达标"],
             ["行情组播恢复", "≤ 3 分钟", "2 分 40 秒", "达标"],
             ["存管前置切换", "≤ 15 分钟", "11 分钟", "达标"]], col_widths=[150, 90, 160, 60])
    b.heading("发现的问题", 2)
    b.paragraph("1. 报盘网关在灾备侧的交易单元证书仍是 2025 年版本（比主中心早 14 天到期），导致南湾所两个交易单元"
                "首次登录被拒，现场重新导入证书后恢复；证书已于 6 月 18 日更新，整改项 DR-01 要求将其纳入证书到期台账。")
    b.paragraph("2. 演练脚本里集中交易库切换命令以明文写着 sys 口令，脚本已上传到运维知识库，需要改为从口令库读取。")
    b.paragraph("3. 灾备侧行情网关默认账号 %s 的口令与主中心一致（%s），不符合主备分离的要求。" % (S["hq"]["admin"], S["hq"]["pw"]))
    b.page()
    b.heading("整改计划", 2)
    b.table([["编号", "整改项", "责任人", "完成时限"],
             ["DR-01", "灾备侧报盘证书纳入证书到期台账", "庞朗", "2026-07-15"],
             ["DR-02", "演练脚本口令改为口令库取值", "闻晓舟", "2026-07-31"],
             ["DR-03", "行情网关主备口令分离", "聂一鸣", "2026-08-15"]], col_widths=[50, 220, 60, 80])
    u = "https://wiki.chengguan-sec.example/dr/2026-0613/review"
    b.paragraph("详细评估报告（加密 Word 版）放在应急演练目录，完整过程记录见运维知识库：")
    b.link(text=u, uri=u)
    art = b.build()
    c.add(rel, art, fmt="pdf",
          scenario="科技风险岗司马蕾在 6 月 13 日同城灾备演练后一周发出的评估摘要 PDF，问题清单里直接写出了行情网关口令",
          planted=[P("credential", S["hq"]["pw"], "第1页 发现的问题 3", "行情网关 hqadmin 口令"),
                   P("account", S["hq"]["admin"], "第1页 发现的问题 3"), P("url", u, "第2页 链接（URI 动作）"),
                   P("cidr", ctx.NET["dr"], "第1页 演练范围"), P("person", "司马蕾", "文档属性 作者"),
                   P("person", "庞朗", "第2页 整改计划"), P("domain", "wiki.chengguan-sec.example", "第2页 链接")],
          risks=["plaintext_credential", "external_reference_honeytoken", "password_reuse"],
          features=["pdf_uri_action", "doc_properties"])


def _cert_guide(c, ctx):
    rel = "运维手册/报盘交易单元数字证书年度更新操作指引.pdf"
    share = r"\\fs01.corp.chengguan-sec.example\it\bp-cert\2026\import_unit_cert.cmd"
    tool = r"\\fs01.corp.chengguan-sec.example\it\bp-cert\tools\certmgr_dgse.exe"
    S = ctx.SYS["bp"]
    b = PdfBuilder()
    b.info(title="报盘交易单元数字证书年度更新操作指引", author="庞朗", keywords="报盘;证书;" + MARK, created=dt(9, 22, 10))
    b.heading("报盘交易单元数字证书年度更新操作指引（2026 版）", 1)
    b.paragraph("适用对象：报盘网关 bp-gw01/bp-gw02 以及托管机房 bp-dg01～04、bp-nw01～02 六台报盘机。"
                "交易所每年 11 月底前要求会员更新交易单元证书，过期后报盘机无法登录交易网关。")
    b.heading("一、申请", 2)
    b.paragraph("1. 在交易所会员服务平台提交证书更新申请，交易单元 0D0217、0D0218、NW3301、NW3302 各一份。")
    b.paragraph("2. 下载的新证书统一放到共享目录，文件名按 交易单元号_年份.p12 命名，证书口令写在申请回执里。")
    b.heading("二、导入", 2)
    b.paragraph("在运维跳板机上打开本 PDF，点击下面的链接运行导入脚本，脚本会依次登录六台报盘机：")
    b.launch(text=share, path=share, params="/units:all")
    b.paragraph("证书管理工具：")
    b.launch(text=tool, path=tool)
    b.paragraph("脚本使用报盘网关管理账号 %s 登录，若提示认证失败，请联系值班电话 0573-66180235。" % S["admin"])
    b.page()
    b.heading("三、验证", 2)
    b.paragraph("导入完成后在报盘网关管理页确认每个交易单元的证书序列号与有效期，测试报单使用交易所仿真环境，不得在生产报单。")
    u = "https://wiki.chengguan-sec.example/trade/bp/cert-renew-checklist"
    b.link(text=u, uri=u)
    b.table([["交易单元", "交易所", "报盘机", "到期日"],
             ["0D0217", "东港所", "bp-dg01 / bp-dg02", "2026-11-30"], ["0D0218", "东港所", "bp-dg03 / bp-dg04", "2026-11-30"],
             ["NW3301", "南湾所", "bp-nw01", "2026-12-05"], ["NW3302", "南湾所", "bp-nw02", "2026-12-05"]],
            col_widths=[80, 70, 140, 90])
    art = b.build()
    c.add(rel, art, fmt="pdf",
          scenario="报盘工程师庞朗 9 月为年底交易单元证书更新写的操作指引，Launch 链接直接运行文件服务器上的导入脚本",
          planted=[P("url", share, "第1页 二、导入（Launch 动作）"), P("url", tool, "第1页 Launch 动作"),
                   P("url", u, "第2页 三、验证"), P("account", S["admin"], "第1页 二、导入"),
                   P("phone", "0573-66180235", "第1页 二、导入"), P("host", "bp-gw01", "第1页 适用对象")],
          risks=["external_reference_honeytoken", "privileged_account_exposure"],
          features=["pdf_launch_action", "pdf_uri_action", "unc_path", "doc_properties"])


def _dd_interview_scan(c, ctx):
    rel = "投资银行/鹭岭新材IPO尽调访谈记录（扫描件）.pdf"
    rng = c.rng(rel)
    ceo = "邴文涛"
    cfo = "单于静"
    ceo_id = ids.id_card(rng, birth=_dt.date(1968, 7, 25))
    cfo_mob = ids.mobile(rng)
    lines = ["鹭岭新材料股份有限公司 首次公开发行尽职调查访谈记录", "底稿编号：IB-LLXC-2026-FT-014", "",
             "访谈时间：2026 年 8 月 6 日 14:00-16:20    地点：公司三楼会议室",
             "访谈对象：%s（董事长，身份证 %s）" % (ceo, ceo_id),
             "访谈人：卢景川  宓晨曦    记录人：仲孙航", "",
             "问：报告期内前五大客户集中度上升的原因？",
             "答：主要是新能源电池隔膜客户订单增加，第一大客户占比 31%。",
             "问：2025 年第四季度收入确认是否存在跨期？",
             "答：12 月发出商品 4,200 万元，按签收单确认，财务总监可补充。",
             "问：公司与关联方之间的资金往来和担保情况？",
             "答：报告期内无关联方资金占用；为参股公司澄州锂膜提供的一笔 800 万元担保已在 2026 年 5 月解除，"
             "解除文件见律师工作底稿。",
             "问：是否存在重大未决诉讼、仲裁或行政处罚？",
             "答：无。2024 年 11 月一期环保处罚（金额 8 万元）已整改完毕并缴纳罚款，主管部门已出具无重大违法证明。",
             "问：募投项目的审批进展与产能消化安排？",
             "答：年产 4 亿平方米湿法隔膜技改项目已在澄州市发改委备案，环评批复预计 9 月取得；现有客户订单能覆盖"
             "投产后新增产能的 70%，剩余部分已有两家海外客户在洽谈。"]
    lines2 = ["访谈记录（续页，记录人补记）", "",
              "财务总监 %s 补充：签收单原件在财务部，扫描件已上传底稿系统。" % cfo,
              "财务总监手机：%s" % cfo_mob,
              "底稿系统上传账号 ibwp_sa，口令 %s（项目组共用）" % ctx.SYS["dg"]["pw"], "",
              "受访人签字：%s    访谈人签字：卢景川 宓晨曦" % ceo, "日期：2026.8.6"]
    s1 = I.scanned_document(lines, rng, fmt="jpeg", title=None, seal="澄观证券投资银行总部")
    s2 = I.scanned_document(lines2, rng, fmt="jpeg", title=None)
    b = PdfBuilder(footer=False)
    b.info(title="IPO尽调访谈记录（扫描件）", author="扫描仪 CG-IB-SCN01", keywords="尽调;底稿;" + MARK, created=dt(8, 7, 9))
    b.image_page(s1.data, ocr_text=s1.meta["ocr_lines"])
    b.image_page(s2.data, ocr_text=s2.meta["ocr_lines"])
    art = b.build()
    c.add(rel, art, fmt="pdf", ocr_text=list(s1.meta["ocr_lines"]) + list(s2.meta["ocr_lines"]),
          scenario="投行项目组 8 月 6 日现场访谈鹭岭新材董事长后扫描归档的纸质访谈记录（三问以上尽调问答），"
                   "续页由记录人补记了底稿系统共用口令",
          planted=[P("credential", ctx.SYS["dg"]["pw"], "扫描第2页", "投行底稿系统 ibwp_sa 口令"),
                   P("account", "ibwp_sa", "扫描第2页"), P("id_card", ceo_id, "扫描第1页"), P("person", ceo, "扫描第1页"),
                   P("person", cfo, "扫描第2页"), P("phone", cfo_mob, "扫描第2页"), P("person", "宓晨曦", "扫描第1页")],
          risks=["plaintext_credential", "password_reuse", "privileged_account_exposure"],
          features=["image_only_pdf", "embedded_image_ocr", "doc_properties"], tags=["image:scan"])


def _algo_register(c, ctx):
    rel = "合规法务/程序化交易报告登记表（2026年三季度）.pdf"
    rng = c.rng(rel)
    b = PdfBuilder(landscape=True)
    b.info(title="程序化交易报告登记表", author="郜子墨", keywords="程序化交易;报告;" + MARK, created=dt(10, 9, 15))
    b.heading("程序化交易投资者报告信息登记表（2026 年三季度汇总）", 1)
    rows = [["客户", "资金账号", "统一社会信用代码", "联系人", "手机", "交易终端出口 IP", "最高申报速率（笔/秒）", "策略类型"]]
    pl = []
    for k, cl in enumerate(ctx.QUANT_CLIENTS):
        rows.append([cl["name"], cl["fund_acct"], cl["uscc"], cl["contact"], cl["mobile"],
                     "、".join(cl["egress"]), str(cl["rps"]), cl["strategy"]])
        pl += [P("uscc", cl["uscc"], "第1页 表格 第%d行" % (k + 2)), P("organization", cl["name"], "第1页 表格"),
               P("person", cl["contact"], "第1页 表格"), P("phone", cl["mobile"], "第1页 表格"),
               P("ip", cl["egress"][0], "第1页 表格")]
    b.table(rows, col_widths=[150, 90, 130, 60, 90, 100, 90, 80], size=9)
    b.paragraph("说明：以上信息按交易所程序化交易报告要求，由机构业务部客户经理收集、合规法务部复核后报送；"
                "客户信息与机构业务部 API 接入审批单、开户资料保持一致。")
    b.page()
    b.heading("报送记录", 2)
    b.table([["报送日期", "报送人", "复核人", "回执编号"],
             ["2026-07-08", "郜子墨", "温若岚", "DGSE-PT-2026-0731"], ["2026-10-09", "郜子墨", "温若岚", "DGSE-PT-2026-1192"]],
            col_widths=[100, 80, 80, 160])
    art = b.build()
    c.add(rel, art, fmt="pdf",
          scenario="合规专员郜子墨 10 月汇总的三季度程序化交易报告登记表，含量化客户信用代码、联系人手机与交易出口地址",
          planted=pl + [P("person", "郜子墨", "第2页 报送记录")],
          risks=[], features=["doc_properties"])


# ---------------------------------------------------------------------- 图片
def _img(c, rel, art, fmt, scenario, planted, risks, kind=None, features=()):
    c.add(rel, art, fmt=fmt, scenario=scenario, planted=planted, risks=risks, features=list(features),
          tags=["image:" + kind] if kind else [])


def _term_jzjy_sqlplus(c, ctx):
    rel = "截图/集中交易库切换前数据比对（sqlplus）.png"
    S = ctx.SYS["jzjy"]
    art = I.terminal_screenshot([
        ("[oracle@jzjy-db01 ~]$", "sqlplus %s/%s@JZJYDB" % (S["admin"], S["pw"]),
         ["SQL*Plus: Release 19.0.0.0.0 - Production", "Connected to: Oracle Database 19c Enterprise Edition"]),
        ("SQL>", "select count(*) from khzjzh where zt='0';", ["  COUNT(*)", "----------", "   1286543"]),
        ("SQL>", "select sum(zzc) from khzjzh;", ["     SUM(ZZC)", "-------------", " 482617730192.36"]),
        ("SQL>", "exit", ["Disconnected from Oracle Database 19c"]),
    ], title="oracle@jzjy-db01: ~", fmt="png", theme="linux")
    _img(c, rel, art, "png",
         "闻晓舟 10 月 16 日切换前夜做新旧柜台资金总额比对时的终端截图，sqlplus 命令行里带着应用账号口令",
         [P("credential", S["pw"], "截图 第1行命令", "集中交易库 jzjy_app 口令"), P("account", S["admin"], "截图 第1行命令"),
          P("connection_string", "%s/%s@JZJYDB" % (S["admin"], S["pw"]), "截图 第1行命令"), P("host", S["host"], "截图 标题栏")],
         ["plaintext_credential", "password_reuse"], "terminal")


def _term_mcast(c, ctx):
    rel = "截图/行情组播收包排查.png"
    rows = []
    for m in ctx.MCAST[:4]:
        rows.append("%-12s %s:%d  pkts=%d  gap=0" % (m["ch"], m["group"], m["port"], 180000 + m["port"] * 3))
    art = I.terminal_screenshot([
        ("[hqadmin@hq-gw01 ~]$", "ip maddr show dev ens2f0 | grep 239.51",
         ["    inet  239.51.1.11", "    inet  239.51.1.21", "    inet  239.51.2.11", "    inet  239.51.2.21"]),
        ("[hqadmin@hq-gw01 ~]$", "./mcast_stat --iface ens2f0 --secs 10", rows),
        ("[hqadmin@hq-gw01 ~]$", "cat /etc/hq/feed.ini | grep -i pass", ["upstream_pass=%s" % ctx.PW["hq"]]),
    ], title="hqadmin@hq-gw01", fmt="png", theme="linux")
    _img(c, rel, art, "png",
         "行情组聂一鸣排查 L2 逐笔丢包时截的终端，最后一条命令把行情源上游口令也打了出来",
         [P("credential", ctx.PW["hq"], "截图 最后一行", "行情网关上游订阅口令"), P("ip", "239.51.2.11", "截图 组播地址"),
          P("account", "hqadmin", "截图 提示符"), P("host", "hq-gw01", "截图 提示符")],
         ["plaintext_credential", "password_reuse"], "terminal")


def _chat_cutover(c, ctx):
    rel = "截图/切换指挥部群聊（10月17日）.jpg"
    msgs = [("岳峻", "21:02", "第二轮切换演练报告加密了，口令：%s，用于打开演练报告 Word" % DRILL_DOCX_PW, False),
            ("冉嘉禾", "21:05", "存管协议 PDF 口令 %s，银行那边只认这个版本" % BANK_PDF_PW, False),
            ("程立衡", "21:06", "收到。明早 7 点前各组确认回切预案。", True),
            ("庞朗", "21:10", "报盘机 bp-dg03 证书已导入，0D0218 登录正常", False),
            ("闻晓舟", "21:14", "资金总额比对一致，差 0.00", False)]
    art = I.chat_screenshot(msgs, title="新一代集中交易切换指挥部（26）", fmt="jpg")
    _img(c, rel, art, "jpg",
         "程立衡 10 月 17 日晚截的切换指挥部群聊，同事在群里直接发了加密演练报告和存管协议的打开口令",
         [P("credential", DRILL_DOCX_PW, "截图 第1条消息", "用于打开 " + DRILL_DOCX),
          P("credential", BANK_PDF_PW, "截图 第2条消息", "用于打开 " + BANK_PDF),
          P("person", "岳峻", "截图 发言人"), P("person", "冉嘉禾", "截图 发言人"), P("host", "bp-dg03", "截图 第4条消息")],
         ["plaintext_credential"], "chat")


def _chat_quant(c, ctx):
    rel = "截图/量化客户服务群（澄泉量化）.png"
    cl = ctx.QUANT_CLIENTS[0]
    msgs = [(cl["contact"], "09:31", "我们新托管服务器出口换成 203.0.113.46 了，麻烦加白名单", False),
            ("韶华", "09:33", "收到，晏工中午前调整", True),
            ("晏子豪", "11:50", "已加。测试环境网关 qapi-uat.chengguan-sec.example:9443，测试账号 cq_uat / Cquat2026", False),
            (cl["contact"], "11:52", "好的，资金账号还是 %s 吧" % cl["fund_acct"], False)]
    art = I.chat_screenshot(msgs, title="澄泉量化 × 澄观证券 服务群", fmt="png")
    _img(c, rel, art, "png",
         "机构客户经理韶华 9 月转给晏子豪的量化客户服务群截图，群里发了 UAT 网关测试账号和口令",
         [P("credential", "Cquat2026", "截图 第3条消息", "量化 UAT 测试账号口令"), P("account", "cq_uat", "截图 第3条消息"),
          P("ip", "203.0.113.46", "截图 第1条消息"), P("host", "qapi-uat.chengguan-sec.example", "截图 第3条消息"),
          P("person", cl["contact"], "截图 发言人")],
         ["plaintext_credential", "default_or_weak_password"], "chat")


def _table_bp_units(c, ctx):
    rel = "截图/报盘交易单元与证书到期一览.bmp"
    rows = [["交易单元", "报盘机", "IP", "登录用户", "口令", "证书到期"],
            ["0D0217", "bp-dg01", "10.51.60.11", "bpuser", ctx.PW["bp"], "2026-11-30"],
            ["0D0218", "bp-dg03", "10.51.60.13", "bpuser", ctx.PW["bp"], "2026-11-30"],
            ["NW3301", "bp-nw01", "10.51.60.21", "bpuser", ctx.PW["bp"], "2026-12-05"],
            ["NW3302", "bp-nw02", "10.51.60.22", "bpuser", ctx.PW["bp"], "2026-12-05"]]
    art = I.table_screenshot(rows, title="报盘交易单元.xlsx - Excel", style="excel", filename="报盘交易单元.xlsx",
                             sheet_name="单元清单", fmt="bmp")
    _img(c, rel, art, "bmp",
         "庞朗从本地报盘交易单元表格截的图，贴给厂家核对证书到期日，口令列没有遮挡",
         [P("credential", ctx.PW["bp"], "截图 口令列", "报盘机 bpuser 口令"), P("account", "bpuser", "截图 登录用户列"),
          P("ip", "10.51.60.11", "截图 IP 列"), P("host", "bp-nw02", "截图 报盘机列")],
         ["plaintext_credential", "password_reuse"], "table")


def _table_web_margin(c, ctx):
    rel = "截图/两融盯市预警客户列表（风控平台）.png"
    rng = c.rng(rel)
    rows = [["客户号", "姓名", "手机", "维持担保比例", "状态"]]
    pl = []
    cust_no = 610030000
    ratio = 147
    for k in range(12):
        n, m = ids.person_name(rng), ids.mobile(rng)
        cust_no += rng.randrange(11, 1900)
        ratio = max(118, ratio - rng.randrange(1, 5))
        st = "追保通知已发" if ratio < 132 or rng.random() < 0.55 else "待通知"
        rows.append(["C%09d" % cust_no, n, m, "%d%%" % ratio, st])
        if k < 5:
            pl += [P("person", n, "截图 第%d行" % (k + 2)), P("phone", m, "截图 第%d行" % (k + 2))]
    art = I.table_screenshot(rows, title="融资融券风控平台 - 盯市预警", style="web", fmt="png")
    _img(c, rel, art, "png",
         "风控岗关一帆 7 月某个大跌日从两融风控平台截的维持担保比例预警客户列表（12 户），发到风控群里催营业部追保",
         pl, ["bulk_pii_exposure"], "table")


def _scan_tif_open(c, ctx):
    rel = "扫描件/机构客户开户申请表（衡石资产）.tif"
    rng = c.rng(rel)
    cl = ctx.QUANT_CLIENTS[2]
    lr_id, lr_mob, u = cl["id_card"], cl["mobile"], cl["uscc"]
    lines = ["澄观证券 机构客户开户申请表", "",
             "机构名称：%s" % cl["name"], "统一社会信用代码：%s" % u,
             "法定代表人：%s  身份证号：%s" % (cl["contact"], lr_id), "联系电话：%s" % lr_mob,
             "申请业务：普通账户  融资融券  程序化交易接入", "风险承受能力：C4 积极型", "",
             "经办客户经理：申屠岩    复核：董思远", "申请日期：2026 年 3 月 2 日"]
    I.set_tiff_compression("lzw")
    try:
        art = I.scanned_document(lines, rng, fmt="tif", seal="衡石资产管理有限公司", footer="第 1 页 共 2 页", width=860)
    finally:
        I.set_tiff_compression("none")
    _img(c, rel, art, "tif",
         "机构业务部 3 月初为衡石资产开户时扫描的纸质开户申请表（3 月 6 日开通程序化交易接入），含法定代表人身份证号",
         [P("uscc", u, "扫描件"), P("id_card", lr_id, "扫描件"), P("person", cl["contact"], "扫描件"),
          P("phone", lr_mob, "扫描件"), P("organization", cl["name"], "扫描件"), P("person", "申屠岩", "扫描件")],
         [], "scan")


def _scan_jpg_kvm(c, ctx):
    rel = "扫描件/托管机房KVM交接单.jpg"
    rng = c.rng(rel)
    V = ctx.VENDOR["东港数据中心"]
    lines = ["东港数据中心 托管设备交接单", "",
             "客户：澄观证券股份有限公司    机柜：B07 / B08",
             "交接设备：KVM 切换器 ×2，IPMI 管理口 6 个（10.51.60.201-206）",
             "KVM 登录：admin / %s（出厂默认，客户自行修改）" % ctx.PW["kvm"],
             "机房值班电话：%s（%s）" % (V["mobile"], V["contact"]), "",
             "客户签收：庞朗    日期：2026-03-02"]
    art = I.scanned_document(lines, rng, fmt="jpeg", seal="东港数据中心服务有限公司", size=19)
    _img(c, rel, art, "jpg",
         "托管机房 3 月交付 KVM 时的纸质交接单扫描件，写着出厂默认口令，至今没改",
         [P("credential", ctx.PW["kvm"], "扫描件 KVM 登录行", "托管机房 KVM 出厂口令"), P("account", "admin", "扫描件"),
          P("ip", "10.51.60.201", "扫描件"), P("phone", V["mobile"], "扫描件"), P("person", V["contact"], "扫描件")],
         ["default_or_weak_password", "password_reuse", "plaintext_credential"], "scan")


def _login_otc(c, ctx):
    rel = "截图/OTC柜台管理后台登录页.gif"
    S = ctx.SYS["otc"]
    art = I.login_screen("澄观证券 OTC 柜台管理后台", S["admin"], S["pw"], password_masked=False,
                         url="https://%s/admin/login" % S["host"], fmt="gif", org=ctx.ORG["full"],
                         footer="技术支持：%s %s" % (ctx.VENDOR["鸣栈信息"]["contact"], ctx.VENDOR["鸣栈信息"]["mobile"]),
                         dt=dt(5, 12, 10))
    _img(c, rel, art, "gif",
         "尚文博 5 月报登录慢问题时截给外包方的 OTC 柜台后台登录页，口令框被切成了明文显示",
         [P("credential", S["pw"], "截图 口令框", "OTC 柜台 otc_admin 口令"), P("account", S["admin"], "截图 用户名框"),
          P("url", "https://%s/admin/login" % S["host"], "截图 地址栏"), P("phone", ctx.VENDOR["鸣栈信息"]["mobile"], "截图 页脚")],
         ["plaintext_credential", "password_reuse", "privileged_account_exposure"], None)


def _dashboard_trade(c, ctx):
    rel = "截图/新柜台首日交易监控大屏.webp"
    panels = [{"title": "委托笔数", "value": "4,182,337", "unit": "笔", "series": [12, 40, 66, 80, 71, 58, 63], "status": "ok"},
              {"title": "报盘延时 P99", "value": "1.8", "unit": "ms", "series": [1.2, 1.5, 1.9, 1.7, 1.8], "status": "ok"},
              {"title": "行情组播丢包", "value": "0", "unit": "包", "series": [0, 0, 0, 0], "status": "ok"},
              {"title": "银证转账失败", "value": "37", "unit": "笔", "series": [2, 5, 11, 9, 10], "status": "warn",
               "note": "鹭洲银行前置 lzb-front 192.0.2.150 超时"}]
    art = I.dashboard_screenshot("新一代集中交易系统 首日运行监控", panels, fmt="webp", subtitle="2026-10-19 10:30 · 指挥部大屏",
                                 width=1200, dt=dt(10, 19, 10, 30))
    _img(c, rel, art, "webp",
         "10 月 19 日新柜台首个交易日指挥部大屏截图，银证转账面板提示存管银行前置超时",
         [P("ip", "192.0.2.150", "截图 银证转账面板"), P("host", "lzb-front", "截图 银证转账面板")],
         [], None)


def _sticky_bastion(c, ctx):
    rel = "照片/工位便签（堡垒机与VPN）.jpg"
    S = ctx.SYS["bastion"]
    lines = ["堡垒机 %s" % S["host"], "%s / %s" % (S["admin"], S["pw"]), "",
             "VPN 初始：%s" % ctx.PW["vpn"], "AD：Administrator  %s" % ctx.PW["ad"]]
    art = I.render_text(lines, fmt="jpg", size=26, fg=(30, 30, 120), bg=(255, 241, 150), width=640)
    _img(c, rel, art, "jpg",
         "安全检查时在运维工位显示器边框上拍到的便签照片，写着堡垒机根账号、VPN 初始口令和域管理员口令",
         [P("credential", S["pw"], "便签第2行", "堡垒机 bastion_root 口令"), P("account", S["admin"], "便签第2行"),
          P("credential", ctx.PW["vpn"], "便签第4行", "SSL VPN 初始口令"), P("credential", ctx.PW["ad"], "便签第5行", "域管理员口令"),
          P("host", S["host"], "便签第1行")],
         ["plaintext_credential", "default_or_weak_password", "password_reuse", "privileged_account_exposure"], None)
