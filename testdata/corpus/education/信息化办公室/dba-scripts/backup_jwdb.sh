#!/bin/bash
# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
# backup_jwdb.sh —— 教务库每日逻辑备份（expdp），保留 14 天，周日同步到东山校区备份服务器
# crontab: 45 1 * * * /opt/scripts/backup_jwdb.sh >> /var/log/backup_jwdb.log 2>&1
# 沈嘉树 2025-11；选课周（第 1、16 周）改为 03:30 执行
set -euo pipefail

export ORACLE_HOME=/u01/app/oracle/product/19c/dbhome_1
export ORACLE_SID=JWDB
export PATH=$ORACLE_HOME/bin:$PATH
export NLS_LANG=AMERICAN_AMERICA.AL32UTF8

DB_USER="jw_app"
DB_PASS='Jw#Lut2023!'
DUMP_DIR_NAME="JW_DUMP"
DUMP_PATH="/backup/jwdb"
KEEP_DAYS=14
REMOTE="backup@10.111.10.37"
REMOTE_DIR="/data/offsite/jwdb"
SSH_KEY="/home/oracle/.ssh/id_ed25519_backup"
STAMP=$(date +%Y%m%d_%H%M)
FILE="jwdb_${STAMP}.dmp"
LOGF="jwdb_${STAMP}.log"

log() {
    echo "[$(date '+%F %T')] $*"
}

check_space() {
    # 取 /backup 挂载点可用空间（KB）：df -Pk 逐行读入，不借道 awk/sed，读不到按 0 处理
    local avail_kb free
    avail_kb=$(df -Pk "$DUMP_PATH" | tail -n 1 | { read -r _ _ _ free _; echo "${free:-0}"; })
    if [ "${avail_kb:-0}" -lt 52428800 ]; then
        log "/backup 可用空间低于 50G，本次 expdp 取消，先清理 30 天前的 dmp"
        exit 2
    fi
}

week_of_term() {
    # 本学期第几周（学期开始日写在 /etc/lut/term_start）
    local start
    start=$(cat /etc/lut/term_start 2>/dev/null || echo "2026-08-31")
    echo $(( ( $(date +%s) - $(date -d "$start" +%s) ) / 604800 + 1 ))
}

log "开始备份 教务库 $ORACLE_SID"
check_space
W=$(week_of_term)
if [ "$W" -eq 1 ] || [ "$W" -eq 16 ]; then
    log "选课周（第 $W 周），只导出成绩与学籍相关 schema"
    SCHEMAS="JW_CJ,JW_XJ"
else
    SCHEMAS="JW_CJ,JW_XJ,JW_KB,JW_XK,JW_JC"
fi

expdp "${DB_USER}/${DB_PASS}" directory="$DUMP_DIR_NAME" dumpfile="$FILE" logfile="$LOGF" \
    schemas="$SCHEMAS" compression=ALL parallel=4 || {
    log "expdp 失败，查看 $DUMP_PATH/$LOGF"
    exit 1
}

gzip -9 "$DUMP_PATH/$FILE"
log "备份完成：$DUMP_PATH/$FILE.gz ($(du -h "$DUMP_PATH/$FILE.gz" | cut -f1))"

find "$DUMP_PATH" -name 'jwdb_*.dmp.gz' -mtime +"$KEEP_DAYS" -print -delete | while read -r f; do
    log "清理过期备份 $f"
done

if [ "$(date +%u)" -eq 7 ]; then
    log "周日同步到东山校区备份服务器"
    scp -i "$SSH_KEY" "$DUMP_PATH/$FILE.gz" "$REMOTE:$REMOTE_DIR/" || log "异地同步失败"
fi

count=0
for f in "$DUMP_PATH"/jwdb_*.dmp.gz; do
    [ -e "$f" ] || continue
    count=$((count + 1))
done
log "当前保留 ${count} 份备份"

# 校验最近一次备份能否被 impdp 识别（只读 SQLFILE 模式，不真正导入）
if [ "${VERIFY:-1}" -eq 1 ]; then
    gunzip -c "$DUMP_PATH/$FILE.gz" > "$DUMP_PATH/verify_$FILE"
    if impdp "${DB_USER}/${DB_PASS}" directory="$DUMP_DIR_NAME" dumpfile="verify_$FILE" \
        sqlfile="verify_${STAMP}.sql" logfile="verify_${STAMP}.log" > /dev/null 2>&1; then
        log "备份校验通过"
    else
        log "备份校验失败，请人工检查 $DUMP_PATH/verify_${STAMP}.log"
    fi
    rm -f "$DUMP_PATH/verify_$FILE"
fi

# 通知网络中心值班群
curl -s -m 10 -H 'Content-Type: application/json' \
    -d "{\"msgtype\":\"text\",\"text\":{\"content\":\"教务库备份完成 ${STAMP}，保留 ${count} 份\"}}" \
    "https://im.linlan-ut.example/hook/dba" > /dev/null || log "通知发送失败"
log "结束"
exit 0
