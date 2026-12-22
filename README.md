<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo-runsite-dark.svg">
    <img src="assets/logo-runsite.svg" alt="Runsite" width="220" />
  </picture>
</p>

<h1 align="center">Runsite CLI</h1>

<p align="center">
  Deploy and manage your Runsite services from the terminal — web services,
  deployments, logs and environment variables, scriptable from any CI.
</p>

<p align="center">
  <a href="https://runsite.app">runsite.app</a> ·
  <a href="https://docs.runsite.app">Documentation</a> ·
  <a href="https://docs.runsite.app/cli/overview/">CLI Docs</a> ·
  <a href="https://docs.runsite.app/api-reference/public-api/">API Reference</a>
</p>

<p align="center">
  <a href="https://github.com/runsite-platform/runsite-cli/releases/latest"><img src="https://img.shields.io/github/v/release/runsite-platform/runsite-cli?color=8B5CF6" alt="Latest release" /></a>
  <a href="https://github.com/runsite-platform/runsite-cli/actions/workflows/ci.yml"><img src="https://github.com/runsite-platform/runsite-cli/actions/workflows/ci.yml/badge.svg" alt="CI" /></a>
  <img src="https://img.shields.io/badge/built%20with-Rust-DEA584?logo=rust&logoColor=black" alt="Rust" />
  <img src="https://img.shields.io/badge/platform-Linux%20%C2%B7%20macOS%20%C2%B7%20Windows-4169E1" alt="Platforms" />
  <img src="https://img.shields.io/badge/license-MIT-green" alt="MIT" />
</p>

---

## What is the Runsite CLI?

`runsite` is a single static binary that talks to the [Runsite](https://runsite.app)
public API. It lets you trigger deployments, tail logs, manage environment variables
and switch between projects without leaving your shell — interactively on your
machine, or non-interactively in a CI pipeline with an API token.

## Install

**Linux / macOS:**

```bash
curl -fsSL https://runsite.app/install.sh | sh
```

**Windows (PowerShell):**

```powershell
irm https://runsite.app/install.ps1 | iex
```

The scripts detect your OS and architecture, download the matching binary from
GitHub Releases, verify its SHA-256 checksum, and install it
(`~/.local/bin/runsite` on Unix, `%LOCALAPPDATA%\runsite\bin\runsite.exe` on Windows).

| Variable | Purpose |
|---|---|
| `RUNSITE_VERSION` | Pin a release, e.g. `v0.1.0` (default: latest) |
| `RUNSITE_INSTALL_DIR` | Override the install directory |
| `RUNSITE_REPO` | Override the source repository |

Prebuilt targets: `x86_64`/`aarch64` Linux (musl, static), `x86_64`/`aarch64` macOS,
`x86_64` Windows.

### Update

```bash
runsite upgrade           # download the latest release, verify it and replace the binary
runsite upgrade --check   # only report whether a newer version exists
```

Once a day the CLI checks GitHub in the background and mentions a newer release on
stderr. The check is skipped in CI, with `--output json`, when stderr is not a terminal,
and when `RUNSITE_NO_UPDATE_CHECK=1` is set.

## Authenticate

```bash
runsite login                          # email + password, mints an API key
runsite login --token ak_live_...      # use a key created in the dashboard
```

`--token` is the path for accounts that sign in with Google or GitHub and have no
password. In CI, skip `login` entirely and set `RUNSITE_API_TOKEN=ak_live_...`.

## Interactive dashboard

Run `runsite` with no arguments (or `runsite ui`) to open a live dashboard of your
projects, services and databases, with metrics, deployments and logs for each one.

| Key | Action |
|---|---|
| `h` `j` `k` `l` / arrows | Move around |
| `/` | Filter the list, or search the logs |
| `D` · `R` · `S` | Deploy · restart · start/stop (asks to confirm) |
| `n` / `N` | Next / previous search match in logs |
| `w` · `g` / `G` | Wrap log lines · jump to top / follow the tail |
| `r` · `?` · `q` | Refresh · help · quit |

## Commands

| Group | Commands |
|---|---|
| **Auth** | `login [--token]` · `logout` · `whoami` |
| **Services** | `service list [--all]` · `service create` · `service status` · `service start\|stop\|restart` |
| **Deploys** | `deploy [service] [--watch]` — trigger a deployment; `--watch` streams the build logs and exits non-zero unless it goes live |
| **Deployments** | `deployments list [service] [--limit 10]` · `deployments rollback <id> [service]` |
| **Logs** | `logs [service] [--tail 100] [--follow]` — recent container logs, then new ones with `--follow` |
| **Metrics** | `metrics [service] [--period 1h]` — CPU, memory and instance count, with min/avg/max over the period |
| **Status** | `status [--all]` — every service and database; exits non-zero if one failed |
| **Folder link** | `link [service]` · `unlink` — commands run in a linked folder act on its service |
| **Env vars** | `env list` · `env set KEY=VALUE ... [--from-file .env]` · `env delete KEY` |
| **Databases** | `db list [--all]` · `db status <db>` · `db create <name> --plan <plan>` · `db start\|stop <db>` · `db connect <db> [--service <service>]` · `db delete <db>` |
| **Buckets** | `bucket list` · `bucket status <name>` · `bucket create <name> [--public]` · `bucket update <name> --public\|--private` · `bucket connect <name> [--service <service>]` · `bucket delete <name>` |
| **S3 keys** | `bucket keys list [bucket]` · `bucket keys create <bucket> [--read-only\|--allow-delete]` · `bucket keys delete <id>` |
| **Email** | `email list` · `email status <name>` · `email domains <name>` · `email verify <name> <domain>` · `email stats <name>` · `email connect <name> [--service <service>]` |
| **Disk files** | `disk ls [path]` · `disk download <remote> [local]` · `disk upload <local> <remote>` · `disk mkdir\|mv\|rm` — takes `--service`; `rm` needs an admin-scoped API key |
| **Projects** | `project list` · `project use [name\|id]` · `project unset` |
| **Billing** | `billing balance` · `billing usage` · `billing invoices [--download YYYY-MM]` · `billing limit [set <EUR>\|disable]` |
| **Context** | `context show` · `context set-url https://api.runsite.app` |
| **Remote** | `shell [service]` · `run [service] -- <command>` — needs an admin-scoped API key |
| **Shell** | `completions bash\|zsh\|fish` |
| **Update** | `upgrade [--check]` |

```bash
runsite service list
runsite service create api --repo https://github.com/me/api --port 3000 --env LOG_LEVEL=info
runsite deploy api --output json
runsite deployments list api
runsite deployments rollback 3f2a1b4c api
runsite env set api DATABASE_URL=postgres://... LOG_LEVEL=debug
runsite logs api --tail 200 --follow

runsite link api            # once, in the repository
runsite deploy --watch      # builds api, prints the build logs, fails if the deploy fails
runsite env set --from-file .env
runsite run -- python manage.py migrate

runsite bucket create my-uploads              # private unless --public is given
runsite bucket connect my-uploads --service api   # saves S3_* env vars on api
runsite bucket keys create my-uploads > .env.s3   # the secret is shown only once
runsite env set api --from-file .env.s3

runsite email domains shop-mail               # DNS records the domain still needs
runsite email verify shop-mail example.com    # checks them now
runsite email connect shop-mail --service api # saves EMAIL_API_KEY and EMAIL_API_URL on api

runsite metrics api --period 7d
runsite billing balance                       # money left, cost per day, days left
runsite billing usage                         # cost of each resource this month
runsite billing limit set 50                  # asks to confirm; --yes skips the prompt
runsite billing invoices --download 2026-11   # saves runsite-statement-2026-11.pdf
```

Every data command accepts `--output json` for scripting. The service argument is
optional: in a folder linked with `runsite link` it is the linked service, and
with a single service (or a single service in the selected project) the CLI
resolves it automatically.

`runsite shell` and `runsite run` open a process in the service's container, so
they need an API key with the `admin` scope; `runsite login` creates a `write`
key. Create an admin key in the dashboard and use `runsite login --token <key>`.
`runsite billing invoices` and changing the spending limit need an admin key too,
and so does deleting a bucket or an S3 key. The balance, the usage and the current limit can be read with any key that is not
limited to one project. The `email` commands need such a key too; email services
and their domains are added in the dashboard.

## Configuration

Config lives at `~/.config/runsite/config.toml` (`%APPDATA%\runsite` on Windows) and
holds one entry per profile:

```toml
current_profile = "default"

[profiles.default]
api_url = "https://api.runsite.app"
api_key = "ak_live_..."
current_project_id = "..."
```

Select a profile with `--profile staging` or `RUNSITE_PROFILE=staging`.
`RUNSITE_API_TOKEN` overrides the stored key.

## Repository layout

```
.
├── src/
│   ├── main.rs         # entry point
│   ├── cli.rs          # clap command definitions
│   ├── commands/       # one module per command group
│   ├── api/            # public API client, response types, log and shell WebSockets
│   ├── config/         # profile config file handling
│   └── output/         # table / JSON formatting
├── install/            # install.sh and install.ps1
└── .github/workflows/  # CI and multi-target release builds
```

## Build

**Requirements:** Rust 1.75+ — install via [rustup.rs](https://rustup.rs)

```bash
cargo build              # dev build
cargo build --release    # optimized (~4.5 MB binary)
# binary: target/release/runsite
```

### Cross-compile

Install [cross](https://github.com/cross-rs/cross) (requires Docker):

```bash
cargo install cross --git https://github.com/cross-rs/cross
cross build --release --target x86_64-unknown-linux-musl
cross build --release --target aarch64-unknown-linux-musl
```

### Release

Tag the repository; the `Release` workflow builds all five targets, generates
`SHA256SUMS.txt` and publishes a GitHub Release:

```bash
cargo set-version 0.2.0   # or edit Cargo.toml
git tag v0.2.0 && git push origin v0.2.0
```

## Documentation

- **CLI guide:** [docs.runsite.app/cli/overview](https://docs.runsite.app/cli/overview/)
- **Public API:** [docs.runsite.app/api-reference/public-api](https://docs.runsite.app/api-reference/public-api/)
- **All docs:** [docs.runsite.app](https://docs.runsite.app)
- **Dashboard:** [runsite.app](https://runsite.app)

## License

MIT — see [LICENSE](LICENSE).
