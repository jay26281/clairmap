CREATE INDEX job_task_queued_kind ON job_task(kind, priority DESC, created_hlc, task_id)
WHERE state = 'queued';

CREATE TABLE job_queue_count (
    kind TEXT PRIMARY KEY,
    queued INTEGER NOT NULL CHECK (queued >= 0)
) STRICT;

INSERT INTO job_queue_count (kind, queued)
SELECT kind, count(*) FROM job_task WHERE state = 'queued' GROUP BY kind;

CREATE TRIGGER job_queue_count_insert AFTER INSERT ON job_task
WHEN NEW.state = 'queued'
BEGIN
    INSERT INTO job_queue_count (kind, queued) VALUES (NEW.kind, 1)
    ON CONFLICT(kind) DO UPDATE SET queued = queued + 1;
END;

CREATE TRIGGER job_queue_count_delete AFTER DELETE ON job_task
WHEN OLD.state = 'queued'
BEGIN
    UPDATE job_queue_count SET queued = queued - 1 WHERE kind = OLD.kind;
END;

CREATE TRIGGER job_queue_count_update AFTER UPDATE OF state, kind ON job_task
WHEN OLD.state IS NOT NEW.state OR OLD.kind IS NOT NEW.kind
BEGIN
    UPDATE job_queue_count SET queued = queued - 1 WHERE kind = OLD.kind AND OLD.state = 'queued';
    INSERT INTO job_queue_count (kind, queued) SELECT NEW.kind, 1 WHERE NEW.state = 'queued'
    ON CONFLICT(kind) DO UPDATE SET queued = queued + 1;
END;
