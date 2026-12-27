//! Battery-friendly connection policy for the Canvas.
//!
//! The Canvas is a sleepy, battery-powered device: it drops off Wi-Fi after
//! `max_idle` seconds without traffic, and **any HTTP request resets that
//! timer**. So the cheapest request is the one never sent. This module owns
//! the three rules the rest of the app follows instead of talking to the
//! device ad hoc:
//!
//! 1. **Last-known state, not live state.** Every `/deviceInfo` the app
//!    happens to receive is persisted as a [`Snapshot`] (`device_state.json`).
//!    Passive UI (app launch, page navigation, previews needing the panel
//!    size) reads the snapshot and sends nothing.
//! 2. **Side-effect-free liveness.** "Is it awake?" is answered with a bare
//!    TCP connect ([`DeviceClient::is_reachable`]), never an HTTP request. A
//!    live `/deviceInfo` is only fetched on an explicit user refresh, and only
//!    if the TCP probe says the device is already awake — a sleeping device
//!    costs one short probe instead of an HTTP timeout, and is never woken.
//! 3. **Shortest possible wake window.** A push does all slow work (data
//!    fetch, render, capture) *before* waking the device, using the cached
//!    panel size, then does wake -> upload -> verify in one burst and goes
//!    quiet ([`push_rendered`]). Pushes to one device are serialized
//!    ([`lock_device`]) so overlapping runs never double-wake it.
//!
//! Time is injected (`now_unix`) and the store works on plain `Path`s, so all
//! of this is unit-testable against `MockDevice`.

use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::client::DeviceClient;
use super::types::{DeviceInfo, UploadAndShowResult};

pub const SNAPSHOT_FILE_NAME: &str = "device_state.json";

/// Budget for the TCP liveness probe. An awake device on the LAN completes
/// the handshake in milliseconds; a sleeping one never answers.
pub const PROBE_TIMEOUT: Duration = Duration::from_millis(1500);

/// The last `/deviceInfo` a device answered with, and when (unix seconds).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub info: DeviceInfo,
    pub seen_at: i64,
}

/// `{ device_id -> Snapshot }` persisted in the app data dir. Best-effort by
/// design: a missing/corrupt file reads as empty and write failures are only
/// logged — losing the cache costs one extra request later, never an error.
#[derive(Debug, Clone)]
pub struct SnapshotStore {
    path: PathBuf,
}

impl SnapshotStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    fn load(&self) -> HashMap<String, Snapshot> {
        std::fs::read_to_string(&self.path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    fn save(&self, map: &HashMap<String, Snapshot>) {
        if let Some(parent) = self.path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        match serde_json::to_string_pretty(map) {
            Ok(json) => {
                if let Err(e) = std::fs::write(&self.path, json) {
                    eprintln!("[device_state] failed to write {}: {e}", self.path.display());
                }
            }
            Err(e) => eprintln!("[device_state] failed to serialize: {e}"),
        }
    }

    pub fn get(&self, device_id: &str) -> Option<Snapshot> {
        self.load().remove(device_id)
    }

    /// Panel pixel size from the last time this device answered, if ever.
    pub fn panel_size(&self, device_id: &str) -> Option<(u32, u32)> {
        self.get(device_id).map(|s| (s.info.width, s.info.height))
    }

    pub fn record(&self, device_id: &str, info: &DeviceInfo, now_unix: i64) {
        let mut map = self.load();
        map.insert(
            device_id.to_string(),
            Snapshot {
                info: info.clone(),
                seen_at: now_unix,
            },
        );
        self.save(&map);
    }

    pub fn remove(&self, device_id: &str) {
        let mut map = self.load();
        if map.remove(device_id).is_some() {
            self.save(&map);
        }
    }
}

/// What the UI shows for a device: the newest info we have (live or cached),
/// when it was obtained, and whether the device is awake right now.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LinkStatus {
    pub info: Option<DeviceInfo>,
    /// Unix seconds `info` was received; `None` when the device has never
    /// answered.
    pub seen_at: Option<i64>,
    /// Result of the TCP liveness probe (and, on a refresh, of the HTTP call).
    pub reachable: bool,
}

/// Resolve a device's status without ever waking it.
///
/// - Asleep/unreachable: returns the cached snapshot, no HTTP sent.
/// - Awake and `refresh` (explicit user action), or awake with nothing cached
///   yet: one `GET /deviceInfo`, stored as the new snapshot.
/// - Awake, cached, not `refresh`: the cached snapshot, no HTTP sent — the
///   idle timer is left alone so the device can go to sleep on schedule.
pub async fn status(
    client: &DeviceClient,
    store: &SnapshotStore,
    device_id: &str,
    refresh: bool,
    now_unix: i64,
    probe_timeout: Duration,
) -> LinkStatus {
    let cached = store.get(device_id);
    let mut reachable = client.is_reachable(probe_timeout).await;

    if reachable && (refresh || cached.is_none()) {
        match client.info().await {
            Ok(info) => {
                store.record(device_id, &info, now_unix);
                return LinkStatus {
                    info: Some(info),
                    seen_at: Some(now_unix),
                    reachable: true,
                };
            }
            // Port open but HTTP not answering (mid-boot / going to sleep):
            // report it as not reachable and fall back to the cache.
            Err(_) => reachable = false,
        }
    }

    LinkStatus {
        seen_at: cached.as_ref().map(|s| s.seen_at),
        info: cached.map(|s| s.info),
        reachable,
    }
}

/// Per-device operation lock. Hold the guard for the whole of a push so a
/// scheduled run and a manual push (or two schedules firing on the same
/// minute) queue up instead of racing two BLE wakes and two uploads at the
/// single-tasking firmware.
pub async fn lock_device(device_id: &str) -> tokio::sync::OwnedMutexGuard<()> {
    static LOCKS: OnceLock<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>> = OnceLock::new();
    let lock = LOCKS
        .get_or_init(Default::default)
        .lock()
        .unwrap()
        .entry(device_id.to_string())
        .or_default()
        .clone();
    lock.lock_owned().await
}

/// Push an image with the shortest possible device-awake window.
///
/// `render(width, height)` produces the panel-ready JPEG and may be slow
/// (network fetches, webview capture). When the panel size is already known
/// (`cached_size`), it runs **before** the device is woken, so the device is
/// only awake for wake -> upload -> verify. With no cached size (first ever
/// contact) the device must be woken first to learn its dimensions. If the
/// device turns out to report a different size than the cache (panel swapped),
/// the image is re-rendered once at the real size.
pub async fn push_rendered<R, Fut>(
    client: &DeviceClient,
    cached_size: Option<(u32, u32)>,
    mut render: R,
    prefix: &str,
    gallery: &str,
    timestamp: &str,
) -> Result<UploadAndShowResult, String>
where
    R: FnMut(u32, u32) -> Fut,
    Fut: Future<Output = Result<Vec<u8>, String>>,
{
    let jpeg = match cached_size {
        Some((w, h)) => {
            let jpeg = render(w, h).await?;
            let info = client.wake_if_needed().await.map_err(|e| e.to_string())?;
            if (info.width, info.height) == (w, h) {
                jpeg
            } else {
                render(info.width, info.height).await?
            }
        }
        None => {
            let info = client.wake_if_needed().await.map_err(|e| e.to_string())?;
            render(info.width, info.height).await?
        }
    };
    client
        .upload_and_show(jpeg, prefix, gallery, timestamp)
        .await
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::MockDevice;

    const PROBE: Duration = Duration::from_millis(300);

    fn store() -> (tempfile::TempDir, SnapshotStore) {
        let dir = tempfile::tempdir().unwrap();
        let store = SnapshotStore::new(dir.path().join(SNAPSHOT_FILE_NAME));
        (dir, store)
    }

    /// A base URL nothing listens on: bind an ephemeral port, then free it.
    fn dead_url() -> String {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        format!("http://{}", l.local_addr().unwrap())
    }

    #[tokio::test]
    async fn first_contact_fetches_once_then_passive_status_sends_nothing() {
        let mock = MockDevice::start().await;
        let client = DeviceClient::new(mock.base_url());
        let (_dir, store) = store();

        let first = status(&client, &store, "d1", false, 100, PROBE).await;
        assert!(first.reachable);
        assert_eq!(first.seen_at, Some(100));
        assert_eq!(mock.hit_count("deviceInfo"), 1);

        // Repeated passive lookups (page navigation, relaunch) are HTTP-free.
        for _ in 0..3 {
            let again = status(&client, &store, "d1", false, 500, PROBE).await;
            assert!(again.reachable);
            assert_eq!(again.seen_at, Some(100), "still the cached snapshot");
        }
        assert_eq!(mock.hit_count("deviceInfo"), 1);

        // An explicit refresh is the only thing that fetches again.
        let fresh = status(&client, &store, "d1", true, 900, PROBE).await;
        assert_eq!(fresh.seen_at, Some(900));
        assert_eq!(mock.hit_count("deviceInfo"), 2);
    }

    #[tokio::test]
    async fn unreachable_device_serves_the_cache_even_on_refresh() {
        let mock = MockDevice::start().await;
        let (_dir, store) = store();
        let live = DeviceClient::new(mock.base_url());
        let seeded = status(&live, &store, "d1", true, 100, PROBE).await;

        let dead = DeviceClient::new(dead_url());
        let got = status(&dead, &store, "d1", true, 999, PROBE).await;
        assert!(!got.reachable);
        assert_eq!(got.seen_at, Some(100));
        assert_eq!(got.info, seeded.info);
        // The failed lookup must not clobber the snapshot.
        assert_eq!(store.get("d1").unwrap().seen_at, 100);
    }

    #[tokio::test]
    async fn never_seen_unreachable_device_has_no_info() {
        let (_dir, store) = store();
        let got = status(&DeviceClient::new(dead_url()), &store, "d1", false, 1, PROBE).await;
        assert_eq!(
            got,
            LinkStatus {
                info: None,
                seen_at: None,
                reachable: false
            }
        );
    }

    #[test]
    fn store_is_per_device_and_removable() {
        let (_dir, store) = store();
        assert_eq!(store.panel_size("a"), None);
        let info: DeviceInfo =
            serde_json::from_value(serde_json::json!({"width": 1200, "height": 1600})).unwrap();
        store.record("a", &info, 5);
        assert_eq!(store.panel_size("a"), Some((1200, 1600)));
        assert_eq!(store.panel_size("b"), None);
        store.remove("a");
        assert_eq!(store.get("a"), None);
    }

    #[tokio::test]
    async fn push_with_cached_size_renders_before_touching_the_device() {
        let mock = MockDevice::start().await;
        let client = DeviceClient::new(mock.base_url());
        let hits_at_render = std::cell::Cell::new(u32::MAX);

        let out = push_rendered(
            &client,
            Some((1200, 1600)),
            |w, h| {
                hits_at_render.set(mock.hit_count("deviceInfo"));
                async move { Ok(format!("{w}x{h}").into_bytes()) }
            },
            "t",
            "default",
            "20260101_000000",
        )
        .await
        .unwrap();

        assert_eq!(hits_at_render.get(), 0, "render ran before any request");
        assert_eq!(out.filename, "t_20260101_000000.jpg");
        assert_eq!(mock.stored_content("default", &out.filename).unwrap(), b"1200x1600");
        // Exactly two /deviceInfo per push: the awake check and the verify.
        assert_eq!(mock.hit_count("deviceInfo"), 2);
    }

    #[tokio::test]
    async fn push_without_cache_learns_size_from_the_wake_check() {
        let mock = MockDevice::start().await;
        let client = DeviceClient::new(mock.base_url());
        let out = push_rendered(
            &client,
            None,
            |w, h| async move { Ok(format!("{w}x{h}").into_bytes()) },
            "t",
            "default",
            "20260101_000001",
        )
        .await
        .unwrap();
        let expect = format!("{}x{}", out.info.width, out.info.height);
        assert_eq!(mock.stored_content("default", &out.filename).unwrap(), expect.as_bytes());
        assert_eq!(mock.hit_count("deviceInfo"), 2);
    }

    #[tokio::test]
    async fn push_rerenders_when_cached_size_is_stale() {
        let mock = MockDevice::start().await;
        let client = DeviceClient::new(mock.base_url());
        let renders = std::cell::Cell::new(0);
        let out = push_rendered(
            &client,
            Some((1, 1)),
            |w, h| {
                renders.set(renders.get() + 1);
                async move { Ok(format!("{w}x{h}").into_bytes()) }
            },
            "t",
            "default",
            "20260101_000002",
        )
        .await
        .unwrap();
        assert_eq!(renders.get(), 2);
        let expect = format!("{}x{}", out.info.width, out.info.height);
        assert_eq!(mock.stored_content("default", &out.filename).unwrap(), expect.as_bytes());
    }

    #[tokio::test]
    async fn failed_render_never_contacts_the_device() {
        let mock = MockDevice::start().await;
        let client = DeviceClient::new(mock.base_url());
        let err = push_rendered(
            &client,
            Some((1200, 1600)),
            |_, _| async { Err("no data".to_string()) },
            "t",
            "default",
            "20260101_000003",
        )
        .await
        .unwrap_err();
        assert_eq!(err, "no data");
        assert_eq!(mock.hit_count("deviceInfo"), 0);
        assert_eq!(mock.hit_count("upload"), 0);
    }

    #[tokio::test]
    async fn lock_device_serializes_same_device_only() {
        let a = lock_device("lock-a").await;
        // A different device is independent.
        let _b = lock_device("lock-b").await;
        // The same device waits until the first guard drops.
        let waiter = tokio::spawn(async { lock_device("lock-a").await });
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!waiter.is_finished());
        drop(a);
        waiter.await.unwrap();
    }
}
