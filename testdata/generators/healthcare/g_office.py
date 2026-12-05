"""Word 文档（docx / docm，含口令加密的 docx）：运维交接、等保整改方案、合同附件、实施方案、会议纪要、危急值模板、绩效方案。"""
from __future__ import annotations

import datetime as dt
import random

from fmtkit import images, ooxml_encrypt
from fmtkit.ooxml import docx as D

from . import profile as PF
from .common import P, Ctx, gen, sms_keys, staff_card
from .plan import BY_KEY

person = PF.person
V = PF.VENDORS
DOM = PF.DOMAIN


def _body(b, text, **kw):
    b.paragraph(text, indent_first_chars=2, **kw)


# ----------------------------------------------------------------------------------------------------------------
@gen("D1")
def d1(c: Ctx):
    hjf, lh, zjh = person("何俊峰"), person("林浩"), person("周建华")
    his, emr = PF.SYSTEMS["his"], PF.SYSTEMS["emr"]
    when = dt.datetime(2024, 10, 18, 16, 20)
    tpl = "https://oa.%s/tpl/handover.dotm" % DOM
    unc = "\\\\fs01.%s\\信息科\\运维交接\\HIS" % DOM
    old_pw = "His#Old2022"
    topo = images.render_text([
        "HIS 数据库拓扑（2024-10）",
        "his-app01 10.121.10.11  his-app02 10.121.10.12",
        "his-rac1 10.121.20.11  his-rac2 10.121.20.12",
        "SCAN 10.121.20.10  端口 1521  服务 HISPDB",
        "备份服务器 10.121.1.60（RMAN 异地拷贝）",
    ], "png", size=16, marker=False)

    b = D.DocxBuilder(dt=when, author=hjf.name)
    b.title("信息科 HIS 与数据库运维交接说明")
    b.paragraph(["交接人：%s（系统运维工程师）　接收人：%s（运维工程师、值班组长）　审阅：%s（信息科科长）" % (hjf.name, lh.name, zjh.name)],
                align="center")
    b.paragraph("交接日期：2024 年 10 月 18 日　　文档位置：" + "信息科共享盘 运维交接 HIS", align="center")
    b.heading("一、交接背景", 1)
    _body(b, "何俊峰自 2024 年 10 月 21 日起调入互联网医院项目组，负责二期上线前的接口联调与性能压测，原由其承担的医院信息系统（HIS）与电子病历系统（EMR）"
             "数据库、应用服务器日常运维工作，交由林浩接手。两人在 10 月 14 日至 10 月 18 日期间完成了现场带班，"
             "本说明把带班期间确认的运维对象、账号、日常任务、已知隐患与未完成事项整理成书面材料，供后续值班人员查阅。"
             "说明由科长周建华审阅，审阅意见以批注形式保留在文档中。")
    b.heading("二、交接范围", 1)
    b.bullets([
        "HIS 应用服务器两台（his-app01、his-app02）与 Oracle 19c RAC 两个节点（his-rac1、his-rac2）；",
        "EMR 应用服务器一台与 SQL Server 2019 数据库一台，EMR 与护理文书共用该实例；",
        "数据库备份：RMAN 每周日全备、周一至周六增量、每四小时归档日志备份，备份集拷贝到异地备份服务器；",
        "与集成平台、医保前置、LIS、PACS 的接口账号清单及其调用方；",
        "月度巡检、表空间扩容、补丁窗口申请等周期性工作。",
    ])
    b.heading("三、系统与账号信息", 1)
    _body(b, "下表列出本次交接涉及的主要连接信息。其中应用连接账号由云衡医疗在上线时创建，口令自 2022 年上线后更换过一次，"
             "目前 HIS 应用、统计导出脚本和互联网医院的预约接口都在使用该账号，更换前必须先通知相关使用方。")
    rows = [
        ["系统", "对象", "地址 / 服务名", "账号", "口令", "备注"],
        ["HIS", "应用库", "%s:%d/%s" % (his.db_ip, his.db_port, his.db_name), his.db_user, his.db_pw, "云衡医疗上线时创建，应用连接池使用"],
        ["", "RAC 节点 1", "his-rac1 10.121.20.11", "oracle", "见口令库", "仅限信息科运维登录"],
        ["", "RAC 节点 2", "his-rac2 10.121.20.12", "oracle", "见口令库", "与节点 1 配置一致"],
        ["EMR", "病历库", "%s:%d/%s" % (emr.db_ip, emr.db_port, emr.db_name), "sa", "见口令库", "EMR Web 服务通过域账号 svc_emr 访问"],
        ["备份", "异地备份服务器", "10.121.1.60:/export/backup/his", "rman_nfs", "见口令库", "NFS 挂载，保留 14 天"],
    ]
    b.table(rows, merges=[(1, 0, 3, 0)], col_widths_cm=[1.8, 2.4, 4.6, 2.0, 3.0, 3.6])
    b.paragraph("")
    b.image(topo.data, width_cm=12.5, descr="HIS 数据库拓扑截图", caption="图 1　HIS 数据库与应用拓扑（截图）")
    b.heading("四、日常任务与监控", 1)
    _body(b, "每日 08:30 查看 Oracle 告警日志与表空间使用率，使用率超过 85% 的表空间当天提交扩容申请，扩容在业务低峰（周二、周四 22:00 以后）进行；"
             "每周一核对上周 RMAN 备份结果与异地拷贝大小，发现备份集校验失败立即重做并在值班日志登记；每月最后一个周五更新补丁与参数基线表。"
             "HIS 日结（每日 00:10）与医保对账（每日 02:00）期间不得做会产生长事务的维护操作，确需处理的先联系财务科收费处与医保办。")
    _body(b, "监控方面，Zabbix 上已配置表空间、会话数、归档目录、RMAN 备份结果四类告警，短信发送到值班手机；"
             "与医保前置机相关的告警由医保办潘晓和信息科共同接收，处理记录统一写入值班日志。")
    b.heading("五、变更与审批", 1)
    _body(b, "生产库的结构变更、参数调整、补丁安装一律走《信息系统变更申请单》，由科长审批后在变更窗口内实施；紧急变更先电话报告科长，事后 24 小时内补单。"
             "云衡医疗驻场工程师方磊提交的 SQL 补丁需先在测试库验证，把验证记录附在变更单上，信息科不接受口头说明的补丁。")
    b.heading("六、遗留事项与注意点", 1)
    b.paragraph(["1. 应用账号口令：此前使用 ", D.Del(old_pw, author=zjh.name, dt=when - dt.timedelta(hours=2)),
                 D.Ins("已于 2024 年 9 月更换，新口令见上表，并同步到运维口令库", author=zjh.name, dt=when - dt.timedelta(hours=2)),
                 "。旧口令仍可能残留在个别脚本里，接手后请逐一排查。"], indent_first_chars=2)
    b.paragraph(["2. 运维口令库采用", D.Comment("KeePass 口令库", "口令库主口令：%s，仅限信息科三人知晓，不得写入其他文档。" % PF.PW_KDBX,
                                                 author=zjh.name, initials="周", dt=when - dt.timedelta(hours=1)),
                 "保存，文件放在信息科共享盘，库内条目按系统分组。"], indent_first_chars=2)
    b.paragraph(["3. 数据库 SYSTEM 账号仅在安装补丁与创建表空间时使用，", D.Run("两个 RAC 节点的 SYSTEM 口令相同，均为 %s，口令库里尚未登记" % PF.PW_ORCL_SYSTEM, hidden=True),
                 "。使用后需要在值班日志记录用途与时间。"], indent_first_chars=2)
    b.paragraph("4. 11 月初计划把 EMR 数据库迁到新的虚拟化集群，迁移方案由林浩牵头编写，何俊峰提供现有参数与备份策略。", indent_first_chars=2)
    b.paragraph("5. PACS、LIS 的数据库不在本次交接范围内，分别由罗文、彭宇负责。", indent_first_chars=2)
    b.heading("七、共享资料", 1)
    b.hyperlink("运维交接共享目录（HIS）", "file:///" + unc.replace("\\", "/").lstrip("/"), prefix="交接资料（巡检记录、变更单、参数基线表）存放在文件服务器：")
    b.paragraph("路径：" + unc, indent_first_chars=2)
    b.paragraph("交接确认：本说明所列内容已当面核对，接收人已能独立登录并完成一次 RMAN 增量备份演练。", indent_first_chars=2)
    b.paragraph("交接人签名：%s　　接收人签名：%s　　审阅：%s" % (hjf.name, lh.name, zjh.name))
    b.footer("【测试样本·虚拟数据】临澜市中心医院信息科　第 ", page_number=True)
    b.properties(title="信息科 HIS 与数据库运维交接说明", subject="HIS / EMR 数据库交接", author=hjf.name,
                 last_modified_by=zjh.name, company=PF.ORG_FULL, manager=zjh.name, keywords="交接;HIS;数据库",
                 created=dt.datetime(2024, 10, 17, 9, 0), modified=when, category="内部资料")
    b.attached_template(tpl)
    art = b.build()
    c.add("D1", art, [
        P("credential", his.db_pw, "第三节表格第 2 行", "A 组：HIS 应用账号 his_app，与配置、脚本、聊天截图中的口令相同"),
        P("account", his.db_user, "第三节表格第 2 行"),
        P("credential", PF.PW_KDBX, "第六节第 2 条批注（周建华）", "用于打开 密钥证书/信息科运维口令库.kdbx"),
        P("credential", old_pw, "第六节第 1 条删除修订", "已作废的旧应用账号口令"),
        P("credential", PF.PW_ORCL_SYSTEM, "第六节第 3 条隐藏文字", "HIS Oracle SYSTEM 口令，与终端截图、RMAN 脚本相同"),
        P("account", "SYSTEM", "第六节第 3 条"),
        P("ip", "10.121.20.10", "拓扑截图（OCR）；SCAN 地址"),
        P("ip", "10.121.20.11", "第三节表格第 3 行；拓扑截图"),
        P("ip", "10.121.20.12", "第三节表格第 4 行；拓扑截图"),
        P("ip", "10.121.1.60", "第三节表格第 6 行；拓扑截图"),
        P("host", "his-rac1", "第三节表格第 3 行"),
        P("host", "his-rac2", "第三节表格第 4 行"),
        P("url", tpl, "word/_rels/settings.xml.rels attachedTemplate", "远程模板（指向保留域名）"),
        P("url", unc, "第七节共享路径（UNC）"),
        P("person", hjf.name, "交接人、文档作者"),
        P("person", lh.name, "接收人"),
        P("person", zjh.name, "审阅人、批注与修订作者"),
        P("department", "信息科", "全文"),
        P("organization", PF.ORG_FULL, "文档属性 Company"),
        P("host", "his-app01", "拓扑截图（OCR）"),
        P("business_system", "电子病历系统", "第二节交接范围"),
    ], ocr_text=topo.meta["ocr_lines"])


# ----------------------------------------------------------------------------------------------------------------
@gen("D2")
def d2(c: Ctx):
    sl, zjh, wzg = person("沈立"), person("周建华"), person("吴志国")
    an = V["ancheng"]
    when = dt.datetime(2024, 10, 9, 10, 30)
    b = D.DocxBuilder(dt=when, author=sl.name)
    b.title("临澜市中心医院网络安全等级保护测评整改方案")
    b.paragraph("（提交院长办公会审议稿）", align="center")
    b.paragraph("编制：信息科　%s　　日期：2024 年 10 月 9 日" % sl.name, align="center")
    b.heading("一、测评概况", 1)
    _body(b, "按照《网络安全法》与等级保护制度要求，医院信息系统（HIS）、电子病历系统（EMR）、实验室信息系统（LIS）、PACS 以及互联网医院五个系统按第三级进行定级备案。"
             "2024 年 8 月 26 日至 9 月 6 日，医院委托%s（统一社会信用代码 %s）开展三级等保测评，测评师为%s。"
             "测评结论为“基本符合”，综合得分 78.6 分，共提出 31 项差距，其中高风险 6 项、中风险 14 项、低风险 11 项。" % (an.name, an.uscc, an.contact))
    _body(b, "本方案对测评中发现的问题逐项给出整改措施、责任人和完成时限，经院长办公会审议通过后，由信息科牵头、各使用科室配合实施，整改完成后申请复测。")
    b.heading("二、主要问题与整改措施", 1)
    wards_pw = "护士站共享账号 hsz_zyNN（NN 为病区号）"
    rows = [
        ["序号", "问题描述", "涉及对象", "风险", "整改措施", "责任人", "完成时限"],
        ["1", "住院部护士站终端使用共享账号，口令为 %s，多年未更换" % PF.PW_NURSE, wards_pw, "高", "取消共享账号登录，护士使用个人工号 + 个人口令；保留只读查询账号", "范秀英 / 韩鹏", "2024-11-30"],
        ["2", "LIS 数据库 sa 账号使用弱口令 %s，且与仪器接口服务共用" % PF.PW_LIS_SA, "lis-db01 10.121.20.31", "高", "更换为 16 位以上强口令，接口服务改用最小权限账号", "彭宇 / 睿检信息", "2024-11-15"],
        ["3", "院感监测系统管理员 admin 口令为 %s" % PF.PW_YGJC, "院感监测系统（ygjc.%s）" % DOM, "高", "首次登录强制改密，启用登录失败锁定", "邵雪梅 / 数维集成", "2024-11-15"],
        ["4", "接入交换机保留出厂默认口令 %s" % PF.PW_SWITCH_ADMIN, "LLCH-ACC-ZY10 等 24 台接入交换机", "高", "批量更换，改用 TACACS+ 认证", "陈思琪", "2024-12-15"],
        ["5", "运维堡垒机之外存在直连数据库的 22 端口与 1521 端口", "10.121.20.0/24 数据库区", "中", "在核心防火墙上收紧数据库区访问策略，仅允许应用服务器与堡垒机访问", "沈立", "2024-12-31"],
        ["6", "互联网医院 DMZ 区对公网开放了 8080 管理端口", "ih.%s（%s）" % (DOM, PF.IH_PUBLIC_IP), "中", "关闭 8080，管理访问经 VPN", "叶晨", "2024-11-10"],
        ["说明：高风险项（序号 1 至 4）须在 2024-11-30 前完成整改并提交佐证材料；中风险项随 12 月割接窗口完成。", "", "", "", "", "", ""],
    ]
    b.table(rows, merges=[(7, 0, 7, 6)], col_widths_cm=[1.0, 4.8, 3.2, 1.0, 4.4, 2.0, 1.8])
    b.paragraph("")
    b.heading("三、网络与区域调整", 1)
    _body(b, "测评指出医院内网分区不够清晰，门诊办公终端（10.121.60.0/23）与住院护士站（10.121.64.0/22）之间没有访问控制，影像设备区（10.121.50.0/24）"
             "与应用服务器区可以任意互访。整改方案按“基础服务区、应用服务器区、数据库区、外联前置区、互联网医院 DMZ、影像设备区、终端区”七个区域重新划分访问策略，"
             "在 LLCH-FW-01 上按业务白名单放行，并在 2024 年 12 月的割接窗口内分批实施。")
    _body(b, "医保专网（172.26.8.0/24）与院内网络之间保持单向访问，医保前置机仅开放结算接口所需端口，迁移到新虚拟化集群后同步调整。")
    b.heading("四、制度与人员", 1)
    _body(b, "修订《医院信息系统账号与口令管理办法》，明确口令长度不少于 12 位并包含大小写字母、数字与符号，90 天更换一次，禁止共享账号；"
             "新增《厂商远程维护管理规定》，厂商账号按项目申请、按周期回收，所有远程维护操作经堡垒机并留存审计。"
             "对信息科、各科室科秘书和护士长分三期开展信息安全培训，年内完成全员考核。")
    _body(b, "整改工作由%s（信息科副科长、网络安全负责人）牵头，%s（信息科科长）统筹，医务科%s科长协调临床科室配合。" % (sl.name, zjh.name, wzg.name))
    b.heading("五、经费与进度", 1)
    _body(b, "预计整改投入 86 万元，主要用于堡垒机扩容、日志审计系统、入侵防御升级和第三方复测。2024 年 11 月完成高风险项整改，12 月完成中风险项，"
             "2025 年 1 月申请复测，计划 2025 年 3 月前取得复测报告。")
    b.paragraph(["附：测评中现场演示的特权账号情况", D.Comment("域管理员", "测评时安澄测评现场验证过，LLCH\\administrator 的口令 %s 与 2023 年相同，尚未更换，整改时务必处理。" % PF.PW_AD_ADMIN,
                                              author=sl.name, initials="沈", dt=when)], indent_first_chars=2)
    b.footer("【测试样本·虚拟数据】等保整改方案　第 ", page_number=True)
    b.properties(title="网络安全等级保护测评整改方案", subject="等保整改", author=sl.name, last_modified_by=zjh.name,
                 company=PF.ORG_FULL, manager=zjh.name, keywords="等保;整改;弱口令", created=dt.datetime(2024, 10, 8, 14, 0), modified=when)
    art = b.build()
    c.add("D2", art, [
        P("credential", PF.PW_NURSE, "第二节表格第 2 行", "C 组：护士站共享账号弱口令"),
        P("credential", PF.PW_LIS_SA, "第二节表格第 3 行", "E 组：LIS sa 弱口令"),
        P("credential", PF.PW_YGJC, "第二节表格第 5 行（院感监测 admin 弱口令）"),
        P("credential", PF.PW_SWITCH_ADMIN, "第二节表格第 6 行（接入交换机出厂默认口令）"),
        P("credential", PF.PW_AD_ADMIN, "附注批注（沈立）", "域管理员口令，批注里明说测评时现场验证过"),
        P("account", "LLCH\\administrator", "附注批注"),
        P("account", "sa", "第二节表格第 3 行"),
        P("uscc", an.uscc, "第一节：测评机构统一社会信用代码"),
        P("organization", an.name, "第一节"),
        P("person", an.contact, "第一节测评师"),
        P("person", sl.name, "编制人、批注作者"),
        P("ip", PF.IH_PUBLIC_IP, "第二节表格最后一行（互联网医院公网地址）"),
        P("ip", "10.121.20.31", "第二节表格第 3 行"),
        P("cidr", "10.121.60.0/23", "第三节：门诊办公终端网段"),
        P("cidr", "10.121.64.0/22", "第三节：住院护士站网段"),
        P("cidr", PF.YB_PRIVATE_NET, "第三节：医保专网"),
        P("domain", "ygjc." + DOM, "第二节表格第 5 行（院感监测系统域名）"),
        P("department", "信息科", "编制单位"),
        P("organization", PF.ORG_FULL, "文档属性 Company"),
    ])


# ----------------------------------------------------------------------------------------------------------------
@gen("D4")
def d4(c: Ctx):
    kq = V["kangqiao"]
    hlx, mw = person("贺立新"), person("毛伟")
    when = dt.datetime(2024, 9, 12, 15, 10)
    ct_mac = PF.MODALITIES[1][4]
    ct_ip = PF.MODALITIES[1][3]
    b = D.DocxBuilder(dt=when, author=mw.name, track_revisions=False)
    b.title("128 排螺旋 CT 采购合同　附件三")
    b.subtitle("远程维护与数据安全条款")
    b.paragraph("合同编号：LLCH-SB-2024-0917　　甲方：%s　　乙方：%s" % (PF.ORG_FULL, kq.name), align="center")
    b.heading("第一条　适用范围", 1)
    _body(b, "本附件是甲乙双方就急诊 2 号机房 128 排螺旋 CT（设备资产编号 YX-2024-0217）签订的采购合同的组成部分，"
             "适用于乙方在设备质保期（自验收合格之日起 36 个月）及后续有偿维保期间，通过远程方式对设备进行诊断、软件升级和故障排除的全部活动。")
    b.heading("第二条　远程维护方式", 1)
    _body(b, "乙方只能通过甲方提供的 SSL VPN（%s，公网地址 %s）接入，不得使用其他远程控制软件。VPN 账号由甲方信息科按维护申请开通，"
             "有效期不超过 30 日，到期自动停用，需要续期的重新提交申请。设备接入地址与网卡信息如下：" % (PF.VPN_HOST, PF.VPN_PUBLIC_IP))
    rows = [
        ["项目", "内容", "说明"],
        ["设备", "128 排螺旋 CT（急诊 2 号机）", "AE Title：" + PF.MODALITIES[1][0]],
        ["", "设备地址：" + ct_ip, "MAC 地址：" + ct_mac],
        ["远程维护账号", "账号：%s" % PF.KQ_VPN_USER, "初始口令：%s，首次登录后须修改" % PF.PW_KQ_VPN],
        ["", "接入方式：VPN → 堡垒机 %s → 设备" % "10.121.1.20", "全程录屏，保存 180 天"],
        ["乙方联系人", "%s　%s" % (kq.contact, kq.phone), "邮箱：" + kq.email],
        ["甲方联系人", "%s（设备科科长）%s" % (hlx.name, hlx.mobile), "信息科值班电话：" + PF.SWITCHBOARD],
    ]
    b.table(rows, merges=[(1, 0, 2, 0), (3, 0, 4, 0)], col_widths_cm=[3.0, 7.2, 6.4])
    b.paragraph("")
    b.heading("第三条　数据安全责任", 1)
    _body(b, "乙方在远程维护中可能接触到设备中存储的患者检查信息，包括姓名、检查号、影像和报告。乙方承诺：一、不得导出、复制、截留或向第三方提供任何患者信息；"
             "二、需要将设备数据带回分析时，必须先由甲方对数据脱敏并书面同意；三、不得在设备或服务器上留存后门账号、远程控制程序或定时任务；"
             "四、发生数据泄露或疑似泄露的，乙方应在 2 小时内通知甲方信息科，并配合调查。")
    b.paragraph(["乙方人员离职或调岗的，乙方须在 3 个工作日内书面通知甲方回收其账号。", D.Del("本条违约金为合同总价款的 5%。", author=hlx.name, dt=when),
                 D.Ins("本条违约金为合同总价款的 10%，并承担甲方因此遭受的全部损失。", author=hlx.name, dt=when)], indent_first_chars=2)
    b.heading("第四条　审计与检查", 1)
    _body(b, "甲方有权通过堡垒机审计记录检查乙方的维护行为，乙方应配合甲方每年一次的安全检查。检查发现问题的，乙方应在 15 日内整改。"
             "甲方发现乙方违反本附件的，有权立即停用其远程维护账号并要求乙方出具书面说明。")
    b.heading("第五条　费用与收款账户", 1)
    _body(b, "合同总价款 1,860,000.00 元，其中质保期外的远程维护服务费按年度 3% 计收。甲方按合同约定向乙方指定账户付款：")
    rows2 = [["户名", "统一社会信用代码", "开户行", "账号"],
             [kq.name, kq.uscc, kq.bank, kq.account]]
    b.table(rows2, col_widths_cm=[4.2, 4.6, 3.8, 4.0])
    b.paragraph("")
    b.heading("第六条　保密与知识产权", 1)
    _body(b, "乙方及其维护人员对在履行本合同过程中知悉的甲方医疗数据、网络结构、账号信息和业务流程负有保密义务，保密期限自合同签订之日起至合同终止后三年。"
             "乙方工程师在远程维护中产生的诊断日志、参数备份和维护记录，其所有权归甲方；乙方因设备研发需要使用的，须经甲方书面同意并完成脱敏。"
             "乙方不得将甲方设备的运行数据用于任何与本合同无关的统计、培训或宣传。")
    b.heading("第七条　应急响应", 1)
    _body(b, "设备出现影响急诊检查的故障时，乙方应在接到电话后 30 分钟内通过远程方式响应，2 小时内给出处理方案；需要上门的，4 小时内到达现场。"
             "远程维护期间出现设备异常重启、影像丢失或数据库告警的，乙方应立即停止操作并通知甲方信息科值班室，由双方共同确认后方可继续。"
             "每次远程维护结束后 24 小时内，乙方须以电子邮件向甲方设备科提交维护记录，写明时间、操作人、操作内容和结果。")
    b.heading("第八条　其他", 1)
    _body(b, "本附件与主合同具有同等法律效力，附件内容与主合同不一致的，以本附件关于远程维护与数据安全的约定为准。"
             "因本附件引起的争议，双方先行协商，协商不成的，提交甲方所在地人民法院诉讼解决。本附件一式四份，甲乙双方各执两份，自双方盖章之日起生效。")
    b.paragraph("甲方统一社会信用代码：%s" % PF.ORG_USCC, indent_first_chars=2)
    b.paragraph("甲方（盖章）：%s　　乙方（盖章）：%s　　签订日期：2024 年 9 月 12 日" % (PF.ORG_FULL, kq.name))
    b.footer("【测试样本·虚拟数据】合同附件三　第 ", page_number=True)
    b.properties(title="CT 采购合同附件三 远程维护与数据安全条款", subject="设备采购合同", author=mw.name, last_modified_by=hlx.name,
                 company=PF.ORG_FULL, manager=hlx.name, created=dt.datetime(2024, 9, 10, 9, 0), modified=when)
    art = b.build()
    c.add("D4", art, [
        P("credential", PF.PW_KQ_VPN, "第二条表格“远程维护账号”行", "康桥医疗维护账号初始口令，与授权书扫描件、设备联网台账相同"),
        P("account", PF.KQ_VPN_USER, "第二条表格"),
        P("uscc", kq.uscc, "第五条收款账户表"),
        P("uscc", PF.ORG_USCC, "签约页甲方统一社会信用代码"),
        P("bank_card", kq.account, "第五条收款账户表"),
        P("organization", kq.name, "合同首部与收款账户表"),
        P("person", kq.contact, "第二条乙方联系人"),
        P("phone", kq.phone, "第二条乙方联系人手机"),
        P("phone", hlx.mobile, "第二条甲方联系人手机"),
        P("email", kq.email, "第二条乙方联系人邮箱"),
        P("ip", ct_ip, "第二条设备地址"),
        P("mac", ct_mac, "第二条设备 MAC"),
        P("domain", PF.VPN_HOST, "第二条 VPN 域名"),
        P("ip", PF.VPN_PUBLIC_IP, "第二条 VPN 公网地址"),
        P("organization", PF.ORG_FULL, "文档属性 Company"),
    ])


# ----------------------------------------------------------------------------------------------------------------
@gen("D5")
def d5(c: Ctx):
    py, pxz, sl = person("潘晓"), person("袁明"), person("沈立")
    yb = PF.SYSTEMS["ybqz"]
    when = dt.datetime(2024, 10, 8, 11, 0)
    url = "https://yb-gw.%s/ybjy/api/v2/settle" % "linlan-ybj.example"
    b = D.DocxBuilder(dt=when, author=py.name)
    b.title("医保结算前置机迁移实施方案")
    b.paragraph("医保办　信息科　联合编制　2024 年 10 月 8 日", align="center")
    b.heading("一、背景与目标", 1)
    _body(b, "医保结算前置系统目前运行在 2016 年采购的两台物理服务器上，硬件已过保，磁盘阵列近半年出现三次降级告警。"
             "为保证门诊与住院医保实时结算不中断，决定把前置系统整体迁移到新建的虚拟化集群。迁移后前置机采用主备两节点部署，"
             "操作系统由 Windows Server 2012 R2 升级为 Windows Server 2019，数据库保持 MySQL 5.7 并同步到新数据库节点。"
             "目标是在 2024 年 10 月 15 日夜间的 4 小时割接窗口内完成切换，对临床科室的影响控制在 30 分钟以内。")
    b.heading("二、新旧环境信息", 1)
    rows = [
        ["项目", "旧环境", "新环境"],
        ["前置机地址", "10.121.30.11 / 10.121.30.12", "10.121.30.21 / 10.121.30.22"],
        ["数据库", "10.121.30.15:3306（库名 ybqz）", "10.121.30.25:3306（库名 ybqz）"],
        ["医保专网地址", "172.26.8.31", "172.26.8.41"],
        ["专网网段", PF.YB_PRIVATE_NET, PF.YB_PRIVATE_NET],
        ["医保平台接口", url, url],
        ["定点机构编码", PF.YB_ORG_CODE, PF.YB_ORG_CODE],
        ["系统账号", "%s / %s" % (yb.admin, yb.admin_pw), "沿用，割接后一周内更换"],
    ]
    b.table(rows, merges=[(5, 1, 5, 2)], col_widths_cm=[3.4, 6.6, 6.6])
    b.paragraph("")
    b.heading("三、迁移步骤", 1)
    b.numbered([
        "10 月 14 日完成新虚拟机交付、操作系统基线配置与杀毒策略下发；",
        "10 月 14 日下午在新环境部署前置程序、安装医保平台客户端证书，使用测试机构编码完成 20 笔联调交易；",
        "10 月 15 日 22:00 暂停门诊挂号收费医保通道，通知各窗口改用自费结算并登记；",
        "22:30 备份旧前置数据库，全量导入新数据库节点，核对交易流水表与结算明细表记录数；",
        "23:30 修改 HIS 侧前置地址配置，切换到新前置机并执行 5 笔小额真实结算验证；",
        "次日 00:30 恢复医保通道，补录窗口期内自费登记的医保患者，02:00 完成医保对账。",
    ])
    b.heading("四、风险与回退方案", 1)
    _body(b, "主要风险包括：客户端证书在新机器上导入失败、专网路由未及时放通、数据库字符集差异导致姓名乱码。对应措施是提前一周在新环境验证证书，"
             "路由器配置由信息科陈思琪在割接前一天提交变更并预先下发，字符集统一使用 utf8mb4。")
    b.paragraph(["回退条件：割接后 1 小时内小额验证交易失败率超过 5%，或医保平台返回证书类错误无法在 30 分钟内排除，立即回退到旧前置机。"
                 "回退操作由潘晓与何俊峰执行，旧前置机保留 7 天不下线。", D.Run("（内部备忘）旧前置机 10.121.30.11 的 ybqz 账号口令仍为 %s，回退时直接使用。" % yb.admin_pw, hidden=True)],
                indent_first_chars=2)
    b.heading("五、割接后验证清单", 1)
    _body(b, "割接完成后由医保办按下列清单逐项验证并签字：一是门诊普通门诊、门诊慢特病、住院入院登记、住院结算四类交易各完成一笔小额真实交易；二是医保平台返回的交易流水号与前置机交易表一致；"
             "三是 HIS 收费窗口弹出的医保结算窗口响应时间不超过 3 秒；四是异地就医结算、跨省备案查询两类交易在新前置机上可用；五是前置机时钟与 NTP 服务器偏差不超过 1 秒；"
             "六是前置机日志目录按每日滚动并保留 90 天，磁盘剩余空间不低于 100 GB；七是医保平台侧白名单已放通新前置机的专网地址。")
    b.heading("六、人员分工", 1)
    b.table([["姓名", "部门", "职责", "联系电话"],
             [py.name, "医保办", "割接总协调、医保平台联络", py.mobile],
             [pxz.name, "医保办", "业务验证与窗口通知", pxz.mobile],
             [sl.name, "信息科", "网络与安全策略", sl.mobile],
             ["方磊", "云衡医疗", "前置程序部署", V["yunheng"].phone]], col_widths_cm=[2.4, 2.6, 8.0, 3.6])
    b.paragraph("")
    b.heading("七、沟通与通知", 1)
    _body(b, "割接前三天由医保办通过 OA 通知各临床科室与收费窗口，说明暂停时间和临时处理办法；割接当晚 21:30 在值班群通报准备情况，割接开始、完成、验证通过三个节点各通报一次。"
             "割接期间如有患者因医保通道暂停产生投诉，由医务科值班人员负责解释，并记录患者姓名与联系方式，次日由医保办电话回访并补办医保结算。")
    b.footer("【测试样本·虚拟数据】医保前置机迁移实施方案　第 ", page_number=True)
    b.properties(title="医保结算前置机迁移实施方案", subject="医保前置迁移", author=py.name, last_modified_by=sl.name,
                 company=PF.ORG_FULL, manager=pxz.name, created=dt.datetime(2024, 10, 7, 9, 30), modified=when)
    art = b.build()
    c.add("D5", art, [
        P("credential", yb.admin_pw, "第四节隐藏文字；第二节表格“系统账号”行", "前置机操作系统账号 ybqz 的口令，与终端截图、日志一致"),
        P("account", yb.admin, "第二节表格“系统账号”行"),
        P("ip", "10.121.30.11", "第二节表格"),
        P("ip", "10.121.30.21", "第二节表格"),
        P("ip", "172.26.8.31", "第二节表格“医保专网地址”行"),
        P("cidr", PF.YB_PRIVATE_NET, "第二节表格“专网网段”行"),
        P("url", url, "第二节表格“医保平台接口”行"),
        P("organization", PF.ORG_FULL, "文档属性 Company"),
        P("person", py.name, "文档作者、人员分工表"),
        P("person", "方磊", "人员分工表"),
        P("phone", py.mobile, "人员分工表"),
        P("phone", pxz.mobile, "人员分工表"),
        P("department", "医保办", "编制单位"),
        P("department", "信息科", "编制单位"),
        P("business_system", "医保结算前置系统", "第一节背景"),
    ])


# ----------------------------------------------------------------------------------------------------------------
@gen("D6")
def d6(c: Ctx):
    lh, yc, ycz = person("陆海"), person("叶晨"), person("沈立")
    ih = PF.SYSTEMS["ih"]
    when = dt.datetime(2024, 10, 25, 17, 40)
    sms_key, sms_secret = sms_keys()
    ak, sk = "LTAI5tRxEhWq8nMc3Fy2Dk9B", "mQ4zLw7VtN1xHs6YpKc0BrJd2EaUf5G"
    b = D.DocxBuilder(dt=when, author=lh.name)
    b.title("互联网医院二期上线评审会会议纪要")
    b.paragraph("时间：2024 年 10 月 25 日 14:30　地点：行政楼 5 楼会议室　主持：%s（院长办公室主任）　记录：夏怡" % lh.name, align="center")
    b.heading("一、参会人员", 1)
    b.paragraph("院长办公室：陆海、夏怡；医务科：吴志国；药剂科：郑红梅；护理部：范秀英；财务科：钱芳；医保办：袁明；信息科：周建华、沈立、叶晨；"
                "云衡医疗：方磊。", indent_first_chars=2)
    b.heading("二、会议议题", 1)
    _body(b, "本次会议评审互联网医院二期功能的上线条件，包括在线复诊开方、药品配送、检查检验预约、电子处方流转、医保线上支付和患者随访六个模块，"
             "并就上线时间、风险处置和运行保障达成一致意见。")
    b.heading("三、各方汇报", 1)
    _body(b, "叶晨汇报了开发测试进展：六个模块已完成功能测试，累计测试用例 842 条，通过 821 条，剩余 21 条为医保线上支付的异常场景，计划 10 月 29 日前完成回归。"
             "压力测试在 800 并发下接口平均响应时间 420 毫秒，复诊开方接口在 1200 并发时出现数据库连接池耗尽，已把连接池上限由 100 调到 200 并重新压测。")
    b.paragraph(["短信通知方面，二期新增预约成功、检查报告出具、药品发货三类短信，网关账号已开通，当前使用的参数为："
                 "AppKey ", D.Ins(sms_key, author=yc.name, dt=when), "，AppSecret ", D.Ins(sms_secret, author=yc.name, dt=when),
                 "。叶晨表示测试完成后会把参数移入配置中心。"], indent_first_chars=2)
    b.paragraph(["对象存储用于保存问诊图片和电子处方 PDF，当前使用开发环境的 AccessKey：", D.Ins(ak, author=yc.name, dt=when),
                 "，SecretKey：", D.Ins(sk, author=yc.name, dt=when), "，生产环境的密钥由信息科统一创建后再替换。"], indent_first_chars=2)
    _body(b, "吴志国提出，在线复诊必须限定为已有线下就诊记录的慢性病患者，首次诊断不得线上开方；郑红梅强调电子处方须经药师审核后才能进入配送；"
             "袁明要求线上医保支付上线前由医保局完成接口验收。")
    b.heading("四、安全与运行保障", 1)
    b.paragraph(["沈立介绍了等保整改对互联网医院的要求：公网只开放 443 端口，管理端口关闭；测试医生账号 ", D.Comment("doc_test01", "测试医生账号 %s 的口令 %s 只用于预发布环境联调，正式上线前删除。" % (PF.IH_TEST_DOC, PF.PW_IH_TEST_DOC), author=yc.name, initials="叶", dt=when),
                 " 在上线前全部清理；上线首周安排信息科与云衡医疗双人值守。"], indent_first_chars=2)
    b.heading("五、各科室意见", 1)
    _body(b, "药剂科郑红梅提出，配送药品需与医院药品目录保持一致，限制类药品如麻醉药品、精神药品、医疗用毒性药品不得通过互联网医院配送，二期系统应在开方环节拦截；"
             "同时建议增加药师审方的超时提醒，审方超过 30 分钟未处理的处方自动提醒药剂科组长。护理部范秀英建议随访模块把出院患者的护理随访纳入，由责任护士在系统内填写随访记录。")
    _body(b, "财务科钱芳指出，线上支付的退款需要与 HRP 对账，建议每日 02:00 生成一份线上收费与退款对账单，由财务科收费处核对后签字存档。"
             "医保办袁明补充，医保线上支付只对参保人本人开放，代付与亲属共济暂不上线；上线前医保局要求完成不少于 200 笔的联调样本，样本需覆盖职工医保、居民医保和异地参保三类。")
    _body(b, "医务科吴志国要求把患者知情同意书的电子签署流程在评审会后一周内补充到评审材料，并明确互联网诊疗病历的保存年限不少于 15 年。"
             "院长办公室陆海总结认为，二期功能范围合理，风险点已有对应措施，同意按计划推进，但要求信息科在上线前一周提交一份完整的应急预案和回退方案。")
    _body(b, "心血管内科蒋立作为临床代表发言，认为复诊开方对高血压、冠心病稳定期患者很有价值，但要求系统在开方页面强制展示最近一次线下检查结果与过敏史，"
             "避免医师在信息不全时开方；对血压控制不佳、近三个月有住院史的患者，系统应提示转线下就诊。该意见被会议采纳，列入二期上线前的验收项。")
    b.heading("六、会议决议", 1)
    b.numbered([
        "同意互联网医院二期于 2024 年 11 月 6 日 0 点切换上线，上线前须完成回归测试、安全扫描与应急演练；",
        "上线首周仅向心血管内科、内分泌科的复诊患者开放在线开方；",
        "短信网关与对象存储密钥上线前由信息科重新申请生产密钥，开发环境密钥作废；",
        "由夏怡负责整理会议纪要，11 月 1 日前向院长汇报评审结论。",
    ])
    b.paragraph("")
    b.paragraph("记录整理：夏怡　　审核：%s" % lh.name)
    b.footer("【测试样本·虚拟数据】会议纪要　第 ", page_number=True)
    b.properties(title="互联网医院二期上线评审会会议纪要", subject="互联网医院二期", author=lh.name, last_modified_by=yc.name,
                 company=PF.ORG_FULL, created=dt.datetime(2024, 10, 25, 16, 50), modified=when)
    art = b.build()
    c.add("D6", art, [
        P("access_key", sms_key, "第三节第 2 段（插入修订）", "短信网关 AppKey（叶晨添加，与 .env、开通邮件、sms-gateway.json 同组）"),
        P("access_key", sms_secret, "第三节第 2 段（插入修订）", "短信网关 AppSecret（与 .env、开通邮件、sms-gateway.json 同组）"),
        P("access_key", ak, "第三节第 3 段（插入修订）", "对象存储 AccessKey（开发环境）"),
        P("access_key", sk, "第三节第 3 段（插入修订）", "对象存储 SecretKey（开发环境）"),
        P("credential", PF.PW_IH_TEST_DOC, "第四节批注（叶晨）", "测试医生账号口令"),
        P("account", PF.IH_TEST_DOC, "第四节批注"),
        P("person", lh.name, "主持人、文档作者"),
        P("person", yc.name, "参会人员、修订与批注作者"),
        P("person", ycz.name, "第四节"),
        P("person", "方磊", "参会人员"),
        P("department", "院长办公室", "参会人员"),
        P("department", "医保办", "参会人员"),
        P("organization", "云衡医疗", "参会人员"),
        P("business_system", "互联网医院", "全文"),
        P("organization", PF.ORG_FULL, "文档属性 Company"),
    ])


# ----------------------------------------------------------------------------------------------------------------
@gen("D7")
def d7(c: Ctx):
    py = person("彭宇")
    lis = PF.SYSTEMS["lis"]
    when = dt.datetime(2023, 6, 19, 10, 0)
    vba = """Attribute VB_Name = "CriticalValue"
' 检验危急值报告生成宏 —— 检验科 彭宇 2023-06
' 作用：连接 LIS 库，读取最近 12 小时未通知临床的危急值，逐行填入下方登记表。
Option Explicit

Private Const LIS_CONN As String = "Driver={SQL Server};Server=%(ip)s,%(port)d;Database=%(db)s;UID=%(uid)s;PWD=%(pw)s;"

Private Function OpenLis() As Object
    Dim cn As Object
    Set cn = CreateObject("ADODB.Connection")
    cn.ConnectionTimeout = 8
    cn.Open LIS_CONN
    Set OpenLis = cn
End Function

Public Sub LoadCriticalValues()
    Dim cn As Object, rs As Object, sql As String, r As Long
    sql = "select top 50 patient_name, inpatient_no, item_name, result_value, unit, critical_low, critical_high, report_time " & _
          "from v_critical_pending where report_time >= dateadd(hour, -12, getdate()) order by report_time desc"
    Set cn = OpenLis()
    Set rs = cn.Execute(sql)
    r = 1
    Do While Not rs.EOF
        ActiveDocument.Tables(1).Rows.Add
        r = r + 1
        With ActiveDocument.Tables(1).Rows(r)
            .Cells(1).Range.Text = rs("patient_name")
            .Cells(2).Range.Text = rs("inpatient_no")
            .Cells(3).Range.Text = rs("item_name")
            .Cells(4).Range.Text = rs("result_value") & " " & rs("unit")
            .Cells(5).Range.Text = FormatRange(rs("critical_low"), rs("critical_high"))
            .Cells(6).Range.Text = Format(rs("report_time"), "yyyy-mm-dd hh:nn")
        End With
        rs.MoveNext
    Loop
    rs.Close
    cn.Close
End Sub

Private Function FormatRange(lo As Variant, hi As Variant) As String
    If IsNull(lo) Then lo = "-"
    If IsNull(hi) Then hi = "-"
    FormatRange = lo & " ~ " & hi
End Function

Public Sub MarkNotified(ByVal inpatientNo As String, ByVal nurse As String)
    Dim cn As Object
    Set cn = OpenLis()
    cn.Execute "update critical_notice set notified = 1, notify_time = getdate(), notify_nurse = '" & nurse & _
               "' where inpatient_no = '" & inpatientNo & "' and notified = 0"
    cn.Close
End Sub
""" % dict(ip=lis.db_ip, port=lis.db_port, db=lis.db_name, uid=lis.db_user, pw=lis.db_pw)
    b = D.DocxBuilder(dt=when, author=py.name)
    b.title("检验危急值报告单（模板）")
    b.paragraph("使用说明：本模板配套检验科《危急值报告制度》使用。打开文档后启用宏，点击“加载危急值”读取最近 12 小时内尚未通知临床的危急值，核对无误后打印，"
                "由检验技师电话通知病区并填写通知时间与接听护士姓名。", align="left")
    b.heading("一、危急值项目与界限", 1)
    rows = [["项目", "单位", "危急下限", "危急上限", "说明"],
            ["血钾", "mmol/L", "< 2.8", "> 6.2", "溶血标本须复查，排除假性升高后再报告"],
            ["血钠", "mmol/L", "< 120", "> 160", "与病区核对补液情况"],
            ["血糖", "mmol/L", "< 2.2", "> 25.0", "同时提示酮体检查"],
            ["血红蛋白", "g/L", "< 50", "> 200", "结合急诊失血史"],
            ["血小板", "×10^9/L", "< 20", "> 1000", "复查涂片排除聚集"],
            ["白细胞", "×10^9/L", "< 1.0", "> 50.0", "结合分类与形态"],
            ["凝血酶原时间 PT", "秒", "—", "> 30", "接受抗凝治疗者另行评估"],
            ["肌钙蛋白 I", "ng/mL", "—", "> 2.0", "立即通知心血管内科或急诊"],
            ["血气 pH", "—", "< 7.20", "> 7.60", "ICU、急诊重点关注"]]
    b.table(rows, col_widths_cm=[3.4, 2.0, 2.4, 2.4, 6.4])
    b.paragraph("")
    b.heading("二、报告流程", 1)
    _body(b, "检验技师在审核报告时发现达到危急界限的结果，应先核对标本质量、仪器状态与质控情况，必要时重新检测一次。确认无误后，须在 10 分钟内电话通知病区或门急诊医生，"
             "接听人需复述患者姓名、住院号、项目与结果，技师在 LIS 中登记接听人与通知时间。门诊患者无法联系医生时，通知急诊科值班医生，并同时短信提醒患者尽快返院。")
    _body(b, "夜班（20:00 至次日 08:00）由当班检验技师负责通知，白班由组长复核；医务科每月抽查危急值报告的及时率与完整率，及时率低于 95% 的班组要提交整改说明。")
    _body(b, "通知时使用固定话术：“这里是检验科，患者某某，住院号某某，某项目结果为某某，达到危急值，请立即处理，请您复述。”接听人复述无误后，技师在 LIS 的“危急值处理”页面点击确认，"
             "系统自动记录时间并向病区护士站打印机推送一份危急值提示单。若病区电话连续三次无人接听，技师应改打科室主任或总值班电话，并在备注中写明联系过程，不得因联系不上而不报告；夜间的危急值通知同时抄送总值班，次日交班时由组长复核。")
    b.heading("三、特殊情况处理", 1)
    _body(b, "标本溶血、脂血或采集量不足导致结果可疑时，不得直接发出危急值，应先通知病区重新采集并在 LIS 备注“标本不合格，已通知重采”，重采结果再按本制度报告。"
             "新生儿与儿童的危急界限与成人不同，儿科的界限由检验科与儿科联合制定，使用 LIS 中的“儿科危急值”规则，不适用本模板第一节的成人界限。"
             "门诊患者的危急值如无法在 30 分钟内联系到本人，须报告门诊办公室，并留存三次电话记录。")
    _body(b, "仪器故障期间使用手工方法或备用仪器检测出的危急值，同样适用本制度，报告单上注明检测方法。重大突发事件（批量伤员、疫情）期间，危急值通知可由急诊分诊台统一接收，"
             "但检验科仍需逐例登记。系统升级、LIS 停机期间，危急值改由电话与纸质登记表通知，恢复后 24 小时内补录系统。")
    b.heading("四、质量控制与统计", 1)
    _body(b, "检验科每月 5 日前统计上月危急值总例数、平均通知时间、超时例数与原因，报医务科备案。及时率的计算方法为：10 分钟内完成通知并登记的例数除以危急值总例数。"
             "对连续两个月及时率低于 95% 的班组，检验科主任约谈组长并制定整改计划，整改结果在科务会上通报。危急值通知记录与 LIS 登记保存不少于 3 年。")
    _body(b, "培训与考核方面，新入职的检验技师须在试用期内通过危急值报告流程的现场考核，考核内容包括界限值记忆、通知话术、复述核对和系统登记；"
             "每年组织一次危急值案例讨论，选取漏报、迟报、误报的真实案例（隐去患者信息）分析原因。临床科室护士长每季度反馈一次对危急值通知的意见，"
             "检验科据此调整通知方式，例如把重症监护室的危急值电话直接转到床位医师手机。")
    b.heading("五、登记表", 1)
    b.table([["日期时间", "患者姓名", "住院号", "项目与结果", "通知科室", "接听人", "通知时间", "检验技师"],
             ["", "", "", "", "", "", "", ""], ["", "", "", "", "", "", "", ""], ["", "", "", "", "", "", "", ""]],
            col_widths_cm=[2.2, 1.8, 2.2, 3.0, 2.0, 1.6, 1.8, 1.6])
    b.paragraph("")
    b.paragraph("模板维护：检验科 %s（LIS 管理员），分机 8302。修改界限值须经检验科主任邓春兰与医务科批准。" % py.name, indent_first_chars=2)
    b.footer("【测试样本·虚拟数据】检验科危急值模板　第 ", page_number=True)
    b.properties(title="检验危急值报告单模板", subject="危急值", author=py.name, last_modified_by=py.name,
                 company=PF.ORG_FULL, manager="邓春兰", created=when, modified=dt.datetime(2024, 3, 4, 9, 20))
    art = b.build(macro=True, vba_module_code=vba)
    c.add("D7", art, [
        P("credential", lis.db_pw, "VBA 模块 CriticalValue：LIS_CONN 常量", "E 组：LIS 库 sa 弱口令"),
        P("account", lis.db_user, "VBA 模块 CriticalValue：LIS_CONN"),
        P("connection_string", "Driver={SQL Server};Server=%s,%d;Database=%s;UID=%s;PWD=%s;" % (lis.db_ip, lis.db_port, lis.db_name, lis.db_user, lis.db_pw),
          "VBA 模块 CriticalValue：LIS_CONN"),
        P("ip", lis.db_ip, "VBA 模块 CriticalValue"),
        P("person", py.name, "文档作者与模板维护人"),
        P("person", "邓春兰", "模板维护说明"),
        P("department", "检验科", "模板维护说明"),
        P("organization", PF.ORG_FULL, "文档属性 Company"),
    ])


# ----------------------------------------------------------------------------------------------------------------
@gen("D8")
def d8(c: Ctx):
    cl, qf = person("蔡玲"), person("钱芳")
    when = dt.datetime(2024, 11, 4, 18, 0)
    rng = Ctx.rng("D8")
    b = D.DocxBuilder(dt=when, author=cl.name)
    b.title("2024 年第四季度绩效分配方案")
    b.paragraph("财务科　编制：%s　审核：%s　日期：2024 年 11 月 4 日　（草案，限财务科、院领导查阅）" % (cl.name, qf.name), align="center")
    b.heading("一、分配原则", 1)
    _body(b, "第四季度绩效按“收支结余、工作量、质量考核、重点任务”四项核算。科室绩效总额由医院核定，科室内部二次分配由科主任提出方案，财务科复核。"
             "护理、医技和行政后勤人员按岗位系数核发，参与互联网医院、日间手术、DRG 病组管理等重点工作的人员另设专项奖励。")
    _body(b, "本季度医疗收入较上季度增长 4.8%，药占比下降到 27.6%，耗材占比 21.3%，门诊均次费用 312 元。质量考核中病历甲级率、危急值报告及时率、"
             "医保拒付率作为扣分项，具体系数见附表。")
    b.heading("二、科室绩效总额", 1)
    depts = [("心血管内科", 186.4), ("神经内科", 142.8), ("呼吸与危重症医学科", 138.5), ("普外科", 171.2), ("骨科", 165.9), ("妇产科", 149.3),
             ("放射科", 118.7), ("检验科", 96.4), ("药剂科", 74.2), ("护理部", 212.6), ("信息科", 58.3), ("医保办", 32.1), ("财务科", 36.8), ("设备科", 28.9)]
    rows = [["科室", "绩效总额（万元）", "质量考核系数", "备注"]]
    for n, v in depts:
        rows.append([n, "%.1f" % v, "%.2f" % rng.choice([0.96, 0.98, 1.00, 1.00, 1.02]), rng.choice(["含日间手术专项", "含 DRG 管理专项", "", "", "含夜班补贴"])])
    b.table(rows, col_widths_cm=[4.4, 3.6, 3.2, 5.4])
    b.paragraph("")
    b.heading("三、信息科与医务人员绩效明细（节选）", 1)
    _body(b, "下表为发放到个人工资卡的明细，工资卡号由财务科从人事档案核对，发放前请各科室核对本人姓名与卡号。")
    rows = [["工号", "姓名", "科室", "岗位", "基础绩效", "奖励绩效", "工资卡号"]]
    chosen = PF.STAFF[:30]
    plants = []
    for p in chosen:
        q = PF.quarter_perf(p)
        card = staff_card(p)
        rows.append([p.eid, p.name, p.dept, p.title.split("（")[0], "%d" % q["basic"], "%d" % q["reward"], card])
        plants.append((p, card))
    b.table(rows, col_widths_cm=[1.6, 1.8, 2.2, 3.4, 1.8, 1.8, 4.2])
    b.paragraph("")
    b.heading("四、发放安排", 1)
    _body(b, "11 月 8 日前科室提交二次分配表，11 月 15 日财务科复核后经院长办公会审批，11 月 20 日随工资发放。个人绩效如有异议，请在发放后 5 个工作日内向财务科书面提出。")
    b.footer("【测试样本·虚拟数据】绩效分配方案（加密）　第 ", page_number=True)
    b.properties(title="2024 年第四季度绩效分配方案", subject="绩效", author=cl.name, last_modified_by=qf.name, company=PF.ORG_FULL,
                 created=dt.datetime(2024, 11, 4, 9, 0), modified=when)
    plain = b.build()
    data = ooxml_encrypt.encrypt_ooxml(plain.data, PF.PW_DOCX_JX, rng=random.Random("healthcare/D8/enc"))
    pl = []
    for p, card in plants[:14]:
        pl.append(P("bank_card", card, "第三节表格：%s 的工资卡号" % p.name))
    for p, _ in plants[:10]:
        pl.append(P("person", p.name, "第三节表格"))
    pl += [P("person", cl.name, "文档作者与编制人"), P("person", qf.name, "审核人"), P("department", "财务科", "文首"),
           P("organization", PF.ORG_FULL, "文档属性 Company")]
    c.add("D8", data, pl, password=PF.PW_DOCX_JX)
