-- 删除的第一阶段把项目目录的规模与清单摘要一并持久化（LOG-008、PRJ-009）。
-- 第二阶段（删 project.key、删目录）可能被中断：Windows 上文件被杀毒软件、索引服务占用，或进程崩溃、断电。
-- 恢复重做时目录已经残缺（project.key 一定已经不在），再去量只会得到偏小的计数与不符的清单摘要；
-- 所以在 begin 的同一个事务里存下“删除之前”的测量值，恢复时直接取用。
-- 这四列只在状态为 deleting 时有值；销毁完成时整行物理删除，数值只留在销毁记录里。
-- 旧数据（本迁移之前就停在 deleting 的行）没有这些值：恢复时退回到现场测量，并在事件里标明。
ALTER TABLE prj_registry ADD COLUMN delete_object_count INTEGER;
ALTER TABLE prj_registry ADD COLUMN delete_file_count INTEGER;
ALTER TABLE prj_registry ADD COLUMN delete_byte_count INTEGER;
ALTER TABLE prj_registry ADD COLUMN delete_manifest_digest TEXT;
