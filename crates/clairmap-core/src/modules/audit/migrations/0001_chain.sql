-- 审计链（LOG-001、LOG-002，ADR-0028 第 6 条）。global.db 与每个 project.db 各有一条链、一份本迁移。
-- 全部是 A 类表：只追加，自带等价字段，不带五列元数据，不同步，项目导出包不含它们。

-- 事件：列即事件字段（log.audit-event），不另存规范化文本；校验时由列重建事件再计算哈希（docs/specs/log-events.md 第 4 节）。
-- seq 是整数主键的白名单之一（ADR-0027 第 5 条）。detail 存 JCS 规范化文本，没有 detail 时为 NULL。
CREATE TABLE aud_event (
  seq            INTEGER PRIMARY KEY,
  id             TEXT    NOT NULL UNIQUE,
  schema_version INTEGER NOT NULL,
  time           TEXT    NOT NULL,
  client_id      TEXT    NOT NULL,
  project_id     TEXT,
  via            TEXT    NOT NULL,
  action         TEXT    NOT NULL,
  outcome        TEXT    NOT NULL CHECK (outcome IN ('success', 'failure', 'denied')),
  target         TEXT,
  detail         TEXT,
  prev_hash      TEXT    NOT NULL CHECK (length(prev_hash) = 64),
  hash           TEXT    NOT NULL CHECK (length(hash) = 64)
) STRICT;
CREATE INDEX aud_event_time   ON aud_event(time);
CREATE INDEX aud_event_action ON aud_event(action, seq);
CREATE INDEX aud_event_target ON aud_event(target) WHERE target IS NOT NULL;

-- 链头：由触发器维护，只用来快速读取与交叉校验（校验时发现尾部被截断）。
CREATE TABLE aud_head (
  name                TEXT    PRIMARY KEY CHECK (name = 'main'),
  last_seq            INTEGER NOT NULL,
  last_hash           TEXT    NOT NULL,
  last_checkpoint_seq INTEGER NOT NULL DEFAULT 0
) STRICT, WITHOUT ROWID;
INSERT INTO aud_head (name, last_seq, last_hash, last_checkpoint_seq)
VALUES ('main', 0, '0000000000000000000000000000000000000000000000000000000000000000', 0);

-- 只追加：不允许改、不允许删。
CREATE TRIGGER aud_event_no_update BEFORE UPDATE ON aud_event
BEGIN SELECT RAISE(ABORT, 'aud_event is append-only'); END;
CREATE TRIGGER aud_event_no_delete BEFORE DELETE ON aud_event
BEGIN SELECT RAISE(ABORT, 'aud_event is append-only'); END;

-- 链接约束：序号必须接在链头之后，prev_hash 必须等于链头哈希。
-- 用 IS NOT 比较：链头行缺失时子查询为 NULL，也一样被拒绝。
CREATE TRIGGER aud_event_chain BEFORE INSERT ON aud_event
BEGIN
  SELECT RAISE(ABORT, 'audit chain: seq must be last_seq + 1')
   WHERE NEW.seq IS NOT (SELECT last_seq FROM aud_head WHERE name = 'main') + 1;
  SELECT RAISE(ABORT, 'audit chain: prev_hash must equal last_hash')
   WHERE NEW.prev_hash IS NOT (SELECT last_hash FROM aud_head WHERE name = 'main');
END;
CREATE TRIGGER aud_event_head AFTER INSERT ON aud_event
BEGIN
  UPDATE aud_head
     SET last_seq = NEW.seq,
         last_hash = NEW.hash,
         last_checkpoint_seq = CASE WHEN NEW.action = 'checkpoint' THEN NEW.seq ELSE last_checkpoint_seq END
   WHERE name = 'main';
END;

-- 链头只能被上面的触发器向前推进一格，不能删除、不能改成别的值。
CREATE TRIGGER aud_head_no_delete BEFORE DELETE ON aud_head
BEGIN SELECT RAISE(ABORT, 'aud_head cannot be deleted'); END;
CREATE TRIGGER aud_head_step_only BEFORE UPDATE ON aud_head
BEGIN
  SELECT RAISE(ABORT, 'aud_head can only advance by one event')
   WHERE NEW.name IS NOT OLD.name OR NEW.last_seq IS NOT OLD.last_seq + 1;
END;
