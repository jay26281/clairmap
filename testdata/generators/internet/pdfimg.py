"""PDF 与图片：支付通道协议（加密）、等保测评摘要、紧急回滚指引（URI / Launch）、注销申请扫描件、
SRC 奖金发放明细，以及终端、聊天、表格、扫描、登录页、大屏、白板等截图（芃屿科技）。"""
from __future__ import annotations

from fmtkit import ids
from fmtkit import images as I
from fmtkit.pdf import PdfBuilder

from ._util import LEGAL_DOCX, LEGAL_DOCX_PW, MARK, P, PAY_PDF, PAY_PDF_PW, dt


def build(c, ctx):
    _pay_agreement(c, ctx)
    _mlps_summary(c, ctx)
    _rollback_guide(c, ctx)
    _deregister_scan(c, ctx)
    _src_bounty(c, ctx)
    _term_k8s_secret(c, ctx)
    _chat_sre(c, ctx)
    _table_pyconf(c, ctx)
    _scan_idc_entry(c, ctx)
    _login_grafana(c, ctx)
    _dashboard_d11(c, ctx)
    _term_bastion_dump(c, ctx)
    _whiteboard(c, ctx)
    _table_refund(c, ctx)
    _scan_seat_pledge(c, ctx)
    _chat_alert(c, ctx)


# ---------------------------------------------------------------------- PDF
def _pay_agreement(c, ctx):
    rng = c.rng(PAY_PDF)
    V = ctx.VENDOR["汇岚支付"]
    v_uscc = ids.uscc(rng)
    card = ids.bank_card(rng, "621700")
    mch_key = "hlk_live_%s" % "-".join("".join("0123456789abcdef"[rng.randrange(16)] for _ in range(4))
                                       for _ in range(8))
    b = PdfBuilder()
    b.info(title="汇岚支付通道服务协议（2026）", author="隋静怡", subject="支付通道", keywords="协议;支付;" + MARK,
           created=dt(1, 9, 14), Company=ctx.ORG["full"])
    b.heading("汇岚支付通道服务协议（2026 年度）", 1)
    b.paragraph("协议编号：HL-PY-2026-0007")
    b.paragraph("甲方（商户）：%s，统一社会信用代码 %s，注册地址 %s。" % (ctx.ORG["full"], c.man.doc["organization"]["uscc"],
                                                     ctx.ORG["addr"]))
    b.paragraph("乙方（支付机构）：%s，统一社会信用代码 %s。" % (V["name"], v_uscc))
    b.heading("第一条 服务内容", 2)
    b.paragraph("乙方为甲方屿集 App 及小程序提供快捷支付、扫码支付、协议代扣与退款服务。甲方商户号 8960 0213 7781，"
                "交易资金 T+1 结算至甲方指定账户。乙方承诺支付接口月可用率不低于 99.95%，单笔回调延迟不超过 3 秒；"
                "低于承诺时按第五条减免当月手续费。")
    b.heading("第二条 费率", 2)
    b.table([["产品", "费率", "结算周期", "备注"],
             ["快捷支付", "0.38%", "T+1", "单笔封顶 25 元"], ["扫码支付", "0.30%", "T+1", ""],
             ["协议代扣", "0.45%", "T+1", "仅限会员自动续费"], ["退款", "不收费", "—", "原路退回，手续费不退"]],
            col_widths=[100, 70, 80, 180])
    b.heading("第三条 接入与密钥", 2)
    b.paragraph("乙方生产网关 gw.%s，甲方回调地址 https://%s/notify/huilan。商户 API 密钥由乙方商户后台生成，"
                "本协议签署时生成的首个生产密钥为 %s，甲方应在接入完成后十个工作日内在后台轮换。"
                % (V["domain"], ctx.SYS["pay"]["host"], mch_key))
    b.page()
    b.heading("第四条 结算账户", 2)
    b.paragraph("甲方结算账户：户名 %s，开户行临屿市未来科技城支行，账号 %s。账户变更须甲方加盖公章书面通知，"
                "乙方不接受电话或邮件方式的变更。" % (ctx.ORG["full"], card))
    b.heading("第五条 故障与赔付", 2)
    b.paragraph("因乙方原因导致回调大面积延迟、重复回调或资金差错的，乙方应在 2 小时内书面通报，并承担由此产生的"
                "重复扣款退款成本。月可用率每低于承诺 0.05 个百分点，减免当月手续费的 10%，最高减免 50%。")
    b.heading("第六条 联系人", 2)
    b.table([["", "姓名", "手机", "邮箱"],
             ["甲方技术", "车雨桐", ctx.person("车雨桐")["mobile"], ctx.person("车雨桐")["email"]],
             ["甲方结算", "连若曦", ctx.person("连若曦")["mobile"], ctx.person("连若曦")["email"]],
             ["乙方", V["contact"], V["mobile"], "miao.zhiyuan@" + V["domain"]]], col_widths=[60, 70, 110, 210])
    b.paragraph("本协议一式两份，自 2026 年 1 月 1 日起生效，有效期一年。")
    art = b.build(user_password=PAY_PDF_PW, owner_password="Py-Own#HlPay26", encryption="aes128", permissions=["print"])
    c.add(PAY_PDF, art, fmt="pdf", password=PAY_PDF_PW,
          scenario="法务部合同管理隋静怡 1 月签署归档的汇岚支付年度通道协议电子版，因含商户密钥和结算账户而加密存放",
          planted=[P("uscc", v_uscc, "第1页 乙方信息"), P("credential", mch_key, "第1页 第三条", "汇岚支付商户生产 API 密钥"),
                   P("bank_card", card, "第2页 第四条"), P("organization", V["name"], "第1页 乙方"),
                   P("person", V["contact"], "第2页 联系人表"), P("phone", V["mobile"], "第2页 联系人表"),
                   P("phone", ctx.person("连若曦")["mobile"], "第2页 联系人表"),
                   P("host", "gw." + V["domain"], "第1页 第三条")],
          risks=["plaintext_credential"], features=["password_required", "doc_properties"])


def _mlps_summary(c, ctx):
    rel = "安全部/屿集App后台等保三级测评报告（摘要）.pdf"
    S = ctx.SYS
    b = PdfBuilder()
    b.info(title="屿集 App 后台系统等级保护三级测评报告（摘要）", author="阎子墨", keywords="等保;测评;" + MARK,
           created=dt(6, 30, 16))
    b.heading("屿集 App 后台系统等级保护三级测评报告（摘要）", 1)
    b.paragraph("测评对象：屿集 App 后台系统，含云上容器平台（prod-ly1 集群）、App 网关、用户中心、订单服务、支付网关"
                "及其数据库，定级第三级。现场测评 2026 年 6 月 2 日至 6 月 19 日，测评机构为临屿市网络安全等级测评中心。")
    b.heading("一、总体结论", 2)
    b.paragraph("综合得分 81.2 分，结论“基本符合”。与 2025 年测评相比，身份鉴别与访问控制层面得分提高（SSO 与堡垒机"
                "改造完成），安全审计层面得分下降，主要原因是日志平台冷数据只保留了 120 天。本次共记录问题 34 项，"
                "其中高风险 3 项、中风险 12 项、低风险 19 项；按层面分布见下表。")
    b.table([["安全层面", "高", "中", "低", "主要问题（节选）"],
             ["安全通信网络", "0", "1", "2", "核心链路无冗余的专线出口"],
             ["安全区域边界", "0", "3", "4", "App 网关管理端口对办公网全段开放；边界未启用入侵防范"],
             ["安全计算环境", "3", "6", "8", "镜像仓库默认口令、K8s 审计级别不足、Redis 未启用 ACL"],
             ["安全管理中心", "0", "2", "2", "堡垒机会话录像保留期不足；审计数据无异地备份"],
             ["建设管理（制度）", "0", "0", "3", "第三方 SDK 管理流程、应急预案待补"]],
            col_widths=[95, 30, 30, 30, 215], size=9)
    b.heading("二、高风险问题（均集中在安全计算环境层面）", 2)
    hi = [["编号", "层面", "问题描述", "涉及资产", "整改要求"],
          ["H-01", "计算环境", "用户中心数据库 3306 对办公网段开放，应用账号可从办公网直连",
           "ucenter-db01.pengyu-tech.example\n（10.81.40.11）", "访问控制收敛到 Pod 网段与堡垒机代理"],
          ["H-02", "计算环境", "镜像仓库管理员使用安装默认口令，可拉取全部私有镜像",
           "%s\n（%s）" % (S["registry"]["host"], S["registry"]["ip"]), "改口令、接入 SSO 并关闭界面登录"],
          ["H-03", "计算环境", "Kubernetes 审计日志未开启 RequestResponse 级别，Secret 读写不可追溯",
           "prod-ly1 kube-apiserver", "开启对应级别并接入日志平台 audit-* 索引"]]
    b.table(hi, col_widths=[30, 46, 152, 172, 107], size=8)
    b.paragraph("H-03 涉及的 API 入口：%s，由三台 master 节点组成。" % ctx.K8S["api"], size=10)
    b.heading("三、云上资产与容器平台专项发现", 2)
    b.paragraph("容器平台专项：prod-ly1 使用 1.27 版本，Pod 安全标准仅 enforce=baseline；harbor 镜像未启用签名与"
                "漏洞扫描；etcd 未启用客户端证书双向校验的白名单。云上资产专项：MinIO 根账号 minio-root 用于日常"
                "运维（M-06）；对象存储桶策略变更无双人复核；日志平台与业务系统共用管理账号。")
    b.page()
    b.heading("四、中风险问题（节选，按层面编号）", 2)
    mids = ["N-01（区域边界）App 网关管理端口 9180 对办公网全段开放",
            "N-02（计算环境）Grafana 允许匿名查看",
            "N-03（计算环境）Redis 集群未启用 ACL，仅使用 requirepass",
            "N-04（计算环境）配置中心存在跨应用只读令牌",
            "N-05（管理中心）堡垒机会话录像保留 90 天，低于 180 天要求",
            "N-06（计算环境）MinIO 根账号 minio-root 用于日常运维",
            "N-07（计算环境）数据仓库共用分析账号",
            "N-08（建设管理）办公终端未统一部署 EDR",
            "N-09（区域边界）生产环境 SSH 允许口令登录",
            "N-10（管理中心）备份未定期恢复演练",
            "N-11（建设管理）第三方 SDK 清单未及时更新",
            "N-12（管理中心）应急预案缺少数据泄露通知流程"]
    for m in mids:
        b.paragraph(m, size=10)
    b.heading("五、整改与复测", 2)
    b.paragraph("整改由安全部牵头，SRE 运维部与平台研发部执行，9 月 30 日前提交复测申请，联系人阎子墨（%s）。报告全文："
                % ctx.person("阎子墨")["email"])
    url = "https://grc.%s/mlps/2026/YJ-DJCP-0630" % ctx.D
    b.link(text=url, uri=url)
    c.add(rel, b.build(), fmt="pdf",
          scenario="安全部负责人阎子墨 6 月底从测评机构正式报告中整理给管理层的等保三级测评摘要，按等保 2.0 层面"
                   "统计问题分布，并单列云上资产与容器平台专项发现",
          planted=[P("host", "ucenter-db01.pengyu-tech.example", "第1页 高风险表 H-01"),
                   P("ip", "10.81.40.11", "第1页 高风险表 H-01"),
                   P("host", S["registry"]["host"], "第1页 高风险表 H-02"), P("url", ctx.K8S["api"], "第1页 H-03 说明"),
                   P("url", url, "第2页 末尾链接"), P("email", ctx.person("阎子墨")["email"], "第2页 五"),
                   P("person", "阎子墨", "第2页 五"), P("account", "minio-root", "第2页 三 / N-06")],
          risks=["external_reference_honeytoken", "privileged_account_exposure"],
          features=["pdf_uri_action", "doc_properties"])


def _rollback_guide(c, ctx):
    rel = "SRE/手册/大促期间紧急回滚操作指引.pdf"
    script = r"\\nas01.corp.%s\sre\runbook\rollback\helm_rollback_all.ps1" % ctx.D
    kubeconf = r"\\nas01.corp.%s\sre\runbook\kubeconfig\prod-ly1-oncall.yaml" % ctx.D
    b = PdfBuilder()
    b.info(title="大促期间紧急回滚操作指引", author="鄢家豪", keywords="回滚;Runbook;" + MARK, created=dt(11, 3, 17))
    b.heading("大促期间紧急回滚操作指引（2026 双十一）", 1)
    b.paragraph("适用于 11 月 10 日至 11 月 12 日值守期间，核心链路新版本上线后出现错误率升高、延迟升高等情况时的"
                "快速回滚。回滚决策由作战室值班负责人做出，执行人只负责按本指引操作并在群内同步结果。")
    b.heading("一、判断是否回滚", 2)
    for k, s in enumerate(["新版本发布后 10 分钟内，接口 5xx 比例高于 0.5% 且持续 3 分钟。",
                           "核心接口 P99 延迟较发布前升高 50% 以上。",
                           "灰度开关已关闭但问题仍未缓解。"], 1):
        b.paragraph("%d. %s" % (k, s))
    b.heading("二、执行回滚", 2)
    b.paragraph("在作战室值班电脑上双击下方链接，脚本会列出过去 2 小时内发布过的 Release，并逐个执行 helm rollback：")
    b.launch(text=script, path=script, params="-Namespace prod-trade -Confirm")
    b.paragraph("脚本需要的 kubeconfig 在共享目录中（值班专用，权限 edit）：")
    b.launch(text=kubeconf, path=kubeconf)
    b.paragraph("如果脚本无法运行，登录 CI 平台 %s，在对应流水线选择“回滚到上一个成功版本”。CI 值班账号 oncall-deploy。"
                % ctx.SYS["ci"]["host"])
    b.heading("三、回滚后", 2)
    b.paragraph("确认指标恢复后，在变更系统补录回滚记录，并在 24 小时内由服务负责人提交原因分析。发布规范见：")
    u = "https://wiki.%s/sre/release/rollback-policy" % ctx.D
    b.link(text=u, uri=u)
    b.page()
    b.heading("附：核心服务回滚优先级", 2)
    roll = [["app-gateway", "prod-user", "谭一鸣"], ["ucenter", "prod-user", "米可欣"],
            ["order-service", "prod-trade", "覃宇航"], ["pay-gateway", "prod-trade", "车雨桐"],
            ["risk-engine", "prod-rec", "阮清扬"], ["rec-online", "prod-rec", "鲍逸飞"],
            ["search-api", "prod-trade", "覃宇航"], ["inventory-service", "prod-trade", "覃宇航"],
            ["message-push", "prod-user", "米可欣"], ["address-service", "prod-user", "米可欣"],
            ["sms-gateway", "prod-user", "米可欣"], ["data-sync-job", "prod-infra", "宁思远"]]
    b.table([["序号", "服务", "命名空间", "回滚负责人"]] +
            [[k + 1, s, ns, o] for k, (s, ns, o) in enumerate(roll)], col_widths=[40, 140, 100, 100])
    c.add(rel, b.build(), fmt="pdf",
          scenario="CI/CD 工程师鄢家豪 11 月 3 日为双十一值守写的紧急回滚 Runbook PDF，Launch 链接直接运行共享盘里的"
                   "回滚脚本并引用值班 kubeconfig",
          planted=[P("url", script, "第1页 二（Launch 动作）"), P("url", kubeconf, "第1页 二（Launch 动作）"),
                   P("url", u, "第1页 三"), P("host", ctx.SYS["ci"]["host"], "第1页 二"),
                   P("account", "oncall-deploy", "第1页 二"), P("person", "覃宇航", "第2页 表格")],
          risks=["external_reference_honeytoken", "privileged_account_exposure"],
          features=["pdf_launch_action", "pdf_uri_action", "unc_path", "doc_properties"])


def _deregister_scan(c, ctx):
    rel = "客服部/扫描件/用户账号注销申请书（扫描件）.pdf"
    rng = c.rng(rel)
    n = ids.person_name(rng)
    idc = ids.id_card(rng)
    mob = ids.mobile(rng)
    lines = ["屿集账号注销申请书", "",
             "本人 %s，身份证号 %s，" % (n, idc),
             "注册手机号 %s，屿集账号 UID 3107734421。" % mob,
             "因不再使用，申请注销该账号并删除个人信息。", "",
             "本人已知悉：注销后订单记录按法规保留 3 年，", "账户余额 12.60 元已提现至原支付账户。", "",
             "申请人签字：%s    日期：2026 年 9 月 21 日" % n]
    lines2 = ["客服处理记录（内部）", "",
              "受理坐席：kf0063  知微客服 售后一组",
              "核验方式：人脸核身通过，手持身份证照片已上传工单", "工单号：KF-20260921-008813", "",
              "复核：戚婉婷（质检） 9 月 22 日", "处理结果：已在用户中心执行注销，冷静期 15 天"]
    s1 = I.scanned_document(lines, rng, fmt="jpeg", seal=None)
    s2 = I.scanned_document(lines2, rng, fmt="jpeg", seal="芃屿科技客服部")
    b = PdfBuilder(footer=False)
    b.info(title="用户账号注销申请书（扫描件）", author="客服部扫描仪 KF-SCN-01", keywords="注销;扫描件;" + MARK,
           created=dt(9, 22, 11))
    b.image_page(s1.data, ocr_text=s1.meta["ocr_lines"])
    b.image_page(s2.data, ocr_text=s2.meta["ocr_lines"])
    c.add(rel, b.build(), fmt="pdf", ocr_text=list(s1.meta["ocr_lines"]) + list(s2.meta["ocr_lines"]),
          scenario="客服质检戚婉婷 9 月 22 日复核后扫描归档的一份用户账号注销申请书（用户在坐席协助下打印填写并"
                   "签字，扫描件为打印体），第二页是外包坐席的处理记录",
          planted=[P("person", n, "第1页 扫描图片"), P("id_card", idc, "第1页 扫描图片"), P("phone", mob, "第1页 扫描图片"),
                   P("account", "kf0063", "第2页 扫描图片"), P("person", "戚婉婷", "第2页 扫描图片")],
          risks=[],
          features=["image_only_pdf", "embedded_image_ocr", "doc_properties"], tags=["image:scan"])


def _src_bounty(c, ctx):
    rel = "安全部/SRC白帽奖金发放明细（2026年第三季度）.pdf"
    rng = c.rng(rel)
    b = PdfBuilder(landscape=True)
    b.info(title="SRC 白帽奖金发放明细 2026Q3", author="佟一帆", keywords="SRC;奖金;" + MARK, created=dt(10, 10, 15))
    b.heading("芃屿安全应急响应中心（PYSRC）2026 年第三季度奖金发放明细", 1)
    rows = [["ID", "白帽昵称", "真实姓名", "身份证号", "收款银行卡", "手机", "漏洞编号", "奖金（元）"]]
    pl = []
    nicks = ["l0ng", "k0shi", "白鹭洲", "0xLuna", "柠檬不酸", "Re1n", "山雨欲来", "z3r0cool", "小满"]
    for k, nick in enumerate(nicks):
        n, idc, card, mob = ids.person_name(rng), ids.id_card(rng), ids.bank_card(rng, "622588"), ids.mobile(rng)
        bonus = [8000, 3000, 1500, 600, 600, 300, 3000, 1500, 300][k]
        rows.append(["H%05d" % (20711 + k * 13), nick, n, idc, card, mob, "VUL-2026-%04d" % (318 + k * 3), bonus])
        if k < 5:
            pl += [P("person", n, "第1页 表格第%d行" % (k + 2)), P("id_card", idc, "第1页 表格第%d行" % (k + 2)),
                   P("bank_card", card, "第1页 表格第%d行" % (k + 2))]
        if k < 3:
            pl.append(P("phone", mob, "第1页 表格第%d行" % (k + 2)))
    b.table(rows, col_widths=[50, 60, 50, 130, 130, 85, 85, 55], size=9)
    b.paragraph("说明：奖金由行政部代扣个人所得税后发放，本表仅供安全部与财务核对，不得在 SRC 公告中公开真实姓名。"
                "漏洞编号对应安全部《漏洞跟踪台账（SRC与内部发现）》。")
    b.page()
    b.heading("本季度重点漏洞", 2)
    b.paragraph("VUL-2026-0318（l0ng，SRC-2026-0817）：对象存储 py-app-public 桶匿名可列出，涉及实名导出文件"
                " export/user_profile_20260812.csv，按严重级发放 8000 元，并另行签署保密确认书。该报告于 8 月 17 日"
                "凌晨提交，直接触发了 8·17 公开桶事件的应急响应。")
    b.paragraph("VUL-2026-0321（k0shi）：订单详情接口 order_id 水平越权，可读取他人订单与收货信息，按高危发放 3000 元；"
                "后续衡安渗透复测确认已修复。")
    b.paragraph("VUL-2026-0336（山雨欲来）：客服工单附件下载接口未校验坐席所属组，可下载其他组工单的用户身份证照片，"
                "按高危发放 3000 元；衡安渗透同季度报告了同一问题，按 SRC 首报时间计奖励。")
    b.paragraph("经办：安全部 佟一帆    复核：阎子墨    财务：行政部 毕梓萌")
    pl += [P("person", "佟一帆", "第2页 经办"), P("department", "行政部", "第1页 说明")]
    c.add(rel, b.build(), fmt="pdf",
          scenario="安全运营佟一帆 10 月 10 日整理、交行政部代发的第三季度 SRC 白帽奖金明细，含 9 名白帽的实名、"
                   "身份证与收款卡号",
          planted=pl, risks=["bulk_pii_exposure"], features=["doc_properties"])


# ---------------------------------------------------------------------- 图片
def _img(c, rel, art, fmt, scenario, planted, risks, kind=None, features=()):
    c.add(rel, art, fmt=fmt, scenario=scenario, planted=planted, risks=risks, features=list(features),
          tags=["image:" + kind] if kind else [])


def _term_k8s_secret(c, ctx):
    rel = "截图/kubectl解码支付网关数据库Secret.png"
    pw = ctx.PW["pay_db"]
    art = I.terminal_screenshot([
        ("che.yutong@jump:~$", "kubectl -n prod-trade get secret paygw-db -o jsonpath='{.data.password}' | base64 -d",
         [pw]),
        ("che.yutong@jump:~$", "kubectl -n prod-trade get secret paygw-db -o jsonpath='{.data.username}' | base64 -d",
         ["pay_svc"]),
        ("che.yutong@jump:~$", "mysql -h 10.81.40.21 -u pay_svc -p -e 'show processlist' | wc -l",
         ["Enter password:", "618"]),
    ], title="che.yutong@jump: ~ (prod-ly1)", fmt="png", theme="linux", width=1180)
    _img(c, rel, art, "png",
         "支付网关开发车雨桐 10·15 故障当晚在堡垒机上解码数据库 Secret 排查连接数时截的终端窗口，"
         "后来贴进了复盘文档草稿",
         [P("credential", pw, "截图 第1条命令输出", "支付网关数据库 pay_svc 口令"), P("account", "pay_svc", "截图"),
          P("ip", "10.81.40.21", "截图 第3条命令")],
         ["plaintext_credential", "privileged_account_exposure", "password_reuse"], "terminal")


def _chat_sre(c, ctx):
    rel = "截图/SRE值班群聊天记录（文件口令）.jpg"
    msgs = [("柏文清", "2026-08-19 17:05", "律衡的意见书我加密放共享盘了，口令 %s" % LEGAL_DOCX_PW, False),
            ("卢景行", None, "收到，桶策略变更记录明天给法务", False),
            ("隋静怡", "2026-08-19 17:12", "汇岚的通道协议 PDF 口令是 %s" % PAY_PDF_PW, False),
            ("阎子墨", None, "这些口令别在群里发，下次走口令库", False),
            ("宁思远", "2026-08-19 17:20", "外部下载的两个地址是 192.0.2.77 和 192.0.2.81", False),
            ("凌峰", None, "py-app-public 已经改私有，生命周期规则下周配", True)]
    art = I.chat_screenshot(msgs, title="公开桶事件应急群（14）", fmt="jpg")
    _img(c, rel, art, "jpg",
         "8 月 19 日公开桶事件应急群里法务和 SRE 的聊天截图，法务总监柏文清和合同管理隋静怡在群里直接发了"
         "两个加密文件的打开口令",
         [P("credential", LEGAL_DOCX_PW, "截图 第1条消息", "用于打开 " + LEGAL_DOCX),
          P("credential", PAY_PDF_PW, "截图 第3条消息", "用于打开 " + PAY_PDF),
          P("ip", "192.0.2.77", "截图 第5条消息"), P("person", "柏文清", "截图 昵称"), P("person", "隋静怡", "截图 昵称")],
         ["plaintext_credential"], "chat")


def _table_pyconf(c, ctx):
    rel = "截图/配置中心prod命名空间order-service配置项.bmp"
    rows = [["配置键", "值", "加密", "最后修改人", "修改时间"],
            ["order.db.url", "jdbc:mysql://10.81.40.31:3306/order_00", "否", "qin.yuhang", "09-08 21:14"],
            ["order.db.user", "order_rw", "否", "qin.yuhang", "09-08 21:14"],
            ["order.db.password", ctx.SYS["order"]["pw"], "否", "qin.yuhang", "09-08 21:15"],
            ["order.db.max-pool", "64", "否", "qin.yuhang", "10-16 10:02"],
            ["order.mq.topic", "trade.order.created", "否", "tan.yiming", "06-02 15:40"],
            ["gray.app68.checkout_v2", "50%", "否", "yu.xiaoxuan", "10-23 10:00"],
            ["order.risk.endpoint", "http://%s/v1/check" % ctx.SYS["risk"]["host"], "否", "ruan.qingyang", "09-11 16:27"]]
    art = I.table_screenshot(rows, title="pyconf · prod · order-service", style="web", fmt="bmp", size=13,
                             footer="共 7 项  当前用户 conf_admin")
    _img(c, rel, art, "bmp",
         "订单服务开发覃宇航 9 月迁移配置时漏勾“加密存储”，架构组在配置中心界面截图提醒他，图中订单库口令明文显示",
         [P("credential", ctx.SYS["order"]["pw"], "截图 第4行", "订单分库 order_rw 口令"),
          P("connection_string", "jdbc:mysql://10.81.40.31:3306/order_00", "截图 第2行"),
          P("account", "order_rw", "截图 第3行"), P("host", ctx.SYS["risk"]["host"], "截图 第8行")],
         ["plaintext_credential", "password_reuse"], "table")


def _scan_idc_entry(c, ctx):
    rel = "扫描件/栈桥云机房进出登记表（2026年11月）.tif"
    rng = c.rng(rel)
    V = ctx.VENDOR["栈桥云"]
    lines = ["栈桥云临屿一号机房 客户进出登记表", "客户：芃屿网络科技有限公司  机柜 B07—B10", ""]
    visits = [("11-03 14:05", "凌峰", "证件", None, "季度巡检（陪同 蒯文博）"),
              ("11-05 09:40", "宁思远", "证件", None, "接收备件"),
              ("11-05 09:40", "滕书豪", "证件", None, "资产盘点"),
              ("11-06 15:20", "聂远", "证件", None, "核心交换机端口扩容勘察"),
              ("11-07 22:10", "凌峰", "手机", None, "更换 GPU 节点风扇"),
              ("11-10 10:30", "鄢家豪", "证件", None, "构建机托管迁移（陪同 蒯文博）"),
              ("11-10 16:45", "栈桥云-蒯文博", "工牌", "ZQ-0417", "例行机房巡检"),
              ("11-11 08:05", "凌峰", "手机", None, "大促值守备件预置"),
              ("11-13 11:12", "宁思远", "手机", None, "故障盘返修交接"),
              ("11-17 09:55", "滕书豪", "手机", None, "新机柜 B10 上架核对"),
              ("11-20 13:40", "聂远", "手机", None, "边界路由器更换（陪同 蒯文博）"),
              ("11-24 17:25", "褚星河", "证件", None, "随同盘点（实习）"),
              ("11-26 10:15", "鄢家豪", "手机", None, "构建机网络割接确认")]
    for tm, name, kind, badge, why in visits:
        p = ctx.BY_NAME.get(name)
        cred = badge if badge else (p["id_card"] if kind == "证件" else p["mobile"])
        lines.append("%s  %-9s %s %s  %s" % (tm, name, {"证件": "证件", "手机": "手机", "工牌": "工牌"}[kind], cred, why))
    lines += ["", "陪同：栈桥云现场工程师 %s  %s" % (V["contact"], V["mobile"]),
              "门禁临时密码（当周有效）：0573#B07"]
    I.set_tiff_compression("lzw")
    try:
        art = I.scanned_document(lines, rng, fmt="tif", seal="栈桥云临屿一号机房", footer="第 1 页 共 1 页", width=980)
    finally:
        I.set_tiff_compression("none")
    pl = [P("id_card", ctx.person("凌峰")["id_card"], "扫描件 第4行"),
          P("id_card", ctx.person("宁思远")["id_card"], "扫描件 第5行"),
          P("id_card", ctx.person("滕书豪")["id_card"], "扫描件 第6行"),
          P("id_card", ctx.person("聂远")["id_card"], "扫描件 第7行"),
          P("phone", ctx.person("凌峰")["mobile"], "扫描件 第8行"),
          P("id_card", ctx.person("鄢家豪")["id_card"], "扫描件 第9行"),
          P("phone", ctx.person("宁思远")["mobile"], "扫描件 第12行"),
          P("id_card", ctx.person("褚星河")["id_card"], "扫描件 第15行"),
          P("person", V["contact"], "扫描件 陪同行 / 第10行"),
          P("phone", V["mobile"], "扫描件 陪同行"),
          P("credential", "0573#B07", "扫描件 末行", "机房门禁当周临时密码")]
    _img(c, rel, art, "tif",
         "栈桥云机房前台每月寄回给 SRE 的纸质进出登记表扫描件（11 月，13 条进出记录，同一人多次进出分别登记证件号"
         "与手机号），登记了进入机房人员的身份证号、手机号和当周门禁临时密码",
         pl, ["bulk_pii_exposure", "plaintext_credential"], "scan")


def _login_grafana(c, ctx):
    rel = "截图/Grafana作战室大屏登录页（明文口令）.gif"
    M = ctx.SYS["mon"]
    art = I.login_screen("Grafana · 屿集交易监控", M["admin"], ctx.PW["grafana"], password_masked=False,
                         url="https://%s/login" % M["host"], fmt="gif", org=ctx.ORG["full"],
                         footer="SRE 运维部 · 作战室投屏专用", dt=dt(11, 10, 19, 30))
    _img(c, rel, art, "gif",
         "SRE 宁思远 11 月 10 日晚给作战室投屏电脑配置大屏时截的 Grafana 登录页，口令框被切换成了明文显示",
         [P("credential", ctx.PW["grafana"], "截图 口令框（明文显示）", "Grafana admin 口令"),
          P("url", "https://%s/login" % M["host"], "截图 地址栏"), P("account", M["admin"], "截图 用户名框")],
         ["plaintext_credential", "privileged_account_exposure", "password_reuse"], None)


def _dashboard_d11(c, ctx):
    rel = "截图/双十一零点实时交易大盘.webp"
    L = ctx.SYS["log"]
    panels = [{"title": "App 网关 QPS", "value": "41.7", "unit": "万", "series": [8, 15, 33, 41.7, 39], "status": "ok"},
              {"title": "下单成功率", "value": "99.96", "unit": "%", "status": "ok"},
              {"title": "支付回调 P99", "value": "430", "unit": "ms", "series": [380, 420, 450, 430]},
              {"title": "风控拦截率", "value": "1.8", "unit": "%", "series": [1.2, 1.6, 1.9, 1.8], "kind": "bar"},
              {"title": "日志平台写入", "value": "延迟 12", "unit": "s", "status": "warn",
               "note": ["ES %s" % L["ip"], "写入账号 %s" % L["admin"]]},
              {"title": "K8s 节点", "value": "152/152", "unit": "Ready", "status": "ok"}]
    art = I.dashboard_screenshot("屿集双十一实时交易大盘", panels, fmt="webp", subtitle="prod-ly1 · 作战室",
                                 dt=dt(11, 11, 0, 3))
    _img(c, rel, art, "webp",
         "产品部庞若溪 11 月 11 日零点三分在作战室拍下发到管理层群的实时交易大盘截图，日志面板角落带着 ES 地址和写入账号",
         [P("ip", L["ip"], "截图 日志平台面板"), P("account", L["admin"], "截图 日志平台面板")],
         ["privileged_account_exposure"], None)


def _term_bastion_dump(c, ctx):
    rel = "截图/堡垒机会话-用户中心库导出手机号.png"
    U = ctx.SYS["ucenter"]
    art = I.terminal_screenshot([
        ("[sysadmin@jump ~]$", "ssh dba@10.81.40.12", ["Last login: Mon Aug 10 23:02:11 2026 from 10.81.10.20"]),
        ("[dba@ucenter-db02 ~]$", "mysql -u %s -p'%s' ucenter -e \"select mobile from user_account where reg_time > "
         "'2026-07-01'\" > /tmp/new_users_0810.csv" % (U["admin"], U["pw"]),
         ["mysql: [Warning] Using a password on the command line interface can be insecure."]),
        ("[dba@ucenter-db02 ~]$", "wc -l /tmp/new_users_0810.csv && mc cp /tmp/new_users_0810.csv py-oss/py-app-public/",
         ["41873 /tmp/new_users_0810.csv", "...new_users_0810.csv:  1.12 MiB / 1.12 MiB  100.00%"]),
    ], title="jump.pengyu-tech.example - 会话 #81762", theme="linux", width=1240)
    _img(c, rel, art, "png",
         "安全部事后调查公开桶事件时从堡垒机录像里截出的 8 月 10 日会话画面：数据部临时导出新用户手机号并上传到"
         "py-app-public 桶，命令行带着用户中心库口令",
         [P("credential", U["pw"], "截图 mysql 命令行", "用户中心库 uc_app 口令"), P("account", U["admin"], "截图"),
          P("ip", "10.81.40.12", "截图 第1条命令")],
         ["plaintext_credential", "privileged_account_exposure", "password_reuse"], "terminal")


def _whiteboard(c, ctx):
    rel = "截图/作战室白板照片（双十一值守）.jpg"
    rng = c.rng(rel)
    # 手写感的白板照片：每行略有横向偏移与深浅变化，整体旋转 + 噪点 + 边角阴影
    lines = [("双十一作战室  11/10 20:00 — 11/12 02:00", (18, 24, 96)),
             ("", None),
             ("访客 Wi-Fi   PY-WarRoom / Wr#1111py", (18, 24, 96)),
             ("堡垒机应急  sysadmin / %s" % ctx.PW["bastion"], (150, 30, 30)),
             ("VPN 备用    vpn-ops / %s" % ctx.PW["vpn"], (150, 30, 30)),
             ("", None),
             ("汇岚驻场  缪工 %s" % ctx.VENDOR["汇岚支付"]["mobile"], (14, 96, 52)),
             ("栈桥云 7x24  %s" % ctx.VENDOR["栈桥云"]["mobile"], (14, 96, 52)),
             ("", None),
             ("★ 有异常先群里喊，别自己重启（违者请奶茶）", (18, 24, 96))]
    W, H = 760, 560
    sc = I.Scene(W, H, (247, 247, 243))
    y = 64
    for text, color in lines:
        if text:
            sc.text(56 + rng.randrange(-6, 9), y, text, size=25, color=color, h=40, w=W - 130)
            sc.ocr(text)
        y += 46
    # 白板边框与笔槽
    sc.frame(24, 22, W - 48, H - 44, (168, 170, 172), width=3)
    sc.rect(24 + 60, H - 56, 150, 8, (200, 198, 194))
    sc.rotate(-1.6 + rng.random() * 0.9, (247, 247, 243))
    sc.noise(rng.randrange(10 ** 6), 14000, 178, 248)     # 手机拍摄颗粒感（绝对灰度）
    I._marker(sc, W - 30, H - 26, (120, 122, 124), 10, align="right", w=W - 60)
    sc.ocr(I.TEST_MARKER)
    art = I.render_scene(sc, fmt="jpg", quality=88)
    _img(c, rel, art, "jpg",
         "客服部葛晓岚 11 月 12 日值守结束后用手机拍下发到部门群的作战室白板照片（有拍摄角度与噪点），"
         "白板上写着堡垒机应急账号和 VPN 备用账号口令",
         [P("credential", "Wr#1111py", "白板 第3行", "作战室 Wi-Fi 口令"),
          P("credential", ctx.PW["bastion"], "白板 第4行", "堡垒机 sysadmin 应急口令"),
          P("credential", ctx.PW["vpn"], "白板 第5行", "VPN 备用账号口令"), P("account", "vpn-ops", "白板 第5行"),
          P("phone", ctx.VENDOR["汇岚支付"]["mobile"], "白板 第7行")],
         ["plaintext_credential", "privileged_account_exposure", "password_reuse"], None)


def _table_refund(c, ctx):
    rel = "截图/支付对账后台重复扣款退款列表.png"
    rng = c.rng(rel)
    rows = [["退款单号", "用户", "手机", "退款卡号", "金额（元）", "状态"]]
    pl = []
    for k in range(8):
        n, mob, card = ids.person_name(rng), ids.mobile(rng), ids.bank_card(rng, "622848")
        rows.append(["RF2026101%05d" % (5000 + k * 37), n, mob, card, "%d.%02d" % (29 + rng.randrange(900), rng.randrange(100)),
                     "待复核"])
        if k < 4:
            pl += [P("person", n, "截图 第%d行" % (k + 2)), P("bank_card", card, "截图 第%d行" % (k + 2)),
                   P("phone", mob, "截图 第%d行" % (k + 2))]
    art = I.table_screenshot(rows, title="支付对账后台 · 10·15 重复扣款退款", style="web", fmt="png",
                             footer="共 412 条  当前用户：lian.ruoxi")
    _img(c, rel, art, "png",
         "资金结算连若曦 10 月 16 日在对账后台批量审核 10·15 故障重复扣款退款时截给客服主管的列表，含用户手机号和退款卡号",
         pl, ["bulk_pii_exposure"], "table")


def _scan_seat_pledge(c, ctx):
    rel = "扫描件/知微客服新坐席保密承诺书签字页（扫描）.jpg"
    rng = c.rng(rel)
    lines = ["芃屿科技用户信息保密承诺书（承诺人名单页）",
             "承诺事项：不拍照、不抄录、不外传用户信息；签名在原件，本页为名单与身份核对页。", ""]
    pl = []
    for k in range(11):
        n, idc = ids.person_name(rng), ids.id_card(rng)
        lines.append("%02d. %s  坐席 ZW%04d  身份证 %s" % (k + 1, n, 3101 + k, idc))
        pl += [P("person", n, "扫描件 第%d行" % (k + 4)), P("id_card", idc, "扫描件 第%d行" % (k + 4))]
    lines += ["", "外包方：%s（盖章）" % ctx.VENDOR["知微客服"]["name"], "收件：客服部 麦嘉琪  2026-11-02"]
    art = I.scanned_document(lines, rng, fmt="jpeg", seal="知微客服外包服务有限公司", size=16)
    pl += [P("organization", ctx.VENDOR["知微客服"]["name"], "扫描件"), P("person", "麦嘉琪", "扫描件 末行")]
    _img(c, rel, art, "jpg",
         "客服主管麦嘉琪 11 月 2 日收到知微客服回传的保密承诺书扫描件（承诺人名单页，外包方盖章；承诺人签名在"
         "原件留存），名单页登记了 11 名双十一新增坐席的身份证号",
         pl, ["bulk_pii_exposure"], "scan")


def _chat_alert(c, ctx):
    rel = "截图/告警群-支付网关回调超时（10·15）.png"
    msgs = [("Alertmanager", "2026-10-15 20:41", "[P1] paygw callback_success_rate=62% < 95%", False),
            ("Alertmanager", None, "[P1] redis pool exhausted 10.81.40.71:6379", False),
            ("滕书豪", "2026-10-15 20:44", "我先看，@车雨桐 回调那边你在吗", False),
            ("车雨桐", None, "在，连接池满了，Redis 口令 %s 我手工连上看了" % ctx.PW["redis"], False),
            ("官乐天", "2026-10-15 20:52", "汇岚那边说他们重试翻了 7 倍", False),
            ("滕书豪", None, "准备扩连接池滚动重启", True)]
    art = I.chat_screenshot(msgs, title="SRE 告警-生产（56）", fmt="png", width=820)
    _img(c, rel, art, "png",
         "10 月 15 日支付网关 P1 故障时 SRE 告警群的截图，被复盘会引用，支付网关开发在群里说出了 Redis 口令",
         [P("credential", ctx.PW["redis"], "截图 第4条消息", "生产 Redis requirepass"),
          P("ip", "10.81.40.71", "截图 第2条消息"), P("person", "车雨桐", "截图 昵称"), P("person", "官乐天", "截图 昵称")],
         ["plaintext_credential", "password_reuse"], "chat")
