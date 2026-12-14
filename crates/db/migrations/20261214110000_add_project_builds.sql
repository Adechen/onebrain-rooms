-- One-click packaging: a project's build command and the record of each run.
CREATE TABLE IF NOT EXISTS project_build_settings (
    project_id     BLOB PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,
    command        TEXT NOT NULL,
    -- JSON array of paths, relative to the workspace, where products land.
    artifact_paths TEXT NOT NULL DEFAULT '[]',
    updated_at     TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE TABLE IF NOT EXISTS project_builds (
    id             BLOB PRIMARY KEY,
    project_id     BLOB NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    session_id     BLOB REFERENCES chat_sessions(id) ON DELETE SET NULL,
    command        TEXT NOT NULL,
    workspace_path TEXT NOT NULL,
    commit_sha     TEXT,
    dirty          INTEGER NOT NULL DEFAULT 0,
    status         TEXT NOT NULL DEFAULT 'running'
                   CHECK (status IN ('running', 'succeeded', 'failed', 'cancelled', 'interrupted')),
    exit_code      INTEGER,
    log_tail       TEXT NOT NULL DEFAULT '',
    -- JSON array of { path, size_bytes }.
    artifacts      TEXT NOT NULL DEFAULT '[]',
    started_at     TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    finished_at    TEXT
);

CREATE INDEX IF NOT EXISTS idx_project_builds_project
    ON project_builds(project_id, started_at DESC);
