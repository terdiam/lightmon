#!/bin/sh
# Installs the agent from this folder as a systemd service, or updates it.
#   sudo ./install.sh <server url> <server key> <token>
#   sudo ./install.sh                                     (update)
set -eu
cd "$(dirname "$0")"
fail() { echo "install: $*" >&2; exit 1; }

[ "$(id -u)" = 0 ] || fail "run it as root"
[ -d /run/systemd/system ] || fail "needs systemd"
[ $# = 0 ] || [ $# = 3 ] || fail "usage: install.sh <server url> <server key> <token>"
state=/var/lib/lightmon
[ $# = 3 ] || [ -f $state/agent.json ] || fail "not enrolled yet: give the server url, its key and a token"
./lightmon-agent --version >/dev/null || fail "this binary does not run here: wrong processor?"

id lightmon >/dev/null 2>&1 || useradd --system --user-group --home-dir $state --no-create-home --shell /usr/sbin/nologin lightmon
# To read the journal and web server logs.
for group in systemd-journal adm; do
	if getent group $group >/dev/null; then usermod -aG $group lightmon; fi
done
# To ping: nobody may by default, so let this one group. The number keeps it from
# overruling a distribution that allows more.
ping=/proc/sys/net/ipv4/ping_group_range
# Not `read`: dash asks for one byte at a time, which files in /proc/sys do not answer.
range=$(cat $ping 2>/dev/null || echo 0 0)
if [ "${range%%[!0-9]*}" -gt "${range##*[!0-9]}" ]; then
	group=$(id -g lightmon)
	echo "net.ipv4.ping_group_range = $group $group" >/etc/sysctl.d/10-lightmon-ping.conf
	echo "$group $group" >$ping || echo "install: the agent cannot ping on this host" >&2
fi
install -d -o lightmon -g lightmon -m 700 $state
install -d /etc/lightmon
[ -f /etc/lightmon/agent.toml ] || install -m 644 agent.toml /etc/lightmon/
# Renamed into place: a running program cannot be written to.
install -m 755 lightmon-agent /usr/local/bin/lightmon-agent.new
mv /usr/local/bin/lightmon-agent.new /usr/local/bin/lightmon-agent
install -m 644 lightmon-agent.service lightmon-probe.service lightmon-probe.timer /etc/systemd/system/

if [ $# = 3 ]; then
	runuser -u lightmon -- /usr/local/bin/lightmon-agent enroll "$1" "$2" "$3" || fail "could not enroll"
fi
systemctl daemon-reload
systemctl enable -q --now lightmon-probe.timer lightmon-agent
systemctl restart lightmon-agent
sleep 2
systemctl is-active -q lightmon-agent || fail "the agent does not stay up: journalctl -u lightmon-agent"
echo "The agent runs. Settings: /etc/lightmon/agent.toml; what it says: journalctl -u lightmon-agent"
echo "Containers are only seen if you allow it, which is as good as root: usermod -aG docker lightmon"
