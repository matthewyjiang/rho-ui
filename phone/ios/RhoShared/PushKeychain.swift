import CryptoKit
import Foundation
import Security

/// The per-machine X25519 keys rho's push notifications seal to. Each key
/// is made when the machine's notifications are first turned on and never
/// leaves this device; the app and its notification service extension share
/// them through their one keychain access group, with no app group.
enum PushKeychain {
    /// One service for every machine of this containing app. Deriving it
    /// from the bundle keeps a prefix-overridden or debug reset app from
    /// erasing another install's keys; the extension strips its own
    /// `.notifications` suffix to share its containing app's service.
    private static var service: String {
        service(bundleID: Bundle.main.bundleIdentifier)
    }

    static func service(bundleID: String?) -> String {
        var bundle = bundleID ?? "com.matthewyjiang.rho"
        if bundle.hasSuffix(".rho.notifications") {
            bundle.removeLast(".notifications".count)
        }
        return "\(bundle).push"
    }

    /// `machine`'s private key, making and keeping it on first use.
    static func privateKey(for machine: String) throws -> Curve25519.KeyAgreement.PrivateKey {
        if let key = try read(machine) { return key }
        let key = Curve25519.KeyAgreement.PrivateKey()
        var add = query(machine)
        add[kSecValueData] = key.rawRepresentation
        add[kSecAttrAccessible] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        add[kSecAttrSynchronizable] = false
        let status = SecItemAdd(add as CFDictionary, nil)
        if status == errSecDuplicateItem, let existing = try read(machine) {
            // Two registrations may ask for the first key together.
            return existing
        }
        guard status == errSecSuccess else { throw PushKeychainFailure(status: status) }
        return key
    }

    /// `machine`'s public key as rho registers it: 32 bytes, unpadded
    /// base64url.
    static func publicKey(for machine: String) throws -> String {
        PushContentOpening.base64urlEncode(try privateKey(for: machine).publicKey.rawRepresentation)
    }

    /// Whether `machine` already has a key, making none.
    static func hasKey(for machine: String) throws -> Bool {
        try read(machine) != nil
    }

    /// The machines file commits the token slot. During a swap the same
    /// protected Keychain item holds both keys, but neither is offered to
    /// the extension until the file selects one.
    struct Rotation: Codable {
        let alternate: Bool
        let before: Data
        let after: Data

        func committedKey(alternate slot: Bool) -> Data { slot == alternate ? before : after }
    }

    static func rotate(for machine: String, alternate: Bool, commit: () throws -> Void) throws {
        guard let before = try read(machine) else { return try commit() }
        let rotation = Rotation(alternate: alternate, before: before.rawRepresentation,
                                after: Curve25519.KeyAgreement.PrivateKey().rawRepresentation)
        try replace(machine, with: JSONEncoder().encode(rotation))
        do {
            try commit()
        } catch {
            try replace(machine, with: rotation.before)
            throw error
        }
        // The credential is already committed. If this fails the next load
        // resumes the rotation instead of rolling back to a stale key.
        try? replace(machine, with: rotation.after)
    }

    static func recover(for machine: String, alternate: Bool) throws {
        guard let data = try readData(machine),
              let rotation = try? JSONDecoder().decode(Rotation.self, from: data) else { return }
        try replace(machine, with: rotation.committedKey(alternate: alternate))
    }

    private static func replace(_ machine: String, with data: Data) throws {
        let values = [kSecValueData: data] as CFDictionary
        let status = SecItemUpdate(query(machine) as CFDictionary, values)
        guard status == errSecSuccess else { throw PushKeychainFailure(status: status) }
    }

    /// Every machine's key, for the extension, which tries each against a
    /// notification. Keychain errors read as no keys there: the clear alert
    /// then stays as sent, rather than the notification being lost.
    static func allKeys() -> [(machine: String, key: Curve25519.KeyAgreement.PrivateKey)] {
        // One query can't ask for every item's attributes and data together;
        // read each account the attributes list names.
        var read = query(nil)
        read[kSecReturnAttributes] = true
        read[kSecMatchLimit] = kSecMatchLimitAll
        var items: CFTypeRef?
        guard SecItemCopyMatching(read as CFDictionary, &items) == errSecSuccess,
              let entries = items as? [[CFString: Any]]
        else { return [] }
        return entries.compactMap { entry in
            guard let machine = entry[kSecAttrAccount] as? String,
                  let key = try? self.read(machine)
            else { return nil }
            return (machine, key)
        }
    }

    /// Forgets `machine`'s key.
    static func delete(_ machine: String) throws {
        let status = SecItemDelete(query(machine) as CFDictionary)
        guard status == errSecSuccess || status == errSecItemNotFound else {
            throw PushKeychainFailure(status: status)
        }
    }

    /// Forgets every machine's key: the machines file is gone or reset, so
    /// no machine they belonged to is still paired here.
    static func deleteAll() {
        _ = SecItemDelete(query(nil) as CFDictionary)
    }

    private static func read(_ machine: String) throws -> Curve25519.KeyAgreement.PrivateKey? {
        guard let data = try readData(machine) else { return nil }
        do {
            return try Curve25519.KeyAgreement.PrivateKey(rawRepresentation: data)
        } catch {
            throw PushKeychainFailure(status: errSecDecode)
        }
    }

    private static func readData(_ machine: String) throws -> Data? {
        var read = query(machine)
        read[kSecReturnData] = true
        read[kSecMatchLimit] = kSecMatchLimitOne
        var item: CFTypeRef?
        switch SecItemCopyMatching(read as CFDictionary, &item) {
        case errSecSuccess:
            guard let data = item as? Data else { throw PushKeychainFailure(status: errSecDecode) }
            return data
        case errSecItemNotFound:
            return nil
        case let status:
            throw PushKeychainFailure(status: status)
        }
    }

    private static func query(_ machine: String?) -> [CFString: Any] {
        var query: [CFString: Any] = [kSecClass: kSecClassGenericPassword, kSecAttrService: service]
        if let machine { query[kSecAttrAccount] = machine }
        if let group = accessGroup { query[kSecAttrAccessGroup] = group }
        return query
    }

    /// The shared access group, expanded into each bundle's Info.plist from
    /// the build's `DEVELOPMENT_TEAM`. (`AppIdentifierPrefix` expands only in
    /// entitlements, not in Info.plist.) A teamless Simulator build leaves a
    /// leading dot; there the Keychain's default group is enough because the
    /// extension can't be tested either.
    private static var accessGroup: String? {
        guard let group = Bundle.main.object(forInfoDictionaryKey: "RhoKeychainAccessGroup") as? String,
              !group.isEmpty, !group.hasPrefix("."), !group.contains("$(")
        else { return nil }
        return group
    }
}

/// Why the push Keychain refused: its status, which carries no key.
struct PushKeychainFailure: LocalizedError, CustomStringConvertible {
    let status: OSStatus

    var description: String {
        SecCopyErrorMessageString(status, nil) as String? ?? "OSStatus \(status)"
    }

    var errorDescription: String? { description }
}
