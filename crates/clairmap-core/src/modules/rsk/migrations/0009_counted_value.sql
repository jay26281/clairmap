-- 汇总类发现实际计入了哪些值、各从什么时候起计入。列出的证据只是样例，不能用来判断新增。
-- 只存编号与固定分类，不存原值。资料注销时打墓碑，同一内容再导入时沿用原来的时刻。
-- created_hlc 是这个编号首次计入资料级汇总的时刻，project_hlc 是首次计入项目级汇总的时刻。
CREATE TABLE rsk_counted_value (
  document_id TEXT NOT NULL,
  category    TEXT NOT NULL,
  entity_id   TEXT NOT NULL,
  -- 几个实体合并后只计一处，同一处的几行写同一个编号。各行仍留自己的时刻，拆开后照旧。
  lead_id     TEXT NOT NULL,
  -- 列为样例时用的提及，只为显示首次出现时间。
  sample_id   TEXT,
  project_hlc INTEGER,
  created_by  TEXT NOT NULL,
  created_hlc INTEGER NOT NULL,
  updated_by  TEXT,
  updated_hlc INTEGER,
  deleted     INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1)),
  PRIMARY KEY (document_id, category, entity_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX rsk_counted_value_project ON rsk_counted_value(project_hlc)
  WHERE deleted=0;
-- 撤下的证据按资料查：换版后头一次计入时，要从项目级发现里只取一份资料的旧证据。
CREATE INDEX rsk_finding_evidence_retired ON rsk_finding_evidence(document_id, finding_id)
  WHERE deleted=1;
-- 证据撤下时，这类内容是不是整个没有。三种值：
--   空：旧版写的行，由本次迁移留下。旧版会把换编号当成新增，新版头一次改写或撤下它所在的发现时认回一次，随后写成 0 或 1。
--   0：新版写的在用证据，或普通撤下的证据。再出现时只认编号与位置。
--   1：新版撤下，且当时资料已注销，或识别关着还没补做。再出现时可按处数认回，内容重新算过即改回 0。
ALTER TABLE rsk_finding_evidence ADD COLUMN absent INTEGER CHECK (absent IN (0, 1));
