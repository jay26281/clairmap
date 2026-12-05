-- 项目注册表（prj 模块，global.db，ADR-0027 第 10 条）：本机上的项目身份与状态。
-- 项目名称等属性以这里为准，project.db 不存项目属性。
-- 表类别：prj_registry、prj_alias、prj_tag、prj_destroyed 是 R 类（本机注册，带五列元数据，销毁时物理删除）；
-- prj_context 是 L 类（本机状态），可以有指向本模块的外键。

CREATE TABLE prj_registry (
  id                   TEXT    PRIMARY KEY,
  state                TEXT    NOT NULL CHECK (state IN ('creating','active','archived','deleting')),
  is_default           INTEGER NOT NULL DEFAULT 0 CHECK (is_default IN (0, 1)),
  company_full_name    TEXT,
  company_short_name   TEXT,
  company_english_name TEXT,
  uscc                 TEXT    CHECK (uscc IS NULL OR length(uscc) = 18),
  project_name         TEXT,
  project_type         TEXT,
  period_start         TEXT,
  period_end           TEXT,
  authorization_ref    TEXT,
  remark               TEXT,
  company_full_norm    TEXT,
  project_name_norm    TEXT,
  norm_version         INTEGER NOT NULL DEFAULT 1,
  created_by  TEXT    NOT NULL,
  created_hlc INTEGER NOT NULL CHECK (created_hlc > 0),
  updated_by  TEXT,
  updated_hlc INTEGER,
  deleted     INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1)),
  CHECK ((updated_by IS NULL) = (updated_hlc IS NULL)),
  CHECK (is_default = 1 OR (company_full_name IS NOT NULL AND company_short_name IS NOT NULL
                            AND project_name IS NOT NULL AND company_full_norm IS NOT NULL
                            AND project_name_norm IS NOT NULL))
) STRICT;
CREATE UNIQUE INDEX prj_registry_identity
    ON prj_registry(company_full_norm, project_name_norm)
 WHERE is_default = 0 AND state <> 'deleting';
CREATE UNIQUE INDEX prj_registry_one_default
    ON prj_registry(is_default)
 WHERE is_default = 1 AND state <> 'deleting';
CREATE INDEX prj_registry_uscc ON prj_registry(uscc) WHERE uscc IS NOT NULL;

CREATE TABLE prj_alias (
  project_id TEXT NOT NULL,
  alias_norm TEXT NOT NULL,
  alias      TEXT NOT NULL,
  kind       TEXT NOT NULL DEFAULT 'alias',
  created_by  TEXT    NOT NULL,
  created_hlc INTEGER NOT NULL CHECK (created_hlc > 0),
  updated_by  TEXT,
  updated_hlc INTEGER,
  deleted     INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1)),
  CHECK ((updated_by IS NULL) = (updated_hlc IS NULL)),
  PRIMARY KEY (project_id, alias_norm)
) STRICT, WITHOUT ROWID;

CREATE TABLE prj_tag (
  project_id TEXT NOT NULL,
  tag        TEXT NOT NULL,
  created_by  TEXT    NOT NULL,
  created_hlc INTEGER NOT NULL CHECK (created_hlc > 0),
  updated_by  TEXT,
  updated_hlc INTEGER,
  deleted     INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1)),
  CHECK ((updated_by IS NULL) = (updated_hlc IS NULL)),
  PRIMARY KEY (project_id, tag)
) STRICT, WITHOUT ROWID;

-- 当前项目上下文（PRJ-004）：本机状态，项目被删除时随注册表行级联清除。
CREATE TABLE prj_context (
  name       TEXT PRIMARY KEY CHECK (name = 'current'),
  project_id TEXT NOT NULL REFERENCES prj_registry(id) ON DELETE CASCADE,
  updated_at TEXT NOT NULL
) STRICT, WITHOUT ROWID;

-- 销毁记录（LOG-008、PRJ-009）：不含公司名称与项目名称。
CREATE TABLE prj_destroyed (
  project_id      TEXT    PRIMARY KEY,
  destroyed_at    TEXT    NOT NULL,
  object_count    INTEGER NOT NULL DEFAULT 0,
  byte_count      INTEGER NOT NULL DEFAULT 0,
  manifest_digest TEXT,
  name_digest     TEXT,
  proof           TEXT,
  created_by  TEXT    NOT NULL,
  created_hlc INTEGER NOT NULL CHECK (created_hlc > 0),
  updated_by  TEXT,
  updated_hlc INTEGER,
  deleted     INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1)),
  CHECK ((updated_by IS NULL) = (updated_hlc IS NULL))
) STRICT, WITHOUT ROWID;
