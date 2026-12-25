-- Chats started from a team template keep the template's description and
-- workflow steps (JSON), so "Save as template" can bring them back. NULL for
-- every other chat.
ALTER TABLE chat_sessions ADD COLUMN template_snapshot TEXT;
