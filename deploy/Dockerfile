FROM oven/bun:1-alpine AS web
WORKDIR /web
COPY web/package.json web/bun.lock ./
RUN bun install --frozen-lockfile
COPY web ./
RUN bun vite-build.js

# Alpine builds are statically linked against musl.
FROM rust:1-alpine AS build
RUN apk add --no-cache build-base cmake perl
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates crates
COPY --from=web /web/build web/build
RUN cargo build --release --locked

# The agent for the other processor, so that one server can install it on both.
FROM rust:1-alpine AS cross
RUN apk add --no-cache build-base cmake perl zig cargo-zigbuild
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates crates
RUN case $(uname -m) in x86_64) arch=aarch64 ;; *) arch=x86_64 ;; esac \
 && rustup target add $arch-unknown-linux-musl \
 && cargo zigbuild --release --locked -p lightmon-agent --target $arch-unknown-linux-musl \
 && install -D target/$arch-unknown-linux-musl/release/lightmon-agent /out/$arch/lightmon-agent

# What /install.sh downloads: the same files as in a release archive.
FROM alpine:3 AS agents
COPY --from=cross /out /out
COPY --from=build /src/target/release/lightmon-agent /native/
COPY deploy/install.sh deploy/agent.toml deploy/lightmon-agent.service deploy/lightmon-probe.service deploy/lightmon-probe.timer LICENSE /files/
RUN mv /native /out/$(uname -m) && mkdir /agents && cd /out && for arch in *; do \
   mkdir -p /pack/$arch/lightmon-agent && cp /files/* $arch/lightmon-agent /pack/$arch/lightmon-agent/ \
   && tar -C /pack/$arch -czf /agents/lightmon-agent-$arch.tar.gz lightmon-agent || exit 1; done

FROM alpine:3 AS server
COPY --from=build /src/target/release/lightmon-server /usr/local/bin/
COPY --from=agents /agents /usr/local/share/lightmon
# pg_dump and pg_restore for backups; reads databases of this version and older.
RUN apk upgrade --no-cache && apk add --no-cache ca-certificates postgresql18-client
RUN adduser -D -u 10001 lightmon && install -d -o lightmon /var/lib/lightmon
USER lightmon
ENV LIGHTMON_KEY_FILE=/var/lib/lightmon/server.key LIGHTMON_LISTEN=0.0.0.0:8080 LIGHTMON_BACKUP_DIR=/var/lib/lightmon/backups
ENTRYPOINT ["lightmon-server"]

FROM alpine:3 AS agent
COPY --from=build /src/target/release/lightmon-agent /usr/local/bin/
RUN apk upgrade --no-cache && apk add --no-cache ca-certificates && adduser -D -u 10001 lightmon && install -d -o lightmon /var/lib/lightmon
# Lets it ping where the kernel does not let every user, if the container may (NET_RAW).
RUN apk add --no-cache --virtual setcap libcap-setcap && setcap cap_net_raw+p /usr/local/bin/lightmon-agent && apk del setcap
USER lightmon
ENTRYPOINT ["lightmon-agent"]
