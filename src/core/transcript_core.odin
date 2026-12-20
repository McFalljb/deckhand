package core

// Keep core readers on the same decoder and streaming limits. Only live
// credential checks require core state; snapshots are checked by transcript.
import "../transcript"

CLAUDE_DISK_CHUNK        :: transcript.CLAUDE_DISK_CHUNK
CODEX_ZST_READ           :: transcript.CODEX_ZST_READ
CODEX_ZST_WINDOW_LOG_MAX :: transcript.CODEX_ZST_WINDOW_LOG_MAX

Transcript_Open_Opts     :: transcript.Transcript_Open_Opts
Transcript_Stream_Opts   :: transcript.Transcript_Stream_Opts
Transcript_Stream_Result :: transcript.Transcript_Stream_Result
Transcript_Stream_Err    :: transcript.Transcript_Stream_Err
transcript_stream_fd     :: transcript.transcript_stream_fd

transcript_stream_path :: proc(
	path: string,
	open_opts: Transcript_Open_Opts,
	stream_opts: Transcript_Stream_Opts,
) -> (stamp: Disk_Stamp, res: Transcript_Stream_Result) {
	opts := open_opts
	if opts.check_cred && !opts.has_cred_snapshot do opts.live_cred_fd = credential_fd
	return transcript.transcript_stream_path(path, opts, stream_opts)
}

Claude_Session_Provenance         :: transcript.Claude_Session_Provenance
claude_session_check_provenance   :: transcript.claude_session_check_provenance
claude_session_is_non_human       :: transcript.claude_session_is_non_human
claude_transcript_decode_line     :: transcript.claude_transcript_decode_line
Codex_Turn_Dedup                  :: transcript.Codex_Turn_Dedup
codex_turn_dedup_is_dup           :: transcript.codex_turn_dedup_is_dup
codex_transcript_decode_line      :: transcript.codex_transcript_decode_line
copilot_transcript_decode_line    :: transcript.copilot_transcript_decode_line
pi_transcript_decode_header_line  :: transcript.pi_transcript_decode_header_line
pi_transcript_decode_line         :: transcript.pi_transcript_decode_line
pi_content_extract_active_agent   :: transcript.pi_content_extract_active_agent
subagent_extract_active_agent_tag :: transcript.subagent_extract_active_agent_tag
subagent_normalize_role_name      :: transcript.subagent_normalize_role_name
usage_agy_actual                  :: transcript.usage_agy_actual
