# Security

## Report a vulnerability

Please do not open a public issue. Report it privately on GitHub:
[Report a vulnerability](https://github.com/terdiam/lightmon/security/advisories/new).

Helpful to include: the version, what an attacker needs (network access, an account and
its role, a host with the agent), the steps, and what they gain. Leave out real tokens,
keys and data of your own hosts.

You get an answer in the advisory. Once a fix is released, the advisory is published and
names you, unless you prefer otherwise.

## Supported versions

Only the latest release gets fixes. lightmon is at an early stage.

## What is in scope

The server, the agent, the web page, `install.sh`, the Kubernetes manifests and the
published images. Known limits are described in the README under
[Security](README.md#security) and [Browser encryption](README.md#browser-encryption);
for example, access to the Docker socket is as good as root, and somebody who can change
the traffic can change the page's own code.
