// Syncing one copy with another it always syncs with, such as a device with a server's copy: the
// rules both sides follow, over `Db`'s bookmarks and merges, and the JSON a request and its answer
// travel as.
//
// The asking copy sends what it has changed since its bookmark for the other copy. The answer
// holds what the asking copy lacks and the root it should end up at. The asking copy moves its
// bookmark once it holds the answer. If the two roots then differ, a bookmark claims more than the
// other copy holds, as after an answer that never arrived. Then both send every record once more.
//
//   let asked = device.ask_sync(false)?;                 // on the device
//   let reply = server.answer_sync(&asked.request)?;     // on the server, however the request got there
//   let (changed, synced) = device.finish_sync(&asked, &reply)?;
//
// `Db::sync_with` does all of it for a caller whose way to the other copy is a function.
use serde_json::{Value as Json, json};

use crate::db::{Change, Changed, Db};
use crate::hash::{Hash, hex, parse_hex};
use crate::records;
use crate::{Error, Result};

/// The asking copy's bookmark for the copy that answers.
const BOOKMARK: &str = "server";
/// How many requests `sync_with` makes before leaving the rest to the next sync.
const ROUNDS: usize = 4;

/// What an asking copy sends.
#[derive(Clone, Debug, PartialEq)]
pub struct SyncRequest {
    /// The asking copy's device name, which names its bookmark in the copy that answers.
    pub device: String,
    pub changes: Vec<Change>,
    /// The copies were found to differ, so both send every record: `changes` is all of the device's.
    pub resend: bool,
}

/// What an asking copy is answered with.
#[derive(Clone, Debug, PartialEq)]
pub struct SyncReply {
    pub changes: Vec<Change>,
    /// The answering copy's root once it has merged the request, which the asking copy's must now equal.
    pub root: Option<Hash>,
}

/// A request and the root it was read at, which `finish_sync` needs back.
#[derive(Clone, Debug, PartialEq)]
pub struct Asked {
    pub request: SyncRequest,
    pub root: Option<Hash>,
}

/// How one request and its answer left the asking copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Synced {
    /// It holds the records the other copy held when it answered.
    Same,
    /// It was written to since the request, so its bookmark stayed and its root says nothing yet:
    /// ask again, the same way.
    Written,
    /// A bookmark claims more than the other copy holds: ask again with `resend`. After a request
    /// that was a resend, the two copies do not merge to the same records.
    Differ,
}

fn invalid<T>(message: impl Into<String>) -> Result<T> {
    Err(Error::Invalid(message.into()))
}

fn changes_to_json(changes: &[Change]) -> Json {
    Json::Array(changes.iter().map(Change::to_json).collect())
}

fn changes_from_json(json: &Json, of: &str) -> Result<Vec<Change>> {
    let Json::Array(changes) = &json["changes"] else {
        return invalid(format!("{of} needs an array `changes`"));
    };
    changes.iter().map(Change::from_json).collect()
}

impl Change {
    /// `{ collection, id, record }`, the record in its text encoding.
    pub fn to_json(&self) -> Json {
        json!({ "collection": self.collection, "id": self.id, "record": records::encode(&self.record) })
    }

    pub fn from_json(json: &Json) -> Result<Change> {
        let text = |name: &str| {
            json[name]
                .as_str()
                .ok_or_else(|| Error::Invalid(format!("a change needs a string `{name}`")))
        };
        Ok(Change {
            collection: text("collection")?.into(),
            id: text("id")?.into(),
            // Checked for its one spelling, as every record from another store is.
            record: records::decode(text("record")?)?,
        })
    }
}

impl SyncRequest {
    /// `{ device, changes, resend }`.
    pub fn to_json(&self) -> Json {
        json!({ "device": self.device, "changes": changes_to_json(&self.changes), "resend": self.resend })
    }

    pub fn from_json(json: &Json) -> Result<SyncRequest> {
        let (Some(device), Some(resend)) = (json["device"].as_str(), json["resend"].as_bool()) else {
            return invalid("a sync request needs a string `device` and a boolean `resend`");
        };
        Ok(SyncRequest {
            device: device.into(),
            changes: changes_from_json(json, "a sync request")?,
            resend,
        })
    }
}

impl SyncReply {
    /// `{ changes, root }`, the root as 32 hex characters, left out when the copy holds no records.
    pub fn to_json(&self) -> Json {
        let mut json = json!({ "changes": changes_to_json(&self.changes) });
        if let Some(root) = &self.root {
            json["root"] = hex(root).into();
        }
        json
    }

    pub fn from_json(json: &Json) -> Result<SyncReply> {
        let root = match &json["root"] {
            Json::Null => None,
            Json::String(root) => match parse_hex(root.as_bytes()) {
                Some(root) => Some(root),
                None => return invalid("a sync reply's `root` must be 32 hex characters"),
            },
            _ => return invalid("a sync reply's `root` must be a string"),
        };
        Ok(SyncReply {
            changes: changes_from_json(json, "a sync reply")?,
            root,
        })
    }
}

impl Db {
    /// Answers a request on the copy asked: merges in its changes and returns the ones it lacks.
    ///
    /// It sets the bookmark as it makes the answer. If the answer never arrives, the asking copy
    /// finds at its next sync that its root differs, and asks again with `resend`.
    ///
    /// `request.device` names a bookmark here, and each bookmark takes space in the file. So take
    /// the name from what the server knows of who is asking, not from the request, or check the
    /// request's name against that.
    pub fn answer_sync(&mut self, request: &SyncRequest) -> Result<SyncReply> {
        if request.device.is_empty() {
            return invalid("a sync request must name its device");
        }
        if request.resend {
            self.forget_bookmark(&request.device)?;
        }
        // Read before merging, so the device is not sent back what it just sent. A record both have
        // changed goes as this copy had it, and merges on the device into what it becomes here.
        let changes = self.changes_since_bookmark(&request.device)?;
        self.merge(&request.changes)?;
        self.bookmark(&request.device)?;
        Ok(SyncReply {
            changes,
            root: self.root(),
        })
    }

    /// The request to send the copy this one syncs with: what it has changed since its bookmark
    /// for that copy, or every record with `resend`, which forgets the bookmark.
    pub fn ask_sync(&mut self, resend: bool) -> Result<Asked> {
        if resend {
            self.forget_bookmark(BOOKMARK)?;
        }
        let request = SyncRequest {
            device: self.device().into(),
            changes: self.changes_since_bookmark(BOOKMARK)?,
            resend,
        };
        Ok(Asked {
            request,
            root: self.root(),
        })
    }

    /// Merges in the answer to `asked`, and returns the records it changed here and how the two
    /// copies now stand.
    pub fn finish_sync(&mut self, asked: &Asked, reply: &SyncReply) -> Result<(Vec<Changed>, Synced)> {
        // A bookmark set now would count a record written since the request as sent. Left where it
        // is, the next request sends this one's changes again, and that record with them.
        let written = self.root() != asked.root;
        let changed = self.merge(&reply.changes)?;
        if written {
            return Ok((changed, Synced::Written));
        }
        self.bookmark(BOOKMARK)?;
        let synced = if self.root() == reply.root { Synced::Same } else { Synced::Differ };
        Ok((changed, synced))
    }

    /// Syncs with the copy `exchange` reaches, which takes a request there and brings back that
    /// copy's `answer_sync`. Returns the records the answers changed here, in key order.
    ///
    /// The two copies then hold the same records. The exception is a write to this copy while a
    /// request is out, such as from another thread that shares it. Those writes go with the next sync.
    pub fn sync_with(&mut self, mut exchange: impl FnMut(&SyncRequest) -> Result<SyncReply>) -> Result<Vec<Changed>> {
        let mut all = std::collections::BTreeSet::new();
        let mut resend = false;
        for _ in 0..ROUNDS {
            let asked = self.ask_sync(resend)?;
            let reply = exchange(&asked.request)?;
            let (changed, synced) = self.finish_sync(&asked, &reply)?;
            all.extend(changed);
            match synced {
                Synced::Same => break,
                Synced::Written => {}
                Synced::Differ if resend => return invalid("the two copies still differ after each sent the other every record"),
                Synced::Differ => resend = true,
            }
        }
        Ok(all.into_iter().collect())
    }
}
