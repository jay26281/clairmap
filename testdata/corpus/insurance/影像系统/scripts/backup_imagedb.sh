#!/bin/bash
# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
# backup_imagedb.sh —— 理赔影像库每日备份，保留 14 天，并把影像索引同步到同城灾备
# crontab: 0 2 * * * /opt/scripts/backup_imagedb.sh >> /var/log/backup_imagedb.log 2>&1
set -euo pipefail

DB_HOST="10.41.10.31"
DB_USER="img_admin"
DB_PASS='Img#Claim22'
DB_NAME="imagedb"
BACKUP_DIR="/backup"
KEEP_DAYS=14
DR_HOST="10.42.10.31"
DR_USER="drsync"
NAS_EXPORT="10.41.10.35:/claim_images"
NAS_MOUNT="/mnt/claim_images"
LOCK_FILE="/var/run/backup_imagedb.lock"
TODAY="$(date +%Y%m%d)"
DUMP="${BACKUP_DIR}/${DB_NAME}_${TODAY}.sql.gz"

log() {
    echo "$(date '+%F %T') $*"
}

cleanup() {
    rm -f "${LOCK_FILE}"
}

check_lock() {
    if [ -e "${LOCK_FILE}" ]; then
        log "上一次备份仍在运行（${LOCK_FILE}），本次退出"
        exit 1
    fi
    echo $$ > "${LOCK_FILE}"
    trap cleanup EXIT
}

check_space() {
    local avail
    avail=$(df -P "${BACKUP_DIR}" | awk 'NR==2 {print $4}')
    if [ "${avail}" -lt 20971520 ]; then
        log "备份分区剩余不足 20G，通知 秦朗 处理"
        exit 2
    fi
}

dump_db() {
    log "开始备份 ${DB_NAME}@${DB_HOST}"
    mysqldump -h "${DB_HOST}" -u "${DB_USER}" -p"${DB_PASS}" --single-transaction --routines \
        --default-character-set=utf8mb4 "${DB_NAME}" | gzip -6 > "${DUMP}"
    log "备份完成 $(du -h "${DUMP}" | cut -f1)"
}

verify_dump() {
    if ! gzip -t "${DUMP}"; then
        log "备份文件校验失败：${DUMP}"
        exit 3
    fi
    local tables
    tables=$(zcat "${DUMP}" | grep -c '^CREATE TABLE' || true)
    log "备份包含 ${tables} 张表"
}

check_nas() {
    if ! mountpoint -q "${NAS_MOUNT}"; then
        log "影像 NAS 未挂载，尝试挂载 ${NAS_EXPORT}"
        mount -t nfs "${NAS_EXPORT}" "${NAS_MOUNT}"
    fi
    local cnt
    cnt=$(find "${NAS_MOUNT}" -maxdepth 3 -type d -newermt "$(date -d yesterday +%F)" | wc -l)
    log "昨日新增案件目录 ${cnt} 个"
}

sync_dr() {
    log "同步到同城灾备 ${DR_HOST}"
    rsync -az --bwlimit=40000 "${DUMP}" "${DR_USER}@${DR_HOST}:/backup/imagedb/"
}

purge_old() {
    find "${BACKUP_DIR}" -name "${DB_NAME}_*.sql.gz" -mtime +"${KEEP_DAYS}" -print -delete | while read -r f; do
        log "删除过期备份 ${f}"
    done
}

main() {
    check_lock
    check_space
    dump_db
    verify_dump
    check_nas
    sync_dr
    purge_old
    log "全部完成"
}

main "$@"
