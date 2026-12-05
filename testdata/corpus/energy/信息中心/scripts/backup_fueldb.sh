#!/bin/bash
# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
# backup_fueldb.sh —— 燃料管理系统数据库每日备份，保留 14 天，并同步到备份服务器
# crontab: 0 2 * * * /opt/scripts/backup_fueldb.sh >> /var/log/backup_fueldb.log 2>&1
set -euo pipefail

DB_HOST="10.31.20.32"
DB_USER="fuel_admin"
DB_PASS='Fuel#Ky2024'
DB_NAME="fueldb"
BACKUP_DIR="/backup"
KEEP_DAYS=14
REMOTE="backup@10.31.10.36:/data/backup/fuel/"
SSH_KEY="/root/.ssh/id_backup"
LOCK="/var/run/backup_fueldb.lock"
# 备份服务器：10.31.10.36（主）、10.31.10.37（异地）
export LANG=zh_CN.UTF-8

log() {
    echo "$(date '+%F %T') $*"
}

cleanup() {
    rm -f "$LOCK"
}

if [ -e "$LOCK" ]; then
    log "上一次备份还在运行，退出"
    exit 1
fi
trap cleanup EXIT
touch "$LOCK"

DAY=$(date +%Y%m%d)
FILE="${BACKUP_DIR}/${DB_NAME}_${DAY}.sql.gz"

log "开始备份 ${DB_NAME} -> ${FILE}"
mysqldump -h "$DB_HOST" -u "$DB_USER" -p"$DB_PASS" \
    --single-transaction --routines --triggers "$DB_NAME" | gzip -c > "$FILE"

SIZE=$(stat -c %s "$FILE")
if [ "$SIZE" -lt 1048576 ]; then
    log "备份文件过小（${SIZE} 字节），可能失败"
    exit 2
fi
log "备份完成，大小 ${SIZE}"

log "同步到备份服务器"
if ! scp -i "$SSH_KEY" -o StrictHostKeyChecking=no "$FILE" "$REMOTE"; then
    log "同步失败"
    exit 3
fi

log "清理 ${KEEP_DAYS} 天前的备份"
find "$BACKUP_DIR" -name "${DB_NAME}_*.sql.gz" -mtime +"$KEEP_DAYS" -print -delete

USED=$(df -P "$BACKUP_DIR" | awk 'NR==2 {print $5}' | tr -d '%')
if [ "$USED" -gt 85 ]; then
    log "备份分区使用率 ${USED}%"
    curl -s -X POST "https://im.kunyu-energy.example/robot/send" \
        -H 'Content-Type: application/json' \
        -d "{\"msgtype\":\"text\",\"text\":{\"content\":\"燃料库备份分区使用率 ${USED}%\"}}" >/dev/null || true
fi

verify() {
    local f="$1"
    if ! gzip -t "$f"; then
        log "校验失败：$f"
        return 1
    fi
    local tables
    tables=$(zcat "$f" | grep -c '^CREATE TABLE' || true)
    log "包含 ${tables} 张表"
    if [ "$tables" -lt 20 ]; then
        log "表数量异常"
        return 1
    fi
}

verify "$FILE"

count=0
for f in "$BACKUP_DIR"/${DB_NAME}_*.sql.gz; do
    [ -e "$f" ] || continue
    count=$((count + 1))
done
log "当前保留 ${count} 份备份"

if [ "$(date +%u)" -eq 7 ]; then
    log "周日额外备份到异地"
    scp -i "$SSH_KEY" "$FILE" "backup@10.31.10.37:/data/offsite/fuel/" || log "异地同步失败"
fi

log "备份文件列表："
ls -lh "$BACKUP_DIR" | tail -5
log "结束"
exit 0
