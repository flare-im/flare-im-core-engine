//! 服务端时钟估计：本机时钟与服务端时钟的偏差。
//!
//! 服务端签发的截止时间（插件目录的 `validUntilMs`、实时包的 `expires_at_ms`、令牌的 `exp`）
//! 都是服务端时钟；拿本机时钟去比，设备时钟快就提前失效、慢就迟迟不过期。这里从长连接下行帧
//! 自带的服务端时间戳估出偏差，凡是拿本机时间比服务端截止时间的地方都改问 [`ServerClock`]。
//!
//! 每个样本是一个下界：帧在服务端打上时间戳之后还要走一段网络才到本机，所以
//! `服务端时间戳 - 本机收到时刻 <= 真实偏差`。取最近一段时间内样本的最大值，误差是最短的那次
//! 单程延迟。窗口外的样本丢掉（至少保留最新一个），本机时钟被调过之后不会一直沿用旧偏差。
//! 偏差按本机墙钟记，设备休眠期间墙钟照走，醒来后估计仍然成立。
//!
//! 还没有样本（尚未连上）时偏差为 0，即退回本机时钟。
//!
//! 估计首次出现、或与上次发布的值相差 [`PUBLISH_STEP_MS`] 以上时，在 [`ServerClock::watch`] 上发布，
//! 会话把它转成 `connection.server_clock` 事件，宿主不必轮询。

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::stream::{BoxStream, unfold};
use tokio::sync::watch;

use crate::domain::link::port::Clock;
use crate::runtime::executor::now_millis;

/// 早于这个时刻（2020-01-01）的时间戳不当样本：没填的、或填错的帧。
const MIN_PLAUSIBLE_SERVER_MS: u64 = 1_577_836_800_000;
/// 样本参与估计的时间窗。
const SAMPLE_WINDOW_MS: i64 = 120_000;
/// 最多保留的样本数。
const MAX_SAMPLES: usize = 16;
/// 估计变化不到这么多毫秒不重新发布：倒计时按秒显示，抖动不必惊动宿主。
pub const PUBLISH_STEP_MS: i64 = 1_000;

#[derive(Clone, Copy, Debug)]
struct Sample {
    /// 服务端时间戳减本机收到时刻。
    offset_ms: i64,
    /// 本机收到时刻（墙钟）。
    local_ms: i64,
}

/// 本机与服务端时钟偏差的估计，多处共享同一份（克隆共享）。
#[derive(Clone)]
pub struct ServerClock {
    samples: Arc<Mutex<VecDeque<Sample>>>,
    published: Arc<watch::Sender<Option<i64>>>,
}

impl Default for ServerClock {
    fn default() -> Self {
        Self {
            samples: Arc::default(),
            published: Arc::new(watch::channel(None).0),
        }
    }
}

impl ServerClock {
    pub fn new() -> Self {
        Self::default()
    }

    fn publish(&self, estimate: i64) {
        self.published.send_if_modified(|current| match current {
            Some(last) if (estimate - *last).abs() < PUBLISH_STEP_MS => false,
            _ => {
                *current = Some(estimate);
                true
            }
        });
    }

    /// 记一个服务端时间戳（毫秒），视为此刻收到。
    pub fn observe_server_ms(&self, server_ms: u64) {
        self.observe_at(server_ms, now_millis());
    }

    fn observe_at(&self, server_ms: u64, local_ms: u64) {
        if server_ms < MIN_PLAUSIBLE_SERVER_MS {
            return;
        }
        let (Ok(server), Ok(local)) = (i64::try_from(server_ms), i64::try_from(local_ms)) else {
            return;
        };
        let estimate = {
            let Ok(mut samples) = self.samples.lock() else {
                return;
            };
            samples.push_back(Sample {
                offset_ms: server - local,
                local_ms: local,
            });
            while samples.len() > MAX_SAMPLES
                || (samples.len() > 1
                    && samples
                        .front()
                        .is_some_and(|oldest| (local - oldest.local_ms).abs() > SAMPLE_WINDOW_MS))
            {
                samples.pop_front();
            }
            samples.iter().map(|sample| sample.offset_ms).max()
        };
        if let Some(estimate) = estimate {
            self.publish(estimate);
        }
    }

    /// 服务端时钟减本机时钟的估计（毫秒）；没有样本时为 0。
    pub fn offset_ms(&self) -> i64 {
        self.estimate_ms().unwrap_or(0)
    }

    /// 同 [`Self::offset_ms`]，但还没有样本时为 `None`：交给宿主时要分清「偏差为 0」和「还不知道」。
    pub fn estimate_ms(&self) -> Option<i64> {
        self.samples
            .lock()
            .ok()
            .and_then(|samples| samples.iter().map(|sample| sample.offset_ms).max())
    }

    /// 此刻的服务端时间估计（毫秒）。
    pub fn now_ms(&self) -> i64 {
        i64::try_from(now_millis())
            .unwrap_or(i64::MAX)
            .saturating_add(self.offset_ms())
    }

    /// 此刻的服务端时间估计（毫秒，无符号）。
    pub fn now_millis(&self) -> u64 {
        u64::try_from(self.now_ms().max(0)).unwrap_or_default()
    }

    /// 此刻的服务端时间估计（秒）。
    pub fn now_secs(&self) -> u64 {
        self.now_millis() / 1000
    }

    /// 服务端时刻换成本机时钟上的同一时刻：服务端签发的截止时间交给只认本机时钟的比较之前用。
    pub fn to_local_ms(&self, server_ms: i64) -> i64 {
        server_ms.saturating_sub(self.offset_ms())
    }

    /// [`Self::to_local_ms`] 的无符号版本。
    pub fn to_local_millis(&self, server_ms: u64) -> u64 {
        let server = i64::try_from(server_ms).unwrap_or(i64::MAX);
        u64::try_from(self.to_local_ms(server).max(0)).unwrap_or_default()
    }
}

#[async_trait::async_trait]
impl Clock for ServerClock {
    fn now_ms(&self) -> u64 {
        self.now_millis()
    }

    fn offset_ms(&self) -> i64 {
        ServerClock::offset_ms(self)
    }

    fn watch(&self) -> BoxStream<'static, Option<i64>> {
        Box::pin(unfold(
            (self.published.subscribe(), true),
            |(mut receiver, initial)| async move {
                if !initial {
                    receiver.changed().await.ok()?;
                }
                let offset = *receiver.borrow_and_update();
                Some((offset, (receiver, false)))
            },
        ))
    }

    async fn sleep(&self, duration: Duration) {
        crate::runtime::executor::delay(duration).await;
    }
}

impl std::fmt::Debug for ServerClock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerClock")
            .field("offset_ms", &self.offset_ms())
            .finish()
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/runtime/link/server_clock/test_support.rs"]
pub(crate) mod test_support;

#[cfg(test)]
#[path = "../../../tests/unit/runtime/link/server_clock/tests.rs"]
mod tests;
