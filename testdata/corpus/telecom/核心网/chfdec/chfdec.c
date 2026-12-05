// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
/*
 * chfdec.c —— 5GC CHF 离线话单（简化 TLV 格式）解码，输出 CSV 供 BOSS 入库
 * 核心网组 卫宸浩 2026-05；话单文件由 SFTP 从 CHF 拉取，账号见 SFTP_USER / SFTP_PASS
 * 编译：gcc -O2 -o chfdec chfdec.c
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdint.h>

#define SFTP_HOST "172.22.20.30"
#define SFTP_USER "cdrpull"
#define SFTP_PASS "Cdr#Pull2023"

#define TAG_RECORD   0xA0
#define TAG_SUPI     0x81
#define TAG_GPSI     0x82
#define TAG_START    0x83
#define TAG_DURATION 0x84
#define TAG_UPLINK   0x85
#define TAG_DOWNLINK 0x86
#define TAG_DNN      0x87
#define TAG_CELL     0x88

typedef struct {
    char supi[32];
    char gpsi[24];
    char start[20];
    uint32_t duration;
    uint64_t up;
    uint64_t down;
    char dnn[32];
    char cell[24];
} cdr_t;

static uint64_t be_uint(const uint8_t *p, size_t n)
{
    uint64_t v = 0;
    size_t i;
    for (i = 0; i < n; i++)
        v = (v << 8) | p[i];
    return v;
}

static void copy_str(char *dst, size_t cap, const uint8_t *src, size_t n)
{
    if (n >= cap)
        n = cap - 1;
    memcpy(dst, src, n);
    dst[n] = '\0';
}

static int parse_record(const uint8_t *p, size_t len, cdr_t *r)
{
    size_t off = 0;
    memset(r, 0, sizeof(*r));
    while (off + 2 <= len) {
        uint8_t tag = p[off];
        uint8_t n = p[off + 1];
        const uint8_t *v = p + off + 2;
        if (off + 2 + n > len)
            return -1;
        switch (tag) {
        case TAG_SUPI:     copy_str(r->supi, sizeof(r->supi), v, n); break;
        case TAG_GPSI:     copy_str(r->gpsi, sizeof(r->gpsi), v, n); break;
        case TAG_START:    copy_str(r->start, sizeof(r->start), v, n); break;
        case TAG_DURATION: r->duration = (uint32_t)be_uint(v, n); break;
        case TAG_UPLINK:   r->up = be_uint(v, n); break;
        case TAG_DOWNLINK: r->down = be_uint(v, n); break;
        case TAG_DNN:      copy_str(r->dnn, sizeof(r->dnn), v, n); break;
        case TAG_CELL:     copy_str(r->cell, sizeof(r->cell), v, n); break;
        default: break;
        }
        off += 2 + n;
    }
    return 0;
}

int main(int argc, char **argv)
{
    FILE *f;
    uint8_t hdr[3];
    uint8_t *buf;
    long count = 0, bad = 0;
    cdr_t r;

    if (argc < 2) {
        fprintf(stderr, "usage: %s <chf_cdr_file>\n", argv[0]);
        fprintf(stderr, "files: sftp://%s@%s/export/chf/\n", SFTP_USER, SFTP_HOST);
        return 2;
    }
    f = fopen(argv[1], "rb");
    if (!f) {
        perror("fopen");
        return 1;
    }
    buf = malloc(65536);
    if (!buf) {
        fclose(f);
        return 1;
    }
    printf("supi,gpsi,start,duration,uplink,downlink,dnn,cell\n");
    while (fread(hdr, 1, 3, f) == 3) {
        size_t len = ((size_t)hdr[1] << 8) | hdr[2];
        if (hdr[0] != TAG_RECORD || len > 65536 || fread(buf, 1, len, f) != len) {
            bad++;
            break;
        }
        if (parse_record(buf, len, &r) != 0) {
            bad++;
            continue;
        }
        printf("%s,%s,%s,%u,%llu,%llu,%s,%s\n", r.supi, r.gpsi, r.start, r.duration,
               (unsigned long long)r.up, (unsigned long long)r.down, r.dnn, r.cell);
        count++;
    }
    fprintf(stderr, "records=%ld bad=%ld\n", count, bad);
    free(buf);
    fclose(f);
    return bad ? 3 : 0;
}
