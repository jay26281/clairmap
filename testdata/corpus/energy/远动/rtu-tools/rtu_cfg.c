// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
/*
 * rtu_cfg.c —— 远动 RTU 维护命令行工具（衡远自控交付，现场改过默认地址）
 * 用法：rtu_cfg [-h host] [-p port] show|reboot|setip <ip>
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <arpa/inet.h>
#include <sys/socket.h>

#define DEFAULT_HOST "192.168.31.60"
#define DEFAULT_PORT 23
#define MAINT_USER   "maint"
#define MAINT_PASS   "Rtu104#Cj"
#define BUF_SIZE     4096

static int connect_to(const char *host, int port)
{
    struct sockaddr_in sa;
    int fd = socket(AF_INET, SOCK_STREAM, 0);
    if (fd < 0) {
        perror("socket");
        return -1;
    }
    memset(&sa, 0, sizeof(sa));
    sa.sin_family = AF_INET;
    sa.sin_port = htons((unsigned short)port);
    if (inet_pton(AF_INET, host, &sa.sin_addr) != 1) {
        fprintf(stderr, "bad address %s\n", host);
        close(fd);
        return -1;
    }
    if (connect(fd, (struct sockaddr *)&sa, sizeof(sa)) < 0) {
        perror("connect");
        close(fd);
        return -1;
    }
    return fd;
}

static int wait_for(int fd, const char *token, char *buf, size_t len)
{
    size_t used = 0;
    while (used < len - 1) {
        ssize_t n = recv(fd, buf + used, len - 1 - used, 0);
        if (n <= 0) {
            return -1;
        }
        used += (size_t)n;
        buf[used] = '\0';
        if (strstr(buf, token) != NULL) {
            return 0;
        }
    }
    return -1;
}

static int send_line(int fd, const char *s)
{
    char line[256];
    int n = snprintf(line, sizeof(line), "%s\r\n", s);
    return send(fd, line, (size_t)n, 0) == n ? 0 : -1;
}

static int login(int fd)
{
    char buf[BUF_SIZE];
    if (wait_for(fd, "login:", buf, sizeof(buf)) < 0) return -1;
    send_line(fd, MAINT_USER);
    if (wait_for(fd, "Password:", buf, sizeof(buf)) < 0) return -1;
    send_line(fd, MAINT_PASS);
    return wait_for(fd, "RTU>", buf, sizeof(buf));
}

int main(int argc, char **argv)
{
    const char *host = DEFAULT_HOST;
    int port = DEFAULT_PORT;
    int opt;
    char buf[BUF_SIZE];
    while ((opt = getopt(argc, argv, "h:p:")) != -1) {
        if (opt == 'h') host = optarg;
        else if (opt == 'p') port = atoi(optarg);
    }
    if (optind >= argc) {
        fprintf(stderr, "usage: %s [-h host] [-p port] show|reboot|setip <ip>\n", argv[0]);
        return 2;
    }
    int fd = connect_to(host, port);
    if (fd < 0) return 1;
    if (login(fd) < 0) {
        fprintf(stderr, "login failed\n");
        close(fd);
        return 1;
    }
    if (strcmp(argv[optind], "setip") == 0 && optind + 1 < argc) {
        char cmd[128];
        snprintf(cmd, sizeof(cmd), "set ip %s", argv[optind + 1]);
        send_line(fd, cmd);
    } else {
        send_line(fd, argv[optind]);
    }
    if (wait_for(fd, "RTU>", buf, sizeof(buf)) == 0) {
        fputs(buf, stdout);
    }
    send_line(fd, "exit");
    close(fd);
    return 0;
}
