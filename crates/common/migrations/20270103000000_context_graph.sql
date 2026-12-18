-- Mini Knowledge Graph for bot wake-up reasoning (`crates/context`).
CREATE TABLE kg_nodes (
    id               TEXT PRIMARY KEY,
    kind             TEXT NOT NULL CHECK (kind IN (
                         'task', 'msg', 'gmsg', 'note', 'wait',
                         'review', 'mem', 'obs', 'handoff', 'bot', 'anchor'
                     )),
    layer            TEXT NOT NULL CHECK (layer IN ('operational', 'memory', 'entity')),
    summary          TEXT NOT NULL,
    status           TEXT,
    owner_bot        TEXT,
    scope_kind       TEXT NOT NULL CHECK (scope_kind IN (
                         'global', 'team', 'bot', 'group', 'channel', 'space', 'outside_safe'
                     )),
    scope_id         TEXT NOT NULL DEFAULT '',
    mission_id       TEXT,
    degree           INTEGER NOT NULL DEFAULT 0,
    non_transmissive INTEGER NOT NULL DEFAULT 0 CHECK (non_transmissive IN (0, 1)),
    event_at         TEXT NOT NULL,
    updated_at       TEXT NOT NULL
);

CREATE INDEX kg_nodes_scope ON kg_nodes(scope_kind, scope_id);
CREATE INDEX kg_nodes_kind_status ON kg_nodes(kind, status);
CREATE INDEX kg_nodes_mission ON kg_nodes(mission_id) WHERE mission_id IS NOT NULL;

CREATE TABLE kg_edges (
    src                 TEXT NOT NULL REFERENCES kg_nodes(id) ON DELETE CASCADE,
    dst                 TEXT NOT NULL REFERENCES kg_nodes(id) ON DELETE CASCADE,
    rel                 TEXT NOT NULL,
    edge_class          TEXT NOT NULL CHECK (edge_class IN ('causal', 'structural', 'anchor')),
    weight              REAL NOT NULL,
    provenance          TEXT NOT NULL CHECK (provenance IN ('runtime', 'db_fk', 'extractor', 'dreaming')),
    active              INTEGER NOT NULL DEFAULT 1 CHECK (active IN (0, 1)),
    created_at          TEXT NOT NULL,
    deactivated_at      TEXT,
    deactivation_reason TEXT,
    PRIMARY KEY (src, dst, rel)
);

CREATE INDEX kg_edges_src ON kg_edges(src) WHERE active = 1;
CREATE INDEX kg_edges_dst ON kg_edges(dst) WHERE active = 1;
CREATE INDEX kg_edges_class ON kg_edges(edge_class) WHERE active = 1;

CREATE TABLE kg_map_snapshots (
    event_key      TEXT NOT NULL,
    bot_id         TEXT NOT NULL,
    algo_version   TEXT NOT NULL,
    rendered_text  TEXT NOT NULL,
    manifest_json  TEXT NOT NULL CHECK (json_valid(manifest_json)),
    token_estimate INTEGER NOT NULL,
    build_us       INTEGER NOT NULL,
    created_at     TEXT NOT NULL,
    PRIMARY KEY (event_key, bot_id)
);

CREATE TABLE kg_map_telemetry (
    id             TEXT PRIMARY KEY,
    event_key      TEXT NOT NULL,
    bot_id         TEXT NOT NULL,
    signal_kind    TEXT NOT NULL CHECK (signal_kind IN ('map_hit', 'map_miss', 'inspect', 'expand', 'find')),
    node_id        TEXT,
    was_in_graph   INTEGER CHECK (was_in_graph IN (0, 1)),
    shortest_hops  INTEGER,
    ppr_score      REAL,
    cut_reason     TEXT,
    created_at     TEXT NOT NULL
);

CREATE INDEX kg_map_telemetry_event ON kg_map_telemetry(event_key, bot_id);
CREATE INDEX kg_map_telemetry_signal ON kg_map_telemetry(signal_kind, created_at);
