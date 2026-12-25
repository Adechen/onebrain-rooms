-- Chats started from a team template keep their own copy of the template's
-- collaboration protocol. NULL: use the project's protocol; any other value,
-- including '', replaces it for this chat.
ALTER TABLE chat_sessions ADD COLUMN template_team_protocol TEXT;

-- Members created for one chat (from a team template) belong to that chat:
-- they are not offered as general agents and go away with the chat.
ALTER TABLE chat_agents ADD COLUMN owner_session_id BLOB
    REFERENCES chat_sessions(id) ON DELETE CASCADE;

CREATE INDEX IF NOT EXISTS idx_chat_agents_owner_session
    ON chat_agents(owner_session_id);
