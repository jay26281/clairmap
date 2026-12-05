-- 文件导入第 2 步（切片 5，ADR-0036 D61 第 2 点、D67 第 1 点）：出处指向容器。
--
-- parent_document_id：成员出处（method = member，容器内展开出来的子文件）是所在容器的文档，备用数据流出处（method = stream）
--   是宿主文件的文档；这两种出处必填，其余出处（file、folder、note）为空。文本引用 ing_document.document_id，不建外键
--   （ARC-005；同步时按文档 ID 合并，引用是否存在由应用层与 check 保证）。
-- relation：成员出处与容器的关系（archive_member、attachment、embedded_object、embedded_image；stream 出处恒为 stream）。
-- 两列都可空：切片 5 之前的出处没有它们。枚举型文本列不加 CHECK（新增取值不改表）。
-- 可空列用 ALTER TABLE ADD COLUMN（不需要 NOT NULL 与表级约束，不必重建表）；升级在迁移的同一个写事务里完成。
--
-- 成员出处的 ID 是确定的：prv_ + hex(HMAC(项目 ID 密钥, "member" 0x00 容器文档 ID 0x00 关系 0x00 名称无损字节 0x00 同名序号))[0..32]
-- （D61 第 3 点），重新展开同一个容器不会生出重复的出处；批次 ID 是所在那次消费运行懒建的 expand 批次。
-- 索引用于“所在位置”的回溯（按文档找最早一条成员出处）与 doc list --parent / 容器的已展开数（按容器找子文档）。

ALTER TABLE ing_provenance ADD COLUMN parent_document_id TEXT;
ALTER TABLE ing_provenance ADD COLUMN relation TEXT;

CREATE INDEX ing_provenance_parent ON ing_provenance(parent_document_id, document_id);
