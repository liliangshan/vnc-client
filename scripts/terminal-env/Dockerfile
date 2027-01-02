# 从现有的 Ubuntu 24.04 测试镜像离线提取所需文件；最终镜像没有桌面或 VNC。
FROM vnc-client-test-env AS tools
RUN set -eu; mkdir -p /fixture/etc/ssh /fixture/run/sshd /fixture/home/tester /fixture/tmp; \
    bins='/bin/sh /bin/bash /usr/bin/bash /usr/sbin/sshd /usr/sbin/chpasswd /usr/bin/ssh-keygen /usr/bin/cat /usr/bin/chmod /usr/bin/chown /usr/bin/mkdir /usr/bin/cp /usr/bin/tty /usr/bin/stty /usr/bin/sleep /usr/bin/grep /usr/bin/vim /usr/bin/top /usr/bin/seq /usr/bin/head /usr/bin/yes'; \
    libs=$(ldd $bins | awk '/=> \// {print $3} $1 ~ /^\// && /ld-linux/ {print $1}' | sort -u); \
    cp -L --parents $bins $libs /etc/login.defs /etc/shells /fixture; \
    cp -L --parents /usr/share/terminfo/x/xterm-256color /usr/share/terminfo/x/xterm /usr/share/terminfo/d/dumb /fixture; \
    cp -r --parents /usr/lib/locale/C.utf8 /fixture; \
    grep -E '^(root|nobody|sshd|tester):' /etc/passwd > /fixture/etc/passwd; \
    grep -E '^(root|nogroup|tty|shadow|tester):' /etc/group > /fixture/etc/group; \
    printf 'root:!:::::::\ntester:!:::::::\n' > /fixture/etc/shadow; chmod 600 /fixture/etc/shadow; \
    chmod 1777 /fixture/tmp; chown tester:tester /fixture/home/tester; \
    chroot /fixture /bin/sh -c 'test -x /usr/sbin/sshd'
FROM scratch
COPY --from=tools /fixture/ /
COPY start.sh /start.sh
ENV PATH=/usr/sbin:/usr/bin:/bin
ENTRYPOINT ["/bin/sh", "/start.sh"]
