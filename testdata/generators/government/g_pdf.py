"""PDF 类：扫描件（无文本层）、等保测评报告、API 接入指南、操作手册、加密凭证清单、热线运行分析报告。"""
from __future__ import annotations

import datetime as dt

from fmtkit import images
from fmtkit.pdf import PdfBuilder

from . import profile as PF
from .common import MARK, D, P, citizens, rng
from .profile import AG, CRED, DOMAIN, ORG, S, SYSTEMS, VENDORS

_C = PF.AG


# =====================================================================================================
def d01_scanned_circular(c):
    path = "公文/扫描件_临政办发〔2026〕17号_政务数据共享管理细则.pdf"
    r = rng(path)
    luo = S("罗佳音")
    contacts = [("市公安局", "李振宁", PF.AG["gaj"].contact_mobile), ("市人力资源和社会保障局", "何慧", PF.AG["rsj"].contact_mobile),
                ("市市场监督管理局", "赵立军", PF.AG["scjgj"].contact_mobile)]
    p1 = images.scanned_document(
        ["各县（区）人民政府，市政府各部门、各直属机构：", "",
         "　　为规范全市政务数据共享工作，提高政务服务效能，根据《临澜市政务数据管理办法》，市政府办公室制定了",
         "《临澜市政务数据共享管理细则》，现印发给你们，请结合实际认真贯彻执行。", "",
         "　　一、各单位要明确一名分管领导和一名数据联络员，联络员名单于 10 个工作日内报市政务服务和数据管理局备案。",
         "　　二、涉及个人隐私和商业秘密的数据，依法依规共享使用，严禁超范围使用。", "",
         "　　　　　　　　　　　　　　　　　　　　　临澜市人民政府办公室", "　　　　　　　　　　　　　　　　　　　　　　　2026 年 4 月 2 日"],
        r, title="临澜市人民政府办公室文件　临政办发〔2026〕17号", seal="临澜市人民政府办公室", fmt="jpg", width=900, size=18,
        footer="（此件公开发布）")
    lines2 = ["附件：各单位政务数据共享联络员名单"] + ["%s　%s　%s" % x for x in contacts] + ["以上联络员联系方式由各单位自行核对更新"]
    p2 = images.scanned_document(lines2, r, title="附件", seal="临澜市政务服务和数据管理局", fmt="jpg", width=900, size=20,
                                 footer="盖章：数据资源处　2026 年 4 月 3 日收文，机要收发员 %s 扫描上传 OA" % luo.name)
    b = PdfBuilder(footer=False)
    b.info(title="临政办发〔2026〕17号 政务数据共享管理细则（扫描件）", author=luo.name, subject="市政府办公室文件", creator="Scanner 办公扫描仪",
           created=D(2026, 4, 3, 15, 8))
    b.image_page(p1.data, ocr_text=p1.meta["ocr_lines"])
    b.image_page(p2.data, ocr_text=p2.meta["ocr_lines"])
    art = b.build()
    ocr = list(p1.meta["ocr_lines"]) + list(p2.meta["ocr_lines"])
    pl = [P("organization", "临澜市人民政府办公室", "第 1 页（OCR）")]
    for org, nm, ph in contacts:
        pl += [P("person", nm, "第 2 页联络员名单（OCR）"), P("phone", ph, "第 2 页联络员名单（OCR）")]
    c.add(path, art, pl, ocr_text=ocr)


# =====================================================================================================
def d02_dengbao_report(c):
    path = "等保/2026年等级保护测评报告_一网通办平台.pdf"
    xia, hou = S("夏文斌"), S("侯思琪")
    tc = VENDORS["tuochuan"]
    zwfw = SYSTEMS["zwfw"]
    weak = "Ck@123456"
    url = "https://report.%s/query?code=TC-DB-2026-0317" % tc["domain"]
    tool = r"\\fs01.%s\网络安全科\等保2026\tools\recheck_tool.exe" % DOMAIN
    b = PdfBuilder()
    b.info(title="网络安全等级保护测评报告（一网通办政务服务平台）", author="%s　%s" % (tc["name"], hou.name), subject="等保三级测评",
           keywords="等级保护;测评报告", created=D(2026, 4, 10, 10, 20))
    b.heading("网络安全等级保护测评报告", 1, align="center")
    b.paragraph("被测系统：%s（第三级）\n被测单位：%s\n测评机构：%s\n报告编号：TC-DB-2026-0317　　出具日期：2026 年 4 月 10 日"
                % (zwfw["name"], ORG, tc["name"]), size=12, align="center", space_after=16)
    b.paragraph("机构统一社会信用代码：%s　　项目负责人：%s　　高级测评师：%s" % (tc["uscc"], hou.name, xia.name), size=10,
                keep=[tc["uscc"]])
    b.heading("一、测评概述", 2)
    b.paragraph("受%s委托，%s依据 GB/T 22239-2019《信息安全技术 网络安全等级保护基本要求》和 GB/T 28448-2019《测评要求》，"
                "于 2026 年 3 月 9 日至 3 月 27 日对%s开展了第三级等级保护测评。测评范围覆盖门户前端、业务应用、数据库、"
                "网络边界及安全管理制度，共涉及服务器 9 台、网络与安全设备 14 台、管理文档 63 份。" % (ORG, tc["name"], zwfw["name"]),
                indent=22)
    b.heading("二、测评对象", 2)
    b.table([["对象类别", "名称", "地址 / 说明", "数量"],
             ["应用服务器", "zwfw-app01", zwfw["ip"], "2"], ["数据库服务器", "zwfw-db01", zwfw["db_host"], "2"],
             ["反向代理", "proxy-www01", PF.SVC["proxy"], "1"], ["边界防火墙", "LL-FW-01", PF.DEV["fw1"]["ip"], "2"],
             ["运维堡垒机", "bastion01", SYSTEMS["bastion"]["ip"], "1"]], col_widths=[0.2, 0.25, 0.4, 0.15], size=10)
    b.heading("三、主要问题", 2)
    b.paragraph("本次测评共发现不符合项 46 项，其中高风险 6 项、中风险 17 项、低风险 23 项。与口令和账号管理相关的主要问题如下：", indent=22)
    b.table([["编号", "测评项", "问题描述", "风险"],
             ["Y-03", "身份鉴别（计算环境）",
              "应用服务器 %s 上遗留培训账号 ck_train01，口令为 %s，属弱口令且未设置有效期" % (zwfw["ip"], weak), "高"],
             ["Y-05", "身份鉴别（计算环境）", "数据库服务器使用共享运维账号，口令超过 400 天未更换，无法落实到人", "高"],
             ["Y-08", "访问控制（边界）", "DMZ 区到数据库区未做拒绝策略，反向代理可直连 %s" % PF.NET["db"], "高"],
             ["Y-11", "安全审计", "网络设备日志未集中收集，保存周期不足 6 个月", "中"],
             ["Y-15", "入侵防范", "门户管理后台暴露在互联网，未限制来源地址", "中"],
             ["Y-22", "外包管理", "驻场运维人员未签署保密协议，缺少实名备案", "中"]],
            col_widths=[0.1, 0.22, 0.58, 0.1], size=9.5, keep=[weak])
    b.paragraph("说明：Y-03 的弱口令由测评工具字典探测后经人工复核确认，测评结束已书面通报被测单位并要求立即删除账号。", indent=22, keep=[weak])
    b.heading("四、风险分析与总体评价", 2)
    b.paragraph("门户系统整体架构合理，但账号与口令管理、网络边界访问控制、日志集中审计三个环节存在较明显的短板，叠加驻场外包人员较多的"
                "现实，一旦某个共享账号泄露，攻击者可能从互联网侧管理后台横向到数据库区。综合各层面得分，本系统得分 76.4 分，"
                "测评结论为“中”。", indent=22)
    b.heading("五、整改建议", 2)
    for t in ("1. 高风险问题应在 2026 年 6 月 30 日前完成整改，整改后提交复测申请。",
              "2. 回收共享运维账号，通过堡垒机按人分配账号，并启用双因素认证。",
              "3. 在 DMZ 与数据库区之间增加访问控制策略，仅放通应用服务器地址。",
              "4. 建立弱口令定期扫描机制，口令长度不少于十二位并强制九十天更换。"):
        b.paragraph(t, indent=22)
    b.heading("六、附件与查询", 2)
    b.paragraph("本报告电子版可通过下列链接核验真伪；复测前请使用整改核验工具逐项自查：")
    b.link(text="测评报告在线核验：" + url, uri=url)
    b.launch(text="启动整改核验工具（文件服务器共享）", path=tool, params="/check zwfw")
    b.paragraph("本报告共 2 份，被测单位与测评机构各执 1 份，复印件无效。", size=10)
    art = b.build()
    pl = [P("credential", weak, "三、主要问题表 Y-03 行"), P("account", "ck_train01", "三、主要问题表 Y-03 行"),
          P("ip", zwfw["ip"], "测评对象表 / 问题 Y-03"), P("ip", zwfw["db_host"], "测评对象表"), P("ip", PF.DEV["fw1"]["ip"], "测评对象表"),
          P("host", "zwfw-app01", "测评对象表"), P("url", url, "六、附件与查询 链接注释"), P("url", tool, "六、附件与查询 Launch 动作"),
          P("organization", tc["name"], "封面"), P("uscc", tc["uscc"], "封面 机构信息行"), P("person", hou.name, "封面 项目负责人")]
    c.add(path, art, pl)


# =====================================================================================================
def d03_open_api_guide(c):
    path = "数据开放/数据开放平台API接入指南.pdf"
    lz = S("梁子豪")
    od = SYSTEMS["open"]
    ak, sk = "od_demo_ak_5Hq2Vn8Rk3Zt", "od_demo_sk_Yt6Lw9Xc4Pm1Bs7Qd2Gf5Hj0"
    b = PdfBuilder()
    b.info(title="临澜市公共数据开放平台 API 接入指南（2026 年 7 月版）", author=lz.name, subject="数据开放", created=D(2026, 7, 6, 11, 0))
    b.heading("临澜市公共数据开放平台 API 接入指南", 1)
    b.paragraph("版本：v2.3（2026 年 7 月）　维护：%s 数据资源处　咨询邮箱：opendata@%s　电话：%s" % (ORG_SHORT, DOMAIN, lz.ext), size=10,
                keep=["opendata@" + DOMAIN, lz.ext])
    b.heading("一、概述", 2)
    b.paragraph("公共数据开放平台面向社会开发者、企业和科研机构提供“无条件开放”数据集的 API 访问。开放数据集经脱敏处理，"
                "不包含个人身份信息与商业秘密。使用前须在平台注册并完成实名认证，创建应用后获取 AppKey 与 AppSecret。", indent=22)
    b.heading("二、接入流程", 2)
    for t in ("1. 访问 https://%s 注册账号并完成实名认证（个人开发者需提供手机号验证，企业需上传营业执照）。" % od["domain"],
              "2. 在“我的应用”中创建应用，选择需要访问的数据集，提交审核，审核时限为 3 个工作日。",
              "3. 审核通过后获得 AppKey / AppSecret；AppSecret 仅显示一次，请妥善保存，禁止写入前端页面或公开仓库。",
              "4. 按签名规则生成请求签名，调用开放接口；单应用默认每秒 20 次、每日 5 万次。"):
        b.paragraph(t, indent=22, keep=["https://" + od["domain"]])
    b.heading("三、接口示例", 2)
    b.paragraph("以“公共交通线路基础信息”数据集为例，请求地址与参数如下：")
    ep = "https://%s/openapi/v2/transport/bus-lines" % od["domain"]
    b.paragraph("GET " + ep + "?page=1&size=50", keep=[ep], size=10)
    b.paragraph("请求头需携带 X-App-Key 与 X-Signature。下面是联调用的示例应用（仅能读取示例数据集，每日限 200 次）：", indent=22)
    b.table([["项目", "值"], ["AppKey", ak], ["AppSecret", sk], ["签名算法", "HMAC-SHA256（时间戳 + 随机串 + 查询串）"]],
            col_widths=[0.2, 0.8], size=10, keep=[ak, sk])
    b.paragraph("签名时间戳与服务器时间相差超过 5 分钟的请求将被拒绝，请开发者先校准本地时钟。", indent=22)
    b.heading("四、返回码说明", 2)
    b.table([["返回码", "含义", "处理建议"], ["200", "成功", "—"], ["401", "签名错误或 AppKey 不存在", "检查 AppKey、时间戳与签名算法"],
             ["403", "应用未获得该数据集授权", "在平台申请数据集授权"], ["429", "超过调用频率限制", "降低调用频率或申请提高额度"],
             ["500", "平台内部错误", "稍后重试，持续出现请联系平台"]], col_widths=[0.15, 0.4, 0.45], size=10)
    b.heading("五、技术支持", 2)
    b.paragraph("遇到问题可先查阅在线文档，也可发送邮件至上述咨询邮箱，邮件请附上 AppKey（切勿附 AppSecret）和请求时间。", indent=22)
    b.link(text="在线文档中心：https://%s/docs" % od["domain"], uri="https://%s/docs" % od["domain"])
    b.link(text="开发者社区：https://%s/forum" % od["domain"], uri="https://%s/forum" % od["domain"])
    b.heading("六、版本记录", 2)
    b.table([["版本", "日期", "变更内容"],
             ["v2.3", "2026-07", "新增“返回码说明”一节；示例数据集更换为公共交通线路基础信息"],
             ["v2.2", "2026-03", "签名算法由 MD5 切换为 HMAC-SHA256，旧签名方式下线"],
             ["v2.1", "2025-11", "接入流程增加实名认证与企业营业执照核验说明"],
             ["v2.0", "2025-06", "开放接口统一到 /openapi/v2 路径，v1 路径保留只读兼容"]],
            col_widths=[0.15, 0.2, 0.65], size=10)
    art = b.build()
    pl = [P("access_key", ak, "三、接口示例 示例应用表 AppKey"), P("access_key", sk, "三、接口示例 示例应用表 AppSecret"),
          P("url", "https://%s/docs" % od["domain"], "五、技术支持 链接注释"), P("url", ep, "三、接口示例 请求地址"),
          P("url", "https://%s/forum" % od["domain"], "五、技术支持 链接注释"), P("domain", od["domain"], "二、接入流程"),
          P("email", "opendata@" + DOMAIN, "文首"), P("phone", lz.ext, "文首")]
    c.add(path, art, pl)


ORG_SHORT = PF.ORG_SHORT


# =====================================================================================================
def d04_window_manual(c):
    path = "政务服务/一网通办平台用户操作手册_窗口版.pdf"
    he = S("何晓岚")
    zwfw = SYSTEMS["zwfw"]
    train = [("ck_train01", "Ck@123456"), ("ck_train02", "Ck@123456"), ("ck_train03", "Ck@654321")]
    b = PdfBuilder()
    b.info(title="一网通办政务服务平台用户操作手册（窗口版）", author="青篁信息技术有限公司", subject="操作手册", created=D(2026, 6, 12, 9, 40))
    b.heading("一网通办政务服务平台　用户操作手册（窗口版）", 1)
    b.paragraph("编制：%s　　审定：政务服务处 %s　　版本：V3.1　　2026 年 6 月" % (VENDORS["qinghuang"]["name"], he.name), size=10)
    b.heading("第一章　系统登录", 2)
    b.paragraph("窗口工作人员通过政务外网终端访问 https://%s ，使用统一身份认证账号登录。首次使用请先在“个人中心”完成"
                "手机号绑定，系统将以短信验证码作为第二重身份验证。" % zwfw["domain"], indent=22, keep=["https://" + zwfw["domain"]])
    b.paragraph("培训环境（用于新员工上岗练习，不连接生产数据）地址为 https://%s/train ，培训账号如下表，请学员练习后退出，"
                "不要修改培训环境的系统设置。" % zwfw["domain"], indent=22, keep=["https://%s/train" % zwfw["domain"]])
    b.table([["培训账号", "初始口令", "适用岗位"], [train[0][0], train[0][1], "综合窗口"], [train[1][0], train[1][1], "审批岗"],
             [train[2][0], train[2][1], "帮办代办岗"]], col_widths=[0.35, 0.3, 0.35], size=10, keep=[train[0][1], train[2][1]])
    b.heading("第二章　事项受理", 2)
    for t in ("1. 在“综合受理”页面输入申请人身份证号码，系统通过共享接口自动带出基本信息，窗口人员核对后确认。",
              "2. 选择办理事项，按“申请材料清单”逐项核验；已通过电子证照、数据共享获取的材料，系统标注“免提交”，无需收取纸质件。",
              "3. 材料齐全且符合法定形式的，点击“受理”，系统自动生成受理编号并打印回执，凭回执可查询办理进度。",
              "4. 材料不齐全的，点击“一次性告知”，打印补正清单交申请人，办理时限自材料补齐之日起计算。"):
        b.paragraph(t, indent=22)
    b.heading("第三章　办件查询与统计", 2)
    b.paragraph("在“办件管理”可按受理编号、申请人姓名、办理状态、受理时间多条件组合查询，查询结果可导出 Excel（仅限部门负责人）。"
                "导出文件含个人敏感信息，须按局内数据安全管理规定使用，不得转发外部人员。", indent=22)
    b.heading("第四章　常见问题", 2)
    b.table([["问题", "原因", "处理方法"],
             ["提示“身份证读卡失败”", "读卡器驱动未安装或 USB 接口松动", "重新插拔并安装窗口终端镜像中的驱动"],
             ["打印回执乱码", "打印机默认字体缺失", "联系信息中心重装打印插件"],
             ["验证码短信收不到", "手机号未绑定或欠费", "窗口人员在个人中心重新绑定"]], col_widths=[0.3, 0.35, 0.35], size=10)
    b.heading("第五章　“一件事”联办", 2)
    for t in ("1. “一件事”把原来分散在多个部门的关联事项合并成一次申请，例如“新生儿出生”联办包含出生医学证明、预防接种证、医保参保、户口登记四项。",
              "2. 窗口人员在“联办事项”入口选择主题，系统按主题预置所需材料；申请人只需一次填表、一次提交，由系统分发给各承办部门。",
              "3. 联办件由首接窗口负责跟踪，任一环节退回补正的，首接窗口须在一个工作日内联系申请人，并在系统中登记沟通记录。",
              "4. 联办件办结后，各部门的结果文书合并为一份电子回执，申请人可在“我的办件”中下载，窗口无需再打印多份纸质件。"):
        b.paragraph(t, indent=22)
    b.heading("第六章　系统故障与应急处置", 2)
    b.table([["故障现象", "影响范围", "窗口处置", "上报对象"],
             ["整个平台无法打开", "全部窗口", "启用纸质受理登记表，留存申请人联系方式，故障恢复后三个工作日内补录", "政务服务处窗口管理科、信息中心值班室"],
             ["个别事项办理报错", "单个事项", "记录事项名称与报错截图，改用线下流程办理，告知申请人预计恢复时间", "政务服务处事项标准化专员"],
             ["电子证照调取超时", "涉及证照核验的事项", "请申请人出示原件，窗口人员核验后拍照上传，事后由系统补核", "电子证照库管理员"]],
            col_widths=[0.2, 0.15, 0.4, 0.25], size=10)
    b.heading("第七章　数据安全要求", 2)
    for t in ("1. 窗口终端须使用统一身份认证账号登录，禁止多人共用账号；离开座位须锁屏，发现账号异常须立即报告。",
              "2. 受理过程中拍摄、扫描的申请材料只能保存在平台指定目录，不得拷贝到个人 U 盘、微信或网盘。",
              "3. 打印的回执与告知书，作废件须当场粉碎；含身份证号、银行卡号的申请表按涉密文件的要求每日清点、集中销毁。",
              "4. 培训环境账号只用于练习，口令由窗口管理科统一发放，不得在生产环境尝试登录；发现培训账号被用于生产环境的，按违规使用处理。"):
        b.paragraph(t, indent=22)
    b.paragraph("技术支持：青篁信息驻场工程师 %s，电话 %s。" % (S("贾晓峰").name, S("贾晓峰").mobile), keep=[S("贾晓峰").mobile])
    art = b.build()
    pl = [P("account", train[0][0], "第 1 页 培训账号表"), P("account", train[1][0], "培训账号表"), P("account", train[2][0], "培训账号表"),
          P("credential", train[0][1], "培训账号表 初始口令"), P("credential", train[2][1], "培训账号表 初始口令"),
          P("url", "https://%s/train" % zwfw["domain"], "第 1 章"), P("url", "https://" + zwfw["domain"], "第 1 章"),
          P("phone", S("贾晓峰").mobile, "末页"), P("business_system", zwfw["name"], "标题")]
    c.add(path, art, pl)


# =====================================================================================================
def d05_encrypted_credentials(c):
    path = "数据共享/加密_委办局接口调用凭证清单.pdf"
    sj = S("宋婧")
    ags = [PF.AG[k] for k in ("rsj", "ybj", "wjw", "jyj", "zjj", "mzj", "gaj", "scjgj", "zrzyj", "bdc")]
    b = PdfBuilder(landscape=True)
    b.info(title="政务数据共享平台 委办局接口调用凭证清单", author=sj.name, subject="接口凭证", created=D(2026, 10, 21, 16, 30))
    b.heading("委办局接口调用凭证清单（2026 年 10 月第二批）", 1)
    b.paragraph("本清单列出本批次开通接口调用权限的单位及其应用凭证，仅限各单位数据联络员本人保存。appSecret 泄露请立即向数据资源处"
                "报告，由平台重置。网关地址：https://%s，调用须使用前置机地址白名单。" % SYSTEMS["share"]["gw_domain"], size=10,
                keep=["https://" + SYSTEMS["share"]["gw_domain"]])
    rows = [["调用单位", "appKey", "appSecret", "前置机地址", "授权接口数", "联系人"]]
    for ag in ags:
        rows.append([ag.name, ag.app_key, ag.app_secret, ag.ip, str(len(ag.name) % 5 + 3), ag.contact])
    b.table(rows, col_widths=[0.22, 0.2, 0.26, 0.12, 0.08, 0.12], size=9, keep=[a.app_key for a in ags] + [a.app_secret for a in ags])
    b.paragraph("附：凭证有效期一年，到期前三十日由平台自动提醒续期；变更前置机地址须重新提交申请表。", size=10)
    b.page(landscape=True)
    b.heading("使用与保管要求", 2)
    for t in ("一、领取。本批凭证随《关于开通委办局接口调用权限的通知》邮件（收件人限定各单位数据联络员本人）附件分发，"
              "联络员收到后应在三个工作日内登录网关控制台核验并签署电子签收单；此后新批次凭证一律凭单位介绍信到数据共享科"
              "现场领取，凭证不得通过即时通讯工具传递。",
              "二、保管。appSecret 只允许保存在前置机的受限配置文件中，文件权限限定为运行账号可读；不得写入源代码、不得提交到代码仓库、不得出现在日志里。",
              "三、使用。调用须携带按《接口签名规范》生成的签名，时间戳误差超过五分钟的请求会被网关拒绝；单个应用每秒调用上限为 50 次，"
              "确需提高上限的，由数据联络员提出申请，说明业务场景与峰值预测，经数据资源处审批后调整。",
              "四、变更与吊销。联络员调离或前置机迁移时，须在五个工作日内向数据共享科申请重置 appSecret；发现凭证泄露、被盗用的，"
              "立即电话报告并由平台吊销，吊销后原凭证全部失效，新凭证按领取程序重新发放。",
              "五、审计。平台保留全部调用记录一年，数据资源处每季度抽查，对越权调用、异常高频调用和夜间集中调用核查原因，核查结果通报各单位分管领导。",
              "六、责任。因保管不善造成数据泄露的，由所在单位按《政务数据安全管理办法》追究责任，并同步通报网络安全科备案。"):
        b.paragraph(t, size=10, indent=20)
    art = b.build(user_password=CRED["pdf_gxpz"], owner_password="Own#Gxpz2026!", encryption="aes128", permissions=["print"])
    pl = []
    for ag in ags[:3]:
        pl += [P("access_key", ag.app_key, "表格 %s appKey" % ag.name), P("access_key", ag.app_secret, "表格 %s appSecret" % ag.name)]
    pl += [P("organization", ags[0].name, "表格"), P("organization", ags[1].name, "表格"), P("organization", ags[2].name, "表格"),
           P("url", "https://" + SYSTEMS["share"]["gw_domain"], "首段")]
    c.add(path, art, pl, password=CRED["pdf_gxpz"])


# =====================================================================================================
def d06_hotline_report(c):
    path = "热线/12345热线月度运行分析报告_2026年10月.pdf"
    r = rng(path)
    xue = S("薛红英")
    rep = citizens(r, 6)
    b = PdfBuilder()
    b.info(title="12345 政务服务便民热线 2026 年 10 月运行分析报告", author=xue.name, subject="热线运行分析", created=D(2026, 11, 4, 17, 0))
    b.heading("12345 政务服务便民热线　2026 年 10 月运行分析报告", 1)
    b.paragraph("12345 热线中心　签发：%s　　2026 年 11 月 4 日" % xue.name, size=10)
    b.heading("一、总体运行情况", 2)
    b.paragraph("10 月份，热线共接听群众来电 %s 万个，登记受理群众诉求 96,284 件，同比增长 7.9%%，环比增长 4.1%%。其中咨询类 51,372 件，占 53.4%%；"
                "求助类 17,906 件；投诉举报类 22,805 件；意见建议类 4,201 件。工单按时办结率 97.8%%，群众满意率 93.4%%，重复来电占比 6.2%%。"
                "国庆长假期间日均话务量较平日下降 31%%，但假期结束后第一周出现回补高峰，最高单日来电 7,486 个。"
                % PF.TRUTH["hotline_oct_calls_wan"], indent=22)
    b.table([["指标", "10 月", "9 月", "环比"], ["受理量（件）", "96,284", "92,517", "+4.1%"], ["接通率", "94.6%", "95.2%", "-0.6 个百分点"],
             ["平均通话时长（秒）", "148", "151", "-3"], ["按时办结率", "97.8%", "97.1%", "+0.7 个百分点"],
             ["满意率", "93.4%", "92.8%", "+0.6 个百分点"]], col_widths=[0.4, 0.2, 0.2, 0.2], size=10)
    b.heading("二、诉求热点分析", 2)
    b.table([["排名", "诉求类别", "件数", "主要问题"],
             ["1", "住房与物业", "11,420", "电梯故障、物业收费、维修资金使用"], ["2", "市政设施与环卫", "9,873", "路灯损坏、垃圾清运、人行道破损"],
             ["3", "社会保障", "8,516", "社保补贴申领、医保异地报销"], ["4", "交通出行", "7,190", "公交线路调整、早高峰拥堵"],
             ["5", "教育", "5,342", "学区划分、培训机构退费"], ["6", "环境保护", "4,707", "夜间施工噪声、餐饮油烟"]],
            col_widths=[0.1, 0.3, 0.15, 0.45], size=10)
    b.paragraph("热点特征：一是老旧小区加装电梯与物业服务的矛盾集中出现在澜湖区、望江区；二是灵活就业人员社保补贴申领条件咨询量明显增加，"
                "已推动人社部门在一网通办页面增加预审提示；三是夜间施工噪声投诉在 10 月下旬回升，涉及两处在建工地。", indent=22)
    b.heading("三、重复来电情况", 2)
    b.paragraph("10 月重复来电（同一号码同一事项 30 日内来电 3 次及以上）共 5,970 件，涉及来电人 1,043 人。重点督办的重复来电人"
                "如下（均已建立专人联系机制，信息仅限督办使用）：", indent=22)
    rows = [["来电人", "联系电话", "近 30 日来电次数", "主要诉求", "承办单位"]]
    asks = ["小区电梯长期停运", "社保补贴申领被退回", "夜间施工噪声", "学区划分异议", "水费账单异常", "加装电梯补贴"]
    orgs = ["住房和城乡建设局", "人力资源和社会保障局", "生态环境局", "教育局", "城市管理局", "住房和城乡建设局"]
    for i, cz in enumerate(rep):
        rows.append([cz["name"], cz["phone"], str(r.randrange(3, 9)), asks[i], orgs[i]])
    b.table(rows, col_widths=[0.12, 0.2, 0.14, 0.26, 0.28], size=10, keep=[x["phone"] for x in rep] + ["人力资源和社会保障局"])
    b.heading("四、坐席质检与改进建议", 2)
    b.paragraph("本月随机抽检录音 2,400 通，平均质检得分 91.6 分。扣分集中在“首问不规范”“未使用文明用语结束语”两项。"
                "建议：一是将电梯类诉求纳入专项话术库；二是对新入职话务员增加两周跟班；三是推进重复来电人“一人一档”管理，"
                "由承办单位定期反馈处理进展。", indent=22)
    art = b.build()
    pl = [P("department", "12345 热线中心", "第 1 页 签发单位")]
    for cz in rep[:4]:
        pl.append(P("person", cz["name"], "第 2 页 重复来电人表"))
    for cz in rep[:3]:
        pl.append(P("phone", cz["phone"], "第 2 页 重复来电人表"))
    pl.append(P("organization", "人力资源和社会保障局", "重复来电人表 承办单位"))
    c.add(path, art, pl)


def run(c):
    d01_scanned_circular(c)
    d02_dengbao_report(c)
    d03_open_api_guide(c)
    d04_window_manual(c)
    d05_encrypted_credentials(c)
    d06_hotline_report(c)
