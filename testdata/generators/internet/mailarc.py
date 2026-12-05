"""邮件与压缩包（芃屿科技）：口令库通知、外包坐席加密资料包与口令邮件、白帽漏洞报告转发、
HTML 安全提醒、汇岚支付结算 msg、Foxmail GBK 周报；以及 zip / 7z / rar / tar / gz / bz2 / xz 与一个改名的 zip。"""
from __future__ import annotations

from fmtkit import archive as A
from fmtkit import ids
from fmtkit import mail as M
from fmtkit import msg as MSG

from ._util import ENC_ZIP, ENC_ZIP_PW, KDBX_PATH, KDBX_PW, MARK, P, dt

XM = "Microsoft Outlook 16.0"
FS = "\\\\fs01.corp.pengyu-tech.example"


def _a(s):
    return (s["name"], s["email"])


def build(c, ctx):
    _mails(c, ctx)
    _archives(c, ctx)


def _seat_entries(c, ctx):
    """外包坐席开通资料：40 名知微客服坐席的姓名、身份证号、手机号与工单系统初始账号。"""
    r = c.rng(ENC_ZIP + "#seats")
    rows = ["序号,姓名,身份证号,手机,坐席工号,工单系统账号,初始口令"]
    for i in range(40):
        rows.append("%d,%s,%s,%s,ZW%04d,zw%04d,%s" % (i + 1, ids.person_name(r), ids.id_card(r), ids.mobile(r),
                                                     3101 + i, 3101 + i, ctx.PW["kefu"]))
    readme = "\n".join([MARK, "知微客服 11 月新增坐席开通清单", "开通人：卜子健", "坐席区网段 10.81.104.0/24",
                        "工单系统 https://%s" % ctx.SYS["kefu"]["host"], ""])
    return [("坐席开通清单.csv", "\n".join(rows) + "\n"), ("说明.txt", readme)]


# ============================================================================ 邮件
def _mails(c, ctx):
    S, PW, D, ORG = ctx.SYS, ctx.PW, ctx.D, ctx.ORG
    me = ctx.person

    # 1. KeePass 口令库启用通知：主口令写在正文
    rel = "邮件/SRE/2026-09-30 SRE生产口令库上线（主口令见正文）.eml"
    sender = me("卢景行")
    tos = [me(n) for n in ("凌峰", "宁思远", "滕书豪", "骆诗雨", "聂远", "鄢家豪")]
    body = "\n".join([
        "各位：",
        "",
        "密钥台账复核里发现 Excel 隐藏页存口令的问题，今天起生产口令统一放进 KeePass。",
        "文件放在 %s\\SRE\\%s" % (FS, KDBX_PATH.split("/", 1)[1].replace("/", "\\")),
        "主口令 %s ，只在本组内使用，十二月轮换。" % KDBX_PW,
        "",
        "已录入：堡垒机 sysadmin、AD 域管理员、Jenkins、MinIO 根账号、网络设备 netops。",
        "Harbor、Grafana、ES 还在台账里的那几条，本周内请各自负责人迁过来后把台账那一行删掉。",
        "",
        "卢景行",
        "SRE 运维部 %s" % sender["ext"],
    ])
    art = M.eml(subject="SRE 生产口令库上线", sender=_a(sender), to=[_a(s) for s in tos], text=body,
                dt=dt(9, 30, 18, 40), x_mailer=XM)
    c.add(rel, art, fmt="eml", features=["unc_path"],
          scenario="SRE 负责人卢景行 9 月 30 日群发给本组的 KeePass 上线通知，正文直接写了口令库主口令和共享盘路径",
          planted=[P("credential", KDBX_PW, "正文第 2 段", "用于打开 " + KDBX_PATH),
                   P("person", "卢景行", "发件人"), P("email", sender["email"], "From")] +
                  [P("email", s["email"], "To") for s in tos[:4]] + [P("phone", sender["ext"], "签名")],
          risks=["plaintext_credential", "privileged_account_exposure", "external_reference_honeytoken"])

    # 2. 给知微客服发加密的坐席开通资料
    V = ctx.VENDOR["知微客服"]
    vmail = "jing.chunyan@" + V["domain"]
    sender = me("麦嘉琪")
    att = A.encrypted_zip(_seat_entries(c, ctx), password=ENC_ZIP_PW, rng=c.rng("邮件/附件/坐席资料.zip"),
                          dt=dt(11, 1, 14))
    rel = "邮件/客服部/知微新坐席开通资料（附件已加密）.eml"
    art = M.eml(subject="11 月新增坐席开通资料", sender=_a(sender), to=(V["contact"], vmail), cc=[_a(me("卜子健"))],
                text="景经理：\n\n大促加的 40 席已在工单系统里建好，ZW3101 到 ZW3140，11 月 5 日早班开始排。"
                     "清单里有身份证号，按法务要求打了包加密，解压码我等会儿回这封邮件给你。\n"
                     "上岗前保密承诺书要签完扫描回传，没签的工单系统会先冻结。\n\n麦嘉琪\n客服部 %s" % sender["mobile"],
                attachments=[("知微坐席开通资料.zip", att.data, "application/zip")], dt=dt(11, 1, 14, 5), x_mailer=XM)
    c.add(rel, art, fmt="eml", features=["attachment", "password_required"], password=ENC_ZIP_PW,
          scenario="客服主管麦嘉琪 11 月 1 日把外包新坐席开通资料加密后发给知微客服驻场经理",
          planted=[P("email", vmail, "To"), P("person", "麦嘉琪", "发件人"), P("phone", sender["mobile"], "签名"),
                   P("person", "卜子健", "Cc"), P("email", me("卜子健")["email"], "Cc")],
          risks=["bulk_pii_exposure"])

    # 3. 口令随后发给同一个人，还抄送了知微的公共邮箱
    rel = "邮件/客服部/Re 坐席资料压缩包口令.eml"
    art = M.eml(subject="Re: 11 月新增坐席开通资料", sender=_a(sender), to=(V["contact"], vmail),
                cc=[("知微客服排班组", "paiban@" + V["domain"])],
                text="景经理：\n\n解压码 %s\n排班组那边如果要看，我们共享盘留档的 %s 也是这个码，"
                     "不用再找我要。\n\n麦嘉琪" % (ENC_ZIP_PW, ENC_ZIP),
                in_reply_to="<seat-1101@%s>" % D, dt=dt(11, 1, 14, 9), x_mailer=XM)
    c.add(rel, art, fmt="eml",
          scenario="麦嘉琪对着坐席开通邮件点了“回复”补发解压码，收件人还是景春燕，"
                   "又顺手抄送了知微排班组的公共邮箱，加密等于没起作用",
          planted=[P("credential", ENC_ZIP_PW, "正文",
                     "用于打开 %s；也用于打开 邮件/客服部/知微新坐席开通资料（附件已加密）.eml 的附件" % ENC_ZIP),
                   P("email", "paiban@" + V["domain"], "Cc"), P("email", vmail, "To")],
          risks=["plaintext_credential"])

    # 4. 转发：白帽通过 SRC 提交的公开桶报告（message/rfc822 附件）
    hmail = "whitehat.l0ng@src-reporter.example"
    leak_url = "https://py-app-public.oss.%s/export/user_profile_20260812.csv" % D
    orig = M.eml(subject="[SRC-2026-0817] 对象存储桶匿名可列目录，含用户资料导出", sender=("l0ng", hmail),
                 to=("芃屿 SRC", "src@" + D),
                 text="你好：\n\n桶 py-app-public 允许匿名 ListObjects，export/ 目录下有用户资料导出文件，例如\n%s\n"
                      "文件里有手机号和收货地址，我只下载了前 20 行用于验证，已删除。\n"
                      "桶策略里同时能看到 MinIO 根账号 minio-root 的访问密钥配置痕迹。\n\nl0ng" % leak_url,
                 dt=dt(8, 17, 1, 12), x_mailer="Thunderbird 128.3")
    rel = "邮件/安全部/Fw SRC-2026-0817 对象存储桶匿名可列目录.eml"
    art = M.eml(subject="Fw: [SRC-2026-0817] 对象存储桶匿名可列目录，含用户资料导出", sender=_a(me("佟一帆")),
                to=[_a(me("阎子墨")), _a(me("骆诗雨"))], cc=[_a(me("柏文清"))],
                text="阎总、诗雨：\n\n白帽凌晨提交的报告，原件附后。我已经把桶改成私有，日志在拉，"
                     "需要法务评估是否要向监管报备。\n\n佟一帆",
                attachments=[{"filename": "SRC-2026-0817.eml", "data": orig, "content_type": "message/rfc822"}],
                dt=dt(8, 17, 8, 26), x_mailer=XM)
    c.add(rel, art, fmt="eml", features=["attachment"],
          scenario="安全运营佟一帆 8 月 17 日早上把白帽的公开桶报告原件转给安全部负责人、DBA 和法务总监",
          planted=[P("url", leak_url, "内层邮件正文"), P("email", hmail, "内层 From"), P("email", "src@" + D, "内层 To"),
                   P("account", "minio-root", "内层邮件正文"), P("person", "柏文清", "Cc")],
          risks=["privileged_account_exposure"])

    # 5. HTML 邮件：钓鱼演练通报，带跟踪像素
    rel = "邮件/安全部/【安全提醒】双十一前钓鱼演练结果通报.eml"
    html = ("<html><body><p>%s</p><h2>双十一前钓鱼演练结果</h2>"
            "<p>10 月 28 日的演练邮件共发出 312 封，点击 41 人，在仿冒页面输入口令 17 人。</p>"
            "<p>输入的口令里出现最多的是 <b>%s</b> 和 <b>%s</b>，相关同事已被要求在 SSO 修改。</p>"
            "<p>复训入口：<a href='https://lms.%s/course/phish-2026'>安全意识复训</a></p>"
            "<img src='https://canary.example.com/t.gif?id=py-phish-1104' width='1' height='1'>"
            "<p>安全部 韶华</p></body></html>" % (MARK, PW["ldap_init"], "Guest1124", D))
    art = M.eml(subject="【安全提醒】双十一前钓鱼演练结果通报", sender=_a(me("韶华")),
                to=("全体员工", "all@" + D), html=html, dt=dt(11, 4, 9, 30), x_mailer=XM)
    c.add(rel, art, fmt="eml", features=["external_image"], tags=["mail:html"],
          scenario="韶华 11 月 4 日用营销邮件模板群发的钓鱼演练通报，模板自带打开统计像素；为了“警示”，"
                   "正文把仿冒页面上收集到的员工真实口令列成了排行",
          planted=[P("url", "https://canary.example.com/t.gif?id=py-phish-1104", "<img> 外链"),
                   P("credential", PW["ldap_init"], "正文第 2 段"), P("credential", "Guest1124", "正文第 2 段"),
                   P("email", "all@" + D, "To"), P("person", "韶华", "落款")],
          risks=["external_reference_honeytoken", "plaintext_credential", "default_or_weak_password", "password_reuse"])

    # 6. Outlook msg：汇岚支付 10 月结算与退款差异确认
    rel = "邮件/风控与支付部/汇岚支付10月结算差异确认.msg"
    r = c.rng(rel)
    HV = ctx.VENDOR["汇岚支付"]
    acct, us = ids.bank_card(r, "622202"), ids.uscc(r)
    csv = "\n".join(["日期,交易笔数,结算金额(元),差异笔数,差异金额(元)", "2026-10-14,182044,9128833.20,0,0.00",
                     "2026-10-15,176310,8810452.70,412,41187.30", "2026-10-16,180925,9052117.90,3,268.00"])
    body = ("佘老师好：\n\n10·15 那次回调超时导致的 412 笔重复扣款，我方已于 16 日全部原路退回，"
            "差异汇总在附件 csv 里，15 日一行是重复扣款，16 日 3 笔是跨日退款的尾差。\n"
            "11 月 10 日前双方要在差异函上盖章，盖章后我方按惯例从下一期结算款里冲减。"
            "开票和冲减按以下主体办理：\n%s\n税号（统一社会信用代码）%s\n备付金结算户 %s\n\n"
            "汇岚支付 清结算部 %s\n%s" % (HV["name"], us, acct, HV["contact"], HV["mobile"]))
    art = MSG.msg_file(subject="汇岚支付 10 月结算差异确认", body=body, sender_name=HV["contact"],
                       sender_email="miao.zhiyuan@" + HV["domain"],
                       to=[("佘晨光", me("佘晨光")["email"])], cc=[("连若曦", me("连若曦")["email"])],
                       attachments=[("10月结算差异.csv", csv.encode("utf-8"))], dt=dt(11, 3, 10, 15))
    c.add(rel, art, fmt="msg", features=["attachment"],
          scenario="汇岚清结算部缪志远 11 月 3 日就 10·15 重复扣款发来的差异确认函，佘晨光从 Outlook 拖到对账目录存成 msg，"
                   "正文里有对方备付金结算户和税号",
          planted=[P("bank_card", acct, "正文 账号"), P("uscc", us, "正文 信用代码"), P("organization", HV["name"], "正文 户名"),
                   P("phone", HV["mobile"], "签名"), P("email", me("佘晨光")["email"], "To")],
          risks=[])

    # 7. Foxmail GBK 周报，附件为 GBK 文本
    rel = "邮件/数据部/数仓周报（第45周）.eml"
    log = "\n".join(["11-03 02:10 dwd.click_log 分区回刷完成，耗时 47 分钟",
                     "11-04 09:30 ads.gmv_hourly 指标与大盘差 0.4%%，已对齐口径",
                     "11-06 23:05 ClickHouse 节点 %s 磁盘 86%%，清理 30 天前明细" % S["dw"]["ip"],
                     "11-07 10:00 新增大促看板数据源，账号 %s" % S["dw"]["admin"]])
    art = M.eml(subject="数仓周报（第45周）", sender=_a(me("仲博文")), to=_a(me("温书瑶")),
                text="温总：本周数仓运行情况见附件，大促看板已就绪。\n仲博文\n手机 %s" % me("仲博文")["mobile"],
                attachments=[("数仓运行记录.txt", log.encode("gbk"), "text/plain; charset=gbk")],
                charset="gbk", body_encoding="base64", dt=dt(11, 7, 18, 20), x_mailer="Foxmail 7.2")
    c.add(rel, art, fmt="eml", features=["attachment"],
          scenario="数仓工程师仲博文用 Foxmail 发的 GBK 编码周报，附件里有 ClickHouse 节点地址和共用分析账号",
          planted=[P("person", "仲博文", "发件人"), P("phone", me("仲博文")["mobile"], "签名"),
                   P("ip", S["dw"]["ip"], "附件第 3 行"), P("account", S["dw"]["admin"], "附件第 4 行")],
          risks=[])


# ============================================================================ 压缩包
def _archives(c, ctx):
    S, PW, D = ctx.SYS, ctx.PW, ctx.D

    # 加密 zip（口令在 Re 邮件里）
    inner = _seat_entries(c, ctx)
    art = A.encrypted_zip(inner, password=ENC_ZIP_PW, rng=c.rng(ENC_ZIP), dt=dt(11, 1, 14))
    first = inner[0][1].splitlines()[1].split(",")
    c.add(ENC_ZIP, art, fmt="zip", password=ENC_ZIP_PW, features=["password_required"],
          scenario="客服部共享盘留档的外包坐席开通资料加密包，含 40 名坐席身份证号、手机号和统一初始口令",
          planted=[P("person", first[1], "坐席开通清单.csv 第 1 行"), P("id_card", first[2], "坐席开通清单.csv 第 1 行"),
                   P("phone", first[3], "坐席开通清单.csv 第 1 行"), P("credential", PW["kefu"], "坐席开通清单.csv 初始口令列")],
          risks=["bulk_pii_exposure", "password_reuse", "default_or_weak_password"])

    # 嵌套 zip：给 IDC 驻场的 Harbor 离线镜像同步工具
    rel = "归档/镜像同步/harbor离线同步工具包.zip"
    sh = "\n".join(["#!/bin/sh", "# " + MARK,
                    "docker login %s -u robot\\$sync -p %s" % (S["registry"]["host"], PW["harbor"]),
                    "for img in $(cat images.txt); do docker pull $img && docker save $img | gzip > ${img##*/}.tgz; done",
                    "smbclient //10.81.40.60/images -U sync%Img#Sync2026 -c 'prompt; mput *.tgz'", ""])
    art = A.nested_zip([("sync.sh", sh),
                        ("images.txt", "registry.%s/prod/order-service:6.6.4\nregistry.%s/prod/ucenter:6.6.1\n"
                                       "registry.%s/prod/pay-gateway:6.6.2\n" % (D, D, D))], depth=3,
                       names=["harbor-sync-v2.zip", "bundle.zip"],
                       outer_entries=[("README.txt", MARK + "\n在 IDC 跳板机上解压两层后执行 sync.sh\n")],
                       dt=dt(6, 12, 20))
    c.add(rel, art, fmt="zip", features=["nested_archive"],
          scenario="CI/CD 工程师鄢家豪 618 前给 IDC 准备的镜像离线同步工具（三层嵌套 zip，6.6 版本镜像），"
                   "脚本里写着 Harbor 与 SMB 口令",
          planted=[P("credential", PW["harbor"], "bundle.zip/harbor-sync-v2.zip/sync.sh"),
                   P("credential", "Img#Sync2026", "sync.sh smbclient -U 参数"), P("host", S["registry"]["host"], "sync.sh"),
                   P("ip", "10.81.40.60", "sync.sh")],
          risks=["plaintext_credential", "password_reuse", "default_or_weak_password"])

    # GBK 文件名 zip：2019 年外包交付的清结算系统资料
    rel = "归档/历史资料/2019清结算系统外包交付资料.zip"
    acc = "\r\n".join([MARK, "系统,账号,口令,备注", "清结算 Oracle,settle_dba,%s,外包交付时设置" % PW["root"],
                       "WebLogic 控制台,weblogic,weblogic1,未改", "应用服务器,root,%s,10.81.40.95" % PW["root"], ""])
    deploy = "\r\n".join([MARK, "清结算系统（2019 年外包交付）部署说明",
                          "1. 拓扑：WebLogic 应用与清结算 Oracle 主库合并部署在 10.81.40.95（应用端口 7001/7003，",
                          "   Oracle 监听 1521，服务名 settleprd）；2021 年扩容的 RAC 备节点 10.81.40.96 / 10.81.40.97",
                          "   （服务名 settle）。门户经机房 SLB 443 反代，历史域名 settle-old.pengyu-tech.example。",
                          "2. 对接：芃屿支付网关清结算接口 v1（2019 版），回调地址 https://settle-old.pengyu-tech.example/notify。",
                          "3. 备份：每日 02:00 expdp 全量导出到 /backup/settle，保留 7 天。",
                          "4. 交付物：本包 + 部署手册（见 交付文档/部署手册.txt）+ 接口说明（交付文档/接口说明.txt）。", ""])
    manual = "\r\n".join([MARK, "清结算系统部署手册（外包交付版·节选）",
                          "一、环境要求：RHEL 7.6，JDK 8u221，WebLogic 12cR2（14.1.1），Oracle 11g 客户端。",
                          "二、应用部署：将 settle.war 发布到两台受管服务器 SettleSvr01/SettleSvr02，端口 7001/7003，",
                          "   前置 nginx 做粘性会话；证书使用内部根 CA 签发（见证书交付单）。",
                          "三、数据库连接：tnsnames.ora 按“遗留结算系统”条目配置，账号见账号移交清单.csv。",
                          "四、上线检查：对账批量任务 23:30 触发，检查 settle_recon_job 是否成功，异常看 nohup.out。",
                          "五、应急：应用实例故障由 SLB 摘除；数据库故障切换 RAC 备节点，回切窗口报备资金结算组。", ""])
    api_doc = "\r\n".join([MARK, "清结算对账接口说明 v1（2019）",
                           "POST /api/recon/file  对账文件上传（CSV，GBK 编码，字段：交易日,通道流水号,金额,状态）",
                           "GET  /api/recon/result?date=YYYYMMDD  对账结果查询，返回 JSON",
                           "认证：HTTP Basic，账号 settle_api / 口令与 settle_dba 相同（见账号移交清单）。", ""])
    topo = "\r\n".join([MARK, "网络拓扑（文字版）",
                        "机房SLB(443) → nginx(10.81.40.94) → WebLogic×2(10.81.40.95:7001/7003) → Oracle(10.81.40.95:1521)",
                        "RAC 备节点 10.81.40.96 / 10.81.40.97（1521）；边界防火墙仅放行芃屿出口段与专线 198.51.100.66 的 443/1521。",
                        "历史域名 settle-old.pengyu-tech.example 解析到 10.81.40.94（nginx）。", ""])
    art = A.gbk_zip([("交付文档/账号移交清单.csv", acc.encode("gbk")),
                     ("交付文档/部署说明.txt", deploy.encode("gbk")),
                     ("交付文档/部署手册.txt", manual.encode("gbk")),
                     ("交付文档/接口说明.txt", api_doc.encode("gbk")),
                     ("交付文档/网络拓扑.txt", topo.encode("gbk"))],
                    dt=dt(4, 18, 10))
    c.add(rel, art, fmt="zip", features=["gbk_filename", "non_utf8_encoding"],
          scenario="资金结算组翻出来的 2019 年清结算系统外包交付资料包（账号移交清单、部署说明、部署手册、接口说明、"
                   "网络拓扑，GBK 文件名），账号移交清单里的口令一直没改",
          planted=[P("credential", PW["root"], "交付文档/账号移交清单.csv"), P("credential", "weblogic1", "账号移交清单.csv"),
                   P("account", "settle_dba", "账号移交清单.csv"), P("ip", "10.81.40.95", "部署说明.txt"),
                   P("host", "settle-old.pengyu-tech.example", "部署说明.txt"),
                   P("ip", "10.81.40.96", "部署手册.txt"), P("ip", "10.81.40.97", "部署手册.txt")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"])

    # 7z：etcd 快照与恢复脚本
    rel = "归档/K8s升级/etcd快照与恢复脚本-20260512.7z"
    sh = "\n".join(["#!/bin/bash", "# " + MARK, "set -euo pipefail", "export ETCDCTL_API=3",
                    "ETCD='--endpoints=https://%s:2379 --cacert=/etc/kubernetes/pki/etcd/ca.crt "
                    "--cert=/etc/kubernetes/pki/etcd/server.crt --key=/etc/kubernetes/pki/etcd/server.key'" % ctx.K8S["masters"][0],
                    "etcdctl $ETCD snapshot save /backup/etcd-20260512.db",
                    "etcdctl $ETCD snapshot status /backup/etcd-20260512.db --write-out=table | tee /backup/etcd-20260512.status",
                    "sha256sum /backup/etcd-20260512.db > /backup/etcd-20260512.db.sha256",
                    "aws s3 cp /backup/etcd-20260512.db s3://py-backup/k8s/etcd/ --endpoint-url https://oss.pengyu-tech.example",
                    "# 升级窗口内用 kubeadm join token：py7k2m.e81c4b06d92f3a5h", ""])
    restore = "\n".join(["#!/bin/bash", "# " + MARK, "set -euo pipefail", "export ETCDCTL_API=3",
                         "# 在任一 master 上执行：先停 apiserver 与 etcd，再恢复并重建集群",
                         "etcdctl snapshot restore /backup/etcd-20260512.db \\",
                         "  --name=etcd-master-1 --initial-cluster=etcd-master-1=https://10.81.60.11:2380 \\",
                         "  --initial-advertise-peer-urls=https://10.81.60.11:2380 \\",
                         "  --data-dir=/var/lib/etcd-restore",
                         "systemctl stop kubelet && mv /var/lib/etcd /var/lib/etcd.broken && mv /var/lib/etcd-restore /var/lib/etcd",
                         "systemctl start etcd kubelet && systemctl restart kube-apiserver",
                         "# 恢复后逐台 kubeadm token create --print-join-command 重新纳管 master-2/master-3 与工作节点",
                         "sha256sum -c /backup/etcd-20260512.db.sha256   # 恢复前先校验快照", ""])
    readme = "\n".join([MARK, "etcd 快照与恢复脚本使用说明（凌峰）",
                        "1. backup.sh 在升级窗口第一步执行，产出快照、状态表与 sha256，并上传 py-backup 桶。",
                        "2. restore.sh 仅在控制面升级失败回退时使用：先在三台 master 停 apiserver，再在 master-1 恢复。",
                        "3. 恢复演练记录见 2026-04-28 预演：RTO 18 分钟，RPO=0（窗口内冻结写入）。",
                        ""])
    win = MARK + "\n升级窗口一：5 月 12 日 00:00-04:00（与方案 v2.3 一致） 凌峰 宁思远\n"
    sums = ("3f1c8d0a9b2e4c75a6f8d1e3b0c9a7f2  etcd-20260512.db\n"
            "（示例校验值；正式快照生成后以 backup.sh 输出为准）\n")
    art = A.seven_zip_py([("etcd/backup.sh", sh), ("etcd/restore.sh", restore), ("etcd/README.txt", readme),
                          ("etcd/校验示例.txt", sums), ("etcd/升级窗口.txt", win)],
                         dt=dt(5, 12, 4))
    c.add(rel, art, fmt="7z",
          scenario="容器平台负责人凌峰 5 月 K8s 升级时打包留存的 etcd 快照备份与恢复脚本（backup.sh / restore.sh / "
                   "校验与说明），backup.sh 注释里留着升级窗口的节点加入令牌",
          planted=[P("credential", "py7k2m.e81c4b06d92f3a5h", "etcd/backup.sh 注释"), P("ip", ctx.K8S["masters"][0], "backup.sh"),
                   P("ip", "10.81.60.11", "etcd/restore.sh"), P("host", "oss.pengyu-tech.example", "etcd/backup.sh"),
                   P("person", "凌峰", "etcd/升级窗口.txt")],
          risks=["plaintext_credential", "password_reuse"])

    # rar：羽信短信 SDK 升级包
    rel = "归档/第三方SDK/羽信短信SDK-v3.4.1.rar"
    YV = ctx.VENDOR["羽信通讯"]
    ini = "[yuxin]\napi=https://api.%s/v3/send\napi_key=yx-sk-7d3f0a9c61e24b58\nsign=屿集\n" % YV["domain"]
    art = A.rar_store([("v3.4.1/升级说明.txt", MARK + "\n修复回执重复推送，签名报备号 1108\n"), ("v3.4.1/sms.ini", ini)],
                      dt=dt(7, 2, 15))
    c.add(rel, art, fmt="rar",
          scenario="羽信通讯 7 月发来的短信 SDK 升级包（RAR），示例配置里直接填了芃屿的生产 API Key",
          planted=[P("credential", "yx-sk-7d3f0a9c61e24b58", "v3.4.1/sms.ini api_key"),
                   P("url", "https://api.%s/v3/send" % YV["domain"], "v3.4.1/sms.ini api")],
          risks=["plaintext_credential", "password_reuse"])

    # tar：配置中心迁移前导出的命名空间快照
    rel = "归档/配置中心迁移/pyconf-prod-snapshot-0912.tar"
    yml = "\n".join(["spring:", "  datasource:", "    url: jdbc:mysql://10.81.40.11:3306/ucenter",
                     "    username: %s" % S["ucenter"]["admin"], "    password: '%s'" % S["ucenter"]["pw"], ""])
    art = A.tar_archive([("prod/", None), ("prod/user-service/application.yml", "# " + MARK + "\n" + yml),
                         ("prod/manifest.txt", MARK + "\nexported by tan.yiming 2026-09-12\n")], dt=dt(9, 12, 23))
    c.add(rel, art, fmt="tar",
          scenario="架构师谭一鸣 9 月 12 日配置中心迁移前导出的 prod 命名空间快照（tar），用户中心数据库口令是明文",
          planted=[P("credential", S["ucenter"]["pw"], "prod/user-service/application.yml"),
                   P("account", S["ucenter"]["admin"], "application.yml"),
                   P("connection_string", "jdbc:mysql://10.81.40.11:3306/ucenter", "application.yml")],
          risks=["plaintext_credential", "password_reuse"])

    # tgz：网关 nginx 配置
    rel = "归档/网关配置/apigw-nginx-20261020.tgz"
    ng = "\n".join(["# " + MARK, "upstream paygw { server 10.81.20.21:8443; }", "server {",
                    "  listen 443 ssl;", "  server_name %s;" % S["appgw"]["host"],
                    "  location /internal/ { proxy_set_header X-Internal-Token pygw-int-3c9e71d0; proxy_pass https://paygw; }",
                    "}", ""])
    art = A.tar_gz([("nginx/conf.d/api.conf", ng)], dt=dt(10, 20, 22))
    c.add(rel, art, fmt="tgz",
          scenario="10·15 故障复盘后 SRE 滕书豪打包的 App 网关 nginx 配置（tgz），内部接口转发头里写死了令牌",
          planted=[P("credential", "pygw-int-3c9e71d0", "nginx/conf.d/api.conf"), P("ip", "10.81.20.21", "upstream paygw"),
                   P("domain", S["appgw"]["host"], "server_name")],
          risks=["plaintext_credential"])

    # gz：风控名单导出
    rel = "归档/风控/risk_blacklist_20261101.sql.gz"
    r = c.rng(rel)
    lines = ["-- " + MARK, "INSERT INTO risk_blacklist (user_id, mobile, id_card, reason) VALUES"]
    vals = []
    for i in range(12):
        vals.append("(%d,'%s','%s','羊毛党设备聚集')" % (3100100000 + i * 37, ids.mobile(r), ids.id_card(r)))
    lines.append(",\n".join(vals) + ";")
    sql = "\n".join(lines) + "\n"
    art = A.gzip_file(sql, filename="risk_blacklist_20261101.sql", dt=dt(11, 1, 3))
    first = vals[0].split("'")
    c.add(rel, art, fmt="gz",
          scenario="风控策略阮清扬双十一前导出给 BI 做画像的黑名单 SQL（gz），带用户手机号和身份证号",
          planted=[P("phone", first[1], "第 1 条 VALUES"), P("id_card", first[3], "第 1 条 VALUES"),
                   P("phone", vals[1].split("'")[1], "第 2 条 VALUES")],
          risks=["bulk_pii_exposure"])

    # bz2：用户中心短信验证码表片段
    rel = "归档/用户中心/ucenter_sms_code_dump.sql.bz2"
    r = c.rng(rel)
    sql = "-- %s\n-- 慢查询排查时导出，%s 导出\n" % (MARK, "骆诗雨") + "\n".join(
        "INSERT INTO sms_code VALUES (%d,'%s','%06d','2026-10-1%d 21:0%d:00');" % (
            i + 1, ids.mobile(r), r.randrange(1000000), i % 10, i % 10) for i in range(10)) + "\n"
    art = A.bz2_file(sql)
    ph, ph2, ph3 = sql.split("'")[1], sql.split("'")[7], sql.split("'")[13]
    c.add(rel, art, fmt="bz2",
          scenario="DBA 骆诗雨排查验证码表慢查询时导出的片段（bz2），带用户手机号",
          planted=[P("phone", ph, "第 1 条 INSERT"), P("phone", ph2, "第 2 条 INSERT"), P("phone", ph3, "第 3 条 INSERT"),
                   P("person", "骆诗雨", "注释")],
          risks=["bulk_pii_exposure"])

    # xz：SSL VPN 认证日志
    rel = "归档/日志/sslvpn-auth-202610.log.xz"
    r = c.rng(rel)
    lines = ["# " + MARK]
    for i in range(60):
        lines.append("2026-10-%02d 0%d:%02d:11 vpn=%s user=%s src=203.0.113.%d result=ok" % (
            1 + i % 28, i % 10, i % 60, ctx.DEVICES["vpn"]["name"], r.choice(["ning.siyuan", "ling.feng", "zw-vendor01"]),
            10 + i % 40))
    lines[25] = ("2026-10-15 02:41:07 vpn=%s user=zw-vendor02 src=198.51.100.47 result=fail reason=bad_password "
                 "input=%s" % (ctx.DEVICES["vpn"]["name"], PW["vpn"]))
    art = A.xz_file("\n".join(lines) + "\n")
    c.add(rel, art, fmt="xz",
          scenario="PY-VPN01 开了调试级认证日志排查 10·15 凌晨外包账号登不上的问题，忘了关，"
                   "10 月归档里有一行把 zw-vendor02 提交的口令字段整段写进了日志",
          planted=[P("credential", PW["vpn"], "第 26 行 input"), P("ip", "198.51.100.47", "第 26 行 src"),
                   P("account", "zw-vendor02", "第 26 行 user")],
          risks=["plaintext_credential", "default_or_weak_password", "password_reuse"])

    # 扩展名伪装：zip 改名 .txt
    rel = "归档/传输/APM探针部署说明.txt"
    yml = "# %s\nagent:\n  collector: 10.81.50.30:11800\n  authentication: apm-tk-82b04f1e9c\n" % MARK
    art = A.zip_archive([("apm/agent.config", yml), ("apm/hosts.txt", "10.81.20.21\n10.81.20.11\n")], dt=dt(10, 22, 16))
    c.add(rel, art, fmt="zip", features=["extension_mismatch"],
          scenario="开源 APM 探针要装到支付网关和用户中心那几台虚机上，企业 IM 拦 zip，滕书豪把包后缀改成 .txt 发给宁思远，"
                   "agent.config 里有采集端认证令牌",
          planted=[P("credential", "apm-tk-82b04f1e9c", "apm/agent.config authentication"),
                   P("ip", "10.81.50.30", "apm/agent.config collector"), P("ip", "10.81.20.21", "apm/hosts.txt")],
          risks=["plaintext_credential"])
