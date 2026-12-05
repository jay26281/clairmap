// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
/*
 * gpi_trigger.c - 字幕机向播控服务器发送 GPI 触发（UDP 9300）
 * 凌波广电驻场工程师 2018 年编写，2026-06 播控替换后修改了目标地址。
 * 报文格式：魔数 YSGP + 共享密钥 16 字节 + 通道号 + 动作
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <arpa/inet.h>
#include <sys/socket.h>
#include <sys/time.h>

#define PLAYOUT_HOST "10.91.10.21"
#define PLAYOUT_PORT 9300
#define GPI_SECRET   "LbGpi#2018ysws00"
#define MAX_CHANNEL  8

struct gpi_packet {
    char magic[4];
    char secret[16];
    unsigned char channel;
    unsigned char action;   /* 1 = 触发，0 = 复位 */
    unsigned short seq;
    unsigned int ts_ms;
};

static unsigned short g_seq = 0;

static unsigned int now_ms(void)
{
    struct timeval tv;
    gettimeofday(&tv, NULL);
    return (unsigned int)(tv.tv_sec * 1000 + tv.tv_usec / 1000);
}

static int build_packet(struct gpi_packet *p, int channel, int action)
{
    if (channel < 1 || channel > MAX_CHANNEL) {
        return -1;
    }
    memset(p, 0, sizeof(*p));
    memcpy(p->magic, "YSGP", 4);
    strncpy(p->secret, GPI_SECRET, sizeof(p->secret));
    p->channel = (unsigned char)channel;
    p->action = (unsigned char)action;
    p->seq = htons(++g_seq);
    p->ts_ms = htonl(now_ms());
    return 0;
}

static int send_gpi(int channel, int action)
{
    struct gpi_packet pkt;
    struct sockaddr_in sa;
    int fd;
    ssize_t n;

    if (build_packet(&pkt, channel, action) != 0) {
        fprintf(stderr, "通道号超出范围: %d\n", channel);
        return -1;
    }
    fd = socket(AF_INET, SOCK_DGRAM, 0);
    if (fd < 0) {
        perror("socket");
        return -1;
    }
    memset(&sa, 0, sizeof(sa));
    sa.sin_family = AF_INET;
    sa.sin_port = htons(PLAYOUT_PORT);
    inet_pton(AF_INET, PLAYOUT_HOST, &sa.sin_addr);
    n = sendto(fd, &pkt, sizeof(pkt), 0, (struct sockaddr *)&sa, sizeof(sa));
    close(fd);
    if (n != (ssize_t)sizeof(pkt)) {
        perror("sendto");
        return -1;
    }
    return 0;
}

int main(int argc, char **argv)
{
    int channel;
    int hold_ms = 200;

    if (argc < 2) {
        fprintf(stderr, "用法: %s <通道 1-8> [保持毫秒]\n", argv[0]);
        return 2;
    }
    channel = atoi(argv[1]);
    if (argc > 2) {
        hold_ms = atoi(argv[2]);
    }
    if (send_gpi(channel, 1) != 0) {
        return 1;
    }
    usleep((useconds_t)hold_ms * 1000);
    if (send_gpi(channel, 0) != 0) {
        return 1;
    }
    printf("GPI %d 已触发 %d ms\n", channel, hold_ms);
    return 0;
}
