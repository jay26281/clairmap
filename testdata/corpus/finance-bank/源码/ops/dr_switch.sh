#!/bin/bash
# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
# dr_switch.sh —— 同城灾备切换脚本（核心库 Data Guard switchover）
# 2026-10-17 灾备演练使用。执行人：何文斌，复核：陈立。必须在堡垒机会话中执行，全程录像。
# 用法： ./dr_switch.sh precheck | switch | verify
set -u

PRIMARY_TNS="COREDB"
STANDBY_TNS="COREDR"
SYS_USER="sys"
SYS_PASS="Sys#CoreRac2026"            # 演练期间临时写在变量里，演练后须清除
LOG_DIR="/var/log/dr"
BIZ_DATE=$(date +%Y%m%d)
LOG="${LOG_DIR}/switch_${BIZ_DATE}.log"
DG_CONFIG="lcb_dg"

mkdir -p "${LOG_DIR}"

log() {
    echo "$(date '+%F %T') $*" | tee -a "${LOG}"
}

die() {
    log "ERROR: $*"
    exit 1
}

dg() {
    # 通过 dgmgrl 执行一条命令，输出写日志
    dgmgrl -silent "${SYS_USER}/${SYS_PASS}@${PRIMARY_TNS}" "$1" 2>&1 | tee -a "${LOG}"
}

precheck() {
    log "== 切换前检查 =="
    local lag
    lag=$(sqlplus -s "${SYS_USER}/${SYS_PASS}@${STANDBY_TNS} as sysdba" <<'EOF' | tr -d ' \r'
set heading off feedback off pagesize 0
select value from v$dataguard_stats where name = 'apply lag';
exit
EOF
)
    log "备库应用延迟: ${lag:-未知}"
    case "${lag}" in
        +00\ 00:00:0*|+0000:00:0*|"") ;;
        *) log "WARN: 备库延迟较大，建议等待追平后再切换" ;;
    esac
    dg "show configuration" | grep -q "SUCCESS" || die "Data Guard 配置状态异常，终止"
    dg "validate database ${STANDBY_TNS}" | grep -q "Ready for Switchover:  Yes" || die "备库未就绪"
    log "检查通过"
}

switch_over() {
    log "== 停止核心批量与联机，等待会话清空 =="
    ssh coreadm@10.12.10.11 "/opt/hxcore/bin/hxctl stop --graceful --timeout 300" || die "联机停止失败"
    ssh coreadm@10.12.10.12 "/opt/hxcore/bin/hxctl stop --graceful --timeout 300" || die "联机停止失败"
    log "== 执行 switchover =="
    dg "switchover to ${STANDBY_TNS}" || die "switchover 失败"
    sleep 20
    dg "show configuration"
    log "== 灾备应用节点启动 =="
    ssh coreadm@10.12.64.21 "/opt/hxcore/bin/hxctl start --env dr" || die "灾备应用 21 启动失败"
    ssh coreadm@10.12.64.22 "/opt/hxcore/bin/hxctl start --env dr" || die "灾备应用 22 启动失败"
}

verify() {
    log "== 联机验证 =="
    for host in 10.12.64.21 10.12.64.22; do
        code=$(curl -s -o /dev/null -w '%{http_code}' "http://${host}:8080/core/health")
        log "${host} health=${code}"
        [ "${code}" = "200" ] || die "${host} 健康检查失败"
    done
    local cnt
    cnt=$(sqlplus -s "${SYS_USER}/${SYS_PASS}@${STANDBY_TNS} as sysdba" <<'EOF' | tr -d ' \r'
set heading off feedback off pagesize 0
select count(*) from core.acct_master;
exit
EOF
)
    log "账户主表记录数: ${cnt}"
}

case "${1:-}" in
    precheck) precheck ;;
    switch)   precheck && switch_over ;;
    verify)   verify ;;
    *)        echo "用法: $0 precheck|switch|verify"; exit 64 ;;
esac
