//! Sample states for headless renders: `cargo run -- --snap out.png --scene chat`.

use crate::bridge::{Chat, Msg};
use crate::{Conn, Open, State};

pub const SCENES: &[(&str, fn(&mut State))] = &[
    ("login", login),
    ("chats", chats),
    ("chat", chat),
    ("help", help),
    ("new", new_chat),
    ("photo", photo),
    ("group", group),
    ("sensor", sensor),
    ("big", big),
    ("schedule", schedule),
    ("scheduled", scheduled),
    ("scheduled-list", scheduled_list),
    ("schedule-edit", schedule_edit),
    ("forward-pick", forward_pick),
    ("forward", forward),
    ("scheduled-chats", scheduled_chats),
    ("drafted", drafted),
    ("attached", attached),
    ("simple", simple),
    ("simple-chats", simple_chats),
    ("simple-help", simple_help),
    ("themes", themes),
    ("themes-found", themes_found),
    ("ask", ask_chat),
    ("ask-msg", ask_msg),
    ("leader", leader),
    ("found", found),
    ("voice", voice),
    ("peek", peek),
    ("simple-ask", simple_ask),
    ("saved", saved),
    ("gallery", gallery),
    ("followup", followup),
    ("react", react),
    ("motion", motion),
];

/// Everything that moves, caught mid-motion: a flash, a download, a send that waits, someone
/// typing, a search under way and a reconnect.
fn motion(s: &mut State) {
    chat(s);
    s.attachments.clear();
    s.reply = None;
    s.draft.clear();
    s.mode = crate::Mode::Normal;
    let n = s.messages.len();
    s.flash = Some((s.messages[n - 3].id.clone(), std::time::Instant::now()));
    s.downloading.insert("v1".into());
    s.download_since = Some(std::time::Instant::now());
    s.messages[n - 1].status = 0;
    s.messages[n - 1].ts = now();
    let open = s.chats[0].jid.clone();
    s.typing.insert(open, (String::new(), std::time::Instant::now() + std::time::Duration::from_secs(10)));
    s.search.replace_text("invoice");
    s.search_since = Some(std::time::Instant::now());
    s.conn = Conn::Connecting;
    // Half a second into every motion, so each shows mid-way.
    s.epoch = std::time::Instant::now() - std::time::Duration::from_millis(500);
}

/// Reminders on chats and messages, and the reaction choices over the selected message.
fn react(s: &mut State) {
    chat(s);
    let t = now();
    let open = s.chats[0].jid.clone();
    s.attachments.clear();
    s.reply = None;
    s.draft.clear();
    s.mode = crate::Mode::Normal;
    s.pane = crate::Pane::Chat;
    s.msel = Some(s.messages.len() - 1);
    s.pending = "+".into();
    s.local.snooze(&s.chats[3].jid.clone(), t + 3 * 3600);
    s.local.snooze(&s.chats[4].jid.clone(), t - 60);
    let m = &s.messages[s.messages.len() - 2];
    s.local.remind_saved(crate::local::Saved { jid: open, id: m.id.clone(), line: m.line(), ts: m.ts, ..Default::default() }, t + 86_400);
    s.local_rev += 1;
}

/// The saved messages, with picks, a saved mark and a message that can still be taken back.
fn saved(s: &mut State) {
    chat(s);
    s.attachments.clear();
    s.reply = None;
    s.draft.clear();
    let t = now();
    let (jid, name) = (s.open.as_ref().map(|o| o.jid.clone()).unwrap_or_default(), "Alex Morgan".to_owned());
    let n = s.messages.len();
    let keep = |m: &Msg, remind| crate::local::Saved { jid: jid.clone(), id: m.id.clone(), chat: name.clone(), line: m.line(), ts: m.ts, remind };
    s.local.saved = vec![keep(&s.messages[n - 1], Some(t + 3 * 3600)), keep(&s.messages[n - 3], None)];
    s.marks = [s.messages[n - 2].id.clone(), s.messages[n - 3].id.clone()].into();
    s.held = Some((crate::local::Held { jid: jid.clone(), text: "I'll send the summary after lunch".into(), ..Default::default() }, std::time::Instant::now() + std::time::Duration::from_millis(2000)));
    s.local.mentioned.insert(s.chats[1].jid.clone());
    s.local.quiet = Some((0, 24));
    s.local_rev += 1;
    s.shelf = Some(crate::shelf::Shelf::Saved);
    s.pane = crate::Pane::List;
}

/// A chat's gallery of links.
fn gallery(s: &mut State) {
    chat(s);
    let t = now();
    let (jid, name) = (s.open.as_ref().map(|o| o.jid.clone()).unwrap_or_default(), "Alex Morgan".to_owned());
    s.shelf = Some(crate::shelf::Shelf::Gallery { jid, name, part: crate::shelf::Part::Links });
    s.gallery = vec![
        Msg { id: "g1".into(), ts: t - 900, text: "https://github.com/acme/web/pull/53".into(), from_me: true, ..Default::default() },
        Msg { id: "g2".into(), ts: t - 90_000, text: "the doc is here https://docs.example.com/onboarding".into(), ..Default::default() },
        Msg { id: "g3".into(), ts: t - 400_000, text: "https://status.example.com".into(), ..Default::default() },
    ];
    s.pane = crate::Pane::List;
    s.shelf_cursor = 1;
}

/// The overview with a question nobody answered, and the mention filter.
fn followup(s: &mut State) {
    chats(s);
    let t = now();
    let c = &mut s.chats[4];
    c.last_from_me = true;
    c.last_text = "has the invoice been paid?".into();
    c.last_ts = t - 2 * 86_400;
    c.last_status = 3;
    let jid = s.chats[1].jid.clone();
    s.local.mentioned.insert(jid);
    s.chats_rev += 1;
    s.local_rev += 1;
}

/// A group looked at without being read.
fn peek(s: &mut State) {
    group(s);
    s.peeking = true;
    s.draft.clear();
    s.mode = crate::Mode::Normal;
    s.msel = Some(s.messages.len() - 1);
    s.unread_mark = s.messages.last().map(|m| (m.id.clone(), 1));
}

/// The Simple style with a question in a chat's row and a saved reply offered.
fn simple_ask(s: &mut State) {
    voice(s);
    s.style = crate::simple::Style::Simple;
    s.msel = None;
    let c = &s.chats[3];
    s.ask = Some(crate::ask::Ask { what: crate::ask::What::ClearChat, jid: c.jid.clone(), id: String::new(), name: c.name.clone(), in_chat: false, more: Vec::new() });
    s.local.snippets.insert("pagi".into(), "pagi mas, izin update progress ya".into());
    s.draft.replace_text("/pa");
    s.mode = crate::Mode::Insert;
    s.pane = crate::Pane::Chat;
}

/// A search that found a contact and messages.
fn found(s: &mut State) {
    chats(s);
    s.search.replace_text("report");
    s.contacts = vec![crate::bridge::Member { jid: "628125550199@s.whatsapp.net".into(), name: "Reporting Desk".into() }];
    let hit = |i: usize, text: &str, ts: i64| crate::bridge::Hit { jid: s.chats[i].jid.clone(), name: s.chats[i].name.clone(), msg: Msg { id: format!("h{i}"), ts, text: text.into(), ..Default::default() } };
    let t = now();
    s.scene_hits("report", vec![hit(0, "I'll update the report too", t - 600), hit(2, "sure, I'll send this week's report tomorrow", t - 90_000)]);
    s.pane = crate::Pane::List;
    s.cursor = 1;
}

/// A chat with voice messages and the marks Keely keeps for itself.
fn voice(s: &mut State) {
    chat(s);
    s.attachments.clear();
    s.reply = None;
    s.draft.clear();
    let t = now();
    s.messages.push(Msg { id: "a1".into(), ts: t - 60, kind: "audio".into(), text: "[Voice message]".into(), caption: "0:42".into(), size: 61_000, file: "/tmp/x.ogg".into(), ..Default::default() });
    s.messages.push(Msg { id: "a2".into(), from_me: true, ts: t - 30, kind: "audio".into(), text: "[Voice message]".into(), caption: "1:05".into(), size: 98_000, status: 3, ..Default::default() });
    s.msel = Some(s.messages.len() - 1);
    let n = s.messages.len();
    s.messages[n - 3].reactions = vec![crate::bridge::Reaction { emoji: "👍".into(), n: 2, mine: true }, crate::bridge::Reaction { emoji: "🙏".into(), n: 1, mine: false }];
    s.unread_mark = Some(("a1".into(), 1));
    s.local.toggle_mute(&s.chats[1].jid.clone());
    s.chats[3].needs_reply = true;
    s.local.snooze(&s.chats[4].jid.clone(), t + 7200);
    s.local_rev += 1;
}

/// The question before a chat is deleted, in the sidebar.
fn ask_chat(s: &mut State) {
    chat(s);
    s.pane = crate::Pane::List;
    let c = &s.chats[2];
    s.cursor = 2;
    s.ask = Some(crate::ask::Ask { what: crate::ask::What::DeleteChat, jid: c.jid.clone(), id: String::new(), name: c.name.clone(), in_chat: false, more: Vec::new() });
}

/// The question before a message is deleted, above the composer.
fn ask_msg(s: &mut State) {
    simple(s);
    let id = s.messages.last().map(|m| m.id.clone()).unwrap_or_default();
    s.ask = Some(crate::ask::Ask { what: crate::ask::What::DeleteMsg { everyone: true }, jid: "x".into(), id, name: String::new(), in_chat: true, more: Vec::new() });
}

/// The panel of what can follow Space.
fn leader(s: &mut State) {
    chat(s);
    s.pending = " ".into();
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// The open chat in the Simple keyboard style.
fn simple(s: &mut State) {
    chat(s);
    s.style = crate::simple::Style::Simple;
    s.attachments.clear();
    s.reply = None;
    s.draft.clear();
    s.msel = None;
}

fn simple_chats(s: &mut State) {
    chats(s);
    s.style = crate::simple::Style::Simple;
}

fn simple_help(s: &mut State) {
    simple(s);
    s.help_view = true;
}

/// The theme list, with the themes in the file `KEELY_THEMES` names. `KEELY_THEME` is in use.
fn themes(s: &mut State) {
    simple(s);
    let all = std::env::var("KEELY_THEMES").ok().and_then(|f| std::fs::read_to_string(f).ok());
    s.scene_themes(all.and_then(|f| serde_json::from_str(&f).ok()).unwrap_or_default(), std::env::var("KEELY_THEME").ok());
    s.themes.open = true;
}

fn themes_found(s: &mut State) {
    themes(s);
    let found = [("dracula-theme.theme-dracula", "Dracula Theme Official"), ("Dracula-2.dracula-2", "Dracula Remastered"), ("PROxZIMA.sweetdracula", "Sweet Dracula")];
    s.scene_found("dracula", found.map(|(id, name)| crate::themes::Found { id: id.into(), name: name.into(), publisher: id.split('.').next().unwrap_or_default().into() }).into());
}

/// Files waiting to be sent: those in `KEELY_SCENE_FILES`, as a `PATH`-like list.
fn attached(s: &mut State) {
    chat(s);
    s.reply = None;
    if let Some(files) = std::env::var_os("KEELY_SCENE_FILES") {
        s.attachments = std::env::split_paths(&files).collect();
    }
}

/// A reply an agent drafted for a chat that isn't open.
fn drafted(s: &mut State) {
    chats(s);
    let jid = s.chats[0].jid.clone();
    let text = "sure, I'll check it this afternoon\nwill share the link".into();
    s.drafts.insert(jid, crate::composer::Composer { text, ..Default::default() });
}

fn login(s: &mut State) {
    s.conn = Conn::Qr(crate::qr::Qr::encode("2@sample-qr-code-for-layout,abcdefghijklmnopqrstuvwxyz0123456789,ABCDEFGHIJ").unwrap());
}

fn chats(s: &mut State) {
    let t = now();
    s.conn = Conn::Ready;
    s.linked = true;
    let rows = [
        ("Alex Morgan", "ok, I'll take a look first", false, 2, 120),
        ("Daniel Reyes", "You: got it, thanks for the update", true, 0, 3_600),
        ("Priya Shah", "don't forget the 3pm meeting", false, 0, 7_200),
        ("Leo", "[Photo]last night's deploy", false, 5, 90_000),
        ("Emma Clarke", "sure, thank you", false, 0, 180_000),
        ("+1 555-0100", "You: hi, who is this?", true, 0, 400_000),
        ("Noah Kim", "I shared the link by email", false, 0, 900_000),
    ];
    s.chats = rows
        .iter()
        .enumerate()
        .map(|(i, (name, text, mine, unread, ago))| Chat {
            jid: format!("62812000000{i}@s.whatsapp.net"),
            name: (*name).into(),
            last_ts: t - ago,
            last_text: text.trim_start_matches("You: ").trim_start_matches("[Photo]").into(),
            last_from_me: *mine,
            unread: *unread,
            last_status: if *mine { 3 } else { 0 },
            last_kind: if text.starts_with("[Photo]") { "image".into() } else { String::new() },
            ..Default::default()
        })
        .collect();
    s.chats.insert(1, Chat {
        jid: "120363000000000001@g.us".into(),
        name: "Platform Team".into(),
        last_ts: t - 300,
        last_text: "let's sync this afternoon".into(),
        last_sender: "Olivia".into(),
        unread: 3,
        ..Default::default()
    });
    s.chats[2].pinned = true;
    if let Ok(img) = std::env::var("KEELY_SCENE_IMG") {
        s.chats[0].avatar = img.clone();
        s.chats[3].avatar = img;
    }
    s.chats[4].archived = true;
    s.chats[2].marked_unread = true;
}

/// The open chat with sensor mode on and the list cursor on it.
fn sensor(s: &mut State) {
    chat(s);
    s.sensor = true;
    s.pane = crate::Pane::List;
    s.cursor = 0;
}

fn chat(s: &mut State) {
    chats(s);
    let t = now();
    let c = &s.chats[0];
    s.open = Some(Open { jid: c.jid.clone(), name: c.name.clone() });
    s.chats[0].unread = 0;
    let msgs = [
        (false, "morning, is yesterday's build *ok*?", 90_000, 3),
        (true, "morning Alex", 89_000, 3),
        (true, "all good, it's on _staging_. check https://staging.example.com", 88_950, 3),
        (false, "great 👍", 88_000, 3),
        (false, "can we meet briefly this afternoon? I'd like to go over the new login flow, QA has a few notes", 3_000, 3),
        (true, "```\nServer         Host            PHP\nweb-prod       192.0.2.10      8.2.35\napi-prod       198.51.100.7    8.2.35\n```\nhere's the server list", 2_400, 3),
        (false, "is `Billing (BE)` on the ~old server~?", 2_000, 3),
        (false, "", 1_000, 3),
        (true, "https://monitor.example.com/app/threat-hunting#/overview/?tab=general&_a=(filters:!(('$state':(store:appState),meta:(alias:'-%20Level%2012%20or%20above%20alerts',value:'%7B%22bool%22:%7B%22must%22:%5B%5D,%22filter%22:%5B%7B%22bool%22:%7B%22should%22:%5B%7B%22range%22:%7B%22rule.level%22:%7B%22gte%22:12%7D%7D%7D%5D%7D%7D%5D%7D%7D'))))", 130, 2),
        (true, "I'll update the report too", 60, 0),
    ];
    s.messages = msgs
        .iter()
        .enumerate()
        .map(|(i, (mine, text, ago, status))| Msg { id: format!("m{i}"), from_me: *mine, ts: t - ago, text: (*text).into(), status: *status, ..Default::default() })
        .collect();
    let n = s.messages.len();
    s.messages.insert(n - 2, Msg { id: "v1".into(), ts: t - 400, kind: "video".into(), text: "demo recording".into(), w: 1280, h: 720, size: 18_400_000, status: 3, ..Default::default() });
    s.messages.insert(n - 1, Msg { id: "d1".into(), from_me: true, ts: t - 300, kind: "document".into(), text: "Server quote 2026.pdf".into(), caption: "here's the quote".into(), size: 482_000, status: 3, file: "/tmp/x.pdf".into(), ..Default::default() });
    s.attachments = vec!["/etc/hosts".into(), "/etc/shells".into()];
    s.messages[6].edited = true;
    s.messages[6].quote_id = "m5".into();
    s.messages[6].quote_text = "here's the server list".into();
    s.messages[6].quote_from_me = true;
    s.messages[8].forwarded = true;
    s.reply = Some("m4".into());
    s.messages[7].kind = "revoked".into();
    s.messages.insert(5, Msg { id: "call-1".into(), ts: t - 2_900, kind: "call".into(), text: "Missed voice call".into(), status: 3, ..Default::default() });
    s.messages.insert(6, Msg { id: "call-2".into(), from_me: true, ts: t - 2_800, kind: "call".into(), text: "Video call".into(), caption: "4:12".into(), status: 3, ..Default::default() });
    if let Ok(img) = std::env::var("KEELY_SCENE_IMG") {
        s.messages.insert(4, Msg { id: "p1".into(), ts: t - 3_100, text: "Morning! Here's the *email*".into(), kind: "image".into(), w: 1600, h: 900, file: img.clone(), ..Default::default() });
        s.messages.insert(5, Msg { id: "p2".into(), from_me: true, ts: t - 3_050, kind: "image".into(), w: 900, h: 1200, file: img, status: 3, ..Default::default() });
    }
    s.draft.replace_text("ok, sounds good");
    s.pane = crate::Pane::Chat;
    s.msel = Some(s.messages.len() - 3);
}

fn help(s: &mut State) {
    chat(s);
    s.help_view = true;
}

fn new_chat(s: &mut State) {
    chats(s);
    s.search.replace_text("+62 812 5550 142");
}

fn photo(s: &mut State) {
    chat(s);
    s.view_photo(4);
}

fn group(s: &mut State) {
    chats(s);
    let t = now();
    let c = &s.chats[1];
    s.open = Some(Open { jid: c.jid.clone(), name: c.name.clone() });
    s.chats[1].unread = 0;
    let m = |i: usize, sender: &str, text: &str, ago: i64| Msg {
        id: format!("g{i}"),
        ts: t - ago,
        text: text.into(),
        status: 3,
        sender: if sender.is_empty() { String::new() } else { format!("62811{i}@s.whatsapp.net") },
        sender_name: sender.into(),
        from_me: sender.is_empty(),
        ..Default::default()
    };
    s.messages = vec![
        m(0, "Olivia", "morning team, how's the *web-prod* deploy?", 3_600),
        m(1, "Olivia", "please check the PHP version too", 3_550),
        m(2, "Grace", "all good, it's on 8.2.35 now", 3_000),
        m(3, "", "noted, thanks Grace", 2_900),
        m(4, "Ethan", "@Jordan Lee let's sync this afternoon", 300),
    ];
    s.messages[3].status = 2;
    s.messages[4].mentions = vec!["Jordan Lee".into()];
    let jid = s.open.as_ref().unwrap().jid.clone();
    s.members.insert(jid, ["Olivia", "Grace", "Ethan", "Mason"].iter().enumerate()
        .map(|(i, n)| crate::bridge::Member { jid: format!("62899{i}@s.whatsapp.net"), name: (*n).into() }).collect());
    s.draft.replace_text("ok @ma");
    s.draft.set_caret(6);
    s.mode = crate::Mode::Insert;
    s.pane = crate::Pane::Chat;
    s.messages[4].quote_id = "g3".into();
    s.messages[4].quote_text = "noted, thanks Grace".into();
    s.messages[4].quote_from_me = true;
    s.typing.insert(s.open.as_ref().unwrap().jid.clone(), ("Grace".into(), std::time::Instant::now() + std::time::Duration::from_secs(3600)));
    s.pane = crate::Pane::Chat;
    // With a sample picture: people's faces beside their messages, and photos in a narrow window.
    if let Ok(img) = std::env::var("KEELY_SCENE_IMG") {
        for i in [0, 2] {
            s.faces.insert(s.messages[i].sender.clone(), img.clone());
        }
        let grace = s.messages[2].clone();
        let photo = |id: &str, text: &str| Msg { id: id.into(), kind: "image".into(), w: 1600, h: 900, file: img.clone(), text: text.into(), ..grace.clone() };
        s.messages.insert(3, photo("g2b", "the dashboard after the deploy"));
        s.messages.insert(3, photo("g2a", ""));
    }
}

/// A heavy account: many chats and a long chat with photos, for measuring.
fn big(s: &mut State) {
    chats(s);
    let t = now();
    s.chats = (0..1500)
        .map(|i| Chat {
            jid: format!("6281{i:08}@s.whatsapp.net"),
            name: format!("Contact {i}"),
            last_ts: t - i as i64 * 60,
            last_text: "a last message long enough to be cut off in the list".into(),
            unread: (i % 7 == 0) as u32,
            ..Default::default()
        })
        .collect();
    let c = &s.chats[0];
    s.open = Some(Open { jid: c.jid.clone(), name: c.name.clone() });
    let img = std::env::var("KEELY_SCENE_IMG").ok();
    s.messages = (0..500)
        .map(|i| Msg {
            id: format!("b{i}"),
            from_me: i % 3 == 0,
            ts: t - (500 - i) as i64 * 90,
            text: format!("message {i} with *bold* and _italic_ and a little more text so it wraps to the next line"),
            status: 3,
            kind: if i % 12 == 0 && img.is_some() { "image".into() } else { String::new() },
            file: if i % 12 == 0 { img.clone().unwrap_or_default() } else { String::new() },
            w: 1200,
            h: 800,
            ..Default::default()
        })
        .collect();
    // A short cached chat next door: switching to it shrinks the open thread under a pending scroll.
    let short = (0..3).map(|i| Msg { id: format!("c{i}"), ts: t - 60 + i, text: format!("short message {i}"), status: 3, ..Default::default() }).collect();
    s.msg_cache.put(s.chats[1].jid.clone(), short);
    s.pane = crate::Pane::Chat;
}

/// A chat with plain text in the draft, ready to schedule.
fn sched_chat(s: &mut State) {
    chat(s);
    s.attachments.clear();
    s.reply = None;
    s.draft.replace_text("morning Alex, don't forget the 10am meeting");
}

fn sched_items(s: &mut State) {
    let t = now();
    let item = |id: &str, chat: usize, text: &str, at: i64, state: &str| crate::bridge::Scheduled {
        id: id.into(),
        jid: s.chats[chat].jid.clone(),
        text: text.into(),
        at,
        state: state.into(),
        ..Default::default()
    };
    s.scheduled = vec![
        item("s0", 0, "morning, I checked yesterday's build", t - 3 * 3_600, "missed"),
        crate::bridge::Scheduled { files: vec!["/etc/hosts".into(), "/etc/shells".into()], ..item("s1", 0, "morning Alex, here's this week's report", t + 18 * 3_600, "waiting") },
        item("s2", 2, "sure, I'll send this week's report tomorrow", t + 26 * 3_600, "waiting"),
        item("s3", 4, "Priya's birthday, wishes from the team", t + 4 * 86_400, "waiting"),
    ];
}

/// The time picker over the draft.
fn schedule(s: &mut State) {
    sched_chat(s);
    s.when.replace_text("tomorrow 8");
    s.scheduling = true;
}

/// The open chat with its scheduled messages above the composer.
fn scheduled(s: &mut State) {
    sched_chat(s);
    s.draft.clear();
    sched_items(s);
}

/// Every scheduled message.
fn scheduled_list(s: &mut State) {
    scheduled(s);
    s.sched_cursor = 1;
    s.sched_view = true;
    s.pane = crate::Pane::List;
}

/// A scheduled message with files, open for editing.
fn schedule_edit(s: &mut State) {
    scheduled(s);
    s.scene_edit("s1");
}

fn held() -> crate::composer::Forward {
    crate::composer::Forward { from: String::new(), id: "m4".into(), line: "Server quote 2026.pdf".into(), more: Vec::new() }
}

/// A message waiting for the chat to forward it to.
fn forward_pick(s: &mut State) {
    chat(s);
    s.attachments.clear();
    s.reply = None;
    s.picking = Some(held());
    s.mode = crate::Mode::Insert;
    s.pane = crate::Pane::List;
}

/// A forward in the composer, with the text that follows it, being scheduled.
fn forward(s: &mut State) {
    schedule(s);
    s.forward = Some(held());
}

/// The chat list with scheduled messages in three chats, none open.
fn scheduled_chats(s: &mut State) {
    chats(s);
    sched_items(s);
}
