"""Word 类文件：docx（5）与 docm（1）。每份文档围绕一个具体的行内工作场景，批注、修订、隐藏文字、属性里留有埋设值。"""
from __future__ import annotations

from fmtkit import images
from fmtkit.ooxml import docx as DX
from fmtkit.ooxml_encrypt import encrypt_ooxml

import lcb_profile as PF
from lcb_core import R, Res, P, gen, people, docx_body_chars
from lcb_util import D, TM, contact, mob, who

CRED, ENC, S = PF.CRED, PF.ENC, PF.SYSTEMS
DOM = PF.DOM
FULL = PF.FULL


def _props(b, title, author, last, subject, created, modified, keywords="澜川银行;信息科技部;内部资料", **kw):
    b.properties(title=title, subject=subject, author=author, last_modified_by=last, company=FULL, created=created,
                 modified=modified, keywords=keywords, category="内部资料", **kw)


# ======================================================================= 核心系统运维交接文档（组 A）
@gen("信息科技部/运维/2026年新一代核心系统运维交接文档.docx")
def _core_handover(path):
    unc = "\\\\fs01.%s\\运维\\核心交接\\交接清单_20260928.xlsx" % DOM
    tpl = "https://templates.%s/corp/ops-handover.dotm" % DOM
    topo = ["应用节点 coreapp01  10.12.10.11", "应用节点 coreapp02  10.12.10.12", "数据库 coredb01  10.12.20.11",
            "数据库 coredb02  10.12.20.12", "灾备库 coredb-drs 地址 10.12.64.11"]
    img = images.render_text(topo, "png", size=16, marker=False)
    b = DX.DocxBuilder(dt=D(2026, 9, 28, 17, 30), author="陈立")
    b.title("新一代核心账务系统运维交接文档")
    b.subtitle("澜川商业银行股份有限公司 信息科技部 系统运维组 · 密级：内部 · " + TM)
    b.heading("一、交接背景与范围", 1)
    b.paragraph("衡信金融科技有限公司驻场工程师白晓峰的项目合同于 2026 年 9 月 30 日到期，按合同约定，核心系统驻场运维工作自 2026 年 9 月 28 日起"
                "移交给行方系统运维组。本次交接由系统运维组组长陈立主持，核心系统管理员许嘉宁接收，信息安全主管冯晓东全程见证。"
                "交接范围覆盖新一代核心账务系统（HX-Core 5.2）的应用节点、Oracle RAC 数据库、日终批处理、监控告警，以及与柜面系统、"
                "个人网银和支付清算前置的接口联调事项。", indent_first_chars=2)
    b.paragraph("交接周期为三个工作日：第一天由白晓峰逐项讲解系统架构和日常巡检要点；第二天由许嘉宁独立执行巡检，白晓峰在旁复核；"
                "第三天完成一次日终切换演示，并把遗留问题整理成清单。本文件记录交接过程中双方确认的现状，账号口令类信息最终以运维口令库为准。",
                indent_first_chars=2)
    b.heading("二、系统构成与账号", 1)
    b.table([["层次", "主机", "地址", "账号", "说明"],
             ["应用层", "coreapp01", "10.12.10.11", "root、coreadm", "联机主节点，批量作业默认落在本节点"],
             ["", "coreapp02", "10.12.10.12", "root、coreadm", "联机备节点，每周三凌晨做主备切换检查"],
             ["数据库层", "coredb01", "10.12.20.11", "oracle、core_app", "RAC 节点一，承担 60% 的联机连接"],
             ["", "coredb02", "10.12.20.12", "oracle", "RAC 节点二，应用账号连接串走 SCAN 域名"],
             ["灾备层", "coredb-drs", "10.12.64.11", "oracle", "同城灾备中心，Data Guard 异步复制，延迟约 3 秒"]],
            merges=[(1, 0, 2, 0), (3, 0, 4, 0)], col_widths_cm=[2.2, 2.6, 2.8, 3.2, 6.4])
    b.paragraph(["数据库应用账号 ", DX.Comment("core_app", "生产应用账号口令为 %s，白晓峰当面确认；口令库还没有同步这一条。" % CRED["core_app"],
                                                 author="陈立", initials="CL"),
                 " 由联机与批量共用，连接串使用 coredb-scan.lanchuan-bank.example:1521/COREDB。应用侧连接池上限 48，"
                 "超过 40 会话时数据库组会收到预警，请不要在白天高峰期调大。"], indent_first_chars=2)
    b.heading("三、日常巡检事项", 1)
    b.numbered(["每日 08:30 登录堡垒机检查两个应用节点的 hxctl 状态，确认联机队列深度低于 200。",
                "核对前一日日终批处理报告：计息、结息、总账对账三类作业必须全部成功，任何一个失败都要在 09:00 前通知值班经理。",
                "检查归档表空间使用率，超过 80% 提前通知何文斌扩容，不要等待告警短信。",
                "每周一核对主备同步延迟与归档日志堆积情况，延迟超过 60 秒需要排查网络线路。",
                "每月第一个周六执行核心库全量备份校验，随机抽取一个备份集恢复到演练环境并核对账户总数。"])
    b.heading("四、日终批处理与监控", 1)
    b.paragraph("日终批处理由衡信交付的调度器 hxbatch 负责，启动时间为每个营业日 22:30，依次执行日切、计息、结息、总账汇总和归档。"
                "交接期间观察了两个营业日，批处理总耗时分别为 1 小时 52 分和 1 小时 47 分，均在计划的 3 小时窗口内。"
                "监控方面，应用节点的 CPU、内存和线程池由监控平台每分钟采集，数据库的表空间、等待事件和归档生成速率每五分钟采集一次，"
                "告警通过短信平台推送给值班手机。", indent_first_chars=2)
    b.paragraph("需要特别提醒的是，月末最后一个营业日和季末的批量数据量约为平日的三倍，接收人应提前与计划财务部谭秀英确认科目余额核对窗口，"
                "并安排数据库组预留足够的临时表空间。", indent_first_chars=2)
    b.heading("五、遗留问题与风险", 1)
    b.paragraph(["应用服务器 root 口令记录在此：", DX.Run(CRED["core_root"], hidden=True),
                 "。该信息仅限信息科技部内部传阅，不得转发。"], indent_first_chars=2)
    b.paragraph(["衡信交付时使用的旧 root 口令为", DX.Del(CRED["core_root_old"], author="陈立"),
                 DX.Ins("已于 9 月 26 日更换", author="陈立"), "，旧口令不得再出现在任何脚本中。"], indent_first_chars=2)
    b.paragraph("遗留问题共三项：一是批量作业日志目录没有做轮转，磁盘使用率每周增加约 2%；二是个别历史接口仍使用明文传输，"
                "已列入十月的整改计划；三是监控平台对 RAC 节点驱逐事件的告警存在 3 分钟延迟，需要衡信提供补丁。", indent_first_chars=2)
    b.heading("六、附图与交接清单", 1)
    b.image(img.data, width_cm=9, descr="核心系统拓扑截图", caption="图 1 核心系统主要节点（截图）")
    b.hyperlink("共享盘上的交接清单", "file:///" + unc, prefix="详细的逐项交接清单见：")
    b.paragraph("交接人签字：白晓峰（衡信科技）　　陈立（系统运维组）　　接收人：许嘉宁　　见证：冯晓东。")
    b.header("澜川商业银行 内部资料 " + TM)
    b.footer(TM, page_number=True)
    _props(b, "新一代核心账务系统运维交接文档", "陈立", "许嘉宁", "核心系统运维交接", D(2026, 9, 28, 9), D(2026, 9, 29, 18, 5))
    b.attached_template(tpl)
    art = b.build()
    pl = [P("credential", CRED["core_app"], "批注（core_app）", "与 application.properties 及运维群聊截图相同"),
          P("credential", CRED["core_root"], "隐藏文字（第五节）"), P("credential", CRED["core_root_old"], "删除修订（第五节）"),
          P("url", tpl, "word/_rels/settings.xml.rels attachedTemplate"), P("url", "file:///" + unc, "第六节超链接"),
          P("ip", "10.12.10.11", "表格第 2 行；拓扑截图"), P("ip", "10.12.64.11", "表格第 6 行；拓扑截图"),
          P("host", "coredb-scan." + DOM, "批注后正文"), P("account", "core_app", "第二节正文"),
          P("organization", PF.PARTNERS["HX"]["name"], "第一节"), P("business_system", "新一代核心账务系统", "标题"),
          P("department", "计划财务部", "第四节")] + people(["白晓峰", "陈立", "许嘉宁", "冯晓东", "何文斌", "谭秀英"], "正文")
    return Res(art, pl, ocr=img.meta["ocr_lines"], body_chars=docx_body_chars(art))


# ======================================================================= 灾备切换演练方案（口令加密）
@gen("信息科技部/运维/灾备切换演练方案（2026年10月）.docx")
def _dr_plan(path):
    b = DX.DocxBuilder(dt=D(2026, 10, 9, 15, 0), author="林海涛")
    b.title("同城灾备切换演练方案（2026 年 10 月）")
    b.subtitle("信息科技部 · 密级：秘密 · " + TM)
    b.heading("一、演练目标", 1)
    b.paragraph("按照监管机构对重要信息系统每年至少开展一次灾备切换演练的要求，信息科技部拟于 2026 年 10 月 17 日（周六）20:00 组织新一代核心"
                "账务系统同城灾备切换演练，演练当晚会完成切换与四类验证，回切在次日（10 月 18 日）清晨经回切评审通过后执行，预计 06:10 开始回切、"
                "07:10 前恢复生产中心服务。演练目标有三项：验证核心库从生产中心切换到灾备中心的操作步骤与耗时，验证灾备应用节点接管联机与批量的"
                "能力，验证柜面、网银、支付前置在灾备环境下的接口连通性。演练恢复时间目标（RTO）为 2 小时，恢复点目标（RPO）为 5 分钟。",
                indent_first_chars=2)
    b.heading("二、演练范围与组织", 1)
    b.paragraph("演练范围包括新一代核心账务系统、柜面系统、个人网银与手机银行、支付清算前置系统和 ATM 前置系统。演练领导小组由信息科技部"
                "总经理周振华任组长，林海涛负责总体协调，运行管理部总经理黄建文负责业务侧确认。切换操作由系统运维组陈立、数据库管理员何文斌"
                "和网络工程师宋子轩分别执行，支付系统管理员蒋鹏负责支付前置的暂停与恢复，清算中心杨帆负责与清算中心的沟通。", indent_first_chars=2)
    b.heading("三、灾备环境参数", 1)
    b.table([["对象", "生产中心", "灾备中心", "账号", "备注"],
             ["核心库节点一", "10.12.20.11", "10.12.64.11", "sys", "灾备库 SYS 口令与生产一致：" + CRED["core_sys"]],
             ["核心库节点二", "10.12.20.12", "10.12.64.12", "oracle", "操作系统账号使用堡垒机托管"],
             ["核心应用一", "10.12.10.11", "10.12.64.21", "coreadm", "灾备应用节点保持停机，演练时启动"],
             ["核心应用二", "10.12.10.12", "10.12.64.22", "coreadm", "仅在联机压测阶段启用"]],
            col_widths_cm=[3.0, 3.0, 3.0, 2.4, 5.8])
    b.heading("四、时间安排", 1)
    b.table([["时间", "步骤", "负责人", "回退条件"],
             ["20:00", "业务侧确认停止营业（营业终了日结完成），通知各网点暂停对公大额业务", "黄建文", "监管或总行临时叫停"],
             ["20:30", "停止核心批量与联机服务，确认 20:41 前全部停止", "陈立", "日切未完成则中止演练"],
             ["21:40", "DBA 在灾备库开始数据库角色切换（switchover）", "何文斌", "同步延迟超过 5 分钟"],
             ["22:05", "主库切换完成，应用连接指向灾备 SCAN", "何文斌 / 陈立", "切换窗口超过 40 分钟"],
             ["22:16", "灾备应用节点分批拉起，22:18 前全部就绪", "许嘉宁", "任一节点启动失败"],
             ["22:40", "柜面、网银、支付前置、ATM 前置四类验证开始", "蒋鹏 / 刘婷 / 程丽 / 杨帆", "关键交易失败率高于 1%"],
             ["23:45", "四类验证完成，召开演练总结与回切评审", "林海涛", "验证存在未通过项则延长灾备运行"],
             ["次日 06:10", "回切到生产中心并重做同步（评审通过后执行），07:10 前恢复", "何文斌", "回切失败启用应急预案"]],
            col_widths_cm=[1.8, 7.2, 3.2, 4.8])
    b.heading("五、风险与应急措施", 1)
    b.paragraph("演练最大的风险在于切换过程中出现数据不一致或回切失败。为此，演练前一日必须完成数据库全量备份与配置备份，备份文件放在堡垒机"
                "指定目录，由两名运维人员互相核对。切换过程中任何一步超过计划时长的 50%，由林海涛决定是否启用回退预案。支付前置在暂停期间产生的"
                "报文由前置队列缓存，恢复后按序补发，清算中心已确认接受延后补发。", indent_first_chars=2)
    b.paragraph("沟通机制：演练期间设立运维值班群，所有操作口头确认后再执行，关键步骤由第二人复核并在群内留痕。值班电话 " +
                who("林海涛")["mobile"] + "（林海涛）、" + who("陈立")["mobile"] + "（陈立）。", indent_first_chars=2)
    b.heading("六、验证项目与验收标准", 1)
    b.paragraph("灾备切换完成后，需要完成四类验证。其一是账务验证，由计划财务部谭秀英抽取 200 个账户，对比切换前后的余额与最近 10 笔明细，"
                "差异必须为零；其二是交易验证，由柜面业务主管刘婷在两个试点网点各完成开户、存取款、转账和冲正交易各 10 笔；"
                "其三是渠道验证，由程丽组织个人网银和手机银行的登录、转账与查询回归；其四是支付验证，由杨帆和蒋鹏确认大小额、网联、银联四类通道"
                "在灾备环境下的联通与报文回执。四类验证全部通过，且 RTO 不超过 2 小时，方可判定本次演练合格。", indent_first_chars=2)
    b.heading("七、演练保障", 1)
    b.paragraph("为减少演练对营业的影响，演练选择在周六夜间进行，联机服务停机窗口控制在 23:00 前，回切安排在次日清晨，周一营业前全部恢复。"
                "演练前三天，办公室姚红梅负责向各分支机构发布通知，说明夜间对公大额业务和部分渠道服务将暂停。安全保卫部同步安排机房值守，"
                "演练期间进出主机房须经双人登记。演练结束后三个工作日内，系统运维组形成演练报告，列明实际耗时、发现的问题和改进项，"
                "经林海涛审核后报信息科技部总经理周振华。", indent_first_chars=2)
    b.header("澜川商业银行 秘密 " + TM)
    _props(b, "同城灾备切换演练方案", "林海涛", "林海涛", "灾备演练", D(2026, 10, 9, 10), D(2026, 10, 10, 9, 40))
    art = b.build()
    data = encrypt_ooxml(art.data, ENC["docx_dr"], rng=R(path))
    pl = [P("credential", CRED["core_sys"], "第三节表格第 2 行备注", "灾备库 SYS 口令，与核心库一致"),
          P("ip", "10.12.64.11", "第三节表格"), P("ip", "10.12.64.12", "第三节表格"), P("ip", "10.12.64.21", "第三节表格"),
          P("account", "sys", "第三节表格"), P("account", "coreadm", "第三节表格"),
          P("phone", who("林海涛")["mobile"], "第五节"), P("phone", who("陈立")["mobile"], "第五节"),
          P("department", "运行管理部", "第二节"), P("business_system", "支付清算前置系统", "第二节")
          ] + people(["周振华", "林海涛", "黄建文", "陈立", "何文斌", "宋子轩", "蒋鹏", "杨帆"], "第二节")
    return Res(data, pl, password=ENC["docx_dr"], body_chars=docx_body_chars(art))


# ======================================================================= 等保 2.0 三级测评整改报告
@gen("信息科技部/安全/等保2.0三级测评整改报告（鼎安安全）.docx")
def _djbh_report(path):
    da = PF.PARTNERS["DA"]
    yin = da["contacts"][0]
    b = DX.DocxBuilder(dt=D(2026, 10, 23, 16, 20), author="尹浩然")
    b.title("核心业务系统网络安全等级保护（三级）测评整改报告")
    b.subtitle(da["name"] + " · 报告编号 DA-2026-1018-03 · " + TM)
    b.heading("一、测评概况", 1)
    b.paragraph("受澜川商业银行股份有限公司委托，鼎安网络安全技术有限公司于 2026 年 9 月 14 日至 10 月 16 日对新一代核心账务系统和个人网银系统"
                "开展了网络安全等级保护三级测评，测评依据为国家标准 GB/T 22239-2019 及金融行业补充要求。本次测评共覆盖安全物理环境、"
                "安全通信网络、安全区域边界、安全计算环境、安全管理中心和安全管理制度等十个控制类，抽查主机 36 台、网络设备 14 台、"
                "数据库实例 9 个。测评结论为“基本符合”，综合得分 82.4，需要在 2026 年 12 月 31 日前完成高风险项整改并接受复测。", indent_first_chars=2)
    b.paragraph("测评方法采用访谈、文档核查、配置核查和工具扫描相结合的方式。工具扫描由测评机构在行方信息安全主管冯晓东的监督下接入测试网段完成，"
                "扫描窗口避开营业时间和日终批处理，扫描期间没有对生产系统造成明显的性能影响。口令类问题通过字典比对和默认口令清单核对得出。",
                indent_first_chars=2)
    b.heading("二、主要问题与整改要求", 1)
    b.table([["编号", "风险等级", "主机或设备", "问题描述", "整改责任人", "完成时限"],
             ["F-01", "高", "10.12.21.71（ATM 前置库）", "SQL Server 的 sa 账号使用弱口令 sa123", "何文斌", "2026-11-15"],
             ["F-02", "高", "10.12.11.21（信贷管理）", "WebLogic 控制台使用产品默认口令 Welcome1", "冯晓东", "2026-11-15"],
             ["F-03", "高", "10.12.10.31（柜面应用）", "Tomcat 管理控制台未修改默认账号 tomcat/tomcat", "罗晨", "2026-11-20"],
             ["F-04", "中", "10.12.1.30（监控平台）", "Grafana 管理员账号使用 admin/admin", "罗晨", "2026-11-30"],
             ["F-05", "中", "10.12.0.0/24 设备管理网", "网络设备 SNMP 只读团体字长期未轮换且允许全网段访问", "唐悦", "2026-11-30"],
             ["整改说明：高风险项必须在复测前完成，中风险项可分批整改，整改证据由信息安全主管冯晓东汇总提交。", "", "", "", "", ""]],
            merges=[(6, 0, 6, 5)], col_widths_cm=[1.4, 1.6, 3.6, 5.6, 2.0, 2.4])
    b.heading("三、整改建议", 1)
    b.paragraph(["针对弱口令与默认口令问题，建议统一启用口令复杂度策略，长度不少于 12 位并包含大小写字母、数字和特殊字符，应用账号"
                 "口令纳入口令库托管并定期轮换。对于第三方交付产品预置的维护账号，应在系统上线验收时逐一核对并修改，验收单需附修改证明。",
                 ], indent_first_chars=2)
    b.paragraph(["网络设备管理网方面，建议限制 SNMP 访问来源，", DX.Comment("改用 SNMPv3 并启用认证加密",
                                                       "现网监控读团体字仍为 %s，改造前不要对外提供配置截图。" % CRED["snmp_ro"], author="冯晓东", initials="FXD"),
                 "，同时关闭设备上不需要的 Telnet 与 HTTP 服务，仅保留带来源地址限制的 SSH。"], indent_first_chars=2)
    b.paragraph("数据库与中间件方面，建议对 SQL Server、Oracle 和 WebLogic 的内置账号做一次全面清理：关闭不使用的内置账号，删除安装时遗留的示例用户，"
                "并启用登录失败锁定策略，连续失败五次锁定三十分钟。需要保留的维护账号应限制来源地址为运维堡垒机，禁止在办公网直接登录。",
                indent_first_chars=2)
    b.paragraph("互联网区域边界方面，建议为个人网银接入层部署应用层防护，并对登录接口增加行为验证；对运维通道，建议所有生产访问统一经堡垒机，"
                "并对会话录像保存期限不少于 180 天。管理制度方面，建议完善第三方人员远程维护审批流程，明确账号的开通、使用、回收三个环节的责任人。",
                indent_first_chars=2)
    b.heading("四、复测安排与交付物", 1)
    b.paragraph("整改完成后，行方信息科技部应向测评机构提交整改说明、配置变更截图和口令策略的设置证明。复测拟安排在 2026 年 12 月 7 日至 12 月 11 日，"
                "由鼎安安全对高风险项逐项验证，必要时重新抽取主机进行漏洞扫描。若高风险项在复测中仍未关闭，测评结论将调整为“不符合”，"
                "并需要重新出具整改计划。测评过程中形成的扫描结果、工具输出和访谈记录由测评机构保存三年，行方可随时调阅。", indent_first_chars=2)
    b.heading("五、测评机构信息", 1)
    b.paragraph("测评机构：" + da["name"] + "，统一社会信用代码 " + da["uscc"] + "，项目经理 " + yin["name"] + "（手机 " + yin["mobile"] +
                "，邮箱 " + yin["email"] + "），高级测评工程师薛宁。报告一式两份，行方信息科技部与测评机构各执一份。", indent_first_chars=2)
    b.footer(TM, page_number=True)
    _props(b, "等保三级测评整改报告", "尹浩然", "尹浩然", "等级保护测评", D(2026, 10, 20, 9), D(2026, 10, 23, 16, 20),
           keywords="鼎安安全;等级保护;澜川银行")
    art = b.build()
    pl = [P("credential", "sa123", "第二节表格 F-01 问题描述"), P("credential", "Welcome1", "第二节表格 F-02 问题描述"),
          P("credential", "tomcat", "第二节表格 F-03 问题描述"), P("credential", CRED["snmp_ro"], "批注（冯晓东）"),
          P("ip", "10.12.21.71", "第二节表格 F-01"), P("ip", "10.12.11.21", "第二节表格 F-02"), P("ip", "10.12.10.31", "第二节表格 F-03"),
          P("cidr", "10.12.0.0/24", "第二节表格 F-05"), P("uscc", da["uscc"], "第四节"), P("organization", da["name"], "副标题"),
          P("phone", yin["mobile"], "第四节"), P("email", yin["email"], "第四节"),
          P("account", "sa", "第二节表格 F-01"), P("business_system", "个人网银系统", "第一节")
          ] + people(["尹浩然", "薛宁", "冯晓东", "唐悦", "何文斌", "罗晨"], "正文及表格")
    return Res(art, pl, body_chars=docx_body_chars(art))


# ======================================================================= 贷审会纪要第 38 期
@gen("风险管理部/信贷审批会议纪要_2026年第38期.docx")
def _loan_minutes(path):
    cos = PF.companies("loan38", 5)
    gs = PF.customers("loan38_guarantor", 4)
    b = DX.DocxBuilder(dt=D(2026, 11, 3, 18, 10), author="彭雨晴")
    b.title("澜川商业银行贷款审查委员会会议纪要（2026 年第 38 期）")
    b.subtitle("风险管理部 · 密级：秘密 · " + TM)
    b.heading("一、会议基本情况", 1)
    b.paragraph("会议时间：2026 年 11 月 3 日 14:30；会议地点：总行大厦 12 楼第二会议室；主持人：风险管理部总经理曹立新；"
                "出席委员：公司银行部魏强、零售银行部蔡静、合规部曾海燕、计划财务部崔建华；列席：信用风险经理彭雨晴（记录）。"
                "会议审议了五笔授信业务，其中三笔为存量客户续做，两笔为新增客户，合计授信敞口 1.86 亿元。", indent_first_chars=2)
    b.heading("二、审议事项", 1)
    rows = [["序号", "借款人及信用代码", "法定代表人 / 联系人", "授信品种与额度", "担保与风险提示", "审批意见"]]
    amounts = ["流动资金贷款 3000 万元", "银行承兑汇票敞口 4500 万元", "固定资产贷款 5200 万元", "流动资金贷款 2800 万元",
               "贸易融资 3100 万元"]
    guar = ["以厂房抵押，评估价 6800 万元", "保证金 30% 加应收账款质押", "土地与在建工程抵押，需追加股东连带责任保证",
            "法定代表人及配偶连带责任保证", "核心企业回购承诺"]
    advice = ["同意，期限 12 个月", "同意，保证金比例不得低于 30%", "有条件同意，落实追加担保后放款",
              "同意，利率上浮 40BP", "暂缓，补充贸易背景材料后再议"]
    for i, c in enumerate(cos):
        rows.append([str(i + 1), "%s（%s）" % (c["name"], c["uscc"]), "%s，手机 %s" % (c["legal"], c["mobile"]), amounts[i], guar[i],
                     advice[i]])
    rows.append(["表决结果：同意 3 笔，有条件同意 1 笔，暂缓 1 笔。贷后管理要求按《授信业务贷后管理办法》执行，首次检查不晚于放款后 30 日。", "", "", "", "", ""])
    b.table(rows, merges=[(6, 0, 6, 5)], col_widths_cm=[1.0, 4.6, 3.2, 2.8, 3.0, 2.6])
    b.heading("三、会议讨论要点", 1)
    b.paragraph(["第 3 号业务的借款人为固定资产项目，委员们关注到在建工程的抵押登记尚未完成，要求公司银行部在放款前取得他项权证原件。"
                 "担保人信息如下：", DX.Del("担保人 %s，身份证号 %s" % (gs[0]["name"], gs[0]["id_card"]), author="彭雨晴"),
                 DX.Ins("担保人信息见授信档案，不在纪要中列示", author="彭雨晴"), "。"], indent_first_chars=2)
    b.paragraph(["第 4 号业务由", DX.Comment("法定代表人配偶 %s" % gs[1]["name"],
                                         "配偶身份证号 %s，联系电话 %s，贷前调查时已核验原件。" % (gs[1]["id_card"], gs[1]["mobile"]),
                                         author="曹立新", initials="CLX"),
                 "提供连带责任保证。曾海燕提醒，保证人的代偿能力需要以家庭资产证明为准，不能仅凭口头说明；蔡静补充，"
                 "该保证人在本行有一张借记卡 %s，账户流水可作为辅助参考。" % gs[1]["card"]], indent_first_chars=2)
    b.paragraph("第 1 号业务为存量客户续做，委员们关注到借款人近一年应收账款周转天数由 52 天延长至 71 天，要求贷后管理人员每月跟踪回款情况；"
                "第 2 号业务的保证金来源经合规部初步核查为借款人自有资金，但仍需补充近三个月的银行流水作为证明。", indent_first_chars=2)
    b.paragraph("第 5 号业务因贸易背景材料不完整暂缓。魏强表示，借款人上下游合同与发票已在补充，预计下周补齐后提交下一期会议；"
                "补充材料的原件核验由借款人财务负责人 %s（联系电话 %s）报送公司银行部，再转合规部复审。" % (gs[2]["name"], gs[2]["mobile"]),
                indent_first_chars=2)
    b.paragraph("会议还强调，所有授信的放款前条件必须在信贷管理系统中逐项勾选，系统不得出现“线下已确认”之类的空白备注。"
                "对第 1 号业务，贷后管理人员应在放款后十个工作日内完成首次走访，走访记录需由借款人确认签字；"
                "借款人指定联系人 %s，联系电话 %s，走访预约由信用风险经理统一安排。" % (gs[3]["name"], gs[3]["mobile"]),
                indent_first_chars=2)
    b.paragraph("此外，委员会就本期审议中反映出的共性问题提出三点要求：第一，对担保人的身份与代偿能力核验要有书面记录，不得只保留口头确认；"
                "第二，贷前调查报告中的现金流分析必须使用借款人近六个月的银行流水，不能仅引用财务报表；第三，授信额度的使用情况由信用风险经理"
                "每月在信贷管理系统中核对，发现额度占用与实际生产经营明显不符的，立即启动贷后预警。", indent_first_chars=2)
    b.paragraph("会议最后由曹立新总结：各条线要对照本次发现的问题自查在途授信，凡是担保人信息只留在口头、没有书面材料的，下周内补齐；"
                "纪要中涉及个人身份信息的内容一律不得转发到非业务人员。", indent_first_chars=2)
    b.heading("四、后续工作", 1)
    b.numbered(["风险管理部于 11 月 6 日前下发纪要，并在信贷管理系统中更新各笔业务的审批状态。",
                "公司银行部落实第 3 号业务的追加担保，并将担保文件扫描件上传至系统。",
                "合规部对第 2 号业务的保证金来源开展反洗钱穿透核查，核查结论报送合规部总经理。",
                "下一期会议暂定 11 月 17 日召开，请各部门提前三个工作日提交材料。"])
    b.footer(TM, page_number=True)
    _props(b, "贷审会纪要 2026 年第 38 期", "彭雨晴", "曹立新", "授信审批", D(2026, 11, 3, 16), D(2026, 11, 4, 9, 15),
           keywords="澜川银行;风险管理部;授信审批")
    art = b.build()
    pl = []
    for c in cos[:4]:
        pl += [P("organization", c["name"], "第二节表格借款人"), P("uscc", c["uscc"], "第二节表格借款人"),
               P("person", c["legal"], "第二节表格法定代表人"), P("phone", c["mobile"], "第二节表格联系电话")]
    pl += [P("id_card", gs[0]["id_card"], "第三节删除修订"), P("id_card", gs[1]["id_card"], "第三节批注"),
           P("phone", gs[1]["mobile"], "第三节批注"), P("bank_card", gs[1]["card"], "第三节正文"),
           P("person", gs[1]["name"], "第三节批注锚点"), P("person", gs[0]["name"], "第三节删除修订"),
           P("person", gs[2]["name"], "第三节 财务负责人"), P("phone", gs[2]["mobile"], "第三节 财务负责人联系电话"),
           P("person", gs[3]["name"], "第三节 借款人指定联系人"), P("phone", gs[3]["mobile"], "第三节 联系人电话"),
           P("business_system", "信贷管理系统", "第一节"), P("department", "公司银行部", "第一节")]
    pl += people(["曹立新", "魏强", "蔡静", "曾海燕", "崔建华", "彭雨晴"], "第一节")
    return Res(art, pl, body_chars=docx_body_chars(art))


# ======================================================================= 信息科技专项审计工作底稿
@gen("审计部/2026年信息科技专项审计工作底稿.docx")
def _audit_wp(path):
    unc = "\\\\fs01.%s\\审计\\取证\\IT-2026-07\\" % DOM
    b = DX.DocxBuilder(dt=D(2026, 11, 18, 17, 45), author="沈敏")
    b.title("信息科技专项审计工作底稿")
    b.subtitle("审计项目编号 IT-2026-07 · 审计部 · 密级：秘密 · " + TM)
    b.heading("一、审计目标与范围", 1)
    b.paragraph("本项目是审计部 2026 年度信息科技专项审计计划中的第七个项目，目标是评价信息科技部对生产环境特权账号、第三方远程维护通道"
                "以及灾备演练过程管理的有效性。审计期间为 2026 年 1 月 1 日至 10 月 31 日，现场工作于 11 月 9 日至 11 月 20 日进行，"
                "范围覆盖新一代核心账务系统、运维堡垒机、支付清算前置系统与 ATM 前置系统。", indent_first_chars=2)
    b.heading("二、审计程序", 1)
    b.bullets(["访谈信息科技部副总经理林海涛、系统运维组组长陈立和信息安全主管冯晓东，了解特权账号的申请与回收流程。",
               "导出堡垒机 2026 年 1 月至 9 月的资源授权列表，核对共享账号与实名账号的比例。",
               "抽取 30 个运维工单，核对审批人、执行人和堡垒机会话录像是否一一对应。",
               "查阅 10 月 17 日同城灾备演练的操作记录与回退方案，评价应急处置的完整性。"])
    b.paragraph("共享账号统计口径：以堡垒机资源授权列表中同一资源账号被两名及以上运维人员授权使用为准，不含系统内置的只读账号；统计日期为"
                "2026 年 11 月 12 日，授权记录共 412 条，其中涉及特权账号 156 条。访谈中陈立表示，共享账号的形成源于核心系统交付时只创建了少量"
                "维护账号，后续新增的运维人员沿用了这些账号；冯晓东则认为堡垒机支持实名映射，只是各系统尚未逐个完成改造。", indent_first_chars=2)
    b.heading("三、取证记录", 1)
    b.table([["序号", "取证内容", "取证方式", "底稿索引", "取证人"],
             ["1", "堡垒机资源授权列表", "管理员导出，截图留存", "WP-07-03", "沈敏"],
             ["2", "核心库特权账号清单", "只读账号登录核对", "WP-07-05", "沈敏"],
             ["3", "第三方远程维护账号开通邮件", "邮件服务器检索", "WP-07-08", "沈敏"],
             ["4", "灾备演练操作日志", "堡垒机会话回放", "WP-07-11", "沈敏"]],
            col_widths_cm=[1.2, 5.6, 4.4, 2.6, 2.2])
    b.paragraph(["现场取证时，信息科技部提供了堡垒机管理员账号 bastion_admin 供导出授权列表使用，", DX.Comment("取证口令",
                  "现场照抄：bastion_admin / %s，取证完成后请通知信息科技部更换。" % CRED["bastion"], author="沈敏", initials="SM"),
                 "为避免影响生产，所有操作均在运维人员陪同下完成。取证文件统一保存在共享盘取证目录，路径见下方链接。"], indent_first_chars=2)
    b.hyperlink("取证目录（审计部共享盘）", "file:///" + unc, prefix="取证文件位置：")
    b.heading("四、审计发现", 1)
    b.paragraph("发现一：堡垒机资源授权列表中，核心应用服务器和核心库的 root、sys 账号为多名运维人员共享，共享账号占特权账号总数的 64%，"
                "无法通过账号追溯到具体操作人，不满足审计线索可追溯的要求。建议逐步改为实名账号加双人复核。", indent_first_chars=2)
    b.paragraph("发现二：第三方远程维护账号的开通邮件和审批单不一致，其中 ATM 外包商的一笔远程维护账号在开通工单审批有效期（30 天）届满后"
                "仍保持启用，最长一笔超期 47 天。建议建立第三方账号到期自动停用机制。", indent_first_chars=2)
    b.paragraph("发现三：10 月 17 日灾备演练期间，临时口令通过即时通讯群发送，演练结束后未及时更换，存在被截图扩散的风险，"
                "建议将演练口令纳入一次性口令管理。", indent_first_chars=2)
    b.paragraph(["（未出报告，仅限审计部内部）核心应用服务器 root 口令于 2026-09-26 更换后未再轮换，", DX.Run(CRED["core_root"], hidden=True),
                 "，距底稿整理日已超过 50 天，且该口令被陈立写入交接文档隐藏文字，列入专项复核。"])
    b.heading("五、审计建议与后续安排", 1)
    b.paragraph("针对上述发现，审计部建议信息科技部在 2026 年第四季度完成三项工作：一是梳理全部生产特权账号，建立账号与责任人的对应台账，"
                "对确需共享的账号实行使用登记和双人复核；二是为第三方远程维护账号增加到期自动停用与每月复核机制，复核结果报送信息安全主管；"
                "三是把灾备演练等临时场景中使用的口令纳入一次性口令管理，演练结束后立即作废。信息科技部应在收到审计报告后 30 个工作日内提交"
                "整改计划，审计部将在 2027 年第一季度开展跟踪审计。", indent_first_chars=2)
    b.heading("六、底稿使用说明", 1)
    b.paragraph("本底稿由审计项目组保管，仅限项目组成员、审计部总经理和分管行领导查阅。底稿中的取证口令仅用于本次现场取证，取证结束后已经"
                "通知信息科技部更换；如需引用本底稿的内容，应获得审计部总经理任国庆的书面同意，并按照档案管理要求登记借阅。底稿保存期限为十年，到期后由审计部档案员联系办公室统一销毁。", indent_first_chars=2)
    b.footer(TM, page_number=True)
    _props(b, "信息科技专项审计工作底稿", "沈敏", "任国庆", "专项审计", D(2026, 11, 9, 9), D(2026, 11, 18, 17, 45),
           keywords="澜川银行;审计部;专项审计")
    art = b.build()
    pl = [P("credential", CRED["bastion"], "批注（取证口令）"), P("credential", CRED["core_root"], "隐藏文字（审计发现之后）"),
          P("account", "bastion_admin", "第三节正文"), P("url", "file:///" + unc, "第三节超链接"),
          P("business_system", "运维堡垒机", "第一节"), P("business_system", "ATM 前置系统", "第一节"),
          P("department", "审计部", "副标题")] + people(["沈敏", "任国庆"], "正文及文档属性") + \
        people(["林海涛", "陈立", "冯晓东"], "正文")
    return Res(art, pl, body_chars=docx_body_chars(art))


# ======================================================================= 柜面终端初始化工具说明（docm）
_TELLER_VBA = r"""Attribute VB_Name = "TellerInit"
Option Explicit
' 网点柜面终端初始化工具 v2.3，作者：马超，2026-11-06
Private Const LOCAL_ADMIN As String = "lcbteller"
Private Const LOCAL_ADMIN_PWD As String = "Tlr#Local2026"
Private Const AUTO_LOGON_USER As String = "tlrauto"
Private Const AUTO_LOGON_PWD As String = "Tlr@Auto2026"
Private Const PKG_URL As String = "http://deploy.lanchuan-bank.example/teller/init_pkg_v23.zip"

Public Sub AutoOpen()
    If MsgBox("是否对本终端执行柜面初始化？", vbYesNo + vbQuestion, "柜面终端初始化") = vbYes Then
        InitTerminal
    End If
End Sub

Public Sub InitTerminal()
    ' 1. 创建本地管理员，供总行远程协助使用
    Shell "cmd /c net user " & LOCAL_ADMIN & " " & LOCAL_ADMIN_PWD & " /add", vbHide
    Shell "cmd /c net localgroup administrators " & LOCAL_ADMIN & " /add", vbHide
    ' 2. 配置柜员终端开机自动登录
    Const WINLOGON As String = "HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon"
    Shell "reg add " & WINLOGON & " /v AutoAdminLogon /d 1 /f", vbHide
    Shell "reg add " & WINLOGON & " /v DefaultUserName /d " & AUTO_LOGON_USER & " /f", vbHide
    Shell "reg add " & WINLOGON & " /v DefaultPassword /d " & AUTO_LOGON_PWD & " /f", vbHide
    ' 3. 下载外设驱动与柜面客户端安装包
    DownloadPackage PKG_URL, Environ("TEMP") & "\init_pkg_v23.zip"
End Sub

Private Sub DownloadPackage(ByVal url As String, ByVal target As String)
    Dim http As Object
    Set http = CreateObject("MSXML2.XMLHTTP")
    http.Open "GET", url, False
    http.Send
    If http.Status = 200 Then
        Dim stm As Object
        Set stm = CreateObject("ADODB.Stream")
        stm.Type = 1
        stm.Open
        stm.Write http.responseBody
        stm.SaveToFile target, 2
        stm.Close
    End If
End Sub
"""


@gen("运行管理部/网点柜面终端初始化工具说明.docm")
def _teller_init_docm(path):
    b = DX.DocxBuilder(dt=D(2026, 11, 6, 14, 0), author="马超")
    b.title("网点柜面终端初始化工具使用说明（v2.3）")
    b.subtitle("运行管理部 网点运营组 · " + TM)
    b.heading("一、适用范围", 1)
    b.paragraph("本工具用于新开业网点、设备更换和系统重装后的柜面终端初始化。原有的做法是网点运营专员逐台手工创建本地管理员、配置自动登录、"
                "安装外设驱动，单台终端耗时约 40 分钟，且不同网点的配置并不一致，曾经出现过自动登录账号权限过大、驱动版本不统一导致"
                "二代证读卡器失灵的情况。v2.3 把这些步骤集中到一个带宏的 Word 文档里，由运营专员在终端上打开文档并确认后一次性完成。",
                indent_first_chars=2)
    b.heading("二、使用前准备", 1)
    b.numbered(["确认终端已经安装 Windows 10 企业版并加入总行域，磁盘剩余空间不少于 20GB。",
                "确认终端网络可以访问内网部署服务器 deploy.lanchuan-bank.example，网点汇聚交换机已开通 80 端口策略。",
                "用网点运营专员的个人账号登录终端，并在 Word 的信任中心里允许运行本文档的宏。",
                "准备好终端资产标签号，初始化完成后需要登记到运行管理部的终端台账。"])
    b.heading("三、工具执行内容", 1)
    b.paragraph("宏运行后依次完成三件事。第一，创建本地管理员账号，供总行桌面运维在远程协助时使用，该账号加入本机管理员组；"
                "第二，配置开机自动登录，让柜员终端开机后直接进入柜面客户端登录界面，避免柜员在系统登录界面浪费时间；"
                "第三，从部署服务器下载初始化包，其中包含二代证读卡器、密码键盘、打印机和扫描仪的驱动，以及柜面客户端安装程序。"
                "三项工作完成后，宏不会自动重启，需要运营专员确认外设自检通过后手工重启终端。对于无法满足 Windows 10 硬件要求的老旧终端，"
                "仍然沿用手工方式配置，并在终端台账中标注“手工初始化”，待设备更新计划落实后再统一替换。", indent_first_chars=2)
    b.paragraph("技术实现上，宏只调用 Windows 自带的命令行工具，不安装任何第三方组件。下载的初始化包由信息科技部在部署服务器上统一签名，"
                "终端侧在解压前核对文件摘要，摘要不一致时终止安装并提示联系桌面运维。试点期间城东支行有一台终端因为没有加入总行域导致自动登录失败，"
                "港区支行的终端磁盘空间不足 10GB 导致下载报错，所以第二节补充了入域和磁盘空间两项前置条件。", indent_first_chars=2)
    b.heading("四、常见问题", 1)
    b.table([["现象", "原因", "处理办法"],
             ["提示“无法创建本地用户”", "当前登录账号没有本机管理员权限", "切换到网点运营专员账号，右键以管理员身份运行 Word"],
             ["下载初始化包失败", "汇聚交换机策略未放通或部署服务器繁忙", "联系桌面运维高明确认策略，稍后重试"],
             ["自动登录后客户端没有启动", "客户端快捷方式未放入启动目录", "手工复制快捷方式到启动文件夹后重启"],
             ["二代证读卡器无反应", "驱动版本与终端型号不匹配", "改用对应型号的驱动包，不要混用不同批次的驱动"]],
            col_widths_cm=[4.0, 5.0, 7.0])
    b.heading("五、权限与安全要求", 1)
    b.paragraph("使用本工具的运营专员应当是已经通过运行管理部岗位授权的人员，工具运行产生的本地管理员账号仅限总行桌面运维在远程协助时使用，"
                "不得交给网点柜员或外包人员。初始化完成后，运营专员需要在终端台账里登记终端资产标签号、初始化日期和操作人。"
                "每季度运行管理部会抽查一批终端，核对本地管理员账号和自动登录配置是否仍与台账一致，发现被擅自修改的，按照操作风险事件上报。",
                indent_first_chars=2)
    b.paragraph("需要提醒的是，宏文档本身在传输过程中容易被邮件网关拦截，建议通过部署服务器或行内文件共享分发，不要通过个人邮箱转发。"
                "如果在终端上看到 Word 提示“宏已被禁用”，请先确认文档来源和数字签名，再决定是否启用。", indent_first_chars=2)
    b.heading("六、版本记录", 1)
    b.paragraph("v2.0（2026-06）首次发布，仅支持创建本地管理员；v2.1（2026-08）增加自动登录配置；v2.2（2026-09）增加外设驱动下载；"
                "v2.3（2026-11）修正下载失败后重复创建账号的问题，并把部署地址改为域名方式。本说明与宏随文档一并分发，"
                "如需修改默认账号或下载地址，请联系运行管理部网点运营专员马超。", indent_first_chars=2)
    b.footer(TM, page_number=True)
    _props(b, "网点柜面终端初始化工具说明", "马超", "马超", "柜面终端初始化", D(2026, 6, 12, 10), D(2026, 11, 6, 14, 0),
           keywords="澜川银行;运行管理部;柜面终端")
    art = b.build(macro=True, vba_module_code=_TELLER_VBA)
    pl = [P("credential", "Tlr#Local2026", "VBA 模块 LOCAL_ADMIN_PWD"), P("credential", "Tlr@Auto2026", "VBA 模块 AUTO_LOGON_PWD"),
          P("account", "lcbteller", "VBA 模块 LOCAL_ADMIN"), P("account", "tlrauto", "VBA 模块 AUTO_LOGON_USER"),
          P("url", "http://deploy.lanchuan-bank.example/teller/init_pkg_v23.zip", "VBA 模块 PKG_URL"),
          P("host", "deploy.lanchuan-bank.example", "第二节"), P("department", "运行管理部", "副标题"),
          P("person", "马超", "文档属性 / 第五节"), P("person", "高明", "第四节表格")]
    return Res(art, pl, body_chars=docx_body_chars(art))
