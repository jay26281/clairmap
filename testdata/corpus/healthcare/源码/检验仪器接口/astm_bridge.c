// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
/*
 * astm_bridge.c —— 生化分析仪（串口 ASTM）到 LIS 的桥接程序
 * 睿检信息 2023-02 为检验科 3 号生化线编写，运行在仪器工作站 LAB-WS-03 上。
 * 流程：串口接收 ASTM E1381 帧 -> 校验和 -> 解析 E1394 结果记录 -> 写 LIS 结果表。
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <windows.h>
#include <sql.h>
#include <sqlext.h>

#define STX 0x02
#define ETX 0x03
#define ETB 0x17
#define EOT 0x04
#define ENQ 0x05
#define ACK 0x06
#define NAK 0x15
#define MAX_FRAME 247

static const char *LIS_CONN = "DRIVER={ODBC Driver 17 for SQL Server};SERVER=10.121.20.31,1433;DATABASE=LISDB;UID=sa;PWD=Lis@2022;";
static const char *INSTRUMENT_ID = "BC-3";

typedef struct {
    char sample_no[24];
    char test_code[16];
    char value[24];
    char unit[12];
    char flag[4];
} result_t;

static int checksum_ok(const unsigned char *frame, int len) {
    int sum = 0, i;
    for (i = 1; i < len - 4; i++) {
        sum += frame[i];
    }
    char expect[3];
    snprintf(expect, sizeof(expect), "%02X", sum & 0xFF);
    return frame[len - 4] == (unsigned char)expect[0] && frame[len - 3] == (unsigned char)expect[1];
}

static int parse_result(const char *record, result_t *out) {
    /* R|1|^^^ALT|43|U/L||N||F||| */
    char tmp[256];
    char *tok;
    int field = 0;
    strncpy(tmp, record, sizeof(tmp) - 1);
    tmp[sizeof(tmp) - 1] = 0;
    for (tok = strtok(tmp, "|"); tok; tok = strtok(NULL, "|"), field++) {
        switch (field) {
        case 2: {
            const char *p = strrchr(tok, '^');
            strncpy(out->test_code, p ? p + 1 : tok, sizeof(out->test_code) - 1);
            break;
        }
        case 3: strncpy(out->value, tok, sizeof(out->value) - 1); break;
        case 4: strncpy(out->unit, tok, sizeof(out->unit) - 1); break;
        case 6: strncpy(out->flag, tok, sizeof(out->flag) - 1); break;
        default: break;
        }
    }
    return out->test_code[0] ? 0 : -1;
}

static int save_result(SQLHDBC dbc, const result_t *r) {
    SQLHSTMT st;
    SQLRETURN rc;
    if (SQLAllocHandle(SQL_HANDLE_STMT, dbc, &st) != SQL_SUCCESS) {
        return -1;
    }
    rc = SQLPrepare(st, (SQLCHAR *)"insert into inst_result(sample_no, test_code, result_value, unit, flag, instrument, recv_time) values(?,?,?,?,?,?,getdate())", SQL_NTS);
    if (rc != SQL_SUCCESS && rc != SQL_SUCCESS_WITH_INFO) {
        SQLFreeHandle(SQL_HANDLE_STMT, st);
        return -2;
    }
    SQLBindParameter(st, 1, SQL_PARAM_INPUT, SQL_C_CHAR, SQL_VARCHAR, 24, 0, (SQLPOINTER)r->sample_no, 0, NULL);
    SQLBindParameter(st, 2, SQL_PARAM_INPUT, SQL_C_CHAR, SQL_VARCHAR, 16, 0, (SQLPOINTER)r->test_code, 0, NULL);
    SQLBindParameter(st, 3, SQL_PARAM_INPUT, SQL_C_CHAR, SQL_VARCHAR, 24, 0, (SQLPOINTER)r->value, 0, NULL);
    SQLBindParameter(st, 4, SQL_PARAM_INPUT, SQL_C_CHAR, SQL_VARCHAR, 12, 0, (SQLPOINTER)r->unit, 0, NULL);
    SQLBindParameter(st, 5, SQL_PARAM_INPUT, SQL_C_CHAR, SQL_VARCHAR, 4, 0, (SQLPOINTER)r->flag, 0, NULL);
    SQLBindParameter(st, 6, SQL_PARAM_INPUT, SQL_C_CHAR, SQL_VARCHAR, 8, 0, (SQLPOINTER)INSTRUMENT_ID, 0, NULL);
    rc = SQLExecute(st);
    SQLFreeHandle(SQL_HANDLE_STMT, st);
    return (rc == SQL_SUCCESS || rc == SQL_SUCCESS_WITH_INFO) ? 0 : -3;
}

static HANDLE open_port(const char *name) {
    HANDLE h = CreateFileA(name, GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, 0, NULL);
    DCB dcb = {0};
    if (h == INVALID_HANDLE_VALUE) {
        return h;
    }
    dcb.DCBlength = sizeof(dcb);
    GetCommState(h, &dcb);
    dcb.BaudRate = CBR_9600;
    dcb.ByteSize = 8;
    dcb.Parity = NOPARITY;
    dcb.StopBits = ONESTOPBIT;
    SetCommState(h, &dcb);
    return h;
}

int main(int argc, char **argv) {
    SQLHENV env;
    SQLHDBC dbc;
    HANDLE port = open_port(argc > 1 ? argv[1] : "COM3");
    unsigned char buf[MAX_FRAME + 16];
    DWORD n;
    char sample[24] = "";
    if (port == INVALID_HANDLE_VALUE) {
        fprintf(stderr, "串口打开失败\n");
        return 2;
    }
    SQLAllocHandle(SQL_HANDLE_ENV, SQL_NULL_HANDLE, &env);
    SQLSetEnvAttr(env, SQL_ATTR_ODBC_VERSION, (SQLPOINTER)SQL_OV_ODBC3, 0);
    SQLAllocHandle(SQL_HANDLE_DBC, env, &dbc);
    if (!SQL_SUCCEEDED(SQLDriverConnectA(dbc, NULL, (SQLCHAR *)LIS_CONN, SQL_NTS, NULL, 0, NULL, SQL_DRIVER_NOPROMPT))) {
        fprintf(stderr, "LIS 数据库连接失败\n");
        return 3;
    }
    for (;;) {
        unsigned char c;
        if (!ReadFile(port, &c, 1, &n, NULL) || n == 0) {
            continue;
        }
        if (c == ENQ) {
            c = ACK;
            WriteFile(port, &c, 1, &n, NULL);
            continue;
        }
        if (c == STX) {
            int len = 0;
            buf[len++] = c;
            while (len < (int)sizeof(buf) && ReadFile(port, &buf[len], 1, &n, NULL) && n == 1) {
                if (buf[len++] == 0x0a) break;
            }
            c = checksum_ok(buf, len) ? ACK : NAK;
            WriteFile(port, &c, 1, &n, NULL);
        }
    }
    return 0;
}
