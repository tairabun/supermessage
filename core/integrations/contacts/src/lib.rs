//! The only crate that calls Apple's Contacts framework: authorization, name lookup by address,
//! and change notifications. Tests use the [`fake`] double, so they never prompt or read the
//! user's contacts.

#[cfg(any(test, feature = "fake"))]
pub mod fake;
mod system;

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use crossbeam_channel::Receiver;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    NotDetermined,
    /// Denied or restricted.
    Denied,
    Authorized,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Contact {
    pub contact_id: String,
    /// The display name Contacts formats.
    pub name: String,
    pub details: Arc<ContactDetails>,
}

#[derive(
    Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize, specta::Type,
)]
pub struct ContactDetails {
    /// A local thumbnail as an image data URL. Never a network URL.
    pub photo: Option<String>,
    pub fields: Vec<ContactField>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, specta::Type)]
pub struct ContactField {
    pub kind: String,
    pub label: String,
    pub value: String,
}

/// A failed Contacts read, distinct from a successful read with no matches.
#[derive(Clone, Copy, Debug, thiserror::Error)]
#[error("contacts unavailable")]
pub struct ReadError;

/// What [`Contacts`] calls: the Contacts framework, or a test double.
pub trait Backend: Send + Sync {
    fn access(&self) -> Access;
    /// Shows the system prompt once, blocking until the user answers.
    fn request_access(&self) -> Access;
    /// Every phone number and email address in Contacts, with its contact.
    fn addresses(&self) -> Result<Vec<(String, Contact)>, ReadError>;
    /// Discards the saved snapshot before an automatic refresh.
    fn invalidate(&self);
    /// Receives `()` on each change to the user's contacts.
    fn changes(&self) -> Receiver<()>;
}

/// A cheap `Clone` handle to the user's contacts.
#[derive(Clone)]
pub struct Contacts(Arc<dyn Backend>);

impl Contacts {
    /// The Contacts framework. Registers for `CNContactStoreDidChangeNotification` for the life of
    /// the process, so call it once.
    pub fn system() -> Contacts {
        Contacts::new(system::System::new())
    }

    pub fn new(backend: impl Backend + 'static) -> Contacts {
        Contacts(Arc::new(backend))
    }

    pub fn access(&self) -> Access {
        self.0.access()
    }

    pub fn request_access(&self) -> Access {
        self.0.request_access()
    }

    /// Every phone number and email address in Contacts with its contact; empty unless authorized.
    pub fn addresses(&self) -> Result<Vec<(String, Contact)>, ReadError> {
        match self.access() {
            Access::Authorized => self.0.addresses(),
            _ => Ok(Vec::new()),
        }
    }

    /// The contacts matching `addresses`, keyed by normalized address; empty unless authorized.
    /// Without an exact match, international and national numbers match in either direction,
    /// only when the alternative identifies one contact.
    pub fn lookup<'a>(
        &self,
        addresses: impl IntoIterator<Item = &'a str>,
    ) -> Result<HashMap<String, Contact>, ReadError> {
        if self.access() != Access::Authorized {
            return Ok(HashMap::new());
        }
        let saved = self.0.addresses()?;
        let exact: HashMap<_, _> = saved.iter().map(|(a, c)| (normalize(a), c)).collect();
        let (mut local, mut international) = (HashMap::new(), HashMap::new());
        for (address, contact) in &saved {
            let address = normalize(address);
            if address.starts_with('+') {
                for alias in candidates(&address).filter(|a| !a.starts_with('+')) {
                    add_alias(&mut international, alias, contact);
                }
            } else {
                add_alias(&mut local, key(&address), contact);
            }
        }
        Ok(addresses
            .into_iter()
            .map(normalize)
            .filter_map(|address| {
                let contact = exact.get(&address).copied().or_else(|| {
                    if address.starts_with('+') {
                        candidates(&address).find_map(|alias| local.get(&alias).copied().flatten())
                    } else {
                        // Trunk zeros are ignored only while seven digits remain.
                        let alias = Some(key(&address)).filter(|alias| alias.len() >= 7)?;
                        local
                            .get(&alias)
                            .or_else(|| international.get(&alias))
                            .copied()
                            .flatten()
                    }
                })?;
                Some((address, (*contact).clone()))
            })
            .collect())
    }

    /// Forces the next lookup to read Contacts, even if a change notification was missed.
    pub fn invalidate(&self) {
        self.0.invalidate();
    }

    pub fn changes(&self) -> Receiver<()> {
        self.0.changes()
    }
}

fn add_alias<'a>(
    index: &mut HashMap<String, Option<&'a Contact>>,
    alias: String,
    contact: &'a Contact,
) {
    index
        .entry(alias)
        .and_modify(|saved| {
            if saved.is_some_and(|saved| saved.contact_id != contact.contact_id) {
                *saved = None;
            }
        })
        .or_insert(Some(contact));
}

/// The matching form of an address: an email or other identifier lowercased; a phone number
/// reduced to its leading `+` and digits.
pub fn normalize(address: &str) -> String {
    if address.contains('@') || address.chars().any(char::is_alphabetic) {
        return address.to_lowercase();
    }
    let plus = address.trim_start().starts_with('+').then_some('+');
    plus.into_iter()
        .chain(address.chars().filter(char::is_ascii_digit))
        .collect()
}

/// Whether two addresses are one person's, as [`Contacts::lookup`] matches them: equal once
/// [`normalize`]d, or a national number (seven digits or more) is an international one's without
/// its country code.
pub fn same(a: &str, b: &str) -> bool {
    let (a, b) = (normalize(a), normalize(b));
    let national = |full: &str, local: &str| {
        full.starts_with('+') && !local.starts_with('+') && {
            let local = key(local);
            local.len() >= 7 && candidates(full).skip(1).any(|alias| alias == local)
        }
    };
    a == b || national(&a, &b) || national(&b, &a)
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The form saved and looked-up addresses meet in: [`normalize`]d, and a number without `+`
/// stripped of leading (trunk) zeros.
fn key(address: &str) -> String {
    let address = normalize(address);
    if address.chars().all(|c| c.is_ascii_digit()) {
        address.trim_start_matches('0').into()
    } else {
        address
    }
}

/// The [`key`]s a normalized `address` matches, best first: its own, then for a `+` number its
/// digits, then its digits without the country code, while at least seven remain.
fn candidates(address: &str) -> impl Iterator<Item = String> + '_ {
    let digits = address
        .strip_prefix('+')
        .filter(|digits| digits.chars().all(|c| c.is_ascii_digit()))
        .unwrap_or_default();
    let national = [0, country_code_len(digits)]
        .into_iter()
        .filter_map(|code| digits.get(code..))
        .map(key)
        .filter(|key| key.len() >= 7);
    std::iter::once(key(address)).chain(national)
}

/// The length of the country code `digits` starts with. Country codes are prefix-free: `1` and
/// `7` are the only one-digit codes, these the only two-digit ones, and the rest have three.
fn country_code_len(digits: &str) -> usize {
    const TWO: &[&str] = &[
        "20", "27", "30", "31", "32", "33", "34", "36", "39", "40", "41", "43", "44", "45", "46",
        "47", "48", "49", "51", "52", "53", "54", "55", "56", "57", "58", "60", "61", "62", "63",
        "64", "65", "66", "81", "82", "84", "86", "90", "91", "92", "93", "94", "95", "98",
    ];
    if digits.starts_with(['1', '7']) {
        1
    } else if digits.get(..2).is_some_and(|two| TWO.contains(&two)) {
        2
    } else {
        3
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_persons_addresses_are_the_same() {
        assert!(same("+1 (555) 555-0101", "+15555550101"));
        assert!(
            same("(555) 555-0101", "+15555550101"),
            "without its country code"
        );
        assert!(same("+44 20 7946 0958", "020 7946 0958"), "a trunk zero");
        assert!(same("Alex@Example.com", "alex@example.com"));
        assert!(
            !same("+4915555550101", "+15555550101"),
            "another country code"
        );
        assert!(!same("555-0101", "+15555550101"), "too few digits");
        assert!(!same("+15555550101", "+15555550102"));
    }

    #[test]
    fn addresses_normalize_for_matching() {
        assert_eq!(normalize("+1 (555) 555-0101"), "+15555550101");
        assert_eq!(normalize("555.555.0101"), "5555550101");
        assert_eq!(normalize("Alex@Example.COM"), "alex@example.com");
        assert_eq!(normalize("urn:biz:ABC"), "urn:biz:abc");
    }

    #[test]
    fn lookup_matches_normalized_addresses_only_when_authorized() {
        let fake = fake::FakeContacts::default();
        fake.add("+15555550101", "c1", "Alex Kim");
        let contacts = Contacts::new(fake.clone());
        assert!(
            contacts.lookup(["+15555550101"]).unwrap().is_empty(),
            "not determined"
        );
        assert_eq!(contacts.request_access(), Access::Authorized);
        let found = contacts
            .lookup(["+1 555 555 0101", "sam@example.com"])
            .unwrap();
        assert_eq!(
            found,
            HashMap::from([(
                "+15555550101".into(),
                Contact {
                    contact_id: "c1".into(),
                    name: "Alex Kim".into(),
                    details: Arc::default(),
                }
            )])
        );
        fake.set_access(Access::Denied);
        assert!(contacts.lookup(["+15555550101"]).unwrap().is_empty());
    }

    #[test]
    fn numbers_match_without_a_country_code() {
        let fake = fake::FakeContacts::default();
        fake.add("(555) 555-0102", "c2", "Sam Lee");
        fake.add("090-1234-5678", "c3", "Yui Sato");
        fake.add("12345", "c4", "Short Code");
        fake.add("1 901 234 5678", "c5", "Memphis");
        fake.add("020 7946 0123", "c6", "London");
        fake.add("2079460123", "c7", "Saved without the trunk zero");
        let contacts = Contacts::new(fake);
        contacts.request_access();
        let found = contacts
            .lookup([
                "+15555550102",
                "+819012345678",
                "+112345",
                "+19012345678",
                "02079460123",
                "2079460123",
            ])
            .unwrap();
        let ids = |address: &str| found.get(address).map(|c| c.contact_id.as_str());
        assert_eq!(ids("+15555550102"), Some("c2"));
        assert_eq!(
            ids("+819012345678"),
            Some("c3"),
            "only Japan's whole code, 81, is dropped"
        );
        assert_eq!(ids("+112345"), None, "too few digits left");
        assert_eq!(ids("+19012345678"), Some("c5"));
        assert_eq!(ids("02079460123"), Some("c6"), "an exact match wins");
        assert_eq!(ids("2079460123"), Some("c7"));
    }

    #[test]
    fn trunk_zeros_are_ignored_only_while_seven_digits_remain() {
        let fake = fake::FakeContacts::default();
        fake.add("0123456", "short", "Short");
        fake.add("01234567", "long", "Long");
        let contacts = Contacts::new(fake);
        contacts.request_access();
        let found = contacts.lookup(["0123456", "00123456", "1234567"]).unwrap();
        let ids = |address: &str| found.get(address).map(|c| c.contact_id.as_str());
        assert_eq!(ids("0123456"), Some("short"), "an exact match always wins");
        assert_eq!(ids("00123456"), None, "six digits remain");
        assert_eq!(ids("1234567"), Some("long"));
    }

    #[test]
    fn international_numbers_match_national_queries_without_guessing_between_people() {
        let fake = fake::FakeContacts::default();
        fake.add("+81 90 1234 5678", "yui", "Yui");
        fake.add("+1 555 555 0101", "alex", "Alex");
        fake.add("+44 555 555 0101", "other", "Other");
        fake.add("Alex@Example.COM", "alex", "Alex");
        let contacts = Contacts::new(fake.clone());
        contacts.request_access();
        let found = contacts
            .lookup([
                "09012345678",
                "819012345678",
                "5555550101",
                "+15555550101",
                "+335555550101",
                "alex@example.com",
            ])
            .unwrap();
        assert_eq!(found["09012345678"].contact_id, "yui");
        assert_eq!(found["819012345678"].contact_id, "yui");
        assert!(
            !found.contains_key("5555550101"),
            "two different contacts share this national number"
        );
        assert_eq!(
            found["+15555550101"].contact_id, "alex",
            "an exact match wins"
        );
        assert!(
            !found.contains_key("+335555550101"),
            "country codes must not be confused"
        );
        assert_eq!(found["alex@example.com"].contact_id, "alex");
        fake.add("5555550101", "local", "Local");
        contacts.invalidate();
        assert_eq!(
            contacts.lookup(["5555550101"]).unwrap()["5555550101"].contact_id,
            "local"
        );
    }

    #[test]
    fn a_failed_read_is_not_a_successful_empty_address_book() {
        let fake = fake::FakeContacts::default();
        let contacts = Contacts::new(fake.clone());
        contacts.request_access();
        fake.set_unavailable(true);
        assert!(contacts.lookup(["alex@example.com"]).is_err());
        fake.set_unavailable(false);
        assert!(contacts.lookup(["alex@example.com"]).unwrap().is_empty());
    }
}
