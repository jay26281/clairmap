-- 审计链加固（ADR-0028 第 6 条，log-events.md 第 4.4 节）。0001 已发布，校验和固定，所以另起一步，不改它。
--
-- 0001 的触发器挡得住 UPDATE 与 DELETE，却挡不住 REPLACE 冲突解决：`INSERT OR REPLACE` 遇到唯一约束冲突时
-- 先删旧行再插新行，旧行不经过 DELETE 触发器（连接没有开 recursive_triggers 时），同 id 的旧事件被静默抹掉，
-- aud_head 也能被 `INSERT OR REPLACE` 重置回创世。下面三处改动在数据层各堵一处，与连接上的 recursive_triggers = ON
-- （open.rs 的打开序列）互为第二层：任何一层单独都挡得住上述写法。

-- 事件 ID 不得重复。BEFORE INSERT 的触发器先于冲突解决执行，所以 `INSERT OR REPLACE` 也在删旧行之前被拒绝。
CREATE TRIGGER aud_event_unique_id BEFORE INSERT ON aud_event
BEGIN
  SELECT RAISE(ABORT, 'audit chain: event id already exists')
   WHERE EXISTS (SELECT 1 FROM aud_event WHERE id = NEW.id);
END;

-- 链头行只在 0001 里建立一次：不能再插入（`INSERT OR REPLACE` 同样先触发 BEFORE INSERT），只能由 aud_event_head 推进。
CREATE TRIGGER aud_head_no_insert BEFORE INSERT ON aud_head
BEGIN SELECT RAISE(ABORT, 'aud_head already exists'); END;

-- 链头只能向前推进一格，并且新值必须与刚追加的那条事件一致：last_hash 等于该事件的 hash，
-- last_checkpoint_seq 在该事件是检查点时等于它的序号、否则不变。0001 的版本只检查了 last_seq。
DROP TRIGGER aud_head_step_only;
CREATE TRIGGER aud_head_step_only BEFORE UPDATE ON aud_head
BEGIN
  SELECT RAISE(ABORT, 'aud_head can only advance by one event')
   WHERE NEW.name IS NOT OLD.name
      OR NEW.last_seq IS NOT OLD.last_seq + 1
      OR NEW.last_hash IS NOT (SELECT hash FROM aud_event WHERE seq = NEW.last_seq)
      OR NEW.last_checkpoint_seq IS NOT (
           SELECT CASE WHEN action = 'checkpoint' THEN seq ELSE OLD.last_checkpoint_seq END
             FROM aud_event WHERE seq = NEW.last_seq);
END;
