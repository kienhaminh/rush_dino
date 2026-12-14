/// Owns a spawned child's Unix process group so dropping or stopping kills the group at most once.
pub(crate) struct ProcessGroup(Option<i32>);

impl ProcessGroup {
    pub(crate) fn new(pid: Option<u32>) -> Self {
        Self(pid.map(|id| id as i32))
    }

    pub(crate) fn kill(&mut self) {
        if let Some(pid) = self.0.take() {
            // SAFETY: the process was started as the leader of this process group (`process_group(0)`).
            unsafe {
                libc::killpg(pid, libc::SIGKILL);
            }
        }
    }
}

impl Drop for ProcessGroup {
    fn drop(&mut self) {
        self.kill();
    }
}
