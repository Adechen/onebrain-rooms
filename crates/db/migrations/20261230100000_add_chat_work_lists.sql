-- The Markdown checklist a chat works through. Only its location is stored;
-- the file itself stays the single source of the items.
CREATE TABLE IF NOT EXISTS chat_work_lists (
    session_id  BLOB PRIMARY KEY,
    path        TEXT NOT NULL,
    FOREIGN KEY (session_id) REFERENCES chat_sessions(id) ON DELETE CASCADE
);

-- Pause the schedule by itself once that checklist has nothing left to do.
ALTER TABLE chat_schedules ADD COLUMN stop_when_done INTEGER NOT NULL DEFAULT 0;
