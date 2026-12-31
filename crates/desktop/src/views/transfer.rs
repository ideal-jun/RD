use super::*;
use crate::management::{Sheet, TaskKind};
use desk_core::i18n::tr;
use desk_core::tf;
use desk_redis_client::Progress;
use desk_session::Transfer;

pub(crate) struct DestinationForm {
    keys: Vec<Vec<u8>>,
    target: Option<u64>,
    db: Field,
    name: Field,
    keep_ttl: bool,
}

impl Desk {
    pub(crate) fn copy_to_instance(&mut self, keys: Vec<Vec<u8>>, w: &mut Window, cx: &mut Cx) {
        if self.active.is_none() || self.pending.is_some() {
            self.fail(tr("请先连接并等待写入结束"));
            return;
        }
        if keys.is_empty() || keys.len() > 1000 {
            self.fail(tr("请选中 1 到 1000 个已加载的 Key"));
            return;
        }
        self.cancel_observation();
        self.reads.jump_from = None;
        let target = self.parked.values().find(|ws| ws.active.is_some());
        let db = target
            .and_then(|ws| ws.active.as_ref())
            .map(|p| p.db.to_string())
            .unwrap_or_default();
        let target = target.map(|t| t.uid);
        let hint = if keys.len() == 1 {
            tr("新名称，留空保留原名")
        } else {
            tr("可选前缀，例如 staging:")
        };
        self.tools.error = None;
        self.tools.sheet = Some(Sheet::Destination(DestinationForm {
            keys,
            target,
            db: input(&db, tr("目标 DB"), false, w, cx),
            name: input("", hint, false, w, cx),
            keep_ttl: true,
        }));
        w.focus(&self.focus, cx);
    }
    fn preview_copy(&mut self, w: &mut Window, cx: &mut Cx) -> Result<()> {
        let Some(Sheet::Destination(f)) = &self.tools.sheet else {
            return Ok(());
        };
        let db = key_ops::database(&val(&f.db, cx))?;
        let target = f
            .target
            .and_then(|id| self.parked.get(&id))
            .context(tr("请先选择在线连接"))?;
        let profile = target
            .active
            .as_ref()
            .context(tr("目标已断开，请重新选择"))?;
        ensure!(
            profile.mode != Mode::Cluster || db == 0,
            tr("Cluster 仅支持 DB 0")
        );
        ensure!(self.busy == 0, tr("请等待读取结束后重试"));
        let dest = target.worker.copy_destination(db)?;
        let progress = Arc::new(Progress::default());
        let n = f.keys.len();
        let req = Req::PrepareCopy(
            dest,
            f.keys.clone(),
            val(&f.name, cx),
            f.keep_ttl,
            progress.clone(),
        );
        self.tools.error = None;
        self.tools.sheet = Some(Sheet::Working(TaskKind::CheckCopy, n, progress, None));
        w.focus(&self.focus, cx);
        self.send(req);
        Ok(())
    }
    fn confirm_transfer(&mut self, w: &mut Window, cx: &mut Cx) {
        let Some(Sheet::Ready(plan, unlock)) = &self.tools.sheet else {
            return;
        };
        if !plan.current() {
            self.tools.error = Some(tr("连接已变化，请重新预览").into());
            return;
        }
        if plan.target().production && !unlock {
            self.tools.error = Some(tr("请先临时解锁本次复制").into());
            return;
        }
        if self.busy != 0 {
            self.tools.error = Some(tr("请等待读取完成后重试").into());
            return;
        }
        let Some(Sheet::Ready(plan, unlock)) = self.tools.sheet.take() else {
            return;
        };
        let dest = plan.target();
        for ws in self.parked.values_mut() {
            if let Some(p) = &ws.active
                && p.id == dest.id
                && p.db == dest.db
            {
                // Even an interrupted RESTORE may have reached the server.
                ws.tools.stale_keys = true;
            }
        }
        let progress = Arc::new(Progress::default());
        self.tools.error = None;
        self.tools.sheet = Some(Sheet::Working(
            TaskKind::Transfer,
            plan.items().len(),
            progress.clone(),
            None,
        ));
        w.focus(&self.focus, cx);
        self.send(Req::Copy(plan, progress, unlock, true));
    }
    pub(super) fn destination_card(&self, f: &DestinationForm, cx: &mut Cx) -> Div {
        let mut options = col()
            .gap_1()
            .id("copy-connections")
            .max_h(px(124.))
            .overflow_y_scroll();
        let mut count = 0;
        for ws in self.parked.values() {
            let Some(p) = &ws.active else { continue };
            count += 1;
            let (id, db) = (ws.uid, p.db);
            let chosen = f.target == Some(id);
            options = options.child(
                clickable(format!("dest-{id}"), cx, move |s, w, c| {
                    if let Some(Sheet::Destination(f)) = &mut s.tools.sheet {
                        f.target = Some(id);
                        set(&f.db, db.to_string(), w, c);
                    }
                    s.tools.error = None;
                })
                .px_3()
                .gap_2()
                .h(px(36.))
                .rounded_md()
                .border_1()
                .border_color(palette::rgb(if chosen { BLUE } else { EDGE }))
                .bg(palette::rgb(if chosen { SELECT } else { CODE }))
                .child(glyph(
                    if chosen { "square-check" } else { "square" },
                    15.,
                    if chosen { BLUE } else { MUTED },
                ))
                .child(label(p.name.clone()).truncate())
                .child(muted(p.address.clone()).flex_1().truncate())
                .when(p.production, |e| e.child(badge(tr("生产"), AMBER)))
                .child(muted(format!("DB {db}"))),
            );
        }
        let source = if f.keys.len() == 1 {
            display_key(&f.keys[0])
        } else {
            tf!("{} 个已加载的 Key", "{} loaded keys", f.keys.len())
        };
        let single = f.keys.len() == 1;
        let mut card = col()
            .gap_3()
            .child(mono(source).text_size(px(13.)).truncate());
        if count == 0 {
            return card
                .child(muted(tr("请先从首页打开另一个连接，再回到源库发起复制。")))
                .child(row().justify_end().child(btn(
                    "dismiss-copy",
                    tr("知道了"),
                    false,
                    cx,
                    |s, w, c| s.dismiss_sheet(w, c),
                )));
        }
        card =
            card.child(label(tr("目标连接")))
                .child(options)
                .child(
                    row()
                        .gap_2()
                        .child(
                            div()
                                .w(px(104.))
                                .child(Input::new(&f.db).prefix(muted("DB"))),
                        )
                        .child(div().flex_1().child(
                            Input::new(&f.name).prefix(muted(if single {
                                "Key"
                            } else {
                                tr("前缀")
                            })),
                        )),
                )
                .child(
                    clickable("keep-expiry", cx, |s, _, _| {
                        if let Some(Sheet::Destination(f)) = &mut s.tools.sheet {
                            f.keep_ttl = !f.keep_ttl;
                        }
                    })
                    .gap_2()
                    .child(glyph(
                        if f.keep_ttl { "square-check" } else { "square" },
                        15.,
                        BLUE,
                    ))
                    .child(label(tr("保留 TTL")))
                    .child(muted(if f.keep_ttl {
                        tr("扣除预览等待时间")
                    } else {
                        tr("目标 Key 将永久保留")
                    })),
                )
                .child(muted(tr(
                    "读取服务器快照，不含本地草稿。同名跳过，预览期间不会写入。",
                )));
        card.child(
            row()
                .gap_2()
                .justify_end()
                .child(btn("cancel-copy", tr("取消"), false, cx, |s, w, c| {
                    s.dismiss_sheet(w, c)
                }))
                .child(btn(
                    "copy-check",
                    tr("检查并预览"),
                    true,
                    cx,
                    |s, w, c| {
                        if let Err(e) = s.preview_copy(w, c) {
                            s.tools.error = Some(e.to_string());
                        }
                    },
                )),
        )
    }
    pub(super) fn ready_card(&self, plan: &Transfer, unlock: bool, cx: &mut Cx) -> Div {
        let p = plan.target();
        let total = plan.items().len();
        let available = plan.items().iter().filter(|it| it.skip.is_none()).count();
        let items = uniform_list(
            "copy-previews",
            total,
            cx.processor(|s, range: std::ops::Range<usize>, _, _| {
                let Some(Sheet::Ready(plan, _)) = &s.tools.sheet else {
                    return vec![];
                };
                range
                    .map(|i| {
                        let it = &plan.items()[i];
                        let from = display_key(&it.source);
                        let name = display_key(&it.target);
                        let title = if it.source == it.target {
                            name
                        } else {
                            format!("{from}  →  {name}")
                        };
                        let msg = if let Some(skip) = it.skip {
                            tf!("跳过 · {skip}", "Skipped · {skip}")
                        } else if !plan.keep_ttl() {
                            tr("永久").into()
                        } else if let Some(t) = it.expires_at_ms {
                            let now = SystemTime::now()
                                .duration_since(UNIX_EPOCH)
                                .unwrap_or_default()
                                .as_millis() as u64;
                            if t <= now {
                                tr("已过期").into()
                            } else {
                                tf!("TTL {} 秒", "TTL {} s", (t - now).div_ceil(1000))
                            }
                        } else {
                            tr("永久").into()
                        };
                        row()
                            .id(("copy-preview", i))
                            .h(px(32.))
                            .px_2()
                            .gap_2()
                            .child(type_badge(&it.kind))
                            .child(mono(title.clone()).text_size(px(12.)).flex_1().truncate())
                            .child(muted(msg).text_color(palette::rgb(if it.skip.is_some() {
                                AMBER
                            } else {
                                GREEN
                            })))
                            .tooltip(move |w, c| Tooltip::new(title.clone()).build(w, c))
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .w_full()
        .h(px(32. * total.min(6) as f32));
        let mut card = col()
            .gap_3()
            .child(
                row()
                    .gap_2()
                    .child(muted(tr("目标")))
                    .child(label(p.name.clone()).truncate())
                    .child(muted(p.address.clone()).truncate())
                    .child(spacer())
                    .child(badge(format!("DB {}", p.db), BLUE)),
            )
            .child(
                row()
                    .gap_2()
                    .child(label(tf!("预览 {total} 项", "Preview {total} items")))
                    .child(spacer())
                    .child(muted(tf!(
                        "可复制 {available} · 跳过 {}",
                        "{available} ready · {} skipped",
                        total - available
                    ))),
            )
            .child(
                col()
                    .bg(palette::rgb(CODE))
                    .rounded_md()
                    .overflow_hidden()
                    .child(items),
            )
            .child(muted(if plan.keep_ttl() {
                tr("按预览快照写入，保留类型和 TTL。已过期或同名的 Key 会跳过。")
            } else {
                tr("按预览快照写入并移除 Key 的 TTL。已过期或同名的 Key 会跳过。")
            }));
        if p.production && available > 0 {
            card = card.child(
                clickable("grant-copy", cx, |s, _, _| {
                    if let Some(Sheet::Ready(_, grant)) = &mut s.tools.sheet {
                        *grant = !*grant;
                    }
                    s.tools.error = None;
                })
                .gap_2()
                .child(glyph(
                    if unlock { "square-check" } else { "square" },
                    15.,
                    AMBER,
                ))
                .child(label(tr("生产环境 · 仅临时解锁本次复制")).text_color(palette::rgb(AMBER))),
            );
        }
        card.child(
            row()
                .gap_2()
                .justify_end()
                .child(btn("copy-abort", tr("取消"), false, cx, |s, w, c| {
                    s.dismiss_sheet(w, c)
                }))
                .when(available > 0, |r| {
                    r.child(
                        btn("start-copy", tr("确认复制"), true, cx, |s, w, c| {
                            s.confirm_transfer(w, c)
                        })
                        .when(p.production && !unlock, |b| b.opacity(0.45)),
                    )
                }),
        )
    }
}
