-- 文件导入第 6 步：重复项里有几份是把注销过的（或只剩历史版本的）资料重新登记了。
--
-- ing_item.restored：只对 status = 'duplicate' 的条目有意义：1 = 这一条让资料重新出现，0 = 资料本来就在；
--   NULL = 不是重复项，或由旧版程序记下、分不出来。
-- ing_batch_run.restored：本批重新登记的份数，是 duplicate 的一部分；NULL = 本批有旧版记下的重复项、分不出来。
--
-- 旧批次能照实补的补上：策略 remind 对已在库里的内容不写出处，只有资料当时查不到才写，所以带出处的重复项就是重新登记的。
-- append 对两种都写出处，分不出来，留 NULL；没有重复项的批次是 0。
-- 没有收尾的批次一律留 NULL：旧版程序可能还在写它，写的条目不带标记。续导收尾时按条目重算。

ALTER TABLE ing_item ADD COLUMN restored INTEGER;
ALTER TABLE ing_batch_run ADD COLUMN restored INTEGER;

UPDATE ing_item SET restored = (provenance_id IS NOT NULL)
WHERE status = 'duplicate'
  AND batch_id IN (SELECT batch_id FROM ing_batch WHERE on_duplicate = 'remind');

UPDATE ing_batch_run SET restored = CASE
  WHEN duplicate = 0 THEN 0
  ELSE (SELECT count(*) FROM ing_item i WHERE i.batch_id = ing_batch_run.batch_id AND i.restored = 1)
END
WHERE state = 'done'
  AND (duplicate = 0
    OR batch_id IN (SELECT batch_id FROM ing_batch WHERE on_duplicate = 'remind'));
