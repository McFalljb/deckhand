package core

import "core:strings"
import "core:testing"

// The wire names of the enums whose names tables enum_wire_name replaced, as those tables spelled
// them: renaming a member changes the wire, persisted settings and the released schema.
@(test)
enum_wire_names_pinned :: proc(t: ^testing.T) {
	enum_wire_pin(t, [Folder_Kind]string, "jobs memory atlas chats") // FOLDER_NAMES
	enum_wire_pin(t, [Harness]string, "pi claude codex agy copilot") // HARNESS_KEYS, HARNESS_BIN_NAMES
	enum_wire_pin(t, [Fs_Kind]string, "file dir symlink") // FS_KIND_NAMES
	enum_wire_pin(t, [Job_Owner_Kind]string, "project atlas chats other") // JOB_OWNER_NAMES
	enum_wire_pin(t, [Pane_Dir]string, "left right up down") // PANE_DIR_NAMES
	enum_wire_pin(t, [Command_Who]string, "anyone query user report bridge internal own_session user_control claude user_here") // COMMAND_WHO_NAMES
	enum_wire_pin(t, [Machine_Status]string, "connecting online offline needs_login needs_update not_installed taken refused unsupported") // MACHINE_STATUS_NAMES
	enum_wire_pin(t, [Mod_Exec_Phase]string, "queued running done") // MOD_EXEC_PHASE_NAMES
	enum_wire_pin(t, [Theme_Id]string, "graphite warm ghostty study06 standard deckhand") // THEME_NAMES
	enum_wire_pin(t, [Appearance]string, "system light dark") // APPEARANCE_NAMES
	enum_wire_pin(t, [Text_Size]string, "default small medium large") // TEXT_SIZE_NAMES
	enum_wire_pin(t, [App_Status]string, "starting running stalled not_responding exited") // APP_STATUS_NAMES
	enum_wire_pin(t, [Mod_Status]string, "loaded disabled pending_approval disabled_blame out_of_band error") // MOD_STATUS_NAMES
	enum_wire_pin(t, [Mod_Host_Mode]string, "none shared_display isolated") // MOD_HOST_MODE_NAMES
	enum_wire_pin(t, [Mod_UI_Prompt_Kind]string, "none input pick") // MOD_UI_PROMPT_KIND_NAMES
	enum_wire_pin(t, [Mod_Hold]string, "none disabled blamed") // MOD_HOLD_NAMES
	enum_wire_pin(t, [Attention_Group]string, "needs_you finished working idle") // ATTENTION_GROUP_NAMES
	enum_wire_pin(t, [Comment_Source]string, "browser app code ui") // COMMENT_SOURCE_NAMES
	enum_wire_pin(t, [Change_Staged]string, "none partly all") // changes.odin's local names
	enum_wire_pin(t, [Action_Item_Mode]string, "open single multi") // ACTION_ITEM_MODE_NAMES
	enum_wire_pin(t, [Action_Item_Status]string, "open answered_pending") // ACTION_ITEM_STATUS_NAMES
	enum_wire_pin(t, [Agy_Source]string, "default profile found added") // AGY_SOURCE_NAMES
	enum_wire_pin(t, [Agy_Sign_In]string, "no yes keychain key adc") // AGY_SIGN_IN_NAMES
	enum_wire_pin(t, [Caller_Kind]string, "none internal ui script control panel app tab_host mod") // CALLER_NAMES
	enum_wire_pin(t, [Command_Class]string, "tab_close session_restart settings_write app_quit delete fs_write open_link panel_action library_write") // CLASS_NAMES
	enum_wire_pin(t, [Confirm_Mode]string, "ask trusted auto") // MODE_NAMES
	enum_wire_pin(t, [Close_Confirm]string, "auto always never") // CLOSE_NAMES
	enum_wire_pin(t, [Agent_State]string, "unknown idle working error") // AGENT_NAMES
	enum_wire_pin(t, [Tab_Status]string, "running exited not_started") // TAB_STATUS_NAMES
	enum_wire_pin(t, [Tab_Kind_Id]string, "pi shell editor changes markdown browser app claude atlas_view") // TAB_KIND_NAMES
	enum_wire_pin(t, [Atlas_View]string, "inbox memory skills_rules mods jobs history_safety insights") // ATLAS_VIEW_NAMES
	enum_wire_pin(t, [Sort_Section]string, "projects sessions chats") // SORT_SECTION_NAMES
	enum_wire_pin(t, [Sort_By]string, "recent name created attention") // SORT_BY_NAMES
	enum_wire_pin(t, [Sidebar_View]string, "projects attention") // SIDEBAR_VIEW_NAMES
	enum_wire_pin(t, [Sidebar_Fold]string, "open projects chats this_mac usage") // FOLD_NAMES
	enum_wire_pin(t, [Harness_Run_Status]string, "none running done failed") // json_write.odin's local names
	enum_wire_pin(t, [Setup_Step]string, "agents main chats accounts agy_accounts folders") // json_write.odin's local names
	enum_wire_pin(t, [Update_Phase]string, "none checking downloading ready failed installed") // UPDATE_PHASE_NAMES
	enum_wire_pin(t, [Harness_Item_State]string, "missing too_old ok built_in not_loaded needs_harness unchecked") // HARNESS_STATE_NAMES
	enum_wire_pin(t, [Claude_Turn]string, "unknown idle working waiting") // CLAUDE_TURN_NAMES
	enum_wire_pin(t, [App_Socket_Op]string, "mint send forget") // APP_SOCKET_OP_NAMES
	enum_wire_pin(t, [Job_Access]string, "read workspace full") // JOB_ACCESS_NAMES
	enum_wire_pin(t, [Job_Notify]string, "always attention never") // JOB_NOTIFY_NAMES
	enum_wire_pin(t, [Mod_Cap]string, "display read_state focus send_text run_process file_write network harness_overlay exec") // MOD_CAP_NAMES
	enum_wire_pin(t, [Notice_Kind]string, "finished waiting error exited job_finished job_needs_you job_failed") // NOTICE_KIND_NAMES
	enum_wire_pin(t, [Bell_Group]string, "finished waiting errors jobs") // BELL_GROUP_NAMES
	enum_wire_pin(t, [Job_Status]string, "finished needs_you failed") // JOB_STATUS_NAMES
	enum_wire_pin(t, [Claude_Account_Source]string, "default home found added") // CLAUDE_ACCOUNT_SOURCE_NAMES
	enum_wire_pin(t, [Browser_Zoom_Step]string, "reset in out") // BROWSER_ZOOM_STEP_NAMES
	enum_wire_pin(t, [Browser_Edit_Op]string, "undo redo cut copy paste select_all") // BROWSER_EDIT_OP_NAMES
	enum_wire_pin(t, [Browser_Download_Op]string, "open reveal cancel dismiss allow block") // BROWSER_DOWNLOAD_OP_NAMES
	enum_wire_pin(t, [Act_Button]string, "left right middle") // ACT_BUTTON_NAMES
	enum_wire_pin(t, [Left_Tab]string, "sessions files settings jobs tools docks inventory all_jobs project_settings mods services") // LEFT_TAB_NAMES
	enum_wire_pin(t, [Prog_State]string, "none idle working done blocked error") // PROG_STATE_NAMES
	enum_wire_pin(t, [Status_Source]string, "none bridge osc7501") // STATUS_SOURCE_NAMES
	enum_wire_pin(t, [Status_Mark]string, "none idle exited working progress waiting permission question auth done error") // STATUS_MARK_NAMES
}

// want: E's names in member order, one space between.
enum_wire_pin :: proc(t: ^testing.T, $T: typeid/[$E]string, want: string, loc := #caller_location) {
	got := strings.builder_make(context.temp_allocator)
	for name, e in enum_wire_name(T)^ {
		if e != min(E) do strings.write_byte(&got, ' ')
		strings.write_string(&got, name)
		testing.expectf(t, enum_wire_name(e) == name, "%v: %q, want %q", e, enum_wire_name(e), name, loc = loc)
	}
	testing.expectf(t, strings.to_string(got) == want, "%v: %q, want %q", typeid_of(E), strings.to_string(got), want, loc = loc)
}
