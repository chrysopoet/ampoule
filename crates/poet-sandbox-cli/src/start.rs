//! Optional release measurement. No command, output or path is recorded.
use std::io::Write;
use std::time::Instant;

thread_local! {
    static MARKS: std::cell::RefCell<Vec<Instant>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub fn mark() {
    MARKS.with_borrow_mut(|marks| marks.push(Instant::now()));
}

pub fn boot() {
    if let Some((before, after)) = poet_sandbox::take_boot_interval() {
        MARKS.with_borrow_mut(|marks| marks.extend([before, after]));
    }
}

pub fn emit() {
    mark();
    if std::env::var_os("POET_SANDBOX_START_PROFILE").is_some() {
        MARKS.with_borrow(|marks| {
            let times: Vec<_> = marks
                .iter()
                .map(|t| t.duration_since(marks[0]).as_nanos())
                .collect();
            let _ = writeln!(std::io::stderr(), "PHASES {times:?}");
        });
    }
}
