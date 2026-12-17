import ActivityKit
import AppIntents
import SwiftUI
import WidgetKit

private func text(_ locale: String, _ zh: String, _ en: String) -> String { locale.hasPrefix("zh") ? zh : en }
private func sideName(_ side: String, _ locale: String) -> String {
    side == "right" ? text(locale, "右侧", "Right") : text(locale, "左侧", "Left")
}
private func minutes(_ seconds: Double, _ locale: String) -> String {
    let whole = Int(seconds.rounded())
    return String(format: "%d:%02d", whole / 60, whole % 60)
}
private func amountText(_ amount: Double?) -> String? {
    amount.map { "\(Int($0.rounded())) mL" }
}

enum FeedingWidgetKind: String { case nursing, bottle, pump }

struct FeedingEntry: TimelineEntry {
    let date = Date()
    var baby: RecentRecordSnapshot.Choice?
    var display: FeedingDisplay?
    var locale = "zh-CN"
}

@available(iOS 17.0, *)
struct FeedingProvider: AppIntentTimelineProvider {
    func placeholder(in context: Context) -> FeedingEntry {
        FeedingEntry(baby: .init(id: "", name: "宝宝"), display: FeedingDisplay(snapshot: .init(children: [:], session: nil, otherTimer: nil), pending: []))
    }
    func snapshot(for configuration: BabyRecordIntent, in context: Context) async -> FeedingEntry {
        guard let data = try? RecentRecordSnapshot.read() else { return FeedingEntry() }
        let baby = data.children.first { $0.id == (configuration.baby?.id ?? data.currentChild) } ?? data.children.first
        return FeedingEntry(baby: baby, display: FeedingDisplay.current(), locale: data.locale)
    }
    func timeline(for configuration: BabyRecordIntent, in context: Context) async -> Timeline<FeedingEntry> {
        Timeline(entries: [await snapshot(for: configuration, in: context)], policy: .never)
    }
}

/// Pill-shaped widget control.
private struct ControlLabel: View {
    let title: String
    var systemImage: String?
    var selected = false
    var body: some View {
        HStack(spacing: 4) {
            if let systemImage { Image(systemName: systemImage) }
            if !title.isEmpty { Text(title) }
        }
        .font(.caption.weight(.semibold))
        .lineLimit(1)
        .minimumScaleFactor(0.7)
        .frame(maxWidth: .infinity, minHeight: 32)
        .background(selected ? Color.accentColor : Color.secondary.opacity(0.15), in: Capsule())
        .foregroundStyle(selected ? Color.white : Color.primary)
    }
}

/// Live total for a running timer, or a fixed value while paused.
private struct NursingClock: View {
    let session: FeedingSnapshot.Session
    var body: some View {
        if let start = session.totalStart {
            Text(timerInterval: start...Date.distantFuture, countsDown: false).monospacedDigit()
        } else {
            let sides = session.seconds()
            Text(minutes(sides.left + sides.right, "")).monospacedDigit()
        }
    }
}

@available(iOS 17.0, *)
private struct NursingControls: View {
    let session: FeedingSnapshot.Session
    let locale: String
    var body: some View {
        HStack(spacing: 6) {
            Button(intent: SwitchNursingSideIntent(side: "left")) {
                ControlLabel(title: text(locale, "左", "L"), selected: session.side == "left")
            }
            Button(intent: SwitchNursingSideIntent(side: "right")) {
                ControlLabel(title: text(locale, "右", "R"), selected: session.side == "right")
            }
            Button(intent: PauseNursingIntent(pause: session.started != nil)) {
                ControlLabel(title: "", systemImage: session.started != nil ? "pause.fill" : "play.fill")
            }
            Button(intent: FinishNursingIntent()) {
                ControlLabel(title: "", systemImage: "stop.fill")
            }
        }
        .buttonStyle(.plain)
    }
}

@available(iOS 17.0, *)
struct FeedingWidgetView: View {
    let kind: FeedingWidgetKind
    let entry: FeedingEntry
    @Environment(\.widgetFamily) private var family

    private var title: String {
        switch kind {
        case .nursing: return text(entry.locale, "亲喂", "Nursing")
        case .bottle: return text(entry.locale, "瓶喂", "Bottle")
        case .pump: return text(entry.locale, "吸奶", "Pumping")
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                Text(title).font(.headline)
                Spacer()
                Text(entry.baby?.name ?? "Little days").font(.caption).foregroundStyle(.secondary).lineLimit(1)
            }
            if let baby = entry.baby, let display = entry.display {
                content(baby: baby, display: display)
            } else {
                Spacer()
                Text(text(entry.locale, "打开应用添加宝宝", "Open the app to add a child")).font(.subheadline)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .padding(14)
        .containerBackground(.background, for: .widget)
    }

    @ViewBuilder private func content(baby: RecentRecordSnapshot.Choice, display: FeedingDisplay) -> some View {
        let latest = display.children[baby.id]
        switch kind {
        case .nursing:
            if let session = display.session, session.child == baby.id {
                Spacer(minLength: 0)
                Text(sideName(session.side, entry.locale) + (session.started == nil ? text(entry.locale, " · 已暂停", " · Paused") : ""))
                    .font(.caption).foregroundStyle(.secondary)
                NursingClock(session: session).font(.title.bold())
                Spacer(minLength: 0)
                NursingControls(session: session, locale: entry.locale)
            } else if let session = display.session {
                Spacer(minLength: 0)
                Text(text(entry.locale, "另一个宝宝正在亲喂", "Nursing another child")).font(.subheadline)
                NursingClock(session: session).font(.title3.bold())
                Spacer(minLength: 0)
                Button(intent: FinishNursingIntent()) { ControlLabel(title: text(entry.locale, "结束", "Finish"), systemImage: "stop.fill") }
                    .buttonStyle(.plain)
            } else if display.otherTimer {
                last(latest?.nursing, detail: nil)
                Spacer(minLength: 0)
                Text(text(entry.locale, "请先在应用中结束当前计时", "Finish the current timer in the app first"))
                    .font(.caption).foregroundStyle(.secondary).lineLimit(2)
            } else {
                last(latest?.nursing, detail: latest?.nursing.flatMap { nursing in
                    guard let left = nursing.left, let right = nursing.right else { return nil }
                    return "\(text(entry.locale, "左", "L")) \(minutes(left, entry.locale)) · \(text(entry.locale, "右", "R")) \(minutes(right, entry.locale))"
                })
                Spacer(minLength: 0)
                HStack(spacing: 6) {
                    Button(intent: StartNursingIntent(child: baby.id, side: "left")) {
                        ControlLabel(title: text(entry.locale, "左侧开始", "Start L"), systemImage: "play.fill")
                    }
                    Button(intent: StartNursingIntent(child: baby.id, side: "right")) {
                        ControlLabel(title: text(entry.locale, "右侧开始", "Start R"), systemImage: "play.fill")
                    }
                }
                .buttonStyle(.plain)
            }
        case .bottle, .pump:
            let record = kind == .bottle ? latest?.bottle : latest?.pump
            last(record, detail: amountText(record?.amount))
            Spacer(minLength: 0)
            Button(intent: QuickFeedingRecordIntent(child: baby.id, kind: kind.rawValue)) {
                ControlLabel(title: text(entry.locale, "记一笔", "Log") + (amountText(record?.amount).map { " \($0)" } ?? ""), systemImage: "plus")
            }
            .buttonStyle(.plain)
        }
    }

    @ViewBuilder private func last(_ record: FeedingSnapshot.Latest?, detail: String?) -> some View {
        if let record {
            let date = Date(timeIntervalSince1970: record.time)
            Text(text(entry.locale, "上次", "Last")).font(.caption).foregroundStyle(.secondary)
            Text(date, style: .relative).font(.title3.bold()).monospacedDigit().lineLimit(1).minimumScaleFactor(0.7)
            if let detail { Text(detail).font(.caption).foregroundStyle(.secondary).lineLimit(1) }
        } else {
            Text(text(entry.locale, "暂无记录", "No records yet")).font(.subheadline).foregroundStyle(.secondary)
        }
    }
}

@available(iOS 17.0, *)
private func feedingConfiguration(kind: String, widget: FeedingWidgetKind, name: String, description: String) -> some WidgetConfiguration {
    AppIntentConfiguration(kind: kind, intent: BabyRecordIntent.self, provider: FeedingProvider()) { entry in
        FeedingWidgetView(kind: widget, entry: entry)
    }
    .configurationDisplayName(name)
    .description(description)
    .supportedFamilies([.systemSmall, .systemMedium])
    .contentMarginsDisabled()
}

@available(iOS 17.0, *)
struct NursingWidget: Widget {
    var body: some WidgetConfiguration {
        feedingConfiguration(kind: RecentRecordSnapshot.nursingKind, widget: .nursing, name: "亲喂",
                             description: "开始亲喂计时、切换左右侧和结束，无需打开应用。")
    }
}

@available(iOS 17.0, *)
struct BottleWidget: Widget {
    var body: some WidgetConfiguration {
        feedingConfiguration(kind: RecentRecordSnapshot.bottleKind, widget: .bottle, name: "瓶喂",
                             description: "查看上次瓶喂，轻点按上次奶量记一笔。")
    }
}

@available(iOS 17.0, *)
struct PumpWidget: Widget {
    var body: some WidgetConfiguration {
        feedingConfiguration(kind: RecentRecordSnapshot.pumpKind, widget: .pump, name: "吸奶",
                             description: "查看上次吸奶，轻点按上次奶量记一笔。")
    }
}

@available(iOS 17.0, *)
struct FeedingLiveActivityWidget: Widget {
    private func session(_ context: ActivityViewContext<FeedingActivityAttributes>) -> FeedingSnapshot.Session {
        let state = context.state
        return .init(child: context.attributes.child, side: state.side, left: state.left, right: state.right,
                     started: state.started.map { $0 * 1000 })
    }

    var body: some WidgetConfiguration {
        ActivityConfiguration(for: FeedingActivityAttributes.self) { context in
            let locale = context.state.locale
            let current = session(context)
            let sides = current.seconds()
            VStack(alignment: .leading, spacing: 10) {
                HStack {
                    Text(text(locale, "亲喂", "Nursing") + " · " + context.attributes.childName).font(.headline)
                    Spacer()
                    Text(sideName(current.side, locale) + (current.started == nil ? text(locale, " · 已暂停", " · Paused") : ""))
                        .font(.subheadline).foregroundStyle(.secondary)
                }
                HStack(alignment: .firstTextBaseline) {
                    NursingClock(session: current).font(.largeTitle.bold())
                    Spacer()
                    if current.started == nil {
                        Text("\(text(locale, "左", "L")) \(minutes(sides.left, locale)) · \(text(locale, "右", "R")) \(minutes(sides.right, locale))")
                            .font(.caption).foregroundStyle(.secondary)
                    }
                }
                NursingControls(session: current, locale: locale)
            }
            .padding(16)
            .activityBackgroundTint(Color(.systemBackground).opacity(0.8))
        } dynamicIsland: { context in
            let locale = context.state.locale
            let current = session(context)
            return DynamicIsland {
                DynamicIslandExpandedRegion(.leading) {
                    Text(sideName(current.side, locale)).font(.headline)
                }
                DynamicIslandExpandedRegion(.trailing) {
                    NursingClock(session: current).font(.title3.bold())
                }
                DynamicIslandExpandedRegion(.bottom) {
                    NursingControls(session: current, locale: locale)
                }
            } compactLeading: {
                Text(current.side == "right" ? text(locale, "右", "R") : text(locale, "左", "L")).bold()
            } compactTrailing: {
                NursingClock(session: current).frame(maxWidth: 52)
            } minimal: {
                Text(current.side == "right" ? text(locale, "右", "R") : text(locale, "左", "L")).bold()
            }
        }
    }
}
