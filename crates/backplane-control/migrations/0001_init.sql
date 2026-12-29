CREATE TABLE IF NOT EXISTS nodes (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL UNIQUE,
    status TEXT NOT NULL,
    last_seen_at TEXT NOT NULL,
    cpu_count INTEGER NOT NULL,
    memory_total_bytes INTEGER NOT NULL,
    disk_available_bytes INTEGER,
    podman_version TEXT,
    agent_version TEXT NOT NULL,
    platform_json TEXT,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS instances (
    id TEXT PRIMARY KEY NOT NULL,
    node_id TEXT NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    image TEXT NOT NULL,
    state TEXT NOT NULL,
    health TEXT NOT NULL,
    url TEXT,
    status_text TEXT,
    ports_json TEXT NOT NULL DEFAULT '[]',
    updated_at TEXT NOT NULL,
    UNIQUE(node_id, name)
);

CREATE INDEX IF NOT EXISTS idx_instances_node_id ON instances(node_id);
