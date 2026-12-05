"""演示文稿类：pptx / pptm / odp（局长办公会汇报、培训课件、方案评审、建设进展汇报）。"""
from __future__ import annotations

from fmtkit import images, other
from fmtkit.ooxml.pptx import PptxBuilder

from . import profile as PF
from .common import MARK, D, P, rng
from .profile import AG, CRED, DOMAIN, ORG, S, SYSTEMS, VENDORS


# =====================================================================================================
def p01_bureau_meeting(c):
    path = "汇报/2026年数字政府建设工作汇报_局长办公会.pptx"
    cao = S("曹振宇")
    share, zwfw, rx = SYSTEMS["share"], SYSTEMS["zwfw"], SYSTEMS["rx"]
    demo_conn = "jdbc:mysql://%s:3306/zwfw_demo?user=demo_show&password=Demo#Zwfw2026" % zwfw["db_host"]
    admin_pwd = "Ioc#Admin2026!"
    img = images.table_screenshot(
        [["主机", "IP 地址", "CPU", "内存", "磁盘"],
         ["zwfw-app01", zwfw["ip"], "58%", "71%", "46%"],
         ["sjgx-app01", share["ip"], "64%", "69%", "52%"],
         ["rx-app01", rx["ip"], "37%", "55%", "33%"],
         ["ioc-app01", SYSTEMS["ioc"]["ip"], "49%", "62%", "61%"]],
        title="政务云核心业务主机资源使用情况（2026-11-09 晚高峰）", fmt="png", style="web", footer="共 4 台")
    b = PptxBuilder(dt=D(2026, 11, 9, 20, 40))
    b.slide(title="2026 年数字政府建设工作汇报", body=["电子政务处　曹振宇", "局长办公会　2026 年 11 月 10 日"], layout="title",
            notes="开场：今年的主线是“一网通办提质、数据共享增效、安全底线守牢”，汇报分五个部分，控制在 15 分钟内。")
    T9 = PF.TRUTH
    b.slide(title="一、总体进展",
            body=["一网通办事项网上可办率由 87.3% 提升到 96.1%，“一件事一次办”主题增至 42 个",
                  "政务数据共享交换平台累计接入 %d 个市级部门、%d 个区县，全市累计编目政务数据资源 %s 个、发布接口 %d 个，"
                  "1—5 月接口调用 %s 万次（月均约 %s 万次）"
                  % (T9["share_depts"], T9["districts"], "{:,}".format(T9["catalog_total"]), T9["api_total"],
                     "{:,}".format(T9["calls_jan_may_wan"]), T9["calls_month_avg_wan"]),
                  "政务云（%d 年一期建成、%d 年二期扩容）已承载 %d 个市级部门的 %d 个业务系统，三个第三级系统通过等保复测"
                  % (T9["cloud_phase1"], T9["cloud_phase2"], T9["cloud_depts"], T9["cloud_systems"]),
                  "12345 热线 10 月受理 %s 件（环比增长 4.1%%），工单按时办结率 %s%%，群众满意率 %s%%"
                  % ("{:,}".format(T9["hotline_oct_cases"]), T9["hotline_ontime"], T9["hotline_satisfy"])],
            notes="数据口径：截至 10 月 31 日，来源为平台后台统计与热线月报，与委办局协调会纪要、政务云预算请示同一口径。")
    b.slide(title="二、一网通办：高频事项与办理效能",
            table=[["指标", "2025 年", "2026 年（1-10 月）", "变化"],
                   ["网上可办率", "87.3%", "96.1%", "+8.8 个百分点"],
                   ["即办件占比", "41.0%", "55.6%", "+14.6 个百分点"],
                   ["平均办理时限（工作日）", "3.8", "2.1", "压缩 44.7%"],
                   ["材料免提交率", "—", "63.5%（共享核验替代纸质证明）", None]],
            table_merges=[(4, 2, 1, 2)],
            notes="材料免提交主要靠电子证照与共享接口，公安、人社、市场监管三家接口调用量占七成。")
    b.slide(title="三、数据共享：从“能共享”到“好用、安全”",
            body=["新增 18 项共享目录，核验类接口占比提高到 74%，减少明文返回敏感字段",
                  (1, "对身份证号、银行账号一律采用“可用不可见”核验方式"),
                  (1, "接口调用实行 appKey 签名 + IP 白名单 + 频率限制三重控制"),
                  "委办局对接协调会机制常态化，已召开 6 次，累计解决问题 41 个",
                  "下一步：建立接口调用异常画像，对异常访问自动限流并通知联络员"],
            notes="如果领导问到接口安全，补充：平台管理员账号双人管理，已按等保要求取消共享账号。")
    b.slide(title="四、政务云与基础设施运行情况", layout="title_only", image=img.data, image_descr="核心业务主机资源使用情况截图",
            notes="演示用的数据库连接（仅在局内演示环境使用）：%s。现场不展示该页备注。" % demo_conn)
    b.slide(title="五、12345 热线与城市运行指挥中心",
            body=["热线中心 10 月受理 %s 件、环比增长 4.1%%，重复来电占比 %s%%，较年初下降 2.3 个百分点"
                  % ("{:,}".format(PF.TRUTH["hotline_oct_cases"]), PF.TRUTH["hotline_repeat"]),
                  "指挥中心接入 24 个部门 181 项运行指标，大屏改造方案已通过评审",
                  "工单与一网通办事项打通，诉求直接触发“办不成事”兜底流程"])
    b.slide(title="六、存在的问题与风险",
            body=["外包运维人员账号管理不够精细，个别系统仍存在共用账号和长期未更换的口令",
                  "委办局前置机安全防护水平参差不齐，部分单位未做主机加固",
                  "数据库与中间件版本偏旧，需列入 2027 年信创替换计划",
                  "等保整改遗留的 3 项中风险问题预计 12 月底闭环"])
    b.slide(title="七、下一步工作",
            body=["年底前完成共享平台与统一身份认证平台的双因素认证改造",
                  "2027 年一季度启动政务云三期立项与采购预算申报",
                  "建立数据安全与账号口令季度检查机制，检查结果纳入处室考核"])
    s = b.slide(title="附：核心系统管理员账号速查（不对外展示）",
                body=["城市运行指挥中心（IOC）管理员：%s / %s" % (SYSTEMS["ioc"]["admin"], admin_pwd),
                      "共享平台网关控制台：%s，由信息中心保管后半段口令" % share["admin"],
                      "上述信息仅供应急使用，办公会后请处室统一收回"],
                hidden=True, notes="此页隐藏，不打印。")
    b.properties(title="2026年数字政府建设工作汇报", subject="局长办公会汇报材料", creator=cao.name, last_modified_by=cao.name,
                 company=ORG, category="工作汇报", keywords="数字政府;局长办公会")
    art = b.build()
    pl = [P("credential", admin_pwd, "隐藏页（第 9 页）正文"), P("account", SYSTEMS["ioc"]["admin"], "隐藏页（第 9 页）正文"),
          P("connection_string", demo_conn, "第 5 页演讲者备注"),
          P("ip", zwfw["ip"], "第 5 页内嵌截图（OCR）"), P("ip", share["ip"], "第 5 页内嵌截图（OCR）"),
          P("ip", rx["ip"], "第 5 页内嵌截图（OCR）"),
          P("business_system", share["name"], "第 2 页正文"), P("business_system", SYSTEMS["ioc"]["name"], "第 9 页隐藏页"),
          P("person", cao.name, "封面 / 文档属性")]
    c.add(path, art, pl, ocr_text=img.meta["ocr_lines"])


# =====================================================================================================
def p02_training_pptm(c):
    path = "培训/政务数据安全培训课件_委办局数据联络员.pptm"
    wei = S("魏国栋")
    phish = "http://ids-linlan-data.example/sso/login?redirect=%2Fportal"
    weak = "Wjw@2026"
    b = PptxBuilder(dt=D(2026, 9, 3, 14, 50))
    b.slide(title="政务数据共享安全培训", body=["面向委办局数据联络员", "网络安全科　%s　2026 年 9 月" % wei.name], layout="title",
            notes="培训对象 42 人，含 10 家共享单位数据联络员；时长 90 分钟，其中随堂测验 15 分钟。")
    b.slide(title="培训目标",
            body=["理解共享数据“谁提供、谁使用、谁负责”的安全责任",
                  "掌握接口账号（appKey / appSecret）和前置机的日常管理要求",
                  "能识别常见的钓鱼与社工攻击，知道出现异常时向谁报告"])
    b.slide(title="接口凭证管理“十不准”",
            body=["不把 appSecret 写进前端代码、公开代码仓库或聊天群",
                  "不把共享数据导出到个人电脑和私人网盘",
                  "不多人共用同一个调用账号，不将调用权限转借第三方",
                  "不在前置机上同时连接互联网，不安装来源不明的软件"],
            notes="结合去年某区县把 appSecret 发到微信群的事件讲解。")
    b.slide(title="口令抽查情况（2026 年 8 月）",
            table=[["单位", "抽查账号数", "弱口令数", "主要问题"],
                   ["卫生健康委员会", "14", "3", "初始口令未改"],
                   ["教育局", "9", "1", "口令含单位简称加年份"],
                   ["民政局", "11", "4", "多人共用调用账号"],
                   ["合计", "34", "8（弱口令占比 23.5%）", None]],
            table_merges=[(4, 2, 1, 2)],
            notes="抽查中发现某单位前置机管理账号口令为 %s（单位简称加年份），已通知整改。其余问题单位名称不在课上点名。" % weak)
    b.slide(title="案例：仿冒统一身份认证的钓鱼页面",
            body=["2026 年 8 月，多名职工收到“统一身份认证密码即将到期”的邮件",
                  "邮件中的链接 %s 与真实地址 https://%s 只差一个字符段，页面外观几乎一致" % (phish, SYSTEMS["ids"]["domain"]),
                  "识别要点：核对域名；不通过邮件链接输入口令；开启短信二次验证"],
            notes="真实域名以 linlan-data.example 结尾；若在邮件里看到其他后缀，一律先电话核实。")
    b.slide(title="发现问题怎么报",
            body=["发现疑似泄露、异常调用或可疑邮件，请在一小时内报告",
                  "网络安全科值班电话：%s（%s）" % (wei.ext, wei.name),
                  "安全邮箱：%s" % ("security@" + DOMAIN),
                  "先断开可疑主机网络，不要自行重装系统或删除日志"])
    b.slide(title="随堂测验", body=["共 10 题，每题 10 分，80 分及以上合格", "请使用课件中的“开始测验”宏按钮计分（需启用宏）"],
            notes="宏只统计单选题得分，不联网，不读写其他文件。")
    b.properties(title="政务数据共享安全培训", subject="培训课件", creator=wei.name, last_modified_by=wei.name, company=ORG,
                 category="培训", keywords="数据安全;培训;联络员")
    vba = ('Attribute VB_Name = "Quiz"\r\nDim score As Integer\r\n\r\nSub 开始测验()\r\n    score = 0\r\n'
           '    Dim i As Integer\r\n    For i = 1 To 10\r\n        If MsgBox("第" & i & "题：是否可以把 appSecret 发到工作群？", vbYesNo) = vbNo Then score = score + 10\r\n'
           '    Next i\r\n    MsgBox "本次得分：" & score & "，" & IIf(score >= 80, "合格", "不合格，请补训")\r\nEnd Sub\r\n')
    art = b.build(macro=True, vba_code=vba)
    pl = [P("credential", weak, "第 4 页演讲者备注"), P("url", phish, "第 5 页正文"), P("domain", "ids-linlan-data.example", "第 5 页正文（仿冒域名）"),
          P("phone", wei.ext, "第 6 页正文"), P("email", "security@" + DOMAIN, "第 6 页正文"),
          P("person", wei.name, "封面 / 第 6 页")]
    c.add(path, art, pl)


# =====================================================================================================
def p03_ioc_review(c):
    path = "汇报/城市运行指挥中心大屏建设方案评审.pptx"
    zou = S("邹浩然")
    ioc = SYSTEMS["ioc"]
    rtsp1 = "rtsp://ioc_view:Ioc#Cam2026!@10.61.29.101:554/Streaming/Channels/101"
    rtsp2 = "rtsp://ioc_view:Ioc#Cam2026!@10.61.29.102:554/Streaming/Channels/101"
    nvr_pwd = "Nvr@Ioc2026x"
    b = PptxBuilder(dt=D(2026, 7, 14, 17, 10))
    b.slide(title="城市运行指挥中心大屏建设方案评审", body=["信息中心　%s" % zou.name, "2026 年 7 月 15 日　评审会"], layout="title")
    b.slide(title="建设背景与目标",
            body=["现有大屏于 2019 年建成，分辨率与刷新能力无法承载新增的 181 项运行指标",
                  "目标：一屏观全域、一网管全城，重点保障迎汛、重大活动和节假日运行监测",
                  "同步改造视频汇聚与机房供配电，年底前完成验收"],
            notes="评审专家 7 人，含市大数据中心、高校与行业协会专家。")
    b.slide(title="总体架构",
            table=[["层次", "内容", "承建 / 责任单位"],
                   ["展示层", "拼接屏 6×4、LED 小间距屏、移动端驾驶舱", VENDORS["qinghuang"]["name"]],
                   ["应用层", "指标监测、事件调度、视频联动、应急指挥", None],
                   ["数据层", "Kafka 汇聚、Redis 缓存、时序库与 MySQL", "信息中心"],
                   ["基础层", "政务云、视频汇聚平台、网络与机房", VENDORS["yingchuan"]["name"]]],
            table_merges=[(1, 2, 2, 1)],
            notes="展示层与应用层同一家承建，评审意见要求拆分责任边界。")
    b.slide(title="指标汇聚方案",
            body=["各委办局指标经共享平台网关推送，指挥中心采集器从 Kafka 消费并落入 Redis",
                  (1, "指标按“实时、分钟级、日级”三档设置采集频率"),
                  (1, "采集器断线重连与补采机制由信息中心验收"),
                  "大屏数据端点统一使用 %s，对外不开放" % ioc["domain"]])
    b.slide(title="大屏页面设计", body=["首页：城市运行总览（人口、交通、环境、应急、民生热线）",
                                        "专题页：防汛、重大活动保障、12345 热线热点",
                                        "移动端：值班领导驾驶舱，只展示脱敏指标"],
            notes="页面配色采用深蓝系，字号不小于 28 磅，保证 8 米外可读。")
    b.slide(title="视频汇聚与联动（评审会不投放）",
            body=["首批接入 36 路重点区域视频，经视频汇聚平台统一取流",
                  "取流地址（测试）：%s" % rtsp1, "取流地址（测试）：%s" % rtsp2,
                  "录像机管理口令：%s，联调结束后更换" % nvr_pwd],
            hidden=True, notes="该页含联调账号，评审会不展示。")
    b.slide(title="实施计划与投资",
            table=[["阶段", "时间", "主要工作", "预算（万元）"],
                   ["方案与招标", "2026.07-2026.09", "评审、招标、合同", "—"],
                   ["建设实施", "2026.10-2026.12", "屏体安装、软件开发、视频接入", "386"],
                   ["验收与试运行", "2027.01", "联调、压测、验收", "—"]],
            notes="预算已列入 2026 年追加预算，政府采购意向已公示。")
    b.slide(title="评审结论", body=["同意方案总体设计，要求补充容灾方案与网络安全专章", "视频汇聚部分须通过等保测评后再上线"])
    b.properties(title="城市运行指挥中心大屏建设方案评审", creator=zou.name, last_modified_by=zou.name, company=ORG, category="方案评审")
    art = b.build()
    pl = [P("url", rtsp1, "第 6 页（隐藏页）取流地址"), P("url", rtsp2, "第 6 页（隐藏页）取流地址"),
          P("credential", "Ioc#Cam2026!", "第 6 页（隐藏页）取流地址中的口令"), P("credential", nvr_pwd, "第 6 页（隐藏页）"),
          P("ip", "10.61.29.101", "第 6 页（隐藏页）"), P("ip", "10.61.29.102", "第 6 页（隐藏页）"), P("domain", ioc["domain"], "第 4 页正文"),
          P("organization", VENDORS["qinghuang"]["name"], "第 3 页表格"), P("organization", VENDORS["yingchuan"]["name"], "第 3 页表格")]
    c.add(path, art, pl)


# =====================================================================================================
def p04_license_odp(c):
    path = "汇报/电子证照库建设进展汇报.odp"
    qin = S("秦海波")
    dz = SYSTEMS["dzzz"]
    token = "lic_sign_9fK3pQ7vXz2LmN8aRt5Yw1Bd"
    conn = "postgresql://%s:%s@%s:%d/%s" % (dz["db_user"], dz["db_pwd"], dz["db_host"], dz["db_port"], dz["db_name"])
    slides = [
        {"title": "电子证照库建设进展汇报", "body": ["电子政务处　%s" % qin.name, "2026 年 10 月"]},
        {"title": "一、建设范围", "body": ["证照目录：居民身份证、营业执照、不动产权证、出生医学证明等 64 类",
                                        "对接单位：公安、市场监管、不动产登记、卫健等 10 家",
                                        "服务对象：一网通办、窗口综合受理、跨省通办"],
         "notes": "本页讲清楚“库里存什么、谁来用”，注意区分证照信息与证照文件（版式文件）。"},
        {"title": "二、数据汇聚进展", "body": ["累计归集证照 218 万本，电子文件 1,046 万份",
                                           "签发接口已在 12 个高频事项中上线，核验次数日均 1.2 万次",
                                           "存量数据质量治理：纠正身份证号与姓名不一致 1.8 万条"],
         "notes": "签发接口测试 token：%s，仅用于演示环境对接，月底前作废。" % token},
        {"title": "三、安全与合规", "body": ["证照文件加密存储，密钥由电子印章系统签章服务器托管",
                                        "调用方必须经统一身份认证并绑定 IP 白名单",
                                        "所有查询留痕，保存不少于六个月"]},
        {"title": "四、存在问题", "body": ["部分委办局证照字段缺失，影响跨部门比对", "历史纸质证照数字化进度滞后"]},
        {"title": "五、下一步", "body": ["年底前完成全部 64 类证照目录接入", "开展证照数据质量专项治理", "启动电子证照跨省互认试点"]},
        {"title": "附：数据库连接（内部，勿投影）", "body": [conn], "hidden": True},
    ]
    art = other.make_odp(slides, title="电子证照库建设进展汇报", author=qin.name, initial_creator=qin.name, subject="建设进展",
                         keywords=["电子证照", "进展"], created=D(2026, 10, 12, 9, 30), modified=D(2026, 10, 12, 16, 45),
                         generator="LibreOffice/7.6.4$Windows_X86_64", user_defined={"所属单位": ORG})
    pl = [P("access_key", token, "第 3 页演讲者备注"), P("connection_string", conn, "第 7 页（隐藏页）"),
          P("ip", dz["db_host"], "第 7 页（隐藏页）连接串"), P("business_system", dz["name"], "封面 / 文档属性 / 标题"),
          P("person", qin.name, "封面")]
    c.add(path, art, pl)


def run(c):
    p01_bureau_meeting(c)
    p02_training_pptm(c)
    p03_ioc_review(c)
    p04_license_odp(c)
