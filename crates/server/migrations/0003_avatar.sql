-- A small JPEG as a data URL, resized in the browser before upload.
ALTER TABLE users ADD COLUMN avatar text CHECK (length(avatar) <= 65536);
