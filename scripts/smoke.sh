#!/bin/bash
# Use the local disposable SSH/TigerVNC fixture only.
set -eu
cd "$(dirname "$0")/.."
export VNC_TEST_SSH=$(openssl rand -hex 12)
export VNC_TEST_DESKTOP=$(openssl rand -hex 4)
export VNC_SECOND_SSH=$(openssl rand -hex 12)
export VNC_SECOND_DESKTOP=$(openssl rand -hex 4)
start_fixture() {
  local cid binding port
  # Docker Desktop occasionally starts a container without publishing the requested port.
  # Never submit the disposable credentials unless this container owns that loopback port.
  local attempt
  for attempt in 1 2 3 4; do
    cid=$(timeout 8 docker run --rm -d -p '127.0.0.1::22' \
      -e VNC_TEST_SSH -e VNC_TEST_DESKTOP -v "$PWD/scripts/test-env/start.sh:/start-test.sh:ro" \
      --entrypoint /bin/bash vnc-client-test-env /start-test.sh) || continue
    sleep .7
    binding=$(docker inspect --format '{{range (index .NetworkSettings.Ports "22/tcp")}}{{.HostIp}}:{{.HostPort}}{{end}}' "$cid")
    port=${binding#127.0.0.1:}
    if [[ "$binding" == "127.0.0.1:$port" && "$port" =~ ^[0-9]{1,5}$ ]] && ((port > 0 && port <= 65535)); then
      echo "Local SSH fixture: $binding" >&2
      echo "$cid $port"
      return 0
    fi
    docker stop --timeout 1 "$cid" >/dev/null
  done
  echo 'No test loopback port available' >&2;return 1
}
read -r fixture VNC_TEST_PORT <<< "$(start_fixture)"
[[ -n "$fixture" ]] || exit 1
second=''
cleanup() {
  docker stop --timeout 2 "$fixture" ${second:+"$second"} >/dev/null 2>&1 || true
  if [[ -f "${VNC_E2E_CONFIG:-}/test.keychain-db" && ${VNC_E2E_CONFIG:-} == "$PWD"/.LLSOAI/vnc-test.* ]]; then
    security delete-keychain "$VNC_E2E_CONFIG/test.keychain-db"
  fi
}
trap cleanup EXIT
read -r second VNC_SECOND_PORT <<< "$(VNC_TEST_SSH="$VNC_SECOND_SSH" VNC_TEST_DESKTOP="$VNC_SECOND_DESKTOP" start_fixture)"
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
echo "Test folder: $VNC_E2E_CONFIG"
mkdir -p "$VNC_E2E_DOWNLOADS" "$VNC_E2E_CONFIG/资料/内容" "$VNC_E2E_CONFIG/资料/空目录"
printf '测试：VNC 上传和下载\n' > "$VNC_E2E_CONFIG/资料/说明.txt"
mkfile -n 256m "$VNC_E2E_CONFIG/cancel.bin"
dd if=/dev/urandom of="$VNC_E2E_CONFIG/资料/内容/样本.bin" bs=1048576 count=4 2>/dev/null
(
  for ((i=0;i<250;i++)); do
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
timeout 45 src-tauri/target/debug/vnc-client || { docker logs --tail 8 "$fixture"; kill "$checker" 2>/dev/null || true; exit 1; }
wait "$checker"
docker exec "$fixture" sh -c 'test ! -e /home/tester/桌面/cancel.bin && ! find /home/tester/桌面 -name "*.vncpart" | grep -q .'
docker exec "$second" sh -c 'test ! -e /home/tester/桌面/资料 && test -d /home/tester/桌面/仅第二台'
docker exec "$fixture" sh -c 'test ! -d /home/tester/桌面/仅第二台'
diff -r "$VNC_E2E_CONFIG/资料" "$VNC_E2E_DOWNLOADS/资料"
echo 'Folder round trip: identical'
