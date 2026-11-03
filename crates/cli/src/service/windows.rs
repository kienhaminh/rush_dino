//! Per-user native Windows startup through Task Scheduler.
use super::ServiceManager;
use base64::Engine;
use rushdino_common::{init, AppError, Result};
use std::{
    fs,
    path::PathBuf,
    process::Command,
    time::{Duration, Instant},
};

pub struct WindowsManager;

fn literal(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

fn task_name() -> String {
    let home = init::default_home_dir();
    let digest = rushdino_common::digest::sha256_hex(home.as_os_str().as_encoded_bytes());
    format!("RushDino-{}", &digest[..16])
}

fn run(script: &str) -> Result<std::process::Output> {
    let bytes: Vec<_> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
    Ok(Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-EncodedCommand", &encoded])
        .output()?)
}

fn service_dir() -> PathBuf {
    init::default_home_dir().join("service")
}

impl ServiceManager for WindowsManager {
    fn is_running(&self) -> bool {
        run(&format!("$t = Get-ScheduledTask -TaskName {} -ErrorAction SilentlyContinue; if ($t -and $t.State -eq 'Running') {{ exit 0 }}; exit 1", literal(&task_name())))
            .is_ok_and(|out| out.status.success())
    }

    fn install_and_start(&self, binary: &str, log: &str) -> Result<()> {
        if self.is_running() {
            self.stop()?;
        }
        fs::create_dir_all(service_dir())?;
        if let Some(parent) = std::path::Path::new(log).parent() {
            fs::create_dir_all(parent)?;
        }
        let marker = service_dir().join("stop-request");
        if marker.exists() {
            fs::remove_file(marker)?;
        }
        let script_path = service_dir().join("run.ps1");
        let content = format!("$env:RUSHDINO_HOME = {}\r\n$env:RUSHDINO_NATIVE_SERVICE = '1'\r\n& {} start --foreground *>> {}\r\nexit $LASTEXITCODE\r\n",
            literal(&init::default_home_dir().to_string_lossy()), literal(binary), literal(log));
        // UTF-8 BOM lets Windows PowerShell 5.1 preserve non-ASCII user paths.
        fs::write(
            &script_path,
            [b"\xef\xbb\xbf".as_slice(), content.as_bytes()].concat(),
        )?;
        let arguments = format!(
            "-NoProfile -NonInteractive -ExecutionPolicy Bypass -File \"{}\"",
            script_path.display()
        );
        let name = literal(&task_name());
        let out = run(&format!(
            r#"
$ErrorActionPreference = 'Stop'
$user = [Security.Principal.WindowsIdentity]::GetCurrent().Name
$action = New-ScheduledTaskAction -Execute 'powershell.exe' -Argument {}
$trigger = New-ScheduledTaskTrigger -AtLogOn -User $user
$principal = New-ScheduledTaskPrincipal -UserId $user -LogonType Interactive -RunLevel Limited
$settings = New-ScheduledTaskSettingsSet -ExecutionTimeLimit ([TimeSpan]::Zero) -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -RestartCount 3 -RestartInterval (New-TimeSpan -Minutes 1)
Register-ScheduledTask -TaskName {name} -Action $action -Trigger $trigger -Principal $principal -Settings $settings -Force | Out-Null
Start-ScheduledTask -TaskName {name}
"#,
            literal(&arguments)
        ))?;
        if !out.status.success() {
            return Err(AppError::Agent(format!("cannot register the Windows login task: {}. Use `rushdino start --foreground` if Task Scheduler is restricted", String::from_utf8_lossy(&out.stderr).trim())));
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if self.is_running() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        Err(AppError::Agent(
            "Windows task did not start; inspect the RushDino log".into(),
        ))
    }

    fn stop(&self) -> Result<()> {
        if !self.is_running() {
            return Ok(());
        }
        fs::create_dir_all(service_dir())?;
        fs::write(service_dir().join("stop-request"), b"stop")?;
        let deadline = Instant::now() + Duration::from_secs(60);
        while Instant::now() < deadline {
            if !self.is_running() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        Err(AppError::Agent(
            "Windows task did not finish graceful shutdown within 60 seconds; inspect the log"
                .into(),
        ))
    }

    fn status_line(&self) -> String {
        format!(
            "Windows login task {}: {}",
            task_name(),
            if self.is_running() {
                "running"
            } else {
                "stopped"
            }
        )
    }
}
