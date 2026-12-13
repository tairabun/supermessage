//! The only reader and writer of the model's API key: one generic password in the login keychain.

use security_framework::passwords::{
    delete_generic_password, get_generic_password, set_generic_password,
};

const SERVICE: &str = "app.supermessage.mac";
const ACCOUNT: &str = "model-api-key";

/// Where the API key is kept: the Keychain, or a test double.
pub trait KeyStore: Send + Sync {
    fn load(&self) -> Option<String>;
    /// `false` when the key could not be saved.
    fn save(&self, key: &str) -> bool;
    fn clear(&self);
}

pub struct Keychain;

impl KeyStore for Keychain {
    fn load(&self) -> Option<String> {
        String::from_utf8(get_generic_password(SERVICE, ACCOUNT).ok()?).ok()
    }

    fn save(&self, key: &str) -> bool {
        set_generic_password(SERVICE, ACCOUNT, key.as_bytes()).is_ok()
    }

    fn clear(&self) {
        let _ = delete_generic_password(SERVICE, ACCOUNT);
    }
}
