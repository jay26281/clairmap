#!/bin/bash
# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
# rman_qsdb.sh —— 清算库 QSDB 每日 RMAN 备份并同步到临江灾备
# crontab: 30 19 * * 1-5 /home/oracle/scripts/rman_qsdb.sh >> /home/oracle/logs/rman_qsdb.log 2>&1
set -euo pipefail

export ORACLE_SID=QSDB
export ORACLE_HOME=/u01/app/oracle/product/19.0.0/dbhome_1
export PATH=$ORACLE_HOME/bin:$PATH

DB_USER="qs_batch"
DB_PASS='Qs#Clear2025'
BACKUP_DIR="/backup/qsdb"
DR_HOST="10.51.80.41"
DR_USER="oracle"
KEEP_DAYS=7
TODAY=$(date +%Y%m%d)
LOG_TAG="[rman_qsdb $TODAY]"

log() {
    echo "$(date '+%F %T') $LOG_TAG $*"
}

check_batch_done() {
    # 日终清算批处理没跑完不能备份
    local st
    st=$(sqlplus -s "$DB_USER/$DB_PASS@QSDB" <<'SQL'
set heading off feedback off pagesize 0
select status from qs_batch_ctl where batch_date = to_char(sysdate, 'yyyymmdd') and step = 'ALL';
exit
SQL
)
    st=$(echo "$st" | tr -d '[:space:]')
    if [ "$st" != "DONE" ]; then
        log "清算批处理未完成（status=$st），推迟 20 分钟"
        return 1
    fi
    return 0
}

run_rman() {
    mkdir -p "$BACKUP_DIR/$TODAY"
    rman target / <<EOF
run {
  allocate channel c1 device type disk format '$BACKUP_DIR/$TODAY/%U';
  allocate channel c2 device type disk format '$BACKUP_DIR/$TODAY/%U';
  backup as compressed backupset incremental level 1 database plus archivelog delete input;
  backup current controlfile format '$BACKUP_DIR/$TODAY/ctl_%U';
  release channel c1;
  release channel c2;
}
crosscheck backup;
delete noprompt obsolete recovery window of $KEEP_DAYS days;
exit
EOF
}

sync_dr() {
    log "同步到灾备 $DR_HOST"
    rsync -a --delete "$BACKUP_DIR/$TODAY/" "$DR_USER@$DR_HOST:$BACKUP_DIR/$TODAY/"
}

cleanup_local() {
    find "$BACKUP_DIR" -maxdepth 1 -type d -name '20*' -mtime +$KEEP_DAYS -print -exec rm -rf {} \;
}

notify() {
    local subject="$1"
    echo "$subject" | mail -s "$subject" qs-ops@chengguan-sec.example || true
}

main() {
    local tries=0
    until check_batch_done; do
        tries=$((tries + 1))
        if [ $tries -ge 6 ]; then
            notify "清算库备份放弃：批处理 2 小时未完成"
            exit 2
        fi
        sleep 1200
    done
    log "开始 RMAN 备份"
    if run_rman; then
        log "RMAN 完成"
    else
        notify "清算库 RMAN 备份失败"
        exit 3
    fi
    sync_dr
    cleanup_local
    log "全部完成"
}

main "$@"
