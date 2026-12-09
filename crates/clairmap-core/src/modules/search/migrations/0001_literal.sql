CREATE TABLE sch_state (
    key TEXT PRIMARY KEY CHECK (key = 'index'),
    version INTEGER NOT NULL,
    epoch TEXT NOT NULL,
    phase TEXT NOT NULL CHECK (phase IN ('unbuilt', 'building', 'ready')),
    cursor TEXT NOT NULL DEFAULT ''
) STRICT;
INSERT INTO sch_state (key, version, epoch, phase) VALUES ('index', 1, 'initial', 'unbuilt');

CREATE TABLE sch_doc_state (
    epoch TEXT NOT NULL,
    document_id TEXT NOT NULL,
    channel TEXT NOT NULL CHECK (channel IN ('metadata', 'note', 'ir')),
    revision TEXT NOT NULL,
    task_id TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('pending', 'published', 'failed')),
    build_id TEXT,
    progress TEXT,
    PRIMARY KEY (epoch, document_id, channel)
) STRICT;
CREATE INDEX sch_doc_state_status ON sch_doc_state (epoch, status, document_id, channel);
CREATE INDEX sch_doc_state_task ON sch_doc_state (task_id);

CREATE TABLE sch_retired (build_id TEXT PRIMARY KEY) STRICT;

CREATE TABLE sch_block_map (
    rid INTEGER PRIMARY KEY,
    epoch TEXT NOT NULL,
    document_id TEXT NOT NULL,
    channel TEXT NOT NULL,
    build_id TEXT NOT NULL,
    field TEXT NOT NULL,
    source_id TEXT NOT NULL,
    source_version TEXT NOT NULL,
    ordinal INTEGER NOT NULL,
    start_byte INTEGER NOT NULL,
    end_byte INTEGER NOT NULL,
    note_window TEXT,
    UNIQUE (build_id, field, source_id, source_version, ordinal, start_byte)
) STRICT;
CREATE INDEX sch_block_map_target ON sch_block_map (epoch, document_id, channel, build_id);

CREATE VIRTUAL TABLE sch_fts USING fts5(literal, tokenize = 'unicode61', detail = full,
    content = '', contentless_delete = 1);
