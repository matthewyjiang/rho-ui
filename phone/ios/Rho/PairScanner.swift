import AVFoundation
import UIKit
import VisionKit

// The NSH engine and UIKit run on different threads. Copy the reply block
// into the main queue; only the active attempt can send it a result.
@_cdecl("rho_scan_pairing_code")
func scanPairingCode(_ reply: @escaping @Sendable (Int32, NSString?) -> Void) {
    DispatchQueue.main.async {
        PairScanner.current?.finish(.cancel)
        let scan = PairScanner(reply)
        PairScanner.current = scan
        NotificationCenter.default.addObserver(scan, selector: #selector(scan.cancel),
            name: UIApplication.didEnterBackgroundNotification, object: nil)
        Task { await scan.start() }
    }
}

@_cdecl("rho_stop_pairing_scan")
func stopPairingScan() {
    DispatchQueue.main.async { PairScanner.current?.finish(.cancel) }
}

@MainActor
private final class PairScanner: NSObject, DataScannerViewControllerDelegate {
    enum Result: Int32 { case cancel, manual, denied, unavailable, code }
    static var current: PairScanner?
    private let reply: (Int32, NSString?) -> Void
    private var scanner: DataScannerViewController?

    init(_ reply: @escaping (Int32, NSString?) -> Void) {
        self.reply = reply
    }

    func start() async {
        guard Self.current === self else { return }
        guard DataScannerViewController.isSupported else { return finish(.unavailable) }
        if AVCaptureDevice.authorizationStatus(for: .video) == .notDetermined {
            _ = await AVCaptureDevice.requestAccess(for: .video)
        }
        guard Self.current === self else { return }
        if AVCaptureDevice.authorizationStatus(for: .video) == .denied { return finish(.denied) }
        guard DataScannerViewController.isAvailable,
              let scene = UIApplication.shared.connectedScenes.compactMap({ $0 as? UIWindowScene })
                .first(where: { $0.activationState == .foregroundActive || $0.activationState == .foregroundInactive }),
              let root = scene.keyWindow?.rootViewController, root.presentedViewController == nil
        else { return finish(.unavailable) }

        let camera = DataScannerViewController(recognizedDataTypes: [.barcode(symbologies: [.qr])],
            recognizesMultipleItems: false, isGuidanceEnabled: false, isHighlightingEnabled: true)
        scanner = camera
        camera.delegate = self
        camera.title = "Pair a machine"
        camera.navigationItem.leftBarButtonItem = UIBarButtonItem(image: UIImage(systemName: "chevron.left"),
            style: .plain, target: self, action: #selector(cancel))
        camera.navigationItem.leftBarButtonItem?.accessibilityLabel = "Back"
        camera.toolbarItems = [.flexibleSpace(), UIBarButtonItem(title: "Enter code", style: .plain,
            target: self, action: #selector(manual)), .flexibleSpace()]
        let navigation = UINavigationController(rootViewController: camera)
        navigation.isToolbarHidden = false
        navigation.modalPresentationStyle = .fullScreen
        root.present(navigation, animated: false) { [weak self] in
            guard let self, Self.current === self else { return }
            do { try camera.startScanning() } catch { self.finish(.unavailable) }
        }
    }

    @objc func cancel() { finish(.cancel) }
    @objc private func manual() { finish(.manual) }

    func dataScanner(_ scanner: DataScannerViewController, didAdd items: [RecognizedItem],
                     allItems: [RecognizedItem]) {
        guard case .barcode(let item) = items.first else { return }
        finish(.code, item.payloadStringValue ?? "")
    }

    func dataScanner(_ scanner: DataScannerViewController,
                     becameUnavailableWithError error: DataScannerViewController.ScanningUnavailable) {
        finish(.unavailable)
    }

    func finish(_ result: Result, _ code: String? = nil) {
        guard Self.current === self else { return }
        Self.current = nil
        scanner?.delegate = nil
        scanner?.stopScanning()
        scanner?.navigationController?.dismiss(animated: false)
        reply(result.rawValue, code as NSString?)
    }
}
