-- Connector actions no longer stop to ask the operator (2026-12-18), so "Always allow" grants for
-- them (kind 'connector', added by 20270102000000) have nothing left to replace. Remove them so
-- Settings › Sandbox does not list grants it can no longer read or revoke. The CHECK keeps
-- 'connector' as an allowed kind: published migrations stay as they are.
DELETE FROM sandbox_grants WHERE kind = 'connector';
