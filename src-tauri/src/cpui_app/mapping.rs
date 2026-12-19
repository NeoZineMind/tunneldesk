use super::{
    pages::panel,
    workspace::{id, port, split_domain},
    *,
};
use crate::{hosts_core, listener_diagnostics as ports};
use anyhow::{bail, Result};
use std::time::{Duration, Instant};

#[derive(PartialEq, Eq, Clone)]
struct Endpoint {
    ip: String,
    remote: u16,
    local: Option<u16>,
}

impl Endpoint {
    fn listener(&self) -> u16 {
        self.local.unwrap_or(self.remote)
    }

    fn excluded(&self, data: &Workspace, except: &str) -> Vec<u16> {
        data.profile()
            .services
            .iter()
            .filter(|r| r.id != except && r.local_ip == self.ip)
            .map(ServiceConfig::listener_port)
            .chain(std::iter::once(self.listener()))
            .collect()
    }
}

pub(super) struct ListenerRequest {
    token: String,
    endpoint: Endpoint,
    excluded: Option<Vec<u16>>,
}

pub(super) struct ListenerResult {
    token: String,
    result: Result<Option<u16>, String>,
}

impl ListenerRequest {
    pub async fn run(self) -> ListenerResult {
        let endpoint = self.endpoint;
        let result = if let Some(excluded) = self.excluded {
            ports::suggest_local_port(endpoint.ip, endpoint.remote, excluded)
                .await
                .map(Some)
        } else {
            let listener = endpoint.listener();
            ports::check_local_listener(endpoint.ip, listener)
                .await
                .and_then(|check| {
                    if check.available {
                        return Ok(None);
                    }
                    let mut message = check.message;
                    for owner in check.owners.iter().take(2) {
                        message.push_str(&format!(
                            "  {} (PID {})",
                            owner.process_name.as_deref().unwrap_or("进程"),
                            owner.pid
                        ));
                    }
                    Err(message)
                })
        };
        ListenerResult {
            token: self.token,
            result,
        }
    }
}

#[derive(PartialEq, Eq, Clone, Copy, Debug)]
enum Field {
    Name,
    Domain,
    Remote,
    Local,
    Ip,
    Group,
    Tunnel,
}

#[derive(Default)]
struct Feedback {
    endpoint: Option<Endpoint>,
    due: Option<Instant>,
    pending: Option<String>,
    warning: Option<String>,
    available: bool,
    suggesting: bool,
    initial_copy: bool,
}

pub(super) struct Mapping {
    row: ServiceConfig,
    original: ServiceConfig,
    remote: String,
    local: String,
    duplicate: bool,
    expanded: bool,
    checked: bool,
    focus: Option<Field>,
    feedback: Feedback,
}

fn remote_text(row: &ServiceConfig) -> String {
    if row.port == 0 {
        String::new()
    } else {
        row.port.to_string()
    }
}

fn local_text(row: &ServiceConfig) -> String {
    row.local_port.map(|p| p.to_string()).unwrap_or_default()
}

impl Mapping {
    pub fn new(row: ServiceConfig, duplicate: bool) -> Self {
        Self {
            remote: remote_text(&row),
            local: local_text(&row),
            original: row.clone(),
            row,
            duplicate,
            expanded: false,
            checked: false,
            focus: Some(Field::Name),
            feedback: Feedback::default(),
        }
    }

    pub fn title(&self, data: &Workspace) -> &'static str {
        if self.duplicate {
            "复制服务"
        } else if data.profile().services.iter().any(|r| r.id == self.row.id) {
            "编辑服务"
        } else {
            "新增服务"
        }
    }

    pub fn dirty(&self) -> bool {
        let a = &self.row;
        let b = &self.original;
        a.name != b.name
            || a.group != b.group
            || a.remark != b.remark
            || a.domain != b.domain
            || a.local_ip != b.local_ip
            || a.enabled != b.enabled
            || a.tunnel_id != b.tunnel_id
            || self.remote != remote_text(b)
            || self.local != local_text(b)
    }

    fn ip(&self, data: &Workspace) -> Result<String> {
        let ip = self.row.local_ip.trim();
        if ip.is_empty() {
            data.assign_ip(&self.row.domain, &self.row.id)
        } else if hosts_core::validate_loopback_ipv4(ip).is_ok() {
            Ok(ip.to_owned())
        } else {
            bail!("请使用 127.x.x.x 回环地址，或留空自动分配")
        }
    }

    fn peer<'a>(&self, data: &'a Workspace) -> Option<&'a ServiceConfig> {
        data.profile()
            .services
            .iter()
            .find(|r| r.id != self.row.id && r.domain.eq_ignore_ascii_case(self.row.domain.trim()))
    }

    fn conflict<'a>(&self, data: &'a Workspace, endpoint: &Endpoint) -> Option<&'a ServiceConfig> {
        data.profile().services.iter().find(|r| {
            r.id != self.row.id
                && r.local_ip == endpoint.ip
                && r.listener_port() == endpoint.listener()
        })
    }

    fn endpoint(&self, data: &Workspace) -> Option<Endpoint> {
        Some(Endpoint {
            ip: self.ip(data).ok()?,
            remote: port(&self.remote).ok()?,
            local: if self.local.trim().is_empty() {
                None
            } else {
                Some(port(&self.local).ok()?)
            },
        })
    }

    fn problem(&self, f: Field, data: &Workspace) -> Option<String> {
        let row = &self.row;
        let domain = row.domain.trim();
        let message = match f {
            Field::Name if row.name.trim().is_empty() => "请填写服务名称",
            Field::Domain if domain.is_empty() => "请填写远端域名",
            Field::Domain if hosts_core::validate_domain(domain).is_err() => {
                "请填写域名或域名:端口，不带协议和路径"
            }
            Field::Remote if port(&self.remote).is_err() => "远端端口应为 1 到 65535 的整数",
            Field::Local if !self.local.trim().is_empty() && port(&self.local).is_err() => {
                "本地端口应为 1 到 65535 的整数"
            }
            Field::Local => {
                let ep = self.endpoint(data)?;
                let peer = self.conflict(data, &ep)?;
                return Some(format!("与「{}」的监听地址重复", peer.name));
            }
            Field::Ip => {
                let ip = match self.ip(data) {
                    Err(e) => return Some(e.to_string()),
                    Ok(ip) => ip,
                };
                if let Some(peer) = self.peer(data).filter(|p| p.local_ip != ip) {
                    // Legacy mismatches can still be edited without changing hosts.
                    if self.changed_hosts(data) {
                        return Some(format!("同域名需沿用「{}」的 {}", peer.name, peer.local_ip));
                    }
                }
                return None;
            }
            Field::Group if row.group.trim().chars().count() > 80 => "分组最多 80 个字符",
            Field::Tunnel if !data.settings.tunnels.iter().any(|t| t.id == row.tunnel_id) => {
                "请选择 SSH 隧道"
            }
            _ => return None,
        };
        Some(message.into())
    }

    fn changed_hosts(&self, data: &Workspace) -> bool {
        !data.profile().services.iter().any(|r| {
            r.id == self.row.id
                && r.domain == self.row.domain.trim().to_ascii_lowercase()
                && r.local_ip == self.row.local_ip.trim()
        })
    }

    pub fn suggesting(&self) -> bool {
        self.feedback.suggesting
    }

    pub fn invalid_field(&self) -> bool {
        self.checked && self.focus.is_some()
    }

    pub fn candidate(&mut self, data: &Workspace) -> Result<ServiceConfig> {
        split_domain(&mut self.row.domain, &mut self.remote);
        self.checked = true;
        self.focus = None;
        for f in [
            Field::Name,
            Field::Domain,
            Field::Remote,
            Field::Ip,
            Field::Local,
            Field::Tunnel,
            Field::Group,
        ] {
            if let Some(problem) = self.problem(f, data) {
                self.focus = Some(f);
                self.expanded |= f == Field::Ip;
                bail!(problem);
            }
        }
        let mut row = self.row.clone();
        row.domain = row.domain.trim().to_ascii_lowercase();
        row.name = row.name.trim().into();
        row.group = row.group.trim().into();
        let ep = self.endpoint(data).expect("validated endpoint");
        row.local_ip = ep.ip;
        row.port = ep.remote;
        row.local_port = ep.local;
        Ok(row)
    }

    pub fn receive(&mut self, response: ListenerResult) {
        let feedback = &mut self.feedback;
        if feedback.pending.as_deref() != Some(&response.token) {
            return;
        }
        feedback.pending = None;
        feedback.suggesting = false;
        match response.result {
            Ok(Some(port)) => {
                self.local = port.to_string();
                if feedback.initial_copy {
                    self.original.local_port = Some(port);
                }
                if let Some(ep) = &mut feedback.endpoint {
                    ep.local = Some(port);
                }
                feedback.available = true;
            }
            Ok(None) => feedback.available = true,
            Err(message) => feedback.warning = Some(message),
        }
        feedback.initial_copy = false;
    }

    // Each request belongs to a single revision of a single form, including
    // when the user edits A -> B -> A while a port suggestion is in flight.
    fn probe(&mut self, desk: &Desk, ui: &mut Ui<'_>, suggest: bool, recheck: bool) {
        let data = desk.data();
        let endpoint = self.endpoint(data);
        let initial = self.duplicate && self.feedback.endpoint.is_none() && !self.dirty();
        if self.feedback.endpoint != endpoint {
            self.feedback = Feedback {
                endpoint: endpoint.clone(),
                due: Some(Instant::now() + Duration::from_millis(400)),
                ..Default::default()
            };
        }
        let Some(ep) = endpoint else {
            return;
        };
        let suggest = suggest || initial;
        if !suggest && !recheck {
            if self.conflict(data, &ep).is_some() || desk.sink.wake.get().is_none() {
                return;
            }
            let Some(due) = self.feedback.due else {
                return;
            };
            let wait = due.saturating_duration_since(Instant::now());
            if !wait.is_zero() {
                ui.request_repaint_after(wait);
                return;
            }
        }
        let token = id("listener");
        let request = ListenerRequest {
            token: token.clone(),
            excluded: suggest.then(|| ep.excluded(data, &self.row.id)),
            endpoint: ep.clone(),
        };
        self.feedback = Feedback {
            endpoint: Some(ep),
            pending: Some(token),
            suggesting: suggest,
            initial_copy: initial,
            ..Default::default()
        };
        if desk.tx.send(Job::Listener(request)).is_err() {
            self.feedback = Feedback {
                warning: Some("端口检测服务不可用".into()),
                ..Default::default()
            };
        }
    }

    fn input(&mut self, ui: &mut Ui<'_>, data: &Workspace, f: Field) {
        let error = self.problem(f, data).filter(|_| {
            self.checked
                || match f {
                    Field::Ip => true,
                    Field::Local => {
                        !self.feedback.suggesting
                            && (self.endpoint(data).is_some() || !self.local.is_empty())
                    }
                    Field::Remote => !self.remote.is_empty(),
                    Field::Group => true,
                    _ => false,
                }
        });
        let (label, value, hint) = match f {
            Field::Name => ("服务名称", &mut self.row.name, "例如 订单数据库"),
            Field::Domain => (
                "远端域名",
                &mut self.row.domain,
                "db.internal 或 db.internal:3306",
            ),
            Field::Remote => ("远端端口", &mut self.remote, "例如 3306"),
            Field::Local => ("本地端口", &mut self.local, "留空跟随远端端口"),
            Field::Ip => (
                "本地 IPv4",
                &mut self.row.local_ip,
                "留空自动分配，同域名共用地址",
            ),
            Field::Group => ("分组", &mut self.row.group, "输入或选择已有分组"),
            Field::Tunnel => unreachable!(),
        };
        let required = matches!(f, Field::Name | Field::Domain | Field::Remote);
        let response = ui
            .field(label)
            .when(required, |l| l.required())
            .when_some(error, |l, e| l.error(e))
            .children(|ui| {
                ui.row().w_fill().items_center().gap(6).children(|ui| {
                    let response = ui.text_input(value).placeholder(hint).w_fill().response();
                    if f == Field::Group {
                        let groups = data
                            .profile()
                            .services
                            .iter()
                            .map(|r| r.group.trim())
                            .filter(|g| !g.is_empty())
                            .collect::<std::collections::BTreeSet<_>>();
                        if !groups.is_empty() {
                            let pick = ui.button("已有分组").small().outline().response();
                            ui.dropdown_menu(&pick).children(|ui| {
                                for name in groups {
                                    if ui.menu_item(name).clicked() {
                                        *value = name.to_owned();
                                    }
                                }
                            });
                        }
                    } else if f == Field::Ip && ui.button("自动分配").small().outline().clicked()
                    {
                        value.clear();
                    }
                    response
                })
            });
        if self.focus == Some(f) {
            ui.focus(&response);
            self.focus = None;
        }
        if f == Field::Domain
            && (response.pasted() || response.lost_focus() || response.submitted())
        {
            split_domain(&mut self.row.domain, &mut self.remote);
        }
    }

    pub fn render(&mut self, desk: &Desk, ui: &mut Ui<'_>) {
        let data = desk.data();
        let compact = ui.window_size().1 < 680.;
        let t = ui.theme();
        panel(ui, |ui| {
            ui.row().w_fill().gap(16).items_start().children(|ui| {
                self.input(ui, data, Field::Name);
                self.input(ui, data, Field::Domain);
            });
            let mut suggest = false;
            ui.row().w_fill().gap(16).items_start().children(|ui| {
                self.input(ui, data, Field::Remote);
                ui.column().w_fill().children(|ui| {
                    ui.row().w_fill().gap(6).items_start().children(|ui| {
                        self.input(ui, data, Field::Local);
                        ui.column().pt(24).children(|ui| {
                            suggest = ui
                                .button("换个端口")
                                .outline()
                                .tooltip("建议一个当前可用、与已有配置不重复的本地端口")
                                .disabled(
                                    port(&self.remote).is_err()
                                        || self.ip(data).is_err()
                                        || self.feedback.suggesting,
                                )
                                .clicked();
                        });
                    });
                });
            });
            ui.row().w_fill().gap(16).items_start().children(|ui| {
                let tunnels = data
                    .settings
                    .tunnels
                    .iter()
                    .map(|t| {
                        let label = if t.enabled {
                            t.name.clone()
                        } else {
                            format!("{}（已停用）", t.name)
                        };
                        (t.id.clone(), label)
                    })
                    .collect::<Vec<_>>();
                let response = ui
                    .field("SSH 隧道")
                    .required()
                    .when_some(self.problem(Field::Tunnel, data), |l, e| l.error(e))
                    .children(|ui| {
                        ui.select(&mut self.row.tunnel_id, &tunnels)
                            .w_fill()
                            .response()
                    });
                if self.focus == Some(Field::Tunnel) {
                    ui.focus(&response);
                    self.focus = None;
                }
                self.input(ui, data, Field::Group);
            });
            ui.row().w_fill().items_center().gap(10).children(|ui| {
                ui.checkbox(&mut self.row.enabled, "启用此服务");
                ui.spacer();
                let ip = self.ip(data).unwrap_or_else(|_| "无效 IP".into());
                let label = if self.expanded {
                    "收起本地 IP".into()
                } else {
                    format!("本地 IP   {ip}   ·   修改")
                };
                if ui.button(label).small().ghost().clicked() {
                    self.expanded = !self.expanded;
                }
            });
            if self.expanded {
                ui.key("local-ip", |ui| self.input(ui, data, Field::Ip));
            }
            if let Some(peer) = self
                .peer(data)
                .filter(|_| self.problem(Field::Ip, data).is_some())
            {
                ui.row().w_fill().gap(8).items_center().children(|ui| {
                    ui.text(format!("同域名服务「{}」使用 {}", peer.name, peer.local_ip))
                        .w_fill()
                        .truncate()
                        .text_color(t.danger);
                    if ui.button("沿用此 IP").outline().small().clicked() {
                        self.row.local_ip.clear();
                    }
                });
            }
            ui.field("备注").children(|ui| {
                ui.textarea(&mut self.row.remark)
                    .multiline(if compact { 2 } else { 3 })
                    .w_fill()
                    .placeholder("可选，支持多行");
            });
            if suggest && port(&self.local).is_err() {
                self.local.clear();
            }
            let mut recheck = false;
            let endpoint = self.endpoint(data);
            ui.column()
                .w_fill()
                .rounded(8)
                .px(14)
                .py(10)
                .gap(5)
                .bg(t.muted)
                .children(|ui| {
                    ui.row().w_fill().gap(10).items_center().children(|ui| {
                        ui.text("连接地址").text_sm().muted();
                        let domain = self.row.domain.trim();
                        if let Some(ep) = endpoint
                            .as_ref()
                            .filter(|_| hosts_core::validate_domain(domain).is_ok())
                        {
                            let address = format!("{domain}:{}", ep.listener());
                            ui.text(&address)
                                .w_fill()
                                .truncate()
                                .font_medium()
                                .selectable();
                            if ui.button("复制").ghost().small().clicked() {
                                ui.copy_text(address);
                                ui.toast("已复制连接地址").success();
                            }
                        } else {
                            ui.text("填写域名和端口后显示").w_fill().muted();
                        }
                        recheck = ui
                            .button("检查监听")
                            .small()
                            .outline()
                            .disabled(endpoint.is_none() || self.feedback.pending.is_some())
                            .clicked();
                    });
                    self.probe(desk, ui, suggest, recheck);
                    if let Some(ep) = endpoint {
                        let addr = format!("{}:{}", ep.ip, ep.listener());
                        let status = if self.feedback.suggesting {
                            "正在查找可用端口…"
                        } else if self.conflict(data, &ep).is_some() {
                            "监听地址重复"
                        } else if self.feedback.available {
                            "当前可用"
                        } else if self.feedback.pending.is_some() {
                            "检测中…"
                        } else {
                            ""
                        };
                        ui.text(format!(
                            "{addr}   →   {}:{}    {status}",
                            self.row.domain.trim(),
                            ep.remote
                        ))
                        .w_fill()
                        .text_sm()
                        .muted()
                        .truncate();
                    }
                    if let Some(warning) = &self.feedback.warning {
                        ui.text(format!("{warning}。可继续保存，启动时会重新检查。"))
                            .w_fill()
                            .text_color(t.danger)
                            .text_sm()
                            .selectable();
                    }
                });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inherited_ip_and_explicit_listener_conflicts_are_repairable() {
        let mut data = Workspace::default();
        let mut service = data.new_service();
        service.name = "已配置".into();
        service.domain = "db.internal".into();
        service.local_ip = "127.77.0.44".into();
        service.port = 3306;
        data.profile_mut().services.push(service);
        let mut form = Mapping::new(data.new_service(), false);
        form.row.name = "新服务".into();
        form.row.domain = "DB.internal:3306".into();
        form.row.local_ip = "127.77.0.22".into();
        assert!(form.candidate(&data).is_err());
        assert_eq!(form.focus, Some(Field::Ip));
        assert!(form.expanded);
        form.row.local_ip.clear();
        let message = form.candidate(&data).unwrap_err().to_string();
        assert!(message.contains("已配置"));
        assert_eq!(form.focus, Some(Field::Local));
        form.local = "13307".into();
        form.feedback.warning = Some("系统监听提示".into());
        let saved = form.candidate(&data).unwrap();
        assert_eq!(saved.local_ip, "127.77.0.44");
        assert_eq!(saved.port, 3306);
        assert_eq!(saved.listener_port(), 13307);
        assert!(form.row.local_ip.is_empty());
    }
}
