import AppIntents
import Foundation
import WidgetKit

/// Shared by the widget extension and the app. Nursing intents are Live Activity intents, so the system
/// runs them in the app process (without opening the app) where the Live Activity can be started or updated.
@available(iOS 17.0, *)
enum FeedingIntentRunner {
    static func run(_ action: FeedingAction) throws {
        try action.enqueue()
        RecentRecordSnapshot.kinds.forEach { WidgetCenter.shared.reloadTimelines(ofKind: $0) }
        #if !AUDIO_WIDGET_EXTENSION
        FeedingLiveActivity.sync()
        #endif
    }
}

@available(iOS 17.0, *)
struct StartNursingIntent: LiveActivityIntent {
    static var title: LocalizedStringResource = "开始亲喂"
    static var isDiscoverable = false
    @Parameter(title: "宝宝") var child: String
    @Parameter(title: "侧") var side: String
    init() {}
    init(child: String, side: String) { self.child = child; self.side = side }
    func perform() async throws -> some IntentResult {
        try FeedingIntentRunner.run(FeedingAction(kind: .startNursing, child: child, side: side))
        return .result()
    }
}

@available(iOS 17.0, *)
struct SwitchNursingSideIntent: LiveActivityIntent {
    static var title: LocalizedStringResource = "切换亲喂侧"
    static var isDiscoverable = false
    @Parameter(title: "侧") var side: String
    init() {}
    init(side: String) { self.side = side }
    func perform() async throws -> some IntentResult {
        try FeedingIntentRunner.run(FeedingAction(kind: .switchSide, side: side))
        return .result()
    }
}

@available(iOS 17.0, *)
struct PauseNursingIntent: LiveActivityIntent {
    static var title: LocalizedStringResource = "暂停或继续亲喂"
    static var isDiscoverable = false
    @Parameter(title: "暂停") var pause: Bool
    init() {}
    init(pause: Bool) { self.pause = pause }
    func perform() async throws -> some IntentResult {
        try FeedingIntentRunner.run(FeedingAction(kind: pause ? .pause : .resume))
        return .result()
    }
}

@available(iOS 17.0, *)
struct FinishNursingIntent: LiveActivityIntent {
    static var title: LocalizedStringResource = "结束亲喂"
    static var isDiscoverable = false
    init() {}
    func perform() async throws -> some IntentResult {
        try FeedingIntentRunner.run(FeedingAction(kind: .finish))
        return .result()
    }
}

/// Records a bottle feed or pumping session with the last amount, without opening the app.
@available(iOS 17.0, *)
struct QuickFeedingRecordIntent: AppIntent {
    static var title: LocalizedStringResource = "快速记录"
    static var isDiscoverable = false
    static var openAppWhenRun = false
    @Parameter(title: "宝宝") var child: String
    @Parameter(title: "类型") var kind: String
    init() {}
    init(child: String, kind: String) { self.child = child; self.kind = kind }
    func perform() async throws -> some IntentResult {
        try FeedingIntentRunner.run(FeedingAction(kind: kind == "pump" ? .pump : .bottle, child: child))
        return .result()
    }
}
