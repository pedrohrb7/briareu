-- Phase 2a design review: the leader may offer a suggested answer with a question to the user
-- (`ask_user.suggestion`). A plain nullable column, so existing rows stay as they are.
-- No down migration: restore the pre-migration backup and install the previous build.
ALTER TABLE questions ADD COLUMN suggestion TEXT;
