// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
/*
 * bphb.c —— 托管机房报盘机心跳与时钟偏差检查（澜岳网络交付，澄观证券修改）
 * 编译：gcc -O2 -o bphb bphb.c
 * 每台报盘机 crontab 每分钟执行一次，结果写入 /var/log/bphb.log
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#include <arpa/inet.h>
#include <netinet/in.h>
#include <sys/socket.h>
#include <sys/time.h>

#define GW_HOST     "10.51.30.11"
#define GW_PORT     9301
#define GW_USER     "bpadmin"
#define GW_PASS     "Bp!Gw2024cg"
#define NTP_HOST    "10.51.50.5"
#define MAX_SKEW_US 1000
#define TIMEOUT_S   2

static long now_us(void)
{
    struct timeval tv;
    gettimeofday(&tv, NULL);
    return tv.tv_sec * 1000000L + tv.tv_usec;
}

static int connect_gw(void)
{
    int fd = socket(AF_INET, SOCK_STREAM, 0);
    struct sockaddr_in sa;
    struct timeval tv = {TIMEOUT_S, 0};
    if (fd < 0)
        return -1;
    setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof(tv));
    memset(&sa, 0, sizeof(sa));
    sa.sin_family = AF_INET;
    sa.sin_port = htons(GW_PORT);
    inet_pton(AF_INET, GW_HOST, &sa.sin_addr);
    if (connect(fd, (struct sockaddr *)&sa, sizeof(sa)) < 0) {
        close(fd);
        return -1;
    }
    return fd;
}

static int send_frame(int fd, const char *body)
{
    unsigned int n = htonl((unsigned int)strlen(body));
    if (write(fd, &n, 4) != 4)
        return -1;
    return write(fd, body, strlen(body)) == (ssize_t)strlen(body) ? 0 : -1;
}

static int recv_frame(int fd, char *buf, size_t cap)
{
    unsigned int n;
    if (read(fd, &n, 4) != 4)
        return -1;
    n = ntohl(n);
    if (n >= cap)
        return -1;
    if (read(fd, buf, n) != (ssize_t)n)
        return -1;
    buf[n] = '\0';
    return (int)n;
}

int main(int argc, char **argv)
{
    char unit[16] = "0D0217";
    char buf[512];
    long t0, t1, gw_us;
    int fd;

    if (argc > 1)
        strncpy(unit, argv[1], sizeof(unit) - 1);
    fd = connect_gw();
    if (fd < 0) {
        printf("%ld FAIL connect %s:%d\n", (long)time(NULL), GW_HOST, GW_PORT);
        return 2;
    }
    snprintf(buf, sizeof(buf), "LOGIN|%s|%s|BPHB", GW_USER, GW_PASS);
    send_frame(fd, buf);
    if (recv_frame(fd, buf, sizeof(buf)) < 0 || strncmp(buf, "LOGIN_OK", 8) != 0) {
        printf("%ld FAIL login\n", (long)time(NULL));
        close(fd);
        return 3;
    }
    t0 = now_us();
    snprintf(buf, sizeof(buf), "HB|%s", unit);
    send_frame(fd, buf);
    if (recv_frame(fd, buf, sizeof(buf)) < 0) {
        printf("%ld FAIL heartbeat %s\n", (long)time(NULL), unit);
        close(fd);
        return 4;
    }
    t1 = now_us();
    gw_us = atol(strchr(buf, '|') ? strchr(buf, '|') + 1 : "0");
    printf("%ld OK unit=%s rtt=%ldus skew=%ldus\n", (long)time(NULL), unit, t1 - t0, gw_us - (t0 + t1) / 2);
    if (labs(gw_us - (t0 + t1) / 2) > MAX_SKEW_US)
        printf("%ld WARN skew over %dus, check chrony against %s\n", (long)time(NULL), MAX_SKEW_US, NTP_HOST);
    send_frame(fd, "LOGOUT|" GW_USER);
    close(fd);
    return 0;
}
