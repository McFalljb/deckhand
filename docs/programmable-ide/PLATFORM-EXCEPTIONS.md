# Platform exceptions

Desktop web is meant to be almost identical to native, and the phone is a trimmed version
(`Web-and-Phone.md`). Every control that stays Mac-only is listed here. On web it stays visible,
with a note naming the machine that hosts it. An exception is **agreed** only when the user has
approved it.

## Agreed (user, 2026-12-14)

| Control | Command(s) | Why |
|---|---|---|
| Edit and save a job (full job sheet) | `job_save`, `job_form_save` | Writes the job note on the host. Web shows every field read-only, with Open note. |
| Approve, dismiss or defer an Atlas Inbox proposal (A/D/X) | `proposal_approve`, `proposal_dismiss` | Changes how agents behave. Approval stays at the Mac. |
| Answer an agent's action item; edit a queued answer | `action_item_answer` | Kept Mac-only by the user. |
| Change the main folder or the Chats folder | `set_home_dir`, `set_folder` | Host filesystem location. |
| Add an account folder; set the default account | `*_account_add`, default-account commands | Host folders and credentials. |

## Proposed (waiting on the user)

This list was derived from the code at `6e8c4f72`; the full inventory, with `file:line` for every
control, is in the review artifact `1f71c3ed`. Each group is visible on desktop web with an
"at your Mac · <host>" note, and the core refuses it from a browser.

| Group | Controls | Why it needs the Mac |
|---|---|---|
| P1 Agent launch authority | Default flags (all five harnesses), Skip permissions / Full access, pi extensions, Tool library "On for new pi tabs", caller confirmation rules, pi path for jobs | Raises what agents may do, or names a host executable |
| P2 Tools, skills, crew, instructions | Enable/Disable/Inherit tools, New skill/profile, adopt all, sync assets, restore/purge removed skills, instruction modes, Apply to every harness, setup templates (Apply/Unlink/Sync/Save) | Changes agents' instructions and tools on the host |
| P3 Memory and safety | Agent memory, Prompt recall, Cross-project search, memory Lock/Archive/Move, Undo since, Safety dials, transcript retention | Privacy and authority over shared memory |
| P4 Mods and UI code | Approve/Enable/Reload mods, Resume mods, Lua mods on, Mods may hide rows, Edit UI (open source, edit copy, reload, leave safe mode) | Runs code on the host |
| P5 Machines and web access | Machine Update/Log in/Open page/Remove/Add, SSH and web-access switches, listen address, Pair a browser, Revoke, Copy a control token | Credentials and remote access |
| P6 OS integration | Notifications grid, Dock badge, Atlas notifications, Reveal in Finder (IDE, docks), Open in default browser, take over/hand back a browser tab, popups, downloads folder, update checks, Claude usage background check | macOS notifications, Finder and WebKit on the host |
| P7 Host folders | Open folder… and Recent folders (open), Dry Dock create/duplicate/template/add folder/remove resource | Host file picker and paths |
| P8 Window-only editor commands | Go-to-symbol buffer, multi-cursor, reopen closed tab, detach/attach window, use previous core, restart session holder, native settings-file editors | Exist only in the native window |
| P9 Inspector panel actions | Steer / Message fields and row buttons in the Inspector panels (`panel.action`) | None obvious: could be allowed from web |

Bugs found by the same inventory (UI disabled although the core allows web, or the reverse) are
fixed in the web-parity lane, not listed as exceptions.
