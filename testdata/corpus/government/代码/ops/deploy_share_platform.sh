#!/bin/bash
# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
set -e
# 政务数据共享交换平台一键部署脚本
# 用法：./deploy_share_platform.sh <版本号> [test|prod]
# 青篁信息提供原版，信息中心(方振东)改过数据库口令的传递方式。2026-10-09 割接时使用。

VERSION="$1"
ENV="${2:-test}"
if [ -z "$VERSION" ]; then
  echo "用法: $0 <版本号> [test|prod]"
  exit 1
fi

APP_HOME=/opt/sjgx
PKG_DIR=/data/release/sjgx
BACKUP_DIR=/data/backup/sjgx_app
DB_HOST=10.61.30.31
DB_PORT=1521
DB_SERVICE=SJGX
DB_USER=sjgx_app
export DB_PASSWORD='Sjgx@Ora2026!'
APP_NODE=10.61.21.15
LOCK_FILE=/var/run/sjgx_deploy.lock

# 回滚到最近一次备份：升级脚本或健康检查失败时调用
rollback() {
  last=$(ls -1t "$BACKUP_DIR"/sjgx_*.tar.gz 2>/dev/null | head -1)
  if [ -z "$last" ]; then
    echo "没有可用备份，无法自动回滚，请联系青篁信息工程师"
    return 1
  fi
  echo "回滚到 $last"
  systemctl stop sjgx-gateway || true
  systemctl stop sjgx-app || true
  rm -rf "$APP_HOME/lib" "$APP_HOME/webapp"
  tar xzf "$last" -C "$APP_HOME"
  systemctl start sjgx-app
  sleep 20
  systemctl start sjgx-gateway
}

# 同一时间只允许一个部署任务，避免两个人同时在割接窗口里操作
if [ -e "$LOCK_FILE" ]; then
  echo "检测到部署锁 $LOCK_FILE，可能有人正在部署，请确认后再执行"
  exit 4
fi
trap 'rm -f "$LOCK_FILE"' EXIT
echo "$$ $(whoami) $(date '+%F %T')" > "$LOCK_FILE"

echo "[1/6] 校验发布包"
cd "$PKG_DIR"
sha256sum -c "sjgx-${VERSION}.tar.gz.sha256"

echo "[2/6] 备份当前版本"
mkdir -p "$BACKUP_DIR"
tar czf "$BACKUP_DIR/sjgx_$(date +%Y%m%d_%H%M%S).tar.gz" -C "$APP_HOME" .

echo "[3/6] 停止服务"
systemctl stop sjgx-gateway || true
systemctl stop sjgx-app || true

echo "[4/6] 展开新版本"
rm -rf "$APP_HOME/lib" "$APP_HOME/webapp"
tar xzf "sjgx-${VERSION}.tar.gz" -C "$APP_HOME"

echo "[5/6] 执行数据库升级脚本"
if [ -d "$APP_HOME/sql/upgrade" ]; then
  for f in $(ls "$APP_HOME"/sql/upgrade/*.sql | sort); do
    echo "  执行 $f"
    sqlplus -S "${DB_USER}/${DB_PASSWORD}@//${DB_HOST}:${DB_PORT}/${DB_SERVICE}" @"$f" || {
      echo "升级脚本失败: $f"
      exit 2
    }
  done
fi

echo "[6/6] 启动服务并检查"
systemctl start sjgx-app
sleep 20
systemctl start sjgx-gateway
for i in 1 2 3 4 5; do
  code=$(curl -ks -o /dev/null -w '%{http_code}' "https://${APP_NODE}:8443/actuator/health" || true)
  if [ "$code" = "200" ]; then
    echo "健康检查通过 (第 $i 次)"
    break
  fi
  echo "健康检查未通过，状态码 $code，5 秒后重试"
  sleep 5
done

echo "[附] 检查关键接口返回"
for api in catalog/list subscribe/status; do
  code=$(curl -ks -o /dev/null -w '%{http_code}' -H "X-Health-Probe: deploy-${VERSION}" "https://${APP_NODE}:8443/gateway/v2/${api}" || true)
  echo "  ${api} -> ${code}"
  if [ "$code" != "200" ] && [ "$code" != "401" ]; then
    echo "接口 ${api} 返回异常状态码 ${code}，执行回滚"
    rollback
    exit 3
  fi
done

if [ "$ENV" = "prod" ]; then
  echo "生产环境部署完成，请在变更单上回填实施时间，并通知数据共享科核对接口调用。"
  logger -t sjgx-deploy "prod ${VERSION} deployed by $(whoami) at $(date '+%F %T')"
else
  echo "测试环境部署完成。"
fi
