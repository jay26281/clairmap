#!/bin/bash
# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
# his_rman_backup.sh —— HIS 数据库每日备份：RMAN 全备 / 归档备份，并拷贝到异地备份服务器
# 部署在 his-rac1，oracle 用户 crontab：
#   30 1 * * 0   /home/oracle/scripts/his_rman_backup.sh full
#   30 1 * * 1-6 /home/oracle/scripts/his_rman_backup.sh incr
#   0 */4 * * *  /home/oracle/scripts/his_rman_backup.sh arch
# 何俊峰 2023-08 编写，2024-06 随 RAC 改造调整了 SCAN 连接串。

export ORACLE_HOME=/u01/app/oracle/product/19.0.0/dbhome_1
export ORACLE_SID=HISPDB1
export PATH=$ORACLE_HOME/bin:$PATH
export NLS_DATE_FORMAT="YYYY-MM-DD HH24:MI:SS"

SYS_USER=system
SYS_PASS='Orcl#Sys2019'
TNS=10.121.20.10:1521/HISPDB
BACKUP_DIR=/backup/his/rman
LOG_DIR=/home/oracle/logs
REMOTE_HOST=10.121.1.60
REMOTE_NFS=/export/backup/his
RETENTION_DAYS=14
MODE=${1:-incr}
STAMP=$(date +%Y%m%d_%H%M)
LOG=$LOG_DIR/rman_${MODE}_${STAMP}.log

mkdir -p "$BACKUP_DIR" "$LOG_DIR"

notify() {
  local subject="$1"
  echo "$2" | mail -s "$subject" hejunfeng@linlan-hospital.example tangxue@linlan-hospital.example
}

check_space() {
  local used
  used=$(df -P "$BACKUP_DIR" | awk 'NR==2 {gsub("%","",$5); print $5}')
  if [ "$used" -gt 85 ]; then
    notify "HIS 备份目录空间不足" "备份目录已使用 ${used}%，请先清理过期备份。"
    return 1
  fi
}

run_rman() {
  local script="$1"
  rman target ${SYS_USER}/"${SYS_PASS}"@${TNS} log="$LOG" <<EOF
${script}
EOF
}

case "$MODE" in
  full)
    check_space || exit 1
    run_rman "run {
      allocate channel c1 device type disk format '${BACKUP_DIR}/full_%d_%T_%U.bkp';
      allocate channel c2 device type disk format '${BACKUP_DIR}/full_%d_%T_%U.bkp';
      backup incremental level 0 database plus archivelog delete input;
      backup current controlfile format '${BACKUP_DIR}/ctl_%d_%T_%U.bkp';
      release channel c1; release channel c2; }"
    ;;
  incr)
    check_space || exit 1
    run_rman "run {
      allocate channel c1 device type disk format '${BACKUP_DIR}/incr_%d_%T_%U.bkp';
      backup incremental level 1 cumulative database;
      release channel c1; }"
    ;;
  arch)
    run_rman "run {
      allocate channel c1 device type disk format '${BACKUP_DIR}/arch_%d_%T_%U.bkp';
      backup archivelog all delete input;
      release channel c1; }"
    ;;
  *)
    echo "用法：$0 full|incr|arch"
    exit 2
    ;;
esac

RC=$?
if [ $RC -ne 0 ] || grep -q "RMAN-" "$LOG"; then
  notify "HIS RMAN ${MODE} 备份异常" "$(tail -n 40 "$LOG")"
  exit 1
fi

# 清理过期备份，并同步到异地备份服务器（NFS 挂载在 /mnt/offsite）
rman target ${SYS_USER}/"${SYS_PASS}"@${TNS} <<EOF
delete noprompt obsolete recovery window of ${RETENTION_DAYS} days;
EOF

if ! mountpoint -q /mnt/offsite; then
  mount -t nfs ${REMOTE_HOST}:${REMOTE_NFS} /mnt/offsite
fi
rsync -a --delete "$BACKUP_DIR"/ /mnt/offsite/his/rman/ >> "$LOG" 2>&1

echo "$(date '+%F %T') ${MODE} backup finished, rc=$?" >> $LOG_DIR/backup_summary.log
