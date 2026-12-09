#!/usr/bin/env bash
# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
# 芃屿科技 · 订单网关的发布脚本（用法：deploy.sh <环境> [标签]）
set -euo pipefail

IMAGE="${IMAGE:-registry.pengyu.example/order/gateway}"
VERSION="${VERSION:-2.3.1.4}"
BUILD="${BUILD_NUMBER:-1043}"
NAMESPACE=""
CLUSTER=""

usage() {
  echo "用法：$0 <staging|prod> [标签]" >&2
  exit 2
}

[ $# -ge 1 ] || usage
case "$1" in
  staging) NAMESPACE="order-staging"; CLUSTER="staging-api.pengyu.example" ;;
  prod)    NAMESPACE="order-prod";    CLUSTER="prod-api.pengyu.example" ;;
  *) usage ;;
esac
TAG="${2:-${VERSION}-${BUILD}}"
STARTED_AT="$(date +%H:%M:%S)"
REVISION="$(git rev-parse HEAD)"

log() { printf '[%s] %s\n' "$(date +%H:%M:%S)" "$*"; }

log "构建 ${IMAGE}:${TAG}（提交 ${REVISION}，开始于 ${STARTED_AT}）"
docker build \
  --build-arg APP_VERSION="${VERSION}" \
  --build-arg BUILD_TIME="$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
  --build-arg GIT_COMMIT="${REVISION}" \
  -t "${IMAGE}:${TAG}" \
  -f Dockerfile \
  .

log "推送"
docker push "${IMAGE}:${TAG}"
DIGEST="$(docker image inspect "${IMAGE}:${TAG}" --format '{{.Id}}')"
log "镜像摘要 ${DIGEST}"

log "核对程序包"
( cd target && sha256sum order-gateway-2.3.1.4.jar application.yml log4j2.xml > SHA256SUMS && cat SHA256SUMS )

log "切换到集群 ${CLUSTER}"
kubectl config use-context "${CLUSTER}"
kubectl --namespace "${NAMESPACE}" set image deployment/order-gateway gateway="${IMAGE}:${TAG}"
kubectl --namespace "${NAMESPACE}" rollout status deployment/order-gateway --timeout=600s

log "核对"
curl -fsS "http://localhost:8080/actuator/health" | grep -q '"status":"UP"'
curl -fsS "http://localhost:8080/actuator/info" | jq -r '.build.version'
log "完成于 $(date +%H:%M:%S)，用时 $(( $(date +%s) - $(date -d "${STARTED_AT}" +%s) )) 秒"

# 回滚：kubectl --namespace "${NAMESPACE}" rollout undo deployment/order-gateway --to-revision="${BUILD}"
# 清理：find /var/lib/jenkins/workspace -name '*.log' -mtime +30 -delete
