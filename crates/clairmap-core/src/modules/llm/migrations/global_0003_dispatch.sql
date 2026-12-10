-- ADR-0050 D167：跨进程共享的模型启动间隔与退避（L 类，global.db）。
-- 以 Unix 毫秒保存两个截止时间；异常时钟与内存中的许可由调度器处理。
CREATE TABLE llm_dispatch (
  config_id          TEXT    PRIMARY KEY,
  next_start_ms      INTEGER NOT NULL CHECK (next_start_ms >= 0),
  backoff_until_ms   INTEGER NOT NULL CHECK (backoff_until_ms >= 0)
) STRICT, WITHOUT ROWID;
