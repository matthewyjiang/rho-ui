import CryptoKit
import Foundation

/// Only the preview goes to the notification center. The app opens the
/// original envelope again when the user presses the notification.
struct PushContent: Equatable {
    var title: String
    var question: String
}

/// Why the clear alert stays as the daemon sent it.
enum PushOpenFallback: Equatable {
    /// The notification carries no `rho` object, or not one holding `enc`
    /// and `ct` as base64url.
    case noSealedContent
    /// No machine key opened the sealed content.
    case noKeyOpened
    /// The content opened but has an unknown version.
    case unsupportedVersion
    /// The content opened but isn't the shape its version names.
    case invalidContent
}

/// What a notification's `rho` object opened to, or why it stays clear.
enum PushOpenResult: Equatable {
    case opened(machine: String, content: PushContent)
    case fallback(PushOpenFallback)
}


/// Opens a notification's sealed content with each machine's key in turn.
/// The key that opens it names both the machine and the notification as
/// authentic for it: HPKE's tag fails under every other key.
enum PushContentOpening {
    /// RFC 9180's `info` for rho push v1; the aad is empty.
    private static let info = Data("rho push v1".utf8)

    static func open(
        userInfo: [AnyHashable: Any],
        machineKeys: [(machine: String, key: Curve25519.KeyAgreement.PrivateKey)]
    ) -> PushOpenResult {
        let rho = userInfo["rho"] as? [String: Any]
        return open(
            encText: rho?["enc"] as? String,
            ctText: rho?["ct"] as? String,
            machineKeys: machineKeys
        )
    }

    static func open(
        encText: String?,
        ctText: String?,
        machineKeys: [(machine: String, key: Curve25519.KeyAgreement.PrivateKey)]
    ) -> PushOpenResult {
        guard let encText,
              let ctText,
              let enc = base64urlDecode(encText),
              let ciphertext = base64urlDecode(ctText)
        else { return .fallback(.noSealedContent) }

        for (machine, key) in machineKeys {
            guard var recipient = try? HPKE.Recipient(
                privateKey: key,
                ciphersuite: .Curve25519_SHA256_ChachaPoly,
                info: info,
                encapsulatedKey: enc
            ), let plaintext = try? recipient.open(ciphertext, authenticating: Data()) else {
                continue
            }
            struct Content: Decodable {
                var v: Int
                var session: String?
                var request: UInt64?
                var fingerprint: String?
                var title: String?
                var question: String?
            }
            guard let content = try? JSONDecoder().decode(Content.self, from: plaintext) else {
                return .fallback(.invalidContent)
            }
            switch content.v {
            case 1:
                guard content.request != nil, content.fingerprint != nil else {
                    return .fallback(.invalidContent)
                }
            case 2: break // A waiting surface has no request.
            default: return .fallback(.unsupportedVersion)
            }
            guard let session = content.session, !session.isEmpty,
                  let title = content.title, let question = content.question
            else { return .fallback(.invalidContent) }
            return .opened(machine: machine, content: PushContent(title: title, question: question))
        }
        return .fallback(.noKeyOpened)
    }

    /// Unpadded base64url, as rho sends every key and byte string here.
    static func base64urlDecode(_ text: String) -> Data? {
        var base64 = text.replacingOccurrences(of: "-", with: "+").replacingOccurrences(of: "_", with: "/")
        switch base64.count % 4 {
        case 0: break
        case 2: base64 += "=="
        case 3: base64 += "="
        default: return nil
        }
        return Data(base64Encoded: base64)
    }

    /// Unpadded base64url, as the device registers its public key.
    static func base64urlEncode(_ data: Data) -> String {
        data.base64EncodedString()
            .replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "/", with: "_")
            .trimmingCharacters(in: CharacterSet(charactersIn: "="))
    }
}
