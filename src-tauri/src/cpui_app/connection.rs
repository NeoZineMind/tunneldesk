use super::{
    backend::Secret, pages::panel, workspace::port, AuthMethod, Desk, Icon, Job, TunnelConfig, Ui,
    Workspace,
};
use crate::validation;
use anyhow::{bail, Result};

#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug)]
enum Field {
    Name,
    Username,
    Host,
    Port,
    Identity,
    Interval,
    Count,
}

pub(super) struct Connection {
    tunnel: TunnelConfig,
    port: String,
    interval: String,
    count: String,
    password: String,
    passphrase: String,
    advanced: bool,
    checked: bool,
    focus: Option<Field>,
}

impl Connection {
    pub fn new(tunnel: TunnelConfig) -> Self {
        let ssh = &tunnel.ssh;
        Self {
            port: ssh.port.to_string(),
            interval: ssh.server_alive_interval.to_string(),
            count: ssh.server_alive_count_max.to_string(),
            tunnel,
            password: String::new(),
            passphrase: String::new(),
            advanced: false,
            checked: false,
            focus: Some(Field::Name),
        }
    }

    pub fn id(&self) -> &str {
        &self.tunnel.id
    }

    pub fn enabled(&self) -> bool {
        self.tunnel.enabled
    }

    fn saved<'a>(&self, data: &'a Workspace) -> Option<&'a TunnelConfig> {
        data.settings.tunnels.iter().find(|t| t.id == self.id())
    }

    pub fn is_new(&self, data: &Workspace) -> bool {
        self.saved(data).is_none()
    }

    fn secret(&self) -> Option<&str> {
        let value = match self.tunnel.ssh.auth_method {
            AuthMethod::Password => &self.password,
            AuthMethod::PrivateKey => &self.passphrase,
            AuthMethod::Agent => return None,
        };
        (!value.is_empty()).then_some(value.as_str())
    }

    pub fn dirty(&self, data: &Workspace) -> bool {
        let blank;
        let original = match self.saved(data) {
            Some(t) => t,
            None => {
                blank = TunnelConfig {
                    name: String::new(),
                    ..Default::default()
                };
                &blank
            }
        };
        let ssh = &self.tunnel.ssh;
        let old = &original.ssh;
        self.tunnel.name != original.name
            || self.tunnel.enabled != original.enabled
            || ssh.host != old.host
            || ssh.username != old.username
            || ssh.auth_method != old.auth_method
            || ssh.identity_file != old.identity_file
            || port(&self.port).ok() != Some(old.port)
            || self.interval() != Some(old.server_alive_interval)
            || self.count() != Some(old.server_alive_count_max)
            || !self.password.is_empty()
            || !self.passphrase.is_empty()
    }

    fn interval(&self) -> Option<u64> {
        match self.interval.trim() {
            "" => Some(self.tunnel.ssh.server_alive_interval),
            s => s.parse().ok().filter(|n| *n >= 5),
        }
    }

    fn count(&self) -> Option<u8> {
        match self.count.trim() {
            "" => Some(self.tunnel.ssh.server_alive_count_max),
            s => s.parse().ok().filter(|n| *n > 0),
        }
    }

    fn problem(&self, field: Field) -> Option<&'static str> {
        let ssh = &self.tunnel.ssh;
        let host = ssh.host.trim();
        match field {
            Field::Name if self.tunnel.name.trim().is_empty() => Some("请填写隧道名称"),
            Field::Username if ssh.username.trim().is_empty() => Some("请填写 SSH 用户名"),
            Field::Host if host.is_empty() => Some("请填写主机地址"),
            Field::Host
                if host.contains(char::is_whitespace) || host.contains(char::is_control) =>
            {
                Some("主机地址不能包含空白或控制字符")
            }
            Field::Port if port(&self.port).is_err() => Some("SSH 端口应为 1 到 65535 的整数"),
            Field::Identity
                if ssh.auth_method == AuthMethod::PrivateKey
                    && ssh.identity_file.trim().is_empty() =>
            {
                Some("请选择 SSH 私钥文件")
            }
            Field::Interval if self.interval().is_none() => Some("心跳间隔应为至少 5 秒的整数"),
            Field::Count if self.count().is_none() => Some("最大未响应次数应为 1 到 255 的整数"),
            _ => None,
        }
    }

    pub fn invalid_field(&self) -> bool {
        self.checked && self.focus.is_some()
    }

    pub fn build(&mut self, data: &Workspace) -> Result<Job> {
        self.checked = true;
        self.focus = None;
        for field in [
            Field::Name,
            Field::Username,
            Field::Host,
            Field::Port,
            Field::Identity,
            Field::Interval,
            Field::Count,
        ] {
            if let Some(message) = self.problem(field) {
                self.focus = Some(field);
                if matches!(field, Field::Interval | Field::Count) {
                    self.advanced = true;
                }
                bail!(message);
            }
        }

        let mut t = self.tunnel.clone();
        t.name = t.name.trim().to_owned();
        let ssh = &mut t.ssh;
        ssh.host = ssh.host.trim().to_owned();
        ssh.username = ssh.username.trim().to_owned();
        ssh.identity_file = ssh.identity_file.trim().to_owned();
        ssh.port = port(&self.port)?;
        ssh.server_alive_interval = self.interval().expect("validated interval");
        ssh.server_alive_count_max = self.count().expect("validated count");
        validation::validate_tunnel_for_connection(&t)?;

        let mut next = data.clone();
        if let Some(previous) = next.settings.tunnels.iter_mut().find(|r| r.id == t.id) {
            *previous = t;
        } else {
            next.settings.current_tunnel_id = t.id.clone();
            next.settings.tunnels.push(t);
        }
        next.validate(data)?;
        let secret = self.secret().map(|value| Secret {
            id: self.id().to_owned(),
            passphrase: self.tunnel.ssh.auth_method == AuthMethod::PrivateKey,
            value: value.to_owned(),
        });
        Ok(Job::Save(Box::new(next), secret))
    }

    fn input(&mut self, ui: &mut Ui<'_>, field: Field) {
        let problem = if self.checked {
            self.problem(field)
        } else {
            None
        };
        let ssh = &mut self.tunnel.ssh;
        let (label, hint, value) = match field {
            Field::Name => ("隧道名称", "如 开发跳板机", &mut self.tunnel.name),
            Field::Username => ("用户名", "SSH 用户", &mut ssh.username),
            Field::Host => ("主机地址", "主机名或 IP 地址", &mut ssh.host),
            Field::Port => ("SSH 端口", "22", &mut self.port),
            Field::Identity => ("私钥文件", "选择文件或输入绝对路径", &mut ssh.identity_file),
            Field::Interval => (
                "心跳间隔（秒）",
                "留空保持原值，最少 5 秒",
                &mut self.interval,
            ),
            Field::Count => (
                "最大未响应次数",
                "留空保持原值，范围 1 到 255",
                &mut self.count,
            ),
        };
        ui.key(field, |ui| {
            ui.field(label)
                .when(!matches!(field, Field::Interval | Field::Count), |f| {
                    f.required()
                })
                .when_some(problem, |f, message| f.error(message))
                .children(|ui| {
                    ui.row().gap(10).w_fill().children(|ui| {
                        let response = ui.text_input(value).placeholder(hint).w_fill().response();
                        if self.focus == Some(field) {
                            ui.focus(&response);
                            self.focus = None;
                        }
                        if field == Field::Identity {
                            let key = ("identity", &self.tunnel.id);
                            if ui.button("选择文件").icon(Icon::Folder).outline().clicked() {
                                ui.show_file_dialog(key, cpui::FileDialog::open_file());
                            }
                            if let Some(path) = ui.file_dialog_result(key).and_then(|p| p.first()) {
                                *value = path.to_string_lossy().into_owned();
                            }
                        }
                    });
                });
        });
    }

    fn authentication(&mut self, desk: &Desk, ui: &mut Ui<'_>) {
        let ssh = &mut self.tunnel.ssh;
        ui.field("认证方式").children(|ui| {
            ui.select(
                &mut ssh.auth_method,
                &[
                    (AuthMethod::Password, "密码"),
                    (AuthMethod::PrivateKey, "私钥文件"),
                    (AuthMethod::Agent, "SSH Agent"),
                ],
            )
            .w_fill();
        });
        if ssh.auth_method == AuthMethod::Agent {
            ui.field("SSH Agent").children(|ui| {
                ui.text("使用系统代理中已加载的密钥。")
                    .text_sm()
                    .muted()
                    .w_fill();
            });
            return;
        }
        let key = ssh.auth_method == AuthMethod::PrivateKey;
        let saved = desk
            .view
            .credentials
            .iter()
            .find(|c| c.0 == self.tunnel.id)
            .is_some_and(|c| if key { c.2 } else { c.1 });
        let (label, value) = if key {
            ("私钥口令", &mut self.passphrase)
        } else {
            ("登录密码", &mut self.password)
        };
        let status = match (saved, value.is_empty()) {
            (true, true) => "已保存",
            (true, false) => "保存后替换原凭据",
            (false, true) => "未保存",
            (false, false) => "待保存",
        };
        let hint = if saved {
            "留空保留原凭据"
        } else if key {
            "未加密的私钥可留空"
        } else {
            "连接前需填写 SSH 登录密码"
        };
        ui.key((&self.tunnel.id, key), |ui| {
            ui.field(format_args!("{label} · {status}")).children(|ui| {
                ui.text_input(value)
                    .password()
                    .revealable()
                    .placeholder(hint)
                    .icon(Icon::Lock)
                    .w_fill();
            });
        });
    }

    pub fn render(&mut self, desk: &Desk, ui: &mut Ui<'_>) {
        panel(ui, |ui| {
            ui.row()
                .w_fill()
                .items_center()
                .justify_between()
                .children(|ui| {
                    ui.heading("连接信息");
                    ui.checkbox(&mut self.tunnel.enabled, "启用此隧道");
                });
            ui.row().gap(18).w_fill().items_start().children(|ui| {
                self.input(ui, Field::Name);
                self.input(ui, Field::Username);
            });
            ui.row().gap(18).w_fill().items_start().children(|ui| {
                self.input(ui, Field::Host);
                self.input(ui, Field::Port);
            });
            ui.row().gap(18).w_fill().items_start().children(|ui| {
                self.authentication(desk, ui);
            });
            if self.tunnel.ssh.auth_method == AuthMethod::PrivateKey {
                self.input(ui, Field::Identity);
            }
            ui.text("凭据仅保存在系统凭据库中。首次连接时请核对主机指纹。")
                .muted()
                .text_sm()
                .w_fill();
            ui.separator();
            let mut advanced = self.advanced;
            ui.collapsible("高级设置 · SSH 心跳")
                .open(&mut advanced)
                .children(|ui| {
                    ui.row().gap(18).w_fill().items_start().children(|ui| {
                        self.input(ui, Field::Interval);
                        self.input(ui, Field::Count);
                    });
                });
            self.advanced = advanced;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace() -> Workspace {
        let mut data = Workspace::default();
        let ssh = &mut data.settings.tunnels[0].ssh;
        ssh.host = "gateway.example".into();
        ssh.username = "demo".into();
        data
    }

    #[test]
    fn typing_after_validation_edits_the_first_invalid_field() {
        struct Form(Desk, Connection);
        impl cpui::App for Form {
            fn ui(&mut self, ui: &mut Ui<'_>) {
                self.1.render(&self.0, ui);
            }
        }

        let (mut desk, _jobs) = Desk::new();
        desk.view.data = workspace();
        let mut draft = Connection::new(desk.view.data.settings.tunnels[0].clone());
        draft.tunnel.ssh.host.clear();
        draft.port.clear();
        let mut form = Form(desk, draft);
        let mut ctx = cpui::Context::new(cpui::Theme::light());
        let mut target = cpui::Offscreen::new(740., 500., 1.).unwrap();
        ctx.frame(&mut target, &mut form);
        for text in ["gateway.example", "2222"] {
            assert!(form.1.build(&form.0.view.data).is_err());
            ctx.frame(&mut target, &mut form);
            ctx.input.text = text.into();
            ctx.frame(&mut target, &mut form);
        }
        assert_eq!(form.1.tunnel.ssh.host, "gateway.example");
        assert_eq!(form.1.port, "2222");
        assert!(form.1.build(&form.0.view.data).is_ok());
    }

    #[test]
    fn editing_a_second_tunnel_preserves_the_default() {
        let mut data = workspace();
        let mut second = data.settings.tunnels[0].clone();
        second.id = "second".into();
        data.settings.tunnels.push(second.clone());
        let mut form = Connection::new(second);
        assert!(!form.is_new(&data));
        assert!(!form.dirty(&data));
        form.tunnel.name = " 备用入口 ".into();
        assert!(form.dirty(&data));
        let Job::Save(next, None) = form.build(&data).unwrap() else {
            panic!()
        };
        assert_eq!(
            next.settings.current_tunnel_id,
            data.settings.current_tunnel_id
        );
        assert_eq!(next.settings.tunnels[1].name, "备用入口");
    }

    #[test]
    fn only_the_active_authentication_method_submits_a_secret() {
        let data = workspace();
        let mut form = Connection::new(data.settings.tunnels[0].clone());
        form.password = " test password ".into();
        assert!(form.dirty(&data));
        form.tunnel.ssh.auth_method = AuthMethod::PrivateKey;
        assert!(form.build(&data).is_err());
        assert_eq!(form.focus, Some(Field::Identity));
        form.tunnel.ssh.identity_file = "id_ed25519".into();
        assert!(matches!(form.build(&data), Ok(Job::Save(_, None))));
        form.passphrase = "test passphrase".into();
        let Job::Save(_, Some(key)) = form.build(&data).unwrap() else {
            panic!()
        };
        assert!(key.passphrase);
        assert_eq!(key.value, "test passphrase");

        form.tunnel.ssh.auth_method = AuthMethod::Agent;
        assert!(matches!(form.build(&data), Ok(Job::Save(_, None))));
        form.tunnel.ssh.auth_method = AuthMethod::Password;
        let Job::Save(_, Some(password)) = form.build(&data).unwrap() else {
            panic!()
        };
        assert!(!password.passphrase);
        assert_eq!(password.value, " test password ");
    }

    #[test]
    fn validate_in_display_order_and_expand_invalid_heartbeat_fields() {
        let data = workspace();
        let mut form = Connection::new(TunnelConfig {
            id: "new".into(),
            name: String::new(),
            ..Default::default()
        });
        assert!(form.is_new(&data));
        assert!(!form.dirty(&data));
        form.port = "0".into();
        form.interval = "4".into();
        form.count = "256".into();
        assert!(form.dirty(&data));
        assert!(form.build(&data).is_err());
        assert_eq!(form.focus, Some(Field::Name));
        form.tunnel.name = "Test".into();
        form.tunnel.ssh.username = "demo".into();
        form.tunnel.ssh.host = "invalid host".into();
        assert!(form.build(&data).is_err());
        assert_eq!(form.focus, Some(Field::Host));
        form.tunnel.ssh.host = "host.example".into();
        assert!(form.build(&data).is_err());
        assert_eq!(form.focus, Some(Field::Port));
        form.port = "22".into();
        assert!(form.build(&data).is_err());
        assert_eq!(form.focus, Some(Field::Interval));
        assert!(form.advanced);
        form.interval.clear();
        assert!(form.build(&data).is_err());
        assert_eq!(form.focus, Some(Field::Count));
        form.count.clear();
        let Job::Save(next, None) = form.build(&data).unwrap() else {
            panic!()
        };
        assert_eq!(next.settings.current_tunnel_id, "new");
        assert_eq!(next.settings.tunnels[1].ssh.server_alive_interval, 30);
        assert_eq!(next.settings.tunnels[1].ssh.server_alive_count_max, 3);
    }
}
