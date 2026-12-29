use std::path::Path;

use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE};
use winreg::RegKey;

pub const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
pub const VALUE_NAME: &str = "MordaWow";

pub fn read_value(name: &str) -> Option<String> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let key = hkcu.open_subkey_with_flags(RUN_KEY, KEY_READ).ok()?;
    key.get_value::<String, _>(name).ok()
}

pub fn write_value(name: &str, value: Option<&str>) -> Result<(), String> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let key = hkcu
        .open_subkey_with_flags(RUN_KEY, KEY_READ | KEY_WRITE)
        .map_err(|error| format!("не открыть ключ Run: {error}"))?;
    match value {
        Some(text) => key
            .set_value(name, &text.to_string())
            .map_err(|error| format!("не записать автозапуск: {error}")),
        None => match key.delete_value(name) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(format!("не удалить автозапуск: {error}")),
        },
    }
}

/// Есть ли наш ключ в реестре. Наружу пока не нужно: источник правды — конфиг,
/// который пишется только после успешной записи в реестр.
#[allow(dead_code)]
pub fn is_enabled() -> bool {
    read_value(VALUE_NAME).is_some()
}

/// Путь к exe в кавычках: в реестре пути с пробелами иначе не запускаются.
pub fn quoted_exe(exe: &Path) -> String {
    format!("\"{}\"", exe.display())
}

pub fn set_enabled(enabled: bool, exe: &Path) -> Result<(), String> {
    let quoted = quoted_exe(exe);
    write_value(
        VALUE_NAME,
        if enabled { Some(quoted.as_str()) } else { None },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exe_path_is_quoted() {
        assert_eq!(
            quoted_exe(Path::new(r"C:\Программы\Morda Assistant\morda.exe")),
            "\"C:\\Программы\\Morda Assistant\\morda.exe\""
        );
    }

    #[test]
    #[ignore = "нужен обычный токен пользователя: в песочнице агента HKCU недоступен"]
    fn registry_roundtrip_with_test_value() {
        let name = format!("MordaAssistantTest{}", std::process::id());
        assert!(read_value(&name).is_none());
        write_value(&name, Some("\"C:\\x\\morda.exe\"")).unwrap();
        assert_eq!(read_value(&name).as_deref(), Some("\"C:\\x\\morda.exe\""));
        write_value(&name, None).unwrap();
        assert!(read_value(&name).is_none());
    }
}
