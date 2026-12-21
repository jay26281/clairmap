-- 发现用固定字段计数，原有项目在首次重算时从风险派生数据建计数。
ALTER TABLE rsk_state ADD COLUMN totals_ready INTEGER NOT NULL DEFAULT 0 CHECK (totals_ready IN (0, 1));

CREATE TABLE rsk_finding_totals (
  finding_type TEXT NOT NULL,
  severity INTEGER NOT NULL,
  band TEXT NOT NULL,
  display_state TEXT NOT NULL,
  expiry TEXT NOT NULL,
  total INTEGER NOT NULL CHECK (total >= 0),
  PRIMARY KEY (finding_type, severity, band, display_state, expiry)
) STRICT, WITHOUT ROWID;

CREATE TABLE rsk_project_exclusion_totals (
  reason TEXT PRIMARY KEY,
  total INTEGER NOT NULL CHECK (total >= 0)
) STRICT, WITHOUT ROWID;

UPDATE rsk_state SET totals_ready=1
WHERE key='project' AND NOT EXISTS(SELECT 1 FROM rsk_finding)
  AND NOT EXISTS(SELECT 1 FROM rsk_exclusion_scope WHERE subject_kind='project');

CREATE TRIGGER rsk_finding_totals_insert AFTER INSERT ON rsk_finding
WHEN NEW.id=NEW.canonical_id AND NEW.deleted=0
  AND (SELECT totals_ready FROM rsk_state WHERE key='project')=1
BEGIN
  INSERT INTO rsk_finding_totals(finding_type,severity,band,display_state,expiry,total) VALUES
    (NEW.finding_type, NEW.severity, NEW.band, NEW.display_state, coalesce(NEW.accepted_until,''), 1)
  ON CONFLICT DO UPDATE SET total=total+1;
END;

CREATE TRIGGER rsk_finding_totals_update
AFTER UPDATE OF id,canonical_id,deleted,finding_type,severity,band,display_state,accepted_until ON rsk_finding
WHEN (SELECT totals_ready FROM rsk_state WHERE key='project')=1
  AND (OLD.id IS NOT NEW.id OR OLD.canonical_id IS NOT NEW.canonical_id OR OLD.deleted IS NOT NEW.deleted
    OR OLD.finding_type IS NOT NEW.finding_type OR OLD.severity IS NOT NEW.severity OR OLD.band IS NOT NEW.band
    OR OLD.display_state IS NOT NEW.display_state OR OLD.accepted_until IS NOT NEW.accepted_until)
BEGIN
  UPDATE rsk_finding_totals SET total=total-1
  WHERE OLD.id=OLD.canonical_id AND OLD.deleted=0
    AND (finding_type,severity,band,display_state,expiry)=
      (OLD.finding_type,OLD.severity,OLD.band,OLD.display_state,coalesce(OLD.accepted_until,''));
  DELETE FROM rsk_finding_totals WHERE total=0
    AND (finding_type,severity,band,display_state,expiry)=
      (OLD.finding_type,OLD.severity,OLD.band,OLD.display_state,coalesce(OLD.accepted_until,''));
  INSERT INTO rsk_finding_totals(finding_type,severity,band,display_state,expiry,total)
    SELECT NEW.finding_type,NEW.severity,NEW.band,NEW.display_state,coalesce(NEW.accepted_until,''),1
    WHERE NEW.id=NEW.canonical_id AND NEW.deleted=0
    ON CONFLICT DO UPDATE SET total=total+1;
END;

CREATE TRIGGER rsk_finding_totals_delete AFTER DELETE ON rsk_finding
WHEN OLD.id=OLD.canonical_id AND OLD.deleted=0
  AND (SELECT totals_ready FROM rsk_state WHERE key='project')=1
BEGIN
  UPDATE rsk_finding_totals SET total=total-1
  WHERE (finding_type,severity,band,display_state,expiry)=
      (OLD.finding_type,OLD.severity,OLD.band,OLD.display_state,coalesce(OLD.accepted_until,''));
  DELETE FROM rsk_finding_totals WHERE total=0
    AND (finding_type,severity,band,display_state,expiry)=
      (OLD.finding_type,OLD.severity,OLD.band,OLD.display_state,coalesce(OLD.accepted_until,''));
END;

CREATE TRIGGER rsk_exclusion_totals_insert AFTER INSERT ON rsk_exclusion_scope
WHEN NEW.subject_kind='project' AND NEW.subject_id=''
  AND (SELECT totals_ready FROM rsk_state WHERE key='project')=1
BEGIN
  INSERT INTO rsk_project_exclusion_totals(reason,total) VALUES (NEW.reason,NEW.count)
    ON CONFLICT DO UPDATE SET total=total+excluded.total;
END;

CREATE TRIGGER rsk_exclusion_totals_delete AFTER DELETE ON rsk_exclusion_scope
WHEN OLD.subject_kind='project' AND OLD.subject_id=''
  AND (SELECT totals_ready FROM rsk_state WHERE key='project')=1
BEGIN
  UPDATE rsk_project_exclusion_totals SET total=total-OLD.count WHERE reason=OLD.reason;
  DELETE FROM rsk_project_exclusion_totals WHERE reason=OLD.reason AND total=0;
END;
