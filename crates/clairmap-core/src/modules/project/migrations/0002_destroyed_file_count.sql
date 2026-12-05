-- 销毁记录增加文件个数（LOG-008：对象与文件计数）。
-- object_count 是 objects/ 下的加密对象个数，file_count 是项目目录内全部文件的个数（含 project.key、project.db 与辅助文件）。
-- 第一版迁移建的表没有这一列：旧记录（只可能来自开发中的数据）取 0。
ALTER TABLE prj_destroyed ADD COLUMN file_count INTEGER NOT NULL DEFAULT 0;
