-- Finds the script that made a call from the call's request ID.
CREATE INDEX idx_command_script_calls_request ON command_script_calls(request_id);
