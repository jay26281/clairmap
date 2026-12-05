-- 任务队列（job 模块，基础设施，ADR-0027 第 8、9 条）。project.db 里与 aud、ing、nte 并列，各自一条版本线。
-- job_task 是 L 类表：本机状态，不参与同步，不随项目导出，所以不带五列元数据；时间用 HLC。
-- 主键是任务 ID（UUIDv7），不用自增整数；跨表引用一律用文本 ID（subject_id 指向文档、笔记等，由应用层保证）。
-- 枚举型文本列（kind、state）不加 CHECK：新增任务种类与状态不需要改表。
-- 同一对象的同一种任务只有一个（唯一 (kind, subject_id, generation)）：重复内容不会重复入队；
-- 以后重解析、重抽取用新的 generation 追加新任务，旧任务的结果保留。

CREATE TABLE job_task (
  task_id      TEXT    PRIMARY KEY,
  kind         TEXT    NOT NULL,
  subject_id   TEXT    NOT NULL,
  generation   INTEGER NOT NULL DEFAULT 0 CHECK (generation >= 0),
  state        TEXT    NOT NULL DEFAULT 'queued',
  priority     INTEGER NOT NULL DEFAULT 0,
  attempts     INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
  error_class  TEXT,
  created_hlc  INTEGER NOT NULL CHECK (created_hlc > 0),
  updated_hlc  INTEGER NOT NULL CHECK (updated_hlc > 0)
) STRICT, WITHOUT ROWID;

CREATE UNIQUE INDEX job_task_subject ON job_task(kind, subject_id, generation);
CREATE INDEX job_task_queue ON job_task(state, priority, created_hlc);
