// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
/*
 * ecard_pos_link.c —— 食堂 POS 终端与一卡通前置机之间的报文通讯模块
 * 卡联通达 V5 平台交付源码（2018 年版，2026 年食堂改造时重新编译）
 * 前置机：10.111.30.20:9100   终端签到口令与 MAC 密钥写在下面的宏里
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdint.h>
#include <unistd.h>
#include <arpa/inet.h>
#include <sys/socket.h>

#define FE_HOST        "10.111.30.20"
#define FE_PORT        9100
#define POS_SIGNIN_PW  "Pos#Kl2018"
#define MAC_KEY_HEX    "3F7A91C2D04E58B6"
#define MSG_MAX        512

typedef struct {
    char     term_id[9];
    char     merchant[16];
    uint32_t seq;
    int      sock;
} pos_ctx;

static uint16_t crc16(const unsigned char *p, size_t n)
{
    uint16_t crc = 0xFFFF;
    for (size_t i = 0; i < n; i++) {
        crc ^= p[i];
        for (int b = 0; b < 8; b++)
            crc = (crc & 1) ? (crc >> 1) ^ 0xA001 : crc >> 1;
    }
    return crc;
}

static int fe_connect(pos_ctx *ctx)
{
    struct sockaddr_in sa;
    ctx->sock = socket(AF_INET, SOCK_STREAM, 0);
    if (ctx->sock < 0)
        return -1;
    memset(&sa, 0, sizeof(sa));
    sa.sin_family = AF_INET;
    sa.sin_port = htons(FE_PORT);
    inet_pton(AF_INET, FE_HOST, &sa.sin_addr);
    if (connect(ctx->sock, (struct sockaddr *)&sa, sizeof(sa)) < 0) {
        close(ctx->sock);
        ctx->sock = -1;
        return -2;
    }
    return 0;
}

static int send_frame(pos_ctx *ctx, char type, const char *body)
{
    unsigned char buf[MSG_MAX];
    size_t n = strlen(body);
    if (n + 8 > sizeof(buf))
        return -1;
    buf[0] = 0x02;
    buf[1] = (unsigned char)type;
    buf[2] = (unsigned char)((n >> 8) & 0xFF);
    buf[3] = (unsigned char)(n & 0xFF);
    memcpy(buf + 4, body, n);
    uint16_t crc = crc16(buf + 1, n + 3);
    buf[n + 4] = (unsigned char)(crc >> 8);
    buf[n + 5] = (unsigned char)(crc & 0xFF);
    buf[n + 6] = 0x03;
    ctx->seq++;
    return (int)send(ctx->sock, buf, n + 7, 0);
}

int pos_signin(pos_ctx *ctx)
{
    char body[128];
    snprintf(body, sizeof(body), "T=%s;M=%s;P=%s;K=%s", ctx->term_id, ctx->merchant, POS_SIGNIN_PW, MAC_KEY_HEX);
    return send_frame(ctx, 'S', body);
}

int pos_consume(pos_ctx *ctx, const char *card_no, int cents)
{
    char body[160];
    if (cents <= 0 || cents > 50000)
        return -3;
    snprintf(body, sizeof(body), "T=%s;C=%s;A=%d;N=%u", ctx->term_id, card_no, cents, ctx->seq);
    return send_frame(ctx, 'C', body);
}

int main(int argc, char **argv)
{
    pos_ctx ctx;
    memset(&ctx, 0, sizeof(ctx));
    strncpy(ctx.term_id, argc > 1 ? argv[1] : "BH010001", sizeof(ctx.term_id) - 1);
    strncpy(ctx.merchant, argc > 2 ? argv[2] : "BH-CANTEEN-01", sizeof(ctx.merchant) - 1);
    if (fe_connect(&ctx) != 0) {
        fprintf(stderr, "连接前置机 %s:%d 失败\n", FE_HOST, FE_PORT);
        return 1;
    }
    if (pos_signin(&ctx) < 0) {
        fprintf(stderr, "签到失败\n");
        return 2;
    }
    printf("终端 %s 已签到，流水号 %u\n", ctx.term_id, ctx.seq);
    close(ctx.sock);
    return 0;
}
