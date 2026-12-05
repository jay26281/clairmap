"""文字处理类：docx / docm / doc / rtf / odt / ofd（公文、制度、方案、交接、纪要、审批表）。"""
from __future__ import annotations

from fmtkit import images, other, worddoc
from fmtkit.ooxml import docx as DX
from fmtkit.ooxml_encrypt import encrypt_ooxml

from . import profile as PF
from .common import MARK, D, P, rng
from .profile import AG, CRED, DOMAIN, ORG, S, SYSTEMS, VENDORS

R, Ins, Del, Cm, Lk = DX.Run, DX.Ins, DX.Del, DX.Comment, DX.Link


def _red_head(b, issuer: str, docno: str, title: str):
    """红头公文的版头：发文机关标志、发文字号、红色分隔线（用下划线段落模拟）、标题。"""
    b.paragraph(R(issuer, bold=True, color="C00000", size=30, east_asia_font="方正小标宋简体"), align="center")
    b.paragraph(docno, align="center", size=16, east_asia_font="仿宋")
    b.paragraph(R("━" * 22, color="C00000"), align="center")
    b.paragraph(R(title, bold=True, size=20, east_asia_font="方正小标宋简体"), align="center")


# =====================================================================================================
def f01_notice(c):
    path = "公文/临澜数管〔2026〕21号_关于印发政务数据共享交换平台安全管理办法的通知.docx"
    tang, lin, song = S("唐若琳"), S("林书言"), S("宋婧")
    share = SYSTEMS["share"]
    tpl = "https://oa.%s/templates/hongtou/llsj-fawen.dotx" % DOMAIN
    old_pwd = CRED["share_admin"]
    b = DX.DocxBuilder(author=tang.name, dt=D(2026, 5, 12, 10, 20), east_asia_font="仿宋", font_size=16)
    _red_head(b, ORG + "文件", "临澜数管〔2026〕21号",
              "临澜市政务服务和数据管理局关于印发《临澜市政务数据共享交换平台安全管理办法》的通知")
    b.paragraph("局机关各处室、直属单位，各有关市级部门：")
    b.paragraph("为进一步规范全市政务数据共享交换平台的安全管理，落实网络安全等级保护和数据安全管理要求，"
                "我局制定了《临澜市政务数据共享交换平台安全管理办法》，经 2026 年第 7 次局长办公会议审议通过，"
                "现印发给你们，请认真贯彻执行。执行中遇到的问题，请及时向我局数据资源处反馈。", indent_first_chars=2)
    b.paragraph("附件：临澜市政务数据共享交换平台安全管理办法", indent_first_chars=2)
    b.paragraph(ORG, align="right")
    b.paragraph("2026 年 5 月 12 日", align="right")
    b.paragraph("（此件公开发布。联系人：%s，联系电话：%s）" % (tang.name, tang.ext), indent_first_chars=2)
    b.paragraph("抄送：市委网信办，市大数据发展工作领导小组办公室。", size=14)
    b.paragraph("临澜市政务服务和数据管理局办公室　　　　　　　　2026 年 5 月 12 日印发", size=14)
    b.page_break()
    b.heading("临澜市政务数据共享交换平台安全管理办法", 1)
    chapters = [
        ("第一章　总　则", [
            "第一条　为加强临澜市政务数据共享交换平台（以下简称“共享平台”）安全管理，保障政务数据在共享交换过程中的"
            "保密性、完整性和可用性，根据《中华人民共和国网络安全法》《中华人民共和国数据安全法》《中华人民共和国个人信息"
            "保护法》以及省、市政务数据管理有关规定，结合本市实际，制定本办法。",
            "第二条　本办法适用于共享平台及接入共享平台的各级政务部门（以下简称“接入单位”）的前置交换系统、接口调用程序、"
            "数据目录及相关运维活动。",
            "第三条　共享平台安全管理坚持“谁主管谁负责、谁提供谁负责、谁使用谁负责”的原则，实行统一规划、分级管理、全程留痕。",
        ]),
        ("第二章　职责分工", [
            "第四条　市政务服务和数据管理局（以下简称“市数管局”）是共享平台的主管部门，负责制定安全管理制度，统筹平台安全"
            "建设、运行监测和应急处置。数据资源处负责数据目录编制、共享申请审核和接口授权管理；网络安全科负责平台等级保护、"
            "安全监测、日志审计和安全检查；信息中心负责平台基础设施、数据库和网络的日常运维。",
            "第五条　接入单位是本单位共享数据安全的责任主体，应明确一名分管领导和一名数据联络员，负责本单位前置机、"
            "调用账号和共享数据的安全管理，数据联络员变更的应在五个工作日内书面报备。",
            "第六条　平台运维服务商应当与市数管局签订保密协议和安全责任书，驻场人员实行实名备案，不得擅自复制、留存或"
            "对外提供平台数据，合同终止时应移交全部账号、文档并配合完成口令更换。",
        ]),
    ]
    for head, paras in chapters:
        b.heading(head, 2)
        for t in paras:
            b.paragraph(t, indent_first_chars=2)
    b.heading("第三章　接入与账号管理", 2)
    b.paragraph("第七条　接入单位申请接入共享平台，应提交《政务数据共享申请表》，注明前置机地址、调用接口、使用场景和数据"
                "安全保护措施，经数据资源处审核、分管局领导批准后开通。", indent_first_chars=2)
    b.paragraph("第八条　共享平台为每个接入单位分配唯一的应用标识（appKey）和应用密钥（appSecret）。应用密钥由网络安全科通过"
                "加密邮件或线下方式交付，接入单位不得将应用密钥写入前端代码、公开代码仓库或即时通讯群组。", indent_first_chars=2)
    b.paragraph(["第九条　平台管理员账号实行双人管理，由信息中心和数据资源处各保管一段口令。",
                 Cm("平台管理员账号 %s 的初始口令为" % share["admin"],
                    "制度正文和附表都不应出现具体口令，已删除，请起草处室注意。管理员账号名是否保留请数据资源处确认。",
                    author=lin.name, initials="LSY", dt=D(2026, 5, 11, 16, 42)),
                 Del(old_pwd, author=lin.name, dt=D(2026, 5, 11, 16, 40)),
                 Ins("网络安全科通过安全渠道单独发放的随机口令", author=lin.name, dt=D(2026, 5, 11, 16, 40)),
                 "，首次登录后应立即修改。"], indent_first_chars=2)
    b.paragraph("第十条　各类账号口令长度不少于十二位，包含大小写字母、数字和特殊字符，每九十天至少更换一次；人员调离或"
                "合同终止的，应在三个工作日内注销账号。禁止多人共用同一账号。", indent_first_chars=2)
    b.paragraph(["第十一条　接口调用实行 IP 白名单和调用频率限制。",
                 Cm("单个应用每秒调用不超过 50 次，单日调用不超过 20 万次",
                    "额度与网关现网配置一致（50 次/秒），已核对。", author=song.name, initials="SJ",
                    dt=D(2026, 5, 9, 11, 5)),
                 "；确需提高额度的，应书面申请并说明业务量测算依据。"], indent_first_chars=2)
    for head, paras in [
        ("第四章　数据安全", [
            "第十二条　共享数据按照“一般、重要、核心”分级管理。涉及个人身份证号码、银行账号、健康信息等个人敏感信息的"
            "接口，应采用“可用不可见”方式提供核验结果，原则上不直接返回明文。",
            "第十三条　接入单位应当按照申请的用途使用共享数据，不得超范围使用、不得向第三方提供、不得用于商业目的。"
            "确需改变用途的，应重新提出申请。",
            "第十四条　共享平台对传输数据采用国密 SM4 算法加密，对接口请求采用 HMAC-SHA256 签名校验，签名有效期不超过 5 分钟。",
            "第十五条　前置机应部署在接入单位政务外网安全区域，安装主机防护软件，关闭与共享交换无关的服务和端口，"
            "禁止同时连接互联网。"]),
        ("第五章　运维与审计", [
            "第十六条　运维人员应通过运维堡垒机登录平台服务器和数据库，禁止直接使用数据库高权限账号进行日常操作。",
            "第十七条　共享平台的调用日志、操作日志和安全日志应完整保存不少于六个月，并同步至市级安全日志审计平台。",
            "第十八条　网络安全科每季度对平台开展一次安全检查和弱口令核查，每年组织一次渗透测试，发现的问题应在规定"
            "时限内整改并书面报告整改结果。"]),
        ("第六章　应急处置", [
            "第十九条　发生数据泄露、平台被入侵、接口被滥用等安全事件时，发现单位应立即采取处置措施，并在一小时内向"
            "市数管局网络安全科报告。",
            "第二十条　市数管局根据事件等级启动应急预案，必要时暂停相关接入单位的调用权限，并会同公安等部门开展调查处置。"]),
        ("第七章　附　则", [
            "第二十一条　本办法由市数管局负责解释。",
            "第二十二条　本办法自印发之日起施行。《临澜市政务数据共享交换平台管理暂行办法》（临澜数管〔2022〕9号）同时废止。"]),
    ]:
        b.heading(head, 2)
        for t in paras:
            b.paragraph(t, indent_first_chars=2)
    b.heading("附表　共享平台账号登记表", 3)
    b.table([["账号类别", "账号", "使用对象", "管理责任人", "备注"],
             ["平台管理员", share["admin"], "共享平台管理控制台", "信息中心 / 数据资源处", "双人分段保管口令"],
             ["数据库应用账号", share["db_user"], "应用服务器 %s" % share["ip"], S("方振东").name, "仅限应用连接"],
             ["数据库只读账号", "sjgx_ro", "统计报表", "", "只读，禁止导出明细"],
             ["接口调用账号", "appKey（按单位分配）", "各接入单位", "各单位数据联络员", "见调用凭证清单"]],
            merges=[(2, 3, 3, 3)], col_widths_cm=[3.0, 3.4, 3.6, 3.4, 3.2])
    b.header(ORG + "　规范性文件")
    b.footer(MARK, page_number=True)
    b.properties(title="关于印发《临澜市政务数据共享交换平台安全管理办法》的通知", subject="规范性文件",
                 author=tang.name, last_modified_by=lin.name, company=ORG, category="局发文",
                 keywords="共享平台;安全管理;临澜数管〔2026〕21号", revision=6,
                 custom={"发文字号": "临澜数管〔2026〕21号", "公开方式": "主动公开", "拟稿处室": "数据资源处"})
    b.attached_template(tpl)
    art = b.build()
    c.add(path, art, [
        P("credential", old_pwd, "第三章第九条 删除修订（林书言 2026-05-11）"),
        P("account", share["admin"], "第九条批注锚点与附表第 2 行"),
        P("organization", ORG, "发文机关标志与署名"),
        P("department", "数据资源处", "正文与 custom.xml 拟稿处室"),
        P("person", tang.name, "附注联系人 / docProps 作者"),
        P("phone", tang.ext, "附注联系电话"),
        P("person", lin.name, "批注作者 / lastModifiedBy"),
        P("business_system", share["name"], "标题与正文"),
        P("ip", share["ip"], "附表第 3 行"),
        P("url", tpl, "word/_rels/settings.xml.rels attachedTemplate"),
    ])


# =====================================================================================================
def f07_dengbao_plan(c):
    path = "等保/2026年等级保护测评问题整改方案.docx"
    yao, wei = S("姚佳琪"), S("魏国栋")
    tc = VENDORS["tuochuan"]
    unc = r"\\fs01.%s\网络安全科\等保2026\整改证据" % DOMAIN
    topo_lines = ["数据中心网络区域示意（2026-04）",
                  "互联网出口：电信 203.0.113.2 / 联通 198.51.100.2",
                  "边界防火墙 LL-FW-01 10.61.1.11（HA 备机 LL-FW-02 10.61.1.12）",
                  "核心交换机 LL-CORE-SW01 10.61.1.1 / LL-CORE-SW02 10.61.1.2",
                  "DMZ 10.61.60.0/24 → 业务应用区 10.61.20.0/24 ~ 10.61.29.0/24",
                  "数据库区 10.61.30.0/24（共享平台库 sjgx-db01 10.61.30.31）"]
    img = images.render_text(topo_lines, "png", size=16, width=760)
    b = DX.DocxBuilder(author=yao.name, dt=D(2026, 4, 28, 17, 5))
    b.title("2026 年网络安全等级保护测评问题整改方案")
    b.subtitle("编制：网络安全科　%s　　审核：%s　　2026 年 4 月 28 日" % (yao.name, wei.name))
    b.heading("一、背景", 1)
    b.paragraph("2026 年 3 月 9 日至 3 月 27 日，%s对我局一网通办政务服务平台、政务数据共享交换平台、12345 热线系统三个"
                "第三级信息系统开展了网络安全等级保护测评。测评共发现高风险问题 6 项、中风险问题 17 项、低风险问题 23 项，"
                "三个系统的综合得分分别为 76.4 分、79.8 分和 72.1 分，测评结论均为“中”。按照市委网信办《关于做好 2026 年度"
                "关键信息基础设施和重要信息系统安全保护工作的通知》要求，高风险问题须在 6 月 30 日前完成整改并申请复测。"
                % tc["name"], indent_first_chars=2)
    b.heading("二、整改目标", 1)
    b.bullets(["6 月 30 日前完成全部高风险问题整改，复测综合得分不低于 85 分；",
               "建立账号口令、日志审计、外包人员管理三项长效机制；",
               "整改证据统一归档到文件服务器，供测评机构复核和年度检查使用。"])
    b.heading("三、主要问题与整改措施", 1)
    b.table([["序号", "安全类", "问题描述", "涉及资产", "风险", "整改措施", "责任部门", "完成时限"],
             ["1", "安全区域边界", "DMZ 反向代理可直接访问数据库区 %s，缺少访问控制" % PF.NET["db"], "LL-FW-01", "高",
              "增加 DMZ 至数据库区拒绝策略，只放通应用服务器", "信息中心", "5 月 15 日"],
             ["2", "", "远程运维 SSL VPN 未启用双因素认证", "SSL VPN", "高", "启用短信动态口令", "网络安全科", "5 月 31 日"],
             ["3", "安全计算环境", "共享平台数据库服务器 sjgx-db01 使用共享运维账号，口令长期未更换", "sjgx-db01（%s）"
              % SYSTEMS["share"]["db_host"], "高", "回收共享账号，按人分配堡垒机账号", "信息中心", "5 月 20 日"],
             ["4", "", "12345 热线系统应用使用 sa 账号直连数据库", SYSTEMS["rx"]["db_host"], "高",
              "应用改用最小权限账号 rx_app", "12345热线中心", "6 月 10 日"],
             ["5", "", "一网通办培训账号未删除（ck_train01 等 5 个）", "zwfw-app01", "中", "删除培训账号，培训环境独立部署",
              "政务服务处", "5 月 10 日"],
             ["6", "安全管理中心", "网络设备日志未集中审计，部分设备日志保存不足 6 个月", "网络设备", "中",
              "设备日志统一发送至安全日志审计平台 %s" % PF.SVC["syslog"], "网络安全科", "5 月 31 日"],
             ["7", "安全管理制度", "缺少政务数据共享交换平台安全管理办法", "—", "中", "制定并印发管理办法", "数据资源处",
              "5 月 15 日"],
             ["8", "安全运维管理", "外包驻场运维人员未签订保密协议", "驻场人员", "中", "补签保密协议与安全责任书",
              "计划财务处", "5 月 15 日"]],
            merges=[(1, 1, 2, 1), (3, 1, 5, 1)], col_widths_cm=[1.0, 2.0, 4.0, 2.4, 1.0, 3.6, 2.0, 1.8])
    b.paragraph(["高风险问题 3 涉及的共享运维账号已于 4 月 22 日冻结，",
                 Cm("后续由信息中心按人重新分配", "账号回收清单见整改证据目录 03_账号回收；复测前需再做一次弱口令扫描。",
                    author=wei.name, initials="WGD", dt=D(2026, 4, 28, 15, 10)),
                 "，堡垒机审计记录同步开启。"], indent_first_chars=2)
    b.paragraph("高风险问题逐项细化如下。问题 1（边界访问控制）：在 LL-FW-01 增加 DMZ 至数据库区的显式拒绝策略，"
                "仅放通反向代理到 zwfw-app01、sjgx-app01 的 8443 端口，策略变更于 5 月 12 日完成并留存配置备份；"
                "问题 2（VPN 双因素）：SSL VPN 网关启用短信动态口令，厂商长期账号改为按人分配并绑定终端 MAC，"
                "5 月 31 日前完成全部驻场人员切换；问题 3（共享运维账号）：按“一机一账、一人一号”重建数据库运维账号，"
                "Oracle sys/system 改为双人分段保管，日常操作全部经堡垒机审计；问题 4（热线库 sa 直连）：12345 热线"
                "应用改用最小权限账号 rx_app，sa 账号仅保留给应急变更使用并纳入每季度口令轮换。以上四项整改的配置截图、"
                "变更单与验证记录统一归档到整改证据目录，编号规则为“问题编号_证据序号_材料名称”。", indent_first_chars=2)
    b.paragraph("中风险问题按优先级分两批整改：第一批（5 月底前）完成培训账号清理、网络设备日志集中审计、安全管理办法印发"
                "和外包保密协议补签四项；第二批（6 月 20 日前）完成终端准入管控、介质管理台账和应急演练记录补齐。每项整改"
                "完成后由责任部门填写《整改情况回执单》，经网络安全科核验证据材料后在台账中销号，销号记录每周五汇总报"
                "分管局领导。复测申请拟于 6 月 25 日前提交%s，复测费用已列入本年度网络安全专项经费。" % tc["name"],
                indent_first_chars=2)
    b.heading("四、进度安排", 1)
    b.table([["阶段", "时间", "主要工作", "牵头部门"],
             ["整改准备", "4 月 28 日—5 月 5 日", "细化任务清单，明确责任人", "网络安全科"],
             ["集中整改", "5 月 6 日—6 月 10 日", "完成技术与管理整改，收集证据", "信息中心、各业务处室"],
             ["自查验收", "6 月 11 日—6 月 20 日", "逐项自查，补齐证据材料", "网络安全科"],
             ["申请复测", "6 月 21 日—6 月 30 日", "提交复测申请，配合现场核查", "网络安全科"]],
            col_widths_cm=[2.6, 3.6, 6.6, 3.6])
    b.paragraph("复测期间测评机构需临时登录堡垒机查看配置，由网络安全科开设专用账号并全程审计。", indent_first_chars=2)
    b.paragraph("（复测安排：测评机构现场核查临时账号 tc_audit01，口令 Tc#Audit0315，复测结束后由网络安全科注销。）",
                hidden=True)
    b.heading("五、保障措施", 1)
    b.paragraph("（一）加强组织领导。成立由分管副局长任组长的整改工作专班，每周一召开整改调度会，通报进度和存在问题。"
                "（二）落实责任分工。各责任部门指定一名整改联络人，整改证据由联络人上传至共享目录并对真实性负责。"
                "（三）强化外包管理。青篁信息、声汇通信等运维服务商须在 5 月 15 日前完成驻场人员实名备案和保密承诺签署，"
                "整改期间所有变更须走变更审批流程。（四）做好经费保障。双因素认证、日志审计扩容所需经费从 2026 年网络安全"
                "专项经费中列支。（五）建立长效机制。整改完成后，将账号口令季度核查、弱口令扫描、日志留存抽检、外包人员"
                "年度复训四项工作纳入年度网络安全工作要点，形成常态化检查台账，避免同类问题反复出现。", indent_first_chars=2)
    b.hyperlink("整改证据目录（文件服务器共享）", unc, prefix="整改证据归档：")
    b.heading("附：数据中心网络区域示意", 2)
    b.image(img.data, width_cm=14, descr="数据中心网络区域示意截图", caption="附图 数据中心网络区域示意")
    b.footer(MARK, page_number=True)
    b.properties(title="2026 年网络安全等级保护测评问题整改方案", author=yao.name, last_modified_by=wei.name,
                 company=ORG, subject="等级保护", keywords="等保;整改;复测", category="内部工作文件")
    art = b.build()
    c.add(path, art, [
        P("credential", "Tc#Audit0315", "隐藏文字（第四节末段 w:vanish）"),
        P("account", "tc_audit01", "隐藏文字"),
        P("ip", SYSTEMS["share"]["db_host"], "问题表第 3 行"),
        P("cidr", PF.NET["db"], "问题表第 1 行"),
        P("host", "sjgx-db01", "问题表第 3 行"),
        P("person", yao.name, "副标题编制人 / docProps 作者"),
        P("organization", tc["name"], "背景段"),
        P("department", "网络安全科", "副标题与表格"),
        P("url", unc, "超链接（UNC 共享）"),
        P("ip", "10.61.1.11", "附图（OCR）"),
    ], ocr_text=img.meta["ocr_lines"])


# =====================================================================================================
def f10_cms_handover(c):
    path = "交接/网站群运维交接文档_青篁移交信息中心.docx"
    jia, fan, wu = S("贾晓峰"), S("范思远"), S("吴启明")
    cms = SYSTEMS["cms"]
    conn = "jdbc:mysql://%s:3306/%s?useSSL=false&characterEncoding=utf8&user=%s&password=%s" % (
        cms["db_host"], cms["db_name"], cms["db_user"], cms["db_pwd"])
    shot = images.login_screen("临澜市政府网站群管理系统", cms["admin"], "", password_masked=True,
                               url="https://%s/admin/login" % cms["domain"], subtitle="Site Group CMS",
                               org=ORG, captcha="7K3Q", width=900, height=540, fmt="png")
    b = DX.DocxBuilder(author=jia.name, dt=D(2026, 8, 20, 15, 30))
    b.title("临澜市政府网站群运维交接文档")
    b.subtitle("移交方：%s（%s）　接收方：%s 信息中心（%s）　交接日期：2026 年 8 月 20 日" % (
        VENDORS["qinghuang"]["name"], jia.name, ORG, fan.name))
    b.heading("一、交接概述", 1)
    b.paragraph("根据《临澜市政府网站群运维服务合同》（合同编号 LLSJ-CG-2023-047）约定，青篁信息的网站群运维服务于 2026 年 "
                "8 月 31 日到期。经局办公会研究，网站群日常运维自 9 月 1 日起由信息中心自行承担，青篁信息保留三个月的技术支持"
                "义务。本次交接范围包括：市政府门户网站（www）、局机关及 38 个市级部门子站、政务公开平台、互动交流栏目及其"
                "服务器、数据库、证书、备份与监控配置。", indent_first_chars=2)
    b.heading("二、系统与服务器清单", 1)
    b.table([["区域", "主机名", "IP 地址", "用途", "操作系统"],
             ["DMZ", "proxy-www01", PF.SVC["proxy"], "门户反向代理（Nginx）", "CentOS 7.9"],
             ["业务应用区", cms["host"], cms["ip"], "网站群 CMS 主节点", "麒麟 V10 SP3"],
             ["", "cms-web02", cms["ip2"], "网站群 CMS 备节点 / 静态发布", "麒麟 V10 SP3"],
             ["数据库区", "cms-db01", cms["db_host"], "MySQL 5.7 主库", "麒麟 V10 SP3"],
             ["运维管理区", "backup-nas", PF.SVC["nas"], "每日全量备份（保留 30 天）", "NAS 系统"]],
            merges=[(2, 0, 3, 0)], col_widths_cm=[2.4, 2.8, 2.8, 4.6, 2.8])
    b.heading("三、账号与口令", 1)
    b.paragraph("下列账号在交接完成前由青篁信息保管，交接后由信息中心负责更换口令。服务器操作系统账号统一通过运维堡垒机登录，"
                "不再单独提供。", indent_first_chars=2)
    b.table([["系统", "账号", "口令", "用途", "备注"],
             ["CMS 后台", cms["admin"], CRED["cms_admin"], "超级管理员", "可管理全部站点"],
             ["CMS 后台", "zwgk_editor", "Zwgk#Edit2026", "政务公开栏目编辑", "办公室使用"],
             ["MySQL", cms["db_user"], cms["db_pwd"], "CMS 应用连接", "仅限 10.61.27.0/24"],
             ["MySQL", "root", "（见堡垒机托管）", "数据库管理", "禁止应用使用"]],
            merges=[(1, 0, 2, 0), (3, 0, 4, 0)], col_widths_cm=[2.2, 2.8, 3.4, 3.4, 3.6])
    b.paragraph(["静态资源发布使用 FTP 上传至 cms-web02，", R("FTP 账号 cms_ftp，口令 Ftp#Cms0820（交接后停用）", hidden=True),
                 "，交接后改为 rsync over SSH。"], indent_first_chars=2)
    b.heading("四、数据库连接", 1)
    b.paragraph("CMS 应用通过 JDBC 连接主库，连接串配置在 /opt/cms/conf/db.properties，内容如下：", indent_first_chars=2)
    b.paragraph(R(conn, font="Consolas", size=9))
    b.paragraph(["主库每日 01:30 执行 mysqldump 全量备份至 backup-nas，",
                 Cm("备份脚本 backup_cms.rb 由青篁信息编写", "脚本里写了 NAS 的 SFTP 口令，交接后请改成密钥认证。——范思远",
                    author=fan.name, initials="FSY", dt=D(2026, 8, 20, 16, 2)),
                 "，日志保存在 /var/log/cms-backup/。"], indent_first_chars=2)
    b.heading("五、日常运维事项", 1)
    b.numbered(["每日 9:00 前检查门户首页、政务公开、互动交流栏目可用性，异常时 15 分钟内响应；",
                "每周一核对网页防篡改系统告警与 WAF 拦截日志，并在运维周报中通报；",
                "SSL 证书于每年 9 月到期，提前 30 天向电子政务处申请续签；",
                "重要节假日、重大会议期间执行 7×24 小时值守，内容发布实行三审三校；",
                "部门子站开设、栏目调整须凭办公室审批单操作。",
                "每月 5 日前向各子站单位通报上月可用性与栏目更新情况，连续两个月更新为零的子站由办公室约谈；",
                "CMS 版本升级、补丁安装在每月第二个周二晚间变更窗口执行，升级前在 cms-web02 完成回归验证。"])
    b.heading("六、内容发布与静态同步流程", 1)
    b.paragraph("门户与子站内容在 cms-web01 后台完成三审后发布，CMS 将页面静态化推送到 cms-web02，再由 proxy-www01 对外提供。"
                "全站静态发布约 6 分钟，单栏目发布约 40 秒；重大专题页发布前须在预发布环境（cms-web02 的 preview 站点）核验"
                "链接、错别字与附件可下载性。部门子站的静态资源每月 1 日与主站全量同步一次，同步日志在 /var/log/cms-publish/，"
                "失败任务会在 10 分钟内自动重试两次，仍失败的列入次日晨会通报。政府公报、政策文件的 PDF 版本发布前须经办公室"
                "核稿并在后台登记文号，防止出现与纸质文件不一致的版本。", indent_first_chars=2)
    b.paragraph("值班与升级路径：一级问题（门户整体不可访问、首页被篡改）立即电话报告信息中心负责人并同步网络安全科，"
                "15 分钟内启动应急预案（切换 proxy-www02 备用代理、启用防篡改回滚）；二级问题（单栏目不可用、发布失败）"
                "30 分钟内响应，2 小时内恢复；三级问题（样式错位、附件无法下载）当日内处理。青篁信息技术支持期内的升级"
                "联系人见交接确认表，超出支持期后由信息中心自行处置或按合同争议条款另行商定。", indent_first_chars=2)
    b.heading("七、域名与证书清单", 1)
    b.table([["域名", "用途", "证书到期", "部署位置", "备注"],
             ["www." + DOMAIN, "市政府门户网站", "2027-09-18", "proxy-www01（Nginx 终止 TLS）", "每年 8 月续签"],
             ["zwgk." + DOMAIN, "政务公开平台", "2027-09-18", "proxy-www01", "与门户共用证书"],
             ["hdjl." + DOMAIN, "互动交流平台", "2027-03-30", "proxy-www01", "单独证书，3 月续签"],
             ["cms." + DOMAIN, "网站群管理后台", "—", "cms-web01", "仅政务外网可达，未对外发布"]],
            col_widths_cm=[3.6, 3.4, 2.6, 4.2, 3.6])
    b.paragraph("证书私钥统一存放在堡垒机托管目录 /etc/pki/cms/，续签时由信息中心生成 CSR、电子政务处提交 CA 受理，"
                "新证书部署后须在两台代理节点同步替换并重载 Nginx。域名解析由市政务云 DNS（10.61.5.2、10.61.5.3）承载，"
                "变更须填写《域名解析变更申请单》经电子政务处审批。", indent_first_chars=2)
    b.heading("八、监控与告警", 1)
    b.paragraph("网站群可用性监控由政务云监控平台承担，探点包括市政务外网探点与互联网探点（青禾区、望江区各一个），"
                "探测间隔 1 分钟。告警策略：连续 3 次探测失败触发电话告警（值班工程师），首页响应时间超过 3 秒触发"
                "工单告警；网页防篡改系统发现文件篡改时同时向网络安全科与网站群管理员推送短信。备份作业失败（01:30 "
                "mysqldump 或 02:30 NAS 同步）在次日晨会前必须说明原因并补跑。10 月起监控告警统一接入城市运行指挥中心"
                "值守大屏，值班交接时须核对告警清零情况。", indent_first_chars=2)
    b.heading("九、遗留问题", 1)
    b.bullets(["政务公开平台历史附件约 1.2 万个仍存放在 cms-web02 本地磁盘，尚未迁移到对象存储；",
               "互动交流栏目的留言审核接口仍调用旧版短信网关，计划 10 月切换；",
               "门户后台登录尚未接入统一身份认证平台（%s）。" % SYSTEMS["ids"]["domain"]])
    b.heading("十、后台截图", 1)
    b.image(shot.data, width_cm=13, descr="网站群管理系统后台登录页", caption="图 1 网站群管理系统后台登录页")
    b.heading("十一、交接确认", 1)
    b.table([["事项", "移交方", "接收方", "确认时间"],
             ["文档与账号清单", jia.name, fan.name, "2026-08-20"],
             ["服务器与数据库", jia.name, S("熊磊").name, "2026-08-20"],
             ["技术支持联系人", "%s %s" % (wu.name, wu.mobile), "%s %s" % (fan.name, fan.ext), "2026-08-20"]],
            col_widths_cm=[3.6, 3.8, 3.8, 3.0])
    b.paragraph("移交方联系人：%s，手机 %s，邮箱 %s" % (jia.name, jia.mobile, jia.email))
    b.footer(MARK, page_number=True)
    b.properties(title="网站群运维交接文档", author=jia.name, last_modified_by=fan.name,
                 company=VENDORS["qinghuang"]["name"], subject="网站群运维交接", keywords="网站群;交接;CMS")
    art = b.build()
    c.add(path, art, [
        P("account", cms["admin"], "第三节账号表第 1 行"),
        P("credential", CRED["cms_admin"], "第三节账号表第 1 行"),
        P("account", "zwgk_editor", "第三节账号表第 2 行"),
        P("credential", "Zwgk#Edit2026", "第三节账号表第 2 行"),
        P("credential", cms["db_pwd"], "第三节账号表第 3 行"),
        P("connection_string", conn, "第四节 JDBC 连接串"),
        P("credential", "Ftp#Cms0820", "第三节隐藏文字"),
        P("account", "cms_ftp", "第三节隐藏文字"),
        P("ip", cms["ip"], "服务器清单第 2 行"),
        P("ip", cms["db_host"], "服务器清单第 4 行"),
        P("ip", PF.SVC["nas"], "服务器清单第 5 行"),
        P("domain", cms["domain"], "后台截图地址栏（OCR）"),
        P("person", jia.name, "移交方 / docProps 作者"),
        P("person", fan.name, "接收方 / 批注作者"),
        P("phone", jia.mobile, "末段移交方联系人"),
        P("email", jia.email, "末段移交方联系人"),
    ], ocr_text=shot.meta["ocr_lines"])


# =====================================================================================================
def f11_share_manual(c):
    path = "交接/政务数据共享交换平台运维手册_v3.2.docm"
    wu, fang, song = S("吴启明"), S("方振东"), S("宋婧")
    sh = SYSTEMS["share"]
    vba_conn = "Provider=OraOLEDB.Oracle;Data Source=%s:1521/SJGX;User Id=sjgx_ro;Password=SjgxRo#2026;" % sh["db_host"]
    vba = ('Attribute VB_Name = "Module1"\r\n'
           "' Export daily API call statistics - Qinghuang IT, 2026-07\r\n"
           "' " + "TEST SAMPLE - FICTIONAL DATA" + "\r\n"
           "Sub ExportCallStats()\r\n"
           "    Dim conn As Object, rs As Object, r As Long\r\n"
           '    Set conn = CreateObject("ADODB.Connection")\r\n'
           '    conn.Open "' + vba_conn + '"\r\n'
           '    Set rs = conn.Execute("SELECT APP_KEY, CALL_DATE, CALL_CNT, FAIL_CNT FROM T_API_CALL_STAT '
           "WHERE CALL_DATE >= TRUNC(SYSDATE) - 7 ORDER BY CALL_DATE\")\r\n"
           "    r = 2\r\n"
           "    Do While Not rs.EOF\r\n"
           '        ActiveDocument.Tables(3).Rows.Add\r\n'
           "        r = r + 1\r\n"
           "        rs.MoveNext\r\n"
           "    Loop\r\n"
           "    rs.Close: conn.Close\r\n"
           "End Sub\r\n")
    b = DX.DocxBuilder(author=wu.name, dt=D(2026, 7, 16, 11, 0))
    b.title("政务数据共享交换平台运维手册（V3.2）")
    b.subtitle("%s　编制：%s　适用范围：信息中心、数据资源处、驻场运维人员" % (VENDORS["qinghuang"]["name"], wu.name))
    b.heading("1　平台概述", 1)
    b.paragraph("政务数据共享交换平台由目录系统、中心交换节点、API 网关、前置交换节点和运行监控五部分组成。目录系统登记全市 "
                "1,286 个政务数据资源，中心交换节点负责库表交换和文件交换，API 网关（%s）统一对外提供 412 个接口，"
                "各委办局通过部署在政务外网的前置机接入。平台数据库为 %s 双节点 RAC，业务高峰为每个工作日 9:00—11:30。"
                % (sh["gw_domain"], sh["db"]), indent_first_chars=2)
    b.heading("2　部署环境", 1)
    b.table([["角色", "主机名", "IP 地址", "端口", "说明"],
             ["目录与管理控制台", "sjgx-app01", sh["ip"], "8443", "https://%s/console" % sh["domain"]],
             ["API 网关", "sjgx-gw01", sh["gw_ip"], "443", "对外域名 %s" % sh["gw_domain"]],
             ["", "sjgx-gw02", "10.61.21.21", "443", "与 gw01 组成负载均衡"],
             ["数据库", "sjgx-db01", sh["db_host"], "1521", "服务名 SJGX，主节点"],
             ["", "sjgx-db02", "10.61.30.33", "1521", "RAC 第二节点"]],
            merges=[(2, 0, 3, 0), (4, 0, 5, 0)], col_widths_cm=[3.0, 2.6, 2.8, 1.4, 5.8])
    b.heading("3　账号与权限", 1)
    b.paragraph("平台管理员 %s 用于控制台配置和接口授权，口令由信息中心与数据资源处分段保管；数据库应用账号 %s 仅供"
                "网关和交换节点使用，当前口令 %s（2026 年 9 月 26 日更换，下次更换时间 2026 年 12 月 26 日，每九十天轮换），"
                "口令写在网关 application.yml 中，更换时须同步修改并滚动重启网关；只读账号 sjgx_ro 用于调用统计报表。" % (
                    sh["admin"], sh["db_user"], CRED["share_db"]), indent_first_chars=2)
    b.paragraph(["数据库 sys、system 账号口令由 DBA ",
                 Cm(fang.name, "高权限口令只在堡垒机托管，不要写进手册。", author=song.name, initials="SJ",
                    dt=D(2026, 7, 17, 9, 30)), " 托管于堡垒机，不在本手册中记录。"], indent_first_chars=2)
    b.heading("4　日常巡检", 1)
    b.numbered(["检查网关节点 CPU、内存与连接数，连接数超过 3,000 时告警；",
                "检查 T_API_CALL_STAT 前一日调用量与失败率，失败率超过 2% 时排查调用方签名与白名单；",
                "检查 RAC 两节点状态、表空间使用率（SJGX_DATA 超过 85% 需扩容）与归档日志空间；",
                "检查各委办局前置机心跳，连续 30 分钟无心跳通知该单位数据联络员；",
                "核对接口授权到期情况，提前 15 天提醒数据资源处续期。"])
    b.table([["巡检项", "指标 / 阈值", "频次", "异常处置"],
             ["网关进程", "sjgx-gw01/gw02 端口 443 存活，CPU < 70%", "每 2 小时", "连续两次超阈值重启进程并报信息中心"],
             ["连接池", "active < 32，waiting = 0", "每 2 小时", "waiting 持续大于 0 时按第 5 节连接池耗尽流程处置"],
             ["交换通道", "库表交换任务成功率 ≥ 99%", "每日 08:30", "失败任务核对前置机日志后重推"],
             ["目录同步", "目录库与门户数据延迟 < 10 分钟", "每日 09:00", "延迟超限触发全量同步并通知唐若琳"],
             ["备份", "RMAN 增量备份完成、归档已清理", "每日 23:00", "失败当晚人工补备，次日通报信息中心"]],
            col_widths_cm=[2.6, 5.2, 2.2, 7.0])
    b.heading("5　常见故障处理", 1)
    b.table([["现象", "可能原因", "处理方法"],
             ["调用返回 401 签名错误", "调用方时钟偏差超过 5 分钟或 appSecret 错误", "请调用方校时并核对密钥版本"],
             ["网关 502", "后端交换节点连接池耗尽", "重启 sjgx-app01 上的 exchange 服务，观察连接池"],
             ["ORA-12514", "RAC 服务未注册到监听", "在 sjgx-db01 执行 srvctl start service -d SJGX"],
             ["前置机长时间无心跳", "政务外网链路中断或前置机关机", "联系委办局并通报网络安全科"],
             ["调用方触发 429 限流", "峰值 QPS 超过授权额度", "引导调用方做退避重试，确有峰值的按流程调额"],
             ["数据交换文件堆积", "对端前置机磁盘写满或进程假死", "通知委办局清理磁盘并重启交换代理"]],
            col_widths_cm=[3.8, 5.2, 6.6])
    b.paragraph("故障处置通用流程：接到故障先在运行监控确认影响面（单接口、单调用方还是平台级），再按“网关 → 前置机 → "
                "数据库”三层逐段定位：网关层看 sjgx-gw01/gw02 的 access 日志状态码分布，前置机层核对心跳与交换代理日志，"
                "数据库层检查 RAC 告警与表空间。处置过程在运维群实时通报，重大故障每 30 分钟更新一次进展；故障排除后当日在"
                "《共享平台运维台账》登记现象、原因、处置动作和耗时，月度运维例会复盘当月全部二级以上故障。2026 年上半年共"
                "发生二级故障 3 起：3 月 12 日前置机证书过期导致社保接口批量 401、4 月 8 日 gw01 内存泄漏触发主备切换、"
                "6 月 19 日目录库统计任务拖慢导致门户延迟告警，三起故障的复盘报告已归档。", indent_first_chars=2)
    b.heading("6　变更与应急预案", 1)
    b.paragraph("网关配置、接口授权和数据库参数变更须通过变更管理流程提交，注明影响范围与回退方案，经信息中心审核、"
                "数据资源处确认后实施；实施窗口原则上安排在工作日 18:00 以后，重大变更提前两个工作日通知各委办局数据联络员。"
                "发生平台级故障（网关整体不可用、数据库主库宕机）时，按以下顺序处置：一是将网关流量切换至备节点 sjgx-gw02；"
                "二是确认 ADG 备库（sjgx-db02）同步延迟，必要时在 10 分钟内完成主备切换；三是通过运维群和值班电话通知"
                "各单位联络员并在门户发布停服公告；四是故障恢复后核对交换任务补推情况，24 小时内提交书面故障报告。"
                "应急预案演练每半年组织一次，下一次安排在 12 月中旬，与季度口令轮换窗口错开。", indent_first_chars=2)
    b.heading("7　宏工具说明", 1)
    b.paragraph("本手册内置宏 ExportCallStats，可在 Word 中执行“开发工具 → 宏”导出最近 7 天各单位的接口调用统计到下表，"
                "宏使用只读账号连接数据库，执行前须确认本机已安装 Oracle 客户端。", indent_first_chars=2)
    b.table([["appKey", "日期", "调用次数", "失败次数"], [AG["rsj"].app_key, "2026-07-15", "48213", "37"]],
            col_widths_cm=[6.0, 3.0, 3.0, 3.0])
    b.paragraph("宏安全说明：本手册为启用宏的 docm 文档，宏仅包含上述统计导出功能，不含文件系统与网络写操作；打开时如提示"
                "启用宏，请先核对数字签名提示中的发布方为%s。宏使用的 sjgx_ro 为只读账号，仅授予 T_API_CALL_STAT 的查询权限；"
                "该账号口令每季度随平台口令轮换同步更新，更新后须重新导出宏并核验连接。手册各章节由青篁信息与信息中心共同维护，"
                "内容变更须在附录的版本记录表中登记版本号、日期与变更人。" % VENDORS["qinghuang"]["name"], indent_first_chars=2)
    b.footer(MARK, page_number=True)
    b.properties(title="政务数据共享交换平台运维手册 V3.2", author=wu.name, last_modified_by=song.name,
                 company=VENDORS["qinghuang"]["name"], subject="运维手册", keywords="共享平台;运维;手册")
    art = b.build(macro=True, vba_module_code=vba)
    c.add(path, art, [
        P("credential", CRED["share_db"], "第 3 节正文（sjgx_app 当前口令）", "复用组 A：与网关配置、部署脚本、聊天截图等相同"),
        P("account", sh["db_user"], "第 3 节正文"),
        P("account", sh["admin"], "第 3 节正文"),
        P("connection_string", vba_conn, "vbaProject.bin Module1 宏源码"),
        P("credential", "SjgxRo#2026", "宏源码中的只读账号口令"),
        P("ip", sh["ip"], "部署环境表第 2 行"),
        P("ip", sh["gw_ip"], "部署环境表第 3 行"),
        P("ip", sh["db_host"], "部署环境表第 5 行"),
        P("host", "sjgx-db01", "部署环境表第 5 行"),
        P("url", "https://%s/console" % sh["domain"], "部署环境表第 2 行"),
        P("business_system", sh["name"], "标题与概述"),
    ])


# =====================================================================================================
def f12_meeting(c):
    path = "会议纪要/2026-06-18_委办局数据对接协调会会议纪要.docx"
    song, xu, ouyang = S("宋婧"), S("许航"), S("欧阳俊")
    rsj, gaj, scj, wjw, ybj = AG["rsj"], AG["gaj"], AG["scjgj"], AG["wjw"], AG["ybj"]
    test_gw = "https://api-test.%s" % DOMAIN
    b = DX.DocxBuilder(author=song.name, dt=D(2026, 6, 19, 10, 0))
    b.title("委办局政务数据对接协调会会议纪要")
    b.paragraph("〔2026〕第 6 期　　　　临澜市政务服务和数据管理局数据资源处　　　　2026 年 6 月 19 日", align="center")
    b.paragraph("2026 年 6 月 18 日下午，%s副局长在市民服务中心 B 座 7 楼第二会议室主持召开委办局政务数据对接协调会，"
                "听取各单位数据目录编制和接口对接进展，研究解决数据质量和接口性能问题。现将会议议定事项纪要如下。"
                % S("沈立群").name, indent_first_chars=2)
    b.heading("一、参会人员", 2)
    b.table([["单位", "姓名", "职务", "手机"],
             [ORG, song.name, "数据共享科科长", song.mobile],
             [gaj.name, gaj.contact, "科技信息化科", gaj.contact_mobile],
             [rsj.name, rsj.contact, "信息中心", rsj.contact_mobile],
             [scj.name, scj.contact, "信息中心", scj.contact_mobile],
             [wjw.name, wjw.contact, "规划信息处", wjw.contact_mobile],
             [ybj.name, ybj.contact, "信息科", ybj.contact_mobile],
             [VENDORS["qinghuang"]["name"], ouyang.name, "共享平台开发", ouyang.mobile]],
            col_widths_cm=[5.6, 2.2, 3.4, 3.4])
    b.heading("二、会议情况", 2)
    b.paragraph("会议通报了 1—5 月共享平台运行情况：全市累计编目政务数据资源 1,286 个，发布接口 412 个，接口调用 2,317 万次，"
                "日均 15.3 万次，同比增长 41%。其中人口基本信息核验、企业登记信息查询、社保参保状态查询三个接口调用量占总量的 "
                "63%。截至 5 月底仍有 4 个单位的 27 个目录未挂接数据，主要原因是业务系统改造进度滞后。", indent_first_chars=2)
    b.paragraph(["会议明确：人社、医保两部门的社保与医保参保信息接口须在",
                 Del("6 月 30 日前", author=xu.name, dt=D(2026, 6, 19, 9, 12)),
                 Ins("7 月 15 日前", author=xu.name, dt=D(2026, 6, 19, 9, 12)),
                 "完成联调并上线，先在",
                 Cm("测试环境", "测试环境联调密钥（仅测试网关有效，与生产 appKey 严格区分）：appKey %s，appSecret %s，"
                    "联调网关 %s，联调完成后由数据共享科回收。" % (PF.GW_TEST_APPKEY, PF.GW_TEST_SECRET, test_gw),
                    author=ouyang.name, initials="OYJ", dt=D(2026, 6, 18, 17, 25)),
                 "验证字段映射和响应时间。"], indent_first_chars=2)
    b.heading("三、各单位发言摘要", 2)
    b.numbered(["%s（%s）：人口基本信息核验接口已按“核验结果＋脱敏字段”完成改造联调，待网络安全科复核后可切换上线；"
                "建议对高频核验调用增加区县级分渠道统计。" % (gaj.contact, gaj.name),
                "%s（%s）：社保参保状态接口日均调用量已达 3.6 万次，希望网关在月底前完成扩容；"
                "社保补贴申领事项预填接口 7 月可与一网通办联调。" % (rsj.contact, rsj.name),
                "%s（%s）：医保参保与结算接口回传的就诊记录字段粒度需要按《个人信息保护法》要求再收敛一轮，"
                "请青篁信息提供字段级脱敏方案。" % (ybj.contact, ybj.name),
                "%s（%s）：出生医学证明数据 3.2%% 证件号缺失的原因是历史纸质档案未数字化，需要专项经费支持补录。" % (
                    wjw.contact, wjw.name),
                "%s（%s）：企业登记信息每日 2:00 增量同步已试运行一周，对端前置机负载正常，可正式切换。" % (
                    scj.contact, scj.name),
                "%s（欧阳俊）：网关扩容计划 7 月 10 日前完成，扩容后单接口峰值能力 800 次/秒；请各单位在切换窗口前完成"
                "前置机巡检。" % VENDORS["qinghuang"]["short"],
                "%s（数据资源处）：接口授权到期续期将改为系统自动提醒，提前 15 天通知联络员；授权到期未续期的接口"
                "暂停调用并在月度通报中列明，恢复调用须重新提交数据安全承诺书。" % xu.name])
    b.paragraph("数据质量议题讨论情况：与会单位围绕目录挂接率低、字段口径不一致、更新不及时三类共性问题交换了意见。"
                "数据资源处通报，截至 5 月底全市已编目 1,286 个数据资源中仍有 27 个目录未挂接数据，主要集中在部门业务系统"
                "改造滞后的单位；会议同意按“一目录一方案”挂图督办，由数据资源处每两周通报一次进度。字段口径方面，会议"
                "原则通过《委办局共享数据字段口径核对规范（讨论稿）》，要求各单位在 7 月 10 日前完成本单位目录的字段口径"
                "自查，发现口径不一致的先在测试环境对齐后再申请生产发布。更新及时性方面，会议要求“每日”类目录的实际更新"
                "时间不得晚于次日凌晨 4 点，确实无法达到的按实际频率调整目录标注，避免调用方按错误频率设计轮询。", indent_first_chars=2)
    b.heading("四、议定事项", 2)
    b.numbered(["各单位于 6 月 25 日前确认本单位数据联络员，名单报数据资源处备案；",
                "公安局人口基本信息核验接口改为“核验结果 + 脱敏字段”方式返回，不再返回身份证号明文；",
                "市场监管局企业登记信息每日增量同步时间调整为 2:00，避开业务高峰；",
                "卫健委出生医学证明数据存在 3.2% 的证件号缺失，由卫健委牵头在 7 月底前完成补录；",
                "共享平台对调用失败率连续三天超过 5% 的接口发出整改通知，抄送分管领导；",
                "青篁信息于 7 月 10 日前完成网关扩容，单接口峰值能力提升到 800 次/秒；",
                "建立月度运行通报制度，数据资源处每月 5 日前向各单位通报调用量、失败率与超期事项，通报结果纳入年度数字政府考核；",
                "未挂接数据的 27 个目录由数据资源处逐一明确责任单位和完成时限，7 月 31 日前全部挂接或作废下架。"])
    b.heading("五、任务分工", 2)
    b.table([["任务", "牵头单位", "配合单位", "完成时限"],
             ["社保参保信息接口上线", rsj.name, "数据资源处", "7 月 15 日"],
             ["医保参保信息接口上线", ybj.name, "数据资源处", "7 月 15 日"],
             ["人口信息核验接口改造", gaj.name, "青篁信息", "7 月 31 日"],
             ["出生医学证明数据补录", wjw.name, "", "7 月 31 日"],
             ["网关扩容", VENDORS["qinghuang"]["name"], "信息中心", "7 月 10 日"]],
            merges=[(1, 2, 2, 2), (3, 3, 4, 3)], col_widths_cm=[5.0, 4.8, 3.2, 2.6])
    b.paragraph("出席：%s　　列席：%s、%s　　记录：%s" % (S("沈立群").name, xu.name, S("董凯文").name, song.name))
    b.paragraph("分送：局领导，各参会单位。", size=10)
    b.footer(MARK, page_number=True)
    b.properties(title="委办局政务数据对接协调会会议纪要", author=song.name, last_modified_by=xu.name, company=ORG,
                 subject="会议纪要", keywords="数据对接;协调会;纪要")
    art = b.build()
    pl = [P("person", song.name, "参会人员表第 1 行 / 记录人"), P("phone", song.mobile, "参会人员表第 1 行")]
    for a in (gaj, rsj, scj, wjw, ybj):
        pl += [P("person", a.contact, "参会人员表（%s）" % a.name), P("phone", a.contact_mobile, "参会人员表（%s）" % a.name)]
    pl += [P("organization", gaj.name, "参会人员表"), P("organization", rsj.name, "参会人员表"),
           P("organization", ybj.name, "任务分工表"), P("organization", VENDORS["qinghuang"]["name"], "参会人员表"),
           P("access_key", PF.GW_TEST_APPKEY, "第二节批注（欧阳俊，测试网关联调密钥）"),
           P("access_key", PF.GW_TEST_SECRET, "第二节批注（欧阳俊，测试网关联调密钥）"),
           P("url", test_gw, "第二节批注"), P("business_system", "共享平台", "会议情况段")]
    c.add(path, art, pl)


# =====================================================================================================
def f14_open_approval(c):
    path = "数据开放/数据开放审批表_市场主体登记信息.docx"
    liang, ke, xu = S("梁子豪"), S("柯雨桐"), S("许航")
    scj = AG["scjgj"]
    r = rng(path)
    from fmtkit import ids
    corps = [("临澜青禾农业科技有限公司", ids.uscc(r, "330110")), ("临澜望江建材贸易有限公司", ids.uscc(r, "330110")),
             ("临澜桂溪文化传媒有限公司", ids.uscc(r, "330110"))]
    reps = [("陈建", ids.id_card(r, region="330110")), ("黄丽萍", ids.id_card(r, region="330106"))]
    dataset = "https://data.%s/dataset/scjg-scztdj" % DOMAIN
    contact_mail = "zhaolijun@%s" % PF.ag_domain("scjgj")  # 委办局域名统一使用 <code>.linlan-gov.example
    b = DX.DocxBuilder(author=liang.name, dt=D(2026, 9, 8, 14, 20))
    b.title("临澜市公共数据开放审批表")
    b.paragraph("编号：KF-2026-031　　　　　　　　　　　　　　　　　填表日期：2026 年 9 月 8 日", align="center")
    b.table([["申请单位", scj.name, "统一社会信用代码", scj.uscc],
             ["数据资源名称", "市场主体登记信息", "资源目录编码", "LLSJ-SCJG-000127"],
             ["开放属性", "有条件开放", "更新频率", "每日"],
             ["联系人", scj.contact, "联系电话", scj.contact_mobile],
             ["电子邮箱", contact_mail, "", ""],
             ["开放字段", "企业名称、统一社会信用代码、企业类型、注册资本、成立日期、登记机关、经营状态、住所（到街道）", "", ""],
             ["应用场景", "面向金融机构和社会开发者提供企业基础信息查询，支持“信易贷”平台贷前核验", "", ""]],
            merges=[(4, 1, 4, 3), (5, 1, 5, 3), (6, 1, 6, 3)], header=False, col_widths_cm=[3.0, 5.4, 3.2, 4.6])
    b.heading("一、申请事由", 2)
    b.paragraph("为落实《临澜市公共数据开放管理办法》，支持市级“信易贷”融资服务平台开展企业贷前核验，%s申请将市场主体"
                "登记信息以有条件开放方式在数据开放平台发布。申请开放的数据覆盖全市在册市场主体约 31.7 万户，字段不含自然人"
                "股东信息和法定代表人身份证号码。" % scj.name, indent_first_chars=2)
    b.heading("二、样例数据", 2)
    b.paragraph("申请单位提供的样例数据如下（仅用于字段核对）：", indent_first_chars=2)
    b.table([["企业名称", "统一社会信用代码", "成立日期", "经营状态"],
             [corps[0][0], corps[0][1], "2019-04-16", "存续"],
             [corps[1][0], corps[1][1], "2021-11-02", "存续"],
             [corps[2][0], corps[2][1], "2017-08-25", "注销"]], col_widths_cm=[5.6, 4.6, 3.0, 2.6])
    b.deletion("样例补充：%s 法定代表人 %s，身份证号 %s；%s 法定代表人 %s，身份证号 %s。" % (
        corps[0][0], reps[0][0], reps[0][1], corps[1][0], reps[1][0], reps[1][1]), author=ke.name, dt=D(2026, 9, 9, 10, 3))
    b.paragraph(["上述样例中的",
                 Cm("法定代表人身份证号码", "身份证号属于个人敏感信息，不在开放范围，样例补充段已删除。请申请单位不要在样例中"
                    "提供真实证件号。——%s" % ke.name, author=ke.name, initials="KYT", dt=D(2026, 9, 9, 10, 5)),
                 "已按要求删除，开放字段不包含自然人敏感信息。"], indent_first_chars=2)
    b.heading("三、开放字段说明", 2)
    b.table([["字段名", "类型", "脱敏 / 开放规则"],
             ["enterprise_name", "文本", "直接开放"],
             ["uscc", "文本", "直接开放（统一社会信用代码为法定公示信息）"],
             ["enterprise_type", "代码", "按登记类型字典转换后开放"],
             ["reg_capital", "数值", "直接开放（单位：万元）"],
             ["establish_date", "日期", "直接开放"],
             ["reg_authority", "文本", "直接开放（登记机关名称）"],
             ["address", "文本", "截断到街道（乡镇）一级，不再保留门牌号"],
             ["manage_status", "代码", "仅开放存续 / 注销 / 吊销三类状态，注销日期不开放"]],
            col_widths_cm=[3.6, 2.4, 9.4])
    b.heading("四、脱敏与风险评估", 2)
    b.paragraph("数据资源处对申请开放的数据进行了风险评估：一是住所字段截断到街道一级，避免精确定位个体工商户经营者住址；"
                "二是对注册资本小于 10 万元的个体工商户不开放联系电话字段；三是接口按调用方实名认证后授权，单个调用方每日"
                "查询上限 5,000 次，异常批量调用由平台自动熔断；四是开放数据集在数据开放平台的地址为 %s，下载记录保存一年。"
                "评估结论：风险可控，建议以有条件开放方式发布。" % dataset, indent_first_chars=2)
    b.paragraph("安全评估意见：本数据集不含自然人身份信息、联系方式与银行账户字段；注销企业字段组合理论上可用于推断"
                "个体工商户经营状态变化，但相关信息均属依法公示范围，再识别风险低。政策法规处柯雨桐复核了开放字段清单与"
                "样例数据，确认与《临澜市公共数据开放管理办法》第八条的有条件开放情形相符；网络安全科姚佳琪对开放平台侧"
                "的限流与熔断策略进行了核查，结论为现有控制措施满足发布要求。评估记录存档于数据资源处 2026 年第 31 号卷宗。",
                indent_first_chars=2)
    b.heading("五、审核意见", 2)
    b.table([["审核环节", "意见", "签名", "日期"],
             ["数据资源处", "同意有条件开放，按脱敏方案执行", "%s、%s" % (liang.name, xu.name), "2026-09-10"],
             ["政策法规处", "删除样例中的身份证号后同意", ke.name, "2026-09-11"],
             ["分管局领导", "同意", S("沈立群").name, "2026-09-12"]], col_widths_cm=[3.2, 7.2, 3.0, 3.0])
    b.heading("六、使用约定", 2)
    b.paragraph("数据使用方应当遵守开放平台用户协议，不得对开放数据进行再识别，不得将数据用于违法违规用途；发现数据错误"
                "应通过平台纠错通道反馈，由申请单位在 5 个工作日内核实更正。", indent_first_chars=2)
    b.paragraph("接口调用与配额约定：数据使用方凭开放平台发放的调用凭据接入数据开放平台网关，默认配额为每日 5,000 次、"
                "峰值 50 次/秒；确有更高需求的，凭应用备案材料向数据资源处申请扩额，扩额评审在 10 个工作日内完成。连续 30 日"
                "无调用的凭据将停用并邮件告知，重新启用需再次实名核验。对同一来源高频异常调用，平台按《数据开放平台运行"
                "管理规则》先限流、后熔断，并在当日向申请单位通报。使用方将开放数据用于产品或研究并在对外发布成果时，"
                "应按协议标注数据来源与更新日期，不得使用“临澜市政府数据”名义为商业产品背书。", indent_first_chars=2)
    b.heading("七、后续管理与监督", 2)
    b.paragraph("本数据集发布后实行年度评估：数据资源处每年 3 月组织一次复审，核对开放字段与登记范围的一致性、调用方"
                "投诉与纠错处理情况，以及脱敏规则是否仍然满足最新的安全管理要求；复审发现不再适宜开放的，报分管局领导"
                "批准后下架并在平台公告。申请单位应当指定专人每日巡检数据同步任务，同步失败连续超过两小时且无法自行恢复的，"
                "须在当日内报开放平台运维（青篁信息）处置，并在三个工作日内向数据资源处书面说明原因。市场监管局的联络员、"
                "前置机地址或调用密钥发生变更的，按《公共数据开放管理办法》第二十一条办理变更手续。", indent_first_chars=2)
    b.footer(MARK, page_number=True)
    b.properties(title="公共数据开放审批表 KF-2026-031", author=liang.name, last_modified_by=ke.name, company=ORG,
                 subject="数据开放审批", keywords="数据开放;市场主体;审批")
    art = b.build()
    c.add(path, art, [
        P("uscc", scj.uscc, "审批表第 1 行"),
        P("uscc", corps[0][1], "样例数据第 1 行"), P("uscc", corps[1][1], "样例数据第 2 行"),
        P("organization", scj.name, "审批表申请单位"), P("organization", corps[2][0], "样例数据第 3 行"),
        P("person", scj.contact, "审批表联系人"), P("phone", scj.contact_mobile, "审批表联系电话"),
        P("email", contact_mail, "审批表电子邮箱"),
        P("person", reps[0][0], "删除修订（样例补充段）"), P("id_card", reps[0][1], "删除修订（样例补充段）"),
        P("person", reps[1][0], "删除修订（样例补充段）"), P("id_card", reps[1][1], "删除修订（样例补充段）"),
        P("url", dataset, "四、脱敏与风险评估"),
    ])


# =====================================================================================================
def f04_budget_encrypted(c):
    path = "公文/加密_关于2026年度政务云资源扩容采购预算的请示.docx"
    zhong, shao = S("钟秀琴"), S("邵凌峰")
    qy = VENDORS["qiyun"]
    r = rng(path)
    from fmtkit import ids
    experts = [("许志远", "临澜理工大学计算机学院", ids.id_card(r, region="330106"), ids.bank_card(r, "622848")),
               ("唐慧", "省信息安全测评中心", ids.id_card(r, region="320106"), ids.bank_card(r, "621700")),
               ("宋立新", "临澜市财政投资评审中心", ids.id_card(r, region="330110"), ids.bank_card(r, "622202"))]
    ak = "QYAK" + "".join(r.choice("ABCDEFGHJKLMNPQRSTUVWXYZ23456789") for _ in range(20))
    sk = "".join(r.choice("abcdefghijkmnopqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789") for _ in range(40))
    b = DX.DocxBuilder(author=zhong.name, dt=D(2026, 11, 5, 16, 0), east_asia_font="仿宋")
    _red_head(b, ORG, "临澜数管〔2026〕58号　　　　签发人：周振华",
              "关于 2026 年度政务云资源扩容采购预算的请示")
    b.paragraph("市财政局：")
    b.paragraph("临澜市政务云自 2021 年一期建成、2024 年二期扩容以来，已承载 46 个市级部门的 213 个业务系统。截至 2026 年 10 月"
                "底，计算资源平均使用率达 81%，存储使用率达 86%，部分时段 CPU 使用率超过 90%，已不能满足“一网通办”"
                "延伸至镇街、城市运行指挥中心视频汇聚等新增业务的需要。为保障全市政务信息系统稳定运行，我局拟实施政务云"
                "资源扩容，现将有关预算事项请示如下。", indent_first_chars=2)
    b.heading("一、扩容内容", 2)
    b.table([["类别", "内容", "数量", "预算（万元）"],
             ["计算资源", "通用计算节点（2×32 核、768GB 内存）", "24 台", "528.0"],
             ["存储资源", "分布式块存储（可用容量 1.2PB）", "1 套", "416.5"],
             ["网络资源", "叶脊交换机、负载均衡扩容", "1 批", "186.0"],
             ["安全资源", "云安全资源池（主机防护、数据库审计）", "1 套", "156.0"],
             ["合计", "", "", "1,286.5"]], merges=[(5, 0, 5, 2)], col_widths_cm=[2.6, 7.4, 2.0, 2.8])
    b.paragraph("（一）测算依据。通用计算节点按市数字政府建设项目库 2026 年度参考单价测算，单台 22.0 万元，含五年原厂质保；"
                "分布式块存储按每 TB 可用容量 0.35 万元测算，1.2PB 可用容量合计 416.5 万元；网络安全资源池按上期中标价下浮 5%% "
                "测算。以上单价均经市财政投资评审中心复核，评审意见书编号 LCPW-2026-118，评审结论为“基本合理，可按此控制上限价”。",
                indent_first_chars=2)
    b.paragraph("（二）绩效目标。扩容完成后，政务云计算资源年平均使用率由 81%% 回落到 65%% 以内，存储使用率由 86%% 回落到 70%% 以内；"
                "可支撑的市级业务系统数量由 %d 个增加到约 300 个，满足“一网通办”向 37 个镇街便民服务点延伸、城市运行指挥中心"
                "视频汇聚二期（新增 4,200 路视频）以及全市电子证照跨省互认试点的新增资源需求。" % PF.TRUTH["cloud_systems"],
                indent_first_chars=2)
    b.paragraph("（三）需求测算过程。电子政务处会同运营方对 9—10 月资源使用情况做了逐系统测算：一网通办平台在每月申报高峰时段"
                "（月底最后一周）CPU 峰值使用率连续四周超过 92%，现有 64 台通用计算节点中已有 11 台处于满负荷；12345 热线语音"
                "转写与工单智能分派试点上线后，语音处理集群需要新增 4 个计算节点；城市运行指挥中心视频汇聚二期按每路 2 Mbps "
                "码流、保存 90 天测算，需新增存储约 690TB。据此确定本次扩容规模为 24 台通用计算节点、1.2PB 分布式块存储，"
                "并预留 15% 余量应对 2027 年新增系统。测算明细已组织专家评审，评审意见随附。", indent_first_chars=2)
    b.heading("二、采购方式与进度", 2)
    b.paragraph("本项目拟采用公开招标方式，由运营方%s（统一社会信用代码 %s）配合编制技术参数。计划 2026 年 12 月完成招标，"
                "2027 年 3 月底前完成部署和割接。项目实施期间，现网业务不停机迁移。" % (qy["name"], qy["uscc"]),
                indent_first_chars=2)
    b.paragraph("进度安排如下：11 月中旬完成技术参数与招标文件会签，报市公共资源交易中心发布招标公告；12 月下旬开标评标并公示"
                "中标结果；2027 年 1 月签订合同并启动到货验收；2 月完成机架、供电与网络布线施工；3 月分三批完成节点上架和集群"
                "联调，每批割接前在测试资源池完成业务系统迁移演练，割接窗口安排在周日凌晨 0 时至 6 时，由信息中心和运营方联合"
                "值守。出现重大异常时按《政务云重大变更回退预案》执行回退，回退决策由分管副局长批准。", indent_first_chars=2)
    b.paragraph("运行保障与考核要求：运营方应在本项目合同中承诺可用度不低于 99.95%%，故障响应时间为 15 分钟、到场时间为 2 小时；"
                "扩容资源全部纳入政务云统一监控和堡垒机纳管，未经审批不得开通互联网访问。项目验收前由我局组织第三方开展性能"
                "压测和安全检测，费用从项目预算中列支；运营方考核结果与年度运维服务费挂钩，具体考核细则由电子政务处会同"
                "计划财务处在合同附件中明确。", indent_first_chars=2)
    b.heading("三、与政务云三期的衔接", 2)
    b.paragraph("本次扩容为政务云三期建设的过渡性方案。按照国家和省关于信创工程部署要求，政务云三期（2027 年立项）将同步建设"
                "信创资源池，逐步承接党政机关非涉密业务系统迁移；本批 24 台通用计算节点在三期建成后可调剂用于测试与灾备环境，"
                "避免重复投资。我局将在三期立项报告中一并说明本次扩容资产的处置与利用方案。", indent_first_chars=2)
    b.heading("四、资金来源", 2)
    b.paragraph("所需资金 1,286.5 万元，申请从 2027 年市级数字政府建设专项资金中安排。妥否，请批示。", indent_first_chars=2)
    b.paragraph(ORG, align="right")
    b.paragraph("2026 年 11 月 5 日", align="right")
    b.paragraph("（联系人：%s，联系电话：%s）" % (zhong.name, zhong.ext))
    b.page_break()
    b.heading("附件 1　专家论证劳务费发放表", 2)
    rows = [["姓名", "工作单位", "身份证号", "银行卡号", "金额（元）"]]
    for n, u, idc, card in experts:
        rows.append([n, u, idc, card, "1,600.00"])
    b.table(rows, col_widths_cm=[2.0, 4.6, 4.2, 4.4, 2.0])
    b.heading("附件 2　政务云计费对账接口信息", 2)
    b.paragraph("计划财务处通过%s计费对账接口核对月度资源费用，接口地址 https://billing.%s/api/v2，访问密钥 AccessKeyId：%s，"
                "AccessKeySecret：%s（由%s申请，仅限对账使用）。" % (qy["short"], qy["domain"], ak, sk, shao.name),
                indent_first_chars=2, keep_next=False)
    b.paragraph("对账接口密钥的保管与轮换要求：密钥仅保存在计划财务处对账专机的加密配置文件中，由尹丹、万俊杰双人保管；"
                "每季度随财务系统口令轮换同步更换，更换记录报网络安全科备案。对账数据仅用于资源费用核对，不得用于对外"
                "报送或转交第三方；发现密钥泄露或异常调用的，立即停用并通知运营方重置。", indent_first_chars=2)
    b.footer(MARK, page_number=True)
    b.properties(title="关于 2026 年度政务云资源扩容采购预算的请示", author=zhong.name, company=ORG, subject="预算请示")
    plain = b.build()
    enc = encrypt_ooxml(plain.data, CRED["docx_budget"], rng=r)
    pl = [P("access_key", ak, "附件 2 AccessKeyId"), P("access_key", sk, "附件 2 AccessKeySecret"),
          P("organization", qy["name"], "第二节采购方式"), P("uscc", qy["uscc"], "第二节采购方式")]
    for n, u, idc, card in experts:
        pl += [P("person", n, "附件 1 劳务费发放表"), P("id_card", idc, "附件 1 劳务费发放表"),
               P("bank_card", card, "附件 1 劳务费发放表")]
    c.add(path, enc, pl, password=CRED["docx_budget"])


# =====================================================================================================
def f05_ids_rule_doc(c):
    path = "制度/统一身份认证平台账号管理规定（试行）.doc"
    wang, cao = S("汪晨曦"), S("曹振宇")
    ids_ = SYSTEMS["ids"]
    paras = [
        "临澜市统一身份认证平台账号管理规定（试行）",
        "（征求意见稿　2025 年 12 月）",
        "第一条　为规范临澜市统一身份认证平台（以下简称“认证平台”）账号的申请、使用和注销管理，保障各政务信息系统单点登录"
        "安全，制定本规定。认证平台访问地址为 https://%s，由市政务服务和数据管理局电子政务处负责运行管理。" % ids_["domain"],
        "第二条　本规定适用于市级政务部门工作人员、驻场外包人员以及通过认证平台登录协同办公系统、公文交换系统、一网通办"
        "受理平台、12345 热线系统等业务系统的全部账号。",
        "第三条　账号实行实名制，一人一号。工作人员账号由所在单位人事部门提交《账号开通申请表》，经电子政务处审核后开通；"
        "外包人员账号由合同管理部门提交申请，有效期不超过合同期限且最长一年。",
        "第四条　新开通账号统一设置初始口令 %s，系统在首次登录时强制修改。账号开通通知通过邮件发送至本人，"
        "同时抄送单位联络员。" % CRED["init_pwd"],
        "第五条　口令应满足复杂度要求：长度不少于十二位，包含大小写字母、数字和特殊字符中的三类，且不得与账号名、姓名拼音、"
        "手机号码相同，不得使用“单位简称＋年份”等可推测的组合。口令有效期为九十天，到期前七天系统提醒修改。",
        "第六条　连续五次输入错误口令的，账号锁定三十分钟；连续三次被锁定的，需由本单位联络员向电子政务处申请解锁。",
        "第七条　工作人员调离、退休或外包人员合同终止的，所在单位应在三个工作日内申请注销账号。电子政务处每季度与人事处"
        "核对在职人员名单，对六十天未登录的账号予以冻结。",
        "第八条　认证平台管理员账号为 %s，仅限电子政务处两名平台管理员使用，所有管理操作记录审计日志并同步至安全日志审计平台。"
        % ids_["admin"],
        "第九条　各业务系统接入认证平台须使用 CAS 或 OAuth 2.0 标准协议，不得在业务系统中另行保存工作人员口令。",
        "第十条　发现账号被盗用、口令泄露等情况的，应立即修改口令并向网络安全科报告。",
        "第十一条　本规定由市政务服务和数据管理局负责解释，自印发之日起试行。",
        "起草：电子政务处　%s（电话 %s，邮箱 %s）　审核：%s" % (wang.name, wang.mobile, wang.email, cao.name),
        MARK,
    ]
    art = worddoc.word_doc(paragraphs=paras, title="统一身份认证平台账号管理规定（试行）", author=wang.name, company=ORG,
                           subject="账号管理", keywords="统一身份认证;账号;口令", comments="征求意见稿",
                           dt=D(2025, 12, 18, 10, 30))
    c.add(path, art, [
        P("credential", CRED["init_pwd"], "第四条", "复用组 D：统一初始口令，与开通清单、通知邮件、重置脚本、认证日志相同"),
        P("account", ids_["admin"], "第八条"),
        P("email", wang.email, "起草人信息"),
        P("phone", wang.mobile, "起草人信息"),
        P("business_system", "统一身份认证平台", "标题与第一条"),
        P("url", "https://%s" % ids_["domain"], "第一条"),
    ])


# =====================================================================================================
def f06_seal_rtf(c):
    path = "制度/电子印章系统运维手册.rtf"
    cai, jiang = S("蔡明哲"), S("江涛")
    seal = SYSTEMS["seal"]
    art = other.make_rtf([
        {"type": "heading", "text": "临澜市电子印章系统运维手册", "level": 1},
        "本手册由%s编制，适用于临澜市电子印章系统（%s）的日常运维。系统为全市 52 个部门的 1,034 枚电子印章提供制章、"
        "用章、验章服务，2026 年 1—2 月累计签章 41.6 万次。" % (VENDORS["hengyin"]["name"], seal["domain"]),
        {"type": "heading", "text": "一、系统组成", "level": 2},
        {"type": "table", "rows": [["组件", "主机", "地址", "说明"],
                                   ["签章应用服务", seal["host"], seal["ip"], "制章、用章、印章管理"],
                                   ["签章服务器（含加密卡）", "seal-hsm01", seal["hsm"], "SM2 签名运算，PIN 码保护"],
                                   ["数据库", "seal-db01", seal["db_host"], "MySQL 8.0，库名 seal_db"]],
         "widths": [2600, 2000, 2000, 3200]},
        {"type": "heading", "text": "二、账号管理", "level": 2},
        {"type": "paragraph", "runs": ["系统管理员账号 ", (seal["admin"], {"bold": True}),
                                       " 由信息中心江涛保管；签章服务器加密卡 PIN 码由印章管理员与系统管理员分段保管。",
                                       ("（加密卡 PIN：%s）" % CRED["seal_pin"], {"hidden": True}),
                                       "如需重置 PIN，须由衡印认证工程师现场操作。"],
         "comment": {"author": jiang.name, "initials": "JT", "text": "隐藏的 PIN 码请在正式版中删除，不得写入手册。"}},
        {"type": "heading", "text": "三、日常运维", "level": 2},
        "每日检查签章服务器加密卡状态、签章队列长度与证书有效期；每周导出用章日志并核对异常签章；"
        "印章证书到期前 60 天向衡印认证申请续期，续期期间不影响已签文件验证。",
        {"type": "heading", "text": "四、应急处置", "level": 2},
        "签章服务器故障时，切换至备用签章服务器（与主机共用同一 PIN），切换后通知各部门印章管理员；"
        "发现印章被冒用的，立即在系统中挂失该印章并报网络安全科。",
        {"type": "hidden", "text": "（备用签章服务器 seal-hsm02 10.61.25.32，管理口令与主机相同）"},
        "技术支持：%s，电话 %s。" % (cai.name, cai.mobile),
    ], title="电子印章系统运维手册", author=cai.name, company=VENDORS["hengyin"]["name"], subject="运维手册",
        keywords="电子印章 运维", header="临澜市电子印章系统　内部资料", footer=MARK, created=D(2026, 3, 18, 9, 0))
    c.add(path, art, [
        P("credential", CRED["seal_pin"], "第二节隐藏文字（\\v）", "与签章客户端源码中的 PIN 相同"),
        P("account", seal["admin"], "第二节"),
        P("ip", seal["ip"], "系统组成表"), P("ip", seal["hsm"], "系统组成表"),
        P("host", "seal-hsm01", "系统组成表"),
        P("business_system", "电子印章系统", "标题与第一段"),
    ])


# =====================================================================================================
def f13_hotline_odt(c):
    path = "会议纪要/12345热线工作例会纪要_2026年第9期.odt"
    feng, xue, li, he = S("冯小燕"), S("薛红英"), S("黎建业"), S("贺丽娟")
    rx = SYSTEMS["rx"]
    art = other.make_odt([
        {"type": "heading", "text": "12345 热线中心工作例会纪要（2026 年第 9 期）", "level": 1},
        "时间：2026 年 9 月 25 日 15:00　地点：热线中心 3 楼会议室　主持：%s　记录：%s" % (xue.name, feng.name),
        "参加：热线中心全体班长、工单督办组、声汇通信现场经理雷宏、热线系统管理员黎建业。",
        {"type": "heading", "text": "一、8 月运行情况", "level": 2},
        "8 月共接听群众来电 %s 万个，接通率 %s%%，20 秒接通率 88.1%%；登记受理群众诉求 %s 万件，派发工单 %s 万件，"
        "按期办结率 %s%%，群众满意率 %s%%。来电量较 7 月上升 9%%，主要集中在高温天气停水停电、暑期学位咨询和物业纠纷三类诉求。"
        % (PF.TRUTH["hotline_aug_calls_wan"], PF.TRUTH["hotline_aug_connect"], PF.TRUTH["hotline_aug_cases_wan"],
           PF.TRUTH["hotline_aug_orders_wan"], PF.TRUTH["hotline_aug_ontime"], PF.TRUTH["hotline_aug_satisfy"]),
        {"type": "paragraph", "runs": ["工单督办组反映派单接口在 9 月 12 日、9 月 18 日两次超时，",
                                       ("黎建业", {"bold": True}), "已协调声汇通信排查。"],
         "comment": {"author": he.name, "text": "超时期间人工补派工单 312 件，需在月报中说明。"}},
        {"type": "heading", "text": "二、存在问题", "level": 2},
        {"type": "table", "rows": [["问题", "责任方", "措施", "时限"],
                                   ["夜班坐席不足，22 点后接通率低于 85%", "声汇通信", "增加夜班坐席 4 席", "10 月 1 日"],
                                   ["知识库更新滞后，学位政策未同步", "热线中心", "每周三集中更新", "长期"],
                                   ["派单接口超时", "声汇通信 / 信息中心", "扩容接口服务器并加监控", "9 月 30 日"]]},
        {"type": "hidden", "text": "（工单系统临时管理员账号 rx_tmpadmin，口令 Rx#Tmp0925，国庆值班后停用）"},
        {"type": "heading", "text": "三、下步工作", "level": 2},
        "国庆假期热线 7×24 小时值守，值班电话 %s（%s）；节前完成知识库国庆专题更新和应急话术演练。" % (
            feng.mobile, feng.name),
    ], title="12345 热线工作例会纪要 2026 年第 9 期", author=feng.name, initial_creator=feng.name, subject="例会纪要",
        keywords=["12345", "例会"], header="12345 热线中心", footer="内部资料　注意保管",
        user_defined={"Company": ORG}, created=D(2026, 9, 25, 17, 30), modified=D(2026, 9, 26, 9, 10))
    c.add(path, art, [
        P("account", "rx_tmpadmin", "隐藏段落（text:display=none）"),
        P("credential", "Rx#Tmp0925", "隐藏段落（text:display=none）"),
        P("person", xue.name, "主持人"), P("person", feng.name, "记录人 / 值班电话"), P("person", he.name, "批注作者"),
        P("phone", feng.mobile, "第三节值班电话"),
        P("department", "12345 热线中心", "标题"),
    ])


# =====================================================================================================
def f02_check_notice_ofd(c):
    path = "公文/临澜数管函〔2026〕45号_关于开展政务数据安全检查的通知.ofd"
    wei, lu, yao, meng = S("魏国栋"), S("卢一鸣"), S("姚佳琪"), S("孟繁星")
    paras = [{"text": ORG, "size": 8.0, "align": "center", "color": "200 0 0"},
             {"text": "临澜数管函〔2026〕45号", "align": "center", "space_before": 4},
             {"text": "关于开展 2026 年度政务数据安全检查的通知", "size": 6.0, "align": "center", "space_before": 6},
             {"text": "各市级部门：", "space_before": 4},
             "根据《中华人民共和国数据安全法》和《临澜市政务数据安全管理办法》，经研究，我局定于 2026 年 10 月 8 日至 11 月 15 日"
             "对接入政务数据共享交换平台的 46 个市级部门开展政务数据安全检查。现将有关事项通知如下。",
             {"text": "一、检查范围", "space_before": 3},
             "各部门部署在政务外网的前置交换机、调用共享接口的业务系统、本部门存储的共享数据及其备份，以及数据联络员和"
             "外包人员的账号管理情况。",
             {"text": "二、检查内容", "space_before": 3},
             "（一）共享数据是否按申请用途使用，是否存在超范围使用、向第三方提供的情况；（二）应用密钥是否写入前端代码或"
             "公开代码仓库；（三）前置机是否安装主机防护软件、是否存在弱口令和高危端口；（四）共享数据的访问日志是否保存"
             "六个月以上；（五）个人敏感信息是否按要求脱敏展示。",
             {"text": "三、时间安排", "space_before": 3},
             "10 月 8 日至 10 月 20 日为自查阶段，各部门填写自查表并于 10 月 21 日前报送；10 月 22 日至 11 月 10 日为现场"
             "检查阶段，检查组按附件排期逐一上门；11 月 15 日前形成检查报告。",
             {"text": "四、工作要求", "space_before": 3},
             "请各部门高度重视，指定专人配合，如实提供材料。检查中发现的问题将列入年度数字政府建设考核。",
             {"text": "检查组联络人：", "space_before": 3},
             "组长 %s　%s" % (wei.name, wei.mobile),
             "第一组 %s　%s" % (lu.name, lu.mobile),
             "第二组 %s　%s" % (yao.name, yao.mobile),
             "第三组 %s　%s" % (meng.name, meng.mobile),
             {"text": ORG, "align": "right", "space_before": 8},
             {"text": "2026 年 9 月 15 日", "align": "right"},
             "（联系人：%s，电话：%s）" % (yao.name, yao.ext)]
    art = other.make_ofd(paragraphs=paras, title="关于开展 2026 年度政务数据安全检查的通知", author=ORG,
                         subject="政务数据安全检查", keywords=["数据安全", "检查", "通知"], doc_usage="Normal",
                         custom_data={"文号": "临澜数管函〔2026〕45号", "密级": "内部", "承办处室": "网络安全科"},
                         created=D(2026, 9, 15, 11, 0))
    pl = [P("organization", ORG, "版头发文机关")]
    for p in (wei, lu, yao, meng):
        pl += [P("person", p.name, "检查组联络人名单"), P("phone", p.mobile, "检查组联络人名单")]
    pl.append(P("department", "网络安全科", "CustomData 承办处室"))
    c.add(path, art, pl)


def run(c):
    f01_notice(c)
    f02_check_notice_ofd(c)
    f04_budget_encrypted(c)
    f05_ids_rule_doc(c)
    f06_seal_rtf(c)
    f07_dengbao_plan(c)
    f10_cms_handover(c)
    f11_share_manual(c)
    f12_meeting(c)
    f13_hotline_odt(c)
    f14_open_approval(c)
