//! Pi conversation discovery, rename validation & bridge dispatch, and deterministic
//! handoff copy identity.

use std::time::Duration;

use deckhand_files::transcript::{Harness as TranscriptHarness, parse, pi as pi_transcript};
use deckhand_protocol::{
    activity::ActivityState,
    agent::IntegrationAbility,
    authority::Is,
    caller::Caller,
    command::desk::Done,
    error::{ErrorCode, Refusal},
    id::{AgentId, ConversationId},
    message::{CallWhat, SetTitle},
    text::{Line, Wall},
};
use sha2::{Digest as _, Sha256};

use crate::{
    activity::{self, Title},
    engine::{
        Cx, On, Outcome, Step, Unasked,
        io::{
            Outside,
            files::{Files, Inside, Kind, Last, Reach},
        },
        on,
    },
    harness::{self, Conversation, Found, Which},
    model::{
        Model,
        place::{Place, Words},
    },
    views::See,
};

use super::prompts::linked_with;

/// Maximum length of a Pi conversation title in Unicode scalar values (matches v1 `PI_NAME_MAX`).
pub const PI_NAME_MAX: usize = 80;
/// Maximum bytes read from the start of a Pi transcript file when inspecting its session header.
const HEADER_READ_MAX: usize = 64 << 10;
/// Maximum entries scanned in `<pi_agent_dir>/sessions`.
const SESSIONS_SCAN_MAX: usize = 4096;
/// Bridge timeout for `SetTitle`.
const RENAME_CALL_WAIT: Duration = Duration::from_secs(12);

/// Namespace UUID for deterministic Pi handoff copy IDs (matches v1 `pi_handoff_fork_id`).
const HANDOFF_NAMESPACE: [u8; 16] = [0x3f, 0x81, 0x5c, 0x02, 0x9e, 0x47, 0x4b, 0x6d, 0xa1, 0x58, 0x27, 0xc4, 0x90, 0x1e, 0x6b, 0xd5];

// ---- conversation discovery (`Harness::find`)

/// Looks for Pi conversations under `<home>/sessions` without following symlinks on the
/// `sessions` root or transcript files, reading through the opened-file `Files::chat` boundary,
/// and skipping hidden or secret-named files.
pub(super) fn find_conversations(outside: &mut dyn Outside, home: &Place, which: Which<'_>) -> Found {
    find_conversations_in(outside.files(), home, which)
}

pub(super) fn find_conversations_in(files: &mut dyn Files, home: &Place, which: Which<'_>) -> Found {
    let Some(sessions_dir) = home.inside(TranscriptHarness::Pi.chats_in()) else {
        return Found { them: vec![], whole: Ok(()) };
    };
    // Never follow a symlinked `sessions` root.
    let sessions_real = match files.at(&sessions_dir, Last::Itself) {
        Err(why) if matches!(why.code(), ErrorCode::NotFound | ErrorCode::WrongKind) => return Found { them: vec![], whole: Ok(()) },
        Err(why) => return Found { them: vec![], whole: Err(why) },
        Ok(found) if found.is.as_ref().is_none_or(|it| it.kind != Kind::Folder) => return Found { them: vec![], whole: Ok(()) },
        Ok(found) => found.real,
    };

    let reach = Reach { entries: SESSIONS_SCAN_MAX, depth: 2, enters: &|way| way.text().is_some_and(|w| TranscriptHarness::Pi.enters(w)) };
    let listed = match files.list(&sessions_real, &reach) {
        Ok(listed) => listed,
        Err(why) if matches!(why.code(), ErrorCode::NotFound | ErrorCode::WrongKind) => return Found { them: vec![], whole: Ok(()) },
        Err(why) => return Found { them: vec![], whole: Err(why) },
    };

    let mut whole = if listed.inside == Inside::All { Ok(()) } else { Err(Refusal::new(ErrorCode::NotNow, "Not all of Pi's sessions folder could be read.")) };
    let mut them = Vec::new();
    for entry in listed.entries {
        if entry.is.kind != Kind::File {
            continue;
        }
        let Some(way) = entry.way.text() else {
            continue;
        };
        let Some(named) = TranscriptHarness::Pi.chat_at(way) else {
            continue;
        };
        if named.helper.is_some() {
            continue;
        }
        if let Which::One(wanted) = which
            && named.conversation != wanted.local.as_str()
        {
            continue;
        }
        let Some(file_path) = sessions_real.inside(way) else {
            continue;
        };
        match read_conversation_header(files, &file_path, &sessions_real, &named.conversation) {
            Ok(Some(conv)) => {
                if let Which::One(wanted) = which {
                    if conv.conversation == *wanted {
                        them.push(conv);
                        return Found { them, whole: Ok(()) };
                    }
                } else {
                    them.push(conv);
                }
            }
            Ok(None) => {}
            Err(why) => {
                if whole.is_ok() {
                    whole = Err(why);
                }
            }
        }
    }
    Found { them, whole }
}

fn read_conversation_header(files: &mut dyn Files, file_path: &Place, sessions_root: &Place, fallback_id: &str) -> Result<Option<Conversation>, Refusal> {
    // Open through `Files::chat` so symlink rejection, root containment, and secret filtering
    // are enforced atomically on the opened file handle.
    let mut chat = match files.chat(file_path, sessions_root) {
        Ok(chat) => chat,
        Err(why) if matches!(why.code(), ErrorCode::NotFound | ErrorCode::WrongKind | ErrorCode::NoAccess) => return Ok(None),
        Err(why) => return Err(why),
    };
    let bytes = chat.part(0, HEADER_READ_MAX)?;
    let first_line = bytes.split(|&b| b == b'\n').next().unwrap_or(&[]);
    let first_line = first_line.strip_suffix(b"\r").unwrap_or(first_line);
    let Some(obj) = parse(first_line) else {
        return Ok(None);
    };
    let Some(hdr) = pi_transcript::header(&obj) else {
        return Ok(None);
    };
    let id_str = hdr.id.filter(|s| !s.is_empty()).unwrap_or(fallback_id);
    let Ok(conversation) = ConversationId::named(id_str) else {
        return Ok(None);
    };
    let folder = hdr.folder.and_then(|p| Place::new(p).ok());
    let began = hdr.time.and_then(|ts| ts.parse::<jiff::Timestamp>().ok()).map(|ts| Wall::at(ts.as_millisecond()));
    Ok(Some(Conversation { conversation, folder, began, file: Some(file_path.clone()) }))
}

// ---- Pi conversation rename

/// Validates and trims a Pi conversation title:
/// - trimmed
/// - non-empty
/// - single line, no control characters (`< 0x20`, `0x7f`, `0x80..0xa0`, U+2028, U+2029)
/// - at most `PI_NAME_MAX` (80) Unicode characters
pub fn validate_rename(name: &str) -> Result<Line, Refusal> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(Refusal::new(ErrorCode::BadArguments, "The name is empty."));
    }
    let has_control = trimmed.chars().any(|c| {
        let cp = c as u32;
        cp < 0x20 || cp == 0x7f || (0x80..0xa0).contains(&cp) || cp == 0x2028 || cp == 0x2029
    });
    if has_control {
        return Err(Refusal::new(ErrorCode::BadArguments, "The name must be one line, without control characters."));
    }
    if trimmed.chars().count() > PI_NAME_MAX {
        return Err(Refusal::new(ErrorCode::BadArguments, format!("The name is too long (at most {PI_NAME_MAX} characters).")));
    }
    Line::new(trimmed).map_err(|why| Refusal::new(ErrorCode::BadArguments, why.to_string()))
}

fn is_atlas(model: &Model, agent: AgentId) -> bool {
    let see = See { model, who: &Caller::UserHere {}, client: None };
    matches!(activity::target(&see, agent).is, Is::Agent { atlas: true, .. })
}

/// Whether a Pi agent currently offers live conversation rename:
/// local, running, non-Home/non-Atlas, started with `"pi"`, and bridge-linked with `Rename`.
pub fn is_rename_offered(model: &Model, agent: AgentId) -> bool {
    if agent.machine.is_some() || is_atlas(model, agent) {
        return false;
    }
    if let Some(started) = harness::started(model, agent)
        && (started.harness.as_str() != "pi" || !started.terminal)
    {
        return false;
    }
    let Some(link) = activity::link(model, agent) else {
        return false;
    };
    model.engine.links().find(|(id, _)| **id == link).and_then(|(_, l)| l.integration.as_ref()).is_some_and(|it| it.harness.as_str() == "pi" && it.abilities.contains(&IntegrationAbility::Rename))
}

/// Executes `Do::Rename(title)` over Pi's bridge (`CallWhat::SetTitle`).
/// Updates the agent's title in `activity` **only** when the bridge reports success AND the agent
/// is still in the same conversation.
pub(super) fn act_rename(cx: &mut Cx<'_>, agent: AgentId, title: Line) -> Result<On<()>, Refusal> {
    let clean = validate_rename(title.as_str())?;
    if agent.machine.is_some() || is_atlas(cx.model, agent) {
        return Err(Refusal::new(ErrorCode::Unsupported, "Only a running local non-Home Pi conversation can be renamed."));
    }
    if matches!(cx.caller, Caller::Agent { agent: who, .. } if *who == agent) {
        return Err(Refusal::new(ErrorCode::NotNow, "A caller cannot rename its own tab."));
    }
    if !is_rename_offered(cx.model, agent) {
        return Err(Refusal::new(ErrorCode::NotNow, "This Pi conversation is not open in a running Pi tab here."));
    }
    let link = linked_with(cx.model, agent, IntegrationAbility::Rename, "This Pi integration doesn't support renaming conversations.")?;
    let idle = matches!(activity::does_behind(cx.model, agent, cx.now().wall), Some(ActivityState::Idle(_))) && !activity::asks_there(cx.model, agent);
    if !idle {
        return Err(Refusal::new(ErrorCode::NotNow, "Pi is busy: rename it once it is idle."));
    }

    let (conversation, conv_gen) = super::current_conversation(cx.model, agent);
    let nonce = cx.nonce();
    let key = format!("pi:rename:{agent}:{nonce}");
    cx.begin(on::call(Some(link), CallWhat::SetTitle(SetTitle { title: clean.clone() })), Renamed { agent, conversation, conv_gen, title: clean, key: key.clone() })?;
    Ok(on::end_of::<()>(&key, RENAME_CALL_WAIT))
}

#[derive(Debug, Clone, PartialEq)]
struct Renamed {
    agent: AgentId,
    conversation: Option<ConversationId>,
    conv_gen: u64,
    title: Line,
    key: String,
}
impl Renamed {
    fn same_conversation(&self, model: &Model) -> bool {
        activity::is_there(model, self.agent) && super::current_conversation(model, self.agent) == (self.conversation.clone(), self.conv_gen)
    }
}
impl Step for Renamed {
    type Came = Done;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Done, Refusal>) -> Outcome<Done> {
        let res = if !self.same_conversation(cx.model) {
            Err(Refusal::new(ErrorCode::Cancelled, "The agent switched to another conversation."))
        } else {
            // Critical invariant: update title/listing ONLY when the bridge succeeded for the SAME conversation.
            if came.is_ok() {
                let title = self.title.clone();
                activity::known(cx, self.agent, |its| its.title = Some(Title { text: Words::new(title.as_str()), by_user: true }));
            }
            came.map(|Done {}| ())
        };
        cx.end_of(&self.key, &res);
        Ok(Done {}.into())
    }
}
impl Unasked for Renamed {
    fn still(&self, cx: &Cx<'_>) -> bool {
        self.same_conversation(cx.model)
    }
}

// ---- deterministic handoff copy ID (`pi_handoff_test.odin:411-437`)

/// Computes the deterministic RFC 9562 UUIDv8 (SHA-256) identifier for a Pi conversation copy
/// received from another machine (`header_id`, destination real `cwd`, and copy SHA-256 `digest_hex`).
///
/// Sending the exact same copy to the same destination folder always yields the same ID (so
/// repeated handoffs resume instead of creating duplicate forks), while a later copy with
/// additional lines yields a distinct ID.
pub fn handoff_copy_uuid(header_id: &str, cwd: &str, digest_hex: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(HANDOFF_NAMESPACE);
    hasher.update(header_id.as_bytes());
    hasher.update([0]);
    hasher.update(cwd.as_bytes());
    hasher.update([0]);
    hasher.update(digest_hex.as_bytes());
    let digest = hasher.finalize();

    let mut b = [0_u8; 16];
    b.copy_from_slice(&digest[..16]);
    // RFC 9562 UUIDv8: version = 8 (top 4 bits of byte 6), variant = 10xx (top 2 bits of byte 8).
    b[6] = (b[6] & 0x0f) | 0x80;
    b[8] = (b[8] & 0x3f) | 0x80;

    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7], b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
    )
}

/// Same as [`handoff_copy_uuid`], returning a typed [`ConversationId`].
pub fn handoff_copy_id(header_id: &str, cwd: &str, digest_hex: &str) -> ConversationId {
    let uuid = handoff_copy_uuid(header_id, cwd, digest_hex);
    ConversationId::named(&uuid).expect("UUIDv8 is a valid ConversationId")
}
