//! 每个 Shell 独立记账；只按原始字节计费，ACK 表示 xterm 已解析的连续前缀。
use std::{collections::VecDeque, sync::Mutex, time::Duration};
use tokio::{sync::Notify, time::timeout};

use crate::error::{AppError, Result};

pub(super) const FRAME: usize = 32 * 1024;
const LIMIT: usize = 512 * 1024;
const ACK_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Default)]
struct Ledger {
    last: u64,
    bytes: usize,
    frames: VecDeque<usize>,
    #[cfg(all(feature = "e2e", target_os = "macos"))]
    peak: usize,
    #[cfg(all(feature = "e2e", target_os = "macos"))]
    total: usize,
}

#[derive(Default)]
pub(super) struct Output {
    ledger: Mutex<Ledger>,
    changed: Notify,
}

impl Output {
    // Only one reader issues frames. Notify retains a permit for an ACK arriving
    // between checking the budget and polling notified(). Never lock across await.
    pub async fn wait_for(&self, needed: usize) -> Result<()> {
        timeout(ACK_TIMEOUT, async {
            while self.ledger.lock().unwrap().bytes + needed > LIMIT {
                self.changed.notified().await;
            }
        })
        .await
        .map_err(|_| AppError::other("终端长时间未确认输出，已停止会话"))
    }

    pub async fn drained(&self) -> Result<()> {
        self.wait_for(LIMIT).await
    }

    pub async fn issue(&self, bytes: usize) -> Result<u64> {
        if !(1..=FRAME).contains(&bytes) {
            return Err(AppError::other("终端输出帧大小不正确"));
        }
        self.wait_for(bytes).await?;
        let mut ledger = self.ledger.lock().unwrap();
        ledger.last += 1;
        ledger.bytes += bytes;
        ledger.frames.push_back(bytes);
        #[cfg(all(feature = "e2e", target_os = "macos"))]
        {
            ledger.peak = ledger.peak.max(ledger.bytes);
            ledger.total += bytes;
        }
        Ok(ledger.last)
    }

    pub fn ack(&self, through: u64) -> Result<()> {
        let mut ledger = self.ledger.lock().unwrap();
        let previous = ledger.last - ledger.frames.len() as u64;
        if through == 0 || through > ledger.last || through < previous {
            return Err(AppError::other("终端输出确认序号无效"));
        }
        if through == previous {
            return Ok(());
        }
        for _ in previous..through {
            ledger.bytes -= ledger.frames.pop_front().unwrap();
        }
        drop(ledger);
        self.changed.notify_one();
        Ok(())
    }
}

#[cfg(all(feature = "e2e", target_os = "macos"))]
impl Drop for Output {
    fn drop(&mut self) {
        let ledger = self.ledger.lock().unwrap();
        if ledger.total > LIMIT {
            assert!(ledger.peak <= LIMIT, "unacknowledged bytes exceeded budget");
            println!(
                "PTY FLOW bytes={} peak={} unacked={} frames={}",
                ledger.total, ledger.peak, ledger.bytes, ledger.last
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn output_waits_at_limit_and_releases_exact_prefix() {
        let output = Output::default();
        assert!(output.issue(FRAME + 1).await.is_err());
        assert!(output.ack(0).is_err());
        for n in 1..=16 {
            assert_eq!(output.issue(FRAME).await.unwrap(), n);
        }
        assert!(output.ack(17).is_err());
        let mut waiting = Box::pin(output.issue(1));
        assert!(futures_util::poll!(&mut waiting).is_pending());
        assert_eq!(output.ledger.lock().unwrap().bytes, LIMIT);
        output.ack(2).unwrap();
        output.ack(2).unwrap();
        assert!(output.ack(1).is_err());
        assert_eq!(waiting.await.unwrap(), 17);
        assert_eq!(output.ledger.lock().unwrap().bytes, LIMIT - 2 * FRAME + 1);
        let mut drain = Box::pin(output.drained());
        assert!(futures_util::poll!(&mut drain).is_pending());
        output.ack(17).unwrap();
        drain.await.unwrap();
        assert_eq!(output.ledger.lock().unwrap().bytes, 0);
    }
}
