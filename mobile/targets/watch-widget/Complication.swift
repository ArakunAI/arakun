import SwiftUI
import WidgetKit

// The watch app writes the count to the App Group they share and reloads this
// when it changes (targets/watch/Kept.swift, Phone.swift); it never refreshes
// on its own. The group and key are Kept's.
private let group = "group.com.arakun.ios.watch"
private let waitingKey = "waiting"

struct Waiting: TimelineEntry {
    let date: Date
    let count: Int
}

struct WaitingProvider: TimelineProvider {
    func placeholder(in context: Context) -> Waiting { Waiting(date: .now, count: 0) }

    func getSnapshot(in context: Context, completion: @escaping (Waiting) -> Void) {
        completion(read())
    }

    func getTimeline(in context: Context, completion: @escaping (Timeline<Waiting>) -> Void) {
        completion(Timeline(entries: [read()], policy: .never))
    }

    private func read() -> Waiting {
        Waiting(date: .now, count: UserDefaults(suiteName: group)?.integer(forKey: waitingKey) ?? 0)
    }
}

/// The words, as the phone's list says them (src/lib/format.ts).
private func line(_ count: Int) -> String {
    switch count {
    case 0: return "Nothing needs you"
    case 1: return "1 session needs you"
    default: return "\(count) sessions need you"
    }
}

struct WaitingView: View {
    @Environment(\.widgetFamily) private var family
    let entry: Waiting

    var body: some View {
        switch family {
        case .accessoryInline:
            Text(line(entry.count))
        case .accessoryRectangular:
            VStack(alignment: .leading) {
                Text("Arakun").font(.headline).widgetAccentable()
                Text(line(entry.count))
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        case .accessoryCorner:
            Text("\(entry.count)")
                .font(.title2)
                .widgetAccentable()
                .widgetLabel(line(entry.count))
        default:
            ZStack {
                AccessoryWidgetBackground()
                Text("\(entry.count)").font(.title2).widgetAccentable()
            }
            .accessibilityLabel(line(entry.count))
        }
    }
}

@main
struct ArakunComplication: Widget {
    var body: some WidgetConfiguration {
        StaticConfiguration(kind: "ArakunWaiting", provider: WaitingProvider()) { entry in
            WaitingView(entry: entry)
                .containerBackground(.fill.tertiary, for: .widget)
        }
        .configurationDisplayName("Arakun")
        .description("How many sessions need you.")
        .supportedFamilies([.accessoryCircular, .accessoryCorner, .accessoryInline, .accessoryRectangular])
    }
}
