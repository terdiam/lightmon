#!/bin/sh
# Starts lightmon with the .env file of each service.
#   up.sh env                                        write the .env files that are missing
#   up.sh docker                                     database, server, and an agent for this machine
#   up.sh kubernetes <context> <images> [version]    the same; images such as ghcr.io/owner
#   up.sh local [server arguments]                   server with cargo, database in Docker
#   up.sh agent                                      agent with cargo
set -eu
cd "$(dirname "$0")/.."
fail() { echo "up: $*" >&2; exit 1; }

db=deploy/db/.env server=crates/server/.env agent=crates/agent/.env

value() { sed -n "s/^$2=//p" "$1"; }

# Not with `.`: the shell would read `$`, quotes and spaces its own way, Docker and kubectl do not.
load() {
	# shellcheck disable=SC2163 # the line is `name=value`
	while IFS= read -r line || [ -n "$line" ]; do
		case $line in \#*) ;; *=*) export "$line" ;; esac
	done <"$1"
}

write_env() (
	umask 077
	if [ -f $db ]; then
		password=$(value $db POSTGRES_PASSWORD)
	elif [ -f $server ]; then
		fail "$server exists but $db does not: write $db with the password from $server"
	else
		password=$(openssl rand -hex 24)
	fi
	for file in $db $server $agent web/.env; do
		[ -f "$file" ] && continue
		grep -q CHANGE_ME "$file.example" && case $password in
		'' | *[!A-Za-z0-9_-]*) fail "cannot copy the password in $db: write $file by hand" ;;
		esac
		sed "/^#/!s/CHANGE_ME/$password/" "$file.example" >"$file"
		echo "wrote $file"
	done
)

mode=${1:-}
[ $# = 0 ] || shift
case $mode in env | docker | kubernetes | local | agent) ;; *) sed -n '2,7s/^# *//p' "$0" >&2; exit 2 ;; esac
[ "$mode" != kubernetes ] || [ $# -ge 2 ] || fail "usage: up.sh kubernetes <context> <images> [version]"
write_env

case $mode in
docker)
	compose() { docker compose -f deploy/docker-compose.yml "$@"; }
	compose build
	compose up -d --wait db server
	# Once: this machine becomes a host in the group "Local".
	if ! compose run --rm -T --no-deps --entrypoint test agent -f /var/lib/lightmon/agent.json; then
		key=$(compose exec -T server lightmon-server pubkey)
		token=$(compose exec -T server lightmon-server token Local)
		compose run --rm -T --no-deps agent enroll http://127.0.0.1:8080 "$key" "$token"
	fi
	compose up -d
	echo "First start? docker compose -f deploy/docker-compose.yml exec server lightmon-server create-admin admin"
	;;
kubernetes)
	context=$1 images=$2 version=${3:-latest}
	k() { kubectl --context "$context" "$@"; }
	manifest() { sed "s|ghcr.io/OWNER/\(lightmon-[a-z]*\):latest|$images/\1:$version|" "$1" | k apply -f -; }
	secret() { k -n lightmon create secret generic "$1" --from-env-file="$2" --dry-run=client -o yaml | k apply -f -; }
	manifest deploy/kubernetes-server.yml
	secret lightmon-db $db
	secret lightmon-server $server
	# Running pods do not notice a changed Secret.
	k -n lightmon rollout restart deployment/server
	if [ -n "$(value $agent LIGHTMON_ENROLL_TOKEN)" ]; then
		secret lightmon-agent $agent
		manifest deploy/kubernetes.yml
	fi
	k -n lightmon rollout status deployment/server --timeout=5m
	echo "First start? kubectl --context $context -n lightmon exec -it deployment/server -- lightmon-server create-admin admin"
	echo "Open it:     kubectl --context $context -n lightmon port-forward service/server 8080"
	;;
local)
	load $server
	case $DATABASE_URL in
	*@db:5432/*)
		# A project of its own: the data belongs to another server key than Docker's.
		docker compose -p lightmon-local -f deploy/docker-compose.yml -f deploy/docker-compose.local.yml up -d --wait db
		DATABASE_URL=$(echo "$DATABASE_URL" | sed 's|@db:5432/|@127.0.0.1:55432/|')
		;;
	esac
	[ -d web/build ] || (cd web && bun install --frozen-lockfile && bun run build)
	export LIGHTMON_INSECURE_COOKIE=1
	exec cargo run -p lightmon-server -- "$@"
	;;
agent)
	load $agent
	LIGHTMON_SERVER_URL=$(echo "$LIGHTMON_SERVER_URL" | sed 's|//server:|//127.0.0.1:|')
	export LIGHTMON_STATE_DIR="${LIGHTMON_STATE_DIR:-data/agent}"
	exec cargo run -p lightmon-agent -- run
	;;
esac
