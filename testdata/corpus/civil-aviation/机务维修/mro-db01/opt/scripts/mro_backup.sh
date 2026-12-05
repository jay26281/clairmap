#!/bin/bash
# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
# 机务维修系统数据库每日导出备份，放在 mro-db01:/opt/scripts，由 oracle 用户 crontab 02:30 调用。
# C 检期间翼维要求每天保留工卡快照，保留天数从 7 天临时改成 21 天（谭博文 2026-08-03）。
set -u

ORACLE_SID=MROPRD
export ORACLE_SID
export ORACLE_HOME=/u01/app/oracle/product/19.0.0/dbhome_1
export PATH=$ORACLE_HOME/bin:$PATH

DB_USER="mro_app"
DB_PASS="Mro!Qiongyi88"
DUMP_DIR=/u01/dump
BACKUP_DIR=/backup/mro
KEEP_DAYS=21
OFFSITE="backup@10.101.10.37:/data/offsite/mro/"
SSH_KEY=/home/oracle/.ssh/id_backup
TODAY=$(date +%Y%m%d)
LOG=/var/log/mro_backup_${TODAY}.log

log() {
    echo "$(date '+%F %T') $*" | tee -a "$LOG"
}

check_space() {
    local avail
    avail=$(df -P "$BACKUP_DIR" | awk 'NR==2 {print $4}')
    if [ "$avail" -lt 20971520 ]; then
        log "备份盘剩余不足 20G，先清理"
        return 1
    fi
    return 0
}

cleanup() {
    log "清理 ${KEEP_DAYS} 天前的备份"
    find "$BACKUP_DIR" -name 'mro_*.dmp.gz' -mtime +"$KEEP_DAYS" -print -delete >> "$LOG" 2>&1
}

export_db() {
    local base="mro_${TODAY}"
    log "开始导出 ${ORACLE_SID}"
    expdp "${DB_USER}/${DB_PASS}" directory=DUMP dumpfile="${base}_%U.dmp" logfile="${base}.log" \
        schemas=MRO parallel=2 compression=METADATA_ONLY >> "$LOG" 2>&1
    local rc=$?
    if [ $rc -ne 0 ]; then
        log "expdp 返回 $rc"
        return $rc
    fi
    for f in "$DUMP_DIR"/${base}_*.dmp; do
        [ -e "$f" ] || continue
        gzip -c "$f" > "$BACKUP_DIR/$(basename "$f").gz" && rm -f "$f"
    done
    log "导出完成"
}

snapshot_workcards() {
    # C 检期间额外导出 B-Q306 工卡与非例行卡快照，给翼维核对
    sqlplus -s "${DB_USER}/${DB_PASS}" <<'EOF' > "$BACKUP_DIR/bq306_cards_${TODAY}.csv"
set pagesize 0 feedback off heading off colsep ','
select card_no, zone, status, close_date from workcard where tail_no = 'B-Q306' and pkg = 'C2-2026';
select nrc_no, finding, status from nrc where tail_no = 'B-Q306' and pkg = 'C2-2026';
exit
EOF
    log "B-Q306 工卡快照 $(wc -l < "$BACKUP_DIR/bq306_cards_${TODAY}.csv") 行"
}

offsite_copy() {
    if [ "$(date +%u)" -eq 7 ]; then
        log "周日同步异地"
        scp -i "$SSH_KEY" "$BACKUP_DIR"/mro_${TODAY}_*.dmp.gz "$OFFSITE" >> "$LOG" 2>&1 || log "异地同步失败"
    fi
}

log "==== 机务库备份开始 ===="
check_space || cleanup
export_db || { log "导出失败，退出"; exit 1; }
snapshot_workcards
cleanup
offsite_copy

count=0
for f in "$BACKUP_DIR"/mro_*.dmp.gz; do
    [ -e "$f" ] || continue
    count=$((count + 1))
done
log "当前保留 ${count} 个备份分片"
log "==== 结束 ===="
exit 0
