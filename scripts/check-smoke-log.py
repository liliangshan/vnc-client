"""Filter e2e client output in memory before anything is printed or persisted."""
import os
import sys


def check(stream):
    sensitive = [os.environ[key].encode() for key in (
        'VNC_TEST_SSH', 'VNC_SECOND_SSH', 'VNC_TEST_DESKTOP', 'VNC_SECOND_DESKTOP',
        'VNC_E2E_CONFIG', 'VNC_E2E_DOWNLOADS', 'VNC_TEST_FINGERPRINT', 'VNC_SECOND_FINGERPRINT',
    ) if os.environ.get(key)]
    sensitive += [b'PRIVATE KEY-----', b'p0_idle_marker', b'canary_7', b'stale_input_93',
                  b'LOCAL_NEVER_SENT', b'SEARCH-LOCAL', b'FINAL-OK', b'FIRST-SHELL', b'ALIVE:', b'interrupt-sentinel',
                  b'/home/tester/', '中文剪贴板测试'.encode(), '远端复制测试'.encode()]
    if not os.environ.get('VNC_TEST_SSH') or not os.environ.get('VNC_E2E_CONFIG'):
        raise SystemExit('Missing isolated test configuration')
    for line in stream:
        if any(item in line for item in sensitive):
            raise SystemExit('ERROR: test output contained a sensitive marker; line suppressed')
        if line.startswith((b'SMOKE ', b'SMOKE:', b'PTY FLOW ')):
            sys.stdout.buffer.write(line)
            sys.stdout.buffer.flush()
    print('Client stdout/stderr: no fixture or terminal canary leaked', flush=True)


if __name__ == '__main__':
    check(sys.stdin.buffer)
