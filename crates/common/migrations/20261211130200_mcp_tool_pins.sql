-- Each connector tool as the server last saw it: a fingerprint of its name, description, input
-- schema and read-only hint. A tool that appears or changes after a connector's first listing is
-- marked `changed_at` until the operator marks it reviewed; the change is in the security log.
CREATE TABLE mcp_tool_pins (
    server TEXT NOT NULL,
    tool TEXT NOT NULL,
    fingerprint TEXT NOT NULL,
    pinned_at TEXT NOT NULL,
    changed_at TEXT,
    PRIMARY KEY (server, tool)
);
