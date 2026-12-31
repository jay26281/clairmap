// 本版读法更新的只读名单，字段与核心契约一致。
export interface ReadingUpdateHint {
  checking: boolean;
  unavailable?: boolean;
  counts?: { documents: number };
}

export type ReadingReason = "markdown_tables" | "legacy_word_tables" | "locked_pdf_state" | "rdp_credential_state";
export type ReadingState = "eligible" | "registered" | "queued" | "password_required" | "held" | "failed"
  | "ocr_disabled" | "ocr_model_missing" | "model_header" | "model_unavailable";

export interface ReadingDocument {
  document_id: string;
  name: string | null;
  reasons: ReadingReason[];
  state: ReadingState;
  failure_reason?: string | null;
  next?: string | null;
  people?: number;
}

export interface ReadingList {
  summary: { documents: number };
  documents: ReadingDocument[];
  registered_guidance?: string;
  next_cursor?: string;
  limit: number;
}
