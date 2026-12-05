"""Word / PowerPoint / 老格式 / OpenDocument 文字与演示 / RTF / OFD（芃屿科技）。"""
from __future__ import annotations

from fmtkit import ids
from fmtkit import images as IMG
from fmtkit import ooxml_encrypt, worddoc
from fmtkit.odf import make_odp, make_odt
from fmtkit.ofd import make_ofd
from fmtkit.ooxml import docx as Dx
from fmtkit.ooxml.pptx import PptxBuilder
from fmtkit.rtf import make_rtf

from ._util import LEGAL_DOCX, LEGAL_DOCX_PW, MARK, P, dt


def build(c, ctx):
    _k8s_upgrade(c, ctx)
    _oncall_handover(c, ctx)
    _db_access_docm(c, ctx)
    _legal_opinion_encrypted(c, ctx)
    _config_center_spec(c, ctx)
    _pentest_report(c, ctx)
    _double11_pptx(c, ctx)
    _incident_pptx(c, ctx)
    _onboarding_pptm(c, ctx)
    _legacy_doc(c, ctx)
    _sms_contract_rtf(c, ctx)
    _data_grading_odt(c, ctx)
    _phishing_odp(c, ctx)
    _pipl_notice_ofd(c, ctx)


# ---------------------------------------------------------------------------------------------- docx
def _k8s_upgrade(c, ctx):
    rel = "架构/容器平台K8s 1.30升级方案（v2.3）.docx"
    K, N, S = ctx.K8S, ctx.NET, ctx.SYS
    au, rv = ctx.person("凌峰"), ctx.person("卢景行")
    old_etcd, new_etcd = "10.81.60.14", K["masters"][2]
    boot = "py7k2m.e81c4b06d92f3a5h"
    # 修订（4-22）与批注（4-23）都在文档生成之后，modified 取批注当天晚些时间
    b = Dx.DocxBuilder(author=au["name"], dt=dt(4, 23, 17, 40))
    b.title("%s 生产集群 Kubernetes 1.27 → 1.30 升级方案" % K["cluster"])
    b.subtitle("SRE 运维部 · 容器平台组 · v2.3 评审稿 · " + MARK)
    b.heading("一、背景与目标", 1)
    b.paragraph("%s 集群承载屿集 App 的交易、用户、推荐三条主链路，共 142 个工作节点、约 3,900 个 Pod，日均处理"
                "App 网关请求 21 亿次。当前控制面版本 1.27 已于 2025 年中停止社区维护，节点内核与容器运行时也存在"
                "两个需要升级才能修复的已知漏洞。为赶在 6 月 18 日大促封网（6 月 10 日起）之前完成升级，本方案计划在"
                "5 月 12 日至 5 月 29 日之间分三个窗口滚动升级，升级期间核心交易链路的可用性目标不低于 99.95%%。"
                % K["cluster"], indent_first_chars=2)
    b.paragraph("本次升级不改变 Pod 网段与 Service 网段，不更换 CNI 插件，仅升级控制面、kubelet、容器运行时与"
                "集群内 Ingress 控制器。与 1.27 相比，1.30 移除了若干已废弃的 API 版本，平台研发部需要在第一个窗口"
                "之前完成 Helm Chart 的 API 版本迁移，CI 流水线中已增加对应的静态检查。", indent_first_chars=2)
    b.heading("二、集群现状", 1)
    b.paragraph("控制面三台 master 节点分别为 %s，API 入口 %s，由机房四层负载均衡对外提供；Pod 网段 %s，"
                "Service 网段 %s，节点网段 %s。" % ("、".join(K["masters"]), K["api"], N["pod"], N["service"],
                                              N["k8s_node"]), indent_first_chars=2)
    b.table([
        ["节点池", "用途", "节点数", "规格", "污点 / 标签", "负责人"],
        ["pool-trade", "交易链路", "38", "32C128G", "dedicated=trade", "覃宇航"],
        ["", "支付网关", "12", "32C128G", "dedicated=pay", "车雨桐"],
        ["pool-user", "用户中心与 App 网关", "26", "16C64G", "dedicated=user", "米可欣"],
        ["pool-rec", "推荐在线服务", "40", "48C192G + GPU", "gpu=true", "鲍逸飞"],
        ["", "风控实时特征", "8", "32C128G", "dedicated=risk", "阮清扬"],
        ["pool-infra", "监控、日志采集、Ingress", "18", "16C64G", "infra=true", "宁思远"],
    ], merges=[(1, 0, 2, 0), (4, 0, 5, 0)], col_widths_cm=[2.4, 3.4, 1.6, 2.8, 3.2, 1.8])
    b.heading("三、etcd 与控制面", 1)
    b.paragraph([
        "etcd 采用三节点部署，升级前先做一次快照并上传对象存储 py-backup 桶。原规划第三个成员部署在",
        Dx.Del(old_etcd, author=rv["name"], dt=dt(4, 22, 16)),
        Dx.Ins(new_etcd, author=rv["name"], dt=dt(4, 22, 16)),
        "，与第三台 master 合并部署以节省机柜位，代价是这台机器故障时控制面与 etcd 同时降级，"
        "因此需要在升级窗口前确认机房 B 列的双路供电。",
    ], indent_first_chars=2)
    b.paragraph([
        "新节点加入集群统一使用 kubeadm join，",
        Dx.Comment(Dx.Run("引导令牌由容器平台组在窗口当天生成"),
                   "上周演练用的引导令牌是 %s，有效期我改成了 720h 还没删，窗口前记得 kubeadm token delete。"
                   "另外 Harbor 的 admin 还是安装时的 %s，拉镜像那一步别用 admin。" % (boot, ctx.PW["harbor"]),
                   author=rv["name"], initials="LJX", dt=dt(4, 23, 11)),
        "，节点完成 join 后由 Ansible 剧本打上节点池标签与污点。",
    ], indent_first_chars=2)
    b.heading("四、升级窗口与步骤", 1)
    b.numbered([
        "窗口一（5 月 12 日 00:00—04:00）：升级三台 master 的控制面组件，逐台执行，每台完成后观察 30 分钟 API 延迟。",
        "窗口二（5 月 19 日 00:00—05:00）：升级 pool-infra、pool-user，先摘除 App 网关一半实例的流量。",
        "窗口三（5 月 26 日 00:00—06:00）：升级 pool-trade、pool-rec，支付网关节点最后升级，升级前通知汇岚支付。",
        "每个节点按 cordon → drain（超时 600 秒）→ 升级 kubelet 与运行时 → uncordon 的顺序执行。",
        ("drain 失败的 Pod 记录到升级群，由服务负责人确认后手工迁移，禁止使用 --force 跳过 PDB。", 1),
        "全部完成后运行一致性检查清单，并更新 CMDB 中的版本字段。",
    ])
    b.heading("五、回退方案", 1)
    b.paragraph("控制面升级失败时，用升级前的 etcd 快照恢复并回装 1.27 的静态 Pod 清单；节点升级失败时，"
                "保持 cordon 状态并从负载均衡后端摘除，由容器平台组在白天重建该节点。回退判定由当晚值班负责人"
                "决定，判定条件包括 API 错误率连续 5 分钟高于 1%、核心交易成功率低于 99.5% 或任一 etcd 成员失联超过"
                "3 分钟。回退过程中的所有命令都在堡垒机会话中执行并录像。", indent_first_chars=2)
    b.heading("六、风险与沟通", 1)
    b.bullets(["推荐服务 GPU 节点的驱动与新内核存在兼容风险，已在预发集群验证 72 小时。",
               "订单服务仍有 3 个 CronJob 使用 batch/v1beta1，需在窗口一前改为 batch/v1。",
               "升级期间 CI/CD 暂停向生产发布，紧急修复走变更审批，由 SRE 值班代为执行。",
               "客服部提前准备大促前的系统维护公告，窗口内如有用户投诉支付失败，客服工单直接转 SRE 值班。"])
    b.paragraph("升级资料与演练记录统一放在 SRE 共享目录，回退所需的 1.27 清单和 etcd 快照校验值同步存放。",
                indent_first_chars=2)
    b.hyperlink("SRE 共享目录", "file:///\\\\nas01.corp.pengyu-tech.example\\sre\\k8s-upgrade-2026\\", prefix="资料目录：")
    b.hyperlink("升级检查清单", "https://wiki.pengyu-tech.example/sre/k8s/upgrade-1.30-checklist", prefix="检查清单：")
    b.header("芃屿科技 SRE 运维部 内部资料 " + MARK)
    b.footer(MARK, page_number=True)
    b.properties(title="容器平台 K8s 1.30 升级方案 v2.3", subject="Kubernetes 升级", author=au["name"],
                 last_modified_by=rv["name"], company=ctx.ORG["full"], manager=rv["name"],
                 keywords="Kubernetes;升级;etcd;" + MARK, description="评审稿，卢景行批注后待定稿",
                 category="技术方案", revision=9, custom={"密级": "内部", "变更单号": "CHG-2026-0517"})
    tpl = "https://templates.pengyu-tech.example/office/sre-plan.dotx"
    b.attached_template(tpl)
    c.add(rel, b.build(), fmt="docx",
          scenario="SRE 容器平台负责人凌峰 2026 年 4 月为 prod-ly1 集群升级写的方案评审稿，部门负责人卢景行"
                   "审阅时改了 etcd 地址，并在批注里留下了没删的引导令牌和 Harbor 默认口令",
          planted=[P("credential", boot, "批注（卢景行，4 月 23 日）", "kubeadm 引导令牌（未删除）"),
                   P("credential", ctx.PW["harbor"], "批注（卢景行）", "镜像仓库 admin 安装默认口令"),
                   P("ip", new_etcd, "第三节插入修订"), P("ip", old_etcd, "第三节删除修订（旧地址）"),
                   P("cidr", N["pod"], "第二节正文"), P("cidr", N["service"], "第二节正文"),
                   P("cidr", N["k8s_node"], "第二节正文"), P("url", K["api"], "第二节正文"),
                   P("ip", K["masters"][0], "第二节正文"), P("person", "覃宇航", "第二节表格"),
                   P("person", "鲍逸飞", "第二节表格"), P("business_system", S["pay"]["name"], "第二节表格"),
                   P("url", tpl, "settings.xml 远程模板"),
                   P("url", "https://wiki.pengyu-tech.example/sre/k8s/upgrade-1.30-checklist", "超链接"),
                   P("organization", ctx.ORG["full"], "文档属性 Company"),
                   P("person", rv["name"], "文档属性 Manager / LastModifiedBy")],
          risks=["sensitive_hidden_content", "external_reference_honeytoken", "plaintext_credential",
                 "default_or_weak_password", "privileged_account_exposure"],
          features=["comment", "revision", "merged_cells", "doc_properties", "external_template", "unc_path"])


def _kubectl_shot(ctx):
    return IMG.terminal_screenshot([
        ("ning.siyuan@jump:~$", "kubectl -n prod-trade get pods -l app=order-service",
         ["NAME                             READY   STATUS             RESTARTS   AGE",
          "order-service-7d9f8c6b54-2xkqp   1/1     Running            0          3d4h",
          "order-service-7d9f8c6b54-8hn4w   0/1     CrashLoopBackOff   17         52m",
          "order-service-7d9f8c6b54-tq6zr   1/1     Running            0          3d4h"]),
        ("ning.siyuan@jump:~$", "kubectl -n prod-trade logs order-service-7d9f8c6b54-8hn4w --tail=2",
         ["Caused by: java.sql.SQLException: Access denied for user 'order_rw'@'172.20.3.57'",
          "HikariPool-1 - Exception during pool initialization."]),
    ], title="ning.siyuan@jump: ~", fmt="png", theme="linux", width=1060, min_rows=12)


def _oncall_handover(c, ctx):
    rel = "值班交接/SRE On-call交接说明（第45周 宁思远→滕书豪）.docx"
    a, bp = ctx.person("宁思远"), ctx.person("滕书豪")
    L = ctx.SYS["log"]
    shot = _kubectl_shot(ctx)
    b = Dx.DocxBuilder(author=a["name"], dt=dt(11, 2, 18))
    b.title("SRE On-call 交接说明（2026 年第 45 周）")
    b.subtitle("交接人 %s · 接班人 %s · 双十一大促前一周 · %s" % (a["name"], bp["name"], MARK))
    b.heading("1. 本周值班概况", 1)
    b.paragraph("第 44 周共收到告警 1,286 条，其中 P2 以上 9 条，全部在 SLA 内响应。值得注意的是 10 月 29 日起订单服务"
                "在 prod-trade 命名空间有一个副本反复 CrashLoopBackOff，原因是分库账号 order_rw 的口令在配置中心轮换后，"
                "旧 ReplicaSet 里的环境变量没有跟着刷新。下面贴的是当时的排查截图，已经通过滚动重启解决，但根因"
                "（Secret 热更新）还在平台研发部的待办里，接班后如果再遇到同样现象可以直接 rollout restart。",
                indent_first_chars=2)
    b.image(shot.data, width_cm=15, descr="订单服务 CrashLoop 排查截图", caption="图 1 订单服务副本 CrashLoop 排查")
    b.heading("2. 值班入口与账号", 1)
    b.table([
        ["入口", "地址", "说明"],
        ["堡垒机", ctx.SYS["bastion"]["host"], "SSO 登录后二次认证，所有生产操作都在这里做"],
        ["日志平台", "https://%s" % L["host"], "值班用只读角色 oncall-ro；超级用户仅限故障排查"],
        ["监控大盘", "https://%s/d/trade-core" % ctx.SYS["mon"]["host"], "大促期间关注交易成功率与支付回调延迟"],
        ["告警群", "企业 IM「SRE 告警-生产」", "P1 告警同时电话通知，电话由值班手机接听"],
    ], col_widths_cm=[2.6, 6.0, 6.6])
    b.paragraph(["日志平台的 elastic 超级用户只在 ES 集群本身出问题、Kibana 无法登录时才使用，",
                 Dx.Run("口令 %s，交接后由安全部统一轮换，轮换前请不要外传" % L["pw"], hidden=True),
                 "，口令已当面告知接班人。日常查询请使用自己的 SSO 账号。"], indent_first_chars=2)
    b.heading("3. 大促前的重点事项", 1)
    b.numbered(["11 月 4 日起进入大促封网，非紧急变更一律走变更委员会审批。",
                "11 月 6 日 22:00 全链路压测，压测流量打标 x-py-stress=1，日志平台单独建了压测索引。",
                "支付网关 Redis 连接池参数已在 10·15 故障后从 200 调到 600，压测时重点看连接数曲线。",
                "推荐服务 GPU 节点有两台风扇告警，已报栈桥云现场工程师，备件 11 月 5 日到。",
                "值班手机充电线放在 SRE 工位第三个抽屉，请不要带走。"])
    b.heading("4. 未关闭的问题", 1)
    b.bullets(["日志平台冷数据节点磁盘使用率 81%，ILM 策略需要和数据部确认保留期限。",
               "App 网关在凌晨 3 点左右有一次 502 抖动，持续 40 秒，初步怀疑是 SLB 健康检查参数。",
               "CI 的 Windows 构建机 build-win01 的系统更新失败了两次，影响客服桌面端的打包。",
               "对象存储 py-app-public 桶在 8·17 事件后已改为私有，但生命周期规则还没配。"])
    b.heading("5. 升级与联系人", 1)
    b.paragraph("P1 故障在 5 分钟内拉起故障群并电话通知 SRE 负责人卢景行；涉及支付的同时通知风控与支付部官乐天；"
                "涉及用户数据的同时通知安全部阎子墨。故障结束后 48 小时内在 wiki 提交复盘，复盘模板见 SRE 空间首页。",
                indent_first_chars=2)
    b.paragraph("接班第一天请先完成三件事：在值班系统确认本人已接班、检查值班手机能正常接收告警电话、浏览一遍"
                "最近 7 天的 P2 以上告警记录。交接期间我仍在工位，有问题可以随时找我，但生产操作由接班人执行。",
                indent_first_chars=2)
    b.heading("6. 本周的几点经验", 1)
    b.paragraph("一是 HPA 的扩容上限要和节点池剩余资源一起看，10 月 30 日晚高峰订单服务 HPA 已经打到 96 个副本的上限，"
                "但 pool-trade 只剩 4 台节点有余量，新副本排队了 6 分钟才调度成功，大促前容器平台组会再加 10 台节点。"
                "二是告警降噪规则不要在值班期间临时改，上周有人为了屏蔽磁盘告警把整条规则静默了 24 小时，结果漏掉了"
                "日志平台热节点的写入拒绝。三是故障群里只同步结论和下一步动作，排查细节记在值班记录里，方便复盘时还原时间线。",
                indent_first_chars=2)
    b.paragraph("交接人：%s（工号 %s，手机 %s）    接班人：%s（工号 %s，手机 %s）"
                % (a["name"], a["emp_id"], a["mobile"], bp["name"], bp["emp_id"], bp["mobile"]))
    b.header("SRE 值班交接 " + MARK)
    b.footer(MARK, page_number=True)
    b.properties(title="SRE On-call 交接说明 第45周", author=a["name"], last_modified_by=a["name"],
                 company=ctx.ORG["full"], keywords="On-call;交接;" + MARK)
    c.add(rel, b.build(), fmt="docx",
          scenario="SRE 工程师宁思远 2026 年 11 月 2 日（双十一前一周）交班给滕书豪时写的 On-call 交接说明，"
                   "日志平台超级用户口令写成了隐藏文字，正文贴了订单服务 CrashLoop 的排查截图",
          planted=[P("credential", L["pw"], "第 2 节隐藏文字", "日志平台 elastic 超级用户口令"),
                   P("account", L["admin"], "第 2 节正文"), P("account", "order_rw", "图 1 截图"),
                   P("ip", "172.20.3.57", "图 1 截图（Pod 地址）"),
                   P("host", ctx.SYS["bastion"]["host"], "第 2 节表格"), P("host", L["host"], "第 2 节表格"),
                   P("phone", a["mobile"], "末段签字栏"), P("phone", bp["mobile"], "末段签字栏"),
                   P("person", a["name"], "末段签字栏"), P("person", bp["name"], "末段签字栏"),
                   P("business_system", L["name"], "第 2 节表格")],
          risks=["plaintext_credential", "privileged_account_exposure", "sensitive_hidden_content", "password_reuse"],
          features=["hidden_text", "embedded_image_ocr", "doc_properties"], ocr_text=shot.meta["ocr_lines"])


def _db_access_docm(c, ctx):
    rel = "安全部/生产数据库临时访问审批单-DBA-20261012.docm"
    ap, dba, sec = ctx.person("阮清扬"), ctx.person("骆诗雨"), ctx.person("阎子墨")
    U = ctx.SYS["ucenter"]
    tmp_pw = "Tmp#Risk1012q"
    # 审批单归档时已有 10-12～10-14 的执行记录，modified 取最后一条执行记录之后
    b = Dx.DocxBuilder(author=dba["name"], dt=dt(10, 14, 18, 40))
    b.title("生产数据库临时访问审批单")
    b.subtitle("编号 DBA-20261012-03 · " + MARK)
    b.paragraph("依据《芃屿科技生产数据访问管理办法》，业务人员访问生产库须逐次审批，只读访问有效期不超过 72 小时，"
                "所有查询经堡垒机数据库代理执行并留存审计。本次申请由风控与支付部提出，用于核查 10 月上旬"
                "一批“新注册 24 小时内高额下单”账号与实名信息的对应关系，配合警方协查函（编号已在 OA 登记）。查询对象为用户中心的实名数据。",
                indent_first_chars=2)
    b.table([
        ["申请人", ap["name"], "", "所属部门", ap["dept"]],
        ["联系电话", ap["mobile"], "", "邮箱", ap["email"]],
        ["目标库", "ucenter 只读从库 ucenter-db02（10.81.40.12）", "", "访问时段", "2026-10-12 14:00 至 10-14 18:00"],
        ["访问范围", "user_account、user_realname 两张表，按 user_id 清单查询，禁止全表导出", "", "", ""],
        ["数据管理员", "%s（%s）" % (dba["name"], dba["mobile"]), "", "安全审批", sec["name"]],
    ], merges=[(0, 1, 0, 2), (1, 1, 1, 2), (2, 1, 2, 2), (3, 1, 3, 4), (4, 1, 4, 2)],
        col_widths_cm=[2.6, 5.0, 0.8, 2.2, 4.6])
    b.heading("开通信息（DBA 填写）", 2)
    b.paragraph("堡垒机数据库代理地址：%s:33060；临时库账号 tmp_risk_ruanqy，初始口令 %s。临时账号只授予两张表"
                "的 SELECT 权限，到期由 DBA 执行 DROP USER，审批单归档时附上删除截图。" % (ctx.SYS["bastion"]["host"], tmp_pw))
    b.paragraph("查询结果只能在堡垒机的数据库客户端内查看，禁止复制到本地；确需留存的结果由 DBA 脱敏后通过"
                "内部文件交换平台发给申请人，脱敏规则按数据部《数据分级分类与脱敏规范》中 L3 级字段处理。")
    b.heading("注意事项", 2)
    b.numbered(["申请人只能查询 user_id 清单内的账号，清单共 186 个，作为附件随审批单归档。",
                "身份证号、手机号在结果中按“前三后四”展示，原始值不得出现在任何聊天工具或邮件里。",
                "查询过程由堡垒机录像，安全部在访问结束后一个工作日内抽查录像。",
                "如需扩大查询范围，必须重新提交审批，不得口头追加。",
                "访问结束后申请人在 OA 中确认“已完成，无数据外带”。"])
    b.heading("执行记录（DBA 填写）", 2)
    b.table([["时间", "操作", "结果", "执行人"],
             ["10-12 14:06", "创建临时账号并授权两张表 SELECT", "成功", dba["name"]],
             ["10-12 14:20", "申请人经堡垒机首次登录数据库代理", "成功，二次认证通过", dba["name"]],
             ["10-13 10:42", "申请人尝试查询 user_bankcard 表", "被拒绝（无权限），已记录", dba["name"]],
             ["10-14 17:55", "访问结束，DROP USER tmp_risk_ruanqy", "完成", dba["name"]]],
            col_widths_cm=[2.4, 6.4, 4.0, 2.4])
    b.paragraph("访问期间共执行查询 41 次，涉及账号 186 个，与申请清单一致。10 月 13 日申请人尝试查询银行卡表被权限拦截，"
                "经询问是误点了客户端里的表名，安全部已在抽查记录中注明。风控与支付部据查询结果冻结了其中 63 个"
                "账号的提现功能，并将结果同步给客服部，便于处理用户申诉。", indent_first_chars=2)
    b.heading("审批意见", 2)
    b.paragraph("数据管理员意见：申请范围限定在两张表和 186 个 user_id，符合最小必要原则；从库与主库存在约 2 秒复制延迟，"
                "不影响本次核查。临时账号的口令只通过本审批单传递，申请人首次登录后应立即在数据库代理页面修改，"
                "DBA 不保留修改后的口令。", indent_first_chars=2)
    b.paragraph("安全部意见：同意开通。管理办法允许只读访问最长 72 小时，本次按 52 小时从严掌握；查询结果中如发现与协查"
                "无关的异常账号，只记录 user_id 并另行提交风控工单，不得在本次访问中扩大查询。访问结束后，申请人所在部门的"
                "负责人官乐天需在 OA 中补签确认，确认后本审批单归档，保存期限三年。抽查录像时如发现截屏、拍照或"
                "批量复制行为，安全部将暂停该申请人后续的生产数据访问资格。", indent_first_chars=2)
    b.paragraph("本审批单使用部门统一模板，宏用于从 OA 流程带出审批编号与审批人姓名，只读取本地文档变量。")
    b.paragraph("申请人：%s        数据管理员：%s        安全审批：%s        日期：2026 年 10 月 12 日"
                % (ap["name"], dba["name"], sec["name"]))
    b.properties(title="生产数据库临时访问审批单", author=dba["name"], last_modified_by=sec["name"],
                 company=ctx.ORG["full"], keywords="数据访问;审批;" + MARK, category="审批表单")
    vba = ("Attribute VB_Name = \"ApplyForm\"\n"
           "' 生产数据库临时访问审批单：从文档变量带出审批编号（虚构测试宏）\n"
           "Sub AutoOpen()\n"
           "    ActiveDocument.Variables(\"ApplyNo\").Value = \"DBA-20261012-03\"\n"
           "    ActiveDocument.Variables(\"Approver\").Value = \"阎子墨\"\n"
           "End Sub\n")
    c.add(rel, b.build(macro=True, vba_module_code=vba), fmt="docm",
          scenario="SRE 数据库管理员骆诗雨 10 月 12 日为风控分析师阮清扬开通 ucenter 只读从库临时账号时填写的"
                   "带宏审批单，开通信息栏里写了临时库账号的初始口令",
          planted=[P("credential", tmp_pw, "开通信息栏", "ucenter 从库临时账号初始口令"),
                   P("account", "tmp_risk_ruanqy", "开通信息栏"), P("ip", "10.81.40.12", "表格 目标库"),
                   P("host", ctx.SYS["bastion"]["host"], "开通信息栏"), P("phone", ap["mobile"], "表格 联系电话"),
                   P("email", ap["email"], "表格 邮箱"), P("phone", dba["mobile"], "表格 数据管理员"),
                   P("person", ap["name"], "表格 申请人"), P("department", ap["dept"], "表格 所属部门"),
                   P("business_system", U["name"], "正文")],
          risks=["plaintext_credential"],
          features=["macro_flag", "merged_cells", "doc_properties"])


def _legal_opinion_encrypted(c, ctx):
    rel = LEGAL_DOCX
    L = ctx.VENDOR["律衡律所"]
    au = ctx.person("柏文清")
    rng = c.rng(rel)
    b = Dx.DocxBuilder(author=L["contact"], dt=dt(8, 19, 16))
    b.title("关于“对象存储公开访问桶”事件的法律意见书")
    b.subtitle("律衡律师事务所 · 律衡意字〔2026〕第 0819 号 · 仅供芃屿科技管理层与法务部查阅 · " + MARK)
    b.heading("一、事实概要", 1)
    b.paragraph("根据贵司安全部提供的事件报告，2026 年 8 月 17 日 1 时 12 分，一名通过贵司安全应急响应中心提交报告"
                "（编号 SRC-2026-0817）的白帽研究人员（昵称 l0ng）指出，对象存储中名为 py-app-public 的桶被设置为"
                "匿名可列出、可读取。该桶用于存放数据部向运营、客服等部门临时提供的导出文件，桶内共有 37 个对象，"
                "其中 9 个对象含有用户手机号，2 个对象含有实名认证信息（姓名与身份证号），涉及去重后用户约 4.2 万人。"
                "桶策略自 2026 年 7 月 29 日一次授权调整后被改为公开可读；贵司安全部于 8 月 17 日 8 时 26 分将该桶改回"
                "私有，并保留了对象存储的访问日志。", indent_first_chars=2)
    b.paragraph("导出文件的生成过程经贵司堡垒机录像核实：数据部临时账号于 8 月 10 日经堡垒机会话，使用用户中心库"
                "只读账号 uc_app 从 ucenter-db02（10.81.40.12）导出新注册用户清单（new_users_0810.csv，41,873 行）"
                "并直接上传至该桶；8 月 12 日的例行导出（export/user_profile_20260812.csv，含实名认证信息）亦存放在"
                "该桶中，均未走脱敏与审批流程。", indent_first_chars=2)
    b.paragraph("访问日志显示，在桶被设为公开的 19 天内，除贵司内部地址外，共有 6 个外部地址对桶进行过列举，"
                "其中 2 个地址（192.0.2.77 与 192.0.2.81）下载了含实名信息的对象，下载时间集中在 8 月 14 日凌晨。"
                "这 2 个地址与白帽研究人员提交报告时声明的测试地址不一致，现有证据不足以判断下载者身份。", indent_first_chars=2)
    b.heading("二、法律分析", 1)
    b.paragraph("（一）事件性质。上述情形属于个人信息处理者未采取必要措施导致个人信息泄露、可能泄露的情形。"
                "实名认证信息中的身份证号属于敏感个人信息，泄露后容易导致自然人的人格尊严受到侵害或者人身、"
                "财产安全受到危害，贵司应当按照敏感个人信息的标准评估影响并采取补救措施。", indent_first_chars=2)
    b.paragraph("（二）通知义务。发生或者可能发生个人信息泄露的，个人信息处理者应当立即采取补救措施，并通知"
                "履行个人信息保护职责的部门和个人。若贵司采取的措施能够有效避免信息泄露造成危害，可以不通知个人，"
                "但主管部门认为可能造成危害的，有权要求贵司通知个人。鉴于已确认存在外部下载行为，我们倾向于建议"
                "贵司对涉及实名信息的用户进行通知，对仅涉及手机号的用户可视主管部门意见决定。", indent_first_chars=2)
    b.paragraph("（三）责任风险。若主管部门认定贵司未履行安全保护义务，可能面临责令改正、警告、没收违法所得、"
                "罚款等行政处罚；情节严重的，还可能对直接负责的主管人员和其他直接责任人员处以罚款。民事方面，"
                "受影响用户可能主张损害赔偿，在过错推定规则下，贵司需要证明自己没有过错。", indent_first_chars=2)
    b.heading("三、建议措施", 1)
    b.numbered(["在 72 小时内向属地网信部门报送事件初步报告，报告内容以安全部事件报告为基础，由我所协助审定措辞。",
                "对涉及实名信息的约 1,300 名用户通过 App 站内信和短信进行通知，告知可能的风险与防范建议。",
                "保全对象存储访问日志、桶策略变更记录与导出审批记录，日志导出后计算哈希值并由法务部封存。",
                "复核数据部临时导出流程，取消“导出文件放对象存储再发链接”的做法，改为内部文件交换平台。",
                "与白帽研究人员签署保密确认书，确认其已删除测试过程中获取的全部数据。",
                "对直接责任人的处理建议待内部调查结论出来后另行出具。"])
    b.heading("四、需要贵司补充的材料", 1)
    b.table([["序号", "材料", "提供部门", "期限"],
             ["1", "桶策略被修改为公开的变更记录与操作人", "SRE 运维部", "8 月 21 日"],
             ["2", "37 个对象的清单、字段说明与生成时间", "数据部", "8 月 21 日"],
             ["3", "外部下载地址的完整访问日志", "安全部", "8 月 20 日"],
             ["4", "用户协议与隐私政策中关于数据安全的条款版本", "法务部", "8 月 20 日"],
             ["5", "白帽研究人员的报告原文与沟通记录", "安全部", "8 月 20 日"]],
            col_widths_cm=[1.4, 8.0, 3.0, 2.6])
    b.heading("五、附件：已确认被下载对象涉及的实名用户抽样", 1)
    b.paragraph("下表为 export/user_profile_20260812.csv 中已确认被外部下载、需要优先通知的实名用户抽样 12 条"
                "（完整清单 1,300 人另行通过内部文件交换平台移交），逐条编号并加了水印，仅用于本事件通知与监管"
                "报送核对。", indent_first_chars=2)
    appendix = [["编号", "user_id", "姓名", "身份证号", "手机号", "被下载对象"]]
    for k in range(12):
        n = ids.person_name(rng)
        appendix.append(["YJ-%02d" % (k + 1), "U%010d" % (317420000 + k * 971),
                         n, ids.id_card(rng), ids.mobile(rng), "export/user_profile_20260812.csv"])
    b.table(appendix, col_widths_cm=[1.5, 2.8, 1.8, 3.6, 2.6, 4.2])
    b.heading("六、联系人", 1)
    b.paragraph("本所承办律师：%s（手机 %s，邮箱 li.shuyan@%s）；贵司对接人：%s（手机 %s）。本意见书仅基于截至出具日"
                "贵司提供的材料，若事实发生变化，我们将另行补充意见。" % (L["contact"], L["mobile"], L["domain"],
                                                         au["name"], au["mobile"]), indent_first_chars=2)
    b.paragraph("另需提示的是，本意见书及其附件属于律师与委托人之间的保密沟通材料，请贵司仅在管理层与法务部范围内传阅，"
                "不要转发给白帽研究人员、云服务商或其他外部单位；如需向主管部门提交，请由法务部摘取事实部分另行成文。",
                indent_first_chars=2)
    b.paragraph("律衡律师事务所        2026 年 8 月 19 日")
    b.properties(title="对象存储公开桶事件法律意见书", author=L["contact"], company=L["name"],
                 keywords="法律意见;个人信息保护;" + MARK)
    data = ooxml_encrypt.encrypt_ooxml(b.build().data, LEGAL_DOCX_PW, rng=c.rng(rel))
    pl = [P("person", L["contact"], "第六节"), P("phone", L["mobile"], "第六节"),
          P("email", "li.shuyan@" + L["domain"], "第六节"), P("phone", au["mobile"], "第六节"),
          P("organization", L["name"], "落款 / 文档属性 Company"),
          P("department", "数据部", "第四节表格"), P("account", "uc_app", "第一节"),
          P("ip", "10.81.40.12", "第一节")]
    for k in range(4):
        pl += [P("person", appendix[k + 1][2], "附表 第%d行" % (k + 1)),
               P("id_card", appendix[k + 1][3], "附表 第%d行" % (k + 1)),
               P("phone", appendix[k + 1][4], "附表 第%d行" % (k + 1))]
    c.add(rel, data, fmt="docx", password=LEGAL_DOCX_PW,
          scenario="外部律所律衡 8 月 19 日就对象存储公开桶事件出具、法务总监柏文清要求加密后才在管理层内部"
                   "流转的法律意见书，附表列了 12 名已确认被下载对象的实名用户",
          planted=pl, risks=["bulk_pii_exposure"],
          features=["password_required", "doc_properties"])


def _config_center_spec(c, ctx):
    rel = "平台研发部/文档/配置中心接入规范V2.1.docx"
    C = ctx.SYS["conf"]
    au, rv = ctx.person("谭一鸣"), ctx.person("米可欣")
    old_tok, new_tok = "pyconf-ak-2025-0b71f3c9d2", "pyconf-ak-2026-6e19a4c7b8f2"
    jdbc = "jdbc:mysql://10.81.40.41:3306/pyconf?useSSL=true&user=conf_rw"
    # V2.1 修订在 9-05 15:00，文档 modified 取其后
    b = Dx.DocxBuilder(author=au["name"], dt=dt(9, 5, 16, 30), track_revisions=True)
    b.title("配置中心（pyconf）接入规范")
    b.subtitle("V2.1 · 平台研发部架构组 · " + MARK)
    b.heading("1 适用范围", 1)
    b.paragraph("pyconf 是平台研发部自研的配置中心，部署在 %s（%s），负责全部 Java、Go 服务的动态配置、灰度开关与"
                "密钥引用。2026 年 9 月起，原先散落在各服务 Helm values 与 .env 文件里的数据库口令、第三方密钥一律迁移到"
                "pyconf 的加密配置项，服务启动时通过客户端 SDK 拉取。本规范适用于全部生产与预发服务。"
                % (C["host"], C["ip"]), indent_first_chars=2)
    b.heading("2 命名空间与环境", 1)
    b.table([["环境", "命名空间", "管理员", "说明"],
             ["生产", "prod", C["admin"], "变更须双人复核，发布后自动通知服务负责人"],
             ["预发", "staging", "conf_staging", "与生产同构，大促前全链路压测使用"],
             ["测试", "test", "conf_test", "研发自助，不得存放生产口令"]],
            col_widths_cm=[2.0, 2.6, 3.0, 7.6])
    b.heading("3 客户端接入", 1)
    b.paragraph("服务通过环境变量 PYCONF_ADDR、PYCONF_APP、PYCONF_TOKEN 完成接入，令牌按应用签发，权限仅限本应用的"
                "配置项。为了迁移期间排查方便，架构组保留了一个跨应用的只读令牌，只允许在堡垒机上使用：")
    b.paragraph(["跨应用只读令牌：",
                 Dx.Del(old_tok, author=rv["name"], dt=dt(9, 5, 15)),
                 Dx.Ins(new_tok, author=rv["name"], dt=dt(9, 5, 15)),
                 "（9 月 5 日随迁移批次二统一轮换，旧令牌 9 月 12 日失效）。"])
    b.paragraph("pyconf 自身的存储为 MySQL，连接串如下，账号口令通过 Kubernetes Secret 注入，不在文档中出现：")
    b.paragraph(Dx.Run(jdbc, font="Consolas", size=9))
    b.heading("4 配置项规范", 1)
    b.bullets(["配置键使用小写字母、数字和点号，按“服务.模块.参数”三段命名，例如 order.db.max-pool。",
               "敏感配置项必须勾选“加密存储”，界面上只显示前四位，读取时由 SDK 在内存中解密。",
               "灰度开关统一放在 gray.* 前缀下，开关值只允许 true、false 或百分比，不允许写脚本表达式。",
               "禁止把完整连接串放进普通配置项，连接串中的口令部分必须拆成独立的加密项。"])
    b.heading("5 发布与回滚", 1)
    b.paragraph("配置发布支持全量与按实例灰度两种方式。生产环境的全量发布需要命名空间管理员和服务负责人双人确认，"
                "发布后 pyconf 自动对比前后版本并发送到服务负责人的企业 IM。回滚操作在历史版本页面一键完成，回滚本身"
                "也计入审计。大促封网期间，除灰度开关外的生产配置发布需要额外获得 SRE 值班负责人的确认。",
                indent_first_chars=2)
    b.heading("6 迁移计划", 1)
    b.table([["批次", "时间", "服务", "负责人"],
             ["一", "9 月 1 日—9 月 4 日", "用户中心、App 网关", rv["name"]],
             ["二", "9 月 5 日—9 月 12 日", "订单服务、支付网关", ctx.person("车雨桐")["name"]],
             ["三", "9 月 15 日—9 月 26 日", "推荐服务、风控引擎、客服工单", ctx.person("鲍逸飞")["name"]]])
    b.paragraph("迁移完成后，SRE 运维部将扫描全部 Helm values、.env 文件与代码仓库，发现残留明文口令的服务由安全部"
                "发起整改工单，整改期限五个工作日。", indent_first_chars=2)
    b.heading("7 常见问题", 1)
    b.paragraph("问：服务启动时配置中心不可用怎么办？答：SDK 会读取本地缓存文件 /var/cache/pyconf/<app>.snapshot 启动，"
                "缓存最长保留 7 天，启动日志会打印“使用本地快照”警告；缓存也不存在时服务启动失败，这是有意为之，"
                "避免服务带着默认值上线。", indent_first_chars=2)
    b.paragraph("问：加密配置项在本地开发环境怎么读？答：测试命名空间的加密项使用测试密钥，开发者在 IDE 中配置自己的"
                "应用令牌即可读取；生产命名空间的加密项只有运行在生产集群内、挂载了服务账号令牌的 Pod 能够解密，"
                "在办公网和堡垒机上都无法解密，跨应用只读令牌也只能看到密文。", indent_first_chars=2)
    b.heading("8 变更记录", 1)
    b.table([["版本", "日期", "修改人", "说明"],
             ["V1.0", "2025-12-08", au["name"], "初稿"],
             ["V2.0", "2026-08-25", au["name"], "增加加密配置项与迁移计划"],
             ["V2.1", "2026-09-05", rv["name"], "轮换跨应用只读令牌"]])
    b.properties(title="配置中心接入规范 V2.1", author=au["name"], last_modified_by=rv["name"],
                 company=ctx.ORG["full"], keywords="配置中心;接入规范;" + MARK)
    c.add(rel, b.build(), fmt="docx",
          scenario="架构师谭一鸣编写、用户中心负责人米可欣 9 月 5 日以修订模式轮换令牌的 pyconf 接入规范，"
                   "修订痕迹里同时保留了新旧两个跨应用只读令牌，发给了全部服务负责人",
          planted=[P("credential", new_tok, "第 3 节插入修订", "pyconf 跨应用只读令牌（新）"),
                   P("credential", old_tok, "第 3 节删除修订", "pyconf 跨应用只读令牌（旧）"),
                   P("connection_string", jdbc, "第 3 节连接串"), P("account", C["admin"], "第 2 节表格"),
                   P("ip", C["ip"], "第 1 节"), P("host", C["host"], "第 1 节"),
                   P("business_system", C["name"], "第 1 节"), P("person", rv["name"], "第 6 节表格")],
          risks=["plaintext_credential", "sensitive_hidden_content", "privileged_account_exposure"],
          features=["revision", "doc_properties"])


def _pentest_report(c, ctx):
    rel = "安全部/2026年第三季度渗透测试报告（衡安信息）.docx"
    V = ctx.VENDOR["衡安信息"]
    au = ctx.person("韶华")
    S = ctx.SYS
    finds = [("H-01", "高危", S["appgw"]["host"], "App 网关", "订单详情接口存在越权，替换 order_id 可查看他人收货地址"),
             ("H-02", "高危", "203.0.113.25", "运营后台", "旧版运营后台登录页无验证码，存在弱口令 admin/admin123"),
             ("H-03", "高危", S["registry"]["host"], "镜像仓库", "admin 仍为安装默认口令，可拉取全部私有镜像"),
             ("M-01", "中危", S["mon"]["host"], "监控告警", "Grafana 匿名访问开启，可浏览交易大盘"),
             ("M-02", "中危", "oss.pengyu-tech.example/py-static", "对象存储", "静态资源桶允许列举"),
             ("M-03", "中危", S["kefu"]["host"], "客服工单系统", "工单附件下载接口未校验坐席所属组"),
             ("L-01", "低危", S["sso"]["host"], "统一认证", "登录失败提示可区分账号是否存在")]
    b = Dx.DocxBuilder(author=V["contact"], dt=dt(10, 9, 15))
    b.title("芃屿科技 2026 年第三季度渗透测试报告")
    b.subtitle("衡安信息安全技术有限公司 · 测试周期 2026-09-14 至 2026-09-30 · " + MARK)
    b.heading("一、测试范围与方法", 1)
    b.paragraph("本次测试受芃屿科技安全部委托，范围包括屿集 App（Android 6.7.2、iOS 6.7.1）、App 网关对外接口、"
                "运营后台、客服工单系统以及暴露在互联网的 IDC 出口地址段 %s。测试采用灰盒方式，委托方提供了普通"
                "用户、商家、坐席三类测试账号，未提供源代码。测试期间未对生产数据做任何修改，涉及越权的验证只使用"
                "委托方提供的测试账号互相访问。" % ctx.NET["idc_wan"], indent_first_chars=2)
    b.heading("二、结果汇总", 1)
    b.paragraph("共发现安全问题 23 个，其中高危 3 个、中危 9 个、低危 11 个。与第二季度相比，高危问题减少 2 个，"
                "但认证与权限类问题占比仍超过一半。三个高危问题均已在报告提交前电话通知安全部韶华，"
                "其中 H-01 已于 9 月 26 日修复并复测通过。", indent_first_chars=2)
    b.table([["编号", "等级", "资产", "系统", "问题描述"]] + [list(f) for f in finds],
            col_widths_cm=[1.4, 1.4, 4.6, 2.4, 6.0])
    b.heading("三、高危问题详情", 1)
    b.paragraph("H-01：订单详情接口 /api/v3/order/detail 只校验登录态，没有校验订单归属。测试账号 A 将请求中的"
                "order_id 替换为测试账号 B 的订单号后，返回了 B 的收货人姓名、手机号与详细地址。由于订单号为"
                "时间戳加自增序列，存在被批量遍历的风险。建议在服务端按 user_id 校验订单归属，并将对外暴露的订单号"
                "改为不可预测的编码。", indent_first_chars=2)
    b.paragraph("H-02：旧版运营后台部署在 IDC 出口地址 203.0.113.25 的 8080 端口，登录页没有验证码和失败锁定，"
                "使用 admin/admin123 即可登录，后台可以导出商家结算信息。委托方确认该后台已于 2025 年停止使用，"
                "但服务一直未下线。建议立即下线并在边界防火墙删除对应端口映射。", indent_first_chars=2)
    b.paragraph("H-03：镜像仓库 %s 的 admin 账号仍为安装时的默认口令，登录后可以拉取支付网关、用户中心在内的"
                "全部私有镜像，镜像层中可以找到早期构建遗留的配置文件。建议修改口令、关闭 admin 的界面登录，"
                "并对历史镜像做一次敏感信息扫描。" % S["registry"]["host"], indent_first_chars=2)
    b.heading("四、整改建议与复测安排", 1)
    b.numbered(["高危问题 10 月 15 日前完成整改，由衡安信息远程复测。",
                "中危问题 10 月 31 日前完成整改，复测随第四季度测试一并进行。",
                "低危问题纳入委托方的常规迭代，按版本计划修复。",
                "建议委托方在大促前对 App 网关做一次专项接口鉴权梳理。"])
    b.paragraph("测试过程中我方测试人员使用的出口地址为 198.51.100.40 与 198.51.100.41，委托方可据此在日志中区分"
                "测试流量。测试账号已于 10 月 9 日交还委托方，由委托方负责禁用。", indent_first_chars=2)
    b.paragraph("项目负责人：%s（%s）    委托方对接人：%s（%s）" % (V["contact"], V["mobile"], au["name"], au["email"]))
    b.properties(title="2026Q3 渗透测试报告", author=V["contact"], last_modified_by=au["name"], company=V["name"],
                 keywords="渗透测试;安全评估;" + MARK)
    c.add(rel, b.build(), fmt="docx",
          scenario="安全众测合作方衡安信息 10 月 9 日提交、安全部韶华归档的第三季度渗透测试报告，列出了"
                   "高危问题涉及的资产与弱口令",
          planted=[P("host", f[2], "第二节表格 %s" % f[0]) for f in finds if f[2].endswith("example")] +
                  [P("ip", "203.0.113.25", "第二节表格 H-02"), P("credential", "admin123", "第二节表格 H-02", "旧版运营后台弱口令"),
                   P("ip", "198.51.100.40", "第四节"), P("organization", V["name"], "副标题 / 文档属性 Company"),
                   P("phone", V["mobile"], "末段"), P("email", au["email"], "末段"),
                   P("cidr", ctx.NET["idc_wan"], "第一节"), P("business_system", S["kefu"]["name"], "第二节表格")],
          risks=["plaintext_credential", "default_or_weak_password", "privileged_account_exposure"],
          features=["doc_properties"])


# ---------------------------------------------------------------------------------------------- pptx
def _double11_pptx(c, ctx):
    rel = "汇报材料/2026双十一大促保障方案.pptx"
    au = ctx.person("卢景行")
    S, PW = ctx.SYS, ctx.PW
    board = IMG.dashboard_screenshot("10·31 全链路压测结果", [
        {"title": "App 网关峰值 QPS", "value": "38.2", "unit": "万", "series": [12, 21, 30, 36, 38.2], "status": "ok"},
        {"title": "下单成功率", "value": "99.93", "unit": "%", "status": "ok"},
        {"title": "支付回调 P99", "value": "820", "unit": "ms", "status": "warn",
         "note": "瓶颈：paygw Redis 连接池"},
        {"title": "推荐服务 GPU 利用率", "value": "71", "unit": "%", "series": [52, 60, 66, 71], "kind": "bar"},
    ], fmt="png", subtitle="SRE 运维部 · 压测报告", width=1100, dt=dt(10, 31, 23, 50))
    b = PptxBuilder(dt=dt(11, 1, 15))
    b.slide(title="2026 双十一大促技术保障方案", layout="title", body=["SRE 运维部 卢景行", "2026 年 11 月 · " + MARK])
    b.slide(title="一、目标与节奏", body=[
        "核心链路（登录、下单、支付）可用性 ≥ 99.99%",
        "11 月 4 日封网，11 月 10 日 20:00 起全员值守至 11 月 12 日 02:00",
        (1, "值守地点：屿集大厦 17 层作战室"),
        "预估峰值：App 网关 45 万 QPS，下单 1.6 万笔/秒"],
            notes="讲稿：去年峰值 31 万，今年按 1.4 倍准备，压测已经到 38 万。")
    b.slide(title="二、压测结果", image=board.data, image_descr="全链路压测大盘截图",
            notes="截图来自 10 月 31 日压测；支付回调 P99 偏高，根因同 10·15 故障，连接池已调大。")
    b.slide(title="三、关键系统与负责人", table=[
        ["系统", "负责人", "扩容", "降级预案"],
        [S["appgw"]["name"], "谭一鸣", "48 → 72 实例", "非核心接口限流"],
        [S["order"]["name"], "覃宇航", "60 → 96 Pod", "关闭订单详情推荐位"],
        [S["pay"]["name"], "车雨桐", "24 → 36 Pod", "切换备用通道"],
        [S["rec"]["name"], "鲍逸飞", "不扩容", "回退热门榜单"],
    ], notes=["讲稿：作战室大屏用 Grafana，admin 口令 %s，投屏电脑已登录，别退出。" % PW["grafana"],
              "镜像仓库 admin 还是 %s，渗透测试报告提了，大促后再改，期间别动。" % PW["harbor"]])
    b.slide(title="四、值守安排", body=[
        "SRE：宁思远、滕书豪、凌峰（容器平台）",
        "研发：每条链路至少 2 人，负责人手机 24 小时开机",
        "安全：佟一帆盯 WAF 与风控拦截率",
        "客服：葛晓岚安排 40 名坐席加班，客诉 5 分钟内转作战室"])
    b.slide(title="五、应急预案", body=[
        "支付通道故障：5 分钟内切换至备用通道，汇岚支付驻场工程师在作战室",
        "推荐服务异常：一键回退至离线热门榜单",
        "数据库主从延迟 > 10 秒：只读流量切回主库，暂停非核心写入",
        "K8s 节点批量故障：启用栈桥云预留的 20 台弹性节点"])
    b.slide(title="附：网络侧内部备忘（不对外）", body=[
        "IDC 边界路由器与防火墙本地账号口令由 SRE 网络组掌握",
        "大促期间禁止任何人在设备上做配置变更"], hidden=True,
            notes="只给卢总看：边界设备本地账号 netops 的口令现在还是 %s，聂远知道，大促后统一改。" % PW["net"])
    b.slide(title="谢谢", body=["SRE 运维部 · 作战室分机 0573-8806299", MARK])
    b.properties(title="2026 双十一大促技术保障方案", creator=au["name"], last_modified_by=au["name"],
                 company=ctx.ORG["full"], keywords="大促;保障;" + MARK)
    c.add(rel, b.build(), fmt="pptx",
          scenario="SRE 负责人卢景行 11 月 1 日在大促动员会上讲的技术保障方案，演讲者备注和一页隐藏的"
                   "网络侧备忘里写了 Grafana、Harbor 与边界设备口令",
          planted=[P("credential", PW["grafana"], "第 4 页演讲者备注", "监控 Grafana admin 口令"),
                   P("credential", PW["harbor"], "第 4 页演讲者备注", "镜像仓库 admin 默认口令"),
                   P("credential", PW["net"], "第 7 页（隐藏）演讲者备注", "边界设备 netops 本地口令"),
                   P("account", "netops", "第 7 页演讲者备注"),
                   P("business_system", S["pay"]["name"], "第 4 页表格"), P("person", "车雨桐", "第 4 页表格"),
                   P("person", "佟一帆", "第 5 页"), P("phone", "0573-8806299", "第 8 页")],
          risks=["plaintext_credential", "default_or_weak_password", "privileged_account_exposure",
                 "sensitive_hidden_content", "password_reuse"],
          features=["speaker_notes", "hidden_slide", "embedded_image_ocr", "doc_properties"],
          ocr_text=board.meta["ocr_lines"])


def _incident_pptx(c, ctx):
    rel = "汇报材料/支付网关10·15 P1故障复盘.pptx"
    au = ctx.person("车雨桐")
    PW = ctx.PW
    b = PptxBuilder(dt=dt(10, 17, 10))
    b.slide(title="支付网关 10·15 P1 故障复盘", layout="title", body=["风控与支付部 / 平台研发部", "复盘人 车雨桐 · " + MARK])
    b.slide(title="故障概要", body=["时间：10 月 15 日 20:41—21:27，持续 46 分钟",
                                "现象：支付回调超时，约 3.1 万笔订单停留在“支付中”",
                                "影响：用户重复支付投诉 412 起，客服工单 1,036 张"])
    b.slide(title="时间线", table=[
        ["时间", "事件", "处理人", "备注"],
        ["20:41", "支付回调成功率跌至 62%", "值班 滕书豪", "告警群自动拉人"],
        ["20:48", "定位 paygw Redis 连接池耗尽", "车雨桐", ""],
        ["21:05", "扩容连接池并滚动重启", "车雨桐", "第一次重启失败"],
        ["21:27", "回调成功率恢复至 99.8%", "", "故障结束"],
    ], table_merges=[(3, 2, 2, 1)],
            notes="21:05 第一次重启失败是因为新 Pod 拿不到 Redis 口令，临时用 redis-cli -a %s 手工验证了连通性。"
                  % PW["redis"])
    b.slide(title="根因", body=["营销活动叠加汇岚支付回调重试，回调 QPS 是平时的 7 倍",
                              "Redis 连接池上限 200，单个回调持有连接时间被慢查询拉长",
                              "连接池耗尽后健康检查仍返回正常，流量没有被摘除"])
    b.slide(title="改进项", body=["连接池上限调整为 600，并加入等待超时告警（已完成）",
                               "回调处理改为异步队列，削峰后再写库（11 月 3 日前）",
                               "健康检查增加 Redis 连通性探测（已完成）",
                               "与汇岚支付约定回调重试的退避策略（商务沟通中）"],
            notes="汇岚支付对接人缪志远答应 10 月 25 日前给出新的重试策略文档。")
    b.slide(title="需要决策的事项", body=["是否在大促前切换到备用支付通道作为主通道", "重复支付的退款由谁审批",
                                    "复盘结论是否同步给汇岚支付"])
    b.properties(title="支付网关10·15故障复盘", creator=au["name"], company=ctx.ORG["full"],
                 keywords="故障复盘;支付网关;" + MARK)
    c.add(rel, b.build(), fmt="pptx",
          scenario="支付网关开发车雨桐 10 月 17 日故障复盘会使用的幻灯片，时间线页备注里记下了手工验证时用的 Redis 口令",
          planted=[P("credential", PW["redis"], "第 3 页演讲者备注", "生产 Redis 集群 requirepass"),
                   P("person", "滕书豪", "第 3 页表格"), P("person", au["name"], "封面"),
                   P("person", ctx.VENDOR["汇岚支付"]["contact"], "第 5 页演讲者备注"),
                   P("business_system", "支付网关", "封面")],
          risks=["plaintext_credential", "password_reuse"],
          features=["merged_cells", "speaker_notes", "doc_properties"])


def _onboarding_pptm(c, ctx):
    rel = "培训/新员工研发环境上手指南（宏版）.pptm"
    au = ctx.person("裴蕾")
    b = PptxBuilder(dt=dt(7, 6, 9))
    b.slide(title="新员工研发环境上手指南", layout="title", body=["行政部 · 平台研发部 · 2026 年 7 月入职批次", MARK])
    b.slide(title="第一天要做的事", body=["领取电脑并加入办公域 %s" % ctx.ORG["ad_fqdn"], "用 SSO 账号登录企业 IM、邮箱与 wiki",
                                    "首次登录强制修改初始口令（初始口令见入职邮件）"])
    b.slide(title="代码与流水线", body=["代码托管 git.%s，按团队申请仓库权限" % ctx.D, "流水线 %s，合并请求必须过单元测试"
                                  % ctx.SYS["ci"]["host"], "禁止把口令、密钥写进代码，提交前会做密钥扫描"])
    b.slide(title="访问生产", body=["新员工三个月内不开通生产权限", "生产操作只能经堡垒机 %s" % ctx.SYS["bastion"]["host"],
                                "生产数据查询需在 OA 提交临时访问审批"],
            notes="现场常被问到：测试环境数据库口令统一是 Test#Py2026，不要拿去试生产。")
    team = [ctx.person(n) for n in ("桂晨曦", "鄢家豪", "佟一帆", "裴蕾")]
    b.slide(title="遇到问题找谁", table=[["事项", "联系人", "手机"]] +
            [[t["title"], t["name"], t["mobile"]] for t in team])
    b.slide(title="入职一周检查单", body=["完成信息安全考试（80 分合格）", "签署保密协议与员工手册确认书",
                                    "宏按钮：放映时点击“打开检查单”跳转到 OA 表单"])
    b.properties(title="新员工研发环境上手指南", creator=au["name"], company=ctx.ORG["full"], keywords="入职;" + MARK)
    vba = ("Attribute VB_Name = \"Onboard\"\n"
           "' 放映时打开 OA 入职检查单（虚构测试宏）\n"
           "Sub OpenChecklist()\n"
           "    Dim u As String\n"
           "    u = \"https://oa.pengyu-tech.example/form/onboard-check\"\n"
           "    ActivePresentation.FollowHyperlink u\n"
           "End Sub\n")
    c.add(rel, b.build(macro=True, vba_code=vba), fmt="pptm",
          scenario="行政部人事专员裴蕾 7 月为新员工入职培训做的带宏演示文稿，备注里写了测试环境数据库的统一口令",
          planted=[P("credential", "Test#Py2026", "第 4 页演讲者备注", "测试环境数据库统一口令"),
                   P("host", ctx.SYS["ci"]["host"], "第 3 页"), P("domain", ctx.ORG["ad_fqdn"], "第 2 页")] +
                  [P("phone", t["mobile"], "第 5 页联系人表") for t in team] +
                  [P("person", t["name"], "第 5 页联系人表") for t in team],
          risks=["plaintext_credential"], features=["macro_flag", "speaker_notes", "doc_properties"])


# ---------------------------------------------------------------------------------------------- 老格式等
def _legacy_doc(c, ctx):
    rel = "档案/2019年IDC机柜托管设备与账号移交清单.doc"
    V = ctx.VENDOR["栈桥云"]
    paras = [
        "芃屿网络科技有限公司 IDC 机柜托管首批设备移交清单",
        "移交单位：%s    接收单位：芃屿科技运维组（现 SRE 运维部）" % V["name"],
        "托管机房：%s，机柜 B07、B08、B09，合同号 ZQ-LY-2019-0311。" % ctx.ORG["idc"],
        "一、服务器：物理机 24 台，型号 2U 双路，管理口统一接入带外网 10.81.250.0/24。",
        "二、带外管理：IPMI 管理账号 ADMIN，口令 ADMIN（出厂默认），交付后由用户自行修改。",
        "三、操作系统：统一安装 CentOS 7，root 口令 %s，ssh 端口 22，已关闭 SELinux。" % ctx.PW["root"],
        "四、网络：上联核心交换机两台，出口地址段 %s，默认网关 203.0.113.17。" % ctx.NET["idc_wan"],
        "五、门禁：机房门禁卡 6 张，登记在芃屿科技名下，丢失需书面挂失。",
        "六、遗留问题：B08 机柜第 3 台服务器一块硬盘有坏道告警，栈桥云承诺两周内更换。",
        "移交人：%s（%s）    接收人：卢景行    档案管理：牛佳慧" % (V["contact"], V["mobile"]),
        "移交日期：2019 年 4 月 2 日",
    ]
    art = worddoc.word_doc(paragraphs=paras, title="IDC 机柜托管设备移交清单", author="牛佳慧",
                           company=ctx.ORG["full"], dt=dt(4, 2, 10).replace(year=2019))
    c.add(rel, art, fmt="doc",
          scenario="2019 年 IDC 首批机柜托管时栈桥云移交、行政部档案柜保存至今的 Word 97 清单，2026 年清理"
                   "老虚机时被翻出，root 与 IPMI 口令都还是交付时的值",
          planted=[P("credential", ctx.PW["root"], "第三条", "首批服务器 root 口令"),
                   P("credential", "ADMIN", "第二条", "IPMI 出厂默认口令"), P("account", "ADMIN", "第二条"),
                   P("cidr", "10.81.250.0/24", "第一条"), P("cidr", ctx.NET["idc_wan"], "第四条"),
                   P("organization", V["name"], "移交单位"), P("phone", V["mobile"], "移交人")],
          risks=["plaintext_credential", "default_or_weak_password", "privileged_account_exposure", "password_reuse"],
          features=["doc_properties"])


def _sms_contract_rtf(c, ctx):
    rel = "法务部/短信通道服务合同（羽信通讯2026年度）.rtf"
    V = ctx.VENDOR["羽信通讯"]
    card = ids.bank_card(c.rng(rel), "621226")
    api_key = "yx-sk-7d3f0a9c61e24b58"
    blocks = [
        {"type": "heading", "text": "短信通道服务合同（2026 年度）"},
        {"type": "paragraph", "text": "合同编号：PY-FW-2026-SMS-004    " + MARK},
        {"type": "paragraph", "text": "甲方：%s    乙方：%s" % (ctx.ORG["full"], V["name"])},
        {"type": "heading", "level": 2, "text": "第一条 服务内容"},
        {"type": "paragraph", "text": "乙方为甲方屿集 App 提供登录验证码、交易通知与营销短信的发送通道，验证码短信"
                                      "到达率不低于 98.5%，平均送达时延不超过 6 秒。营销短信须带退订方式，甲方负责"
                                      "取得用户同意。"},
        {"type": "heading", "level": 2, "text": "第二条 接入方式"},
        {"type": "paragraph", "text": "乙方为甲方开通接口账号 pengyu_otp 与 pengyu_mkt，接口地址 https://api.%s/v2/send。"
                                      "合同签订时提供的接口密钥 %s 仅用于联调，正式上线后甲方应在乙方控制台重新生成。"
                                      % (V["domain"], api_key)},
        {"type": "heading", "level": 2, "text": "第三条 价格与结算"},
        {"type": "paragraph", "text": "验证码短信 0.032 元/条，营销短信 0.038 元/条，按月结算。乙方收款账户：%s，"
                                      "开户行临屿市科创支行，账号 %s。" % (V["name"], card)},
        {"type": "heading", "level": 2, "text": "第四条 数据保护"},
        {"type": "paragraph", "text": "乙方仅为发送短信之目的处理甲方提供的手机号，不得留存短信内容超过 30 日，不得将"
                                      "手机号用于任何其他用途；发生数据泄露时须在 2 小时内通知甲方安全部。"},
        {"type": "heading", "level": 2, "text": "第五条 联系方式"},
        {"type": "paragraph", "text": "甲方技术联系人：米可欣 %s；乙方联系人：%s %s。"
                                      % (ctx.person("米可欣")["mobile"], V["contact"], V["mobile"])},
        {"type": "paragraph", "text": "本合同一式两份，双方各执一份，有效期自 2026 年 1 月 1 日至 2026 年 12 月 31 日。"},
    ]
    art = make_rtf(blocks, title="短信通道服务合同", author="隋静怡", company=ctx.ORG["full"], created=dt(1, 4, 11))
    c.add(rel, art, fmt="rtf",
          scenario="法务部合同管理隋静怡 2026 年 1 月从合同系统导出的短信通道合同 RTF，接入条款里写着联调用的"
                   "接口密钥，乙方收款账号也在正文",
          planted=[P("credential", api_key, "第二条", "短信通道联调接口密钥"),
                   P("account", "pengyu_otp", "第二条"), P("url", "https://api.%s/v2/send" % V["domain"], "第二条"),
                   P("bank_card", card, "第三条 乙方收款账号"), P("organization", V["name"], "合同首部"),
                   P("phone", V["mobile"], "第五条"), P("phone", ctx.person("米可欣")["mobile"], "第五条")],
          risks=["plaintext_credential"], features=["doc_properties"])
def _data_grading_odt(c, ctx):
    rel = "数据部/数据分级分类与脱敏规范（征求意见稿）.odt"
    dw = ctx.SYS["dw"]
    blocks = [
        {"type": "heading", "text": "数据分级分类与脱敏规范（征求意见稿）", "level": 1},
        {"type": "paragraph", "text": "起草：数据部 仲博文  审核：温书瑶  " + MARK},
        {"type": "paragraph", "text": "0 目的与适用范围。本规范适用于芃屿网络科技有限公司全部业务系统、数据仓库与"
                                      "分析平台中用户个人信息的分级、访问、脱敏与导出管理；外包客服与第三方 SDK 通过"
                                      "接口获取数据的场景，由法务部会同安全部按本规范第五节执行。"},
        {"type": "heading", "text": "1 分级", "level": 2},
        {"type": "paragraph", "text": "L1 公开数据：商品类目、门店营业时间；L2 内部数据：聚合后的订单量、流量指标；"
                                      "L3 敏感数据：手机号、收货地址、设备标识；L4 高敏数据：身份证号、银行卡号、"
                                      "实名认证照片、精确定位轨迹。"},
        {"type": "paragraph", "text": "分级由数据Owner在元数据平台上维护，新表入库时必须完成分级标注，未标注的表"
                                      "默认按 L3 处理并冻结下游订阅。"},
        {"type": "heading", "text": "2 数仓访问", "level": 2},
        {"type": "paragraph", "text": "分析人员统一使用数据仓库 %s 的分析账号 %s，只能访问 dws 与 ads 层；L3、L4 字段"
                                      "在 dwd 层以下，需单独申请。" % (dw["host"], dw["admin"]),
         "comment": {"text": "分析账号口令现在是 %s，十几个人共用，这一段落地前要先拆账号。" % dw["pw"],
                     "author": "易欣妍"}},
        {"type": "paragraph", "text": "ClickHouse 与 Hive 的账号按“一人一账号、按库授权”拆分，共用的 dw_analyst 账号"
                                      "在账号拆分完成后回收；ClickHistory 集群上遗留的 default 空口令账号由数据部"
                                      "在 10 月内回收（见台账 0319 号漏洞整改）。"},
        {"type": "heading", "text": "3 脱敏规则", "level": 2},
        {"type": "table", "rows": [["字段", "级别", "脱敏方式"],
                                   ["手机号", "L3", "保留前三后四"], ["身份证号", "L4", "保留前六后四"],
                                   ["银行卡号", "L4", "只保留后四位"], ["收货地址", "L3", "保留到区县"],
                                   ["收货人姓名", "L3", "保留姓，名以“**”代替"], ["设备标识（IDFA/OAID/MAC）", "L3", "整体哈希"]]},
        {"type": "paragraph", "text": "（内部备注：8 月公开桶事件里泄露的两份导出（new_users_0810.csv 与 "
                                      "user_profile_20260812.csv），就是数据部临时导出没走脱敏——经堡垒机会话用 uc_app "
                                      "从 ucenter-db02 导出后直接上传对象存储，绕过了本节全部要求；本规范定稿前导出"
                                      "通道已按第 4 节收紧。）", "hidden": True},
        {"type": "heading", "text": "4 导出审批", "level": 2},
        {"type": "paragraph", "text": "L3 以上数据导出须经数据部负责人与安全部双人审批，导出文件只能经内部文件交换"
                                      "平台流转，保留期限 7 天，到期自动删除；禁止将导出文件写入对象存储、公共网盘或"
                                      "通过即时通讯工具传输。"},
        {"type": "paragraph", "text": "导出审批记录（含导出人、字段清单、行数、用途）在元数据平台留存 3 年，作为监管"
                                      "报送与审计的依据。"},
        {"type": "heading", "text": "5 第三方共享与外包", "level": 2},
        {"type": "paragraph", "text": "向第三方提供 L3、L4 数据前，须完成个人信息保护影响评估（PIA）并签署数据处理"
                                      "协议；外包客服仅可通过工单系统按单条查看用户信息，不得批量导出。"},
        {"type": "heading", "text": "6 员工终端与违规处理", "level": 2},
        {"type": "paragraph", "text": "员工终端上的用户数据副本（本地导出、缓存、截图）由安全部终端基线每月扫描一次，"
                                      "发现未脱敏副本当场通知删除并记入违规台账；两次违规的收回生产数据访问资格。"},
        {"type": "heading", "text": "7 附则", "level": 2},
        {"type": "paragraph", "text": "本规范由数据部解释，自发布之日起试行三个月；征求意见截止 9 月 30 日，意见反馈"
                                      "至 wen.shuyao@" + ctx.D + "。"},
    ]
    art = make_odt(blocks, title="数据分级分类与脱敏规范", author="仲博文", created=dt(9, 8, 14),
                   header=ctx.ORG["full"] + " 数据部", footer=MARK, user_defined={"文档编号": "PY-DATA-STD-007"})
    c.add(rel, art, fmt="odt",
          scenario="数仓工程师仲博文 9 月用 LibreOffice 起草的数据分级与脱敏规范，数据安全专员易欣妍在数仓访问"
                   "一节批注里写出了共用分析账号的口令，隐藏备注记录了公开桶事件两份泄露导出的真实路径",
          planted=[P("credential", dw["pw"], "第 2 节批注（易欣妍）", "数仓共用分析账号口令"),
                   P("account", dw["admin"], "第 2 节"), P("host", dw["host"], "第 2 节"),
                   P("account", "uc_app", "隐藏段落"), P("host", "ucenter-db02", "隐藏段落"),
                   P("email", "wen.shuyao@" + ctx.D, "第 7 节"), P("person", "易欣妍", "批注作者"),
                   P("business_system", dw["name"], "第 2 节")],
          risks=["plaintext_credential", "sensitive_hidden_content", "password_reuse", "privileged_account_exposure"],
          features=["comment", "hidden_text", "doc_properties"])


def _phishing_odp(c, ctx):
    rel = "安全部/安全意识培训-钓鱼邮件与社工.odp"
    slides = [
        {"title": "钓鱼邮件与社会工程学", "body": ["安全部 · 2026 年第四季度全员培训", MARK]},
        {"title": "最近的真实案例", "body": ["冒充“IT 桌面支持”要求重置 SSO 口令", "冒充汇岚支付发送“结算单”宏文档",
                                     "冒充 HR 发送“年终奖调整”链接"]},
        {"title": "识别要点", "body": ["看发件域名，公司邮箱只有 @%s" % ctx.D, "要求输入口令的链接一律先问安全部",
                                   "宏文档、压缩包附件先不要打开"],
         "notes": "现场有人问访客 Wi-Fi：PY-Guest 本周口令是 Guest1124，前台每周一更换。"},
        {"title": "社工电话", "body": ["自称客服外包主管索要后台账号", "自称快递员询问高管行程"]},
        {"title": "演练结果（内部）", "body": ["9 月钓鱼演练点击率 11.6%，客服部最高", "提交口令的 23 人已强制改密"],
         "hidden": True},
        {"title": "报告渠道", "body": ["安全部邮箱 security@%s" % ctx.D, "安全运营 佟一帆 " + ctx.person("佟一帆")["mobile"]]},
    ]
    art = make_odp(slides, title="安全意识培训-钓鱼邮件与社工", author="佟一帆", created=dt(10, 22, 15))
    c.add(rel, art, fmt="odp",
          scenario="安全运营工程师佟一帆 10 月为第四季度全员安全意识培训做的 ODP 课件，备注记了访客 Wi-Fi 口令，"
                   "一页演练结果设为隐藏",
          planted=[P("credential", "Guest1124", "第 3 页演讲者备注", "访客 Wi-Fi PY-Guest 本周口令"),
                   P("email", "security@" + ctx.D, "第 6 页"), P("phone", ctx.person("佟一帆")["mobile"], "第 6 页"),
                   P("person", "佟一帆", "第 6 页")],
          risks=["plaintext_credential", "default_or_weak_password"], features=["speaker_notes", "hidden_slide", "doc_properties"])


def _pipl_notice_ofd(c, ctx):
    rel = "行政部/关于开展个人信息保护合规自查的通知.ofd"
    team = [ctx.person(n) for n in ("郜敏", "易欣妍", "仲博文")]
    paras = [
        "芃屿网络科技有限公司文件",
        "芃屿发〔2026〕21 号",
        "关于开展个人信息保护合规自查的通知",
        "各部门：",
        "为落实个人信息保护要求，汲取 8 月对象存储公开桶事件的教训，公司决定于 2026 年 9 月开展个人信息保护合规自查。",
        "一、自查范围：各业务系统收集、存储、使用、导出、对外提供用户个人信息的全部环节，含外包客服与第三方 SDK。",
        "二、自查重点：最小必要原则、导出审批、脱敏、第三方共享协议、员工终端上的用户数据副本。",
        "三、材料报送：各部门于 9 月 25 日前将自查表发送至法务部邮箱 legal@%s，联系人柏文清，电话 %s。"
        % (ctx.D, ctx.person("柏文清")["ext"]),
        "四、法务部会同安全部、数据部组成检查组进行抽查：" +
        "；".join("%s（%s，%s）" % (p["name"], p["title"], p["mobile"]) for p in team) + "。",
        "芃屿网络科技有限公司",
        "2026 年 9 月 1 日",
        MARK,
    ]
    art = make_ofd(paragraphs=paras, title="关于开展个人信息保护合规自查的通知", author="行政部",
                   custom_data={"文号": "芃屿发〔2026〕21 号", "密级": "内部"}, created=dt(9, 1, 9))
    c.add(rel, art, fmt="ofd",
          scenario="行政部 9 月 1 日以公司文件形式下发、各部门从 OA 公文模块下载的 OFD 版个人信息保护合规自查通知",
          planted=[P("email", "legal@" + ctx.D, "第三条"), P("organization", ctx.ORG["full"], "落款"),
                   P("person", "柏文清", "第三条"), P("phone", ctx.person("柏文清")["ext"], "第三条")] +
                  [P("phone", p["mobile"], "第四条检查组") for p in team] +
                  [P("person", p["name"], "第四条检查组") for p in team],
          risks=[], features=["doc_properties"])
