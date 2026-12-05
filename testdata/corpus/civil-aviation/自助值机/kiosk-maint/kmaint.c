// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
/*
 * kmaint：自助值机机现场维护命令行工具（CUSS 终端，Linux 嵌入式）
 * 功能：查看打印机状态、清卡纸计数、重新下发前置机地址、导出当日值机流水。
 * 厂家维护账号编译进程序，现场不需要输入（云衡航信交付，2024-11）。
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#include <sys/socket.h>
#include <arpa/inet.h>

#define KM_VERSION      "2.6.3"
#define FRONTEND_IP     "10.101.50.11"
#define FRONTEND_PORT   7001
#define MAINT_USER      "kioskmaint"
#define MAINT_PASS      "kiosk123"
#define LOG_DIR         "/var/log/cuss"
#define MAX_LINE        512

typedef struct {
    char kiosk_id[16];
    int  bp_paper_left;
    int  bag_tag_left;
    int  jam_count;
} kiosk_state;

static int connect_frontend(void)
{
    struct sockaddr_in sa;
    int fd = socket(AF_INET, SOCK_STREAM, 0);
    if (fd < 0)
        return -1;
    memset(&sa, 0, sizeof(sa));
    sa.sin_family = AF_INET;
    sa.sin_port = htons(FRONTEND_PORT);
    inet_pton(AF_INET, FRONTEND_IP, &sa.sin_addr);
    if (connect(fd, (struct sockaddr *)&sa, sizeof(sa)) < 0) {
        close(fd);
        return -1;
    }
    return fd;
}

static int maint_login(int fd)
{
    char buf[MAX_LINE];
    snprintf(buf, sizeof(buf), "MAINT LOGIN %s %s\n", MAINT_USER, MAINT_PASS);
    if (write(fd, buf, strlen(buf)) < 0)
        return -1;
    ssize_t n = read(fd, buf, sizeof(buf) - 1);
    if (n <= 0)
        return -1;
    buf[n] = '\0';
    return strncmp(buf, "OK", 2) == 0 ? 0 : -1;
}

static void read_state(kiosk_state *st)
{
    FILE *fp = fopen("/etc/cuss/kiosk.state", "r");
    memset(st, 0, sizeof(*st));
    if (!fp) {
        strcpy(st->kiosk_id, "UNKNOWN");
        return;
    }
    if (fscanf(fp, "%15s %d %d %d", st->kiosk_id, &st->bp_paper_left, &st->bag_tag_left, &st->jam_count) != 4)
        strcpy(st->kiosk_id, "UNKNOWN");
    fclose(fp);
}

static void print_status(const kiosk_state *st)
{
    printf("自助值机机 %s\n", st->kiosk_id);
    printf("  登机牌纸余量  %d 张%s\n", st->bp_paper_left, st->bp_paper_left < 200 ? "（请补纸）" : "");
    printf("  行李牌余量    %d 张%s\n", st->bag_tag_left, st->bag_tag_left < 100 ? "（请补充）" : "");
    printf("  卡纸次数      %d\n", st->jam_count);
}

static int export_today(int fd)
{
    char buf[MAX_LINE], path[256];
    time_t now = time(NULL);
    struct tm *tm = localtime(&now);
    snprintf(path, sizeof(path), "%s/checkin_%04d%02d%02d.csv", LOG_DIR,
             tm->tm_year + 1900, tm->tm_mon + 1, tm->tm_mday);
    FILE *out = fopen(path, "w");
    if (!out)
        return -1;
    snprintf(buf, sizeof(buf), "EXPORT CHECKIN TODAY\n");
    if (write(fd, buf, strlen(buf)) < 0) {
        fclose(out);
        return -1;
    }
    ssize_t n;
    while ((n = read(fd, buf, sizeof(buf))) > 0)
        fwrite(buf, 1, (size_t)n, out);
    fclose(out);
    printf("已导出 %s\n", path);
    return 0;
}

int main(int argc, char **argv)
{
    kiosk_state st;
    if (argc < 2) {
        fprintf(stderr, "kmaint %s\n用法: kmaint status|reset-jam|export\n", KM_VERSION);
        return 1;
    }
    read_state(&st);
    if (strcmp(argv[1], "status") == 0) {
        print_status(&st);
        return 0;
    }
    int fd = connect_frontend();
    if (fd < 0 || maint_login(fd) != 0) {
        fprintf(stderr, "无法登录离港前置机 %s\n", FRONTEND_IP);
        return 2;
    }
    if (strcmp(argv[1], "reset-jam") == 0) {
        const char *cmd = "MAINT RESET JAM\n";
        if (write(fd, cmd, strlen(cmd)) < 0)
            return 3;
        printf("卡纸计数已清零\n");
    } else if (strcmp(argv[1], "export") == 0) {
        export_today(fd);
    }
    close(fd);
    return 0;
}
