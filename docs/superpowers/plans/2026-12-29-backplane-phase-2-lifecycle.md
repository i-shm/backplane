# Backplane Phase 2 — Managed Instance Lifecycle Plan

**Goal:** Turn the read-only fleet into a safe single-node lifecycle pilot: declarative instance specs, durable jobs pulled by the node agent, and start/stop/restart/delete for **Backplane-managed** containers, with the console exposing create and action flows.

**Non-goals for this slice:** backups/restores, Cloudflare route automation, log streaming/WebSockets, multi-tenant OIDC/RBAC, node certificates, scheduling across multiple nodes, upgrades. A later Phase 2 slice covers those.

## Safety boundary

- Backplane may mutate only containers carrying the labels `backplane.managed=true` and `backplane.instance-id=<instance id>`.
- Existing discovered containers (`hermes-dai`, `hermes-isolated`, etc.) without those labels stay read-only in the API and UI, regardless of their name. A job targeting an unmanaged or missing container fails with a clear error and never falls back to name matching.
- Every state-changing HTTP request is idempotent by client-supplied `Idempotency-Key` (or an equivalent deterministic key) and enqueues exactly one `Job`. Unknown/duplicate keys return the existing job.
- Agent executes only typed jobs received in its heartbeat acknowledgement; no arbitrary command, image pull policy changes, host network, privileged mode, or arbitrary bind mounts outside the configured Backplane data root.

## Data model (migration `0002_lifecycle_jobs.sql`)

- Extend `instances` with `managed INTEGER NOT NULL DEFAULT 0`, `desired_state TEXT`, `spec_json TEXT`, `revision INTEGER NOT NULL DEFAULT 0`, `last_job_id TEXT`.
- Add `jobs`: `id TEXT PRIMARY KEY`, `kind TEXT`, `node_id TEXT NOT NULL`, `instance_id TEXT`, `status TEXT` (`pending|running|succeeded|failed`), `idempotency_key TEXT NOT NULL`, `payload_json TEXT NOT NULL`, `attempts INTEGER NOT NULL DEFAULT 0`, `error TEXT`, `result_json TEXT`, `created_at`, `started_at`, `finished_at`, UNIQUE `(node_id, idempotency_key)`.
- Add `instance_revisions` (`instance_id`, `revision`, `spec_json`, `created_at`, PRIMARY KEY `(instance_id, revision)`) for future upgrade/rollback; Phase 2a stores revision 1 on create.
- All timestamps RFC3339 UTC. Instance IDs remain deterministic `node_id:container_name`.

## API (OpenAPI regenerated; no hand-written web fetch code)

- `POST /api/v1/instances` — Basic admin auth; body `{ name, node_id, image, host_port, data_dir?, memory_bytes?, cpus?, shm_bytes?, env? }`; validates name (`[a-z0-9][a-z0-9-]{0,30}`), image non-empty, port 1024–65535, node exists, no duplicate instance/container name; creates managed instance spec + revision 1 + `CreateInstance` job; returns `{ instance, job }`.
- `POST /api/v1/instances/{id}/actions` — Basic admin auth; body `{ action: "start" | "stop" | "restart" | "delete" }`; requires managed instance; enqueues one job of the corresponding kind; returns `{ job }`.
- `GET /api/v1/jobs/{id}` — Basic admin auth; returns job status/error/result.
- `GET /api/v1/fleet` — extend `InstanceSummary` with `managed`, `desired_state`, `revision`, `last_job_id`; unmanaged containers remain reported but actions reject them.
- `POST /api/v1/agents/heartbeat` — response becomes `{ ok: true, jobs: [AgentJob] }`; heartbeat atomically claims up to 1 pending job for that node (mark `running`, increment attempts, set `started_at`), ordered by `created_at`.
- `POST /api/v1/agents/jobs/{job_id}/result` — Bearer agent auth; body `{ node_id, status: "succeeded"|"failed", result?: object, error?: string }`; verifies job belongs to node and is `running`; updates job; on success applies resulting instance state (create → managed instance; delete → mark removed/stop reporting managed state) and leaves actual reconciliation to the next heartbeat.
- Preserve existing Phase 1 routes and read-only behavior for unmanaged containers.

## Agent

- Extend `ContainerRuntime` (and `FakeRuntime`) with typed operations: `create_container(CreateContainerSpec)`, `start_container`, `stop_container`, `restart_container`, `remove_container`, `inspect_container` where needed. Implement Podman REST calls over `RuntimeEndpoint` using Docker-compatible container endpoints (`/v4.0.0/containers/create?name=...`, `/start`, `/stop`, `/restart`, `/remove?force=true`) or the equivalent Podman API verified against Podman 4.9.3; no shell.
- Create spec: `name`, `image`, explicit non-empty `command` on `CreateContainerSpec` (supplied by agent from domain constant `HERMES_GATEWAY_CMD = ["gateway", "run"]`, serialized verbatim to Podman `"Cmd"` with non-empty validation; no platform-level hardcoded command), labels `backplane.managed=true`, `backplane.instance-id=<id>`, `backplane.node-id=<node>`, port binding `127.0.0.1:<host_port>:9120/tcp`, volume `<data_dir>:/opt/data` (data_dir under a configured root; default `/home/somhairle/backplane/data/instances/<name>` or env `BACKPLANE_DATA_ROOT`), memory/cpu/shm limits, restart policy `unless-stopped`.
- Post-start readiness and rollback: after create/start/restart, poll for up to `BACKPLANE_READY_TIMEOUT_SECS` (`--ready-timeout-secs`, default 45s) every ~1s, inspecting container running state and `restart_count == 0` and probing `GET http://127.0.0.1:<host_port>/` (ready on HTTP `< 500`, retrying on `5xx`/connection errors). Action payloads carry `host_port` from the stored `InstanceSpec` (missing `host_port` skips only the HTTP probe while still checking container state briefly). Create failures (start or readiness) roll back via label-guarded `remove_container`; start/restart readiness failures leave the container and report job failed; delete/stop do not probe.
- Agent executes claimed jobs sequentially after heartbeat, then POSTs result with Bearer token. Failures are explicit and never crash the heartbeat loop; retry only transient transport errors, not 4xx validation failures. Stop/start idempotency: starting an already-running managed container succeeds; stopping a stopped managed container succeeds; delete of absent container succeeds if a managed label was previously known.
- Never mutate a container unless its inspect labels match `backplane.managed=true` and expected `backplane.instance-id`.

## Web console

- Create-instance dialog/page using shadcn Form + Formsnap + Superforms (client-side zod schema aligned with Rust validation); node selector from fleet query; fields name/image/host port/memory/cpu/shm/data dir/env optional.
- Instance detail: enable Start/Stop/Restart/Delete only when `managed === true`; destructive action uses AlertDialog; show job state/error; poll `GET /api/v1/jobs/{id}` with TanStack Query until terminal; invalidate fleet query.
- Fleet dashboard: managed badge and quick actions; all existing 62-component catalog coverage must remain intact; no component removal.

## Tests and acceptance

- Rust domain/store tests: migration; idempotent job enqueue; claim exactly one job per node; result state transitions; unmanaged action rejection; duplicate name rejection.
- Control-plane API tests: create → heartbeat gets job → result succeeds → fleet shows managed; action start/stop/delete; auth failures; unknown job/instance; idempotency key reuse; `/api/v1/fleet` back-compat fields.
- Platform tests: fake runtime records create/start/stop/remove; Podman REST fixture tests for create/start/stop/remove request paths/bodies (Unix socket mock); label guard rejects unmanaged container.
- Agent tests: heartbeat ack job execution and result POST; failure path; no shell invocation.
- Web: `pnpm --dir web check` and `pnpm --dir web build`; dashboard/detail/create flows exercised with fixture API; `scripts/check.sh` passes and generated OpenAPI/SDK is deterministic.
- Deployment verification on Pangolin: do not mutate existing unmanaged `hermes-*` containers; create a disposable managed test instance only if supervised, then delete it; verify its state reflects in fleet. Report real output; do not claim unverified operations.

## Tasks

1. Migration + domain types/DTOs + store job/instance methods and tests.
2. Control-plane routes, auth, OpenAPI, heartbeat ack and result endpoints; tests.
3. Platform `ContainerRuntime` mutation methods + Podman client + label guard + fake; tests.
4. Agent job execution/result loop; tests.
5. Regenerate OpenAPI/SDK; frontend create/action UI; check/build.
6. Run full `scripts/check.sh`; update README/API docs and skill matrix evidence; commit and push branch; deploy verified build to Pangolin.
