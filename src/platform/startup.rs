//! Open the system's startup editor without changing any login items.
use std::process::Command;

#[cfg(target_os = "macos")]
pub fn open() -> bool {
    Command::new("/usr/bin/open")
        .arg("x-apple.systempreferences:com.apple.LoginItems-Settings.extension")
        .status()
        .is_ok_and(|status| status.success())
}

#[cfg(target_os = "windows")]
pub fn open() -> bool {
    Command::new("explorer.exe")
        .arg("shell:startup")
        .spawn()
        .is_ok()
}

#[cfg(target_os = "linux")]
pub fn open() -> bool {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP")
        .unwrap_or_default()
        .to_lowercase();
    let mut editors: [(&str, &str, &[&str]); 7] = [
        ("gnome", "gnome-session-properties", &[]),
        ("kde", "kcmshell6", &["kcm_autostart"]),
        ("kde", "kcmshell5", &["kcm_autostart"]),
        ("xfce", "xfce4-session-settings", &[]),
        ("mate", "mate-session-properties", &[]),
        ("cinnamon", "cinnamon-settings", &["startup"]),
        ("gnome", "gnome-tweaks", &[]),
    ];
    editors.sort_by_key(|(name, _, _)| !desktop.contains(name));
    for (_, program, args) in editors {
        if let Ok(mut child) = Command::new(program).args(args).spawn() {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            return true;
        }
    }
    directories::BaseDirs::new().is_some_and(|dirs| {
        let path = dirs.config_dir().join("autostart");
        path.is_dir()
            && Command::new("xdg-open")
                .arg(path)
                .status()
                .is_ok_and(|s| s.success())
    })
}
