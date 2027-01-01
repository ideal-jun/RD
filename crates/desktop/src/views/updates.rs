use super::*;
use crate::update::Phase;

fn hide(s: &mut Desk, _: &mut Window, _: &mut Cx) {
    s.updates.visible = false
}
fn mb(n: u64) -> String {
    format!("{:.1} MB", n as f64 / 1_000_000.)
}

impl Desk {
    pub(super) fn update_dialog(&self, w: &Window, c: &mut Cx) -> Div {
        let u = &self.updates;
        let auto = u.automatic();
        let phase = &u.phase;
        let title = match phase {
            Phase::Idle | Phase::Checking => tf!("正在检查更新…", "Checking for updates…"),
            Phase::Current => tf!("已是最新版本", "You're up to date"),
            Phase::Available(r) => tf!("发现新版本 {}", "Version {} available", r.version()),
            Phase::Downloading(r, n, ..) if *n == r.size() => {
                tf!("正在校验安装包…", "Verifying package…")
            }
            Phase::Downloading(r, ..) => tf!("正在下载 RD {}", "Downloading RD {}", r.version()),
            Phase::Ready(..) => tf!("更新已通过校验", "Update verified"),
            Phase::Failed(_, Some(_)) => tf!("下载或校验失败", "Download or verification failed"),
            Phase::Failed(_, None) => tf!("无法检查更新", "Could not check for updates"),
        };
        let version = env!("CARGO_PKG_VERSION");
        let mut panel = col()
            .w(px(484.))
            .p_5()
            .gap_4()
            .rounded_xl()
            .shadow_xl()
            .bg(palette::rgb(PANEL))
            .border_1()
            .border_color(palette::rgb(EDGE))
            .child(
                row()
                    .child(label(tf!("软件更新", "Software update")))
                    .child(spacer())
                    .when(
                        matches!(phase, Phase::Available(_) | Phase::Failed(_, Some(_))),
                        |r| {
                            r.child(tool(
                                "refresh-update",
                                "refresh-cw",
                                if desk_core::i18n::is_english() {
                                    "Check again"
                                } else {
                                    "重新检查"
                                },
                                MUTED,
                                c,
                                |s, _, c| s.check_updates(c),
                            ))
                        },
                    )
                    .child(tool("close-update", "x", tr("关闭"), MUTED, c, hide)),
            )
            .child(
                row()
                    .gap_3()
                    .child(
                        row()
                            .w(px(50.))
                            .h(px(50.))
                            .justify_center()
                            .rounded_xl()
                            .bg(rgb(0xffffff))
                            .child(brand_mark(w.scale_factor())),
                    )
                    .child(col().gap_1().child(heading(title)).child(muted(tf!(
                        "当前版本   RD {version}",
                        "Installed   RD {version}"
                    )))),
            );
        let mut actions = row().gap_2();
        if let Phase::Available(r) | Phase::Downloading(r, ..) | Phase::Ready(r, _) = phase {
            let url = r.page();
            let kind = if r.installer() {
                tf!("Windows 安装包", "Windows installer")
            } else if cfg!(windows) {
                tf!("便携 ZIP", "Portable ZIP")
            } else if cfg!(target_os = "macos") {
                "macOS DMG".into()
            } else {
                "Linux DEB".into()
            };
            panel = panel.child(
                row()
                    .gap_2()
                    .child(badge(format!("v{}", r.version()), BLUE))
                    .child(muted(format!("{kind}  ·  {}", mb(r.size()))))
                    .child(spacer())
                    .child(
                        clickable("release-notes", c, move |_, _, c| c.open_url(&url))
                            .text_color(palette::rgb(BLUE))
                            .child(tf!("发布说明 ↗", "Release notes ↗")),
                    ),
            );
            if matches!(phase, Phase::Available(_)) && !r.notes().is_empty() {
                let mut notes = col()
                    .id("update-notes")
                    .overflow_y_scroll()
                    .max_h(px(165.))
                    .p_3()
                    .gap_1()
                    .bg(palette::rgb(BG))
                    .rounded_md();
                for line in r.notes().lines().take(120) {
                    notes = notes.child(if line.starts_with('#') {
                        label(line.trim_start_matches('#').trim()).my_1()
                    } else {
                        div().child(line.trim_start_matches("- ").to_owned())
                    });
                }
                panel = panel.child(notes);
            }
        }
        let retry = |s: &mut Desk, _: &mut Window, c: &mut Cx| s.check_updates(c);
        match phase {
            Phase::Checking | Phase::Idle => {
                actions = actions.child(spacer()).child(btn(
                    "hide-check",
                    tf!("后台检查", "Check in background"),
                    false,
                    c,
                    hide,
                ))
            }
            Phase::Current => {
                actions = actions.child(spacer()).child(btn(
                    "recheck",
                    tf!("重新检查", "Check again"),
                    true,
                    c,
                    retry,
                ))
            }
            Phase::Available(_) => {
                actions = actions
                    .child(
                        clickable("skip-update", c, |s, _, _| s.defer_update(true))
                            .text_color(palette::rgb(MUTED))
                            .child(tf!("跳过此版本", "Skip this version")),
                    )
                    .child(spacer())
                    .child(btn(
                        "later-update",
                        tf!("明天提醒", "Remind tomorrow"),
                        false,
                        c,
                        |s, _, _| s.defer_update(false),
                    ))
                    .child(btn(
                        "get-update",
                        tf!("下载更新", "Download"),
                        true,
                        c,
                        Desk::download_update,
                    ));
            }
            Phase::Downloading(r, n, start, _) => {
                let fraction = *n as f32 / r.size() as f32;
                let rate = mb((*n as f64 / start.elapsed().as_secs_f64().max(0.1)) as u64);
                panel = panel
                    .child(
                        div().h(px(6.)).rounded_full().bg(palette::rgb(EDGE)).child(
                            div()
                                .h_full()
                                .rounded_full()
                                .w(relative(fraction))
                                .bg(palette::rgb(BLUE)),
                        ),
                    )
                    .child(
                        row()
                            .child(muted(format!(
                                "{} / {}   ·   {rate}/s",
                                mb(*n),
                                mb(r.size())
                            )))
                            .child(spacer())
                            .child(label(format!("{:.0}%", fraction * 100.))),
                    );
                actions = actions
                    .child(spacer())
                    .child(btn(
                        "stop-update",
                        tf!("取消下载", "Cancel download"),
                        false,
                        c,
                        Desk::cancel_update,
                    ))
                    .child(btn(
                        "hide-update",
                        tf!("后台下载", "Download in background"),
                        true,
                        c,
                        hide,
                    ));
            }
            Phase::Ready(r, p) => {
                panel=panel.child(muted(if r.installer(){
                    tf!("RD 将退出并覆盖安装，完成后自动重启。连接配置和个人设置将保留。","RD will close, install the update and restart. Profiles and settings will be kept.")
                }else{tf!("请打开下载目录，手动完成更新。","Open the download folder to finish updating manually.")}));
                if let Some(text) = &u.warning {
                    panel = panel.child(muted(text).text_color(palette::rgb(AMBER)))
                }
                let path = p.path().to_owned();
                if r.installer() {
                    actions = actions.child(
                        clickable("show-download", c, move |_, _, c| c.reveal_path(&path))
                            .child(tf!("查看文件", "Show file")),
                    );
                }
                let verb = if r.installer() {
                    tf!("立即重启更新", "Restart to update")
                } else {
                    tf!("打开下载目录", "Show download")
                };
                actions = actions
                    .child(spacer())
                    .child(btn(
                        "later-install",
                        tf!("稍后安装", "Later"),
                        false,
                        c,
                        hide,
                    ))
                    .child(btn("install-update", verb, true, c, Desk::apply_update));
            }
            Phase::Failed(error, r) => {
                panel = panel.child(
                    col()
                        .max_h(px(116.))
                        .id("update-error")
                        .overflow_y_scroll()
                        .child(muted(preview(error, 320)).text_color(palette::rgb(AMBER))),
                );
                actions = actions
                    .child(
                        clickable("update-releases", c, |_, _, c| {
                            c.open_url("https://github.com/ideal-jun/RD/releases/latest")
                        })
                        .child(tf!("查看发布页 ↗", "Releases ↗")),
                    )
                    .child(spacer());
                actions = if r.is_some() {
                    actions.child(btn(
                        "retry-download",
                        tf!("重新下载", "Retry download"),
                        true,
                        c,
                        Desk::download_update,
                    ))
                } else {
                    actions.child(btn("retry-check", tf!("重试", "Retry"), true, c, retry))
                };
            }
        }
        let prefs = row()
            .gap_2()
            .child(
                clickable("update-auto", c, Desk::toggle_updates)
                    .gap_2()
                    .child(
                        row()
                            .w(px(16.))
                            .h(px(16.))
                            .justify_center()
                            .rounded_sm()
                            .border_1()
                            .border_color(palette::rgb(LINE))
                            .when(auto, |r| {
                                r.bg(palette::rgb(PRIMARY))
                                    .child(glyph("check", 13., 0xffffff))
                            }),
                    )
                    .child(muted(tf!("每天自动检查", "Check daily"))),
            )
            .child(spacer())
            .when_some(u.last_check(), |r, t| {
                r.child(muted(tf!("上次检查  {t}", "Last checked  {t}")))
            });
        col()
            .absolute()
            .inset_0()
            .items_center()
            .justify_center()
            .occlude()
            .bg(rgba(0x060a12b0))
            .child(
                panel
                    .child(actions)
                    .child(div().h(px(1.)).bg(palette::rgb(EDGE)))
                    .child(prefs),
            )
    }
}
