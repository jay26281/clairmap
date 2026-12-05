"""PDF（5）与图片（12）：扫描件、加密报告、合同、接口说明、渗透测试报告；终端、聊天、表格、登录页、大屏、便签、扫描件截图。"""
from __future__ import annotations

from fmtkit import images
from fmtkit.pdf import PdfBuilder

import lcb_profile as PF
from lcb_core import R, Res, P, gen, people
from lcb_util import D, TM, mob, reset_date, reset_tellers, who

CRED, ENC, S = PF.CRED, PF.ENC, PF.SYSTEMS
DOM, FULL = PF.DOM, PF.FULL


def _info(b, title, author, subject, created, **kw):
    b.info(title=title, author=author, subject=subject, keywords="澜川银行;内部资料", creator="澜川银行办公自动化",
           producer="澜川银行办公自动化 文档服务 3.2", created=created, modified=created, **kw)


# ======================================================================= 信贷审批材料扫描件（纯图片 PDF）
@gen("风险管理部/信贷审批材料扫描件_LN2026100231.pdf")
def _loan_scan(path):
    cu = PF.customers("ln2026100231", 1)[0]
    rng = R(path)
    form = ["借款人：%s　　性别：%s　　出生日期：%s" % (cu["name"], cu["gender"], cu["birth"].isoformat()),
            "身份证号：%s" % cu["id_card"], "手机号：%s" % cu["mobile"], "还款账户（借记卡）：%s" % cu["card"],
            "经营主体：澜川市%s建材经营部（个体工商户）" % cu["name"][0], "申请业务：个人经营贷款（编号 LN2026100231）",
            "申请金额：300,000 元　　期限：36 个月　　执行利率：LPR + 180BP", "贷款用途：门店装修与春节备货", "担保方式：信用 + 配偶共同还款承诺",
            "", "调查意见：借款人经营地址属实，近 12 个月流水均值 4.6 万元/月，同意提交审批。　调查人：钟磊　2026-10-21",
            "审批意见：同意，额度 30 万元，放款前落实共同还款承诺书。　审批人：彭雨晴　2026-10-23"]
    idc = ["中华人民共和国 居民身份证（复印件，仅供澜川银行办理个人经营贷款使用）", "姓名　%s" % cu["name"], "性别　%s　　民族　汉" % cu["gender"],
           "出生　%s" % cu["birth"].strftime("%Y 年 %m 月 %d 日"), "住址　%s" % cu["addr"], "公民身份号码　%s" % cu["id_card"],
           "签发机关　澜川市公安局滨江分局　　有效期限　2019.06.12-2039.06.12"]
    a1 = images.scanned_document(form, rng, fmt="jpg", title="个人经营贷款申请审批表", seal="澜川商业银行股份有限公司 风险管理部", footer="第 1 页 共 2 页", width=1000, size=22)
    a2 = images.scanned_document(idc, rng, fmt="jpg", title="借款人身份证复印件", footer="第 2 页 共 2 页", width=1000, size=22)
    b = PdfBuilder(footer=False)
    _info(b, "信贷审批材料扫描件 LN2026100231", "钟磊", "个人经营贷审批材料", D(2026, 10, 23, 17, 5))
    b.image_page(a1.data, ocr_text=a1.meta["ocr_lines"], ocr_layer=False)
    b.image_page(a2.data, ocr_text=a2.meta["ocr_lines"], ocr_layer=False)
    art = b.build()
    ocr = a1.meta["ocr_lines"] + a2.meta["ocr_lines"]
    pl = [P("person", cu["name"], "第 1 页扫描图（OCR）"), P("id_card", cu["id_card"], "第 1 页扫描图（OCR）"),
          P("phone", cu["mobile"], "第 1 页扫描图（OCR）"), P("bank_card", cu["card"], "第 1 页扫描图（OCR）"),
          P("person", "钟磊", "第 1 页扫描图（OCR）"), P("person", "彭雨晴", "第 1 页扫描图（OCR）"),
          P("organization", "澜川商业银行股份有限公司", "第 1 页印章（OCR）")]
    return Res(art, pl, ocr=ocr, pages=b.page_count)


# ======================================================================= 三季度可疑交易报告（AES 加密）
@gen("合规部/2026年第三季度可疑交易报告.pdf")
def _sar_pdf(path):
    cs = PF.customers("sar_q3", 4)
    co = PF.companies("sar_q3", 1)[0]
    b = PdfBuilder()
    _info(b, "2026 年第三季度可疑交易报告", "潘欣怡", "可疑交易报告汇总", D(2026, 10, 25, 11, 0))
    b.heading("澜川商业银行 2026 年第三季度可疑交易报告", 1)
    b.paragraph("报送单位：澜川商业银行股份有限公司合规部　　报告期：2026 年 7 月 1 日至 9 月 30 日　　编制：反洗钱分析师 潘欣怡　　复核：反洗钱岗 袁志国", size=10)
    b.heading("一、总体情况", 2)
    b.paragraph("本季度反洗钱监测系统共产生预警 1,284 条，经人工甄别后确认可疑 63 笔，较上季度增加 9 笔。其中按规则分布，分散转入集中转出占 24 笔，"
                "大额现金交易异常占 17 笔，快进快出占 12 笔，其余 10 笔来自网点员工的人工上报。63 笔中已向监管机构反洗钱监测分析中心提交 58 笔，"
                "另 5 笔因证据材料补充在 10 月初完成提交。", size=10.5, indent=21)
    b.table([["规则类别", "确认笔数", "上季度", "变化"], ["分散转入集中转出", "24", "17", "+7"], ["大额现金异常", "17", "21", "-4"], ["快进快出", "12", "9", "+3"],
             ["人工上报", "10", "7", "+3"]], col_widths=[170, 80, 80, 80], size=10)
    b.heading("二、重点案例", 2)
    c0, c1, c2 = cs[0], cs[1], cs[2]
    b.paragraph("案例一（城东支行）：客户 %s，身份证号 %s，手机号 %s，借记卡 %s。该客户 9 月 3 日至 9 月 14 日账户收到 31 笔来自不同个人的转入，"
                "合计 28.4 万元，随后在 9 月 15 日分两笔转给同一自然人，疑似为他人代收款项。" % (c0["name"], c0["id_card"], c0["mobile"], c0["card"]),
                size=10.5, indent=21, keep=[c0["id_card"], c0["card"], c0["mobile"]])
    b.paragraph("案例二（港区支行）：客户 %s，身份证号 %s，借记卡 %s，手机号 %s。账户长期无交易，9 月 22 日当日收到境外汇入 39 万元并立即以现金方式支取 20 万元，"
                "客户无法说明资金来源，网点已按规定上报。" % (c1["name"], c1["id_card"], c1["card"], c1["mobile"]),
                size=10.5, indent=21, keep=[c1["id_card"], c1["card"], c1["mobile"]])
    b.paragraph("案例三（高新区支行）：客户 %s，身份证号 %s，手机号 %s，借记卡 %s，在 8 月开立账户后 20 天内完成 14 笔快进快出，资金主要流向 %s（统一社会信用代码 %s）。"
                % (c2["name"], c2["id_card"], c2["mobile"], c2["card"], co["name"], co["uscc"]),
                size=10.5, indent=21, keep=[c2["id_card"], c2["card"], c2["mobile"], co["uscc"], co["name"]])
    c3 = cs[3]
    b.paragraph("案例四（清河支行）：客户 %s，身份证号 %s，手机号 %s，借记卡 %s。该客户为在校学生的账户在 9 月内集中收到 22 笔小额转入后即时转出至同一收款人，"
                "账户余额长期接近零，疑似被用于过渡资金，清河支行已人工上报并限制非柜面交易。" % (c3["name"], c3["id_card"], c3["mobile"], c3["card"]),
                size=10.5, indent=21, keep=[c3["id_card"], c3["card"], c3["mobile"]])
    b.page()
    b.heading("三、各支行报送情况（附表）", 2)
    b.table([["支行", "预警条数", "确认可疑", "已报送", "平均甄别时长"], ["澜川分行营业部", "246", "9", "9", "1.8 天"], ["城东支行", "198", "11", "11", "2.4 天"], ["城西支行", "176", "7", "5", "2.1 天"],
             ["高新区支行", "211", "12", "10", "2.9 天"], ["滨江支行", "152", "6", "6", "1.6 天"], ["港区支行", "143", "10", "10", "3.2 天"], ["清河支行", "88", "4", "4", "1.5 天"], ["临江支行", "70", "4", "3", "2.7 天"]],
             col_widths=[120, 70, 70, 70, 90], size=10)
    b.paragraph("城东、高新区两支行确认笔数偏多（分别为 11 笔与 12 笔），主要来自一个外贸商户集中收款的账户群；港区支行平均甄别时长最长（3.2 天），"
                "原因是三名客户经理轮岗，案例交接不及时。合规部已要求高新区与港区两家支行在 11 月前补齐岗位交接清单。", size=10.5, indent=21)
    b.heading("四、数据质量说明", 2)
    b.paragraph("本季度可疑交易报告的数据取自反洗钱监测系统和柜面系统。抽查 12 笔报告发现 2 笔的对手账户信息缺少开户行名称，已由经办网点补充；另有 1 笔的交易时间与"
                "核心系统记账时间相差一天，经核对为跨日挂账所致。后续将在报送前增加对手信息完整性校验。", size=10.5, indent=21)
    b.heading("五、后续措施", 2)
    b.paragraph("对上述案例涉及的账户，已分别采取限制非柜面交易、提高风险等级、加强回访等措施。合规部将在 11 月中旬组织对分散转入集中转出规则的阈值复核，"
                "并把本季度新增的 6 类客户行为特征加入监测模型。本报告仅限合规部及分管行领导阅读，按保密要求使用口令加密，口令由潘欣怡通过项目群单独告知。", size=10.5, indent=21)
    art = b.build(user_password=ENC["pdf_aml"], encryption="aes128")
    pl = [P("person", c0["name"], "案例一"), P("id_card", c0["id_card"], "案例一"), P("phone", c0["mobile"], "案例一"), P("bank_card", c0["card"], "案例一"),
          P("person", c1["name"], "案例二"), P("id_card", c1["id_card"], "案例二"), P("bank_card", c1["card"], "案例二"),
          P("id_card", c2["id_card"], "案例三"), P("phone", c2["mobile"], "案例三"), P("organization", co["name"], "案例三"), P("uscc", co["uscc"], "案例三"),
          P("person", c3["name"], "案例四"), P("id_card", c3["id_card"], "案例四"), P("phone", c3["mobile"], "案例四"), P("bank_card", c3["card"], "案例四"),
          P("department", "合规部", "报送单位"), P("business_system", "反洗钱监测系统", "总体情况")] + people(["潘欣怡", "袁志国"], "报送单位")
    return Res(art, pl, password=ENC["pdf_aml"], pages=b.page_count)


# ======================================================================= ATM 运维外包服务合同（含附件，URI 链接）
@gen("运行管理部/ATM运维外包服务合同（含附件）.pdf")
def _atm_contract(path):
    ht = PF.PARTNERS["HT"]
    portal = "https://atm-portal.%s/service/lanchuan" % ht["domain"]
    b = PdfBuilder()
    _info(b, "ATM 第三方运维外包服务合同", "运行管理部", "ATM 运维外包", D(2026, 3, 18, 10, 0))
    b.heading("ATM 与自助设备第三方运维外包服务合同", 1)
    b.paragraph("合同编号：LCB-OPS-2026-0318　　签订日期：2026 年 3 月 18 日　　签订地点：澜川市滨江区", size=10)
    b.paragraph("甲方：%s　统一社会信用代码：%s　住所：%s　授权代表：黄建文（运行管理部总经理）" % (FULL, PF.USCC, PF.HQ_ADDR), size=10.5, keep=[PF.USCC])
    b.paragraph("乙方：%s　统一社会信用代码：%s　授权代表：%s（%s）　联系电话：%s" % (ht["name"], ht["uscc"], ht["contacts"][0]["name"], ht["contacts"][0]["title"],
                                                           ht["contacts"][0]["mobile"]), size=10.5, keep=[ht["uscc"], ht["contacts"][0]["mobile"]])
    b.heading("第一条 服务范围", 2)
    b.paragraph("乙方为甲方位于澜川市辖区内的 58 台 ATM、12 台智能柜员机及配套的现金清分设备提供运行维护服务，内容包括：日常巡检、故障报修与现场处理、"
                "软件补丁与参数下发、电子日志回收、钞箱与吞卡处理协助，以及每季度一次的预防性维护。清机加钞由甲方安全保卫部与押运单位负责，不在本合同范围内。", size=10.5, indent=21)
    b.heading("第二条 服务水平", 2)
    b.paragraph("城区网点设备故障乙方应在 2 小时内响应、4 小时内到场；郊县网点应在 3 小时内响应、6 小时内到场。全年设备在线率不低于 98.5%，"
                "低于该指标的，每低 0.1 个百分点乙方向甲方支付当季服务费 0.5% 的违约金。参数下发必须经甲方 ATM 管理员书面审核，且分批执行，首批不超过 3 台。", size=10.5, indent=21)
    b.heading("第三条 费用与结算", 2)
    b.paragraph("本合同服务期自 2026 年 4 月 1 日至 2027 年 3 月 31 日，年度服务费 186 万元（含税），按季度支付，每季度末甲方在核对服务报告和在线率统计后 15 个工作日内付款。", size=10.5, indent=21)
    b.heading("第四条 信息安全与保密", 2)
    b.paragraph("乙方不得留存、复制或外传设备中的持卡人信息、交易流水与电子日志；确需带离现场分析的，应事先取得甲方书面同意并在分析完成后销毁。乙方远程维护只能通过甲方"
                "指定的 VPN 通道，账号按附件三管理，不得转借他人。乙方人员离职时应在 3 个工作日内通知甲方回收账号。", size=10.5, indent=21)
    b.paragraph("乙方在线服务门户地址：", size=10.5)
    b.link(text=portal, uri=portal)
    b.heading("第五条 备件与耗材", 2)
    b.paragraph("日常维护所需的凭条纸、色带等耗材由甲方提供；更换的故障部件由乙方负责，更换件应为原厂或经甲方认可的同等规格部件，旧件由乙方带回处置前须经现场人员确认不含任何存储介质。"
                "涉及读卡器、密码键盘等安全部件的更换，必须由甲方 ATM 管理员到场见证并留存更换记录。", size=10.5, indent=21)
    b.heading("第六条 违约责任", 2)
    b.paragraph("乙方未按约定时限响应或到场的，每次按 500 元向甲方支付违约金；因乙方操作失误造成设备停机超过 4 小时或造成客户资金损失的，乙方应当承担相应损失，"
                "并在 5 个工作日内向甲方提交书面分析报告。甲方延迟付款超过 30 日的，每日按应付款项的万分之三向乙方支付滞纳金。", size=10.5, indent=21)
    b.heading("第七条 争议解决与其他", 2)
    b.paragraph("因本合同引起的争议，双方先协商解决；协商不成的，提交甲方所在地人民法院诉讼解决。本合同一式四份，双方各执两份，自双方盖章之日起生效。"
                "附件一至附件四与正文具有同等效力，其中附件三涉及远程维护账号，双方各自保管，不得向第三方披露。", size=10.5, indent=21)
    b.page()
    b.heading("附件三：远程维护账号交付清单", 2)
    b.paragraph("经甲乙双方确认，甲方向乙方交付下列远程维护账号，仅限 ATM 前置系统与监控代理的维护使用：", size=10.5)
    b.paragraph("1．ATM 监控代理维护账号：htmaint，初始口令 %s，允许来源网段 10.12.241.0/24，每日 09:00 至 18:00 开放。" % CRED["atm_vendor"], size=10.5, keep=[CRED["atm_vendor"]])
    b.paragraph("2．电子日志上传 FTP 账号：ejup，服务器 10.12.31.20，只允许写入 /ej/daily/ 目录。口令由乙方首次登录后自行修改。", size=10.5)
    b.paragraph("3．乙方现场工程师秦朗（手机 %s）与服务经理熊伟为账号责任人，账号变更须由责任人以书面形式向甲方 ATM 管理员谢玲申请。" % ht["contacts"][1]["mobile"],
                size=10.5, keep=[ht["contacts"][1]["mobile"]])
    b.paragraph("甲方（盖章）：%s　　乙方（盖章）：%s" % (PF.SHORT, ht["short"]), size=10.5)
    art = b.build()
    pl = [P("credential", CRED["atm_vendor"], "附件三第 1 条", "恒通 ATM 远程维护账号"), P("account", "htmaint", "附件三第 1 条"), P("account", "ejup", "附件三第 2 条"),
          P("ip", "10.12.31.20", "附件三第 2 条"), P("cidr", "10.12.241.0/24", "附件三第 1 条"), P("url", portal, "第四条 链接注释与正文"),
          P("domain", "atm-portal." + ht["domain"], "第四条"), P("uscc", PF.USCC, "甲方信息"), P("uscc", ht["uscc"], "乙方信息"),
          P("phone", ht["contacts"][0]["mobile"], "乙方信息"), P("phone", ht["contacts"][1]["mobile"], "附件三第 3 条"),
          P("organization", ht["name"], "乙方信息"), P("business_system", "ATM 前置系统", "附件三"), P("department", "运行管理部", "甲方授权代表")] + \
         people(["黄建文", "谢玲"], "正文") + [P("person", ht["contacts"][0]["name"], "乙方信息"), P("person", ht["contacts"][1]["name"], "附件三第 3 条")]
    return Res(art, pl, pages=b.page_count)


# ======================================================================= EAST 5.0 报送接口说明（Launch + URI + UNC）
@gen("合规部/监管报送接口说明（EAST 5.0）.pdf")
def _east_pdf(path):
    rg = S["REGRPT"]
    unc = "\\\\fs01.%s\\报送\\EastClient\\EastSubmit.exe" % DOM
    api = "https://regrpt.%s/east/api/v5/submit" % DOM
    b = PdfBuilder()
    _info(b, "监管报送接口说明（EAST 5.0）", "于涛", "EAST 5.0 报送", D(2026, 9, 15, 14, 0))
    b.heading("EAST 5.0 监管数据报送接口说明", 1)
    b.paragraph("文档版本：v1.4　　编写：监管报送岗 于涛　　适用系统：监管报送平台（%s）" % rg["domain"], size=10)
    b.heading("一、报送流程", 2)
    b.paragraph("EAST 5.0 要求银行每月 15 日前报送上月末的明细数据，包括账户、交易、客户、授信与担保等 12 张主表。本行的数据由数据仓库按月出数，"
                "经监管报送平台做格式与逻辑校验，再通过报送前置机上传到监管机构的报送入口。校验失败的记录会生成差错报告，差错报告由于涛负责核对，"
                "确认原因后退回业务部门更正。", size=10.5, indent=21)
    b.paragraph("报送分三个节点：每月 3 日数据仓库出数；每月 8 日完成内部校验；每月 12 日正式上传并取得回执。遇节假日顺延，回执需要在 OA 中归档。", size=10.5, indent=21)
    b.heading("二、接口与客户端", 2)
    b.paragraph("上传接口采用 HTTPS 与 JSON 报文，地址为：", size=10.5)
    b.link(text=api, uri=api)
    b.paragraph("报送客户端 EastSubmit 放在运维共享盘，日常报送操作由监管报送岗于涛在报送前置机上执行。点击下面的链接可以直接启动共享盘上的客户端：", size=10.5)
    b.launch(text="启动报送客户端 EastSubmit.exe", path=unc)
    b.heading("三、报送前置机", 2)
    b.paragraph("报送前置机地址 %s，账号 east_sub，口令 East#Sub2026。该账号仅用于运行报送客户端，不得登录后进行其他操作；口令按季度更换，"
                "由于涛（监管报送岗）与信息科技部系统运维组共同保管。" % rg["app"][0],
                size=10.5, indent=21, keep=["East#Sub2026"])
    b.page()
    b.heading("四、报送主表清单", 2)
    b.table([["序号", "主表", "数据来源系统", "报送频率"], ["1", "机构信息表", "总行办公室维护", "月"], ["2", "客户信息表", "数据仓库客户宽表", "月"], ["3", "账户信息表", "核心账务系统", "月"],
             ["4", "交易明细表", "核心账务系统 / 支付清算前置", "月"], ["5", "贷款合同表", "信贷管理系统", "月"], ["6", "担保信息表", "信贷管理系统", "月"], ["7", "对公存款表", "核心账务系统", "月"],
             ["8", "个人存款表", "核心账务系统", "月"], ["9", "银行卡表", "个人网银与卡系统", "月"], ["10", "抵质押物表", "信贷管理系统", "月"],
             ["11", "表外授信业务表", "信贷管理系统", "月"], ["12", "资金交易表", "核心账务系统 / 支付清算前置", "月"]], col_widths=[40, 120, 190, 60], size=9.5)
    b.paragraph("其中交易明细表数据量最大，单月约 2,300 万条，数据仓库按日分批出数后合并，避免月初集中加工影响联机查询。", size=10.5, indent=21)
    b.heading("五、差错处理", 2)
    b.table([["差错类型", "常见原因", "处理方式", "责任部门"], ["主键重复", "同一账户当月多次开立", "核对开户流水，保留有效记录", "运行管理部"],
             ["金额不平", "科目余额与明细合计不一致", "对账后重新出数", "计划财务部"], ["代码值非法", "字典值未按 EAST 5.0 更新", "更新代码映射表", "信息科技部"],
             ["必填项为空", "客户证件信息缺失", "客户经理补录", "零售银行部 / 公司银行部"]], col_widths=[80, 150, 140, 90], size=9.5)
    art = b.build()
    pl = [P("credential", "East#Sub2026", "第三节"), P("account", "east_sub", "第三节"), P("ip", rg["app"][0], "第三节"), P("url", api, "第二节 链接注释与正文"),
          P("url", unc, "第二节 Launch 动作"), P("host", rg["domain"], "文档头部"), P("host", "fs01." + DOM, "Launch 动作"),
          P("business_system", "监管报送平台", "文档头部"), P("department", "计划财务部", "第四节表格"), P("person", "于涛", "文档头部")]
    return Res(art, pl, pages=b.page_count)


# ======================================================================= 手机银行渗透测试报告（URI 链接）
@gen("信息科技部/安全/手机银行渗透测试报告（鼎安安全）.pdf")
def _pentest_pdf(path):
    da = PF.PARTNERS["DA"]
    api = "https://mbank-api.%s/v5/account/queryBalance" % DOM
    report = "https://report.%s/lanchuan/mbank-2026q4" % da["domain"]
    b = PdfBuilder()
    _info(b, "手机银行渗透测试报告", "薛宁", "渗透测试", D(2026, 10, 30, 16, 0))
    b.heading("澜川银行手机银行 4.9 版本渗透测试报告", 1)
    b.paragraph("测试单位：%s　　测试人员：薛宁（高级测评工程师）　　委托方：澜川商业银行信息科技部　　测试窗口：2026 年 10 月 19 日至 10 月 27 日" % da["name"], size=10)
    b.heading("一、测试范围与方法", 2)
    b.paragraph("测试对象为手机银行 4.9 版本的 iOS 与 Android 客户端、移动端接入网关（mbank-api）和后端业务接口，不含核心账务系统。测试在预生产环境进行，"
                "采用黑盒加灰盒结合的方式：客户端静态分析、动态调试、接口重放与参数篡改、认证与会话管理测试。测试期间使用委托方提供的测试账号 mbtest01，"
                "测试口令 Mb#Test2026，绑定测试手机号，未接触真实客户数据。", size=10.5, indent=21, keep=["Mb#Test2026"])
    b.heading("二、漏洞汇总", 2)
    b.table([["编号", "漏洞名称", "风险等级", "影响接口", "状态"], ["MB-01", "水平越权查询他人账户余额", "高危", "/v5/account/queryBalance", "已修复待复测"],
             ["MB-02", "短信验证码可被爆破", "高危", "/v5/auth/verifySms", "整改中"], ["MB-03", "客户端日志含手机号明文", "中危", "客户端本地日志", "已修复"],
             ["MB-04", "管理后台存在弱口令", "高危", "ops-console", "已修复"], ["MB-05", "转账接口缺少防重放校验", "中危", "/v5/transfer/submit", "整改中"]],
             col_widths=[45, 150, 55, 140, 80], size=9.5)
    b.page()
    b.heading("三、漏洞详情（节选）", 2)
    b.paragraph("MB-01 水平越权：登录测试账号后，将请求参数 acctNo 改为其他测试账号的编号，接口返回了该账号的余额，说明服务端只校验了会话是否有效，没有校验账号归属。"
                "受影响接口：", size=10.5, indent=21)
    b.link(text=api, uri=api)
    b.paragraph("MB-04 弱口令：移动端运营后台 ops-console 存在账号 opsadmin，口令为 Admin@2026，测试人员使用字典在第 3 次尝试时成功登录，进入后可以查看全部运营配置。"
                "建议立即更换口令并启用二次验证。", size=10.5, indent=21, keep=["Admin@2026"])
    b.paragraph("MB-02 验证码爆破：验证码为 6 位数字，有效期 10 分钟，服务端未限制尝试次数。测试使用同一会话在 4 分钟内遍历了 12 万个验证码。建议限制每个手机号 5 次/10 分钟，"
                "并在连续失败后锁定验证码。", size=10.5, indent=21)
    b.heading("四、测试环境与工具", 2)
    b.table([["类别", "名称 / 版本", "用途"], ["代理抓包", "拦截代理（开源）2023.9", "接口重放与参数篡改"], ["动态调试", "动态插桩框架 16.1", "绕过客户端证书校验与越狱检测"],
             ["静态分析", "反编译与反汇编工具", "客户端反编译与字符串分析"], ["字典与爆破", "自编脚本 + 常见口令字典", "弱口令与验证码爆破"]], col_widths=[80, 160, 170], size=10)
    b.heading("五、整改建议与复测", 2)
    b.paragraph("建议信息科技部渠道开发组优先处理三项高危漏洞，并在 11 月 15 日前提交修复说明，我方将在收到说明后 5 个工作日内完成复测。完整的技术细节与复现步骤请从下面的门户下载"
                "（需要使用委托方分配的访问码）：", size=10.5, indent=21)
    b.link(text=report, uri=report)
    art = b.build()
    pl = [P("credential", "Mb#Test2026", "第一节"), P("account", "mbtest01", "第一节"), P("credential", "Admin@2026", "MB-04 弱口令"), P("account", "opsadmin", "MB-04 弱口令"),
          P("url", api, "MB-01 链接注释与正文"), P("url", report, "第四节 链接注释"), P("host", "mbank-api." + DOM, "测试范围与 MB-01 URL"),
          P("organization", da["name"], "文档头部"), P("business_system", "手机银行", "标题"), P("department", "信息科技部", "文档头部"), P("person", "薛宁", "文档头部")]
    return Res(art, pl, pages=b.page_count)


# ======================================================================= 图片
def _img(art, pl):
    return Res(art, pl, ocr=art.meta["ocr_lines"])


@gen("截图/DBA终端_sqlplus以SYS登录.png")
def _sys_login(path):
    core = S["CORE"]
    cmd = "sqlplus sys/%s@//%s:1521/COREDB as sysdba" % (CRED["core_sys"], core["db_scan"])
    art = images.terminal_screenshot([
        ("[hewenbin@bastion-jump ~]$ ", "ssh oracle@%s" % core["db_hosts"][0], ["Last login: Sat Oct 17 21:41:52 2026 from 10.12.1.20"]),
        ("[oracle@coredb01 ~]$ ", cmd, ["", "SQL*Plus: Release 19.0.0.0.0 - Production on Sat Oct 17 21:43:10 2026", "Connected to:",
                                      "Oracle Database 19c Enterprise Edition Release 19.0.0.0.0 - Production"]),
        ("SQL> ", "select name, open_mode, database_role from v$database;", ["NAME      OPEN_MODE            DATABASE_ROLE", "--------- -------------------- ----------------",
                                                                            "COREDB    READ WRITE           PRIMARY"]),
        ("SQL> ", "alter system archive log current;", ["System altered."]),
    ], title="hewenbin@bastion-jump: ~", theme="linux", width=1500, size=15, min_rows=16)
    pl = [P("credential", CRED["core_sys"], "命令行 sqlplus 连接串", "与堡垒机会话 BR-20261017-0033 一致"),
          P("account", "sys", "命令行 sqlplus 连接串"), P("ip", core["db_hosts"][0], "ssh 命令"),
          P("host", core["db_scan"], "命令行 sqlplus 连接串"), P("host", "coredb01", "提示符"), P("account", "hewenbin", "提示符"), P("ip", "10.12.1.20", "登录来源")]
    return _img(art, pl)


@gen("截图/运维群聊天记录_20261017.png")
def _ops_chat(path):
    core = S["CORE"]
    art = images.chat_screenshot([
        ("陈立", "2026-10-17 20:12", "各位注意，20:30 开始切换演练，先停核心批量。", False),
        ("何文斌", "2026-10-17 20:14", "灾备库是 %s 和 %s 对吧？" % (PF.DR["db"][0], PF.DR["db"][1]), True),
        ("陈立", "2026-10-17 20:15", "对。应用账号 core_app 口令 %s，你们验证联机的时候用。" % CRED["core_app"], False),
        ("许嘉宁", "2026-10-17 20:16", "收到，我在灾备应用节点 %s 上等切换完成。" % PF.DR["app"][0], False),
        ("林海涛", "2026-10-17 20:20", "口令发群里不太合适，演练完了都改掉。", False),
        ("陈立", "2026-10-17 20:21", "好，演练结束后统一轮换。", False),
    ], title="灾备演练运维值班群(12)", width=900, show_self_nick=True)
    pl = [P("credential", CRED["core_app"], "第 3 条消息", "与交接文档批注、application.properties 一致"), P("account", "core_app", "第 3 条消息"),
          P("ip", PF.DR["db"][0], "第 2 条消息"), P("ip", PF.DR["db"][1], "第 2 条消息"), P("ip", PF.DR["app"][0], "第 4 条消息")] + \
         people(["陈立", "何文斌", "许嘉宁", "林海涛"], "聊天昵称")
    return _img(art, pl)


@gen("截图/反洗钱项目群_报告打开口令.png")
def _aml_chat(path):
    art = images.chat_screenshot([
        ("潘欣怡", "2026-10-25 11:20", "三季度可疑交易报告我加密好了，放在合规部共享目录。", False),
        ("曾海燕", "2026-10-25 11:22", "打开口令呢？", True),
        ("潘欣怡", "2026-10-25 11:23", "口令是 %s，别转发到别的群。" % ENC["pdf_aml"], False),
        ("袁志国", "2026-10-25 11:25", "收到，我对一下案例二的金额。", False),
    ], title="反洗钱项目组(6)", width=860, show_self_nick=True)
    pl = [P("credential", ENC["pdf_aml"], "第 3 条消息", "用于打开 合规部/2026年第三季度可疑交易报告.pdf")] + people(["潘欣怡", "曾海燕", "袁志国"], "聊天昵称")
    return _img(art, pl)


@gen("截图/柜员口令重置表_Excel截图.png")
def _teller_shot(path):
    ts = reset_tellers()[:6]                     # 与重置记录 xlsx 的前 6 行同一批柜员、同一套列
    rows = [["柜员号", "姓名", "所属网点", "重置日期", "初始口令", "经办人", "复核人"]]
    for i, t in enumerate(ts):
        rows.append([t["no"], t["name"], t["branch"], reset_date(i).isoformat(), CRED["teller_default"], "马超", "刘婷"])
    art = images.table_screenshot(rows, style="excel", filename="柜员默认口令重置记录_2026年10月.xlsx", sheet_name="10月重置", fmt="png")
    pl = [P("credential", CRED["teller_default"], "E2:E7 初始口令列", "柜员默认初始口令"),
          P("account", ts[0]["no"], "A2 柜员号"), P("person", ts[0]["name"], "B2 姓名"),
          P("account", ts[3]["no"], "A5 柜员号"), P("person", ts[3]["name"], "B5 姓名"),
          P("person", "刘婷", "G 列复核人"), P("person", "马超", "F 列经办人")]
    return _img(art, pl)


@gen("截图/ATM加钞钥匙交接单_扫描件.jpg")
def _key_scan(path):
    rng = R(path)
    lg, wy = who("陆刚"), who("汪洋")
    lines = ["交接日期：2026 年 10 月 16 日 17:30", "交接事项：城东支行、高新区支行 ATM 加钞间钥匙及密码锁交接",
             "交出人：陆刚（安全保卫部主管）　手机 %s" % lg["mobile"], "接收人：汪洋（加钞押运调度员）　手机 %s" % wy["mobile"],
             "钥匙清单：加钞间门钥匙 4 把（编号 JY-0412 至 JY-0415）；钞箱锁钥匙 12 把", "密码锁临时码：604827（有效至 10 月 23 日，到期自动失效）",
             "说明：临时码用于灾备演练周末双人加钞，使用后须在登记簿上签字；钥匙不得带离押运车辆。",
             "", "交出人签字：陆刚　　接收人签字：汪洋　　监交人：黄建文"]
    art = images.scanned_document(lines, rng, fmt="jpg", title="ATM 加钞钥匙与密码交接单", seal="澜川商业银行股份有限公司 安全保卫部", footer="第 1 页 共 1 页", width=1000, size=22)
    pl = [P("credential", "604827", "密码锁临时码", "加钞间密码锁临时码"), P("phone", lg["mobile"], "交出人"), P("phone", wy["mobile"], "接收人"),
          P("person", "陆刚", "交接单"), P("person", "汪洋", "交接单"), P("person", "黄建文", "监交人"), P("department", "安全保卫部", "印章")]
    return _img(art, pl)


@gen("截图/ATM监控平台登录页.jpg")
def _atm_login(path):
    ht = PF.PARTNERS["HT"]
    art = images.login_screen("ATM 远程监控与维护平台", "htmaint", CRED["atm_vendor"], password_masked=False, url="https://atm-portal.%s/login" % ht["domain"],
                              subtitle="Terminal Remote Maintenance", org=ht["name"], captcha="M4T9", remember=True, fmt="jpg")
    pl = [P("credential", CRED["atm_vendor"], "密码框（明文显示）", "恒通 ATM 远程维护账号"), P("account", "htmaint", "用户名框"),
          P("url", "https://atm-portal.%s/login" % ht["domain"], "浏览器地址栏"), P("organization", ht["name"], "页脚")]
    return _img(art, pl)


@gen("截图/ATM监控大屏_20261017.webp")
def _atm_board(path):
    art = images.dashboard_screenshot("澜川银行 ATM 运行监控", [
        {"title": "ATM 在线率", "value": "97.4", "unit": "%", "series": [98.9, 98.6, 98.8, 97.9, 97.4], "status": "warn", "note": "离线 3 台：LCB-ATM1017 等"},
        {"title": "今日交易笔数", "value": 8421, "unit": "笔", "series": [520, 1480, 2210, 3050, 4100, 5300, 6900, 8421], "kind": "bar",
         "labels": ["08:00", "10:00", "12:00", "14:00"]},
        {"title": "吞卡告警", "value": 2, "unit": "条", "status": "crit", "note": ["%s %s" % (PF.ATMS[1022]["tid"], PF.ATMS[1022]["branch"]),
                                                                                    "%s %s" % (PF.ATMS[1039]["tid"], PF.ATMS[1039]["branch"])]},
        {"title": "前置机 atmp01", "value": "10.12.31.11", "unit": "", "status": "ok", "note": ["SNMP 团体字 %s" % CRED["snmp_ro"], "心跳正常 20s"]},
        {"title": "钞箱低位", "value": 5, "unit": "台", "status": "warn", "note": "低于 15% 阈值，已通知押运"},
        {"title": "电子日志回传", "value": "96", "unit": "%", "series": [91, 93, 95, 96], "status": "ok"},
    ], subtitle="运行管理部 ATM 管理组", dt=D(2026, 10, 17, 20, 35), fmt="webp", cols=3)
    pl = [P("credential", CRED["snmp_ro"], "前置机面板说明", "监控 SNMP 只读团体字"), P("ip", "10.12.31.11", "前置机面板"), P("department", "运行管理部", "副标题")]
    return _img(art, pl)


@gen("截图/工位便签_访客WiFi与打印机.tif")
def _sticky(path):
    art = images.render_text(["访客 Wi-Fi：LCB-Guest", "访客口令：Guest@2026", "", "三楼打印机管理页 10.12.100.45", "管理员 admin / Admin1234", "（出厂口令一直没改，等信息科技部通知）",
                              "", "卢婷 分机 %s" % who("卢婷")["ext"]], fmt="tif", width=760, size=24, fg=(70, 52, 8), bg=(255, 244, 168))
    pl = [P("credential", "Guest@2026", "便签第 2 行"), P("credential", "Admin1234", "便签第 5 行"), P("ip", "10.12.100.45", "便签第 4 行"),
          P("account", "admin", "便签第 5 行"), P("person", "卢婷", "便签末行")]
    return _img(art, pl)


@gen("截图/堡垒机资源授权列表.gif")
def _bastion_list(path):
    rows = [["资源名称", "资源地址", "协议", "授权账号", "授权用户数", "最近登录"],
            ["coreapp01", "10.12.10.11", "SSH", "root", "6", "2026-10-17 21:05"], ["coreapp02", "10.12.10.12", "SSH", "root", "6", "2026-10-17 21:07"],
            ["coredb01", "10.12.20.11", "SSH", "oracle", "4", "2026-10-17 21:42"], ["coredb-scan", "coredb-scan.lanchuan-bank.example", "SQL", "sys", "5", "2026-10-17 21:43"],
            ["payfe01", "10.12.30.11", "SSH", "root", "3", "2026-10-17 02:10"], ["atmp01", "10.12.31.11", "RDP", "administrator", "4", "2026-10-16 15:20"],
            ["gp-master", "10.12.22.11", "SSH", "gpadmin", "3", "2026-10-15 10:02"]]
    art = images.table_screenshot(rows, title="运维堡垒机 · 资源授权列表（审计取证截图 2026-11-18）",
                                  footer="筛选：特权账号　共 7 条（全量 412 条见审计导出清单） 第 1/1 页", fmt="gif")
    pl = [P("host", "coreapp01", "第 1 行"), P("ip", "10.12.10.11", "第 1 行"), P("account", "root", "授权账号列"), P("account", "sys", "第 4 行"),
          P("ip", "10.12.20.11", "第 3 行"), P("ip", "10.12.30.11", "第 5 行"), P("account", "gpadmin", "第 7 行"), P("business_system", "运维堡垒机", "标题")]
    return _img(art, pl)


@gen("截图/柜面终端_cmd连接ATM库.bmp")
def _cmd_atm(path):
    rows = [("%s    %s     2026-10-16 15:41:%02d.000" % (PF.ATMS[no]["tid"], PF.ATMS[no]["branch_no"], 7 + i * 5)) for i, no in enumerate((1001, 1002, 1003))]
    art = images.terminal_screenshot([
        ("C:\\Users\\tlr_support>", "sqlcmd -S 10.12.21.71 -U sa -P %s -d ATMDB" % CRED["atmp_sa"], ["1> select top 3 TermNo, BranchNo, LastHeartbeat from T_Terminal;", "2> go",
                                                                                                    "TermNo         BranchNo LastHeartbeat",
                                                                                                    "-------------- -------- -----------------------"] + rows + ["(3 rows affected)"]),
        ("C:\\Users\\tlr_support>", None, None)], theme="cmd", width=1100, size=15, min_rows=14, fmt="bmp")
    pl = [P("credential", CRED["atmp_sa"], "sqlcmd 命令行 -P 参数", "sa 弱口令，等保整改项 F-01"), P("account", "sa", "sqlcmd 命令行 -U 参数"),
          P("ip", "10.12.21.71", "sqlcmd 命令行 -S 参数"),
          P("account", PF.ATMS[1001]["tid"], "查询结果第 1 行 终端号", "终端号，非主机名"), P("account", "tlr_support", "提示符")]
    return _img(art, pl)


@gen("截图/网银后台_用户管理.png")
def _ebank_users(path):
    cs = PF.customers("ebank_admin_users", 8)
    rows = [["客户号", "姓名", "手机号", "证件号码", "注册时间", "状态"]]
    for c in cs:
        rows.append([c["no"], c["name"], c["mobile"], c["id_card"], "2026-10-%02d" % (1 + len(rows) * 2), "正常"])
    art = images.table_screenshot(rows, title="个人网银运营后台 · 用户管理", footer="共 3,512,046 条  第 1/439,006 页", fmt="png")
    pl = []
    for i in (0, 2, 5):
        pl += [P("person", cs[i]["name"], "第 %d 行" % (i + 1)), P("phone", cs[i]["mobile"], "第 %d 行" % (i + 1)), P("id_card", cs[i]["id_card"], "第 %d 行" % (i + 1))]
    return _img(art, pl)


@gen("截图/恒通工程师远程协助沟通.png")
def _ht_chat(path):
    art = images.chat_screenshot([
        ("秦朗", "2026-10-19 10:05", "谢姐，ATM1017 的参数我得上去看下，VPN 你这边把我的地址放通了吗？", False),
        ("谢玲", "2026-10-19 10:06", "放通了，接入点是 wg.%s，端口 51820。" % DOM, True),
        ("秦朗", "2026-10-19 10:07", "好的。前置库的只读账号还是 atmp_ro 吗？口令我忘了。", False),
        ("谢玲", "2026-10-19 10:08", "是的，口令 %s，只能查，不要改任何配置表；用完告诉我，月底按工单回收。" % CRED["atmp_ro"], True),
        ("秦朗", "2026-10-19 10:09", "明白，我连上去看完就断开。", False),
    ], title="秦朗（恒通自助）", width=900, show_self_nick=True)
    pl = [P("host", "wg." + DOM, "第 2 条消息"), P("account", "atmp_ro", "第 3 条消息", "与数据库账号权限清单一致"),
          P("credential", CRED["atmp_ro"], "第 4 条消息"),
          P("person", "秦朗", "聊天昵称"), P("person", "谢玲", "聊天昵称")]
    return _img(art, pl)
