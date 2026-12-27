//! The number that opens what the user has hidden. Only a digest of it is saved.

use std::time::{Duration, Instant};
use windows_sys::Win32::Security::Cryptography::{
    BCRYPT_ALG_HANDLE_HMAC_FLAG, BCRYPT_SHA256_ALGORITHM, BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptCloseAlgorithmProvider,
    BCryptDeriveKeyPBKDF2, BCryptGenRandom, BCryptOpenAlgorithmProvider,
};

const ROUNDS: u64 = 120_000;
const FREE_TRIES: u32 = 5;
const WAIT: Duration = Duration::from_secs(30);

fn digest(pin: &str, salt: &[u8]) -> Option<[u8; 32]> {
    let mut out = [0; 32];
    let mut algorithm = std::ptr::null_mut();
    // SAFETY: every pointer is to a buffer of the length given next to it, and the handle is closed once.
    let status = unsafe {
        let opened = BCryptOpenAlgorithmProvider(&mut algorithm, BCRYPT_SHA256_ALGORITHM, std::ptr::null(), BCRYPT_ALG_HANDLE_HMAC_FLAG);
        if opened != 0 {
            return None;
        }
        let made = BCryptDeriveKeyPBKDF2(
            algorithm, pin.as_ptr(), pin.len() as u32, salt.as_ptr(), salt.len() as u32, ROUNDS, out.as_mut_ptr(), out.len() as u32, 0,
        );
        BCryptCloseAlgorithmProvider(algorithm, 0);
        made
    };
    (status == 0).then_some(out)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// 4 to 12 digits.
pub fn is_good(pin: &str) -> bool {
    (4..=12).contains(&pin.len()) && pin.bytes().all(|b| b.is_ascii_digit())
}

/// What to save for a new number.
pub fn seal(pin: &str) -> Option<String> {
    let mut salt = [0u8; 16];
    // SAFETY: the buffer has the length given.
    let status = unsafe { BCryptGenRandom(std::ptr::null_mut(), salt.as_mut_ptr(), salt.len() as u32, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    let salt = Some(hex(&salt)).filter(|_| status == 0)?;
    Some(format!("{salt}:{}", hex(&digest(pin, salt.as_bytes())?)))
}

pub fn opens(pin: &str, sealed: &str) -> bool {
    let Some((salt, known)) = sealed.split_once(':') else { return false };
    digest(pin, salt.as_bytes()).is_some_and(|d| hex(&d) == known)
}

/// Makes guessing slow, also for someone who starts the program again.
pub struct Guard {
    failed: Instant,
}

impl Guard {
    pub fn new() -> Self {
        Self { failed: Instant::now() }
    }

    /// Seconds to wait after this many wrong ones.
    pub fn wait(&self, tries: u32) -> Option<u64> {
        let left = WAIT.saturating_sub(self.failed.elapsed());
        (tries >= FREE_TRIES && !left.is_zero()).then(|| left.as_secs_f64().ceil() as u64)
    }

    pub fn fail(&mut self) {
        self.failed = Instant::now();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_same_number_opens() {
        let sealed = seal("1234").unwrap();
        assert!(opens("1234", &sealed) && !opens("1235", &sealed) && !opens("1234", "") && !opens("", ":"));
        assert!(!sealed.contains("1234:") && sealed != seal("1234").unwrap());
        assert!(is_good("0000") && !is_good("123") && !is_good("12a4") && !is_good("1234567890123"));
    }

    #[test]
    fn guessing_takes_long() {
        let mut guard = Guard::new();
        assert_eq!((guard.wait(4), guard.wait(5)), (None, Some(30)));
        guard.failed = Instant::now().checked_sub(WAIT).unwrap();
        assert_eq!(guard.wait(9), None);
        guard.fail();
        assert!(guard.wait(9).is_some());
    }
}
