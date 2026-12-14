//! Small in-memory caches that keep the UI quick without holding much.

use std::collections::VecDeque;

use crate::bridge::Msg;

/// The messages of the last few chats left, so going back shows them at once while the bridge
/// sends a fresh copy. Bounded by chats, not bytes: each holds at most the bridge's 500.
pub struct MsgCache {
    chats: VecDeque<(String, Vec<Msg>)>,
    cap: usize,
}

impl MsgCache {
    pub fn new(cap: usize) -> Self {
        Self { chats: VecDeque::with_capacity(cap), cap }
    }

    pub fn put(&mut self, jid: String, msgs: Vec<Msg>) {
        self.chats.retain(|(j, _)| *j != jid);
        if msgs.is_empty() {
            return;
        }
        if self.chats.len() == self.cap {
            self.chats.pop_back();
        }
        self.chats.push_front((jid, msgs));
    }

    pub fn take(&mut self, jid: &str) -> Option<Vec<Msg>> {
        let i = self.chats.iter().position(|(j, _)| j == jid)?;
        self.chats.remove(i).map(|(_, m)| m)
    }

    pub fn get_mut(&mut self, jid: &str) -> Option<&mut Vec<Msg>> {
        self.chats.iter_mut().find(|(j, _)| j == jid).map(|(_, m)| m)
    }

    pub fn clear(&mut self) {
        self.chats.clear();
    }

    /// Every photo path the cached chats show, to keep their decoded images alive.
    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.chats.iter().flat_map(|(_, ms)| ms.iter().rev().filter_map(Msg::image_path))
    }
}

/// Applies a new or changed message to a message list.
pub fn upsert(msgs: &mut Vec<Msg>, msg: Msg) -> bool {
    match msgs.iter_mut().rev().find(|m| m.id == msg.id) {
        Some(m) => {
            *m = msg;
            false
        }
        None => {
            msgs.push(msg);
            true
        }
    }
}
