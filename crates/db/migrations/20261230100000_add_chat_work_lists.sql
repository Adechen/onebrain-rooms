-- The Markdown checklist a chat works through. Only its location is stored;
-- the file itself stays the single source of the items.
CREATE TABLE IF NOT EXISTS chat_work_lists (
    session_id  BLOB PRIMARY KEY,
    path        TEXT NOT NULL,
    FOREIGN KEY (session_id) REFERENCES chat_sessions(id) ON DELETE CASCADE
);

-- Pause the schedule by itself once this checklist has nothing left to do. The
-- file is fixed per schedule, because its prompt names that same file.
ALTER TABLE chat_schedules ADD COLUMN work_list_file TEXT;
