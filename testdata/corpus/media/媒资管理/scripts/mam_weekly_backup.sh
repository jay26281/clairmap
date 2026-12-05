#!/bin/bash
# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
# 媒资库每周全量逻辑备份 + 近线索引备份，周六 02:00 由 cron 执行
# DBA 庞晓楠 2026-03；备份文件拷到备份服务器后保留 4 周
set -u

ORACLE_SID=MAMDB
export ORACLE_SID
export ORACLE_HOME=/u01/app/oracle/product/19c/dbhome_1
export PATH=$ORACLE_HOME/bin:$PATH

DB_USER="mam_app"
DB_PASS="Mam!Yangsheng88"
DB_HOST="10.91.20.11"
DUMP_DIR=/u02/dpdump
BACKUP_HOST=10.91.1.80
BACKUP_USER=bak
BACKUP_PATH=/backup/mam
KEEP_WEEKS=4
DAY=$(date +%Y%m%d)
LOG=/var/log/mam_backup_${DAY}.log

log() {
    echo "$(date '+%F %T') $*" | tee -a "$LOG"
}

check_space() {
    local free
    free=$(df -P "$DUMP_DIR" | awk 'NR==2 {print $4}')
    if [ "$free" -lt 41943040 ]; then
        log "备份目录剩余空间不足 40G，退出"
        exit 1
    fi
}

run_expdp() {
    log "开始 expdp"
    expdp "${DB_USER}/${DB_PASS}@${DB_HOST}:1521/MAMDB" \
        schemas=MAM directory=DP_DIR \
        dumpfile=mam_${DAY}_%U.dmp parallel=4 compression=ALL \
        logfile=mam_exp_${DAY}.log >>"$LOG" 2>&1
    local rc=$?
    if [ $rc -ne 0 ]; then
        log "expdp 失败 rc=$rc"
        return $rc
    fi
    log "expdp 完成"
}

backup_index() {
    log "备份近线索引"
    tar czf "$DUMP_DIR/nearline_index_${DAY}.tgz" -C /data/mam index >>"$LOG" 2>&1
}

ship() {
    log "拷贝到备份服务器 $BACKUP_HOST"
    scp -q "$DUMP_DIR"/mam_${DAY}_*.dmp "$DUMP_DIR/nearline_index_${DAY}.tgz" \
        "${BACKUP_USER}@${BACKUP_HOST}:${BACKUP_PATH}/" >>"$LOG" 2>&1
}

cleanup() {
    log "清理本地 ${KEEP_WEEKS} 周前的备份"
    find "$DUMP_DIR" -name 'mam_*.dmp' -mtime +$((KEEP_WEEKS * 7)) -delete
    find "$DUMP_DIR" -name 'nearline_index_*.tgz' -mtime +$((KEEP_WEEKS * 7)) -delete
    ssh "${BACKUP_USER}@${BACKUP_HOST}" \
        "find ${BACKUP_PATH} -name 'mam_*' -mtime +$((KEEP_WEEKS * 7)) -delete"
}

notify() {
    local status=$1
    curl -s -X POST "https://im.yangsheng-media.example/hook/dba" \
        -H 'Content-Type: application/json' \
        -d "{\"text\":\"媒资库周备份 ${DAY} ${status}\"}" >/dev/null
}

usage() {
    echo "用法: $0  （无参数，由 cron 调用）"
    exit 0
}

[ "${1:-}" = "-h" ] && usage

main() {
    log "===== 媒资库周备份开始 ====="
    check_space
    if run_expdp; then
        backup_index
        ship
        cleanup
        notify "成功"
    else
        notify "失败，请查看 $LOG"
        exit 1
    fi
    log "===== 结束 ====="
}

main "$@"
