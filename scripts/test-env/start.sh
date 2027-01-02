#!/bin/bash
# 容器入口：启动 sshd 和一个只监听本机的 TigerVNC 桌面。
set -eu
: "${VNC_TEST_SSH:?missing test fixture}" "${VNC_TEST_DESKTOP:?missing test fixture}"
printf 'tester:%s\n' "$VNC_TEST_SSH" | chpasswd
unset VNC_TEST_SSH

mkdir -p /run/sshd
ssh-keygen -A >/dev/null
cat > /etc/ssh/sshd_config.d/test.conf <<'EOF'
PasswordAuthentication yes
PubkeyAuthentication yes
KbdInteractiveAuthentication no
MaxStartups 100
EOF

install -d -o tester -g tester -m 700 /home/tester/.vnc /home/tester/.config
install -d -o tester -g tester /home/tester/桌面 /home/tester/下载
printf '%s\n' "$VNC_TEST_DESKTOP" | tigervncpasswd -f > /home/tester/.vnc/passwd
unset VNC_TEST_DESKTOP
chown tester:tester /home/tester/.vnc/passwd
chmod 600 /home/tester/.vnc/passwd

# 和真实远端一样是中文系统，桌面目录叫“桌面”。
cat > /home/tester/.config/user-dirs.dirs <<'EOF'
XDG_DESKTOP_DIR="$HOME/桌面"
XDG_DOWNLOAD_DIR="$HOME/下载"
EOF
echo 'zh_CN' > /home/tester/.config/user-dirs.locale
chown -R tester:tester /home/tester/.config

rm -f /tmp/.X1-lock /tmp/.X11-unix/X1
port=5901
if [[ ${VNC_TEST_RFB:-} == 5912 ]]; then port=5912; fi
su - tester -c 'LANG=zh_CN.UTF-8 tigervncserver :1 -rfbport '"$port"' -localhost yes \
  -SecurityTypes VncAuth,TLSVnc -PasswordFile ~/.vnc/passwd \
  -AlwaysShared -geometry 1280x800 -depth 24 -xstartup /usr/bin/startxfce4'

exec /usr/sbin/sshd -D -e
