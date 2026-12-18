//! The Windows window: a fixed PowerShell script that draws a form and reads the words on
//! standard input.

use std::path::PathBuf;
use std::process::Command;

use zeroize::Zeroizing;

use super::{Ask, Window, debug_stub, joined};

/// What the script reads first: the kind of window, then its title, text and button label.
/// No line ends and no double quotes, so it passes as one argument unchanged.
const WORDS: &str = "$ErrorActionPreference='Stop';\
$read=New-Object IO.StreamReader([Console]::OpenStandardInput(),(New-Object Text.UTF8Encoding($false)));\
$w=$read.ReadToEnd().Split([char]31);";

/// Exit 0 is the yes button, 10 is no, and 2 a script that failed.
const FORM: &str = "Add-Type -AssemblyName System.Windows.Forms,System.Drawing;\
[Windows.Forms.Application]::EnableVisualStyles();\
$f=New-Object Windows.Forms.Form;\
$f.Text=$w[1];$f.TopMost=$true;$f.StartPosition='CenterScreen';$f.FormBorderStyle='FixedDialog';\
$f.MinimizeBox=$false;$f.MaximizeBox=$false;$f.ClientSize=New-Object Drawing.Size(560,320);\
$shown=New-Object Windows.Forms.TextBox;\
$shown.Multiline=$true;$shown.ReadOnly=$true;$shown.ScrollBars='Vertical';\
$shown.Text=$w[2].Replace([string][char]10,[Environment]::NewLine);\
$shown.SetBounds(12,12,536,$(if($w[0] -eq 'type'){220}else{254}));$f.Controls.Add($shown);\
$line=New-Object Windows.Forms.TextBox;\
if($w[0] -eq 'type'){$line.SetBounds(12,242,536,24);$f.Controls.Add($line)};\
$yes=New-Object Windows.Forms.Button;$yes.Text=$w[3];$yes.DialogResult='OK';\
$yes.SetBounds(428,280,120,28);$f.Controls.Add($yes);\
$no=New-Object Windows.Forms.Button;$no.Text='Not now';$no.DialogResult='Cancel';\
$no.SetBounds(300,280,120,28);$f.Controls.Add($no);\
$f.CancelButton=$no;$f.AcceptButton=$(if($w[0] -eq 'type'){$yes}else{$no});\
$f.ActiveControl=$(if($w[0] -eq 'type'){$line}else{$no});\
$t=New-Object Windows.Forms.Timer;$t.Interval=300000;\
$t.add_Tick({$f.DialogResult='Cancel'});$t.Start();\
if($f.ShowDialog() -ne 'OK'){exit 10};\
if($w[0] -eq 'type'){$b=[Text.Encoding]::UTF8.GetBytes($line.Text);\
$o=[Console]::OpenStandardOutput();$o.Write($b,0,$b.Length);$o.Flush()};\
exit 0";

fn program() -> PathBuf {
    debug_stub("BRAIN_POWERSHELL").unwrap_or_else(|| {
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
        PathBuf::from(root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe")
    })
}

/// The PowerShell window of `ask`, for Windows.
pub fn powershell_window(ask: &Ask<'_>) -> Window {
    let kind = match ask {
        Ask::Confirm { .. } => "confirm",
        Ask::Show { .. } => "show",
        Ask::Type { .. } => "type",
    };
    let [title, text, yes] = ask.words();
    let text = Zeroizing::new(text.replace("\r\n", "\n"));
    let script = format!(
        "{WORDS}try{{{FORM}}}catch{{[Console]::Error.WriteLine($_.Exception.Message);exit 2}}"
    );
    Window {
        program: program(),
        args: ["-NoProfile", "-NonInteractive", "-STA", "-Command", &script]
            .map(str::to_string)
            .to_vec(),
        stdin: joined(&[kind, title, &text, yes]),
    }
}

pub(super) fn said_no(code: Option<i32>) -> bool {
    code == Some(10)
}

/// Whether PowerShell is there and this session has a desktop: a service and a remote shell have a
/// window station nobody sees. A test's stub stands for both.
pub(super) fn supported() -> bool {
    program().is_file() && (debug_stub("BRAIN_POWERSHELL").is_some() || desktop())
}

#[cfg(windows)]
fn desktop() -> bool {
    use windows_sys::Win32::System::StationsAndDesktops::{
        GetProcessWindowStation, GetUserObjectInformationW, UOI_FLAGS, USEROBJECTFLAGS,
    };
    const WSF_VISIBLE: u32 = 1;
    let mut flags = USEROBJECTFLAGS {
        fInherit: 0,
        fReserved: 0,
        dwFlags: 0,
    };
    let size = u32::try_from(size_of::<USEROBJECTFLAGS>()).expect("a struct of three words");
    // SAFETY: the station handle is this process's own and is not closed; the buffer is the size
    // it is said to be.
    let got = unsafe {
        GetUserObjectInformationW(
            GetProcessWindowStation(),
            UOI_FLAGS,
            (&raw mut flags).cast(),
            size,
            std::ptr::null_mut(),
        )
    };
    got != 0 && flags.dwFlags & WSF_VISIBLE != 0
}

#[cfg(not(windows))]
fn desktop() -> bool {
    false
}

/// The window's process gets no console of its own: the daemon has none to share.
#[cfg(windows)]
pub(super) fn without_console(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
pub(super) fn without_console(_: &mut Command) {}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    /// .NET asks the same of the window station, and a child has its parent's.
    #[test]
    fn a_desktop_is_what_windows_calls_an_interactive_session() {
        let out = Command::new(program())
            .args(["-NoProfile", "-Command", "[Environment]::UserInteractive"])
            .output()
            .unwrap();
        assert!(out.status.success());
        assert_eq!(
            desktop(),
            String::from_utf8_lossy(&out.stdout).trim() == "True"
        );
    }
}
