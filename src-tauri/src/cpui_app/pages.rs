use super::*;
use crate::error::AppResult;
use crate::{config, validation};
use cpui::FileDialog;

pub(super) fn panel(ui: &mut Ui<'_>, draw: impl FnOnce(&mut Ui<'_>)) {
    let t = ui.theme();
    let compact = ui.window_size().1 < 680.;
    ui.column()
        .w_fill()
        .p(if compact { 15 } else { 20 })
        .gap(if compact { 10 } else { 14 })
        .bg(t.surface)
        .border(1, t.border)
        .rounded(12)
        .children(draw);
}

fn badge(ui: &mut Ui<'_>, text: &str, ok: bool) {
    let dark = ui.theme().is_dark();
    let t = ui.theme();
    let color = if ok {
        Color::hex(if dark { 0x61d6aa } else { 0x087456 })
    } else {
        t.muted_foreground
    };
    let bg = if ok {
        Color::hex(if dark { 0x143e35 } else { 0xe1f6ee })
    } else {
        t.muted
    };
    ui.row()
        .px(9)
        .py(4)
        .gap(6)
        .rounded(12)
        .bg(bg)
        .items_center()
        .children(|ui| {
            ui.column().w(6).h(6).rounded(3).bg(color).children(|_| {});
            ui.text(text).text_size(12).text_color(color).font_medium();
        });
}

fn readable(n: u64) -> String {
    let mut n = n as f64;
    for unit in ["B", "KB", "MB", "GB", "TB"] {
        if n < 1024. || unit == "TB" {
            return if unit == "B" {
                format!("{n:.0} B")
            } else {
                format!("{n:.1} {unit}")
            };
        }
        n /= 1024.;
    }
    unreachable!()
}

fn state_name(state: &ServiceState) -> &'static str {
    match state {
        ServiceState::Checking => "检测中",
        ServiceState::Stopped => "未启动",
        ServiceState::Healthy => "正常",
        ServiceState::Disabled => "已禁用",
        ServiceState::Error => "异常",
        ServiceState::Skipped => "已跳过",
    }
}

impl Desk {
    pub(super) fn confirmation(&mut self, ui: &mut Ui<'_>) {
        if let Some(q) = &self.question {
            let danger = ui.theme().danger;
            ui.icon(Icon::Shield).size(32).text_color(danger);
            ui.heading(&q.title);
            ui.text(&q.body).w_fill().selectable();
            let action = q.action.clone();
            ui.row().gap(12).children(|ui| {
                let cancel = ui.button("取消连接").outline().clicked();
                let accepted = ui.button(action).danger().clicked();
                if cancel || accepted {
                    if let Some(q) = self.question.take() {
                        let _ = q.reply.send(accepted && !cancel);
                    }
                }
            });
        } else if self.exit
            && (matches!(self.editor, Some(Editor::Service(_))) || self.batch.open())
        {
            ui.heading("服务编辑尚未完成");
            ui.text("请先应用或取消这次编辑，再退出 TunnelDesk。")
                .w_fill();
            ui.row().gap(10).children(|ui| {
                if ui.button("返回编辑").primary().clicked() || ui.key_pressed(cpui::Key::Escape)
                {
                    self.exit = false;
                }
                if self.has_tray() && ui.button("最小化到托盘").outline().clicked() {
                    self.exit = false;
                    ui.hide_window();
                }
            });
        } else if self.exit {
            ui.heading("退出 TunnelDesk？");
            ui.text("退出将断开运行中的隧道并放弃未保存的编辑。")
                .w_fill();
            if self.busy {
                ui.text("请等待当前操作完成。").muted();
            }
            ui.row().gap(12).children(|ui| {
                if ui.button("取消").outline().clicked() || ui.key_pressed(cpui::Key::Escape) {
                    self.exit = false;
                }
                if self.has_tray() && ui.button("最小化到托盘").clicked() {
                    self.exit = false;
                    ui.hide_window();
                }
                if ui.button("退出应用").danger().disabled(self.busy).clicked() {
                    self.exit = false;
                    self.editor = None;
                    self.leave = None;
                    self.confirm = None;
                    self.reset_selection();
                    self.submit(Job::Quit);
                }
            });
        } else if self.pending.is_some() {
            self.draft_dialog(ui);
        } else if self.batch.open() {
            if self.locked() {
                self.reset_selection();
            } else if self.batch.dialog(ui, self.draft.edit(&self.view.data)) {
                self.changed();
            }
        } else if let Some(page) = self.leave {
            ui.heading("放弃未保存的修改？");
            ui.text("离开后，本次编辑的内容会丢失。").w_fill();
            ui.row().gap(12).children(|ui| {
                if ui.button("继续编辑").primary().clicked() || ui.key_pressed(cpui::Key::Escape)
                {
                    self.leave = None;
                }
                if ui.button("放弃修改").danger().clicked() {
                    self.leave = None;
                    self.editor = None;
                    self.navigate(page);
                }
            });
        } else if let Some((message, _)) = &self.confirm {
            ui.heading("确认操作");
            ui.text(message).w_fill().selectable();
            ui.row().gap(12).children(|ui| {
                if ui.button("取消").outline().clicked() || ui.key_pressed(cpui::Key::Escape) {
                    self.confirm = None;
                }
                if ui.button("确认").danger().disabled(self.busy).clicked() {
                    if let Some((_, action)) = self.confirm.take() {
                        self.request(action);
                        if self.busy && self.editor.is_some() {
                            self.after_save = Some(AfterSave::Close);
                        }
                    }
                }
            });
        }
    }

    pub(super) fn sidebar(&mut self, ui: &mut Ui<'_>) {
        let t = ui.theme();
        let locked = self.locked() || self.editor.is_some();
        ui.column()
            .w(198)
            .h_fill()
            .bg(t.surface)
            .px(15)
            .py(22)
            .gap(8)
            .children(|ui| {
                ui.row().px(6).items_center().gap(9).pb(20).children(|ui| {
                    ui.image(&self.logo).size(32, 32);
                    ui.text("TunnelDesk").text_size(19).font_bold();
                });
                ui.row()
                    .w_fill()
                    .items_center()
                    .justify_between()
                    .children(|ui| {
                        ui.text("当前环境").muted().text_sm();
                        if ui.button("管理").small().ghost().disabled(locked).clicked() {
                            self.request(Action::Profiles);
                        }
                    });
                let mut id = self.view.data.settings.current_profile_id.clone();
                let options = self
                    .view
                    .data
                    .profiles
                    .profiles
                    .iter()
                    .map(|p| {
                        (
                            p.id.clone(),
                            if p.enabled {
                                p.name.clone()
                            } else {
                                format!("{} · 停用", p.name)
                            },
                        )
                    })
                    .collect::<Vec<_>>();
                if ui
                    .select(&mut id, &options)
                    .w_fill()
                    .disabled(locked)
                    .changed()
                {
                    self.request(Action::Switch(id));
                }
                ui.column().h(13).children(|_| {});
                for (page, icon, title) in PAGES {
                    let active = self.page == page;
                    let color = if active {
                        if t.is_dark() {
                            Color::hex(0x8eb8ff)
                        } else {
                            t.accent
                        }
                    } else {
                        t.muted_foreground
                    };
                    let bg = if active { t.muted } else { t.surface };
                    let (_, row) = ui
                        .row()
                        .w_fill()
                        .h(42)
                        .px(14)
                        .gap(12)
                        .items_center()
                        .rounded(9)
                        .bg(bg)
                        .hover(|s| s.bg(t.muted))
                        .children_with_response(|ui| {
                            ui.icon(icon).size(18).text_color(color);
                            ui.text(title).font_medium().text_color(color);
                            if page == Page::Settings && self.updates.available.is_some() {
                                badge(ui, "更新", true);
                            }
                        });
                    if row.hovered() && self.loaded && !self.busy {
                        ui.set_cursor(cpui::CursorIcon::Pointer);
                    }
                    if row.clicked() && self.loaded && !self.busy {
                        self.navigate(page);
                    }
                }
                ui.spacer();
                ui.separator();
                ui.row()
                    .items_center()
                    .w_fill()
                    .justify_between()
                    .children(|ui| {
                        ui.text(format!("v{}", env!("CARGO_PKG_VERSION")))
                            .text_sm()
                            .muted();
                        if ui
                            .button("退出")
                            .icon(Icon::Power)
                            .small()
                            .ghost()
                            .clicked()
                        {
                            self.ask_exit();
                        }
                    });
            });
        ui.column().w(1).h_fill().bg(t.border).children(|_| {});
    }

    pub(super) fn toolbar(&mut self, ui: &mut Ui<'_>) {
        let t = ui.theme();
        let running = self.view.status.running;
        let title = self
            .editor
            .as_ref()
            .map(|e| e.title(self.data()))
            .unwrap_or_else(|| PAGES.iter().find(|p| p.0 == self.page).unwrap().2);
        ui.row()
            .w_fill()
            .items_center()
            .px(26)
            .h(76)
            .gap(12)
            .bg(t.surface)
            .children(|ui| {
                ui.heading(title).text_size(21);
                if self.loaded {
                    badge(
                        ui,
                        if running {
                            "运行中"
                        } else if self.view.data.profile().enabled {
                            "未启动"
                        } else {
                            "已停用"
                        },
                        running,
                    );
                }
                ui.spacer();
                if self.busy {
                    ui.text("处理中…").muted();
                }
                if self.editor.is_none() {
                    if !running
                        && ui
                            .button("刷新")
                            .icon(Icon::Refresh)
                            .outline()
                            .disabled(self.busy)
                            .clicked()
                    {
                        self.submit(if self.page == Page::Logs {
                            Job::Logs
                        } else {
                            Job::Load(false)
                        });
                    }
                    if running {
                        if ui
                            .button("停止环境")
                            .icon(Icon::Stop)
                            .danger()
                            .disabled(self.busy)
                            .clicked()
                        {
                            self.submit(Job::Stop);
                        }
                    } else if ui
                        .button("启动环境")
                        .icon(Icon::Play)
                        .primary()
                        .disabled(
                            self.locked()
                                || !self.view.data.profile().enabled
                                || !self.data().profile().services.iter().any(|s| s.enabled),
                        )
                        .clicked()
                    {
                        self.submit(Job::Start(None));
                    }
                }
            });
        ui.column().w_fill().h(1).bg(t.border).children(|_| {});
    }

    pub(super) fn page_body(&mut self, ui: &mut Ui<'_>) {
        let pad = if ui.window_size().1 < 680. { 18 } else { 26 };
        if self.page == Page::Services {
            self.services(ui, pad);
            return;
        }
        ui.scroll().fill().children(|ui| {
            ui.column()
                .w_fill()
                .p(pad)
                .gap(18)
                .children(|ui| match self.page {
                    Page::Overview => self.overview(ui),
                    Page::Services => unreachable!(),
                    Page::Tunnels => self.tunnels(ui),
                    Page::Logs => self.logs(ui),
                    Page::Diagnostics => self.diagnostics(ui),
                    Page::Settings => self.settings(ui),
                });
        });
    }

    fn overview(&mut self, ui: &mut Ui<'_>) {
        let t = ui.theme();
        let s = &self.view.status;
        let d = self.data();
        let count = d.profile().services.len();
        let active = s
            .startup_report
            .as_ref()
            .map_or(0, |r| r.started_service_ids.len());
        let (connections, up, down) = s
            .services
            .iter()
            .map(|s| s.metrics.traffic.snapshot())
            .fold((0, 0, 0), |(a, b, c), (x, y, z)| (a + x, b + y, c + z));
        ui.row().w_fill().gap(14).children(|ui| {
            for (icon, label, value, note) in [
                (
                    Icon::Layers,
                    "运行服务",
                    format!("{active} / {count}"),
                    "当前环境".to_string(),
                ),
                (
                    Icon::Server,
                    "在线隧道",
                    format!(
                        "{} / {}",
                        s.running_tunnel_ids.len(),
                        d.settings.tunnels.len()
                    ),
                    "SSH 会话".into(),
                ),
                (
                    Icon::Plug,
                    "活跃连接",
                    connections.to_string(),
                    format!("上传 {}    下载 {}", readable(up), readable(down)),
                ),
            ] {
                ui.column()
                    .w_fill()
                    .p(18)
                    .gap(9)
                    .bg(t.surface)
                    .border(1, t.border)
                    .rounded(12)
                    .children(|ui| {
                        ui.row().w_fill().items_center().gap(9).children(|ui| {
                            ui.icon(icon).size(18).text_color(t.accent);
                            ui.text(label).muted();
                        });
                        ui.text(value)
                            .text_size(27)
                            .font_semibold()
                            .tabular_nums(true);
                        ui.text(note).text_sm().muted().w_fill().truncate();
                    });
            }
        });
        self.report(ui);
        let ready = self
            .view
            .data
            .settings
            .tunnels
            .iter()
            .any(|t| t.enabled && validation::validate_tunnel_for_connection(t).is_ok());
        if !ready || count == 0 {
            panel(ui, |ui| {
                ui.heading(if count == 0 {
                    "连接第一个服务"
                } else {
                    "完成隧道配置"
                });
                for (step, name, desc, done) in [
                    (
                        1,
                        "配置 SSH 隧道",
                        "填写跳板机地址、用户名和登录方式。",
                        ready,
                    ),
                    (
                        2,
                        "添加服务映射",
                        "设置服务域名、远端端口和本地监听地址。",
                        count > 0,
                    ),
                    (
                        3,
                        "启动环境",
                        "核对服务器指纹后，通过本地端口访问服务。",
                        false,
                    ),
                ] {
                    ui.row().w_fill().gap(16).items_center().children(|ui| {
                        ui.column()
                            .w(34)
                            .h(34)
                            .rounded(17)
                            .center()
                            .bg(t.muted)
                            .children(|ui| {
                                if done {
                                    ui.icon(Icon::Check).text_color(t.success);
                                } else {
                                    ui.text(step).font_semibold().text_color(t.accent);
                                }
                            });
                        ui.column().w_fill().gap(5).children(|ui| {
                            ui.text(name).font_semibold();
                            ui.text(desc).text_sm().muted().w_fill();
                        });
                        if step < 3
                            && !done
                            && ui
                                .button(if step == 1 {
                                    "配置隧道"
                                } else {
                                    "添加服务"
                                })
                                .outline()
                                .disabled(self.locked() || (step == 2 && !ready))
                                .clicked()
                        {
                            self.page = if step == 1 {
                                Page::Tunnels
                            } else {
                                Page::Services
                            };
                            self.open(if step == 1 {
                                Editor::tunnel(self.view.data.settings.tunnels[0].clone())
                            } else {
                                Editor::service(self.data().new_service())
                            });
                        }
                    });
                    if step < 3 {
                        ui.separator();
                    }
                }
            });
        } else {
            panel(ui, |ui| {
                ui.row()
                    .w_fill()
                    .items_center()
                    .justify_between()
                    .children(|ui| {
                        ui.heading("服务状态");
                        if ui
                            .button("全部服务")
                            .icon_end(Icon::ChevronRight)
                            .ghost()
                            .clicked()
                        {
                            self.navigate(Page::Services);
                        }
                    });
                for row in self.data().profile().services.iter().take(10) {
                    ui.separator();
                    let status = self
                        .view
                        .status
                        .services
                        .iter()
                        .find(|r| r.service_id == row.id);
                    ui.row().w_fill().items_center().gap(10).children(|ui| {
                        ui.text(&row.name).w_fill().truncate().font_medium();
                        ui.text(format!("{}:{}", row.domain, row.listener_port()))
                            .mono()
                            .w_fill()
                            .truncate()
                            .selectable();
                        let state = status.map(|s| &s.state).unwrap_or(&ServiceState::Stopped);
                        badge(
                            ui,
                            state_name(state),
                            matches!(state, ServiceState::Healthy),
                        );
                        ui.text(
                            status
                                .and_then(|s| s.metrics.latency_ms)
                                .map_or("—".into(), |n| format!("{n} ms")),
                        )
                        .w(78)
                        .muted();
                    });
                }
            });
        }
        self.access(ui);
    }

    fn access(&mut self, ui: &mut Ui<'_>) {
        let access = self.view.status.privilege.can_modify_hosts;
        let present = self.view.status.hosts_block_present;
        let color = ui.theme().muted_foreground;
        ui.row().w_fill().items_center().gap(9).children(|ui| {
            ui.icon(Icon::Shield).size(16).text_color(color);
            ui.text(if access {
                "hosts 可写"
            } else {
                "当前无权写入 hosts"
            })
            .muted()
            .text_sm();
            ui.text(if present {
                "·  已写入受管映射"
            } else {
                "·  无受管映射"
            })
            .muted()
            .text_sm();
            ui.spacer();
            if self.page != Page::Diagnostics && ui.button("查看诊断").ghost().small().clicked()
            {
                self.navigate(Page::Diagnostics);
            }
        });
    }

    fn report(&mut self, ui: &mut Ui<'_>) {
        let Some(report) = self.view.status.startup_report.clone() else {
            return;
        };
        if report.outcome == StartupOutcome::Complete {
            return;
        }
        let danger = ui.theme().danger;
        panel(ui, |ui| {
            ui.text(&report.message)
                .font_semibold()
                .text_color(danger)
                .w_fill();
            for i in report.issues {
                issue(ui, &i);
            }
            if self.view.status.running && ui.button("重试跳过的服务").disabled(self.busy).clicked()
            {
                self.submit(Job::Retry);
            }
        });
    }

    fn diagnostics(&mut self, ui: &mut Ui<'_>) {
        panel(ui, |ui| {
            ui.heading("系统权限与 hosts");
            self.access(ui);
            ui.text(&self.view.status.privilege.message)
                .w_fill()
                .muted();
            ui.row().gap(8).children(|ui| {
                if ui
                    .button("检查本地监听")
                    .primary()
                    .disabled(self.locked())
                    .clicked()
                {
                    self.submit(Job::Preflight);
                }
                if ui
                    .button("清理受管映射")
                    .outline()
                    .disabled(self.locked())
                    .clicked()
                {
                    self.confirm = Some((
                        "只移除 hosts 文件中 TunnelDesk 管理的区块。".into(),
                        Action::Run(Job::Repair),
                    ));
                }
                if ui
                    .button("容错启动")
                    .outline()
                    .disabled(self.locked() || !self.view.data.profile().enabled)
                    .clicked()
                {
                    self.submit(Job::Start(Some(StartMode::Partial)));
                }
            });
            for i in &self.issues {
                issue(ui, i);
            }
        });
        self.report(ui);
        panel(ui, |ui| {
            ui.heading("服务健康检查");
            if self.view.status.services.is_empty() {
                ui.text("添加服务后可以在这里查看检测结果。").muted();
            }
            for s in self.view.status.services.clone() {
                let Some(row) = self
                    .view
                    .data
                    .profile()
                    .services
                    .iter()
                    .find(|r| r.id == s.service_id)
                else {
                    continue;
                };
                let (c, u, d) = s.metrics.traffic.snapshot();
                let name = row.name.clone();
                ui.separator();
                ui.row().items_center().gap(10).w_fill().children(|ui| {
                    ui.text(name).w_fill().font_medium().truncate();
                    ui.text(format!(
                        "{c} 个连接    ↑ {}    ↓ {}",
                        readable(u),
                        readable(d)
                    ))
                    .muted();
                    badge(
                        ui,
                        state_name(&s.state),
                        matches!(s.state, ServiceState::Healthy),
                    );
                    if ui
                        .button("检测")
                        .small()
                        .outline()
                        .disabled(self.busy || !self.view.status.running)
                        .clicked()
                    {
                        self.submit(Job::Probe(s.service_id));
                    }
                });
                ui.text(format!(
                    "{}    延迟 {}    连续失败 {} 次",
                    s.message,
                    s.metrics
                        .latency_ms
                        .map_or("—".to_string(), |m| format!("{m} ms")),
                    s.metrics.consecutive_failures
                ))
                .w_fill()
                .text_sm()
                .muted()
                .selectable();
            }
        });
    }

    pub(super) fn duplicate_service(&self, source: &ServiceConfig) -> ServiceConfig {
        let new = self.data().new_service();
        let mut copy = source.clone();
        copy.id = new.id;
        copy.sort_order = new.sort_order;
        let names = self
            .data()
            .profile()
            .services
            .iter()
            .map(|s| s.name.trim())
            .collect::<std::collections::HashSet<_>>();
        let base = format!("{} 副本", source.name.trim());
        copy.name = base.clone();
        let mut n = 2;
        while names.contains(copy.name.as_str()) {
            copy.name = format!("{base} {n}");
            n += 1;
        }
        copy
    }

    fn service_addresses(r: &ServiceConfig) -> [String; 3] {
        [
            format!("{}:{}", r.domain, r.listener_port()),
            r.listener_address(),
            format!("{}:{}", r.domain, r.port),
        ]
    }

    pub(super) fn service_matches(r: &ServiceConfig, tunnel: &str, needle: &str) -> bool {
        if needle.is_empty() {
            return true;
        }
        let [connection, listener, remote] = Self::service_addresses(r);
        format!(
            "{} {connection} {listener} {remote} {} {} {tunnel}",
            r.name, r.group, r.remark
        )
        .to_lowercase()
        .contains(needle)
    }

    fn copy_address(ui: &mut Ui<'_>, label: &str, address: &str) {
        ui.copy_text(address);
        ui.toast(format!("已复制{label}")).success();
    }

    fn service_menu(&mut self, ui: &mut Ui<'_>, r: &ServiceConfig) {
        let more = ui.button("更多").small().ghost().response();
        ui.dropdown_menu(&more)
            .align(cpui::Align::End)
            .children(|ui| {
                let [_, listener, remote] = Self::service_addresses(r);
                for (label, address) in [
                    ("本地监听地址", listener.as_str()),
                    ("本地 IP", r.local_ip.as_str()),
                    ("远端地址", remote.as_str()),
                ] {
                    if ui
                        .menu_item(format!("复制{label}"))
                        .tooltip(address)
                        .clicked()
                    {
                        Self::copy_address(ui, label, address);
                    }
                }
                if self.view.status.running {
                    return;
                }
                let locked = self.locked();
                ui.menu_separator();
                if ui
                    .menu_item("复制为新服务")
                    .icon(Icon::Copy)
                    .disabled(locked)
                    .clicked()
                {
                    self.open(Editor::duplicate(self.duplicate_service(r)));
                }
                for (icon, down, label) in [
                    (Icon::ArrowUp, false, "上移"),
                    (Icon::ArrowDown, true, "下移"),
                ] {
                    if ui
                        .menu_item(label)
                        .icon(icon)
                        .disabled(locked || reorder::neighbor(self.data(), &r.id, down).is_none())
                        .clicked()
                    {
                        self.reorder.step(&r.id, down);
                    }
                }
                ui.menu_separator();
                if ui
                    .menu_item("删除服务")
                    .icon(Icon::Trash)
                    .danger()
                    .disabled(locked)
                    .clicked()
                {
                    self.confirm = Some((
                        format!("从草稿中移除服务「{}」？保存配置后生效。", r.name),
                        Action::RemoveService(r.id.clone()),
                    ));
                }
            });
    }

    fn services(&mut self, ui: &mut Ui<'_>, pad: i32) {
        if self.locked() {
            self.reset_selection();
        }
        let locked = self.locked() || self.batch.active();
        ui.row()
            .w_fill()
            .px(pad)
            .pt(pad)
            .gap(10)
            .items_center()
            .children(|ui| {
                let search = ui
                    .text_input(&mut self.filter)
                    .icon(Icon::Search)
                    .placeholder("搜索服务、地址、端口、分组或隧道   Ctrl+F")
                    .clearable()
                    .w_fill()
                    .response();
                let shortcuts = ui.input().preedit.is_empty();
                if shortcuts && ui.shortcut_pressed(cpui::Shortcut::command('f')) {
                    ui.focus(&search);
                    ui.select_text(&search, 0..self.filter.len());
                }
                if !self.batch.active()
                    && !self.view.status.running
                    && ui
                        .button("批量选择")
                        .outline()
                        .disabled(locked || self.data().profile().services.is_empty())
                        .clicked()
                {
                    self.batch.begin();
                }
                if ui.button("导入").outline().disabled(locked).clicked() {
                    ui.show_file_dialog(
                        "import",
                        FileDialog::open_file().filter("环境配置", &["json"]),
                    );
                }
                if ui
                    .button("导出")
                    .outline()
                    .disabled(self.busy || self.batch.active())
                    .clicked()
                {
                    ui.show_file_dialog(
                        "export",
                        FileDialog::save_file()
                            .file_name("profiles.json")
                            .filter("环境配置", &["json"]),
                    );
                }
                if ui
                    .button("添加服务")
                    .icon(Icon::Plus)
                    .primary()
                    .tooltip("添加服务  Ctrl+N")
                    .disabled(locked)
                    .clicked()
                    || (!locked && shortcuts && ui.shortcut_pressed(cpui::Shortcut::command('n')))
                {
                    self.open(Editor::service(self.data().new_service()));
                }
            });
        if let Some(path) = ui.file_dialog_result("export").and_then(|p| p.first()) {
            self.submit(Job::Export(path.clone()));
        }
        if let Some(path) = ui.file_dialog_result("import").and_then(|p| p.first()) {
            match config::load_profiles_from_path(path.clone()) {
                Ok(file) => self.request(Action::Import(file)),
                Err(e) => self.error(e),
            }
        }
        let mut groups = Vec::<(String, Vec<usize>)>::new();
        let needle = self.filter.trim().to_lowercase();
        let tunnels = self.view.data.settings.tunnels.clone();
        let names = |r: &ServiceConfig| {
            tunnels
                .iter()
                .find(|t| t.id == r.tunnel_id)
                .map(|t| t.name.as_str())
                .unwrap_or("未知隧道")
        };
        for (index, r) in self.data().profile().services.iter().enumerate() {
            if !Self::service_matches(r, names(r), &needle) {
                continue;
            }
            if let Some((_, list)) = groups.iter_mut().find(|g| g.0 == r.group) {
                list.push(index)
            } else {
                groups.push((r.group.clone(), vec![index]));
            }
        }
        if self.batch.active() {
            let services = &self.data().profile().services;
            let visible = groups
                .iter()
                .flat_map(|(_, rows)| rows.iter().map(|&i| services[i].id.clone()))
                .collect::<Vec<_>>();
            ui.column()
                .w_fill()
                .px(pad)
                .pt(12)
                .children(|ui| self.batch.toolbar(ui, &visible));
        }
        let locked = self.locked() || self.batch.active();
        ui.scroll().fill().children(|ui| {
            ui.column().w_fill().p(pad).gap(18).children(|ui| {
                if groups.is_empty() {
                    panel(ui, |ui| {
                        ui.text(if needle.is_empty() {
                            "当前环境没有服务，点击“添加服务”创建第一条映射。"
                        } else {
                            "没有匹配的服务。"
                        })
                        .muted();
                    });
                }
                for (group, rows) in groups {
                    panel(ui, |ui| {
                        ui.row().gap(8).items_center().children(|ui| {
                            ui.heading(if group.is_empty() {
                                "未分组"
                            } else {
                                &group
                            });
                            ui.badge(rows.len());
                        });
                        for &i in &rows {
                            let r = self.data().profile().services[i].clone();
                            self.service_row(ui, i, &r, names(&r));
                        }
                    });
                }
            });
        });
        if !locked
            && self.reorder.pending()
            && self.reorder.finish(ui, self.draft.edit(&self.view.data))
        {
            self.changed();
        }
    }

    fn service_row(&mut self, ui: &mut Ui<'_>, i: usize, r: &ServiceConfig, tunnel: &str) {
        let selecting = self.batch.active();
        let locked = self.locked() || selecting;
        let status = self
            .view
            .status
            .services
            .iter()
            .find(|s| s.service_id == r.id)
            .cloned();
        ui.separator();
        ui.key(&r.id, |ui| {
            let (_, response) = ui
                .row()
                .w_fill()
                .items_center()
                .gap(9)
                .children_with_response(|ui| {
                    if !locked {
                        self.reorder.handle(ui, r);
                    }
                    if selecting {
                        self.batch.checkbox(ui, r);
                    }
                    let mut enabled = r.enabled;
                    if !selecting
                        && ui
                            .checkbox(&mut enabled, "")
                            .aria_label("启用服务")
                            .disabled(locked)
                            .changed()
                    {
                        self.draft.edit(&self.view.data).profile_mut().services[i].enabled =
                            enabled;
                        self.changed();
                    }
                    let width = ui.window_size().0;
                    let name_width = (width * 0.16).clamp(120., 220.);
                    ui.column().w(name_width).gap(6).children(|ui| {
                        if locked {
                            ui.text(&r.name)
                                .font_semibold()
                                .w_fill()
                                .truncate()
                                .tooltip(&r.name);
                        } else if ui
                            .rich_text(|t| {
                                t.link(&r.name, ()).font_bold();
                            })
                            .w_fill()
                            .truncate()
                            .tooltip(format!("编辑服务 · {}", r.name))
                            .clicked()
                        {
                            self.open(Editor::service(r.clone()));
                        }
                        ui.text(tunnel)
                            .muted()
                            .text_sm()
                            .w_fill()
                            .truncate()
                            .tooltip(tunnel);
                    });
                    let [connection, listener, remote] = Self::service_addresses(r);
                    ui.column().w_fill().gap(6).children(|ui| {
                        ui.text(format!("连接  {connection}"))
                            .w_fill()
                            .truncate()
                            .selectable()
                            .tooltip(&connection);
                        let mapping = if width < 1100. {
                            format!("本地 {listener}  ·  远端 {}", r.port)
                        } else {
                            format!("{listener}  →  {remote}")
                        };
                        ui.text(mapping)
                            .muted()
                            .text_sm()
                            .w_fill()
                            .truncate()
                            .selectable()
                            .tooltip(format!("本地 {listener}  →  远端 {remote}"));
                    });
                    if ui
                        .button("复制连接地址")
                        .icon(Icon::Copy)
                        .icon_only()
                        .ghost()
                        .small()
                        .tooltip(format!("复制连接地址 · {connection}"))
                        .clicked()
                    {
                        Self::copy_address(ui, "连接地址", &connection);
                    }
                    if self.view.status.running {
                        if let Some(s) = status {
                            badge(
                                ui,
                                state_name(&s.state),
                                matches!(s.state, ServiceState::Healthy),
                            );
                        }
                        if ui
                            .button("检测")
                            .small()
                            .disabled(self.busy || !r.enabled)
                            .clicked()
                        {
                            self.submit(Job::Probe(r.id.clone()));
                        }
                    } else if selecting {
                        ui.text(if r.enabled { "已启用" } else { "已停用" })
                            .text_sm()
                            .muted();
                    } else if ui
                        .button("编辑")
                        .outline()
                        .small()
                        .disabled(locked)
                        .clicked()
                    {
                        self.open(Editor::service(r.clone()));
                    }
                    if !selecting {
                        self.service_menu(ui, r);
                    }
                });
            if !locked {
                self.reorder.target(ui, r, &response);
            }
        });
    }

    fn tunnels(&mut self, ui: &mut Ui<'_>) {
        let locked = self.locked();
        ui.row()
            .items_center()
            .w_fill()
            .justify_between()
            .children(|ui| {
                ui.text("凭据由系统凭据库保管，配置文件不包含密码。")
                    .muted();
                if ui
                    .button("新建隧道")
                    .primary()
                    .icon(Icon::Plus)
                    .disabled(locked)
                    .clicked()
                {
                    self.open(Editor::tunnel(TunnelConfig {
                        id: workspace::id("tunnel"),
                        name: String::new(),
                        ..Default::default()
                    }));
                }
            });
        for t in self.view.data.settings.tunnels.clone() {
            let ssh = &t.ssh;
            let online = self.view.status.running_tunnel_ids.contains(&t.id);
            let ready = validation::validate_tunnel_for_connection(&t).is_ok();
            let keys = self.view.credentials.iter().find(|v| v.0 == t.id);
            let pass = ssh.auth_method == AuthMethod::PrivateKey;
            let saved = keys.is_some_and(|k| if pass { k.2 } else { k.1 });
            panel(ui, |ui| {
                ui.row().w_fill().items_center().gap(12).children(|ui| {
                    ui.icon(Icon::Server).size(20);
                    ui.heading(&t.name).w_fill().truncate();
                    badge(
                        ui,
                        if online {
                            "在线"
                        } else if !t.enabled {
                            "已停用"
                        } else if !ready {
                            "待配置"
                        } else {
                            "未连接"
                        },
                        online,
                    );
                    if ui
                        .button("编辑")
                        .icon(Icon::Edit)
                        .outline()
                        .disabled(locked)
                        .clicked()
                    {
                        self.open(Editor::tunnel(t.clone()));
                    }
                });
                if ready {
                    ui.text(format!(
                        "{}@{}  ·  端口 {}",
                        ssh.username, ssh.host, ssh.port
                    ))
                    .mono()
                    .selectable()
                    .w_fill();
                } else {
                    ui.text("请填写跳板机地址和登录信息。").muted();
                }
                let method = match ssh.auth_method {
                    AuthMethod::Agent => "SSH Agent",
                    AuthMethod::PrivateKey => "私钥",
                    AuthMethod::Password => "密码",
                };
                ui.row().items_center().w_fill().gap(9).children(|ui|{
                    ui.badge(method);
                    if ssh.auth_method!=AuthMethod::Agent {ui.text(if saved{"凭据已保存"}else{"未保存凭据"}).muted().text_sm();}
                    ui.spacer();
                    if saved && ssh.auth_method!=AuthMethod::Agent && ui.button("清除凭据").small().ghost().disabled(locked).clicked(){self.confirm=Some((format!("清除“{}”的{}凭据？",t.name,method),Action::Run(Job::RemoveSecret(t.id.clone(),pass))));}
                    if ui.button("核对指纹").small().outline().disabled(locked||!ready).clicked(){self.submit(Job::Review(t.id.clone()));}
                    if ui.button("测试连接").small().outline().disabled(self.busy||!ready||!t.enabled).clicked(){self.submit(Job::Test(t.id.clone()));}
                    if ui.button("删除").icon(Icon::Trash).icon_only().tooltip("删除隧道").small().ghost().disabled(locked||self.view.data.settings.tunnels.len()==1).clicked(){
                        self.confirm=Some((format!("删除隧道“{}”？如有服务引用此隧道，请先修改映射。系统中已有的凭据将保留。",t.name),Action::RemoveTunnel(t.id.clone())));
                    }
                });
            });
        }
    }

    fn logs(&mut self, ui: &mut Ui<'_>) {
        ui.row().w_fill().gap(10).children(|ui| {
            ui.text_input(&mut self.log_filter)
                .placeholder("搜索最近 1,000 条记录")
                .icon(Icon::Search)
                .w_fill();
            ui.select(
                &mut self.level,
                &[
                    (0, "全部级别"),
                    (1, "INFO"),
                    (2, "WARN"),
                    (3, "ERROR"),
                    (4, "DEBUG"),
                ],
            )
            .w(116);
            if ui
                .button("日志目录")
                .icon(Icon::Folder)
                .outline()
                .disabled(self.busy)
                .clicked()
            {
                self.submit(Job::OpenLogs);
            }
        });
        let f = self.log_filter.trim().to_lowercase();
        let level = ["", "INFO", "WARN", "ERROR", "DEBUG"][self.level];
        let entries = self
            .logs
            .iter()
            .rev()
            .filter(|e| {
                (level.is_empty() || e.level == level)
                    && (f.is_empty() || e.raw.to_lowercase().contains(&f))
            })
            .collect::<Vec<_>>();
        let t = ui.theme();
        ui.row()
            .items_center()
            .w_fill()
            .justify_between()
            .children(|ui| {
                ui.text(format!("{} 条记录", entries.len())).muted();
                if ui
                    .button("复制筛选结果")
                    .small()
                    .disabled(entries.is_empty())
                    .clicked()
                {
                    ui.copy_text(
                        entries
                            .iter()
                            .map(|e| e.raw.as_str())
                            .collect::<Vec<_>>()
                            .join("\n"),
                    );
                }
            });
        if entries.is_empty() {
            ui.text("暂无匹配记录。").muted();
        }
        for e in entries {
            ui.key(&e.id, |ui| {
                let (_, r) = ui
                    .row()
                    .w_fill()
                    .p(8)
                    .items_center()
                    .gap(10)
                    .rounded(6)
                    .bg(t.surface)
                    .hover(|s| s.bg(t.muted))
                    .children_with_response(|ui| {
                        ui.text(&e.level)
                            .w(56)
                            .mono()
                            .text_color(if e.level == "ERROR" {
                                t.danger
                            } else {
                                t.accent
                            });
                        ui.text(&e.timestamp).w(165).truncate().text_sm().muted();
                        ui.text(&e.message).w_fill().truncate();
                    });
                if r.clicked() {
                    self.selected_log = if self.selected_log.as_ref() == Some(&e.id) {
                        None
                    } else {
                        Some(e.id.clone())
                    };
                }
                if self.selected_log.as_ref() == Some(&e.id) {
                    ui.text(&e.raw).mono().w_fill().selectable();
                    if ui.button("复制此条").small().clicked() {
                        ui.copy_text(&e.raw);
                    }
                }
            });
        }
    }

    fn update_panel(&mut self, ui: &mut Ui<'_>) {
        panel(ui, |ui| {
            ui.row().items_center().gap(10).w_fill().children(|ui| {
                ui.heading("软件更新");
                ui.text(format!("v{}  ·  CPUI", update::VERSION))
                    .muted()
                    .w_fill();
                if self.updates.cancel.is_some() {
                    let percent = self.updates.percent;
                    if percent < 100 {
                        ui.text(format!("正在下载 {percent}%"));
                        if ui.button("取消下载").outline().clicked() {
                            if let Some(tx) = self.updates.cancel.take() {
                                let _ = tx.send(());
                            }
                        }
                    } else {
                        ui.text("正在校验安装包…").muted();
                    }
                } else if ui
                    .button(if self.updates.checking {
                        "正在检查…"
                    } else {
                        "检查更新"
                    })
                    .icon(Icon::Refresh)
                    .outline()
                    .disabled(self.updates.checking || self.busy)
                    .clicked()
                {
                    self.check_updates();
                }
            });
            let disable_install = self.locked() || self.updates.checking;
            if let Some(release) = &self.updates.available {
                ui.row().w_fill().items_center().gap(10).children(|ui| {
                    let size = release.size as f64 / 1048576.;
                    ui.text(format!("发现新版本 v{}  ·  {size:.1} MB", release.version)).w_fill();
                    if self.view.status.running {
                        ui.text("请先停止环境").muted();
                    }
                    if ui.button("下载并安装").primary().disabled(disable_install).clicked() {
                        self.confirm = Some((format!(
                            "安装 TunnelDesk v{}？校验通过后将退出并重启。安装到当前用户目录，保留配置和凭据。便携版原文件会保留。",
                            release.version), Action::Install(Box::new(release.clone()))));
                    }
                });
            }
            if !self.updates.checking && !self.updates.status.is_empty() {
                ui.text(&self.updates.status).muted().w_fill().selectable();
            }
        });
    }

    fn settings(&mut self, ui: &mut Ui<'_>) {
        if cfg!(windows) {
            self.update_panel(ui);
        }
        let locked = self.locked();
        panel(ui, |ui| {
            ui.row()
                .w_fill()
                .items_center()
                .justify_between()
                .children(|ui| {
                    ui.heading("外观与启动行为");
                    if ui
                        .button("编辑设置")
                        .icon(Icon::Edit)
                        .outline()
                        .disabled(locked)
                        .clicked()
                    {
                        self.open(Editor::settings(self.view.data.settings.behavior.clone()));
                    }
                });
            let b = &self.view.data.settings.behavior;
            ui.text(format!(
                "{}  ·  {}  ·  {}",
                match b.theme_mode {
                    ThemeMode::Dark => "深色",
                    ThemeMode::Light => "浅色",
                    ThemeMode::System => "跟随系统",
                },
                if b.start_mode == StartMode::Strict {
                    "严格启动"
                } else {
                    "容错启动"
                },
                if b.health_interval == 0 {
                    "健康检查已关闭".into()
                } else {
                    format!("每 {} 秒检查服务", b.health_interval)
                }
            ))
            .muted();
            ui.separator();
            ui.row().w_fill().items_center().gap(10).children(|ui|{
                ui.text("系统登录时启动").w_fill();
                match &self.login {
                    Some(Ok(enabled))=>{
                        let current=*enabled;
                        badge(ui,if current{"已开启"}else{"未开启"},current);
                        if ui.button(if current{"关闭"}else{"开启"}).outline().disabled(locked).clicked(){
                            self.confirm=Some((if current{"关闭 TunnelDesk 的系统登录启动项？"}else{"使用当前程序路径注册系统登录启动项？这会替换 TunnelDesk 原有的登录启动项。"}.into(),Action::Run(Job::Login(!current))));
                        }
                    }
                    Some(Err(e))=>{ui.text(e).muted().w_fill();}
                    None=>{ui.text("正在检查…").muted();}
                }
            });
            if self.view.status.running {
                ui.text("停止环境后可修改设置和恢复配置。").muted();
            }
        });
        panel(ui, |ui| {
            ui.row()
                .w_fill()
                .items_center()
                .justify_between()
                .children(|ui| {
                    ui.heading("配置备份");
                    if ui
                        .button("创建备份")
                        .icon(Icon::Plus)
                        .outline()
                        .disabled(locked)
                        .clicked()
                    {
                        self.submit(Job::Backup);
                    }
                });
            ui.text("保留最近 20 份配置。备份不含密码、私钥文件和主机信任记录。")
                .text_sm()
                .muted()
                .w_fill();
            for backup in self.view.backups.clone() {
                ui.separator();
                ui.row().w_fill().items_center().gap(10).children(|ui| {
                    ui.icon(Icon::Clock);
                    ui.text(&backup.created_at).w_fill().truncate();
                    if ui
                        .button("恢复")
                        .small()
                        .outline()
                        .disabled(locked)
                        .clicked()
                    {
                        let read = || -> AppResult<String> {
                            let path = config::config_backup_path_in_dir(
                                &config::backups_dir()?,
                                &backup.id,
                            )?;
                            Ok(config::backup_revision(&std::fs::read(path)?))
                        };
                        match read() {
                            Ok(rev) => {
                                self.confirm = Some((
                                    format!(
                                        "恢复 {} 的配置？当前配置会先备份。",
                                        backup.created_at
                                    ),
                                    Action::Run(Job::Restore(backup.id.clone(), rev)),
                                ))
                            }
                            Err(e) => self.error(e),
                        }
                    }
                    if ui.button("删除").small().ghost().disabled(locked).clicked() {
                        self.confirm = Some((
                            format!("永久删除备份 {}？", backup.file_name),
                            Action::Run(Job::DeleteBackup(backup.id)),
                        ));
                    }
                });
            }
        });
    }
}

fn issue(ui: &mut Ui<'_>, i: &StartupIssue) {
    ui.text(format!(
        "{}  ·  {}  ·  {}",
        i.service_name, i.address, i.message
    ))
    .w_fill()
    .selectable();
    for owner in &i.owners {
        ui.text(format!(
            "{}  ·  PID {}  ·  {}",
            owner.process_name.as_deref().unwrap_or("未知进程"),
            owner.pid,
            owner.address
        ))
        .muted()
        .w_fill();
    }
}
