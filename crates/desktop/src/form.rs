use super::views::*;
use super::*;
use desk_core::i18n::tr;
use desk_core::tf;
use gpui_kit::component::{
    scroll::{Scrollbar, ScrollbarMode},
    tooltip::Tooltip,
};

pub(super) struct Form {
    pub p: Profile,
    inputs: HashMap<&'static str, Field>,
    scroll: ScrollHandle,
    pub credentials_loaded: bool,
}
impl Form {
    pub fn new(mut p: Profile, s: Secrets, w: &mut Window, cx: &mut App) -> Self {
        if p.id.is_empty() {
            p.id = format!(
                "p{}",
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos()
            );
        }
        let mut inputs = HashMap::new();
        for (name, value, hint) in [
            ("name", &p.name, tr("例如 订单测试库")),
            ("address", &p.address, tr("host:port，多节点用英文逗号分隔")),
            ("user", &p.user, tr("默认用户可留空")),
            ("password", &s.password, tr("无密码可留空")),
            ("service", &p.service, "mymaster"),
            ("sentinel_user", &p.sentinel_user, tr("可留空")),
            ("sentinel_pass", &s.sentinel, tr("可留空")),
            ("ca", &p.ca, tr("留空使用系统信任库")),
            ("cert", &p.cert, tr("客户端证书 PEM 路径")),
            ("cert_key", &p.cert_key, tr("客户端私钥 PEM 路径")),
            ("jump", &p.jump, "jump.example.com:22"),
            ("ssh_user", &p.ssh_user, tr("登录用户")),
            ("ssh_key", &p.ssh_key, tr("私钥路径，留空使用密码")),
            ("ssh_password", &s.ssh, tr("密码或私钥口令")),
        ] {
            inputs.insert(name, input(value, hint, name.contains("pass"), w, cx));
        }
        inputs.insert("db", input(&p.db.to_string(), "0", false, w, cx));
        Self {
            p,
            inputs,
            scroll: ScrollHandle::new(),
            credentials_loaded: false,
        }
    }
    fn get(&self, cx: &App) -> Result<(Profile, Secrets)> {
        let v = |key: &str| val(&self.inputs[key], cx);
        let mut p = self.p.clone();
        p.name = v("name");
        p.address = v("address");
        p.user = v("user");
        p.db = if p.mode == Mode::Cluster {
            0
        } else {
            v("db")
                .trim()
                .parse()
                .map_err(|_| anyhow::anyhow!(tr("DB 需要填写非负整数")))?
        };
        p.service = v("service");
        p.sentinel_user = v("sentinel_user");
        p.ca = v("ca");
        p.cert = v("cert");
        p.cert_key = v("cert_key");
        p.jump = v("jump");
        p.ssh_user = v("ssh_user");
        p.ssh_key = v("ssh_key");
        p.validate()?;
        Ok((
            p,
            Secrets {
                password: v("password"),
                sentinel: v("sentinel_pass"),
                ssh: v("ssh_password"),
            },
        ))
    }
    fn field(&self, key: &str, name: &str) -> Div {
        col()
            .flex_1()
            .gap(px(7.))
            .min_w_0()
            .child(muted(name).text_color(palette::rgb(0xbfc7d7)))
            .child(Input::new(&self.inputs[key]).text_size(px(13.)).h(px(34.)))
    }
}
impl Desk {
    fn form_action(&mut self, action: &str, w: &mut Window, cx: &mut Cx) {
        if self.reads.loading_credentials() || (self.reads.form.is_some() && action == "test") {
            return;
        }
        match self.settings.get(cx) {
            Err(e) => self.fail(format!("{e:#}")),
            Ok((p, s)) => match action {
                "save" => {
                    if p.remember
                        && !self.settings.credentials_loaded
                        && self
                            .profiles
                            .iter()
                            .any(|old| old.id == p.id && old.remember)
                        && s.password.is_empty()
                        && (!p.ssh || s.ssh.is_empty())
                        && (p.mode != Mode::Sentinel || s.sentinel.is_empty())
                    {
                        self.fail(tr(
                            "未读取原凭据，未覆盖密码。请重新输入密码，或从首页编辑连接。",
                        ));
                        return;
                    }
                    let message = if self.session_id(&p.id).is_some() {
                        tf!(
                            "已保存 · {}。连接参数将在下次打开连接时生效",
                            "Saved · {}. Changes apply on the next connection.",
                            p.name
                        )
                    } else {
                        tf!("已保存 · {}", "Saved · {}", p.name)
                    };
                    self.update_profile(Req::Store(p, s), CatalogChange::Save(message))
                }
                "test" => {
                    self.note(tr("正在测试连接…"));
                    self.send(Req::Test(p, s))
                }
                _ => self.intent(Intent::Connect(Box::new(p), Some(s)), w, cx),
            },
        }
    }
    pub fn settings_view(&self, cx: &mut Cx) -> Div {
        // The keychain may prompt asynchronously. Do not mount a temporary
        // blank password form that can be submitted or replaced under the user.
        if self.reads.loading_credentials() {
            return col()
                .size_full()
                .justify_center()
                .items_center()
                .child(muted(tr("正在读取系统凭据…")));
        }
        let f = &self.settings;
        let p = &f.p;
        let exists = self.profiles.iter().any(|v| v.id == p.id);
        let connected = self
            .sessions()
            .any(|s| s.active.as_ref().is_some_and(|a| a.id == p.id));
        let retry = self.target.as_ref().is_some_and(|t| t.id == p.id)
            && self.active.is_none()
            && !self.connecting;
        let title = if retry && self.err {
            tr("连接失败")
        } else if exists {
            tr("编辑连接")
        } else {
            tr("新建连接")
        };
        let header = row()
            .w_full()
            .flex_shrink_0()
            .gap_3()
            .child(
                col()
                    .flex_1()
                    .gap_1()
                    .child(heading(title).text_size(px(25.)))
                    .when(self.err, |r| {
                        let detail = preview(&self.status, 640);
                        r.child(
                            muted(preview(&self.status, 180))
                                .id("form-error")
                                .text_color(palette::rgb(RED))
                                .tooltip(move |w, c| Tooltip::new(detail.clone()).build(w, c)),
                        )
                    }),
            )
            .when(exists, |r| {
                let id = p.id.clone();
                r.child(
                    btn(
                        "delete-profile",
                        tr("删除配置"),
                        false,
                        cx,
                        move |s, w, c| {
                            s.request_remove(&id, w, c);
                        },
                    )
                    .text_color(palette::rgb(RED)),
                )
            });
        let mut form = col()
            .w_full()
            .flex_shrink_0()
            .gap(px(17.))
            .child(
                row()
                    .w_full()
                    .p(px(3.))
                    .rounded(px(8.))
                    .bg(palette::rgb(CTRL))
                    .gap(px(3.))
                    .children(
                        [
                            (Mode::Single, "database"),
                            (Mode::Sentinel, "radio-tower"),
                            (Mode::Cluster, "network"),
                        ]
                        .into_iter()
                        .map(|(mode, icon)| {
                            let on = mode == p.mode;
                            let color = if on { BRAND } else { MUTED };
                            clickable(mode.label(), cx, move |s, _, _| {
                                s.settings.p.mode = mode;
                                if mode != Mode::Single {
                                    s.settings.p.ssh = false;
                                }
                            })
                            .flex_1()
                            .h(px(32.))
                            .justify_center()
                            .gap_2()
                            .rounded(px(6.))
                            .when(on, |r| r.bg(palette::rgb(BG)))
                            .when(!on, |r| r.hover(|r| r.bg(palette::rgb(HOVER))))
                            .child(glyph(icon, 15., color))
                            .child(label(mode.label()).text_color(palette::rgb(color)))
                        }),
                    ),
            )
            .child(
                row()
                    .gap_4()
                    .child(f.field("name", tr("连接名称")))
                    .child(f.field(
                        "address",
                        match p.mode {
                            Mode::Single => tr("Redis 地址"),
                            Mode::Sentinel => tr("哨兵地址"),
                            Mode::Cluster => tr("种子节点地址"),
                        },
                    )),
            );
        if p.mode == Mode::Sentinel {
            form = form.child(
                row()
                    .gap_4()
                    .child(f.field("service", tr("服务名称")))
                    .child(f.field("sentinel_user", tr("哨兵用户")))
                    .child(f.field("sentinel_pass", tr("哨兵密码"))),
            );
        }
        form = form
            .child(
                row()
                    .gap_4()
                    .child(f.field("user", tr("Redis 用户")))
                    .child(f.field("password", tr("Redis 密码")))
                    .when(p.mode != Mode::Cluster, |r| {
                        r.child(div().w(px(84.)).child(f.field("db", tr("默认 DB"))))
                    }),
            )
            .child(row().h(px(1.)).bg(palette::rgb(EDGE)).mt_1())
            .child(
                row()
                    .gap_4()
                    .child(toggle(
                        tr("记住密码"),
                        tr("保存到系统凭据库"),
                        "key-round",
                        p.remember,
                        cx,
                        |p| p.remember = !p.remember,
                    ))
                    .child(toggle(
                        tr("生产环境"),
                        tr("连接后默认只读"),
                        "shield-check",
                        p.production,
                        cx,
                        |p| p.production = !p.production,
                    )),
            )
            .child(
                row()
                    .gap_4()
                    .child(toggle(
                        "TLS",
                        tr("校验服务器证书"),
                        "lock-keyhole",
                        p.tls,
                        cx,
                        |p| p.tls = !p.tls,
                    ))
                    .when(p.mode == Mode::Single, |r| {
                        r.child(toggle(
                            tr("SSH 隧道"),
                            tr("通过跳板机访问"),
                            "square-terminal",
                            p.ssh,
                            cx,
                            |p| p.ssh = !p.ssh,
                        ))
                    })
                    .when(p.mode != Mode::Single, |r| r.child(spacer())),
            );
        if p.tls {
            form = form.child(
                row()
                    .gap_3()
                    .child(f.field("ca", tr("CA 证书")))
                    .child(f.field("cert", tr("mTLS 证书")))
                    .child(f.field("cert_key", tr("mTLS 私钥"))),
            );
        }
        if p.ssh {
            form = form
                .child(
                    row()
                        .gap_3()
                        .child(f.field("jump", tr("SSH 跳板机")))
                        .child(f.field("ssh_user", tr("SSH 用户"))),
                )
                .child(
                    row()
                        .gap_3()
                        .child(f.field("ssh_key", tr("私钥文件")))
                        .child(f.field("ssh_password", tr("密码 / 口令"))),
                )
                .child(muted(tr(
                    "仅连接已在 ~/.ssh/known_hosts 中验证过的跳板机。",
                )));
        }
        let actions = row()
            .w_full()
            .flex_shrink_0()
            .mt_2()
            .pt_4()
            .border_t_1()
            .border_color(palette::rgb(EDGE))
            .gap_2()
            .child(
                btn("test", "", false, cx, |s, w, c| s.form_action("test", w, c))
                    .h(px(35.))
                    .child(glyph("zap", 14., MUTED))
                    .child(tr("测试连接")),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .px_2()
                    .when(!self.err, |r| {
                        let status = if let Some(e) = &self.storage_error {
                            e.as_str()
                        } else if self.catalog_pending.is_some() {
                            tr("处理中…")
                        } else if self.status == tr("连接设置") || self.status == title {
                            ""
                        } else {
                            &self.status
                        };
                        let text = status.to_owned();
                        r.child(
                            muted(status)
                                .truncate()
                                .id("form-status")
                                .when(self.storage_error.is_some(), |v| {
                                    v.text_color(palette::rgb(AMBER))
                                })
                                .tooltip(move |w, c| Tooltip::new(text.clone()).build(w, c)),
                        )
                    }),
            )
            .child(
                btn("save-profile", tr("保存配置"), false, cx, |s, w, c| {
                    s.form_action("save", w, c)
                })
                .h(px(35.)),
            )
            .child(
                btn(
                    "connect",
                    if retry {
                        tr("重试连接")
                    } else if connected {
                        tr("重新连接")
                    } else {
                        tr("连接")
                    },
                    true,
                    cx,
                    |s, w, c| s.form_action("connect", w, c),
                )
                .h(px(35.))
                .px(px(18.))
                .child(glyph("arrow-right", 15., 0xffffff)),
            );
        // Keep feedback and actions visible even when TLS or SSH makes the
        // fields taller than the available space.
        col().size_full().items_center().child(
            col()
                .size_full()
                .max_w(px(760.))
                .pl(px(32.))
                .pr(px(16.))
                .pt(px(44.))
                .pb(px(24.))
                .gap(px(19.))
                .child(div().flex_shrink_0().pr(px(16.)).child(header))
                .child(
                    col()
                        .id("settings-scroll")
                        .w_full()
                        .pr(px(16.))
                        .flex_shrink(1.)
                        .overflow_y_scroll()
                        .track_scroll(&f.scroll)
                        .child(form),
                )
                .child(div().flex_shrink_0().pr(px(16.)).child(actions))
                .child(Scrollbar::vertical(&f.scroll).mode(ScrollbarMode::Always)),
        )
    }
}
fn toggle(
    title: &'static str,
    hint: &'static str,
    icon: &'static str,
    on: bool,
    cx: &mut Cx,
    f: fn(&mut Profile),
) -> Stateful<Div> {
    clickable(title, cx, move |s, _, _| {
        let form = &mut s.settings;
        let (tls, ssh) = (form.p.tls, form.p.ssh);
        f(&mut form.p);
        if (!tls && form.p.tls) || (!ssh && form.p.ssh) {
            form.scroll.scroll_to_bottom();
        }
    })
    .flex_1()
    .h(px(42.))
    .gap(px(10.))
    .rounded_md()
    .hover(|r| r.bg(palette::rgb(CTRL)))
    .child(glyph(icon, 16., if on { BRAND } else { MUTED }))
    .child(
        col()
            .gap(px(3.))
            .child(label(title))
            .child(muted(hint).text_size(px(11.))),
    )
    .child(spacer())
    .child(
        row()
            .w(px(31.))
            .h(px(18.))
            .rounded_full()
            .px(px(2.))
            .bg(palette::rgb(if on { PRIMARY } else { 0x434b5b }))
            .when(on, |r| r.justify_end())
            .child(div().rounded_full().size(px(14.)).bg(palette::rgb(if on {
                0xffffff
            } else {
                0xc5cbd6
            }))),
    )
}
