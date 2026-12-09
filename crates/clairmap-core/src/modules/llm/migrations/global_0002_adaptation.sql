ALTER TABLE llm_config ADD COLUMN thinking TEXT CHECK (thinking IN ('template', 'think', 'effort', 'omit'));
ALTER TABLE llm_config ADD COLUMN concurrency INTEGER CHECK (concurrency IN (1, 2, 4));
ALTER TABLE llm_config ADD COLUMN prefix_cache INTEGER CHECK (prefix_cache IN (0, 1));
ALTER TABLE llm_config ADD COLUMN resource_level TEXT CHECK (resource_level IN ('A', 'B', 'C'));
ALTER TABLE llm_config ADD COLUMN relations_admitted INTEGER CHECK (relations_admitted IN (0, 1));
