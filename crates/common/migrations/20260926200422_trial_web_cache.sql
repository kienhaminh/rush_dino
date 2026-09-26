-- First response to each web request of an input, replayed to every Trial of it.
CREATE TABLE trial_web_cache (
  input_id TEXT NOT NULL REFERENCES experiment_inputs(id),
  tool TEXT NOT NULL,
  request_key TEXT NOT NULL,
  response TEXT NOT NULL,
  created_at TEXT NOT NULL,
  PRIMARY KEY (input_id, tool, request_key)
);
