ALTER TABLE llm_job ADD COLUMN work_value INTEGER NOT NULL DEFAULT 0;
ALTER TABLE llm_job ADD COLUMN relation_eval INTEGER NOT NULL DEFAULT 0 CHECK (relation_eval IN (0, 1));
ALTER TABLE llm_job ADD COLUMN bulk_scope INTEGER NOT NULL DEFAULT 0 CHECK (bulk_scope IN (0, 1));
ALTER TABLE llm_job ADD COLUMN compact_eval INTEGER NOT NULL DEFAULT 0 CHECK (compact_eval IN (0, 1));
DROP INDEX llm_job_pick;
CREATE INDEX llm_job_pick ON llm_job(state, priority DESC, work_value DESC, created_hlc, run_id);
