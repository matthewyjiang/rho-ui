use std::ptr;

use super::keep::{KeepError, Keychain};
use core_foundation::{
    base::{CFType, TCFType},
    boolean::CFBoolean,
    bundle::CFBundle,
    data::CFData,
    dictionary::CFDictionary,
    string::{CFString, CFStringRef},
};
use security_framework_sys::{
    access_control::kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly, base, item::*,
    keychain_item::*,
};

// Not exposed by security-framework-sys 2.17 (SecItem.h).
unsafe extern "C" {
    static kSecAttrAccessible: CFStringRef;
    static kSecMatchLimitOne: CFStringRef;
}

type Attributes = Vec<(CFString, CFType)>;

fn group() -> Result<String, KeepError> {
    CFBundle::main_bundle()
        .info_dictionary()
        .find(CFString::new("RhoKeychainAccessGroup"))
        .and_then(|value| value.downcast::<CFString>())
        .map(|value| value.to_string())
        .filter(|value| {
            value.ends_with(".com.matthewyjiang.rho.shared")
                && !value.starts_with('.')
                && !value.contains("$(")
        })
        .ok_or(KeepError)
}

// SAFETY: all arguments here are immortal CFString constants from SecItem.h.
unsafe fn string(key: CFStringRef) -> CFString {
    unsafe { CFString::wrap_under_get_rule(key) }
}

fn query(service: &str, account: &str, group: Option<&str>) -> Attributes {
    unsafe {
        let mut attrs = vec![
            (
                string(kSecClass),
                string(kSecClassGenericPassword).into_CFType(),
            ),
            (
                string(kSecAttrService),
                CFString::new(service).into_CFType(),
            ),
            (
                string(kSecAttrAccount),
                CFString::new(account).into_CFType(),
            ),
        ];
        if let Some(group) = group {
            attrs.push((
                string(kSecAttrAccessGroup),
                CFString::new(group).into_CFType(),
            ));
        }
        attrs
    }
}

fn read(mut attrs: Attributes) -> Result<Option<Vec<u8>>, KeepError> {
    unsafe {
        attrs.push((
            string(kSecReturnData),
            CFBoolean::true_value().into_CFType(),
        ));
        attrs.push((
            string(kSecMatchLimit),
            string(kSecMatchLimitOne).into_CFType(),
        ));
        let query = CFDictionary::from_CFType_pairs(&attrs);
        let mut result = ptr::null();
        match SecItemCopyMatching(query.as_concrete_TypeRef(), &mut result) {
            base::errSecItemNotFound => Ok(None),
            base::errSecSuccess if !result.is_null() => CFType::wrap_under_create_rule(result)
                .downcast_into::<CFData>()
                .map(|data| Some(data.bytes().to_vec()))
                .ok_or(KeepError),
            _ => Err(KeepError),
        }
    }
}

fn add(mut attrs: Attributes, data: &[u8]) -> i32 {
    unsafe {
        attrs.extend([
            (
                string(kSecValueData),
                CFData::from_buffer(data).into_CFType(),
            ),
            (
                string(kSecAttrAccessible),
                string(kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly).into_CFType(),
            ),
            (
                string(kSecAttrSynchronizable),
                CFBoolean::false_value().into_CFType(),
            ),
        ]);
        let query = CFDictionary::from_CFType_pairs(&attrs);
        SecItemAdd(query.as_concrete_TypeRef(), ptr::null_mut())
    }
}

pub(crate) struct Device;

fn bridge(account: &str) -> Attributes {
    query("com.matthewyjiang.rho.bridge", account, None)
}

fn push_item(id: &str) -> Result<Attributes, KeepError> {
    Ok(query("com.matthewyjiang.rho.push", id, Some(&group()?)))
}

fn update(attrs: Attributes, data: &[u8], token: bool) -> i32 {
    let query = CFDictionary::from_CFType_pairs(&attrs);
    unsafe {
        let mut changes = vec![(
            string(kSecValueData),
            CFData::from_buffer(data).into_CFType(),
        )];
        if token {
            changes.push((
                string(kSecAttrAccessible),
                string(kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly).into_CFType(),
            ));
        }
        let values = CFDictionary::from_CFType_pairs(&changes);
        SecItemUpdate(query.as_concrete_TypeRef(), values.as_concrete_TypeRef())
    }
}

fn delete_item(attrs: Attributes) -> Result<(), KeepError> {
    let query = CFDictionary::from_CFType_pairs(&attrs);
    match unsafe { SecItemDelete(query.as_concrete_TypeRef()) } {
        base::errSecSuccess | base::errSecItemNotFound => Ok(()),
        _ => Err(KeepError),
    }
}

impl Keychain for Device {
    fn token(&self, account: &str) -> Result<Option<String>, KeepError> {
        read(bridge(account))?
            .map(String::from_utf8)
            .transpose()
            .map_err(|_| KeepError)
    }

    fn save(&self, account: &str, token: &str) -> Result<(), KeepError> {
        let bytes = token.as_bytes();
        match update(bridge(account), bytes, true) {
            base::errSecSuccess => Ok(()),
            base::errSecItemNotFound if add(bridge(account), bytes) == base::errSecSuccess => {
                Ok(())
            }
            _ => Err(KeepError),
        }
    }

    fn delete(&self, account: &str) -> Result<(), KeepError> {
        delete_item(bridge(account))
    }

    fn delete_push(&self, id: &str) -> Result<(), KeepError> {
        delete_item(push_item(id)?)
    }

    fn push(&self, id: &str) -> Result<Option<Vec<u8>>, KeepError> {
        read(push_item(id)?)
    }

    fn create(&self, id: &str, data: &[u8]) -> Result<(), KeepError> {
        (add(push_item(id)?, data) == base::errSecSuccess)
            .then_some(())
            .ok_or(KeepError)
    }

    fn replace(&self, id: &str, data: &[u8]) -> Result<(), KeepError> {
        (update(push_item(id)?, data, false) == base::errSecSuccess)
            .then_some(())
            .ok_or(KeepError)
    }
}
