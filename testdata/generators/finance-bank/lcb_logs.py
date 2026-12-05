"""六份日志：同一条时间线（2026-10-17 20:00 至 10-18 10:00 的同城灾备切换演练与回切后的恢复），每份 ≥ 200 行。

时间线与画像 DR_TIMELINE 一致，各文件引用同一批节点：20:00 停业确认 → 20:30 停联机（20:41 完成，柜面 / 网银 / 支付前置 / ATM 同时失去核心记账）→
21:40 DBA 开始切换 → 22:05 switchover 完成 → 22:16/22:18 灾备应用起 → 22:28 支付前置恢复 → 22:38 ATM 恢复 → 22:40 四类验证开始 → 23:45 完成 →
00:30 回切评审 → 10-18 06:10 回切 → 07:10 恢复 → 08:00 手机银行活动推送带来访问高峰。
10 月 17 日是周六：大额支付（HVPS）非工作日关闭，支付前置日志只记录小额（BEPS）与网联 7×24 通道。
周期性统计 / 流量行占比控制在三成以下，其余为按业务手写的事件序列。
"""
from __future__ import annotations

import datetime as dt

from fmtkit import textfmt as T

import lcb_profile as PF
from lcb_core import R, Res, P, gen, people
from lcb_util import D, TM, dr_session_cmds, mob, who

CRED, ENC, S = PF.CRED, PF.ENC, PF.SYSTEMS
DOM, FULL = PF.DOM, PF.FULL


def at(h, m, s=0, day=17, ms=0):
    base = dt.datetime(2026, 10, day, 0, 0, 0) + dt.timedelta(hours=h, minutes=m, seconds=s, milliseconds=ms)
    return base


def periodic(rng, start, end, lo, hi, make):
    """从 start 到 end，每隔 lo..hi 秒调用 make(t, i) 生成一条记录（返回 None 则跳过）。"""
    t, out, i = start, [], 0
    while True:
        t = t + dt.timedelta(seconds=rng.randrange(lo, hi + 1), milliseconds=rng.randrange(0, 900))
        if t >= end:
            return out
        rec = make(t, i)
        i += 1
        if rec is not None:
            out.append(rec)


def finish(recs):
    return sorted(recs, key=lambda r: r[0])


# ======================================================================= 核心系统应用日志
@gen("日志/core-app_20261017.log")
def _core_log(path):
    rng = R(path)
    core = S["CORE"]
    recs = []
    A = lambda t, lv, node, thr, msg: recs.append((t, lv, "%s/%s" % (node, thr), msg))

    # ---- 停机前（周六夜间低峰，少量统计行 + 手写事件）
    A(at(20, 0, 30), "INFO", "coreapp01", "sched", "营业日 20261017 日切完成，账务日期切换到 20261018，日切耗时 41 秒")
    A(at(20, 1, 12), "INFO", "coreapp02", "sched", "总账试算平衡：借方合计与贷方合计差异 0.00 元")
    recs += periodic(rng, at(20, 2), at(20, 29), 220, 260, lambda t, i: (t, "INFO", "coreapp0%d/stat" % (1 + i % 2),
                    "联机统计 近 60s 交易 %d 笔 平均耗时 %d ms 错误 %d 笔 连接池活跃 %d/48" % (rng.randrange(180, 520), rng.randrange(38, 92),
                                                                                      rng.randrange(0, 3), rng.randrange(6, 19))))
    A(at(20, 8, 40), "INFO", "coredb01", "backup", "演练前最后一次归档日志备份完成，序号 88412，耗时 2 分 07 秒（操作人 hewenbin，经堡垒机会话 BR-20261017-0030）")
    A(at(20, 9, 5), "INFO", "coreapp01", "channel", "柜面通道心跳正常：8 家网点 132 台柜面终端全部在线")
    A(at(20, 9, 40), "INFO", "coreapp01", "channel", "网银 BFF 心跳正常：两节点 10.12.50.21 / 10.12.50.22 会话数 312")
    A(at(20, 10, 18), "INFO", "coreapp02", "channel", "ATM 前置心跳正常：58 台终端在线 56 台（LCB-ATM1017、LCB-ATM1043 离线，已有工单）")
    A(at(20, 11, 2), "INFO", "coreapp01", "channel", "支付前置心跳正常：BEPS / IBPS / NUCC / CUPS 通道会话保持")
    A(at(20, 12, 45), "INFO", "coreapp02", "ops", "手机银行活动推送预检查完成：双十一预热活动任务挂起（演练窗口内不推送）")
    A(at(20, 14, 20), "INFO", "coreapp01", "ops", "林海涛在值班群发布演练开始倒计时：20:30 执行停止指令")
    A(at(20, 15, 2), "INFO", "coreapp01", "ops", "何文斌核对主备同步延迟：0.8 秒，满足切换条件")
    A(at(20, 18, 33), "INFO", "coreapp02", "ops", "宋子轩核对灾备专线：电信 / 联通两条专线时延 2.1 / 2.4 ms，带宽占用 12%")
    A(at(20, 22, 8), "INFO", "coreapp01", "ops", "谭秀英完成演练前科目余额快照导出，快照编号 SNAP-20261017-01")
    A(at(20, 24, 15), "INFO", "coreapp01", "batch", "日终对账文件已生成：核心与柜面流水核对差异 0 笔")
    A(at(20, 25, 30), "INFO", "coreapp02", "batch", "ATM 前置对账文件就绪：10-16 交易 8,421 笔全部核对通过")
    A(at(20, 26, 41), "INFO", "coreapp01", "ops", "值班经理确认演练前检查单 12 项全部勾选完成")
    A(at(20, 28, 5), "INFO", "coreapp01", "ops", "值班交接：联机值班由许嘉宁接手，切换期间操作均须经林海涛口头确认")
    A(at(20, 29, 22), "INFO", "coreapp02", "ops", "监控平台确认演练期间告警抑制窗口已配置（20:30 至次日 07:30）")
    A(at(20, 29, 40), "INFO", "coreapp01", "ops", "最后一个在途借记交易于 20:29:52 落账，账务无悬挂")
    A(at(21, 48, 30), "INFO", "coreapp01", "ops", "何文斌开始灾备库开库前参数终检：audit_trail、undo_retention 与生产一致")
    A(at(21, 53, 45), "INFO", "coreapp02", "ops", "灾备应用节点磁盘空间检查：/data 剩余 62%，满足启动要求")
    A(at(21, 57, 8), "INFO", "coreapp01", "ops", "宋子轩再次确认灾备 SCAN 路由：三分钟内丢包 0")
    A(at(22, 33, 44), "INFO", "coreapp-dr1", "ops", "灾备节点开始承接联机统计，基线样本采集 5 分钟")
    # ---- 20:30 停止指令与会话排空
    A(at(20, 30, 2), "INFO", "coreapp01", "ctl", "收到停止指令 hxctl stop --graceful --timeout 300 操作人 coreadm 来源 10.12.1.20（堡垒机会话 BR-20261017-0031）")
    A(at(20, 30, 3), "INFO", "coreapp02", "ctl", "收到停止指令 hxctl stop --graceful --timeout 300 操作人 coreadm 来源 10.12.1.20（堡垒机会话 BR-20261017-0032）")
    for node, base in (("coreapp01", 38), ("coreapp02", 33)):
        left = base
        for k in range(0, 10):
            left = max(0, left - rng.randrange(3, 9))
            A(at(20, 30, 10 + k * 24 + rng.randrange(0, 6)), "INFO", node, "drain", "停止接入新交易，剩余在途会话 %d" % left)
            if left == 0:
                break
    A(at(20, 40, 51), "INFO", "coreapp01", "drain", "在途会话已清空")
    A(at(20, 41, 5), "INFO", "coreapp01", "ctl", "联机服务停止完成，耗时 11 分 03 秒，监听端口 8080 已关闭")
    A(at(20, 41, 12), "INFO", "coreapp02", "ctl", "联机服务停止完成，监听端口 8080 已关闭")
    A(at(20, 41, 30), "WARN", "coreapp01", "front", "支付前置 10.12.30.11 连接被拒：联机服务已按计划停止")
    A(at(20, 41, 33), "WARN", "coreapp01", "front", "ATM 前置 10.12.31.11 连接被拒：联机服务已按计划停止")
    # ---- 批量挂起与探静默
    A(at(20, 42, 30), "WARN", "coreapp01", "sched", "hxbatch 调度器检测到联机停止，周六增量批量任务 BATCH_SAT_INCR 被挂起")
    A(at(20, 43, 1), "INFO", "coreapp02", "sched", "hxbatch 调度器进入暂停状态，无待执行任务")
    A(at(20, 44, 18), "INFO", "coreapp01", "ops", "林海涛在值班群确认：联机已停，进入切换窗口")
    A(at(20, 45, 2), "WARN", "coreapp01", "front", "柜面通道 10.12.10.31 连接断开（计划内）")
    A(at(20, 45, 4), "WARN", "coreapp01", "front", "网银 BFF 连接断开（计划内）")
    A(at(20, 45, 9), "WARN", "coreapp02", "front", "手机银行 BFF 连接断开（计划内）")
    A(at(20, 46, 30), "INFO", "coreapp01", "ops", "渠道断连清单已归档：柜面 / 网银 / 手机银行 / 支付前置 / ATM 前置共 5 类")
    A(at(20, 52, 41), "INFO", "coreapp01", "pool", "HikariPool-1 - 连接池已排空，物理连接 0")
    A(at(21, 2, 15), "INFO", "coreapp01", "ops", "DBA 开始灾备库前置检查：归档日志 gaps 0，闪回区使用率 34%")
    A(at(21, 10, 40), "INFO", "coreapp02", "ops", "灾备中心确认应用节点 coreapp-dr1 / dr2 处于待启动状态")
    A(at(21, 18, 22), "INFO", "coreapp01", "ops", "何文斌核对灾备库参数：memory_target / processes 与生产一致")
    A(at(21, 27, 5), "INFO", "coreapp02", "ops", "宋子轩确认灾备 VLAN 与生产 SCAN 路由可达，防火墙策略 21 待放通")
    A(at(21, 35, 48), "INFO", "coreapp01", "ops", "演练总指挥周振华批准进入切换阶段")
    A(at(21, 2, 55), "INFO", "coreapp02", "ops", "柜面渠道等待切换完成：网点终端显示“系统维护中”提示页")
    A(at(21, 5, 12), "INFO", "coreapp01", "ops", "网银侧等待切换：登录页维护公告已上线（程丽确认文案）")
    A(at(21, 9, 26), "INFO", "coreapp02", "ops", "支付前置等待切换：对手行询问已按演练话术统一回复")
    A(at(21, 14, 3), "INFO", "coreapp01", "watch", "Data Guard 事件观察：备库 apply lag 稳定在 1 秒以内")
    A(at(21, 20, 44), "INFO", "coreapp01", "watch", "Data Guard 事件观察：传输滞后 0，无 gap")
    A(at(21, 26, 30), "INFO", "coreapp02", "ops", "灾备应用节点预检：JVM 参数、时区、字符集与生产一致")
    A(at(21, 31, 52), "INFO", "coreapp01", "ops", "切换前最后一次沟通：所有小组回报 ready")
    for k in range(6):
        A(at(21, 55 + k // 3, 10 + (k % 3) * 18), "WARN", "coreapp01", "monitor", "监控探针 probe=db-ping 失败：应用已停止，探针自动静默（第 %d 次）" % (k + 1))
    # ---- 22:05 数据库角色变更，22:15 起灾备节点启动
    A(at(22, 5, 3), "INFO", "coreapp02", "watch", "观察到数据库角色变更事件 ORA-16466 期间，应用无连接，不处理")
    A(at(22, 6, 20), "INFO", "coreapp01", "watch", "灾备库 COREDR 已成为主库（Data Guard 通知）")
    A(at(22, 15, 58), "INFO", "coreapp-dr1", "main", "HX-Core 5.2 启动，环境 dr，配置中心 http://10.12.64.30:8848/config")
    A(at(22, 16, 2), "INFO", "coreapp-dr1", "main", "加载参数：dataSourceUrl=jdbc:oracle:thin:@//%s:1521/COREDB" % core["db_scan"])
    A(at(22, 16, 3), "DEBUG", "coreapp-dr1", "pool", "HikariPool-1 - 初始化数据源 jdbcUrl=jdbc:oracle:thin:@//%s:1521/COREDB user=core_app password=%s" % (core["db_scan"], CRED["core_app"]))
    A(at(22, 16, 5), "INFO", "coreapp-dr1", "pool", "HikariPool-1 - 启动完成，最小空闲 10，最大 48")
    A(at(22, 16, 9), "INFO", "coreapp-dr1", "cache", "预热缓存：利率表 1,284 条、机构表 9 条（总行营业部与 8 家支行）、科目表 4,906 条、产品参数 87 条")
    A(at(22, 16, 41), "INFO", "coreapp-dr1", "main", "联机服务启动完成，监听 10.12.64.21:8080，耗时 43 秒")
    A(at(22, 16, 52), "INFO", "coreapp-dr1", "ops", "许嘉宁确认 dr1 启动正常，通知 dr2 开始启动")
    A(at(22, 17, 12), "INFO", "coreapp-dr1", "pool", "HikariPool-1 - 连接池补充到 12 活跃连接")
    A(at(22, 18, 2), "INFO", "coreapp-dr2", "main", "HX-Core 5.2 启动，环境 dr")
    A(at(22, 18, 4), "DEBUG", "coreapp-dr2", "pool", "HikariPool-1 - 初始化数据源 jdbcUrl=jdbc:oracle:thin:@//%s:1521/COREDB user=core_app password=%s" % (core["db_scan"], CRED["core_app"]))
    A(at(22, 18, 44), "INFO", "coreapp-dr2", "main", "联机服务启动完成，监听 10.12.64.22:8080")
    A(at(22, 20, 10), "INFO", "coreapp-dr1", "sched", "hxbatch 调度器启动（灾备节点），注册任务 41 个，其中周六增量批量保持暂停")
    A(at(22, 21, 30), "INFO", "coreapp-dr1", "channel", "柜面通道接入灾备核心：8 家网点终端重连成功 132 台")
    A(at(22, 22, 45), "INFO", "coreapp-dr1", "channel", "网银 BFF 指向灾备核心：两节点重连，会话重建 305 个")
    A(at(22, 23, 50), "INFO", "coreapp-dr2", "channel", "手机银行 BFF 指向灾备核心，连接池预热完成")
    A(at(22, 24, 58), "INFO", "coreapp-dr1", "channel", "支付前置 core-endpoint 切换中（操作人 jiangpeng）")
    A(at(22, 28, 55), "INFO", "coreapp-dr1", "channel", "支付前置已接入灾备核心，队列回补 37 笔")
    A(at(22, 36, 10), "INFO", "coreapp-dr1", "channel", "ATM 前置记账通道探测灾备核心成功，终端逐步恢复")
    A(at(22, 38, 30), "INFO", "coreapp-dr1", "ops", "值班群通报：五类渠道全部接入灾备核心，开始四类验证")
    A(at(22, 45, 20), "INFO", "coreapp-dr1", "verify", "柜面验证：开户 10 笔成功，客户信息同步反洗钱系统正常")
    A(at(22, 50, 40), "INFO", "coreapp-dr1", "verify", "柜面验证：存取款 20 笔、转账 10 笔成功")
    A(at(22, 56, 15), "INFO", "coreapp-dr1", "verify", "支付验证：BEPS 实时扣账 10 笔成功，回执 100%")
    # ---- 22:31 健康检查、22:40-23:45 四类验证
    A(at(22, 31, 5), "INFO", "coreapp-dr1", "health", "收到健康检查 /core/health 来自 10.12.1.20 状态 200")
    A(at(22, 31, 6), "INFO", "coreapp-dr2", "health", "收到健康检查 /core/health 来自 10.12.1.20 状态 200")
    A(at(22, 40, 2), "INFO", "coreapp-dr1", "verify", "四类验证开始：账务（谭秀英）、交易（刘婷）、渠道（程丽）、支付（杨帆 / 蒋鹏）")
    A(at(22, 42, 30), "INFO", "coreapp-dr1", "verify", "账务验证：开始抽取 200 个演练账户的余额与明细快照")
    A(at(22, 48, 12), "INFO", "coreapp-dr1", "verify", "账务验证：200 户余额比对完成 120 户，差异 0")
    A(at(22, 52, 40), "INFO", "coreapp-dr1", "verify", "柜面验证：城东支行试点终端开始办理验证交易")
    recs += periodic(rng, at(22, 33), at(23, 38), 300, 360, lambda t, i: (t, "INFO", "coreapp-dr%d/stat" % (1 + i % 2),
                    "联机统计 近 60s 交易 %d 笔 平均耗时 %d ms 错误 %d 笔 连接池活跃 %d/48" % (rng.randrange(40, 130), rng.randrange(55, 140),
                                                                                      1 if rng.random() < 0.05 else 0, rng.randrange(4, 15))))
    tests = [(at(22, 52, 5), "柜面系统验证：城东支行 T02002 完成开户、存取款、转账、冲正各 10 笔，全部成功"),
             (at(23, 6, 40), "支付前置验证：BEPS 联调测试报文 LCB20261017001 入账成功，回执正常"),
             (at(23, 18, 22), "网银验证：个人网银转账 5.00 元（测试账户 6217990000000017 → 6217990000000025）成功"),
             (at(23, 31, 8), "手机银行验证：余额查询、明细查询、转账试算全部成功"),
             (at(23, 44, 30), "账务验证：抽取 200 个账户对比余额与最近 10 笔明细，差异为 0"),
             (at(23, 45, 2), "verify", "四类验证全部通过，实际联机中断 20:30—22:16 共 1 小时 46 分，RTO 达标（目标 2 小时）")]
    for item in tests:
        if len(item) == 2:
            A(item[0], "INFO", "coreapp-dr1", "verify", item[1])
        else:
            A(item[0], "INFO", "coreapp-dr1", item[1], item[2])
    A(at(22, 58, 20), "INFO", "coreapp-dr1", "verify", "柜面验证：冲正交易 10 笔全部成功，试点网点扩大到城西、高新")
    A(at(23, 12, 5), "INFO", "coreapp-dr1", "verify", "网银验证：开始 40 例渠道回归（登录 / 查询 / 转账 / 缴费）")
    A(at(23, 25, 44), "INFO", "coreapp-dr1", "verify", "网银验证：40 例回归通过 40 例，耗时 13 分 39 秒")
    A(at(23, 35, 10), "INFO", "coreapp-dr1", "verify", "手机银行验证：余额、明细、转账试算各 15 例全部通过")
    A(at(23, 36, 30), "INFO", "coreapp-dr1", "verify", "网银验证：缴费与充值类交易 10 例通过（含话费、水电）")
    A(at(23, 37, 55), "INFO", "coreapp-dr1", "verify", "柜面验证：8 家网点柜员签到、签退全部正常")
    A(at(23, 39, 12), "INFO", "coreapp-dr1", "verify", "支付验证：银联 CUPS 借记交易 8 笔成功")
    A(at(23, 40, 32), "INFO", "coreapp-dr1", "verify", "账务验证：200 户余额与明细比对全部完成，差异 0")
    A(at(23, 42, 18), "INFO", "coreapp-dr1", "verify", "四类验证收尾：验证记录逐项截图归档，演练证据包编号 EV-20261017")
    A(at(23, 43, 40), "INFO", "coreapp-dr1", "ops", "林海涛确认验证结果，通知各小组准备总结会材料")
    A(at(0, 12, 30, 18), "INFO", "coreapp-dr1", "verify", "总账对账：灾备库与演练前快照总账差异 0.00，对账通过")
    A(at(0, 31, 4, 18), "INFO", "coreapp-dr1", "verify", "回切评审会结束：保持灾备运行至 10 月 18 日 06:10 回切窗口，评审纪要编号 DR-2026-1017-RV")
    A(at(0, 50, 18, 18), "INFO", "coreapp-dr1", "ops", "灾备期间首次巡检完成：两节点连接池、队列深度、归档生成速率均在基线内")
    A(at(2, 30, 42, 18), "INFO", "coreapp-dr1", "ops", "灾备期间第二次巡检完成：无告警")
    A(at(2, 31, 20, 18), "INFO", "coreapp-dr1", "ops", "陈立整理演练观察记录：切换窗口 36 分钟、渠道恢复顺序柜面→网银→支付→ATM")
    A(at(3, 10, 44, 18), "INFO", "coreapp-dr1", "batch", "灾备库归档清理任务正常：保留最近 7 天，删除 4 个归档目录")
    A(at(4, 30, 21, 18), "INFO", "coreapp-dr1", "ops", "灾备期间第三次巡检完成：无告警，回切前检查单开始预填")
    A(at(5, 40, 30, 18), "INFO", "coreapp-dr1", "ops", "回切前检查：生产中心核心库已恢复同步，延迟 0.6 秒")
    A(at(5, 55, 12, 18), "INFO", "coreapp02", "ops", "回切前检查：生产中心应用节点就绪，配置回切参数已下发")
    recs += periodic(rng, at(0, 40, 0, 18), at(6, 5, 0, 18), 1150, 1260, lambda t, i: (t, "INFO", "coreapp-dr%d/stat" % (1 + i % 2),
                    "联机统计 近 10 分钟交易 %d 笔 错误 %d 笔" % (rng.randrange(60, 210), 0)))
    # ---- 10-18 回切
    A(at(6, 10, 2, 18), "INFO", "coreapp-dr1", "ctl", "收到停止指令 hxctl stop --graceful 操作人 coreadm（回切）")
    A(at(6, 10, 4, 18), "INFO", "coreapp-dr2", "ctl", "收到停止指令 hxctl stop --graceful 操作人 coreadm（回切）")
    A(at(6, 14, 20, 18), "INFO", "coreapp-dr1", "ctl", "联机服务停止完成")
    A(at(6, 14, 31, 18), "INFO", "coreapp-dr2", "ctl", "联机服务停止完成")
    A(at(6, 56, 44, 18), "INFO", "coreapp-dr1", "watch", "数据库角色回切完成，COREDB 恢复为主库")
    A(at(6, 58, 40, 18), "INFO", "coreapp01", "main", "HX-Core 5.2 启动，环境 prod")
    A(at(6, 58, 44, 18), "INFO", "coreapp01", "pool", "HikariPool-1 - 启动完成，最小空闲 10，最大 48")
    A(at(6, 59, 21, 18), "INFO", "coreapp01", "main", "联机服务启动完成，监听 10.12.10.11:8080")
    A(at(7, 0, 9, 18), "INFO", "coreapp02", "main", "联机服务启动完成，监听 10.12.10.12:8080")
    A(at(7, 8, 30, 18), "INFO", "coreapp01", "health", "渠道侧验证：柜面、网银、支付前置、ATM 前置回切后探活全部 200")
    A(at(7, 10, 0, 18), "INFO", "coreapp01", "sched", "hxbatch 恢复运行，被挂起的任务 BATCH_SAT_INCR 按补跑策略在 07:30 执行")
    A(at(7, 15, 26, 18), "INFO", "coreapp01", "channel", "柜面通道重连生产核心：132 台终端全部在线")
    A(at(7, 16, 40, 18), "INFO", "coreapp01", "channel", "网银 BFF 指向生产核心：两节点会话重建完成")
    A(at(7, 18, 12, 18), "INFO", "coreapp02", "channel", "ATM 前置恢复生产记账通道，58 台终端恢复服务")
    A(at(7, 21, 5, 18), "INFO", "coreapp01", "ops", "回切后数据核对：灾备期间交易 12,484 笔已全部回传生产库")
    A(at(7, 31, 44, 18), "INFO", "coreapp01", "sched", "补跑任务 BATCH_SAT_INCR 执行完成，处理 3,206 笔，耗时 1 分 44 秒")
    A(at(7, 45, 2, 18), "INFO", "coreapp02", "ops", "回切演练报告数据采集完成：停机窗口、切换耗时、验证结果已导出")
    A(at(7, 52, 18, 18), "INFO", "coreapp01", "ops", "灾备应用节点 coreapp-dr1 / dr2 已关机待命，下次演练前重新初始化")
    A(at(8, 0, 20, 18), "INFO", "coreapp01", "ops", "早高峰开始：手机银行活动推送任务按计划启动")
    A(at(8, 5, 44, 18), "INFO", "coreapp01", "channel", "网银峰值并发 5,214 会话，低于 1.8 万上限")
    A(at(8, 12, 18, 18), "INFO", "coreapp02", "channel", "柜面签到：8 家网点 132 名柜员全部完成晨间签到")
    A(at(8, 30, 40, 18), "INFO", "coreapp01", "ops", "连接池水位检查：活跃 31/48，队列等待 0")
    A(at(8, 41, 22, 18), "INFO", "coreapp01", "ops", "活动推送第一批完成：触达 2,000 人，回调成功率 99.7%")
    A(at(9, 5, 8, 18), "INFO", "coreapp02", "ops", "批量补跑复核：BATCH_SAT_INCR 结果与总账核对一致")
    A(at(9, 30, 15, 18), "INFO", "coreapp02", "ops", "演练复盘会材料定稿：本次演练发现 3 项改进项，编号 IMP-2026-1017-01..03")
    A(at(9, 44, 36, 18), "INFO", "coreapp01", "ops", "值班交接完成：白班由许嘉宁、宋子轩值守")
    recs += periodic(rng, at(7, 12, 0, 18), at(9, 58, 0, 18), 540, 620, lambda t, i: (t, "INFO", "coreapp0%d/stat" % (1 + i % 2),
                    "联机统计 近 60s 交易 %d 笔 平均耗时 %d ms 错误 %d 笔" % (rng.randrange(260, 880), rng.randrange(36, 80),
                                                                        1 if rng.random() < 0.06 else 0)))
    art = T.write_log(finish(recs), fmt="{ts} {level:<5} [{source}] {message}")
    pl = [P("credential", CRED["core_app"], "22:16:03 coreapp-dr1 pool DEBUG 日志", "与交接文档批注一致"), P("account", "core_app", "pool DEBUG 日志"),
          P("host", core["db_scan"], "dataSourceUrl"),
          P("ip", "10.12.64.21", "联机服务启动完成"), P("ip", "10.12.64.30", "配置中心地址"), P("ip", "10.12.1.20", "停止指令来源"),
          P("host", "coreapp-dr1", "节点名"), P("ip", "10.12.31.11", "20:41:33 ATM 前置连接被拒")]
    return Res(art, pl)


# ======================================================================= 堡垒机审计日志
@gen("日志/bastion-audit_20261017.log")
def _bastion_log(path):
    rng = R(path)
    core = S["CORE"]
    recs = []
    users = {"hewenbin": "10.12.100.63", "chenli": "10.12.100.21", "xujianing": "10.12.100.34", "songzixuan": "10.12.100.40",
             "jiangpeng": "10.12.100.52", "luochen": "10.12.100.71", "gaoming": "10.12.100.28", "fengxiaodong": "10.12.100.17"}
    sess = {}
    n = [30]

    def login(t, user, res, acct, proto="SSH"):
        n[0] += 1
        sid = "BR-20261017-%04d" % n[0]
        sess[(user, res)] = sid
        recs.append((t, "INFO", "auth", "用户 %s 来源 %s 认证成功（密码 + 动态口令）" % (user, users[user])))
        recs.append((t + dt.timedelta(seconds=rng.randrange(2, 8)), "INFO", "session", "%s 打开会话 %s 资源 %s 账号 %s 协议 %s" % (user, sid, res, acct, proto)))
        return sid

    def cmd(t, user, res, c, rc=0):
        recs.append((t, "INFO", "command", "%s %s %s$ %s [rc=%d]" % (sess.get((user, res), "BR-UNKNOWN"), user, res, c, rc)))

    def close(t, user, res, dur_m, size_mb):
        recs.append((t, "INFO", "session", "%s 关闭会话 %s" % (user, sess.get((user, res), "BR-UNKNOWN"))))
        recs.append((t + dt.timedelta(seconds=rng.randrange(3, 12)), "INFO", "archive",
                     "会话 %s 录像归档完成 时长 %d 分 %d 秒 大小 %.1f MB 操作命令 %d 条" % (
                         sess.get((user, res), "BR-UNKNOWN"), dur_m, rng.randrange(2, 55), size_mb, rng.randrange(2, 14))))

    # 登录失败噪声（同一用户来源固定）
    for k, (u, src) in enumerate([("luochen", users["luochen"]), ("chenli", users["chenli"]), ("jiangpeng", users["jiangpeng"]),
                                  ("luochen", users["luochen"]), ("hewenbin", users["hewenbin"]), ("xujianing", users["xujianing"]),
                                  ("chenli", users["chenli"])]):
        recs.append((at(20, 1 + k * 7, rng.randrange(0, 59)), "WARN", "auth", "用户 %s 来源 %s 动态口令错误 1 次" % (u, src)))
    # 陈立：20:25 停联机
    login(at(20, 24, 41), "chenli", "coreapp01", "coreadm")
    cmd(at(20, 25, 10), "chenli", "coreapp01", "hxctl status")
    cmd(at(20, 30, 1), "chenli", "coreapp01", "/opt/hxcore/bin/hxctl stop --graceful --timeout 300")
    cmd(at(20, 41, 20), "chenli", "coreapp01", "hxctl status")
    close(at(20, 41, 55), "chenli", "coreapp01", 17, 2.4)
    login(at(20, 29, 44), "xujianing", "coreapp02", "coreadm")
    cmd(at(20, 30, 4), "xujianing", "coreapp02", "/opt/hxcore/bin/hxctl stop --graceful --timeout 300")
    cmd(at(20, 41, 30), "xujianing", "coreapp02", "tail -n 20 /var/log/hxcore/app.log")
    close(at(20, 42, 40), "xujianing", "coreapp02", 13, 1.8)
    # 何文斌 21:40：会话 BR-20261017-0033（命令清单与回放导出共用 lcb_util.dr_session_cmds）
    login(at(21, 40, 12), "hewenbin", "coredb01", "oracle")
    for h, m, s, c in dr_session_cmds()[:7]:
        cmd(at(h, m, s), "hewenbin", "coredb01", c)
    # 宋子轩查网络
    login(at(21, 58, 2), "songzixuan", "LCB-CORE-SW01", "songzixuan", "SSH")
    cmd(at(21, 59, 10), "songzixuan", "LCB-CORE-SW01", "display interface brief | include Vlanif")
    cmd(at(22, 0, 24), "songzixuan", "LCB-CORE-SW01", "display ip routing-table 10.12.64.0 24")
    cmd(at(22, 1, 40), "songzixuan", "LCB-CORE-SW01", "ping -c 3 10.12.64.11")
    close(at(22, 3, 5), "songzixuan", "LCB-CORE-SW01", 5, 0.6)
    # 何文斌继续切换（同会话 0033 的后半段命令）
    for h, m, s, c in dr_session_cmds()[7:]:
        cmd(at(h, m, s), "hewenbin", "coredb01", c)
    close(at(22, 13, 2), "hewenbin", "coredb01", 33, 5.1)
    # 何文斌核验灾备库数据
    login(at(22, 13, 44), "hewenbin", "coredb-drs", "oracle")
    cmd(at(22, 14, 20), "hewenbin", "coredb-drs", "sqlplus -s core_app/%s@//%s:1521/COREDB <<< 'select count(*) from core.acct_master;'" % (CRED["core_app"], core["db_scan"]))
    cmd(at(22, 20, 3), "hewenbin", "coredb-drs", "srvctl status database -d COREDR")
    cmd(at(22, 48, 15), "hewenbin", "coredb-drs", "sqlplus -s core_app/%s@//%s:1521/COREDB <<< 'select count(*) from core.acct_master;' # 复核：账务验证抽样前核对总数" % (CRED["core_app"], core["db_scan"]))
    close(at(22, 50, 31), "hewenbin", "coredb-drs", 37, 3.2)
    # 许嘉宁起灾备应用
    login(at(22, 14, 50), "xujianing", "coreapp-dr1", "coreadm")
    cmd(at(22, 15, 55), "xujianing", "coreapp-dr1", "/opt/hxcore/bin/hxctl start --env dr")
    cmd(at(22, 31, 4), "xujianing", "coreapp-dr1", "curl -s -o /dev/null -w '%{http_code}' http://10.12.64.21:8080/core/health")
    login(at(22, 17, 30), "xujianing", "coreapp-dr2", "coreadm")
    cmd(at(22, 18, 1), "xujianing", "coreapp-dr2", "/opt/hxcore/bin/hxctl start --env dr")
    close(at(22, 52, 10), "xujianing", "coreapp-dr1", 37, 2.9)
    close(at(22, 52, 14), "xujianing", "coreapp-dr2", 35, 2.2)
    # 蒋鹏切换支付前置
    login(at(22, 24, 33), "jiangpeng", "payfe01", "payops")
    cmd(at(22, 25, 12), "jiangpeng", "payfe01", "vi /opt/payfe/conf/core-endpoint.properties")
    cmd(at(22, 27, 40), "jiangpeng", "payfe01", "/opt/payfe/bin/payfe-reload.sh core-endpoint")
    cmd(at(22, 28, 5), "jiangpeng", "payfe01", "curl -s -u payfe_mq:%s http://10.12.30.21:8161/admin/queues.jsp | grep -c PAYFE" % CRED["payfe_mq"])
    cmd(at(22, 41, 10), "jiangpeng", "payfe01", "tail -f /var/log/payfe/cnaps.log")
    close(at(23, 15, 8), "jiangpeng", "payfe01", 51, 4.0)
    # 罗晨用自己的实名账号登录网银应用节点做演练保障（nginx 探活）
    login(at(22, 45, 11), "luochen", "ebank-app-03", "luochen")
    cmd(at(22, 46, 4), "luochen", "ebank-app-03", "curl -s -o /dev/null -w '%{http_code}' http://10.12.50.21:8080/health")
    cmd(at(22, 46, 30), "luochen", "ebank-app-03", "sudo systemctl status nginx | head -n 5")
    cmd(at(22, 51, 22), "luochen", "ebank-app-03", "tail -n 30 /var/log/nginx/ebank-access.log")
    close(at(22, 58, 40), "luochen", "ebank-app-03", 13, 1.1)
    # 冯晓东查看 IPS 控制台（web 会话）
    login(at(23, 2, 18), "fengxiaodong", "fw-dmz01", "fwadmin", "WEB")
    cmd(at(23, 3, 2), "fengxiaodong", "fw-dmz01", "查看 IPS 告警列表（页面操作：筛选当日 alert 级别）")
    close(at(23, 6, 44), "fengxiaodong", "fw-dmz01", 4, 0.3)
    # 演练结束后的巡检与值班交接
    login(at(0, 35, 22, 18), "chenli", "coreapp-dr1", "coreadm")
    cmd(at(0, 36, 8, 18), "chenli", "coreapp-dr1", "hxctl status")
    cmd(at(0, 41, 30, 18), "chenli", "coreapp-dr1", "crontab -l | grep hxbatch")
    close(at(0, 44, 2, 18), "chenli", "coreapp-dr1", 9, 0.8)
    login(at(1, 12, 40, 18), "xujianing", "coreapp-dr2", "coreadm")
    cmd(at(1, 13, 22, 18), "xujianing", "coreapp-dr2", "hxctl status")
    cmd(at(1, 18, 5, 18), "xujianing", "coreapp-dr2", "df -h /data")
    close(at(1, 20, 44, 18), "xujianing", "coreapp-dr2", 8, 0.7)
    login(at(2, 40, 10, 18), "jiangpeng", "payfe01", "payops")
    cmd(at(2, 41, 2, 18), "jiangpeng", "payfe01", "tail -n 100 /var/log/payfe/cnaps.log | grep -c WARN")
    cmd(at(2, 44, 36, 18), "jiangpeng", "payfe01", "df -h /data/queue")
    close(at(2, 46, 30, 18), "jiangpeng", "payfe01", 6, 0.5)
    login(at(4, 22, 18, 18), "songzixuan", "LCB-CORE-SW01", "songzixuan", "SSH")
    cmd(at(4, 23, 4, 18), "songzixuan", "LCB-CORE-SW01", "display interface brief | include Vlanif")
    cmd(at(4, 25, 40, 18), "songzixuan", "LCB-CORE-SW01", "display cpu-usage")
    close(at(4, 26, 58, 18), "songzixuan", "LCB-CORE-SW01", 4, 0.4)
    login(at(5, 30, 44, 18), "fengxiaodong", "fw-dmz01", "fwadmin", "WEB")
    cmd(at(5, 31, 30, 18), "fengxiaodong", "fw-dmz01", "查看当日告警汇总（页面操作：导出 alert 列表）")
    close(at(5, 34, 12, 18), "fengxiaodong", "fw-dmz01", 3, 0.3)

    def idle(t, i):
        return (t, "INFO", "heartbeat", "堡垒机节点 bastion01 在线会话 %d 资源池可用 %d/214 录像存储 %.1f%% 回放索引写入 %d KB/s" % (
            rng.randrange(2, 7), 214 - rng.randrange(0, 4), 61 + i * 0.012, rng.randrange(180, 920)))
    recs += periodic(rng, at(20, 3), at(23, 58), 440, 520, idle)
    # 回切（10-18）
    login(at(6, 5, 12, 18), "hewenbin", "coredb-drs", "oracle")
    cmd(at(6, 8, 30, 18), "hewenbin", "coredb-drs", "dgmgrl sys/%s@COREDR 'switchover to COREDB'" % CRED["core_sys"])
    cmd(at(6, 55, 20, 18), "hewenbin", "coredb-drs", "dgmgrl sys/%s@COREDB 'show configuration'" % CRED["core_sys"])
    close(at(6, 56, 40, 18), "hewenbin", "coredb-drs", 51, 4.6)
    login(at(6, 52, 5, 18), "chenli", "coreapp01", "coreadm")
    cmd(at(6, 53, 40, 18), "chenli", "coreapp01", "/opt/hxcore/bin/hxctl start --env prod")
    cmd(at(7, 5, 2, 18), "chenli", "coreapp01", "hxctl status")
    close(at(7, 9, 44, 18), "chenli", "coreapp01", 17, 1.6)
    login(at(7, 16, 30, 18), "gaoming", "branch-prn-01", "lcbteller", "RDP")
    cmd(at(7, 18, 12, 18), "gaoming", "branch-prn-01", "回切后巡检 8 家网点打印映射共享（页面操作：逐台远程查看）")
    cmd(at(7, 26, 40, 18), "gaoming", "branch-prn-01", "重连城东支行终端的 fs01 网点共享映射（net use S:）")
    close(at(7, 31, 8, 18), "gaoming", "branch-prn-01", 15, 5.2)
    login(at(7, 36, 12, 18), "xujianing", "coreapp02", "coreadm")
    cmd(at(7, 37, 30, 18), "xujianing", "coreapp02", "hxctl status")
    cmd(at(7, 42, 20, 18), "xujianing", "coreapp02", "tail -n 50 /var/log/hxcore/app.log")
    close(at(7, 44, 46, 18), "xujianing", "coreapp02", 8, 0.9)
    login(at(7, 48, 30, 18), "luochen", "ebank-app-03", "luochen")
    cmd(at(7, 49, 12, 18), "luochen", "ebank-app-03", "curl -s -o /dev/null -w '%{http_code}' http://10.12.50.21:8080/health")
    cmd(at(7, 52, 44, 18), "luochen", "ebank-app-03", "sudo systemctl status nginx | head -n 5")
    close(at(7, 55, 2, 18), "luochen", "ebank-app-03", 7, 0.6)
    login(at(8, 6, 40, 18), "jiangpeng", "payfe01", "payops")
    cmd(at(8, 7, 32, 18), "jiangpeng", "payfe01", "payfe-ctl channel list --state UP")
    cmd(at(8, 12, 6, 18), "jiangpeng", "payfe01", "grep -c '回切' /var/log/payfe/cnaps.log")
    close(at(8, 14, 40, 18), "jiangpeng", "payfe01", 8, 0.7)
    login(at(8, 22, 18, 18), "hewenbin", "coredb01", "oracle")
    cmd(at(8, 23, 4, 18), "hewenbin", "coredb01", "sqlplus / as sysdba <<< 'select open_mode, database_role from v$database;'")
    cmd(at(8, 28, 40, 18), "hewenbin", "coredb01", "dgmgrl sys/%s@COREDB 'show configuration'" % CRED["core_sys"])
    close(at(8, 31, 26, 18), "hewenbin", "coredb01", 9, 0.8)
    login(at(8, 42, 10, 18), "songzixuan", "LCB-WAN-RTR01", "songzixuan", "SSH")
    cmd(at(8, 43, 2, 18), "songzixuan", "LCB-WAN-RTR01", "display ip routing-table 10.12.120.0 24")
    cmd(at(8, 46, 40, 18), "songzixuan", "LCB-WAN-RTR01", "display ntp-service status")
    close(at(8, 48, 22, 18), "songzixuan", "LCB-WAN-RTR01", 6, 0.5)
    recs += periodic(rng, at(7, 34, 0, 18), at(9, 56, 0, 18), 460, 540, idle)
    art = T.write_log(finish(recs), fmt="{ts} {level:<5} [{source}] {message}")
    pl = [P("credential", CRED["core_sys"], "21:43:10 hewenbin 命令行 sqlplus", "核心库 SYS 口令"),
          P("credential", CRED["core_app"], "22:14:20 与 22:48:15 hewenbin 命令行"),
          P("credential", CRED["payfe_mq"], "22:28:05 jiangpeng 命令行 curl -u", "支付前置 MQ 账号口令，与 mq.properties / channel-config 一致"),
          P("account", "sys", "命令行 sqlplus"), P("account", "payfe_mq", "22:28:05 curl -u 账号"),
          P("account", "hewenbin", "审计用户"), P("account", "luochen", "22:45:11 会话账号（实名）"),
          P("host", core["db_scan"], "命令行 sqlplus"),
          P("ip", "10.12.100.63", "hewenbin 来源"), P("ip", "10.12.64.11", "宋子轩 ping 命令"), P("host", "LCB-CORE-SW01", "资源名"),
          P("url", "http://10.12.30.21:8161/admin/queues.jsp", "22:28:05 MQ 管理台地址")]
    return Res(art, pl)


# ======================================================================= 支付前置大小额通道日志
@gen("日志/payfe-cnaps_20261017.log")
def _payfe_log(path):
    rng = R(path)
    recs = []
    seq = [0]
    peers = ["313571000013", "322581000028", "313501000046", "314581000052"]

    def msg_flow(t, i):
        seq[0] += 1
        kind = rng.choice(["beps.121", "beps.121", "beps.81", "netcc.201"])
        amt = round(rng.uniform(5, 49999), 2)
        d = rng.choice(["SEND", "RECV"])
        return (t, "INFO", "cnaps-gw", "%s %s msgId=LCB20261017%06d type=%s amt=%.2f peer=%s status=%s elapsed=%dms" % (
            d, "OK", seq[0], kind, amt, rng.choice(peers), rng.choice(["ACCP", "ACCP", "ACCP", "PEND"]), rng.randrange(80, 640)))
    recs += periodic(rng, at(20, 0), at(20, 41), 26, 60, msg_flow)
    recs += [
        (at(20, 0, 1), "INFO", "cnaps-gw", "payfe 通道服务运行中，MQ broker tcp://10.12.30.21:61616 连接正常"),
        (at(20, 0, 4), "INFO", "hvps", "HVPS 通道状态=非工作日关闭（10 月 17 日为周六），接口健康检查返回 SHUTDOWN，符合周末停运安排"),
        (at(20, 16, 30), "INFO", "netcc", "网联通道对账文件 N20261017 已拉取，笔数 12,884，金额合计对平"),
        (at(20, 30, 31), "INFO", "cnaps-gw", "收到核心停止通知（计划内演练 20:30 起停联机），停止接收新的实时贷记报文，仅处理回执"),
        (at(20, 41, 35), "WARN", "cnaps-gw", "核心记账接口不可用（Connection refused 10.12.10.11:8080），实时报文转入待处理队列"),
        (at(20, 41, 37), "WARN", "cnaps-gw", "待处理队列深度 3"),
        (at(20, 43, 2), "INFO", "cnaps-gw", "BEPS 通道维持与清算平台的会话，入账类报文转队列，查询类直接应答“系统维护中”"),
        (at(21, 30, 1), "INFO", "mq", "MQ 连接保活 url=tcp://payfe_mq:PayMq#2026q4@10.12.30.21:61616 状态=CONNECTED"),
        (at(21, 58, 12), "WARN", "cnaps-gw", "待处理队列深度 21，对手行 313571000013 询问状态，已按演练窗口话术回复“系统维护中”"),
        (at(22, 5, 8), "INFO", "mq", "MQ 连接保活：生产者发送速率降至 0，消费者保持监听 queue=PAYFE.CNAPS.IN")]
    recs += periodic(rng, at(20, 42), at(22, 23), 95, 150, lambda t, i: (t, "WARN", "cnaps-gw", "入账报文转入待处理队列 msgId=LCB20261017%06d type=beps.121 queue_depth=%d" % (
        seq[0] + 1 + i, 3 + i)))
    recs += [(at(22, 24, 40), "INFO", "cfg", "core-endpoint 修改：http://10.12.10.11:8080 -> http://10.12.64.21:8080 操作人 jiangpeng（堡垒机会话 BR-20261017-0038）"),
             (at(22, 27, 45), "INFO", "cfg", "core-endpoint 重新加载完成，切换到灾备核心节点"),
             (at(22, 28, 3), "INFO", "cnaps-gw", "探测灾备核心 http://10.12.64.21:8080/core/health 200，恢复处理待处理队列 37 笔"),
             (at(22, 28, 22), "INFO", "cnaps-gw", "待处理队列清空，累计补入账 37 笔，无失败")]
    recs += periodic(rng, at(22, 28, 30), at(0, 58, 0, 18), 40, 90, msg_flow)
    # MQ 重连
    for t in (at(23, 2, 11), at(23, 47, 30), at(0, 21, 5, 18)):
        recs.append((t, "WARN", "mq", "MQ 心跳超时，尝试重连 url=tcp://payfe_mq:PayMq#2026q4@10.12.30.21:61616 第 1 次"))
        recs.append((t + dt.timedelta(seconds=3), "INFO", "mq", "MQ 重连成功，消费者恢复 queue=PAYFE.CNAPS.OUT"))
    recs += [(at(23, 6, 45), "INFO", "cnaps-gw", "支付类验证：灾备核心下 BEPS 联调测试报文 LCB20261017001 入账成功（对应核心验证记录 23:06）"),
             (at(23, 20, 0), "INFO", "cnaps-gw", "对手行发起测试报文 TEST-BEPS-0001，已应答"),
             (at(0, 40, 10, 18), "INFO", "cnaps-gw", "日终对账：本日 HVPS 收发 0 笔（非工作日通道关闭）、BEPS %d 笔、网联 %d 笔，与清算平台对账差异 0" % (
                 rng.randrange(1800, 2400), rng.randrange(11000, 14000))),
             (at(1, 15, 26, 18), "INFO", "hvps", "HVPS 通道继续处于周末关闭状态，下一次开放时间为周一 08:30（国家法定工作日）"),
             (at(6, 12, 3, 18), "INFO", "cfg", "core-endpoint 修改：http://10.12.64.21:8080 -> http://10.12.10.11:8080（回切）操作人 jiangpeng"),
             (at(7, 12, 30, 18), "INFO", "cnaps-gw", "回切完成，探测主核心 200，通道恢复正常")]
    recs += periodic(rng, at(7, 13), at(9, 58), 40, 95, msg_flow)
    art = T.write_log(finish(recs), fmt="{ts} {level:<5} [{source}] {message}")
    pl = [P("credential", "PayMq#2026q4", "MQ 保活与重连日志中的连接串"), P("account", "payfe_mq", "MQ 连接串"),
          P("connection_string", "tcp://payfe_mq:PayMq#2026q4@10.12.30.21:61616", "MQ 保活日志"),
          P("ip", "10.12.30.21", "MQ 连接串"), P("ip", "10.12.64.21", "core-endpoint 修改"), P("ip", "10.12.10.11", "core-endpoint 修改"),
          P("account", "jiangpeng", "core-endpoint 修改操作人"), P("business_system", "网联", "通道状态日志")]
    return Res(art, pl)


# ======================================================================= 互联网 DMZ 防火墙 syslog
@gen("日志/fw-dmz01_20261017.log")
def _fw_log(path):
    rng = R(path)
    recs = []
    vpn_users = [("chenli", "203.0.113.77", 24), ("hewenbin", "198.51.100.88", 41), ("luochen", "203.0.113.91", 33),
                 ("jiangpeng", "198.51.100.64", 18), ("tangyue", "203.0.113.65", 22)]

    def kv(**k):
        return " ".join('%s=%s' % (a, ('"%s"' % b) if isinstance(b, str) else b) for a, b in k.items())

    def traffic(t, i):
        src = "203.0.113.%d" % rng.randrange(100, 250)
        svc = rng.choice([("443", "HTTPS"), ("443", "HTTPS"), ("8543", "TCP/8543"), ("995", "POP3S"), ("53", "DNS")])
        dst = "203.0.113.21" if svc[0] in ("443", "8543") else ("203.0.113.12" if svc[0] == "995" else "203.0.113.2")
        return (t, "INFO", "traffic", kv(type="traffic", subtype="forward", srcip=src, dstip=dst, dstport=svc[0], proto=6,
                                         action="accept", policyid=11, service=svc[1], sentbyte=rng.randrange(900, 90000),
                                         rcvdbyte=rng.randrange(2000, 400000)))
    recs += periodic(rng, at(20, 1), at(23, 58), 260, 340, traffic)
    recs += periodic(rng, at(0, 2, 0, 18), at(5, 58, 0, 18), 640, 760, traffic)
    recs += periodic(rng, at(6, 2, 0, 18), at(9, 57, 0, 18), 240, 330, traffic)
    # ---- 值班运维 VPN 接入（每用户固定来源 IP 与隧道地址）
    for user, ip, tail in vpn_users[:4]:
        t = at(20, 10 + rng.randrange(0, 40), rng.randrange(0, 59))
        recs.append((t, "INFO", "vpn", kv(type="event", subtype="vpn", user=user, remip=ip, action="tunnel-up",
                                          tunnelip="10.12.240.%d" % tail, reason="login successful")))
    recs.append((at(21, 2, 40), "INFO", "vpn", kv(type="event", subtype="vpn", user="luochen", remip="203.0.113.91", action="tunnel-rekey",
                                                  tunnelip="10.12.240.33", reason="rekey completed, new sa created")))
    recs.append((at(22, 20, 14), "INFO", "vpn", kv(type="event", subtype="vpn", user="htmaint", remip="198.51.100.95", action="tunnel-up",
                                                   tunnelip="10.12.241.11", reason="wireguard peer handshake")))
    recs.append((at(22, 20, 15), "WARN", "policy", kv(type="traffic", subtype="forward", srcip="10.12.241.11", dstip="10.12.21.71", dstport=1433,
                                                      action="deny", policyid=0, msg="开放范围仅 10.12.31.0/24，此次访问被拒绝")))
    recs.append((at(22, 21, 2), "INFO", "policy", kv(type="traffic", subtype="forward", srcip="10.12.241.11", dstip="10.12.31.11", dstport=8443,
                                                     action="accept", policyid=26, service="TCP/8443", msg="厂商维护通道放行至 ATM 前置应用")))
    recs.append((at(22, 33, 0), "INFO", "vpn", kv(type="event", subtype="vpn", user="htmaint", remip="198.51.100.95", action="tunnel-down", duration=732)))
    recs.append((at(23, 41, 18), "INFO", "vpn", kv(type="event", subtype="vpn", user="hewenbin", remip="198.51.100.88", action="tunnel-down", duration=2105)))
    recs.append((at(21, 38, 22), "INFO", "vpn", kv(type="event", subtype="vpn", user="tangyue", remip="203.0.113.65", action="tunnel-up",
                                                   tunnelip="10.12.240.22", reason="login successful")))
    recs.append((at(22, 35, 6), "INFO", "vpn", kv(type="event", subtype="vpn", user="tangyue", remip="203.0.113.65", action="tunnel-down", duration=3410)))
    recs.append((at(23, 58, 41), "INFO", "vpn", kv(type="event", subtype="vpn", user="chenli", remip="203.0.113.77", action="tunnel-down", duration=13485)))
    # ---- 端口扫描与拦截事件（不规则源与端口）
    t0 = at(23, 12, rng.randrange(0, 40))
    for k in range(8):
        t0 = t0 + dt.timedelta(seconds=rng.randrange(45, 220), milliseconds=rng.randrange(0, 900))
        recs.append((t0, "WARN", "ips", kv(type="utm", subtype="ips", severity="low", srcip="192.0.2.19", dstip="203.0.113.21",
                                           attack="TCP.Scan.Port", dstport=rng.choice(["22", "23", "8080", "8443", "3306", "1433", "6379", "9201"]),
                                           count=1, action="detected")))
    recs += [
        (at(23, 28, 14), "ALERT", "ips", kv(type="utm", subtype="ips", severity="high", srcip="192.0.2.19", dstip="203.0.113.21",
                                            attack="TCP.Scan.Port", count=96, action="blocked")),
        (at(23, 28, 15), "INFO", "policy", kv(type="event", subtype="system", action="add-ban", srcip="192.0.2.19", duration=3600, reason="ips-auto-ban")),
        (at(21, 47, 3), "WARN", "policy", kv(type="traffic", subtype="forward", srcip="10.12.100.66", dstip="203.0.113.41", dstport=8443,
                                             action="deny", policyid=0, msg="办公网直达网联生产地址未授权，拒绝并提醒走支付前置通道")),
        (at(22, 8, 27), "WARN", "policy", kv(type="traffic", subtype="forward", srcip="203.0.113.176", dstip="203.0.113.22", dstport=8080,
                                             action="deny", policyid=0, msg="企业网银管理端口不对互联网开放，拒绝扫描来源")),
        (at(6, 32, 45, 18), "INFO", "vpn", kv(type="event", subtype="vpn", user="luochen", remip="203.0.113.91", action="tunnel-up",
                                              tunnelip="10.12.240.33", reason="login successful")),
        (at(7, 42, 8, 18), "INFO", "vpn", kv(type="event", subtype="vpn", user="luochen", remip="203.0.113.91", action="tunnel-down", duration=4183))]
    # ---- 外部爆破（不规则间隔、多源多账号，最终被 IPS 阻断）
    attackers = ["192.0.2.77", "192.0.2.131", "198.51.100.171", "203.0.113.205", "192.0.2.19", "198.51.100.203"]
    t = at(21, 6, rng.randrange(0, 40))
    for k in range(26):
        t = t + dt.timedelta(seconds=rng.randrange(90, 640), milliseconds=rng.randrange(0, 900))
        ip = attackers[k % len(attackers)] if k < 18 else rng.choice(attackers)
        user = rng.choice(["admin", "fwadmin", "root", "administrator", "test", "oracle"])
        recs.append((t, "WARN", "auth", kv(type="event", subtype="system", level="alert", action="login", status="failed", srcip=ip,
                                           user=user, method="ssh", reason="passwd_invalid")))
    recs.append((at(22, 58, 3), "WARN", "auth", kv(type="event", subtype="system", level="alert", action="login", status="blocked",
                                                   srcip="198.51.100.171", user="admin", method="ssh", reason="ip_blacklist")))
    recs += [
        (at(23, 4, 10), "ALERT", "ips", kv(type="utm", subtype="ips", severity="high", srcip="192.0.2.77", dstip="203.0.113.21",
                                           attack="SSH.Bruteforce.Login.Attempt", count=34, action="blocked")),
        (at(23, 4, 11), "INFO", "policy", kv(type="event", subtype="system", action="add-ban", srcip="192.0.2.77", duration=3600, reason="ips-auto-ban")),
        (at(23, 4, 26), "ALERT", "ips", kv(type="utm", subtype="ips", severity="medium", srcip="192.0.2.131", dstip="203.0.113.21",
                                           attack="TCP.Scan.Port", dstport="22-1024", count=142, action="detected")),
        (at(23, 9, 2), "WARN", "ips", kv(type="utm", subtype="ips", severity="medium", srcip="203.0.113.205", dstip="203.0.113.21",
                                         attack="HTTP.SQL_Injection.Union", uri="/mbank/api/login", action="reset")),
        (at(23, 9, 3), "INFO", "policy", kv(type="event", subtype="system", action="add-ban", srcip="203.0.113.205", duration=1800, reason="ips-auto-ban")),
        # ---- 管理员登录与配置变更
        (at(22, 40, 33), "INFO", "auth", kv(type="event", subtype="system", action="login", status="success", srcip="10.12.1.20", user="fwadmin",
                                            method="https", msg="Administrator fwadmin logged in successfully from https(10.12.1.20)")),
        (at(22, 51, 9), "INFO", "config", kv(type="event", subtype="system", action="Edit", cfgpath="firewall.policy", cfgobj="21", user="fwadmin",
                                             msg="Edit firewall.policy 21（演练期间临时放通灾备 10.12.64.0/24 访问）")),
        (at(22, 51, 31), "INFO", "config", kv(type="event", subtype="system", action="Edit", cfgpath="firewall.policy", cfgobj="26", user="fwadmin",
                                              msg="Edit firewall.policy 26（恒通维护通道 10.12.241.11 -> 10.12.31.11:8443 保持原策略不变）")),
        (at(23, 7, 2), "INFO", "auth", kv(type="event", subtype="system", action="logout", srcip="10.12.1.20", user="fwadmin", msg="fwadmin logged out")),
        (at(6, 20, 41, 18), "INFO", "config", kv(type="event", subtype="system", action="Delete", cfgpath="firewall.policy", cfgobj="21", user="fwadmin",
                                                 msg="回切后删除临时策略 21")),
        (at(6, 21, 3, 18), "INFO", "auth", kv(type="event", subtype="system", action="login", status="success", srcip="10.12.1.20", user="fwadmin",
                                              method="https", msg="Administrator fwadmin logged in successfully from https(10.12.1.20)")),
        # ---- 周末夜间杂项事件
        (at(20, 26, 12), "WARN", "policy", kv(type="traffic", subtype="forward", srcip="203.0.113.176", dstip="203.0.113.21", dstport=25,
                                              action="deny", policyid=0, msg="对外 SMTP 未开放，拒绝投递尝试")),
        (at(21, 34, 55), "INFO", "ha", kv(type="event", subtype="system", subsubtype="ha", msg="HA 心跳正常，主备同步状态 up，切换次数 0")),
        (at(0, 6, 40, 18), "WARN", "traffic", kv(type="traffic", subtype="forward", srcip="203.0.113.121", dstip="203.0.113.21", dstport=443,
                                                 action="accept", policyid=11, sessions=412, msg="单源并发连接偏高，已记录观察"))]
    for k in range(6):
        recs.append((at(0, 12 + k * 47, rng.randrange(0, 59), 18), "INFO", "resource",
                     kv(type="event", subtype="system", cpu=rng.randrange(18, 44), mem=rng.randrange(38, 52), sessions=rng.randrange(600, 1400))))
    recs += [(at(8, 1, 12, 18), "WARN", "traffic", kv(type="traffic", subtype="forward", srcip="203.0.113.144", dstip="203.0.113.21", dstport=443,
                                                      action="accept", policyid=11, sessions=1820, msg="手机银行活动推送带来并发连接增加，会话数 1820/6000")),
             (at(8, 2, 0, 18), "INFO", "ddos", kv(type="utm", subtype="dos", policy="DoS-Policy-3", status="clear", msg="连接数回落到基线以内"))]
    for k in range(4):
        recs.append((at(8, 6 + k * 21, rng.randrange(0, 59), 18), "INFO", "resource",
                     kv(type="event", subtype="system", cpu=rng.randrange(28, 61), mem=rng.randrange(42, 63), sessions=rng.randrange(1500, 3600))))
    art = T.write_log(finish(recs), fmt="{ts} LCB-FW-DMZ01 {level} {source}: {message}", ts_format="%b %d %H:%M:%S", millis=False)
    pl = [P("account", "htmaint", "22:20:14 VPN 登录"), P("account", "fwadmin", "管理员登录与配置变更"),
          P("ip", "192.0.2.77", "IPS 告警攻击源"), P("ip", "198.51.100.95", "htmaint 来源"), P("ip", "10.12.241.11", "隧道地址"),
          P("account", "chenli", "VPN 登录"), P("ip", "203.0.113.21", "目的地址"), P("host", "LCB-FW-DMZ01", "日志主机名"),
          P("ip", "10.12.21.71", "被拒绝访问的目的地址")]
    return Res(art, pl)


# ======================================================================= ATM 监控日志
def _atm_customers():
    """持卡人样本：姓名与卡号一一对应（14 人，姓名去重）。"""
    seen, out = set(), []
    for c in PF.customers("atm_monitor", 24):
        if c["name"] in seen:
            continue
        seen.add(c["name"])
        out.append(c)
        if len(out) >= 14:
            break
    return out


@gen("日志/atmp-monitor_20261017.log")
def _atm_log(path):
    rng = R(path)
    cs = _atm_customers()
    terms = [PF.ATMS[no]["tid"] for no in sorted(PF.ATMS)][::3]         # 20 台样本终端（与台账同一映射）
    recs = []
    idx = [0]

    def txn(t, ok=True, i=None):
        j = idx[0] if i is None else i
        idx[0] += 1
        c = cs[j % len(cs)]
        term = terms[j % len(terms)]
        if not ok:
            code = rng.choice(["91", "91", "EF", "05"])
            if rng.random() < 0.7:
                return (t, "WARN", "txn", "%s 取款 %d 元 卡号 %s 持卡人 %s 响应码 %s（核心不可用，已提示客户稍后重试）耗时 %dms" % (
                    term, rng.choice([100, 200, 500, 1000]), c["card"], c["name"], code, rng.randrange(420, 3000)))
            return (t, "WARN", "txn", "%s 查询余额 卡号 %s 响应码 %s（核心不可用）" % (term, c["card"], code))
        if rng.random() < 0.62:
            amt = rng.choice([100, 200, 300, 500, 1000, 2000])
            return (t, "INFO", "txn", "%s 取款 %d 元 卡号 %s 持卡人 %s 响应码 00 耗时 %dms" % (
                term, amt, c["card"], c["name"], rng.randrange(900, 3200)))
        if rng.random() < 0.5:
            return (t, "INFO", "txn", "%s 查询余额 卡号 %s 响应码 00" % (term, c["card"]))
        return (t, "INFO", "txn", "%s 存款 %d 元 卡号 %s 持卡人 %s 响应码 00 耗时 %dms" % (
            term, rng.choice([500, 1000, 2000, 5000]), c["card"], c["name"], rng.randrange(1100, 3600)))
    # ---- 20:00-20:41 正常交易
    recs += periodic(rng, at(20, 0), at(20, 41), 42, 95, lambda t, i: txn(t))
    # ---- 20:41 核心停止：前置探测失败，进入“核心不可用”
    recs += [(at(20, 41, 36), "WARN", "front", "核心记账接口连接被拒（10.12.10.11:8080），重试 3 次失败，ATM 前置进入“核心不可用”模式（计划内演练）"),
             (at(20, 41, 40), "INFO", "front", "向 58 台终端下发“暂停服务”屏幕通知，成功 58 台")]
    recs += periodic(rng, at(20, 42), at(22, 30), 210, 300, lambda t, i: txn(t, ok=False))
    for k, term in enumerate(terms[:8]):
        recs.append((at(20, 42, 20 + k * 40), "INFO", "heartbeat", "%s 心跳正常，当前状态 OUT_OF_SERVICE（暂停服务，计划内）" % term))
    recs += [(at(22, 12, 3), "ALERT", "link", "LCB-ATM1017 与前置机连接中断，最后心跳 22:11:42，疑似网点线路抖动"),
             (at(22, 12, 4), "ALERT", "link", "%s 与前置机连接中断，最后心跳 22:11:46" % PF.ATMS[1022]["tid"]),
             (at(22, 13, 40), "INFO", "link", "LCB-ATM1017 重新建立连接"),
             (at(22, 14, 1), "WARN", "card", "%s 吞卡 卡号 %s 持卡人 %s 原因 通讯中断时卡片未退出，已回收" % (
                 PF.ATMS[1022]["tid"], cs[3]["card"], cs[3]["name"])),
             (at(22, 36, 12), "INFO", "front", "探测灾备核心 10.12.64.21:8080 成功，ATM 前置切换记账通道"),
             (at(22, 38, 50), "INFO", "front", "向终端下发“恢复服务”通知，成功 58 台，其中 %s 因吞卡箱满保持暂停" % PF.ATMS[1022]["tid"]),
             (at(22, 41, 9), "INFO", "maint", "维护登录 账号 htmaint 来源 10.12.241.11 认证失败（口令错误）"),
             (at(22, 41, 27), "INFO", "maint", "维护登录 账号 htmaint 口令 %s 来源 10.12.241.11 认证成功，会话 MS-20261017-0007" % CRED["atm_vendor"]),
             (at(22, 55, 40), "INFO", "maint", "维护会话 MS-20261017-0007 结束，操作：查看 %s 钞箱状态、清除吞卡箱计数" % PF.ATMS[1022]["tid"]),
             (at(22, 56, 2), "INFO", "front", "%s 恢复服务" % PF.ATMS[1022]["tid"])]
    # ---- 22:38 恢复后的交易（周六夜间量小）
    recs += periodic(rng, at(22, 40), at(23, 58), 95, 190, lambda t, i: txn(t))
    recs += periodic(rng, at(0, 2, 0, 18), at(5, 58, 0, 18), 330, 430, lambda t, i: txn(t))
    recs += [(at(6, 10, 15, 18), "WARN", "front", "核心切换（回切）开始，ATM 前置暂停交易"),
             (at(6, 10, 18, 18), "INFO", "front", "向 58 台终端下发“暂停服务”通知，成功 58 台"),
             (at(7, 8, 20, 18), "INFO", "front", "探测主核心 10.12.10.11:8080 成功，ATM 前置恢复记账通道"),
             (at(7, 12, 40, 18), "INFO", "front", "向终端下发“恢复服务”通知，成功 58 台")]
    recs += periodic(rng, at(7, 14, 0, 18), at(9, 57, 0, 18), 30, 80, lambda t, i: txn(t))
    for k in range(4):
        recs.append((at(8, 20 + k * 20, 3, 18), "WARN", "cash", "%s 钞箱余额 %d%% 低于 15%% 阈值，已通知押运调度" % (
            rng.choice(terms), rng.randrange(8, 14))))
    art = T.write_log(finish(recs), fmt="{ts} {level:<5} [{source}] {message}")
    pl = [P("credential", CRED["atm_vendor"], "22:41:27 维护登录日志", "恒通 ATM 远程维护账号"), P("account", "htmaint", "维护登录日志"),
          P("ip", "10.12.241.11", "维护登录来源"), P("ip", "10.12.64.21", "探测灾备核心"),
          P("bank_card", cs[0]["card"], "取款交易"), P("person", cs[0]["name"], "取款交易"),
          P("bank_card", cs[3]["card"], "22:14:01 吞卡"), P("person", cs[3]["name"], "22:14:01 吞卡"),
          P("account", PF.ATMS[1022]["tid"], "link 告警终端号", "终端号，非主机名"), P("account", "LCB-ATM1017", "link 告警终端号", "终端号，非主机名")]
    return Res(art, pl)


# ======================================================================= 个人网银 Nginx 访问日志
@gen("日志/ebank-nginx-access_20261018.log")
def _nginx_log(path):
    rng = R(path)
    cs = PF.customers("nginx_legacy", 4)
    recs = []
    uas = ["Mozilla/5.0 (Linux; Android 13; M2102J2SC) AppleWebKit/537.36 Chrome/118.0 Mobile Safari/537.36",
           "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) AppleWebKit/605.1.15 Mobile/15E148",
           "LCBMobile/4.9 Android", "LCBMobile/5.0 iOS",
           "Mozilla/5.0 (Windows NT 10.0; Win64; x64) Chrome/118.0 Safari/537.36"]
    pages = ["/mobile/home", "/mobile/coupon/list", "/mobile/coupon/draw", "/mobile/finance/products", "/api/v3/account/summary",
             "/api/v3/message/unread", "/static/app.js", "/static/css/main.css", "/mobile/activity/1111"]

    def line(t, i):
        ip = "%s.%d" % (rng.choice(["203.0.113", "198.51.100", "192.0.2"]), rng.randrange(2, 254))
        page = rng.choice(pages)
        meth = "POST" if "draw" in page else "GET"
        st = rng.choice([200, 200, 200, 200, 304, 200, 502 if rng.random() < 0.02 else 200])
        return {"dt": t, "level": "INFO", "source": "access", "ip": ip, "message": "%s %s HTTP/1.1\" %d %d \"-\" \"%s\"" % (
            meth, page, st, rng.randrange(380, 52000), rng.choice(uas))}
    t, out = at(8, 0, 0, 18), []
    n = 0
    while t < at(9, 40, 0, 18):
        density = 3 if at(8, 0, 0, 18) <= t < at(8, 30, 0, 18) else 2
        for _ in range(density):
            n += 1
            out.append(line(t + dt.timedelta(milliseconds=rng.randrange(0, 900)), n))
        t += dt.timedelta(seconds=rng.randrange(1, 4))
    recs = out
    legacy = [(at(8, 3, 11, 18), "GET /mobile/legacy/login?mobile=%s&password=Zhang1990x&ver=4.2 HTTP/1.1\" 200 412 \"-\" \"LCBMobile/4.2 Android\"" % cs[0]["mobile"], "203.0.113.58"),
              (at(8, 7, 40, 18), "GET /mobile/legacy/login?mobile=%s&password=Li@88888888&ver=4.2 HTTP/1.1\" 200 412 \"-\" \"LCBMobile/4.2 Android\"" % cs[1]["mobile"], "198.51.100.120"),
              (at(8, 12, 5, 18), "GET /mobile/legacy/balance?token=lcbtk_7e2f41a9c05d8b36e1f7a2c94d03b8e5&acct=%s HTTP/1.1\" 200 233 \"-\" \"LCBMobile/4.2 Android\"" % cs[0]["card"], "203.0.113.58"),
              (at(8, 15, 22, 18), "GET /mobile/legacy/transfer?token=lcbtk_7e2f41a9c05d8b36e1f7a2c94d03b8e5&to=%s&amt=200.00 HTTP/1.1\" 200 198 \"-\" \"LCBMobile/4.2 Android\"" % cs[2]["card"], "203.0.113.58"),
              (at(8, 31, 48, 18), "GET /mobile/legacy/login?mobile=%s&password=Wang%%401234567&ver=4.2 HTTP/1.1\" 200 412 \"-\" \"LCBMobile/4.2 Android\"" % cs[3]["mobile"], "192.0.2.203"),
              (at(9, 2, 30, 18), "GET /internal/admin/status HTTP/1.1\" 403 146 \"-\" \"curl/7.76.1\"", "192.0.2.19"),
              (at(9, 2, 31, 18), "GET /internal/admin/status HTTP/1.1\" 200 58 \"-\" \"curl/7.76.1\"", "10.12.1.30")]
    for t, msg, ip in legacy:
        recs.append({"dt": t, "level": "INFO", "source": "access", "ip": ip, "message": msg})
    recs.append({"dt": at(8, 1, 12, 18), "level": "INFO", "source": "access", "ip": "203.0.113.144",
                 "message": "GET /api/v3/account/summary HTTP/1.1\" 504 160 \"-\" \"LCBMobile/5.0 iOS\" upstream=10.12.50.22:8080 urt=60.001"})
    recs.sort(key=lambda r: r["dt"])
    for r in recs:     # 与 ebank-nginx/nginx.conf 中的 log_format ebank 保持一致：去掉 ident 字段与 referer，补 rt / uct
        r["message"] = r["message"].replace(" \"-\" \"", " \"") + (" rt=%.3f uct=%.3f" % (rng.uniform(0.004, 0.35), rng.uniform(0.0, 0.004)) if "rt=" not in r["message"] else "")
    art = T.write_log(recs, fmt="{ip} [{ts}] \"{message}", ts_format="%d/%b/%Y:%H:%M:%S +0800", millis=False)
    pl = [P("credential", "Zhang1990x", "legacy/login 请求 URL 查询串"), P("credential", "Li@88888888", "legacy/login 请求 URL 查询串"),
          P("credential", "lcbtk_7e2f41a9c05d8b36e1f7a2c94d03b8e5", "legacy/balance 请求 URL 的 token"),
          P("phone", cs[0]["mobile"], "legacy/login 请求 URL"), P("phone", cs[1]["mobile"], "legacy/login 请求 URL"),
          P("bank_card", cs[0]["card"], "legacy/balance 请求 URL"),
          P("ip", "10.12.50.22", "504 请求的 upstream 字段"), P("ip", "10.12.1.30", "internal/admin 访问来源（监控平台，nginx.conf 允许）")]
    return Res(art, pl)
