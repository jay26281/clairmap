-- 读法号不进入块 ID。旧结果不回填。
ALTER TABLE prs_result ADD COLUMN reading_revision INTEGER;
-- 生效旧代保存待领取的确认，新代保存因换代失效的登记标识。回执可在提交后重新读取。
ALTER TABLE prs_result ADD COLUMN changed_consent TEXT;
ALTER TABLE prs_result ADD COLUMN changed_registrations TEXT;
CREATE INDEX prs_changed_registrations ON prs_result(task_id) WHERE changed_registrations IS NOT NULL;
CREATE INDEX prs_current_reading_revision ON prs_result(parser_id, reading_revision)
  WHERE state = 'current';
CREATE INDEX prs_changed_consent ON prs_result(document_id) WHERE changed_consent IS NOT NULL;
