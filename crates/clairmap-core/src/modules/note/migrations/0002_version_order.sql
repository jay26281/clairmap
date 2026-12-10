-- D162：按同一键寻找当前版和继续历史页，不新增当前指针、不读原文。
CREATE INDEX nte_note_version_order ON nte_note_version(note_id, deleted, created_hlc, created_by, version_id);
