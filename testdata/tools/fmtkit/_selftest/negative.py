"""误报反例样本（risks 留空）：CI 构建日志、Java 源码、运维周报。

评测抽取与规则的误报用：这些文件里布满"形似实体"的内容——Java 包名与 import、logger 名、版本号、12:30 一类的时间与比值、
git 提交号、UUID、15 位 Luhn 数字（没有 IMEI 与卡号键名）、32 位十六进制的追踪号、形似域名的文件名（config.json、run.sh）、
/etc/passwd 一类的服务器路径、日期 2024/05/20、端口范围与 any、版本号旁的四段数字——但**不埋设**对应的 M1 新类型
（app_id、service、web_path、file_hash 等）。planted 里只登记文件里确实有的真实资产（ip、domain、host、person、email 等），
因为 validate 要求每个文件至少埋设一个值。
"""
from __future__ import annotations

import random

from .. import ids
from .. import textfmt as T
from . import _nt
from ._nt import DOM, P


def _ci_log(mb, rng: random.Random) -> None:
    commit = ids.hexstr(rng, 40)
    uuid_ = ids.uuid_v4(rng)
    trace = ids.hexstr(rng, 32)
    body = ids.hexstr(rng, 14)
    digits15 = "86230012345678"
    order = digits15 + ids.luhn_digit(digits15)
    dev = ids.person_name(rng)
    lines = [
        "[INFO] Scanning for projects...",
        "[INFO] Building lanchuan-core-service 2.14.1-SNAPSHOT",
        "[INFO] Checking out Revision %s (refs/remotes/origin/master)" % commit,
        "[INFO] Started by user %s on agent ci-agent-01 (10.12.5.31)" % dev,
        "[INFO] --- maven-compiler-plugin:3.11.0:compile (default-compile) @ lanchuan-core-service ---",
        "[INFO] Compiling 214 source files to /var/lib/jenkins/workspace/lcb-core/target/classes",
        "[WARNING] /src/main/java/cn/lanchuan/core/service/AcctService.java:[12,8] "
        "import cn.lanchuan.common.util.StringUtils; is deprecated",
        "[WARNING] logger cn.lanchuan.core.dao.AcctMapper uses level DEBUG in production profile",
        "[INFO] Downloading from nexus: https://nexus.%s/repository/maven-public/org/apache/logging/log4j/log4j-core/"
        "2.17.2/log4j-core-2.17.2.jar" % DOM,
        "[INFO] Resolved config.json, run.sh, setup.py, index.html, node.js, README.md from workspace",
        "[INFO] Tests run: 128, Failures: 0, Errors: 0, Skipped: 2, Time elapsed: 12:30 min",
        "[INFO] Retry ratio 3:1, window 12:30-13:00, nightly build at 02:15",
        "[INFO] Packaging version 5.8.2.1043 (build 1043) for release on 2024/05/20",
        "[INFO] session id %s, trace id %s" % (uuid_, trace),
        "[INFO] artifact checksum (short) %s" % body,
        "[INFO] sample order id %s (15 digits)" % order,
        "[INFO] allowed ports: 1024-65535, source: any",
        "[INFO] BUILD SUCCESS",
        "[INFO] Total time: 03:21 min"]
    mb.add("negative/ci_build_20240520.log", T.write_text("\n".join(lines), marker_prefix="# ", ext="log"), format="log",
           scenario="Jenkins 构建日志（误报反例）：Java 包名与 import、logger 名、版本号、12:30 一类时间、git 提交号、UUID、"
                    "形似域名的文件名与 15 位 Luhn 数字，不埋设 app_id、service、file_hash 等类型",
           planted=[P("ip", "10.12.5.31", "「Started by user」行的构建代理地址", fictional_grade="A"),
                    P("domain", "nexus.%s" % DOM, "Downloading from nexus 行", fictional_grade="A"),
                    P("person", dev, "「Started by user」行")],
           risks=[])


def _java(mb, rng: random.Random) -> None:
    gw_ip = "10.12.7.40"
    code = '''package cn.lanchuan.pay.service;

import java.time.LocalTime;
import java.text.SimpleDateFormat;
import java.util.UUID;
import org.apache.commons.lang3.StringUtils;
import org.slf4j.Logger;
import org.slf4j.LoggerFactory;
import org.springframework.beans.factory.annotation.Value;

/**
 * 快捷支付网关调用服务。
 * protocol version 2.3.1.4，渠道切换时间 12:30，比值阈值 3:2。
 */
public class PaymentService {
    private static final Logger LOG = LoggerFactory.getLogger("cn.lanchuan.pay.PaymentService");
    private static final String GATEWAY = "pay-gw.{{DOM}}";
    private static final String NODE = "{{IP}}";
    private static final LocalTime CUTOFF = LocalTime.of(12, 30);
    private static final String TRACE_FILE = "trace.log";
    private static final String PROFILE = "config.json";

    @Value("${gateway.timeout:3000}")
    private int timeout;

    @Value("${gateway.retry:3}")
    private int retry;

    public String requestId() {
        return UUID.fromString("{{UUID}}").toString();
    }

    public String stamp() {
        return new SimpleDateFormat("HH:mm").format(new java.util.Date());
    }

    public boolean looksLikeCommit(String s) {
        return StringUtils.isNotBlank(s) && s.matches("^[0-9a-f]{40}$");
    }

    public void run() {
        LOG.info("switch at {} using {} on {}", CUTOFF, GATEWAY, NODE);
    }
}
'''
    code = code.replace("{{DOM}}", DOM).replace("{{IP}}", gw_ip).replace("{{UUID}}", ids.uuid_v4(rng))
    mb.add("negative/PaymentService.java", T.write_source(code, "java"), format="java",
           scenario="快捷支付网关调用的 Java 源码（误报反例）：package 与 import、logger 名、四段数字版本号、12:30 与 3:2、配置键默认值、"
                    "UUID 与 40 位十六进制的正则，不埋设 app_id、service、file_hash 等类型",
           planted=[P("domain", "pay-gw.%s" % DOM, "常量 GATEWAY", fictional_grade="A"),
                    P("ip", gw_ip, "常量 NODE", fictional_grade="A")],
           risks=[])


def _weekly(mb, rng: random.Random) -> None:
    dept, who = "网络运维部", ids.person_name(rng)
    commit = ids.hexstr(rng, 40)
    blocks = [("h2", "一、本周工作"),
              ("ul", ["周一 12:30 完成 10.12.5.31 上的补丁巡检，结果见 /var/log/messages，账号表见 /etc/passwd，均未发现异常",
                      "周二 2024/05/21 更新 config.json 与 run.sh，配置版本 v3.2.0.8，提交号 %s" % commit,
                      "周三比分 3:2 的内部技能赛结束，网络运维部获第二名",
                      "周四 14:00 评审端口策略：开放范围 1024-65535 仅限内网，来源写 any 的规则全部下线",
                      "周五整理 setup.py、index.html、node.js 的发布清单，打包产物 5.8.2.1043"]),
              ("h2", "二、下周计划"),
              ("p", "继续跟进 UUID 形式的工单号合并，避免与 40 位十六进制的提交号混淆；日期格式统一为 2024/05/27 与 2024-05-27 两种。"),
              ("table", ["事项", "时间", "责任人"], [["核心网络割接演练", "周二 09:00-12:30", who],
                                                    ["值班交接", "每日 08:30", who]])]
    art = T.write_md(blocks, title="网络运维部运维周报 第 20 周")
    mb.add("negative/运维周报_第20周.md", art, format="md",
           scenario="运维周报（误报反例）：时间 12:30、日期、比分、端口范围与 any、版本号、提交号、/etc/passwd 与形似域名的文件名，"
                    "不埋设 service、web_path、file_hash 等类型",
           planted=[P("ip", "10.12.5.31", "周一条目", fictional_grade="A"), P("department", dept, "标题与责任人栏"),
                    P("person", who, "责任人栏")],
           risks=[])


def run(mb, rng: random.Random) -> None:
    """生成 negative/ 下的反例样本并登记 manifest。"""
    _ci_log(mb, rng)
    _java(mb, rng)
    _weekly(mb, rng)
