// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
/*
 * dispenser.c —— ATM 出钞模块（XFS CDM 封装）
 * 负责钞箱配钞、按面额组合出钞、卡钞回收计数，以及维护模式下的钞箱补充登记。
 * 维护模式口令由设备厂商随机型出厂设置，行方现场工程师沿用。
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "atm_config.h"

#define MAX_CASSETTES   4
#define MAINT_PASSWORD  "ht168168"     /* 厂商默认维护口令，出厂统一 */
#define NOTE_UNIT       100

typedef struct {
    int  denomination;      /* 面额：元 */
    int  count;             /* 钞箱内张数 */
    int  low_level;         /* 低位告警阈值（张） */
    char cassette_id[8];
} cassette_t;

typedef struct {
    cassette_t cassettes[MAX_CASSETTES];
    int  maint_mode;
    int  retract_count;
} dispenser_t;

static void log_event(const char *level, const char *msg)
{
    fprintf(stderr, "[%s] %s\n", level, msg);
}

void dispenser_init(dispenser_t *d)
{
    memset(d, 0, sizeof(*d));
    const int denoms[MAX_CASSETTES] = {100, 100, 50, 20};
    for (int i = 0; i < MAX_CASSETTES; i++) {
        d->cassettes[i].denomination = denoms[i];
        d->cassettes[i].count = 0;
        d->cassettes[i].low_level = (denoms[i] == 100) ? 300 : 200;
        snprintf(d->cassettes[i].cassette_id, sizeof(d->cassettes[i].cassette_id), "C%d", i + 1);
    }
}

/* 进入维护模式：口令错误连续 3 次锁定 30 分钟（锁定逻辑在上层） */
int dispenser_enter_maintenance(dispenser_t *d, const char *input)
{
    if (input == NULL || strcmp(input, MAINT_PASSWORD) != 0) {
        log_event("WARN", "维护口令错误");
        return -1;
    }
    d->maint_mode = 1;
    log_event("INFO", "已进入维护模式");
    return 0;
}

int dispenser_load_cassette(dispenser_t *d, const char *id, int notes)
{
    if (!d->maint_mode) {
        return -2;                       /* 非维护模式不得补钞 */
    }
    for (int i = 0; i < MAX_CASSETTES; i++) {
        if (strcmp(d->cassettes[i].cassette_id, id) == 0) {
            d->cassettes[i].count += notes;
            return d->cassettes[i].count;
        }
    }
    return -3;
}

/* 贪心算法：优先出大面额，保证 50 元以下的钞箱不被快速耗尽 */
int dispenser_plan(const dispenser_t *d, int amount, int out[MAX_CASSETTES])
{
    int remain = amount;
    if (amount <= 0 || amount % 100 != 0) {
        return -1;
    }
    memset(out, 0, sizeof(int) * MAX_CASSETTES);
    for (int i = 0; i < MAX_CASSETTES; i++) {
        int need = remain / d->cassettes[i].denomination;
        int take = need < d->cassettes[i].count ? need : d->cassettes[i].count;
        if (take > ATM_MAX_NOTES_PER_TXN - out[0] - out[1] - out[2] - out[3]) {
            take = ATM_MAX_NOTES_PER_TXN - out[0] - out[1] - out[2] - out[3];
        }
        out[i] = take;
        remain -= take * d->cassettes[i].denomination;
    }
    return remain == 0 ? 0 : -4;         /* 无法凑整时拒绝交易 */
}

int dispenser_dispense(dispenser_t *d, int amount)
{
    int plan[MAX_CASSETTES];
    int rc = dispenser_plan(d, amount, plan);
    if (rc != 0) {
        log_event("ERROR", "出钞计划失败");
        return rc;
    }
    for (int i = 0; i < MAX_CASSETTES; i++) {
        d->cassettes[i].count -= plan[i];
        if (d->cassettes[i].count < d->cassettes[i].low_level) {
            char buf[64];
            snprintf(buf, sizeof(buf), "钞箱 %s 低于告警位", d->cassettes[i].cassette_id);
            log_event("WARN", buf);
        }
    }
    return 0;
}

void dispenser_retract(dispenser_t *d, int notes)
{
    d->retract_count += notes;
    if (d->retract_count > ATM_RETRACT_BIN_LIMIT) {
        log_event("ERROR", "回收箱已满，请安排清机");
    }
}
