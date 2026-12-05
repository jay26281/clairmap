"""Word / PowerPoint / 老格式 / OpenDocument 文字与演示 / RTF / OFD。"""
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

from ._util import MARK, P, dt

# 其他模块引用的加密文件与口令
ZS_DOCX = "招生办/2026年本科招生录取工作方案（加密）.docx"
ZS_DOCX_PW = "Zs#Plan0618"


def build(c, ctx):
    _djbh_plan(c, ctx)
    _portal_handover(c, ctx)
    _hosting_docm(c, ctx)
    _admission_plan_encrypted(c, ctx)
    _grade_interface(c, ctx)
    _research_data_agreement(c, ctx)
    _freshman_review_manual(c, ctx)
    _security_report_pptx(c, ctx)
    _dorm_network_pptx(c, ctx)
    _library_orientation_pptm(c, ctx)
    _legacy_doc(c, ctx)
    _dorm_contract_rtf(c, ctx)
    _lab_guide_odt(c, ctx)
    _counselor_training_odp(c, ctx)
    _notice_ofd(c, ctx)


# ============================================================================================ docx
def _djbh_plan(c, ctx):
    rel = "信息化办公室/2026年网络安全等级保护测评整改方案.docx"
    S, N, DV = ctx.SYS, ctx.NET, ctx.DEVICES
    au, rv = ctx.person("罗静怡"), ctx.person("程立恒")
    mh = ctx.VENDOR["墨衡测评"]
    tpl = "https://templates.linlan-ut.example/office/lut-xxb-plan.dotx"
    wiki = "https://wiki.linlan-ut.example/security/djbh-2026?rev=12"
    unc = "file:///\\\\fs01.linlan-ut.example\\信息化办公室\\等保\\2026\\整改证据\\"
    b = Dx.DocxBuilder(author=au["name"], dt=dt(10, 28, 15))
    b.title("临澜理工大学 2026 年网络安全等级保护测评整改方案")
    b.subtitle("信息化办公室（网络中心）· 送审稿 · " + MARK)
    b.heading("一、背景", 1)
    b.paragraph("2026 年 10 月 12 日至 10 月 23 日，%s对我校三个第三级信息系统——教务管理系统、校园一卡通系统、"
                "统一身份认证平台——开展了年度等级保护测评。测评结论为“基本符合”，综合得分 76.4 分，"
                "较 2025 年下降 2.1 分，主要失分集中在身份鉴别、访问控制和安全审计三个控制点。"
                "测评组现场指出的问题中，有相当一部分与暑期迎新系统临时开放、宿舍网外包运维账号管理不规范有关。"
                % mh["name"], indent_first_chars=2)
    b.paragraph("按照学校网络安全和信息化领导小组 10 月 26 日会议要求，信息化办公室牵头编制本整改方案，"
                "教务处、后勤保障处（一卡通管理中心）、学生工作处、招生办公室会签。整改期限为 2026 年 11 月 1 日"
                "至 12 月 31 日，复测安排在寒假前最后一周。各业务部门对整改措施有异议的，应在收到方案后 3 个工作日内"
                "书面反馈，逾期视为同意。", indent_first_chars=2)
    b.heading("二、测评范围与定级", 1)
    b.table([
        ["系统名称", "等级", "主要组成", "", "责任部门"],
        ["", "", "应用 / 数据库", "地址", ""],
        [S["jwxt"]["name"], "第三级", "教务 Web、选课集群", "%s（%s）" % (S["jwxt"]["host"], S["jwxt"]["ip"]), "教务处"],
        ["", "", S["jwxt"]["db"], "10.111.20.12", ""],
        [S["ecard"]["name"], "第三级", "一卡通前置、圈存服务", "%s（%s）" % (S["ecard"]["host"], S["ecard"]["ip"]),
         "后勤保障处"],
        ["", "", S["ecard"]["db"], "10.111.30.11", ""],
        [S["cas"]["name"], "第三级", "CAS 服务集群", "%s（%s）" % (S["cas"]["host"], S["cas"]["ip"]), "信息化办公室"],
        ["", "", "OpenLDAP 主从", "10.111.10.21 / 10.111.10.22", ""],
    ], merges=[(0, 2, 0, 3), (0, 0, 1, 0), (0, 1, 1, 1), (0, 4, 1, 4), (2, 0, 3, 0), (2, 1, 3, 1), (2, 4, 3, 4),
               (4, 0, 5, 0), (4, 1, 5, 1), (4, 4, 5, 4), (6, 0, 7, 0), (6, 1, 7, 1), (6, 4, 7, 4)],
        col_widths_cm=[3.4, 1.6, 3.6, 4.6, 2.4])
    b.paragraph("学校其余信息系统（学工、科研、财务、招生、图书馆、在线课程平台）为第二级，本次不在测评范围内，"
                "但整改中涉及统一身份认证改造的部分，会同步影响这些系统的登录方式，相关部门需配合联调。", indent_first_chars=2)
    b.heading("三、高风险问题与整改措施", 1)
    b.paragraph([
        "测评共发现高风险问题 5 项。其中第 1 项涉及统一身份认证平台的 LDAP 管理账号：测评人员在 CAS 服务器 ",
        Dx.Del("10.111.10.19", author=rv["name"], dt=dt(10, 29, 9, 12)),
        Dx.Ins(S["cas"]["ip"], author=rv["name"], dt=dt(10, 29, 9, 12)),
        " 的部署目录中找到了明文保存的 LDAP 绑定口令，且该账号即为目录管理员 ",
        Dx.Comment(Dx.Run("cn=Manager"),
                   "Manager 口令目前还是 %s，杜文博说改了要同步改 6 个对接系统的配置，先排在 11 月 21 日凌晨窗口分两批改，别都挤一个晚上。"
                   % ctx.PW["cas"], author=rv["name"], initials="CLH", dt=dt(10, 29, 9, 20)),
        "。整改措施为新建只读绑定账号 cn=cas-bind，管理员口令改由信息化办公室密码库保管。",
    ], indent_first_chars=2)
    b.table([
        ["编号", "问题描述", "涉及资产", "整改措施", "完成时限"],
        ["H-01", "CAS 部署目录明文保存 LDAP 管理员口令", S["cas"]["host"], "改用只读绑定账号，配置加密", "11 月 15 日"],
        ["H-02", "一卡通数据库 sa 账号可从办公网直连，口令为系统简称加年份（2021 年由 Ecard@2018 更换而来）",
         "%s（%s）" % (S["ecard"]["host"], S["ecard"]["ip"]), "关闭 1433 跨区访问，sa 改强口令", "11 月 20 日"],
        ["H-03", "宿舍汇聚交换机外包运维账号多人共用", DV["dorm_agg"]["name"], "按人开户，接入 TACACS", "11 月 30 日"],
        ["H-04", "教务系统超级管理员未启用双因素认证", S["jwxt"]["host"], "接入 CAS 二次认证", "12 月 10 日"],
        ["H-05", "迎新系统开学后未下线，对公网开放管理后台", S["yx"]["host"], "下线并归档数据", "11 月 5 日"],
    ], col_widths_cm=[1.4, 5.0, 3.4, 4.0, 1.8])
    b.heading("四、网络边界与访问控制", 1)
    b.paragraph("数据中心防火墙 %s 现有策略 412 条，其中 96 条为 2023 年以前的临时策略且没有备注。整改要求按“业务区、"
                "一卡通专网、基础服务区、宿舍网”四个安全域重新梳理，宿舍网 %s 默认只允许访问 Portal 认证、DNS 和"
                "教务选课入口，其余业务一律经 SSL VPN 或统一门户访问。一卡通专网 %s 与办公网之间只保留圈存前置到"
                "银行前置机的单向通道。" % (DV["fw_dc"]["name"], N["dorm"], N["ecard"]), indent_first_chars=2)
    b.paragraph("出口路由器 %s 的教育网链路（%s）与运营商链路（%s）分别做源地址校验，禁止宿舍网地址直接出现在"
                "数据中心入向流量中。网络设备管理口统一收敛到 %s，只允许运维堡垒机 %s 发起 SSH。"
                % (DV["br"]["name"], DV["br"]["wan"], DV["br"]["wan2"], N["netmgmt"], S["bastion"]["ip"]),
                indent_first_chars=2)
    b.heading("五、身份鉴别与口令管理", 1)
    b.numbered([
        "所有三级系统管理账号口令长度不少于 12 位，包含大小写字母、数字和特殊字符，90 天更换一次。",
        "禁止以“系统简称 + 年份”“姓名拼音 + 123”等模式设置口令，已发现的 23 个此类账号限期修改。",
        "外包单位账号一人一号，合同到期当日由业务部门提出注销申请，信息化办公室 1 个工作日内注销。",
        "新生初始口令不再使用身份证号后六位，改为迎新系统随机生成并通过短信下发，首次登录强制修改。",
        ("统一身份认证平台对连续 5 次登录失败的账号锁定 15 分钟，并向本人发送短信提醒。", 1),
    ])
    b.heading("六、安全审计", 1)
    b.paragraph("教务、一卡通、统一身份认证三套系统的应用日志与数据库审计日志统一接入日志审计平台，保存不少于"
                "六个月。CAS 登录日志需记录来源地址、浏览器标识、认证结果和所访问的业务系统，异常登录（同一账号"
                "10 分钟内从三个以上城市登录）实时告警到网络安全专员。", indent_first_chars=2)
    b.paragraph("整改证据（配置截图、策略导出、会议纪要）统一归档到信息化办公室共享目录，按问题编号分文件夹存放。",
                indent_first_chars=2)
    b.hyperlink("整改证据目录", unc, prefix="证据归档：")
    b.hyperlink("等保工作 Wiki", wiki, prefix="进度跟踪：")
    b.heading("七、进度与分工", 1)
    b.bullets(["信息化办公室：方案归口、统一身份认证改造、防火墙策略梳理、复测组织。",
               "教务处：教务系统管理员账号清理、双因素认证上线前的用户告知。",
               "后勤保障处：一卡通数据库账号改造，与卡联通达协调停机窗口。",
               "学生工作处、招生办公室：迎新系统数据归档与下线确认。"])
    b.paragraph("联系人：%s（%s，%s）。" % (au["name"], au["mobile"], au["email"]))
    b.header("临澜理工大学 信息化办公室 内部资料 " + MARK)
    b.footer(MARK, page_number=True)
    b.properties(title="2026年网络安全等级保护测评整改方案", subject="等级保护整改", author=au["name"],
                 last_modified_by=rv["name"], company=ctx.ORG["full"], manager=rv["name"],
                 keywords="等保;整改;统一身份认证;" + MARK, description="送审稿，领导小组会议后修订",
                 category="技术方案", revision=5, custom={"密级": "内部", "文件编号": "LUT-XXB-2026-031"})
    b.attached_template(tpl)
    c.add(rel, b.build(), fmt="docx",
          scenario="信息化办公室网络安全专员罗静怡 2026 年 10 月底根据墨衡测评的现场结论编写、主任程立恒审改的等保整改方案，"
                   "主任在批注里写出了 LDAP 管理员口令",
          planted=[P("credential", ctx.PW["cas"], "批注（程立恒，10 月 29 日）", "统一身份认证 LDAP Manager 口令"),
                   P("ip", S["cas"]["ip"], "第三节插入修订"), P("ip", "10.111.10.19", "第三节被删去的旧 LDAP 地址（删除修订）"),
                   P("host", S["cas"]["host"], "第三节表格 H-01"), P("host", S["ecard"]["host"], "第二节表格"),
                   P("ip", S["ecard"]["ip"], "第二节表格"), P("cidr", N["dorm"], "第四节正文"),
                   P("cidr", N["ecard"], "第四节正文"), P("ip", DV["br"]["wan"], "第四节正文"),
                   P("business_system", S["jwxt"]["name"], "第二节表格"),
                   P("business_system", S["ecard"]["name"], "第二节表格"),
                   P("organization", ctx.VENDOR["墨衡测评"]["name"], "第一节正文"),
                   P("url", tpl, "settings.xml 远程模板"), P("url", wiki, "超链接"),
                   P("phone", au["mobile"], "第七节联系人"), P("email", au["email"], "第七节联系人"),
                   P("person", rv["name"], "文档属性 Manager / LastModifiedBy"),
                   P("organization", ctx.ORG["full"], "文档属性 Company")],
          risks=["plaintext_credential", "privileged_account_exposure", "sensitive_hidden_content",
                 "external_reference_honeytoken"],
          features=["comment", "revision", "merged_cells", "multi_row_header", "doc_properties", "external_template",
                    "unc_path"])


def _radius_terminal(ctx):
    return IMG.terminal_screenshot([
        ("[root@radius01 ~]#", "systemctl status radiusd | head -3",
         ["● radiusd.service - FreeRADIUS multi-protocol policy server",
          "   Active: active (running) since Mon 2026-08-31 07:42:18 CST"]),
        ("[root@radius01 ~]#", "radtest 202631010007 Lut@0007 127.0.0.1 0 testing123",
         ["Sent Access-Request Id 41 from 0.0.0.0:51822 to 127.0.0.1:1812",
          "Received Access-Accept Id 41 from 127.0.0.1:1812"]),
        ("[root@radius01 ~]#", "grep -c Access-Accept /var/log/radius/radius.log", ["18342"]),
    ], title="root@radius01 (10.111.1.41)", fmt="png", theme="linux", width=900, min_rows=12)


def _portal_handover(c, ctx):
    rel = "网络中心/校园网认证系统交接说明（周博文→陈思远）.docx"
    S = ctx.SYS["portal"]
    a, bp = ctx.person("周博文"), ctx.person("陈思远")
    qy = ctx.VENDOR["青柚网络"]
    shot = _radius_terminal(ctx)
    b = Dx.DocxBuilder(author=a["name"], dt=dt(9, 8, 17, 30))
    b.title("校园网认证系统（Portal / RADIUS）交接说明")
    b.subtitle("信息化办公室网络组 · 交接人 %s · 接收人 %s · %s" % (a["name"], bp["name"], MARK))
    b.heading("1. 交接原因与范围", 1)
    b.paragraph("本人自 2026 年 9 月 14 日起借调学校数据治理专班，校园网认证系统的日常维护移交陈思远。交接正值迎新"
                "结束、宿舍网在线用户从暑期的不到 800 人回升到 2.1 万人的阶段，交接期间不做任何版本升级和策略调整。"
                "本说明覆盖 Portal 认证服务器、FreeRADIUS、计费与套餐数据库、宿舍汇聚交换机上的认证配置，以及与"
                "青柚网络外包运维人员的分工。", indent_first_chars=2)
    b.heading("2. 设备与服务", 1)
    b.table([
        ["组件", "主机 / 地址", "说明"],
        ["Portal 认证页面", "%s / %s" % (S["host"], S["ip"]), "Nginx + 认证网关，宿舍与无线共用"],
        ["RADIUS 主", "radius01 / 10.111.1.41", "FreeRADIUS 3.0，UDP 1812/1813"],
        ["RADIUS 备", "radius02 / 10.111.1.42", "主备之间每 5 分钟同步一次用户表"],
        ["认证数据库", "radius-db / 10.111.1.43", "MySQL radius 库，radcheck / radacct 两张大表"],
        ["宿舍汇聚", "%s / %s" % (ctx.DEVICES["dorm_agg"]["name"], ctx.DEVICES["dorm_agg"]["ip"]),
         "东区网关 %s" % ctx.DEVICES["dorm_agg"]["gw"]],
        ["外包驻场", "%s %s" % (qy["short"], qy["contact"]), "电话 " + qy["mobile"]],
    ], col_widths_cm=[2.8, 5.4, 6.8])
    b.heading("3. 账号与密钥", 1)
    b.paragraph(["Portal 服务器和两台 RADIUS 服务器的 root 口令已登记在网络组密码本中。RADIUS 与宿舍汇聚交换机、"
                 "无线控制器、Portal 网关之间使用同一个共享密钥，",
                 Dx.Run("当前共享密钥 %s，2023 年开通东区宿舍时设置，至今未换；数据库 radius 用户口令同为此值。"
                        % ctx.PW["radius"], hidden=True),
                 "更换共享密钥需要所有 NAS 设备同时修改，建议安排在寒假离校后。"], indent_first_chars=2)
    b.paragraph("学生账号即 12 位学号，迎新期间初始口令为“Lut@ + 学号后四位”，下图是 8 月 31 日开通前用 radtest "
                "测试时的截图。宿舍网外包人员只授予 Portal 后台“在线用户查询、强制下线”两项权限，不授予套餐修改权限。",
                indent_first_chars=2)
    b.image(shot.data, width_cm=14, descr="RADIUS 服务状态与 radtest 测试截图", caption="图 1 RADIUS 服务状态与测试认证")
    b.heading("4. 日常工作", 1)
    b.numbered(["每天 8:00、22:30 两个高峰前检查 radiusd 进程与 radacct 表写入延迟，延迟超过 30 秒通知数据库管理员沈嘉树。",
                "每周一导出上周 Portal 登录失败 TOP20 账号，交学生工作处核实是否存在账号出借。",
                "每月 1 日清理 radacct 中 6 个月以前的记录，导出后压缩归档到网络组共享目录。",
                "宿舍楼栋交换机掉线时，先在汇聚交换机上查看端口状态，再联系青柚网络驻场人员到楼栋弱电间。"])
    b.heading("5. 遗留问题", 1)
    b.bullets(["西区 12 号楼 3 层交换机上联光模块老化，9 月已出现两次闪断，备件已申请。",
               "Portal 页面的“记住密码”功能把口令保存在浏览器本地存储中，测评组建议取消，需要澜数智校配合改页面。",
               "毕业生账号在 7 月 15 日已批量停用，但仍有 312 个延期毕业学生的账号需要人工恢复。"])
    b.heading("6. 故障处置要点", 1)
    b.paragraph("大面积认证失败时，首先确认 radiusd 进程和数据库连接是否正常，其次看宿舍汇聚交换机到 RADIUS 的 UDP 1812 "
                "是否可达。2026 年 3 月 2 日开学当天出现过一次因 radacct 表锁等待导致的认证超时，当时临时把记账请求改为"
                "异步写入，问题在 20 分钟内恢复。处理过程中不要重启数据库，否则在线用户的记账数据会丢失，影响学生网费结算。",
                indent_first_chars=2)
    b.paragraph("个别学生反映“认证成功但打不开网页”时，多数是终端 DNS 被修改或开启了代理，请宿舍网驻场人员上门协助，"
                "不要在服务器上为单个用户放开策略。涉及校外投诉或疑似私接路由器转售网络的，交学生工作处处理。",
                indent_first_chars=2)
    b.paragraph("接收人在交接后两周内应完成：独立执行一次 radacct 归档、跟随驻场人员巡检一次东区宿舍弱电间、阅读近一年的"
                "认证系统故障记录。熟悉期内如需修改认证策略，须先在网络组内部群里说明并获得程立恒主任同意。",
                indent_first_chars=2)
    b.paragraph("交接人：%s（工号 %s，手机 %s）    接收人：%s（工号 %s，手机 %s）    监交：程立恒"
                % (a["name"], a["emp_id"], a["mobile"], bp["name"], bp["emp_id"], bp["mobile"]))
    b.header("网络组内部交接资料 " + MARK)
    b.footer(MARK, page_number=True)
    b.properties(title="校园网认证系统交接说明", author=a["name"], last_modified_by=a["name"], company=ctx.ORG["full"],
                 keywords="Portal;RADIUS;交接;" + MARK)
    c.add(rel, b.build(), fmt="docx",
          scenario="网络组组长周博文 2026 年 9 月借调前写给陈思远的校园网认证系统交接说明，RADIUS 共享密钥写成隐藏文字，"
                   "正文贴了迎新前 radtest 测试的终端截图",
          planted=[P("credential", ctx.PW["radius"], "第 3 节隐藏文字", "RADIUS 共享密钥 / radius 库口令"),
                   P("credential", "Lut@0007", "图 1 截图（radtest 命令）", "新生 202631010007 初始口令"),
                   P("account", "202631010007", "图 1 截图（radtest 命令）"),
                   P("ip", S["ip"], "第 2 节表格"), P("ip", "10.111.1.41", "图 1 截图标题"), P("host", S["host"], "第 2 节表格"),
                   P("ip", "10.111.1.43", "第 2 节表格"), P("phone", qy["mobile"], "第 2 节表格"),
                   P("phone", a["mobile"], "签字栏"), P("phone", bp["mobile"], "签字栏"),
                   P("person", a["name"], "签字栏"), P("person", bp["name"], "签字栏"),
                   P("business_system", S["name"], "标题")],
          risks=["plaintext_credential", "sensitive_hidden_content", "password_reuse"],
          features=["hidden_text", "embedded_image_ocr", "doc_properties"], ocr_text=shot.meta["ocr_lines"])


def _hosting_docm(c, ctx):
    rel = "信息化办公室/服务器托管申请单-计算机学院-202609.docm"
    ap, op = ctx.person("谢文韬"), ctx.person("林雨桐")
    g = ctx.GPU_SERVERS
    b = Dx.DocxBuilder(author=op["name"], dt=dt(9, 22, 10, 15))
    b.title("临澜理工大学数据中心服务器托管申请单")
    b.subtitle("编号 TG-2026-0917 · " + MARK)
    b.paragraph("根据《临澜理工大学数据中心服务器托管管理办法》，二级单位自购服务器进入学校数据中心托管，须填写本申请单，"
                "经单位负责人、信息化办公室审批后上架。托管设备的操作系统安全、应用安全由申请单位负责，信息化办公室"
                "负责机房环境、网络接入和边界防护。托管期限一般为一年，到期前一个月申请续期。", indent_first_chars=2)
    b.table([
        ["申请单位", "计算机学院智能计算实验室", "", "负责人", ap["name"]],
        ["联系电话", ap["mobile"], "", "邮箱", ap["email"]],
        ["设备", "GPU 服务器 6 台（%s 2 台、%s 4 台）" % (g[0]["gpus"], g[2]["gpus"]), "", "", ""],
        ["用途", "深度学习课程实验与研究生科研训练，校内共享", "", "期限", "2026-10-01 至 2027-09-30"],
        ["网络需求", "%s，仅校园网访问，不开放公网" % ctx.NET["gpu"], "", "", ""],
        ["机柜", "数据中心 B 区 B07、B08", "", "功率", "每柜 12kW"],
    ], merges=[(0, 1, 0, 2), (1, 1, 1, 2), (2, 1, 2, 4), (3, 1, 3, 2), (4, 1, 4, 4), (5, 1, 5, 2)],
        col_widths_cm=[2.4, 4.8, 1.0, 2.0, 4.8])
    b.heading("开通信息（信息化办公室填写）", 2)
    b.paragraph("管理地址：%s 至 %s；带外管理口统一接入 B 区管理交换机，BMC 账号 ADMIN 初始口令保持出厂值，"
                "由申请单位上架后自行修改。" % (g[0]["ip"], g[-1]["ip"]))
    b.paragraph("实验室要求开通共享登录账号 labshare 供课程使用，初始口令 %s，已提醒申请单位对学生账号分开管理、"
                "课程结束后回收。" % ctx.PW["hpc"])
    b.heading("申请单位承诺", 2)
    b.numbered(["托管设备只用于申报的教学科研用途，不搭建对外服务、不转租、不挖矿。",
                "设备操作系统和深度学习框架保持安全更新，发现高危漏洞 7 日内修复。",
                "学生账号一人一号，毕业或课程结束后 15 日内注销，不得长期使用共享账号。",
                "托管设备产生的日志保存不少于六个月，配合学校安全检查。"])
    b.heading("审批意见", 2)
    b.paragraph("学院意见：同意托管，实验室安排专人维护。院长 郑一鸣  2026-09-18")
    b.paragraph("信息化办公室意见：同意上架，共享账号问题列入下学期检查项。系统管理员 %s  主任 程立恒  2026-09-22" % op["name"])
    b.heading("上架记录（机房值班填写）", 2)
    b.table([["日期", "机柜 / U 位", "设备", "管理地址", "上架人"]] +
            [["2026-09-2%d" % (4 + k // 3), "B0%d / U%02d-U%02d" % (7 + k // 3, 3 + (k % 3) * 8, 6 + (k % 3) * 8),
              s["host"].split(".")[0], s["ip"], "唐浩然"] for k, s in enumerate(g)],
            col_widths_cm=[2.4, 3.2, 2.6, 3.2, 2.0])
    b.heading("托管期间的运维约定", 2)
    b.paragraph("托管设备的网络接入只开放申请单中列明的端口：SSH 22 只对校园网开放，Jupyter 与 TensorBoard 的 8888、6006 "
                "端口只对计算机学院办公网和 A503、A505 两间实验机房开放，不得对宿舍网直接开放。学生在宿舍使用 GPU "
                "资源的，须先登录学校 SSL VPN，再经高性能计算平台的登录节点提交作业，不允许直接 SSH 到 GPU 服务器。",
                indent_first_chars=2)
    b.paragraph("实验室应指定一名教师作为托管设备的安全责任人，一名研究生助管负责日常账号开通与回收。每学期开学第二周，"
                "信息化办公室对托管设备做一次漏洞扫描，扫描结果发给安全责任人，高危漏洞在 7 日内修复并回复。连续两次"
                "扫描发现同一高危漏洞未修复的，信息化办公室有权暂停该设备的网络接入，直至修复完成。", indent_first_chars=2)
    b.paragraph("机房实行门禁登记，申请单位人员进入数据中心 B 区须提前一天在运维工单系统预约，由机房值班人员陪同。"
                "设备硬盘、内存等部件更换时，旧部件由申请单位带离并自行销毁，不得遗留在机房。", indent_first_chars=2)
    b.paragraph("注：托管期间设备断电、硬盘更换须提前在运维工单系统报备；设备迁出时由申请单位负责数据擦除，并在本单"
                "背面签字确认。", indent_first_chars=2)
    b.properties(title="服务器托管申请单", author=op["name"], company=ctx.ORG["full"], keywords="托管;GPU;" + MARK)
    vba = ("Attribute VB_Name = \"Module1\"\n"
           "' 托管申请单：汇总上架记录中的 U 位数（虚构测试宏）\n"
           "Sub CountRackUnits()\n"
           "    Dim t As Table, i As Integer, n As Integer\n"
           "    Set t = ActiveDocument.Tables(2)\n"
           "    For i = 2 To t.Rows.Count\n"
           "        n = n + 4\n"
           "    Next i\n"
           "    MsgBox \"本次上架共占用 \" & n & \" U\"\n"
           "End Sub\n")
    c.add(rel, b.build(macro=True, vba_module_code=vba), fmt="docm",
          scenario="系统管理员林雨桐 2026 年 9 月为计算机学院 6 台 GPU 服务器办理数据中心托管时填写的带宏申请单，"
                   "开通信息里写明了实验室共享账号初始口令",
          planted=[P("credential", ctx.PW["hpc"], "开通信息第 2 段", "GPU 服务器共享账号 labshare 初始口令"),
                   P("account", "labshare", "开通信息第 2 段"), P("account", "ADMIN", "开通信息第 1 段（BMC）"),
                   P("ip", g[0]["ip"], "开通信息第 1 段"), P("cidr", ctx.NET["gpu"], "申请表 网络需求"),
                   P("phone", ap["mobile"], "申请表"), P("email", ap["email"], "申请表"), P("person", ap["name"], "申请表"),
                   P("host", g[1]["host"].split(".")[0], "上架记录表")],
          risks=["plaintext_credential", "password_reuse"],
          features=["macro_flag", "merged_cells", "doc_properties"])


def _admission_plan_encrypted(c, ctx):
    rel = ZS_DOCX
    au = ctx.person("苏雨萱")
    team = [ctx.person(n) for n in ("任志远", "苏雨萱", "卢俊杰", "沈嘉树", "罗静怡", "冯晓楠", "唐浩然",
                                    "曹雅琴", "邓佳琪", "白若曦", "袁梦洁", "万鹏程")]
    b = Dx.DocxBuilder(author=au["name"], dt=dt(6, 18, 16))
    b.title("临澜理工大学 2026 年本科招生录取工作方案")
    b.subtitle("招生办公室 · 内部工作文件 · " + MARK)
    b.heading("一、工作目标", 1)
    b.paragraph("2026 年学校在 28 个省份安排本科招生计划 6,420 人，其中普通类 5,860 人、艺术类 180 人、中外合作办学 "
                "220 人、专项计划 160 人。录取工作坚持“学校负责、招办监督”，确保录取过程公平、公正、公开，确保考生"
                "数据在下载、传输、存储、使用各环节的安全。", indent_first_chars=2)
    b.heading("二、组织机构与分工", 1)
    b.table([["岗位", "姓名", "部门", "手机", "职责"]] +
            [[r, p["name"], p["dept"], p["mobile"], d] for r, p, d in zip(
                ["录取组长", "录取科", "系统保障", "数据库", "网络安全", "应用保障", "机房与终端",
                 "学籍对接", "迎新对接", "公寓与报到", "咨询热线", "场所与后勤"], team,
                ["总体负责、签发录取名单", "投档审核、退档复核", "招生录取系统运行与数据导入",
                 "录取库备份与恢复", "录取场所网络隔离与终端检查", "招生录取系统接口与页面支持",
                 "录取场所计算机、打印机与 UPS 维护", "复查录取名册与学籍注册衔接",
                 "录取数据导迎新系统与宿舍预分配", "新生报到与宿舍调度衔接",
                 "招生咨询热线排班与话务解答", "录取场所封闭管理与后勤保障"])],
            col_widths_cm=[2.2, 1.8, 3.2, 3.0, 4.8])
    b.heading("三、录取场所与网络安排", 1)
    b.paragraph("录取场所设在图书馆五楼 512 会议室，7 月 8 日至 8 月 10 日封闭使用。录取用计算机 12 台，统一由信息化办公室"
                "安装加固镜像，只能访问省级招生考试机构的远程录取系统和学校招生录取系统 %s。录取专网与校园网物理隔离，"
                "出口经教育网专线，禁止使用无线网卡和手机热点。" % ctx.SYS["zs"]["host"], indent_first_chars=2)
    b.paragraph("考生电子档案下载后只保存在招生录取系统服务器 %s 的加密目录中，录取用计算机不得保存考生档案副本。"
                "每天录取结束后由数据库管理员进行全量备份，备份介质存放在招生办保险柜，双人双锁。"
                % ctx.SYS["zs"]["ip"], indent_first_chars=2)
    b.heading("四、录取工作流程", 1)
    b.numbered(["省级招生考试机构投档后，录取科在 2 小时内完成投档考生名单核对，发现分数、科目要求不符的提出退档意见。",
                "专业录取按“分数优先、遵循志愿”规则由系统自动分配，人工调整须两人复核并记录原因。",
                "退档、调剂结果报录取组长审批后上传省级系统，退档考生名单在录取结束后统一归档。",
                "录取结束后 3 个工作日内生成录取名册，交学生工作处、教务处用于迎新和学籍注册。"])
    b.heading("五、数据安全要求", 1)
    b.paragraph("考生数据包括姓名、身份证号、考生号、成绩、联系电话、家庭住址等敏感个人信息，任何人不得以任何方式向"
                "无关人员提供。向学院、学生工作处提供录取数据时，只提供工作必需的字段，并通过学校邮件系统发送加密压缩包，"
                "解压口令通过电话或即时通讯单独告知，不得与压缩包放在同一封邮件里。", indent_first_chars=2)
    b.paragraph("录取期间发现数据泄露、系统异常或网络攻击迹象的，系统保障人员应立即断开录取专网与外部连接，报告录取组长"
                "和信息化办公室，并保留现场日志。录取结束后，招生录取系统中当年考生数据仅保留录取所需字段，其余字段在"
                "迎新结束后统一脱敏。", indent_first_chars=2)
    b.heading("六、应急预案", 1)
    b.paragraph("录取专线中断时，切换至备用 4G 专用终端继续与省级系统通信，备用终端由招生办保管，开机口令只告知录取组长和"
                "系统保障人员。学校招生录取系统故障时，启用 7 月 7 日完成的备份环境，恢复时间目标为 2 小时。停电情况下"
                "录取场所 UPS 可维持 40 分钟，期间暂停所有录取操作，确保已提交数据一致。", indent_first_chars=2)
    b.paragraph("录取工作人员须签署保密承诺书，录取期间手机统一存放在录取场所门口的储物柜中，工作时间不得携带进入。"
                "录取场所进出实行登记，非录取工作人员一律不得入内，校领导检查时由录取组长陪同。", indent_first_chars=2)
    b.heading("七、信息公开与咨询", 1)
    b.paragraph("录取结果通过学校本科招生网和招生录取系统考生查询入口同步公开，考生凭考生号和身份证号后四位查询。"
                "录取通知书 EMS 单号在发出后 2 个工作日内录入系统，考生可在查询页面看到寄递进度。招生咨询电话在录取期间"
                "每天 8:00 至 22:00 有人值守，值班人员只回答政策和进度问题，不在电话中透露任何考生的分数和排名。",
                indent_first_chars=2)
    b.paragraph("本方案经学校招生工作领导小组审议通过后执行，未尽事宜由招生办公室负责解释。合作办学项目的录取工作另行"
                "制定细则，与外方院校交换录取数据前须签订数据处理协议。", indent_first_chars=2)
    b.properties(title="2026年本科招生录取工作方案", author=au["name"], company=ctx.ORG["full"], keywords="招生;录取;" + MARK)
    data = ooxml_encrypt.encrypt_ooxml(b.build().data, ZS_DOCX_PW, rng=c.rng(rel))
    c.add(rel, data, fmt="docx", password=ZS_DOCX_PW,
          scenario="招生办录取科科长苏雨萱 2026 年 6 月 18 日编制的本科招生录取工作方案，含录取组人员手机号，"
                   "按领导小组要求以 Word 口令加密后分发",
          planted=[P("person", "任志远", "第二节表格"), P("phone", team[0]["mobile"], "第二节表格"),
                   P("phone", team[2]["mobile"], "第二节表格"), P("phone", team[4]["mobile"], "第二节表格")] +
                  [P("phone", team[k]["mobile"], "第二节表格") for k in (5, 6, 7, 8, 9, 10, 11)] +
                  [P("person", team[7]["name"], "第二节表格"), P("person", team[9]["name"], "第二节表格"),
                   P("host", ctx.SYS["zs"]["host"], "第三节"), P("ip", ctx.SYS["zs"]["ip"], "第三节"),
                   P("department", "招生办公室", "第二节表格")],
          risks=["bulk_pii_exposure"], features=["password_required"])


def _grade_interface(c, ctx):
    rel = "教务处/教务系统成绩接口与数据交换规范V2.1.docx"
    J = ctx.SYS["jwxt"]
    au, rv = ctx.person("何婉清"), ctx.person("冯晓楠")
    old_tok = "jw-sync-2024-5a91c0d3"
    new_tok = "jw-sync-2026-e47b19f2c6"
    b = Dx.DocxBuilder(author=au["name"], dt=dt(4, 16, 10), track_revisions=True)
    b.title("教务管理系统成绩接口与数据交换规范")
    b.subtitle("V2.1 · 教务处 / 信息化办公室 · " + MARK)
    b.heading("1 适用范围", 1)
    b.paragraph("本规范规定教务管理系统（%s）向学工系统、在线课程平台、研究生系统、数据中台提供成绩、课表、学籍数据的"
                "接口方式、字段定义、调用频率与安全要求。V2.1 在 V2.0 基础上增加了课程平台回写平时成绩的接口，并调整了"
                "接口令牌的轮换周期。" % J["host"], indent_first_chars=2)
    b.heading("2 接口总体约定", 1)
    b.bullets(["接口统一走 HTTPS，基础地址 https://%s/openapi/v2/，校外不可访问。" % J["host"],
               "调用方在请求头 X-Jw-Token 中携带令牌，令牌由信息化办公室按调用方分别发放。",
               "成绩类接口只允许在每天 01:00—06:00 批量拉取，白天只允许按学号单条查询。",
               "所有返回的身份证号、手机号字段默认脱敏，确需明文的调用方须单独审批。"])
    b.heading("3 成绩查询接口", 1)
    b.table([["参数", "类型", "必填", "说明"],
             ["xh", "string(12)", "是", "学号"], ["xnxq", "string(11)", "是", "学年学期，如 2025-2026-2"],
             ["kch", "string(10)", "否", "课程号，为空返回该学期全部课程"],
             ["fields", "string", "否", "返回字段，默认 kcmc,xf,cj,jd"]], col_widths_cm=[2.4, 2.8, 1.4, 8.4])
    b.paragraph("返回示例中 cj 为百分制成绩，等级制课程返回“优、良、中、及格、不及格”，jd 为绩点，保留两位小数。补考、重修"
                "成绩以 cjbz 字段区分，课程平台不得覆盖期末考试成绩。", indent_first_chars=2)
    b.heading("4 平时成绩回写接口（新增）", 1)
    b.paragraph("在线课程平台在课程结束后一周内，将平时成绩（作业、测验、讨论）按教学班回写教务系统，教务系统只接受任课"
                "教师在课程平台点击“确认提交”后生成的批次。回写失败的记录在课程平台“同步日志”中可查，教务处每天上午"
                "核对一次失败记录。", indent_first_chars=2)
    b.heading("5 令牌与账号", 1)
    b.paragraph(["学工系统、课程平台共用的同步令牌由",
                 Dx.Del(old_tok, author=rv["name"], dt=dt(4, 20, 14, 5)),
                 Dx.Ins(new_tok, author=rv["name"], dt=dt(4, 20, 14, 5)),
                 "调整为按调用方分别发放（见附表，附表不随文档外发），令牌每学期更换一次。"], indent_first_chars=2)
    b.paragraph(["夜间批量接口直连教务库只读视图，账号 %s，" % J["admin"],
                 Dx.Ins("口令 %s，" % J["pw"], author=rv["name"], dt=dt(4, 20, 14, 8)),
                 "只授予 V_CJ、V_KB、V_XJ 三个视图的查询权限。"], indent_first_chars=2)
    b.heading("6 调用频率与限流", 1)
    b.paragraph("单个调用方白天每分钟不超过 120 次请求，夜间批量每批不超过 5,000 条。选课高峰期间（每学期第 16 周、第 1 周）"
                "教务系统对所有成绩接口限流到每分钟 30 次，调用方应避开该时段。超限请求返回 HTTP 429，调用方须做指数退避，"
                "连续触发限流的令牌会被临时冻结 1 小时。", indent_first_chars=2)
    b.heading("7 错误码与数据质量", 1)
    b.paragraph("接口统一以 JSON 返回，code 为 0 表示成功；1001 表示令牌无效或已过期，1002 表示调用方没有该字段的权限，"
                "1003 表示请求时段不在允许范围内，2001 表示学号不存在，2002 表示该学期没有成绩记录。调用方遇到 1001、1002 时"
                "不得自动重试，应联系信息化办公室核实权限。教务处每学期末对接口返回数据和教务库原始数据做一次抽样比对，"
                "抽样不少于 500 条，差异率超过千分之一的暂停该接口的批量拉取，直到差异原因查明。", indent_first_chars=2)
    b.heading("8 变更记录", 1)
    b.table([["版本", "日期", "修改人", "内容"],
             ["V2.0", "2025-09-01", "何婉清", "统一字段命名，增加学籍接口"],
             ["V2.1", "2026-04-20", rv["name"], "增加平时成绩回写；令牌按调用方发放；补充限流规则"]],
            col_widths_cm=[1.6, 2.4, 2.0, 9.0])
    b.paragraph("接口问题联系：信息化办公室 %s（%s），教务处 %s（%s）。" % (rv["name"], rv["email"], au["name"], au["ext"]))
    b.paragraph("本规范适用于学校自建和外包开发的全部调用方，澜数智校等外包单位在合同期内按本规范对接，合同结束时由教务处"
                "通知信息化办公室吊销其令牌。调用方需要新增字段的，提交书面申请说明用途和保存期限，经教务处、信息化办公室"
                "共同审批后，在下一个版本中统一发布，不接受临时口头增加字段。", indent_first_chars=2)
    b.footer(MARK, page_number=True)
    b.properties(title="教务系统成绩接口与数据交换规范V2.1", author=au["name"], last_modified_by=rv["name"],
                 company=ctx.ORG["full"], keywords="教务;接口;" + MARK)
    c.add(rel, b.build(), fmt="docx",
          scenario="教务处何婉清 2026 年 4 月起草、信息化办公室冯晓楠以修订模式修改的成绩接口规范 V2.1，"
                   "删除修订里留着旧同步令牌，插入修订里补写了教务库只读账号口令",
          planted=[P("credential", old_tok, "第 5 节删除修订", "旧同步令牌"),
                   P("credential", new_tok, "第 5 节插入修订", "新同步令牌"),
                   P("credential", J["pw"], "第 5 节插入修订", "教务库 jw_app 口令"),
                   P("account", J["admin"], "第 5 节"), P("host", J["host"], "第 1 节"),
                   P("url", "https://%s/openapi/v2/" % J["host"], "第 2 节"),
                   P("email", rv["email"], "联系方式"), P("phone", au["ext"], "联系方式"),
                   P("person", rv["name"], "修订作者 / 变更记录")],
          risks=["plaintext_credential", "sensitive_hidden_content", "password_reuse"],
          features=["revision", "doc_properties"])


def _research_data_agreement(c, ctx):
    rel = "科研处/科研数据共享协议（智能计算实验室-星算云图）.docx"
    V = ctx.VENDOR["星算云图"]
    au, hm = ctx.person("彭诗涵"), ctx.person("韩沐阳")
    sftp_pw = "Xs#Sftp2026share"
    b = Dx.DocxBuilder(author=au["name"], dt=dt(5, 9, 11))
    b.title("科研数据共享与使用协议")
    b.subtitle("协议编号 LUT-KY-SJ-2026-008 · " + MARK)
    b.paragraph("甲方：%s（以下简称甲方，项目承担单位：计算机学院智能计算实验室）" % ctx.ORG["full"])
    b.paragraph("乙方：%s（以下简称乙方）" % V["name"])
    b.paragraph("鉴于甲方承担省自然科学基金重点项目“面向校园能耗的时空预测模型研究”（项目编号 LZ26F020013，虚构），"
                "需要乙方提供高性能计算资源并共同处理项目数据；乙方同意在本协议约定的范围内使用甲方数据。双方经协商一致，"
                "订立本协议。", indent_first_chars=2)
    b.heading("第一条 共享数据范围", 1)
    b.paragraph("甲方向乙方提供的数据为 2023 年 1 月至 2026 年 3 月全校 112 栋楼宇的电表分时读数、教学楼教室排课占用率、"
                "宿舍楼门禁通行人次的小时级汇总，共约 3.8 亿条记录。数据已去除学号、姓名、卡号等可识别个人身份的字段，"
                "门禁数据只保留楼栋和小时粒度的人次统计。", indent_first_chars=2)
    b.table([["数据集", "时间范围", "记录数", "脱敏方式", "存放位置"],
             ["楼宇分时电量", "2023-01 至 2026-03", "2.9 亿", "无个人信息", "HPC /share/energy"],
             ["教室占用率", "2023-02 至 2026-01", "0.6 亿", "去除教师工号", "HPC /share/room"],
             ["门禁通行人次", "2023-09 至 2026-03", "0.3 亿", "聚合到楼栋小时", "HPC /share/access"]],
            col_widths_cm=[2.8, 3.0, 1.8, 3.2, 4.2])
    b.heading("第二条 数据使用方式", 1)
    b.paragraph(["数据不出甲方高性能计算平台（%s），乙方人员通过甲方开通的项目账号登录计算，" % ctx.SYS["hpc"]["host"],
                 Dx.Comment(Dx.Run("中间结果经 SFTP 交换目录传递"),
                            "交换目录 sftp://hpc-xfer.%s/proj/lz26，账号 xs_proj，口令 %s，祁思琦那边已确认能登录。"
                            % (ctx.D, sftp_pw), author=hm["name"], initials="HMY", dt=dt(5, 10, 21, 40)),
                 "。乙方不得将原始数据下载到乙方自有设备，不得与第三方共享。"], indent_first_chars=2)
    b.heading("第三条 安全与保密", 1)
    b.numbered(["乙方指定祁思琦为数据联系人，人员变动须提前 5 个工作日书面通知甲方。",
                "乙方人员账号仅在协议期内有效，协议终止后甲方立即停用并删除乙方产生的临时数据。",
                "双方发现数据泄露或疑似泄露的，应在 24 小时内通知对方并配合调查。",
                "发表论文、申请专利涉及本协议数据的，须在致谢或说明中注明数据来源，并经甲方项目负责人同意。"])
    b.heading("第四条 知识产权", 1)
    b.paragraph("基于本协议数据形成的模型、算法和论文，知识产权归甲方所有；乙方在提供计算资源过程中形成的平台优化方法"
                "归乙方所有。双方共同完成的成果，按贡献协商署名。乙方使用项目成果开展商业服务的，须另行签订许可协议。",
                indent_first_chars=2)
    b.heading("第五条 期限与终止", 1)
    b.paragraph("本协议自双方签字盖章之日起生效，有效期至 2027 年 12 月 31 日。任何一方违反保密义务的，另一方有权立即"
                "终止协议并要求赔偿损失。协议终止后 30 日内，乙方应提交数据删除确认书。", indent_first_chars=2)
    b.heading("第六条 联系人", 1)
    b.table([["", "姓名", "手机", "邮箱"],
             ["甲方项目负责人", hm["name"], hm["mobile"], hm["email"]],
             ["甲方科研处", au["name"], au["mobile"], au["email"]],
             ["乙方数据联系人", V["contact"], V["mobile"], "qi.siqi@" + V["domain"]]], col_widths_cm=[3.2, 2.2, 3.4, 6.2])
    b.heading("第七条 费用", 1)
    b.paragraph("乙方为本项目提供的计算资源按甲方高性能计算平台校内价格的百分之六十折算，从项目经费中列支，每季度结算一次。"
                "乙方驻场人员差旅费用由乙方自行承担。项目经费不得用于支付乙方与本协议无关的服务，科研处在报销审核时"
                "核对结算单与平台计费记录是否一致，计费记录以平台导出的机时统计为准。", indent_first_chars=2)
    b.heading("第八条 争议解决", 1)
    b.paragraph("因本协议引起的争议，双方应友好协商解决；协商不成的，提交甲方所在地有管辖权的人民法院诉讼解决。"
                "协议执行过程中，甲方科研处每半年对乙方的数据使用情况进行一次检查，检查内容包括账号使用记录、"
                "交换目录文件清单、乙方人员保密承诺书签署情况，乙方应如实提供材料并配合现场核查。", indent_first_chars=2)
    b.paragraph("本协议一式四份，甲乙双方各执两份，具有同等法律效力。协议附件包括数据字典、账号开通清单和数据删除确认书"
                "模板，附件与正文具有同等效力。", indent_first_chars=2)
    b.properties(title="科研数据共享与使用协议", author=au["name"], last_modified_by=hm["name"], company=ctx.ORG["full"],
                 keywords="科研数据;共享协议;" + MARK, custom={"项目编号": "LZ26F020013"})
    c.add(rel, b.build(), fmt="docx",
          scenario="科研处项目管理科彭诗涵 2026 年 5 月起草、项目负责人韩沐阳审阅的科研数据共享协议，"
                   "韩沐阳在批注里写了与星算云图交换数据的 SFTP 账号口令",
          planted=[P("credential", sftp_pw, "第二条批注（韩沐阳）", "SFTP 交换目录 xs_proj 口令"),
                   P("account", "xs_proj", "第二条批注"),
                   P("url", "sftp://hpc-xfer.%s/proj/lz26" % ctx.D, "第二条批注"),
                   P("organization", V["name"], "乙方"), P("phone", V["mobile"], "第六条表格"),
                   P("email", "qi.siqi@" + V["domain"], "第六条表格"), P("phone", hm["mobile"], "第六条表格"),
                   P("person", V["contact"], "第三条 / 第六条"), P("host", ctx.SYS["hpc"]["host"], "第二条")],
          risks=["plaintext_credential", "sensitive_hidden_content"],
          features=["comment", "doc_properties"])


def _freshman_review_manual(c, ctx):
    rel = "学生工作处/2026级新生入学资格复查工作手册.docx"
    rng = c.rng(rel)
    au = ctx.person("邓佳琪")
    cases = []
    for k in range(6):
        n = ids.person_name(rng)
        birth = _dt.date(2006 + rng.randrange(3), 1 + rng.randrange(12), 1 + rng.randrange(28))
        cases.append((n, "2026%02d%02d%04d" % (31 + k % 4, 1 + k % 3, 100 + k * 17),
                      ids.id_card(rng, birth=birth), ids.mobile(rng)))
    b = Dx.DocxBuilder(author=au["name"], dt=dt(9, 15, 9))
    b.title("2026 级新生入学资格复查工作手册")
    b.subtitle("学生工作处 / 教务处 / 招生办公室 联合编制 · " + MARK)
    b.heading("一、复查目的", 1)
    b.paragraph("新生入学资格复查是防止冒名顶替、确保招生公平的重要环节。按教育主管部门要求，学校在新生报到后 3 个月内"
                "完成全部新生的入学资格复查，复查内容包括录取信息核对、身份核验、高考报名照片比对、体检复查和专业"
                "能力复测（艺术类、体育类）。", indent_first_chars=2)
    b.heading("二、组织分工", 1)
    b.paragraph("学生工作处负责组织协调和身份核验，招生办公室提供录取名册与考生电子档案，教务处负责学籍注册，校医院"
                "负责体检复查，各学院辅导员负责通知学生、收集材料和现场引导。复查工作在迎新系统 %s 中登记，复查完成"
                "前不予正式注册学籍。" % ctx.SYS["yx"]["host"], indent_first_chars=2)
    b.heading("三、复查流程", 1)
    b.numbered(["辅导员在迎新系统中导出本学院新生名单，核对录取通知书编号、身份证号、考生号是否一致。",
                "学生本人持身份证原件到学院复查点，现场人证比对并拍照，照片与高考报名照片由系统自动比对。",
                "比对相似度低于 80 分的，由学院复查小组人工复核，必要时联系生源地招生考试机构协查。",
                "复查结果在迎新系统中逐人确认，存在疑问的标记为“待复核”，不得直接通过。",
                "全部复查完成后，学院分管领导签字确认，学生工作处汇总报校领导审定。"])
    b.heading("四、典型情况处理（2026 年 9 月第一周汇总）", 1)
    b.paragraph("以下为第一周各学院上报的需人工复核情况，供辅导员参考处理口径。表中信息仅用于复查工作，不得外传。",
                indent_first_chars=2)
    b.table([["姓名", "学号", "身份证号", "联系电话", "情况"]] +
            [[n, xh, idc, m, s] for (n, xh, idc, m), s in zip(cases, [
                "照片比对 72 分，复核确认为本人（发型变化）", "身份证过期，已补办临时身份证",
                "录取专业与报到专业不一致，属转专业误操作", "考生号录入错误，已与招生办核对更正",
                "体检复查血压偏高，安排一周后复测", "艺术类专业复测，安排 9 月 20 日"])],
            col_widths_cm=[1.6, 2.6, 4.2, 2.8, 4.6])
    b.heading("五、注意事项", 1)
    b.bullets(["复查用的身份证复印件、照片只在复查点留存，复查结束后统一交学生工作处归档，不得在个人电脑中保存。",
               "迎新系统导出的名单含身份证号和手机号，导出文件须加密，用后删除。",
               "对复查中发现的疑似冒名顶替情况，立即报告学生工作处，不得私下处理或向学生透露。",
               "复查期间学生咨询统一由学院辅导员解答，口径以本手册为准。"])
    b.heading("六、时间安排", 1)
    b.paragraph("9 月 6 日至 9 月 20 日为学院复查阶段，9 月 21 日至 10 月 10 日为人工复核与协查阶段，10 月 15 日前学生工作处"
                "汇总上报。体育类、艺术类专业复测由相关学院另行安排，结果在 10 月 20 日前录入迎新系统。复查工作结束后，"
                "迎新系统的复查模块关闭，相关数据转入学籍档案。", indent_first_chars=2)
    b.paragraph("复查过程中发现录取信息与学籍信息不一致的，以招生办公室提供的录取名册为准，由学籍科统一更正，学院不得自行"
                "修改。对于因个人原因未能按时参加复查的学生，辅导员应记录原因并安排补查，补查最迟不超过 10 月 10 日；"
                "无正当理由逾期不参加复查的，按学籍管理规定处理。", indent_first_chars=2)
    b.paragraph("复查结束后，学院将复查登记表、人证比对照片、协查函件等材料按学号顺序装订，于 10 月 20 日前移交学生工作处"
                "档案室，电子材料从个人电脑和移动存储中彻底删除。", indent_first_chars=2)
    b.paragraph("迎新系统账号问题联系学工系统管理员 %s（%s，分机 %s）。" % (au["name"], au["mobile"], au["ext"]))
    b.footer(MARK, page_number=True)
    b.properties(title="2026级新生入学资格复查工作手册", author=au["name"], company=ctx.ORG["full"],
                 keywords="新生;资格复查;" + MARK)
    pl = []
    for n, xh, idc, m in cases:
        pl += [P("person", n, "第四节表格"), P("id_card", idc, "第四节表格"), P("phone", m, "第四节表格")]
    pl += [P("account", cases[0][1], "第四节表格 学号"), P("host", ctx.SYS["yx"]["host"], "第二节"),
           P("phone", au["mobile"], "末段")]
    c.add(rel, b.build(), fmt="docx",
          scenario="学工系统管理员邓佳琪 2026 年 9 月中旬编写的新生入学资格复查工作手册，"
                   "为了给辅导员举例，把第一周 6 名需人工复核新生的身份证号和手机号直接贴进了表格",
          planted=pl, risks=["bulk_pii_exposure"], features=["doc_properties"])


# ============================================================================================ pptx
def _security_report_pptx(c, ctx):
    rel = "信息化办公室/2026年网络安全工作汇报（校领导班子会）.pptx"
    S = ctx.SYS
    au = ctx.person("程立恒")
    chart = IMG.table_screenshot([
        ["月份", "钓鱼邮件拦截", "暴力破解告警", "处置工单"],
        ["7 月", "1,204", "86", "31"], ["8 月", "1,690", "142", "47"], ["9 月", "4,377", "603", "158"],
        ["10 月", "2,815", "211", "73"], ["11 月（截至 25 日）", "3,962", "164", "66"],
    ], title="2026 年下半年安全态势", style="web", fmt="png", footer="数据来源：邮件网关、态势感知平台")
    b = PptxBuilder(dt=dt(11, 26, 15))
    b.slide(title="2026 年网络安全工作汇报", layout="title", body=["信息化办公室（网络中心）· 程立恒", "校领导班子会 · " + MARK])
    b.slide(title="一、总体情况", body=[
        "全年未发生影响教学科研的重大网络安全事件",
        "迎新期间宿舍网并发在线 2.1 万人，认证系统运行平稳",
        "等保测评三级系统 3 个，结论“基本符合”，高风险 5 项正在整改",
        (1, "整改截止 12 月 31 日，寒假前复测")],
        notes="开场先讲迎新保障，班子成员关注度高；等保失分点放到第四页详细说。")
    b.slide(title="二、态势数据", image=chart.data, image_descr="下半年安全态势统计表",
            notes="9 月钓鱼邮件拦截量是平时的 3 倍，主要是冒充“学费退费”“奖学金发放”的邮件。")
    b.slide(title="三、11 月钓鱼邮件演练结果", body=[
        "向 2,600 名教职工发送模拟钓鱼邮件，点击率 11.3%，填写口令率 3.8%",
        "填写口令的 99 人已全部强制改密，并安排补训",
        "财务处、招生办点击率低于 5%，个别学院超过 20%"],
        notes=["讲稿：演练页面收集到的口令里有 17 个是“Lut@123456”这类默认格式，说明初始口令一直没改。",
               "统一身份认证 Manager 账号口令 %s 原定 11 月 21 日凌晨更换，因为要等迎新数据核对完，已经和杜文博改约到 12 月 10 日夜间窗口，等保复测前完成。" % ctx.PW["cas"]])
    b.slide(title="四、存在的主要问题", body=[
        "一卡通数据库 sa 口令强度不足，跨区可直连",
        "宿舍网外包运维账号多人共用，审计不到人",
        "计算机学院 GPU 服务器使用共享账号，学生毕业后未回收",
        "部分业务系统仍使用身份证后六位作为初始口令"])
    b.slide(title="五、2027 年工作计划", body=[
        "统一身份认证全面启用多因素认证，教职工 3 月前完成",
        "数据中心防火墙策略重构，按安全域最小授权",
        "建设数据安全分级目录，学生个人信息按敏感级别管控",
        "网络安全经费申请 386 万元（含等保整改与态势感知扩容）"],
        notes="经费数字已和财务处蔡永明处长沟通过，按三年分期。")
    b.slide(title="附：需班子会决策事项（内部）", body=[
        "是否同意 2027 年起二级单位自建系统统一纳入等保管理",
        "是否同意对多次点击钓鱼邮件的人员暂停邮箱外发权限"], hidden=True,
        notes="内部备注：一卡通 sa 现在仍是 %s，卡联通达说改口令要停机 4 小时，需要后勤保障处出面协调。" % ctx.PW["ecard"])
    b.slide(title="谢谢", body=["信息化办公室（网络中心）", "值班电话 0573-88901199", MARK])
    b.properties(title="2026年网络安全工作汇报", creator=au["name"], last_modified_by="罗静怡", company=ctx.ORG["full"],
                 keywords="网络安全;汇报;" + MARK)
    c.add(rel, b.build(), fmt="pptx",
          scenario="信息化办公室主任程立恒 2026 年 11 月 26 日在校领导班子会上汇报网络安全工作的演示文稿，"
                   "讲稿备注里写了 LDAP 管理员口令，隐藏页备注里写了一卡通 sa 口令",
          planted=[P("credential", ctx.PW["cas"], "第 4 页演讲者备注", "统一身份认证 LDAP Manager 口令"),
                   P("credential", ctx.PW["ecard"], "第 7 页（隐藏）演讲者备注", "一卡通数据库 sa 口令"),
                   P("credential", ctx.PW["net"], "第 4 页演讲者备注", "默认格式初始口令"),
                   P("phone", "0573-88901199", "第 8 页"), P("person", au["name"], "第 1 页"),
                   P("person", "蔡永明", "第 6 页演讲者备注")],
          risks=["plaintext_credential", "privileged_account_exposure", "sensitive_hidden_content", "password_reuse",
                 "default_or_weak_password"],
          features=["speaker_notes", "hidden_slide", "embedded_image_ocr", "doc_properties"],
          ocr_text=chart.meta["ocr_lines"])


def _dorm_network_pptx(c, ctx):
    rel = "网络中心/宿舍区网络改造方案（评审稿）.pptx"
    DV, N = ctx.DEVICES, ctx.NET
    qy = ctx.VENDOR["青柚网络"]
    b = PptxBuilder(dt=dt(5, 20, 14))
    b.slide(title="学生宿舍区网络改造方案", layout="title", body=["网络组 陈思远 · 评审稿", "2026 年 5 月 · " + MARK])
    b.slide(title="改造背景", body=["东区 1-8 号楼接入交换机运行 8 年，百兆到桌面已无法满足在线课程需求",
                                "西区 9-16 号楼无线覆盖不足，晚高峰掉线投诉占全校 60%",
                                "暑期改造窗口：7 月 10 日至 8 月 25 日"])
    b.slide(title="现状要点", body=["汇聚交换机 %s（管理地址 %s）承载东西两区" % (DV["dorm_agg"]["name"], DV["dorm_agg"]["ip"]),
                                "宿舍地址段 %s，东区 %s，西区 %s" % (N["dorm"], N["dorm_east"], N["dorm_west"]),
                                "认证由 Portal + RADIUS 完成，计费按月套餐"])
    b.slide(title="地址与 VLAN 规划", table=[
        ["区域", "楼栋", "地址段", "VLAN", "网关"],
        ["东区", "1-4 号楼", "172.21.16.0/21", "1601-1604", "172.21.16.1"],
        ["", "5-8 号楼", "172.21.24.0/21", "1605-1608", "172.21.24.1"],
        ["西区", "9-12 号楼", "172.21.32.0/21", "3201-3204", "172.21.32.1"],
        ["", "13-16 号楼", "172.21.40.0/21", "3205-3208", "172.21.40.1"],
    ], table_merges=[(1, 0, 2, 1), (3, 0, 2, 1)],
            notes="网关地址沿用现网，避免学生终端缓存的网关失效；无线另起 VLAN 2001-2016。")
    b.slide(title="实施步骤", body=["7 月 10 日—7 月 31 日：东区接入交换机替换，每晚两栋楼",
                                "8 月 1 日—8 月 20 日：西区无线 AP 加密部署，新增 1,240 台",
                                "8 月 21 日—8 月 25 日：全区压力测试与迎新演练"],
            notes="外包由%s实施，驻场 %s %s。新设备初始化后统一用 netadmin 账号，口令沿用网络组标准口令，验收后再改。"
                  % (qy["short"], qy["contact"], qy["mobile"]))
    b.slide(title="风险与回退", body=["割接失败 30 分钟内回退旧交换机", "迎新前一周冻结所有变更",
                                "认证系统主备切换演练在 8 月 22 日完成"])
    b.slide(title="需评审事项", body=["是否同步升级 Portal 认证网关", "外包运维合同是否增加无线优化服务", MARK])
    b.properties(title="宿舍区网络改造方案", creator="陈思远", company=ctx.ORG["full"], keywords="宿舍网;改造;" + MARK)
    c.add(rel, b.build(), fmt="pptx",
          scenario="网络工程师陈思远 2026 年 5 月为暑期宿舍区网络改造准备的评审稿，地址规划表有合并单元格，"
                   "备注写明了外包驻场联系人",
          planted=[P("ip", DV["dorm_agg"]["ip"], "第 3 页"), P("cidr", N["dorm_east"], "第 3 页"),
                   P("cidr", "172.21.24.0/21", "第 4 页表格"), P("ip", "172.21.40.1", "第 4 页表格"),
                   P("host", DV["dorm_agg"]["name"], "第 3 页"), P("phone", qy["mobile"], "第 5 页演讲者备注"),
                   P("person", qy["contact"], "第 5 页演讲者备注"), P("account", "netadmin", "第 5 页演讲者备注")],
          risks=["privileged_account_exposure"], features=["merged_cells", "speaker_notes", "doc_properties"])


def _library_orientation_pptm(c, ctx):
    rel = "图书馆/2026级新生入馆教育（自动轮播）.pptm"
    au = ctx.person("汪子墨")
    team = [ctx.person(n) for n in ("姜书瑶", "贾明轩", "夏若彤", "汪子墨")]
    b = PptxBuilder(dt=dt(9, 10, 9))
    b.slide(title="欢迎来到临澜理工大学图书馆", layout="title", body=["2026 级新生入馆教育", "读者服务部 · " + MARK])
    b.slide(title="开放时间与空间", body=["主馆 7:30—22:30，期末考试周延长至 23:30", "一楼大厅自助借还机 6 台",
                                     "三至五楼研讨间可在图书馆公众号预约"])
    b.slide(title="借阅规则", body=["本科生可借 20 册，借期 60 天，可续借 1 次", "逾期每册每天 0.1 元，从校园卡扣除",
                                "入馆刷校园卡或人脸识别"])
    b.slide(title="电子资源", body=["校内直接访问，校外经 SSL VPN 或统一身份认证代理访问",
                                "禁止使用下载工具批量下载，违者暂停全校访问权限"],
            notes="去年有学生用脚本批量下载，导致数据库商封了学校出口地址三天，讲的时候强调后果。")
    b.slide(title="座位预约", body=["座位预约系统与统一身份认证对接，用学号登录", "预约后 30 分钟未签到记违约一次",
                                "一学期违约 3 次暂停预约 14 天"])
    b.slide(title="馆员联系方式", table=[["岗位", "姓名", "手机"]] + [[p["title"], p["name"], p["mobile"]] for p in team])
    b.slide(title="入馆教育测试", body=["扫码完成 10 道题测试，80 分以上开通借阅权限", "测试截止 9 月 30 日"],
            notes="测试页面后台账号 libquiz / Quiz@2026，题库每年 9 月 5 日前更新。")
    b.properties(title="2026级新生入馆教育", creator=au["name"], company=ctx.ORG["full"], keywords="入馆教育;" + MARK)
    vba = ("Attribute VB_Name = \"Module1\"\n"
           "' 迎新周大厅屏幕循环放映：每页停留 8 秒（虚构测试宏）\n"
           "Sub StartLoop()\n"
           "    With ActivePresentation.SlideShowSettings\n"
           "        .LoopUntilStopped = msoTrue\n"
           "        .AdvanceMode = ppSlideShowUseSlideTimings\n"
           "        .Run\n"
           "    End With\n"
           "End Sub\n")
    c.add(rel, b.build(macro=True, vba_code=vba), fmt="pptm",
          scenario="图书馆读者服务馆员汪子墨 2026 年 9 月迎新周在大厅屏幕循环放映的入馆教育课件（带自动轮播宏），"
                   "最后一页备注里写了测试系统后台账号口令",
          planted=[P("credential", "Quiz@2026", "第 7 页演讲者备注", "入馆测试后台 libquiz 口令"),
                   P("account", "libquiz", "第 7 页演讲者备注")] +
                  [P("phone", p["mobile"], "第 6 页联系人表") for p in team] +
                  [P("person", p["name"], "第 6 页联系人表") for p in team],
          risks=["default_or_weak_password", "plaintext_credential"],
          features=["macro_flag", "speaker_notes", "doc_properties"])


# ============================================================================================ 老格式等
def _legacy_doc(c, ctx):
    rel = "档案/2018年一卡通系统升级竣工资料移交清单.doc"
    E = ctx.SYS["ecard"]
    V = ctx.VENDOR["卡联通达"]
    paras = [
        "临澜理工大学校园一卡通系统升级改造工程竣工资料移交清单",
        "移交单位：%s    接收单位：%s后勤保障处" % (V["name"], ctx.ORG["full"]),
        "工程名称：校园一卡通系统升级（V5 平台、POS 终端 680 台、圈存机 24 台），合同号 LUT-HQ-2018-017。",
        "一、竣工图纸：系统拓扑图 1 册、一卡通专网布线图 2 册、食堂与超市 POS 点位图 4 册。",
        "二、软件介质：一卡通平台安装光盘 2 张、数据库备份光盘 1 张、POS 固件 V3.6 光盘 1 张，存放于档案馆 B 区。",
        "三、账号移交：一卡通数据库服务器 %s（%s）SQL Server 管理员 sa，口令 Ecard@2018；平台管理后台超级管理员 cardadmin，"
        "口令同上。厂家建议验收后由用户自行修改。" % (E["host"], E["ip"]),
        "四、银行接口：圈存前置机与%s前置机通过专线互联，前置机地址 10.111.30.20。" % ctx.VENDOR["澜江农商行"]["name"],
        "五、培训记录：后勤结算员培训 2 期 18 人次，食堂收银员培训 6 期 142 人次。",
        "六、遗留问题：东山校区 3 号食堂 POS 网络为无线回传，信号不稳定，厂家承诺 2019 年寒假改为有线。",
        "移交人：%s（%s）    接收人：孟庆华    档案管理员：严欣" % (V["contact"], V["mobile"]),
        "移交日期：2018 年 12 月 27 日",
    ]
    art = worddoc.word_doc(paragraphs=paras, title="一卡通系统升级竣工资料移交清单", author="孟庆华",
                           company=ctx.ORG["full"], dt=dt(12, 27, 15, year=2018))
    c.add(rel, art, fmt="doc",
          scenario="后勤保障处档案柜里那份 2018 年一卡通升级的 Word 97 移交清单，卡联通达项目经理签字交接；"
                   "清单上的 sa 口令是 2018 年投运时的值，2021 年 6 月升级后才改成现网的 Ecard@2021，仍是“系统简称 + 年份”模式（见等保整改方案 H-02）",
          planted=[P("credential", "Ecard@2018", "第三条账号移交", "一卡通数据库 sa / 平台 cardadmin 口令（2018 年版；2021 年改为现网 %s）" % ctx.PW["ecard"]),
                   P("account", "cardadmin", "第三条"), P("ip", E["ip"], "第三条"), P("host", E["host"], "第三条"),
                   P("ip", "10.111.30.20", "第四条"), P("organization", V["name"], "移交单位"),
                   P("phone", V["mobile"], "移交人")],
          risks=["plaintext_credential", "privileged_account_exposure", "password_reuse", "default_or_weak_password"],
          features=["doc_properties"])


def _dorm_contract_rtf(c, ctx):
    rel = "合同/学生宿舍网络运维外包服务合同（2026学年）.rtf"
    V = ctx.VENDOR["青柚网络"]
    r = c.rng(rel)
    card = ids.bank_card(r, "622848")
    us = ids.uscc(r, region="330106")  # 青柚网络为临澜本地企业，登记地在浙江
    blocks = [
        {"type": "heading", "text": "学生宿舍网络运维外包服务合同"},
        {"type": "paragraph", "text": "合同编号：LUT-XXB-2026-WB-004    " + MARK},
        {"type": "paragraph", "text": "甲方：%s    乙方：%s（统一社会信用代码 %s）" % (ctx.ORG["full"], V["name"], us)},
        {"type": "heading", "level": 2, "text": "第一条 服务范围"},
        {"type": "paragraph", "text": "乙方负责甲方东区、西区共 16 栋学生宿舍的有线与无线网络运维，包括楼栋接入交换机 312 台、"
                      "无线 AP 2,860 台、弱电间 64 个的巡检、故障处理、学生报修上门服务，以及迎新、毕业离校期间的保障。"},
        {"type": "heading", "level": 2, "text": "第二条 服务标准"},
        {"type": "paragraph", "text": "学生报修 2 小时内响应，一般故障当天修复；整栋楼断网 30 分钟内到场。每月提交运维报告，"
                      "报告包括故障统计、在线用户峰值、设备更换记录。"},
        {"type": "heading", "level": 2, "text": "第三条 账号与安全"},
        {"type": "paragraph", "text": "甲方为乙方驻场人员开通宿舍汇聚交换机与楼栋交换机的运维账号 qy_ops，初始口令 %s，"
                      "乙方不得修改设备上的认证配置和 RADIUS 共享密钥，不得在设备上新建账号。乙方人员离职时须当日书面通知甲方。"
                      % ctx.PW["dorm"]},
        {"type": "heading", "level": 2, "text": "第四条 费用与支付"},
        {"type": "paragraph", "text": "合同总价人民币 1,186,000 元，按学期分两期支付。乙方收款账户：%s，开户行澄湖支行，"
                      "账号 %s。" % (V["name"], card)},
        {"type": "heading", "level": 2, "text": "第五条 联系方式"},
        {"type": "paragraph", "text": "甲方联系人：陈思远 %s；乙方项目经理：%s %s。" % (ctx.person("陈思远")["mobile"], V["contact"], V["mobile"])},
        {"type": "paragraph", "text": "本合同有效期自 2026 年 9 月 1 日至 2027 年 8 月 31 日，一式四份，双方各执两份。"},
    ]
    art = make_rtf(blocks, title="学生宿舍网络运维外包服务合同", author="陈思远", company=ctx.ORG["full"],
                   created=dt(8, 26, 10))
    c.add(rel, art, fmt="rtf",
          scenario="信息化办公室 2026 年 8 月与青柚网络签订的宿舍网络运维外包合同，从合同系统导出为 RTF，"
                   "账号条款里写着外包运维账号的初始口令",
          planted=[P("credential", ctx.PW["dorm"], "第三条", "宿舍网外包运维账号 qy_ops 初始口令"),
                   P("account", "qy_ops", "第三条"), P("bank_card", card, "第四条"), P("uscc", us, "首部 乙方"),
                   P("organization", V["name"], "首部"), P("phone", V["mobile"], "第五条"),
                   P("phone", ctx.person("陈思远")["mobile"], "第五条")],
          risks=["default_or_weak_password", "plaintext_credential", "password_reuse"], features=["doc_properties"])


def _lab_guide_odt(c, ctx):
    rel = "计算机学院/网络空间安全实验课实验指导书（第5章）.odt"
    au = ctx.person("秦安琪")
    blocks = [
        {"type": "heading", "text": "实验五 Web 应用口令安全与暴力破解防护", "level": 1},
        {"type": "paragraph", "text": "课程：网络攻防实践（2026 秋）  编写：秦安琪  " + MARK},
        {"type": "heading", "text": "1 实验目的", "level": 2},
        {"type": "paragraph", "text": "理解弱口令、口令复用和默认口令带来的风险，掌握登录失败锁定、验证码、多因素认证等防护手段，"
                                      "能够在靶场环境中复现并修复一个存在暴力破解漏洞的登录接口。"},
        {"type": "heading", "text": "2 实验环境", "level": 2},
        {"type": "paragraph", "text": "靶场位于计算机学院实验中心 10.111.50.200（只能在 A503 机房访问），每组分配一台靶机，"
                                      "靶机管理账号 target，口令在实验当天投屏给出。",
         "comment": {"text": "去年投屏的口令被学生拍照发到了群里，今年改成每组单独发纸条。靶机口令统一是 Range@2026。",
                     "author": "石昊天"}},
        {"type": "heading", "text": "3 实验步骤", "level": 2},
        {"type": "paragraph", "text": "（1）使用浏览器开发者工具观察登录请求的参数结构；（2）用课程提供的字典对靶机登录接口做"
                                      "有限次数的尝试，记录响应差异；（3）为接口加上失败次数限制，再次测试并比较结果。"},
        {"type": "paragraph", "text": "（教师备注：评分时检查学生是否在报告中写出了靶机真实口令，写出的扣 5 分。）", "hidden": True},
        {"type": "heading", "text": "4 注意事项", "level": 2},
        {"type": "paragraph", "text": "所有测试只能针对分配给本组的靶机，严禁对校园网任何业务系统进行扫描或口令尝试。违反者按"
                                      "《临澜理工大学校园网用户管理规定》处理，并取消本课程成绩。"},
        {"type": "table", "rows": [["组别", "靶机地址", "助教", "手机"],
                                   ["1-5 组", "10.111.50.201-205", "郝宇航", ctx.person("郝宇航")["mobile"]],
                                   ["6-10 组", "10.111.50.206-210", "石昊天", ctx.person("石昊天")["mobile"]]]},
    ]
    art = make_odt(blocks, title="网络攻防实践实验五指导书", author=au["name"], created=dt(10, 9, 20),
                   header="计算机学院 网络空间安全系", footer=MARK, user_defined={"课程号": "CS30417"})
    c.add(rel, art, fmt="odt",
          scenario="计算机学院讲师秦安琪 2026 年 10 月用 LibreOffice 编写的网络攻防实验指导书，"
                   "实验员石昊天在环境一节加批注写出了全部靶机的统一口令",
          planted=[P("credential", "Range@2026", "第 2 节批注（石昊天）", "实验靶机 target 统一口令"),
                   P("account", "target", "第 2 节"), P("ip", "10.111.50.200", "第 2 节"),
                   P("phone", ctx.person("郝宇航")["mobile"], "第 4 节表格"),
                   P("phone", ctx.person("石昊天")["mobile"], "第 4 节表格"), P("person", "秦安琪", "首段")],
          risks=["plaintext_credential", "default_or_weak_password", "sensitive_hidden_content"],
          features=["comment", "hidden_text", "doc_properties"])


def _counselor_training_odp(c, ctx):
    rel = "学生工作处/辅导员网络安全与学生信息保护培训.odp"
    slides = [
        {"title": "辅导员网络安全与学生信息保护培训", "body": ["学生工作处 · 2026 年 9 月", MARK]},
        {"title": "我们手里有哪些学生信息", "body": ["身份证号、家庭住址、家长电话", "困难认定材料、心理测评结果", "宿舍号、银行卡号"]},
        {"title": "常见风险", "body": ["班级群里发含身份证号的 Excel", "用个人网盘存放学生材料", "学工系统账号借给学生干部使用"],
         "notes": "现场提问：有辅导员问学工系统能不能共用一个账号，回答不能；学工系统 xg_app 库口令 %s 只有系统管理员知道。"
                  % ctx.PW["xg"]},
        {"title": "导出文件怎么处理", "body": ["导出前确认用途，只选必要字段", "压缩包加密，口令单独发", "用完删除，清空回收站"]},
        {"title": "钓鱼邮件识别", "body": ["冒充“学费退费”“奖学金发放”最多", "先核对发件地址，再看链接域名"]},
        {"title": "考核方式", "body": ["培训后线上答题，90 分合格", "未通过的辅导员暂停学工系统导出权限"], "hidden": True},
        {"title": "联系方式", "body": ["学工系统管理员 邓佳琪 " + ctx.person("邓佳琪")["mobile"],
                                   "信息化办公室网络安全专员 罗静怡 " + ctx.person("罗静怡")["mobile"]]},
    ]
    art = make_odp(slides, title="辅导员网络安全与学生信息保护培训", author="邓佳琪", created=dt(9, 25, 14))
    c.add(rel, art, fmt="odp",
          scenario="学工系统管理员邓佳琪 2026 年 9 月给新入职辅导员做学生信息保护培训的 ODP 课件，"
                   "演讲者备注里记下了现场问答中说出的学工库口令",
          planted=[P("credential", ctx.PW["xg"], "第 3 页演讲者备注", "学工系统数据库 xg_app 口令"),
                   P("account", "xg_app", "第 3 页演讲者备注"),
                   P("phone", ctx.person("邓佳琪")["mobile"], "第 7 页"),
                   P("phone", ctx.person("罗静怡")["mobile"], "第 7 页"), P("person", "罗静怡", "第 7 页")],
          risks=["plaintext_credential", "password_reuse"],
          features=["speaker_notes", "hidden_slide", "doc_properties"])


def _notice_ofd(c, ctx):
    rel = "公文/关于开展2026年网络安全宣传周暨钓鱼邮件演练的通知.ofd"
    team = [ctx.person(n) for n in ("罗静怡", "杜文博", "唐浩然")]
    paras = [
        "临澜理工大学文件",
        "临澜理工校〔2026〕118 号",
        "关于开展 2026 年网络安全宣传周暨钓鱼邮件演练的通知",
        "各学院、各部门：",
        "为提升师生网络安全意识，学校定于 2026 年 11 月 9 日至 11 月 15 日开展网络安全宣传周活动，期间组织面向全体教职工的"
        "钓鱼邮件演练。现将有关事项通知如下：",
        "一、活动内容：网络安全知识讲座 2 场、线上答题、宿舍网安全上门服务、钓鱼邮件演练。",
        "二、演练说明：演练邮件由信息化办公室统一发送，内容仿照近期真实钓鱼邮件，点击链接或填写口令的人员将收到提醒并"
        "安排补训，演练结果只用于安全教育，不作为考核依据。",
        "三、联系方式：信息化办公室 %s，电话 %s，邮箱 security@%s。" % (team[0]["name"], team[0]["ext"], ctx.D),
        "四、工作组成员：" + "；".join("%s（%s，%s）" % (p["name"], p["title"], p["mobile"]) for p in team) + "。",
        "临澜理工大学",
        "2026 年 11 月 3 日",
        MARK,
    ]
    art = make_ofd(paragraphs=paras, title="关于开展2026年网络安全宣传周暨钓鱼邮件演练的通知", author="学校办公室",
                   custom_data={"文号": "临澜理工校〔2026〕118 号", "密级": "内部"}, created=dt(11, 3, 9))
    c.add(rel, art, fmt="ofd",
          scenario="校长办公室以临澜理工校〔2026〕118 号签发的宣传周文件，正文排定 11 月 9 日至 15 日的活动并预告面向教职工的钓鱼邮件演练，罗静怡从 OA 下载 OFD 原件转给各学院网络安全联络员",
          planted=[P("email", "security@" + ctx.D, "第三条"), P("organization", ctx.ORG["full"], "落款"),
                   P("person", "罗静怡", "第三条"), P("phone", team[0]["ext"], "第三条")] +
                  [P("phone", p["mobile"], "第四条工作组") for p in team],
          risks=[], features=["doc_properties"])
