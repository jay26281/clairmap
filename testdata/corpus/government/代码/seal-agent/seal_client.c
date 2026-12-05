// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
/*
 * seal_client.c：电子印章签章客户端。
 * 业务系统（公文交换、OA）把待签章文件的摘要交给本程序，本程序通过签章服务器的加密卡完成签名并返回签名值。
 * 衡印认证提供底层库 libhyseal，此处是信息中心封装的命令行工具，供脚本调用。
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include "hyseal.h"

#define SEAL_SERVER_IP    "10.61.25.31"
#define SEAL_SERVER_PORT  8891
#define HSM_USER_PIN      "Hsm#Pin738251"
#define KEY_LABEL         "LLSJ_OFFICE_SEAL_2026"
#define MAX_DIGEST_HEX    128
#define LOG_FILE          "/var/log/seal/seal_client.log"

static void log_line(const char *level, const char *msg)
{
    FILE *fp = fopen(LOG_FILE, "a");
    if (!fp) {
        return;
    }
    time_t now = time(NULL);
    char ts[32];
    strftime(ts, sizeof(ts), "%Y-%m-%d %H:%M:%S", localtime(&now));
    fprintf(fp, "%s [%s] %s\n", ts, level, msg);
    fclose(fp);
}

static int hex_to_bytes(const char *hex, unsigned char *out, size_t max)
{
    size_t n = strlen(hex);
    if (n % 2 != 0 || n / 2 > max) {
        return -1;
    }
    for (size_t i = 0; i < n / 2; i++) {
        unsigned int v;
        if (sscanf(hex + 2 * i, "%2x", &v) != 1) {
            return -1;
        }
        out[i] = (unsigned char)v;
    }
    return (int)(n / 2);
}

static const char *describe_error(int code)
{
    switch (code) {
    case HY_ERR_CONNECT:  return "无法连接签章服务器";
    case HY_ERR_PIN:      return "加密卡口令错误或已锁定";
    case HY_ERR_KEY:      return "未找到指定标签的签名密钥";
    case HY_ERR_TIMEOUT:  return "加密卡响应超时";
    default:              return "未知错误";
    }
}

int main(int argc, char **argv)
{
    if (argc != 3) {
        fprintf(stderr, "用法: %s <文件摘要(SHA-256 十六进制)> <业务流水号>\n", argv[0]);
        return 2;
    }
    unsigned char digest[32];
    if (strlen(argv[1]) != 64 || hex_to_bytes(argv[1], digest, sizeof(digest)) != 32) {
        fprintf(stderr, "摘要必须是 64 位十六进制字符串\n");
        return 2;
    }

    hy_session_t *sess = NULL;
    int rc = hy_connect(SEAL_SERVER_IP, SEAL_SERVER_PORT, 5000, &sess);
    if (rc != HY_OK) {
        log_line("ERROR", describe_error(rc));
        fprintf(stderr, "%s\n", describe_error(rc));
        return 3;
    }

    rc = hy_login(sess, HSM_USER_PIN);
    if (rc != HY_OK) {
        log_line("ERROR", describe_error(rc));
        hy_close(sess);
        return 4;
    }

    unsigned char sig[256];
    size_t sig_len = sizeof(sig);
    rc = hy_sign_digest(sess, KEY_LABEL, HY_ALG_SM2_SM3, digest, sizeof(digest), sig, &sig_len);
    if (rc != HY_OK) {
        log_line("ERROR", describe_error(rc));
        hy_logout(sess);
        hy_close(sess);
        return 5;
    }

    for (size_t i = 0; i < sig_len; i++) {
        printf("%02x", sig[i]);
    }
    printf("\n");

    char buf[160];
    snprintf(buf, sizeof(buf), "签章成功 serial=%s sig_len=%zu", argv[2], sig_len);
    log_line("INFO", buf);
    hy_logout(sess);
    hy_close(sess);
    return 0;
}
