-- Automatic, code-labelled checks of the judge route. A deferred check is not a failure.
CREATE TABLE dream_calibration_checks (
    id INTEGER PRIMARY KEY,
    route_key TEXT NOT NULL,
    checked_at TEXT NOT NULL,
    status TEXT NOT NULL CHECK(status IN ('passed', 'failed', 'deferred')),
    details TEXT NOT NULL
);
CREATE INDEX dream_calibration_route_time ON dream_calibration_checks(route_key, id DESC);
