use super::*;
use crate::{config, host_key::Prompt};
use cpui::{Context, Offscreen};

fn example() -> Workspace {
    let mut d = Workspace::default();
    d.settings.tunnels[0].name = "开发跳板机".into();
    d.settings.tunnels[0].ssh.host = "gateway.example".into();
    d.settings.tunnels[0].ssh.username = "demo".into();
    d.profile_mut().name = "开发环境".into();
    for (i, (name, domain, port, local)) in [
        ("订单数据库", "db.internal", 3306, 13306),
        ("缓存服务", "cache.internal", 6379, 16379),
        ("搜索引擎", "search.internal", 9200, 19200),
    ]
    .into_iter()
    .enumerate()
    {
        let mut r = d.new_service();
        r.name = name.into();
        r.group = if i == 2 { "搜索" } else { "数据服务" }.into();
        r.domain = domain.into();
        r.port = port;
        r.local_port = Some(local);
        r.local_ip = d.assign_ip(domain, "").unwrap();
        d.profile_mut().services.push(r);
    }
    d
}

#[test]
fn mapping_defaults_and_collisions() {
    let d = example();
    assert_eq!(d.assign_ip("DB.INTERNAL", "").unwrap(), "127.77.0.10");
    assert_eq!(d.assign_ip("other.internal", "").unwrap(), "127.77.0.13");
    let mut host = "mysql.internal:3306".into();
    let mut port = String::new();
    workspace::split_domain(&mut host, &mut port);
    assert_eq!(host, "mysql.internal");
    assert_eq!(port, "3306");
    let mut next = d.clone();
    let mut copy = next.profile().services[0].clone();
    copy.id = workspace::id("other");
    next.profile_mut().services.push(copy);
    assert!(next.validate(&d).is_err());
    next.profile_mut().services.last_mut().unwrap().local_port = None;
    assert!(next.validate(&d).is_ok());
    next.profile_mut().services.last_mut().unwrap().tunnel_id = "missing".into();
    assert!(next.validate(&d).is_err());
}
#[test]
fn save_backs_up_and_refuses_external_edits() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let mut before = example();
    config::write_configuration_pair_in_dir(dir, &before.settings, &before.profiles).unwrap();
    before.revision = workspace::revision(dir).unwrap();
    let mut next = before.clone();
    let ids = &before.profile().services;
    assert!(reorder::insert(&mut next, &ids[0].id, &ids[1].id, true));
    next.profile_mut().services[0].sort_order = 10;
    next.profile_mut().services[1].sort_order = 20;
    next.save(&before, dir).unwrap();
    assert_eq!(
        config::list_config_backups_in_dir(dir.join("backups"))
            .unwrap()
            .len(),
        1
    );
    let saved = config::load_profiles_from_path(dir.join("profiles.json")).unwrap();
    assert_eq!(saved.profiles[0].services[0].name, "缓存服务");
    assert!(before.check(dir).is_err());
    std::fs::write(dir.join("settings.json"), "external").unwrap();
    assert!(next.clone().save(&next, dir).is_err());
    assert_eq!(
        std::fs::read_to_string(dir.join("settings.json")).unwrap(),
        "external"
    );
}

#[test]
fn closing_fingerprint_review_never_accepts_key() {
    let (mut app, _) = Desk::new();
    let mut reply = app.sink.confirm("test", "trust", "fingerprint".into());
    if let Event::Prompt(q) = app.rx.recv().unwrap() {
        app.question = Some(q);
    } else {
        panic!("unexpected event")
    }
    assert!(!app.close_requested(Window::MAIN));
    assert!(!reply.try_recv().unwrap());
}

#[test]
fn render_pages_and_editors_without_live_backend() {
    let (mut app, jobs) = Desk::new();
    app.loaded = true;
    app.login = Some(Ok(false));
    app.view.status.privilege.can_modify_hosts = true;
    app.view.status.privilege.message = "拥有直接写入 hosts 文件的权限".into();
    let mut images = std::collections::HashSet::new();
    for (dark, width, height) in [(false, 1160, 760), (true, 920, 620)] {
        let mut ctx = Context::new(theme(dark));
        ctx.set_themes(theme(false), theme(true));
        ctx.set_system_dark(dark);
        let mut target = Offscreen::new(width as f32, height as f32, 1.).unwrap();
        app.view.data = Workspace::default();
        app.page = Page::Overview;
        app.editor = None;
        for ix in 0..=12 {
            if ix == 1 {
                app.view.data = example();
            }
            if (1..=6).contains(&ix) {
                app.page = PAGES[ix - 1].0;
            }
            if ix == 7 {
                app.page = Page::Tunnels;
            } else if ix == 8 || ix == 11 {
                app.page = Page::Services;
            } else if ix == 9 {
                app.page = Page::Settings;
            }
            app.editor = match ix {
                7 => Some(Editor::tunnel(app.view.data.settings.tunnels[0].clone())),
                8 => Some(Editor::service(app.view.data.profile().services[0].clone())),
                9 => Some(Editor::settings(BehaviorSettings::default())),
                10 => Some(Editor::profiles(&app.view.data)),
                11 => Some(Editor::import(app.view.data.profiles.clone(), &app.view.data).unwrap()),
                12 => {
                    app.exit = true;
                    None
                }
                _ => None,
            };
            for _ in 0..3 {
                assert!(!ctx.frame(&mut target, &mut app).quit);
            }
            let image = target.snapshot();
            let bytes = image
                .pixels
                .iter()
                .flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8])
                .collect::<Vec<_>>();
            assert_eq!(bytes.len(), (width * height * 3) as usize);
            assert!(
                images.insert(config::backup_revision(&bytes)),
                "duplicate screen {ix}"
            );
            if std::env::var_os("TUNNELDESK_RENDER_TESTS").is_some() {
                let dir = std::path::Path::new("target/cpui-snapshots");
                std::fs::create_dir_all(dir).unwrap();
                let file =
                    std::fs::File::create(dir.join(format!("page-{width}-{ix}.png"))).unwrap();
                let mut encoder = png::Encoder::new(file, width, height);
                encoder.set_color(png::ColorType::Rgb);
                encoder
                    .write_header()
                    .unwrap()
                    .write_image_data(&bytes)
                    .unwrap();
            }
        }
        app.exit = false;
    }
    assert_eq!(images.len(), 26);
    assert!(jobs.try_recv().is_err());
}

struct EditorTest {
    desk: Desk,
    jobs: mpsc::Receiver<Job>,
    ctx: Context,
    target: Offscreen,
    now: std::time::Instant,
}

impl EditorTest {
    fn new() -> Self {
        let (mut desk, jobs) = Desk::new();
        desk.loaded = true;
        desk.view.data = example();
        desk.page = Page::Services;
        Self {
            desk,
            jobs,
            ctx: Context::new(theme(false)),
            target: Offscreen::new(920., 620., 1.).unwrap(),
            now: std::time::Instant::now(),
        }
    }
    fn frame(&mut self) {
        self.ctx.input.time = Some(self.now);
        self.now += std::time::Duration::from_millis(50);
        self.ctx.frame(&mut self.target, &mut self.desk);
    }
    fn click(&mut self, x: f32, y: f32) {
        self.frame();
        self.frame();
        self.ctx.input.pointer = Some((x, y));
        self.ctx.input.down = true;
        self.ctx.input.pressed = true;
        self.frame();
        self.ctx.input.down = false;
        self.ctx.input.released = true;
        self.frame();
    }
    fn key(&mut self, key: cpui::Key) {
        self.ctx.input.push_key(key);
        self.frame();
    }
    fn shortcut(&mut self, key: char) {
        self.ctx.input.push_shortcut(cpui::Shortcut::command(key));
        self.frame();
    }
    fn type_text(&mut self, text: &str) {
        self.ctx.input.text = text.into();
        self.frame();
    }
    fn event(&mut self, event: Event) {
        cpui::doctest::update(|app| self.desk.process(event, app));
    }
    fn staged(&self) -> &Workspace {
        assert!(
            self.jobs.try_recv().is_err(),
            "an edit must not be written yet"
        );
        assert!(self.desk.draft.dirty);
        self.desk.data()
    }

    fn saved(&self) -> Workspace {
        let Job::Save(data, secret) = self.jobs.try_recv().expect("save action") else {
            panic!("unexpected action")
        };
        assert!(secret.is_none());
        *data
    }
}

#[test]
fn clicking_navigation_edit_and_save_submits_the_displayed_mapping() {
    let mut app = EditorTest::new();
    app.desk.page = Page::Overview;
    app.click(91., 248.);
    assert!(app.desk.page == Page::Services);
    app.click(820., 226.);
    assert!(matches!(app.desk.editor, Some(Editor::Service(_))));
    app.type_text("一号");
    app.click(860., 592.);
    assert_eq!(app.staged().profile().services[0].name, "订单数据库一号");
    assert!(app.desk.editor.is_none());
    app.click(854., 591.);
    let data = app.saved();
    assert_eq!(data.profile().services.len(), 3);
    assert_eq!(
        data.profile().services[0].listener_address(),
        "127.77.0.10:13306"
    );
}

#[test]
fn typed_and_pasted_addresses_keep_manual_local_ports() {
    for paste in [true, false] {
        let mut app = EditorTest::new();
        let mut row = app.desk.view.data.new_service();
        row.local_port = Some(20000);
        app.desk.open(Editor::service(row));
        app.frame();
        app.type_text("数据分析");
        app.key(cpui::Key::Tab);
        if paste {
            app.ctx.input.push_shortcut(cpui::Shortcut::command('v'));
            app.type_text("analytics.internal:9200");
        } else {
            app.type_text("analytics.internal:");
            for ch in ["9", "2", "0", "0"] {
                app.type_text(ch);
            }
        }
        app.shortcut('s');
        let data = app.staged();
        let r = data.profile().services.last().unwrap();
        assert_eq!(r.name, "数据分析");
        assert_eq!(r.domain, "analytics.internal");
        assert_eq!(r.port, 9200);
        assert_eq!(r.local_port, Some(20000));
    }
}

#[test]
fn dirty_editor_protects_cancel_and_sidebar_and_retries_after_partial_save() {
    let mut app = EditorTest::new();
    app.desk
        .open(Editor::service(app.desk.view.data.new_service()));
    app.frame();
    app.key(cpui::Key::Escape);
    assert!(app.desk.editor.is_none());
    app.desk.open(Editor::service(
        app.desk.view.data.profile().services[0].clone(),
    ));
    app.frame();
    app.type_text("二号");
    app.key(cpui::Key::Escape);
    assert!(app.desk.leave == Some(Page::Services));
    app.key(cpui::Key::Escape);
    assert!(app.desk.leave.is_none());
    app.click(90., 296.);
    assert!(app.desk.leave == Some(Page::Tunnels));
    app.key(cpui::Key::Escape);
    app.shortcut('s');
    assert_eq!(app.staged().profile().services[0].name, "订单数据库二号");
    app.shortcut('s');
    let first = app.saved();
    app.event(Event::Done(Err("写入失败".into())));
    assert!(!app.desk.busy);
    assert_eq!(app.staged().profile().services, first.profile().services);
    assert_eq!(app.desk.view.data.profile().services[0].name, "订单数据库");
    app.shortcut('s');
    let data = app.saved();
    app.event(Event::Ready(Box::new(Snapshot {
        data,
        ..Default::default()
    })));
    app.event(Event::Done(Ok("成功".into())));
    assert!(!app.desk.draft.dirty);
    assert_eq!(
        app.desk.view.data.profile().services[0].name,
        "订单数据库二号"
    );
}

#[test]
fn list_search_and_copy_offer_a_distinct_listener_and_drop_stale_replies() {
    let mut app = EditorTest::new();
    let original = app.desk.view.data.profile().services[0].clone();
    for q in ["db.internal:3306", "db.internal:13306", "127.77.0.10:13306"] {
        assert!(Desk::service_matches(&original, "开发跳板机", q));
    }
    let mut first = app.desk.duplicate_service(&original);
    first.local_port = Some(13307);
    app.desk.view.data.profile_mut().services.push(first);
    let second = app.desk.duplicate_service(&original);
    assert_eq!(second.name, "订单数据库 副本 2");
    app.desk.open(Editor::duplicate(second));
    app.frame();
    let Job::Listener(req) = app.jobs.try_recv().unwrap() else {
        panic!()
    };
    assert!(!app.desk.busy);
    app.shortcut('s');
    assert!(app.desk.notice.is_none() && app.jobs.try_recv().is_err());
    app.click(637., 215.);
    app.shortcut('a');
    app.type_text("25000");
    let reply = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(req.run());
    app.event(Event::Listener(reply));
    app.shortcut('s');
    let data = app.staged();
    assert_eq!(
        data.profile().services.last().unwrap().local_port,
        Some(25000)
    );
}

#[test]
fn duplicate_auto_suggestion_is_valid_and_not_a_manual_change() {
    let mut app = EditorTest::new();
    let copy = app
        .desk
        .duplicate_service(&app.desk.view.data.profile().services[0]);
    app.desk.open(Editor::duplicate(copy));
    app.frame();
    let Job::Listener(req) = app.jobs.try_recv().unwrap() else {
        panic!()
    };
    let reply = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(req.run());
    app.event(Event::Listener(reply));
    assert!(!app.desk.editor.as_ref().unwrap().dirty(&app.desk.view.data));
    app.frame();
    app.click(744., 592.);
    let data = app.staged();
    let copy = data.profile().services.last().unwrap();
    assert_eq!(copy.port, 3306);
    assert_ne!(copy.listener_port(), 13306);
    assert!(matches!(app.desk.editor, Some(Editor::Service(_))));
    assert!(!app.desk.editor.as_ref().unwrap().dirty(&app.desk.view.data));
}

#[test]
fn test_runs_only_after_success_and_uses_the_edited_tunnel() {
    let mut app = EditorTest::new();
    app.desk.page = Page::Tunnels;
    let mut second = app.desk.view.data.settings.tunnels[0].clone();
    second.id = "secondary".into();
    app.desk.view.data.settings.tunnels.push(second.clone());
    app.desk.open(Editor::tunnel(second));
    app.click(644., 316.);
    app.type_text("mock password");
    app.click(749., 592.);
    let Job::Save(data, Some(secret)) = app.jobs.try_recv().unwrap() else {
        panic!()
    };
    assert_eq!(secret.value, "mock password");
    let data = *data;
    app.event(Event::Ready(Box::new(Snapshot {
        data,
        ..Default::default()
    })));
    assert!(app.jobs.try_recv().is_err());
    app.event(Event::Done(Err("凭据写入失败".into())));
    assert!(app.jobs.try_recv().is_err());
    assert!(app.desk.editor.is_some());
    app.click(749., 592.);
    let Job::Save(_, Some(secret)) = app.jobs.try_recv().unwrap() else {
        panic!()
    };
    assert_eq!(secret.value, "mock password");
    app.event(Event::Done(Ok("保存成功".into())));
    assert!(matches!(app.jobs.try_recv(),Ok(Job::Test(id)) if id=="secondary"));
}
#[test]
fn busy_ui_never_queues_two_start_requests() {
    let (mut desk, jobs) = Desk::new();
    desk.view.data = example();
    desk.submit(Job::Start(None));
    desk.submit(Job::Start(None));
    assert!(matches!(jobs.try_recv(), Ok(Job::Start(None))));
    assert!(jobs.try_recv().is_err());
}

#[test]
fn search_shortcut_replaces_query_and_create_respects_running_state() {
    let mut app = EditorTest::new();
    app.desk.filter = "订单数据库".into();
    app.frame();
    app.shortcut('f');
    app.type_text("cache.internal:16379");
    assert_eq!(app.desk.filter, "cache.internal:16379");
    app.desk.view.status.running = true;
    app.shortcut('n');
    assert!(app.desk.editor.is_none());
    app.desk.view.status.running = false;
    app.shortcut('n');
    assert!(matches!(app.desk.editor, Some(Editor::Service(_))));
}

#[test]
fn profile_editor_rejects_new_duplicates_and_confirms_service_count_before_removing() {
    let mut app = EditorTest::new();
    app.desk.view.data.profile_mut().name = "DEV".into();
    app.desk.open(Editor::profiles(&app.desk.view.data));
    let Some(Editor::Profiles(d, _)) = app.desk.editor.as_mut() else {
        panic!()
    };
    d.profiles.profiles.push(ServiceProfile {
        id: "new".into(),
        name: " dev ".into(),
        enabled: true,
        services: vec![],
    });
    app.frame();
    app.shortcut('s');
    assert!(app.jobs.try_recv().is_err());
    let Some(Editor::Profiles(d, _)) = app.desk.editor.as_mut() else {
        panic!()
    };
    d.profiles.profiles.remove(0);
    d.settings.current_profile_id = "new".into();
    app.shortcut('s');
    assert!(app.desk.confirm.as_ref().unwrap().0.contains("3 个服务"));
    assert!(app.jobs.try_recv().is_err());
}

impl EditorTest {
    fn rename(&mut self, index: usize, value: &str) {
        let mut row = self.desk.data().profile().services[index].clone();
        row.name = value.into();
        self.desk.apply_row(row);
    }

    fn capture(&mut self, name: &str) {
        if !self.ctx.input.down {
            self.ctx.input.pointer = None;
        }
        self.frame();
        self.now += std::time::Duration::from_millis(300);
        self.frame();
        if std::env::var_os("TUNNELDESK_RENDER_TESTS").is_some() {
            use std::path::Path;
            let dir = Path::new("target/cpui-snapshots");
            std::fs::create_dir_all(dir).unwrap();
            let shot = self.target.snapshot();
            let bytes = shot
                .pixels
                .iter()
                .flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8])
                .collect::<Vec<_>>();
            let file = std::fs::File::create(dir.join(format!("page-{name}.png"))).unwrap();
            let mut encoder = png::Encoder::new(file, 920, 620);
            encoder.set_color(png::ColorType::Rgb);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(&bytes)
                .unwrap();
        }
    }
}

#[test]
fn group_drag_toggle_and_rename_write_once_and_reload_in_order() {
    let mut app = EditorTest::new();
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    config::write_configuration_pair_in_dir(
        dir,
        &app.desk.view.data.settings,
        &app.desk.view.data.profiles,
    )
    .unwrap();
    app.desk.view.data.revision = workspace::revision(dir).unwrap();
    let before = app.desk.view.data.clone();
    app.frame();
    app.frame();
    app.ctx.input.pointer = Some((244., 226.));
    app.ctx.input.down = true;
    app.ctx.input.pressed = true;
    app.frame();
    app.ctx.input.pointer = Some((492., 297.));
    app.capture("drag");
    app.ctx.input.down = false;
    app.ctx.input.released = true;
    app.frame();
    assert_eq!(app.staged().profile().services[0].name, "缓存服务");
    app.click(273., 226.);
    assert!(!app.staged().profile().services[0].enabled);
    app.rename(1, "交易数据库");
    app.capture("draft");
    assert_eq!(
        app.desk.view.data.profile().services,
        before.profile().services
    );
    assert_eq!(workspace::revision(dir).unwrap(), before.revision);
    app.shortcut('s');
    let mut next = app.saved();
    app.shortcut('s');
    assert!(app.jobs.try_recv().is_err());
    next.save(&before, dir).unwrap();
    assert_eq!(
        config::list_config_backups_in_dir(dir.join("backups"))
            .unwrap()
            .len(),
        1
    );
    let parsed: ProfilesFile =
        serde_json::from_slice(&std::fs::read(dir.join("profiles.json")).unwrap()).unwrap();
    let mut rows = parsed.profiles[0].services.clone();
    rows.sort_by_key(|s| s.sort_order);
    assert_eq!(rows[0].name, "缓存服务");
    assert!(!rows[0].enabled);
    assert_eq!(rows[1].name, "交易数据库");
    assert_eq!(rows[2].name, "搜索引擎");
    app.event(Event::Ready(Box::new(Snapshot {
        data: next,
        ..Default::default()
    })));
    assert!(app.desk.draft.dirty);
    app.event(Event::Done(Ok("已保存".into())));
    assert!(!app.desk.draft.dirty);
    assert_eq!(&app.desk.data().profile().services, &rows);
}

#[test]
fn batch_selection_filters_apply_to_only_checked_rows() {
    let mut app = EditorTest::new();
    app.click(611., 112.);
    assert!(app.desk.batch.active());
    app.capture("batch-list");
    app.click(695., 152.);
    app.capture("batch-selected");
    app.shortcut('f');
    app.type_text("数据服务");
    app.click(775., 152.);
    assert!(app.desk.batch.open());
    app.capture("batch-dialog");
    app.click(187., 326.);
    app.capture("batch-group");
    app.click(285., 347.);
    app.type_text("开发数据");
    app.capture("batch-edit");
    app.click(695., 441.);
    assert!(!app.desk.batch.active());
    let rows = &app.staged().profile().services;
    assert_eq!(rows.iter().filter(|r| r.group == "开发数据").count(), 2);
    assert_eq!(
        rows.iter().find(|r| r.name == "搜索引擎").unwrap().group,
        "搜索"
    );
    app.desk.filter.clear();
    app.capture("batch-result");
    app.shortcut('s');
    assert_eq!(
        app.saved().profile().services,
        app.desk.data().profile().services
    );
    assert!(app.jobs.try_recv().is_err());
}

#[test]
fn discard_cancel_and_reverse_edits_restore_the_original_rows() {
    let mut app = EditorTest::new();
    let before = app.desk.data().profile().services.clone();
    app.rename(0, "临时");
    app.rename(0, &before[0].name);
    assert!(!app.desk.draft.dirty);
    app.rename(0, "修改");
    app.desk
        .request(Action::RemoveService(before[1].id.clone()));
    assert_eq!(app.staged().profile().services.len(), 2);
    app.desk.navigate(Page::Overview);
    assert_eq!(app.staged().profile().services[0].name, "修改");
    app.click(753., 590.);
    assert!(app.desk.confirm.is_some());
    app.key(cpui::Key::Escape);
    assert!(app.desk.confirm.is_none());
    assert_eq!(app.staged().profile().services.len(), 2);
    app.desk.request(Action::Discard);
    assert!(!app.desk.draft.dirty);
    assert_eq!(app.desk.data().profile().services, before);
    assert!(app.jobs.try_recv().is_err());
}

#[test]
fn guarded_switch_waits_for_save_and_uses_committed_revision() {
    let mut app = EditorTest::new();
    app.desk.view.data.profiles.profiles.push(ServiceProfile {
        id: "prod".into(),
        name: "生产".into(),
        services: vec![],
        enabled: true,
    });
    app.rename(0, "待保存");
    app.desk.request(Action::Switch("prod".into()));
    app.capture("pending");
    assert!(app.desk.pending.is_some());
    assert!(app.jobs.try_recv().is_err());
    app.desk.continue_draft(true);
    let mut next = app.saved();
    assert_ne!(next.settings.current_profile_id, "prod");
    app.event(Event::Done(Err("版本冲突".into())));
    assert!(app.desk.pending.is_some() && app.desk.draft.dirty);
    assert!(app.jobs.try_recv().is_err());
    app.desk.continue_draft(true);
    assert_eq!(app.saved().profile().services, next.profile().services);
    next.revision = "new".into();
    app.event(Event::Committed(Box::new(next)));
    assert!(app.jobs.try_recv().is_err());
    app.event(Event::Done(Ok("已保存".into())));
    let switched = app.saved();
    assert_eq!(switched.revision, "new");
    assert_eq!(switched.settings.current_profile_id, "prod");
    assert_eq!(switched.profiles.profiles[0].services[0].name, "待保存");
    assert!(!app.desk.draft.dirty && app.desk.pending.is_none());
}

#[test]
fn protect_drafts_on_reload_start_tunnel_settings_and_quit() {
    let mut app = EditorTest::new();
    app.rename(0, "待保存");
    for job in [
        Job::Load(false),
        Job::Start(None),
        Job::Start(Some(StartMode::Partial)),
        Job::Preflight,
        Job::Quit,
        Job::Backup,
        Job::Login(true),
        Job::Export("example.json".into()),
    ] {
        app.desk.submit(job);
        assert!(app.desk.pending.is_some());
        app.key(cpui::Key::Escape);
        assert!(app.desk.pending.is_none());
        assert_eq!(app.staged().profile().services[0].name, "待保存");
    }
    app.desk.open(Editor::settings(BehaviorSettings::default()));
    assert!(app.desk.pending.is_some() && app.desk.editor.is_none());
    app.key(cpui::Key::Escape);
    app.desk.open(Editor::tunnel(TunnelConfig::default()));
    assert!(app.desk.pending.is_some() && app.desk.editor.is_none());
    app.key(cpui::Key::Escape);
    app.desk.view.data.settings.behavior.close_action = CloseAction::Exit;
    assert!(!app.desk.close_requested(Window::MAIN));
    assert!(matches!(app.desk.pending, Some(Action::Run(Job::Quit))));
    app.key(cpui::Key::Escape);
    app.event(Event::AskQuit);
    assert!(matches!(app.desk.pending, Some(Action::Run(Job::Quit))));
    app.key(cpui::Key::Escape);
    app.desk.submit(Job::Start(None));
    app.desk.continue_draft(false);
    assert!(matches!(app.jobs.try_recv(), Ok(Job::Start(None))));
    assert_eq!(app.desk.data().profile().services[0].name, "订单数据库");
    assert!(!app.desk.draft.dirty);
}

#[test]
fn close_during_a_second_edit_preserves_form_and_staged_rows() {
    let mut app = EditorTest::new();
    app.rename(0, "更名");
    let second = app.desk.data().profile().services[1].clone();
    app.desk.open(Editor::service(second));
    app.frame();
    app.type_text("二号");
    assert!(!app.desk.close_requested(Window::MAIN));
    app.frame();
    assert!(app.desk.exit);
    app.key(cpui::Key::Escape);
    assert!(!app.desk.exit);
    assert!(app.desk.editor.as_ref().unwrap().dirty(app.desk.data()));
    app.shortcut('s');
    let rows = &app.staged().profile().services;
    assert_eq!(rows[0].name, "更名");
    assert_eq!(rows[1].name, "缓存服务二号");
    app.desk.request(Action::Profiles);
    assert!(app.desk.editor.is_none());
    app.desk.continue_draft(true);
    let mut saved = app.saved();
    saved.revision = "two".into();
    app.event(Event::Ready(Box::new(Snapshot {
        data: saved,
        ..Default::default()
    })));
    app.event(Event::Done(Ok("成功".into())));
    let Some(Editor::Profiles(data, _)) = &app.desk.editor else {
        panic!()
    };
    assert_eq!(data.revision, "two");
    assert_eq!(data.profile().services[0].name, "更名");
}

#[test]
fn cancelled_batch_keeps_earlier_draft_and_running_list_disallows_mutation() {
    let mut app = EditorTest::new();
    app.rename(0, "已应用");
    app.click(610., 110.);
    app.click(240., 261.);
    app.click(775., 152.);
    assert!(app.desk.batch.open());
    app.key(cpui::Key::Escape);
    assert!(!app.desk.batch.open() && app.desk.batch.active());
    app.key(cpui::Key::Escape);
    assert!(!app.desk.batch.active());
    assert_eq!(app.staged().profile().services[0].name, "已应用");
    app.desk.request(Action::Discard);
    let original = app.desk.view.data.profile().services.clone();
    app.desk.view.status.running = true;
    app.click(240., 226.);
    app.shortcut('n');
    assert!(!app.desk.batch.active());
    assert!(app.desk.editor.is_none() && !app.desk.draft.dirty);
    assert_eq!(app.desk.data().profile().services, original);
    assert!(app.jobs.try_recv().is_err());
}
