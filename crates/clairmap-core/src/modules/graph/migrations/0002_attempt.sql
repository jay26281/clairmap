-- 图谱失败的最近一次尝试。旧记录没有时间和尝试次数，保留未知的零值。
ALTER TABLE grf_doc_projection ADD COLUMN attempt_hlc INTEGER NOT NULL DEFAULT 0 CHECK (attempt_hlc >= 0);
ALTER TABLE grf_doc_projection ADD COLUMN attempts INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0);
