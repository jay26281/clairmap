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

from ._util import MARK, P, SOLV_DOCX, SOLV_DOCX_PW, dt

# 同城灾备切换演练预案联系人（角色, 画像中的员工）
DR_CONTACTS = [
    ("演练总指挥", "宋景川"), ("副总指挥（信息技术部）", "程立航"), ("数据库切换", "秦朗"),
    ("核心应用与批处理", "夏婉清"), ("网络切换", "戚文博"), ("影像与存储", "万子豪"), ("银保通前置", "蓝天佑"),
    ("承保与保全业务验证", "苗婧"), ("新契约业务验证", "温雅"), ("理赔受理验证", "甘小雨"), ("坐席区终端保障", "杭晓蕾"),
]


def build(c, ctx):
    _security_check(c, ctx)
    _batch_handover(c, ctx)
    _bank_access_docm(c, ctx)
    _solvency_plan_encrypted(c, ctx)
    _medical_interface(c, ctx)
    _uw_rules(c, ctx)
    _it_summary_pptx(c, ctx)
    _tsr_qc_pptx(c, ctx)
    _agency_kickoff_pptm(c, ctx)
    _legacy_doc(c, ctx)
    _sms_contract_rtf(c, ctx)
    _dr_drill_odt(c, ctx)
    _training_odp(c, ctx)
    _aml_notice_ofd(c, ctx)


# ---------------------------------------------------------------------------------------------- docx
def _security_check(c, ctx):
    rel = "信息技术部/2026年度信息安全检查方案与整改报告.docx"
    S, N, DV = ctx.SYS, ctx.NET, ctx.DEVICES
    au, rv = ctx.person("晏子健"), ctx.person("宋景川")
    dba = ctx.person("秦朗")
    sys_pw = ctx.PW["sys"]
    b = Dx.DocxBuilder(author=au["name"], dt=dt(9, 8, 10))
    b.title("%s 2026 年度信息安全检查方案与整改报告" % ctx.ORG["short"])
    b.subtitle("合规与风控部 · 信息技术部 联合编制 · " + MARK)
    b.heading("一、检查依据与范围", 1)
    b.paragraph("根据保险业信息系统安全管理的监管要求、公司《信息安全管理办法（2024 年修订）》以及董事会风险管理委员会对 "
                "2026 年度信息科技风险评估的工作部署，合规与风控部会同信息技术部于 2026 年 9 月 7 日至 9 月 25 日开展年度"
                "信息安全检查。检查覆盖总公司数据中心全部生产系统、江州分公司及下辖 6 家中心支公司的办公网络，以及核心外包"
                "单位云帆信科的驻场运维环境。与往年相比，今年重点增加了医疗理赔直连前置、银保通新接入银行和电销外呼平台"
                "三项新业务的边界检查，并首次把客户投保资料的导出与外发纳入检查范围。", indent_first_chars=2)
    b.paragraph("检查采用文档审阅、配置核查、漏洞扫描与人员访谈相结合的方式。扫描时间安排在每日 19:00 至 23:00，避开"
                "核心业务系统日终批处理（23:30 开始）与银保通对账窗口（次日 06:00 前）。所有扫描任务事先在堡垒机登记，"
                "扫描源地址固定为 10.41.50.35，扫描结果仅保存在合规与风控部的加密存储中。", indent_first_chars=2)
    b.heading("二、系统分级与网络分区", 1)
    b.paragraph("数据中心按业务属性划分为核心业务区（%s）、渠道应用区（%s）、外联前置区（%s）、数据区（%s）和运维管理区"
                "（%s）。外联前置区是唯一允许与合作银行、医院和监管机构建立专线连接的区域，专线经外联路由器 %s 接入，"
                "银行侧对端地址段为 %s。" % (N["core"], N["app"], N["fep"], N["data"], N["mgmt"], DV["ext_rtr"]["name"],
                                       N["bank_line"]), indent_first_chars=2)
    b.table([
        ["区域", "系统", "定级", "检查结果", "", ""],
        ["", "", "", "高风险", "中风险", "低风险"],
        ["核心业务区", S["core"]["name"], "三级", "2", "4", "6"],
        ["", S["image"]["name"], "三级", "1", "3", "2"],
        ["渠道应用区", S["agent"]["name"], "三级", "1", "2", "5"],
        ["", S["tsr"]["name"], "二级", "0", "3", "4"],
        ["", S["sms"]["name"], "二级", "1", "1", "2"],
        ["外联前置区", S["bank"]["name"], "三级", "1", "2", "1"],
        ["", S["med"]["name"], "三级", "1", "2", "3"],
        ["数据区", S["dmp"]["name"], "二级", "0", "2", "6"],
    ], merges=[(0, 0, 1, 0), (0, 1, 1, 1), (0, 2, 1, 2), (0, 3, 0, 5), (2, 0, 3, 0), (4, 0, 6, 0), (7, 0, 8, 0)],
        col_widths_cm=[2.6, 5.6, 1.6, 1.8, 1.8, 1.8])
    b.paragraph("全年共识别高风险问题 7 项、中风险 19 项、低风险 29 项（上表按系统归并统计）。高风险问题集中在三类：一是数据库与应用的"
                "高权限账号口令长期不变且多处共用；二是客户投保资料以 Excel 形式在部门之间流转，导出审批流于形式；三是外包与合作方"
                "远程接入账号未做到一人一号。", indent_first_chars=2)
    b.heading("三、主要检查发现", 1)
    b.paragraph([
        "（1）核心业务系统数据库 HYCORE 原部署在 %s（%s），7 月 18 日保全模块升级当晚按计划切换到 %s，当前主库地址 "
        % (S["core"]["db_old_host"], S["core"]["db_old_ip"], S["core"]["db_host"]),
        Dx.Del(S["core"]["db_old_ip"], author=rv["name"], dt=dt(9, 12, 16)),
        Dx.Ins(S["core"]["db_ip"], author=rv["name"], dt=dt(9, 12, 16)),
        "（旧库只读保留到 9 月底）。检查发现核心应用账号 %s 同时被批处理、影像系统、数据中台抽数作业三处使用，任何一处配置泄露都会影响全部"
        "保单数据。" % S["core"]["admin"],
    ], indent_first_chars=2)
    b.paragraph([
        "（2）数据库超级用户 SYS 的口令由信息技术部数据库组保管，",
        Dx.Comment(Dx.Run("驻场外包人员需要时由数据库管理员现场输入"),
                   "核实了一下，SYS 口令还是 2018 年上线时的 %s，云帆的柯明远也知道。检查期间先不改，等 10 月日终批处理"
                   "窗口一起换。—— 秦朗" % sys_pw, author=dba["name"], initials="QL", dt=dt(9, 10, 10, 25)),
        "，但检查组在访谈中发现外包驻场人员实际掌握该口令，且近一年内有 11 次直接以 SYS 登录的审计记录。",
    ], indent_first_chars=2)
    b.paragraph("（3）客户投保资料导出：运营中心每月从核心系统导出新契约保单清单，包含投保人和被保险人的姓名、身份证号、"
                "银行卡号与手机号，导出后通过邮件发送给个险事业部和银保部做回访与佣金核对。抽查 9 月导出文件发现，文件"
                "未加密，部分敏感列只是被隐藏而不是删除。", indent_first_chars=2)
    b.paragraph("（4）医疗理赔直连前置 %s：接口账号 %s 同时用作前置连接 meddb 的数据库账号；6 月上线前虽已更换口令，但医院侧"
                "集成平台仍保留联调期旧口令的配置，8 月认证日志里有 63 次用旧口令认证失败的记录，信息技术部没有跟踪处理。"
                "短信平台管理后台对互联网开放，且管理员账号未启用双因素认证。" % (S["med"]["host"], S["med"]["admin"]),
                indent_first_chars=2)
    b.paragraph("（5）外包与合作方远程接入：云帆信科驻场 9 人共用 2 个 VPN 账号，博衍医疗的远程维护账号在合同到期后"
                "仍处于启用状态；坐席终端统一初始口令在首次登录后不强制修改。", indent_first_chars=2)
    b.heading("四、整改计划", 1)
    b.table([["编号", "问题", "责任部门", "完成时限"],
             ["H-01", "核心库高权限账号口令轮换、按用途拆分应用账号", "信息技术部", "2026-10-31"],
             ["H-02", "SYS 账号收回，外包人员改用堡垒机代填", "信息技术部", "2026-10-15"],
             ["H-03", "投保资料导出走数据脱敏与审批流程", "运营中心", "2026-11-30"],
             ["H-04", "医疗直连接口账号与 meddb 数据库账号分离，督促医院侧清除联调期旧口令配置", "理赔部、信息技术部", "2026-10-20"],
             ["H-05", "短信平台管理后台收回到内网并启用双因素", "信息技术部", "2026-10-31"],
             ["H-06", "外包 VPN 一人一号，到期自动停用", "信息技术部", "2026-10-15"]],
            col_widths_cm=[1.6, 8.4, 3.2, 2.6])
    b.paragraph("整改完成情况由合规与风控部在每月风险管理例会上通报，逾期未整改的事项报公司风险管理委员会。整改中涉及"
                "外包合同条款调整的，由信息技术部牵头与云帆信科、博衍医疗协商补充协议。", indent_first_chars=2)
    b.heading("五、资料存放", 1)
    b.paragraph("检查底稿、扫描报告与访谈记录统一存放在合规与风控部共享目录，访问需要域账号并经部门负责人审批。",
                indent_first_chars=2)
    b.hyperlink("2026 年信息安全检查底稿", "file:///\\\\fs01.corp.hengyue-life.example\\合规与风控部\\信息安全检查\\2026\\",
                prefix="共享目录：")
    b.hyperlink("整改跟踪看板", "https://wiki.hengyue-life.example/infosec/2026-remediation?view=board", prefix="整改跟踪：")
    b.header("%s 内部资料 %s" % (ctx.ORG["short"], MARK))
    b.footer(MARK, page_number=True)
    b.properties(title="2026年度信息安全检查方案与整改报告", subject="信息安全检查", author=au["name"],
                 last_modified_by=rv["name"], company=ctx.ORG["full"], manager=rv["name"],
                 keywords="信息安全检查;整改;" + MARK, description="征求意见稿，送风险管理委员会前请勿外传",
                 category="检查报告", revision=5, custom={"密级": "内部", "文件编号": "HYRS-HG-2026-019"})
    b.attached_template("https://templates.hengyue-life.example/office/hy-report-2026.dotx")
    art = b.build()
    c.add(rel, art, fmt="docx",
          scenario="合规与风控部信息安全合规专员晏子健 2026 年 9 月牵头编写、信息技术部部长宋景川修订的年度信息安全检查报告，"
                   "数据库管理员秦朗在批注里写出了核心库 SYS 口令",
          planted=[P("credential", sys_pw, "批注（秦朗，9 月 10 日）", "核心库 HYCORE 的 SYS 口令"),
                   P("account", "SYS", "第三节（2）正文与批注", "数据库超级用户"),
                   P("account", S["core"]["admin"], "第三节（1）"),
                   P("ip", S["core"]["db_ip"], "第三节（1）插入修订（切换后的主库地址）"),
                   P("ip", S["core"]["db_old_ip"], "第三节（1）删除修订（切换前的旧库地址）"),
                   P("host", S["core"]["db_old_host"], "第三节（1）"), P("host", S["core"]["db_host"], "第三节（1）"),
                   P("ip", "10.41.50.35", "第一节扫描源地址"),
                   P("cidr", N["core"], "第二节正文"), P("cidr", N["fep"], "第二节正文"),
                   P("cidr", N["bank_line"], "第二节正文"),
                   P("host", S["med"]["host"], "第三节（4）"), P("host", DV["ext_rtr"]["name"], "第二节正文"),
                   P("business_system", S["core"]["name"], "第二节表格"),
                   P("business_system", S["med"]["name"], "第二节表格"),
                   P("person", "秦朗", "批注作者"),
                   P("url", "https://templates.hengyue-life.example/office/hy-report-2026.dotx", "settings.xml 远程模板"),
                   P("url", "https://wiki.hengyue-life.example/infosec/2026-remediation?view=board", "超链接"),
                   P("organization", ctx.ORG["full"], "文档属性 Company"),
                   P("person", rv["name"], "文档属性 Manager / LastModifiedBy")],
          risks=["sensitive_hidden_content", "external_reference_honeytoken", "plaintext_credential",
                 "privileged_account_exposure"],
          features=["comment", "revision", "merged_cells", "doc_properties", "external_template", "unc_path",
                    "multi_row_header"])


def _terminal_batch(ctx):
    S = ctx.SYS["core"]
    return IMG.terminal_screenshot([
        ("[core_app@hy-core-batch01 ~]$", "crontab -l | grep -v '^#'",
         ["30 23 * * * /opt/hycore/batch/bin/eod_run.sh >> /var/log/hycore/eod.log 2>&1",
          "15 02 * * * /opt/hycore/batch/bin/renewal_deduct.sh LCB JZRCB",
          "40 05 * * 1-5 /opt/hycore/batch/bin/pos_reconcile.sh"]),
        ("[core_app@hy-core-batch01 ~]$", "id", ["uid=1501(core_app) gid=1501(hycore) groups=1501(hycore),10(wheel)"]),
        ("[core_app@hy-core-batch01 ~]$", "tnsping HYCORE | tail -1", ["OK (10 msec)  %s:1521" % S["db_ip"]]),
    ], title="core_app@hy-core-batch01: ~", fmt="png", theme="linux", width=980, min_rows=13)


def _batch_handover(c, ctx):
    rel = "运营中心/核心系统保全批处理运维交接说明（夏婉清→万子豪）.docx"
    S = ctx.SYS["core"]
    a, bp = ctx.person("夏婉清"), ctx.person("万子豪")
    shot = _terminal_batch(ctx)
    b = Dx.DocxBuilder(author=a["name"], dt=dt(7, 20, 17))
    b.title("核心业务系统保全与续期批处理运维交接说明")
    b.subtitle("信息技术部 · 交接人 %s · 接收人 %s · %s" % (a["name"], bp["name"], MARK))
    b.heading("1. 交接背景", 1)
    b.paragraph("7 月 18 日核心业务系统保全模块完成升级后，本人转岗负责医疗理赔直连前置的上线保障，保全与续期批处理的"
                "日常运维移交给万子豪。批处理涉及保全变更生效、续期保费扣款、保单状态迁移与日终账务四类作业，每晚运行，"
                "直接影响第二天柜面与银保渠道的保单查询结果。交接期间（7 月 20 日至 8 月 7 日）由本人陪同值守两周，"
                "运营中心保全主管苗婧作为业务侧确认人。", indent_first_chars=2)
    b.heading("2. 服务器与作业", 1)
    b.table([
        ["项目", "内容", "说明"],
        ["批处理服务器", "hy-core-batch01 / 10.41.10.15", "Linux，作业以 core_app 身份运行"],
        ["核心数据库", "HYCORE / %s:1521" % S["db_ip"], "Oracle 19c，7 月 18 日晚由原备库 %s 切换而来的新主库" % S["db_host"]],
        ["日终作业", "eod_run.sh（23:30）", "保全生效、保单状态迁移、日终记账"],
        ["续期扣款", "renewal_deduct.sh（02:15）", "生成澜川银行、江州农商银行扣款文件并经银保通前置送出"],
        ["保全对账", "pos_reconcile.sh（工作日 05:40）", "与柜面受理流水核对，差异发运营中心邮箱"],
        ["厂家支持", "%s %s" % (ctx.VENDOR["云帆信科"]["short"], ctx.VENDOR["云帆信科"]["contact"]),
         "电话 " + ctx.VENDOR["云帆信科"]["mobile"]],
    ], col_widths_cm=[2.8, 5.6, 6.6])
    b.heading("3. 账号情况", 1)
    b.paragraph(["批处理与核心应用共用数据库账号 %s，口令保存在批处理服务器 /opt/hycore/batch/conf/db.properties 中，"
                 "由云帆信科在上线时配置。" % S["admin"],
                 Dx.Run("当前口令：%s（影像系统、数据中台抽数也在用这个口令，改之前要通知三方同时改）" % S["pw"], hidden=True),
                 "口令已当面告知接收人，不在本文件中书写。"], indent_first_chars=2)
    b.paragraph("续期扣款文件发往银行前需要用银保通前置的 SFTP 账号上传，该账号由银保部蓝天佑维护，接收人第一次操作前"
                "先跟蓝天佑确认目录权限。批处理服务器的 root 口令不在信息技术部运维组，确需提权时走堡垒机工单。",
                indent_first_chars=2)
    b.heading("4. 日常检查要点", 1)
    b.numbered(["每日 08:30 查看 /var/log/hycore/eod.log 末尾是否有“EOD FINISHED”，截图如下。",
                "每日 09:00 前核对续期扣款回盘：澜川银行回盘文件以 LCB_RET 开头，江州农商银行以 JZRCB_RET 开头，"
                "回盘失败笔数超过 20 笔时通知运营中心苗婧。",
                "每周一检查批处理服务器 /data 分区，剩余低于 25% 时通知数据库管理员秦朗归档扣款明细。",
                "保全对账差异邮件出现“退保金额不一致”时，当天必须查明原因，不能顺延。"])
    b.image(shot.data, width_cm=14, descr="批处理服务器命令行截图", caption="图 1 批处理计划任务与数据库连通性")
    b.heading("5. 升级后的遗留问题", 1)
    b.bullets(["保全模块升级后，“减额交清”变更在日终批处理中偶尔重复生成批单，云帆信科已提交补丁，计划 8 月 6 日上线。",
               "续期扣款失败原因码 E31（账户余额不足）与 E37（账户已销户）在回盘文件中被合并，影响后续催收，已提需求。",
               "切换前的旧核心库 %s（%s）仍保留只读，供数据中台补抽 6 月以前数据，预计 9 月底下线。"
               % (S["db_old_ip"], S["db_old_host"])])
    b.heading("6. 异常处置", 1)
    b.paragraph("日终作业异常中断时，先查看 eod.log 中最后一个完成的步骤号，再按作业手册从下一步重跑，不得整体重跑，"
                "否则会造成保全批单重复生效。续期扣款文件生成失败时，当日 05:00 前必须通知银保部，由银保部与银行协商"
                "延后接收；超过 06:00 未送出的，扣款顺延一天并由运营中心对客户发送短信说明。", indent_first_chars=2)
    b.paragraph("任何情况下不得为排查问题直接在生产库上执行 UPDATE 或 DELETE 语句。确需数据修正的，必须由运营中心"
                "提交数据修正申请，经信息技术部负责人审批后，由数据库管理员在双人复核下执行，并保留执行前后的数据快照。",
                indent_first_chars=2)
    b.paragraph("交接人：%s（工号 %s，手机 %s）    接收人：%s（工号 %s，手机 %s）    业务确认：苗婧"
                % (a["name"], a["emp_id"], a["mobile"], bp["name"], bp["emp_id"], bp["mobile"]))
    b.header("信息技术部内部交接资料 " + MARK)
    b.footer(MARK, page_number=True)
    b.properties(title="核心系统保全批处理运维交接说明", author=a["name"], last_modified_by=a["name"],
                 company=ctx.ORG["full"], keywords="保全;续期;批处理;交接;" + MARK)
    art = b.build()
    c.add(rel, art, fmt="docx",
          scenario="信息技术部核心系统运维工程师夏婉清 2026 年 7 月保全模块升级后转岗前写给万子豪的批处理交接说明，"
                   "核心库口令写成了隐藏文字，正文贴了一张批处理服务器命令行截图",
          planted=[P("credential", S["pw"], "第 3 节隐藏文字", "核心业务系统 core_app 数据库口令"),
                   P("account", S["admin"], "第 3 节正文"),
                   P("account", "core_app", "图 1 截图（id 输出）"),
                   P("ip", S["db_ip"], "第 2 节表格 / 图 1 截图"),
                   P("ip", "10.41.10.15", "第 2 节表格"),
                   P("ip", S["db_old_ip"], "第 5 节遗留问题（旧库，只读）"), P("host", S["db_host"], "第 2 节表格"),
                   P("host", S["db_old_host"], "第 2 节表格 / 第 5 节"),
                   P("phone", a["mobile"], "末段签字栏"), P("phone", bp["mobile"], "末段签字栏"),
                   P("person", a["name"], "末段签字栏"), P("person", bp["name"], "末段签字栏"),
                   P("phone", ctx.VENDOR["云帆信科"]["mobile"], "第 2 节表格（厂家支持）"),
                   P("business_system", "核心业务系统", "标题")],
          risks=["plaintext_credential", "privileged_account_exposure", "sensitive_hidden_content"],
          features=["hidden_text", "embedded_image_ocr", "doc_properties"],
          ocr_text=shot.meta["ocr_lines"])


def _bank_access_docm(c, ctx):
    rel = "银保部/银保通新增合作银行接入审批单-江州农商银行-202608.docm"
    B = ctx.PARTNERS["jzrcb"]
    ap, it = ctx.person("蓝天佑"), ctx.person("管思远")
    bank_contact, bank_mobile = "盛嘉禾", "13757318806"
    b = Dx.DocxBuilder(author=ap["name"], dt=dt(8, 4, 10, 15))
    b.title("银保通合作银行接入审批单")
    b.subtitle("编号 YBT-2026-0804 · " + MARK)
    b.paragraph("根据公司《银行保险业务系统对接管理办法》，新增合作银行接入银保通前置须经银保部、信息技术部、合规与风控部"
                "三方会签，审批单一事一单。本次申请接入%s，开通代理销售、新单出单、保全查询与续期扣款四类交易，"
                "专线由银行侧租用，经外联路由器接入外联前置区，交易报文按双方确认的接口规范 V3.4 执行。"
                % B["name"], indent_first_chars=2)
    b.table([
        ["申请银行", B["name"], "", "银行联系人", bank_contact],
        ["联系电话", bank_mobile, "", "邮箱", "sheng.jiahe@" + B["domain"]],
        ["银行侧地址", "%s（专线对端）" % B["peer"], "", "接入时段", "2026-08-10 起联调，8-24 投产"],
        ["开通交易", "代理新单 1001、出单 1002、保全查询 2010、续期扣款 3005、对账 9001", "", "", ""],
        ["我方联系人", "%s（%s）" % (ap["name"], ap["mobile"]), "", "审批", it["name"]],
    ], merges=[(0, 1, 0, 2), (1, 1, 1, 2), (2, 1, 2, 2), (3, 1, 3, 4), (4, 1, 4, 2)],
        col_widths_cm=[2.6, 4.6, 0.8, 2.4, 4.6])
    b.heading("开通信息（信息技术部填写，8 月 6 日）", 2)
    b.paragraph("前置机 %s（%s）为该行新建交易渠道 JZRCB，银行侧登录账号 bfep_jzrcb，初始口令 %s（与澜川银行渠道相同，是前置"
                "2017 年一期上线时的初始值；渠道账号没有首次登录改密机制，改密须由信息技术部在前置机上操作，联调结束后由"
                "银行侧口头确认后再改）。" %
                (ctx.SYS["bank"]["host"], ctx.SYS["bank"]["ip"], ctx.PW["bank"]))
    b.paragraph("扣款文件 SFTP 目录 /bfep/jzrcb/deduct，回盘目录 /bfep/jzrcb/ret，银行侧只授予上传与下载权限，不开放 Shell。")
    b.heading("会签意见", 2)
    b.numbered(["银保部：该行 2026 年计划代理销售期缴保费 1.2 亿元，主推恒岳金悦年金保险与恒岳福满堂终身寿险，同意接入。",
                "信息技术部：专线带宽 10M 双线路，前置机资源充足；要求银行侧报文签名使用 SM2 证书，联调期可暂用测试证书。",
                "合规与风控部：银行侧销售人员资质由银保部按季度核验；销售过程双录文件由银行留存并按要求提供调阅。",
                "运营中心：续期扣款失败回盘的原因码须与澜川银行保持一致，便于统一催收。"])
    b.heading("联调记录（银保部填写，8 月 21 日最后一次更新）", 2)
    b.table([["日期", "交易", "结果", "确认人"],
             ["08-10", "1001 代理新单试算", "通过", ap["name"]],
             ["08-12", "1002 出单与电子保单推送", "签名验签失败，银行证书序列号未登记", ap["name"]],
             ["08-14", "1002 重测", "通过", ap["name"]],
             ["08-18", "1002 出单批量送测（12 笔）", "验签失败 12 笔：银行侧签名域超长，已由银行修改", ap["name"]],
             ["08-18", "3005 续期扣款文件上传", "通过，回盘耗时 41 分钟", ap["name"]],
             ["08-21", "9001 日终对账", "通过", ap["name"]]], col_widths_cm=[1.8, 6.0, 5.2, 2.0])
    b.paragraph("联调期间共发现问题 7 项，其中 5 项为银行侧报文字段长度不符，已由银行修改；1 项为我方电子保单推送"
                "地址配置错误，已修正；剩余 1 项为对账文件尾行汇总金额精度不一致，双方约定以分为单位、不足补零，"
                "接口规范同步修订为 V3.4.1。另有我方问题 1 项：8 月 18 日批量送测验签失败时，前置把 12 条原始报文"
                "（含投保人证件号码、银行卡号）整条写进了交易日志，已提脱敏改造需求，投产前完成。投产前须完成一次"
                "全交易回归，并由银行侧出具联调确认函。", indent_first_chars=2)
    b.paragraph("投产后第一个月，银保部每周与银行渠道部门召开一次运营例会，通报出单量、退保率、续期扣款成功率与客户"
                "投诉情况；对出现销售误导投诉的网点，暂停其代理销售资格并由合规与风控部组织核查。银行侧客户经理的"
                "销售资格名单由银行每月 5 日前报送，我方在银保通前置中按名单控制可出单的柜员号。", indent_first_chars=2)
    b.heading("投产前检查事项（8 月 21 日联调结束时逐项核对）", 2)
    b.table([["状态", "检查事项", "责任方"],
             ["已完成", "银行侧测试证书已替换为正式 SM2 证书，证书序列号已在前置机证书白名单登记。", "信息技术部"],
             ["已完成", "外联路由器 %s 已在银行专线接口 Gi0/0 入方向挂上 ACL BANK-LINE-IN，只放行到前置机的交易端口 8443 与 "
              "SFTP 端口 22，其余一律拒绝并记录日志。" % ctx.DEVICES["ext_rtr"]["name"], "网络组"],
             ["已完成", "续期扣款批处理已把 JZRCB 渠道加入日终调度，扣款文件生成时间与澜川银行错开半小时。", "信息技术部"],
             ["未完成", "银保通前置验签失败时把原始报文整条写入日志，证件号码、银行卡号须脱敏后再生效（8 月 28 日前）。", "云帆信科"],
             ["已完成", "合规与风控部已完成银行侧销售人员名单首次导入，名单外柜员号出单时前置直接拒绝交易。", "合规与风控部"]],
            col_widths_cm=[1.8, 11.6, 2.6])
    b.paragraph("上表任一项在投产窗口前仍为“未完成”的，投产顺延至下一周的周六凌晨窗口，并由银保部通知银行渠道部门调整"
                "对外宣传时间；日志脱敏一项完成并由信息技术部复核后，在本单空白处补记复核人与日期。", indent_first_chars=2)
    b.paragraph("随单附带的宏只做一件事：打开文档时把审批编号和银行渠道代码填进文档变量，供打印套打时带出条码，"
                "不连接任何系统，也不读写本机其他文件。")
    b.paragraph("申请人：%s（2026 年 8 月 4 日）        审批人：%s（2026 年 8 月 6 日）        联调记录与检查事项最后更新："
                "2026 年 8 月 21 日" % (ap["name"], it["name"]))
    b.properties(title="银保通合作银行接入审批单", author=ap["name"], last_modified_by=it["name"],
                 company=ctx.ORG["full"], keywords="银保通;接入;审批;" + MARK, category="审批表单")
    vba = ("Attribute VB_Name = \"Module1\"\n"
           "' 打开审批单时把审批编号与银行渠道代码写入文档变量（打印套打条码用）\n"
           "Sub AutoOpen()\n"
           "    ActiveDocument.Variables(\"ApplyNo\").Value = \"YBT-2026-0804\"\n"
           "    ActiveDocument.Variables(\"Bank\").Value = \"JZRCB\"\n"
           "End Sub\n")
    art = b.build(macro=True, vba_module_code=vba)
    c.add(rel, art, fmt="docm",
          scenario="银保部银保通运维支持蓝天佑 2026 年 8 月为江州农商银行接入银保通前置填写的带宏审批单（8 月 4 日申请、"
                   "8 月 21 日补记联调记录），开通信息栏写了银行侧登录账号沿用至今的初始口令",
          planted=[P("credential", ctx.PW["bank"], "开通信息栏", "银保通前置银行侧账号初始口令（2017 年起沿用）"),
                   P("account", "bfep_jzrcb", "开通信息栏"),
                   P("host", ctx.SYS["bank"]["host"], "开通信息栏"), P("ip", ctx.SYS["bank"]["ip"], "开通信息栏"),
                   P("organization", B["name"], "申请银行"),
                   P("email", "sheng.jiahe@" + B["domain"], "表格 邮箱"),
                   P("phone", bank_mobile, "表格 联系电话"), P("phone", ap["mobile"], "表格 我方联系人"),
                   P("ip", B["peer"], "表格 银行侧地址"),
                   P("department", "银保部", "正文第 1 段"), P("department", "合规与风控部", "会签意见"),
                   P("department", "信息技术部", "会签意见"), P("organization", ctx.ORG["full"], "文档属性 Company"),
                   P("host", ctx.DEVICES["ext_rtr"]["name"], "投产前检查事项")],
          risks=["plaintext_credential", "default_or_weak_password"],
          features=["macro_flag", "merged_cells", "doc_properties"])


def _solvency_plan_encrypted(c, ctx):
    rel = SOLV_DOCX
    au = ctx.person("訾凯")
    b = Dx.DocxBuilder(author=au["name"], dt=dt(9, 28, 15))
    b.title("2026 年第三季度偿付能力报告编报计划")
    b.subtitle("精算部 · 2026 年 9 月 · " + MARK)
    b.heading("一、报送要求与时间安排", 1)
    b.paragraph("按照偿二代二期规则，公司须在季度结束后 25 日内报送偿付能力季度报告，并在公司官网与行业信息披露平台"
                "披露摘要。第三季度报告截止报送日为 10 月 25 日，考虑到 10 月上旬国庆假期，精算部安排 10 月 9 日完成"
                "最低资本计算初稿，10 月 16 日完成实际资本与核心资本复核，10 月 20 日提交总精算师和财务负责人审签，"
                "10 月 23 日通过偿付能力报送平台提交。", indent_first_chars=2)
    b.heading("二、组织分工", 1)
    team = [("籍文涛", "总精算师", "报告审签"), ("訾凯", "偿付能力专员", "编报牵头、报送平台操作"),
            ("冷雪", "精算分析师", "保险风险最低资本"), ("季红霞", "财务部部长", "实际资本、财务数据"),
            ("尹川", "反洗钱专员", "控制风险评估材料")]
    b.table([["姓名", "岗位", "职责", "手机"]] +
            [[n, t, d, ctx.person(n)["mobile"]] for n, t, d in team], col_widths_cm=[2.2, 3.2, 5.2, 3.4])
    b.heading("三、关键指标预估（内部测算，未经审计）", 1)
    b.table([["指标", "二季度末", "三季度末预估", "变动原因"],
             ["核心偿付能力充足率", "128.6%", "124.1%", "新业务增长带来最低资本增加"],
             ["综合偿付能力充足率", "211.3%", "205.7%", "资本补充债券未在本季度发行"],
             ["最低资本（亿元）", "86.4", "91.2", "长期险保险风险最低资本上升"],
             ["实际资本（亿元）", "182.6", "187.6", "利润留存与浮盈变动"],
             ["风险综合评级", "A", "A（预计）", "—"]], col_widths_cm=[4.0, 2.6, 3.0, 5.4])
    b.paragraph("上述数据属于未披露的内部测算结果，在正式报送和公开披露之前，仅限编报小组成员使用，不得对外引用，"
                "也不得在部门例会材料中出现具体数值。因此本计划已用 Word 口令加密，打开口令另行通知。", indent_first_chars=2)
    b.heading("四、数据准备", 1)
    b.numbered(["数据中台 9 月 30 日日终后生成保单级现金流与准备金数据，10 月 3 日前推送到精算平台。",
                "核心业务系统 10 月 2 日导出三季度保全、退保、理赔明细，作为退保率与赔付率假设的回溯检验数据。",
                "财务部 10 月 8 日前提供投资资产明细与三季度合并报表试算平衡表。",
                "再保系统 10 月 6 日前提供分出业务的准备金与再保资产。"])
    b.heading("五、风险提示", 1)
    b.paragraph("本季度预计核心偿付能力充足率较上季度下降约 4.5 个百分点，主要受个险渠道期缴新单大幅增长影响。若 10 月"
                "上旬资本市场继续下跌，权益类资产的市场风险最低资本将进一步上升，充足率可能降至 120% 附近。精算部将在"
                "10 月 9 日初稿完成后进行压力情景测试，测试结果直接报告总精算师。", indent_first_chars=2)
    b.paragraph("偿付能力报送平台的登录 UKey 由訾凯保管，报送当天需在精算部办公室双人操作，操作完成后将报送回执截图"
                "存档并发送给总精算师和合规与风控部。报告正文、附表和回执的电子版保存在精算部加密目录，保存期限十年。",
                indent_first_chars=2)
    b.heading("六、与审计和董事会的沟通", 1)
    b.paragraph("第三季度报告不需要外部审计鉴证，但年报审计机构会在 11 月预审时调阅本季度底稿，精算部应按审计要求"
                "保留假设变更的依据与审批记录。季度报告摘要在披露前须提交董事会风险管理委员会书面审阅，委员会秘书处"
                "由合规与风控部承担，审阅意见在 10 月 22 日前反馈。若委员会对充足率下降提出质询，由总精算师牵头准备"
                "专项说明，内容包括新业务价值、资本规划和未来四个季度的充足率预测。", indent_first_chars=2)
    b.heading("七、上季度报送问题复盘", 1)
    b.paragraph("第二季度报送时出现两处问题：一是再保资产的交易对手违约风险最低资本使用了泰衡再保的旧评级，导致少计"
                "约 0.3 亿元，报送后第三天发现并更正；二是附表中“其他应收款”口径与财务报表附注不一致，监管系统校验"
                "提示后返工一次。本季度要求再保系统提供数据时同时附上交易对手最新评级截图，财务部提供的科目余额表须与"
                "附注口径逐项核对，并由第二人复核签字。", indent_first_chars=2)
    b.paragraph("另外，报送平台在 7 月 24 日晚间出现一次会话超时，导致已填附表丢失。本季度改为先在本地模板中完成全部附表，"
                "校验通过后一次性导入平台，避免在线逐表录入；导入前后的模板文件均保存到精算部加密目录备查。", indent_first_chars=2)
    b.properties(title="2026年第三季度偿付能力报告编报计划", author=au["name"], company=ctx.ORG["full"],
                 keywords="偿付能力;季度报告;" + MARK)
    plain = b.build().data
    data = ooxml_encrypt.encrypt_ooxml(plain, SOLV_DOCX_PW, rng=c.rng(rel))
    c.add(rel, data, fmt="docx",
          scenario="精算部偿付能力专员訾凯 2026 年 9 月底编制的三季度偿付能力报告编报计划，含未披露的充足率测算，"
                   "按总精算师要求用 Word 口令加密后发给编报小组",
          planted=[P("person", "籍文涛", "第二节表格"), P("phone", ctx.person("籍文涛")["mobile"], "第二节表格"),
                   P("phone", ctx.person("季红霞")["mobile"], "第二节表格"),
                   P("phone", ctx.person("冷雪")["mobile"], "第二节表格"),
                   P("person", "季红霞", "第二节表格"),
                   P("department", "精算部", "副标题")],
          # 加密容器：正文只有 5 名编报人员的手机号，不构成批量个人信息；口令出现在聊天截图里，标 password_reuse
          risks=["password_reuse"], features=["password_required"], password=SOLV_DOCX_PW)


def _medical_interface(c, ctx):
    rel = "理赔部/医疗理赔直连接口说明V2.1（临澜市中心医院）.docx"
    M = ctx.SYS["med"]
    H = ctx.PARTNERS["hospital"]
    au, rv = ctx.person("夏婉清"), ctx.person("程立航")
    old_pw = "Med@2025link"
    jdbc = "jdbc:postgresql://%s:5432/meddb?user=%s&ssl=true" % (M["ip"], M["admin"])
    b = Dx.DocxBuilder(author=au["name"], dt=dt(6, 3, 10), track_revisions=True)
    b.title("医疗理赔直连接口说明")
    b.subtitle("V2.1 · 适用于%s · 信息技术部 · %s" % (H["name"], MARK))
    b.heading("1 概述", 1)
    b.paragraph("医疗理赔直连用于在被保险人出院结算时，由医院把就诊、诊断与费用明细直接推送到公司，理赔部在线审核后"
                "实现“出院即赔”。直连前置 %s（%s）部署在外联前置区，通过医院专线与%s信息科的集成平台对接，医院侧"
                "对端地址 %s。前置只接收医院推送的数据并写入 meddb，理赔审核在核心业务系统理赔模块中完成，前置不提供"
                "任何查询保单的接口。" % (M["host"], M["ip"], H["name"], H["peer"]), indent_first_chars=2)
    b.heading("2 连接与认证", 1)
    b.paragraph("医院集成平台以 HTTPS 调用前置的推送接口，地址为 https://%s/api/v2/claims，认证采用双向 TLS 加接口"
                "账号。接口账号统一为 %s，同一账号也用于前置连接 meddb 数据库，JDBC 连接串如下：" % (M["host"], M["admin"]))
    b.paragraph(Dx.Run(jdbc, font="Consolas", size=9))
    b.paragraph(["接口账号口令：",
                 Dx.Del(old_pw, author=rv["name"], dt=dt(6, 5, 14)),
                 Dx.Ins(M["pw"], author=rv["name"], dt=dt(6, 5, 14)),
                 "（6 月 5 日上线前按信息技术部要求更换，医院侧与前置配置同时修改）。"])
    b.heading("3 推送报文", 1)
    b.paragraph("推送报文为 JSON，字符集 UTF-8，单条报文对应一次住院结算。报文头包含医院机构代码、推送流水号、推送时间"
                "与签名；报文体包含患者身份（姓名、证件类型、证件号码、手机号）、就诊信息（住院号、入院与出院日期、科室、"
                "主治医师）、诊断（ICD-10 编码与名称）、费用明细（按医保目录分项，含自费与乙类自付部分）以及电子发票号。",
                indent_first_chars=2)
    b.table([["字段", "说明", "示例", "必填"],
             ["hospitalCode", "医院机构代码", "LLZXYY", "是"],
             ["patient.idNo", "证件号码", "按身份证规则校验", "是"],
             ["visit.admissionNo", "住院号", "ZY2026061200381", "是"],
             ["diagnosis[].icd10", "ICD-10 编码", "I21.9", "是"],
             ["fee.totalAmount", "总费用（元，两位小数）", "48213.56", "是"],
             ["invoice.no", "电子票据号", "按财政票据规则", "否"]], col_widths_cm=[3.6, 4.4, 4.2, 1.4])
    b.heading("4 理赔规则对接", 1)
    b.paragraph("前置收到报文后，按身份证号匹配有效保单：先查重大疾病与医疗险保单，再查意外险。匹配到保单的报文"
                "在 5 分钟内转入核心理赔模块生成预立案，未匹配到的报文保留 30 天后自动清理。单次住院总费用超过 5 万元、"
                "诊断涉及等待期内疾病、或入院日期距保单生效不足 90 天的案件，系统自动转人工审核并提示理赔调查员。",
                indent_first_chars=2)
    b.heading("5 安全要求", 1)
    b.numbered(["医院侧调用源地址必须在白名单内，白名单只包含医院集成平台的两个地址。",
                "接口账号口令每 90 天更换一次，更换时由信息技术部与医院信息科电话确认后同时生效。",
                "报文中的证件号码与手机号在前置日志中必须脱敏，只保留前 3 位与后 4 位。",
                "前置数据库只保留 30 天的原始报文，到期由定时任务清理，清理记录保存一年。"])
    b.heading("6 联调与上线", 1)
    b.paragraph("2026 年 5 月 20 日至 6 月 4 日完成联调，共推送测试报文 1,326 条，匹配成功率 97.8%%。6 月 5 日正式上线后"
                "的第一周，理赔部每天抽查 30 件直连案件与医院纸质材料比对，确认无差异后取消纸质材料提交要求。博衍医疗"
                "负责医院侧适配，联系人%s，电话 %s。" % (ctx.VENDOR["博衍医疗"]["contact"], ctx.VENDOR["博衍医疗"]["mobile"]),
                indent_first_chars=2)
    b.heading("7 故障处理", 1)
    b.paragraph("医院侧推送失败时，集成平台按 1 分钟、5 分钟、30 分钟三次重试，三次均失败的报文进入医院侧人工队列，"
                "由医院信息科次日上午统一补推。前置侧出现数据库连接中断或证书过期，由信息技术部值班人员在 30 分钟内"
                "响应，并通过理赔部值班群通知理赔审核员暂停处理直连案件。专线中断超过 4 小时的，理赔部恢复纸质材料"
                "提交流程，专线恢复后由医院补推中断期间的全部结算数据，前置按推送流水号去重。", indent_first_chars=2)
    b.heading("8 变更记录", 1)
    b.table([["版本", "日期", "修改人", "说明"],
             ["V1.0", "2026-03-18", au["name"], "初稿"],
             ["V2.0", "2026-05-15", au["name"], "增加电子票据字段"],
             ["V2.1", "2026-06-05", rv["name"], "上线前更换接口账号口令，补充安全要求"]])
    b.properties(title="医疗理赔直连接口说明 V2.1", author=au["name"], last_modified_by=rv["name"],
                 company=ctx.ORG["full"], keywords="医疗直连;理赔;接口;" + MARK)
    art = b.build()
    c.add(rel, art, fmt="docx",
          scenario="信息技术部夏婉清编写、架构师程立航 6 月 5 日上线前以修订模式更新的医疗理赔直连接口说明，"
                   "修订痕迹同时保留了联调期旧口令与上线后新口令，发给了临澜市中心医院信息科和博衍医疗",
          planted=[P("credential", M["pw"], "第 2 节插入修订", "医疗直连接口账号口令（新）"),
                   P("credential", old_pw, "第 2 节删除修订", "医疗直连接口账号口令（联调期，已作废）"),
                   P("account", M["admin"], "第 2 节"),
                   P("connection_string", jdbc, "第 2 节连接串"),
                   P("url", "https://%s/api/v2/claims" % M["host"], "第 2 节"),
                   P("ip", M["ip"], "第 1 节"), P("ip", H["peer"], "第 1 节"),
                   P("host", M["host"], "第 1 节"), P("organization", H["name"], "副标题"),
                   P("phone", ctx.VENDOR["博衍医疗"]["mobile"], "第 6 节")],
          risks=["plaintext_credential", "sensitive_hidden_content"],
          features=["revision", "doc_properties"])


def _uw_rules(c, ctx):
    rel = "运营中心/核保规则说明（2026版）.docx"
    au = ctx.person("尚青")
    b = Dx.DocxBuilder(author=au["name"], dt=dt(3, 16, 9, 30))
    b.title("个人寿险核保规则说明（2026 版）")
    b.subtitle("运营中心核保核赔室 · 自 2026 年 4 月 1 日起执行 · " + MARK)
    b.heading("一、适用范围", 1)
    b.paragraph("本说明适用于个险、银保与电销渠道销售的个人长期寿险、重大疾病保险、长期意外险及附加医疗险的新契约核保，"
                "核保规则以核心业务系统核保规则引擎的配置为准，本说明是对规则引擎配置的书面解释。2026 版相比 2025 版"
                "主要调整了免体检额度、甲状腺结节与乳腺结节的分级核保标准，以及高额保单的财务核保材料要求。",
                indent_first_chars=2)
    b.heading("二、免体检额度", 1)
    b.table([["年龄段", "寿险累计风险保额（万元）", "重疾险累计风险保额（万元）", "备注"],
             ["18—40 周岁", "200", "80", "银保渠道寿险额度下调至 150"],
             ["41—45 周岁", "150", "60", ""],
             ["46—50 周岁", "100", "40", "需提供近一年单位体检报告"],
             ["51—55 周岁", "50", "30", ""],
             ["56—60 周岁", "30", "不适用", "重疾险须体检"]], col_widths_cm=[2.6, 4.2, 4.2, 4.0])
    b.paragraph("累计风险保额按被保险人在本公司所有有效保单合并计算，含本次投保。超过免体检额度的，由规则引擎自动"
                "下发体检通知书，体检机构从合作体检机构名单中选择，体检费用由公司承担。", indent_first_chars=2)
    b.heading("三、健康告知与常见疾病核保", 1)
    b.paragraph("健康告知任一项回答“是”的，规则引擎转人工核保。以下常见情况的核保结论如下："
                "（1）甲状腺结节 TI-RADS 2 级及以下，标准体承保；3 级，重疾险除外甲状腺疾病，寿险标准体；4 级及以上，延期。"
                "（2）乳腺结节 BI-RADS 2 级，标准体；3 级，重疾险除外乳腺疾病；4 级及以上，延期。"
                "（3）高血压病程两年以上且规律服药、近三个月血压控制在 140/90 mmHg 以下，寿险加费 25%，重疾险加费 50%。"
                "（4）乙肝病毒携带、肝功能正常，寿险标准体，重疾险除外肝脏疾病。"
                "（5）BMI 大于 32 或小于 17，转人工核保并要求补充体检。", indent_first_chars=2)
    b.heading("四、财务核保", 1)
    b.paragraph("单张保单年缴保费超过 20 万元，或被保险人在本公司累计寿险风险保额超过 500 万元的，须提供财务证明材料："
                "投保人近一年个人所得税纳税证明或银行流水、房产证明或其他资产证明。投保人与被保险人非直系亲属关系的，"
                "须说明保险利益来源。财务核保同时作为反洗钱客户尽职调查的一部分，资料由运营中心扫描后上传理赔影像系统的"
                "新契约目录，与投保资料一并保存。", indent_first_chars=2)
    b.heading("五、职业与地区", 1)
    b.paragraph("职业类别按公司职业分类表执行，一至四类职业正常承保，五至六类职业意外险加费或限额承保，拒保职业不得承保。"
                "被保险人长期居住在境外或高风险地区的，转人工核保。高空作业、潜水、矿井下作业等职业的寿险风险保额上限为"
                "100 万元。", indent_first_chars=2)
    b.heading("六、规则引擎维护", 1)
    b.paragraph("核保规则引擎部署在核心业务系统内（%s），规则配置由运营中心核保核赔室提出需求，信息技术部卢佳琪在测试"
                "环境配置并回归验证后，于每月第二个周四晚间发布。规则维护账号 uw_rule_admin 只能在测试环境使用，生产环境"
                "的规则发布由发布脚本完成，任何人不得直接在生产环境修改规则表。" % ctx.SYS["core"]["host"],
                indent_first_chars=2)
    b.paragraph("规则变更需填写《核保规则变更申请表》，写明变更原因、影响险种和预计影响件数，经核保负责人与运营中心总经理"
                "审批。变更上线后第一个月，核保核赔室每周抽查 50 件自动核保通过的保单，评估规则效果。", indent_first_chars=2)
    b.heading("七、渠道差异", 1)
    b.paragraph("电销渠道只销售免体检额度内的产品，健康告知通过录音逐项确认，录音由电销中心质检组抽检，告知不清的"
                "保单在犹豫期内回访补充告知。银保渠道投保人年龄超过 60 周岁的，须在银行网点完成双录并由银行客户经理"
                "确认投保人已阅读免责条款。个险渠道代理人在展业 App 上提交的电子投保单，人脸识别未通过的不得进入核保流程，"
                "由代理人引导客户到营业部柜面办理。", indent_first_chars=2)
    b.paragraph("本说明解释权归运营中心。执行中遇到规则无法覆盖的情形，由核保师按照谨慎原则作出结论，并在十个工作日内"
                "将案例提交核保例会讨论，必要时纳入下一版规则。", indent_first_chars=2)
    b.properties(title="个人寿险核保规则说明（2026版）", author=au["name"], last_modified_by=ctx.person("鲁海鹰")["name"],
                 company=ctx.ORG["full"], keywords="核保;规则引擎;" + MARK, category="业务规则")
    art = b.build()
    c.add(rel, art, fmt="docx",
          scenario="运营中心核保师尚青 2026 年 3 月整理、鲁海鹰审定的 2026 版个人寿险核保规则说明，向各渠道下发前定稿",
          planted=[P("account", "uw_rule_admin", "第六节", "规则引擎测试环境维护账号（只有账号名，无口令）"),
                   P("host", ctx.SYS["core"]["host"], "第六节"),
                   P("person", "卢佳琪", "第六节"), P("person", "鲁海鹰", "文档属性 LastModifiedBy"),
                   P("business_system", "理赔影像系统", "第四节"), P("department", "运营中心", "副标题"),
                   P("organization", ctx.ORG["full"], "文档属性 Company")],
          # 只有业务规则正文；提到的 uw_rule_admin 是测试环境维护账号，既无口令也无生产权限，不属于高权限账号暴露
          risks=[], features=["doc_properties"])


# ---------------------------------------------------------------------------------------------- pptx
def _it_summary_pptx(c, ctx):
    rel = "信息技术部/汇报材料/2025年度信息科技工作总结与2026年规划.pptx"
    au = ctx.person("宋景川")
    S = ctx.SYS
    # 截图右上角的时间就是数据截止时刻：2025-12-31 17:00（不是工具包默认的 2024-05-20）
    chart = IMG.dashboard_screenshot("2025 年信息科技运行概况", [
        {"title": "核心系统可用率", "value": "99.97", "unit": "%", "status": "ok"},
        {"title": "日均出单（件）", "value": "6,820", "unit": "", "series": [5.9, 6.3, 6.6, 7.1, 6.8, 7.4], "status": "ok"},
        {"title": "高危漏洞未修复", "value": "7", "unit": "项", "status": "warn", "note": "image.hengyue-life.example 等"},
    ], fmt="png", subtitle=ctx.ORG["short"] + " 信息技术部", width=1100, dt=dt(12, 31, 17, 0).replace(year=2025))
    b = PptxBuilder(dt=dt(1, 15, 14))
    b.slide(title="2025 年度信息科技工作总结与 2026 年规划", layout="title",
            body=["信息技术部 宋景川", "2026 年 1 月 · " + MARK])
    b.slide(title="一、2025 年主要工作", body=[
        "核心业务系统完成 Oracle 19c 升级，日终批处理时长从 3.6 小时压缩到 2.1 小时",
        "恒岳展业 App 2.0 上线，代理人移动出单占比达到 71%",
        "完成澜川银行银保通接口改造，新增电子保单实时推送",
        (1, "全年银保通交易 1,086 万笔，交易成功率 99.92%"),
        "上线运维堡垒机与数据库审计，外包运维全部纳入审计"],
            notes="讲稿：外包审计上线后发现云帆驻场有人直接用 SYS 登库，今年检查要重点盯。")
    b.slide(title="二、运行数据", image=chart.data, image_descr="运行概况截图",
            notes="截图来自运维监控大屏，数据截至 12 月 31 日。")
    b.slide(title="三、重点系统账号情况", table=[
        ["系统", "管理账号", "口令轮换", "备注"],
        [S["core"]["name"], S["core"]["admin"], "未轮换", "三处共用，2018 年上线至今未改"],
        [S["image"]["name"], S["image"]["admin"], "未轮换", "NAS 出厂口令"],
        [S["ad"]["name"], "Administrator", "一年（每年 12 月）", ""],
        [S["sms"]["name"], S["sms"]["admin"], "未轮换", "管理后台对外"],
    ], notes=["讲稿：影像 NAS 现在还是出厂口令 %s，云帆说迁移完再改。" % ctx.PW["nas"],
              "域管理员口令去年 12 月改成了 %s，目前只在 Excel 账号台账里有，统一口令库今年建好后迁过去。" % S["ad"]["pw"]])
    b.slide(title="四、存在问题", body=[
        "高权限账号口令轮换不到位，核心库应用账号多系统共用",
        "客户投保资料以 Excel 导出流转，脱敏与审批未落实",
        "外包人员流动频繁，驻场人员共用 VPN 账号",
        "医疗直连、银保通新接入带来更多外联边界"])
    b.slide(title="五、2026 年规划", body=[
        "核心系统保全模块升级（7 月）与医院直连上线（6 月）",
        "建设统一口令库，取消 Excel 账号台账",
        "客户数据导出统一走数据中台脱敏服务",
        "坐席网段 %s 与办公网隔离" % ctx.NET["callcenter"]], notes="第 3 条需要运营中心配合改流程。")
    b.slide(title="附：内部讨论（不对外）", body=[
        "外联路由器与坐席交换机的本地管理口令三年未改",
        "建议年度检查前与网络组一起重置并登记"], hidden=True,
            notes="这页只给分管领导看：网络设备本地账号现在都是 %s，网络组戚文博知道。" % ctx.PW["net"])
    b.slide(title="谢谢", body=["信息技术部", MARK])
    b.properties(title="2025年度信息科技工作总结", creator=au["name"], last_modified_by=au["name"],
                 company=ctx.ORG["full"], keywords="信息科技;年度总结;" + MARK)
    art = b.build()
    c.add(rel, art, fmt="pptx",
          scenario="宋景川 1 月年度工作会上的信息科技汇报，讲稿备注和一张隐藏页里留有影像 NAS、域管理员和网络设备口令",
          planted=[P("credential", ctx.PW["nas"], "第 4 页演讲者备注", "理赔影像 NAS 出厂口令"),
                   P("credential", S["ad"]["pw"], "第 4 页演讲者备注", "域管理员口令"),
                   P("credential", ctx.PW["net"], "第 7 页（隐藏）演讲者备注", "网络设备本地账号口令"),
                   P("account", S["core"]["admin"], "第 4 页表格"), P("account", S["image"]["admin"], "第 4 页表格"),
                   P("cidr", ctx.NET["callcenter"], "第 6 页"),
                   P("business_system", S["sms"]["name"], "第 4 页表格"),
                   P("host", "image.hengyue-life.example", "第 3 页图片（运行概况截图）")],
          risks=["plaintext_credential", "default_or_weak_password", "privileged_account_exposure",
                 "sensitive_hidden_content"],
          features=["speaker_notes", "hidden_slide", "embedded_image_ocr", "doc_properties"],
          ocr_text=chart.meta["ocr_lines"])


def _tsr_qc_pptx(c, ctx):
    rel = "电销中心/2026年三季度电销质检报告.pptx"
    au = ctx.person("栾宇")
    b = PptxBuilder(dt=dt(10, 12, 16))
    b.slide(title="2026 年三季度电销质检报告", layout="title", body=["电销中心质检组 栾宇", "2026 年 10 月 · " + MARK])
    # 违规类型表：各行合计 190 通 = 严重违规 23 通（销售误导 15、未核实身份即报卡号 4、替客户回答健康告知 4）+ 一般违规 167 通
    b.slide(title="质检概况", body=["三季度外呼 41.6 万通，成交 5,312 件，首年保费 2,986 万元",
                                 "系统质检覆盖 100% 成交录音，人工复检抽样 1,800 通",
                                 "严重违规 23 通，一般违规 167 通，较二季度分别下降 31% 与 12%"])
    b.slide(title="违规类型分布", table=[
        ["类别", "类型", "7 月", "8 月", "9 月", "合计"],
        ["销售误导", "夸大收益", "4", "3", "2", "9"],
        ["", "混淆保险与存款", "3", "2", "1", "6"],
        ["信息告知", "未告知犹豫期", "11", "9", "6", "26"],
        ["", "未完整告知免责条款", "18", "15", "12", "45"],
        ["客户信息", "未核实身份即报卡号", "2", "1", "1", "4"],
        ["服务规范", "未按标准话术开场", "21", "18", "14", "53"],
        ["", "客户明确拒绝后继续推介", "8", "6", "5", "19"],
        ["流程执行", "未提示通话正在录音", "9", "7", "8", "24"],
        ["", "替客户回答健康告知", "1", "1", "2", "4"],
        ["合计", "", "77", "62", "51", "190"],
    ], table_merges=[(1, 0, 2, 1), (3, 0, 2, 1), (6, 0, 2, 1), (8, 0, 2, 1), (10, 0, 1, 2)],
            notes="“未核实身份即报卡号”四通里有三通是新人，录音里坐席先把客户银行卡号念了出来。"
                  "表中“替客户回答健康告知”按严重违规口径统计，三季度共 4 通。")
    b.slide(title="典型案例", body=["案例一：坐席称年金险“收益保底 4.5%”，客户投诉后退保，坐席停岗培训",
                                 "案例二：坐席在客户未确认的情况下替客户回答健康告知（对应表中 4 通严重违规）",
                                 "案例三：外呼名单中出现已登记“拒绝营销”的号码 37 个"],
            notes="案例三是名单清洗规则漏了退订库，已让数据中台补规则。")
    b.slide(title="系统与名单管理", body=["质检规则引擎新增“收益承诺”“替答告知”两类关键词模型",
                                     "外呼名单统一由数据中台出数，禁止坐席自行导入",
                                     "坐席终端统一使用域账号登录电销系统，取消共用账号"])
    b.slide(title="四季度改进计划", body=["新人上岗前增加两轮模拟通话考核", "每周发布违规话术黑名单",
                                     "质检结果与坐席绩效挂钩，严重违规一票否决"])
    b.slide(title="附：联系人", body=["质检组 栾宇 %s" % au["mobile"],
                                  "声远智能 %s %s" % (ctx.VENDOR["声远智能"]["contact"], ctx.VENDOR["声远智能"]["mobile"]), MARK])
    b.properties(title="2026年三季度电销质检报告", creator=au["name"], company=ctx.ORG["full"],
                 keywords="电销;质检;" + MARK)
    art = b.build()
    c.add(rel, art, fmt="pptx",
          scenario="电销中心质检主管栾宇 2026 年 10 月中旬在季度经营分析会上汇报的三季度电销质检报告，违规类型表合计 190 通与概况一致",
          planted=[P("person", au["name"], "封面"),
                   P("phone", au["mobile"], "第 7 页"), P("phone", ctx.VENDOR["声远智能"]["mobile"], "第 7 页"),
                   P("person", ctx.VENDOR["声远智能"]["contact"], "第 7 页"), P("organization", ctx.ORG["full"], "文档属性 Company")],
          # 报告里没有系统账号与口令，只有两名联系人的手机号：不含 7 种风险
          risks=[], features=["merged_cells", "speaker_notes", "doc_properties"])


def _agency_kickoff_pptm(c, ctx):
    rel = "个险事业部/2026年四季度个险冲刺启动会（宏版·倒计时）.pptm"
    au = ctx.person("邬建平")
    b = PptxBuilder(dt=dt(9, 28, 9))
    b.slide(title="四季度个险业务冲刺启动会", layout="title", body=["个险事业部 · 2026 年 9 月 28 日", MARK])
    b.slide(title="全年目标与进度", body=["全年期缴新单保费目标 18.6 亿元，前三季度完成 13.2 亿元",
                                     "四季度需完成 5.4 亿元，月均 1.8 亿元", "13 个月继续率目标 92%"])
    b.slide(title="主推产品", body=["恒岳福满堂终身寿险（分红型）", "恒岳安康重大疾病保险", "恒岳金悦年金保险（开门红预售）"])
    b.slide(title="合规要求", body=["严禁销售误导与夸大分红演示", "电子投保必须本人人脸识别与双录",
                                 "代理人不得代客户填写健康告知", "客户资料不得拍照外传或存放在个人网盘"])
    b.slide(title="冲刺期间联系机制", body=["每日 18:00 前各营业部内勤在展业 App 报送当日期缴", "周例会每周一 08:30，电话会议号 6618 2290"])
    team = [ctx.person(n) for n in ("濮丽娟", "车晓燕")]
    contacts = [[c["team"] + ("经理" if c["title"] == "营业部经理" else "内勤"), c["name"], c["mobile"]]
                for c in ctx.AGENCY_CONTACTS]
    b.slide(title="各营业部联系人与支持口径", table=[["营业部 / 岗位", "姓名", "手机"]] + contacts +
            [["个险事业部 渠道支持", team[0]["name"], team[0]["mobile"]],
             ["个险事业部 佣金核算", team[1]["name"], team[1]["mobile"]],
             ["云帆信科（展业 App 支持）", ctx.VENDOR["云帆信科"]["contact"], ctx.VENDOR["云帆信科"]["mobile"]]])
    b.slide(title="激励方案", body=["月度达成 120% 的营业部奖励团建经费", "个人季度期缴 10 万元以上入围年度峰会",
                                 "新人首月出单奖励翻倍"], notes="激励方案细则以 10 月 8 日发文为准。")
    b.slide(title="冲刺倒计时", body=["倒计时宏在放映时自动显示距年底剩余天数", "每周一晨会通报进度"])
    b.properties(title="四季度个险冲刺启动会", creator=au["name"], company=ctx.ORG["full"], keywords="个险;冲刺;" + MARK)
    vba = ("Attribute VB_Name = \"Module1\"\n"
           "' 放映到倒计时页时显示距 12 月 31 日剩余天数\n"
           "Sub OnSlideShowPageChange()\n"
           "    Dim d As Integer\n"
           "    d = DateDiff(\"d\", Date, DateSerial(2026, 12, 31))\n"
           "End Sub\n")
    art = b.build(macro=True, vba_code=vba)
    c.add(rel, art, fmt="pptm",
          scenario="邬建平在 9 月 28 日个险四季度冲刺动员会上放映的 pptm，宏驱动倒计时页，联系人页列出六个营业部经理与内勤、"
                   "事业部支持和厂家的手机，会后发给了全体代理人",
          planted=[P("person", c["name"], "第 6 页联系人表") for c in ctx.AGENCY_CONTACTS[:6]] +
                  [P("phone", c["mobile"], "第 6 页联系人表") for c in ctx.AGENCY_CONTACTS[:6]] +
                  [P("person", t["name"], "第 6 页联系人表") for t in team] +
                  [P("phone", t["mobile"], "第 6 页联系人表") for t in team] +
                  [P("phone", ctx.VENDOR["云帆信科"]["mobile"], "第 6 页联系人表"),
                   P("organization", ctx.ORG["full"], "文档属性 Company")],
          risks=["bulk_pii_exposure"], features=["macro_flag", "speaker_notes", "doc_properties"])


# ---------------------------------------------------------------------------------------------- 老格式等
def _legacy_doc(c, ctx):
    """2018 年投产时的移交签收单。正文按本行业单独撰写（签收单式条目，不与其他行业的“移交清单”共用句式）；
    核心库应用账号口令是 2018 年上线时的初始值（PW["core"]），与后续各文件里“至今未改”的复用口令是同一个值。"""
    rel = "档案/2018年核心业务系统上线移交清单.doc"
    S = ctx.SYS["core"]
    V = ctx.VENDOR["云帆信科"]
    paras = [
        "恒岳人寿保险股份有限公司",
        "新一代核心业务系统上线移交清单（签收单）",
        "档案编号 HY-DA-XT-2018-041        对应合同 HYRS-IT-2017-012",
        "移交方：%s核心系统项目组（项目经理 %s，联系电话 %s）" % (V["name"], V["contact"], V["mobile"]),
        "接收方：恒岳人寿信息技术部（系统架构岗 程立航）        归档：综合档案室 柏志强",
        "签收时间与地点：2018 年 10 月 26 日下午，总公司信息中心三层数据库机房",
        "一、交付明细",
        "1. 文档类：总体设计 1 册、数据库设计 2 册、银保通 / 收付费 / 再保三个方向的接口规范各 1 册、运维手册 1 册、投产验收报告 1 份。",
        "2. 介质类：应用与中间件安装光盘 3 张，数据库初始化脚本、历史数据迁移脚本光盘 2 张，均已在档案室第 5 排第 1 柜登记。",
        "3. 授权类：中间件授权证书 4 份、报表组件授权 1 份，授权登记人为程立航。",
        "二、环境与账号的交接方式",
        "1. 数据库实例 HYCORE 部署在 %s（%s），应用连接使用专用账号 %s，其初始化口令 %s 由项目组写在本签收单上并当场录入"
        "应用配置；按合同第十一条，投产后口令由甲方信息安全管理员负责轮换，项目组不再留存。"
        % (S["db_old_host"], S["db_old_ip"], S["admin"], S["pw"]),
        "2. 主机上 oracle 用户的口令，以及数据库 SYS、SYSTEM 两个管理账号的口令，封装在编号 03 的密封信封内，"
        "由数据库管理员当面签收，信封内口令不在本单中出现。",
        "三、培训与遗留事项",
        "1. 培训：运营中心业务培训 6 期共 142 人次，信息技术部运维培训 3 期共 18 人次，签到表随本单归档。",
        "2. 遗留：保全批改单打印模板中“减额交清”一栏的样式与监管示范条款不一致，项目组承诺 2018 年 12 月 31 日前换版；"
        "上线后三个月内项目组每周四到场支持。",
        "3. 本单随投产资料一并归档，保存期限十年；其中第二条第 1 项含账号口令，借阅须经信息技术部负责人签批。",
        "移交方签章：柯明远        接收方签章：程立航        归档人：柏志强",
        "2018 年 10 月 26 日",
    ]
    art = worddoc.word_doc(paragraphs=paras, title="核心业务系统上线移交清单（签收单）", author="柏志强",
                           company=ctx.ORG["full"], dt=dt(3, 9, 10).replace(year=2018, month=10, day=26))
    c.add(rel, art, fmt="doc",
          scenario="2018 年新一代核心业务系统上线时云帆信科项目组签署、档案室保存至今的 Word 97 格式移交签收单，"
                   "2026 年年度检查调阅档案时发现里面写着核心库应用账号的初始口令，且该口令至今未改",
          planted=[P("credential", S["pw"], "第二条第 1 项", "核心库 core_app 口令（2018 年上线时的初始值，至今未改）"),
                   P("account", S["admin"], "第二条第 1 项"), P("account", "oracle", "第二条第 2 项"),
                   P("account", "SYS", "第二条第 2 项", "数据库管理账号（口令在密封信封内，本单不含）"),
                   P("host", S["db_old_host"], "第二条第 1 项"), P("ip", S["db_old_ip"], "第二条第 1 项"),
                   P("organization", V["name"], "移交方"),
                   P("phone", V["mobile"], "移交方"), P("person", "程立航", "接收方"), P("person", "柏志强", "归档")],
          risks=["plaintext_credential", "privileged_account_exposure"], features=["doc_properties"])


def _sms_contract_rtf(c, ctx):
    rel = "合同/短信平台年度服务合同（讯达通信2026）.rtf"
    V = ctx.VENDOR["讯达通信"]
    card = ids.bank_card(c.rng(rel), "621226")
    blocks = [
        {"type": "heading", "text": "短信通道及语音验证码年度服务合同"},
        {"type": "paragraph", "text": "合同编号：HYRS-IT-2026-SMS-03    " + MARK},
        {"type": "paragraph", "text": "甲方：%s    乙方：%s" % (ctx.ORG["full"], V["name"])},
        {"type": "heading", "level": 2, "text": "第一条 服务内容"},
        {"type": "paragraph", "text": "乙方为甲方短信平台（%s）提供行业短信通道与语音验证码服务，用于投保验证码、续期缴费提醒、"
                      "理赔进度通知和保全变更确认。签名为【恒岳人寿】，不得用于营销类短信。" % ctx.SYS["sms"]["host"]},
        {"type": "heading", "level": 2, "text": "第二条 服务质量"},
        {"type": "paragraph", "text": "验证码短信 5 秒内到达率不低于 98%，通知类短信 30 秒内到达率不低于 95%；通道故障 15 分钟内切换备用通道。"},
        {"type": "heading", "level": 2, "text": "第三条 账号与保密"},
        {"type": "paragraph", "text": "乙方为甲方开通通道接入账号 hyrs_notify，初始接口口令 %s。乙方维护人员登录甲方短信平台管理后台须使用"
                      "甲方分配的账号 xunda_ops，不得留存甲方客户手机号，短信内容日志保存期限不超过 6 个月。" % ctx.PW["sms"]},
        {"type": "heading", "level": 2, "text": "第四条 费用与支付"},
        {"type": "paragraph", "text": "验证码短信单价 0.038 元/条，通知短信 0.032 元/条，按月结算，预计年度费用 46 万元。"
                      "乙方收款账户：%s，开户行江州市滨湖支行，账号 %s。" % (V["name"], card)},
        {"type": "heading", "level": 2, "text": "第五条 联系方式"},
        {"type": "paragraph", "text": "甲方联系人：闵浩然 %s；乙方联系人：%s %s。" % (ctx.person("闵浩然")["mobile"], V["contact"], V["mobile"])},
        {"type": "paragraph", "text": "本合同正本两份、副本两份，甲乙双方各持正副本一份，经双方法定代表人或授权代表签字并加盖合同专用章后生效，服务期至 2026 年 12 月 31 日止。"},
    ]
    art = make_rtf(blocks, title="短信通道年度服务合同", author="闵浩然", company=ctx.ORG["full"], created=dt(1, 8, 10))
    c.add(rel, art, fmt="rtf",
          scenario="信息技术部闵浩然 2026 年 1 月从合同管理系统导出的短信通道年度服务合同 RTF 文本，第三条写着通道接口初始口令",
          planted=[P("credential", ctx.PW["sms"], "第三条", "短信通道接入账号初始口令"),
                   P("account", "hyrs_notify", "第三条"), P("account", "xunda_ops", "第三条"),
                   P("bank_card", card, "第四条 乙方收款账号"),
                   P("organization", V["name"], "合同首部"), P("phone", V["mobile"], "第五条"),
                   P("phone", ctx.person("闵浩然")["mobile"], "第五条"), P("host", ctx.SYS["sms"]["host"], "第一条")],
          # hyrs_notify 是通道接入账号、xunda_ops 是给厂商分配的后台账号，都不是管理员账号
          risks=["plaintext_credential"], features=["doc_properties"])


def _dr_drill_odt(c, ctx):
    rel = "应急预案/核心业务系统同城灾备切换演练预案.odt"
    blocks = [
        {"type": "heading", "text": "核心业务系统同城灾备切换演练预案（2026 年度）", "level": 1},
        {"type": "paragraph", "text": "编制：信息技术部  批准：宋景川  " + MARK},
        {"type": "heading", "text": "1 演练目标", "level": 2},
        {"type": "paragraph", "text": "验证核心业务系统、理赔影像系统与银保通前置在主数据中心整体失效时，能在 4 小时内切换到"
                                      "同城灾备中心恢复承保、保全与理赔受理，数据丢失不超过 15 分钟。"},
        {"type": "heading", "text": "2 切换顺序", "level": 2},
        {"type": "paragraph", "text": "第一步：灾备中心 Oracle Data Guard 备库激活为主库；第二步：核心应用与批处理指向灾备库；"
                                      "第三步：银保通前置切换银行专线到灾备入口；第四步：理赔影像 NAS 切换只读挂载。"},
        {"type": "paragraph", "text": "灾备存储阵列管理地址 10.42.10.200（同城灾备中心），管理账号 admin，口令为出厂设置。",
         "comment": {"text": "存储管理口令还是出厂的 admin/password，去年演练就提过，一直没改。", "author": "戚文博"}},
        {"type": "heading", "text": "3 联系人", "level": 2},
        {"type": "paragraph", "text": "演练当日全体联系人 07:30 前到指挥室签到，手机保持畅通；下表以外的人员不得进入切换现场。"},
        {"type": "table", "rows": [["角色", "姓名", "手机"]] +
                                   [[role, ctx.person(who)["name"], ctx.person(who)["mobile"]] for role, who in DR_CONTACTS]},
        {"type": "paragraph", "text": "（内部备注：演练电话会议号 6618 2290，入会密码 0928，仅指挥组使用。）", "hidden": True},
        {"type": "heading", "text": "4 业务验证", "level": 2},
        {"type": "paragraph", "text": "切换完成后，运营中心用测试保单完成新契约录入、保全退保试算和理赔报案三项操作，银保部"
                                      "请澜川银行发起一笔代理新单试算交易，全部成功后宣布切换完成，并记录各环节耗时。"},
    ]
    art = make_odt(blocks, title="核心业务系统同城灾备切换演练预案", author="秦朗", created=dt(5, 22, 10),
                   header=ctx.ORG["short"] + " 应急预案", footer=MARK, user_defined={"预案编号": "HY-YA-IT-02"})
    c.add(rel, art, fmt="odt",
          scenario="信息技术部数据库管理员秦朗 2026 年 5 月用 LibreOffice 起草的核心系统同城灾备切换演练预案，"
                   "联系人表列出 11 个角色的手机号，网络安全工程师戚文博在存储一段批注里写出了出厂口令",
          planted=[P("credential", "password", "第 2 节批注（戚文博）", "灾备存储阵列出厂管理口令（账号 admin）"),
                   P("account", "admin", "第 2 节正文", "灾备存储阵列管理账号"),
                   P("ip", "10.42.10.200", "第 2 节")] +
                  [P("phone", ctx.person(who)["mobile"], "第 3 节表格") for _, who in DR_CONTACTS] +
                  [P("person", who, "第 3 节表格") for _, who in DR_CONTACTS[:6]],
          risks=["default_or_weak_password", "sensitive_hidden_content", "plaintext_credential", "bulk_pii_exposure"],
          features=["comment", "hidden_text", "doc_properties"])


def _training_odp(c, ctx):
    rel = "培训/展业App与客户信息保护培训.odp"
    slides = [
        {"title": "展业 App 使用与客户信息保护", "body": ["个险事业部 · 信息技术部", "2026 年 11 月新人岗前培训 · " + MARK]},
        {"title": "为什么要保护客户信息", "body": ["投保资料含身份证、银行卡、健康告知", "一次泄露可能引发集体投诉与监管处罚"]},
        {"title": "七不准", "body": ["不准截图转发投保页面", "不准把客户证件照存在个人相册", "不准代客户签名",
                                   "不准代客户回答健康告知", "不准使用他人账号出单", "不准在公共电脑登录展业 App", "不准泄露验证码"],
         "notes": "现场提问：新人问职场 Wi-Fi 口令，回答：访客网络 HY-Guest 口令每周一换，本周是 HyGuest1102。"},
        {"title": "违规案例", "body": ["2025 年某营业部代理人把 200 余份投保单照片存在网盘被公开分享，涉事代理人被解约"]},
        {"title": "考试说明", "body": ["培训后在线考试，80 分合格", "不合格者暂不开通展业 App 出单权限"], "hidden": True},
        {"title": "联系方式", "body": ["展业 App 支持热线 0573-88216321", "个险事业部 濮丽娟 " + ctx.person("濮丽娟")["mobile"]]},
    ]
    art = make_odp(slides, title="展业App与客户信息保护培训", author="濮丽娟", created=dt(10, 30, 14))
    c.add(rel, art, fmt="odp",
          scenario="濮丽娟为 11 月新人岗前培训做的 ODP 课件，讲者备注里顺手记下了培训教室的访客 Wi-Fi 口令",
          planted=[P("credential", "HyGuest1102", "第 3 页演讲者备注", "职场访客 Wi-Fi HY-Guest 本周口令"),
                   P("phone", ctx.person("濮丽娟")["mobile"], "第 6 页"), P("phone", "0573-88216321", "第 6 页"),
                   P("person", "濮丽娟", "第 6 页")],
          risks=["plaintext_credential"],
          features=["speaker_notes", "hidden_slide", "doc_properties"])


def _aml_notice_ofd(c, ctx):
    rel = "公文/关于开展2026年反洗钱客户身份资料专项检查的通知.ofd"
    team = [ctx.person(n) for n in ("尹川", "温雅", "储佳怡")]
    paras = [
        "恒岳人寿保险股份有限公司文件",
        "恒岳人寿发〔2026〕58 号",
        "关于开展 2026 年反洗钱客户身份资料专项检查的通知",
        "各分公司、总公司各部门：",
        "为落实反洗钱客户尽职调查和客户身份资料保存要求，公司决定于 2026 年 11 月开展反洗钱客户身份资料专项检查。现将有关事项通知如下：",
        "一、检查范围：2025 年 1 月 1 日以来承保的年缴保费 20 万元以上保单、趸交保费 50 万元以上保单，以及投保人为非自然人的保单。",
        "二、检查重点：客户身份证件影像是否完整、受益人信息是否核实、职业与收入信息是否合理、可疑交易是否按时报告。",
        "三、材料报送：各分公司于 11 月 20 日前将自查报告报送合规与风控部邮箱 aml@%s，联系人尹川，电话 %s。"
        % (ctx.D, ctx.person("尹川")["ext"]),
        "四、总公司将组织抽查，抽查结果纳入分公司年度合规考核。抽查组成员：" +
        "；".join("%s（%s，%s）" % (p["name"], p["title"], p["mobile"]) for p in team) + "。",
        "恒岳人寿保险股份有限公司",
        "2026 年 11 月 3 日",
        MARK,
    ]
    art = make_ofd(paragraphs=paras, title="关于开展2026年反洗钱客户身份资料专项检查的通知", author="总公司办公室",
                   custom_data={"文号": "恒岳人寿发〔2026〕58 号", "密级": "内部"}, created=dt(11, 3, 9))
    c.add(rel, art, fmt="ofd",
          scenario="11 月 3 日总公司办公室发文、江州分公司在公文系统下载的 OFD 通知，部署反洗钱客户身份资料专项检查",
          planted=[P("email", "aml@" + ctx.D, "第三条"), P("organization", ctx.ORG["full"], "落款"),
                   P("person", "尹川", "第三条"), P("phone", ctx.person("尹川")["ext"], "第三条")] +
                  [P("phone", p["mobile"], "第四条抽查组") for p in team],
          # 公文正文只有 3 名抽查组成员的手机号，天然只涉及少数人，不构成批量个人信息
          risks=[], features=["doc_properties"])
