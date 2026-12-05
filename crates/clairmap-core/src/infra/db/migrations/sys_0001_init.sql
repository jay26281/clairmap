-- 基础设施表（sys 模块，ADR-0027 第 8、9 条）。global.db 与每个 project.db 各有一份，各自一条版本线。
-- 全部是 I 类表：本机状态，不参与同步，不随项目导出，不带五列元数据。

-- 迁移版本表：每个模块一条版本线。已发布的迁移不得修改，校验和用来发现这一点。
CREATE TABLE sys_migration (
  module       TEXT    NOT NULL,
  version      INTEGER NOT NULL CHECK (version >= 1),
  name         TEXT    NOT NULL,
  checksum     TEXT    NOT NULL CHECK (length(checksum) = 64),
  applied_hlc  INTEGER NOT NULL CHECK (applied_hlc >= 0),
  app_version  TEXT    NOT NULL,
  applied_by   TEXT    NOT NULL,
  PRIMARY KEY (module, version)
) STRICT, WITHOUT ROWID;

-- 库级元信息：storage_format、kind、db_id、project_id（仅项目库）、created_by、created_at。
CREATE TABLE sys_meta (
  key   TEXT PRIMARY KEY,
  value TEXT NOT NULL
) STRICT, WITHOUT ROWID;

-- 本库已发出的最大 HLC（打包整数）：写事务开始时并入内存时钟，提交时写回，
-- 使系统时钟回拨、进程重启、多进程写同一个库时仍然单调（ADR-0027 第 3 条）。
CREATE TABLE sys_hlc_state (
  name      TEXT    PRIMARY KEY CHECK (name = 'main'),
  last_hlc  INTEGER NOT NULL CHECK (last_hlc >= 0)
) STRICT, WITHOUT ROWID;
INSERT INTO sys_hlc_state (name, last_hlc) VALUES ('main', 0);

-- 尚未收尾的长操作（ADR-0028 第 3 条）：begin_op 与 begin 事件同一事务插入，finish / abort 与收尾事件同一事务删除。
-- 打开库时仍留在这里、且操作锁已不被任何进程持有的，由启动恢复补记 failure 事件。
CREATE TABLE sys_open_op (
  op_id        TEXT    PRIMARY KEY,
  action       TEXT    NOT NULL,
  via          TEXT    NOT NULL,
  target       TEXT,
  client_id    TEXT    NOT NULL,
  started_hlc  INTEGER NOT NULL CHECK (started_hlc >= 0)
) STRICT, WITHOUT ROWID;
