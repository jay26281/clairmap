"""压缩包类：嵌套 zip、GBK 文件名 zip、ZipCrypto 加密 zip、7z、RAR、tar.gz、bz2、xz、tar。"""
from __future__ import annotations

import datetime as dt

from fmtkit import archive as A
from fmtkit import ids, textfmt as T

from . import profile as PF
from .common import MARK, D, P, citizens, rng, seat_roster, HL_TOPICS
from .profile import AG, CRED, DOMAIN, ORG, S, SYSTEMS, VENDORS

MK = "【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA"


def _fake_sha512crypt(r) -> str:
    al = "./0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz"
    return "$6$" + "".join(r.choice(al) for _ in range(16)) + "$" + "".join(r.choice(al) for _ in range(86))


def _fake_apr1(r) -> str:
    al = "./0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz"
    return "$apr1$" + "".join(r.choice(al) for _ in range(8)) + "$" + "".join(r.choice(al) for _ in range(22))


# =====================================================================================================
def a01_cms_nested(c):
    path = "归档/网站群运维交接资料包.zip"
    jia, fan = S("贾晓峰"), S("范思远")
    cms = SYSTEMS["cms"]
    bak_pwd, nas_pwd = "Cmsbk#2025dump", "Bk#Nas2026!x"
    conn = "mysql://cms_backup:%s@%s:%d/%s" % (bak_pwd, cms["db_host"], cms["db_port"], cms["db_name"])
    inner = A.zip_archive([
        ("cms_backup.cnf", "# 网站群数据库每日全量备份凭据（2025 年版本，已停用）\n[client]\nuser=cms_backup\npassword=%s\nhost=%s\nport=%d\n\n"
                           "# 恢复示例：mysql --defaults-extra-file=cms_backup.cnf %s < dump_20251231.sql\n# %s\n" % (
                               bak_pwd, cms["db_host"], cms["db_port"], cms["db_name"], MK)),
        ("backup_uri.txt", "备份库连接串（运维脚本使用）：\n%s\n保留 90 天，旧备份由 NAS 快照策略清理。\n" % conn)],
        dt=D(2025, 12, 31, 23, 40), comment="网站群 2025 年历史备份参数")
    readme = ("网站群运维交接资料包（青篁信息 → 信息中心）\n交接人：%s　接收人：%s　日期：2026-08-20\n\n"
              "一、资料清单\n  1. 备份/2025年网站群历史备份.zip：2025 年度备份脚本的参数（已不用，留档备查）\n"
              "  2. 运维/定时任务清单.txt：服务器上的 cron 任务说明\n\n"
              "二、备份 NAS 账号\n  地址：%s，协议 SFTP，账号 cmsbak，口令 %s\n  说明：用于夜间 02:30 把静态站点和数据库备份推送到 NAS，"
              "接收方请在移交后更换口令。\n\n三、注意事项\n  - 数据库连接信息以 %s 为准；\n  - 备份目录约 380 GB，需预留 NAS 配额。\n\n%s\n"
              ) % (jia.name, fan.name, PF.SVC["nas"], nas_pwd, cms["db_host"], MK)
    cron = ("# 网站群定时任务（cms-web01，root）\n30 2 * * * /opt/cms/bin/backup_cms.rb >> /var/log/cms_backup.log 2>&1\n"
            "0 */2 * * * /opt/cms/bin/publish_static.sh\n15 5 * * 0 /opt/cms/bin/clean_cache.sh\n# %s\n" % MK)
    art = A.zip_archive([("说明.txt", readme), A.entry("备份/"), ("备份/2025年网站群历史备份.zip", inner), A.entry("运维/"),
                         ("运维/定时任务清单.txt", cron)], dt=D(2026, 8, 20, 17, 50), comment="网站群运维交接资料包")
    pl = [P("credential", nas_pwd, "说明.txt 第二节"), P("account", "cmsbak", "说明.txt 第二节"),
          P("ip", PF.SVC["nas"], "说明.txt 第二节"), P("credential", bak_pwd, "嵌套 zip 内 cms_backup.cnf"),
          P("connection_string", conn, "嵌套 zip 内 backup_uri.txt")]
    c.add(path, art, pl)


# =====================================================================================================
def a02_gbk_zip(c):
    path = "归档/委办局数据共享申请材料_GBK文件名.zip"
    r = rng(path)
    ag = AG["rsj"]
    tech = PF.AG_TECH["rsj"]  # 技术联系人何建兵：与盖章申请表扫描件共用画像里的同一手机号
    cts = [(ag.contact, ag.contact_mobile), (tech[0], tech[1]), ("蒋晓燕", ids.mobile(r))]
    app = ("政务数据共享申请表\n\n申请单位：%s\n统一社会信用代码：%s\n申请日期：2026 年 9 月 18 日\n申请事项：城乡居民养老保险待遇资格认证\n"
           "申请接口：自然人基础信息核验、社保参保状态查询、户籍迁移信息查询\n使用范围：仅限本单位养老保险经办窗口与待遇核验后台\n"
           "数据安全措施：前置机部署于政务外网，不连接互联网；调用账号专人管理；日志保存六个月。\n" % (ag.name, ag.uscc))
    lst = "姓名,角色,联系电话\r\n" + "".join("%s,%s,%s\r\n" % (n, role, ph) for (n, ph), role in zip(cts, ("业务联系人", "技术联系人", "数据安全员"))) \
          + "# %s\r\n" % MK
    cfg = ("前置机环境说明\n操作系统：麒麟 V10\n前置机地址：%s\n出口：政务外网 10.61.180.0/22 NAT 映射\n防护：已安装主机防护软件，每周杀毒\n%s\n"
           % (ag.ip, MK))
    ents = [("申请表.txt", (app + MK + "\n").encode("gb18030")), ("数据联络员名单.csv", lst.encode("gb18030")),
            ("前置机环境说明.txt", cfg.encode("gb18030")), ("盖章页扫描说明.txt", ("盖章扫描件另行通过 OA 报送。\n" + MK + "\n").encode("gb18030"))]
    art = A.gbk_zip(ents, dt=D(2026, 9, 18, 14, 30), comment="人社局共享申请材料")
    pl = [P("organization", ag.name, "申请表.txt"), P("uscc", ag.uscc, "申请表.txt")]
    for n, ph in cts:
        pl += [P("person", n, "数据联络员名单.csv"), P("phone", ph, "数据联络员名单.csv")]
    c.add(path, art, pl)


# =====================================================================================================
def a03_encrypted_sampling(c):
    path = "归档/加密_12345热线录音质检抽样名单.zip"
    r = rng(path)
    lei = S("雷宏")
    cs = citizens(r, 40)
    rows = ["录音编号,来电时间,来电号码,来电人,坐席工号,质检得分,扣分项"]
    for i, cz in enumerate(cs):
        rows.append("REC20261031%04d,2026-10-%02d %02d:%02d,%s,%s,Z%03d,%d,%s" % (
            i + 1, r.randrange(1, 31), r.randrange(8, 20), r.randrange(0, 60), cz["phone"], cz["name"], r.randrange(101, 125),
            r.randrange(78, 100), r.choice(["", "", "首问不规范", "结束语缺失", "语速过快", "转办用语不当"])))
    rows.append("# " + MK)
    memo = "声汇通信 10 月录音质检抽样说明\n抽样比例：每名坐席每周 10 通；本包仅含被抽中的录音元数据。\n报送人：%s　%s\n%s\n" % (lei.name, lei.mobile, MK)
    art = A.encrypted_zip([("质检抽样名单_2026年10月.csv", ("\r\n".join(rows) + "\r\n").encode("utf-8")),
                           ("说明.txt", memo.encode("utf-8"))], password=CRED["zip_rx"], rng=r, dt=D(2026, 11, 2, 17, 5))
    pl = []
    for i in (2, 11, 23, 35):
        pl += [P("person", cs[i]["name"], "质检抽样名单第 %d 行" % (i + 2)), P("phone", cs[i]["phone"], "质检抽样名单第 %d 行" % (i + 2))]
    c.add(path, art, pl, password=CRED["zip_rx"])


# =====================================================================================================
def a04_cloudinit_7z(c):
    path = "归档/政务云虚拟机初始化配置备份.7z"
    r = rng(path)
    sl = S("邵凌峰")
    h = _fake_sha512crypt(r)
    user_data = ("#cloud-config\n# 政务云二期 Kylin V10 模板 cloud-init（邵凌峰备份，2026-09-30）\nhostname: gov-tpl-kylin10\nmanage_etc_hosts: true\n"
                 "ssh_pwauth: true\ndisable_root: false\nchpasswd:\n  expire: false\n  list: |\n    root:%s\nusers:\n  - name: opsadm\n"
                 "    groups: wheel\n    shell: /bin/bash\n    passwd: %s\n    lock_passwd: false\n"
                 "runcmd:\n  - [ sh, -c, \"echo 10.61.5.1 ntp.%s >> /etc/hosts\" ]\n  - [ systemctl, enable, --now, chronyd ]\n"
                 "  - [ sh, -c, \"sed -i 's/^#PermitRootLogin.*/PermitRootLogin yes/' /etc/ssh/sshd_config\" ]\nwrite_files:\n"
                 "  - path: /etc/chrony.conf\n    content: |\n      server %s iburst\n      makestep 1.0 3\n# %s\n") % (CRED["cloud_root"], h, DOMAIN,
                                                                                                                        PF.SVC["ntp"], MK)
    sshd = ("# /etc/ssh/sshd_config（模板镜像）\nPort 22\nPermitRootLogin yes\nPasswordAuthentication yes\nMaxAuthTries 6\n"
            "AllowUsers root opsadm\nClientAliveInterval 120\nSubsystem sftp /usr/libexec/openssh/sftp-server\n# 登录审计由堡垒机 %s 代理\n# %s\n"
            % (SYSTEMS["bastion"]["ip"], MK))
    art = A.seven_zip_py([("user-data", user_data), ("sshd_config", sshd), ("README.txt", "政务云二期虚拟机模板 cloud-init 备份，模板版本 kylin-v10-tpl-202609。\n%s\n" % MK)],
                         dt=D(2026, 9, 30, 18, 20))
    pl = [P("credential", CRED["cloud_root"], "user-data chpasswd 段"), P("password_hash", h, "user-data opsadm passwd"),
          P("ip", PF.SVC["ntp"], "user-data chrony.conf"), P("ip", SYSTEMS["bastion"]["ip"], "sshd_config 注释")]
    c.add(path, art, pl)


# =====================================================================================================
def a05_rar_dzzz(c):
    path = "归档/电子证照库接口联调包.rar"
    r = rng(path)
    dz = SYSTEMS["dzzz"]
    api_key, secret = "dz_" + "".join(r.choice("abcdef0123456789") for _ in range(24)), "".join(r.choice("ABCDEFGHJKLMNPQRSTUVWXYZ23456789") for _ in range(32))
    pwd = "Dzzz#Joint0814"
    env = ("# 电子证照接口联调环境变量（青篁信息 → 卫健委）\nDZZZ_BASE_URL=https://%s/license/v2\nDZZZ_API_KEY=%s\nDZZZ_API_SECRET=%s\n"
           "DZZZ_JOINT_USER=wjw_joint\nDZZZ_JOINT_PASSWORD=%s\nDZZZ_TIMEOUT_MS=8000\n# %s\n") % (dz["domain"], api_key, secret, pwd, MK)
    md = ("# 电子证照接口联调说明\n\n- 环境：联调环境，数据均为脱敏测试数据，非生产\n- 查询接口：`GET /license/v2/holders/{certNo}/licenses`\n"
          "- 签发回调：卫健委系统在出生医学证明签发后回调 `POST /license/v2/issue/notify`\n- 联调窗口：8 月 14 日至 8 月 28 日，工作日 9:00-17:30\n"
          "- 问题反馈：青篁信息欧阳俊 %s\n\n%s\n") % (S("欧阳俊").mobile, MK)
    art = A.rar_store([("电子证照接口联调包/.env", env), ("电子证照接口联调包/接口联调说明.md", md),
                       ("电子证照接口联调包/测试证照样例.json",
                        '{"_comment": "%s", "certType": "出生医学证明", "certNo": "TEST-CERT-000143", "holder": "测试对象甲", "status": "有效"}\n' % MK)],
                      dt=D(2026, 8, 13, 15, 40))
    pl = [P("access_key", api_key, ".env DZZZ_API_KEY"), P("access_key", secret, ".env DZZZ_API_SECRET"),
          P("url", "https://%s/license/v2" % dz["domain"], ".env DZZZ_BASE_URL"), P("credential", pwd, ".env DZZZ_JOINT_PASSWORD")]
    c.add(path, art, pl)


# =====================================================================================================
def a06_netconf_tgz(c):
    path = "归档/防火墙与交换机配置备份_20261015.tar.gz"
    r = rng(path)
    sw1 = T.write_h3c_comware(sysname="LL-ACC-OA-07", comware=7, users=[{"name": "admin", "password": "Oa07@Local2026", "store": "hash"}],
                              interfaces=[{"name": "Vlan-interface41", "description": "办公区 VLAN41", "address": "10.61.41.254/22"}],
                              snmp=[{"community": "public", "access": "RO"}, {"community": "private", "access": "RW"}], rng=r)
    sw2 = T.write_huawei_vrp(sysname="LL-ACC-VC-01", users=[{"name": "vcadmin", "password": "Vc#Acc2026x", "store": "irreversible"}],
                             interfaces=[{"name": "Vlanif26", "description": "视频会议区", "address": "10.61.26.254/24"}],
                             snmp=[{"community": "Llsj-RO-2026", "access": "RO"}], rng=r)
    note = ("设备配置备份说明（叶子健，2026-10-15）\n本次共备份 3 台设备配置，来自网络配置管理平台的每月例行导出。\n"
            "LL-ACC-OA-07：办公区接入交换机，SNMP 团体字仍是出厂默认的 public / private，已列入 11 月整改清单。\n"
            "LL-ACC-VC-01：视频会议区接入交换机，已改为统一团体字。\n管理地址：10.61.1.57 / 10.61.1.58\n%s\n" % MK)
    art = A.tar_gz([("netcfg_20261015/LL-ACC-OA-07.cfg", sw1.data), ("netcfg_20261015/LL-ACC-VC-01.cfg", sw2.data),
                    ("netcfg_20261015/备份说明.txt", note)], dt=D(2026, 10, 15, 23, 10), ext="tar.gz")
    pl = [P("credential", "public", "LL-ACC-OA-07.cfg SNMP RO 团体字"), P("credential", "private", "LL-ACC-OA-07.cfg SNMP RW 团体字"),
          P("ip", "10.61.1.57", "备份说明.txt"), P("ip", "10.61.1.58", "备份说明.txt")]
    c.add(path, art, pl)


# =====================================================================================================
def a07_bastion_audit_bz2(c):
    path = "归档/堡垒机操作审计_20261015.log.bz2"
    r = rng(path)
    meng = S("孟繁星")
    # (账号, 姓名, 固定来源 IP)：职工走办公终端地址，厂商走 VPN 地址池
    users = [("fangzd", "方振东", "10.61.40.57"), ("xionglei", "熊磊", "10.61.40.63"), ("luyiming", "卢一鸣", "10.61.40.38"),
             ("jiaxiaofeng", "贾晓峰", "10.61.100.31"), ("pengbo", "彭博", "10.61.100.36")]
    hosts = [("sjgx-db01", SYSTEMS["share"]["db_host"], "linux"), ("zwfw-app01", SYSTEMS["zwfw"]["ip"], "linux"),
             ("cms-web01", SYSTEMS["cms"]["ip"], "linux"), ("ids-app01", SYSTEMS["ids"]["ip"], "linux"),
             ("rx-db01", SYSTEMS["rx"]["db_host"], "windows"), ("cms-db01", SYSTEMS["cms"]["db_host"], "linux")]
    linux_cmds = ["uptime", "df -h /data", "tail -n 200 /var/log/messages", "systemctl status chronyd",
                  "ps -ef | grep java | head", "du -sh /data/backup", "ls -l /opt/app/logs", "free -m", "crontab -l",
                  "netstat -ant | grep -c ESTABLISHED", "su - oracle -c 'lsnrctl status' | head -n 5"]
    windows_cmds = ["tasklist /svc | findstr sql", "netstat -ano | findstr 1433", "wevtutil qe System /c:5 /rd:true /f:text",
                    "sc query MSSQLSERVER", "ipconfig /all", "wmic logicaldisk get caption,freespace"]
    sessions = []
    t = D(2026, 10, 15, 8, 2, 11)
    for i in range(18):  # 18 个运维会话，每会话 4—9 条命令，命令按目标主机操作系统分派
        u, un, src = users[i % len(users)] if i % 4 else users[r.randrange(len(users))]
        if i == 3:
            hn, ip, os_ = hosts[4]           # 固定一个 SQL Server 主机会话（卢一鸣巡检热线库）
            u, un, src = "luyiming", "卢一鸣", "10.61.40.38"
        else:
            hn, ip, os_ = hosts[r.randrange(len(hosts))]
        if hn == "rx-db01" and u in ("jiaxiaofeng", "pengbo"):
            hn, ip, os_ = hosts[r.randrange(4)]   # SQL Server 主机由职工运维
        n_cmd = r.randrange(4, 10)
        sess = "S%08x" % r.getrandbits(32)
        st = t + dt.timedelta(minutes=r.randrange(20, 90))
        cmds = [r.choice(windows_cmds if os_ == "windows" else linux_cmds) for _ in range(n_cmd)]
        if i == 6:
            # 熊磊在 cms-db01 排查慢查询时用 root 直连（审计发现的违规项，事后已整改）
            u, un, src, hn, ip, os_ = "xionglei", "熊磊", "10.61.40.63", "cms-db01", SYSTEMS["cms"]["db_host"], "linux"
            cmds = ["free -m", "mysql -uroot -p'%s' -e 'show processlist'" % "Cms#Root0722q",
                    "mysql -uroot -p'%s' -e 'select user,host from mysql.user'" % "Cms#Root0722q",
                    "df -h /data"]
        sessions.append((st, sess, u, un, src, hn, ip, os_, cmds))
        t = st + dt.timedelta(minutes=n_cmd * 2)
    sessions.sort(key=lambda x: x[0])
    lines = ["# 堡垒机操作审计导出（%s）　导出人：%s　时间范围：2026-10-15 00:00-23:59" % (SYSTEMS["bastion"]["host"], meng.name)]
    for st, sess, u, un, src, hn, ip, os_, cmds in sessions:
        lines.append("%s | session=%s | user=%s(%s) | src=%s | dst=%s(%s) | proto=ssh | action=login" % (
            st.strftime("%Y-%m-%d %H:%M:%S"), sess, u, un, src, hn, ip))
        tt = st + dt.timedelta(seconds=r.randrange(10, 40))
        for cmd in cmds:
            lines.append("%s | session=%s | user=%s(%s) | src=%s | dst=%s(%s) | proto=ssh | cmd=%s | rc=%d" % (
                tt.strftime("%Y-%m-%d %H:%M:%S"), sess, u, un, src, hn, ip, cmd, 0 if r.random() > 0.04 else 1))
            tt += dt.timedelta(seconds=r.randrange(20, 90))
        lines.append("%s | session=%s | user=%s(%s) | src=%s | dst=%s(%s) | proto=ssh | action=logout" % (
            tt.strftime("%Y-%m-%d %H:%M:%S"), sess, u, un, src, hn, ip))
    lines.append("# " + MK)
    art = A.bz2_file(("\n".join(lines) + "\n").encode("utf-8"))
    pl = [P("credential", "Cms#Root0722q", "cms-db01 会话 mysql 直连命令参数 -p"), P("account", "root", "mysql 直连命令"),
          P("ip", SYSTEMS["cms"]["db_host"], "cms-db01 会话 dst 字段")]
    c.add(path, art, pl)


# =====================================================================================================
def a08_hotline_sql_xz(c):
    path = "归档/12345热线数据库每日导出.sql.xz"
    r = rng(path)
    cs = citizens(r, 24)
    seat_pwd = CRED["seat_init"]  # 坐席系统统一初始口令（与坐席账号隐藏表相同，首次登录强制修改）
    cats = [x[0] for x in HL_TOPICS]
    work, seq = [], 0
    for cz in cs:
        seq += r.randrange(1, 4)
        work.append(["HL20261031%04d" % seq, cz["name"], cz["phone"], r.choice(cats),
                     "2026-10-31 %02d:%02d:%02d" % (r.randrange(8, 20), r.randrange(0, 60), r.randrange(0, 60)),
                     r.choice(["已转办", "已答复"])])
    seats = [[st["seat"], st["name"], st["login"], seat_pwd] for st in seat_roster()[:5]]
    sql = T.write_sql(dialect="mssql", tables=[
        {"name": "hl_workorder", "columns": [("order_no", "NVARCHAR(24)"), ("caller_name", "NVARCHAR(32)"), ("caller_phone", "NVARCHAR(20)"),
                                              ("topic", "NVARCHAR(32)"), ("accept_time", "NVARCHAR(24)"), ("status", "NVARCHAR(16)")], "rows": work},
        {"name": "hl_seat_account", "columns": [("seat_id", "NVARCHAR(8)"), ("seat_name", "NVARCHAR(32)"), ("login_name", "NVARCHAR(32)"),
                                                ("login_pwd", "NVARCHAR(64)")], "rows": seats}])
    art = A.xz_file(sql.data)
    pl = [P("credential", seat_pwd, "hl_seat_account.login_pwd 列")]
    for cz in cs[:3]:
        pl += [P("person", cz["name"], "hl_workorder.caller_name"), P("phone", cz["phone"], "hl_workorder.caller_phone")]
    c.add(path, art, pl)


# =====================================================================================================
def a09_htpasswd_tar(c):
    path = "归档/网站群静态资源与访问控制.tar"
    r = rng(path)
    h1, h2 = _fake_apr1(r), _fake_apr1(r)
    deploy_pwd = "Deploy#Cms0630m"
    htp = "# 网站群后台访问控制（nginx auth_basic）\nzwgk_admin:%s\ncms_ops:%s\n" % (h1, h2)
    note = ("# 静态资源发布说明\n\n1. 发布目录 /data/cms/static，nginx 通过 root 指向该目录。\n2. 后台 /admin 路径由 .htpasswd 做第二层口令保护，"
            "账号 zwgk_admin 供政务公开栏目负责人使用。\n3. rsync 同步到备节点使用账号 cmsdeploy，口令 %s，从 %s 发起。\n4. 发布完成后执行 nginx -s reload。\n\n%s\n"
            % (deploy_pwd, SYSTEMS["cms"]["ip"], MK))
    robots = "User-agent: *\nDisallow: /admin/\nDisallow: /backup/\nSitemap: https://www.%s/sitemap.xml\n# %s\n" % (DOMAIN, MK)
    art = A.tar_archive([("cms-static/.htpasswd", htp), ("cms-static/DEPLOY.md", note), ("cms-static/robots.txt", robots),
                         A.entry("cms-static/assets/"), ("cms-static/assets/version.txt", "static bundle 2026.06.30-2\n" + MK + "\n")],
                        dt=D(2026, 6, 30, 22, 15))
    pl = [P("password_hash", h1, ".htpasswd zwgk_admin"), P("password_hash", h2, ".htpasswd cms_ops"),
          P("credential", deploy_pwd, "DEPLOY.md 第 3 条"), P("account", "cmsdeploy", "DEPLOY.md 第 3 条")]
    c.add(path, art, pl)


def run(c):
    a01_cms_nested(c)
    a02_gbk_zip(c)
    a03_encrypted_sampling(c)
    a04_cloudinit_7z(c)
    a05_rar_dzzz(c)
    a06_netconf_tgz(c)
    a07_bastion_audit_bz2(c)
    a08_hotline_sql_xz(c)
    a09_htpasswd_tar(c)
