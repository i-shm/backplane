ALTER TABLE instances ADD COLUMN managed INTEGER NOT NULL DEFAULT 0;
ALTER TABLE instances ADD COLUMN desired_state TEXT;
ALTER TABLE instances ADD COLUMN spec_json TEXT;
ALTER TABLE instances ADD COLUMN revision INTEGER NOT NULL DEFAULT 0;
ALTER TABLE instances ADD COLUMN last_job_id TEXT;

CREATE TABLE IF NOT EXISTS jobs (
    id TEXT PRIMARY KEY NOT NULL,
    kind TEXT NOT NULL,
    node_id TEXT NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
    instance_id TEXT,
    status TEXT NOT NULL,
    idempotency_key TEXT NOT NULL,
    payload_json TEXT NOT NULL,
    attempts INTEGER NOT NULL DEFAULT 0,
    error TEXT,
    result_json TEXT,
    created_at TEXT NOT NULL,
    started_at TEXT,
    finished_at TEXT,
    UNIQUE(node_id, idempotency_key)
);

CREATE INDEX IF NOT EXISTS idx_jobs_node_status_created
    ON jobs(node_id, status, created_at);

CREATE INDEX IF NOT EXISTS idx_jobs_instance_status
    ON jobs(instance_id, status);

CREATE TABLE IF NOT EXISTS instance_revisions (
    instance_id TEXT NOT NULL REFERENCES instances(id) ON DELETE CASCADE,
    revision INTEGER NOT NULL,
    spec_json TEXT NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY (instance_id, revision)
);
