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

The lanes' reports are collected here for review, after the palette and per-device-state reviews
have removed the rows that were excluded by mistake.
