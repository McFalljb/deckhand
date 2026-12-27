//! Ends what a test started, also when the test fails. If the test program itself is killed this can't run. So whatever
//! a test starts ends by itself too: with its input, with its parent, or after some processor time.

use rustix::io::Errno;
use rustix::process::{Pid, Signal, WaitId, WaitIdOptions, WaitOptions, kill_process, kill_process_group, waitid, waitpid};

/// To be made right after the start. At its end the process is killed and reaped, and all of the group that it leads.
pub struct Guard(pub Pid);

impl Drop for Guard {
    fn drop(&mut self) {
        // Reaped already: its number may be somebody else's by now
        if matches!(waitid(WaitId::Pid(self.0), WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT), Err(Errno::CHILD)) {
            return;
        }
        // It may lead no group. Then there is none with its number
        let _ = kill_process_group(self.0, Signal::KILL);
        let _ = kill_process(self.0, Signal::KILL);
        while matches!(waitpid(Some(self.0), WaitOptions::empty()), Err(Errno::INTR)) {}
    }
}
