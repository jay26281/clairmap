"""Word / PowerPoint / Word 97 / RTF / OpenDocument 文字与演示 / OFD：割接方案、交接、审批单、护网方案、接口规范、故障报告等。"""
from __future__ import annotations

from fmtkit import ids
from fmtkit import images as IMG
from fmtkit import ooxml_encrypt, worddoc
from fmtkit.odf import make_odp, make_odt
from fmtkit.ofd import make_ofd
from fmtkit.ooxml import docx as Dx
from fmtkit.ooxml.pptx import PptxBuilder
from fmtkit.rtf import make_rtf

from ._util import MARK, P, dt, staff_plants

HW_DOCX = "网络安全/2026年护网行动防守方案（加密）.docx"
HW_DOCX_PW = "Hw#Fs2026-0801"


def build(c, ctx):
    _cutover_plan(c, ctx)
    _aaa_handover(c, ctx)
    _dedicated_line_docm(c, ctx)
    _hw_plan_encrypted(c, ctx)
    _rnv_interface(c, ctx)
    _dns_incident(c, ctx)
    _quality_pptx(c, ctx)
    _upf_pptx(c, ctx)
    _idc_kickoff_pptm(c, ctx)
    _legacy_doc(c, ctx)
    _sp_contract_rtf(c, ctx)
    _marathon_odt(c, ctx)
    _hall_training_odp(c, ctx)
    _antifraud_ofd(c, ctx)


# ---------------------------------------------------------------------------------------------- docx
def _cutover_plan(c, ctx):
    rel = "割接方案/2026年10月高新区BRAS扩容割接实施方案（V3）.docx"
    DV, S, N = ctx.DEVICES, ctx.SYS, ctx.NET
    au, rv = ctx.person("程子昂"), ctx.person("杜国梁")
    V = ctx.VENDOR["澄峰网络"]
    b = Dx.DocxBuilder(author=au["name"], dt=dt(10, 9, 15))
    b.title("高新区 BRAS 扩容割接实施方案")
    b.subtitle("V3 · 网络运维中心宽带接入组 · 割接窗口 2026-10-17 00:30—05:30 · " + MARK)
    b.heading("一、割接背景", 1)
    b.paragraph("高新区宽带用户自 2025 年底千兆套餐推广以来增长明显，现网 BRAS %s 的在线会话峰值已达 4.1 万，"
                "接近单板会话规格上限，晚高峰 PPPoE 拨号成功率在 9 月下降到 97.6%%，投诉工单主要集中在“拨号 691”"
                "和“拨号后无法上网”两类。为保障年底流量高峰，网络运维中心决定新增一块业务板并将高新区 OLT 上联"
                "从单链路改为 Eth-Trunk 双链路，同时将 RADIUS 认证由单台 AAA 服务器改为主备两台。"
                % DV["bras"]["name"], indent_first_chars=2)
    b.paragraph("本方案由宽带接入组程子昂编写，经网络运维中心主任杜国梁审核，IT 支撑中心 AAA 平台管理员韩旭、"
                "客户服务中心、网络安全部会签。割接涉及用户约 3.8 万户，属于二级割接，需提前 72 小时在 ITSM 系统"
                "提交变更单并经分公司分管领导审批，割接前 24 小时由客服中心向受影响用户群发短信告知。",
                indent_first_chars=2)
    b.heading("二、割接范围与现网情况", 1)
    b.paragraph("割接涉及 1 台 BRAS、1 台汇聚交换机、3 台 OLT 和 2 台 AAA 服务器。现网设备管理地址统一规划在管理网 "
                "%s 的 Loopback 段，宽带用户公网地址池为 %s，割接前后地址池不变。" % (N["loopback"], N["bras_pool"]),
                indent_first_chars=2)
    b.table([
        ["设备类别", "设备名称", "管理地址", "割接动作", "现场责任人"],
        ["接入层", DV["olt"]["name"], DV["olt"]["ip"], "上联改 Eth-Trunk", "程子昂"],
        ["", "CL-GX-OLT-04", "172.22.0.34", "上联改 Eth-Trunk", "程子昂"],
        ["", "CL-GX-OLT-05", "172.22.0.35", "仅核对配置", "邢立"],
        ["汇聚层", DV["agg"]["name"], DV["agg"]["ip"], "新增 Eth-Trunk 10", "苏婉清"],
        ["业务控制层", DV["bras"]["name"], DV["bras"]["ip"], "新增业务板、改 RADIUS 组", "程子昂"],
        ["认证层", S["aaa"]["host"], S["aaa"]["ip"], "主用不变", "韩旭"],
        ["", "aaa02." + ctx.D, "10.131.30.11", "新增为备用", "韩旭"],
    ], merges=[(1, 0, 3, 0), (6, 0, 7, 0)], col_widths_cm=[2.4, 3.6, 2.8, 4.0, 2.2])
    b.paragraph("现网 BRAS 与 AAA 之间只配置了一个 RADIUS 服务器组 rad-gx，认证端口 1812、计费端口 1813，"
                "主用服务器为 %s。割接后新增服务器组 rad-gx-v2，主用 %s、备用 10.131.30.11，"
                "检测周期 10 秒、连续 3 次无响应切换。" % (S["aaa"]["ip"], S["aaa"]["ip"]), indent_first_chars=2)
    b.heading("三、关键配置变更", 1)
    b.paragraph([
        "BRAS 侧新增的 RADIUS 服务器组沿用现网共享密钥，",
        Dx.Comment(Dx.Run("密钥由 AAA 平台管理员提供并在割接当晚现场录入"),
                   "当前 rad-gx 的共享密钥是 %s，两台 AAA 的 clients.conf 都要同步加 BRAS 新业务板的地址；"
                   "密钥明年等保整改再换。" % ctx.PW["radius"], author="韩旭", initials="HX", dt=dt(10, 10, 11)),
        "，不得在 ITSM 变更单附件中明文记录。",
    ], indent_first_chars=2)
    b.paragraph([
        "汇聚交换机新增 Eth-Trunk 10 的成员口为 XGE1/0/47、XGE1/0/48，三层接口地址由原方案的 ",
        Dx.Del("172.22.0.34", author=rv["name"], dt=dt(10, 12, 9, 40)),
        Dx.Ins("172.22.0.25", author=rv["name"], dt=dt(10, 12, 9, 40)),
        "/30 调整（原地址与 CL-GX-OLT-04 的管理口地址冲突），对端为 BRAS 子接口。设备登录统一走 TACACS+ 服务器 %s，"
        "TACACS 不可用时使用本地应急账号 netops。" % ctx.DEVICES["tacacs"]["ip"],
    ], indent_first_chars=2)
    b.heading("四、割接步骤", 1)
    b.table([
        ["序号", "时间", "操作", "执行人", "检查点", ""],
        ["", "", "", "", "成功标准", "失败处理"],
        ["1", "00:30", "割接前检查：在线用户数、地址池利用率、AAA 认证成功率截图留存", "冯雅琴", "数据已截图", "—"],
        ["2", "00:50", "BRAS 插入新业务板并加载配置", "澄峰网络 " + V["contact"], "板卡 Normal", "拔板回退"],
        ["3", "01:30", "汇聚交换机新增 Eth-Trunk 10，OLT-03/04 上联逐台迁移", "苏婉清、程子昂", "OLT 上线、光功率正常",
         "恢复原上联"],
        ["4", "02:40", "BRAS 切换 RADIUS 服务器组为 rad-gx-v2", "程子昂、韩旭", "拨号测试 20 户成功", "改回 rad-gx"],
        ["5", "03:30", "用户分批强制下线重拨（每批 2000 户）", "程子昂", "在线数恢复到割接前 95%", "暂停下线"],
        ["6", "05:00", "全面拨测、投诉监控，填写割接报告", "冯雅琴、蔡明轩", "投诉不超过 5 张", "升级值班领导"],
    ], merges=[(0, 4, 0, 5), (0, 0, 1, 0), (0, 1, 1, 1), (0, 2, 1, 2), (0, 3, 1, 3)],
        col_widths_cm=[1.2, 1.4, 6.0, 2.6, 2.6, 2.2])
    b.heading("五、回退方案", 1)
    b.paragraph("任一步骤失败且 20 分钟内无法定位原因时，由现场总指挥杜国梁决定回退。回退顺序与割接顺序相反："
                "先将 BRAS 的 RADIUS 服务器组改回 rad-gx，再将 OLT 上联恢复为单链路，最后拔出新业务板。"
                "回退完成后需重新拨测 20 户，并在 ITSM 变更单中记录回退原因。回退时间预计 40 分钟，"
                "必须在 05:30 前完成，确保早高峰前业务恢复。", indent_first_chars=2)
    b.heading("六、风险评估", 1)
    b.bullets(["新业务板软件版本与主控板不一致可能导致板卡反复重启，割接前一周已由澄峰网络在实验局验证。",
               "RADIUS 服务器组切换瞬间可能出现批量认证失败，需提前通知客服中心话务台准备统一解释口径。",
               "OLT 上联迁移期间约 6 分钟断网，涉及高新区 112 家政企专线客户中的 9 家，需逐一电话告知。",
               "备用 AAA 服务器 aaa02 首次承载生产流量，数据库同步延迟需在割接前确认低于 1 秒。"])
    b.heading("七、通知与保障", 1)
    b.paragraph("割接期间网管中心值班长冯雅琴负责全程监控 OMC 告警和投诉工单，网络安全部安排一人值守防火墙与日志审计。"
                "割接资料、配置脚本和割接前后数据截图统一归档到网络运维中心共享目录，访问需使用域账号。",
                indent_first_chars=2)
    b.hyperlink("割接资料目录", "file:///\\\\fs01.corp.jiuyu-telecom.example\\网络运维中心\\割接\\2026-10-17-BRAS\\",
                prefix="共享目录：")
    b.hyperlink("ITSM 变更单 CHG-2026-10-0412", "https://itsm.jiuyu-telecom.example/change/CHG-2026-10-0412",
                prefix="变更单：")
    b.paragraph("应急联系人：程子昂 %s；杜国梁 %s；澄峰网络 %s %s。"
                % (au["mobile"], rv["mobile"], V["contact"], V["mobile"]))
    b.header("%s 网络运维中心 内部资料 %s" % (ctx.ORG["branch"], MARK))
    b.footer(MARK, page_number=True)
    b.properties(title="高新区BRAS扩容割接实施方案V3", subject="BRAS 扩容割接", author=au["name"],
                 last_modified_by=rv["name"], company=ctx.ORG["branch"], manager=rv["name"],
                 keywords="割接;BRAS;RADIUS;" + MARK, description="二级割接，2026-10-17 窗口",
                 category="割接方案", revision=9, custom={"变更单号": "CHG-2026-10-0412", "密级": "内部"})
    b.attached_template("https://templates.jiuyu-telecom.example/office/jy-cutover-plan.dotx")
    art = b.build()
    c.add(rel, art, fmt="docx",
          scenario="网络运维中心宽带接入工程师程子昂 2026 年 10 月为高新区 BRAS 扩容编写的割接方案 V3，"
                   "AAA 管理员韩旭在批注里写出了现网 RADIUS 共享密钥，主任杜国梁审核时修订了汇聚口地址",
          planted=[P("credential", ctx.PW["radius"], "批注（韩旭，10 月 10 日）", "BRAS 与 AAA 之间的 RADIUS 共享密钥"),
                   P("ip", "172.22.0.25", "第三节插入修订"), P("ip", "172.22.0.34", "第三节删除修订（与 OLT-04 管理口冲突的旧地址）"),
                   P("host", DV["bras"]["name"], "第二节表格"), P("ip", DV["bras"]["ip"], "第二节表格"),
                   P("host", DV["olt"]["name"], "第二节表格"), P("ip", S["aaa"]["ip"], "第二节正文"),
                   P("cidr", N["bras_pool"], "第二节正文"), P("cidr", N["loopback"], "第二节正文"),
                   P("account", "netops", "第三节正文"), P("ip", ctx.DEVICES["tacacs"]["ip"], "第三节正文"),
                   P("phone", au["mobile"], "第七节应急联系人"), P("phone", V["mobile"], "第七节应急联系人"),
                   P("url", "https://templates.jiuyu-telecom.example/office/jy-cutover-plan.dotx", "settings.xml 远程模板"),
                   P("url", "https://itsm.jiuyu-telecom.example/change/CHG-2026-10-0412", "超链接"),
                   P("organization", ctx.ORG["branch"], "文档属性 Company"),
                   P("person", rv["name"], "文档属性 Manager / 修订作者")],
          risks=["plaintext_credential", "sensitive_hidden_content", "external_reference_honeytoken",
                 "privileged_account_exposure"],
          features=["comment", "revision", "merged_cells", "multi_row_header", "doc_properties", "external_template",
                    "unc_path"])


def _radtest_shot(ctx):
    A = ctx.SYS["aaa"]
    return IMG.terminal_screenshot([
        ("[root@aaa01 ~]#", "systemctl status radiusd | head -3",
         ["● radiusd.service - FreeRADIUS multi-protocol policy server",
          "   Active: active (running) since Tue 2026-04-14 02:11:07 CST"]),
        ("[root@aaa01 ~]#", "radtest gx_test01 Gx#Test2026 127.0.0.1 0 testing123",
         ["Sent Access-Request Id 214 from 0.0.0.0:41532 to 127.0.0.1:1812",
          "Received Access-Accept Id 214 from 127.0.0.1:1812"]),
        ("[root@aaa01 ~]#", "mysql -uradius -p -e 'select count(*) from radacct'",
         ["count(*)", "48211735"]),
    ], title="root@%s - 运维会话" % A["host"].split(".")[0], fmt="png", theme="linux", width=900, min_rows=13)


def _aaa_handover(c, ctx):
    rel = "交接/AAA认证计费平台运维交接说明（曹文博→韩旭）.docx"
    A = ctx.SYS["aaa"]
    a, bp = ctx.person("曹文博"), ctx.person("韩旭")
    shot = _radtest_shot(ctx)
    b = Dx.DocxBuilder(author=a["name"], dt=dt(4, 20, 16))
    b.title("AAA / RADIUS 认证计费平台运维交接说明")
    b.subtitle("IT 支撑中心 · 交接人 %s · 接收人 %s · %s" % (a["name"], bp["name"], MARK))
    b.heading("1. 交接背景", 1)
    b.paragraph("本人 2026 年 5 月起借调至分公司 5G 消息平台项目组，为期半年。AAA / RADIUS 认证计费平台的日常运维、"
                "BRAS 侧 RADIUS 客户端新增、计费话单核对和故障处理工作，自 4 月 21 日起由系统管理员韩旭接手。"
                "交接期间本人仍保留平台只读权限，遇到重大故障可电话协助，但所有变更由接收人执行。", indent_first_chars=2)
    b.paragraph("平台承载全分公司宽带 PPPoE、IPoE 和 WLAN 热点认证，日均认证请求约 210 万次、计费请求约 860 万次，"
                "radacct 表滚动保留 180 天，超过部分由夜间任务归档到 BOSS 计费系统用于话单核对。", indent_first_chars=2)
    b.heading("2. 服务器与组件", 1)
    b.table([
        ["组件", "主机 / 地址", "说明"],
        ["FreeRADIUS 主用", "%s / %s" % (A["host"], A["ip"]), "认证 1812、计费 1813，CentOS 7"],
        ["FreeRADIUS 备用", "aaa02.%s / 10.131.30.11" % ctx.D, "10 月 BRAS 割接后承载生产流量"],
        ["后端数据库", "aaa-db01 / 10.131.30.15", "MySQL 5.7 主从，库名 radius"],
        ["Portal 服务器", "portal.%s / 10.131.30.20" % ctx.D, "WLAN 热点 Web 认证"],
        ["计费话单归档", "billing.%s" % ctx.D, "每日 01:30 由 ETL 拉取"],
    ], col_widths_cm=[3.2, 6.0, 6.0])
    b.heading("3. 账号与口令", 1)
    b.paragraph(["服务器 root 口令已录入堡垒机托管，接收人通过堡垒机登录，不再单独告知。后端数据库应用账号为 radius，",
                 "FreeRADIUS 的 sql 模块和 Portal 服务器都以该账号连接数据库。",
                 Dx.Run("（radius 账号口令 %s，sql 模块配置文件 /etc/raddb/mods-available/sql 里也是明文，"
                        "交接后请和网络安全部约时间一起改。）" % A["pw"], hidden=True),
                 "口令已当面告知接收人。"], indent_first_chars=2)
    b.paragraph("BRAS 与 AAA 之间的共享密钥在 clients.conf 中按 NAS 地址分别配置，目前高新区、开发区、老城区三台 BRAS "
                "使用同一个密钥，属于等保测评中提出的整改项，计划在 10 月割接时一并处理。拨测账号 gx_test01 仅用于"
                "割接和故障拨测，不绑定任何套餐，使用后应在 BOSS 中确认其没有产生计费话单。", indent_first_chars=2)
    b.heading("4. 日常巡检", 1)
    b.numbered(["每日 8:30 检查 radiusd 服务状态与认证成功率（截图如下），成功率低于 99% 立即排查。",
                "每日检查 MySQL 主从延迟，超过 5 秒通知计费数据库管理员费俊岭。",
                "每周一核对 radacct 表前一周的会话数与 BOSS 宽带计费话单数，差异超过 0.1% 时出具差异清单。",
                "每月第一个工作日检查 clients.conf 中的 NAS 清单是否与网管中心的 BRAS 台账一致。"])
    b.image(shot.data, width_cm=14, descr="AAA 主用服务器命令行截图", caption="图 1 radiusd 服务状态与拨测结果")
    b.heading("5. 常见故障处理", 1)
    b.paragraph("用户大面积报“拨号 691”时，先看认证日志中拒绝原因是否为 Bad password：若集中在某一 BRAS，多为共享密钥"
                "不一致或 BRAS 上 RADIUS 服务器组配置被改动；若分布在各区，多为后端数据库连接池耗尽，可在 radiusd "
                "日志中搜索 rlm_sql 关键字确认，必要时重启 radiusd（重启约 8 秒，期间认证请求会被 BRAS 重发）。",
                indent_first_chars=2)
    b.paragraph("计费话单缺失一般由计费包丢失或 BRAS 时钟漂移导致，处理时先核对 BRAS 的 NTP 状态，再在 radacct "
                "中按 NAS 地址统计缺口时段，最后向 BOSS 计费提交补录申请，不得直接修改 radacct 表数据。",
                indent_first_chars=2)
    b.heading("6. 遗留事项", 1)
    b.bullets(["备用服务器 aaa02 的 Portal 证书 11 月 30 日到期，续期申请已提交网络安全部。",
               "老城区 BRAS 仍有 312 个静态 IP 专线用户走 RADIUS 下发地址，需与政企事业部核对是否仍在网。",
               "radacct 归档脚本在 3 月曾两次因磁盘满中断，已扩容但未加告警，接收人需在监控平台补告警项。"])
    b.paragraph("交接人：%s（工号 %s，手机 %s）    接收人：%s（工号 %s，手机 %s）    见证：沈立群"
                % (a["name"], a["emp_id"], a["mobile"], bp["name"], bp["emp_id"], bp["mobile"]))
    b.header("IT 支撑中心内部交接资料 " + MARK)
    b.footer(MARK, page_number=True)
    b.properties(title="AAA认证计费平台运维交接说明", author=a["name"], last_modified_by=a["name"],
                 company=ctx.ORG["branch"], keywords="AAA;RADIUS;交接;" + MARK, description="交接日期 2026-04-21")
    art = b.build()
    c.add(rel, art, fmt="docx",
          scenario="IT 支撑中心 AAA 平台管理员曹文博 2026 年 4 月借调前写给韩旭的交接说明，隐藏文字里留了 RADIUS 后端"
                   "数据库口令，截图里有拨测账号口令",
          planted=[P("credential", A["pw"], "第 3 节隐藏文字", "RADIUS 后端 MySQL radius 账号口令"),
                   P("account", A["admin"], "第 3 节正文"),
                   P("credential", "Gx#Test2026", "图 1 截图 radtest 命令", "宽带拨测账号 gx_test01 口令"),
                   P("account", "gx_test01", "第 3 节正文 / 截图"),
                   P("host", A["host"], "第 2 节表格"), P("ip", "10.131.30.15", "第 2 节表格"),
                   P("person", bp["name"], "副标题"), P("phone", a["mobile"], "签字栏"), P("phone", bp["mobile"], "签字栏"),
                   P("business_system", A["name"], "标题"), P("person", "费俊岭", "第 4 节")],
          risks=["plaintext_credential", "privileged_account_exposure", "sensitive_hidden_content", "password_reuse"],
          features=["hidden_text", "embedded_image_ocr", "doc_properties"],
          ocr_text=shot.meta["ocr_lines"])


def _dedicated_line_docm(c, ctx):
    rel = "政企专线/政企互联网专线开通审批单-北枢云-202608.docm"
    V = ctx.VENDOR["北枢云"]
    am, pm = ctx.person("戚丽娜"), ctx.person("齐浩然")
    b = Dx.DocxBuilder(author=am["name"], dt=dt(8, 12, 10))
    b.title("政企互联网专线开通审批单")
    b.subtitle("编号 ZQ-ZX-2026-0812-07 · " + MARK)
    b.paragraph("根据分公司《政企专线业务开通管理办法》，互联网专线开通须经客户经理发起、售前工程师勘察、网络运维中心"
                "资源核查、网络安全部备案四个环节，一单一线。本单为北枢云计算有限公司数据中心出口扩容新增的 "
                "1 条 10G 互联网专线，客户同时托管 IDC 机柜 24 个，按战略客户流程优先办理。", indent_first_chars=2)
    b.table([
        ["客户信息", "", "", ""],
        ["客户名称", V["name"], "统一社会信用代码", V["uscc"]],
        ["联系人", V["contact"], "手机", V["mobile"]],
        ["装机地址", "沧澜市高新区云谷大道 9 号北枢云数据中心 3 号楼", "", ""],
        ["业务信息", "", "", ""],
        ["带宽", "10Gbps 对称", "接入方式", "裸光纤直连 IDC 汇聚"],
        ["公网地址", "203.0.113.96/28（16 个）", "IPv6", "2001:db8:131:96::/64"],
        ["路由方式", "BGP 对接，客户 AS 64601", "SLA", "可用率 99.95%，故障 4 小时恢复"],
    ], merges=[(0, 0, 0, 3), (4, 0, 4, 3), (3, 1, 3, 3)], col_widths_cm=[3.0, 5.4, 3.2, 4.4])
    b.heading("售前勘察意见（政企事业部填写）", 2)
    b.paragraph("客户机房与本分公司高新区 IDC 汇聚机房直线距离 1.8 公里，现有 48 芯管道光缆剩余 12 芯可用，"
                "无需新建管线。客户侧由其自有边界路由器以 BGP 方式对接本方 IDC 出口防火墙后的 PE，"
                "本方仅宣告默认路由，客户宣告 203.0.113.96/28，前缀上限 32 条。", indent_first_chars=2)
    b.heading("资源核查与开通信息（网络运维中心填写）", 2)
    b.paragraph("对接端口：%s 的 TenGigabitEthernet0/0/2，互联地址 203.0.113.120/30（本端 203.0.113.121，"
                "客户侧 203.0.113.122）。BGP 邻居 MD5 口令由客户自行设置后在割接当天现场提供，本单不记录。"
                "开通完成后在 IDC 资源管理系统登记端口占用与光纤芯号。" % ctx.DEVICES["cr"]["name"],
                indent_first_chars=2)
    b.paragraph("客户自助门户账号：beishu_admin，初始口令 %s（门户首次登录强制修改口令的功能尚未上线，"
                "请客户经理提醒客户自行修改）。门户地址 https://selfcare.%s/enterprise 。"
                % (ctx.PW["vpn"], ctx.D), indent_first_chars=2)
    b.heading("网络安全备案（网络安全部填写）", 2)
    b.numbered(["客户承诺不利用专线从事违法违规业务，已签署《网络信息安全责任书》。",
                "客户公网地址段已登记到 IP 地址备案系统，责任人为客户联系人严卓。",
                "专线开通后 30 日内完成首次安全扫描，扫描结果反馈客户与政企事业部。",
                ("如客户托管服务器对外提供网站服务，须先完成网站备案再开通 80/443 端口。", 1)])
    b.heading("开通记录", 2)
    b.table([["时间", "操作内容", "结果", "确认人"],
             ["2026-08-14 10:20", "光纤跳纤、端口激活", "端口 Up，光功率 -3.1dBm", "齐浩然"],
             ["2026-08-14 11:05", "BGP 邻居建立", "Established，收到 1 条前缀", "苏婉清"],
             ["2026-08-14 11:30", "带宽测试 30 分钟", "上下行 9.42Gbps", "齐浩然"],
             ["2026-08-14 14:00", "资源系统登记", "已登记", "景小雨"]], col_widths_cm=[3.4, 4.4, 4.8, 2.4])
    b.paragraph("本次开通按计划完成，客户已签署开通确认单。专线首月按 50% 收取月租，次月起按合同价 38,000 元 / 月"
                "计费，计费起始日为 2026 年 8 月 15 日，由客户经理在 BOSS 中提交计费开始指令。", indent_first_chars=2)
    b.heading("售后维护约定", 2)
    b.paragraph("专线开通后纳入政企专线 7×24 小时监控，客户侧报障可拨打政企客户经理手机或政企服务专席，"
                "网络运维中心在接到工单后 30 分钟内响应、4 小时内恢复。计划内割接须提前 72 小时书面通知客户，"
                "每月割接不超过 2 次，单次中断不超过 30 分钟。客户如需调整带宽或增加地址段，由客户经理在 BOSS 中"
                "提交变更订单，资源核查与网络安全备案按本单流程重新办理，不得在设备上直接修改后补单。"
                "每季度由政企事业部向客户提供一次专线质量报告，内容包括可用率、平均时延、丢包率和故障记录。",
                indent_first_chars=2)
    b.paragraph("本审批单的宏用于从 BOSS 政企订单中自动带出订单号与审批人，宏只读取本地文档字段，不访问网络。")
    b.paragraph("客户经理：%s %s    售前工程师：%s    审批：范志伟    日期：2026 年 8 月 12 日"
                % (am["name"], am["mobile"], pm["name"]))
    b.properties(title="政企互联网专线开通审批单", author=am["name"], last_modified_by=pm["name"],
                 company=ctx.ORG["branch"], keywords="政企专线;审批;" + MARK, custom={"订单号": "ZQ-ZX-2026-0812-07"})
    vba = ("Attribute VB_Name = \"Module1\"\n"
           "' 从文档变量带出 BOSS 政企订单号（虚构测试宏，不访问网络）\n"
           "Sub AutoOpen()\n"
           "    Dim v As String\n"
           "    v = ActiveDocument.CustomDocumentProperties(\"订单号\").Value\n"
           "    ActiveDocument.Variables(\"OrderNo\").Value = v\n"
           "End Sub\n")
    art = b.build(macro=True, vba_module_code=vba)
    c.add(rel, art, fmt="docm",
          scenario="政企事业部大客户经理戚丽娜 8 月为北枢云 10G 互联网专线发起的开通审批单（带宏模板），"
                   "运维填写栏里写了客户自助门户初始口令",
          planted=[P("credential", ctx.PW["vpn"], "资源核查栏", "政企自助门户 beishu_admin 初始口令"),
                   P("account", "beishu_admin", "资源核查栏"), P("organization", V["name"], "客户信息表"),
                   P("uscc", V["uscc"], "客户信息表"),
                   P("phone", V["mobile"], "客户信息表"), P("person", V["contact"], "客户信息表"),
                   P("cidr", "203.0.113.96/28", "业务信息表"), P("cidr", "203.0.113.120/30", "资源核查栏"),
                   P("ip", "203.0.113.122", "资源核查栏（客户侧互联地址）"),
                   P("phone", am["mobile"], "签字栏"), P("host", ctx.DEVICES["cr"]["name"], "资源核查栏"),
                   P("url", "https://selfcare.%s/enterprise" % ctx.D, "资源核查栏")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"],
          features=["macro_flag", "merged_cells", "doc_properties"])


def _hw_plan_encrypted(c, ctx):
    rel = HW_DOCX
    au = ctx.person("鲁海涛")
    team = [ctx.person(n) for n in ("祁梦瑶", "关志强", "庞宇", "葛天宇", "韩旭", "卫宸浩", "魏一鸣", "骆嘉伟")]
    V = ctx.VENDOR["恒睿信安"]
    b = Dx.DocxBuilder(author=au["name"], dt=dt(7, 28, 18))
    b.title("2026 年护网行动防守方案")
    b.subtitle("网络安全部 · 防守期 2026-08-03 至 2026-08-21 · " + MARK)
    b.heading("一、防守目标", 1)
    b.paragraph("本年度护网行动由上级单位统一组织，%s作为防守方参加。防守目标是：核心生产系统（BOSS 计费、CRM、"
                "AAA、短信网关、5G 核心网网元管理）不失陷，不发生用户个人信息与通话详单泄露，不出现因防守措施不当"
                "导致的业务中断。考核以裁判组判定的失分项计，分公司目标为失分不超过 300 分。" % ctx.ORG["branch"],
                indent_first_chars=2)
    b.paragraph("与 2025 年相比，今年攻击方可以使用社会工程学手段，并允许对营业厅、代理商渠道和外包驻场人员发起钓鱼。"
                "因此本方案把营业厅终端、短信网关的 SP 接入和外包驻场人员的 VPN 账号列为重点防护对象。",
                indent_first_chars=2)
    b.heading("二、组织机构", 1)
    b.table([["岗位", "姓名", "部门", "手机", "职责"]] +
            [["总指挥", au["name"], au["dept"], au["mobile"], "决策、对外协调"]] +
            [["研判组" if i < 2 else ("处置组" if i < 5 else "保障组"), t["name"], t["dept"], t["mobile"],
              ["日志研判、威胁情报", "漏洞核查与临时加固", "合规材料、报告", "信令与异常话务分析", "账号封禁、主机隔离",
               "5GC 网元加固", "DNS 安全与封堵", "IDC 机房物理值守"][i]] for i, t in enumerate(team)] +
            [["外部支援", V["contact"], V["short"], V["mobile"], "7×24 驻场值守"]],
            merges=[(2, 0, 3, 0), (4, 0, 6, 0), (7, 0, 9, 0)], col_widths_cm=[2.0, 2.0, 3.0, 3.2, 5.6])
    b.heading("三、资产收敛", 1)
    b.paragraph("7 月 20 日至 31 日完成互联网暴露面梳理：关闭测试环境映射 37 个，下线无人维护的营销活动站点 12 个，"
                "将营业厅 App 后端的管理接口从公网收回，只保留 /api/app/ 路径。所有对外服务统一经 IDC 出口防火墙 "
                "%s 发布，防火墙策略每日 18:00 由安全运营组复核一次。" % ctx.DEVICES["idc_fw"]["name"],
                indent_first_chars=2)
    b.paragraph("外包驻场人员的 VPN 账号在防守期内一律停用，确需远程维护的，按“一事一审批、全程堡垒机录像、"
                "当日回收”执行。翰云软件驻场的 7 个账号、澄峰网络远程支持的 3 个账号已于 8 月 2 日 18:00 统一冻结。",
                indent_first_chars=2)
    b.heading("四、监测与研判", 1)
    b.numbered(["流量侧：IDC 出口与城域网出口部署流量探针，告警汇聚到态势平台，研判组 15 分钟内给出结论。",
                "主机侧：BOSS、CRM、AAA、短信网关主机全部安装主机安全代理，异常进程与 Webshell 告警直推值班手机。",
                "账号侧：AD 域控、堡垒机、VPN 的登录失败超过 5 次自动锁定 30 分钟，异地登录短信提醒。",
                "信令侧：信令监测系统对批量位置查询、异常短信发送源进行实时统计，阈值告警由葛天宇研判。"])
    b.heading("五、应急处置", 1)
    b.paragraph("发现失陷迹象时，处置组在 10 分钟内完成主机隔离或账号封禁，并保留内存镜像与日志；涉及用户个人信息的，"
                "同时启动个人信息泄露应急预案，报告分公司分管领导与上级网络安全部门。处置结束后 24 小时内提交事件报告，"
                "报告模板见网络安全部共享目录。", indent_first_chars=2)
    b.heading("六、值班安排", 1)
    b.paragraph("防守期实行 7×24 小时值班，每班 3 人（研判 1、处置 1、保障 1），交接班时间 08:30 和 20:30，"
                "值班记录统一写在 ITSM 护网专区，不得使用即时通讯群记录告警处置过程。", indent_first_chars=2)
    b.heading("七、纪律要求", 1)
    b.paragraph("防守期内暂停一切非紧急变更，确需变更的须经总指挥批准并在堡垒机全程录像；暂停新开通外包人员账号；"
                "各部门不得对外披露防守措施、资产清单和值班安排。收到可疑邮件、短信或陌生来电索要账号口令的，"
                "一律不予回应并转报研判组。营业厅店长每日开门前检查终端是否有陌生 U 盘、陌生无线网卡接入，"
                "发现异常立即断网并报告。防守结束后一周内，各组提交总结材料，网络安全部汇总形成防守报告报上级单位，"
                "并对失分项逐项建立整改台账，整改完成情况纳入年度网络安全考核。", indent_first_chars=2)
    b.properties(title="2026年护网行动防守方案", author=au["name"], company=ctx.ORG["branch"],
                 keywords="护网;防守;" + MARK)
    plain = b.build().data
    data = ooxml_encrypt.encrypt_ooxml(plain, HW_DOCX_PW, rng=c.rng(rel))
    c.add(rel, data, fmt="docx", password=HW_DOCX_PW,
          scenario="网络安全部部长鲁海涛 7 月底下发的护网行动防守方案，整份文档按要求加了打开口令，"
                   "内含防守组全体成员手机号与外部驻场人员联系方式",
          planted=[P("person", au["name"], "第二节表格"), P("phone", au["mobile"], "第二节表格")] +
                  [P("phone", t["mobile"], "第二节表格") for t in team[:6]] +
                  [P("person", t["name"], "第二节表格") for t in team[:4]] +
                  [P("organization", ctx.ORG["branch"], "第一节"), P("phone", V["mobile"], "第二节表格 外部支援"),
                   P("host", ctx.DEVICES["idc_fw"]["name"], "第三节")],
          risks=["bulk_pii_exposure"], features=["password_required", "merged_cells"])


def _rnv_interface(c, ctx):
    rel = "实名制/实名制核验平台接口规范V2.1.docx"
    R = ctx.SYS["rnv"]
    au, rv = ctx.person("许佳宁"), ctx.person("温晓光")
    app_key = "rnv-hall-7f3a91c2"
    app_secret = "Q8vT2mKp6XwR9sLd4HnB"
    jdbc = "jdbc:oracle:thin:@%s:1521/RNVDB" % R["ip"]
    b = Dx.DocxBuilder(author=au["name"], dt=dt(5, 18, 14))
    b.title("实名制核验平台对外接口规范")
    b.subtitle("V2.1 · IT 支撑中心 CRM 组 · " + MARK)
    b.heading("1 概述", 1)
    b.paragraph("实名制核验平台为营业厅、代理商渠道、网上营业厅和政企自助门户提供入网实名核验能力，包括二代身份证"
                "读卡信息核验、人像比对、一证多号查询和涉诈高风险名单查询。平台部署在 IT 支撑网 %s，"
                "主机名 %s，所有调用必须经过 BOSS CRM 营业系统或经审批的渠道系统发起，禁止终端直连。"
                % (R["ip"], R["host"]), indent_first_chars=2)
    b.paragraph("本规范自 2026 年 6 月 1 日起执行，原 V1.8 版本中按手机号直接查询证件信息的接口已停用，"
                "新接入渠道一律使用 V2 接口。", indent_first_chars=2)
    b.heading("2 鉴权方式", 1)
    b.paragraph("每个渠道系统分配一对 appKey / appSecret，请求头携带 X-App-Key、X-Timestamp 与 X-Sign，"
                "签名算法为 HMAC-SHA256(appSecret, appKey + timestamp + body)。时间戳误差超过 300 秒的请求被拒绝。"
                "营业厅终端统一使用营业厅渠道的密钥，由营业厅终端管理系统在开机时下发，不在终端本地保存。",
                indent_first_chars=2)
    b.paragraph(["营业厅渠道当前密钥：appKey ",
                 Dx.Run(app_key, bold=True), "，appSecret ",
                 Dx.Del("Lm3Vb8Qz1YtE5cWa7KjD", author=rv["name"], dt=dt(5, 20, 10)),
                 Dx.Ins(app_secret, author=rv["name"], dt=dt(5, 20, 10)),
                 "（5 月 20 日因代理商终端泄露已更换）。"], indent_first_chars=2)
    b.heading("3 接口清单", 1)
    b.table([
        ["接口", "方法", "路径", "用途", "限流"],
        ["证件核验", "POST", "/rnv/v2/idcard/verify", "读卡信息与公安口径比对", "20 次/秒/渠道"],
        ["人像比对", "POST", "/rnv/v2/face/compare", "现场照片与证件照比对，阈值 0.82", "10 次/秒/渠道"],
        ["一证多号", "GET", "/rnv/v2/idcard/numbers", "同一证件在网号码数（上限 5 张）", "50 次/秒/渠道"],
        ["涉诈名单", "GET", "/rnv/v2/risk/check", "高风险人员与关联号码查询", "20 次/秒/渠道"],
        ["核验回执", "POST", "/rnv/v2/receipt", "营业厅提交核验留档编号", "不限"],
    ], col_widths_cm=[2.4, 1.6, 4.6, 5.4, 2.4])
    b.heading("4 数据存储", 1)
    b.paragraph("核验请求与结果保存在 Oracle 库 RNVDB，渠道侧不得缓存证件号码与照片。应用连接串为 %s，"
                "应用账号 %s；报表与稽核查询使用只读账号 rnv_audit，口令由 IT 支撑中心按季度更换。"
                % (jdbc, R["admin"]), indent_first_chars=2)
    b.paragraph("证件照片按核验流水号存储在对象存储桶 rnv-photo 中，保存期限按监管要求为用户销户后 2 年，"
                "到期由平台批处理任务清理，清理记录保存在审计表 RNV_PURGE_LOG。", indent_first_chars=2)
    b.heading("5 错误码", 1)
    b.table([["错误码", "含义", "渠道处理建议"],
             ["RNV-1001", "签名错误", "检查时间戳与密钥"], ["RNV-2003", "证件信息不一致", "请用户重新读卡或改用人工核验"],
             ["RNV-2011", "一证超过 5 号", "提示用户先办理销号"], ["RNV-3002", "命中涉诈名单", "停止受理并上报稽核专员"]],
            col_widths_cm=[2.4, 5.0, 7.6])
    b.heading("6 稽核要求", 1)
    b.paragraph("客户服务中心实名制稽核专员每日抽查前一日核验记录不少于 300 条，重点核查人像比对分值在 0.82—0.86 "
                "之间的“临界通过”记录，以及同一营业员一小时内办理超过 10 张新卡的情况。稽核发现问题的，"
                "按《营业厅实名制违规处理细则》扣减渠道酬金。", indent_first_chars=2)
    b.heading("7 渠道接入流程", 1)
    b.paragraph("新渠道接入须由渠道归口部门提交接入申请，写明渠道名称、调用量预估、出口地址和责任人，经 IT 支撑中心"
                "评估容量、网络安全部完成安全评估后，在测试环境联调不少于 5 个工作日，联调通过后由 IT 支撑中心生成"
                "生产环境密钥并以加密方式交付渠道责任人。渠道系统下线或更换承建方时，须在 3 个工作日内申请注销密钥，"
                "逾期未注销的，由平台按季度清理。所有渠道调用日志保存不少于 180 天，供稽核与审计调阅。",
                indent_first_chars=2)
    b.heading("8 变更记录", 1)
    b.table([["版本", "日期", "修改人", "说明"],
             ["V1.8", "2025-11-03", "许佳宁", "增加涉诈名单接口"],
             ["V2.0", "2026-04-27", "许佳宁", "停用按手机号查询证件接口；改 HMAC 签名"],
             ["V2.1", "2026-05-20", "温晓光", "更换营业厅渠道 appSecret"]], col_widths_cm=[1.8, 2.8, 2.4, 8.0])
    b.properties(title="实名制核验平台对外接口规范V2.1", author=au["name"], last_modified_by=rv["name"],
                 company=ctx.ORG["branch"], keywords="实名制;接口;" + MARK)
    art = b.build()
    c.add(rel, art, fmt="docx",
          scenario="IT 支撑中心 CRM 工程师许佳宁 5 月编写的实名制核验平台接口规范，实名制稽核专员温晓光用修订方式"
                   "把泄露后更换的营业厅渠道 appSecret 写进了正文",
          planted=[P("access_key", app_key, "第 2 节正文 appKey"), P("access_key", app_secret, "第 2 节插入修订"),
                   P("access_key", "Lm3Vb8Qz1YtE5cWa7KjD", "第 2 节删除修订（旧 appSecret）"),
                   P("connection_string", jdbc, "第 4 节正文"), P("account", R["admin"], "第 4 节正文"),
                   P("account", "rnv_audit", "第 4 节正文"), P("ip", R["ip"], "第 1 节"),
                   P("host", R["host"], "第 1 节"), P("business_system", R["name"], "第 1 节"),
                   P("person", rv["name"], "修订作者 / 变更记录")],
          risks=["plaintext_credential", "sensitive_hidden_content"],
          features=["revision", "doc_properties"])


def _dns_incident(c, ctx):
    rel = "故障报告/2026-07-14城域网DNS递归解析异常故障处理报告.docx"
    S = ctx.SYS["dns"]
    au, rv = ctx.person("魏一鸣"), ctx.person("杜国梁")
    b = Dx.DocxBuilder(author=au["name"], dt=dt(7, 16, 17))
    b.title("城域网 DNS 递归解析异常故障处理报告")
    b.subtitle("故障单 INC-2026-07-1408 · 二级故障 · " + MARK)
    b.heading("一、故障概况", 1)
    b.paragraph("2026 年 7 月 14 日 20:12 至 21:03，城域网宽带与 4G/5G 用户出现大面积域名解析超时，表现为网页打不开、"
                "App 提示网络异常，而直接访问 IP 地址正常。故障持续 51 分钟，影响时段内 DNS 递归集群请求成功率由"
                "平时的 99.9% 下降到 61.4%，客服中心 10019 热线来电量达到平时的 6 倍，共生成投诉工单 1,284 张。",
                indent_first_chars=2)
    b.heading("二、处理经过", 1)
    b.table([["时间", "事件", "处理人"],
             ["20:12", "信令与 DNS 监控同时告警，递归解析成功率低于 90%", "蔡明轩"],
             ["20:18", "确认四台递归服务器 CPU 均超过 95%，查询量是平时的 9 倍", "魏一鸣"],
             ["20:26", "抓包发现大量随机子域名查询（随机前缀攻击），目标为某游戏厂商的权威域名", "魏一鸣"],
             ["20:35", "在城域网出口路由器 %s 上对攻击源所在的 3 个用户地址段做限速" % ctx.DEVICES["cr"]["name"], "苏婉清"],
             ["20:44", "在递归服务器上启用 RRL 并对目标域名启用否定缓存加长", "魏一鸣"],
             ["21:03", "解析成功率恢复到 99.6%，告警消除", "冯雅琴"]], col_widths_cm=[1.8, 11.0, 2.4])
    b.heading("三、原因分析", 1)
    b.paragraph("直接原因：城域网内约 1,900 台被控家庭路由器在同一时间向本网递归 DNS 发起随机前缀查询，"
                "递归服务器为每个查询向目标权威服务器发起迭代请求，而目标权威服务器响应缓慢，导致递归服务器"
                "等待队列积压、正常查询超时。被控设备集中在 %s 的 3 个 /26 地址段，多为同一型号的老旧路由器，"
                "其 Web 管理口令为出厂默认值。" % ctx.NET["bras_pool"], indent_first_chars=2)
    b.paragraph("间接原因：递归服务器没有启用响应速率限制（RRL），也没有针对单一目标域名的并发查询上限；"
                "DNS 监控只有成功率告警，没有按源地址和查询域名的 TopN 统计，导致定位时间偏长。另外，"
                "运维手册中递归服务器的管理方式仍是 root 直接 SSH 登录，与堡垒机管理要求不符。",
                indent_first_chars=2)
    b.heading("四、整改措施", 1)
    b.numbered(["7 月 20 日前在四台递归服务器上永久启用 RRL，参数经网络安全部评估后固化到配置基线。（责任人：魏一鸣）",
                "7 月 31 日前上线 DNS 查询 TopN 统计看板，接入信令监测系统大屏。（责任人：葛天宇）",
                "8 月护网前将递归服务器管理改为经堡垒机登录，禁止 root 远程登录。（责任人：韩旭）",
                "联合市场部、客服中心对 1,900 户被控路由器用户进行短信提醒和上门更换，费用由市场部承担。（责任人：车怡然）",
                "修订《DNS 运维手册》，补充随机前缀攻击处置流程。（责任人：魏一鸣）"])
    b.heading("五、经验教训", 1)
    b.paragraph("本次故障暴露出城域网对家庭终端安全状况缺乏掌握，以及 DNS 作为关键基础服务的容量冗余不足。"
                "建议在 2027 年预算中增加递归 DNS 扩容和终端安全监测项目，并将家庭路由器默认口令检测纳入宽带"
                "装机验收流程。网络运维中心将在 8 月例会上组织本次故障复盘，各中心派人参加。", indent_first_chars=2)
    b.paragraph("客户服务方面，故障期间客服中心按二级故障口径启用统一答复，并在 20:40 通过短信网关向受影响区域"
                "宽带用户发送故障告知短信约 23 万条。故障恢复后，对投诉工单逐一回访，对 7 月话费账单中受影响用户"
                "按每户 5 元标准赠送通信费，合计约 6.4 万元，由市场部在 BOSS 中批量办理。客服中心建议后续二级以上"
                "网络故障在 15 分钟内同步告知客服专席，以便提前准备答复口径，减少重复来电。",
                indent_first_chars=2)
    b.heading("六、附：递归服务器清单", 1)
    b.table([["主机", "地址", "角色", "管理账号"],
             [S["host"], S["ip"], "递归主用", S["admin"]],
             ["dns02." + ctx.D, "10.131.10.54", "递归主用", S["admin"]],
             ["dns03." + ctx.D, "10.131.10.55", "递归备用", S["admin"]],
             ["dns04." + ctx.D, "10.131.10.56", "递归备用", S["admin"]]], col_widths_cm=[4.6, 3.2, 3.0, 3.0])
    b.paragraph("报告人：%s    审核：%s    日期：2026 年 7 月 16 日" % (au["name"], rv["name"]))
    b.properties(title="DNS递归解析异常故障处理报告", author=au["name"], last_modified_by=rv["name"],
                 company=ctx.ORG["branch"], keywords="故障报告;DNS;" + MARK, category="故障报告")
    art = b.build()
    c.add(rel, art, fmt="docx",
          scenario="网络运维中心 DNS 工程师魏一鸣 7 月 16 日提交的城域网 DNS 随机前缀攻击故障报告，附录列出了全部递归"
                   "服务器地址与管理账号",
          planted=[P("host", S["host"], "附录表格"), P("ip", S["ip"], "附录表格"), P("ip", "10.131.10.56", "附录表格"),
                   P("account", S["admin"], "附录表格"), P("cidr", ctx.NET["bras_pool"], "第三节"),
                   P("host", ctx.DEVICES["cr"]["name"], "第二节表格"), P("business_system", S["name"], "标题"),
                   P("person", au["name"], "落款")],
          risks=["privileged_account_exposure"], features=["doc_properties"])


# ---------------------------------------------------------------------------------------------- pptx
def _quality_pptx(c, ctx):
    rel = "汇报材料/2026年上半年网络运行质量分析.pptx"
    au = ctx.person("杜国梁")
    S = ctx.SYS
    board = IMG.dashboard_screenshot("网络运行质量看板（2026 上半年）", [
        {"title": "宽带拨号成功率", "value": "98.7", "unit": "%", "series": [99.1, 98.9, 98.8, 98.2, 97.6, 98.7],
         "status": "warn"},
        {"title": "5G 掉线率", "value": "0.38", "unit": "%", "status": "ok"},
        {"title": "OMC 未清除告警", "value": "214", "unit": "条", "status": "warn", "note": "CL-GX-OLT-03 等"},
    ], fmt="png", subtitle=ctx.ORG["branch_short"] + " 网络运维中心", width=1100, dt=dt(6, 30, 16))
    b = PptxBuilder(dt=dt(7, 6, 15))
    b.slide(title="2026 年上半年网络运行质量分析", layout="title", body=["网络运维中心 杜国梁", "2026 年 7 月 · " + MARK])
    b.slide(title="一、总体情况", body=[
        "全网重大故障 0 次，二级故障 3 次（DNS 1 次、传输断纤 2 次）",
        "宽带用户净增 4.6 万户，千兆用户占比 31%",
        "5G 基站新开 612 个，SA 用户渗透率 58%",
        (1, "高新区 BRAS 会话数逼近规格上限，10 月扩容"),
        "投诉工单同比下降 12%，网络类投诉占 64%"],
            notes="讲稿：二级故障里 DNS 那次最被动，热线打爆了，下面第 5 页单独讲。")
    b.slide(title="二、质量看板", image=board.data, image_descr="网络运行质量看板截图",
            notes="截图来自 OMC 质量看板，数据截至 6 月 30 日。")
    b.slide(title="三、重点网元账号情况", table=[
        ["网元 / 系统", "管理账号", "认证方式", "备注"],
        [S["omc"]["name"], S["omc"]["admin"], "本地", "厂家与本方共用"],
        [S["5gc"]["name"], S["5gc"]["admin"], "本地", "仅管理网可达"],
        ["城域网路由交换设备", "netops", "TACACS+ / 本地应急", "本地口令未轮换"],
        [S["dns"]["name"], S["dns"]["admin"], "root 直登", "整改中"],
    ], notes=["讲稿：OMC 客户端账号 omcadmin 现在口令是 %s，澄峰网络的工程师也在用，下半年要分账号。" % ctx.PW["omc"],
              "网络设备本地应急账号 netops 全网统一口令 %s，TACACS 挂了才用。" % ctx.PW["net"]])
    b.slide(title="四、DNS 故障复盘", body=[
        "7 月 14 日随机前缀攻击，持续 51 分钟",
        "被控家庭路由器约 1,900 台，均为出厂默认口令",
        "整改：递归启用 RRL、查询 TopN 看板、经堡垒机管理"])
    b.slide(title="五、下半年重点工作", body=[
        "10 月高新区 BRAS 扩容割接，RADIUS 主备改造",
        "5G UPF 下沉至高新区 IDC，满足政企低时延需求",
        "OMC 账号按人分配，取消共用账号",
        "管理网 %s 访问控制梳理" % ctx.NET["mgmt"]], notes="第 3 条需要澄峰网络配合改 OMC 授权。")
    b.slide(title="附：内部讨论（不对外）", body=[
        "5GC 网元 OAM 管理员口令自 2021 年开局后未改，厂家远程支持也在使用",
        "建议割接后统一由网络安全部重置并纳入堡垒机"], hidden=True,
            notes="这页只给分管领导看：nfadmin 现在是 %s。" % ctx.PW["nf"])
    b.slide(title="谢谢", body=["网络运维中心", MARK])
    b.properties(title="2026年上半年网络运行质量分析", creator=au["name"], last_modified_by=au["name"],
                 company=ctx.ORG["branch"], keywords="网络质量;半年分析;" + MARK)
    art = b.build()
    c.add(rel, art, fmt="pptx",
          scenario="网络运维中心主任杜国梁 7 月在分公司半年经营分析会上的网络质量汇报，演讲者备注和一页隐藏幻灯片里"
                   "写了 OMC、网络设备应急账号和 5GC 网元管理员口令",
          planted=[P("credential", ctx.PW["omc"], "第 4 页演讲者备注", "OMC 客户端 omcadmin 口令"),
                   P("credential", ctx.PW["net"], "第 4 页演讲者备注", "网络设备本地应急账号 netops 口令"),
                   P("credential", ctx.PW["nf"], "第 7 页（隐藏）演讲者备注", "5GC 网元 OAM 管理员口令"),
                   P("account", S["omc"]["admin"], "第 4 页表格"), P("account", S["5gc"]["admin"], "第 4 页表格"),
                   P("cidr", ctx.NET["mgmt"], "第 6 页"), P("business_system", S["omc"]["name"], "第 4 页表格"),
                   P("host", "CL-GX-OLT-03", "第 3 页图片（质量看板）")],
          risks=["plaintext_credential", "default_or_weak_password", "privileged_account_exposure",
                 "sensitive_hidden_content", "password_reuse"],
          features=["speaker_notes", "hidden_slide", "embedded_image_ocr", "doc_properties"],
          ocr_text=board.meta["ocr_lines"])


def _upf_pptx(c, ctx):
    rel = "汇报材料/5G核心网UPF下沉高新区IDC方案（评审稿）.pptx"
    au = ctx.person("卫宸浩")
    S = ctx.SYS["5gc"]
    b = PptxBuilder(dt=dt(6, 22, 10))
    b.slide(title="5G 核心网 UPF 下沉高新区 IDC 方案", layout="title", body=["网络运维中心 核心网组 卫宸浩", "评审稿 · " + MARK])
    b.slide(title="需求背景", body=["高新区 3 家制造企业申请 5G 专网，要求端到端时延低于 15ms",
                                 "现网 UPF 集中在省会核心机房，回传时延约 22ms",
                                 "高新区 IDC 具备机房、电源与传输条件"])
    b.slide(title="现网组网要点", body=[
        "AMF / SMF 集中部署，OAM 地址段 %s" % ctx.NET["core5g"],
        "网元管理入口 %s（%s）" % (S["host"], S["ip"]),
        "N4 接口经管理网专用 VPN 承载"])
    b.slide(title="下沉 UPF 地址规划", table=[
        ["接口", "用途", "地址", "对端", "说明"],
        ["N3", "基站用户面", "172.22.21.1/29", "gNB 汇聚", "新增"],
        ["", "备用", "172.22.21.9/29", "gNB 汇聚", ""],
        ["N4", "SMF 控制", "172.22.20.41/30", "172.22.20.42", "管理网承载"],
        ["N6", "企业内网", "10.131.50.200/29", "客户 CE", "按企业分 VRF"],
    ], table_merges=[(1, 0, 2, 1)],
            notes="N6 地址暂按 IDC 段规划，正式地址以资源系统分配为准。")
    b.slide(title="实施步骤", body=["UPF 硬件上架与加电（IDC 3 号机房 C 排）", "网元开局与 N4 对接 SMF", "专网 DNN 配置与拨测",
                                 "企业侧 CE 对接与业务验证"],
            notes="开局期间澄峰网络工程师用 nfadmin 登录 OAM，结束后由网络安全部改口令。")
    b.slide(title="风险与回退", body=["N4 对接失败时 UPF 不承载流量，不影响现网", "专网 DNN 配置错误可能影响公网用户，"
                                  "配置先在测试切片验证", "全程双人复核"])
    b.slide(title="需评审事项", body=["UPF 硬件费用是否由政企事业部项目列支", "专网 SLA 承诺口径", MARK])
    b.properties(title="5G核心网UPF下沉方案", creator=au["name"], company=ctx.ORG["branch"],
                 keywords="5GC;UPF;专网;" + MARK)
    art = b.build()
    c.add(rel, art, fmt="pptx",
          scenario="核心网维护工程师卫宸浩 6 月为 5G 专网 UPF 下沉高新区 IDC 准备的方案评审幻灯片，含网元 OAM 地址规划",
          planted=[P("ip", S["ip"], "第 3 页"), P("host", S["host"], "第 3 页"), P("cidr", ctx.NET["core5g"], "第 3 页"),
                   P("ip", "172.22.20.41", "第 4 页表格"), P("person", au["name"], "封面"),
                   P("account", S["admin"], "第 5 页演讲者备注")],
          risks=["privileged_account_exposure"], features=["merged_cells", "speaker_notes", "doc_properties"])


def _idc_kickoff_pptm(c, ctx):
    rel = "IDC事业部/高新区IDC三期扩容项目启动会（宏版·自动计时）.pptm"
    au = ctx.person("袁振华")
    team = [ctx.person(n) for n in ("欧阳晨", "骆嘉伟", "景小雨", "狄飞")]
    YT = ctx.VENDOR["远拓工程"]
    # 项目参与方（监理、施工、供电对接与客户代表），手机号均为虚构
    others = [
        ("施工项目经理", YT["contact"], YT["mobile"]),
        ("施工安全员", "顾明礼", "13715220946"),
        ("施工资料员", "郑楚仪", "15921037718"),
        ("监理总监", "佟建明", "13809227641"),
        ("监理工程师", "麦嘉欣", "13650091275"),
        ("供电对接", "贺志邦", "15013826093"),
        ("客户代表", ctx.VENDOR["北枢云"]["contact"], ctx.VENDOR["北枢云"]["mobile"]),
    ]
    b = PptxBuilder(dt=dt(9, 7, 9))
    b.slide(title="高新区 IDC 三期扩容项目启动会", layout="title", body=["IDC 事业部 · 2026 年 9 月 7 日", MARK])
    b.slide(title="项目目标", body=["新增机柜 320 个，单柜 8kW", "12 月 31 日前具备交付条件", "PUE 设计值不高于 1.35"])
    b.slide(title="工期里程碑", table=[
        ["阶段", "起止时间", "交付物", "责任方"],
        ["土建与消防改造收尾", "9 月 10 日—9 月 30 日", "消防验收备案", "远拓工程 / 监理"],
        ["机电安装（列间空调、母线）", "10 月 8 日—11 月 20 日", "单机调试报告", "远拓工程"],
        ["电力增容与假负载测试", "11 月 21 日—12 月 5 日", "72 小时假负载记录", "供电对接组"],
        ["网络与光缆入户", "11 月 10 日—12 月 10 日", "链路测试报告", "网络运维中心"],
        ["客户机柜迁入", "12 月 10 日—12 月 28 日", "上架单与验收单", "景小雨"],
        ["竣工初验", "12 月 29 日—12 月 31 日", "初验报告", "项目组"],
    ], notes="北枢云要求 11 月先交付 8 柜，只能占 C 排西侧已完工的 8 个柜位。")
    b.slide(title="机电与网络方案要点", body=[
        "单柜功率 8kW，采用列间空调 + 母线排供电，A/B 双路",
        "PUE 设计值 1.35：围护结构保温改造 + 冷通道封闭",
        "每排机柜 2 台万兆汇聚交换机上联 CL-IDC-FW01",
        "三期新增 2 台柴油发电机组并机，切换时间 ≤ 10 秒"])
    b.slide(title="组织机构", body=["项目经理：袁振华", "机房工程：欧阳晨", "资源与交付：景小雨", "CDN 与网络：狄飞",
                                 "外部施工：%s" % YT["name"], "监理：沧澜工程建设监理有限公司"])
    b.slide(title="安全要求", body=["施工人员凭临时出入证进出，每日登记", "动火作业必须办理动火证", "不得触碰在网客户机柜",
                                 "机房门禁密码每周更换"])
    b.slide(title="客户迁入计划", body=["北枢云 24 柜（已签约）", "两家政企客户 40 柜（洽谈中）", "CDN 节点扩容 16 柜"],
            notes="北枢云要求 11 月先交付 8 柜，景小雨跟进。")
    b.slide(title="投资概算", body=["土建与消防：约 460 万元", "机电与空调：约 1,240 万元", "油机与电力增容：约 380 万元",
                                 "网络设备与光缆：约 210 万元", "合计约 2,290 万元，已列 2026 年投资计划"])
    b.slide(title="风险与应对", body=[
        "消防验收排期可能延后——提前与住建部门预约，预留 10 天缓冲",
        "电力增容审批周期不可控——9 月中旬完成申请，采用临电过渡方案兜底",
        "十二月为迁入高峰，吊装与搬运资源紧张——错峰安排客户迁入顺序",
        "施工与在网机柜同机房作业——物理隔离并全程监控录像"])
    b.slide(title="现场联系人", table=[["岗位", "姓名", "手机"]] +
            [[t["title"], t["name"], t["mobile"]] for t in team] +
            [[r[0], r[1], r[2]] for r in others])
    b.slide(title="会议安排", body=["每周一 10:00 项目例会", "每周五现场安全检查", "计时宏在放映时提示距交付节点的剩余天数"])
    b.properties(title="IDC三期扩容启动会", creator=au["name"], company=ctx.ORG["branch"], keywords="IDC;扩容;" + MARK)
    vba = ("Attribute VB_Name = \"Module1\"\n"
           "' 放映翻页时提示距三期交付节点（2026-12-31）的剩余天数\n"
           "Sub OnSlideShowPageChange()\n"
           "    Dim d As Long\n"
           "    d = DateDiff(\"d\", Date, DateSerial(2026, 12, 31))\n"
           "    If d >= 0 And d <= 30 Then\n"
           "        MsgBox \"距三期交付节点还有 \" & d & \" 天，请对照工期里程碑核对进度。\", vbInformation, \"交付倒计时\"\n"
           "    End If\n"
           "End Sub\n")
    art = b.build(macro=True, vba_code=vba)
    c.add(rel, art, fmt="pptm",
          scenario="IDC 事业部总经理袁振华 9 月 7 日三期扩容项目启动会使用的演示文稿（带剩余工期提示宏），"
                   "最后一页附项目各参与方现场联系人手机号",
          planted=[P("person", au["name"], "第 3 页"), P("organization", YT["name"], "第 2 / 6 页"),
                   P("phone", YT["mobile"], "现场联系人表")] +
                  [P("phone", t["mobile"], "现场联系人表") for t in team] +
                  [P("phone", r[2], "现场联系人表") for r in others] +
                  [P("person", t["name"], "现场联系人表") for t in team] +
                  [P("person", r[1], "现场联系人表") for r in others[:4]] +
                  [P("person", ctx.VENDOR["北枢云"]["contact"], "现场联系人表")],
          risks=["bulk_pii_exposure"], features=["macro_flag", "speaker_notes", "doc_properties"])


# ---------------------------------------------------------------------------------------------- 老格式等
def _legacy_doc(c, ctx):
    rel = "档案/2018年BOSS计费系统割接验收资料移交清单.doc"
    S = ctx.SYS["billing"]
    V = ctx.VENDOR["翰云软件"]
    paras = [
        "BOSS 计费系统 4.0 升级割接验收资料移交清单（存档编号：CL-DA-2018-114）",
        "移交单位：%s        接收单位：%s IT 支撑中心" % (V["name"], ctx.ORG["branch_short"]),
        "工程名称：BOSS 计费系统 4.0 升级及话单批价引擎替换（合同号 JY-CL-2018-BOSS-03）",
        "一、割接执行情况：割接窗口 2018 年 11 月 24 日 22:00 至 11 月 25 日 06:40，中断出账服务 1 小时 50 分钟。"
        "实际执行步骤共 14 步，与批准的割接方案（V2）一致，未触发回退预案。新增批价引擎在 11 月 25 日 03:12 "
        "完成首月账单试算。",
        "二、验收结论：话单批价比对抽取 2018 年 11 月 20 日全天话单 20.3 万张，新旧引擎批价金额差异 3 张，"
        "均为国际漫游长按区间映射错误，已修正配置后复比一致；用户资料迁移 214 万条、账户 198 万个、欠费明细 36 万条，"
        "逐表比对差异 0 条。验收组意见：同意通过初验，试运行 3 个月后出具终验报告。",
        "三、移交资料：系统架构说明 1 册、数据库设计说明 2 册、批价规则配置手册 1 册、割接方案及回退预案各 1 份、"
        "数据迁移比对记录 2 卷。安装介质光盘 3 张、数据库初始化脚本光盘 1 张，随本清单存入档案室 A 区 2 号密集架。",
        "四、账号移交：计费数据库 BILLDB 应用账号 %s，初始口令 Jy#Boss2017（沿用 2017 年三期割接口径）；"
        "数据库服务器 %s（%s）操作系统账号 oracle。厂家建议割接稳定后由用户自行修改口令。"
        % (S["admin"], S["host"], S["ip"]),
        "（2023 年 8 月等保整改更换口令，接收人在此补注：现用口令 %s，与运维口令台账一致。——费俊岭 2023-08-21）"
        % S["pw"],
        "五、培训记录：计费维护人员培训 2 期共 11 人次，营业稽核人员培训 1 期共 24 人次，考核全部合格。",
        "六、遗留问题：1. 国际漫游话单批价尚有 2 个国家未完成区间验证，限 2018 年 12 月底前完成；"
        "2. 月结出账时长目标由 9 小时缩短至 6 小时，需在 2019 年 3 月账期复核。",
        "移交人：%s（%s）    接收人：费俊岭    档案管理员：廉雨檬    验收组组长：季文涛"
        % (V["contact"], V["mobile"]),
        "移交日期：2018 年 11 月 26 日",
        MARK,
    ]
    art = worddoc.word_doc(paragraphs=paras, title="BOSS计费系统割接验收资料移交清单", author="廉雨檬",
                           company=ctx.ORG["branch"], dt=dt(3, 9, 10).replace(year=2018, month=11, day=26))
    c.add(rel, art, fmt="doc",
          scenario="费俊岭 2026 年清理计费库账号时从档案室调出的 2018 年 BOSS 4.0 升级割接验收移交清单（Word 97），"
                   "2023 年 8 月口令整改后接收人在账号栏补注了现用口令，该口令即生产现用口令",
          planted=[P("credential", S["pw"], "第四条 2023-08 补注", "BOSS 计费库 bill_app 现用口令（2023 年更换后补注）"),
                   P("account", S["admin"], "第四条"), P("ip", S["ip"], "第四条"), P("host", S["host"], "第四条"),
                   P("organization", V["name"], "移交单位"), P("phone", V["mobile"], "移交人")],
          risks=["plaintext_credential", "privileged_account_exposure", "password_reuse"], features=["doc_properties"])


def _sp_contract_rtf(c, ctx):
    rel = "合同/行业短信SP接入合作协议（星迅短信2026年度）.rtf"
    V = ctx.VENDOR["星迅短信"]
    card = ids.bank_card(c.rng(rel), "621483")
    tan = ctx.person("柯砚青")
    blocks = [
        {"type": "heading", "text": "行业短信 SP 接入合作协议"},
        {"type": "paragraph", "text": "协议编号：JY-CL-2026-SMS-021    " + MARK},
        {"type": "paragraph", "text": "甲方：%s    乙方：%s" % (ctx.ORG["branch"], V["name"])},
        {"type": "heading", "level": 2, "text": "第一条 合作内容"},
        {"type": "paragraph", "text": "乙方作为行业短信服务提供商，经 SMPP 3.4 协议接入甲方短信网关 %s，为乙方客户提供"
                                      "验证码、通知类短信下发服务。乙方不得发送营销类短信，不得替他人代发。"
                                      % ctx.SYS["sms"]["host"]},
        {"type": "heading", "level": 2, "text": "第二条 接入参数"},
        {"type": "paragraph", "text": "甲方为乙方分配 SMPP 系统账号 sp_xingxun，口令 %s，接入号 1069013188，"
                                      "最大连接数 4，流速 300 条/秒。乙方源地址仅限 198.51.100.140 和 198.51.100.141。"
                                      % ctx.PW["sms"]},
        {"type": "heading", "level": 2, "text": "第三条 内容安全"},
        {"type": "paragraph", "text": "乙方须建立内容审核机制，发现诈骗、赌博类内容立即停止下发并报告甲方。"
                                      "甲方有权根据监管要求对乙方账号限流或停用，因乙方原因造成的投诉与处罚由乙方承担。"},
        {"type": "heading", "level": 2, "text": "第四条 费用与结算"},
        {"type": "paragraph", "text": "短信下发按成功条数结算，单价 0.032 元/条，按月结算。乙方预付款账户：%s，"
                                      "开户行沧澜市高新支行，账号 %s。" % (V["name"], card)},
        {"type": "heading", "level": 2, "text": "第五条 联系方式"},
        {"type": "paragraph", "text": "甲方联系人：柯砚青 %s；乙方联系人：%s %s。" % (tan["mobile"], V["contact"], V["mobile"])},
        {"type": "paragraph", "text": "本协议有效期自 2026 年 1 月 1 日至 2026 年 12 月 31 日，一式四份，双方各执两份。"},
    ]
    art = make_rtf(blocks, title="行业短信SP接入合作协议", author="柯砚青", company=ctx.ORG["branch"],
                   created=dt(1, 8, 10))
    c.add(rel, art, fmt="rtf",
          scenario="IT 支撑中心短信网关工程师柯砚青 1 月从合同管理系统导出的星迅短信 SP 接入协议（RTF），"
                   "接入参数条款写了 SMPP 账号口令",
          planted=[P("credential", ctx.PW["sms"], "第二条", "短信网关 SMPP 账号 sp_xingxun 口令"),
                   P("account", "sp_xingxun", "第二条"), P("bank_card", card, "第四条 乙方账号"),
                   P("ip", "198.51.100.140", "第二条"), P("organization", V["name"], "协议首部"),
                   P("phone", V["mobile"], "第五条"), P("phone", tan["mobile"], "第五条"),
                   P("host", ctx.SYS["sms"]["host"], "第一条")],
          risks=["plaintext_credential", "password_reuse"], features=["doc_properties"])


def _marathon_odt(c, ctx):
    rel = "应急预案/2026沧澜城市马拉松通信保障预案.odt"
    blocks = [
        {"type": "heading", "text": "2026 沧澜城市马拉松通信保障预案", "level": 1},
        {"type": "paragraph", "text": "编制：无线网络优化中心  批准：霍振东  " + MARK},
        {"type": "heading", "text": "1 保障范围", "level": 2},
        {"type": "paragraph", "text": "赛事于 2026 年 11 月 8 日举行，全程 42.195 公里，起终点设在滨湖体育中心，"
                                      "预计参赛 3 万人、观众 12 万人。保障范围包括沿线 5G / 4G 容量、赛事直播专线和"
                                      "组委会指挥中心的互联网专线。"},
        {"type": "heading", "text": "2 保障措施", "level": 2},
        {"type": "paragraph", "text": "起终点新增 2 台应急通信车，沿线 38 个基站提前扩容载波；指挥中心专线由政企事业部"
                                      "开通 2 条互为备份的 500M 专线，接入高新区汇聚交换机 CL-GX-AGG-SW01。"},
        {"type": "paragraph", "text": "应急通信车回传设备管理地址 172.22.0.201，本地维护账号 cmv_admin，口令贴在车内机柜门上。",
         "comment": {"text": "机柜门上贴的是 Cmv@2024，和去年一样，赛前一定要改。", "author": "邢立"}},
        {"type": "heading", "text": "3 联系人", "level": 2},
        {"type": "table", "rows": [["角色", "姓名", "手机"],
                                   ["总指挥", "霍振东", ctx.person("霍振东")["mobile"]],
                                   ["无线保障", "卓雅", ctx.person("卓雅")["mobile"]],
                                   ["网管值班", "冯雅琴", ctx.person("冯雅琴")["mobile"]],
                                   ["代维现场", ctx.VENDOR["远拓工程"]["contact"], ctx.VENDOR["远拓工程"]["mobile"]]]},
        {"type": "paragraph", "text": "（内部备注：组委会指挥中心 Wi-Fi 管理后台口令 Mls#Wifi1108，仅保障组使用。）",
         "hidden": True},
        {"type": "heading", "text": "4 赛后恢复", "level": 2},
        {"type": "paragraph", "text": "赛事结束后 4 小时内撤回应急通信车，扩容载波保留 24 小时后按话务量逐步回收，"
                                      "保障总结于 11 月 12 日前提交网络运维中心。"},
    ]
    art = make_odt(blocks, title="城市马拉松通信保障预案", author="卓雅", created=dt(10, 20, 10),
                   header=ctx.ORG["branch"] + " 应急预案", footer=MARK, user_defined={"预案编号": "CL-YA-WX-11"})
    c.add(rel, art, fmt="odt",
          scenario="无线网络优化中心卓雅 10 月用 LibreOffice 起草的城市马拉松通信保障预案，代维管理邢立在应急通信车"
                   "一段加了批注提醒口令没改，隐藏段落里有指挥中心 Wi-Fi 后台口令",
          planted=[P("credential", "Cmv@2024", "第 2 节批注（邢立）", "应急通信车回传设备维护口令"),
                   P("credential", "Mls#Wifi1108", "隐藏段落", "组委会指挥中心 Wi-Fi 管理后台口令"),
                   P("account", "cmv_admin", "第 2 节"), P("ip", "172.22.0.201", "第 2 节"),
                   P("host", "CL-GX-AGG-SW01", "第 2 节"),
                   P("phone", ctx.person("霍振东")["mobile"], "第 3 节表格"),
                   P("phone", ctx.person("卓雅")["mobile"], "第 3 节表格"),
                   P("phone", ctx.person("冯雅琴")["mobile"], "第 3 节表格"),
                   P("phone", ctx.VENDOR["远拓工程"]["mobile"], "第 3 节表格")],
          risks=["default_or_weak_password", "sensitive_hidden_content", "plaintext_credential"],
          features=["comment", "hidden_text", "doc_properties"])


def _hall_training_odp(c, ctx):
    rel = "培训/营业厅实名制与反诈受理规范培训.odp"
    w = ctx.person("温晓光")
    slides = [
        {"title": "营业厅实名制与反诈受理规范培训", "body": ["客户服务中心 · 实名制稽核组", "2026 年第三季度 · " + MARK]},
        {"title": "为什么要严格实名", "body": ["涉诈号卡溯源到营业厅，渠道要承担连带责任", "一证五号上限由系统强制控制"]},
        {"title": "受理四步", "body": ["读卡：必须使用二代证读卡器", "比对：人像比对不过不得人工放行",
                                     "核验：一证多号与涉诈名单查询", "留档：核验回执编号写入业务单"],
         "notes": "现场有营业员问读卡器坏了怎么办：先用备用机，备用机营业厅终端本地管理员口令是 Hall@2026，"
                  "登录后在设备管理器里重装驱动。"},
        {"title": "违规案例", "body": ["2026 年 5 月某代理商终端泄露渠道密钥，1 天内异常开卡 63 张"]},
        {"title": "考核说明", "body": ["培训后闭卷考试，85 分合格", "不合格者暂停受理权限"], "hidden": True},
        {"title": "联系方式", "body": ["实名制稽核组 温晓光 " + w["mobile"], "IT 支撑中心值班 " + ctx.person("韩旭")["ext"]]},
    ]
    art = make_odp(slides, title="营业厅实名制与反诈受理规范培训", author="温晓光", created=dt(8, 25, 14))
    c.add(rel, art, fmt="odp",
          scenario="实名制稽核专员温晓光 8 月为各营业厅营业员准备的实名制与反诈受理培训 ODP 课件，备注里记了营业厅终端"
                   "本地管理员口令",
          planted=[P("credential", ctx.PW["hall"], "第 3 页演讲者备注", "营业厅终端本地管理员口令"),
                   P("phone", w["mobile"], "第 6 页"), P("phone", ctx.person("韩旭")["ext"], "第 6 页"),
                   P("person", w["name"], "第 6 页")],
          risks=["default_or_weak_password", "password_reuse", "plaintext_credential"],
          features=["speaker_notes", "hidden_slide", "doc_properties"])


def _antifraud_ofd(c, ctx):
    rel = "公文/关于开展涉诈号卡专项治理工作的通知.ofd"
    team = [ctx.person(n) for n in ("温晓光", "葛天宇", "柳青")]
    paras = [
        "九域通信股份有限公司沧澜分公司文件",
        "沧澜九域〔2026〕58 号",
        "关于开展涉诈号卡专项治理工作的通知",
        "各部门、各营业厅、各合作渠道：",
        "为落实电信网络诈骗治理要求，分公司决定于 2026 年 9 月至 11 月开展涉诈号卡专项治理。现将有关事项通知如下：",
        "一、治理范围：近 12 个月新入网的移动号卡、物联网卡及行业短信端口号码。",
        "二、治理重点：一证多号、异常批量开卡、冒名开户、短期内高频外呼与群发短信。",
        "三、工作要求：各营业厅于 9 月 30 日前完成自查，自查报告报送客户服务中心邮箱 kfzx@%s，"
        "联系人尚美玲，电话 %s。" % (ctx.D, ctx.person("尚美玲")["ext"]),
        "四、分公司成立专项核查组，对自查情况进行抽查，结果纳入渠道酬金考核。核查组成员：" +
        "；".join("%s（%s，%s）" % (p["name"], p["title"], p["mobile"]) for p in team) + "。",
        "九域通信股份有限公司沧澜分公司",
        "2026 年 9 月 2 日",
        MARK,
    ]
    art = make_ofd(paragraphs=paras, title="关于开展涉诈号卡专项治理工作的通知", author="综合部",
                   custom_data={"文号": "沧澜九域〔2026〕58 号", "密级": "内部"}, created=dt(9, 2, 9))
    c.add(rel, art, fmt="ofd",
          scenario="9 月 2 日分公司按上级反诈要求印发的涉诈号卡专项治理通知，营业厅店长从公文系统下载的是 OFD 版，附件列出了核查组成员手机号",
          planted=[P("email", "kfzx@" + ctx.D, "第三条"), P("organization", ctx.ORG["branch"], "落款"),
                   P("person", "尚美玲", "第三条"), P("phone", ctx.person("尚美玲")["ext"], "第三条")] +
                  [P("phone", p["mobile"], "第四条核查组") for p in team],
          risks=[], features=["doc_properties"])
