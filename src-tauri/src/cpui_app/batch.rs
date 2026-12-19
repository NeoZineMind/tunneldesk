use super::{ServiceConfig, Ui, Workspace};
use anyhow::{ensure, Result};
use std::collections::{BTreeSet, HashSet};

#[derive(Default)]
pub(super) struct Batch {
    active: bool,
    selected: HashSet<String>,
    edit: Option<Changes>,
}

#[derive(Default)]
struct Changes {
    tunnel: String,
    change_group: bool,
    group: String,
    error: Option<String>,
}

impl Batch {
    pub fn active(&self) -> bool {
        self.active
    }

    pub fn begin(&mut self) {
        *self = Self {
            active: true,
            ..Self::default()
        };
    }

    pub fn open(&self) -> bool {
        self.edit.is_some()
    }

    fn retain_visible(&mut self, visible: &[String]) {
        if !self.selected.is_empty() {
            let ids = visible.iter().map(String::as_str).collect::<HashSet<_>>();
            self.selected.retain(|id| ids.contains(id.as_str()));
        }
        if self.selected.is_empty() {
            self.edit = None;
        }
    }

    pub fn toolbar(&mut self, ui: &mut Ui<'_>, visible: &[String]) {
        if !self.active {
            return;
        }
        self.retain_visible(visible);
        ui.row().w_fill().items_center().gap(10).children(|ui| {
            ui.text(format!(
                "已选 {} / {} 个服务",
                self.selected.len(),
                visible.len()
            ))
            .w_fill()
            .text_sm();
            if ui
                .button("选中全部结果")
                .small()
                .link()
                .disabled(visible.is_empty())
                .clicked()
            {
                self.selected.extend(visible.iter().cloned());
            }
            if ui
                .button("批量修改")
                .small()
                .primary()
                .disabled(self.selected.is_empty())
                .clicked()
            {
                self.edit = Some(Changes::default());
            }
            if ui.button("取消选择").small().outline().clicked()
                || (!self.open()
                    && ui.input().preedit.is_empty()
                    && ui.key_pressed(cpui::Key::Escape))
            {
                *self = Self::default();
            }
        });
    }

    pub fn checkbox(&mut self, ui: &mut Ui<'_>, row: &ServiceConfig) {
        let mut checked = self.selected.contains(&row.id);
        if ui
            .checkbox(&mut checked, "")
            .aria_label(format!("选择服务 {}", row.name))
            .changed()
        {
            if checked {
                self.selected.insert(row.id.clone());
            } else {
                self.selected.remove(&row.id);
            }
        }
    }

    pub fn dialog(&mut self, ui: &mut Ui<'_>, data: &mut Workspace) -> bool {
        let Some(edit) = &mut self.edit else {
            return false;
        };
        ui.heading(format!("批量修改 {} 个服务", self.selected.len()));
        edit.fields(ui, data);
        if let Some(error) = &edit.error {
            let color = ui.theme().danger;
            ui.text(error).text_color(color).w_fill().text_sm();
        }
        ui.text("仅修改选中的服务，点击“保存配置”后生效。")
            .muted()
            .text_sm()
            .w_fill();
        let (cancel, apply) = ui.row().w_fill().justify_end().gap(10).children(|ui| {
            let cancel = ui.button("取消").outline().clicked();
            let apply = ui
                .button("应用到草稿")
                .primary()
                .disabled(self.selected.is_empty() || !edit.has_target())
                .clicked();
            (cancel, apply)
        });
        if cancel || (ui.input().preedit.is_empty() && ui.key_pressed(cpui::Key::Escape)) {
            self.edit = None;
        } else if apply {
            match edit.apply(&self.selected, data) {
                Ok(changed) => {
                    *self = Self::default();
                    return changed;
                }
                Err(error) => edit.error = Some(error.to_string()),
            }
        }
        false
    }
}

impl Changes {
    fn has_target(&self) -> bool {
        !self.tunnel.is_empty() || self.change_group
    }

    fn fields(&mut self, ui: &mut Ui<'_>, data: &Workspace) {
        let mut tunnels = vec![(String::new(), "保持原隧道")];
        tunnels.extend(
            data.settings
                .tunnels
                .iter()
                .map(|t| (t.id.clone(), t.name.as_str())),
        );
        ui.field("所属隧道").children(|ui| {
            if ui.select(&mut self.tunnel, &tunnels).w_fill().changed() {
                self.error = None;
            }
        });
        if ui.checkbox(&mut self.change_group, "更改分组").changed() {
            self.error = None;
        }
        if self.change_group {
            ui.field("目标分组").children(|ui| {
                ui.row().w_fill().items_center().gap(8).children(|ui| {
                    if ui
                        .text_input(&mut self.group)
                        .placeholder("输入新分组，留空移至未分组")
                        .w_fill()
                        .changed()
                    {
                        self.error = None;
                    }
                    let pick = ui.button("选择分组").small().outline().response();
                    ui.dropdown_menu(&pick)
                        .align(cpui::Align::End)
                        .children(|ui| {
                            if ui.menu_item("移至未分组").clicked() {
                                self.group.clear();
                                self.error = None;
                            }
                            let groups = data
                                .profile()
                                .services
                                .iter()
                                .map(|row| row.group.trim())
                                .filter(|g| !g.is_empty())
                                .collect::<BTreeSet<_>>();
                            if !groups.is_empty() {
                                ui.menu_separator();
                            }
                            for name in groups {
                                if ui.menu_item(name).clicked() {
                                    self.group = name.to_owned();
                                    self.error = None;
                                }
                            }
                        });
                });
            });
        }
    }

    fn apply(&self, selected: &HashSet<String>, data: &mut Workspace) -> Result<bool> {
        ensure!(!selected.is_empty(), "请选择要修改的服务");
        ensure!(self.has_target(), "请选择隧道或更改分组");
        ensure!(
            self.tunnel.is_empty() || data.settings.tunnels.iter().any(|t| t.id == self.tunnel),
            "目标隧道不存在"
        );
        let group = self.group.trim();
        ensure!(
            !self.change_group || group.chars().count() <= 80,
            "分组名称不能超过 80 个字符"
        );

        let mut next = data.clone();
        let rows = &mut next.profile_mut().services;
        let mut moved = Vec::new();
        let mut found = 0;
        let mut changed = false;
        for mut row in std::mem::take(rows) {
            if selected.contains(&row.id) {
                found += 1;
                if !self.tunnel.is_empty() && row.tunnel_id != self.tunnel {
                    row.tunnel_id.clone_from(&self.tunnel);
                    changed = true;
                }
                if self.change_group && row.group != group {
                    row.group = group.to_owned();
                    moved.push(row);
                    continue;
                }
            }
            rows.push(row);
        }
        ensure!(found == selected.len(), "所选服务发生变化，请重新选择");
        if !moved.is_empty() {
            // Keep the original relative order, including members already in the target group.
            // The service draft assigns sort_order from this vector after a successful edit.
            let at = rows
                .iter()
                .rposition(|row| row.group == group)
                .map_or(rows.len(), |i| i + 1);
            rows.splice(at..at, moved);
            changed = true;
        }
        if changed {
            next.validate(data)?;
            *data = next;
        }
        Ok(changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn example() -> Workspace {
        let mut data = Workspace::default();
        data.settings.tunnels.push(crate::model::TunnelConfig {
            id: "other".into(),
            name: "另一隧道".into(),
            ..Default::default()
        });
        for (id, group) in [
            ("a", "A"),
            ("b", "B"),
            ("c", "C"),
            ("d", "A"),
            ("e", "B"),
            ("f", "C"),
        ] {
            let mut row = data.new_service();
            row.id = id.into();
            row.name = id.into();
            row.domain = format!("{id}.internal");
            row.local_ip = data.assign_ip(&row.domain, "").unwrap();
            row.port = 3306;
            row.group = group.into();
            data.profile_mut().services.push(row);
        }
        data
    }

    #[test]
    fn moves_only_incoming_services_after_last_existing_member_in_source_order() {
        let mut data = example();
        let before = data.clone();
        let selected = HashSet::from(["d".into(), "b".into(), "a".into()]);
        let edit = Changes {
            tunnel: "other".into(),
            change_group: true,
            group: "  B  ".into(),
            ..Default::default()
        };
        assert!(edit.apply(&selected, &mut data).unwrap());
        let rows = &data.profile().services;
        assert_eq!(
            rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            ["b", "c", "e", "a", "d", "f"]
        );
        for row in rows {
            if selected.contains(&row.id) {
                assert_eq!(row.group, "B");
                assert_eq!(row.tunnel_id, "other");
            } else {
                let old = before
                    .profile()
                    .services
                    .iter()
                    .find(|r| r.id == row.id)
                    .unwrap();
                assert_eq!(
                    serde_json::to_value(row).unwrap(),
                    serde_json::to_value(old).unwrap()
                );
            }
        }
        assert!(!edit.apply(&selected, &mut data).unwrap());
    }

    #[test]
    fn can_change_tunnel_alone_create_a_group_and_remove_it() {
        let mut data = example();
        let selected = HashSet::from(["a".into()]);
        let mut edit = Changes {
            tunnel: "other".into(),
            ..Default::default()
        };
        assert!(edit.apply(&selected, &mut data).unwrap());
        assert_eq!(data.profile().services[0].group, "A");
        assert_eq!(data.profile().services[0].tunnel_id, "other");
        edit.tunnel.clear();
        edit.change_group = true;
        for group in ["域".repeat(80), "  ".to_owned()] {
            edit.group = group.clone();
            assert!(edit.apply(&selected, &mut data).unwrap());
            let row = data.profile().services.last().unwrap();
            assert_eq!(row.id, "a");
            assert_eq!(row.group, group.trim());
            assert_eq!(row.tunnel_id, "other");
        }
    }

    #[test]
    fn invalid_changes_and_stale_selections_leave_draft_intact() {
        let mut data = example();
        let before = serde_json::to_value(&data.profiles).unwrap();
        let mut selected = HashSet::from(["a".into()]);
        let mut edit = Changes::default();
        assert!(edit.apply(&selected, &mut data).is_err());
        edit.tunnel = "missing".into();
        assert!(edit.apply(&selected, &mut data).is_err());
        edit.tunnel = "other".into();
        edit.change_group = true;
        edit.group = "域".repeat(81);
        assert!(edit.apply(&selected, &mut data).is_err());
        edit.group.clear();
        selected.insert("deleted".into());
        assert!(edit.apply(&selected, &mut data).is_err());
        assert_eq!(serde_json::to_value(&data.profiles).unwrap(), before);
    }

    #[test]
    fn escape_preserves_selection_and_filtering_drops_hidden_rows() {
        struct Preview(Batch, Workspace);
        impl cpui::App for Preview {
            fn ui(&mut self, ui: &mut Ui<'_>) {
                assert!(!self.0.dialog(ui, &mut self.1));
            }
        }
        let mut app = Preview(Batch::default(), example());
        let before = serde_json::to_value(&app.1.profiles).unwrap();
        app.0.begin();
        app.0.selected = HashSet::from(["a".into(), "b".into()]);
        app.0.edit = Some(Changes {
            change_group: true,
            group: "C".into(),
            ..Default::default()
        });
        let mut ctx = cpui::Context::new(cpui::Theme::light());
        let mut target = cpui::Offscreen::new(620., 480., 1.).unwrap();
        ctx.frame(&mut target, &mut app);
        ctx.input.push_key(cpui::Key::Escape);
        ctx.frame(&mut target, &mut app);
        assert!(!app.0.open() && app.0.active());
        assert_eq!(app.0.selected.len(), 2);
        assert_eq!(serde_json::to_value(&app.1.profiles).unwrap(), before);
        app.0.retain_visible(&["b".into()]);
        assert_eq!(app.0.selected, HashSet::from(["b".into()]));
        app.0.edit = Some(Changes::default());
        app.0.retain_visible(&[]);
        assert!(app.0.selected.is_empty() && !app.0.open());
    }
}
