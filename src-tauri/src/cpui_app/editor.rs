use super::{connection::Connection, mapping::Mapping, pages::panel, workspace::id, *};
use crate::profile_transfer::{preview_profiles_import_from_files, TunnelMapping};
use anyhow::{ensure, Result};

pub(super) enum AfterSave {
    Close,
    Draft,
    Test(String),
}

pub(super) enum Editor {
    Service(Box<Mapping>),
    Tunnel(Box<Connection>),
    Profiles(Workspace, Option<usize>),
    Settings(BehaviorSettings, String),
    Import(ProfilesFile, Vec<TunnelMapping>),
}

fn field(ui: &mut Ui<'_>, label: &str, value: &mut String, placeholder: &str) {
    ui.column().w_fill().gap(7).children(|ui| {
        ui.text(label).text_sm().muted();
        ui.text_input(value)
            .aria_label(label)
            .placeholder(placeholder)
            .w_fill();
    });
}

impl Editor {
    pub fn service(row: ServiceConfig) -> Self {
        Self::Service(Box::new(Mapping::new(row, false)))
    }
    pub fn duplicate(row: ServiceConfig) -> Self {
        Self::Service(Box::new(Mapping::new(row, true)))
    }
    pub fn tunnel(tunnel: TunnelConfig) -> Self {
        Self::Tunnel(Box::new(Connection::new(tunnel)))
    }
    pub fn profiles(data: &Workspace) -> Self {
        Self::Profiles(data.clone(), None)
    }
    pub fn settings(b: BehaviorSettings) -> Self {
        Self::Settings(b.clone(), b.health_interval.to_string())
    }
    pub fn import(file: ProfilesFile, data: &Workspace) -> Result<Self> {
        let preview = preview_profiles_import_from_files(
            &data.settings,
            &data.profiles,
            file.clone(),
            vec![],
        )?;
        let mappings = preview
            .missing_tunnels
            .into_iter()
            .map(|m| TunnelMapping {
                source_tunnel_id: m.source_tunnel_id,
                target_tunnel_id: String::new(),
            })
            .collect();
        Ok(Self::Import(file, mappings))
    }
    pub fn title(&self, data: &Workspace) -> &'static str {
        match self {
            Self::Service(f) => f.title(data),
            Self::Tunnel(f) => {
                if f.is_new(data) {
                    "新增 SSH 隧道"
                } else {
                    "编辑 SSH 隧道"
                }
            }
            Self::Profiles(..) => "环境管理",
            Self::Settings(..) => "编辑设置",
            Self::Import(..) => "导入预览",
        }
    }
    pub fn dirty(&self, data: &Workspace) -> bool {
        match self {
            Self::Service(f) => f.dirty(),
            Self::Tunnel(f) => f.dirty(data),
            Self::Profiles(d, _) => {
                d.settings.current_profile_id != data.settings.current_profile_id
                    || profile_fields(d).ne(profile_fields(data))
            }
            Self::Settings(b, interval) => {
                *interval != data.settings.behavior.health_interval.to_string()
                    || serde_json::to_value(b).ok()
                        != serde_json::to_value(&data.settings.behavior).ok()
            }
            Self::Import(_, mappings) => mappings.iter().any(|m| !m.target_tunnel_id.is_empty()),
        }
    }

    fn build(&mut self, data: &Workspace) -> Result<Job> {
        let next = match self {
            Self::Service(_) => unreachable!("service changes are applied to a draft"),
            Self::Tunnel(f) => return f.build(data),
            Self::Profiles(d, focus) => {
                if let Some((i, error)) = profile_problem(d, data) {
                    *focus = Some(i);
                    anyhow::bail!(error);
                }
                let mut next = d.clone();
                for profile in &mut next.profiles.profiles {
                    profile.name = profile.name.trim().into();
                }
                next
            }
            Self::Settings(b, interval) => {
                let seconds = interval.trim().parse::<u64>().unwrap_or(u64::MAX);
                ensure!(
                    seconds == 0 || (15..=3600).contains(&seconds),
                    "健康检查间隔应为 0 或 15 到 3600 秒"
                );
                let mut next = data.clone();
                next.settings.behavior = b.clone();
                next.settings.behavior.health_interval = seconds;
                next
            }
            Self::Import(file, mappings) => {
                let preview = preview_profiles_import_from_files(
                    &data.settings,
                    &data.profiles,
                    file.clone(),
                    mappings.clone(),
                )?;
                ensure!(preview.can_apply, "请先为所有缺失隧道选择本机隧道");
                return Ok(Job::Import(file.clone(), mappings.clone()));
            }
        };
        next.validate(data)?;
        Ok(Job::Save(Box::new(next), None))
    }

    fn save(&mut self, desk: &mut Desk, action: AfterSave) {
        let job = match self.build(&desk.view.data) {
            Ok(job) => job,
            Err(e) => {
                let in_form = match self {
                    Self::Tunnel(form) => form.invalid_field(),
                    Self::Profiles(_, focus) => focus.is_some(),
                    _ => false,
                };
                if in_form {
                    desk.notice = None;
                } else {
                    desk.error(e);
                }
                return;
            }
        };
        if let Self::Profiles(next, _) = self {
            let removed = desk
                .view
                .data
                .profiles
                .profiles
                .iter()
                .filter(|p| !next.profiles.profiles.iter().any(|n| n.id == p.id))
                .collect::<Vec<_>>();
            if !removed.is_empty() {
                let count: usize = removed.iter().map(|p| p.services.len()).sum();
                let names = removed
                    .iter()
                    .map(|p| p.name.as_str())
                    .collect::<Vec<_>>()
                    .join("、");
                desk.confirm = Some((
                    format!("保存将删除环境「{names}」及其中的 {count} 个服务。原配置会先备份。"),
                    Action::Run(job),
                ));
                return;
            }
        }
        desk.submit(job);
        if desk.busy {
            desk.after_save = Some(action);
        }
    }

    pub fn render(&mut self, desk: &mut Desk, ui: &mut Ui<'_>) -> bool {
        let compact = ui.window_size().1 < 680.;
        let pad = if compact { 14 } else { 22 };
        ui.scroll().fill().scrollbar_gutter().children(|ui| {
            ui.column()
                .w_fill()
                .p(pad)
                .gap(14)
                .disabled(desk.busy)
                .children(|ui| match self {
                    Self::Service(f) => f.render(desk, ui),
                    Self::Tunnel(f) => f.render(desk, ui),
                    Self::Profiles(d, focus) => profiles(d, &desk.view.data, focus.take(), ui),
                    Self::Settings(b, interval) => settings(b, interval, ui, desk.has_tray()),
                    Self::Import(file, mappings) => {
                        import_preview(file, mappings, &desk.view.data, ui)
                    }
                });
        });
        let shortcuts = !desk.busy && ui.input().preedit.is_empty();
        let mut cancel = shortcuts && ui.key_pressed(cpui::Key::Escape);
        let pending = matches!(self, Self::Service(form) if form.suggesting());
        let mut save = !pending && shortcuts && ui.shortcut_pressed(cpui::Shortcut::command('s'));
        let mut action = AfterSave::Close;
        let service = matches!(self, Self::Service(_));
        let mut another = false;
        let dirty = self.dirty(desk.data());
        let t = ui.theme();
        ui.row()
            .w_fill()
            .px(pad)
            .py(if compact { 12 } else { 16 })
            .bg(t.surface)
            .gap(10)
            .items_center()
            .disabled(desk.busy)
            .children(|ui| {
                if service {
                    ui.text(if dirty {
                        "有修改   ·   Ctrl+S 应用到草稿"
                    } else {
                        "应用后在列表统一保存"
                    })
                    .text_sm()
                    .muted();
                } else if dirty {
                    ui.text("有未保存的修改")
                        .text_sm()
                        .font_medium()
                        .text_color(if t.is_dark() {
                            Color::hex(0x93b8ff)
                        } else {
                            t.accent
                        });
                } else {
                    ui.text("Esc 取消   ·   Ctrl+S 保存").muted().text_sm();
                }
                ui.spacer();
                cancel |= ui.button("取消").ghost().clicked();
                match self {
                    Self::Service(_)
                        if ui
                            .button("应用并新增")
                            .outline()
                            .disabled(pending)
                            .clicked() =>
                    {
                        another = true;
                        save = true;
                    }
                    Self::Tunnel(f)
                        if f.enabled() && ui.button("保存并测试").outline().clicked() =>
                    {
                        action = AfterSave::Test(f.id().to_owned());
                        save = true;
                    }
                    _ => {}
                }
                let label = if service {
                    "应用到草稿"
                } else if matches!(self, Self::Import(..)) {
                    "确认导入"
                } else {
                    "保存配置"
                };
                save |= ui.button(label).primary().disabled(pending).clicked();
            });
        if cancel && !desk.busy {
            if !dirty {
                desk.notice = None;
                return false;
            }
            desk.leave = Some(desk.page);
        } else if save && !desk.busy {
            ui.request_repaint();
            if let Self::Service(form) = self {
                if desk.locked() {
                    return true;
                }
                match form.candidate(desk.data()) {
                    Ok(row) => {
                        let next = another.then(|| (row.group.clone(), row.tunnel_id.clone()));
                        desk.apply_row(row);
                        if let Some((group, tunnel_id)) = next {
                            let mut row = desk.data().new_service();
                            row.group = group;
                            row.tunnel_id = tunnel_id;
                            desk.open(Editor::service(row));
                            ui.toast("已应用到草稿，可继续新增").success();
                        }
                        return false;
                    }
                    Err(e) if !form.invalid_field() => desk.error(e),
                    Err(_) => desk.notice = None,
                }
            } else {
                self.save(desk, action);
            }
        }
        true
    }
}

// Only metadata is editable here. Comparing it avoids serializing every service on every frame.
fn profile_fields(data: &Workspace) -> impl Iterator<Item = (&str, &str, bool)> {
    data.profiles
        .profiles
        .iter()
        .map(|p| (p.id.as_str(), p.name.as_str(), p.enabled))
}

fn profile_problem(data: &Workspace, saved: &Workspace) -> Option<(usize, String)> {
    for (i, (id, name, _)) in profile_fields(data).enumerate() {
        let name = name.trim();
        if name.is_empty() {
            return Some((i, "请填写环境名称".into()));
        }
        if profile_fields(saved)
            .any(|(old_id, old_name, _)| old_id == id && old_name.trim() == name)
        {
            continue;
        }
        if profile_fields(data).any(|(other, label, _)| {
            other != id && label.trim().to_lowercase() == name.to_lowercase()
        }) {
            return Some((i, format!("已存在「{name}」，请使用不同的环境名称")));
        }
    }
    None
}

fn profiles(data: &mut Workspace, saved: &Workspace, focus: Option<usize>, ui: &mut Ui<'_>) {
    panel(ui, |ui| {
        let mut added = false;
        ui.row()
            .w_fill()
            .items_center()
            .justify_between()
            .children(|ui| {
                ui.heading("环境列表");
                if ui.button("新增环境").icon(Icon::Plus).outline().clicked() {
                    let key = id("profile");
                    data.settings.current_profile_id = key.clone();
                    added = true;
                    let mut name = String::from("新环境");
                    let mut n = 2;
                    while profile_fields(data).any(|(_, label, _)| label.trim() == name) {
                        name = format!("新环境 {n}");
                        n += 1;
                    }
                    data.profiles.profiles.push(ServiceProfile {
                        id: key,
                        name,
                        enabled: true,
                        services: vec![],
                    });
                }
            });
        let problem = profile_problem(data, saved);
        let mut remove = None;
        let len = data.profiles.profiles.len();
        for (i, p) in data.profiles.profiles.iter_mut().enumerate() {
            ui.key(&p.id, |ui| {
                ui.row().gap(12).items_center().w_fill().children(|ui| {
                    let input = ui
                        .text_input(&mut p.name)
                        .w_fill()
                        .placeholder("环境名称")
                        .response();
                    if (added && i == len - 1) || focus == Some(i) {
                        ui.focus(&input);
                        ui.select_text(&input, 0..p.name.len());
                    }
                    ui.text(format!("{} 个服务", p.services.len())).muted();
                    ui.checkbox(&mut p.enabled, "启用");
                    let current = data.settings.current_profile_id == p.id;
                    if ui
                        .button(if current {
                            "当前环境"
                        } else {
                            "设为当前"
                        })
                        .small()
                        .outline()
                        .disabled(current)
                        .clicked()
                    {
                        data.settings.current_profile_id = p.id.clone();
                    }
                    if ui
                        .button("移除")
                        .small()
                        .ghost()
                        .disabled(len == 1)
                        .clicked()
                    {
                        remove = Some(i);
                    }
                });
                if let Some((_, message)) = problem.as_ref().filter(|(ix, _)| *ix == i) {
                    let danger = ui.theme().danger;
                    ui.text(message).text_sm().w_fill().text_color(danger);
                }
            });
        }
        if let Some(i) = remove {
            let removed = data.profiles.profiles.remove(i);
            if data.settings.current_profile_id == removed.id {
                data.settings.current_profile_id = data.profiles.profiles[0].id.clone();
            }
        }
    });
}

fn settings(b: &mut BehaviorSettings, interval: &mut String, ui: &mut Ui<'_>, tray: bool) {
    panel(ui, |ui| {
        ui.heading("外观与窗口");
        ui.row().gap(18).w_fill().children(|ui| {
            ui.select(
                &mut b.theme_mode,
                &[
                    (ThemeMode::System, "跟随系统"),
                    (ThemeMode::Light, "浅色"),
                    (ThemeMode::Dark, "深色"),
                ],
            )
            .w_fill();
            let mut close = vec![
                (CloseAction::Ask, "关闭时询问"),
                (CloseAction::Exit, "关闭时退出"),
            ];
            if tray {
                close.push((CloseAction::MinimizeToTray, "关闭时最小化到托盘"));
            }
            ui.select(&mut b.close_action, &close).w_fill();
        });
        if tray {
            ui.checkbox(&mut b.start_minimized, "启动时最小化到托盘");
        }
    });
    panel(ui, |ui| {
        ui.heading("连接与清理");
        ui.select(
            &mut b.start_mode,
            &[
                (StartMode::Strict, "严格模式 · 必须全部启动"),
                (StartMode::Partial, "容错模式 · 跳过异常服务"),
            ],
        )
        .w_fill();
        ui.checkbox(&mut b.auto_start_profile, "打开应用后自动启动当前环境");
        ui.checkbox(
            &mut b.auto_repair_on_start,
            "启动时清理残留的受管 hosts 映射",
        );
        ui.checkbox(&mut b.cleanup_on_exit, "退出时清理受管 hosts 映射");
        field(
            ui,
            "健康检查间隔（秒，0 表示关闭，范围 15–3600）",
            interval,
            "60",
        );
        ui.checkbox(&mut b.health_notifications, "服务连续三次检测失败时通知我");
    });
}

fn import_preview(
    file: &ProfilesFile,
    mappings: &mut [TunnelMapping],
    data: &Workspace,
    ui: &mut Ui<'_>,
) {
    panel(ui, |ui| {
        ui.heading("服务合并预览");
        let mut options = vec![(String::new(), "请选择本机隧道".to_string())];
        options.extend(
            data.settings
                .tunnels
                .iter()
                .map(|t| (t.id.clone(), t.name.clone())),
        );
        for m in mappings.iter_mut() {
            ui.row().w_fill().items_center().gap(14).children(|ui| {
                ui.text(format!("来源隧道  {}", m.source_tunnel_id))
                    .w_fill()
                    .truncate();
                ui.select(&mut m.target_tunnel_id, &options).w_fill();
            });
        }
        match preview_profiles_import_from_files(
            &data.settings,
            &data.profiles,
            file.clone(),
            mappings.to_vec(),
        ) {
            Ok(p) => {
                ui.text(format!(
                    "{} 个环境，{} 个服务  ·  新增 {}  ·  更新 {}  ·  跳过 {}",
                    p.profile_count,
                    p.service_count,
                    p.added_service_count,
                    p.updated_service_count,
                    p.skipped_service_count
                ))
                .w_fill();
                for item in p.overwrites {
                    ui.text(format!(
                        "覆盖  {}  ·  {}:{} → {}:{}",
                        item.old_name,
                        item.old_domain,
                        item.old_port,
                        item.new_domain,
                        item.new_port
                    ))
                    .w_fill();
                }
                for item in p.conflicts {
                    ui.text(format!("跳过  {}  ·  {}", item.service_name, item.reason))
                        .w_fill();
                }
            }
            Err(e) => {
                ui.text(e).w_fill();
            }
        }
    });
}
