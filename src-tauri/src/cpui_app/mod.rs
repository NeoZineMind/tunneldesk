mod backend;
mod batch;
mod connection;
mod draft;
mod editor;
mod mapping;
mod pages;
mod reorder;
#[cfg(test)]
mod tests;
mod update;
mod workspace;

use crate::{model::*, single_instance};
use backend::{Event, Job, Question, Sink, Snapshot};
use cpui::{App, AppControl, Bitmap, Color, IconName as Icon, Locale, Options, Theme, Ui, Window};
use draft::{Action, Draft};
use editor::{AfterSave, Editor};
use std::sync::{mpsc, Arc, OnceLock};
use workspace::Workspace;

#[derive(Copy, Clone, PartialEq, Eq, Hash)]
enum Page {
    Overview,
    Services,
    Tunnels,
    Diagnostics,
    Logs,
    Settings,
}

const PAGES: [(Page, Icon, &str); 6] = [
    (Page::Overview, Icon::Home, "运行概览"),
    (Page::Services, Icon::Layers, "服务映射"),
    (Page::Tunnels, Icon::Server, "SSH 隧道"),
    (Page::Diagnostics, Icon::Shield, "连接诊断"),
    (Page::Logs, Icon::FileText, "运行日志"),
    (Page::Settings, Icon::Settings, "应用设置"),
];

struct Desk {
    view: Snapshot,
    loaded: bool,
    busy: bool,
    page: Page,
    editor: Option<Editor>,
    edit_session: u64,
    leave: Option<Page>,
    after_save: Option<AfterSave>,
    notice: Option<(bool, String)>,
    confirm: Option<(String, Action)>,
    draft: Draft,
    pending: Option<Action>,
    batch: batch::Batch,
    reorder: reorder::Reorder,
    question: Option<Question>,
    exit: bool,
    hide: bool,
    first: bool,
    filter: String,
    log_filter: String,
    level: usize,
    logs: Vec<LogEntry>,
    selected_log: Option<String>,
    issues: Vec<StartupIssue>,
    updates: update::Updates,
    login: Option<Result<bool, String>>,
    tx: mpsc::Sender<Job>,
    rx: mpsc::Receiver<Event>,
    sink: Sink,
    logo: Bitmap,
    #[cfg(windows)]
    tray: Option<tray_icon::TrayIcon>,
}

fn theme(dark: bool) -> Theme {
    let mut t = if dark {
        Theme::dark().with_accent(Color::hex(0x3267d6))
    } else {
        Theme::light().with_accent(Color::hex(0x225edb))
    };
    t.background = Color::hex(if dark { 0x10151e } else { 0xf4f6fa });
    t.surface = Color::hex(if dark { 0x19202c } else { 0xffffff });
    t.muted = Color::hex(if dark { 0x212c3e } else { 0xeaf0f8 });
    t.muted_foreground = Color::hex(if dark { 0xa2b2ce } else { 0x5b6a80 });
    t.border = Color::hex(if dark { 0x2a3649 } else { 0xdde4ee });
    t.accent_foreground = Color::hex(0xffffff);
    t.radius = 8.0;
    t
}

impl Desk {
    fn new() -> (Self, mpsc::Receiver<Job>) {
        let (events, rx) = mpsc::channel();
        let (tx, requests) = mpsc::channel();
        let sink = Sink {
            tx: events,
            wake: Arc::new(OnceLock::new()),
        };
        (
            Self {
                view: Snapshot::default(),
                loaded: false,
                busy: false,
                page: Page::Overview,
                editor: None,
                edit_session: 0,
                leave: None,
                after_save: None,
                notice: None,
                confirm: None,
                draft: Default::default(),
                pending: None,
                batch: Default::default(),
                reorder: Default::default(),
                question: None,
                exit: false,
                hide: false,
                first: true,
                filter: String::new(),
                log_filter: String::new(),
                level: 0,
                logs: vec![],
                selected_log: None,
                issues: vec![],
                updates: Default::default(),
                login: None,
                tx,
                rx,
                sink,
                logo: Bitmap::from_png(include_bytes!("../../icons/64x64.png"))
                    .expect("embedded icon"),
                #[cfg(windows)]
                tray: None,
            },
            requests,
        )
    }
    fn has_tray(&self) -> bool {
        #[cfg(windows)]
        {
            self.tray.is_some()
        }
        #[cfg(not(windows))]
        {
            false
        }
    }
    fn send_job(&mut self, job: Job) {
        if self.busy {
            return;
        }
        self.notice = None;
        if self.tx.send(job).is_err() {
            self.error("后台服务不可用，请重新打开应用");
        } else {
            self.busy = true;
        }
    }
    fn error(&mut self, text: impl ToString) {
        self.notice = Some((true, text.to_string()));
    }
    fn ask_exit(&mut self) {
        if self.pending.is_some() || self.busy {
            return;
        }
        if self.draft.dirty && self.editor.is_none() && self.confirm.is_none() && !self.batch.open()
        {
            self.submit(Job::Quit);
        } else {
            self.exit = true;
        }
    }
    fn navigate(&mut self, page: Page) {
        if self.editor.as_ref().is_some_and(|e| e.dirty(self.data())) {
            self.leave = Some(page);
            return;
        }
        self.editor = None;
        self.reset_selection();
        self.page = page;
        self.notice = None;
        if page == Page::Logs {
            self.submit(Job::Logs);
        }
    }
    fn locked(&self) -> bool {
        self.busy || self.view.status.running || !self.loaded
    }

    fn process(&mut self, event: Event, app: &mut AppControl<'_>) {
        match event {
            #[cfg(windows)]
            Event::TrayTheme(dark) => {
                if let Some(tray) = &self.tray {
                    if let Err(error) =
                        tray_icon(dark).and_then(|icon| Ok(tray.set_icon(Some(icon))?))
                    {
                        tracing::warn!("Could not update tray icon: {error}");
                    }
                }
            }
            Event::Show | Event::AskQuit => {
                app.show_window(Window::MAIN);
                app.focus_window(Window::MAIN);
                if matches!(event, Event::AskQuit) {
                    self.ask_exit();
                }
            }
            Event::Committed(data) => {
                if !self.draft.dirty {
                    self.draft = Draft::default();
                }
                self.view.data = *data;
            }
            Event::Ready(snapshot) => {
                if self.view.data.settings.current_profile_id
                    != snapshot.data.settings.current_profile_id
                {
                    self.filter.clear();
                }
                if !self.draft.dirty {
                    self.draft = Draft::default();
                }
                self.reset_selection();
                self.view = *snapshot;
                if self.first && self.has_tray() && self.view.data.settings.behavior.start_minimized
                {
                    self.hide = true;
                }
                self.first = false;
                self.loaded = true;
                // A refresh can follow a partial save. Wait for Done before
                // closing the form so a failed credential write can be retried.
                self.issues.clear();
            }
            Event::Live(rows) => {
                for row in rows {
                    if let Some(old) = self
                        .view
                        .status
                        .services
                        .iter_mut()
                        .find(|old| old.service_id == row.service_id)
                    {
                        *old = row
                    }
                }
            }
            Event::Status(s) => {
                if s.startup_report
                    .as_ref()
                    .is_some_and(|r| r.outcome != StartupOutcome::Complete)
                    && self.editor.is_none()
                {
                    self.page = Page::Diagnostics;
                    self.hide = false;
                    app.show_window(Window::MAIN);
                }
                self.view.status = *s;
                self.issues.clear();
            }
            Event::Issues(list) => self.issues = list,
            Event::Logs(rows) => self.logs = rows,
            Event::Listener(result) => {
                if let Some(Editor::Service(f)) = &mut self.editor {
                    f.receive(result);
                }
            }
            Event::Login(result) => self.login = Some(result),
            Event::Prompt(q) => {
                self.hide = false;
                app.show_window(Window::MAIN);
                app.focus_window(Window::MAIN);
                self.question = Some(q);
            }
            Event::CheckDue => self.check_updates(),
            Event::Checked(result) => self.update_checked(result),
            Event::Download(percent) => self.updates.percent = percent,
            Event::Done(result) => {
                self.updates.cancel = None;
                self.busy = false;
                let after = self.after_save.take();
                match result {
                    Err(e) => {
                        self.hide = false;
                        app.show_window(Window::MAIN);
                        self.error(e);
                    }
                    Ok(msg) => {
                        if !msg.is_empty() {
                            self.notice = Some((false, msg));
                        }
                        if let Some(action) = after {
                            self.editor = None;
                            match action {
                                AfterSave::Close => {}
                                AfterSave::Test(id) => self.submit(Job::Test(id)),
                                AfterSave::Draft => self.finish_draft(),
                            }
                        }
                    }
                }
            }
            Event::Quit => app.quit(),
        }
    }
}

impl App for Desk {
    fn update(&mut self, app: &mut AppControl<'_>) {
        if self.sink.wake.set(app.waker()).is_ok() {
            #[cfg(windows)]
            match tray(self.sink.clone()) {
                Ok(t) => self.tray = Some(t),
                Err(e) => tracing::warn!("Tray unavailable: {e}"),
            }
        }
        while let Ok(event) = self.rx.try_recv() {
            self.process(event, app);
        }
        if std::mem::take(&mut self.hide) && self.has_tray() {
            app.hide_window(Window::MAIN);
        }
    }

    fn close_requested(&mut self, _: Window) -> bool {
        if let Some(q) = self.question.take() {
            let _ = q.reply.send(false);
        } else if self.busy || self.pending.is_some() {
            // A second close must not replace the action waiting on a save.
            return false;
        } else if self.editor.is_some() || self.confirm.is_some() || self.batch.open() {
            self.ask_exit();
        } else {
            match self.view.data.settings.behavior.close_action {
                CloseAction::MinimizeToTray if self.has_tray() => self.hide = true,
                CloseAction::Exit => self.submit(Job::Quit),
                _ => self.ask_exit(),
            }
        }
        if let Some(w) = self.sink.wake.get() {
            w.wake();
        }
        false
    }

    fn ui(&mut self, ui: &mut Ui<'_>) {
        ui.set_appearance(match self.view.data.settings.behavior.theme_mode {
            ThemeMode::System => cpui::Appearance::System,
            ThemeMode::Light => cpui::Appearance::Light,
            ThemeMode::Dark => cpui::Appearance::Dark,
        });
        let t = ui.theme();
        if self.question.is_some()
            || self.exit
            || self.confirm.is_some()
            || self.leave.is_some()
            || self.pending.is_some()
            || self.batch.open()
        {
            ui.column().fill().center().children(|ui| {
                let w = (ui.window_size().0 - 64.0).min(620.0);
                ui.column()
                    .w(w)
                    .bg(t.surface)
                    .border(1, t.border)
                    .rounded(14)
                    .p(28)
                    .gap(18)
                    .children(|ui| {
                        self.confirmation(ui);
                    });
            });
            return;
        }
        ui.row().fill().children(|ui| {
            self.sidebar(ui);
            ui.column().fill().children(|ui| {
                self.toolbar(ui);
                if let Some((error, message)) = self.notice.as_ref() {
                    let mut dismiss = false;
                    ui.row()
                        .w_fill()
                        .px(26)
                        .py(10)
                        .items_center()
                        .gap(10)
                        .bg(t.muted)
                        .children(|ui| {
                            ui.text(message)
                                .w_fill()
                                .selectable()
                                .text_color(if *error { t.danger } else { t.foreground });
                            if ui.button("关闭").ghost().small().clicked() {
                                dismiss = true;
                            }
                        });
                    if dismiss {
                        self.notice = None;
                    }
                }
                if !self.loaded {
                    ui.column().fill().center().gap(14).children(|ui| {
                        if self.busy {
                            ui.heading("正在加载本机配置…");
                        } else {
                            ui.heading("无法读取配置");
                            ui.text("请检查配置文件。修复后可以重新加载。").muted();
                            if ui.button("重新读取").icon(Icon::Refresh).clicked() {
                                self.submit(Job::Load(false));
                            }
                        }
                    });
                } else {
                    let key = (
                        self.page,
                        self.editor.as_ref().map(|_| self.edit_session),
                        self.view.data.settings.current_profile_id.clone(),
                    );
                    ui.key(key, |ui| {
                        if let Some(mut editor) = self.editor.take() {
                            if editor.render(self, ui) {
                                self.editor = Some(editor);
                            }
                        } else {
                            self.page_body(ui);
                            self.draft_bar(ui);
                        }
                    });
                }
            });
        });
    }
}

#[cfg(windows)]
fn tray_icon(dark: bool) -> anyhow::Result<tray_icon::Icon> {
    let image = crate::windows_tray::image(dark)?;
    let (w, h) = (image.width(), image.height());
    Ok(tray_icon::Icon::from_rgba(image.into_rgba_data(), w, h)?)
}

#[cfg(windows)]
fn tray(sink: Sink) -> anyhow::Result<tray_icon::TrayIcon> {
    use tray_icon::{
        menu::{Menu, MenuEvent, MenuItem},
        MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent,
    };
    let dark = crate::windows_tray::dark_taskbar();
    let menu = Menu::new();
    let show = MenuItem::new("打开 TunnelDesk", true, None);
    let quit = MenuItem::new("退出", true, None);
    menu.append_items(&[&show, &quit])?;
    let tray = TrayIconBuilder::new()
        .with_tooltip("TunnelDesk")
        .with_icon(tray_icon(dark)?)
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .build()?;
    let theme_sink = sink.clone();
    crate::windows_tray::watch_theme(dark, move |next| theme_sink.send(Event::TrayTheme(next)));
    let exit_id = quit.id().clone();
    let menu_sink = sink.clone();
    MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
        menu_sink.send(if event.id == exit_id {
            Event::AskQuit
        } else {
            Event::Show
        });
    }));
    TrayIconEvent::set_event_handler(Some(move |event| {
        if matches!(
            event,
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            }
        ) {
            sink.send(Event::Show)
        }
    }));
    Ok(tray)
}

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    if single_instance::notify_existing_instance() {
        return Ok(());
    }
    crate::init_logging();
    let (mut desk, requests) = Desk::new();
    let wake = desk.sink.clone();
    single_instance::start_wake_listener(move || wake.send(Event::Show));
    let worker = backend::spawn(desk.sink.clone(), requests)?;
    desk.submit(Job::Load(true));
    let options = Options::new("TunnelDesk")
        .size(1160, 760)
        .min_size(920, 620)
        .locale(Locale::zh_cn())
        .themes(theme(false), theme(true))
        .icon(desk.logo.clone());
    let result = cpui::run(options, desk);
    worker.join().map_err(|_| "TunnelDesk worker stopped")?;
    result?;
    Ok(())
}
