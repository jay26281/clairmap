"""Word / PowerPoint / 老格式 / OpenDocument 文字与演示 / RTF / OFD。"""
from __future__ import annotations

from fmtkit import ids
from fmtkit import images as IMG
from fmtkit import ooxml_encrypt, worddoc
from fmtkit.odf import make_odp, make_odt
from fmtkit.ofd import make_ofd
from fmtkit.ooxml import docx as Dx
from fmtkit.ooxml.pptx import PptxBuilder
from fmtkit.rtf import make_rtf

from . import refs
from ._util import MARK, P, dt


def build(c, ctx):
    _ics_inspection(c, ctx)
    _mes_manual(c, ctx)
    _drawing_release_docm(c, ctx)
    _npi_encrypted(c, ctx)
    _opcua_interface(c, ctx)
    _plc_maint_contract(c, ctx)
    _im_report_pptx(c, ctx)
    _spindle_8d_pptx(c, ctx)
    _l2_cutover_pptm(c, ctx)
    _legacy_doc(c, ctx)
    _vision_contract_rtf(c, ctx)
    _trace_rule_odt(c, ctx)
    _onboarding_odp(c, ctx)
    _notice_ofd(c, ctx)


# ---------------------------------------------------------------------------------------------- docx
def _ics_inspection(c, ctx):
    rel = "工控安全/2026年产线工控安全专项检查报告.docx"
    S, N, DV = ctx.SYS, ctx.NET, ctx.DEVICES
    au, rv = ctx.person("谭思远"), ctx.person("卓文彬")
    b = Dx.DocxBuilder(author=au["name"], dt=dt(6, 22, 10))
    b.title("%s 2026 年产线工控安全专项检查报告" % ctx.ORG["base"])
    b.subtitle("信息管理部 · 设备动力部 · 智能制造部 联合检查组 · " + MARK)
    b.heading("一、检查背景", 1)
    b.paragraph("今年一季度，同行业一家机床企业的装配线因工程师站感染勒索病毒停产四天，集团要求各生产基地在二季度完成一次"
                "覆盖全部产线的工控安全专项检查。本次检查由信息管理部牵头，设备动力部、智能制造部、装配车间、机加车间配合，"
                "检查时间为 2026 年 6 月 8 日至 6 月 19 日，对象包括 L1 立式加工中心装配线、L2 卧式加工中心装配线、机加车间"
                "数控机床与 DNC 服务器、ST03 机器视觉检测工位、OPC UA 数采网关、产线 SCADA 监控系统以及产线网与办公网之间的"
                "工业防火墙。检查不在生产时段做任何主动扫描，所有配置采集均在每班交接的 30 分钟窗口内完成。", indent_first_chars=2)
    b.paragraph("与 2025 年的例行检查相比，本次检查增加了三项内容：一是 PLC 与 HMI 工程文件的口令保护情况；二是集成商远程维保"
                "通道的实际使用记录；三是 MES 报工终端、点检平板等车间移动终端接入产线网的方式。检查依据为集团《工业控制系统"
                "安全基线（制造板块）V1.3》和基地《产线网络接入管理办法》。", indent_first_chars=2)
    b.heading("二、产线网络现状", 1)
    b.paragraph("产线网统一使用 %s 地址段，按功能划分为产线核心区 %s、L1 装配线 %s、L2 装配线 %s、机加 DNC 区 %s、视觉与在线"
                "测量区 %s 和工控运维区 %s。产线网与办公网数采区 %s 之间只通过工业防火墙 %s 互通，OPC UA 数采网关为双网卡，"
                "产线侧地址 %s，办公侧地址 %s。" % (N["line"], N["line_core"], N["l1"], N["l2"], N["dnc"], N["vision"],
                                          N["otmgmt"], N["iiot"], DV["icsfw"]["name"], S["opcua"]["ip"],
                                          S["opcua"]["office_ip"]), indent_first_chars=2)
    b.table([
        ["区域", "", "主要设备", "主机 / 地址", "运维责任"],
        ["网段", "用途", "", "", ""],
        [N["line_core"], "产线核心", S["scada"]["name"], "%s（%s）" % (S["scada"]["host"], S["scada"]["ip"]), "设备动力部"],
        ["", "", S["opcua"]["name"], "%s（%s）" % (S["opcua"]["host"], S["opcua"]["ip"]), "信息管理部"],
        [N["l1"], "L1 装配线", S["plc"]["name"], "%s（%s）" % (S["plc"]["host"], S["plc"]["ip"]), "设备动力部"],
        [N["dnc"], "机加 DNC", S["dnc"]["name"], "%s（%s）" % (S["dnc"]["host"], S["dnc"]["ip"]), "机加车间"],
        [N["vision"], "视觉检测", S["vision"]["name"], "%s（%s）" % (S["vision"]["host"], S["vision"]["ip"]), "质量部"],
    ], merges=[(0, 0, 0, 1), (0, 2, 1, 2), (0, 3, 1, 3), (0, 4, 1, 4), (2, 0, 3, 0), (2, 1, 3, 1)],
        col_widths_cm=[3.2, 2.2, 4.6, 4.6, 2.4])
    b.heading("三、主要问题", 1)
    b.paragraph([
        "（1）工业防火墙策略长期处于“学习模式”。%s 自 2022 年上线后一直未切换到“防护模式”，产线网到办公网的流量只记录不"
        "拦截。防火墙内侧管理地址为 " % DV["icsfw"]["name"],
        Dx.Del("192.168.71.250", author=rv["name"], dt=dt(6, 24, 9, 15)),
        Dx.Ins(DV["icsfw"]["ip"], author=rv["name"], dt=dt(6, 24, 9, 15)),
        "，管理界面对整个产线网开放，任何一台 HMI 都能打开登录页。",
    ], indent_first_chars=2)
    b.paragraph([
        "（2）PLC 工程文件口令保护形同虚设。L1 线主控 PLC 与 7 台工位 PLC 的工程文件统一使用集成商设置的项目口令，",
        Dx.Comment(Dx.Run("该口令同时写在电气柜门内侧的调试记录卡上"),
                   "工业防火墙管理账号 %s、口令 %s 是检查当天现场找璟拓工程师要来的，检查结束请谭思远推动改口令并收回集成商的"
                   "管理权限；L1 主控 PLC 项目口令 %s 也一并改掉。" % (S["icsfw"]["admin"], S["icsfw"]["pw"], S["plc"]["pw"]),
                   author=rv["name"], initials="ZWB", dt=dt(6, 24, 9, 30)),
        "，检查组在 4 个电气柜中均发现了这张卡片。任何拿到工程文件的人都可以上传、修改 PLC 程序。",
    ], indent_first_chars=2)
    b.paragraph("（3）机加车间 DNC 服务器仍运行已停止支持的操作系统，并开启了不带认证的文件共享，用于向 23 台数控机床下发加工"
                "程序。数控程序员为了方便，在服务器桌面保存了一个记录各机床 FTP 账号的文本文件。检查组建议机加车间与栎川数控"
                "共同制定迁移方案，迁移前至少关闭匿名共享并改为按机床分配只读目录。", indent_first_chars=2)
    b.paragraph("（4）视觉检测工位 ST03 的工控机由澈视智能远程维护，工控机上装有个人版远程控制软件，开机自启动，且视觉软件"
                "管理员仍使用出厂口令。该工位与 L1 线主控 PLC 同在一个广播域，属于高风险接入点。", indent_first_chars=2)
    b.paragraph("（5）车间无线网与产线网之间存在一条未登记的路由：L2 线为了让点检平板直接读取 HMI 报警，在环网交换机上"
                "临时打通了 %s 到 %s 的访问，事后没有拆除。" % (N["wifi"], N["l2"]), indent_first_chars=2)
    b.heading("四、整改要求与责任分工", 1)
    b.numbered([
        "工业防火墙在 7 月 31 日前切换到防护模式，切换前由智能制造部提供 MES、OPC UA、SCADA 三类业务的白名单。",
        "PLC、HMI 工程口令统一更换，新口令只登记在设备动力部工程口令库，不再写在调试记录卡上。",
        "DNC 服务器 9 月底前完成系统迁移；迁移前关闭匿名共享。",
        "视觉工位卸载个人远程控制软件，远程维保统一走 VPN 加堡垒机。",
        ("所有远程维保操作须提前在设备联网平台登记工单，堡垒机录像保存不少于 180 天。", 1),
        "车间无线到产线网的临时路由立即删除，点检平板改为从设备联网平台读取报警。",
    ])
    b.paragraph("检查原始记录、防火墙策略导出和现场照片存放在信息管理部共享目录，查阅需使用域账号并在借阅登记表签字。",
                indent_first_chars=2)
    b.hyperlink("工控检查资料目录", "file:///\\\\fs01.corp.hengjun-equip.example\\工控安全\\2026专项检查\\",
                prefix="共享目录：")
    b.hyperlink("集团工控安全基线（制造板块）", "https://wiki.hengjun-equip.example/ot-sec/baseline-v1.3",
                prefix="检查依据：")
    b.heading("五、复查安排", 1)
    b.paragraph("信息管理部计划在 8 月中旬组织复查，复查范围为本报告列出的全部问题和 20% 的抽查工位。复查结果纳入各部门"
                "下半年安全考核，未按期整改的问题由责任部门在月度生产例会上说明原因。对于需要停线才能处理的问题，由装配车间"
                "结合 9 月 L2 线 MES 切换窗口统一安排，不单独申请停线。", indent_first_chars=2)
    b.header("%s 内部资料 %s" % (ctx.ORG["full"], MARK))
    b.footer(MARK, page_number=True)
    b.properties(title="2026年产线工控安全专项检查报告", subject="工控安全", author=au["name"],
                 last_modified_by=rv["name"], company=ctx.ORG["full"], manager=rv["name"],
                 keywords="工控安全;PLC;工业防火墙;" + MARK, description="送审稿", category="检查报告", revision=5,
                 custom={"密级": "内部", "文件编号": "HJ-XX-AQ-2026-011"})
    b.attached_template("https://templates.hengjun-equip.example/office/hj-report-a4.dotx")
    art = b.build()
    c.add(rel, art, fmt="docx",
          scenario="信息管理部工控安全工程师谭思远 2026 年 6 月 22 日完成的产线工控安全专项检查报告送审稿，部长卓文彬审阅时"
                   "在批注里写出了工业防火墙和 L1 主控 PLC 的口令",
          planted=[P("credential", S["icsfw"]["pw"], "批注（卓文彬，6 月 24 日）", "工业防火墙管理口令"),
                   P("credential", S["plc"]["pw"], "批注（卓文彬）", "L1 主控 PLC 项目口令"),
                   P("account", S["icsfw"]["admin"], "批注"),
                   P("ip", DV["icsfw"]["ip"], "第三节（1）插入修订"),
                   P("ip", "192.168.71.250", "第三节（1）删除修订（旧地址）"),
                   P("cidr", N["l1"], "第二节正文 / 表格"), P("cidr", N["dnc"], "第二节表格"),
                   P("cidr", N["wifi"], "第三节（5）"),
                   P("ip", S["opcua"]["office_ip"], "第二节正文"),
                   P("host", S["scada"]["host"], "第二节表格"), P("host", S["dnc"]["host"], "第二节表格"),
                   P("business_system", S["vision"]["name"], "第二节表格"),
                   P("business_system", S["opcua"]["name"], "第二节表格"),
                   P("url", "https://templates.hengjun-equip.example/office/hj-report-a4.dotx", "settings.xml 远程模板"),
                   P("url", "https://wiki.hengjun-equip.example/ot-sec/baseline-v1.3", "超链接"),
                   P("organization", ctx.ORG["full"], "文档属性 Company"),
                   P("person", rv["name"], "文档属性 Manager / LastModifiedBy")],
          risks=["sensitive_hidden_content", "external_reference_honeytoken", "plaintext_credential",
                 "privileged_account_exposure"],
          features=["comment", "revision", "merged_cells", "multi_row_header", "doc_properties", "external_template",
                    "unc_path"])


def _terminal_mes(ctx):
    M = ctx.SYS["mes"]
    return IMG.terminal_screenshot([
        ("[mes@hj-mes-app01 ~]$", "systemctl status mes-station --no-pager | head -3",
         ["● mes-station.service - HJ MES station report service", "   Active: active (running) since Sat 2026-09-19"]),
        ("[mes@hj-mes-app01 ~]$", "sqlplus -s %s@//%s:1521/MESPRD" % (M["admin"], M["db_ip"]),
         ["Enter password:", "Connected to: Oracle Database 19c Enterprise Edition"]),
        ("SQL>", "select count(*) from wip_station_log where line_code='L2';", ["  COUNT(*)", "----------", "     6187"]),
    ], title="mes@hj-mes-app01 - 闫晓峰", fmt="png", theme="linux", width=920, min_rows=13)


def _mes_manual(c, ctx):
    rel = "MES/MES V4.2部署与运维手册.docx"
    M = ctx.SYS["mes"]
    V = ctx.VENDOR["朔方软件"]
    au = ctx.person("闫晓峰")
    shot = _terminal_mes(ctx)
    jdbc = "jdbc:oracle:thin:@//%s:1521/MESPRD" % M["db_ip"]
    b = Dx.DocxBuilder(author=au["name"], dt=dt(9, 24, 15))
    b.title("MES V4.2 部署与运维手册")
    b.subtitle("智能制造部 · 适用于 L1 / L2 装配线与机加车间 · " + MARK)
    b.heading("1 系统概述", 1)
    b.paragraph("本手册所述 %s（MES V4.2）由%s在 V3.6 的基础上改造，主要变化是把工位过站、扭矩数据采集、关键件扫码绑定三个模块从单体应用"
                "拆成独立服务，并新增与 QMS 的质量追溯接口。V4.2 已于 9 月 19 日至 21 日在 L2 卧式加工中心装配线停线切换上线，"
                "9 月 22 日起恢复正常生产；L1 线和机加车间计划在年底前完成切换。本手册由%s根据厂家交付文档整理，并按本次切换的"
                "实际运行情况复盘修订，供智能制造部、信息管理部值班人员使用。" % (M["name"], V["name"], au["name"]), indent_first_chars=2)
    b.heading("2 部署架构", 1)
    b.table([
        ["节点", "主机名", "地址", "说明"],
        ["应用节点 1", "hj-mes-app01", M["ip"], "门户、工单、过站服务"],
        ["应用节点 2", "hj-mes-app02", "10.71.20.13", "扭矩采集、扫码绑定服务"],
        ["数据库", "hj-mes-db01", M["db_ip"], "Oracle 19c，实例 MESPRD"],
        ["接口机", "hj-mes-if01", "10.71.20.14", "对接 ERP、QMS、设备联网平台"],
        ["报工终端", "L2-ST01～ST12", "192.168.71.66～77", "工位一体机，经工业防火墙访问"],
    ], col_widths_cm=[2.6, 3.2, 3.6, 5.6])
    b.paragraph("应用节点与数据库都部署在办公网应用区，报工终端在产线网 L2 段，通过工业防火墙上开放的 TCP 8443 访问过站"
                "服务。扭矩枪控制器的数据由 OPC UA 数采网关汇聚后推送给扭矩采集服务，不直接连接 MES。", indent_first_chars=2)
    b.heading("3 数据库连接", 1)
    b.paragraph(["应用统一使用连接串 %s，应用账号为 %s。" % (jdbc, M["admin"]),
                 Dx.Run("切换期间临时口令：%s（与 MES 门户 admin 相同，切换结束后由宁佳慧统一修改）" % M["pw"], hidden=True),
                 "口令保存在应用节点 /opt/mes/conf/datasource.properties 中，文件权限为 600。"], indent_first_chars=2)
    b.paragraph("数据库每日 01:30 由 RMAN 做增量备份，每周日做全量备份，备份文件保存在备份服务器 14 天。切换前一天的全量备份"
                "单独保留到年底，用于数据比对。", indent_first_chars=2)
    b.heading("4 日常检查", 1)
    b.numbered(["每班开班前检查过站服务 mes-station 是否运行（命令与输出见图 1）。",
                "每天 10:00 核对前一天 L2 线过站记录数与 SCADA 产量计数，差异超过 0.5% 时通知智能制造部。",
                "每周一检查扭矩数据补传队列，积压超过 2000 条时重启扭矩采集服务。",
                "每月第一个周五与 QMS 核对整机序列号追溯链是否完整。"])
    b.image(shot.data, width_cm=14.5, descr="应用节点检查命令截图", caption="图 1 过站服务状态与数据库连通检查")
    b.heading("5 常见故障处理", 1)
    b.paragraph("报工终端提示“工单不存在”：多数是 ERP 下发的生产订单还没有同步到 MES，先在接口机上查看 erp-sync 任务日志，"
                "确认是否有失败记录；如果 ERP 端订单已审核而 MES 一直未收到，联系信息管理部检查接口账号是否被锁定。", indent_first_chars=2)
    b.paragraph("扫码绑定失败：L2 线关键件包括主轴单元、刀库、转台、数控系统四类，每类都有独立的条码规则。条码规则在 V4.2 中改为"
                "从 PLM 物料主数据同步，若供应商更换了标签格式而 PLM 未更新，扫码会被拒绝。此时不允许工位跳过绑定，应由班长"
                "在 MES 中提交例外申请，经质量部庞国庆审批后补录。", indent_first_chars=2)
    b.paragraph("过站数据与 SCADA 计数对不上：先检查工位 PLC 的完工信号是否在 MES 切换后重新映射。本次切换期间（9 月 20 日夜班 "
                "22:10）L2 线 ST05、ST09 两个工位就因信号地址偏移出现重复上报，23:40 才恢复。处理时由设备动力部阮俊杰在工程师站"
                "核对变量表，智能制造部同步修改过站服务的信号映射配置，两边确认后再恢复自动过站。", indent_first_chars=2)
    b.heading("6 厂家支持", 1)
    b.paragraph("%s驻场工程师在切换后保留两周，之后转为远程支持。远程支持一律通过 VPN 和运维堡垒机，厂家联系人%s，电话 %s。"
                "非工作时间的紧急故障先电话联系智能制造部值班，再由值班人员判断是否需要厂家介入。"
                % (V["short"], V["contact"], V["mobile"]), indent_first_chars=2)
    b.paragraph("手册编写：%s（%s）    审核：祝明远    版本：2026-09-24（切换后复盘修订）" % (au["name"], au["mobile"]))
    b.header("智能制造部 运维资料 " + MARK)
    b.footer(MARK, page_number=True)
    b.properties(title="MES V4.2 部署与运维手册", author=au["name"], last_modified_by=au["name"], company=ctx.ORG["full"],
                 keywords="MES;部署;运维;" + MARK)
    art = b.build()
    c.add(rel, art, fmt="docx",
          scenario="智能制造部 MES 项目经理闫晓峰在 9 月 L2 线切换完成后（9 月 24 日）复盘修订的 MES V4.2 部署与运维手册，"
                   "切换期临时口令写成了隐藏文字，并贴了一张应用节点的检查命令截图",
          planted=[P("credential", M["pw"], "第 3 节隐藏文字", "MES 数据库应用账号临时口令"),
                   P("account", M["admin"], "第 3 节正文"),
                   P("connection_string", jdbc, "第 3 节正文"),
                   P("ip", M["db_ip"], "第 2 节表格 / 图 1 截图"),
                   P("ip", "10.71.20.14", "第 2 节表格"),
                   P("host", "hj-mes-app01", "第 2 节表格 / 图 1 截图"),
                   P("phone", V["mobile"], "第 6 节"), P("phone", au["mobile"], "末段"),
                   P("person", V["contact"], "第 6 节"), P("organization", V["name"], "第 1 节"),
                   P("business_system", M["name"], "第 1 节")],
          risks=["plaintext_credential", "privileged_account_exposure", "sensitive_hidden_content"],
          features=["hidden_text", "embedded_image_ocr", "doc_properties"],
          ocr_text=shot.meta["ocr_lines"])


def _drawing_release_docm(c, ctx):
    rel = "图纸外发/图纸外发审批单-岱衡精密-202606.docm"
    V = ctx.VENDOR["岱衡精密"]
    ap, rv = ctx.person("欧阳清"), ctx.person("宓立辰")
    link = "https://plm.hengjun-equip.example/share/ext/7Kq2Wm9DhC"
    code = "Dh7q2W"
    b = Dx.DocxBuilder(author=ap["name"], dt=dt(6, 12, 14, 20))
    b.title("产品图纸与技术资料外发审批单")
    b.subtitle("编号 TZWF-2026-0612-03 · 研发中心 · " + MARK)
    b.paragraph("依据公司《产品图纸与技术资料外发管理办法》，向外部单位提供图纸、三维模型、工艺文件须逐次审批，外发一律通过"
                "PLM 外发中心生成带有效期的下载链接，禁止使用个人邮箱、即时通信工具或移动存储介质传递。本单用于向床身铸件"
                "供应商提供 HJ-VMC850 五轴立式加工中心床身、立柱、滑座三个铸件的二维图纸与毛坯三维模型，以便对方开模。",
                indent_first_chars=2)
    b.table([
        ["接收单位", V["name"], "", "联系人", V["contact"]],
        ["联系电话", V["mobile"], "", "邮箱", "lou.guohua@" + V["domain"]],
        ["资料清单", "HJ850-01-001 床身、HJ850-02-001 立柱、HJ850-03-002 滑座（DWG + STEP）", "", "", ""],
        ["保密等级", "秘密（商业秘密，开模专用）", "", "有效期", "2026-06-15 至 2026-06-29"],
        ["申请人", "%s（%s）" % (ap["name"], ap["mobile"]), "", "审批", rv["name"]],
    ], merges=[(0, 1, 0, 2), (1, 1, 1, 2), (2, 1, 2, 4), (3, 1, 3, 2), (4, 1, 4, 2)],
        col_widths_cm=[2.6, 4.6, 1.0, 2.0, 4.8])
    b.heading("外发方式（PLM 外发中心自动生成）", 2)
    b.paragraph("下载链接：%s" % link)
    b.paragraph("提取码：%s    下载次数上限 5 次，链接到期自动失效。供应商首次下载后，PLM 会把下载记录推送到研发中心"
                "邮箱，申请人须在 24 小时内电话确认下载人身份。" % code)
    b.heading("外发要求", 2)
    b.numbered(["接收单位须签署《技术资料保密协议》，协议编号 BM-DH-2026-004，已于 6 月 10 日回传。",
                "图纸仅用于本项目铸件开模与毛坯检验，不得转给第三方，不得用于其他客户的产品。",
                "接收单位的模具外协厂如需使用图纸，必须另行申请，不得由接收单位自行转发。",
                "项目结束或合同终止后 30 日内，接收单位应删除电子文件并书面确认。",
                "图纸已加盖 PLM 水印，水印包含接收单位名称与外发单号。"])
    b.heading("审批意见", 2)
    b.paragraph("研发中心意见：同意外发。床身导轨安装面的精加工尺寸不在外发范围内，已在 PLM 中屏蔽相关图层，只保留毛坯尺寸"
                "和加工余量。立柱图纸中的主轴箱配重结构属于新机型的核心设计，外发版本只保留外形和安装接口。", indent_first_chars=2)
    b.paragraph("采购部意见：岱衡精密是 HJ-VMC 系列床身的主供应商，2025 年度质量评分 92 分，交付及时率 96%，具备开模能力。"
                "同意按研发中心屏蔽后的版本外发，开模费用按框架合同约定由我方承担 60%。", indent_first_chars=2)
    b.paragraph("质量部意见：毛坯首件需在我方进行三坐标检测，检测程序由苗欣妍根据外发的三维模型提前编制，首件合格后方可"
                "批量浇铸。供应商自检报告须随首件一起交付，报告格式按 SRM 门户中的模板填写。", indent_first_chars=2)
    b.paragraph("信息管理部提示：外发链接与提取码分开发送，链接通过 SRM 门户站内信发送，提取码通过电话告知，禁止把两者写在"
                "同一封邮件里。本审批单打印存档后，电子版只保留在 PLM 流程附件中。", indent_first_chars=2)
    b.heading("外发记录与回收", 2)
    b.paragraph("PLM 外发中心会自动记录每一次下载的时间、来源地址和下载文件清单，研发中心每周一导出上周的外发记录，与本审批单"
                "核对。发现下载次数超过上限、下载地址不在供应商备案范围内或者下载了清单以外的文件，申请人须当天报告信息管理部，"
                "由信息管理部冻结链接并通知供应商说明情况。外发有效期届满后，采购部负责向岱衡精密收取删除确认函，确认函扫描后"
                "作为本审批单的附件归档。开模完成后若需二次修改图纸，须重新提交外发申请，不得沿用本单的链接。", indent_first_chars=2)
    b.paragraph("附件：技术资料保密协议扫描件、外发版本图纸清单（PLM 自动生成）、开模报价单。三项附件均保存在 PLM 流程 "
                "WF-ECN-20260612-0031 中，纸质审批单由研发中心资料员每月汇总后交档案室保存，保存期限不少于十年。", indent_first_chars=2)
    b.paragraph("本审批单中的宏用于从 PLM 流程自动带出外发单号和审批人，宏只读取本文档的属性字段，不访问网络和文件系统。")
    b.paragraph("申请人：%s        审批人：%s        日期：2026 年 6 月 12 日" % (ap["name"], rv["name"]))
    b.properties(title="图纸外发审批单", author=ap["name"], last_modified_by=rv["name"], company=ctx.ORG["full"],
                 keywords="图纸外发;PLM;审批;" + MARK, category="审批表单")
    vba = ("Attribute VB_Name = \"Module1\"\n"
           "' 图纸外发审批单：从文档属性带出外发单号（虚构测试宏）\n"
           "Sub AutoOpen()\n"
           "    Dim no As String\n"
           "    no = ActiveDocument.BuiltInDocumentProperties(\"Title\")\n"
           "    ActiveDocument.Variables(\"ReleaseNo\").Value = \"TZWF-2026-0612-03\"\n"
           "End Sub\n")
    art = b.build(macro=True, vba_module_code=vba)
    c.add(rel, art, fmt="docm",
          scenario="研发中心结构设计工程师欧阳清 2026 年 6 月向岱衡精密外发 HJ-VMC850 铸件图纸时填写的带宏审批单，"
                   "PLM 外发链接和提取码被一起写进了审批单",
          planted=[P("url", link, "外发方式 下载链接", "PLM 外发中心生成的内网下载链接"),
                   P("credential", code, "外发方式 提取码", "PLM 外发链接提取码"),
                   P("organization", V["name"], "接收单位"), P("email", "lou.guohua@" + V["domain"], "表格 邮箱"),
                   P("phone", V["mobile"], "表格 联系电话"), P("phone", ap["mobile"], "表格 申请人"),
                   P("person", V["contact"], "表格 联系人"), P("person", rv["name"], "审批人")],
          risks=["plaintext_credential"],
          features=["macro_flag", "merged_cells", "doc_properties"])


def _npi_encrypted(c, ctx):
    rel = refs.NPI_DOCX
    au = ctx.person("宓立辰")
    _roles = [("结构设计", "欧阳清"), ("装配工艺", "翟志超"), ("机加工艺", "隋丽娜"), ("工艺 BOM", "冉启航"),
              ("质量策划", "庞国庆"), ("计量检测", "苗欣妍"), ("装配班长", "申国栋"), ("调试技师", "嵇春燕"),
              ("采购协调", "霍玉婷"), ("供应商质量", "管思敏"), ("设备电气", "阮俊杰"), ("数控软件", "伏晓东")]
    team = [ctx.person(n) for _, n in _roles]
    b = Dx.DocxBuilder(author=au["name"], dt=dt(9, 18, 16))
    b.title("HJ-VMC850 五轴立式加工中心量产导入方案")
    b.subtitle("研发中心 · 2026 年 9 月 · 仅限导入小组 · " + MARK)
    b.heading("一、导入目标", 1)
    b.paragraph("HJ-VMC850 是公司第一款自主设计的摇篮式五轴立式加工中心，样机已于 7 月完成精度和切削试验。量产导入计划分三步："
                "10 月在 L1 线完成 3 台小批试制，11 月完成 10 台首批交付，12 月起按每月 15 台的节拍稳定生产。导入期间 L1 线"
                "原有 HJ-VMC650 产品的产量下调 20%，由计划部门在 ERP 中重新排产。", indent_first_chars=2)
    b.heading("二、导入小组", 1)
    b.table([["角色", "姓名", "部门", "手机"]] +
            [[r, t["name"], t["dept"], t["mobile"]] for (r, _), t in zip(_roles, team)],
            col_widths_cm=[3.0, 2.6, 3.4, 4.0])
    b.heading("三、关键工作", 1)
    b.numbered(["工艺部在 PLM 中发布量产版工艺 BOM 与装配作业指导书，物料编码与 ERP 同步。",
                "装配车间在 L1 线新增转台装配工位 ST08A，工位 PLC 程序由璟拓自动化修改，10 月 8 日前完成调试。",
                "质量部编制首件检验计划，主轴、转台、数控系统三类关键件实行 100% 扫码追溯。",
                "采购部确认岱衡精密床身铸件和鸿屹传动丝杠导轨的首批交期，长周期件提前 45 天下单。",
                "研发中心数控软件组完成五轴 RTCP 参数包和出厂检验程序。"])
    b.heading("四、成本与价格", 1)
    b.paragraph("首批 10 台的目标材料成本为每台 41.6 万元，其中摇篮转台 9.8 万元、电主轴 6.2 万元、数控系统 7.5 万元、铸件 4.1"
                "万元。对外报价暂定 98 万元（含税），比主要竞品低 12%。成本和报价属于商业秘密，本方案按导入小组要求加密，"
                "打开口令由研发中心单独通知。", indent_first_chars=2)
    b.heading("五、风险与应对", 1)
    b.paragraph("一是转台供应风险：摇篮转台目前只有一家合格供应商，交期 60 天，导入小组决定首批同时向第二家供应商下 2 台试制单。"
                "二是装配节拍风险：五轴几何精度调试比三轴多出约 6 小时，L1 线调试工位需要增加一名调试技师，由装配车间从 L2 线"
                "临时借调嵇春燕。三是追溯数据风险：MES V4.2 在 L1 线尚未上线，首批 10 台的关键件绑定先在 V3.6 中手工补录，"
                "待年底切换后迁移。", indent_first_chars=2)
    b.paragraph("四是图纸外发风险：铸件开模需要向供应商外发图纸，外发一律经 PLM 外发中心审批，关键结构在外发版本中屏蔽；"
                "导入小组成员不得通过个人邮箱或即时通信工具传递三维模型。五是试切件安全风险：首台试切时刀具路径未经验证，"
                "必须由数控程序员现场监护，试切期间机床防护门联锁不得短接。", indent_first_chars=2)
    b.heading("六、里程碑", 1)
    b.table([["节点", "日期", "责任人"],
             ["量产版 BOM 发布", "2026-09-28", ctx.person("冉启航")["name"]],
             ["ST08A 工位调试完成", "2026-10-08", ctx.person("阮俊杰")["name"]],
             ["首台下线", "2026-10-20", ctx.person("申国栋")["name"]],
             ["首批 10 台交付", "2026-11-25", ctx.person("栾德胜")["name"]]])
    b.heading("七、质量目标与验收", 1)
    b.paragraph("首批 10 台的出厂验收按照五轴机型新编的企业标准执行，定位精度不低于 0.008 毫米，重复定位精度不低于 0.004 毫米，"
                "RTCP 精度检测采用球杆仪和标准试件两种方法交叉验证。每台整机出厂前连续空运转 72 小时，期间不得出现报警停机。"
                "首台整机由质量部组织内部验收，邀请两家意向客户的工艺人员现场观摩试切，试切件为叶轮和箱体两类典型零件。"
                "首批交付后三个月内，售后服务部每月回访一次，回访记录同步录入 QMS，作为后续设计改进的输入。", indent_first_chars=2)
    b.paragraph("导入期间的工时、试切材料和外协检测费用单独立项归集，财务部每月向导入小组提供费用明细，超出预算 10% 时由研发"
                "中心主任签字确认。导入结束后一个月内，导入小组提交总结报告，报告应包含节拍达成情况、一次交检合格率、主要质量"
                "问题及其关闭情况，以及对 HJ-HMC 系列后续机型导入的建议。", indent_first_chars=2)
    b.paragraph("导入小组每周三下午召开例会，会议纪要上传 PLM 项目空间。所有变更需走 PLM 工程变更流程，涉及装配线 PLC 程序的"
                "变更另需设备动力部会签。", indent_first_chars=2)
    b.properties(title="HJ-VMC850 量产导入方案", author=au["name"], company=ctx.ORG["full"], keywords="NPI;五轴;" + MARK)
    data = ooxml_encrypt.encrypt_ooxml(b.build().data, refs.NPI_DOCX_PW, rng=c.rng(rel))
    pl = [P("person", t["name"], "第二节表格") for t in team] + [P("phone", t["mobile"], "第二节表格") for t in team]
    pl += [P("department", "研发中心", "副标题"), P("person", "嵇春燕", "第五节")]
    c.add(rel, data, fmt="docx", password=refs.NPI_DOCX_PW,
          scenario="研发中心主任宓立辰 9 月 18 日编制的 HJ-VMC850 量产导入方案，含 12 名导入小组成员名单、目标成本与对外报价，"
                   "按导入小组要求用 Word 口令加密后发到小组邮箱",
          planted=pl, risks=["bulk_pii_exposure"], features=["password_required"])


def _opcua_interface(c, ctx):
    rel = "数采/OPC UA数采网关接口说明V2.1.docx"
    G = ctx.SYS["opcua"]
    au, rv = ctx.person("柏雨桐"), ctx.person("符浩然")
    old = "Collect@2024"
    ep = "opc.tcp://%s:4840/hengjun/line" % G["office_ip"]
    b = Dx.DocxBuilder(author=au["name"], dt=dt(5, 6, 10), track_revisions=True)
    b.title("OPC UA 数采网关接口说明")
    b.subtitle("V2.1 · 智能制造部数字化组 · " + MARK)
    b.heading("1 概述", 1)
    b.paragraph("数采网关 %s 为双网卡服务器，产线侧地址 %s 通过 S7、Modbus TCP、厂家私有协议采集 L1 / L2 装配线 PLC、扭矩枪"
                "控制器、数控机床和视觉工位的数据，办公侧地址 %s 以 OPC UA 服务的形式向设备联网平台、MES、能源管理系统"
                "提供数据。办公网任何应用不得直接访问产线网设备，必须经网关读取。" % (G["host"], G["ip"], G["office_ip"]),
                indent_first_chars=2)
    b.heading("2 连接参数", 1)
    b.paragraph("端点地址：%s，安全策略 Basic256Sha256，消息模式 SignAndEncrypt。客户端证书须由信息管理部的 OT 根 CA 签发，"
                "未受信任的证书会被网关拒绝。" % ep)
    b.paragraph(["只读采集账号 %s，口令：" % G["admin"],
                 Dx.Del(old, author=rv["name"], dt=dt(5, 8, 16, 40)),
                 Dx.Ins(G["pw"], author=rv["name"], dt=dt(5, 8, 16, 40)),
                 "（5 月 8 日随网关证书更新统一更换，设备联网平台与 MES 扭矩采集服务需同步修改）。"])
    b.heading("3 地址空间", 1)
    b.paragraph("节点命名采用“线体.工位.设备.变量”四段式，例如 L1.ST03.PLC.CycleTime 表示 L1 线 3 号工位的节拍时间，"
                "JJ.CNC12.NC.SpindleLoad 表示机加车间 12 号机床的主轴负载。公共变量放在 Plant 节点下。目前共发布节点"
                "约 1.2 万个，其中 OEE 相关的状态类节点 860 个。", indent_first_chars=2)
    b.table([
        ["节点", "描述", "类型", "刷新周期"],
        ["L1.ST03.PLC.CycleTime", "L1 线 ST03 工位节拍", "Double（秒）", "1 s"],
        ["L1.ST08A.PLC.State", "转台装配工位状态", "Int16（枚举）", "500 ms"],
        ["L2.ST05.TQ.FinalTorque", "主轴箱螺栓终拧扭矩", "Double（N·m）", "事件"],
        ["JJ.CNC12.NC.SpindleLoad", "12 号机床主轴负载", "Double（%）", "1 s"],
        ["Plant.EMS.MainMeter.kW", "总进线有功功率", "Double（kW）", "5 s"],
    ])
    b.heading("4 订阅与限流", 1)
    b.paragraph("每个客户端账号最多 4 个会话，每个会话最多 2000 个监视项，最小采样间隔 200 ms。设备联网平台和 MES 已分别使用"
                "独立的应用标识，网关日志按应用标识统计订阅数量。历史数据不由网关提供，需要历史数据的应用请访问设备联网平台的"
                "时序库。", indent_first_chars=2)
    b.heading("5 变更流程", 1)
    b.paragraph("新增采集点须由需求部门提交数采变更单，写明设备、变量、用途和刷新周期，经智能制造部评估网关负载后由设备动力部"
                "在 PLC 侧开放变量。涉及写入 PLC 的需求一律不在网关上实现，网关对产线侧只读。", indent_first_chars=2)
    b.paragraph("变更上线前在测试网关上验证 48 小时，确认采集稳定、CPU 占用不超过 60% 后再发布到生产网关。发布时间选在"
                "每周二夜班交接时段，发布后 2 小时内由数字化组观察各订阅客户端的连接情况。", indent_first_chars=2)
    b.heading("6 故障排查", 1)
    b.paragraph("客户端报 BadCertificateUntrusted：说明客户端证书没有被网关信任，先确认证书是否由 OT 根 CA 签发、是否在有效期内，"
                "再把证书指纹发给智能制造部数字化组，由数字化组在网关的受信任证书目录中登记。客户端报 BadTooManySessions："
                "通常是应用重启后旧会话没有释放，等待会话超时（默认 10 分钟）或请数字化组在网关管理页面手工关闭旧会话。")
    b.paragraph("某一工位数据长时间不变：先在网关诊断页面查看该工位 PLC 的连接状态，若显示连接中断，联系设备动力部检查工位"
                "交换机端口和 PLC 通信模块；若连接正常但数值不变，多数是 PLC 程序升级后变量地址发生偏移，需要按新的变量表重新"
                "导入采集点。4 月 L1 线 PLC 程序升级后，ST02、ST06 两个工位就因为这个原因停采了一天半。", indent_first_chars=2)
    b.heading("7 修订记录", 1)
    b.table([["版本", "日期", "修改人", "说明"],
             ["V1.0", "2025-08-12", au["name"], "首版"],
             ["V2.0", "2026-02-20", au["name"], "增加机加车间数控机床节点"],
             ["V2.1", "2026-05-08", rv["name"], "更新网关证书，更换采集账号口令"]])
    b.properties(title="OPC UA 数采网关接口说明 V2.1", author=au["name"], last_modified_by=rv["name"],
                 company=ctx.ORG["full"], keywords="OPC UA;数采;接口;" + MARK)
    art = b.build()
    c.add(rel, art, fmt="docx",
          scenario="智能制造部数字化工程师柏雨桐编写、信息管理部符浩然 5 月 8 日用修订模式改过的 OPC UA 网关接口说明，"
                   "修订痕迹同时保留了采集账号的新旧口令",
          planted=[P("credential", G["pw"], "第 2 节插入修订", "OPC UA 网关 collector 账号口令（新）"),
                   P("credential", old, "第 2 节删除修订", "OPC UA 网关 collector 账号口令（旧）"),
                   P("account", G["admin"], "第 2 节"),
                   P("url", ep, "第 2 节端点地址"),
                   P("ip", G["ip"], "第 1 节"), P("ip", G["office_ip"], "第 1 节"),
                   P("host", G["host"], "第 1 节"), P("business_system", G["name"], "标题")],
          risks=["plaintext_credential", "password_reuse", "sensitive_hidden_content"],
          features=["revision", "doc_properties"])


def _plc_maint_contract(c, ctx):
    rel = "设备动力部/装配线PLC与HMI年度维保合同（璟拓自动化）.docx"
    V = ctx.VENDOR["璟拓自动化"]
    card, uscc = V["account"], V["uscc"]
    au = ctx.person("季长青")
    b = Dx.DocxBuilder(author=au["name"], dt=dt(2, 26, 11))
    b.title("L1 / L2 装配线电控系统年度维护保养合同")
    b.subtitle("合同编号 HJ-SB-2026-WB-003 · " + MARK)
    b.paragraph("甲方：%s（以下简称甲方）    乙方：%s（以下简称乙方），统一社会信用代码 %s。" % (ctx.ORG["full"], V["name"], uscc))
    b.paragraph("甲乙双方就甲方%s L1 立式加工中心装配线、L2 卧式加工中心装配线电控系统（含主控 PLC、工位 PLC、HMI、产线"
                "SCADA 监控系统及环网交换机）的年度维护保养事宜，经友好协商，订立本合同。" % ctx.ORG["base"], indent_first_chars=2)
    b.heading("第一条 维保范围", 1)
    b.table([["系统", "数量", "说明"],
             ["主控 PLC", "2 套", "L1、L2 各 1 套，含冗余电源"],
             ["工位 PLC", "19 台", "L1 线 7 台、L2 线 12 台"],
             ["HMI 触摸屏", "21 台", "工位操作屏与线头总控屏"],
             ["产线 SCADA", "1 套", "服务器 %s，客户端 4 台" % ctx.SYS["scada"]["host"]],
             ["环网交换机", "9 台", "主交换机 %s 及工位接入交换机" % ctx.DEVICES["line_sw"]["name"]]],
            col_widths_cm=[3.4, 2.0, 9.6])
    b.heading("第二条 服务内容", 1)
    b.numbered(["每季度一次现场巡检：检查 PLC 运行状态与报警记录、备份 PLC 与 HMI 程序、检查电气柜散热与接线。",
                "故障响应：停线类故障 2 小时内到场，非停线类故障 24 小时内处理。",
                "程序变更：甲方提出的工位逻辑修改每年不超过 12 项，超出部分按人天另行计费。",
                "程序备份：每次修改后 3 个工作日内向甲方提交完整工程文件，并在甲方工程口令库中更新口令。",
                "培训：每年为甲方设备动力部、装配车间提供不少于 16 学时的电控系统培训。"])
    b.heading("第三条 远程维护", 1)
    b.paragraph("甲方为乙方开通远程维保 VPN 账号 jt_wujz，乙方只能经甲方运维堡垒机访问产线 SCADA 服务器和工程师站，不得直接"
                "访问 PLC。乙方远程操作前须在甲方设备联网平台登记工单，操作全程录像。乙方人员变动时须提前 5 个工作日书面通知"
                "甲方注销账号。乙方不得在甲方设备上安装任何远程控制软件。", indent_first_chars=2)
    b.paragraph("乙方在执行程序变更后，须将 PLC 项目口令和 HMI 工程师级口令的变更情况登记到甲方工程口令库，不得以邮件、"
                "即时通信或纸质卡片的方式传递口令。乙方维护人员掌握的口令视为甲方商业秘密，合同终止后仍负有保密义务。",
                indent_first_chars=2)
    b.heading("第四条 费用与支付", 1)
    b.paragraph("合同总价人民币 386,000 元（含税），分四期按季度支付，每期 96,500 元。甲方在每季度巡检报告确认后 30 日内付款。"
                "乙方收款账户：户名%s，开户行溧川市高新区支行，账号 %s。" % (V["name"], card), indent_first_chars=2)
    b.heading("第五条 考核", 1)
    b.paragraph("因乙方原因造成的停线，每次停线超过 4 小时扣减当期维保费 5%；全年累计停线超过 24 小时，甲方有权解除合同。"
                "乙方未按约定提交程序备份或口令变更记录，每次扣减当期维保费 2%。", indent_first_chars=2)
    b.heading("第六条 保密与知识产权", 1)
    b.paragraph("乙方在维保过程中接触的甲方产品工艺参数、节拍数据、生产计划和程序源码均属甲方商业秘密。乙方修改后的 PLC "
                "程序著作权归甲方所有，乙方不得将其用于其他客户的项目。", indent_first_chars=2)
    b.heading("第七条 备件与升级", 1)
    b.paragraph("乙方应在甲方现场保存常用备件，包括 PLC 电源模块、通信模块、HMI 触摸屏各 2 件，备件更换后 7 日内补齐。"
                "PLC、HMI 软件版本升级须提前 15 个工作日提交升级方案，方案应说明升级原因、影响工位、回退步骤和停线时间，"
                "经甲方设备动力部、智能制造部会签后实施。升级只能安排在周末或计划停线窗口，升级后乙方须陪产一个完整班次，"
                "确认节拍、报警和数据上传均正常后方可撤离现场。", indent_first_chars=2)
    b.heading("第八条 联系人", 1)
    b.paragraph("甲方：设备动力部 %s，手机 %s；电气工程师 阮俊杰，手机 %s。乙方：项目经理 %s，手机 %s，邮箱 wu.jianzhong@%s。"
                % (au["name"], au["mobile"], ctx.person("阮俊杰")["mobile"], V["contact"], V["mobile"], V["domain"]),
                indent_first_chars=2)
    # （联系人条款见第八条；第七条为备件与升级。）
    b.paragraph("双方因本合同发生争议的，应先协商解决；协商不成的，任何一方均可向甲方所在地人民法院提起诉讼。")
    b.paragraph("本合同一式四份，双方各执两份，自双方签字盖章之日起生效，有效期至 2026 年 12 月 31 日。")
    b.properties(title="装配线电控系统年度维保合同", author=au["name"], last_modified_by=ctx.person("霍玉婷")["name"],
                 company=ctx.ORG["full"], keywords="维保合同;PLC;HMI;" + MARK, category="合同",
                 custom={"合同金额": "386000", "乙方": V["name"]})
    art = b.build()
    c.add(rel, art, fmt="docx",
          scenario="设备动力部部长季长青 2026 年 2 月起草、采购部霍玉婷改定的装配线电控系统年度维保合同，含集成商远程维保"
                   "账号与收款账号",
          planted=[P("bank_card", card, "第四条 收款账号"), P("uscc", uscc, "合同首部 乙方信用代码"),
                   P("account", "jt_wujz", "第三条 远程维保账号"), P("organization", V["name"], "合同首部"),
                   P("phone", V["mobile"], "第八条"), P("phone", au["mobile"], "第八条"),
                   P("email", "wu.jianzhong@" + V["domain"], "第八条"), P("host", ctx.SYS["scada"]["host"], "第一条表格"),
                   P("person", "阮俊杰", "第八条"), P("person", ctx.person("霍玉婷")["name"], "文档属性 LastModifiedBy")],
          risks=[], features=["doc_properties"])


# ---------------------------------------------------------------------------------------------- pptx
def _im_report_pptx(c, ctx):
    rel = "汇报材料/2026年上半年智能制造推进汇报.pptx"
    au = ctx.person("祝明远")
    S = ctx.SYS
    chart = IMG.dashboard_screenshot("上半年设备综合效率（OEE）", [
        {"title": "L1 立加线 OEE", "value": "71.4", "unit": "%", "series": [66, 68, 70, 69, 72, 71], "status": "ok"},
        {"title": "L2 卧加线 OEE", "value": "63.8", "unit": "%", "series": [61, 60, 64, 65, 63, 64], "status": "warn"},
        {"title": "数采在线率", "value": "97.2", "unit": "%", "status": "ok", "note": "网关 hj-opcua-gw01"},
    ], fmt="png", subtitle=ctx.ORG["base"] + " 设备联网平台", width=1100, dt=dt(6, 30, 16))
    b = PptxBuilder(dt=dt(7, 8, 15))
    b.slide(title="2026 年上半年智能制造推进汇报", layout="title", body=["智能制造部 祝明远", "2026 年 7 月 · " + MARK])
    b.slide(title="一、上半年完成情况", body=[
        "设备联网覆盖 L1 / L2 装配线和机加车间 23 台数控机床",
        "OPC UA 数采网关上线，产线数据不再直连办公网",
        "MES V4.2 完成开发与测试，9 月在 L2 线切换",
        (1, "扭矩、扫码、过站三项数据实现整机追溯"),
        "工艺 BOM 由 PLM 统一发布，ERP 不再手工维护"],
            notes="讲稿：重点说数采网关，之前 MES 是直接从办公网连 PLC 的，这次专项检查之前才改完。")
    b.slide(title="二、OEE 与数采", image=chart.data, image_descr="设备联网平台 OEE 看板截图",
            notes="截图取自设备联网平台首页，数据截至 6 月 30 日。")
    b.slide(title="三、系统账号治理", table=[
        ["系统", "管理账号", "口令轮换", "备注"],
        [S["mes"]["name"], S["mes"]["admin"], "未轮换", "切换前不动"],
        [S["opcua"]["name"], S["opcua"]["admin"], "5 月已换", ""],
        [S["vision"]["name"], S["vision"]["admin"], "未轮换", "出厂口令"],
        [S["iot"]["name"], S["iot"]["admin"], "季度", ""],
    ], notes=["讲稿：视觉工位还是厂家出厂口令 %s，澈视说要等软件升级才能改。" % S["vision"]["pw"],
              "设备联网平台管理员口令本季度改为 %s，只登记在口令库。" % S["iot"]["pw"]])
    b.slide(title="四、存在问题", body=[
        "L2 线 OEE 偏低：换型时间长、扭矩枪故障停机多",
        "PLC 工程文件口令由集成商掌握，变更不受控",
        "机加车间 DNC 服务器系统老旧，计划 9 月迁移",
        "车间无线与产线网边界不清"])
    b.slide(title="五、下半年计划", body=[
        "L2 线 MES 切换，L1 线和机加车间年底前跟进",
        "工业防火墙切换防护模式",
        "HJ-VMC850 五轴机型量产导入，新增 ST08A 工位",
        "能源管理系统接入空压站与喷涂线"], notes="第 4 条需要设备动力部出预算。")
    b.slide(title="附：内部讨论（不对外）", body=[
        "产线环网交换机本地账号口令全线相同，由集成商设置",
        "建议在 9 月切换窗口与璟拓共同重置"], hidden=True,
            notes="这页只给分管副总看：环网交换机现在统一是 %s，璟拓邬工和阮俊杰都知道。" % ctx.PW["net"])
    b.slide(title="谢谢", body=["智能制造部 · 数字化组", MARK])
    b.properties(title="2026 年上半年智能制造推进汇报", creator=au["name"], last_modified_by=au["name"],
                 company=ctx.ORG["full"], keywords="智能制造;OEE;MES;" + MARK)
    art = b.build()
    c.add(rel, art, fmt="pptx",
          scenario="智能制造部部长祝明远 7 月 8 日在公司半年经营会上的智能制造推进汇报，演讲者备注和一页隐藏幻灯片里写了"
                   "视觉工位、设备联网平台和环网交换机的口令",
          planted=[P("credential", S["vision"]["pw"], "第 4 页演讲者备注", "视觉工位软件出厂口令"),
                   P("credential", S["iot"]["pw"], "第 4 页演讲者备注", "设备联网平台管理员口令"),
                   P("credential", ctx.PW["net"], "第 7 页（隐藏）演讲者备注", "产线环网交换机本地口令"),
                   P("account", S["mes"]["admin"], "第 4 页表格"), P("account", S["iot"]["admin"], "第 4 页表格"),
                   P("business_system", S["vision"]["name"], "第 4 页表格"),
                   P("host", "hj-opcua-gw01", "第 3 页图片（OEE 看板）"), P("person", "祝明远", "封面")],
          risks=["plaintext_credential", "default_or_weak_password", "privileged_account_exposure",
                 "sensitive_hidden_content", "password_reuse"],
          features=["speaker_notes", "hidden_slide", "embedded_image_ocr", "doc_properties"],
          ocr_text=chart.meta["ocr_lines"])


def _spindle_8d_pptx(c, ctx):
    rel = "质量部/HJ-VMC系列主轴异响质量问题8D报告.pptx"
    pg = ctx.person("庞国庆")
    b = PptxBuilder(dt=dt(4, 17, 10))
    b.slide(title="HJ-VMC650 主轴异响 8D 报告", layout="title", body=["质量部 质量工程师 庞国庆", "8D 编号 QD-2026-0412 · " + MARK])
    b.slide(title="D1 / D2 小组与问题描述", body=[
        "小组：庞国庆（组长）、翟志超、应雪峰、管思敏、鸿屹传动驻厂代表",
        "3 月 18 日至 4 月 9 日，L1 线下线的 HJ-VMC650 有 7 台在 8000 rpm 跑合时出现主轴异响",
        "客户端已有 2 台投诉，均为 2 月下线批次"])
    b.slide(title="D3 临时措施", body=["L1 线跑合工位增加 12000 rpm 噪声检测，超过 78 dB 的整机隔离",
                                     "已发货的 2 台由售后上门更换主轴单元", "库存 14 台主轴单元全部复检"])
    b.slide(title="D4 根本原因", table=[
        ["序号", "可能原因", "验证结果", "结论"],
        ["1", "主轴单元轴承预紧力不足", "拆检 7 台中 6 台预紧力偏低", "主因"],
        ["", "", "供应商装配扭矩记录缺失", ""],
        ["2", "主轴箱与立柱结合面平面度超差", "三坐标复测全部合格", "排除"],
        ["3", "跑合程序加速过快", "调整后仍复现", "排除"],
    ], table_merges=[(1, 0, 2, 1), (1, 3, 2, 1)],
            notes="QMS 里拉数据用的是质量部公共账号 qms_quality，口令在质量部共享盘的说明文档里，不要写到报告正文。")
    b.slide(title="D5 / D6 永久措施与验证", body=[
        "供应商主轴单元装配增加预紧力在线测量，数据随货上传 SRM",
        "我方来料检验增加预紧力抽检，抽检比例 20%",
        "整改后 4 月 10 日至 16 日下线 22 台，跑合全部合格"])
    b.slide(title="D7 / D8 预防与关闭", body=["同类问题写入 HJ-HMC 系列设计评审检查表", "8D 计划 5 月 15 日关闭",
                                          "质量月活动中进行案例分享", MARK],
            notes="关闭前需要客户回访确认，回访由售后服务部负责。")
    b.properties(title="主轴异响 8D 报告", creator=pg["name"], company=ctx.ORG["full"], keywords="8D;主轴;质量;" + MARK)
    art = b.build()
    c.add(rel, art, fmt="pptx",
          scenario="质量部庞国庆 4 月 17 日向质量例会汇报的 HJ-VMC650 主轴异响 8D 报告，原因分析表用了合并单元格",
          planted=[P("person", pg["name"], "封面"), P("person", "管思敏", "第 2 页"), P("person", "翟志超", "第 2 页"),
                   P("account", "qms_quality", "第 4 页演讲者备注"), P("organization", "鸿屹传动", "第 2 页")],
          risks=[], features=["merged_cells", "speaker_notes", "doc_properties"])


def _l2_cutover_pptm(c, ctx):
    rel = "装配车间/L2卧加线MES V4.2切换启动会（宏版）.pptm"
    au = ctx.person("闫晓峰")
    team = [ctx.person(n) for n in ("包志刚", "阮俊杰", "宁佳慧", "庞国庆", "涂小川", "柏雨桐", "甘立群", "申国栋",
                                    "嵇春燕", "应雪峰", "牛振宇", "桑红霞")]
    V = ctx.VENDOR["朔方软件"]
    b = PptxBuilder(dt=dt(9, 14, 9))
    b.slide(title="L2 卧加线 MES V4.2 切换启动会", layout="title", body=["智能制造部 · 2026 年 9 月 14 日", MARK])
    b.slide(title="切换窗口", body=["9 月 19 日 08:00 停线，9 月 21 日 20:00 恢复生产", "停线期间在制品冻结在 ST06 之前",
                                 "切换失败时 21 日 12:00 前决定回退到 V3.6"])
    b.slide(title="切换步骤", body=["导出 V3.6 在制工单与序列号", "部署 V4.2 应用与数据库脚本",
                                 "工位 PLC 完工信号重新映射", "报工终端升级客户端", "试生产 2 台并核对追溯链"])
    b.slide(title="分工", body=["总协调：闫晓峰", "现场：包志刚", "PLC 信号：阮俊杰", "数据库：宁佳慧",
                              "厂家：%s %s" % (V["short"], V["contact"])])
    b.slide(title="联系人", table=[["职责", "姓名", "手机"]] + [[t["title"], t["name"], t["mobile"]] for t in team] +
            [["厂家驻场", V["contact"], V["mobile"]]])
    b.slide(title="风险", body=["扭矩数据补传积压", "关键件条码规则与 PLM 不一致", "报工终端客户端版本不统一"],
            notes="数据库脚本由宁佳慧执行，执行账号沿用切换期临时口令，切换完当天改掉。")
    b.slide(title="会议安排", body=["每天 08:30、17:30 两次站会", "宏在放映时自动显示距恢复生产的剩余小时数"],
            notes="保障组 12 人手机号在联系人页，切换期间保持通讯畅通。")
    b.properties(title="L2 线 MES 切换启动会", creator=au["name"], company=ctx.ORG["full"], keywords="MES;切换;" + MARK)
    vba = ("Attribute VB_Name = \"Module1\"\n"
           "' 放映时显示距恢复生产剩余小时（虚构测试宏）\n"
           "Sub OnSlideShowPageChange()\n"
           "    Dim h As Long\n"
           "    h = DateDiff(\"h\", Now, DateSerial(2026, 9, 21) + TimeSerial(20, 0, 0))\n"
           "End Sub\n")
    art = b.build(macro=True, vba_code=vba)
    c.add(rel, art, fmt="pptm",
          scenario="MES 项目经理闫晓峰 9 月 14 日 L2 线切换启动会使用的带计时宏演示文稿，联系人页列出 12 名切换保障组成员"
                   "与厂家驻场工程师的手机号（13 人全量登记）",
          planted=[P("person", t["name"], "第 5 页联系人表") for t in team] +
                  [P("phone", t["mobile"], "第 5 页联系人表") for t in team] +
                  [P("phone", V["mobile"], "第 5 页联系人表"), P("person", V["contact"], "第 4 页")],
          risks=["bulk_pii_exposure"], features=["macro_flag", "speaker_notes", "doc_properties"])


# ---------------------------------------------------------------------------------------------- 老格式等
def _legacy_doc(c, ctx):
    rel = "档案/2020年L1立加装配线电控系统竣工移交清单.doc"
    S = ctx.SYS
    V = ctx.VENDOR["璟拓自动化"]
    paras = [
        "衡钧智能装备股份有限公司 L1 立式加工中心装配线电控系统竣工资料移交清单",
        "移交单位：%s    接收单位：%s设备动力部" % (V["name"], ctx.ORG["base"]),
        "工程名称：L1 立加装配线自动化改造（输送线、工位 PLC、HMI、SCADA），合同号 HJ-SB-2020-ZD-02。",
        "一、竣工图纸：电气原理图 4 册、电气柜布置图 1 册、IO 分配表 2 册、网络拓扑图 1 份。",
        "二、程序备份：主控 PLC 与 7 台工位 PLC 工程文件、21 台 HMI 画面工程、SCADA 工程，刻录光盘 3 张。",
        "三、口令移交：PLC 工程项目口令 %s（主控 %s 与各工位相同）；HMI 工程师级口令 %s；"
        "SCADA 服务器 %s 本地管理员 %s，口令 %s。集成商建议投产后由用户自行修改。"
        % (S["plc"]["pw"], S["plc"]["ip"], ctx.PW["hmi"], S["scada"]["host"], S["scada"]["admin"], S["scada"]["pw"]),
        "四、授权：SCADA 运行授权 1 套（加密狗编号 JT-LIC-20418），HMI 运行授权随屏。",
        "五、培训：设备动力部电气人员 3 期 15 人次，装配车间操作人员 2 期 34 人次。",
        "六、遗留问题：ST04 工位光栅偶发误触发，集成商承诺 2020 年 12 月前更换为安全光幕。",
        "移交人：%s（%s）    接收人：季长青    档案管理员：寿立伟" % (V["contact"], V["mobile"]),
        "移交日期：2020 年 9 月 25 日",
    ]
    art = worddoc.word_doc(paragraphs=paras, title="L1 装配线电控系统竣工移交清单", author="寿立伟",
                           company=ctx.ORG["full"], dt=dt(9, 25, 10).replace(year=2020))
    c.add(rel, art, fmt="doc",
          scenario="2020 年 L1 装配线自动化改造竣工时集成商璟拓自动化移交、档案室保存的 Word 97 格式清单，2026 年专项检查时"
                   "发现里面的 PLC、HMI 和 SCADA 口令从未修改",
          planted=[P("credential", S["plc"]["pw"], "第三条口令移交", "PLC 工程项目口令"),
                   P("credential", ctx.PW["hmi"], "第三条", "HMI 工程师级口令"),
                   P("credential", S["scada"]["pw"], "第三条", "SCADA 服务器本地管理员口令"),
                   P("account", S["scada"]["admin"], "第三条"), P("ip", S["plc"]["ip"], "第三条"),
                   P("host", S["scada"]["host"], "第三条"), P("organization", V["name"], "移交单位"),
                   P("phone", V["mobile"], "移交人")],
          risks=["plaintext_credential", "privileged_account_exposure", "default_or_weak_password"],
          features=["doc_properties"])


def _vision_contract_rtf(c, ctx):
    rel = "采购部/机器视觉检测系统采购合同（澈视智能）.rtf"
    V = ctx.VENDOR["澈视智能"]
    card = V["account"]
    vs = ctx.SYS["vision"]
    blocks = [
        {"type": "heading", "text": "主轴箱孔位机器视觉检测系统采购合同"},
        {"type": "paragraph", "text": "合同编号：HJ-CG-2025-SJ-019    " + MARK},
        {"type": "paragraph", "text": "买方：%s    卖方：%s" % (ctx.ORG["full"], V["name"])},
        {"type": "heading", "level": 2, "text": "第一条 标的"},
        {"type": "paragraph", "text": "卖方向买方提供用于 L1 线 ST03 工位的主轴箱孔位视觉检测系统一套，包括工业相机 4 台、"
                                      "环形光源、工控机 %s、检测软件与 PLC 通信模块，检测节拍不大于 18 秒。" % vs["host"]},
        {"type": "heading", "level": 2, "text": "第二条 验收"},
        {"type": "paragraph", "text": "连续 3 个班次、不少于 600 件的检测中漏检率为 0、误判率不高于 0.5% 视为合格。"},
        {"type": "heading", "level": 2, "text": "第三条 账号与远程维护"},
        {"type": "paragraph", "text": "检测软件出厂管理员账号 %s、口令 %s，卖方须在验收前协助买方修改为强口令。卖方远程维护须"
                                      "经买方 VPN 与堡垒机，不得在工控机上安装远程控制软件。" % (vs["admin"], vs["pw"])},
        {"type": "heading", "level": 2, "text": "第四条 价款与支付"},
        {"type": "paragraph", "text": "合同总价人民币 468,000 元，预付 30%%，验收合格后付 60%%，质保金 10%% 一年后支付。"
                                      "卖方收款账户：%s，账号 %s。" % (V["name"], card)},
        {"type": "heading", "level": 2, "text": "第五条 联系方式"},
        {"type": "paragraph", "text": "买方联系人：管思敏 %s；卖方联系人：%s %s。"
                                      % (ctx.person("管思敏")["mobile"], V["contact"], V["mobile"])},
        {"type": "paragraph", "text": "本合同一式四份，双方各执两份，自双方签章之日起生效。"},
    ]
    art = make_rtf(blocks, title="机器视觉检测系统采购合同", author="管思敏", company=ctx.ORG["full"],
                   created=dt(3, 3, 10).replace(year=2025, month=11, day=14))
    c.add(rel, art, fmt="rtf",
          scenario="采购部供应商质量工程师管思敏从合同管理系统导出的视觉检测系统采购合同 RTF 文本，第三条写着检测软件出厂口令",
          planted=[P("credential", vs["pw"], "第三条", "视觉检测软件出厂管理员口令"),
                   P("account", vs["admin"], "第三条"), P("bank_card", card, "第四条 卖方收款账号"),
                   P("organization", V["name"], "合同首部"), P("phone", V["mobile"], "第五条"),
                   P("phone", ctx.person("管思敏")["mobile"], "第五条"), P("host", vs["host"], "第一条")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"], features=["doc_properties"])


def _trace_rule_odt(c, ctx):
    rel = "质量部/整机质量追溯与首件检验管理规定（征求意见稿）.odt"
    blocks = [
        {"type": "heading", "text": "整机质量追溯与首件检验管理规定（征求意见稿）", "level": 1},
        {"type": "paragraph", "text": "起草：质量部  审核：施美玲  " + MARK},
        {"type": "heading", "text": "1 目的", "level": 2},
        {"type": "paragraph", "text": "明确加工中心整机从关键件入库、装配、调试到出厂的追溯要求，保证任何一台出厂设备都能在"
                                      "24 小时内查清主轴、转台、数控系统、丝杠导轨等关键件的批次和装配记录。"},
        {"type": "heading", "text": "2 追溯数据来源", "level": 2},
        {"type": "paragraph", "text": "关键件批次来自 WMS 入库记录，装配扭矩与扫码绑定来自 MES，检验结果来自 QMS，"
                                      "三坐标检测报告由计量室上传 QMS 附件。"},
        {"type": "paragraph", "text": "三坐标测量机控制电脑 192.168.71.135 使用测量软件自带的 supervisor 账号登录，默认口令未改。",
         "comment": {"text": "supervisor 的口令就是出厂的 cmm123，计量室三个人共用，建议本规定里明确要求改掉。",
                     "author": "苗欣妍"}},
        {"type": "heading", "text": "3 首件检验", "level": 2},
        {"type": "paragraph", "text": "新机型、工艺变更后的第一台整机和换线后的第一件关键零件实行首件检验，首件未经质量部签字"
                                      "确认不得转入下道工序。"},
        {"type": "table", "rows": [["岗位", "姓名", "手机"],
                                   ["质量部部长", "施美玲", ctx.person("施美玲")["mobile"]],
                                   ["质量工程师", "庞国庆", ctx.person("庞国庆")["mobile"]],
                                   ["计量室", "苗欣妍", ctx.person("苗欣妍")["mobile"]]]},
        {"type": "paragraph", "text": "（内部备注：QMS 质量部公共账号 qms_quality 口令 Quality#2026，只在计量室电脑上使用。）",
         "hidden": True},
        {"type": "heading", "text": "4 记录保存", "level": 2},
        {"type": "paragraph", "text": "追溯记录在 QMS 中保存至设备报废后 2 年，纸质首件检验记录扫描后归档。"},
    ]
    art = make_odt(blocks, title="整机质量追溯与首件检验管理规定", author="庞国庆", created=dt(5, 19, 14),
                   header=ctx.ORG["full"] + " 质量管理文件", footer=MARK, user_defined={"文件编号": "HJ-ZL-GD-2026-07"})
    c.add(rel, art, fmt="odt",
          scenario="质量部庞国庆 5 月用 LibreOffice 起草的整机质量追溯规定征求意见稿，计量室苗欣妍在三坐标一段加了批注，"
                   "隐藏段落里还有 QMS 公共账号口令",
          planted=[P("credential", "cmm123", "第 2 节批注（苗欣妍）", "三坐标测量软件 supervisor 默认口令"),
                   P("credential", "Quality#2026", "第 3 节隐藏段落", "QMS 质量部公共账号口令"),
                   P("account", "qms_quality", "隐藏段落"), P("account", "supervisor", "第 2 节"),
                   P("ip", "192.168.71.135", "第 2 节"),
                   P("phone", ctx.person("施美玲")["mobile"], "第 3 节表格"),
                   P("phone", ctx.person("庞国庆")["mobile"], "第 3 节表格"),
                   P("phone", ctx.person("苗欣妍")["mobile"], "第 3 节表格"), P("person", "苗欣妍", "第 3 节表格")],
          risks=["default_or_weak_password", "sensitive_hidden_content", "plaintext_credential"],
          features=["comment", "hidden_text", "doc_properties"])


def _onboarding_odp(c, ctx):
    rel = "人力行政部/新员工入职信息安全培训.odp"
    slides = [
        {"title": "新员工入职信息安全培训", "body": ["人力行政部 · 信息管理部", "2026 年 7 月应届生专场 · " + MARK]},
        {"title": "我们保护什么", "body": ["产品图纸与三维模型", "工艺参数与数控程序", "客户订单与报价", "产线控制系统"]},
        {"title": "图纸怎么外发", "body": ["只能走 PLM 外发中心", "不能用个人邮箱、网盘、即时通信", "U 盘需在信息管理部登记"],
         "notes": "现场有人问车间 Wi-Fi，答：访客网络 HJ-Guest 本月口令 HjGuest0701，每月 1 日更换。"},
        {"title": "车间里的禁区", "body": ["不准在 HMI 和工程师站上插 U 盘、充手机", "不准私接网线到产线交换机",
                                     "不准拍摄带工艺参数的屏幕"]},
        {"title": "考核说明", "body": ["培训后在线考试，80 分合格", "不合格者两周内补考"], "hidden": True},
        {"title": "联系我们", "body": ["信息管理部服务台 0519-83712300",
                                   "人力行政部 寇丹 " + ctx.person("寇丹")["mobile"]]},
    ]
    art = make_odp(slides, title="新员工入职信息安全培训", author="寇丹", created=dt(7, 6, 14))
    c.add(rel, art, fmt="odp",
          scenario="人力行政部人事专员寇丹 7 月为应届生入职培训准备的 ODP 课件，演讲者备注记了访客 Wi-Fi 当月口令",
          planted=[P("credential", "HjGuest0701", "第 3 页演讲者备注", "访客 Wi-Fi HJ-Guest 7 月口令"),
                   P("phone", ctx.person("寇丹")["mobile"], "第 6 页"), P("phone", "0519-83712300", "第 6 页"),
                   P("person", "寇丹", "第 6 页")],
          risks=["plaintext_credential", "default_or_weak_password"],
          features=["speaker_notes", "hidden_slide", "doc_properties"])


def _notice_ofd(c, ctx):
    rel = "公文/关于加强产品图纸与技术资料外发管控的通知.ofd"
    team = [ctx.person(d["head"]) for d in ctx.DEPARTMENTS]
    paras = [
        "衡钧智能装备股份有限公司文件",
        "衡钧装备〔2026〕19 号",
        "关于加强产品图纸与技术资料外发管控的通知",
        "各部门、各车间：",
        "近期发现个别员工通过个人邮箱向供应商发送三维模型，存在技术泄密风险。为保护公司核心技术，现就有关事项通知如下：",
        "一、自 2026 年 7 月 1 日起，图纸、三维模型、工艺文件、数控程序一律通过 PLM 外发中心外发，外发链接设置有效期与下载次数。",
        "二、外发链接与提取码分开传递，禁止写在同一封邮件、同一张审批单或同一条消息里。",
        "三、各部门指定一名外发联络人，名单报信息管理部邮箱 itsec@%s。" % ctx.D,
        "四、外发管控联络组：" + "；".join("%s（%s，%s）" % (p["name"], p["title"], p["mobile"]) for p in team) + "。",
        "五、违反本通知造成泄密的，按公司保密制度追究责任。",
        "衡钧智能装备股份有限公司",
        "2026 年 6 月 26 日",
        MARK,
    ]
    art = make_ofd(paragraphs=paras, title="关于加强产品图纸与技术资料外发管控的通知", author="公司办公室",
                   custom_data={"文号": "衡钧装备〔2026〕19 号", "密级": "内部"}, created=dt(6, 26, 9))
    c.add(rel, art, fmt="ofd",
          scenario="公司办公室 6 月 26 日印发、各部门从公文系统下载的 OFD 版图纸外发管控通知，列出外发管控联络组成员手机号",
          planted=[P("email", "itsec@" + ctx.D, "第三条"), P("organization", ctx.ORG["full"], "落款")] + \
                  [P("person", p["name"], "第四条联络组") for p in team] + \
                  [P("phone", p["mobile"], "第四条联络组") for p in team],
          risks=["bulk_pii_exposure"], features=["doc_properties"])
