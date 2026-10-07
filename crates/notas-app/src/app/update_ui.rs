//! The "Check for Updates…" overlay: look for a newer release, then download,
//! verify and install it, relaunching Notas when done.

use super::*;
use crate::CheckForUpdates;
use crate::settings::Settings;
use crate::updater::{self, Release};

/// Automatic checks run at most this often.
const CHECK_INTERVAL_SECS: u64 = 24 * 60 * 60;
/// Wait a little after launch so the check never competes with startup.
const STARTUP_DELAY: Duration = Duration::from_secs(8);

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Remembers the outcome of a check so the hint survives a restart.
fn record_check(available: Option<&str>) {
    let mut settings = Settings::load();
    settings.last_update_check = now_secs();
    settings.available_version = available.map(str::to_string);
    settings.save();
}

pub enum UpdateState {
    Checking,
    UpToDate,
    Available(Release),
    Downloading(Release),
    Failed(String),
}

impl NotasApp {
    /// Version found by an earlier check that is still newer than this app.
    pub(super) fn persisted_update_hint() -> Option<String> {
        Settings::load()
            .available_version
            .filter(|v| updater::is_newer(v, updater::CURRENT_VERSION))
    }

    /// Quietly looks for a newer release a few seconds after launch, at most
    /// once a day. Errors are ignored; a found update shows as a status-bar hint.
    pub(super) fn spawn_startup_update_check(cx: &mut Context<Self>) {
        // A build that is not an installed app cannot update itself.
        if !Settings::load().check_updates || updater::current_bundle().is_none() {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(STARTUP_DELAY).await;
            let due = now_secs().saturating_sub(Settings::load().last_update_check)
                >= CHECK_INTERVAL_SECS;
            if !due {
                return;
            }
            let result = cx
                .background_executor()
                .spawn(async { updater::check() })
                .await;
            let Ok(found) = result else { return };
            let version = found.map(|release| release.version);
            record_check(version.as_deref());
            this.update(cx, |this, cx| {
                this.update_hint = version;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn on_check_updates(
        &mut self,
        _: &CheckForUpdates,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(self.update_state, Some(UpdateState::Downloading(_))) {
            return;
        }
        self.update_state = Some(UpdateState::Checking);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async { updater::check() })
                .await;
            this.update(cx, |this, cx| {
                this.update_state = Some(match result {
                    Ok(Some(release)) => {
                        record_check(Some(&release.version));
                        this.update_hint = Some(release.version.clone());
                        UpdateState::Available(release)
                    }
                    Ok(None) => {
                        record_check(None);
                        this.update_hint = None;
                        UpdateState::UpToDate
                    }
                    Err(err) => UpdateState::Failed(format!("{err:#}")),
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn start_update(&mut self, release: Release, cx: &mut Context<Self>) {
        self.update_state = Some(UpdateState::Downloading(release.clone()));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let staged = updater::download(&release)?;
                    updater::install_on_exit(&staged)
                })
                .await;
            this.update(cx, |this, cx| match result {
                // The helper is waiting for us to exit, then swaps and relaunches.
                Ok(()) => cx.quit(),
                Err(err) => {
                    this.update_state = Some(UpdateState::Failed(format!("{err:#}")));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn close_update_panel(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.update_state, Some(UpdateState::Downloading(_))) {
            self.update_state = None;
            cx.notify();
        }
    }

    pub(super) fn render_update_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let state = self.update_state.as_ref();
        let can_install = updater::current_bundle().is_some();

        let title = match state {
            Some(UpdateState::Available(_)) => "Update available",
            Some(UpdateState::Downloading(_)) => "Installing update",
            Some(UpdateState::Failed(_)) => "Update failed",
            _ => "Check for Updates",
        };

        let mut body = v_flex().gap_3();
        let mut actions = h_flex().gap_2().justify_end();
        match state {
            Some(UpdateState::Checking) | None => {
                body = body.child("Checking for updates…");
            }
            Some(UpdateState::UpToDate) => {
                body = body.child(format!(
                    "Notas {} is the latest version.",
                    updater::CURRENT_VERSION
                ));
            }
            Some(UpdateState::Available(release)) => {
                body = body.child(format!(
                    "Notas {} is available. You have {}.",
                    release.version,
                    updater::CURRENT_VERSION
                ));
                if !release.notes.is_empty() {
                    body = body.child(
                        div()
                            .max_h(px(180.))
                            .overflow_hidden()
                            .p_3()
                            .rounded_md()
                            .bg(theme.muted)
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(release.notes.clone()),
                    );
                }
                if !can_install {
                    body = body.child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("This build is not an installed app, so it cannot update itself."),
                    );
                }
                let page = release.page_url.clone();
                actions = actions.child(
                    Button::new("update-page")
                        .ghost()
                        .label("View release")
                        .on_click(move |_, _, cx| cx.open_url(&page)),
                );
                if can_install {
                    let release = release.clone();
                    actions = actions.child(
                        Button::new("update-install")
                            .primary()
                            .label("Download and Install")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.start_update(release.clone(), cx)
                            })),
                    );
                }
            }
            Some(UpdateState::Downloading(release)) => {
                body = body.child(format!(
                    "Downloading and verifying Notas {}. Notas will restart when it is done.",
                    release.version
                ));
            }
            Some(UpdateState::Failed(message)) => {
                body = body.child(
                    div()
                        .text_color(theme.danger)
                        .child(message.clone()),
                );
                actions = actions.child(
                    Button::new("update-retry")
                        .ghost()
                        .label("Try Again")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.on_check_updates(&CheckForUpdates, window, cx)
                        })),
                );
            }
        }
        if !matches!(state, Some(UpdateState::Downloading(_))) {
            actions = actions.child(
                Button::new("update-close")
                    .ghost()
                    .label("Close")
                    .on_click(cx.listener(|this, _, _, cx| this.close_update_panel(cx))),
            );
        }

        div()
            .id("update-backdrop")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui_kit::hsla(0., 0., 0., 0.5))
            .on_click(cx.listener(|this, _, _, cx| this.close_update_panel(cx)))
            .child(
                v_flex()
                    .id("update-card")
                    .occlude()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .w(px(440.))
                    .gap_4()
                    .p_6()
                    .rounded_lg()
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.popover)
                    .text_color(theme.popover_foreground)
                    .child(div().text_lg().font_semibold().child(title))
                    .child(div().text_sm().child(body))
                    .child(actions),
            )
    }
}
