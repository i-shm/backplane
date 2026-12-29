# Backplane

Backplane 是一套可自托管的 **Hermes Agent 多实例车队管理平台**：由一个轻量的 Rust 控制面（`backplane-control`）、运行在各主机上的节点代理（`backplane-agent`）以及内嵌在控制面单二进制中的 SvelteKit 控制台组成。

核心产品边界：

- **控制面不代理用户聊天流量**：终端用户直接通过官方 Hermes Desktop / 移动端连接各实例入口；控制面只负责库存、状态、策略与编排元数据。
- **一容器一租户边界，一实例一所有者**：每个 Hermes 实例运行在独立容器和卷中，不共享聊天数据或配置。
- **零额外生产运行时**：控制面和节点代理均为 Rust 原生二进制；Phase 1 使用 SQLite（带 SQLx 迁移），前端静态构建通过 `rust-embed` 编译进控制面单二进制，生产环境无需 Node.js、PostgreSQL 或 Redis。

## 当前阶段状态（Phase 1：只读底座与机队垂直切片）

当前仓库处于 **Phase 1（只读底座）**，已实现并交付：

- **领域模型与纯状态映射**（`backplane-domain`）：`NodeSummary`、`InstanceSummary`、`FleetSnapshot`、`AgentHeartbeat`、`PlatformCapabilities`、`ApiErrorBody`，以及无 panic 的 Podman 容器状态映射。
- **跨平台抽象层**（`backplane-platform`）：所有 OS 相关代码隔离在该 crate，控制面业务逻辑不出现 `cfg!(target_os)` 分支。
- **控制面 API 与嵌入式静态控制台**（`backplane-control`）：SQLite + SQLx 迁移、节点心跳接收（`POST /api/v1/agents/heartbeat`）、30 秒失联节点离线判定、只读机队快照（`GET /api/v1/fleet`）、OpenAPI 3.1 导出（`GET /api/v1/openapi.json` 及 `backplane-openapi` CLI）、`rust-embed` 嵌入式 SPA 回退与安全响应头。
- **节点代理**（`backplane-agent`）：通过 Podman REST API（Unix Socket，不拼接 `sh -c`）发现容器并定期上报主机容量、平台能力块与容器状态，支持 `--once` 单次执行。
- **单一 API 契约与 Web 控制台**（`web/`）：由 Rust `utoipa` 导出 `openapi.json`，经 `@hey-api/openapi-ts` 自动生成 TypeScript SDK 与 `@tanstack/svelte-query` 选项；控制台提供 `/` 机队总览、`/instances/[id]` 只读实例详情、以及覆盖全部 62 个官方 `shadcn-svelte` 组件的 `/system/components` 设计系统回归目录。

> **重要范围声明**：Phase 1 **严格只读**。实例创建/启停/重启/删除/升级、异步作业队列（Jobs）、日志 SSE/WebSocket、Cloudflare Tunnel 路由自动编排、备份/恢复、多租户 OIDC/RBAC、配额计费与节点证书签发均属于 Phase 2 / Phase 3 规划，当前版本**尚未实现**。

## 文档索引

- [产品与架构规格（Product Spec）](docs/specs/backplane-product-spec.md)
- [平台抽象与 OS 支持分级（ADR 0002）](docs/adr/0002-platform-abstraction.md)
- [Phase 1 实施计划](docs/superpowers/plans/2026-12-29-backplane-phase-1-foundation.md)
- [编码代理契约（AGENTS.md）](AGENTS.md)
- [UI 组件清单与使用矩阵](docs/ui/component-usage.md)
- [已安装组件元数据](docs/ui/installed-components.json)
- [Rust Skills 使用矩阵](docs/skills/usage-matrix.md)

## 系统架构

```text
Browser Console (Svelte 5 + SvelteKit static, embedded in control plane)
        │ same-origin /api/v1/*
        ▼
backplane-control (Rust single binary: Axum + SQLite + utoipa + rust-embed)
        ▲
        │ outbound HTTP POST /api/v1/agents/heartbeat (Bearer token)
backplane-agent (Rust binary + backplane-platform)
        │ Podman REST API over Unix socket (no arbitrary shell commands)
        ▼
Local Hermes containers (isolated container & volume per instance)
```

## 平台支持分级（ADR 0002）

所有操作系统差异封装在 `crates/backplane-platform` 中，并在每次心跳的 `platform` 字段中显式上报能力与限制（`capabilities` / `limitations`）：

| 支持级别 | 目标平台 | 容器运行时与服务管理 | Phase 1 状态 |
| --- | --- | --- | --- |
| **Tier 1** | **Linux** (`x86_64` / `arm64`) | Rootless Podman（Unix Socket）+ systemd user / Quadlet | 完整适配器与测试路径，发版门禁 |
| **Tier 1** | **macOS**（Apple Silicon 优先） | Podman machine（Linux VM）+ `launchd` | 路径/能力探测适配器与单测；完整运行时集成见 Phase 3 |
| **Tier 2** | **Windows** (`x64` / `arm64`) | WSL2 / Podman machine + Windows SCM | 编译校验与显式限制声明，非发版门禁 |
| **Tier 2** | **FreeBSD** (`amd64`) | Linux VM / 远程 Podman 端点 + `rc.d` | 编译校验与显式限制声明，非发版门禁 |

## 技术栈与单一契约工作流

- **后端（Rust 2024 edition，MSRV 1.85）**：`axum`、`tokio`、`sqlx`（SQLite WAL）、`utoipa` + `utoipa-axum`、`rust-embed`、`mime_guess`、`clap`、`tracing`。
- **前端（`web/`）**：Svelte 5（runes 模式）、SvelteKit 3 + `@sveltejs/adapter-static`（`ssr = false`、`prerender = false`、`fallback: 'index.html'`）、Tailwind CSS 4、`shadcn-svelte@1.8.2`（preset `b1D0dv84`：Mira + Neutral + Radius 0，全量 62 个组件）、`@tanstack/svelte-query` v6、`@tanstack/svelte-table` v9、`@tanstack/svelte-virtual`、`formsnap` + `sveltekit-superforms`。
- **单一 API 契约流水线**（严禁在 `web/` 中手写 fetch 路径、请求/响应类型或重复枚举）：

```text
Rust domain/API types (utoipa)
  ──► cargo run -p backplane-control --bin backplane-openapi -- --out openapi.json
  ──► pnpm --dir web exec openapi-ts
  ──► web/src/lib/api/generated/ (client-fetch + typescript + sdk + @tanstack/svelte-query)
```

重新生成契约与 SDK：

```bash
bash scripts/gen-sdk.sh
```

## 目录结构

```text
Cargo.toml                                   Rust workspace 配置
rust-toolchain.toml                          Rust stable 工具链固定
openapi.json                                 导出的 OpenAPI 3.1 契约快照
crates/
  backplane-domain/                          共享领域类型、纯状态映射、ApiErrorBody
  backplane-platform/                        跨平台抽象与 Linux/macOS/Windows/FreeBSD/Fake 适配器
  backplane-control/                         Axum 控制面、SQLite 迁移、认证、OpenAPI、rust-embed 静态托管
  backplane-agent/                           节点代理 CLI、Podman REST 发现与心跳上报
web/
  vite.config.ts                             SvelteKit 3 + adapter-static + /api 开发代理
  openapi-ts.config.ts                       @hey-api/openapi-ts 插件配置
  src/lib/api/generated/                     自动生成的 TS SDK 与 TanStack Query 选项（勿手改）
  src/lib/api/client.ts                      同源相对路径客户端配置与错误解析
  src/lib/components/ui/                     vendored shadcn-svelte 官方源码（62 个组件）
  src/lib/components/app/                    项目基础封装（Button/Badge/StatusBadge/Panel/DataTable 等）
  src/lib/components/patterns/               工作台组合模块（AppShell/NodesTable/InstancesTable）
  src/routes/+page.svelte                    机队总览仪表盘（只读）
  src/routes/instances/[id]/+page.svelte     实例详情页（只读）
  src/routes/system/components/+page.svelte  管理员组件回归目录（全部 62 个组件）
scripts/
  build-web.sh                               构建前端静态产物到 web/build/
  gen-sdk.sh                                 导出 OpenAPI 并生成 TS SDK
  check.sh                                   完整 Rust + Web + 契约漂移校验流水线
docs/                                        产品规格、ADR、实施计划、UI 矩阵与 Rust skills 矩阵
```

## 本地开发

### 前置依赖

- Rust stable 工具链（edition 2024，含 `rustfmt` 与 `clippy`，参见 `rust-toolchain.toml`）
- Node.js >= 22 与 `pnpm`

### 1. 安装前端依赖

```bash
pnpm --dir web install
```

### 2. 启动控制面（`backplane-control`）

Phase 1 控制面采用 fail-closed 配置策略：若未提供试点认证环境变量，进程会直接拒绝启动。以下为本地开发占位示例（请勿在生产环境使用弱口令）：

```bash
export BACKPLANE_BIND="127.0.0.1:8080"
export BACKPLANE_DATABASE_URL="sqlite://backplane.db"
export BACKPLANE_ADMIN_USER="ops"
export BACKPLANE_ADMIN_PASSWORD="dev-only-password"
export BACKPLANE_AGENT_TOKEN="dev-only-agent-token"

cargo run -p backplane-control
```

Phase 1 端点：

- `GET /healthz` — 公开存活探针（`{"ok":true}`）
- `POST /api/v1/agents/heartbeat` — Bearer 认证（`BACKPLANE_AGENT_TOKEN`），幂等写入节点与容器库存（`202 Accepted`）
- `GET /api/v1/fleet` — HTTP Basic 认证（`BACKPLANE_ADMIN_USER` / `BACKPLANE_ADMIN_PASSWORD`），返回只读 `FleetSnapshot`
- `GET /api/v1/openapi.json` — HTTP Basic 认证，返回 OpenAPI 3.1 JSON
- `GET /` 及无扩展名路由 — 内嵌静态 SPA 回退（缺失的 `.js`/`.css` 等静态资源返回 404，未知 `/api/*` 返回 JSON 404）

### 3. 启动前端开发服务器（Vite）

Vite 开发服务器已配置将 `/api` 和 `/healthz` 代理至 `http://127.0.0.1:8080`：

```bash
pnpm --dir web dev
```

### 4. 运行节点代理（`backplane-agent`）

使用 `--once` 执行单次发现与心跳上报（失败时返回非零退出码）：

```bash
cargo run -p backplane-agent -- \
  --control-url "http://127.0.0.1:8080" \
  --agent-token "dev-only-agent-token" \
  --node-id "11111111-2222-3333-4444-555555555555" \
  --node-name "node-01" \
  --once
```

去掉 `--once` 并指定 `--interval-secs 10` 可进入带指数退避重试的常驻上报循环。所有参数均支持同名 `BACKPLANE_*` 环境变量（`BACKPLANE_CONTROL_URL`、`BACKPLANE_AGENT_TOKEN`、`BACKPLANE_NODE_ID`、`BACKPLANE_NODE_NAME`、`BACKPLANE_PODMAN_SOCKET`、`BACKPLANE_INTERVAL_SECS`）。

## 构建单二进制

先构建前端静态产物，再编译内嵌了 `web/build` 的控制面二进制（运行产物时不依赖外部 `web/` 目录）：

```bash
bash scripts/build-web.sh
cargo build --release -p backplane-control
```

## 测试、静态检查与契约漂移校验

执行完整的 Phase 1 校验流水线（前端构建、Rust `fmt` / `clippy -D warnings` / `test`、前端 `svelte-check` / `vite build`、重新导出 OpenAPI 与 TS SDK 并校验 `git diff --exit-code`）：

```bash
bash scripts/check.sh
```

按需分步运行：

```bash
# Rust 格式化、Lint 与测试
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# 前端类型检查与生产构建
pnpm --dir web check
pnpm --dir web build

# 契约与 SDK 重新生成
bash scripts/gen-sdk.sh
```

## 安全说明

- **禁止提交机密信息**：仓库、测试夹具与文档中不包含任何真实密钥、令牌、`.env*` 文件、真实主机名或生产业务数据。
- **Fail-Closed 认证**：`backplane-control` 在缺少必需认证环境变量时拒绝启动，并使用常量时间比较验证凭据。Phase 1 的 HTTP Basic + Bearer 仅用于内部试点；Phase 3 将替换为 OIDC/RBAC 与按节点签发的凭据。
- **最小权限与无 Shell 注入**：`backplane-agent` 通过结构化的 Podman REST Unix Socket 接口与容器运行时通信，不执行任意 shell 命令。
- **入口约束**：未来接入 Cloudflare Tunnel 时，不要在 Hermes Webapp 前叠加 Cloudflare Access（会破坏官方客户端探测与 WebSocket 升级），应保留 Hermes 实例自身的登录门控。
