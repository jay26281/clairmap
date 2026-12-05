-- 任务队列第 2 步（切片 3）：任务状态机的新列与尝试记录（docs/specs/sandbox.md 第 12.2、13 节）。
--
-- 1. job_task 重建为带新列的表。用重建而不是 ALTER TABLE ADD COLUMN：root_task_id 要 NOT NULL（每个任务都有根，
--    根任务指向自己），op_id 与 state 要有表级约束，SQLite 的 ADD COLUMN 都做不到。重建在迁移的同一个写事务里完成，
--    表名、索引名与原来相同；已有的行原样复制，root_task_id 回填为自身 task_id，depth 与两个整棵树累计为 0。
--    第 1 版没有消费者，不会有 running 的行；万一有，按“启动恢复”的规则回到 queued（规范第 12.7 节），以满足新约束。
-- 2. 新表 job_attempt：每次尝试一行（LOG-005、SBX-004 的处理记录）。L 类：本机运行记录，不进审计链，不同步，
--    不随项目导出，不含任何文档内容、名称或路径；来自 worker 的值只有枚举与有界整数，不收自由文本。
--
-- 约定（同第 1 步）：主键是文本 ID（UUIDv7），不用自增整数；时间用 HLC；枚举型文本列不加 CHECK（新增取值不改表），
-- 由 infra::jobs 写入契约里的枚举文本（clairmap_contracts::worker 的 AttemptResult、Reason、Missing、WorkerKind 等）。

CREATE TABLE job_task_v2 (
  task_id          TEXT    PRIMARY KEY,
  kind             TEXT    NOT NULL,
  subject_id       TEXT    NOT NULL,
  generation       INTEGER NOT NULL DEFAULT 0 CHECK (generation >= 0),
  state            TEXT    NOT NULL DEFAULT 'queued',
  priority         INTEGER NOT NULL DEFAULT 0,
  attempts         INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
  error_class      TEXT,
  created_hlc      INTEGER NOT NULL CHECK (created_hlc > 0),
  updated_hlc      INTEGER NOT NULL CHECK (updated_hlc > 0),
  -- 认领它的消费运行的操作 ID（sys_open_op 的 op_id）；只在 running 时有值，离开 running 时清空（规范第 12.4 节）。
  op_id            TEXT,
  -- 根任务的 task_id；根任务指向自己。子文件派生的任务指向整棵树的根（切片 5 起）。由应用层保证指向存在的行。
  root_task_id     TEXT    NOT NULL,
  -- 容器层数：根任务 0，每展开一层加 1（规范第 10 节：层数为 8 的任务不得回传子文件）。
  depth            INTEGER NOT NULL DEFAULT 0 CHECK (depth >= 0),
  -- 只在根任务行上使用：整棵树已发布的子文件个数与明文字节数（规范第 10 节；提交时带条件地增加）。
  tree_children    INTEGER NOT NULL DEFAULT 0 CHECK (tree_children >= 0),
  tree_child_bytes INTEGER NOT NULL DEFAULT 0 CHECK (tree_child_bytes >= 0),
  CHECK ((state = 'running') = (op_id IS NOT NULL))
) STRICT, WITHOUT ROWID;

INSERT INTO job_task_v2 (task_id, kind, subject_id, generation, state, priority, attempts, error_class,
                         created_hlc, updated_hlc, op_id, root_task_id, depth, tree_children, tree_child_bytes)
SELECT task_id, kind, subject_id, generation,
       CASE state WHEN 'running' THEN 'queued' ELSE state END,
       priority, attempts, error_class, created_hlc, updated_hlc,
       NULL, task_id, 0, 0, 0
FROM job_task;

DROP TABLE job_task;
ALTER TABLE job_task_v2 RENAME TO job_task;

CREATE UNIQUE INDEX job_task_subject ON job_task(kind, subject_id, generation);
CREATE INDEX job_task_queue ON job_task(state, priority, created_hlc);
CREATE INDEX job_task_op ON job_task(op_id);
CREATE INDEX job_task_root ON job_task(root_task_id);

CREATE TABLE job_attempt (
  -- 尝试 ID（UUIDv7）。
  attempt_id       TEXT    PRIMARY KEY,
  -- 所属任务（同模块 L 类表之间的外键）；任务删除时尝试记录一并删除。
  task_id          TEXT    NOT NULL REFERENCES job_task(task_id) ON DELETE CASCADE,
  -- 消费运行的操作 ID。
  op_id            TEXT    NOT NULL,
  -- 该任务的第几次尝试，从 1 起，含 interrupted 与 redirected。
  ordinal          INTEGER NOT NULL CHECK (ordinal >= 1),
  -- 起止 HLC；未结束时 ended_hlc 为空。
  started_hlc      INTEGER NOT NULL CHECK (started_hlc > 0),
  ended_hlc        INTEGER CHECK (ended_hlc IS NULL OR ended_hlc >= started_hlc),
  -- 墙钟耗时（毫秒，核心测量）；未结束或测不到（启动恢复补记）时为空。
  duration_ms      INTEGER CHECK (duration_ms IS NULL OR duration_ms >= 0),
  -- done、failed、unsupported、blocked、interrupted、redirected（AttemptResult）；未结束为空。
  result           TEXT,
  -- 失败原因（Reason，规范第 12.5 节）；interrupted 时为 interrupted；成功、unsupported、blocked、redirected 为空。
  reason           TEXT,
  -- 实际等级 L0–L3（核心判定）；还没有 worker 时为空。
  sandbox_level    TEXT,
  -- 缺失项代号的 JSON 数组（Missing 的序列化，有序）；没有缺失为 '[]'，还没有 worker 时为空。
  missing          TEXT,
  -- worker 种类标识与随包版本（核心的启动参数与登记）；还没有 worker 时为空。
  worker_kind      TEXT,
  worker_version   TEXT,
  -- 解析器标识与版本（核心的解析器登记）；成功时才有。
  parser_id        TEXT,
  parser_version   TEXT,
  -- 峰值内存（字节，核心测量）；取不到为空。
  peak_memory      INTEGER CHECK (peak_memory IS NULL OR peak_memory >= 0),
  -- 交出的明文字节数、按解密块计的取数字节、计入 max_output 的字节（核心计数）。
  bytes_read       INTEGER NOT NULL DEFAULT 0 CHECK (bytes_read >= 0),
  read_charged     INTEGER NOT NULL DEFAULT 0 CHECK (read_charged >= 0),
  output_bytes     INTEGER NOT NULL DEFAULT 0 CHECK (output_bytes >= 0),
  -- 子文件个数与明文字节（核心计数）。
  children         INTEGER NOT NULL DEFAULT 0 CHECK (children >= 0),
  child_bytes      INTEGER NOT NULL DEFAULT 0 CHECK (child_bytes >= 0),
  -- 内容层截断：0 或 1（核心按 done 判定）。
  truncated        INTEGER NOT NULL DEFAULT 0 CHECK (truncated IN (0, 1)),
  -- 略去的块数与子文件数（done.stats，有界整数）。
  omitted_blocks   INTEGER NOT NULL DEFAULT 0 CHECK (omitted_blocks >= 0),
  omitted_children INTEGER NOT NULL DEFAULT 0 CHECK (omitted_children >= 0),
  -- 告警分类计数的 JSON 对象，键固定（done.warnings：truncated、nul_removed、external_refs、hidden_content）；没有 done 时为空。
  warnings         TEXT,
  -- 标准错误的字节数（核心计数；内容不保存）。
  stderr_bytes     INTEGER NOT NULL DEFAULT 0 CHECK (stderr_bytes >= 0),
  -- worker 怎样结束：exited（自己退出）、signaled（被信号终止，Unix）、killed（核心强杀）；还没有 worker 或未结束时为空。
  exit_kind        TEXT,
  -- exited 时是退出码（Windows 为 32 位值按位转成的有符号数），signaled 时是信号号，killed 时是强杀后观察到的退出码或信号号（可空）。
  exit_code        INTEGER,
  CHECK ((ended_hlc IS NULL) = (result IS NULL)),
  CHECK (exit_code IS NULL OR exit_kind IS NOT NULL)
) STRICT, WITHOUT ROWID;

CREATE UNIQUE INDEX job_attempt_task_ordinal ON job_attempt(task_id, ordinal);
CREATE INDEX job_attempt_op ON job_attempt(op_id);
