-- Enforced project-level deny rules that automatically block matching tool calls
-- before remembered approvals or interactive prompts, returning the configured
-- reason directly to the agent.
CREATE TABLE IF NOT EXISTS project_deny_rules (
    id          BLOB PRIMARY KEY,
    project_id  BLOB NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    name        TEXT NOT NULL,
    pattern     TEXT NOT NULL,
    match_kind  TEXT NOT NULL DEFAULT 'command_contains'
                CHECK (match_kind IN ('command_contains', 'command_regex', 'tool_name')),
    reason      TEXT NOT NULL,
    enabled     INTEGER NOT NULL DEFAULT 1,
    hit_count   INTEGER NOT NULL DEFAULT 0,
    last_hit_at TEXT,
    created_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE INDEX IF NOT EXISTS idx_project_deny_rules_project
    ON project_deny_rules(project_id, enabled);
