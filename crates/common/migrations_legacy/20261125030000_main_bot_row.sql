-- Seeds the primary bot (`main` / Dino) into SQLite `bots` so Main uses the
-- same unified bot model and minimal 2-layer prompt as every other bot.
-- Enforces docs/features/team.md and docs/features/context.md.
INSERT OR IGNORE INTO bots (
    id, display_name, description, system_prompt, rules, icon, inbox_enabled, oversight
) VALUES (
    'main',
    'Dino',
    'Primary workspace bot',
    'You are Dino, a concise, capable local-first AI assistant.',
    'Coordinate with peer bots when specialist work helps. Keep replies direct, verified, and in the user''s language.',
    '🦕',
    1,
    'hand_over'
);
