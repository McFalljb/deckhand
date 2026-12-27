//! Sign-in discovery and guards belong to harness. Publish only accounts still on its list.

use crate::{engine::Cx, harness, memory, usage};
use deckhand_files::transcript::Harness;
use deckhand_protocol::text::HarnessId;

pub(super) fn changed(cx: &mut Cx<'_>, id: &HarnessId) {
    if Harness::named(id.as_str()).is_none() {
        return;
    }
    let accounts = harness::account_homes(cx.model);
    let roots = accounts.iter().filter_map(|(id, account, home)| {
        let sign_in = memory::SignIn { harness: id.clone(), folder: account.as_ref().map(|it| it.folder.clone()) };
        Some((sign_in, home.inside(Harness::named(id.as_str())?.chats_in())?))
    });
    memory::chats_are_in(cx, roots);
    usage::accounts_are(
        cx,
        accounts
            .into_iter()
            .filter(|(id, ..)| Harness::named(id.as_str()).is_some())
            .map(|(harness, account, home)| usage::Account {
                of: usage::SignIn { harness, folder: account.as_ref().map(|it| it.folder.clone()) },
                name: account.and_then(|it| it.name.as_str().parse().ok()),
                home,
            })
            .collect(),
    );
}
