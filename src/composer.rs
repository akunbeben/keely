//! An unsent message: what a chat's composer holds. Each chat keeps its own while another is
//! open, and AI agents read and write them through the bridge.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;

use rune::Tx;

use crate::bridge::{Command, DraftAnswer, DraftReq, Member};
use crate::{State, format};

/// A message to forward, picked in chat `from`.
#[derive(Clone, Debug, PartialEq)]
pub struct Forward {
    pub from: String,
    pub id: String,
    /// What it holds, in one line.
    pub line: String,
    /// More messages of the same chat to forward with it, in their order.
    pub more: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Composer {
    pub text: String,
    pub files: Vec<PathBuf>,
    /// The message it replies to.
    pub reply: Option<String>,
    /// The message it forwards. The text then follows it, as a reply that quotes it; files and
    /// another reply can't.
    pub forward: Option<Forward>,
    /// People tagged in the text.
    pub tagged: Vec<Member>,
}

impl Composer {
    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty() && self.files.is_empty() && self.reply.is_none() && self.forward.is_none()
    }

    /// One line for the chat list: the text, else the first file's name or what it forwards.
    pub fn preview(&self) -> Option<&str> {
        let text = self.text.trim();
        match (text.is_empty(), self.files.first(), &self.forward) {
            (false, ..) => Some(text),
            (_, Some(f), _) => f.file_name()?.to_str(),
            (.., f) => f.as_ref().map(|f| f.line.as_str()),
        }
    }

    /// Names this exact content, so an agent replaces only what it has read.
    fn rev(&self) -> String {
        let mut h = DefaultHasher::new();
        (&self.text, &self.files, &self.reply).hash(&mut h);
        format!("{:016x}", h.finish())
    }

    /// The composer after an agent's request, or why it stays as it is.
    fn apply(&self, req: &DraftReq) -> Result<Composer, String> {
        let reply = Some(req.reply.clone()).filter(|r| !r.is_empty());
        let files = req.files.iter().map(PathBuf::from);
        match req.op.as_str() {
            "read" => Ok(self.clone()),
            _ if self.forward.is_some() => Err("The composer holds a message the user is forwarding. Nothing was drafted: ask them to send or cancel it, then try again".into()),
            "replace" if req.rev != self.rev() => Err("The composer changed since you read it. Read it again with read_draft before replacing it".into()),
            "replace" => Ok(Composer { text: req.text.clone(), files: files.collect(), reply, ..Default::default() }),
            "add" => {
                if reply.is_some() && self.reply.is_some() && reply != self.reply {
                    return Err("The composer already replies to another message. Read it with read_draft, then replace it with replace_rev".into());
                }
                let mut next = self.clone();
                next.reply = reply.or(next.reply);
                if next.text.trim().is_empty() {
                    next.text.clone_from(&req.text);
                } else if !req.text.is_empty() {
                    next.text = format!("{}\n\n{}", next.text.trim_end(), req.text);
                }
                for f in files {
                    if !next.files.contains(&f) {
                        next.files.push(f);
                    }
                }
                Ok(next)
            }
            op => Err(format!("unknown draft operation {op:?}")),
        }
    }
}

impl State {
    /// What the open chat's composer holds.
    fn composer(&self) -> Composer {
        Composer { text: self.draft.text.clone(), files: self.attachments.clone(), reply: self.reply.clone(), forward: self.forward.clone(), tagged: self.tagged.clone() }
    }

    /// Empties the composer and returns what it held. The text of a sent message being edited is
    /// dropped: it isn't a draft.
    pub fn take_composer(&mut self) -> Composer {
        if self.editing.take().is_some() {
            self.draft.clear();
        }
        let held = self.composer();
        self.restore_composer(Composer::default());
        held
    }

    pub fn restore_composer(&mut self, c: Composer) {
        let end = c.text.len();
        self.draft.replace_text(c.text);
        self.draft.set_caret(end);
        self.attachments = c.files;
        self.reply = c.reply;
        self.forward = c.forward;
        self.tagged = c.tagged;
    }

    /// Keeps a chat's unsent message until it opens again.
    pub fn keep_draft(&mut self, jid: String, c: Composer) {
        if c.is_empty() {
            self.drafts.remove(&jid);
        } else {
            self.drafts.insert(jid, c);
        }
    }

    /// Runs an agent's draft request and tells the bridge how it went.
    pub fn agent_draft(&mut self, req: DraftReq, tx: &mut Tx) {
        let draft = match self.try_draft(&req, tx) {
            Ok(c) => DraftAnswer {
                rev: c.rev(),
                text: c.text,
                reply: c.reply.unwrap_or_default(),
                files: c.files.iter().map(|f| f.to_string_lossy().into_owned()).collect(),
                error: String::new(),
            },
            Err(error) => DraftAnswer { error, ..Default::default() },
        };
        self.send_cmd(Command::DraftDone { id: req.id, draft });
    }

    fn try_draft(&mut self, req: &DraftReq, tx: &mut Tx) -> Result<Composer, String> {
        let open = self.is_open(&req.jid);
        // The composer holds a message being edited: a draft would mix into it.
        if open && (self.editing.is_some() || self.sched_edit.is_some()) {
            if req.op != "read" {
                self.notify("AI draft not added. Finish editing first", tx);
            }
            return Err("The user is editing another message in this chat's composer. Nothing was drafted: ask them to finish, then try again".into());
        }
        let cur = if open { self.composer() } else { self.drafts.get(&req.jid).cloned().unwrap_or_default() };
        let next = cur.apply(req)?;
        if next == cur {
            return Ok(next);
        }
        if open {
            self.restore_composer(next.clone());
            return Ok(next);
        }
        if !next.is_empty() {
            let name = match self.chats.iter().find(|c| c.jid == req.jid) {
                Some(c) => format::name(&c.name, self.sensor),
                None => format::name(&format!("+{}", req.jid.split('@').next().unwrap_or_default()), self.sensor),
            };
            self.notify(format!("New draft for {name}"), tx);
        }
        self.keep_draft(req.jid.clone(), next.clone());
        Ok(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(op: &str, text: &str, reply: &str, files: &[&str], rev: &str) -> DraftReq {
        DraftReq { op: op.into(), text: text.into(), reply: reply.into(), files: files.iter().map(|f| (*f).into()).collect(), rev: rev.into(), ..Default::default() }
    }

    #[test]
    fn adds_below_what_is_there() {
        let cur = Composer { text: "halo\n".into(), files: vec!["/a".into()], ..Default::default() };
        let next = cur.apply(&req("add", "lagi", "m1", &["/a", "/b"], "")).unwrap();
        assert_eq!(next.text, "halo\n\nlagi");
        assert_eq!(next.files, [PathBuf::from("/a"), "/b".into()]);
        assert_eq!(next.reply.as_deref(), Some("m1"));
        assert!(next.apply(&req("add", "x", "m2", &[], "")).is_err(), "a second reply target would replace the first");
    }

    #[test]
    fn replaces_only_what_was_read() {
        let cur = Composer { text: "lama".into(), reply: Some("m1".into()), ..Default::default() };
        let typed = Composer { text: "lama, dan".into(), ..cur.clone() };
        assert!(typed.apply(&req("replace", "baru", "", &[], &cur.rev())).is_err(), "the user typed since");
        let next = cur.apply(&req("replace", "baru", "", &[], &cur.rev())).unwrap();
        assert_eq!(next, Composer { text: "baru".into(), ..Default::default() });
        assert!(next.apply(&req("replace", "", "", &[], &next.rev())).unwrap().is_empty());
    }
}
