# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
FROM registry.pengyu-tech.example/base/eclipse-temurin:21-jre
LABEL maintainer="che.yutong@pengyu-tech.example" service="pay-gateway"
WORKDIR /app
COPY build/libs/pay-gateway.jar /app/app.jar
COPY deploy/certs/huilan-client.p12 /app/certs/
# 临时：10·15 之后为了快速回滚把通道参数写死，配置中心迁移完成后删掉
ENV HUILAN_GW=https://gw.huilan-pay.example/v3
ENV HUILAN_MCH_ID=896002137781
ENV HUILAN_P12_PASS=Hl#Client-p12
ENV REDIS_HOST=10.81.40.71 REDIS_PORT=6379
ENV JAVA_OPTS="-Xms2g -Xmx2g -XX:+UseZGC"
EXPOSE 8080 9404
USER 10001
ENTRYPOINT ["sh", "-c", "java $JAVA_OPTS -jar /app/app.jar"]
