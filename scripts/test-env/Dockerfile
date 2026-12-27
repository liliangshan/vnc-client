# 本机测试环境：SSH + TigerVNC + XFCE，和真实远端的搭配一致。
# 只用于测试，启动时使用一次性测试密码，不要部署到别处。
ARG BASE=ubuntu:24.04
FROM ${BASE}

ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update \
 && apt-get install -y --no-install-recommends \
      openssh-server \
      tigervnc-standalone-server tigervnc-tools \
      xfce4-session xfwm4 xfce4-panel xfdesktop4 xfce4-terminal thunar mousepad \
      dbus-x11 xauth x11-utils x11-xserver-utils xclip xdotool \
      fonts-noto-cjk locales iproute2 procps \
 && rm -rf /var/lib/apt/lists/*

RUN locale-gen zh_CN.UTF-8 \
 && useradd -m -s /bin/bash tester

COPY start.sh /usr/local/bin/start-test-env
RUN chmod +x /usr/local/bin/start-test-env
EXPOSE 22
CMD ["/usr/local/bin/start-test-env"]
