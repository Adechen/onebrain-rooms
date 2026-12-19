-- What each reviewer said about each commit. The latest row of a reviewer in
-- a chat is what counts; older ones stay as history.
CREATE TABLE IF NOT EXISTS commit_reviews (
    id          BLOB PRIMARY KEY,
    session_id  BLOB NOT NULL REFERENCES chat_sessions(id) ON DELETE CASCADE,
    -- Full SHA.
    commit_sha  TEXT NOT NULL,
    -- Member name, or 'you' for the user.
    reviewer    TEXT NOT NULL,
    -- Who wrote the row: the reviewer, or the member asking for the review.
    recorded_by TEXT NOT NULL,
    verdict     TEXT NOT NULL CHECK (verdict IN ('requested', 'passed', 'changes_requested')),
    message_id  BLOB,
    created_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE INDEX IF NOT EXISTS idx_commit_reviews_session
    ON commit_reviews(session_id, commit_sha);
