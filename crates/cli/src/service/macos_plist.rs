//! launchd owns the managed launcher, which owns the replaceable backend child.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]
use std::path::Path;

pub fn render(binary: &str, log: &str, working_dir: &Path, rushdino_home: &Path) -> String {
    fn xml(s: &str) -> String {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('\"', "&quot;")
            .replace('\'', "&apos;")
    }
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>Label</key><string>com.rushdino.agent</string>
<key>ProgramArguments</key><array><string>{}</string><string>start</string><string>--managed</string></array>
<key>EnvironmentVariables</key><dict><key>RUSHDINO_HOME</key><string>{}</string></dict>
<key>RunAtLoad</key><true/>
<key>KeepAlive</key><true/>
<key>ExitTimeOut</key><integer>60</integer>
<key>StandardOutPath</key><string>{}</string>
<key>StandardErrorPath</key><string>{}</string>
<key>WorkingDirectory</key><string>{}</string>
</dict></plist>
"#,
        xml(binary),
        xml(&rushdino_home.to_string_lossy()),
        xml(log),
        xml(log),
        xml(&working_dir.to_string_lossy())
    )
}

#[cfg(test)]
#[path = "macos_plist_tests.rs"]
mod tests;
