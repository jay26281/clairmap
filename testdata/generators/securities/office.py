"""Word / PowerPoint / 老格式 / OpenDocument 文字与演示 / RTF / OFD（证券业务文档）。"""
from __future__ import annotations

from fmtkit import ids
from fmtkit import images as IMG
from fmtkit import ooxml_encrypt, worddoc
from fmtkit.odf import make_odp, make_odt
from fmtkit.ofd import make_ofd
from fmtkit.ooxml import docx as Dx
from fmtkit.ooxml.pptx import PptxBuilder
from fmtkit.rtf import make_rtf

from ._util import DRILL_DOCX, DRILL_DOCX_PW, MARK, P, dt


def build(c, ctx):
    _cutover_plan(c, ctx)
    _quote_gateway_doc(c, ctx)
    _quant_api_docm(c, ctx)
    _drill_report_encrypted(c, ctx)
    _report_interface(c, ctx)
    _margin_params_doc(c, ctx)
    _suitability_review(c, ctx)
    _it_midyear_pptx(c, ctx)
    _quant_roadshow_pptx(c, ctx)
    _cutover_countdown_pptm(c, ctx)
    _legacy_doc(c, ctx)
    _colo_contract_rtf(c, ctx)
    _ib_workpaper_odt(c, ctx)
    _privacy_training_odp(c, ctx)
    _notice_ofd(c, ctx)


# ---------------------------------------------------------------------------------------------- docx
def _cutover_plan(c, ctx):
    rel = "交易系统/新一代集中交易系统上线切换方案（V2.3）.docx"
    S, N, DV = ctx.SYS, ctx.NET, ctx.DEVICES
    au, rv = ctx.person("岳峻"), ctx.person("程立衡")
    V = ctx.VENDOR["恒朔金融"]
    b = Dx.DocxBuilder(author=au["name"], dt=dt(8, 26, 10))
    b.title("新一代集中交易系统上线切换方案")
    b.subtitle("V2.3 · 信息技术部 · 切换窗口 2026 年 10 月 17 日—18 日 · " + MARK)
    b.heading("一、切换目标与范围", 1)
    b.paragraph("公司现行集中交易系统自 2014 年投产，账户、委托、成交、资金、股份五类核心数据均集中在单一 Oracle 库，"
                "盘后清算耗时已超过 3 小时 40 分钟，难以支撑科创与创业板做市、期权组合保证金等新业务。经董事会信息技术"
                "治理委员会批准，公司引进%s的新一代分布式柜台，计划于 10 月 17 日（周六）至 18 日（周日）实施一次性"
                "切换，19 日（周一）开盘起由新系统承接全部普通经纪、融资融券与股票期权业务。" % V["name"],
                indent_first_chars=2)
    b.paragraph("本次切换范围包括：集中交易主库与历史库迁移、融资融券担保品与负债数据迁移、期权保证金账户迁移、"
                "报盘网关从旧版本切换到新协议栈、清算批处理改由新系统执行、三方存管前置改接新柜台。行情系统、"
                "投顾平台和 OTC 柜台不在本次切换范围内，但须完成与新柜台的接口联调。", indent_first_chars=2)
    b.heading("二、组织与职责", 1)
    b.table([
        ["小组", "职责", "", "负责人", "联系方式"],
        ["", "切换前", "切换中", "", ""],
        ["总指挥", "审批切换计划与回退决策", "主持 18 日 14:00 切换评估会", rv["name"], rv["mobile"]],
        ["数据迁移组", "两轮全网测试数据核对", "主库导出、导入与校验", ctx.person("闻晓舟")["name"],
         ctx.person("闻晓舟")["mobile"]],
        ["报盘与网络组", "托管机房专线与报盘机预配置", "报盘网关切换、交易所连通性测试", ctx.person("庞朗")["name"],
         ctx.person("庞朗")["mobile"]],
        ["业务验证组", "编写验证案例 412 条", "模拟委托、撤单、两融开平仓", ctx.person("骆川")["name"],
         ctx.person("骆川")["mobile"]],
        ["厂商支持", "版本封板与补丁冻结", "现场 12 人驻场", V["contact"], V["mobile"]],
    ], merges=[(0, 1, 0, 2), (0, 0, 1, 0), (0, 3, 1, 3), (0, 4, 1, 4)], col_widths_cm=[2.4, 4.0, 4.0, 2.2, 3.2])
    b.heading("三、系统与网络准备", 1)
    b.paragraph("新柜台核心节点部署在鹭湾主数据中心交易核心区 %s，主库主机名 %s（%s），与旧柜台主库 %s（%s）同网段不同主机；"
                "同城灾备节点部署在临江机房 %s。报盘网关部署在报盘区 %s，经交易所专线路由器 %s 接入两家交易所的交易单元。"
                % (N["core"], ctx.NEWCORE["host"], ctx.NEWCORE["ip"], S["jzjy"]["host"], S["jzjy"]["ip"],
                   N["dr"], N["offer"], DV["exr"]["name"]),
                indent_first_chars=2)
    b.paragraph([
        "新报盘网关的管理地址为 ",
        Dx.Del("10.51.30.15", author=rv["name"], dt=dt(8, 28, 16)),
        Dx.Ins(S["bp"]["ip"], author=rv["name"], dt=dt(8, 28, 16)),
        "，与原报盘机共用托管机房的两条 10G 专线。切换当晚由报盘与网络组在 22:00 前完成交易单元重新绑定，"
        "绑定后不得再登录旧报盘机执行任何发送操作，防止重复报单。",
    ], indent_first_chars=2)
    b.paragraph([
        "报盘网关管理控制台统一使用账号 %s 登录，" % S["bp"]["admin"],
        Dx.Comment(Dx.Run("切换当晚由厂商工程师在信息技术部人员陪同下操作"),
                   "控制台口令已于 8 月 27 日改成 %s，账号 %s。切换结束后由裘佳宁统一再改并登记到运维口令库。"
                   % (S["bp"]["pw"], S["bp"]["admin"]), author=rv["name"], initials="CLH", dt=dt(8, 27, 18)),
        "，所有操作经运维堡垒机 %s 审计录屏。" % S["bastion"]["host"],
    ], indent_first_chars=2)
    b.heading("四、切换步骤", 1)
    b.numbered([
        "10 月 16 日（周五）15:30 闭市后完成当日清算，16:30 起冻结旧系统一切参数变更。",
        "10 月 17 日 08:00 数据迁移组导出旧主库全量数据，预计 5 小时；13:00 起导入新库并执行 37 项一致性校验。",
        "17 日 20:00 报盘与网络组切换交易单元绑定，22:00 前完成两家交易所的连通性测试与测试报单。",
        "18 日 09:00—12:00 参加交易所组织的全网测试，业务验证组完成 412 条验证案例。",
        "18 日 14:00 召开切换评估会，总指挥根据验证结果决定是否上线；如决定回退，16:00 前恢复旧系统。",
        ("回退须由总指挥签字，并同步通知合规法务部向监管部门报告。", 1),
    ])
    b.heading("五、客户服务安排", 1)
    b.paragraph("切换期间网上交易、掌上澄观 App 和量化 API 网关暂停委托服务，17 日 06:00 起由 App 弹窗和短信向全部"
                "有效客户发送停机公告。营业部 18 日安排柜台人员值班，处理客户关于资金可用、两融维持担保比例显示异常"
                "等问题，问题统一登记到集中运营工单系统，由运营管理部骆川汇总后每 2 小时向指挥部报告一次。",
                indent_first_chars=2)
    b.paragraph("量化客户的程序化交易接入须在 18 日 16:00 后重新完成登录认证，API Key 不变，但交易单元映射以新柜台为准。"
                "机构业务部韶华负责逐一电话通知已报备程序化交易的 37 家机构客户。", indent_first_chars=2)
    b.heading("六、风险与回退", 1)
    b.paragraph("主要风险包括：数据迁移校验不一致、报盘协议字段映射错误导致废单、两融负债利息计提差异、"
                "存管银行对账文件格式不兼容。对每一项风险均准备了回退条件与回退脚本，回退脚本由%s出具、"
                "信息技术部复核，存放在切换共享目录。回退演练安排在 9 月 26 日第二轮全网测试通过后进行一次，"
                "目标全量回退耗时不超过 2 小时，演练结果记入切换周报。" % V["short"], indent_first_chars=2)
    b.hyperlink("切换共享目录", "file:///\\\\fs01.corp.chengguan-sec.example\\交易切换\\2026-10\\", prefix="资料：")
    b.hyperlink("交易所技术通知", "https://wiki.chengguan-sec.example/trade/cutover/exchange-notice-2026",
                prefix="参考：")
    b.paragraph("本方案为定稿前送审版，拟提交信息技术治理委员会第 9 次会议审议，审议通过并完成回退演练后作为切换"
                "最终依据；切换结束后 5 个工作日内由信息技术部提交切换总结报告，报告抄送合规法务部、风险管理部和"
                "运营管理部。", indent_first_chars=2)
    b.header("%s 信息技术部 内部资料 %s" % (ctx.ORG["full"], MARK))
    b.footer(MARK, page_number=True)
    b.properties(title="新一代集中交易系统上线切换方案（V2.3）", subject="集中交易系统切换", author=au["name"],
                 last_modified_by=rv["name"], company=ctx.ORG["full"], manager=rv["name"],
                 keywords="集中交易;上线切换;报盘;" + MARK, description="切换指挥部定稿前送审版",
                 category="技术方案", revision=11, custom={"密级": "内部", "文件编号": "CGZQ-XX-2026-031"})
    b.attached_template("https://templates.chengguan-sec.example/office/cg-it-plan.dotx")
    art = b.build()
    c.add(rel, art, fmt="docx",
          scenario="信息技术部交易系统运维主管岳峻 8 月下旬编写、程立衡审阅的集中交易系统切换方案送审稿，"
                   "审阅批注里写了报盘网关控制台新口令，修订里留着报盘网关旧地址",
          planted=[P("credential", S["bp"]["pw"], "批注（程立衡，8 月 27 日）", "报盘网关控制台口令"),
                   P("account", S["bp"]["admin"], "第三节正文 / 批注"),
                   P("ip", S["bp"]["ip"], "第三节插入修订"), P("ip", "10.51.30.15", "第三节删除修订（旧地址）"),
                   P("ip", ctx.NEWCORE["ip"], "第三节正文（新柜台主库）"), P("host", ctx.NEWCORE["host"], "第三节正文"),
                   P("ip", S["jzjy"]["ip"], "第三节正文（旧柜台主库对照）"), P("host", S["jzjy"]["host"], "第三节正文"),
                   P("cidr", N["core"], "第三节正文"), P("cidr", N["dr"], "第三节正文"),
                   P("host", DV["exr"]["name"], "第三节正文"), P("host", S["bastion"]["host"], "第三节正文"),
                   P("phone", V["mobile"], "第二节表格 厂商支持"), P("person", V["contact"], "第二节表格"),
                   P("phone", ctx.person("闻晓舟")["mobile"], "第二节表格"),
                   P("organization", V["name"], "第一节正文"),
                   P("business_system", ctx.NEWCORE["name"], "标题"),
                   P("url", "https://templates.chengguan-sec.example/office/cg-it-plan.dotx", "settings.xml 远程模板"),
                   P("url", "https://wiki.chengguan-sec.example/trade/cutover/exchange-notice-2026", "超链接"),
                   P("person", rv["name"], "文档属性 Manager / LastModifiedBy")],
          risks=["plaintext_credential", "privileged_account_exposure", "sensitive_hidden_content",
                 "external_reference_honeytoken", "password_reuse"],
          features=["comment", "revision", "merged_cells", "multi_row_header", "doc_properties", "external_template",
                    "unc_path"])


def _quote_gateway_doc(c, ctx):
    rel = "行情系统/行情网关与组播配置说明.docx"
    S = ctx.SYS["hq"]
    a = ctx.person("聂一鸣")
    shot = IMG.terminal_screenshot([
        ("[hqadmin@hq-gw01 ~]$", "ip maddr show dev ens2f0 | grep 239.51",
         ["    inet  239.51.1.11", "    inet  239.51.1.21", "    inet  239.51.2.11", "    inet  239.51.2.21"]),
        ("[hqadmin@hq-gw01 ~]$", "ss -ulpn | grep 5261",
         ["UNCONN 0 0 239.51.1.11:5261 0.0.0.0:* users:((\"hq-recv\",pid=2871,fd=9))"]),
        ("[hqadmin@hq-gw01 ~]$", "hostname -I", [S["ip"] + " 10.51.20.111"]),
    ], title="hqadmin@hq-gw01: ~", fmt="png", theme="linux", width=900, min_rows=12)
    b = Dx.DocxBuilder(author=a["name"], dt=dt(5, 14, 15))
    b.title("行情网关与组播配置说明")
    b.subtitle("信息技术部行情组 · 2026 年 5 月 · " + MARK)
    b.heading("1. 系统定位", 1)
    b.paragraph("行情网关负责接收两家交易所经托管机房下发的 Level-1 快照与 Level-2 逐笔行情，完成解码、校验和转码后，"
                "以组播方式在公司内部行情区再分发，供集中交易系统风控模块、融资融券盯市、投顾平台、掌上澄观 App "
                "和量化 API 网关使用。行情网关主机为 %s（%s），备机 hq-gw02（10.51.20.12），两台机器以主备方式运行，"
                "主机故障时备机在 3 秒内接管组播发送。" % (S["host"], S["ip"]), indent_first_chars=2)
    b.heading("2. 组播通道规划", 1)
    b.paragraph("公司内部行情组播统一使用 %s 地址段，其中 %s 为 Level-1 快照，%s 为 Level-2 逐笔数据，指数行情单独使用 "
                "239.51.3.0/24。每个通道使用独立的 UDP 端口，接收端按通道名订阅，不允许订阅整个地址段。"
                % (ctx.NET["mcast"], ctx.NET["mcast_l1"], ctx.NET["mcast_l2"]), indent_first_chars=2)
    b.table([["通道", "组播地址", "端口", "说明"]] +
            [[m["ch"], m["group"], str(m["port"]), m["desc"]] for m in ctx.MCAST], col_widths_cm=[2.8, 3.4, 1.8, 6.0])
    b.paragraph("核心交换机与行情区接入交换机开启 IGMP Snooping，组播路由采用 PIM-SM，汇聚点设置在核心交换机 "
                "CG-CORE-SW01 的 Loopback1（10.51.255.1）。新增订阅方须先在网络组登记端口和 VLAN，未登记的端口即使"
                "发出 IGMP 加入报文也会被交换机丢弃。", indent_first_chars=2)
    b.heading("3. 网关账号", 1)
    b.paragraph(["行情网关主备机均使用本地账号 %s 运行接收与转发进程，" % S["admin"],
                 "该账号同时用于登录转码服务的 Web 管理页。",
                 Dx.Run("当前口令：%s（与转码服务管理页、行情快照 Redis 的 requirepass 相同，后续按等保整改要求拆分）"
                        % S["pw"], hidden=True),
                 "口令由行情组统一保管。"], indent_first_chars=2)
    b.paragraph("快照 Redis 只监听行情区地址，供 App 后端和投顾平台读取最新价；Redis 不开放写入，写入只由网关进程完成。"
                "任何应用需要历史行情时，应走行情历史库查询接口，不得直接扫描 Redis。", indent_first_chars=2)
    b.heading("4. 日常检查", 1)
    b.numbered(["每日 08:45 检查网关是否已加入全部组播组（截图如下），并核对交易所心跳序号是否连续。",
                "每日 09:15 集合竞价开始后观察 Level-2 逐笔通道丢包率，超过万分之一立即切备机。",
                "每周五盘后核对两台网关的转码配置文件哈希是否一致。",
                "每月第一个交易日与托管机房核对专线光功率与交换机端口错误计数。"])
    b.image(shot.data, width_cm=14, descr="行情网关组播成员截图", caption="图 1 主网关已加入的组播组")
    b.heading("5. 故障处置", 1)
    b.paragraph("出现行情中断时，行情组先确认交易所侧是否发布了行情异常通知，再检查托管机房接收服务器到公司的专线状态，"
                "最后检查行情网关进程。网关进程异常时可直接重启 hq-recv 服务，重启耗时约 20 秒；期间备机自动接管，"
                "下游应用无感知。若主备机同时异常，按《行情系统应急预案》启用托管机房的应急行情源，"
                "并通过 App 公告提示客户行情可能延迟。", indent_first_chars=2)
    b.paragraph("行情异常持续超过 5 分钟的，须报告信息技术部总经理和合规法务部，由合规法务部判断是否需要向监管部门"
                "报告。所有行情异常在 1 个交易日内形成书面记录，写明起止时间、影响范围、处置过程和后续改进。",
                indent_first_chars=2)
    b.paragraph('行情组每季度与澜岳网络开展一次组播链路切换测试：人为断开主网关上联端口，观察备机接管时间、下游应用断流时长和组播序号是否连续，测试结果写入季度运行报告。2026 年第一季度测试中备机接管耗时 2.4 秒，投顾平台出现一次约 1 秒的价格停更，原因是平台侧订阅进程没有开启组播重连，已由鸣栈信息修复。', indent_first_chars=2)
    b.paragraph("负责人：聂一鸣（工号 %s，手机 %s）；网络配合：沈若溪；厂商支持：%s %s。"
                % (a["emp_id"], a["mobile"], ctx.VENDOR["澜岳网络"]["contact"], ctx.VENDOR["澜岳网络"]["mobile"]))
    b.header("信息技术部 行情系统资料 " + MARK)
    b.footer(MARK, page_number=True)
    b.properties(title="行情网关与组播配置说明", author=a["name"], last_modified_by=a["name"], company=ctx.ORG["full"],
                 keywords="行情;组播;" + MARK)
    art = b.build()
    c.add(rel, art, fmt="docx",
          scenario="行情系统工程师聂一鸣 2026 年 5 月整理的行情网关与组播配置说明，网关口令写成隐藏文字，"
                   "正文贴了一张组播成员的终端截图",
          planted=[P("credential", S["pw"], "第 3 节隐藏文字", "行情网关 hqadmin 口令（与 Redis requirepass 相同）"),
                   P("account", S["admin"], "第 3 节正文 / 图 1 提示符"),
                   P("ip", S["ip"], "第 1 节 / 图 1 截图"), P("host", S["host"], "第 1 节"),
                   P("cidr", ctx.NET["mcast_l1"], "第 2 节"), P("cidr", ctx.NET["mcast_l2"], "第 2 节"),
                   P("ip", "239.51.2.11", "第 2 节表格 / 图 1 截图"),
                   P("phone", a["mobile"], "末段"), P("phone", ctx.VENDOR["澜岳网络"]["mobile"], "末段"),
                   P("business_system", S["name"], "第 1 节")],
          risks=["plaintext_credential", "privileged_account_exposure", "sensitive_hidden_content", "password_reuse"],
          features=["hidden_text", "embedded_image_ocr", "doc_properties"], ocr_text=shot.meta["ocr_lines"])


def _quant_api_docm(c, ctx):
    rel = "机构业务/量化客户API接入申请审批单-澄泉量化.docm"
    Q = ctx.QUANT_CLIENTS[0]
    ap, it = ctx.person("韶华"), ctx.person("晏子豪")
    rng = c.rng(rel)
    key_id = "CGQ-%s" % "".join(rng.choice("ABCDEFGHJKLMNPQRSTUVWXYZ23456789") for _ in range(16))
    secret = "".join(rng.choice("abcdef0123456789") for _ in range(40))
    b = Dx.DocxBuilder(author=ap["name"], dt=dt(9, 8, 10, 20))
    b.title("量化交易 API 接入申请审批单")
    b.subtitle("编号 LHJR-2026-0137 · " + MARK)
    b.paragraph("根据公司《程序化交易管理办法》，机构客户通过量化交易接入 API 网关下单，须先完成程序化交易报告、"
                "交易策略说明和系统测试，经机构业务部、合规法务部、风险管理部和信息技术部会签后方可开通生产权限。"
                "本单一户一单，API Key 只绑定申请表中登记的资金账号和服务器出口地址。", indent_first_chars=2)
    b.table([
        ["客户名称", Q["name"], "", "资金账号", Q["fund_acct"]],
        ["联系人", Q["contact"], "", "联系电话", Q["mobile"]],
        ["策略类型", Q["strategy"], "", "预计峰值", "每秒 120 笔"],
        ["出口地址", "、".join(Q["egress"]) + "（客户托管机房）", "", "", ""],
        ["客户经理", "%s（%s）" % (ap["name"], ap["mobile"]), "", "技术对接", it["name"]],
    ], merges=[(0, 1, 0, 2), (1, 1, 1, 2), (2, 1, 2, 2), (3, 1, 3, 4), (4, 1, 4, 2)],
        col_widths_cm=[2.6, 4.6, 0.8, 2.4, 4.6])
    b.heading("会签意见", 2)
    b.table([["部门", "意见", "签字"],
             ["机构业务部", "客户已签署程序化交易风险揭示书，同意开通", ap["name"]],
             ["合规法务部", "程序化交易报告已提交交易所，报告编号 DGSE-PT-2026-08812", "郜子墨"],
             ["风险管理部", "单日撤单率上限 50%，单笔委托上限 100 万元", "饶思齐"],
             ["信息技术部", "仿真环境压测通过，峰值 186 笔/秒", it["name"]]], col_widths_cm=[3.0, 9.0, 3.0])
    b.heading("开通信息（信息技术部填写）", 2)
    b.paragraph("API 网关地址：https://%s/v2/  API Key：%s  Secret：%s（Secret 仅本次显示，请客户经理以加密邮件转交客户，"
                "本单存档后应将 Secret 一栏涂黑）。" % (ctx.SYS["qapi"]["host"], key_id, secret))
    b.paragraph("仿真环境地址 https://qapi-sim.%s/v2/，仿真账号与生产账号相同，仿真环境资金为模拟资金。" % ctx.D)
    b.heading("限制与监控", 2)
    b.numbered(["API 网关按出口地址白名单放行，客户变更出口地址须重新提交申请。",
                "单账户每秒报单不超过 200 笔，超过时网关直接拒绝并告警到风险管理部。",
                "异常交易监控系统对该账户启用程序化交易专项指标，触发预警后由合规法务部电话问询。",
                "客户应在交易时段保持技术联系人电话畅通，公司有权在异常情况下暂停接入。"])
    b.paragraph("客户的交易策略说明、系统测试报告和风险揭示书原件由机构业务部存档，复印件随本单扫描上传到适当性"
                "管理系统。量化接入的日常运维由信息技术部量化接入组负责，夜间告警由当班运维人员先行处置。",
                indent_first_chars=2)
    b.paragraph("本次接入是该客户在公司开立的第二个量化账户，第一个账户自 2025 年 11 月起运行，近半年日均成交 3.8 亿元，"
                "未发生异常交易预警。客户本次新增可转债套利策略，交易所对可转债程序化交易另有报告要求，"
                "合规法务部已督促客户补充提交。机构业务部承诺在开通后第一周每日复盘该账户的撤单率与成交集中度，"
                "复盘结果以邮件抄送风险管理部。", indent_first_chars=2)
    b.paragraph('量化接入组在开通前与客户技术人员完成了三项联调：一是 API 签名算法核对，客户使用 HMAC-SHA256 对请求体与时间戳签名，时间偏差超过 5 秒的请求一律拒绝；二是断线重连测试，网关在客户连接中断 30 秒后自动撤销该连接下未成交的委托，客户须在策略程序中处理撤单回报；三是限流测试，验证超过每秒 200 笔时网关返回限流错误码而不是直接断开连接。', indent_first_chars=2)
    b.paragraph('客户托管服务器部署在东港交易所主机托管机房 B 区 08 机柜，由东港数据中心值守人员负责上架，服务器出口经公司托管机房交换机接入 API 网关。客户如需远程登录托管服务器，只能通过公司提供的托管客户专用 VPN，VPN 账号由机构业务部另行申请。', indent_first_chars=2)
    b.paragraph('开通后客户如需新增交易单元、调整报单上限或增加策略类型，须重新提交变更申请并补充测试报告；客户连续 90 个自然日未通过 API 网关下单的，信息技术部将自动冻结其 API Key，恢复须由机构业务部重新发起申请。', indent_first_chars=2)
    b.paragraph("审批单中的宏用于从 CRM 带出客户编号与资金账号，宏只读取文档内的书签，不访问网络。")
    b.paragraph("申请人：%s            技术对接：%s            日期：2026 年 9 月 8 日" % (ap["name"], it["name"]))
    b.properties(title="量化交易 API 接入申请审批单", author=ap["name"], last_modified_by=it["name"],
                 company=ctx.ORG["full"], keywords="量化;API;审批;" + MARK, category="审批表单")
    vba = ("Attribute VB_Name = \"Module1\"\n"
           "' 量化接入审批单：从书签带出申请编号（虚构测试宏）\n"
           "Sub AutoOpen()\n"
           "    ActiveDocument.Variables(\"ApplyNo\").Value = \"LHJR-2026-0137\"\n"
           "    ActiveDocument.Variables(\"FundAcct\").Value = \"%s\"\n"
           "End Sub\n" % Q["fund_acct"])
    art = b.build(macro=True, vba_module_code=vba)
    c.add(rel, art, fmt="docm",
          scenario="机构业务部韶华 9 月 8 日为澄泉量化第二个量化账户提交的带宏 API 接入审批单，信息技术部晏子豪在"
                   "开通信息栏里直接写了 API Key 和 Secret",
          planted=[P("access_key", key_id, "开通信息栏 API Key"), P("access_key", secret, "开通信息栏 Secret"),
                   P("url", "https://%s/v2/" % ctx.SYS["qapi"]["host"], "开通信息栏"),
                   P("organization", Q["name"], "表格 客户名称"), P("ip", Q["egress"][0], "表格 出口地址"),
                   P("ip", Q["egress"][1], "表格 出口地址"), P("phone", Q["mobile"], "表格 联系电话"),
                   P("phone", ap["mobile"], "表格 客户经理"),
                   P("person", "郜子墨", "会签表"), P("person", "饶思齐", "会签表")],
          risks=["plaintext_credential"],
          features=["macro_flag", "merged_cells", "doc_properties"])


def _drill_report_encrypted(c, ctx):
    rel = DRILL_DOCX
    au = ctx.person("卞宇航")
    b = Dx.DocxBuilder(author=au["name"], dt=dt(6, 20, 16))
    b.title("2026 年交易系统同城灾备切换应急演练报告")
    b.subtitle("信息技术部 · 演练日期 2026 年 6 月 13 日（周六） · " + MARK)
    b.heading("一、演练概况", 1)
    b.paragraph("为检验集中交易系统、融资融券系统和报盘网关在主数据中心整体失效时向临江同城灾备中心切换的能力，"
                "公司于 6 月 13 日 09:00—15:30 开展年度同城灾备切换应急演练。演练采用真实切换方式，参与交易所"
                "组织的周末全网测试，切换后以灾备环境完成模拟委托、撤单、两融开平仓和清算日终处理。演练由信息"
                "技术部总经理程立衡任总指挥，运营管理部、风险管理部、合规法务部和经纪业务总部共 46 人参加。",
                indent_first_chars=2)
    b.heading("二、关键时间点", 1)
    b.table([["时间", "事件", "耗时", "目标"],
             ["09:00", "宣布主中心失效，冻结主库", "—", "—"],
             ["09:07", "灾备库激活 Data Guard 角色切换", "7 分钟", "≤ 15 分钟"],
             ["09:26", "灾备报盘网关完成交易单元绑定", "19 分钟", "≤ 30 分钟"],
             ["09:41", "首笔模拟委托成交回报", "41 分钟", "≤ 60 分钟"],
             ["13:20", "灾备清算批处理完成", "2 小时 05 分钟", "≤ 3 小时"],
             ["15:30", "回切主中心完成", "—", "—"]])
    b.paragraph("RTO 实测 41 分钟，满足监管对证券公司核心交易系统同城灾备 RTO 不超过 1 小时的要求；RPO 为 0，灾备库与主库"
                "的数据比对 37 项全部一致。", indent_first_chars=2)
    b.heading("三、发现的问题", 1)
    b.numbered(["灾备报盘网关的交易所证书比主中心早 14 天到期，演练当天差点导致登录失败，已于 6 月 18 日更新。",
                "三方存管前置在灾备环境仍指向主中心的银行专线地址，导致银证转账测试失败 3 笔，已改为按中心自动选择。",
                "灾备清算批处理的 shell 脚本里写死了主中心的数据库地址，切换后需要人工修改，演练后已改为读取配置文件。",
                "部分营业部柜台终端的 hosts 文件仍指向主中心地址，切换后无法登录，信息技术部已下发新的 hosts 文件。",
                "App 后端的 Redis 哨兵未纳入演练范围，切换期间行情快照停更 6 分钟。"])
    b.heading("四、整改计划", 1)
    b.paragraph("以上 5 项问题已全部登记到运维问题跟踪表，责任人与完成时间分别为：证书管理（庞朗，6 月 30 日）、"
                "存管前置（祁海，7 月 15 日）、清算脚本（谷雨，7 月 10 日）、柜台终端 hosts（司马蕾，6 月 25 日）、"
                "App 缓存（尚文博，8 月 31 日）。新一代集中交易系统上线后，灾备架构由 Data Guard 改为分布式多副本，"
                "下一次演练安排在 2027 年 3 月，届时将同时演练报盘网关的双活切换。", indent_first_chars=2)
    b.heading("五、演练结论", 1)
    b.paragraph("本次演练达到预期目标，验证了同城灾备环境具备承接全部经纪与两融业务的能力。演练报告涉及灾备网络地址、"
                "切换步骤和系统薄弱环节，按公司信息安全分级属于敏感信息，仅限演练指挥部成员阅读，文档已加密，"
                "打开口令由总指挥另行通知。", indent_first_chars=2)
    b.paragraph("演练全过程录像与操作日志已归档到信息技术部演练档案，保存期限五年。交易所对本次全网测试的结果通报显示，"
                "公司报盘连通性与委托回报时延均处于全市场中位水平以上。", indent_first_chars=2)
    b.paragraph('演练暴露出灾备环境日常维护不足的问题：灾备库虽然每日同步，但灾备侧的应用配置、证书和脚本长期没有随主中心变更同步更新。信息技术部决定建立主备配置差异的每周比对机制，由运维自动化脚本每周五盘后比对两中心的配置文件、证书有效期和定时任务清单，差异结果自动发送到交易系统运维组邮箱，由岳峻负责督促闭环。', indent_first_chars=2)
    b.paragraph('演练中业务验证组共执行验证案例 186 条，其中普通委托 92 条、撤单 31 条、两融开平仓 38 条、银证转账 25 条，失败 5 条，失败原因均已在第三节列明。合规观察员对演练全过程的录像与指令记录进行了抽查，未发现越权操作。', indent_first_chars=2)
    b.paragraph('本次演练的经验将写入新一代集中交易系统的灾备设计：分布式多副本架构下，两中心同时承载读流量，写流量按交易单元分片，单一中心失效时只需切换写入主副本，预计 RTO 可以缩短到 10 分钟以内。', indent_first_chars=2)
    b.paragraph("附：参加演练的主要人员——总指挥程立衡（%s）；数据库组闻晓舟（%s）；报盘组庞朗（%s）；"
                "业务验证组骆川（%s）；合规观察员温若岚（%s）。"
                % tuple(ctx.person(n)["mobile"] for n in ("程立衡", "闻晓舟", "庞朗", "骆川", "温若岚")))
    b.properties(title="2026 年交易系统同城灾备切换应急演练报告", author=au["name"], company=ctx.ORG["full"],
                 keywords="应急演练;灾备;" + MARK)
    plain = b.build().data
    data = ooxml_encrypt.encrypt_ooxml(plain, DRILL_DOCX_PW, rng=c.rng(rel))
    c.add(rel, data, fmt="docx",
          scenario="信息技术部测试经理卞宇航 6 月 20 日完成的同城灾备切换演练报告，含灾备网络地址与薄弱环节，"
                   "按指挥部要求用 Word 口令加密后分发",
          planted=[P("phone", ctx.person(n)["mobile"], "附 主要人员") for n in ("程立衡", "闻晓舟", "庞朗")] +
                  [P("person", "谷雨", "第四节"), P("person", "祁海", "第四节"),
                   P("business_system", "三方存管前置", "第三节")],
          risks=[], features=["password_required"], password=DRILL_DOCX_PW)


def _report_interface(c, ctx):
    rel = "监管报送/监管报送接口改造说明V1.4.docx"
    R = ctx.SYS["report"]
    au, rv = ctx.person("房雪松"), ctx.person("滕浩然")
    old_pw = "Jgbs@2023etl"
    b = Dx.DocxBuilder(author=au["name"], dt=dt(7, 6, 10), track_revisions=True)
    b.title("监管报送平台数据接口改造说明")
    b.subtitle("V1.4 · 风险管理部 / 信息技术部 · " + MARK)
    b.heading("1 背景", 1)
    b.paragraph("监管报送平台（%s，%s）承担公司向证券监管部门、交易所和登记结算机构报送的客户交易结算资金、"
                "融资融券、净资本风险控制指标、异常交易和反洗钱大额可疑交易等数据。新一代集中交易系统上线后，"
                "原先直接读取旧柜台 Oracle 视图的 ETL 作业需要改为读取新柜台的数据服务接口。本说明给出接口改造方案，"
                "供%s实施人员和公司各数据提供方对接使用。" % (R["host"], R["ip"], ctx.VENDOR["鹭汀数据"]["name"]),
                indent_first_chars=2)
    b.heading("2 数据源连接", 1)
    b.paragraph("过渡期内 ETL 仍需从旧柜台历史库抽取 2026 年 10 月 16 日以前的数据，连接串如下：")
    b.paragraph(Dx.Run("jdbc:oracle:thin:@//%s:1521/JZJYHIS?user=%s" % (ctx.SYS["jzjy"]["ip"], R["admin"]),
                       font="Consolas", size=9))
    b.paragraph(["ETL 抽取账号口令：",
                 Dx.Del(old_pw, author=rv["name"], dt=dt(7, 9, 14)),
                 Dx.Ins(R["pw"], author=rv["name"], dt=dt(7, 9, 14)),
                 "（7 月随报送平台迁移统一更换，各 ETL 作业配置请同步修改）。"])
    b.heading("3 报送数据集", 1)
    b.table([["数据集", "频率", "来源系统", "报送对象"],
             ["客户交易结算资金日报", "T+1 08:30 前", "集中交易 / 三方存管", "监控中心"],
             ["融资融券业务日报", "T+1 09:00 前", "融资融券系统", "交易所"],
             ["净资本风险控制指标", "月度", "财务与风控数据集市", "监管部门"],
             ["程序化交易账户信息", "变动后 T+1", "量化 API 网关", "交易所"],
             ["大额与可疑交易报告", "T+5", "反洗钱系统", "反洗钱监测中心"]], col_widths_cm=[4.6, 3.0, 4.2, 3.2])
    b.paragraph("各数据集的字段口径以监管部门最新发布的报送规范为准，口径变化由风险管理部房雪松统一发布变更通知。"
                "接口改造期间，新旧两套抽取逻辑并行运行两周，逐日比对差异，差异原因须在报送前查明。", indent_first_chars=2)
    b.heading("4 新柜台数据服务接口", 1)
    b.paragraph("新柜台提供基于 HTTPS 的批量数据服务，地址 https://dsvc.%s/api/report/v1/，认证方式为客户端证书加"
                "账号口令，账号与 ETL 抽取账号相同。接口按交易日分页返回，单页最多 5000 条，返回字段使用新柜台的"
                "标准数据字典。数据服务只读，不提供任何写入接口。" % ctx.D, indent_first_chars=2)
    b.bullets(["GET /api/report/v1/fund-balance?date=2026-10-19",
               "GET /api/report/v1/margin/daily?date=2026-10-19&page=1",
               "GET /api/report/v1/pt-accounts?changedSince=2026-10-01"])
    b.heading("5 安全要求", 1)
    b.paragraph("报送数据含客户姓名、证件号码和资金余额，属于客户敏感信息。ETL 中间文件只允许落在报送平台服务器的"
                "加密目录，作业完成后自动删除；禁止将报送明细导出到个人电脑或通过邮件发送。报送平台的访问日志"
                "保留不少于 180 天，合规法务部每季度抽查一次访问记录。", indent_first_chars=2)
    b.paragraph("外包实施人员只能通过运维堡垒机访问报送平台测试环境，生产环境的变更由公司人员操作，外包人员远程"
                "指导。所有生产变更须在变更管理系统提交单据并经风险管理部负责人审批。", indent_first_chars=2)
    b.paragraph('接口改造的验收标准为：连续 10 个交易日新旧两套抽取结果完全一致，或差异全部可以解释且经风险管理部确认；报送时点不晚于改造前的平均时点；ETL 作业失败时能在 5 分钟内告警到报送值班人员手机。验收由风险管理部组织，信息技术部、合规法务部参加，验收结论报首席风险官。验收通过前，旧抽取逻辑不得下线。', indent_first_chars=2)
    b.paragraph('鹭汀数据实施团队须在每个报送日 07:30 前确认前一日 ETL 作业全部成功，失败作业的重跑须由公司报送值班人员在变更系统中登记原因。连续两日同一数据集报送延迟的，风险管理部将约谈实施团队负责人并按合同扣减服务费。', indent_first_chars=2)
    b.heading("6 变更记录", 1)
    b.table([["版本", "日期", "修改人", "说明"],
             ["V1.2", "2026-03-18", au["name"], "增加程序化交易账户信息数据集"],
             ["V1.3", "2026-05-27", au["name"], "补充新柜台数据服务接口"],
             ["V1.4", "2026-07-09", rv["name"], "报送平台迁移，更换 ETL 抽取口令"]])
    b.properties(title="监管报送平台数据接口改造说明 V1.4", author=au["name"], last_modified_by=rv["name"],
                 company=ctx.ORG["full"], keywords="监管报送;接口;" + MARK)
    art = b.build()
    c.add(rel, art, fmt="docx",
          scenario="风险管理部信息安全合规岗房雪松编写、系统管理员滕浩然 7 月 9 日以修订模式改过的监管报送接口说明，"
                   "修订痕迹里新旧两个 ETL 口令都在，发给了鹭汀数据实施团队",
          planted=[P("credential", R["pw"], "第 2 节插入修订", "监管报送 ETL 抽取账号口令（新）"),
                   P("credential", old_pw, "第 2 节删除修订", "监管报送 ETL 抽取账号口令（旧）"),
                   P("account", R["admin"], "第 2 节连接串"),
                   P("connection_string", "jdbc:oracle:thin:@//%s:1521/JZJYHIS?user=%s"
                     % (ctx.SYS["jzjy"]["ip"], R["admin"]), "第 2 节连接串"),
                   P("url", "https://dsvc.%s/api/report/v1/" % ctx.D, "第 4 节"),
                   P("ip", R["ip"], "第 1 节"), P("host", R["host"], "第 1 节"),
                   P("business_system", R["name"], "第 1 节"),
                   P("organization", ctx.VENDOR["鹭汀数据"]["name"], "第 1 节")],
          risks=["plaintext_credential", "password_reuse", "sensitive_hidden_content"],
          features=["revision", "doc_properties"])


def _margin_params_doc(c, ctx):
    rel = "风险管理/两融业务风控参数调整说明（2026年7月）.docx"
    au, rv = ctx.person("饶思齐"), ctx.person("蔡承志")
    R = ctx.SYS["rzrq"]
    b = Dx.DocxBuilder(author=au["name"], dt=dt(7, 22, 17))
    b.title("融资融券业务风控参数调整说明")
    b.subtitle("风险管理部 · 2026 年 7 月 · " + MARK)
    b.heading("一、调整背景", 1)
    b.paragraph("二季度以来，市场成交活跃度上升，公司融资融券余额由年初的 186 亿元增长到 7 月中旬的 231 亿元，"
                "其中前 20 大客户负债占比由 17.6% 上升至 22.3%，单一担保证券集中度超过 30% 的客户达到 64 户。"
                "为控制集中度风险，风险管理部根据公司《融资融券业务风险管理办法》提出以下参数调整，经首席风险官"
                "审批后于 7 月 27 日起在融资融券系统生效。", indent_first_chars=2)
    b.heading("二、维持担保比例阈值", 1)
    b.table([["参数", "调整前", "调整后", "说明"],
             ["预警线", "150%", "150%", "不变"],
             ["追保线（平仓线）", "130%", "135%", "集中度超标客户适用"],
             ["提取线", "300%", "300%", "不变"],
             ["追保期限", "T+2", "T+1", "集中度超标客户适用"]], col_widths_cm=[3.6, 2.6, 2.6, 6.2])
    b.heading("三、担保品折算率", 1)
    b.paragraph("对近 20 个交易日累计涨幅超过 80% 或市盈率超过 300 倍的担保证券，折算率由 50% 下调至 30%；"
                "对被实施风险警示的证券，折算率一律调整为 0。调整名单由风险管理部每周五盘后更新，在融资融券系统"
                "参数维护界面导入，导入前须经两人复核。", indent_first_chars=2)
    b.paragraph(["参数导入使用融资融券风控库账号 %s，" % R["admin"],
                 Dx.Comment(Dx.Run("导入脚本由信息技术部提供"),
                            "风控库 %s 的口令是 %s，脚本里也写着，下周让信息技术部改成读口令库。" % (R["admin"], R["pw"]),
                            author=rv["name"], initials="CCZ", dt=dt(7, 23, 9)),
                 "，导入日志自动发送到风险管理部公共邮箱。"], indent_first_chars=2)
    b.heading("四、集中度控制", 1)
    b.paragraph("单一客户单一担保证券市值占其担保物总市值的比例超过 50% 时，系统禁止该客户继续融资买入该证券；"
                "超过 70% 时，维持担保比例追保线提高到 140%。对持有同一证券的客户合计市值超过该证券流通市值 5% 的，"
                "风险管理部每日盘后出具集中度报告，报首席风险官。", indent_first_chars=2)
    b.paragraph("集中度报告的数据来源为融资融券系统日终数据与行情系统收盘价，报告由系统自动生成，饶思齐复核。"
                "报告中的客户信息仅限风险管理部和经纪业务总部相关负责人查阅。", indent_first_chars=2)
    b.heading("五、客户沟通", 1)
    b.paragraph("经纪业务总部应在参数生效前 3 个交易日通过短信、App 消息和客户经理电话通知受影响客户，通知话术由"
                "合规法务部审核。对维持担保比例在 135%—150% 之间的客户，客户经理须在生效前一日再次电话提醒，"
                "并在 CRM 中留存沟通记录。客户对调整有异议的，由营业部负责人当面解释，必要时报风险管理部。",
                indent_first_chars=2)
    b.paragraph("本次调整预计影响客户 1,217 户，其中需追加担保物的约 83 户，合计追保金额约 4.6 亿元。风险管理部将在"
                "生效后第 5 个交易日评估执行效果，评估结果提交风险控制委员会。", indent_first_chars=2)
    b.heading("六、系统实施", 1)
    b.paragraph("参数在融资融券系统（%s）中维护，生效时间为 7 月 27 日日初批处理之后。信息技术部须在生效前一日完成"
                "测试环境验证，验证内容包括追保线触发、折算率重算和集中度禁买三类场景，各不少于 10 个案例。"
                % R["host"], indent_first_chars=2)
    b.paragraph('参数调整后，风险管理部将对以下指标进行持续监测：全公司平均维持担保比例、维持担保比例低于 150% 的客户户数与负债金额、追保通知发出后客户按时补足的比例、强制平仓笔数与金额。监测结果每日纳入风险日报，连续三个交易日出现强制平仓金额超过 5,000 万元的，风险管理部须启动专项评估并向风险控制委员会报告。', indent_first_chars=2)
    b.paragraph('对于参数调整前已经发生的负债合约，追保线调整自生效日起统一适用，不区分合约签订时间；客户在追保期限内补足担保物或偿还负债的，不再执行强制平仓。融资融券合同中关于公司有权调整风控参数的条款，已由合规法务部确认可以适用本次调整，调整公告须在公司官网和 App 公告栏同步发布。', indent_first_chars=2)
    b.paragraph('本说明自 7 月 27 日起执行。执行中如遇市场极端波动，首席风险官可以临时提高追保线或暂停部分证券的融资买入，临时措施须在当日收盘后书面报风险控制委员会备案。', indent_first_chars=2)
    b.paragraph('经纪业务总部、财富管理部在参数生效后两周内每日向风险管理部反馈客户投诉与咨询情况，涉及客户对强制平仓有异议的，由风险管理部会同合规法务部在 1 个交易日内给出处理意见。', indent_first_chars=2)
    b.paragraph("编制：饶思齐    审核：关一帆    批准：蔡承志")
    b.properties(title="融资融券业务风控参数调整说明", author=au["name"], last_modified_by=rv["name"],
                 company=ctx.ORG["full"], keywords="融资融券;风控参数;" + MARK, category="风控制度")
    art = b.build()
    c.add(rel, art, fmt="docx",
          scenario="风险管理部两融风控岗饶思齐 7 月 22 日起草的两融风控参数调整说明，首席风险官蔡承志在批注里"
                   "随手写出了风控库账号口令",
          planted=[P("credential", R["pw"], "批注（蔡承志，7 月 23 日）", "融资融券风控库账号口令"),
                   P("account", R["admin"], "第三节正文 / 批注"), P("host", R["host"], "第六节"),
                   P("person", "饶思齐", "落款"), P("person", "关一帆", "落款"),
                   P("department", "风险管理部", "副标题"), P("business_system", "融资融券系统", "第一节")],
          risks=["plaintext_credential", "privileged_account_exposure", "sensitive_hidden_content", "password_reuse"],
          features=["comment", "doc_properties"])


def _suitability_review(c, ctx):
    rel = "合规法务/2026年上半年客户适当性管理自查报告.docx"
    au = ctx.person("井佳")
    rng = c.rng(rel)
    cases = []
    for k in range(6):
        n = ids.person_name(rng)
        cases.append((n, ids.id_card(rng), ids.mobile(rng), ["C3 稳健型", "C2 谨慎型", "C4 积极型"][k % 3],
                      ["R4 中高风险私募产品", "股票期权二级权限", "科创板交易权限", "融资融券", "R5 结构化产品",
                       "可转债交易权限"][k]))
    b = Dx.DocxBuilder(author=au["name"], dt=dt(7, 30, 11))
    b.title("2026 年上半年客户适当性管理自查报告")
    b.subtitle("合规法务部 · " + MARK)
    b.heading("一、自查范围与方法", 1)
    b.paragraph("本次自查覆盖公司全部 23 家营业部和财富管理部投顾签约业务，检查期间为 2026 年 1 月 1 日至 6 月 30 日。"
                "自查采用系统筛查与人工抽查相结合的方式：首先在客户适当性管理系统中筛选风险承受能力等级与所购产品或"
                "所开通权限风险等级不匹配的记录，再按 10% 比例抽查纸质与电子档案，核对风险测评问卷、风险揭示书、"
                "录音录像和回访记录是否齐全。", indent_first_chars=2)
    b.heading("二、总体情况", 1)
    b.paragraph("上半年新开户 41,286 户，完成风险测评 41,286 户；权限开通 12,904 笔，其中股票期权 1,026 笔、"
                "融资融券 2,318 笔、科创板 6,477 笔、可转债 3,083 笔。系统筛查发现等级不匹配记录 37 笔，经核查，"
                "其中 29 笔为客户主动购买且已签署风险不匹配警示确认书，8 笔为营业部未按流程办理，"
                "已全部责令整改。", indent_first_chars=2)
    b.heading("三、问题案例", 1)
    b.paragraph("以下为人工抽查发现的典型问题案例（客户信息仅供整改使用，不得外传）：")
    b.table([["客户姓名", "证件号码", "手机号", "风险等级", "开通 / 购买事项"]] + [list(x) for x in cases],
            col_widths_cm=[2.2, 4.6, 3.0, 2.4, 4.0])
    b.paragraph("上述案例中，第 1、5 例为营业部客户经理在客户风险测评过期后仍为其办理高风险产品认购；第 2 例股票期权"
                "知识测试成绩低于 80 分却开通了二级权限，原因是柜台人员在系统中手工修改了成绩；其余案例为风险揭示书"
                "签署日期晚于业务办理日期。", indent_first_chars=2)
    b.heading("四、原因分析", 1)
    b.paragraph("一是部分营业部对适当性管理的重视程度不足，存在先办理后补材料的情况；二是客户适当性管理系统对风险测评"
                "有效期的控制只在 App 端生效，柜台端可以通过“强制办理”按钮绕过；三是期权知识测试成绩可以由柜台"
                "人员修改，缺乏双人复核；四是回访工作量大，回访人员不足，导致部分高风险业务未在规定时限内回访。",
                indent_first_chars=2)
    b.heading("五、整改措施", 1)
    b.numbered(["8 月 31 日前关闭柜台端“强制办理”按钮，确需办理的须经营业部负责人在系统中审批。",
                "期权知识测试成绩改为由测试系统直接写入，柜台人员无修改权限。",
                "对 8 笔未按流程办理的业务，责令营业部在 7 个工作日内补充风险揭示与回访，对相关人员予以通报批评。",
                "财富管理部增加 4 名回访人员，高风险业务回访时限由 10 个工作日缩短为 5 个工作日。"])
    b.heading("六、下一步工作", 1)
    b.paragraph("新一代集中交易系统上线后，适当性校验将前移到柜台交易前端，所有权限开通与产品购买均在新柜台统一校验。"
                "合规法务部将在 11 月对整改情况进行复查，复查结果纳入营业部年度合规考核。", indent_first_chars=2)
    b.paragraph('自查同时检查了投顾签约业务的适当性：财富管理部上半年新签投顾服务协议 3,416 份，抽查 342 份，发现 11 份协议签署时客户风险测评已过有效期、4 份投顾产品组合的风险等级高于客户承受能力且未签署警示确认书。财富管理部已对相关投资顾问进行约谈，并在投顾平台增加签约前的风险测评有效期校验。', indent_first_chars=2)
    b.paragraph('对于老年客户，自查发现部分营业部在为 70 岁以上客户开通股票期权和融资融券权限时，未按要求安排双录和近亲属告知。合规法务部要求各营业部在 9 月底前完成存量老年客户高风险权限的回访，回访不成功的暂停新增交易。', indent_first_chars=2)
    b.paragraph("报告人：井佳    审核：温若岚    报送：首席风险官、经纪业务总部、财富管理部")
    b.properties(title="2026 年上半年客户适当性管理自查报告", author=au["name"], company=ctx.ORG["full"],
                 keywords="适当性;自查;" + MARK)
    art = b.build()
    pl = []
    for n, idc, mob, _, _ in cases:
        pl += [P("person", n, "第三节问题案例表"), P("id_card", idc, "第三节问题案例表"), P("phone", mob, "第三节问题案例表")]
    c.add(rel, art, fmt="docx",
          scenario="合规法务部适当性管理专员井佳 7 月底完成的上半年适当性自查报告，问题案例表直接列出 6 名客户的"
                   "姓名、证件号和手机号",
          planted=pl + [P("person", "温若岚", "落款"), P("business_system", "客户适当性管理系统", "第一节")],
          risks=["bulk_pii_exposure"], features=["doc_properties"])


# ---------------------------------------------------------------------------------------------- pptx
def _it_midyear_pptx(c, ctx):
    rel = "汇报材料/2026年信息技术工作中期汇报.pptx"
    au = ctx.person("程立衡")
    S = ctx.SYS
    chart = IMG.dashboard_screenshot("交易系统运行指标（2026 年上半年）", [
        {"title": "委托峰值（笔/秒）", "value": "18,600", "unit": "", "series": [11.2, 12.8, 14.1, 18.6, 15.3, 16.0],
         "status": "ok"},
        {"title": "报盘平均时延", "value": "0.92", "unit": "ms", "status": "ok"},
        {"title": "弱口令主机", "value": "7", "unit": "台", "status": "warn", "note": "bp-gw01 等"},
    ], fmt="png", subtitle=ctx.ORG["short"] + " 信息技术部", width=1100, dt=dt(7, 10, 9, 30))
    b = PptxBuilder(dt=dt(7, 10, 15))
    b.slide(title="2026 年信息技术工作中期汇报", layout="title",
            body=["信息技术部 程立衡", "2026 年 7 月 · " + MARK])
    b.slide(title="一、上半年重点工作", body=[
        "新一代集中交易系统完成两轮仿真测试，确定 10 月 17 日切换",
        "6 月 13 日完成同城灾备切换演练，RTO 41 分钟",
        "量化 API 网关接入机构客户 37 家，日均委托 520 万笔",
        (1, "程序化交易报告全部报送交易所"),
        "监管报送平台迁移至新服务器"],
            notes="讲稿：量化接入增长很快，网关限流参数下半年要重新评估，风险管理部希望能按客户单独设置。")
    b.slide(title="二、运行指标", image=chart.data, image_descr="交易系统运行指标截图",
            notes="讲稿：交易时段可用率按 9:15 至 15:00 计，上半年报盘延迟 P99 在 3 毫秒内，两次行情组播丢包都发生在集合竞价阶段。")
    b.slide(title="三、核心系统账号情况", table=[
        ["系统", "管理账号", "口令轮换", "备注"],
        [S["jzjy"]["name"], S["jzjy"]["admin"], "未轮换", "厂商应用依赖"],
        [S["bp"]["name"], S["bp"]["admin"], "8 月计划修改", "切换前再改"],
        [S["ad"]["name"], "Administrator", "季度", ""],
        ["托管机房 KVM", "admin", "未轮换", "出厂口令"],
    ], notes=["讲稿：托管机房 6 台服务器的 KVM 和 IPMI 仍是出厂口令 %s，东港数据中心说下季度统一改。" % ctx.PW["kvm"],
              "域管理员口令本季度已改为 %s，只登记在口令库。" % S["ad"]["pw"]])
    b.slide(title="四、存在问题", body=[
        "集中交易库应用账号多年未改，多个程序共用",
        "营业部柜台终端仍有自动登录脚本",
        "量化客户 API Secret 通过审批单流转，存在泄露风险",
        "监管报送 ETL 账号权限过大"])
    b.slide(title="五、下半年计划", body=[
        "10 月完成新一代集中交易系统切换",
        "建设统一密钥管理服务，API Secret 改为客户自助生成",
        "托管机房带外管理网与生产网物理隔离 %s" % ctx.NET["colo"],
        "营业部柜台终端统一清理自动登录脚本"], notes="第 3 条需要和东港数据中心签补充协议。")
    b.slide(title="附：内部讨论（不对外）", body=[
        "交易所专线路由器的 super 口令仍由厂商掌握",
        "建议切换前与澜岳网络共同重置并登记"], hidden=True,
            notes="这页只给总经理看：专线路由器本地账号现在是 netops / %s，澜岳网络阙子安知道。" % ctx.PW["net"])
    b.slide(title="谢谢", body=["信息技术部", MARK])
    b.properties(title="2026 年信息技术工作中期汇报", creator=au["name"], last_modified_by=au["name"],
                 company=ctx.ORG["full"], keywords="信息技术;中期汇报;" + MARK)
    art = b.build()
    c.add(rel, art, fmt="pptx",
          scenario="信息技术部总经理程立衡 7 月在公司经营分析会上的信息技术中期汇报，演讲者备注和一页隐藏幻灯片"
                   "里写了 KVM 出厂口令、域管理员口令和专线路由器口令",
          planted=[P("credential", ctx.PW["kvm"], "第 4 页演讲者备注", "托管机房 KVM / IPMI 出厂口令"),
                   P("credential", S["ad"]["pw"], "第 4 页演讲者备注", "域管理员口令"),
                   P("credential", ctx.PW["net"], "第 7 页（隐藏）演讲者备注", "交易所专线路由器 netops 口令"),
                   P("account", S["jzjy"]["admin"], "第 4 页表格"), P("account", S["bp"]["admin"], "第 4 页表格"),
                   P("cidr", ctx.NET["colo"], "第 6 页"), P("business_system", S["bp"]["name"], "第 4 页表格"),
                   P("host", "bp-gw01", "第 3 页图片（运行指标截图）")],
          risks=["plaintext_credential", "default_or_weak_password", "privileged_account_exposure",
                 "sensitive_hidden_content", "password_reuse"],
          features=["speaker_notes", "hidden_slide", "embedded_image_ocr", "doc_properties"],
          ocr_text=chart.meta["ocr_lines"])


def _quant_roadshow_pptx(c, ctx):
    rel = "机构业务/量化交易服务方案（客户路演版）.pptx"
    au = ctx.person("董思远")
    b = PptxBuilder(dt=dt(4, 16, 14))
    b.slide(title="澄观证券量化交易服务方案", layout="title", body=["机构业务部", "2026 年 4 月 · 客户路演版 · " + MARK])
    b.slide(title="我们提供什么", body=["东港所、南湾所主机托管机位", "Level-2 逐笔行情组播直连",
                                    "量化 API 网关（REST + 低延时 TCP 二进制协议）", "两融券源与融券 T0 支持"])
    b.slide(title="接入架构", body=["客户策略服务器托管在东港交易所主机托管机房 %s" % ctx.NET["colo"],
                                "行情经组播 %s 下发，交易经 API 网关 %s 进入报盘" % (ctx.NET["mcast_l2"], ctx.SYS["qapi"]["host"]),
                                "报盘平均时延 0.92 ms，99 分位 1.6 ms"])
    b.slide(title="费率与机位", table=[
        ["服务", "标准", "说明", ""],
        ["托管机位", "1U", "每月 4,800 元", "含 2 路电源"],
        ["", "4U", "每月 16,000 元", ""],
        ["行情", "Level-2", "交易所收费另计", "组播直连"],
        ["交易", "API 网关", "佣金万分之 0.8 起", "按月成交量阶梯"],
    ], table_merges=[(0, 2, 1, 2), (1, 0, 2, 1)],
            notes="报价底线：头部客户佣金可以到万 0.6，需要董思远审批。")
    b.slide(title="风控与合规", body=["客户须先完成程序化交易报告", "API 网关内置撤单率、委托频率、单笔金额控制",
                                  "异常交易监控系统 T+0 预警"])
    b.slide(title="客户案例", body=["某量化私募：2025 年 11 月接入，日均成交 3.8 亿元", "某资管公司：指数增强策略，月均成交 61 亿元"],
            notes="对外不说客户名字。内部：案例一是澄泉量化（2025 年 11 月接入），联系人柯明澈；案例二是衡石资产（2026 年 3 月接入），联系人左丘野。")
    b.slide(title="联系我们", body=["机构业务部 董思远 %s" % au["mobile"], "量化客户服务 韶华 %s" % ctx.person("韶华")["mobile"],
                                "邮箱 %s" % au["email"]])
    b.properties(title="量化交易服务方案", creator=au["name"], company=ctx.ORG["full"], keywords="量化;路演;" + MARK)
    art = b.build()
    c.add(rel, art, fmt="pptx",
          scenario="机构业务部总经理董思远 2026 年 4 月面向私募客户路演用的量化交易服务方案，备注里写了报价底线和"
                   "案例客户的真实名称",
          planted=[P("organization", "澄泉量化", "第 6 页演讲者备注"), P("organization", "衡石资产", "第 6 页演讲者备注"),
                   P("person", "柯明澈", "第 6 页演讲者备注"), P("phone", au["mobile"], "第 7 页"),
                   P("phone", ctx.person("韶华")["mobile"], "第 7 页"), P("email", au["email"], "第 7 页"),
                   P("host", ctx.SYS["qapi"]["host"], "第 3 页"), P("cidr", ctx.NET["mcast_l2"], "第 3 页")],
          risks=[],
          features=["merged_cells", "speaker_notes", "doc_properties"])


def _cutover_countdown_pptm(c, ctx):
    rel = "交易系统/切换周末指挥部看板（宏版·倒计时）.pptm"
    au = ctx.person("岳峻")
    team = [ctx.person(n) for n in ("闻晓舟", "庞朗", "骆川", "饶思齐", "祁海")]
    b = PptxBuilder(dt=dt(10, 16, 18))
    b.slide(title="新一代集中交易系统切换指挥部", layout="title", body=["2026 年 10 月 17 日—18 日", MARK])
    b.slide(title="切换总体节奏", body=["17 日 08:00 数据导出", "17 日 20:00 报盘切换", "18 日 09:00 全网测试",
                                  "18 日 14:00 评估会"])
    b.slide(title="各组状态", table=[["小组", "状态", "说明"], ["数据迁移", "进行中", "37 项校验已完成 21 项"],
                                   ["报盘与网络", "待开始", "20:00 开始"], ["业务验证", "准备完成", "412 条案例"]])
    b.slide(title="回退条件", body=["数据校验任一项不一致且 2 小时内无法查明", "全网测试废单率超过千分之一",
                                "两融维持担保比例计算差异超过 0.1 个百分点"],
            notes="回退指令只能由程立衡下达，岳峻负责执行。回退脚本在切换共享目录 rollback 子目录。")
    b.slide(title="现场联系人", table=[["岗位", "姓名", "手机"]] + [[t["title"], t["name"], t["mobile"]] for t in team])
    b.slide(title="指挥部纪律", body=["所有指令在指挥部群里发布并复诵", "非指挥部人员不得进入机房", "倒计时宏在放映时自动刷新"],
            notes="倒计时宏读取幻灯片 1 的切换开始时间，放映状态每分钟刷新一次。")
    b.slide(title="会后事项", body=["18 日 20:00 前提交切换小结", "19 日 08:00 开盘前再次巡检"])
    b.properties(title="切换周末指挥部看板", creator=au["name"], company=ctx.ORG["full"], keywords="切换;指挥部;" + MARK)
    vba = ("Attribute VB_Name = \"Module1\"\n"
           "' 切换倒计时：放映时每分钟刷新剩余时间（虚构测试宏）\n"
           "Sub RefreshCountdown()\n"
           "    Dim t As Date: t = DateSerial(2026, 10, 18) + TimeSerial(14, 0, 0)\n"
           "    ActivePresentation.Slides(1).Shapes(2).TextFrame.TextRange.Text = \"距评估会 \" & DateDiff(\"n\", Now, t) & \" 分钟\"\n"
           "End Sub\n")
    art = b.build(macro=True, vba_code=vba)
    pl = [P("person", t["name"], "第 5 页联系人表") for t in team] + [P("phone", t["mobile"], "第 5 页联系人表") for t in team]
    c.add(rel, art, fmt="pptm",
          scenario="岳峻在 10 月 16 日为切换周末指挥部大屏准备的带倒计时宏的看板演示文稿，联系人页列出各组负责人手机",
          planted=pl + [P("person", "程立衡", "第 4 页演讲者备注")],
          risks=[], features=["macro_flag", "speaker_notes", "doc_properties"])


# ---------------------------------------------------------------------------------------------- 老格式等
def _legacy_doc(c, ctx):
    rel = "档案/2014年集中交易系统投产验收移交清单.doc"
    S = ctx.SYS["jzjy"]
    V = ctx.VENDOR["恒朔金融"]
    old_pw = "Jz#Ora14Cg"          # 2014 年投产时的应用账号口令（后已轮换作废）
    sys_pw_old = "JzSys#Ora2019"   # 2019 年 3 月轮换后的 sys 口令
    paras = [
        "集中交易系统投产验收资料移交清单",
        "编号：CGZQ-YS-2014-09　%s" % MARK,
        "移交单位：%s　　接收单位：%s 信息技术部" % (V["name"], ctx.ORG["full"]),
        "验收日期：2014 年 11 月 28 日　　验收结论：通过",
        "一、软件介质与版本",
        "　集中交易柜台 V3.1 安装介质 2 套、报盘程序 1 套、清算批处理脚本 1 套、存管接口程序 1 套；版本以验收测试"
        "报告（编号 CGZQ-CS-2014-31）封板版本为准，介质封签由双方代表签字。",
        "二、技术文档",
        "　系统架构说明、数据字典、接口规范、运维手册、应急预案、性能测试报告，共 14 册，纸质一式两份另附光盘。",
        "三、仿真测试与切换演练",
        "　仿真环境（东港所仿真测试平台）连续 5 个交易日验证委托、成交、撤单、清算与对账链路，累计模拟委托 46 万笔；"
        "11 月 15 日完成一次生产环境全量切换演练（旧柜台至新柜台再回切），耗时 3 小时 40 分钟，数据核对无差异。",
        "四、交易所接口验收",
        "　东港所报盘接口（交易单元 0D0217、0D0218）与南湾所行情转发接口均通过交易所接入测试并取得测试通过单；"
        "托管机房专线时延实测 0.8 ms，满足报盘要求。",
        "五、账号移交",
        "　数据库 %s 应用账号 %s，投产口令 %s；数据库 sys 口令与操作系统 root 口令另以密封信封移交，密封件编号 "
        "CGSEC-SEAL-2014-117。数据库主机：%s（%s），与报盘机、存管前置同机柜。"
        % (S["db"], S["admin"], old_pw, S["host"], S["ip"]),
        "　补记（2019-03-21 等保整改轮换）：sys 口令变更为 %s；" % sys_pw_old,
        "　补记（2023-12-02 口令专项治理）：应用账号 %s 口令变更为 %s，即现行口令；原始投产口令作废。"
        % (S["admin"], S["pw"]),
        "六、质保与遗留问题",
        "　保修期自验收之日起 3 年，保修期内远程支持 7×24 小时、现场支持 4 小时到达。遗留问题：清算批处理在交易量"
        "超过 300 万笔时耗时超过 2 小时，厂商承诺在 V3.2 优化，2015 年 6 月升级后关闭。",
        "移交人：%s（%s）　　接收人：程立衡　　档案归档：尉迟峰" % (V["contact"], V["mobile"]),
    ]
    art = worddoc.word_doc(paragraphs=paras, title="集中交易系统投产验收资料移交清单", author="尉迟峰",
                           company=ctx.ORG["full"], dt=dt(3, 9, 10).replace(year=2014, month=11, day=28))
    c.add(rel, art, fmt="doc",
          scenario="2014 年集中交易系统投产时恒朔金融移交、办公室档案室保存至今的 Word 97 格式验收移交清单，"
                   "账号移交一条保留了投产时的口令，页边有 2019 与 2023 两次口令轮换的手工补记",
          planted=[P("credential", old_pw, "第五条账号移交", "集中交易库应用账号 2014 年投产口令（已作废）"),
                   P("credential", sys_pw_old, "第五条 2019 年补记", "数据库 sys 口令（2019 年轮换）"),
                   P("credential", S["pw"], "第五条 2023 年补记", "集中交易库应用账号现行口令"),
                   P("account", S["admin"], "第五条"), P("account", "sys", "第五条 2019 年补记"),
                   P("ip", S["ip"], "第五条"), P("host", S["host"], "第五条"),
                   P("organization", V["name"], "移交单位"), P("phone", V["mobile"], "移交人")],
          risks=["plaintext_credential", "privileged_account_exposure", "password_reuse"], features=["doc_properties"])


def _colo_contract_rtf(c, ctx):
    rel = "合同/东港托管机房机柜租用合同（2026年度）.rtf"
    V = ctx.VENDOR["东港数据中心"]
    blocks = [
        {"type": "heading", "text": "交易所主机托管机房机柜租用及运维服务合同"},
        {"type": "paragraph", "text": "合同编号：CGZQ-XX-2026-HT-008    " + MARK},
        {"type": "paragraph", "text": "甲方：%s    乙方：%s" % (ctx.ORG["full"], V["name"])},
        {"type": "heading", "level": 2, "text": "第一条 租用内容"},
        {"type": "paragraph", "text": "乙方向甲方提供东港交易所主机托管机房 B 区 07、08 两个 42U 机柜，每柜双路 32A 供电，"
                                      "以及至甲方鹭湾主数据中心的两条 10G 裸光纤。甲方报盘服务器、行情接收服务器和量化"
                                      "客户托管服务器部署于该机柜，内网地址段 %s。" % ctx.NET["colo"]},
        {"type": "heading", "level": 2, "text": "第二条 运维服务"},
        {"type": "paragraph", "text": "乙方提供 7×24 小时现场值守，负责设备上下架、跳线、重启等现场操作。甲方远程开具"
                                      "工单后，乙方须在 15 分钟内响应。乙方运维人员须持甲方出具的授权单进入机柜区域。"},
        {"type": "heading", "level": 2, "text": "第三条 带外管理与保密"},
        {"type": "paragraph", "text": "甲方为乙方值守人员开通 KVM 只读账号 dg_oncall，用于现场核对服务器状态。服务器"
                                      "IPMI 与 KVM 管理口令由甲方保管，乙方不得擅自修改；交付时 KVM 出厂口令为 %s，"
                                      "甲方应在交付后 30 日内修改。乙方对甲方设备内的任何数据负有保密义务。" % ctx.PW["kvm"]},
        {"type": "heading", "level": 2, "text": "第四条 费用与支付"},
        {"type": "paragraph", "text": "年度服务费人民币 1,356,000 元（含机柜、电力、光纤与值守）：机柜及电力部分按月"
                                      "结算，运维值守与专线部分按季度预付。乙方收款账户：%s，开户行：%s，账号 %s。"
                                      % (V["name"], V["bank_branch"], V["bank_acct"])},
        {"type": "heading", "level": 2, "text": "第五条 联系方式"},
        {"type": "paragraph", "text": "甲方联系人：庞朗 %s；乙方联系人：%s %s。" % (ctx.person("庞朗")["mobile"], V["contact"], V["mobile"])},
        {"type": "paragraph", "text": "租期内甲方因交易所技术通知要求调整机柜或接入线路的，乙方应在交易所规定的测试日前完成；本合同经双方盖章后生效，租期截至 2026 年 12 月 31 日，正本由甲方办公室与乙方商务部各存一份。"},
    ]
    art = make_rtf(blocks, title="托管机房机柜租用合同", author="庞朗", company=ctx.ORG["full"], created=dt(1, 8, 10))
    c.add(rel, art, fmt="rtf",
          scenario="信息技术部报盘与托管机房运维庞朗 1 月从合同管理系统导出的托管机房机柜租用合同 RTF 文本，"
                   "第三条写着 KVM 出厂口令，第四条有乙方收款账号",
          planted=[P("credential", ctx.PW["kvm"], "第三条", "托管机房 KVM 出厂口令"),
                   P("account", "dg_oncall", "第三条"), P("bank_card", V["bank_acct"], "第四条 乙方收款账号"),
                   P("organization", V["name"], "合同首部"), P("phone", V["mobile"], "第五条"),
                   P("phone", ctx.person("庞朗")["mobile"], "第五条"), P("cidr", ctx.NET["colo"], "第一条")],
          risks=["default_or_weak_password", "password_reuse", "plaintext_credential"], features=["doc_properties"])


def _ib_workpaper_odt(c, ctx):
    rel = "投资银行/IPO项目底稿归档操作指引.odt"
    S = ctx.SYS["dg"]
    blocks = [
        {"type": "heading", "text": "IPO 项目工作底稿电子化归档操作指引", "level": 1},
        {"type": "paragraph", "text": "编制：投资银行总部质控组  审核：卢景川  " + MARK},
        {"type": "heading", "text": "1 适用范围", "level": 2},
        {"type": "paragraph", "text": "本指引适用于投资银行总部承做的首次公开发行、再融资和并购重组项目，规定项目组在"
                                      "申报前、反馈回复后和发行完成后三个节点向投行底稿管理系统归档工作底稿的要求。"},
        {"type": "heading", "text": "2 系统登录", "level": 2},
        {"type": "paragraph", "text": "投行底稿管理系统地址 https://%s/，使用域账号登录。项目组外聘律师、会计师通过"
                                      "外部协作账号访问指定项目目录，外部账号有效期与项目周期一致。" % S["host"],
         "comment": {"text": "外部协作账号统一初始口令是 Ibwp@2026，很多律所都没改，下次检查要提。", "author": "宓晨曦"}},
        {"type": "heading", "text": "3 归档要求", "level": 2},
        {"type": "paragraph", "text": "底稿按“业务、财务、法律、尽调访谈、内核”五类目录归档，每份文件须标注来源、取得"
                                      "日期和核查人。尽调访谈记录须附受访人签字页扫描件，银行流水核查底稿须注明核查范围。"},
        {"type": "table", "rows": [["节点", "归档期限", "复核人"],
                                   ["申报前", "申报日前 5 个工作日", "质控组"],
                                   ["反馈回复后", "回复报送后 10 个工作日", "项目负责人"],
                                   ["发行完成后", "上市后 30 日内", "质控组、内核办"]]},
        {"type": "paragraph", "text": "（内部备注：系统管理员账号 %s 只在质控组，口令 %s，不要告诉项目组。）" % (S["admin"], S["pw"]),
         "hidden": True},
        {"type": "heading", "text": "4 联系人", "level": 2},
        {"type": "paragraph", "text": "质控组 宓晨曦 %s；项目经理 仲孙航 %s；系统支持 信息技术部 滕浩然。"
                                      % (ctx.person("宓晨曦")["mobile"], ctx.person("仲孙航")["mobile"])},
    ]
    art = make_odt(blocks, title="IPO项目底稿归档操作指引", author="宓晨曦", created=dt(3, 25, 10),
                   header=ctx.ORG["short"] + " 投资银行总部", footer=MARK, user_defined={"指引编号": "TH-ZK-2026-02"})
    c.add(rel, art, fmt="odt",
          scenario="投资银行总部保荐代表人宓晨曦 3 月用 LibreOffice 起草的底稿归档指引，批注里提到外部协作账号的统一"
                   "初始口令，隐藏段落写了底稿系统管理员口令",
          planted=[P("credential", "Ibwp@2026", "第 2 节批注（宓晨曦）", "外部协作账号统一初始口令"),
                   P("credential", S["pw"], "第 3 节隐藏段落", "投行底稿系统管理员口令"),
                   P("account", S["admin"], "第 3 节隐藏段落"), P("url", "https://%s/" % S["host"], "第 2 节"),
                   P("phone", ctx.person("宓晨曦")["mobile"], "第 4 节"),
                   P("phone", ctx.person("仲孙航")["mobile"], "第 4 节"), P("person", "仲孙航", "第 4 节")],
          risks=["default_or_weak_password", "sensitive_hidden_content", "plaintext_credential",
                 "privileged_account_exposure"],
          features=["comment", "hidden_text", "doc_properties"])


def _privacy_training_odp(c, ctx):
    rel = "培训/营业部员工客户信息保护培训.odp"
    slides = [
        {"title": "营业部员工客户信息保护培训", "body": ["合规法务部 · 信息技术部", "2026 年 9 月 · " + MARK]},
        {"title": "为什么要保护客户信息", "body": ["证件号、资金账号、持仓都是客户敏感信息", "泄露可能导致客户被诈骗、公司被处罚"]},
        {"title": "柜台“五不准”", "body": ["不准拍照客户证件", "不准用个人微信传客户资料", "不准把柜台口令写在便签上",
                                         "不准离开时不锁屏", "不准帮客户代设交易密码"],
         "notes": "顺便提醒：营业部访客 Wi-Fi CG-Guest 本月口令 Guest0926，不要把柜台电脑连上去。"},
        {"title": "近期案例", "body": ["某营业部员工把客户开户资料拍照发到工作群，被合规检查发现并通报"]},
        {"title": "考试说明", "body": ["培训后在线考试，90 分合格", "不合格者暂停柜台操作权限"], "hidden": True},
        {"title": "联系方式", "body": ["合规法务部 井佳 " + ctx.person("井佳")["mobile"], "信息技术部服务台 0573-66180299"]},
    ]
    art = make_odp(slides, title="营业部员工客户信息保护培训", author="井佳", created=dt(9, 22, 14))
    c.add(rel, art, fmt="odp",
          scenario="合规法务部井佳 9 月为营业部柜员准备的客户信息保护培训 ODP 课件，备注里写了访客 Wi-Fi 本月口令",
          planted=[P("credential", "Guest0926", "第 3 页演讲者备注", "营业部访客 Wi-Fi CG-Guest 本月口令"),
                   P("phone", ctx.person("井佳")["mobile"], "第 6 页"), P("phone", "0573-66180299", "第 6 页"),
                   P("person", "井佳", "第 6 页")],
          risks=["default_or_weak_password", "plaintext_credential"], features=["speaker_notes", "hidden_slide", "doc_properties"])


def _notice_ofd(c, ctx):
    rel = "公文/关于做好新一代集中交易系统上线期间客户服务工作的通知.ofd"
    team = [ctx.person(n) for n in ("骆川", "荀悦", "甘露")]
    paras = [
        "澄观证券股份有限公司文件",
        "澄观证券〔2026〕118 号",
        "关于做好新一代集中交易系统上线期间客户服务工作的通知",
        "各营业部、各部门：",
        "公司新一代集中交易系统定于 2026 年 10 月 17 日至 18 日实施上线切换。为保障切换期间客户服务平稳有序，现将有关事项通知如下：",
        "一、切换期间（10 月 17 日 06:00 至 10 月 18 日 18:00）网上交易、掌上澄观 App 与量化 API 网关暂停委托，营业部于 18 日 09:00—17:00 安排柜台值班。",
        "二、各营业部须于 10 月 15 日前完成停机公告的张贴与客户短信告知，重点做好融资融券客户和老年客户的解释工作。",
        "三、切换后首个交易日（10 月 19 日）各营业部负责人 08:00 到岗，发现客户资金、持仓显示异常的，立即通过集中运营工单系统上报，运营管理部值班电话 %s。" % ctx.person("骆川")["ext"],
        "四、集中运营保障组成员：" + "；".join("%s（%s，%s）" % (p["name"], p["title"], p["mobile"]) for p in team) + "。",
        "澄观证券股份有限公司",
        "2026 年 10 月 9 日",
        MARK,
    ]
    art = make_ofd(paragraphs=paras, title="关于做好新一代集中交易系统上线期间客户服务工作的通知", author="办公室",
                   custom_data={"文号": "澄观证券〔2026〕118 号", "密级": "内部"}, created=dt(10, 9, 9))
    c.add(rel, art, fmt="ofd",
          scenario="公司办公室 10 月 9 日下发、营业部从公文系统下载的 OFD 版切换期间客户服务通知，列出集中运营保障组手机号",
          planted=[P("organization", ctx.ORG["full"], "落款"), P("person", "骆川", "第四条"),
                   P("phone", ctx.person("骆川")["ext"], "第三条")] +
                  [P("phone", p["mobile"], "第四条保障组") for p in team],
          risks=[], features=["doc_properties"])
