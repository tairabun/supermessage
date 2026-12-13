//! An in-memory [`Backend`] for tests: never prompts and never reads the user's contacts.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use crossbeam_channel::Receiver;
use sm_infra::Bus;

use crate::{Access, Backend, Contact, ContactDetails, ReadError, lock, normalize};

/// Starts `NotDetermined`; `request_access` grants. Clones share one state.
#[derive(Clone)]
pub struct FakeContacts(Arc<State>);

struct State {
    access: Mutex<Access>,
    people: Mutex<HashMap<String, Contact>>,
    saved: Mutex<Option<Vec<(String, Contact)>>>,
    unavailable: Mutex<bool>,
    bus: Bus<()>,
}

impl Default for FakeContacts {
    fn default() -> Self {
        FakeContacts(Arc::new(State {
            access: Mutex::new(Access::NotDetermined),
            people: Mutex::default(),
            saved: Mutex::default(),
            unavailable: Mutex::new(false),
            bus: Bus::new(),
        }))
    }
}

impl FakeContacts {
    /// Adds or renames the contact with `address`, as an edit in Contacts would, without notifying.
    pub fn add(&self, address: &str, contact_id: &str, name: &str) {
        let mut people = lock(&self.0.people);
        let address = normalize(address);
        let details = people
            .get(&address)
            .filter(|c| c.contact_id == contact_id)
            .map(|c| c.details.clone())
            .unwrap_or_default();
        let contact = Contact {
            contact_id: contact_id.into(),
            name: name.into(),
            details,
        };
        people.insert(address, contact);
    }

    pub fn set_access(&self, access: Access) {
        *lock(&self.0.access) = access;
    }

    pub fn remove(&self, address: &str) {
        lock(&self.0.people).remove(&normalize(address));
    }

    pub fn set_details(&self, address: &str, details: ContactDetails) {
        lock(&self.0.people)
            .get_mut(&normalize(address))
            .expect("contact exists")
            .details = Arc::new(details);
    }

    /// Simulates a temporary failure to enumerate Contacts.
    pub fn set_unavailable(&self, unavailable: bool) {
        *lock(&self.0.unavailable) = unavailable;
    }

    /// Posts a change notification.
    pub fn notify(&self) {
        self.invalidate();
        self.0.bus.emit(());
    }
}

impl Backend for FakeContacts {
    fn access(&self) -> Access {
        let access = *lock(&self.0.access);
        if access != Access::Authorized {
            self.invalidate();
        }
        access
    }

    fn request_access(&self) -> Access {
        let mut access = lock(&self.0.access);
        if *access == Access::NotDetermined {
            *access = Access::Authorized;
        }
        *access
    }

    fn addresses(&self) -> Result<Vec<(String, Contact)>, ReadError> {
        let mut saved = lock(&self.0.saved);
        if let Some(saved) = saved.as_ref() {
            return Ok(saved.clone());
        }
        if *lock(&self.0.unavailable) {
            return Err(ReadError);
        }
        let found: Vec<_> = lock(&self.0.people).clone().into_iter().collect();
        *saved = Some(found.clone());
        Ok(found)
    }

    fn invalidate(&self) {
        *lock(&self.0.saved) = None;
    }

    fn changes(&self) -> Receiver<()> {
        self.0.bus.subscribe()
    }
}
