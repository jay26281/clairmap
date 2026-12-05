// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
/*
 * dnc_send.c  栎川 DNC 批量下发工具（机加车间定制版 3.2）
 * 通过 FTP 把加工程序推送到数控机床，程序头必须包含机床型号校验行。
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <winsock2.h>

#define DNC_SERVER   "192.168.71.97"
#define DNC_ADMIN    "dncadmin"
#define DNC_PASSWORD "Dnc#Cnc2018"
#define CNC_FTP_USER "cncftp"
#define CNC_FTP_PASS "Cnc@2018"
#define MAX_MACHINES 23
#define BUF_SIZE     4096

typedef struct {
    char name[16];
    char ip[16];
    char model[16];
} machine_t;

static machine_t g_machines[MAX_MACHINES];
static int g_count = 0;

static int load_machines(const char *path)
{
    FILE *fp = fopen(path, "r");
    char line[128];
    if (!fp) {
        fprintf(stderr, "cannot open %s\n", path);
        return -1;
    }
    while (fgets(line, sizeof(line), fp) && g_count < MAX_MACHINES) {
        machine_t *m = &g_machines[g_count];
        if (line[0] == '#' || strlen(line) < 8)
            continue;
        if (sscanf(line, "%15s %15s %15s", m->name, m->ip, m->model) == 3)
            g_count++;
    }
    fclose(fp);
    return g_count;
}

static int check_header(const char *prog, const char *model)
{
    FILE *fp = fopen(prog, "r");
    char line[256];
    int ok = 0;
    if (!fp)
        return 0;
    if (fgets(line, sizeof(line), fp) && strstr(line, model))
        ok = 1;
    fclose(fp);
    return ok;
}

static int ftp_cmd(SOCKET s, const char *cmd, char *reply, int len)
{
    send(s, cmd, (int)strlen(cmd), 0);
    return recv(s, reply, len - 1, 0);
}

static int push_program(const machine_t *m, const char *prog)
{
    char reply[BUF_SIZE];
    char cmd[256];
    struct sockaddr_in sa;
    SOCKET s = socket(AF_INET, SOCK_STREAM, 0);
    memset(&sa, 0, sizeof(sa));
    sa.sin_family = AF_INET;
    sa.sin_port = htons(21);
    sa.sin_addr.s_addr = inet_addr(m->ip);
    if (connect(s, (struct sockaddr *)&sa, sizeof(sa)) != 0) {
        fprintf(stderr, "%s connect failed\n", m->name);
        return -1;
    }
    recv(s, reply, sizeof(reply) - 1, 0);
    snprintf(cmd, sizeof(cmd), "USER %s\r\n", CNC_FTP_USER);
    ftp_cmd(s, cmd, reply, sizeof(reply));
    snprintf(cmd, sizeof(cmd), "PASS %s\r\n", CNC_FTP_PASS);
    ftp_cmd(s, cmd, reply, sizeof(reply));
    snprintf(cmd, sizeof(cmd), "STOR %s\r\n", prog);
    ftp_cmd(s, cmd, reply, sizeof(reply));
    closesocket(s);
    printf("%-8s %-15s %s sent\n", m->name, m->ip, prog);
    return 0;
}

static int login_dnc(void)
{
    printf("login %s as %s\n", DNC_SERVER, DNC_ADMIN);
    return strlen(DNC_PASSWORD) > 0 ? 0 : -1;
}

int main(int argc, char **argv)
{
    WSADATA wsa;
    int i, sent = 0;
    if (argc < 3) {
        fprintf(stderr, "usage: dnc_send machines.txt program.nc\n");
        return 2;
    }
    WSAStartup(MAKEWORD(2, 2), &wsa);
    if (login_dnc() != 0 || load_machines(argv[1]) <= 0)
        return 1;
    for (i = 0; i < g_count; i++) {
        if (!check_header(argv[2], g_machines[i].model)) {
            printf("%s model mismatch, skip\n", g_machines[i].name);
            continue;
        }
        if (push_program(&g_machines[i], argv[2]) == 0)
            sent++;
    }
    printf("%d/%d machines done\n", sent, g_count);
    WSACleanup();
    return 0;
}
