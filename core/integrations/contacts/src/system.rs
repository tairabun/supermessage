//! The Contacts framework through `objc2-contacts`: the only `unsafe` code in this crate, each
//! block one Objective-C call.

use std::{
    ptr::NonNull,
    sync::{Arc, Mutex, PoisonError},
};

use block2::RcBlock;
use crossbeam_channel::{Receiver, bounded};
use objc2::{
    AnyThread,
    rc::{Retained, autoreleasepool},
    runtime::{Bool, ProtocolObject},
};
use objc2_contacts::{
    CNAuthorizationStatus, CNContact, CNContactBirthdayKey, CNContactDatesKey,
    CNContactDepartmentNameKey, CNContactEmailAddressesKey, CNContactFetchRequest,
    CNContactFormatter, CNContactFormatterStyle, CNContactInstantMessageAddressesKey,
    CNContactJobTitleKey, CNContactNicknameKey, CNContactNonGregorianBirthdayKey,
    CNContactOrganizationNameKey, CNContactPhoneNumbersKey, CNContactPostalAddressesKey,
    CNContactRelationsKey, CNContactSocialProfilesKey, CNContactStore,
    CNContactStoreDidChangeNotification, CNContactThumbnailImageDataKey, CNContactUrlAddressesKey,
    CNEntityType, CNLabeledValue, CNPostalAddressFormatter, CNPostalAddressFormatterStyle,
    CNSocialProfile,
};
use objc2_foundation::{
    NSArray, NSCopying, NSDataBase64EncodingOptions, NSDateComponentUndefined, NSDateComponents,
    NSError, NSNotification, NSNotificationCenter, NSSecureCoding, NSString,
};
use sm_infra::Bus;

use crate::{Access, Backend, Contact, ContactDetails, ContactField, ReadError, lock};

pub(crate) struct System {
    bus: Arc<Bus<()>>,
    /// Every address in Contacts, read once (reading takes about half a second) and dropped on a
    /// change notification, received through `changes`, or a loss of access.
    saved: Mutex<Option<Vec<(String, Contact)>>>,
    changes: Receiver<()>,
}

#[allow(unsafe_code)]
fn store() -> Retained<CNContactStore> {
    // SAFETY: `new` has no preconditions; CNContactStore is thread safe.
    unsafe { CNContactStore::new() }
}

impl System {
    #[allow(unsafe_code)]
    pub(crate) fn new() -> System {
        let bus = Arc::new(Bus::new());
        let sender = bus.clone();
        let block = RcBlock::new(move |_: NonNull<NSNotification>| sender.emit(()));
        // SAFETY: the name is Contacts' constant NSString; with no object filter and no queue, the
        // block runs on the posting thread, and it only emits on a thread-safe `Bus`.
        unsafe {
            NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
                Some(CNContactStoreDidChangeNotification),
                None,
                None,
                &block,
            );
        }
        // The center keeps the observer for the life of the process; a live store keeps Contacts
        // posting changes to it.
        std::mem::forget(store());
        System {
            changes: bus.subscribe(),
            bus,
            saved: Mutex::default(),
        }
    }
}

impl Backend for System {
    #[allow(unsafe_code)]
    fn access(&self) -> Access {
        // SAFETY: a thread-safe class method taking a valid entity type.
        let access = match unsafe {
            CNContactStore::authorizationStatusForEntityType(CNEntityType::Contacts)
        } {
            CNAuthorizationStatus::NotDetermined => Access::NotDetermined,
            CNAuthorizationStatus::Authorized | CNAuthorizationStatus::Limited => {
                Access::Authorized
            }
            _ => Access::Denied,
        };
        if access != Access::Authorized {
            *lock(&self.saved) = None;
        }
        access
    }

    #[allow(unsafe_code)]
    fn request_access(&self) -> Access {
        let (sender, answered) = bounded(1);
        let block = RcBlock::new(move |_: Bool, _: *mut NSError| {
            let _ = sender.send(());
        });
        let store = store();
        // SAFETY: the completion handler may run on any queue; it only sends on a channel.
        unsafe {
            store.requestAccessForEntityType_completionHandler(CNEntityType::Contacts, &block)
        };
        let _ = answered.recv();
        self.access()
    }

    fn addresses(&self) -> Result<Vec<(String, Contact)>, ReadError> {
        let mut saved = lock(&self.saved);
        if self.changes.try_iter().count() > 0 {
            *saved = None;
        }
        if saved.is_none() {
            *saved = read_all();
        }
        saved.clone().ok_or(ReadError)
    }

    fn invalidate(&self) {
        *lock(&self.saved) = None;
    }

    fn changes(&self) -> Receiver<()> {
        self.bus.subscribe()
    }
}

/// Every phone number and email address in Contacts, with its contact; `None` if reading failed.
/// Contacts' phone-number predicate finds nothing on macOS, so names are matched against every
/// contact instead.
#[allow(unsafe_code)]
fn read_all() -> Option<Vec<(String, Contact)>> {
    // SAFETY: a class method taking a valid style.
    let name_keys = unsafe {
        CNContactFormatter::descriptorForRequiredKeysForStyle(CNContactFormatterStyle::FullName)
    };
    // SAFETY: Contacts' constant NSStrings, read-only statics.
    let field_keys = unsafe {
        [
            CNContactPhoneNumbersKey,
            CNContactEmailAddressesKey,
            CNContactBirthdayKey,
            CNContactNonGregorianBirthdayKey,
            CNContactDatesKey,
            CNContactNicknameKey,
            CNContactOrganizationNameKey,
            CNContactDepartmentNameKey,
            CNContactJobTitleKey,
            CNContactPostalAddressesKey,
            CNContactUrlAddressesKey,
            CNContactRelationsKey,
            CNContactSocialProfilesKey,
            CNContactInstantMessageAddressesKey,
            CNContactThumbnailImageDataKey,
        ]
    };
    let mut keys = vec![&*name_keys];
    keys.extend(field_keys.into_iter().map(ProtocolObject::from_ref));
    let keys = NSArray::from_slice(&keys);
    // SAFETY: an initializer taking valid key descriptors.
    let request = unsafe {
        CNContactFetchRequest::initWithKeysToFetch(CNContactFetchRequest::alloc(), &keys)
    };
    let found = Mutex::new(Vec::new());
    let block = RcBlock::new(|contact: NonNull<CNContact>, _: NonNull<Bool>| {
        // A pool per contact, so the framework's temporaries never pile up on the worker.
        autoreleasepool(|_| {
            // SAFETY: Contacts passes a valid contact for the duration of the call.
            let contact = unsafe { contact.as_ref() };
            // SAFETY: `contact` was fetched with the formatter's required keys, phone numbers,
            // and email addresses; `identifier` is always fetched.
            let (name, contact_id, phones, emails) = unsafe {
                (
                    CNContactFormatter::stringFromContact_style(
                        contact,
                        CNContactFormatterStyle::FullName,
                    ),
                    contact.identifier(),
                    contact.phoneNumbers(),
                    contact.emailAddresses(),
                )
            };
            // SAFETY: labeled values Contacts returned, holding a CNPhoneNumber or an NSString.
            let addresses = unsafe {
                phones
                    .iter()
                    .map(|phone| phone.value().stringValue().to_string())
                    .chain(emails.iter().map(|email| email.value().to_string()))
                    .collect::<Vec<_>>()
            };
            // Only a contact with an address can match a participant; skip reading its photo.
            if addresses.is_empty() {
                return;
            }
            let details = Arc::new(read_details(contact));
            let name = name
                .map(|name| name.to_string())
                .filter(|name| !name.trim().is_empty())
                .or_else(|| {
                    details
                        .fields
                        .iter()
                        .find(|f| f.kind == "nickname" || f.kind == "organization")
                        .map(|f| f.value.clone())
                });
            let Some(name) = name else { return };
            let contact = Contact {
                contact_id: contact_id.to_string(),
                name,
                details,
            };
            let mut found = lock(&found);
            found.extend(
                addresses
                    .into_iter()
                    .map(|address| (address, contact.clone())),
            );
        })
    });
    // SAFETY: the call returns once the block has run for the last contact.
    let read = unsafe {
        store().enumerateContactsWithFetchRequest_error_usingBlock(&request, None, &block)
    };
    drop(block);
    read.then(|| found.into_inner().unwrap_or_else(PoisonError::into_inner))
}

#[allow(unsafe_code)]
fn label<T: objc2::Message + NSCopying + NSSecureCoding>(
    value: &CNLabeledValue<T>,
    fallback: &str,
) -> String {
    // SAFETY: the labeled value came from a fetched Contacts property; labels are immutable.
    unsafe {
        value
            .label()
            .map(|label| CNLabeledValue::<NSString>::localizedStringForLabel(&label).to_string())
    }
    .filter(|label| !label.is_empty())
    .unwrap_or_else(|| fallback.into())
}

fn date(value: &NSDateComponents) -> String {
    let (year, month, day) = (value.year(), value.month(), value.day());
    if month == NSDateComponentUndefined || day == NSDateComponentUndefined {
        return String::new();
    }
    if year == NSDateComponentUndefined {
        format!("{month:02}-{day:02}")
    } else {
        format!("{year:04}-{month:02}-{day:02}")
    }
}

/// Only fields named in read_all's fetch request may be accessed here. Notes are deliberately
/// excluded: fetching them requires Apple's separately approved Contacts Notes entitlement.
#[allow(unsafe_code)]
fn read_details(contact: &CNContact) -> ContactDetails {
    let mut fields = Vec::new();
    let mut add = |kind: &str, label: String, value: String| {
        if !value.trim().is_empty() {
            fields.push(ContactField {
                kind: kind.into(),
                label,
                value,
            });
        }
    };
    // SAFETY: read_all fetched every property used below, including the thumbnail; the contact
    // and its immutable labeled values remain valid for the duration of this call.
    unsafe {
        for (kind, label, value) in [
            ("nickname", "Nickname", contact.nickname()),
            ("organization", "Company", contact.organizationName()),
            ("department", "Department", contact.departmentName()),
            ("job_title", "Job title", contact.jobTitle()),
        ] {
            add(kind, label.into(), value.to_string());
        }
        for value in contact.phoneNumbers() {
            add(
                "phone",
                label(&value, "Phone"),
                value.value().stringValue().to_string(),
            );
        }
        for value in contact.emailAddresses() {
            add("email", label(&value, "Email"), value.value().to_string());
        }
        for value in contact.urlAddresses() {
            add("url", label(&value, "Website"), value.value().to_string());
        }
        for value in contact.postalAddresses() {
            add(
                "postal_address",
                label(&value, "Address"),
                CNPostalAddressFormatter::stringFromPostalAddress_style(
                    &value.value(),
                    CNPostalAddressFormatterStyle::MailingAddress,
                )
                .to_string(),
            );
        }
        for (label, value) in [
            ("Birthday", contact.birthday()),
            ("Birthday (other calendar)", contact.nonGregorianBirthday()),
        ] {
            if let Some(value) = value {
                add("birthday", label.into(), date(&value));
            }
        }
        for value in contact.dates() {
            add("date", label(&value, "Date"), date(&value.value()));
        }
        for value in contact.contactRelations() {
            add(
                "relationship",
                label(&value, "Related person"),
                value.value().name().to_string(),
            );
        }
        for value in contact.socialProfiles() {
            let profile = value.value();
            let (service, profile) = social_profile(&profile);
            add("social", label(&value, &service), profile);
        }
        for value in contact.instantMessageAddresses() {
            let address = value.value();
            add(
                "instant_message",
                label(&value, &address.service().to_string()),
                address.username().to_string(),
            );
        }
        let photo = contact.thumbnailImageData().and_then(|data| {
            let bytes = data.to_vec();
            let mime = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
                "image/png"
            } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
                "image/jpeg"
            } else if bytes.starts_with(b"GIF8") {
                "image/gif"
            } else {
                return None;
            };
            Some(format!(
                "data:{mime};base64,{}",
                data.base64EncodedStringWithOptions(NSDataBase64EncodingOptions::empty())
            ))
        });
        ContactDetails { fields, photo }
    }
}

/// Apple's initializer accepts nil for every string, but objc2-contacts 0.3.2 declares the
/// getters non-null. Real custom profiles can have a URL with no service or username.
#[allow(unsafe_code)]
fn social_profile(profile: &CNSocialProfile) -> (String, String) {
    // SAFETY: these are CNSocialProfile's documented, immutable string properties. Explicitly
    // optional return types accommodate the nil values accepted by its initializer.
    let (service, url, username, identifier) = unsafe {
        let service: Option<Retained<NSString>> = objc2::msg_send![profile, service];
        let url: Option<Retained<NSString>> = objc2::msg_send![profile, urlString];
        let username: Option<Retained<NSString>> = objc2::msg_send![profile, username];
        let identifier: Option<Retained<NSString>> = objc2::msg_send![profile, userIdentifier];
        (service, url, username, identifier)
    };
    let service = service
        .map(|s| s.to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Social profile".into());
    let value = [url, username, identifier]
        .into_iter()
        .flatten()
        .map(|s| s.to_string())
        .find(|s| !s.is_empty())
        .unwrap_or_default();
    (service, value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[allow(unsafe_code)]
    fn native_social_profiles_with_missing_properties_do_not_stop_sync() {
        // SAFETY: constructs native fixture values only; all initializer arguments explicitly
        // accept nil. No CNContactStore is created and no permission is requested.
        autoreleasepool(|_| unsafe {
            let url = NSString::from_str("https://example.com/alex");
            let username = NSString::from_str("alex");
            let profile = CNSocialProfile::initWithUrlString_username_userIdentifier_service(
                CNSocialProfile::alloc(),
                Some(&url),
                None,
                None,
                None,
            );
            assert_eq!(
                social_profile(&profile),
                ("Social profile".into(), url.to_string())
            );
            let profile = CNSocialProfile::initWithUrlString_username_userIdentifier_service(
                CNSocialProfile::alloc(),
                None,
                Some(&username),
                None,
                None,
            );
            assert_eq!(
                social_profile(&profile),
                ("Social profile".into(), username.to_string())
            );
            let profile = CNSocialProfile::initWithUrlString_username_userIdentifier_service(
                CNSocialProfile::alloc(),
                None,
                None,
                None,
                None,
            );
            assert_eq!(
                social_profile(&profile),
                ("Social profile".into(), String::new())
            );
        });
    }
}
