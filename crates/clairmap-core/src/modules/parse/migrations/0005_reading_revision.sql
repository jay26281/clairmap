-- 读法号不进入块 ID。旧结果不回填。
ALTER TABLE prs_result ADD COLUMN reading_revision INTEGER;
CREATE INDEX prs_current_reading_revision ON prs_result(parser_id, coalesce(reading_revision,0))
  WHERE state = 'current';
