#!/bin/sh
# Downloads the agent from this lightmon server, then installs or updates it.
#   curl -fsSL <server>/install.sh | sudo sh -s -- <server> <server key> <token>
#   curl -fsSL <server>/install.sh | sudo sh -s -- <server>                        (update)
set -eu
fail() { echo "lightmon: $*" >&2; exit 1; }

# In a function, so that a download cut short runs nothing.
main() {
	[ $# = 1 ] || [ $# = 3 ] || fail "usage: sh -s -- <server> [<server key> <token>]"
	[ "$(uname -s)" = Linux ] || fail "the agent runs on Linux only; run this on the server to monitor"
	[ "$(id -u)" = 0 ] || fail "run it as root"
	case $(uname -m) in
	x86_64 | amd64) arch=x86_64 ;;
	aarch64 | arm64) arch=aarch64 ;;
	*) fail "there is no agent for $(uname -m)" ;;
	esac
	url=${1%/}
	shift
	# Not in /tmp, where programs may not be allowed to run.
	work=$(mktemp -d /usr/local/lightmon.XXXXXX)
	trap 'rm -rf "$work"' EXIT
	curl -fsSL "$url/install/$arch" -o "$work/agent.tar.gz" || fail "cannot download the agent for $arch from $url"
	tar -xzf "$work/agent.tar.gz" -C "$work"
	sh "$work/lightmon-agent/install.sh" ${1+"$url" "$@"}
}

main "$@"
