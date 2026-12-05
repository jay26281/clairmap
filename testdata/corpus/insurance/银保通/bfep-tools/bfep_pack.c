// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
/*
 * bfep_pack.c —— 银保通前置定长报文打包与 MAC 计算（测试工具）
 * 银保部蓝天佑 2026-08 为江州农商银行联调编写，生产前置使用厂商程序。
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#define FEP_HOST      "10.41.30.21"
#define FEP_PORT      9201
#define FEP_USER      "bfep_jzrcb"
#define FEP_PASS      "BankFep@2017"
#define MAC_KEY_HEX   "3F7A1C9E52B0D84617E2A9C05B3D6F18"
#define HEAD_LEN      64
#define BODY_MAX      1024

typedef struct {
    char trade_code[5];
    char bank_code[9];
    char teller[13];
    char serial[21];
    char trade_date[9];
} fep_head_t;

static void fill_field(char *dst, size_t width, const char *src) {
    size_t n = strlen(src);
    if (n > width) {
        n = width;
    }
    memcpy(dst, src, n);
    memset(dst + n, ' ', width - n);
}

static unsigned char hex_nibble(char ch) {
    if (ch >= '0' && ch <= '9') return (unsigned char)(ch - '0');
    if (ch >= 'A' && ch <= 'F') return (unsigned char)(ch - 'A' + 10);
    if (ch >= 'a' && ch <= 'f') return (unsigned char)(ch - 'a' + 10);
    return 0;
}

static void load_key(unsigned char key[16]) {
    for (int i = 0; i < 16; i++) {
        key[i] = (unsigned char)((hex_nibble(MAC_KEY_HEX[2 * i]) << 4) | hex_nibble(MAC_KEY_HEX[2 * i + 1]));
    }
}

/* 简化的 XOR 分组 MAC，仅用于联调比对报文是否被截断 */
static void calc_mac(const unsigned char *msg, size_t len, char out_hex[17]) {
    unsigned char key[16];
    unsigned char block[8] = {0};
    load_key(key);
    for (size_t i = 0; i < len; i++) {
        block[i % 8] ^= msg[i];
        if (i % 8 == 7) {
            for (int k = 0; k < 8; k++) {
                block[k] ^= key[k + (i / 8 % 2) * 8];
            }
        }
    }
    for (int k = 0; k < 8; k++) {
        sprintf(out_hex + 2 * k, "%02X", block[k]);
    }
    out_hex[16] = '\0';
}

static size_t pack(const fep_head_t *h, const char *body, char *out) {
    char head[HEAD_LEN + 1];
    memset(head, ' ', HEAD_LEN);
    fill_field(head, 4, h->trade_code);
    fill_field(head + 4, 8, h->bank_code);
    fill_field(head + 12, 12, h->teller);
    fill_field(head + 24, 20, h->serial);
    fill_field(head + 44, 8, h->trade_date);
    head[HEAD_LEN] = '\0';
    size_t blen = strlen(body);
    if (blen > BODY_MAX) {
        blen = BODY_MAX;
    }
    sprintf(out, "%06zu", (size_t)HEAD_LEN + blen + 16);
    memcpy(out + 6, head, HEAD_LEN);
    memcpy(out + 6 + HEAD_LEN, body, blen);
    char mac[17];
    calc_mac((const unsigned char *)out + 6, HEAD_LEN + blen, mac);
    memcpy(out + 6 + HEAD_LEN + blen, mac, 16);
    return 6 + HEAD_LEN + blen + 16;
}

int main(int argc, char **argv) {
    if (argc < 3) {
        fprintf(stderr, "usage: %s <trade_code> <body_file>\n", argv[0]);
        return 2;
    }
    FILE *fp = fopen(argv[2], "rb");
    if (!fp) {
        perror("open body");
        return 1;
    }
    char body[BODY_MAX + 1];
    size_t n = fread(body, 1, BODY_MAX, fp);
    fclose(fp);
    body[n] = '\0';
    fep_head_t h;
    memset(&h, 0, sizeof h);
    strncpy(h.trade_code, argv[1], 4);
    strncpy(h.bank_code, "JZRCB", 8);
    strncpy(h.teller, "JZRCB-T010", 12);
    snprintf(h.serial, sizeof h.serial, "JZRCB%015ld", (long)time(NULL));
    strftime(h.trade_date, sizeof h.trade_date, "%Y%m%d", localtime(&(time_t){time(NULL)}));
    char out[6 + HEAD_LEN + BODY_MAX + 17];
    size_t len = pack(&h, body, out);
    fwrite(out, 1, len, stdout);
    fprintf(stderr, "packed %zu bytes for %s:%d as %s\n", len, FEP_HOST, FEP_PORT, FEP_USER);
    return 0;
}
