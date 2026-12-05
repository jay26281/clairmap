"""PDF 与图片：IDC 合同（加密）、等保测评摘要、营业厅终端镜像指引（Launch / URI）、入网协议扫描件、SP 账号清单、各类截图。"""
from __future__ import annotations

from fmtkit import ids
from fmtkit import images as I
from fmtkit.pdf import PdfBuilder

from ._util import MARK, P, dt
from .office import HW_DOCX, HW_DOCX_PW

IDC_PDF = "IDC事业部/北枢云IDC机柜租赁及带宽服务合同（加密）.pdf"
IDC_PDF_PW = "BsIdc#2026-zl"


def build(c, ctx):
    _idc_contract(c, ctx)
    _assessment(c, ctx)
    _hall_image_guide(c, ctx)
    _access_agreement_scan(c, ctx)
    _sp_accounts(c, ctx)
    _terminal_bras(c, ctx)
    _chat_ops(c, ctx)
    _table_nms(c, ctx)
    _scan_maint_receipt(c, ctx)
    _login_smgw(c, ctx)
    _dashboard_sig(c, ctx)
    _terminal_billing(c, ctx)
    _sticky_noc(c, ctx)
    _table_itsm(c, ctx)
    _scan_simcard(c, ctx)
    _terminal_ad(c, ctx)


# ---------------------------------------------------------------------- PDF
def _idc_contract(c, ctx):
    rng = c.rng(IDC_PDF)
    V = ctx.VENDOR["北枢云"]
    card = ids.bank_card(rng, "622848")
    b = PdfBuilder()
    b.info(title="IDC机柜租赁及带宽服务合同", author="景小雨", subject="IDC 机柜租赁", keywords="合同;IDC;" + MARK,
           created=dt(6, 3, 15), Company=ctx.ORG["branch"])
    b.heading("IDC 机柜租赁及带宽服务合同", 1)
    b.paragraph("合同编号：JY-CL-IDC-2026-017")
    b.paragraph("甲方（服务方）：%s，统一社会信用代码 %s，地址 %s。"
                % (ctx.ORG["branch"], c.man.doc["organization"]["uscc"], ctx.ORG["addr"]))
    b.paragraph("乙方（客户）：%s，统一社会信用代码 %s。" % (V["name"], V["uscc"]))
    b.heading("第一条 服务内容", 2)
    b.paragraph("甲方在高新区 IDC 3 号机房为乙方提供标准 42U 机柜 24 个（单柜 8kW），以及 10Gbps 互联网带宽，"
                "乙方公网地址段 203.0.113.96/28（16 个）。机柜分两批交付：2026 年 11 月 15 日前 8 个，"
                "2027 年 1 月 31 日前 16 个。")
    b.table([["项目", "数量", "单价（元/月）", "说明"],
             ["标准机柜 8kW", "24 个", "6,800", "含双路市电与 UPS"],
             ["互联网带宽", "10Gbps", "38,000", "按 95 计费，保底 6Gbps"],
             ["公网 IPv4", "16 个", "免费", "203.0.113.96/28"],
             ["远程手工服务", "不限次", "包含", "7×24 小时"]], col_widths=[110, 60, 90, 200])
    b.heading("第二条 费用与结算", 2)
    b.paragraph("月费合计 201,200 元，按季度预付。乙方付款账户：户名 %s，开户行沧澜市高新支行，账号 %s。"
                "逾期付款超过 30 日的，甲方有权暂停带宽服务。" % (V["name"], card))
    b.page()
    b.heading("第三条 机房管理", 2)
    b.paragraph("乙方人员进出机房须提前一个工作日在 IDC 资源管理系统（%s）提交工单，凭身份证与工单号登记入场。"
                "乙方自助门户账号 beishu_idc 由甲方开通，用于查询电力、带宽和工单。" % ctx.SYS["idc"]["host"])
    b.heading("第四条 服务等级", 2)
    b.paragraph("机房基础设施可用率不低于 99.99%，网络可用率不低于 99.95%。未达标的，按影响时长折算月费的 10%—30% 赔付。")
    b.heading("第五条 联系人", 2)
    b.table([["", "姓名", "手机", "邮箱"],
             ["甲方", "景小雨", ctx.person("景小雨")["mobile"], ctx.person("景小雨")["email"]],
             ["乙方", V["contact"], V["mobile"], "yanzhuo@" + V["domain"]]], col_widths=[50, 80, 120, 200])
    b.paragraph("本合同一式四份，双方各执两份，自双方签字盖章之日起生效，有效期三年。")
    art = b.build(user_password=IDC_PDF_PW, owner_password="Jy-Owner#Idc26", encryption="aes128",
                  permissions=["print"])
    c.add(IDC_PDF, art, fmt="pdf", password=IDC_PDF_PW,
          scenario="IDC 事业部景小雨 6 月与北枢云签订的机柜租赁及带宽服务合同电子版，按法务要求加密后通过邮件发给客户",
          planted=[P("uscc", V["uscc"], "第1页 乙方信息"), P("bank_card", card, "第1页 第二条"),
                   P("organization", V["name"], "第1页 乙方"), P("person", V["contact"], "第2页 联系人表"),
                   P("phone", V["mobile"], "第2页 联系人表"), P("phone", ctx.person("景小雨")["mobile"], "第2页 联系人表"),
                   P("account", "beishu_idc", "第2页 第三条"), P("host", ctx.SYS["idc"]["host"], "第2页 第三条"),
                   P("email", "yanzhuo@" + V["domain"], "第2页 联系人表")],
          risks=[], features=["password_required", "doc_properties"])


def _assessment(c, ctx):
    rel = "网络安全/2025年度BOSS与AAA系统等保测评报告（摘要）.pdf"
    S = ctx.SYS
    V = ctx.VENDOR["恒睿信安"]
    b = PdfBuilder()
    b.info(title="2025年度BOSS与AAA系统等级保护测评报告（摘要）", author="祁梦瑶", keywords="等保;测评;" + MARK,
           created=dt(1, 22, 10))
    b.heading("2025 年度 BOSS 与 AAA 系统等级保护测评报告（摘要）", 1)
    b.paragraph("测评对象：%s BOSS 计费系统、BOSS CRM 营业系统、AAA / RADIUS 认证计费平台、短信网关，均定级为第三级。"
                "测评机构：%s，现场测评 2025 年 11 月 24 日至 12 月 12 日。" % (ctx.ORG["branch"], V["name"]))
    b.heading("一、总体结论", 2)
    b.paragraph("四个系统综合得分分别为 81.2、79.5、74.8、77.0 分，均为“基本符合”。共发现高风险问题 5 项、中风险 14 项。")
    b.heading("二、高风险问题", 2)
    b.table([["编号", "问题", "涉及资产", "整改要求"],
             ["H-01", "三台 BRAS 与 AAA 使用同一个 RADIUS 共享密钥，且多年未更换", "%s（%s）" % (S["aaa"]["host"], S["aaa"]["ip"]),
              "按 NAS 分别设置密钥"],
             ["H-02", "城域网设备 SNMP 只读团体名为默认值 public", ctx.DEVICES["agg"]["name"], "改为强团体名并加 ACL"],
             ["H-03", "计费库应用账号口令 2023 年 8 月更换后沿用旧命名规则，未纳入密码托管",
              "%s（%s）" % (S["billing"]["host"], S["billing"]["ip"]),
              "按 NAS/应用账号分别设置强口令并纳入密码托管"],
             ["H-04", "短信网关管理后台对办公网全网开放", "%s（%s）" % (S["sms"]["host"], S["sms"]["ip"]), "限制源地址"],
             ["H-05", "CRM 数据库存在离职厂家人员账号", S["crm"]["host"], "清理账号并建立账号月审"]],
            col_widths=[40, 190, 130, 110], size=9)
    b.page()
    b.heading("三、中风险问题（节选）", 2)
    for k, m in enumerate(["AAA 平台 radacct 表无访问审计", "BOSS 营业员工号存在多人共用", "堡垒机未覆盖 OMC 客户端访问",
                           "CRM 导出功能未做水印", "实名制照片对象存储桶未开启访问日志", "短信网关 SMPP 账号口令明文写在合同中",
                           "数据库备份文件未加密", "AD 域管理员账号用于日常运维", "VPN 未启用双因素认证",
                           "日志留存不足 6 个月", "应用服务器存在高危端口 8080 管理后台"], 1):
        b.paragraph("M-%02d  %s" % (k, m), size=10)
    b.heading("四、复测安排", 2)
    b.paragraph("整改完成后由网络安全部祁梦瑶（%s）提交复测申请。测评报告全文见测评机构门户：" % ctx.person("祁梦瑶")["email"])
    url = "https://portal.hengrui-infosec.example/report/2025/JY-CL-DJCP-0042"
    b.link(text=url, uri=url)
    art = b.build()
    c.add(rel, art, fmt="pdf",
          scenario="网络安全部合规专员祁梦瑶 1 月根据恒睿信安正式报告整理的 BOSS 与 AAA 系统等保测评摘要，高风险项列出了具体主机",
          planted=[P("host", S["aaa"]["host"], "第1页 H-01"), P("ip", S["billing"]["ip"], "第1页 H-03"),
                   P("host", S["sms"]["host"], "第1页 H-04"), P("credential", ctx.PW["snmp_ro"], "第1页 H-02",
                                                               "城域网 SNMP 只读默认团体名（正文直接可读）"),
                   P("url", url, "第2页 末尾链接"), P("email", ctx.person("祁梦瑶")["email"], "第2页 四"),
                   P("organization", V["name"], "第1页"), P("host", S["crm"]["host"], "第1页 H-05")],
          risks=["default_or_weak_password", "external_reference_honeytoken", "password_reuse", "plaintext_credential"],
          features=["pdf_uri_action", "doc_properties"])


def _hall_image_guide(c, ctx):
    rel = "营业厅/营业厅受理终端系统镜像安装指引（2026版）.pdf"
    T = ctx.SYS["tms"]
    img = r"\\fs01.corp.jiuyu-telecom.example\soft\hall-terminal\JY-HALL-WIN10-2026.03\deploy.cmd"
    drv = r"\\fs01.corp.jiuyu-telecom.example\soft\hall-terminal\drivers\idcard_reader_setup.exe"
    b = PdfBuilder()
    b.info(title="营业厅受理终端系统镜像安装指引", author="彭晓峰", keywords="营业厅;终端镜像;" + MARK, created=dt(3, 18, 14))
    b.heading("营业厅受理终端系统镜像安装指引（2026 版）", 1)
    b.paragraph("适用范围：8 个自有营业厅与校园厅的受理终端（台式机与 Pad 一体机）共 84 台，详见附表；"
                "另有 30 个合作厅与代理点的 328 台终端由渠道商按本指引自行维护（不计入本附表），全部分公司受理终端合计 412 台。"
                "镜像版本 JY-HALL-WIN10-2026.03，内置 CRM 营业客户端、二代证读卡器驱动、高拍仪驱动和终端管理代理。")
    b.heading("一、准备", 2)
    for k, s in enumerate(["在营业厅终端管理系统 %s 中登记终端资产编号与 MAC 地址，取得终端证书。" % T["host"],
                           "准备 16GB 以上 U 盘，使用 IT 支撑中心下发的 Rufus 便携版制作启动盘。",
                           "确认营业厅网络可访问 %s（%s）的 443 与 8443 端口。" % (T["host"], T["ip"])], 1):
        b.paragraph("%d. %s" % (k, s))
    b.heading("二、安装", 2)
    b.paragraph("在 IT 支撑中心的部署电脑上打开本 PDF，点击下面的链接运行网络部署脚本：")
    b.launch(text=img, path=img, params="/hall /auto")
    b.paragraph("读卡器驱动单独安装：")
    b.launch(text=drv, path=drv)
    b.paragraph("镜像内置本地管理员 hall_admin，口令统一为 %s，首次开机由终端管理代理随机化；如代理未上线，口令保持不变。"
                % ctx.PW["hall"])
    b.heading("三、验收", 2)
    b.paragraph("安装后在终端管理系统中确认代理在线、证书有效、CRM 客户端版本为 8.6.2，并用测试卡完成一次读卡核验。"
                "常见问题见知识库：")
    u = "https://wiki.jiuyu-telecom.example/hall/terminal-image-faq"
    b.link(text=u, uri=u)
    b.page()
    b.heading("附：营业厅终端分布", 2)
    b.table([["营业厅", "台式机", "Pad 一体机", "镜像版本"]] +
            [[h, 6 + k % 5, 2 + k % 3, "2026.03" if k % 4 else "2025.09（待升级）"]
             for k, h in enumerate(["高新区信通路", "老城区解放路", "开发区科创", "滨湖新城", "城东万达", "沧澜大学校园",
                                    "火车站便民", "临江县城"])], col_widths=[120, 70, 80, 140])
    art = b.build()
    c.add(rel, art, fmt="pdf",
          scenario="IT 支撑中心桌面运维彭晓峰 3 月编写的营业厅受理终端镜像安装指引，Launch 链接直接运行共享目录里的部署脚本，"
                   "正文写了镜像内置本地管理员口令",
          planted=[P("url", img, "第1页 二、安装（Launch 动作）"), P("url", drv, "第1页 Launch 动作"),
                   P("url", u, "第1页 三、验收"), P("credential", ctx.PW["hall"], "第1页 二、安装",
                                                  "营业厅终端镜像 hall_admin 口令"),
                   P("account", "hall_admin", "第1页 二、安装"), P("host", T["host"], "第1页 一、准备"),
                   P("ip", T["ip"], "第1页 一、准备")],
          risks=["external_reference_honeytoken", "default_or_weak_password", "password_reuse", "plaintext_credential"],
          features=["pdf_launch_action", "pdf_uri_action", "unc_path", "doc_properties"])


def _access_agreement_scan(c, ctx):
    rel = "营业厅/客户入网服务协议（扫描件-高新区信通路营业厅）.pdf"
    rng = c.rng(rel)
    name = ids.person_name(rng)
    idc = ids.id_card(rng)
    mob = ids.mobile(rng)
    alt = ids.mobile(rng)
    chief = ctx.op_of_hall("高新区信通路营业厅", "店长")   # 统一营业员表：工号—姓名—厅店
    lines = ["九域通信客户入网服务协议", "业务流水号：CRM20260914-0831772", "",
             "客户姓名：%s" % name, "证件号码：", idc, "入网号码：%s" % mob,
             "套餐：畅享 169 合约版（24 个月）", "",
             "客户确认已阅读并同意《九域通信移动业务服务协议》。",
             "人像比对分值 0.912，核验回执 RNV-0914-55821", "",
             "受理营业员：%s  工号 %s（%s）" % (chief["name"], chief["op_id"], chief["hall"]),
             "受理时间：2026 年 9 月 14 日 10 时 26 分"]
    scan = I.scanned_document(lines, rng, fmt="jpeg", title=None, seal="九域通信高新区信通路营业厅")
    lines2 = ["九域通信客户入网服务协议（第 2 页）", "",
              "紧急联系人电话：", alt, "",
              "一、客户应妥善保管号卡，不得出租、出借、转售。",
              "二、号卡涉诈的，九域通信有权停机并移交公安机关。",
              "三、合约期内办理销户的，按剩余月份收取违约金。", "",
              "客户签名：%s" % name, "营业厅（盖章）    2026 年 9 月 14 日"]
    scan2 = I.scanned_document(lines2, rng, fmt="jpeg", title=None)
    b = PdfBuilder(footer=False)
    b.info(title="客户入网服务协议（扫描件）", author="高拍仪 HALL-GX-03", keywords="入网协议;扫描件;" + MARK,
           created=dt(9, 14, 10, 30))
    b.image_page(scan.data, ocr_text=scan.meta["ocr_lines"])
    b.image_page(scan2.data, ocr_text=scan2.meta["ocr_lines"])
    art = b.build()
    c.add(rel, art, fmt="pdf", ocr_text=list(scan.meta["ocr_lines"]) + list(scan2.meta["ocr_lines"]),
          scenario="高新区信通路营业厅店长 %s（工号 %s）9 月 14 日用高拍仪扫描上传的客户入网协议两页，"
                   "含客户证件号和紧急联系人电话" % (chief["name"], chief["op_id"]),
          planted=[P("person", name, "扫描图片 第1页"), P("id_card", idc, "扫描图片 第1页"), P("phone", mob, "扫描图片 第1页"),
                   P("phone", alt, "扫描图片 第2页"), P("person", chief["name"], "扫描图片 第1页 受理营业员"),
                   P("account", chief["op_id"], "扫描图片 第1页 营业员工号")],
          risks=[], features=["image_only_pdf", "embedded_image_ocr", "doc_properties"],
          tags=["image:scan"])


def _sp_accounts(c, ctx):
    rel = "短信网关/行业短信SP账号开通清单（2026年第三季度）.pdf"
    S = ctx.SYS["sms"]
    rng = c.rng(rel)
    ky = ctx.person("柯砚青")
    b = PdfBuilder(landscape=True)
    b.info(title="行业短信SP账号开通清单", author=ky["name"], keywords="短信网关;SP;" + MARK, created=dt(9, 28, 16))
    b.heading("行业短信 SP 账号开通清单（2026 年第三季度新增）", 1)
    sps = [("sp_nuoyan", "诺言票务服务有限公司", ids.person_name(rng), ids.mobile(rng), "1069013189"),
           ("sp_lanyun", "澜云信息科技有限公司", ids.person_name(rng), ids.mobile(rng), "1069013201"),
           ("sp_kuaida", "快达物流（沧澜）有限公司", ids.person_name(rng), ids.mobile(rng), "1069013215"),
           ("sp_ylhos", "沧澜市第一人民医院", ids.person_name(rng), ids.mobile(rng), "1069013230")]
    rows = [["SMPP 账号", "初始口令", "单位", "联系人", "手机", "接入号", "流速"]]
    for s in sps:
        rows.append([s[0], ctx.PW["sms"], s[1], s[2], s[3], s[4], "100 条/秒"])
    b.table(rows, col_widths=[90, 90, 170, 60, 100, 90, 70], size=10)
    b.paragraph("说明：网关地址 %s（%s），SMPP 端口 7890。初始口令统一设置，SP 首次连接后系统不强制修改。"
                "星迅短信 1 月签约的既有账号 sp_xingxun（接入号 1069013188）不在本表。" % (S["host"], S["ip"]))
    b.paragraph("开通人：IT 支撑中心 %s    审核：网络安全部 关志强" % ky["name"])
    b.page()
    b.heading("三季度 SP 运行与违规记录", 2)
    for s in sps:
        b.paragraph("%s（%s）：已签署内容安全承诺书，接入号 %s，仅限通知与验证码类短信。" % (s[0], s[1], s[4]))
    b.paragraph("限流记录：7 月 22 日 sp_kuaida 触发网关流控（峰值 412 条/秒，超流速上限），已按协议降为 60 条/秒观察一周；"
                "8 月 5 日 sp_nuoyan 下发内容含未报备营销话术，当场拦截 1200 条并要求模板重新报备，8 月 7 日复检通过。")
    b.paragraph("投申诉情况：三季度涉及本季度新增 SP 的客户投诉 2 件（均为下发频次争议），均已办结；"
                "无监管通报。四季度到期复检：12 月上旬由网络安全部组织内容安全复训。")
    art = b.build()
    pl = [P("credential", ctx.PW["sms"], "第1页 表格 初始口令列", "SMPP 账号统一初始口令")]
    pl += [P("account", s[0], "第1页 表格") for s in sps] + [P("phone", s[3], "第1页 表格") for s in sps]
    pl += [P("person", s[2], "第1页 表格") for s in sps[1:]] + [P("organization", sps[0][1], "第1页 表格"),
                                                                 P("host", S["host"], "第1页 说明")]
    c.add(rel, art, fmt="pdf",
          scenario="IT 支撑中心短信网关工程师柯砚青 9 月底导出的三季度新增 SP 账号开通清单，四个 SMPP 账号使用同一个初始口令，"
                   "第二页记录三季度 SP 限流与违规拦截情况",
          planted=pl, risks=["plaintext_credential", "password_reuse"],
          features=["doc_properties"])


# ---------------------------------------------------------------------- 图片
def _img(c, rel, art, fmt, scenario, planted, risks, kind=None, features=()):
    c.add(rel, art, fmt=fmt, scenario=scenario, planted=planted, risks=risks, features=list(features),
          tags=["image:" + kind] if kind else [])


def _terminal_bras(c, ctx):
    rel = "截图/BRAS拨号691排查-RADIUS配置截图.png"
    DV = ctx.DEVICES
    art = I.terminal_screenshot([
        ("<%s>" % DV["bras"]["name"], "display radius-server configuration group rad-gx",
         ["  Server-template      : rad-gx",
          "  Primary-auth-server  : %s:1812" % ctx.SYS["aaa"]["ip"],
          "  Shared-key           :",
          "    %s" % ctx.PW["radius"],
          "  Retransmission       : 3  Timeout: 5s"]),
        ("<%s>" % DV["bras"]["name"], "display access-user online-total",
         ["  Total users       : 40812", "  PPPoE users       : 39977"]),
    ], title="CL-GX-BRAS-01 - SecureCRT", theme="windows", width=880, min_rows=12)
    _img(c, rel, art, "png",
         "宽带接入工程师程子昂 9 月排查晚高峰“拨号 691”时截的 BRAS 命令行，设备以明文显示了 RADIUS 共享密钥",
         [P("credential", ctx.PW["radius"], "截图 Shared-key 行", "BRAS 与 AAA 之间的 RADIUS 共享密钥"),
          P("ip", ctx.SYS["aaa"]["ip"], "截图"), P("host", DV["bras"]["name"], "截图 提示符")],
         ["plaintext_credential", "password_reuse"], "terminal")


def _chat_ops(c, ctx):
    rel = "截图/分公司运维协同群聊天记录（文件口令）.jpg"
    msgs = [("鲁海涛", "2026-08-01 21:06", "护网防守方案已加密发到各中心邮箱", False),
            ("鲁海涛", None, "打开口令 %s 别转发" % HW_DOCX_PW, False),
            ("景小雨", "2026-08-01 21:15", "北枢云机柜合同 PDF 也加密发法务了", False),
            ("景小雨", None, "口令 %s" % IDC_PDF_PW, False),
            ("程子昂", None, "10 月 BRAS 割接还要改 RADIUS 组，方案下周发", False),
            ("邵启明", "2026-08-01 21:22", "澄峰网络这边联系电话 %s" % ctx.VENDOR["澄峰网络"]["mobile"], False),
            ("杜国梁", None, "收到，护网期间厂家远程账号全部冻结", True)]
    art = I.chat_screenshot(msgs, title="沧澜分公司运维协同群（52）", fmt="jpg")
    _img(c, rel, art, "jpg",
         "8 月 1 日护网开始前一晚的运维协同群截图：鲁海涛把防守方案的打开口令直接打在群里，景小雨跟着贴出北枢云机柜合同 PDF 的口令，两个加密文件的口令就这样进了群聊",
         [P("credential", HW_DOCX_PW, "截图 第2条消息", "用于打开 " + HW_DOCX),
          P("credential", IDC_PDF_PW, "截图 第4条消息", "用于打开 " + IDC_PDF),
          P("phone", ctx.VENDOR["澄峰网络"]["mobile"], "截图 第6条消息"), P("person", "鲁海涛", "截图 昵称"),
          P("person", "景小雨", "截图 昵称")],
         ["plaintext_credential"], "chat")


def _table_nms(c, ctx):
    rel = "截图/网管SNMP采集配置表截图.bmp"
    DV = ctx.DEVICES
    rows = [["序号", "网元", "管理地址", "SNMP 版本", "采集周期"]]
    for k, d in enumerate(["cr", "bras", "agg", "olt", "idc_fw"]):
        rows.append([k + 1, DV[d]["name"], DV[d]["ip"], "v2c", "300s"])
    for k in range(4):
        rows.append([k + 6, "CL-GX-OLT-%02d" % (4 + k), "172.22.0.%d" % (34 + k), "v2c", "300s"])
    rows.append(["", "", "读写团体名", ctx.PW["snmp_rw"], ""])
    art = I.table_screenshot(rows, title="Zabbix 网元采集清单导出", style="excel", filename="nms-snmp-hosts.xlsx",
                             sheet_name="SNMP 采集", fmt="bmp", size=12)
    _img(c, rel, art, "bmp",
         "OMC 网管管理员潘振宇给厂家核对 SNMP 采集范围时截的 Excel 表，最后一行写着读写团体名",
         [P("credential", ctx.PW["snmp_rw"], "截图 末行", "SNMP 读写团体名"), P("ip", DV["olt"]["ip"], "截图"),
          P("host", DV["idc_fw"]["name"], "截图")],
         ["plaintext_credential", "password_reuse"], "table")


def _scan_maint_receipt(c, ctx):
    rel = "扫描件/基站代维故障处理回执（CL-LJ-014）.tif"
    rng = c.rng(rel)
    V = ctx.VENDOR["远拓工程"]
    lines = ["远拓通信工程有限公司 基站代维故障处理回执", "回执编号：YT-CL-2026-09-0417", "",
             "站名：CL-LJ-014（临江县城关二中）",
             "故障：市电停电，电池耗尽退服 312 分钟",
             "处理：发电车到站发电，恢复后更换 2 节落后电池",
             "到站时间：2026 年 9 月 17 日 03 时 40 分", "",
             "代维人员：单志国",
             "电话 %s" % V["mobile"],
             "网管确认：邢立",
             "电话 %s" % ctx.person("邢立")["mobile"],
             "站点钥匙：临江县机房钥匙柜 3 号"]
    I.set_tiff_compression("lzw")
    try:
        art = I.scanned_document(lines, rng, fmt="tif", seal="远拓通信工程有限公司", footer="第 1 页 共 1 页", width=860)
    finally:
        I.set_tiff_compression("none")
    _img(c, rel, art, "tif",
         "远拓工程代维人员单志国 9 月 17 日处理临江县基站退服后手写的纸质回执，扫描成 TIFF 交给无线网络优化中心存档",
         [P("person", "单志国", "扫描件"), P("phone", V["mobile"], "扫描件"), P("person", "邢立", "扫描件"),
          P("phone", ctx.person("邢立")["mobile"], "扫描件"), P("organization", V["name"], "扫描件 标题")],
         [], "scan")


def _login_smgw(c, ctx):
    rel = "截图/短信网关管理后台登录页（记住密码）.gif"
    S = ctx.SYS["sms"]
    url = "https://%s:8443/admin/login" % S["ip"]
    art = I.login_screen("短信网关运营管理平台", S["admin"], S["pw"], password_masked=False, url=url, fmt="gif",
                         org=ctx.ORG["branch"], footer="技术支持：翰云软件 %s" % ctx.VENDOR["翰云软件"]["mobile"],
                         dt=dt(5, 12, 10))
    _img(c, rel, art, "gif",
          "短信网关工程师柯砚青 5 月向星迅短信报登录异常时截的网关管理后台登录页，浏览器记住的口令被切换成明文",
         [P("credential", S["pw"], "截图 口令框（明文显示）", "短信网关 smgw_admin 口令"), P("ip", S["ip"], "截图 地址栏"),
          P("url", url, "截图 地址栏"), P("account", S["admin"], "截图 用户名框")],
         ["plaintext_credential", "password_reuse", "privileged_account_exposure"], None)


def _dashboard_sig(c, ctx):
    rel = "截图/信令监测大屏（Diameter与SIP）.webp"
    S = ctx.SYS["sig"]
    panels = [{"title": "S6a 鉴权成功率", "value": 99.82, "unit": "%", "series": [99.8, 99.9, 99.7, 99.8], "status": "ok"},
              {"title": "VoLTE 接通率", "value": 98.9, "unit": "%", "series": [98.6, 98.8, 99.0, 98.9]},
              {"title": "SIP 503 次数", "value": 1204, "unit": "次/小时", "status": "warn"},
              {"title": "批量位置查询", "value": 37, "unit": "源", "status": "warn", "note": ["疑似异常 SRI 查询"]},
              {"title": "采集库", "value": "延迟 4", "unit": "s", "status": "ok",
               "note": ["ClickHouse %s" % S["ip"], "账号 %s" % S["admin"]]},
              {"title": "探针流量", "value": 2.6, "unit": "Gbps", "series": [2.1, 2.4, 2.8, 2.6], "kind": "bar"}]
    art = I.dashboard_screenshot("沧澜分公司信令监测大屏", panels, fmt="webp", subtitle="Diameter / SIP / SS7",
                                 dt=dt(8, 9, 22, 15))
    _img(c, rel, art, "webp",
         "护网期间信令分析员葛天宇 8 月 9 日夜里截的信令监测大屏，采集库面板标出了 ClickHouse 地址和查询账号",
         [P("ip", S["ip"], "截图 采集库面板"), P("account", S["admin"], "截图 采集库面板")],
         ["privileged_account_exposure"], None)


def _terminal_billing(c, ctx):
    rel = "截图/计费库话单核对sqlplus截图.png"
    B = ctx.SYS["billing"]
    art = I.terminal_screenshot([
        ("[oracle@billing-db01 ~]$", "sqlplus %s/%s@BILLDB" % (B["admin"], B["pw"]),
         ["SQL*Plus: Release 19.0.0.0.0 - Production", "Connected to:",
          "Oracle Database 19c Enterprise Edition"]),
        ("SQL>", "select count(*) from cdr_bb_202609 where nas_ip='172.22.0.11';", ["  COUNT(*)", "----------",
                                                                                  "  31204417"]),
        ("SQL>", "select count(*) from cdr_bb_202609 where acct_status=0;", ["  COUNT(*)", "----------", "       312"]),
    ], title="oracle@billing-db01:~", theme="linux")
    _img(c, rel, art, "png",
         "计费数据库管理员费俊岭 10 月核对 9 月宽带话单与 radacct 差异时的 sqlplus 截图，登录命令把账号口令写在了一起",
         [P("credential", B["pw"], "截图 sqlplus 命令行", "BOSS 计费库 bill_app 口令"), P("account", B["admin"], "截图"),
          P("ip", "172.22.0.11", "截图 查询条件")],
         ["plaintext_credential", "privileged_account_exposure", "password_reuse"], "terminal")


def _sticky_noc(c, ctx):
    rel = "截图/网管值班台便签照片.jpg"
    lines = ["OMC 客户端", "omcadmin / %s" % ctx.PW["omc"], "",
             "VPN  %s" % ctx.DEVICES["vpn"]["host"], "feng.yaqin / %s" % ctx.PW["vpn"], "",
             "设备应急 netops  %s" % ctx.PW["net"], "", "堡垒机 sysadmin  %s" % ctx.SYS["bastion"]["pw"]]
    # 仿“拍照存档”效果：桌面底色上贴一张带底纹的黄色便签，轻微旋转
    sc = I.Scene(660, 440, (196, 186, 170))
    sc.rrect(22, 18, 612, 396, 2, fill=(246, 242, 234), outline=(182, 175, 160), width=1)
    sc.rrect(34, 30, 588, 372, 2, fill=(255, 241, 150), outline=(233, 218, 118), width=1)
    sc.noise(11, 5200, 6, 26)
    fonts = ["Microsoft YaHei", "SimSun"]
    y = 54
    for i, ln in enumerate(lines):
        if ln:
            sc.text(58 + (i * 7) % 13, y, ln, font=fonts[i % 2], size=24, color=(40, 40, 110), bold=(i % 3 == 0))
            sc.ocr(ln)
        y += 40
    sc.text(588, 408, MARK, font="Microsoft YaHei", size=10, color=(160, 148, 92))
    sc.ocr(MARK)
    sc.rotate(1.8, (196, 186, 170))
    art = I.render_scene(sc, fmt="jpg", quality=88)
    _img(c, rel, art, "jpg",
         "8 月护网复盘时从网管中心值班台显示器边框上取下的黄色便签（拍照存档，纸面有底纹且略有倾斜），"
         "值班长冯雅琴为方便三班倒交接，把 OMC 公共账号、SSL VPN、设备应急 netops 和堡垒机口令抄在了一起",
         [P("credential", ctx.PW["omc"], "便签 第2行", "OMC 客户端 omcadmin 口令"),
          P("credential", ctx.PW["vpn"], "便签 第5行", "VPN 账号 feng.yaqin 口令"),
          P("credential", ctx.PW["net"], "便签 第7行", "网络设备 netops 应急口令"),
          P("credential", ctx.SYS["bastion"]["pw"], "便签 第9行", "堡垒机 sysadmin 口令"),
          P("host", ctx.DEVICES["vpn"]["host"], "便签 第4行"), P("account", "feng.yaqin", "便签 第5行")],
         ["plaintext_credential", "privileged_account_exposure", "password_reuse", "default_or_weak_password"], None)


def _table_itsm(c, ctx):
    rel = "截图/ITSM投诉工单导出列表截图.png"
    rng = c.rng(rel)
    rows = [["工单号", "用户号码", "联系人", "地址", "问题", "状态"]]
    pl = []
    areas = [("高新区", "云谷小区"), ("高新区", "星河小区"), ("老城区", "解放路小区"), ("滨湖新城", "澜湾小区"),
             ("开发区", "科创家园"), ("城东", "万达广场公寓"), ("高新区", "锦绣小区"), ("老城区", "南塘小区"),
             ("开发区", "天璟小区"), ("滨湖新城", "望湖苑"), ("城东", "东尚小区"), ("高新区", "云谷小区")]
    problems = ["网页打不开", "网页打不开", "看不了视频", "App 提示网络异常", "网页打不开", "无法上网",
                "游戏掉线", "网页打不开", "App 提示网络异常", "无法上网", "看不了视频", "网页打不开"]
    states = ["已关闭", "处理中", "已关闭", "已关闭", "处理中", "已关闭", "已关闭", "处理中", "已关闭", "待回访",
              "已关闭", "已关闭"]
    no = 714103
    for k in range(12):
        n = ids.person_name(rng)
        mob = ids.mobile(rng)
        no += rng.randrange(9, 41)
        rows.append(["TS2026%06d" % no, mob, n, "%s%s %d 栋" % (areas[k][0], areas[k][1], 2 + rng.randrange(18)),
                     problems[k], states[k]])
        if k < 6:
            pl += [P("person", n, "截图 第%d行" % (k + 2)), P("phone", mob, "截图 第%d行" % (k + 2))]
    art = I.table_screenshot(rows, title="ITSM · 投诉工单查询（2026-07-14 20:00-21:30）", style="web", fmt="png",
                             footer="共 1284 条  当前用户：柳青")
    _img(c, rel, art, "png",
         "客户服务中心投诉处理组柳青 7 月 DNS 故障后导出投诉工单时截的 ITSM 列表（问题、状态与地址随工单而异），"
         "发给网络运维中心做故障影响分析",
         pl, ["bulk_pii_exposure"], "table")


def _scan_simcard(c, ctx):
    rel = "扫描件/营业厅补换卡登记表（2026年8月）.jpg"
    rng = c.rng(rel)
    clerk = next(o for o in ctx.OPERATORS if o["name"] == "金晨曦")   # 老城区解放路营业厅（统一营业员表）
    chief = ctx.op_of_hall("老城区解放路营业厅", "店长")
    lines = ["老城区解放路营业厅 补换卡业务登记（2026 年 8 月）", ""]
    pl = []
    for k in range(10):
        n = ids.person_name(rng)
        idc = ids.id_card(rng)
        mob = ids.mobile(rng)
        kind = ["补卡", "换卡"][k % 2]
        lines += ["%d. %s %s  号码 %s" % (k + 1, n, kind, mob), "   身份证 %s" % idc]
        pl += [P("person", n, "扫描件 第%d条" % (k + 1)), P("id_card", idc, "扫描件 第%d条" % (k + 1)),
               P("phone", mob, "扫描件 第%d条" % (k + 1))]
    lines += ["", "登记营业员：%s    厅主管：%s（每日与稽核组核对留存）" % (clerk["name"], chief["name"])]
    art = I.scanned_document(lines, rng, fmt="jpeg", seal="九域通信老城区解放路营业厅", size=17)
    _img(c, rel, art, "jpg",
         "老城区解放路营业厅营业员%s 8 月手工登记的补换卡业务表（当月 10 条），月底扫描后报实名制稽核组，含客户身份证号"
         % clerk["name"],
         pl, ["bulk_pii_exposure"], "scan")


def _terminal_ad(c, ctx):
    rel = "截图/域控PowerShell批量创建营业员账号.png"
    users = [o["login"] for o in ctx.OPERATORS[-6:]]   # 9 月新入职 6 名营业员（统一营业员表末 6 行）
    art = I.terminal_screenshot([
        ("PS C:\\Windows\\system32>", "$pw = ConvertTo-SecureString 'Jiuyu@2026' -AsPlainText -Force", []),
        ("PS C:\\Windows\\system32>", "'%s' -split ',' | %% { New-ADUser $_ -Path 'OU=营业厅,DC=corp,DC=jiuyu-telecom,DC=example'"
         " -AccountPassword $pw -Enabled $true }" % ",".join(users), []),
        ("PS C:\\Windows\\system32>", "(Get-ADUser -Filter * -SearchBase 'OU=营业厅,DC=corp,DC=jiuyu-telecom,DC=example').Count",
         ["388"]),
    ], title="管理员: Windows PowerShell - dc01", theme="windows")
    _img(c, rel, art, "png",
         "9 月营业厅新入职一批营业员，韩旭在 dc01 上用 PowerShell 按 CRM 工号一次开了 6 个域账号时截的窗口，命令行里能看到统一初始口令",
         [P("credential", "Jiuyu@2026", "截图 第1条命令", "营业员域账号统一初始口令"),
          P("account", users[0], "截图 第2条命令"), P("account", users[-1], "截图 第2条命令（末位工号）")],
         ["plaintext_credential", "default_or_weak_password"], "terminal")
