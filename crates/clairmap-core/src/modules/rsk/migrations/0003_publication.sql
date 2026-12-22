-- 发布事务提供已仲裁的提及 ID；空数组表示该代没有胜者。
ALTER TABLE rsk_doc_profile ADD COLUMN published_winners TEXT;
