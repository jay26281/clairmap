"""压缩包：zip（含加密、GBK 文件名、嵌套）、7z、rar、tar、tgz、gz、bz2、xz。每个包内的文件都是该场景下真实会打进包的资料。"""
from __future__ import annotations

import datetime as dt
import hashlib

from fmtkit import archive as A

import lcb_profile as PF
from lcb_core import R, Res, P, gen, people
from lcb_util import D, TM, dr_session_cmds, mob, who

CRED, ENC, S = PF.CRED, PF.ENC, PF.SYSTEMS
DOM, FULL = PF.DOM, PF.FULL


# ======================================================================= 核心系统交接资料（组 A）
@gen("压缩包/核心系统交接资料_20260928.zip")
def _core_handover_zip(path):
    core = S["CORE"]
    acct = ("核心系统账号交接清单　交出：白晓峰（衡信科技）　接收：许嘉宁　日期：2026-09-28\r\n"
            "--------------------------------------------------------------\r\n"
            "数据库\r\n  应用账号 core_app　口令 %s　连接 %s:1521/COREDB（RAC SCAN，业务侧一律走 SCAN）\r\n"
            "  监控只读 core_mon　口令 Mon#CoreRo2026　仅 v$ 视图与 dba_tablespace_usage_metrics\r\n"
            "调度与批量\r\n  hxbatch 调度器管理员 batchadm　口令 Hx#Batch2026　控制台 http://%s:8088/hxbatch\r\n"
            "应用节点\r\n  %s、%s　运维账号 coreadm（sudo 到 hxcore），root 登录已在 9 月 26 日关闭，只能经堡垒机提权\r\n"
            "说明：以上口令均为 9 月 26 日统一更换后的新值，旧值作废；口令库尚未同步，以本清单为准。\r\n" % (CRED["core_app"], core["db_scan"], core["app"][0], core["app"][0], core["app"][1]))
    sqlnet = ("# sqlnet.ora —— 核心应用节点客户端配置（HX-Core 5.2 交付默认 + 行方调整）\r\nNAMES.DIRECTORY_PATH = (TNSNAMES, EZCONNECT)\r\n"
              "SQLNET.EXPIRE_TIME = 10\r\nSQLNET.INBOUND_CONNECT_TIMEOUT = 60\r\nSQLNET.AUTHENTICATION_SERVICES = (NONE)\r\n"
              "TCP.CONNECT_TIMEOUT = 5\r\nSQLNET.ALLOWED_LOGON_VERSION_SERVER = 12\r\n")
    cron = ("# coreadm 的 crontab —— 交接前由白晓峰整理\r\nMAILTO=sysops@%s\r\n# 联机日志归档清理，每日 02:40\r\n40 2 * * * /opt/hxcore/bin/purge_archive.sh --keep 7 >> /var/log/hxcore/purge.log 2>&1\r\n"
            "# 批量作业前置检查，工作日 21:50\r\n50 21 * * 1-5 /opt/hxcore/bin/pre_batch_check.sh >> /var/log/hxcore/prebatch.log 2>&1\r\n"
            "# 向监控平台推送连接池指标，每 5 分钟\r\n*/5 * * * * /opt/hxcore/bin/pool_metric.sh %s 9100\r\n"
            "# 每周日 03:00 重建统计信息，窗口内禁止批量运行\r\n0 3 * * 0 /opt/hxcore/bin/gather_stats.sh COREDB core_app\r\n" % (DOM, PF.INFRA["monitor"]))
    note = ("交接资料说明\r\n本包由白晓峰 9 月 28 日 17:40 打包，随同交接文档放在运维共享盘。包含：账号清单、sqlnet.ora、crontab、各脚本说明。\r\n"
            "注意：账号清单只给许嘉宁与陈立阅读，打包后请及时删除本地副本。\r\n" + TM + "\r\n")
    art = A.zip_archive([A.entry("交接说明.txt", note), A.entry("账号清单.txt", acct), A.entry("conf/"), A.entry("conf/sqlnet.ora", sqlnet),
                         A.entry("conf/coreadm.crontab", cron)], dt=D(2026, 9, 28, 17, 40), comment="核心系统交接资料 " + TM)
    pl = [P("credential", CRED["core_app"], "账号清单.txt 数据库一节", "与交接文档批注一致"), P("credential", "Mon#CoreRo2026", "账号清单.txt"),
          P("credential", "Hx#Batch2026", "账号清单.txt"), P("account", "core_app", "账号清单.txt"), P("account", "batchadm", "账号清单.txt"),
          P("account", "coreadm", "账号清单.txt"), P("host", core["db_scan"], "账号清单.txt"), P("ip", core["app"][0], "账号清单.txt"), P("ip", core["app"][1], "账号清单.txt"),
          P("ip", PF.INFRA["monitor"], "conf/coreadm.crontab"), P("email", "sysops@" + DOM, "conf/coreadm.crontab")] + people(["白晓峰", "许嘉宁"], "账号清单.txt 抬头")
    return Res(art, pl)


# ======================================================================= 客户信息批量导出（ZipCrypto，口令在邮件里）
@gen("压缩包/客户信息批量导出_20261015.zip")
def _cust_zip(path):
    rng = R(path)
    cs = PF.customers("zip_export", 24)
    def csv(rows):
        return "客户号,姓名,身份证号,手机号,借记卡号,开户网点\r\n" + "".join("%s,%s,%s,%s,%s,%s\r\n" % (c["no"], c["name"], c["id_card"], c["mobile"], c["card"], c["branch"]) for c in rows)
    ents = [A.entry("使用说明.txt", "信用卡分期营销触达名单（城东支行 / 高新区支行）。仅限电话回访使用，回访结束后删除。申请人：程丽。\r\n" + TM + "\r\n", encrypt=False),
            A.entry("城东支行名单.csv", csv(cs[:12])), A.entry("高新区支行名单.csv", csv(cs[12:]))]
    art = A.encrypted_zip(ents, password=ENC["zip_export"], rng=rng, dt=D(2026, 10, 15, 14, 52))
    pl = []
    for i in (0, 5, 14, 20):
        c = cs[i]
        f = "城东支行名单.csv" if i < 12 else "高新区支行名单.csv"
        pl += [P("person", c["name"], f + "（加密条目）"), P("id_card", c["id_card"], f + "（加密条目）"), P("phone", c["mobile"], f + "（加密条目）"), P("bank_card", c["card"], f + "（加密条目）")]
    pl += [P("person", "程丽", "使用说明.txt"), P("organization", "城东支行", "使用说明.txt")]
    return Res(art, pl, password=ENC["zip_export"])


# ======================================================================= 城东支行上报材料（GBK 文件名）
@gen("压缩包/城东支行上报材料（GBK文件名）.zip")
def _gbk_zip(path):
    cs = PF.customers("gbk_zip", 5)
    ident = ("可疑交易补充材料——客户身份信息（城东支行）\r\n" + "".join("客户：%s　性别：%s　身份证号：%s　手机：%s　住址：%s\r\n" % (c["name"], c["gender"], c["id_card"], c["mobile"], c["addr"]) for c in cs)
             + "说明：以上五名客户均在 9 月内多次通过柜台和 ATM 办理 4.5 万元至 4.9 万元的现金存入，单日累计接近或超过 5 万元的，已按大额现金业务逐笔登记。\r\n" + TM + "\r\n")
    amounts = [45600, 47250, 48900, 45100, 46800, 47650, 44900, 48450]        # 不规则金额，均落在说明区间内
    cd_tellers = [t["no"] for t in PF.TELLERS if t["branch_no"] == "0102"][:4]   # 城东支行柜员
    teller_seq = [1, 3, 0, 2, 1, 3, 2, 0]
    cash = "登记日期,客户姓名,证件号码,业务类型,金额（元）,经办柜员,复核\r\n" + "".join(
        "2026-09-%02d,%s,%s,现金存入,%d,%s,网点主管\r\n" % (8 + i * 3, cs[i % 5]["name"], cs[i % 5]["id_card"], amounts[i],
                                                           cd_tellers[teller_seq[i]]) for i in range(8))
    note = "城东支行上报材料目录\r\n1. 客户身份信息；2. 大额现金登记；3. 网点现场影像调阅申请（另报）。\r\n上报人：谭秀兰　2026-10-22\r\n"
    ents = [A.entry("补充材料/"), A.entry("补充材料/客户身份信息.txt", ident.encode("gb18030")), A.entry("补充材料/大额现金登记.csv", cash.encode("gb18030"), comment="9 月登记"),
            A.entry("上报说明.txt", note.encode("gb18030"))]
    art = A.gbk_zip(ents, dt=D(2026, 10, 22, 16, 25), comment="城东支行 2026-10 可疑交易补充材料 " + TM)
    pl = []
    for c in cs:
        pl += [P("person", c["name"], "补充材料/客户身份信息.txt（GBK）"), P("id_card", c["id_card"], "补充材料/客户身份信息.txt（GBK）"), P("phone", c["mobile"], "补充材料/客户身份信息.txt（GBK）")]
    pl += [P("account", cd_tellers[0], "补充材料/大额现金登记.csv 经办柜员"), P("person", "谭秀兰", "上报说明.txt（GBK）"),
           P("organization", "城东支行", "上报说明.txt（GBK）")]
    return Res(art, pl)


# ======================================================================= 网银发布包（嵌套）
@gen("压缩包/网银版本发布包_v5.0.3.zip")
def _release_zip(path):
    eb = S["EBANK"]
    props = ("# 个人网银 5.0.3 生产配置（发布前由配置管理员导出）\nspring.datasource.url=jdbc:mysql://%s:3306/%s?useSSL=true\nspring.datasource.username=%s\nspring.datasource.password=%s\n"
             "spring.redis.host=10.12.50.31\nspring.redis.port=6379\nspring.redis.password=Redis#Ebank2026\nebank.session.timeout-minutes=15\nebank.otp.provider=sms\n"
             % (eb["db_hosts"][0], eb["db_name"], eb["db_user"], eb["db_pw"]))
    redis = "# redis.conf 节选（10.12.50.31）\nbind 10.12.50.31\nport 6379\nrequirepass Redis#Ebank2026\nmaxmemory 4gb\nmaxmemory-policy allkeys-lru\n"
    inner = [A.entry("application-prod.properties", props), A.entry("redis-excerpt.conf", redis), A.entry("校验说明.txt", "本包为 5.0.3 生产参数，由信息科技部配置管理员在发布窗口内导入，导入后立即删除。\n" + TM + "\n")]
    notes = ("个人网银 5.0.3 版本发布说明\n发布日期：2026-10-14 夜间窗口 23:00-02:00\n变更内容：\n1. 修复转账确认页在部分安卓机型上显示重复收款人姓名的问题；\n"
             "2. 登录页增加设备风险提示；\n3. 调整短信验证码有效期为 5 分钟。\n回退：保留 5.0.2 包 30 天，回退脚本见 rollback/ 目录。\n发布负责人：赵俊峰　审批：周振华\n")
    art = A.nested_zip(inner, depth=2, names=["生产配置包_v5.0.3.zip"], outer_entries=[A.entry("发布说明.txt", notes), A.entry("rollback/")], dt=D(2026, 10, 14, 21, 30))
    pl = [P("credential", eb["db_pw"], "生产配置包_v5.0.3.zip/application-prod.properties"), P("credential", "Redis#Ebank2026", "生产配置包_v5.0.3.zip（两个文件）"),
          P("account", eb["db_user"], "生产配置包_v5.0.3.zip/application-prod.properties"), P("ip", eb["db_hosts"][0], "生产配置包_v5.0.3.zip/application-prod.properties"),
          P("ip", "10.12.50.31", "生产配置包_v5.0.3.zip/redis-excerpt.conf"), P("business_system", "个人网银", "发布说明.txt"),
          P("connection_string", "jdbc:mysql://%s:3306/%s?useSSL=true" % (eb["db_hosts"][0], eb["db_name"]), "生产配置包_v5.0.3.zip/application-prod.properties")] + people(["赵俊峰", "周振华"], "发布说明.txt")
    return Res(art, pl)


# ======================================================================= 数据库客户端配置备份（7z）
@gen("压缩包/数据库配置备份_20261016.7z")
def _db_cfg_7z(path):
    core, loan = S["CORE"], S["LOAN"]
    tns = ("# DBA 工作站 tnsnames.ora 备份\nCOREDB =\n  (DESCRIPTION =\n    (ADDRESS = (PROTOCOL = TCP)(HOST = %s)(PORT = 1521))\n    (CONNECT_DATA = (SERVER = DEDICATED)(SERVICE_NAME = COREDB)))\n\n"
           "LOANDB =\n  (DESCRIPTION =\n    (ADDRESS = (PROTOCOL = TCP)(HOST = %s)(PORT = 1521))\n    (CONNECT_DATA = (SERVICE_NAME = LOANDB)))\n" % (core["db_scan"], loan["db_hosts"][0]))
    sqlnet = "SQLNET.EXPIRE_TIME = 10\nNAMES.DEFAULT_DOMAIN = %s\nSQLNET.WALLET_OVERRIDE = FALSE\n" % DOM
    pwf = ("# 常用库登录口令备忘（DBA 工作站本地，勿拷贝）\ncoredb  core_app  %s\nloandb  loan_app  %s\ncoredb  sys       %s   # 仅限应急\n"
           % (CRED["core_app"], loan["db_pw"], CRED["core_sys"]))
    art = A.seven_zip_py([A.entry("README.txt", "DBA 工作站数据库客户端配置备份，演练前一天由何文斌备份，演练后恢复。\n" + TM + "\n"), A.entry("tnsnames.ora", tns),
                          A.entry("sqlnet.ora", sqlnet), A.entry("dbpass.txt", pwf)], dt=D(2026, 10, 16, 18, 10))
    pl = [P("credential", CRED["core_app"], "dbpass.txt 第 2 行"), P("credential", loan["db_pw"], "dbpass.txt 第 3 行"), P("credential", CRED["core_sys"], "dbpass.txt 第 4 行"),
          P("account", "loan_app", "dbpass.txt"), P("account", "sys", "dbpass.txt"), P("host", core["db_scan"], "tnsnames.ora"), P("ip", loan["db_hosts"][0], "tnsnames.ora"),
          P("person", "何文斌", "README.txt")]
    return Res(art, pl)


# ======================================================================= ATM 电子日志（RAR）
@gen("压缩包/ATM电子日志打包_20261017.rar")
def _ej_rar(path):
    rng = R(path)
    cs = PF.customers("ej_cards", 16)
    def ej(term, rows):
        out = ["LCB %s 电子日志 日期 2026-10-17" % term, "------------------------------------------------------------"]
        for i, c in enumerate(rows):
            h, m = 8 + i * 2 % 10, 3 + i * 7 % 55
            if i % 5 == 3:
                out += ["%02d:%02d:%02d 卡号 %s 持卡人 %s 吞卡（密码连续错误 3 次）" % (h, m, 9 + i, c["card"], c["name"])]
            else:
                amt = rng.choice([200, 300, 500, 800, 1000, 2000])
                out += ["%02d:%02d:%02d 卡号 %s 持卡人 %s 取款 %d 元 出钞 %d 张 成功" % (h, m, 9 + i, c["card"], c["name"], amt, amt // 100)]
        out += ["本日交易 %d 笔，吞卡 %d 张。" % (len(rows), sum(1 for i in range(len(rows)) if i % 5 == 3)), TM]
        return "\r\n".join(out) + "\r\n"
    ents = [A.entry("ej_20261017/"), A.entry("ej_20261017/LCB-ATM1017.ej", ej("LCB-ATM1017", cs[:8])), A.entry("ej_20261017/LCB-ATM1022.ej", ej("LCB-ATM1022", cs[8:])),
            A.entry("回传说明.txt", "恒通自助现场工程师按谢玲要求回传 2026-10-17 夜间灾备演练期间两台异常终端的电子日志，用于核对吞卡与断连事件。\r\n")]
    art = A.rar_store(ents, dt=D(2026, 10, 18, 9, 20))
    pl = []
    for i in (0, 3, 9, 13):
        c = cs[i]
        f = "ej_20261017/LCB-ATM1017.ej" if i < 8 else "ej_20261017/LCB-ATM1022.ej"
        pl += [P("bank_card", c["card"], f), P("person", c["name"], f)]
    pl += [P("host", "LCB-ATM1017", "ej_20261017 目录"), P("host", "LCB-ATM1022", "ej_20261017 目录"), P("organization", "恒通自助", "回传说明.txt"), P("person", "谢玲", "回传说明.txt")]
    return Res(art, pl)


# ======================================================================= 支付前置配置备份（tar）
@gen("压缩包/payfe_conf_backup_20261016.tar")
def _payfe_tar(path):
    pf = S["PAYFE"]
    mq = ("# payfe 消息队列连接配置\nmq.broker.urls=tcp://10.12.30.21:61616,tcp://10.12.30.22:61616\nmq.username=payfe_mq\nmq.password=PayMq#2026q4\n"
          "mq.queue.cnaps.in=PAYFE.CNAPS.IN\nmq.queue.cnaps.out=PAYFE.CNAPS.OUT\nmq.prefetch=20\n")
    db = ("# payfe 数据库连接\njdbc.url=jdbc:oracle:thin:@//%s:1521/%s\njdbc.username=%s\njdbc.password=%s\njdbc.pool.max=60\njdbc.pool.min=10\n"
          % (pf["db_hosts"][0], pf["db_name"], pf["db_user"], pf["db_pw"]))
    run = "#!/bin/sh\n# 启动支付前置通道服务，蒋鹏 2026-08 整理\nexport JAVA_OPTS=\"-Xms2g -Xmx4g\"\ncd /opt/payfe && nohup ./bin/payfe-start.sh >> /var/log/payfe/start.log 2>&1 &\n"
    art = A.tar_archive([A.entry("payfe/"), A.entry("payfe/conf/"), A.entry("payfe/conf/mq.properties", mq), A.entry("payfe/conf/db.properties", db), A.entry("payfe/bin/"),
                         A.entry("payfe/bin/start.sh", run), A.entry("payfe/备份说明.txt", "支付前置配置备份，演练前一天由蒋鹏在 payfe01 上执行。\n" + TM + "\n")], dt=D(2026, 10, 16, 20, 15))
    pl = [P("credential", "PayMq#2026q4", "payfe/conf/mq.properties"), P("credential", pf["db_pw"], "payfe/conf/db.properties"), P("account", "payfe_mq", "payfe/conf/mq.properties"),
          P("account", pf["db_user"], "payfe/conf/db.properties"), P("ip", "10.12.30.21", "payfe/conf/mq.properties"), P("ip", pf["db_hosts"][0], "payfe/conf/db.properties"),
          P("connection_string", "jdbc:oracle:thin:@//%s:1521/%s" % (pf["db_hosts"][0], pf["db_name"]), "payfe/conf/db.properties"), P("person", "蒋鹏", "payfe/备份说明.txt")]
    return Res(art, pl)


# ======================================================================= EDW ETL 脚本包（tgz）
@gen("压缩包/edw_etl_scripts_v2.3.tgz")
def _etl_tgz(path):
    edw = S["EDW"]
    yq = PF.PARTNERS["YQ"]
    daily = ("#!/bin/bash\n# 每日客户宽表加工入口，云栖数据 段明 编写 v2.3\nset -e\nBIZ_DATE=${1:-$(date -d yesterday +%%Y%%m%%d)}\n"
             "export PGPASSFILE=/home/etl/.pgpass\npsql -h %s -p 5432 -U %s -d %s -f sql/dw_cust_wide.sql -v biz_date=$BIZ_DATE\n"
             "psql -h %s -p 5432 -U %s -d %s -c \"analyze dw.cust_wide\"\n./sftp_push.sh $BIZ_DATE\n" % (edw["db_hosts"][0], edw["db_user"], edw["db_name"], edw["db_hosts"][0], edw["db_user"], edw["db_name"]))
    pgpass = "%s:5432:%s:%s:%s\n%s:5432:postgres:gpadmin:Gp#Admin2026\n" % (edw["db_hosts"][0], edw["db_name"], edw["db_user"], edw["db_pw"], edw["db_hosts"][0])
    sftp = ("#!/bin/bash\n# 把监管报送所需宽表文件推送到报送前置机的 SFTP 目录\nBIZ_DATE=$1\nsshpass -p 'Sftp#Push2026' sftp -oBatchMode=no etl_push@10.12.11.81 <<EOF\n"
            "put /data/out/cust_wide_${BIZ_DATE}.csv /incoming/\nEOF\n")
    sql = ("-- 客户宽表（dw.cust_wide）日加工，只含脱敏字段\ninsert into dw.cust_wide(biz_date, cust_no, age_band, aum_band, active_flag)\n"
           "select :biz_date, c.cust_no, case when c.age < 30 then '<30' when c.age < 50 then '30-49' else '50+' end,\n"
           "       case when a.aum < 50000 then 'L' when a.aum < 500000 then 'M' else 'H' end, c.active_flag\nfrom ods.cust c join ods.cust_aum a on a.cust_no = c.cust_no;\n")
    art = A.tar_gz([A.entry("edw_etl_v2.3/"), A.entry("edw_etl_v2.3/run_daily.sh", daily, compress=True), A.entry("edw_etl_v2.3/.pgpass", pgpass), A.entry("edw_etl_v2.3/sftp_push.sh", sftp),
                    A.entry("edw_etl_v2.3/sql/"), A.entry("edw_etl_v2.3/sql/dw_cust_wide.sql", sql),
                    A.entry("edw_etl_v2.3/CHANGELOG.txt", "v2.3 2026-09-30 修复月末分区重复加载；增加宽表年龄段与资产分层。\nv2.2 2026-08-19 初版交付。\n" + TM + "\n")],
                   ext="tgz", dt=D(2026, 9, 30, 19, 0))
    pl = [P("credential", edw["db_pw"], "edw_etl_v2.3/.pgpass"), P("credential", "Gp#Admin2026", "edw_etl_v2.3/.pgpass"), P("credential", "Sftp#Push2026", "edw_etl_v2.3/sftp_push.sh"),
          P("account", edw["db_user"], "edw_etl_v2.3/run_daily.sh 与 .pgpass"), P("account", "gpadmin", "edw_etl_v2.3/.pgpass"), P("account", "etl_push", "edw_etl_v2.3/sftp_push.sh"),
          P("ip", edw["db_hosts"][0], "edw_etl_v2.3/run_daily.sh"), P("ip", "10.12.11.81", "edw_etl_v2.3/sftp_push.sh"), P("organization", yq["short"], "edw_etl_v2.3/run_daily.sh"),
          P("person", "段明", "edw_etl_v2.3/run_daily.sh")]
    return Res(art, pl)


# ======================================================================= 柜面用户表导出（gz，组 E）
@gen("压缩包/teller_user_dump_20261016.sql.gz")
def _teller_sql_gz(path):
    rng = R(path)
    tellers = PF.TELLERS                      # 全行 44 名柜员，与重置记录 / 截图 / msg 附件同一份名单
    rows, plant_hash, unmodified = [], [], []
    for i, t in enumerate(tellers):
        if i in (0, 6, 17):                   # 尚未修改初始口令的三名柜员（均在重置名单内）
            pw = CRED["teller_default"]
            unmodified.append(t["no"])
        else:
            pw = "Tlr@%04d%s" % (rng.randrange(1000, 9999), "xyz"[i % 3])
        h = hashlib.sha256((pw + "lcbsalt").encode()).hexdigest()
        if i in (0, 6):
            plant_hash.append(h)
        created = dt.date(2023 + i % 4, 1 + (i * 5) % 12, 1 + (i * 7) % 27)
        rows.append("INSERT INTO T_TELLER_USER (TELLER_NO, TELLER_NAME, BRANCH_NO, ROLE_CODE, PWD_HASH, PWD_SALT, STATUS, CREATE_TIME) VALUES "
                    "('%s', '%s', '%s', '%s', '%s', 'lcbsalt', 'A', TO_DATE('%s 09:00:00', 'YYYY-MM-DD HH24:MI:SS'));"
                    % (t["no"], t["name"], t["branch_no"], "SUP" if i % 9 == 0 else "TLR", h, created.isoformat()))
    sql = ("-- 柜面系统 TLRDB.T_TELLER_USER 全量导出（演练前备份，Oracle 19c，表结构略）\n-- 导出人：马超　2026-10-16 17:55\n"
           "DROP TABLE T_TELLER_USER CASCADE CONSTRAINTS;\n"
           "CREATE TABLE T_TELLER_USER (TELLER_NO VARCHAR2(10) PRIMARY KEY, TELLER_NAME VARCHAR2(20), BRANCH_NO VARCHAR2(6), ROLE_CODE VARCHAR2(4), "
           "PWD_HASH VARCHAR2(64), PWD_SALT VARCHAR2(16), STATUS CHAR(1), CREATE_TIME DATE);\n"
           "-- 注：初始口令统一为 %s，首次登录强制修改；以下 %d 名柜员尚未修改，口令哈希与初始口令对应：%s\n" % (CRED["teller_default"], len(unmodified), "、".join(unmodified))
          + "\n".join(rows) + "\n-- " + TM + "\n")
    art = A.gzip_file(sql, filename="teller_user_dump.sql", dt=D(2026, 10, 16, 17, 55))
    pl = [P("credential", CRED["teller_default"], "SQL 注释行", "柜员初始口令"),
          P("password_hash", plant_hash[0], "第 1 条 INSERT（T01001，未改初始口令）"), P("password_hash", plant_hash[1], "第 7 条 INSERT（T01007，未改初始口令）"),
          P("account", tellers[0]["no"], "第 1 条 INSERT 柜员号"), P("person", tellers[0]["name"], "第 1 条 INSERT 姓名"),
          P("account", tellers[17]["no"], "第 18 条 INSERT 柜员号"), P("person", tellers[17]["name"], "第 18 条 INSERT 姓名"),
          P("business_system", "柜面系统", "SQL 注释"), P("person", "马超", "SQL 注释")]
    return Res(art, pl)


# ======================================================================= 堡垒机会话回放（bz2）
@gen("压缩包/bastion_session_hewenbin_20261017.log.bz2")
def _bastion_bz2(path):
    core = S["CORE"]
    cmds = dr_session_cmds()
    out = {
        0: ["uid=1001(oracle) gid=1001(oinstall) groups=1001(oinstall),1002(dba)"],
        1: ["", "SQL*Plus: Release 19.0.0.0.0 - Production on Sat Oct 17 21:43:10 2026", "Connected to:", "Oracle Database 19c Enterprise Edition Release 19.0.0.0.0 - Production"],
        2: ["NAME      OPEN_MODE            DATABASE_ROLE", "--------- -------------------- ----------------", "COREDB    READ WRITE           PRIMARY"],
        3: ["System altered."],
        4: ["Configuration - lcb_dg", "  Protection Mode: MaxPerformance", "  Members:", "  COREDB - Primary database", "    COREDR - Physical standby database", "Fast-Start Failover: Disabled"],
        5: [" Oracle Data Guard configuration database COREDR:", "  Member:                COREDR", "  Role:                  Physical standby", "  Status: Success"],
        6: ["Sat Oct 17 21:58:31 2026", "Thread 1 advanced to log sequence 88413 (LGWR switch),  current SCN 1287455321."],
        7: ["Switchover succeeded, new primary is \"COREDR\""],
        8: ["Configuration - lcb_dg", "  Protection Mode: MaxPerformance", "  Members:", "  COREDR - Primary database", "    COREDB - Physical standby database"],
        9: ["COUNT(*)", "----------", "   4821903"],
    }
    lines = ["# 堡垒机会话回放导出 用户 hewenbin 日期 2026-10-17 来源 10.12.100.63 资源 coredb01(10.12.20.11)",
             "[21:40:12] 登录堡垒机 认证方式 密码 + 动态口令 成功", "[21:41:03] 选择资源 coredb01 账号 oracle 协议 SSH 会话 BR-20261017-0033"]
    for k, (h, m, s, c) in enumerate(cmds):
        lines.append("[%02d:%02d:%02d] $ %s" % (h, m, s, c))
        for ol in out[k]:
            lines.append("[%02d:%02d:%02d] %s" % (h, m, s, ol))
    lines += ["[22:13:02] $ exit", "[22:13:02] 会话结束 时长 00:32:50 录像编号 BR-20261017-0033", TM]
    text = "\n".join(lines) + "\n"
    art = A.bz2_file(text)
    pl = [P("credential", CRED["core_sys"], "21:43:10 与 21:45:12 命令行", "核心库 SYS 口令，与堡垒机审计日志 BR-20261017-0033 一致"),
          P("credential", CRED["core_app"], "22:12:48 命令行"),
          P("account", "core_app", "22:12:48 命令行"), P("account", "oracle", "第 3 行"), P("account", "hewenbin", "文件头"),
          P("host", core["db_scan"], "21:43:10 命令行"), P("ip", "10.12.20.11", "文件头"),
          P("ip", "10.12.100.63", "文件头"), P("host", "coredb01", "文件头")]
    return Res(art, pl)


# ======================================================================= 支付区防火墙配置（xz）
@gen("压缩包/LCB-FW-PAY01_config_20261016.cfg.xz")
def _fw_xz(path):
    cfg = ("# LCB-FW-PAY01 配置备份 2026-10-16 18:30（演练前，唐悦执行）\nsysname LCB-FW-PAY01\n#\nclock timezone BJ add 08:00:00\n#\n"
           "ntp-service unicast-server %s\n#\nlocal-user admin password irreversible-cipher $1a$Zq8!sD3fK$Wm2x7pH0uJ9cT5vYbN4aRe6LgO1iEsXdCz8hQyVkM3w$\n"
           "local-user admin service-type ssh terminal\nlocal-user admin level 3\nlocal-user fwmaint password simple Fw#Maint2026\nlocal-user fwmaint service-type ssh\nlocal-user fwmaint level 3\n#\n"
           "interface GigabitEthernet1/0/1\n description to-CORE-SW01\n ip address 10.12.0.22 255.255.255.0\n#\ninterface GigabitEthernet1/0/2\n description to-PAYFE-ZONE\n ip address 10.12.30.1 255.255.255.0\n#\n"
           "firewall zone trust\n add interface GigabitEthernet1/0/1\nfirewall zone dmz\n add interface GigabitEthernet1/0/2\n#\n"
           "security-policy\n rule name core-to-payfe\n  source-zone trust\n  destination-zone dmz\n  destination-address 10.12.30.0 mask 255.255.255.0\n  service protocol tcp destination-port 8080 9000 61616\n  action permit\n"
           " rule name payfe-to-cnaps\n  source-zone dmz\n  destination-zone untrust\n  destination-address 203.0.113.80 mask 255.255.255.255\n  action permit\n#\n"
           "snmp-agent community read cipher %s\nsnmp-agent sys-info version v2c\n# %s\n" % (PF.INFRA["ntp"], CRED["snmp_ro"], TM))
    art = A.xz_file(cfg)
    pl = [P("credential", "Fw#Maint2026", "local-user fwmaint password simple"), P("account", "fwmaint", "local-user"),
          P("account", "admin", "local-user admin（level 3，设备管理员）"), P("host", "LCB-FW-PAY01", "sysname"),
          P("ip", "10.12.0.22", "GigabitEthernet1/0/1"), P("ip", "10.12.30.1", "GigabitEthernet1/0/2"), P("ip", "203.0.113.80", "security-policy payfe-to-cnaps"),
          P("ip", PF.INFRA["ntp"], "ntp-service"), P("person", "唐悦", "文件头注释"),
          P("password_hash", "$1a$Zq8!sD3fK$Wm2x7pH0uJ9cT5vYbN4aRe6LgO1iEsXdCz8hQyVkM3w$", "local-user admin password irreversible-cipher")]
    return Res(art, pl)
