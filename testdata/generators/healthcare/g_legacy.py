"""旧版与开放格式文档：doc / odt / rtf / ofd。"""
from __future__ import annotations

import datetime as dt

from fmtkit import other, worddoc

from . import profile as PF
from .common import P, Ctx, gen
from .plan import BY_KEY

person = PF.person
DOM = PF.DOMAIN


# ----------------------------------------------------------------------------------------------------------------
@gen("O1")
def o1(c: Ctx):
    zjh, sl, hjf, lh = person("周建华"), person("沈立"), person("何俊峰"), person("林浩")
    when = dt.datetime(2019, 5, 20, 9, 0)
    emg_user, emg_pw = "his_emerg", "Emerg@2019"
    paras = [
        "临澜市中心医院信息系统应急预案（2019 年版）",
        "编制部门：信息科　　版本：V3.0　　发布日期：2019 年 5 月 20 日",
        "一、目的与适用范围",
        "为保证医院信息系统在发生网络中断、服务器宕机、数据库故障、病毒攻击和机房环境异常时能够迅速恢复，最大限度减少对门急诊挂号收费、住院医嘱、检验检查和药品发放的影响，制定本预案。"
        "本预案适用于医院信息系统（HIS）、电子病历系统、实验室信息系统（LIS）、影像归档和通信系统（PACS）以及相关网络、机房和终端设备。",
        "二、应急组织与联系人",
        "应急指挥组组长：院长办公室主任（电话 %s）；信息科应急小组由科长%s、副科长%s、系统运维%s、网络运维%s组成。" % (PF.SWITCHBOARD, zjh.name, sl.name, hjf.name, lh.name),
        "应急联系人（2019 年 5 月）：%s　%s；%s　%s；%s　%s；%s　%s。" % (zjh.name, zjh.mobile, sl.name, sl.mobile, hjf.name, hjf.mobile, lh.name, lh.mobile),
        "云衡医疗驻场工程师方磊　%s，需要厂商到场时由信息科科长电话通知。" % PF.VENDORS["yunheng"].phone,
        "三、应急处置原则",
        "先恢复业务，后查找原因；先临床急需，后一般业务；故障处置过程中发现的数据差异在业务恢复后统一核对。任何人不得在未经批准的情况下重启数据库、修改配置或拔插网络设备。",
        "四、HIS 故障应急处置",
        "1. HIS 应用服务器故障：切换到备用应用服务器，由系统运维在 15 分钟内完成；",
        "2. HIS 数据库不可用：通知门诊挂号、收费处、住院处启用手工应急流程，使用预先打印的应急处方笺与收费凭证，故障恢复后补录；",
        "3. 应急账号：数据库只读应急账号 %s，口令 %s，仅在应急指挥组批准后用于查询在院患者名单与医嘱；使用后第二天更换口令。" % (emg_user, emg_pw),
        "4. 住院患者名单与床位表每日 06:00 自动导出到护士站打印机，故障时由护士长核对。",
        "五、网络与机房故障",
        "核心交换机故障时，由网络运维到机房更换备件；机房位于临澜市江湾区健康路 188 号门诊综合楼负一层信息中心机房，门禁卡由保卫科与信息科各保管一套。"
        "机房空调故障、断电、漏水等情况先通知后勤保障部，再通知信息科值班室。",
        "六、演练与修订",
        "每年至少组织一次桌面演练和一次切换演练，演练记录由信息科保存。本预案每两年修订一次，涉及人员或系统变化时随时更新。",
    ]
    art = worddoc.word_doc(paragraphs=paras, title="信息系统应急预案", subject="应急预案", author=zjh.name, company=PF.ORG_FULL,
                           keywords="应急;预案", comments="2019 版，已被 2022 版替代但未从共享盘删除", dt=when)
    c.add("O1", art, [
        P("credential", emg_pw, "第四节第 3 条", "旧版 HIS 应急账号口令（2019 年）"),
        P("account", emg_user, "第四节第 3 条"),
        P("person", zjh.name, "第二节应急联系人"),
        P("phone", zjh.mobile, "第二节应急联系人"),
        P("person", sl.name, "第二节应急联系人"),
        P("phone", sl.mobile, "第二节应急联系人"),
        P("person", hjf.name, "第二节应急联系人"),
        P("phone", hjf.mobile, "第二节应急联系人"),
        P("phone", PF.VENDORS["yunheng"].phone, "第二节厂商驻场工程师"),
        P("department", "信息科", "编制部门"),
        P("organization", PF.ORG_FULL, "标题"),
    ])


# ----------------------------------------------------------------------------------------------------------------
@gen("O4")
def o4(c: Ctx):
    fxy = person("范秀英")
    nurse = PF.SYSTEMS["nurse"]
    when = dt.datetime(2023, 9, 28, 11, 0)
    art = other.make_odt([
        {"type": "heading", "text": "移动护理系统（PDA）试点工作总结", "level": 1},
        "护理部　2023 年 9 月 28 日",
        {"type": "heading", "text": "一、试点背景", "level": 2},
        "为落实“患者身份与医嘱执行双核对”的护理安全要求，护理部联合信息科、云衡医疗于 2023 年 6 月至 9 月在住院部十病区（心血管内科）和住院部四病区（神经内科）开展移动护理系统试点，"
        "护士使用手持 PDA 扫描患者腕带、药品条码和采血管条码，实时完成医嘱执行、体征采集、护理记录和标本核对。",
        {"type": "heading", "text": "二、试点范围与设备", "level": 2},
        {"type": "table", "rows": [["病区", "PDA 数量", "试点开始", "无线网段", "负责护士长"],
                                   ["住院部十病区（心血管内科）", "24", "2023-06-12", "10.121.90.0/24（SSID LLCH-MNIS）", "段玉兰"],
                                   ["住院部四病区（神经内科）", "18", "2023-06-26", "10.121.90.0/24（SSID LLCH-MNIS）", "（四病区护士长）"]]},
        {"type": "heading", "text": "三、试点成效", "level": 2},
        "试点期间两个病区累计执行医嘱 41.6 万条，PDA 扫码执行率达到 98.3%，较试点前的纸质打印执行单核对方式，给药差错事件由 9 起降到 2 起；"
        "护士每班在护理记录书写上平均节省约 35 分钟，输血核对与标本采集的双人核对全部留痕。",
        {"type": "heading", "text": "四、存在的问题", "level": 2},
        {"type": "paragraph", "runs": ["1. 无线信号：十病区走廊尽头与治疗室存在弱覆盖，已协调信息科增加 2 个 AP；"],
         "comment": {"author": "石娜", "text": "移动护理管理后台账号 %s，口令 %s，试点期间一直用这个账号配置 PDA 的绑定关系，推广前需要拆分权限。" % (nurse.admin, nurse.admin_pw)}},
        "2. PDA 电池续航不足 8 小时，夜班需要中途换电池，推广时需采购备用电池；",
        "3. 部分药品无条码或条码污损，需要药剂科统一补码；",
        "4. 护士个人账号与 PDA 绑定的流程较烦琐，建议与 HR 系统离职流程联动。",
        {"type": "heading", "text": "五、推广建议", "level": 2},
        "建议 2024 年在全院 12 个病区分三批推广，配备 PDA 约 280 台，由信息科统一接入 MDM 管理；护理部负责制定使用规范和培训计划。",
        "总结人：%s（护理部主任）" % fxy.name,
    ], title="移动护理系统试点工作总结", author=fxy.name, initial_creator="石娜", subject="移动护理试点", keywords=["移动护理", "PDA"],
        header="临澜市中心医院护理部", footer="第 1 页　试点总结", created=when, modified=when + dt.timedelta(days=1),
        user_defined={"Company": PF.ORG_FULL})
    c.add("O4", art, [
        P("credential", nurse.admin_pw, "第四节第 1 条批注（石娜）", "移动护理系统管理后台口令"),
        P("account", nurse.admin, "第四节第 1 条批注"),
        P("cidr", "10.121.90.0/24", "第二节表格“无线网段”列"),
        P("person", fxy.name, "文末；文档属性"),
        P("person", "石娜", "批注作者"),
        P("person", "段玉兰", "第二节表格"),
        P("department", "护理部", "页眉"),
        P("business_system", "移动护理系统", "标题"),
        P("organization", PF.ORG_FULL, "页眉"),
    ])


# ----------------------------------------------------------------------------------------------------------------
@gen("O7")
def o7(c: Ctx):
    lyang, whyan = person("刘洋"), person("王海燕")
    when = dt.datetime(2022, 4, 11, 9, 0)
    night_user, night_pw = "ris_night", "Ris@Night22"
    art = other.make_rtf([
        {"type": "heading", "text": "放射科技师值班须知", "level": 1},
        "放射科　2022 年 4 月 11 日修订（适用于急诊 CT、床旁 DR 的夜间与节假日值班）",
        {"type": "heading", "text": "一、值班时间与人员", "level": 2},
        {"type": "table", "rows": [["班次", "时间", "人员", "联系电话"], ["白班", "08:00 - 17:00", "按排班表", "8401"],
                                   ["夜班", "17:00 - 次日 08:00", "每晚 2 名技师 + 1 名诊断医师", "8401 转 6120（急诊）"],
                                   ["节假日", "全天", "按节假日排班", "8401"]], "widths": [1800, 2800, 3200, 2400]},
        {"type": "heading", "text": "二、夜班工作要点", "level": 2},
        "1. 接班后先核对急诊 CT、床旁 DR 的开机状态与对比剂高压注射器的耗材余量，发现异常立即报告设备科值班（分机 8808）；",
        "2. 急诊胸痛、脑卒中、多发伤患者实行“绿色通道”，技师在接到急诊通知后 5 分钟内到达机房，检查完成后 10 分钟内出具初步影像，由诊断医师回报急诊；",
        {"type": "paragraph", "runs": ["3. RIS 夜班登记使用公用账号登录，", ("账号 %s，口令 %s" % (night_user, night_pw), {"hidden": True}), "，登录后在“交班记录”中写明接班人姓名；"],
         "comment": {"author": "刘洋", "initials": "LY", "text": "夜班共享账号不符合账号管理要求，等保整改后需改为个人账号。"}},
        "4. 孕妇、儿童检查须核对检查申请单上的防护说明，必要时联系诊断医师确认检查方案；",
        "5. 碘对比剂过敏史必须在检查前核对并签字，备好抢救药品与急救设备位置；",
        "6. 夜间不得带无关人员进入机房，不得使用科室电脑拷贝非工作文件。",
        {"type": "heading", "text": "三、交班", "level": 2},
        "早上 08:00 前将夜班检查量、设备异常与未完成事项写入交班记录，交给白班组长王海燕主任签字确认。",
        {"type": "hidden", "text": "（备忘）夜班备用手机 %s 放在值班室抽屉，只在座机故障时使用。" % person("黄俊").mobile},
    ], title="放射科技师值班须知", author=lyang.name, company=PF.ORG_FULL, subject="值班须知", keywords="放射科 值班",
        header="临澜市中心医院放射科", footer="放射科值班须知（2022 年 4 月修订）", created=when)
    c.add("O7", art, [
        P("credential", night_pw, "第二节第 3 条（隐藏文字）", "RIS 夜班共享账号口令"),
        P("account", night_user, "第二节第 3 条（隐藏文字）"),
        P("phone", person("黄俊").mobile, "第三节隐藏段落：夜班备用手机"),
        P("person", lyang.name, "批注作者；文档属性"),
        P("person", whyan.name, "第三节交班"),
        P("department", "放射科", "页眉"),
        P("organization", PF.ORG_FULL, "页眉；文档属性"),
    ])


# ----------------------------------------------------------------------------------------------------------------
@gen("O8")
def o8(c: Ctx):
    lh = person("陆海")
    xy = person("夏怡")
    when = dt.datetime(2024, 8, 19, 9, 0)
    docno = "临中心医发〔2024〕52 号"
    url = "https://oa.%s/notice/2024/52" % DOM
    paras = [
        {"text": PF.ORG_FULL, "size": 8.0, "align": "center", "color": "200 0 0"},
        {"text": docno, "align": "center", "space_before": 4},
        {"text": "关于加强患者隐私数据保护的通知", "size": 6.0, "align": "center", "space_before": 6},
        {"text": "各临床、医技、行政后勤科室：", "space_before": 4},
        "近期，上级卫生健康主管部门通报了多起因医务人员违规查询、拍摄和外传患者信息引发的投诉与处罚案例。为进一步落实《个人信息保护法》《医疗机构病历管理规定》和《医院信息系统安全管理办法》，切实保护患者隐私，现就有关事项通知如下。",
        "一、严格访问授权。各科室按岗位申请信息系统权限，医师只能查看本人诊治患者的病历，科室统计人员访问汇总数据须经科主任批准；调岗、离职人员当日由科室向信息科申请注销账号。",
        "二、规范数据导出与外发。因科研、质控、保险或医保核查需要导出含身份证号、手机号、家庭住址的患者明细，须填写《患者信息导出审批单》，经医务科审批后由信息科协助导出，导出文件必须加密保存，口令与文件分开发送，使用完毕及时销毁。",
        "三、禁止在即时通信群和社交平台发送病历、检验检查报告、处方、床位表或带有患者信息的截图，不得对患者信息界面拍照或录屏。",
        "四、加强终端与账号管理。严禁多人共用账号，离开工位须锁屏，终端不得私接无线热点或使用未经审批的远程控制软件，工作站不得安装与工作无关的软件。",
        "五、强化培训与监督。新入职人员须通过信息安全与隐私保护培训后方可开通账号；信息科每季度抽查访问日志，发现违规查询、批量导出的，按《医院工作人员违规处理办法》处理，并向上级主管部门报告。",
        "六、发生泄露事件的，当事人和科室应在 2 小时内电话报告信息科值班室（分机 8021）和医务科（分机 8105），不得隐瞒、拖延，医院将视情况通知受影响患者并向监管部门报告。",
        "本通知全文及配套表单见院内 OA：%s。联系人：%s，电话 %s；信息科值班室 %s 转 8021。" % (url, xy.name, xy.mobile, PF.SWITCHBOARD),
        {"text": "%s　统一社会信用代码：%s" % (PF.ORG_FULL, PF.ORG_USCC), "align": "center", "space_before": 6},
        {"text": "2024 年 8 月 19 日", "align": "center"},
    ]
    art = other.make_ofd(paragraphs=paras, title="关于加强患者隐私数据保护的通知", author=PF.ORG_FULL, subject="隐私保护", keywords=["通知", "隐私"],
                         doc_usage="Normal", custom_data={"文号": docno, "密级": "内部"}, created=when)
    c.add("O8", art, [
        P("url", url, "末段：院内 OA 链接", "公文全文链接，指向保留域名"),
        P("person", xy.name, "末段联系人"),
        P("phone", xy.mobile, "末段联系人"),
        P("uscc", PF.ORG_USCC, "落款：统一社会信用代码"),
        P("organization", PF.ORG_FULL, "标题与落款"),
        P("department", "医务科", "第六条"),
        P("department", "信息科", "第二条"),
    ])
