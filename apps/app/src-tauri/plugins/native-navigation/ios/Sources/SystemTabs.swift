import UIKit
import WebKit
import Tauri

struct SystemTabsOptions: Decodable {
    let session: String
    let page: String
    let titles: [String]
    let visible: Bool
    let theme: String
    let addTitle: String?
    let onSelect: Channel
}

struct SystemTabsUpdate: Decodable {
    let session: String
    let page: String
    let titles: [String]
    let visible: Bool
    let theme: String
    let addTitle: String?
}

// All tabs share one WebView. UIKit's default crossfade would fade out that same
// view after it has moved to the destination, including the shared profile header.
private final class SharedWebViewTransition: NSObject, UIViewControllerAnimatedTransitioning {
    func transitionDuration(using context: UIViewControllerContextTransitioning?) -> TimeInterval { 0 }

    func animateTransition(using context: UIViewControllerContextTransitioning) {
        guard let destination = context.viewController(forKey: .to),
              let destinationView = context.view(forKey: .to) else {
            context.completeTransition(false)
            return
        }
        UIView.performWithoutAnimation {
            destinationView.frame = context.finalFrame(for: destination)
            context.containerView.addSubview(destinationView)
            destinationView.layoutIfNeeded()
            context.completeTransition(!context.transitionWasCancelled)
        }
    }
}

@available(iOS 26.0, *)
private final class WebTabPage: UIViewController {
    weak var webview: WKWebView?

    override func contentScrollView(for edge: NSDirectionalRectEdge) -> UIScrollView? {
        webview?.scrollView
    }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        installWebView()
    }

    func installWebView() {
        guard let webview else { return }
        if webview.superview !== view {
            webview.removeFromSuperview()
            webview.translatesAutoresizingMaskIntoConstraints = true
            webview.autoresizingMask = [.flexibleWidth, .flexibleHeight]
            webview.frame = view.bounds
            view.addSubview(webview)
        }
        setContentScrollView(webview.scrollView, for: .all)
        WebViewBackground.syncContainers(for: webview)
    }
}

@available(iOS 26.0, *)
final class SystemTabs: UITabBarController, UITabBarControllerDelegate {
    static let pages = ["Records", "Analysis", "My"]
    private weak var webview: WKWebView?
    private weak var originalHost: UIView?
    private var originalFrame: CGRect = .zero
    private var originalMask: UIView.AutoresizingMask = []
    private var originalTranslates = true
    private var originalBounces = false
    private var originalConstraints: [NSLayoutConstraint] = []
    private var requestedVisible = true
    private var keyboardVisible = false
    #if DEBUG
    private var scrollVerification: NSKeyValueObservation?
    private var elasticVerification: Timer?
    #endif
    private let contentTransition = SharedWebViewTransition()
    private let addController = UIViewController()
    private var pageTabs: [UITab] = []
    private var addTab: UISearchTab!
    private var initialPage = 0
    var onAdd: (() -> Void)?
    var onSelect: ((String) -> Void)?

    init(webview: WKWebView, options: SystemTabsOptions) {
        self.webview = webview
        super.init(nibName: nil, bundle: nil)
        delegate = self
        mode = .tabBar
        tabBarMinimizeBehavior = .onScrollDown
        let symbols = ["list.bullet", "chart.bar", "person.crop.circle"]
        pageTabs = Self.pages.enumerated().map { index, page in
            let controller = WebTabPage()
            controller.webview = webview
            let tab = UITab(title: options.titles[index], image: UIImage(systemName: symbols[index]),
                            identifier: page) { _ in controller }
            tab.accessibilityIdentifier = "little-days.tab.\(page)"
            return tab
        }
        // UISearchTab is the only tab role iOS 26 lifts out of the bar into its own
        // trailing glass circle (as in Apple Music). Selection is intercepted in
        // shouldSelectTab so this slot runs an action without changing pages.
        addTab = UISearchTab { [addController] _ in addController }
        addTab.image = UIImage(systemName: "plus")
        addTab.title = options.addTitle ?? ""
        addTab.accessibilityIdentifier = "little-days.add-record"
        initialPage = Self.pages.firstIndex(of: options.page) ?? 0
        NotificationCenter.default.addObserver(self, selector: #selector(keyboardChanged(_:)),
            name: UIResponder.keyboardWillChangeFrameNotification, object: nil)
        NotificationCenter.default.addObserver(self, selector: #selector(keyboardHidden),
            name: UIResponder.keyboardWillHideNotification, object: nil)
    }

    required init?(coder: NSCoder) { fatalError("Use init(webview:options:)") }
    deinit {
        NotificationCenter.default.removeObserver(self)
        #if DEBUG
        elasticVerification?.invalidate()
        #endif
    }

    func install(in parent: UIViewController, host: UIView) {
        guard let webview else { return }
        originalHost = host
        originalBounces = webview.scrollView.bounces
        webview.scrollView.bounces = false
        originalFrame = webview.frame
        originalMask = webview.autoresizingMask
        originalTranslates = webview.translatesAutoresizingMaskIntoConstraints
        originalConstraints = host.constraints.filter {
            ($0.firstItem as? UIView) === webview || ($0.secondItem as? UIView) === webview
        }
        NSLayoutConstraint.deactivate(originalConstraints)
        // Assigning tabs loads the selected page, which moves the shared WebView.
        // Do it only after the original host and layout have been recorded.
        tabs = pageTabs + [addTab]
        selectedTab = pageTabs[initialPage]
        parent.addChild(self)
        view.frame = host.bounds
        view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        host.addSubview(view)
        (selectedViewController as? WebTabPage)?.installWebView()
        didMove(toParent: parent)
        #if DEBUG
        // UIKit keeps short pages expanded; the UI test needs a scrollable fixture.
        if ProcessInfo.processInfo.environment["DDS_UI_TEST_LONG_PAGE"] == "1" {
            webview.evaluateJavaScript("document.querySelector('.app-frame').style.minHeight = '5000px'")
        }
        if ProcessInfo.processInfo.environment["DDS_UI_TEST_SCROLL"] == "1" {
            let probe = UILabel(frame: CGRect(x: 0, y: 0, width: 1, height: 1))
            probe.isAccessibilityElement = true
            probe.accessibilityIdentifier = "little-days.scroll-verification"
            probe.accessibilityLabel = "Scroll verification"
            probe.isUserInteractionEnabled = false
            view.addSubview(probe)
            var overscrolled = false
            var decelerated = false
            var previous = webview.scrollView.contentOffset.y
            var elastic = ""
            let report: (UIScrollView) -> Void = { [weak probe] scroll in
                let minimum = -scroll.adjustedContentInset.top
                let maximum = max(minimum, scroll.contentSize.height - scroll.bounds.height + scroll.adjustedContentInset.bottom)
                let offset = scroll.contentOffset.y
                if scroll.isDragging || scroll.isDecelerating {
                    overscrolled = overscrolled || offset < minimum - 0.5 || offset > maximum + 0.5
                }
                decelerated = decelerated || (scroll.isDecelerating && abs(offset - previous) > 0.5)
                previous = offset
                probe?.accessibilityValue = "offset=\(offset);minimum=\(minimum);maximum=\(maximum);bounces=\(scroll.bounces ? 1 : 0);overscrolled=\(overscrolled ? 1 : 0);decelerated=\(decelerated ? 1 : 0);enabled=\(scroll.isScrollEnabled ? 1 : 0)\(elastic)"
            }
            scrollVerification = webview.scrollView.observe(\.contentOffset, options: [.initial, .new]) { scroll, _ in report(scroll) }
            elasticVerification = Timer(timeInterval: 0.05, repeats: true) { [weak webview] _ in
                webview?.evaluateJavaScript("""
                    (() => {
                        const content = document.querySelector('[data-slot="page-elasticity"]')?.firstElementChild;
                        if (!content) return null;
                        const pull = parseFloat(content.style.transform.split(',')[1]) || 0;
                        const stats = window.__ddsElasticVerification ??= {positive: 0, negative: 0};
                        stats.positive = Math.max(stats.positive, pull);
                        stats.negative = Math.min(stats.negative, pull);
                        return {pull, positive: stats.positive, negative: stats.negative};
                    })()
                    """) { [weak webview] value, _ in
                    guard let values = value as? [String: NSNumber], let webview,
                          let pull = values["pull"], let positive = values["positive"],
                          let negative = values["negative"] else { return }
                    elastic = ";pull=\(pull.doubleValue);maxPull=\(positive.doubleValue);minPull=\(negative.doubleValue)"
                    report(webview.scrollView)
                }
            }
            if let elasticVerification { RunLoop.main.add(elasticVerification, forMode: .common) }
        }
        #endif
    }

    func uninstall() {
        willMove(toParent: nil)
        if let webview, let host = originalHost {
            webview.removeFromSuperview()
            host.addSubview(webview)
            webview.scrollView.bounces = originalBounces
            webview.frame = originalFrame
            webview.autoresizingMask = originalMask
            webview.translatesAutoresizingMaskIntoConstraints = originalTranslates
            NSLayoutConstraint.activate(originalConstraints)
            WebViewBackground.syncContainers(for: webview)
        }
        view.removeFromSuperview()
        removeFromParent()
    }

    func update(page: String, titles: [String], visible: Bool, theme: String, addTitle: String?) {
        if let index = Self.pages.firstIndex(of: page), selectedTab !== pageTabs[index] {
            selectedTab = pageTabs[index]
            (selectedViewController as? WebTabPage)?.installWebView()
        }
        for (index, tab) in pageTabs.enumerated() {
            tab.title = titles[index]
        }
        overrideUserInterfaceStyle = theme == "dark" ? .dark : .light
        if let webview {
            WebViewBackground.syncContainers(for: webview)
        }
        addTab.title = addTitle ?? ""
        addTab.isEnabled = addTitle != nil
        requestedVisible = visible
        updateVisibility()
    }

    func tabBarController(_ tabBarController: UITabBarController, didSelectTab selectedTab: UITab, previousTab: UITab?) {
        (selectedTab.viewController as? WebTabPage)?.installWebView()
        if let index = pageTabs.firstIndex(where: { $0 === selectedTab }) {
            onSelect?(Self.pages[index])
        }
    }

    func tabBarController(_ tabBarController: UITabBarController,
                          animationControllerForTransitionFrom fromVC: UIViewController,
                          to toVC: UIViewController) -> UIViewControllerAnimatedTransitioning? {
        contentTransition
    }

    func tabBarController(_ tabBarController: UITabBarController, shouldSelectTab tab: UITab) -> Bool {
        guard tab === addTab else { return true }
        if requestedVisible && !keyboardVisible && addTab.isEnabled {
            onAdd?()
        }
        return false
    }

    @objc private func keyboardChanged(_ notification: Notification) {
        guard let frame = notification.userInfo?[UIResponder.keyboardFrameEndUserInfoKey] as? CGRect,
              let window = view.window else { return }
        keyboardVisible = window.bounds.intersection(window.convert(frame, from: window.screen.coordinateSpace)).height > 0
        updateVisibility()
    }
    @objc private func keyboardHidden() {
        keyboardVisible = false
        updateVisibility()
    }
    private func updateVisibility() {
        setTabBarHidden(!requestedVisible || keyboardVisible, animated: false)
    }
}
