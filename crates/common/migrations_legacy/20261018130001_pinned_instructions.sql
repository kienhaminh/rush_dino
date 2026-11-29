-- Pinned instructions and the claim attribute registry (ADR 0035).
--
-- A claim attribute names what a claim is about ("code indentation"); aliases map other
-- wordings ("tabs or spaces") to it, so one claim has one key whatever it was called.
CREATE TABLE claim_attributes (
  name TEXT PRIMARY KEY,
  description TEXT NOT NULL,
  created_at TEXT NOT NULL
);

CREATE TABLE claim_attribute_aliases (
  alias TEXT PRIMARY KEY,
  attribute TEXT NOT NULL REFERENCES claim_attributes(name) ON UPDATE CASCADE ON DELETE CASCADE
);

INSERT INTO claim_attributes (name, description, created_at) VALUES
  ('response language', 'Which human language replies and messages are written in', '2026-10-18T13:00:00+00:00'),
  ('response length', 'How long or detailed replies are', '2026-10-18T13:00:00+00:00'),
  ('response tone', 'The tone or voice of replies', '2026-10-18T13:00:00+00:00'),
  ('response formatting', 'How replies are laid out: lists, headings, tables, code blocks', '2026-10-18T13:00:00+00:00'),
  ('commit message language', 'Which human language commit messages are written in', '2026-10-18T13:00:00+00:00'),
  ('commit message style', 'The format or convention of commit messages', '2026-10-18T13:00:00+00:00'),
  ('branch naming', 'How git branches are named', '2026-10-18T13:00:00+00:00'),
  ('code indentation', 'Whether code is indented with tabs or spaces, and how wide', '2026-10-18T13:00:00+00:00'),
  ('naming convention', 'How identifiers such as variables, functions and files are named', '2026-10-18T13:00:00+00:00'),
  ('code comments', 'Whether and how code is commented', '2026-10-18T13:00:00+00:00'),
  ('test framework', 'Which framework or runner tests use', '2026-10-18T13:00:00+00:00'),
  ('package manager', 'Which tool installs and manages dependencies', '2026-10-18T13:00:00+00:00'),
  ('date format', 'How dates and times are written', '2026-10-18T13:00:00+00:00');

INSERT INTO claim_attribute_aliases (alias, attribute) VALUES
  ('reply language', 'response language'),
  ('answer language', 'response language'),
  ('language of replies', 'response language'),
  ('verbosity', 'response length'),
  ('reply length', 'response length'),
  ('answer length', 'response length'),
  ('tone', 'response tone'),
  ('writing tone', 'response tone'),
  ('reply formatting', 'response formatting'),
  ('markdown style', 'response formatting'),
  ('commit language', 'commit message language'),
  ('commit format', 'commit message style'),
  ('commit convention', 'commit message style'),
  ('branch names', 'branch naming'),
  ('indentation', 'code indentation'),
  ('indent style', 'code indentation'),
  ('tabs or spaces', 'code indentation'),
  ('identifier naming', 'naming convention'),
  ('comment style', 'code comments'),
  ('testing framework', 'test framework'),
  ('test runner', 'test framework'),
  ('dependency manager', 'package manager'),
  ('date style', 'date format');

-- An explicit user instruction, kept verbatim. `project_id` is its scope: NULL is global; like
-- Observations it has no foreign key. Its claim key is (subject, attribute, scope): a newer pin
-- on the same key sets `superseded_by` on the older. Removing a pin sets `removed_at`.
CREATE TABLE pinned_instructions (
  id TEXT PRIMARY KEY,
  project_id TEXT,
  text TEXT NOT NULL,
  subject TEXT NOT NULL DEFAULT 'user',
  attribute TEXT NOT NULL REFERENCES claim_attributes(name) ON UPDATE CASCADE,
  source_message_id TEXT UNIQUE,
  conversation_id TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  superseded_by TEXT REFERENCES pinned_instructions(id) DEFERRABLE INITIALLY DEFERRED,
  removed_at TEXT
);

CREATE UNIQUE INDEX idx_pinned_instructions_active_key
  ON pinned_instructions(COALESCE(project_id, ''), subject, attribute)
  WHERE superseded_by IS NULL AND removed_at IS NULL;
