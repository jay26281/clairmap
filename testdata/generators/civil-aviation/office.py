"""Word / PowerPoint / 老格式 / OpenDocument 文字与演示 / RTF / OFD（穹翼航空）。"""
from __future__ import annotations

import datetime as _dt

from fmtkit import ids
from fmtkit import images as IMG
from fmtkit import ooxml_encrypt, worddoc
from fmtkit.odf import make_odp, make_odt
from fmtkit.ofd import make_ofd
from fmtkit.ooxml import docx as Dx
from fmtkit.ooxml.pptx import PptxBuilder
from fmtkit.rtf import make_rtf

from ._util import CHECK_DOCX, CHECK_DOCX_PW, MARK, P, dt


def build(c, ctx):
    _dispatch_manual(c, ctx)
    _dcs_handover(c, ctx)
    _vpn_approval(c, ctx)
    _ccheck_encrypted(c, ctx)
    _ffp_interface(c, ctx)
    _q3_inspection(c, ctx)
    _infosec_pptx(c, ctx)
    _dcs_migration_pptx(c, ctx)
    _summer_pptm(c, ctx)
    _legacy_doc(c, ctx)
    _consign_rtf(c, ctx)
    _delay_odt(c, ctx)
    _dispatcher_odp(c, ctx)
    _notice_ofd(c, ctx)


# ---------------------------------------------------------------------------------------------- docx
def _dispatch_manual(c, ctx):
    rel = "运行控制/签派放行与航班运行控制手册（2026版）.docx"
    S, N = ctx.SYS, ctx.NET
    au, rv = ctx.person("商立群"), ctx.person("祁振华")
    b = Dx.DocxBuilder(author=au["name"], dt=dt(3, 16, 10))
    b.title("%s签派放行与航班运行控制手册" % ctx.ORG["short"])
    b.subtitle("2026 年修订版 · 运行控制中心 · " + MARK)
    b.heading("第一章 总则", 1)
    b.paragraph("本手册依据公司运行规范和《运行控制中心工作程序》编制，适用于%s全部定期航班、加班包机和调机航班的"
                "签派放行、飞行动态监控与不正常航班处置。运行控制中心对航班运行实施集中控制，签派员与机长共同对"
                "航班的安全放行负责；任何部门不得绕过运行控制中心直接调整航班计划、机组或飞机。2026 年版主要修订了"
                "三处内容：一是冬春航季起启用新的燃油政策，二是 ACARS 地空数据链网关迁移到运控区新地址，三是"
                "增加了外委签派支持人员的账号管理要求。" % ctx.ORG["full"], indent_first_chars=2)
    b.paragraph("签派员持证上岗，每班至少配备主任签派员 1 名、放行签派员 2 名、运行监控席 1 名和航行情报员 1 名。"
                "交接班时必须在运行控制系统中逐架核对在飞航班、保留故障和备降预案，交接记录保存三年。", indent_first_chars=2)
    b.heading("第二章 放行条件", 1)
    b.paragraph("签派员在放行前须确认：起飞机场、目的地机场和备降机场的实况与预报天气不低于公司运行最低标准；"
                "飞机适航且保留故障符合最低设备清单（MEL）的放行条件；机组资质、近期经历和执勤期满足规定；"
                "签派放行单、舱单和燃油计划经机长签字确认。任何一项不满足时，签派员有权拒绝放行。", indent_first_chars=2)
    b.table([
        ["项目", "国内航线", "", "国际及地区航线", ""],
        ["", "窄体 NX320", "宽体 WX350", "窄体 NX320", "宽体 WX350"],
        ["航线应急燃油", "航程油量 5%", "航程油量 5%", "航程油量 5%", "航程油量 3%（经批准）"],
        ["最后储备油", "30 分钟等待", "30 分钟等待", "30 分钟等待", "30 分钟等待"],
        ["酌情携带油", "机长与签派协商", "", "机长与签派协商", ""],
        ["备降场数量", "1 个", "1 个", "2 个（目的地天气临界时）", "2 个"],
    ], merges=[(0, 0, 1, 0), (0, 1, 0, 2), (0, 3, 0, 4), (4, 1, 4, 2), (4, 3, 4, 4)],
        col_widths_cm=[3.0, 3.0, 3.0, 3.4, 3.4])
    b.paragraph("冬春航季起，澜州云栖至北溟、寒山两条高原及高寒航线的酌情携带油由签派员按当日气象情况单独计算，"
                "并在签派放行单备注栏写明理由。燃油计划由运行控制系统自动生成，签派员人工复核后才能发布。", indent_first_chars=2)
    b.heading("第三章 运行监控与地空通信", 1)
    b.paragraph([
        "运行控制系统（%s，地址 %s）是签派放行和飞行动态监控的主系统，数据库为 %s。ACARS 地空数据链网关原地址为"
        % (S["soc"]["host"], S["soc"]["ip"], S["soc"]["db"]),
        Dx.Del("10.101.30.14", author=rv["name"], dt=dt(3, 18, 16)),
        Dx.Ins(S["acars"]["ip"], author=rv["name"], dt=dt(3, 18, 16)),
        "，负责接收飞机下传的 OOOI 报（推出、起飞、落地、滑入）、位置报和发动机状态报文，并把签派员上传的"
        "天气更新、放行变更推送到驾驶舱。网关经数据链服务商专线接入，对端地址段 %s。" % N["acars_wan"],
    ], indent_first_chars=2)
    b.paragraph([
        "运行控制系统应用管理账号由信息技术部统一保管，",
        Dx.Comment(Dx.Run("夜班遇到系统故障时值班经理可以电话申请临时授权"),
                   "运控系统应用管理账号 %s 的口令 3 月 17 日已改为 %s，值班经理柜里的纸条请撕掉。" % (
                       S["soc"]["admin"], S["soc"]["pw"]), author=rv["name"], initials="QZH", dt=dt(3, 17, 22)),
        "，信息技术部值班人员远程协助并在堡垒机留存操作录像。",
    ], indent_first_chars=2)
    b.paragraph("运行监控席每 15 分钟检查一次在飞航班的位置报，连续 30 分钟未收到位置报的航班按失去联络程序处置："
                "先通过 ACARS 发送询问报文，再经空管单位协调甚高频联络，仍无法建立联系时立即报告值班经理。", indent_first_chars=2)
    b.heading("第四章 不正常航班处置", 1)
    b.numbered([
        "预计延误超过 2 小时的航班，签派员在运行控制系统中发布延误预警，同步通知地面服务部和客舱服务部。",
        "因天气取消或备降时，签派员负责协调机组执勤期，机组排班员在机组排班系统中更新后续任务。",
        "出现机械故障需要换机时，维修控制员确认可用飞机后由签派员发布换机指令，地服重新打印登机牌。",
        ("换机后离港系统中的座位图由离港系统工程师协助刷新。", 1),
        "大面积延误时启动《大面积航班延误信息系统保障预案》，信息技术部派员进驻运控中心。",
    ])
    b.paragraph("签派放行单、飞行计划、气象资料和航行通告的电子归档统一存放在运行控制中心共享目录，访问需使用域账号。",
                indent_first_chars=2)
    b.hyperlink("签派放行资料归档", "file:///\\\\fs02.corp.qiongyi-air.example\\运控中心\\放行归档\\2026\\",
                prefix="共享目录：")
    b.hyperlink("运行规范修订说明", "https://wiki.qiongyi-air.example/occ/ops-spec-rev?rev=2026",
                prefix="修订说明：")
    b.heading("第五章 职责分工", 1)
    b.bullets(["运行控制中心：签派放行、动态监控、不正常航班处置、ACARS 报文管理。",
               "机务工程部：飞机适航状态、保留故障、换机建议。",
               "飞行部：机长决策、机组资质与执勤期管理。",
               "信息技术部：运行控制系统、ACARS 网关与机组排班系统的运维与账号管理。"])
    b.header("%s 运行控制中心受控文件 %s" % (ctx.ORG["full"], MARK))
    b.footer(MARK, page_number=True)
    b.properties(title="签派放行与航班运行控制手册（2026版）", subject="签派放行", author=au["name"],
                 last_modified_by=rv["name"], company=ctx.ORG["full"], manager=rv["name"],
                 keywords="签派放行;运行控制;ACARS;" + MARK, description="2026 年修订稿，运行规范附件",
                 category="受控手册", revision=11, custom={"受控编号": "QY-OCC-MAN-002", "密级": "内部"})
    b.attached_template("https://templates.qiongyi-air.example/office/qy-controlled-manual.dotx")
    art = b.build()
    c.add(rel, art, fmt="docx",
          scenario="运行控制中心值班经理商立群 2026 年 3 月起草、主任祁振华审阅修订的签派放行手册送审稿，"
                   "审阅批注里写了运控系统应用管理账号的新口令",
          planted=[P("credential", S["soc"]["pw"], "批注（祁振华，3 月 17 日）", "运行控制系统应用管理账号口令"),
                   P("account", S["soc"]["admin"], "批注"),
                   P("ip", S["acars"]["ip"], "第三章插入修订"), P("ip", "10.101.30.14", "第三章删除修订（旧地址）"),
                   P("ip", S["soc"]["ip"], "第三章正文"), P("cidr", N["acars_wan"], "第三章正文"),
                   P("host", S["soc"]["host"], "第三章正文"),
                   P("business_system", S["soc"]["name"], "第三章正文"),
                   P("url", "https://templates.qiongyi-air.example/office/qy-controlled-manual.dotx", "settings.xml 远程模板"),
                   P("url", "https://wiki.qiongyi-air.example/occ/ops-spec-rev?rev=2026", "超链接"),
                   P("organization", ctx.ORG["full"], "文档属性 Company"),
                   P("person", rv["name"], "文档属性 Manager / LastModifiedBy"),
                   P("department", "运行控制中心", "页眉")],
          risks=["sensitive_hidden_content", "external_reference_honeytoken", "plaintext_credential",
                 "privileged_account_exposure"],
          features=["comment", "revision", "merged_cells", "doc_properties", "external_template", "unc_path",
                    "multi_row_header"])


def _terminal_dcs(ctx):
    S = ctx.SYS["dcs"]
    return IMG.terminal_screenshot([
        ("[dcsadmin@lzy-dcsfe01 ~]$", "systemctl status dcs-gateway --no-pager | head -4",
         ["● dcs-gateway.service - QY departure control front-end", "   Active: active (running) since Mon 2026-09-14",
          "   Main PID: 2817 (java)"]),
        ("[dcsadmin@lzy-dcsfe01 ~]$", "chage -l dcsadmin | head -3",
         ["Last password change                : Mar 08, 2022", "Password expires                    : never",
          "Account expires                     : never"]),
        ("[dcsadmin@lzy-dcsfe01 ~]$", "ip -4 addr show ens192 | grep inet", ["    inet %s/24 brd 10.101.50.255" % S["ip"]]),
    ], title="dcsadmin@%s" % S["host"], fmt="png", theme="linux", width=900, min_rows=14)


def _dcs_handover(c, ctx):
    rel = "离港系统/离港前置机交接说明（窦立伟→樊静怡）.docx"
    S = ctx.SYS["dcs"]
    a, bp = ctx.person("窦立伟"), ctx.person("樊静怡")
    shot = _terminal_dcs(ctx)
    V = ctx.VENDOR["云衡航信"]
    b = Dx.DocxBuilder(author=a["name"], dt=dt(9, 22, 17))
    b.title("澜州云栖机场离港前置机交接说明")
    b.subtitle("信息技术部 · 交接人 %s · 接收人 %s · %s" % (a["name"], bp["name"], MARK))
    b.heading("1. 系统在值机链路里的位置", 1)
    b.paragraph("%s（%s，%s）是航站楼值机业务与云衡航信托管离港主机之间的本地枢纽：订座系统把旅客值机状态推到"
                "托管主机，前置机上的报文转换服务再把取票、选座、登机牌打印请求翻译成柜台客户端（CUPPS）和自助值机机"
                "能用的报文，打印队列统一由前置机排队下发。登机牌、行李条打印慢，先查这里。值机高峰为每天"
                " 06:00—09:00 与 16:00—19:00 两个波次，高峰时段不做任何变更操作；值机终端的日常维护自 10 月起"
                "移交樊静怡，交接内容不涉及托管离港主机的配置。交接期间地面服务部值机主管牛家豪知情。"
                % (S["name"], S["host"], S["ip"]), indent_first_chars=2)
    b.heading("2. 设备与运行节奏", 1)
    b.table([
        ["项目", "内容", "说明"],
        ["前置机", "%s / %s" % (S["host"], S["ip"]), "9 月 15 日割接后的虚拟机，旧机 lzy-dcsfe00 待消磁"],
        ["前置库", "Oracle DCSFE（同机部署）", "缓存值机状态，02:30 与订座系统对账"],
        ["报文转换服务", "dcs-msgconv（dcsadmin 身份运行）", "改口令要厂家驻场配合，见第 3 节"],
        ["值机柜台", "LZY-CKI-01～36 / 10.101.50.101～136", "T2 航站楼 A、B 岛，CUPPS 7.4.2 客户端"],
        ["自助值机机", "LZY-KSK-01～18 / 10.101.52.11～28", "厂家维护口令未改，见安全检查报告"],
        ["离港主机", "云衡航信托管", "专线经 %s 接入" % ctx.DEVICES["apt_rtr"]["name"]],
        ["厂家支持", "%s %s" % (V["short"], V["contact"]), "电话 " + V["mobile"]],
    ], col_widths_cm=[2.6, 6.0, 6.4])
    b.heading("3. 账号与口令", 1)
    b.paragraph(["操作系统和前置库共用管理账号 %s，" % S["admin"],
                 "口令 2022 年 3 月上线以来没动过：报文转换服务 dcs-msgconv 把这个账号写死在服务配置里，"
                 "改口令必须由云衡航信驻场工程师改服务配置再重启服务，只能排在凌晨 02:00—04:00 的航班间隙窗口做。",
                 Dx.Run("当前口令：%s（值机终端本地管理员口令与之相同，交接后请找霍明一起统一改）" % S["pw"], hidden=True),
                 "口令同时写在交接本里，9 月 30 日夜班我陪你在前置机上登一次，改完的口令只进运维口令库。"], indent_first_chars=2)
    b.paragraph("值机柜台终端用 ckiop 账号自动登录，只给运行值机客户端和打印服务两个权限。前置机的定时任务也以 "
                "dcsadmin 身份跑：02:30 旅客值机状态对账、03:00 打印队列清理。要动账号前先把这两个定时任务停掉，"
                "否则对账缺一天的记录，收入结算和行李查询都要跟着对不平。", indent_first_chars=2)
    b.heading("4. 日常巡检与对账", 1)
    b.numbered(["05:30 首班值机开放前看 dcs-gateway 服务状态（截图如下）和打印队列积压数。",
                "每周一查 DCS_PAX_HIST 表空间，超过 80% 就通知谭博文扩容或归档。",
                "02:30 对账异常时，先比对待账文件行数再查错行，不要直接重跑对账作业。",
                "每月第一个周二与订座系统核对前一天全部离港航班的值机人数与登机人数。",
                "柜台报“登机牌打印卡住”，先看打印队列滞留的柜台号，再看接入路由器到离港主机的专线时延。"])
    b.image(shot.data, width_cm=14, descr="前置机终端截图", caption="图 1 前置机服务状态与账号口令期限")
    b.heading("5. 遗留问题", 1)
    b.bullets(["B 岛 23 号柜台行李条打印机偶发走纸偏移，已报地服设备组更换走纸轮。",
               "旧前置机 lzy-dcsfe00 硬盘尚未消磁，内含 2022 年以来的值机缓存，处置需安全监察部见证。",
               "云衡航信远程支持要先提交外委远程接入申请、经霍明审批后从机场 VPN 进入；前置机上不装任何远控软件，"
               "厂家要临时开端口一律走变更单。"])
    b.heading("6. 应急处置与人工值机", 1)
    b.paragraph("dcs-gateway 服务异常，先在前置机重启并观察 3 分钟，柜台能正常提取旅客就不用升级。连续两次重启失败，"
                "通知值机主管启动人工值机：启用 T1 应急柜台，手工登机牌加手写行李牌，同时电话云衡航信值班工程师。"
                "DCS_PAX_HIST 表空间接近写满时，先手工触发一次归档作业把历史值机记录搬去归档库；严禁删数据文件或"
                "truncate——前置库与订座系统的对账靠这些记录，缺一天的账收入结算就对不平。", indent_first_chars=2)
    b.paragraph("托管主机专线全部中断时按专线故障处理：看接入路由器接口状态确认是不是机场侧光缆问题，请机场地服"
                "协调他们的公共柜台备份链路。值机终端只允许接值机 VLAN——哪怕专线断了，也不能把柜台终端改接机场"
                "公共 Wi-Fi 或手机热点来抢恢复，宁可让旅客多等十分钟走人工柜台。故障处置完成后 24 小时内在 IT 服务台"
                "提故障单，把处置过程补进交接班记录，邮件抄送地面服务部和安全监察部各一人。", indent_first_chars=2)
    b.paragraph("交接后的适应安排：第一周跟随早班巡检并独立完成一次表空间检查；第二周在云衡驻场工程师指导下过一遍"
                "报文转换服务的配置目录；第三周起独立处理打印队列类告警，重大操作前电话跟我确认一次，并抽空把近一年"
                "的离港系统故障单翻一遍。", indent_first_chars=2)
    b.paragraph("交接人：%s（工号 %s，手机 %s）    接收人：%s（工号 %s，手机 %s）    见证：牛家豪"
                % (a["name"], a["emp_id"], a["mobile"], bp["name"], bp["emp_id"], bp["mobile"]))
    b.header("信息技术部内部交接资料 " + MARK)
    b.footer(MARK, page_number=True)
    b.properties(title="离港前置机交接说明", author=a["name"], last_modified_by=a["name"], company=ctx.ORG["full"],
                 keywords="离港;前置机;交接;" + MARK)
    art = b.build()
    c.add(rel, art, fmt="docx",
          scenario="离港系统工程师窦立伟 2026 年 9 月底调去新航站楼项目前写给樊静怡的离港前置机交接说明，"
                   "按值机链路、运行节奏、对账与人工值机预案重写，管理口令写成隐藏文字，正文贴了一张前置机终端截图",
          planted=[P("credential", S["pw"], "第 3 节隐藏文字", "离港前置机与前置库管理账号口令"),
                   P("account", S["admin"], "第 3 节正文"),
                   P("ip", S["ip"], "第 2 节表格 / 图 1 截图"), P("host", S["host"], "第 2 节表格"),
                   P("phone", a["mobile"], "末段签字栏"), P("phone", bp["mobile"], "末段签字栏"),
                   P("person", a["name"], "末段签字栏"), P("person", bp["name"], "末段签字栏"),
                   P("phone", V["mobile"], "第 2 节表格（厂家支持）"),
                   P("business_system", S["name"], "第 1 节正文")],
          risks=["plaintext_credential", "privileged_account_exposure", "sensitive_hidden_content"],
          features=["hidden_text", "embedded_image_ocr", "doc_properties"],
          ocr_text=shot.meta["ocr_lines"])


def _vpn_approval(c, ctx):
    rel = "机场VPN/机场VPN接入审批单-翼维航空-202608.docm"
    V = ctx.VENDOR["翼维航空"]
    ap, it = ctx.person("霍明"), ctx.person("冉思远")
    vmail = "zhuo.wenliang@" + V["domain"]
    b = Dx.DocxBuilder(author=ap["name"], dt=dt(7, 28, 9, 30))
    b.title("机场 VPN 外委单位接入审批单")
    b.subtitle("编号 AVPN-2026-0731 · " + MARK)
    b.paragraph("根据公司《外委单位远程接入管理规定》，外委维修单位远程访问机务维修系统须逐次审批，一事一单，"
                "有效期不超过 30 天。本次申请由%s提出，用于 B-Q306 飞机 C 检期间在其机库现场录入工卡执行记录、"
                "查询适航指令和服务通告。审批通过后由信息技术部开通临时账号，访问路径为“机场 VPN → 运维堡垒机 → "
                "机务维修系统 Web 端”，全程审计，C 检结束当日注销。" % V["name"], indent_first_chars=2)
    b.table([
        ["申请单位", V["name"], "", "联系人", V["contact"]],
        ["联系电话", V["mobile"], "", "邮箱", vmail],
        ["访问目标", "%s（%s）" % (ctx.SYS["mro"]["host"], ctx.SYS["mro"]["ip"]), "", "访问时段",
         "2026-08-03 07:00 至 2026-08-28 22:00"],
        ["作业内容", "C 检工卡执行记录录入、非例行工卡开具、航材领用申请，不得导出整机履历", "", "", ""],
        ["公司陪同", "%s（%s）" % (ap["name"], ap["mobile"]), "", "审批", it["name"]],
    ], merges=[(0, 1, 0, 2), (1, 1, 1, 2), (2, 1, 2, 2), (3, 1, 3, 4), (4, 1, 4, 2)],
        col_widths_cm=[2.6, 4.6, 1.0, 2.2, 4.6])
    b.heading("开通信息（信息技术部填写）", 2)
    b.paragraph("VPN 地址：https://%s/  临时账号：yiwei-zwl  初始口令：%s（外委账号首次登录强制改口令的策略尚未上线，"
                "请陪同人员提醒对方首次登录后自行修改）。" % (ctx.DEVICES["vpn"]["host"], ctx.PW["vpn"]))
    b.paragraph("堡垒机地址：%s，堡垒机账号 yiwei-zwl，只授权访问机务维修系统 Web 端 443 端口，禁止 SSH 与文件传输。"
                % ctx.SYS["bastion"]["host"])
    b.heading("注意事项", 2)
    b.numbered(["接入终端必须是翼维航空登记在册的机库工作站，安装正版防病毒软件且病毒库在 7 天以内。",
                "工卡录入时不得截屏或拍照，涉及飞机构型数据的页面只能在线查看。",
                "接入方发现系统异常时立即停止操作并电话通知维修控制员包俊杰。",
                "B-Q306 出厂放行前，翼维把远程录入的工卡清单交维修控制核对，陪同人员在清单末页签名。",
                "审批单打印一式两份，一份交信息技术部存档，一份随 C 检工作包归档。"])
    b.heading("访问记录（陪同人员填写）", 2)
    b.table([["时间", "操作内容", "结果", "陪同人确认"],
             ["08-03 07:20", "VPN 登录、堡垒机二次认证", "成功", ap["name"]],
             ["08-05 10:40", "录入 C 检例行工卡 212 张", "完成", ap["name"]],
             ["08-11 15:05", "开具非例行工卡 NRC-B306-C2-0047（后货舱地板梁腐蚀）", "已提交工程评估", ap["name"]],
             ["08-19 09:30", "提交航材领用申请 18 项", "航材计划员审核通过", ap["name"]],
             ["08-26 18:10", "作业结束，退出系统与 VPN", "账号已禁用", ap["name"]]],
            col_widths_cm=[2.4, 6.4, 3.6, 2.6])
    b.paragraph("访问期间接入方共登录 41 次，未发生越权访问。8 月 14 日接入方曾尝试从机务维修系统导出 B-Q306 整机履历，"
                "被系统权限拦截，信息技术部已书面提醒。C 检期间非例行工卡共开具 63 张，其中结构类 21 张，"
                "全部由结构修理工程师裴志刚完成工程评估。", indent_first_chars=2)
    b.paragraph("信息技术部对本次接入的总体评价：接入方按审批范围作业，录入及时。发现两个问题：一是外委账号初始口令"
                "全部相同且长期不改，二是接入方工作站曾出现病毒库过期一天的情况。前者已列入第三季度安全检查整改项"
                "（2026-10-09 检查报告第四节）。",
                indent_first_chars=2)
    b.paragraph("后续同类接入仍须重新审批，不得沿用本单开通的账号；如作业需要延期，应在有效期届满前一个工作日重新"
                "提交申请，由信息技术部部长审批后另行开通。")
    b.paragraph("补记说明：本单 2026 年 7 月 28 日签发；8 月 3 日至 8 月 26 日的访问记录、8 月 14 日拦截事件及上述评价"
                "由陪同人员在归档前补记，10 月 9 日随第三季度安全检查报告一并归档。")
    b.paragraph("表头的申请编号与审批人栏由文档里的宏按 OA 流程号回填；工卡号一栏须手工填写 B-Q306 工作包号，宏不处理。")
    b.paragraph("陪同人员职责：每日核对接入方当日登录次数与操作内容，发现接入方在非审批时段登录、访问非 B-Q306 工作包的"
                "数据或尝试下载附件时，立即在堡垒机上中断会话并报告信息技术部值班电话；C 检出厂当天由陪同人员在 VPN "
                "管理台确认账号已禁用，并把禁用截图附在本审批单后归档，同时在外委账号台账中登记注销日期。", indent_first_chars=2)
    b.paragraph("外委方现场负责人 %s（签名）    信息技术部部长 %s（批准）    陪同 霍明    2026-07-28" % (V["contact"], it["name"]))
    b.properties(title="机场 VPN 外委单位接入审批单", author=ap["name"], last_modified_by=ap["name"],
                 created=dt(7, 28, 9, 30), modified=dt(10, 9, 16), revision=4,
                 company=ctx.ORG["full"], keywords="机场VPN;外委;审批;" + MARK, category="审批表单")
    vba = ("Attribute VB_Name = \"Module1\"\n"
           "' 外委接入审批单：打开时写入申请编号（虚构测试宏）\n"
           "Sub AutoOpen()\n"
           "    ActiveDocument.Variables(\"ApplyNo\").Value = \"AVPN-2026-0731\"\n"
           "    ActiveDocument.Variables(\"Approver\").Value = \"冉思远\"\n"
           "End Sub\n")
    art = b.build(macro=True, vba_module_code=vba)
    c.add(rel, art, fmt="docm",
          scenario="信息技术部网络安全工程师霍明 7 月底为翼维航空 C 检期间远程录入工卡开通机场 VPN 时填写的带宏审批单，"
                   "开通信息栏里写着外委账号统一初始口令",
          planted=[P("credential", ctx.PW["vpn"], "开通信息栏", "机场 VPN 外委临时账号初始口令"),
                   P("account", "yiwei-zwl", "开通信息栏"),
                   P("url", "https://%s/" % ctx.DEVICES["vpn"]["host"], "开通信息栏"),
                   P("host", ctx.SYS["bastion"]["host"], "开通信息栏"),
                   P("organization", V["name"], "申请单位"), P("email", vmail, "表格 邮箱"),
                   P("phone", V["mobile"], "表格 联系电话"), P("phone", ap["mobile"], "表格 公司陪同"),
                   P("ip", ctx.SYS["mro"]["ip"], "表格 访问目标")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"],
          features=["macro_flag", "merged_cells", "doc_properties"])


def _ccheck_encrypted(c, ctx):
    rel = CHECK_DOCX
    au = ctx.person("喻婷婷")
    V = ctx.VENDOR["翼维航空"]
    dept_of = {s["name"]: s["dept"] for s in ctx.STAFF}
    b = Dx.DocxBuilder(author=au["name"], dt=dt(7, 20, 15))
    b.title("B-Q306 飞机 C 检工作包与外委费用")
    b.subtitle("机务工程部 · 2026 年 7 月 · " + MARK)
    b.heading("一、检修安排", 1)
    b.paragraph("B-Q306（NX320，出厂序号 QX-1187）计划于 2026 年 8 月 2 日晚执行完当日航班后调机至%s机库，8 月 3 日开工，"
                "8 月 26 日完成全部工卡并出厂试飞，8 月 28 日恢复航班，总停场 26 天。本次为该机第二次 C 检，"
                "工作包包括例行工卡 1,486 张、适航指令 14 项、服务通告 22 项、客舱改装 1 项（经济舱座椅更换）。"
                % V["name"], indent_first_chars=2)
    b.heading("二、组织与联系人", 1)
    roles = [("机务总负责", "鲁国强"), ("维修控制", "包俊杰"), ("工程技术", "喻婷婷"), ("结构评估", "裴志刚"),
             ("航线放行", "阎振宇"), ("质量审核", "申立"), ("航材计划", "舒雅"), ("QAR 数据确认", "解晴"),
             ("机组资源协调", "楚怡"), ("现场信息终端支持", "康小雨"), ("外委项目经理（翼维）", None),
             ("生产控制接口（信息技术部）", "谭博文")]
    b.table([["职责", "姓名", "单位", "手机"]] +
            [[role, ctx.person(n)["name"], dept_of[n], ctx.person(n)["mobile"]] if n else
             [role, V["contact"], V["short"], V["mobile"]]
            for role, n in roles], col_widths_cm=[3.6, 2.4, 3.2, 3.8])
    b.heading("三、重点工作项目", 1)
    b.numbered(["结构：后货舱地板梁与座椅滑轨腐蚀检查，机身 47—52 框蒙皮搭接处详细目视检查。",
                "发动机：两台发动机孔探检查，左发高压涡轮一级叶片按服务通告复查涂层剥落。",
                "起落架：主起落架减震支柱勤务，前起落架转弯作动筒更换密封件。",
                "航电：飞行数据采集组件软件升级，QAR 存储卡改为无线快速下载模块。",
                "客舱：经济舱 156 座座椅更换为新型轻量化座椅，同时更换全部座椅套。"])
    b.heading("四、费用与外委", 1)
    b.paragraph("本次 C 检预算 1,268 万元，其中外委工时费 486 万元（工时单价 420 元，预计 11,570 工时），航材与消耗件 "
                "592 万元，客舱座椅改装 168 万元，孔探与无损检测 22 万元。外委合同金额、工时单价与付款节点属于商业"
                "敏感信息，本工作包仅限 C 检项目组成员查阅，因此文档已加密，打开口令由机务工程部单独通知。",
                indent_first_chars=2)
    b.heading("五、关键节点", 1)
    b.table([["节点", "日期", "责任人"],
             ["调机进场", "2026-08-02", ctx.person("包俊杰")["name"]],
             ["开工会", "2026-08-03", ctx.person("鲁国强")["name"]],
             ["非例行工卡关闭", "2026-08-22", ctx.person("裴志刚")["name"]],
             ["出厂试飞", "2026-08-26", ctx.person("蓝天佑")["name"]],
             ["恢复航班", "2026-08-28", ctx.person("祁振华")["name"]]])
    b.paragraph("C 检期间每日 16:30 召开现场协调会，会议纪要当晚上传机务维修系统的项目附件区。翼维航空进场人员名单、"
                "执照与授权复印件由机务工程部审核，进场前三天完成。发生任何飞机损伤、工具遗失或人员受伤事件，"
                "外委项目经理须在 30 分钟内报告维修控制员。", indent_first_chars=2)
    b.heading("六、质量与适航要求", 1)
    b.paragraph("全部工卡执行记录必须在机务维修系统中录入并由具备相应授权的人员签署，纸质工卡与系统记录每日核对一次。"
                "非例行工卡涉及结构修理的，修理方案须经结构修理工程师评估并引用结构修理手册的具体章节，超手册范围的"
                "修理须报请厂家出具修理方案。适航指令执行情况由工程技术员逐项核对并在系统中关闭。", indent_first_chars=2)
    b.paragraph("出厂前由质量审核员申立组织放行前检查，重点核对工卡完成率、保留项目和航材合格证。出厂试飞由飞行部指派"
                "机长执行，试飞中发现的问题由外委方在 48 小时内排除，排除前飞机不得投入航班运行。", indent_first_chars=2)
    b.paragraph("C 检期间机务维修系统的外委账号由信息技术部按审批单开通，账号只能访问 B-Q306 的工作包，"
                "C 检结束当日注销；QAR 无线下载模块改装后的首次数据由星舟数据核对译码结果。", indent_first_chars=2)
    b.heading("七、航材与工具保障", 1)
    b.paragraph("C 检所需航材由航材计划员舒雅在开工前两周完成备件清单核对，周转件优先从衡宇航材寄售库领用，寄售库缺件的"
                "提前向供应商下单；长周期件（地板梁型材、座椅滑轨）已于 7 月中旬到货并完成入库检验。外委方自带的专用工具"
                "须在进场时登记编号与校验有效期，出场前逐件清点，工具遗失按外来物防范程序处理，未找到前飞机不得出厂。C 检结束后十个工作日内，航材计划员汇总本次实际消耗与预算差异，报机务工程部部长审阅，差异超过百分之十的项目须书面说明原因并提出下次定检的改进措施。"
                "C 检拆下的可修件由航材管理系统生成送修单，送修周期超过 30 天的及时报告维修控制员调整后续计划。",
                indent_first_chars=2)
    b.properties(title="B-Q306 C 检工作包与外委费用", author=au["name"], company=ctx.ORG["full"],
                 keywords="C检;外委;" + MARK)
    plain = b.build().data
    data = ooxml_encrypt.encrypt_ooxml(plain, CHECK_DOCX_PW, rng=c.rng(rel))
    gq, pz = ctx.person("鲁国强"), ctx.person("裴志刚")
    c.add(rel, data, fmt="docx",
          scenario="机务工程部工程技术员喻婷婷 2026 年 7 月编制的 B-Q306 C 检工作包，含外委工时单价与费用，"
                   "按项目组要求用 Word 口令加密后发给项目组成员",
          planted=[P("person", gq["name"], "第二节表格"), P("phone", gq["mobile"], "第二节表格"),
                   P("phone", pz["mobile"], "第二节表格"), P("phone", V["mobile"], "第二节表格"),
                   P("organization", V["name"], "第一节"), P("department", "机务工程部", "第二节表格")],
          risks=["bulk_pii_exposure"], features=["password_required"], password=CHECK_DOCX_PW)


def _ffp_interface(c, ctx):
    rel = "常旅客/常旅客系统积分接口说明V2.4.docx"
    F = ctx.SYS["ffp"]
    au, rv = ctx.person("谭博文"), ctx.person("苗宇航")
    old_pw = "FfpPartner@2022"
    jdbc = "jdbc:mysql://%s:3306/ffpdb?user=ffp_partner&useSSL=false&characterEncoding=utf8" % F["ip"]
    b = Dx.DocxBuilder(author=au["name"], dt=dt(5, 12, 10), track_revisions=True)
    b.title("常旅客系统积分接口说明")
    b.subtitle("V2.4 · 信息技术部数据库组 · " + MARK)
    b.heading("1 概述", 1)
    b.paragraph("常旅客系统（%s，地址 %s）管理“穹翼云程”会员的账户、等级、积分累积与兑换。合作伙伴（联名信用卡、"
                "酒店、租车）通过本接口向会员账户补登积分，官网与 App 通过同一接口查询积分余额。合作伙伴一律经互联网"
                "网关访问 REST 接口，禁止直连数据库；只读报表库仅向公司内部的收益管理和财务对账开放。"
                % (F["host"], F["ip"]), indent_first_chars=2)
    b.heading("2 内部报表库连接", 1)
    b.paragraph("收益管理与财务对账使用报表库只读账号 ffp_partner，JDBC 连接串如下：")
    b.paragraph(Dx.Run(jdbc, font="Consolas", size=9))
    b.paragraph(["只读账号口令：",
                 Dx.Del(old_pw, author=rv["name"], dt=dt(5, 14, 11)),
                 Dx.Ins(F["pw"], author=rv["name"], dt=dt(5, 14, 11)),
                 "（2026 年 5 月随报表库迁移统一更换，请各报表任务同步修改数据源配置）。"])
    b.heading("3 积分补登接口", 1)
    b.paragraph("接口地址 https://%s/openapi/v2/，认证使用 HMAC-SHA256 签名：请求头携带 X-QY-AppId、X-QY-Timestamp 与"
                "X-QY-Sign，签名原文为“方法 + 路径 + 时间戳 + 请求体摘要”。时间戳与服务器时间相差超过 300 秒的请求"
                "直接拒绝。每个合作伙伴单独分配 AppId 与 AppSecret，AppSecret 只通过加密邮件发放。" % F["host"])
    b.table([
        ["接口", "方法", "说明", "限流"],
        ["/points/accrual", "POST", "按订单补登积分，订单号重复时返回 409", "50 次/秒"],
        ["/points/balance", "GET", "按会员号查询可用积分与冻结积分", "200 次/秒"],
        ["/points/redeem", "POST", "积分兑换机票或升舱，需会员短信验证码", "20 次/秒"],
        ["/member/tier", "GET", "查询会员等级与保级进度", "100 次/秒"],
    ])
    b.heading("4 积分规则", 1)
    b.paragraph("航段积分按“实际飞行里程 × 舱位系数 × 等级加成”计算：经济舱折扣舱位系数 0.5—1.0，公务舱 1.5，头等舱 2.0；"
                "银卡加成 25%，金卡 50%，白金卡 100%。合作伙伴补登积分不计入定级积分。会员积分有效期为累积当年起 "
                "36 个月，过期积分每季度首日凌晨批量清除，清除前 30 天短信提醒。", indent_first_chars=2)
    b.heading("5 安全要求", 1)
    b.paragraph("积分兑换是常旅客欺诈的高发环节。接口对同一会员 24 小时内跨设备兑换超过 3 次、或兑换航班出发前 2 小时"
                "内的新增兑换自动转人工审核；合作伙伴补登单笔超过 5 万积分需双人复核。报表库只读账号不得用于任何"
                "对外接口，查询结果导出须经常旅客运营主管审批。", indent_first_chars=2)
    b.heading("6 常见问题", 1)
    b.paragraph("签名校验失败多为请求体摘要计算时使用了格式化后的 JSON；积分补登返回 409 说明订单号已登记过，"
                "合作伙伴应先调用查询接口确认，不要更换订单号重复提交。", indent_first_chars=2)
    b.paragraph("会员投诉积分未到账时，客服先在常旅客系统查询航段的累积状态：状态为“待匹配”说明离港系统的乘机记录还没有"
                "回传，一般在航班落地后 48 小时内自动匹配；状态为“匹配失败”多是会员姓名拼写或证件号与订座记录不一致，"
                "由常旅客运营组人工补登，补登时须核对电子客票号和登机牌存根。合作伙伴补登失败的订单由对方技术人员"
                "根据接口返回的错误码自行排查，排查不了的通过合作伙伴工单提交，信息技术部在两个工作日内答复。涉及积分被盗兑的投诉一律转常旅客运营主管处理，先冻结账户再调查，调查结论书面告知会员。确认为盗兑的，由常旅客运营组恢复积分、作废已出票的兑换客票，并协助会员向公安机关报案，相关订单与登录日志保存不少于三年。",
                indent_first_chars=2)
    b.heading("7 变更记录", 1)
    b.table([["版本", "日期", "修改人", "说明"],
             ["V2.2", "2025-10-09", au["name"], "增加升舱兑换"],
             ["V2.3", "2026-01-20", au["name"], "调整限流"],
             ["V2.4", "2026-05-14", rv["name"], "报表库迁移，更换只读口令"]])
    b.properties(title="常旅客系统积分接口说明 V2.4", author=au["name"], last_modified_by=rv["name"],
                 company=ctx.ORG["full"], keywords="常旅客;积分;接口;" + MARK)
    art = b.build()
    c.add(rel, art, fmt="docx",
          scenario=("常旅客积分 V2.4 接口给收益管理和财务对账用，谭博文起稿后苗宇航 5 月 14 日开着修订改了报表库连接一节，"
                   "没接受修订就发出去了，删掉的旧只读口令和新口令同时可见"),
          planted=[P("credential", F["pw"], "第 2 节插入修订", "常旅客报表库只读账号口令（新）"),
                   P("credential", old_pw, "第 2 节删除修订", "常旅客报表库只读账号口令（旧，已作废）"),
                   P("account", "ffp_partner", "第 2 节"),
                   P("connection_string", jdbc, "第 2 节连接串"),
                   P("url", "https://%s/openapi/v2/" % F["host"], "第 3 节"),
                   P("ip", F["ip"], "第 1 节"), P("host", F["host"], "第 1 节"),
                   P("business_system", F["name"], "第 1 节")],
          risks=["plaintext_credential", "password_reuse", "sensitive_hidden_content"],
          features=["revision", "doc_properties"])


def _q3_inspection(c, ctx):
    rel = "安全监察/2026年第三季度信息系统安全检查报告.docx"
    au = ctx.person("霍明")
    S = ctx.SYS
    # 严重问题主机清单（保留前 5 条的 host/ip 与 manifest 埋设位置）
    hosts = [(S["dcs"]["host"], S["dcs"]["ip"], "离港前置", "dcsadmin 口令自 2022 年未改，与值机终端本地管理员相同", "严重"),
             ("LZY-KSK-07", "10.101.52.17", "自助值机", "厂家维护口令 kioskmaint 为出厂默认值（抽查 6/18 台）", "严重"),
             (S["qar"]["host"], S["qar"]["ip"], "飞行品质监控（QAR）", "SQL Server 开放 sa 远程登录，qaradmin 为 sysadmin", "严重"),
             (S["acars"]["host"], S["acars"]["ip"], "ACARS 地空数据链", "Telnet 管理口未关闭，维护口令 2021 年后未轮换", "严重"),
             ("crew-db01", "10.101.30.21", "机组排班数据库", "审计日志未开启，postgresql 超级账号可远程", "严重"),
             ("mro-app02", "10.101.40.12", "机务维修应用", "全部检查项符合基线", "符合"),
             ("lzy-gss01", S["gss"]["ip"], "地服保障", "6 个已离场外委装卸账号未按期注销", "一般")]
    b = Dx.DocxBuilder(author=au["name"], dt=dt(10, 9, 16))
    b.title("2026 年第三季度信息系统安全检查报告")
    b.subtitle("信息技术部 · 安全监察部 · 检查日期 2026-09-21 至 2026-09-30 · " + MARK)
    b.heading("一、检查依据与组织", 1)
    b.paragraph("依据局方《关于开展 2026 年度民航行业网络与信息安全检查的通知》（局发明电〔2026〕1888 号，虚构文号）、"
                "公司《信息系统安全基线 V3.0》和旅客服务系统等保三级整改要求，信息技术部与安全监察部于 9 月 21 日至 "
                "30 日对澜州云栖基地的生产系统开展第三季度检查。检查组：信息技术部霍明（组长）、樊静怡，"
                "安全监察部栾欣全程监督，审核冉思远。与往季不同，本次检查与离港前置机迁移割接（9 月 15 日）后的"
                "运行状态复核合并进行，割接后新前置机的基线符合情况是本次重点之一。", indent_first_chars=2)
    b.heading("二、检查安排与采集窗口", 1)
    b.paragraph("全部采集与核查安排避开航班波次，具体窗口见下表；值机高峰（06:00—09:00、16:00—19:00）与"
                "运控席位值守时段不进行任何会中断业务的采集。", indent_first_chars=2)
    b.table([["系统域", "覆盖范围", "采集窗口", "方式"],
             ["离港（前置机、值机终端、自助值机机）", "2 台前置机、36 台柜台终端、18 台自助机", "9/22、9/24 凌晨 01:30—04:30",
              "脚本采集 + 值机岛现场核查"],
             ["订座与常旅客（应用区）", "8 台服务器", "9/22 昼间低峰 10:00—11:30", "脚本采集"],
             ["运行控制（运控区）", "14 台服务器与放行席终端", "9/23 随值守逐席核查", "人工核查 + 会话审计抽查"],
             ["机务与 QAR（机务区）", "16 台服务器与工卡录入终端", "9/25 机库夜班 20:00 后", "脚本采集 + 机库现场"],
             ["机场接入区与网络边界", "11 台共管设备、4 台网络设备", "9/26、9/27 凌晨", "配置核查（与机场地服联合）"],
             ["机场 VPN 与外委接入", "全部外委账号与接入终端", "9/28 日间", "管理台导出 + 抽访外委工程师"]])
    b.heading("三、总体结果", 1)
    b.paragraph("本次覆盖 64 台服务器与终端、18 台自助值机机和 4 台网络设备。完全符合基线 24 台，存在一般问题 33 台，"
                "存在严重问题 7 台。严重问题集中在三类：厂家默认或多年未轮换的口令（自助值机机、离港前置）、"
                "数据库高权限账号暴露（QAR 译码、机组排班）、外委账号生命周期管理缺失（地服保障、机场 VPN）。"
                "上季度末防病毒软件安装率 88%，本次抽查已升至 97%；自助值机机默认口令问题在等保测评复测后已从"
                "全量 18 台下降到 11 台完成整改，其余安排在冬春航季换季窗口统一处理。", indent_first_chars=2)
    b.table([["主机 / 设备", "地址", "系统域", "发现的问题", "等级"]] + [list(h) for h in hosts],
            col_widths_cm=[3.6, 2.8, 2.6, 5.4, 1.4])
    b.heading("四、严重问题说明与整改要求", 1)
    b.paragraph("（1）离港前置机 dcsadmin：口令自 2022 年 3 月上线未改，且与 36 台值机终端本地管理员口令相同，"
                "单台终端失陷即可横向登录前置库。整改：11 月 15 日前完成前置库与终端管理员口令分离，"
                "云衡航信驻场配合（报文转换服务以其身份运行），改后按局方监察整改台账闭环并报安全监察部备案。",
                indent_first_chars=2)
    b.paragraph("（2）自助值机机 kioskmaint：抽查 6 台中 5 台仍为出厂默认口令，维护界面可改登机牌模板与行李条配置，"
                "自助机网段当前仅能访问前置机 1521 端口（ACL-KIOSK 已于 9 月 14 日割接时收紧）。整改：换季前 10 月 20 日"
                "至 23 日凌晨窗口统一改口令，并在管理台开启维护口令季度轮换。", indent_first_chars=2)
    b.paragraph("（3）QAR 译码服务器：sa 账号可远程登录、qaradmin 拥有 sysadmin 角色，与 2025 年度等保测评高风险项 "
                "H-05（App 后端调试接口）同批列入局方监察问题库。整改：11 月 15 日前关闭 sa 远程登录，qaradmin 降权为"
                " db_owner 以下，原始帧入库改用最小权限账号。", indent_first_chars=2)
    b.paragraph("（4）机组排班数据库 crew-db01：审计日志未开启，不满足局方对运行类系统日志留存的要求。整改：10 月 31 日"
                "前开启 postgresql 审计并接入 SIEM。", indent_first_chars=2)
    b.paragraph("（5）地服保障与机场 VPN 外委账号：地服保障系统 6 个已离场装卸账号未注销（最近登录在离场后第 9 天），"
                "机场 VPN 外委账号共用初始口令且首次登录不强制改密。整改：账号生命周期纳入《外委单位远程接入管理规定》，"
                "首次登录强制改口令策略在四季度上线。", indent_first_chars=2)
    b.heading("五、复查与报送", 1)
    b.paragraph("严重问题由信息技术部在整改期限届满后逐台复查，安全监察部验证：复查口令类问题时，由账号责任人在检查"
                "人员见证下现场登录演示，检查人员只记录账号、验证时间与“通过/不通过”结论，不接触口令明文，也不对屏幕"
                "截图取证。一般问题整改情况在 12 月中旬结合冬春航季换季后的运行状态抽查复核。整改结果按局方监察整改"
                "台账格式于 11 月 20 日前报送运行副总裁和安全监察部，未按期闭环的在月度安全例会通报并纳入部门"
                "绩效考核。", indent_first_chars=2)
    b.paragraph("基线采集脚本、采集结果与校验值清单放在信息技术部配置管理仓库 sec-audit（内部 Git），按变更管理流程"
                "调阅；本报告抄送运行控制中心、机务工程部、地面服务部与安全监察部，并作为年度等级保护测评与局方"
                "监察迎检的备查材料。", indent_first_chars=2)
    b.paragraph("检查过程说明：机场接入区 11 台设备由机场地服采购维护、我方仅有使用权限，涉及整改的项目需双方联合"
                "实施，建议信息技术部牵头签订运维责任划分备忘录（已列入四季度工作计划）。地面服务部为本次检查协调了"
                "凌晨值机岛停用窗口，机务工程部安排专人陪同进入机库网络间，配合情况良好。", indent_first_chars=2)
    b.paragraph("检查组：霍明、樊静怡    监督：栾欣    审核：冉思远")
    b.properties(title="2026Q3 信息系统安全检查报告", author=au["name"], company=ctx.ORG["full"],
                 keywords="安全检查;民航监察;离港;" + MARK)
    art = b.build()
    c.add(rel, art, fmt="docx",
          scenario="信息技术部与安全监察部按局方 2026 年度民航行业网络与信息安全检查要求，于 9 月下旬联合检查后由"
                   "霍明 10 月 9 日出具的第三季度检查报告：采集窗口避开航班波次，检查项按离港、订座、运控、机务/QAR、"
                   "机场接入分系统展开，整改与复查按局方监察整改台账报送",
          planted=[P("host", h[0], "第三节表格") for h in hosts[:5]] +
                  [P("ip", h[1], "第三节表格") for h in hosts[:5]] +
                  [P("account", "kioskmaint", "第四节（2）"), P("account", "dcsadmin", "第四节（1）"),
                   P("person", "栾欣", "第一节"), P("organization", ctx.ORG["full"], "文档属性 Company")],
          risks=["privileged_account_exposure"], features=["doc_properties"])


# ---------------------------------------------------------------------------------------------- pptx
def _infosec_pptx(c, ctx):
    rel = "汇报材料/2026年1月工作会-信息安全回顾与换季整改安排.pptx"
    au = ctx.person("冉思远")
    S = ctx.SYS
    chart = IMG.dashboard_screenshot("2025 年信息安全态势", [
        {"title": "互联网边界告警（万次）", "value": "52.3", "unit": "", "series": [4.1, 3.8, 4.6, 5.2, 4.4, 4.0],
         "status": "ok"},
        {"title": "终端防病毒覆盖率", "value": "89", "unit": "%", "status": "ok"},
        {"title": "默认口令设备", "value": "18", "unit": "台", "status": "warn", "note": "LZY-KSK-01～18"},
    ], fmt="png", subtitle=ctx.ORG["short"] + " 信息技术部", width=1100,
        dt=_dt.datetime(2025, 12, 31, 23, 47, 10))
    b = PptxBuilder(dt=dt(1, 14, 15))
    b.slide(title="离港、机务与外委接入：去年的账和今年的整改", layout="title",
            body=["信息技术部 冉思远", "2026 年 1 月 · " + MARK])
    b.slide(title="一、2025 年主要工作", body=[
        "完成订座、离港、运控三类核心系统等级保护测评，问题 37 项闭环 34 项",
        "上线运维堡垒机，外委单位远程维护全部纳入审计",
        "机场 VPN 改造，外委账号按审批单逐次开通",
        (1, "全年开通外委账号 126 个，平均使用 11 天"),
        "组织数据泄露与勒索病毒应急演练各 1 次"],
            notes="讲稿：没闭环的 3 项都和离港前置机有关，厂家要求在凌晨窗口改，排到了 9 月割接。")
    b.slide(title="二、态势数据", image=chart.data, image_descr="信息安全态势截图",
            notes="大屏截图是 12 月 31 日跨年夜值班时截的，告警高峰出在元旦包机放票那两天。")
    b.slide(title="三、离港与机务口令现状", table=[
        ["系统", "管理账号", "口令轮换", "备注"],
        [S["dcs"]["name"], S["dcs"]["admin"], "未轮换", "厂家服务依赖"],
        [S["qar"]["name"], S["qar"]["admin"], "未轮换", "sysadmin 角色"],
        [S["ad"]["name"], "Administrator", "季度", ""],
        ["自助值机机", "kioskmaint", "未轮换", "出厂默认"],
    ], notes=["讲稿：18 台自助值机机维护口令还是出厂的 %s，云衡航信说换季前统一改。" % ctx.PW["kiosk"],
              "AD 那边去年 11 月换过一次，现在是 %s，换季前不再动。" % S["ad"]["pw"]])
    b.slide(title="四、存在问题", body=[
        "外委账号初始口令统一、长期不改",
        "机场接入区设备多、归属复杂，部分设备由机场地服管理",
        "QAR 原始数据拷贝依赖人工，存储卡流转无登记",
        "常旅客报表库只读账号被多个报表任务共用"])
    b.slide(title="五、2026 年计划", body=[
        "冬春航季换季前完成离港前置机与自助值机机口令整改",
        "运维口令改由信息技术部 KeePass 集中保管，停用那张隐藏了口令页的系统账号台账",
        "QAR 改为无线快速下载，原始数据自动入库并记录流转",
        "外委账号首次登录强制改口令"], notes="计划第 3 条需要机务工程部配合改装，C 检时先装一架。")
    b.slide(title="附：接入路由器口令归属（会后删除）", body=[
        "机场接入路由器 enable 口令由机场地服与我方共同掌握，我方无独立备份",
        "建议在离港前置机迁移割接时共同重置并登记"], hidden=True,
            notes="这页只给部长看：接入路由器本地账号口令现在是 %s，机场地服顾长风也知道。" % ctx.PW["net"])
    b.slide(title="请各部门对照整改", body=["信息技术部 · 网络安全组 · 分机 6338", MARK])
    b.properties(title="工作会信息安全汇报（2026 年 1 月）", creator=au["name"], last_modified_by=au["name"],
                 company=ctx.ORG["full"], keywords="信息安全;年度总结;" + MARK)
    art = b.build()
    c.add(rel, art, fmt="pptx",
          scenario="冉思远在 1 月中旬公司年度工作会上讲离港前置机三项问题没闭环时用的幻灯片，讲稿备注里顺嘴写出了"
                   "自助值机机出厂口令和 AD 口令，藏起来的末页记着与机场地服共管的接入路由器口令",
          planted=[P("credential", ctx.PW["kiosk"], "第 4 页演讲者备注", "自助值机机维护账号出厂默认口令"),
                   P("credential", S["ad"]["pw"], "第 4 页演讲者备注", "域管理员口令"),
                   P("credential", ctx.PW["net"], "第 7 页（隐藏）演讲者备注", "机场接入路由器本地账号口令"),
                   P("account", S["dcs"]["admin"], "第 4 页表格"), P("account", S["qar"]["admin"], "第 4 页表格"),
                   P("account", "kioskmaint", "第 4 页表格"),
                   P("business_system", S["dcs"]["name"], "第 4 页表格"),
                   P("host", "LZY-KSK-01", "第 3 页图片（态势截图）"), P("person", "顾长风", "第 7 页演讲者备注")],
          risks=["plaintext_credential", "default_or_weak_password", "privileged_account_exposure",
                 "sensitive_hidden_content", "password_reuse"],
          features=["speaker_notes", "hidden_slide", "embedded_image_ocr", "doc_properties"],
          ocr_text=chart.meta["ocr_lines"])


def _dcs_migration_pptx(c, ctx):
    rel = "汇报材料/离港前置机迁移割接方案（评审稿）.pptx"
    dl = ctx.person("窦立伟")
    S, DV = ctx.SYS, ctx.DEVICES
    b = PptxBuilder(dt=dt(8, 18, 10))
    b.slide(title="离港前置机迁移割接方案", layout="title", body=["信息技术部 离港系统工程师 窦立伟", "评审稿 · " + MARK])
    b.slide(title="迁移背景", body=["旧前置机 lzy-dcsfe00 运行 7 年，硬件保修已过期",
                                   "冬春航季新增 3 个航点，柜台由 28 个增加到 36 个",
                                   "旧机操作系统停止安全更新，不满足等级保护要求"])
    b.slide(title="新旧环境对照", table=[
        ["项目", "旧前置机", "", "新前置机", ""],
        ["", "主机", "地址", "主机", "地址"],
        ["前置服务", "lzy-dcsfe00", "10.101.50.10", S["dcs"]["host"], S["dcs"]["ip"]],
        ["前置库", "Oracle 11g（同机）", "10.101.50.10", "Oracle 19c（同机）", S["dcs"]["ip"]],
        ["专线出口", DV["apt_rtr"]["name"], DV["apt_rtr"]["wan"], DV["apt_rtr"]["name"], DV["apt_rtr"]["wan"]],
    ], table_merges=[(0, 1, 1, 2), (0, 3, 1, 2), (0, 0, 2, 1)],
            notes="评审时云衡航信问到新库账号：沿用 dcsadmin，口令暂不变，割接稳定后再改。")
    b.slide(title="割接步骤", body=["9 月 14 日 23:30 末班离港后冻结旧前置机打印队列",
                                   "00:10 导出旅客值机缓存并在新库导入校验",
                                   "01:30 切换柜台与自助机的前置地址，逐柜台测试打印",
                                   "05:00 首班值机前完成回退判断"])
    b.slide(title="风险与回退", body=["首班前任一航班无法提取旅客即回退至旧前置机",
                                     "回退操作 15 分钟内完成，旧机保留一周不下线",
                                     "割接当晚地服准备人工值机物料"],
            notes="回退脚本在 /opt/dcsfe/rollback.sh，需要 root 执行。")
    b.slide(title="需评审事项", body=["割接窗口是否与机场地服夜间维护冲突", "新库口令何时更换", MARK])
    b.properties(title="离港前置机迁移割接方案", creator=dl["name"], company=ctx.ORG["full"],
                 keywords="离港;割接;" + MARK)
    art = b.build()
    c.add(rel, art, fmt="pptx",
          scenario="离港系统工程师窦立伟 8 月中旬准备的离港前置机迁移割接评审稿，新旧环境对照表用了合并表头",
          planted=[P("host", S["dcs"]["host"], "第 3 页表格"), P("ip", S["dcs"]["ip"], "第 3 页表格"),
                   P("ip", "10.101.50.10", "第 3 页表格（旧前置机）"), P("host", DV["apt_rtr"]["name"], "第 3 页表格"),
                   P("ip", DV["apt_rtr"]["wan"], "第 3 页表格"), P("account", "dcsadmin", "第 3 页演讲者备注"),
                   P("person", dl["name"], "标题页")],
          risks=["privileged_account_exposure"], features=["merged_cells", "speaker_notes", "doc_properties"])


def _summer_pptm(c, ctx):
    rel = "运行控制/暑运运行保障动员会（宏版·倒计时）.pptm"
    au = ctx.person("祁振华")
    roles = [("值班经理", "商立群"), ("维修控制", "包俊杰"), ("值机主管", "牛家豪"), ("机组排班", "楚怡"),
             ("乘务调度", "尚可"), ("运行监控", "翟海川"), ("行李查询", "迟丽娜"), ("货运配载", "茅丽"),
             ("主任签派", "柏晓峰"), ("放行签派", "甘雨桐"), ("航线放行", "阎振宇"), ("终端支持", "康小雨")]
    team = [(title, ctx.person(n)) for title, n in roles]
    b = PptxBuilder(dt=dt(6, 26, 9))
    b.slide(title="2026 年暑运运行保障动员会", layout="title", body=["运行控制中心 · 2026 年 6 月 26 日", MARK])
    b.slide(title="暑运目标", body=["航班正常率不低于 82%", "零重大不正常事件、零重大旅客投诉",
                                   "日均执行航班 186 班，峰值 204 班"])
    b.slide(title="运力安排", body=["7 月 1 日至 8 月 31 日加班 312 班", "宽体机执行澜州云栖—北溟、—寒山加密航班",
                                   "B-Q306 8 月 C 检期间由备份飞机 B-Q324 顶替"])
    b.slide(title="雷雨季节运行", body=["每日 14:00 气象会商，提前发布流控预警",
                                     "签派员按备降场容量提前规划燃油", "大面积延误时运控中心启动应急席位"])
    b.slide(title="各保障单位联系人", table=[["岗位", "姓名", "手机"]] +
            [[title, t["name"], t["mobile"]] for title, t in team])
    b.slide(title="会议安排", body=["每日 08:30 运行讲评会", "每周一暑运周报", "标题栏的“暑运第 N 天”由宏按 7 月 1 日起算，会上不用手改"],
            notes="宏只取本机日期算天数，投影电脑日期不对时数字会错。")
    b.properties(title="暑运运行保障动员会", creator=au["name"], company=ctx.ORG["full"], keywords="暑运;" + MARK)
    vba = ("Attribute VB_Name = \"Module1\"\n"
           "' 暑运动员会：翻页时在标题栏写“暑运第 N 天 / 距 8 月 31 日还有 M 天”\n"
           "Sub OnSlideShowPageChange()\n"
           "    Dim d As Integer\n"
           "    d = DateDiff(\"d\", Date, DateSerial(2026, 8, 31))\n"
           "End Sub\n")
    art = b.build(macro=True, vba_code=vba)
    c.add(rel, art, fmt="pptm",
          scenario="运行控制中心主任祁振华 6 月 26 日暑运动员会使用的带倒计时宏的演示文稿，联系人页列了 12 个保障"
                   "岗位（运控、机务、地服、客舱、货运、飞行、信息技术）的手机",
          planted=[P("person", t["name"], "第 5 页联系人表") for _, t in team] +
                  [P("phone", t["mobile"], "第 5 页联系人表") for _, t in team] +
                  [P("department", "运行控制中心", "标题页")],
          risks=["bulk_pii_exposure"], features=["macro_flag", "speaker_notes", "doc_properties"])


# ---------------------------------------------------------------------------------------------- 老格式等
def _legacy_doc(c, ctx):
    rel = "档案/2018年机务维修系统上线验收资料移交清单.doc"
    S = ctx.SYS["mro"]
    V = ctx.VENDOR["翼维航空"]
    paras = [
        "穹翼航空股份有限公司机务维修系统上线验收资料移交清单",
        "移交单位：%s    接收单位：%s机务工程部" % (V["name"], ctx.ORG["short"]),
        "项目名称：机务维修与工程管理系统一期建设，合同号 QY-JW-2018-IT-03。",
        "一、系统文档：需求规格说明 1 册、数据库设计 1 册、接口说明 2 册（航材、排班）、用户手册 4 册。",
        "二、软件介质：MRO 服务端与工卡打印客户端安装盘各 1 张、历史工卡迁移数据盘 3 张，入机务档案柜 B-07。",
        "三、账号移交：数据库 %s 应用账号 %s，口令 %s；系统超级管理员 mroadmin，首次登录后由用户修改。"
        "厂家建议上线后由用户自行修改数据库口令。" % (S["db"], S["admin"], S["pw"]),
        "四、数据迁移：历史工卡 46 万张、部件履历 3.1 万条、适航指令执行记录 2,200 条，迁移校验报告 1 份。",
        "五、培训记录：维修控制员培训 2 期 18 人次，航线维修人员培训 4 期 96 人次。",
        "六、遗留问题：航材接口与供应商寄售平台的对账功能延期至 2018 年 12 月上线。",
        "移交人：%s（%s）    接收人：喻婷婷    档案管理员：骆玉" % (V["contact"], V["mobile"]),
        "移交日期：2018 年 9 月 28 日",
    ]
    art = worddoc.word_doc(paragraphs=paras, title="机务维修系统上线验收资料移交清单", author="骆玉",
                           company=ctx.ORG["full"], dt=dt(3, 9, 10).replace(year=2018, month=9, day=28))
    c.add(rel, art, fmt="doc",
          scenario="档案员骆玉 2018 年 9 月 28 日签收的机务维修系统竣工移交单（Word 97），列了 46 万张历史工卡迁移"
                   "和 96 人次航线培训，第三条写的机务库应用口令三季度检查时发现八年没改",
          planted=[P("credential", S["pw"], "第三条账号移交", "机务维修系统数据库应用账号口令（上线后未改）"),
                   P("account", S["admin"], "第三条"), P("account", "mroadmin", "第三条"),
                   P("organization", V["name"], "移交单位"), P("phone", V["mobile"], "移交人"),
                   P("person", "骆玉", "移交人行")],
          risks=["plaintext_credential", "privileged_account_exposure", "password_reuse"],
          features=["doc_properties"])


def _consign_rtf(c, ctx):
    rel = "合同/航材寄售与AOG保障协议（2026年度）.rtf"
    V = ctx.VENDOR["衡宇航材"]
    card = ids.bank_card(c.rng(rel), "621226")
    sy = ctx.person("舒雅")
    blocks = [
        {"type": "heading", "text": "航材寄售与 AOG 保障年度协议"},
        {"type": "paragraph", "text": "协议编号：QY-HC-2026-JS-007    " + MARK},
        {"type": "paragraph", "text": "甲方：%s    乙方：%s" % (ctx.ORG["full"], V["name"])},
        {"type": "heading", "level": 2, "text": "第一条 寄售范围"},
        {"type": "paragraph", "text": "乙方在甲方澜州云栖基地航材库寄售 NX320 机队高周转件 412 项（刹车组件、轮胎、滤芯、"
                      "灯具、厨房插件等），寄售件所有权在甲方领用前归乙方。甲方航材管理系统（%s）与乙方寄售平台"
                      "每日 01:00 自动对账。" % ctx.SYS["parts"]["host"]},
        {"type": "heading", "level": 2, "text": "第二条 AOG 响应"},
        {"type": "paragraph", "text": "飞机因缺件停场（AOG）时，乙方在接到甲方维修控制中心通知后 2 小时内确认货源，"
                      "国内现货 12 小时内送达，境外调件 72 小时内送达；逾期按每小时 2,000 元向甲方支付违约金。"},
        {"type": "heading", "level": 2, "text": "第三条 系统账号"},
        {"type": "paragraph", "text": "乙方为甲方开通寄售平台查询账号 qy_consign，初始口令 Consign@123，甲方首次登录后修改；"
                      "甲方为乙方开通航材管理系统对账接口账号 hy_recon，仅能查询寄售件出入库记录。"},
        {"type": "heading", "level": 2, "text": "第四条 结算与支付"},
        {"type": "paragraph", "text": "寄售件按月结算，甲方于次月 15 日前支付上月领用款项。乙方收款账户：%s，开户行澜州市"
                      "航港支行，账号 %s。" % (V["name"], card)},
        {"type": "heading", "level": 2, "text": "第五条 联系方式"},
        {"type": "paragraph", "text": "甲方联系人：航材计划员舒雅 %s；乙方联系人：%s %s。" % (sy["mobile"], V["contact"], V["mobile"])},
        {"type": "paragraph", "text": "AOG 件以乙方在澜州云栖机场寄售库的实物为准，协议覆盖 2026 自然年，期满前 60 天双方确认下一年度寄售件清单。"},
    ]
    art = make_rtf(blocks, title="航材寄售与AOG保障协议", author="舒雅", company=ctx.ORG["full"], created=dt(1, 8, 10))
    c.add(rel, art, fmt="rtf",
          scenario="机务工程部航材计划员舒雅 2026 年 1 月从合同管理系统导出的航材寄售协议 RTF 文本，"
                   "第三条写着寄售平台账号的初始口令",
          planted=[P("credential", "Consign@123", "第三条", "寄售平台查询账号初始口令"),
                   P("account", "qy_consign", "第三条"), P("account", "hy_recon", "第三条"),
                   P("bank_card", card, "第四条 乙方收款账号"),
                   P("organization", V["name"], "协议首部"), P("phone", V["mobile"], "第五条"),
                   P("phone", sy["mobile"], "第五条"), P("host", ctx.SYS["parts"]["host"], "第一条")],
          risks=["default_or_weak_password", "plaintext_credential"], features=["doc_properties"])


def _delay_odt(c, ctx):
    rel = "应急预案/大面积航班延误信息系统保障预案.odt"
    blocks = [
        {"type": "heading", "text": "大面积航班延误信息系统保障预案", "level": 1},
        {"type": "paragraph", "text": "编制：信息技术部  批准：冉思远  " + MARK},
        {"type": "heading", "text": "1 启动条件", "level": 2},
        {"type": "paragraph", "text": "澜州云栖基地 3 小时内取消或延误 2 小时以上的航班超过 30 班，或运行控制中心宣布进入"
                                      "大面积延误应急状态时，信息技术部启动本预案，派离港、运控、App 三个方向的工程师进驻运控中心。"},
        {"type": "heading", "text": "2 保障重点", "level": 2},
        {"type": "paragraph", "text": "第一优先：运行控制系统与 ACARS 网关；第二优先：离港前置机与柜台打印；第三优先："
                                      "App 航班动态推送、短信通知与官网客服机器人。"},
        {"type": "paragraph", "text": "候机楼航显控制机地址 10.101.50.60，维护账号 fidsadmin，口令贴在弱电间机柜上。",
         "comment": {"text": "标签上是 fidsadmin / fids2019，7 月 18 日那次大面积延误就是用它临时改的航显，还没改口令。",
                     "author": "樊静怡"}},
        {"type": "heading", "text": "3 联系人", "level": 2},
        {"type": "table", "rows": [["角色", "姓名", "手机"]] +
         [[title, ctx.person(n)["name"], ctx.person(n)["mobile"]] for title, n in [
             ("运控值班经理", "商立群"), ("信息技术部值班", "樊静怡"), ("地服值机主管", "牛家豪"),
             ("主任签派", "柏晓峰"), ("离港系统驻场", "窦立伟"), ("ACARS 网关值守", "翟海川"),
             ("App 与短信推送", "苗宇航"), ("数据库值班", "谭博文"), ("终端与外设", "康小雨"),
             ("行李查询", "迟丽娜"), ("货运配载", "茅丽"), ("机组调整", "楚怡")]]},
        {"type": "paragraph", "text": "（内部备注：应急短信群发平台账号 qy_emergency，口令 Sms#Delay718，仅值班经理使用。）",
         "hidden": True},
        {"type": "heading", "text": "4 恢复后检查", "level": 2},
        {"type": "paragraph", "text": "应急状态解除后 2 小时内，信息技术部核对离港系统与订座系统的旅客状态一致性，"
                                      "检查短信平台的发送失败记录，并把处置过程写入运控值班日志。"},
    ]
    art = make_odt(blocks, title="大面积航班延误信息系统保障预案", author="樊静怡", created=dt(7, 24, 10),
                   header=ctx.ORG["short"] + " 应急预案", footer=MARK, user_defined={"预案编号": "QY-YA-IT-05"})
    c.add(rel, art, fmt="odt",
          scenario="信息技术部系统管理员樊静怡在 7 月 18 日大面积延误后用 LibreOffice 修订的信息系统保障预案，"
                   "批注提醒航显控制机默认口令没改，隐藏段落写了应急短信平台口令",
          planted=[P("credential", "fids2019", "第 2 节批注（樊静怡）", "航显控制机维护口令"),
                   P("account", "fidsadmin", "第 2 节"),
                   P("credential", "Sms#Delay718", "第 3 节隐藏段落", "应急短信群发平台口令"),
                   P("ip", "10.101.50.60", "第 2 节"),
                   P("phone", ctx.person("商立群")["mobile"], "第 3 节表格"),
                   P("phone", ctx.person("樊静怡")["mobile"], "第 3 节表格"),
                   P("phone", ctx.person("牛家豪")["mobile"], "第 3 节表格"),
                   P("person", "牛家豪", "第 3 节表格")],
          risks=["default_or_weak_password", "sensitive_hidden_content", "bulk_pii_exposure", "plaintext_credential"],
          features=["comment", "hidden_text", "doc_properties"])


def _dispatcher_odp(c, ctx):
    rel = "培训/新入职签派员信息安全培训.odp"
    slides = [
        {"title": "新入职签派员信息安全培训", "body": ["运行控制中心 · 信息技术部联合授课", "2026 年第二期 · 民航签派岗位专项 · " + MARK]},
        {"title": "签派席位上有哪些信息资产", "body": ["签派放行单——机组名单、燃油、特殊旅客（内部·当日有效）",
                                                   "舱单与旅客名单——姓名、证件号、手机号（敏感·禁止导出）",
                                                   "ACARS 报文——航班动态、发动机状态（内部）",
                                                   "NOTAM 与航行情报——跑道状态、禁飞区（内部·按需分发）",
                                                   "运控系统账号——席位权限、放行签署权（个人专属）"]},
        {"title": "放行单与舱单的保管要求", "body": ["纸质放行单当班用完即碎，电子版只存运行控制中心共享目录",
                                                  "舱单截图只能发给当班机组与地服值机，禁止转发个人微信群",
                                                  "旅客证件号在对外沟通中一律用后四位"],
         "notes": "举例：地服要核实轮椅旅客，报姓名加航班号即可，不要把整张舱单发出去。"},
        {"title": "NOTAM 与 ACARS 报文的保密", "body": ["跑道关闭、机场关闭类 NOTAM 在正式发布前不外传",
                                                    "ACARS 报文中的航班动态可给合作单位，原始报文不外发",
                                                    "发现报文格式异常或来源可疑，先报告运行监控席"],
         "notes": "补一句：签派大厅不接访客网；临时来访的局方检查员需要上网，连 QY-Guest，这周口令 QyGuest1012，一周一换。"},
        {"title": "两个真实教训（内部案例）", "body": ["2025 年某签派员在行业交流群里转发含旅客名单的舱单截图，公司通报并停飞待岗 15 天",
                                                  "2026 年 3 月某放行席用他人账号签署放行单，查出后双方均记不安全事件",
                                                  "共同点：都不是黑客攻击，是自己的随手一传一用"]},
        {"title": "席位安全五条", "body": ["账号只本人使用，离开席位锁屏", "放行签署必须本人在场",
                                       "旅客信息不落个人设备", "外来的 U 盘先交信息技术部检查",
                                       "异常登录与可疑邮件当天报安全监察部"],
         "notes": "这页替代过去的六不准，五条都对应真实场景，讲时让学员各举一个例子。"},
        {"title": "考核与上岗", "body": ["培训次日机考 40 题，90 分合格", "未通过者跟班见习两周后补考，期间不得独立签署放行",
                                      "合格名单由安全监察部备案，作为授权上席前提"], "hidden": True},
        {"title": "联系方式", "body": ["信息技术部服务台 0573-6630990", "安全监察部 栾欣（课件与案例）",
                                    "运行控制中心 商立群 " + ctx.person("商立群")["mobile"]]},
    ]
    art = make_odp(slides, title="新入职签派员信息安全培训", author="栾欣", created=dt(10, 10, 14))
    c.add(rel, art, fmt="odp",
          scenario=("第二期新签派员上岗前的专项信息安全课，栾欣按签派岗位重做的课件：放行单与舱单保管、NOTAM 与 "
                   "ACARS 报文保密、席位交接案例，讲者备注随手记了当周访客 Wi-Fi 口令"),
          planted=[P("credential", "QyGuest1012", "第 4 页演讲者备注", "访客 Wi-Fi QY-Guest 本周口令"),
                   P("phone", ctx.person("商立群")["mobile"], "第 8 页"), P("phone", "0573-6630990", "第 8 页"),
                   P("person", "商立群", "第 8 页"), P("person", "栾欣", "第 8 页")],
          risks=["default_or_weak_password", "plaintext_credential"],
          features=["speaker_notes", "hidden_slide", "doc_properties"])


def _notice_ofd(c, ctx):
    rel = "公文/关于冬春航季换季前完成离港与机务系统口令整治的通知.ofd"
    team = [ctx.person(n) for n in ("霍明", "栾欣", "申立", "谭博文")]
    contacts = [("离港前置与自助值机", "窦立伟"), ("订座代理接口", "苗宇航"), ("机务维修系统数据库", "包俊杰"),
                ("QAR 译码平台", "解晴"), ("常旅客与行李查询", "谭博文"), ("地服保障系统", "牛家豪"),
                ("机组排班系统", "楚怡"), ("机场 VPN 外委账号", "霍明"), ("官网与 App 后端", "苗宇航"),
                ("ACARS 网关", "翟海川"), ("值机终端外设", "康小雨"), ("航材管理系统", "舒雅")]
    paras = [
        "穹翼航空股份有限公司文件",
        "穹翼航空〔2026〕58 号",
        "关于冬春航季换季前完成离港与机务系统口令整治的通知",
        "各部门、各分公司，澜州云栖、苍梧两个过夜基地：",
        "10 月 25 日零时起执行 2026 年冬春航季航班计划。换季当周新开 4 条航线、调整 37 个航班时刻，"
        "离港前置、订座接口和机组排班三套系统要在凌晨窗口连续做数据切换。三季度安全检查发现，"
        "这几套系统的厂家维护账号、外委维修人员的机场 VPN 账号仍在使用初始口令，自助值机机维护口令出厂至今未改。"
        "为避免换季切换期间因账号问题影响航班保障，经公司安全委员会研究，作如下安排：",
        "一、整治对象：离港前置机与前置库、18 台自助值机机、订座代理接口、机务维修系统数据库、QAR 译码平台，"
        "以及翼维航空、云衡航信、星舟数据三家外委单位的远程接入账号。",
        "二、完成时限：10 月 16 日前由各系统主管部门提交账号清单；10 月 20 日至 23 日凌晨 01:30—04:30 "
        "航班间隙集中改口令，改完当班签派员与值机主管各验证一次登机牌打印和放行单发送。",
        "三、口令登记：新口令只登记在信息技术部运维口令库，不得写入交接本、工卡附页或群聊。"
        "联络邮箱 itsec@%s，联系人霍明，分机 %s。" % (ctx.D, ctx.person("霍明")["ext"]),
        "四、各系统整治联络人如下（按牵头顺序）：",
    ]
    paras += ["%s：%s %s；" % (sysname, ctx.person(n)["name"], ctx.person(n)["mobile"]) for sysname, n in contacts]
    paras += [
        "五、换季后第一周由安全监察部牵头复核，复核结果计入各部门四季度运行安全考核。复核组：" +
        "；".join("%s（%s，%s）" % (p["name"], p["title"], p["mobile"]) for p in team) + "。",
        "穹翼航空股份有限公司",
        "2026 年 9 月 30 日",
        MARK,
    ]
    art = make_ofd(paragraphs=paras, title="关于冬春航季换季前完成离港与机务系统口令整治的通知", author="综合管理部",
                   custom_data={"文号": "穹翼航空〔2026〕58 号", "密级": "内部"}, created=dt(9, 30, 9))
    c.add(rel, art, fmt="ofd",
          scenario="国庆前一天公司发文要求换季切换前改掉离港、自助值机、机务库和外委 VPN 的老口令，运行控制中心"
                   "文员从公文系统下载了 OFD 版转给各席位，正文印了 12 个系统整治联络人和 4 名复核组人员的手机号",
          planted=[P("email", "itsec@" + ctx.D, "第三条"), P("organization", ctx.ORG["full"], "落款"),
                   P("person", "霍明", "第三条"), P("phone", ctx.person("霍明")["ext"], "第三条")] +
                  [P("phone", ctx.person(n)["mobile"], "第四条联络人") for _, n in contacts] +
                  [P("phone", p["mobile"], "第五条复核组") for p in team],
          risks=["bulk_pii_exposure"], features=["doc_properties"])
