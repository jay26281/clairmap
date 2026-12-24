-- 文件导入第 5 步（D201）：用户指定的读取方式。只加可空列与一个部分索引，不扫描、不回填旧行。
--
-- ing_document.read_as：只存 table（.txt 与无扩展名的资料按制表符分隔的表格读）或 NULL（没有指定，按最早出处的扩展名读）。
--   随文档走（S 类），改动时一并写 updated_by、updated_hlc；内容身份不变。注销资料时在同一事务里清空。
-- ing_item.read_as_outcome：本批条目对显式读法的处置：registered（已登记，由关联的任务按它读）、unchanged（读法没有变化）、
--   conflict（资料正在解析，选择未记下）。没有给参数、或条目不适用时为 NULL。枚举型文本列不加 CHECK（新增取值不改表）。
-- ing_item.read_as_task_id：登记时关联的解析任务（job_task.task_id，文本引用，不建外键，ARC-005）；复用排队或暂缓的任务时
--   是原任务的 ID；其余处置为 NULL。
--
-- 索引：同一批里同一份资料只登记一次，按（批次、文档）找首个适用条目的处置。

ALTER TABLE ing_document ADD COLUMN read_as TEXT;
ALTER TABLE ing_item ADD COLUMN read_as_outcome TEXT;
ALTER TABLE ing_item ADD COLUMN read_as_task_id TEXT;

CREATE INDEX ing_item_read_as ON ing_item(batch_id, document_id) WHERE read_as_outcome IS NOT NULL;
