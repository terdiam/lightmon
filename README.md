<div align="center">

<img src="docs/images/logo.svg" alt="" width="80" height="80">

# lightmon

**Self-hosted monitoring for Linux servers, containers and Kubernetes.**<br>
A small Rust agent on each host, a Rust server, and history in TimescaleDB.

[![CI](https://github.com/terdiam/lightmon/actions/workflows/ci.yml/badge.svg)](https://github.com/terdiam/lightmon/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/terdiam/lightmon)](https://github.com/terdiam/lightmon/releases)
[![Licence](https://img.shields.io/badge/licence-Apache--2.0-blue)](LICENSE)

[Features](#features) &nbsp;|&nbsp; [Screenshots](#screenshots) &nbsp;|&nbsp; [Run it](#run-it) &nbsp;|&nbsp; [Install the agent](#install-the-agent) &nbsp;|&nbsp; [Security](#security) &nbsp;|&nbsp; [Guides](#guides) &nbsp;|&nbsp; [Development](#development)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/hosts-dark.webp">
  <img src="docs/images/hosts-light.webp" alt="Hosts page: dials for disk, CPU, memory and network, the busiest hosts, and a table of six servers" width="100%">
</picture>

<sub>All pictures show a demo with example hosts and made-up figures. They follow your light or dark theme.</sub>

</div>

> [!NOTE]
> **Status: early.** What was tested, how, and what was not is in
> [docs/verification.md](docs/verification.md).

## Features

| | What you get |
| --- | --- |
| 📊 **Hosts** | CPU, memory, swap, disks, network, load and pressure, with dials for now and charts from one hour to one year |
| 🌐 **[Checks](#checks)** | HTTP, HTTPS, TCP port and ping, tried from the hosts you choose, with a history bar, uptime and certificate dates |
| 🔔 **[Alerts](#alerts)** | Ready-made rules, maintenance windows and quiet hours; email, Telegram, Slack, Discord and webhook |
| 📈 **[Anomalies](#anomalies)** | Unusual values, newly opened ports and disks that will soon be full, without writing a rule |
| 🛡️ **[Vulnerabilities](#vulnerabilities-and-fail2ban)** | CVEs in installed packages and container images, those used in attacks first; risky settings and fail2ban |
| 📜 **[Logs](#logs)** | Journal, web servers and containers in one search; the usual forms of secrets are blanked on the host |
| 📦 **Services and containers** | systemd services, processes, open ports, Docker and Podman |
| ☸️ **[Kubernetes](#kubernetes)** | Nodes, workloads, pods, volume claims and events, read-only and without access to Secrets |
| ⚙️ **[Web servers](#web-servers-and-php)** | nginx, Caddy and PHP-FPM, found by themselves |
| 🌡️ **Hardware** | Temperatures, fans, S.M.A.R.T., RAID, ZFS, batteries and GPUs, where the machine has them |
| 🔐 **[Accounts](#accounts)** | Three roles, access by host group, authenticator apps, passkeys, single sign-on, audit log |
| 💾 **[Backups](#backups)** | Daily and encrypted, on disk or in S3-compatible storage |

Several readings were only tested with captured output, among them GPUs, fans and batteries;
Podman was not run. The [verification record](docs/verification.md) lists them all.

### How it fits together

```mermaid
flowchart LR
  A["Agent on each Linux host"] -->|"HPKE inside HTTPS"| S["lightmon server"]
  K["Agents in Kubernetes"] -->|"HPKE inside HTTPS"| S
  B["Browser"] <-->|"HPKE inside HTTPS"| S
  S <--> D[("TimescaleDB")]
  S --> N["Email, Telegram, Slack, Discord, webhook"]
  S --> P["Encrypted backups"]
```

Agents only connect outwards: they open no ports and run no commands sent by the server.

## Screenshots

Click a title to open its picture.

<details>
<summary><b>One host</b>: readings, dials, trends and the busiest processes</summary>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/host-dark.webp">
  <img src="docs/images/host-light.webp" alt="Page of the host web-1 with its alerts, dials, pressure trends and top processes" width="100%">
</picture>

</details>

<details>
<summary><b>Checks</b>: what answers, since when, and how fast</summary>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/checks-dark.webp">
  <img src="docs/images/checks-light.webp" alt="Checks page: six addresses with history bars and uptime, one of them failing" width="100%">
</picture>

</details>

<details>
<summary><b>Alerts</b>: what needs somebody, and who has it</summary>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/alerts-dark.webp">
  <img src="docs/images/alerts-light.webp" alt="Alerts page: open alerts with buttons to acknowledge or silence them" width="100%">
</picture>

</details>

<details>
<summary><b>Security</b>: vulnerabilities, with the version that fixes them</summary>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/security-dark.webp">
  <img src="docs/images/security-light.webp" alt="Security page: a table of vulnerabilities with severity, installed version and fixed version" width="100%">
</picture>

</details>

<details>
<summary><b>Logs</b>: every host in one search</summary>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/logs-dark.webp">
  <img src="docs/images/logs-light.webp" alt="Logs page: a chart of lines over time above a list of log lines from several hosts" width="100%">
</picture>

</details>

## Run it

You need Docker with Compose. One script builds and starts everything:

```bash
git clone https://github.com/terdiam/lightmon.git && cd lightmon
```
```bash
deploy/up.sh docker
```
```bash
docker compose -f deploy/docker-compose.yml exec server lightmon-server create-admin admin
```

Open <http://localhost:8080> and sign in. The machine it runs on is already there as the
first host.

> [!IMPORTANT]
> The server speaks plain HTTP; put a TLS reverse proxy or an Ingress in front of it. The
> agent refuses `http://` to another machine unless `LIGHTMON_INSECURE_HTTP=1`.

<details>
<summary>What the first host shows, and what it does not</summary>

The machine it runs on is the first host, in the group "Local": an agent in a container reads
its files, processes and network, all read-only and without being root. It gets no access to
Docker's socket, as that would be as good as root, so containers and systemd services are not
listed; for those, [install the agent](#install-the-agent) on the machine instead. On a Mac
this is Docker's Linux VM, not macOS.

</details>

<details>
<summary>Settings: the <code>.env</code> files</summary>

Each service has its own `.env` file. The first run writes the files below from the
`.env.example` next to each, with a random database password; later runs leave them alone.
`deploy/up.sh env` only writes them. Git and Docker images leave `.env` files out.

| File | For |
| --- | --- |
| `deploy/db/.env` | database: password and name |
| `crates/server/.env` | server: database address, public address, single sign-on |
| `crates/agent/.env` | agent in Kubernetes or with cargo: server address, server key, token |
| `web/.env` | only `bun run dev`: where the server is |

Values are taken as they are: no quotes, no comments after a value. The database password
is in two files and is read only when the database is created. To change it later, change
it in the database (`ALTER USER postgres PASSWORD ...`) and in both files.

</details>

<details>
<summary>Kubernetes, or without Docker</summary>

| | Command |
| --- | --- |
| Docker | `deploy/up.sh docker` |
| Kubernetes | `deploy/up.sh kubernetes <context> <images> [version]`, images such as `ghcr.io/owner` |
| Local, with cargo | `deploy/up.sh local`; first admin: `deploy/up.sh local create-admin admin` |
| Agent, with cargo | `deploy/up.sh agent` |

Run the command again after changing a `.env` file. For agents in Kubernetes, or one with
cargo, create a token under Settings, Tokens (for a Kubernetes cluster if it runs in one), put
it and the server key into `crates/agent/.env`, and run the command again. In Kubernetes there
is one per node and one for the cluster.
Local data is separate from Docker's: another database, and the server key in `data/`.

</details>

<details>
<summary>Ready-made images</summary>

Each [release](https://github.com/terdiam/lightmon/releases) also comes as ready images for
x86_64 and arm64, `ghcr.io/terdiam/lightmon-server` and `ghcr.io/terdiam/lightmon-agent`. In
Kubernetes: `deploy/up.sh kubernetes <context> ghcr.io/terdiam 0.2.1`. `deploy/up.sh docker`
builds its own from the source.

</details>

## Install the agent

Under Settings, Tokens, create a token and run the command shown there on the host to
monitor (Linux with systemd, x86_64 or arm64):

```bash
curl -fsSL https://monitor.example.com/install.sh | sudo sh -s -- https://monitor.example.com <server-key> <token>
```

The script and the agent come from your lightmon server; the Docker image has the agent for
both processors. That needs the server's `https://` address. `http://localhost` works too,
only on the machine the server runs on. A server started with cargo has no agent to offer
unless `LIGHTMON_AGENT_DIR` names a folder with the archives.

<details>
<summary>Install from the release archive instead</summary>

Without the script, take `lightmon-agent-<version>-linux-<x86_64|aarch64>.tar.gz` from the
release, check it against `SHA256SUMS`, unpack it and run
`sudo ./install.sh <server> <server-key> <token>` in it.

</details>

<details>
<summary>Tokens</summary>

A token says which host group its hosts go to, how long it is valid, and whether it works
once or for any number of servers. The page lists every token with its state and lets you
revoke it. The token itself is shown only when it is made; the server keeps a hash.

</details>

<details>
<summary>What it needs and what it may do</summary>

The binary is static. For `https://` addresses, the server's included, the host needs CA
certificates (package `ca-certificates`), which minimal images leave out;
`smartctl`, `nvidia-smi`, `ipmitool`, `zpool` are used when they are there. The agent
runs as the user `lightmon`. A timer runs `lightmon-agent probe` as root for what only
root can read (disk health, which program owns a port); it takes no input and has no
network. Containers are only seen after `sudo usermod -aG docker lightmon`, which is
as good as root on that host.

</details>

<details>
<summary>Update or remove it</summary>

To update, update the server first, then run the command again with only the server's
address after `--`. To remove the agent: `systemctl disable --now lightmon-agent lightmon-probe.timer`, then
delete `/usr/local/bin/lightmon-agent`, `/etc/systemd/system/lightmon-*`,
`/etc/lightmon`, `/etc/sysctl.d/10-lightmon-ping.conf` and `/var/lib/lightmon`.

</details>

## Security

Found a vulnerability? See [SECURITY.md](SECURITY.md).

- Agent payloads and server replies are encrypted with HPKE (RFC 9180,
  X25519 / HKDF-SHA256 / AES-256-GCM) inside TLS, and authenticated with the
  agent's key. Replays and requests more than 5 minutes off are rejected, so
  keep NTP running.
- The agent opens no ports and runs no commands sent by the server.
- Admins can have hosts connect to addresses of their choice ([Checks](#checks)), also ones
  that only those hosts reach. The server learns whether one answers, how fast and with which
  status or error, never what it says. `remote_checks = false` in a host's `agent.toml`
  refuses that.
- Keep a copy of the server key (`LIGHTMON_KEY_FILE`) away from the server. Without
  it every agent has to enroll again, and channel secrets, the S3 secret and
  authenticator apps have to be set up again. Key rotation is not implemented yet.

### Accounts

- Roles: `admin` manages everything. `operator` reads, acknowledges alerts and plans
  maintenance; `viewer` only reads. Both see just the hosts in their groups; a host
  without a group is visible to admins only. Settings, Host groups, says which hosts and users
  are in a group, and gives it an icon and a colour.
- Passwords need 12 characters (Argon2id). Five wrong ones lock the account for
  15 minutes. Sessions last 12 hours.
- Locked out or lost your second factor: run `create-admin <name>` again. It
  resets the password, the lock, the authenticator app and the passkeys.

### Second factors and passkeys

Each user turns these on under Settings: an authenticator app (TOTP, with ten
one-time recovery codes) and passkeys. Admins can require a second factor per
role and reset someone else's. Authenticator secrets are encrypted in the
database with a key derived from the server key.

Passkeys need `LIGHTMON_PUBLIC_URL`, the address people open, such as
`https://monitor.example.com` (`http://localhost:8080` for testing). They are
bound to that host name: change it and every passkey has to be added again.

### Single sign-on

Any OpenID Connect provider (Keycloak, Authentik, Google, Entra ID). GitHub
sign-in is OAuth only, not OpenID Connect: put it behind Keycloak or Authentik.

<details>
<summary>Set it up</summary>

Register `<public URL>/api/auth/oidc/callback` as the redirect URI, then set in
`crates/server/.env`:

| Variable | Meaning |
| --- | --- |
| `LIGHTMON_PUBLIC_URL` | required |
| `LIGHTMON_OIDC_ISSUER` | the provider's issuer URL; turns single sign-on on |
| `LIGHTMON_OIDC_CLIENT_ID` | required |
| `LIGHTMON_OIDC_CLIENT_SECRET` or `..._SECRET_FILE` | for confidential clients |
| `LIGHTMON_OIDC_NAME` | shown on the button |
| `LIGHTMON_OIDC_ROLE_CLAIM` | ID token claim with groups or roles, default `groups` |
| `LIGHTMON_OIDC_ADMIN`, `..._OPERATOR`, `..._VIEWER` | claim value that grants each role |
| `LIGHTMON_OIDC_DEFAULT_ROLE` | role when nothing matches; unset refuses the sign-in |

The role follows the provider at every sign-in, and MFA is the provider's job.
An account is never linked to a local one by name. Removing someone at the
provider does not end a session already open; disable the user here for that.

</details>

### Browser encryption

API requests and responses are HPKE-sealed inside TLS, so a proxy or CDN that
terminates TLS and logs bodies cannot read them. It does not stop one that can
*change* traffic: the server itself delivers the JavaScript and the public key,
and the session cookie is an ordinary HTTP header. TLS remains what protects you.
The page needs `https://` or `localhost`.

## Guides

[Checks](#checks) &nbsp;|&nbsp; [Web servers and PHP](#web-servers-and-php) &nbsp;|&nbsp; [Logs](#logs) &nbsp;|&nbsp; [Kubernetes](#kubernetes) &nbsp;|&nbsp; [Anomalies](#anomalies) &nbsp;|&nbsp; [Vulnerabilities and fail2ban](#vulnerabilities-and-fail2ban) &nbsp;|&nbsp; [Alerts](#alerts) &nbsp;|&nbsp; [Backups](#backups) &nbsp;|&nbsp; [Data retention](#data-retention)

### Checks

Under Checks, an admin adds addresses and says which hosts try them, once a minute: all, a
group, or one. A host connects by itself, so an address can be one that only it reaches, such
as `127.0.0.1:5432`.

| Type | Address | Good when |
| --- | --- | --- |
| HTTP or HTTPS | `https://example.com/health` | the answer is below 400 and the certificate valid; redirects are not followed |
| TCP port | `127.0.0.1:5432` | it accepts a connection |
| Ping | `192.168.1.1` | it replies; shows the average time and the share of 5 pings lost |

<details>
<summary>Alerts, latency to the server, and permission to ping</summary>

There are rules for an address that does not answer, a certificate that ends soon and lost
pings; others can watch the response time. Every host also measures how long it takes to
connect to the lightmon server (or the proxy in front of it), without any setup.
Agents of release 0.1.0 do neither: their checks stay at "Waiting" until you update them.

The kernel may forbid ordinary users to ping. `install.sh` allows it for the agent's group
only; elsewhere the check says so, and `net.ipv4.ping_group_range` is what to set.

</details>

### Web servers and PHP

nginx, Caddy and PHP-FPM are found by themselves once they offer figures:

- nginx: a page with `stub_status;`, open to 127.0.0.1 only.
- Caddy: `metrics` in the global options (`servers { metrics }` before 2.9).
- PHP-FPM: `pm.status_path = /status` in the pool, and access to its socket for the
  agent: `listen.acl_users = www-data,lightmon`. Set `pm.status_listen` as well, or
  the status page has to wait for a free process like any other request. The page need
  not be open in the web server.

Other places go into `/etc/lightmon/agent.toml`; see [deploy/agent.toml](deploy/agent.toml).
Addresses to check can be there too, for instance one with a password: that stays on the host.

### Logs

The agent sends the journal (which needs the group `systemd-journal` or `adm`), access and
error logs of nginx, Caddy and PHP-FPM, and container logs. Passwords, tokens, keys and card
numbers are blanked before a line leaves the host; that catches the usual forms, not every
secret somebody may print. `log_level` in `agent.toml` sets how much is sent, `off` for nothing.

### Kubernetes

The server itself can run there too: [deploy/kubernetes-server.yml](deploy/kubernetes-server.yml),
see [Run it](#run-it).

[deploy/kubernetes.yml](deploy/kubernetes.yml) runs one agent per node (host, pod usage,
pod logs, volume usage) and one for the cluster (nodes, workloads, pods, volume claims,
events). The cluster shows up as a host of its own. Under Settings, Tokens, create a
token for a Kubernetes cluster, give the cluster a name, and run the commands shown there;
later nodes join by themselves until the token expires or is revoked. Hosts that joined stay.

<details>
<summary>What it may do in the cluster, and kubeadm</summary>

What it may do: list nodes, pods, workloads, claims and events, and read its own node's
usage. No Secrets, no logs through the API, no exec. The node agent does run as root,
without capabilities, with the node's files mounted read-only: pod logs belong to root.
Whoever controls that image can read the node's disk.

Kubelets of kubeadm clusters have certificates that nobody signed unless
`serverTLSBootstrap` is on; the manifest says what to do.

</details>

### Anomalies

Without any rule, the server looks every minute for:

- values unlike the same hour of the last five weeks (median and median deviation).
  With less than two weeks of history it compares with the last 24 hours, and after a
  new host's first six hours or so. CPU, memory, load, network, disk latency,
  temperature, web requests, response times, errors in the logs, failed SSH logins;
- ports open to other machines that were not there in the host's first hour;
- disks that will be full within 14 days if they go on growing as in the last week.

Critical ones become alerts after five minutes; Alerts, Delivery sets which and where
to. "This is expected" teaches it: a port is known from then on, a value has to go
further than that one for four weeks. Sensitivity is on the Anomalies page.

### Vulnerabilities and fail2ban

The agent sends the list of installed packages (dpkg, apk, rpm), also of the images of
running containers when it may use the Docker socket. The server compares it with the
advisories of the distribution, marks what CISA lists as used in attacks, and shows it on
the Security page. Settings, Vulnerability data, says where the advisories come from:

- **Download** (default): once a day all data of the distributions in use, from OSV.dev.
  Nothing about your hosts leaves the server. Ubuntu's file is about 1 GB, the others are
  below 100 MB; the server needs that much room in `/tmp`.
- **Ask OSV.dev**: less traffic, but names and versions of the installed packages go to
  Google's API.
- **Off**.

<details>
<summary>Addresses it needs, systems it covers, and fail2ban</summary>

Outgoing HTTPS is needed to `osv-vulnerabilities.storage.googleapis.com` or, when that
fails, `www.googleapis.com` (download), `api.osv.dev` (ask), and `www.cisa.gov`.

Covered: Debian, Ubuntu, Alpine, Rocky Linux, AlmaLinux, Red Hat Enterprise Linux. Other
distributions show "no CVE data". Not covered: packages of npm, pip and the like, programs
installed by hand, and the images on Kubernetes nodes. Images based on RPM can only be read
where the host has the `rpm` program. Rocky Linux publishes fewer advisories than Red Hat.

The page also shows settings that make a host easy to break into (SSH as root or with
passwords, firewall, automatic updates, a restart that is due) and what fail2ban does:
jails, failed attempts, banned addresses. lightmon only watches and never changes a host.
SSH and fail2ban are read by the `lightmon-probe` timer, as only root may ask them.

</details>

### Alerts

Rules, maintenance windows, channels and quiet hours are under Alerts. A new server
starts with rules for hosts without data, full disks, busy CPU and memory, failing
disks, RAID and ZFS, sensors, services and containers, vulnerabilities used in attacks,
critical ones that have an update, and fail2ban when it stops. An alert fires once a problem
has lasted the rule's time, and is over one minute after the problem is.

Channels: email (SMTP), Telegram, Slack, Discord, webhook. Messages wait in the
database and are tried again for a while when a channel is down.

<details>
<summary>Check the signature of a webhook</summary>

A webhook gets a JSON `POST`. With a secret set, check it: `X-Lightmon-Signature` is
the hex HMAC-SHA256 of `<X-Lightmon-Timestamp>.<body>`. Refuse old timestamps.

</details>

### Backups

Under Settings, create a backup key and turn backups on. Every day the server runs
`pg_dump`, encrypts it with [age](https://age-encryption.org) and keeps it in
`LIGHTMON_BACKUP_DIR` (default `data/backups`), in S3-compatible storage, or both.
A failed backup is an alert. Without the Docker image, install the PostgreSQL client
programs, of the database's version or newer.

Keep the backup key and the server key somewhere else. The server cannot read its own
backups, so a lost backup key makes them worthless.

<details>
<summary>Restore a backup</summary>

To restore, create an empty database with the **same TimescaleDB version** (it is in
the file name, after `ts`) and run:

```bash
DATABASE_URL=postgres://... lightmon-server restore lightmon-....dump.age lightmon-backup-key.txt
```

Then start the server with the old server key. Everybody has to sign in again. A
standard `age` program (1.3 or newer) can also decrypt the file into a normal dump.

</details>

### Data retention

| Data | Kept |
|---|---|
| raw samples (every 10 s) | 7 days, compressed after 1 day |
| 1 minute rollup | 30 days |
| 1 hour rollup | 365 days |

Admins can change these under Settings.

Compression, continuous aggregates and retention policies are TimescaleDB
Community (TSL) features: fine to self-host, not to offer as a database service.

## Development

```bash
cd web && bun install && bun run build
```
```bash
cargo test
```

The UI is embedded in the server binary from `web/build`. For UI work run
`bun run dev` in `web/` next to `deploy/up.sh local`.

Build profiles keep `target/` small: about 2.5 GB with all tests built. Cargo never
removes old results, so a day of heavy editing can reach 10 GB; run `cargo clean` then.
```bash
DATABASE_URL=postgres://postgres:test@127.0.0.1:5432/postgres cargo test -p lightmon-server -- --ignored
```

`crates/server/examples/load.rs` pretends to be hundreds of hosts.

A release: set the version in `Cargo.toml`, then push the tag `v<version>`. GitHub
Actions runs the checks, then builds images and static binaries for x86_64 and arm64.
`deploy/release.sh build v<version> x86_64 <image prefix>` does the same by hand.

## Licence

[Apache-2.0](LICENSE)
