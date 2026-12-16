//! Shared process counters for the native apps. Keeping the same System across
//! samples lets sysinfo compute CPU usage from the previous reading.
use note_ui::platform::Vitals;
use sysinfo::{
    get_current_pid, CpuRefreshKind, MemoryRefreshKind, Pid, ProcessRefreshKind, ProcessesToUpdate,
    RefreshKind, System,
};

pub struct ProcessStats {
    system: System,
    pid: Pid,
    /// The last reading, so a refresh the platform refuses can answer with the one before it rather than
    /// with nothing: a figure a second old is more useful in a line that is rebuilt every second than a
    /// clause that flickers in and out.
    last: Option<Vitals>,
}

impl ProcessStats {
    pub fn install() -> Option<Self> {
        let pid = get_current_pid().ok()?;

        // `nothing()` rather than `new()`: 0.40 renamed the empty constructor, and every `with_…` below
        // is what adds back the three things this reads. Asking for only those is what keeps the
        // refresh to one process's counters instead of the machine's whole table.
        let system = System::new_with_specifics(
            RefreshKind::nothing()
                .with_memory(MemoryRefreshKind::everything())
                // `with_usage`, not `with_cpu_usage`: 0.40 shortened the name.
                .with_cpu(CpuRefreshKind::nothing().with_usage())
                .with_processes(ProcessRefreshKind::nothing().with_cpu().with_memory()),
        )
        .ok()?;

        Some(ProcessStats {
            system,
            pid,
            last: None,
        })
    }

    pub(super) fn sample(&mut self, thread_count: fn(u32) -> usize) -> Option<Vitals> {
        let pid = self.pid.as_u32();
        let Some(process) = self.refresh() else {
            // The system would not describe this process. The previous reading, if any, rather than a
            // clause that blinks out of the line.
            return self.last;
        };

        let vitals = Vitals {
            resident_bytes: process.memory(),
            cpu_percent: process.cpu_usage(),
            threads: thread_count(pid),
        };

        self.last = Some(vitals);
        Some(vitals)
    }

    pub(super) fn refresh(&mut self) -> Option<&sysinfo::Process> {
        self.system
            .refresh_processes(ProcessesToUpdate::Some(&[self.pid]), false);
        self.system.process(self.pid)
    }
}
