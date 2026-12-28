-- Freeze routing before consulting a live input responder again on retry.
CREATE TABLE direct_chat_receipts (
    owner TEXT NOT NULL,
    request_id TEXT NOT NULL,
    digest TEXT NOT NULL,
    disposition TEXT NOT NULL CHECK (disposition IN ('ordinary','prepared','delivered','expired')),
    question_id TEXT,
    generation TEXT UNIQUE,
    response_json TEXT CHECK (response_json IS NULL OR json_valid(response_json)),
    PRIMARY KEY (owner,request_id),
    CHECK ((disposition='delivered') = (response_json IS NOT NULL))
);
