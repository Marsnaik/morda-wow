//! Открытие новости в браузере по умолчанию.
//!
//! Сначала пробуем запустить браузер напрямую по команде из реестра — так
//! работает даже там, где оболочка Windows ничего не запускает. Если не
//! вышло, отдаём ссылку оболочке через `ShellExecuteEx`.

use windows::core::PCWSTR;
use windows::Win32::UI::Shell::{
    ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

/// Открывает ссылку в браузере. Возвращает `true`, если что-то запустилось.
pub fn open(url: &str) -> bool {
    if !is_web_url(url) {
        return false;
    }
    if let Some(command) = default_browser_command(url) {
        if run_command_line(&command) {
            return true;
        }
    }
    shell_execute(url)
}

fn is_web_url(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}

fn default_browser_command(url: &str) -> Option<String> {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let choice = hkcu
        .open_subkey(
            r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations\https\UserChoice",
        )
        .ok()?;
    let prog_id: String = choice.get_value("ProgId").ok()?;

    let user_path = format!(r"Software\Classes\{prog_id}\shell\open\command");
    let machine_path = format!(r"{prog_id}\shell\open\command");
    let command = hkcu
        .open_subkey(&user_path)
        .and_then(|key| key.get_value::<String, _>(""))
        .or_else(|_| {
            winreg::RegKey::predef(winreg::enums::HKEY_CLASSES_ROOT)
                .open_subkey(&machine_path)
                .and_then(|key| key.get_value::<String, _>(""))
        })
        .ok()?;

    Some(
        command
            .replace("\"%1\"", &format!("\"{url}\""))
            .replace("%1", url)
            .replace("%L", url),
    )
}

fn run_command_line(command: &str) -> bool {
    use windows::core::PWSTR;
    use windows::Win32::System::Threading::{CreateProcessW, PROCESS_INFORMATION, STARTUPINFOW};

    let mut line: Vec<u16> = command.encode_utf16().chain(std::iter::once(0)).collect();
    let startup = STARTUPINFOW {
        cb: std::mem::size_of::<STARTUPINFOW>() as u32,
        ..Default::default()
    };
    let mut process = PROCESS_INFORMATION::default();
    let created = unsafe {
        CreateProcessW(
            None,
            Some(PWSTR(line.as_mut_ptr())),
            None,
            None,
            false,
            Default::default(),
            None,
            None,
            &startup,
            &mut process,
        )
    }
    .is_ok();
    if !created {
        return false;
    }
    unsafe {
        let _ = windows::Win32::Foundation::CloseHandle(process.hThread);
        let _ = windows::Win32::Foundation::CloseHandle(process.hProcess);
    }
    true
}

fn shell_execute(url: &str) -> bool {
    use windows::Win32::Foundation::WAIT_TIMEOUT;
    use windows::Win32::System::Threading::WaitForSingleObject;

    let operation: Vec<u16> = "open".encode_utf16().chain(std::iter::once(0)).collect();
    let target: Vec<u16> = url.encode_utf16().chain(std::iter::once(0)).collect();
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI,
        lpVerb: PCWSTR(operation.as_ptr()),
        lpFile: PCWSTR(target.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    if unsafe { ShellExecuteExW(&mut info) }.is_err() {
        return false;
    }
    if info.hProcess.is_invalid() {
        return false;
    }
    let alive = unsafe { WaitForSingleObject(info.hProcess, 500) } == WAIT_TIMEOUT;
    unsafe {
        let _ = windows::Win32::Foundation::CloseHandle(info.hProcess);
    }
    alive
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_urls_are_opened() {
        assert!(is_web_url("https://www.noob-club.ru/index.php?topic=1.0"));
        assert!(is_web_url("http://example.com"));
        assert!(!is_web_url("file:///C:/secret.txt"));
        assert!(!is_web_url("javascript:alert(1)"));
        assert!(!is_web_url(""));
    }

    #[test]
    fn browser_command_is_read_from_registry_without_launching() {
        // команда либо есть, либо её нет, но паники быть не должно
        if let Some(command) = default_browser_command("https://example.com") {
            assert!(command.contains("http") || command.contains('%'));
        }
    }
}
