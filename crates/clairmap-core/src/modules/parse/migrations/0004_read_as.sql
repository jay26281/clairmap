-- 解析模块第 4 步（D201）：成功代次的读法摘要。只加可空列，不扫描旧块，不触发重解析；旧代次三列为空，表示没有记录。
--
-- read_as：派发时用户指定的读法（table）；空为按默认规则派发。实际识别出的格式仍看 detected。
-- read_as_from_generation：这轮相同读法首次生效的代次（同一份文档内比较，不是跨表引用）。切换读法时写本代代次，
--   读法相同时沿用上一个成功代次的值；失败与等口令的尝试不推进它。
-- read_as_table_content：用户指定且确实按 TSV 解析成功时，非空单元格落在哪里：first_column_only（全在第一列）、
--   other_columns（之后的列也有）、empty（一个也没有）。枚举型文本列不加 CHECK（新增取值不改表）。

ALTER TABLE prs_result ADD COLUMN read_as TEXT;
ALTER TABLE prs_result ADD COLUMN read_as_from_generation INTEGER
  CHECK (read_as_from_generation IS NULL OR read_as_from_generation >= 0);
ALTER TABLE prs_result ADD COLUMN read_as_table_content TEXT;
