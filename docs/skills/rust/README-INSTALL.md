# Rust 技能安装记录

安装日期：2026-12-08。目标宿主：Hermes Agent，default profile，技能根目录 `~/.hermes/skills`。
安装方式：GitHub 浅克隆 → 只读检查 → 运行仓库自带检查 → 复制运行时文件。未使用任何安装脚本。

## 来源与提交

| 来源 | commit | 安装内容 |
|---|---|---|
| leonardomso/rust-skills | `0e94a9e517cb2539bfd30694f5d785f610c27374` | `rust-skills`（SKILL.md + 268 条 rules + references） |
| morganlinton/BeautifulRust | `b9718436d77ee7bcf17cdcb6aa27628feb95d97a` | `rust-best-practices`、`rust-review`、`rust-port`（各含 references；evals 未安装） |
| actionbook/rust-skills | `5c40d3ad785193231b7d0dbfb8e1eb447e5edd94` | 全部 38 个 skills（skills-only 模式，扁平安装） |
| trailofbits/skills | `149d7b21f4067765b82e67029730b42d228ef4b4` | `cargo-fuzz`（含 agents/openai.yaml 与 asset） |
| udapy/rust-agentic-skills | `447eee0e2380c593bfcd14f91211524a57a8db92` | 全部 8 个 skills（含 references 与 src 脚本） |

合计 51 个技能，均位于 `~/.hermes/skills/rust/<name>/SKILL.md`。

## 为 Hermes 做的改动

- udapy 技能的 frontmatter `name:` 原为显示名（如 `Rust Core Specialist`），改为仓库 `skills.json` 中的 slug（`rust-core`），与目录名一致，便于 Hermes 查找。
- `lint-hunter/src/explain_error.sh` 原用仓库根相对路径 `skills/lint-hunter/references/...`；改为按脚本自身位置解析，脱离仓库也能运行。
- actionbook 的 `rust-skill-creator`、`core-dynamic-skills`、`core-fix-skill-docs` 原把生成技能写到 `~/.claude/skills/`；改为 `~/.hermes/skills/rust/generated/`。清理命令因此只作用于 generated 子目录，不会误删已安装技能。
- BeautifulRust 的 `evals/` 和 leonardomso 的 `checks/` 是上游开发用测试夹具，不属于运行时载荷，未复制。

## 验证

- leonardomso：`checks/validate.py` OK（268 条规则、索引一致）；`gen_index.py --check` OK；`checks/check.sh` 用 Rust 1.100.0 对示例做编译检查，结果见本次会话报告。
- BeautifulRust：`tests/test_check_skill.py` 40/40、`test_package_openai_plugin.py` 5/5、`test_check_examples.py` 17/17；`scripts/check-skill.py` 0 errors / 0 warnings。
- actionbook：`tests/validation/validate-skills.sh` 35 项通过；4 项失败均为上游 `agents/*.md` 缺少脚本期望的 `tools:` 字段（校验脚本与上游文件漂移，与 skills 无关）。
- trailofbits：两个校验器自检通过；全仓 metadata 校验通过；76 个 skill interface 校验通过（仅其他技能的超长文件警告）。
- udapy：上游无测试套件；`explain_error.sh E0502` 在任意 cwd 下返回 Dictionary of Pain 条目；两个 shell 脚本 `bash -n` 通过。

## 已知上游问题

- actionbook `agents/*.md` 与 `tests/validation/validate-skills.sh` 不一致（缺 `tools:`）。
- udapy `ron-specialist` 引用 `references/ron_syntax.md`，上游未提供该文件（SKILL.md 自己标注“待创建”）。
- actionbook 的 `../../agents/*.md` 引用在 skills-only 扁平安装下不可用，相关技能会走 SKILL.md 中写明的内联回退逻辑。
- trailofbits `cargo-fuzz` 的 See Also 提到的 `fuzz-harness-writing`、`address-sanitizer`、`coverage-analysis` 等兄弟技能未安装，本次只装 cargo-fuzz。
