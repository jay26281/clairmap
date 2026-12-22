//! 文本分流反例，以及在固定 main 提交上重放后得到的快照。
//! 用 `crates/clairmap-worker/scripts/replay-text-dispatch-main.sh` 独立核对快照。

use super::{Decision, choose};

const MAIN_REVISION: &str = "4d66d1d6ca4438c4c933966a8926ff83525c4bb1";

type Case<'a> = (&'a str, &'a [u8], Option<&'a str>, bool);

fn utf16_fixture(text: &str, bom: [u8; 2], encode: fn(u16) -> [u8; 2]) -> Vec<u8> {
    let mut bytes = bom.to_vec();
    bytes.extend(text.encode_utf16().flat_map(encode));
    bytes
}

fn with_cases<T>(run: impl FnOnce(&[Case<'_>]) -> T) -> T {
    let late_redis_prose = "requirepass sample-value\nmaxmemory 100mb\nappendonly yes\n".to_owned()
        + &"# 说明\n".repeat(205)
        + "Late reference text.\n";
    let name_then_date = "姓名\t日期\n张三\t2026-10-17\n李四\t2026-10-18\n王五\t2026-10-19\n";
    let date_and_level = "日期\t级别\n2026-10-17\tINFO\n2026-10-18\tWARN\n2026-10-19\tDEBUG";
    let english_keys = b"cache.max\t256m\rqueue.mode\tasync\rqueue.limit\t32\r";
    let nginx = b"user\twww-data;\nworker_processes\tauto;\npid\t/run/nginx.pid;\n";
    let redis = b"requirepass\tsample-value\nmaxmemory\t100mb\nappendonly\tyes\n";

    let redis_probe = b"requirepass fabricated\nmaxmemory 100mb\nappendonly yes\n";
    let redis_at_limit = [
        redis_probe.as_slice(),
        b"#",
        &vec![b'x'; 65_536 - redis_probe.len() - 1],
    ]
    .concat();
    let redis_over_limit = [redis_at_limit.as_slice(), b"x"].concat();
    let mut redis_utf16 = vec![0xff, 0xfe];
    redis_utf16.extend("#   中文😀\r\n\r   requirepass\t  模拟😀:凭据==  \r\nmasterauth\tOtherOnly==\rappendonly yes\n".encode_utf16().flat_map(u16::to_le_bytes));

    let mut redis_utf16be = vec![0xfe, 0xff];
    redis_utf16be.extend("#   示例😀\r\n  requirepass\t \"示例😀:\\\"abc==\"\r\nmasterauth\tfoo:bar==\rappendonly no\nrename-command CONFIG \"\"".encode_utf16().flat_map(u16::to_be_bytes));

    let table = "账号\t部门\n甲\t技术\n乙\t行政\n";
    let preface_at_limit = format!("{}\n{table}", "说".repeat(200));
    let preface_over_limit = format!("{}\n{table}", "说".repeat(201));
    let prefaced_crlf = "账号导出说明\r\n账号\t部门\r\n甲\t技术\r\n乙\t行政\r\n";
    let prefaced_cr = "账号导出说明\r账号\t部门\r甲\t技术\r乙\t行政\r";
    let prefaced_le = utf16_fixture(prefaced_crlf, [0xff, 0xfe], u16::to_le_bytes);
    let prefaced_be = utf16_fixture(prefaced_cr, [0xfe, 0xff], u16::to_be_bytes);
    let forbidden_le = utf16_fixture(
        &prefaced_crlf.replacen("账号\t", "$账号\t", 1),
        [0xff, 0xfe],
        u16::to_le_bytes,
    );
    let forbidden_be = utf16_fixture(
        &prefaced_cr.replacen("账号\t", "账号#\t", 1),
        [0xfe, 0xff],
        u16::to_be_bytes,
    );
    let unequal_row = "乙\t行政\t经理\n";
    let unequal_at_sixty = "姓名\t部门\n".to_owned() + &"甲\t技术\n".repeat(58) + unequal_row;
    let unequal_at_sixty_one = "姓名\t部门\n".to_owned() + &"甲\t技术\n".repeat(59) + unequal_row;
    let cr_log = b"service\tINFO\tstarted\r10:00:01\tINFO\tcontinue\r10:00:02\tWARN\tretry\r10:00:03\tERROR\tfailed\r";
    let cr_config = b"[service]\rmode\tfast\rmax-items\t32\rcache-path\t\"/tmp/local data\"\r";
    let english_account_table = b"Account\tDepartment\nuser.one\tSales\nuser.two\tHR\n";
    let reordered_directives =
        b"cache.mode\tasync\ncache.label\t\"edge gateway\"\ncache.path\t'/srv/shared cache'\n";
    let bilingual_accounts = "Account\t部门\nuser.one\tSales\nuser.two\tHR\n";
    let old_config_two = b"mode\tfast\rworkers\t4\ntimeout=30\t#seconds\n";
    let old_config_three = b"mode\tfast\tA\rworkers\t4\tB\ntimeout=30\t#seconds\tC\n";
    let config_lf = "配置 参数\t标记\t状态\nmode=fast\tA\t使用\nlevel=info\tB\t停用\n";
    let config_cr = config_lf.replace('\n', "\r");
    let config_crlf = config_lf.replace('\n', "\r\n");
    let ordinary_lf = config_lf.replace('=', "-");
    let ordinary_cr = ordinary_lf.replace('\n', "\r");
    let ordinary_crlf = ordinary_lf.replace('\n', "\r\n");
    let listen_rows =
        "指令\t参数\t选项\nlisten\t80\tdefault_server\nserver_name\tapp.example\tpublic\n";
    let listen_as_config = format!("[server]\n{listen_rows}");
    let listen_as_table = format!("server\n{listen_rows}");
    let triple = "姓名\t部门\t小组\n甲\t技术\t一组\n乙\t行政\t二组\n";
    let triple_late = "姓名\t部门\t小组\n".to_owned() + &"甲\t技术\t一组\n".repeat(58);
    let bad_width = "乙\t行政\t二组\t经理\n";
    let triple_sixty = format!("{triple_late}{bad_width}");
    let triple_sixty_one = format!("{triple_late}甲\t技术\t一组\n{bad_width}");
    let triple_long_preface = format!("{}\n{triple}", "说".repeat(200));
    let triple_overlong_preface = format!("{}\n{triple}", "说".repeat(201));
    let triple_crlf = triple.replace('\n', "\r\n");
    let triple_cr = triple.replace('\n', "\r");
    let triple_le = utf16_fixture(&triple_crlf, [0xff, 0xfe], u16::to_le_bytes);
    let triple_be = utf16_fixture(&triple_cr, [0xfe, 0xff], u16::to_be_bytes);
    let known_rows = "甲\t技术\t一组\n乙\t行政\t二组\n";
    let known_body_log = "日期\t部门\t备注\n2026-10-17\tINFO\tstarted\n2026-10-18\tWARN\tretry\n2026-10-19\tERROR\tfailed\n";
    let known_body_config =
        "说明 字段\t账号\t部门\nworkers=4\tlimit\tprocesses\ntimeout=30\tlimit\tseconds\n";
    let body_log_short = format!("Report\n{known_body_log}");
    let body_log_long = format!("Report\nService\n{known_body_log}");
    let body_config_short = format!("Report\n{known_body_config}");
    let body_config_long = format!("Report\nService\n{known_body_config}");
    let body_config_cr = body_config_long.replace('\n', "\r");
    let review_log =
        "2026-10-17\tINFO\tstarted\n2026-10-18\tWARN\tretry\n2026-10-19\tERROR\tfailed\n";
    let review_config =
        "SetEnv\tAPP_MODE\tprod\nworkers=4\tlimit\tprocesses\ntimeout=30\tlimit\tseconds\n";
    let review_log_short = format!("Report\nService\n{review_log}");
    let review_log_long = format!("Report\nService\nActivity\n{review_log}");
    let review_config_short = format!("Report\n{review_config}");
    let review_config_long = format!("Report\nService\n{review_config}");

    // 名称、原始字节、扩展名、按正面规则转为 TSV。
    #[rustfmt::skip]
        let cases: &[Case<'_>] = &[
            ("传统 INI", b"[service]\r\nrequirepass = shown-in-docs\r\nmaxmemory = 100mb\r\nappendonly = yes\r\n", Some("conf"), false),
            ("无后缀配置优先", b"setting=one\tmore rows\noption=two\tmore rows\n", None, false),
            ("TXT 的配置形状否决 TSV", b"setting=one\tmore rows\noption=two\tmore rows\n", Some("txt"), false),
            ("英文键值显式 TSV", english_keys, Some("tsv"), false),
            ("三行英文说明", b"requirepass sets the login password\nmaxmemory limits memory usage\nappendonly controls the log\n", Some("conf"), false),
            ("单词夹在英文说明中", b"Field reference only.\nValues show defaults.\nNo passwords here.\nrequirepass optional\nmaxmemory 100mb\nappendonly yes\nEnd of reference.\n", Some("conf"), false),
            ("指令后混入说明", b"requirepass sample-value\r\nmaxmemory 100mb\r\nappendonly yes\r\nUsage notes only.\n", Some("conf"), false),
            ("注释之后仍核对末行", late_redis_prose.as_bytes(), Some("conf"), false),
            ("未知指令", b"requirepass sample-value\r\nmaxmemory 100mb\r\nappendonly yes\r\none_unknown yes\n", Some("conf"), false),
            ("错误 daemonize 值", b"requirepass sample-value\r\nmaxmemory 100mb\r\nappendonly yes\r\ndaemonize sometimes\n", Some("conf"), false),
            ("句子不是口令参数", b"requirepass sets the login password\nmaxmemory 100mb\nappendonly yes\n", Some("conf"), false),
            ("非大小参数", b"requirepass sample-value\nmaxmemory giant\nappendonly yes\n", Some("conf"), false),
            ("非布尔参数", b"requirepass sample-value\nmaxmemory 100mb\nappendonly sometimes\n", Some("conf"), false),
            ("非端口参数", b"requirepass sample-value\nmaxmemory 100mb\nappendonly yes\nport serves clients\n", Some("conf"), false),
            ("端口参数", b"requirepass sample-value\nmaxmemory 100mb\nappendonly yes\nport 6380\n", Some("conf"), false),
            ("单独的 requirepass", b"requirepass sample-value\n", Some("conf"), false),
            ("注释掉的 requirepass", b"# requirepass sample-value\nmaxmemory 128mb\nmaxmemory-policy allkeys-lru\n", Some("conf"), false),
            ("大小写与混合换行", "#   说明\r\n\r\n\tReQuIrEpAsS sample-value\rMAXMEMORY 100MB\n  APPENDONLY YES".as_bytes(), Some("conf"), false),
            ("仅 CR 换行", b"maxmemory 100mb\rappendonly yes\rrequirepass sample==", Some("conf"), false),
            ("值含冒号", b"maxmemory 100mb\nappendonly yes\nrequirepass sample:value\n", Some("conf"), false),
            ("值以等号结尾", b"maxmemory 100mb\nappendonly yes\nrequirepass sample==\n", Some("conf"), false),
            ("Tab 与多个尾等号", b"requirepass\tsample-a==\nmasterauth\tsample-b==\nappendonly\tyes", Some("conf"), false),
            ("缩进及混合换行的 Tab 口令", b"\tREQUIREPASS\talpha==\r\n  MaStErAuTh\t beta:gamma==\r APPENDONLY\tnO\n", Some("conf"), false),
            ("空行分隔的缩进段落", "\t第一段。\n\n\t第二段。\n\n\t第三段。\n".as_bytes(), Some("txt"), false),
            ("缩进的竖线分隔文本", "\t甲|乙\n\t丙|丁\n".as_bytes(), Some("txt"), false),
            ("行尾 Tab 空白", "第一行\t \n第二行\t \n".as_bytes(), Some("txt"), false),
            ("末列间歇缺值", "账号\t姓名\t部门\nuser.one\t甲\t\nuser.two\t乙\t行政\nuser.three\t丙\t\n".as_bytes(), Some("txt"), false),
            ("首列交替留空的层级表", "部门\t姓名\t状态\n研发\t甲\t在职\n\t乙\t在职\n\t丙\t在职\n行政\t丁\t离职\n\t戊\t在职\n".as_bytes(), Some("txt"), false),
            ("首尾引号内的制表符", "\"甲\t乙\"\t值\t\"一\t二\"\r\"丙\t丁\"\t数\t\"三\t四\"\r".as_bytes(), Some("txt"), false),
            ("全表首列空", "\t甲\t乙\r\n\t丙\t丁\r\n\t戊\t己\r\n".as_bytes(), Some("txt"), false),
            ("全表末列空，前面有标题", "目录\n甲\t乙\t \n丙\t丁\t\n戊\t己\t\n".as_bytes(), Some("txt"), false),
            ("首列是引号包住的空白", "\" \t \"\t甲\t乙\n\"\"\t丙\t丁\n".as_bytes(), Some("txt"), false),
            ("首列为方括号级别的短日志", b"[INFO]\tstarted\n[WARN]\tretry\n[ERROR]\tfailed", None, false),
            ("两行时间戳与级别", b"2026-10-17 10:00:00\tINFO\tstart\n2026-10-17 10:00:01\tWARN\tretry", Some("txt"), false),
            ("时间在第二列", b"INFO\t2026-10-17 10:00:00\tstarted\nWARN\t2026-10-17 10:00:01\tretry\nERROR\t2026-10-17 10:00:02\tfailed", None, false),
            ("主机名在第一列", b"node-a\t2026-10-17 10:00:00\tINFO\tstarted\nnode-b\t2026-10-17 10:00:01\tWARN\tretry\nnode-a\t2026-10-17 10:00:02\tERROR\tfailed", Some("txt"), false),
            ("时间在末列，级别大小写混合", b"started\t node-a\t [dEbUg] \t10:00:00\r\nretry\t node-b\t warning \t10:00:01\r\nstop\t node-c\t fatal \t10:00:02\r\n", Some("txt"), false),
            ("仅 CR 换行的短日志", b"start\t[trace]\t12:30:00\rretry\t eRrOr \t12:30:01\r", None, false),
            ("普通行也提供日志证据", "服务\t日期\t情况\n主机\t2026-10-17 10:00:00\tINFO started\n2026-10-17 10:00:01 ERROR failed".as_bytes(), Some("txt"), false),
            ("有标题的无级别审计日志", "设备审计记录\n2026-10-17 10:00:00\tnode-a\tlogin\n2026-10-17 10:00:01\tnode-b\tlogout\n2026-10-17 10:00:02\tnode-a\tlogin".as_bytes(), None, false),
            ("首行就是无级别日志记录", b"node-a 2026-10-17 10:00:00\tlogin\r\nnode-b 2026-10-17 10:00:01\tlogout\r\nnode-a 2026-10-17 10:00:02\tlogin", Some("txt"), false),
            ("时间为表格数据", "设备\t时间\t状态\r\n甲\t2026-10-17 10:00:00\t在线\r\n乙\t2026-10-17 10:00:01\t离线\r\n丙\t2026-10-17 10:00:02\t在线".as_bytes(), None, false),
            ("姓名和日期", name_then_date.as_bytes(), Some("txt"), false),
            ("无后缀姓名和日期", name_then_date.as_bytes(), None, false),
            ("日期在首列", "日期\t姓名\r\n2026-10-17\t张三\r\n2026-10-18\t李四\r\n2026-10-19\t王五\r\n".as_bytes(), Some("txt"), false),
            ("无后缀日期在首列", "日期\t姓名\n2026-10-17\t张三\n2026-10-18\t李四".as_bytes(), None, false),
            ("有日期和级别的真表沿用旧分流", date_and_level.as_bytes(), Some("txt"), false),
            ("显式 TSV 的日期级别表", date_and_level.as_bytes(), Some("tsv"), false),
            ("Tab 分隔的 nginx 指令", nginx, None, false),
            ("TXT 的 nginx 指令", nginx, Some("txt"), false),
            ("无后缀 Tab 分隔的 Redis 指令", redis, None, false),
            ("TXT 的 Redis 指令", redis, Some("txt"), false),
            ("CONF 的 Redis 指令", redis, Some("conf"), false),
            ("无口令的 Redis 指令", b"maxmemory\t100mb\nappendonly\tyes\nport\t6379", None, false),
            ("换一组 nginx 指令", b"client_max_body_size\t8m;\nsendfile\ton;\ntcp_nopush\ton;", Some("txt"), false),
            ("点、横杠、下划线和多记号分号", b"  Net.Scope_2\talpha beta ;\r\nretry-ms\t300\r\nLIMIT_3\t42", None, false),
            ("多数值还是单记号", "timeout\t 快速重试 \rpath-cache\t /srv/data/\rmax-jobs\t32".as_bytes(), Some("txt"), false),
            ("首行第二格有两个词", "timeout\t 快速 重试 \rpath-cache\t /srv/data/\rmax-jobs\t32".as_bytes(), Some("txt"), false),
            ("引号包住单个参数", b"cache.label\t\"edge gateway\"\r\ncache.path\t'/srv/shared cache'\r\ncache.mode\tasync", Some("txt"), false),
            ("双引号参数在首行 cache.label", b"cache.label\t\"edge gateway\"\ncache.path\t'/srv/shared cache'\ncache.mode\tasync\n", None, false),
            ("单引号参数在首行 cache.path", b"cache.path\t'/srv/shared cache'\ncache.label\t\"edge gateway\"\ncache.mode\tasync\n", Some("txt"), false),
            ("英文键值表沿用旧分流", english_keys, Some("txt"), false),
            ("多词说明表", "名称\t说明\nnetwork\t本地 网络\nmode\t双机 运行".as_bytes(), None, false),
            ("首尾非空分布在不同行", "\t第一段。\n\n第二段。\t\n\n\t第三段。\n\n第四段。\t\n".as_bytes(), Some("txt"), false),
            ("末行引号未闭合", "账号\t部门\nuser.one\t财务\nuser.two\t\"未闭合\n".as_bytes(), Some("txt"), false),
            ("节名和带 Tab 的赋值", "[service]\r\nmode=sync\tdaily\r\nlimit=2\titems\r\n".as_bytes(), None, false),
            ("中间夹未知指令", "requirepass fabricated\none_unknown yes\r\nmaxmemory 100mb\nappendonly yes\n".as_bytes(), Some("conf"), false),
            ("最后一行是 include", "requirepass fabricated\nmaxmemory 100mb\nappendonly yes\ninclude extra.conf\n".as_bytes(), Some("conf"), false),
            ("刚好在字节限额内", redis_at_limit.as_slice(), Some("conf"), false),
            ("超过字节限额一个字节", redis_over_limit.as_slice(), Some("conf"), false),
            ("带 BOM 的混合换行 Redis", redis_utf16.as_slice(), Some("conf"), false),
            ("中间列全空", "账号\t\t部门\ruser.one\t\t研发\r\nuser.two\t\t行政\n".as_bytes(), Some("txt"), false),
            ("补齐后最右列全空", "甲\t乙\t\n丙\t丁\t\n戊\t己\n".as_bytes(), Some("txt"), false),
            ("引号圈住的中间空列", "姓名\t代号\t城市\r\n张三\t\"\"\t杭州\r李四\t\"\"\t苏州".as_bytes(), Some("txt"), false),
            ("半数有级别，纯 LF", "2026-10-17 10:00:00\tINFO\tstarted\n2026-10-17 10:00:01\t-\tconnected\n2026-10-17 10:00:02\tWARN\tretry\n2026-10-17 10:00:03\t-\tclosed\n".as_bytes(), None, false),
            ("半数有级别，混合换行", "2026-10-17 10:00:00\tINFO\tstarted\r2026-10-17 10:00:01\t-\tconnected\r\n2026-10-17 10:00:02\tWARN\tretry\r2026-10-17 10:00:03\t-\tclosed\n".as_bytes(), None, false),
            ("半数有级别，另半是缩进续行", "2026-10-17 10:00:00\tINFO\tstarted\n\t\tfirst detail\n2026-10-17 10:00:02\tWARN\tretry\n\t\tsecond detail\n".as_bytes(), None, false),
            ("数字工号与姓名", "账号\t姓名\n100001\t甲\n100002\t乙\n100003\t丙\n".as_bytes(), Some("txt"), false),
            ("重复指令含多个参数", "proxy_set_header\tHost\t$host;\nproxy_set_header\tX-Real-IP\t$remote_addr;\nproxy_set_header\tX-Forwarded-For\t$proxy_add_x_forwarded_for;\n".as_bytes(), None, false),
            ("多个 Tab 对齐指令", "maxmemory\t\t100mb\nappendonly\t\tyes\nport\t\t6379\n".as_bytes(), Some("txt"), false),
            ("纯数字序号与账号", "序号\t账号\n1\tuser.one\n2\tuser.two\n3\tuser.three\n".as_bytes(), Some("txt"), false),
            ("隔行的空白与引号空串", "\t\"首项\"\r\"次项\"\t\"\"\r\n \t\"三项\"\n\"末项\"\t ".as_bytes(), Some("txt"), false),
            ("完整行后还有未闭合的多行引用", "对象\t归属\r\n甲\t研发\n乙\t\"未闭合\r尾文".as_bytes(), None, false),
            ("混合换行的节名和赋值", "[profile]\nmode=standby\tmanual\r\nretry=on\tqueued\n".as_bytes(), None, false),
            ("四行里只有两行宽度相同", "名字\t处室\r\n额外说明\n甲\t行政\r乙\t一组\t启用".as_bytes(), Some("txt"), false),
            ("三列只有单格且占位交错", "\t\t右一\r左二\t\t\r\n\t中三\t\n\t\t右四".as_bytes(), Some("txt"), false),
            ("大小写混用但出现未知指令", "\tREQUIREPASS  demo-value\rMaXmEmOrY  100MB\r\nlog_notice yes\nAPPENDONLY YES".as_bytes(), Some("conf"), false),
            ("分数不是 Redis 大小参数", "requirepass demo-value\r\nmaxmemory 1.5gb\rappendonly yes".as_bytes(), Some("conf"), false),
            ("带空格的单个引号参数", "REQUIREPASS  \"demo phrase\"\r\nAPPENDONLY no\nmaxmemory 100mb\rport\t65535".as_bytes(), Some("conf"), false),
            ("仅一类佐证重复出现", "requirepass demo-value\r\nAppendOnly yes\nAPPENDONLY no\rport 6379".as_bytes(), Some("conf"), false),
            ("超过端口数值范围", "requirepass sample:value\nmaxmemory 100mb\r\nappendonly no\rport 65536".as_bytes(), Some("conf"), false),
            ("短行末格无法填充第四列", "甲\t乙\t丙\t\"\"\r丁\t戊\t己\t\r\n庚\t辛\t壬\t　\n癸\t子\t丑".as_bytes(), Some("txt"), false),
            ("中间留空的数字工号表", "员工\t\t状态\n2501\t\t在职\r\n2502\t\t离职\r2503\t\t在职".as_bytes(), Some("txt"), false),
            ("中间与两侧的空值分布不同", "部门\t\t姓名\n甲组\t\t张三\r\n\t留存\t李四\r乙组\t\t王五".as_bytes(), None, false),
            ("仅表头填了最右列", "姓名\t城市\t备注\r\n甲\t杭州\t\r乙\t苏州".as_bytes(), Some("txt"), false),
            ("唯一较宽的行尾只有空白", "甲\t乙\t丙\n丁\t戊\t己\r庚\t辛\t壬\r\n癸\t子\t丑\t".as_bytes(), Some("txt"), false),
            ("级别占半数且时间在末列", "node-a\tINFO\t12:00:01\rnode-b\t-\t12:00:02\r\nnode-a\t-\t12:00:03\rnode-b\tWaRn\t12:00:04\n".as_bytes(), None, false),
            ("前两列都较长的带级别日志", "listener-main-service-with-long-name\tstarted for node-main-east\t[ERROR] 12:01:01\r\nlistener-main-service-with-long-name\tfinished for node-main-west\tINFO 12:01:02".as_bytes(), Some("txt"), false),
            ("少数级别但无表头的时间记录", "12:00:01\tINFO\t启动\r12:00:02\t–\t就绪\r\n12:00:03\t–\t结束\n".as_bytes(), Some("txt"), false),
            ("同宽表头和少数级别词", "时间\t状态\t次数\r\n12:00:01\tINFO\t2\n12:00:02\t启用\t3\r12:00:03\t禁用\t1".as_bytes(), Some("txt"), false),
            ("只有级别词而无时间", "状态\t姓名\t次数\nINFO\t张三\t2\r\nWARN\t李四\t3\rERROR\t王五\t1".as_bytes(), Some("txt"), false),
            ("纯数字含分隔符的编号", "编号\t名称\r100.001\t甲\r\n100-002\t乙\n100003\t丙".as_bytes(), Some("txt"), false),
            ("三列有分号但首列各不相同", "键\t单位\t名称\rtoken-a\t组甲\t说明一;\nitem-b\t组乙\t说明二;\r\njob-c\t组丙\t说明三;".as_bytes(), Some("txt"), false),
            ("带分号的多参数指令跨大小写重复", "MAP_VALUE\targ-one\talpha;\rmap_value\targ-two\tbeta;\r\nMap_Value\targ-three\tgamma;\n".as_bytes(), None, false),
            ("空白对齐和单个引号参数", "cache-path\t \t\t \"/tmp/local data\"\rcache.size\t\t256m\r\nCACHE_MODE\t \tasync\n".as_bytes(), Some("txt"), false),
            ("重复首列且末列无分号的三列表", "编号\t位置\t状态\r\nsensor-1\t南区\t启用\rsensor-1\t北区\t停用\nsensor-1\t东区\t启用".as_bytes(), Some("txt"), false),
            // 评审的追加输入，保留原始字节。
            ("R1", "# Option support matrix (documentation only)\nrequirepass optional\nmasterauth optional\nrename-command not supported\n".as_bytes(), Some("conf"), false),
            ("R2", "# Option support matrix (documentation only)\nrequirepass optional\nmasterauth optional\nrename-command --- unsupported\n".as_bytes(), Some("conf"), false),
            ("R3", "# Option support matrix (documentation only)\nrequirepass optional\nmasterauth optional\nrename-command not currently supported\n".as_bytes(), Some("conf"), false),
            ("R4", "requirepass optional\nmaxmemory 100mb\nreplicaof ... 6379\n".as_bytes(), Some("conf"), false),
            ("R5", "requirepass optional\nmaxmemory 18446744073709551615gb\nappendonly yes\n".as_bytes(), Some("conf"), false),
            ("R6", "requirepass optional\nmaxmemory 18446744073709551616gb\nappendonly yes\n".as_bytes(), Some("conf"), false),
            ("R7", "requirepass fabricated\r\nport 6350\rsave 90 1\nlogfile \"\"\ndir /tmp\rbind 127.0.0.1\ndaemonize no\n".as_bytes(), Some("conf"), false),
            ("R8", "requirepass fabricated\r\nappendonly no\nmaxmemory 5mb\rreplicaof example.invalid 65536\r".as_bytes(), Some("conf"), false),
            ("R9", "requirepass fabricated\r\nappendonly no\nmaxmemory 5mb\rbind 300.0.0.1\r".as_bytes(), Some("conf"), false),
            ("R10", "requirepass \"not closed\nappendonly yes\nmaxmemory 100mb\n".as_bytes(), Some("conf"), false),
            ("R11", "requirepass \"sample\" another\nappendonly yes\nmaxmemory 100mb\n".as_bytes(), Some("conf"), false),
            ("R12", "requirepass \"\"\nappendonly yes\nmaxmemory 100mb\n".as_bytes(), Some("conf"), false),
            ("R13", redis_utf16be.as_slice(), Some("conf"), false),
            ("R14", "requirepass\t fictional:value== \nappendonly yes\nmaxmemory 100mb\n".as_bytes(), Some("conf"), false),
            ("R15", "requirepass\tfake1==\nmasterauth\tfake2==\nappendonly\tyes\ninclude\tmore.conf\n".as_bytes(), Some("conf"), false),
            ("R16", "# Option support matrix (documentation only)\nrequirepass optional\nmasterauth optional\nrename-command is deprecated\n".as_bytes(), Some("conf"), false),
            ("R17", "requirepass fake\nmaxmemory 100mb\nappendonly yes\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\n# header\r\nThis is NOT a config.\n".as_bytes(), Some("conf"), false),
            ("R18", "requirepass fake\nmaxmemory 100mb\nappendonly yes\nrename-command CONFIG \"\"\nreplicaof node.invalid 6379\n".as_bytes(), Some("conf"), false),
            ("R19", "# 支持情况，非配置\nrequirepass 可选\nmasterauth 可选\nrename-command 不支持\n".as_bytes(), Some("conf"), false),
            ("R20", "requirepass fake\nmaxmemory 100mb\nappendonly yes\nrename-command DEL \"unterminated\n".as_bytes(), Some("conf"), false),
            ("T1", "账号\t\t部门\ruser.one\t\tSales\r\nuser.two\t\tHR\n".as_bytes(), Some("txt"), false),
            ("T2", "账号\t姓名\t状态\nuser.one\t甲\tactive\nuser.two\t\tinactive\nuser.three\t\tactive\nuser.four\t\tactive\n".as_bytes(), Some("txt"), false),
            ("T3", "账号\t姓名\t状态\nuser.one\t甲\t在职\nuser.two\t\t离职\nuser.three\t\t在职\nuser.four\t\t在职\n".as_bytes(), Some("txt"), false),
            ("T4", "账号\t姓名\t状态\nuser.one\t甲\tactive\nuser.two\t乙\tinactive\nuser.three\t\tactive\nuser.four\t\tactive\n".as_bytes(), Some("txt"), false),
            ("T5", "账号\t姓名\t状态\nuser.one\t甲\tactive\nuser.two\t甲\nuser.three\t乙\nuser.four\t丙\tactive\nuser.five\t丁\tactive\n".as_bytes(), Some("txt"), false),
            ("G1", "proxy_set_header\tHost\t$host;\nadd_header\tX-Flag\ton;\nset\t$mode\tlive;\n".as_bytes(), None, false),
            ("G3", "worker_processes\tauto;\n# owner\tops team\n# service\tinternal only\nhttp\t{\n".as_bytes(), Some("txt"), false),
            ("G4", "proxy_set_header\tHost\t$host;\nproxy_set_header\tX-Flag\ton;\nset\t$mode\tlive;\n".as_bytes(), None, false),
            ("L1", "2026-10-17 10:00:01\tnode-a\tlogin\n2026-10-17 10:00:02\tnode-a\tlogout\n".as_bytes(), None, false),
            ("L2", "[INFO] service\tstarted successfully\n[WARN] service\tconnection lost\n[ERROR] service\tretries exhausted\n".as_bytes(), Some("txt"), false),
            ("L3", "10:00:01\tINFO\tstart\n\t\tfirst part\n\t\tsecond part\n10:00:02\tWARN\tstop\n\t\tthird part\n\t\tlast part\n".as_bytes(), None, false),
            ("L4", "10:00:01\tINFO\tstart\n10:00:02\t-\tprobe\n10:00:03\t-\tprobe\n10:00:04\tWARN\tstop\n10:00:05\t-\tprobe\n10:00:06\t-\tprobe\n".as_bytes(), None, false),
            ("P1", "\t第一段。\n\n第二段。\t\n\n第三段写到这里，\t继续下一句。\n\n第四段。\t\n".as_bytes(), Some("txt"), false),
            ("P2", "\t第一段。\n\n第二段。\t\n\n第三段写到这里，继续下一句。\n\n第四段。\t\n".as_bytes(), Some("txt"), false),
            ("P3", "\t第一段。\n\n第二段。\t\n\n第三段写到这里，\t继续下一句。\n\n第四段。\t\n\n\t第五段。\n\n第六段。\t\n".as_bytes(), Some("txt"), false),
            // 表头规则的边界。
            ("列名十六字符", "abcdefghijklmnop\t部门\n甲\t技术\n乙\t行政\n".as_bytes(), Some("txt"), false),
            ("列名十七字符", "abcdefghijklmnopq\t部门\n甲\t技术\n乙\t行政\n".as_bytes(), Some("txt"), false),
            ("两列重名", "姓名\t姓名\n甲\t技术\n乙\t行政\n".as_bytes(), Some("txt"), false),
        ("引号解码后重名", "\"姓\"\"名\"\t姓\"名\n甲\t技术\n乙\t行政\n".as_bytes(), Some("txt"), false),
            ("纯数字列名", "2026\t部门\n甲\t技术\n乙\t行政\n".as_bytes(), Some("txt"), false),
            ("同宽注释行", "姓名\t部门\n甲\t技术\n乙\t行政\n#说明\t保留\n".as_bytes(), Some("txt"), false),
            ("引号包住列名", "\"姓名\"\t\"部门\"\n甲\t技术\n乙\t行政\n".as_bytes(), Some("txt"), false),
            ("无引号表头", "用途\t部门\n备份\t技术\n预算\t行政\n".as_bytes(), Some("txt"), false),
            ("表头仅多了双引号", "用途\t部\"门\n备份\t技术\n预算\t行政\n".as_bytes(), Some("txt"), false),
            ("表头仅多了单引号", "用途\t部'门\n备份\t技术\n预算\t行政\n".as_bytes(), Some("txt"), false),
            ("仅数据格含引号", "用途\t部门\n备份\t\"技术\"\n预算\t行政\n".as_bytes(), Some("txt"), false),
            ("英文列名下有非 ASCII 数据", "Account\tDepartment\nuser.one\t销售\nuser.two\tHR\n".as_bytes(), Some("txt"), false),
        ("无表头的两行文本表", "甲\t研发\n乙\t运维\n".as_bytes(), Some("txt"), false),
        ("无后缀无表头的两行账号表", "100101\t甲\r100102\t乙".as_bytes(), None, false),
            // 前言、表头字符和换行／编码边界。
            ("三行前言", "说明一\n说明二\n说明三\n账号\t部门\n甲\t技术\n乙\t行政\n".as_bytes(), Some("txt"), false),
            ("四行前言", "说明一\n说明二\n说明三\n说明四\n账号\t部门\n甲\t技术\n乙\t行政\n".as_bytes(), Some("txt"), false),
            ("前言没有 Tab", "使用说明\n账号\t部门\t姓名\n甲\t技术\t李四\n乙\t行政\t张三\n".as_bytes(), None, false),
            ("前言含一个 Tab", "使用\t说明\n账号\t部门\t姓名\n甲\t技术\t李四\n乙\t行政\t张三\n".as_bytes(), None, false),
            ("前言恰好两百字符", preface_at_limit.as_bytes(), Some("txt"), false),
            ("前言超过上限一字符", preface_over_limit.as_bytes(), Some("txt"), false),
            ("左方括号在列名内部", "账号[本级]\t部门\n甲\t技术\n乙\t行政\n".as_bytes(), Some("txt"), false),
            ("左方括号开头", "[本级]账号\t部门\n甲\t技术\n乙\t行政\n".as_bytes(), Some("txt"), false),
            ("列名含美元符号", "账$号\t部门\n甲\t技术\n乙\t行政\n".as_bytes(), Some("txt"), false),
            ("列名含左花括号", "账{号\t部门\n甲\t技术\n乙\t行政\n".as_bytes(), Some("txt"), false),
            ("列名含右花括号", "账}号\t部门\n甲\t技术\n乙\t行政\n".as_bytes(), Some("txt"), false),
            ("列名含井号", "账#号\t部门\n甲\t技术\n乙\t行政\n".as_bytes(), Some("txt"), false),
            ("UTF-16LE 前言与表头", &prefaced_le, Some("txt"), false),
            ("UTF-16LE 禁用列名", &forbidden_le, Some("txt"), false),
            ("UTF-16BE 前言与表头", &prefaced_be, None, false),
            ("UTF-16BE 禁用列名", &forbidden_be, None, false),
            ("纯 CR 三行前言", "前一\r前二\r前三\r账号\t部门\r甲\t技术\r乙\t行政".as_bytes(), Some("txt"), false),
            ("纯 CR 四行前言", "前一\r前二\r前三\r前四\r账号\t部门\r甲\t技术\r乙\t行政".as_bytes(), Some("txt"), false),
            ("CRLF 前言与规整表", prefaced_crlf.as_bytes(), Some("txt"), false),
            ("CRLF 表中有注释", "账号导出说明\r\n账号\t部门\r\n甲\t技术\r\n# 注释\r\n乙\t行政\r\n".as_bytes(), Some("txt"), false),
            ("全英文表头与数字工号", b"ID\tName\r\n100001\tAlice\r\n100002\tBob\r\n", None, false),
            ("有前言的两列英文单记号", b"Profile settings\rkey-one\tfast\rkey-two\tslow\rkey-three\tdefault\r", None, false),
            ("仅表头含等号", "账=号\t部门\n甲\t技术\n乙\t行政\n".as_bytes(), Some("txt"), false),
            ("同表头去掉等号", "账号\t部门\n甲\t技术\n乙\t行政\n".as_bytes(), Some("txt"), false),
            ("第六十行异宽", unequal_at_sixty.as_bytes(), Some("txt"), false),
            ("第六十一行异宽", unequal_at_sixty_one.as_bytes(), Some("txt"), false),
            ("单列三行", "姓名\n甲\n乙\n".as_bytes(), Some("txt"), false),
            ("同样本加一列", "姓名\t处室\n甲\t技术\n乙\t行政\n".as_bytes(), Some("txt"), false),
            ("同宽三行有配置证据", "参数\t标记\nmode=fast\tA\nlevel=info\tB\n".as_bytes(), Some("txt"), false),
            ("同宽三行无配置证据", "参数\t标记\nmode-fast\tA\nlevel-info\tB\n".as_bytes(), Some("txt"), false),
            ("纯 CR 日志无后缀", cr_log, None, false),
            ("纯 CR 日志 TXT", cr_log, Some("txt"), false),
            ("纯 CR 配置无后缀", cr_config, None, false),
            ("纯 CR 配置 TXT", cr_config, Some("txt"), false),
            ("混合换行配置 TXT", b"[service]\r\nmode\tfast\rmax-items\t32\ncache-path\t\"/tmp/local data\"\r", Some("txt"), false),
            ("英文账号部门两列表的文本取舍", english_account_table, Some("txt"), false),
            ("英文账号部门表有显式后缀", english_account_table, Some("tsv"), false),
            ("同宽的制表符说明被当作候选表头", "使用\t说明\n账号\t部门\nuser.one\t研发\nuser.two\t行政\n".as_bytes(), None, false),
            ("首行同宽但为整行注释", "//姓名\t部门\n甲\t技术\n乙\t行政\n".as_bytes(), Some("txt"), false),
            ("表头原始列数和引用解码后不同", "\"姓\t名\"\t部门\n甲\t技术\t杭州\n乙\t行政\t苏州\n".as_bytes(), Some("txt"), false),
            // 保留前面的输入和后缀，另加三列门槛下仍能单独区分规则的用例。
            ("换序的引号指令 TXT", reordered_directives, Some("txt"), false),
            ("换序的引号指令无后缀", reordered_directives, None, false),
            ("路径指令移至首行", "path-cache\t /srv/data/\rtimeout\t 快速重试 \rmax-jobs\t32".as_bytes(), Some("txt"), false),
            ("中英两列账号表 TXT", bilingual_accounts.as_bytes(), Some("txt"), false),
            ("中英两列账号表无后缀", bilingual_accounts.as_bytes(), None, false),
            ("两列仅旧分行有配置证据 TXT", old_config_two, Some("txt"), false),
            ("两列仅旧分行有配置证据无后缀", old_config_two, None, false),
            ("三列仅旧分行有配置证据", old_config_three, Some("txt"), false),
            ("三列混合换行去掉赋值", b"mode\tfast\tA\rworkers\t4\tB\ntimeout-30\t#seconds\tC\n", Some("txt"), false),
            ("纯 CR 三列赋值", config_cr.as_bytes(), Some("txt"), false),
            ("纯 CR 三列去掉赋值", ordinary_cr.as_bytes(), Some("txt"), false),
            ("纯 LF 三列赋值", config_lf.as_bytes(), Some("txt"), false),
            ("纯 LF 三列去掉赋值", ordinary_lf.as_bytes(), Some("txt"), false),
            ("CRLF 三列赋值", config_crlf.as_bytes(), Some("txt"), false),
            ("CRLF 三列去掉赋值", ordinary_crlf.as_bytes(), Some("txt"), false),
            ("三列 listen 指令起头", b"listen\t80\tdefault_server\nserver_name\tapp.example\tpublic\nroot\t/srv/www\tfiles\n", Some("txt"), false),
            ("三列 listen 内容前是配置节", listen_as_config.as_bytes(), Some("txt"), false),
            ("三列 listen 内容前是普通前言", listen_as_table.as_bytes(), Some("txt"), false),
            ("混合换行仅旧分行有日志证据", b"node\tlevel\tmessage\n12:00:01\tINFO\tstart\rnode\tOK\tnext\rnode\tOK\tnext\n12:00:02\tINFO\tretry\rnode\tOK\tnext\rnode\tOK\tnext\n", Some("txt"), false),
            ("混合换行去掉日志时间", b"node\tlevel\tmessage\nnode-a\tINFO\tstart\rnode\tOK\tnext\rnode\tOK\tnext\nnode-b\tINFO\tretry\rnode\tOK\tnext\rnode\tOK\tnext\n", Some("txt"), false),
            ("纯 CR 去掉日志时间", b"service\tINFO\tstarted\rnode-a\tINFO\tcontinue\rnode-b\tWARN\tretry\rnode-c\tERROR\tfailed\r", None, false),
            ("规整两列", "姓名\t部门\n甲\t技术\n乙\t行政\n".as_bytes(), Some("txt"), false),
            ("同表加一列", triple.as_bytes(), Some("txt"), false),
            ("同三列表少一行", "姓名\t部门\t小组\n甲\t技术\t一组\n".as_bytes(), Some("txt"), false),
            ("三列首行是同宽注释", "//姓名\t部门\t小组\n甲\t技术\t一组\n乙\t行政\t二组\n".as_bytes(), Some("txt"), false),
            ("三列表内有同宽注释", "姓名\t部门\t小组\n甲\t技术\t一组\n#乙\t行政\t二组\n".as_bytes(), Some("txt"), false),
            ("三列数据的引号闭合", "姓名\t部门\t小组\n甲\t技术\t一组\n乙\t行政\t\"二组\"\n".as_bytes(), Some("txt"), false),
            ("三列数据的引号未闭合", "姓名\t部门\t小组\n甲\t技术\t一组\n乙\t行政\t\"二组\n".as_bytes(), Some("txt"), false),
            ("三列第六十行异宽", triple_sixty.as_bytes(), Some("txt"), false),
            ("三列第六十一行异宽", triple_sixty_one.as_bytes(), Some("txt"), true),
            ("三列前言恰好三行", "前一\n前二\n前三\n姓名\t部门\t小组\n甲\t技术\t一组\n乙\t行政\t二组\n".as_bytes(), Some("txt"), false),
            ("三列前言恰好四行", "前一\n前二\n前三\n前四\n姓名\t部门\t小组\n甲\t技术\t一组\n乙\t行政\t二组\n".as_bytes(), Some("txt"), false),
            ("三列前言恰好两百字符", triple_long_preface.as_bytes(), Some("txt"), false),
            ("三列前言超长一字符", triple_overlong_preface.as_bytes(), Some("txt"), false),
            ("三列 UTF-16LE BOM 与 CRLF", &triple_le, Some("txt"), false),
            ("三列 UTF-16BE BOM 与 CR", &triple_be, None, false),
            ("三列纯 CR", triple_cr.as_bytes(), Some("txt"), false),
            ("三列 CRLF", triple_crlf.as_bytes(), Some("txt"), false),
            ("三列有一个空列名", "\t部门\t小组\n甲\t技术\t一组\n乙\t行政\t二组\n".as_bytes(), Some("txt"), false),
            ("三列有重名", "部门\t部门\t小组\n甲\t技术\t一组\n乙\t行政\t二组\n".as_bytes(), Some("txt"), false),
            ("三列列名十六字符", "abcdefghijklmnop\t部门\t小组\n甲\t技术\t一组\n乙\t行政\t二组\n".as_bytes(), Some("txt"), false),
            ("三列列名十七字符", "abcdefghijklmnopq\t部门\t小组\n甲\t技术\t一组\n乙\t行政\t二组\n".as_bytes(), Some("txt"), false),
            ("三列有纯数字列名", "2026\t部门\t小组\n甲\t技术\t一组\n乙\t行政\t二组\n".as_bytes(), Some("txt"), false),
            ("三列列名以方括号起头", "[本级]姓名\t部门\t小组\n甲\t技术\t一组\n乙\t行政\t二组\n".as_bytes(), Some("txt"), false),
            ("三列左方括号在列名内", "姓名[本级]\t部门\t小组\n甲\t技术\t一组\n乙\t行政\t二组\n".as_bytes(), Some("txt"), false),
            ("三列表头含等号", "姓=名\t部门\t小组\n甲\t技术\t一组\n乙\t行政\t二组\n".as_bytes(), Some("txt"), false),
            ("三列表头含冒号", "姓:名\t部门\t小组\n甲\t技术\t一组\n乙\t行政\t二组\n".as_bytes(), Some("txt"), false),
            ("三列表头含分号", "姓;名\t部门\t小组\n甲\t技术\t一组\n乙\t行政\t二组\n".as_bytes(), Some("txt"), false),
            ("三列表头含美元符号", "姓$名\t部门\t小组\n甲\t技术\t一组\n乙\t行政\t二组\n".as_bytes(), Some("txt"), false),
            ("三列表头含左花括号", "姓{名\t部门\t小组\n甲\t技术\t一组\n乙\t行政\t二组\n".as_bytes(), Some("txt"), false),
            ("三列表头含右花括号", "姓}名\t部门\t小组\n甲\t技术\t一组\n乙\t行政\t二组\n".as_bytes(), Some("txt"), false),
            ("三列表头含井号", "姓#名\t部门\t小组\n甲\t技术\t一组\n乙\t行政\t二组\n".as_bytes(), Some("txt"), false),
            ("三列表头含双引号", "姓\"名\t部门\t小组\n甲\t技术\t一组\n乙\t行政\t二组\n".as_bytes(), Some("txt"), false),
            ("三列表头含单引号", "姓'名\t部门\t小组\n甲\t技术\t一组\n乙\t行政\t二组\n".as_bytes(), Some("txt"), false),
            // 含已知列名的正反例单独核对其余准入条件。
            ("表头有三个已知列名", "账号\t姓名\t部门\n甲\t技术\t一组\n乙\t行政\t二组\n".as_bytes(), Some("txt"), false),
            ("表头没有已知列名", "甲\t乙\t丙\n甲\t技术\t一组\n乙\t行政\t二组\n".as_bytes(), Some("txt"), false),
            ("表头仅一个已知列名", "账号\t乙\t丙\n甲\t技术\t一组\n乙\t行政\t二组\n".as_bytes(), Some("txt"), false),
            ("表头恰好两个已知列名", "账号\t姓名\t丙\n甲\t技术\t一组\n乙\t行政\t二组\n".as_bytes(), Some("txt"), false),
            ("全角英文与全角冒号列名", " ＵＳＥＲ： \tＤｅｐａｒｔｍｅｎｔ\t分组\n甲\t技术\t一组\n乙\t行政\t二组\n".as_bytes(), None, false),
            ("证件号后缀列名", "客户的证件号\t部门\t小组\n甲\t技术\t一组\n乙\t行政\t二组\n".as_bytes(), Some("txt"), false),
            ("有已知列名的中间空格引用", "姓名\t编号\t城市\r\n张三\t\"\"\t杭州\r李四\t\"\"\t苏州".as_bytes(), Some("txt"), false),
            ("有已知列名且只有级别词的真表", "状态\t姓名\t编号\nINFO\t张三\t2\r\nWARN\t李四\t3\rERROR\t王五\t1".as_bytes(), Some("txt"), false),
            ("有已知列名且数据含分号", "账号\t部门\t备注\rtoken-a\t组甲\t说明一;\nitem-b\t组乙\t说明二;\r\njob-c\t组丙\t说明三;".as_bytes(), Some("txt"), false),
            ("有已知列名且数据首格重复", "编号\t部门\t状态\r\nsensor-1\t南区\t启用\rsensor-1\t北区\t停用\nsensor-1\t东区\t启用".as_bytes(), Some("txt"), false),
            ("有已知列名仅原分行有配置证据", "模式\t账号\t部门\rworkers\t4\tB\ntimeout=30\t#seconds\tC\n".as_bytes(), Some("txt"), false),
            ("有已知列名的混合换行去掉赋值", "模式\t账号\t部门\rworkers\t4\tB\ntimeout-30\t#seconds\tC\n".as_bytes(), Some("txt"), false),
            ("有已知列名仅统一换行有配置证据", "配置 参数\t部门\t姓名\rmode=fast\tA\t使用\rlevel=info\tB\t停用\r".as_bytes(), Some("txt"), false),
            ("有已知列名的纯 CR 配置去掉赋值", "配置 参数\t部门\t姓名\rmode-fast\tA\t使用\rlevel-info\tB\t停用\r".as_bytes(), Some("txt"), false),
            ("有已知列名仅原分行有日志证据", "状态\t部门\t姓名\n12:00:01\tINFO\tstart\rnode\tOK\tnext\rnode\tOK\tnext\n12:00:02\tINFO\tretry\rnode\tOK\tnext\rnode\tOK\tnext\n".as_bytes(), Some("txt"), false),
            ("有已知列名的混合换行去掉时间", "状态\t部门\t姓名\nnode-a\tINFO\tstart\rnode\tOK\tnext\rnode\tOK\tnext\nnode-b\tINFO\tretry\rnode\tOK\tnext\rnode\tOK\tnext\n".as_bytes(), Some("txt"), false),
            ("有已知列名仅统一换行有日志证据", "状态\t部门\t姓名\r10:00:01\tINFO\tcontinue\r10:00:02\tWARN\tretry\r10:00:03\tERROR\tfailed\r".as_bytes(), Some("txt"), false),
            ("有已知列名的纯 CR 去掉时间", "状态\t部门\t姓名\rnode-a\tINFO\tcontinue\rnode-b\tWARN\tretry\rnode-c\tERROR\tfailed\r".as_bytes(), Some("txt"), false),
            ("已知表头日志前言一行", body_log_short.as_bytes(), Some("txt"), false),
            ("已知表头日志前言两行", body_log_long.as_bytes(), Some("txt"), false),
            ("已知表头配置前言一行", body_config_short.as_bytes(), Some("txt"), false),
            ("已知表头配置前言两行", body_config_long.as_bytes(), Some("txt"), false),
            ("已知表头纯 CR 配置前言两行", body_config_cr.as_bytes(), Some("txt"), false),
        ];
    let mut variants = Vec::new();
    for (name, header, expected) in [
        ("足够的已知列名", "姓名\t部门\t账号", true),
        ("同时有已知列名与空列名", "\t部门\t账号", false),
        ("同时有已知列名与重名", "部门\t部门\t账号", false),
        (
            "同时有已知列名与十六字符列名",
            "abcdefghijklmnop\t部门\t账号",
            true,
        ),
        (
            "同时有已知列名与十七字符列名",
            "abcdefghijklmnopq\t部门\t账号",
            false,
        ),
        ("同时有已知列名与数字列名", "2026\t部门\t账号", false),
        (
            "同时有已知列名与方括号开头",
            "[本级]姓名\t部门\t账号",
            false,
        ),
        ("同时有已知列名与内置方括号", "姓名[本级]\t部门\t账号", true),
        ("同时有已知列名与注释表头", "//姓名\t部门\t账号", false),
        ("同时有已知列名与等号", "姓=名\t部门\t账号", false),
        ("同时有已知列名与冒号", "姓:名\t部门\t账号", false),
        ("同时有已知列名与分号", "姓;名\t部门\t账号", false),
        ("同时有已知列名与美元符号", "姓$名\t部门\t账号", false),
        ("同时有已知列名与左花括号", "姓{名\t部门\t账号", false),
        ("同时有已知列名与右花括号", "姓}名\t部门\t账号", false),
        ("同时有已知列名与井号", "姓#名\t部门\t账号", false),
        ("同时有已知列名与双引号", "姓\"名\t部门\t账号", false),
        ("同时有已知列名与单引号", "姓'名\t部门\t账号", false),
    ] {
        variants.push((
            name.to_owned(),
            format!("{header}\n{known_rows}"),
            Some("txt"),
            false,
        ));
        variants.push((
            format!("{name} 十行"),
            format!("{header}\n{}", known_rows.repeat(5)),
            Some("txt"),
            expected,
        ));
    }
    let label_rows = known_rows.repeat(5);
    let ten = format!("姓名\t部门\t小组\n{label_rows}");
    let nine = format!("姓名\t部门\t小组\n{}", "甲\t技术\t一组\n".repeat(9));
    let repeated_header = format!("{nine}乙\t行政\t小组\n");
    let raw_log_rows = format!(
        "12:00:01\tINFO\tstart\r{}node\tOK\tnext\n12:00:02\tINFO\tretry\r{}node\tOK\tnext\n",
        "node\tOK\tnext\r".repeat(3),
        "node\tOK\tnext\r".repeat(3),
    );
    let stamped_rows = "2026-10-17\tINFO\tstarted\n".repeat(8) + &"node\tOK\tnext\n".repeat(2);
    let config_rows = "workers=4\tlimit\tprocesses\ntimeout=30\tlimit\tseconds\n".repeat(3)
        + &"level-info\tflag\tyes\n".repeat(4);
    let labeled_log = format!("日期\t部门\t备注\n{stamped_rows}");
    let labeled_config = format!("说明 字段\t账号\t部门\n{config_rows}");
    for (name, input, expected) in [
        ("恰好十行数据", ten.clone(), true),
        ("恰好九行数据", nine, false),
        ("十行时末行复现非已知列名", repeated_header, false),
        (
            "十行时引号内复现列名",
            ten.replacen("甲\t技术\t一组", "甲\t\"部门\"\t一组", 1),
            false,
        ),
        (
            "十行时列名只出现在另一列",
            ten.replacen("甲\t技术\t一组", "部门\t技术\t一组", 1),
            true,
        ),
        (
            "十行但只有两列",
            format!("姓名\t部门\n{}", "甲\t技术\n".repeat(10)),
            false,
        ),
        (
            "十行但只有一格已知列名",
            format!("账号\t乙\t丙\n{label_rows}"),
            false,
        ),
        (
            "十行数据格的引号闭合",
            ten.replacen("甲\t技术\t一组", "甲\t技术\t\"一组\"", 1),
            true,
        ),
        (
            "十行数据格的引号未闭合",
            ten.replacen("甲\t技术\t一组", "甲\t技术\t\"一组", 1),
            false,
        ),
        (
            "十行含同宽注释",
            ten.replacen("甲\t技术\t一组", "#甲\t技术\t一组", 1),
            false,
        ),
        ("十行三行前言", format!("前一\n前二\n前三\n{ten}"), true),
        (
            "十行四行前言",
            format!("前一\n前二\n前三\n前四\n{ten}"),
            false,
        ),
        (
            "十行前言二百字符",
            format!("{}\n{ten}", "说".repeat(200)),
            true,
        ),
        (
            "十行前言二百零一字符",
            format!("{}\n{ten}", "说".repeat(201)),
            false,
        ),
        (
            "十行只有原分行的配置证据",
            format!(
                "模式\t账号\t部门\r{}workers\t4\tB\ntimeout=30\t#seconds\tC\n",
                "workers\t4\tB\r".repeat(8)
            ),
            false,
        ),
        (
            "十行只有统一换行的配置证据",
            labeled_config.replace('\n', "\r"),
            false,
        ),
        (
            "十行只有原分行的日志证据",
            format!("状态\t部门\t姓名\n{raw_log_rows}"),
            false,
        ),
        (
            "十行只有统一换行的日志证据",
            labeled_log.replace('\n', "\r"),
            false,
        ),
        (
            "十行日志加两行前言",
            format!("Report\nService\n{labeled_log}"),
            false,
        ),
        (
            "十行日志加三行前言",
            format!("Report\nService\nActivity\n{labeled_log}"),
            false,
        ),
        (
            "十行配置加两行前言",
            format!("Report\nService\n{labeled_config}"),
            false,
        ),
        (
            "十行纯 CR 配置加两行前言",
            format!("Report\nService\n{labeled_config}").replace('\n', "\r"),
            false,
        ),
        (
            "十行带全角已知列名",
            format!(" ＵＳＥＲ： \tＤｅｐａｒｔｍｅｎｔ\t分组\n{label_rows}"),
            true,
        ),
        (
            "十行带证件号后缀列名",
            format!("客户的证件号\t部门\t小组\n{label_rows}"),
            true,
        ),
    ] {
        variants.push((name.to_owned(), input, Some("txt"), expected));
    }
    for (name, input) in [
        (
            "AddType 三列",
            "AddType\ttext/plain\t.txt\nAddEncoding\tgzip\t.gz\nAddLanguage\ten\t.en\n",
        ),
        (
            "SetEnv 三列",
            "SetEnv\tAPP_MODE\tprod\nSetEnv\tCACHE\ton\nSetEnv\tREGION\teast\n",
        ),
        (
            "三列 crontab",
            "@daily\troot\t/bin/true\n@weekly\troot\t/bin/true\n@monthly\troot\t/bin/true\n",
        ),
        (
            "六列 crontab",
            "*/5\t9-17\t*\t1-12\t1-5\t/bin/true\n0\t8\t*\t*\t1\t/bin/true\n30\t18\t*\t*\t5\t/bin/true\n",
        ),
        (
            "三列 hosts",
            "192.0.2.10\tone.example\tone\n192.0.2.11\ttwo.example\ttwo\n192.0.2.12\tthree.example\tthree\n",
        ),
        (
            "set 三列指令",
            "set\tcache.mode\tasync\nset\tcache.label\t\"edge gateway\"\nset\tcache.path\t'/srv/shared cache'\n",
        ),
        (
            "紧凑日期日志",
            "INFO\t20261221T120000Z\tstarted\nWARN\t20261221T120001Z\tretry\nERROR\t20261221T120002Z\tfailed\n",
        ),
        (
            "Unix 时间戳日志",
            "INFO\t1710000000.100\tstarted\nWARN\t1710000001.200\tretrying\nERROR\t1710000003.001\ttimed out\n",
        ),
        ("评审日志前言两行", review_log_short.as_str()),
        ("评审日志前言三行", review_log_long.as_str()),
        ("评审配置前言一行", review_config_short.as_str()),
        ("评审配置前言两行", review_config_long.as_str()),
        (
            "访问配置",
            "host\tapp\tall\t192.0.2.0/24\tpassword\nhostnossl\tapp\tall\t198.51.100.0/24\treject\nhostssl\tapp\tall\t203.0.113.0/24\tscram-sha-256\n",
        ),
        (
            "SetEnv 的 HOST 和 mail",
            "SetEnv\tHOST\tmail\nSetEnv\tPORT\t25\nSetEnv\tMODE\tprod\n",
        ),
        (
            "SetEnv 只将 mail 换成 mx",
            "SetEnv\tHOST\tmx\nSetEnv\tPORT\t25\nSetEnv\tMODE\tprod\n",
        ),
        (
            "SetEnv AddType AddLanguage 混合",
            "SetEnv\tUSER\tservice\nAddType\ttext/plain\t.txt\nAddLanguage\ten\t.en\n",
        ),
        (
            "Match User 指令",
            "Match\tUser\tservice\nAllowUsers\tapp\tadmin\nDenyUsers\tguest\ttest\n",
        ),
        (
            "hosts 首行含 mail 和 server",
            "192.0.2.10\tmail\tserver\n192.0.2.11\ttwo.example\ttwo\n192.0.2.12\tthree.example\tthree\n",
        ),
        (
            "backend pool",
            "backend pool\nserver\tmail\t192.0.2.10\nserver\tapp\t192.0.2.11\nserver\tapi\t192.0.2.12\n",
        ),
        (
            "四列紧凑时间日志",
            "INFO\t20261221T120000Z\tmail\tlogin\nWARN\t20261221T120001Z\tmail\tretry\nERROR\t20261221T120002Z\tmail\tfailed\n",
        ),
        (
            "四列日志只将 login 换成 started",
            "INFO\t20261221T120000Z\tmail\tstarted\nWARN\t20261221T120001Z\tmail\tretry\nERROR\t20261221T120002Z\tmail\tfailed\n",
        ),
        (
            "四列 Unix 时间戳日志",
            "INFO\t1710000000.100\tmail\tlogin\nWARN\t1710000001.200\tmail\tretry\nERROR\t1710000003.001\tmail\tfailed\n",
        ),
        (
            "含 user 和 login 的三列日志",
            "20261221T120000Z\tuser\tlogin\n20261221T120001Z\tuser\tlogout\n20261221T120002Z\tuser\tlogin\n",
        ),
    ] {
        for (ending, separator) in [("CR", "\r"), ("LF", "\n"), ("CRLF", "\r\n")] {
            for hint in [Some("txt"), None] {
                let suffix = hint.unwrap_or("无后缀");
                variants.push((
                    format!("{name} {suffix} {ending}"),
                    input.replace('\n', separator),
                    hint,
                    false,
                ));
            }
        }
    }
    for (name, input, expected) in [
        (
            "user host command 表",
            "user\thost\tcommand\n".to_owned()
                + &"alice\tapp01\tstatus\nbob\tapp02\tdate\n".repeat(5),
            true,
        ),
        (
            "ip port service 表",
            "ip\tport\tservice\n".to_owned()
                + &"192.0.2.1\t80\thttp\n192.0.2.2\t22\tssh\n".repeat(5),
            true,
        ),
        (
            "name value type 保持文本",
            "name\tvalue\ttype\n".to_owned() + &"workers\t4\tint\nmode\tfast\ttext\n".repeat(5),
            false,
        ),
    ] {
        for (ending, separator) in [("CR", "\r"), ("LF", "\n"), ("CRLF", "\r\n")] {
            for hint in [Some("txt"), None] {
                let suffix = hint.unwrap_or("无后缀");
                variants.push((
                    format!("{name} {suffix} {ending}"),
                    input.replace('\n', separator),
                    hint,
                    expected,
                ));
            }
        }
    }
    let all_cases: Vec<_> = cases
        .iter()
        .copied()
        .chain(variants.iter().map(|(name, input, hint, expected)| {
            (name.as_str(), input.as_bytes(), *hint, *expected)
        }))
        .collect();
    run(&all_cases)
}

fn case_key(name: &str, input: &[u8], hint: Option<&str>) -> String {
    format!(
        "{name}\t{}\t{}\t",
        hint.unwrap_or("-"),
        crate::input::sha256_hex(input)
    )
}

fn reading(name: &str, input: &[u8], hint: Option<&str>) -> String {
    let len = input.len() as u64;
    let head = &input[..input.len().min(super::super::encoding::SNIFF_BYTES)];
    match choose(head, hint, len) {
        Decision::Parse {
            parser,
            detected,
            format,
            table,
            extension_mismatch,
            ..
        } => {
            assert!(!extension_mismatch, "{name}");
            format!("{parser:?}\t{detected}\t{format:?}\t{table:?}")
        }
        Decision::Redirect(family) => panic!("{name} 意外改派到 {family:?}"),
    }
}

#[test]
fn prs_002_format_regression_cases() {
    let mut snapshot = include_str!("main-format.tsv").lines();
    assert_eq!(
        snapshot.next(),
        Some(format!("main\t{MAIN_REVISION}").as_str())
    );
    let mut failures = Vec::new();
    with_cases(|cases| {
        for &(name, input, hint, sniffed_tsv) in cases {
            let key = case_key(name, input, hint);
            let main = snapshot
                .next()
                .and_then(|line| line.strip_prefix(&key))
                .unwrap_or_else(|| panic!("{name} 的输入或后缀与 main 快照不符，请重放基准"));
            let actual = reading(name, input, hint);
            let expected = if sniffed_tsv {
                assert!(matches!(hint, None | Some("txt")), "{name}");
                assert_eq!(main, "Text\ttext\tNone\tNone", "{name}");
                "Table\ttsv\tNone\tSome(Tsv)"
            } else {
                main
            };
            if actual != expected || (actual != main) != sniffed_tsv {
                failures.push(format!(
                    "{name}：main {main}，实际 {actual}，预期 {expected}"
                ));
            }
        }
    });
    assert!(snapshot.next().is_none(), "main 快照有多余记录");
    assert!(failures.is_empty(), "分流不符：\n{}", failures.join("\n"));
}
