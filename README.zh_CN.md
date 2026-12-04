# rs-infra-dependency

[![Rust CI](https://github.com/qubit-ltd/rs-infra-dependency/actions/workflows/ci.yml/badge.svg)](https://github.com/qubit-ltd/rs-infra-dependency/actions/workflows/ci.yml)
[![Coverage](https://img.shields.io/endpoint?url=https://qubit-ltd.github.io/rs-infra-dependency/coverage-badge.json)](https://qubit-ltd.github.io/rs-infra-dependency/coverage/)
[![Crates.io](https://img.shields.io/crates/v/qubit-infra-dependency.svg?color=blue)](https://crates.io/crates/qubit-infra-dependency)
[![Rust](https://img.shields.io/badge/rust-1.94+-blue.svg?logo=rust)](https://www.rust-lang.org)
[![License](https://img.shields.io/badge/license-Apache%202.0-blue.svg)](LICENSE)
[![English Document](https://img.shields.io/badge/Document-English-blue.svg)](README.md)

`rs-infra-dependency` 用一份小而清晰的基线，统一组织内 Rust 项目的第三方依赖。它既能统一 `Cargo.toml` 中的直接依赖声明，也能为 `rustls` 这类安全敏感的解析依赖设置最低版本，但不会替代 Cargo 的解析器。

例如，基线写入 `num-bigint 0.4` 后，库、私有 crate 和应用都声明
`num-bigint = "0.4"`。Cargo 仍可按正常流程采用后续 `0.4.x` patch，任何项目却不能自行悄悄升到 `0.5`。

## 安装

```bash
git clone https://github.com/qubit-ltd/rs-infra-dependency.git
cd rs-infra-dependency
cargo install --path .
```

安装后提供通用 Cargo 子命令 `rs-infra-dependency`。受治理仓库不需要各自安装：开发者本地安装一次即可，GitHub Actions 则使用下方的复用 Action。

## 创建基线

在本仓库执行交互式生成脚本：

```bash
./scripts/create-baseline.sh \
  --root /work/rust-common \
  --root /work/rust-platform \
  --internal-prefix acme- \
  --release v2026.09.13
```

每个 `--root` 可以是 Rust 项目，也可以是其父目录；脚本会递归扫描子目录中的 Cargo 清单，跳过隐藏目录、`target`、`tests/fixtures` 和 `exclude-projects` 声明的目录。脚本只收集直接声明，无需解析完整依赖图，并排除 `path`、`workspace` 依赖。`--internal-prefix` 排除已发布的内部 crate，`--include qubit-redis` 可按包名保留被前缀排除的条目。简单稳定版本要求发生冲突时，脚本自动选择最高声明版本，包括跨 major 版本比较（例如 `^2` 和 `^3.0` 选 `^3.0`，`^0.9` 和 `^1.1.6` 选 `^1.1`）；其他冲突才询问。普通稳定版本统一写成 `^major.minor`；只有 major 的声明会查询该主版本已发布的最高 minor。如果同一 major 和 minor 没有正式发布版，保留原有的预发布声明（如 `=2.0.0-rc.2`）。显式范围（如 `>=2.0.0-rc.12,<2.1`）也会保留。

递归检查也会发现独立的嵌套 Cargo 清单。若某些归档清单只是历史证据、并非当前要检查的包，可在父包的 metadata 中声明它们的相对目录：

```toml
[package.metadata.rs-infra-dependency]
exclude-projects = ["doc/performance-archive"]
```

每项会将对应目录及其子目录排除在递归 `check` 和 `sync` 之外；其他嵌套 Cargo 项目仍会纳入检查。路径必须相对于项目根目录，且不能越出该目录。

结果默认写为可用且排序稳定的 `conf/policy/baselines/<release>.txt`；输出文件名使用 `.toml` 时生成新格式：

```text
# package requirement
libc 0.2
num-bigint 0.4
serde 1.0
```

旧文本格式除注释外每一行只有两个字段：包名和 Cargo 版本要求。也可以使用 TOML 格式区分直接声明与解析依赖最低版本：

```toml
format = 3

[direct]
reqwest = "^0.13"
serde = "^1.0"

[resolved]
rustls = ">=0.23.45"
```

`[direct]` 检查 `Cargo.toml`；`[resolved]` 检查 workspace `Cargo.lock` 中出现的每个匹配版本。项目没有使用该包时通过。旧 `.txt` 基线继续兼容，并且只包含 direct 规则。

## 接入与检查

审核生成的基线后，在 `conf/policy/current.toml` 指定当前版本，并将对应文件
列入 `conf/manifest.json`。各项目通过更新脚本从本仓库 `main` 安装统一策略、
当前版本指针和相应基线：

```bash
./update-infra.sh --yes
```

安装后的 `.infra/dependency/policy.toml` 包含统一设置：

```toml
format = 3
internal-prefixes = ["qubit-"]
```

项目不能自行选择基线版本。检查器读取项目中的
`.infra/dependency/policy/current.toml` 和对应的版本文件；文件缺失或无效时
检查失败。报告会记录实际读取的版本及文件内容摘要。

检查和同步单个项目：

```bash
rs-infra-dependency --project . --recursive check
rs-infra-dependency --project . --recursive sync --dry-run
rs-infra-dependency --project . --recursive sync
```

若外部直接依赖未登记到基线，`check` 返回 `DP203`。所有已登记的依赖都必须匹配基线要求，包括内部依赖和使用别名的依赖（不匹配时返回 `DP202`）。只有与基线一致的预发布声明或显式范围可以使用 patch 位（否则返回 `DP205`）。`sync` 会同步普通、开发、构建及目标平台依赖表和 `[workspace.dependencies]` 中每一处符合条件的 crates.io 版本声明，保留 features 和成员的 `workspace = true` 条目。路径、Git、其他 registry 及来源覆盖声明保持原样。

当 TOML 基线包含 `[resolved]` 规则时，`check` 会使用
`cargo metadata --locked` 检查完整解析图。检查器不会修改已提交的
`Cargo.lock`。没有锁文件的库项目由 GitHub Action 自动生成临时锁文件；本地可以显式运行：

```bash
rs-infra-dependency --project . --recursive check --temporary-lockfile
```

临时 `Cargo.lock` 位于 workspace 根目录，检查结束后会删除。解析规则是最低版本要求，例如 `rustls >=0.23.45`；所有匹配版本都必须满足要求，未使用 `rustls` 的项目不受影响。

GitHub CI 中使用复用 Action：

```yaml
- uses: qubit-ltd/rs-infra-dependency/.github/actions/check@<工具提交SHA>
  with:
    project: .
    token: ${{ secrets.GITHUB_TOKEN }} # 仅私有策略仓库需要
```

## Patch 升级与边界

直接依赖基线管理统一声明。`num-bigint 0.4` 允许 Cargo 采用兼容的 `0.4.x` patch；选定的 resolved 规则只保护锁文件中的最低版本，不要求所有项目精确使用同一版本。提交 `Cargo.lock` 的应用在 patch 发布后，应沿用自己的升级验证流程：

```bash
cargo update
cargo test
```

升级 minor 或 major 必须有意进行：先改中心基线及
`conf/policy/current.toml`、`conf/manifest.json`，再在各项目运行
`update-infra.sh`、执行 `sync` 并验证。工具不会自动升级传递依赖，也不会
替代 Cargo 的解析器；它会逐一检查锁文件中的重复版本和其他目标平台条目。
`cargo audit` 继续负责发现尚未登记到基线的安全公告。

## 依赖盘点

仅需只读盘点多个项目时，运行：

```bash
rs-infra-dependency inventory --root /work/rust-common --format markdown
```

盘点结果是交互生成基线的依据，不是另一种策略格式。

## 测试

```bash
# 使用默认 feature 集运行测试
cargo test

# 使用项目声明的全部 feature 运行测试
cargo test --all-features

# 运行项目 CI 检查
./ci-check.sh

# 检查代码覆盖率
./coverage.sh
```

## 许可证

Copyright (c) 2025 - 2026. Haixing Hu. All rights reserved.

本项目基于 Apache License 2.0 授权。完整许可证文本请参阅
[LICENSE](LICENSE)。

## 贡献

欢迎贡献。请遵循 Rust API 指南，及时更新公共 API 文档与测试，并在提交
Pull Request 前运行 `./align-ci.sh`格式化代码，运行`./ci-check.sh`对齐CI要求。

## 作者

**Haixing Hu** - *Qubit Co. Ltd.*

仓库地址：[https://github.com/qubit-ltd/rs-infra-dependency](https://github.com/qubit-ltd/rs-infra-dependency)
