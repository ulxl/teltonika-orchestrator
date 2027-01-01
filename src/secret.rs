//! Encrypts saved passwords for the current Windows account.
use base64::Engine;

const PREFIX: &str = "encrypted:v1:";

pub fn is_sealed(text: &str) -> bool {
    text.starts_with(PREFIX)
}

/// Encrypts a password. Text that is already encrypted stays as it is.
pub fn seal(text: &str) -> std::io::Result<String> {
    if is_sealed(text) {
        return Ok(text.to_string());
    }
    Ok(format!("{}{}", PREFIX, base64::engine::general_purpose::STANDARD.encode(windows_crypt(text.as_bytes(), true)?)))
}

/// Returns the password, or `None` when it belongs to another Windows account or is damaged.
pub fn open(text: &str) -> Option<String> {
    let Some(data) = text.strip_prefix(PREFIX) else { return Some(text.to_string()) };
    let bytes = base64::engine::general_purpose::STANDARD.decode(data).ok()?;
    String::from_utf8(windows_crypt(&bytes, false).ok()?).ok()
}

fn windows_crypt(input: &[u8], encrypt: bool) -> std::io::Result<Vec<u8>> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB};

    let source = CRYPT_INTEGER_BLOB { cbData: u32::try_from(input.len()).map_err(std::io::Error::other)?, pbData: input.as_ptr() as *mut u8 };
    let mut result = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
    // SAFETY: `source` points to `input`, which outlives the call and is only read. On success Windows
    // returns a buffer of `cbData` bytes, which is copied once and then freed.
    unsafe {
        let done = if encrypt {
            CryptProtectData(&source, null(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut result)
        } else {
            CryptUnprotectData(&source, null_mut(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut result)
        };
        if done == 0 {
            return Err(std::io::Error::last_os_error());
        }
        let bytes = if result.cbData == 0 { Vec::new() } else { std::slice::from_raw_parts(result.pbData, result.cbData as usize).to_vec() };
        LocalFree(result.pbData.cast());
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords_survive_encryption() {
        for text in ["p!", "rahasia, 123!", "пароль"] {
            let sealed = seal(text).unwrap();
            assert!(is_sealed(&sealed) && !sealed.contains(text));
            assert_eq!(seal(&sealed).unwrap(), sealed);
            assert_eq!(open(&sealed).as_deref(), Some(text));
        }
        assert_eq!(open("typed by hand").as_deref(), Some("typed by hand"));
        assert_eq!(open("encrypted:v1:AAAA"), None);
        assert_eq!(open("encrypted:v1:?"), None);
    }
}
