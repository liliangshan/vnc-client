#!/bin/sh
set -eu
: "${VNC_TEST_SSH:?missing disposable password}"
printf 'tester:%s\n' "$VNC_TEST_SSH" | chpasswd -c SHA512
unset VNC_TEST_SSH
if [ ! -f /etc/ssh/ssh_host_ed25519_key ]; then
  ssh-keygen -q -t ed25519 -N '' -f /etc/ssh/ssh_host_ed25519_key
fi
if [ -f /fixture.pub ]; then
  mkdir -p -m 700 /home/tester/.ssh
  cp /fixture.pub /home/tester/.ssh/authorized_keys
  chmod 600 /home/tester/.ssh/authorized_keys
  chown -R tester /home/tester/.ssh
fi
level=VERBOSE
if [ "${TEST_DETAIL:-}" = 1 ]; then level=DEBUG1; fi
cat > /etc/ssh/sshd_config <<EOF
HostKey /etc/ssh/ssh_host_ed25519_key
PasswordAuthentication yes
KbdInteractiveAuthentication no
PubkeyAuthentication yes
PermitRootLogin no
SetEnv LANG=C.UTF-8 LC_ALL=C.UTF-8
AllowUsers tester
AllowTcpForwarding no
DisableForwarding yes
PermitTTY ${TEST_PTY:-yes}
PrintMotd no
PrintLastLog no
LogLevel $level
EOF
if [ "${TEST_SFTP:-yes}" = yes ]; then
  echo 'Subsystem sftp internal-sftp' >> /etc/ssh/sshd_config
fi
exec /usr/sbin/sshd -D -e
