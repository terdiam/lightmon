# Verification record

What was run for each stage, the result, and what is **not proven**. The rules are
in [CLAUDE.md](../CLAUDE.md). Host: Apple M1, OrbStack; the "test VM" is Debian 13
in QEMU ([deploy/test-vm](../deploy/test-vm)), all arm64 unless noted.

## Stage 3: second factors, passkeys, single sign-on

| Check | Result |
|---|---|
| TOTP, recovery codes, forced setup (tests, and in Chrome) | ok |
| Passkey registration and sign-in, Chrome virtual authenticator | ok |
| OIDC against a real Keycloak (`web/e2e/oidc.mjs`): admin group becomes admin, staff becomes viewer, no group refused, a local account with the same name is not taken over | ok |

Not proven: hardware security keys, Google or GitHub as provider (no account used).

## Stage 4: hardware

Compared in the test VM with the system's own tools:

| Value | Agent | Tool | |
|---|---|---|---|
| Memory total | 2067030016 | `free` 2067030016 | same |
| Memory used | 272277504 | `free` 273178624 | moves between readings |
| Disk size of `/` | 6249086976 | `df` 6249086976 | same |
| Pool size and use | 503316480 / 52619264 | `zpool list` the same | same |
| Inodes of `/` | 7.10% | `df -i` 8% (rounds up) | same |
| NVMe write, 400 MiB by `dd` | 41.9 MB/s over 10 s | 419 MB | same |
| Disk temperature and hours | 31 °C, 1 h; 50 °C, 0 h | `smartctl` the same | same |
| Array with one disk failed (`mdadm --fail`) | critical, 1 missing | `/proc/mdstat` | same |
| Mirror with one disk offline (`zpool offline`) | warning, DEGRADED | `zpool` | same |

Found and fixed here: disk use counted the space reserved for root; SATA disks
scanned as `scsi` had no attributes.

Not proven, tested with captured output only: fans, voltages and power sensors,
GPUs (NVIDIA, AMD, Intel), batteries, eMMC wear, ECC counters, IPMI, CPU throttling.
The VM has none of these. Try them on real hardware before relying on them.

## Stage 5: services, processes, ports, containers

| Check | Result |
|---|---|
| `systemctl stop nginx` (enabled) | "Running" to "Stopped", `service_ok` 1 to 0 within 30 s |
| Failed units | the same two as `systemctl --failed` |
| Containers: running, unhealthy, restarting, exited with 1 | same states as `docker ps`; CPU 95 to 104% next to 103.69% in `docker stats` |
| Listening ports with program names | the same six as `ss -lntup` |
| Secrets in command lines | 14 forms blanked in tests |
| Services and Containers pages, 1400 and 390 px, dark and light | no console errors, no sideways scroll |

Found and fixed here: a stopped service vanished from the list instead of showing
as stopped.

Not proven: Podman (same API and code path, only Docker was run).

## Stage 6: alerts

| Check | Result |
|---|---|
| Agent stopped in the VM | "Host sends no data" by email 3 min later, through a real SMTP server (Mailpit) |
| Agent started again | "Resolved" by email 85 s later |
| Seeded rules in the VM | fired for exactly the broken parts: md0, tank, two services, three containers |
| Five alerts at once | one message |
| Webhook | signature checked with an independent HMAC; redirects not followed; 500 is tried again (test) |
| Silence, daily and weekly maintenance, quiet hours, repeat, escalation, roles | tests |
| Add, test, change and delete channel, rule and maintenance in Chrome | `web/e2e/alerts.mjs`, `alerts-forms.mjs` |

Found and fixed here: alerts from before the first channel were never sent.

Not proven: real Telegram, Slack and Discord accounts (requests only checked in
tests), SMTP with STARTTLS or TLS and a password.

## Stage 7: backups

| Check | Result |
|---|---|
| Backup from the UI to disk and S3 (RustFS) | 16 MB in 2.5 s; both copies identical |
| Opened with the official `age` 1.4 program | a PostgreSQL dump |
| Restored into an empty database | samples per day the same; hosts, users, series, channels the same; nobody signed in |
| Server started on the restored database | signs in, shows the charts |
| Wrong key, half a file, database not empty | refused |
| Every table compared by hash | the same, except sessions (test) |
| S3 stopped | backup failed, "Backup failed" by email |

After a restore retention runs at once, so samples older than the limit go.

Not proven: Amazon S3 itself, files over 16 MB in parts, a database of many GB.

## Stage 8: nginx, Caddy, PHP-FPM, addresses

Real servers in the test VM, under load:

| Value | Agent | Counted by the server itself |
|---|---|---|
| nginx requests | 7.3/s | 256 in 36 s: 7.1/s |
| Caddy 2.6 requests | 2.9/s | 102 in 36 s: 2.8/s |
| Caddy errors, every second request a 502 | half | half |
| PHP-FPM with 5 processes and more requests | critical, "every process is busy" | 5 of 5 busy through `pm.status_listen` |
| Certificate of example.com | 62.17 days | `openssl`: ends Feb 22 23:53, the same |
| Expired, self-signed, 502, refused | failing, each with its reason | |

Found and fixed here: Caddy 2.6 leaves its own 502 answers out of its timings, so errors
read 0; a full PHP-FPM pool cannot answer its own status page, which is now an alert;
charts of values read once a minute were nearly empty.

Agent use: 8 MB of memory; 5% of one core in this VM, which emulates its CPU.

Not proven: Caddy 2.9 and newer, Red Hat's PHP-FPM layout (fixture only).

## Stage 9: logs

Known events written in the test VM and compared with the database:

| Check | Result |
|---|---|
| 24 SSH logins with unknown names | `ssh_failed_logins` 24; alert "Many failed SSH logins" fired and resolved |
| 10 failing requests (503) in nginx's access log | 10 lines, their `api_key` blanked |
| Passwords and tokens in journal, container and access log | none of them in the database |
| Server stopped 25 s, agent restarted meanwhile | 49 journal entries, 49 stored, each once |
| Rotation, `copytruncate`, restart, half a line | tests |
| Viewer without the host's group | sees none of its lines (test) |
| Search in 3 million lines (14 days, 50 hosts, 204 MB) | 13 to 140 ms; a text that is nowhere, over everything, 2.4 s |

Found and fixed here: "Show older lines" was undone by the live refresh; errors that a
service prints with its own level showed as information.

Not proven: Podman's logs, Apache's logs on a real server. An agent newer than its server
loses its log lines: update the server first.

## Stage 10: Kubernetes

A k3d cluster (k3s 1.35) with three nodes and test workloads, compared with `kubectl`:

| Check | Result |
|---|---|
| Pods, replicas, claims, pods per node | the same names and numbers |
| CPU and memory requests per node | the same as `kubectl describe node` |
| A pod that crashes, one over its memory limit, one that fits nowhere | each critical, with the reason |
| Log of the crashing pod, `BackOff` events | collected; its password and token are not in the database |
| A node stopped | "Kubernetes node not ready" and "Host sends no data" fired, resolved when it came back |
| A node added later | joined by itself with the cluster token |
| Agents redeployed | the same hosts, no duplicates |
| Rights of the service accounts | reads pods and the like and node stats; no Secrets, `exec`, proxy or pod logs through the API |
| Cluster token in the UI | shown once, listed, removed (browser test) |

Found and fixed here: container file systems counted as disks; a container that failed
counted as healthy between two restarts.

Not proven: clusters made with kubeadm (kubelet certificates that nobody signed),
managed clouds, more than three nodes.

## Stage 11: anomalies, release, whole system

| Check | Result |
|---|---|
| Patterns with a known answer (test): calm hour now busy, always busy hour, requests gone, two hours of history, a filling disk | found, silent, found, silent, found |
| A port opened in the test VM | found and mailed within 60 s; resolved, and mailed, after it closed |
| Load on a real machine while building | 8.8 found against 2.4 usual (the past weeks were made up) |
| "This is expected", sensitivity, alert settings | browser test; viewers and other groups refused (test) |
| Release archive in the test VM | checksum fits, wrong token refused, installed, sending within 45 s, updated |
| The x86_64 archive and images, under emulation | static, enrolled, sent data |
| `docker compose` as in the README, from nothing | server, agent and UI run, both as uid 10001 |
| Unencrypted requests to the running containers | refused: 400 and 415 |
| All tests on Linux (musl) as well as macOS | pass |
| Dependencies: `cargo deny`, `bun audit`; secrets: `gitleaks` | clean, with one exception below |
| Workflows | checked with `actionlint` |

**500 hosts**, each 100 values every 10 s, release build, everything on one laptop:

| | |
|---|---|
| Stored | 5,000 values a second in 50,000 series, none refused |
| Answer to an agent | 12 ms half, 36 ms 95%, 0.4 s worst |
| Server | 7% of one core, 12 MB of memory |
| Database | about a third of one core, 2 GB of memory |
| Pages, with 5 weeks of history | every request below 120 ms |

**Retention**, rows 1 to 400 days old, then the real jobs: raw up to 5 days left, one minute
up to 20, one hour up to 200, logs up to 10. The hour of day 40 still has its right value,
long after its raw rows are gone.

Found and fixed here: working out what is usual took 57 s with 500 hosts and the disk
forecast 30 s (now 3 s once an hour, and below 1 s); past anomalies were sorted oldest first;
images had an outdated busybox.

Known exception: `rsa` (RUSTSEC-2023-0071) comes with `openidconnect`. The flaw concerns
private keys; here it only checks signatures.

Not proven: a physical x86_64 machine; 500 hosts for days instead of minutes; real sensors, GPUs, batteries, S.M.A.R.T.
and IPMI, which were tested with captured output only.

## One `.env` per service, `deploy/up.sh`

| Check | Result |
|---|---|
| `.env` files written | mode 0600, same random password for database and server; a second run changes nothing |
| Only one of the two password files there | password reused, or refused with the reason |
| `up.sh docker`, from nothing, then with a token in `crates/agent/.env` | server, database and agent run; samples stored |
| `up.sh kubernetes` in a new k3d cluster, the same two steps | server, database, node agent and cluster agent run, both hosts have samples; the server key survives a new pod |
| `pg_dump` in the server pod, whose root is read-only | writes to the volume |
| `up.sh local`, `up.sh agent`, `bun run dev` (macOS) | samples stored; the dev server reaches the API |
| `.env` in the images or their build stage | none |
| Release manifests | images filled in, accepted by the cluster (dry run) |

Not proven: an Ingress with TLS in front of the server in Kubernetes, storage classes other
than k3d's, images pulled from a real registry.

## Agent install with one command, host groups

| Check | Result |
|---|---|
| `curl .../install.sh \| sh` over HTTPS on two Debian 13 machines with systemd, arm64 and x86_64 (OrbStack; x86_64 translated) | installed, service active as user `lightmon`, samples stored |
| Wrong token, not root, on macOS | refused, each with the reason |
| The same command without a token | updates the agent, which stays enrolled |
| Other names in `/install/...` | 404 (test and `curl`) |
| `http://` to another machine, `localhost.example.com`, `localhost@example.com` | refused by the agent (test) |
| Token in the browser | not in the page until "Show token"; copying gives the full command either way; a failed copy says so |
| 61 host groups | search, sorting, pages, host and user counts; add, delete, duplicate name refused |
| Wide and dark, narrow and light | looked at, no sideways scrolling |

Copying was checked with a stand-in for the browser's clipboard. Not proven: a physical
x86_64 machine; `http://localhost` with the server and the agent on one Linux machine.

## Settings submenu: host groups and tokens

| Check | Result |
|---|---|
| Token for a group, single use, reusable, expired, revoked (test, real enrollment requests) | host lands in the group; the second use, an expired and a revoked token get 401 |
| Token of a cluster | nodes keep their names, the cluster's own agent takes the name given |
| Validity below 5 minutes or above 10 years, unknown group, cluster without name or for single use | 422 |
| Viewers | 403 for tokens and group members |
| Tokens and the database of the version before, then this one with real agents in containers | old tokens still work with their old rules; the second use of a single one is refused; samples stored |
| Group members | hosts move out of their old group, unknown user changes nothing, saving a user keeps the groups |
| Browser: 61 groups, 40 hosts, 26 users; create, expiry on a date, revoke, filter, choose members, add a user | works, wide and narrow, dark and light |

Not proven: naming a cluster through the token with a real Kubernetes cluster; the test
sends the same request as its agent.

## Group icons, side panels and one layout for every page

| Check | Result |
|---|---|
| Group icon and colour (test) | stored and returned; markup, empty or unknown group refused with 422 and 404; viewers get 403 |
| Icons and colours named in the UI (test) | every one exists; unknown values from the server show the default |
| Contrast of the 7 group colours on their own tint | 4.3:1 or better, light and dark (computed) |
| Browser, 1600 px dark and 375 px light, all pages | tables and forms fill the width, no sideways page scroll |
| Panels: add and edit a user, group, rule, channel, maintenance; create a token | saved and listed; a taken name, a bad address and an end before the start are explained in the panel, which stays open |
| Settings arrow | folds and unfolds the pages under Settings, open by itself while one is in use |

## Users: delete, activate and change role from the table

| Check | Result |
|---|---|
| Deactivate, change role, delete (test) | sessions end at once; no sign-in while inactive or deleted; the new role applies |
| Delete yourself, a missing user, or as a viewer (test) | 422, 404, 403 |
| Browser: role, deactivate, activate, delete, and cancelling each | works; cancelling changes nothing |

## Vulnerabilities, security settings and fail2ban

Hosts were containers with old releases and the real agent, the data came from the real
OSV.dev and CISA. Compared on 2026-12-23 with Trivy, which uses its own database, by CVE
number, counting only those with an update:

| System | Trivy | lightmon | In both | Difference |
|---|---|---|---|---|
| Debian 12 (systemd, installed with `install.sh`) | 99 | 94 | 94 | the other 5 are notices without a CVE number |
| Ubuntu 24.04 | 188 | 187 | 187 | one that OSV.dev lists without an update |
| Alpine 3.18 | 17 | 17 | 17 | none |
| AlmaLinux 9.4 | 376 | 377 | 376 | one more here |
| Rocky Linux 9.3 | 417 | 389 | 379 | 38 only in Trivy: the three looked up (curl, libarchive, binutils) are not in Rocky's data on OSV.dev; 10 only here |
| Red Hat UBI 9.2, as a container image | 443 | 461 | 441 | 2 only in Trivy, 20 only here, not looked into |

| Check | Result |
|---|---|
| Order of versions, 2000 real pairs each | `dpkg` and `rpm`: no difference; `apk`: 7, all with forms packages do not use |
| Debian, those without an update | the 76 that Trivy has in addition are marked "unimportant" by Debian and left out on purpose |
| Source "download" and source "ask OSV.dev" | the same 1382 findings |
| Ubuntu's file (975 MB, release build) | 2 min 45 s in all, 365 MB of memory at most; unchanged data is not loaded again |
| Real SSH logins with a wrong password | fail2ban banned the address, and the page shows the same jail, counts and address as `fail2ban-client`, read under the restrictions of the systemd unit |
| fail2ban stopped | "Not running", and an alert after 10 minutes |
| The Docker image from `deploy/Dockerfile`, with all downloads and an agent updated by `install.sh` | the same 1382 findings, 366 MB of memory at most |
| Migration on a database with hosts (0014 undone, then run again) | applied, hosts kept |
| No internet | "cannot be reached", no numbers instead of zeros |
| Bad input (tests) | odd records, a file that is no zip, abandoned data, unknown source, viewers: refused or skipped |
| Alerts | "Vulnerability used in attacks" and "Critical vulnerability with an update" fired on the right hosts |
| Browser, 1400 px dark and light, 390 px | no console errors, no sideways page scroll |

Found and fixed here: OSV.dev still serves files for single releases, but has not updated
them since October 2024; the server uses the ones for whole distributions and refuses
data in which nothing changed for 60 days. On a new installation nothing after the first
list was fetched. Two CVEs of AlmaLinux were missed because of a title that looks like a module. On the network
used here, Google's cache for `storage.googleapis.com` never delivered whole files over IPv4,
which is all a container has; the server then takes `www.googleapis.com`.

On a real Ubuntu 24.04 server (x86_64, not a container), installed with the one-line command:
CPU, memory, disk, ports, packages, pending restart, SSH settings and the firewall (`ufw`
service active, firewall itself off) agree with the server's own tools, and no fix is
missing, as `apt list --upgradable` says. Two faults showed only there and are fixed, each
with a test: packages called `linux-firmware*` and `linux-base` were taken for old kernels
and left out (45 CVEs), and `dmesg.service`, a job of `Type=idle` that ends after the boot,
raised "Service not running".

Not proven: a real Red Hat Enterprise Linux host, Podman, a restart that is due after a
kernel update on a real machine (tested with files; one due to another package was seen),
a host whose firewall is on (tested with files), hundreds of hosts at once.

## Users page on a phone

The hidden "Actions" title of a table was placed outside the table's own scroll area and
widened the page. Fixed once in `Table.svelte`, for every table.

| Check | Result |
|---|---|
| `/users` at 390 px, three users with three groups each | sideways page scroll 550 px before, 0 after |
| 11 pages at 390, 820 and 1400 px, production build | no sideways page scroll, no console errors |
| Users table at 390 px | scrolls inside its frame up to the delete button, the page stays put |

Not proven: a real phone (headless Chrome only), the tables of a single host page.

## Before the first public release

The mockup at `/demo` and everything only it used are gone.

| Check | Result |
|---|---|
| 10 pages at 1400 px (dark, light) and 390 px, production build | no console errors, no sideways page scroll |
| Links in the side menu and the account menu | open their pages |
| `/demo` | "404 Not Found" |
| CI and release workflow on GitHub, tag `v0.1.0` | all jobs passed; release page and packages for both processors |
| Downloads and images without signing in | checksums fit, both images can be pulled |
| Published server image with the published agents, arm64 and x86_64 (translated) | both enrolled, samples stored; pages open without console errors |

Not proven: `install.sh` from the release archive on a real server, the release's Kubernetes
manifests in a cluster.

## Checks, latency and the local host

| Check | Result |
|---|---|
| `deploy/up.sh docker` from nothing (OrbStack, arm64) | database, server and agent start; the machine is a host in the group "Local" without a further step. Running it again enrolls nothing twice |
| Memory, disk `/`, number of processes, load, uptime against the VM's own `/proc`, `df` and `free` | agree |
| Rights of that agent | user 10001, no effective capabilities (`NET_RAW` only while it opens a ping socket), host files read-only, Docker's socket is there but closed to it |
| `web/e2e/checks.mjs`: checks added in a browser, answered by that agent | 200 is good, 404 and a closed port fail, certificate days of a public site, open port, ping with 0% and with 100% lost; edit and delete |
| Ping of 1.1.1.1 | 12 and 24 ms; `ping` from the same VM 11 to 62 ms, mean 23 ms |
| Web server stopped | "Failing" within a minute, alert after two |
| `install.sh` on Debian 12 with systemd, where users may not ping | allowed for the agent's group only, then pings answer; a range that a distribution set is left alone |
| Refused by the server | other schemes, a user or password in the address, ports out of range, host and group at once, no such host, more than 100, anybody but an admin |
| Refused by the agent | the same addresses again, whoever sends them; all of them with `remote_checks = false` |
| Agent of release 0.1.0 with this server | enrolls and sends as before |

Faults that only the real run showed, all fixed: the agent listed its container's processes
instead of the machine's; empty kernel filesystems were listed as disks; `install.sh` read
`/proc/sys` in a way that `dash` does not support; alerts for a deleted check stayed open for
five minutes.

Not proven: a Linux server with plain Docker as the machine under "Local" (OrbStack's VM
only), IPv6 pings to another machine, partial packet loss on a real line (only 0% and 100%),
100 checks on one host at once, the changed node agent in Kubernetes.

## History of checks, dials and charts on one moment

| Check | Result |
|---|---|
| Three agents, checks of a website, an API, a port and a ping; the web server stopped for a minute | bars turn amber for that stretch, 75% uptime, the same as `avg(check_ok)` in the raw samples |
| `web/e2e/history.mjs` in a browser | 30 bars for each check in all five ranges, a bar says what happened when pointed at, all 9 charts of a host show the same moment (within 10 s) |
| CPU and memory dials against the raw samples of the same minute | agree |
| Hosts, Checks and host pages: dark, light, 390 px | looked at; no console errors, no sideways scroll |
| Scope | a user sees only the hosts of their groups in both; another host answers 404, an unknown range 400 |
| 200 synthetic hosts, 1000 check results a minute | overview under 0.1 s, a day of check history 0.5 s |
| clippy 1.101, the version of CI | clean; the commit before this failed there on two lints that 1.100 does not have |

For the pictures, a few minutes of real readings were repeated over the hour before, in a
throwaway database.

Not proven: the pressure tiles (OrbStack's kernel reports no pressure), a real history of
weeks (the ranges 7d to 1y were only opened).

## Release 0.2.0

| Check | Result |
|---|---|
| CI and release workflow on GitHub, tag `v0.2.0` | all jobs passed; release page and packages for both processors |
| Downloads and images without signing in | checksums fit, both images can be pulled |
| Published server image with the published agents, arm64 and x86_64 (translated) | both enrolled into the group "Local"; port and ping checks answer; `web/e2e/history.mjs` passes |
| Server of 0.1.0 replaced by this one, before the tag, same database | data kept, the 0.1.0 agent goes on sending |

Not proven: `install.sh` from the release archive on a real server, the release's Kubernetes
manifests in a cluster.

## README with pictures

| Check | Result |
|---|---|
| Pictures | taken from the running UI with example hosts; most figures were written into a throwaway database, the vulnerabilities are real findings in old public images |
| README rendered by GitHub's API | dark, light and 390 px looked at; every anchor, file and picture resolves |
| Facts of the old README | a script compared the words of both: none lost but the reworded introduction |
| Top lists of the overview, now side by side on a line of their own | hosts and host page looked at in 390, 900 and 1360 px, no sideways scroll or console errors; `web/e2e/history.mjs`, `bun test` and `bun run build` pass |

The Rust checks were not run again, as no Rust code changed. Not proven: the page on
github.com itself, which was not published yet.

## Agent on a host without CA certificates

Debian `stable-slim` containers, arm64, which have none; server of the same day in Docker.

| Check | Result |
|---|---|
| Agent of 0.2.0, server at `http://` | does not start: "No CA certificates were loaded from the system" |
| This agent, server at `http://` | enrolls and sends; warns once in its log and names the package |
| This agent, server at `https://` | refuses and says to install `ca-certificates` |
| Containers through the Docker socket | 7 listed, as many as `docker ps -a` |
| Check of an `http://` address | answers 200 |
| Check of `https://example.com` | failing: "cannot tell if the certificate is valid"; certificates are never accepted unchecked |
| The same agent with a CA bundle | no warning, that check answers 200 and shows 59 days left |
| fmt, clippy 1.101, all Rust tests with a database, `bun test` | pass |

`good_bad_and_absent` failed once on macOS and then passed. It is not from this change: the
code before it failed 3 of 60 runs in the same way (reset instead of refused).

Not proven: x86_64, and a real minimal server instead of a container.
