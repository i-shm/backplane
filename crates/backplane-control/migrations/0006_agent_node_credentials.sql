CREATE TABLE IF NOT EXISTS agent_node_credentials (
    id TEXT PRIMARY KEY NOT NULL,
    node_id TEXT NOT NULL,
    secret_hash TEXT NOT NULL UNIQUE,
    status TEXT NOT NULL CHECK (status IN ('active', 'revoked')),
    created_at TEXT NOT NULL,
    rotated_at TEXT,
    revoked_at TEXT,
    last_used_at TEXT
);

CREATE INDEX IF NOT EXISTS idx_agent_node_credentials_node_status
    ON agent_node_credentials (node_id, status);

CREATE INDEX IF NOT EXISTS idx_agent_node_credentials_secret_hash
    ON agent_node_credentials (secret_hash);
