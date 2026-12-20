# Platform exceptions

Desktop web is meant to be almost identical to native, and the phone is a trimmed version
(`Web-and-Phone.md`). Every control that stays Mac-only is listed here. On web it stays visible,
with a note naming the machine that hosts it. An exception is **agreed** only when the user has
approved it.

Answering an action item or editing a queued answer (`action_item_answer`) is not an exception:
the local user and paired browsers, including phones, can do both. Hubs cannot.

## Agreed (user, 2026-12-14)

| Control | Command(s) | Why |
|---|---|---|
| Edit and save a job (full job sheet) | `job_save`, `job_form_save` | Writes the job note on the host. Web shows every field read-only, with Open note. |
| Approve, dismiss or defer an Atlas Inbox proposal (A/D/X) | `proposal_approve`, `proposal_dismiss` | Changes how agents behave. Approval stays at the Mac. |
| Change the main folder or the Chats folder | `set_home_dir`, `set_folder` | Host filesystem location. |
| Add an account folder; set the default account | `*_account_add`, default-account commands | Host folders and credentials. |

Agreed groups (user, 2026-12-15; the full list with `file:line` is in review artifact `1f71c3ed`):

| Group | Controls | Why |
|---|---|---|
| P1 Agent launch authority | Default flags (all five harnesses), Skip permissions / Full access, pi extensions, Tool library "On for new pi tabs", caller confirmation rules, pi path for jobs | Raises what agents may do, or names a host executable |
| P2 Tools, skills, crew, instructions | Library defaults, Save projects, project switches and Add from library, Edit and Limit, New at the Mac, Copy into Deckhand, Trust changed files, restore/purge, instruction modes, Write plan files, Undo, MCP settings file, setup templates (Apply/Unlink/Sync/Save) | Changes agents' instructions and tools on the host |
| P3 Memory and safety | Agent memory, Prompt recall, Cross-project search, memory Lock/Archive/Move, Undo since, Safety dials, transcript retention | Privacy and authority over shared memory |
| P4 Mods and UI code | Approve/Enable/Reload mods, Resume mods, Lua mods on, Mods may hide rows, Edit UI (open source, edit copy, reload, leave safe mode) | Runs code on the host |
| P5 Machines and web access | Machine Update/Log in/Open page/Remove/Add, SSH and web-access switches, listen address, Pair a browser, Revoke, Copy a control token | Credentials and remote access |
| P6 OS integration | Notifications grid, Dock badge, Atlas notifications, Reveal in Finder (IDE, docks), Open in default browser, take over/hand back a browser tab, popups, downloads folder, update checks, Claude usage background check | macOS notifications, Finder and WebKit on the host |
| P7 Host folders | Open in IDE… and Recent folders (open), Dry Dock create/duplicate/template/add folder/remove resource | Host file picker and local Dry Dock configuration |
| P8 Window-only editor commands | Multi-cursor, reopen closed tab, detach/attach window, use previous core, restart session holder, native settings-file editors | Exist only in the native window |

**Harnesses (2026-12-15).** The overview and each harness page, including Projects and
Project settings › Harnesses, are available on web and phone. Account sign-in, adding a
profile, Use for new tabs, Reveal, configuration files, model/thinking (`set_harness_model`),
Launch options, project choices (`set_project_harness`), Undo, the switches, instruction mode
and editor, install/update, Copy command and install-rule review require the named Mac.
Browsers see sources and option counts, never launch arguments, profile paths or private
sign-in details. Rename and Remove, restart and reload still work on paired devices.

## Not an exception

P8: Changes › Open, edit and save work on web and phone for listed, verified sibling
worktrees of the project. This does not grant Files operations in that checkout.

P2: Settings › Tool library, Compare projects, Why is it on?, the ordered instruction preview
and both project views stay available on the web and phone. A phone pushes the detail, then
shows Where it applies as a sheet. Project files with a Files handle still offer Open file
or Create. The separate New skill form remains an agent write only when the host allows it;
it never grants the Mac’s library-edit authority.

P9, the Steer and Message fields and row buttons in the Inspector panels (`panel.action`), works from desktop web (user, 2026-12-15).

Controls that the UI disabled although the core allowed them, or the reverse, were bugs, fixed in the web-parity lane (`9b76c977`, `67bc578c`, `e50cf11f`).
