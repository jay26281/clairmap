"""演示文稿：pptx（2）与 pptm（1）。隐藏页、演讲者备注、内嵌拓扑图、宏代码里留有埋设值。"""
from __future__ import annotations

from fmtkit import images
from fmtkit.ooxml.pptx import EMU_PER_CM, PptxBuilder

import lcb_profile as PF
from lcb_core import R, Res, P, gen, people
from lcb_util import D, TM, mob, who

CRED, ENC, S = PF.CRED, PF.ENC, PF.SYSTEMS
DOM, FULL = PF.DOM, PF.FULL


def _props(b, title, creator, last, subject, created, modified, manager=""):
    b.properties(title=title, subject=subject, creator=creator, last_modified_by=last, keywords="澜川银行;内部资料",
                 category="内部资料", company=FULL, manager=manager or None, created=created, modified=modified, revision=6)


# ======================================================================= 年度信息科技工作汇报（隐藏页 + 备注 + 拓扑图）
@gen("办公室/2026年信息科技工作汇报.pptx")
def _it_report(path):
    topo = ["数据中心核心交换 LCB-CORE-SW01  10.12.0.1", "互联网 DMZ 防火墙 LCB-FW-DMZ01  10.12.0.21",
            "同城灾备中心网段 10.12.64.0/24", "ATM 前置应用 atmp01  10.12.31.11"]
    img = images.render_text(topo, "png", size=16, marker=False)
    demo_conn = "jdbc:oracle:thin:rpt_demo/Rpt#Demo2026@//10.12.64.11:1521/COREDR"
    b = PptxBuilder(dt=D(2026, 11, 10, 8, 30))
    b.slide(title="2026 年信息科技工作汇报", body=["澜川商业银行股份有限公司 信息科技部", "汇报人：总经理 周振华　　行长办公会　2026 年 11 月 10 日", TM],
            layout="title", notes="开场：本次汇报分四块，先讲全年系统运行，再讲重点项目，然后是网络安全与灾备，最后是明年计划。控制在 20 分钟内。")
    b.slide(title="一、全年系统运行情况",
            body=["核心账务系统全年联机可用率 99.986%，较去年提升 0.012 个百分点", "个人网银与手机银行峰值并发 1.8 万，国庆中秋双节高峰保障零故障",
                  (1, "ATM 在线率 98.7%，第三方运维响应时长由 4 小时压缩到 2.5 小时"), "共发生三级及以上生产事件 3 起，均在 SLA 内恢复",
                  (1, "10 月支付前置报文重复发送一例，已完成防重改造")],
            notes="可用率数据来自监控平台月报，不含计划内停机。三级事件指 8 月 ATM 参数下发错误、9 月连接池调整变慢和 10 月报文重复三起。")
    b.slide(title="二、重点项目进展",
            table=[["项目", "牵头人", "进度", "里程碑"], ["新一代核心账务系统", "许嘉宁", "已投产 2026-06", "9 月完成驻场交接，转入常态运维"],
                   ["同城灾备切换演练", "林海涛", "完成", "10 月 17 日夜间完成首次全流程切换，切换窗口 36 分钟，联机中断 1 小时 46 分（RTO 目标 2 小时内）"],
                   ["数据仓库二期", "孙梓涵", "进行中", "ETL 脚本 v2.3 上线，客户宽表年底前交付"],
                   ["等保 2.0 三级整改", "冯晓东", "进行中", "测评发现 31 项，已整改 22 项"],
                   ["手机银行 5.0", "程丽", "待上线", "11 月 12 日评审，12 月灰度发布"],
                   ["全年小结", "5 个重点项目：2 个已完成、2 个进行中、1 个待上线", None, None]],
            table_merges=[(6, 1, 1, 3)],
            col_widths=[3600000, 1900000, 2300000, 4300000],
            notes=["各项目的详细进度见项目周报。", "演示用只读连接串如下，仅在内网投屏时用于现场查询灾备库同步状态：", demo_conn, "汇报结束后请办公室立即更换该演示账号口令。"])
    b.slide(title="三、网络与信息安全", body=["拓扑调整：核心区与互联网 DMZ 之间启用独立防火墙集群", "完成 8 家支行线路双运营商冗余改造",
                                         "全年拦截外部扫描与爆破 12.6 万次，未发生外部入侵事件", "开展两轮全员钓鱼邮件演练，点击率由 11% 降至 4%"],
            notes="防火墙拦截数据来自 DMZ 防火墙日志统计，攻击源多数是境外扫描。钓鱼演练由冯晓东组织。")
    b.slide(title="四、同城灾备网络拓扑（示意）", layout="title_only", image=img.data,
            image_pos=(int(3 * EMU_PER_CM), int(4.5 * EMU_PER_CM), int(18 * EMU_PER_CM), int(8 * EMU_PER_CM)),
            image_descr="核心区与同城灾备中心的主要节点示意图", notes="拓扑图为截图示意，完整拓扑见《机房网络拓扑图_2026》。")
    b.slide(title="五、2027 年工作计划", body=["推进核心系统分布式改造可行性研究", "建设统一运维平台，收敛堡垒机与口令库", "完成第二次灾备演练并覆盖信贷与网银",
                                           "把第三方运维纳入统一审批与会话审计"], notes="预算已在年度预算会上通过，建议行领导重点关注运维平台建设的人员配置。")
    s = b.slide(title="附：生产运维账号（仅限办公会内部，勿投影）",
                body=["监控平台 monitor_admin　口令 Mon#Admin2026", "备份系统 bk_admin　口令 Bk#Admin2026", "日志审计平台 siem_admin　口令 Siem#Admin2026",
                      "以上为 2026 年第三季度轮换后的口令，口令库同步更新"], hidden=True, notes="此页仅供行领导会后查阅，现场不展示。")
    b.text_box(s, "仅限行领导传阅", int(20 * EMU_PER_CM), int(17 * EMU_PER_CM), int(10 * EMU_PER_CM), int(1 * EMU_PER_CM), size=12, bold=True)
    _props(b, "2026 年信息科技工作汇报", "周振华", "卢婷", "年度工作汇报", D(2026, 11, 3, 9), D(2026, 11, 9, 17, 40), manager="周振华")
    art = b.build()
    pl = [P("credential", "Mon#Admin2026", "第 7 张（隐藏）正文"), P("credential", "Bk#Admin2026", "第 7 张（隐藏）正文"),
          P("credential", "Siem#Admin2026", "第 7 张（隐藏）正文"), P("account", "monitor_admin", "第 7 张（隐藏）正文"),
          P("account", "bk_admin", "第 7 张（隐藏）正文"), P("connection_string", demo_conn, "第 3 张演讲者备注"),
          P("credential", "Rpt#Demo2026", "第 3 张演讲者备注（连接串中）"), P("ip", "10.12.0.1", "第 5 张拓扑图（OCR）"),
          P("ip", "10.12.31.11", "第 5 张拓扑图（OCR）"), P("host", "LCB-FW-DMZ01", "第 5 张拓扑图（OCR）"),
          P("cidr", "10.12.64.0/24", "第 5 张拓扑图（OCR）"), P("department", "信息科技部", "第 1 张"),
          P("business_system", "手机银行", "第 3 张"), P("business_system", "核心账务系统", "第 2 张")] + \
         people(["周振华", "许嘉宁", "林海涛", "孙梓涵", "冯晓东", "程丽"], "第 3 张表格与备注")
    return Res(art, pl, ocr=img.meta["ocr_lines"], slides=7)


# ======================================================================= 手机银行 5.0 上线评审（备注：UAT 账号 + 短信网关密钥）
@gen("零售银行部/手机银行5.0版本上线评审.pptx")
def _mbank_review(path):
    rng = R(path)
    uat_ak = "LCSMS-UAT-" + "".join(rng.choice("0123456789abcdef") for _ in range(16))
    uat_sk = "".join(rng.choice("ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnpqrstuvwxyz23456789") for _ in range(32))
    b = PptxBuilder(dt=D(2026, 11, 12, 9, 0))
    b.slide(title="手机银行 5.0 版本上线评审", body=["零售银行部 电子银行产品组", "产品经理：程丽　　评审日期：2026 年 11 月 12 日", TM],
            layout="title", notes="评审参与人：信息科技部渠道开发组、测试组、信息安全、合规部、运行管理部。预计 45 分钟。")
    b.slide(title="版本范围", body=["新增：刷脸登录与声纹二次验证", "新增：大额转账延时到账（客户可自选 2 小时 / 24 小时）", "优化：理财页首屏加载由 2.8 秒降到 1.1 秒",
                                  "优化：转账收款人姓名模糊校验，降低误转风险", "下线：旧版指纹登录兼容接口（5.0 起仅保留新接口）"],
            notes="刷脸登录由第三方生物识别服务提供，SDK 已通过信息安全评估；延时到账规则已征得合规部同意。")
    b.slide(title="测试结果",
            table=[["测试类型", "用例数", "通过率", "遗留缺陷"], ["功能测试", "1,426", "99.2%", "严重 0　一般 7"], ["兼容性测试", "380", "97.9%", "涉及 2 款老机型，已评估可接受"],
                   ["性能测试", "64", "100%", "峰值 2,500 TPS，CPU 71%"], ["安全测试", "112", "98.2%", "中危 2 项，已修复复测"]],
            col_widths=[3300000, 2200000, 2400000, 4400000],
            notes=["UAT 环境测试账号：uat_user01，口令 Uat#Mbank2026，绑定手机号为测试号码，评审后保留给业务验证使用。",
                   "短信网关 UAT 通道的访问凭据：AccessKey %s，SecretKey %s，仅限内网测试环境。" % (uat_ak, uat_sk)])
    b.slide(title="灰度发布计划", body=["12 月 2 日：内部员工与种子用户 2,000 人", "12 月 9 日：扩大到 5% 客户，观察三个交易日", "12 月 16 日：50% 客户",
                                      "12 月 23 日：全量，保留旧版入口 30 天", "每个阶段设置回退阈值：交易失败率 > 0.5% 或投诉量翻倍"],
            notes="灰度比例按客户号尾数划分，避免集中在某个网点。")
    b.slide(title="风险与回退", body=["风险一：刷脸服务第三方可用性——保留短信验证码兜底", "风险二：延时到账改变客户习惯——首页增加说明与客服话术",
                                    "风险三：与核心系统的限额参数不一致——上线前核对三套参数", "回退：应用市场保留 4.9 版本，服务端接口兼容两个版本 60 天"],
            notes="回退演练已在预生产环境做过一次，耗时 18 分钟。")
    b.slide(title="评审结论与待办", body=["评审结论：有条件通过，需关闭 2 项中危缺陷与 1 项合规文案修改", "待办一：渠道开发组赵俊峰 11 月 20 日前提交安全复测报告",
                                       "待办二：合规部曾海燕审核新版隐私政策", "待办三：运行管理部配置灰度期间的值班表"],
            notes="结论已同步到 OA 流程，上线审批单编号 RB-2026-1112。")
    _props(b, "手机银行 5.0 版本上线评审", "程丽", "程丽", "版本评审", D(2026, 11, 9, 10), D(2026, 11, 12, 8, 50), manager="蔡静")
    art = b.build()
    pl = [P("credential", "Uat#Mbank2026", "第 3 张演讲者备注"), P("account", "uat_user01", "第 3 张演讲者备注"),
          P("access_key", uat_ak, "第 3 张演讲者备注"), P("access_key", uat_sk, "第 3 张演讲者备注"), P("department", "零售银行部", "第 1 张"),
          P("business_system", "手机银行", "标题")] + people(["程丽", "赵俊峰", "曾海燕", "蔡静"], "第 1 / 6 张与文档属性")
    return Res(art, pl, slides=6)


# ======================================================================= 柜员技能培训课件（pptm，答题宏）
_TRAIN_VBA = '''Attribute VB_Name = "QuizSubmit"
\' 柜员技能培训课件答题宏：每页答题结束后汇总成绩，提交到内网培训平台。运行管理部 2026-11 版
Private Const SCORE_URL As String = "https://train.lanchuan-bank.example/api/v1/exam/score"
Private Const API_TOKEN As String = "trn_9f3a6c1e47b2d805a9c4e7f1"
Private Const COURSE_ID As String = "TLR-2026-11"

Dim totalScore As Integer
Dim answered As Integer

Public Sub ResetQuiz()
    totalScore = 0
    answered = 0
End Sub

Public Sub CheckAnswer(ByVal picked As String, ByVal correct As String, ByVal points As Integer)
    answered = answered + 1
    If UCase(picked) = UCase(correct) Then
        totalScore = totalScore + points
        MsgBox "回答正确，本题得 " & points & " 分", vbInformation, "柜员技能培训"
    Else
        MsgBox "回答错误，正确答案是 " & correct & "，请回看本页讲解", vbExclamation, "柜员技能培训"
    End If
End Sub

Public Sub SubmitScore()
    Dim http As Object, body As String, empNo As String
    empNo = Environ("USERNAME")
    body = "{""course"":""" & COURSE_ID & """,""emp"":""" & empNo & """,""score"":" & totalScore & ",""answered"":" & answered & "}"
    Set http = CreateObject("MSXML2.XMLHTTP")
    http.Open "POST", SCORE_URL, False
    http.setRequestHeader "Content-Type", "application/json"
    http.setRequestHeader "X-Api-Token", API_TOKEN
    http.send body
    If http.Status = 200 Then
        MsgBox "成绩已提交：" & totalScore & " 分", vbInformation, "柜员技能培训"
    Else
        MsgBox "提交失败（" & http.Status & "），请联系网点运营专员", vbCritical, "柜员技能培训"
    End If
End Sub
'''


@gen("运行管理部/柜员技能培训课件（含答题宏）.pptm")
def _teller_train(path):
    b = PptxBuilder(dt=D(2026, 11, 16, 10, 0))
    b.slide(title="柜员技能培训：反假货币与大额现金业务", body=["运行管理部 柜面业务组", "讲师：刘婷　　2026 年 11 月", TM], layout="title",
            notes="本期培训面向 8 家网点的全体柜员，分三批在线学习，课后答题成绩计入季度业务考核。")
    b.slide(title="一、反假货币：五步识别", body=["看：观察水印、安全线、光变油墨是否清晰", "摸：凹印部分有明显手感", "听：抖动纸币声音清脆", "测：用验钞机复核，不依赖单一手段",
                                           "核：怀疑假币必须双人当面确认，并出具收缴凭证"],
            notes="强调：不得私自没收、不得当场退还客户。收缴假币要在客户在场的情况下用专用袋密封并双人签名。")
    b.slide(title="二、大额现金业务的登记要求", body=["单笔存取现金 5 万元及以上，需核对有效身份证件并登记", "同一客户一日内多笔累计达到阈值同样登记", "代他人办理的，须同时登记代办人证件",
                                             "登记信息当日录入反洗钱监测系统，不得事后补录超过 1 个工作日"], notes="阈值参数以合规部最新通知为准，柜员不得自行解释。")
    b.slide(title="三、典型案例：网点串户风险", body=["案例：城西支行 7 月柜员为赶业务，代客户用旧卡办理转账，导致账户错误", "原因：未核对客户手持卡与身份证一致性",
                                          "措施：双人复核与影像留存，业务结束必须回收客户证件"], notes="案例已脱敏，细节参见操作风险事件台账中的 OR-2026-031。")
    b.slide(title="四、课后答题", body=["第 1 题：发现客户存入一张可疑 100 元纸币，应当如何处理？", "A．直接退还并提醒客户　B．当面封存，双人签名并出具凭证　C．偷偷留下", "第 2 题：大额现金登记的起点金额是多少？",
                                    "A．1 万元　B．5 万元　C．20 万元"], notes="点击页面右下角的“提交成绩”按钮运行宏 SubmitScore；答题按钮绑定 CheckAnswer。")
    b.slide(title="五、成绩提交说明", body=["成绩通过课件内的宏提交到内网培训平台", "提交前请确认终端已连入行内网络", "提交失败请联系网点运营专员马超，不要重复多次点击",
                                         "本课件不得转发到行外邮箱"], notes="宏代码由运行管理部维护，访问令牌按季度更换，更换后需同步分发新课件。")
    b.slide(title="六、结语与考核", body=["季度考核：成绩 ≥ 80 分视为合格", "不合格者须参加补训", "新员工 3 个月内完成全部培训课件"], notes="培训记录由网点运营专员月底汇总上报。")
    _props(b, "柜员技能培训课件", "刘婷", "马超", "柜员培训", D(2026, 11, 2, 9), D(2026, 11, 16, 9, 40), manager="黄建文")
    art = b.build(macro=True, vba_code=_TRAIN_VBA)
    pl = [P("credential", "trn_9f3a6c1e47b2d805a9c4e7f1", "VBA 模块 API_TOKEN", "内网培训平台访问令牌"),
          P("url", "https://train.lanchuan-bank.example/api/v1/exam/score", "VBA 模块 SCORE_URL"),
          P("host", "train.lanchuan-bank.example", "VBA 模块 SCORE_URL"), P("department", "运行管理部", "第 1 张"),
          P("business_system", "反洗钱监测系统", "第 3 张")] + people(["刘婷", "马超", "黄建文"], "第 1 / 5 张与文档属性")
    return Res(art, pl, slides=6)
