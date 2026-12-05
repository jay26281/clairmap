"""纯文本、文档类文本（txt / rst / adoc / md / csv / tsv / 无扩展名 / html / mht / 二进制参数文件）。"""
from __future__ import annotations

import datetime as dt

from fmtkit import images, mail
from fmtkit import textfmt as T

from . import profile as PF
from .common import P, TEST_MARKER_LINE, Ctx, gen, mask_id, opens, outpatients
from .plan import BY_KEY

person = PF.person
V = PF.VENDORS


# ----------------------------------------------------------------------------------------------------------------
@gen("T1")
def t1(c: Ctx):
    w10 = PF.ward(10)
    fxy = person("范秀英")
    text = """临澜市中心医院护理部文件
护理部发〔2024〕37 号

关于住院部各病区护士站共享账号临时口令的通知

各病区护士长、各护士站：

10 月 18 日，信息科在例行网络安全巡检中发现，住院部各病区护士站终端使用的共享登录账号自 2019 年以来没有更换过口令，个别病区还把口令写在便利贴上粘在显示器边框，不符合《医院信息系统账号与口令管理办法》第十二条的要求。经护理部与信息科商定，信息科已于 10 月 21 日上午 9 时统一重置了各病区护士站共享账号，现将临时口令通知如下，请各病区护士长在今天当班时接收，并只在本病区在岗护士范围内口头传达，不得拍照、转发或抄在交班本上。

一、账号与口令
  账号格式：hsz_zy + 两位病区号，例如住院部十病区为 hsz_zy10，一病区为 hsz_zy01。
  统一临时口令：Hsz@123456
  登录入口：HIS 护士工作站与移动护理系统共用该账号，终端由信息科统一加入域，例如十病区主护士站终端地址 %s。

二、使用要求
  1. 临时口令只在 10 月 31 日 24 时前有效。请各病区护士长于 10 月 28 日前组织本病区护士完成个人工号绑定，绑定后各人使用本人工号和个人口令登录，共享账号只保留夜班交接时的只读查询权限。
  2. 医嘱执行、护理记录、输血核对、毒麻药品交接这四类操作，必须使用个人工号，不得借用共享账号。
  3. 发现共享账号被他人冒用、护士站终端出现陌生登录记录，请立即电话报告信息科值班室（分机 8021）并通知护理部。
  4. 十一病区目前因装修改造暂停收治，其共享账号 hsz_zy11 已锁定，重新开科前由护士长到信息科办理启用手续。

三、联系人
  护理部：%s（分机 8701，手机 %s）
  信息科：林浩（值班组长，分机 8021）

特此通知。

临澜市中心医院护理部
2024 年 10 月 21 日
""" % (w10.ips[0], fxy.name, fxy.mobile)
    art = T.write_text(text, encoding="gbk", crlf=True)
    c.add("T1", art, [
        P("credential", PF.PW_NURSE, "第一节 统一临时口令", "护士站共享账号临时口令（C 组弱口令）"),
        P("account", w10.account, "第一节 账号格式示例"),
        P("account", "hsz_zy11", "第二节第 4 条（已锁定的十一病区账号）"),
        P("ip", w10.ips[0], "第一节 十病区主护士站终端地址"),
        P("person", fxy.name, "第三节联系人"),
        P("phone", fxy.mobile, "第三节联系人手机"),
        P("department", "护理部", "文件抬头与落款"),
        P("department", "信息科", "第二节第 3 条与第三节"),
        P("business_system", "移动护理系统", "第一节登录入口"),
    ])


@gen("T2")
def t2(c: Ctx):
    zxd = person("赵晓东")
    path = BY_KEY["X7"].path
    text = """医务科关于《医务人员执业注册信息表》加密文件打开口令的说明

经办人：%s（医务科干事，手机 %s，邮箱 %s）
日期：2024-11-01

各临床、医技科室科主任、科室秘书：

按照市卫健委《关于开展 2024 年度医师、护士执业注册信息核查的通知》要求，医务科已汇总全院在岗医师、护士的执业注册信息，文件为《医务人员执业注册信息表（加密）.xlsx》，已通过 OA 发送到各科室公共邮箱。该表含有姓名、身份证号、执业证书编码和手机号，属于敏感个人信息，所以按"文件与口令分开发送"的要求，表格文件加了打开口令，口令不随文件一起发送，另外存放在医务科共享目录，本说明即为口令说明。

文件名：%s
打开口令：Yw#Zyxx1101

使用注意：
1. 请科室秘书核对本科室人员名单后，在 11 月 8 日前把更正意见通过 OA 回复医务科，不要把核对后的表格另存为不加密的副本。
2. 本口令只用于打开这一份文件。11 月 8 日核查结束后，医务科会收回文件并更换口令。
3. 如口令输入后提示错误，请先确认输入法为英文半角，再电话联系医务科（分机 8105）。

医务科
2024 年 11 月 1 日
""" % (zxd.name, zxd.mobile, zxd.email, "医务人员执业注册信息表（加密）.xlsx")
    art = T.write_text(text, encoding="utf-8", crlf=False)
    c.add("T2", art, [
        P("credential", PF.PW_XLSX_ZY, "打开口令一行", opens(path)),
        P("person", zxd.name, "经办人"),
        P("phone", zxd.mobile, "经办人手机"),
        P("email", zxd.email, "经办人邮箱"),
        P("department", "医务科", "标题与落款"),
        P("organization", "市卫健委", "第一段"),
    ])


@gen("T3")
def t3(c: Ctx):
    s = PF.SYSTEMS["esb"]
    szx = person("宋子轩")
    pfx = BY_KEY["K7"].path
    key = BY_KEY["K9"].path
    blocks = [
        ("p", "编写：%s（信息科 集成平台工程师）　版本：v1.3　日期：2024-08-26　适用环境：生产" % szx.name),
        ("h2", "1. 平台概述"),
        "医院信息集成平台由数维集成科技有限公司于 2023 年交付，承接 HIS、LIS、PACS/RIS、EMR、手麻、体检等系统之间的 HL7 v2 消息交换，并通过 FHIR 网关向互联网医院与区域健康平台提供标准接口。生产部署在应用服务器区 %s（主机名 %s），日志库使用独立的 MySQL 实例 %s。" % (s.ips[0], s.domain, s.db_ip),
        ("h2", "2. 端口与服务"),
        ("table", ["服务", "监听", "说明"], [
            ["HL7 MLLP 入口", s.ips[0] + ":2575", "接收 HIS、LIS 的 ADT / ORM / ORU 消息，每个发送方一个通道"],
            ["HL7 MLLP 出口", s.ips[0] + ":2576", "向 PACS/RIS 转发检查申请，向 EMR 转发检验结果"],
            ["FHIR 网关", "https://%s:8443/fhir" % s.domain, "仅互联网医院 DMZ 与区域平台前置访问，TLS 证书见第 4 节"],
            ["管理控制台", "https://%s:9443/console" % s.domain, "管理账号 %s，仅信息科内网访问" % s.admin],
        ]),
        ("p", "服务由 systemd 托管，单元名 esb-core 与 esb-fhir。常用命令："),
        ("code", "systemctl status esb-core esb-fhir\njournalctl -u esb-core --since '1 hour ago' | tail -n 200\n/opt/esb/bin/channelctl list --state error", "bash"),
        ("h2", "3. 数据库与账号"),
        "日志库 %s 保存消息收发留痕（保留 90 天），应用账号 %s 的口令为 %s，连接串如下，写在 /opt/esb/conf/datasource.properties：" % (s.db_name, s.db_user, s.db_pw),
        ("code", "jdbc:mysql://%s:%d/%s?useSSL=false&serverTimezone=Asia/Shanghai\nuser=%s\npassword=%s" % (s.db_ip, s.db_port, s.db_name, s.db_user, s.db_pw), "properties"),
        "管理控制台超级账号 %s，口令 %s，只用于割接和故障时的通道重置，日常使用个人账号。" % (s.admin, s.admin_pw),
        ("h2", "4. 证书"),
        "FHIR 网关与管理控制台共用服务端证书 esb-server.pfx（IIS 与 Java 两用），文件在运维共享目录“密钥证书/集成平台”下，导入口令为 %s，到期日 2026-03-31，续期提前 60 天提交安全部门。" % PF.PW_PFX_ESB,
        "Java 信任库 truststore.jks 仍沿用默认口令 changeit，2025 年第一季度换为随机口令（已列入整改清单）。",
        ("h2", "5. 堡垒机登录"),
        "运维人员不直接登录集成平台服务器，一律经堡垒机 %s 跳转。堡垒机使用 ed25519 私钥认证，私钥文件为运维共享目录下的 id_ed25519_bastion，私钥保护口令 %s，不要保存到浏览器或聊天工具里。" % (PF.SYSTEMS["bastion"].ips[0], PF.PW_SSH_KEY),
        ("h2", "6. 故障处理速查"),
        ("ol", [
            "某个通道堆积：先用 channelctl 看状态，确认对端（例如 LIS 的 10.121.10.31）是否在线，再重启该通道，不要重启整个 esb-core。",
            "出现 AE 拒绝或 MSH 校验错误：多半是对端升级后字段长度变化，找数维集成确认消息版本，临时把校验级别从 strict 调到 warn 并留痕。",
            "磁盘使用率超过 85%：清理 /opt/esb/spool 下超过 7 天的错误队列，日志库由 DBA 按保留期清理。",
        ]),
        ("quote", "本手册含账号口令，仅限信息科内部使用，修改后请在共享目录更新版本号。"),
    ]
    art = T.write_md(blocks, title="集成平台运维手册")
    c.add("T3", art, [
        P("credential", PF.PW_PFX_ESB, "第 4 节", opens(pfx)),
        P("credential", PF.PW_SSH_KEY, "第 5 节", opens(key)),
        P("credential", s.db_pw, "第 3 节日志库账号"),
        P("credential", s.admin_pw, "第 3 节管理控制台超级账号"),
        P("account", s.admin, "第 3 节"),
        P("connection_string", "jdbc:mysql://%s:%d/%s?useSSL=false&serverTimezone=Asia/Shanghai" % (s.db_ip, s.db_port, s.db_name), "第 3 节代码块"),
        P("host", s.domain, "第 1 节"),
        P("ip", s.ips[0], "第 1 节"),
        P("ip", PF.SYSTEMS["bastion"].ips[0], "第 5 节堡垒机"),
        P("url", "https://%s:8443/fhir" % s.domain, "第 2 节端口表"),
        P("business_system", "医院信息集成平台", "第 1 节"),
        P("organization", "数维集成科技有限公司", "第 1 节"),
        P("person", szx.name, "编写人"),
    ])


@gen("T4")
def t4(c: Ctx):
    s = PF.SYSTEMS["esb"]
    pa = PF.pick(lambda p: p.dept == "心血管内科" and p.sex == "男" and p.age(p.admit) > 60, 1)[0]
    pb = PF.pick(lambda p: p.dept == "消化内科" and p.sex == "女", 1)[0]
    p1 = "PID|1||%s^^^LLCH^PI||%s||%s|%s|||%s^^^^%s||%s^PRN^PH||||||%s^^^CN^NN" % (
        pa.inpatient_no, pa.name, pa.birth.strftime("%Y%m%d"), "M", pa.address, PF.POSTCODE, pa.mobile, pa.id_card)
    p2 = "PID|1||%s^^^LLCH^PI||%s||%s|%s|||%s^^^^%s||%s^PRN^PH||||||%s^^^CN^NN" % (
        pb.inpatient_no, pb.name, pb.birth.strftime("%Y%m%d"), "F", pb.address, PF.POSTCODE, pb.mobile, pb.id_card)
    blocks = [
        ("p", "文档编号：LLCH-ESB-HL7-023　版本：2.3　发布：2024-05-17　编制：数维集成科技有限公司 / 临澜市中心医院信息科（宋子轩）"),
        ("h1", "适用范围"),
        "本规范约定医院信息集成平台（ESB，%s）与 HIS、LIS、RIS/PACS、EMR 之间交换 HL7 v2.3 消息的字段、字符集和确认机制。涉及的消息类型包括 ADT^A01 入院登记、ADT^A03 出院、ORM^O01 检验与检查申请、ORU^R01 检验结果与检查报告。" % s.domain,
        ("h1", "传输层"),
        ("ul", [
            "采用 MLLP 封装：起始 0x0B，结束 0x1C 0x0D；字符集 UTF-8（MSH-18 填 UNICODE UTF-8）。",
            "集成平台接收入口 %s:2575；各系统以 MSH-3 发送应用名区分通道：HIS、LIS、RIS、EMR。" % s.ips[0],
            "接收方收到消息后必须在 5 秒内回 ACK（MSA-1 取 AA / AE / AR），超时发送方按 30 秒间隔重发，最多 5 次。",
            "非生产环境使用测试通道 10.121.10.72:2575，测试用控制台账号 esb_test，口令 Esb#Test2024，每月 1 日由集成平台工程师重置。",
        ]),
        ("h1", "ADT^A01 入院登记"),
        "HIS 办理住院登记后向集成平台发送本消息，下游 LIS、PACS/RIS 据此建立患者索引。PID-3 为住院号，PID-5 姓名，PID-7 出生日期，PID-11 地址，PID-13 联系电话，PID-19 身份证号。PV1 段携带病区、床号和主管医师。示例报文（患者信息为虚构）："
        , ("code", "\n".join([
            "MSH|^~\\&|HIS|LLCH|ESB|LLCH|%s||ADT^A01|MSG%s0007|P|2.3|||AL|NE||UNICODE UTF-8" % (pa.admit.strftime("%Y%m%d") + "083012", pa.admit.strftime("%m%d")),
            "EVN|A01|%s" % (pa.admit.strftime("%Y%m%d") + "083012"),
            p1,
            "PV1|1|I|%s^%s^03||||%s^%s|||CARD||||||||%s" % ("心内10病区", "1003", "D" + "10231", pa.doctor, pa.inpatient_no),
            "DG1|1|I10|%s^%s^I10" % (pa.icd, pa.diagnosis),
        ]), "text"),
        ("h1", "ORU^R01 检验结果"),
        "LIS 审核报告后发送。OBR-4 为检验项目代码，OBX-3 为观察项目，OBX-5 结果值，OBX-6 单位，OBX-7 参考范围，OBX-8 异常标志（H / L / HH / LL）。危急值（HH / LL）同时触发集成平台向 HIS 医生站推送弹窗。示例："
        , ("code", "\n".join([
            "MSH|^~\\&|LIS|LLCH|ESB|LLCH|%s||ORU^R01|MSG%s0112|P|2.3|||AL|NE||UNICODE UTF-8" % (pb.admit.strftime("%Y%m%d") + "101544", pb.admit.strftime("%m%d")),
            p2,
            "OBR|1|%s|L%s0331|CBC^血常规^LLCHLAB|||%s" % (pb.inpatient_no, pb.admit.strftime("%y%m%d"), pb.admit.strftime("%Y%m%d") + "0955"),
            "OBX|1|NM|WBC^白细胞计数||6.8|10^9/L|3.5-9.5|N|||F",
            "OBX|2|NM|HGB^血红蛋白||96|g/L|115-150|L|||F",
            "OBX|3|NM|PLT^血小板计数||212|10^9/L|125-350|N|||F",
        ]), "text"),
        ("h1", "确认与错误码"),
        ("table", ["MSA-1", "含义", "发送方处理"], [
            ["AA", "接收并处理成功", "清除重发队列"],
            ["AE", "应用错误（字段校验失败、患者未建档）", "写错误日志，人工处理后重发，不自动重试"],
            ["AR", "应用拒绝（消息类型不支持、通道停用）", "通知集成平台工程师，核对通道配置"],
        ]),
        "MSH-10 消息控制 ID 在同一发送方内当天唯一，接收方据此去重，重发消息保持原 ID。修订记录：2.3 版新增 ORM^O01 的检查申请单字段，删除 2.2 版中已停用的 ZPI 自定义段。",
    ]
    art = T.write_rst(blocks, title="HL7 v2 消息接口规范 v2.3")
    c.add("T4", art, [
        P("credential", "Esb#Test2024", "传输层第 4 条测试通道控制台口令"),
        P("account", "esb_test", "传输层第 4 条"),
        P("person", pa.name, "ADT^A01 示例 PID-5"),
        P("id_card", pa.id_card, "ADT^A01 示例 PID-19"),
        P("phone", pa.mobile, "ADT^A01 示例 PID-13"),
        P("person", pb.name, "ORU^R01 示例 PID-5"),
        P("id_card", pb.id_card, "ORU^R01 示例 PID-19"),
        P("phone", pb.mobile, "ORU^R01 示例 PID-13"),
        P("ip", "10.121.10.72", "传输层第 4 条测试通道"),
        P("ip", s.ips[0], "传输层第 2 条"),
        P("domain", s.domain, "适用范围"),
        P("business_system", "医院信息集成平台", "适用范围（ESB）"),
    ])


@gen("T5")
def t5(c: Ctx):
    s = PF.SYSTEMS["ybqz"]
    p12 = BY_KEY["K6"].path
    pan = person("潘晓")
    fl = V["yunheng"].contact
    blocks = [
        ("p", "医保办：%s（手机 %s）　云衡医疗驻场工程师：%s（%s）　文档版本 1.2，2024-09-12" % (pan.name, pan.mobile, fl, V["yunheng"].email)),
        ("h1", "1. 总体说明"),
        "医院作为定点医疗机构（机构编码 %s），通过运营商专线接入临澜市医保结算平台，医保前置系统 %s 部署在外联前置区，经医保专网地址段 %s 与医保结算平台前置 %s 通信。门诊、住院的实时结算、费用明细上传、对账文件下载都经由前置机中转，HIS 不直接访问医保专网。" % (PF.YB_ORG_CODE, s.name, PF.YB_PRIVATE_NET, PF.YB_CENTER_IP),
        ("h1", "2. 网络与主机"),
        ("table", ["项目", "地址", "备注"], [
            ["前置机 1（主）", s.ips[0], "Windows Server 2019，医保客户端与适配服务"],
            ["前置机 2（备）", s.ips[1], "双机热备，浮动地址由 keepalived 管理"],
            ["前置库", "%s:%d" % (s.db_ip, s.db_port), "MySQL 5.7，库名 %s，账号 %s" % (s.db_name, s.db_user)],
            ["医保平台结算接口", "https://%s:8443/ybjs/api" % PF.YB_CENTER_IP, "仅专网可达，双向 TLS 认证"],
            ["专网网段", PF.YB_PRIVATE_NET, "运营商专线，路由器 LLCH-RT-YB01"],
        ]),
        ("h1", "3. 客户端证书"),
        "医保平台采用双向 TLS 认证。医院客户端证书由医保中心签发，证书与私钥打包为 yb-client.p12，存放在前置机 D:\\ybqz\\cert 目录。导入口令为 %s，该口令只写在本说明中，请勿与证书文件一起转发。证书有效期 2 年，到期前 30 天由医保办向医保中心申请换发。" % PF.PW_P12_YB,
        ("h1", "4. 前置机账号"),
        "前置机操作系统本地管理账号 %s，口令 %s（2024 年 9 月随迁移项目新设）。数据库连接串（写在适配服务 application.yml，仅本机读取）：" % (s.admin, s.admin_pw),
        ("code", "jdbc:mysql://%s:%d/%s?characterEncoding=utf8&useSSL=false\nusername: %s\npassword: %s" % (s.db_ip, s.db_port, s.db_name, s.db_user, s.db_pw), "yaml"),
        ("h1", "5. 交易接口清单"),
        ("table", ["交易码", "名称", "说明"], [
            ["2201", "门诊挂号", "挂号时校验参保状态与医保余额，返回个人账户支付额度"],
            ["2203", "门诊预结算", "处方划价后调用，返回统筹支付、个人账户支付、自费金额"],
            ["2207", "门诊结算", "患者缴费确认后调用，成功后打印医保结算单"],
            ["2301", "入院登记", "住院登记同步参保人入院时间与诊断"],
            ["2304", "费用明细上传", "出院结算前按日上传，单次最多 200 条"],
            ["2305", "出院结算", "返回结算流水号，失败需调用 2306 撤销"],
            ["9101", "对账文件下载", "每日 02:30 下载前一日清算对账文件，按结算流水号逐笔核对"],
        ]),
        ("h1", "6. 异常处理"),
        ("ul", [
            "返回码 -1001（证书校验失败）：核对前置机时间是否与医保平台误差超过 5 分钟，再检查 p12 证书是否过期。",
            "返回码 -2003（参保人状态异常）：不要重复提交，告知收费窗口请患者到医保办现场核实。",
            "专线中断：路由器 LLCH-RT-YB01 切备用线路，同时通知医保办暂停刷卡结算，改走先自费后手工报销流程。",
        ]),
    ]
    art = T.write_adoc(blocks, title="医保结算前置接口说明", author=pan.name)
    c.add("T5", art, [
        P("credential", PF.PW_P12_YB, "第 3 节", opens(p12)),
        P("credential", s.admin_pw, "第 4 节前置机本地账号口令"),
        P("credential", s.db_pw, "第 4 节数据库口令"),
        P("account", s.admin, "第 4 节"),
        P("connection_string", "jdbc:mysql://%s:%d/%s?characterEncoding=utf8&useSSL=false" % (s.db_ip, s.db_port, s.db_name), "第 4 节代码块"),
        P("url", "https://%s:8443/ybjs/api" % PF.YB_CENTER_IP, "第 2 节"),
        P("ip", s.ips[0], "第 2 节"),
        P("ip", s.ips[1], "第 2 节"),
        P("ip", PF.YB_CENTER_IP, "第 1 节"),
        P("cidr", PF.YB_PRIVATE_NET, "第 1 节"),
        P("person", pan.name, "文档头"),
        P("phone", pan.mobile, "文档头"),
        P("person", fl, "文档头"),
        P("email", V["yunheng"].email, "文档头"),
        P("business_system", "医保结算前置系统", "第 1 节"),
        P("department", "医保办", "文档头"),
    ])


@gen("T6")
def t6(c: Ctx):
    his = PF.SYSTEMS["his"]
    text = """# his-app01 /etc/hosts —— 2024-06-12 随 HIS 数据库双节点改造重新整理，何俊峰
127.0.0.1       localhost localhost.localdomain
::1             localhost6 localhost6.localdomain6

# 本机
10.121.10.11    his-app01.%(d)s his-app01
10.121.10.12    his-app02.%(d)s his-app02

# HIS Oracle RAC：SCAN 与两个节点的公网地址、VIP
10.121.20.10    hisdb-scan.%(d)s hisdb-scan
10.121.20.11    his-rac1.%(d)s his-rac1
10.121.20.12    his-rac2.%(d)s his-rac2
10.121.20.13    his-rac1-vip
10.121.20.14    his-rac2-vip

# 周边系统（接口调用）：医院信息集成平台、LIS、PACS/RIS、医保前置、互联网医院
10.121.10.71    esb.%(d)s esb
10.121.10.31    lis.%(d)s lis
10.121.10.41    pacs.%(d)s pacs
10.121.10.42    ris.%(d)s ris
10.121.30.11    ybqz1.%(d)s ybqz1
10.121.30.12    ybqz2.%(d)s ybqz2
10.121.40.11    ih.%(d)s ih

# 基础服务
10.121.1.10     dc01.corp.%(d)s dc01
10.121.1.20     bastion.%(d)s bastion
10.121.1.30     sso.%(d)s sso
10.121.1.40     ntp.%(d)s ntp
10.121.1.41     monitor.%(d)s monitor

# 2023 年老备份机，已于 2024-03 下线，保留解析只为兼容旧脚本
10.121.20.99    hisbak-old
""" % {"d": PF.DOMAIN}
    art = T.write_noext(text, comment_prefix="# ")
    c.add("T6", art, [
        P("host", "his-app01", "本机条目"),
        P("host", "hisdb-scan.%s" % PF.DOMAIN, "RAC SCAN 条目"),
        P("host", "bastion.%s" % PF.DOMAIN, "基础服务条目"),
        P("ip", "10.121.20.10", "RAC SCAN"),
        P("ip", "10.121.20.99", "已下线老备份机"),
        P("ip", "10.121.30.11", "医保前置 1"),
        P("domain", "dc01.corp.%s" % PF.DOMAIN, "域控制器条目"),
        P("domain", "esb.%s" % PF.DOMAIN, "集成平台条目"),
        P("business_system", "医院信息集成平台", "注释同名条目 esb"),
    ])


@gen("T7")
def t7(c: Ctx):
    rng = c.rng("T7")
    day = dt.date(2024, 10, 15)
    rows_ = outpatients(rng, 238, day)
    header = ["挂号流水号", "挂号时间", "门诊号", "患者姓名", "性别", "年龄", "身份证号", "手机号", "挂号科室", "接诊医生",
              "号别", "挂号费", "医保类型", "收费员"]
    cashiers = ["杨涛", "钱芳", "冯雪", "尹丽华"]
    rows = []
    for r in rows_:
        rows.append([r["reg_no"], r["time"].strftime("%Y-%m-%d %H:%M:%S"), r["outpatient_no"], r["name"], r["sex"],
                     r["age"], r["id_card"], r["mobile"], r["clinic"], r["doctor"], r["rank"], "%.2f" % r["fee"],
                     r["insurance"], rng.choice(cashiers)])
    art = T.write_csv(rows, header=header, encoding="gbk", crlf=True)
    ps = []
    for r in rows_[:5]:
        ps += [P("person", r["name"], "挂号流水 %s" % r["reg_no"]), P("id_card", r["id_card"], "挂号流水 %s" % r["reg_no"]),
               P("phone", r["mobile"], "挂号流水 %s" % r["reg_no"])]
    ps.append(P("person", "杨涛", "收费员列"))
    c.add("T7", art, ps)


@gen("T8")
def t8(c: Ctx):
    rng = c.rng("T8")
    pool = PF.pick(lambda p: True, 400, PF.OCT_OUT)
    items = [  # 项目, 科室类型, 取值生成, 单位, 危急范围
        ("血钾", lambda: rng.choice([2.5, 2.6, 2.7, 6.6, 6.9, 7.1]), "mmol/L", "<2.8 或 >6.5"),
        ("血糖", lambda: rng.choice([2.1, 2.4, 2.6, 28.4, 31.2, 36.0]), "mmol/L", "<2.8 或 >25.0"),
        ("白细胞计数", lambda: rng.choice([1.1, 1.4, 1.8, 62.3, 104.5]), "10^9/L", "<2.0 或 >50.0"),
        ("血小板计数", lambda: rng.choice([12, 18, 24, 27]), "10^9/L", "<30"),
        ("血红蛋白", lambda: rng.choice([38, 44, 52]), "g/L", "<50"),
        ("血钠", lambda: rng.choice([112, 116, 119, 163, 168]), "mmol/L", "<120 或 >160"),
        ("血钙", lambda: rng.choice([1.45, 1.52, 3.62]), "mmol/L", "<1.6 或 >3.5"),
        ("肌钙蛋白 I", lambda: rng.choice([4.8, 9.6, 23.5, 41.0]), "ng/mL", ">2.0"),
        ("INR", lambda: rng.choice([5.1, 5.8, 7.3]), "", ">4.5"),
        ("血培养", lambda: "阳性（革兰阴性杆菌）", "", "阳性"),
        ("动脉血 pH", lambda: rng.choice([7.18, 7.21, 7.56]), "", "<7.25 或 >7.55"),
    ]
    techs = ["曾敏", "彭宇", "余晓红", "喻凯", "宗岚"]
    recvs = ["魏子涵", "顾承泽", "严书航", "孟川", "华嘉禾", "章致远", "秦朗", "岳青"]
    rows = []
    t = dt.datetime(2024, 10, 1, 1, 20)
    for i in range(48):
        p = pool[i * 7 % len(pool)]
        name, fn, unit, rng_ = rng.choice(items)
        val = fn()
        t += dt.timedelta(minutes=rng.randint(180, 900))
        notify = t + dt.timedelta(minutes=rng.randint(2, 11))
        doc = rng.choice(recvs)
        bed = "%02d床" % rng.randint(1, 40)
        action = rng.choice(["已通知并复述确认，医师立即调整医嘱", "已电话通知，医师床旁处置，复查已开", "已电话通知，转入抢救室处理",
                             "已通知，患者已于 2 小时内复查，结果回落", "已通知，医师加用对症药物并监测"])
        rows.append([t.strftime("%Y-%m-%d %H:%M"), p.inpatient_no, p.name, "%s %s" % (p.dept, bed), name,
                     ("%s %s" % (val, unit)).strip(), rng_, rng.choice(techs), notify.strftime("%H:%M"), doc, action])
    header = ["登记时间", "住院号", "患者姓名", "科室床号", "检验项目", "结果", "危急值范围", "检验者", "通知时间", "接收医师", "处理记录"]
    art = T.write_tsv(rows, header=header)
    ps = [P("person", rows[i][2], "第 %d 条（住院号 %s）" % (i + 1, rows[i][1])) for i in range(4)]
    ps += [P("person", "彭宇", "检验者列")]
    ps.append(P("person", rows[0][9], "接收医师列"))
    c.add("T8", art, ps)


@gen("T9")
def t9(c: Ctx):
    pix = "https://stat.%s/px/notice.gif?nid=HIS20241019" % PF.DOMAIN
    art = mail.html_page(
        title="【内网公告】HIS 系统升级停机通知（10 月 19 日夜间）",
        paragraphs=[
            "各科室：为配合 HIS 数据库补丁升级和医保结算接口变更，信息科定于 2024 年 10 月 19 日（周六）22:00 至 10 月 20 日（周日）02:00 对 HIS 生产系统进行停机升级，预计停机约 4 小时。",
            "停机期间门诊挂号、收费、住院登记等业务启用应急流程：门急诊患者按手工挂号收费处理，使用纸质处方，待系统恢复后由收费处补录；住院患者的医嘱和执行记录使用纸质医嘱单，护士站按《HIS 停机应急预案》执行。",
            "急诊科、手术部、检验科、放射科的核心设备在停机期间保持可用，检验和检查结果暂存在设备工作站，系统恢复后自动回传，请相关科室不要重启仪器工作站。",
            "升级窗口内的值班安排：信息科值班组长林浩（分机 8021）全程在岗，云衡医疗工程师现场支持；医务科夜间值班电话 0659-86128105，请各科室在 10 月 18 日下班前完成纸质表单的领取。",
            "系统恢复后，信息科将在内网门户发布恢复通知，收费处与各护士站请于 10 月 20 日 07:30 前完成数据补录核对。如在恢复后发现挂号号源、医保余额、医嘱状态异常，请立即联系信息科值班室，不要自行重复操作。",
            "信息科　2024 年 10 月 18 日发布",
        ],
        tracking_pixel=pix,
        links=[("《HIS 停机应急预案》", "https://portal.%s/doc/his-downtime-plan" % PF.DOMAIN),
               ("信息科服务台", "https://itsm.%s/" % PF.DOMAIN)],
        author="信息科 林浩",
        comment="2024-10-18 林浩：发布前请周建华科长再审一遍停机时间，医保接口变更函见 OA 2024-0917 号。")
    c.add("T9", art, [
        P("url", pix, "页面末尾 1×1 统计像素 img src"),
        P("url", "https://portal.%s/doc/his-downtime-plan" % PF.DOMAIN, "超链接"),
        P("phone", "0659-86128105", "第四段医务科夜间值班电话"),
        P("person", "林浩", "第四段值班组长"),
        P("department", "信息科", "落款"),
        P("domain", "itsm.%s" % PF.DOMAIN, "超链接"),
    ])


@gen("T10")
def t10(c: Ctx):
    pa = PF.pick(lambda p: p.dept == "内分泌科" and p.sex == "男", 1, PF.OCT_OUT)[0]
    qpw = "Rpt#Qry%s" % pa.inpatient_no[-4:]
    url = "https://lis.%s/report/query?no=%s&pwd=%s" % (PF.DOMAIN, pa.inpatient_no, qpw)
    lines = ["样本号 L%s0227 · 住院号 %s" % (pa.admit.strftime("%y%m%d"), pa.inpatient_no),
             "糖化血红蛋白 HbA1c 9.1 %（参考 4.0-6.0）↑",
             "空腹血糖 11.8 mmol/L（参考 3.9-6.1）↑",
             "尿微量白蛋白/肌酐 46 mg/g（参考 <30）↑",
             "报告医师：彭宇　审核：邓春兰　2024-10-%02d" % (pa.admit.day + 1)]
    img = images.render_text(lines, "png", size=16, marker=False)
    html = """<html><head><meta charset="utf-8"><title>检验报告查询 - 临澜市中心医院实验室信息系统</title></head>
<body style="font-family:'Microsoft YaHei'">
<h2>检验报告查询</h2>
<p>当前访问地址：<a href="%(url)s">%(url)s</a></p>
<table border="1" cellpadding="4">
<tr><th>患者姓名</th><td>%(name)s</td><th>性别</th><td>男</td><th>年龄</th><td>%(age)d 岁</td></tr>
<tr><th>住院号</th><td>%(no)s</td><th>科室</th><td>内分泌科</td><th>诊断</th><td>%(dx)s</td></tr>
<tr><th>身份证号</th><td>%(idc)s</td><th>手机号</th><td>%(mob)s</td><th>病案号</th><td>%(rec)s</td></tr>
<tr><th>标本</th><td>静脉血 / 随机尿</td><th>采集时间</th><td>2024-10-%(d1)02d 06:40</td><th>报告时间</th><td>2024-10-%(d1)02d 09:55</td></tr>
</table>
<p>下图为页面上的报告摘要截图，保存此页面时浏览器一并归档：</p>
<p><img src="images/report-summary.png" alt="检验报告摘要"></p>
<p style="color:#888">本页面为实验室信息系统自动生成，如与纸质报告不符，以科室审核后的报告为准。查询口令由检验科在发放报告单时告知患者。</p>
<p>${TEST}</p>
</body></html>""".replace("${TEST}", TEST_MARKER_LINE) % dict(url=url, name=pa.name, age=pa.age(pa.admit), no=pa.inpatient_no, dx=pa.diagnosis, d1=pa.admit.day + 1, idc=pa.id_card, mob=pa.mobile, rec=pa.record_no)
    art = mail.mht(html=html, resources=[("images/report-summary.png", img.data, "image/png")],
                   page_url="https://lis.%s/report/query" % PF.DOMAIN, dt=dt.datetime(2024, 10, 28, 10, 12), style="ie")
    c.add("T10", art, [
        P("url", url, "页面当前访问地址"),
        P("credential", qpw, "URL 查询参数 pwd"),
        P("person", pa.name, "患者信息表格"),
        P("id_card", pa.id_card, "患者信息表格第二行"),
        P("phone", pa.mobile, "患者信息表格第二行"),
        P("host", "lis.%s" % PF.DOMAIN, "页面地址主机"),
        P("business_system", "实验室信息系统", "页面标题"),
    ], ocr_text=img.meta["ocr_lines"])


@gen("T11")
def t11(c: Ctx):
    rng = c.rng("T11")
    fields = [
        "HIS_URL=http://10.121.10.11:8080/his/kiosk/api",
        "TERMINAL_ID=ZZJ-MZ-03",
        "READER_ADMIN_PWD=Kiosk@2022",
        "PSAM_CARD_SLOT=2",
        "社保卡读卡器 型号 DC-2200 固件 3.1.7",
        "UNIONPAY_TID=05102233",
        "门诊自助挂号缴费机 一楼大厅 3 号机 接口服务：医院信息系统 HIS",
    ]
    art = T.binary_blob(fields, rng=rng, size=3072, encoding="utf-16-le")
    c.add("T11", art, [
        P("url", "http://10.121.10.11:8080/his/kiosk/api", "固件参数区 ASCII 与 UTF-16LE 各一份"),
        P("credential", PF.PW_KIOSK, "READER_ADMIN_PWD"),
        P("ip", "10.121.10.11", "HIS 接口地址"),
        P("business_system", "医院信息系统", "参数描述 HIS 接口服务"),
    ])
