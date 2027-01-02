#!/bin/bash
# Use the local disposable SSH/TigerVNC fixture only.
set -euo pipefail
umask 077
unset VNC_E2E_PARALLEL
case "${1:-}" in
  '') ;;
  --parallel) export VNC_E2E_PARALLEL=1; echo 'A13 parallel regression: excludes foreground clipboard and fullscreen checks';;
  *) echo 'Usage: smoke.sh [--parallel]' >&2; exit 1;;
esac
unset VNC_E2E_P1 VNC_E2E_CONFIG VNC_E2E_TERMINAL VNC_E2E_FILES VNC_E2E_MULTI VNC_E2E_STRESS
case "${DOCKER_HOST:-$(docker context inspect --format '{{.Endpoints.docker.Host}}')}" in
  unix://*) ;;
  *) echo 'Local Docker socket required' >&2; exit 1;;
esac
[[ -z ${DOCKER_CONTEXT:-} ]] || exit 1
cd "$(dirname "$0")/.."
if ! grep -aq 'VNC_E2E_TERMINAL' src-tauri/target/debug/vnc-client; then echo 'Build the e2e client first' >&2; exit 1; fi
export VNC_TEST_SSH=$(openssl rand -hex 12)
export VNC_TEST_DESKTOP=$(openssl rand -hex 4)
export VNC_SECOND_SSH=$(openssl rand -hex 12)
export VNC_SECOND_DESKTOP=$(openssl rand -hex 4)
start_fixture() {
  local cid binding port
  # Docker Desktop occasionally starts a container without publishing the requested port.
  # Never submit the disposable credentials unless this container owns that loopback port.
  local attempt requested
  for attempt in 1 2 3 4; do
    requested=$(python3 -I -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1])')
    cid=$(docker run --pull=never -d -e "VNC_TEST_RFB=$1" -p "127.0.0.1:$requested:22" \
      -e VNC_TEST_SSH -e VNC_TEST_DESKTOP -v "$PWD/scripts/test-env/start.sh:/start-test.sh:ro" \
      --entrypoint /bin/bash vnc-client-test-env /start-test.sh) || continue
    binding=$(docker inspect --format '{{range (index .NetworkSettings.Ports "22/tcp")}}{{.HostIp}}:{{.HostPort}}{{end}}' "$cid")
    port=$requested
    if [[ $binding == "127.0.0.1:$port" ]]; then
      echo "Local SSH fixture: $binding" >&2
      echo "$cid $port"
      return 0
    fi
    docker rm -f "$cid" >/dev/null
  done
  echo 'No test loopback port available' >&2;return 1
}
read -r fixture VNC_TEST_PORT <<< "$(start_fixture 5912)"
[[ -n "$fixture" ]] || exit 1
second=''
cleanup() {
  docker rm -f "$fixture" ${second:+"$second"} >/dev/null 2>&1 || true
  if [[ -f "${VNC_E2E_CONFIG:-}/test.keychain-db" && ${VNC_E2E_CONFIG:-} == "$PWD"/.LLSOAI/vnc-test.* ]]; then
    security delete-keychain "$VNC_E2E_CONFIG/test.keychain-db"
  fi
}
trap cleanup EXIT
read -r second VNC_SECOND_PORT <<< "$(VNC_TEST_SSH="$VNC_SECOND_SSH" VNC_TEST_DESKTOP="$VNC_SECOND_DESKTOP" start_fixture 5901)"
[[ -n "$second" ]] || exit 1
for id in "$fixture" "$second"; do
  timeout 6 docker exec "$id" sh -c 'until test -S /tmp/.X11-unix/X1 && ss -tln | grep -q ":22 "; do sleep .1; done'
done
export VNC_TEST_PORT VNC_SECOND_PORT
export VNC_TEST_FINGERPRINT=$(docker exec "$fixture" ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub | awk '{print $2}')
export VNC_SECOND_FINGERPRINT=$(docker exec "$second" ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub | awk '{print $2}')
mkdir -p .LLSOAI
export VNC_E2E_CONFIG=$(mktemp -d "$PWD/.LLSOAI/vnc-test.XXXXXX")
export VNC_E2E_DOWNLOADS="$VNC_E2E_CONFIG/downloads"
echo "Test run: ${VNC_E2E_CONFIG##*/}"
# v0.3.2 Host schema, disposable loopback endpoint, no credentials.
cat > "$VNC_E2E_CONFIG/hosts.json" <<EOF
[{"id":"legacy-a","name":"旧版桌面 A","address":"127.0.0.1","port":$VNC_TEST_PORT,"username":"tester","auth":"password","vncAddress":"127.0.0.1","vncPort":5912,"viewMode":"fit","uploadDir":"","saved":{}}]
EOF
mkdir -p "$VNC_E2E_DOWNLOADS" "$VNC_E2E_CONFIG/资料/内容" "$VNC_E2E_CONFIG/资料/空目录"
printf '测试：VNC 上传和下载\n' > "$VNC_E2E_CONFIG/资料/说明.txt"
mkfile -n 256m "$VNC_E2E_CONFIG/cancel.bin"
dd if=/dev/urandom of="$VNC_E2E_CONFIG/资料/内容/样本.bin" bs=1048576 count=4 2>/dev/null
(
  if [[ -n ${VNC_E2E_PARALLEL:-} ]]; then exit 0; fi
  for ((i=0;i<450;i++)); do
    if [[ -f "$VNC_E2E_CONFIG/check" ]]; then
      text=$(docker exec -u tester -e DISPLAY=:1 "$fixture" timeout 2 xclip -o -target UTF8_STRING -selection clipboard)
      [[ "$text" == '中文剪贴板测试' ]] || exit 1
      echo 'Mac to Linux UTF-8 verified'
      printf '远端复制测试' | docker exec -i -u tester -e DISPLAY=:1 "$fixture" sh -c 'xclip -i -target UTF8_STRING -selection clipboard >/dev/null 2>&1'
      exit 0
    fi
    sleep .1
  done
  exit 1
) &
checker=$!
timeout 60 src-tauri/target/debug/vnc-client 2>&1 | python3 -I scripts/check-smoke-log.py | awk '/^SMOKE OK$/ { ok=1 } { print; fflush() } END { if (!ok) exit 1 }' || { kill "$checker" 2>/dev/null || true; exit 1; }
wait "$checker"
docker exec "$fixture" sh -c 'test ! -e /home/tester/桌面/cancel.bin && ! find /home/tester/桌面 -name "*.vncpart" | grep -q .'
docker exec "$second" sh -c 'test ! -e /home/tester/桌面/资料 && test -d /home/tester/桌面/仅第二台'
docker exec "$fixture" sh -c 'test ! -d /home/tester/桌面/仅第二台'
diff -r "$VNC_E2E_CONFIG/资料" "$VNC_E2E_DOWNLOADS/资料"
echo 'Folder round trip: identical'
