//! Поломки для проверок: убить или подвесить движок, который запустила эта программа.
use sysinfo::{Pid, ProcessesToUpdate, System};

fn engine() -> Pid {
    let mut system = System::new();
    system.refresh_processes(ProcessesToUpdate::All, true);
    let own = Pid::from_u32(std::process::id());
    let ours = |p: &&sysinfo::Process| {
        p.parent() == Some(own) && p.name().to_string_lossy().starts_with("llama-server")
    };
    system.processes().values().find(ours).expect("движок не запущен").pid()
}

fn shell(script: &str) {
    let done = crate::platform::shell(script).output().unwrap();
    assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
}

pub fn kill() {
    shell(&format!("Stop-Process -Id {} -Force", engine()));
}

pub fn freeze() {
    let import = r#"[DllImport("ntdll.dll")] public static extern int NtSuspendProcess(IntPtr process);"#;
    shell(&format!(
        "Add-Type -Namespace Win -Name Api -MemberDefinition '{import}'\n\
         exit [Win.Api]::NtSuspendProcess((Get-Process -Id {}).Handle)",
        engine()
    ));
}
