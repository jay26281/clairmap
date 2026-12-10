-- D122：放宽规则的派生候选，只有判真才另行发布为提及。旧快照打墓碑，保留当时的判断。
CREATE TABLE ext_relaxed_candidate (
  mention_id       TEXT NOT NULL CHECK(length(mention_id) = 36 AND substr(mention_id, 1, 4) = 'men_'),
  document_id      TEXT NOT NULL,
  parse_generation INTEGER NOT NULL CHECK(parse_generation >= 0),
  ruleset_fp       TEXT NOT NULL CHECK(length(ruleset_fp) = 64),
  extract_task     TEXT NOT NULL,
  level            INTEGER NOT NULL CHECK(level IN (1, 2)),
  block_id         TEXT NOT NULL,
  span_start       INTEGER NOT NULL CHECK(span_start >= 0),
  span_end         INTEGER NOT NULL CHECK(span_end > span_start),
  entity_type      TEXT NOT NULL,
  payload          TEXT NOT NULL CHECK(json_valid(payload)),
  judgement        TEXT NOT NULL DEFAULT 'pending' CHECK(judgement IN ('pending', 'true', 'false', 'uncertain')),
  judgement_task   TEXT,
  created_by       TEXT NOT NULL,
  created_hlc      INTEGER NOT NULL,
  updated_by       TEXT,
  updated_hlc      INTEGER,
  deleted          INTEGER NOT NULL DEFAULT 0 CHECK(deleted IN (0, 1)),
  CHECK((judgement = 'pending') = (judgement_task IS NULL)),
  PRIMARY KEY (document_id, extract_task, mention_id)
) STRICT;

CREATE INDEX ext_relaxed_current ON ext_relaxed_candidate (document_id, judgement, mention_id) WHERE deleted = 0;
CREATE INDEX ext_relaxed_false_history ON ext_relaxed_candidate (document_id, extract_task, mention_id) WHERE judgement = 'false';
