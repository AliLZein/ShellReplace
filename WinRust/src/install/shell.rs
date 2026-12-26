//! Child process setup for installer helper commands (`out()`).
//! PowerShell gets the system's `PSModulePath`: Windows PowerShell 5.1 must not inherit PowerShell 7's module path and fail to
//! autoload built-in modules such as `Microsoft.PowerShell.Security`. Not just removed: it would put the user's own folder first,
//! and we run elevated.
use std::{os::windows::process::CommandExt, path::Path, process::Command};

/// True for Windows PowerShell (`powershell.exe`) and PowerShell 7 (`pwsh.exe`), whether bare or full path.
pub(crate) fn is_powershell(prog: &str) -> bool {
    let name = Path::new(prog).file_name().and_then(|n| n.to_str()).unwrap_or(prog);
    name.eq_ignore_ascii_case("powershell")
        || name.eq_ignore_ascii_case("powershell.exe")
        || name.eq_ignore_ascii_case("pwsh")
        || name.eq_ignore_ascii_case("pwsh.exe")
}

/// Builds a hidden child command, with the system's `PSModulePath` for PowerShell invocations.
pub(crate) fn child_command(resolved: &str, args: &[String]) -> Command {
    let mut cmd = Command::new(resolved);
    cmd.args(args).creation_flags(0x0800_0000);
    if is_powershell(resolved) {
        cmd.env("PSModulePath", winrust_common::launch::system_modules());
    }
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{ffi::OsStr, fs, path::PathBuf};

    struct TempDir(PathBuf);
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn recognizes_windows_powershell_and_pwsh_only() {
        for ps in [
            "powershell",
            "PowerShell.EXE",
            r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe",
            "pwsh",
            "pwsh.exe",
            r"C:\Program Files\PowerShell\7\pwsh.exe",
        ] {
            assert!(is_powershell(ps), "expected PowerShell for {ps}");
        }
        for other in ["reg", r"C:\Windows\System32\reg.exe", "cmd.exe", "powershell_ise.exe", "taskkill"] {
            assert!(!is_powershell(other), "unexpected PowerShell match for {other}");
        }
    }

    #[test]
    fn child_command_sets_psmodulepath_only_for_powershell() {
        let modules = winrust_common::launch::system_modules();
        let set = |c: &Command| c.get_envs().any(|(k, v)| k == OsStr::new("PSModulePath") && v == Some(OsStr::new(&modules)));
        let args = vec!["-NoProfile".into(), "-Command".into(), "Get-ExecutionPolicy".into()];
        let ps = child_command(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe", &args);
        assert!(set(&ps));

        let pwsh = child_command(r"C:\Program Files\PowerShell\7\pwsh.exe", &args);
        assert!(set(&pwsh));

        let reg = child_command(r"C:\Windows\System32\reg.exe", &["query".into()]);
        assert!(!reg.get_envs().any(|(k, _)| k == OsStr::new("PSModulePath")));
    }

    #[test]
    fn powershell_51_finds_its_modules_despite_a_polluted_psmodulepath() {
        let sysroot = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        let ps51 = format!(r"{sysroot}\System32\WindowsPowerShell\v1.0\powershell.exe");
        if !Path::new(&ps51).is_file() {
            return;
        }
        // Reproduce the PS7 -> PS5.1 module autoload failure with a fake PS7-only Security module ahead of PS5.1's.
        let tmp = TempDir(std::env::temp_dir().join(format!("winrust-psmod-{}", std::process::id())));
        let sec_dir = tmp.0.join("Microsoft.PowerShell.Security");
        fs::create_dir_all(&sec_dir).unwrap();
        fs::write(
            sec_dir.join("Microsoft.PowerShell.Security.psd1"),
            "@{ ModuleVersion='7.0.0.0'; PowerShellVersion='7.0'; CmdletsToExport=@('Get-ExecutionPolicy') }",
        )
        .unwrap();
        let polluted = format!(r"{};{sysroot}\System32\WindowsPowerShell\v1.0\Modules", tmp.0.display());
        let bad = Command::new(&ps51)
            .args(["-NoProfile", "-Command", "Get-ExecutionPolicy"])
            .env("PSModulePath", &polluted)
            .creation_flags(0x0800_0000)
            .output()
            .unwrap();
        assert!(!bad.status.success(), "polluted PSModulePath should break Get-ExecutionPolicy");

        let args = vec!["-NoProfile".into(), "-Command".into(), "Get-ExecutionPolicy".into()];
        let good = child_command(&ps51, &args).output().unwrap();
        assert!(good.status.success(), "stderr: {}", String::from_utf8_lossy(&good.stderr));
        assert!(String::from_utf8_lossy(&good.stderr).trim().is_empty(), "unexpected stderr: {}", String::from_utf8_lossy(&good.stderr));
        assert!(!String::from_utf8_lossy(&good.stdout).trim().is_empty());
    }
}
