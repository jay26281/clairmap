"""演示文稿（pptx / pptm / odp）：年度工作汇报、PACS 运维培训、互联网医院二期启动会、新员工信息安全培训。"""
from __future__ import annotations

import datetime as dt

from fmtkit import images, other
from fmtkit.ooxml import pptx as PX

from . import profile as PF
from .common import P, Ctx, gen
from .plan import BY_KEY

person = PF.person
V = PF.VENDORS
DOM = PF.DOMAIN
CM = 360000


# ----------------------------------------------------------------------------------------------------------------
@gen("P1")
def p1(c: Ctx):
    zjh = person("周建华")
    emr = PF.SYSTEMS["emr"]
    when = dt.datetime(2024, 12, 12, 16, 30)
    cs = "Server=%s,%d;Database=%s;User Id=%s;Password=%s;Encrypt=false;" % (emr.db_ip, emr.db_port, emr.db_name, emr.db_user, emr.db_pw)
    topo = images.render_text([
        "医院核心网络拓扑（2024-12）",
        "核心交换机 LLCH-CORE-SW01 10.121.254.1",
        "核心交换机 LLCH-CORE-SW02 10.121.254.2",
        "边界防火墙 LLCH-FW-01 10.121.254.5",
        "医保专线路由器 LLCH-RT-YB01 10.121.254.10",
    ], "png", size=16, marker=False)
    b = PX.PptxBuilder(dt=when)
    b.slide(title="2024 年信息科年度工作汇报", body=["临澜市中心医院　信息科", "汇报人：周建华（科长）　2024 年 12 月 12 日"], layout="title",
            notes="开场：感谢各临床医技科室对信息化工作的支持，本次汇报分建设、运维、安全、下一年计划四个部分，控制在 20 分钟内。")
    b.slide(title="一、2024 年重点建设", body=[
        "互联网医院二期完成评审，11 月 6 日切换上线",
        (1, "复诊开方、药品配送、检查检验预约、电子处方流转、医保线上支付、患者随访"),
        "医保结算前置机由物理机迁移到虚拟化集群，10 月 15 日割接成功",
        "信息集成平台完成与 LIS、PACS、手麻系统的 HL7 / FHIR 接口改造",
        "自助机与移动护理终端扩容：新增自助机 18 台、移动护理 PDA 120 台",
    ], notes="建设部分重点讲互联网医院上线后的第一周数据：日均问诊 214 人次，电子处方 168 张，没有出现药品配送错单。")
    b.slide(title="二、运行保障数据", table=[
        ["指标", "2023 年", "2024 年", "变化"],
        ["核心系统可用率（HIS）", "99.91%", "99.96%", "+0.05%"],
        ["重大故障次数", "3", "1", "-2"],
        ["工单平均响应时间（分钟）", "26", "17", "-9"],
        ["工单满意度", "92.4%", "95.8%", "+3.4%"],
        ["备份恢复演练", "2 次", "4 次", "+2"],
        ["全年累计处理工单：18,640 张", None, None, None],
    ], table_merges=[(6, 0, 1, 4)], col_widths=[4500000, 2400000, 2400000, 2400000],
        notes="可用率口径按全年 8,784 小时计算，计划内停机不计入。重大故障指影响门诊或住院收费超过 30 分钟的事件。")
    b.slide(title="三、网络与安全", body=[
        "完成等保三级测评，31 项差距已整改 24 项",
        "护士站共享账号全面取消，改用个人工号登录",
        "新增日志审计系统，接入 HIS、EMR、LIS、PACS、堡垒机日志",
        "厂商远程维护统一经堡垒机，全程录屏留存 180 天",
        "全年开展 3 次钓鱼邮件演练，点击率从 18% 降到 6%",
    ], notes="等保整改剩余 7 项主要是数据库区访问策略收紧与接入交换机批量改密，计划 2025 年一季度完成。")
    b.slide(title="四、核心网络现状", layout="title_only", image=topo.data,
            image_pos=(3 * CM, int(4.2 * CM), 20 * CM, int(10 * CM)), image_descr="医院核心网络拓扑截图",
            notes="拓扑图是 12 月最新版本，医保专线路由器 LLCH-RT-YB01 在 10 月迁移后已更新路由。")
    b.slide(title="五、存在的问题", body=[
        "运维人员 12 人，7×24 值班压力大，夜间故障响应依赖个人手机",
        "部分科室自购设备和小系统未纳入统一管理（体检、口腔、康复）",
        "老旧系统账号清理不彻底，离职人员账号回收存在滞后",
        "灾备尚未实现 HIS 的同城双活，仅有异地备份",
    ], notes="")
    b.slide(title="附：应急账号（内部，勿投影）", body=[
        "堡垒机 bastion.%s（10.121.1.20）" % DOM,
        "账号：root　口令：%s" % PF.PW_BASTION_ROOT,
        "仅用于堡垒机本身故障时的应急登录，使用后须在值班日志登记并更换口令。",
    ], hidden=True, notes="此页为隐藏页，汇报时跳过；放映前确认没有被取消隐藏。")
    b.slide(title="六、2025 年计划", body=[
        "HIS 与 EMR 数据库升级与同城灾备建设",
        "互联网医院三期：互联网护理上门服务、慢病管理",
        "智慧病房：移动护理与床旁交互终端试点",
        "数据治理：建设临床数据中心，规范主数据与术语",
        "网络安全：完成等保复测，建立常态化漏洞管理机制",
    ], notes=["如果院领导问到预算，回答：已在年度预算申报中，合计约 620 万元。",
              "演示用的 EMR 只读连接串（测试环境）：" + cs, "演示前确认 VPN 已断开。"])
    b.properties(title="2024 年信息科年度工作汇报", subject="年度汇报", creator=zjh.name, last_modified_by="沈立",
                 keywords="信息科;年度汇报", category="内部资料", company=PF.ORG_FULL, manager=PF.person("陆海").name, revision=5,
                 created=dt.datetime(2024, 12, 5, 9, 0), modified=when)
    art = b.build()
    c.add("P1", art, [
        P("credential", PF.PW_BASTION_ROOT, "第 7 页（隐藏页）", "堡垒机 root 口令"),
        P("account", "root", "第 7 页（隐藏页）"),
        P("ip", "10.121.1.20", "第 7 页（隐藏页）"),
        P("host", "bastion." + DOM, "第 7 页（隐藏页）"),
        P("connection_string", cs, "第 8 页演讲者备注", "EMR 连接串"),
        P("credential", emr.db_pw, "第 8 页演讲者备注（连接串中的 sa 口令）", "EMR sa 口令"),
        P("ip", emr.db_ip, "第 8 页演讲者备注"),
        P("ip", "10.121.254.1", "第 5 页拓扑图片（OCR）"),
        P("ip", "10.121.254.10", "第 5 页拓扑图片（OCR）"),
        P("host", "LLCH-CORE-SW01", "第 5 页拓扑图片（OCR）"),
        P("person", zjh.name, "封面；文档属性 creator"),
        P("person", "沈立", "文档属性 lastModifiedBy"),
        P("department", "信息科", "封面"),
        P("organization", PF.ORG_FULL, "文档属性 Company"),
    ], ocr_text=topo.meta["ocr_lines"])


# ----------------------------------------------------------------------------------------------------------------
@gen("P2")
def p2(c: Ctx):
    lw, ly = person("罗文"), person("刘洋")
    yy = V["yiying"]
    when = dt.datetime(2024, 9, 20, 15, 0)
    shot = images.login_screen("PACS 影像管理后台", "pacsadmin", "••••••••", password_masked=True,
                               url="https://pacs.%s/admin" % DOM, subtitle="Image Archive Management", org=PF.ORG_FULL, fmt="png",
                               width=900, height=520, marker=False)
    b = PX.PptxBuilder(dt=when)
    b.slide(title="PACS 影像系统运维培训", body=["放射科技师日常运维与应急处理", "讲师：罗文（信息科 PACS 管理员）　2024 年 9 月 20 日"], layout="title",
            notes="面向放射科全体技师，培训时长 60 分钟，最后 15 分钟现场演示后台操作。")
    b.slide(title="一、系统架构", body=[
        "影像设备（CT、MR、DR、超声）通过 DICOM 把检查推送到 PACS 归档服务器",
        "RIS 通过 Modality Worklist 向设备下发检查预约",
        "诊断工作站从 PACS 调阅影像，报告回写 RIS 与 HIS",
        (1, "PACS AE Title：%s，端口 %d" % (PF.PACS_AE, PF.PACS_AE_PORT)),
        (1, "RIS 工作列表 AE Title：" + PF.RIS_AE),
    ], notes="强调所有设备的 AE Title 和端口必须与 PACS 登记一致，更换设备时先通知信息科。")
    rows = [["AE Title", "类型", "设备", "IP 地址"]] + [[m[0], m[1], m[2], m[3]] for m in PF.MODALITIES]
    b.slide(title="二、设备联网清单", table=rows, col_widths=[3000000, 1400000, 4300000, 2400000],
            notes="新增设备需要信息科在 PACS 与 RIS 两边登记，登记前设备不得接入影像设备区。")
    b.slide(title="三、日常检查", body=[
        "上班后先确认诊断工作站能调阅昨日检查，缩略图正常",
        "检查序列数量与设备端一致，发现缺图及时补传",
        "磁盘告警：存储使用率超过 85% 时短信通知罗文",
        "不得在影像工作站上插 U 盘拷贝影像，刻录光盘请到影像中心办理",
        "下班前关闭不使用的诊断软件，工作站不关机",
    ], notes="补传方法：设备端 DICOM 发送，选择未完成的检查，目标选 %s。" % PF.PACS_AE)
    b.slide(title="四、后台管理（管理员）", layout="title_only", image=shot.data, image_pos=(3 * CM, int(4 * CM), 18 * CM, int(10.4 * CM)),
            image_descr="PACS 管理后台登录页",
            notes=["管理后台只对 PACS 管理员开放，技师无需登录。", "管理员账号 pacsadmin，口令 %s（写在培训备注里是为了演示，培训结束后会更换）。" % PF.PW_PACS_ADMIN,
                   "后台地址：https://pacs.%s/admin。" % DOM])
    b.slide(title="五、常见故障与处理", body=[
        "设备推送失败：先在设备端 C-ECHO 测试，失败联系信息科检查网络和 AE Title",
        "图像错位或患者信息不一致：停止诊断，保留原始检查号，联系罗文合并或拆分",
        "诊断工作站卡顿：确认是否同时打开多套影像，重启诊断软件后仍无效再报修",
        "检查被误删除：PACS 保留 30 天回收站，联系管理员恢复",
    ], notes="")
    b.slide(title="六、联系方式", body=[
        "信息科值班室：%s 转 8021" % PF.SWITCHBOARD,
        "PACS 管理员：罗文　%s" % lw.mobile,
        "放射科 RIS 管理员：刘洋　分机 8401",
        "厂商（翊影科技）：%s　%s" % (yy.contact, yy.phone),
    ], notes="夜间 22:00 以后的故障请先打信息科值班电话，不要直接联系厂商。")
    b.properties(title="PACS 影像系统运维培训", subject="培训课件", creator=lw.name, last_modified_by=ly.name, keywords="PACS;培训",
                 category="培训", company=PF.ORG_FULL, created=dt.datetime(2024, 9, 18, 14, 0), modified=when)
    art = b.build()
    ocrs = shot.meta["ocr_lines"]
    c.add("P2", art, [
        P("credential", PF.PW_PACS_ADMIN, "第 5 页演讲者备注", "B 组：PACS 管理后台 pacsadmin 口令"),
        P("account", "pacsadmin", "第 5 页演讲者备注；截图（OCR）"),
        P("ip", PF.MODALITIES[0][3], "第 3 页设备表"),
        P("ip", PF.MODALITIES[2][3], "第 3 页设备表"),
        P("host", PF.PACS_AE, "第 2 页"),
        P("host", PF.MODALITIES[1][0], "第 3 页设备表"),
        P("url", "https://pacs.%s/admin" % DOM, "第 5 页备注；截图地址栏（OCR）"),
        P("person", lw.name, "封面；联系方式"),
        P("person", ly.name, "联系方式；文档属性 lastModifiedBy"),
        P("phone", lw.mobile, "第 7 页"),
        P("phone", yy.phone, "第 7 页"),
        P("person", yy.contact, "第 7 页"),
        P("department", "放射科", "封面（培训对象）"),
        P("organization", PF.ORG_FULL, "文档属性 Company"),
    ], ocr_text=ocrs)


# ----------------------------------------------------------------------------------------------------------------
@gen("P3")
def p3(c: Ctx):
    yc, lh, zjh = person("叶晨"), person("陆海"), person("周建华")
    when = dt.datetime(2024, 10, 14, 9, 40)
    vba = """Attribute VB_Name = "AgendaTools"
' 汇总各页标题生成议程页（叶晨，2024-10）
Option Explicit

Public Sub BuildAgenda()
    Dim s As Slide, txt As String, i As Long
    For i = 2 To ActivePresentation.Slides.Count
        Set s = ActivePresentation.Slides(i)
        If s.SlideShowTransition.Hidden = msoFalse Then
            txt = txt & (i - 1) & ". " & s.Shapes.Title.TextFrame.TextRange.Text & vbCr
        End If
    Next i
    ActivePresentation.Slides(2).Shapes(2).TextFrame.TextRange.Text = txt
End Sub

Public Sub AutoOpen()
    ' 打开演示文稿时不执行任何操作，议程页由负责人手工点击按钮刷新
End Sub
"""
    pre = (PF.IH_PREPROD_USER, PF.PW_IH_PREPROD)
    b = PX.PptxBuilder(dt=when)
    b.slide(title="互联网医院二期项目启动会", body=["临澜市中心医院　信息科 / 云衡医疗", "2024 年 10 月 14 日"], layout="title",
            notes="启动会面向各业务科室联系人，说明二期范围、里程碑和各科室需要配合的事项。")
    b.slide(title="议程", body=["项目背景与目标", "二期范围与里程碑", "项目组织与分工", "测试环境与账号管理", "风险与沟通机制"],
            notes="本页议程由宏 BuildAgenda 汇总生成，修改页标题后点“刷新议程”。")
    b.slide(title="项目背景与目标", body=[
        "一期自 2023 年 5 月上线，已开通互联网门诊、在线咨询、检验报告查询",
        "二期目标：形成“线上复诊—电子处方—药品配送—随访”的闭环",
        "上线后首年线上复诊量目标：月均 4,000 人次",
        "医保线上支付接入市医保平台，实现复诊费用线上结算",
    ], notes="背景部分可以引用一期的数据：一期累计注册患者 6.3 万人，月活约 1.1 万。")
    b.slide(title="二期范围与里程碑", table=[
        ["里程碑", "时间", "负责人"],
        ["需求冻结", "2024-10-18", "叶晨"],
        ["开发与单元测试", "2024-10-19 至 11-01", "云衡医疗"],
        ["集成测试与医保联调", "2024-11-02 至 11-15", "叶晨 / 袁明"],
        ["安全测试与等保复核", "2024-11-16 至 11-22", "沈立"],
        ["试运行", "2024-11-25 至 12-06", "吴志国"],
        ["正式上线", "2024-12-09", "周建华"],
    ], col_widths=[4400000, 4000000, 3000000], notes="里程碑为启动会版本，后续评审会把上线时间提前到 11 月初，以评审会纪要为准。")
    b.slide(title="项目组织与分工", body=[
        "项目领导小组：陆海（组长）、周建华、吴志国、袁明",
        "项目经理：叶晨（信息科开发工程师）",
        "安全负责人：沈立",
        "医学业务牵头：吴志国（医务科）、郑红梅（药剂科）、范秀英（护理部）",
        "厂商：云衡医疗（方磊，驻场开发与运维）",
    ], notes="")
    b.slide(title="测试环境与账号管理", body=[
        "预发布环境：https://ih-pre.%s，仅限医院内网访问" % DOM,
        "各科室测试人员的账号由叶晨统一创建，使用后随项目结束回收",
        "测试数据全部使用虚拟患者，严禁导入真实患者信息",
        "测试账号不得转借，不得在群聊中发送口令",
    ], notes=["预发布环境联调账号：%s / %s，只给云衡医疗和叶晨使用。" % pre, "环境地址 ih-pre.%s 解析到 10.121.40.31。" % DOM])
    b.slide(title="风险与沟通机制", body=[
        "医保线上支付接口验收周期不确定，已提前向医保局预约联调窗口",
        "药品配送与第三方物流的对接需要药剂科确认药品规格与包装",
        "每周三 16:00 召开项目例会，会议纪要发送到项目组群",
        "重大问题 2 小时内上报项目经理，4 小时内上报领导小组",
    ], notes="")
    b.properties(title="互联网医院二期项目启动会", subject="项目启动", creator=yc.name, last_modified_by=zjh.name, keywords="互联网医院;二期",
                 category="项目", company=PF.ORG_FULL, manager=lh.name, created=dt.datetime(2024, 10, 12, 10, 0), modified=when)
    art = b.build(macro=True, vba_code=vba)
    c.add("P3", art, [
        P("credential", pre[1], "第 6 页演讲者备注", "互联网医院预发布环境联调口令"),
        P("account", pre[0], "第 6 页演讲者备注"),
        P("host", "ih-pre." + DOM, "第 6 页"),
        P("ip", "10.121.40.31", "第 6 页演讲者备注"),
        P("person", yc.name, "封面与分工页；文档属性 creator"),
        P("person", lh.name, "第 5 页项目领导小组"),
        P("person", "方磊", "第 5 页"),
        P("department", "药剂科", "第 5 页"),
        P("department", "医务科", "第 5 页"),
        P("business_system", "互联网医院", "全文"),
        P("organization", PF.ORG_FULL, "文档属性 Company"),
    ])


# ----------------------------------------------------------------------------------------------------------------
@gen("O6")
def o6(c: Ctx):
    xt = person("许婷")
    when = dt.datetime(2024, 7, 9, 10, 0)
    phish_url = "https://oa-login.%s/verify?uid=" % "linlan-hospital.invalid"
    victims = [("zhaoxiaodong", "医务科"), ("cailing", "财务科"), ("shina", "心血管内科")]
    art = other.make_odp([
        {"title": "新员工信息安全培训", "body": ["临澜市中心医院　信息科", "讲师：许婷（信息安全专员）　2024 年 7 月 9 日"],
         "notes": "本课件用于 2024 年新入职员工的集中培训，共 45 分钟，包含 10 分钟的案例讨论。"},
        {"title": "为什么医院要重视信息安全", "body": ["医院系统保存着大量患者的病历、检验检查与医保信息", "近三年医疗行业勒索软件事件持续增加", "泄露患者信息会被追究法律责任"],
         "notes": "案例讲解：某地区医院因为一台挂号终端被植入勒索软件，门诊停诊 36 小时。不指名道姓，只讲经过和教训。"},
        {"title": "账号与口令要求", "body": ["口令长度不少于 12 位，包含大小写字母、数字、符号", "每 90 天更换，禁止与其他系统相同", "不共享账号，不把口令写在便利贴上", "离开工位必须锁屏（Win + L）"],
         "notes": "提醒新员工：个人工号账号由人事科发放，首次登录强制改密。"},
        {"title": "识别钓鱼邮件", "body": ["发件人地址是否与显示名称一致", "对“账号过期、立即验证”类邮件保持警惕", "不要点击来历不明的链接和附件", "可疑邮件转发给 security@" + DOM],
         "notes": "现场请学员判断三封邮件，答案在下一页（隐藏页，仅讲师查看）。"},
        {"title": "钓鱼演练结果（隐藏页，仅讲师）", "body": [
            "2024 年 6 月演练落地页：%s" % (phish_url + "u2024"),
            "点击并提交账号的人员：%s" % "；".join("%s（%s）" % v for v in victims),
            "处理方式：一对一提醒，并补充培训"], "hidden": True,
         "notes": "名单只在培训前通报科室负责人，不在课堂上公开。"},
        {"title": "患者隐私保护", "body": ["不在微信群里发送病历、检验单照片", "不拍摄患者信息屏幕", "查询患者信息必须有诊疗需要，系统会留痕", "导出、外发数据须经医务科审批"],
         "notes": "强调《关于加强患者隐私数据保护的通知》的要求。"},
        {"title": "发生事件怎么办", "body": ["发现可疑邮件、账号异常、终端中毒，立即断网并电话报告信息科值班室（分机 8021）", "不要自行重装系统或删除文件", "事后配合调查并填写事件报告"],
         "notes": ""},
    ], title="新员工信息安全培训", author=xt.name, created=when, modified=when + dt.timedelta(days=1))
    c.add("O6", art, [
        P("url", phish_url + "u2024", "第 5 页（隐藏页）", "钓鱼演练落地页 URL"),
        P("account", "zhaoxiaodong", "第 5 页（隐藏页）"),
        P("account", "cailing", "第 5 页（隐藏页）"),
        P("account", "shina", "第 5 页（隐藏页）"),
        P("person", xt.name, "封面；文档属性"),
        P("email", "security@" + DOM, "第 4 页"),
        P("department", "医务科", "第 5 页（隐藏页）"),
        P("department", "财务科", "第 5 页（隐藏页）"),
        P("department", "信息科", "封面"),
        P("organization", PF.ORG_FULL, "封面"),
    ])
