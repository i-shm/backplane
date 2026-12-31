ALTER TABLE nodes ADD COLUMN hardware_json TEXT;

CREATE TABLE IF NOT EXISTS node_metrics (
    node_id TEXT NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
    sampled_at TEXT NOT NULL,
    cpu_percent REAL NOT NULL,
    load1 REAL NOT NULL,
    memory_used_bytes INTEGER NOT NULL,
    memory_total_bytes INTEGER NOT NULL,
    swap_used_bytes INTEGER NOT NULL,
    swap_total_bytes INTEGER NOT NULL,
    disk_used_bytes INTEGER NOT NULL,
    disk_total_bytes INTEGER NOT NULL,
    gpus_json TEXT NOT NULL DEFAULT '[]',
    PRIMARY KEY (node_id, sampled_at)
);

CREATE INDEX IF NOT EXISTS idx_node_metrics_node_sampled
    ON node_metrics (node_id, sampled_at);
