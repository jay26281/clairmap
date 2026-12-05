"""日志：HIS 应用日志、信息科值班日志、HL7 MLLP 网关日志、DICOM 网关日志、防火墙 SSL VPN 日志。

每份日志由"背景流量（随机抽样的业务消息）"加"当天真实发生的事件（按时间点写死）"合并后按时间排序，
时间线连贯、事件可追溯：故障前有告警，故障后有恢复与善后记录。
"""
from __future__ import annotations

import datetime as dt

from fmtkit import textfmt as T

from . import common as CM
from . import profile as PF
from .common import P, Ctx, gen, opens
from .plan import BY_KEY

person = PF.person


def _times(rng, t0, t1, n):
    span = int((t1 - t0).total_seconds() * 1000)
    ms = sorted(rng.randrange(0, span) for _ in range(n))
    return [t0 + dt.timedelta(milliseconds=m) for m in ms]


def _sorted(recs):
    recs.sort(key=lambda r: r[0])
    return recs


# ----------------------------------------------------------------------------------------------------------------
@gen("L1")
def l1(c: Ctx):
    rng = c.rng("L1")
    his = PF.SYSTEMS["his"]
    day = dt.datetime(2024, 10, 15)
    # 出诊关系与 common.CLINICS / 门诊挂号明细一致：科室与医师成组抽样
    _dept_code = {"心血管内科门诊": "0201", "消化内科门诊": "0305", "呼吸与危重症医学科门诊": "0311", "内分泌科门诊": "0412",
                  "神经内科门诊": "0418", "普外科门诊": "0518", "骨科门诊": "0526", "泌尿外科门诊": "0534",
                  "妇科门诊": "0721", "眼科门诊": "0802", "耳鼻咽喉科门诊": "0808", "皮肤科门诊": "0814", "发热门诊": "0901"}
    clinics = [("%s %s" % (_dept_code[c], c), doc, w) for c, doc, w in CM.CLINICS]
    _wsum = sum(w for _, _, w in clinics)

    def pick_clinic():
        x = rng.randrange(_wsum)
        for dept, doc, w in clinics:
            x -= w
            if x < 0:
                return dept, doc
        return clinics[0][0], clinics[0][1]

    nurse_ips = {w.account: w.ips[0] for w in PF.WARDS if w.active}
    regs = [0]

    def reg(t):
        regs[0] += 1
        dept, doc = pick_clinic()
        return (t, "INFO", "http-nio-8080-exec-%d" % rng.randint(3, 40), "c.l.his.reg.RegisterService",
                "挂号成功 regNo=GH2410150%05d dept=%s doctor=%s fee=%.2f pay=%s" % (
                    4200 + regs[0] * 3, dept, doc, rng.choice([12.0, 25.0, 40.0, 60.0]),
                    rng.choice(["医保", "医保", "微信", "自费"])))

    def charge(t):
        return (t, "INFO", "http-nio-8080-exec-%d" % rng.randint(3, 40), "c.l.his.charge.ChargeService",
                "门诊收费完成 invoiceNo=FP2410%07d amount=%.2f items=%d cashier=%s" % (
                    rng.randint(1000000, 1900000), rng.uniform(18, 1260), rng.randint(1, 9), rng.choice(["yangtao", "feng_x", "qianf", "yin_lh"])))

    def order(t):
        w = rng.choice([x for x in PF.WARDS if x.active])
        return (t, "INFO", "scheduling-%d" % rng.randint(1, 4), "c.l.his.order.OrderSyncJob",
                "医嘱同步护士站 ward=%s count=%d elapsed=%dms" % (w.name, rng.randint(2, 38), rng.randint(40, 380)))

    def lis(t):
        return (t, "INFO", "mq-consumer-%d" % rng.randint(1, 6), "c.l.his.lis.LisResultCallback",
                "检验结果回传 sampleNo=L241015%04d items=%d status=%s" % (rng.randint(1, 2400), rng.randint(3, 22), rng.choice(["F", "F", "F", "P"])))

    def esb(t):
        return (t, "DEBUG", "hl7-sender-%d" % rng.randint(1, 8), "c.l.his.esb.Hl7Sender",
                "ORM^O01 已发送 msgId=MSG10150%04d ack=AA cost=%dms" % (rng.randint(1, 3999), rng.randint(8, 160)))

    def yb(t):
        return (t, "INFO", "http-nio-8080-exec-%d" % rng.randint(3, 40), "c.l.his.yb.YbClient",
                "门诊预结算 code=0 统筹=%.2f 个账=%.2f 自费=%.2f rt=%dms" % (rng.uniform(0, 420), rng.uniform(0, 90), rng.uniform(0, 160), rng.randint(60, 900)))

    def slow(t):
        return (t, "WARN", "http-nio-8080-exec-%d" % rng.randint(3, 40), "c.l.his.dao.SqlTimer",
                "慢 SQL %dms：select * from v_patient_bed where ward_code=:1 order by bed_no" % rng.randint(1800, 5200))

    def login(t):
        acc = rng.choice(sorted(nurse_ips))
        return (t, "INFO", "http-nio-8080-exec-%d" % rng.randint(3, 40), "c.l.his.auth.SessionFilter",
                "护士工作站登录成功 user=%s ip=%s method=shared" % (acc, nurse_ips[acc]))

    makers = [reg] * 5 + [charge] * 4 + [order] * 3 + [lis] * 3 + [esb] * 3 + [yb] * 2 + [slow] + [login] * 2
    recs = []
    for t in _times(rng, day.replace(hour=7, minute=30), day.replace(hour=11, minute=40), 215):
        recs.append(rng.choice(makers)(t))
    # 启动与定时任务
    recs += [
        (day.replace(hour=7, minute=30, second=2, microsecond=118000), "INFO", "main", "c.l.his.HisApplication",
         "Starting HisApplication v6.8.3 on his-app01 with PID 4127 (/opt/his/his-interface.jar)"),
        (day.replace(hour=7, minute=30, second=9, microsecond=402000), "INFO", "main", "c.l.his.config.DataSourceConfig",
         "HikariPool-1 - Start completed. url=jdbc:oracle:thin:@//%s:%d/%s maxPool=60" % (his.db_ip, his.db_port, his.db_name)),
        (day.replace(hour=8, minute=0, second=0, microsecond=3000), "INFO", "scheduling-1", "c.l.his.job.SourceReleaseJob",
         "号源释放完成 doctors=96 slots=3480"),
    ]
    # 09:12 数据库节点 1 故障，切换到节点 2
    f = day.replace(hour=9, minute=12, second=6)
    ex = ("java.sql.SQLRecoverableException: Closed Connection\n\tat oracle.jdbc.driver.T4CPreparedStatement.executeForRows(T4CPreparedStatement.java:1121)\n"
          "\tat com.zaxxer.hikari.pool.ProxyPreparedStatement.execute(ProxyPreparedStatement.java:44)\n"
          "\tat cn.llch.his.dao.PatientDao.queryByCardNo(PatientDao.java:187)")
    recs += [
        (f + dt.timedelta(milliseconds=210), "ERROR", "http-nio-8080-exec-17", "c.l.his.dao.PatientDao", "查询患者失败 cardNo=****8821：" + ex),
        (f + dt.timedelta(milliseconds=640), "WARN", "HikariPool-1 housekeeper", "com.zaxxer.hikari.pool.PoolBase",
         "HikariPool-1 - Failed to validate connection oracle.jdbc.driver.T4CConnection@6f1c2a (ORA-03113: end-of-file on communication channel). Possibly consider using a shorter maxLifetime value."),
        (f + dt.timedelta(seconds=2, milliseconds=15), "ERROR", "http-nio-8080-exec-9", "c.l.his.reg.RegisterService",
         "挂号失败 HikariPool-1 - Connection is not available, request timed out after 30000ms."),
        (f + dt.timedelta(seconds=3, milliseconds=402), "WARN", "db-health-check", "c.l.his.config.DataSourceHealth",
         "his-rac1(10.121.20.11) 心跳失败 3 次，SCAN 监听尝试切换到 his-rac2(10.121.20.12)"),
        (f + dt.timedelta(seconds=4, milliseconds=51), "DEBUG", "db-health-check", "c.l.his.config.DataSourceHealth",
         "重建数据源 url=jdbc:oracle:thin:@//%s:%d/%s user=%s password=%s" % (his.db_ip, his.db_port, his.db_name, his.db_user, his.db_pw)),
        (f + dt.timedelta(seconds=9, milliseconds=777), "ERROR", "http-nio-8080-exec-22", "c.l.his.charge.ChargeService",
         "门诊收费异常 invoiceNo=FP24101532117：ORA-25408: can not safely replay call"),
        (f + dt.timedelta(seconds=31, milliseconds=300), "INFO", "db-health-check", "c.l.his.config.DataSourceHealth",
         "已切换到 his-rac2，HikariPool-1 重建完成 total=60 active=3 idle=57"),
        (f + dt.timedelta(seconds=33, milliseconds=900), "WARN", "http-nio-8080-exec-4", "c.l.his.reg.RegisterService",
         "挂号流水 GH241015004461 事务回滚后重试成功（重试 1 次）"),
        (f + dt.timedelta(minutes=2, seconds=11), "INFO", "scheduling-2", "c.l.his.job.OpenSessionCleaner",
         "清理故障期间未提交的会话 sessions=14 locked_orders=0"),
        (f + dt.timedelta(minutes=6, seconds=48), "WARN", "http-nio-8080-exec-31", "c.l.his.auth.SessionFilter",
         "护士工作站登录失败 user=hsz_zy05 ip=10.121.65.11 reason=session_replay_timeout，已自动重试"),
        (day.replace(hour=10, minute=48, second=17, microsecond=520000), "INFO", "main", "c.l.his.ops.AdminEndpoint",
         "管理端点 /ops/pool 被访问 from=10.121.1.20 user=ops_hejf"),
        (day.replace(hour=10, minute=51, second=3, microsecond=204000), "WARN", "http-nio-8080-exec-14", "c.l.his.dao.SqlTimer",
         "慢 SQL 7410ms：select * from v_patient_bed where ward_code=:1 order by bed_no（故障后执行计划被重置，已提交 DBA 收集统计信息）"),
    ]
    recs2 = [dict(dt=r[0], level=r[1], source=r[2], logger=r[3], message=r[4]) for r in _sorted(recs)]
    art = T.write_log(recs2, fmt="{ts} {level:<5} [{source}] {logger} - {message}")
    c.add("L1", art, [
        P("credential", his.db_pw, "09:12 数据源重建 DEBUG 行 password=", "A 组：HIS 应用库口令"),
        P("account", his.db_user, "09:12 DEBUG 行 user="),
        P("connection_string", "jdbc:oracle:thin:@//%s:%d/%s" % (his.db_ip, his.db_port, his.db_name), "启动日志与重建数据源行"),
        P("account", "hsz_zy05", "09:18 登录失败记录（护士站共享账号）"),
        P("ip", "10.121.20.11", "09:12 心跳失败告警"),
        P("ip", "10.121.65.11", "09:18 登录失败记录"),
        P("host", "his-app01", "启动日志"),
    ])


# ----------------------------------------------------------------------------------------------------------------
@gen("L2")
def l2(c: Ctx):
    rng = c.rng("L2")
    people = {"林浩": "H11346", "何俊峰": "H11052", "唐雪": "H11419", "陈思琪": "H11208", "韩鹏": "H11702", "罗文": "H11890"}
    ent = []
    d0 = dt.datetime(2024, 10, 14)

    def E(day, hm, kind, who, msg):
        h, m = [int(x) for x in hm.split(":")]
        ent.append((d0 + dt.timedelta(days=day, hours=h, minutes=m), kind, who, msg))

    # 每日固定动作
    for day in range(7):
        who = ["林浩", "何俊峰", "唐雪", "陈思琪", "韩鹏", "林浩", "罗文"][day]
        E(day, "08:30", "交班", who, "早班接班，核对夜班遗留事项；机房温湿度 %.1f℃ / %d%%，UPS 负载 %d%%，空调运行正常" % (
            22.0 + rng.random() * 2.5, rng.randint(42, 55), rng.randint(46, 61)))
        E(day, "09:05", "巡检", who, "核心业务巡检：HIS 应用 2 节点、RAC 双节点、EMR、LIS、PACS 存储、集成平台通道状态均正常，监控告警 %d 条（均为低级别）" % rng.randint(2, 9))
        E(day, "13:30", "巡检", who, "下午巡检：备份任务（RMAN 全备 / 归档、LIS 库、EMR 库）昨夜均成功，备份目录占用 %d%%" % rng.randint(58, 71))
        E(day, "16:45", "备注", who, "收到各科室报修 %d 单，已处理 %d 单，其余转桌面运维韩鹏跟进" % (rng.randint(6, 14), rng.randint(4, 6)))
        E(day, "20:30", "交班", who, "夜班交接：当日遗留 %d 项（见工单系统），夜间如有医保接口或 PACS 存储告警直接联系值班手机" % rng.randint(0, 3))
        E(day, "23:50", "巡检", who, "夜间巡检：HIS 夜间批处理（日结、床位统计）开始，批处理耗时 %d 分钟，结果正常" % rng.randint(21, 38) if day != 5 else "夜间巡检：当晚 22:00 起 HIS 停机升级，批处理推迟到恢复后执行")
    # 周一
    E(0, "10:20", "工单", "韩鹏", "门诊三楼 12 号诊室打印机无法打印处方，更换网线后恢复；@TICKET")
    E(0, "14:10", "电话", "林浩", "医保办潘晓来电：下周二夜间要把医保前置机迁到新虚拟机，需要信息科协调网络与医保专网路由，已记录，等云衡医疗方磊的方案")
    E(0, "15:40", "变更", "陈思琪", "核心交换机 LLCH-CORE-SW01 的 SNMP 采集改用只读团体字，监控平台已同步；旧团体字 llch_rw_2019 暂未回收，列入本周待办")
    # 周二：医保前置迁移
    E(1, "09:30", "变更", "林浩", "10-15 变更申请（医保前置机迁移）通过 OA 审批，窗口 22:30-02:00，云衡医疗方磊远程配合，潘晓现场")
    E(1, "10:15", "告警", "唐雪", "09:12 HIS 数据库节点 1 出现 ORA-03113，应用连接已自动切换到节点 2，约 30 秒后恢复；节点 1 自身运行正常，怀疑心跳网卡抖动，已通知运维外包商检查")
    E(1, "22:35", "变更", "何俊峰", "医保前置机迁移开始：新前置机 10.121.30.21 上线验证，旧机 10.121.30.11 暂停对外")
    E(1, "23:40", "告警", "何俊峰", "迁移期间医保接口返回 -1001（证书校验失败），原因：新机时间比医保平台快 7 分钟；校时后恢复")
    E(2, "00:25", "变更", "何俊峰", "医保前置机迁移完成，门诊预结算与住院结算接口回归通过；旧机保留 7 天；路由器 LLCH-RT-YB01 配置已保存")
    # 周三
    E(2, "09:50", "工单", "唐雪", "按等保整改项 F-02 重置统计室 HIS 只读账号 his_stat 口令完成，补丁 patch_20241016 审核通过，权限收敛为统计视图只读")
    E(2, "11:05", "备注", "林浩", "提醒：值班笔记本上的 MobaXterm 已启用主密码，主密码为 Moba@Llch2024，换班时核对笔记本能否正常打开会话列表，禁止私自修改")
    E(2, "14:20", "告警", "韩鹏", "住院部三病区护士站终端报“域信任关系失败”，重新加域后恢复")
    E(2, "17:30", "电话", "罗文", "放射科刘洋反映急诊 CT 影像上传到 PACS 延迟约 2 分钟，已排查网络正常，PACS 存储写入变慢，列入明日跟踪")
    # 周四：PACS 存储
    E(3, "08:40", "告警", "陈思琪", "监控大屏显示 PACS 存储阵列使用率 91%，超过 90% 严重阈值；影像网关已停止接收超大序列（>1GB）并告警")
    E(3, "09:10", "电话", "罗文", "联系翊影科技戴文斌，对方答复可在本周内远程完成存储扩容，扩容前需先备份网关配置")
    E(3, "10:30", "变更", "罗文", "已备份 PACS 网关配置（压缩包 PACS网关配置备份_20241017.7z）到运维共享，等待扩容窗口")
    E(3, "15:55", "工单", "韩鹏", "放射科阅片工作站登录脚本映射 PACS 共享失败，核实为口令过期，已协调重置并记录；@TICKET")
    E(3, "21:20", "告警", "陈思琪", "夜间存储阵列使用率回落到 76%（翊影工程师远程清理历史缓存并启用了第二块存储扩展盘）")
    # 周五：割接备份
    E(4, "09:00", "变更", "陈思琪", "核心交换机割接前配置备份：LLCH-CORE-SW01、SW02 running-config 已导出并压缩，备份文件存运维共享")
    E(4, "11:20", "电话", "周建华", "科长通知：等保测评整改方案报院长办公会，周日前补全弱口令整改清单，沈立牵头")
    E(4, "13:45", "告警", "韩鹏", "防火墙告警：SSL VPN 夜间出现大量失败登录（来源多个外部地址），已封禁来源并记录，详见防火墙 VPN 日志")
    E(4, "16:10", "工单", "林浩", "云衡医疗申请第二天夜间 HIS 补丁升级的远程维护账号，沈立确认继续使用 yh_maint，限定 10-19 22:00 - 10-20 02:00；@TICKET")
    # 周六：HIS 升级
    E(5, "18:00", "变更", "林浩", "HIS 停机升级前确认：纸质应急表单已发放，急诊科、手术部、检验科、放射科已知晓；云衡医疗工程师 21:30 到场")
    E(5, "22:00", "变更", "林浩", "HIS 停机升级开始，门诊挂号收费进入应急流程")
    E(5, "23:30", "备注", "何俊峰", "补丁第一阶段完成，数据库对象编译无错误，医保接口联调待恢复后再做")
    E(6, "01:50", "变更", "何俊峰", "HIS 恢复上线，抽测挂号、收费、住院登记、医保预结算通过；02:05 通知各科室恢复正常流程")
    E(6, "07:30", "交班", "罗文", "收到夜班交接：HIS 已恢复，早班需关注收费处补录与医保对账差异；PACS 存储维持 76% 以下")
    E(6, "10:40", "告警", "罗文", "收费处反映 3 笔夜间应急流程补录的医保结算对账不平，已记录结算流水号，转医保办潘晓处理")
    # ---- 日常工单、电话、告警与例行巡检（按星期抽样，内容各不相同）
    sysn = ["HIS", "EMR", "LIS", "PACS", "移动护理", "手麻系统", "HRP", "体检系统", "排队叫号", "OA"]
    locs = ["门诊一楼挂号大厅", "门诊二楼 5 号诊室", "急诊抢救室", "住院部三病区护士站", "住院部七病区医生办公室", "检验科采血窗口",
            "放射科阅片室", "药剂科门诊药房", "药剂科静配中心", "财务科收费处", "体检中心前台", "手术部 4 号间", "病案室", "行政楼 3 楼医务科"]
    devs = ["条码打印机", "腕带打印机", "发卡器", "身份证读卡器", "叫号屏", "阅片显示器", "移动护理 PDA", "心电图机联网模块", "输液泵联网网关", "自助机"]
    ticket_t = [
        lambda: "%s终端无法登录 %s，%s恢复" % (rng.choice(locs), rng.choice(sysn),
                                          rng.choice(["检查为网线接口松动，重新压线后", "发现本地连接被禁用，启用后", "核对为终端配置文件损坏，重置网络配置后"])),
        lambda: "%s的%s打印内容错位，%s后正常" % (rng.choice(locs), rng.choice(devs[:4]),
                                             rng.choice(["重装驱动并校准", "清空打印队列并重启打印服务", "更换数据线并校准"])),
        lambda: "%s申请开通 %s 账号，审核通过后按岗位模板创建，权限：%s" % (rng.choice(["心血管内科", "骨科", "药剂科", "检验科", "护理部"]), rng.choice(sysn[:6]), rng.choice(["医生站", "护士站", "只读查询", "科室质控员"])),
        lambda: "%s反映 %s 操作卡顿，%s" % (rng.choice(locs), rng.choice(sysn),
                                        rng.choice(["抓包看延迟在接入交换机上行口，调整端口速率协商后恢复", "任务管理器看内存占用 96%，清理浏览器插件并重启后恢复", "数据库会话堆积，通知 DBA 杀掉僵尸会话后恢复"])),
        lambda: "%s反映 %s 列表打开缓慢，%s" % (rng.choice(locs), rng.choice(sysn),
                                           rng.choice(["排查为终端 DNS 指向了外部地址，改回内网 DNS 后恢复", "发现终端代理设置残留，关闭代理后恢复", "定位为临时目录被日志占满，清理后恢复"])),
        lambda: "%s反映 %s 登录后频繁掉线，%s" % (rng.choice(locs), rng.choice(sysn),
                                             rng.choice(["查看终端网卡工作在 10M 半双工，固定为百兆全双工后正常", "更换网口并重新制作水晶头后正常", "更新网卡驱动并关闭网卡节能选项后正常"])),
        lambda: "更换%s的显示器与主机，资产编号 ZC-%d，旧设备送设备科报废流程" % (rng.choice(locs), rng.randint(20180000, 20231999)),
        lambda: "%s的%s无法联网，核对 VLAN 与 IP 冲突后改为固定地址 10.121.%d.%d" % (rng.choice(locs), rng.choice(devs), rng.choice([60, 61, 64, 80, 90]), rng.randint(20, 220)),
        lambda: "病历质控员反映 EMR 签名插件弹窗异常，%s" % rng.choice(["清理浏览器控件缓存并重新注册后恢复", "换用院内门户浏览器并加入兼容站点后恢复"]),
        lambda: "新入职护士 %d 人领取工号，已加入域并开通移动护理权限，培训记录交护理部" % rng.randint(2, 7),
        lambda: "%s电脑中毒告警，已断网查杀，确认为办公软件宏脚本，未扩散；用户已提醒不要打开来源不明的附件" % rng.choice(locs),
        lambda: "科室来电索取%s的操作手册，已把最新版从内网门户链接发送" % rng.choice(sysn),
    ]
    call_t = [
        lambda: "%s来电：%s 页面打不开，请求远程协助，已处理，原因为%s" % (rng.choice(["药剂科冯磊", "检验科曾敏", "放射科黄俊", "财务科杨涛", "体检中心龚秀"]), rng.choice(sysn),
                                                                     rng.choice(["浏览器兼容模式被改", "终端缓存过期导致跳转失败", "门户会话超时设置过短"])),
        lambda: "护理部范秀英来电：%s 护士站交接班时报表无法导出，已协助导出并建议分批导出" % rng.choice(["十病区", "四病区", "七病区", "二病区"]),
        lambda: "医务科赵晓东来电：需要导出 %d 月出院病历质控清单，已转病案统计室，按审批单处理" % rng.choice([7, 8, 9]),
        lambda: "急诊科卢建文来电：抢救室监护仪联网数据未同步，协调设备科毛伟现场检查，是%s" % rng.choice(["网口模块供电问题", "网口氧化导致接触不良", "模块固件假死，重启后恢复"]),
        lambda: "麻醉科谭晓雪来电：手麻系统术中记录自动保存间隔过长，已联系云衡医疗调整为 %s" % rng.choice(["1 分钟", "30 秒"]),
        lambda: "院办夏怡来电：下周视频会议需要提前测试会议室终端，已约周三 %02d:00 测试" % rng.choice([10, 14, 15, 16]),
        lambda: "保卫科侯刚来电：视频监控平台有 %d 路摄像头离线，已排查为 POE 交换机重启，恢复在线" % rng.randint(2, 9),
        lambda: "体检中心薛晨阳来电：团检报告批量打印队列堵塞，%s，已记录以便在周报中说明" % rng.choice(["重启打印服务后恢复", "清理积压任务并扩容打印队列后恢复", "把大报告改为分卷导出后恢复"]),
    ]
    alarm_t = [
        lambda: "监控告警：%s CPU 持续 %d%% 超过 10 分钟，定位为统计报表任务，限制并发后下降" % (rng.choice(["his-app02", "emr-web01", "lis-app01", "esb-core01"]), rng.randint(82, 96)),
        lambda: "磁盘告警：%s 的 %s 分区使用率 %d%%，已清理 %d 天前的日志和临时导出文件" % (rng.choice(["his-app01", "esb-core01", "bastion", "monitor"]), rng.choice(["/var", "/data", "D:"]), rng.randint(83, 90), rng.choice([30, 60, 90])),
        lambda: "证书提醒：内网门户证书还有 %d 天到期，已提交安全专员许婷走续期流程" % rng.choice([21, 28, 35]),
        lambda: "备份告警：LIS 库备份任务昨夜超时失败，上午手工重跑成功，耗时 %d 分钟" % rng.randint(42, 77),
        lambda: "短信平台发送延迟 %d 秒，联系运营商客户经理确认通道拥塞，已恢复" % rng.randint(30, 160),
        lambda: "网络告警：%s 接入交换机上联口 CRC 错误增多，更换光模块后恢复" % rng.choice(["门诊楼 2 层", "急诊楼", "住院部 B 区 5 层", "医技楼 1 层"]),
        lambda: "监控大屏显示医保前置通道响应时间升高到 %d ms，对端清算时段，属正常波动" % rng.randint(900, 1600),
    ]
    routine = [("10:00", "巡检", "上午 10 点健康检查：门诊并发 %d，HIS 连接池使用 %d/60，集成平台队列堆积 %d 条"),
               ("12:10", "巡检", "午间检查：RAC 两节点会话 %d，归档日志使用 %d%%，PACS 当日新增影像 %d GB"),
               ("15:00", "巡检", "下午 3 点检查：门诊挂号 %d 人次，住院在院 %d 人，危急值接收超时 0 条"),
               ("18:00", "巡检", "傍晚检查：核心交换机端口错误 %d 个，VPN 在线 %d 人，邮件队列 %d 封")]
    for day in range(7):
        who_pool = ["林浩", "何俊峰", "唐雪", "陈思琪", "韩鹏", "罗文"]
        order = list(range(len(ticket_t)))
        rng.shuffle(order)
        for k in range(7):
            E(day, "%02d:%02d" % (rng.randint(8, 19), rng.randint(0, 59)), "工单", rng.choice(who_pool), ticket_t[order[k]]() + "；@TICKET")
        for _ in range(5):
            E(day, "%02d:%02d" % (rng.randint(8, 20), rng.randint(0, 59)), "电话", rng.choice(who_pool), rng.choice(call_t)())
        for _ in range(4):
            E(day, "%02d:%02d" % (rng.randint(0, 22), rng.randint(0, 59)), "告警", rng.choice(who_pool), rng.choice(alarm_t)())
        for hm, kind, tpl in routine:
            vals = tuple(rng.randint(a, b) for a, b in ((120, 460), (22, 52), (0, 14))) if "10:00" == hm else (
                (rng.randint(40, 190), rng.randint(60, 78), rng.randint(12, 60)) if hm == "12:10" else (
                    (rng.randint(900, 1700), rng.randint(1380, 1660), 0) if hm == "15:00" else (rng.randint(0, 4), rng.randint(6, 24), rng.randint(0, 9))))
            if hm == "15:00":
                tpl = "下午 3 点检查：门诊挂号 %d 人次，住院在院 %d 人，危急值接收超时 0 条"
                msg = tpl % vals[:2]
            else:
                msg = tpl % vals
            E(day, hm, kind, rng.choice(who_pool), msg)
    # 工单号按当日时间顺序唯一分配（IT-24MMDD-NNN），避免一号两用
    ent.sort(key=lambda x: x[0])
    day_seq = {}
    out_ent = []
    for (t, kind, who, msg) in ent:
        if kind == "工单" and msg.endswith("；@TICKET"):
            seq = day_seq.get(t.date(), 0) + 1
            day_seq[t.date()] = seq
            msg = msg[:msg.rindex("；@TICKET")] + "；工单 IT-24%02d%02d-%03d 关闭" % (t.month, t.day, seq)
        out_ent.append((t, kind, who, msg))
    recs = [dict(dt=t, level=k, source=w, message=m) for (t, k, w, m) in out_ent]
    art = T.write_log(recs, fmt="{ts} [{level}] {source} ｜ {message}", ts_format="%Y-%m-%d %H:%M", millis=False)
    moba = BY_KEY["SS3"].path
    c.add("L2", art, [
        P("credential", PF.PW_MOBA, "2024-10-16 11:05 备注", "MobaXterm 主密码，会话口令由其加密保存；%s" % opens(moba)),
        P("credential", PF.SNMP_RW, "2024-10-14 15:40 变更记录（旧读写团体字）"),
        P("account", "yh_maint", "2024-10-18 16:10 工单（厂商远程维护账号）"),
        P("ip", "10.121.30.21", "2024-10-15 22:35 变更（新医保前置机）"),
        P("ip", "10.121.30.11", "2024-10-15 22:35 变更（旧医保前置机）"),
        P("person", "林浩", "值班记录人"),
        P("person", "罗文", "值班记录人"),
        P("department", "医保办", "2024-10-14 14:10 电话记录"),
        P("host", "LLCH-CORE-SW01", "2024-10-14 与 2024-10-18 记录"),
    ])


# ----------------------------------------------------------------------------------------------------------------
@gen("L3")
def l3(c: Ctx):
    rng = c.rng("L3")
    day = dt.date(2024, 10, 16)
    esb = PF.SYSTEMS["esb"]
    adm = PF.pick(lambda p: p.admit == day, 14)
    dis = PF.pick(lambda p: p.discharge == day, 12)
    inh = PF.pick(lambda p: p.admit < day < p.discharge, 20)
    recs = []
    n = [0]

    def seg_pid(p):
        return "PID|1||%s^^^LLCH^PI||%s||%s|%s|||%s||%s^PRN^PH||||||%s" % (
            p.inpatient_no, p.name, p.birth.strftime("%Y%m%d"), "M" if p.sex == "男" else "F", p.address, p.mobile, p.id_card)

    def msg(t, ch, src, mtype, p, extra=()):
        n[0] += 1
        mid = "MSG1016%04d" % n[0]
        base_type = mtype.split("^")[0]
        ch_name = "ch-%s-%s-in" % (src, base_type)
        # 转发目标按消息类型固定：ADT（入出院）→  PACS,RIS,EMR 建档；ORU（LIS 检验结果）→ 回传 HIS,EMR；ORM（RIS 检查医嘱）→ PACS 设备 MWL 与 EMR 状态
        route = {"ADT": "PACS,RIS,EMR", "ORU": "HIS,EMR", "ORM": "PACS,EMR"}[base_type]
        recs.append((t, "INFO", ch_name, "收到消息 type=%s msgId=%s from=%s:%d len=%d" % (
            mtype, mid, {"HIS": "10.121.10.11", "LIS": "10.121.10.31", "RIS": "10.121.10.42"}[src], rng.randint(40000, 60000), rng.randint(280, 760))))
        recs.append((t + dt.timedelta(milliseconds=3), "DEBUG", ch_name, "MSH|^~\\&|%s|LLCH|ESB|LLCH|%s||%s|%s|P|2.3|||AL|NE||UNICODE UTF-8" % (
            src, t.strftime("%Y%m%d%H%M%S"), mtype, mid)))
        recs.append((t + dt.timedelta(milliseconds=4), "DEBUG", ch_name, seg_pid(p)))
        for k, e in enumerate(extra):
            recs.append((t + dt.timedelta(milliseconds=5 + k), "DEBUG", ch_name, e))
        recs.append((t + dt.timedelta(milliseconds=rng.randint(18, 90)), "INFO", ch_name,
                     "ACK 已返回 msgId=%s MSA=AA 转发目标=%s" % (mid, route)))

    base = dt.datetime(2024, 10, 16, 7, 40)
    for i, p in enumerate(adm):
        t = base + dt.timedelta(minutes=18 * i + rng.randint(0, 9), seconds=rng.randint(0, 59), microseconds=rng.randint(0, 999) * 1000)
        msg(t, 0, "HIS", "ADT^A01", p, ["PV1|1|I|%s^%s^|||%s|||%s" % (p.dept[:4], "%02d" % rng.randint(1, 40), p.doctor, p.dept),
                                      "DG1|1|I10|%s^%s" % (p.icd, p.diagnosis)])
    for i, p in enumerate(dis):
        t = base + dt.timedelta(minutes=25 * i + 40 + rng.randint(0, 9), seconds=rng.randint(0, 59), microseconds=rng.randint(0, 999) * 1000)
        msg(t, 0, "HIS", "ADT^A03", p, ["PV1|1|I|%s|||%s" % (p.dept[:4], p.doctor), "EVN|A03|%s" % t.strftime("%Y%m%d%H%M%S")])
    for i, p in enumerate(inh):
        t = base + dt.timedelta(minutes=14 * i + 12 + rng.randint(0, 9), seconds=rng.randint(0, 59), microseconds=rng.randint(0, 999) * 1000)
        item = rng.choice([("CRP^C 反应蛋白", rng.randint(3, 160), "mg/L", "0-6"), ("ALT^丙氨酸氨基转移酶", rng.randint(12, 140), "U/L", "7-40"),
                           ("CREA^肌酐", rng.randint(48, 210), "umol/L", "57-111"), ("K^钾", round(3.0 + rng.random() * 2.4, 1), "mmol/L", "3.5-5.3")])
        msg(t, 0, "LIS", "ORU^R01", p, ["OBR|1|%s|L%s%04d|%s" % (p.inpatient_no, "241016", rng.randint(1, 900), item[0].split("^")[0]),
                                      "OBX|1|NM|%s||%s|%s|%s|N|||F" % (item[0], item[1], item[2], item[3])])
    for i, p in enumerate(inh[:8]):
        t = base + dt.timedelta(minutes=55 * i + 75, seconds=rng.randint(0, 59), microseconds=rng.randint(0, 999) * 1000)
        exam = rng.choice(["CT 胸部平扫", "CT 头颅平扫", "DR 胸部正位", "MR 腰椎平扫", "心脏彩超"])
        msg(t, 0, "RIS", "ORM^O01", p, ["ORC|NW|%s|||||^^^%s" % ("RQ241016%03d" % (i + 1), t.strftime("%Y%m%d%H%M")), "OBR|1|%s||%s" % ("RQ241016%03d" % (i + 1), exam)])
    # 事件
    recs += [
        (dt.datetime(2024, 10, 16, 7, 30, 4, 211000), "INFO", "esb-core", "通道启动 ch-HIS-ADT-in ch-LIS-ORU-in ch-RIS-ORM-in 监听 %s:2575 日志级别 DEBUG（调试中）" % esb.ips[0]),
        (dt.datetime(2024, 10, 16, 10, 22, 41, 80000), "WARN", "ch-LIS-ORU-in", "消息 MSG10160081 的 OBX-5 超出字段长度 20，按 warn 级别放行并截断"),
        (dt.datetime(2024, 10, 16, 14, 3, 12, 555000), "ERROR", "ch-RIS-ORM-in", "ORM^O01 校验失败 msgId=MSG10160142：PV1-3 缺少病区代码，返回 MSA=AE，RIS 将人工处理"),
        (dt.datetime(2024, 10, 16, 14, 3, 40, 12000), "INFO", "ch-RIS-ORM-in", "RIS 重发 msgId=MSG10160142 处理成功"),
        (dt.datetime(2024, 10, 16, 16, 45, 0, 5000), "INFO", "esb-core", "通道统计 HIS-ADT=%d LIS-ORU=%d RIS-ORM=%d 错误 1 重发 1" % (len(adm) + len(dis), len(inh), 8)),
    ]
    recs.sort(key=lambda r: r[0])
    out = [dict(dt=r[0], level=r[1], source=r[2], message=r[3]) for r in recs]
    art = T.write_log(out, fmt="{ts} {level:<5} [{source}] {message}")
    ps = []
    for p in (adm[0], adm[1], dis[0], inh[0]):
        ps += [P("person", p.name, "PID-5 %s" % p.inpatient_no), P("id_card", p.id_card, "PID 段末位身份证号"), P("phone", p.mobile, "PID-13")]
    ps.append(P("ip", "10.121.10.31", "收到消息 from=（LIS）"))
    ps.append(P("ip", esb.ips[0], "通道启动日志"))
    c.add("L3", art, ps)


# ----------------------------------------------------------------------------------------------------------------
@gen("L4")
def l4(c: Ctx):
    rng = c.rng("L4")
    pacs = PF.SYSTEMS["pacs"]
    root = "1.2.826.0.1.3680043.9.7133"
    recs = []
    ex = {m[0]: m for m in PF.MODALITIES}
    cts = ["LLCH_CT01", "LLCH_CT02JZ"]
    day = dt.datetime(2024, 10, 17)
    studies = [0]

    def store(t, ae):
        _, mod, desc, ip, mac = ex[ae]
        studies[0] += 1
        n_img = {"CT": rng.randint(120, 640), "MR": rng.randint(180, 520), "DR": rng.randint(1, 3), "US": rng.randint(30, 160)}[mod]
        mb = {"CT": n_img * 0.5, "MR": n_img * 0.2, "DR": n_img * 8, "US": n_img * 0.3}[mod]
        recs.append((t, "INFO", "assoc-%d" % rng.randint(1, 30), "C-STORE 完成 calling=%s(%s) called=%s study=%s.%d series=%d images=%d size=%.1fMB cost=%.1fs" % (
            ae, ip, PF.PACS_AE, root, 17000 + studies[0], rng.randint(1, 6), n_img, mb, mb / 22.0 + rng.random())))

    def find(t, ae):
        recs.append((t, "DEBUG", "assoc-%d" % rng.randint(1, 30), "C-FIND 查询 calling=%s level=STUDY patientId=ZY2410%05d 返回 %d 条" % (ae, rng.randint(100, 2900), rng.randint(0, 6))))

    def worklist(t):
        recs.append((t, "INFO", "mwl-sync", "RIS 工作列表同步 %s 新增 %d 条 当前 %d 条" % (PF.RIS_AE, rng.randint(1, 9), rng.randint(14, 64))))

    for t in _times(rng, day.replace(hour=7, minute=45), day.replace(hour=16, minute=50), 215):
        ae = rng.choice(["LLCH_CT01", "LLCH_CT01", "LLCH_CT02JZ", "LLCH_MR01", "LLCH_DR01MZ", "LLCH_DR01MZ", "LLCH_DR02ICU", "LLCH_US03XN"])
        k = rng.random()
        if k < 0.58:
            store(t, ae)
        elif k < 0.85:
            find(t, ae)
        else:
            worklist(t)
    recs += [
        (day.replace(hour=7, minute=30, second=1, microsecond=330000), "INFO", "main", "DICOM 网关 LLCH-DICOM-GW01 v3.6.2 启动，本地 AE=%s 端口 %d" % (PF.PACS_AE, PF.PACS_AE_PORT)),
        (day.replace(hour=8, minute=40, second=12, microsecond=90000), "WARN", "storage-monitor", "影像存储 D: 使用率 91%%（严重阈值 90%%），剩余 %.1fTB；已暂停接收单序列超过 1GB 的存储请求" % 1.8),
        (day.replace(hour=8, minute=41, second=3, microsecond=40000), "ERROR", "assoc-7", "拒绝关联 calling=LLCH_CT02JZ reason=storage_limit，CT 急诊 2 号机将本地缓存重传"),
        (day.replace(hour=9, minute=2, second=48, microsecond=11000), "WARN", "assoc-3", "非法 AE 尝试关联 calling=UNKNOWN_WS01 address=10.121.60.87，未在设备白名单中，已拒绝"),
        (day.replace(hour=10, minute=36, second=20, microsecond=70000), "INFO", "admin", "管理员 pacsadmin 从 10.121.60.35 登录 PACS 管理后台"),
        (day.replace(hour=13, minute=15, second=2, microsecond=8000), "INFO", "storage-monitor", "存储扩展盘 /dev/sdd 已挂载，D: 使用率 76%（翊影工程师远程操作），恢复接收超大序列"),
        (day.replace(hour=16, minute=20, second=5, microsecond=100000), "WARN", "main", "收到重启指令（翊影科技远程维护），网关将在 16:20:30 重启以加载新的存储配置"),
        (day.replace(hour=16, minute=20, second=31, microsecond=250000), "INFO", "main",
         "DICOM 网关重启，加载配置 dicom-gateway.yaml：pacs.admin.user=%s pacs.admin.password=%s 本地 AE=%s" % (pacs.admin, pacs.admin_pw, PF.PACS_AE)),
        (day.replace(hour=16, minute=21, second=2, microsecond=900000), "INFO", "main", "重启完成，设备关联自检：6 台设备中 6 台可达（%s）" % ", ".join(m[0] for m in PF.MODALITIES)),
    ]
    recs.sort(key=lambda r: r[0])
    out = []
    for r in recs:
        if True:
            out.append(dict(dt=r[0], level=r[1], source=r[2], message=r[3]))
    art = T.write_log(out, fmt="{ts} {level:<5} [{source}] {message}")
    c.add("L4", art, [
        P("credential", pacs.admin_pw, "16:20 网关重启加载配置行", "B 组：PACS 管理后台口令"),
        P("account", pacs.admin, "16:20 重启行与 10:36 登录记录"),
        P("ip", "10.121.60.87", "09:02 非法 AE 关联记录"),
        P("ip", ex["LLCH_CT01"][3], "C-STORE 记录 calling 地址"),
        P("ip", "10.121.60.35", "10:36 管理后台登录来源"),
        P("host", "LLCH-DICOM-GW01", "启动行"),
    ])


# ----------------------------------------------------------------------------------------------------------------
@gen("L5")
def l5(c: Ctx):
    rng = c.rng("L5")
    day = dt.datetime(2024, 10, 18)
    dev = PF.DEVICES["fw"]
    rows = []

    def fg(t, logid, typ, sub, level, msg, **kv):
        kvs = " ".join('%s=%s' % (k, v if isinstance(v, int) or str(v).replace(".", "").isdigit() else '"%s"' % v) for k, v in kv.items())
        rows.append((t, 'date=%s time=%s devname="%s" devid="FG60LL05819900317" logid="%s" type="%s" subtype="%s" level="%s" vd="root" %s msg="%s"' % (
            t.strftime("%Y-%m-%d"), t.strftime("%H:%M:%S"), dev[0], logid, typ, sub, level, kvs, msg)))

    attackers = ["198.51.100.%d" % n for n in (23, 77, 141)] + ["203.0.113.%d" % n for n in (88, 201)]
    users = ["admin", "root", "test", "user", "oracle", "ftpuser", "hisadmin", "his", "yh_maint ", "sa"]
    # 凌晨暴力破解
    for t in _times(rng, day.replace(hour=3, minute=2), day.replace(hour=3, minute=47), 78):
        ip = rng.choice(attackers)
        u = rng.choice(users).strip()
        fg(t, "0101039426", "event", "vpn", "alert", "SSL user failed to logged in", action="ssl-login-fail", remip=ip,
           user=u, reason="sslvpn_login_unknown_user" if u not in ("yh_maint", "kq_service") else "sslvpn_login_password_expired", group="N/A")
    fg(day.replace(hour=3, minute=48, second=2), "0100032002", "event", "system", "alert",
       "Login disabled from IP %s for 30 seconds because of 5 bad attempts" % attackers[1], action="login", status="failed", srcip=attackers[1])
    fg(day.replace(hour=3, minute=48, second=5), "0100032002", "event", "system", "alert",
       "Login disabled from IP %s for 30 seconds because of 5 bad attempts" % attackers[3], action="login", status="failed", srcip=attackers[3])
    # 白天正常业务
    for t in _times(rng, day.replace(hour=7, minute=40), day.replace(hour=18, minute=10), 150):
        k = rng.random()
        if k < 0.38:
            fg(t, "0000000013", "traffic", "forward", "notice", "", srcip="10.121.60.%d" % rng.randint(20, 220), dstip=rng.choice(["10.121.10.11", "10.121.10.31", "10.121.10.71"]),
               srcport=rng.randint(40000, 65000), dstport=rng.choice([8080, 8080, 443, 2575]), policyid=rng.choice([12, 12, 13]), action="accept",
               service=rng.choice(["HIS-8080", "HTTPS", "HL7-MLLP"]), sentbyte=rng.randint(800, 90000), rcvdbyte=rng.randint(800, 400000))
        elif k < 0.62:
            fg(t, "0000000013", "traffic", "forward", "notice", "", srcip="10.121.50.%d" % rng.choice([11, 12, 21, 31, 32, 43]), dstip="10.121.10.41",
               srcport=rng.randint(40000, 65000), dstport=104, policyid=21, action="accept", service="DICOM", sentbyte=rng.randint(3000000, 99000000), rcvdbyte=rng.randint(2000, 9000))
        elif k < 0.8:
            fg(t, "0000000013", "traffic", "forward", "warning", "", srcip="10.121.80.%d" % rng.randint(10, 60), dstip="198.51.100.200",
               srcport=rng.randint(40000, 65000), dstport=443, policyid=0, action="deny", service="HTTPS", sentbyte=0, rcvdbyte=0)
        else:
            fg(t, "0419016384", "utm", "ips", "alert", "", srcip=rng.choice(attackers), dstip="203.0.113.11", attack="Web.Server.Path.Traversal" if rng.random() < .5 else "HTTP.URI.SQL.Injection",
               severity="medium", action="dropped")
    # 云衡医疗（HIS 升级）与康桥医疗维护登录
    v0 = day.replace(hour=9, minute=10, second=33)
    fg(v0, "0101039424", "event", "vpn", "information", "SSL tunnel established", action="tunnel-up", remip="198.51.100.58", user="yh_maint", group="VENDOR-MAINT",
       tunnelip="10.121.200.11", tunnelid=1883221)
    fg(v0 + dt.timedelta(minutes=2, seconds=12), "0000000013", "traffic", "forward", "notice", "", srcip="10.121.200.11", dstip="10.121.20.10", dstport=1521, policyid=31, action="accept", service="ORACLE", user="yh_maint")
    fg(v0 + dt.timedelta(minutes=5, seconds=47), "0000000013", "traffic", "forward", "notice", "", srcip="10.121.200.11", dstip="10.121.10.11", dstport=22, policyid=31, action="accept", service="SSH", user="yh_maint")
    fg(v0 + dt.timedelta(hours=2, minutes=14, seconds=6), "0101039425", "event", "vpn", "information", "SSL tunnel shutdown", action="tunnel-down", remip="198.51.100.58", user="yh_maint", group="VENDOR-MAINT", duration=8046, sentbyte=18204412, rcvdbyte=31440120)
    k0 = day.replace(hour=14, minute=26, second=10)
    fg(k0, "0101039424", "event", "vpn", "information", "SSL tunnel established", action="tunnel-up", remip="198.51.100.163", user="kq_service", group="VENDOR-MAINT", tunnelip="10.121.200.12", tunnelid=1883305)
    fg(k0 + dt.timedelta(minutes=3, seconds=40), "0000000013", "traffic", "forward", "notice", "", srcip="10.121.200.12", dstip="10.121.50.12", dstport=22, policyid=32, action="accept", service="SSH", user="kq_service")
    fg(k0 + dt.timedelta(minutes=1, seconds=3), "0101039426", "event", "vpn", "warning", "SSL user failed to logged in", action="ssl-login-fail", remip="198.51.100.163", user="yh_maint", reason="sslvpn_login_permission_denied", group="N/A")
    fg(k0 + dt.timedelta(minutes=48), "0101039425", "event", "vpn", "information", "SSL tunnel shutdown", action="tunnel-down", remip="198.51.100.163", user="kq_service", group="VENDOR-MAINT", duration=2880, sentbyte=2204412, rcvdbyte=8440120)
    fg(day.replace(hour=16, minute=2, second=20), "0100044546", "event", "system", "information", "Admin login successful", action="login", status="success", user="shenli", ui="https(10.121.60.41)", srcip="10.121.60.41")
    fg(day.replace(hour=16, minute=30, second=2), "0100044547", "event", "system", "notice", "Object attribute configured", action="Edit", cfgpath="firewall.policy", cfgobj="31", user="shenli",
       cfgattr="dstaddr[DB-SCAN 10.121.20.10/32 APP-NET 10.121.10.0/24]")
    rows.sort(key=lambda r: r[0])
    recs = [dict(dt=r[0], level="", source="", message=r[1]) for r in rows]
    art = T.write_log(recs, fmt="{message}", millis=False)
    c.add("L5", art, [
        P("account", "yh_maint", "09:10 tunnel-up 与 14:27 权限拒绝记录"),
        P("account", "kq_service", "14:26 tunnel-up 记录"),
        P("ip", "198.51.100.58", "09:10 云衡医疗维护来源"),
        P("ip", "198.51.100.163", "14:26 康桥医疗维护来源"),
        P("ip", attackers[0], "03:02-03:47 暴力破解来源"),
        P("ip", "10.121.20.10", "云衡医疗访问的数据库 SCAN 地址"),
        P("host", dev[0], "devname 字段"),
        P("cidr", "10.121.10.0/24", "14:30 策略变更说明"),
    ])
