-- 解析模块第 3 步（切片 7，ADR-0038 D86 第 3–5 点）。
--
-- 新表 prs_ocr_cache：OCR 缓存。L 类（本机状态，不同步，不随项目导出，不带五列元数据）：与 prs_block 一样是本机 worker 的
-- 运行产物，可以由原文件重算。
--
-- 范围限定在同一份文档内（D86 第 3 点）：键是（文档、图片键、OCR 配置标识）。缓存的写入来自处理不可信文件的 worker，
-- 跨文档共享会让一份恶意文档污染别的文档的识别结果；限定在同一份文档内，一份文档最多只能影响它自己。
-- 图片键是“送进 OCR 的像素”（宽、高各 4 字节小端，再接 RGB 字节）的 SHA-256。
--
-- 写入：任务提交时，核心从 IR 里取 ocr = done 且带 ocr_key 的 image 块与它的 text_line 子块写入（与块落库同一事务）。
-- 读出：派发任务时按文档一次读出，命中的项经 ocr-cache 帧交给 worker。缓存只是加速：行解不出时按未命中处理。
-- 文档被删除时一并删除；parse cache clear 清空。
--
-- 约定（同第 1 步）：主键与跨表引用都是文本 ID 或内容哈希，没有自增整数；时间用 HLC。OCR 文本是资料里的文本（不可信），
-- 只存在这个加密的项目库里，不进审计、日志与错误信息。

CREATE TABLE prs_ocr_cache (
  -- 文档 ID（ing_document.document_id，文本引用；不建外键，ARC-005）。
  document_id  TEXT    NOT NULL,
  -- 图片键：送进 OCR 的像素的 SHA-256（32 字节）。
  ocr_key      BLOB    NOT NULL CHECK (length(ocr_key) = 32),
  -- OCR 配置标识（如 ppocrv6s-1）：换模型或参数后旧行不再命中。
  profile      TEXT    NOT NULL,
  -- OCR 行的 JSON 数组（worker.ocr-cache 的 OcrCacheLine：text、confidence、x、y、width、height）；识别出零行为 []。untrusted。
  lines        TEXT    NOT NULL,
  -- 行数（冗余一列，doctor 与清理时不必解 JSON）。
  line_count   INTEGER NOT NULL CHECK (line_count >= 0),
  -- 写入这一行的写事务的 HLC。
  created_hlc  INTEGER NOT NULL CHECK (created_hlc > 0),
  PRIMARY KEY (document_id, ocr_key, profile)
) STRICT, WITHOUT ROWID;
