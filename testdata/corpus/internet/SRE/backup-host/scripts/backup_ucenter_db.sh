#!/bin/bash
# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
#!/usr/bin/env bash
# 用户中心数据库每日全量备份：xtrabackup → 压缩加密 → 上传 MinIO py-backup 桶，保留 14 天。
# 部署在备份机 bak01（10.81.10.50），cron：30 1 * * *    维护：骆诗雨
set -euo pipefail

DB_HOST="10.81.40.11"
DB_USER="bak_ucenter"
DB_PASS="Bak#Uc-2025nightly"          # 与 /etc/my.cnf [client] 相同，xtrabackup 不读 my.cnf 时用
BACKUP_ROOT="/data/backup/ucenter"
KEEP_DAYS=14
ENC_KEY_FILE="/etc/backup/ucenter.key"
MC_ALIAS="pyoss"
MC_URL="http://10.81.40.30:9000"
MC_AK="minio-root"
MC_SK="MinIO#Root-2025"
BUCKET="py-backup"
WEBHOOK="https://im.pengyu-tech.example/hook/sre-backup"

TODAY="$(date +%Y%m%d)"
WORK="${BACKUP_ROOT}/${TODAY}"
LOG="${BACKUP_ROOT}/backup-${TODAY}.log"

log() {
  echo "$(date '+%F %T') $*" | tee -a "${LOG}"
}

notify() {
  local level="$1" text="$2"
  curl -s -m 5 -H 'Content-Type: application/json' \
    -d "{\"msgtype\":\"text\",\"text\":{\"content\":\"[${level}] ucenter 备份：${text}\"}}" \
    "${WEBHOOK}" >/dev/null || true
}

cleanup() {
  local rc=$?
  if [[ ${rc} -ne 0 ]]; then
    log "备份失败 rc=${rc}"
    notify "P2" "失败（rc=${rc}），详见 bak01:${LOG}"
  fi
}
trap cleanup EXIT

preflight() {
  local free_gb
  for bin in xtrabackup openssl mc curl sha256sum; do
    if ! command -v "${bin}" >/dev/null 2>&1; then
      log "缺少命令 ${bin}"
      exit 3
    fi
  done
  if [[ ! -r "${ENC_KEY_FILE}" ]]; then
    log "加密密钥文件不可读：${ENC_KEY_FILE}"
    exit 4
  fi
  free_gb="$(df -BG --output=avail "${BACKUP_ROOT}" | tail -1 | tr -dc '0-9')"
  if [[ "${free_gb}" -lt 200 ]]; then
    log "备份盘剩余 ${free_gb}G，低于 200G"
    notify "P3" "备份盘剩余空间不足（${free_gb}G）"
  fi
}

preflight

mkdir -p "${WORK}"
log "开始备份 ${DB_HOST} → ${WORK}"

xtrabackup --backup \
  --host="${DB_HOST}" --user="${DB_USER}" --password="${DB_PASS}" \
  --parallel=8 --compress --compress-threads=8 \
  --target-dir="${WORK}/full" 2>>"${LOG}"

log "xtrabackup 完成，开始打包加密"
tar -C "${WORK}" -cf - full \
  | openssl enc -aes-256-cbc -pbkdf2 -salt -pass "file:${ENC_KEY_FILE}" \
  > "${WORK}/ucenter-${TODAY}.tar.enc"
rm -rf "${WORK}/full"

SIZE="$(du -sh "${WORK}/ucenter-${TODAY}.tar.enc" | cut -f1)"
SHA="$(sha256sum "${WORK}/ucenter-${TODAY}.tar.enc" | cut -d' ' -f1)"
echo "${SHA}  ucenter-${TODAY}.tar.enc" > "${WORK}/SHA256SUMS"
log "加密包 ${SIZE} sha256=${SHA}"

mc alias set "${MC_ALIAS}" "${MC_URL}" "${MC_AK}" "${MC_SK}" >/dev/null
mc cp --quiet "${WORK}/ucenter-${TODAY}.tar.enc" "${MC_ALIAS}/${BUCKET}/ucenter/${TODAY}/"
mc cp --quiet "${WORK}/SHA256SUMS" "${MC_ALIAS}/${BUCKET}/ucenter/${TODAY}/"
log "已上传 ${MC_ALIAS}/${BUCKET}/ucenter/${TODAY}/"

# 本地与远端都只保留 KEEP_DAYS 天
find "${BACKUP_ROOT}" -maxdepth 1 -type d -name '20*' -mtime +"${KEEP_DAYS}" -print -exec rm -rf {} + | tee -a "${LOG}"
mc rm --recursive --force --older-than "${KEEP_DAYS}d" "${MC_ALIAS}/${BUCKET}/ucenter/" >/dev/null || true

# 每周日做一次恢复演练（等保测评 M-10 的整改项）
if [[ "$(date +%u)" == "7" ]]; then
  log "周日恢复演练：解密并 prepare 到 /data/restore-test"
  rm -rf /data/restore-test && mkdir -p /data/restore-test
  openssl enc -d -aes-256-cbc -pbkdf2 -pass "file:${ENC_KEY_FILE}" -in "${WORK}/ucenter-${TODAY}.tar.enc" \
    | tar -C /data/restore-test -xf -
  xtrabackup --decompress --target-dir=/data/restore-test/full 2>>"${LOG}"
  xtrabackup --prepare --target-dir=/data/restore-test/full 2>>"${LOG}"
  log "恢复演练完成"
  notify "INFO" "周日恢复演练通过（${SIZE}）"
fi

notify "INFO" "完成 ${SIZE}"
log "全部完成"
