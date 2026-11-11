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
        self.set_presence(super::modal::update, true, None, cx);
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
            self.set_presence(
                super::modal::update,
                false,
                Some(|app| app.update_state = None),
                cx,
            );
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
                            .rounded_lg()
                            .bg(theme.muted.opacity(0.6))
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(release.notes.clone()),
                    );
                }
                if !can_install {
                    body =
                        body.child(div().text_xs().text_color(theme.muted_foreground).child(
                            "This build is not an installed app, so it cannot update itself.",
                        ));
                }
                let page = release.page_url.clone();
                actions = actions.child(
                    Button::new("update-page")
                        .ghost()
                        .rounded_full()
                        .label("View release")
                        .on_click(move |_, _, cx| cx.open_url(&page)),
                );
                if can_install {
                    let release = release.clone();
                    actions = actions.child(
                        Button::new("update-install")
                            .primary()
                            .rounded_full()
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
                body = body.child(div().text_color(theme.danger).child(message.clone()));
                actions = actions.child(
                    Button::new("update-retry")
                        .ghost()
                        .rounded_full()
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
                    .rounded_full()
                    .label("Close")
                    .on_click(cx.listener(|this, _, _, cx| this.close_update_panel(cx))),
            );
        }

        let icon = match state {
            Some(UpdateState::Failed(_)) => (IconName::TriangleAlert, theme.danger),
            Some(UpdateState::Available(_)) | Some(UpdateState::Downloading(_)) => {
                (IconName::Download, super::modal::TINT_GREEN)
            }
            _ => (IconName::RefreshCw, super::modal::TINT_BLUE),
        };
        let can_close = !matches!(state, Some(UpdateState::Downloading(_)));
        let shown = self.update_popup.shown();
        super::modal::backdrop_motion(
            "update-motion",
            shown,
            super::modal::modal_backdrop("update-backdrop")
                .on_click(cx.listener(|this, _, _, cx| this.close_update_panel(cx)))
                .child(super::modal::card_motion(
                    "update-card-motion",
                    shown,
                    self.modal_card("update-card", 460., cx)
                        .child(super::modal::modal_header(
                            icon.0,
                            icon.1,
                            title,
                            None,
                            can_close.then(|| {
                                super::modal::close_button("update-x").on_click(
                                    cx.listener(|this, _, _, cx| this.close_update_panel(cx)),
                                )
                            }),
                            &theme,
                        ))
                        .child(div().text_sm().child(body))
                        .child(actions),
                    16.,
                )),
        )
    }
}
