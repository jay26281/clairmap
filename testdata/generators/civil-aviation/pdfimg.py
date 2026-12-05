"""PDF 与图片：航材采购合同（加密）、测评摘要（URI）、值机终端补丁指引（Launch / UNC）、工卡扫描件、外委 VPN 清单、各类截图。"""
from __future__ import annotations

import datetime as _dt

from fmtkit import ids
from fmtkit import images as I
from fmtkit.pdf import PdfBuilder

from ._util import CHECK_DOCX, CHECK_DOCX_PW, MARK, PARTS_PDF, PARTS_PDF_PW, P, dt


def build(c, ctx):
    _parts_contract(c, ctx)
    _assessment_summary(c, ctx)
    _kiosk_patch_guide(c, ctx)
    _nonroutine_card_scan(c, ctx)
    _contractor_vpn_list(c, ctx)
    _terminal_dcsfe(c, ctx)
    _chat_ccheck(c, ctx)
    _table_qar_params(c, ctx)
    _scan_umnr(c, ctx)
    _login_baggage(c, ctx)
    _dashboard_otp(c, ctx)
    _terminal_mro_export(c, ctx)
    _sticky_dispatch(c, ctx)
    _table_baggage_web(c, ctx)
    _scan_ramp_pass(c, ctx)
    _terminal_crew_reset(c, ctx)


# ---------------------------------------------------------------------- PDF
def _parts_contract(c, ctx):
    rng = c.rng(PARTS_PDF)
    V = ctx.VENDOR["衡宇航材"]
    uscc_v = ids.uscc(rng)
    card = ids.bank_card(rng, "621483")
    buyer = ctx.person("舒雅")
    b = PdfBuilder()
    b.info(title="2026年度航材采购合同", author="舒雅", subject="航材采购与AOG保障", keywords="航材;合同;" + MARK,
           created=dt(3, 6, 15), Company=ctx.ORG["full"])
    b.heading("2026 年度航材采购合同", 1)
    b.paragraph("合同编号：QY-HC-2026-017")
    b.paragraph("买方：%s，统一社会信用代码 %s，地址 %s。" % (ctx.ORG["full"], c.man.doc["organization"]["uscc"], ctx.ORG["addr"]))
    b.paragraph("卖方：%s，统一社会信用代码 %s。" % (V["name"], uscc_v))
    b.heading("第一条 标的与适用机型", 2)
    b.paragraph("卖方按买方月度航材计划供应 NX320、WX350 两型飞机的消耗件与周转件，含刹车组件、机轮轮胎、各类滤芯、"
                "客舱应急设备及 APU 附件。周转件必须随附适航批准标签，消耗件需提供原厂合格证或经批准的分销商证书。")
    b.table([["类别", "年度预估金额（万元）", "交付时限", "质保"],
             ["刹车组件与轮胎", "1860", "计划件 7 日 / AOG 件 12 小时", "按原厂"],
             ["滤芯与密封件", "420", "计划件 5 日", "12 个月"],
             ["客舱应急设备", "315", "计划件 10 日", "24 个月"],
             ["APU 附件（周转）", "980", "AOG 件 24 小时", "按送修厂"]], col_widths=[120, 120, 150, 80])
    b.heading("第二条 AOG 响应", 2)
    b.paragraph("飞机因缺件停场（AOG）时，买方维修控制中心通过航材管理系统 %s 下发 AOG 订单，卖方 7×24 小时值班电话须在 30 分钟内"
                "回复可供件位置与预计到场时间，澜州云栖机场 4 小时内到件，外站 12 小时内到件。" % ctx.SYS["parts"]["host"])
    b.page()
    b.heading("第三条 价格与结算", 2)
    b.paragraph("单价按附件一价目表执行，年度内不调价；AOG 加急运费由卖方承担。买方每月 20 日核对上月入库单后付款至卖方账户："
                "开户行 澜州市临港支行，户名 %s，账号 %s。" % (V["name"], card))
    b.heading("第四条 系统对接", 2)
    b.paragraph("卖方通过分配的供应商账号 hy_supplier 登录航材管理系统查询需求计划与入库状态，接口联调时间为 2026 年 4 月，"
                "对接人为卖方 %s。" % V["contact"])
    b.heading("第五条 联系人", 2)
    b.table([["", "姓名", "手机", "邮箱"],
             ["买方", "舒雅", buyer["mobile"], buyer["email"]],
             ["卖方", V["contact"], V["mobile"], "fanqs@" + V["domain"]]], col_widths=[50, 80, 120, 200])
    b.paragraph("合同期内衡宇航材按穹翼航空机队 NX320 24 架、WX350 6 架的维修计划备货，周转件 AOG 时 4 小时内从澜州云栖寄售库发出。")
    art = b.build(user_password=PARTS_PDF_PW, owner_password="Qy-Owner#Hc26", encryption="aes128", permissions=["print"])
    c.add(PARTS_PDF, art, fmt="pdf", password=PARTS_PDF_PW,
          scenario="航材计划员舒雅 3 月与衡宇航材签订的年度航材采购合同电子版，按合同管理办法加密后发给财务和机务工程部",
          planted=[P("uscc", uscc_v, "第1页 卖方信息"), P("bank_card", card, "第2页 第三条"),
                   P("organization", V["name"], "第1页 卖方"), P("person", V["contact"], "第2页 联系人表"),
                   P("phone", V["mobile"], "第2页 联系人表"), P("phone", buyer["mobile"], "第2页 联系人表"),
                   P("account", "hy_supplier", "第2页 第四条"), P("host", ctx.SYS["parts"]["host"], "第1页 第二条"),
                   P("domain", V["domain"], "第2页 联系人表 邮箱")],
          risks=[], features=["password_required", "doc_properties"])


def _assessment_summary(c, ctx):
    rel = "安全监察/2025年度旅客服务信息系统等保测评报告（摘要）.pdf"
    S = ctx.SYS
    b = PdfBuilder()
    b.info(title="订座离港等五套旅客服务系统等保三级测评摘要（2025）", author="栾欣", keywords="等保;旅客服务;" + MARK,
           created=dt(1, 23, 10))
    b.heading("订座、离港、常旅客、行李查询、官网 App 五套系统等保三级测评摘要", 1)
    b.paragraph("测评对象：订座与电子客票系统、离港系统接口（离港前置）、常旅客系统、行李查询系统及官网与 App 后端，"
                "整体定级第三级。现场测评时间 2025 年 12 月 1 日至 12 月 12 日，测评机构为民航行业网络安全测评中心（虚构）。")
    b.heading("一、总体结论", 2)
    b.paragraph("五套系统按一个测评项目出具结论“基本符合”，得分 76.2；39 个问题里有 5 个高风险，其中两项落在离港前置机和自助值机机，涉及旅客证件号导出的问题最多。")
    b.heading("二、高风险问题", 2)
    hi = [["编号", "问题", "涉及资产", "整改要求"],
          ["H-01", "离港前置机数据库 dcsadmin 口令与柜台终端本地管理员口令相同", "%s（%s）" % (S["dcs"]["host"], S["dcs"]["ip"]),
           "2026 年 9 月割接时分离"],
          ["H-02", "自助值机机使用厂家默认维护口令 %s" % ctx.PW["kiosk"], "自助值机机 %s" % ctx.NET["kiosk"], "逐台修改"],
          ["H-03", "常旅客系统合作方接口未做来源限制，可批量查询会员手机号", "%s（%s）" % (S["ffp"]["host"], S["ffp"]["ip"]),
           "增加白名单与频控"],
          ["H-04", "订座系统导出旅客名单无审批，导出文件落地在个人电脑", S["pss"]["host"], "导出走审批并加水印"],
          ["H-05", "App 后端调试接口未关闭，返回会员完整证件号", "%s（%s）" % (S["web"]["host"], S["web"]["ip"]), "关闭并脱敏"]]
    b.table(hi, col_widths=[40, 200, 130, 100], size=9)
    b.page()
    b.heading("三、中风险问题（节选）", 2)
    mids = ["机场接入路由器 SNMP 只读团体名为 public", "行李查询系统管理后台可从互联网直接访问", "外委单位 VPN 账号共用一个初始口令",
            "ACARS 网关管理口启用 Telnet", "运控系统数据库备份文件未加密", "堡垒机会话录像保存不足 6 个月",
            "旅客名单类报表未设置文件级水印", "值机柜台终端开机自动登录", "QAR 原始数据上云归档未做访问审计",
            "电子客票退改签日志未接入日志审计平台", "App 短信验证码接口缺少图形验证", "离港前置机操作系统补丁滞后两个季度",
            "应急预案未覆盖离港系统长时间中断后的手工值机切换"]
    for k, m in enumerate(mids, 1):
        b.paragraph("M-%02d  %s" % (k, m), size=10)
    b.heading("四、复测安排", 2)
    b.paragraph("各系统责任部门 2026 年 6 月底前完成整改，由安全监察部栾欣（%s）汇总后提交复测申请。报告全文见测评门户：" %
                ctx.person("栾欣")["email"])
    url = "https://assess.qiongyi-air.example/report/2025/PSS-DJCP-1201"
    b.link(text=url, uri=url)
    art = b.build()
    c.add(rel, art, fmt="pdf",
          scenario="安全监察部栾欣 1 月从测评机构正式报告整理的旅客服务系统等保测评摘要，高风险表里点名了离港前置机和自助值机机的口令问题",
          planted=[P("host", S["dcs"]["host"], "第1页 高风险表 H-01"), P("ip", S["dcs"]["ip"], "第1页 高风险表 H-01"),
                   P("credential", ctx.PW["kiosk"], "第1页 高风险表 H-02", "自助值机机厂家默认维护口令"),
                   P("cidr", ctx.NET["kiosk"], "第1页 高风险表 H-02"), P("ip", S["ffp"]["ip"], "第1页 高风险表 H-03"),
                   P("host", S["web"]["host"], "第1页 高风险表 H-05"), P("url", url, "第2页 末尾链接"),
                   P("email", ctx.person("栾欣")["email"], "第2页 四"), P("person", "栾欣", "第2页 四")],
          risks=["default_or_weak_password", "external_reference_honeytoken", "password_reuse", "plaintext_credential"],
          features=["pdf_uri_action", "doc_properties"])


def _kiosk_patch_guide(c, ctx):
    rel = "离港系统/值机柜台终端与自助值机机补丁更新指引.pdf"
    share = r"\\fs02.corp.qiongyi-air.example\soft\cuss\2026Q3\kiosk_patch_silent.cmd"
    bp = r"\\fs02.corp.qiongyi-air.example\soft\cupps\bagtag_printer_fw_4.12.exe"
    b = PdfBuilder()
    b.info(title="值机柜台终端与自助值机机补丁更新指引", author="窦立伟", keywords="补丁;自助值机;" + MARK, created=dt(8, 18, 14))
    b.heading("值机柜台终端与自助值机机补丁更新指引（2026 年 8 月）", 1)
    b.paragraph("适用范围：澜州云栖机场 T2 航站楼穹翼航空值机岛 36 台柜台终端、18 台自助值机机及行李牌打印机。"
                "补丁窗口安排在当日最后一班离港航班关闭柜台之后，凌晨 5 点前必须恢复。")
    b.heading("一、准备", 2)
    steps = ["与地面服务部值班主任确认次日首班航班值机开放时间，预留至少 90 分钟恢复与验证时间。",
             "在离港前置机 %s（%s）上确认当日航班已全部关闭，离港数据已同步至托管方。" % (ctx.SYS["dcs"]["host"], ctx.SYS["dcs"]["ip"]),
             "准备 2 台已打好补丁的备用柜台终端，故障时直接替换，不在现场排查。"]
    for k, s in enumerate(steps, 1):
        b.paragraph("%d. %s" % (k, s))
    b.heading("二、执行", 2)
    b.paragraph("在机场运维笔记本上打开本 PDF，点击下面的链接即可直接运行自助值机机补丁脚本（脚本会逐台远程登录）：")
    b.launch(text=share, path=share, params="/all /noreboot")
    b.paragraph("行李牌打印机固件升级程序：")
    b.launch(text=bp, path=bp)
    b.paragraph("脚本以自助值机机维护账号 kioskmaint 运行，出现口令提示时请致电信息技术部离港值班 0573-6630718。")
    b.heading("三、验证与回退", 2)
    b.paragraph("每台设备完成后打印一张测试登机牌和一张测试行李牌，条码可被闸机识读即为通过。补丁兼容性与厂家公告见：")
    u = "https://wiki.qiongyi-air.example/dcs/kiosk-patch-compat"
    b.link(text=u, uri=u)
    b.page()
    b.heading("附：本次补丁与固件清单", 2)
    b.table([["编号", "类别", "适用设备", "厂家确认"]] +
            [["QY-KP-2026-%03d" % k, ["操作系统", "CUSS 中间件", "打印机固件"][k % 3], "自助值机机" if k % 2 else "柜台终端",
              "已确认" if k % 5 else "待确认"] for k in range(1, 17)], col_widths=[110, 100, 110, 90])
    art = b.build()
    c.add(rel, art, fmt="pdf",
          scenario="离港系统管理员窦立伟 8 月为航站楼值机设备打补丁写的操作指引，Launch 链接直接指向文件服务器上的批量补丁脚本",
          planted=[P("url", share, "第1页 二、执行（Launch 动作）"), P("url", bp, "第1页 Launch 动作"),
                   P("url", u, "第1页 三、验证与回退"), P("ip", ctx.SYS["dcs"]["ip"], "第1页 一、准备"),
                   P("account", "kioskmaint", "第1页 二、执行"), P("phone", "0573-6630718", "第1页 二、执行"),
                   P("host", "fs02.corp.qiongyi-air.example", "第1页 Launch 路径")],
          risks=["external_reference_honeytoken", "privileged_account_exposure"],
          features=["pdf_launch_action", "pdf_uri_action", "unc_path", "doc_properties"])


def _nonroutine_card_scan(c, ctx):
    rel = "机务工程/B-Q306 C检非例行工卡NRC-B306-C2-0052（扫描件）.pdf"
    rng = c.rng(rel)
    lines = ["穹翼航空 非例行工作单（NRC）", "编号：NRC-B306-C2-0052    飞机：B-Q306（NX320）", "",
             "发现：左主起落架舱后壁板 STA 1180 处腐蚀，面积约 35×20 mm",
             "发现人：裴志刚    发现日期：2026 年 8 月 11 日",
             "处理：按结构修理手册打磨去除腐蚀，测量剩余厚度后涂防腐底漆", "",
             "外委执行：翼维航空 卓文亮  手机 %s" % ctx.VENDOR["翼维航空"]["mobile"],
             "工时：6.5    航材：底漆 1 套",
             "系统录入：机务维修系统 %s / %s（现场共用）" % (ctx.SYS["mro"]["admin"], ctx.PW["mro"]),
             "检验员：阎振宇  手机 %s" % ctx.person("阎振宇")["mobile"]]
    scan = I.scanned_document(lines, rng, fmt="jpeg", seal="穹翼航空机务工程部")
    lines2 = ["非例行工作单（NRC）续页", "编号：NRC-B306-C2-0052", "",
              "测量记录：打磨后剩余厚度 1.72 mm，在手册允许范围内",
              "防腐处理完成时间：2026 年 8 月 12 日 16:40", "",
              "工作者签名：卓文亮    检验员签名：阎振宇",
              "工程评估：鲁国强    结论：可放行，列入下次 A 检复查项"]
    scan2 = I.scanned_document(lines2, rng, fmt="jpeg")
    b = PdfBuilder(footer=False)
    b.info(title="B-Q306 C检非例行工卡（扫描件）", author="扫描仪 HGR-SCN-01", keywords="NRC;扫描件;" + MARK,
           created=dt(8, 13, 9))
    b.image_page(scan.data, ocr_text=scan.meta["ocr_lines"])
    b.image_page(scan2.data, ocr_text=scan2.meta["ocr_lines"])
    art = b.build()
    c.add(rel, art, fmt="pdf", ocr_text=list(scan.meta["ocr_lines"]) + list(scan2.meta["ocr_lines"]),
          scenario="机库资料室 8 月 13 日扫描归档的 B-Q306 C 检非例行工卡，外委人员在系统录入栏手写了机务维修系统共用账号口令",
          planted=[P("credential", ctx.PW["mro"], "扫描图片 系统录入行", "机务维修系统现场共用账号口令"),
                   P("account", ctx.SYS["mro"]["admin"], "扫描图片 系统录入行"),
                   P("person", "裴志刚", "扫描图片"), P("person", "卓文亮", "扫描图片"), P("person", "阎振宇", "扫描图片"),
                   P("phone", ctx.VENDOR["翼维航空"]["mobile"], "扫描图片"), P("phone", ctx.person("阎振宇")["mobile"], "扫描图片")],
          risks=["plaintext_credential", "password_reuse", "privileged_account_exposure"],
          features=["image_only_pdf", "embedded_image_ocr", "doc_properties"], tags=["image:scan"])


def _contractor_vpn_list(c, ctx):
    rel = "机场VPN/外委单位机场VPN账号开通清单（2026年8月）.pdf"
    b = PdfBuilder(landscape=True)
    b.info(title="外委单位机场VPN账号开通清单", author="霍明", keywords="VPN;外委;" + MARK, created=dt(8, 1, 16))
    b.heading("外委单位机场 VPN 账号开通清单（C 检与离港割接专用，有效期至 2026-09-30）", 1)
    V = ctx.VENDOR
    acc = [("yiwei-zwl", V["翼维航空"]["contact"], "翼维航空", V["翼维航空"]["mobile"], "10.101.40.10, 10.101.40.30"),
           ("yiwei-zwl2", "夜班工程师（翼维）", "翼维航空", V["翼维航空"]["mobile"], "10.101.40.10"),
           ("yunheng-dmx", V["云衡航信"]["contact"], "云衡航信", V["云衡航信"]["mobile"], "10.101.50.0/24"),
           ("yunheng-dmx2", "驻场备份账号（云衡）", "云衡航信", V["云衡航信"]["mobile"], "10.101.50.0/24"),
           ("xingzhou-yzq", V["星舟数据"]["contact"], "星舟数据", V["星舟数据"]["mobile"], "10.101.40.30"),
           ("yuncheng-hws", V["云程数据链"]["contact"], "云程数据链", V["云程数据链"]["mobile"], "10.101.30.40")]
    rng = c.rng(rel)
    rows = [["账号", "初始口令", "姓名 / 用途", "单位", "手机", "单位邮箱", "可访问地址"]]
    phones = []
    for i, a in enumerate(acc):
        if i % 2 == 0:
            mob = a[3]
        else:
            mob = ids.mobile(rng)          # 备份账号使用各自值班手机
        phones.append(mob)
        mail_local = a[0].replace("-", ".")
        mail = mail_local + "@" + V[a[2]]["domain"] if i % 2 == 0 else "noc@" + V[a[2]]["domain"]
        rows.append([a[0], ctx.PW["vpn"], a[1], a[2], mob, mail, a[4]])
    b.table(rows, col_widths=[80, 80, 85, 65, 90, 210, 120], size=9)
    b.paragraph("说明：账号按“主账号 + 备份账号”发放，C 检 26 天倒班使用；首次登录不强制修改口令。"
                "VPN 地址 %s（%s），客户端配置文件见信息技术部共享目录。" %
                (ctx.DEVICES["vpn"]["host"], ctx.DEVICES["vpn"]["ip"]))
    b.paragraph("开通人：信息技术部 霍明    审批：冉思远")
    b.page()
    b.heading("访问用途", 2)
    use = {"翼维航空": "B-Q306 C 检期间录入工卡与查询 QAR 数据", "云衡航信": "离港前置机迁移割接与值机终端运维",
           "星舟数据": "QAR 译码平台升级", "云程数据链": "ACARS 网关报文路由调整"}
    for key in ("翼维航空", "云衡航信", "星舟数据", "云程数据链"):
        a = next(x for x in acc if x[2] == key)
        b.paragraph("%s：%s，用于%s。" % (key, a[4], use[key]))
    art = b.build()
    pl = [P("credential", ctx.PW["vpn"], "第1页 表格 初始口令列", "外委单位机场 VPN 统一初始口令")]
    pl += [P("account", a[0], "第1页 表格") for a in acc] + [P("phone", m, "第1页 表格 手机列") for m in phones]
    pl += [P("email", r[5], "第1页 表格 邮箱列") for r in rows[1:]]
    pl += [P("person", a[1], "第1页 表格") for a in (acc[0], acc[2], acc[4], acc[5])] + \
          [P("cidr", "10.101.50.0/24", "第1页 表格"), P("host", ctx.DEVICES["vpn"]["host"], "第1页 说明")]
    c.add(rel, art, fmt="pdf",
          scenario=("C 检和离港割接同时进入准备期，8 月 1 日霍明给翼维、云衡、星舟、云程四家开了 6 个机场 VPN 账号"
                   "（每家主账号加备份账号，倒班使用），从管理台导出的开通清单 PDF 发给各家联系人，初始口令全部一样，"
                   "有效期 9 月 30 日（后经延期申请延至 10 月 31 日）"),
          planted=pl, risks=["plaintext_credential", "default_or_weak_password", "password_reuse", "bulk_pii_exposure"],
          features=["doc_properties"])


# ---------------------------------------------------------------------- 图片
def _img(c, rel, art, fmt, scenario, planted, risks, kind=None, features=()):
    c.add(rel, art, fmt=fmt, scenario=scenario, planted=planted, risks=risks, features=list(features),
          ocr_text=list(art.meta["ocr_lines"]), tags=["image:" + kind] if kind else [])


def _terminal_dcsfe(c, ctx):
    rel = "截图/离港前置机数据库连接排查.png"
    S = ctx.SYS["dcs"]
    art = I.terminal_screenshot([
        ("[root@lzy-dcsfe01 ~]#", "su - oracle -c \"sqlplus %s/%s@DCSFE\"" % (S["admin"], S["pw"]),
         ["SQL*Plus: Release 19.0.0.0.0 - Production", "Connected to:", "Oracle Database 19c Enterprise Edition"]),
        ("SQL>", "select flt_no, count(*) from dcs_pax where flt_date = date '2026-07-18' group by flt_no;",
         ["FLT_NO   COUNT(*)", "-------- --------", "QY1203        168", "QY1207        171", "QY1215        159"]),
        ("SQL>", "select sid, status from v$session where username = 'CKIOP' and rownum < 3;",
         ["   SID STATUS", "------ --------", "   311 INACTIVE", "   402 ACTIVE"]),
    ], title="root@lzy-dcsfe01: ~ （SecureCRT）", theme="linux")
    _img(c, rel, art, "png",
         "离港系统管理员窦立伟 7 月 18 日大面积延误当晚排查值机慢时截的离港前置机终端，sqlplus 命令行带着 dcsadmin 口令",
         [P("credential", S["pw"], "截图 sqlplus 命令行", "离港前置库 dcsadmin 口令"), P("account", S["admin"], "截图"),
          P("host", S["host"], "截图 提示符")],
         ["plaintext_credential", "privileged_account_exposure", "password_reuse"], "terminal")


def _chat_ccheck(c, ctx):
    rel = "截图/机务C检协调群聊天记录（文件口令）.jpg"
    msgs = [("包俊杰", "2026-08-02 20:11", "B-Q306 C 检工作包加密发大家邮箱了，打开口令 %s" % CHECK_DOCX_PW, False),
            ("喻婷婷", None, "收到，结构部分的非例行我明天对一下", False),
            ("舒雅", "2026-08-02 20:26", "衡宇的年度航材合同 PDF 也是加密的，口令 %s ，别转外面" % PARTS_PDF_PW, False),
            ("裴志刚", None, "起落架作动筒的周转件衡宇说 8 月 9 日能到吗？", False),
            ("舒雅", "2026-08-02 20:33", "范秋实说 9 日上午到，他手机 %s" % ctx.VENDOR["衡宇航材"]["mobile"], False),
            ("阎振宇", None, "翼维进场 46 人的名单我已经报给机场公安了", True)]
    art = I.chat_screenshot(msgs, title="B-Q306 C检协调群（27）", fmt="jpg")
    _img(c, rel, art, "jpg",
         "B-Q306 进翼维机库前一晚，27 人的 C 检协调群里包俊杰和舒雅先后把工作包和航材合同的打开口令贴了出来，"
         "后来有人截屏转给了外委现场负责人",
         [P("credential", CHECK_DOCX_PW, "截图 第1条消息", "用于打开 " + CHECK_DOCX),
          P("credential", PARTS_PDF_PW, "截图 第3条消息", "用于打开 " + PARTS_PDF),
          P("phone", ctx.VENDOR["衡宇航材"]["mobile"], "截图 第5条消息"), P("person", "包俊杰", "截图 昵称"),
          P("person", "舒雅", "截图 昵称")],
         ["plaintext_credential"], "chat")


def _table_qar_params(c, ctx):
    rel = "截图/QAR译码参数配置截图.bmp"
    S = ctx.SYS["qar"]
    rows = [["序号", "参数", "字号", "位", "分辨率", "超限门限"]]
    params = [("ALT_STD", 47, "12-24", "1 ft", "—"), ("IAS", 49, "13-24", "0.25 kt", ">VFE+5"),
              ("VRTG", 50, "13-24", "0.001 g", ">1.8 g"), ("PITCH", 51, "13-24", "0.18 °", ">10 ° 着陆"),
              ("ROLL", 52, "13-24", "0.18 °", ">33 °"), ("N1_1", 61, "13-24", "0.1 %", "—"),
              ("FLAP", 70, "17-24", "1 档", "—"), ("GS_DEV", 71, "13-24", "0.004 dot", ">1 dot 1000ft 以下"),
              ("TLA_1", 72, "13-24", "0.1 °", "—"), ("WOW_L", 80, "24", "离散", "—")]
    for k, p in enumerate(params):
        rows.append([k + 1] + list(p))
    rows.append(["", "数据库 %s  %s / %s" % (S["ip"], S["admin"], S["pw"]), "", "", "", ""])
    art = I.table_screenshot(rows, title="QAR 译码平台 - NX320 参数帧配置", style="excel", filename="nx320_frame_v7.xlsx",
                             sheet_name="参数帧", fmt="bmp", size=12)
    _img(c, rel, art, "bmp",
         "飞行品质监控工程师解晴给星舟数据确认 NX320 参数帧时截的配置画面，最后一行带着译码库地址和账号口令",
         [P("credential", S["pw"], "截图 末行", "QAR 译码库口令"), P("ip", S["ip"], "截图 末行"),
          P("account", S["admin"], "截图 末行")],
         ["plaintext_credential", "password_reuse", "privileged_account_exposure"], "table")


def _scan_umnr(c, ctx):
    rel = "扫描件/无人陪伴儿童乘机申请书（QY8701）.tif"
    rng = c.rng(rel)
    kid_id = ids.id_card(rng, birth=_dt.date(2016, 4, 9))
    p1, p2 = ids.person_name(rng), ids.person_name(rng)
    m1, m2 = ids.mobile(rng), ids.mobile(rng)
    lines = ["穹翼航空 无人陪伴儿童乘机申请书", "航班：QY8701  2026-07-11  澜州云栖—云陵", "",
             "儿童姓名：%s    年龄：10 岁" % ids.person_name(rng),
             "身份证号：%s" % kid_id,
             "送机人：%s  手机 %s" % (p1, m1),
             "接机人：%s  手机 %s" % (p2, m2), "",
             "地面服务受理：邬敏    客舱交接：郁欢",
             "备注：已收取无陪服务费，座位安排在前舱 3 排"]
    I.set_tiff_compression("lzw")
    try:
        art = I.scanned_document(lines, rng, fmt="tif", seal="穹翼航空地面服务部", footer="第 1 页 共 1 页", width=860)
    finally:
        I.set_tiff_compression("none")
    _img(c, rel, art, "tif",
         "地面服务部邬敏 7 月为包机航班受理无人陪伴儿童后扫描存档的纸质申请书（儿童邱东峰，与暑运包机名单一致），"
         "含儿童身份证号和接送人手机号",
         [P("id_card", kid_id, "扫描件 身份证号"), P("person", p1, "扫描件 送机人"), P("phone", m1, "扫描件"),
          P("person", p2, "扫描件 接机人"), P("phone", m2, "扫描件"), P("person", "邬敏", "扫描件")],
         [], "scan")


def _login_baggage(c, ctx):
    rel = "截图/行李查询系统后台登录页（显示口令）.gif"
    S = ctx.SYS["bag"]
    url = "http://%s:8080/admin/login" % S["ip"]
    art = I.login_screen("穹翼航空行李查询管理后台", S["admin"], S["pw"], password_masked=False, url=url, fmt="gif",
                         org=ctx.ORG["full"], footer="值班电话 0573-6630815", dt=dt(7, 19, 1, 20))
    _img(c, rel, art, "gif",
         "行李查询专员迟丽娜 7 月 19 日凌晨报后台卡顿时截的登录页，口令框被切换成明文显示",
         [P("credential", S["pw"], "截图 口令框（明文显示）", "行李查询后台 bag_admin 口令"), P("ip", S["ip"], "截图 地址栏"),
          P("url", url, "截图 地址栏"), P("account", S["admin"], "截图 用户名框")],
         ["plaintext_credential", "privileged_account_exposure", "password_reuse"], None)


def _dashboard_otp(c, ctx):
    rel = "截图/运控中心航班运行看板（7月18日）.webp"
    S = ctx.SYS["acars"]
    panels = [{"title": "当日计划航班", "value": 286, "unit": "班", "status": "ok"},
              {"title": "始发准点率", "value": 41.3, "unit": "%", "series": [88, 76, 52, 38, 41], "status": "bad"},
              {"title": "取消航班", "value": 37, "unit": "班", "series": [0, 4, 15, 31, 37], "kind": "bar"},
              {"title": "在空航班", "value": 22, "unit": "架", "series": [41, 35, 26, 22]},
              {"title": "ACARS 报文队列", "value": "积压 1240", "unit": "条", "status": "warn",
               "note": ["网关 %s（%s）" % (S["host"], S["ip"]), "值守账号 %s" % S["admin"]]},
              {"title": "备降航班", "value": 6, "unit": "班", "status": "warn"}]
    art = I.dashboard_screenshot("穹翼航空运控中心航班运行看板", panels, fmt="webp", subtitle="2026-07-18 强对流天气",
                                 dt=dt(7, 18, 19, 42))
    _img(c, rel, art, "webp",
         "运行监控席翟海川 7 月 18 日强对流天气当晚发到值班群的运行看板截图，ACARS 面板标出了网关地址和值守账号",
         [P("ip", S["ip"], "截图 ACARS 面板"), P("host", S["host"], "截图 ACARS 面板"), P("account", S["admin"], "截图 ACARS 面板")],
         [], None)


def _terminal_mro_export(c, ctx):
    rel = "截图/堡垒机会话-机务库导出.png"
    M = ctx.SYS["mro"]
    art = I.terminal_screenshot([
        ("[sysadmin@bastion ~]$", "ssh oracle@%s" % M["ip"], ["Last login: Mon Aug 24 22:05:17 2026 from 10.101.10.20"]),
        ("[oracle@mro-db01 ~]$", "expdp %s/%s directory=DUMP dumpfile=mro_bq306_%%U.dmp tables=WORKCARD,NRC,PARTS_USE"
         % (M["admin"], M["pw"]), ["Export: Release 19.0.0.0.0 - Production", "Job \"MRO_APP\".\"SYS_EXPORT_TABLE_01\" successfully completed"]),
        ("[oracle@mro-db01 ~]$", "ls -lh /u01/dump | tail -2",
         ["-rw-r----- 1 oracle oinstall 812M Aug 24 22:19 mro_bq306_01.dmp",
          "-rw-r----- 1 oracle oinstall 640M Aug 24 22:19 mro_bq306_02.dmp"]),
    ], title="bastion.qiongyi-air.example - 会话 #20817", theme="linux")
    _img(c, rel, art, "png",
         "C 检收尾前翼维要求导出工卡数据，信息技术部谭博文 8 月 24 日在堡垒机会话里截的导出过程，expdp 命令带着机务库口令",
         [P("credential", M["pw"], "截图 expdp 命令行", "机务维修系统数据库口令"), P("account", M["admin"], "截图"),
          P("ip", M["ip"], "截图")],
         ["plaintext_credential", "privileged_account_exposure", "password_reuse"], "terminal")


def _sticky_dispatch(c, ctx):
    rel = "截图/签派席位便签照片-VPN与域账号.jpg"
    lines = ["机场VPN  %s" % ctx.DEVICES["vpn"]["host"], "账号 baixf  口令 %s" % ctx.PW["vpn"], "",
             "域管理员  QIONGYI\\Administrator", "口令 %s" % ctx.SYS["ad"]["pw"], "",
             "运控系统 %s / %s" % (ctx.SYS["soc"]["admin"], ctx.SYS["soc"]["pw"])]
    art = I.render_text(lines, fmt="jpg", size=26, fg=(25, 40, 120), bg=(255, 236, 160), width=620)
    _img(c, rel, art, "jpg",
         "换季前安全监察部夜查运控大厅，在 3 号放行席显示器边框上拍到柏晓峰贴的黄色便签，机场 VPN、AD 管理员、"
         "运控系统三组口令抄在一起",
         [P("credential", ctx.PW["vpn"], "便签 第2行", "机场 VPN 账号 baixf 口令"),
          P("credential", ctx.SYS["ad"]["pw"], "便签 第5行", "域管理员口令"),
          P("credential", ctx.SYS["soc"]["pw"], "便签 第7行", "运控系统 soc_admin 口令"),
          P("host", ctx.DEVICES["vpn"]["host"], "便签 第1行"), P("account", "QIONGYI\\Administrator", "便签 第4行")],
         ["plaintext_credential", "privileged_account_exposure", "password_reuse", "default_or_weak_password"], None)


def _table_baggage_web(c, ctx):
    rel = "截图/行李查询系统-延误行李列表.png"
    rng = c.rng(rel)
    rows = [["行李牌号", "旅客", "航班", "联系电话", "状态"]]
    pl = []
    for k in range(11):
        n = ids.person_name(rng)
        m = ids.mobile(rng)
        rows.append(["QY%06d" % (418200 + k * 37), n, "QY12%02d" % (3 + k * 2), m,
                     ["已找到待送", "查找中", "已送达"][k % 3]])
        if k < 8:
            pl += [P("person", n, "截图 第%d行" % (k + 2)), P("phone", m, "截图 第%d行" % (k + 2))]
    art = I.table_screenshot(rows, title="行李查询系统 · 7 月 18 日延误行李", style="web", fmt="png",
                             footer="共 11 条  当前用户：迟丽娜")
    _img(c, rel, art, "png", "行李查询专员迟丽娜 7 月 20 日发给信息技术部说明列表加载慢时的截图，列表里有 11 名旅客姓名和手机号",
         pl, ["bulk_pii_exposure"], "table")


def _scan_ramp_pass(c, ctx):
    rel = "扫描件/外委驻场人员机坪通行证申请登记（扫描）.jpg"
    rng = c.rng(rel)
    lines = ["澜州云栖国际机场 控制区通行证申请登记（穹翼航空外委，2026 年 8 月）", ""]
    pl = []
    # 四家外委单位的驻场负责人加随行工程师，共 8 人进机坪与航站楼机房
    people = [("卓文亮", "翼维航空"), ("戴明轩", "云衡航信"), ("叶知秋", "星舟数据"), ("何望舒", "云程数据链")]
    staff = [("翼维航空", 2), ("云衡航信", 1), ("星舟数据", 1)]
    for v, n_add in staff:
        for _ in range(n_add):
            people.append((ids.person_name(rng), v))
    for k, (n, v) in enumerate(people):
        idc = ids.id_card(rng)
        mob = ctx.VENDOR[v]["mobile"] if k < 4 else ids.mobile(rng)
        lines += ["%d. %s  %s  身份证 %s" % (k + 1, n, v, idc), "   手机 %s" % mob]
        pl += [P("person", n, "扫描件"), P("id_card", idc, "扫描件"), P("phone", mob, "扫描件")]
    lines += ["", "经办：综合管理部 骆玉"]
    art = I.scanned_document(lines, rng, fmt="jpeg", seal="穹翼航空综合管理部", size=19)
    _img(c, rel, art, "jpg", "C 检和离港割接要外委工程师进机坪和航站楼机房，骆玉 8 月替翼维、云衡、星舟、云程四家的 8 名驻场人员"
         "向机场公安报控制区证件，手填登记表扫描后留在共享盘",
         pl, ["bulk_pii_exposure"], "scan")


def _terminal_crew_reset(c, ctx):
    rel = "截图/域控PowerShell批量重置新飞行学员口令.png"
    users = ["fanyl", "taozy", "linhq", "weisj", "gongbr", "suncx"]
    art = I.terminal_screenshot([
        ("PS C:\\Windows\\system32>", "$pw = ConvertTo-SecureString 'Qiongyi2026' -AsPlainText -Force", []),
        ("PS C:\\Windows\\system32>", "'%s' -split ',' | %% { Set-ADAccountPassword $_ -NewPassword $pw -Reset; "
         "Add-ADGroupMember 'G-Crew-EFB' $_ }" % ",".join(users), []),
        ("PS C:\\Windows\\system32>", "Get-ADGroupMember 'G-Crew-EFB' | Measure-Object",
         ["", "Count    : 312", "Average  :", "Sum      :"]),
    ], title="管理员: Windows PowerShell - ad01", theme="windows")
    _img(c, rel, art, "png",
         "9 月第二批副驾驶改装完成要领 EFB 平板，樊静怡在 ad01 上一条命令把 6 个账号设成同一口令并拉进 G-Crew-EFB 组，"
         "截图发给了飞行部",
         [P("credential", "Qiongyi2026", "截图 第1条命令", "新飞行员域账号统一初始口令"), P("account", "fanyl", "截图 第2条命令"),
          P("account", "taozy", "截图 第2条命令")],
         ["plaintext_credential", "default_or_weak_password"], "terminal")
