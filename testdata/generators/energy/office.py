"""Word / PowerPoint / 老格式 / OpenDocument 文字与演示 / RTF / OFD。"""
from __future__ import annotations

import datetime as _dt
import io
import zipfile

from fmtkit import images as IMG
from fmtkit import ooxml_encrypt, worddoc
from fmtkit.odf import make_odp, make_odt
from fmtkit.ofd import make_ofd
from fmtkit.ooxml import docx as Dx
from fmtkit.ooxml.pptx import PptxBuilder
from fmtkit.rtf import make_rtf

from ._util import (MARK, OVERHAUL_DOCX_PW, P, cjk_count, docx_repeat_header_rows, dt, person_plants, pptx_master_date,
                    with_data)


def build(c, ctx):
    _secprot_plan(c, ctx)
    _scada_handover(c, ctx)
    _vpn_approval(c, ctx)
    _overhaul_plan_encrypted(c, ctx)
    _rtdb_interface(c, ctx)
    _baseline_report(c, ctx)
    _netsec_report_pptx(c, ctx)
    _dispatch_pptx(c, ctx)
    _overhaul_kickoff_pptm(c, ctx)
    _legacy_doc(c, ctx)
    _contract_rtf(c, ctx)
    _emergency_odt(c, ctx)
    _training_odp(c, ctx)
    _notice_ofd(c, ctx)


def _docx_text(art) -> str:
    return zipfile.ZipFile(io.BytesIO(art.data)).read("word/document.xml").decode("utf-8")


def _docx(c, rel, b, scenario, planted, risks, features, two_row_table=None, ocr_text=None, min_cjk=1500):
    """生成 docx / docm 并登记。正文汉字数按 <w:t> 统计，不足 min_cjk 直接报错（不靠泛化段落凑字数）；
    two_row_table 给出表序号时把该表前两行都做成重复标题行（真正的两行表头）。"""
    art = b.build()
    n = cjk_count(_docx_text(art))
    assert n >= min_cjk, "%s 正文只有 %d 个汉字" % (rel, n)
    if two_row_table is not None:
        art = with_data(art, docx_repeat_header_rows(art.data, two_row_table, 2))
    c.add(rel, art, fmt="docx" if not rel.endswith(".docm") else "docm", scenario=scenario, planted=planted, risks=risks,
          features=features, ocr_text=ocr_text)


# ---------------------------------------------------------------------------------------------- docx
def _secprot_plan(c, ctx):
    rel = "安全防护/电力监控系统安全防护总体方案（2026版）.docx"
    S, N, D = ctx.SYS, ctx.NET, ctx.DEVICES
    au, rv = ctx.person("段鹏"), ctx.person("梁建文")
    iso = D["isolator"]
    b = Dx.DocxBuilder(author=au["name"], dt=dt(3, 18, 10))
    b.title("%s电力监控系统安全防护总体方案" % ctx.ORG["plant_short"])
    b.subtitle("2026 年修订版 · 信息中心 · " + MARK)
    b.heading("一、编制依据与适用范围", 1)
    b.paragraph("本方案依据国家关于电力监控系统安全防护的规定及配套总体方案，结合%s两台 660MW 超超临界燃煤机组"
                "（1 号、2 号机组）近三年的改造情况编制，适用于厂内生产控制大区、管理信息大区以及与上级调度机构之间的"
                "数据通信。方案明确“安全分区、网络专用、横向隔离、纵向认证”的总体原则，对 2024 年版方案中已经不符合"
                "现场实际的部分作了修订，重点补充了实时数据库镜像、巡检 App 接入以及承包商远程运维三项新增业务的边界要求。"
                % ctx.ORG["plant"], indent_first_chars=2)
    b.paragraph("方案由信息中心牵头，生产技术部、调度中心、设备部、安全环保部共同会签。各部门在实施中发现与本方案"
                "冲突的现场条件，应在 5 个工作日内书面反馈信息中心，不得自行变更网络结构或开放端口。", indent_first_chars=2)
    b.heading("二、现状与安全分区", 1)
    b.paragraph("全厂网络按业务重要性划分为生产控制大区（安全 I 区、安全 II 区）和管理信息大区（安全 III 区及办公网）。"
                "生产控制大区统一使用 %s 地址段，其中 %s 为安全 I 区，%s 为安全 II 区；管理信息大区使用 %s，"
                "其中生产数据镜像服务器集中部署在 %s。" % (N["prod"], N["zone1"], N["zone2"], N["office"], N["mirror"]),
                indent_first_chars=2)
    b.table([
        ["大区", "安全区", "系统与主机", "", "", "责任部门"],
        ["", "", "主要系统", "主机 / 地址", "访问方式", ""],
        ["生产控制大区", "安全 I 区", "1 号机组 DCS", "cj-dcs-es01、cj-dcs-os01～06（%s 起）" % S["dcs"]["ip"], "仅 I 区内访问", "设备部"],
        ["", "", S["scada"]["name"], "%s 等（%s）" % (S["scada"]["host"], S["scada"]["ip"]), "仅 I 区内访问", "运行部"],
        ["", "", "OPC 采集接口机", "cj-opc01（192.168.31.32）", "向 SCADA 提供数据", "信息中心"],
        ["", "", S["rtu"]["name"], "%s（%s）" % (S["rtu"]["host"], S["rtu"]["ip"]), "经纵向加密上送省调", "调度中心"],
        ["", "", "纵向加密认证装置", "cj-vem01（%s）" % S["secprot"]["ip"], "调度数据网边界", "调度中心"],
        ["", "安全 II 区", S["rtdb"]["name"] + "主站", "%s、cj-rtdb02（%s 起）" % (S["rtdb"]["host"], S["rtdb"]["ip"]), "经防火墙向 I 区采集", "信息中心"],
        ["", "", "电能量采集、保信子站", "cj-ems01、cj-bx01", "非实时 VPN 上送", "调度中心"],
        ["管理信息大区", "安全 III 区", "实时数据库镜像", "%s（%s）" % (S["rtdb"]["mirror_host"], S["rtdb"]["mirror_ip"]), "只接收隔离装置推送", "信息中心"],
        ["", "应用区", S["pms"]["name"], "%s（%s）" % (S["pms"]["host"], S["pms"]["ip"]), "域账号登录", "生产技术部"],
        ["", "", S["ticket"]["name"], "%s（%s）" % (S["ticket"]["host"], S["ticket"]["ip"]), "域账号登录", "安全环保部"],
    ], merges=[(0, 0, 1, 0), (0, 1, 1, 1), (0, 2, 0, 4), (0, 5, 1, 5), (2, 0, 7, 0), (9, 0, 11, 0), (2, 1, 6, 1),
               (7, 1, 8, 1), (10, 1, 11, 1)],
        col_widths_cm=[2.4, 2.0, 3.6, 5.4, 2.8, 2.0])
    b.paragraph("与 2024 年版相比，安全 II 区目前部署实时数据库主备机、电能量采集、保信子站和历史数据转发站，其余业务"
                "均已迁移到管理信息大区。安全 I 区与安全 II 区之间部署硬件防火墙 %s（I 区侧 %s、II 区侧 %s），策略按最小化"
                "原则仅开放实时库采集所需的 TCP 端口，其余流量一律拒绝并记录日志。"
                % (D["fw_zone12"]["name"], D["fw_zone12"]["ip"], D["fw_zone12"]["peer"]), indent_first_chars=2)
    b.heading("三、横向隔离", 1)
    b.paragraph([
        "生产控制大区与管理信息大区之间部署电力专用横向单向安全隔离装置。正向隔离装置（编号 %s）的内网侧地址为"
        % iso["name"].split()[-1],
        Dx.Del(iso["old_ip"], author=rv["name"], dt=dt(3, 20, 15)),
        Dx.Ins(iso["ip"], author=rv["name"], dt=dt(3, 20, 15)),
        "，外网侧地址为 %s，仅允许安全 II 区的实时数据库主站向镜像服务器单向推送数据；反向隔离装置只用于两票系统向"
        "生产控制大区下发已审批的工作票编号，传输文件须经数字签名校验。" % iso["peer"],
    ], indent_first_chars=2)
    b.paragraph([
        "隔离装置的管理账号统一由信息中心保管，",
        Dx.Comment(Dx.Run("现场维护时由澜拓电力工程师在信息中心人员陪同下操作"),
                   "隔离装置管理口令已于 3 月 19 日更新为 %s，账号 %s。现场调试期间临时使用，调试结束后请白宇再改一次。"
                   % (S["secprot"]["pw"], S["secprot"]["admin"]), author=rv["name"], initials="LJW", dt=dt(3, 19, 17)),
        "，维护记录纳入运维堡垒机审计。",
    ], indent_first_chars=2)
    b.table([
        ["序号", "源", "目的", "传输内容", "方向"],
        ["1", "cj-rtdb01（%s）" % S["rtdb"]["ip"], "%s（%s）" % (S["rtdb"]["mirror_host"], S["rtdb"]["mirror_ip"]),
         "实时数据库测点快照与历史数据", "正向，单向"],
        ["2", "cj-ems01（192.168.31.150）", S["fuel"]["name"] + "（%s）" % S["fuel"]["host"], "日电量与分时电量文件（带数字签名）", "正向，单向"],
        ["3", S["ticket"]["name"] + "（%s）" % S["ticket"]["host"], "安全 II 区两票接口机", "已审批工作票编号与许可状态（带数字签名）", "反向，单向"],
    ], col_widths_cm=[1.2, 4.6, 4.6, 4.6, 2.4])
    b.heading("四、纵向加密认证", 1)
    b.paragraph("厂站与上级调度机构之间的调度数据网接入路由器为 %s，管理地址 %s，上联地址 %s。纵向加密认证装置部署在"
                "接入路由器与厂站交换机之间，与省调主站侧装置建立加密隧道，主站侧对端地址为 198.51.100.6。实时业务"
                "（IEC 60870-5-104 远动数据）与非实时业务（电能量、保信子站）分别走不同的 VPN 通道，策略由调度中心"
                "自动化专责黎晨维护，变更需报省调自动化处备案。" % (D["dispatch_rtr"]["name"], D["dispatch_rtr"]["ip"],
                                                   D["dispatch_rtr"]["wan"]), indent_first_chars=2)
    b.table([
        ["隧道", "业务", "本端地址", "对端地址", "端口 / 协议", "备注"],
        ["T1", "远动 104 主通道", S["rtu"]["ip"], "198.51.100.6", "TCP 2404", "实时"],
        ["T2", "远动 104 备通道", S["rtu"]["ip"], "198.51.100.5", "TCP 2404", "实时"],
        ["T3", "电能量采集", "192.168.31.150", "198.51.100.6", "TCP 2405", "非实时"],
        ["T4", "保信子站", "192.168.31.151", "198.51.100.5", "TCP 6000", "非实时"],
    ], col_widths_cm=[1.4, 3.2, 3.0, 3.0, 2.4, 1.8])
    b.heading("五、主机与终端防护", 1)
    b.numbered([
        "生产控制大区主机一律关闭无线网卡、蓝牙与多余的 USB 存储接口，USB 端口使用物理封签，开启需填写申请单。",
        "工程师站、操作员站安装经调度机构认可的主机加固软件，基线检查每季度一次，检查记录见信息中心共享盘。",
        "禁止在生产控制大区主机上保存口令文本文件；确需离线保管的，统一存放在信息中心密码库（KeePass 格式，"
        "主口令由主任与网络安全专责分段保管）。",
        "承包商笔记本电脑不得直接接入生产控制大区，只能通过运维堡垒机或厂内调试专用终端访问。",
        ("调试专用终端每次使用后由信息中心恢复系统镜像。", 1),
    ])
    b.paragraph("基线检查结果、隔离装置策略表和网络拓扑图统一存放在信息中心共享目录，访问需使用域账号。", indent_first_chars=2)
    b.hyperlink("安全防护资料目录", "file:///\\\\fs01.corp.kunyu-energy.example\\安全防护\\2026\\",
                prefix="共享目录：")
    b.hyperlink("调度中心备案说明", "https://wiki.kunyu-energy.example/secprot/dispatch-filing?rev=2026",
                prefix="备案流程：")
    b.heading("六、应急处置", 1)
    b.paragraph("发现生产控制大区存在异常外联、病毒告警或隔离装置策略被修改时，值长应立即向调度中心和信息中心报告，"
                "信息中心在 30 分钟内到达现场，必要时由调度中心申请将相关机组改为手动控制。事件处置结束后 3 个工作日内"
                "提交书面报告，报告抄送安全环保部。每年至少组织一次网络安全应急演练，演练脚本由信息中心编制，"
                "2026 年演练安排在 1 号机组 A 级检修结束后的第二周。", indent_first_chars=2)
    b.heading("七、职责分工", 1)
    b.bullets(["信息中心：方案归口管理、隔离与加密装置运维、基线检查、口令管理。",
               "调度中心：纵向加密策略、调度数据网接入、与省调的业务联系。",
               "设备部、运行部：DCS 与 SCADA 系统的日常运行，配合主机加固。",
               "安全环保部：监督检查与考核，组织应急演练。"])
    b.header("%s 内部资料 %s" % (ctx.ORG["plant"], MARK))
    b.footer(MARK, page_number=True)
    b.properties(title="电力监控系统安全防护总体方案（2026版）", subject="电力监控系统安全防护", author=au["name"],
                 last_modified_by=rv["name"], company=ctx.ORG["full"], manager=rv["name"],
                 keywords="安全分区;横向隔离;纵向加密;" + MARK, description="2026 年修订稿，送审版",
                 category="技术方案", revision=7, custom={"密级": "内部", "文件编号": "CJDC-XX-2026-004"})
    b.attached_template("https://templates.kunyu-energy.example/office/ky-tech-plan.dotx")
    _docx(c, rel, b,
          "信息中心工控安全工程师段鹏于 2026 年 3 月编写、梁建文审阅修订的澄江电厂安全防护总体方案送审稿，"
          "安全分区表是两行表头，审阅批注里顺手留下了隔离装置的新管理口令",
          [P("credential", S["secprot"]["pw"], "第三节批注（梁建文，3 月 19 日）", "正向隔离装置管理口令"),
           P("account", S["secprot"]["admin"], "第三节批注"),
           P("ip", iso["ip"], "第三节插入修订"),
           P("ip", iso["old_ip"], "第三节删除修订（隔离装置旧地址，已停用）"),
           P("cidr", N["zone1"], "第二节正文"), P("cidr", N["zone2"], "第二节正文"),
           P("cidr", N["mirror"], "第二节正文"),
           P("ip", "198.51.100.6", "第四节表格 T1 对端"),
           P("host", S["scada"]["host"], "第二节表格"), P("host", S["dcs"]["host"], "第二节表格"),
           P("host", S["rtdb"]["mirror_host"], "第二节表格"), P("host", S["pms"]["host"], "第二节表格"),
           P("ip", S["dcs"]["ip"], "第二节表格"), P("ip", S["scada"]["ip"], "第二节表格"),
           P("ip", S["rtu"]["ip"], "第二节表格"), P("ip", S["rtdb"]["ip"], "第二节表格"),
           P("ip", S["rtdb"]["mirror_ip"], "第二节表格"), P("ip", S["secprot"]["ip"], "第二节表格"),
           P("ip", D["fw_zone12"]["ip"], "第二节正文"), P("ip", D["dispatch_rtr"]["wan"], "第四节正文"),
           P("business_system", S["scada"]["name"], "第二节表格"),
           P("business_system", S["ticket"]["name"], "第二节表格"),
           P("business_system", S["fuel"]["name"], "第三节隔离装置策略表"),
           P("person", "黎晨", "第四节正文"), P("person", rv["name"], "文档属性 Manager / LastModifiedBy"),
           P("url", "https://templates.kunyu-energy.example/office/ky-tech-plan.dotx", "settings.xml 远程模板"),
           P("url", "https://wiki.kunyu-energy.example/secprot/dispatch-filing?rev=2026", "第五节超链接"),
           P("organization", ctx.ORG["full"], "文档属性 Company")],
          ["sensitive_hidden_content", "external_reference_honeytoken", "plaintext_credential",
           "privileged_account_exposure"],
          ["comment", "revision", "merged_cells", "doc_properties", "external_template", "unc_path",
           "multi_row_header"], two_row_table=0)


def _terminal_scada(ctx):
    S = ctx.SYS["scada"]
    return IMG.terminal_screenshot([
        ("C:\\Users\\scadaadmin>", "sc query KySCADAHist", ["SERVICE_NAME: KySCADAHist", "        STATE  : 4  RUNNING"]),
        ("C:\\Users\\scadaadmin>", "net user scadaadmin",
         ["User name                    scadaadmin", "Password last set            2021/6/30 14:02:11",
          "Password expires             Never", "Local Group Memberships      *Administrators"]),
        ("C:\\Users\\scadaadmin>", "ipconfig | findstr IPv4", ["   IPv4 Address. . . . . . . . . . . : " + S["ip"]]),
    ], title="管理员: 命令提示符 - %s" % S["host"], fmt="png", theme="windows", width=900, min_rows=14)


def _scada_handover(c, ctx):
    rel = "运行交接/SCADA工程师站交接说明（钱勇→万军）.docx"
    S = ctx.SYS["scada"]
    a, bp = ctx.person("钱勇"), ctx.person("万军")
    hand = dt(4, 7, 16)
    lead = ctx.person(ctx.shift_lead(hand.date())["day"])
    lt = ctx.VENDOR["澜拓电力"]
    shot = _terminal_scada(ctx)
    b = Dx.DocxBuilder(author=a["name"], dt=hand)
    b.title("%s工程师站交接说明" % S["name"])
    b.subtitle("运行部 · 交接人 %s · 接收人 %s · %s" % (a["name"], bp["name"], MARK))
    b.heading("1. 交接背景", 1)
    b.paragraph("本人自 2026 年 4 月起转为集控值班岗位，不再承担 SCADA 工程师站与历史服务器的日常维护，相关工作移交给万军。"
                "交接期间 1 号、2 号机组均在运行，交接内容不涉及任何组态下装。本次交接在运行部值长%s的见证下进行，交接清单、"
                "工程师站钥匙和加密狗登记表一并移交，请接收人逐条核对后在最后一页签字。" % lead["name"], indent_first_chars=2)
    b.heading("2. 设备与软件", 1)
    b.table([
        ["项目", "内容", "说明"],
        ["历史服务器", "%s / %s" % (S["host"], S["ip"]), "Windows Server，SQL Server 历史库 SCADAHIS"],
        ["工程师站", "cj-scada-es01 / 192.168.31.31", "组态、画面修改，平时锁屏"],
        ["操作员站 1、2 号", "cj-scada-os01 / 192.168.31.41；cj-scada-os02 / 192.168.31.42", "集控室大屏两侧"],
        ["操作员站 3、4 号", "cj-scada-os03 / 192.168.31.43；cj-scada-os04 / 192.168.31.44", "集控室值长台"],
        ["授权", "加密狗 2 个", "一个插在历史服务器背板，一个在信息中心保险柜"],
        ["厂家支持", "%s %s" % (lt["short"], lt["contact"]), "电话 " + lt["mobile"]],
    ], col_widths_cm=[2.8, 6.4, 5.8])
    b.heading("3. 账号情况", 1)
    b.paragraph(["历史服务器与工程师站使用同一个本地管理员账号 %s，" % S["admin"],
                 "口令自 2021 年 6 月调试移交后一直未改，原因是厂家的历史数据采集服务以该账号身份运行，改口令需要厂家到场"
                 "重新配置服务。",
                 Dx.Run("当前口令：%s（与 4 台操作员站的管理员一致，交接后请尽快和信息中心约时间统一更换）" % S["pw"],
                        hidden=True),
                 "具体口令已当面告知接收人。"], indent_first_chars=2)
    b.paragraph("4 台操作员站以 operator 账号自动登录，口令为 %s，该账号只具备画面浏览与操作权限，不能修改组态。"
                "工程师站修改画面前必须在两票系统中办理工作票，修改完成后导出组态备份并交信息中心归档。"
                % ctx.PW["scada_op"], indent_first_chars=2)
    b.heading("4. 日常巡检要点", 1)
    b.numbered(["每日 8:30 检查历史服务器采集服务状态（截图如下），服务名 KySCADAHist。",
                "每周一检查历史库磁盘空间，剩余低于 20% 时通知信息中心尹磊归档。",
                "每月第一个周三与实时数据库核对 1 号机组主汽压力、主汽温度、负荷三个测点的时标。",
                "发现操作员站画面卡顿超过 5 秒，先看交换机 CJ-PROD-SW01 端口指示灯，再联系信息中心。"])
    b.table([
        ["巡检项目", "周期", "合格标准", "异常时处理"],
        ["采集服务 KySCADAHist", "每日", "状态为 RUNNING，无 24 小时内的重启记录", "重启服务并观察 5 分钟，连续两次失败通知值长"],
        ["历史库磁盘剩余空间", "每周", "不低于 20%", "通知信息中心尹磊归档上季度数据"],
        ["操作员站画面刷新", "每班", "刷新周期不大于 2 秒", "检查交换机端口，再检查操作员站本身"],
        ["工程师站锁屏与钥匙", "每日", "锁屏，钥匙交接班签字", "发现未锁屏当场记录并报告值长"],
        ["UPS 与交换机指示灯", "每日", "无红灯、无告警音", "按《SCADA 系统故障应急预案》处理"],
    ], col_widths_cm=[3.6, 1.6, 5.6, 4.2])
    b.image(shot.data, width_cm=14, descr="历史服务器命令行截图", caption="图 1 历史服务器采集服务与账号状态")
    b.heading("5. 遗留问题", 1)
    b.bullets(["2 号机组 3 号操作员站显示器偶发闪屏，已报设备部，备件预计 5 月到货。",
               "工程师站 D 盘有 2023 年以前的组态备份约 40GB，是否清理需生产技术部贺子轩确认。",
               "厂家远程支持一律走信息中心的远程运维 VPN 审批流程，禁止在工程师站上安装远程控制软件。"])
    b.heading("6. 近半年故障处置记录", 1)
    b.table([
        ["时间", "现象", "处置过程", "结果"],
        ["2025-11-18", "2 号机组 SCADA 曲线无数据", "重启采集服务 KySCADAHist，检查 cj-opc01 采集进程后确认是 OPC 服务挂起",
         "当班恢复"],
        ["2025-12-09", "历史库磁盘剩余 14%", "信息中心尹磊把 2024 年归档数据迁移到备份服务器", "空间恢复到 41%"],
        ["2026-01-27", "操作员站 os02 画面刷新超过 5 秒", "查 CJ-PROD-SW01 端口指示灯，17 号端口光模块氧化，更换后正常",
         "当班恢复"],
        ["2026-02-14", "历史数据时标与 SOE 偏差 2.4 秒", "核查时钟同步装置 cj-gps01 的 NTP 配置，重设对时源", "偏差回到 0.1 秒内"],
        ["2026-03-19", "操作员站 os01 提示账号过期无法登录", "operator 账号设为口令永不过期，信息中心备案", "已闭环"],
    ], col_widths_cm=[2.4, 4.4, 6.6, 2.6])
    b.heading("7. 历史数据归档与应急", 1)
    b.paragraph("历史数据归档流程：每年 1 月由信息中心把上一年度的历史库数据按季度导出为压缩包，导出后计算校验值并在"
                "档案服务器登记存放位置，归档编号录入生产管理系统缺陷模块。日常运行中任何人不得自行删除或截断历史段，"
                "磁盘空间不足时按第 6 节记录的方式申请归档迁移。", indent_first_chars=2)
    b.paragraph("历史服务器采集服务异常停止时，先在服务管理器中重启 KySCADAHist 服务，重启后观察 5 分钟，确认实时曲线恢复"
                "刷新；如果连续两次重启仍失败，立即电话通知值长，并按《SCADA 系统故障应急预案》切换到操作员站本地趋势，"
                "同时联系信息中心和厂家远程支持。历史库所在磁盘写满时，不得直接删除数据文件，应由信息中心按归档流程"
                "处理，否则会造成历史数据断档，影响电量考核与事故追忆。", indent_first_chars=2)
    b.paragraph("操作员站全部失去画面时，运行人员按规程转入就地监视，SCADA 维护人员到场后先检查生产控制大区交换机和"
                "历史服务器网络连接，再检查操作员站本身。任何情况下都不允许为了恢复画面临时接入外部网络或使用个人"
                "笔记本连接生产控制大区。处置结束后 24 小时内填写缺陷记录，写清楚现象、原因、处置过程和遗留问题，"
                "并抄送生产技术部和信息中心。", indent_first_chars=2)
    b.paragraph("接收人在接手第一周内应完成以下熟悉工作：跟随交接人完成一次完整的日常巡检，独立完成一次历史库磁盘"
                "空间检查，在厂家工程师指导下浏览一遍组态工程的目录结构，并阅读近三年的 SCADA 缺陷记录。熟悉期内"
                "接收人不单独进行任何画面修改。", indent_first_chars=2)
    b.paragraph("交接期间（4 月 7 日至 4 月 30 日）如遇上述情况，交接人仍可电话协助，但现场操作一律由接收人执行，"
                "交接人不再登录工程师站和历史服务器。", indent_first_chars=2)
    b.paragraph("交接人：%s（工号 %s，手机 %s）    接收人：%s（工号 %s，手机 %s）    见证：值长 %s"
                % (a["name"], a["emp_id"], a["mobile"], bp["name"], bp["emp_id"], bp["mobile"], lead["name"]))
    b.header("运行部内部交接资料 " + MARK)
    b.footer(MARK, page_number=True)
    b.properties(title="SCADA 工程师站交接说明", author=a["name"], last_modified_by=a["name"], company=ctx.ORG["plant"],
                 keywords="SCADA;交接;" + MARK)
    _docx(c, rel, b,
          "运行部集控值班员钱勇 2026 年 4 月转岗前写给接班人万军的 SCADA 工程师站交接说明，"
          "管理员口令写成隐藏文字，正文里贴了一张历史服务器命令行截图",
          [P("credential", S["pw"], "第 3 节隐藏文字", "SCADA 历史服务器与工程师站本地管理员口令"),
                   P("credential", ctx.PW["scada_op"], "第 3 节正文", "SCADA 操作员站 operator 自动登录口令"),
                   P("account", S["admin"], "第 3 节正文"),
                   P("account", "scadaadmin", "图 1 截图（net user 输出）"),
                   P("ip", S["ip"], "第 2 节表格 / 图 1 截图"), P("ip", "192.168.31.31", "第 2 节表格"),
                   P("ip", "192.168.31.43", "第 2 节表格"),
                   P("host", S["host"], "第 2 节表格"),
                   P("phone", a["mobile"], "末段签字栏"), P("phone", bp["mobile"], "末段签字栏"),
                   P("person", a["name"], "末段签字栏"), P("person", bp["name"], "末段签字栏"),
                   P("person", lead["name"], "第 1 节正文 / 末段见证"),
                   P("phone", lt["mobile"], "第 2 节表格（厂家支持）"),
                   P("business_system", S["name"], "标题")],
          ["plaintext_credential", "privileged_account_exposure", "sensitive_hidden_content"],
          ["hidden_text", "embedded_image_ocr", "doc_properties"], ocr_text=shot.meta["ocr_lines"])


def _vpn_approval(c, ctx):
    rel = "远程运维/远程运维VPN接入审批单-澜拓电力-202605.docm"
    V = ctx.VENDOR["澜拓电力"]
    vu = ctx.vpn_user("许文杰")
    ap, it = ctx.person("白宇"), ctx.person("梁建文")
    R = ctx.SYS["rtdb"]
    b = Dx.DocxBuilder(author=ap["name"], dt=dt(5, 11, 9, 40))
    b.title("远程运维 VPN 接入审批单")
    b.subtitle("编号 YCYW-2026-0517 · " + MARK)
    b.paragraph("根据集团《生产控制大区远程运维管理规定》，外部单位远程接入厂内系统须逐次审批，审批单一事一单，"
                "有效期不超过 7 天。本次申请由%s提出，目的是在实时数据库主站版本升级前，远程核查管理信息大区镜像服务器"
                "的运行环境。实时库主站位于安全 II 区，厂家人员不得直接访问；本次作业的访问路径为“SSL VPN → 运维堡垒机 → "
                "实时库镜像服务器 %s”，全程录屏，结束后当日注销账号。" % (V["name"], R["mirror_host"]), indent_first_chars=2)
    b.table([
        ["申请单位", V["name"], "", "联系人", vu["name"]],
        ["联系电话", vu["mobile"], "", "邮箱", vu["email"]],
        ["访问目标", "%s（%s）" % (R["mirror_host"], R["mirror_ip"]), "", "访问时段",
         "2026-05-13 09:00 至 2026-05-15 18:00"],
        ["作业内容", "核查实时库镜像服务器的操作系统版本、补丁与磁盘空间，核对镜像与主站的同步延迟；"
                     "不进行任何写操作，不访问实时库主站及其他主机", "", "", ""],
        ["厂内陪同", "%s（%s）" % (ap["name"], ap["mobile"]), "", "审批", it["name"]],
    ], merges=[(0, 1, 0, 2), (1, 1, 1, 2), (2, 1, 2, 2), (3, 1, 3, 4), (4, 1, 4, 2)],
        col_widths_cm=[2.6, 4.4, 1.0, 2.2, 4.8])
    b.heading("开通信息（信息中心填写）", 2)
    b.paragraph("VPN 地址：https://%s/  临时账号：%s  初始口令：%s（首次登录强制修改功能对临时账号不生效，"
                "请陪同人员在作业结束后立即在 VPN 管理台禁用该账号）。"
                % (ctx.DEVICES["vpn"]["host"], vu["vpn"], ctx.PW["vpn"]))
    b.paragraph("堡垒机地址：%s，堡垒机账号 %s。堡垒机只授权下表中的目标，其余主机一律拒绝；禁止文件传输与剪贴板转发。"
                % (ctx.SYS["bastion"]["host"], vu["vpn"]))
    b.table([["目标主机", "协议与端口", "授权时段", "文件传输"],
             ["%s（%s）" % (R["mirror_host"], R["mirror_ip"]), "SSH 22、RDP 3389", "05-13 至 05-15 每日 09:00-18:00", "禁止"],
             ["实时库主站 %s（%s）" % (R["host"], R["ip"]), "—", "不授权", "禁止"]],
            col_widths_cm=[5.0, 3.4, 5.2, 2.2])
    b.heading("风险辨识与管控措施", 2)
    b.numbered(["接入方必须使用经过本单位安全检查的专用笔记本，安装正版防病毒软件且病毒库在 7 天以内。",
                "镜像服务器的数据是机组实时运行数据的副本，泄露后可以推断机组工况——作业全程堡垒机录屏，接入方不得截屏、"
                "拍照或复制任何数据，作业日志由堡垒机自动留存 180 天。",
                "镜像与主站之间只有正向隔离装置，镜像侧无法写入主站——即使接入方误操作，也不会影响生产控制大区；"
                "但镜像服务器的管理口令与只读账号口令相同的问题应在升级前一并整改。",
                "作业过程中如需访问生产控制大区，必须另行办理工作票并经值长同意，本审批单不覆盖生产控制大区。",
                "初始口令由陪同人员电话告知接入方，不在邮件与即时通讯工具中发送；作业结束后接入方提交书面作业报告，"
                "陪同人员在报告上签字确认，账号当日禁用。",
                "审批单打印一式两份，一份交信息中心存档，一份由陪同人员留存。"])
    b.heading("作业记录（陪同人员填写）", 2)
    b.table([["时间", "操作内容", "结果", "陪同人确认"],
             ["05-13 09:12", "VPN 登录、堡垒机二次认证", "成功", ap["name"]],
             ["05-13 09:20", "查看镜像服务器操作系统版本与补丁列表", "版本 5.8.2，缺 3 个补丁", ap["name"]],
             ["05-13 10:05", "检查数据盘空间与归档目录", "数据盘剩余 38%", ap["name"]],
             ["05-14 14:30", "核对镜像与主站的同步延迟", "平均 1.6 秒，最大 4 秒", ap["name"]],
             ["05-14 16:40", "接入方尝试通过堡垒机访问实时库主站，被策略拦截", "连接被拒绝，已口头警告", ap["name"]],
             ["05-15 16:50", "作业结束，退出堡垒机与 VPN", "账号已禁用", ap["name"]]],
            col_widths_cm=[2.4, 6.2, 3.6, 2.8])
    b.paragraph("作业期间接入方未发生其他越权访问，堡垒机录像共 4 段，总时长 5 小时 12 分钟，已由信息中心归档。接入方提交的"
                "作业报告指出，镜像服务器缺少的 3 个补丁为 KB5031354、KB5031362 与厂商历史库组件 5.8.3 累积更新，"
                "需要在实时库主站升级前安装，安装窗口建议安排在 1 号机组 A 级检修期间（9 月 3 日 DCS 停电后可同步"
                "实施）；镜像与主站的同步延迟在负荷波动时段偏大（最大 4 秒），建议把镜像的校验周期由 2 小时缩短到"
                " 1 小时，并在看板上对延迟超过 30 秒的情况增加黄色告警。信息中心据此在生产管理系统中登记了缺陷，"
                "并通知生产技术部在检修计划中预留时间。", indent_first_chars=2)
    b.paragraph("信息中心对本次作业的总体评价：接入方按审批范围作业，操作规范，作业报告内容完整。陪同过程中发现的"
                "两个问题已记录在案：一是接入方专用笔记本的病毒库日期为 5 月 4 日，接近 7 天的期限；二是作业第二天"
                "接入方曾尝试通过堡垒机访问实时库主站，被堡垒机策略拦截。后者已向接入方书面说明，要求其在今后的"
                "作业中严格按审批的目标主机操作。", indent_first_chars=2)
    b.paragraph("本次作业产生的堡垒机录像、VPN 登录日志和作业报告统一保存在信息中心远程运维档案中，保存期限三年。"
                "后续同类作业仍须重新审批，不得沿用本单开通的账号；如作业需要延期，应在有效期届满前一个工作日重新"
                "提交申请，由信息中心主任审批后另行开通。陪同人员对作业全过程负责，发现接入方有截屏、拷贝、"
                "访问未授权主机等行为时，应立即中断会话并上报。", indent_first_chars=2)
    b.paragraph("本审批单的宏用于从 OA 流程中自动带出申请编号与审批人，宏只读取本地字段，不访问网络。"
                "审批单编号 YCYW-2026-0517 已同步登记到两票系统的外来作业台账，验收人可凭编号查询录像与作业报告。")
    b.paragraph("申请人签字：%s（2026 年 5 月 11 日）        审批人签字：%s（2026 年 5 月 11 日）        "
                "陪同人签字：%s（2026 年 5 月 15 日）        账号注销确认：白宇（2026 年 5 月 15 日 17:05）"
                % (vu["name"], it["name"], ap["name"]))
    b.properties(title="远程运维 VPN 接入审批单", author=ap["name"], last_modified_by=it["name"],
                 company=ctx.ORG["plant"], keywords="远程运维;VPN;审批;" + MARK, category="审批表单")
    vba = ("Attribute VB_Name = \"Module1\"\n"
           "' 远程运维审批单：从文档属性带出申请编号（虚构测试宏）\n"
           "Sub AutoOpen()\n"
           "    Dim no As String\n"
           "    no = ActiveDocument.BuiltInDocumentProperties(\"Title\")\n"
           "    ActiveDocument.Variables(\"ApplyNo\").Value = \"YCYW-2026-0517\"\n"
           "End Sub\n")
    art = b.build(macro=True, vba_module_code=vba)
    n = cjk_count(_docx_text(art))
    assert n >= 1500, "%s 正文只有 %d 个汉字" % (rel, n)
    c.add(rel, art, fmt="docm",
          scenario="信息中心白宇 2026 年 5 月为澜拓电力工程师远程核查实时库镜像服务器开通临时 VPN 时填写的带宏审批单，"
                   "开通信息栏里写了 VPN 初始口令，五月中旬作业结束后补齐了作业记录与签字",
          planted=[P("credential", ctx.PW["vpn"], "开通信息栏", "远程运维 SSL VPN 临时账号初始口令"),
                   P("account", vu["vpn"], "开通信息栏 / 堡垒机授权表"),
                   P("url", "https://%s/" % ctx.DEVICES["vpn"]["host"], "开通信息栏"),
                   P("host", ctx.SYS["bastion"]["host"], "开通信息栏"),
                   P("host", R["mirror_host"], "表格 访问目标 / 堡垒机授权表"),
                   P("organization", V["name"], "申请单位"),
                   P("email", vu["email"], "表格 邮箱"),
                   P("person", vu["name"], "表格 联系人 / 申请人签字"),
                   P("phone", vu["mobile"], "表格 联系电话"), P("phone", ap["mobile"], "表格 厂内陪同"),
                   P("ip", R["mirror_ip"], "表格 访问目标 / 堡垒机授权表"),
                   P("ip", R["ip"], "堡垒机授权表（未授权的主站地址）")],
          risks=["plaintext_credential", "default_or_weak_password"],
          features=["macro_flag", "merged_cells", "doc_properties"])


def _overhaul_plan_encrypted(c, ctx):
    rel = "检修管理/1号机组A级检修总体计划（加密）.docx"
    pw = OVERHAUL_DOCX_PW
    O = ctx.OVERHAUL
    au = ctx.person("邱桂英")
    ps = ctx.VENDOR["磐石检修"]
    b = Dx.DocxBuilder(author=au["name"], dt=dt(6, 2, 14))
    b.title("1 号机组 A 级检修总体计划")
    b.subtitle("设备部 · 2026 年 6 月 · " + MARK)
    b.heading("一、检修工期与目标", 1)
    b.paragraph("1 号机组计划于 2026 年 9 月 1 日解列停机，9 月 3 日开工，10 月 18 日前完成全部检修项目，10 月 20 日"
                "并网，总工期 %d 天。本次 A 级检修的主要目标是：消除锅炉高温再热器管屏超温缺陷，完成汽轮机通流部分"
                "改造后的首次揭缸检查，更换 DCS 控制器电源模块，并同步实施生产控制大区主机加固整改。"
                % O["days"], indent_first_chars=2)
    b.heading("二、组织机构", 1)
    org = [("检修总指挥", "龚春兰", "设备部"), ("副总指挥（安全）", "钟晓东", "安全环保部"),
           ("副总指挥（运行）", "蒋立", "运行部"), ("技术负责人", "邵立新", "生产技术部"),
           ("计划协调", au["name"], "设备部"), ("安全总监", "侯雪", "安全环保部"),
           ("锅炉专业", "江涛", "设备部"), ("汽机专业", "秦立", "设备部"), ("电气专业", "顾思琪", "生产技术部"),
           ("热控与 DCS", "贺子轩", "生产技术部"), ("化学专业", "龚宇轩", "运行部"),
           ("网络与主机加固", "段鹏", "信息中心"), ("承包商项目经理", ps["contact"], ps["short"])]
    b.table([["职务", "姓名", "部门", "手机"]] +
            [[t[0], t[1], t[2], ps["mobile"] if t[1] == ps["contact"] else ctx.person(t[1])["mobile"]] for t in org],
            col_widths_cm=[3.6, 2.6, 3.2, 4.0])
    b.heading("三、主要检修项目", 1)
    b.numbered(["锅炉：高温再热器管屏割管检查 12 处、水冷壁防磨防爆检查、空预器密封改造。",
                "汽轮机：高中压缸揭缸检查、通流间隙测量、主汽门与调门解体检修。",
                "电气：发电机抽转子检查、主变压器例行试验、厂用电快切装置校验。",
                "热控：DCS 控制器电源模块更换（共 18 块）、全部 I/O 卡件通道校验、SOE 时钟对时检查。",
                "网络安全：DCS 工程师站与操作员站主机加固，关闭多余服务，统一更换本地管理员口令。"])
    b.heading("四、费用与外包", 1)
    b.paragraph("本次检修预算 %s 万元，其中外包工程费 %s 万元由%s承担主体工作，备品备件 %s 万元，"
                "技术监督与试验费 %s 万元，其余为不可预见费。外包合同金额与付款节点属于商业敏感信息，"
                "本计划仅限检修指挥部成员查阅，因此文档已加密，打开口令另行通知。"
                % ("{:,}".format(O["budget_wan"]), "{:,}".format(O["outsource_wan"]), ps["name"],
                   "{:,}".format(O["spares_wan"]), "{:,}".format(O["test_wan"])), indent_first_chars=2)
    b.heading("五、关键节点", 1)
    b.table([["节点", "日期", "责任人"],
             ["机组解列", O["shutdown"].isoformat(), ctx.person("蒋立")["name"]],
             ["开工、DCS 停电", O["dcs_off"].strftime("%Y-%m-%d %H:%M"), ctx.person("柏文斌")["name"]],
             ["揭缸", O["cylinder"].isoformat(), ctx.person("秦立")["name"]],
             ["DCS 电源更换完成", O["dcs_power_done"].isoformat(), ctx.person("贺子轩")["name"]],
             ["冷态验收", O["cold_accept"].isoformat(), ctx.person("龚春兰")["name"]],
             ["并网", O["grid"].isoformat(), ctx.person("韦海燕")["name"]]],
            col_widths_cm=[4.2, 4.2, 3.0])
    b.paragraph("检修期间每日 17:00 召开检修协调会，会议纪要当晚上传两票系统附件区。承包商入厂人员名单、"
                "安全培训考试成绩和特种作业证复印件由安全环保部汇总，入厂前三天完成审核。检修期间发生的任何设备"
                "异常、人身伤害未遂事件，承包商项目经理须在 1 小时内报告检修总指挥。", indent_first_chars=2)
    b.heading("六、安全与网络安全措施", 1)
    b.paragraph("检修现场实行区域隔离和挂牌管理，所有进入锅炉、汽机和电子间的承包商人员必须持有效入厂证，并通过"
                "安全环保部组织的三级安全教育考试。动火、受限空间、高处和起重作业实行作业票许可，作业票由设备部"
                "签发、安全环保部会签、运行部许可，作业结束后由许可人现场验收销票。", indent_first_chars=2)
    b.paragraph("检修期间每天开工前由各专业工作负责人召开班前会，交代当日作业内容、危险点和安全措施，班前会记录"
                "由工作负责人签字后交检修指挥部汇总。检修指挥部每周组织一次安全大检查，检查结果在周例会上通报，"
                "对违章作业的承包商人员按合同约定考核，情节严重的清退出场。所有起重机械和电动工器具入厂前须经"
                "安全环保部检验合格并贴检验标签，未贴标签的一律不得使用。", indent_first_chars=2)
    b.paragraph("检修结束后由设备部牵头组织冷态验收和热态验收，验收组成员包括生产技术部、运行部、安全环保部和承包商"
                "项目部。冷态验收重点检查检修项目完成情况、试验报告和缺陷消除情况；热态验收在机组并网带负荷后进行，"
                "重点检查主要参数是否达到检修目标。验收中发现的问题由承包商限期整改，整改完成前不签署竣工结算。", indent_first_chars=2)
    b.paragraph("DCS 与 SCADA 相关作业期间，承包商调试终端一律由信息中心统一配发，禁止使用自带笔记本；调试终端"
                "接入生产控制大区前须完成病毒查杀和补丁检查，作业结束后交回信息中心封存。DCS 工程师站口令更换"
                "安排在控制器电源模块更换完成之后，由信息中心与%s共同完成，新口令只登记在信息中心口令库，"
                "不在任何纸质文件中出现。" % ctx.VENDOR["衡远自控"]["name"], indent_first_chars=2)
    b.properties(title="1 号机组 A 级检修总体计划", author=au["name"], company=ctx.ORG["plant"],
                 keywords="A级检修;" + MARK)
    plain = b.build().data
    data = ooxml_encrypt.encrypt_ooxml(plain, pw, rng=c.rng(rel))
    pl = []
    for t in org:
        if t[1] == ps["contact"]:
            pl.append(P("phone", ps["mobile"], "第二节表格 承包商项目经理"))
        else:
            pl += person_plants(ctx, [t[1]], "第二节表格", ("name", "mobile"))
    pl += [P("organization", ps["name"], "第二节表格 / 第四节"), P("department", "设备部", "第二节表格"),
           P("organization", ctx.VENDOR["衡远自控"]["name"], "第六节正文")]
    c.add(rel, data, fmt="docx",
          scenario="设备部检修计划专责邱桂英 2026 年 6 月编制的 1 号机组 A 级检修总体计划，含检修指挥部 13 人的联系方式"
                   "和外包费用，按指挥部要求用 Word 口令加密后发给指挥部成员",
          planted=pl,
          risks=["bulk_pii_exposure"], features=["password_required"], password=pw)


def _rtdb_interface(c, ctx):
    rel = "实时数据库/实时数据库接口说明V3.2.docx"
    R = ctx.SYS["rtdb"]
    au, rv = ctx.person("尹磊"), ctx.person("薛文")
    old_pw = ctx.PW["rtdb_old"]
    b = Dx.DocxBuilder(author=au["name"], dt=dt(4, 22, 10), track_revisions=True)
    b.title("实时数据库对外接口说明")
    b.subtitle("V3.2 · 信息中心数据库组 · " + MARK)
    b.heading("1 概述", 1)
    b.paragraph("实时数据库主站部署在安全 II 区（%s，主机名 %s），通过正向隔离装置向管理信息大区镜像服务器 %s（%s）单向"
                "同步。管理信息大区的所有应用（生产管理系统、巡检 App、燃料管理系统的负荷关联报表、集团生产数据中心）"
                "一律只能访问镜像库，禁止任何应用直接连接主站。本说明适用于镜像库的 SQL 网关接口与 REST 查询接口，"
                "供各应用开发人员与外包商对接使用。" % (R["ip"], R["host"], R["mirror_host"], R["mirror_ip"]), indent_first_chars=2)
    b.heading("2 连接方式", 1)
    b.paragraph("镜像库对外提供两种接口：JDBC 兼容的 SQL 网关（TCP %d，数据库名 KYRTDB）和 REST 查询接口（TCP %d）。"
                "两种接口共用一个只读账号 %s，不提供任何写入接口。JDBC 连接串示例如下："
                % (R["mirror_port"], R["rest_port"], R["admin"]))
    b.paragraph(Dx.Run("jdbc:kyrtdb://%s:%d/KYRTDB?user=%s&readOnly=true&charset=UTF-8"
                       % (R["mirror_ip"], R["mirror_port"], R["admin"]), font="Consolas", size=9))
    b.paragraph(["只读账号口令：",
                 Dx.Del(old_pw, author=rv["name"], dt=dt(4, 25, 11)),
                 Dx.Ins(R["pw"], author=rv["name"], dt=dt(4, 25, 11)),
                 "（2026 年 4 月 25 日例行轮换，旧口令已作废，各应用请同步修改配置文件）。"])
    b.paragraph("镜像库不开放任何关系型数据库端口，不允许通过 ODBC、JDBC 通用驱动直接连库；镜像服务器上的本地账号"
                "与应用账号无关，不得混用。", indent_first_chars=2)
    b.heading("3 测点命名规则", 1)
    b.paragraph("测点名由“机组号.系统.设备.参数”四段组成，全部使用大写字母与数字，例如 U1.BLR.SH.MSP 表示 1 号机组"
                "锅炉过热器主汽压力，U2.TUR.HP.EXT1T 表示 2 号机组高压缸一段抽汽温度。公用系统使用 U0 作为机组号。"
                "测点总数约 4.6 万个，其中模拟量 3.1 万个、开关量 1.5 万个。", indent_first_chars=2)
    b.table([
        ["测点", "描述", "数据类型", "单位", "采样周期"],
        ["U1.BLR.SH.MSP", "1 号机组主汽压力", "模拟量", "MPa", "1 s"],
        ["U1.BLR.SH.MST", "1 号机组主汽温度", "模拟量", "℃", "1 s"],
        ["U1.GEN.P", "1 号机组有功功率", "模拟量", "MW", "1 s"],
        ["U1.TUR.FDN.PUMP.A.SPD", "1 号机组汽动给水泵 A 转速", "模拟量", "r/min", "5 s"],
        ["U0.FUEL.COAL.STOCK", "煤场存煤量", "模拟量", "t", "1 h"],
        ["U2.ENV.SO2", "2 号机组脱硫出口 SO2 浓度", "模拟量", "mg/Nm³", "1 min"],
        ["U1.BLR.MILL.C.RUN", "1 号机组磨煤机 C 运行", "开关量", "—", "变位上送"],
        ["U1.TUR.TRIP", "1 号机组跳闸信号", "开关量", "—", "变位上送"],
    ])
    b.paragraph("模拟量按量程以工程量上送，应用侧不需要再做量程换算；开关量只有 0、1 两个取值，变位时由镜像主动推送"
                "一条变位记录，history 接口可查到变位时刻。同一个测点在主站与镜像上的时标一致，镜像不改变时标与时区，"
                "全部使用北京时间。", indent_first_chars=2)
    b.heading("4 REST 查询接口", 1)
    b.paragraph("REST 接口根地址为 http://%s:%d/api/v2/，认证使用 HTTP Basic，账号同只读账号。常用接口包括："
                "snapshot（按测点取实时值，参数 tags，多个测点用逗号分隔）、history（按时间段取插值或原始值，参数 tag、"
                "start、end、mode、step）、alarm（报警记录）、tags（测点元数据）。单次查询的时间跨度不得超过 7 天，"
                "返回点数不超过 10 万。" % (R["mirror_ip"], R["rest_port"]))
    b.bullets(["GET /api/v2/snapshot?tags=U1.GEN.P,U2.GEN.P",
               "GET /api/v2/history?tag=U1.BLR.SH.MSP&start=2026-04-01T00:00:00&end=2026-04-02T00:00:00&mode=interp&step=60",
               "GET /api/v2/alarm?unit=1&level=2&since=2026-04-20"])
    b.heading("5 白名单申请与数据保持", 1)
    b.numbered(["应用系统负责人在生产管理系统中提交“镜像库访问申请”，写明应用名称、服务器地址、接口类型与用途。",
                "信息中心数据库组核对服务器地址属于管理信息大区后，把地址加入镜像库白名单，并分配独立的应用标识。",
                "白名单变更在两个工作日内生效，申请人与数据库组各留一份确认记录。",
                "应用下线或服务器退役后，负责人应通知信息中心回收白名单与应用标识，每季度由数据库组清理一次长期无调用的标识。"])
    b.paragraph("镜像库在线保留 90 天的 1 秒级与 1 分钟级数据、三年的 1 小时聚合数据；更早的历史数据由集团生产数据中心"
                "归档，应用侧如需查询三年前的数据，请走离线导出流程而不是把镜像库当作长期存储。镜像磁盘剩余空间低于"
                " 20% 时，数据库组会优先压缩归档目录并通知大用户。本说明与示例代码由数据库组统一维护，各应用请以"
                "内部 Git 仓库中的最新版本为准。", indent_first_chars=2)
    b.heading("6 返回码与错误处理", 1)
    b.table([
        ["HTTP 状态", "错误码", "含义", "处理建议"],
        ["200", "0", "成功", "—"],
        ["400", "1001", "测点名格式不合法或不存在", "核对测点四段式命名与大小写"],
        ["400", "1002", "时间参数格式错误", "使用北京时间且不带时区后缀，如 2026-04-01T00:00:00"],
        ["401", "2001", "认证失败（账号或口令错误）", "核对只读账号口令；连续 5 次失败锁定 10 分钟"],
        ["403", "2002", "来源地址不在访问白名单", "在信息中心提交访问申请"],
        ["404", "1003", "接口路径不存在", "旧版 points 接口已于 V3.2 下线，改用 snapshot"],
        ["413", "3001", "查询跨度超过 7 天或返回点数超过 10 万", "缩小时间范围或增大 step"],
        ["429", "3002", "超过限流额度", "按 Retry-After 头部指示的秒数重试"],
        ["503", "4001", "镜像与主站同步延迟超过 60 s，暂停对外查询", "稍后重试，持续出现时联系信息中心数据库组"],
    ], col_widths_cm=[2.4, 1.8, 6.4, 5.4])
    b.heading("7 性能与限流", 1)
    b.paragraph("镜像库对每个应用账号限制 20 个并发连接，每秒 200 次查询。巡检 App 与生产管理系统已分别申请了独立的"
                "应用标识，日志中可按应用标识统计调用量。批量导出历史数据请走离线导出流程，在信息中心提交申请，"
                "导出结果以压缩包形式通过内部文件交换平台下发，不得通过邮件发送。", indent_first_chars=2)
    b.heading("8 常见问题", 1)
    b.paragraph("连接超时一般是应用服务器未加入镜像库访问白名单，请在信息中心提交访问申请；查询返回空结果时，先确认测点"
                "名大小写与机组号是否正确，再确认时间参数使用北京时间且不带时区后缀。应用侧如需新增测点订阅或提高限流额度，"
                "请提交书面申请并说明业务用途，由信息中心评估镜像库负载后答复。", indent_first_chars=2)
    b.heading("9 变更记录", 1)
    b.table([["版本", "日期", "修改人", "说明"],
             ["V3.0", "2025-11-03", au["name"], "增加 REST 接口"],
             ["V3.1", "2026-03-12", au["name"], "镜像服务器迁移至 %s；补充测点命名规则" % R["mirror_ip"]],
             ["V3.2", "2026-04-25", rv["name"], "只读账号口令轮换；下线 points 接口，统一为 snapshot / history；增加返回码表"]])
    b.properties(title="实时数据库对外接口说明 V3.2", author=au["name"], last_modified_by=rv["name"],
                 company=ctx.ORG["full"], keywords="实时数据库;接口;" + MARK)
    _docx(c, rel, b,
          "信息中心数据库管理员尹磊编写、开发工程师薛文 4 月 25 日以修订模式改过的实时库接口说明，"
          "修订痕迹里同时留着新旧两个只读口令，发给各应用开发方",
          [P("credential", R["pw"], "第 2 节插入修订", "实时库镜像只读账号口令（新）"),
                   P("credential", old_pw, "第 2 节删除修订", "实时库镜像只读账号口令（旧，已作废）"),
                   P("account", R["admin"], "第 2 节"),
                   P("connection_string", "jdbc:kyrtdb://%s:%d/KYRTDB?user=%s&readOnly=true&charset=UTF-8"
                     % (R["mirror_ip"], R["mirror_port"], R["admin"]), "第 2 节连接串"),
                   P("url", "http://%s:%d/api/v2/" % (R["mirror_ip"], R["rest_port"]), "第 4 节"),
                   P("ip", R["ip"], "第 1 节"), P("ip", R["mirror_ip"], "第 1 节"),
                   P("host", R["host"], "第 1 节"), P("host", R["mirror_host"], "第 1 节"),
                   P("business_system", R["name"], "标题 / 第 1 节")],
          ["plaintext_credential", "password_reuse", "sensitive_hidden_content"],
          ["revision", "doc_properties"])


def _baseline_report(c, ctx):
    rel = "安全防护/2026年第一季度工控主机基线检查报告.docx"
    au = ctx.person("段鹏")
    st = ctx.baseline_stats()
    K, items = ctx.BASELINE_CHECK, ctx.BASE_ITEMS
    lv = st["level"]
    pct = lambda n: "%.1f" % (100.0 * n / st["total"])  # noqa: E731
    usb = st["by_item"]["USB存储"]
    D, S = ctx.DEVICES, ctx.SYS
    b = Dx.DocxBuilder(author=au["name"], dt=dt(4, 3, 15))
    b.title("2026 年第一季度工控主机基线检查报告")
    b.subtitle("信息中心 · 检查日期 %s 至 %s · 报告日期 %s · %s" % (K["from"].isoformat(), K["to"].isoformat(),
                                                        K["report"].isoformat(), MARK))
    b.heading("一、检查概况", 1)
    b.paragraph("按照集团《%s》和《电力监控系统安全防护总体方案（2026 年版）》的要求，信息中心于 3 月 24 日至 27 日"
                "对澄江电厂生产控制大区的工控主机进行了本年度第一次基线检查。检查范围覆盖安全 I 区、安全 II 区共 %d 台主机，"
                "以及纵向加密认证装置、正向隔离装置、时钟同步装置等 %d 台网络专用装置的管理界面。管理信息大区的服务器与"
                "终端按办公网基线另行检查，不在本报告范围之内。" % (K["basis"], st["total"], K["devices"]), indent_first_chars=2)
    b.paragraph("检查组由信息中心%s组成，运行部%s全程陪同并负责机柜开门与屏锁解锁。检查采用离线采集脚本加人工核查："
                "采集脚本存放在信息中心专用 U 盘上，在现场以只读方式运行，输出主机名、地址、补丁列表、账户策略、共享、"
                "USB 存储与远程维护端口等 %d 个检查项的结果，结果文件带回后由白宇统一汇总，被检主机上不保留任何文件。"
                "对脚本无法判断的口令类问题，由检查组当场询问责任部门并人工记录。"
                % ("、".join(K["team"]), K["escort"], len(items)), indent_first_chars=2)
    b.table([["检查项", "基线要求"]] + [
        ["口令策略", "本地管理员口令符合复杂度要求，不为出厂默认值，12 个月内更换过"],
        ["账户锁定", "连续 5 次登录失败锁定账户"],
        ["默认共享", "关闭管理共享（C$、D$、ADMIN$）"],
        ["USB存储", "USB 存储设备被禁用或端口有物理封签"],
        ["远程维护接口", "Telnet、RDP 等远程维护端口按需开启并有访问限制"],
        ["审计策略", "开启登录、对象访问审计，日志保存不少于 180 天"],
        ["补丁", "操作系统与组态软件补丁与厂家确认清单一致"],
        ["主机加固软件", "安装主机加固软件且白名单为最新版本"],
        ["软件清单", "只安装与厂家交付清单一致的软件"],
    ], col_widths_cm=[3.2, 12.8])
    b.heading("二、检查结果", 1)
    b.paragraph("%d 台主机全部完成 %d 个检查项核查。全部符合的有 %d 台，占 %s%%；有一般问题、没有严重问题的 %d 台，"
                "占 %s%%；存在严重问题的 %d 台，占 %s%%。严重问题集中在口令管理（出厂默认口令、多年未更换、多台主机"
                "口令相同）和远程维护接口未关闭两类，与 2025 年等保测评的高风险问题一一对应。"
                % (st["total"], len(items), lv["符合"], pct(lv["符合"]), lv["一般"], pct(lv["一般"]), lv["严重"], pct(lv["严重"])),
                indent_first_chars=2)
    z = st["by_zone"]
    zc = {}
    for h in ctx.BASELINE_HOSTS:
        k = (h[3], ctx.baseline_level(h[4]))
        zc[k] = zc.get(k, 0) + 1
    b.table([["安全区", "受检台数", "符合", "一般", "严重"],
             ["安全 I 区", z["安全 I 区"], zc.get(("安全 I 区", "符合"), 0), zc.get(("安全 I 区", "一般"), 0), zc.get(("安全 I 区", "严重"), 0)],
             ["安全 II 区", z["安全 II 区"], zc.get(("安全 II 区", "符合"), 0), zc.get(("安全 II 区", "一般"), 0), zc.get(("安全 II 区", "严重"), 0)]],
            col_widths_cm=[3.6, 3.0, 3.0, 3.0, 3.0])
    b.paragraph("按检查项统计：USB 存储管控不符合 %d 台，默认共享 %d 台，审计策略 %d 台，补丁 %d 台，软件清单 %d 台，"
                "账户锁定 %d 台，远程维护接口 %d 台，口令策略 %d 台；主机加固软件在全部主机上均已安装，安装率由 2025 年"
                "第四季度的 %d%% 提高到 %d%%。与第四季度相比，USB 存储管控的问题主机由 %d 台减少到 %d 台，减少的 8 台"
                "主要是 2 号机组 DCS 操作员站，去年利用 2 号机组 C 修补贴了封签。"
                % (usb, st["by_item"]["默认共享"], st["by_item"]["审计策略"], st["by_item"]["补丁"], st["by_item"]["软件清单"],
                   st["by_item"]["账户锁定"], st["by_item"]["远程维护接口"], st["by_item"]["口令策略"],
                   K["prev_harden"], K["harden"], K["prev_usb"], usb), indent_first_chars=2)
    b.heading("三、存在严重问题的主机", 1)
    b.table([["主机名", "地址", "用途", "严重问题"]] + [[h[0], h[1], h[2], "；".join(h[4])] for h in st["severe"]],
            col_widths_cm=[3.2, 3.0, 3.8, 6.0])
    texts = [
        "（1）DCS 工程师站 cj-dcs-es01 的本地管理员 engineer 口令仍是 2019 年 8 月 DCS 改造移交时厂家设定的那一串，"
        "此后近 7 年没有更换，并且写在显示器背面的不干胶标签上，当班人员均可看到。该站的管理共享也处于开启状态，"
        "同网段主机可以直接访问 C$、D$。检查组当场撕除了标签，共享由设备部贺子轩在检查现场关闭。口令更换需要厂家"
        "%s到场重新授权组态软件，已列入 1 号机组 A 级检修的信息专业工单，计划 9 月 27 日前完成。" % ctx.VENDOR["衡远自控"]["name"],
        "（2）集控 SCADA 系统的历史服务器 cj-scada-srv01，其本地管理员 scadaadmin 口令与 4 台 SCADA 操作员站的管理员口令完全相同，"
        "自 2021 年 6 月调试移交后没有更换，历史数据采集服务以该账号身份运行。任意一台操作员站失陷，都可以直接以管理员"
        "身份登录历史服务器并修改或删除历史数据。SQL Server 的 sa 账号仍在启用，3 月的数据库错误日志中有来自操作员站的 "
        "sa 登录失败记录，与等保测评 H-02 相符。",
        "（3）远动 RTU cj-rtu01 的 Telnet 维护口（TCP 23）处于监听状态，维护账号 maint 使用的是厂家出厂格式的口令，"
        "检查组用维护笔记本接在 I 区交换机上即可登录。虽然该端口只在安全 I 区内可达，但等保测评已将其列为高风险问题 H-03。"
        "调度中心同意在 1 号机组解列、远动退出 1 号机组遥测之后的窗口内关闭 Telnet，改为本地串口维护。",
        "（4）时钟同步装置 cj-gps01 的 Web 管理界面仍使用出厂默认账号口令，任何能访问 192.168.31.110 的主机都可以修改"
        "对时参数。该装置同时是调度数据网路由器和纵向加密装置的 NTP 时间源，对时参数被篡改会影响 SOE 事件顺序和加密"
        "隧道的证书校验。信息中心将在 4 月 30 日前修改口令，并把管理地址限制为信息中心运维终端。",
        "（5）网络管理终端 cj-nms01 的本地 admin 账号为出厂默认口令，管理共享开启，USB 存储未禁用，三个严重项同时存在。"
        "该终端安装着生产控制大区全部交换机的网管软件，保存有设备清单与只读团体名。调度中心须在 4 月 15 日前完成整改。",
    ]
    for t in texts:
        b.paragraph(t, indent_first_chars=2)
    b.heading("四、一般问题", 1)
    gen_rows = [["主机名", "地址", "用途", "不符合项"]] + [[h[0], h[1], h[2], "、".join(h[4])] for h in st["general"]]
    b.table(gen_rows, col_widths_cm=[3.2, 3.0, 4.2, 5.6])
    b.paragraph("一般问题集中在三个方面。一是 USB 存储管控：%d 台主机的 USB 端口封签缺失或未禁用，其中 1 号机组 DCS "
                "操作员站 2 台、SCADA 操作员站 1 台、2 号机组 DCS 操作员站 2 台、网络管理终端 1 台，除网络管理终端外均为"
                "封签脱落后未及时补贴。二是审计策略：实时库主站、备机和日志审计主机 3 台的审计日志只保留 15 天，不满足 "
                "180 天的基线要求。三是补丁：防病毒服务器病毒库 41 天未更新（上游同步账号口令过弱，同步任务多次失败），"
                "历史数据转发站缺少 2026 年 3 月的操作系统补丁，保信子站有 2 个补丁未安装。此外 SCADA 工程师站和 OPC "
                "采集接口机各装有 1 个未登记软件；1 号、2 号机组 DCS 工程师站、SCADA 操作员站 3 和网络管理终端的默认共享"
                "开启（其中 DCS 工程师站已在现场关闭）；2 台主机的账户锁定策略未启用。" % usb, indent_first_chars=2)
    b.heading("五、与 2025 年等保测评问题的对应", 1)
    b.table([["等保编号", "问题", "本次检查情况", "后续安排"],
             ["H-01", "工程师站与操作员站使用相同的管理员口令，口令写在显示器背面", "cj-dcs-es01、cj-scada-srv01 仍存在，为严重问题",
              "1 号机组 A 级检修期间更换并分账号"],
             ["H-02", "SCADA 历史服务器以 sa 远程访问，口令长期未改", "sa 仍启用，3 月仍有 sa 登录失败记录", "A 修期间启用专用采集账号并禁用 sa"],
             ["H-03", "远动 RTU 开启 Telnet 维护，口令为厂家默认格式", "cj-rtu01 远程维护接口不符合", "1 号机组解列后关闭 Telnet"],
             ["H-04", "视频监控 NVR 使用出厂口令", "不在本次范围，合同要求 2 月 15 日前完成，截至检查日未完成", "信息中心另行跟踪"],
             ["M-08", "工控主机 USB 存储未禁用", "%d 台不符合，较上季度减少 8 台" % usb, "6 月 30 日前完成封签补贴"],
             ["M-07", "防病毒服务器病毒库超过 30 天未更新", "cj-av01 病毒库 41 天未更新", "4 月 15 日前恢复同步"]],
            col_widths_cm=[1.8, 5.0, 4.8, 4.4])
    b.heading("六、整改安排", 1)
    b.table([["序号", "问题", "责任部门", "整改方式", "完成时限"],
             ["1", "DCS 工程师站口令与管理共享", "设备部、信息中心、衡远自控", "A 修主机加固后更换 engineer 口令并登记口令库", "2026-09-27"],
             ["2", "SCADA 历史服务器与操作员站口令相同、sa 启用", "运行部、信息中心、澜拓电力", "A 修期间逐台更换口令，采集服务改用专用账号", "2026-10-15"],
             ["3", "远动 RTU Telnet 维护口", "调度中心、衡远自控", "1 号机组解列后关闭 Telnet，改本地串口维护", "2026-09-05"],
             ["4", "时钟同步装置、网络管理终端默认口令", "信息中心", "修改口令，限制管理地址", "2026-04-30"],
             ["5", "USB 存储、默认共享、账户锁定、审计策略", "各系统责任部门", "按基线逐台设置，在生产管理系统缺陷模块闭环", "2026-06-30"],
             ["6", "补丁与病毒库", "信息中心", "按《工控主机离线补丁与病毒库更新操作指引》执行", "2026-04-30"]],
            col_widths_cm=[1.2, 4.6, 3.6, 4.6, 2.4])
    b.paragraph("需要停机才能处理的项全部安排在 1 号机组 A 级检修窗口内（9 月 1 日解列、9 月 3 日开工、10 月 20 日并网），"
                "A 修开工前完成方案、备件与厂家人员协调；不需要停机的项在 6 月 30 日前完成。承包商调试终端按总体方案的"
                "要求由信息中心统一配发，接入生产控制大区前完成病毒查杀和补丁检查。", indent_first_chars=2)
    b.heading("七、复查", 1)
    b.paragraph("信息中心在 4 月和 6 月分两批复查不需要停机的整改项，复查时重新运行采集脚本并与本次结果逐项比对；A 修"
                "窗口内的整改项在机组并网前由安全环保部见证验收。复查结果写入两票系统的缺陷闭环记录，并在安全生产"
                "月度例会上通报。", indent_first_chars=2)
    b.paragraph("检查组：%s    陪同：%s    审核：%s" % ("、".join(K["team"]), K["escort"], K["reviewer"]))
    b.properties(title="2026Q1 工控主机基线检查报告", author=au["name"], company=ctx.ORG["plant"],
                 keywords="基线检查;工控安全;" + MARK)
    pl = []
    for h in st["severe"]:
        pl += [P("host", h[0], "第三节表格"), P("ip", h[1], "第三节表格")]
    for h in st["general"][:6]:
        pl += [P("host", h[0], "第四节表格"), P("ip", h[1], "第四节表格")]
    pl += [P("account", "engineer", "第三节（1）"), P("account", "scadaadmin", "第三节（2）"),
           P("account", "maint", "第三节（3）"), P("account", "admin", "第三节（5）"), P("account", "sa", "第三节（2）"),
           P("person", au["name"], "第一节"), P("person", "贺子轩", "第三节（1）"),
           P("organization", ctx.ORG["plant_short"], "第一节"), P("organization", ctx.VENDOR["衡远自控"]["name"], "第三节（1）"),
           P("business_system", S["scada"]["name"], "第三节（2）")]
    _docx(c, rel, b,
          "信息中心 2026 年 3 月底对生产控制大区 31 台主机做季度基线检查后，段鹏 4 月 3 日出具的检查报告，"
          "结论与同一次检查的明细表逐台一致",
          pl, ["privileged_account_exposure"], ["doc_properties"])


# ---------------------------------------------------------------------------------------------- pptx
def _netsec_report_pptx(c, ctx):
    rel = "汇报材料/2025年度网络安全工作总结与2026年计划.pptx"
    au = ctx.person("梁建文")
    S = ctx.SYS
    K = ctx.BASELINE_CHECK
    chart = IMG.dashboard_screenshot("2025 年网络安全态势", [
        {"title": "边界告警（万次）", "value": "38.6", "unit": "", "series": [3.1, 2.9, 3.4, 3.8, 2.7, 3.0],
         "status": "ok"},
        {"title": "主机加固覆盖率", "value": str(K["prev_harden"]), "unit": "%", "status": "warn", "note": "目标 90%"},
        {"title": "弱口令主机", "value": "5", "unit": "台", "status": "warn", "note": "cj-dcs-es01 等"},
    ], fmt="png", subtitle=ctx.ORG["plant_short"] + " 信息中心", width=1100, dt=_dt.datetime(2025, 12, 31, 15, 30))
    b = PptxBuilder(dt=dt(1, 12, 15))
    b.slide(title="2025 年度网络安全工作总结与 2026 年计划", layout="title",
            body=["信息中心 梁建文", "2026 年 1 月 · " + MARK])
    b.slide(title="一、2025 年主要工作", body=[
        "完成电力监控系统安全防护评估整改，评估问题 38 项已闭环 31 项，其余 7 项随 A 修整改",
        "调度数据网纵向加密装置升级，新增 2 条非实时业务隧道",
        "上线运维堡垒机，所有厂家远程运维纳入审计",
        (1, "全年审批远程运维 61 次，平均时长 3.2 小时"),
        "全年组织网络安全应急演练 2 次"],
            notes="讲稿：评估整改的 38 项里剩下 7 项，最难的是 DCS 工程师站口令，厂家说改了要重新做授权，拖到今年检修。")
    b.slide(title="二、态势数据", image=chart.data, image_descr="网络安全态势截图",
            notes="截图来自态势感知平台大屏，数据截至 12 月 31 日。主机加固覆盖率年底是 %d%%，明年一季度补齐到 %d%%。"
                  % (K["prev_harden"], K["harden"]))
    b.slide(title="三、重点系统账号情况", table=[
        ["系统", "管理账号", "口令轮换", "备注"],
        [S["scada"]["name"], S["scada"]["admin"], "未轮换", "厂家服务依赖"],
        [S["dcs"]["name"], S["dcs"]["admin"], "未轮换", "检修期整改"],
        [S["ad"]["name"], "Administrator", "季度", ""],
        [S["vms"]["name"], S["vms"]["admin"], "未轮换", "NVR 默认口令"],
    ], notes=["讲稿：视频监控 6 台 NVR 仍是出厂口令 %s，青岑安防说下月统一改。" % S["vms"]["pw"],
              "讲稿：域管理员口令 12 月已轮换，现为 %s，明年 3 月再轮换一次，只在密码库里有。" % ctx.PW["ad_old"]])
    b.slide(title="四、存在问题", body=[
        "工控主机口令管理薄弱：多年未改、多台相同、贴在显示器上",
        "承包商人员流动大，入厂安全培训走过场",
        "视频监控平台与办公网未完全隔离",
        "实时库镜像接口被 5 个应用共用一个只读账号"])
    b.slide(title="五、2026 年计划", body=[
        "1 号机组 A 级检修期间完成工控主机加固与口令统一更换",
        "建设集团统一密码库，取消 Excel 台账",
        "视频监控平台迁移到独立网段 %s" % ctx.NET["video"],
        "实时库镜像接口按应用拆分账号"], notes="计划第 3 条需要综合管理部出预算。")
    b.slide(title="附：内部讨论（不对外）", body=[
        "调度数据网接入路由器 enable 口令仍由调度中心掌握，信息中心无备份",
        "建议在检修期间与调度中心共同重置并登记"], hidden=True,
            notes="这页只给主任看：路由器 enable 现在是 %s，netops 的登录口令是 %s，调度中心黎晨知道。"
                  % (ctx.PW["enable"], ctx.PW["net"]))
    b.slide(title="谢谢", body=["信息中心 · 网络安全组", MARK])
    b.properties(title="2025 年度网络安全工作总结", creator=au["name"], last_modified_by=au["name"],
                 company=ctx.ORG["plant"], keywords="网络安全;年度总结;" + MARK)
    art = b.build()
    art = with_data(art, pptx_master_date(art.data, "2025/12/31"))
    c.add(rel, art, fmt="pptx",
          scenario="信息中心主任梁建文 2026 年 1 月在厂年度工作会上的网络安全汇报，演讲者备注和一页隐藏的"
                   "内部讨论幻灯片里写了 NVR、域管理员与路由器 enable 口令",
          planted=[P("credential", S["vms"]["pw"], "第 4 页演讲者备注", "视频监控 NVR 出厂默认口令"),
                   P("credential", ctx.PW["ad_old"], "第 4 页演讲者备注", "域管理员口令（2025 年 12 月轮换后的值）"),
                   P("credential", ctx.PW["enable"], "第 7 页（隐藏）演讲者备注", "调度数据网接入路由器 enable 口令"),
                   P("credential", ctx.PW["net"], "第 7 页（隐藏）演讲者备注", "调度数据网路由器 netops 登录口令"),
                   P("account", S["scada"]["admin"], "第 4 页表格"), P("account", S["dcs"]["admin"], "第 4 页表格"),
                   P("cidr", ctx.NET["video"], "第 6 页"),
                   P("business_system", S["vms"]["name"], "第 4 页表格"),
                   P("host", "cj-dcs-es01", "第 3 页图片（态势截图）")],
          risks=["plaintext_credential", "default_or_weak_password", "privileged_account_exposure",
                 "sensitive_hidden_content", "password_reuse"],
          features=["speaker_notes", "hidden_slide", "embedded_image_ocr", "doc_properties"],
          ocr_text=chart.meta["ocr_lines"])


def _dispatch_pptx(c, ctx):
    rel = "汇报材料/调度数据网接入改造方案（评审稿）.pptx"
    li = ctx.person("黎晨")
    D = ctx.DEVICES
    b = PptxBuilder(dt=dt(2, 26, 10))
    b.slide(title="调度数据网接入改造方案", layout="title", body=["调度中心 自动化专责 黎晨", "评审稿 · " + MARK])
    b.slide(title="改造背景", body=["现有接入路由器运行 9 年，备件停产",
                                 "省调要求 2026 年底前完成双平面接入",
                                 "纵向加密装置需要与新路由器同步调试"])
    b.slide(title="现状拓扑要点", body=[
        "接入路由器 %s，管理地址 %s" % (D["dispatch_rtr"]["name"], D["dispatch_rtr"]["ip"]),
        "上联省调地址段 %s" % ctx.NET["dispatch"],
        "远动 RTU %s 通过 104 规约上送" % ctx.SYS["rtu"]["ip"]])
    b.slide(title="双平面地址规划", table=[
        ["平面", "业务", "本端", "对端", "说明"],
        ["第一平面", "实时", "198.51.100.2", "198.51.100.1", "主用"],
        ["", "非实时", "198.51.100.2", "198.51.100.1", ""],
        ["第二平面", "实时", "198.51.100.4", "198.51.100.3", "备用"],
        ["", "非实时", "198.51.100.4", "198.51.100.3", ""],
    ], table_merges=[(1, 0, 2, 1), (3, 0, 2, 1)],
            notes="对端地址以省调最终下发为准；第二平面地址暂按文档段规划。")
    b.slide(title="实施步骤", body=["新路由器离线配置与测试", "申请检修窗口，切换第一平面", "观察 72 小时后切换第二平面",
                                 "拆除旧设备，配置备份归档"],
            notes="切换窗口选在 1 号机组停机后，避免影响 AGC。新旧路由器都用本地账号 netops 登录，口令由调度中心保管。")
    b.slide(title="风险与回退", body=["切换失败时 10 分钟内恢复旧路由器", "纵向加密证书提前一周向省调申请",
                                    "全程由调度中心与信息中心双人操作"])
    b.slide(title="需评审事项", body=["是否同步更换纵向加密装置", "改造费用由谁列支", MARK])
    b.properties(title="调度数据网接入改造方案", creator=li["name"], company=ctx.ORG["plant"],
                 keywords="调度数据网;改造;" + MARK)
    art = b.build()
    c.add(rel, art, fmt="pptx",
          scenario="调度中心自动化专责黎晨 2026 年 2 月为调度数据网双平面接入改造准备的方案评审幻灯片",
          planted=[P("ip", D["dispatch_rtr"]["ip"], "第 3 页"), P("cidr", ctx.NET["dispatch"], "第 3 页"),
                   P("ip", "198.51.100.3", "第 4 页表格"), P("host", D["dispatch_rtr"]["name"], "第 3 页"),
                   P("person", li["name"], "封面"), P("account", "netops", "第 5 页演讲者备注")],
          risks=["privileged_account_exposure"], features=["merged_cells", "speaker_notes", "doc_properties"])


def _overhaul_kickoff_pptm(c, ctx):
    rel = "检修管理/A级检修启动会（宏版·自动计时）.pptm"
    au = ctx.person("龚春兰")
    ps = ctx.VENDOR["磐石检修"]
    O = ctx.OVERHAUL
    b = PptxBuilder(dt=dt(8, 25, 9))
    b.slide(title="1 号机组 A 级检修启动会", layout="title", body=["设备部 · 2026 年 8 月 25 日", MARK])
    b.slide(title="检修目标", body=["零人身伤害、零设备损坏、零网络安全事件", "工期 %d 天，10 月 20 日并网" % O["days"],
                                 "消除高温再热器超温缺陷"])
    b.slide(title="组织机构", body=["总指挥：龚春兰", "安全：钟晓东", "承包商：%s" % ps["name"]])
    b.slide(title="安全要求", body=["两票三制严格执行", "承包商人员凭入厂证进出", "动火作业必须有监护人",
                                 "进入生产控制大区机房须信息中心陪同"])
    b.slide(title="网络安全专项", body=["禁止承包商自带笔记本接入 DCS 网络", "调试终端统一领用、统一回收",
                                    "工程师站口令在检修期间统一更换"],
            notes="段鹏负责口令更换，新口令只进密码库，不发邮件。")
    team = [("锅炉", "江涛"), ("汽机", "秦立"), ("电气", "顾思琪"), ("热控", "贺子轩"), ("化学", "龚宇轩"),
            ("输煤与燃料", "付秀霞"), ("脱硫与环保", "史强"), ("起重与起重机械", "武超"), ("消防与保卫", "侯雪"),
            ("网络与信息", "段鹏"), ("运行与调度联系", "黎晨")]
    b.slide(title="现场联系人", table=[["专业", "姓名", "手机"]] +
            [[t[0], ctx.person(t[1])["name"], ctx.person(t[1])["mobile"]] for t in team] +
            [["承包商项目经理", ps["contact"], ps["mobile"]]])
    b.slide(title="会议安排", body=["每日 17:00 协调会", "每周五安全例会", "计时宏在放映时自动显示剩余工期"])
    b.properties(title="A级检修启动会", creator=au["name"], company=ctx.ORG["plant"], keywords="检修;" + MARK)
    vba = ("Attribute VB_Name = \"Module1\"\n"
           "' 放映时在第 1 页显示距并网剩余天数（虚构测试宏）\n"
           "Sub OnSlideShowPageChange()\n"
           "    Dim d As Integer\n"
           "    d = DateDiff(\"d\", Date, DateSerial(2026, 10, 20))\n"
           "End Sub\n")
    art = b.build(macro=True, vba_code=vba)
    pl = [P("person", au["name"], "第 3 页"), P("organization", ps["name"], "第 3 页"),
          P("person", "钟晓东", "第 3 页"), P("person", "段鹏", "第 5 页演讲者备注")]
    for t in team:
        pl += person_plants(ctx, [t[1]], "第 6 页联系人表", ("name", "mobile"))
    pl += [P("person", ps["contact"], "第 6 页联系人表"), P("phone", ps["mobile"], "第 6 页联系人表")]
    c.add(rel, art, fmt="pptm",
          scenario="设备部部长龚春兰 2026 年 8 月 25 日检修启动会使用的带计时宏的演示文稿，附各专业现场联系人及手机号",
          planted=pl, risks=["bulk_pii_exposure"], features=["macro_flag", "speaker_notes", "doc_properties"])


# ---------------------------------------------------------------------------------------------- 老格式等
def _legacy_doc(c, ctx):
    rel = "档案/2019年DCS改造竣工资料移交清单.doc"
    S = ctx.SYS["dcs"]
    HY = ctx.VENDOR["衡远自控"]
    paras = [
        "坤舆能源澄江发电有限公司 1 号机组 DCS 改造工程竣工资料移交清单",
        "合同编号：KY-CJ-2019-DCS-07    移交单位：%s    接收单位：%s设备部    移交日期：2019 年 8 月 30 日"
        % (HY["name"], ctx.ORG["plant"]),
        "一、工程范围：1 号机组 DCS 控制器、操作员站及网络升级改造，包括分散处理单元（DPU）28 对、I/O 卡件 412 块、"
        "操作员站 6 台、工程师站 1 台、历史站 1 台及冗余工业以太网。合同价 1,286 万元，2019 年 3 月 1 日开工，"
        "2019 年 8 月 20 日完成 168 小时试运行。",
        "二、控制器与 I/O：DPU01～DPU28 全部冗余配置，冗余切换时间实测小于 20 ms；I/O 点数 AI 2,146 点、AO 612 点、"
        "DI 5,870 点、DO 2,205 点。竣工资料含 I/O 清单 3 册、端子接线图 6 册、机柜布置图 1 册、系统配置图 1 册。",
        "三、软件与组态备份：组态版本 V19.07-Build3（控制器、操作员站、历史站一致），组态备份光盘 2 张、系统镜像光盘 4 张，"
        "光盘与校验值清单存放于档案室第 3 排第 2 柜，工程师站 D 盘保留同一版本的备份目录。",
        "四、验收结论：工厂验收测试（FAT）于 2019 年 5 月 16 日至 18 日在厂家完成，现场验收测试（SAT）于 2019 年 8 月 5 日"
        "至 9 日完成，遗留的 3 项一般问题已在试运行前关闭；试运行期间自动投入率 100%，保护动作正确率 100%。",
        "五、授权文件：软件授权证书 1 份，加密狗 2 个（序列号 HY-DG-77012、HY-DG-77013），授权有效期至 2029 年 8 月。",
        "六、培训记录：运行人员培训 3 期共 46 人次，热控人员培训 2 期共 12 人次，考核成绩单随附。",
        "七、质保与遗留问题：质保期 24 个月，至 2021 年 8 月 30 日止；2 号控制器冗余切换时间偏长的缺陷由厂家承诺 2019 年"
        "12 月前升级固件解决。",
        "八、调试账号：附件《调试账号记录》记载，工程师站 %s（%s）本地管理员 %s 的口令为 %s，为本工程调试期间设定；"
        "操作员站自动登录账号 operator，口令与用户名相同，为系统出厂设置。上述账号在移交时未作更改。"
        % (S["host"], S["ip"], S["admin"], S["pw"]),
        "移交人：%s %s（%s）    接收人：贺子轩    档案管理员：严玲" % (HY["short"], HY["contact"], HY["mobile"]),
        "接收单位：%s设备部（盖章）" % ctx.ORG["plant"],
    ]
    art = worddoc.word_doc(paragraphs=paras, title="1 号机组 DCS 改造工程竣工资料移交清单", author="严玲",
                           company=ctx.ORG["plant"], dt=dt(3, 9, 10).replace(year=2019, month=8, day=30))
    c.add(rel, art, fmt="doc",
          scenario="2019 年 8 月 1 号机组 DCS 改造竣工时厂家衡远自控移交、档案室保存至今的 Word 97 格式竣工资料移交清单，"
                   "2026 年基线检查时被翻出来，第八条的调试账号记录里写着工程师站口令",
          planted=[P("credential", S["pw"], "第八条调试账号", "DCS 工程师站本地管理员口令（2019 年设定后未改）"),
                   P("credential", ctx.PW["dcs_op"], "第八条调试账号", "DCS 操作员站 operator 出厂默认口令（与用户名相同）"),
                   P("account", S["admin"], "第八条"), P("account", "operator", "第八条"),
                   P("ip", S["ip"], "第八条"), P("host", S["host"], "第八条"),
                   P("organization", HY["name"], "移交单位"),
                   P("organization", ctx.ORG["plant"], "接收单位"),
                   P("phone", HY["mobile"], "移交人"), P("person", "严玲", "档案管理员 / 文档作者")],
          risks=["plaintext_credential", "privileged_account_exposure", "default_or_weak_password"],
          features=["doc_properties"])


def _contract_rtf(c, ctx):
    rel = "合同/视频监控平台维保合同（2026年度）.rtf"
    V = ctx.VENDOR["青岑安防"]
    blocks = [
        {"type": "heading", "text": "视频监控平台年度维护保养合同"},
        {"type": "paragraph", "text": "合同编号：KY-CJ-2026-WB-012    " + MARK},
        {"type": "paragraph", "text": "甲方：%s（统一社会信用代码 %s）    乙方：%s（统一社会信用代码 %s）"
         % (ctx.ORG["plant"], ctx.ORG["plant_uscc"], V["name"], V["uscc"])},
        {"type": "heading", "level": 2, "text": "第一条 维保范围"},
        {"type": "paragraph", "text": "乙方负责甲方厂区视频监控平台（管理服务器 %s、NVR 6 台、前端摄像机 412 路）的年度维护保养，"
                      "包括季度巡检、故障抢修、软件升级与录像存储空间管理。" % ctx.SYS["vms"]["host"]},
        {"type": "heading", "level": 2, "text": "第二条 响应时间"},
        {"type": "paragraph", "text": "一般故障 4 小时内响应、24 小时内修复；涉及主控室、煤场、升压站的重点点位故障 1 小时内响应。"},
        {"type": "heading", "level": 2, "text": "第三条 账号与保密"},
        {"type": "paragraph", "text": "甲方为乙方开通平台运维账号 qc_maint，乙方不得将账号转借他人。乙方须在合同生效后 30 日内将全部 NVR "
                      "的出厂口令 %s 修改为甲方指定的强口令，并在修改后书面告知甲方信息中心。" % ctx.PW["nvr"]},
        {"type": "heading", "level": 2, "text": "第四条 费用与支付"},
        {"type": "paragraph", "text": "合同总价人民币 286,000 元，分四期按季度支付。"
                      "乙方收款账户：户名 %s，开户行%s，账号 %s。" % (V["name"], V["branch"], V["bank"])},
        {"type": "heading", "level": 2, "text": "第五条 联系方式"},
        {"type": "paragraph", "text": "甲方联系人：邵欣然 %s；乙方联系人：%s %s。" % (ctx.person("邵欣然")["mobile"], V["contact"], V["mobile"])},
        {"type": "paragraph", "text": "本合同一式四份，双方各执两份，自双方签章之日起生效，有效期至 2026 年 12 月 31 日。"},
    ]
    art = make_rtf(blocks, title="视频监控平台维保合同", author="邵欣然", company=ctx.ORG["plant"],
                   created=dt(1, 6, 10))
    c.add(rel, art, fmt="rtf",
          scenario="信息中心邵欣然 2026 年 1 月从合同管理系统导出的视频监控维保合同 RTF 文本，"
                   "合同条款要求乙方修改 NVR 出厂口令",
          planted=[P("credential", ctx.PW["nvr"], "第三条", "NVR 出厂默认口令"),
                   P("account", "qc_maint", "第三条"),
                   P("uscc", V["uscc"], "合同首部 乙方"), P("uscc", ctx.ORG["plant_uscc"], "合同首部 甲方"),
                   P("bank_card", V["bank"], "第四条 乙方收款账号"),
                   P("organization", V["name"], "合同首部 / 第四条"), P("organization", ctx.ORG["plant"], "合同首部 甲方"),
                   P("phone", V["mobile"], "第五条"),
                   P("phone", ctx.person("邵欣然")["mobile"], "第五条"), P("host", ctx.SYS["vms"]["host"], "第一条")],
          risks=["default_or_weak_password", "password_reuse", "plaintext_credential"], features=["doc_properties"])


def _emergency_odt(c, ctx):
    rel = "应急预案/全厂停电（黑启动）网络与通信保障预案.odt"
    ups = ctx.DEVICES["ups"]
    contacts = [("应急指挥（信息中心主任）", "梁建文"), ("信息中心值班", "邹梓涵"), ("信息中心值班", "沈嘉琪"),
                ("信息中心值班", "雷婷"), ("调度中心主任", "韦海燕"), ("调度中心值班", "覃浩"),
                ("调度中心值班", "龙欣怡"), ("调度中心值班", "孔德华"), ("调度中心值班", "路明远"),
                ("集控运行值长", "柏文斌"), ("集控运行值长", "卢国庆"), ("集控运行值长", "康志强"),
                ("集控运行值长", "米春生"), ("集控运行值长", "乔卫东"), ("安全环保部", "钟晓东"),
                ("设备部", "龚春兰"), ("生产技术部", "邵立新")]
    blocks = [
        {"type": "heading", "text": "全厂停电（黑启动）网络与通信保障预案", "level": 1},
        {"type": "paragraph", "text": "编制：信息中心  批准：梁建文  " + MARK},
        {"type": "heading", "text": "1 适用范围", "level": 2},
        {"type": "paragraph", "text": "本预案适用于全厂失去厂用电、需要通过柴油发电机和外部电源恢复机组的场景，"
                                      "规定了调度通信、生产控制大区网络和视频监控在黑启动过程中的保障措施。"},
        {"type": "heading", "text": "2 保障顺序", "level": 2},
        {"type": "paragraph", "text": "第一优先：调度电话与调度数据网接入路由器 CJ-DISP-RTR01（UPS 持续 4 小时）；"
                                      "第二优先：SCADA 历史服务器与操作员站；第三优先：视频监控平台与办公网。"},
        {"type": "paragraph", "text": "集控楼 UPS 管理卡地址 %s（%s，安全 II 区），管理账号 apc，口令在 UPS 机柜门内侧标签上；"
                                      "管理卡只允许从信息中心运维终端 %s 访问。" % (ups["ip"], ups["name"], ctx.SYS["bastion"]["ip"]),
         "comment": {"text": "标签上的口令是 apc/apc，2025 年巡检就提过要改，至今没改。", "author": "白宇"}},
        {"type": "heading", "text": "3 应急联系人", "level": 2},
        {"type": "table", "rows": [["角色", "姓名", "手机"]] +
                                  [[t[0], t[1], ctx.person(t[1])["mobile"]] for t in contacts]},
        {"type": "paragraph", "text": "（内部备注：卫星电话 PIN 码 2468，仅值长使用。）", "hidden": True},
        {"type": "heading", "text": "4 黑启动过程中的网络操作", "level": 2},
        {"type": "paragraph", "text": "柴油发电机带载后，先确认集控楼 UPS 输出正常，再按“生产控制大区交换机 → 纵向加密认证装置 → "
                                      "调度数据网接入路由器 → 实时数据库主站 → SCADA 历史服务器”的顺序逐台加电，每台设备指示灯"
                                      "正常后再加下一台；正向隔离装置和管理信息大区设备在调度数据网恢复后再加电。"},
        {"type": "paragraph", "text": "管理信息大区设备加电后，信息中心值班人员核对域控制器、堡垒机与日志审计主机状态，"
                                      "厂家远程运维通道在应急期间一律关闭，需要厂家支持时由信息中心在厂内终端上现场操作。"},
        {"type": "heading", "text": "5 恢复后检查", "level": 2},
        {"type": "paragraph", "text": "恢复供电后 2 小时内，信息中心逐台确认生产控制大区交换机、隔离装置、纵向加密装置的"
                                      "运行状态，并检查时钟同步。检查结果记入调度值班日志。"},
    ]
    art = make_odt(blocks, title="黑启动网络与通信保障预案", author="邹梓涵", created=dt(5, 20, 10),
                   header=ctx.ORG["plant"] + " 应急预案", footer=MARK, user_defined={"预案编号": "CJ-YA-XX-03"})
    pl = [P("credential", "apc/apc", "第 2 节批注（白宇）", "UPS 管理卡默认账号口令"),
          P("account", "apc", "第 2 节正文"), P("credential", "2468", "第 3 节隐藏文字", "卫星电话 PIN 码"),
          P("ip", ups["ip"], "第 2 节"), P("host", ups["name"], "第 2 节"),
          P("ip", ctx.SYS["bastion"]["ip"], "第 2 节"), P("host", "CJ-DISP-RTR01", "第 2 节"),
          P("person", "邹梓涵", "文档作者 / 第 3 节表格"), P("person", "白宇", "第 2 节批注作者")]
    pl += person_plants(ctx, [t[1] for t in contacts], "第 3 节应急联系人表", ("name", "mobile"))
    c.add(rel, art, fmt="odt",
          scenario="信息中心系统管理员邹梓涵 2026 年 5 月用 LibreOffice 起草的黑启动通信保障预案，附 17 人的应急联系人表，"
                   "白宇在 UPS 一段加了批注提醒默认口令没改",
          planted=pl,
          risks=["default_or_weak_password", "sensitive_hidden_content", "bulk_pii_exposure", "plaintext_credential"],
          features=["comment", "hidden_text", "doc_properties"])


def _training_odp(c, ctx):
    rel = "培训/承包商入厂网络安全培训.odp"
    hx = ctx.person("侯雪")
    slides = [
        {"title": "承包商入厂网络安全培训", "body": ["安全环保部 · 信息中心", "2026 年 A 级检修专场 · " + MARK]},
        {"title": "为什么要讲网络安全", "body": ["DCS 一旦感染病毒，机组可能非计划停运", "U 盘、笔记本、手机热点都是风险源"]},
        {"title": "六不准", "body": ["不准私接网线", "不准使用未登记 U 盘", "不准在工控主机上充电",
                                   "不准拍摄控制室屏幕", "不准安装任何软件", "不准透露账号口令"],
         "notes": "现场提问：有人问能不能用厂里 Wi-Fi，回答：访客 Wi-Fi KY-Guest 口令每周一换，本周是 Guest0831。"},
        {"title": "违规案例", "body": ["2024 年某承包商人员用手机给操作员站充电，被主机加固软件拦截并通报"]},
        {"title": "考试说明", "body": ["培训后闭卷考试，80 分合格", "不合格者不得入厂"], "hidden": True},
        {"title": "联系方式", "body": ["信息中心值班 " + ctx.LINES["信息中心值班"], "安全环保部 侯雪 " + hx["mobile"]]},
    ]
    art = make_odp(slides, title="承包商入厂网络安全培训", author="侯雪", created=dt(8, 27, 14))
    c.add(rel, art, fmt="odp",
          scenario="安全环保部安监专责侯雪 2026 年 8 月为 A 级检修承包商入厂培训准备的 ODP 课件，备注记了访客 Wi-Fi 口令",
          planted=[P("credential", "Guest0831", "第 3 页演讲者备注", "访客 Wi-Fi KY-Guest 本周口令"),
                   P("phone", hx["mobile"], "第 6 页"), P("phone", ctx.LINES["信息中心值班"], "第 6 页"),
                   P("person", "侯雪", "第 6 页")],
          risks=["default_or_weak_password", "plaintext_credential"], features=["speaker_notes", "hidden_slide", "doc_properties"])


def _notice_ofd(c, ctx):
    rel = "公文/关于开展2026年网络安全专项检查的通知.ofd"
    team = [ctx.person(n) for n in ("段鹏", "侯雪", "黎晨")]
    paras = [
        "坤舆能源集团有限公司文件",
        "坤舆能源〔2026〕37 号",
        "关于开展 2026 年网络安全专项检查的通知",
        "各下属单位：",
        "为落实电力监控系统安全防护要求，集团决定于 2026 年 6 月至 7 月开展网络安全专项检查。现将有关事项通知如下：",
        "一、检查范围：各发电厂生产控制大区、管理信息大区及与调度机构的数据通信。",
        "二、检查重点：默认口令与弱口令、远程运维管理、隔离装置策略、主机加固、承包商终端管理。",
        "三、材料报送：各单位于 6 月 20 日前将自查报告报送集团信息中心邮箱 xxzx@%s，联系人梁建文，电话 %s。"
        % (ctx.D, ctx.person("梁建文")["ext"]),
        "四、集团将组织交叉检查，检查结果纳入年度安全生产考核。交叉检查组成员：" +
        "；".join("%s（%s，%s）" % (p["name"], p["title"], p["mobile"]) for p in team) + "。",
        "坤舆能源集团有限公司（统一社会信用代码 %s）" % ctx.ORG["group_uscc"],
        "2026 年 5 月 28 日",
        MARK,
    ]
    art = make_ofd(paragraphs=paras, title="关于开展2026年网络安全专项检查的通知", author="集团办公室",
                   custom_data={"文号": "坤舆能源〔2026〕37 号", "密级": "内部"}, created=dt(5, 28, 9))
    c.add(rel, art, fmt="ofd",
          scenario="集团办公室 2026 年 5 月 28 日下发、各电厂从公文交换系统下载的 OFD 版网络安全专项检查通知",
          planted=[P("email", "xxzx@" + ctx.D, "第三条"), P("organization", ctx.ORG["full"], "落款"),
                   P("uscc", ctx.ORG["group_uscc"], "落款（集团统一社会信用代码）"),
                   P("person", "梁建文", "第三条"), P("phone", ctx.person("梁建文")["ext"], "第三条")] +
                  [P("phone", p["mobile"], "第四条交叉检查组") for p in team] +
                  person_plants(ctx, [p["name"] for p in team], "第四条交叉检查组", ("name",)),
          risks=[], features=["doc_properties"])
