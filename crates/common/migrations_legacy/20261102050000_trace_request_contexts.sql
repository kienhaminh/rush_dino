-- Model request text is bounded/redacted and follows its owning span's retention.
CREATE TABLE trace_request_contexts (
    span_id TEXT PRIMARY KEY REFERENCES trace_spans(span_id) ON DELETE CASCADE,
    content_json TEXT NOT NULL CHECK(json_valid(content_json))
);
