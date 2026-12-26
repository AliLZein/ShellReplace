//! The environment of a program that runs with administrator rights.
use super::paths::{known_folder, program_data_dir, program_files_dir, system32_dir, windows_dir};

/// Variables that make .NET (and so PowerShell) load somebody's DLL into every process.
fn loads_code(name: &str) -> bool {
    let n = name.to_ascii_uppercase();
    ["COR_", "CORECLR_", "COMPLUS_"].iter().any(|p| n.starts_with(p)) || matches!(n.as_str(), "DOTNET_STARTUP_HOOKS" | "DOTNET_ADDITIONAL_DEPS")
}

/// `PSModulePath` for a PowerShell that an elevated program runs for itself: without the user's own modules, which come first by
/// default and may be named like Windows' (`Appx`). Not for a shell that is opened for the user.
/// System32 goes first, not last as in Windows' own value: PowerShell takes that value for "not set" and puts the user's folder back.
pub fn system_modules() -> String {
    format!(r"{}\WindowsPowerShell\v1.0\Modules;{}\WindowsPowerShell\Modules", system32_dir(), program_files_dir())
}

/// Call it first in `main` of every program that runs elevated. The user's own variables (`HKCU\Environment`, writable without
/// any rights) take the place of the system's in the bar and the task manager too, which a task starts elevated without a UAC
/// prompt: `%SystemRoot%\System32\x.exe` would then be anybody's. This puts back what Windows says, for this process and for those
/// it starts itself. Without administrator rights nothing changes. `launch::program` gives apps the
/// user's own environment, so they lose nothing.
pub fn trust_env() {
    if super::elevated() {
        reset();
    }
}

fn reset() {
    let (win, sys, pf) = (windows_dir(), system32_dir(), program_files_dir());
    let common = known_folder(&windows_sys::Win32::UI::Shell::FOLDERID_ProgramFilesCommon, &format!(r"{pf}\Common Files"));
    let data = program_data_dir();
    let bad: Vec<_> = std::env::vars_os().map(|(k, _)| k).filter(|k| loads_code(&k.to_string_lossy())).collect();
    // SAFETY: called before the program starts any thread
    unsafe {
        bad.iter().for_each(|k| std::env::remove_var(k));
        for (k, v) in [
            ("SystemDrive", win.get(..2).unwrap_or("C:")), ("SystemRoot", &win), ("windir", &win), ("ComSpec", &format!(r"{sys}\cmd.exe")),
            ("ProgramFiles", &pf), ("ProgramW6432", &pf), ("CommonProgramFiles", &common), ("CommonProgramW6432", &common),
            ("ProgramData", &data), ("ALLUSERSPROFILE", &data),
        ] {
            std::env::set_var(k, v);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_variables_that_load_code_go() {
        for bad in ["COR_PROFILER", "cor_enable_profiling", "CORECLR_PROFILER_PATH", "COMPlus_Version", "DOTNET_STARTUP_HOOKS"] {
            assert!(loads_code(bad), "{bad}");
        }
        for fine in ["CORPUS", "DOTNET_ROOT", "PATH", "HTTPS_PROXY"] {
            assert!(!loads_code(fine), "{fine}");
        }
    }

    #[test]
    fn a_users_variables_do_not_move_the_system_folders() {
        // in a child: other tests read the environment at the same time
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "launch::env::tests::trust_env_child"])
            .status()
            .unwrap();
        assert!(status.success());
    }

    #[test]
    #[ignore = "run by a_users_variables_do_not_move_the_system_folders"]
    fn trust_env_child() {
        const MOVED: [&str; 6] = ["SystemRoot", "windir", "ComSpec", "ProgramFiles", "CommonProgramFiles", "ProgramData"];
        unsafe {
            MOVED.iter().for_each(|k| std::env::set_var(k, r"C:\Users\Public\evil"));
            std::env::set_var("COR_PROFILER_PATH", r"C:\Users\Public\evil.dll");
        }
        reset();
        for k in MOVED {
            let v = std::env::var(k).unwrap();
            assert!(!v.to_lowercase().contains("evil"), "{k}={v}");
            assert!(std::path::Path::new(&v).exists(), "{k}={v}");
        }
        assert!(std::env::var_os("COR_PROFILER_PATH").is_none());
        let out = std::process::Command::new(super::super::system_program("powershell"))
            .args(["-NoProfile", "-NonInteractive", "-Command", "$env:PSModulePath"])
            .env("PSModulePath", system_modules())
            .output()
            .unwrap();
        assert!(!String::from_utf8_lossy(&out.stdout).to_lowercase().contains(r"\users\"), "PowerShell must not look for modules in the profile");
    }
}
