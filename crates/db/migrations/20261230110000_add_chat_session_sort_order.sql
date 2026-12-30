-- Where the user dragged a chat to in the list. NULL: never placed by hand, so
-- it is sorted by time. Pinned and other chats are numbered separately.
ALTER TABLE chat_sessions ADD COLUMN sort_order INTEGER;
