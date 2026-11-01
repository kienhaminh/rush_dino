#!/usr/bin/env bash
# Read-only inspection of a RushDino database for sanity runs.
# Opens "${RUSHDINO_HOME:-$HOME/.rushdino}/data.db" with sqlite3 -readonly; never writes.
#
#   scripts/sanity/inspect.sh messages [conversation_id=desktop] [n=10]
#   scripts/sanity/inspect.sh runs [n=10]
#   scripts/sanity/inspect.sh works [n=10]
#   scripts/sanity/inspect.sh folders
#   scripts/sanity/inspect.sh spans [n=20]
#
# Example: RUSHDINO_HOME=/tmp/rushdino-sanity-home scripts/sanity/inspect.sh messages desktop 5
set -euo pipefail

DB="${RUSHDINO_HOME:-$HOME/.rushdino}/data.db"

usage() {
  sed -n '2,11p' "$0" | sed 's/^# \{0,1\}//' >&2
  exit 2
}

count() {
  local n="${1:-$2}"
  [[ "$n" =~ ^[1-9][0-9]*$ ]] || { echo "inspect.sh: count must be a positive integer, got '$n'" >&2; exit 2; }
  printf '%s' "$n"
}

sql_string() {
  local q="'"
  printf "'%s'" "${1//$q/$q$q}"
}

query() {
  [[ -f "$DB" ]] || { echo "inspect.sh: no database at $DB" >&2; exit 1; }
  sqlite3 -readonly -header -column "$DB" "$1"
}

cmd="${1:-}"
[[ $# -gt 0 ]] && shift

case "$cmd" in
  messages)
    conversation="$(sql_string "${1:-desktop}")"
    n="$(count "${2:-}" 10)"
    query "SELECT created_at, role,
             replace(replace(substr(content, 1, 300), char(13), ' '), char(10), ' ') AS content,
             CASE WHEN json_valid(tool_calls) THEN json_extract(tool_calls, '\$[0].name') END AS first_tool
           FROM messages
           WHERE conversation_id = $conversation
           ORDER BY created_at DESC, rowid DESC
           LIMIT $n;"
    ;;
  runs)
    n="$(count "${1:-}" 10)"
    query "SELECT id, kind, state, title, error
           FROM runtime_runs
           ORDER BY created_at DESC
           LIMIT $n;"
    ;;
  works)
    n="$(count "${1:-}" 10)"
    query "SELECT work_id, state, reason, request
           FROM works
           ORDER BY created_at DESC, work_id
           LIMIT $n;"
    ;;
  folders)
    query "SELECT p.name AS project, f.id AS folder_id, f.path
           FROM project_folders f
           JOIN projects p ON p.id = f.project_id
           ORDER BY p.name, f.created_at;"
    ;;
  spans)
    n="$(count "${1:-}" 20)"
    query "SELECT started_at, kind, name, status,
             CASE WHEN json_valid(attributes_json)
               THEN json_extract(attributes_json, '\$.purpose') END AS purpose
           FROM trace_spans
           ORDER BY started_at DESC
           LIMIT $n;"
    ;;
  *)
    usage
    ;;
esac
