UPDATE bots
SET tools = NULL,
    updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
WHERE id != 'main'
  AND (
    LOWER(REPLACE(TRIM(COALESCE(tools, '')), ' ', '')) IN (
      'bash,read',
      'read,bash',
      'read,write,edit,bash,glob,grep'
    )
    OR (
      id IN (
        'build-lead',
        'build-eng-lead',
        'build-engineer',
        'build-architect',
        'build-reviewer',
        'build-qa',
        'research-lead',
        'research-scout',
        'research-experimenter',
        'research-writer',
        'office-lead',
        'office-writer',
        'design-lead',
        'design-ux',
        'design-trends',
        'design-maker'
      )
      AND TRIM(COALESCE(tools, '')) != '__no_tools__'
    )
  );
