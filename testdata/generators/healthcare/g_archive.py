"""压缩包：嵌套 zip、GBK 文件名 zip、加密 zip、7z、rar、tar、tar.gz、gz、bz2、xz。"""
from __future__ import annotations

import datetime as dt

from fmtkit import archive as A
from fmtkit import ids
from fmtkit import textfmt as T

from . import profile as PF
from .common import P, TEST_MARKER_LINE, Ctx, gen, opens, person_name
from .plan import BY_KEY

person = PF.person
V = PF.VENDORS
DOM = PF.DOMAIN
CRLF = "\r\n"


def _e(name, text, enc="utf-8", crlf=False):
    t = text.replace("\n", CRLF) if crlf else text
    return A.entry(name, t.encode(enc))


# ----------------------------------------------------------------------------------------------------------------
@gen("A1")
def a1(c: Ctx):
    hjf = person("何俊峰")
    his = PF.SYSTEMS["his"]
    when = dt.datetime(2024, 10, 17, 18, 30)
    tns = T.write_tnsnames(entries=[
        {"alias": "HISPDB", "hosts": [("10.121.20.13", 1521), ("10.121.20.14", 1521)], "service_name": "HISPDB", "load_balance": True, "failover": True},
        {"alias": "HISPDB_RAC1", "host": "10.121.20.11", "port": 1521, "service_name": "HISPDB", "instance_name": "HISPDB1"},
        {"alias": "HISPDB_RAC2", "host": "10.121.20.12", "port": 1521, "service_name": "HISPDB", "instance_name": "HISPDB2"}],
        comments=["2024Q3 备份：HIS 数据库客户端配置，何俊峰"])
    env = """# HIS 接口服务（his-iface）环境变量，从 his-app01:/opt/his-iface/.env 拷出
HIS_DB_HOST=%s
HIS_DB_PORT=%d
HIS_DB_SERVICE=%s
HIS_DB_USER=%s
HIS_DB_PASSWORD=%s
HIS_ESB_ENDPOINT=http://esb.%s:8088/hl7
HIS_BACKUP_NFS=10.121.1.60:/export/backup/his
""" % (his.db_ip, his.db_port, his.db_name, his.db_user, his.db_pw, DOM)
    readme_outer = """HIS 运维资料备份 2024 年第三季度
整理：何俊峰　2024-10-17

本压缩包为三层结构：
  第一层（本层）：说明与巡检记录；
  第二层 HIS_配置归档.zip：各节点配置文件打包；
  第三层 db_conn_pack.zip：数据库连接相关文件（tnsnames.ora、环境变量）。

交接给林浩后请把第三层的内容迁入口令库，并删除本压缩包。巡检记录见 巡检记录_2024Q3.txt。
"""
    inspect = """2024 年第三季度 HIS 数据库巡检记录（节选）
07-12  HIS_DATA01 使用率 71%，正常；归档日志目录 52%。
08-09  his-rac2 与存储链路出现 1 次路径切换，多路径恢复，无业务影响。
08-23  RMAN 全备耗时 3 小时 12 分钟，比 7 月增加 18 分钟，计划 10 月扩容备份存储。
09-06  补丁窗口：安装 19.16 补丁，两节点滚动升级，业务中断 0 分钟。
09-27  HIS_INDEX01 使用率 83%，已申请 10 月扩容。
"""
    art = A.nested_zip([A.entry("tnsnames.ora", tns.data), A.entry(".env", env.encode("utf-8"))], depth=3,
                       names=["HIS_配置归档.zip", "db_conn_pack.zip"],
                       outer_entries=[_e("说明.txt", readme_outer, crlf=True), _e("巡检记录_2024Q3.txt", inspect, crlf=True)], dt=when)
    c.add("A1", art, [
        P("credential", his.db_pw, "第三层 db_conn_pack.zip/.env：HIS_DB_PASSWORD", "A 组：his_app 口令"),
        P("account", his.db_user, "第三层 db_conn_pack.zip/.env：HIS_DB_USER"),
        P("ip", "10.121.20.13", "第三层 db_conn_pack.zip/tnsnames.ora：RAC 虚拟地址"),
        P("ip", "10.121.20.14", "第三层 db_conn_pack.zip/tnsnames.ora：RAC 虚拟地址"),
        P("ip", "10.121.1.60", "第三层 db_conn_pack.zip/.env：HIS_BACKUP_NFS"),
        P("person", hjf.name, "第一层 说明.txt"),
        P("host", "his-app01", "第三层 db_conn_pack.zip/.env 首行注释"),
    ])


# ----------------------------------------------------------------------------------------------------------------
@gen("A2")
def a2(c: Ctx):
    fxy = person("范秀英")
    rng = Ctx.rng("A2")
    nurses = [("段玉兰", PF.person("段玉兰").mobile, PF.ward(10).name), ("石娜", PF.person("石娜").mobile, PF.ward(10).name), ("邹欣", PF.person("邹欣").mobile, "急诊科")]
    for i in range(27):
        w = PF.WARDS[i % 12]
        nurses.append((person_name(rng, "女"), ids.mobile(rng), w.name))   # 护士名单按女性取名
    contact = "护士联系表（2024 年 10 月）\n编制：护理部 %s\n\n姓名,手机,病区\n" % fxy.name + "\n".join("%s,%s,%s" % n for n in nurses) + "\n"
    shifts = ["白班", "小夜", "大夜", "休"]
    sched = "护士排班表（住院部十病区 2024 年 10 月第 4 周）\n姓名,周一,周二,周三,周四,周五,周六,周日\n"
    ten = [n for n in nurses if n[2] == PF.ward(10).name or True][:12]
    for nm, _, _ in ten:
        sched += nm + "," + ",".join(rng.choice(shifts) for _ in range(7)) + "\n"
    note = "说明：本包由护理部在 Windows 资源管理器中压缩，文件名为中文。夜班联系人请以最新联系表为准，不得对外提供。\n"
    art = A.gbk_zip([A.entry("排班表_2024年10月第4周.csv", sched.replace("\n", CRLF).encode("gbk")),
                     A.entry("护士联系表.txt", contact.replace("\n", CRLF).encode("gbk")),
                     A.entry("说明.txt", note.replace("\n", CRLF).encode("gbk"))], dt=dt.datetime(2024, 10, 22, 16, 5))
    pl = []
    for nm, mob, ward in nurses[:7]:
        pl += [P("person", nm, "护士联系表.txt（GBK 文本）"), P("phone", mob, "护士联系表.txt（GBK 文本）")]
    pl += [P("person", fxy.name, "护士联系表.txt 编制人"), P("department", "护理部", "护士联系表.txt")]
    c.add("A2", art, pl)


# ----------------------------------------------------------------------------------------------------------------
@gen("A3")
def a3(c: Ctx):
    sj = person("孙静")
    rng = Ctx.rng("A3")
    pts = sorted([p for p in PF.OCT_OUT if p.discharge.day <= 12], key=lambda p: p.inpatient_no)[:26]
    qc = ["甲", "甲", "甲", "乙", "甲", "丙", "甲", "乙"]
    lst = "病案质控抽查名单（2024 年 10 月第一批）\n抽查人：医务科病案室 %s\n姓名,身份证号,住院号,病案号,出院科室,主要诊断,出院日期,病历等级\n" % sj.name
    for p in pts:
        lst += "%s,%s,%s,%s,%s,%s,%s,%s\n" % (p.name, p.id_card, p.inpatient_no, p.record_no, p.dept, p.diagnosis, p.discharge.isoformat(), rng.choice(qc))
    sums = []
    for p in pts[:3]:
        sums.append(A.entry("病案首页摘要/%s_%s.txt" % (p.inpatient_no, p.name), ("""病案首页摘要
姓名：%s　性别：%s　年龄：%d 岁　身份证号：%s
住院号：%s　病案号：%s　联系电话：%s
入院日期：%s　出院日期：%s　科室：%s　主管医师：%s
主要诊断：%s（%s）
医疗付费方式：%s
质控意见：入院记录书写及时，病程记录连续，出院小结已签字；%s
""" % (p.name, p.sex, p.age(p.admit), p.id_card, p.inpatient_no, p.record_no, p.mobile, p.admit, p.discharge, p.dept, p.doctor, p.diagnosis, p.icd,
       p.insurance, rng.choice(["术前讨论记录缺上级医师签名，建议补签。", "知情同意书日期与手术日期一致，无缺陷。", "抗菌药物使用理由在病程记录中有说明。"]))).replace("\n", CRLF).encode("utf-8")))
    art = A.encrypted_zip([A.entry("质控抽查名单.csv", lst.replace("\n", CRLF).encode("utf-8"))] + sums + [A.entry("说明.txt", "本包含患者个人信息，仅限医务科病案室与质控科使用，使用完毕请删除。\r\n".encode("utf-8"), encrypt=False)],
                          password=PF.PW_ZIP_BAZK, rng=rng, dt=dt.datetime(2024, 10, 16, 9, 47))
    pl = []
    for p in pts[:5]:
        pl += [P("person", p.name, "质控抽查名单.csv（加密成员）"), P("id_card", p.id_card, "质控抽查名单.csv（加密成员）")]
    pl += [P("phone", pts[0].mobile, "病案首页摘要（加密成员）"), P("person", sj.name, "质控抽查名单.csv"), P("department", "医务科", "质控抽查名单.csv")]
    c.add("A3", art, pl, password=PF.PW_ZIP_BAZK)


# ----------------------------------------------------------------------------------------------------------------
@gen("A4")
def a4(c: Ctx):
    lw = person("罗文")
    pacs = PF.SYSTEMS["pacs"]
    conf = """# PACS 影像网关配置（gw01），2024-10-17 扩容前备份，罗文
[gateway]
ae_title = %s
listen_port = %d
storage_root = /data/dicom01
storage_root2 = /data/dicom02
max_assoc = 64

[admin]
url = https://pacs.%s/admin
user = pacsadmin
password = %s

[database]
host = %s
port = %d
name = %s
user = %s
password = %s

[ris]
mwl_ae = %s
mwl_host = %s
mwl_port = 11113
""" % (PF.PACS_AE, PF.PACS_AE_PORT, DOM, PF.PW_PACS_ADMIN, pacs.db_ip, pacs.db_port, pacs.db_name, pacs.db_user, pacs.db_pw, PF.RIS_AE, PF.SYSTEMS["ris"].ips[0])
    routes = "\n".join('  <route ae="%s" host="%s" port="104" modality="%s" desc="%s"/>' % (m[0], m[3], m[1], m[2]) for m in PF.MODALITIES)
    xml = '<?xml version="1.0" encoding="UTF-8"?>\n<!-- DICOM 路由表：设备到 PACS 的推送白名单 -->\n<dicom-routes>\n%s\n</dicom-routes>\n' % routes
    readme = "PACS 网关配置备份（2024-10-17）\n" + TEST_MARKER_LINE + "\n备份人：罗文\n扩容前对 gw01 的配置做的完整备份，包括网关主配置与设备路由表；恢复时先停止 pacs-gw 服务。\n"
    art = A.seven_zip_py([A.entry("gw01/gateway.conf", conf.encode("utf-8")), A.entry("gw01/dicom_routes.xml", xml.encode("utf-8")),
                          A.entry("README.txt", readme.encode("utf-8"))], dt=dt.datetime(2024, 10, 17, 14, 40))
    c.add("A4", art, [
        P("credential", PF.PW_PACS_ADMIN, "gw01/gateway.conf：[admin] password", "B 组：PACS 管理后台口令"),
        P("credential", pacs.db_pw, "gw01/gateway.conf：[database] password", "PACS PostgreSQL 应用账号口令"),
        P("account", "pacsadmin", "gw01/gateway.conf：[admin] user"),
        P("ip", pacs.db_ip, "gw01/gateway.conf：[database] host"),
        P("ip", PF.MODALITIES[0][3], "gw01/dicom_routes.xml"),
        P("ip", PF.MODALITIES[5][3], "gw01/dicom_routes.xml"),
        P("host", PF.PACS_AE, "gw01/gateway.conf：ae_title"),
        P("url", "https://pacs.%s/admin" % DOM, "gw01/gateway.conf：[admin] url"),
        P("person", lw.name, "README.txt"),
    ])


# ----------------------------------------------------------------------------------------------------------------
@gen("A5")
def a5(c: Ctx):
    xcy = person("薛晨阳")
    rng = Ctx.rng("A5")
    units = [("临澜市第二中学", 30), ("江湾区税务局", 22)]
    abn = ["血压偏高（150/96 mmHg）", "总胆固醇 6.4 mmol/L 偏高", "空腹血糖 6.9 mmol/L 偏高", "甲状腺结节 TI-RADS 3 类", "尿酸 512 μmol/L 偏高", "低密度脂蛋白 4.1 mmol/L 偏高",
           "肝脏脂肪浸润（轻度）", "窦性心动过缓（52 次/分）", "无明显异常", "无明显异常"]
    ents = []
    sample = []
    for unit, n in units:
        csv = "%s 2024 年 10 月团检结果汇总\n姓名,性别,身份证号,手机号,体检号,主要异常\n" % unit
        for i in range(n):
            sex = rng.choice(["男", "女"])
            birth = dt.date(rng.randint(1964, 1998), rng.randint(1, 12), rng.randint(1, 28))
            nm, idc, mob = person_name(rng, sex), ids.id_card(rng, birth=birth, male=(sex == "男")), ids.mobile(rng)
            csv += "%s,%s,%s,%s,TJ2410%04d,%s\n" % (nm, sex, idc, mob, rng.randint(1, 9999), rng.choice(abn))
            if len(sample) < 8:
                sample.append((nm, idc, mob))
        ents.append(A.entry("%s/体检结果汇总.csv" % unit, csv.replace("\n", CRLF).encode("utf-8")))
    nm, idc, mob = sample[0]
    ents.append(A.entry("%s/个人体检报告_%s.txt" % (units[0][0], nm), ("""临澜市中心医院健康体检中心　个人体检报告
姓名：%s　身份证号：%s　手机：%s
体检套餐：中老年全面体检　体检日期：2024-10-%02d　主检医师：薛晨阳
主要异常：%s
建议：低盐低脂饮食，三个月后复查血压与血脂；如症状加重请到心血管内科门诊就诊。
""" % (nm, idc, mob, rng.randint(8, 28), "血压偏高（150/96 mmHg）；总胆固醇 6.4 mmol/L 偏高")).replace("\n", CRLF).encode("utf-8")))
    note = "体检中心团检结果批量导出（2024 年 10 月）。导出人：龚秀，复核：%s。仅供团检单位联系人领取，不得转发。\r\n" % xcy.name
    ents.append(A.entry("说明.txt", (TEST_MARKER_LINE + "\r\n" + note).encode("utf-8")))
    art = A.rar_store(ents, dt=dt.datetime(2024, 10, 29, 17, 10))
    pl = []
    for nm, idc, mob in sample[:5]:
        pl += [P("person", nm, "体检结果汇总.csv"), P("id_card", idc, "体检结果汇总.csv"), P("phone", mob, "体检结果汇总.csv")]
    pl += [P("person", xcy.name, "说明.txt"), P("person", "龚秀", "说明.txt"), P("department", "体检中心", "个人体检报告")]
    c.add("A5", art, pl)


# ----------------------------------------------------------------------------------------------------------------
@gen("A6")
def a6(c: Ctx):
    rj = V["ruijian"]
    lis = PF.SYSTEMS["lis"]
    when = dt.datetime(2024, 10, 12, 20, 5)
    odbc = T.write_odbc_ini(dsns=[
        {"name": "LISDB", "driver": "FreeTDS", "description": "LIS 主库", "server": lis.db_ip, "port": lis.db_port, "database": lis.db_name, "uid": lis.db_user, "pwd": lis.db_pw},
        {"name": "LISARCH", "driver": "FreeTDS", "description": "LIS 报告归档库", "server": "10.121.20.32", "port": 1433, "database": "LISARCH", "uid": PF.LIS_REPL_USER, "pwd": PF.PW_LIS_REPL}])
    app = """# lis-report-svc 配置 —— 睿检信息 2024-10-12 升级前备份
server.port = 8090
report.template.dir = /opt/lis/templates
report.archive.cron = 0 30 2 * * ?
datasource.driver = com.microsoft.sqlserver.jdbc.SQLServerDriver
datasource.url = jdbc:sqlserver://%s:%d;databaseName=%s
datasource.username = %s
datasource.password = %s
instrument.gateway = 10.121.80.15:5000
print.service = http://10.121.10.36:9100/print
""" % (lis.db_ip, lis.db_port, lis.db_name, lis.db_user, lis.db_pw)
    hosts = "127.0.0.1 localhost\n%s lis-db01 lis-db01.%s\n10.121.20.32 lis-arch01\n10.121.1.40 zbx01\n" % (lis.db_ip, DOM)
    art = A.tar_archive([A.entry("etc/"), A.entry("etc/lis/"), A.entry("etc/odbc.ini", odbc.data), A.entry("etc/lis/report-svc.properties", app.encode("utf-8")),
                         A.entry("etc/hosts", hosts.encode("utf-8")), A.entry("etc/lis/UPGRADE_NOTE.txt", ("2024-10-12 升级 lis-report-svc 到 3.8.2 前备份 /etc 下配置。操作人：睿检信息 工程师。\n").encode("utf-8"))], dt=when)
    c.add("A6", art, [
        P("credential", lis.db_pw, "etc/odbc.ini [LISDB] pwd 与 etc/lis/report-svc.properties", "E 组：LIS sa 弱口令"),
        P("account", lis.db_user, "etc/odbc.ini [LISDB] uid"),
        P("credential", PF.PW_LIS_REPL, "etc/odbc.ini [LISARCH] pwd", "报告归档库复制账号口令"),
        P("ip", lis.db_ip, "etc/odbc.ini；etc/hosts"),
        P("ip", "10.121.20.32", "etc/odbc.ini [LISARCH]"),
        P("ip", "10.121.80.15", "etc/lis/report-svc.properties：instrument.gateway"),
        P("host", "lis-db01", "etc/hosts"),
        P("organization", "睿检信息", "etc/lis/UPGRADE_NOTE.txt"),
    ])


# ----------------------------------------------------------------------------------------------------------------
@gen("A7")
def a7(c: Ctx):
    yb = PF.SYSTEMS["ybqz"]
    rng = Ctx.rng("A7")
    pts = sorted([p for p in PF.PATIENTS if p.insurance in ("职工医保", "居民医保")], key=lambda p: p.inpatient_no)[40:200]
    lines = []
    t = dt.datetime(2024, 10, 15, 8, 0, 3)
    lines.append("%s INFO  [main] YbqzApplication - 前置服务启动，定点机构编码 %s，datasource=jdbc:mysql://%s:%d/ybqz user=%s password=%s" % (
        t.strftime("%Y-%m-%d %H:%M:%S,000"), PF.YB_ORG_CODE, yb.db_ip, yb.db_port, yb.db_user, yb.db_pw))
    codes = {"2201": "门诊结算", "2301": "住院结算", "2401": "结算撤销", "9001": "签到"}
    for i, p in enumerate(pts):
        t += dt.timedelta(seconds=rng.randint(8, 55))
        code = rng.choice(["2201", "2201", "2301", "2301", "2401"])
        amt = round(rng.uniform(20, 9800), 2)
        ok = rng.random() > 0.04
        lines.append("%s INFO  [trade-%02d] YbTrade - tradeNo=%s code=%s(%s) name=%s idNo=%s psn_type=%s amt=%.2f result=%s%s" % (
            t.strftime("%Y-%m-%d %H:%M:%S") + ",%03d" % rng.randint(0, 999), i % 8, "T%s%05d" % (t.strftime("%Y%m%d"), i + 1), code, codes[code], p.name, p.id_card,
            "职工" if p.insurance == "职工医保" else "居民", amt, "SUCCESS" if ok else "FAIL", "" if ok else " errCode=E1203 msg=医保平台响应超时"))
        if not ok:
            t += dt.timedelta(seconds=2)
            lines.append("%s WARN  [trade-%02d] YbRetry - 第 1 次重试 tradeNo=T%s%05d" % (t.strftime("%Y-%m-%d %H:%M:%S") + ",%03d" % rng.randint(0, 999), i % 8, t.strftime("%Y%m%d"), i + 1))
    app = ["# " + TEST_MARKER_LINE, "2024-10-15 22:10:05,114 INFO  [main] ShutdownHook - 收到停止信号，等待 4 个交易线程完成",
           "2024-10-15 22:10:09,870 INFO  [main] ShutdownHook - 服务停止，迁移割接开始（操作账号 %s，来源 10.121.60.58）" % yb.admin]
    art = A.tar_gz([A.entry("ybqz/"), A.entry("ybqz/ybqz-trade-20241015.log", ("\n".join(lines) + "\n").encode("utf-8")),
                    A.entry("ybqz/ybqz-app-20241015.log", ("\n".join(app) + "\n").encode("utf-8"))], dt=dt.datetime(2024, 10, 15, 22, 20))
    pl = [P("credential", yb.db_pw, "ybqz-trade-20241015.log 第 1 行：启动日志里的数据源口令", "医保前置库应用账号口令"),
          P("account", yb.db_user, "ybqz-trade-20241015.log 第 1 行"), P("account", yb.admin, "ybqz-app-20241015.log"), P("ip", yb.db_ip, "ybqz-trade-20241015.log 第 1 行")]
    for p in pts[:4]:
        pl += [P("person", p.name, "ybqz-trade-20241015.log"), P("id_card", p.id_card, "ybqz-trade-20241015.log")]
    c.add("A7", art, pl)


# ----------------------------------------------------------------------------------------------------------------
@gen("A8")
def a8(c: Ctx):
    tx = person("唐雪")
    pts = sorted(PF.PATIENTS, key=lambda p: p.record_no)[:70]
    sql = ["-- " + TEST_MARKER_LINE, "-- HIS patient_master 导出（测试环境初始化用）", "-- 导出人：%s　时间：2024-10-16 19:20　来源：%s:1521/HISPDB" % (tx.name, PF.SYSTEMS["his"].db_ip),
           "SET NAMES utf8mb4;", "DROP TABLE IF EXISTS patient_master;",
           "CREATE TABLE patient_master (record_no VARCHAR(12) PRIMARY KEY, name VARCHAR(40), sex CHAR(1), birth DATE, id_card VARCHAR(18), mobile VARCHAR(11), address VARCHAR(120), insurance VARCHAR(20));"]
    for p in pts:
        sql.append("INSERT INTO patient_master VALUES ('%s','%s','%s','%s','%s','%s','%s','%s');" % (p.record_no, p.name, p.sex, p.birth, p.id_card, p.mobile, p.address, p.insurance))
    sql.append("-- 共 %d 行" % len(pts))
    art = A.gzip_file(("\n".join(sql) + "\n").encode("utf-8"), filename="his_patient_dump_20241016.sql", dt=dt.datetime(2024, 10, 16, 19, 22))
    pl = []
    for p in pts[:5]:
        pl += [P("person", p.name, "his_patient_dump_20241016.sql"), P("id_card", p.id_card, "his_patient_dump_20241016.sql"), P("phone", p.mobile, "his_patient_dump_20241016.sql")]
    pl += [P("person", tx.name, "文件头注释"), P("ip", PF.SYSTEMS["his"].db_ip, "文件头注释")]
    c.add("A8", art, pl)


# ----------------------------------------------------------------------------------------------------------------
@gen("A9")
def a9(c: Ctx):
    rng = Ctx.rng("A9")
    t = dt.datetime(2024, 10, 18, 0, 3, 11)
    users = ["linhao", "hejunfeng", "tangxue", "luowen", "chensiqi", "songzixuan", "yunheng_fl"]
    srcs = {"linhao": "10.121.60.21", "hejunfeng": "10.121.60.34", "tangxue": "10.121.60.27", "luowen": "10.121.60.52", "chensiqi": "10.121.60.19", "songzixuan": "10.121.60.44",
            "yunheng_fl": "10.121.1.30"}
    out = ["# " + TEST_MARKER_LINE]
    pid = 21000
    bad_at = 143
    for i in range(236):
        t += dt.timedelta(seconds=rng.randint(20, 320))
        u = rng.choice(users)
        pid += rng.randint(1, 9)
        h = "bastion"
        if i == bad_at:
            out.append("%s %s sshd[%d]: Invalid user %s from 10.121.60.88 port 51644" % (t.strftime("%b %d %H:%M:%S"), h, pid, PF.PW_BASTION_ROOT))
            out.append("%s %s sshd[%d]: Failed password for invalid user %s from 10.121.60.88 port 51644 ssh2" % (t.strftime("%b %d %H:%M:%S"), h, pid, PF.PW_BASTION_ROOT))
            continue
        r = rng.random()
        if r < 0.78:
            out.append("%s %s sshd[%d]: Accepted publickey for %s from %s port %d ssh2: ED25519 SHA256:%s" % (t.strftime("%b %d %H:%M:%S"), h, pid, u, srcs[u], rng.randint(40000, 60000),
                                                                                                          "".join(rng.choice("abcdefghijklmnopqrstuvwxyz0123456789") for _ in range(43))))
            out.append("%s %s sshd[%d]: pam_unix(sshd:session): session opened for user %s by (uid=0)" % (t.strftime("%b %d %H:%M:%S"), h, pid, u))
        elif r < 0.92:
            out.append("%s %s sshd[%d]: Failed password for %s from %s port %d ssh2" % (t.strftime("%b %d %H:%M:%S"), h, pid, u, srcs[u], rng.randint(40000, 60000)))
        else:
            out.append("%s %s sshd[%d]: pam_unix(sshd:session): session closed for user %s" % (t.strftime("%b %d %H:%M:%S"), h, pid, u))
    art = A.bz2_file(("\n".join(out) + "\n").encode("utf-8"))
    c.add("A9", art, [
        P("credential", PF.PW_BASTION_ROOT, "第 %d 行附近：口令被误输入到用户名位置" % (bad_at + 1), "堡垒机 root 口令被误当作用户名输入而进入认证日志"),
        P("ip", "10.121.60.88", "同上：来源地址"),
        P("account", "linhao", "认证日志"),
        P("account", "yunheng_fl", "认证日志：云衡医疗账号"),
        P("host", "bastion", "日志主机名"),
    ])


# ----------------------------------------------------------------------------------------------------------------
@gen("A10")
def a10(c: Ctx):
    rng = Ctx.rng("A10")
    art_cfg = T.write_huawei_vrp(
        sysname="LLCH-CORE-SW01",
        users=[{"name": "netadmin", "password": "Net#Adm2023", "privilege": 15, "service_types": ["ssh", "telnet"]},
               {"name": "audit", "password": "Net#Aud2023", "privilege": 3, "service_types": ["ssh"]}],
        super_password="Net#Super2023",
        interfaces=[{"name": "Vlanif10", "description": "APP-ZONE", "address": "10.121.10.1/24"}, {"name": "Vlanif20", "description": "DB-ZONE", "address": "10.121.20.1/24"},
                    {"name": "Vlanif30", "description": "EXT-FRONT", "address": "10.121.30.1/24"}, {"name": "Vlanif40", "description": "IH-DMZ", "address": "10.121.40.1/24"},
                    {"name": "Vlanif254", "description": "NET-MGMT", "address": "10.121.254.1/24"}],
        acls=[{"number": 2000, "rules": [{"action": "permit", "src": "10.121.254.0/24"}, {"action": "deny", "src": "any"}]}],
        snmp=[{"community": PF.SNMP_RO, "access": "read", "acl": 2000}, {"community": PF.SNMP_RW, "access": "write", "acl": 2000}],
        vty_acl=2000, ntp_servers=["10.121.1.41"],
        extra_lines=["#", "# 割接前备份（2024-10-18 08:30，割接窗口 22:00 起）：新增 Vlanif50 影像设备区与 Vlanif64 住院护士站网关前的原始配置",
                     "# 监控平台采集使用 SNMP v2c 团体字 %s（只读）；%s 为割接期间临时读写团体字，割接后删除" % (PF.SNMP_RO, PF.SNMP_RW), "#"],
        dt=dt.datetime(2024, 10, 18, 8, 30), rng=rng)
    art = A.xz_file(art_cfg.data)
    cred = [x for x in art_cfg.meta["credentials"] if x.get("account") == "netadmin"][0]
    snmp_c = [x for x in art_cfg.meta["credentials"] if x["field"].startswith("snmp-agent community read")][0]
    c.add("A10", art, [
        P("credential", PF.SNMP_RO, "文件头注释", "SNMP 只读团体字，与监控大屏、拓扑图相同"),
        P("credential", PF.SNMP_RW, "文件头注释", "SNMP 读写团体字"),
        P("account", "netadmin", "local-user netadmin"),
        P("ip", "10.121.254.1", "Vlanif254"),
        P("ip", "10.121.20.1", "Vlanif20"),
        P("host", "LLCH-CORE-SW01", "sysname"),
        P("password_hash", cred["stored"], "local-user netadmin password irreversible-cipher", "本地用户口令密文，明文 Net#Adm2023"),
        P("password_hash", snmp_c["stored"], "snmp-agent community read cipher", "SNMP 只读团体字密文，明文 %s" % PF.SNMP_RO),
        P("ip", "10.121.1.41", "ntp-service unicast-server"),
    ])
