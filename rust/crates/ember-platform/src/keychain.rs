//! Legacy login-keychain access (generic passwords), used only by the one-shot SecretStore
//! migration from builds ≤1.5.0 (SecretStore.swift:138-167). Ember never stores new items here.

use std::ptr;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_core_foundation::{CFData, CFDictionary, CFRetained, CFString, CFType};
use objc2_foundation::{NSData, NSMutableDictionary, NSNumber, NSString};
use objc2_security::{
    SecItemAdd, SecItemCopyMatching, SecItemDelete, kSecAttrAccount, kSecAttrService, kSecClass,
    kSecClassGenericPassword, kSecMatchLimit, kSecMatchLimitOne, kSecReturnData, kSecValueData,
};

/// `errSecSuccess`.
pub const ERR_SEC_SUCCESS: i32 = 0;
/// `errSecItemNotFound`.
pub const ERR_SEC_ITEM_NOT_FOUND: i32 = -25300;

fn cf_key(s: &CFString) -> &NSString {
    // SAFETY: CFString is toll-free bridged to NSString.
    unsafe { &*(s as *const CFString as *const NSString) }
}

fn cf_obj(s: &CFString) -> &AnyObject {
    // SAFETY: CFString is toll-free bridged to NSString (an Objective-C object).
    unsafe { &*(s as *const CFString as *const AnyObject) }
}

fn base_query(service: &str, account: &str) -> Retained<NSMutableDictionary<NSString, AnyObject>> {
    let q = NSMutableDictionary::<NSString, AnyObject>::new();
    // SAFETY: keys are NSStrings (copied), values are valid objects.
    unsafe {
        q.setObject_forKey(cf_obj(kSecClassGenericPassword), objc2::runtime::ProtocolObject::from_ref(cf_key(kSecClass)));
        q.setObject_forKey(&NSString::from_str(service), objc2::runtime::ProtocolObject::from_ref(cf_key(kSecAttrService)));
        q.setObject_forKey(&NSString::from_str(account), objc2::runtime::ProtocolObject::from_ref(cf_key(kSecAttrAccount)));
    }
    q
}

fn as_cf(d: &NSMutableDictionary<NSString, AnyObject>) -> &CFDictionary {
    // SAFETY: NSDictionary is toll-free bridged to CFDictionary.
    unsafe { &*(d as *const NSMutableDictionary<NSString, AnyObject> as *const CFDictionary) }
}

/// `SecItemCopyMatching` for a generic password (ReturnData, MatchLimitOne).
/// `Ok(None)` when no item exists; `Err(status)` for any other failure (denied prompt etc.).
pub fn generic_password(service: &str, account: &str) -> Result<Option<Vec<u8>>, i32> {
    let q = base_query(service, account);
    // SAFETY: as above.
    unsafe {
        q.setObject_forKey(&NSNumber::new_bool(true), objc2::runtime::ProtocolObject::from_ref(cf_key(kSecReturnData)));
        q.setObject_forKey(cf_obj(kSecMatchLimitOne), objc2::runtime::ProtocolObject::from_ref(cf_key(kSecMatchLimit)));
    }
    let mut out: *const CFType = ptr::null();
    // SAFETY: valid query dictionary and out pointer; result is returned +1.
    let status = unsafe { SecItemCopyMatching(as_cf(&q), &mut out) };
    match status {
        ERR_SEC_SUCCESS => {
            let Some(nn) = ptr::NonNull::new(out as *mut CFType) else { return Ok(None) };
            // SAFETY: SecItemCopyMatching returns an owned reference.
            let obj: CFRetained<CFType> = unsafe { CFRetained::from_raw(nn) };
            Ok(obj.downcast_ref::<CFData>().map(|d| d.to_vec()))
        }
        ERR_SEC_ITEM_NOT_FOUND => Ok(None),
        s => Err(s),
    }
}

/// `SecItemDelete` for a generic password; returns the OSStatus.
pub fn delete_generic_password(service: &str, account: &str) -> i32 {
    let q = base_query(service, account);
    // SAFETY: valid query dictionary.
    unsafe { SecItemDelete(as_cf(&q)) }
}

/// `SecItemAdd` of a generic password (tests and tools only; the app never adds items).
pub fn add_generic_password(service: &str, account: &str, data: &[u8]) -> i32 {
    let q = base_query(service, account);
    // SAFETY: as above.
    unsafe {
        q.setObject_forKey(&NSData::with_bytes(data), objc2::runtime::ProtocolObject::from_ref(cf_key(kSecValueData)));
        SecItemAdd(as_cf(&q), ptr::null_mut())
    }
}
