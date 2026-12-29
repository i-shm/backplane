ALTER TABLE instances ADD COLUMN profile TEXT NOT NULL DEFAULT 'headless';
ALTER TABLE instances ADD COLUMN version TEXT;
ALTER TABLE instances ADD COLUMN image_digest TEXT;
ALTER TABLE instances ADD COLUMN image_created_at TEXT;
ALTER TABLE instances ADD COLUMN desktop_status_json TEXT;
