import SwiftUI
import WidgetKit

// The watch app keeps the phone's last list in the App Group the two share
// (Kept.swift) and reloads these when what they show changes (Phone.swift);
// they never refresh on their own. WidgetModel.swift says what they show.

struct Waiting: TimelineEntry {
    let date: Date
    let model: WidgetModel
    /// The Smart Stack brings the card up while a session waits.
    var relevance: TimelineEntryRelevance? { TimelineEntryRelevance(score: model.relevance) }
}

struct WaitingProvider: TimelineProvider {
    func placeholder(in context: Context) -> Waiting { Waiting(date: .now, model: WidgetModel(nil)) }

    func getSnapshot(in context: Context, completion: @escaping (Waiting) -> Void) {
        completion(read())
    }

    func getTimeline(in context: Context, completion: @escaping (Timeline<Waiting>) -> Void) {
        completion(Timeline(entries: [read()], policy: .never))
    }

    private func read() -> Waiting {
        Waiting(date: .now, model: WidgetModel(Kept.shared.snapshot()))
    }
}

/// The session that waits and what it asks: the Smart Stack's card.
struct CardView: View {
    let model: WidgetModel

    var body: some View {
        VStack(alignment: .leading, spacing: 1) {
            HStack {
                Text(WidgetWords.app).widgetAccentable()
                Spacer()
                if model.waiting > 0 { Text(model.headline).foregroundStyle(.secondary) }
            }
            .font(.caption2.weight(.semibold))
            Text(model.title).font(.headline).lineLimit(1)
            if let detail = model.detail {
                Text(detail).font(.caption).foregroundStyle(.secondary).lineLimit(1)
            } else if !model.signedOut {
                // Nothing waits and nothing runs: how old that is.
                Text(model.updated, style: .relative).font(.caption).foregroundStyle(.secondary)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .combine)
    }
}

/// The count, for the small shapes: what waits, or what runs when nothing does.
struct CountView: View {
    @Environment(\.widgetFamily) private var family
    let model: WidgetModel

    private var count: Int { model.waiting > 0 ? model.waiting : model.working }
    private var label: String { model.waiting > 0 ? WidgetWords.waitingLabel : WidgetWords.workingLabel }

    var body: some View {
        switch family {
        case .accessoryInline:
            Text(model.inline)
        case .accessoryCorner:
            Text("\(count)")
                .font(.title2)
                .widgetAccentable()
                .widgetLabel(model.inline)
        default:
            ZStack {
                AccessoryWidgetBackground()
                VStack(spacing: -2) {
                    Text("\(count)").font(.title2).widgetAccentable()
                    if count > 0 { Text(label).font(.system(size: 8)).textCase(.uppercase) }
                }
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(model.inline)
        }
    }
}

struct SessionWidget: Widget {
    var body: some WidgetConfiguration {
        StaticConfiguration(kind: "ArakunSession", provider: WaitingProvider()) { entry in
            CardView(model: entry.model)
                .containerBackground(.fill.tertiary, for: .widget)
                .widgetURL(entry.model.url)
        }
        .configurationDisplayName(WidgetWords.app)
        .description(WidgetWords.description)
        .supportedFamilies([.accessoryRectangular])
    }
}

struct CountWidget: Widget {
    var body: some WidgetConfiguration {
        // The kind the first version's complication had, so one already on a face stays.
        StaticConfiguration(kind: "ArakunWaiting", provider: WaitingProvider()) { entry in
            CountView(model: entry.model)
                .containerBackground(.fill.tertiary, for: .widget)
                .widgetURL(entry.model.url)
        }
        .configurationDisplayName(WidgetWords.app)
        .description(WidgetWords.countDescription)
        .supportedFamilies([.accessoryCircular, .accessoryCorner, .accessoryInline])
    }
}

@main
struct ArakunWidgets: WidgetBundle {
    var body: some Widget {
        SessionWidget()
        CountWidget()
    }
}
