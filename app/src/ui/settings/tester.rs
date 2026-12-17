//! Updates and Report a Bug, in the Love group of the settings sidebar. Not part of the pinned client (its updater
//! has no page: the title bar button is all it shows), so there is no capture to match: the pages are built from the
//! settings layer's own pieces (headings, rows, radio dots, buttons, tokens) so they read as part of it.
//!
//! Updates shows what `crate::updater` is doing, which the official client keeps silent about: the version, a check
//! running or failed, the download's progress, Restart to Update once it is verified, and the channel (Stable, or
//! Nightly for every tester build). Report a Bug names the log files and who to send them to.

use super::render::radio_dot;
use super::{ButtonKind, button, color, divider};
use crate::ui::Root;
use crate::updater::{self, Channel, State};
use gpui::{AnyElement, ClipboardItem, Context, FontWeight, SharedString, div, prelude::*, px};
use std::path::{Path, PathBuf};

/// Where testers open an issue: the update repository's new-issue page (`updater::repository`).
pub(crate) fn issues_url() -> String {
    format!("{}/issues/new", updater::repository().trim_end_matches('/'))
}

/// Who testers send their logs to.
pub(crate) const CONTACT: &str = "loveuser";

fn heading(text: &'static str) -> AnyElement {
    div()
        .pb(px(20.))
        .text_size(px(24.))
        .line_height(px(32.))
        .font_weight(FontWeight(500.))
        .text_color(color("--text-strong"))
        .child(text)
        .into_any_element()
}

fn label(text: impl Into<SharedString>) -> gpui::Div {
    div()
        .text_size(px(16.))
        .line_height(px(20.))
        .font_weight(FontWeight(500.))
        .text_color(color("--text-strong"))
        .child(text.into())
}

fn subtle(text: impl Into<SharedString>) -> gpui::Div {
    div()
        .text_size(px(14.))
        .line_height(px(18.))
        .text_color(color("--text-subtle"))
        .child(text.into())
}

/// A row: label and description on the left, the controls at the end.
fn row(
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
    controls: Vec<AnyElement>,
) -> AnyElement {
    let description: SharedString = description.into();
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(16.))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(label(title))
                .when(!description.is_empty(), |this| {
                    this.child(subtle(description))
                }),
        )
        .child(div().flex_none().flex().gap(px(8.)).children(controls))
        .into_any_element()
}

fn pressable(id: &'static str, text: &'static str, kind: ButtonKind) -> gpui::Stateful<gpui::Div> {
    div()
        .id(SharedString::from(format!("{id}-press")))
        .flex_none()
        .child(button(id, text, kind))
}

/// The tester build's tag beside the version.
fn tag(text: &'static str) -> AnyElement {
    div()
        .px(px(6.))
        .h(px(18.))
        .rounded(px(4.))
        .bg(color("--background-brand"))
        .flex()
        .items_center()
        .text_size(px(12.))
        .font_weight(FontWeight(600.))
        .text_color(gpui::white())
        .child(text)
        .into_any_element()
}

/// "Последняя проверка в 18:30" in local time.
fn checked_at(seconds: u64) -> String {
    use chrono::TimeZone as _;
    chrono::Local
        .timestamp_opt(seconds as i64, 0)
        .single()
        .map(|time| format!("Последняя проверка в {}.", time.format("%H:%M")))
        .unwrap_or_default()
}

/// The status line of the Updates page: its title and description, from the updater's state and status.
pub(crate) fn status_text(state: &State, status: &updater::Status) -> (String, String) {
    let checked = status.last_checked.map(checked_at).unwrap_or_default();
    match state {
        State::Ready { version } => {
            let desc = if let Some((done, total)) = status.progress {
                format!(
                    "Загружается более новая версия ({}% из {:.1} МБ). Перезапустите для установки {version}.",
                    done.saturating_mul(100) / total.max(1),
                    total as f64 / 1_000_000.
                )
            } else if status.checking {
                "Проверка более новых обновлений... Перезапустите для установки этой версии.".to_owned()
            } else if let Some(error) = &status.error {
                format!("Перезапустите для установки. Последняя проверка не удалась: {error}. {checked}")
                    .trim()
                    .to_owned()
            } else if status.last_checked.is_some() {
                format!("Перезапустите для установки. Love откроется сам. {checked}")
            } else {
                "Перезапустите для установки. Love откроется сам.".to_owned()
            };
            (format!("Версия {version} готова к установке"), desc)
        }
        State::Downloading { version } => {
            let progress = status.progress.map_or(String::new(), |(done, total)| {
                format!(
                    " {}% из {:.1} МБ.",
                    done.saturating_mul(100) / total.max(1),
                    total as f64 / 1_000_000.
                )
            });
            (format!("Загрузка версии {version}"), format!("Будет проверено перед установкой.{progress}"))
        }
        State::NotAvailable if status.checking => ("Проверка обновлений".to_owned(), String::new()),
        State::NotAvailable if status.not_installed && cfg!(target_os = "linux") => (
            "Обновления доступны только в AppImage".to_owned(),
            "Эта копия запущена не из AppImage.".to_owned(),
        ),
        State::NotAvailable if status.not_installed => (
            "Автообновление отключено".to_owned(),
            "Клиент запущен не из установленной папки.".to_owned(),
        ),
        State::NotAvailable => match &status.error {
            Some(error) => (
                "Ошибка проверки обновлений".to_owned(),
                format!("{error}. {checked}").trim().to_owned(),
            ),
            None if status.last_checked.is_some() => ("Установлена актуальная версия Love".to_owned(), checked),
            None => (
                "Готово к проверке обновлений".to_owned(),
                format!("Источник по умолчанию: {}", updater::repository()),
            ),
        },
    }
}

/// The log files a bug report needs, as (title, description, path, whether it is a folder).
pub(crate) fn report_files() -> Vec<(&'static str, &'static str, PathBuf, bool)> {
    let Some(data) = crate::storage::data_dir() else {
        return Vec::new();
    };
    vec![
        (
            "Логи приложения",
            "Записи работы клиента (хранятся пять последних запусков).",
            crate::logging::tester_folder().unwrap_or_else(|| data.join("logs")),
            true,
        ),
        (
            "Лог сбоев",
            "Записывается, если приложение аварийно завершилось.",
            data.join("panic.log"),
            false,
        ),
        (
            "Логи голоса",
            "Записываются при включённой отладке в «Голос и видео».",
            data.join("voice"),
            true,
        ),
    ]
}

/// Shows a file in Explorer (a folder opens; a file is selected in its folder). A capture run only logs it.
fn reveal(path: &Path, cx: &mut gpui::App) {
    if crate::storage::is_capture_run() {
        tracing::info!("report a bug: reveal (capture no-op)");
        return;
    }
    if path.is_dir() {
        cx.open_with_system(path);
    } else {
        cx.reveal_path(path);
    }
}

impl Root {
    fn ensure_update_feed_editor(&mut self, cx: &mut Context<Self>) {
        if self.settings_extra.mods.update_feed.is_none() {
            let initial = crate::storage::get("update.feed")
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_default();
            let ed = cx.new(|cx| {
                let mut e = crate::editor::Editor::new(super::search::field_style(), cx);
                e.set_single_line(true);
                e.set_placeholder_message("https://github.com/namelapp/love");
                e.set_text(&initial);
                e
            });
            let sub = cx.subscribe(&ed, |_, editor, _: &crate::editor::EditorEvent, cx| {
                let text = editor.read(cx).text().trim().to_owned();
                crate::storage::set("update.feed", serde_json::json!(text));
                cx.notify();
            });
            self.settings_extra.mods.update_feed = Some(ed);
            self.settings_extra.mods.couple_subs.push(sub);
        }
        if self.settings_extra.mods.update_token.is_none() {
            let initial = crate::storage::get("update.token")
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_default();
            let ed = cx.new(|cx| {
                let mut e = crate::editor::Editor::new(super::search::field_style(), cx);
                e.set_single_line(true);
                e.set_placeholder_message("github_pat_... (только для приватного репозитория)");
                e.set_text(&initial);
                e
            });
            let sub = cx.subscribe(&ed, |_, editor, _: &crate::editor::EditorEvent, cx| {
                let text = editor.read(cx).text().trim().to_owned();
                crate::storage::set("update.token", serde_json::json!(text));
                cx.notify();
            });
            self.settings_extra.mods.update_token = Some(ed);
            self.settings_extra.mods.couple_subs.push(sub);
        }
    }

    pub(super) fn updates_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        self.ensure_update_feed_editor(cx);
        let state = updater::state();
        let status = updater::status();
        let (title, description) = status_text(&state, &status);
        let check = |cx: &mut Context<Self>| {
            pressable("updates-check", "Проверить обновления", ButtonKind::Secondary)
                .when(status.checking, |this| this.opacity(0.5))
                .on_click(cx.listener(|_, _, _, cx| {
                    updater::request_check();
                    cx.notify();
                }))
                .into_any_element()
        };
        // A ready update keeps the check beside the restart: it can still be replaced by a newer one.
        let actions = match state {
            State::Ready { .. } => vec![
                pressable("updates-restart", "Перезапустить для обновления", ButtonKind::Primary)
                    .on_click(cx.listener(|this, _, _, cx| this.update_clicked(cx)))
                    .into_any_element(),
                check(cx),
            ],
            State::Downloading { .. } => vec![div().into_any_element()],
            State::NotAvailable => vec![check(cx)],
        };
        let version = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(label(format!("Версия {}", updater::current_version())))
            .when(updater::tester_build(), |this| this.child(tag("ТЕСТ")))
            .into_any_element();
        let channel = updater::channel();
        let choice =
            |id: &'static str, choice: Channel, name: &'static str, about: &'static str| {
                div()
                    .id(id)
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .p(px(12.))
                    .rounded(px(8.))
                    .bg(color("--background-mod-subtle"))
                    .hover(|this| this.bg(color("--background-mod-normal")))
                    .child(radio_dot(channel == choice))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(label(name))
                            .child(subtle(about)),
                    )
                    .on_click(cx.listener(move |_, _, _, cx| {
                        if updater::channel() != choice {
                            updater::set_channel(choice);
                        }
                        cx.notify();
                    }))
                    .into_any_element()
            };
        let feed = format!(
            "По умолчанию обновления берутся из {} (GitHub Releases). При выходе нового тега клиент сам скачает love-setup.exe и предложит перезапуск.",
            updater::repository()
        );
        let repo_input = div()
            .w(px(340.))
            .overflow_hidden()
            .px(px(10.))
            .py(px(8.))
            .rounded(px(8.))
            .bg(super::client_theme::solid("--input-background-default"))
            .border_1()
            .border_color(color("--input-border-default"))
            .children(self.settings_extra.mods.update_feed.clone())
            .into_any_element();
        let token_input = div()
            .w(px(340.))
            .overflow_hidden()
            .px(px(10.))
            .py(px(8.))
            .rounded(px(8.))
            .bg(super::client_theme::solid("--input-background-default"))
            .border_1()
            .border_color(color("--input-border-default"))
            .children(self.settings_extra.mods.update_token.clone())
            .into_any_element();
        vec![
            heading("Обновления"),
            div()
                .flex()
                .flex_col()
                .gap(px(24.))
                .child(version)
                .child(row(
                    "Репозиторий обновлений (GitHub URL)",
                    "Оставьте пустым для использования https://github.com/namelapp/love по умолчанию.",
                    vec![repo_input],
                ))
                .child(row(
                    "GitHub-токен (для приватного репозитория)",
                    "Нужен только если репозиторий закрытый. Для публичного репозитория оставьте пустым.",
                    vec![token_input],
                ))
                .child(row(title, description, actions))
                .into_any_element(),
            divider(),
            heading("Канал"),
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(choice(
                    "updates-channel-stable",
                    Channel::Stable,
                    "Стабильный",
                    "Основные релизы.",
                ))
                .child(choice(
                    "updates-channel-nightly",
                    Channel::Nightly,
                    "Тестовый",
                    "Предварительные сборки.",
                ))
                .child(div().pt(px(8.)).child(subtle(feed)))
                .into_any_element(),
        ]
    }

    pub(super) fn report_bug_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let logging = crate::logging::tester_folder().is_some();
        let intro = div()
            .p(px(16.))
            .rounded(px(8.))
            .bg(color("--background-mod-subtle"))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(label("Логи и диагностика"))
            .child(subtle(
                "Здесь собраны файлы журналов Love на случай, если что-то пойдёт не так. Логи не содержат пароли и токены."
            ))
            .into_any_element();
        let files: Vec<AnyElement> = report_files()
            .into_iter()
            .enumerate()
            .map(|(index, (title, about, path, _))| {
                let shown = path.display().to_string();
                let (open, copy) = (path.clone(), shown.clone());
                let id = |name: &str| SharedString::from(format!("report-{name}-{index}"));
                let description = if title == "Логи приложения" && !logging {
                    "Отключено: включите запись логов ниже, если нужна диагностика.".to_owned()
                } else {
                    format!("{about}\n{shown}")
                };
                row(
                    title,
                    description,
                    vec![
                        div()
                            .id(id("open"))
                            .child(button(id("open-button"), "Открыть папку", ButtonKind::Secondary))
                            .on_click(cx.listener(move |_, _, _, cx| reveal(&open, cx)))
                            .into_any_element(),
                        div()
                            .id(id("copy"))
                            .child(button(id("copy-button"), "Копировать путь", ButtonKind::Secondary))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                                this.put_app_toast("Скопировано!".to_owned(), true, cx);
                            }))
                            .into_any_element(),
                    ],
                )
            })
            .collect();
        let keep = (!updater::tester_build()).then(|| {
            row(
                "Сохранять файл логов",
                "Включает запись журнала работы при каждом запуске Love.",
                vec![
                    super::render::plain_switch(
                        "report-keep-log".into(),
                        logging,
                        |_, on| set_keep_log(on),
                        cx,
                    )
                    .into_any_element(),
                ],
            )
        });
        vec![
            heading("Логи и диагностика"),
            intro,
            div().h(px(24.)).into_any_element(),
            div()
                .flex()
                .flex_col()
                .gap(px(24.))
                .children(files)
                .children(keep)
                .into_any_element(),
        ]
    }
}

fn set_keep_log(on: bool) {
    crate::storage::set("logging.keep", serde_json::json!(on));
    if on {
        if crate::logging::tester_folder().is_none()
            && !crate::storage::is_capture_run()
            && let Some(dir) = crate::storage::data_dir()
        {
            crate::logging::start_tester_file(&dir.join("logs"));
        }
    } else {
        crate::logging::stop_tester_file();
    }
}
