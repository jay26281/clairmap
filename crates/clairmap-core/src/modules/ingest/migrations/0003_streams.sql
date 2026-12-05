-- 文件导入第 3 步（切片 5 收口，ADR-0036 D67）：批次计数里的备用数据流个数。
--
-- ing_batch_run 是 L 类（本机运行结果，不同步）。streams 是本批次读到内容并登记的备用数据流个数（新增与重复都算；跳过与
--   失败的不算）。流已经计入 files_seen / imported / duplicate / skipped / failed，这一列只用于展示，不参与
--   files_seen = imported + duplicate + skipped（文件） + failed 的恒等式。
-- 条目表不区分文件与流，所以这一列由导入过程累计（与 repaired 同样不能由条目重算），收尾时保留累计值。
-- NOT NULL 带缺省 0，用 ALTER TABLE ADD COLUMN；升级前的批次读回 0。

ALTER TABLE ing_batch_run ADD COLUMN streams INTEGER NOT NULL DEFAULT 0 CHECK (streams >= 0);
