//! Use Git Bash on Windows rather than the unrelated WSL launcher on PATH.
pub fn command() -> std::process::Command {
    #[cfg(windows)]
    {
        let executable = std::process::Command::new("git")
            .arg("--exec-path")
            .output()
            .ok()
            .filter(|output| output.status.success())
            .and_then(|output| String::from_utf8(output.stdout).ok())
            .and_then(|directory| {
                std::path::Path::new(directory.trim())
                    .ancestors()
                    .map(|root| root.join("bin").join("bash.exe"))
                    .find(|path| path.is_file())
            })
            .or_else(|| {
                std::env::var_os("ProgramFiles")
                    .map(|root| {
                        std::path::PathBuf::from(root)
                            .join("Git")
                            .join("bin")
                            .join("bash.exe")
                    })
                    .filter(|path| path.is_file())
            })
            .expect("Git Bash not found: install Git for Windows with its bin/bash.exe shell");
        std::process::Command::new(executable)
    }
    #[cfg(not(windows))]
    std::process::Command::new("bash")
}
