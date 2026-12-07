-- The Build, Research, Design and Office Space packages and their workflow skills are gone
-- (20261206150000_folder_spaces.sql). Bots those packages installed still listed the skills, so
-- saving such a bot without resending its skills failed with "skill is unavailable". This drops
-- the retired names from every bot's comma-separated skill list; other skills keep their order.
UPDATE bots
SET skills = NULLIF(
    trim(
        replace(replace(replace(replace(
            ',' || replace(skills, ' ', '') || ',',
            ',build-workflow,', ','),
            ',research-workflow,', ','),
            ',design-workflow,', ','),
            ',office-writer,', ','),
        ','
    ),
    ''
)
WHERE skills LIKE '%build-workflow%'
   OR skills LIKE '%research-workflow%'
   OR skills LIKE '%design-workflow%'
   OR skills LIKE '%office-writer%';
