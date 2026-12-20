package core

// Thin core bridge over the standalone zero-dependency `src/fsio` package.
//
// Wires package fsio's I/O observer to frame_io (`fio`), layers core-only concerns
// (fsnap snapshot dispatch/invalidation, live credential checks via credential_fd /
// credential_open, antigravity profile refusal, and test failure hooks) on top of
// fsio.* primitives, and re-exports pure fsio types, constants, and helpers so core
// callers keep a single source of truth with zero duplicated rule tables.

import "base:runtime"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "../fsio"

@(init)
fsio_core_init :: proc "contextless" () {
	when TEST_HOOKS {
		fsio.set_io_observer(fsio_frame_io_note)
	}
}

@(private = "file")
fsio_frame_io_note :: proc(path: string, loc: runtime.Source_Code_Location) {
	_ = fio(path, loc)
}

// ---- Value types & pure OS helpers re-exported from src/fsio ----

Disk_Stamp          :: fsio.Disk_Stamp
Path_Kind           :: fsio.Path_Kind
kind_of_stat        :: fsio.kind_of_stat
stamp_of_stat       :: fsio.stamp_of_stat
fd_real_path        :: fsio.fd_real_path
Trash_Rename        :: fsio.Trash_Rename
trash_rename        :: fsio.trash_rename
rename_exclusive_at :: fsio.rename_exclusive_at

// ---- Credential types, single-source-of-truth tables, and pure matchers ----

Cred_Id                     :: fsio.Cred_Id
Credential_Snapshot         :: fsio.Credential_Snapshot
Credential_Mark_Cache       :: fsio.Credential_Mark_Cache
credential_snapshot_free    :: fsio.credential_snapshot_free
credential_mark_cache_init  :: fsio.credential_mark_cache_init
credential_mark_cache_clear :: fsio.credential_mark_cache_clear
credential_mark_cache_free  :: fsio.credential_mark_cache_free
fsio_cred_inode_match       :: fsio.cred_inode_match
fsio_secret_path            :: fsio.secret_path

PI_SIGN_IN_FILES           :: fsio.PI_SIGN_IN_FILES
SECRET_FOLDERS             :: fsio.SECRET_FOLDERS
SECRET_DOTFILES            :: fsio.SECRET_DOTFILES
DATA_EXTENSIONS            :: fsio.DATA_EXTENSIONS
SECRET_KEY_EXTENSIONS      :: fsio.SECRET_KEY_EXTENSIONS
SECRET_KEYCHAIN_EXTENSIONS :: fsio.SECRET_KEYCHAIN_EXTENSIONS
SECRET_PATH_DOTFILES       :: fsio.SECRET_PATH_DOTFILES
SECRET_SSH_KEY_PREFIXES    :: fsio.SECRET_SSH_KEY_PREFIXES
SECRET_HOME_SUBPATHS       :: fsio.SECRET_HOME_SUBPATHS
CLAUDE_CONFIG_FOLDERS      :: fsio.CLAUDE_CONFIG_FOLDERS
CODEX_CONFIG_FILES         :: fsio.CODEX_CONFIG_FILES
CODEX_CONFIG_FOLDERS       :: fsio.CODEX_CONFIG_FOLDERS
CODEX_VIEW_FILES           :: fsio.CODEX_VIEW_FILES
CODEX_VIEW_FOLDERS         :: fsio.CODEX_VIEW_FOLDERS
COPILOT_CONFIG_FILES       :: fsio.COPILOT_CONFIG_FILES
COPILOT_CONFIG_FOLDERS     :: fsio.COPILOT_CONFIG_FOLDERS
COPILOT_SENSITIVE_FILES    :: fsio.COPILOT_SENSITIVE_FILES
COPILOT_SENSITIVE_FOLDERS  :: fsio.COPILOT_SENSITIVE_FOLDERS
AGY_TOKEN_FILE             :: fsio.AGY_TOKEN_FILE
AGY_PROFILE_MARKS          :: fsio.AGY_PROFILE_MARKS
AGY_GUARD_MARKS            :: fsio.AGY_GUARD_MARKS

secret_folder       :: fsio.secret_folder
secret_looking_name :: fsio.secret_looking_name
user_home_dir       :: fsio.user_home_dir
claude_config_entry :: fsio.claude_config_entry
agy_config_entry    :: fsio.agy_config_entry

// Snapshot credential path matching wired to fsnap-aware path_kind for parent-dir marker walks.
fsio_cred_match_path :: proc(path: string, snap: ^Credential_Snapshot, marks: ^Credential_Mark_Cache = nil) -> bool {
	return fsio.cred_match_path(path, snap, marks, path_kind)
}

// Pure snapshot credential check shared by fsio_read_fd and fsnap_refuse.
fsio_cred_refuse_snap :: proc(creds: ^Credential_Snapshot, marks: ^Credential_Mark_Cache, path, real: string, regular: bool, stamp: Disk_Stamp) -> string {
	return fsio.cred_refuse_snap(creds, marks, path, real, regular, stamp, path_kind)
}

// ---- Bounded read bridge (fsnap + live_cred + refuse_agy) ----

Fsio_Read_Error  :: fsio.Read_Error
Fsio_Read_Result :: fsio.Read_Result

Fsio_Read_Opts :: struct {
	max_bytes:       int,
	nofollow:        bool,
	allow_cut:       bool,                   // return first max_bytes with cut = true instead of .Too_Large
	check_growth:    bool,                   // probe +1 byte after fstat size -> .Changed
	check_uid:       bool,                   // require st_uid == getuid() -> .Uid_Mismatch
	check_hardlinks: bool,                   // refuse st_nlink > 1 -> .Hard_Linked
	tail:            bool,                   // lseek to max(0, size - max_bytes) and read tail
	procfs:          bool,                   // chunked read loop when fstat reports st_size == 0 (Linux /proc/*)
	live_cred:       bool,                   // check credential_fd (or credential_open on fsnap) before reading
	refuse_agy:      bool,                   // refuse antigravity profile paths before reading
	resolve_real:    bool,                   // populate r.real in allocator via fd_real_path
	creds:           ^Credential_Snapshot,   // pure snapshot credential check (workers / fsnap)
	marks:           ^Credential_Mark_Cache, // optional cache for creds
	use_fsnap:       Maybe(bool),            // nil -> true (dispatch through fsnap when fsnap_reading)
}

@(private = "file")
fsio_refuse_agy_real :: proc(real: string) -> string {
	if customization_is_agy_profile_path(real) do return "antigravity profile paths are refused"
	return ""
}

@(private = "file")
fsio_to_read_opts :: proc(opts: Fsio_Read_Opts) -> fsio.Read_Opts {
	return fsio.Read_Opts{
		max_bytes       = opts.max_bytes,
		nofollow        = opts.nofollow,
		allow_cut       = opts.allow_cut,
		check_growth    = opts.check_growth,
		check_uid       = opts.check_uid,
		check_hardlinks = opts.check_hardlinks,
		tail            = opts.tail,
		procfs          = opts.procfs,
		resolve_real    = opts.resolve_real,
		creds           = opts.creds,
		marks           = opts.marks,
		stat_kind       = path_kind,
		live_cred_fd    = opts.live_cred ? credential_fd : nil,
		refuse_real     = opts.refuse_agy ? fsio_refuse_agy_real : nil,
	}
}

fsio_read_result_check :: proc(r: Fsio_Read_Result, opts: Fsio_Read_Opts) -> string {
	return fsio.read_result_check(r, fsio_to_read_opts(opts))
}

// Bounded read of a regular file at path (fsnap-aware when fsnap_reading is active).
fsio_read :: proc(path: string, opts: Fsio_Read_Opts, allocator := context.temp_allocator) -> (r: Fsio_Read_Result) {
	when TEST_HOOKS do defer if why := fsio_read_result_check(r, opts); why != "" do panic(why)

	if path == "" {
		r.errno = .ENOENT
		r.err = .Missing
		return
	}
	if strings.index_byte(path, 0) >= 0 || opts.max_bytes < 0 {
		r.errno = .EINVAL
		r.err = .Io_Error
		return
	}

	if fsnap_reading && (opts.use_fsnap.? or_else true) && !opts.tail && !opts.procfs && !opts.check_uid && !opts.check_hardlinks && !opts.check_growth && opts.creds == nil {
		return fsio_read_from_fsnap(path, opts, allocator)
	}

	return fsio.read(path, fsio_to_read_opts(opts), allocator)
}

// Ergonomic bytes-only helper over fsio_read.
fsio_read_bytes :: proc(path: string, opts: Fsio_Read_Opts, allocator := context.temp_allocator) -> (bytes: []u8, err: Fsio_Read_Error) {
	o := opts
	o.resolve_real = false
	r := fsio_read(path, o, allocator)
	return r.bytes, r.err
}

// Bounded read relative to an open directory descriptor (openat with O_NONBLOCK | O_CLOEXEC).
fsio_read_at :: proc(dir_fd: posix.FD, name: string, opts: Fsio_Read_Opts, allocator := context.temp_allocator) -> Fsio_Read_Result {
	return fsio.read_at(dir_fd, name, fsio_to_read_opts(opts), allocator)
}

// Bounded read from an already-open descriptor. Caller owns fd.
fsio_read_fd :: proc(fd: posix.FD, path: string, opts: Fsio_Read_Opts, allocator := context.temp_allocator) -> Fsio_Read_Result {
	return fsio.read_fd(fd, path, fsio_to_read_opts(opts), allocator)
}

@(private = "file")
fsio_read_from_fsnap :: proc(path: string, opts: Fsio_Read_Opts, allocator: runtime.Allocator) -> (r: Fsio_Read_Result) {
	sr := fsnap_read(path, opts.nofollow, opts.max_bytes, context.temp_allocator)
	r.errno = sr.errno
	r.stat_ok = sr.stat_ok
	r.regular = sr.regular
	r.links = sr.links
	r.stamp = sr.stamp
	r.size = sr.stamp.size
	r.refused = sr.refused
	if opts.resolve_real && sr.real != "" {
		r.real = strings.clone(sr.real, allocator)
	}

	if sr.errno != .NONE {
		r.err = fsio.open_error(sr.errno)
		return
	}
	if !sr.stat_ok {
		r.err = .Io_Error
		return
	}
	if !sr.regular {
		r.err = .Not_Regular
		return
	}
	if sr.refused != "" {
		r.err = .Refused
		return
	}
	if opts.live_cred && credential_open(sr.real, r.stamp.dev, r.stamp.inode) {
		r.refused = "credential path refused"
		r.err = .Refused
		return
	}
	if opts.refuse_agy && sr.real != "" && customization_is_agy_profile_path(sr.real) {
		r.refused = "antigravity profile paths are refused"
		r.err = .Refused
		return
	}
	if sr.stamp.size < 0 {
		r.err = .Io_Error
		return
	}
	if sr.stamp.size > i64(opts.max_bytes) {
		if opts.allow_cut && sr.cut {
			if len(sr.text) > 0 {
				r.text = strings.clone(sr.text, allocator)
				r.bytes = transmute([]u8)r.text
			}
			r.cut = true
			r.err = .None
			return
		}
		r.err = .Too_Large
		return
	}
	if !sr.read_ok {
		r.err = .Io_Error
		return
	}
	if len(sr.text) > 0 {
		r.text = strings.clone(sr.text, allocator)
		r.bytes = transmute([]u8)r.text
	}
	r.err = .None
	return
}

// Stat (follows symlinks), fsnap-aware and fio-instrumented.
fsio_stat :: proc(path: string) -> (kind: Path_Kind, st: Disk_Stamp) {
	return path_stat(path)
}

// Lstat (never follows symlinks), fsnap-aware and fio-instrumented.
fsio_lstat :: proc(path: string) -> (kind: Path_Kind, link: bool, st: Disk_Stamp) {
	return path_lstat(path)
}

// Directory listing, fsnap-aware and fio-instrumented.
fsio_list :: proc(path: string, allocator := context.temp_allocator) -> (ents: []os.File_Info, ok: bool) {
	return fsnap_list(path, allocator)
}

// ---- Atomic write bridge (fsnap guard + poke + test failure hook) ----

Fsio_Write_Error        :: fsio.Write_Error
FSIO_WRITE_DEFAULT_MODE :: fsio.WRITE_DEFAULT_MODE
fsio_write_error_string :: fsio.write_error_string

Fsio_Write_Opts :: struct {
	mode:                 posix.mode_t, // default (when {}) is 0600 ({.IRUSR, .IWUSR})
	force_chmod:          bool,         // apply fchmod even for 0600 (any explicit mode != 0600 always fchmods)
	check_target_regular: bool,         // refuse existing non-regular target (symlink, dir, FIFO, etc.) via lstat
	mkdir:                bool,         // create missing parent directories first
	dir_mode:             posix.mode_t, // parent dir mode when mkdir=true; default (when {}) is 0700 (posix.S_IRWXU)
	no_sync:              bool,         // skip fsync(fd) before close+rename (default false = fsync on)
	dot_prefix:           bool,         // temp file as <dir>/.<base>.tmp-<16 hex> instead of <path>.tmp-<16 hex>
	poke_fsnap:           bool,         // call fsnap_poke() after successful rename (all parts)
	poke_fsnap_parts:     Ui_Cp_Parts,  // call fsnap_poke_parts(...) after successful rename (targeted)
}

// Test-only failure injection hook for atomic writes (nil = disabled; checked under ODIN_TEST).
fsio_write_fail_hook: proc(path: string) -> bool
// Unit tests only: exercise .In_Snapshot without tripping the TEST_HOOKS assert.
fsio_write_allow_snapshot_return: bool

fsio_write_atomic :: proc(path: string, data: []u8, opts := Fsio_Write_Opts{}) -> (err: Fsio_Write_Error, errno: posix.Errno) {
	if path == "" do return .Open_Failed, .EINVAL
	if fsnap_reading {
		when TEST_HOOKS {
			when ODIN_TEST {
				if !fsio_write_allow_snapshot_return do assert(false, "the control plane's gather never writes (fsnap.odin)")
			} else {
				assert(false, "the control plane's gather never writes (fsnap.odin)")
			}
		}
		return .In_Snapshot, .NONE
	}
	when ODIN_TEST {
		if fsio_write_fail_hook != nil && fsio_write_fail_hook(path) {
			return .Open_Failed, .EIO
		}
	}

	err, errno = fsio.write_atomic(path, data, fsio.Write_Opts{
		mode                 = opts.mode,
		force_chmod          = opts.force_chmod,
		check_target_regular = opts.check_target_regular,
		mkdir                = opts.mkdir,
		dir_mode             = opts.dir_mode,
		no_sync              = opts.no_sync,
		dot_prefix           = opts.dot_prefix,
	})
	if err == .None {
		if opts.poke_fsnap do fsnap_poke()
		else if opts.poke_fsnap_parts != {} do fsnap_poke_parts(opts.poke_fsnap_parts)
	}
	return
}

fsio_write_atomic_string :: proc(path, text: string, opts := Fsio_Write_Opts{}) -> (Fsio_Write_Error, posix.Errno) {
	return fsio_write_atomic(path, transmute([]u8)text, opts)
}

// ---- FD-pinned staging helpers re-exported from src/fsio ----

FSIO_DIR_FLAGS             :: fsio.DIR_FLAGS
Fsio_Stage_File            :: fsio.Stage_File
Fsio_Stage_Tree            :: fsio.Stage_Tree
Fsio_Stage_Validator       :: fsio.Stage_Validator
fsio_component             :: fsio.component
fsio_open_subpath_nofollow :: fsio.open_subpath_nofollow
fsio_open_dir_nofollow     :: fsio.open_dir_nofollow
fsio_names_at              :: fsio.names_at
fsio_remove_tree_at        :: fsio.remove_tree_at
fsio_stage_random_name     :: fsio.stage_random_name
fsio_stage_write           :: fsio.stage_write
fsio_stage_matches         :: fsio.stage_matches
fsio_stage_verify_dir      :: fsio.stage_verify_dir
fsio_stage_publish_dir     :: fsio.stage_publish_dir
