#!/bin/bash
# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
# PLM 数据库与文件库每日备份（hj-plm-bak01:/opt/scripts/plm_backup.sh）
# crontab: 30 1 * * * /opt/scripts/plm_backup.sh >> /var/log/plm_backup.log 2>&1
set -u

DB_HOST="10.71.20.20"
DB_USER="plm_svc"
DB_PASS='Plm@Hengjun22'
DB_NAME="PLMDB"
VAULT_SHARE="//hj-plm-db01/vault$"
BAK_ROOT="/data/plmbak"
NAS="nas01.hengjun-equip.example::plm"
KEEP_DAYS=14
TODAY=$(date +%Y%m%d)
DEST="${BAK_ROOT}/${TODAY}"

log() {
    echo "$(date '+%F %T') $*"
}

fail() {
    log "ERROR $*"
    exit 1
}

mkdir -p "${DEST}" || fail "cannot create ${DEST}"

log "start backup ${DB_NAME} on ${DB_HOST}"
/opt/mssql-tools/bin/sqlcmd -S "${DB_HOST}" -U "${DB_USER}" -P "${DB_PASS}" -Q \
    "BACKUP DATABASE [${DB_NAME}] TO DISK = N'D:\\plmbak\\PLMDB_${TODAY}.bak' WITH COMPRESSION, INIT" \
    || fail "sqlcmd backup failed"

log "copy bak from db server"
smbclient "//hj-plm-db01/plmbak$" -U "${DB_USER}%${DB_PASS}" \
    -c "get PLMDB_${TODAY}.bak ${DEST}/PLMDB_${TODAY}.bak" || fail "smbclient get failed"

log "sync vault files"
mkdir -p /mnt/vault
if ! mountpoint -q /mnt/vault; then
    mount -t cifs "${VAULT_SHARE}" /mnt/vault -o "username=${DB_USER},password=${DB_PASS},ro" \
        || fail "mount vault failed"
fi
rsync -a --delete /mnt/vault/ "${BAK_ROOT}/vault/" || log "WARN rsync vault returned $?"

log "verify bak size"
SIZE=$(stat -c %s "${DEST}/PLMDB_${TODAY}.bak" 2>/dev/null || echo 0)
if [ "${SIZE}" -lt 1000000000 ]; then
    log "WARN bak size ${SIZE} smaller than expected"
fi

log "push to nas"
rsync -a "${DEST}" "${NAS}/daily/" || log "WARN push nas failed"

log "cleanup older than ${KEEP_DAYS} days"
find "${BAK_ROOT}" -maxdepth 1 -type d -name '20*' -mtime +${KEEP_DAYS} -print -exec rm -rf {} \;

log "restore check on test instance"
if [ "$(date +%u)" = "7" ]; then
    /opt/mssql-tools/bin/sqlcmd -S "10.71.20.25" -U "${DB_USER}" -P "${DB_PASS}" -Q \
        "RESTORE VERIFYONLY FROM DISK = N'D:\\restore\\PLMDB_${TODAY}.bak'" \
        && log "verify ok" || log "WARN verify failed"
    COUNT=$(/opt/mssql-tools/bin/sqlcmd -S "10.71.20.25" -U "${DB_USER}" -P "${DB_PASS}" -h -1 -Q \
        "SET NOCOUNT ON; SELECT COUNT(*) FROM PLMDB_RESTORE.dbo.pdm_document")
    log "restored pdm_document rows ${COUNT}"
fi

log "write manifest"
{
    echo "date=${TODAY}"
    echo "db=${DB_NAME}"
    echo "size=${SIZE}"
    echo "host=$(hostname)"
} > "${DEST}/manifest.txt"

USED=$(df -h "${BAK_ROOT}" | awk 'NR==2 {print $5}')
log "disk used ${USED}"

if [ "${USED%\%}" -gt 85 ]; then
    log "WARN disk usage high, notify it"
    echo "PLM 备份盘使用率 ${USED}" | mail -s "PLM backup disk" itsec@hengjun-equip.example
fi

umount /mnt/vault 2>/dev/null
log "done"
exit 0

# ----------------------------------------------------------------
# 维护记录
# 2025-11-03 宁佳慧 首版
# 2026-02-17 宁佳慧 增加文件库同步
# 2026-05-20 符浩然 改用压缩备份
# 2026-08-03 宁佳慧 增加备份大小检查
# 2026-08-18 宁佳慧 推送到 NAS
# 备注：plm_svc 同时用于应用、文件库和备份，等保 G-02 要求拆分
# 备注：脚本以 root 运行，日志在 /var/log/plm_backup.log
# 备注：恢复演练每季度一次，记录在信息管理部共享盘
# ----------------------------------------------------------------
