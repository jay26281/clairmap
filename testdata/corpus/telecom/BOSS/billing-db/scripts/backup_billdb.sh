#!/bin/bash
# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
# backup_billdb.sh —— BOSS 计费库每日 expdp 逻辑备份，保留 14 天，同步到灾备机房备份服务器
# crontab: 30 3 * * * /home/oracle/scripts/backup_billdb.sh >> /home/oracle/logs/backup_billdb.log 2>&1
# 2024-08 初版（计费组），2026-01 并行度 2→4 并增加灾备同步；口令暂存于脚本变量，密码托管上线后改读 vault
set -euo pipefail

export ORACLE_SID=BILLDB
export ORACLE_HOME=/u01/app/oracle/product/19.0.0/dbhome_1
export PATH=$ORACLE_HOME/bin:$PATH

DB_USER="system"
DB_PASS='Ora#Sys2019'
APP_USER="bill_app"
APP_PASS='Jy#Boss2023'
DUMP_DIR_NAME="DUMP_DIR"
DUMP_PATH="/backup/expdp"
KEEP_DAYS=14
REMOTE="backup@10.131.10.80:/data/billdb/"
REMOTE_PASS='Bak#Dr2025'
TODAY=$(date +%Y%m%d)
LOG="$DUMP_PATH/billdb_$TODAY.log"

log() {
    echo "$(date '+%F %T') $*"
}

check_space() {
    local free_gb
    free_gb=$(df -BG --output=avail "$DUMP_PATH" | sed -n 2p | tr -dc 0-9)
    if [ "${free_gb:-0}" -lt 200 ]; then
        log "剩余空间不足 200G，先清理 3 天前的旧备份"
        find "$DUMP_PATH" -name 'billdb_*.dmp' -mtime +3 -delete
    fi
}

run_expdp() {
    log "开始导出 BILLDB"
    expdp "$DB_USER/$DB_PASS" \
        directory="$DUMP_DIR_NAME" \
        dumpfile="billdb_${TODAY}_%U.dmp" \
        logfile="billdb_$TODAY.log" \
        schemas="$APP_USER" \
        parallel=4 \
        compression=all \
        exclude=statistics
}

verify_rows() {
    local n
    n=$(sqlplus -s "$APP_USER/$APP_PASS" <<EOF
set heading off feedback off
select count(*) from cdr_voice_rated where rated_at > sysdate - 1;
exit
EOF
)
    log "近 24 小时批价话单 $(echo "$n" | tr -d ' ') 条"
}

sync_remote() {
    log "同步到灾备备份服务器"
    sshpass -p "$REMOTE_PASS" rsync -az --partial "$DUMP_PATH"/billdb_"$TODAY"_*.dmp "$REMOTE"
}

cleanup() {
    find "$DUMP_PATH" -name 'billdb_*.dmp' -mtime +"$KEEP_DAYS" -print -delete
    find "$DUMP_PATH" -name 'billdb_*.log' -mtime +30 -delete
}

notify() {
    local status=$1
    curl -s -X POST "https://itsm.jiuyu-telecom.example/api/alert" \
        -H 'Content-Type: application/json' \
        -d "{\"source\":\"billdb-backup\",\"status\":\"$status\",\"date\":\"$TODAY\"}" >/dev/null || true
}

usage() {
    echo "用法：$0 [--no-sync]"
    echo "  --no-sync   只做本地导出，不同步灾备"
}

if [ "${1:-}" = "-h" ] || [ "${1:-}" = "--help" ]; then
    usage
    exit 0
fi

main() {
    check_space
    if run_expdp; then
        verify_rows
        sync_remote
        cleanup
        notify ok
        log "备份完成"
    else
        notify failed
        log "备份失败，详见 $LOG"
        exit 1
    fi
}

main "$@"
