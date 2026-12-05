-- 任务队列第 3 步（切片 5 修复）：尝试记录加“占用并发槽位的时间”。
--
-- job_attempt 是 L 类（本机运行记录，不同步，不随项目导出）。slot_ms 是这个任务在本次消费运行里占用一个并发槽位的墙钟时间
--   （毫秒，核心测量）：从认领任务起，到这次尝试的结果在写事务里提交（含 IR 落库与子文件发布）为止，即 worker 启动、握手、
--   尝试本身、外部读回与核心提交之和。耗时估算（ADR-0036 D62 第 3 点）的样本优先用它；duration_ms 仍是尝试本身
--   （发出 task 帧到 done），doc show 的处理链照旧显示 duration_ms。
-- 可空，用 ALTER TABLE ADD COLUMN：升级前的行、未结束的尝试与核心没有测到的（启动恢复补记、改派的前一次）为空，
--   估算对这些行退回 duration_ms 加随包的固定开销。

ALTER TABLE job_attempt ADD COLUMN slot_ms INTEGER CHECK (slot_ms IS NULL OR slot_ms >= 0);
