import Foundation
import UserNotifications

/// Opens rho's sealed push content and replaces the clear "Needs you"
/// alert with it. This target deliberately links none of the Rust core:
/// a notification service extension runs under a memory limit of about
/// 24 MB, and CryptoKit alone opens the small payload.
final class NotificationService: UNNotificationServiceExtension {
    private struct Completion {
        let handler: (UNNotificationContent) -> Void
        let fallback: UNNotificationContent
    }

    /// Receipt and expiry may race on different threads; the first one
    /// takes the completion and the other finds none.
    private let completionLock = NSLock()
    private var completion: Completion?

    override func didReceive(
        _ request: UNNotificationRequest,
        withContentHandler contentHandler: @escaping (UNNotificationContent) -> Void
    ) {
        completionLock.lock()
        completion = Completion(handler: contentHandler, fallback: request.content)
        completionLock.unlock()

        guard let content = request.content.mutableCopy() as? UNMutableNotificationContent else {
            finish()
            return
        }
        if case let .opened(_, opened) = PushContentOpening.open(
            userInfo: content.userInfo,
            machineKeys: PushKeychain.allKeys()
        ) {
            content.title = opened.title
            content.body = opened.question
        }
        finish(content)
    }

    /// A service extension gets only a moment; if opening the payload or
    /// the Keychain outlasts it, iOS still gets the untouched clear alert
    /// rather than a half-written one, or no notification.
    override func serviceExtensionTimeWillExpire() {
        finish()
    }

    private func finish(_ content: UNNotificationContent? = nil) {
        completionLock.lock()
        let completion = completion
        self.completion = nil
        completionLock.unlock()
        guard let completion else { return }
        completion.handler(content ?? completion.fallback)
    }
}
