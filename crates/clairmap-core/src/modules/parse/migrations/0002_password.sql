-- 解析模块第 2 步（切片 5，ADR-0036 D63 第 4 点、D66 第 7 点）。
--
-- 1. prs_block 加列 record：定位的记录号（Windows 事件日志的事件记录号，从 1 起；其余块为空）。可空列，用 ALTER TABLE ADD COLUMN
--    （不需要 NOT NULL 与表级约束，不必重建表）。升级在迁移的同一个写事务里完成。
-- 2. 新表 prs_password：项目的口令本（用户为加密的压缩包存的候选口令，每个加密文件的任务带着它们去试）。
--    L 类（本机状态，不同步，不随项目导出，不带五列元数据；D63 第 4 点）：至多 32 条，由应用层限制。
--    口令是用户自己的敏感值：只存在这个加密的项目库里，只经 task 控制帧在内存里交给 worker；不进审计、日志、
--    错误信息、尝试记录与临时文件（红线 1、LOG-004）。本表没有、也不得有指向任务或文档的引用（不用它记录哪个文件用了哪个口令）：
--    成功只累计到口令自己（success_count 与最近一次成功的时间，决定列表顺序）。
--
-- 约定（同第 1 步）：主键是文本 ID（UUIDv7），不用自增整数；时间用 HLC；枚举型文本列不加 CHECK。

ALTER TABLE prs_block ADD COLUMN record INTEGER CHECK (record IS NULL OR record >= 1);

CREATE TABLE prs_password (
  -- 口令条目的 ID（UUIDv7，加入时生成、不变；password remove 可按它删）。
  password_id       TEXT    PRIMARY KEY,
  -- 口令的 UTF-8 字节（1–256 字节，应用层校验）。
  secret            BLOB    NOT NULL CHECK (length(secret) BETWEEN 1 AND 256),
  -- 加入时间。
  created_hlc       INTEGER NOT NULL CHECK (created_hlc > 0),
  -- 最近一次解开文件的时间；没用过为空。
  last_success_hlc  INTEGER,
  -- 用它解开过多少个任务（累计成功的尝试数）。
  success_count     INTEGER NOT NULL DEFAULT 0 CHECK (success_count >= 0)
) STRICT, WITHOUT ROWID;
-- 列表顺序：最近一次成功的在前，没用过的按加入时间在后（索引覆盖排序键）。
CREATE INDEX prs_password_order ON prs_password(last_success_hlc DESC, created_hlc DESC, password_id);
