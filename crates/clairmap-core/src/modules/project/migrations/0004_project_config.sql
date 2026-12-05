-- 项目层配置（ARC-013、ADR-0033 第 6 节第 3、4 条）：随项目走的一部分配置键。
-- 只允许 display.mask_secrets 与 import 下的 exclude、allow_extensions、deny_extensions、on_duplicate、skip_hidden、
-- max_file_size_mb；键的范围由程序检查，这里不写死（以后放宽或收紧不必改表）。
-- value 是与 `config set` 相同写法的文本（枚举写可选值本身，其余写 TOML 字面量），读回时按键的类型解释。
-- R 类（本机注册，带五列元数据）：删除只置墓碑（deleted = 1），再设置同一个键时复活；项目被销毁时随注册表物理删除。
-- 项目 ID 是 UUIDv7 文本，不用自增整数做跨表引用（ARC-009）。

CREATE TABLE prj_config (
  project_id TEXT NOT NULL,
  key        TEXT NOT NULL,
  value      TEXT NOT NULL,
  created_by  TEXT    NOT NULL,
  created_hlc INTEGER NOT NULL CHECK (created_hlc > 0),
  updated_by  TEXT,
  updated_hlc INTEGER,
  deleted     INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1)),
  CHECK ((updated_by IS NULL) = (updated_hlc IS NULL)),
  PRIMARY KEY (project_id, key)
) STRICT, WITHOUT ROWID;
