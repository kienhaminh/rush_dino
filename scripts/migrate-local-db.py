#!/usr/bin/env python3
"""Make a first-release copy of a fully upgraded development database."""
import argparse
from contextlib import closing
import hashlib
import os
from pathlib import Path
import re
import sqlite3
import tempfile

INITIAL = Path(__file__).resolve().parents[1] / "crates/common/migrations/20261216000000_initial.sql"
# SHA-256 over the ordered version numbers and raw SQLx checksums at 9fcce2a9f.
DEV_HISTORY = "26de614244719de26d166ffe55367018a2f2e4b02b07c2df3fd0aa7e15565581"


def schema(db):
    # Ignore formatting differences left by ALTER TABLE, preserving quoted values.
    tokens = r"""'(?:''|[^'])*'|"(?:""|[^"])*"|--[^\n]*|\w+|\S"""
    return {
        (kind, name): [t for t in re.findall(tokens, sql) if not t.startswith("--")]
        for kind, name, sql in db.execute(
            "SELECT type, name, sql FROM sqlite_schema "
            "WHERE sql IS NOT NULL AND name NOT GLOB 'sqlite_*' AND name <> '_sqlx_migrations'"
        )
    }


def convert(db):
    digest = hashlib.sha256()
    for version, checksum, success in db.execute(
        "SELECT version, checksum, success FROM _sqlx_migrations ORDER BY version"
    ):
        if success != 1:
            raise ValueError("Incomplete migration history")
        digest.update(str(version).encode() + checksum)
    if digest.hexdigest() != DEV_HISTORY:
        raise ValueError("Expected the completed migration history of build 9fcce2a9f")
    if db.execute("SELECT 1 FROM bot_file_rekeys LIMIT 1").fetchone():
        raise ValueError("Complete bot file moves with the previous server first")
    if db.execute("SELECT 1 FROM dream_judge_retries WHERE stage='team_recheck'").fetchone():
        raise ValueError("Finish pending team reviews with the previous server first")

    initial = INITIAL.read_bytes()
    db.execute("BEGIN IMMEDIATE")
    db.execute("DROP TABLE bot_file_rekeys")
    with closing(sqlite3.connect(":memory:")) as fresh:
        fresh.executescript(initial.decode())
        if schema(db) != schema(fresh):
            raise ValueError("Database schema differs from the first release")
    db.execute("DELETE FROM _sqlx_migrations")
    db.execute(
        "INSERT INTO _sqlx_migrations(version, description, success, checksum, execution_time) "
        "VALUES (?, 'initial', 1, ?, 0)",
        (int(INITIAL.name.split('_')[0]), hashlib.sha384(initial).digest()),
    )
    if db.execute("PRAGMA foreign_key_check").fetchone():
        raise ValueError("Broken foreign keys")
    if db.execute("PRAGMA integrity_check").fetchall() != [("ok",)]:
        raise ValueError("SQLite integrity check failed")
    db.commit()


def snapshot(source, db):
    source = source.resolve(strict=True)
    # A closed WAL database may lack the sidecars required by read-only SQLite.
    # Only use immutable mode while there is no journal to replay.
    def has_journal():
        return any(Path(str(source) + suffix).exists() for suffix in ("-wal", "-journal"))

    before = source.stat()
    closed = not has_journal()
    uri = source.as_uri() + ("?mode=ro&immutable=1" if closed else "?mode=ro")
    with closing(sqlite3.connect(uri, uri=True)) as src:
        src.backup(db)
    if closed:
        after = source.stat()
        if has_journal() or not os.path.samestat(before, after) or before.st_mtime_ns != after.st_mtime_ns:
            raise ValueError("Source changed during snapshot. Stop the server and retry")


def migrate(source, output):
    if any(Path(str(output) + suffix).exists() for suffix in ("", "-wal", "-shm", "-journal")):
        raise ValueError("Choose a new destination with no existing SQLite files")
    with tempfile.TemporaryDirectory(dir=output.parent) as folder:
        path = Path(folder) / "copy.db"
        path.touch(mode=0o600)
        with closing(sqlite3.connect(path)) as db:
            snapshot(source, db)
            db.execute("PRAGMA journal_mode=DELETE")
            db.execute("PRAGMA foreign_keys=ON")
            convert(db)
        # Publish only a complete, closed database, without overwriting an existing file.
        os.link(path, output)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    try:
        migrate(args.source, args.output)
    except (OSError, ValueError, sqlite3.Error) as error:
        parser.error(str(error))
    print(f"Verified first-release database written to {args.output}")
