// Expression included inside the macOS worker's due-sweep branch in the diagnostic build only.
// The readings bracket exactly one remap. Send them after the second reading.
{
    fn charge() -> u64 {
        // SAFETY: this is a C output structure of integer counters and UUID bytes.
        let mut info: libc::rusage_info_v4 = unsafe { std::mem::zeroed() };
        // SAFETY: the writable buffer matches the selected Darwin accounting flavor.
        let code = unsafe {
            libc::proc_pid_rusage(
                libc::getpid(),
                libc::RUSAGE_INFO_V4,
                &mut info as *mut _ as *mut libc::rusage_info_t,
            )
        };
        assert_eq!(code, 0);
        info.ri_phys_footprint
    }

    let before = charge();
    vmm.drop_host_mappings();
    let after = charge();
    if let Some(path) = std::env::var_os("REPLAY_SWEEP_SOCKET") {
        let socket = std::os::unix::net::UnixDatagram::unbound().expect("measurement step failed");
        let data = [before.to_le_bytes(), after.to_le_bytes()].concat();
        assert_eq!(socket.send_to(&data, path).expect("measurement step failed"), data.len());
    }
}
