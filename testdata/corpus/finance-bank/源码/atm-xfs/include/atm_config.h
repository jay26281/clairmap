// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
/*
 * atm_config.h —— ATM 客户端编译期配置
 * 由恒通自助现场工程师维护，行方运行管理部 ATM 管理组审核。修改任何限额须同步更新《ATM 参数基线》。
 */
#ifndef LCB_ATM_CONFIG_H
#define LCB_ATM_CONFIG_H

/* ---------- 交易限额（单位：元） ---------- */
#define ATM_SINGLE_WITHDRAW_LIMIT     5000        /* 单笔取款上限 */
#define ATM_DAILY_WITHDRAW_LIMIT      20000       /* 单卡日累计取款上限 */
#define ATM_DEPOSIT_SINGLE_LIMIT      50000       /* 单笔存款上限（存取一体机） */
#define ATM_TRANSFER_DAILY_LIMIT      50000       /* ATM 转账日累计 */
#define ATM_MAX_NOTES_PER_TXN         40          /* 单笔最多出钞张数 */
#define ATM_RETRACT_BIN_LIMIT         100         /* 回收箱容量（张） */

/* ---------- 卡与密码 ---------- */
#define ATM_PIN_MAX_RETRY             3           /* 密码连续错误上限，超过吞卡 */
#define ATM_PIN_MIN_LEN               6
#define ATM_CARD_RETAIN_SECONDS       30          /* 取卡超时后回收时间 */
#define ATM_SESSION_TIMEOUT_SECONDS   60

/* ---------- 前置系统 ---------- */
#define ATM_FRONT_HOST                "10.12.31.11"
#define ATM_FRONT_PORT                9080
#define ATM_FRONT_PATH                "/atmp/trans"
#define ATM_HEARTBEAT_INTERVAL        20          /* 秒 */
#define ATM_TRANS_TIMEOUT_MS          12000

/* ---------- 电子日志上传（FTP） ---------- */
#define ATM_EJ_FTP_HOST               "10.12.31.20"
#define ATM_EJ_FTP_PORT               21
#define ATM_EJ_FTP_USER               "ejup"
#define ATM_EJ_FTP_PASS               "EjUp#Atm2026"
#define ATM_EJ_REMOTE_DIR             "/ej/daily/"
#define ATM_EJ_LOCAL_DIR              "D:/EJ/"
#define ATM_EJ_KEEP_DAYS              45
#define ATM_EJ_UPLOAD_HOUR            2           /* 凌晨 2 点开始上传 */

/* ---------- 告警 ---------- */
#define ATM_ALARM_CASH_LOW_PERCENT    15
#define ATM_ALARM_SMS_GATEWAY         "10.12.14.52"
#define ATM_ALARM_SMS_PORT            7000
#define ATM_ALARM_NOTIFY_MAIL         "xieling@lanchuan-bank.example"

/* ---------- 设备外设编号 ---------- */
typedef enum {
    DEV_CARD_READER   = 1,
    DEV_PIN_PAD       = 2,
    DEV_CASH_DISPENSER = 3,
    DEV_RECEIPT_PRINTER = 4,
    DEV_EJ_PRINTER    = 5,
    DEV_DEPOSIT_MODULE = 6
} atm_device_t;

typedef struct {
    int  single_limit;
    int  daily_limit;
    int  max_notes;
    char terminal_id[16];       /* 例如 LCB-ATM1017 */
    char branch_no[8];
} atm_profile_t;

static inline int atm_limit_ok(const atm_profile_t *p, int amount, int used_today)
{
    if (amount <= 0 || amount > p->single_limit) return 0;
    if (used_today + amount > p->daily_limit) return 0;
    return 1;
}

static inline int atm_pin_len_ok(int len)
{
    return len >= ATM_PIN_MIN_LEN && len <= 12;
}

/* 夜间模式（22:00-06:00）限额减半，防止夜间盗刷 */
static inline int atm_night_limit(int normal_limit, int hour)
{
    return (hour >= 22 || hour < 6) ? normal_limit / 2 : normal_limit;
}

#endif /* LCB_ATM_CONFIG_H */
