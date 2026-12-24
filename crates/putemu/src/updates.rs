use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::Bytes;
use tokio::time::sleep;

use crate::area::updates::{Connection, Frames};
use crate::server::Host;
use crate::world::Life;

/// How soon a client hears of a change. A request, a control and the time itself can each
/// change something, so this looks instead of waiting for all three.
const LOOK_AGAIN: Duration = Duration::from_millis(100);
/// The client of the web app gives up after 12 seconds without a word.
const HEARTBEAT: Duration = Duration::from_secs(5);

/// The bytes of a reply. Live updates have no known end.
pub enum Source {
    Whole(Option<Bytes>),
    Updates(Open),
}

/// An open reply that says what changes in its world.
pub struct Open {
    host: Arc<Host>,
    life: Life,
    connection: Connection,
    spoke_at: Option<Instant>,
    is_last: bool,
}

impl Source {
    pub fn updates(host: Arc<Host>, life: Life, connection: Connection) -> Self {
        Self::Updates(Open {
            host,
            life,
            connection,
            spoke_at: None,
            is_last: false,
        })
    }

    /// Waits for the next bytes. There are none after the end.
    pub async fn more(&mut self) -> Option<Bytes> {
        match self {
            Self::Whole(bytes) => bytes.take(),
            Self::Updates(open) => open.more().await,
        }
    }
}

impl Open {
    async fn more(&mut self) -> Option<Bytes> {
        // Some browsers show the first bytes only after 2 KB.
        let Some(spoke_at) = self.spoke_at else {
            self.spoke_at = Some(Instant::now());
            return Some(("h".repeat(2048) + "\n").into());
        };
        while !self.is_last {
            let Frames { text, is_last } = {
                let mut world = self.host.enter(&self.life)?;
                let now = world.now();
                world.state.next_frames(&self.connection, now)
            };
            self.is_last = is_last;
            let is_late = spoke_at.elapsed() >= HEARTBEAT;
            if !text.is_empty() || is_late && !is_last {
                self.spoke_at = Some(Instant::now());
                return Some(if text.is_empty() {
                    "h\n".into()
                } else {
                    text.into()
                });
            }
            sleep(LOOK_AGAIN).await;
        }
        None
    }
}
