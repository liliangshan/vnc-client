#!/bin/bash
# macOS e2e 测试：仅连接此脚本创建的本机临时容器，不复用真实的 SSH 身份。
set -euo pipefail
cd "$(dirname "$0")/.."
umask 077
unset SSH_AUTH_SOCK SSH_AGENT_PID SSH_ASKPASS SSH_ASKPASS_REQUIRE
case "${DOCKER_HOST:-$(docker context inspect --format '{{.Endpoints.docker.Host}}')}" in
  unix://*) ;;
  *) echo 'Local Docker socket required' >&2; exit 1;;
esac
if [[ -n ${DOCKER_CONTEXT:-} ]]; then echo 'Unset DOCKER_CONTEXT for local tests' >&2; exit 1; fi
docker image inspect vnc-client-terminal-env >/dev/null
bin=src-tauri/target/debug/vnc-client
if ! grep -aq 'VNC_E2E_TERMINAL' "$bin"; then echo 'Build the macOS e2e client first' >&2; exit 1; fi
mkdir -p .LLSOAI
export VNC_E2E_TERMINAL=1
unset VNC_E2E_P1 VNC_E2E_MULTI VNC_E2E_STRESS VNC_E2E_FILES VNC_E2E_IDLE VNC_TEST_DESKTOP VNC_SECOND_DESKTOP
second_sftp=yes
second_pty=no
for option in "$@"; do
  case $option in
    --p1) export VNC_E2E_P1=1;;
    --idle) export VNC_E2E_IDLE=1800;;
    --idle-short) export VNC_E2E_IDLE=35;;
    --files) export VNC_E2E_FILES=1; second_pty=yes; second_sftp=no;;
    --multi) export VNC_E2E_MULTI=1; second_pty=yes;;
    --stress) export VNC_E2E_STRESS=1;;
    *) echo 'Usage: smoke-terminal.sh [--multi [--stress] | --stress | --files | --idle | --idle-short | --p1]' >&2; exit 1;;
  esac
done
if [[ -n ${VNC_E2E_P1:-} && $# != 1 ]]; then exit 1; fi
if [[ -n ${VNC_E2E_FILES:-} && -n ${VNC_E2E_MULTI:-}${VNC_E2E_STRESS:-} ]]; then exit 1; fi
if [[ -n ${VNC_E2E_IDLE:-} && -n ${VNC_E2E_MULTI:-}${VNC_E2E_STRESS:-}${VNC_E2E_FILES:-} ]]; then exit 1; fi
VNC_E2E_CONFIG=$(mktemp -d "$PWD/.LLSOAI/ssh-test.XXXXXX")
export VNC_E2E_CONFIG VNC_E2E_DOWNLOADS="$VNC_E2E_CONFIG/downloads"
mkdir "$VNC_E2E_DOWNLOADS"
echo "Test run: ${VNC_E2E_CONFIG##*/}"
if [[ -n ${VNC_E2E_FILES:-}${VNC_E2E_P1:-} ]]; then
  mkdir -p "$VNC_E2E_CONFIG/资料/内容" "$VNC_E2E_CONFIG/资料/空目录"
  printf '跨标签传输测试\n' > "$VNC_E2E_CONFIG/资料/说明.txt"
  dd if=/dev/urandom of="$VNC_E2E_CONFIG/资料/内容/样本.bin" bs=1048576 count=2 2>/dev/null
  mkfile -n 512m "$VNC_E2E_CONFIG/cancel.bin"
fi
first='' second='' agent='' watcher=''
cleanup() {
  if [[ -n $watcher ]]; then kill "$watcher" 2>/dev/null || true; wait "$watcher" 2>/dev/null || true; fi
  if [[ -n $agent ]]; then kill "$agent" 2>/dev/null || true; fi
  if [[ -n ${VNC_E2E_IDLE:-} && -n $first ]]; then docker unpause "$first" >/dev/null 2>&1 || true; fi
  for id in "$first" "$second"; do
    if [[ -n $id ]]; then docker stop --timeout 1 "$id" >/dev/null 2>&1 || true; fi
  done
  if [[ $VNC_E2E_CONFIG == "$PWD"/.LLSOAI/ssh-test.* ]]; then
    rm -f "$VNC_E2E_CONFIG"/{fixture,fixture.pub,askpass,agent.sock}
    if [[ -f $VNC_E2E_CONFIG/test.keychain-db ]]; then security delete-keychain "$VNC_E2E_CONFIG/test.keychain-db"; fi
  fi
}
trap cleanup EXIT
VNC_TEST_SSH=$(openssl rand -hex 16)
VNC_SECOND_SSH=$(openssl rand -hex 16)
export VNC_TEST_SSH VNC_SECOND_SSH
export SSH_AUTH_SOCK="$VNC_E2E_CONFIG/agent.sock"
ssh-agent -D -a "$SSH_AUTH_SOCK" >/dev/null 2>&1 &
agent=$!
printf '%s\n' '#!/bin/sh' 'printf "%s\n" "$VNC_TEST_SSH"' > "$VNC_E2E_CONFIG/askpass"
chmod 700 "$VNC_E2E_CONFIG/askpass"
export SSH_ASKPASS="$VNC_E2E_CONFIG/askpass" SSH_ASKPASS_REQUIRE=force
ssh-keygen -q -t ed25519 -C fixture -f "$VNC_E2E_CONFIG/fixture" </dev/null
[[ -S $SSH_AUTH_SOCK ]] && kill -0 "$agent" || exit 1
ssh-add -q "$VNC_E2E_CONFIG/fixture" </dev/null
unset SSH_ASKPASS SSH_ASKPASS_REQUIRE
start() {
  local cid requested attempt
  for attempt in 1 2 3; do
    requested=$(python3 -I -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1])')
    cid=$(docker run -d --rm --pull=never -p "127.0.0.1:$requested:22" -e VNC_TEST_SSH -e "TEST_DETAIL=${VNC_E2E_P1:-}" -e "TEST_PTY=$1" -e "TEST_SFTP=$2" \
      -v "$PWD/scripts/terminal-env/start.sh:/start.sh:ro" \
      -v "$VNC_E2E_CONFIG/fixture.pub:/fixture.pub:ro" vnc-client-terminal-env) || continue
    if [[ $(port "$cid") == "$requested" ]]; then echo "$cid"; return 0; fi
    docker stop --timeout 1 "$cid" >/dev/null
  done
  return 1
}
port() {
  local binding
  binding=$(docker inspect --format '{{range (index .NetworkSettings.Ports "22/tcp")}}{{.HostIp}}:{{.HostPort}}{{end}}' "$1")
  [[ $binding =~ ^127\.0\.0\.1:([0-9]{1,5})$ ]] || return 1
  local port=${BASH_REMATCH[1]}
  (( port > 0 && port <= 65535 )) || return 1
  printf '%s' "$port"
}
first=$(start yes yes)
second=$(VNC_TEST_SSH="$VNC_SECOND_SSH" start "$second_pty" "$second_sftp")
for id in "$first" "$second"; do
  timeout 6 docker exec "$id" /bin/sh -ec 'until test -f /etc/ssh/sshd_config && grep -q ":0016 " /proc/net/tcp; do sleep .1; done
    test ! -e /usr/bin/Xtigervnc; test ! -e /usr/bin/Xorg; test -x /usr/bin/vim; test -x /usr/bin/top
    sshd -T | grep -q "^disableforwarding yes$"; sshd -T | grep -q "^allowtcpforwarding no$"'
done
if [[ -n ${VNC_E2E_FILES:-} ]]; then
  for id in "$first" "$second"; do
    docker exec -u tester "$id" /bin/sh -ec 'head -c 134217728 /dev/zero > /home/tester/shared.bin'
  done
fi
docker exec "$first" /usr/sbin/sshd -T | grep '^permittty yes$'
docker exec "$second" /usr/sbin/sshd -T | grep "^permittty $second_pty$"
VNC_TEST_PORT=$(port "$first"); VNC_SECOND_PORT=$(port "$second")
[[ $VNC_TEST_PORT != "$VNC_SECOND_PORT" ]]
fp() { docker exec "$1" ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub | awk '{print $2}'; }
VNC_TEST_FINGERPRINT=$(fp "$first"); VNC_SECOND_FINGERPRINT=$(fp "$second")
[[ $VNC_TEST_FINGERPRINT == SHA256:* && $VNC_SECOND_FINGERPRINT == SHA256:* && $VNC_TEST_FINGERPRINT != "$VNC_SECOND_FINGERPRINT" ]]
export VNC_TEST_PORT VNC_SECOND_PORT VNC_TEST_FINGERPRINT VNC_SECOND_FINGERPRINT
(
  if [[ -n ${VNC_E2E_P1:-} ]]; then exit 0; fi
  if [[ -n ${VNC_E2E_IDLE:-} ]]; then
    # Freeze this fixture's processes only. No transport close, host networking or firewall changes.
    for ((i=0;i<VNC_E2E_IDLE+65;i++)); do
      if [[ -f $VNC_E2E_CONFIG/pause ]]; then break; fi
      sleep 1
    done
    [[ -f $VNC_E2E_CONFIG/pause ]]
    docker pause "$first" >/dev/null
    [[ $(docker inspect -f '{{.State.Paused}}' "$first") == true ]]
    touch "$VNC_E2E_CONFIG/paused"
    for ((i=0;i<650;i++)); do
      if [[ -f $VNC_E2E_CONFIG/resume ]]; then break; fi
      sleep .1
    done
    docker unpause "$first" >/dev/null
    [[ -f $VNC_E2E_CONFIG/resume && $(fp "$first") == "$VNC_TEST_FINGERPRINT" && $(port "$first") == "$VNC_TEST_PORT" ]]
    touch "$VNC_E2E_CONFIG/resumed"
    exit 0
  fi
  for ((i=0;i<1700;i++)); do
    if [[ -n ${VNC_E2E_FILES:-} && -f $VNC_E2E_CONFIG/change ]]; then
      # Only the ephemeral B fixture: retain the current Shell, change the policy for new sessions.
      docker exec "$second" /bin/sh -ec 'set -e
        cfg=/etc/ssh/sshd_config
        ! grep -q "^Subsystem" "$cfg"
        text=$(grep -v "^PermitTTY" "$cfg")
        printf "%s\nPermitTTY no\nSubsystem sftp internal-sftp\n" "$text" > "$cfg"
        sshd -t; kill -HUP 1'
      sleep .4
      [[ $(fp "$second") == "$VNC_SECOND_FINGERPRINT" && $(port "$second") == "$VNC_SECOND_PORT" ]]
      docker exec "$second" sshd -T | grep '^permittty no$'
      touch "$VNC_E2E_CONFIG/changed"
      exit 0
    fi
    if [[ -n ${VNC_E2E_MULTI:-} && -f $VNC_E2E_CONFIG/interrupt ]]; then
      # Only restart B, the disposable container created above. Keep its host key and verify its mapping again.
      docker restart --timeout 1 "$second" >/dev/null
      timeout 6 docker exec "$second" /bin/sh -ec 'until grep -q ":0016 " /proc/net/tcp; do sleep .1; done'
      [[ $(fp "$second") == "$VNC_SECOND_FINGERPRINT" && $(port "$second") == "$VNC_SECOND_PORT" ]]
      touch "$VNC_E2E_CONFIG/restarted"
      exit 0
    fi
    if [[ -f $VNC_E2E_CONFIG/rotate ]]; then
      docker exec "$first" /bin/sh -ec 'printf "y\n" | ssh-keygen -q -t ed25519 -N "" -f /etc/ssh/ssh_host_ed25519_key >/dev/null; kill -HUP 1'
      sleep .4
      [[ $(fp "$first") != "$VNC_TEST_FINGERPRINT" && $(port "$first") == "$VNC_TEST_PORT" ]]
      touch "$VNC_E2E_CONFIG/rotated"
      exit 0
    fi
    sleep .1
  done
  exit 1
) &
watcher=$!
limit=$(( ${VNC_E2E_IDLE:-0} + 150 ))
timeout "${VNC_TEST_TIMEOUT:-$limit}" "$bin" 2>&1 | python3 -I scripts/check-smoke-log.py | awk '
  /^SMOKE terminal-[0-9]+: A08 idle verified / { idle=($6+0 >= ENVIRON["VNC_E2E_IDLE"]+0) }
  /^SMOKE terminal-[0-9]+: A08 no response detected / { expired=1 }
  /^SMOKE terminal-[0-9]+: A08 recovered$/ { recovered=1 }
  /^SMOKE close 0 window 0 1 false$/ { kept=1 }
  /^SMOKE close 1 window 0 1 true$/ { closed=1 }
  /P1 preference sync complete$/ { prefs=1 }
  /^SMOKE close 5 app 1 1 true$/ { quit=1 }
  /^PTY FLOW / {
    split($3,total,"="); split($4,peak,"="); split($5,left,"=");
    flow = (total[2]+0 >= 1048576 && peak[2]+0 > 0 && peak[2]+0 <= 524288 && left[2]+0 == 0)
  }
  /^SMOKE OK$/ { ok=1 }
  { print; fflush() }
  END {
    if (!ok) exit 1
    if (ENVIRON["VNC_E2E_P1"]) { if (!prefs || !kept || !closed) exit 1 }
    else if (ENVIRON["VNC_E2E_IDLE"]) { if (!idle || !expired || !recovered) exit 1 }
    else if (ENVIRON["VNC_E2E_FILES"] ? !quit : !flow) exit 1
  }
'
wait "$watcher"; watcher=''
for id in "$first" "$second"; do
  bad='subsystem .*sftp|direct-tcpip'
  if [[ -n ${VNC_E2E_FILES:-} ]]; then bad='direct-tcpip'; fi
  if [[ -n ${VNC_E2E_P1:-} && $id == "$second" ]]; then bad='direct-tcpip|pty-req|request (shell|exec)|starting session: (shell|command)'; fi
  if docker logs "$id" 2>&1 | grep -Ei "$bad" >/dev/null; then
    echo 'Unexpected channel or forwarding request'; exit 1
  fi
  timeout 5 docker exec "$id" /bin/sh -ec 'while grep -E ":0016 .* 01 " /proc/net/tcp /proc/net/tcp6 >/dev/null; do sleep .1; done'
done
if [[ -n ${VNC_E2E_P1:-} ]]; then
  diff -r "$VNC_E2E_CONFIG/资料" "$VNC_E2E_DOWNLOADS/资料"
  docker exec "$second" /bin/bash -ec 'test -f /home/tester/资料/说明.txt; shopt -s nullglob globstar dotglob; hits=(/home/tester/**/{cancel.bin,*.vncpart}); (( ${#hits[@]} == 0 ))'
  docker logs "$first" 2>&1 | grep -Ei 'pty-req' >/dev/null
  docker logs "$first" 2>&1 | grep -Ei 'request shell' >/dev/null
  docker logs "$second" 2>&1 | grep -Ei 'subsystem .*sftp' >/dev/null
  python3 -I - "$VNC_E2E_CONFIG" <<'PY'
import sys,json
from pathlib import Path
root=Path(sys.argv[1]); settings=json.loads((root/'terminal-preferences.json').read_text())
assert settings=={'theme':'light','fontSize':15}
assert json.loads((root/'hosts.json').read_text())==[]
assert json.loads((root/'known_hosts.json').read_text())=={}
PY
  echo 'P1: independent appearance only; A requested PTY/Shell, B SFTP only; round trip identical, no pending transfers or SSH connections'
elif [[ -n ${VNC_E2E_FILES:-} ]]; then
  diff -r "$VNC_E2E_CONFIG/资料" "$VNC_E2E_DOWNLOADS/资料"
  docker exec "$first" /bin/sh -ec 'test -f /home/tester/收件/资料/说明.txt; test ! -e /home/tester/资料; test ! -e "/home/tester/收件/资料 (2)"'
  docker exec "$second" /bin/sh -ec 'test ! -e /home/tester/资料; test ! -e /home/tester/收件'
  for id in "$first" "$second"; do
    docker exec "$id" /bin/bash -ec 'shopt -s nullglob globstar dotglob; hits=(/home/tester/**/{cancel.bin,*.vncpart}); (( ${#hits[@]} == 0 ))'
  done
  [[ ! -e "$VNC_E2E_DOWNLOADS/shared.bin" && ! -e "$VNC_E2E_DOWNLOADS/cancel.bin" && -z $(find "$VNC_E2E_DOWNLOADS" -name '*.vncpart' -print -quit) ]]
  echo 'A10 folder round trip identical; no misdelivery, canceled files or partials; SSH connections closed'
else
  echo 'SSH only: no SFTP, no TCP forwarding, all connections closed'
fi
