-- These rows outlive bots so historical traces retain their original owner.
CREATE TABLE bot_service_identities (
    account_id TEXT NOT NULL,
    service_key TEXT NOT NULL,
    service_identity_id TEXT NOT NULL UNIQUE DEFAULT (
        lower(hex(randomblob(4)) || '-' || hex(randomblob(2)) || '-4' ||
        substr(hex(randomblob(2)), 2) || '-' || substr('89ab', 1 + abs(random() % 4), 1) ||
        substr(hex(randomblob(2)), 2) || '-' || hex(randomblob(6)))
    ),
    PRIMARY KEY (account_id, service_key),
    UNIQUE (account_id, service_key, service_identity_id)
);

-- Traces are flushed asynchronously, so they cannot be referenced here.
CREATE TABLE trace_bot_services (
    trace_id TEXT NOT NULL,
    account_id TEXT NOT NULL,
    service_key TEXT NOT NULL,
    service_identity_id TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    PRIMARY KEY (trace_id, service_identity_id),
    FOREIGN KEY (account_id, service_key, service_identity_id)
        REFERENCES bot_service_identities(account_id, service_key, service_identity_id)
);
CREATE INDEX idx_trace_bot_services_identity ON trace_bot_services(service_identity_id, trace_id);
CREATE INDEX idx_trace_bot_services_service ON trace_bot_services(service_key, trace_id);
CREATE INDEX idx_trace_bot_services_created ON trace_bot_services(created_at);
