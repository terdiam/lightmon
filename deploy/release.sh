#!/bin/sh
# What the release workflow runs; works on any machine with Docker.
#   release.sh build v0.1.0 x86_64 ghcr.io/owner [amd64]   images and dist/*.tar.gz
#   release.sh finish v0.1.0 ghcr.io/owner                 manifest and checksums
set -eu
cd "$(dirname "$0")/.."
version=${2#v}
grep -q "^version = \"$version\"" Cargo.toml || { echo "release: Cargo.toml has another version than $2" >&2; exit 1; }
mkdir -p dist

case $1 in
build)
	name=lightmon-agent-$version-linux-$3
	for part in server agent; do
		docker build -f deploy/Dockerfile --target "$part" -t "$4/lightmon-$part:$version${5:+-$5}" .
	done
	work=$(mktemp -d)
	trap 'rm -rf "$work"' EXIT
	mkdir "$work/$name"
	container=$(docker create "$4/lightmon-agent:$version${5:+-$5}")
	docker cp "$container:/usr/local/bin/lightmon-agent" "$work/$name/"
	docker rm "$container" >/dev/null
	cp deploy/install.sh deploy/agent.toml deploy/lightmon-agent.service deploy/lightmon-probe.service \
		deploy/lightmon-probe.timer LICENSE "$work/$name/"
	tar -C "$work" -czf "dist/$name.tar.gz" "$name"
	;;
finish)
	for file in kubernetes.yml kubernetes-server.yml; do
		sed "s|ghcr.io/OWNER/\(lightmon-[a-z]*\):latest|$3/\1:$version|; /Replace OWNER/d" "deploy/$file" >"dist/$file"
	done
	(cd dist && rm -f SHA256SUMS && sha256sum -- * >SHA256SUMS.new && mv SHA256SUMS.new SHA256SUMS)
	;;
*) exit 2 ;;
esac
