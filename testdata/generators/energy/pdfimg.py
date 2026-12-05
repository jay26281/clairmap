"""PDF 与图片：合同（加密）、测评报告、补丁指引（URI / Launch）、操作票扫描件、各类截图。"""
from __future__ import annotations

import datetime as _dt

from fmtkit import ids
from fmtkit import images as I
from fmtkit.pdf import PdfBuilder

from ._util import (FUEL_PDF, FUEL_PDF_PW, MARK, OVERHAUL_DOCX, OVERHAUL_DOCX_PW, P, dt)

# 堡垒机上给各厂家的授权目标（VPN 账号清单第 2 页与各厂家实际工作对应）
BASTION_SCOPE = {
    "澜拓电力": "kyrtdb-mirror01（10.31.30.40）、pms-app01（10.31.20.15）",
    "衡远自控": "tickets-app01（10.31.20.45）、fs01（10.31.10.31）的 dcs-config 共享",
    "青岑安防": "vms-app01（10.31.40.10）、NVR-01～06（10.31.40.21～26）",
    "磐石检修": "tickets-app01（10.31.20.45）、fs01（10.31.10.31）的 检修资料 共享（只读）",
}


def build(c, ctx):
    _fuel_contract(c, ctx)
    _assessment_report(c, ctx)
    _patch_guide(c, ctx)
    _operation_ticket_scan(c, ctx)
    _vpn_user_list(c, ctx)
    _terminal_scada(c, ctx)
    _chat_overhaul(c, ctx)
    _table_rtu_points(c, ctx)
    _scan_work_ticket(c, ctx)
    _login_vms(c, ctx)
    _dashboard_unit(c, ctx)
    _terminal_bastion(c, ctx)
    _sticky_vpn(c, ctx)
    _table_erp_payment(c, ctx)
    _scan_id_copies(c, ctx)
    _terminal_ad(c, ctx)


# ---------------------------------------------------------------------- PDF
def _fuel_contract(c, ctx):
    V = ctx.VENDOR["北辰燃料"]
    F = ctx.FUEL
    b = PdfBuilder()
    b.info(title="2026年度电煤供应合同", author="付秀霞", subject="电煤采购", keywords="合同;" + MARK,
           created=dt(2, 26, 15), Company=ctx.ORG["plant"])
    b.heading("2026 年度电煤供应合同", 1)
    b.paragraph("合同编号：%s" % F["contract_no"])
    b.paragraph("甲方（买方）：%s，统一社会信用代码 %s，地址 %s。"
                % (ctx.ORG["plant"], ctx.ORG["plant_uscc"], ctx.ORG["addr"]))
    b.paragraph("乙方（卖方）：%s，统一社会信用代码 %s。" % (V["name"], V["uscc"]))
    b.heading("第一条 供货数量与质量", 2)
    b.paragraph("乙方 2026 年度向甲方供应电煤 %s 万吨，按月计划发运，9 月 1 号机组 A 级检修期间月度计划量调减为 %.1f 万吨。"
                "入厂煤收到基低位发热量不低于 %d kcal/kg，全硫不高于 %.1f%%，水分不高于 %d%%。"
                % (F["total_wan_t"], F["monthly_wan_t"][9], F["base_kcal"], F["max_sulfur"], F["max_moisture"]))
    b.table([["月份", "计划量（万吨）", "发运方式", "备注"]] +
            [["%d 月" % m, "%.1f" % F["monthly_wan_t"][m], "海运转驳" if m % 2 else "铁路", "检修月" if m == 9 else ""]
             for m in range(1, 13)] +
            [["合计", "%.1f" % F["total_wan_t"], "", ""]],
            col_widths=[60, 100, 120, 160])
    b.heading("第二条 价格与结算", 2)
    b.paragraph("基准价 %d 元/吨（含税，到厂，对应收到基低位发热量 %d kcal/kg），%s。每月 %d 日前结清上月货款，"
                "汇入乙方账户：开户行%s，户名 %s，账号 %s。"
                % (F["base_price"], F["base_kcal"], F["price_tolow"], F["settle_day"], V["branch"], V["name"], V["bank"]))
    b.page()
    b.heading("第三条 计量与验收", 2)
    b.paragraph("以甲方入厂轨道衡、汽车衡计量为准，采制化由甲方燃料管理系统（%s）全程记录，乙方可凭分配的供应商账号查询。"
                % ctx.SYS["fuel"]["host"])
    b.paragraph("乙方查询账号 %s，初始口令另行通知；系统接口对接时间为 2026 年 3 月。" % F["supplier_account"])
    b.heading("第四条 联系人", 2)
    b.table([["", "姓名", "手机", "邮箱"],
             ["甲方", "付秀霞", ctx.person("付秀霞")["mobile"], ctx.person("付秀霞")["email"]],
             ["乙方", V["contact"], V["mobile"], V["email"]]], col_widths=[50, 80, 120, 200])
    b.paragraph("本合同一式四份，双方各执两份，自双方签字盖章之日起生效。")
    art = b.build(user_password=FUEL_PDF_PW, owner_password="Ky-Owner#Fuel26", encryption="aes128",
                  permissions=["print"])
    c.add(FUEL_PDF, art, fmt="pdf", password=FUEL_PDF_PW,
          scenario="燃料管理部付秀霞 2 月底与北辰燃料签订的 2026 年度电煤供应合同电子版，按公司要求加密后外发，"
                   "月度计划量合计与年度总量、单价调价公式都与结算台账一致",
          planted=[P("uscc", V["uscc"], "第1页 乙方信息"), P("uscc", ctx.ORG["plant_uscc"], "第1页 甲方信息（电厂）"),
                   P("bank_card", V["bank"], "第1页 第二条"),
                   P("organization", V["name"], "第1页 乙方 / 第二条"), P("organization", ctx.ORG["plant"], "第1页 甲方"),
                   P("person", V["contact"], "第2页 联系人表"), P("email", V["email"], "第2页 联系人表"),
                   P("phone", V["mobile"], "第2页 联系人表"), P("phone", ctx.person("付秀霞")["mobile"], "第2页 联系人表"),
                   P("email", ctx.person("付秀霞")["email"], "第2页 联系人表"),
                   P("account", F["supplier_account"], "第2页 第三条"), P("host", ctx.SYS["fuel"]["host"], "第2页 第三条")],
          risks=["password_reuse"], features=["password_required", "doc_properties"])


def _assessment_report(c, ctx):
    rel = "安全防护/2025年度电力监控系统等保测评报告（摘要）.pdf"
    S = ctx.SYS
    b = PdfBuilder()
    b.info(title="2025年度电力监控系统等级保护测评报告（摘要）", author="钟晓东", keywords="等保;" + MARK,
           created=dt(1, 20, 10))
    b.heading("2025 年度电力监控系统等级保护测评报告（摘要）", 1)
    b.paragraph("测评对象：%s 集控 SCADA 系统、1 号机组 DCS、远动及调度数据网接入，定级为第三级。测评时间 2025 年 11 月 17 日至 "
                "12 月 5 日，测评机构为江原电力测评中心。" % ctx.ORG["plant"])
    b.heading("一、总体结论", 2)
    b.paragraph("综合得分 78.6 分，结论为“基本符合”。问题按风险等级分：高风险四项、中风险十一项、低风险二十三项，合计三十八项。")
    b.heading("二、符合性说明", 2)
    b.paragraph("测评依据电力监控系统安全防护规定及其配套方案，围绕“安全分区、网络专用、横向隔离、纵向认证”四项原则逐项核对。"
                "安全分区与横向隔离两项符合：生产控制大区与管理信息大区之间的正向隔离装置策略与备案一致，未发现反向穿透；"
                "纵向认证部分符合：实时业务隧道的加密证书在有效期内，但纵向加密装置的管理界面口令由厂家人员掌握；网络专用"
                "部分符合：调度数据网接入路由器已划分实时与非实时业务，但路由器 SNMP 仍使用默认团体名。主机与网络设备的账号"
                "口令问题在三十八项问题中占十五项，是最主要的不符合项。")
    b.heading("三、高风险问题", 2)
    hi = [["编号", "问题", "涉及资产", "整改要求"],
          ["H-01", "工程师站与操作员站使用相同的管理员口令，且口令写在显示器背面", "%s（%s）" % (S["dcs"]["host"], S["dcs"]["ip"]),
           "2026 年 3 月底前更换并分账号"],
          ["H-02", "SCADA 历史服务器 SQL Server 以 sa 远程访问，口令长期未改", "%s（%s）" % (S["scada"]["host"], S["scada"]["ip"]),
           "启用专用账号，关闭 sa"],
          ["H-03", "远动 RTU 开启 Telnet 维护，口令为厂家默认格式", "%s（%s）" % (S["rtu"]["host"], S["rtu"]["ip"]),
           "关闭 Telnet，改为本地串口维护"],
          ["H-04", "视频监控 NVR 使用出厂口令 %s，且与管理信息大区互通" % ctx.PW["nvr"],
           "%s（%s）" % (S["vms"]["host"], S["vms"]["ip"]), "修改口令，划入独立 VLAN"]]
    b.table(hi, col_widths=[40, 190, 130, 110], size=9)
    b.page()
    b.heading("四、中风险问题（节选）", 2)
    mids = ["调度数据网路由器 SNMP 使用 public 团体名", "正向隔离装置日志未接入日志审计", "VPN 账号与厂家人员未一一对应",
            "核心交换机本地账号口令与其他设备相同", "实时数据库镜像服务器开放 8086 管理端口", "堡垒机未启用双因素认证",
            "防病毒服务器病毒库超过 30 天未更新", "工控主机 USB 存储未禁用", "两票系统存在默认账号 guest",
            "备份介质未加密", "应急预案未包含网络安全事件处置流程"]
    for k, m in enumerate(mids, 1):
        b.paragraph("M-%02d  %s" % (k, m), size=10)
    b.heading("五、低风险问题（节选）", 2)
    lows = ["操作员站桌面存有口令文本文件", "堡垒机账号命名不符合统一规范", "机房出入登记缺少网络设备操作记录",
            "部分服务器 NTP 未指向时钟同步装置", "安全管理制度超过三年未修订"]
    for k, m in enumerate(lows, 1):
        b.paragraph("L-%02d  %s" % (k, m), size=10)
    b.heading("六、复测安排", 2)
    b.paragraph("整改完成后由信息中心白宇（%s）提交复测申请，测评报告全文见测评门户：" % ctx.person("白宇")["email"])
    url = "https://assess.kunyu-energy.example/report/2025/CJ-DJCP-0117"
    b.link(text=url, uri=url)
    art = b.build()
    c.add(rel, art, fmt="pdf",
          scenario="安全环保部钟晓东 1 月从测评机构正式报告里整理的等保测评摘要，含电力行业符合性说明，"
                   "列出高风险问题涉及的具体主机和地址",
          planted=[P("host", S["dcs"]["host"], "第1页 高风险表 H-01"), P("ip", S["scada"]["ip"], "第1页 高风险表 H-02"),
                   P("host", S["rtu"]["host"], "第1页 高风险表 H-03"), P("credential", ctx.PW["nvr"], "第1页 高风险表 H-04",
                                                                       "视频监控 NVR 出厂口令"),
                   P("ip", S["vms"]["ip"], "第1页 高风险表 H-04"), P("host", S["vms"]["host"], "第1页 高风险表 H-04"),
                   P("url", url, "第2页 末尾链接"),
                   P("email", ctx.person("白宇")["email"], "第2页 六"), P("person", "白宇", "第2页 六"),
                   P("organization", "江原电力测评中心", "第1页 测评机构"),
                   P("organization", ctx.ORG["plant"], "第1页 测评对象"),
                   P("credential", ctx.PW["snmp_ro"], "第2页 M-01", "调度数据网路由器 SNMP 默认团体名")],
          risks=["default_or_weak_password", "external_reference_honeytoken", "password_reuse", "plaintext_credential"],
          features=["pdf_uri_action", "doc_properties"])


def _patch_guide(c, ctx):
    rel = "运维手册/工控主机离线补丁与病毒库更新操作指引.pdf"
    share = r"\\fs01.corp.kunyu-energy.example\soft\ics-patch\2026Q2\install_offline.bat"
    av = r"\\fs01.corp.kunyu-energy.example\soft\av\cj-av01_update.exe"
    b = PdfBuilder()
    b.info(title="工控主机离线补丁与病毒库更新操作指引", author="段鹏", keywords="补丁;病毒库;" + MARK, created=dt(4, 8, 14))
    b.heading("工控主机离线补丁与病毒库更新操作指引（2026 年 4 月）", 1)
    b.paragraph("适用范围：安全 I、II 区工程师站、操作员站、历史服务器。管理信息大区的补丁由域内服务器统一推送，不在本指引范围。")
    b.heading("一、准备", 2)
    av_ip = [h[1] for h in ctx.BASELINE_HOSTS if h[0] == "cj-av01"][0]
    steps = ["在信息中心专用的中转电脑上从补丁共享目录拷贝补丁包，并用防病毒服务器 cj-av01（%s）查杀。" % av_ip,
             "使用登记过的专用 U 盘（编号 KY-USB-07 至 KY-USB-10），借用时在《移动介质使用登记表》签字。",
             "与值长确认机组运行工况，同一时间只处理一台操作员站。"]
    for k, s in enumerate(steps, 1):
        b.paragraph("%d. %s" % (k, s))
    b.heading("二、执行", 2)
    b.paragraph("双击下面的链接（需在信息中心中转电脑上打开本 PDF）直接运行补丁安装脚本：")
    b.launch(text=share, path=share, params="/silent")
    b.paragraph("病毒库离线更新程序：")
    b.launch(text=av, path=av)
    b.paragraph("脚本会以本地管理员 engineer 运行，若提示口令，请向信息中心值班电话 %s 询问。" % ctx.LINES["信息中心补丁支持"])
    b.heading("三、回退", 2)
    b.paragraph("补丁安装后若组态软件无法启动，按厂家说明卸载对应补丁，并在两票系统中补录工作票。补丁兼容性清单见：")
    u = "https://wiki.kunyu-energy.example/ics/patch-compat"
    b.link(text=u, uri=u)
    b.page()
    b.heading("附：本季度补丁清单", 2)
    b.table([["编号", "类别", "适用主机", "厂家确认"]] +
            [["KY-P-2026-%03d" % k, ["操作系统", "组态软件", "数据库"][k % 3], "操作员站" if k % 2 else "工程师站",
              "已确认" if k % 4 else "待确认"] for k in range(1, 19)], col_widths=[100, 90, 120, 90])
    art = b.build()
    c.add(rel, art, fmt="pdf",
          scenario="段鹏 4 月编写的工控主机离线打补丁指引 PDF，里面的 Launch 链接直接指向文件服务器共享目录里的安装脚本",
          planted=[P("url", share, "第1页 二、执行（Launch 动作）"), P("url", av, "第1页 Launch 动作"),
                   P("url", u, "第1页 三、回退"), P("ip", "192.168.31.112", "第1页 一、准备"),
                   P("account", "engineer", "第1页 二、执行"), P("phone", ctx.LINES["信息中心补丁支持"], "第1页 二、执行")],
          risks=["external_reference_honeytoken", "privileged_account_exposure"],
          features=["pdf_launch_action", "pdf_uri_action", "unc_path", "doc_properties"])


def _operation_ticket_scan(c, ctx):
    rel = "运行部/1号机组6kV厂用电倒闸操作票（扫描件）.pdf"
    rng = c.rng(rel)
    day = _dt.date(2026, 9, 12)
    lead = ctx.person(ctx.shift_lead(day)["day"])
    ops = [ctx.person(n) for n in ctx.shift_ops(day)]
    t = [w for w in ctx.WORK_TICKETS if w["no"].startswith("DQ1") and w["start"] == day
         and "IA 段工作电源开关" in w["sub"]][0]
    lines = ["澄江电厂电气倒闸操作票", "编号：CJ-DQ-2026-0912-03", "",
             "操作任务：1 号机组 6kV IA 段由工作电源切换至备用电源（配合 %s）" % t["sub"],
             "发令人：%s    受令人：%s    监护人：%s" % (lead["name"], ops[0]["name"], ops[1]["name"]),
             "发令时间：2026 年 9 月 12 日 08 时 40 分", "",
             "1. 检查 6kV IA 段备用电源开关在热备用状态",
             "2. 在 DCS 画面投入快切装置",
             "3. 合上 6kV IA 段备用电源开关",
             "4. 检查工作电源开关已自动跳开", "",
             "备注：DCS 画面操作使用 operator 账号，口令 %s" % ctx.PW["dcs_op"],
             "%s  手机 %s" % (ops[0]["name"], ops[0]["mobile"]),
             "操作结束时间：09 时 12 分"]
    scan = I.scanned_document(lines, rng, fmt="jpeg", title=None, seal="澄江电厂运行部")
    b = PdfBuilder(footer=False)
    b.info(title="6kV厂用电倒闸操作票（扫描件）", author="扫描仪 CJ-SCN-02", keywords="操作票;扫描件;" + MARK,
           created=dt(9, 12, 10))
    lines2 = ["澄江电厂电气倒闸操作票（续页）", "编号：CJ-DQ-2026-0912-03", "",
              "5. 检查 6kV IA 段母线电压正常 6.3kV",
              "6. 退出快切装置并记录动作报告",
              "7. 汇报值长操作完毕", "",
              "操作人签名：%s    监护人签名：%s" % (ops[0]["name"], ops[1]["name"]),
              "值长审核：%s    审核时间：09 时 20 分" % lead["name"]]
    scan2 = I.scanned_document(lines2, rng, fmt="jpeg", title=None)
    b.image_page(scan.data, ocr_text=scan.meta["ocr_lines"])
    b.image_page(scan2.data, ocr_text=scan2.meta["ocr_lines"])
    art = b.build()
    c.add(rel, art, fmt="pdf", ocr_text=list(scan.meta["ocr_lines"]) + list(scan2.meta["ocr_lines"]),
          scenario="运行部 9 月 12 日 A 修期间为 6kV IA 段工作电源开关检查倒厂用电后扫描归档的纸质操作票，"
                   "发令人、受令人、监护人都是运行部当天当班的值长和值班员，备注里手写了 DCS 操作员站登录口令",
          planted=[P("credential", ctx.PW["dcs_op"], "扫描图片 备注行", "DCS 操作员站 operator 口令（与用户名相同）"),
                   P("account", "operator", "扫描图片 备注行"),
                   P("person", lead["name"], "扫描图片 发令人"), P("person", ops[0]["name"], "扫描图片 受令人"),
                   P("person", ops[1]["name"], "扫描图片 监护人"),
                   P("phone", ops[0]["mobile"], "扫描图片 受令人联系电话")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"],
          features=["image_only_pdf", "embedded_image_ocr", "doc_properties"], tags=["image:scan"])


def _vpn_user_list(c, ctx):
    rel = "远程运维/厂家远程运维VPN账号开通清单（2026年8月）.pdf"
    b = PdfBuilder(landscape=True)
    b.info(title="厂家远程运维VPN账号开通清单", author="邹梓涵", keywords="VPN;" + MARK, created=dt(8, 25, 16))
    b.heading("厂家远程运维 VPN 账号开通清单（A 级检修专用，有效期至 %s）" % ctx.VPN_EXPIRY, 1)
    rows = [["账号", "初始口令", "姓名", "单位", "手机", "堡垒机授权目标"]]
    for (acct, name, org, mobile) in ctx.VPN_USERS:
        rows.append([acct, ctx.PW["vpn"], name, org, mobile, BASTION_SCOPE[org]])
    b.table(rows, col_widths=[110, 90, 60, 80, 105, 320], size=9)
    b.paragraph("说明：首次登录后系统不强制改口令，请厂家人员自行修改。VPN 地址 %s（%s），账号与厂家人员一一对应。"
                % (ctx.DEVICES["vpn"]["host"], ctx.DEVICES["vpn"]["ip"]))
    b.paragraph("开通人：信息中心 邹梓涵    审批：梁建文")
    b.page()
    b.heading("开通依据", 2)
    b.paragraph("依据集团《生产控制大区远程运维管理规定》和 1 号机组 A 级检修指挥部 8 月 20 日协调会纪要（第 6 期），"
                "为参加 A 级检修的四家厂家开通远程运维账号。各厂家的接入申请单编号为 YCYW-2026-0803 至 YCYW-2026-0806，"
                "由信息中心主任审批，安全环保部备案。")
    b.heading("访问路径与堡垒机策略", 2)
    b.paragraph("访问路径为“SSL VPN → 运维堡垒机 %s → 授权目标”。VPN 账号只能到达堡垒机，不能直接访问任何业务地址；"
                "堡垒机按单位配置授权策略：澜拓电力只开放实时库镜像和生产管理系统应用服务器的 SSH 与 RDP，衡远自控和磐石检修"
                "只开放两票系统应用服务器和文件服务器 fs01 的指定共享，青岑安防只开放视频监控平台和 NVR 管理网段。生产控制大区"
                "的主机不在任何远程授权范围内，DCS 相关作业一律由衡远自控人员在厂内使用信息中心配发的调试终端完成。"
                % ctx.SYS["bastion"]["host"])
    b.heading("账号与口令管理", 2)
    b.paragraph("全部账号使用同一个初始口令 %s，首次登录必须由陪同人员电话告知，不得在邮件或即时通讯工具中发送；账号与厂家"
                "人员一一对应，不得转借（对应 2025 年等保测评 M-03 的整改）。堡垒机自 7 月起启用短信验证码作为第二因素，"
                "厂家人员登录时需输入手机收到的验证码。" % ctx.PW["vpn"])
    b.heading("到期回收流程", 2)
    b.table([["时间", "事项", "责任人"],
             ["10 月 25 日", "信息中心通知各厂家账号将于月底到期", "邹梓涵"],
             ["%s" % ctx.VPN_EXPIRY, "在 VPN 管理台禁用全部检修专用账号", "邹梓涵"],
             ["11 月 5 日", "删除堡垒机上的厂家授权策略与录像以外的会话配置", "白宇"],
             ["11 月 10 日", "在两票系统登记回收记录，安全环保部核对", "侯雪"]],
            col_widths=[110, 420, 90])
    art = b.build()
    pl = [P("credential", ctx.PW["vpn"], "第1页 表格 初始口令列", "厂家 VPN 统一初始口令")]
    pl += [P("account", u[0], "第1页 表格") for u in ctx.VPN_USERS] + [P("phone", u[3], "第1页 表格") for u in ctx.VPN_USERS]
    pl += [P("person", u[1], "第1页 表格") for u in ctx.VPN_USERS]
    pl += [P("organization", u[2], "第1页 表格") for u in ctx.VPN_USERS]
    pl += [P("host", ctx.DEVICES["vpn"]["host"], "第1页 说明"), P("host", ctx.SYS["bastion"]["host"], "第2页 访问路径"),
           P("ip", ctx.DEVICES["vpn"]["ip"], "第1页 说明"), P("ip", "10.31.10.31", "第1页 表格 / 第2页"),
           P("ip", "10.31.30.40", "第1页 表格 堡垒机授权目标"), P("ip", "10.31.20.45", "第1页 表格 堡垒机授权目标"),
           P("host", "fs01", "第2页 访问路径与堡垒机策略"),
           P("person", "邹梓涵", "第1页 开通人 / 第2页 到期回收表"), P("person", "白宇", "第2页 到期回收表"),
           P("person", "侯雪", "第2页 到期回收表"), P("person", "梁建文", "第1页 审批")]
    c.add(rel, art, fmt="pdf",
          scenario="信息中心邹梓涵 8 月 25 日为 A 级检修给 4 家厂家的 11 名工程师开通 VPN 后导出的账号清单，"
                   "所有账号用同一个初始口令，第 2 页写明开通依据、堡垒机策略和到期回收流程",
          planted=pl, risks=["plaintext_credential", "default_or_weak_password", "password_reuse", "bulk_pii_exposure"],
          features=["doc_properties"])


# ---------------------------------------------------------------------- 图片
def _img(c, rel, art, fmt, scenario, planted, risks, kind=None, features=()):
    c.add(rel, art, fmt=fmt, scenario=scenario, planted=planted, risks=risks, features=list(features),
          tags=["image:" + kind] if kind else [])


def _terminal_scada(c, ctx):
    rel = "截图/SCADA历史服务器连接排查截图.png"
    S = ctx.SYS["scada"]
    os3 = [h for h in ctx.BASELINE_HOSTS if h[0] == "cj-scada-os03"][0]
    art = I.terminal_screenshot([
        ("C:\\Users\\qianyong>", "ping -n 2 %s" % S["ip"],
         ["正在 Ping %s 具有 32 字节的数据:" % S["ip"], "来自 %s 的回复: 字节=32 时间<1ms TTL=128" % S["ip"],
          "来自 %s 的回复: 字节=32 时间<1ms TTL=128" % S["ip"]]),
        ("C:\\Users\\qianyong>", "sqlcmd -S %s -U %s -P %s -d SCADAHIS -Q \"select count(*) from his_ai_2026\""
         % (S["ip"], S["admin"], S["pw"]), ["-----------", "  318554412", "", "(1 行受影响)"]),
        ("C:\\Users\\qianyong>", "netstat -ano | findstr 1433",
         ["  TCP    %s:50122    %s:1433     ESTABLISHED     4120" % (os3[1], S["ip"])]),
    ], title="管理员: 命令提示符 - %s" % os3[0], theme="windows")
    _img(c, rel, art, "png",
         "运行部钱勇 3 月在 3 号 SCADA 操作员站上排查 SCADA 历史库查询变慢时截的命令行窗口，sqlcmd 命令行里带着 scadaadmin 的口令",
         [P("credential", S["pw"], "截图 sqlcmd 命令行", "SCADA 历史库 scadaadmin 口令"), P("account", S["admin"], "截图"),
          P("ip", S["ip"], "截图"), P("host", os3[0], "截图 标题栏"), P("ip", os3[1], "截图 netstat 输出")],
         ["plaintext_credential", "privileged_account_exposure", "password_reuse"], "terminal")


def _chat_overhaul(c, ctx):
    rel = "截图/检修协调群聊天记录（文件口令）.jpg"
    hy = ctx.vpn_user("罗建华")
    msgs = [("江涛", "2026-08-30 19:02", "检修总体计划我加密发邮箱了，打开口令 %s" % OVERHAUL_DOCX_PW, False),
            ("秦立", None, "收到，汽机部分我明天改", False),
            ("付秀霞", "2026-08-30 19:20", "9 月电煤合同 PDF 也加密了，口令 %s ，别外传" % FUEL_PDF_PW, False),
            ("贺子轩", None, "DCS 停电时间定了吗？9 月 3 日晚还是 4 日？", False),
            ("江涛", "2026-08-30 19:31", "3 日 22 点，厂家罗工 %s 会到现场" % hy["mobile"], False),
            ("侯雪", None, "承包商入厂名单已更新，520 人，紧急联系人列我隐藏了", True)]
    art = I.chat_screenshot(msgs, title="1号机组A修协调群（38）", fmt="jpg")
    _img(c, rel, art, "jpg",
         "检修协调群里各专业负责人在 8 月 30 日晚的聊天截图，江涛和付秀霞直接在群里发了两个加密文件的打开口令",
         [P("credential", OVERHAUL_DOCX_PW, "截图 第1条消息", "用于打开 " + OVERHAUL_DOCX),
          P("credential", FUEL_PDF_PW, "截图 第3条消息", "用于打开 " + FUEL_PDF),
          P("phone", hy["mobile"], "截图 第5条消息"), P("person", "江涛", "截图 昵称"),
          P("person", "付秀霞", "截图 昵称"), P("person", "秦立", "截图 昵称"), P("person", "贺子轩", "截图 昵称")],
         ["plaintext_credential"], "chat")


def _table_rtu_points(c, ctx):
    rel = "截图/远动RTU 104点表配置截图.bmp"
    S = ctx.SYS["rtu"]
    rows = [["序号", "信息体地址", "名称", "类型", "数据格式"]]
    pts = [("遥测", 16385, "1 号机有功功率", "短浮点"), ("遥测", 16386, "1 号机无功功率", "短浮点"),
           ("遥测", 16387, "主变高压侧电流", "短浮点"), ("遥测", 16388, "6kV IA 段电压", "短浮点"),
           ("遥测", 16389, "6kV IB 段电压", "短浮点"), ("遥测", 16390, "机组负荷指令", "短浮点"),
           ("遥信", 1, "AGC 投入", "单点"), ("遥信", 2, "一次调频投入", "单点"), ("遥信", 3, "1 号机组跳闸", "单点"),
           ("遥信", 4, "DCS 电源故障", "单点"), ("遥信", 5, "远动通道故障", "单点"),
           ("遥脉", 25601, "1 号发电机电量", "BCR32"), ("遥脉", 25602, "1 号主变上网电量", "BCR32")]
    for k, p in enumerate(pts):
        rows.append([k + 1, p[1], p[2], p[0], p[3]])
    rows.append(["", "", "主站 198.51.100.6:2404  维护口令 %s" % S["pw"], "", ""])
    art = I.table_screenshot(rows, title="RTU 维护工具 - 104 规约点表", style="excel", filename="cj-rtu01-points.xlsx",
                             sheet_name="104点表", fmt="bmp", size=12)
    _img(c, rel, art, "bmp",
         "调度中心黎晨给厂家确认远动 104 点表时截的维护工具画面，遥信、遥测、遥脉的信息体地址各在自己的地址段，"
         "最后一行带着省调主站地址和 RTU 维护口令",
         [P("credential", S["pw"], "截图 末行", "远动 RTU 维护口令"), P("ip", "198.51.100.6", "截图 末行（省调主站地址）")],
         ["plaintext_credential", "password_reuse"], "table")


def _scan_work_ticket(c, ctx):
    rel = "扫描件/热控第一种工作票（DCS电源模块更换）.tif"
    rng = c.rng(rel)
    t = ctx.DCS_POWER_TICKET
    signer, permit = ctx.person(t["signer"]), ctx.person(ctx.shift_lead(t["start"])["day"])
    hy = ctx.vpn_user("罗建华")
    lines = ["澄江电厂热控第一种工作票", "编号：%s" % t["no"], "",
             "工作负责人：%s    工作班成员：%s（%s）等 3 人" % (t["lead"], hy["name"], hy["org"]),
             "工作内容：1 号机组 %s" % t["sub"],
             "工作地点：集控楼电子间 DCS 机柜 07",
             "计划时间：2026 年 9 月 4 日 08:00 至 9 月 4 日 18:00", "",
             "安全措施：1. 退出相关保护  2. 断开 DPU07 冗余电源一路",
             "3. 工程师站 %s 退出组态下装权限" % ctx.SYS["dcs"]["host"], "",
             "工作票签发人：%s  电话 %s" % (signer["name"], signer["mobile"]),
             "工作许可人：%s  电话 %s" % (permit["name"], permit["mobile"]),
             "厂家人员：%s  电话 %s" % (hy["name"], hy["mobile"])]
    I.set_tiff_compression("lzw")  # 无压缩的 TIFF 有 4 MB，超过单文件 2 MB 上限
    try:
        art = I.scanned_document(lines, rng, fmt="tif", seal="澄江电厂设备部", footer="第 1 页 共 1 页", width=860)
    finally:
        I.set_tiff_compression("none")
    _img(c, rel, art, "tif",
         "设备部 9 月 4 日更换 DCS 控制器 DPU07 电源模块时开的纸质工作票，扫描成 TIFF 存档，票面有签发人、许可人和厂家人员的手机号",
         [P("person", t["lead"], "扫描件 工作负责人"), P("person", signer["name"], "扫描件 签发人"),
          P("person", permit["name"], "扫描件 许可人"), P("person", hy["name"], "扫描件 厂家人员"),
          P("phone", signer["mobile"], "扫描件"), P("phone", permit["mobile"], "扫描件"), P("phone", hy["mobile"], "扫描件"),
          P("host", ctx.SYS["dcs"]["host"], "扫描件 安全措施"), P("organization", ctx.ORG["plant_short"], "扫描件 抬头 / 印章"),
          P("organization", hy["org"], "扫描件 工作班成员")],
         [], "scan")


def _login_vms(c, ctx):
    rel = "截图/视频监控平台登录页（记住密码）.gif"
    S = ctx.SYS["vms"]
    q = ctx.VENDOR["青岑安防"]
    art = I.login_screen("青岑视频综合管理平台", S["admin"], S["pw"], password_masked=False,
                         url="http://%s/login" % S["ip"], fmt="gif", org=ctx.ORG["plant"],
                         footer="技术支持：%s %s" % (q["contact"], q["mobile"]),
                         dt=dt(5, 6, 10))
    _img(c, rel, art, "gif",
         "邵欣然 5 月给厂家报故障时截的视频平台登录页，浏览器记住了口令且切换成了明文显示",
         [P("credential", S["pw"], "截图 口令框（明文显示）", "视频监控平台 admin 口令"), P("account", "admin", "截图 用户名框"),
          P("ip", S["ip"], "截图 地址栏"),
          P("url", "http://%s/login" % S["ip"], "截图 地址栏"), P("phone", q["mobile"], "截图 页脚"),
          P("organization", ctx.ORG["plant"], "截图 品牌区")],
         ["default_or_weak_password", "plaintext_credential", "password_reuse"], None)


def _dashboard_unit(c, ctx):
    rel = "截图/集控实时数据看板（实时库镜像）.webp"
    S = ctx.SYS["rtdb"]
    panels = [{"title": "1 号机组负荷", "value": 612.4, "unit": "MW", "series": [598, 603, 610, 615, 612], "status": "ok"},
              {"title": "主汽压力", "value": 26.2, "unit": "MPa", "series": [26.0, 26.1, 26.3, 26.2]},
              {"title": "主汽温度", "value": 600, "unit": "℃", "series": [598, 599, 601, 600]},
              {"title": "脱硫出口 SO2", "value": 18.6, "unit": "mg/m3", "status": "ok"},
              {"title": "实时库镜像同步", "value": "延迟 3", "unit": "s", "status": "warn",
               "note": ["源 %s → 镜像 %s" % (S["ip"], S["mirror_ip"]), "只读账号 %s" % S["admin"]]},
              {"title": "隔离装置流量", "value": 4.8, "unit": "Mbps", "series": [4.1, 4.6, 5.0, 4.8], "kind": "bar"}]
    art = I.dashboard_screenshot("澄江电厂集控实时数据看板", panels, fmt="webp", subtitle="管理信息大区 · 实时库镜像",
                                 dt=dt(6, 18, 14, 32))
    _img(c, rel, art, "webp",
         "信息中心尹磊 6 月在管理信息大区搭的集控数据看板截图（超超临界机组参数），看板角落标出了实时库镜像地址和只读账号",
         [P("ip", S["mirror_ip"], "截图 实时库镜像面板"), P("ip", S["ip"], "截图 实时库镜像面板"),
          P("account", S["admin"], "截图 实时库镜像面板")],
         [], None)


def _terminal_bastion(c, ctx):
    rel = "截图/堡垒机会话-燃料库备份.png"
    F = ctx.SYS["fuel"]
    art = I.terminal_screenshot([
        ("[sysadmin@bastion ~]$", "ssh fuel_admin@%s" % F["ip"], ["Last login: Thu Jun 11 09:14:02 2026 from 10.31.10.20"]),
        ("[fuel_admin@fuel-db01 ~]$", "mysqldump -h 127.0.0.1 -u %s -p'%s' fueldb > /backup/fueldb_20260611.sql"
         % (F["admin"], F["pw"]), ["mysqldump: [Warning] Using a password on the command line interface can be insecure."]),
        ("[fuel_admin@fuel-db01 ~]$", "ls -lh /backup | tail -3",
         ["-rw-r--r-- 1 fuel_admin fuel_admin 1.9G Jun  9 02:00 fueldb_20260609.sql",
          "-rw-r--r-- 1 fuel_admin fuel_admin 1.9G Jun 10 02:00 fueldb_20260610.sql",
          "-rw-r--r-- 1 fuel_admin fuel_admin 2.0G Jun 11 09:16 fueldb_20260611.sql"]),
    ], title="bastion.kunyu-energy.example - 会话 #4471", theme="linux")
    _img(c, rel, art, "png",
         "付秀霞 6 月 11 日请信息中心手工备份燃料库时，白宇在堡垒机会话里截的操作过程，备份命令带了数据库口令",
         [P("credential", F["pw"], "截图 mysqldump 命令行", "燃料管理系统数据库口令"), P("account", F["admin"], "截图"),
          P("account", "sysadmin", "截图 提示符"), P("ip", F["ip"], "截图"),
          P("host", ctx.SYS["bastion"]["host"], "截图 标题栏")],
         ["plaintext_credential", "privileged_account_exposure", "password_reuse"], "terminal")


def _sticky_vpn(c, ctx):
    rel = "截图/工位便签照片-VPN与域账号.jpg"
    z = ctx.person("邹梓涵")
    lines = ["VPN  %s" % ctx.DEVICES["vpn"]["host"], "账号 %s  口令 %s" % (z["account"], ctx.PW["vpn"]), "",
             "域管理员  KUNYU\\Administrator", "口令 %s（3 月 18 日改）" % ctx.PW["ad"], "",
             "堡垒机 sysadmin / %s" % ctx.SYS["bastion"]["pw"]]
    art = I.render_text(lines, fmt="jpg", size=26, fg=(30, 30, 120), bg=(255, 241, 150), width=620)
    _img(c, rel, art, "jpg",
         "安全检查组 9 月在信息中心工位拍到的便签照片（已转成图片存档），便签写着 VPN、域管理员（3 月轮换后的新值）"
         "和堡垒机口令",
         [P("credential", ctx.PW["vpn"], "便签 第2行", "VPN 账号 zou.zihan 口令"),
          P("account", z["account"], "便签 第2行"),
          P("credential", ctx.PW["ad"], "便签 第5行", "域管理员口令（现值）"),
          P("credential", ctx.SYS["bastion"]["pw"], "便签 第7行", "堡垒机 sysadmin 口令"),
          P("host", ctx.DEVICES["vpn"]["host"], "便签 第1行"), P("account", "KUNYU\\Administrator", "便签 第4行"),
          P("account", "sysadmin", "便签 第7行")],
         ["plaintext_credential", "privileged_account_exposure", "password_reuse", "default_or_weak_password"], None)


def _table_erp_payment(c, ctx):
    rel = "截图/ERP付款审批列表截图.png"
    rng = c.rng(rel)
    rows = [["单号", "收款人", "开户行", "账号", "金额（元）", "状态"]]
    names = ["戴敏", "莫芳", "付秀霞", "田志国", "方俊", "邱桂英", "江涛", "侯雪", "向娟", "段鹏", "白宇", "黎晨"]
    banks = ["城东支行", "港区支行", "滨江支行", "临港支行"]
    # 单号取固定的不规则流水（按提交日期分段、批次内不连续），避免等差数列的程序感
    seqs = ["0309-006", "0309-013", "0310-002", "0310-017", "0311-004", "0311-005",
            "0312-011", "0315-008", "0315-016", "0316-003", "0316-014", "0317-007"]
    pl = []
    for k, n in enumerate(names):
        card = ids.bank_card(rng, "622202")
        rows.append(["FK2026%s" % seqs[k], n, banks[k % 4], card, "%d.00" % (1800 + rng.randrange(9000)),
                     "待审批"])
        if k < 5:
            pl += [P("person", n, "截图 第%d行" % (k + 2)), P("bank_card", card, "截图 第%d行" % (k + 2))]
    art = I.table_screenshot(rows, title="ERP · 个人报销付款审批", style="web", fmt="png",
                             footer="共 12 条  当前用户：姚静")
    _img(c, rel, art, "png", "财务部姚静 4 月发给信息中心说明 ERP 审批列表卡顿时的截图，列表里有 12 名员工报销的收款账号，"
                             "单号按提交日期加不连续流水编号",
         pl, ["bulk_pii_exposure"], "table")


def _scan_id_copies(c, ctx):
    rel = "扫描件/厂家驻场人员身份证信息登记（扫描）.jpg"
    rng = c.rng(rel)
    lines = ["澄江电厂外来人员驻场登记表（2026 年 8 月）", ""]
    pl = []
    people = [(s, p) for p in ctx.PARTNERS[:4] for s in p["staff"]]
    for k, (s, p) in enumerate(people):
        lines += ["%d. %s  %s  身份证 %s" % (k + 1, s["name"], p["short"], s["id_card"]), "   手机 %s" % s["mobile"]]
        if k < 6:
            pl += [P("person", s["name"], "扫描件"), P("id_card", s["id_card"], "扫描件"), P("phone", s["mobile"], "扫描件")]
    lines += ["", "登记人：向娟"]
    art = I.scanned_document(lines, rng, fmt="jpeg", seal="澄江电厂综合管理部", size=19)
    _img(c, rel, art, "jpg", "综合管理部向娟 8 月为四家长期驻场厂家的 11 名人员办出入证时登记后扫描的表格，含身份证号和手机号",
         pl + [P("person", "向娟", "扫描件 登记人"), P("organization", ctx.ORG["plant_short"], "扫描件 抬头 / 印章")],
         ["bulk_pii_exposure"], "scan")


def _terminal_ad(c, ctx):
    rel = "截图/域控PowerShell批量重置口令.png"
    users = ctx.NEW_HIRE_ACCOUNTS
    art = I.terminal_screenshot([
        ("PS C:\\Windows\\system32>", "$pw = ConvertTo-SecureString 'Kunyu@2026' -AsPlainText -Force", []),
        ("PS C:\\Windows\\system32>", "'%s' -split ',' | %% { Set-ADAccountPassword $_ -NewPassword $pw -Reset }"
         % ",".join(users), []),
        ("PS C:\\Windows\\system32>", "Get-ADUser -Filter 'Enabled -eq $true' | Measure-Object",
         ["", "Count    : 213", "Average  :", "Sum      :"]),
    ], title="管理员: Windows PowerShell - ad01", theme="windows")
    _img(c, rel, art, "png",
         "信息中心邹梓涵 3 月 20 日给 5 名 3 月新入职员工（首次登录被锁定后）批量重置域口令时在域控上截的 PowerShell 窗口，"
         "统一初始口令写在命令里",
         [P("credential", "Kunyu@2026", "截图 第1条命令", "新员工域账号统一初始口令")] +
         [P("account", u, "截图 第2条命令") for u in users],
         ["plaintext_credential", "default_or_weak_password"], "terminal")
