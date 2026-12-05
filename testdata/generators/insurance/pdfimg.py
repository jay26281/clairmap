"""PDF 与图片：外包合同（加密）、等保测评摘要、坐席补丁指引（URI / Launch）、理赔材料扫描件、各类截图。"""
from __future__ import annotations

import datetime as _dt

from fmtkit import ids
from fmtkit import images as I
from fmtkit.pdf import PdfBuilder

from ._util import CONTRACT_PDF, CONTRACT_PDF_PW, MARK, P, SOLV_DOCX, SOLV_DOCX_PW, dt


def build(c, ctx):
    _core_contract(c, ctx)
    _assessment_report(c, ctx)
    _seat_patch_guide(c, ctx)
    _claim_material_scan(c, ctx)
    _vendor_vpn_list(c, ctx)
    _terminal_core_db(c, ctx)
    _chat_solvency(c, ctx)
    _table_commission(c, ctx)
    _scan_death_claim(c, ctx)
    _login_sms(c, ctx)
    _dashboard_claims(c, ctx)
    _terminal_image_backup(c, ctx)
    _sticky_note(c, ctx)
    _table_bank_txn(c, ctx)
    _scan_id_copies(c, ctx)
    _terminal_ad_seats(c, ctx)


# ---------------------------------------------------------------------- PDF
def _core_contract(c, ctx):
    V = ctx.VENDOR["云帆信科"]
    uscc_v, card = V["uscc"], V["account"]     # 乙方信用代码与收款账号用画像里固定的一份（与付款明细、账单一致）
    b = PdfBuilder()
    b.info(title="核心业务系统外包开发与驻场运维服务合同（2026）", author="程立航", subject="信息化外包",
           keywords="合同;外包;" + MARK, created=dt(3, 6, 15), Company=ctx.ORG["full"])
    b.heading("核心业务系统外包开发与驻场运维服务合同（2026 年度）", 1)
    b.paragraph("合同编号：HYRS-IT-2026-CORE-01")
    b.paragraph("甲方：%s，统一社会信用代码 %s，地址 %s。" % (ctx.ORG["full"], c.man.doc["organization"]["uscc"],
                                                   ctx.ORG["addr"]))
    b.paragraph("乙方：%s，统一社会信用代码 %s。" % (V["name"], uscc_v))
    b.heading("第一条 服务范围", 2)
    b.paragraph("乙方为甲方核心业务系统（承保、保全、理赔、收付费模块）、理赔影像系统和代理人管理系统提供 2026 年度的需求开发、"
                "缺陷修复与驻场运维服务，其中保全模块升级项目计划于 2026 年 7 月上线。驻场人员不超过 9 人，须签署甲方保密承诺书。")
    b.table([["服务项", "工作量（人月）", "单价（元）", "金额（元）", "备注"],
             ["保全模块升级", "46", "32,000", "1,472,000", "计划 7 月上线"], ["理赔模块医疗直连改造", "18", "32,000", "576,000", "6 月上线"],
             ["驻场运维", "72", "26,000", "1,872,000", "全年 6 人"], ["影像系统维保", "—", "包干", "380,000", ""],
             ["代理人系统佣金规则调整", "12", "30,000", "360,000", "按需"]], col_widths=[130, 80, 80, 100, 100])
    b.heading("第二条 价款与支付", 2)
    b.paragraph("合同总价 466.0 万元（含税），按季度验收后支付。乙方收款账户：户名 %s，开户行 江州市高新区支行，账号 %s。"
                % (V["name"], card))
    b.page()
    b.heading("第三条 安全与保密", 2)
    b.paragraph("乙方驻场人员通过甲方运维堡垒机（%s）访问生产环境，不得自行保存生产库口令；远程支持须通过甲方分配的 VPN 账号，"
                "一人一号。乙方不得将甲方客户投保资料、理赔影像带出甲方场所。" % ctx.SYS["bastion"]["host"])
    b.paragraph("乙方驻场负责人账号 yf_kemy，用于堡垒机与工单系统登录。")
    b.heading("第四条 联系人", 2)
    b.table([["", "姓名", "手机", "邮箱"],
             ["甲方", "程立航", ctx.person("程立航")["mobile"], ctx.person("程立航")["email"]],
             ["乙方", V["contact"], V["mobile"], "kemy@" + V["domain"]]], col_widths=[50, 80, 120, 200])
    b.paragraph("本合同一式四份，双方各执两份，自双方签章之日起生效，有效期至 2026 年 12 月 31 日。")
    art = b.build(user_password=CONTRACT_PDF_PW, owner_password="Hy-Owner#Core26", encryption="aes128",
                  permissions=["print"])
    c.add(CONTRACT_PDF, art, fmt="pdf", password=CONTRACT_PDF_PW,
          scenario="信息技术部架构师程立航 3 月与云帆信科签订的 2026 年核心系统外包合同电子版（总价 466.0 万元与分项金额一致），"
                   "按合同管理要求加密后发给乙方",
          planted=[P("uscc", uscc_v, "第1页 乙方信息"), P("bank_card", card, "第1页 第二条"),
                   P("organization", V["name"], "第1页 乙方"), P("person", V["contact"], "第2页 联系人表"),
                   P("phone", V["mobile"], "第2页 联系人表"), P("phone", ctx.person("程立航")["mobile"], "第2页 联系人表"),
                   P("email", "kemy@" + V["domain"], "第2页 联系人表"),
                   P("account", "yf_kemy", "第2页 第三条"), P("host", ctx.SYS["bastion"]["host"], "第2页 第三条")],
          # 合同双方只有两名联系人，不构成批量个人信息；yf_kemy 是外包个人账号；口令在聊天截图里出现，标口令复用
          risks=["password_reuse"], features=["password_required", "doc_properties"])


def _assessment_report(c, ctx):
    rel = "合规与风控部/2025年度核心业务系统等级保护测评报告（摘要）.pdf"
    S = ctx.SYS
    b = PdfBuilder()
    b.info(title="2025年度核心业务系统等级保护测评报告（摘要）", author="晏子健", keywords="等保;" + MARK, created=dt(1, 22, 10))
    b.heading("2025 年度核心业务系统等级保护测评报告（摘要）", 1)
    b.paragraph("测评对象：%s、%s、%s，定级为第三级。测评时间 2025 年 11 月 10 日至 12 月 2 日，测评机构为省金融行业测评中心。"
                % (S["core"]["name"], S["image"]["name"], S["bank"]["name"]))
    b.heading("一、总体结论", 2)
    b.paragraph("测评机构给出“基本符合”结论（78.6 分）。本次共列问题 36 项：高风险 4 项、中风险 13 项、低风险 19 项；"
                "其中 9 项与 2024 年测评重复，集中在外联前置区的银行专线接入、外包远程运维和客户投保资料导出管控。")
    b.heading("二、高风险问题", 2)
    hi = [["编号", "问题", "涉及资产", "整改要求"],
          ["H-01", "核心库应用账号多系统共用，口令自上线以来未修改", "%s（%s）" % (S["core"]["db_old_host"], S["core"]["db_old_ip"]),
           "拆分账号并轮换口令"],
          ["H-02", "影像 NAS 使用出厂口令 %s，管理口对办公网开放" % ctx.PW["nas"], "hy-img-nas01（10.41.10.35）",
           "修改口令，限制管理地址"],
          ["H-03", "银保通前置银行渠道账号沿用 2017 年一期上线时的初始口令", "%s（%s）" % (S["bank"]["host"], S["bank"]["ip"]),
           "一行一号一口令"],
          ["H-04", "短信平台管理后台对互联网开放，无双因素", "%s（%s）" % (S["sms"]["host"], S["sms"]["ip"]), "收回内网"]]
    b.table(hi, col_widths=[40, 190, 130, 110], size=9)
    b.page()
    b.heading("三、中风险问题（节选）", 2)
    mids = ["外联路由器 SNMP 使用 public 团体名", "坐席终端统一初始口令首次登录不强制修改", "外包驻场人员共用 VPN 账号",
            "网络设备本地账号口令相同", "数据中台 Hive 未启用列级权限", "堡垒机未启用双因素认证",
            "电销录音服务器共享目录对坐席网段可读", "核心应用 WebLogic 控制台使用默认口令格式", "投保资料导出无审批记录",
            "备份介质未加密", "反洗钱监测系统日志保存不足 6 个月", "代理人管理系统存在离职人员账号", "测试环境使用生产数据"]
    for k, m in enumerate(mids, 1):
        b.paragraph("M-%02d  %s" % (k, m), size=10)
    b.heading("四、复测安排", 2)
    b.paragraph("整改完成后由合规与风控部晏子健（%s）提交复测申请，测评报告全文见测评门户：" % ctx.person("晏子健")["email"])
    url = "https://assess.hengyue-life.example/report/2025/HY-DJCP-0233"
    b.link(text=url, uri=url)
    art = b.build()
    c.add(rel, art, fmt="pdf",
          scenario="晏子健 1 月根据测评机构正式报告摘编的核心系统等保测评摘要（测评时主库仍是 hy-core-db02，江州农商银行尚未接入），"
                   "高风险问题一栏写明了涉事主机和仍在用的出厂口令",
          planted=[P("host", S["core"]["db_old_host"], "第1页 高风险表 H-01（测评时的主库）"),
                   P("ip", S["core"]["db_old_ip"], "第1页 高风险表 H-01"),
                   P("credential", ctx.PW["nas"], "第1页 高风险表 H-02", "理赔影像 NAS 出厂口令"),
                   P("ip", S["bank"]["ip"], "第1页 高风险表 H-03"), P("host", S["bank"]["host"], "第1页 高风险表 H-03"),
                   P("ip", S["sms"]["ip"], "第1页 高风险表 H-04"), P("host", S["sms"]["host"], "第1页 高风险表 H-04"),
                   P("url", url, "第2页 末尾链接"), P("email", ctx.person("晏子健")["email"], "第2页 四"),
                   P("person", "晏子健", "第2页 四")],
          risks=["default_or_weak_password", "external_reference_honeytoken", "plaintext_credential"],
          features=["pdf_uri_action", "doc_properties"])


def _seat_patch_guide(c, ctx):
    rel = "信息技术部/运维手册/坐席终端补丁与录音插件更新指引.pdf"
    share = r"\\fs01.corp.hengyue-life.example\soft\callcenter\2026Q3\seat_patch.bat"
    rec = r"\\hy-rec01.corp.hengyue-life.example\plugin\rec_agent_setup.exe"
    b = PdfBuilder()
    b.info(title="坐席终端补丁与录音插件更新指引", author="万子豪", keywords="坐席;补丁;" + MARK, created=dt(8, 18, 14))
    b.heading("坐席终端补丁与录音插件更新指引（2026 年三季度）", 1)
    b.paragraph("适用范围：电销中心与客户服务中心坐席区（%s）全部坐席终端。办公网终端由域策略统一推送，不在本指引范围。"
                % ctx.NET["callcenter"])
    b.heading("一、准备", 2)
    steps = ["在坐席班长下班后（21:00 以后）分批操作，每批不超过 30 台，避免影响外呼。",
             "提前在电销系统中将该批坐席置为“维护”状态，防止外呼平台继续派单。",
             "确认录音服务器 hy-rec01（10.41.60.20）空间充足，插件更新过程中会重新注册录音通道。"]
    for k, s in enumerate(steps, 1):
        b.paragraph("%d. %s" % (k, s))
    b.heading("二、执行", 2)
    b.paragraph("在坐席终端上打开本 PDF，点击下面的链接直接运行补丁脚本：")
    b.launch(text=share, path=share, params="/silent")
    b.paragraph("录音插件更新程序：")
    b.launch(text=rec, path=rec)
    b.paragraph("脚本会以本地账号 seat 运行，若提示口令，请致电坐席值班电话 0573-88216900。")
    b.heading("三、回退", 2)
    b.paragraph("更新后若软电话无法注册，按声远智能说明卸载插件后重新安装上一版本。兼容性清单见：")
    u = "https://wiki.hengyue-life.example/callcenter/seat-patch-compat"
    b.link(text=u, uri=u)
    b.page()
    b.heading("附：本季度补丁清单", 2)
    b.table([["编号", "类别", "适用终端", "厂家确认"]] +
            [["HY-SP-2026-%03d" % k, ["操作系统", "软电话", "浏览器"][k % 3], "电销坐席" if k % 2 else "客服坐席",
              "已确认" if k % 4 else "待确认"] for k in range(1, 19)], col_widths=[100, 90, 120, 90])
    art = b.build()
    c.add(rel, art, fmt="pdf",
          scenario="信息技术部运维工程师万子豪 8 月编写的坐席终端补丁指引 PDF，Launch 链接直接指向共享目录里的补丁脚本和插件安装程序",
          planted=[P("url", share, "第1页 二、执行（Launch 动作）"), P("url", rec, "第1页 Launch 动作"),
                   P("url", u, "第1页 三、回退"), P("ip", "10.41.60.20", "第1页 一、准备"),
                   P("account", "seat", "第1页 二、执行", "坐席终端本地普通账号（无口令）"),
                   P("phone", "0573-88216900", "第1页 二、执行"),
                   P("cidr", ctx.NET["callcenter"], "第1页 适用范围")],
          # Launch / URI 动作与 UNC 是真的会在打开时访问的外部引用；seat 只是坐席终端本地普通账号
          risks=["external_reference_honeytoken"],
          features=["pdf_launch_action", "pdf_uri_action", "unc_path", "doc_properties"])


def _claim_material_scan(c, ctx):
    rel = "理赔部/影像归档/重疾理赔案件材料（CL2026091800417，扫描件）.pdf"
    rng = c.rng(rel)
    name = ids.person_name(rng)
    idc = ids.id_card(rng)
    mob = ids.mobile(rng)
    card = ids.bank_card(rng, "621700")
    H = ctx.PARTNERS["hospital"]
    lines = ["%s 出院记录" % H["name"], "住院号：ZY2026083100927", "",
             "患者：%s    性别：女    身份证号：%s" % (name, idc),
             "入院日期：2026 年 8 月 31 日    出院日期：2026 年 9 月 14 日",
             "入院诊断：右乳肿物    出院诊断：右乳浸润性导管癌（pT1cN0M0）",
             "治疗经过：完善检查后于 9 月 3 日行右乳癌改良根治术，术后恢复良好。",
             "主治医师：（签名）    科室：乳腺外科", "",
             "联系电话：%s" % mob]
    scan = I.scanned_document(lines, rng, fmt="jpeg", title=None, seal="%s病案室" % H["name"])
    lines2 = ["理赔申请书（重大疾病）", "案件号：CL2026091800417", "",
              "被保险人：%s    保单号：880626090003117    险种：恒岳安康重大疾病保险" % name,
              "申请金额：300000.00 元（基本保额）",
              "领款人：%s    领款银行卡：%s" % (name, card), "",
              "申请人签名：%s    日期：2026 年 9 月 18 日" % name,
              "受理人：符晓（影像录入）    初审：甘小雨"]
    scan2 = I.scanned_document(lines2, rng, fmt="jpeg", title=None)
    b = PdfBuilder(footer=False)
    b.info(title="重疾理赔案件材料（扫描件）", author="影像扫描站 HY-SCN-03", keywords="理赔;扫描件;" + MARK,
           created=dt(9, 18, 15))
    b.image_page(scan.data, ocr_text=scan.meta["ocr_lines"])
    b.image_page(scan2.data, ocr_text=scan2.meta["ocr_lines"])
    art = b.build()
    c.add(rel, art, fmt="pdf", ocr_text=list(scan.meta["ocr_lines"]) + list(scan2.meta["ocr_lines"]),
          scenario="理赔部影像录入员符晓 9 月 18 日扫描归档的一件重大疾病理赔材料，含出院记录和理赔申请书，"
                   "影像同步到理赔影像系统时另存了一份 PDF",
          planted=[P("person", name, "扫描图片 患者"), P("id_card", idc, "扫描图片 出院记录"),
                   P("phone", mob, "扫描图片 出院记录"), P("bank_card", card, "扫描图片 理赔申请书"),
                   P("organization", H["name"], "扫描图片 抬头"), P("person", "甘小雨", "扫描图片 理赔申请书")],
          # 单一理赔案件的材料：只有一名被保险人，天然不构成批量个人信息
          risks=[],
          features=["image_only_pdf", "embedded_image_ocr", "doc_properties"], tags=["image:scan"])


def _vendor_vpn_list(c, ctx):
    rel = "信息技术部/外包与合作方VPN账号开通清单（2026年7月）.pdf"
    b = PdfBuilder(landscape=True)
    b.info(title="外包与合作方VPN账号开通清单", author="戚文博", keywords="VPN;" + MARK, created=dt(7, 6, 16))
    b.heading("外包与合作方 VPN 账号开通清单（保全升级与医院直连保障专用，有效期至 2026-09-30）", 1)
    # 2026 年 7 月在册的 12 名外包驻场人员逐一开通，账号一人一号；全部使用同一初始口令
    zones = {"云帆信科": "10.41.10.0/24", "博衍医疗": "10.41.30.31", "声远智能": "10.41.60.0/23", "讯达通信": "10.41.20.71"}
    prefixes = {"云帆信科": "yf", "博衍医疗": "by", "声远智能": "sy", "讯达通信": "xd"}
    acc = []
    for i, o in enumerate(ctx.ONSITE):
        pfx = prefixes[o["vendor"]]
        vpn = o["vpn"] or "%s-%s%02d" % (pfx, "ops" if o["role"].endswith("运维") else "dev", 1 + i)
        acc.append((vpn, o["name"], o["vendor"], o["mobile"], zones[o["vendor"]]))
    rows = [["账号", "初始口令", "姓名", "单位", "手机", "可访问地址"]] + \
           [[a[0], ctx.PW["vpn"], a[1], a[2], a[3], a[4]] for a in acc]
    b.table(rows, col_widths=[80, 80, 90, 90, 100, 150], size=9)
    b.paragraph("说明：首次登录后系统不强制改口令，请外包人员自行修改。VPN 地址 %s（%s）。" %
                (ctx.DEVICES["vpn"]["host"], ctx.DEVICES["vpn"]["ip"]))
    b.paragraph("开通人：信息技术部 戚文博    审批：宋景川")
    b.page()
    b.heading("访问范围说明", 2)
    for a in acc:
        b.paragraph("%s：%s，用于 %s。" % (a[0], a[4], ctx.VENDOR[a[2]]["role"]))
    art = b.build()
    pl = [P("credential", ctx.PW["vpn"], "第1页 表格 初始口令列", "外包 VPN 统一初始口令")]
    pl += [P("account", a[0], "第1页 表格") for a in acc[:4]]
    pl += [P("person", a[1], "第1页 表格") for a in acc[:5]]
    pl += [P("phone", a[3], "第1页 表格 手机列") for a in acc[:12]]
    pl += [P("organization", k, "第1页 表格 单位列") for k in ("云帆信科", "博衍医疗", "声远智能", "讯达通信")]
    pl += [P("cidr", "10.41.60.0/23", "第1页 表格"), P("host", ctx.DEVICES["vpn"]["host"], "第1页 说明")]
    c.add(rel, art, fmt="pdf",
          scenario="信息技术部戚文博 7 月保全升级前给 4 家外包与合作方的 %d 名驻场人员逐人开通 VPN 后导出的账号清单，"
                   "全部账号用同一个初始口令" % len(acc),
          planted=pl, risks=["plaintext_credential", "default_or_weak_password", "bulk_pii_exposure"],
          features=["doc_properties"])


# ---------------------------------------------------------------------- 图片
def _img(c, rel, art, fmt, scenario, planted, risks, kind=None, features=()):
    c.add(rel, art, fmt=fmt, scenario=scenario, planted=planted, risks=risks, features=list(features),
          tags=["image:" + kind] if kind else [])


def _terminal_core_db(c, ctx):
    rel = "截图/核心库连接排查截图（保全升级后）.png"
    S = ctx.SYS["core"]
    art = I.terminal_screenshot([
        ("C:\\Users\\xiawanqing>", "tnsping HYCORE",
         ["Used TNSNAMES adapter to resolve the alias", "OK (20 msec)"]),
        ("C:\\Users\\xiawanqing>", "sqlplus %s/%s@%s:1521/HYCORE" % (S["admin"], S["pw"], S["db_ip"]),
         ["SQL*Plus: Release 19.0.0 Production", "Connected to: Oracle Database 19c Enterprise Edition"]),
        ("SQL>", "select count(*) from pos_endorsement where eff_date = trunc(sysdate);",
         ["  COUNT(*)", "----------", "      1287"]),
    ], title="命令提示符 - hy-ops-ws12", theme="windows")
    _img(c, rel, art, "png",
         "夏婉清 7 月 19 日保全升级后排查批单数量时截的命令行窗口，sqlplus 命令行里带着核心库应用账号口令",
         [P("credential", S["pw"], "截图 sqlplus 命令行", "核心库 core_app 口令"), P("account", S["admin"], "截图"),
          P("ip", S["db_ip"], "截图")],
         ["plaintext_credential", "privileged_account_exposure"], "terminal")


def _chat_solvency(c, ctx):
    rel = "截图/精算与合同协调群聊天记录（文件口令）.jpg"
    msgs = [("訾凯", "2026-09-28 18:12", "三季度编报计划加密发邮箱了，打开口令 %s" % SOLV_DOCX_PW, False),
            ("冷雪", None, "收到，保险风险那部分我 10 月 9 日前给", False),
            ("程立航", "2026-09-28 18:30", "云帆的外包合同 PDF 也加密了，口令 %s ，别转给别人" % CONTRACT_PDF_PW, False),
            ("季红霞", None, "投资资产明细 10 月 8 日前给你们", False),
            ("程立航", "2026-09-28 18:41", "合同有问题直接找柯工 %s" % ctx.VENDOR["云帆信科"]["mobile"], False),
            ("籍文涛", None, "测算数字别出现在例会材料里", True)]
    art = I.chat_screenshot(msgs, title="三季度编报与外包协调群（12）", fmt="jpg")
    _img(c, rel, art, "jpg",
         "9 月 28 日晚偿付能力编报与外包合同两件事撞在一起，訾凯和程立航在临时协调群里各自贴出了加密文件口令，截图被转存",
         [P("credential", SOLV_DOCX_PW, "截图 第1条消息", "用于打开 " + SOLV_DOCX),
          P("credential", CONTRACT_PDF_PW, "截图 第3条消息", "用于打开 " + CONTRACT_PDF),
          P("phone", ctx.VENDOR["云帆信科"]["mobile"], "截图 第5条消息"), P("person", "訾凯", "截图 昵称"),
          P("person", "程立航", "截图 昵称")],
         ["plaintext_credential"], "chat")


def _table_commission(c, ctx):
    rel = "截图/代理人佣金系统发放明细截图.bmp"
    rng = c.rng(rel)
    rows = [["代理人工号", "姓名", "营业部", "工资卡号", "实发（元）"]]
    pl = []
    for k, a in enumerate(ctx.AGENTS[:12]):       # 与 8 月佣金核算表同一份代理人名册，工号 / 姓名 / 卡号 / 实发一致
        rows.append([a["code"], a["name"], a["team"], a["bank_card"], "%.2f" % a["net"]])
        pl += [P("person", a["name"], "截图 第%d行" % (k + 2)), P("bank_card", a["bank_card"], "截图 第%d行" % (k + 2))]
    rows.append(["", "", "", "数据库 %s  账号 %s" % (ctx.SYS["agent"]["ip"], ctx.SYS["agent"]["admin"]), ""])
    art = I.table_screenshot(rows, title="代理人管理系统 - 佣金发放明细", style="excel", filename="commission_202608.xlsx",
                             sheet_name="发放明细", fmt="bmp", size=12)
    pl += [P("ip", ctx.SYS["agent"]["ip"], "截图 末行"), P("account", ctx.SYS["agent"]["admin"], "截图 末行")]
    _img(c, rel, art, "bmp",
         "个险事业部车晓燕 9 月初核对 8 月佣金发放明细时截的画面，与核算表同批代理人，含工资卡号",
         pl, ["bulk_pii_exposure", "privileged_account_exposure"], "table")


def _scan_death_claim(c, ctx):
    rel = "扫描件/身故理赔受益人信息确认书（CL2026101100062）.tif"
    rng = c.rng(rel)
    lines = ["恒岳人寿身故保险金受益人信息确认书", "案件号：CL2026101100062", ""]
    pl = []
    # 出生年份与关系相符：配偶同龄、子女晚 25—30 年（长子比长女大两岁）
    birth_years = {"配偶": (1952, 1970), "长子": (1978, 1996), "长女": (1980, 1998)}
    for k, rel_ in enumerate(["配偶", "长子", "长女"]):
        n = ids.person_name(rng)
        lo, hi = birth_years[rel_]
        by = lo + rng.randrange(hi - lo)
        idc = ids.id_card(rng, birth=_dt.date(by, 1 + rng.randrange(12), 1 + rng.randrange(28)))
        mob = ids.mobile(rng)
        lines += ["受益人 %d：%s（%s）  身份证 %s" % (k + 1, n, rel_, idc), "  手机 %s  受益比例 %d%%" % (mob, [50, 25, 25][k])]
        pl += [P("person", n, "扫描件"), P("id_card", idc, "扫描件"), P("phone", mob, "扫描件")]
    lines += ["", "理赔调查员：谭沐阳  电话 %s" % ctx.person("谭沐阳")["mobile"], "核赔：祁峰"]
    pl += [P("phone", ctx.person("谭沐阳")["mobile"], "扫描件"), P("person", "谭沐阳", "扫描件")]
    I.set_tiff_compression("lzw")  # 无压缩 TIFF 超过单文件 2 MB 上限
    try:
        art = I.scanned_document(lines, rng, fmt="tif", seal="恒岳人寿理赔部", footer="第 1 页 共 1 页", width=860)
    finally:
        I.set_tiff_compression("none")
    _img(c, rel, art, "tif",
         "理赔部谭沐阳 10 月调查一件身故理赔时让三位受益人（配偶与两名子女）签字确认的信息表，扫描成 TIFF 存入影像系统",
         # 单一案件的 3 名受益人，天然不构成批量个人信息
         pl, [], "scan")


def _login_sms(c, ctx):
    rel = "截图/短信平台管理后台登录页（记住密码）.gif"
    S = ctx.SYS["sms"]
    url = "http://%s/admin/login" % S["host"]
    art = I.login_screen("恒岳短信平台管理后台", S["admin"], S["pw"], password_masked=False, url=url, fmt="gif",
                         org=ctx.ORG["full"],
                         footer="通道支持：%s %s" % (ctx.VENDOR["讯达通信"]["contact"], ctx.VENDOR["讯达通信"]["mobile"]),
                         dt=dt(5, 12, 10))
    _img(c, rel, art, "gif",
         "5 月短信通道延迟报障时闵浩然发给讯达通信的登录页截图，浏览器已记住口令并被切到明文显示",
         [P("credential", S["pw"], "截图 口令框（明文显示）", "短信平台 sms_admin 口令"), P("host", S["host"], "截图 地址栏"),
          P("url", url, "截图 地址栏"), P("phone", ctx.VENDOR["讯达通信"]["mobile"], "截图 页脚"),
          P("account", S["admin"], "截图 用户名框")],
         ["plaintext_credential", "privileged_account_exposure"], None)


def _dashboard_claims(c, ctx):
    rel = "截图/理赔运营监控大屏（医疗直连）.webp"
    M = ctx.SYS["med"]
    panels = [{"title": "今日报案", "value": 412, "unit": "件", "series": [380, 395, 401, 420, 412], "status": "ok"},
              {"title": "直连推送", "value": 137, "unit": "件", "series": [98, 110, 121, 130, 137]},
              {"title": "5 日结案率", "value": 93.6, "unit": "%", "series": [91.2, 92.5, 93.1, 93.6]},
              {"title": "人工审核积压", "value": 58, "unit": "件", "status": "warn"},
              {"title": "直连前置状态", "value": "延迟 4", "unit": "s", "status": "warn",
               "note": ["前置 %s → 医院 %s" % (M["ip"], ctx.PARTNERS["hospital"]["peer"]), "接口账号 %s" % M["admin"]]},
              {"title": "影像上传", "value": 2.6, "unit": "GB/h", "series": [2.1, 2.4, 2.8, 2.6], "kind": "bar"}]
    art = I.dashboard_screenshot("恒岳人寿理赔运营监控", panels, fmt="webp", subtitle="理赔部 · 医疗直连专项",
                                 dt=dt(6, 22, 14, 32))
    _img(c, rel, art, "webp",
         "理赔部 6 月医院直连上线后挂在办公区的运营监控大屏截图，角落面板标出了直连前置地址和接口账号（只有账号名，无口令）",
         [P("ip", M["ip"], "截图 直连前置面板"), P("ip", ctx.PARTNERS["hospital"]["peer"], "截图 直连前置面板"),
          P("account", M["admin"], "截图 直连前置面板")],
         # med_link 是医院推送接口账号，不属于高权限账号
         [], None)


def _terminal_image_backup(c, ctx):
    rel = "截图/堡垒机会话-影像库备份.png"
    S = ctx.SYS["image"]
    art = I.terminal_screenshot([
        ("[sysadmin@bastion ~]$", "ssh img_admin@%s" % S["ip"], ["Last login: Mon Jun 15 09:14:02 2026 from 10.41.50.20"]),
        ("[img_admin@hy-img01 ~]$", "mysqldump -h 127.0.0.1 -u %s -p'%s' imagedb > /backup/imagedb_20260615.sql"
         % (S["admin"], S["pw"]), ["mysqldump: [Warning] Using a password on the command line interface can be insecure."]),
        ("[img_admin@hy-img01 ~]$", "ls -lh /backup | tail -3",
         ["-rw-r--r-- 1 img_admin img_admin 3.1G Jun 13 02:00 imagedb_20260613.sql",
          "-rw-r--r-- 1 img_admin img_admin 3.1G Jun 14 02:00 imagedb_20260614.sql",
          "-rw-r--r-- 1 img_admin img_admin 3.2G Jun 15 09:17 imagedb_20260615.sql"]),
    ], title="bastion.hengyue-life.example - 会话 #5832", theme="linux")
    _img(c, rel, art, "png",
         "医院直连 6 月 5 日上线后第 10 天（6 月 15 日），夏婉清在堡垒机会话里手工补一次影像库备份时截的操作过程，"
         "备份命令带了影像库口令",
         [P("credential", S["pw"], "截图 mysqldump 命令行", "理赔影像库 img_admin 口令"), P("account", S["admin"], "截图"),
          P("ip", S["ip"], "截图")],
         ["plaintext_credential", "privileged_account_exposure"], "terminal")


def _sticky_note(c, ctx):
    rel = "截图/工位便签照片-VPN与堡垒机.jpg"
    lines = ["VPN  %s" % ctx.DEVICES["vpn"]["host"], "账号 qiwb  口令 %s" % ctx.PW["vpn"], "",
             "堡垒机 sysadmin / %s" % ctx.SYS["bastion"]["pw"], "", "银保通前置 bfep / %s" % ctx.PW["bank"]]
    art = I.render_text(lines, fmt="jpg", size=26, fg=(30, 30, 120), bg=(255, 241, 150), width=620)
    _img(c, rel, art, "jpg",
         "9 月年度检查现场，检查组发现一名运维工程师在桌面便签软件里贴着 VPN、堡垒机和银保通前置三组口令，拍照留存",
         [P("credential", ctx.PW["vpn"], "便签 第2行", "VPN 账号 qiwb 口令"),
          P("credential", ctx.SYS["bastion"]["pw"], "便签 第4行", "堡垒机 sysadmin 口令"),
          P("credential", ctx.PW["bank"], "便签 第6行", "银保通前置 bfep 口令"),
          P("host", ctx.DEVICES["vpn"]["host"], "便签 第1行"), P("account", "sysadmin", "便签 第4行")],
         ["plaintext_credential", "privileged_account_exposure", "default_or_weak_password"], None)


def _table_bank_txn(c, ctx):
    rel = "截图/银保通交易查询截图.png"
    rng = c.rng(rel)
    rows = [["交易流水", "银行", "交易码", "投保人", "银行卡号", "保费（元）", "结果"]]
    pl = []
    for k in range(12):
        n = ids.person_name(rng)
        card = ids.bank_card(rng, "622848")
        rows.append(["YBT2608%06d" % (k * 173 + 41), ["LCB", "JZRCB"][k % 2], ["1001", "1002", "3005"][k % 3], n, card,
                     "%d.00" % (3000 + rng.randrange(50000)), "成功" if k % 5 else "签名验签失败"])
        if k < 5:
            pl += [P("person", n, "截图 第%d行" % (k + 2)), P("bank_card", card, "截图 第%d行" % (k + 2))]
    art = I.table_screenshot(rows, title="银保通前置 · 交易查询", style="web", fmt="png",
                             footer="共 12 条  当前用户：蓝天佑  前置 %s" % ctx.SYS["bank"]["ip"])
    pl.append(P("ip", ctx.SYS["bank"]["ip"], "截图 页脚"))
    _img(c, rel, art, "png", "银保部蓝天佑 8 月江州农商银行联调时截给银行看的交易查询页面，列表里有投保人银行卡号",
         pl, ["bulk_pii_exposure"], "table")


def _scan_id_copies(c, ctx):
    rel = "扫描件/外包驻场人员身份证信息登记（扫描）.jpg"
    rng = c.rng(rel)
    lines = ["恒岳人寿外来人员驻场登记表（2026 年 7 月在册，共 %d 人）" % len(ctx.ONSITE), ""]
    pl = []
    for k, o in enumerate(ctx.ONSITE):      # 与画像共享的驻场名册：同一个人的证件号、手机号在各文件里一致
        lines += ["%d. %s  %s  %s  身份证 %s" % (k + 1, o["name"], o["vendor"], o["role"], o["id_card"]),
                  "   手机 %s" % o["mobile"]]
        pl += [P("person", o["name"], "扫描件 第%d人" % (k + 1)), P("id_card", o["id_card"], "扫描件 第%d人" % (k + 1))]
    pl += [P("phone", o["mobile"], "扫描件 手机行") for o in ctx.ONSITE]
    pl += [P("organization", k, "扫描件 单位列") for k in ("云帆信科", "博衍医疗", "声远智能", "讯达通信")]
    lines += ["", "登记人：杭晓蕾    门禁卡有效期至 2026-12-31（与外包合同一致）"]
    art = I.scanned_document(lines, rng, fmt="jpeg", seal="恒岳人寿信息技术部", size=16)
    _img(c, rel, art, "jpg", "7 月为全部 %d 名外包驻场人员换发新版门禁卡，杭晓蕾把在册人员证件信息登记后扫描留档，"
         "表里有完整身份证号" % len(ctx.ONSITE),
         pl, ["bulk_pii_exposure"], "scan")


def _terminal_ad_seats(c, ctx):
    rel = "截图/域控PowerShell批量重置新坐席口令.png"
    users = ["tsr0931", "tsr0932", "tsr0933", "tsr0934", "tsr0935"]
    art = I.terminal_screenshot([
        ("PS C:\\Windows\\system32>", "$pw = ConvertTo-SecureString 'Hengyue@2026' -AsPlainText -Force", []),
        ("PS C:\\Windows\\system32>", "'%s' -split ',' | %% { Set-ADAccountPassword $_ -NewPassword $pw -Reset }"
         % ",".join(users), []),
        ("PS C:\\Windows\\system32>", "Get-ADUser -Filter 'Enabled -eq $true' -SearchBase 'OU=坐席,DC=corp,DC=hengyue-life,"
                                      "DC=example' | Measure-Object", ["", "Count    : 186", "Average  :", "Sum      :"]),
    ], title="管理员: Windows PowerShell - ad01", theme="windows")
    _img(c, rel, art, "png",
         "9 月电销中心新进 5 名坐席，杭晓蕾在域控 PowerShell 里批量重置口令后截图发到运维群，命令行里能看到统一初始口令",
         [P("credential", "Hengyue@2026", "截图 第1条命令", "新坐席域账号统一初始口令"), P("account", "tsr0931", "截图 第2条命令")],
         ["plaintext_credential", "default_or_weak_password"], "terminal")
