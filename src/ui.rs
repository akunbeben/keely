//! The window: login, chat list, conversation, photo viewer and dialogs.

use rune::{Color, Cx, El, InlineBox, Link, PointerPress, ScrollSpec, SurfaceFit, Transition, Tx, canvas, col, el, memo, rich, row, spacer, text, text_input};

use crate::bridge::{Chat, Msg};
use crate::format::{self, Colors};
use crate::theme::{Pal, avatar, pal, ty};
use crate::{Conn, Dialog, Mode, Pane, State, fmt, icons, keys};

/// Height of the titlebar band the app draws.
pub const BAR: f32 = 56.0;
const SIDEBAR: f32 = 340.0;
/// A chat row's height in the list.
const ROW_H: f32 = 68.0;
/// Height of the composer's field and its round buttons.
const COMPOSER_H: f32 = 52.0;
/// Widest a photo shows in a bubble.
const PHOTO_W: f32 = 330.0;

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    let p = s.themes.palette().unwrap_or_else(|| pal(cx.system_dark()));
    let mut root = el().key("root").w_full().h_full().fill(p.bg);
    root = if s.linked {
        root.child(main(s, cx, &p))
    } else if matches!(s.conn, crate::Conn::Starting) {
        root // the bridge hasn't said yet whether a session is saved: no QR card until it does
    } else {
        root.child(crate::login::view(s, cx, &p))
    };
    if s.viewer.is_some() {
        let insets = cx.chrome_insets();
        root = root.child(viewer(s, &p, insets.leading, insets.trailing));
    }
    if let Some(d) = &s.dialog {
        root = root.child(crate::dialogs::view(s, d, &p));
    }
    if let Some((msg, _)) = &s.toast {
        root = root.child(toast(msg, &p));
    }
    root
}

fn main(s: &State, cx: &mut Cx<State>, p: &Pal) -> El {
    row()
        .key("shell")
        .w_full()
        .h_full()
        .min_h(0.0)
        .child(sidebar(s, cx, p))
        .child(el().w(1.0).h_full().fill(p.line))
        .child(match &s.open {
            Some(_) => conversation(s, cx, p),
            None => crate::overview::view(s, p),
        })
}

/// A chat's picture once loaded, else initials or a person or group icon on a steady colour.
pub fn avatar_pic(pic: Option<&rune::Image>, seed: &str, name: &str, size: f32, dark: bool) -> El {
    match pic {
        Some(img) if img.is_ready() => el().size(size, size).radius(size / 2.0).clip_rounded(size / 2.0)
            .pixels_fit(img.pixels(), SurfaceFit::Fill),
        _ => avatar_el(seed, name, size, dark),
    }
}

/// The picture of chat `jid`, if it has one loaded.
pub fn chat_pic<'a>(s: &'a State, jid: &str) -> Option<&'a rune::Image> {
    let c = s.chats.iter().find(|c| c.jid == jid)?;
    s.avatars.get(&c.avatar)
}

pub fn avatar_el(seed: &str, name: &str, size: f32, dark: bool) -> El {
    let (bg, fg) = avatar(seed, dark);
    let base = el().size(size, size).radius(size / 2.0).fill(bg).center();
    if is_group(seed) {
        return base.child(icons::group(fg, size * 0.6));
    }
    if name.starts_with('+') || name.is_empty() {
        return base.child(icons::person(fg, size * 0.56));
    }
    let initials: String = name
        .split_whitespace()
        .filter_map(|w| w.chars().find(|c| c.is_alphanumeric()))
        .take(2)
        .collect::<String>()
        .to_uppercase();
    base.child(text(initials).font(rune::tok::TextStyle::new(size * 0.36, 650.0)).color(fg))
}

pub fn kbd(label: &str, p: &Pal) -> El {
    text(label.to_owned())
        .font(ty::KBD)
        .color(p.muted)
        .px(6.0)
        .py(2.0)
        .radius(5.0)
        .fill(p.field)
        .border(1.0, p.line)
}

fn status_pill(s: &State, p: &Pal) -> El {
    let (label, color) = match s.conn {
        Conn::Ready => return el(),
        Conn::Offline | Conn::Down => ("Disconnected", p.danger),
        _ => ("Connecting…", p.muted),
    };
    row()
        .key("conn")
        .gap(6.0)
        .center_y()
        .px(8.0)
        .h(22.0)
        .radius(11.0)
        .fill(p.field)
        .child(el().size(6.0, 6.0).radius(3.0).fill(color))
        .child(text(label).font(ty::SMALL).color(p.muted))
}

/// The Vim status line pill: the mode, and any count or operator waiting for a motion.
fn mode_pill(s: &State, p: &Pal) -> El {
    let (label, fill, fg) = match s.mode {
        Mode::Normal => ("NORMAL", p.accent, p.on_accent),
        Mode::Insert => ("INSERT", p.tick_read, crate::vscode::readable(Color::srgb(0x06131c), p.tick_read, 4.5)),
    };
    let mut r = row().key("mode").gap(8.0).center_y().child(
        text(label).font(ty::BADGE).color(fg).px(8.0).py(3.0).radius(5.0).fill(fill),
    );
    if !s.pending.is_empty() {
        r = r.child(text(s.pending.replace(keys::LEADER, "Space ")).font(ty::KBD.mono()).color(p.text));
    }
    r
}

/// The message waiting for a chat to forward it to, above the chats.
fn picking(s: &State, p: &Pal) -> El {
    let Some(f) = &s.picking else { return el() };
    let line = text(f.line.clone()).font(ty::PREVIEW).color(p.muted).truncate();
    row().key("picking").w_full().px(12.0).pb(10.0).child(
        row().w_full().radius(8.0).fill(p.field).clip_rounded(8.0).center_y().pr(6.0)
            .child(el().w(4.0).h_full().fill(p.accent))
            .child(col().grow(1.0).shrink().px(10.0).py(6.0).gap(1.0)
                .child(text("Forward to…").font(ty::SMALL).color(p.accent))
                .child(if s.sensor { line.blur(5.0) } else { line }))
            .child(
                el().key("cancel-pick").role("button").label("Cancel forward").size(28.0, 28.0).radius(14.0).center().hover_fill(p.hover)
                    .child(text("✕").font(ty::SMALL).color(p.muted))
                    .on_press(|s: &mut State, tx: &mut Tx| {
                        s.cancel_pick();
                        s.rest(Pane::Chat, tx);
                    }),
            ),
    )
}

fn sidebar(s: &State, cx: &mut Cx<State>, p: &Pal) -> El {
    let inset = cx.chrome_insets().leading;
    let header = row()
        .key("side-head")
        .w_full()
        .h(BAR)
        .pl(if inset > 0.0 { inset + 8.0 } else { 18.0 })
        .pr(12.0)
        .gap(10.0)
        .center_y()
        .window_drag()
        .child(text("Chat").font(ty::BRAND).color(p.text))
        .child(status_pill(s, p))
        .child(spacer())
        .child(
            row().key("new-chat")
                .role("button")
                .label("New chat")
                .help(s.style.tip("New chat", "c"))
                .size(32.0, 32.0)
                .radius(16.0)
                .center()
                .hover_fill(p.hover)
                .no_window_drag()
                .child(icons::plus(p.muted))
                .on_press(|s: &mut State, tx: &mut Tx| s.show_dialog(Dialog::NewChat, tx)),
        );

    let field = text_input(&s.search, ty::BODY)
        .key("search")
        .label("Search chats")
        .placeholder("Search chats", p.faint)
        .color(p.text)
        .caret_color(p.accent)
        .grow(1.0)
        .shrink()
        .h(38.0)
        .align_y(rune::Align::Center)
        .on_edit(|s: &mut State| &mut s.search)
        .on_input_change(|s: &mut State, _: &mut Tx| s.cursor = 0)
        .on_focus_change(|s: &mut State, on, _: &mut Tx| s.field_focus(Pane::List, on));
    let search = row().w_full().px(12.0).pb(10.0).child(
        row()
            .help(s.style.tip("Search chats", "/"))
            .w_full()
            .h(38.0)
            .pl(12.0)
            .pr(8.0)
            .gap(8.0)
            .center_y()
            .radius(10.0)
            .fill(p.field)
            .child(icons::search(p.faint))
            .child(field),
    );

    let search = if s.themes.open { crate::themes::search(s, p) } else { search };

    let visible = s.visible();
    let list_active = s.pane == Pane::List;
    let pal = *p;
    let body = if s.themes.open {
        crate::themes::list(s, cx.system_dark(), p)
    } else if s.sched_view {
        col().key("sched-scroll").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).scroll_edge_fade(12.0)
            .child(col().w_full().px(8.0).child(scheduled_row(s, p)))
            .child(crate::schedule::sidebar_list(s, p))
    } else if s.chats.is_empty() {
        col().w_full().grow(1.0).center().gap(6.0).padding(24.0)
            .child(text("No chats yet").font(ty::NAME).color(p.muted))
            .child(if s.style.is_simple() {
                button("first-chat", "New chat", None, Btn::Primary, p).on_press(|s: &mut State, tx: &mut Tx| s.show_dialog(Dialog::NewChat, tx))
            } else {
                text("Press c to start a new chat").font(ty::PREVIEW).color(p.faint)
            })
    } else if visible.is_empty() && !s.archived_view && !s.chats.iter().any(|c| c.archived) {
        col().w_full().grow(1.0).center().padding(24.0)
            .child(text("No matching chats").font(ty::PREVIEW).color(p.faint))
    } else {
        // Only the rows in view are built: a long chat list costs the same as a short one.
        let selected_key = if list_active {
            visible.get(s.cursor).map(|&i| format!("chat/{}", s.chats[i].jid))
        } else {
            s.open.as_ref().map(|o| format!("chat/{}", o.jid))
        };
        let list = col()
            .key("chat-list")
            .role("listbox")
            .label("Chat")
            .w_full()
            .px(8.0)
            .pb(8.0)
            .growth(rune::GrowthSpec::default())
            .virtual_rows(
                visible.len(),
                ROW_H,
                |s: &State, i| std::borrow::Cow::Owned(listed(s, i).map_or_else(|| format!("chat/#{i}"), |c| format!("chat/{}", c.jid))),
                move |s: &State, pos| {
                    let Some(c) = listed(s, pos) else { return el() };
                    let selected = s.is_open(&c.jid);
                    let cursor = s.pane == Pane::List && pos == s.cursor;
                    let typing = s.typing.get(&c.jid).map(|(who, _)| who.as_str());
                    let draft = s.drafts.get(&c.jid).and_then(|d| d.preview());
                    // The keyboard cursor shows its row, as the selected message does in a chat.
                    let hidden = !cursor && !s.revealed(&format!("chat/{}", c.jid));
                    chat_row(c, pos, selected, cursor, typing, draft, s.avatars.get(&c.avatar).filter(|_| s.chat_focused(&c.jid)), sched_mark(s, &c.jid), hidden, s.sensor, s.style.is_simple(), &pal)
                },
            )
            .virtual_row_heights(|_: &State, _| ROW_H)
            .virtual_row_heights_version(0u8)
            .virtual_rows_version((s.chats_rev, s.search.text.as_str(), s.archived_view))
            .reveal_selected(true)
            .virtual_selected_row(selected_key.as_deref());
        col().key("chat-scroll").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).scroll_edge_fade(12.0)
            .child(col().w_full().px(8.0).child(archive_row(s, p)).child(scheduled_row(s, p)))
            .child(list)
    };

    let simple = s.style.is_simple();
    let help = row().key("help").role("button").label("Help").gap(6.0).center_y().px(6.0).h(28.0).radius(8.0)
        .hover_fill(p.hover)
        .on_press(|s: &mut State, tx: &mut Tx| s.show_dialog(Dialog::Help, tx));
    let footer = row()
        .w_full()
        .h(48.0)
        .px(14.0)
        .gap(10.0)
        .center_y()
        .border_sides([1.0, 0.0, 0.0, 0.0], p.line);
    let footer = if simple {
        footer
            .child(help.child(icons::help(p.muted)).child(text("Help").font(ty::SMALL).color(p.muted)))
            .child(spacer())
            .child(themes_button(s, p))
            .child(sensor_button(s, p))
    } else {
        footer
            .child(mode_pill(s, p))
            .child(spacer())
            .child(themes_button(s, p))
            .child(sensor_button(s, p))
            .child(help.child(text("help").font(ty::SMALL).color(p.faint)).child(kbd("?", p)))
    };

    col()
        .key("sidebar")
        .w(SIDEBAR)
        .h_full()
        .min_h(0.0)
        .fill(p.sidebar)
        .child(header)
        .child(search)
        .child(picking(s, p))
        .child(body)
        .child(footer)
}

/// The chat list's second line: delivery ticks for your own message, a camera for a photo,
/// then the text.
pub fn preview(c: &Chat, unread: bool, sensor: bool, p: &Pal) -> El {
    let mut r = row().grow(1.0).shrink().gap(4.0).center_y();
    if c.last_from_me && !matches!(c.last_kind.as_str(), "revoked" | "call") {
        r = r.child(icons::status(c.last_status, p, p.text));
    }
    let color = if unread { p.text } else { p.muted };
    if is_group(&c.jid) && !c.last_from_me && !c.last_sender.is_empty() && c.last_kind != "revoked" {
        r = r.child(text(format!("{}:", format::name(&c.last_sender, sensor))).font(ty::PREVIEW).color(color).truncate().shrink().max_w(140.0));
    }
    let body = match c.last_kind.as_str() {
        "image" => {
            r = r.child(icons::camera(color));
            if c.last_text.is_empty() { "Photo".to_owned() } else { c.last_text.replace('\n', " ") }
        }
        "sticker" => "Sticker".to_owned(),
        "video" => {
            r = r.child(icons::video(color));
            if c.last_text.is_empty() { "Video".to_owned() } else { c.last_text.replace('\n', " ") }
        }
        "document" => {
            r = r.child(icons::doc(color));
            c.last_text.clone()
        }
        "call" => {
            r = r.child(if c.last_text.to_lowercase().contains("video call") { icons::video(color) } else { icons::phone(color).size(15.0, 15.0) });
            c.last_text.clone()
        }
        "revoked" => {
            return r.child(text("This message was deleted").font(ty::PREVIEW.italic()).color(p.faint).truncate().grow(1.0));
        }
        _ => format::parse(&c.last_text.replace('\n', " "), &Colors { link: color, code_bg: Color::TRANSPARENT }).text,
    };
    r.child(text(body).font(ty::PREVIEW).color(color).truncate().grow(1.0).shrink())
}

/// The row that switches between the chats and the archive, as WhatsApp's "Archived" row does.
fn archive_row(s: &State, p: &Pal) -> El {
    let n = s.chats.iter().filter(|c| c.archived).count();
    if n == 0 && !s.archived_view {
        return el();
    }
    let label = if s.archived_view { "← Back to chats".to_owned() } else { "Archived".to_owned() };
    let mut r = row().key("archived").role("button").label(label.clone()).help(if s.style.is_simple() { "" } else { "Space a" }).w_full().h(44.0).px(14.0).gap(14.0).center_y().radius(10.0)
        .hover_fill(p.hover)
        .child(icons::archive(p.accent))
        .child(text(label).font(ty::NAME).color(p.text).grow(1.0))
        .on_press(|s: &mut State| s.toggle_archived_view());
    if !s.archived_view {
        r = r.child(text(n.to_string()).font(ty::META).color(p.accent));
    }
    r
}

/// The row that switches between the chats and every scheduled message, while there are any.
fn scheduled_row(s: &State, p: &Pal) -> El {
    let n = s.scheduled.len();
    if (n == 0 || s.archived_view) && !s.sched_view {
        return el();
    }
    let alert = s.scheduled.iter().any(|m| m.needs_check());
    let tint = if alert { p.danger } else { p.accent };
    let label = if s.sched_view { "← Back to chats" } else { "Scheduled" };
    let mut r = row().key("scheduled").role("button").label(label).help(if s.style.is_simple() { "" } else { "Space T" }).w_full().h(44.0).px(14.0).gap(14.0).center_y().radius(10.0)
        .hover_fill(p.hover)
        .child(icons::clock(tint))
        .child(text(label).font(ty::NAME).color(p.text).grow(1.0))
        .on_press(|s: &mut State| s.toggle_sched_view());
    if !s.sched_view {
        r = r.child(text(n.to_string()).font(ty::META).color(tint));
    }
    r
}

/// Shows the themes in place of the chats.
fn themes_button(s: &State, p: &Pal) -> El {
    row().key("themes").role("button").label("Themes").help(s.style.tip("Themes", "Space c")).size(32.0, 32.0).radius(16.0).center()
        .hover_fill(p.hover)
        .child(icons::palette(if s.themes.open { p.accent } else { p.muted }))
        .on_press(|s: &mut State, tx: &mut Tx| s.toggle_themes(tx))
}

/// Turns sensor mode on and off.
fn sensor_button(s: &State, p: &Pal) -> El {
    let label = if s.sensor { "Show chats" } else { "Hide chats" };
    row().key("sensor").role("button").label(label).help(s.style.tip(label, "Space s")).size(32.0, 32.0).radius(16.0).center()
        .hover_fill(p.hover)
        .child(icons::eye(if s.sensor { p.accent } else { p.muted }, s.sensor))
        .on_press(|s: &mut State, tx: &mut Tx| s.toggle_sensor(tx))
}

/// The Simple style's menu button, shown while the pointer is over its row or bubble. It opens
/// the right-click menu where it was pressed, and leaves focus where it is.
fn menu_button(key: String, label: &str, fill: Color, p: &Pal, open: impl Fn(&mut State, PointerPress, &mut Tx) + 'static) -> El {
    el().key(key).role("button").label(label.to_owned()).size(26.0, 24.0).radius(8.0).center()
        .fill(fill)
        .hover_fill(fill.mix(p.text, 0.12))
        .group_opacity(0.0, 1.0)
        .child(icons::chevron_down(p.text))
        .on_press(move |s: &mut State, tx: &mut Tx| {
            let at = tx.press_point().map(|e| e.window()).unwrap_or(PointerPress { x: 0.0, y: 0.0 });
            open(s, at, tx);
        })
        .focusable(false)
}

#[cfg(target_os = "macos")]
fn head_button(key: &'static str, label: &str, icon: El, video: bool, p: &Pal) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .help(label)
        .size(36.0, 36.0)
        .radius(18.0)
        .center()
        .hover_fill(p.hover)
        .no_window_drag()
        .child(icon)
        .on_press(move |s: &mut State, tx: &mut Tx| s.call(video, tx))
}

pub fn is_group(jid: &str) -> bool {
    jid.ends_with("@g.us")
}

fn typing_label(name: &str, sensor: bool) -> String {
    if name.is_empty() { "typing…".to_owned() } else { format!("{} is typing…", format::name(name, sensor)) }
}

/// Whether chat `jid` has scheduled messages: `Some(true)` when one needs a look.
fn sched_mark(s: &State, jid: &str) -> Option<bool> {
    let mut mine = s.scheduled.iter().filter(|m| m.jid == jid).peekable();
    mine.peek()?;
    Some(mine.any(|m| m.needs_check()))
}

#[allow(clippy::too_many_arguments)]
fn chat_row(c: &Chat, pos: usize, selected: bool, cursor: bool, typing: Option<&str>, draft: Option<&str>, pic: Option<&rune::Image>, sched: Option<bool>, hidden: bool, sensor: bool, simple: bool, p: &Pal) -> El {
    let pic_ready = pic.is_some_and(rune::Image::is_ready);
    let jid = c.jid.clone();
    memo(
        format!("chat/{}", c.jid),
        ((&c.jid, &c.name, c.last_ts, &c.last_text, &c.last_kind, c.last_from_me, c.last_status, c.unread), (c.pinned, c.marked_unread, &c.last_sender, &c.avatar, pic_ready), (selected, cursor, typing, draft, pos, p.key, hidden, sensor, sched, simple)),
        || {
            let unread = c.unread > 0 || c.marked_unread;
            let name = format::name(&c.name, sensor);
            let stamp = text(fmt::stamp(c.last_ts)).font(ty::META).color(if unread { p.accent } else { p.faint });
            // The menu button takes the time's place under the pointer.
            let stamp = if simple { stamp.group_opacity(1.0, 0.0) } else { stamp };
            let line2 = match (typing, draft) {
                (Some(who), _) => text(typing_label(who, sensor)).font(ty::PREVIEW).color(p.accent).truncate().grow(1.0),
                (None, Some(d)) => row().grow(1.0).shrink().gap(4.0).center_y()
                    .child(text("Draft:").font(ty::PREVIEW).color(p.accent))
                    .child(text(d.replace('\n', " ")).font(ty::PREVIEW).color(p.muted).truncate().grow(1.0).shrink()),
                (None, None) => preview(c, unread, sensor, p),
            };
            let line2 = if hidden { line2.blur(5.0) } else { line2 };
            let mut bottom = row().w_full().gap(6.0).center_y().child(line2);
            if let Some(alert) = sched {
                bottom = bottom.child(icons::clock(if alert { p.danger } else { p.faint }).size(15.0, 15.0));
            }
            if c.pinned {
                bottom = bottom.child(icons::pin(p.faint));
            }
            if c.marked_unread && c.unread == 0 {
                bottom = bottom.child(el().size(18.0, 18.0).radius(9.0).fill(p.accent));
            } else if unread {
                bottom = bottom.child(
                    el().min_w(20.0).h(20.0).px(6.0).radius(10.0).fill(p.accent).center().child(
                        text(if c.unread > 99 { "99+".into() } else { c.unread.to_string() }).font(ty::BADGE).color(p.on_accent),
                    ),
                );
            }
            let fill = if selected { p.selected } else if cursor { p.hover } else { Color::TRANSPARENT };
            // Sensor mode: names and initials stay hidden except on the open, cursor or hovered row.
            let mask = |e: El| if hidden && !selected { e.blur(5.0) } else { e };
            let mut r = row()
                .key(format!("chat/{}", c.jid))
                .role("option")
                .label(name.clone())
                .focus_selected(selected)
                .w_full()
                .h(ROW_H)
                .px(10.0)
                .gap(12.0)
                .center_y()
                .radius(12.0)
                .fill(fill)
                .hover_fill(if selected { p.selected } else { p.hover })
                .child(mask(avatar_pic(pic, &c.jid, &name, 46.0, p.dark)))
                .child(
                    col().grow(1.0).shrink().gap(4.0)
                        .child(
                            row().w_full().gap(8.0).center_y()
                                .child(mask(text(name).font(ty::NAME).color(p.text).truncate().grow(1.0)))
                                .child(stamp),
                        )
                        .child(bottom),
                )
                .on_hover_change({
                    let key = format!("chat/{}", c.jid);
                    move |s: &mut State, on, _: &mut Tx| peek(s, &key, on)
                })
                .on_secondary_press({
                    let jid = jid.clone();
                    move |s: &mut State, press, tx: &mut Tx| crate::menus::chat(s, jid.clone(), pos, press, tx)
                })
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    let name = s.chats.iter().find(|c| c.jid == jid).map(|c| c.name.clone()).unwrap_or_default();
                    s.cursor = pos;
                    s.open_chat(jid.clone(), name, true, tx);
                });
            if cursor {
                r = r.border(1.5, p.accent.alpha(0.7));
            }
            if simple {
                let jid = c.jid.clone();
                r = r.hover_group().child(el().pin(None, Some(9.0), Some(8.0), None).child(menu_button(format!("chat-menu/{jid}"), "Chat menu", Color::TRANSPARENT, p, move |s, at, tx| {
                    crate::menus::chat(s, jid.clone(), pos, at, tx);
                })));
            }
            r
        },
    )
}

fn conversation(s: &State, cx: &mut Cx<State>, p: &Pal) -> El {
    let open = s.open.as_ref().expect("an open chat");
    let trailing = cx.chrome_insets().trailing;
    let name = format::name(&open.name, s.sensor);
    // The number under the name, unless the name is the number.
    let phone = open.jid.strip_suffix("@s.whatsapp.net").map(|u| format!("+{u}")).filter(|ph| format::phone(ph) != format::phone(&open.name)).map(|ph| format::name(&ph, s.sensor));
    let sub = if let Some((who, _)) = s.typing.get(&open.jid) {
        text(typing_label(who, s.sensor)).font(ty::SMALL).color(p.accent)
    } else if is_group(&open.jid) {
        el()
    } else {
        text(phone.unwrap_or_default()).font(ty::SMALL).color(p.faint)
    };
    let header = row()
        .key("chat-head")
        .w_full()
        .h(BAR)
        .pl(18.0)
        .pr(18.0 + trailing)
        .gap(12.0)
        .center_y()
        .fill(p.header)
        .border_sides([0.0, 0.0, 1.0, 0.0], p.line)
        .window_drag()
        .child(avatar_pic(chat_pic(s, &open.jid).filter(|_| s.chat_focused(&open.jid)), &open.jid, &name, 38.0, p.dark))
        .child(col().grow(1.0).shrink().gap(2.0).child(text(name).font(ty::NAME).color(p.text).truncate()).child(sub));
    // Calls run in the official WhatsApp app, which opens a chat by phone number only.
    #[cfg(target_os = "macos")]
    let header = if open.jid.ends_with("@s.whatsapp.net") {
        header.child(head_button("video-call", "Video call", icons::video_call(p.muted), true, p)).child(head_button("voice-call", "Voice call", icons::phone(p.muted), false, p))
    } else {
        header
    };

    let browsing = s.mode == Mode::Normal && s.pane == Pane::Chat;
    let pal = *p;
    // Only the messages in view (plus a margin) are built and laid out, and only their photos
    // are decoded: a long chat costs about what a short one does.
    let mut thread = col()
        .key("thread")
        .w_full()
        .px(56.0)
        .pt(12.0)
        .pb(16.0)
        .growth(rune::GrowthSpec::default())
        .virtual_rows(
            s.messages.len(),
            48.0,
            |s: &State, i| std::borrow::Cow::Owned(s.messages.get(i).map_or_else(|| format!("row/#{i}"), |m| format!("row/{}", m.id))),
            move |s: &State, i| message_row(s, i, &pal),
        )
        .virtual_row_estimates(|s: &State, i| s.messages.get(i).map(estimate))
        .on_visible_rows(|s: &mut State, range| {
            s.msg_range = range;
            s.sync_images();
            false
        });
    if browsing {
        let key = s.msel.and_then(|i| s.messages.get(i)).map(|m| format!("row/{}", m.id));
        thread = thread.reveal_selected(true).virtual_selected_row(key.as_deref());
    }
    if s.messages.is_empty() {
        thread = col().key("thread-empty").w_full().pt(24.0).child(
            row().w_full().justify_center().child(
                text("No messages yet").font(ty::PREVIEW).color(p.muted).px(14.0).py(8.0).radius(10.0).fill(p.chip),
            ),
        );
    }
    let messages = col()
        .key("messages")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::stick_bottom())
        .scroll_edge_fade(16.0)
        .fill(p.panel)
        .child(thread);

    let empty = s.draft.text.trim().is_empty() && s.attachments.is_empty() && s.forward.is_none();
    let typing_mode = s.mode == Mode::Insert && s.pane == Pane::Chat;
    let field = text_input(&s.draft, ty::MSG)
        .key("composer")
        .label("Message")
        .placeholder(if typing_mode || s.style.is_simple() { "Type a message" } else { "Press i to type" }, p.faint)
        .color(p.text)
        .caret_color(p.accent)
        .grow(1.0)
        .shrink()
        .min_h(22.0)
        .max_lines(8)
        .on_edit(|s: &mut State| &mut s.draft)
        .on_input_paste(|s: &mut State, content, tx: &mut Tx| s.paste_into_composer(content, tx))
        .on_submit(|s: &mut State, tx: &mut Tx| if s.scheduling { s.schedule_draft(tx) } else { s.send_draft(tx) })
        .on_input_change(|s: &mut State, _: &mut Tx| {
            s.mention_off = false;
            s.mention_cursor = s.mention_cursor.min(s.mention_matches().len().saturating_sub(1));
        })
        .on_focus_change(|s: &mut State, on, _: &mut Tx| s.field_focus(Pane::Chat, on));
    // While the time picker is open, the send button schedules instead.
    let send = row()
        .key("send")
        .role("button")
        .label(if s.sched_edit.is_some() { "Save" } else if s.scheduling { "Schedule" } else { "Kirim" })
        .disabled(empty)
        .h(COMPOSER_H)
        .min_w(COMPOSER_H)
        .radius(COMPOSER_H / 2.0)
        .center()
        .gap(8.0)
        .fill(if empty { p.field } else { p.accent })
        .press_scale(0.95);
    // Scheduling also needs a time.
    let empty = empty || (s.scheduling && crate::schedule::parse_when(&s.when.text, chrono::Local::now()).is_none());
    let send = send.disabled(empty).fill(if empty { p.field } else { p.accent });
    let fg = if empty { p.faint } else { p.on_accent };
    let send = if s.scheduling {
        send.px(20.0).child(icons::clock(fg)).child(text(if s.sched_edit.is_some() { "Save" } else { "Schedule" }).font(ty::NAME).color(fg))
            .on_press(|s: &mut State, tx: &mut Tx| s.schedule_draft(tx))
    } else {
        send.child(icons::send(fg)).on_press(|s: &mut State, tx: &mut Tx| s.send_draft(tx))
    };
    let mut extra = None;
    if s.editing.is_some() || s.reply.is_some() || s.forward.is_some() {
        let editing = s.editing.is_some();
        let id = s.editing.as_ref().or(s.reply.as_ref());
        let (who, quoted) = match id.and_then(|id| s.messages.iter().find(|m| &m.id == id)) {
            _ if let Some(f) = &s.forward => ("Forward".to_owned(), f.line.clone()),
            Some(m) => {
                let author = if m.sender_name.is_empty() { &open.name } else { &m.sender_name };
                let who = if editing { "Edit message".to_owned() } else if m.from_me { "Replying to yourself".to_owned() } else { format!("Replying to {}", format::name(author, s.sensor)) };
                (who, if m.is_media() && m.text.is_empty() { "Photo".to_owned() } else { m.text.replace('\n', " ") })
            }
            // Further back than the messages loaded, as an agent's draft can be.
            None => ("Replying".to_owned(), "Older message".to_owned()),
        };
        extra = Some(
            row().key("compose-extra").w_full().px(16.0).pt(10.0).gap(10.0).center_y().fill(p.header)
                .child(
                    row().grow(1.0).shrink().radius(8.0).fill(p.field).clip_rounded(8.0)
                        .child(el().w(4.0).h_full().fill(if editing { p.tick_read } else { p.accent }))
                        .child(col().grow(1.0).shrink().px(10.0).py(6.0).gap(1.0)
                            .child(text(who).font(ty::SMALL).color(if editing { p.tick_read } else { p.accent }))
                            .child({
                                let q = text(quoted).font(ty::PREVIEW).color(p.muted).truncate();
                                if s.sensor && !editing { q.blur(5.0) } else { q }
                            })),
                )
                // A scheduled message keeps what it forwards.
                .child(if s.forward.is_some() && s.sched_edit.is_some() { el() } else {
                    row().key("cancel-extra").role("button").label("Batal").h(30.0).px(8.0).gap(6.0).radius(15.0).center_y().hover_fill(p.hover)
                        .child(text("✕").font(ty::NAME).color(p.muted))
                        .on_press(|s: &mut State| {
                            s.cancel_compose();
                        })
                }),
        );
    }
    let composer = row()
        .key("composer-bar")
        .w_full()
        .px(16.0)
        .py(12.0)
        .gap(10.0)
        .items_end()
        .fill(p.header)
        .child(
            row().key("attach").role("button").label("Attach files").help(s.style.tip("Attach files", "Space f")).size(COMPOSER_H, COMPOSER_H).radius(COMPOSER_H / 2.0).center()
                .hover_fill(p.hover)
                .child(icons::clip(p.muted))
                .on_press(|s: &mut State, tx: &mut Tx| s.pick_files(tx)),
        )
        .child(
            row().grow(1.0).shrink().min_h(COMPOSER_H).px(20.0).py(15.0).center_y().radius(COMPOSER_H / 2.0).fill(p.field)
                .border(1.0, if typing_mode { p.accent.alpha(0.5) } else { Color::TRANSPARENT })
                .child(field),
        )
        // While the picker is open the send button says "Schedule", so the clock steps aside.
        .child(if s.scheduling {
            el()
        } else {
            row().key("schedule").role("button").label("Schedule").help(s.style.tip("Schedule", "Space t")).size(COMPOSER_H, COMPOSER_H).radius(COMPOSER_H / 2.0).center()
                .hover_fill(p.hover)
                .child(icons::clock(p.muted))
                .on_press(|s: &mut State, tx: &mut Tx| s.toggle_schedule(tx))
        })
        .child(send);

    col()
        .key("conversation")
        .on_drop_files(|s: &mut State, files: &[std::path::PathBuf], tx: &mut Tx| s.add_files(files, tx))
        .grow(1.0)
        .shrink()
        .h_full()
        .min_h(0.0)
        .child(header)
        .child(messages)
        .child(el().w_full().h(1.0).fill(p.line))
        .child(tag_picker(s, p))
        .child(crate::attach::tray(s, p))
        .child(crate::schedule::strip(s, p))
        .child(extra.unwrap_or_else(el))
        .child(crate::schedule::bar(s, p))
        .child(composer)
}

/// The "@" picker above the composer in a group: who matches what's typed after "@".
fn tag_picker(s: &State, p: &Pal) -> El {
    let matches = s.mention_matches();
    if matches.is_empty() {
        return el();
    }
    let mut list = col().key("tag-picker").role("listbox").label("Tag a member").w_full().px(16.0).pt(8.0).gap(1.0).fill(p.header);
    for (i, m) in matches.iter().enumerate() {
        let on = i == s.mention_cursor;
        let name = format::name(&m.name, s.sensor);
        list = list.child(
            row().key(format!("tag/{}", m.jid)).role("option").w_full().h(40.0).px(10.0).gap(10.0).center_y().radius(8.0)
                .fill(if on { p.selected } else { Color::TRANSPARENT })
                .hover_fill(p.hover)
                .child(avatar_el(&m.jid, &name, 26.0, p.dark))
                .child(text(name).font(ty::BODY).color(p.text).truncate().grow(1.0))
                .on_press(move |s: &mut State| {
                    s.mention_cursor = i;
                    s.pick_mention();
                }),
        );
    }
    list
}

/// Time, "Edited" and delivery ticks, as the corner of a bubble shows them.
fn meta(m: &Msg, color: Color, p: &Pal) -> (El, f32) {
    let mut r = row().gap(4.0).center_y();
    let mut w = 34.0;
    if m.edited {
        r = r.child(text("Edited").font(ty::META).color(color));
        w += 42.0;
    }
    r = r.child(text(fmt::clock(m.ts)).font(ty::META).color(color));
    if m.from_me && !m.is_event() {
        r = r.child(icons::status(m.status, p, color));
        w += 22.0;
    }
    (r, w)
}

/// Message text with WhatsApp formatting and room left after the last line for the time,
/// which sits in the bubble's corner.
fn body_text(m: &Msg, meta_w: f32, p: &Pal) -> El {
    let mut r = format::parse(&m.text, &Colors { link: p.tick_read, code_bg: p.bubble_text.alpha(0.1) });
    for name in &m.mentions {
        let tag = format!("@{name}");
        for (at, _) in r.text.match_indices(&tag) {
            r.spans.push(rune::Span::new(at, at + tag.len()).color(p.tick_read).weight(600.0));
        }
    }
    let end = r.text.len();
    let links: Vec<Link> = r.links.into_iter().map(|at| Link::new(at.clone(), &r.text[at])).collect();
    let body = rich(r.text, r.spans)
        .strikes(r.strikes)
        .font(ty::MSG)
        .color(p.bubble_text)
        // Long links and IDs have nowhere to break: let them break mid-word rather than overflow.
        .wrap_anywhere()
        .selectable(true)
        .inline(end, InlineBox::new(meta_w + 10.0, 12.0), el());
    if links.is_empty() {
        return body;
    }
    links.into_iter().fold(body, El::link).on_link(|s: &mut State, link, tx: &mut Tx| s.open_link(link, tx))
}

/// "2,4 MB" for a file size.
pub fn size_label(bytes: u64) -> String {
    match bytes {
        0 => String::new(),
        b if b < 1 << 20 => format!("{} KB", (b + 1023) / 1024),
        b => format!("{:.1} MB", b as f64 / (1 << 20) as f64),
    }
}

/// Chat `pos` of the list as shown.
///
/// Row callbacks get indexes from the list as last built. When a bridge event shrinks the data,
/// Rune can ask for an index past the end before the list is rebuilt.
fn listed(s: &State, pos: usize) -> Option<&Chat> {
    s.visible().get(pos).and_then(|&i| s.chats.get(i))
}

/// A rough height for a message not yet laid out, so the scroll bar starts close.
fn estimate(m: &Msg) -> f32 {
    let lines = m.text.lines().map(|l| 1 + l.chars().count() / 70).sum::<usize>().max(1) as f32;
    let media = match m.kind.as_str() {
        "image" | "sticker" | "video" => 260.0,
        "document" => 60.0,
        _ => 0.0,
    };
    let quote = if m.quote_id.is_empty() { 0.0 } else { 46.0 };
    18.0 + media + quote + lines * 20.0
}

/// Message `i` of the open chat, with a day separator above it when the day changes.
fn message_row(s: &State, i: usize, p: &Pal) -> El {
    let Some(m) = s.messages.get(i) else { return el() };
    let prev = i.checked_sub(1).and_then(|j| s.messages.get(j));
    let contact = s.open.as_ref().map(|o| o.name.as_str()).unwrap_or_default();
    let day = fmt::day(m.ts);
    // A message arrives complete: a long one must not grow in at the pace of streamed text.
    let mut row_el = col().w_full().arrives_whole();
    if prev.and_then(|q| fmt::day(q.ts)) != day
        && let Some(d) = day
    {
        row_el = row_el.child(
            row().w_full().justify_center().pt(14.0).pb(8.0).child(
                text(fmt::day_label(d)).font(ty::META).color(p.muted).px(12.0).py(5.0).radius(8.0).fill(p.chip).shadow(1.0, 2.0, p.shadow.alpha(0.15)),
            ),
        );
    }
    let joined = prev.is_some_and(|q| q.from_me == m.from_me && q.sender == m.sender && q.kind != "revoked" && m.ts - q.ts < 300 && fmt::day(q.ts) == day);
    let selected = s.mode == Mode::Normal && s.pane == Pane::Chat && s.msel == Some(i);
    let photo = m.image_path().and_then(|path| s.imgs.get(path)).map(|img| (img, img.is_ready()));
    // The selected message shows, so the keyboard can read through a blurred chat.
    let hidden = !selected && !s.revealed(&format!("msg/{}", m.id));
    row_el.child(bubble(m, i, joined, selected, photo, contact, hidden, s.sensor, s.style.is_simple(), p))
}

/// The quoted message at the top of a reply, with a bar in the sender's colour. Pressing it
/// jumps to that message.
fn quote_block(m: &Msg, idx: usize, contact: &str, sensor: bool, p: &Pal) -> El {
    let who = if m.quote_from_me {
        "You".to_owned()
    } else if !m.quote_name.is_empty() {
        format::name(&m.quote_name, sensor)
    } else {
        format::name(contact, sensor)
    };
    let bar = if m.quote_from_me { p.accent } else { p.tick_read };
    row().w_full().min_w(180.0).radius(6.0).fill(p.bubble_text.alpha(0.07)).clip_rounded(6.0)
        .cursor(rune::Cursor::Pointer)
        .on_press(move |s: &mut State, tx: &mut Tx| s.jump_to_quote(idx, tx))
        .child(el().w(4.0).fill(bar).h_full())
        .child(
            col().grow(1.0).shrink().px(8.0).py(5.0).gap(1.0)
                .child(text(who).font(ty::SMALL).color(bar))
                .child(text(m.quote_text.replace('\n', " ")).font(ty::PREVIEW).color(p.bubble_text.alpha(0.7)).truncate()),
        )
}

/// Sensor mode: the pointer over `key` shows it; leaving hides it again.
pub fn peek(s: &mut State, key: &str, on: bool) {
    if !s.sensor {
        return;
    }
    if on {
        s.peek = Some(key.to_owned());
    } else if s.peek.as_deref() == Some(key) {
        s.peek = None;
    }
}

fn bubble(m: &Msg, idx: usize, joined: bool, selected: bool, photo: Option<(&rune::Image, bool)>, contact: &str, hidden: bool, sensor: bool, simple: bool, p: &Pal) -> El {
    let ready = photo.is_some_and(|(_, r)| r);
    memo(
        format!("msg/{}", m.id),
        ((&m.id, &m.text, &m.kind, &m.file, &m.thumb, m.status, m.ts, m.edited, m.from_me), (&m.quote_text, m.quote_from_me, m.forwarded, &m.quote_name, &m.sender_name, &m.mentions), (idx, joined, selected, ready, p.key, contact, hidden, sensor, simple)),
        || {
            let fill = if m.from_me { p.bubble_out } else { p.bubble_in };
            let r = 10.0;
            let corners = match (m.from_me, joined) {
                (true, false) => [r, 3.0, r, r],
                (false, false) => [3.0, r, r, r],
                _ => [r, r, r, r],
            };
            let meta_color = p.bubble_text.alpha(0.55);
            let mut b = col().key(format!("msg/{}", m.id)).max_w_frac(0.7).corners(corners);
            let mut pinned_meta = true;
            let mut head = col().w_full().gap(4.0);
            let mut has_head = false;
            if !m.from_me && !joined && !m.sender_name.is_empty() {
                let (_, name_color) = avatar(&m.sender, p.dark);
                head = head.child(text(format::name(&m.sender_name, sensor)).font(ty::SMALL).color(if p.dark { name_color } else { name_color.mix(Color::BLACK, 0.1) }).truncate());
                has_head = true;
            }
            if m.forwarded {
                head = head.child(text("↪ Forwarded").font(ty::SMALL.italic()).color(p.bubble_text.alpha(0.55)));
                has_head = true;
            }
            if !m.quote_id.is_empty() {
                head = head.child(quote_block(m, idx, contact, sensor, p));
                has_head = true;
            }
            if has_head && m.kind != "sticker" {
                b = b.child(head.px(if m.is_media() { 4.0 } else { 0.0 }).pb(4.0));
            }
            match m.kind.as_str() {
                "image" | "sticker" => {
                    let sticker = m.kind == "sticker";
                    let (w, h) = if sticker {
                        (170.0, 170.0)
                    } else {
                        let (iw, ih) = if m.w > 0 && m.h > 0 { (m.w as f32, m.h as f32) } else { (4.0, 3.0) };
                        let w = PHOTO_W.min(iw.max(180.0));
                        (w, (w * ih / iw).clamp(110.0, 380.0))
                    };
                    let mut pic = el().key(format!("pic/{}", m.id)).size(w, h).radius(if sticker { 0.0 } else { 7.0 }).cursor(rune::Cursor::Pointer);
                    pic = match photo {
                        Some((img, true)) => pic.pixels_fit(img.pixels(), if sticker { SurfaceFit::Fit } else { SurfaceFit::Fill }),
                        _ if sticker => pic,
                        _ => pic.fill(p.bubble_text.alpha(0.08)).center().child(icons::camera(p.bubble_text.alpha(0.4)).size(28.0, 28.0)),
                    };
                    if !sticker && m.file.is_empty() {
                        pic = pic.child(
                            el().pin(Some(8.0), Some(8.0), None, None).child(
                                text("Mengunduh…").font(ty::META).color(Color::WHITE).px(8.0).py(3.0).radius(8.0).fill(Color::srgba(0x0000008c)),
                            ),
                        );
                    }
                    pic = pic.on_press(move |s: &mut State| s.view_photo(idx));
                    if sticker {
                        b = b.child(pic);
                        let (mt, _) = meta(m, p.bubble_text.alpha(0.8), p);
                        b = b.child(row().w_full().justify_end().pt(2.0).child(mt.px(6.0).py(2.0).radius(8.0).fill(p.chip)));
                        pinned_meta = false;
                    } else if m.text.is_empty() {
                        let (mt, _) = meta(m, Color::WHITE, p);
                        b = b.fill(fill).padding(3.0).child(pic.child(
                            el().pin(None, None, Some(6.0), Some(5.0)).child(mt.px(6.0).py(2.0).radius(8.0).fill(Color::srgba(0x00000066))),
                        ));
                        pinned_meta = false;
                    } else {
                        let (_, mw) = meta(m, meta_color, p);
                        // The caption wraps to the photo's width, as WhatsApp's does.
                        b = b.w(w + 6.0).fill(fill).padding(3.0).child(pic).child(el().w_full().px(7.0).pt(5.0).pb(4.0).child(body_text(m, mw, p).w_full()));
                    }
                }
                "video" => {
                    let (iw, ih) = if m.w > 0 && m.h > 0 { (m.w as f32, m.h as f32) } else { (16.0, 9.0) };
                    let (w, h) = (PHOTO_W, (PHOTO_W * ih / iw).clamp(110.0, 380.0));
                    let mut pic = el().key(format!("pic/{}", m.id)).size(w, h).radius(7.0).center().cursor(rune::Cursor::Pointer)
                        .fill(Color::srgb(0x0b0f12));
                    if let Some((img, true)) = photo {
                        pic = pic.pixels_fit(img.pixels(), SurfaceFit::Fill);
                    }
                    let badge = if m.file.is_empty() { format!("↓ {}", size_label(m.size)) } else { "▶".to_owned() };
                    pic = pic
                        .child(text(badge).font(ty::NAME).color(Color::WHITE).px(14.0).py(8.0).radius(18.0).fill(Color::srgba(0x00000099)))
                        .on_press(move |s: &mut State, tx: &mut Tx| s.view_file(idx, tx));
                    if m.text.is_empty() {
                        let (mt, _) = meta(m, Color::WHITE, p);
                        b = b.fill(fill).padding(3.0).child(pic.child(
                            el().pin(None, None, Some(6.0), Some(5.0)).child(mt.px(6.0).py(2.0).radius(8.0).fill(Color::srgba(0x00000066))),
                        ));
                        pinned_meta = false;
                    } else {
                        let (_, mw) = meta(m, meta_color, p);
                        b = b.w(w + 6.0).fill(fill).padding(3.0).child(pic).child(el().w_full().px(7.0).pt(5.0).pb(4.0).child(body_text(m, mw, p).w_full()));
                    }
                }
                "document" => {
                    let ext = std::path::Path::new(&m.text).extension().map(|e| e.to_string_lossy().to_uppercase()).unwrap_or_default();
                    let detail = [size_label(m.size), ext].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
                    let card = row().key(format!("doc/{}", m.id)).w(300.0).max_w_full().px(10.0).py(10.0).gap(10.0).center_y().radius(8.0)
                        .fill(p.bubble_text.alpha(0.07)).cursor(rune::Cursor::Pointer)
                        .child(icons::doc(p.bubble_text.alpha(0.7)).size(28.0, 28.0))
                        .child(col().grow(1.0).shrink().gap(2.0)
                            .child(text(m.text.clone()).font(ty::BODY).color(p.bubble_text).truncate_middle())
                            .child(text(detail).font(ty::META).color(p.bubble_text.alpha(0.55))))
                        .child(text(if m.file.is_empty() { "↓" } else { "" }).font(ty::NAME).color(p.bubble_text.alpha(0.6)))
                        .on_press(move |s: &mut State, tx: &mut Tx| s.view_file(idx, tx));
                    b = b.fill(fill).padding(4.0).child(card);
                    let caption = Msg { text: m.caption.clone(), ..m.clone() };
                    if caption.text.is_empty() {
                        b = b.child(el().h(18.0));
                    } else {
                        let (_, mw) = meta(m, meta_color, p);
                        b = b.child(el().w(300.0).max_w_full().px(6.0).pt(5.0).pb(3.0).child(body_text(&caption, mw, p).w_full()));
                    }
                }
                "call" => {
                    let missed = !m.from_me && m.caption.is_empty();
                    let ink = if missed { p.danger } else { p.bubble_text.alpha(0.7) };
                    let icon = if m.text.to_lowercase().contains("video call") { icons::video_call(ink) } else { icons::phone(ink) };
                    let mut lines = col().grow(1.0).shrink().gap(2.0).child(text(m.text.clone()).font(ty::BODY).color(p.bubble_text));
                    if !m.caption.is_empty() {
                        lines = lines.child(text(m.caption.clone()).font(ty::META).color(p.bubble_text.alpha(0.55)));
                    }
                    let card = row().min_w(240.0).max_w_full().px(10.0).py(9.0).gap(12.0).center_y().radius(8.0).fill(p.bubble_text.alpha(0.07))
                        .child(el().size(36.0, 36.0).radius(18.0).center().fill(p.bubble_text.alpha(0.08)).child(icon))
                        .child(lines);
                    b = b.fill(fill).padding(4.0).child(card).child(el().h(18.0));
                }
                "revoked" => {
                    let (_, mw) = meta(m, meta_color, p);
                    let t = text("This message was deleted").font(ty::MSG.italic()).color(p.bubble_text.alpha(0.6))
                        .inline("This message was deleted".len(), InlineBox::new(mw + 10.0, 12.0), el());
                    b = b.fill(fill).pl(10.0).pr(9.0).pt(6.0).pb(7.0).child(t);
                }
                _ => {
                    let (_, mw) = meta(m, meta_color, p);
                    b = b.fill(fill).pl(10.0).pr(9.0).pt(6.0).pb(7.0).child(body_text(m, mw, p));
                }
            }
            if pinned_meta {
                let (mt, _) = meta(m, meta_color, p);
                b = b.child(el().pin(None, None, Some(8.0), Some(5.0)).child(mt));
            }
            if m.kind != "sticker" {
                b = b.shadow(1.0, 1.5, p.shadow.alpha(0.18));
            }
            if selected {
                b = b.border(2.0, p.accent);
            }
            b = b.on_secondary_press(move |s: &mut State, press, tx: &mut Tx| crate::menus::message(s, idx, press, tx));
            // A call has no actions.
            if simple && m.kind != "call" {
                b = b.hover_group().child(el().pin(None, Some(3.0), Some(3.0), None).child(menu_button(format!("msg-menu/{}", m.id), "Message menu", fill, p, move |s, at, tx| {
                    crate::menus::message(s, idx, at, tx);
                })));
            }
            let key = format!("msg/{}", m.id);
            let b = b.on_hover_change(move |s: &mut State, on, _: &mut Tx| peek(s, &key, on));
            let b = if hidden { b.blur(7.0) } else { b };
            let b = b.transition(Transition::offset(0.0, 8.0)).transition_motion(rune::tok::motion::SNAPPY, rune::tok::motion::SNAPPY);
            let line = row().w_full().pt(if joined { 2.0 } else { 8.0 }).child(b);
            if m.from_me { line.justify_end() } else { line }
        },
    )
}

/// `leading`/`trailing`: room the window's own controls take in the titlebar band.
fn viewer(s: &State, p: &Pal, leading: f32, trailing: f32) -> El {
    let v = s.viewer.as_ref().expect("viewer open");
    let m = &s.messages[v.idx];
    let caption = format::parse(&m.text, &Colors { link: p.tick_read, code_bg: Color::srgba(0xffffff1a) });
    let photo = match &v.image {
        Some(img) if img.is_ready() => el().w_full().grow(1.0).min_h(0.0).pixels_fit(img.pixels(), SurfaceFit::Fit),
        _ => col().w_full().grow(1.0).center().child(text("Loading photo…").font(ty::BODY).color(Color::srgba(0xffffffaa))),
    };
    let who = if m.from_me {
        "You".to_owned()
    } else if !m.sender_name.is_empty() {
        format::name(&m.sender_name, s.sensor)
    } else {
        s.open.as_ref().map(|o| format::name(&o.name, s.sensor)).unwrap_or_default()
    };
    let hint = |key: &str| if s.style.is_simple() { el() } else { kbd_on(key, Color::WHITE) };
    let mut sheet = col()
        .key("viewer")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .fill(Color::srgba(0x070b0ef2))
        .child(
            row().w_full().h(BAR).pl(24.0 + leading).pr(24.0 + trailing).gap(12.0).center_y().window_drag()
                .child(col().grow(1.0).gap(2.0)
                    .child(text(who).font(ty::NAME).color(Color::WHITE))
                    .child(text(format!("{} · {}", fmt::day(m.ts).map(fmt::day_label).unwrap_or_default(), fmt::clock(m.ts))).font(ty::SMALL).color(Color::srgba(0xffffff99))))
                .child(
                    row().key("viewer-prev").role("button").label("Previous photo").h(30.0).px(8.0).gap(6.0).radius(15.0).center_y()
                        .hover_fill(Color::srgba(0xffffff1a)).no_window_drag()
                        .child(text("‹").font(ty::NAME).color(Color::WHITE)).child(hint("h"))
                        .on_press(|s: &mut State| s.step_photo(-1)),
                )
                .child(
                    row().key("viewer-next").role("button").label("Next photo").h(30.0).px(8.0).gap(6.0).radius(15.0).center_y()
                        .hover_fill(Color::srgba(0xffffff1a)).no_window_drag()
                        .child(text("›").font(ty::NAME).color(Color::WHITE)).child(hint("l"))
                        .on_press(|s: &mut State| s.step_photo(1)),
                )
                .child(
                    row().key("viewer-close").role("button").label("Tutup").h(30.0).px(10.0).gap(8.0).radius(15.0).center_y()
                        .fill(Color::srgba(0xffffff14)).hover_fill(Color::srgba(0xffffff26)).no_window_drag()
                        .child(text("Tutup").font(ty::SMALL).color(Color::WHITE)).child(hint("q"))
                        .on_press(|s: &mut State| s.viewer = None),
                ),
        )
        .child(col().w_full().grow(1.0).min_h(0.0).px(40.0).pb(16.0).child(photo));
    if !caption.text.is_empty() {
        sheet = sheet.child(
            row().w_full().justify_center().pb(28.0).px(40.0).child(
                rich(caption.text, caption.spans).strikes(caption.strikes).font(ty::MSG).color(Color::WHITE).wrap_anywhere().max_w(720.0),
            ),
        );
    }
    sheet.transition(Transition::opacity())
}

fn toast(msg: &str, p: &Pal) -> El {
    row()
        .key("toast-host")
        .pin(Some(0.0), None, Some(0.0), Some(28.0))
        .justify_center()
        .child(
            text(msg.to_owned())
                .key("toast")
                .role("status")
                .font(ty::BODY)
                .color(if p.dark { p.text } else { Color::WHITE })
                .px(16.0)
                .py(10.0)
                .radius(12.0)
                .fill(p.toast)
                .shadow(8.0, 24.0, p.shadow)
                .transition(Transition::offset(0.0, 12.0)),
        )
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Btn {
    Primary,
    Secondary,
    Danger,
}

/// A key hint drawn inside a button, in the button's own text colour.
pub fn kbd_on(label: &str, fg: Color) -> El {
    text(label.to_owned()).font(ty::KBD).color(fg.alpha(0.8)).px(5.0).py(1.0).radius(4.0).border(1.0, fg.alpha(0.35))
}

/// A text button, with the key that presses it shown inside.
pub fn button(key: &str, label: &str, hint: Option<&str>, kind: Btn, p: &Pal) -> El {
    let (fill, fg) = match kind {
        Btn::Primary => (p.accent, p.on_accent),
        Btn::Secondary => (p.field, p.text),
        Btn::Danger => (p.danger, Color::WHITE),
    };
    let mut b = row().key(key.to_owned())
        .role("button")
        .label(label.to_owned())
        .focusable(true)
        .h(38.0)
        .pl(16.0)
        .pr(if hint.is_some() { 10.0 } else { 16.0 })
        .gap(10.0)
        .center_y()
        .radius(10.0)
        .fill(fill)
        .press_scale(0.97)
        .focus_ring(2.0, 2.0, p.accent.alpha(0.6))
        .child(text(label.to_owned()).font(ty::NAME).color(fg));
    if let Some(h) = hint {
        b = b.child(kbd_on(h, fg));
    }
    b
}

pub fn qr_code(code: &crate::qr::Qr, size: f32) -> El {
    let w = code.width as f32;
    canvas(rune::Shape::new().view_box(w, w).fill_svg(&code.path, Color::srgb(0x111b21))).size(size, size)
}

