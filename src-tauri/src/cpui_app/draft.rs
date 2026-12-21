use super::*;

// The view owns the last persisted revision. Allocate a working copy once,
// even for a long sequence of small edits. Only the final Save reaches the worker.
#[derive(Default)]
pub(super) struct Draft {
    work: Option<Workspace>,
    pub dirty: bool,
}

impl Draft {
    pub fn edit(&mut self, saved: &Workspace) -> &mut Workspace {
        self.work.get_or_insert_with(|| saved.clone())
    }

    fn changed(&mut self, saved: &Workspace) {
        let before = &saved.profile().services;
        let rows = &mut self.edit(saved).profile_mut().services;
        let same_order = rows.iter().map(|r| &r.id).eq(before.iter().map(|r| &r.id));
        for (i, row) in rows.iter_mut().enumerate() {
            // Keep legacy order values on a round trip. The reader sorts the
            // whole profile by sort_order, including interleaved groups.
            row.sort_order = if same_order {
                before[i].sort_order
            } else {
                (i as u32 + 1) * 10
            };
        }
        self.dirty = rows != before;
        if !self.dirty {
            self.work = None;
        }
    }
}

// Destructive actions are expressed as intentions, so they can be rebuilt
// against the revision returned by Save rather than reusing a stale snapshot.
pub(super) enum Action {
    Run(Job),
    Install(Box<update::Release>),
    Switch(String),
    Profiles,
    Import(ProfilesFile),
    Edit(Box<Editor>),
    RemoveTunnel(String),
    RemoveService(String),
    Discard,
}

impl Action {
    fn label(&self) -> &'static str {
        match self {
            Self::Install(_) => "安装更新",
            Self::Run(Job::Load(_)) => "刷新配置",
            Self::Run(Job::Start(_) | Job::Retry) => "启动环境",
            Self::Run(Job::Preflight) => "检查监听",
            Self::Run(Job::Quit) => "退出 TunnelDesk",
            Self::Run(Job::Restore(..)) => "恢复备份",
            Self::Run(Job::Export(_)) => "导出环境",
            Self::Run(Job::Backup) => "创建备份",
            Self::Run(Job::DeleteBackup(_)) => "删除备份",
            Self::Run(Job::Login(_)) => "修改登录启动设置",
            Self::Run(Job::RemoveSecret(..)) => "清除凭据",
            Self::Switch(_) => "切换环境",
            Self::Profiles => "管理环境",
            Self::Import(_) => "导入配置",
            Self::Edit(editor) => match editor.as_ref() {
                Editor::Profiles(..) => "管理环境",
                Editor::Import(..) => "导入配置",
                Editor::Tunnel(_) => "编辑隧道",
                _ => "编辑设置",
            },
            Self::RemoveTunnel(_) => "删除隧道",
            _ => "继续操作",
        }
    }
}

impl Desk {
    pub(super) fn data(&self) -> &Workspace {
        self.draft
            .work
            .as_ref()
            .filter(|_| self.draft.dirty)
            .unwrap_or(&self.view.data)
    }

    pub(super) fn changed(&mut self) {
        self.draft.changed(&self.view.data);
        self.notice = None;
        self.issues.clear();
    }

    pub(super) fn apply_row(&mut self, row: ServiceConfig) {
        let rows = &mut self.draft.edit(&self.view.data).profile_mut().services;
        if let Some(old) = rows.iter_mut().find(|r| r.id == row.id) {
            *old = row;
        } else {
            rows.push(row);
        }
        self.changed();
    }

    pub(super) fn reset_selection(&mut self) {
        self.batch = Default::default();
        self.reorder = Default::default();
    }

    pub(super) fn submit(&mut self, job: Job) {
        self.request(Action::Run(job));
    }

    pub(super) fn open(&mut self, editor: Editor) {
        self.request(Action::Edit(Box::new(editor)));
    }

    pub(super) fn request(&mut self, action: Action) {
        if self.busy || self.pending.is_some() {
            return;
        }
        let independent = match &action {
            Action::Run(
                Job::Logs
                | Job::OpenLogs
                | Job::Stop
                | Job::Test(_)
                | Job::Review(_)
                | Job::Probe(_)
                | Job::Repair,
            ) => true,
            Action::Edit(editor) => matches!(editor.as_ref(), Editor::Service(_)),
            Action::RemoveService(_) | Action::Discard => true,
            _ => false,
        };
        if self.draft.dirty && !independent {
            self.notice = None;
            self.pending = Some(action);
        } else {
            self.perform(action);
        }
    }

    fn perform(&mut self, action: Action) {
        match action {
            Action::Install(release) => {
                if self.locked() {
                    self.error("请先停止当前环境");
                    return;
                }
                let (tx, rx) = tokio::sync::oneshot::channel();
                self.send_job(Job::Install(release, rx));
                if self.busy {
                    self.updates.percent = 0;
                    self.updates.cancel = Some(tx);
                }
            }
            Action::Run(job) => {
                if matches!(job, Job::Start(_))
                    && (!self.view.data.profile().enabled
                        || !self.view.data.profile().services.iter().any(|s| s.enabled))
                {
                    self.error("已保存的环境没有可启动的服务");
                    return;
                }
                self.send_job(job);
            }
            Action::Profiles => self.open(Editor::profiles(&self.view.data)),
            Action::Import(file) => match Editor::import(file, &self.view.data) {
                Ok(editor) => self.open(editor),
                Err(e) => self.error(e),
            },
            Action::Edit(editor) => {
                self.reset_selection();
                self.notice = None;
                self.edit_session += 1;
                self.editor = Some(*editor);
            }
            Action::Switch(id) => {
                if self.locked() || id == self.view.data.settings.current_profile_id {
                    return;
                }
                let mut next = self.view.data.clone();
                next.settings.current_profile_id = id;
                self.send_job(Job::Save(Box::new(next), None));
            }
            Action::RemoveTunnel(id) => {
                if self.locked() {
                    return;
                }
                let mut next = self.view.data.clone();
                if next.settings.tunnels.len() < 2 {
                    return;
                }
                next.settings.tunnels.retain(|t| t.id != id);
                if next.settings.current_tunnel_id == id {
                    next.settings.current_tunnel_id = next.settings.tunnels[0].id.clone();
                }
                self.send_job(Job::Save(Box::new(next), None));
            }
            Action::RemoveService(id) => {
                if self.locked() {
                    return;
                }
                self.draft
                    .edit(&self.view.data)
                    .profile_mut()
                    .services
                    .retain(|r| r.id != id);
                self.changed();
            }
            Action::Discard => {
                self.draft = Draft::default();
                self.reset_selection();
                self.notice = None;
            }
        }
    }

    pub(super) fn save_draft(&mut self) {
        if !self.draft.dirty || self.locked() || self.editor.is_some() || self.batch.open() {
            return;
        }
        let next = self.data();
        if next.revision != self.view.data.revision {
            self.error("配置已更新。草稿仍保留，请核对后重新加载");
            return;
        }
        if let Err(e) = next.validate(&self.view.data) {
            self.error(e);
            return;
        }
        self.send_job(Job::Save(Box::new(next.clone()), None));
        if self.busy {
            self.after_save = Some(AfterSave::Draft);
        }
    }

    pub(super) fn continue_draft(&mut self, save: bool) {
        if self.busy || self.pending.is_none() {
            return;
        }
        if save {
            self.save_draft();
            return;
        }
        self.finish_draft();
    }

    pub(super) fn finish_draft(&mut self) {
        self.draft = Draft::default();
        self.reset_selection();
        if let Some(action) = self.pending.take() {
            self.notice = None;
            self.perform(action);
        }
    }

    pub(super) fn draft_dialog(&mut self, ui: &mut Ui<'_>) {
        let action = self.pending.as_ref().expect("pending action");
        ui.heading("有未保存的服务配置");
        ui.text(format!(
            "「{}」的修改尚未保存。{}前，请选择如何处理这些修改。",
            self.data().profile().name,
            action.label()
        ))
        .w_fill();
        if let Some((true, error)) = &self.notice {
            let danger = ui.theme().danger;
            ui.text(error).text_color(danger).w_fill().selectable();
        }
        let quit = matches!(action, Action::Run(Job::Quit));
        ui.row().gap(10).disabled(self.busy).children(|ui| {
            if ui.button("取消").outline().clicked()
                || (!self.busy && ui.key_pressed(cpui::Key::Escape))
            {
                self.pending = None;
            }
            if quit && self.has_tray() && ui.button("最小化到托盘").ghost().clicked() {
                self.pending = None;
                ui.hide_window();
            }
            if ui.button("丢弃并继续").danger().clicked() {
                self.continue_draft(false);
            }
            if ui
                .button(if self.busy {
                    "保存中…"
                } else {
                    "保存并继续"
                })
                .primary()
                .clicked()
            {
                self.continue_draft(true);
            }
        });
    }

    pub(super) fn draft_bar(&mut self, ui: &mut Ui<'_>) {
        if !self.draft.dirty || self.editor.is_some() {
            return;
        }
        let t = ui.theme();
        let locked =
            self.locked() || self.batch.open() || self.confirm.is_some() || self.pending.is_some();
        let saving = matches!(self.after_save, Some(AfterSave::Draft));
        ui.column().w_fill().h(1).bg(t.border).children(|_| {});
        ui.row()
            .w_fill()
            .px(22)
            .py(13)
            .bg(t.surface)
            .gap(12)
            .items_center()
            .disabled(locked)
            .children(|ui| {
                ui.text("有未保存的修改").font_semibold();
                ui.text(&self.data().profile().name)
                    .muted()
                    .w_fill()
                    .truncate();
                if ui.button("放弃更改").outline().clicked() {
                    self.confirm = Some((
                        "放弃本次所有服务修改？服务、分组和顺序将恢复至上次保存的状态。".into(),
                        Action::Discard,
                    ));
                }
                if ui
                    .button(if saving {
                        "正在保存…"
                    } else {
                        "保存配置"
                    })
                    .primary()
                    .tooltip("一次保存全部服务修改  Ctrl+S")
                    .clicked()
                    || (!locked
                        && ui.input().preedit.is_empty()
                        && ui.shortcut_pressed(cpui::Shortcut::command('s')))
                {
                    self.save_draft();
                }
            });
    }
}
