CREATE TABLE nav_doc (
  document_id TEXT PRIMARY KEY,
  created_hlc INTEGER NOT NULL,
  size INTEGER NOT NULL,
  kind TEXT NOT NULL,
  format TEXT NOT NULL,
  ext TEXT NOT NULL,
  name TEXT NOT NULL,
  first_source TEXT NOT NULL,
  status TEXT NOT NULL,
  category TEXT NOT NULL,
  sensitivity TEXT NOT NULL
) STRICT, WITHOUT ROWID;
CREATE INDEX nav_doc_created ON nav_doc(created_hlc,document_id);
CREATE INDEX nav_doc_format ON nav_doc(format);
CREATE INDEX nav_doc_status ON nav_doc(status);
CREATE INDEX nav_doc_category ON nav_doc(category);
CREATE INDEX nav_doc_sensitivity ON nav_doc(sensitivity);

CREATE TABLE nav_term (
  document_id TEXT NOT NULL,
  facet TEXT NOT NULL,
  value TEXT NOT NULL,
  direct INTEGER NOT NULL CHECK (direct IN (0,1)),
  PRIMARY KEY(document_id,facet,value)
) STRICT, WITHOUT ROWID;
CREATE INDEX nav_term_value ON nav_term(facet,value,document_id,direct);

CREATE TABLE nav_dir (
  id TEXT PRIMARY KEY,
  parent TEXT NOT NULL,
  label TEXT NOT NULL,
  root TEXT
) STRICT, WITHOUT ROWID;
CREATE INDEX nav_dir_parent ON nav_dir(parent,label,id);

CREATE TABLE nav_scan (
  scan_key TEXT PRIMARY KEY,
  cursor TEXT NOT NULL,
  complete INTEGER NOT NULL CHECK (complete IN (0,1))
) STRICT, WITHOUT ROWID;
INSERT INTO nav_scan(scan_key,cursor,complete) VALUES ('project','',0);

-- 无筛选时直接读每个分面的计数。资料和分面事实同事务增减。
CREATE TABLE nav_facet_count (
  facet TEXT NOT NULL,
  value TEXT NOT NULL,
  n INTEGER NOT NULL CHECK (n >= 0),
  PRIMARY KEY(facet,value)
) STRICT, WITHOUT ROWID;

CREATE TRIGGER nav_doc_count_insert AFTER INSERT ON nav_doc BEGIN
  INSERT INTO nav_facet_count(facet,value,n) VALUES
      ('format',NEW.format,1), ('status',NEW.status,1),
      ('category',NEW.category,1), ('sensitivity',NEW.sensitivity,1)
    ON CONFLICT(facet,value) DO UPDATE SET n=n+1;
END;

CREATE TRIGGER nav_doc_count_update
AFTER UPDATE OF format,status,category,sensitivity ON nav_doc
WHEN OLD.format<>NEW.format OR OLD.status<>NEW.status
  OR OLD.category<>NEW.category OR OLD.sensitivity<>NEW.sensitivity
BEGIN
  UPDATE nav_facet_count SET n=n-1 WHERE (facet,value) IN (
    SELECT 'format',OLD.format WHERE OLD.format<>NEW.format
    UNION ALL SELECT 'status',OLD.status WHERE OLD.status<>NEW.status
    UNION ALL SELECT 'category',OLD.category WHERE OLD.category<>NEW.category
    UNION ALL SELECT 'sensitivity',OLD.sensitivity WHERE OLD.sensitivity<>NEW.sensitivity
  );
  DELETE FROM nav_facet_count WHERE n=0 AND (facet,value) IN (
    VALUES ('format',OLD.format), ('status',OLD.status),
      ('category',OLD.category), ('sensitivity',OLD.sensitivity)
  );
  INSERT INTO nav_facet_count(facet,value,n)
    SELECT 'format',NEW.format,1 WHERE OLD.format<>NEW.format
    UNION ALL SELECT 'status',NEW.status,1 WHERE OLD.status<>NEW.status
    UNION ALL SELECT 'category',NEW.category,1 WHERE OLD.category<>NEW.category
    UNION ALL SELECT 'sensitivity',NEW.sensitivity,1 WHERE OLD.sensitivity<>NEW.sensitivity
    ON CONFLICT(facet,value) DO UPDATE SET n=n+1;
END;

CREATE TRIGGER nav_doc_count_delete AFTER DELETE ON nav_doc BEGIN
  UPDATE nav_facet_count SET n=n-1 WHERE (facet,value) IN (
    VALUES ('format',OLD.format), ('status',OLD.status),
      ('category',OLD.category), ('sensitivity',OLD.sensitivity)
  );
  DELETE FROM nav_facet_count WHERE n=0 AND (facet,value) IN (
    VALUES ('format',OLD.format), ('status',OLD.status),
      ('category',OLD.category), ('sensitivity',OLD.sensitivity)
  );
END;

CREATE TRIGGER nav_term_count_insert AFTER INSERT ON nav_term BEGIN
  INSERT INTO nav_facet_count(facet,value,n) VALUES (NEW.facet,NEW.value,1)
    ON CONFLICT(facet,value) DO UPDATE SET n=n+1;
END;

CREATE TRIGGER nav_term_count_delete AFTER DELETE ON nav_term BEGIN
  UPDATE nav_facet_count SET n=n-1 WHERE facet=OLD.facet AND value=OLD.value;
  DELETE FROM nav_facet_count WHERE n=0 AND facet=OLD.facet AND value=OLD.value;
END;
