package fsio

// Outcome of an exclusive (no-replace) rename (trash_rename_*.odin).
Trash_Rename :: enum u8 {
	Ok,
	Exists, // something is at the new name: try another
	Other_Disk,
	Failed,
}
