use crate::commands::AppState;
use serde::{Deserialize, Serialize};
use std::{io::Write, path::PathBuf, sync::Mutex, time::Duration};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_updater::UpdaterExt;

const CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
const DEFERRED_INTERVAL: Duration = Duration::from_secs(10 * 60);
const EVENT: &str = "cloudora-update-status";

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Phase {
    Unconfigured,
    Idle,
    Checking,
    Current,
    Available,
    Downloading,
    Deferred,
    Installing,
    Error,
}

#[derive(Clone, Serialize)]
pub(crate) struct UpdateStatus {
    pub current_version: String,
    pub configured: bool,
    pub automatic: bool,
    phase: Phase,
    version: Option<String>,
    percent: Option<u8>,
    message: Option<&'static str>,
}

#[derive(Default, Deserialize, Serialize)]
struct Preference {
    automatic: bool,
}

pub(crate) struct Updates {
    preference_path: PathBuf,
    status: Mutex<UpdateStatus>,
    running: tokio::sync::Mutex<()>,
    changed: tokio::sync::Notify,
}

impl Updates {
    pub(crate) fn new(app: &AppHandle, preference_path: PathBuf) -> Self {
        let config = app.config().plugins.0.get("updater");
        let configured = config.is_some_and(|config| {
            config["pubkey"]
                .as_str()
                .is_some_and(|key| !key.trim().is_empty())
                && config["endpoints"].as_array().is_some_and(|urls| {
                    !urls.is_empty()
                        && urls.iter().all(|value| {
                            value
                                .as_str()
                                .and_then(|url| url::Url::parse(url).ok())
                                .is_some_and(|url| safe_release_url(&url))
                        })
                })
        });
        let preference = std::fs::read(&preference_path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Preference>(&bytes).ok())
            .unwrap_or_default();
        Self {
            preference_path,
            status: Mutex::new(UpdateStatus {
                current_version: app.package_info().version.to_string(),
                configured,
                automatic: configured && preference.automatic,
                phase: if configured {
                    Phase::Idle
                } else {
                    Phase::Unconfigured
                },
                version: None,
                percent: None,
                message: None,
            }),
            running: Default::default(),
            changed: Default::default(),
        }
    }

    fn snapshot(&self) -> UpdateStatus {
        self.status.lock().expect("update status").clone()
    }

    fn publish(&self, app: &AppHandle, change: impl FnOnce(&mut UpdateStatus)) -> UpdateStatus {
        let updated = {
            let mut status = self.status.lock().expect("update status");
            change(&mut status);
            status.clone()
        };
        let _ = app.emit(EVENT, &updated);
        updated
    }

    fn write_preference(&self, automatic: bool) -> Result<(), String> {
        let directory = self
            .preference_path
            .parent()
            .ok_or("Invalid update preference location")?;
        let mut pending =
            tempfile::NamedTempFile::new_in(directory).map_err(|error| error.to_string())?;
        serde_json::to_writer(&mut pending, &Preference { automatic })
            .map_err(|error| error.to_string())?;
        pending.flush().map_err(|error| error.to_string())?;
        pending
            .as_file()
            .sync_all()
            .map_err(|error| error.to_string())?;
        pending
            .persist(&self.preference_path)
            .map_err(|error| error.error.to_string())?;
        Ok(())
    }
}

fn safe_release_url(url: &url::Url) -> bool {
    url.scheme() == "https"
        && url.host_str().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
}

#[tauri::command]
pub(crate) fn get_update_status(updates: State<'_, Updates>) -> UpdateStatus {
    updates.snapshot()
}

#[tauri::command]
pub(crate) fn set_auto_update(
    app: AppHandle,
    updates: State<'_, Updates>,
    automatic: bool,
) -> Result<UpdateStatus, String> {
    let status = {
        let mut status = updates.status.lock().expect("update status");
        if !status.configured {
            return Err("Cloudora needs a signed release channel before it can update.".into());
        }
        updates.write_preference(automatic)?;
        status.automatic = automatic;
        status.clone()
    };
    let _ = app.emit(EVENT, &status);
    updates.changed.notify_one();
    Ok(status)
}

enum Run {
    Check,
    Automatic,
    Install(String),
}

#[tauri::command]
pub(crate) async fn check_app_updates(app: AppHandle) -> Result<UpdateStatus, String> {
    run_update(&app, Run::Check).await
}

#[tauri::command]
pub(crate) async fn install_app_update(
    app: AppHandle,
    version: String,
) -> Result<UpdateStatus, String> {
    if version.is_empty() {
        return Err("Check for updates and select an available release first.".into());
    }
    run_update(&app, Run::Install(version)).await
}

pub(crate) async fn scheduled_updates(app: AppHandle) {
    let updates = app.state::<Updates>();
    if !updates.snapshot().configured {
        return;
    }
    tokio::time::sleep(Duration::from_secs(20)).await;
    loop {
        if !updates.snapshot().automatic {
            updates.changed.notified().await;
            continue;
        }
        let outcome = run_update(&app, Run::Automatic).await;
        let delay = if outcome.is_err() || updates.snapshot().phase == Phase::Deferred {
            DEFERRED_INTERVAL
        } else {
            CHECK_INTERVAL
        };
        tokio::select! {
            _ = updates.changed.notified() => {},
            _ = tokio::time::sleep(delay) => {},
        }
    }
}

fn show_error(updates: &Updates, app: &AppHandle, message: &'static str) -> UpdateStatus {
    updates.publish(app, |status| {
        status.phase = Phase::Error;
        status.percent = None;
        status.message = Some(message);
    })
}

fn show_deferred(updates: &Updates, app: &AppHandle, message: &'static str) -> UpdateStatus {
    updates.publish(app, |status| {
        status.phase = Phase::Deferred;
        status.percent = None;
        status.message = Some(message);
    })
}

fn can_auto_install(app: &AppHandle, updates: &Updates) -> bool {
    updates.snapshot().automatic
        && app
            .get_webview_window("main")
            .is_some_and(|window| matches!(window.is_focused(), Ok(false)))
}

async fn run_update(app: &AppHandle, action: Run) -> Result<UpdateStatus, String> {
    let updates = app.state::<Updates>();
    let _single = updates
        .running
        .try_lock()
        .map_err(|_| "An update check or installation is already running.")?;
    if !updates.snapshot().configured {
        return Ok(updates.snapshot());
    }
    updates.publish(app, |status| {
        status.phase = Phase::Checking;
        status.version = None;
        status.percent = None;
        status.message = None;
    });
    let updater = match app
        .updater_builder()
        .timeout(Duration::from_secs(120))
        .configure_client(|client| {
            client
                .https_only(true)
                .connect_timeout(Duration::from_secs(10))
        })
        .build()
    {
        Ok(updater) => updater,
        Err(_) => {
            return Ok(show_error(
                &updates,
                app,
                "The Cloudora update channel configuration is invalid.",
            ))
        }
    };
    let update = match updater.check().await {
        Ok(Some(update)) => update,
        Ok(None) => return Ok(updates.publish(app, |status| status.phase = Phase::Current)),
        Err(_) => {
            return Ok(show_error(
                &updates,
                app,
                "Could not check the Cloudora release channel.",
            ))
        }
    };
    if !safe_release_url(&update.download_url) || update.signature.trim().is_empty() {
        return Ok(show_error(
            &updates,
            app,
            "The available update must specify an HTTPS download and a release signature.",
        ));
    }
    let available = updates.publish(app, |status| {
        status.phase = Phase::Available;
        status.version = Some(update.version.clone());
    });
    let automatic = matches!(action, Run::Automatic);
    match action {
        Run::Check => return Ok(available),
        Run::Install(version) if version != update.version => return Ok(available),
        Run::Automatic if !can_auto_install(app, &updates) => {
            return Ok(show_deferred(&updates, app, "Automatic installation will retry when Cloudora is idle. Save your work and switch away from Cloudora."));
        }
        _ => {}
    }

    let application = app.state::<AppState>();
    if application.file_operation.try_lock().is_err() {
        return Ok(show_deferred(
            &updates,
            app,
            "Let the Cloudora scan or transfer finish before installing.",
        ));
    }
    updates.publish(app, |status| status.phase = Phase::Downloading);
    let mut received = 0u64;
    let mut displayed = None;
    let bytes = match update
        .download(
            |chunk, total| {
                received = received.saturating_add(chunk as u64);
                let percent = total.filter(|total| *total > 0).map(|total| {
                    received
                        .saturating_mul(100)
                        .checked_div(total)
                        .unwrap_or_default()
                        .min(99) as u8
                });
                if percent != displayed {
                    displayed = percent;
                    updates.publish(app, |status| status.percent = percent);
                }
            },
            || {},
        )
        .await
    {
        Ok(bytes) => bytes,
        Err(_) => {
            return Ok(show_error(
                &updates,
                app,
                "The update could not be downloaded and verified. Try again from Settings.",
            ))
        }
    };
    if automatic && !can_auto_install(app, &updates) {
        return Ok(show_deferred(
            &updates,
            app,
            "Cloudora will retry automatic installation when the window is idle.",
        ));
    }

    let Ok(_files) = application.file_operation.try_lock() else {
        return Ok(show_deferred(
            &updates,
            app,
            "Cloudora started a scan or transfer. The update can be installed after it finishes.",
        ));
    };
    let drive = application
        .ctx
        .lock()
        .expect("Cloudora profile")
        .drive
        .clone();
    let Ok(_sign_in) = drive.try_update_guard() else {
        return Ok(show_deferred(
            &updates,
            app,
            "Finish Google sign-in before installing the update.",
        ));
    };
    let current = std::env::current_exe().ok();
    if current.as_ref().is_some_and(|path| {
        let mut processes = sysinfo::System::new();
        processes.refresh_processes_specifics(
            sysinfo::ProcessesToUpdate::All,
            true,
            sysinfo::ProcessRefreshKind::new().with_exe(sysinfo::UpdateKind::Always),
        );
        processes.processes().values().any(|process| {
            process.pid().as_u32() != std::process::id() && process.exe() == Some(path.as_path())
        })
    }) {
        return Ok(show_deferred(
            &updates,
            app,
            "Close the other Cloudora window before installing the update.",
        ));
    }

    let installing = updates.publish(app, |status| {
        status.phase = Phase::Installing;
        status.percent = Some(100);
        status.message = None;
    });
    match update.install(bytes) {
        Ok(()) => Ok(installing),
        Err(_) => Ok(show_error(
            &updates,
            app,
            "Windows could not start the verified Cloudora installer.",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_urls_require_https_and_reject_embedded_credentials() {
        for candidate in [
            "http://example.com/latest.json",
            "file:///tmp/latest.json",
            "https://user:password@example.com/latest.json",
            "https://example.com/latest.json#fragment",
        ] {
            assert!(!safe_release_url(&url::Url::parse(candidate).unwrap()));
        }
        assert!(safe_release_url(
            &url::Url::parse("https://example.com/latest.json").unwrap()
        ));
    }
}
