-- 项目抽取状态只读取生效提及的类型和三个保留标记。
CREATE INDEX ext_mention_status_counts
    ON ext_mention (entity_type, example, partial, unbound) WHERE deleted = 0;
