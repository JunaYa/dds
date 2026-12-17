import Foundation
#if canImport(ActivityKit) && os(iOS)
import ActivityKit
#endif

/// Feeding state the app publishes for widgets (mirrors `feedingSnapshot` in widget/feeding.ts).
struct FeedingSnapshot: Codable, Equatable {
    struct Latest: Codable, Equatable {
        var time: Double
        var amount: Double?
        var left: Double?
        var right: Double?
    }
    struct Child: Codable, Equatable {
        var nursing: Latest?
        var bottle: Latest?
        var pump: Latest?
    }
    struct Session: Codable, Equatable {
        var child: String
        var side: String
        var left: Double
        var right: Double
        /// Milliseconds since 1970 when the current side started running; nil while paused.
        var started: Double?
    }
    var children: [String: Child]
    var session: Session?
    /// A non-nursing timer is running in the app, so nursing cannot start from a widget.
    var otherTimer: Bool?
}

/// An action queued by a widget or Live Activity button (mirrors `feedingActionSchema`).
struct FeedingAction: Codable, Equatable {
    enum Kind: String, Codable { case startNursing, switchSide, pause, resume, finish, bottle, pump }
    let id: String
    let kind: Kind
    var child: String?
    var side: String?
    /// Milliseconds since 1970.
    let at: Double

    init(kind: Kind, child: String? = nil, side: String? = nil, at: Date = Date()) {
        self.id = UUID().uuidString.lowercased()
        self.kind = kind
        self.child = child
        self.side = side
        self.at = (at.timeIntervalSince1970 * 1000).rounded()
    }

    static let darwinNotification = "com.dds.little-days.feeding-action"

    private static func directory() throws -> URL {
        try RecentRecordSnapshot.file().deletingLastPathComponent().appendingPathComponent("feeding-actions", isDirectory: true)
    }
    private static func files() throws -> [URL] {
        let dir = try directory()
        guard FileManager.default.fileExists(atPath: dir.path) else { return [] }
        return try FileManager.default.contentsOfDirectory(at: dir, includingPropertiesForKeys: nil, options: .skipsHiddenFiles)
            .filter { $0.pathExtension == "json" }
            .sorted { $0.lastPathComponent < $1.lastPathComponent }
    }
    /// Queues the action in the shared container and wakes the app if it is running.
    func enqueue() throws {
        let dir = try Self.directory()
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let name = String(format: "%015.0f-%@.json", at, id)
        try JSONEncoder().encode(self).write(to: dir.appendingPathComponent(name), options: .atomic)
        CFNotificationCenterPostNotification(CFNotificationCenterGetDarwinNotifyCenter(),
                                             CFNotificationName(Self.darwinNotification as CFString), nil, nil, true)
    }
    static func pending() -> [FeedingAction] {
        ((try? files()) ?? []).compactMap { try? JSONDecoder().decode(Self.self, from: Data(contentsOf: $0)) }
    }
    /// The oldest queued action as raw JSON, so the app can validate and drop malformed entries.
    static func nextRaw() throws -> [String: Any]? {
        guard let file = try files().first else { return nil }
        let object = try? JSONSerialization.jsonObject(with: Data(contentsOf: file))
        if let dict = object as? [String: Any], dict["id"] is String { return dict }
        // Unreadable file: drop it so it cannot block the queue.
        try? FileManager.default.removeItem(at: file)
        return try nextRaw()
    }
    static func dismiss(_ id: String) throws {
        guard UUID(uuidString: id) != nil else { throw CocoaError(.fileReadInvalidFileName) }
        for file in try files() where file.lastPathComponent.hasSuffix("-\(id).json") {
            try FileManager.default.removeItem(at: file)
        }
    }
}

/// What widgets display: the published snapshot with queued actions the app has not applied yet.
struct FeedingDisplay: Equatable {
    var children: [String: FeedingSnapshot.Child]
    var session: FeedingSnapshot.Session?
    var otherTimer: Bool

    static func current() -> FeedingDisplay? {
        guard let snapshot = try? RecentRecordSnapshot.read() else { return nil }
        return FeedingDisplay(snapshot: snapshot.feeding ?? .init(children: [:], session: nil, otherTimer: nil), pending: FeedingAction.pending())
    }

    init(snapshot: FeedingSnapshot, pending: [FeedingAction]) {
        children = snapshot.children
        session = snapshot.session
        otherTimer = snapshot.otherTimer ?? false
        for action in pending { apply(action) }
    }

    /// Mirrors `applyFeedingAction`; every action is idempotent like its JavaScript counterpart.
    mutating func apply(_ action: FeedingAction) {
        switch action.kind {
        case .startNursing:
            guard session == nil, !otherTimer, let child = action.child else { return }
            session = .init(child: child, side: action.side == "right" ? "right" : "left", left: 0, right: 0, started: action.at)
        case .switchSide:
            guard var s = session, let side = action.side, s.side != side else { return }
            accumulate(&s, until: action.at)
            s.side = side
            if s.started != nil { s.started = action.at }
            session = s
        case .pause:
            guard var s = session, s.started != nil else { return }
            accumulate(&s, until: action.at)
            s.started = nil
            session = s
        case .resume:
            guard var s = session, s.started == nil else { return }
            s.started = action.at
            session = s
        case .finish:
            guard var s = session else { return }
            accumulate(&s, until: action.at)
            var child = children[s.child] ?? .init()
            child.nursing = .init(time: action.at / 1000, left: s.left, right: s.right)
            children[s.child] = child
            session = nil
        case .bottle, .pump:
            guard let id = action.child else { return }
            var child = children[id] ?? .init()
            if action.kind == .bottle { child.bottle = .init(time: action.at / 1000, amount: child.bottle?.amount) }
            else { child.pump = .init(time: action.at / 1000, amount: child.pump?.amount) }
            children[id] = child
        }
    }

    private func accumulate(_ s: inout FeedingSnapshot.Session, until at: Double) {
        guard let started = s.started else { return }
        let live = max(0, (at - started) / 1000)
        if s.side == "right" { s.right += live } else { s.left += live }
        s.started = at
    }
}

extension FeedingSnapshot.Session {
    /// Seconds on each side at `date`, counting the running side live.
    func seconds(at date: Date = Date()) -> (left: Double, right: Double) {
        let live = started.map { max(0, date.timeIntervalSince1970 - $0 / 1000) } ?? 0
        return side == "right" ? (left, right + live) : (left + live, right)
    }
    /// The date a timer counting the total would have started, for `Text(timerInterval:)`.
    var totalStart: Date? {
        guard let started else { return nil }
        return Date(timeIntervalSince1970: started / 1000 - left - right)
    }
}

#if canImport(ActivityKit) && os(iOS)
@available(iOS 16.1, *)
struct FeedingActivityAttributes: ActivityAttributes {
    struct ContentState: Codable, Hashable {
        var side: String
        var left: Double
        var right: Double
        /// Seconds since 1970 when the current side started running; nil while paused.
        var started: Double?
        var locale: String
    }
    var child: String
    var childName: String
}

#if !AUDIO_WIDGET_EXTENSION
/// Keeps one nursing Live Activity in step with the shared feeding state. Only the app may start one.
@available(iOS 16.2, *)
enum FeedingLiveActivity {
    static func sync() {
        guard let snapshot = try? RecentRecordSnapshot.read() else { return }
        let display = FeedingDisplay(snapshot: snapshot.feeding ?? .init(children: [:], session: nil, otherTimer: nil), pending: FeedingAction.pending())
        sync(display.session, snapshot: snapshot)
    }

    static func sync(_ session: FeedingSnapshot.Session?, snapshot: RecentRecordSnapshot) {
        let activities = Activity<FeedingActivityAttributes>.activities
        guard let session else {
            Task { for activity in activities { await activity.end(nil, dismissalPolicy: .immediate) } }
            return
        }
        let state = FeedingActivityAttributes.ContentState(side: session.side, left: session.left, right: session.right,
                                                           started: session.started.map { $0 / 1000 }, locale: snapshot.locale)
        let content = ActivityContent(state: state, staleDate: nil)
        if let current = activities.first(where: { $0.attributes.child == session.child }) {
            Task {
                await current.update(content)
                for other in activities where other.id != current.id { await other.end(nil, dismissalPolicy: .immediate) }
            }
            return
        }
        guard ActivityAuthorizationInfo().areActivitiesEnabled else { return }
        let name = snapshot.children.first { $0.id == session.child }?.name ?? ""
        Task { for activity in activities { await activity.end(nil, dismissalPolicy: .immediate) } }
        _ = try? Activity.request(attributes: FeedingActivityAttributes(child: session.child, childName: name), content: content)
    }
}
#endif
#endif
