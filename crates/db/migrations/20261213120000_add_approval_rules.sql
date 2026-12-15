-- Approvals a person chose to remember, so the same call goes through
-- without asking again. OneBrain checks these itself on every request and
-- answers the agent with a one-time allow, so revoking a rule takes effect
-- at once and the risk check still runs each time.
CREATE TABLE IF NOT EXISTS approval_rules (
    id              BLOB PRIMARY KEY,
    -- 'session': this chat only. 'project': this workspace, kept across restarts.
    scope           TEXT NOT NULL CHECK (scope IN ('session', 'project')),
    session_id      BLOB,
    workspace_root  TEXT,
    agent_id        BLOB NOT NULL,
    runner          TEXT NOT NULL,
    -- 'command' or 'file'.
    request_kind    TEXT NOT NULL,
    tool_name       TEXT NOT NULL,
    -- The whole command, or the file path for a non-shell tool.
    match_key       TEXT NOT NULL,
    -- The working directory the call named, if any; must be the same.
    cwd             TEXT,
    -- A script the command runs, pinned by content: an edited script asks again.
    script_path     TEXT,
    script_sha256   TEXT,
    use_count       INTEGER NOT NULL DEFAULT 0,
    last_used_at    TEXT,
    created_at      TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    FOREIGN KEY (session_id) REFERENCES chat_sessions(id) ON DELETE CASCADE,
    FOREIGN KEY (agent_id) REFERENCES chat_agents(id) ON DELETE CASCADE,
    CHECK (
        (scope = 'session' AND session_id IS NOT NULL)
        OR (scope = 'project' AND workspace_root IS NOT NULL)
    )
);

CREATE INDEX IF NOT EXISTS idx_approval_rules_lookup
    ON approval_rules(agent_id, tool_name, match_key);
