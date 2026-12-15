import Foundation
import Security
import CryptoKit
import UIKit
import WebKit
import Tauri

struct SecretArgs: Decodable { let slot: String?; let value: String? }
struct CloudArgs: Decodable { let account: String; let name: String?; let content: String? }
struct WebLoginArgs: Decodable {
    let url: String
    let callbackHost: String
    let initScript: String
    let loginHosts: [String]
    let cookieNames: [String]
}
struct CloudFailure: LocalizedError { let message: String; var errorDescription: String? { message } }

private enum WebLoginState {
    case idle
    case waiting(UUID)
    case done(UUID, [String: Any])
    case cancelled(UUID)
}

private final class WebLoginViewController: UIViewController, WKNavigationDelegate, UIAdaptivePresentationControllerDelegate {
    static let maxCallbackFragmentBytes = 16 * 1024

    private let sessionId: UUID
    private let initialURL: URL
    private let callbackHost: String
    private let initScript: String
    private let loginHosts: Set<String>
    private let cookieNames: Set<String>
    private let onComplete: (UUID, [String: Any]) -> Void
    private let onCancel: (UUID, Bool) -> Void
    private var webView: WKWebView?
    private var didFinish = false

    init(
        sessionId: UUID,
        initialURL: URL,
        callbackHost: String,
        initScript: String,
        loginHosts: Set<String>,
        cookieNames: Set<String>,
        onComplete: @escaping (UUID, [String: Any]) -> Void,
        onCancel: @escaping (UUID, Bool) -> Void
    ) {
        self.sessionId = sessionId
        self.initialURL = initialURL
        self.callbackHost = callbackHost
        self.initScript = initScript
        self.loginHosts = loginHosts
        self.cookieNames = cookieNames
        self.onComplete = onComplete
        self.onCancel = onCancel
        super.init(nibName: nil, bundle: nil)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) is not supported")
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        title = "Alipan"
        view.backgroundColor = .systemBackground
        navigationItem.leftBarButtonItem = UIBarButtonItem(
            barButtonSystemItem: .cancel,
            target: self,
            action: #selector(cancelTapped)
        )

        let configuration = WKWebViewConfiguration()
        configuration.websiteDataStore = .nonPersistent()
        let script = WKUserScript(
            source: initScript,
            injectionTime: .atDocumentStart,
            forMainFrameOnly: true
        )
        configuration.userContentController.addUserScript(script)

        let webView = WKWebView(frame: .zero, configuration: configuration)
        webView.navigationDelegate = self
        webView.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(webView)
        NSLayoutConstraint.activate([
            webView.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            webView.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            webView.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor),
            webView.bottomAnchor.constraint(equalTo: view.bottomAnchor),
        ])
        self.webView = webView
        webView.load(URLRequest(url: initialURL))
    }

    deinit {
        webView?.stopLoading()
        webView?.navigationDelegate = nil
    }

    @objc private func cancelTapped() {
        guard !didFinish else { return }
        didFinish = true
        webView?.stopLoading()
        onCancel(sessionId, true)
    }

    func presentationControllerDidDismiss(_ presentationController: UIPresentationController) {
        guard !didFinish else { return }
        didFinish = true
        webView?.stopLoading()
        onCancel(sessionId, false)
    }

    func webView(
        _ webView: WKWebView,
        decidePolicyFor navigationAction: WKNavigationAction,
        decisionHandler: @escaping (WKNavigationActionPolicy) -> Void
    ) {
        guard let url = navigationAction.request.url,
              let validated = Self.validatedHost(for: url) else {
            decisionHandler(.cancel)
            return
        }

        if validated.host == callbackHost {
            decisionHandler(.cancel)
            guard !didFinish,
                  navigationAction.targetFrame?.isMainFrame ?? true,
                  let rawFragment = validated.components.percentEncodedFragment,
                  !rawFragment.isEmpty,
                  rawFragment.utf8.count <= Self.maxCallbackFragmentBytes,
                  let decoded = rawFragment.removingPercentEncoding,
                  let data = decoded.data(using: .utf8),
                  let root = (try? JSONSerialization.jsonObject(with: data, options: [])) as? [String: Any],
                  let token = root["token"] as? [String: Any] else {
                return
            }

            didFinish = true
            webView.stopLoading()
            let allowedCookies = self.cookieNames
            let allowedHosts = self.loginHosts
            let sessionId = self.sessionId
            let onComplete = self.onComplete
            webView.configuration.websiteDataStore.httpCookieStore.getAllCookies { cookies in
                let filtered: [[String: String]] = cookies.compactMap { cookie in
                    guard allowedCookies.contains(cookie.name),
                          !cookie.value.isEmpty,
                          Self.isAllowedCookieDomain(cookie.domain, loginHosts: allowedHosts) else {
                        return nil
                    }
                    return [
                        "name": cookie.name,
                        "value": cookie.value,
                        "domain": cookie.domain,
                    ]
                }
                let payload: [String: Any] = [
                    "token": token,
                    "cookies": filtered,
                ]
                DispatchQueue.main.async {
                    onComplete(sessionId, payload)
                }
            }
            return
        }

        if Self.isIpLiteral(validated.host) {
            decisionHandler(.cancel)
            return
        }

        if loginHosts.contains(validated.host) {
            decisionHandler(.allow)
        } else {
            decisionHandler(.cancel)
        }
    }

    static func validatedHost(for url: URL) -> (host: String, components: URLComponents)? {
        guard let components = URLComponents(url: url, resolvingAgainstBaseURL: false),
              components.scheme?.lowercased() == "https",
              components.port == nil,
              components.user == nil,
              components.password == nil,
              url.user == nil,
              url.password == nil,
              let host = components.host?.lowercased(),
              !host.isEmpty else {
            return nil
        }
        return (host, components)
    }

    static func isIpLiteral(_ host: String) -> Bool {
        if host.hasPrefix("[") || host.contains(":") {
            return true
        }
        var ipv4 = in_addr()
        if inet_pton(AF_INET, host, &ipv4) == 1 {
            return true
        }
        var ipv6 = in6_addr()
        if inet_pton(AF_INET6, host, &ipv6) == 1 {
            return true
        }
        return false
    }

    static func isAllowedCookieDomain(_ domain: String, loginHosts: Set<String>) -> Bool {
        let trimmed = domain.hasPrefix(".") ? String(domain.dropFirst()) : domain
        let host = trimmed.lowercased()
        guard !host.isEmpty,
              !host.hasPrefix("."),
              !host.hasSuffix("."),
              !host.contains(".."),
              host.contains(".") else {
            return false
        }
        for allowed in loginHosts {
            if host == allowed || host.hasSuffix("." + allowed) || allowed.hasSuffix("." + host) {
                return true
            }
        }
        return false
    }
}

class CloudSyncPlugin: Plugin {
    private let work = DispatchQueue(label: "little-days.cloud", qos: .utility)
    private var queries: [UUID: NSMetadataQuery] = [:]
    private let maxBytes = 20 * 1024 * 1024
    private let webLoginLock = NSLock()
    private var webLoginState: WebLoginState = .idle
    private weak var webLoginController: UINavigationController?
    private var webLoginControllerSessionId: UUID?
    private var isDismissingLogin = false
    private var pendingDismissalCompletions: [() -> Void] = []
    private func key(_ slot: String?) throws -> [String: Any] {
        let resolved = slot ?? "alipan"
        guard resolved == "alipan" || resolved == "alipan_web" || resolved == "vault_key" else { throw CloudFailure(message: "Invalid secret slot") }
        return [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: "Little days cloud sync", kSecAttrAccount as String: resolved]
    }
    private func parseSecretArgs(_ invoke: Invoke) throws -> SecretArgs {
        let raw = invoke.getRawArgs().trimmingCharacters(in: .whitespacesAndNewlines)
        if raw.isEmpty || raw == "null" { return SecretArgs(slot: nil, value: nil) }
        return try invoke.parseArgs(SecretArgs.self)
    }
    @objc public func readSecret(_ invoke: Invoke) throws {
        let baseKey: [String: Any]
        do {
            let args = try parseSecretArgs(invoke)
            baseKey = try key(args.slot)
        } catch {
            invoke.reject(error.localizedDescription)
            return
        }
        var query = baseKey; query[kSecReturnData as String] = true
        var value: CFTypeRef?
        let result = SecItemCopyMatching(query as CFDictionary, &value)
        if result == errSecItemNotFound { invoke.resolve([:]); return }
        guard result == errSecSuccess, let data = value as? Data, let text = String(data: data, encoding: .utf8) else { invoke.reject("Secure storage is unavailable"); return }
        invoke.resolve(["value":text])
    }
    @objc public func writeSecret(_ invoke: Invoke) throws {
        let args: SecretArgs
        let baseKey: [String: Any]
        do {
            args = try parseSecretArgs(invoke)
            baseKey = try key(args.slot)
        } catch {
            invoke.reject(error.localizedDescription)
            return
        }
        guard let value = args.value else {
            let status = SecItemDelete(baseKey as CFDictionary)
            if status == errSecSuccess || status == errSecItemNotFound { invoke.resolve() } else { invoke.reject("Could not remove credentials") }; return
        }
        let attributes: [String: Any] = [kSecValueData as String: Data(value.utf8), kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly]
        var result = SecItemUpdate(baseKey as CFDictionary, attributes as CFDictionary)
        if result == errSecItemNotFound { result = SecItemAdd(baseKey.merging(attributes) { _, new in new } as CFDictionary, nil) }
        if result == errSecSuccess { invoke.resolve() } else { invoke.reject("Could not save credentials") }
    }
    private func account() throws -> String {
        guard let token = FileManager.default.ubiquityIdentityToken else { throw CloudFailure(message: "Sign in to iCloud and enable iCloud Drive") }
        let data = try NSKeyedArchiver.archivedData(withRootObject: token, requiringSecureCoding: false)
        return SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
    }
    private func directory(_ expected: String? = nil) throws -> URL {
        let current = try account()
        if let expected = expected, expected != current { throw CloudFailure(message: "Cloud account changed. Reconnect to continue") }
        guard let root = FileManager.default.url(forUbiquityContainerIdentifier: nil) else { throw CloudFailure(message: "iCloud container is not configured or unavailable") }
        let url = root.appendingPathComponent("Documents/Little-days-sync-v1", isDirectory: true)
        try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
        return url
    }
    @objc public func cloudStatus(_ invoke: Invoke) throws {
        work.async {
            do { _ = try self.directory(); invoke.resolve(["configured":true,"connected":true,"account":try self.account()]) }
            catch { invoke.reject(error.localizedDescription) }
        }
    }
    @objc public func cloudPush(_ invoke: Invoke) throws {
        let args = try invoke.parseArgs(CloudArgs.self)
        work.async {
            do {
                guard let name = args.name, let content = args.content, content.utf8.count <= self.maxBytes,
                    name == SHA256.hash(data: Data(content.utf8)).map({ String(format: "%02x", $0) }).joined() + ".json" else { throw CloudFailure(message: "Invalid sync file") }
                let url = try self.directory(args.account).appendingPathComponent(name)
                var coordinationError: NSError?, writeError: Error?
                NSFileCoordinator().coordinate(writingItemAt: url, options: [], error: &coordinationError) { target in
                    do {
                        guard try self.account() == args.account else { throw CloudFailure(message: "Cloud account changed") }
                        if FileManager.default.fileExists(atPath: target.path) {
                            guard try Data(contentsOf: target) == Data(content.utf8) else { throw CloudFailure(message: "Cloud checksum mismatch") }
                        } else { try Data(content.utf8).write(to: target, options: .atomic) }
                    } catch { writeError = error }
                }
                if let error = coordinationError ?? writeError as NSError? { throw error }
                invoke.resolve(["name":name])
            } catch { invoke.reject(error.localizedDescription) }
        }
    }
    @objc public func cloudPull(_ invoke: Invoke) throws {
        let args = try invoke.parseArgs(CloudArgs.self)
        work.async {
            do {
                let directory = try self.directory(args.account)
                DispatchQueue.main.async { self.discover(directory, account: args.account, invoke: invoke) }
            } catch { invoke.reject(error.localizedDescription) }
        }
    }
    private func discover(_ directory: URL, account: String, invoke: Invoke) {
        let id = UUID(), query = NSMetadataQuery()
        query.searchScopes = [NSMetadataQueryUbiquitousDocumentsScope]
        query.predicate = NSPredicate(format: "%K BEGINSWITH %@", NSMetadataItemPathKey, directory.path + "/")
        queries[id] = query
        var observer: NSObjectProtocol?
        observer = NotificationCenter.default.addObserver(forName: .NSMetadataQueryDidFinishGathering, object: query, queue: .main) { [weak self] _ in
            guard let self = self, self.queries.removeValue(forKey: id) != nil else { return }
            query.disableUpdates()
            let urls = query.results.compactMap { ($0 as? NSMetadataItem)?.value(forAttribute: NSMetadataItemURLKey) as? URL }
            query.stop(); if let observer = observer { NotificationCenter.default.removeObserver(observer) }
            self.work.async {
                do { invoke.resolve(["account":account,"snapshots":try self.read(urls, directory: directory, account: account)]) }
                catch { invoke.reject(error.localizedDescription) }
            }
        }
        query.start()
        DispatchQueue.main.asyncAfter(deadline: .now() + 20) { [weak self] in
            guard self?.queries.removeValue(forKey: id) != nil else { return }
            query.stop(); if let observer = observer { NotificationCenter.default.removeObserver(observer) }
            invoke.reject("iCloud discovery timed out. Try again when online")
        }
    }
    private func read(_ urls: [URL], directory: URL, account expected: String) throws -> [String] {
        // Include locally-created files not yet indexed by the metadata service.
        let local = try FileManager.default.contentsOfDirectory(at: directory, includingPropertiesForKeys: nil)
        let files = Set(urls + local).filter { $0.pathExtension == "json" }
        guard files.count <= 1000 else { throw CloudFailure(message: "Sync history requires maintenance") }
        var result: [String] = [], total = 0
        for url in files {
            guard url.deletingLastPathComponent().standardizedFileURL == directory.standardizedFileURL else { continue }
            let values = try url.resourceValues(forKeys: [.ubiquitousItemDownloadingStatusKey, .isRegularFileKey, .fileSizeKey])
            guard values.isRegularFile == true, (values.fileSize ?? maxBytes + 1) <= maxBytes else { throw CloudFailure(message: "Invalid cloud file") }
            if let status = values.ubiquitousItemDownloadingStatus, status != .current {
                try FileManager.default.startDownloadingUbiquitousItem(at: url)
                throw CloudFailure(message: "iCloud is downloading changes. Sync will retry")
            }
            var coordinationError: NSError?, readError: Error?, data: Data?
            NSFileCoordinator().coordinate(readingItemAt: url, options: [], error: &coordinationError) { target in
                do { data = try Data(contentsOf: target) } catch { readError = error }
            }
            if let error = coordinationError ?? readError as NSError? { throw error }
            guard let data = data, data.count <= maxBytes, let content = String(data: data, encoding: .utf8),
                url.lastPathComponent == SHA256.hash(data: data).map({ String(format: "%02x", $0) }).joined() + ".json" else { throw CloudFailure(message: "Cloud checksum mismatch") }
            total += data.count
            guard total <= 100 * 1024 * 1024 else { throw CloudFailure(message: "Sync history exceeds download limit") }
            result.append(content)
        }
        guard try account() == expected else { throw CloudFailure(message: "Cloud account changed. Reconnect to continue") }
        return result
    }

    private func withWebLoginLock<T>(_ body: () -> T) -> T {
        webLoginLock.lock()
        defer { webLoginLock.unlock() }
        return body()
    }

    @objc public func openWebLogin(_ invoke: Invoke) throws {
        let args: WebLoginArgs
        do {
            args = try invoke.parseArgs(WebLoginArgs.self)
        } catch {
            invoke.reject("Invalid web login arguments")
            return
        }

        let callbackHost = args.callbackHost.lowercased()
        let allowedHosts = Set(
            args.loginHosts
                .map { $0.lowercased() }
                .filter { !$0.isEmpty && !WebLoginViewController.isIpLiteral($0) }
        )
        let allowedCookies = Set(args.cookieNames.filter { !$0.isEmpty })

        guard !callbackHost.isEmpty,
              let startURL = URL(string: args.url),
              let validated = WebLoginViewController.validatedHost(for: startURL),
              !WebLoginViewController.isIpLiteral(validated.host),
              allowedHosts.contains(validated.host) else {
            invoke.reject("Invalid cloud URL")
            return
        }

        let sessionId = UUID()
        withWebLoginLock {
            self.webLoginState = .waiting(sessionId)
        }

        DispatchQueue.main.async { [weak self] in
            self?.presentWebLogin(
                sessionId: sessionId,
                url: startURL,
                callbackHost: callbackHost,
                initScript: args.initScript,
                loginHosts: allowedHosts,
                cookieNames: allowedCookies,
                invoke: invoke
            )
        }
        invoke.resolve()
    }

    @objc public func pollWebLogin(_ invoke: Invoke) throws {
        let response: JsonObject = withWebLoginLock {
            switch self.webLoginState {
            case .idle, .waiting:
                return ["state": "waiting"]
            case .cancelled:
                self.webLoginState = .idle
                return ["state": "cancelled"]
            case .done(_, let payload):
                self.webLoginState = .idle
                return ["state": "done", "payload": payload]
            }
        }
        invoke.resolve(response)
    }

    @objc public func closeWebLogin(_ invoke: Invoke) throws {
        withWebLoginLock {
            self.webLoginState = .idle
        }
        DispatchQueue.main.async { [weak self] in
            self?.dismissLoginController(matching: nil, animated: true, completion: nil)
        }
        invoke.resolve()
    }

    private func presentWebLogin(
        sessionId: UUID,
        url: URL,
        callbackHost: String,
        initScript: String,
        loginHosts: Set<String>,
        cookieNames: Set<String>,
        invoke: Invoke
    ) {
        dismissLoginController(matching: nil, animated: false) { [weak self] in
            guard let self = self else { return }
            let stillWaiting: Bool = self.withWebLoginLock {
                if case .waiting(let activeId) = self.webLoginState, activeId == sessionId {
                    return true
                }
                return false
            }
            guard stillWaiting else { return }
            guard let presenter = self.resolvePresenter(for: invoke) else {
                self.cancelWebLogin(sessionId: sessionId, dismiss: false)
                return
            }

            let controller = WebLoginViewController(
                sessionId: sessionId,
                initialURL: url,
                callbackHost: callbackHost,
                initScript: initScript,
                loginHosts: loginHosts,
                cookieNames: cookieNames,
                onComplete: { [weak self] id, payload in
                    self?.completeWebLogin(sessionId: id, payload: payload)
                },
                onCancel: { [weak self] id, shouldDismiss in
                    self?.cancelWebLogin(sessionId: id, dismiss: shouldDismiss)
                }
            )
            let navigation = UINavigationController(rootViewController: controller)
            navigation.presentationController?.delegate = controller
            self.webLoginController = navigation
            self.webLoginControllerSessionId = sessionId
            presenter.present(navigation, animated: true, completion: nil)
        }
    }

    private func completeWebLogin(sessionId: UUID, payload: [String: Any]) {
        let matched: Bool = withWebLoginLock {
            if case .waiting(let activeId) = self.webLoginState, activeId == sessionId {
                self.webLoginState = .done(sessionId, payload)
                return true
            }
            return false
        }
        if matched {
            dismissLoginController(matching: sessionId, animated: true, completion: nil)
        }
    }

    private func cancelWebLogin(sessionId: UUID, dismiss: Bool) {
        let matched: Bool = withWebLoginLock {
            if case .waiting(let activeId) = self.webLoginState, activeId == sessionId {
                self.webLoginState = .cancelled(sessionId)
                return true
            }
            return false
        }
        if matched {
            if dismiss {
                dismissLoginController(matching: sessionId, animated: true, completion: nil)
            } else if webLoginControllerSessionId == sessionId {
                webLoginController = nil
                webLoginControllerSessionId = nil
            }
        }
    }

    private func dismissLoginController(matching sessionId: UUID?, animated: Bool, completion: (() -> Void)?) {
        if let sessionId = sessionId, webLoginControllerSessionId != sessionId {
            completion?()
            return
        }
        if isDismissingLogin {
            if let completion = completion {
                pendingDismissalCompletions.append(completion)
            }
            return
        }
        guard let controller = webLoginController else {
            webLoginControllerSessionId = nil
            completion?()
            return
        }
        webLoginController = nil
        webLoginControllerSessionId = nil
        guard controller.presentingViewController != nil else {
            completion?()
            return
        }
        isDismissingLogin = true
        if let completion = completion {
            pendingDismissalCompletions.append(completion)
        }
        controller.dismiss(animated: animated) { [weak self] in
            guard let self = self else { return }
            self.isDismissingLogin = false
            let callbacks = self.pendingDismissalCompletions
            self.pendingDismissalCompletions.removeAll()
            for callback in callbacks {
                callback()
            }
        }
    }

    private func topViewController(from root: UIViewController?) -> UIViewController? {
        guard var current = root else { return nil }
        while let presented = current.presentedViewController, !presented.isBeingDismissed {
            current = presented
        }
        return current
    }

    private func resolvePresenter(for invoke: Invoke) -> UIViewController? {
        if let candidate = invoke.presentingViewController(), !candidate.isBeingDismissed {
            return topViewController(from: candidate)
        }
        let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
        let activeWindows = scenes
            .filter { $0.activationState == .foregroundActive }
            .flatMap { $0.windows }
        let fallbackWindows = scenes.flatMap { $0.windows }
        let keyWindow = activeWindows.first { $0.isKeyWindow }
            ?? activeWindows.first
            ?? fallbackWindows.first { $0.isKeyWindow }
            ?? fallbackWindows.first
        return topViewController(from: keyWindow?.rootViewController)
    }
}
@_cdecl("init_plugin_cloud_sync")
func initPlugin() -> Plugin { CloudSyncPlugin() }
