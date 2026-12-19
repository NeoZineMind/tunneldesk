use super::{Icon, ServiceConfig, Ui, Workspace};
use cpui::{accesskit::Role, CursorIcon, Key, Place, Rect, Response};

struct Dragged {
    id: String,
    group: String,
}

enum Move {
    Step(String, bool),
    Drop(String, String, bool),
}

#[derive(Default)]
pub(super) struct Reorder {
    pending: Option<Move>,
    reveal: Option<String>,
    wrong_group: bool,
}

impl Reorder {
    pub fn step(&mut self, source: &str, down: bool) {
        self.pending = Some(Move::Step(source.to_owned(), down));
    }

    pub fn handle(&mut self, ui: &mut Ui<'_>, row: &ServiceConfig) {
        const HINT: &str = "在组内拖动排序，也可按 ↑ ↓ 移动，Esc 取消拖动";
        let dragging = ui.drag_payload::<Dragged>().is_some_and(|d| d.id == row.id);
        let handle = ui
            .canvas(24, 28)
            .rounded(5)
            .keys(&[Key::Up, Key::Down])
            .aria_role(Role::Button)
            .aria_label(format_args!("调整「{}」的顺序", row.name))
            .aria_description(HINT)
            .paint(|p| {
                let t = *p.theme();
                let active = dragging || p.response().hovered() || p.response().focused();
                let color = if active {
                    p.rounded(Rect::new(0., 0., 24., 28.), 5., t.muted);
                    t.accent
                } else {
                    t.muted_foreground
                };
                p.icon(Icon::GripVertical, Rect::new(3., 5., 18., 18.), color);
            });
        if self.reveal.as_deref() == Some(row.id.as_str()) {
            self.reveal = None;
            ui.scroll_into_view(&handle);
        }
        // CPUI owns pointer capture, Escape cancellation and scrolling at the edges.
        if ui.drag_source(&handle, || Dragged {
            id: row.id.clone(),
            group: row.group.trim().into(),
        }) {
            ui.drag_preview(|ui| {
                ui.text(&row.name).font_medium().truncate();
            });
        } else if !ui.is_dragging() {
            ui.tooltip(&handle, HINT);
            if handle.hovered() {
                ui.set_cursor(CursorIcon::Grab);
            }
            let down = ui.key_pressed_on(&handle, Key::Down);
            if down || ui.key_pressed_on(&handle, Key::Up) {
                self.step(&row.id, down);
            }
        }
    }

    pub fn target(&mut self, ui: &mut Ui<'_>, row: &ServiceConfig, response: &Response) {
        let mut target = ui.drop_target::<Dragged>(response);
        let Some((_, y)) = target.pointer_relative() else {
            return;
        };
        let Some(source) = target.payload() else {
            return;
        };
        if source.group != row.group.trim() {
            self.wrong_group = true;
            return;
        }
        if source.id == row.id {
            return;
        }
        let after = y > 0.5;
        if let Some(drag) = target.drop() {
            self.pending = Some(Move::Drop(drag.id, row.id.clone(), after));
            return;
        }
        // Keep the marker in the gap so it cannot cover the row's drop target.
        let r = response.rect();
        let edge = if after { r.y + r.h + 2. } else { r.y - 5. };
        let accent = ui.theme().accent;
        ui.overlay_for(response, Place::At(r.x, edge))
            .w(r.w)
            .h(3)
            .rounded(2)
            .bg(accent)
            .children(|_| {});
    }

    pub fn pending(&self) -> bool {
        self.pending.is_some()
    }

    pub fn finish(&mut self, ui: &mut Ui<'_>, data: &mut Workspace) -> bool {
        // Rows below the drop target may also request the cursor, e.g. selectable text.
        let wrong_group = std::mem::take(&mut self.wrong_group);
        if ui.drag_payload::<Dragged>().is_some() {
            ui.set_cursor(if wrong_group {
                CursorIcon::NotAllowed
            } else {
                CursorIcon::Grabbing
            });
        }
        let (source, target, after) = match self.pending.take() {
            Some(Move::Step(source, down)) => {
                let Some(target) = neighbor(data, &source, down) else {
                    return false;
                };
                (source, target.to_owned(), down)
            }
            Some(Move::Drop(source, target, after)) => (source, target, after),
            None => return false,
        };
        if !insert(data, &source, &target, after) {
            return false;
        }
        self.reveal = Some(source);
        ui.request_repaint();
        true
    }
}

pub fn neighbor<'a>(data: &'a Workspace, source: &str, down: bool) -> Option<&'a str> {
    let rows = &data.profile().services;
    let from = rows.iter().position(|r| r.id == source)?;
    let same = |r: &&ServiceConfig| r.group.trim() == rows[from].group.trim();
    let other = if down {
        rows[from + 1..].iter().find(same)
    } else {
        rows[..from].iter().rfind(same)
    }?;
    Some(&other.id)
}

// The draft assigns sort_order after each change. Only rotate slots in this group,
// including rows hidden by the search filter, leaving interleaved groups in place.
pub fn insert(data: &mut Workspace, source: &str, target: &str, after: bool) -> bool {
    let rows = &mut data.profile_mut().services;
    let Some(from) = rows.iter().position(|r| r.id == source) else {
        return false;
    };
    let Some(to) = rows.iter().position(|r| r.id == target) else {
        return false;
    };
    if from == to || rows[from].group.trim() != rows[to].group.trim() {
        return false;
    }
    let mut at = from;
    let advance = |i: usize| {
        if rows[at].group.trim() == rows[i].group.trim() {
            rows.swap(at, i);
            at = i;
        }
    };
    let edge = to + usize::from(after);
    if from < to {
        (from + 1..edge).for_each(advance);
    } else {
        (edge..from).rev().for_each(advance);
    }
    at != from
}

#[cfg(test)]
mod tests {
    use super::*;

    fn example() -> Workspace {
        let mut data = Workspace::default();
        for (id, group) in [("a", ""), ("x", "other"), ("b", " "), ("c", ""), ("d", "")] {
            let mut row = data.new_service();
            row.id = id.into();
            row.name = id.into();
            row.group = group.into();
            data.profile_mut().services.push(row);
        }
        data
    }

    fn ids(data: &Workspace) -> Vec<&str> {
        data.profile()
            .services
            .iter()
            .map(|r| r.id.as_str())
            .collect()
    }

    #[test]
    fn insertion_keeps_other_groups_in_place_and_includes_filtered_rows() {
        let mut data = example();
        assert!(insert(&mut data, "a", "c", true));
        assert_eq!(ids(&data), ["b", "x", "c", "a", "d"]);
        assert!(insert(&mut data, "d", "c", false));
        assert_eq!(ids(&data), ["b", "x", "d", "c", "a"]);
        assert!(insert(&mut data, "a", "b", true));
        assert_eq!(ids(&data), ["b", "x", "a", "d", "c"]);
        assert!(insert(&mut data, "b", "c", false));
        assert_eq!(ids(&data), ["a", "x", "d", "b", "c"]);
    }

    #[test]
    fn neighbors_and_ignored_drops_do_not_change_the_draft() {
        let mut data = example();
        assert_eq!(neighbor(&data, "b", false), Some("a"));
        assert_eq!(neighbor(&data, "a", true), Some("b"));
        assert_eq!(neighbor(&data, "a", false), None);
        assert_eq!(neighbor(&data, "d", true), None);
        assert_eq!(neighbor(&data, "x", true), None);
        assert!(!insert(&mut data, "a", "b", false));
        assert!(!insert(&mut data, "b", "a", true));
        assert!(!insert(&mut data, "a", "a", true));
        assert!(!insert(&mut data, "x", "a", false));
        assert!(!insert(&mut data, "a", "missing", true));
        assert!(!insert(&mut data, "missing", "a", false));
        assert_eq!(ids(&data), ["a", "x", "b", "c", "d"]);
    }

    #[test]
    fn handle_moves_with_arrows_and_escape_cancels_a_drag() {
        struct List {
            data: Workspace,
            reorder: Reorder,
            rects: Vec<Rect>,
        }
        impl cpui::App for List {
            fn ui(&mut self, ui: &mut Ui<'_>) {
                self.rects.clear();
                ui.column().w_fill().gap(10).children(|ui| {
                    for row in &self.data.profile().services {
                        if row.id == "b" {
                            continue; // Filtered out, but still the next neighbor of a.
                        }
                        ui.key(&row.id, |ui| {
                            let (_, response) = ui
                                .row()
                                .w_fill()
                                .items_center()
                                .children_with_response(|ui| {
                                    self.reorder.handle(ui, row);
                                    ui.text(&row.name);
                                });
                            self.rects.push(response.rect());
                            self.reorder.target(ui, row, &response);
                        });
                    }
                });
                self.reorder.finish(ui, &mut self.data);
            }
        }
        let mut list = List {
            data: example(),
            reorder: Reorder::default(),
            rects: vec![],
        };
        let mut ctx = cpui::Context::new(cpui::Theme::light());
        let mut screen = cpui::Offscreen::new(300., 240., 1.).unwrap();
        ctx.frame(&mut screen, &mut list);
        for key in [Key::Tab, Key::Down] {
            ctx.input.push_key(key);
            ctx.frame(&mut screen, &mut list);
        }
        assert_eq!(ids(&list.data), ["b", "x", "a", "c", "d"]);
        ctx.input.push_key(Key::Up);
        ctx.frame(&mut screen, &mut list);
        assert_eq!(ids(&list.data), ["a", "x", "b", "c", "d"]);

        for cancel in [true, false] {
            ctx.frame(&mut screen, &mut list);
            let (a, c) = (list.rects[0], list.rects[2]);
            ctx.input.pointer = Some((a.x + 12., a.y + a.h / 2.));
            ctx.input.down = true;
            ctx.input.pressed = true;
            ctx.frame(&mut screen, &mut list);
            ctx.input.pointer = Some((c.x + 65., c.y + c.h * 0.75));
            ctx.frame(&mut screen, &mut list);
            if cancel {
                ctx.input.push_key(Key::Escape);
                ctx.frame(&mut screen, &mut list);
            }
            ctx.input.down = false;
            ctx.input.released = true;
            ctx.frame(&mut screen, &mut list);
            if cancel {
                assert_eq!(ids(&list.data), ["a", "x", "b", "c", "d"]);
            }
        }
        assert_eq!(ids(&list.data), ["b", "x", "c", "a", "d"]);
    }
}
