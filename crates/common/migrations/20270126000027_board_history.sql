-- Retired Board records are history, never runnable jobs or active grants.
CREATE TABLE board_history (
    source_table TEXT NOT NULL,
    source_row INTEGER NOT NULL,
    record TEXT NOT NULL CHECK(json_valid(record)),
    -- A row number is local to one home. Preserve distinct records when merging
    -- two homes, but make repeated imports of an identical record idempotent.
    PRIMARY KEY (source_table, source_row, record)
) WITHOUT ROWID;
